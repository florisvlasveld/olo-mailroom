//! The connection: what the server says of itself, and one request with one
//! or more calls in it, signed and past the guard.

use mailroom_engine::{
    guard::{Mode, Modes},
    mail::Head,
    model::{Place, Role},
    provider::Fault,
};
use olo_sync::{Condvar, Mutex};
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::Arc, time::Duration};

use crate::{
    guard::{self, Knows},
    heads, list, net,
    net::Token,
    text,
};

const CORE: &str = "urn:ietf:params:jmap:core";
const MAIL: &str = "urn:ietf:params:jmap:mail";
const SENDS: &str = "urn:ietf:params:jmap:submission";

/// The number of the refusal of a change that was only for another state.
pub(crate) const MISMATCH: u16 = 409;

/// More requests side by side than this bring nothing.
pub(crate) const ABREAST: usize = 6;
/// How often a request is tried that came at a busy moment, and how much
/// longer each wait is than the one before.
const TRIES: u32 = 6;
const BREATH: Duration = Duration::from_millis(250);

/// Gives the key. `true`: the last one was refused.
pub type Tokens = Box<dyn Fn(bool) -> Result<Token, Fault> + Send + Sync>;

/// What the server says of itself and of the account.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    /// The name that the person signs in with: their address.
    pub username: String,
    /// The key can only read.
    pub read_only: bool,
    pub(crate) account: String,
    api: String,
    download: String,
    upload: Option<String>,
    state: String,
    /// The key can send mail.
    pub sends: bool,
    /// The most bytes of a mail.
    most_mail: u64,
    /// So many mails in one question, and in one change.
    pub(crate) most_get: usize,
    pub(crate) most_set: usize,
    /// So many requests side by side.
    abreast: usize,
}

impl Session {
    /// `from`: the address that it was read at.
    fn read(said: &Value, from: &str) -> Result<Session, Fault> {
        let accounts = &said["accounts"];
        let has_mail = |id: &str| accounts[id]["accountCapabilities"].get(MAIL).is_some();
        let first = || accounts.as_object().into_iter().flatten().map(|a| a.0.as_str()).find(|id| has_mail(id));
        // (A key that was made for something else has no mail.)
        let account = said["primaryAccounts"][MAIL].as_str().or_else(first).ok_or(Fault::NotAllowed)?;
        let most = |k: &str| said["capabilities"][CORE][k].as_u64().unwrap_or(100).clamp(1, 500) as usize;
        let url = |k: &str| may_go(text(said, k), from).ok_or_else(|| Fault::Unreachable("the server sends the key elsewhere".into()));
        Ok(Session {
            username: text(said, "username").to_lowercase(),
            read_only: accounts[account]["isReadOnly"] == true,
            account: account.to_owned(),
            api: url("apiUrl")?,
            download: url("downloadUrl")?,
            upload: url("uploadUrl").ok(),
            sends: accounts[account]["accountCapabilities"].get(SENDS).is_some(),
            most_mail: [said["capabilities"][CORE]["maxSizeUpload"].as_u64(), accounts[account]["accountCapabilities"][MAIL]["maxSizeAttachmentsPerEmail"].as_u64()]
                .into_iter()
                .flatten()
                .min()
                .unwrap_or(25 << 20),
            state: text(said, "state").to_owned(),
            most_get: most("maxObjectsInGet"),
            most_set: most("maxObjectsInSet"),
            abreast: said["capabilities"][CORE]["maxConcurrentRequests"].as_u64().unwrap_or(4).clamp(1, ABREAST as u64) as usize,
        })
    }
}

/// `https`, `api.fastmail.com`, and what comes after.
fn split(url: &str) -> Option<(&str, &str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#', '{']).unwrap_or(rest.len());
    Some((scheme, &rest[..end], &rest[end..]))
}

/// Where a session says that its requests go, if the key may go there. It is
/// for the server it was given for, and for those that Fastmail has files at.
fn may_go(url: &str, from: &str) -> Option<String> {
    let (scheme, host, _) = split(from)?;
    if url.starts_with('/') && !url.starts_with("//") {
        return Some(format!("{scheme}://{host}{url}"));
    }
    let (s, h, path) = split(url)?;
    let fastmails = |h: &str| ["fastmail.com", "fastmailusercontent.com"].iter().any(|f| h == *f || h.strip_suffix(f).is_some_and(|b| b.ends_with('.')));
    if (s, h) == (scheme, host) || (s == "https" && scheme == "https" && fastmails(host) && fastmails(h)) {
        return Some(url.to_owned());
    }
    // (One on this computer is a test's, and may think that it is elsewhere.)
    host.starts_with("127.0.0.1:").then(|| format!("{scheme}://{host}{path}"))
}

/// Lets so many requests out at a time. A server refuses the rest, and one
/// that is refused has to wait longer than one that stands in line.
struct Gate {
    /// Those that are out, and how many may be.
    out: Mutex<(usize, usize)>,
    back: Condvar,
}

impl Gate {
    fn pass<T>(&self, f: impl FnOnce() -> T) -> T {
        let mut o = self.out.lock().unwrap();
        while o.0 >= o.1 {
            o = self.back.wait(o).unwrap();
        }
        o.0 += 1;
        drop(o);
        // (Also when `f` ends by itself.)
        struct Out<'a>(&'a Gate);
        impl Drop for Out<'_> {
            fn drop(&mut self) {
                self.0.out.lock().unwrap().0 -= 1;
                self.0.back.notify_one();
            }
        }
        let _out = Out(self);
        f()
    }

    fn most(&self, n: usize) {
        self.out.lock().unwrap().1 = n;
        self.back.notify_all();
    }
}

pub struct Api {
    gate: Gate,
    agent: olo_net::PerNetwork<ureq::Agent>,
    /// Where the session is read.
    url: String,
    pub(crate) address: String,
    tokens: Tokens,
    mode: Modes,
    session: Mutex<Option<Arc<Session>>>,
    places: Mutex<Option<Arc<Vec<Place>>>>,
    /// What was brought there to become a draft.
    brought: Mutex<BTreeSet<String>>,
}

/// What another call in the same request found.
pub(crate) fn of(call: usize, name: &str, path: &str) -> Value {
    json!({ "resultOf": call.to_string(), "name": name, "path": path })
}

/// Why a call wasn't done.
fn refused(said: &Value) -> Fault {
    let kind = text(said, "type");
    match kind {
        "serverUnavailable" => Fault::Server(503),
        "serverFail" | "serverPartialFail" => Fault::Server(500),
        "rateLimit" => Fault::Wait(None),
        "accountNotFound" | "accountNotSupportedByMethod" => Fault::NotAllowed,
        "cannotCalculateChanges" => Fault::Expired,
        // (A state that this server never gave.)
        "invalidArguments" if said.to_string().contains("sinceState") => Fault::Expired,
        "notFound" | "anchorNotFound" => Fault::Unknown,
        "stateMismatch" => Fault::Refused(MISMATCH, kind.to_owned()),
        _ => Fault::Refused(400, [text(said, "description"), kind].into_iter().find(|t| !t.is_empty()).unwrap_or("no reason").to_owned()),
    }
}

impl Api {
    /// `url`: where the session is. `mode` is asked before every change.
    pub fn new(url: &str, address: &str, tokens: Tokens, mode: Modes) -> Api {
        Api {
            gate: Gate { out: Mutex::new((0, 1)), back: Condvar::new() },
            agent: olo_net::PerNetwork::new(net::agent),
            url: url.to_owned(),
            address: address.to_lowercase(),
            tokens,
            mode,
            session: Mutex::new(None),
            places: Mutex::new(None),
            brought: Mutex::default(),
        }
    }

    /// A key that isn't accepted is asked for anew, once. (Not while it
    /// stands in line: that can take a request of its own.)
    fn signed<T>(&self, f: impl Fn(&Token) -> Result<T, Fault>) -> Result<T, Fault> {
        let t = (self.tokens)(false)?;
        match self.patient(|| f(&t)) {
            Err(Fault::SignIn) => {
                let t = (self.tokens)(true)?;
                self.patient(|| f(&t))
            }
            other => other,
        }
    }

    /// Another program of the person's can be busy there too. What is refused
    /// for that wasn't done, and goes again in a moment.
    fn patient<T>(&self, f: impl Fn() -> Result<T, Fault>) -> Result<T, Fault> {
        for n in 1..TRIES {
            match self.gate.pass(&f) {
                Err(Fault::Wait(Some(1))) => std::thread::sleep(BREATH * n),
                other => return other,
            }
        }
        self.gate.pass(&f)
    }

    pub fn session(&self) -> Result<Arc<Session>, Fault> {
        if let Some(s) = &*self.session.lock().unwrap() {
            return Ok(s.clone());
        }
        let said = self.signed(|t| net::get(&self.agent.get(), &self.url, t).map_err(Fault::Unreachable)?.answer())?;
        let s = Arc::new(Session::read(&said, &self.url)?);
        self.gate.most(s.abreast);
        *self.session.lock().unwrap() = Some(s.clone());
        Ok(s)
    }

    /// Every kind of change may leave now.
    pub(crate) fn may_change(&self) -> bool {
        (self.mode)() == Mode::Everything && !self.session.lock().unwrap().as_ref().is_some_and(|s| s.read_only)
    }

    /// The most bytes of a mail. (Before the server said so, any.)
    /// Whether the key may send, once the server said it.
    pub(crate) fn sends(&self) -> Option<bool> {
        self.session.lock().unwrap().as_ref().map(|s| s.sends)
    }

    pub(crate) fn most_mail(&self) -> u64 {
        self.session.lock().unwrap().as_ref().map_or(u64::MAX, |s| s.most_mail)
    }

    /// Brings the bytes of a mail there. It isn't a mail yet: that is what
    /// `Email/import` makes of it.
    pub(crate) fn upload(&self, raw: &[u8]) -> Result<String, Fault> {
        let s = self.session()?;
        guard::check_mail(&(self.mode)(), raw, self)?;
        let url = s.upload.as_ref().ok_or_else(|| Fault::Refused(400, "the server takes no mail".into()))?.replace("{accountId}", &net::escape(&s.account));
        let said = self.signed(|t| net::bring(&self.agent.get(), &url, t, raw).map_err(Fault::Unreachable)?.answer())?;
        let blob = Some(text(&said, "blobId").to_owned()).filter(|b| !b.is_empty()).ok_or_else(|| Fault::Unreachable("an answer that names nothing".into()))?;
        self.brought.lock().unwrap().insert(blob.clone());
        Ok(blob)
    }

    /// One request. The answers are in the order of the calls, and there is
    /// one of each, or the first thing that went wrong.
    pub(crate) fn call(&self, mut calls: Vec<(&str, Value)>) -> Result<Vec<Value>, Fault> {
        let s = self.session()?;
        for c in &mut calls {
            c.1["accountId"] = json!(s.account);
        }
        guard::check(&(self.mode)(), &calls, self)?;
        let all: Vec<Value> = calls.iter().enumerate().map(|(i, c)| json!([c.0, c.1, i.to_string()])).collect();
        // (A server refuses a word that this key can't use.)
        let sends = calls.iter().any(|c| c.0.starts_with("EmailSubmission/") || c.0.starts_with("Identity/"));
        let using: Vec<&str> = [CORE, MAIL].into_iter().chain(sends.then_some(SENDS)).collect();
        let body = json!({ "using": using, "methodCalls": all });
        let mut said = self.signed(|t| net::post(&self.agent.get(), &s.api, t, &body).map_err(Fault::Unreachable)?.answer()).inspect_err(|f| {
            // (It may answer at another address since.)
            if matches!(f, Fault::Unknown | Fault::NotAllowed) {
                *self.session.lock().unwrap() = None;
            }
        })?;
        if said["sessionState"].as_str().is_some_and(|n| n != s.state) {
            *self.session.lock().unwrap() = None;
        }
        let Value::Array(mut answers) = said["methodResponses"].take() else { return Err(Fault::Unreachable("an answer without answers".into())) };
        let mut out = Vec::with_capacity(calls.len());
        for (i, c) in calls.iter().enumerate() {
            let id = i.to_string();
            let a = answers.iter_mut().find(|a| a[2].as_str() == Some(&id)).ok_or_else(|| Fault::Unreachable(format!("no answer to {}", c.0)))?;
            if a[0] == "error" {
                tracing::debug!("{} was refused: {}", c.0, text(&a[1], "type"));
                return Err(refused(&a[1]));
            }
            out.push(a[1].take());
        }
        Ok(out)
    }

    /// The same for one call.
    pub(crate) fn one(&self, method: &str, a: Value) -> Result<Value, Fault> {
        Ok(self.call(vec![(method, a)])?.remove(0))
    }

    /// The bytes of a mail, or of a part of one. (This only reads.)
    pub(crate) fn load(&self, blob: &str) -> Result<Vec<u8>, Fault> {
        let s = self.session()?;
        let mut url = s.download.clone();
        for (k, v) in [("{accountId}", s.account.as_str()), ("{blobId}", blob), ("{type}", "application/octet-stream"), ("{name}", "mail")] {
            url = url.replace(k, &net::escape(v));
        }
        self.signed(|t| net::load(&self.agent.get(), &url, t))
    }

    /// The labels there are, as they were read last.
    pub(crate) fn places(&self) -> Result<Arc<Vec<Place>>, Fault> {
        if let Some(p) = &*self.places.lock().unwrap() {
            return Ok(p.clone());
        }
        self.read_places()
    }

    pub(crate) fn read_places(&self) -> Result<Arc<Vec<Place>>, Fault> {
        let said = self.one("Mailbox/get", json!({ "ids": null, "properties": ["id", "name", "parentId", "role", "sortOrder"] }))?;
        let p = Arc::new(crate::places::read(&said));
        *self.places.lock().unwrap() = Some(p.clone());
        Ok(p)
    }
}

impl Knows for Api {
    fn me(&self) -> &str {
        &self.address
    }

    fn brought(&self, blob: &str) -> bool {
        self.brought.lock().unwrap().contains(blob)
    }

    fn draft(&self, mail: &str) -> Result<Option<BTreeSet<String>>, Fault> {
        let properties: Vec<&str> = ["mailboxIds", "keywords"].into_iter().chain(heads::PROPERTIES).collect();
        let said = self.one("Email/get", json!({ "ids": [mail], "properties": properties }))?;
        let Some(m) = list(&said, "list").next() else { return Ok(None) };
        let places = crate::set(&m["mailboxIds"]);
        let in_drafts = places.len() == 1 && self.label(&places[0])?.1 == Role::Drafts;
        Ok((in_drafts && m["keywords"]["$draft"] == true).then(|| mailroom_engine::compose::recipients(&heads::lines(m))))
    }

    fn has(&self, mail: &str, label: &str) -> Result<bool, Fault> {
        let said = self.one("Email/get", json!({ "ids": [mail], "properties": ["mailboxIds"] }))?;
        Ok(list(&said, "list").any(|m| m["mailboxIds"][label] == true))
    }

    fn own(&self, mail: &str) -> Result<bool, Fault> {
        let said = self.one("Email/get", json!({ "ids": [mail], "properties": heads::PROPERTIES }))?;
        Ok(list(&said, "list").any(|m| {
            let head = heads::lines(m);
            Head::read(&head).from.email == self.address && mailroom_engine::compose::recipients(&head).into_iter().eq([self.address.clone()])
        }))
    }

    fn label(&self, id: &str) -> Result<(String, Role), Fault> {
        let find = |all: &[Place]| all.iter().find(|p| p.id == id).map(|p| (p.name.clone(), p.role));
        match find(&self.places()?) {
            Some(p) => Ok(p),
            None => find(&self.read_places()?).ok_or(Fault::Unknown),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FROM: &str = "https://api.fastmail.com/jmap/session";

    #[test]
    fn where_the_key_may_go() {
        for (url, may) in [
            ("https://api.fastmail.com/jmap/api/", true),
            ("https://www.fastmailusercontent.com/jmap/download/{accountId}/{blobId}/{name}?type={type}", true),
            ("https://fastmailusercontent.com/", true),
            ("http://api.fastmail.com/jmap/api/", false),
            ("https://api.fastmail.com.boat.example/jmap/api/", false),
            ("https://notfastmail.com/jmap/api/", false),
            ("https://boat.example/.fastmail.com", false),
            ("https://boat.example?.fastmail.com", false),
            ("https://boat.example#.fastmail.com", false),
            ("https://me@boat.example/", false),
            ("//boat.example/jmap", false),
            ("", false),
        ] {
            assert_eq!(may_go(url, FROM).as_deref(), may.then_some(url), "{url}");
        }
        assert_eq!(may_go("/jmap/api", FROM).unwrap(), "https://api.fastmail.com/jmap/api");
        // Another server has only itself, and Fastmail isn't its friend.
        assert_eq!(may_go("https://api.fastmail.com/", "https://mail.boat.example/jmap/session"), None);
        assert_eq!(may_go("https://mail.boat.example:8443/", "https://mail.boat.example/jmap/session"), None);
        // One on this computer never sends a key off it.
        assert_eq!(may_go("https://mail.boat.example/jmap/{blobId}", "http://127.0.0.1:4711/jmap/session").unwrap(), "http://127.0.0.1:4711/jmap/{blobId}");
    }

    #[test]
    fn what_a_session_says() {
        let said = |account: Value| {
            json!({ "username": "Sam@Boat.example", "apiUrl": "/api", "downloadUrl": "/d/{blobId}", "state": "1", "capabilities": { CORE: { "maxObjectsInGet": 4096, "maxObjectsInSet": 20 } },
                "accounts": { "a": { "accountCapabilities": {} }, "b": account }, "primaryAccounts": {} })
        };
        let s = Session::read(&said(json!({ "isReadOnly": true, "accountCapabilities": { MAIL: {} } })), FROM).unwrap();
        assert_eq!((s.username.as_str(), s.account.as_str(), s.read_only, s.most_get, s.most_set), ("sam@boat.example", "b", true, 500, 20));
        // A key that was made for something else.
        assert_eq!(Session::read(&said(json!({ "accountCapabilities": {} })), FROM), Err(Fault::NotAllowed));
    }

    #[test]
    fn why_a_call_was_not_done() {
        assert_eq!(refused(&json!({ "type": "cannotCalculateChanges" })), Fault::Expired);
        assert_eq!(refused(&json!({ "type": "invalidArguments", "arguments": ["sinceState"] })), Fault::Expired);
        assert_eq!(refused(&json!({ "type": "invalidArguments", "description": "No such thing" })), Fault::Refused(400, "No such thing".into()));
        assert_eq!(refused(&json!({ "type": "forbidden" })), Fault::Refused(400, "forbidden".into()));
        assert_eq!(refused(&json!({ "type": "serverFail" })), Fault::Server(500));
    }
}
