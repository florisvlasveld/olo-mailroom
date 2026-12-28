//! What is Mailroom's alone and spans accounts: what the person chose for
//! senders and conversations, the accounts' settings, and saved searches.
//! It is a copy of nothing, so it is copied beside itself once a day.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use olo_calendar::event::Answer;
use olo_sync::Mutex;
use rusqlite::{Connection, OptionalExtension as _, TransactionBehavior, params};

use crate::{
    invite::Said,
    model::Group,
    post::Piece,
    store::{Result, Store, connect, private},
};

const TABLES: &str = "
CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE accounts(address TEXT PRIMARY KEY, name TEXT NOT NULL DEFAULT '', colour INTEGER, period INTEGER, files INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;
CREATE TABLE senders(email TEXT PRIMARY KEY, kind INTEGER, priority INTEGER NOT NULL DEFAULT 0, pictures INTEGER, notify INTEGER) WITHOUT ROWID;
CREATE TABLE conversations(account TEXT NOT NULL, thread TEXT NOT NULL, PRIMARY KEY(account, thread)) WITHOUT ROWID;
CREATE TABLE searches(n INTEGER PRIMARY KEY, name TEXT NOT NULL, query TEXT NOT NULL);
";

/// What came with writing. `post.rs` says what the columns of a draft are.
const WRITING: &str = "
CREATE TABLE drafts(n INTEGER PRIMARY KEY AUTOINCREMENT, account TEXT NOT NULL, json TEXT NOT NULL, version INTEGER NOT NULL DEFAULT 1, changed INTEGER NOT NULL,
    state INTEGER NOT NULL DEFAULT 0, due INTEGER NOT NULL DEFAULT 0, later INTEGER NOT NULL DEFAULT 0, shown TEXT NOT NULL DEFAULT '', why TEXT NOT NULL DEFAULT '',
    id TEXT NOT NULL, draft TEXT NOT NULL DEFAULT '', message TEXT NOT NULL DEFAULT '', thread TEXT NOT NULL DEFAULT '', saved INTEGER NOT NULL DEFAULT 0,
    tried TEXT NOT NULL DEFAULT '', next INTEGER NOT NULL DEFAULT 0, tries INTEGER NOT NULL DEFAULT 0);
CREATE TABLE remains(account TEXT NOT NULL, draft TEXT NOT NULL, PRIMARY KEY(account, draft)) WITHOUT ROWID;
CREATE TABLE signatures(n INTEGER PRIMARY KEY, name TEXT NOT NULL, doc TEXT NOT NULL, html TEXT NOT NULL, text TEXT NOT NULL);
CREATE TABLE templates(n INTEGER PRIMARY KEY, name TEXT NOT NULL, subject TEXT NOT NULL, doc TEXT NOT NULL);
";

/// What came with saying later, and with new senders.
const LATER: &str = "
CREATE TABLE times(account TEXT NOT NULL, thread TEXT NOT NULL, wait INTEGER NOT NULL, at INTEGER NOT NULL, days INTEGER NOT NULL DEFAULT 0, message TEXT NOT NULL DEFAULT '',
    back INTEGER NOT NULL DEFAULT 0, told INTEGER NOT NULL DEFAULT 0, look INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(account, thread, wait)) WITHOUT ROWID;
CREATE TABLE replies(account TEXT NOT NULL, uid TEXT NOT NULL, answer TEXT NOT NULL, at INTEGER NOT NULL, PRIMARY KEY(account, uid)) WITHOUT ROWID;
ALTER TABLE accounts ADD COLUMN hold INTEGER;
ALTER TABLE senders ADD COLUMN pass INTEGER;
ALTER TABLE senders ADD COLUMN unsubscribed INTEGER;
";

/// What the person's calendar still has to hear: answers to invitations that
/// went by mail (`invite::Said`), and when to say it.
const SAID: &str = "
CREATE TABLE said(n INTEGER PRIMARY KEY AUTOINCREMENT, me TEXT NOT NULL, uid TEXT NOT NULL, start TEXT NOT NULL, answer TEXT NOT NULL, note TEXT NOT NULL,
    at INTEGER NOT NULL, tries INTEGER NOT NULL DEFAULT 0, UNIQUE(me, uid, start));
";

/// What a person says about one conversation goes before what they say about
/// its senders, also that it has no priority.
const PRIORITY: &str = "
ALTER TABLE conversations ADD COLUMN priority INTEGER NOT NULL DEFAULT 1;
";

/// An answer to an invitation is that of one address, about one time. Those
/// from before this have no time.
const ANSWERS: &str = "
CREATE TABLE answers(me TEXT NOT NULL, uid TEXT NOT NULL, begins INTEGER NOT NULL, answer TEXT NOT NULL, at INTEGER NOT NULL, heard INTEGER, PRIMARY KEY(me, uid, begins)) WITHOUT ROWID;
INSERT INTO answers(me, uid, begins, answer, at) SELECT account, uid, 0, answer, at FROM replies;
DROP TABLE replies;
ALTER TABLE said ADD COLUMN begins INTEGER NOT NULL DEFAULT 0;
";

/// What the person answered to an invitation here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reply {
    pub answer: Answer,
    /// Whether their calendar took it. None: it wasn't told yet, or it
    /// doesn't have the event.
    pub heard: Option<bool>,
}

/// What happens to mail of someone who never wrote before.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Hold {
    /// It waits behind a line in the inbox until the person lets them in.
    #[default]
    Hold,
    /// The same, and a notification says so.
    Notify,
    /// It is mail like all other.
    Off,
}

impl Hold {
    pub const ALL: [Hold; 3] = [Hold::Hold, Hold::Notify, Hold::Off];

    fn read(n: i64) -> Hold {
        usize::try_from(n).ok().and_then(|n| Hold::ALL.get(n)).copied().unwrap_or_default()
    }

    pub fn holds(self) -> bool {
        self != Hold::Off
    }
}

/// The key of the setting for all accounts that have none of their own.
const HOLD: &str = "hold";

/// What a conversation waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Wait {
    /// A moment that the person chose.
    Snooze,
    /// An answer to what the person wrote.
    Answer,
}

/// A conversation that comes back into the inbox by itself.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Time {
    pub account: String,
    /// The provider's ID.
    pub thread: String,
    pub wait: Wait,
    /// When, in seconds.
    pub at: i64,
    /// So many days without an answer.
    pub days: i64,
    /// The message that waits for one.
    pub message: String,
    /// It came back.
    pub back: bool,
}

/// What the person chose for one sender.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choice {
    pub group: Option<Group>,
    pub priority: bool,
    /// Pictures from the internet: always, never, or as the setting has it.
    pub pictures: Option<bool>,
    pub notify: Option<bool>,
    /// Let in, or blocked. None: nobody decided.
    pub pass: Option<bool>,
    /// When the person left their list, in seconds.
    pub unsubscribed: Option<i64>,
}

impl Choice {
    pub fn is_blocked(&self) -> bool {
        self.pass == Some(false)
    }

    /// The person knows this sender: they were let in, or put somewhere.
    pub fn is_let_in(&self) -> bool {
        self.pass == Some(true) || self.group.is_some() || self.priority
    }
}

/// All that was chosen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choices {
    pub senders: BTreeMap<String, Choice>,
    /// Conversations that have priority, or that don't although their sender
    /// has: the account, and the provider's ID.
    pub threads: BTreeMap<(String, String), bool>,
    /// What waits for a time or an answer, and what came back.
    pub times: Vec<Time>,
    /// What was answered to invitations: by which address, the event's name
    /// and when it begins.
    pub replies: BTreeMap<(String, String, i64), Reply>,
    /// For new senders: everywhere, and in the accounts that differ.
    pub hold: Hold,
    pub holds: BTreeMap<String, Hold>,
}

impl Choices {
    pub fn is_empty(&self) -> bool {
        self.senders.is_empty() && self.threads.is_empty()
    }

    pub fn hold(&self, account: &str) -> Hold {
        self.holds.get(account).copied().unwrap_or(self.hold)
    }

    /// Whether a conversation with mail of these people stands on top.
    pub fn is_first<'a>(&self, account: &str, thread: &str, mut from: impl Iterator<Item = &'a str>) -> bool {
        let said = self.threads.get(&(account.to_owned(), thread.to_owned()));
        said.copied().unwrap_or_else(|| from.any(|f| self.senders.get(f).is_some_and(|c| c.priority)))
    }

    /// What was answered to this event, and whether that was at this time
    /// (nobody knows it of an answer from before this was kept).
    pub fn reply(&self, me: &str, uid: &str, begins: i64) -> Option<(Reply, bool)> {
        let at = |begins| self.replies.get(&(me.to_owned(), uid.to_owned(), begins)).copied();
        at(begins).map(|r| (r, true)).or_else(|| at(0).map(|r| (r, false)))
    }

    pub fn is_blocked(&self, email: &str) -> bool {
        self.senders.get(email).is_some_and(Choice::is_blocked)
    }

    pub fn time(&self, account: &str, thread: &str, wait: Wait) -> Option<&Time> {
        self.times.iter().find(|t| t.wait == wait && t.thread == thread && t.account == account)
    }

    /// When this conversation came back by itself, in seconds.
    pub fn back(&self, account: &str, thread: &str) -> Option<i64> {
        self.times.iter().filter(|t| t.back && t.thread == thread && t.account == account).map(|t| t.at).max()
    }

    /// The senders whose mail has to be sorted again.
    pub fn changed(&self, old: &Choices) -> Vec<String> {
        let what = |c: &Choices, e: &str| c.senders.get(e).map(|c| (c.group, c.priority, c.pass)).unwrap_or_default();
        self.senders.keys().chain(old.senders.keys()).collect::<BTreeSet<_>>().into_iter().filter(|e| what(self, e) != what(old, e)).cloned().collect()
    }

    /// The same for the same choices, as far as sorting goes.
    pub(crate) fn mark(&self) -> String {
        use std::hash::{Hash as _, Hasher as _};
        let mut h = std::hash::DefaultHasher::new();
        for (e, c) in &self.senders {
            if c.group.is_some() || c.priority || c.pass.is_some() {
                (e, c.group, c.priority, c.pass).hash(&mut h);
            }
        }
        self.threads.hash(&mut h);
        self.times.iter().filter(|t| t.back).for_each(|t| (&t.account, &t.thread, t.at).hash(&mut h));
        h.finish().to_string()
    }
}

/// How far back complete mail is kept, in months. 0 is everything.
pub const PERIODS: [i64; 5] = [1, 3, 12, 36, 0];

/// What the person set for an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub name: String,
    /// One of the colours for accounts. None: as its place in the list has it.
    pub colour: Option<i64>,
    pub months: i64,
    /// Large files too.
    pub files: bool,
    /// New senders here. None: as in all accounts.
    pub hold: Option<Hold>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { name: String::new(), colour: None, months: 12, files: false, hold: None }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub n: i64,
    pub name: String,
    pub query: String,
}

pub struct Own {
    path: PathBuf,
    pub(crate) db: Mutex<Connection>,
}

/// The setting that turns every change off, and with an address behind it
/// those of one account.
const READ_ONLY: &str = "read-only";

fn held_key(address: &str) -> String {
    format!("{READ_ONLY}:{address}")
}

/// An answer as it is kept.
fn answer(partstat: &str) -> Answer {
    [Answer::Yes, Answer::Maybe, Answer::No].into_iter().find(|x| x.partstat() == partstat).unwrap_or_default()
}

impl Own {
    pub fn open(folder: &Path) -> Result<Own> {
        private(folder)?;
        let turn = std::fs::File::create(folder.join("own.lock"))?;
        turn.lock()?;
        let path = folder.join("own.db");
        Ok(Own { db: Mutex::new(connect(&path, &[TABLES, WRITING, LATER, SAID, PRIORITY, ANSWERS])?), path })
    }

    /// What tells another program that something changed.
    pub fn marker(&self) -> PathBuf {
        self.path.with_file_name("own-changed")
    }

    fn write(&self, sql: &str, p: impl rusqlite::Params) -> Result<()> {
        self.set_rows(sql, p).map(|_| ())
    }

    /// The same, and how many rows it was about.
    pub(crate) fn set_rows(&self, sql: &str, p: impl rusqlite::Params) -> Result<usize> {
        let n = self.db.lock().unwrap().execute(sql, p)?;
        std::fs::write(self.marker(), b"")?;
        Ok(n)
    }

    /// Where the files of what is being written are.
    pub fn folder(&self) -> PathBuf {
        self.path.with_file_name("drafts")
    }

    /// A copy beside it, when the last one is of another day.
    pub fn back_up(&self, day: &str) -> Result<()> {
        if self.setting("copied")?.as_deref() == Some(day) {
            return Ok(());
        }
        let (copy, half) = (self.path.with_file_name("own-copy.db"), self.path.with_file_name("own-half.db"));
        let _ = std::fs::remove_file(&half);
        self.db.lock().unwrap().execute("VACUUM INTO ?1", [half.to_string_lossy()])?;
        std::fs::rename(half, copy)?;
        self.set("copied", Some(day))
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self.db.lock().unwrap().query_row("SELECT value FROM settings WHERE key=?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set(&self, key: &str, value: Option<&str>) -> Result<()> {
        match value {
            Some(v) => self.write("INSERT INTO settings VALUES(?1, ?2) ON CONFLICT DO UPDATE SET value=?2", [key, v]),
            None => self.write("DELETE FROM settings WHERE key=?1", [key]),
        }
    }

    /// Whether changes are off for an account: for all of them, or else as
    /// the person chose for this one, or else as Mailroom `begins`.
    pub fn is_held(&self, address: &str, begins: bool) -> Result<bool> {
        if self.setting(READ_ONLY)?.is_some_and(|s| s == "yes") {
            return Ok(true);
        }
        Ok(self.setting(&held_key(address))?.map_or(begins, |s| s != "no"))
    }

    /// Turns changes off, or on again: for all accounts, or for one, and
    /// then the others stay as they are.
    pub fn hold(&self, all: &[String], one: Option<&str>, on: bool, begins: bool) -> Result<()> {
        let set = |address: &str, on: bool| self.set(&held_key(address), Some(if on { "yes" } else { "no" }));
        match one {
            Some(one) => {
                let now = all.iter().map(|a| Ok((a, if a == one { on } else { self.is_held(a, begins)? }))).collect::<Result<Vec<_>>>()?;
                now.into_iter().try_for_each(|(a, on)| set(a, on))?;
                // (Last: until then all are held that were.)
                self.set(READ_ONLY, None)
            }
            None if on => self.set(READ_ONLY, Some("yes")),
            None => {
                self.set(READ_ONLY, None)?;
                // Those that were held by themselves stay so, unless that is
                // all of them: then nothing would come of it.
                for a in all {
                    if !self.is_held(a, begins)? {
                        return Ok(());
                    }
                }
                all.iter().try_for_each(|a| set(a, false))
            }
        }
    }

    pub fn account(&self, address: &str) -> Result<Settings> {
        let found = self
            .db
            .lock()
            .unwrap()
            .query_row("SELECT name, colour, period, files, hold FROM accounts WHERE address=?1", [address], |r| {
                Ok(Settings { name: r.get(0)?, colour: r.get(1)?, months: r.get::<_, Option<i64>>(2)?.unwrap_or(12), files: r.get(3)?, hold: r.get::<_, Option<i64>>(4)?.map(Hold::read) })
            })
            .optional()?;
        Ok(found.unwrap_or_default())
    }

    pub fn set_account(&self, address: &str, s: &Settings) -> Result<()> {
        self.write(
            "INSERT INTO accounts(address, name, colour, period, files, hold) VALUES(?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT DO UPDATE SET name=?2, colour=?3, period=?4, files=?5, hold=?6",
            params![address, s.name, s.colour, s.months, s.files, s.hold.map(|h| h as i64)],
        )
    }

    /// New senders in every account that has nothing else set.
    pub fn set_hold(&self, h: Hold) -> Result<()> {
        self.set(HOLD, Some(&(h as i64).to_string()))
    }

    pub fn choices(&self) -> Result<Choices> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT email, kind, priority, pictures, notify, pass, unsubscribed FROM senders")?;
        let senders = s
            .query_map([], |r| {
                let group = r.get::<_, Option<i64>>(1)?.map(Group::from_code);
                Ok((r.get(0)?, Choice { group, priority: r.get(2)?, pictures: r.get(3)?, notify: r.get(4)?, pass: r.get(5)?, unsubscribed: r.get(6)? }))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut s = db.prepare_cached("SELECT account, thread, priority FROM conversations")?;
        let threads = s.query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
        let mut s = db.prepare_cached(&format!("SELECT {TIME} FROM times ORDER BY at, account, thread, wait"))?;
        let times = s.query_map([], time)?.collect::<rusqlite::Result<_>>()?;
        let mut s = db.prepare_cached("SELECT me, uid, begins, answer, heard FROM answers")?;
        let replies = s.query_map([], |r| Ok(((r.get(0)?, r.get(1)?, r.get(2)?), Reply { answer: answer(&r.get::<_, String>(3)?), heard: r.get(4)? })))?.collect::<rusqlite::Result<_>>()?;
        let hold: Option<String> = db.query_row("SELECT value FROM settings WHERE key=?1", [HOLD], |r| r.get(0)).optional()?;
        let mut s = db.prepare_cached("SELECT address, hold FROM accounts WHERE hold IS NOT NULL")?;
        let holds = s.query_map([], |r| Ok((r.get(0)?, Hold::read(r.get(1)?))))?.collect::<rusqlite::Result<_>>()?;
        Ok(Choices { senders, threads, times, replies, hold: hold.and_then(|h| h.parse().ok()).map(Hold::read).unwrap_or_default(), holds })
    }

    pub fn choose(&self, email: &str, c: &Choice) -> Result<()> {
        if *c == Choice::default() {
            return self.write("DELETE FROM senders WHERE email=?1", [email]);
        }
        self.write(
            "INSERT INTO senders(email, kind, priority, pictures, notify, pass, unsubscribed) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT DO UPDATE SET kind=?2, priority=?3, pictures=?4, notify=?5, pass=?6, unsubscribed=?7",
            params![email, c.group.map(Group::code), c.priority, c.pictures, c.notify, c.pass, c.unsubscribed],
        )
    }

    /// What the person answered to an invitation: which address, the event's
    /// name and when it begins. None: they took it back.
    pub fn set_reply(&self, me: &str, uid: &str, begins: i64, answer: Option<Answer>, now: i64) -> Result<()> {
        match answer {
            Some(a) => self.write("INSERT OR REPLACE INTO answers(me, uid, begins, answer, at) VALUES(?1, ?2, ?3, ?4, ?5)", params![me, uid, begins, a.partstat(), now]),
            None => self.write("DELETE FROM answers WHERE me=?1 AND uid=?2 AND begins IN (?3, 0)", params![me, uid, begins]),
        }
    }

    /// The person's calendar took this answer, or it didn't want it.
    pub fn heard(&self, s: &Said, took: bool) -> Result<()> {
        self.write("UPDATE answers SET heard=?5 WHERE me=?1 AND uid=?2 AND begins=?3 AND answer=?4", params![s.me, s.uid, s.begins, s.answer.partstat(), took])
    }

    /// The person's calendar has to hear this answer. It takes the place of
    /// an earlier one to the same.
    pub fn say(&self, s: &Said, now: i64) -> Result<()> {
        self.write(
            "INSERT OR REPLACE INTO said(me, uid, start, answer, note, at, begins) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![s.me, s.uid, s.start, s.answer.partstat(), s.note, now, s.begins],
        )
    }

    /// When the first of those is to be said.
    pub fn next_said(&self) -> Result<Option<i64>> {
        Ok(self.db.lock().unwrap().query_row("SELECT min(at) FROM said", [], |r| r.get(0))?)
    }

    /// The first that is due, and how often it was tried. It isn't due again
    /// before `until`, so that one that is being said isn't taken twice.
    pub fn take_said(&self, now: i64, until: i64) -> Result<Option<(i64, Said, i64)>> {
        let found = self
            .db
            .lock()
            .unwrap()
            .query_row("SELECT n, me, uid, start, answer, note, tries, begins FROM said WHERE at<=?1 ORDER BY n LIMIT 1", [now], |r| {
                Ok((r.get(0)?, Said { me: r.get(1)?, uid: r.get(2)?, start: r.get(3)?, begins: r.get(7)?, answer: answer(&r.get::<_, String>(4)?), note: r.get(5)? }, r.get(6)?))
            })
            .optional()?;
        let Some((n, said, tries)) = found else { return Ok(None) };
        let ours = self.set_rows("UPDATE said SET at=?3 WHERE n=?1 AND at<=?2", [n, now, until])? == 1;
        Ok(ours.then_some((n, said, tries)))
    }

    /// It was said, or there is nobody to say it to.
    pub fn forget_said(&self, n: i64) -> Result<()> {
        self.write("DELETE FROM said WHERE n=?1", [n])
    }

    /// Once more, later.
    pub fn say_later(&self, n: i64, at: i64) -> Result<()> {
        self.write("UPDATE said SET at=?2, tries=tries+1 WHERE n=?1", [n, at])
    }

    /// A conversation comes back at this time. One that waited for the same
    /// makes room.
    pub fn set_time(&self, t: &Time) -> Result<()> {
        self.write(
            "INSERT OR REPLACE INTO times(account, thread, wait, at, days, message, back) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![t.account, t.thread, t.wait as i64, t.at, t.days, t.message, t.back],
        )
    }

    pub fn forget_time(&self, account: &str, thread: &str, wait: Wait) -> Result<()> {
        self.write("DELETE FROM times WHERE account=?1 AND thread=?2 AND wait=?3", params![account, thread, wait as i64])
    }

    /// The times of a conversation become these. What had come back isn't
    /// told of again.
    pub(crate) fn put_times(&self, account: &str, thread: &str, all: &[Time]) -> Result<()> {
        {
            let mut db = self.db.lock().unwrap();
            let w = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            w.execute("DELETE FROM times WHERE account=?1 AND thread=?2", [account, thread])?;
            for t in all {
                w.execute(
                    "INSERT INTO times(account, thread, wait, at, days, message, back, told) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                    params![t.account, t.thread, t.wait as i64, t.at, t.days, t.message, t.back],
                )?;
            }
            w.commit()?;
        }
        std::fs::write(self.marker(), b"")?;
        Ok(())
    }

    /// What was decided about conversations that are part of another one now
    /// is about that one.
    pub(crate) fn follow(&self, store: &Store) -> Result<()> {
        let Some((said, all)) = store.renamed()? else { return Ok(()) };
        {
            let mut db = self.db.lock().unwrap();
            let w = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            for (was, now) in &all {
                // (What was decided about that one itself comes first.)
                for table in ["times", "conversations"] {
                    w.execute(&format!("UPDATE OR IGNORE {table} SET thread=?3 WHERE account=?1 AND thread=?2"), [&store.key, was, now])?;
                    w.execute(&format!("DELETE FROM {table} WHERE account=?1 AND thread=?2"), [&store.key, was])?;
                }
            }
            w.commit()?;
        }
        std::fs::write(self.marker(), b"")?;
        store.forget_renamed(&said)
    }

    /// It was due, and what it is about isn't here yet: another look then.
    pub(crate) fn look_later(&self, t: &Time, at: i64) -> Result<()> {
        self.write("UPDATE times SET look=?4 WHERE account=?1 AND thread=?2 AND wait=?3", params![t.account, t.thread, t.wait as i64, at])
    }

    pub fn times(&self, account: &str) -> Result<Vec<Time>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached(&format!("SELECT {TIME} FROM times WHERE account=?1 ORDER BY at, thread, wait"))?;
        Ok(s.query_map([account], time)?.collect::<rusqlite::Result<_>>()?)
    }

    /// It came back now. False: another program saw to that, or the person
    /// chose another time.
    pub(crate) fn came_back(&self, t: &Time) -> Result<bool> {
        Ok(self.set_rows("UPDATE times SET back=1, told=0 WHERE account=?1 AND thread=?2 AND wait=?3 AND at=?4 AND back=0", params![t.account, t.thread, t.wait as i64, t.at])? > 0)
    }

    /// What came back and nobody was told of. Whoever gets it here tells it:
    /// it is given once.
    pub fn take_untold(&self) -> Result<Vec<Time>> {
        let mut out = Vec::new();
        for t in self.untold()? {
            if self.set_rows("UPDATE times SET told=1 WHERE account=?1 AND thread=?2 AND wait=?3 AND back=1 AND told=0", params![t.account, t.thread, t.wait as i64])? > 0 {
                out.push(t);
            }
        }
        Ok(out)
    }

    /// The same, only to look at.
    pub fn untold(&self) -> Result<Vec<Time>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached(&format!("SELECT {TIME} FROM times WHERE back=1 AND told=0 ORDER BY at, account, thread, wait"))?;
        Ok(s.query_map([], time)?.collect::<rusqlite::Result<_>>()?)
    }

    /// When the next one of this account comes back.
    pub(crate) fn next_time(&self, account: &str) -> Result<Option<i64>> {
        Ok(self.db.lock().unwrap().prepare_cached("SELECT min(max(at, look)) FROM times WHERE account=?1 AND back=0")?.query_row([account], |r| r.get(0))?)
    }

    /// Puts a conversation on top, or takes it away from there. Nothing is
    /// kept of what its senders bring about already.
    pub fn set_priority(&self, store: &Store, thread: &str, on: bool) -> Result<()> {
        let senders = self.choices()?.senders;
        let first = store.senders_of(thread)?.iter().any(|s| senders.get(s).is_some_and(|c| c.priority));
        if on == first {
            self.write("DELETE FROM conversations WHERE account=?1 AND thread=?2", [&store.key, thread])
        } else {
            self.write("INSERT INTO conversations VALUES(?1, ?2, ?3) ON CONFLICT DO UPDATE SET priority=?3", params![store.key, thread, on])
        }
    }

    pub fn searches(&self) -> Result<Vec<Saved>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT n, name, query FROM searches ORDER BY name COLLATE NOCASE, n")?;
        Ok(s.query_map([], |r| Ok(Saved { n: r.get(0)?, name: r.get(1)?, query: r.get(2)? }))?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_search(&self, name: &str, query: &str) -> Result<()> {
        self.write("INSERT INTO searches(name, query) VALUES(?1, ?2)", [name, query])
    }

    pub fn forget_search(&self, n: i64) -> Result<()> {
        self.write("DELETE FROM searches WHERE n=?1", [n])
    }

    pub fn signatures(&self) -> Result<Vec<Signature>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT n, name, doc, html, text FROM signatures ORDER BY name COLLATE NOCASE, n")?;
        Ok(s.query_map([], |r| Ok(Signature { n: r.get(0)?, name: r.get(1)?, doc: r.get(2)?, sign: Piece { html: r.get(3)?, text: r.get(4)? } }))?.collect::<rusqlite::Result<_>>()?)
    }

    /// A new one has the number 0, and gets its own.
    pub fn save_signature(&self, s: &Signature) -> Result<i64> {
        let n = (s.n > 0).then_some(s.n);
        self.write(
            "INSERT INTO signatures(n, name, doc, html, text) VALUES(?1, ?2, ?3, ?4, ?5) ON CONFLICT(n) DO UPDATE SET name=?2, doc=?3, html=?4, text=?5",
            rusqlite::params![n, s.name, s.doc, s.sign.html, s.sign.text],
        )?;
        Ok(n.unwrap_or_else(|| self.db.lock().unwrap().last_insert_rowid()))
    }

    pub fn forget_signature(&self, n: i64) -> Result<()> {
        self.write("DELETE FROM signatures WHERE n=?1", [n])
    }

    pub fn templates(&self) -> Result<Vec<Template>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT n, name, subject, doc FROM templates ORDER BY name COLLATE NOCASE, n")?;
        Ok(s.query_map([], |r| Ok(Template { n: r.get(0)?, name: r.get(1)?, subject: r.get(2)?, doc: r.get(3)? }))?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_template(&self, t: &Template) -> Result<i64> {
        let n = (t.n > 0).then_some(t.n);
        self.write("INSERT INTO templates(n, name, subject, doc) VALUES(?1, ?2, ?3, ?4) ON CONFLICT(n) DO UPDATE SET name=?2, subject=?3, doc=?4", rusqlite::params![n, t.name, t.subject, t.doc])?;
        Ok(n.unwrap_or_else(|| self.db.lock().unwrap().last_insert_rowid()))
    }

    pub fn forget_template(&self, n: i64) -> Result<()> {
        self.write("DELETE FROM templates WHERE n=?1", [n])
    }
}

const TIME: &str = "account, thread, wait, at, days, message, back";

fn time(r: &rusqlite::Row) -> rusqlite::Result<Time> {
    let wait = if r.get::<_, i64>(2)? == 0 { Wait::Snooze } else { Wait::Answer };
    Ok(Time { account: r.get(0)?, thread: r.get(1)?, wait, at: r.get(3)?, days: r.get(4)?, message: r.get(5)?, back: r.get(6)? })
}

/// What stands under a mail.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Signature {
    pub n: i64,
    pub name: String,
    /// As the window's editor keeps it, and for whoever gets it.
    pub doc: String,
    pub sign: Piece,
}

/// A mail to begin with, with blanks such as "[name]".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Template {
    pub n: i64,
    pub name: String,
    pub subject: String,
    pub doc: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_read_only() {
        let folder = tempfile::tempdir_in("/var/tmp").unwrap();
        let own = Own::open(folder.path()).unwrap();
        let all = ["a".to_owned(), "b".to_owned()];
        let is = |begins| all.each_ref().map(|a| own.is_held(a, begins).unwrap());
        assert_eq!((is(false), is(true)), ([false, false], [true, true]));
        // One is let go, and nothing else.
        own.hold(&all, Some("a"), false, true).unwrap();
        assert_eq!(is(true), [false, true]);
        // An account that comes later begins as all do.
        assert!(own.is_held("c", true).unwrap() && !own.is_held("c", false).unwrap());
        // All off, and back as it was.
        own.hold(&all, None, true, true).unwrap();
        assert_eq!(is(true), [true, true]);
        own.hold(&all, None, false, true).unwrap();
        assert_eq!(is(true), [false, true]);
        // One of them, while all are off: the other doesn't open with it.
        own.hold(&all, None, true, true).unwrap();
        own.hold(&all, Some("b"), false, true).unwrap();
        assert_eq!(is(true), [true, false]);
        // With each off by itself, turning it off for all lets all go.
        own.hold(&all, Some("b"), true, true).unwrap();
        assert_eq!(is(true), [true, true]);
        own.hold(&all, None, false, true).unwrap();
        assert_eq!(is(true), [false, false]);
        // What can't be read as a no is a yes.
        own.set("read-only:a", Some("?")).unwrap();
        assert_eq!(is(false), [true, false]);
    }

    #[test]
    fn choices_stay_and_are_copied() {
        let folder = tempfile::tempdir_in("/var/tmp").unwrap();
        let own = Own::open(folder.path()).unwrap();
        assert_eq!(own.account("sam@example.com").unwrap(), Settings::default());
        own.set_account("sam@example.com", &Settings { months: 0, ..Settings::default() }).unwrap();
        let c = Choice { group: Some(Group::Notifications), pictures: Some(true), ..Choice::default() };
        own.choose("a@x.example", &c).unwrap();
        let store = Store::open(&folder.path().join("sam"), "sam@example.com").unwrap();
        own.set_priority(&store, "t1", true).unwrap();
        own.save_search("Files", "has:attachment").unwrap();
        let before = own.choices().unwrap();
        drop(own);
        let own = Own::open(folder.path()).unwrap();
        assert_eq!((own.choices().unwrap(), own.account("sam@example.com").unwrap().months), (before.clone(), 0));
        assert_eq!(before.senders["a@x.example"], c);
        // Pictures have nothing to do with sorting.
        own.choose("a@x.example", &Choice { pictures: None, ..c.clone() }).unwrap();
        assert!(own.choices().unwrap().changed(&before).is_empty() && own.choices().unwrap().mark() == before.mark());
        own.choose("a@x.example", &Choice::default()).unwrap();
        assert_eq!(own.choices().unwrap().changed(&before), ["a@x.example"]);
        own.back_up("2027-01-07").unwrap();
        own.back_up("2027-01-07").unwrap();
        own.back_up("2027-01-08").unwrap();
        assert!(folder.path().join("own-copy.db").exists() && !folder.path().join("own-half.db").exists());
    }
}
