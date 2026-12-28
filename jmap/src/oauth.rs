//! The sign-in at Fastmail: a page in the person's own browser, an answer
//! that comes back to this computer, and the keys that it is changed for.
//!
//! Fastmail knows Mailroom by a file on the web that says what it is
//! ([`CLIENT`], a copy is in `jmap/fastmail.json`). The other way, to have
//! each computer register itself, was refused on 2026-12-28: “too many
//! dynamically registered clients”.
//!
//! A refresh key is good for one use, and gives the next one. Who uses an old
//! one again ends the permission, so a new one is kept before it is used.

use std::{
    io::{BufRead as _, BufReader, Write as _},
    net::{TcpListener, TcpStream},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::Digest as _;

use crate::net::{self, Said, Token, escape, unescape};

/// Mailroom's name at Fastmail. Who changes it signs everyone out.
pub const CLIENT: &str = "https://florisvlasveld.github.io/olo-mailroom/fastmail.json";
/// Where the browser comes back to on this computer. The port is another one
/// each time.
const BACK: &str = "/fastmail";
const LONGEST: Duration = Duration::from_secs(15 * 60);

/// Whom to ask.
#[derive(Debug, Clone)]
pub struct Server {
    /// What it calls itself in its answer.
    pub issuer: String,
    pub authorize: String,
    pub token: String,
    pub revoke: String,
    /// Where JMAP begins.
    pub session: String,
}

impl Server {
    /// `base`: `https://api.fastmail.com`, or that of a stand-in.
    pub fn at(base: &str) -> Server {
        let at = |path: &str| format!("{base}{path}");
        Server { issuer: base.into(), authorize: at("/oauth/authorize"), token: at("/oauth/refresh"), revoke: at("/oauth/revoke"), session: at("/jmap/session") }
    }

    pub fn fastmail() -> Server {
        Server::at("https://api.fastmail.com")
    }
}

/// Why there is no permission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum No {
    /// The person stopped it here, or never answered.
    Stopped,
    /// They said no at Fastmail.
    Refused,
    /// The permission has ended: signing in again helps.
    Ended,
    Unreachable(String),
    /// Something else that Fastmail said, by its code.
    Failed(String),
}

/// What a sign-in gives, or the use of a refresh key.
#[derive(Debug, Clone)]
pub struct Keys {
    pub access: Token,
    pub lasts: Duration,
    pub refresh: Token,
    /// What was allowed, as the server says it.
    pub scopes: Vec<String>,
}

fn random(n: usize) -> String {
    let mut raw = vec![0; n];
    getrandom::fill(&mut raw).expect("the system's random source failed");
    URL_SAFE_NO_PAD.encode(&raw)
}

/// A sign-in under way.
pub struct SignIn {
    listener: TcpListener,
    server: Server,
    redirect: String,
    verifier: String,
    state: String,
    url: String,
}

/// What the browser brings, read from the first line of its request. None:
/// it is about something else, such as the little picture for its tab.
fn brought(line: &str, state: &str, issuer: &str) -> Option<Result<String, No>> {
    let query = line.strip_prefix("GET ")?.split_whitespace().next()?.strip_prefix(BACK)?.strip_prefix('?')?;
    let all: Vec<(&str, String)> = query.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (k, unescape(v))).collect();
    let get = |k: &str| all.iter().find(|a| a.0 == k).map(|a| a.1.as_str());
    // (Any page can send a browser here. Only Fastmail's answer has the word
    // that this sign-in began with, and nothing else ends it.)
    if get("state") != Some(state) || get("iss").is_some_and(|i| i != issuer) {
        return None;
    }
    Some(match (get("code"), get("error")) {
        (Some(c), None) if !c.is_empty() => Ok(c.to_owned()),
        (_, Some("access_denied")) => Err(No::Refused),
        (_, e) => Err(No::Failed(e.unwrap_or("an answer without a code").to_owned())),
    })
}

impl SignIn {
    pub fn begin(server: &Server, scopes: &str) -> Result<SignIn, No> {
        let here = |e: std::io::Error| No::Failed(e.to_string());
        let listener = TcpListener::bind("127.0.0.1:0").map_err(here)?;
        let redirect = format!("http://127.0.0.1:{}{BACK}", listener.local_addr().map_err(here)?.port());
        let (verifier, state) = (random(48), random(24));
        let challenge = URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier.as_bytes()));
        let url = format!(
            "{}?client_id={}&redirect_uri={}&response_type=code&scope={}&code_challenge={challenge}&code_challenge_method=S256&state={state}&prompt=consent&resource={}",
            server.authorize,
            escape(CLIENT),
            escape(&redirect),
            escape(scopes),
            escape(&server.session)
        );
        Ok(SignIn { listener, server: server.clone(), redirect, verifier, state, url })
    }

    /// Fastmail's page, for the browser. It has no key in it.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Waits until the person has answered there, for 15 minutes at most, or
    /// until `stop`. `page`: what the browser shows then, for yes and for no.
    pub fn wait(self, http: &ureq::Agent, stop: &AtomicBool, page: [&str; 2]) -> Result<Keys, No> {
        self.listener.set_nonblocking(true).map_err(|e| No::Failed(e.to_string()))?;
        let end = Instant::now() + LONGEST;
        let code = loop {
            if stop.load(Ordering::Relaxed) || Instant::now() > end {
                return Err(No::Stopped);
            }
            match self.listener.accept() {
                Ok((c, _)) => {
                    if let Some(r) = self.answer(c, page) {
                        break r?;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(100)),
                Err(e) => return Err(No::Failed(e.to_string())),
            }
        };
        let fields = [("grant_type", "authorization_code"), ("client_id", CLIENT), ("redirect_uri", self.redirect.as_str()), ("code", code.as_str()), ("code_verifier", self.verifier.as_str())];
        keys(net::form(http, &self.server.token, &fields))
    }

    fn answer(&self, c: TcpStream, page: [&str; 2]) -> Option<Result<String, No>> {
        _ = c.set_nonblocking(false);
        _ = c.set_read_timeout(Some(Duration::from_secs(5)));
        let mut line = String::new();
        _ = BufReader::new(&c).read_line(&mut line);
        let r = brought(&line, &self.state, &self.server.issuer);
        let (status, words) = match &r {
            Some(r) => ("200 OK", page[usize::from(r.is_err())]),
            None => ("404 Not Found", ""),
        };
        let body = format!("<!doctype html><meta charset=utf-8><title>Mailroom</title><body style=\"font: 15px system-ui, sans-serif; margin: 3em\"><p>{words}</p></body>");
        _ = (&c).write_all(format!("HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
        r
    }
}

/// The next keys for a refresh key, which is of no use after that.
pub fn renew(http: &ureq::Agent, server: &Server, refresh: &Token) -> Result<Keys, No> {
    keys(net::form(http, &server.token, &[("grant_type", "refresh_token"), ("client_id", CLIENT), ("refresh_token", refresh.bare())]))
}

/// Gives the permission back. It is this computer's alone.
pub fn give_back(http: &ureq::Agent, server: &Server, refresh: &Token) -> Result<(), No> {
    match net::form(http, &server.revoke, &[("client_id", CLIENT), ("token", refresh.bare()), ("token_type_hint", "refresh_token")]) {
        Ok(s) if (200..300).contains(&s.status) => Ok(()),
        Ok(s) => Err(no(&s)),
        Err(e) => Err(No::Unreachable(e)),
    }
}

fn no(s: &Said) -> No {
    match (s.status, s.body["error"].as_str()) {
        (500.., _) | (429, _) => No::Unreachable(format!("it said {}", s.status)),
        // (An account that its administrator has locked for a while.)
        (_, Some("invalid_grant")) if s.body["temporary"] == true => No::Unreachable("the account is locked for now".into()),
        (_, Some("invalid_grant")) => No::Ended,
        (n, e) => No::Failed(format!("{} ({n})", e.unwrap_or("no reason"))),
    }
}

fn keys(r: Result<Said, String>) -> Result<Keys, No> {
    let s = r.map_err(No::Unreachable)?;
    if !(200..300).contains(&s.status) {
        return Err(no(&s));
    }
    let key = |k: &str| s.body[k].as_str().filter(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_graphic())).map(Token::new).ok_or_else(|| No::Failed(format!("an answer without {k}")));
    Ok(Keys {
        access: key("access_token")?,
        lasts: Duration::from_secs(s.body["expires_in"].as_u64().unwrap_or(3600)),
        refresh: key("refresh_token")?,
        scopes: s.body["scope"].as_str().unwrap_or_default().split_whitespace().map(str::to_owned).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The file on the web and what the program sends are the same.
    #[test]
    fn what_fastmail_knows_of_us() {
        let v: serde_json::Value = serde_json::from_str(include_str!("../fastmail.json")).unwrap();
        assert_eq!(v["client_id"], CLIENT);
        assert_eq!(v["redirect_uris"][0], format!("http://127.0.0.1{BACK}"));
    }

    #[test]
    fn only_the_answer_that_was_asked_for() {
        let read = |line: &str| brought(line, "word", "https://api.fastmail.com");
        assert_eq!(read("GET /fastmail?code=a%2Fb&state=word&iss=https%3A%2F%2Fapi.fastmail.com HTTP/1.1"), Some(Ok("a/b".into())));
        assert_eq!(read("GET /fastmail?code=x&state=word HTTP/1.1"), Some(Ok("x".into())));
        assert_eq!(read("GET /fastmail?error=access_denied&state=word HTTP/1.1"), Some(Err(No::Refused)));
        assert_eq!(read("GET /fastmail?error=invalid_scope&state=word HTTP/1.1"), Some(Err(No::Failed("invalid_scope".into()))));
        for other in [
            "GET /favicon.ico HTTP/1.1",
            "GET /fastmail?code=x&state=else HTTP/1.1",
            "GET /fastmail?code=x HTTP/1.1",
            "GET /fastmail?code=x&state=word&iss=https%3A%2F%2Felse.example HTTP/1.1",
            "POST /fastmail?code=x&state=word HTTP/1.1",
            "",
        ] {
            assert_eq!(read(other), None, "{other}");
        }
    }

    #[test]
    fn a_key_is_never_printed() {
        let said = |status, body: serde_json::Value| Ok(Said { status, headers: Vec::new(), body });
        let k = keys(said(200, serde_json::json!({ "access_token": "one", "refresh_token": "two", "expires_in": 60, "scope": "a b" }))).unwrap();
        assert_eq!((k.lasts, k.scopes.len()), (Duration::from_secs(60), 2));
        assert!(!format!("{k:?}").contains("one") && !format!("{k:?}").contains("two"));
        assert_eq!(keys(said(400, serde_json::json!({ "error": "invalid_grant" }))).unwrap_err(), No::Ended);
        assert!(matches!(keys(said(400, serde_json::json!({ "error": "invalid_grant", "temporary": true }))), Err(No::Unreachable(_))));
        assert!(matches!(keys(said(503, serde_json::Value::Null)), Err(No::Unreachable(_))));
        assert!(matches!(keys(said(200, serde_json::json!({ "access_token": "one" }))), Err(No::Failed(_))));
    }
}
