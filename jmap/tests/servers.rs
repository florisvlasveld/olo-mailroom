//! The scenes with a real server, Stalwart, which `tools/servers` starts.
//! What is there is kept the same as an invented account: before a scene
//! looks into that, it is read from the server, and what the scene changed in
//! it is done at the server afterwards, by requests that know nothing of
//! ours.

mod own;
#[path = "../../mailroom-engine/tests/scenes/mod.rs"]
mod scenes;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use mailroom_engine::{
    Fault, Store,
    guard::Mode,
    mail::Head,
    model::{Place, Role},
    provider::{Can, Changes, Cursor, Found, Got, Hello, How, Mark, Page, Provider, Went, Which},
    search::Query,
    standin::{Mailbox, World},
};
use mailroom_jmap::{Api, Jmap, Token, net, standin};
use olo_sync::Mutex;
use scenes::Desk;
use serde_json::{Value, json};

/// The scenes play a year earlier than usual: a real server knows what day it
/// is.
fn now() -> jiff::Zoned {
    "2026-01-14T14:05[Europe/Amsterdam]".parse().unwrap()
}

/// The least that speaks JMAP.
struct Plain {
    http: ureq::Agent,
    base: String,
    key: String,
    account: String,
}

impl Plain {
    fn new(base: &str, key: &str) -> Plain {
        let http = net::agent();
        let said = net::get(&http, &format!("{base}/jmap/session"), &Token::new(key)).unwrap();
        assert_eq!(said.status, 200, "{}", said.body);
        let account = said.body["primaryAccounts"]["urn:ietf:params:jmap:mail"].as_str().unwrap().to_owned();
        Plain { http, base: base.into(), key: key.into(), account }
    }

    fn says(&self, method: &str, mut a: Value) -> Value {
        a["accountId"] = json!(self.account);
        let body = json!({ "using": ["urn:ietf:params:jmap:core", "urn:ietf:params:jmap:mail", "urn:ietf:params:jmap:submission"], "methodCalls": [[method, a, "0"]] });
        let mut said = net::post(&self.http, &format!("{}/jmap/", self.base), &Token::new(&self.key), &body).unwrap();
        assert!(said.body["methodResponses"].is_array(), "{method} {} {}", said.status, said.body);
        said.body["methodResponses"][0].take()
    }

    /// It has to be done, all of it.
    fn ask(&self, method: &str, a: Value) -> Value {
        let answer = self.says(method, a);
        assert_eq!(answer[0], method, "{answer}");
        for no in ["notCreated", "notUpdated", "notDestroyed"] {
            assert!(answer[1][no].as_object().is_none_or(|o| o.is_empty()), "{method}: {answer}");
        }
        answer[1].clone()
    }

    fn put(&self, raw: &[u8]) -> String {
        let mut r = self.http.post(format!("{}/jmap/upload/{}/", self.base, self.account)).header("Authorization", &self.key).header("Content-Type", "message/rfc822").send(raw).unwrap();
        let said: Value = serde_json::from_str(&r.body_mut().read_to_string().unwrap()).unwrap();
        said["blobId"].as_str().unwrap_or_else(|| panic!("{said}")).to_owned()
    }

    fn mailboxes(&self) -> Vec<Value> {
        self.ask("Mailbox/get", json!({ "ids": null }))["list"].as_array().unwrap().clone()
    }

    fn mails(&self) -> Vec<Value> {
        let ids = self.ask("Email/query", json!({ "limit": 5000 }))["ids"].take();
        let ids = ids.as_array().unwrap().clone();
        ids.chunks(400).flat_map(|some| self.ask("Email/get", json!({ "ids": some, "properties": ["id", "threadId", "mailboxIds", "keywords"] }))["list"].as_array().unwrap().clone()).collect()
    }
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

#[derive(Debug, Clone, PartialEq)]
struct One {
    places: BTreeSet<String>,
    unread: bool,
    starred: bool,
}

struct Mirror {
    world: World,
    address: String,
    plain: Plain,
    /// Which mail of the server is which of ours, and the other way.
    ids: HashMap<String, u64>,
    names: Arc<Mutex<HashMap<u64, (String, String)>>>,
}

impl Mirror {
    fn begin(plain: Plain, address: &str) -> Mirror {
        // What an earlier run left goes, the lowest level first.
        let left: Vec<Value> = plain.mails().iter().map(|m| m["id"].clone()).collect();
        for some in left.chunks(400) {
            plain.ask("Email/set", json!({ "destroy": some }));
        }
        let mut world = World::new("ordinary", &now());
        let b = world.boxes.get_mut(address).unwrap();
        standin::labels(b);
        let mut there = plain.mailboxes();
        while let Some(i) = there.iter().position(|m| m["role"].is_null() && !there.iter().any(|c| c["parentId"] == m["id"])) {
            plain.ask("Mailbox/set", json!({ "destroy": [there.remove(i)["id"]] }));
        }
        // The server has some already, by names and IDs of its own.
        let mut ids: BTreeMap<String, String> = BTreeMap::new();
        for i in 0..b.places.len() {
            let role = match b.places[i].role {
                Role::Inbox => "inbox",
                Role::Drafts => "drafts",
                Role::Sent => "sent",
                Role::Archive => "archive",
                Role::Spam => "junk",
                Role::Trash => "trash",
                _ => "",
            };
            let known = there.iter().find(|m| !role.is_empty() && m["role"] == role).map(|m| (s(&m["id"]), s(&m["name"])));
            let (id, name) = known.unwrap_or_else(|| (make(&plain, &b.places, &b.places[i].name, role), b.places[i].name.clone()));
            ids.insert(std::mem::replace(&mut b.places[i].id, id.clone()), id);
            b.places[i].name = name;
        }
        for k in b.messages.values_mut() {
            k.places = k.places.iter().map(|p| ids[p].clone()).collect();
        }
        let mut m = Mirror { world, address: address.into(), plain, ids: HashMap::new(), names: Arc::default() };
        let places = m.mail().places.clone();
        m.push(&BTreeMap::new(), &places);
        m
    }

    fn mail(&mut self) -> &mut Mailbox {
        self.world.boxes.get_mut(&self.address).unwrap()
    }

    fn look(&mut self, f: &mut dyn FnMut(&mut World)) {
        self.pull();
        let places = self.mail().places.clone();
        let before = self.mail().messages.iter().map(|(n, k)| (*n, One { places: k.places.clone(), unread: k.unread, starred: k.starred })).collect();
        f(&mut self.world);
        self.push(&before, &places);
    }

    /// The invented account becomes what is at the server.
    fn pull(&mut self) {
        let mut all: BTreeMap<u64, One> = BTreeMap::new();
        for m in self.plain.mails() {
            let n = *self.ids.get(&s(&m["id"])).unwrap_or_else(|| panic!("a mail nobody put there: {m}"));
            let places = m["mailboxIds"].as_object().unwrap().keys().cloned().collect();
            all.insert(n, One { places, unread: m["keywords"]["$seen"] != true, starred: m["keywords"]["$flagged"] == true });
            self.names.lock().unwrap().insert(n, (s(&m["id"]), s(&m["threadId"])));
        }
        let there = self.plain.mailboxes();
        let b = self.mail();
        for n in b.messages.keys().copied().collect::<Vec<_>>() {
            match all.remove(&n) {
                Some(o) => {
                    let k = b.messages.get_mut(&n).unwrap();
                    (k.places, k.unread, k.starred) = (o.places, o.unread, o.starred);
                }
                None => _ = b.remove(n),
            }
        }
        for m in &there {
            if let Some(p) = b.places.iter_mut().find(|p| p.id == s(&m["id"])) {
                if p.role == Role::Own {
                    p.name = path(&there, m);
                }
            } else {
                let one = b.places[0].clone();
                b.places.push(Place { id: s(&m["id"]), name: path(&there, m), role: Role::Own, ..one });
            }
        }
        b.places.retain(|p| there.iter().any(|m| s(&m["id"]) == p.id));
    }

    /// The server becomes what the invented account is now.
    fn push(&mut self, before: &BTreeMap<u64, One>, places: &[Place]) {
        let b = self.world.boxes.get_mut(&self.address).unwrap();
        for i in 0..b.places.len() {
            if places.iter().any(|q| q.id == b.places[i].id) {
                continue;
            }
            let id = make(&self.plain, &b.places, &b.places[i].name, "");
            let old = std::mem::replace(&mut b.places[i].id, id.clone());
            b.messages.values_mut().filter(|k| k.places.contains(&old)).for_each(|k| {
                k.places.remove(&old);
                k.places.insert(id.clone());
            });
        }
        // (A label that went leaves no mail behind it.)
        let archive = b.places.iter().find(|p| p.role == Role::Archive).unwrap().id.clone();
        b.messages.values_mut().filter(|k| k.places.is_empty()).for_each(|k| _ = k.places.insert(archive.clone()));
        // (The oldest first, as they came in.)
        let new: Vec<u64> = b.order.iter().rev().map(|o| o.1).filter(|n| !before.contains_key(n)).collect();
        for some in new.chunks(50) {
            let mut emails = json!({});
            for n in some {
                let k = &b.messages[n];
                let on = |all: &[(bool, &str)]| all.iter().filter(|x| x.0).map(|x| (x.1.to_owned(), json!(true))).collect::<serde_json::Map<_, _>>();
                let at = jiff::Timestamp::from_millisecond(k.at).unwrap().strftime("%Y-%m-%dT%H:%M:%SZ").to_string();
                emails[n.to_string()] = json!({ "blobId": self.plain.put(&b.raw(*n).unwrap()), "mailboxIds": k.places.iter().map(|p| (p.clone(), json!(true))).collect::<serde_json::Map<_, _>>(),
                    "keywords": on(&[(!k.unread, "$seen"), (k.starred, "$flagged")]), "receivedAt": at });
            }
            let said = self.plain.ask("Email/import", json!({ "emails": emails }));
            for (n, m) in said["created"].as_object().unwrap() {
                let n: u64 = n.parse().unwrap();
                self.ids.insert(s(&m["id"]), n);
                self.names.lock().unwrap().insert(n, (s(&m["id"]), s(&m["threadId"])));
            }
        }
        // (Stalwart answers a search from an index that it fills a moment
        // later. Mail of two years ago is in there.)
        if let Some(n) = new.last() {
            let (from, id) = (Head::read(&b.raw(*n).unwrap()).from.email, self.names.lock().unwrap()[n].0.clone());
            let until = Instant::now() + Duration::from_secs(10);
            while !self.plain.ask("Email/query", json!({ "filter": { "from": from }, "limit": 5000 }))["ids"].as_array().unwrap().contains(&json!(id)) {
                assert!(Instant::now() < until, "the server doesn't find the mail from {from}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let (mut update, mut destroy) = (json!({}), Vec::new());
        for (n, was) in before {
            let id = self.names.lock().unwrap()[n].0.clone();
            let Some(k) = b.messages.get(n) else {
                destroy.push(id);
                continue;
            };
            let is = One { places: k.places.clone(), unread: k.unread, starred: k.starred };
            if is != *was {
                update[&id] = json!({ "mailboxIds": k.places.iter().map(|p| (p.clone(), json!(true))).collect::<serde_json::Map<_, _>>(),
                    "keywords/$seen": if k.unread { Value::Null } else { json!(true) }, "keywords/$flagged": if k.starred { json!(true) } else { Value::Null } });
            }
        }
        self.plain.ask("Email/set", json!({ "update": update, "destroy": destroy }));
        for p in places.iter().filter(|p| !b.places.iter().any(|q| q.id == p.id)) {
            self.plain.ask("Mailbox/set", json!({ "destroy": [p.id], "onDestroyRemoveEmails": true }));
        }
    }
}

fn path(all: &[Value], m: &Value) -> String {
    match all.iter().find(|a| a["id"] == m["parentId"]) {
        Some(a) => path(all, a) + "/" + &s(&m["name"]),
        None => s(&m["name"]),
    }
}

fn make(plain: &Plain, all: &[Place], name: &str, role: &str) -> String {
    let (above, last) = name.rsplit_once('/').and_then(|(a, l)| Some((all.iter().find(|p| p.name == a)?.id.clone(), l))).map_or((None, name), |(a, l)| (Some(a), l));
    s(&plain.ask("Mailbox/set", json!({ "create": { "a": { "name": last, "parentId": above, "role": if role.is_empty() { Value::Null } else { json!(role) } } } }))["created"]["a"]["id"])
}

/// The provider, and what goes wrong next. (A real server can't be told to
/// fail.)
struct Failing {
    api: Jmap,
    next: Arc<Mutex<Option<Fault>>>,
}

impl Failing {
    fn go(&self) -> Result<&Jmap, Fault> {
        self.next.lock().unwrap().take().map_or(Ok(&self.api), Err)
    }
}

impl Provider for Failing {
    fn address(&self) -> &str {
        self.api.address()
    }
    fn can(&self) -> Can {
        self.api.can()
    }
    fn hello(&self) -> Result<Hello, Fault> {
        self.go()?.hello()
    }
    fn places(&self) -> Result<Vec<Place>, Fault> {
        self.go()?.places()
    }
    fn list(&self, which: &Which, page: Option<&str>) -> Result<Page, Fault> {
        self.go()?.list(which, page)
    }
    fn changes(&self, since: &Cursor) -> Result<Changes, Fault> {
        self.go()?.changes(since)
    }
    fn fetch(&self, ids: &[String], how: How) -> Result<Vec<Got>, Fault> {
        self.go()?.fetch(ids, how)
    }
    fn conversation(&self, thread: &str) -> Result<Vec<Got>, Fault> {
        self.go()?.conversation(thread)
    }
    fn file(&self, message: &str, part: &str) -> Result<Vec<u8>, Fault> {
        self.go()?.file(message, part)
    }
    fn apply(&self, ids: &[String], mark: &Mark) -> Result<(), Fault> {
        self.go()?.apply(ids, mark)
    }
    fn search(&self, query: &Query, page: Option<&str>, known: &dyn Fn(&str) -> bool) -> Result<Found, Fault> {
        self.go()?.search(query, page, known)
    }
    fn make_place(&self, name: &str) -> Result<Place, Fault> {
        self.go()?.make_place(name)
    }
    fn rename_place(&self, id: &str, name: &str) -> Result<Vec<(String, String)>, Fault> {
        self.go()?.rename_place(id, name)
    }
    fn alone_in(&self, id: &str) -> Result<usize, Fault> {
        self.go()?.alone_in(id)
    }
    fn drop_place(&self, id: &str) -> Result<bool, Fault> {
        self.go()?.drop_place(id)
    }
    fn met(&self, email: &str, before: i64) -> Result<bool, Fault> {
        self.go()?.met(email, before)
    }
}

/// Where the server is, and the key of the account with this number.
fn way(n: usize) -> (String, String) {
    let all = std::env::var("MAILROOM_SERVERS").expect("tools/servers says what this needs");
    let web = all.split(' ').find(|s| s.starts_with("stalwart:")).unwrap().rsplit(':').next().unwrap().to_owned();
    let key = format!("Basic {}", STANDARD.encode(format!("t{n}@harbour.example:{}", std::env::var("MAILROOM_SERVERS_PASSWORD").unwrap())));
    (format!("http://127.0.0.1:{web}"), key)
}

fn desk(address: &str) -> Desk {
    static CLOCK: std::sync::Once = std::sync::Once::new();
    CLOCK.call_once(|| mailroom_engine::clock::set(&now()));
    // (The first hundred are those of the tests with IMAP, which can run at
    // the same time.)
    static NEXT: AtomicUsize = AtomicUsize::new(100);
    // (Every test has an account of its own.)
    let (base, key) = way(NEXT.fetch_add(1, Ordering::Relaxed));
    let mirror = Mirror::begin(Plain::new(&base, &key), address);
    let folder = tempfile::Builder::new().prefix("mailroom-").tempdir_in("/var/tmp").unwrap();
    let next = Arc::new(Mutex::new(None));
    let names = mirror.names.clone();
    let mirror = Mutex::new(mirror);
    let api = Jmap::new(Api::new(&format!("{base}/jmap/session"), address, Box::new(move |_| Ok(Token::new(&key))), Box::new(|| Mode::Everything)));
    Desk {
        api: Box::new(Failing { api, next: next.clone() }),
        store: Store::open(&folder.path().join("copy"), address).unwrap(),
        world: Box::new(move |g| mirror.lock().unwrap().look(g)),
        fault: Box::new(move |g| *next.lock().unwrap() = Some(g)),
        lost: Box::new(|_| panic!("a real server can't be told to")),
        cut: Box::new(|| panic!("a real server can't be told to")),
        names: Box::new(move |_, n| names.lock().unwrap()[&n].clone()),
        now: now(),
        folder: folder.path().to_owned(),
        keep: vec![Box::new(folder)],
    }
}

reading!(desk);

macro_rules! own {
    ($($name:ident)*) => { $( #[test] fn $name() { own::$name(desk(own::SAM)); } )* };
}

own! { done_goes_to_the_archive a_mail_with_two_labels to_trash_and_back a_large_file_stays_there a_label_below_another }

#[test]
fn a_search_finds_the_same_here_and_there() {
    own::a_search_finds_the_same_here_and_there(desk(own::SAM), false);
}

#[test]
fn a_search_reaches_behind_the_copy() {
    scenes::search::a_search_reaches_behind_the_copy(desk(own::SAM));
}

/// A draft is written on, goes once, and arrives at each without a word of
/// who else got it in secret. (All of them have their account at this server,
/// so nothing leaves it.)
#[test]
fn a_draft_goes_once() {
    let [me, eva, secret] = [146, 147, 148].map(|n| {
        let (base, key) = way(n);
        let p = Plain::new(&base, &key);
        let left: Vec<Value> = p.mails().iter().map(|m| m["id"].clone()).collect();
        p.ask("Email/set", json!({ "destroy": left }));
        p
    });
    let (base, key) = way(146);
    let api = Jmap::new(Api::new(&format!("{base}/jmap/session"), "t146@harbour.example", Box::new(move |_| Ok(Token::new(&key))), Box::new(|| Mode::Everything)));
    let raw = |text: &str| {
        format!(
            "Date: Wed, 14 Jan 2026 14:05:00 +0100\r\nFrom: Sam <t146@harbour.example>\r\nTo: Eva <t147@harbour.example>\r\nBcc: t148@harbour.example\r\nSubject: The mooring\r\nMessage-ID: <mooring-{}@harbour.example>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{text}\r\n",
            std::process::id()
        )
        .into_bytes()
    };
    api.places().unwrap();
    assert_eq!(api.drafts().unwrap(), []);
    let one = api.keep_draft(None, None, &raw("Pier 4.")).unwrap();
    // (The very same once more, as after an answer that was lost.)
    let same = api.keep_draft(None, None, &raw("Pier 4.")).unwrap();
    assert_eq!((same.draft == one.draft, api.drafts().unwrap().len()), (true, 1));
    let two = api.keep_draft(Some(&one.draft), None, &raw("Pier 5.")).unwrap();
    assert!(two.draft == one.draft && two.message != same.message && two.to.len() == 2, "{one:?} {two:?}");
    assert_eq!(api.draft(&two.draft).unwrap().as_ref(), Some(&two));
    // It has the time that is written in it.
    let Got::Here(m) = api.fetch(std::slice::from_ref(&two.message), How::Whole).unwrap().remove(0) else { panic!("it is gone") };
    assert_eq!((m.at, m.unread), (1_768_395_900_000, false));

    let state = || s(&me.ask("EmailSubmission/get", json!({ "ids": [] }))["state"]);
    let before = state();
    let Went::Yes(message, thread) = api.send_draft(&two.draft).unwrap() else { panic!("it isn't in Sent") };
    assert_eq!((&message, api.drafts().unwrap().len()), (&two.message, 0));
    assert_eq!(api.went(&two).unwrap(), Went::Yes(message.clone(), thread.clone()));
    assert_eq!(api.file_sent(&two).unwrap(), (message.clone(), thread));
    // What tells a second try from a first one.
    let after = state();
    assert_ne!(before, after);
    let again = json!({ "ifInState": before, "create": { "a": { "emailId": message, "identityId": me.ask("Identity/get", json!({ "ids": null }))["list"][0]["id"] } } });
    let said = me.says("EmailSubmission/set", again);
    assert_eq!((&said[0], &said[1]["type"]), (&json!("error"), &json!("stateMismatch")));
    let found = me.says("EmailSubmission/query", json!({ "filter": { "emailIds": [message] } }));
    assert_eq!(found[1]["ids"].as_array().map(Vec::len), Some(1), "{found}");

    for (who, p) in [("Eva", &eva), ("the secret one", &secret)] {
        let until = Instant::now() + Duration::from_secs(20);
        while p.mails().is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
        }
        let all = p.ask(
            "Email/get",
            json!({ "ids": p.mails().iter().map(|m| m["id"].clone()).collect::<Vec<_>>(), "properties": ["subject", "bcc", "headers", "textBody", "bodyValues"], "fetchTextBodyValues": true }),
        );
        let all = all["list"].as_array().unwrap();
        assert_eq!(all.len(), 1, "at {who}");
        assert!(all[0]["bcc"].is_null(), "{}", all[0]);
        // (Whoever got it in secret can see that of themselves alone.)
        assert!(who != "Eva" || !all[0].to_string().contains("t148@"), "Eva sees who got it in secret: {}", all[0]);
        assert!(all[0]["bodyValues"].to_string().contains("Pier 5."), "{}", all[0]);
    }

    // One that is thrown away.
    let gone = api.keep_draft(None, None, &raw("Pier 6.")).unwrap();
    api.drop_draft(&gone.draft).unwrap();
    assert!(api.drafts().unwrap().is_empty() && api.drop_draft(&gone.draft) == Err(Fault::Unknown));
    let all = api.aliases().unwrap();
    assert!(all.iter().any(|a| a.who.email == "t146@harbour.example" && a.usual), "{all:?}");
}
