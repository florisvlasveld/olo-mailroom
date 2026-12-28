//! The index of an account: which mail is where at the server. IMAP knows a
//! mail by its folder and a number there, and both change when it moves; here
//! each has a name that stays, and a conversation. Nothing in it is worth
//! keeping: when it is lost it is made again, with the same names.
//!
//! What happens is written down in the same step as what it leads to, so a
//! program that ends halfway misses nothing and tells nothing twice.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::Path,
    time::Duration,
};

use mailroom_engine::provider::{Event, Fault, Mark};
use olo_sync::Mutex;
use rusqlite::{Connection, OptionalExtension as _, Transaction, TransactionBehavior, params};
use sha2::{Digest as _, Sha256};

/// Another number: an older file is made again.
const VERSION: i64 = 2;
/// The most mails that one names as those before it. (Some programs name
/// every mail of a year.)
const BEFORE: usize = 60;

const TABLES: &str = "
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE folders(
  n INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE,
  validity INTEGER NOT NULL DEFAULT 0, next INTEGER NOT NULL DEFAULT 1, change INTEGER,
  mails INTEGER NOT NULL DEFAULT 0, unseen INTEGER NOT NULL DEFAULT 0,
  looked INTEGER NOT NULL DEFAULT 0, compared INTEGER NOT NULL DEFAULT 0);
CREATE TABLE mails(folder INTEGER NOT NULL, uid INTEGER NOT NULL, id TEXT NOT NULL, flags INTEGER NOT NULL, PRIMARY KEY(folder, uid)) WITHOUT ROWID;
CREATE INDEX mails_id ON mails(id);
CREATE TABLE known(id TEXT PRIMARY KEY, thread TEXT NOT NULL, at INTEGER NOT NULL, size INTEGER NOT NULL, message_id TEXT NOT NULL) WITHOUT ROWID;
CREATE INDEX known_thread ON known(thread);
CREATE INDEX known_at ON known(at);
CREATE TABLE todo(folder INTEGER NOT NULL, uid INTEGER NOT NULL, first INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(folder, uid)) WITHOUT ROWID;
CREATE INDEX todo_first ON todo(first) WHERE first;
CREATE TABLE messages(key INTEGER PRIMARY KEY);
CREATE TABLE links(key INTEGER PRIMARY KEY, parent INTEGER NOT NULL);
CREATE TABLE lost(id TEXT PRIMARY KEY, was TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE sending(id TEXT PRIMARY KEY, step INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE log(n INTEGER PRIMARY KEY AUTOINCREMENT, kind INTEGER NOT NULL, id TEXT NOT NULL, thread TEXT NOT NULL, mark TEXT NOT NULL);
";

/// The marks of a mail in one folder.
const UNREAD: i64 = 1;
const STARRED: i64 = 2;
/// Marked to be thrown away: it counts as not there.
const DELETED: i64 = 4;

/// A folder as it was at the last look.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Folder {
    pub n: i64,
    pub name: String,
    /// 0: nobody looked yet.
    pub validity: u32,
    /// The first number that wasn't given to a mail then.
    pub next: u32,
    pub change: Option<u64>,
    pub mails: u32,
    pub unseen: u32,
    /// When all its marks were compared, in seconds.
    pub compared: i64,
}

/// What a server says of a mail in a folder.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    pub uid: u32,
    pub flags: Flags,
    /// In thousandths of a second.
    pub at: i64,
    pub size: u64,
    /// The server's own names, where it has them.
    pub id: Option<String>,
    pub thread: Option<String>,
    pub message_id: String,
    pub date: String,
    /// The mails before it, the first one first.
    pub before: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Flags {
    pub unread: bool,
    pub starred: bool,
    pub deleted: bool,
}

impl Flags {
    pub fn read(words: &[&str]) -> Flags {
        let has = |f: &str| words.iter().any(|w| w.eq_ignore_ascii_case(f));
        Flags { unread: !has("\\Seen"), starred: has("\\Flagged"), deleted: has("\\Deleted") }
    }
    fn bits(self) -> i64 {
        (i64::from(self.unread) * UNREAD) | (i64::from(self.starred) * STARRED) | (i64::from(self.deleted) * DELETED)
    }
}

/// Where a mail is, and its marks: all its copies together.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct State {
    pub places: BTreeSet<String>,
    pub unread: bool,
    pub starred: bool,
    pub thread: String,
}

/// One copy of a mail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copy {
    pub folder: String,
    pub uid: u32,
    pub unread: bool,
    pub starred: bool,
}

/// What is known of a mail wherever it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    pub thread: String,
    pub at: i64,
    pub size: u64,
}

/// Which mails a list wants from here.
#[derive(Debug, Clone, Default)]
pub struct Wanted {
    pub place: Option<String>,
    /// Folders to leave out.
    pub without: Vec<String>,
    pub unread: bool,
    pub starred: bool,
    pub since: Option<i64>,
    pub until: Option<i64>,
    pub larger: Option<u64>,
}

pub struct Index {
    db: Mutex<Connection>,
    /// Which server it is about ([`Index::belong`]).
    server: Option<String>,
}

type Kept<T> = rusqlite::Result<T>;

/// A fault of this computer's, which passes or is seen in the log.
fn here(e: rusqlite::Error) -> Fault {
    tracing::warn!("the index: {e}");
    Fault::Server(500)
}

/// The number a mail's own ID stands under.
fn key(message_id: &str) -> i64 {
    let d = Sha256::digest(message_id.as_bytes());
    i64::from_be_bytes(d[..8].try_into().unwrap_or_default())
}

fn thread_of(key: i64) -> String {
    format!("{:016x}", key as u64)
}

/// The name of the conversation that begins with this mail.
pub fn conversation(message_id: &str) -> String {
    thread_of(key(message_id))
}

/// The name of a mail, for a server that has none: the same in every folder
/// and after every new count.
pub fn name(r: &Row) -> String {
    let mut h = Sha256::new();
    for part in [r.message_id.as_bytes(), r.date.as_bytes(), &r.size.to_be_bytes()] {
        h.update((part.len() as u64).to_be_bytes());
        h.update(part);
    }
    // (Without either, when it came is what is left to tell it by.)
    if r.message_id.is_empty() && r.date.is_empty() {
        h.update(r.at.to_be_bytes());
    }
    h.finalize()[..16].iter().map(|b| format!("{b:02x}")).collect()
}

fn read(path: &Path) -> Kept<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(30))?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    db.pragma_update(None, "synchronous", "NORMAL")?;
    let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version != VERSION {
        let t = Transaction::new_unchecked(&db, TransactionBehavior::Immediate)?;
        // (Two programs can begin at once: the second finds it made.)
        if t.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? != VERSION {
            let old: Vec<String> = t.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")?.query_map([], |r| r.get(0))?.collect::<Kept<_>>()?;
            for o in old {
                t.execute_batch(&format!("DROP TABLE \"{o}\""))?;
            }
            t.execute_batch(TABLES)?;
            t.pragma_update(None, "user_version", VERSION)?;
        }
        t.commit()?;
    }
    Ok(db)
}

impl Index {
    pub fn open(path: &Path) -> Result<Index, Fault> {
        use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
        let folder = path.parent().unwrap_or(Path::new("."));
        let _turn = mailroom_engine::store::turn(folder).map_err(|e| Fault::Unreachable(e.to_string()))?;
        let db = match read(path) {
            Err(e) if matches!(e.sqlite_error_code(), Some(DatabaseCorrupt | NotADatabase)) => {
                tracing::warn!("the index can't be read and is made again: {e}");
                for end in ["", "-wal", "-shm"] {
                    let mut p = path.as_os_str().to_owned();
                    p.push(end);
                    _ = std::fs::remove_file(p);
                }
                read(path)
            }
            other => other,
        };
        Ok(Index { db: Mutex::new(db.map_err(here)?), server: None })
    }

    pub(crate) fn read<T>(&self, f: impl FnOnce(&Connection) -> Kept<T>) -> Result<T, Fault> {
        f(&self.db.lock().unwrap()).map_err(here)
    }

    /// One step: all of it or nothing, with what it means for the engine.
    pub fn write<T>(&self, f: impl FnOnce(&mut Step) -> Kept<T>) -> Result<T, Fault> {
        self.step_in(&mut self.db.lock().unwrap(), f)
    }

    /// The same, and it is on the disk before this returns, whatever happens
    /// to the computer.
    pub fn surely<T>(&self, f: impl FnOnce(&mut Step) -> Kept<T>) -> Result<T, Fault> {
        let mut db = self.db.lock().unwrap();
        db.pragma_update(None, "synchronous", "FULL").map_err(here)?;
        let out = self.step_in(&mut db, f);
        db.pragma_update(None, "synchronous", "NORMAL").map_err(here)?;
        out
    }

    fn step_in<T>(&self, db: &mut Connection, f: impl FnOnce(&mut Step) -> Kept<T>) -> Result<T, Fault> {
        let go = || -> Kept<Option<T>> {
            let mut s = Step { t: db.transaction_with_behavior(TransactionBehavior::Immediate)?, was: BTreeMap::new(), new: HashSet::new() };
            if let Some(mine) = &self.server {
                let now: Option<String> = s.t.query_row("SELECT value FROM meta WHERE key='server'", [], |r| r.get(0)).optional()?;
                if now.as_ref() != Some(mine) {
                    return Ok(None);
                }
            }
            let out = f(&mut s)?;
            s.tell()?;
            s.t.commit()?;
            Ok(Some(out))
        };
        go().map_err(here)?.ok_or(Fault::Stopped)
    }

    /// From now on this is about the mail at this server. Another program of
    /// ours that still talks with the one before writes nothing in it.
    pub fn belong(&mut self, server: &str) -> Result<(), Fault> {
        self.server = None;
        let was = self.meta("server")?;
        if was.as_deref() != Some(server) {
            self.write(|s| {
                if was.is_some() {
                    s.begin_again()?;
                }
                s.set_meta("server", server)
            })?;
        }
        self.server = Some(server.to_owned());
        Ok(())
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>, Fault> {
        self.read(|db| db.prepare_cached("SELECT value FROM meta WHERE key=?1")?.query_row([key], |r| r.get(0)).optional())
    }

    pub fn folders(&self) -> Result<Vec<Folder>, Fault> {
        self.read(folders)
    }

    pub fn folder(&self, name: &str) -> Result<Option<Folder>, Fault> {
        Ok(self.folders()?.into_iter().find(|f| f.name == name))
    }

    pub fn known(&self, id: &str) -> Result<Option<Known>, Fault> {
        self.read(|db| {
            db.prepare_cached("SELECT thread, at, size FROM known WHERE id=?1")?.query_row([id], |r| Ok(Known { thread: r.get(0)?, at: r.get(1)?, size: r.get::<_, i64>(2)? as u64 })).optional()
        })
    }

    pub fn state(&self, id: &str) -> Result<Option<State>, Fault> {
        self.read(|db| state(db, id))
    }

    /// The copies of a mail that aren't marked to be thrown away.
    pub fn copies(&self, id: &str) -> Result<Vec<Copy>, Fault> {
        self.read(|db| {
            let mut s = db.prepare_cached("SELECT f.name, m.uid, m.flags FROM mails m JOIN folders f ON f.n=m.folder WHERE m.id=?1 AND m.flags & ?2 = 0 ORDER BY f.n, m.uid")?;
            s.query_map(params![id, DELETED], |r| {
                let flags: i64 = r.get(2)?;
                Ok(Copy { folder: r.get(0)?, uid: r.get(1)?, unread: flags & UNREAD != 0, starred: flags & STARRED != 0 })
            })?
            .collect()
        })
    }

    /// The mails in a folder that somebody looked at and that aren't marked to
    /// be thrown away, the highest number first.
    pub fn within(&self, folder: i64) -> Result<Vec<In>, Fault> {
        self.read(|db| {
            let mut s = db.prepare_cached("SELECT m.uid, m.id, k.thread, k.message_id FROM mails m JOIN known k ON k.id=m.id WHERE m.folder=?1 AND m.flags & ?2 = 0 ORDER BY m.uid DESC")?;
            s.query_map(params![folder, DELETED], |r| Ok(In { uid: r.get(0)?, id: r.get(1)?, thread: r.get(2)?, message_id: r.get(3)? }))?.collect()
        })
    }

    /// How far the sending of a draft came. None: nobody knows.
    pub fn sending(&self, id: &str) -> Result<Option<Sending>, Fault> {
        let n: Option<i64> = self.read(|db| db.prepare_cached("SELECT step FROM sending WHERE id=?1")?.query_row([id], |r| r.get(0)).optional())?;
        Ok(n.and_then(|n| [Sending::Kept, Sending::Begun, Sending::Taken].into_iter().find(|s| *s as i64 == n)))
    }

    /// The mails of a conversation, the oldest first.
    pub fn thread(&self, thread: &str) -> Result<Vec<String>, Fault> {
        self.read(|db| {
            let mut s = db.prepare_cached("SELECT id FROM known k WHERE thread=?1 AND EXISTS(SELECT 1 FROM mails WHERE id=k.id AND flags & ?2 = 0) ORDER BY at, id")?;
            s.query_map(params![thread, DELETED], |r| r.get(0))?.collect()
        })
    }

    /// Whether a mail with this ID of its own was seen.
    pub fn has_message(&self, message_id: &str) -> Result<bool, Fault> {
        self.read(|db| db.prepare_cached("SELECT EXISTS(SELECT 1 FROM messages WHERE key=?1)")?.query_row([key(message_id)], |r| r.get(0)))
    }

    /// Mails that nobody looked at yet, those that are asked for before the
    /// others, and the newest first.
    pub fn todo(&self, asked: bool, most: usize) -> Result<Option<(Folder, Vec<u32>)>, Fault> {
        self.read(|db| {
            let of = if asked { "WHERE first" } else { "" };
            let found: Option<i64> = db.prepare_cached(&format!("SELECT folder FROM todo {of} ORDER BY first DESC, folder LIMIT 1"))?.query_row([], |r| r.get(0)).optional()?;
            let Some(n) = found else { return Ok(None) };
            let Some(f) = folders(db)?.into_iter().find(|f| f.n == n) else { return Ok(None) };
            let and = if asked { "AND first" } else { "" };
            let mut s = db.prepare_cached(&format!("SELECT uid FROM todo WHERE folder=?1 {and} ORDER BY uid DESC LIMIT ?2"))?;
            let uids = s.query_map(params![n, most as i64], |r| r.get(0))?.collect::<Kept<_>>()?;
            Ok(Some((f, uids)))
        })
    }

    /// Which of these nobody looked at yet.
    pub fn unread_of(&self, folder: i64, uids: &[u32]) -> Result<Vec<u32>, Fault> {
        self.read(|db| {
            let mut s = db.prepare_cached("SELECT EXISTS(SELECT 1 FROM todo WHERE folder=?1 AND uid=?2)")?;
            let mut out = Vec::new();
            for u in uids {
                if s.query_row(params![folder, u], |r| r.get(0))? {
                    out.push(*u);
                }
            }
            Ok(out)
        })
    }

    /// The numbers in a folder below one, the highest first, and whether
    /// somebody looked at each.
    pub fn below(&self, folder: i64, uid: u32, most: usize) -> Result<Vec<(u32, bool)>, Fault> {
        self.read(|db| {
            let mut s = db.prepare_cached("SELECT uid, 1 FROM mails WHERE folder=?1 AND uid<?2 UNION ALL SELECT uid, 0 FROM todo WHERE folder=?1 AND uid<?2 ORDER BY uid DESC LIMIT ?3")?;
            s.query_map(params![folder, uid, most as i64], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
        })
    }

    /// The names of the mails with these numbers, and their conversations.
    pub fn names(&self, folder: i64, uids: &[u32]) -> Result<Vec<(String, String)>, Fault> {
        self.read(|db| {
            let mut s = db.prepare_cached("SELECT m.id, k.thread FROM mails m JOIN known k ON k.id=m.id WHERE m.folder=?1 AND m.uid=?2 AND m.flags & ?3 = 0")?;
            let mut out = Vec::new();
            for u in uids {
                out.extend(s.query_row(params![folder, u, DELETED], |r| Ok((r.get(0)?, r.get(1)?))).optional()?);
            }
            Ok(out)
        })
    }

    /// The numbers and marks that are known of a folder, of its newest so
    /// many or of all.
    pub fn marks(&self, folder: i64, most: Option<usize>) -> Result<BTreeMap<u32, i64>, Fault> {
        self.read(|db| {
            let mut s = db.prepare_cached("SELECT uid, flags FROM mails WHERE folder=?1 ORDER BY uid DESC LIMIT ?2")?;
            s.query_map(params![folder, most.map_or(-1, |m| m as i64)], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
        })
    }

    /// All numbers of a folder, looked at or not.
    pub fn numbers(&self, folder: i64) -> Result<BTreeSet<u32>, Fault> {
        self.read(|db| {
            let mut s = db.prepare_cached("SELECT uid FROM mails WHERE folder=?1 UNION ALL SELECT uid FROM todo WHERE folder=?1")?;
            s.query_map([folder], |r| r.get(0))?.collect()
        })
    }

    /// A page of what is wanted, the newest first: after this moment and
    /// name.
    pub fn page(&self, w: &Wanted, after: Option<(i64, &str)>, most: usize) -> Result<Vec<(String, String, i64)>, Fault> {
        let left_out: Vec<i64> = self.folders()?.into_iter().filter(|f| w.without.contains(&f.name) || w.place.as_ref().is_some_and(|p| *p != f.name)).map(|f| f.n).collect();
        let left_out = left_out.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        let flags = (i64::from(w.unread) * UNREAD) | (i64::from(w.starred) * STARRED);
        let (at, id) = after.unwrap_or((i64::MAX, ""));
        self.read(|db| {
            // (Its marks are those of all its copies together, wherever.)
            let mut s = db.prepare_cached(&format!(
                "SELECT k.id, k.thread, k.at FROM known k WHERE (k.at<?1 OR k.at=?1 AND k.id>?2) AND k.at>=?3 AND k.at<?4 AND k.size>?5
                 AND EXISTS(SELECT 1 FROM mails WHERE id=k.id AND flags & {DELETED} = 0 AND folder NOT IN ({left_out}))
                 AND (?6 & 1 = 0 OR EXISTS(SELECT 1 FROM mails WHERE id=k.id AND flags & 5 = 1))
                 AND (?6 & 2 = 0 OR EXISTS(SELECT 1 FROM mails WHERE id=k.id AND flags & 6 = 2))
                 ORDER BY k.at DESC, k.id LIMIT ?7"
            ))?;
            let since = w.since.map_or(i64::MIN, |s| s.saturating_mul(1000));
            let until = w.until.map_or(i64::MAX, |s| s.saturating_mul(1000));
            s.query_map(params![at, id, since, until, w.larger.map_or(-1, |l| l as i64), flags, most as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect()
        })
    }

    /// Mails that nobody can say yet where they went, each with the ID that
    /// it has of its own.
    pub fn lost(&self) -> Result<Vec<(String, String)>, Fault> {
        self.read(|db| db.prepare_cached("SELECT l.id, coalesce(k.message_id, '') FROM lost l LEFT JOIN known k ON k.id=l.id")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
    }

    /// An old mail that has an ID of its own, and where it is.
    pub fn sample(&self) -> Result<Option<(String, u32, String)>, Fault> {
        self.read(|db| {
            let mut s = db.prepare_cached(
                "SELECT f.name, m.uid, k.message_id FROM known k JOIN mails m ON m.id=k.id JOIN folders f ON f.n=m.folder WHERE k.message_id<>'' AND m.flags & ?1 = 0 ORDER BY k.at LIMIT 1",
            )?;
            s.query_row([DELETED], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()
        })
    }

    /// The folders in which nobody looked at everything yet.
    pub fn unfinished(&self) -> Result<Vec<String>, Fault> {
        self.read(|db| db.prepare_cached("SELECT name FROM folders WHERE n IN (SELECT DISTINCT folder FROM todo) ORDER BY n")?.query_map([], |r| r.get(0))?.collect())
    }

    /// The last number of the log.
    pub fn last(&self) -> Result<i64, Fault> {
        self.read(|db| Ok(db.query_row("SELECT seq FROM sqlite_sequence WHERE name='log'", [], |r| r.get(0)).optional()?.unwrap_or(0)))
    }

    /// What happened after a number, and the last one.
    pub fn since(&self, n: i64) -> Result<(Vec<Event>, i64), Fault> {
        let last = self.last()?;
        let events = self.read(|db| {
            let mut s = db.prepare_cached("SELECT kind, id, thread, mark FROM log WHERE n>?1 AND n<=?2 ORDER BY n")?;
            s.query_map([n, last], |r| {
                let (id, thread): (String, String) = (r.get(1)?, r.get(2)?);
                Ok(match r.get::<_, i64>(0)? {
                    0 => Event::New { id, thread },
                    1 => Event::Gone { id },
                    3 => Event::Here { id, thread, at: r.get::<_, String>(3)?.parse().unwrap_or(0) },
                    _ => Event::Changed { id, thread, change: serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default() },
                })
            })?
            .collect()
        })?;
        Ok((events, last))
    }
}

fn folders(db: &Connection) -> Kept<Vec<Folder>> {
    let mut s = db.prepare_cached("SELECT n, name, validity, next, change, mails, unseen, compared FROM folders ORDER BY name<>'INBOX', name")?;
    s.query_map([], |r| {
        Ok(Folder {
            n: r.get(0)?,
            name: r.get(1)?,
            validity: r.get(2)?,
            next: r.get(3)?,
            change: r.get::<_, Option<i64>>(4)?.map(|c| c as u64),
            mails: r.get(5)?,
            unseen: r.get(6)?,
            compared: r.get(7)?,
        })
    })?
    .collect()
}

fn state(db: &Connection, id: &str) -> Kept<Option<State>> {
    let Some(thread) = db.prepare_cached("SELECT thread FROM known WHERE id=?1")?.query_row([id], |r| r.get::<_, String>(0)).optional()? else { return Ok(None) };
    let mut out = State { thread, ..State::default() };
    let mut s = db.prepare_cached("SELECT f.name, m.flags FROM mails m JOIN folders f ON f.n=m.folder WHERE m.id=?1 AND m.flags & ?2 = 0")?;
    let mut rows = s.query(params![id, DELETED])?;
    while let Some(r) = rows.next()? {
        let flags: i64 = r.get(1)?;
        out.places.insert(r.get(0)?);
        out.unread |= flags & UNREAD != 0;
        out.starred |= flags & STARRED != 0;
    }
    Ok((!out.places.is_empty()).then_some(out))
}

/// A mail in a folder, by what it goes by.
#[derive(Debug, Clone, PartialEq)]
pub struct In {
    pub uid: u32,
    pub id: String,
    pub thread: String,
    pub message_id: String,
}

/// How far the sending of a draft came.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sending {
    /// It is a draft, and for certain it didn't go.
    Kept = 0,
    /// It may have gone from here on.
    Begun = 1,
    /// It went, and isn't in Sent yet.
    Taken = 2,
}

/// What is being written. How each mail was before is remembered, and at the
/// end the difference is what happened.
pub struct Step<'a> {
    t: Transaction<'a>,
    was: BTreeMap<String, Option<State>>,
    /// Those that weren't known and just came in.
    new: HashSet<String>,
}

/// How a mail came to be seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// It was there all along: nobody has to hear of it.
    Before,
    /// It has a new number. What came in after this moment (in thousandths of
    /// a second) is new, and what is older was moved here.
    Since(i64),
}

impl Step<'_> {
    pub fn set_meta(&mut self, key: &str, value: &str) -> Kept<()> {
        self.t.prepare_cached("INSERT INTO meta VALUES(?1, ?2) ON CONFLICT DO UPDATE SET value=?2")?.execute([key, value]).map(|_| ())
    }

    /// Everything goes, for another server or other names.
    pub fn begin_again(&mut self) -> Kept<()> {
        for t in ["meta", "folders", "mails", "known", "todo", "messages", "links", "lost", "log", "sending"] {
            self.t.execute(&format!("DELETE FROM {t}"), [])?;
        }
        self.was.clear();
        self.new.clear();
        Ok(())
    }

    /// The folders that there are now. The mail of one that is gone is gone
    /// from it.
    pub fn folders(&mut self, names: &[String]) -> Kept<()> {
        for f in folders(&self.t)? {
            if !names.contains(&f.name) {
                self.empty(f.n)?;
                self.t.execute("DELETE FROM folders WHERE n=?1", [f.n])?;
            }
        }
        for n in names {
            self.t.prepare_cached("INSERT INTO folders(name) VALUES(?1) ON CONFLICT DO NOTHING")?.execute([n])?;
        }
        Ok(())
    }

    /// Folders with another name: what is in them is the same, and what was
    /// written down for the engine names them as they are called now.
    pub fn called(&mut self, pairs: &[(String, String)]) -> Kept<()> {
        for (old, new) in pairs {
            self.t.execute("DELETE FROM folders WHERE name=?1 AND NOT EXISTS(SELECT 1 FROM mails WHERE folder=n)", [new])?;
            self.t.execute("UPDATE folders SET name=?2 WHERE name=?1", [old, new])?;
        }
        let now = |name: &String| pairs.iter().find(|p| p.0 == *name).map_or_else(|| name.clone(), |p| p.1.clone());
        let marks: Vec<(i64, String)> = self.t.prepare("SELECT n, mark FROM log WHERE kind=2")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Kept<_>>()?;
        for (n, said) in marks {
            let Ok(m) = serde_json::from_str::<Mark>(&said) else { continue };
            let m = Mark { add: m.add.iter().map(now).collect(), remove: m.remove.iter().map(now).collect(), ..m };
            self.t.execute("UPDATE log SET mark=?2 WHERE n=?1", params![n, serde_json::to_string(&m).unwrap_or_default()])?;
        }
        let lost: Vec<(String, String)> = self.t.prepare("SELECT id, was FROM lost")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Kept<_>>()?;
        for (id, was) in lost {
            let Ok(s) = serde_json::from_str::<State>(&was) else { continue };
            let s = State { places: s.places.iter().map(now).collect(), ..s };
            self.t.execute("UPDATE lost SET was=?2 WHERE id=?1", params![id, serde_json::to_string(&s).unwrap_or_default()])?;
        }
        Ok(())
    }

    /// Nothing is known of what is in a folder any more.
    pub fn empty(&mut self, folder: i64) -> Kept<()> {
        let ids: Vec<String> = self.t.prepare_cached("SELECT DISTINCT id FROM mails WHERE folder=?1")?.query_map([folder], |r| r.get(0))?.collect::<Kept<_>>()?;
        for id in &ids {
            self.touch(id)?;
        }
        self.t.execute("DELETE FROM mails WHERE folder=?1", [folder])?;
        self.t.execute("DELETE FROM todo WHERE folder=?1", [folder])?;
        Ok(())
    }

    /// How the folder was at this look.
    pub fn looked(&mut self, f: &Folder) -> Kept<()> {
        self.t
            .prepare_cached("UPDATE folders SET validity=?2, next=?3, change=?4, mails=?5, unseen=?6, compared=?7 WHERE n=?1")?
            .execute(params![f.n, f.validity, f.next, f.change.map(|c| c as i64), f.mails, f.unseen, f.compared])
            .map(|_| ())
    }

    /// Mails that are there and that somebody will look at.
    pub fn later(&mut self, folder: i64, uids: impl IntoIterator<Item = u32>) -> Kept<()> {
        let mut s = self.t.prepare_cached("INSERT INTO todo(folder, uid) SELECT ?1, ?2 WHERE NOT EXISTS(SELECT 1 FROM mails WHERE folder=?1 AND uid=?2) ON CONFLICT DO NOTHING")?;
        for u in uids {
            s.execute(params![folder, u])?;
        }
        Ok(())
    }

    /// Of those, these before the others.
    pub fn first(&mut self, folder: i64, uids: &[u32]) -> Kept<()> {
        let mut s = self.t.prepare_cached("UPDATE todo SET first=1 WHERE folder=?1 AND uid=?2")?;
        for u in uids {
            s.execute(params![folder, u])?;
        }
        Ok(())
    }

    /// A mail in a folder.
    pub fn place(&mut self, folder: i64, r: &Row, seen: Seen) -> Kept<()> {
        self.t.prepare_cached("DELETE FROM todo WHERE folder=?1 AND uid=?2")?.execute(params![folder, r.uid])?;
        // (A number means the same mail for ever: only its marks change.)
        if self.id_at(folder, r.uid)?.is_some() {
            return self.mark(folder, r.uid, r.flags);
        }
        let id = r.id.clone().unwrap_or_else(|| name(r));
        self.touch(&id)?;
        let known: bool = self.t.prepare_cached("SELECT EXISTS(SELECT 1 FROM known WHERE id=?1)")?.query_row([&id], |r| r.get(0))?;
        if !known {
            let thread = match &r.thread {
                Some(t) => t.clone(),
                None => self.join(&id, r)?,
            };
            self.t.prepare_cached("INSERT INTO known VALUES(?1, ?2, ?3, ?4, ?5)")?.execute(params![id, thread, r.at, r.size as i64, r.message_id])?;
            if !r.message_id.is_empty() {
                self.t.prepare_cached("INSERT OR IGNORE INTO messages VALUES(?1)")?.execute([key(&r.message_id)])?;
            }
        }
        self.t.prepare_cached("INSERT INTO mails VALUES(?1, ?2, ?3, ?4)")?.execute(params![folder, r.uid, id, r.flags.bits()])?;
        match seen {
            Seen::Before if !known => {
                // Nobody has to hear of it, so this is how it was.
                let now = state(&self.t, &id)?;
                self.was.insert(id, now);
            }
            Seen::Since(moment) if !known && r.at >= moment => _ = self.new.insert(id),
            _ => {}
        }
        Ok(())
    }

    fn id_at(&self, folder: i64, uid: u32) -> Kept<Option<String>> {
        self.t.prepare_cached("SELECT id FROM mails WHERE folder=?1 AND uid=?2")?.query_row(params![folder, uid], |r| r.get(0)).optional()
    }

    pub fn mark(&mut self, folder: i64, uid: u32, flags: Flags) -> Kept<()> {
        self.set(folder, uid, |_| flags.bits())
    }

    /// Changes the marks that a mail has there.
    pub fn change(&mut self, folder: i64, uid: u32, unread: Option<bool>, starred: Option<bool>, deleted: Option<bool>) -> Kept<()> {
        self.set(folder, uid, |old| {
            [(UNREAD, unread), (STARRED, starred), (DELETED, deleted)].into_iter().fold(old, |f, (bit, to)| match to {
                Some(true) => f | bit,
                Some(false) => f & !bit,
                None => f,
            })
        })
    }

    fn set(&mut self, folder: i64, uid: u32, to: impl Fn(i64) -> i64) -> Kept<()> {
        let found: Option<(String, i64)> =
            self.t.prepare_cached("SELECT id, flags FROM mails WHERE folder=?1 AND uid=?2")?.query_row(params![folder, uid], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let Some((id, old)) = found else { return Ok(()) };
        let new = to(old);
        if new != old {
            self.touch(&id)?;
            self.t.prepare_cached("UPDATE mails SET flags=?3 WHERE folder=?1 AND uid=?2")?.execute(params![folder, uid, new])?;
        }
        Ok(())
    }

    /// It isn't in this folder any more.
    pub fn away(&mut self, folder: i64, uid: u32) -> Kept<()> {
        self.t.prepare_cached("DELETE FROM todo WHERE folder=?1 AND uid=?2")?.execute(params![folder, uid])?;
        if let Some(id) = self.id_at(folder, uid)? {
            self.touch(&id)?;
            self.t.prepare_cached("DELETE FROM mails WHERE folder=?1 AND uid=?2")?.execute(params![folder, uid])?;
        }
        Ok(())
    }

    /// It went from one folder to another, and has this number there.
    pub fn moved(&mut self, from: i64, uid: u32, to: i64, there: u32) -> Kept<()> {
        let found: Option<(String, i64)> = self.t.prepare_cached("SELECT id, flags FROM mails WHERE folder=?1 AND uid=?2")?.query_row(params![from, uid], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        self.away(from, uid)?;
        if let Some((id, flags)) = found {
            self.touch(&id)?;
            self.t.prepare_cached("INSERT INTO mails VALUES(?1, ?2, ?3, ?4) ON CONFLICT DO NOTHING")?.execute(params![to, there, id, flags])?;
        }
        Ok(())
    }

    /// The server has them nowhere.
    pub fn gone(&mut self, ids: &[String]) -> Kept<()> {
        for id in ids {
            let still = state(&self.t, id)?.is_some();
            let was = self.t.prepare_cached("DELETE FROM lost WHERE id=?1")?.execute([id])?;
            if still || was == 0 {
                continue;
            }
            // (One that is only marked as deleted can come back.)
            self.t.prepare_cached("DELETE FROM known WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM mails WHERE id=?1)")?.execute([id])?;
            self.t.prepare_cached("INSERT INTO log(kind, id, thread, mark) VALUES(1, ?1, '', '')")?.execute([id])?;
        }
        Ok(())
    }

    /// How far the sending of a draft came. None: it is of no interest any
    /// more.
    pub fn sending(&mut self, id: &str, step: Option<Sending>) -> Kept<()> {
        match step {
            Some(s) => self.t.prepare_cached("INSERT INTO sending VALUES(?1, ?2) ON CONFLICT DO UPDATE SET step=?2")?.execute(params![id, s as i64]).map(|_| ()),
            None => self.t.prepare_cached("DELETE FROM sending WHERE id=?1")?.execute([id]).map(|_| ()),
        }
    }

    /// The engine has heard of all before this.
    pub fn heard(&mut self, n: i64) -> Kept<()> {
        self.t.execute("DELETE FROM log WHERE n<=?1", [n])?;
        self.set_meta("heard", &n.to_string())
    }

    fn touch(&mut self, id: &str) -> Kept<()> {
        if !self.was.contains_key(id) {
            let lost: Option<String> = self.t.prepare_cached("SELECT was FROM lost WHERE id=?1")?.query_row([id], |r| r.get(0)).optional()?;
            let was = match lost.and_then(|l| serde_json::from_str(&l).ok()) {
                Some(s) => Some(s),
                None => state(&self.t, id)?,
            };
            self.was.insert(id.to_owned(), was);
        }
        Ok(())
    }

    fn parent(&self, k: i64) -> Kept<Option<i64>> {
        self.t.prepare_cached("SELECT parent FROM links WHERE key=?1")?.query_row([k], |r| r.get(0)).optional()
    }

    /// The first mail of the conversation that this one is in.
    fn root(&self, mut k: i64) -> Kept<i64> {
        while let Some(p) = self.parent(k)? {
            k = p;
        }
        Ok(k)
    }

    /// Which conversation a mail belongs to. It is named after its first
    /// mail, also when that isn't here. When this mail tells that two are
    /// one, the mails of the younger go over.
    fn join(&mut self, id: &str, r: &Row) -> Kept<String> {
        let own = key(if r.message_id.is_empty() { id } else { &r.message_id });
        let from = r.before.len().saturating_sub(BEFORE);
        let mut line: Vec<i64> = r.before[from..].iter().filter(|b| !b.is_empty()).map(|b| key(b)).collect();
        line.push(own);
        for two in line.windows(2) {
            let (before, after) = (two[0], two[1]);
            if self.parent(after)?.is_some() {
                continue;
            }
            // (Two that each say that they answer the other.)
            let root = self.root(before)?;
            if root == after {
                continue;
            }
            self.t.prepare_cached("INSERT INTO links VALUES(?1, ?2)")?.execute([after, before])?;
            let (old, new) = (thread_of(after), thread_of(root));
            let over: Vec<String> = self.t.prepare_cached("SELECT id FROM known WHERE thread=?1")?.query_map([&old], |r| r.get(0))?.collect::<Kept<_>>()?;
            for o in &over {
                self.touch(o)?;
            }
            if !over.is_empty() {
                self.t.prepare_cached("UPDATE known SET thread=?2 WHERE thread=?1")?.execute([&old, &new])?;
            }
        }
        Ok(thread_of(self.root(own)?))
    }

    /// Writes down what the engine has to hear.
    fn tell(&mut self) -> Kept<()> {
        for (id, was) in std::mem::take(&mut self.was) {
            let now = state(&self.t, &id)?;
            let (kind, mark, thread) = match (&was, &now) {
                (None, None) => {
                    // (It came marked to be thrown away.)
                    continue;
                }
                (Some(w), None) => {
                    // Moved, most likely. Only who has looked everywhere can
                    // say that it is gone.
                    self.t.prepare_cached("INSERT INTO lost VALUES(?1, ?2) ON CONFLICT DO NOTHING")?.execute([&id, &serde_json::to_string(w).unwrap_or_default()])?;
                    continue;
                }
                (None, Some(n)) if self.new.contains(&id) => (0, Mark::default(), &n.thread),
                (None, Some(n)) => {
                    let at: i64 = self.t.prepare_cached("SELECT at FROM known WHERE id=?1")?.query_row([&id], |r| r.get(0))?;
                    self.t.prepare_cached("INSERT INTO log(kind, id, thread, mark) VALUES(3, ?1, ?2, ?3)")?.execute([&id, &n.thread, &at.to_string()])?;
                    (2, Mark { add: n.places.iter().cloned().collect(), unread: Some(n.unread), starred: Some(n.starred), ..Mark::default() }, &n.thread)
                }
                (Some(w), Some(n)) => {
                    self.t.prepare_cached("DELETE FROM lost WHERE id=?1")?.execute([&id])?;
                    if w == n {
                        continue;
                    }
                    let mark = Mark {
                        // All places it is in, when one of them is another:
                        // where a mail is in one place at a time, the engine
                        // can't tell from one of two.
                        add: if w.places == n.places { Vec::new() } else { n.places.iter().cloned().collect() },
                        remove: w.places.difference(&n.places).cloned().collect(),
                        unread: (w.unread != n.unread).then_some(n.unread),
                        starred: (w.starred != n.starred).then_some(n.starred),
                    };
                    (2, mark, &n.thread)
                }
            };
            self.t.prepare_cached("INSERT INTO log(kind, id, thread, mark) VALUES(?1, ?2, ?3, ?4)")?.execute(params![kind, id, thread, serde_json::to_string(&mark).unwrap_or_default()])?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> (tempfile::TempDir, Index) {
        let d = tempfile::tempdir().unwrap();
        let i = Index::open(&d.path().join("imap.db")).unwrap();
        i.write(|s| s.folders(&["INBOX".into(), "Archive".into(), "Sent".into()])).unwrap();
        (d, i)
    }
    fn n(i: &Index, name: &str) -> i64 {
        i.folder(name).unwrap().unwrap().n
    }
    fn row(uid: u32, own: &str, before: &[&str], at: i64) -> Row {
        Row {
            uid,
            message_id: own.into(),
            date: "x".into(),
            size: 10,
            at,
            before: before.iter().map(|b| (*b).to_owned()).collect(),
            flags: Flags { unread: true, ..Flags::default() },
            ..Row::default()
        }
    }
    fn happened(i: &Index) -> Vec<Event> {
        let (e, last) = i.since(0).unwrap();
        i.write(|s| s.heard(last)).unwrap();
        e
    }

    #[test]
    fn a_mail_keeps_its_name_when_it_moves() {
        let (_d, i) = index();
        let (inbox, archive) = (n(&i, "INBOX"), n(&i, "Archive"));
        let r = row(1, "a@x", &[], 5000);
        let id = name(&r);
        i.write(|s| s.place(inbox, &r, Seen::Since(0))).unwrap();
        assert!(matches!(&happened(&i)[..], [Event::New { id: j, .. }] if *j == id));
        // Seen again, nothing happened.
        i.write(|s| s.place(inbox, &r, Seen::Since(0))).unwrap();
        assert_eq!(happened(&i), []);
        // Moved in two steps: first it is nowhere, and nobody hears of that.
        i.write(|s| s.away(inbox, 1)).unwrap();
        assert_eq!((happened(&i), i.lost().unwrap()), (vec![], vec![(id.clone(), "a@x".into())]));
        i.write(|s| s.place(archive, &Row { uid: 9, flags: Flags::default(), ..r.clone() }, Seen::Since(0))).unwrap();
        let thread = i.known(&id).unwrap().unwrap().thread;
        let mark = Mark { add: vec!["Archive".into()], remove: vec!["INBOX".into()], unread: Some(false), starred: None };
        assert_eq!((happened(&i), i.lost().unwrap()), (vec![Event::Changed { id: id.clone(), thread, change: mark }], vec![]));
        // Gone for good, once.
        i.write(|s| s.away(archive, 9)).unwrap();
        i.write(|s| s.gone(&[id.clone(), "other".into()])).unwrap();
        assert_eq!((happened(&i), i.known(&id).unwrap()), (vec![Event::Gone { id }], None));
    }

    #[test]
    fn a_mail_in_two_folders_is_one() {
        let (_d, i) = index();
        let (inbox, sent) = (n(&i, "INBOX"), n(&i, "Sent"));
        let r = row(1, "a@x", &[], 5000);
        let id = name(&r);
        i.write(|s| s.place(sent, &Row { flags: Flags::default(), ..r.clone() }, Seen::Before)).unwrap();
        assert_eq!(happened(&i), []);
        i.write(|s| s.place(inbox, &r, Seen::Since(0))).unwrap();
        let s = i.state(&id).unwrap().unwrap();
        assert_eq!((s.places.len(), s.unread, i.copies(&id).unwrap().len()), (2, true, 2));
        assert!(matches!(&happened(&i)[..], [Event::Changed { change, .. }] if change.add.len() == 2 && change.unread == Some(true)));
        // Marked to be thrown away in one of them.
        i.write(|s| s.change(inbox, 1, None, None, Some(true))).unwrap();
        assert!(matches!(&happened(&i)[..], [Event::Changed { change, .. }] if change.add == ["Sent"] && change.remove == ["INBOX"]));
    }

    #[test]
    fn what_is_old_is_not_new() {
        let (_d, i) = index();
        let inbox = n(&i, "INBOX");
        i.write(|s| {
            s.later(inbox, [1, 2, 3])?;
            s.place(inbox, &row(1, "a@x", &[], 100), Seen::Before)?;
            s.place(inbox, &row(4, "d@x", &[], 100), Seen::Since(200))
        })
        .unwrap();
        // (Moved here from where nobody looked: the engine hears where it is.)
        assert!(matches!(&happened(&i)[..], [Event::Here { at: 100, .. }, Event::Changed { change, .. }] if change.add == ["INBOX"]));
        assert_eq!(i.below(inbox, u32::MAX, 9).unwrap(), [(4, true), (3, false), (2, false), (1, true)]);
        i.write(|s| s.first(inbox, &[2])).unwrap();
        assert_eq!(i.todo(true, 9).unwrap().unwrap().1, [2]);
        assert_eq!(i.todo(false, 9).unwrap().unwrap().1, [3, 2]);
        let ids: Vec<i64> = i.page(&Wanted::default(), None, 9).unwrap().into_iter().map(|p| p.2).collect();
        assert_eq!(ids, [100, 100]);
        assert_eq!(i.page(&Wanted { place: Some("Sent".into()), ..Wanted::default() }, None, 9).unwrap(), []);
    }

    #[test]
    fn conversations_find_each_other() {
        let (_d, i) = index();
        let inbox = n(&i, "INBOX");
        let thread = |r: &Row| i.known(&name(r)).unwrap().unwrap().thread;
        // From new to old: two answers to a mail that isn't here.
        let (c, b2, a) = (row(1, "c", &["a", "b"], 3), row(2, "b2", &["a"], 2), row(3, "a", &["root"], 1));
        i.write(|s| s.place(inbox, &c, Seen::Before)).unwrap();
        i.write(|s| s.place(inbox, &b2, Seen::Before)).unwrap();
        assert_eq!(thread(&c), thread(&b2));
        let old = thread(&c);
        // The mail before them says that there was one before it: all go over.
        i.write(|s| s.place(inbox, &a, Seen::Before)).unwrap();
        assert!(thread(&c) == thread(&a) && thread(&b2) == thread(&a) && thread(&a) != old);
        assert_eq!(happened(&i).len(), 2);
        assert_eq!(i.thread(&thread(&a)).unwrap(), [name(&a), name(&b2), name(&c)]);
        // Two that answer each other, one that answers itself, and none.
        let odd = [row(4, "p", &["q"], 4), row(5, "q", &["p"], 5), row(6, "s", &["s", "", "s"], 6), row(7, "", &[], 7)];
        i.write(|s| odd.iter().try_for_each(|r| s.place(inbox, r, Seen::Before))).unwrap();
        assert_eq!(thread(&odd[0]), thread(&odd[1]));
        assert_ne!(thread(&odd[2]), thread(&odd[3]));
    }

    #[test]
    fn a_file_that_is_no_index_is_made_again() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("imap.db");
        std::fs::write(&p, b"this is no database at all, and longer than its first page would be".repeat(100)).unwrap();
        assert_eq!(Index::open(&p).unwrap().folders().unwrap(), []);
        rusqlite::Connection::open(&p).unwrap().pragma_update(None, "user_version", 99).unwrap();
        assert_eq!(Index::open(&p).unwrap().folders().unwrap(), []);
    }
}
