//! A stand-in for an IMAP server, for tests and pictures: the invented
//! accounts of the engine as folders, on a port of this computer. What the
//! standards leave open it does as Dovecot does, and each of the ways that
//! make a server quick can be turned off. It can be told to go wrong, and
//! keeps a list of what it was asked.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use mail_parser::{MessageParser, MessagePart, PartKind};
use mailroom_engine::{
    mail::Mail,
    model::{Place, Role, Shown},
    provider::Mark,
    standin::{
        Mailbox, World, hex,
        told::{self, told},
    },
};
use olo_sync::Mutex;
use serde_json::{Value, json};

use crate::{
    index::{Row, name},
    said::{Item, Piece, counted, items, set, uncounted},
};

mod smtp;

/// The password of every account.
pub const PASSWORD: &str = olo_mail::standin::PASSWORD;

/// What it can do beyond the least.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Able {
    /// Lasting names for mails and conversations.
    pub names: bool,
    /// Those only in their newer form, `OBJECTID+`.
    pub newer: bool,
    /// It counts changes, and says what changed since a number.
    pub counts: bool,
    pub resyncs: bool,
    pub moves: bool,
    /// Where a mail went, and to take away some alone.
    pub tells: bool,
    /// The numbers of all folders at once.
    pub all: bool,
    /// What a folder is for.
    pub uses: bool,
    /// It finds mail by any header, and not only by those that people look
    /// for.
    pub headers: bool,
    /// Folders are written `INBOX.Clients.Museum`.
    pub dots: bool,
}

impl Able {
    pub const FULL: Able = Able { names: true, newer: false, counts: true, resyncs: true, moves: true, tells: true, all: true, uses: true, headers: true, dots: false };
    pub const BARE: Able = Able { names: false, newer: false, counts: false, resyncs: false, moves: false, tells: false, all: false, uses: false, headers: true, dots: true };
}

/// What goes wrong next.
#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    /// It hangs up before it does anything, and takes no new connection for
    /// one time.
    Away,
    /// It is done, and the answer never comes.
    Lost,
    /// A refusal, with the code in its brackets.
    No(String),
}

/// A mail in a folder.
#[derive(Debug, Clone, Copy)]
struct One {
    n: u64,
    unread: bool,
    starred: bool,
    deleted: bool,
    /// It is marked as deleted and the mail is in another folder: here it is
    /// only a number until someone takes that away.
    ghost: bool,
    change: u64,
}

#[derive(Debug, Default)]
struct Kept {
    validity: u32,
    next: u32,
    mails: BTreeMap<u32, One>,
    gone: Vec<(u32, u64)>,
}

#[derive(Debug, Default)]
struct Account {
    folders: HashMap<String, Kept>,
    change: u64,
    made: u32,
}

struct Inner {
    world: Arc<Mutex<World>>,
    accounts: Mutex<HashMap<String, Account>>,
    able: Mutex<Able>,
    faults: Mutex<Vec<(String, Fault)>>,
    asked: Mutex<Vec<String>>,
    /// New connections that are hung up on.
    closed: AtomicUsize,
    most: AtomicUsize,
    open: Mutex<Vec<TcpStream>>,
    now: AtomicUsize,
    stop: AtomicBool,
    /// It puts what it sends in Sent itself.
    keeps: AtomicBool,
}

pub struct Standin {
    inner: Arc<Inner>,
    port: u16,
    /// Where mail to send is taken.
    out: u16,
}

impl Drop for Standin {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::Relaxed);
        self.hang_up();
        _ = TcpStream::connect(("127.0.0.1", self.port));
        _ = TcpStream::connect(("127.0.0.1", self.out));
    }
}

/// The labels of an invented account become folders: a mail is in the first
/// own one that it has, or where it is otherwise.
pub fn folders(b: &mut Mailbox) {
    let folder = |id: &str, role| Place { id: id.into(), name: id.into(), role, alone: true, shown: Shown::Always, unlisted: false, colour: None };
    let mut places =
        vec![folder("INBOX", Role::Inbox), folder("Sent", Role::Sent), folder("Drafts", Role::Drafts), folder("Archive", Role::Archive), folder("Junk", Role::Spam), folder("Trash", Role::Trash)];
    let own: Vec<Place> = b.places.iter().filter(|p| p.role == Role::Own).cloned().collect();
    places.extend(own.iter().map(|p| folder(&p.name, Role::Own)));
    b.places = places;
    for k in b.messages.values_mut() {
        let has = |id: &str| k.places.contains(id);
        let one = match () {
            () if has("TRASH") => "Trash",
            () if has("SPAM") => "Junk",
            () if has("DRAFT") => "Drafts",
            () if has("INBOX") => "INBOX",
            () => match own.iter().find(|p| k.places.contains(&p.id)) {
                Some(p) => &p.name,
                None if has("SENT") => "Sent",
                None => "Archive",
            },
        };
        k.places = [one.to_owned()].into();
    }
    b.history.clear();
}

impl Standin {
    /// `world`: its accounts have folders already ([`folders`]).
    pub fn start(world: Arc<Mutex<World>>, able: Able) -> std::io::Result<Standin> {
        let on = TcpListener::bind("127.0.0.1:0")?;
        let port = on.local_addr()?.port();
        let inner = Arc::new(Inner {
            world,
            accounts: Mutex::default(),
            able: Mutex::new(able),
            faults: Mutex::default(),
            asked: Mutex::default(),
            closed: AtomicUsize::new(0),
            most: AtomicUsize::new(usize::MAX),
            open: Mutex::default(),
            now: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
            keeps: AtomicBool::new(false),
        });
        let post = TcpListener::bind("127.0.0.1:0")?;
        let out = post.local_addr()?.port();
        let i = inner.clone();
        std::thread::spawn(move || {
            for s in post.incoming().flatten() {
                if i.stop.load(Ordering::Relaxed) {
                    return;
                }
                let i = i.clone();
                std::thread::spawn(move || {
                    _ = smtp::serve(&i, &s);
                    _ = s.shutdown(std::net::Shutdown::Both);
                });
            }
        });
        let i = inner.clone();
        std::thread::spawn(move || {
            for s in on.incoming().flatten() {
                if i.stop.load(Ordering::Relaxed) {
                    return;
                }
                if i.closed.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_ok() {
                    continue;
                }
                if let Ok(c) = s.try_clone() {
                    i.open.lock().unwrap().push(c);
                }
                let i = i.clone();
                std::thread::spawn(move || {
                    let many = i.now.fetch_add(1, Ordering::Relaxed);
                    if many >= i.most.load(Ordering::Relaxed) {
                        _ = (&s).write_all(b"* BYE [LIMIT] Too many connections\r\n");
                    } else {
                        _ = Talk { inner: &i, out: s.try_clone().ok(), who: String::new(), open: None, then: HashMap::new(), resyncs: false }.run(&s);
                    }
                    i.now.fetch_sub(1, Ordering::Relaxed);
                    _ = s.shutdown(std::net::Shutdown::Both);
                });
            }
        });
        Ok(Standin { inner, port, out })
    }

    /// `127.0.0.1:PORT`.
    pub fn address(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Where mail to send is taken, as `127.0.0.1:PORT`.
    pub fn out(&self) -> String {
        format!("127.0.0.1:{}", self.out)
    }

    /// Whether it puts what it sends in Sent itself.
    pub fn keeps(&self, yes: bool) {
        self.inner.keeps.store(yes, Ordering::Relaxed);
    }

    pub fn able(&self, a: Able) {
        *self.inner.able.lock().unwrap() = a;
    }

    /// What it can do now.
    pub fn can(&self) -> Able {
        *self.inner.able.lock().unwrap()
    }

    /// The next command that begins so ends like this. Empty: any that asks
    /// about mail. (One to the server that sends: `MAIL`, `RCPT`, `DATA`. Its
    /// `No` has the whole answer.)
    pub fn fault(&self, command: &str, f: Fault) {
        self.inner.faults.lock().unwrap().push((command.to_owned(), f));
    }

    /// What it was asked since the last time, without the tags. A password is
    /// left out.
    pub fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.inner.asked.lock().unwrap())
    }

    /// No more connections than so many.
    pub fn limit(&self, most: usize) {
        self.inner.most.store(most, Ordering::Relaxed);
    }

    pub fn connections(&self) -> usize {
        self.inner.now.load(Ordering::Relaxed)
    }

    /// Ends all connections without a word.
    pub fn hang_up(&self) {
        for s in self.inner.open.lock().unwrap().drain(..) {
            _ = s.shutdown(std::net::Shutdown::Both);
        }
    }

    /// Every mail of a folder gets another number.
    pub fn renumber(&self, address: &str, folder: &str) {
        if let Some(a) = self.inner.accounts.lock().unwrap().get_mut(address) {
            a.folders.remove(folder);
        }
    }

    /// Another program marks a mail as deleted, or takes that back, and
    /// throws nothing away.
    pub fn deleted(&self, address: &str, folder: &str, n: u64, yes: bool) {
        let mut all = self.inner.accounts.lock().unwrap();
        let Some(a) = all.get_mut(address) else { return };
        a.change += 1;
        if let Some(m) = a.folders.get_mut(folder).and_then(|k| k.mails.values_mut().find(|m| m.n == n && !m.ghost)) {
            (m.deleted, m.change) = (yes, a.change);
        }
    }

    /// How many numbers a folder holds, with those that are marked as
    /// deleted.
    pub fn numbers(&self, address: &str, folder: &str) -> usize {
        self.inner.accounts.lock().unwrap().get(address).and_then(|a| a.folders.get(folder)).map_or(0, |k| k.mails.len())
    }

    /// What a script can tell it while it runs:
    ///
    /// - What every stand-in can be told (`mailroom_engine::standin::told`).
    /// - `{"fault": {"command", "kind": "away"|"lost"|"no", "code"}}`: see
    ///   [`Fault`].
    /// - `{"closed": 1000}`: so many new connections are hung up on, and
    ///   those that are open end. 0: it answers again.
    /// - `{"asked": true}`: what it was asked since the last time.
    /// - `{"renumber": {"account", "folder"}}`.
    /// - `{"keeps": true}`: it puts what it sends in Sent itself.
    pub fn told(&self, v: &Value) -> Value {
        if let Some(f) = v.get("fault") {
            let fault = match told::text(f, "kind") {
                "away" => Fault::Away,
                "lost" => Fault::Lost,
                _ => Fault::No(told::text(f, "code").into()),
            };
            self.fault(told::text(f, "command"), fault);
        }
        if let Some(n) = v["closed"].as_u64() {
            self.inner.closed.store(n as usize, Ordering::Relaxed);
            if n > 0 {
                self.hang_up();
            }
        }
        if let Some(p) = v.get("renumber") {
            self.renumber(told::text(p, "account"), told::text(p, "folder"));
        }
        if let Some(yes) = v["keeps"].as_bool() {
            self.keeps(yes);
        }
        if v["asked"] == true {
            return json!(self.asked());
        }
        told(&mut self.inner.world.lock().unwrap(), v, |_, _| ()).unwrap_or_else(|| json!({ "ok": true }))
    }

    /// Puts Olo's list of IMAP accounts in `folder`, with all of its
    /// accounts on a server called `host`. The answer is what a program needs
    /// to find them there: it reaches this stand-in whatever the list says,
    /// and what it sends stays here.
    pub fn sign_in(&self, folder: &Path, host: &str) -> std::io::Result<Vec<(&'static str, String)>> {
        let copy = if self.inner.keeps.load(Ordering::Relaxed) { "serverkeeps" } else { "append" };
        let list: Vec<Value> = self
            .inner
            .world
            .lock()
            .unwrap()
            .boxes
            .keys()
            .map(|a| json!({ "name": "Boat", "address": a, "servers": { "imap": { "host": host, "port": 993 }, "smtp": { "host": host, "port": 465 }, "username": a, "sent_copy": copy }, "secret": a, "revision": "1" }))
            .collect();
        std::fs::write(folder.join("mail-imap.json"), serde_json::to_vec_pretty(&list)?)?;
        let at = |name: &str| folder.join(name).to_string_lossy().into_owned();
        Ok(vec![("OLO_MAIL_IMAP", self.address()), ("OLO_MAIL_SMTP", self.out()), ("OLO_MAIL_ACCOUNTS", at("mail.json")), ("OLO_MAIL_SECRETS", at("mail-secrets"))])
    }

    /// The names that Mailroom gives a mail and its conversation, for a
    /// server that has none.
    pub fn names(b: &Mailbox, n: u64) -> (String, String) {
        let r = |n: u64| {
            let raw = b.raw(n).unwrap_or_default();
            let h = mailroom_engine::mail::Head::read(&raw);
            let date = String::from_utf8_lossy(&raw).lines().find_map(|l| l.strip_prefix("Date:").map(|d| d.trim().to_owned())).unwrap_or_default();
            Row { message_id: h.message_id, date, size: raw.len() as u64, at: b.messages[&n].at, ..Row::default() }
        };
        let thread = b.messages[&n].thread;
        // (An answer names the first mail, whether that is still there or not.)
        let first = format!("{}@first.example", hex(thread));
        (name(&r(n)), crate::index::conversation(&first))
    }
}

/// One connection.
struct Talk<'a> {
    inner: &'a Inner,
    out: Option<TcpStream>,
    who: String,
    /// The folder that is open, and whether only to read.
    open: Option<(String, bool)>,
    /// Its numbers from when it was opened. They are what `STATUS` says of it
    /// until it is opened again, as it can be at a real server.
    then: HashMap<String, u64>,
    resyncs: bool,
}

type Done = Result<String, String>;

fn no(code: &str, words: &str) -> Done {
    Err(if code.is_empty() { format!("NO {words}") } else { format!("NO [{code}] {words}") })
}

fn text(i: Option<&Item>) -> String {
    i.and_then(Item::bytes).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default()
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

impl Talk<'_> {
    fn say(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.out.as_mut().ok_or(std::io::ErrorKind::NotConnected)?.write_all(bytes)
    }

    fn able(&self) -> Able {
        *self.inner.able.lock().unwrap()
    }

    fn abilities(&self) -> String {
        let a = self.able();
        let mut out = "IMAP4rev1 SASL-IR AUTH=PLAIN ID ENABLE NAMESPACE LIST-EXTENDED".to_owned();
        for (yes, words) in [
            (a.names, if a.newer { "OBJECTID+" } else { "OBJECTID" }),
            (a.counts, "CONDSTORE"),
            (a.counts && a.resyncs, "QRESYNC"),
            (a.moves, "MOVE"),
            (a.tells, "UIDPLUS"),
            (a.all, "LIST-STATUS"),
            (a.uses, "SPECIAL-USE"),
        ] {
            if yes {
                out += " ";
                out += words;
            }
        }
        out
    }

    /// The name of a folder as it goes over the line, and back.
    fn there(&self, name: &str) -> String {
        let name = if self.able().dots && name != "INBOX" { format!("INBOX.{}", name.replace('/', ".")) } else { name.to_owned() };
        olo_mail::utf7::encode(&name)
    }

    fn here(&self, name: &str) -> String {
        let name = olo_mail::utf7::decode(name);
        match name.strip_prefix("INBOX.") {
            Some(n) if self.able().dots => n.replace('.', "/"),
            _ if name.eq_ignore_ascii_case("INBOX") => "INBOX".into(),
            _ => name,
        }
    }

    fn run(mut self, s: &TcpStream) -> std::io::Result<()> {
        s.set_read_timeout(Some(Duration::from_secs(600)))?;
        s.set_nodelay(true)?;
        let mut from = BufReader::new(s);
        self.say(format!("* OK [CAPABILITY {}] A stand-in\r\n", self.abilities()).as_bytes())?;
        loop {
            let mut pieces = Vec::new();
            loop {
                let mut line = Vec::new();
                if from.read_until(b'\n', &mut line)? == 0 {
                    return Ok(());
                }
                while matches!(line.last(), Some(b'\r' | b'\n')) {
                    line.pop();
                }
                let Some(n) = counted(&line) else {
                    pieces.push(Piece::Line(line));
                    break;
                };
                pieces.push(Piece::Line(uncounted(&line).to_vec()));
                self.say(b"+ go on\r\n")?;
                let mut t = vec![0; n];
                from.read_exact(&mut t)?;
                pieces.push(Piece::Counted(t));
            }
            let Some(all) = items(&pieces).filter(|a| a.len() > 1) else {
                self.say(b"* BAD that can't be read\r\n")?;
                continue;
            };
            let tag = text(all.first());
            let mut verb = text(all.get(1)).to_uppercase();
            let mut rest = &all[2..];
            if verb == "UID" {
                verb = format!("UID {}", text(rest.first()).to_uppercase());
                rest = rest.get(1..).unwrap_or(&[]);
            }
            let line: String = pieces
                .iter()
                .map(|p| match p {
                    Piece::Counted(l) if l.len() > 1000 => format!("{{{}}}", l.len()),
                    Piece::Line(l) | Piece::Counted(l) => String::from_utf8_lossy(l).into_owned(),
                })
                .collect();
            let line = line.strip_prefix(&tag).unwrap_or("").trim().to_owned();
            self.inner.asked.lock().unwrap().push(if matches!(verb.as_str(), "LOGIN" | "AUTHENTICATE") { verb.clone() } else { line.clone() });
            let early = matches!(verb.as_str(), "CAPABILITY" | "ID" | "ENABLE" | "NAMESPACE" | "NOOP" | "LOGIN" | "AUTHENTICATE" | "LOGOUT");
            let fault = {
                let mut f = self.inner.faults.lock().unwrap();
                let at = f.iter().position(|(c, _)| if c.is_empty() { !early } else { line.to_uppercase().starts_with(&c.to_uppercase()) });
                at.map(|i| f.remove(i).1)
            };
            match &fault {
                Some(Fault::Away) => {
                    self.inner.closed.store(1, Ordering::Relaxed);
                    return Ok(());
                }
                Some(Fault::No(code)) => {
                    self.say(format!("{tag} NO [{code}] Not now\r\n").as_bytes())?;
                    continue;
                }
                _ => {}
            }
            if verb == "LOGOUT" {
                self.say(format!("* BYE\r\n{tag} OK\r\n").as_bytes())?;
                return Ok(());
            }
            if verb == "AUTHENTICATE" && rest.len() < 2 {
                self.say(b"+ \r\n")?;
                let mut l = String::new();
                from.read_line(&mut l)?;
                let said = self.sign_in(l.trim());
                self.end(&tag, said)?;
                continue;
            }
            let mut out = Vec::new();
            let done = self.does(&verb, rest, &mut out);
            if fault == Some(Fault::Lost) {
                return Ok(());
            }
            self.say_all(out, &tag, done)?;
        }
    }

    fn end(&mut self, tag: &str, done: Done) -> std::io::Result<()> {
        self.say_all(Vec::new(), tag, done)
    }

    /// (In one piece: the network waits before it sends a second.)
    fn say_all(&mut self, mut out: Vec<u8>, tag: &str, done: Done) -> std::io::Result<()> {
        let words = match done {
            Ok(w) => format!("OK {w}"),
            Err(w) => w,
        };
        out.extend_from_slice(format!("{tag} {}\r\n", words.trim_end()).as_bytes());
        self.say(&out)
    }

    fn sign_in(&mut self, plain: &str) -> Done {
        let said = STANDARD.decode(plain).unwrap_or_default();
        let said = String::from_utf8_lossy(&said).into_owned();
        let mut parts = said.split('\0').skip(1);
        let (user, password) = (parts.next().unwrap_or("").to_owned(), parts.next().unwrap_or("").to_owned());
        self.enter(&user, &password)
    }

    fn enter(&mut self, user: &str, password: &str) -> Done {
        let known = self.inner.world.lock().unwrap().boxes.contains_key(user);
        if !known || password != PASSWORD {
            return no("AUTHENTICATIONFAILED", "Not that one");
        }
        self.who = user.to_owned();
        Ok(format!("[CAPABILITY {}] Hello", self.abilities()))
    }

    /// Gives every mail that came a number, and takes those that went away.
    fn with<T>(&self, f: impl FnOnce(&mut Mailbox, &mut Account) -> T) -> Option<T> {
        let mut w = self.inner.world.lock().unwrap();
        let b = w.boxes.get_mut(&self.who)?;
        let mut all = self.inner.accounts.lock().unwrap();
        let a = all.entry(self.who.clone()).or_default();
        reconcile(b, a);
        let out = f(b, a);
        reconcile(b, a);
        Some(out)
    }

    fn does(&mut self, verb: &str, rest: &[Item], out: &mut Vec<u8>) -> Done {
        let able = self.able();
        if self.who.is_empty() && !matches!(verb, "CAPABILITY" | "ID" | "NOOP" | "LOGIN" | "AUTHENTICATE") {
            return Err("BAD Who is it?".into());
        }
        match verb {
            "CAPABILITY" => {
                out.extend_from_slice(format!("* CAPABILITY {}\r\n", self.abilities()).as_bytes());
                Ok("Done".into())
            }
            "NOOP" | "SUBSCRIBE" | "UNSUBSCRIBE" => Ok("Done".into()),
            "ID" => {
                out.extend_from_slice(b"* ID NIL\r\n");
                Ok("Done".into())
            }
            "ENABLE" => {
                self.resyncs = able.resyncs && rest.iter().any(|i| i.is("QRESYNC"));
                out.extend_from_slice(if self.resyncs { b"* ENABLED QRESYNC\r\n" } else { b"* ENABLED\r\n" });
                Ok("Done".into())
            }
            "NAMESPACE" => {
                out.extend_from_slice(if able.dots { b"* NAMESPACE ((\"INBOX.\" \".\")) NIL NIL\r\n" } else { b"* NAMESPACE ((\"\" \"/\")) NIL NIL\r\n" });
                Ok("Done".into())
            }
            "LOGIN" => self.enter(&text(rest.first()), &text(rest.get(1))),
            "AUTHENTICATE" => self.sign_in(&text(rest.get(1))),
            "LIST" => self.list(rest, out),
            "STATUS" => {
                let name = self.here(&text(rest.first()));
                match self.status(&name, rest.get(1).map(Item::list).unwrap_or_default()) {
                    Some(l) => {
                        out.extend_from_slice(l.as_bytes());
                        Ok("Done".into())
                    }
                    None => no("NONEXISTENT", "No such folder"),
                }
            }
            "APPEND" => self.append(rest),
            "SELECT" | "EXAMINE" => self.select(verb == "EXAMINE", rest, out),
            "CREATE" => {
                let name = self.here(&text(rest.first()));
                let made = self.with(|b, _| {
                    if b.places.iter().any(|p| p.id == name) {
                        return false;
                    }
                    b.places.push(Place {
                        id: name.clone(),
                        name: name.clone(),
                        role: match name.as_str() {
                            "Archive" => Role::Archive,
                            "Drafts" => Role::Drafts,
                            "Sent" => Role::Sent,
                            _ => Role::Own,
                        },
                        alone: true,
                        shown: Shown::Always,
                        unlisted: false,
                        colour: None,
                    });
                    true
                });
                if made == Some(true) { Ok("Done".into()) } else { no(if able.uses { "ALREADYEXISTS" } else { "" }, "It is there") }
            }
            // (What stands in it goes along, and nobody warns of mail that is
            // thrown away.)
            "RENAME" => {
                let (old, new) = (self.here(&text(rest.first())), self.here(&text(rest.get(1))));
                let done = self.with(|b, a| {
                    if b.places.iter().any(|p| p.id == new) || !b.call(&old, &new, true) {
                        return false;
                    }
                    let mine: Vec<String> = a.folders.keys().filter(|f| **f == old || f.starts_with(&format!("{old}/"))).cloned().collect();
                    for f in mine {
                        if let Some(k) = a.folders.remove(&f) {
                            a.folders.insert(format!("{new}{}", &f[old.len()..]), k);
                        }
                    }
                    true
                });
                if done == Some(true) { Ok("Done".into()) } else { no("", "No such folder, or that name is taken") }
            }
            "DELETE" => {
                let name = self.here(&text(rest.first()));
                let done = self.with(|b, _| {
                    let there = b.places.iter().any(|p| p.id == name);
                    b.drop_place(&name);
                    there
                });
                if done == Some(true) { Ok("Done".into()) } else { no(if able.uses { "NONEXISTENT" } else { "" }, "No such folder") }
            }
            v if v.starts_with("UID ") => {
                let Some((folder, to_read)) = self.open.clone() else { return Err("BAD No folder is open".into()) };
                match &v[4..] {
                    "SEARCH" => self.search(&folder, rest, out),
                    "FETCH" => self.fetch(&folder, rest, out),
                    "STORE" | "MOVE" | "EXPUNGE" | "COPY" if to_read && &v[4..] != "COPY" => no("", "It is open to be read"),
                    "STORE" => self.store(&folder, rest),
                    "MOVE" if able.moves => self.take(&folder, rest, true, out),
                    "COPY" => self.take(&folder, rest, false, out),
                    "EXPUNGE" if able.tells => self.expunge(&folder, rest),
                    _ => Err("BAD What is that?".into()),
                }
            }
            _ => Err("BAD What is that?".into()),
        }
    }

    fn append(&mut self, rest: &[Item]) -> Done {
        let able = self.able();
        let name = self.here(&text(rest.first()));
        let flags: Vec<String> = rest.get(1).map(Item::list).unwrap_or_default().iter().map(|f| text(Some(f)).to_lowercase()).collect();
        if flags != ["\\draft", "\\seen"] {
            return Err("BAD Only drafts are put here".into());
        }
        let at = jiff::fmt::strtime::parse("%d-%b-%Y %H:%M:%S %z", text(rest.get(2))).and_then(|t| t.to_timestamp()).map_err(|e| format!("BAD {e}"))?.as_millisecond();
        let raw = rest.get(3).and_then(Item::bytes).ok_or("BAD Where is it?")?.to_vec();
        let done = self.with(|b, a| {
            let role = b.places.iter().find(|p| p.id == name)?.role;
            let n = b.import(role, b.belongs(&raw), &raw, at);
            reconcile(b, a);
            let k = a.folders.get(&name)?;
            Some((k.validity, k.mails.iter().find(|m| m.1.n == n).map_or(0, |m| *m.0)))
        });
        match done.flatten() {
            Some((validity, uid)) if able.tells => Ok(format!("[APPENDUID {validity} {uid}] Done")),
            Some(_) => Ok("Done".into()),
            None => no("TRYCREATE", "No such folder"),
        }
    }

    fn list(&mut self, rest: &[Item], out: &mut Vec<u8>) -> Done {
        let able = self.able();
        let ends = rest.iter().position(|i| i.is("RETURN")).and_then(|i| rest.get(i + 1)).map(Item::list).unwrap_or_default();
        let wants = ends.iter().position(|i| i.is("STATUS")).and_then(|i| ends.get(i + 1)).map(Item::list);
        let places = self.with(|b, _| b.places.clone()).unwrap_or_default();
        for p in &places {
            let uses = match p.role {
                Role::Sent => " \\Sent",
                Role::Drafts => " \\Drafts",
                Role::Archive => " \\Archive",
                Role::Spam => " \\Junk",
                Role::Trash => " \\Trash",
                _ => "",
            };
            let uses = if able.uses { uses } else { "" };
            let between = if able.dots { "." } else { "/" };
            out.extend_from_slice(format!("* LIST (\\HasNoChildren{uses}) \"{between}\" {}\r\n", quoted(&self.there(&p.id))).as_bytes());
            if let (Some(w), true) = (wants, able.all) {
                out.extend_from_slice(self.status(&p.id, w).unwrap_or_default().as_bytes());
            }
        }
        Ok("Done".into())
    }

    fn status(&self, name: &str, wants: &[Item]) -> Option<String> {
        let words = self.with(|_, a| {
            let k = a.folders.get(name)?;
            let mut words = Vec::new();
            let old = self.open.as_ref().is_some_and(|o| o.0 == name);
            for w in wants {
                let w = text(Some(w)).to_uppercase();
                let n = match w.as_str() {
                    w if old && self.then.contains_key(w) => self.then[w],
                    "MESSAGES" => k.mails.len() as u64,
                    "UIDNEXT" => u64::from(k.next),
                    "UIDVALIDITY" => u64::from(k.validity),
                    "UNSEEN" => k.mails.values().filter(|m| m.unread).count() as u64,
                    "HIGHESTMODSEQ" => k.last(),
                    _ => continue,
                };
                words.push(format!("{w} {n}"));
            }
            Some(words.join(" "))
        })??;
        Some(format!("* STATUS {} ({words})\r\n", quoted(&self.there(name))))
    }

    fn select(&mut self, to_read: bool, rest: &[Item], out: &mut Vec<u8>) -> Done {
        let able = self.able();
        let name = self.here(&text(rest.first()));
        self.open = None;
        let since: Option<(u32, u64)> = rest.get(1).and_then(|p| {
            let at = p.list().iter().position(|i| i.is("QRESYNC"))?;
            let l = p.list().get(at + 1)?.list();
            Some((l.first()?.number()?, l.get(1)?.number()?))
        });
        if since.is_some() && !self.resyncs {
            return Err("BAD Not without ENABLE".into());
        }
        let said = self.with(|_, a| {
            let k = a.folders.get(&name)?;
            let mut s = format!("* {} EXISTS\r\n* 0 RECENT\r\n* OK [UIDVALIDITY {}] it\r\n* OK [UIDNEXT {}] next\r\n", k.mails.len(), k.validity, k.next);
            if able.counts {
                s += &format!("* OK [HIGHESTMODSEQ {}] last\r\n", k.last());
            }
            if let Some((v, c)) = since
                && v == k.validity
            {
                let gone: Vec<u32> = k.gone.iter().filter(|g| g.1 > c).map(|g| g.0).collect();
                if !gone.is_empty() {
                    s += &format!("* VANISHED (EARLIER) {}\r\n", set(&gone));
                }
                for (i, (u, m)) in k.mails.iter().enumerate().filter(|(_, (_, m))| m.change > c) {
                    s += &format!("* {} FETCH (UID {u} FLAGS ({}) MODSEQ ({}))\r\n", i + 1, m.flags(), m.change);
                }
            }
            let then = [("MESSAGES", k.mails.len() as u64), ("UIDNEXT", u64::from(k.next)), ("UNSEEN", k.mails.values().filter(|m| m.unread).count() as u64), ("HIGHESTMODSEQ", k.last())];
            Some((s, then.map(|(k, n)| (k.to_owned(), n)).into()))
        });
        let Some(Some((s, then))) = said else { return no(if able.uses { "NONEXISTENT" } else { "" }, "No such folder") };
        out.extend_from_slice(s.as_bytes());
        (self.open, self.then) = (Some((name, to_read)), then);
        Ok(if to_read { "[READ-ONLY] Open" } else { "[READ-WRITE] Open" }.into())
    }

    /// The numbers that a set in a command names.
    fn of(k: &Kept, set: &str) -> Vec<u32> {
        let last = k.mails.keys().next_back().copied().unwrap_or(0);
        let mut out = Vec::new();
        for p in set.split(',') {
            let n = |s: &str| if s == "*" { Some(last) } else { s.parse().ok() };
            let (a, b) = p.split_once(':').unwrap_or((p, p));
            if let (Some(a), Some(b)) = (n(a), n(b)) {
                out.extend(k.mails.range(a.min(b)..=a.max(b)).map(|m| *m.0));
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    fn search(&mut self, folder: &str, rest: &[Item], out: &mut Vec<u8>) -> Done {
        let able = self.able();
        let rest = if rest.first().is_some_and(|i| i.is("CHARSET")) { rest.get(2..).unwrap_or(&[]) } else { rest };
        let found = self.with(|b, a| -> Result<Vec<u32>, String> {
            let k = a.folders.get(folder).ok_or("NO Gone")?;
            let mut out = Vec::new();
            for (u, m) in &k.mails {
                let mut i = 0;
                let mut yes = true;
                while i < rest.len() {
                    yes &= fits(able, b, k, *u, m, rest, &mut i)?;
                }
                if yes {
                    out.push(*u);
                }
            }
            Ok(out)
        });
        let found = found.unwrap_or(Err("NO Gone".into()))?;
        out.extend_from_slice(b"* SEARCH");
        for u in found {
            out.extend_from_slice(format!(" {u}").as_bytes());
        }
        out.extend_from_slice(b"\r\n");
        Ok("Done".into())
    }

    fn fetch(&mut self, folder: &str, rest: &[Item], out: &mut Vec<u8>) -> Done {
        let able = self.able();
        let since: Option<u64> = rest.get(2).and_then(|p| p.list().get(1)?.number());
        let old = |w: &Item| w.list().iter().chain([w]).any(|i| i.is("EMAILID") || i.is("THREADID"));
        if able.newer && rest.get(1).is_some_and(old) {
            return Err("BAD Not in that form".into());
        }
        let wants: Vec<String> = rest.get(1).map(|w| if let Item::List(l) = w { l.iter().map(|i| text(Some(i))).collect() } else { vec![text(Some(w))] }).unwrap_or_default();
        self.with(|b, a| {
            let Some(k) = a.folders.get(folder) else { return };
            let of = Self::of(k, &text(rest.first()));
            for (i, (u, m)) in k.mails.iter().enumerate() {
                if !of.contains(u) || since.is_some_and(|s| m.change <= s) {
                    continue;
                }
                let raw = b.raw(m.n).unwrap_or_default();
                let mut said: Vec<Vec<u8>> = Vec::new();
                for w in &wants {
                    let upper = w.to_uppercase();
                    let words = match upper.as_str() {
                        "UID" => format!("UID {u}"),
                        "FLAGS" => format!("FLAGS ({})", m.flags()),
                        "INTERNALDATE" => format!(
                            "INTERNALDATE \"{}\"",
                            jiff::Timestamp::from_millisecond(b.messages[&m.n].at).unwrap_or_default().to_zoned(jiff::tz::TimeZone::UTC).strftime("%e-%b-%Y %H:%M:%S %z")
                        ),
                        // (Its size is that of its text, whatever the account
                        // says of it.)
                        "RFC822.SIZE" => format!("RFC822.SIZE {}", raw.len()),
                        "EMAILID" if able.names => format!("EMAILID ({})", hex(m.n)),
                        "OBJECTID" if able.names => format!("OBJECTID (EMAILID {} THREADID {})", hex(m.n), hex(b.messages[&m.n].thread)),
                        "THREADID" if able.names => format!("THREADID ({})", hex(b.messages[&m.n].thread)),
                        "BODYSTRUCTURE" => format!("BODYSTRUCTURE {}", structure(&raw)),
                        _ => {
                            let Some(section) = upper.strip_prefix("BODY.PEEK[").and_then(|s| s.strip_suffix(']')) else { continue };
                            let mut l = format!("BODY[{section}] ").into_bytes();
                            match part(&raw, section) {
                                Some(p) => {
                                    l.extend_from_slice(format!("{{{}}}\r\n", p.len()).as_bytes());
                                    l.extend_from_slice(&p);
                                }
                                None => l.extend_from_slice(b"NIL"),
                            }
                            said.push(l);
                            continue;
                        }
                    };
                    said.push(words.into_bytes());
                }
                if since.is_some() {
                    said.push(format!("MODSEQ ({})", m.change).into_bytes());
                }
                out.extend_from_slice(format!("* {} FETCH (", i + 1).as_bytes());
                out.extend_from_slice(&said.join(&b' '));
                out.extend_from_slice(b")\r\n");
            }
        });
        Ok("Done".into())
    }

    fn store(&mut self, folder: &str, rest: &[Item]) -> Done {
        let able = self.able();
        let how = text(rest.get(1)).to_uppercase();
        let yes = how.starts_with('+');
        let flags: Vec<String> = rest.get(2).map(Item::list).unwrap_or_default().iter().map(|f| text(Some(f)).to_lowercase()).collect();
        let to = |f: &str| flags.iter().any(|x| x == f).then_some(yes);
        self.with(|b, a| {
            let Some(k) = a.folders.get_mut(folder) else { return };
            for u in Self::of(k, &text(rest.first())) {
                let Some(m) = k.mails.get_mut(&u) else { continue };
                let (seen, starred, deleted) = (to("\\seen"), to("\\flagged"), to("\\deleted"));
                if let Some(d) = deleted
                    && d != m.deleted
                {
                    m.deleted = d;
                    a.change += 1;
                    m.change = a.change;
                    // (To everyone who looks it isn't there any more, unless
                    // it is nowhere else.)
                    let others: Vec<String> = b.messages.get(&m.n).map(|k| k.places.iter().filter(|p| *p != folder).cloned().collect()).unwrap_or_default();
                    // (A draft that can't be taken away alone: this server
                    // does it by itself, sooner or later. Here at once.)
                    if d && others.is_empty() && !able.tells && b.drafts.values().any(|x| *x == m.n) {
                        b.remove(m.n);
                        continue;
                    }
                    if d && !others.is_empty() {
                        m.ghost = true;
                        b.mark(m.n, &Mark { add: others, remove: vec![folder.to_owned()], ..Mark::default() });
                    }
                }
                if seen.is_some() || starred.is_some() {
                    b.mark(m.n, &Mark { unread: seen.map(|s| !s), starred, ..Mark::default() });
                }
            }
        });
        Ok("Done".into())
    }

    /// Moves or copies.
    fn take(&mut self, folder: &str, rest: &[Item], away: bool, out: &mut Vec<u8>) -> Done {
        let able = self.able();
        let to = self.here(&text(rest.get(1)));
        let done = self.with(|b, a| {
            if !b.places.iter().any(|p| p.id == to) {
                return None;
            }
            let from = a.folders.get(folder)?;
            let of: Vec<(u32, u64)> = Self::of(from, &text(rest.first())).into_iter().map(|u| (u, from.mails[&u].n)).collect();
            for (_, n) in &of {
                let mut all: Vec<String> = b.messages.get(n)?.places.iter().filter(|p| !(away && *p == folder)).cloned().collect();
                all.push(to.clone());
                b.mark(*n, &Mark { add: all, remove: if away { vec![folder.to_owned()] } else { Vec::new() }, ..Mark::default() });
            }
            reconcile(b, a);
            let there = a.folders.get(&to)?;
            let new: Vec<u32> = of.iter().filter_map(|(_, n)| there.mails.iter().rev().find(|m| m.1.n == *n).map(|m| *m.0)).collect();
            Some((there.validity, of.iter().map(|o| o.0).collect::<Vec<_>>(), new))
        });
        let Some(Some((validity, old, new))) = done else { return no("TRYCREATE", "No such folder") };
        let list = |v: &[u32]| v.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
        let code = if able.tells && !old.is_empty() { format!("[COPYUID {validity} {} {}] ", list(&old), list(&new)) } else { String::new() };
        if away {
            if !code.is_empty() {
                out.extend_from_slice(format!("* OK {code}Moved\r\n").as_bytes());
            }
            return Ok("Done".into());
        }
        Ok(format!("{code}Done"))
    }

    fn expunge(&mut self, folder: &str, rest: &[Item]) -> Done {
        self.with(|b, a| {
            let Some(k) = a.folders.get_mut(folder) else { return };
            for u in Self::of(k, &text(rest.first())) {
                if let Some(m) = k.mails.get(&u).copied().filter(|m| m.deleted) {
                    k.mails.remove(&u);
                    a.change += 1;
                    k.gone.push((u, a.change));
                    if !m.ghost {
                        b.remove(m.n);
                    }
                }
            }
        });
        Ok("Done".into())
    }
}

impl One {
    fn flags(&self) -> String {
        [(!self.unread, "\\Seen"), (self.starred, "\\Flagged"), (self.deleted, "\\Deleted")].iter().filter(|f| f.0).map(|f| f.1).collect::<Vec<_>>().join(" ")
    }
}

impl Kept {
    fn last(&self) -> u64 {
        self.mails.values().map(|m| m.change).chain(self.gone.iter().map(|g| g.1)).max().unwrap_or(1)
    }
}

/// The folders as the account is now.
fn reconcile(b: &Mailbox, a: &mut Account) {
    a.folders.retain(|f, _| b.places.iter().any(|p| p.id == *f));
    for p in &b.places {
        if !a.folders.contains_key(&p.id) {
            a.made += 1;
            a.folders.insert(p.id.clone(), Kept { validity: 1_700_000_000 + a.made, next: 1, ..Kept::default() });
        }
        let Some(k) = a.folders.get_mut(&p.id) else { continue };
        let mut here: BTreeSet<u64> = BTreeSet::new();
        let mut gone = Vec::new();
        for (u, m) in &mut k.mails {
            let now = b.messages.get(&m.n);
            match now.filter(|x| m.ghost || x.places.contains(&p.id)) {
                Some(x) => {
                    // (A mail that comes back gets a new number beside it.)
                    if !m.ghost {
                        here.insert(m.n);
                    }
                    if (m.unread, m.starred) != (x.unread, x.starred) {
                        a.change += 1;
                        *m = One { unread: x.unread, starred: x.starred, change: a.change, ..*m };
                    }
                }
                None => gone.push(*u),
            }
        }
        for u in gone {
            k.mails.remove(&u);
            a.change += 1;
            k.gone.push((u, a.change));
        }
        // (The oldest gets the lowest number, as when they came in.)
        for (_, n) in b.order.iter().rev() {
            let x = &b.messages[n];
            if x.places.contains(&p.id) && !here.contains(n) {
                a.change += 1;
                k.mails.insert(k.next, One { n: *n, unread: x.unread, starred: x.starred, deleted: false, ghost: false, change: a.change });
                k.next += 1;
            }
        }
    }
}

/// Whether a mail is what one key of a search asks for.
fn fits(able: Able, b: &Mailbox, k: &Kept, uid: u32, m: &One, keys: &[Item], i: &mut usize) -> Result<bool, String> {
    let key = &keys[*i];
    *i += 1;
    if let Item::List(l) = key {
        let (mut j, mut yes) = (0, true);
        while j < l.len() {
            yes &= fits(able, b, k, uid, m, l, &mut j)?;
        }
        return Ok(yes);
    }
    let raw = || b.raw(m.n).unwrap_or_default();
    let mut next = || {
        *i += 1;
        text(keys.get(*i - 1))
    };
    let has = |within: &str, what: &str| within.to_lowercase().contains(&what.to_lowercase());
    let people = |l: &[mailroom_engine::Address]| l.iter().map(|a| format!("{} <{}>", a.name, a.email)).collect::<Vec<_>>().join(", ");
    let day = |s: &str| {
        let d = jiff::fmt::strtime::parse("%d-%b-%Y", s).ok().and_then(|t| t.to_date().ok()).ok_or_else(|| format!("BAD {s} is no day"))?;
        let at = jiff::Timestamp::from_millisecond(b.messages[&m.n].at).unwrap_or_default().to_zoned(jiff::tz::TimeZone::system()).date();
        Ok::<_, String>((at, d))
    };
    Ok(match text(Some(key)).to_uppercase().as_str() {
        "ALL" => true,
        "NOT" => !fits(able, b, k, uid, m, keys, i)?,
        "OR" => {
            let one = fits(able, b, k, uid, m, keys, i)?;
            fits(able, b, k, uid, m, keys, i)? || one
        }
        "EMAILID" if able.names => next() == hex(m.n),
        "THREADID" if able.names => next() == hex(b.messages[&m.n].thread),
        "SEEN" => !m.unread,
        "UNSEEN" => m.unread,
        "FLAGGED" => m.starred,
        "DELETED" => m.deleted,
        "UNDELETED" => !m.deleted,
        "UID" => Talk::of(k, &next()).contains(&uid),
        "SINCE" => day(&next()).map(|d| d.0 >= d.1)?,
        "BEFORE" => day(&next()).map(|d| d.0 < d.1)?,
        "LARGER" => raw().len() > next().parse().unwrap_or(0),
        "SMALLER" => raw().len() < next().parse().unwrap_or(0),
        "SUBJECT" => has(&Mail::read(&raw(), false).head.subject, &next()),
        "FROM" => has(&people(&[Mail::read(&raw(), false).head.from]), &next()),
        "TO" => has(&people(&Mail::read(&raw(), false).head.to), &next()),
        "CC" => has(&people(&Mail::read(&raw(), false).head.cc), &next()),
        "BCC" => has(&people(&Mail::read(&raw(), false).head.bcc), &next()),
        "TEXT" => {
            let r = Mail::read(&raw(), false);
            let what = next();
            let head = [people(std::slice::from_ref(&r.head.from)), people(&r.head.to), people(&r.head.cc), r.head.subject.clone()];
            head.iter().any(|h| has(h, &what)) || has(&r.words(), &what)
        }
        "HEADER" => {
            let (name, what) = (next().to_lowercase(), next());
            if !able.headers {
                // (As Stalwart does: it doesn't say that it can't.)
                return Ok(false);
            }
            let raw = raw();
            let end = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(raw.len());
            let head = String::from_utf8_lossy(&raw[..end]).replace("\r\n ", " ").replace("\r\n\t", " ");
            head.lines().filter_map(|l| l.split_once(':')).any(|(n, v)| n.to_lowercase() == name && has(v, &what))
        }
        other => return Err(format!("BAD {other} is no question")),
    })
}

/// A piece of a mail as `BODY[…]` names it.
fn part(raw: &[u8], section: &str) -> Option<Vec<u8>> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").map_or(raw.len(), |e| e + 4);
    if section.is_empty() {
        return Some(raw.to_vec());
    }
    if section == "HEADER" {
        return Some(raw[..end].to_vec());
    }
    if let Some(names) = section.strip_prefix("HEADER.FIELDS (").and_then(|n| n.strip_suffix(')')) {
        let mut out = Vec::new();
        let mut on = false;
        for l in raw[..end].split_inclusive(|b| *b == b'\n') {
            if !matches!(l.first(), Some(b' ' | b'\t')) {
                on = l.iter().position(|b| *b == b':').is_some_and(|c| names.split(' ').any(|n| n.as_bytes().eq_ignore_ascii_case(&l[..c])));
            }
            if on {
                out.extend_from_slice(l);
            }
        }
        out.extend_from_slice(b"\r\n");
        return Some(out);
    }
    let (number, mime) = section.strip_suffix(".MIME").map_or((section, false), |n| (n, true));
    let m = MessageParser::default().parse(raw)?;
    let mut at = m.parts().next()?;
    let mut top = true;
    for (depth, n) in number.split('.').enumerate() {
        let n: usize = n.parse().ok()?;
        if matches!(at.kind(), PartKind::Multipart) {
            at = at.children().nth(n.checked_sub(1)?)?;
            top = false;
        } else if n != 1 || depth > 0 {
            return None;
        }
    }
    if mime { (!top).then(|| at.raw_headers().to_vec()) } else { Some(at.raw_body().to_vec()) }
}

/// `BODYSTRUCTURE` of a mail.
fn structure(raw: &[u8]) -> String {
    fn of(p: &MessagePart) -> String {
        let kind = p.content_type();
        let (a, b) = kind.map_or(("text".to_owned(), "plain".to_owned()), |k| (k.ctype().to_owned(), k.subtype().unwrap_or("plain").to_owned()));
        if matches!(p.kind(), PartKind::Multipart) {
            let all: String = p.children().map(|q| of(&q)).collect();
            return format!("({all} {})", quoted(&b.to_uppercase()));
        }
        let size = p.raw_body().len();
        let name = p.attachment_name().map_or("NIL".to_owned(), |n| format!("(\"NAME\" {})", quoted(n)));
        let id = p.content_id().map_or("NIL".to_owned(), |i| quoted(&format!("<{i}>")));
        let how = p.content_transfer_encoding().unwrap_or("7bit").to_uppercase();
        let laid = p.content_disposition().map_or("NIL".to_owned(), |d| {
            let name = p.attachment_name().map_or("NIL".to_owned(), |n| format!("(\"FILENAME\" {})", quoted(n)));
            format!("({} {name})", quoted(&d.ctype().to_uppercase()))
        });
        let lines = if a.eq_ignore_ascii_case("text") { " 1" } else { "" };
        format!("({} {} {name} {id} NIL {} {size}{lines} NIL {laid})", quoted(&a.to_uppercase()), quoted(&b.to_uppercase()), quoted(&how))
    }
    let parsed = MessageParser::default().parse(raw);
    let root = parsed.as_ref().and_then(|m| m.parts().next());
    root.map_or_else(|| "(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 0 0)".into(), |r| of(&r))
}

/// Who asks what, for a test that reads the list.
pub fn is_change(command: &str) -> bool {
    let c = command.to_uppercase();
    ["UID STORE", "UID MOVE", "UID COPY", "UID EXPUNGE", "CREATE", "SELECT", "SUBSCRIBE", "UNSUBSCRIBE", "APPEND", "DELETE", "RENAME", "EXPUNGE", "CLOSE"].iter().any(|v| c.starts_with(v))
}
