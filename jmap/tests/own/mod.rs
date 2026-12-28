//! What only mail with labels has that is always somewhere, for the stand-in
//! and for a real server.

use mailroom_engine::{
    Role,
    mail::{At, Body, Mail},
    queue::Verb,
    standin::Letter,
    store::Kept,
    sync,
};

use crate::scenes::{self, Desk};

pub const SAM: &str = "sam@harbour.example";

/// A mail that arrives now, in the inbox and nowhere else.
fn arrives(d: &Desk, subject: &str) {
    d.there(|b| {
        let inbox = b.places.iter().find(|p| p.role == Role::Inbox).unwrap().id.clone();
        b.deliver(&Letter::from("Pim", "pim@example.net").subject(subject).text("It is at mine.").at(d.seconds() * 1000 - 60_000).labels(&[&inbox, "UNREAD"]))
    });
}

/// The names of the labels that a mail has at the server.
pub fn places(d: &Desk, about: &str) -> Vec<String> {
    d.there(|b| mailroom_jmap::standin::places(b, about))
}

/// A mail that has no other label is in the archive once it is done, and out
/// of it when it is in the inbox again.
pub fn done_goes_to_the_archive(d: Desk) {
    let d = d.full();
    arrives(&d, "The ladder");
    d.round().unwrap();
    let s = d.about("The ladder");
    d.act(&Verb::Done, s);
    // (Here at once, and there after the next round.)
    assert!(d.is_in(Role::Archive, s) && !d.is_in(Role::Inbox, s));
    d.round().unwrap();
    d.agree();
    assert_eq!(places(&d, "The ladder"), ["Archive"]);
    for (verb, now) in [(Verb::ToInbox, "Inbox"), (Verb::Done, "Archive"), (Verb::Aside, "Mailroom/Set Aside"), (Verb::Done, "Archive"), (Verb::Snooze, "Mailroom/Snoozed"), (Verb::Back, "Inbox")] {
        d.act(&verb, s);
        d.round().unwrap();
        d.agree();
        assert_eq!(places(&d, "The ladder"), [now], "{verb:?}");
    }
}

/// One with a label of its own stays there, and isn't in the archive too.
pub fn a_mail_with_two_labels(d: Desk) {
    let d = d.full();
    let s = d.about("Invoice 2026-114");
    assert_eq!(places(&d, "Invoice 2026-114"), ["Inbox", "Invoices"]);
    let fair = d.store.places().unwrap().named("Trade fair")[0];
    d.act(&Verb::Label(fair, true), s);
    d.act(&Verb::Done, s);
    d.round().unwrap();
    d.agree();
    assert_eq!(places(&d, "Invoice 2026-114"), ["Invoices", "Trade fair"]);
    // The last label goes, and it isn't lost.
    let invoices = d.store.places().unwrap().named("Invoices")[0];
    d.act(&Verb::Label(fair, false), s);
    d.act(&Verb::Label(invoices, false), s);
    d.round().unwrap();
    d.agree();
    assert_eq!(places(&d, "Invoice 2026-114"), ["Archive"]);
    d.act(&Verb::Move { to: fair, from: None }, s);
    d.round().unwrap();
    d.agree();
    assert_eq!(places(&d, "Invoice 2026-114"), ["Trade fair"]);
}

/// In Trash a mail has no other label, and all are back when that is taken
/// back.
pub fn to_trash_and_back(d: Desk) {
    let d = d.full();
    let s = d.about("Invoice 2026-114");
    for (verb, now) in [(Verb::Trash, Role::Trash), (Verb::Spam, Role::Spam)] {
        let done = d.act(&verb, s);
        d.round().unwrap();
        d.agree();
        assert_eq!(places(&d, "Invoice 2026-114").len(), 1, "{verb:?}");
        assert!(d.is_in(now, s));
        d.store.undo(&done, d.seconds()).unwrap();
        d.round().unwrap();
        d.agree();
        assert_eq!(places(&d, "Invoice 2026-114"), ["Inbox", "Invoices"], "{verb:?}");
    }
}

/// A large file stays there until somebody opens it, and only then it comes.
pub fn a_large_file_stays_there(d: Desk) {
    let d = d.full();
    let l = d.store.conversation(d.about("Cover, second round").thread).unwrap().pop().unwrap();
    assert_eq!(l.kept, Kept::Slim);
    let (raw, slim) = d.store.raw(l.n).unwrap().unwrap();
    let m = Mail::read(&raw, slim);
    assert!(raw.len() < 100_000 && matches!(&m.body, Body::Html(h) if h.contains("the new title")));
    assert_eq!((m.pictures.len(), m.files.len(), m.files[0].name.as_str(), m.files[0].size), (2, 2, "Cover A.pdf", 2_201_000));
    let At::Away(part) = &m.files[0].at else { panic!("{:?}", m.files[0]) };
    let bytes = sync::file(&d.store, &*d.api, &l.id, part).unwrap();
    assert!(bytes.len() == 2_201_000 && bytes.starts_with(b"%PDF"));
    // The second time it is here.
    (d.fault)(mailroom_engine::Fault::Unreachable("nobody asks".into()));
    sync::file(&d.store, &*d.api, &l.id, part).unwrap();
}

/// A label with others above it: each is made that isn't there.
pub fn a_label_below_another(d: Desk) {
    d.round().unwrap();
    let p = d.api.make_place("Boats/Wood/Small").unwrap();
    let q = d.api.make_place("Boats/Steel").unwrap();
    assert_eq!((p.name.as_str(), q.name.as_str(), p.role), ("Boats/Wood/Small", "Boats/Steel", Role::Own));
    assert!(d.api.make_place("Boats/Steel").is_err());
    let all: Vec<String> = d.api.places().unwrap().into_iter().map(|p| p.name).filter(|n| n.starts_with("Boats")).collect();
    assert_eq!(all, ["Boats", "Boats/Steel", "Boats/Wood", "Boats/Wood/Small"]);
}

/// A search finds the same here and there.
pub fn a_search_finds_the_same_here_and_there(d: Desk, exact: bool) {
    let d = d.full();
    let year = d.now.year();
    let days = [format!("in:sent after:{}/12/01 ", year - 1), format!("after:{year}/1/12 before:{year}/1/13 ")];
    let mut all = vec![
        "from:mona has:attachment ",
        "\"darker blue\" ",
        "to:mona@harbour.example ",
        "cc:eva ",
        "subject:cover -subject:spring ",
        "{cover folder} from:me ",
        "invoice OR boats ",
        "label:Clients/Ferry is:unread ",
        "in:drafts ",
        "in:trash ",
        "in:anywhere chosen ",
        "chosen ",
        "is:starred ",
        "filename:pdf from:hanna ",
        "filename:pdf OR from:karim ",
        "-filename:pdf from:hanna ",
        "larger:1M ",
        "older_than:2y ",
        "from:nobody ",
    ];
    all.extend(days.iter().map(String::as_str));
    scenes::search::the_same_here_and_there(&d, &all, exact);
}
