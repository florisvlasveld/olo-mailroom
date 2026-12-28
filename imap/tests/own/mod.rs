//! What only mail in folders has, for the stand-in and for real servers.

use mailroom_engine::{
    Own, Role, later,
    mail::{At, Body, Mail},
    own::{Time, Wait},
    queue::{Shown, Verb},
    standin::Letter,
    store::Kept,
    sync,
};

use crate::scenes::{self, Desk};

pub const SAM: &str = "sam@harbour.example";

/// What this server calls the folder with this role.
pub fn folder(d: &Desk, r: Role) -> String {
    d.there(|b| b.places.iter().find(|p| p.role == r).unwrap().id.clone())
}

/// In which folders a mail is.
pub fn places(d: &Desk, about: &str) -> Vec<String> {
    d.there(|b| b.messages[&b.about(about).unwrap()].places.iter().cloned().collect())
}

/// A search finds the same here and there. (A server looks for letters, the
/// copy for the beginnings of words: these are words where that is the same.)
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
        "larger:1M ",
        "older_than:2y ",
        "from:nobody ",
    ];
    all.extend(days.iter().map(String::as_str));
    scenes::search::the_same_here_and_there(&d, &all, exact);
}

/// A mail to oneself is in the inbox and in Sent at once. Done takes it from
/// the inbox, and the one in Sent stays. In Trash there is all of it.
pub fn in_two_places(d: Desk) {
    let d = d.full();
    let (sent, trash) = (folder(&d, Role::Sent), folder(&d, Role::Trash));
    d.there(|b| {
        let l = Letter::from("Sam", SAM).subject("A note to myself").text("Milk.").at(d.seconds() * 1000 - 60_000).labels(&["INBOX", &sent, "UNREAD"]);
        b.deliver(&l);
    });
    d.round().unwrap();
    d.agree();
    let s = d.about("A note to myself");
    assert!(d.is_in(Role::Inbox, s) && d.is_in(Role::Sent, s));
    d.act(&Verb::Read(true), s);
    d.act(&Verb::Done, s);
    d.round().unwrap();
    d.agree();
    let now = places(&d, "A note to myself");
    assert!(!now.contains(&"INBOX".to_owned()) && now.contains(&sent), "{now:?}");
    d.act(&Verb::Trash, s);
    d.round().unwrap();
    d.agree();
    assert_eq!(places(&d, "A note to myself"), [trash]);
    // (There it can be twice: a folder holds what was put into it.)
}

/// A large file stays there until somebody opens it, and only then it comes.
pub fn a_large_file_stays_there(d: Desk) {
    let d = d.full();
    let l = d.store.conversation(d.about("Cover, second round").thread).unwrap().pop().unwrap();
    assert_eq!(l.kept, Kept::Slim);
    let (raw, slim) = d.store.raw(l.n).unwrap().unwrap();
    let m = Mail::read(&raw, slim);
    assert!(raw.len() < 100_000 && matches!(&m.body, Body::Html(h) if h.contains("the new title")));
    assert_eq!((m.pictures.len(), m.files.len(), m.files[0].name.as_str()), (2, 2, "Cover A.pdf"));
    // (A server says how long the file is as it is written in the mail: that
    // is two bytes unclear.)
    assert!(m.files[0].size.abs_diff(2_201_000) < 3, "{}", m.files[0].size);
    let At::Away(part) = &m.files[0].at else { panic!("{:?}", m.files[0]) };
    let bytes = sync::file(&d.store, &*d.api, &l.id, part).unwrap();
    assert!(bytes.len() == 2_201_000 && bytes.starts_with(b"%PDF"));
    // The second time it is here.
    (d.fault)(mailroom_engine::Fault::Unreachable("nobody asks".into()));
    sync::file(&d.store, &*d.api, &l.id, part).unwrap();
    assert!(!d.store.conversation(d.about("Invoice 2026-101").thread).unwrap().iter().any(|l| l.kept == Kept::Slim));
}

/// An answer shows that two conversations
/// are one. What the person decided about them goes along.
pub fn two_conversations_are_one(d: Desk) {
    let d = d.full();
    let archive = folder(&d, Role::Archive);
    let own = Own::open(&d.folder.join("own.db")).unwrap();
    let at = d.seconds() * 1000;
    let send = |subject: &str, headers: &[(&str, &str)], minutes: i64| {
        d.there(|b| {
            let mut l = Letter::from("Hanna", "hanna@boats.example").subject(subject).text("Yes.").at(at - minutes * 60_000).labels(&[&archive]);
            for (k, v) in headers {
                l = l.header(k, v);
            }
            b.deliver(&l)
        })
    };
    let id = |n: u64| format!("<{}@first.example>", mailroom_engine::standin::hex(n));
    let one = send("The mooring", &[], 60);
    let two = send("Another mooring", &[], 50);
    d.round().unwrap();
    let (a, b) = (d.about("The mooring"), d.about("Another mooring"));
    assert_ne!(a.thread, b.thread);
    // Both are waited for, and both come first.
    let name = |s: Shown| d.store.thread_id(s.thread).unwrap().unwrap();
    for (s, days) in [(a, 3), (b, 5)] {
        own.set_time(&Time { account: d.store.key.clone(), thread: name(s), wait: Wait::Answer, at: d.seconds() + days * 86400, days, message: "none".into(), back: false }).unwrap();
        own.set_priority(&d.store, &name(s), true).unwrap();
    }
    send("The two moorings", &[("References", &format!("{} {}", id(one), id(two))), ("In-Reply-To", &id(two))], 40);
    d.round().unwrap();
    d.agree();
    let now = d.about("The two moorings");
    assert_eq!(d.store.conversation(now.thread).unwrap().len(), 3);
    later::round(&own, &d.store, d.seconds()).unwrap();
    let times: Vec<(String, i64)> = own.times(&d.store.key).unwrap().into_iter().map(|t| (t.thread, t.days)).collect();
    assert_eq!(times.len(), 1, "{times:?}");
    assert_eq!(times[0].0, name(now));
    assert_eq!(own.choices().unwrap().threads.into_iter().map(|t| t.0.1).collect::<Vec<_>>(), [name(now)]);
}
