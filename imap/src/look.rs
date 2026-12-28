//! A look at the server: which folders changed, and what changed in those.
//! What is new gets its name, and what is gone from one folder is looked for
//! in the others before anyone hears that it is gone.

use std::collections::{BTreeMap, BTreeSet};

use mailroom_engine::{
    clock,
    guard::Mode,
    list::bare,
    mail::Head,
    model::{OURS, Place, Role, Shown},
    provider::{Fault, Got, Raw},
};

use crate::{
    Imap,
    index::{Flags, Folder, Row, Seen},
    said::{Item, numbers, set, within},
    wire::{ANSWER, Answer, Fetched, Open, Part, SEARCH, Wire},
};

/// How many mails are asked for in one command.
pub(crate) const CHUNK: usize = 250;
/// Without a count of changes: so many of the newest are compared at each
/// look, and all of them after so long, in seconds.
const NEWEST: usize = 1000;
const COMPARE: i64 = 900;
/// The inbox changes most, so it is compared more often than when its
/// numbers say so.
const INBOX: i64 = 60;
/// Where a server has no answer for all folders at once: the others than the
/// first few are asked for so often.
const OTHERS: i64 = 300;
/// So many are looked for by their own ID at a time.
const SOUGHT: usize = 200;
/// A subject with fewer letters says nothing about what belongs together.
const SHORT: usize = 4;
/// And so many things are asked for in one question.
const KEYS: usize = 40;

/// The numbers of a folder, which say whether anything changed in it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Numbers {
    mails: u32,
    next: u32,
    validity: u32,
    unseen: u32,
    change: Option<u64>,
}

/// The headers that join a conversation and name a mail.
const HEADERS: &str = "BODY.PEEK[HEADER.FIELDS (MESSAGE-ID DATE REFERENCES IN-REPLY-TO)]";

/// How this server writes the names of folders.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Names {
    /// What stands before all of the person's own: `INBOX.` at some.
    pub before: String,
    pub between: String,
}

impl Names {
    /// As a person reads it, with `/` between the levels.
    pub fn shown(&self, name: &str) -> String {
        let own = if self.before.is_empty() { name } else { name.strip_prefix(&self.before).unwrap_or(name) };
        if self.between.is_empty() || self.between == "/" { own.to_owned() } else { own.replace(&self.between, "/") }
    }

    pub fn there(&self, shown: &str) -> String {
        let levels: Vec<String> = shown.split('/').map(|l| if self.between.is_empty() || self.between == "/" { l.to_owned() } else { l.replace(&self.between, "-") }).collect();
        format!("{}{}", self.before, levels.join(if self.between.is_empty() { "-" } else { &self.between }))
    }
}

/// A folder's name, as a text: the server writes it in letters of ASCII.
fn named(i: &Item) -> Option<String> {
    let raw = String::from_utf8_lossy(i.bytes()?).into_owned();
    let name = olo_mail::utf7::decode(&raw);
    Some(if name.eq_ignore_ascii_case("INBOX") { "INBOX".into() } else { name })
}

/// A name that can stand in a command as it is.
fn plain(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn seconds() -> i64 {
    clock::now().timestamp().as_second()
}

/// When it came in: `17-Jul-1996 02:44:25 -0700`.
fn moment(s: &str) -> Option<i64> {
    Some(jiff::fmt::strtime::parse("%d-%b-%Y %H:%M:%S %z", s.trim()).ok()?.to_timestamp().ok()?.as_millisecond())
}

impl Imap {
    /// All folders there are, and what each is for.
    pub(crate) fn list_places(&self, w: &mut Wire) -> Result<Vec<Place>, Fault> {
        let read = &Mode::ReadOnly;
        let mut names = Names { before: String::new(), between: "/".into() };
        let mut others: Vec<String> = Vec::new();
        if w.can("NAMESPACE") {
            let said = w.ask(read, &[Part::Words("NAMESPACE")], None, ANSWER)?;
            if let Some(l) = said.lines("NAMESPACE").next() {
                let of =
                    |i: usize| l.get(i).map(Item::list).unwrap_or_default().iter().filter_map(|n| Some((named(n.list().first()?)?, n.list().get(1).and_then(Item::word).unwrap_or("").to_owned())));
                if let Some((before, between)) = of(0).next() {
                    names = Names { before, between };
                }
                others = of(1).chain(of(2)).map(|n| n.0).filter(|n| !n.is_empty()).collect();
            }
        }
        let uses = w.can("SPECIAL-USE") && w.can("LIST-EXTENDED");
        let said = w.ask(read, &[Part::Words(if uses { "LIST \"\" \"*\" RETURN (SPECIAL-USE)" } else { "LIST \"\" \"*\"" })], None, ANSWER)?;
        let mut all: Vec<(String, Vec<String>)> = Vec::new();
        let mut listed = BTreeSet::new();
        for l in said.lines("LIST") {
            let [flags, between, name, ..] = l else { continue };
            let Some(name) = named(name) else { continue };
            listed.insert(name.clone());
            let flags: Vec<String> = flags.list().iter().filter_map(Item::word).map(str::to_owned).collect();
            if name == "INBOX"
                && let Some(b) = between.word()
            {
                names.between = b.to_owned();
            }
            let has = |f: &str| flags.iter().any(|x| x.eq_ignore_ascii_case(f));
            // (All mail and all with a star stand in another folder too.)
            let hidden = ["\\Noselect", "\\NonExistent", "\\All", "\\Flagged", "\\Important"].iter().any(|f| has(f));
            if !hidden && !others.iter().any(|o| name.starts_with(o.as_str())) && !all.iter().any(|a| a.0 == name) {
                all.push((name, flags));
            }
        }
        // What the server says a folder is for comes before what its name
        // suggests, and each role is one folder's.
        let role = |r: olo_mail::Role| match r {
            olo_mail::Role::Inbox => Some(Role::Inbox),
            olo_mail::Role::Sent => Some(Role::Sent),
            olo_mail::Role::Drafts => Some(Role::Drafts),
            olo_mail::Role::Trash => Some(Role::Trash),
            olo_mail::Role::Junk => Some(Role::Spam),
            olo_mail::Role::Archive => Some(Role::Archive),
            _ => None,
        };
        let mut roles: BTreeMap<String, Role> = BTreeMap::new();
        for by_name in [false, true] {
            for (name, flags) in &all {
                let said = name == "INBOX" || olo_mail::Role::said(flags);
                // (Olo reads a name with the first letters taken off itself.)
                let plain = names.shown(name);
                let r = if by_name { (!said).then(|| olo_mail::Role::of(&plain, &[])) } else { said.then(|| olo_mail::Role::of(name, flags)) };
                if let Some(r) = r.and_then(role)
                    && !roles.values().any(|t| *t == r)
                {
                    roles.insert(name.clone(), r);
                }
            }
        }
        let order = |r: &Role| [Role::Inbox, Role::Drafts, Role::Sent, Role::Archive, Role::Spam, Role::Trash].iter().position(|o| o == r).unwrap_or(9);
        let mut places: Vec<Place> = all
            .iter()
            .map(|(name, _)| {
                let shown = names.shown(name);
                let own = OURS.iter().find(|o| o.1 == shown).map_or(Role::Own, |o| o.0);
                Place { id: name.clone(), role: roles.get(name).copied().unwrap_or(own), name: shown, alone: true, shown: Shown::Always, unlisted: false, colour: None }
            })
            .collect();
        places.sort_by_cached_key(|p| (order(&p.role), p.name.to_lowercase()));
        w.between = names.between.clone();
        self.index.write(|s| {
            s.folders(&places.iter().map(|p| p.id.clone()).collect::<Vec<_>>())?;
            s.set_meta("listed", &serde_json::to_string(&listed).unwrap_or_default())?;
            s.set_meta("names", &serde_json::to_string(&names).unwrap_or_default())?;
            s.set_meta("places", &serde_json::to_string(&places).unwrap_or_default())
        })?;
        Ok(places)
    }

    /// The numbers of the folders. Not every server can say them all at once:
    /// then only the first few are asked for each time.
    fn numbers(&self, w: &mut Wire, all: bool) -> Result<BTreeMap<String, Numbers>, Fault> {
        let wanted = if w.can("CONDSTORE") || w.can("QRESYNC") { "MESSAGES UIDNEXT UIDVALIDITY UNSEEN HIGHESTMODSEQ" } else { "MESSAGES UIDNEXT UIDVALIDITY UNSEEN" };
        let mut out = BTreeMap::new();
        let mut learn = |said: &Answer| {
            for l in said.lines("STATUS") {
                let (Some(name), Some(v)) = (l.first().and_then(named), l.get(1)) else { continue };
                let v = v.list();
                let get = |k: &str| v.as_chunks::<2>().0.iter().find(|p| p[0].is(k)).and_then(|p| p[1].number::<u64>());
                let n = |k: &str| get(k).unwrap_or(0) as u32;
                out.insert(name, Numbers { mails: n("MESSAGES"), next: n("UIDNEXT"), validity: n("UIDVALIDITY"), unseen: n("UNSEEN"), change: get("HIGHESTMODSEQ").filter(|c| *c > 0) });
            }
        };
        if w.can("LIST-STATUS") {
            learn(&w.ask(&Mode::ReadOnly, &[Part::Words(&format!("LIST \"\" \"*\" RETURN (STATUS ({wanted}))"))], None, SEARCH)?);
            return Ok(out);
        }
        let now = seconds();
        let before: i64 = self.index.meta("others")?.and_then(|o| o.parse().ok()).unwrap_or(0);
        let all = all || now - before >= OTHERS || before > now;
        let places = self.places_here()?;
        for f in self.index.folders()? {
            let role = places.iter().find(|p| p.id == f.name).map(|p| p.role);
            if !all && f.validity != 0 && matches!(role, None | Some(Role::Own | Role::Spam | Role::Trash)) {
                continue;
            }
            match w.ask(&Mode::ReadOnly, &[Part::Words("STATUS"), Part::Text(&olo_mail::utf7::encode(&f.name)), Part::Words(&format!("({wanted})"))], Some(&f.name), ANSWER) {
                Ok(said) => learn(&said),
                // (One that went away, or that can't be looked into.)
                Err(Fault::Unknown | Fault::Refused(..)) => {}
                Err(f) => return Err(f),
            }
        }
        if all {
            self.index.write(|s| s.set_meta("others", &now.to_string()))?;
        }
        Ok(out)
    }

    /// Looks at every folder whose numbers changed. `begin`: the first time,
    /// when what is there is only counted.
    pub(crate) fn look(&self, w: &mut Wire, all: bool, begin: bool) -> Result<(), Fault> {
        let now = seconds();
        let before: i64 = self.index.meta("looked")?.and_then(|o| o.parse().ok()).unwrap_or(now);
        // (A mail that came in long before the last look isn't new.)
        let since = (before.min(now) - 86400) * 1000;
        // Of the folder that is open on this connection a server may say how
        // it was when it was opened. So that one is always opened again.
        let old = w.open.as_ref().map(|o| o.folder.clone());
        let there = self.numbers(w, all)?;
        for f in self.index.folders()? {
            let Some(n) = there.get(&f.name) else { continue };
            let same = f.validity == n.validity && f.next == n.next && f.mails == n.mails && f.unseen == n.unseen && (n.change.is_none() || f.change == n.change);
            // (Without a count of changes a star comes and goes unseen.)
            let due = n.change.is_none() && now - f.compared >= if f.name == "INBOX" { INBOX } else { COMPARE };
            if f.validity == 0 || !same || due || old.as_ref() == Some(&f.name) {
                self.look_at(w, &f, n, since, begin && f.validity == 0)?;
            }
        }
        self.index.write(|s| s.set_meta("looked", &now.to_string()))
    }

    /// Looks at one folder now, whatever was heard of it.
    pub(crate) fn look_in(&self, w: &mut Wire, name: &str) -> Result<Folder, Fault> {
        let folder = || self.index.folder(name)?.ok_or(Fault::Unknown);
        let f = folder()?;
        let before: i64 = self.index.meta("looked")?.and_then(|o| o.parse().ok()).unwrap_or(seconds());
        self.look_at(w, &f, &Numbers { unseen: f.unseen, ..Numbers::default() }, (before.min(seconds()) - 86400) * 1000, false)?;
        folder()
    }

    fn look_at(&self, w: &mut Wire, f: &Folder, n: &Numbers, since: i64, begin: bool) -> Result<(), Fault> {
        let read = &Mode::ReadOnly;
        let now = seconds();
        let quick = f.change.filter(|_| w.resyncs() && f.validity != 0);
        let (open, said) = match w.enter_since(read, &f.name, true, quick.map(|c| (f.validity, c, ""))) {
            // (Listed, and not to be opened: nothing to see there.)
            Err(Fault::Unknown) => return Ok(()),
            other => other?,
        };
        let validity = open.validity.max(1);
        let mut now_ = Folder { validity, change: open.change, mails: open.mails, unseen: n.unseen, compared: now, ..f.clone() };
        if f.validity != validity {
            // All numbers are other ones: everything in it is looked at again.
            let all = self.ask_numbers(w, "ALL")?;
            now_.next = all.last().map_or(0, |u| u + 1).max(open.next);
            self.index.write(|s| {
                s.empty(f.n)?;
                s.later(f.n, all.iter().copied())?;
                s.looked(&now_)
            })?;
            if !begin {
                for some in all.rchunks(CHUNK) {
                    self.see(w, f.n, some, Seen::Since(since))?;
                }
            }
            return Ok(());
        }
        let ours = self.index.numbers(f.n)?;
        let mut gone: BTreeSet<u32> = BTreeSet::new();
        let mut marks: BTreeMap<u32, Flags> = BTreeMap::new();
        let mut learn = |said: &Answer| marks.extend(said.fetched().filter_map(|m| Some((m.uid()?, Flags::read(&m.flags()?)))));
        if quick.is_some() {
            learn(&said);
            for l in said.lines("VANISHED") {
                let set = l.last().and_then(Item::word).unwrap_or("");
                gone.extend(ours.iter().filter(|u| within(set, **u)));
            }
        } else if let (Some(before), Some(change)) = (f.change, open.change) {
            if before != change && f.next > 1 {
                learn(&w.uid(read, &format!("FETCH 1:{} (UID FLAGS) (CHANGEDSINCE {before})", f.next - 1))?);
            }
        } else {
            let all = now - f.compared >= COMPARE;
            let known = self.index.marks(f.n, (!all).then_some(NEWEST))?;
            if let (Some(a), Some(b)) = (known.keys().next(), known.keys().next_back()) {
                learn(&w.uid(read, &format!("FETCH {a}:{b} (UID FLAGS)"))?);
            }
            if !all {
                now_.compared = if f.name == "INBOX" { now } else { f.compared };
            }
        }
        // (`*` is the last one, also when that isn't new.)
        let new: Vec<u32> = if open.next == 0 || open.next > f.next { self.ask_numbers(w, &format!("UID {}:*", f.next))?.into_iter().filter(|u| *u >= f.next).collect() } else { Vec::new() };
        let count = ours.iter().filter(|u| !gone.contains(u)).count() + new.iter().filter(|u| !ours.contains(u)).count();
        let mut more = BTreeSet::new();
        if count != open.mails as usize {
            let all: BTreeSet<u32> = self.ask_numbers(w, "ALL")?.into_iter().collect();
            gone.extend(ours.difference(&all));
            more = all.iter().filter(|u| **u < f.next && !ours.contains(u)).copied().collect();
        }
        now_.next = new.last().map_or(0, |u| u + 1).max(open.next).max(f.next);
        // Those that came in first: a mail that moved within one look is
        // never nowhere.
        for some in new.chunks(CHUNK) {
            self.see(w, f.n, some, Seen::Since(since))?;
        }
        self.index.write(|s| {
            for (u, m) in &marks {
                s.mark(f.n, *u, *m)?;
            }
            for u in &gone {
                s.away(f.n, *u)?;
            }
            s.later(f.n, more)?;
            s.looked(&now_)
        })
    }

    /// Reads what names these mails, in the folder that is open, and writes
    /// it down.
    pub(crate) fn see(&self, w: &mut Wire, folder: i64, uids: &[u32], seen: Seen) -> Result<(), Fault> {
        if uids.is_empty() {
            return Ok(());
        }
        let own = self.own_names()?;
        // (The newer form of the same comes in one piece, and a server that
        // has only that one refuses the older.)
        let ids = match own {
            true => "",
            false if w.can("OBJECTID") => " EMAILID THREADID",
            false => " OBJECTID",
        };
        let said = w.uid(&Mode::ReadOnly, &format!("FETCH {} (UID FLAGS INTERNALDATE RFC822.SIZE{ids} {HEADERS})", set(uids)))?;
        let rows: Vec<Row> = said.fetched().filter_map(|m| row(&m)).filter(|r| uids.contains(&r.uid)).collect();
        // (Some servers name mails and not conversations.)
        let joined_here = !own && rows.iter().any(|r| r.thread.is_none()) && self.index.meta("threads")?.is_none();
        self.index.write(|s| {
            if joined_here {
                s.set_meta("threads", "ours")?;
            }
            for r in &rows {
                s.place(folder, r, seen)?;
            }
            // (Whatever wasn't in the answer is gone already.)
            for u in uids.iter().filter(|u| !rows.iter().any(|r| r.uid == **u)) {
                s.away(folder, *u)?;
            }
            Ok(())
        })
    }

    /// The numbers of the mails that a question is about, in order.
    pub(crate) fn ask_numbers(&self, w: &mut Wire, question: &str) -> Result<Vec<u32>, Fault> {
        found(&w.ask(&Mode::ReadOnly, &[Part::Words(&format!("UID SEARCH {question}"))], None, SEARCH)?)
    }

    /// Opens a folder to read in it, unless it is open. The numbers that we
    /// know have to be this folder's.
    pub(crate) fn enter(&self, w: &mut Wire, f: &Folder, uids: &[u32]) -> Result<(), Fault> {
        let fits = |o: &Open| o.folder == f.name && o.validity.max(1) == f.validity && uids.iter().all(|u| *u < o.next);
        if w.open.as_ref().is_some_and(fits) {
            return Ok(());
        }
        let open = w.enter(&Mode::ReadOnly, &f.name, true)?;
        if open.validity.max(1) != f.validity { Err(Fault::Server(503)) } else { Ok(()) }
    }

    /// Looks at some more of the mails that nobody looked at. False: none is
    /// left.
    pub(crate) fn build(&self, w: &mut Wire, asked: bool, most: usize) -> Result<bool, Fault> {
        let mut left = most;
        while left > 0 {
            let Some((f, uids)) = self.index.todo(asked, left.min(CHUNK))? else { return Ok(false) };
            match self.enter(w, &f, &uids) {
                Ok(()) => self.see(w, f.n, &uids, Seen::Before)?,
                // The folder is another one now: a look finds out.
                Err(Fault::Unknown | Fault::Server(503)) => {
                    self.index.write(|s| {
                        for u in &uids {
                            s.away(f.n, *u)?;
                        }
                        Ok(())
                    })?;
                }
                Err(e) => return Err(e),
            }
            left -= uids.len();
        }
        Ok(self.index.todo(asked, 1)?.is_some())
    }

    /// Whether this server finds mail by any header. Some file only those that
    /// people look for, and then say that there is nothing. So it is asked
    /// for a mail that is there.
    pub(crate) fn finds_headers(&self, w: &mut Wire) -> Result<bool, Fault> {
        if let Some(yes) = self.headers.get() {
            return Ok(*yes);
        }
        let Some((name, uid, id)) = self.index.sample()? else { return Ok(true) };
        let Some(f) = self.index.folder(&name)? else { return Ok(true) };
        match self.enter(w, &f, &[uid]) {
            Err(Fault::Unknown | Fault::Server(503)) => return Ok(true),
            other => other?,
        }
        let said = w.ask(&Mode::ReadOnly, &[Part::Words(&format!("UID SEARCH UID {uid} HEADER Message-ID")), Part::Text(&id)], None, SEARCH)?;
        let yes = found(&said)?.contains(&uid);
        if !yes {
            tracing::info!("this server doesn't look for headers");
        }
        Ok(*self.headers.get_or_init(|| yes))
    }

    /// Asks for mails among those that nobody looked at yet, one question for
    /// each folder, and looks at what is found. True: some came.
    fn find(&self, w: &mut Wire, keys: &[(String, Option<String>)]) -> Result<bool, Fault> {
        let mut any = false;
        for name in self.index.unfinished()? {
            let Some(f) = self.index.folder(&name)? else { continue };
            for some in keys.chunks(KEYS) {
                match self.enter(w, &f, &[]) {
                    Err(Fault::Unknown | Fault::Server(503)) => break,
                    other => other?,
                }
                let ascii = some.iter().all(|k| k.1.as_ref().is_none_or(|t| t.is_ascii()));
                let mut parts = vec![Part::Words(if ascii { "UID SEARCH" } else { "UID SEARCH CHARSET UTF-8" })];
                for (i, (words, text)) in some.iter().enumerate() {
                    if i + 1 < some.len() {
                        parts.push(Part::Words("OR"));
                    }
                    parts.push(Part::Words(words));
                    parts.extend(text.as_deref().map(Part::Text));
                }
                let mut new = self.index.unread_of(f.n, &found(&w.ask(&Mode::ReadOnly, &parts, None, SEARCH)?)?)?;
                new.drain(..new.len().saturating_sub(NEWEST));
                any |= !new.is_empty();
                new.chunks(CHUNK).try_for_each(|c| self.see(w, f.n, c, Seen::Before))?;
            }
        }
        Ok(any)
    }

    /// Looks for the other mails of these conversations, among those that
    /// nobody looked at yet. True: some came.
    pub(crate) fn rest_of(&self, threads: &[String], here: &[Got]) -> Result<bool, Fault> {
        if self.index.unfinished()?.is_empty() {
            return Ok(false);
        }
        let theirs = !self.own_names()? && self.index.meta("threads")?.is_none();
        let mut keys: Vec<(String, Option<String>)> = Vec::new();
        let mut about = BTreeSet::new();
        if theirs {
            keys.extend(threads.iter().filter(|t| plain(t)).map(|t| (format!("THREADID {t}"), None)));
        } else {
            // By the first mail, which all others name, or by the one that
            // they answer: some programs write only that.
            let (mut roots, mut own, mut before) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
            for g in here {
                let Got::Here(m) = g else { continue };
                let Raw::Head(h) = &m.raw else { continue };
                let h = Head::read(h);
                roots.extend([h.references.first().unwrap_or(&h.in_reply_to), &h.message_id].into_iter().find(|r| !r.is_empty()).cloned());
                own.extend(Some(h.message_id).filter(|r| !r.is_empty()));
                before.extend(h.references.into_iter().chain([h.in_reply_to]).filter(|r| !r.is_empty()));
                about.insert(bare(&h.subject).to_owned());
            }
            for (name, all) in [("References", &roots), ("In-Reply-To", &own), ("Message-ID", &before)] {
                for id in all.iter().filter(|i| i.len() < 900) {
                    if name != "Message-ID" || !self.index.has_message(id)? {
                        keys.push((format!("HEADER {name}"), Some(id.clone())));
                    }
                }
            }
        }
        if keys.is_empty() {
            return Ok(false);
        }
        self.pool.read(None, |w| {
            if theirs || self.finds_headers(w)? {
                return self.find(w, &keys);
            }
            // Every server knows subjects. What only has the same one is
            // looked at a little sooner than it would be, and that's all.
            let subjects: Vec<_> = about.iter().filter(|s| s.chars().count() >= SHORT && s.len() < 900).map(|s| ("SUBJECT".to_owned(), Some(s.clone()))).collect();
            self.find(w, &subjects)
        })
    }

    /// Finds out what became of mails that are gone from where they were.
    pub(crate) fn settle(&self, w: &mut Wire) -> Result<(), Fault> {
        if self.index.lost()?.is_empty() {
            return Ok(());
        }
        // Somebody may be moving them this very moment.
        self.look(w, true, false)?;
        let lost = self.index.lost()?;
        if lost.is_empty() {
            return Ok(());
        }
        let mut gone: Vec<String> = Vec::new();
        if self.index.unfinished()?.is_empty() {
            gone.extend(lost.into_iter().map(|l| l.0));
        } else {
            // One can have a copy among those that nobody looked at. Who can't
            // be asked for waits until all are looked at.
            let theirs = !self.own_names()?;
            let headers = !theirs && self.finds_headers(w)?;
            let mut keys = Vec::new();
            for (id, own) in lost.into_iter().filter(|l| if theirs { plain(&l.0) } else { headers && !l.1.is_empty() && l.1.len() < 900 }).take(SOUGHT) {
                keys.push(if theirs { (format!("EMAILID {id}"), None) } else { ("HEADER Message-ID".to_owned(), Some(own)) });
                gone.push(id);
            }
            self.find(w, &keys)?;
        }
        // They can be in a folder that the engine hasn't heard of. It reads
        // the list again in a while, and then they are found.
        let said = w.ask(&Mode::ReadOnly, &[Part::Words("LIST \"\" \"*\"")], None, ANSWER)?;
        let listed: BTreeSet<String> = self.index.meta("listed")?.and_then(|l| serde_json::from_str(&l).ok()).unwrap_or_default();
        if said.lines("LIST").filter_map(|l| named(l.get(2)?)).any(|n| !listed.contains(&n)) {
            return Ok(());
        }
        self.index.write(|s| s.gone(&gone))
    }

    /// How folders are named here, as the last list had it.
    pub(crate) fn names_here(&self) -> Result<Names, Fault> {
        Ok(self.index.meta("names")?.and_then(|n| serde_json::from_str(&n).ok()).unwrap_or(Names { before: String::new(), between: "/".into() }))
    }

    pub(crate) fn places_here(&self) -> Result<Vec<Place>, Fault> {
        Ok(self.index.meta("places")?.and_then(|n| serde_json::from_str(&n).ok()).unwrap_or_default())
    }

    /// Whether mails are named here, because the server has no names.
    pub(crate) fn own_names(&self) -> Result<bool, Fault> {
        Ok(self.index.meta("ids")?.is_none_or(|i| i != "theirs"))
    }
}

/// The numbers in the answer to a search, in its old form or the new one.
pub(crate) fn found(said: &Answer) -> Result<Vec<u32>, Fault> {
    let mut out: Vec<u32> = said.lines("SEARCH").flatten().filter_map(Item::number).collect();
    for l in said.lines("ESEARCH") {
        if let Some(at) = l.iter().position(|i| i.is("ALL")) {
            let set = l.get(at + 1).and_then(Item::word).unwrap_or("");
            out.extend(numbers(set, 10_000_000).ok_or_else(|| Fault::Unreachable("an answer that can't be read".into()))?);
        }
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

fn row(m: &Fetched) -> Option<Row> {
    let raw = m.body().unwrap_or_default();
    let head = Head::read(raw);
    let one = |name: &str| {
        let old = m.get(name).and_then(|i| i.list().first());
        let new = || m.get("OBJECTID")?.list().as_chunks::<2>().0.iter().find(|p| p[0].is(name)).map(|p| &p[1]);
        old.or_else(new).and_then(Item::word).filter(|w| !w.is_empty()).map(str::to_owned)
    };
    let mut before = head.references.clone();
    if !head.in_reply_to.is_empty() && !before.contains(&head.in_reply_to) {
        before.push(head.in_reply_to.clone());
    }
    before.retain(|b| *b != head.message_id);
    let date = String::from_utf8_lossy(raw).lines().find(|l| l.get(..5).is_some_and(|d| d.eq_ignore_ascii_case("date:"))).map(|l| l[5..].trim().to_owned()).unwrap_or_default();
    let at = m.get("INTERNALDATE").and_then(Item::word).and_then(moment).or(head.date.map(|d| d * 1000)).unwrap_or(0);
    Some(Row { uid: m.uid()?, flags: Flags::read(&m.flags()?), at, size: m.get("RFC822.SIZE")?.number()?, id: one("EMAILID"), thread: one("THREADID"), message_id: head.message_id, date, before })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_folders() {
        let n = Names { before: "INBOX.".into(), between: ".".into() };
        assert_eq!((n.shown("INBOX.Clients.Museum"), n.shown("INBOX"), n.shown("Other")), ("Clients/Museum".into(), "INBOX".into(), "Other".into()));
        assert_eq!((n.there("Mailroom/Set Aside"), n.there("v1.2")), ("INBOX.Mailroom.Set Aside".into(), "INBOX.v1-2".into()));
        let n = Names { before: String::new(), between: "/".into() };
        assert_eq!((n.shown("a/b.c"), n.there("a/b.c")), ("a/b.c".into(), "a/b.c".into()));
    }

    #[test]
    fn when_it_came_in() {
        assert_eq!(moment("17-Jul-1996 02:44:25 -0700"), Some(837596665000));
        assert_eq!((moment(" 7-Jan-2027 14:00:00 +0100"), moment("soon")), (Some(1799326800000), None));
    }
}
