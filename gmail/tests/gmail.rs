//! The scenes with the stand-in Gmail, and what only Gmail has.

#[path = "../../mailroom-engine/tests/scenes/mod.rs"]
mod scenes;

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use mailroom_engine::{
    Address, Fault, Own, Provider as _, Role, Store, clean,
    fill,
    filter::{Filter, When},
    labels,
    mail::{At, Body, Leave, Mail},
    model::flag,
    own::Settings,
    post::{self, Draft},
    provider::Mark,
    queue::Verb,
    search::Query,
    store::Kept,
    sync::{self, Failure, Why},
};
use mailroom_gmail::{
    Api, Gmail, Mode, Pace, Token,
    outside::Outside,
    standin::{self, Standin},
};
use scenes::Desk;

/// A pace that no test has to wait for.
fn quick() -> Pace {
    Pace::new(60_000_000, Duration::from_secs(60))
}

fn api(server: &Arc<Standin>, address: &str, mode: Mode, pace: Pace) -> Gmail {
    Gmail::new(client(server, address, mode, pace))
}

fn client(server: &Arc<Standin>, address: &str, mode: Mode, pace: Pace) -> Api {
    let (s, a) = (server.clone(), address.to_owned());
    let last = std::sync::Mutex::new(None::<String>);
    let tokens = move |fresh: bool| {
        let mut last = last.lock().unwrap();
        if fresh || last.is_none() {
            *last = Some(s.token(&a));
        }
        Ok(Token::new(last.as_ref().unwrap()))
    };
    Api::at(&server.url(), address, Box::new(tokens), Box::new(move || mode.clone()), pace)
}

fn with(server: Arc<Standin>, address: &str, mode: Mode) -> Desk {
    let folder = tempfile::Builder::new().prefix("mailroom-").tempdir_in("/var/tmp").unwrap();
    let (s, f, l, c) = (server.clone(), server.clone(), server.clone(), server.clone());
    Desk {
        store: Store::open(&folder.path().join("copy"), address).unwrap(),
        api: Box::new(api(&server, address, mode, quick())),
        world: Box::new(move |g| s.world(|w| g(w))),
        fault: Box::new(move |g| {
            f.fault(match g {
                Fault::Unreachable(_) => standin::Fault::Drop,
                Fault::Server(n) => standin::Fault::Status(n, String::new()),
                Fault::Wait(_) => standin::Fault::Status(403, "rateLimitExceeded".into()),
                other => panic!("no way to make {other:?}"),
            })
        }),
        lost: Box::new(move |w| l.once(if w == "keep" { "/upload/" } else { "drafts/send" }, standin::Fault::Lost)),
        cut: Box::new(move || c.once("drafts/send", standin::Fault::Drop)),
        names: Box::new(scenes::numbers),
        now: scenes::now(),
        folder: folder.path().to_owned(),
        keep: vec![Box::new(folder), Box::new(server)],
    }
}

fn server() -> Arc<Standin> {
    // (Every test has the same clock. It is set before any of them asks.)
    static CLOCK: std::sync::Once = std::sync::Once::new();
    CLOCK.call_once(|| mailroom_engine::clock::set(&scenes::now()));
    let s = Arc::new(Standin::start("ordinary"));
    s.limit(60_000_000, Duration::from_secs(60));
    s
}

fn desk(address: &str) -> Desk {
    with(server(), address, Mode::Everything)
}

scenes!(desk);

/// The words of Gmail's search find the same in the copy as they do there.
#[test]
fn a_search_finds_the_same_here_and_there() {
    let d = desk("sam@harbour.example").full();
    let all = [
        "cover ",
        "from:mona cover ",
        "from:mona has:attachment ",
        "\"darker blue\" ",
        "to:mona@harbour.example ",
        "cc:eva ",
        "subject:cover -subject:spring ",
        "{cover folder} from:me ",
        "invoice OR boats ",
        "label:clients-museum ",
        "label:Clients/Ferry is:unread ",
        "in:sent after:2026/12/01 ",
        "in:drafts ",
        "in:trash ",
        "in:anywhere chosen ",
        "chosen ",
        "is:starred ",
        "filename:pdf from:hanna ",
        "larger:1M ",
        "older_than:2y ",
        "category:updates is:unread ",
        "after:2027/1/12 before:2027/1/13 ",
        "from:nobody ",
    ];
    scenes::search::the_same_here_and_there(&d, &all, true);
    // What only Gmail knows is said to be so.
    assert_eq!(Query::read("has:nouserlabels cover ", &d.now).there(), ["has:nouserlabels"]);
}

#[test]
fn a_search_reaches_behind_the_copy() {
    scenes::search::a_search_reaches_behind_the_copy(desk("sam@harbour.example"));
}

/// What is here isn't asked for again, and a page with nothing else on it
/// isn't the end.
#[test]
fn a_search_goes_on_to_what_is_not_here() {
    let s = server();
    let d = with(s.clone(), "sam@harbour.example", Mode::ReadOnly);
    d.round().unwrap();
    assert!(d.fill(&Settings::default(), 2000));
    let q = Query::read("from:joost ", &d.now);
    let (here, older) = sync::search_here(&d.store, &q).unwrap();
    // (More than a page at Gmail, and nothing from before.)
    assert!(here.len() > 8 && older.is_empty(), "{here:?} {older:?}");
    let before = s.asked().len();
    assert_eq!(sync::search_beyond(&d.store, &*d.api, &q, None).unwrap(), (Vec::new(), None));
    let asked = s.asked().split_off(before);
    assert!(asked.len() > 1 && asked.iter().all(|a| a.path.contains("/threads?")), "{:?}", asked.iter().map(|a| &a.path).collect::<Vec<_>>());
    let q = Query::read("cover ", &d.now);
    let (found, _) = sync::search_beyond(&d.store, &*d.api, &q, None).unwrap();
    let year = d.store.complete_since().unwrap().unwrap();
    assert!(found.len() >= 4, "{found:?}");
    for t in found {
        assert!(d.store.conversation(t).unwrap().iter().all(|l| l.at / 1000 < year));
    }
}

/// An answer that never came: the change is sent again, and does no harm.
#[test]
fn a_lost_answer() {
    let s = server();
    let d = with(s.clone(), "sam@harbour.example", Mode::Everything).full();
    let c = d.about("Cover, second round");
    d.act(&Verb::Done, c);
    for f in [standin::Fault::Lost, standin::Fault::Cut] {
        s.once("batchModify", f);
        let e = d.round();
        assert!(matches!(e, Err(Failure::There(Fault::Unreachable(_)))), "{e:?}");
    }
    d.round().unwrap();
    assert_eq!(d.store.waiting().unwrap().changes, 0);
    assert!(!d.is_in(Role::Inbox, c));
    d.agree();
}

#[test]
fn a_large_file_stays_there() {
    let s = server();
    let d = with(s.clone(), "sam@harbour.example", Mode::Everything).full();
    let c = d.about("Cover, second round");
    let l = d.store.conversation(c.thread).unwrap().pop().unwrap();
    assert_eq!(l.kept, Kept::Slim);
    let (raw, slim) = d.store.raw(l.n).unwrap().unwrap();
    let m = Mail::read(&raw, slim);
    assert!(raw.len() < 100_000 && matches!(&m.body, Body::Html(h) if h.contains("the new title")));
    // Its small pictures came along, its large files are named.
    assert_eq!((m.pictures.len(), m.files.len(), m.files[0].name.as_str(), m.files[0].size), (2, 2, "Cover A.pdf", 2_201_000));
    let At::Away(part) = &m.files[0].at else { panic!("{:?}", m.files[0]) };
    let bytes = sync::file(&d.store, &*d.api, &l.id, part).unwrap();
    assert!(bytes.len() == 2_201_000 && bytes.starts_with(b"%PDF"));
    // The second time it is here.
    s.forget_asked();
    sync::file(&d.store, &*d.api, &l.id, part).unwrap();
    assert!(s.asked().is_empty());
    assert!(!d.store.conversation(d.about("Invoice 2026-101").thread).unwrap().iter().any(|l| l.kept == Kept::Slim));
}

/// Nothing is written there with the setting that turns changes off, and
/// what waits is told.
#[test]
fn reading_only() {
    let s = server();
    let d = with(s.clone(), "sam@harbour.example", Mode::ReadOnly).full();
    d.act(&Verb::Done, d.about("Invoice 2026-114"));
    let r = d.round().unwrap();
    assert_eq!((r.sent, r.refused, d.store.waiting().unwrap().refused.len()), (0, 1, 1));
    assert!(d.api.make_place("New").is_err());
    assert!(s.asked().iter().all(|a| a.method == "GET"));
}

/// A build for a first try touches mail with its one label, and no other.
#[test]
fn one_label_only() {
    let s = server();
    let d = with(s.clone(), "sam@harbour.example", Mode::Only("Label_4".into())).full();
    d.act(&Verb::Star(true), d.about("Invoice 2026-114"));
    d.act(&Verb::Star(true), d.about("Cover, second round"));
    let r = d.round().unwrap();
    assert_eq!((r.sent, r.refused), (1, 1));
    s.world(|w| {
        let b = &w.boxes["sam@harbour.example"];
        assert!(b.messages[&b.about("Invoice 2026-114").unwrap()].starred && !b.messages[&b.about("Cover, second round").unwrap()].starred);
    });
}

/// A build for a first try of what comes back later: of mail with its one
/// label, and only that.
#[test]
fn only_what_comes_back() {
    let s = server();
    let d = with(s.clone(), "sam@harbour.example", Mode::Later("Label_4".into())).full();
    let (ours, other) = ("Invoice 2026-114", "Cover, second round");
    let there = |about: &str| {
        s.world(|w| {
            let b = &w.boxes["sam@harbour.example"];
            let m = &b.messages[&b.about(about).unwrap()];
            let named = |id: &String| b.places.iter().find(|p| p.id == *id).unwrap().name.clone();
            (m.places.iter().map(named).filter(|n| n == "INBOX" || n.starts_with("Mailroom/")).collect::<Vec<_>>(), m.starred)
        })
    };
    for (verb, sent, refused, now) in [
        (Verb::Snooze, 1, 1, &["Mailroom/Snoozed"][..]),
        (Verb::Back, 1, 0, &["INBOX"]),
        (Verb::Aside, 1, 1, &["Mailroom/Set Aside"]),
        // (This would take mail out of the bin too, so it is refused.)
        (Verb::ToInbox, 0, 1, &["Mailroom/Set Aside"]),
        (Verb::Snooze, 1, 1, &["Mailroom/Snoozed"]),
        (Verb::Back, 1, 0, &["INBOX"]),
        (Verb::Star(true), 0, 2, &["INBOX"]),
        (Verb::Mute(true), 0, 2, &["INBOX"]),
        (Verb::Trash, 0, 2, &["INBOX"]),
        (Verb::Done, 1, 1, &[]),
    ] {
        d.act(&verb, d.about(ours));
        if refused > 0 {
            d.act(&verb, d.about(other));
        }
        let r = d.round().unwrap();
        assert_eq!((r.sent, r.refused, there(ours)), (sent, refused, (now.iter().map(|s| (*s).to_owned()).collect(), false)), "{verb:?}");
        assert_eq!(there(other), (vec!["INBOX".to_owned()], false), "{verb:?}");
        d.store.waiting().unwrap().refused.iter().for_each(|r| d.store.discard(r.n).unwrap());
    }
}

/// Every request has its token in the one place it belongs, a token that
/// ended is replaced once, and an account whose sign-in is gone says so.
#[test]
fn signing() {
    let s = server();
    let d = with(s.clone(), "sam@harbour.example", Mode::Everything);
    d.round().unwrap();
    s.end_tokens();
    d.round().unwrap();
    assert!(s.asked().iter().all(|a| a.clean || a.account.is_empty()) && s.asked().iter().filter(|a| a.account.is_empty()).count() == 1);
    for (reason, status, why) in [("authError", 401, Why::SignIn), ("SERVICE_DISABLED", 403, Why::Off), ("ACCESS_TOKEN_SCOPE_INSUFFICIENT", 403, Why::NotAllowed)] {
        s.always("sam@harbour.example", "", standin::Fault::Status(status, reason.into()));
        assert!(d.round().is_err());
        assert_eq!(d.store.state().unwrap().why, why);
        s.clear_faults();
    }
}

/// A program that can't reach the keyring says so to whoever asked, and
/// writes nothing of it where the others look: not that the account has to
/// sign in, no later moment for a mail that waits, and not that it is
/// fetching.
#[test]
fn without_a_keyring_the_others_go_on() {
    for fault in [Fault::NoKeyring, Fault::Locked] {
        let s = server();
        let d = with(s.clone(), "sam@harbour.example", Mode::Everything);
        let (f, none) = (fault.clone(), Failure::There(fault));
        let bare = Gmail::new(Api::at(&s.url(), "sam@harbour.example", Box::new(move |_| Err(f.clone())), Box::new(|| Mode::Everything), quick()));
        d.round().unwrap();
        // (The IDs are here, and the mail itself is next.)
        let all = Settings { months: 0, ..Settings::default() };
        while d.store.progress().unwrap().coming == 0 {
            assert!(!d.fill(&all, 1));
        }
        _ = std::fs::remove_file(d.folder.join("copy/filling"));
        assert_eq!(fill::step(&d.store, &bare, &all, &d.now), Err(none.clone()));
        assert!(!d.folder.join("copy/filling").exists());
        assert!(d.fill(&all, 2000));

        let own = Own::open(&d.folder.join("own")).unwrap();
        let letter = Draft { from: Address::new("", &d.store.me), to: vec![Address::new("", "mona@harbour.example")], subject: "Oars".into(), ..Draft::default() };
        let n = own.new_draft(&d.store.key, &letter, d.seconds()).unwrap();
        assert!(own.post_draft(n, d.seconds(), false, &letter.everyone()).unwrap());
        d.act(&Verb::Star(true), d.about("cover"));
        let said = || (d.store.state().unwrap(), d.store.waiting().unwrap().changes, format!("{:?}", own.draft(n).unwrap()));
        let was = said();
        assert_eq!((was.0.why, was.1), (Why::Fine, 1));
        assert_eq!(sync::round(&d.store, &bare, d.seconds() + 5, true, &|| false), Err(none.clone()));
        assert_eq!(post::round(&own, &d.store, &bare, d.seconds() + 5, true, &|| false).err(), Some(none));
        assert_eq!(said(), was);

        // Who has the keyring does all of it, at once.
        d.round().unwrap();
        post::round(&own, &d.store, &*d.api, d.seconds() + 5, false, &|| false).unwrap();
        assert_eq!((d.store.waiting().unwrap().changes, d.there(|b| b.sent.len())), (0, 1));
    }
}

/// Filters are read with Olo's sign-in, and changed with one of their own.
#[test]
fn filters() {
    let (s, sam) = (server(), "sam@harbour.example");
    let plain = api(&s, sam, Mode::Everything, quick());
    let block = Filter::block("news@shop.example", "TRASH");
    assert_eq!((plain.filters(), plain.make_filter(&block)), (Ok(Vec::new()), Err(Fault::NotAllowed)));
    let of = |mode: Mode| {
        let t = s.clone();
        Gmail::new(client(&s, sam, mode, quick()).with_filters(Box::new(move |_| Ok(Token::new(&t.filter_token(sam))))))
    };
    let g = of(Mode::Everything);
    g.make_filter(&block).unwrap();
    assert!(matches!(g.make_filter(&block), Err(Fault::Refused(400, _))));
    let all = Filter {
        when: When {
            from: "mona".into(),
            to: "sam".into(),
            subject: "a \"cover\"".into(),
            has: "museum OR fair".into(),
            hasnt: "lunch".into(),
            file: true,
            size: Some((false, 5 << 20)),
            no_chats: true,
        },
        does: Mark { add: vec!["Label_1".into()], remove: vec!["INBOX".into(), "SPAM".into()], unread: Some(false), starred: Some(true) },
        ..Filter::default()
    };
    g.make_filter(&all).unwrap();
    let there = plain.filters().unwrap();
    assert!(there.len() == 2 && there[0].blocks("news@shop.example", "TRASH") && there[1].is_like(&all), "{there:?}");
    // What comes in is thrown away there, and nothing else is.
    for (from, subject) in [("news@shop.example", "Sale"), ("eva@example.com", "Lunch")] {
        s.tell(&serde_json::json!({ "deliver": { "account": sam, "from": from, "name": "", "subject": subject, "text": "Hi" } }));
    }
    let places = |subject: &str| s.tell(&serde_json::json!({ "message": { "account": sam, "about": subject } }))["places"].to_string();
    assert_eq!((places("Sale"), places("Lunch")), ("[\"TRASH\"]".to_owned(), "[\"INBOX\"]".to_owned()));
    // No copies to anyone, and nothing at all while changes are off.
    assert!(matches!(g.make_filter(&Filter { forward: "eva@example.com".into(), ..block.clone() }), Err(Fault::Guarded(_))));
    let off = of(Mode::ReadOnly);
    assert!(matches!((off.make_filter(&block), off.drop_filter(&there[0].id)), (Err(Fault::Guarded(_)), Err(Fault::Guarded(_)))));
    g.drop_filter(&there[0].id).unwrap();
    g.drop_filter(&there[0].id).unwrap();
    assert_eq!(plain.filters().unwrap().len(), 1);
    assert!(s.asked().iter().all(|a| a.clean));
}

/// Each label has its whole name there. When the connection goes halfway, the
/// one that has the others in it still has its old name, and the same once more
/// does the rest.
#[test]
fn a_name_that_stops_halfway() {
    let s = server();
    let d = with(s.clone(), "sam@harbour.example", Mode::Everything).full();
    let now = d.seconds();
    for n in ["Trips/Norway", "Trips/Sweden"] {
        labels::make(&d.store, &*d.api, n, now).unwrap();
    }
    let trips = d.called("Trips");
    let here = || {
        let mut all: Vec<String> = d.store.places().unwrap().all.into_iter().map(|p| p.1.name).filter(|n| n.starts_with("Trip") || n.starts_with("Trav")).collect();
        all.sort();
        all
    };
    s.once(&format!("labels/{trips}"), standin::Fault::Drop);
    assert!(labels::rename(&d.store, &*d.api, &trips, "Travel", now).is_err());
    assert_eq!(here(), ["Travel/Norway", "Travel/Sweden", "Trips"]);
    labels::rename(&d.store, &*d.api, &trips, "Travel", now).unwrap();
    assert_eq!(here(), ["Travel", "Travel/Norway", "Travel/Sweden"]);
    d.round().unwrap();
    d.agree();
}

/// The filling keeps to its share, so Google never has to refuse, and what
/// the person does goes at once.
#[test]
fn the_pace_of_the_filling() {
    let s = server();
    let minute = Duration::from_millis(120);
    s.limit(6000, minute);
    let d = with(s.clone(), "sam@harbour.example", Mode::Everything);
    let d = Desk { api: Box::new(api(&s, "sam@harbour.example", Mode::Everything, Pace::new(6000, minute))), ..d };
    d.round().unwrap();
    assert!(d.fill(&Settings { months: 0, ..Settings::default() }, 5000));
    d.agree();
    let units: u32 = s.asked().iter().map(|a| a.units).sum();
    assert!(units > 6000, "{units}");
}

/// Pictures come from the stand-in, and only when someone asks.
#[test]
fn pictures_only_when_asked() {
    let s = server();
    let d = with(s.clone(), "sam@harbour.example", Mode::Everything).full();
    let l = d.store.conversation(d.about("The return of the risograph").thread).unwrap();
    let (raw, slim) = d.store.raw(l[0].n).unwrap().unwrap();
    let Body::Html(h) = Mail::read(&raw, slim).body else { panic!() };
    let c = clean::html(&h, false);
    assert_eq!((c.remote, c.trackers, c.designed), (4, 1, true));
    assert!(s.pictures().is_empty());
    let p = Outside::new(Some(s.url()));
    let (kind, bytes) = p.picture("https://pictures.paperink.example/sheets.svg").unwrap();
    assert!(kind == "image/svg+xml" && bytes.starts_with(b"<svg"));
    assert_eq!(p.picture("https://pictures.paperink.example/nothing.png"), None);
    assert_eq!(s.pictures().len(), 2);
    assert!(l[0].is(flag::LIST));
}

/// A list is left with the one question it offers, and only by its own
/// address.
#[test]
fn a_list_is_left() {
    let s = server();
    let d = with(s.clone(), "sam@harbour.example", Mode::Everything).full();
    let l = d.store.conversation(d.about("The return of the risograph").thread).unwrap();
    let (raw, slim) = d.store.raw(l[0].n).unwrap().unwrap();
    let Some(Leave::Once(address)) = Mail::read(&raw, slim).leave else { panic!() };
    let p = Outside::new(Some(s.url()));
    assert!(p.leave(&address));
    assert_eq!(s.left(), [(address.clone(), "List-Unsubscribe=One-Click".to_owned())]);
    assert!(!p.leave("https://broken.example/leave") && !p.leave("http://lists.example/leave"));
    assert_eq!(s.left().len(), 2);
}

/// The whole way, with a sign-in as Olo keeps it.
#[test]
fn a_sign_in_of_olos() {
    let folder = tempfile::tempdir_in("/var/tmp").unwrap();
    let s = server();
    let set = s.sign_in(folder.path()).unwrap();
    let names: Vec<&str> = set.iter().map(|s| s.0).collect();
    assert_eq!(names, ["OLO_GOOGLE_API", "OLO_GOOGLE_ACCOUNTS", "OLO_GOOGLE_SECRETS"]);
    let list = std::fs::read_to_string(Path::new(&set[1].1)).unwrap();
    assert!(list.contains("https://mail.google.com/") && !list.contains("refresh"));
}

/// How fast a very full account is, with all of it here whole. Run by hand:
/// `cargo test -p mailroom-gmail -- --ignored --nocapture full`
/// `MAILROOM_FULL` is how many conversations, and `MAILROOM_FULL_IN` a folder
/// that keeps the copy, to open Mailroom with.
#[test]
#[ignore = "takes minutes, and measures"]
fn a_very_full_account() {
    mailroom_engine::clock::set(&scenes::now());
    let n: usize = std::env::var("MAILROOM_FULL").ok().and_then(|n| n.parse().ok()).unwrap_or(20_000);
    let s = Arc::new(Standin::start(&format!("full:{n}")));
    s.limit(u32::MAX, Duration::from_secs(60));
    let mut d = with(s.clone(), "full@harbour.example", Mode::Everything);
    if let Some(kept) = std::env::var_os("MAILROOM_FULL_IN") {
        d.store = Store::open(&mailroom_engine::account::folder(Path::new(&kept), "full@harbour.example"), "full@harbour.example").unwrap();
    }
    let t = Instant::now();
    d.round().unwrap();
    assert!(d.fill(&Settings { months: 0, ..Settings::default() }, usize::MAX));
    let p = d.store.progress().unwrap();
    println!("filled {} of {} messages in {:?}, {} units", p.here, n + n / 2, t.elapsed(), s.asked().iter().map(|a| u64::from(a.units)).sum::<u64>());
    let size = std::fs::metadata(d.store.folder.join("copy.db")).unwrap().len();
    println!("the copy is {} MB, {} bytes a message", size >> 20, size as i64 / p.here.max(1));
    let time = |what: &str, f: &mut dyn FnMut() -> usize| {
        let t = Instant::now();
        let n = f();
        println!("{what}: {n} in {:?}", t.elapsed());
    };
    let inbox = d.place(Role::Inbox);
    time("the inbox", &mut || d.store.entries(inbox).unwrap().len());
    time("all mail", &mut || d.store.entries(mailroom_engine::store::ALL).unwrap().len());
    let some: Vec<i64> = d.store.entries(inbox).unwrap().iter().take(40).map(|e| e.thread).collect();
    time("40 rows", &mut || d.store.rows(inbox, &some).unwrap().len());
    time("counts", &mut || d.store.counts().unwrap().len());
    time("search, a rare word", &mut || d.store.find(&Query::read("17001 ", &d.now), 200).unwrap().len());
    time("search, the first letters", &mut || d.store.find(&Query::read("pa", &d.now), 200).unwrap().len());
    time("search, unread from someone", &mut || d.store.find(&Query::read("from:harbour is:unread ", &d.now), 200).unwrap().len());
    time("search, nothing", &mut || d.store.find(&Query::read("zeppelin harbour ", &d.now), 200).unwrap().len());
    time("search, a common word and a rare one", &mut || d.store.find(&Query::read("harbour 17001 ", &d.now), 200).unwrap().len());
    time("search, the first letters after a rare word", &mut || d.store.find(&Query::read("17001 pa", &d.now), 200).unwrap().len());
    time("search, common words that are old", &mut || d.store.find(&Query::read("harbour older_than:1y ", &d.now), 200).unwrap().len());
    time("search, a common word", &mut || d.store.find(&Query::read("harbour paper ", &d.now), 200).unwrap().len());
    let first = d.store.rows(inbox, &some[..1]).unwrap()[0].shown;
    time("done", &mut || d.act(&Verb::Done, first).changes.len());
    time("a round", &mut || d.round().unwrap().sent);
}
