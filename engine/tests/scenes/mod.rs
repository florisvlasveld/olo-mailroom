//! What has to be true with every provider. The tests of the engine play
//! these scenes with folders, those of `mailroom-gmail` with the stand-in
//! Gmail: `scenes!(desk)` makes a test of each.
#![allow(dead_code, unused_imports)]

mod labels;
mod later;
mod post;
pub mod search;
pub use labels::*;
pub use later::*;
pub use post::*;

use std::{collections::BTreeSet, path::PathBuf, sync::Arc};

use jiff::{ToSpan as _, Zoned};
use mailroom_engine::{
    Fault, Group, Own, Provider, Role, Store,
    fill::{self, Step},
    model::flag,
    own::{Choice, Settings},
    provider::Mark,
    queue::{Shown, Verb},
    search::Query,
    standin::{Letter, Mailbox, World},
    store::{ALL, Kept, STARRED},
    sync::{self, Failure, Why},
};

/// Looks into a stand-in's accounts.
pub type Look = Box<dyn Fn(&mut dyn FnMut(&mut World)) + Send + Sync>;

/// What the account calls a mail, and its conversation.
pub type Names = dyn Fn(&Mailbox, u64) -> (String, String) + Send + Sync;

/// One account of a stand-in with a copy of it.
pub struct Desk {
    pub store: Store,
    pub api: Box<dyn Provider>,
    /// Looks into the account itself, or changes it from elsewhere.
    pub world: Look,
    /// The next request ends so.
    pub fault: Box<dyn Fn(Fault) + Send + Sync>,
    /// The next request that keeps or sends a draft (`keep`, `send`) is
    /// done, and its answer never comes.
    pub lost: Box<dyn Fn(&str) + Send + Sync>,
    /// The next request that sends doesn't arrive.
    pub cut: Box<dyn Fn() + Send + Sync>,
    /// What the provider calls a message and its conversation.
    pub names: Box<Names>,
    pub now: Zoned,
    pub folder: PathBuf,
    /// Gone with the desk.
    pub keep: Vec<Box<dyn std::any::Any + Send + Sync>>,
}

/// Those of a provider that has names of its own.
pub fn numbers(b: &Mailbox, n: u64) -> (String, String) {
    (mailroom_engine::standin::hex(n), mailroom_engine::standin::hex(b.messages[&n].thread))
}

pub fn now() -> Zoned {
    "2027-01-13T14:05[Europe/Amsterdam]".parse().unwrap()
}

impl Desk {
    pub fn there<R>(&self, mut f: impl FnMut(&mut Mailbox) -> R) -> R {
        let mut out = None;
        let address = self.store.me.clone();
        (self.world)(&mut |w| out = Some(f(w.boxes.get_mut(&address).unwrap())));
        out.unwrap()
    }

    pub fn seconds(&self) -> i64 {
        self.now.timestamp().as_second()
    }

    pub fn round(&self) -> Result<sync::Report, Failure> {
        sync::round(&self.store, &*self.api, self.seconds(), true, &|| false)
    }

    /// Steps of the filling, `most` at most. Whether it is done.
    pub fn fill(&self, set: &Settings, most: usize) -> bool {
        for _ in 0..most {
            match fill::step(&self.store, &*self.api, set, &self.now).expect("a step") {
                Step::Done => return true,
                Step::Wait(w) => std::thread::sleep(w),
                Step::More => {}
            }
        }
        false
    }

    /// A copy with everything in it.
    pub fn full(self) -> Desk {
        self.round().expect("a first round");
        assert!(self.fill(&Settings { months: 0, ..Settings::default() }, 2000), "the filling doesn't end");
        self.agree();
        self
    }

    /// What the account itself calls the place with this name. (A server can
    /// write its folders in its own way.)
    pub fn called(&self, name: &str) -> String {
        self.there(|b| b.places.iter().find(|p| p.name == name).map(|p| p.id.clone())).unwrap_or_default()
    }

    pub fn place(&self, r: Role) -> i64 {
        self.store.places().unwrap().role(r).unwrap_or_else(|| panic!("no {r:?}")).0
    }

    /// The conversation with this subject.
    pub fn about(&self, subject: &str) -> Shown {
        let all = self.store.entries(ALL).unwrap();
        let hidden = [Role::Trash, Role::Spam].into_iter().flat_map(|r| self.store.entries(self.place(r)).unwrap());
        for e in all.into_iter().chain(hidden) {
            let l = self.store.conversation(e.thread).unwrap();
            if l.iter().any(|l| l.subject.contains(subject)) {
                return Shown { thread: e.thread, upto: l.iter().map(|l| l.n).max().unwrap() };
            }
        }
        panic!("no conversation about {subject}");
    }

    pub fn is_in(&self, r: Role, s: Shown) -> bool {
        self.store.entries(self.place(r)).unwrap().iter().any(|e| e.thread == s.thread)
    }

    pub fn act(&self, v: &Verb, on: Shown) -> mailroom_engine::queue::Done {
        self.store.act(&self.store.edits(v, &[on]).unwrap(), self.seconds()).unwrap()
    }

    /// The copy says the same as the account, message by message, and its
    /// lists the same as its messages.
    pub fn agree(&self) {
        let places = self.store.places().unwrap();
        let there: Vec<_> = self.there(|b| b.messages.iter().map(|(n, k)| ((self.names)(b, *n).0, k.clone())).collect());
        for (id, k) in &there {
            let t = self.store.thread(id).unwrap().unwrap_or_else(|| panic!("{id} isn't here"));
            let l = self.store.conversation(t).unwrap().into_iter().find(|l| l.id == *id).unwrap();
            // (A draft of ours has the time of our own clock.)
            let at = if l.is(flag::DRAFT) { l.at } else { k.at };
            assert_eq!((l.is(flag::UNREAD), l.is(flag::STARRED), l.at), (k.unread, k.starred, at), "{}", l.subject);
        }
        self.lists();
        for (n, p) in &places.all {
            let here: BTreeSet<i64> = self.store.entries(*n).unwrap().iter().map(|e| e.thread).collect();
            // (What is in Trash or Spam shows there, and not at its labels.)
            let away = |r: Role| self.called(&places.role(r).unwrap().1.name);
            let (away, id) = ([away(Role::Trash), away(Role::Spam)], self.called(&p.name));
            let theirs: BTreeSet<i64> = there
                .iter()
                .filter(|(_, k)| k.places.contains(&id) && (away.contains(&id) || !away.iter().any(|a| k.places.contains(a))))
                .map(|(id, _)| self.store.thread(id).unwrap().unwrap())
                .collect();
            assert_eq!(here, theirs, "{}", p.name);
        }
    }

    /// The numbers beside the lists are what is in them.
    pub fn lists(&self) {
        let counts = self.store.counts().unwrap();
        for n in self.store.places().unwrap().all.iter().map(|p| p.0).chain([ALL, STARRED]) {
            let e = self.store.entries(n).unwrap();
            assert!(e.windows(2).all(|w| w[0].at >= w[1].at));
            for g in Group::ALL {
                let of = || e.iter().filter(|e| e.group == g);
                let c = counts.get(&(n, g)).copied().unwrap_or_default();
                assert_eq!((c.all, c.unread), (of().count() as i64, of().filter(|e| e.is(flag::UNREAD)).count() as i64), "{n} {g:?}");
            }
        }
    }
}

pub fn everything_comes_and_is_sorted(d: Desk) {
    let d = d.full();
    let inbox = d.store.entries(d.place(Role::Inbox)).unwrap();
    let group = |s: &str| inbox.iter().find(|e| e.thread == d.about(s).thread).unwrap().group;
    // (Sam wrote to Joost before, so the invitation is from a person.)
    assert_eq!((group("Cover, second round"), group("Plan the spring fair")), (Group::People, Group::People));
    // The letters about offers have an address to leave them, whatever the
    // provider thinks of them.
    assert_eq!((group("Ferry timetable"), group("The return of the risograph")), (Group::Newsletters, Group::Newsletters));
    let p = d.store.progress().unwrap();
    assert!(p.done && p.coming == 0 && p.here > 100, "{p:?}");
    assert_eq!(d.store.complete_since().unwrap(), Some(0));
    // Nobody is told of mail that was there already.
    assert_eq!(d.store.last_arrival().unwrap(), 0);
    let s = d.about("Cover, second round");
    let row = &d.store.rows(d.place(Role::Inbox), &[s.thread]).unwrap()[0];
    assert_eq!((row.who.shown(), row.subject.as_str(), row.count, row.to, row.shown), ("Mona Visser", "Cover, second round", 3, false, s));
    assert!(row.first.starts_with("Hi Sam, Here are both versions"), "{}", row.first);
}

pub fn a_filling_goes_on_where_it_stopped(d: Desk) {
    d.round().unwrap();
    let year = Settings::default();
    // The inbox comes first. All of it is there when the copy says that it
    // can be read, and long before the rest.
    for _ in 0..50 {
        if d.store.readable().unwrap() {
            break;
        }
        assert!(!d.fill(&year, 1));
    }
    let place = d.store.places().unwrap().role(Role::Inbox).unwrap().1.id.clone();
    let there = d.there(|b| b.messages.values().filter(|k| k.places.contains(&place)).map(|k| k.thread).collect::<BTreeSet<_>>().len());
    assert_eq!((d.store.readable().unwrap(), d.store.entries(d.place(Role::Inbox)).unwrap().len()), (true, there));
    let Desk { store, .. } = &d;
    let (folder, address) = (store.folder.clone(), store.key.clone());
    let d = Desk { store: Store::open(&folder, &address).unwrap(), ..d };
    // Another program that was at it just now spent this minute's units.
    let mark = folder.join("filling");
    std::fs::write(&mark, "0").unwrap();
    let here = d.store.progress().unwrap().here;
    let w = (0..200).find_map(|_| if let Step::Wait(w) = fill::step(&d.store, &*d.api, &year, &d.now).unwrap() { Some(w) } else { None }).expect("a step that waits");
    assert!(w.as_secs() >= 55, "{w:?}");
    // (It may ask what there is. Mail itself is what costs.)
    assert_eq!(d.store.progress().unwrap().here, here);
    std::fs::File::options().write(true).open(&mark).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(61)).unwrap();
    assert!(d.fill(&year, 2000));
    let since = fill::begins(12, &d.now);
    assert_eq!(d.store.complete_since().unwrap(), Some(since));
    // A year of it is here whole, and nothing from before.
    let here: BTreeSet<String> = d.store.entries(ALL).unwrap().iter().flat_map(|e| d.store.conversation(e.thread).unwrap()).filter(|l| l.kept != Kept::Head).map(|l| l.id).collect();
    let (young, old): (Vec<_>, Vec<_>) = d.there(|b| {
        let away: Vec<&String> = b.places.iter().filter(|p| matches!(p.role, Role::Spam | Role::Trash)).map(|p| &p.id).collect();
        b.messages.iter().filter(|m| !m.1.starred && !m.1.places.iter().any(|p| away.contains(&p))).map(|(n, k)| ((d.names)(b, *n).0, k.at / 1000)).partition(|m| m.1 >= since)
    });
    assert!(!old.is_empty());
    assert!(young.iter().all(|m| here.contains(&m.0)) && !old.iter().any(|m| here.contains(&m.0)));
    // A shorter time lets go of texts and keeps the lines; a longer one
    // brings them back.
    let lines = d.store.entries(ALL).unwrap().len();
    assert!(d.fill(&Settings { months: 1, ..year.clone() }, 2000));
    let p = d.store.progress().unwrap();
    assert!((p.here as usize) < here.len(), "{p:?}");
    assert_eq!((d.store.entries(ALL).unwrap().len(), d.store.complete_since().unwrap()), (lines, Some(fill::begins(1, &d.now))));
    assert!(d.fill(&Settings { months: 36, ..year }, 2000));
    assert_eq!(d.store.complete_since().unwrap(), Some(fill::begins(36, &d.now)));
    d.lists();
}

/// An older Mailroom took something else for a file and for the first words.
/// The new one reads what is here again, and changes nothing else.
pub fn mail_is_read_again_as_the_program_learns(d: Desk) {
    let d = d.full();
    let db = rusqlite::Connection::open(d.store.folder.join("copy.db")).unwrap();
    db.busy_timeout(std::time::Duration::from_secs(10)).unwrap();
    let all = || {
        let mut out = Vec::new();
        for table in ["messages", "placed", "rows", "counts", "people", "threads", "arrivals", "wanted"] {
            let mut s = db.prepare(&format!("SELECT * FROM {table}")).unwrap();
            let n = s.column_count();
            let rows = s.query_map([], |r| (0..n).map(|i| r.get::<_, rusqlite::types::Value>(i)).collect::<rusqlite::Result<Vec<_>>>()).unwrap();
            out.extend(rows.map(|r| format!("{table} {:?}", r.unwrap())));
        }
        out.sort();
        out
    };
    let found = |d: &Desk| sync::search_here(&d.store, &Query::read("has:attachment ", &d.now)).unwrap().0.len();
    let (was, files) = (all(), found(&d));
    assert!(files > 0);
    db.execute_batch("UPDATE messages SET flags=flags | 4, first='old' WHERE kept>0; DELETE FROM meta WHERE key='read'").unwrap();
    assert!(found(&d) > files && all() != was);
    assert!(d.fill(&Settings { months: 0, ..Settings::default() }, 500));
    let now = all();
    let gone: Vec<_> = was.iter().filter(|l| !now.contains(l)).zip(now.iter().filter(|l| !was.contains(l))).take(4).collect();
    assert!(gone.is_empty(), "{gone:#?}");
    assert_eq!(found(&d), files);
}

pub fn done_goes_and_comes_back(d: Desk) {
    let d = d.full();
    let s = d.about("Cover, second round");
    let done = d.act(&Verb::Done, s);
    // At once here, and not there.
    assert!(!d.is_in(Role::Inbox, s) && !done.is_empty());
    assert_eq!(d.store.waiting().unwrap().changes, 1);
    assert!(d.there(|b| b.messages[&b.about("Cover, second round").unwrap()].unread));
    d.lists();
    // Taken back before it was sent: nothing is ever asked.
    let again = d.store.undo(&done, d.seconds()).unwrap();
    assert!(d.is_in(Role::Inbox, s) && d.store.waiting().unwrap().changes == 0);
    d.agree();
    // Done once more by taking that back, sent, and taken back after that.
    let done = d.store.undo(&again, d.seconds()).unwrap();
    assert!(!d.is_in(Role::Inbox, s));
    assert_eq!(d.round().unwrap().sent, 1);
    d.agree();
    assert!(!d.there(|b| b.messages[&b.about("Cover, second round").unwrap()].unread));
    d.store.undo(&done, d.seconds()).unwrap();
    assert!(d.is_in(Role::Inbox, s));
    d.round().unwrap();
    d.agree();
    assert!(d.there(|b| b.messages[&b.about("Cover, second round").unwrap()].unread));
    // Nothing to do twice.
    d.act(&Verb::Done, s);
    assert!(d.act(&Verb::Done, s).is_empty());
}

pub fn an_answer_that_came_meanwhile_stays(d: Desk) {
    let d = d.full();
    let s = d.about("Proofs are at the printer");
    let at = d.now.timestamp().as_millisecond();
    let inbox = d.store.places().unwrap().role(Role::Inbox).unwrap().1.id.clone();
    d.there(|b| {
        let t = b.messages[&b.about("Proofs are at the printer").unwrap()].thread;
        let l = Letter::from("Karim Aziz", "karim@harbour.example").subject("Re: Proofs are at the printer").text("One more thing.\n").at(at).thread(t);
        b.deliver(&l.labels(&[&inbox, "UNREAD"]));
    });
    // The answer is here before the person says that they are done with what
    // they saw.
    assert_eq!(d.round().unwrap().new, 1);
    d.act(&Verb::Done, s);
    assert!(d.is_in(Role::Inbox, s));
    let l = d.store.conversation(s.thread).unwrap();
    assert_eq!((l.len(), l[1].is(flag::UNREAD), l[0].is(flag::UNREAD)), (2, true, false));
    assert_eq!(d.store.arrivals(0).unwrap().len(), 1);
    // A notification knows when its mail came and not which one it is. Said
    // at the time of the first message, it is about that one alone.
    let on = |at: i64| Shown { upto: -at, ..s };
    let touched = |on: Shown| d.store.edits(&Verb::Read(true), &[on]).unwrap().into_iter().flat_map(|e| e.messages).collect::<BTreeSet<_>>();
    assert_eq!(touched(on(l[0].at)), [l[0].n].into());
    assert_eq!(touched(on(at)), [l[0].n, l[1].n].into());
    assert!(touched(on(l[0].at - 1)).is_empty());
    d.act(&Verb::Done, on(at));
    assert!(!d.is_in(Role::Inbox, s));
    d.round().unwrap();
    d.agree();
}

pub fn new_mail_is_told_of_whoever_fetched_it(d: Desk) {
    let d = d.full();
    let at = d.now.timestamp().as_millisecond();
    let inbox = d.store.places().unwrap().role(Role::Inbox).unwrap().1.id.clone();
    let mut id = String::new();
    d.there(|b| {
        b.deliver(&Letter::from("Willem", "willem@example.org").subject("Oars for sale").text("As good as new.\n").at(at).labels(&[&inbox, "UNREAD"]));
    });
    // (Its name is the provider's to give.)
    d.there(|b| id = (d.names)(b, b.about("Oars for sale").unwrap()).0);
    // The filling, or a search, had it before the check heard of it.
    d.store.keep(&d.api.fetch(std::slice::from_ref(&id), mailroom_engine::provider::How::Whole).unwrap()).unwrap();
    assert_eq!(d.store.arrivals(0).unwrap().len(), 0);
    d.round().unwrap();
    let came = d.store.arrivals(0).unwrap();
    assert_eq!(came.iter().map(|a| &a.1.subject[..]).collect::<Vec<_>>(), ["Oars for sale"]);
    // Once is enough.
    d.round().unwrap();
    assert_eq!(d.store.last_arrival().unwrap(), came[0].0);
    d.agree();
}

pub fn what_waits_goes_before_what_they_say(d: Desk) {
    let d = d.full();
    let s = d.about("Invoice 2026-114");
    d.there(|b| {
        let n = b.about("Invoice 2026-114").unwrap();
        b.mark(n, &Mark { unread: Some(true), starred: Some(true), ..Mark::default() });
        b.mark(n, &Mark { starred: Some(false), ..Mark::default() });
    });
    // The person gives it a star just when everything from elsewhere comes
    // in: after this round sent what waited.
    let star = || _ = d.act(&Verb::Star(true), s);
    sync::round(&d.store, &Only { meanwhile: Some(&star), ..Only::new(&d) }, d.seconds(), true, &|| false).unwrap();
    let l = &d.store.conversation(s.thread).unwrap()[0];
    assert!(l.is(flag::STARRED) && l.is(flag::UNREAD));
    assert_eq!(d.store.waiting().unwrap().changes, 1);
    d.lists();
    d.round().unwrap();
    d.agree();
    assert!(d.there(|b| b.messages[&b.about("Invoice 2026-114").unwrap()].starred));
}

pub fn without_a_connection_it_waits(d: Desk) {
    let d = d.full();
    let s = d.about("Invoice 2026-114");
    d.act(&Verb::Trash, s);
    for (f, why) in [(Fault::Unreachable("no way out".into()), Why::Offline), (Fault::Server(503), Why::Later), (Fault::Wait(Some(20)), Why::Later)] {
        (d.fault)(f);
        assert!(d.round().is_err());
        assert_eq!(d.store.state().unwrap().why, why);
        // Not asked again before its time, unless someone asks.
        assert!(sync::round(&d.store, &*d.api, d.seconds() + 1, false, &|| false).unwrap().skipped);
        assert_eq!((d.store.waiting().unwrap().changes, d.is_in(Role::Trash, s)), (1, true));
    }
    d.round().unwrap();
    assert_eq!((d.store.state().unwrap().why, d.store.waiting().unwrap().changes), (Why::Fine, 0));
    d.agree();
}

pub fn a_refused_change_is_told(d: Desk) {
    let d = d.full();
    let s = d.about("Invoice 2026-114");
    d.act(&Verb::Star(true), s);
    let refusing = || sync::round(&d.store, &Only { refuse: true, ..Only::new(&d) }, d.seconds(), true, &|| false).unwrap();
    let r = refusing();
    assert_eq!((r.sent, r.refused), (0, 1));
    let w = d.store.waiting().unwrap();
    assert_eq!((w.changes, w.refused.len(), w.refused[0].thread, w.refused[0].subject.as_str()), (0, 1, Some(s.thread), "RE: Invoice 2026-114"));
    assert!(w.refused[0].why.contains("Not this one") && d.is_starred(s));
    assert!(d.store.rows(ALL, &[s.thread]).unwrap()[0].refused);
    // Sent once more, or let go.
    d.store.retry(w.refused[0].n).unwrap();
    assert_eq!(refusing().refused, 1);
    d.store.discard(w.refused[0].n).unwrap();
    assert!(!d.is_starred(s));
    // Something newer about the same makes it old; about something else not.
    d.act(&Verb::Star(true), s);
    d.act(&Verb::ToInbox, s);
    d.act(&Verb::Trash, s);
    assert_eq!(refusing().refused, 2);
    d.act(&Verb::ToInbox, s);
    d.round().unwrap();
    let left = d.store.waiting().unwrap().refused;
    assert!(left.len() == 1 && left[0].mark.starred == Some(true) && d.is_starred(s));
    d.store.discard(left[0].n).unwrap();
    d.agree();
}

impl Desk {
    fn is_starred(&self, s: Shown) -> bool {
        self.store.entries(STARRED).unwrap().iter().any(|e| e.thread == s.thread)
    }
}

/// A provider with something odd about it, that else does what the other
/// does.
struct Only<'a> {
    api: &'a dyn Provider,
    refuse: bool,
    /// Changes are off.
    still: bool,
    /// What the person does while it is asked what changed.
    meanwhile: Option<&'a (dyn Fn() + Sync)>,
}

impl<'a> Only<'a> {
    fn new(d: &'a Desk) -> Only<'a> {
        Only { api: &*d.api, refuse: false, still: false, meanwhile: None }
    }
}

impl Provider for Only<'_> {
    fn address(&self) -> &str {
        self.api.address()
    }
    fn can(&self) -> mailroom_engine::provider::Can {
        let can = self.api.can();
        mailroom_engine::provider::Can { change: can.change && !self.still, ..can }
    }
    fn met(&self, email: &str, before: i64) -> Result<bool, Fault> {
        self.api.met(email, before)
    }
    fn hello(&self) -> Result<mailroom_engine::provider::Hello, Fault> {
        self.api.hello()
    }
    fn places(&self) -> Result<Vec<mailroom_engine::Place>, Fault> {
        self.api.places()
    }
    fn list(&self, w: &mailroom_engine::provider::Which, page: Option<&str>) -> Result<mailroom_engine::provider::Page, Fault> {
        self.api.list(w, page)
    }
    fn changes(&self, since: &mailroom_engine::provider::Cursor) -> Result<mailroom_engine::provider::Changes, Fault> {
        self.meanwhile.iter().for_each(|f| f());
        self.api.changes(since)
    }
    fn fetch(&self, ids: &[String], how: mailroom_engine::provider::How) -> Result<Vec<mailroom_engine::provider::Got>, Fault> {
        self.api.fetch(ids, how)
    }
    fn conversation(&self, thread: &str) -> Result<Vec<mailroom_engine::provider::Got>, Fault> {
        self.api.conversation(thread)
    }
    fn file(&self, m: &str, p: &str) -> Result<Vec<u8>, Fault> {
        self.api.file(m, p)
    }
    fn apply(&self, ids: &[String], mark: &Mark) -> Result<(), Fault> {
        if self.refuse { Err(Fault::Refused(400, "Not this one".into())) } else { self.api.apply(ids, mark) }
    }
    fn make_place(&self, name: &str) -> Result<mailroom_engine::Place, Fault> {
        self.api.make_place(name)
    }
    fn rename_place(&self, id: &str, name: &str) -> Result<Vec<(String, String)>, Fault> {
        self.api.rename_place(id, name)
    }
    fn alone_in(&self, id: &str) -> Result<usize, Fault> {
        self.api.alone_in(id)
    }
    fn drop_place(&self, id: &str) -> Result<bool, Fault> {
        self.api.drop_place(id)
    }
}

pub fn a_cursor_that_is_too_old(d: Desk) {
    let d = d.full();
    let (s, inbox) = (d.about("Proofs are at the printer"), d.store.places().unwrap().role(Role::Inbox).unwrap().1.id.clone());
    // Something waits here, and a lot happened there that nobody will tell.
    d.act(&Verb::Star(true), s);
    let at = d.now.timestamp().as_millisecond();
    let gone = d.there(|b| {
        b.deliver(&Letter::from("Joost Bakker", "joost@fair.example").subject("The stands").text("Three by three.\n").at(at).labels(&[&inbox, "UNREAD"]));
        let n = b.about("Invoice 2026-114").unwrap();
        b.mark(n, &Mark { unread: Some(true), remove: vec![inbox.clone()], ..Mark::default() });
        let gone = b.about("Two books").or(b.about("Ten free")).unwrap();
        let name = (d.names)(b, gone).0;
        b.remove(gone);
        b.forget_cursors();
        name
    });
    d.round().unwrap();
    assert_eq!(d.store.thread(&gone).unwrap(), None);
    assert!(d.is_starred(s) && d.about("The stands").thread > 0);
    d.round().unwrap();
    assert!(d.fill(&Settings { months: 0, ..Settings::default() }, 2000));
    d.agree();
}

pub fn a_conversation_from_before_the_copy(d: Desk) {
    let d = d.full();
    let s = d.about("Cover, second round");
    let lines = d.store.conversation(s.thread).unwrap();
    // Its files are large, so they are there and not here.
    assert_eq!(lines.iter().map(|l| l.kept).collect::<Vec<_>>().len(), 3);
    // A copy with only the last message of it asks for the others.
    let other = d.folder.join("another copy");
    let store = Store::open(&other, &d.store.key).unwrap();
    sync::round(&store, &*d.api, d.seconds(), true, &|| false).unwrap();
    store.keep(&d.api.fetch(&[lines[2].id.clone()], mailroom_engine::provider::How::Head).unwrap()).unwrap();
    let t = store.thread(&lines[2].id).unwrap().unwrap();
    assert_eq!(store.conversation(t).unwrap().len(), 1);
    sync::conversation(&store, &*d.api, t).unwrap();
    let all = store.conversation(t).unwrap();
    assert!(all.len() == 3 && all.iter().all(|l| l.kept != Kept::Head));
}

pub fn a_conversation_by_its_id(d: Desk) {
    // Nothing is here yet but the names of the places.
    d.round().unwrap();
    let id = d.there(|b| (d.names)(b, b.about("Cover, second round").unwrap()).1);
    assert_eq!(d.store.thread(&id).unwrap(), None);
    let t = sync::by_id(&d.store, &*d.api, &id).unwrap().unwrap();
    let all = d.store.conversation(t).unwrap();
    assert!(all.len() == 3 && all.iter().all(|l| l.subject.contains("Cover, second round")));
    // One that they don't have is no fault.
    assert_eq!(sync::by_id(&d.store, &*d.api, "19b0000000ffffff").unwrap(), None);
    // The rest comes around it.
    d.full().agree();
}

pub fn the_person_decides_what_mail_is(d: Desk) {
    let d = d.full();
    let own = Own::open(&d.folder.join("own")).unwrap();
    let s = d.about("Invoice 2026-114");
    let inbox = d.place(Role::Inbox);
    let group = || d.store.entries(inbox).unwrap().iter().find(|e| e.thread == s.thread).unwrap().group;
    assert_eq!(group(), Group::People);
    own.choose("hanna@muldertrade.example", &Choice { group: Some(Group::Notifications), ..Choice::default() }).unwrap();
    d.store.choose(Arc::new(own.choices().unwrap())).unwrap();
    assert_eq!(group(), Group::Notifications);
    own.choose("hanna@muldertrade.example", &Choice { priority: true, ..Choice::default() }).unwrap();
    d.store.choose(Arc::new(own.choices().unwrap())).unwrap();
    assert_eq!(group(), Group::Priority);
    // Not this one, although it is hers.
    own.set_priority(&d.store, &d.store.thread_id(s.thread).unwrap().unwrap(), false).unwrap();
    d.store.choose(Arc::new(own.choices().unwrap())).unwrap();
    assert_eq!(group(), Group::People);
    own.choose("hanna@muldertrade.example", &Choice::default()).unwrap();
    own.set_priority(&d.store, &d.store.thread_id(s.thread).unwrap().unwrap(), true).unwrap();
    d.store.choose(Arc::new(own.choices().unwrap())).unwrap();
    assert_eq!(group(), Group::Priority);
    d.lists();
    // It is still so when the program starts again.
    let store = Store::open(&d.store.folder, &d.store.key).unwrap();
    store.choose(Arc::new(own.choices().unwrap())).unwrap();
    assert_eq!(store.entries(inbox).unwrap().iter().find(|e| e.thread == s.thread).unwrap().group, Group::Priority);
}

pub fn moves_and_what_they_leave(d: Desk) {
    let d = d.full();
    let places = d.store.places().unwrap();
    let label = |s: &str| places.all.iter().find(|p| p.1.name == s).unwrap().0;
    let s = d.about("Invoice 2026-114");
    let done = d.act(&Verb::Move { to: label("Trade fair"), from: None }, s);
    assert!(!d.is_in(Role::Inbox, s) && d.store.places_of(s.thread).unwrap().contains(&label("Trade fair")));
    d.round().unwrap();
    d.agree();
    d.store.undo(&done, d.seconds()).unwrap();
    d.round().unwrap();
    d.agree();
    assert!(d.is_in(Role::Inbox, s));
    // To Trash and Spam, and back.
    for (v, r) in [(Verb::Trash, Role::Trash), (Verb::Spam, Role::Spam)] {
        d.act(&v, s);
        assert!(d.is_in(r, s) && !d.is_in(Role::Inbox, s) && !d.store.entries(ALL).unwrap().iter().any(|e| e.thread == s.thread));
        d.round().unwrap();
        d.agree();
        d.act(&Verb::ToInbox, s);
        assert!(d.is_in(Role::Inbox, s) && !d.is_in(r, s));
        d.round().unwrap();
        d.agree();
    }
    // Only the newest is unread again, and gets the star.
    let s = d.about("Cover, second round");
    d.act(&Verb::Read(true), s);
    d.act(&Verb::Read(false), s);
    d.act(&Verb::Star(true), s);
    let flags: Vec<i64> = d.store.conversation(s.thread).unwrap().iter().map(|l| l.flags & flag::SAID).collect();
    assert_eq!(flags, [0, 0, 3]);
    d.round().unwrap();
    d.agree();
}

/// The round, the outbox and the filling write in one copy, each when it
/// likes. None of them is ever told that the copy is locked.
pub fn a_filling_beside_others(d: Desk) {
    d.round().unwrap();
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        for k in 0..2 {
            let (folder, address, done) = (d.store.folder.as_path(), d.store.key.clone(), &done);
            s.spawn(move || {
                let other = Store::open(folder, &address).unwrap();
                let mut n = 0;
                while !done.load(std::sync::atomic::Ordering::Relaxed) {
                    n += 1;
                    other.set_meta(&format!("beside-{k}"), Some(&n.to_string())).unwrap();
                    // (SQLite has no queue: who never rests keeps others out.)
                    std::thread::sleep(std::time::Duration::from_millis(3));
                }
            });
        }
        // (Let go also when it fails, or the test never ends.)
        let filled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| d.fill(&Settings { months: 0, ..Settings::default() }, 2000)));
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(filled.expect("a filling without an error"));
    });
    d.agree();
}

pub fn yesterday(d: &Desk) -> i64 {
    d.now.checked_sub(1.days()).unwrap().timestamp().as_second()
}

/// Those for a provider that can't send.
#[macro_export]
macro_rules! reading {
    ($desk:path) => {
        scenes! { $desk: everything_comes_and_is_sorted a_filling_goes_on_where_it_stopped a_filling_beside_others mail_is_read_again_as_the_program_learns done_goes_and_comes_back an_answer_that_came_meanwhile_stays
            new_mail_is_told_of_whoever_fetched_it what_waits_goes_before_what_they_say without_a_connection_it_waits a_refused_change_is_told a_cursor_that_is_too_old
            a_conversation_from_before_the_copy a_conversation_by_its_id the_person_decides_what_mail_is moves_and_what_they_leave
            a_snooze_comes_back_on_top a_snooze_without_a_connection a_label_that_was_made_elsewhere an_answer_to_what_waits who_writes_for_the_first_time
            a_stranger_who_is_not_one nothing_is_changed_when_changes_are_off later_leaves_no_trace_in_all_mail undo_knows_the_time a_time_for_what_is_not_here a_new_label a_label_with_another_name a_label_goes_and_its_mail_stays a_label_that_stays }
    };
}

#[macro_export]
macro_rules! scenes {
    ($desk:path: $($name:ident)*) => { $( #[test] fn $name() { scenes::$name($desk("sam@harbour.example")); } )* };
    ($desk:path) => {
        scenes! { $desk: everything_comes_and_is_sorted a_filling_goes_on_where_it_stopped a_filling_beside_others mail_is_read_again_as_the_program_learns done_goes_and_comes_back an_answer_that_came_meanwhile_stays
            new_mail_is_told_of_whoever_fetched_it what_waits_goes_before_what_they_say without_a_connection_it_waits a_refused_change_is_told a_cursor_that_is_too_old
            a_conversation_from_before_the_copy a_conversation_by_its_id the_person_decides_what_mail_is moves_and_what_they_leave
            a_mail_goes_once many_people_get_one an_answer_stays_in_its_conversation a_lost_answer_never_makes_a_second what_never_left_is_sent_again
            when_nobody_knows_the_person_is_asked a_draft_that_was_changed_elsewhere it_goes_to_whom_the_window_showed send_later send_later_goes_now the_program_ends
            a_draft_is_thrown_away files_go_along a_draft_of_another_program a_draft_known_by_its_message a_draft_with_two_names a_draft_that_was_renamed_between a_new_from_leaves_the_draft_of_another_program
            a_snooze_comes_back_on_top a_snooze_without_a_connection a_label_that_was_made_elsewhere an_answer_to_what_waits who_writes_for_the_first_time
            a_stranger_who_is_not_one nothing_is_changed_when_changes_are_off later_leaves_no_trace_in_all_mail nobody_answers an_invitation_is_answered undo_knows_the_time a_time_for_what_is_not_here a_new_label a_label_with_another_name a_label_goes_and_its_mail_stays a_label_that_stays }
    };
}
