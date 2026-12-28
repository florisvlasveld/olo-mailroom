//! Labels and folders themselves: made, called something else, and gone.

use mailroom_engine::{
    Fault, Role,
    labels::{self, No},
    model::Place,
    queue::Verb,
};

use super::{Desk, Only};

fn own(d: &Desk) -> Vec<String> {
    let mut all: Vec<String> = d.store.places().unwrap().all.into_iter().filter(|p| p.1.role == Role::Own).map(|p| p.1.name).collect();
    all.sort();
    all
}

/// The same at the provider, in its own words.
fn theirs(d: &Desk) -> Vec<String> {
    let mut all: Vec<String> = d.there(|b| b.places.iter().filter(|p| p.role == Role::Own).map(|p| p.name.clone()).collect());
    all.retain(|n| !n.starts_with("Mailroom/"));
    all.sort();
    all
}

fn place(d: &Desk, name: &str) -> (i64, Place) {
    d.store.places().unwrap().all.into_iter().find(|p| p.1.name == name).unwrap_or_else(|| panic!("no {name}"))
}

fn make(d: &Desk, name: &str) -> Result<Place, No> {
    labels::make(&d.store, &*d.api, name, d.seconds())
}

pub fn a_new_label(d: Desk) {
    let d = d.full();
    let before = own(&d).len();
    let p = make(&d, " Fair 2027 ").unwrap();
    assert_eq!((p.name.as_str(), p.role, own(&d).len()), ("Fair 2027", Role::Own, before + 1));
    // One in another, which is made too. It is found whatever its capitals.
    assert_eq!(make(&d, "Trips/Norway").unwrap().name, "Trips/Norway");
    assert_eq!(make(&d, "trips / Iceland").unwrap().name, "Trips/Iceland");
    let all = own(&d);
    assert!(["Fair 2027", "Trips", "Trips/Iceland", "Trips/Norway"].iter().all(|n| all.iter().any(|a| a == n)), "{all:?}");
    assert_eq!(all, theirs(&d));
    for (name, taken) in [("fair 2027", true), ("Trips", true), (" / ", false), ("", false)] {
        assert!(matches!((make(&d, name), taken), (Err(No::Taken), true) | (Err(No::Name), false)), "{name:?}");
    }
    // Mail goes there as to any other.
    let s = d.about("Cover, second round");
    d.act(&Verb::Label(place(&d, "Trips/Norway").0, true), s);
    d.round().unwrap();
    d.agree();
    assert!(d.store.entries(place(&d, "Trips/Norway").0).unwrap().iter().any(|e| e.thread == s.thread));
}

pub fn a_label_with_another_name(d: Desk) {
    let d = d.full();
    make(&d, "Trips/Norway/Boats").unwrap();
    make(&d, "Tripsy").unwrap();
    let (s, t) = (d.about("Cover, second round"), d.about("Plan the spring fair"));
    let step = d.act(&Verb::Label(place(&d, "Trips/Norway").0, true), s);
    d.round().unwrap();
    // This one waits here still, under the old name.
    let (boats, n) = (place(&d, "Trips/Norway/Boats").0, place(&d, "Trips/Norway").0);
    d.act(&Verb::Label(boats, true), t);
    let id = place(&d, "Trips").1.id;
    let (p, pairs) = labels::rename(&d.store, &*d.api, &id, " Travel ", d.seconds()).unwrap();
    assert_eq!(p.name, "Travel");
    assert!(pairs.is_empty() || pairs.len() == 3 && pairs.iter().any(|x| x.0 == id && x.1 == p.id), "{pairs:?}");
    // It is the same label here, and so are those in it.
    let places = d.store.places().unwrap();
    assert_eq!((places.get(n).unwrap().name.as_str(), places.get(boats).unwrap().name.as_str()), ("Travel/Norway", "Travel/Norway/Boats"));
    assert!(own(&d).iter().any(|a| a == "Tripsy") && !own(&d).iter().any(|a| a.starts_with("Trips/") || a == "Trips"));
    assert_eq!(own(&d), theirs(&d));
    d.round().unwrap();
    d.agree();
    assert!(d.store.entries(n).unwrap().iter().any(|e| e.thread == s.thread) && d.store.entries(boats).unwrap().iter().any(|e| e.thread == t.thread));
    // One further down keeps its place. A change of capitals is one too, and
    // the name of another isn't.
    let name = |id: &str, to: &str| labels::rename(&d.store, &*d.api, id, to, d.seconds());
    assert_eq!(name(&place(&d, "Travel/Norway").1.id, "NORWAY").unwrap().0.name, "Travel/NORWAY");
    assert!(matches!(name(&place(&d, "Travel").1.id, "tripsy"), Err(No::Taken)));
    assert!(matches!((name(&place(&d, "Travel").1.id, "a/b"), name(&place(&d, "Travel").1.id, "  ")), (Err(No::Name), Err(No::Name))));
    // Those with a task keep theirs.
    let inbox = d.store.places().unwrap().role(Role::Inbox).unwrap().1.id.clone();
    assert!(matches!(name(&inbox, "Post"), Err(No::Failed(_))));
    // What was done before it had its name can still be taken back.
    d.store.undo(&step, d.seconds()).unwrap();
    d.round().unwrap();
    d.agree();
    assert!(!d.store.entries(n).unwrap().iter().any(|e| e.thread == s.thread) && d.store.waiting().unwrap().refused.is_empty());
}

pub fn a_label_goes_and_its_mail_stays(d: Desk) {
    let d = d.full();
    make(&d, "Trips/Norway").unwrap();
    // (The first two have another label too, where a mail can have two.)
    let some = ["Cover, second round", "Plan the spring fair", "Ferry timetable"].map(|s| d.about(s));
    let n = place(&d, "Trips/Norway").0;
    d.act(&Verb::Move { to: n, from: None }, some[0]);
    let step = d.act(&Verb::Move { to: n, from: None }, some[2]);
    d.round().unwrap();
    // This one is put there just now.
    d.act(&Verb::Move { to: n, from: None }, some[1]);
    let (id, all) = (place(&d, "Trips/Norway").1.id, d.there(|b| b.messages.len()));
    let count = labels::alone_in(&d.store, &*d.api, &id, d.seconds()).unwrap();
    let archive = d.store.places().unwrap().role(Role::Archive).map(|p| p.0);
    let there = d.called("Trips/Norway");
    let alone = d.there(|b| b.messages.values().filter(|k| k.places.iter().all(|p| *p == there)).count());
    assert_eq!((count, count > 0), if archive.is_some() { (alone, true) } else { (0, false) });
    // Another has it in it.
    let above = place(&d, "Trips").1.id;
    assert!(matches!((labels::alone_in(&d.store, &*d.api, &above, d.seconds()), labels::delete(&d.store, &*d.api, &above, d.seconds())), (Err(No::Holds), Err(No::Holds))));
    labels::delete(&d.store, &*d.api, &id, d.seconds()).unwrap();
    assert!(!own(&d).iter().any(|a| a == "Trips/Norway") && own(&d) == theirs(&d));
    // Every mail is there still, and in the archive where there is one. It
    // is so here before anybody asked again.
    assert_eq!(d.there(|b| b.messages.len()), all);
    let in_all = |s: &mailroom_engine::queue::Shown| d.store.entries(mailroom_engine::store::ALL).unwrap().iter().any(|e| e.thread == s.thread);
    assert!(some.iter().all(in_all) && archive.is_none_or(|a| d.store.entries(a).unwrap().iter().any(|e| e.thread == some[2].thread)));
    d.round().unwrap();
    d.agree();
    // Nothing is in this one, and the inbox never goes.
    labels::delete(&d.store, &*d.api, &above, d.seconds()).unwrap();
    let inbox = d.store.places().unwrap().role(Role::Inbox).unwrap().1.id.clone();
    assert!(matches!(labels::delete(&d.store, &*d.api, &inbox, d.seconds()), Err(No::Failed(_))));
    assert_eq!((own(&d) == theirs(&d), d.there(|b| b.messages.len())), (true, all));
    // Taking back that it went there brings it where it came from.
    d.store.undo(&step, d.seconds()).unwrap();
    d.round().unwrap();
    d.agree();
    assert!(d.is_in(Role::Inbox, some[2]) && d.store.waiting().unwrap().refused.is_empty());
}

/// When it can't be done, all is as it was.
pub fn a_label_that_stays(d: Desk) {
    let d = d.full();
    let p = make(&d, "Norway").unwrap();
    let s = d.about("Cover, second round");
    d.act(&Verb::Move { to: place(&d, "Norway").0, from: None }, s);
    d.round().unwrap();
    let all = own(&d);
    let now = d.seconds();
    let ways: [&dyn Fn() -> Result<(), No>; 3] =
        [&|| make(&d, "Sweden").map(|_| ()), &|| labels::rename(&d.store, &*d.api, &p.id, "Sweden", now).map(|_| ()), &|| labels::delete(&d.store, &*d.api, &p.id, now)];
    // Mail that can't go anywhere else keeps the folder where it is.
    if d.store.places().unwrap().role(Role::Archive).is_some() {
        let refuses = Only { refuse: true, ..Only::new(&d) };
        assert!(matches!(labels::delete(&d.store, &refuses, &p.id, d.seconds()), Err(No::Failed(_))));
    }
    for way in ways {
        (d.fault)(Fault::Unreachable("no way there".into()));
        assert!(matches!(way(), Err(No::Failed(_))));
        // (A server can hang up twice.)
        assert!((0..3).any(|_| d.round().is_ok()));
    }
    assert_eq!((own(&d), theirs(&d)), (all.clone(), all));
    d.round().unwrap();
    d.agree();
}
