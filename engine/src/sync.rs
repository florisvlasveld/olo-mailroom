//! One round for one account: send what waits, ask what changed, fetch
//! what is new. And what a window asks for in between: a message that isn't
//! here yet, a file, mail that is older than the copy.

use std::collections::{BTreeSet, HashMap, HashSet};

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::{
    list::Entry,
    model::Role,
    provider::{Cursor, Event, Fault, How, Mark, Provider, Which},
    queue::Going,
    search::Query,
    store::{Kept, LOCAL, Result as Kept_, Store, TO_MAKE, Trouble},
};

/// Files in a message larger than this stay at the provider until someone
/// opens them.
pub const LARGE: u64 = 1 << 20;
/// The most conversations that a search finds here.
pub const FOUND: usize = 300;
/// A question at the provider looks at so many pages, until it has a few
/// conversations that aren't here.
const PAGES: usize = 10;
const FEW: usize = 4;
/// How long the list of places is good, in seconds.
const PLACES: i64 = 300;

/// Why a round didn't reach its end.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    There(Fault),
    Here(Trouble),
}

impl From<Fault> for Failure {
    fn from(f: Fault) -> Failure {
        Failure::There(f)
    }
}

impl From<Trouble> for Failure {
    fn from(t: Trouble) -> Failure {
        Failure::Here(t)
    }
}

impl From<rusqlite::Error> for Failure {
    fn from(t: rusqlite::Error) -> Failure {
        Failure::Here(t.into())
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::There(e) => e.fmt(f),
            Failure::Here(e) => e.fmt(f),
        }
    }
}

/// What is wrong with an account, for the foot of the window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Why {
    #[default]
    Fine,
    Offline,
    /// A fault on their side, or asked too often.
    Later,
    SignIn,
    Off,
    NotAllowed,
    Other,
    /// These two are about one program ([`Fault::is_ours`]). Only its own
    /// windows say so, and they are never in the copy.
    NoKeyring,
    Locked,
}

/// How the last round of an account went. It is in the copy, where every
/// program of ours sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    /// When a round last reached its end, in seconds.
    pub synced: i64,
    #[serde(default)]
    pub why: Why,
    /// Their words, or which project it is about.
    #[serde(default)]
    pub words: String,
    /// Not to be asked before this moment, and how often it went wrong.
    #[serde(default)]
    pub until: i64,
    #[serde(default)]
    pub tries: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    /// Another program was at it, or it isn't time yet.
    pub skipped: bool,
    pub new: usize,
    pub sent: usize,
    pub refused: usize,
}

impl Store {
    pub fn state(&self) -> Kept_<State> {
        Ok(self.meta("state")?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
    }

    fn set_state(&self, s: &State) -> Kept_<()> {
        let old = self.state()?;
        self.set_meta("state", serde_json::to_string(s).ok().as_deref())?;
        // (Only the time changes with every round, and nobody waits for it.)
        if (old.why, &old.words) != (s.why, &s.words) || old.synced == 0 {
            std::fs::write(self.marker(), b"")?;
        }
        Ok(())
    }

    /// The moment from which all mail is here whole, in seconds. None: not
    /// yet at all. 0: everything.
    pub fn complete_since(&self) -> Kept_<Option<i64>> {
        Ok(self.meta("since")?.and_then(|v| v.parse().ok()))
    }
}

/// One round. `thorough`: someone asked for it, so it doesn't wait and reads
/// the places too.
pub fn round(store: &Store, api: &dyn Provider, now: i64, thorough: bool, stop: &dyn Fn() -> bool) -> Result<Report, Failure> {
    let Some(_turn) = store.lock("sync")? else { return Ok(Report { skipped: true, ..Report::default() }) };
    held_round(store, api, now, thorough, stop)
}

/// The same, for whoever has the lock.
pub(crate) fn held_round(store: &Store, api: &dyn Provider, now: i64, thorough: bool, stop: &dyn Fn() -> bool) -> Result<Report, Failure> {
    let state = store.state()?;
    if state.until > now && !thorough {
        return Ok(Report { skipped: true, ..Report::default() });
    }
    let out = steps(store, api, now, thorough, stop);
    let next = match &out {
        Ok(_) => State { synced: now, ..State::default() },
        Err(Failure::There(Fault::Stopped)) | Err(Failure::Here(_)) => state,
        // (Another program may get in, and the next round is as much its own.)
        Err(Failure::There(f)) if f.is_ours() => state,
        Err(Failure::There(f)) => {
            // Twice as long each time, up to a quarter of an hour. Without
            // a connection nothing is asked for: the window and the service
            // hear when it is back.
            let tries = state.tries + 1;
            let wait = match f {
                Fault::Wait(Some(s)) => (*s).clamp(1, 3600),
                Fault::SignIn | Fault::Off(_) | Fault::NotAllowed => 60,
                _ => (5 << tries.min(7)).min(900),
            };
            let (why, words) = match f {
                Fault::Unreachable(e) => (Why::Offline, e.clone()),
                Fault::Server(_) | Fault::Wait(_) => (Why::Later, String::new()),
                Fault::SignIn => (Why::SignIn, String::new()),
                Fault::Off(p) => (Why::Off, p.clone()),
                Fault::NotAllowed => (Why::NotAllowed, String::new()),
                f => (Why::Other, f.to_string()),
            };
            State { synced: state.synced, why, words, until: now + wait, tries }
        }
    };
    store.set_state(&next)?;
    out
}

fn steps(store: &Store, api: &dyn Provider, now: i64, thorough: bool, stop: &dyn Fn() -> bool) -> Result<Report, Failure> {
    let mut report = Report::default();
    let read = store.meta("places-read")?.and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
    if thorough || now - read >= PLACES || read > now {
        store.keep_places(&api.places()?)?;
        store.set_meta("places-read", Some(&now.to_string()))?;
    }
    send(store, api, &mut report, stop)?;
    let Some(cursor) = store.meta("cursor")? else {
        // The cursor before anything else: what changes while the copy is
        // being filled is heard of afterwards.
        let hello = api.hello()?;
        store.set_meta("cursor", Some(&hello.cursor.0))?;
        return Ok(report);
    };
    let changes = match api.changes(&Cursor(cursor)) {
        Err(Fault::Expired) => {
            recover(store, api, now, stop)?;
            return Ok(report);
        }
        other => other?,
    };
    if stop() {
        return Err(Fault::Stopped.into());
    }
    let mut new: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    let (mut coming, mut here) = (Vec::new(), Vec::new());
    let inbox = store.places()?.role(Role::Inbox).map(|p| p.1.id.clone());
    for e in &changes.events {
        match e {
            Event::New { id, .. } if seen.insert(id.clone()) => new.push(id.clone()),
            Event::Changed { id, change, .. } => coming.push((id.clone(), change)),
            Event::Here { id, at, .. } if store.complete_since()?.is_none_or(|c| at / 1000 >= c) => here.push(id.clone()),
            _ => {}
        }
    }
    // Old mail that isn't here and gets a star, or goes to the inbox again,
    // belongs in the copy from then on.
    let shows = |m: &Mark| m.starred == Some(true) || m.add.iter().any(|a| Some(a) == inbox.as_ref());
    let ids: Vec<String> = coming.iter().filter(|c| shows(c.1)).map(|c| c.0.clone()).chain(here).filter(|id| !seen.contains(id)).collect::<HashSet<_>>().into_iter().collect();
    let old = store.missing(&ids, Kept::Head)?;
    let came = new.clone();
    let new = store.missing(&new, Kept::Slim)?;
    // Their headers first: they say how large each is. (What is stored here
    // before the cursor is read once more if this stops halfway.)
    for (some, fresh) in [(&new, true), (&old, false)] {
        for some in some.chunks(50) {
            if stop() {
                return Err(Fault::Stopped.into());
            }
            store.keep(&api.fetch(some, How::Head)?)?;
            if fresh {
                report.new += some.len();
            }
        }
    }
    // The newest whole at once; after a long absence the rest follows with
    // the filling.
    let (first, rest) = new.split_at(new.len().saturating_sub(40));
    want(store, first)?;
    whole(store, api, rest, stop)?;
    // (Of many that were put there at once the text follows too.)
    let (soon, rest) = old.split_at(old.len().min(100));
    whole(store, api, soon, stop)?;
    want(store, rest)?;
    let strangers = crate::strangers::among(store, api, &came)?;
    let may = api.can().change;
    store.write(|w| {
        for e in &changes.events {
            match e {
                Event::Changed { id, thread, change } => {
                    w.joins(id, thread)?;
                    w.said(id, change)?;
                }
                Event::Gone { id } => w.gone(id)?,
                Event::Here { .. } => {}
                // (Whoever fetched it: the filling or a search may have been
                // first.)
                Event::New { id, .. } => _ = w.t.execute("INSERT OR IGNORE INTO arrivals(message, at) SELECT n, ?2 FROM messages WHERE id=?1", params![id, now])?,
            }
        }
        w.meet_strangers(&strangers, now)?;
        for id in came.iter().filter(|_| may) {
            w.arrives(id, now)?;
        }
        w.t.execute("INSERT INTO meta VALUES('cursor', ?1) ON CONFLICT DO UPDATE SET value=?1", [&changes.cursor.0])?;
        Ok(())
    })?;
    Ok(report)
}

/// Puts messages before all others that the filling fetches.
fn want(store: &Store, ids: &[String]) -> Kept_<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let db = store.db.lock().unwrap();
    let first: i64 = db.query_row("SELECT coalesce(min(position), 0) FROM wanted", [], |r| r.get(0))?;
    for (i, id) in ids.iter().rev().enumerate() {
        db.execute("INSERT INTO wanted VALUES(?1, 2, ?2) ON CONFLICT DO UPDATE SET how=2, position=?2", params![id, first - ids.len() as i64 + i as i64])?;
    }
    Ok(())
}

/// Fetches messages whole, those with large files without them.
pub fn whole(store: &Store, api: &dyn Provider, ids: &[String], stop: &dyn Fn() -> bool) -> Result<(), Failure> {
    let ids = store.missing(ids, Kept::Slim)?;
    let sizes: HashMap<String, u64> = {
        let db = store.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT size FROM messages WHERE id=?1")?;
        ids.iter().filter_map(|id| Some((id.clone(), s.query_row([id], |r| r.get::<_, i64>(0)).ok()? as u64))).collect()
    };
    let (large, small): (Vec<String>, Vec<String>) = ids.into_iter().partition(|id| sizes.get(id).is_some_and(|s| *s > LARGE));
    for (some, how) in [(small, How::Whole), (large, How::Slim)] {
        for some in some.chunks(10) {
            if stop() {
                return Err(Fault::Stopped.into());
            }
            store.keep(&api.fetch(some, how)?)?;
        }
    }
    Ok(())
}

/// Everything of a conversation, also what is older than the copy.
pub fn conversation(store: &Store, api: &dyn Provider, thread: i64) -> Result<(), Failure> {
    let here = store.conversation(thread)?;
    let asked: bool = store.db.lock().unwrap().query_row("SELECT asked FROM threads WHERE n=?1", [thread], |r| r.get(0)).unwrap_or(true);
    // Its oldest message here is an answer, so there was something before.
    if !asked
        && here.first().is_some_and(|l| l.is(crate::model::flag::ANSWER))
        && let Some(id) = store.thread_id(thread)?
    {
        store.keep(&api.conversation(&id)?)?;
        store.db.lock().unwrap().execute("UPDATE threads SET asked=1 WHERE n=?1", [thread])?;
    }
    let ids: Vec<String> = store.conversation(thread)?.into_iter().filter(|l| l.kept == Kept::Head).map(|l| l.id).collect();
    whole(store, api, &ids, &|| false)
}

/// A conversation by the provider's name for it, fetched when it isn't here.
pub fn by_id(store: &Store, api: &dyn Provider, id: &str) -> Result<Option<i64>, Failure> {
    if let Some(n) = store.thread(id)? {
        return Ok(Some(n));
    }
    match api.conversation(id) {
        Ok(all) => store.keep(&all)?,
        Err(Fault::Unknown) => return Ok(None),
        Err(f) => return Err(f.into()),
    }
    Ok(store.thread(id)?)
}

/// Mail that the provider finds: the conversations of one page, and where
/// the next one begins. Its headers go into the copy.
pub fn search(store: &Store, api: &dyn Provider, q: &Query, page: Option<&str>) -> Result<(Vec<i64>, Option<String>), Failure> {
    page_of(store, api, q, page, &BTreeSet::new())
}

fn page_of(store: &Store, api: &dyn Provider, q: &Query, page: Option<&str>, known: &BTreeSet<i64>) -> Result<(Vec<i64>, Option<String>), Failure> {
    let found = api.search(q, page, &|id| store.thread(id).ok().flatten().is_some_and(|n| known.contains(&n)))?;
    store.keep(&found.messages)?;
    let mut threads = Vec::new();
    for id in &found.threads {
        threads.extend(store.thread(id)?);
    }
    Ok((threads, found.next))
}

/// What a search finds here: the conversations from the time that is here
/// whole, and those from before it, which are here by chance.
pub fn search_here(store: &Store, q: &Query) -> Kept_<(Vec<Entry>, Vec<Entry>)> {
    // (What only the provider can answer isn't found here at all.)
    if q.is_empty() || !q.there().is_empty() {
        return Ok(Default::default());
    }
    let since = store.complete_since()?.unwrap_or(i64::MIN);
    Ok(store.find(q, FOUND)?.into_iter().partition(|e| e.at / 1000 >= since))
}

/// What the provider finds besides what is here. The newest comes first, so
/// a whole page can be here already: then it looks at the next ones.
pub fn search_beyond(store: &Store, api: &dyn Provider, q: &Query, page: Option<&str>) -> Result<(Vec<i64>, Option<String>), Failure> {
    let here: BTreeSet<i64> = search_here(store, q)?.0.into_iter().map(|e| e.thread).collect();
    let (mut out, mut page) = (Vec::new(), page.map(str::to_owned));
    for _ in 0..PAGES {
        let (some, next) = page_of(store, api, q, page.as_deref(), &here)?;
        out.extend(some.into_iter().filter(|t| !here.contains(t)));
        page = next;
        if page.is_none() || out.len() >= FEW {
            break;
        }
    }
    Ok((out, page))
}

/// A change as the provider can read it. A place of ours that it doesn't
/// have yet is made first, when something is to go there.
fn named(store: &Store, api: &dyn Provider, g: &mut Going) -> Result<(), Failure> {
    let waits = |id: &String| id.starts_with(TO_MAKE);
    if !g.mark.add.iter().chain(&g.mark.remove).any(waits) {
        return Ok(());
    }
    for id in g.mark.add.clone().iter().filter(|id| waits(id)) {
        let known = |store: &Store| Ok::<_, Failure>(store.places()?.number(id).and_then(|n| store.places().ok()?.get(n).cloned()).filter(|p| !waits(&p.id)));
        if known(store)?.is_none() {
            let name = &id[TO_MAKE.len()..];
            match api.make_place(name) {
                Ok(p) => store.made(name, &p)?,
                // It is there: made on another computer a moment ago.
                Err(f @ Fault::Refused(..)) => {
                    store.keep_places(&api.places()?)?;
                    if known(store)?.is_none() {
                        return Err(f.into());
                    }
                }
                Err(f) => return Err(f.into()),
            }
        }
    }
    let places = store.places()?;
    let there = |id: &String| if waits(id) { places.number(id).and_then(|n| places.get(n)).map(|p| p.id.clone()).filter(|id| !waits(id)) } else { Some(id.clone()) };
    g.mark.add = g.mark.add.iter().filter_map(there).collect();
    g.mark.remove = g.mark.remove.iter().filter_map(there).collect();
    Ok(())
}

fn send(store: &Store, api: &dyn Provider, report: &mut Report, stop: &dyn Fn() -> bool) -> Result<(), Failure> {
    let mut last = 0;
    while let Some(mut g) = store.next_change(last)? {
        if stop() {
            return Err(Fault::Stopped.into());
        }
        last = g.n;
        match named(store, api, &mut g) {
            Err(Failure::There(f @ (Fault::Refused(..) | Fault::Guarded(_) | Fault::Unknown))) => {
                settle(store, &g, Some(f.to_string()), report)?;
                continue;
            }
            other => other?,
        }
        if g.mark.is_empty() {
            settle(store, &g, None, report)?;
            continue;
        }
        match api.apply(&g.ids, &g.mark) {
            Ok(()) => {
                store.arrived(&g)?;
                report.sent += 1;
            }
            // One of them may be gone, which is no reason to refuse the rest.
            Err(Fault::Unknown | Fault::Refused(..)) if g.ids.len() > 1 => {
                let mut refused = None;
                for id in &g.ids {
                    match api.apply(std::slice::from_ref(id), &g.mark) {
                        Ok(()) => {}
                        Err(Fault::Unknown) => gone(store, api, id)?,
                        Err(f @ (Fault::Refused(..) | Fault::Guarded(_))) => refused = Some(f.to_string()),
                        Err(f) => return Err(f.into()),
                    }
                }
                settle(store, &g, refused, report)?;
            }
            Err(Fault::Unknown) => {
                for id in &g.ids {
                    gone(store, api, id)?;
                }
                settle(store, &g, None, report)?;
            }
            Err(f @ (Fault::Refused(..) | Fault::Guarded(_))) => settle(store, &g, Some(f.to_string()), report)?,
            Err(f) => return Err(f.into()),
        }
    }
    Ok(())
}

fn settle(store: &Store, g: &crate::queue::Going, refused: Option<String>, report: &mut Report) -> Kept_<()> {
    match refused {
        Some(why) => {
            report.refused += 1;
            store.refuse(g.n, &why)
        }
        None => {
            report.sent += 1;
            store.arrived(g)
        }
    }
}

/// Asks whether they still have a message. Only when they say no does it go.
fn gone(store: &Store, api: &dyn Provider, id: &str) -> Result<(), Failure> {
    let got = api.fetch(std::slice::from_ref(&id.to_owned()), How::State)?;
    Ok(store.keep(&got)?)
}

/// The cursor was too old. All IDs are read again, beside the copy, and
/// where each message is. Each that they left out is asked about by itself.
fn recover(store: &Store, api: &dyn Provider, now: i64, stop: &dyn Fn() -> bool) -> Result<(), Failure> {
    let hello = api.hello()?;
    store.keep_places(&api.places()?)?;
    let places = store.places()?;
    let oldest: i64 = store.db.lock().unwrap().query_row("SELECT coalesce(min(at), 0) FROM messages", [], |r| r.get(0))?;
    let since = (oldest > 0).then(|| oldest / 1000 - 86400);
    let list = |which: Which| -> Result<Vec<(String, String)>, Failure> {
        let (mut out, mut page) = (Vec::new(), None);
        loop {
            if stop() {
                return Err(Fault::Stopped.into());
            }
            let p = api.list(&which, page.as_deref())?;
            out.extend(p.ids);
            page = p.next;
            if page.is_none() {
                return Ok(out);
            }
        }
    };
    let everywhere = Which { since, everywhere: true, ..Which::default() };
    let all: HashMap<String, String> = list(everywhere.clone())?.into_iter().collect();
    let unread: HashSet<String> = list(Which { unread: true, ..everywhere.clone() })?.into_iter().map(|i| i.0).collect();
    let starred: HashSet<String> = list(Which { starred: true, ..everywhere.clone() })?.into_iter().map(|i| i.0).collect();
    let mut at: HashMap<String, Vec<String>> = HashMap::new();
    for (_, p) in places.all.iter().filter(|p| !p.1.id.starts_with(TO_MAKE)) {
        for (id, _) in list(Which { place: Some(p.id.clone()), ..everywhere.clone() })? {
            at.entry(id).or_default().push(p.id.clone());
        }
    }
    let here: Vec<(String, String, i64)> = {
        let db = store.db.lock().unwrap();
        let mut s = db.prepare(&format!("SELECT id, said, said_flags FROM messages WHERE id NOT LIKE '{LOCAL}%'"))?;
        s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>().map_err(Trouble::from)?
    };
    let known: HashSet<&String> = here.iter().map(|h| &h.0).collect();
    let missing: Vec<String> = here.iter().filter(|h| !all.contains_key(&h.0)).map(|h| h.0.clone()).collect();
    // What is new since the last round, and nothing older than the copy.
    let complete = store.complete_since()?;
    let new: Vec<String> = if complete.is_some() { all.keys().filter(|id| !known.contains(id)).cloned().collect() } else { Vec::new() };
    for some in missing.chunks(50) {
        if stop() {
            return Err(Fault::Stopped.into());
        }
        // (Whoever is still there comes back with where it is.)
        store.keep(&api.fetch(some, How::State)?)?;
    }
    for some in new.chunks(50) {
        if stop() {
            return Err(Fault::Stopped.into());
        }
        store.keep(&api.fetch(some, How::Head)?)?;
    }
    want(store, &new)?;
    let (strangers, may) = (crate::strangers::among(store, api, &new)?, api.can().change);
    let empty = Vec::new();
    store.write(|w| {
        for (id, said, flags) in &here {
            let Some(thread) = all.get(id) else { continue };
            w.joins(id, thread)?;
            let had: Vec<String> = crate::store::numbers(said).into_iter().filter_map(|n| places.get(n)).map(|p| p.id.clone()).collect();
            let has = at.get(id).unwrap_or(&empty);
            let marks = |bit: i64, now: bool| (now != (flags & bit != 0)).then_some(now);
            let mark = Mark {
                add: has.iter().filter(|p| !had.contains(p)).cloned().collect(),
                remove: had.iter().filter(|p| !has.contains(p)).cloned().collect(),
                unread: marks(crate::model::flag::UNREAD, unread.contains(id)),
                starred: marks(crate::model::flag::STARRED, starred.contains(id)),
            };
            if !mark.is_empty() {
                w.said(id, &mark)?;
            }
        }
        w.meet_strangers(&strangers, now)?;
        for id in new.iter().filter(|_| may) {
            w.arrives(id, now)?;
        }
        w.t.execute("INSERT INTO meta VALUES('cursor', ?1) ON CONFLICT DO UPDATE SET value=?1", [&hello.cursor.0])?;
        Ok(())
    })?;
    Ok(())
}

/// A file that stayed at the provider: from this computer when it was
/// fetched before.
pub fn file(store: &Store, api: &dyn Provider, message: &str, part: &str) -> Result<Vec<u8>, Failure> {
    let path = store.file_path(message, part);
    if let Ok(b) = std::fs::read(&path) {
        return Ok(b);
    }
    let bytes = api.file(message, part)?;
    store.keep_file(message, part, &bytes)?;
    Ok(bytes)
}
