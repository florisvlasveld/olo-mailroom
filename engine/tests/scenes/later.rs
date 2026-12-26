//! The scenes about later, and about people who write for the first time.

use std::sync::Arc;

use mailroom_engine::{
    Fault, Group, Own, Role, later,
    model::{OURS, flag},
    own::{Choice, Hold, Time, Wait},
    provider::Mark,
    queue::{Shown, Verb},
    standin::Letter,
    store::ALL,
    sync,
};

use super::Desk;

/// Someone who puts mail away for later.
struct Later {
    d: Desk,
    own: Own,
}

const HOUR: i64 = 3600;

impl Later {
    fn new(d: Desk) -> Later {
        let d = d.full();
        let own = Own::open(&d.folder.join("own")).unwrap();
        Later { d, own }
    }

    fn id(&self, s: Shown) -> String {
        self.d.store.thread_id(s.thread).unwrap().unwrap()
    }

    /// As a window does it.
    fn act(&self, v: &Verb, s: Shown, after: Option<i64>) -> (mailroom_engine::queue::Done, Vec<later::Was>) {
        let then = after.map_or(later::Then::Usual, |a| later::Then::Until(self.d.seconds() + a));
        later::act(&self.own, &self.d.store, v, &[s], then, self.d.seconds()).unwrap()
    }

    fn snooze(&self, s: Shown, after: i64) -> mailroom_engine::queue::Done {
        self.act(&Verb::Snooze, s, Some(after)).0
    }

    fn times(&self) -> Vec<(Wait, i64, bool)> {
        self.own.times(&self.d.store.address).unwrap().into_iter().map(|t| (t.wait, t.at - self.d.seconds(), t.back)).collect()
    }

    /// What comes back so many seconds after the beginning.
    fn at(&self, after: i64) -> bool {
        self.choose();
        let changed = later::round(&self.own, &self.d.store, self.d.seconds() + after).unwrap();
        self.choose();
        changed
    }

    fn choose(&self) {
        self.d.store.choose(Arc::new(self.own.choices().unwrap())).unwrap();
    }

    fn inbox(&self) -> Vec<mailroom_engine::list::Entry> {
        self.d.store.entries(self.d.place(Role::Inbox)).unwrap()
    }

    fn come(&self, l: Letter) -> Shown {
        let inbox = self.d.store.places().unwrap().role(Role::Inbox).unwrap().1.id.clone();
        let l = l.labels(&[&inbox, "UNREAD"]);
        self.d.there(|b| b.deliver(&l));
        self.d.round().unwrap();
        let n = self.d.store.last_arrival().unwrap();
        let (_, line) = self.d.store.arrivals(n - 1).unwrap().pop().unwrap();
        Shown { thread: line.thread, upto: line.n }
    }

    fn soon(&self, seconds: i64) -> i64 {
        (self.d.seconds() + seconds) * 1000
    }

    fn labels(&self) -> Vec<String> {
        self.d.there(|b| b.places.iter().map(|p| p.name.clone()).filter(|n| n.starts_with("Mailroom/")).collect())
    }

    /// The conversation there that has a message with these words.
    fn thread(&self, about: &str) -> u64 {
        self.d.there(|b| b.messages[&b.about(about).unwrap()].thread)
    }

    fn is_new(&self, s: Shown) -> bool {
        self.inbox().iter().find(|e| e.thread == s.thread).unwrap().is(flag::NEW)
    }
}

pub fn a_snooze_comes_back_on_top(d: Desk) {
    let w = Later::new(d);
    let s = w.d.about("The return of the risograph");
    w.snooze(s, 2 * HOUR);
    // At once here, and there when it is sent. The label is made then.
    assert!(!w.d.is_in(Role::Inbox, s) && w.d.is_in(Role::Snoozed, s) && w.labels().is_empty());
    assert_eq!(w.own.next(&w.d.store.address).unwrap(), Some(w.d.seconds() + 2 * HOUR));
    w.d.round().unwrap();
    assert_eq!(w.labels(), ["Mailroom/Snoozed"]);
    w.d.agree();
    assert!(!w.at(HOUR) && w.d.is_in(Role::Snoozed, s));
    // Its time has come. It is a newsletter, and it doesn't hide among them.
    assert!(w.at(2 * HOUR));
    assert!(w.d.is_in(Role::Inbox, s) && !w.d.is_in(Role::Snoozed, s));
    let first = w.inbox()[0];
    assert_eq!((first.thread, first.group, first.at), (s.thread, Group::People, w.soon(2 * HOUR)));
    w.d.lists();
    // It is told of once, whoever asks.
    assert_eq!(w.own.take_untold().unwrap().iter().map(|t| t.thread.clone()).collect::<Vec<_>>(), [w.id(s)]);
    assert!(w.own.take_untold().unwrap().is_empty() && !w.at(3 * HOUR) && w.own.next(&w.d.store.address).unwrap().is_none());
    w.d.round().unwrap();
    w.d.agree();
    // Another program of ours that starts now shows it in the same place.
    let store = mailroom_engine::Store::open(&w.d.store.folder, &w.d.store.address).unwrap();
    store.choose(Arc::new(w.own.choices().unwrap())).unwrap();
    assert_eq!(store.entries(w.d.place(Role::Inbox)).unwrap()[0].thread, s.thread);
    // Nor does a thread that hasn't heard of it, when it writes about it.
    let late = mailroom_engine::Store::open(&w.d.store.folder, &w.d.store.address).unwrap();
    late.act(&late.edits(&Verb::Star(true), &[s]).unwrap(), w.d.seconds()).unwrap();
    w.choose();
    assert_eq!(w.inbox()[0].thread, s.thread);
    // Done is done, and after two months nobody remembers.
    w.d.act(&Verb::Done, s);
    assert!(!w.d.is_in(Role::Inbox, s) && w.at(61 * 24 * HOUR) && w.own.times(&w.d.store.address).unwrap().is_empty());
}

pub fn a_snooze_without_a_connection(d: Desk) {
    let w = Later::new(d);
    let (s, t) = (w.d.about("Invoice 2026-114"), w.d.about("Proofs are at the printer"));
    let done = w.snooze(s, HOUR);
    let aside = w.d.act(&Verb::Aside, t);
    (w.d.fault)(Fault::Unreachable("no way out".into()));
    assert!(w.d.round().is_err());
    // It comes back before anyone there heard that it went.
    assert!(w.at(HOUR) && w.d.is_in(Role::Inbox, s) && w.d.is_in(Role::Aside, t));
    w.d.lists();
    w.d.round().unwrap();
    w.d.agree();
    // What was done before the label was there can be taken back after it.
    let again = w.d.store.undo(&aside, w.d.seconds()).unwrap();
    assert!(w.d.is_in(Role::Inbox, t) && !w.d.is_in(Role::Aside, t));
    w.d.round().unwrap();
    w.d.agree();
    w.d.store.undo(&again, w.d.seconds()).unwrap();
    assert!(!w.d.is_in(Role::Inbox, t) && w.d.is_in(Role::Aside, t));
    w.d.round().unwrap();
    w.d.agree();
    assert!(!done.is_empty());
    let mut labels = w.labels();
    labels.sort();
    assert_eq!(labels, ["Mailroom/Set Aside", "Mailroom/Snoozed"]);
}

/// Another computer of the person's made the label, a moment ago or long
/// before.
pub fn a_label_that_was_made_elsewhere(d: Desk) {
    let w = Later::new(d);
    let place = w.d.api.make_place(OURS[1].1).unwrap();
    let s = w.d.about("Invoice 2026-114");
    // (This round doesn't read the places first.)
    w.snooze(s, HOUR);
    w.d.store.set_meta("places-read", Some(&w.d.seconds().to_string())).unwrap();
    sync::round(&w.d.store, &*w.d.api, w.d.seconds() + 1, false, &|| false).unwrap();
    assert_eq!((w.labels().len(), w.d.store.waiting().unwrap().refused.len()), (1, 0));
    w.d.round().unwrap();
    w.d.agree();
    assert!(w.d.is_in(Role::Snoozed, s));
    // On the phone someone puts another one there. It has no time, and stays.
    let t = w.d.about("Proofs are at the printer");
    let inbox = w.d.store.places().unwrap().role(Role::Inbox).unwrap().1.id.clone();
    w.d.there(|b| {
        let n = b.about("Proofs are at the printer").unwrap();
        b.mark(n, &Mark { add: vec![place.id.clone()], remove: vec![inbox.clone()], ..Mark::default() });
    });
    w.d.round().unwrap();
    assert!(!w.at(HOUR / 2) && w.d.is_in(Role::Snoozed, t));
    // And they take the first one out: nothing comes back at its time.
    w.d.there(|b| {
        let n = b.about("Invoice 2026-114").unwrap();
        b.mark(n, &Mark { remove: vec![place.id.clone()], ..Mark::default() });
    });
    w.d.round().unwrap();
    assert!(w.at(HOUR) && !w.d.is_in(Role::Inbox, s) && w.own.take_untold().unwrap().is_empty());
    // The label is deleted there. The next one that is put away makes it
    // anew.
    w.d.there(|b| {
        b.places.retain(|p| p.id != place.id);
        b.messages.values_mut().for_each(|m| _ = m.places.remove(&place.id));
    });
    w.d.round().unwrap();
    assert!(w.d.store.places().unwrap().role(Role::Snoozed).is_none());
    w.snooze(w.d.about("Ferry timetable"), HOUR);
    w.d.round().unwrap();
    assert_eq!(w.labels(), ["Mailroom/Snoozed"]);
}

pub fn an_answer_to_what_waits(d: Desk) {
    let w = Later::new(d);
    let [snoozed, aside, muted] = ["Invoice 2026-114", "Proofs are at the printer", "Cover, second round"].map(|s| w.d.about(s));
    w.snooze(snoozed, 5 * HOUR);
    w.d.act(&Verb::Aside, aside);
    w.d.act(&Verb::Mute(true), muted);
    assert!(!w.d.is_in(Role::Inbox, muted) && w.d.is_in(Role::Muted, muted));
    w.d.round().unwrap();
    w.d.agree();
    let answer = |who: (&str, &str), about: &str| {
        let t = w.thread(about);
        w.come(Letter::from(who.0, who.1).subject(&format!("Re: {about}")).text("And one more thing.\n").at(w.soon(60)).thread(t));
    };
    answer(("Hanna Mulder", "hanna@muldertrade.example"), "Invoice 2026-114");
    answer(("Karim Aziz", "karim@harbour.example"), "Proofs are at the printer");
    answer(("Eva Lind", "eva@harbour.example"), "Cover, second round");
    // The first is back, whole. The second is in both. The third stays out,
    // and its answer isn't read.
    assert!(w.d.is_in(Role::Inbox, snoozed) && !w.d.is_in(Role::Snoozed, snoozed));
    assert!(w.d.is_in(Role::Inbox, aside) && w.d.is_in(Role::Aside, aside));
    assert!(!w.d.is_in(Role::Inbox, muted) && w.d.store.conversation(muted.thread).unwrap().last().unwrap().is(flag::UNREAD));
    // Nobody waits for its time now.
    assert!(w.at(60) && w.own.next(&w.d.store.address).unwrap().is_none());
    w.d.round().unwrap();
    w.d.agree();
    // Done means that all of it is.
    let all = |s: Shown| Shown { upto: i64::MAX, ..s };
    w.d.act(&Verb::Done, all(aside));
    assert!(!w.d.is_in(Role::Inbox, aside) && !w.d.is_in(Role::Aside, aside));
    // Not muted any more, and the next answer comes in.
    w.d.act(&Verb::Mute(false), all(muted));
    w.d.round().unwrap();
    answer(("Eva Lind", "eva@harbour.example"), "Cover, second round");
    assert!(w.d.is_in(Role::Inbox, muted));
    w.d.round().unwrap();
    w.d.agree();
}

pub fn who_writes_for_the_first_time(d: Desk) {
    let w = Later::new(d);
    let l = |name: &str, email: &str, subject: &str| Letter::from(name, email).subject(subject).text("Hello Sam.\n").at(w.soon(60));
    // What was there before Mailroom is from nobody new.
    assert!(w.inbox().iter().all(|e| !e.is(flag::NEW)) && w.d.store.strangers().unwrap().is_empty());
    let pim = w.come(l("Pim van Dam", "pim@ferrydesk.example", "Mooring for the season"));
    assert!(w.is_new(pim));
    let count = |w: &Later| w.d.store.counts().unwrap()[&(w.d.place(Role::Inbox), Group::People)];
    let c = count(&w);
    assert_eq!((c.new, c.new_unread, c.known().all, c.known().unread), (1, 1, c.all - 1, c.unread - 1));
    // These aren't: a colleague, someone who wrote before, someone whose
    // code the person waits for, and who answers what the person wrote.
    let mut known = vec![
        w.come(l("Noor", "noor@harbour.example", "Lunch")),
        w.come(l("Mona Visser", "mona@harbour.example", "The label")),
        w.come(l("Ledger", "no-reply@ledger.example", "482913 is your verification code")),
    ];
    let t = w.thread("Quote for the signs");
    known.push(w.come(l("Tess", "tess@signmakers.example", "Re: Quote for the signs").thread(t)));
    // And who is brought in by someone they know.
    let t = w.thread("Cover, second round");
    known.push(w.come(l("Ivo", "ivo@elsewhere.example", "Re: Cover, second round").thread(t)));
    for k in &known {
        assert!(!w.is_new(*k), "{}", w.d.store.line(k.upto).unwrap().unwrap().subject);
    }
    // The second mail of who is new waits beside the first.
    let more = w.come(l("Pim van Dam", "pim@ferrydesk.example", "A place in the harbour"));
    let growth = w.come(l("Growth Team", "hello@growth.example", "Ten more signups by Friday"));
    let new = w.d.store.strangers().unwrap();
    let said: Vec<_> = new.iter().map(|s| (s.who.name.as_str(), s.threads.len())).collect();
    assert_eq!((said, w.is_new(more), w.is_new(growth)), (vec![("Growth Team", 1), ("Pim van Dam", 2)], true, true));
    w.d.lists();
    // In a list of Newsletters or People they are only when nobody is held.
    let inbox = w.d.place(Role::Inbox);
    let has = |hold: bool| w.d.store.senders(inbox, Group::People, hold).unwrap().iter().any(|s| s.who.email == "pim@ferrydesk.example");
    assert!(!has(true) && has(false));
    // Let in, and blocked. The mail of the second goes, and what comes later
    // too, also in a conversation with others.
    w.own.choose("pim@ferrydesk.example", &Choice { pass: Some(true), ..Choice::default() }).unwrap();
    w.own.choose("hello@growth.example", &Choice { pass: Some(false), ..Choice::default() }).unwrap();
    w.choose();
    assert!(!w.is_new(pim) && !w.is_new(more));
    let done = w.d.store.act(&w.d.store.edits_from(&Verb::Trash, "hello@growth.example").unwrap(), w.d.seconds()).unwrap();
    assert!(w.d.is_in(Role::Trash, growth) && !w.d.is_in(Role::Inbox, growth) && !done.is_empty());
    let later = w.come(l("Growth Team", "hello@growth.example", "Last chance"));
    assert!(w.d.is_in(Role::Trash, later) && !w.d.is_in(Role::Inbox, later));
    w.d.round().unwrap();
    w.d.agree();
    w.d.lists();
}

pub fn a_stranger_who_is_not_one(d: Desk) {
    // The copy has the last month only. Someone wrote long before that.
    let d = d;
    d.round().unwrap();
    assert!(d.fill(&mailroom_engine::own::Settings { months: 1, ..Default::default() }, 2000));
    let inbox = d.store.places().unwrap().role(Role::Inbox).unwrap().1.id.clone();
    let from = |name: &str, email: &str, subject: &str, at: i64| Letter::from(name, email).subject(subject).text("Hello Sam.\n").at(at * 1000).labels(&[&inbox]);
    // (Mail that the account has and that the copy hasn't heard of.)
    let old = d.seconds() - 700 * 24 * HOUR;
    d.there(|b| {
        b.deliver(&from("Dirk", "dirk@old.example", "Two years ago", old));
        b.forget_cursors();
    });
    let hello = d.api.hello().unwrap();
    d.store.set_meta("cursor", Some(&hello.cursor.0)).unwrap();
    assert!(!d.store.knows("dirk@old.example").unwrap());
    let own = Own::open(&d.folder.join("own")).unwrap();
    d.there(|b| {
        b.deliver(&from("Dirk", "dirk@old.example", "Still there", d.seconds() + 5));
        b.deliver(&from("Pim van Dam", "pim@ferrydesk.example", "Mooring for the season", d.seconds() + 6));
    });
    d.round().unwrap();
    let new = |d: &Desk| d.store.strangers().unwrap().into_iter().map(|s| s.who.email).collect::<Vec<_>>();
    assert_eq!(new(&d), ["pim@ferrydesk.example"]);
    // Who isn't held is only new with the first mail.
    own.set_hold(Hold::Off).unwrap();
    d.store.choose(Arc::new(own.choices().unwrap())).unwrap();
    assert_eq!((new(&d).len(), own.choices().unwrap().hold(&d.store.address)), (1, Hold::Off));
    d.there(|b| b.deliver(&from("Pim van Dam", "pim@ferrydesk.example", "A place in the harbour", d.seconds() + 7)));
    d.round().unwrap();
    assert!(new(&d).is_empty());
    // An account can differ from the others.
    own.set_account(&d.store.address, &mailroom_engine::own::Settings { hold: Some(Hold::Notify), ..Default::default() }).unwrap();
    let c = own.choices().unwrap();
    assert_eq!((c.hold(&d.store.address), c.hold("other@example.org")), (Hold::Notify, Hold::Off));
}

/// With changes off nothing is put in the queue for what comes in.
pub fn nothing_is_changed_when_changes_are_off(d: Desk) {
    let w = Later::new(d);
    w.own.choose("hello@growth.example", &Choice { pass: Some(false), ..Choice::default() }).unwrap();
    w.choose();
    let inbox = w.d.store.places().unwrap().role(Role::Inbox).unwrap().1.id.clone();
    w.d.there(|b| b.deliver(&Letter::from("Growth Team", "hello@growth.example").subject("Last chance").text("Now.\n").at(w.soon(5)).labels(&[&inbox])));
    sync::round(&w.d.store, &super::Only { still: true, ..super::Only::new(&w.d) }, w.d.seconds(), true, &|| false).unwrap();
    assert!(w.d.is_in(Role::Inbox, w.d.about("Last chance")) && w.d.store.waiting().unwrap().changes == 0);
}

pub fn later_leaves_no_trace_in_all_mail(d: Desk) {
    let w = Later::new(d);
    let s = w.d.about("Invoice 2026-114");
    // From a list where it isn't in the inbox, the newest goes along.
    w.d.act(&Verb::Done, s);
    w.d.act(&Verb::Aside, s);
    assert!(w.d.is_in(Role::Aside, s) && w.d.store.entries(ALL).unwrap().iter().any(|e| e.thread == s.thread));
    for (v, r) in [(Verb::Trash, Role::Trash), (Verb::Spam, Role::Spam)] {
        w.snooze(s, HOUR);
        w.d.act(&v, s);
        assert!(w.d.is_in(r, s) && !w.d.is_in(Role::Snoozed, s) && !w.d.is_in(Role::Inbox, s));
        // It isn't brought back from there.
        assert!(w.at(HOUR) && w.d.is_in(r, s));
        w.d.act(&Verb::ToInbox, s);
        assert!(w.d.is_in(Role::Inbox, s) && !w.d.is_in(r, s));
        w.d.round().unwrap();
        w.d.agree();
    }
    w.d.lists();
}

/// ⌘Z brings back when it was to come back, and Redo too.
pub fn undo_knows_the_time(d: Desk) {
    let w = Later::new(d);
    let s = w.d.about("Invoice 2026-114");
    let back = |(done, was): &(mailroom_engine::queue::Done, Vec<later::Was>)| later::undo(&w.own, &w.d.store, done, was, w.d.seconds()).unwrap();
    let first = w.act(&Verb::Snooze, s, Some(HOUR));
    // Another time for what is snoozed is a step of its own, although no
    // label changes.
    let second = w.act(&Verb::Snooze, s, Some(3 * HOUR));
    assert!(second.0.is_empty() && !second.1.is_empty());
    assert_eq!(w.times(), [(Wait::Snooze, 3 * HOUR, false)]);
    let again = back(&second);
    assert_eq!(w.times(), [(Wait::Snooze, HOUR, false)]);
    back(&again);
    assert_eq!(w.times(), [(Wait::Snooze, 3 * HOUR, false)]);
    // Done ends it, and Undo has it wait again.
    let done = w.act(&Verb::Done, s, None);
    assert!(w.times().is_empty() && !w.d.is_in(Role::Snoozed, s));
    back(&done);
    assert!(w.times().len() == 1 && w.d.is_in(Role::Snoozed, s));
    // A star changes nothing about it.
    assert!(w.act(&Verb::Star(true), s, None).1.is_empty() && w.times().len() == 1);
    // It comes back and is told of, is done, and that is taken back: it is on
    // top again, and nobody is told once more.
    assert!(w.at(3 * HOUR) && w.own.take_untold().unwrap().len() == 1);
    let done = w.act(&Verb::Done, s, None);
    assert!(w.times().is_empty());
    back(&done);
    w.choose();
    assert_eq!((w.inbox()[0].thread, w.times()), (s.thread, vec![(Wait::Snooze, 3 * HOUR, true)]));
    assert!(w.own.take_untold().unwrap().is_empty());
    // The first step still leads to the beginning.
    back(&first);
    assert!(w.times().is_empty() && w.d.is_in(Role::Inbox, s) && !w.d.is_in(Role::Snoozed, s));
    w.d.lists();
    w.d.round().unwrap();
    w.d.agree();
}

/// What is due and can't be dealt with yet isn't looked at without end.
pub fn a_time_for_what_is_not_here(d: Desk) {
    let w = Later::new(d);
    let t = Time { account: w.d.store.address.clone(), thread: "18c0ffee".into(), wait: Wait::Snooze, at: w.d.seconds() + HOUR, days: 0, message: String::new(), back: false };
    w.own.set_time(&t).unwrap();
    assert!(!w.at(HOUR));
    let next = w.own.next(&w.d.store.address).unwrap().unwrap() - w.d.seconds();
    assert!(next > HOUR && next < HOUR + 600, "{next}");
    assert_eq!(w.times().len(), 1);
}
