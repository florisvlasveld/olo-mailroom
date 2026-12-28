//! The scenes with two real servers, Dovecot and Stalwart, which
//! `tools/servers` starts. What is there is kept the same as an invented
//! account: before a scene looks into that, it is read from the server, and
//! what the scene changed in it is done at the server afterwards, on a
//! connection of its own that knows nothing of ours.

mod own;
#[path = "../../mailroom-engine/tests/scenes/mod.rs"]
mod scenes;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use mailroom_engine::{
    Fault, Role, Store,
    guard::Mode,
    model::Place,
    provider::{Can, Changes, Cursor, Found, Got, Hello, How, Mark, Page, Provider, Raw, Went, Which},
    search::Query,
    standin::{Mailbox, World},
};
use mailroom_imap::{
    Door, Imap, Out,
    standin::{self, Standin},
};
use olo_mail::{
    Account, Auth, Security, SentCopy, SmtpEndpoint,
    smtp::{Submission, send_at},
};
use olo_sync::Mutex;
use scenes::Desk;

/// The scenes play a year earlier than usual: a real server knows what day it
/// is, and takes no mail from days to come.
fn now() -> jiff::Zoned {
    "2026-01-14T14:05[Europe/Amsterdam]".parse().unwrap()
}

struct Server {
    plain: u16,
    tls: u16,
    pinned: String,
    /// Where it takes mail to send. 0: it doesn't.
    out: u16,
    password: String,
}

fn server(name: &str) -> Server {
    let all = std::env::var("MAILROOM_SERVERS").expect("tools/servers says what this needs");
    let one = all.split(' ').find_map(|s| s.strip_prefix(name)?.strip_prefix(':')).expect("such a server");
    let mut parts = one.split(':');
    let mut next = || parts.next().unwrap().to_owned();
    Server { plain: next().parse().unwrap(), tls: next().parse().unwrap(), pinned: next(), out: next().parse().unwrap(), password: std::env::var("MAILROOM_SERVERS_PASSWORD").unwrap() }
}

/// The least that speaks IMAP: one command after the other, and what comes
/// back as text.
struct Plain {
    from: BufReader<TcpStream>,
    open: Option<String>,
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", olo_mail::utf7::encode(s).replace('\\', "\\\\").replace('"', "\\\""))
}

impl Plain {
    fn sign_in(s: &Server, user: &str) -> Plain {
        let mut p = Plain { from: BufReader::new(TcpStream::connect(("127.0.0.1", s.plain)).unwrap()), open: None };
        p.from.get_ref().set_nodelay(true).unwrap();
        p.line();
        p.ask(&format!("LOGIN {} {}", quoted(user), quoted(&s.password)));
        p
    }

    fn line(&mut self) -> String {
        let mut out = Vec::new();
        loop {
            let at = out.len();
            assert!(self.from.read_until(b'\n', &mut out).unwrap() > 0, "the server hung up");
            while matches!(out.last(), Some(b'\r' | b'\n')) {
                out.pop();
            }
            let l = String::from_utf8_lossy(&out[at..]).into_owned();
            let Some(n) = l.strip_suffix('}').and_then(|l| l.rsplit_once('{')?.1.parse().ok()) else { return String::from_utf8_lossy(&out).into_owned() };
            let mut some = vec![0; n];
            self.from.read_exact(&mut some).unwrap();
            out.extend(some);
        }
    }

    fn send(&mut self, bytes: &[u8]) {
        self.from.get_mut().write_all(bytes).unwrap();
    }

    /// The lines of the answer. It has to be OK.
    fn ask(&mut self, command: &str) -> Vec<String> {
        self.send(format!("a {command}\r\n").as_bytes());
        self.rest(command)
    }

    fn rest(&mut self, command: &str) -> Vec<String> {
        let mut out = Vec::new();
        loop {
            let l = self.line();
            if let Some(how) = l.strip_prefix("a ") {
                assert!(how.starts_with("OK"), "{command}: {how}");
                return out;
            }
            out.push(l);
        }
    }

    fn enter(&mut self, folder: &str) {
        if self.open.as_deref() != Some(folder) {
            self.ask(&format!("SELECT {}", quoted(folder)));
            self.open = Some(folder.to_owned());
        }
    }

    /// Folders with what each is for.
    fn folders(&mut self) -> Vec<(String, String)> {
        let all = self.ask("LIST \"\" \"*\" RETURN (SPECIAL-USE)");
        all.iter()
            .filter_map(|l| {
                let (flags, rest) = l.strip_prefix("* LIST (")?.split_once(") ")?;
                let name = rest.strip_prefix("\"/\" ")?.trim_matches('"');
                // (Some are only a level above others.)
                let real = !["\\noselect", "\\nonexistent"].iter().any(|f| flags.to_lowercase().contains(f));
                real.then(|| (olo_mail::utf7::decode(name), flags.to_owned()))
            })
            .collect()
    }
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
    wire: Plain,
    /// Which mail has which ID of its own.
    ids: HashMap<String, u64>,
    uids: BTreeMap<(String, u64), String>,
    names: Arc<Mutex<HashMap<u64, (String, String)>>>,
    /// The server names mails, in the newer form.
    named: bool,
}

fn own_id(text: &str) -> Option<String> {
    let at = text.to_ascii_lowercase().find("message-id:")? + 11;
    Some(text[at..].split(['\r', '\n']).next()?.trim().to_owned())
}

fn between<'a>(text: &'a str, a: &str, b: char) -> Option<&'a str> {
    text.split_once(a)?.1.split(b).next()
}

impl Mirror {
    fn begin(s: &Server, user: &str, address: &str) -> Mirror {
        let mut wire = Plain::sign_in(s, user);
        let able = wire.ask("CAPABILITY").concat();
        // What an earlier run left goes, the lowest level first.
        let mut left = wire.folders();
        left.sort_by_key(|f| std::cmp::Reverse(f.0.matches('/').count()));
        for (name, flags) in left {
            if flags.contains("\\Sent") || flags.contains("\\Drafts") || flags.contains("\\Trash") || flags.contains("\\Junk") || name == "INBOX" {
                wire.enter(&name);
                wire.ask("UID STORE 1:* +FLAGS.SILENT (\\Deleted)");
                wire.ask("EXPUNGE");
            } else {
                wire.ask("SELECT INBOX");
                wire.open = Some("INBOX".into());
                wire.ask(&format!("DELETE {}", quoted(&name)));
            }
        }
        let mut world = World::new("ordinary", &now());
        let b = world.boxes.get_mut(address).unwrap();
        standin::folders(b);
        // The server has some folders already, by names of its own.
        let there = wire.folders();
        for (role, flag) in [(Role::Sent, "\\Sent"), (Role::Drafts, "\\Drafts"), (Role::Trash, "\\Trash"), (Role::Spam, "\\Junk")] {
            if let Some((name, _)) = there.iter().find(|t| t.1.contains(flag)) {
                let p = b.places.iter_mut().find(|p| p.role == role).unwrap();
                let old = std::mem::replace(&mut p.id, name.clone());
                p.name = name.clone();
                for k in b.messages.values_mut() {
                    if k.places.remove(&old) {
                        k.places.insert(name.clone());
                    }
                }
            }
        }
        for p in &b.places {
            if !there.iter().any(|t| t.0 == p.id) {
                wire.ask(&format!("CREATE {}", quoted(&p.id)));
            }
        }
        let mut m = Mirror { world, address: address.into(), wire, ids: HashMap::new(), uids: BTreeMap::new(), names: Arc::default(), named: able.contains("OBJECTID+") };
        m.push(&BTreeMap::new(), &m.world.boxes[address].places.clone());
        m
    }

    fn mail(&mut self) -> &mut Mailbox {
        self.world.boxes.get_mut(&self.address).unwrap()
    }

    fn now(&self) -> BTreeMap<u64, One> {
        self.world.boxes[&self.address].messages.iter().map(|(n, k)| (*n, One { places: k.places.clone(), unread: k.unread, starred: k.starred })).collect()
    }

    fn look(&mut self, f: &mut dyn FnMut(&mut World)) {
        self.pull();
        let (before, places) = (self.now(), self.mail().places.clone());
        f(&mut self.world);
        self.push(&before, &places);
    }

    /// The invented account becomes what is at the server.
    fn pull(&mut self) {
        let mut all: BTreeMap<u64, One> = BTreeMap::new();
        self.uids.clear();
        let folders = self.wire.folders();
        let what = if self.named { "UID FLAGS OBJECTID" } else { "UID FLAGS" };
        for (name, _) in &folders {
            self.wire.enter(name);
            self.wire.ask("NOOP");
            for l in self.wire.ask(&format!("UID FETCH 1:* ({what} BODY.PEEK[HEADER.FIELDS (MESSAGE-ID)])")) {
                if !l.contains(" FETCH (") || !l.contains("BODY[") {
                    continue;
                }
                let id = own_id(l.split_once("BODY[").unwrap().1.split_once(']').unwrap().1).unwrap();
                let n = *self.ids.get(&id).unwrap_or_else(|| panic!("a mail nobody put there: {l}"));
                let flags = between(&l, "FLAGS (", ')').unwrap();
                let uid = between(&l, "UID ", ' ').unwrap().trim_end_matches(')');
                // (One that went to Trash from two folders is there twice.)
                self.uids.entry((name.clone(), n)).and_modify(|u: &mut String| *u += &format!(",{uid}")).or_insert(uid.to_owned());
                let one = all.entry(n).or_insert_with(|| One { places: BTreeSet::new(), unread: false, starred: false });
                one.places.insert(name.clone());
                one.unread |= !flags.contains("\\Seen");
                one.starred |= flags.contains("\\Flagged");
                if self.named {
                    let get = |k: &str| between(&l, k, ' ').unwrap().trim_end_matches(')').to_owned();
                    self.names.lock().unwrap().insert(n, (get("EMAILID "), get("THREADID ")));
                }
            }
        }
        let b = self.world.boxes.get_mut(&self.address).unwrap();
        for n in b.messages.keys().copied().collect::<Vec<_>>() {
            match all.remove(&n) {
                Some(o) => {
                    let k = b.messages.get_mut(&n).unwrap();
                    (k.places, k.unread, k.starred) = (o.places, o.unread, o.starred);
                }
                None => _ = b.remove(n),
            }
        }
        assert!(all.is_empty());
        b.places.retain(|p| folders.iter().any(|f| f.0 == p.id));
        for (name, _) in folders {
            if !b.places.iter().any(|p| p.id == name) {
                let one = b.places.iter().find(|p| p.alone).unwrap().clone();
                b.places.push(Place { id: name.clone(), name, role: Role::Own, ..one });
            }
        }
    }

    /// The server becomes what the invented account is now.
    fn push(&mut self, before: &BTreeMap<u64, One>, places: &[Place]) {
        let b = &self.world.boxes[&self.address];
        let w = &mut self.wire;
        for p in b.places.iter().filter(|p| !places.iter().any(|q| q.id == p.id)) {
            w.ask(&format!("CREATE {}", quoted(&p.id)));
        }
        let mut new = 0;
        // (The oldest first, as they came in.)
        for (_, n) in b.order.iter().rev().filter(|o| !before.contains_key(&o.1)) {
            let (k, raw) = (&b.messages[n], b.raw(*n).unwrap());
            self.ids.insert(own_id(&String::from_utf8_lossy(&raw[..raw.len().min(4000)])).unwrap(), *n);
            let at = jiff::Timestamp::from_millisecond(k.at).unwrap().to_zoned(jiff::tz::TimeZone::UTC).strftime("%d-%b-%Y %H:%M:%S %z").to_string();
            let flags = [(!k.unread, "\\Seen"), (k.starred, "\\Flagged")].iter().filter(|f| f.0).map(|f| f.1).collect::<Vec<_>>().join(" ");
            for p in &k.places {
                w.send(format!("a APPEND {} ({flags}) \"{at}\" {{{}+}}\r\n", quoted(p), raw.len()).as_bytes());
                w.send(&raw);
                w.send(b"\r\n");
                new += 1;
                if new % 20 == 0 {
                    (0..20).for_each(|_| _ = w.rest("APPEND"));
                }
            }
        }
        (0..new % 20).for_each(|_| _ = w.rest("APPEND"));
        for (n, was) in before {
            let now = b.messages.get(n);
            let none = BTreeSet::new();
            let to = now.map_or(&none, |k| &k.places);
            if let Some(k) = now {
                for (yes, had, flag) in [(!k.unread, !was.unread, "\\Seen"), (k.starred, was.starred, "\\Flagged")] {
                    for p in was.places.iter().filter(|_| yes != had) {
                        w.enter(p);
                        w.ask(&format!("UID STORE {} {}FLAGS.SILENT ({flag})", self.uids[&(p.clone(), *n)], if yes { '+' } else { '-' }));
                    }
                }
            }
            let from = was.places.iter().next().unwrap();
            for p in to.difference(&was.places) {
                w.enter(from);
                w.ask(&format!("UID COPY {} {}", self.uids[&(from.clone(), *n)], quoted(p)));
            }
            for p in was.places.difference(to).filter(|p| b.places.iter().any(|q| q.id == **p)) {
                let u = &self.uids[&(p.clone(), *n)];
                w.enter(p);
                w.ask(&format!("UID STORE {u} +FLAGS.SILENT (\\Deleted)"));
                w.ask(&format!("UID EXPUNGE {u}"));
            }
        }
        for p in places.iter().filter(|p| !b.places.iter().any(|q| q.id == p.id)) {
            w.enter("INBOX");
            w.ask(&format!("DELETE {}", quoted(&p.id)));
        }
    }
}

/// The provider, and what goes wrong next. (A real server can't be told to
/// fail.)
struct Failing {
    api: Imap,
    next: Arc<Mutex<Option<Fault>>>,
}

impl Failing {
    fn go(&self) -> Result<&Imap, Fault> {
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

/// Nothing is sent but by the tests that say so.
fn out() -> Out {
    Out { hand: Box::new(|_, _, _| panic!("nobody sends here")), copy: Box::new(|| SentCopy::Append) }
}

fn api(s: &Server, user: &str, address: &str, folder: &Path) -> Imap {
    let door = Door { host: "127.0.0.1".into(), port: s.tls, pinned: Some(s.pinned.clone()), plain: false, user: user.into(), password: s.password.clone() };
    Imap::new(address, Box::new(move || Ok(door.clone())), out(), Box::new(|| Mode::Everything), folder, "a real one").unwrap()
}

/// What the engine calls a mail and its conversation.
type Names = Box<dyn Fn(&Mailbox, u64) -> (String, String) + Send + Sync>;

fn desk(name: &str, address: &str) -> Desk {
    static CLOCK: std::sync::Once = std::sync::Once::new();
    CLOCK.call_once(|| mailroom_engine::clock::set(&now()));
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let s = server(name);
    // (Every test has an account of its own.)
    let user = format!("t{}@harbour.example", NEXT.fetch_add(1, Ordering::Relaxed));
    let mirror = Mirror::begin(&s, &user, address);
    let folder = tempfile::Builder::new().prefix("mailroom-").tempdir_in("/var/tmp").unwrap();
    let copy = folder.path().join("copy");
    let store = Store::open(&copy, address).unwrap();
    let next = Arc::new(Mutex::new(None));
    let names: Names = if mirror.named {
        let all = mirror.names.clone();
        Box::new(move |_, n| all.lock().unwrap()[&n].clone())
    } else {
        Box::new(Standin::names)
    };
    let mirror = Mutex::new(mirror);
    Desk {
        api: Box::new(Failing { api: api(&s, &user, address, &copy), next: next.clone() }),
        store,
        world: Box::new(move |g| mirror.lock().unwrap().look(g)),
        fault: Box::new(move |g| *next.lock().unwrap() = Some(g)),
        lost: Box::new(|_| panic!("a real server can't be told to")),
        cut: Box::new(|| panic!("a real server can't be told to")),
        names,
        now: now(),
        folder: folder.path().to_owned(),
        keep: vec![Box::new(folder)],
    }
}

macro_rules! more {
    ($($name:ident)*) => {
        $( #[test] fn $name() { own::$name(desk(own::SAM)); } )*

        #[test]
        fn a_search_finds_the_same_here_and_there() {
            own::a_search_finds_the_same_here_and_there(desk(own::SAM), false);
        }

        #[test]
        fn a_search_reaches_behind_the_copy() {
            scenes::search::a_search_reaches_behind_the_copy(desk(own::SAM));
        }
    };
}

mod dovecot {
    use super::*;

    fn desk(address: &str) -> Desk {
        super::desk("dovecot", address)
    }

    reading!(desk);
    more! { in_two_places a_large_file_stays_there two_conversations_are_one }
}

mod stalwart {
    use super::*;

    fn desk(address: &str) -> Desk {
        super::desk("stalwart", address)
    }

    reading!(desk);
    // (It decides itself which mails are one conversation.)
    more! { in_two_places a_large_file_stays_there }
}

/// A draft is written on, goes once, and is in Sent then. Who gets it in
/// secret is seen there and nowhere else. (All of them have their account at
/// this server, so nothing leaves it. Dovecot sends nothing: there we only see
/// what would go.)
fn a_draft_goes_once(name: &str) {
    let s = server(name);
    let [me, eva, secret] = [99, 98, 97].map(|n| format!("t{n}@harbour.example"));
    let folder = tempfile::Builder::new().prefix("mailroom-").tempdir_in("/var/tmp").unwrap();
    let door = Door { host: "127.0.0.1".into(), port: s.tls, pinned: Some(s.pinned.clone()), plain: false, user: me.clone(), password: s.password.clone() };
    let taken: Arc<Mutex<Vec<(Vec<String>, String)>>> = Arc::default();
    let (t, port, pinned, password, who) = (taken.clone(), s.out, s.pinned.clone(), s.password.clone(), me.clone());
    let hand = move |from: &str, to: &[String], raw: &[u8]| {
        t.lock().unwrap().push((to.to_vec(), String::from_utf8(raw.to_vec()).unwrap()));
        if port == 0 {
            return Ok(());
        }
        let at = Submission::Remote(SmtpEndpoint { host: "127.0.0.1".into(), port, security: Security::Tls, pinned: Some(pinned.clone()) });
        send_at(&at, &Account { address: who.clone(), provider: olo_mail::Provider::Imap }, &Auth::Password(password.clone()), from, to, raw)
    };
    let i = Imap::new(&me, Box::new(move || Ok(door.clone())), Out { hand: Box::new(hand), copy: Box::new(|| SentCopy::Append) }, Box::new(|| Mode::Everything), folder.path(), "a real one").unwrap();
    let id = format!("mooring-{:x}@harbour.example", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
    let raw = |text: &str| {
        format!(
            "Date: Wed, 14 Jan 2026 14:05:00 +0100\r\nFrom: Sam <{me}>\r\nTo: Eva <{eva}>\r\nBcc: {secret}\r\nSubject: The mooring\r\nMessage-ID: <{id}>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n{text}\r\n"
        )
        .into_bytes()
    };
    let flags = |name: &str, folder: &str| -> Vec<String> {
        let mut p = Plain::sign_in(&s, name);
        p.enter(folder);
        p.ask("UID FETCH 1:* (FLAGS BODY.PEEK[HEADER.FIELDS (MESSAGE-ID)])").into_iter().filter(|l| l.contains(&id)).collect()
    };

    let had = i.drafts().unwrap().len();
    let one = i.keep_draft(None, None, &raw("Pier 4.")).unwrap();
    // (The very same once more, as after an answer that was lost.)
    let same = i.keep_draft(None, None, &raw("Pier 4.")).unwrap();
    assert_eq!((same.draft == one.draft, i.drafts().unwrap().len()), (true, had + 1));
    let two = i.keep_draft(Some(&one.draft), None, &raw("Pier 5, café in front.\r\n.\r\n..and a line with dots.")).unwrap();
    assert!(two.draft == one.draft && two.message != same.message && two.to.len() == 2, "{one:?} {two:?}");
    assert_eq!((i.draft(&two.draft).unwrap().as_ref(), i.drafts().unwrap().len()), (Some(&two), had + 1));
    let Got::Here(m) = i.fetch(std::slice::from_ref(&two.message), How::Whole).unwrap().remove(0) else { panic!("it is gone") };
    assert_eq!((m.at, m.unread), (1_768_395_900_000, false));
    assert!(matches!(&m.raw, Raw::Whole(r) if *r == raw("Pier 5, café in front.\r\n.\r\n..and a line with dots.")));
    let there = i.places().unwrap();
    let folder_of = |r: Role| there.iter().find(|p| p.role == r).unwrap().id.clone();
    let now = flags(&me, &folder_of(Role::Drafts));
    assert!(now.len() == 1 && now[0].contains("\\Draft") && now[0].contains("\\Seen"), "{now:?}");

    assert_eq!(i.went(&two).unwrap(), Went::No);
    assert_eq!(i.send_draft(&two.draft).unwrap(), Went::Handed);
    // (However often it is asked for.)
    assert_eq!((i.send_draft(&two.draft).unwrap(), i.went(&two).unwrap()), (Went::Handed, Went::Handed));
    let (message, thread) = i.file_sent(&two).unwrap();
    assert_eq!(i.file_sent(&two).unwrap(), (message.clone(), thread.clone()));
    assert_eq!(i.went(&two).unwrap(), Went::Yes(message.clone(), thread));
    let Got::Here(m) = i.fetch(&[message], How::Head).unwrap().remove(0) else { panic!("it is gone") };
    assert_eq!((m.places, i.drafts().unwrap().len()), (vec![folder_of(Role::Sent)], had));
    let now = flags(&me, &folder_of(Role::Sent));
    assert!(now.len() == 1 && !now[0].contains("\\Draft") && now[0].contains("\\Seen"), "{now:?}");

    let all = taken.lock().unwrap();
    assert!(all.len() == 1 && all[0].0.len() == 2 && !all[0].1.contains(&secret), "{all:?}");
    if s.out != 0 {
        for who in [&eva, &secret] {
            let until = Instant::now() + Duration::from_secs(20);
            while flags(who, "INBOX").is_empty() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(100));
            }
            let mut p = Plain::sign_in(&s, who);
            p.enter("INBOX");
            let text = p.ask("UID FETCH 1:* (BODY.PEEK[])").into_iter().filter(|l| l.contains(&id)).collect::<Vec<_>>();
            assert_eq!(text.len(), 1, "at {who}");
            assert!(text[0].contains("café in front.\r\n.\r\n..and a line with dots.") && !text[0].to_lowercase().contains("bcc:"), "{}", text[0]);
            assert!(who != &eva || !text[0].contains(&secret), "Eva sees who got it in secret: {}", text[0]);
        }
    }

    // One that is thrown away.
    let gone = i.keep_draft(None, None, &raw("Pier 6.")).unwrap();
    i.drop_draft(&gone.draft).unwrap();
    assert!(i.drafts().unwrap().len() == had && i.drop_draft(&gone.draft) == Err(Fault::Unknown));
    assert_eq!(i.aliases().unwrap().iter().map(|a| (a.who.name.as_str(), a.who.email == me)).collect::<Vec<_>>(), [("Sam", true)]);
}

#[test]
fn a_draft_at_dovecot() {
    a_draft_goes_once("dovecot");
}

#[test]
fn a_draft_at_stalwart() {
    a_draft_goes_once("stalwart");
}
