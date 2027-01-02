//! The copy of one account's mail on this computer: one SQLite file, which
//! the window, the service and the command line all use.
//!
//! What the provider said about a message is kept apart from what waits to
//! be sent (`said` beside `flags` and `placed`). The second is worked out
//! from both, here, so everything that reads the copy sees the same.
//!
//! Every write is one transaction, flushed to the disk before it returns.
//! Nothing in here is removed because it was left out of an answer: only
//! when the provider says that it doesn't have it.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::{File, TryLockError},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use olo_sync::Mutex;
use rusqlite::{Connection, OptionalExtension as _, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::{
    mail::{Head, Mail},
    model::{Address, Group, NEW, OURS, Place, Role, flag},
    own::Choices,
    provider::{Got, Mark, Message, Raw},
    queue::Edit,
    sort::{Facts, sort},
};

/// Where the names are of conversations that became part of another one, each
/// with the name of that one.
const RENAMED: &str = "renamed";
type Names = Vec<(String, String)>;
/// The same for places whose IDs are their names.
const CALLED: &str = "called";

/// Two places that every account has and no provider names: all mail but
/// Spam and Trash, and what has a star.
pub const ALL: i64 = 1;
pub const STARRED: i64 = 2;
/// The first number of a provider's own places.
const FIRST: i64 = 10;

/// Why the copy couldn't be read or written.
#[derive(Debug, Clone, PartialEq)]
pub enum Trouble {
    /// A newer version of the app wrote this file.
    Newer,
    DiskFull,
    Other(String),
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Trouble::Newer => f.write_str("a newer version of Mailroom made this copy"),
            Trouble::DiskFull => f.write_str("the disk is full"),
            Trouble::Other(e) => f.write_str(e),
        }
    }
}

impl From<rusqlite::Error> for Trouble {
    fn from(e: rusqlite::Error) -> Trouble {
        match e.sqlite_error_code() {
            Some(rusqlite::ErrorCode::DiskFull) => Trouble::DiskFull,
            _ => Trouble::Other(e.to_string()),
        }
    }
}

impl From<std::io::Error> for Trouble {
    fn from(e: std::io::Error) -> Trouble {
        if e.kind() == std::io::ErrorKind::StorageFull { Trouble::DiskFull } else { Trouble::Other(e.to_string()) }
    }
}

pub type Result<T> = std::result::Result<T, Trouble>;

/// How much of a message is here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kept {
    Head = 0,
    /// All but its large files.
    Slim = 1,
    Whole = 2,
}

/// Everyone a message went to.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Others {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub to: Vec<Address>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cc: Vec<Address>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bcc: Vec<Address>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reply_to: Vec<Address>,
}

/// The places of an account, by number.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Places {
    pub all: Vec<(i64, Place)>,
}

impl Places {
    /// (A change from before the provider had the place names it as it was
    /// then.)
    pub fn number(&self, id: &str) -> Option<i64> {
        let named = || id.strip_prefix(TO_MAKE).and_then(|name| self.all.iter().find(|p| p.1.name == name));
        self.all.iter().find(|p| p.1.id == id).or_else(named).map(|p| p.0)
    }

    pub fn get(&self, n: i64) -> Option<&Place> {
        self.all.iter().find(|p| p.0 == n).map(|p| &p.1)
    }

    pub fn role(&self, role: Role) -> Option<(i64, &Place)> {
        self.all.iter().find(|p| p.1.role == role).map(|p| (p.0, &p.1))
    }

    /// A place by the end of its name: `museum` is `Clients/Museum`. In a
    /// search Gmail writes a dash for each space and slash.
    pub fn named(&self, name: &str) -> Vec<i64> {
        let plain = |s: &str| s.to_lowercase().replace([' ', '/', '&'], "-");
        let want = plain(name);
        let own = || self.all.iter().filter(|p| p.1.role == Role::Own);
        let exact: Vec<i64> = own().filter(|p| plain(&p.1.name) == want).map(|p| p.0).collect();
        if !exact.is_empty() {
            return exact;
        }
        own().filter(|p| p.1.name.rsplit('/').next().is_some_and(|l| plain(l) == want)).map(|p| p.0).collect()
    }

    /// What a change does to the places of a message.
    pub(crate) fn mark(&self, at: &mut BTreeSet<i64>, mark: &Mark) {
        let alone = |n: i64| self.get(n).is_some_and(|p| p.alone);
        for n in mark.remove.iter().filter_map(|id| self.number(id)) {
            at.remove(&n);
        }
        let add: Vec<i64> = mark.add.iter().filter_map(|id| self.number(id)).collect();
        // A message is in one folder at a time. (Unless it is said to be in
        // two at once: a mail to oneself is in the inbox and in Sent.)
        if add.iter().any(|n| alone(*n)) {
            at.retain(|m| !alone(*m));
        }
        at.extend(add);
        // And always in one, where there is an archive: in a folder, or with
        // a label, whichever the provider has.
        if !mark.remove.is_empty()
            && let Some((n, archive)) = self.role(Role::Archive)
            && !at.iter().any(|n| alone(*n) || !archive.alone)
        {
            at.insert(n);
        }
    }
}

pub struct Store {
    pub folder: PathBuf,
    /// The account ([`crate::account::Kind::key`]).
    pub key: String,
    /// Its mail address: who the person is in their mail.
    pub me: String,
    pub(crate) db: Mutex<Connection>,
    /// What the person chose for senders and conversations, from Mailroom's
    /// own file.
    choices: Mutex<Arc<Choices>>,
}

/// The ID of a message that is only here begins so: a draft that the
/// provider hasn't got yet.
pub const LOCAL: &str = "draft:";

/// The ID of a place begins so while the provider doesn't have it: its name
/// follows. It is made there when the first change that needs it goes.
pub(crate) const TO_MAKE: &str = "new:";

/// Another number when a mail is read in another way than before: what is a
/// file in it, how it begins, what it is found by. The mail that is here is
/// then read again.
const READS: &str = "1";

const TABLES: &str = "
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE places(n INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, json TEXT NOT NULL, position INTEGER NOT NULL);
CREATE TABLE messages(n INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, thread INTEGER NOT NULL, at INTEGER NOT NULL, size INTEGER NOT NULL,
    from_name TEXT NOT NULL, from_email TEXT NOT NULL, others TEXT NOT NULL, subject TEXT NOT NULL, first TEXT NOT NULL, message_id TEXT NOT NULL,
    said TEXT NOT NULL, said_flags INTEGER NOT NULL, flags INTEGER NOT NULL, kept INTEGER NOT NULL, kind INTEGER NOT NULL, rule INTEGER NOT NULL);
CREATE INDEX messages_thread ON messages(thread, at);
CREATE INDEX messages_from ON messages(from_email);
CREATE INDEX messages_at ON messages(at);
CREATE TABLE placed(message INTEGER NOT NULL, place INTEGER NOT NULL, PRIMARY KEY(message, place)) WITHOUT ROWID;
CREATE TABLE bodies(n INTEGER PRIMARY KEY, raw BLOB NOT NULL);
CREATE VIRTUAL TABLE words USING fts5(sender, others, subject, text, files, content='', contentless_delete=1, tokenize='unicode61 remove_diacritics 2');
CREATE TABLE threads(n INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, asked INTEGER NOT NULL DEFAULT 0);
CREATE TABLE rows(place INTEGER NOT NULL, at INTEGER NOT NULL, thread INTEGER NOT NULL, kind INTEGER NOT NULL, flags INTEGER NOT NULL, PRIMARY KEY(place, at, thread)) WITHOUT ROWID;
CREATE INDEX rows_thread ON rows(thread);
CREATE TABLE counts(place INTEGER NOT NULL, kind INTEGER NOT NULL, threads INTEGER NOT NULL, unread INTEGER NOT NULL, PRIMARY KEY(place, kind)) WITHOUT ROWID;
CREATE TRIGGER rows_in AFTER INSERT ON rows BEGIN
    INSERT INTO counts VALUES(new.place, new.kind, 1, new.flags & 1) ON CONFLICT DO UPDATE SET threads = threads + 1, unread = unread + (new.flags & 1);
END;
CREATE TRIGGER rows_out AFTER DELETE ON rows BEGIN
    UPDATE counts SET threads = threads - 1, unread = unread - (old.flags & 1) WHERE place = old.place AND kind = old.kind;
END;
CREATE TABLE people(email TEXT PRIMARY KEY, name TEXT NOT NULL, wrote INTEGER NOT NULL, got INTEGER NOT NULL, last INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE changes(n INTEGER PRIMARY KEY AUTOINCREMENT, mark TEXT NOT NULL, at INTEGER NOT NULL, going INTEGER NOT NULL DEFAULT 0, why TEXT NOT NULL DEFAULT '');
CREATE TABLE changing(message INTEGER NOT NULL, change INTEGER NOT NULL, PRIMARY KEY(message, change)) WITHOUT ROWID;
CREATE INDEX changing_change ON changing(change);
CREATE TABLE wanted(id TEXT PRIMARY KEY, how INTEGER NOT NULL, position INTEGER NOT NULL) WITHOUT ROWID;
CREATE INDEX wanted_position ON wanted(position);
CREATE TABLE big(id TEXT PRIMARY KEY) WITHOUT ROWID;
CREATE TABLE arrivals(n INTEGER PRIMARY KEY AUTOINCREMENT, message INTEGER NOT NULL UNIQUE, at INTEGER NOT NULL);
";

/// Who wrote for the first time while Mailroom was there.
const STRANGERS: &str = "CREATE TABLE strangers(email TEXT PRIMARY KEY, at INTEGER NOT NULL) WITHOUT ROWID;";

/// The columns of [`Line`].
pub(crate) const LINE: &str = "m.n, m.id, m.thread, m.at, m.size, m.from_name, m.from_email, m.others, m.subject, m.first, m.message_id, m.flags, m.kept, m.kind, m.rule";

/// One message, as its row in the copy has it.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub n: i64,
    pub id: String,
    pub thread: i64,
    /// In thousandths of a second since 1970.
    pub at: i64,
    pub size: u64,
    pub from: Address,
    pub others: Others,
    pub subject: String,
    pub first: String,
    pub message_id: String,
    pub flags: i64,
    pub kept: Kept,
    pub group: Group,
    /// Which rule sorted it.
    pub rule: i64,
}

impl Line {
    pub(crate) fn read(r: &rusqlite::Row) -> rusqlite::Result<Line> {
        Ok(Line {
            n: r.get(0)?,
            id: r.get(1)?,
            thread: r.get(2)?,
            at: r.get(3)?,
            size: r.get::<_, i64>(4)?.max(0) as u64,
            from: Address { name: r.get(5)?, email: r.get(6)? },
            others: serde_json::from_str(r.get_ref(7)?.as_str().unwrap_or("{}")).unwrap_or_default(),
            subject: r.get(8)?,
            first: r.get(9)?,
            message_id: r.get(10)?,
            flags: r.get(11)?,
            kept: match r.get::<_, i64>(12)? {
                0 => Kept::Head,
                1 => Kept::Slim,
                _ => Kept::Whole,
            },
            group: Group::from_code(r.get(13)?),
            rule: r.get(14)?,
        })
    }

    pub fn is(&self, f: i64) -> bool {
        self.flags & f != 0
    }
}

/// What the work in one transaction left to do: conversations whose rows are
/// to be worked out again.
pub(crate) struct Work<'a> {
    pub t: Transaction<'a>,
    pub places: Places,
    pub choices: Arc<Choices>,
    pub threads: BTreeSet<i64>,
    /// Addresses the person wrote to for the first time.
    written: BTreeSet<String>,
    me: String,
}

impl Store {
    /// The copy in this folder, made when there is none. The folder is
    /// readable by this person alone.
    pub fn open(folder: &Path, key: &str) -> Result<Store> {
        let _turn = turn(folder)?;
        let db = connect(&folder.join("copy.db"), &[TABLES, STRANGERS])?;
        // (The pages of a large list stay in memory.)
        db.execute_batch("PRAGMA cache_size=-16000; PRAGMA temp_store=MEMORY; PRAGMA mmap_size=268435456;")?;
        db.set_prepared_statement_cache_capacity(64);
        Ok(Store { folder: folder.to_owned(), key: key.to_owned(), me: crate::account::email(key).to_owned(), db: Mutex::new(db), choices: Mutex::default() })
    }

    /// What tells another program that something changed: it watches this
    /// file.
    pub fn marker(&self) -> PathBuf {
        self.folder.join("changed")
    }

    /// The lock for one kind of work on this account (`sync`, `fill`).
    /// None: another program is at it.
    pub fn lock(&self, work: &str) -> Result<Option<File>> {
        let f = File::create(self.folder.join(format!("{work}.lock")))?;
        match f.try_lock() {
            Ok(()) => Ok(Some(f)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e.into()),
        }
    }

    /// A provider counts what all our programs ask in a minute, and each of
    /// them counts only for itself. So one that goes on where another was
    /// filling just now waits until that minute is over: this long.
    pub(crate) fn taken_over(&self) -> Result<Option<Duration>> {
        const MINUTE: Duration = Duration::from_secs(60);
        let (file, me) = (self.folder.join("filling"), std::process::id().to_string());
        if std::fs::read_to_string(&file).is_ok_and(|who| who != me) {
            let ago = std::fs::metadata(&file)?.modified()?.elapsed().unwrap_or_default();
            if ago < MINUTE {
                return Ok(Some(MINUTE - ago));
            }
        }
        std::fs::write(&file, me)?;
        Ok(None)
    }

    /// This program fetches nothing after all, so nobody has to wait for it.
    pub(crate) fn not_taken(&self) {
        let file = self.folder.join("filling");
        if std::fs::read_to_string(&file).is_ok_and(|who| who == std::process::id().to_string()) {
            _ = std::fs::remove_file(file);
        }
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self.db.lock().unwrap().prepare_cached("SELECT value FROM meta WHERE key=?1")?.query_row([key], |r| r.get(0)).optional()?)
    }

    /// Conversations that became part of another one, in the order in which
    /// it happened, and the text to forget them by.
    pub(crate) fn renamed(&self) -> Result<Option<(String, Names)>> {
        Ok(self.meta(RENAMED)?.map(|s| (s.clone(), serde_json::from_str(&s).unwrap_or_default())))
    }

    pub(crate) fn forget_renamed(&self, said: &str) -> Result<()> {
        self.db.lock().unwrap().execute("DELETE FROM meta WHERE key=?1 AND value=?2", [RENAMED, said])?;
        Ok(())
    }

    pub fn set_meta(&self, key: &str, value: Option<&str>) -> Result<()> {
        let db = self.db.lock().unwrap();
        match value {
            Some(v) => db.execute("INSERT INTO meta VALUES(?1, ?2) ON CONFLICT DO UPDATE SET value=?2", [key, v])?,
            None => db.execute("DELETE FROM meta WHERE key=?1", [key])?,
        };
        Ok(())
    }

    /// Goes up with every change that a window could show.
    pub fn version(&self) -> Result<i64> {
        Ok(self.meta("version")?.and_then(|v| v.parse().ok()).unwrap_or(0))
    }

    pub fn places(&self) -> Result<Places> {
        read_places(&self.db.lock().unwrap())
    }

    pub fn choices(&self) -> Arc<Choices> {
        self.choices.lock().unwrap().clone()
    }

    /// What the person chose, as it is now. Mail of the senders it changed
    /// for is sorted again.
    pub fn choose(&self, new: Arc<Choices>) -> Result<()> {
        let old = std::mem::replace(&mut *self.choices.lock().unwrap(), new.clone());
        // What the copy was sorted with last. (A program that starts knows
        // nothing of before.)
        let mark = new.mark();
        if self.meta("sorted")?.as_deref() == Some(&mark) {
            return Ok(());
        }
        // (Or it was sorted with what was older than that: see `write`.)
        let all = old.is_empty() || self.meta("sorted")?.is_none();
        let senders: Vec<String> = if all { new.senders.keys().chain(old.senders.keys()).cloned().collect() } else { new.changed(&old) };
        let back = |c: &Choices| c.times.iter().filter(|t| t.back && t.account == self.key).map(|t| t.thread.clone()).collect::<Vec<_>>();
        let chosen = new.threads.keys().chain(old.threads.keys()).filter(|t| t.0 == self.key).map(|t| t.1.clone());
        let threads: BTreeSet<String> = chosen.chain(back(&new)).chain(back(&old)).collect();
        self.write(|w| {
            for s in &senders {
                w.sort_from(s)?;
            }
            for t in &threads {
                w.threads.extend(w.thread(t)?);
            }
            w.t.execute("INSERT INTO meta VALUES('sorted', ?1) ON CONFLICT DO UPDATE SET value=?1", [&mark])?;
            Ok(())
        })
    }

    /// One transaction. The conversations it touched get their rows again
    /// at its end, and whoever watches hears of it.
    pub(crate) fn write<T>(&self, f: impl FnOnce(&mut Work) -> Result<T>) -> Result<T> {
        let choices = self.choices();
        let out = {
            let mut db = self.db.lock().unwrap();
            let t = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let places = read_places(&t)?;
            // (A thread that hasn't heard yet of the newest choices sorts
            // with older ones. Whoever has them then does it again.)
            t.execute("DELETE FROM meta WHERE key='sorted' AND value<>?1", [choices.mark()])?;
            let mut w = Work { t, places, choices, threads: BTreeSet::new(), written: BTreeSet::new(), me: self.me.clone() };
            let out = f(&mut w)?;
            for who in std::mem::take(&mut w.written) {
                w.sort_from(&who)?;
            }
            for n in std::mem::take(&mut w.threads) {
                w.refresh(n)?;
            }
            w.t.execute("INSERT INTO meta VALUES('version', '1') ON CONFLICT DO UPDATE SET value=value+1", [])?;
            w.t.commit()?;
            out
        };
        // (What watches it looks at the file's time.)
        std::fs::write(self.marker(), b"")?;
        Ok(out)
    }

    /// One of Mailroom's own places, there to be used. The provider gets it
    /// with the first change that needs it.
    pub(crate) fn ours(&self, role: Role) -> Result<()> {
        let Some((_, name)) = OURS.iter().find(|o| o.0 == role) else { return Ok(()) };
        if self.places()?.role(role).is_some() {
            return Ok(());
        }
        self.write(|w| {
            let alone = w.places.role(Role::Archive).is_some();
            let p = Place { id: format!("{TO_MAKE}{name}"), name: (*name).into(), role, alone, shown: Default::default(), unlisted: false, colour: None };
            w.t.execute(
                "INSERT INTO places SELECT max(coalesce(max(n), 0) + 1, ?1), ?2, ?3, coalesce(max(position), 0) + 1 FROM places WHERE true ON CONFLICT DO NOTHING",
                params![FIRST, p.id, serde_json::to_string(&p).unwrap_or_default()],
            )?;
            w.places = read_places(&w.t)?;
            Ok(())
        })
    }

    /// The provider has it now, under another ID.
    pub(crate) fn made(&self, name: &str, p: &Place) -> Result<()> {
        let mut all: Vec<Place> = self.places()?.all.into_iter().map(|p| p.1).filter(|p| !p.id.starts_with(TO_MAKE)).collect();
        // (The next list of theirs says what it is like, and where it stands.)
        all.push(Place { name: name.into(), role: Role::Own, ..p.clone() });
        self.keep_places(&all)
    }

    /// Places that have another ID now, before and after. What waits in the
    /// queue names them by it too.
    pub(crate) fn other_ids(&self, pairs: &[(String, String)]) -> Result<()> {
        if pairs.is_empty() {
            return Ok(());
        }
        let now = |id: &String| pairs.iter().find(|p| p.0 == *id).map_or_else(|| id.clone(), |p| p.1.clone());
        self.write(|w| {
            for (n, p) in w.places.all.clone() {
                let id = now(&p.id);
                if id != p.id {
                    w.t.execute("UPDATE places SET id=?2, json=?3 WHERE n=?1", params![n, id, serde_json::to_string(&Place { id: id.clone(), ..p }).unwrap_or_default()])?;
                }
            }
            let waiting: Vec<(i64, String)> = w.t.prepare("SELECT n, mark FROM changes")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            for (n, said) in waiting {
                let Ok(m) = serde_json::from_str::<Mark>(&said) else { continue };
                let m = Mark { add: m.add.iter().map(now).collect(), remove: m.remove.iter().map(now).collect(), ..m };
                w.t.execute("UPDATE changes SET mark=?2 WHERE n=?1", params![n, serde_json::to_string(&m).unwrap_or_default()])?;
            }
            let mut all: Names = w.t.query_row("SELECT value FROM meta WHERE key=?1", [CALLED], |r| r.get::<_, String>(0)).optional()?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
            all.extend(pairs.iter().cloned());
            // (Who still names one by its first ID does so for a short time.)
            let all = &all[all.len().saturating_sub(200)..];
            w.t.execute("INSERT INTO meta VALUES(?1, ?2) ON CONFLICT DO UPDATE SET value=?2", [CALLED, &serde_json::to_string(all).unwrap_or_default()])?;
            w.places = read_places(&w.t)?;
            Ok(())
        })
    }

    /// The provider's places, all of them.
    pub fn keep_places(&self, places: &[Place]) -> Result<()> {
        // Which ones are Mailroom's own, their names say.
        let role = |p: &Place| OURS.iter().find(|o| p.role == Role::Own && o.1 == p.name).map_or(p.role, |o| o.0);
        let places: Vec<Place> = places.iter().map(|p| Place { role: role(p), ..p.clone() }).collect();
        let waits = |p: &Place| p.id.starts_with(TO_MAKE);
        if self.places()?.all.iter().map(|p| &p.1).filter(|p| !waits(p)).eq(&places) {
            return Ok(());
        }
        self.write(|w| {
            // One that was used before the provider had it is this one.
            for p in &places {
                w.t.execute("UPDATE OR IGNORE places SET id=?1 WHERE id=?2", [&p.id, &format!("{TO_MAKE}{}", p.name)])?;
            }
            let mut next = w.t.query_row("SELECT max(n) + 1 FROM places", [], |r| r.get::<_, Option<i64>>(0))?.unwrap_or(FIRST);
            for (i, p) in places.iter().enumerate() {
                let json = serde_json::to_string(p).unwrap_or_default();
                let known = w.t.execute("UPDATE places SET json=?2, position=?3 WHERE id=?1", params![p.id, json, i as i64])?;
                if known == 0 {
                    w.t.execute("INSERT INTO places VALUES(?1, ?2, ?3, ?4)", params![next, p.id, json, i as i64])?;
                    next += 1;
                }
            }
            // A label that is gone is gone from every message too: that is
            // what deleting one means.
            for (n, p) in w.places.all.clone() {
                if !waits(&p) && !places.iter().any(|q| q.id == p.id) {
                    let on: Vec<(i64, i64, String)> = {
                        let mut s = w.t.prepare_cached("SELECT m.n, m.thread, m.said FROM messages m JOIN placed p ON p.message=m.n WHERE p.place=?1")?;
                        s.query_map([n], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?
                    };
                    for (m, thread, said) in on {
                        let mut said = numbers(&said);
                        said.remove(&n);
                        w.t.execute("UPDATE messages SET said=?2 WHERE n=?1", params![m, written(&said)])?;
                        w.t.execute("DELETE FROM placed WHERE message=?1 AND place=?2", [m, n])?;
                        w.threads.insert(thread);
                    }
                    w.t.execute("DELETE FROM places WHERE n=?1", [n])?;
                }
            }
            w.places = read_places(&w.t)?;
            Ok(())
        })
    }

    /// Answers about messages: what is new is added, what is known brought
    /// up to date, and what they don't have any more goes.
    pub fn keep(&self, got: &[Got]) -> Result<()> {
        if got.is_empty() {
            return Ok(());
        }
        // (Reading them takes the longest, and needs no lock.)
        let read: Vec<(&Message, Read)> = got.iter().filter_map(|g| if let Got::Here(m) = g { Some((&**m, Read::of(m))) } else { None }).collect();
        self.write(|w| {
            for g in got {
                if let Got::Gone(id) = g {
                    w.gone(id)?;
                }
            }
            for (m, r) in read {
                w.keep(m, r)?;
                w.t.prepare_cached("DELETE FROM wanted WHERE id=?1 AND how<=?2")?.execute(params![m.id, how(&m.raw)])?;
            }
            Ok(())
        })
    }

    /// What the person writes, as a message of the copy: in the place of
    /// `old`, under which it was here before. The conversation stays the same
    /// one when the provider gives it another name.
    pub(crate) fn put(&self, old: &str, m: &Message) -> Result<()> {
        let read = Read::of(m);
        self.write(|w| {
            if old != m.id {
                if old.starts_with(LOCAL) && w.thread(&m.thread)?.is_none() {
                    w.t.execute("UPDATE threads SET id=?2 WHERE id=?1", [old, &m.thread])?;
                }
                w.gone(old)?;
            }
            w.keep(m, read)
        })
    }

    /// Takes a message out of the copy.
    pub fn take_out(&self, id: &str) -> Result<()> {
        self.write(|w| w.gone(id))
    }

    /// The bytes of a message, and whether some of its files stayed away.
    pub fn raw(&self, n: i64) -> Result<Option<(Vec<u8>, bool)>> {
        let db = self.db.lock().unwrap();
        let found: Option<(Vec<u8>, i64)> =
            db.prepare_cached("SELECT b.raw, m.kept FROM bodies b JOIN messages m ON m.n=b.n WHERE b.n=?1")?.query_row([n], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let Some((packed, kept)) = found else { return Ok(None) };
        Ok(Some((zstd::decode_all(&packed[..])?, kept == Kept::Slim as i64)))
    }

    /// Reads some of the mail again that a Mailroom from before `READS` had
    /// read. False: none is left.
    pub(crate) fn read_again(&self) -> Result<bool> {
        let mark = self.meta("read")?.unwrap_or_default();
        let upto: i64 = match mark.split_once(' ') {
            None if mark == READS => return Ok(false),
            Some((READS, n)) => n.parse().unwrap_or(0),
            _ => 0,
        };
        let some: Vec<(i64, Vec<u8>, i64)> = {
            let db = self.db.lock().unwrap();
            let mut s = db.prepare_cached("SELECT b.n, b.raw, m.kept FROM bodies b JOIN messages m ON m.n=b.n WHERE b.n>?1 ORDER BY b.n LIMIT 50")?;
            s.query_map([upto], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?
        };
        let Some(last) = some.last().map(|s| s.0) else {
            self.set_meta("read", Some(READS))?;
            return Ok(false);
        };
        let mut read = Vec::new();
        for (n, packed, kept) in some {
            let kept = if kept == Kept::Slim as i64 { Kept::Slim } else { Kept::Whole };
            read.push((n, kept, Read::whole(&zstd::decode_all(&packed[..])?, kept)));
        }
        self.write(|w| {
            for (n, kept, r) in read {
                w.again(n, kept, r)?;
            }
            Ok(())
        })?;
        self.set_meta("read", Some(&format!("{READS} {last}")))?;
        Ok(true)
    }

    /// The address of ours that wrote to someone last, and when.
    pub fn wrote_from(&self, email: &str) -> Result<Option<(Address, i64)>> {
        let like = format!("%\"e\":{}%", serde_json::to_string(email).unwrap_or_default().replace(['%', '_'], ""));
        let db = self.db.lock().unwrap();
        // (Looking through all mail for someone who never got any takes long.)
        let mut s = db.prepare_cached(
            "SELECT from_name, from_email, at, others FROM messages WHERE EXISTS(SELECT 1 FROM people WHERE email=?4 AND wrote>0) AND flags & ?1 = ?2 AND others LIKE ?3 ORDER BY at DESC LIMIT 8",
        )?;
        let found = s.query_map(params![flag::MINE | flag::DRAFT, flag::MINE, like, email], |r| Ok((Address { name: r.get(0)?, email: r.get(1)? }, r.get::<_, i64>(2)?, r.get::<_, String>(3)?)))?;
        for f in found {
            let (from, at, others) = f?;
            let o: Others = serde_json::from_str(&others).unwrap_or_default();
            if o.to.iter().chain(&o.cc).chain(&o.bcc).any(|a| a.email == email) {
                return Ok(Some((from, at)));
            }
        }
        Ok(None)
    }

    /// Whether mail went to or came from this address, and all addresses the
    /// person wrote to.
    pub fn knows(&self, email: &str) -> Result<bool> {
        Ok(self.db.lock().unwrap().prepare_cached("SELECT EXISTS(SELECT 1 FROM people WHERE email=?1)")?.query_row([email], |r| r.get(0))?)
    }

    /// Everyone the person wrote to, with the names they go by.
    pub fn written(&self) -> Result<Vec<Address>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT name, email FROM people WHERE wrote>0 ORDER BY wrote DESC, email")?;
        Ok(s.query_map([], |r| Ok(Address { name: r.get(0)?, email: r.get(1)? }))?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn wrote_to(&self) -> Result<Vec<String>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT email FROM people WHERE wrote>0")?;
        Ok(s.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// The addresses that the person can send from, as the provider last
    /// said. One at least: the account's own.
    pub fn aliases(&self) -> Result<Vec<crate::provider::Alias>> {
        let kept: Vec<crate::provider::Alias> = self.meta("aliases")?.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        if !kept.is_empty() {
            return Ok(kept);
        }
        let name: Option<String> =
            self.db.lock().unwrap().prepare_cached("SELECT from_name FROM messages WHERE from_email=?1 AND from_name<>'' ORDER BY at DESC LIMIT 1")?.query_row([&self.me], |r| r.get(0)).optional()?;
        Ok(vec![crate::provider::Alias { who: Address::new(name.as_deref().unwrap_or(""), &self.me), reply_to: None, signature: String::new(), usual: true }])
    }

    pub fn set_aliases(&self, all: &[crate::provider::Alias]) -> Result<()> {
        self.set_meta("aliases", Some(&serde_json::to_string(all).unwrap_or_default()))
    }

    /// Which of these messages aren't here, or not as much of them.
    pub fn missing(&self, ids: &[String], least: Kept) -> Result<Vec<String>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT kept FROM messages WHERE id=?1")?;
        let mut out = Vec::new();
        for id in ids {
            let kept: Option<i64> = s.query_row([id], |r| r.get(0)).optional()?;
            if kept.is_none_or(|k| k < least as i64) {
                out.push(id.clone());
            }
        }
        Ok(out)
    }

    /// A file of a message that was fetched later, so that it needn't be
    /// again.
    pub fn file_path(&self, message: &str, part: &str) -> PathBuf {
        let safe = |s: &str| s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("_{b:02x}") }).collect::<String>();
        self.folder.join("files").join(format!("{}-{}", safe(message), safe(part)))
    }

    pub fn keep_file(&self, message: &str, part: &str, bytes: &[u8]) -> Result<PathBuf> {
        let path = self.file_path(message, part);
        private(path.parent().unwrap_or(&self.folder))?;
        let half = path.with_extension("half");
        std::fs::write(&half, bytes)?;
        std::fs::rename(&half, &path)?;
        Ok(path)
    }
}

/// How much a `wanted` message got with this.
fn how(raw: &Raw) -> i64 {
    match raw {
        Raw::Nothing => -1,
        Raw::Head(_) => 0,
        Raw::Slim(_) | Raw::Whole(_) => 2,
    }
}

/// The folder of an account's copy, made when it isn't there, and one program
/// at a time from here: SQLite waits for nobody when it begins to share a
/// file, so of the window and the service that open a new one together, one
/// would be told that it is locked.
pub fn turn(folder: &Path) -> Result<File> {
    private(folder)?;
    let turn = File::create(folder.join("copy.lock"))?;
    turn.lock()?;
    Ok(turn)
}

/// Takes an account's copy away for good. It gets another name first, so that
/// nobody opens half of one. What an earlier time left goes too.
pub fn discard(folder: &Path) -> std::io::Result<()> {
    const GONE: &str = ".gone-";
    let Some(all) = folder.parent() else { return Ok(()) };
    let at = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
    let name = format!("{GONE}{}-{at}", std::process::id());
    match std::fs::rename(folder, all.join(name)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    for f in std::fs::read_dir(all)?.flatten().filter(|f| f.file_name().to_string_lossy().starts_with(GONE)) {
        // (Two programs can be at it.)
        match std::fs::remove_dir_all(f.path()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// A folder that only this person can look into.
pub(crate) fn private(folder: &Path) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    Ok(std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))?)
}

/// Opens a file of ours. Each step brings it from one format to the next,
/// and the first makes a new one.
pub(crate) fn connect(path: &Path, steps: &[&str]) -> Result<Connection> {
    use std::os::unix::fs::PermissionsExt as _;
    let db = Connection::open(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    db.busy_timeout(Duration::from_secs(10))?;
    let has: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let Some(rest) = usize::try_from(has).ok().and_then(|h| steps.get(h..)) else { return Err(Trouble::Newer) };
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")?;
    if !rest.is_empty() {
        db.execute_batch(&format!("BEGIN IMMEDIATE; {} PRAGMA user_version={}; COMMIT;", rest.concat(), steps.len()))?;
    }
    Ok(db)
}

fn read_places(db: &Connection) -> Result<Places> {
    let mut s = db.prepare_cached("SELECT n, json FROM places ORDER BY position")?;
    let all = s.query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?.collect::<rusqlite::Result<Vec<(i64, String)>>>()?;
    Ok(Places { all: all.into_iter().filter_map(|(n, j)| Some((n, serde_json::from_str(&j).ok()?))).collect() })
}

pub(crate) fn numbers(s: &str) -> BTreeSet<i64> {
    s.split(' ').filter_map(|n| n.parse().ok()).collect()
}

fn written(n: &BTreeSet<i64>) -> String {
    n.iter().map(i64::to_string).collect::<Vec<_>>().join(" ")
}

/// A message's words, read before the copy is locked.
struct Read {
    head: Option<Head>,
    mail: Option<Whole>,
}

struct Whole {
    first: String,
    words: String,
    files: String,
    has_file: bool,
    invite: bool,
    packed: Vec<u8>,
    kept: Kept,
}

impl Read {
    fn of(m: &Message) -> Read {
        let (raw, kept) = match &m.raw {
            Raw::Nothing => return Read { head: None, mail: None },
            Raw::Head(h) => return Read { head: Some(Head::read(h)), mail: None },
            Raw::Whole(r) => (r, Kept::Whole),
            Raw::Slim(r) => (r, Kept::Slim),
        };
        Read::whole(raw, kept)
    }

    fn whole(raw: &[u8], kept: Kept) -> Read {
        let mail = Mail::read(raw, kept == Kept::Slim);
        let files: Vec<&str> = mail.files.iter().map(|f| f.name.as_str()).collect();
        let whole = Whole {
            first: mail.first(),
            words: mail.words(),
            files: files.join("\n"),
            // (The invitation itself isn't a file to anyone.)
            has_file: mail.files.iter().any(|f| !(mail.invite && f.name.ends_with(".ics"))),
            invite: mail.invite,
            packed: zstd::encode_all(raw, 3).unwrap_or_default(),
            kept,
        };
        Read { head: Some(mail.head), mail: Some(whole) }
    }
}

impl Work<'_> {
    /// The number of a conversation.
    pub fn thread(&self, id: &str) -> Result<Option<i64>> {
        Ok(self.t.prepare_cached("SELECT n FROM threads WHERE id=?1")?.query_row([id], |r| r.get(0)).optional()?)
    }

    pub fn message(&self, id: &str) -> Result<Option<i64>> {
        Ok(self.t.prepare_cached("SELECT n FROM messages WHERE id=?1")?.query_row([id], |r| r.get(0)).optional()?)
    }

    /// The number of a message that wasn't here before.
    fn keep(&mut self, m: &Message, r: Read) -> Result<()> {
        let said: BTreeSet<i64> = m.places.iter().filter_map(|p| self.places.number(p)).collect();
        let said_flags = if m.unread { flag::UNREAD } else { 0 } | if m.starred { flag::STARRED } else { 0 };
        let known: Option<(i64, i64, i64)> = self.t.prepare_cached("SELECT n, kept, flags FROM messages WHERE id=?1")?.query_row([&m.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
        let better = r.mail.as_ref().map_or(0, |w| w.kept as i64);
        if let Some((n, kept, _)) = known {
            self.t.prepare_cached("UPDATE messages SET said=?2, said_flags=?3 WHERE n=?1")?.execute(params![n, written(&said), said_flags])?;
            if r.mail.is_none() || better < kept {
                self.settle(n)?;
                return Ok(());
            }
        }
        // Where it is and nothing else, of a message that isn't here.
        let Some(head) = r.head else { return Ok(()) };
        let role = |role| self.places.role(role).is_some_and(|p| said.contains(&p.0));
        let draft = role(Role::Drafts);
        let mine = !draft && (role(Role::Sent) || head.from.email == self.me);
        let mut facts = 0;
        for (yes, f) in [
            (draft, flag::DRAFT),
            (mine, flag::MINE),
            (head.list, flag::LIST),
            (!head.in_reply_to.is_empty(), flag::ANSWER),
            (head.auto, flag::AUTO),
            // (Without the whole message its kind is the best sign.)
            (r.mail.as_ref().map_or(head.mixed, |w| w.has_file), flag::FILE),
            (r.mail.as_ref().is_some_and(|w| w.invite), flag::INVITE),
        ] {
            facts |= if yes { f } else { 0 };
        }
        let everyone = |l: &[Address]| l.iter().map(|a| format!("{} {}", a.name, a.email)).collect::<Vec<_>>().join("\n");
        let all: Vec<Address> = head.to.iter().chain(&head.cc).chain(&head.bcc).cloned().collect();
        let (sender, others_words) = (everyone(std::slice::from_ref(&head.from)), everyone(&all));
        let others = serde_json::to_string(&Others { to: head.to, cc: head.cc, bcc: head.bcc, reply_to: head.reply_to }).unwrap_or_default();
        let first = r.mail.as_ref().map_or_else(|| crate::mail::line(&m.snippet), |w| w.first.clone());
        self.t.prepare_cached("INSERT INTO threads(id) VALUES(?1) ON CONFLICT DO NOTHING")?.execute([&m.thread])?;
        let thread = self.thread(&m.thread)?.unwrap_or(0);
        let n = known.map(|k| k.0);
        self.t
            .prepare_cached(
                "INSERT INTO messages VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, 0, 0)
                 ON CONFLICT(id) DO UPDATE SET thread=?3, at=?4, size=?5, from_name=?6, from_email=?7, others=?8, subject=?9, first=?10, message_id=?11, said=?12, said_flags=?13, flags=?14, kept=?15",
            )?
            .execute(params![n, m.id, thread, m.at, m.size as i64, head.from.name, head.from.email, others, head.subject, first, head.message_id, written(&said), said_flags, facts, better])?;
        let n = match n {
            Some(n) => n,
            None => self.t.last_insert_rowid(),
        };
        let empty = String::new();
        let (text, files) = r.mail.as_ref().map_or((&first, &empty), |w| (&w.words, &w.files));
        if known.is_some() {
            self.t.prepare_cached("DELETE FROM words WHERE rowid=?1")?.execute([n])?;
        }
        self.t.prepare_cached("INSERT INTO words(rowid, sender, others, subject, text, files) VALUES(?1, ?2, ?3, ?4, ?5, ?6)")?.execute(params![n, sender, others_words, head.subject, text, files])?;
        if let Some(w) = &r.mail {
            self.t.prepare_cached("INSERT OR REPLACE INTO bodies VALUES(?1, ?2)")?.execute(params![n, w.packed])?;
        }
        if known.is_none() {
            self.met(&head.from, &all, mine, draft, m.at)?;
        }
        self.settle(n)?;
        self.sort(n)
    }

    /// The same message, read anew. Where it is and its marks are as the
    /// copy has them now.
    fn again(&mut self, n: i64, kept: Kept, r: Read) -> Result<()> {
        let found: Option<(String, String, i64, i64, String, i64)> = self
            .t
            .prepare_cached("SELECT m.id, t.id, m.at, m.size, m.said, m.said_flags FROM messages m JOIN threads t ON t.n=m.thread WHERE m.n=?1 AND m.kept=?2")?
            .query_row([n, kept as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
            .optional()?;
        // (It went, or only its large files did, in the meantime.)
        let Some((id, thread, at, size, said, flags)) = found else { return Ok(()) };
        let places = numbers(&said).iter().filter_map(|p| Some(self.places.get(*p)?.id.clone())).collect();
        let m = Message { id, thread, at, size: size.max(0) as u64, places, unread: flags & flag::UNREAD != 0, starred: flags & flag::STARRED != 0, snippet: String::new(), raw: Raw::Nothing };
        self.keep(&m, r)
    }

    /// Remembers who writes to whom.
    fn met(&mut self, from: &Address, to: &[Address], mine: bool, draft: bool, at: i64) -> Result<()> {
        let mut s = self.t.prepare_cached(
            "INSERT INTO people VALUES(?1, ?2, ?3, ?4, ?5) ON CONFLICT DO UPDATE SET wrote=wrote+?3, got=got+?4, name=CASE WHEN ?2='' OR last>?5 THEN name ELSE ?2 END, last=max(last, ?5) RETURNING wrote",
        )?;
        if draft {
            return Ok(());
        }
        if !mine {
            s.query_row(params![from.email, from.name, 0, 1, at], |_| Ok(()))?;
            return Ok(());
        }
        for a in to.iter().filter(|a| a.email != self.me) {
            let wrote: i64 = s.query_row(params![a.email, a.name, 1, 0, at], |r| r.get(0))?;
            if wrote == 1 {
                self.written.insert(a.email.clone());
            }
        }
        Ok(())
    }

    /// Works out where a message is and what marks it has: what the
    /// provider said, with what still has to be sent laid over it.
    pub fn settle(&mut self, n: i64) -> Result<()> {
        let found: Option<(i64, String, i64, i64)> =
            self.t.prepare_cached("SELECT thread, said, said_flags, flags FROM messages WHERE n=?1")?.query_row([n], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).optional()?;
        let Some((thread, said, said_flags, had)) = found else { return Ok(()) };
        let (mut at, mut flags) = (numbers(&said), said_flags);
        let marks: Vec<String> = {
            let mut s = self.t.prepare_cached("SELECT c.mark FROM changing g JOIN changes c ON c.n=g.change WHERE g.message=?1 ORDER BY c.n")?;
            s.query_map([n], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        for m in marks.iter().filter_map(|m| serde_json::from_str::<Mark>(m).ok()) {
            self.places.mark(&mut at, &m);
            flags = marked(flags, &m);
        }
        let before: BTreeSet<i64> = {
            let mut s = self.t.prepare_cached("SELECT place FROM placed WHERE message=?1")?;
            s.query_map([n], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        for p in before.difference(&at) {
            self.t.prepare_cached("DELETE FROM placed WHERE message=?1 AND place=?2")?.execute([n, *p])?;
        }
        for p in at.difference(&before) {
            self.t.prepare_cached("INSERT INTO placed VALUES(?1, ?2)")?.execute([n, *p])?;
        }
        let now = (had & !flag::SAID) | flags;
        if now != had {
            self.t.prepare_cached("UPDATE messages SET flags=?2 WHERE n=?1")?.execute([n, now])?;
        }
        self.threads.insert(thread);
        Ok(())
    }

    /// What the provider said happened to a message. False: it isn't here.
    pub fn said(&mut self, id: &str, mark: &Mark) -> Result<bool> {
        let found: Option<(i64, String, i64)> = self.t.prepare_cached("SELECT n, said, said_flags FROM messages WHERE id=?1")?.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
        let Some((n, said, flags)) = found else { return Ok(false) };
        let mut at = numbers(&said);
        self.places.mark(&mut at, mark);
        self.t.prepare_cached("UPDATE messages SET said=?2, said_flags=?3 WHERE n=?1")?.execute(params![n, written(&at), marked(flags, mark)])?;
        self.settle(n)?;
        self.sort(n)?;
        Ok(true)
    }

    /// The same change with the places as they are called now. One that is
    /// gone is left out: nothing can go there or come from there any more.
    pub(crate) fn as_now(&self, mark: &Mark) -> Result<Mark> {
        let there = |id: &String| self.places.number(id).is_some();
        if mark.add.iter().chain(&mark.remove).all(there) {
            return Ok(mark.clone());
        }
        let all: Names = self.t.query_row("SELECT value FROM meta WHERE key=?1", [CALLED], |r| r.get::<_, String>(0)).optional()?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let now = |id: &String| {
            let mut id = id.clone();
            for (old, new) in &all {
                if !there(&id) && *old == id {
                    id.clone_from(new);
                }
            }
            there(&id).then_some(id)
        };
        Ok(Mark { add: mark.add.iter().filter_map(now).collect(), remove: mark.remove.iter().filter_map(now).collect(), ..mark.clone() })
    }

    /// The conversation it belongs to, when that is another one than before:
    /// a provider can find out later that two are one.
    pub fn joins(&mut self, id: &str, thread: &str) -> Result<()> {
        let found: Option<(i64, i64)> = self
            .t
            .prepare_cached("SELECT m.n, m.thread FROM messages m JOIN threads t ON t.n=m.thread WHERE m.id=?1 AND t.id<>?2")?
            .query_row([id, thread], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let Some((n, old)) = found.filter(|_| !thread.is_empty()) else { return Ok(()) };
        self.t.prepare_cached("INSERT INTO threads(id) VALUES(?1) ON CONFLICT DO NOTHING")?.execute([thread])?;
        let new = self.thread(thread)?.unwrap_or(0);
        self.t.prepare_cached("UPDATE messages SET thread=?2 WHERE n=?1")?.execute([n, new])?;
        self.threads.extend([old, new]);
        // The last of them went over: what the person decided about it goes
        // along, at the next round of what comes back later.
        let empty: bool = self.t.prepare_cached("SELECT NOT EXISTS(SELECT 1 FROM messages WHERE thread=?1)")?.query_row([old], |r| r.get(0))?;
        if empty {
            let was: String = self.t.prepare_cached("SELECT id FROM threads WHERE n=?1")?.query_row([old], |r| r.get(0))?;
            let said: Option<String> = self.t.prepare_cached("SELECT value FROM meta WHERE key=?1")?.query_row([RENAMED], |r| r.get(0)).optional()?;
            let mut all: Names = said.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
            all.push((was, thread.to_owned()));
            self.t.prepare_cached("INSERT INTO meta VALUES(?1, ?2) ON CONFLICT DO UPDATE SET value=?2")?.execute([RENAMED, &serde_json::to_string(&all).unwrap_or_default()])?;
        }
        Ok(())
    }

    /// These wrote for the first time. One who writes again isn't new any
    /// more, unless they are held until the person decides.
    pub fn meet_strangers(&mut self, who: &[String], now: i64) -> Result<()> {
        for e in who {
            let new = self.t.prepare_cached("INSERT OR IGNORE INTO strangers VALUES(?1, ?2)")?.execute(params![e, now])? > 0;
            if !new && !self.choices.hold(&self.me).holds() {
                self.t.execute("DELETE FROM strangers WHERE email=?1", [e])?;
            }
            self.sort_from(e)?;
        }
        Ok(())
    }

    /// What the arrival of a message means for where things are: a blocked
    /// sender's goes to Trash, one in a muted conversation leaves the inbox,
    /// and one in a snoozed conversation brings that back.
    pub fn arrives(&mut self, id: &str, now: i64) -> Result<()> {
        let found: Option<(i64, i64, i64, String)> =
            self.t.prepare_cached("SELECT n, thread, flags, from_email FROM messages WHERE id=?1")?.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).optional()?;
        let Some((n, thread, _, from)) = found.filter(|f| f.2 & (flag::MINE | flag::DRAFT) == 0) else { return Ok(()) };
        let number = |r: Role| self.places.role(r).map(|p| p.0);
        let of = |r: Role| self.places.role(r).map(|p| p.1.id.clone()).into_iter().collect::<Vec<String>>();
        let there = |thread: i64, place: Option<i64>| -> Result<Vec<i64>> {
            let mut s = self.t.prepare_cached("SELECT m.n FROM messages m JOIN placed p ON p.message=m.n AND p.place=?2 WHERE m.thread=?1 AND m.flags & ?3 = 0")?;
            Ok(s.query_map(params![thread, place, flag::DRAFT], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
        };
        let here = |r: Role| Ok::<bool, Trouble>(there(thread, number(r))?.contains(&n));
        if here(Role::Trash)? || here(Role::Spam)? {
            return Ok(());
        }
        let mut edits = Vec::new();
        if self.choices.is_blocked(&from) {
            edits.push(Edit { messages: vec![n], mark: crate::queue::trashed(&self.places) });
        } else {
            if !there(thread, number(Role::Muted))?.is_empty() {
                edits.push(Edit { messages: vec![n], mark: Mark { remove: of(Role::Inbox), ..Mark::default() } });
            }
            let waits = there(thread, number(Role::Snoozed))?;
            if !waits.is_empty() {
                edits.push(Edit { messages: waits, mark: Mark { add: of(Role::Inbox), remove: of(Role::Snoozed), ..Mark::default() } });
            }
        }
        for e in edits {
            crate::queue::queue(self, &e, now, &mut BTreeMap::new())?;
        }
        Ok(())
    }

    /// The provider doesn't have it any more, and said so.
    pub fn gone(&mut self, id: &str) -> Result<()> {
        self.t.prepare_cached("DELETE FROM wanted WHERE id=?1")?.execute([id])?;
        let Some(n) = self.message(id)? else { return Ok(()) };
        let thread: i64 = self.t.query_row("SELECT thread FROM messages WHERE n=?1", [n], |r| r.get(0))?;
        for table in ["messages WHERE n", "bodies WHERE n", "words WHERE rowid", "placed WHERE message", "changing WHERE message", "arrivals WHERE message"] {
            self.t.prepare_cached(&format!("DELETE FROM {table}=?1"))?.execute([n])?;
        }
        // (A change of nothing has nothing left to say.)
        self.t.execute("DELETE FROM changes WHERE n NOT IN (SELECT change FROM changing)", [])?;
        self.threads.insert(thread);
        Ok(())
    }

    /// Sorts a message by the rules.
    fn sort(&mut self, n: i64) -> Result<()> {
        let (from, flags): (String, i64) = self.t.prepare_cached("SELECT from_email, flags FROM messages WHERE n=?1")?.query_row([n], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let wrote: Option<i64> = self.t.prepare_cached("SELECT wrote FROM people WHERE email=?1")?.query_row([&from], |r| r.get(0)).optional()?;
        let at: Vec<i64> = {
            let mut s = self.t.prepare_cached("SELECT place FROM placed WHERE message=?1")?;
            s.query_map([n], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        let sorted = self.places.all.iter().any(|p| matches!(p.1.role, Role::Category(_)));
        let category = at.iter().find_map(|p| match self.places.get(*p)?.role {
            Role::Category(c) => Some(c),
            _ => None,
        });
        let (group, rule) = sort(&Facts {
            chosen: self.choices.senders.get(&from).and_then(|c| c.group),
            written: wrote.is_some_and(|w| w > 0) || flags & flag::MINE != 0,
            invite: flags & flag::INVITE != 0,
            category,
            list: flags & flag::LIST != 0,
            machine: !sorted && (flags & flag::AUTO != 0 || crate::sort::is_machine(&from)),
        });
        self.t.prepare_cached("UPDATE messages SET kind=?2, rule=?3 WHERE n=?1")?.execute([n, group.code(), rule])?;
        Ok(())
    }

    /// Sorts everything of a sender again.
    pub fn sort_from(&mut self, email: &str) -> Result<()> {
        let all: Vec<(i64, i64)> = {
            let mut s = self.t.prepare_cached("SELECT n, thread FROM messages WHERE from_email=?1")?;
            s.query_map([email], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
        };
        for (n, thread) in all {
            self.sort(n)?;
            self.threads.insert(thread);
        }
        Ok(())
    }

    /// Everyone who wrote in it is a stranger, and nobody decided about them.
    fn is_new<'a>(&self, senders: impl Iterator<Item = &'a str>) -> Result<bool> {
        let mut s = self.t.prepare_cached("SELECT EXISTS(SELECT 1 FROM strangers WHERE email=?1) AND NOT EXISTS(SELECT 1 FROM people WHERE email=?1 AND wrote>0)")?;
        let mut any = false;
        for e in senders {
            if self.choices.senders.get(e).is_some_and(|c| c.is_let_in() || c.is_blocked()) || !s.query_row([e], |r| r.get(0))? {
                return Ok(false);
            }
            any = true;
        }
        Ok(any)
    }

    /// Works out a conversation's rows: one for each place that it is in.
    fn refresh(&mut self, thread: i64) -> Result<()> {
        struct One {
            at: i64,
            flags: i64,
            kind: i64,
            rule: i64,
            from: String,
            places: Vec<i64>,
        }
        let mut all: Vec<One> = {
            let mut s = self.t.prepare_cached(
                "SELECT m.at, m.flags, m.kind, m.rule, m.from_email, (SELECT group_concat(place, ' ') FROM placed WHERE message=m.n) FROM messages m WHERE m.thread=?1 ORDER BY m.at, m.n",
            )?;
            s.query_map([thread], |r| {
                Ok(One {
                    at: r.get(0)?,
                    flags: r.get(1)?,
                    kind: r.get(2)?,
                    rule: r.get(3)?,
                    from: r.get(4)?,
                    places: r.get::<_, Option<String>>(5)?.map(|p| numbers(&p).into_iter().collect()).unwrap_or_default(),
                })
            })?
            .collect::<rusqlite::Result<_>>()?
        };
        if all.is_empty() {
            self.t.execute("DELETE FROM rows WHERE thread=?1", [thread])?;
            self.t.execute("DELETE FROM threads WHERE n=?1", [thread])?;
            return Ok(());
        }
        // The newest that came in decides what kind it is. Once the person
        // has answered, it is people's mail.
        let theirs = || all.iter().rev().filter(|m| m.flags & (flag::MINE | flag::DRAFT) == 0);
        let newest = theirs().next();
        let mut kind = newest.map_or(Group::People.code(), |m| m.kind);
        if newest.is_some_and(|m| m.rule != 1) && all.iter().any(|m| m.flags & flag::MINE != 0) {
            kind = Group::People.code();
        }
        let id: String = self.t.prepare_cached("SELECT id FROM threads WHERE n=?1")?.query_row([thread], |r| r.get(0))?;
        if self.choices.is_first(&self.me, &id, theirs().map(|m| m.from.as_str())) {
            kind = Group::Priority.code();
        }
        let inbox = self.places.role(Role::Inbox).map(|p| p.0);
        let shows = inbox.is_some_and(|i| all.iter().any(|m| m.places.contains(&i)));
        // What came back by itself stands on top, and never behind the line
        // of a group.
        let back = self.choices.back(&self.me, &id).filter(|_| shows).map(|s| s * 1000);
        if back.is_some() && kind != Group::Priority.code() {
            kind = Group::People.code();
        }
        if shows && !all.iter().any(|m| m.flags & flag::MINE != 0) && self.is_new(theirs().map(|m| m.from.as_str()))? {
            kind |= NEW;
        }
        let hidden: Vec<i64> = [Role::Spam, Role::Trash].into_iter().filter_map(|r| self.places.role(r)).map(|p| p.0).collect();
        let mut rows: BTreeMap<i64, (i64, i64)> = BTreeMap::new();
        for m in &mut all {
            let out = m.places.iter().any(|p| hidden.contains(p));
            if out {
                // Mail in Trash is in no other place, whatever its labels.
                m.places.retain(|p| hidden.contains(p));
            } else {
                m.places.push(ALL);
                if m.flags & flag::STARRED != 0 {
                    m.places.push(STARRED);
                }
            }
            for p in &m.places {
                let row = rows.entry(*p).or_insert((m.at, 0));
                row.0 = row.0.max(m.at);
                row.1 |= m.flags & (flag::UNREAD | flag::STARRED | flag::FILE);
            }
        }
        if let (Some(at), Some(row)) = (back, inbox.and_then(|i| rows.get_mut(&i))) {
            row.0 = row.0.max(at);
        }
        let had: HashMap<i64, (i64, i64, i64)> = {
            let mut s = self.t.prepare_cached("SELECT place, at, kind, flags FROM rows WHERE thread=?1")?;
            s.query_map([thread], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?))))?.collect::<rusqlite::Result<_>>()?
        };
        for (p, (at, k, flags)) in &had {
            if rows.get(p).is_none_or(|r| (r.0, kind, r.1) != (*at, *k, *flags)) {
                self.t.prepare_cached("DELETE FROM rows WHERE place=?1 AND at=?2 AND thread=?3")?.execute([*p, *at, thread])?;
            }
        }
        for (p, (at, flags)) in rows {
            if had.get(&p) != Some(&(at, kind, flags)) {
                self.t.prepare_cached("INSERT INTO rows VALUES(?1, ?2, ?3, ?4, ?5)")?.execute([p, at, thread, kind, flags])?;
            }
        }
        Ok(())
    }
}

fn marked(flags: i64, m: &Mark) -> i64 {
    let set = |f: i64, bit: i64, to: Option<bool>| match to {
        Some(true) => f | bit,
        Some(false) => f & !bit,
        None => f,
    };
    set(set(flags, flag::UNREAD, m.unread), flag::STARRED, m.starred)
}
