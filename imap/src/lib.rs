//! Mail on any server that speaks IMAP. The engine asks through
//! [`mailroom_engine::Provider`]; here that becomes commands to the server,
//! past a guard that looks at each. What the server can't say, the index
//! beside the copy knows: a lasting name for every mail, its conversation,
//! and what happened since.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::Path,
    sync::OnceLock,
};

use mailroom_engine::{
    clock,
    guard::{Mode, Modes},
    model::{Place, Role, Shown},
    provider::{Alias, Can, Changes, Cursor, Fault, Found, Got, Hello, How, Mark, Message, Page, Provider, Raw, There, Went, Which},
    search::{Node, Query, Term},
};
use olo_sync::Mutex;

mod guard;
mod index;
mod look;
mod olo;
mod pool;
mod post;
mod said;
mod slim;
pub mod standin;
mod wire;
mod words;

use index::{Copy, Folder, Index, Wanted};
use look::CHUNK;
pub use pool::Doors;
use pool::Pool;
pub use post::Out;
pub use wire::Door;
use wire::{ANSWER, Part, SEARCH, Wire};

/// The headers that a list and the rules need.
const HEADERS: &str = "FROM SENDER TO CC BCC REPLY-TO SUBJECT DATE MESSAGE-ID IN-REPLY-TO REFERENCES CONTENT-TYPE LIST-UNSUBSCRIBE LIST-UNSUBSCRIBE-POST LIST-ID AUTO-SUBMITTED";
/// The mails on a page of a list, on its first one, and the conversations on
/// a page of what was found.
const PAGE: usize = 500;
const FIRST: usize = 100;
const THREADS: usize = 25;
/// So many old mails are looked at in each round, until all are.
const ROUND: usize = 1000;
/// So many mails are looked at for one page of what was found.
const LOOKED: usize = 2000;
/// The names of files are looked for in so many mails.
const FILES: usize = 1000;

/// The largest mail that is written. Most servers take less, and say so then.
const LARGEST: u64 = 35 << 20;

/// Says that a move in two steps began, until it is done.
const COPYING: &str = "copying";

pub struct Imap {
    address: String,
    pool: Pool,
    out: Out,
    index: Index,
    modes: Modes,
    /// One look at a time.
    looking: Mutex<()>,
    /// What the last question found, for its next pages.
    found: Mutex<Option<Hits>>,
    /// Whether the server finds mail by any header, once that is known.
    headers: OnceLock<bool>,
}

struct Hits {
    question: String,
    threads: Vec<String>,
    /// Mails that nobody looked at yet: folder and numbers.
    rest: Vec<(String, Vec<u32>)>,
}

impl Imap {
    /// `folder`: where the account's copy is. `server`: which one it is; for
    /// another one everything begins again.
    pub fn new(address: &str, doors: Doors, out: Out, modes: Modes, folder: &Path, server: &str) -> Result<Imap, Fault> {
        let mut index = Index::open(&folder.join("imap.db"))?;
        index.belong(server)?;
        Ok(Imap { address: address.to_lowercase(), pool: Pool::new(doors), out, index, modes, looking: Mutex::new(()), found: Mutex::new(None), headers: OnceLock::new() })
    }

    /// The first look: what there is in each folder is counted, and gets its
    /// names later.
    fn begin(&self, w: &mut Wire) -> Result<String, Fault> {
        if let Some(e) = self.index.meta("epoch")? {
            // (Its own names, once used, are the ones we go by.)
            if self.own_names()? || w.names() {
                return Ok(e);
            }
            let server = self.index.meta("server")?.unwrap_or_default();
            self.index.write(|s| {
                s.begin_again()?;
                s.set_meta("server", &server)
            })?;
        }
        if self.index.folders()?.is_empty() {
            self.list_places(w)?;
        }
        let ids = if w.names() { "theirs" } else { "ours" };
        self.index.write(|s| s.set_meta("ids", ids))?;
        self.look(w, true, true)?;
        let epoch = format!("{:x}-{:x}", clock::now().timestamp().as_nanosecond(), std::process::id());
        self.index.write(|s| s.set_meta("epoch", &epoch))?;
        Ok(epoch)
    }

    /// Whether this mail is known. When the index is still being made it can
    /// be one of those that nobody looked at.
    fn locate(&self, ids: &[String]) -> Result<(), Fault> {
        let missing = || -> Result<bool, Fault> {
            for id in ids {
                if self.index.known(id)?.is_none() {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        while missing()? {
            let more = self.pool.read(None, |w| {
                self.begin(w)?;
                self.build(w, false, LOOKED)
            })?;
            if !more {
                break;
            }
        }
        Ok(())
    }

    fn role(&self, name: &str) -> Result<Role, Fault> {
        Ok(self.places_here()?.iter().find(|p| p.id == name).map_or(Role::Own, |p| p.role))
    }

    fn of_role(&self, role: Role) -> Result<Option<String>, Fault> {
        Ok(self.places_here()?.into_iter().find(|p| p.role == role).map(|p| p.id))
    }

    /// Folders that a list leaves out unless it is asked for everything.
    fn hidden(&self) -> Result<Vec<String>, Fault> {
        Ok(self.places_here()?.into_iter().filter(|p| matches!(p.role, Role::Spam | Role::Trash)).map(|p| p.id).collect())
    }

    /// What is in one folder, by its numbers: no question to the server but
    /// the names of those that have none yet.
    fn folder_page(&self, name: &str, page: Option<&str>) -> Result<Page, Fault> {
        let Some(f) = self.index.folder(name)? else { return Err(Fault::Unknown) };
        let from: u32 = page.map_or(Ok(u32::MAX), str::parse).map_err(|_| Fault::Unknown)?;
        let some = self.index.below(f.n, from, if page.is_none() { FIRST } else { PAGE })?;
        let new: Vec<u32> = some.iter().filter(|s| !s.1).map(|s| s.0).collect();
        if !new.is_empty() {
            self.pool.read(Some(name), |w| {
                self.enter(w, &f, &new)?;
                new.chunks(CHUNK).try_for_each(|c| self.see(w, f.n, c, index::Seen::Before))
            })?;
        }
        let uids: Vec<u32> = some.iter().map(|s| s.0).collect();
        let next = uids.last().filter(|_| uids.len() >= FIRST).map(u32::to_string);
        Ok(Page { ids: self.index.names(f.n, &uids)?, next })
    }

    /// Which mails a list is about, in numbers of their folders: those that
    /// nobody looked at yet are looked at first.
    fn ask_first(&self, w: &mut Wire, which: &Which, without: &[String]) -> Result<(), Fault> {
        let mut words = vec!["UNDELETED".to_owned()];
        words.extend(which.unread.then(|| "UNSEEN".into()));
        words.extend(which.starred.then(|| "FLAGGED".into()));
        // (The server's days are not this computer's: a day more at each end.)
        words.extend(which.since.map(|s| format!("SINCE {}", words::day(s - 86400, false))));
        words.extend(which.until.map(|s| format!("BEFORE {}", words::day(s + 86400, true))));
        words.extend(which.larger.map(|l| format!("LARGER {l}")));
        for name in self.index.unfinished()? {
            if without.contains(&name) || which.place.as_ref().is_some_and(|p| *p != name) {
                continue;
            }
            let Some(f) = self.index.folder(&name)? else { continue };
            self.enter(w, &f, &[])?;
            let some = self.ask_numbers(w, &words.join(" "))?;
            self.index.write(|s| s.first(f.n, &some))?;
        }
        Ok(())
    }

    /// Everything that is known of a mail, and what was asked for.
    fn message(&self, id: &str, raw: Raw) -> Result<Option<Message>, Fault> {
        let (Some(k), Some(s)) = (self.index.known(id)?, self.index.state(id)?) else { return Ok(None) };
        Ok(Some(Message { id: id.to_owned(), thread: k.thread, at: k.at, size: k.size, places: s.places.into_iter().collect(), unread: s.unread, starred: s.starred, snippet: String::new(), raw }))
    }

    /// Brings these mails of one folder. The answer has those that the server
    /// still has there.
    fn bring(&self, w: &mut Wire, f: &Folder, uids: &[u32], how: How) -> Result<HashMap<u32, Raw>, Fault> {
        self.enter(w, f, uids)?;
        let what = match how {
            How::State => String::new(),
            How::Head => format!(" BODY.PEEK[HEADER.FIELDS ({HEADERS})]"),
            How::Whole => " BODY.PEEK[]".into(),
            How::Slim => " BODYSTRUCTURE".into(),
        };
        let said = w.ask(&Mode::ReadOnly, &[Part::Words(&format!("UID FETCH {} (UID FLAGS{what})", said::set(uids)))], None, SEARCH)?;
        let mut out = HashMap::new();
        let mut marks = Vec::new();
        for m in said.fetched() {
            let (Some(uid), Some(flags)) = (m.uid(), m.flags()) else { continue };
            // (A server may say more than it was asked for.)
            if !uids.contains(&uid) {
                continue;
            }
            let raw = match how {
                How::State => Raw::Nothing,
                How::Head => Raw::Head(m.body().unwrap_or_default().to_vec()),
                How::Whole => Raw::Whole(m.body().ok_or_else(|| Fault::Unreachable("a mail without its text".into()))?.to_vec()),
                How::Slim => self.slim(w, uid, m.get("BODYSTRUCTURE"))?,
            };
            marks.push((uid, index::Flags::read(&flags)));
            out.insert(uid, raw);
        }
        self.index.write(|s| marks.iter().try_for_each(|(u, m)| s.mark(f.n, *u, *m)))?;
        Ok(out)
    }

    fn slim(&self, w: &mut Wire, uid: u32, structure: Option<&said::Item>) -> Result<Raw, Fault> {
        let part = structure.and_then(slim::Part::read);
        if let Some(p) = part.filter(|p| p.leaves().iter().any(|l| l.stays()))
            && let Some(wanted) = p.wanted()
        {
            let words: Vec<String> = wanted.iter().map(|n| format!("BODY.PEEK[{n}]")).collect();
            let said = w.ask(&Mode::ReadOnly, &[Part::Words(&format!("UID FETCH {uid} (UID {})", words.join(" ")))], None, SEARCH)?;
            if let Some(m) = said.fetched().find(|m| m.uid() == Some(uid))
                && let Some(raw) = slim::whole(&p, &|n| m.get(&format!("BODY[{n}]")).and_then(said::Item::bytes))
            {
                return Ok(Raw::Slim(raw));
            }
        }
        // It has none, or it can't be taken apart: then all of it.
        let said = w.ask(&Mode::ReadOnly, &[Part::Words(&format!("UID FETCH {uid} (UID BODY.PEEK[])"))], None, SEARCH)?;
        let raw = said.fetched().find(|m| m.uid() == Some(uid)).and_then(|m| m.body()).map(<[u8]>::to_vec);
        raw.map(Raw::Whole).ok_or_else(|| Fault::Unreachable("a mail without its text".into()))
    }

    /// One look, for a mail that isn't where it was.
    fn look_again(&self) -> Result<(), Fault> {
        let _one = self.looking.lock().unwrap();
        self.pool.read(None, |w| {
            self.look(w, true, false)?;
            self.settle(w)
        })
    }

    /// A folder of the person's own, and all that stand in it. Those with a
    /// task keep their name and stay.
    fn with_those_in(&self, id: &str) -> Result<Vec<String>, Fault> {
        let places = self.places_here()?;
        let role = places.iter().find(|p| p.id == id).ok_or(Fault::Unknown)?.role;
        if role != Role::Own {
            return Err(Fault::Guarded("only a folder of the person’s own changes"));
        }
        let between = self.names_here()?.between;
        let below = format!("{id}{between}");
        Ok(places.into_iter().map(|p| p.id).filter(|p| p == id || !between.is_empty() && p.starts_with(&below)).collect())
    }

    /// Puts a folder on the list that other programs show, or takes it from
    /// there. (Not every server has such a list, and nothing depends on it.)
    fn lists(&self, mode: &Mode, verb: &str, folder: &str) {
        let raw = olo_mail::utf7::encode(folder);
        if let Err(f) = self.pool.change(None, |w| w.ask(mode, &[Part::Words(verb), Part::Text(&raw)], Some(folder), ANSWER)) {
            tracing::info!("{verb}: {f}");
        }
    }

    /// Changes marks of mails in one folder.
    fn store(&self, w: &mut Wire, mode: &Mode, f: &Folder, uids: &[u32], mark: &Mark) -> Result<(), Fault> {
        let flags: [(Option<bool>, &str); 2] = [(mark.unread.map(|u| !u), "\\Seen"), (mark.starred, "\\Flagged")];
        for (yes, sign) in [(true, '+'), (false, '-')] {
            let these: Vec<&str> = flags.iter().filter(|x| x.0 == Some(yes)).map(|x| x.1).collect();
            if !these.is_empty() {
                w.uid(mode, &format!("STORE {} {sign}FLAGS.SILENT ({})", said::set(uids), these.join(" ")))?;
            }
        }
        self.index.write(|s| uids.iter().try_for_each(|u| s.change(f.n, *u, mark.unread, mark.starred, None)))
    }

    /// Moves mails from the folder that is open. The answer has those that
    /// nobody can say of where they went.
    fn go(&self, w: &mut Wire, mode: &Mode, from: &Folder, uids: &[u32], to: &str) -> Result<Vec<u32>, Fault> {
        let raw = olo_mail::utf7::encode(to);
        let set = said::set(uids);
        let moves = w.can("MOVE");
        let verb = if moves { "MOVE" } else { "COPY" };
        if !moves {
            self.index.write(|s| s.set_meta(COPYING, "yes"))?;
        }
        let said = w.ask(mode, &[Part::Words(&format!("UID {verb} {set}")), Part::Text(&raw)], Some(to), SEARCH)?;
        // `COPYUID validity from to`: the two in the same order.
        let pairs: Vec<(u32, u32)> = said
            .code("COPYUID")
            .and_then(|c| {
                let all = |i: usize| said::numbers(c.get(i)?.word()?, 1_000_000);
                let (a, b) = (all(1)?, all(2)?);
                (a.len() == b.len()).then(|| a.into_iter().zip(b).collect())
            })
            .unwrap_or_default();
        if !moves {
            // The copy is there. Only now the old one may go: without the way
            // to take away these alone it stays, marked, and nobody sees it.
            w.uid(mode, &format!("STORE {set} +FLAGS.SILENT (\\Deleted)"))?;
            if w.can("UIDPLUS") {
                w.uid(mode, &format!("EXPUNGE {set}"))?;
            }
        }
        let target = self.index.folder(to)?;
        let stays = !moves && !w.can("UIDPLUS");
        self.index.write(|s| {
            for u in uids {
                match (pairs.iter().find(|p| p.0 == *u), &target) {
                    (Some(p), Some(t)) if !stays => s.moved(from.n, *u, t.n, p.1)?,
                    _ if stays => s.change(from.n, *u, None, None, Some(true))?,
                    _ => {}
                }
            }
            s.set_meta(COPYING, "")
        })?;
        Ok(uids.iter().filter(|u| !pairs.iter().any(|p| p.0 == **u)).copied().collect())
    }

    /// Without a way to move, a copy that is there already isn't made again:
    /// the last try may have ended between the two steps.
    fn not_there_yet(&self, w: &Wire, from: &Folder, uids: &[u32], to: &str) -> Result<(Vec<u32>, Vec<u32>), Fault> {
        if w.can("MOVE") {
            return Ok((uids.to_vec(), Vec::new()));
        }
        let mut out = (Vec::new(), Vec::new());
        for u in uids {
            let name = self.index.names(from.n, &[*u])?.pop();
            let there = match name {
                Some((id, _)) => self.index.copies(&id)?.iter().any(|c| c.folder == to),
                None => false,
            };
            if there { out.1.push(*u) } else { out.0.push(*u) }
        }
        Ok(out)
    }

    /// Which of these mails have a file with each of these names. (An empty
    /// name: any file.)
    fn with_files(&self, w: &mut Wire, mut all: Vec<u32>, names: Vec<String>) -> Result<BTreeMap<String, String>, Fault> {
        let some = all.split_off(all.len().saturating_sub(FILES));
        let mut out: BTreeMap<String, Vec<u32>> = names.into_iter().map(|n| (n, Vec::new())).collect();
        for c in some.chunks(CHUNK) {
            let said = w.ask(&Mode::ReadOnly, &[Part::Words(&format!("UID FETCH {} (UID BODYSTRUCTURE)", said::set(c)))], None, SEARCH)?;
            for m in said.fetched() {
                let (Some(u), Some(p)) = (m.uid(), m.get("BODYSTRUCTURE").and_then(slim::Part::read)) else { continue };
                for (name, uids) in &mut out {
                    let fits = |l: &&slim::Part| if name.is_empty() { l.file } else { l.name.to_lowercase().contains(&name.to_lowercase()) };
                    if p.leaves().iter().any(fits) {
                        uids.push(u);
                    }
                }
            }
        }
        Ok(out.into_iter().map(|(n, u)| (n, said::set(&u))).collect())
    }

    /// A question to the folder that is open.
    fn put(&self, w: &mut Wire, keys: &[words::Key]) -> Result<Vec<u32>, Fault> {
        // (Letters that aren't in ASCII need a word that says how they are
        // written.)
        let plain = keys.iter().all(|k| if let words::Key::Text(t) = k { t.is_ascii() } else { true });
        let mut parts = vec![Part::Words(if plain { "UID SEARCH UNDELETED" } else { "UID SEARCH CHARSET UTF-8 UNDELETED" })];
        parts.extend(keys.iter().map(|k| match k {
            words::Key::Is(s) => Part::Words(s),
            words::Key::Text(t) => Part::Text(t),
        }));
        look::found(&w.ask(&Mode::ReadOnly, &parts, None, SEARCH)?)
    }

    /// Asks every folder that the question is about.
    fn hits(&self, q: &Query, question: String) -> Result<Hits, Fault> {
        let hidden = if words::everywhere(&q.node) { Vec::new() } else { self.hidden()? };
        let mut hits = Hits { question, threads: Vec::new(), rest: Vec::new() };
        for f in self.index.folders()?.into_iter().filter(|f| f.mails > 0 && !hidden.contains(&f.name)) {
            let role = self.role(&f.name)?;
            let shown = self.names_here()?.shown(&f.name);
            let uids = self.pool.read(Some(&f.name), |w| {
                match self.enter(w, &f, &[]) {
                    Err(Fault::Unknown) => return Ok(Vec::new()),
                    other => other?,
                }
                let headers = self.finds_headers(w)?;
                self.enter(w, &f, &[])?;
                let asked = words::Asked { name: &shown, role, me: &self.address, headers };
                let names = words::files(&q.node, headers);
                let mut files = BTreeMap::new();
                if !names.is_empty() {
                    // Everything else that is asked for says where to look.
                    let some = if words::narrows(&q.node) { words::question(q, asked, &|_| "1:*".into()) } else { Vec::new() };
                    let some = self.put(w, &some)?;
                    files = self.with_files(w, some, names)?;
                }
                self.put(w, &words::question(q, asked, &|n| files.get(n).cloned().unwrap_or_default()))
            })?;
            if !uids.is_empty() {
                hits.rest.push((f.name, uids));
            }
        }
        Ok(hits)
    }

    /// The next mails of what was found, as conversations, the newest first.
    fn more(&self, q: &Query, hits: &mut Hits) -> Result<(), Fault> {
        let mut all: Vec<(i64, String)> = Vec::new();
        let mut left = LOOKED;
        for (name, uids) in &mut hits.rest {
            let Some(f) = self.index.folder(name)? else {
                uids.clear();
                continue;
            };
            // Those that have a name cost nothing. Of the others, the newest.
            let mut new = self.index.unread_of(f.n, uids)?;
            let later: BTreeSet<u32> = new.drain(..new.len().saturating_sub(left)).collect();
            left -= new.len();
            if !new.is_empty() {
                self.pool.read(Some(name), |w| {
                    self.enter(w, &f, &new)?;
                    new.chunks(CHUNK).try_for_each(|c| self.see(w, f.n, c, index::Seen::Before))
                })?;
            }
            let now: Vec<u32> = uids.iter().filter(|u| !later.contains(u)).copied().collect();
            for (id, _) in self.index.names(f.n, &now)? {
                if let Some(k) = self.index.known(&id)?.filter(|k| in_time(&q.node, k.at / 1000)) {
                    all.push((k.at, k.thread));
                }
            }
            *uids = later.into_iter().collect();
        }
        hits.rest.retain(|r| !r.1.is_empty());
        all.sort_by(|a, b| b.cmp(a));
        let mut had: BTreeSet<String> = hits.threads.iter().cloned().collect();
        hits.threads.extend(all.into_iter().map(|a| a.1).filter(|t| had.insert(t.clone())));
        Ok(())
    }
}

/// A server knows days, and a question can be about hours.
fn in_time(n: &Node, at: i64) -> bool {
    match n {
        Node::All(v) => v.iter().all(|n| in_time(n, at)),
        Node::Term(Term::Since(s)) => at >= *s,
        Node::Term(Term::Until(s)) => at < *s,
        _ => true,
    }
}

impl Provider for Imap {
    fn address(&self) -> &str {
        &self.address
    }

    fn can(&self) -> Can {
        Can { search: true, places: true, change: (self.modes)() == Mode::Everything, write: LARGEST, filters: false }
    }

    fn hello(&self) -> Result<Hello, Fault> {
        let _one = self.looking.lock().unwrap();
        let epoch = self.pool.read(None, |w| self.begin(w))?;
        let messages = self.index.folders()?.iter().map(|f| u64::from(f.mails)).sum();
        Ok(Hello { messages, cursor: Cursor(format!("{epoch}:{}", self.index.last()?)) })
    }

    fn places(&self) -> Result<Vec<Place>, Fault> {
        self.pool.read(None, |w| self.list_places(w))
    }

    fn list(&self, which: &Which, page: Option<&str>) -> Result<Page, Fault> {
        let plain = Which { place: which.place.clone(), everywhere: which.everywhere, ..Which::default() } == *which;
        if let (true, Some(p)) = (plain, &which.place) {
            return self.folder_page(p, page);
        }
        let without = if which.everywhere || which.place.is_some() { Vec::new() } else { self.hidden()? };
        // First those that have no name yet, page by page, and then all of
        // them by their time.
        let after = match page {
            None | Some("names") => {
                let more = self.pool.read(None, |w| {
                    if page.is_none() {
                        self.ask_first(w, which, &without)?;
                    }
                    self.build(w, true, PAGE)
                })?;
                if more {
                    return Ok(Page { ids: Vec::new(), next: Some("names".into()) });
                }
                None
            }
            Some(p) => Some(p.split_once(' ').and_then(|(at, id)| Some((at.parse::<i64>().ok()?, id))).ok_or(Fault::Unknown)?),
        };
        let wanted = Wanted { place: which.place.clone(), without, unread: which.unread, starred: which.starred, since: which.since, until: which.until, larger: which.larger };
        let some = self.index.page(&wanted, after, PAGE)?;
        let next = some.last().filter(|_| some.len() == PAGE).map(|l| format!("{} {}", l.2, l.0));
        Ok(Page { ids: some.into_iter().map(|s| (s.0, s.1)).collect(), next })
    }

    fn changes(&self, since: &Cursor) -> Result<Changes, Fault> {
        let (epoch, n) = since.0.rsplit_once(':').and_then(|(e, n)| Some((e, n.parse::<i64>().ok()?))).ok_or(Fault::Expired)?;
        let heard: i64 = self.index.meta("heard")?.and_then(|h| h.parse().ok()).unwrap_or(0);
        if self.index.meta("epoch")?.as_deref() != Some(epoch) || n < heard || n > self.index.last()? {
            return Err(Fault::Expired);
        }
        let _one = self.looking.lock().unwrap();
        let same = self.pool.read(None, |w| {
            if self.begin(w)? != epoch {
                return Ok(false);
            }
            self.look(w, false, false)?;
            self.settle(w)?;
            self.build(w, false, ROUND)?;
            Ok(true)
        })?;
        if !same {
            return Err(Fault::Expired);
        }
        self.index.write(|s| s.heard(n))?;
        let (events, last) = self.index.since(n)?;
        Ok(Changes { events, cursor: Cursor(format!("{epoch}:{last}")) })
    }

    fn fetch(&self, ids: &[String], how: How) -> Result<Vec<Got>, Fault> {
        self.locate(ids)?;
        let mut raws: HashMap<&String, Raw> = HashMap::new();
        for again in [false, true] {
            let mut by: BTreeMap<String, Vec<(u32, &String)>> = BTreeMap::new();
            for id in ids.iter().filter(|id| !raws.contains_key(id)) {
                // (Where it is: all of its copies are asked. For its text one
                // is enough.)
                let copies = self.index.copies(id)?;
                for c in copies.into_iter().take(if how == How::State { usize::MAX } else { 1 }) {
                    by.entry(c.folder).or_default().push((c.uid, id));
                }
            }
            for (name, these) in by {
                let Some(f) = self.index.folder(&name)? else { continue };
                let uids: Vec<u32> = these.iter().map(|t| t.0).collect();
                let got = match self.pool.read(Some(&name), |w| self.bring(w, &f, &uids, how)) {
                    Err(Fault::Unknown) => HashMap::new(),
                    Err(Fault::Server(503)) if !again => HashMap::new(),
                    other => other?,
                };
                for (uid, id) in these {
                    if let Some(raw) = got.get(&uid) {
                        raws.insert(id, raw.clone());
                    }
                }
            }
            // One that isn't where it was: where is it?
            if again || ids.iter().all(|id| raws.contains_key(id)) {
                break;
            }
            self.look_again()?;
        }
        let mut out = Vec::new();
        for id in ids {
            let message = match raws.remove(id) {
                Some(raw) => self.message(id, raw)?,
                None => None,
            };
            match message {
                Some(m) => out.push(Got::Here(Box::new(m))),
                None if self.index.known(id)?.is_none() => out.push(Got::Gone(id.clone())),
                // It went somewhere, and nobody can say where yet.
                None => return Err(Fault::Server(503)),
            }
        }
        Ok(out)
    }

    fn conversation(&self, thread: &str) -> Result<Vec<Got>, Fault> {
        self.pool.read(None, |w| self.begin(w))?;
        let mut ids = self.index.thread(thread)?;
        while ids.is_empty() && self.pool.read(None, |w| self.build(w, false, LOOKED))? {
            ids = self.index.thread(thread)?;
        }
        if ids.is_empty() {
            ids = self.index.thread(thread)?;
        }
        let Some(one) = ids.first().cloned() else { return Err(Fault::Unknown) };
        let mut out = self.fetch(&ids, How::Head)?;
        // (Its name can be another one afterwards.)
        if self.rest_of(&[thread.to_owned()], &out)?
            && let Some(k) = self.index.known(&one)?
        {
            out = self.fetch(&self.index.thread(&k.thread)?, How::Head)?;
        }
        Ok(out)
    }

    fn file(&self, message: &str, part: &str) -> Result<Vec<u8>, Fault> {
        if part.is_empty() || !part.split('.').all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
            return Err(Fault::Unknown);
        }
        self.locate(&[message.to_owned()])?;
        for again in [false, true] {
            let Some(Copy { folder, uid, .. }) = self.index.copies(message)?.into_iter().next() else { return Err(Fault::Unknown) };
            let Some(f) = self.index.folder(&folder)? else { return Err(Fault::Unknown) };
            let said = self.pool.read(Some(&folder), |w| {
                self.enter(w, &f, &[uid])?;
                // (A mail of one part has its kind in its own headers.)
                w.ask(&Mode::ReadOnly, &[Part::Words(&format!("UID FETCH {uid} (UID BODY.PEEK[HEADER] BODY.PEEK[{part}.MIME] BODY.PEEK[{part}])"))], None, SEARCH)
            });
            match said {
                Ok(said) => {
                    if let Some(m) = said.fetched().find(|m| m.uid() == Some(uid)) {
                        let get = |n: &str| m.get(&format!("BODY[{n}]")).and_then(said::Item::bytes).filter(|b| !b.is_empty());
                        let mime = get(&format!("{part}.MIME")).or_else(|| get("HEADER").filter(|_| part == "1")).unwrap_or_default();
                        return get(part).map(|b| slim::file(mime, b)).ok_or(Fault::Unknown);
                    }
                }
                Err(Fault::Unknown | Fault::Server(503)) if !again => {}
                Err(f) => return Err(f),
            }
            self.look_again()?;
        }
        Err(Fault::Unknown)
    }

    fn apply(&self, ids: &[String], mark: &Mark) -> Result<(), Fault> {
        match self.change(ids, mark) {
            Err(Fault::Expired) => {
                self.look_again()?;
                self.change(ids, mark).map_err(|f| if f == Fault::Expired { Fault::Server(503) } else { f })
            }
            other => other,
        }
    }

    fn search(&self, query: &Query, page: Option<&str>, known: &dyn Fn(&str) -> bool) -> Result<Found, Fault> {
        self.pool.read(None, |w| self.begin(w))?;
        let question = format!("{:?}", query.node);
        let from: usize = page.map_or(Ok(0), str::parse).map_err(|_| Fault::Unknown)?;
        let kept = self.found.lock().unwrap().take().filter(|h| from > 0 && h.question == question);
        let mut hits = match kept {
            Some(h) => h,
            None => self.hits(query, question)?,
        };
        while hits.threads.len() < from + THREADS && !hits.rest.is_empty() {
            self.more(query, &mut hits)?;
        }
        let mut threads: Vec<String> = hits.threads.iter().skip(from).take(THREADS).cloned().collect();
        let of = |threads: &[String]| -> Result<Vec<String>, Fault> {
            let mut ids = Vec::new();
            for t in threads.iter().filter(|t| !known(t)) {
                ids.extend(self.index.thread(t)?);
            }
            Ok(ids)
        };
        let get = |ids: Vec<String>| if ids.is_empty() { Ok(Vec::new()) } else { self.fetch(&ids, How::Head) };
        let mut messages = get(of(&threads)?)?;
        // Of one that is found all mails are shown, also those that nobody
        // looked at yet. Two can turn out to be one then.
        let ones: Vec<Option<String>> = threads.iter().map(|t| Ok(self.index.thread(t)?.into_iter().next())).collect::<Result<_, Fault>>()?;
        if !messages.is_empty() && self.rest_of(&threads, &messages)? {
            for (i, one) in ones.iter().enumerate() {
                if let Some(k) = one.as_ref().and_then(|o| self.index.known(o).transpose()).transpose()? {
                    hits.threads[from + i] = k.thread;
                }
            }
            let mut had = BTreeSet::new();
            hits.threads.retain(|t| had.insert(t.clone()));
            threads = hits.threads.iter().skip(from).take(ones.len()).cloned().collect();
            messages = get(of(&threads)?)?;
        }
        let end = from + threads.len();
        let next = (hits.threads.len() > end || !hits.rest.is_empty()).then(|| end.to_string());
        *self.found.lock().unwrap() = Some(hits);
        Ok(Found { threads, messages, next })
    }

    fn make_place(&self, name: &str) -> Result<Place, Fault> {
        let mode = (self.modes)();
        let there = self.names_here()?.there(name);
        let raw = olo_mail::utf7::encode(&there);
        self.pool.change(None, |w| {
            w.ask(&mode, &[Part::Words("CREATE"), Part::Text(&raw)], Some(&there), ANSWER)?;
            // (So that other programs show it too. Not every server has such
            // a list.)
            match w.ask(&mode, &[Part::Words("SUBSCRIBE"), Part::Text(&raw)], Some(&there), ANSWER) {
                Err(f @ (Fault::Unreachable(_) | Fault::Guarded(_))) => Err(f),
                _ => Ok(()),
            }
        })?;
        let places = self.pool.read(None, |w| {
            let places = self.list_places(w)?;
            // Its numbers begin now: what is moved there next is known by its
            // number there.
            if let Some(f) = self.index.folder(&there)?.filter(|f| f.validity == 0) {
                let open = w.enter(&Mode::ReadOnly, &there, true)?;
                if open.mails == 0 {
                    let f = Folder { validity: open.validity.max(1), next: open.next.max(1), change: open.change, compared: clock::now().timestamp().as_second(), ..f };
                    self.index.write(|s| s.looked(&f))?;
                }
            }
            Ok(places)
        })?;
        Ok(places.into_iter().find(|p| p.id == there).unwrap_or(Place { id: there, name: name.to_owned(), role: Role::Own, alone: true, shown: Shown::Always, unlisted: false, colour: None }))
    }

    /// (Those that stand in it go along, and the name of each is its ID.)
    fn rename_place(&self, id: &str, name: &str) -> Result<Vec<(String, String)>, Fault> {
        let mode = (self.modes)();
        let there = self.names_here()?.there(name);
        let with = self.with_those_in(id)?;
        if there == id {
            return Ok(Vec::new());
        }
        let pairs: Vec<(String, String)> = with.iter().map(|f| (f.clone(), format!("{there}{}", &f[id.len()..]))).collect();
        let _one = self.looking.lock().unwrap();
        self.pool.leave(&with);
        let raw = |name: &str| olo_mail::utf7::encode(name);
        self.pool.change(None, |w| w.ask(&mode, &[Part::Words("RENAME"), Part::Text(&raw(id)), Part::Text(&raw(&there))], Some(id), ANSWER))?;
        // It has the name now, whatever becomes of the rest.
        let mut places = self.places_here()?;
        let names = self.names_here()?;
        for p in &mut places {
            if let Some((_, new)) = pairs.iter().find(|x| x.0 == p.id) {
                (p.id, p.name) = (new.clone(), names.shown(new));
            }
        }
        self.index.write(|s| {
            s.called(&pairs)?;
            s.set_meta("places", &serde_json::to_string(&places).unwrap_or_default())
        })?;
        for (old, new) in &pairs {
            self.lists(&mode, "SUBSCRIBE", new);
            self.lists(&mode, "UNSUBSCRIBE", old);
        }
        Ok(pairs)
    }

    /// (All of them: what is in a folder goes to the archive, also when a
    /// copy is in another one.)
    fn alone_in(&self, id: &str) -> Result<usize, Fault> {
        self.with_those_in(id)?;
        self.pool.read(None, |w| w.held(id))
    }

    fn drop_place(&self, id: &str) -> Result<bool, Fault> {
        let mode = (self.modes)();
        let with = self.with_those_in(id)?;
        if with.len() > 1 {
            return Err(Fault::Refused(409, "There are other folders in it".into()));
        }
        self.pool.leave(&with);
        // The look and the command that follows it are on one connection:
        // the guard lets it go only then.
        let gone = self.pool.change(None, |w| {
            if w.held(id)? > 0 {
                return Ok(false);
            }
            w.ask(&mode, &[Part::Words("DELETE"), Part::Text(&olo_mail::utf7::encode(id))], Some(id), ANSWER).map(|_| true)
        });
        match gone {
            Ok(true) | Err(Fault::Unknown) => {}
            // (There can be mail in it that nobody here has seen.)
            Ok(false) => {
                self.look_again()?;
                return Ok(false);
            }
            Err(f) => return Err(f),
        }
        self.lists(&mode, "UNSUBSCRIBE", id);
        Ok(true)
    }

    fn keep_draft(&self, draft: Option<&str>, _thread: Option<&str>, raw: &[u8]) -> Result<There, Fault> {
        self.keep(draft, raw)
    }

    fn draft(&self, draft: &str) -> Result<Option<There>, Fault> {
        self.one_draft(draft)
    }

    fn drafts(&self) -> Result<Vec<There>, Fault> {
        self.all_drafts()
    }

    fn drop_draft(&self, draft: &str) -> Result<(), Fault> {
        self.drop_one(draft)
    }

    fn send_draft(&self, draft: &str) -> Result<Went, Fault> {
        self.send(draft)
    }

    fn file_sent(&self, there: &There) -> Result<(String, String), Fault> {
        self.file(there)
    }

    fn went(&self, there: &There) -> Result<Went, Fault> {
        self.became(there)
    }

    fn aliases(&self) -> Result<Vec<Alias>, Fault> {
        self.own_address()
    }

    fn met(&self, email: &str, before: i64) -> Result<bool, Fault> {
        let mut all: Vec<(u8, Folder)> = Vec::new();
        for f in self.index.folders()?.into_iter().filter(|f| f.mails > 0) {
            let turn = match self.role(&f.name)? {
                Role::Spam | Role::Drafts => continue,
                Role::Sent => 0,
                Role::Inbox => 1,
                Role::Archive => 2,
                _ => 3,
            };
            all.push((turn, f));
        }
        all.sort_by_key(|a| a.0);
        let day = words::day(before, true);
        for (_, f) in all {
            let some = self.pool.read(Some(&f.name), |w| {
                match self.enter(w, &f, &[]) {
                    Err(Fault::Unknown) => return Ok(Vec::new()),
                    other => other?,
                }
                let said = w.ask(
                    &Mode::ReadOnly,
                    &[Part::Words(&format!("UID SEARCH BEFORE {day} OR FROM")), Part::Text(email), Part::Words("OR TO"), Part::Text(email), Part::Words("CC"), Part::Text(email)],
                    None,
                    SEARCH,
                )?;
                look::found(&said)
            })?;
            // (The server looks at days. Whatever has no name yet is old.)
            if !self.index.unread_of(f.n, &some)?.is_empty() {
                return Ok(true);
            }
            for (id, _) in self.index.names(f.n, &some)? {
                if self.index.known(&id)?.is_some_and(|k| k.at / 1000 < before) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

impl Imap {
    fn change(&self, ids: &[String], mark: &Mark) -> Result<(), Fault> {
        let mode = (self.modes)();
        if mode == Mode::ReadOnly {
            return Err(Fault::Guarded("changes are off"));
        }
        self.locate(ids)?;
        // The last move stopped halfway: the copy may be there already.
        if self.index.meta(COPYING)?.is_some_and(|c| !c.is_empty()) {
            self.look_again()?;
            self.index.write(|s| s.set_meta(COPYING, ""))?;
        }
        let to = match (mark.add.first(), mark.remove.is_empty()) {
            (Some(a), _) => Some(a.clone()),
            (None, false) => None,
            (None, true) => Some(String::new()),
        };
        // Everything of a mail goes along to Trash and Spam. Elsewhere the
        // copy in Sent stays when there is another one.
        let all_go = match &to {
            Some(t) if !t.is_empty() => matches!(self.role(t)?, Role::Trash | Role::Spam),
            _ => false,
        };
        let mut marks: BTreeMap<String, Vec<u32>> = BTreeMap::new();
        let mut moves: BTreeMap<(String, String), Vec<u32>> = BTreeMap::new();
        for id in ids {
            let copies = self.index.copies(id)?;
            if copies.is_empty() {
                return Err(Fault::Unknown);
            }
            let named = copies.iter().any(|c| mark.remove.contains(&c.folder));
            let alone = copies.len() == 1;
            for c in copies {
                if mark.unread.is_some_and(|u| u != c.unread) || mark.starred.is_some_and(|s| s != c.starred) {
                    marks.entry(c.folder.clone()).or_default().push(c.uid);
                }
                let goes = match &to {
                    Some(t) if t.is_empty() || *t == c.folder => false,
                    Some(_) if all_go || mark.remove.contains(&c.folder) => true,
                    Some(_) => !named && (alone || self.role(&c.folder)? != Role::Sent),
                    None => mark.remove.contains(&c.folder),
                };
                if goes {
                    let to = match &to {
                        Some(t) => t.clone(),
                        None => self.place_for(Role::Archive)?,
                    };
                    if to != c.folder {
                        moves.entry((c.folder, to)).or_default().push(c.uid);
                    }
                }
            }
        }
        for (name, uids) in marks {
            self.in_folder(&name, &mode, |w, f| uids.chunks(CHUNK).try_for_each(|c| self.store(w, &mode, f, c, mark)))?;
        }
        let mut open = false;
        for ((from, to), uids) in moves {
            open |= self.in_folder(&from, &mode, |w, f| {
                let (go, there) = self.not_there_yet(w, f, &uids, &to)?;
                let mut open = false;
                for c in go.chunks(CHUNK) {
                    open |= !self.go(w, &mode, f, c, &to)?.is_empty();
                }
                for c in there.chunks(CHUNK) {
                    w.uid(&mode, &format!("STORE {} +FLAGS.SILENT (\\Deleted)", said::set(c)))?;
                    self.index.write(|s| c.iter().try_for_each(|u| s.change(f.n, *u, None, None, Some(true))))?;
                }
                Ok(open)
            })?;
        }
        // The server didn't say where each went: a look does.
        if open {
            self.look_again()?;
            for id in ids {
                if self.index.known(id)?.is_none() {
                    return Err(Fault::Unknown);
                }
            }
        }
        Ok(())
    }

    /// Does something that changes mail in a folder, once it is sure that the
    /// numbers we know are still those of the same mails.
    fn in_folder<T>(&self, name: &str, mode: &Mode, f: impl FnOnce(&mut Wire, &Folder) -> Result<T, Fault>) -> Result<T, Fault> {
        let known = || self.index.folder(name)?.ok_or(Fault::Unknown);
        let mut folder = known()?;
        if folder.validity == 0 {
            // Made a moment ago, and nobody looked in it.
            self.look_again()?;
            folder = known()?;
        }
        self.pool.change(Some(name), |w| {
            w.between = self.names_here()?.between;
            let ready = w.open.as_ref().is_some_and(|o| o.folder == name && !o.to_read && o.validity.max(1) == folder.validity);
            if !ready {
                let open = w.enter(mode, name, false)?;
                if open.validity.max(1) != folder.validity {
                    // Its mails have other numbers now, and ours are of no
                    // use: a look finds the new ones.
                    return Err(Fault::Expired);
                }
            }
            f(w, &folder)
        })
    }
}
