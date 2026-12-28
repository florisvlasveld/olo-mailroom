//! The requests themselves.

use std::{io::Read as _, time::Duration};

use mailroom_engine::provider::Fault;
use serde_json::Value;

/// Who asks, as the server sees it.
const AGENT: &str = concat!("Mailroom/", env!("CARGO_PKG_VERSION"));

/// What signs a request. It prints as "(token)", so that no message can
/// hold it.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    pub fn new(token: &str) -> Token {
        Token(token.to_owned())
    }

    /// For the request that needs it, and for the keyring.
    pub(crate) fn bare(&self) -> &str {
        &self.0
    }

    /// (A server at home can want a name and a password: `Basic …`. No token
    /// has a space in it.)
    fn signs(&self) -> String {
        if self.0.starts_with("Basic ") { self.0.clone() } else { format!("Bearer {}", self.0) }
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("(token)")
    }
}

/// What came back: the status, what it says of the pace, and the answer.
#[derive(Debug)]
pub struct Said {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

impl Said {
    /// The answer, or what is wrong.
    pub(crate) fn answer(self) -> Result<Value, Fault> {
        match self.status {
            200..=299 if self.body.is_null() => Err(Fault::Unreachable("an answer that can’t be read".into())),
            200..=299 => Ok(self.body),
            n => Err(fault(n, &self.headers, &self.body)),
        }
    }
}

/// What a refusal means that is about the whole request.
pub(crate) fn fault(status: u16, headers: &[(String, String)], said: &Value) -> Fault {
    let word = |k: &str| said[k].as_str().unwrap_or_default();
    let after = headers.iter().find(|h| h.0 == "retry-after").and_then(|h| h.1.trim().parse().ok());
    // (More at once than it takes, or more than it takes in a while.)
    if status == 429 || word("type").ends_with(":error:limit") {
        return Fault::Wait(after.or(word("limit").starts_with("maxConcurrent").then_some(1)));
    }
    match status {
        401 => Fault::SignIn,
        403 => Fault::NotAllowed,
        404 => Fault::Unknown,
        500.. => Fault::Server(status),
        n => Fault::Refused(n, [word("detail"), word("title"), word("type")].into_iter().find(|w| !w.is_empty()).unwrap_or("no reason").to_owned()),
    }
}

pub fn agent() -> ureq::Agent {
    // TLS by rustls with the system's certificates, as Olo's own clients.
    // A redirect isn't followed: the token goes to the address it is for.
    olo_pqc::tls::install_default();
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .user_agent(AGENT)
        .timeout_global(Some(Duration::from_secs(90)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .into()
}

/// More than any answer has, and any mail.
const MOST: u64 = 128 << 20;
/// (A large file over a slow line takes its time.)
const LONG: Duration = Duration::from_secs(900);

type Bytes = (u16, Vec<(String, String)>, Vec<u8>);

fn bytes(r: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Bytes, String> {
    let r = r.map_err(|e| e.to_string())?;
    let status = r.status().as_u16();
    let headers = r.headers().iter().map(|(k, v)| (k.as_str().to_owned(), v.to_str().unwrap_or_default().to_owned())).collect();
    let mut bytes = Vec::new();
    r.into_body().into_reader().take(MOST).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    Ok((status, headers, bytes))
}

fn said(r: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Said, String> {
    let (status, headers, bytes) = bytes(r)?;
    Ok(Said { status, headers, body: serde_json::from_slice(&bytes).unwrap_or_default() })
}

pub fn get(http: &ureq::Agent, url: &str, token: &Token) -> Result<Said, String> {
    said(http.get(url).header("Authorization", token.signs()).call())
}

pub fn post(http: &ureq::Agent, url: &str, token: &Token, body: &Value) -> Result<Said, String> {
    said(http.post(url).header("Authorization", token.signs()).header("Content-Type", "application/json").send(body.to_string()))
}

/// Brings a mail there.
pub(crate) fn bring(http: &ureq::Agent, url: &str, token: &Token, raw: &[u8]) -> Result<Said, String> {
    said(http.post(url).header("Authorization", token.signs()).header("Content-Type", "message/rfc822").config().timeout_global(Some(LONG)).build().send(raw))
}

/// A mail or a file, as it is.
pub(crate) fn load(http: &ureq::Agent, url: &str, token: &Token) -> Result<Vec<u8>, Fault> {
    let (status, headers, bytes) = bytes(http.get(url).header("Authorization", token.signs()).config().timeout_global(Some(LONG)).build().call()).map_err(Fault::Unreachable)?;
    if (200..300).contains(&status) { Ok(bytes) } else { Err(fault(status, &headers, &serde_json::from_slice(&bytes).unwrap_or_default())) }
}

/// A form without a token of ours: for the sign-in.
pub(crate) fn form(http: &ureq::Agent, url: &str, fields: &[(&str, &str)]) -> Result<Said, String> {
    let all: Vec<String> = fields.iter().map(|(k, v)| format!("{k}={}", escape(v))).collect();
    said(http.post(url).header("Content-Type", "application/x-www-form-urlencoded").send(all.join("&")))
}

/// Letters and digits stay; everything else as %XX.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub(crate) fn unescape(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::with_capacity(s.len()), 0);
    while i < b.len() {
        let hex = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b[i], hex) {
            (b'%', Some(c)) => {
                out.push(c);
                i += 3;
                continue;
            }
            (b'+', _) => out.push(b' '),
            (c, _) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_an_error_means() {
        let at = |n, headers: &[(&str, &str)], v| fault(n, &headers.iter().map(|h| (h.0.to_owned(), h.1.to_owned())).collect::<Vec<_>>(), &v);
        let limit = |of: &str| json!({ "type": "urn:ietf:params:jmap:error:limit", "status": 400, "limit": of });
        assert_eq!(at(400, &[], limit("maxConcurrentRequests")), Fault::Wait(Some(1)));
        assert_eq!(at(400, &[], limit("maxSizeRequest")), Fault::Wait(None));
        assert_eq!(at(429, &[("retry-after", "20")], Value::Null), Fault::Wait(Some(20)));
        assert_eq!(at(401, &[], Value::Null), Fault::SignIn);
        assert_eq!(at(403, &[], Value::Null), Fault::NotAllowed);
        assert_eq!(at(503, &[], Value::Null), Fault::Server(503));
        assert_eq!(at(400, &[], json!({ "type": "urn:ietf:params:jmap:error:notJSON", "detail": "What is this?" })), Fault::Refused(400, "What is this?".into()));
    }

    #[test]
    fn a_token_never_prints() {
        assert_eq!(format!("{:?}", Token::new("fmu1-secret")), "(token)");
        assert_eq!((Token::new("a").signs().as_str(), Token::new("Basic a").signs().as_str()), ("Bearer a", "Basic a"));
    }
}
