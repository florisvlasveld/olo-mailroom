//! A stand-in for Fastmail, for tests and pictures: the invented accounts of
//! the engine with labels, on a port of this computer. It answers the calls
//! that Mailroom makes as RFC 8620 and 8621 describe them, and refuses any
//! word it doesn't know, so that a mistake shows. It can be told to go
//! wrong, and keeps a list of what it was asked.

use std::{
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use mailroom_engine::{
    account,
    mail::Mail,
    model::{Place, Role, Shown},
    provider::{Alias, Mark},
    standin::{
        Happened, Mailbox, World, hex, number, parts,
        told::{self, told},
    },
};
use olo_sync::Mutex;
use serde_json::{Map, Value, json};

use crate::{list, names, text};

/// So many requests side by side, and no more.
const ABREAST: usize = 3;

/// What goes wrong next.
#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    /// The connection closes, and nothing was done.
    Away,
    /// It is done, and the answer never comes.
    Lost,
    /// This status for the whole request.
    Status(u16),
    /// The call is refused, with this word for why.
    No(String),
}

struct Inner {
    world: Arc<Mutex<World>>,
    /// Keys and whose they are.
    keys: Mutex<HashMap<String, String>>,
    /// Those that can only read.
    reads: AtomicBool,
    faults: Mutex<Vec<(String, Fault)>>,
    /// The mails that were sent, by account.
    went: Mutex<BTreeMap<String, Vec<String>>>,
    /// The bytes that were brought.
    blobs: Mutex<BTreeMap<String, Vec<u8>>>,
    /// The keys can send.
    sends: AtomicBool,
    /// What is sent stays among the drafts, until it is taken out of there.
    leaves: AtomicBool,
    /// Its state says nothing: it stays the same whatever is sent.
    still: AtomicBool,
    asked: Mutex<Vec<(String, Value)>>,
    /// At most so many mails in one question, and in one change.
    most: Mutex<(usize, usize)>,
    given: Mutex<u64>,
    /// Requests at this moment, and the most there ever were.
    now: Mutex<(usize, usize)>,
    stop: AtomicBool,
}

/// The server: gone when dropped.
pub struct Standin {
    inner: Arc<Inner>,
    port: u16,
}

impl Drop for Standin {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::Relaxed);
        // (Its loop waits for a connection: here is one.)
        _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

/// What the server calls a mail and its conversation.
pub fn called(b: &Mailbox, n: u64) -> (String, String) {
    (format!("M{}", hex(n)), format!("T{}", hex(b.messages[&n].thread)))
}

fn mail_of(b: &Mailbox, id: &str) -> Option<u64> {
    number(id.strip_prefix('M')?).filter(|n| b.messages.contains_key(n))
}

/// An invented account as Fastmail would have it: each mail has all of its
/// own labels, and one that has none is in the archive. (The inbox keeps the
/// name that scripts know it by.)
pub fn labels(b: &mut Mailbox) {
    let place = |id: &str, name: &str, role| Place { id: id.into(), name: name.into(), role, alone: false, shown: Shown::Always, unlisted: false, colour: None };
    let theirs = [
        ("INBOX", "Inbox", Role::Inbox),
        ("DRAFT", "Drafts", Role::Drafts),
        ("SENT", "Sent", Role::Sent),
        ("", "Archive", Role::Archive),
        ("SPAM", "Spam", Role::Spam),
        ("TRASH", "Trash", Role::Trash),
    ];
    let mut ids: BTreeMap<String, String> = BTreeMap::new();
    let mut places = Vec::new();
    for (i, (old, name, role)) in theirs.into_iter().enumerate() {
        let id = if role == Role::Inbox { old.to_owned() } else { format!("P{i}") };
        places.push(place(&id, name, role));
        ids.insert(old.into(), id);
    }
    for p in b.places.iter().filter(|p| p.role == Role::Own) {
        let id = format!("P{}", places.len());
        places.push(place(&id, &p.name, Role::Own));
        ids.insert(p.id.clone(), id);
    }
    for k in b.messages.values_mut() {
        // In Trash, in Spam and as a draft it has no other.
        let away = ["TRASH", "SPAM", "DRAFT"].into_iter().find(|a| k.places.contains(*a));
        let mut now: BTreeSet<String> = match away {
            Some(a) => [ids[a].clone()].into(),
            None => k.places.iter().filter_map(|p| ids.get(p).cloned()).collect(),
        };
        if now.is_empty() {
            now.insert(ids[""].clone());
        }
        k.places = now;
    }
    b.places = places;
    b.history.clear();
}

impl Standin {
    /// `world`: its accounts have labels already ([`labels`]).
    pub fn start(world: Arc<Mutex<World>>) -> std::io::Result<Standin> {
        let on = TcpListener::bind("127.0.0.1:0")?;
        let port = on.local_addr()?.port();
        let inner = Arc::new(Inner {
            world,
            keys: Mutex::default(),
            reads: AtomicBool::new(false),
            faults: Mutex::default(),
            went: Mutex::default(),
            blobs: Mutex::default(),
            sends: AtomicBool::new(true),
            leaves: AtomicBool::new(false),
            still: AtomicBool::new(false),
            asked: Mutex::default(),
            most: Mutex::new((500, 500)),
            given: Mutex::new(0),
            now: Mutex::default(),
            stop: AtomicBool::new(false),
        });
        let i = inner.clone();
        std::thread::spawn(move || {
            for s in on.incoming().flatten() {
                if i.stop.load(Ordering::Relaxed) {
                    return;
                }
                let i = i.clone();
                std::thread::spawn(move || {
                    let Ok(mut out) = s.try_clone() else { return };
                    _ = s.set_nodelay(true);
                    let mut read = BufReader::new(s);
                    while i.one(&mut read, &mut out, port).is_some() {}
                });
            }
        });
        Ok(Standin { inner, port })
    }

    /// `http://127.0.0.1:PORT`.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Where its session is.
    pub fn session(&self) -> String {
        self.url() + "/jmap/session"
    }

    /// A key for this account, as the person would make one in the settings
    /// of Fastmail.
    pub fn key(&self, address: &str) -> String {
        let mut n = self.inner.given.lock().unwrap();
        *n += 1;
        let key = format!("fmu1-standin-{n}-{}", address.replace('@', "-at-"));
        self.inner.keys.lock().unwrap().insert(key.clone(), address.to_owned());
        key
    }

    /// Signs in to all of its accounts, as the person would from Mailroom, and
    /// says what a program needs to find them there. The list and the keys go
    /// in `folder`. With `wait` only Olo has them so far, with a password that
    /// opens nothing here.
    pub fn sign_in(&self, folder: &Path, wait: bool) -> std::io::Result<Vec<(&'static str, String)>> {
        let at = |name: &str| folder.join(name);
        let all: Vec<String> = self.inner.world.lock().unwrap().boxes.keys().cloned().collect();
        let (ours, theirs) = if wait { (&[][..], &all[..]) } else { (&all[..], &[][..]) };
        let list = |v: Vec<Value>| serde_json::to_vec_pretty(&v);
        std::fs::write(at("fastmail-accounts.json"), list(theirs.iter().map(|a| json!({ "address": a, "services": ["mail"] })).collect())?)?;
        std::fs::write(at("mailroom-accounts.json"), list(ours.iter().map(|a| json!({ "address": a, "since": 1 })).collect())?)?;
        std::fs::create_dir_all(at("mailroom-secrets/fastmail"))?;
        for a in ours {
            std::fs::write(at("mailroom-secrets/fastmail").join(format!("{a}.json")), json!({ "token": self.key(a) }).to_string())?;
        }
        let named = |name: &str| at(name).to_string_lossy().into_owned();
        Ok(vec![
            (account::FASTMAIL, self.url()),
            (account::OURS, named("mailroom-accounts.json")),
            (account::SECRETS, named("mailroom-secrets")),
            ("OLO_FASTMAIL_ACCOUNTS", named("fastmail-accounts.json")),
            ("OLO_FASTMAIL_SECRETS", named("fastmail-secrets")),
        ])
    }

    /// The keys given so far are no longer good.
    pub fn end_keys(&self) {
        self.inner.keys.lock().unwrap().clear();
    }

    /// All keys can only read, or can do more again.
    pub fn only_read(&self, yes: bool) {
        self.inner.reads.store(yes, Ordering::Relaxed);
    }

    /// At most so many mails in one question, and in one change.
    pub fn most(&self, get: usize, set: usize) {
        *self.inner.most.lock().unwrap() = (get, set);
    }

    /// The next request that has `call` in it ends like this: a method, or a
    /// part of the address. Empty: any request.
    pub fn fault(&self, call: &str, f: Fault) {
        self.inner.faults.lock().unwrap().push((call.to_owned(), f));
    }

    /// All keys can send, or no longer.
    pub fn sends(&self, yes: bool) {
        self.inner.sends.store(yes, Ordering::Relaxed);
    }

    /// The next mails that are sent stay among the drafts, or no longer.
    pub fn leaves(&self, yes: bool) {
        self.inner.leaves.store(yes, Ordering::Relaxed);
    }

    /// From now on its state stays the same whatever is sent.
    pub fn still(&self) {
        self.inner.still.store(true, Ordering::Relaxed);
    }

    /// Another program of this account sends a mail.
    pub fn another_sends(&self, address: &str) {
        self.inner.went.lock().unwrap().entry(address.to_owned()).or_default().push("elsewhere".into());
    }

    /// The most requests that there were side by side.
    pub fn abreast(&self) -> usize {
        self.inner.now.lock().unwrap().1
    }

    /// The calls since the last time.
    pub fn asked(&self) -> Vec<(String, Value)> {
        std::mem::take(&mut self.inner.asked.lock().unwrap())
    }

    /// What a script can tell it while it runs:
    ///
    /// - What every stand-in can be told (`mailroom_engine::standin::told`).
    /// - `{"fault": {"call", "kind": "away"|"lost"|"status"|"no", "status",
    ///   "why"}}`: see [`Fault`].
    /// - `{"clear": true}`: no fault that waits comes any more.
    /// - `{"asked": true}`: the calls since the last time. One that met a
    ///   fault isn't among them.
    /// - `{"end_keys": true}`: the person took the keys back.
    /// - `{"key": "sam@boat.example"}`: another key, as [`Standin::key`].
    /// - `{"only_read": true}`: all keys can only read, or no longer.
    /// - `{"sends": false}`: no key can send, or each can again.
    pub fn told(&self, v: &Value) -> Value {
        if let Some(f) = v.get("fault") {
            let fault = match told::text(f, "kind") {
                "away" => Fault::Away,
                "lost" => Fault::Lost,
                "status" => Fault::Status(f["status"].as_u64().unwrap_or(500) as u16),
                _ => Fault::No(told::text(f, "why").into()),
            };
            self.fault(told::text(f, "call"), fault);
        }
        if v["clear"] == true {
            self.inner.faults.lock().unwrap().clear();
        }
        if v["end_keys"] == true {
            self.end_keys();
        }
        if let Some(yes) = v["only_read"].as_bool() {
            self.only_read(yes);
        }
        if let Some(yes) = v["sends"].as_bool() {
            self.sends(yes);
        }
        if let Some(address) = v["key"].as_str() {
            return json!({ "key": self.key(address) });
        }
        if v["asked"] == true {
            return json!(self.asked());
        }
        told(&mut self.inner.world.lock().unwrap(), v, |_, _| ()).unwrap_or_else(|| json!({ "ok": true }))
    }
}

/// One request that is being answered.
struct Busy<'a>(&'a Mutex<(usize, usize)>);

impl Busy<'_> {
    fn begin(all: &Mutex<(usize, usize)>) -> Busy<'_> {
        let mut n = all.lock().unwrap();
        n.0 += 1;
        n.1 = n.1.max(n.0);
        drop(n);
        Busy(all)
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.lock().unwrap().0 -= 1;
    }
}

/// Why a call isn't done.
fn no(kind: &str, why: impl Into<String>) -> Value {
    json!({ "type": kind, "description": why.into() })
}

type Answer = Result<Value, Value>;

impl Inner {
    fn one(&self, read: &mut BufReader<TcpStream>, write: &mut TcpStream, port: u16) -> Option<()> {
        let mut line = String::new();
        if read.read_line(&mut line).unwrap_or(0) == 0 || self.stop.load(Ordering::Relaxed) {
            return None;
        }
        let mut words = line.split_whitespace();
        let (method, target) = (words.next().unwrap_or("").to_owned(), words.next().unwrap_or("").to_owned());
        let (mut length, mut auth) = (0usize, String::new());
        loop {
            let mut h = String::new();
            if read.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                break;
            }
            if let Some((k, v)) = h.split_once(':') {
                match k.to_ascii_lowercase().as_str() {
                    "content-length" => length = v.trim().parse().unwrap_or(0),
                    "authorization" => auth = v.trim().to_owned(),
                    _ => {}
                }
            }
        }
        let mut body = vec![0; length.min(64 << 20)];
        read.read_exact(&mut body).ok()?;
        let mut send = |status: u16, kind: &str, body: &[u8]| {
            let head = format!("HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n", body.len());
            // (In one piece: two would wait for each other.)
            write.write_all(&[head.as_bytes(), body].concat()).ok()
        };
        let problem = |status: u16| json!({ "type": "about:blank", "status": status, "detail": "The server is told to say this" }).to_string();
        let (bytes, body): (Vec<u8>, Value) = if target.starts_with("/jmap/upload/") { (body, Value::Null) } else { (Vec::new(), serde_json::from_slice(&body).unwrap_or_default()) };
        let fault = {
            let calls: Vec<&str> = list(&body, "methodCalls").filter_map(|c| c[0].as_str()).collect();
            let mut all = self.faults.lock().unwrap();
            let hit = all.iter().position(|(c, _)| c.is_empty() || calls.contains(&c.as_str()) || (c.starts_with('/') && target.contains(c.as_str())));
            hit.map(|i| all.remove(i))
        };
        let _busy = Busy::begin(&self.now);
        if self.now.lock().unwrap().0 > ABREAST {
            let said = json!({ "type": "urn:ietf:params:jmap:error:limit", "limit": "maxConcurrentRequests", "status": 400 });
            return send(400, "application/problem+json", said.to_string().as_bytes());
        }
        match &fault {
            Some((_, Fault::Away)) => return None,
            Some((_, Fault::Status(n))) => return send(*n, "application/problem+json", problem(*n).as_bytes()),
            _ => {}
        }
        let Some(who) = auth.strip_prefix("Bearer ").and_then(|k| self.keys.lock().unwrap().get(k).cloned()) else { return send(401, "application/problem+json", problem(401).as_bytes()) };
        let account = format!("u{}", who.len());
        let json = "application/json;charset=utf-8";
        if (method.as_str(), target.as_str()) == ("GET", "/jmap/session") {
            let (get, set) = *self.most.lock().unwrap();
            let mut can = json!({ "urn:ietf:params:jmap:mail": { "maxSizeAttachmentsPerEmail": 50 << 20 } });
            if self.sends.load(Ordering::Relaxed) {
                can["urn:ietf:params:jmap:submission"] = json!({ "maxDelayedSend": 0, "submissionExtensions": {} });
            }
            // (Fastmail names other servers than the one that is asked. Here
            // they are names that nobody has.)
            let said = json!({
                "username": who, "state": "session-1", "apiUrl": "https://api.standin.example/jmap/api/",
                "downloadUrl": "https://files.standin.example/jmap/download/{accountId}/{blobId}/{name}?type={type}", "uploadUrl": format!("http://127.0.0.1:{port}/jmap/upload/{{accountId}}/"),
                "capabilities": { "urn:ietf:params:jmap:core": { "maxSizeUpload": 35 << 20, "maxObjectsInGet": get, "maxObjectsInSet": set, "maxCallsInRequest": 16, "maxConcurrentRequests": ABREAST }, "urn:ietf:params:jmap:mail": {} },
                "accounts": { &account: { "name": who, "isPersonal": true, "isReadOnly": self.reads.load(Ordering::Relaxed), "accountCapabilities": can } },
                "primaryAccounts": { "urn:ietf:params:jmap:mail": account },
            });
            return send(200, json, said.to_string().as_bytes());
        }
        if let Some(blob) = target.strip_prefix(&format!("/jmap/download/{account}/")).and_then(|t| t.split('/').next()).filter(|_| method == "GET") {
            let found = self.world.lock().unwrap().boxes.get(&who).and_then(|b| download(b, blob));
            return match found {
                Some(bytes) => send(200, "application/octet-stream", &bytes),
                None => send(404, "application/problem+json", problem(404).as_bytes()),
            };
        }
        if (method.as_str(), target.as_str()) == ("POST", &format!("/jmap/upload/{account}/")) {
            if self.reads.load(Ordering::Relaxed) {
                return send(403, "application/problem+json", problem(403).as_bytes());
            }
            self.asked.lock().unwrap().push(("upload/set".into(), json!({ "size": bytes.len() })));
            let mut all = self.blobs.lock().unwrap();
            let id = format!("B{}", all.len());
            let said = json!({ "accountId": account, "blobId": id, "type": "message/rfc822", "size": bytes.len() });
            all.insert(id, bytes);
            return if matches!(fault, Some((_, Fault::Lost))) { None } else { send(201, json, said.to_string().as_bytes()) };
        }
        if (method.as_str(), target.as_str()) != ("POST", "/jmap/api/") {
            return send(404, "application/problem+json", problem(404).as_bytes());
        }
        let mut done: Vec<(String, String, Value)> = Vec::new();
        for c in list(&body, "methodCalls") {
            let (name, id) = (c[0].as_str().unwrap_or(""), c[2].as_str().unwrap_or(""));
            let refused = fault.as_ref().and_then(|(f, w)| if let Fault::No(w) = w { (f.is_empty() || f == name).then(|| no(w, "The server is told to say this")) } else { None });
            let answer = match (refused, looked_up(&c[1], &done)) {
                (Some(r), _) | (None, Err(r)) => Err(r),
                (None, Ok(a)) => {
                    self.asked.lock().unwrap().push((name.into(), Value::Object(a.clone())));
                    self.call(&who, &account, name, a)
                }
            };
            done.push(match answer {
                Ok(a) => (name.into(), id.into(), a),
                Err(e) => ("error".into(), id.into(), e),
            });
        }
        if let Some((_, Fault::Lost)) = fault {
            return None;
        }
        let answers: Vec<Value> = done.into_iter().map(|(n, id, a)| json!([n, a, id])).collect();
        send(200, json, json!({ "methodResponses": answers, "sessionState": "session-1" }).to_string().as_bytes())
    }

    fn went(&self, who: &str) -> Vec<String> {
        self.went.lock().unwrap().get(who).cloned().unwrap_or_default()
    }

    fn state(&self, went: usize) -> String {
        if self.still.load(Ordering::Relaxed) { "0".into() } else { went.to_string() }
    }

    /// What was brought becomes a mail.
    fn import(&self, b: &mut Mailbox, new: &Value) -> Answer {
        let raw = self.blobs.lock().unwrap().get(text(new, "blobId")).cloned().ok_or_else(|| no("blobNotFound", ""))?;
        let drafts = b.places.iter().find(|p| p.role == Role::Drafts).map(|p| p.id.clone());
        if new["mailboxIds"] != json!({ drafts.unwrap_or_default(): true }) || new["keywords"] != json!({ "$draft": true, "$seen": true }) {
            return Err(no("invalidProperties", "Only drafts are made here"));
        }
        let at = text(new, "receivedAt").parse::<jiff::Timestamp>().map_err(|_| no("invalidProperties", "receivedAt"))?.as_millisecond();
        if let Some(n) = b.order.iter().map(|o| o.1).find(|n| b.messages[n].at == at && b.raw(*n).is_some_and(|r| r == raw)) {
            let mut why = no("alreadyExists", "");
            why["existingId"] = json!(called(b, n).0);
            return Err(why);
        }
        let n = b.import(Role::Drafts, b.belongs(&raw), &raw, at);
        let (id, thread) = called(b, n);
        Ok(json!({ "id": id, "blobId": text(new, "blobId"), "threadId": thread, "size": raw.len() }))
    }

    /// Sends a mail that is there.
    fn submit(&self, w: &mut World, who: &str, account: &str, a: &Value) -> Answer {
        if !self.sends.load(Ordering::Relaxed) {
            return Err(no("unknownMethod", "This key can’t send"));
        }
        let mut went = self.went.lock().unwrap();
        let went = went.entry(who.to_owned()).or_default();
        let old = self.state(went.len());
        if a["ifInState"].as_str().is_some_and(|s| s != old) {
            return Err(no("stateMismatch", ""));
        }
        let new = &a["create"]["send"];
        let b = w.boxes.get_mut(who).ok_or_else(|| no("accountNotFound", ""))?;
        let mail = mail_of(b, text(new, "emailId")).and_then(|n| Some((n, b.raw(n)?)));
        let to: BTreeSet<String> = list(&new["envelope"], "rcptTo").map(|r| text(r, "email").to_owned()).collect();
        let from = text(&new["envelope"]["mailFrom"], "email");
        let knows =
            b.aliases.iter().enumerate().any(|(i, x)| text(new, "identityId") == format!("I{i}") && x.who.email == from) || (text(new, "identityId") == "I-all" && from.ends_with("@boat.example"));
        let bad: Vec<&String> = to.iter().filter(|t| t.starts_with("nobody@")).collect();
        let why = match &mail {
            None => Some(no("invalidProperties", "emailId")),
            Some(_) if !knows => Some(no("forbiddenFrom", "You may not write from this address")),
            Some(_) if to.is_empty() => Some(no("noRecipients", "")),
            Some(_) if !bad.is_empty() => Some(json!({ "type": "invalidRecipients", "description": "There is nobody by this name", "invalidRecipients": bad })),
            Some(_) => None,
        };
        let at = mailroom_engine::clock::now().timestamp().as_millisecond();
        let (Some((n, raw)), None) = (mail, &why) else { return Ok(json!({ "accountId": account, "oldState": old, "newState": old, "created": null, "notCreated": { "send": why } })) };
        b.sent.push((n, to.clone()));
        went.push(text(new, "emailId").to_owned());
        if !self.leaves.load(Ordering::Relaxed) {
            update(b, text(new, "emailId"), &a["onSuccessUpdateEmail"]["#send"])?;
        }
        w.arrives(&raw, to.iter(), at);
        Ok(
            json!({ "accountId": account, "oldState": old, "newState": self.state(went.len()), "created": { "send": { "id": format!("S{}", went.len() - 1), "undoStatus": "final" } }, "notCreated": null }),
        )
    }

    fn call(&self, who: &str, account: &str, name: &str, mut a: Map<String, Value>) -> Answer {
        if a.remove("accountId") != Some(json!(account)) {
            return Err(no("accountNotFound", ""));
        }
        let mut w = self.world.lock().unwrap();
        if name == "EmailSubmission/set" && !self.reads.load(Ordering::Relaxed) {
            return self.submit(&mut w, who, account, &Value::Object(a));
        }
        let Some(b) = w.boxes.get_mut(who) else { return Err(no("accountNotFound", "")) };
        let (get, most) = *self.most.lock().unwrap();
        if (name.starts_with("Identity/") || name.starts_with("EmailSubmission/")) && !self.sends.load(Ordering::Relaxed) {
            return Err(no("unknownMethod", "This key can’t send"));
        }
        if (name.ends_with("/set") || name.ends_with("/import")) && self.reads.load(Ordering::Relaxed) {
            return Err(no("accountReadOnly", "This key can only read"));
        }
        let only = |all: &[&str]| match a.keys().find(|k| !all.contains(&k.as_str())) {
            Some(k) => Err(no("invalidArguments", format!("What is {k}?"))),
            None => Ok(()),
        };
        let a_ = Value::Object(a.clone());
        let few = |ids: usize| if ids > get { Err(no("requestTooLarge", "")) } else { Ok(()) };
        match name {
            "Mailbox/get" => {
                only(&["ids", "properties"])?;
                Ok(json!({ "accountId": account, "state": "1", "list": b.places.iter().map(|p| cut(mailbox(b, p), &a_)).collect::<Vec<_>>(), "notFound": [] }))
            }
            "Mailbox/set" => {
                only(&["create", "update", "destroy", "onDestroyRemoveEmails"])?;
                Ok(if a_["create"].is_object() { make(b, &a_) } else { other(b, &a_) })
            }
            "Thread/get" => {
                only(&["ids"])?;
                let ids = names(&a_, "ids");
                few(ids.len())?;
                let mut all: Vec<Value> = Vec::new();
                for id in ids {
                    let mails: Vec<String> = id.strip_prefix('T').and_then(number).map(|t| b.thread(t)).unwrap_or_default().into_iter().map(|n| called(b, n).0).collect();
                    if !mails.is_empty() {
                        // (In no order: nobody may count on one.)
                        all.insert(0, json!({ "id": id, "emailIds": mails }));
                    }
                }
                Ok(json!({ "accountId": account, "state": b.change.to_string(), "list": all, "notFound": [] }))
            }
            "Email/get" => {
                only(&["ids", "properties", "bodyProperties"])?;
                let ids = names(&a_, "ids");
                few(ids.len())?;
                let (mut all, mut gone) = (Vec::new(), Vec::new());
                for id in ids {
                    match mail_of(b, &id) {
                        Some(n) => all.insert(0, email(b, n, &a_)?),
                        None => gone.push(id),
                    }
                }
                Ok(json!({ "accountId": account, "state": b.change.to_string(), "list": all, "notFound": gone }))
            }
            "Email/query" => {
                only(&["filter", "sort", "position", "anchor", "anchorOffset", "limit", "collapseThreads", "calculateTotal"])?;
                query(b, &a_)
            }
            "Email/changes" => {
                only(&["sinceState", "maxChanges"])?;
                changes(b, &a_)
            }
            "Email/import" => {
                only(&["emails"])?;
                let (mut yes, mut not) = (Map::new(), Map::new());
                for (k, new) in a_["emails"].as_object().into_iter().flatten() {
                    match self.import(b, new) {
                        Ok(v) => yes.insert(k.clone(), v),
                        Err(why) => not.insert(k.clone(), why),
                    };
                }
                Ok(json!({ "accountId": account, "oldState": null, "newState": b.change.to_string(), "created": yes, "notCreated": not }))
            }
            "Identity/get" => {
                only(&["ids"])?;
                // (And one for every address of the boat's domain.)
                let mut all: Vec<Value> = b.aliases.iter().enumerate().map(|(i, a)| identity(i, a)).collect();
                all.push(json!({ "id": "I-all", "name": "", "email": "*@boat.example", "replyTo": null, "bcc": null, "textSignature": "", "htmlSignature": "", "mayDelete": false }));
                Ok(json!({ "accountId": account, "state": "1", "list": all, "notFound": [] }))
            }
            "EmailSubmission/get" => {
                only(&["ids"])?;
                Ok(json!({ "accountId": account, "state": self.state(self.went(who).len()), "list": [], "notFound": a_["ids"] }))
            }
            "EmailSubmission/query" => {
                only(&["filter"])?;
                let asked = names(&a_["filter"], "emailIds");
                let ids: Vec<String> = self.went(who).iter().enumerate().filter(|(_, m)| asked.contains(m)).map(|(i, _)| format!("S{i}")).collect();
                Ok(json!({ "accountId": account, "queryState": "1", "ids": ids, "position": 0 }))
            }
            "Email/set" if a_["destroy"].is_array() => {
                only(&["destroy"])?;
                let (mut yes, mut not) = (Vec::new(), Map::new());
                for id in names(&a_, "destroy") {
                    match mail_of(b, &id) {
                        Some(n) => {
                            b.remove(n);
                            yes.push(id);
                        }
                        None => _ = not.insert(id, no("notFound", "")),
                    }
                }
                Ok(json!({ "accountId": account, "newState": b.change.to_string(), "destroyed": yes, "notDestroyed": not }))
            }
            "Email/set" => {
                only(&["update"])?;
                let all = a_["update"].as_object().cloned().unwrap_or_default();
                if all.len() > most {
                    return Err(no("requestTooLarge", ""));
                }
                let (mut yes, mut not) = (Map::new(), Map::new());
                for (id, patch) in all {
                    match update(b, &id, &patch) {
                        Ok(()) => yes.insert(id, Value::Null),
                        Err(why) => not.insert(id, why),
                    };
                }
                Ok(json!({ "accountId": account, "newState": b.change.to_string(), "updated": yes, "notUpdated": not }))
            }
            _ => Err(no("unknownMethod", name)),
        }
    }
}

/// `#ids` is what an earlier call found.
fn identity(i: usize, a: &Alias) -> Value {
    let reply = a.reply_to.as_ref().map(|r| json!([{ "name": r.name, "email": r.email }]));
    json!({ "id": format!("I{i}"), "name": a.who.name, "email": a.who.email, "replyTo": reply, "bcc": null, "textSignature": "", "htmlSignature": a.signature, "mayDelete": true })
}

fn looked_up(a: &Value, done: &[(String, String, Value)]) -> Result<Map<String, Value>, Value> {
    let mut out = Map::new();
    for (k, v) in a.as_object().into_iter().flatten() {
        let Some(k) = k.strip_prefix('#') else {
            out.insert(k.clone(), v.clone());
            continue;
        };
        let from = done.iter().find(|d| d.1 == text(v, "resultOf") && d.0 == text(v, "name")).ok_or_else(|| no("invalidResultReference", ""))?;
        let mut at = vec![&from.2];
        let mut many = false;
        for step in text(v, "path").split('/').skip(1) {
            if step == "*" {
                many = true;
                at = at.into_iter().flat_map(|x| x.as_array().into_iter().flatten()).collect();
            } else {
                at = at.into_iter().filter_map(|x| x.get(step)).collect();
            }
        }
        // (What several have is one list.)
        let found = if many {
            json!(at.iter().flat_map(|x| x.as_array().cloned().unwrap_or_else(|| vec![(*x).clone()])).collect::<Vec<_>>())
        } else {
            at.first().map(|x| (*x).clone()).ok_or_else(|| no("invalidResultReference", ""))?
        };
        let mut had = BTreeSet::new();
        let found: Vec<Value> = found.as_array().into_iter().flatten().filter(|x| had.insert(x.to_string())).cloned().collect();
        out.insert(k.to_owned(), json!(found));
    }
    Ok(out)
}

/// Only what was asked for.
fn cut(mut v: Value, a: &Value) -> Value {
    if let (Some(o), true) = (v.as_object_mut(), a["properties"].is_array()) {
        let some = names(a, "properties");
        o.retain(|k, _| k == "id" || some.contains(k));
    }
    v
}

fn mailbox(b: &Mailbox, p: &Place) -> Value {
    let above = p.name.rsplit_once('/').and_then(|(a, last)| Some((b.places.iter().find(|q| q.name == a)?, last)));
    let role = match p.role {
        Role::Inbox => json!("inbox"),
        Role::Drafts => json!("drafts"),
        Role::Sent => json!("sent"),
        Role::Archive => json!("archive"),
        Role::Spam => json!("junk"),
        Role::Trash => json!("trash"),
        _ => Value::Null,
    };
    json!({ "id": p.id, "name": above.map_or(p.name.as_str(), |a| a.1), "parentId": above.map(|a| a.0.id.clone()), "role": role, "sortOrder": 10, "isSubscribed": true })
}

fn make(b: &mut Mailbox, a: &Value) -> Value {
    let (mut yes, mut not) = (Map::new(), Map::new());
    for (k, new) in a["create"].as_object().into_iter().flatten() {
        let above = match new["parentId"].as_str() {
            None => Some(String::new()),
            Some(p) => b.places.iter().find(|q| q.id == p).map(|q| q.name.clone() + "/"),
        };
        let name = above.map(|a| a + text(new, "name"));
        let known = new.as_object().is_some_and(|n| n.keys().all(|k| matches!(k.as_str(), "name" | "parentId" | "isSubscribed")));
        match name.filter(|n| known && !text(new, "name").is_empty() && !b.places.iter().any(|p| p.name.eq_ignore_ascii_case(n))) {
            Some(name) => {
                let id = format!("P{}", b.places.len());
                b.places.push(Place { id: id.clone(), name, role: Role::Own, alone: false, shown: Shown::Always, unlisted: false, colour: None });
                yes.insert(k.clone(), json!({ "id": id }));
            }
            None => _ = not.insert(k.clone(), no("invalidProperties", "There is one with this name")),
        }
    }
    json!({ "oldState": "1", "newState": "1", "created": yes, "notCreated": not })
}

/// Another name for a label, or none at all any more.
fn other(b: &mut Mailbox, a: &Value) -> Value {
    let (mut renamed, mut kept, mut gone, mut stay) = (Map::new(), Map::new(), Vec::new(), Map::new());
    let whole = |b: &Mailbox, id: &str| b.places.iter().find(|p| p.id == id).map(|p| p.name.clone());
    for (id, patch) in a["update"].as_object().into_iter().flatten() {
        let Some(was) = whole(b, id) else {
            kept.insert(id.clone(), no("notFound", ""));
            continue;
        };
        let name = was.rsplit_once('/').map_or(String::new(), |w| format!("{}/", w.0)) + text(patch, "name");
        if text(patch, "name").is_empty() || b.places.iter().any(|p| p.id != *id && p.name.eq_ignore_ascii_case(&name)) {
            kept.insert(id.clone(), no("invalidProperties", "There is one with this name"));
        } else {
            b.call(id, &name, false);
            renamed.insert(id.clone(), Value::Null);
        }
    }
    for id in names(a, "destroy") {
        let Some(was) = whole(b, &id) else {
            stay.insert(id, no("notFound", ""));
            continue;
        };
        if b.places.iter().any(|p| p.name.starts_with(&format!("{was}/"))) {
            stay.insert(id, no("mailboxHasChild", ""));
        } else if a["onDestroyRemoveEmails"] != true && b.messages.values().any(|k| k.places.contains(&id)) {
            stay.insert(id, no("mailboxHasEmail", ""));
        } else {
            b.drop_place(&id);
            gone.push(id);
        }
    }
    json!({ "oldState": "1", "newState": "1", "updated": renamed, "notUpdated": kept, "destroyed": gone, "notDestroyed": stay })
}

/// Its headers as they are in the mail, each with the space before it.
/// (With the line ends in them, as they are in the mail.)
fn headers(raw: &[u8]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for l in parts::halves(raw).0.split("\r\n") {
        match (l.starts_with([' ', '\t']), out.last_mut(), l.split_once(':')) {
            (true, Some(last), _) => last.1.push_str(&format!("\r\n{l}")),
            (_, _, Some((k, v))) => out.push((k.to_owned(), v.to_owned())),
            _ => {}
        }
    }
    out
}

/// The part with this name (`1.2`), with its headers.
fn part<'a>(raw: &'a [u8], id: &str) -> Option<&'a [u8]> {
    let mut at = raw;
    for n in id.split('.').filter(|n| !n.is_empty()) {
        let (head, body) = parts::halves(at);
        at = parts::parts(parts::value(head, "Content-Type"), body).get(n.parse::<usize>().ok()?.checked_sub(1)?).copied()?;
    }
    Some(at)
}

/// `Gxxx` is a mail, and `Gxxx-1-2` a part of it.
fn download(b: &Mailbox, blob: &str) -> Option<Vec<u8>> {
    let (n, id) = blob.strip_prefix('G')?.split_once('-').map_or((blob.strip_prefix('G')?, None), |(n, id)| (n, Some(id)));
    let raw = b.raw(number(n)?)?;
    match id {
        None => Some(raw),
        Some(id) => {
            let (head, body) = parts::halves(part(&raw, &if id == "0" { String::new() } else { id.replace('-', ".") })?);
            Some(parts::plain(head, body))
        }
    }
}

fn structure(raw: &[u8], n: u64, id: &str, wants: &[String]) -> Value {
    let (head, body) = parts::halves(raw);
    let kind = parts::value(head, "Content-Type");
    let inside = parts::parts(kind, body);
    let mut v = json!({ "type": kind.split(';').next().unwrap_or("text/plain"), "headers": headers(raw).iter().map(|(k, v)| json!({ "name": k, "value": v })).collect::<Vec<_>>() });
    if inside.is_empty() {
        let name = parts::named(parts::value(head, "Content-Disposition"), "filename");
        // (One part alone is `1`, as with others.)
        v["partId"] = json!(if id.is_empty() { "1" } else { id });
        v["blobId"] = json!(format!("G{}-{}", hex(n), if id.is_empty() { "0".into() } else { id.replace('.', "-") }));
        v["size"] = json!(parts::plain(head, body).len());
        v["name"] = if name.is_empty() { Value::Null } else { json!(name) };
    } else {
        let child = |i: usize| if id.is_empty() { (i + 1).to_string() } else { format!("{id}.{}", i + 1) };
        (v["partId"], v["blobId"], v["size"]) = (Value::Null, Value::Null, json!(0));
        v["subParts"] = inside.iter().enumerate().map(|(i, p)| structure(p, n, &child(i), wants)).collect();
    }
    v.as_object_mut().unwrap().retain(|k, _| k == "subParts" || wants.iter().any(|w| w == k));
    v
}

/// The parts that are files, as the server sees them.
fn files(v: &Value, out: &mut Vec<Value>) {
    if v["name"].is_string() {
        out.push(v.clone());
    }
    list(v, "subParts").for_each(|p| files(p, out));
}

fn email(b: &Mailbox, n: u64, a: &Value) -> Answer {
    let (k, raw) = (&b.messages[&n], b.raw(n).unwrap_or_default());
    let (id, thread) = called(b, n);
    let wants = names(a, "bodyProperties");
    let mut v = json!({ "id": id });
    for p in names(a, "properties") {
        v[&p] = match p.as_str() {
            "id" => json!(id),
            "threadId" => json!(thread),
            "blobId" => json!(format!("G{}", hex(n))),
            "mailboxIds" => k.places.iter().map(|p| (p.clone(), json!(true))).collect::<Map<_, _>>().into(),
            "keywords" => [(!k.unread, "$seen"), (k.starred, "$flagged"), (b.drafts.values().any(|d| *d == n), "$draft")]
                .iter()
                .filter(|x| x.0)
                .map(|x| (x.1.to_owned(), json!(true)))
                .collect::<Map<_, _>>()
                .into(),
            "receivedAt" => json!(jiff::Timestamp::from_millisecond(k.at).unwrap_or_default().to_string()),
            "size" => json!(k.size),
            "preview" => json!(Mail::read(&raw, false).words().split_whitespace().collect::<Vec<_>>().join(" ").chars().take(256).collect::<String>()),
            "headers" => headers(&raw).iter().map(|(k, v)| json!({ "name": k, "value": v })).collect(),
            "bodyStructure" => structure(&raw, n, "", &wants),
            "attachments" => {
                let mut all = Vec::new();
                files(&structure(&raw, n, "", &wants), &mut all);
                json!(all)
            }
            h => match h.strip_prefix("header:") {
                Some(h) => json!(headers(&raw).into_iter().rev().find(|x| x.0.eq_ignore_ascii_case(h)).map(|x| x.1)),
                None => return Err(no("invalidArguments", format!("What is {h}?"))),
            },
        };
    }
    Ok(v)
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect()
}

/// Whole words, each anywhere, or next to each other when they are in quotes.
fn has(within: &str, what: &str) -> bool {
    let (w, all) = (words(within), words(what));
    if what.starts_with('"') { all.is_empty() || w.windows(all.len()).any(|x| x == all) } else { all.iter().all(|x| w.contains(x)) }
}

fn fits(b: &Mailbox, n: u64, m: &OnceCell<Mail>, f: &Value) -> Result<bool, Value> {
    let k = &b.messages[&n];
    if let Some(op) = f["operator"].as_str() {
        let all = list(f, "conditions").map(|c| fits(b, n, m, c)).collect::<Result<Vec<bool>, Value>>()?;
        return Ok(match op {
            "AND" => all.iter().all(|x| *x),
            "OR" => all.iter().any(|x| *x),
            "NOT" => !all.iter().any(|x| *x),
            _ => return Err(no("unsupportedFilter", op)),
        });
    }
    for (key, v) in f.as_object().into_iter().flatten() {
        let m = || m.get_or_init(|| Mail::read(&b.raw(n).unwrap_or_default(), false));
        let word = v.as_str().unwrap_or_default();
        let at = || word.parse::<jiff::Timestamp>().map_err(|_| no("invalidArguments", format!("No moment: {v}"))).map(|t| t.as_millisecond());
        let people = |all: &[mailroom_engine::model::Address]| all.iter().map(|a| format!("{} {}", a.name, a.email)).collect::<Vec<_>>().join(" ; ");
        let yes = match key.as_str() {
            "inMailbox" if !b.places.iter().any(|p| p.id == word) => return Err(no("invalidArguments", "No such mailbox")),
            "inMailbox" => k.places.contains(word),
            "inMailboxOtherThan" => k.places.iter().any(|p| !v.as_array().is_some_and(|o| o.iter().any(|o| o == p))),
            "after" => k.at >= at()?,
            "before" => k.at < at()?,
            "minSize" => k.size as u64 >= v.as_u64().unwrap_or(0),
            "maxSize" => (k.size as u64) < v.as_u64().unwrap_or(0),
            "hasKeyword" | "notKeyword" => {
                let on = match word {
                    "$seen" => !k.unread,
                    "$flagged" => k.starred,
                    _ => false,
                };
                on == (key == "hasKeyword")
            }
            "hasAttachment" => m().files.is_empty() != (*v == true),
            "from" => has(&people(std::slice::from_ref(&m().head.from)), word),
            "to" => has(&people(&m().head.to), word),
            "cc" => has(&people(&m().head.cc), word),
            "bcc" => has(&people(&m().head.bcc), word),
            "subject" => has(&m().head.subject, word),
            "text" => {
                let m = m();
                let files = m.files.iter().map(|f| f.name.clone()).collect::<Vec<_>>().join(" ; ");
                let all = [m.head.subject.clone(), people(std::slice::from_ref(&m.head.from)), people(&m.head.to), people(&m.head.cc), people(&m.head.bcc), files, m.words()];
                all.iter().any(|x| has(x, word))
            }
            "header" => headers(&b.raw(n).unwrap_or_default()).iter().any(|h| h.0.eq_ignore_ascii_case(v[0].as_str().unwrap_or("")) && h.1.contains(v[1].as_str().unwrap_or(""))),
            _ => return Err(no("unsupportedFilter", format!("What is {key}?"))),
        };
        if !yes {
            return Ok(false);
        }
    }
    Ok(true)
}

fn query(b: &Mailbox, a: &Value) -> Answer {
    if a["sort"].is_array() && a["sort"] != json!([{ "property": "receivedAt", "isAscending": false }]) {
        return Err(no("unsupportedSort", ""));
    }
    let (mut all, mut had) = (Vec::new(), BTreeSet::new());
    for (_, n) in &b.order {
        if fits(b, *n, &OnceCell::new(), &a["filter"])? && (a["collapseThreads"] != true || had.insert(b.messages[n].thread)) {
            all.push(called(b, *n).0);
        }
    }
    let from = match a["anchor"].as_str() {
        Some(id) => all.iter().position(|x| x == id).ok_or_else(|| no("anchorNotFound", ""))? as i64 + a["anchorOffset"].as_i64().unwrap_or(0),
        None => a["position"].as_i64().unwrap_or(0),
    };
    let from = (from.max(0) as usize).min(all.len());
    let ids: Vec<&String> = all[from..].iter().take(a["limit"].as_u64().unwrap_or(500) as usize).collect();
    let mut v = json!({ "queryState": b.change.to_string(), "canCalculateChanges": false, "position": from, "ids": ids });
    if a["calculateTotal"] == true {
        v["total"] = json!(all.len());
    }
    Ok(v)
}

fn changes(b: &Mailbox, a: &Value) -> Answer {
    let old = text(a, "sinceState");
    let since: u64 = old.parse().map_err(|_| json!({ "type": "invalidArguments", "arguments": ["sinceState"] }))?;
    if since < b.floor || since > b.change {
        return Err(no("cannotCalculateChanges", ""));
    }
    let most = a["maxChanges"].as_u64().unwrap_or(500) as usize;
    let (mut created, mut updated, mut gone) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    let (mut now, mut more) = (since, false);
    for (change, h) in b.history.iter().filter(|h| h.0 > since) {
        if created.len() + updated.len() + gone.len() >= most {
            more = true;
            break;
        }
        match h {
            Happened::New(n) => _ = created.insert(*n),
            Happened::Changed(n, _) if !created.contains(n) => _ = updated.insert(*n),
            Happened::Changed(..) => {}
            Happened::Gone(n) => {
                updated.remove(n);
                // (One that came and went again was never there.)
                if !created.remove(n) {
                    gone.insert(*n);
                }
            }
        }
        now = *change;
    }
    let named = |all: BTreeSet<u64>| all.into_iter().map(|n| format!("M{}", hex(n))).collect::<Vec<_>>();
    let new = if more { now } else { b.change };
    Ok(json!({ "oldState": old, "newState": new.to_string(), "hasMoreChanges": more, "created": named(created), "updated": named(updated), "destroyed": named(gone) }))
}

fn update(b: &mut Mailbox, id: &str, patch: &Value) -> Result<(), Value> {
    let Some(n) = mail_of(b, id) else { return Err(no("notFound", "")) };
    let (mut mark, mut sent) = (Mark::default(), false);
    for (k, v) in patch.as_object().into_iter().flatten() {
        let on = *v == true;
        if !on && !v.is_null() {
            return Err(no("invalidPatch", k));
        }
        match k.split_once('/') {
            Some(("mailboxIds", p)) if on && !b.places.iter().any(|q| q.id == p) => return Err(no("invalidProperties", "No such mailbox")),
            Some(("mailboxIds", p)) => if on { &mut mark.add } else { &mut mark.remove }.push(p.to_owned()),
            Some(("keywords", "$seen")) => mark.unread = Some(!on),
            Some(("keywords", "$flagged")) => mark.starred = Some(on),
            Some(("keywords", "$draft")) if !on => sent = true,
            _ => return Err(no("invalidPatch", k)),
        }
    }
    let now: BTreeSet<&String> = b.messages[&n].places.iter().filter(|p| !mark.remove.contains(p)).chain(&mark.add).collect();
    if now.is_empty() {
        return Err(no("invalidProperties", "A mail has to be in a mailbox"));
    }
    b.mark(n, &mark);
    if sent {
        b.drafts.retain(|_, d| *d != n);
    }
    Ok(())
}

/// The mails that are where, for tests: the names of the places of one.
pub fn places(b: &Mailbox, about: &str) -> Vec<String> {
    let Some(k) = b.about(about).map(|n| &b.messages[&n]) else { return Vec::new() };
    b.places.iter().filter(|p| k.places.contains(&p.id)).map(|p| p.name.clone()).collect()
}

/// What of a list of calls could change something.
pub fn is_change(call: &(String, Value)) -> bool {
    !["/get", "/query", "/changes"].iter().any(|r| call.0.ends_with(r))
}
