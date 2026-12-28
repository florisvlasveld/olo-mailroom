//! What goes to the internet for a mail and not to Google, only when the
//! person asks for it: the pictures in it, and the one question that ends a
//! mailing list. Without cookies, without a word about where the question
//! comes from, and never to this computer's own network.

use std::{
    io::Read as _,
    net::{IpAddr, SocketAddr},
    time::Duration,
};

use ureq::unversioned::{
    resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
    transport::{DefaultConnector, NextTimeout},
};

/// A picture larger than this isn't for a mail.
const LARGEST: u64 = 12 << 20;

/// Names a server like any other program would, with nothing about Mailroom:
/// this goes to strangers.
const AGENT: &str = "Mozilla/5.0 (X11; Linux) AppleWebKit/605.1.15 (KHTML, like Gecko) Safari/605.1.15";

/// Looks names up, and lets go of every answer that is on this computer or
/// its own network: a mail must not reach a router or a printer.
#[derive(Debug, Default)]
struct Names(DefaultResolver);

/// Whether an address is out on the internet.
fn outside(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let [a, b, ..] = v.octets();
            !(v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_broadcast()
                || v.is_multicast()
                || v.is_documentation()
                || a == 0
                || (a == 100 && (64..128).contains(&b))
                || (a == 192 && b == 0 && v.octets()[2] == 0)
                || (a == 198 && (18..20).contains(&b))
                || a >= 240)
        }
        IpAddr::V6(v) => match v.to_ipv4_mapped() {
            Some(v) => outside(v.into()),
            None => {
                let first = v.segments()[0];
                // (64:ff9b:: is IPv4 behind a gateway.)
                if first == 0x64 && v.segments()[1] == 0xff9b {
                    let [.., a, b] = v.segments();
                    return outside(IpAddr::from([(a >> 8) as u8, a as u8, (b >> 8) as u8, b as u8]));
                }
                (first & 0xe000) == 0x2000 && !(first == 0x2001 && v.segments()[1] == 0xdb8) && first != 0x2002
            }
        },
    }
}

impl Resolver for Names {
    fn resolve(&self, uri: &ureq::http::Uri, config: &ureq::config::Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let all = self.0.resolve(uri, config, timeout)?;
        let mut out = self.empty();
        all.iter().filter(|a: &&SocketAddr| outside(a.ip())).for_each(|a| out.push(*a));
        if out.is_empty() { Err(ureq::Error::HostNotFound) } else { Ok(out) }
    }
}

/// Asks strangers.
pub struct Outside {
    agent: olo_net::PerNetwork<ureq::Agent>,
    /// The stand-in's second server, when this program meets no real one.
    standin: Option<String>,
}

fn agent() -> ureq::Agent {
    olo_pqc::tls::install_default();
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    let config = ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(30)))
        .timeout_connect(Some(Duration::from_secs(10)))
        .max_redirects(5)
        // (Nothing is sent on with a redirect, and it can't lead inside:
        // each address is looked up by the same rule.)
        .user_agent(AGENT)
        .build();
    ureq::Agent::with_parts(config, DefaultConnector::default(), Names::default())
}

impl Default for Outside {
    fn default() -> Outside {
        Outside::new(std::env::var("OLO_GOOGLE_API").ok().filter(|a| a.starts_with("http://127.0.0.1:")))
    }
}

impl Outside {
    pub fn new(standin: Option<String>) -> Outside {
        Outside { agent: olo_net::PerNetwork::new(agent), standin }
    }

    /// The picture at this address, and its kind. None: there is none, or
    /// it isn't a picture.
    pub fn picture(&self, address: &str) -> Option<(String, Vec<u8>)> {
        let agent = self.agent.get();
        let mut answer = match &self.standin {
            // (Invented addresses lead nowhere, so all of them are asked of
            // the stand-in.)
            Some(base) => ureq::get(format!("{base}/pictures?address={}", crate::escape(address))).call(),
            None => agent.get(address).header("Accept", "image/avif,image/webp,image/png,image/svg+xml,image/*;q=0.8").call(),
        }
        .map_err(|e| tracing::debug!("a picture didn't come: {e}"))
        .ok()?;
        let said = answer.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
        let mut bytes = Vec::new();
        answer.body_mut().as_reader().take(LARGEST + 1).read_to_end(&mut bytes).ok()?;
        let kind = kind(&said, &bytes)?;
        (bytes.len() as u64 <= LARGEST && !tiny(&bytes)).then_some((kind.to_owned(), bytes))
    }

    /// Leaves a mailing list with the one question that it offers (RFC
    /// 8058). True: the list said that it is done. It is asked once, and
    /// isn't sent on to another address.
    pub fn leave(&self, address: &str) -> bool {
        if !address.starts_with("https://") || mailroom_engine::guard::stays_read_only() {
            return false;
        }
        let agent = self.agent.get();
        let to = match &self.standin {
            Some(base) => format!("{base}/leave?address={}", crate::escape(address)),
            None => address.to_owned(),
        };
        let asked = match &self.standin {
            Some(_) => ureq::post(to),
            None => agent.post(to),
        };
        match asked.config().max_redirects(0).build().content_type("application/x-www-form-urlencoded").send("List-Unsubscribe=One-Click") {
            Ok(a) => a.status().is_success(),
            Err(e) => {
                // (The address says which mail it was, so it isn't written.)
                tracing::info!("a mailing list didn't let go: {}", if matches!(e, ureq::Error::StatusCode(_)) { "it refused" } else { "no answer" });
                false
            }
        }
    }
}

/// What a picture is: by what is in it first, because servers are careless.
fn kind<'a>(said: &'a str, b: &[u8]) -> Option<&'a str> {
    let by = match b {
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [0xff, 0xd8, 0xff, ..] => "image/jpeg",
        [b'G', b'I', b'F', b'8', ..] => "image/gif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
        _ => return said.starts_with("image/").then_some(said),
    };
    Some(by)
}

/// A picture of one point only tells that it was asked for.
fn tiny(b: &[u8]) -> bool {
    let size = match b {
        [0x89, b'P', b'N', b'G', ..] if b.len() > 24 => Some((u32::from_be_bytes([b[16], b[17], b[18], b[19]]), u32::from_be_bytes([b[20], b[21], b[22], b[23]]))),
        [b'G', b'I', b'F', b'8', ..] if b.len() > 10 => Some((u32::from(u16::from_le_bytes([b[6], b[7]])), u32::from(u16::from_le_bytes([b[8], b[9]])))),
        _ => None,
    };
    size.is_some_and(|(w, h)| w <= 1 && h <= 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_on_this_network() {
        for no in
            ["127.0.0.1", "10.1.2.3", "192.168.1.1", "172.16.0.1", "169.254.169.254", "0.0.0.0", "100.64.0.1", "::1", "fe80::1", "fd00::1", "::ffff:192.168.1.1", "64:ff9b::a00:1", "224.0.0.1", "::"]
        {
            assert!(!outside(no.parse().unwrap()), "{no}");
        }
        for yes in ["93.184.216.34", "1.1.1.1", "2606:4700::1111", "::ffff:1.1.1.1", "64:ff9b::101:101"] {
            assert!(outside(yes.parse().unwrap()), "{yes}");
        }
        // By a name as well as by a number.
        let p = Outside::new(None);
        assert_eq!(p.picture("http://localhost:9/a.png"), None);
        assert_eq!(p.picture("http://127.0.0.1:9/a.png"), None);
        assert_eq!(p.picture("file:///etc/passwd"), None);
        assert!(!p.leave("https://localhost:9/leave") && !p.leave("http://lists.example/leave"));
    }

    #[test]
    fn what_a_picture_is() {
        assert_eq!(kind("text/html", b"\x89PNG\r\n"), Some("image/png"));
        assert_eq!(kind("image/svg+xml", b"<svg"), Some("image/svg+xml"));
        assert_eq!(kind("text/html", b"<html"), None);
        assert!(tiny(b"GIF89a\x01\x00\x01\x00\x80") && !tiny(b"GIF89a\x02\x01\x01\x00\x80"));
    }
}
