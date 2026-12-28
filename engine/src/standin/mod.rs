//! Mail for tests and pictures: invented accounts, kept in memory. The
//! stand-in Gmail (`mailroom-gmail`) answers from it, and so does a second
//! provider that has folders ([`Folders`]). Every name, address and message
//! in here is invented.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use jiff::Zoned;

use crate::{
    compose::{recipients, without},
    filter::Filter,
    model::{Place, Role},
    provider::{Alias, Mark},
};

pub mod day;
mod folders;
pub mod letters;
mod many;
pub mod parts;
pub mod told;

pub use folders::Folders;
pub use letters::Letter;

/// What is wrong with an account from the start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Ill {
    #[default]
    Well,
    /// The way in for programs is off.
    Off,
    /// Mail wasn't allowed at sign-in.
    NotAllowed,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Happened {
    New(u64),
    Gone(u64),
    Changed(u64, Mark),
}

/// The bytes of a message, or how to make them again: a full account has
/// too many to keep.
#[derive(Debug, Clone)]
enum Raw {
    Bytes(Arc<[u8]>),
    Made(u32),
}

#[derive(Debug, Clone)]
pub struct Kept {
    pub thread: u64,
    /// In thousandths of a second.
    pub at: i64,
    pub places: BTreeSet<String>,
    pub unread: bool,
    pub starred: bool,
    pub size: usize,
    raw: Raw,
}

/// One account's mail.
#[derive(Debug, Default)]
pub struct Mailbox {
    pub address: String,
    pub messages: BTreeMap<u64, Kept>,
    /// The newest first: what a list gives.
    pub order: BTreeSet<(std::cmp::Reverse<i64>, u64)>,
    pub places: Vec<Place>,
    pub history: Vec<(u64, Happened)>,
    pub change: u64,
    /// Cursors from before this are too old.
    pub floor: u64,
    pub ill: Ill,
    /// The drafts by their own IDs, and the message each is now.
    pub drafts: BTreeMap<String, u64>,
    /// What was sent, and to whom: each once, or something is wrong.
    pub sent: Vec<(u64, BTreeSet<String>)>,
    pub aliases: Vec<Alias>,
    /// Its own rules for what comes in. (Who has the accounts follows them.)
    pub filters: Vec<Filter>,
    /// With drafts it does what the real Gmail was seen to do: each time one
    /// is written it gets another conversation, another `Message-ID` and
    /// Gmail's own time. A mail that is sent gets the last two.
    pub gmail: bool,
    next: u64,
}

/// The first number of a message. They look like Gmail's.
const FIRST: u64 = 0x19b0_0000_0000_0000;
/// Between two of them.
const STEP: u64 = 0x1f;

pub fn hex(n: u64) -> String {
    format!("{n:016x}")
}

pub fn number(s: &str) -> Option<u64> {
    u64::from_str_radix(s, 16).ok()
}

impl Mailbox {
    pub fn new(address: &str, places: Vec<Place>) -> Mailbox {
        Mailbox { address: address.into(), places, change: 1000, next: FIRST + 0x9a3, ..Mailbox::default() }
    }

    pub fn number_of_change(&self) -> u64 {
        self.change
    }

    fn happened(&mut self, h: Happened) {
        self.change += 7;
        self.history.push((self.change, h));
    }

    /// A message arrives. The answer is its number.
    pub fn deliver(&mut self, l: &Letter) -> u64 {
        let raw = l.clone().numbered(self.next + STEP).raw(&self.address);
        let thread = l.thread;
        self.put(Kept { thread, at: l.at, places: l.places.iter().cloned().collect(), unread: l.unread, starred: l.starred, size: raw.len(), raw: Raw::Bytes(raw.into()) })
    }

    fn put(&mut self, mut k: Kept) -> u64 {
        // (Gmail's numbers go up, and tell nothing else.)
        self.next += STEP;
        let n = self.next;
        if k.thread == 0 {
            k.thread = n;
        }
        self.order.insert((std::cmp::Reverse(k.at), n));
        if self.place(Role::Drafts).is_some_and(|d| k.places.contains(&d)) && !self.drafts.values().any(|d| *d == n) {
            self.drafts.insert(format!("r{n}"), n);
        }
        self.messages.insert(n, k);
        self.happened(Happened::New(n));
        n
    }

    pub fn raw(&self, n: u64) -> Option<Vec<u8>> {
        let k = self.messages.get(&n)?;
        Some(match &k.raw {
            Raw::Bytes(b) => b.to_vec(),
            Raw::Made(seed) => many::raw(*seed, k.at, &self.address),
        })
    }

    /// Changes a message, as another program of the person would.
    pub fn mark(&mut self, n: u64, m: &Mark) -> bool {
        let alone: Vec<String> = self.places.iter().filter(|p| p.alone).map(|p| p.id.clone()).collect();
        let archive = self.places.iter().find(|p| p.role == Role::Archive).map(|p| (p.id.clone(), p.alone));
        let Some(k) = self.messages.get_mut(&n) else { return false };
        let before = (k.places.clone(), k.unread, k.starred);
        for r in &m.remove {
            k.places.remove(r);
        }
        if m.add.iter().any(|a| alone.contains(a)) {
            k.places.retain(|p| !alone.contains(p));
        }
        k.places.extend(m.add.iter().cloned());
        if let Some((a, folder)) = archive
            && !k.places.iter().any(|p| alone.contains(p) || !folder)
        {
            k.places.insert(a);
        }
        k.unread = m.unread.unwrap_or(k.unread);
        k.starred = m.starred.unwrap_or(k.starred);
        let change = Mark {
            add: k.places.difference(&before.0).cloned().collect(),
            remove: before.0.difference(&k.places).cloned().collect(),
            unread: (k.unread != before.1).then_some(k.unread),
            starred: (k.starred != before.2).then_some(k.starred),
        };
        if let Some(d) = self.place(Role::Drafts) {
            if change.remove.contains(&d) {
                self.drafts.retain(|_, x| *x != n);
            } else if change.add.contains(&d) {
                self.drafts.insert(format!("r{n}"), n);
            }
        }
        if !change.is_empty() {
            self.happened(Happened::Changed(n, change));
        }
        true
    }

    /// Gives a place another name, and those that stand in it theirs.
    /// `named`: their IDs are their names.
    pub fn call(&mut self, id: &str, name: &str, named: bool) -> bool {
        let Some(was) = self.places.iter().find(|p| p.id == id).map(|p| p.name.clone()) else { return false };
        for p in &mut self.places {
            let Some(rest) = p.name.strip_prefix(&was).filter(|r| r.is_empty() || r.starts_with('/')) else { continue };
            p.name = format!("{name}{rest}");
            if named {
                let old = std::mem::replace(&mut p.id, p.name.clone());
                for k in self.messages.values_mut().filter(|k| k.places.contains(&old)) {
                    k.places.remove(&old);
                    k.places.insert(p.id.clone());
                }
            }
        }
        true
    }

    /// Takes a place away, and for good each mail that is in no other one.
    pub fn drop_place(&mut self, id: &str) {
        let on: Vec<u64> = self.messages.iter().filter(|m| m.1.places.contains(id)).map(|m| *m.0).collect();
        for n in on {
            if !self.gmail && self.messages[&n].places.len() == 1 {
                self.remove(n);
            } else {
                self.mark(n, &Mark { remove: vec![id.to_owned()], ..Mark::default() });
            }
        }
        self.places.retain(|p| p.id != id);
    }

    /// Deletes a message for good.
    pub fn remove(&mut self, n: u64) -> bool {
        let Some(k) = self.messages.remove(&n) else { return false };
        self.order.remove(&(std::cmp::Reverse(k.at), n));
        self.drafts.retain(|_, d| *d != n);
        self.happened(Happened::Gone(n));
        true
    }

    /// Keeps a draft, a new one or in the place of another. The answer is
    /// its ID and that of its message.
    pub fn keep_draft(&mut self, draft: Option<&str>, thread: Option<u64>, raw: &[u8], at: i64) -> Option<(String, u64)> {
        let head = crate::mail::Head::read(raw);
        // It joins a conversation when it says so in three ways.
        let answers = |t: &u64| {
            self.thread(*t).iter().any(|n| {
                let h = self.raw(*n).map(|r| crate::mail::Head::read(&r)).unwrap_or_default();
                head.references.contains(&h.message_id) && !head.in_reply_to.is_empty() && crate::list::bare(&h.subject) == crate::list::bare(&head.subject)
            })
        };
        let mut thread = thread.filter(answers).unwrap_or(0);
        if let Some(d) = draft {
            let old = *self.drafts.get(d)?;
            let was = self.messages[&old].thread;
            // (Alone in its conversation, it stays there.)
            if thread == 0 && !self.gmail && self.thread(was).len() == 1 {
                thread = was;
            }
            self.remove(old);
        }
        let raw = &if self.gmail { self.stamped(raw, at) } else { raw.to_vec() }[..];
        let places = self.place(Role::Drafts).into_iter().collect();
        let n = self.put(Kept { thread, at, places, unread: false, starred: false, size: raw.len(), raw: Raw::Bytes(raw.into()) });
        let id = draft.map_or_else(|| format!("r{n}"), str::to_owned);
        self.drafts.retain(|_, d| *d != n);
        self.drafts.insert(id.clone(), n);
        Some((id, n))
    }

    /// A mail that somebody puts in a folder, as it is.
    pub fn import(&mut self, role: Role, thread: Option<u64>, raw: &[u8], at: i64) -> u64 {
        let places = self.place(role).into_iter().collect();
        self.put(Kept { thread: thread.unwrap_or(0), at, places, unread: false, starred: false, size: raw.len(), raw: Raw::Bytes(raw.into()) })
    }

    /// What Gmail writes in a mail itself, whatever we wrote there: its own
    /// ID, and its own time, in the zone of its server.
    fn stamped(&self, raw: &[u8], at: i64) -> Vec<u8> {
        let raw = without(raw, "message-id", &format!("Message-ID: <CAstandin{:x}@mail.example>\r\n", self.next));
        let there = jiff::Timestamp::from_millisecond(at).unwrap_or_default().to_zoned(jiff::tz::TimeZone::fixed(jiff::tz::offset(-5)));
        without(&raw, "date", &format!("Date: {}\r\n", there.strftime("%a, %d %b %Y %H:%M:%S %z")))
    }

    /// Cursors given so far are too old from now on.
    pub fn forget_cursors(&mut self) {
        self.change += 7;
        self.floor = self.change;
        self.history.clear();
    }

    pub fn thread(&self, t: u64) -> Vec<u64> {
        let mut all: Vec<u64> = self.messages.iter().filter(|m| m.1.thread == t).map(|m| *m.0).collect();
        all.sort_by_key(|n| (self.messages[n].at, *n));
        all
    }

    /// The first message whose subject has these words, the newest first.
    pub fn about(&self, words: &str) -> Option<u64> {
        self.order.iter().map(|o| o.1).find(|n| self.raw(*n).is_some_and(|r| crate::mail::Head::read(&r).subject.contains(words)))
    }

    /// The newest message with this ID of its own.
    pub fn about_id(&self, message_id: &str) -> Option<u64> {
        let is = |n: &u64| self.raw(*n).is_some_and(|r| crate::mail::Head::read(&r).message_id == message_id);
        self.order.iter().map(|o| o.1).find(|n| !message_id.is_empty() && is(n))
    }

    /// The conversation of a mail that somebody puts here: that of the mails
    /// that it names, and of one that has the same name as itself.
    pub fn belongs(&self, raw: &[u8]) -> Option<u64> {
        let head = crate::mail::Head::read(raw);
        let of = |n: &u64| self.raw(*n).map(|r| crate::mail::Head::read(&r).message_id).filter(|i| !i.is_empty()).is_some_and(|i| i == head.message_id || head.references.contains(&i));
        self.order.iter().map(|o| o.1).find(of).map(|n| self.messages[&n].thread)
    }

    fn place(&self, r: Role) -> Option<String> {
        self.places.iter().find(|p| p.role == r).map(|p| p.id.clone())
    }
}

/// All accounts of a stand-in.
#[derive(Debug, Default)]
pub struct World {
    pub boxes: BTreeMap<String, Mailbox>,
}

impl World {
    /// Sends a draft: it is a new message in Sent, and arrives at whoever has
    /// an account here.
    pub fn send(&mut self, from: &str, draft: &str, at: i64) -> Option<u64> {
        let b = self.boxes.get_mut(from)?;
        let old = *b.drafts.get(draft)?;
        let (raw, thread) = (b.raw(old)?, b.messages[&old].thread);
        let to = recipients(&raw);
        b.remove(old);
        // (The ID that we gave it may not be the one it goes out with.)
        let raw = if b.gmail { b.stamped(&raw, at) } else { without(&raw, "message-id", &format!("Message-ID: <CAstandin{:x}@mail.example>\r\n", b.next)) };
        let mut places: BTreeSet<String> = b.place(Role::Sent).into_iter().collect();
        let mine = to.contains(from);
        if mine {
            places.extend(b.place(Role::Inbox));
        }
        let n = b.put(Kept { thread, at, places, unread: mine, starred: false, size: raw.len(), raw: Raw::Bytes(raw.clone().into()) });
        b.sent.push((n, to.clone()));
        self.arrives(&raw, to.iter().filter(|a| *a != from), at);
        Some(n)
    }

    /// A mail that was sent comes in at whoever has an account here, without
    /// the line with the hidden addresses.
    pub fn arrives<'a>(&mut self, raw: &[u8], to: impl Iterator<Item = &'a String>, at: i64) {
        let (head, to) = (crate::mail::Head::read(raw), to.collect::<BTreeSet<_>>());
        let raw: Arc<[u8]> = without(raw, "bcc", "").into();
        for (_, b) in self.boxes.iter_mut().filter(|b| to.contains(b.0)) {
            let of = |n: &u64| b.raw(*n).is_some_and(|r| head.references.contains(&crate::mail::Head::read(&r).message_id));
            let thread = if head.references.is_empty() { 0 } else { b.order.iter().map(|o| o.1).find(of).map_or(0, |n| b.messages[&n].thread) };
            let places = b.place(Role::Inbox).into_iter().collect();
            b.put(Kept { thread, at, places, unread: true, starred: false, size: raw.len(), raw: Raw::Bytes(raw.clone()) });
        }
    }

    /// The accounts of this name: `ordinary` (two of one person), `start`
    /// (the same and one where mail wasn't allowed), `machine`, `empty`,
    /// `off`, `none`, and `full:N` with N conversations. `boat` is one that
    /// is no Gmail, and `twin` the same with an address of `ordinary`.
    pub fn new(name: &str, now: &Zoned) -> World {
        let mut w = World::default();
        let mut add = |b: Mailbox| w.boxes.insert(b.address.clone(), b);
        let (name, n) = name.split_once(':').unwrap_or((name, "20000"));
        match name {
            "ordinary" | "start" => {
                add(letters::harbour(now));
                add(letters::private(now));
                if name == "start" {
                    add(Mailbox { ill: Ill::NotAllowed, ..Mailbox::new("board@rowing.example", letters::labels(&[])) });
                }
            }
            "one" => {
                add(letters::harbour(now));
            }
            "machine" => {
                add(letters::machine(now));
            }
            "empty" => {
                add(Mailbox::new("new@example.org", letters::labels(&[])));
            }
            "off" => {
                add(Mailbox { ill: Ill::Off, ..Mailbox::new("sam@harbour.example", letters::labels(&[])) });
            }
            "full" => {
                add(many::full(n.parse().unwrap_or(20000), now));
            }
            "boat" => {
                add(letters::boat(now, "sam@boat.example"));
            }
            "twin" => {
                add(letters::boat(now, "sam@example.org"));
            }
            "none" => {}
            other => panic!("no accounts are called {other}"),
        }
        w
    }
}
