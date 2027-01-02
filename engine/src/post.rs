//! What the person writes, from the first word until it is sent.
//!
//! It stands in Mailroom's own file, since another From can bring it to
//! another account, and shows in that account's copy as a draft. A provider
//! can't be told to send something only once. So a mail goes there as a
//! draft first and is sent from there; that it is about to be sent is on
//! the disk before the request leaves; and when no answer comes, the draft
//! says whether it went. When nothing can tell, the person is asked.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use jiff::{Timestamp, tz::TimeZone};
use rusqlite::{OptionalExtension as _, params};
use serde::{Deserialize, Serialize};

use crate::{
    compose::{self, Outgoing, Part},
    mail::{Body, Mail},
    model::{Address, Role},
    own::{Own, Time, Wait},
    provider::{Fault, Got, How, Message, Provider, Raw, There, Went},
    store::{LOCAL, Result, Store, Trouble, private},
    sync::{Failure, LARGE},
};

/// So long after the last change a draft goes to the provider, in seconds.
pub const QUIET: i64 = 5;
/// So long after a lost answer it is asked what became of it.
const LOOK: i64 = 15;
/// How often it is asked before the person is.
const LOOKS: i64 = 4;
/// A mail that was to go at a certain time still goes by itself when it is
/// this much too late.
pub const LATE: i64 = 2 * 3600;
/// A mail says when it was written. When it goes much later than that, it
/// is written once more.
const STALE: i64 = 120;
/// How long something that was thrown away can be taken back.
const THROWN: i64 = 24 * 3600;

/// Text that goes along below what was typed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Piece {
    pub html: String,
    pub text: String,
}

impl Piece {
    pub fn is_empty(&self) -> bool {
        self.html.is_empty() && self.text.is_empty()
    }
}

/// Something that goes along: a file, or a picture that the text names by
/// its `cid`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Along {
    pub name: String,
    pub kind: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cid: String,
    /// The file's name in the draft's own folder.
    pub file: String,
}

/// What a mail is an answer to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answers {
    /// The provider's names for the conversation and the message.
    pub thread: String,
    pub message: String,
    /// The message's own ID, and those of the ones before it.
    pub id: String,
    pub references: Vec<String>,
    pub subject: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub from: Address,
    pub reply_to: Option<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub bcc: Vec<Address>,
    pub subject: String,
    /// The text as the window's editor keeps it. Nobody else reads it.
    pub doc: String,
    /// The same for whoever gets it.
    pub text: Piece,
    /// Which signature, and what it says.
    pub signature: Option<i64>,
    pub sign: Piece,
    /// What it answers or passes on.
    pub quote: Piece,
    pub along: Vec<Along>,
    pub answers: Option<Answers>,
    /// Passed on, and no answer.
    pub forward: bool,
    /// It comes back into the inbox when nobody answers in so many days. 0:
    /// it doesn't.
    pub remind: i64,
    /// An answer to an invitation, as iCalendar has it.
    pub calendar: String,
}

impl Draft {
    /// Everyone it goes to, in small letters.
    pub fn everyone(&self) -> BTreeSet<String> {
        self.to.iter().chain(&self.cc).chain(&self.bcc).map(|a| a.email.clone()).collect()
    }

    /// The conversation it belongs to. (Providers begin a new one when the
    /// subject is another.)
    fn thread(&self) -> Option<&str> {
        let a = self.answers.as_ref().filter(|a| !self.forward && !a.thread.is_empty())?;
        (crate::list::bare(&self.subject) == crate::list::bare(&a.subject)).then_some(a.thread.as_str())
    }

    pub fn size(&self) -> u64 {
        // (A file grows by a third on its way.)
        self.along.iter().map(|a| a.size * 78 / 57 + 400).sum::<u64>() + [&self.text, &self.sign, &self.quote].map(|p| (p.html.len() + p.text.len()) as u64).iter().sum::<u64>() + 2000
    }

    fn html(&self) -> String {
        let mut out = String::from("<!DOCTYPE html><html><head><meta charset=\"utf-8\"></head><body>");
        out.push_str(&format!("<div dir=\"auto\">{}</div>", self.text.html));
        if !self.sign.html.is_empty() {
            // (Gmail folds a signature that it knows by this name.)
            out.push_str(&format!("<br><div class=\"gmail_signature\" data-smartmail=\"gmail_signature\">{}</div>", self.sign.html));
        }
        if !self.quote.html.is_empty() {
            out.push_str(&format!("<br>{}", self.quote.html));
        }
        out + "</body></html>"
    }

    fn words(&self) -> String {
        let mut out = self.text.text.trim_end().to_owned();
        if !self.sign.text.is_empty() {
            out.push_str(&format!("\n\n-- \n{}", self.sign.text.trim_end()));
        }
        if !self.quote.text.is_empty() {
            out.push_str(&format!("\n\n{}", self.quote.text.trim_end()));
        }
        out + "\n"
    }
}

/// How far a mail is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum State {
    /// The person writes it, or laid it aside.
    #[default]
    Writing,
    /// It goes when its time has come, and can be held until then.
    Waiting,
    /// The request that sends it may have left.
    Going,
    /// Nobody can tell whether it went.
    Unsure,
    /// It won't go like this. [`Kept::why`] says why.
    Refused,
    /// Its time passed long ago.
    Late,
    /// The draft at the provider was changed by another program.
    Elsewhere,
    Thrown,
}

const STATES: [State; 8] = [State::Writing, State::Waiting, State::Going, State::Unsure, State::Refused, State::Late, State::Elsewhere, State::Thrown];

impl State {
    fn code(self) -> i64 {
        STATES.iter().position(|s| *s == self).unwrap_or(0) as i64
    }

    fn read(n: i64) -> State {
        usize::try_from(n).ok().and_then(|n| STATES.get(n)).copied().unwrap_or_default()
    }
}

/// Why we refused to send it ourselves, in [`Kept::why`]. Anything else is
/// in the provider's words.
pub mod why {
    /// The provider's draft goes to other people than the window showed.
    pub const PEOPLE: &str = "people";
    pub const SIZE: &str = "size";
    /// The key that the person gave can read and sort, and not send.
    pub const TOKEN: &str = "token";
    /// Of a mail that is [`State::Going`](super::State::Going): it went, and
    /// only has to come into Sent. Nothing may send it again.
    pub const HANDED: &str = "handed";
    pub const NOBODY: &str = "nobody";
    /// A file that goes along isn't on the disk any more.
    pub const FILE: &str = "file";
    /// Changes are off, or this build may not send.
    pub const OFF: &str = "off";
}

/// A draft with all that is known about it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Kept {
    pub n: i64,
    pub account: String,
    pub draft: Draft,
    /// Goes up with every change.
    pub version: i64,
    /// When it was changed last, in seconds.
    pub changed: i64,
    pub state: State,
    /// When it goes.
    pub due: i64,
    /// The person chose that moment. (Otherwise it is Undo Send.)
    pub later: bool,
    /// Who the window showed when the person pressed Send.
    shown: BTreeSet<String>,
    pub why: String,
    /// The message's own ID, the same from the first word on.
    id: String,
    /// What the provider calls it. Empty: it hasn't got it.
    there: There,
    /// The version that the provider has.
    pub saved: i64,
    /// What was on its way there when no answer came.
    tried: String,
    /// Nothing is asked about it before this moment.
    next: i64,
    tries: i64,
}

impl Kept {
    /// What the copy calls it.
    pub fn message(&self) -> String {
        if self.there.message.is_empty() { format!("{LOCAL}{}", self.n) } else { self.there.message.clone() }
    }

    pub fn thread(&self) -> String {
        match self.draft.thread() {
            _ if !self.there.thread.is_empty() => self.there.thread.clone(),
            Some(t) => t.to_owned(),
            None => format!("{LOCAL}{}", self.n),
        }
    }

    /// Whether it can still be written in.
    pub fn is_open(&self) -> bool {
        !matches!(self.state, State::Waiting | State::Going | State::Thrown)
    }
}

/// Which of these messages, the drafts in one conversation of the copy, are
/// ours: the place of each in `all`. While one is being brought to the
/// provider it gets another name there, and the copy can hear of that before
/// our own file does. So what nobody knows is that draft then, and not one
/// that another program wrote. None: the two files were read at different
/// moments, and have to be read once more.
pub fn ours(all: &[Kept], thread: &str, drafts: &[&str]) -> Option<Vec<Option<usize>>> {
    let known = |id: &str| all.iter().position(|k| k.message() == id);
    let here = || all.iter().enumerate().filter(|(_, k)| k.thread() == thread);
    let coming = here().find(|(_, k)| !k.tried.is_empty()).map(|(i, _)| i);
    let of: Vec<Option<usize>> = drafts.iter().map(|id| known(id).or(coming)).collect();
    let elsewhere = here().any(|(_, k)| !drafts.contains(&k.message().as_str()));
    if of.contains(&None) && elsewhere { None } else { Some(of) }
}

/// A mail that is on its way, or that couldn't go: what a window says of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Errand {
    pub n: i64,
    pub account: String,
    pub subject: String,
    pub state: State,
    pub due: i64,
    pub later: bool,
    pub why: String,
    /// The names of its message and its conversation in the copy.
    pub message: String,
    pub thread: String,
}

const ROW: &str = "n, account, json, version, changed, state, due, later, shown, why, id, draft, message, thread, saved, tried, next, tries";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Kept> {
    let s = |i| r.get::<_, String>(i);
    Ok(Kept {
        n: r.get(0)?,
        account: s(1)?,
        draft: serde_json::from_str(&s(2)?).unwrap_or_default(),
        version: r.get(3)?,
        changed: r.get(4)?,
        state: State::read(r.get(5)?),
        due: r.get(6)?,
        later: r.get(7)?,
        shown: s(8)?.split(' ').filter(|a| !a.is_empty()).map(str::to_owned).collect(),
        why: s(9)?,
        id: s(10)?,
        there: There { draft: s(11)?, message: s(12)?, thread: s(13)?, to: BTreeSet::new() },
        saved: r.get(14)?,
        tried: s(15)?,
        next: r.get(16)?,
        tries: r.get(17)?,
    })
}

impl Own {
    pub fn drafts(&self) -> Result<Vec<Kept>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached(&format!("SELECT {ROW} FROM drafts ORDER BY n"))?;
        Ok(s.query_map([], row)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn draft(&self, n: i64) -> Result<Option<Kept>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached(&format!("SELECT {ROW} FROM drafts WHERE n=?1"))?;
        Ok(s.query_row([n], row).optional()?)
    }

    pub fn new_draft(&self, account: &str, d: &Draft, now: i64) -> Result<i64> {
        self.set_rows(
            "INSERT INTO drafts(account, json, changed, id, next) VALUES(?1, ?2, ?3, ?4, ?5)",
            params![account, serde_json::to_string(d).unwrap_or_default(), now, compose::new_id(&d.from.email), now + QUIET],
        )?;
        Ok(self.db.lock().unwrap().last_insert_rowid())
    }

    /// One that the person has only opened yet: it isn't kept anywhere else
    /// before they write in it.
    pub fn begin_draft(&self, account: &str, d: &Draft, now: i64) -> Result<i64> {
        let n = self.new_draft(account, d, now)?;
        self.set_rows("UPDATE drafts SET saved=version WHERE n=?1", [n])?;
        Ok(n)
    }

    /// Whether anyone wrote in it since then.
    pub fn is_begun(&self, n: i64) -> Result<bool> {
        Ok(self.draft(n)?.is_some_and(|k| k.saved != k.version || !k.there.draft.is_empty() || !k.there.message.is_empty() || k.state != State::Writing))
    }

    /// Takes up a draft that another program wrote: the provider has it
    /// already, and just so.
    pub fn take_up(&self, account: &str, d: &Draft, there: &There, now: i64) -> Result<i64> {
        let n = self.new_draft(account, d, now)?;
        self.set_rows("UPDATE drafts SET draft=?2, message=?3, thread=?4, saved=version WHERE n=?1", params![n, there.draft, there.message, there.thread])?;
        Ok(n)
    }

    /// What goes along with one that was only begun: still nothing that the
    /// person wrote.
    pub fn set_begun(&self, n: i64, d: &Draft) -> Result<()> {
        self.set_rows("UPDATE drafts SET json=?2 WHERE n=?1 AND saved=version", params![n, serde_json::to_string(d).unwrap_or_default()]).map(|_| ())
    }

    /// Mail that is on its way, that couldn't go, or that was just thrown
    /// away. (One that went and only has to come into Sent is none of these.)
    pub fn errands(&self) -> Result<Vec<Errand>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached(&format!("SELECT {ROW} FROM drafts WHERE state<>0 ORDER BY due, n"))?;
        let all = s.query_map([], row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(all
            .into_iter()
            .filter(|k| k.why != why::HANDED)
            .map(|k| Errand { message: k.message(), thread: k.thread(), n: k.n, account: k.account, subject: k.draft.subject, state: k.state, due: k.due, later: k.later, why: k.why })
            .collect())
    }

    /// The number of every draft that is kept here: one that another program
    /// wrote in goes, when nothing was written in it here.
    pub fn begun(&self) -> Result<Vec<i64>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT n FROM drafts ORDER BY n")?;
        Ok(s.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// What it is now. `aside`: the person is done with it for the moment, so
    /// it needn't be quiet first. False: it is on its way already, or gone.
    pub fn save_draft(&self, n: i64, account: &str, d: &Draft, now: i64, aside: bool) -> Result<bool> {
        let Some(k) = self.draft(n)?.filter(Kept::is_open) else { return Ok(false) };
        let next = if aside { now } else { now + QUIET };
        // (What the provider had elsewhere stays a question until someone
        // answers it.)
        let asks = k.state == State::Elsewhere && k.account == account;
        if k.account != account {
            // Another account gets it, and the first one's is thrown away,
            // unless another program wrote in it.
            if !k.there.draft.is_empty() && k.state != State::Elsewhere {
                self.set_rows("INSERT OR IGNORE INTO remains VALUES(?1, ?2)", [&k.account, &k.there.draft])?;
            }
            self.set_rows("UPDATE drafts SET account=?2, draft='', message='', thread='', saved=0, tried='' WHERE n=?1", params![n, account])?;
        }
        if k.draft == *d && k.account == account && k.state == State::Writing {
            return Ok(self.set_rows("UPDATE drafts SET next=min(next, ?2) WHERE n=?1", [n, next])? > 0);
        }
        let (state, why) = if asks { (k.state, k.why.as_str()) } else { (State::Writing, "") };
        let json = serde_json::to_string(d).unwrap_or_default();
        let done = self.set_rows(
            "UPDATE drafts SET json=?2, version=version+1, changed=?3, next=?4, state=?5, why=?6, tries=0 WHERE n=?1 AND state NOT IN (1, 2, 7)",
            params![n, json, now, next, state.code(), why],
        )?;
        Ok(done > 0)
    }

    /// It goes at `due`, to the people that the window shows now.
    pub fn post_draft(&self, n: i64, due: i64, later: bool, shown: &BTreeSet<String>) -> Result<bool> {
        let shown = shown.iter().cloned().collect::<Vec<_>>().join(" ");
        let done =
            self.set_rows("UPDATE drafts SET state=1, due=?2, later=?3, shown=?4, why='', next=0, tries=0, version=version+1 WHERE n=?1 AND state NOT IN (1, 2, 7)", params![n, due, later, shown])?;
        Ok(done > 0)
    }

    /// Back to where it can be written in. False: too late.
    pub fn hold_draft(&self, n: i64) -> Result<bool> {
        Ok(self.set_rows("UPDATE drafts SET state=0, later=0, next=0 WHERE n=?1 AND state=1", [n])? > 0)
    }

    /// What waits goes now: this one, whatever it waits for, or all that wait
    /// for the end of Undo Send.
    pub fn hurry(&self, n: Option<i64>, now: i64) -> Result<bool> {
        Ok(self.set_rows("UPDATE drafts SET due=min(due, ?2), later=0, next=0 WHERE state=1 AND (n=?1 OR (?1 IS NULL AND later=0))", params![n, now])? > 0)
    }

    /// Asks once more what became of it.
    pub fn look_again(&self, n: i64) -> Result<bool> {
        Ok(self.set_rows("UPDATE drafts SET state=2, tries=?2, next=0 WHERE n=?1 AND state=3", [n, LOOKS - 1])? > 0)
    }

    pub fn throw_draft(&self, n: i64, now: i64) -> Result<bool> {
        Ok(self.set_rows("UPDATE drafts SET state=7, changed=?2, next=?2 WHERE n=?1 AND state NOT IN (2, 7)", [n, now])? > 0)
    }

    /// Takes that back.
    pub fn unthrow_draft(&self, n: i64) -> Result<bool> {
        Ok(self.set_rows("UPDATE drafts SET state=0, version=version+1, next=0 WHERE n=?1 AND state=7", [n])? > 0)
    }

    /// Of a draft that another program changed, ours is the one to keep.
    pub fn keep_ours(&self, n: i64) -> Result<bool> {
        Ok(self.set_rows("UPDATE drafts SET state=0, message=why, why='', version=version+1, next=0 WHERE n=?1 AND state=6", [n])? > 0)
    }

    /// Nothing of it stays here.
    pub fn forget_draft(&self, n: i64) -> Result<()> {
        self.set_rows("DELETE FROM drafts WHERE n=?1", [n])?;
        match std::fs::remove_dir_all(self.draft_folder(n)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    pub fn draft_folder(&self, n: i64) -> PathBuf {
        self.folder().join(n.to_string())
    }

    /// Copies something into the draft's folder. (The file may be moved or
    /// changed before the mail goes.)
    pub fn put_along(&self, n: i64, name: &str, kind: &str, cid: &str, from: From) -> Result<Along> {
        let folder = self.draft_folder(n);
        private(&folder)?;
        let file = compose::chance()[..12].to_owned();
        let path = folder.join(&file);
        let size = match from {
            From::Bytes(b) => std::fs::write(&path, b).map(|()| b.len() as u64)?,
            From::File(f) => std::fs::copy(f, &path)?,
        };
        let kind = if kind.is_empty() { compose::kind_of(name) } else { kind };
        Ok(Along { name: name.into(), kind: kind.into(), size, cid: cid.into(), file })
    }

    /// When something is to be done about a draft of this account: for
    /// whoever waits for it.
    pub fn next_post(&self, account: &str) -> Result<Option<i64>> {
        let db = self.db.lock().unwrap();
        if db.query_row("SELECT EXISTS(SELECT 1 FROM remains WHERE account=?1)", [account], |r| r.get(0))? {
            return Ok(Some(0));
        }
        let mut s = db.prepare_cached(
            "SELECT min(CASE state WHEN 1 THEN CASE WHEN saved<>version THEN next ELSE max(due, next) END ELSE next END) FROM drafts
             WHERE account=?1 AND (state IN (1, 2, 7) OR (state=0 AND saved<>version))",
        )?;
        Ok(s.query_row([account], |r| r.get(0))?)
    }

    /// The same, and when something comes back by itself, or is to be said to
    /// the calendar.
    pub fn next(&self, account: &str) -> Result<Option<i64>> {
        Ok([self.next_post(account)?, self.next_time(account)?, self.next_said()?].into_iter().flatten().min())
    }

    /// When it is asked what became of a mail that was sent without an answer.
    pub fn next_look(&self, account: &str) -> Result<Option<i64>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT min(next) FROM drafts WHERE account=?1 AND state=2")?;
        Ok(s.query_row([account], |r| r.get(0))?)
    }

    /// The program ends: nobody can hold a mail any more, or take back that
    /// one was thrown away. True: something is still to be brought to the
    /// provider. What goes later waits for its time.
    pub fn let_go(&self, now: i64) -> Result<bool> {
        self.hurry(None, now)?;
        self.set_rows("UPDATE drafts SET next=0 WHERE state=7 AND (draft<>'' OR message<>'')", [])?;
        let db = self.db.lock().unwrap();
        Ok(db.query_row(
            "SELECT EXISTS(SELECT 1 FROM remains) OR EXISTS(SELECT 1 FROM drafts WHERE state=2 OR (state=7 AND (draft<>'' OR message<>'')) OR (state=1 AND (saved<>version OR later=0)) OR (state=0 AND saved<>version AND next<=?1))",
            [now + QUIET],
            |r| r.get(0),
        )?)
    }

    fn set_state(&self, n: i64, state: State, why: &str, next: i64) -> Result<()> {
        self.set_rows("UPDATE drafts SET state=?2, why=?3, next=?4 WHERE n=?1", params![n, state.code(), why, next]).map(|_| ())
    }
}

/// Where something that goes along comes from.
pub enum From<'a> {
    Bytes(&'a [u8]),
    File(&'a Path),
}

/// The bytes of a draft, as they are now. `slim`: without its large files,
/// for the copy.
fn written(own: &Own, k: &Kept, at: i64, slim: bool) -> Result<Vec<u8>> {
    let d = &k.draft;
    let mut parts = Vec::new();
    for a in &d.along {
        let path = own.draft_folder(k.n).join(&a.file);
        let away = (slim && (a.size > LARGE || !path.exists())).then_some(a.size);
        let bytes = if away.is_some() { Vec::new() } else { std::fs::read(path)? };
        parts.push(Part { name: a.name.clone(), kind: a.kind.clone(), cid: a.cid.clone(), bytes, away });
    }
    let zone = crate::clock::now().time_zone().clone();
    let at = Timestamp::from_second(at).unwrap_or_default().to_zoned(if zone.iana_name().is_some() { zone } else { TimeZone::system() });
    let (id, references) = match d.answers.as_ref().filter(|_| !d.forward) {
        Some(a) => (a.id.as_str(), a.references.iter().filter(|r| **r != a.id).cloned().chain((!a.id.is_empty()).then(|| a.id.clone())).collect()),
        None => ("", Vec::new()),
    };
    Ok(compose::message(&Outgoing {
        from: &d.from,
        reply_to: d.reply_to.as_ref(),
        to: &d.to,
        cc: &d.cc,
        bcc: &d.bcc,
        subject: &d.subject,
        html: &d.html(),
        text: &d.words(),
        calendar: &d.calendar,
        parts: &parts,
        id: &k.id,
        in_reply_to: id,
        references: &references,
        at: &at,
    }))
}

/// A draft as a message for the copy.
fn drawn(own: &Own, store: &Store, k: &Kept, at: i64) -> Result<Message> {
    let raw = Raw::Slim(written(own, k, at, true)?);
    let places = store.places()?.role(Role::Drafts).map(|p| p.1.id.clone()).into_iter().collect();
    Ok(Message { id: k.message(), thread: k.thread(), at: k.changed * 1000, size: k.draft.size(), places, unread: false, starred: false, snippet: String::new(), raw })
}

/// Shows it among the drafts of its account's copy.
pub fn show(own: &Own, store: &Store, k: &Kept) -> Result<()> {
    let m = drawn(own, store, k, k.changed)?;
    store.put(&m.id, &m)
}

/// The same for the same mail, however its headers were written: what tells
/// a draft of ours from one that another program changed.
fn print(raw: &[u8]) -> String {
    use std::hash::{Hash as _, Hasher as _};
    let m = Mail::read(raw, false);
    let mut h = std::hash::DefaultHasher::new();
    let (Body::Html(b) | Body::Text(b)) = &m.body;
    b.split_whitespace().for_each(|w| w.hash(&mut h));
    (&m.head.subject, compose::recipients(raw)).hash(&mut h);
    m.files.iter().for_each(|f| (&f.name, f.size).hash(&mut h));
    format!("{:016x}", h.finish())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sent {
    pub n: i64,
    pub thread: String,
    pub message: String,
    pub subject: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub sent: Vec<Sent>,
    /// Something about a draft is other than before.
    pub changed: bool,
    /// Another program was at it.
    pub skipped: bool,
}

/// Does what is to be done about the drafts of an account: sends, keeps,
/// throws away. `thorough`: also what waits after a fault.
pub fn round(own: &Own, store: &Store, api: &dyn Provider, now: i64, thorough: bool, stop: &dyn Fn() -> bool) -> std::result::Result<Report, Failure> {
    let mut report = Report::default();
    let Some(_turn) = store.lock("post")? else { return Ok(Report { skipped: true, ..report }) };
    let mut p = Post { own, store, api, now, report: &mut report };
    let mut first = None;
    let mut all: Vec<Kept> = own.drafts()?.into_iter().filter(|k| k.account == store.key).collect();
    // What is to be sent goes before what is only kept.
    all.sort_by_key(|k| (!matches!(k.state, State::Going | State::Waiting), k.n));
    for k in all {
        if stop() {
            return Err(Fault::Stopped.into());
        }
        let (n, state) = (k.n, k.state);
        let due = match state {
            State::Waiting => k.saved != k.version || k.due <= now,
            State::Writing => k.saved != k.version || !k.there.message.is_empty(),
            State::Going | State::Thrown => true,
            State::Elsewhere => !store.missing(std::slice::from_ref(&k.why), crate::store::Kept::Head)?.is_empty(),
            _ => false,
        };
        if !due || (k.next > now && !(thorough && k.tries > 0)) {
            continue;
        }
        let done = match state {
            State::Waiting => p.waiting(k),
            State::Going => p.going(k),
            State::Writing => p.writing(k),
            State::Elsewhere => p.elsewhere(&k),
            _ => p.thrown(k),
        };
        if let Err(e) = done {
            // (What this program can't do may be done by another one now.)
            if matches!(&e, Failure::There(f) if f.is_ours()) {
                return Err(e);
            }
            // It is tried again: later each time, and at once when the
            // person asks or the connection is back.
            if own.draft(n)?.is_some_and(|k| k.state != State::Refused) {
                own.set_rows("UPDATE drafts SET tries=tries+1, next=?2+min(300, 10<<min(tries, 5)) WHERE n=?1", [n, now])?;
            }
            first.get_or_insert(e);
        }
    }
    let remains: Vec<String> = {
        let db = own.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT draft FROM remains WHERE account=?1")?;
        s.query_map([&store.key], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
    };
    if first.is_none() {
        for d in remains {
            // (One that came and went between two looks at the changes isn't
            // among them, and would stay in the copy.)
            let there = api.draft(&d)?;
            match api.drop_draft(&d) {
                Ok(()) | Err(Fault::Unknown) => {}
                Err(e) => return Err(e.into()),
            }
            if let Some(t) = there {
                store.take_out(&t.message)?;
            }
            own.set_rows("DELETE FROM remains WHERE account=?1 AND draft=?2", [&store.key, &d])?;
        }
    }
    match first {
        Some(e) => Err(e),
        None => Ok(report),
    }
}

struct Post<'a> {
    own: &'a Own,
    store: &'a Store,
    api: &'a dyn Provider,
    now: i64,
    report: &'a mut Report,
}

type Step = std::result::Result<(), Failure>;

impl Post<'_> {
    fn say(&mut self, n: i64, state: State, why: &str) -> Step {
        self.report.changed = true;
        Ok(self.own.set_state(n, state, why, 0)?)
    }

    /// A draft that was taken up from another program is known by its message
    /// only. False: it isn't there any more, or it is another one by now, so
    /// what is here becomes a draft of its own.
    fn meet(&mut self, k: &mut Kept) -> std::result::Result<(), Failure> {
        if !k.there.draft.is_empty() || k.there.message.is_empty() {
            return Ok(());
        }
        let found = self.api.drafts()?.into_iter().find(|t| t.message == k.there.message);
        if found.is_none() {
            self.store.take_out(&k.message())?;
        }
        k.there = found.unwrap_or_default();
        self.own.set_rows("UPDATE drafts SET draft=?2, message=?3, thread=?4 WHERE n=?1", params![k.n, k.there.draft, k.there.message, k.there.thread])?;
        Ok(())
    }

    /// Nothing that was written is lost: here it is what the provider has.
    fn writing(&mut self, k: Kept) -> Step {
        if k.saved == k.version {
            // It is there and nobody writes in it. When the copy hasn't got
            // that message any more, another program changed it, or sent it.
            if self.store.missing(&[k.message()], crate::store::Kept::Head)?.is_empty() {
                return Ok(());
            }
            self.report.changed = true;
            return Ok(self.own.forget_draft(k.n)?);
        }
        self.keep(k, self.now).map(|_| ())
    }

    /// Brings it to the provider. None: something else has to happen first,
    /// and its state says what.
    fn keep(&mut self, mut k: Kept, at: i64) -> std::result::Result<Option<Kept>, Failure> {
        self.meet(&mut k)?;
        let mut old = k.message();
        let most = self.api.can().write;
        let raw = match written(self.own, &k, at, false) {
            Err(Trouble::Other(_)) if k.draft.along.iter().any(|a| !self.own.draft_folder(k.n).join(&a.file).exists()) => {
                self.say(k.n, State::Refused, why::FILE)?;
                return Ok(None);
            }
            other => other?,
        };
        if raw.len() as u64 > most {
            // (While it is being written the window says so by itself.)
            if k.state == State::Waiting {
                self.say(k.n, State::Refused, why::SIZE)?;
            } else {
                self.own.set_rows("UPDATE drafts SET next=?2 WHERE n=?1", [k.n, i64::MAX])?;
            }
            return Ok(None);
        }
        if !k.there.draft.is_empty() {
            match self.api.draft(&k.there.draft)? {
                Some(t) if t.message == k.there.message => {}
                Some(t) if !k.tried.is_empty() && self.is_ours(&k, &t.message)? => k.there.message = t.message,
                Some(t) => {
                    self.say(k.n, State::Elsewhere, &t.message)?;
                    return Ok(None);
                }
                // It was sent from elsewhere, or thrown away there.
                None if k.state == State::Waiting => return self.look(k).map(|()| None),
                None => k.there = There { thread: k.there.thread, ..There::default() },
            }
        } else if !k.tried.is_empty()
            && let Some(t) = self.lost(&k)?
        {
            k.there = t;
        }
        // What arrived before without an answer: the copy hears of it before
        // anything else can go wrong.
        if k.message() != old {
            if !k.there.message.is_empty() {
                self.show_there(&k, &old, at)?;
                old = k.message();
            }
            self.own.set_rows("UPDATE drafts SET draft=?2, message=?3 WHERE n=?1", params![k.n, k.there.draft, k.there.message])?;
        }
        self.own.set_rows("UPDATE drafts SET tried=?2 WHERE n=?1", params![k.n, print(&raw)])?;
        let draft = Some(k.there.draft.as_str()).filter(|d| !d.is_empty());
        let t = match self.api.keep_draft(draft, k.draft.thread(), &raw) {
            Err(Fault::Refused(_, words)) => {
                self.say(k.n, State::Refused, &words)?;
                return Ok(None);
            }
            // (Changes are off. It stays here.)
            Err(Fault::Guarded(_)) if k.state == State::Writing => {
                self.own.set_rows("UPDATE drafts SET tried='', next=?2 WHERE n=?1", [k.n, self.now + 600])?;
                return Ok(None);
            }
            Err(Fault::Guarded(_)) => {
                self.own.set_rows("UPDATE drafts SET tried='' WHERE n=?1", [k.n])?;
                self.say(k.n, State::Refused, why::OFF)?;
                return Ok(None);
            }
            // (Nothing left from here, so what was tried before still counts.)
            Err(f) if f.is_ours() => {
                self.own.set_rows("UPDATE drafts SET tried=?2 WHERE n=?1", params![k.n, k.tried])?;
                return Err(f.into());
            }
            other => other?,
        };
        self.own.set_rows("UPDATE drafts SET draft=?2, message=?3, thread=?4, saved=?5, tries=0 WHERE n=?1", params![k.n, t.draft, t.message, t.thread, k.version])?;
        (k.there, k.saved, k.tried) = (t, k.version, String::new());
        self.show_there(&k, &old, at)?;
        // (Only now do the copy and our own file say the same: see `ours`.)
        self.own.set_rows("UPDATE drafts SET tried='' WHERE n=?1", [k.n])?;
        self.report.changed = true;
        Ok(Some(k))
    }

    /// The copy has it under the name that the provider gave it.
    fn show_there(&self, k: &Kept, old: &str, at: i64) -> Result<()> {
        let m = drawn(self.own, self.store, k, at)?;
        self.store.put(old, &m)
    }

    /// Whether the message there is what we tried to bring when no answer
    /// came.
    fn is_ours(&self, k: &Kept, message: &str) -> std::result::Result<bool, Failure> {
        let got = self.api.fetch(&[message.to_owned()], How::Whole)?;
        Ok(got.iter().any(|g| matches!(g, Got::Here(m) if matches!(&m.raw, Raw::Whole(r) | Raw::Slim(r) if print(r) == k.tried))))
    }

    /// A new draft of which we never heard whether it arrived.
    fn lost(&self, k: &Kept) -> std::result::Result<Option<There>, Failure> {
        let mine: BTreeSet<String> = self.own.drafts()?.into_iter().map(|k| k.there.draft).collect();
        for t in self.api.drafts()?.into_iter().filter(|t| !mine.contains(&t.draft)).take(20) {
            if self.is_ours(k, &t.message)? {
                return Ok(Some(t));
            }
        }
        Ok(None)
    }

    fn waiting(&mut self, k: Kept) -> Step {
        if k.draft.everyone().is_empty() {
            return self.say(k.n, State::Refused, why::NOBODY);
        }
        if k.later && k.due + LATE < self.now {
            return self.say(k.n, State::Late, "");
        }
        // It is written with the time at which it goes.
        let at = k.due.max(self.now);
        let k = if k.saved != k.version || (k.due <= self.now && self.now - k.due > STALE) {
            match self.keep(k, at)? {
                Some(k) => k,
                None => return Ok(()),
            }
        } else {
            k
        };
        if k.due > self.now {
            return Ok(());
        }
        // Who gets it: as the provider has it now, and as the window showed
        // it when the person pressed Send.
        match self.api.draft(&k.there.draft)? {
            None => return self.look(k),
            Some(t) if t.message != k.there.message => return self.say(k.n, State::Elsewhere, &t.message),
            Some(t) if t.to != k.shown || k.draft.everyone() != k.shown => return self.say(k.n, State::Refused, why::PEOPLE),
            Some(_) => {}
        }
        // From here on it may have gone. (Unless the person held it just
        // now.)
        if self.own.set_rows("UPDATE drafts SET state=2, next=?2, tries=0 WHERE n=?1 AND state=1", [k.n, self.now + LOOK])? == 0 {
            return Ok(());
        }
        match self.api.send_draft(&k.there.draft) {
            Ok(Went::Yes(message, thread)) => self.went(&k, &message, &thread),
            Ok(Went::Handed) => self.handed(&k),
            Ok(Went::No) => Ok(self.own.set_state(k.n, State::Waiting, "", self.now)?),
            Ok(Went::Unsure) => {
                self.report.changed = true;
                Ok(())
            }
            // It didn't, for certain.
            Err(Fault::Guarded(_)) => self.say(k.n, State::Refused, why::OFF),
            Err(Fault::Refused(_, words)) => self.say(k.n, State::Refused, &words),
            Err(e @ (Fault::Wait(_) | Fault::SignIn | Fault::Off(_) | Fault::NotAllowed | Fault::NoKeyring | Fault::Locked)) => {
                self.own.set_state(k.n, State::Waiting, "", self.now)?;
                Err(e.into())
            }
            // Nobody knows.
            Err(e) => {
                self.report.changed = true;
                Err(e.into())
            }
        }
    }

    /// The answer was lost, or this program ended before it came.
    fn going(&mut self, k: Kept) -> Step {
        if k.why == why::HANDED {
            return self.file(&k);
        }
        if k.there.draft.is_empty() {
            return self.look(k);
        }
        match self.api.went(&k.there)? {
            Went::Handed => self.handed(&k),
            // (Whether the draft is still the one that was to go is seen
            // before it is sent, as always.)
            Went::No => {
                self.own.set_state(k.n, State::Waiting, "", 0)?;
                let k = self.own.draft(k.n)?;
                k.map_or(Ok(()), |k| self.waiting(k))
            }
            Went::Yes(message, thread) => self.went(&k, &message, &thread),
            Went::Unsure => self.look(k),
        }
    }

    /// They took it. That is written down before anything else, because from
    /// here on a second try would be a second mail.
    fn handed(&mut self, k: &Kept) -> Step {
        self.own.set_rows("UPDATE drafts SET state=2, why=?2, tries=0, next=0 WHERE n=?1", params![k.n, why::HANDED])?;
        self.report.changed = true;
        self.file(k)
    }

    fn file(&mut self, k: &Kept) -> Step {
        match self.api.file_sent(&k.there) {
            Ok((message, thread)) => self.went(k, &message, &thread),
            // It went, and somebody took it away there since.
            Err(Fault::Unknown) => {
                self.store.take_out(&k.message())?;
                self.own.forget_draft(k.n)?;
                self.report.sent.push(Sent { n: k.n, thread: k.thread(), message: k.message(), subject: k.draft.subject.clone() });
                self.report.changed = true;
                Ok(())
            }
            Err(e) => Err(e.into()),
        }
    }

    /// The other one of a draft that was changed elsewhere isn't what it was.
    fn elsewhere(&mut self, k: &Kept) -> Step {
        match self.api.draft(&k.there.draft)? {
            Some(t) if t.message == k.why => Ok(()),
            Some(t) => self.say(k.n, State::Elsewhere, &t.message),
            // It is gone, so ours is the only one.
            None => {
                self.own.set_rows("UPDATE drafts SET draft='', message='' WHERE n=?1", [k.n])?;
                self.say(k.n, State::Writing, "")?;
                Ok(self.own.draft(k.n)?.map_or(Ok(()), |k| show(self.own, self.store, &k))?)
            }
        }
    }

    /// The draft is gone. Was it sent?
    fn look(&mut self, k: Kept) -> Step {
        let sent = self.store.places()?.role(Role::Sent).map(|p| p.1.id.clone());
        let found = match self.api.conversation(&k.there.thread) {
            Err(Fault::Unknown) => Vec::new(),
            other => other?,
        };
        let subject = crate::list::bare(&k.draft.subject).to_owned();
        let everyone = if k.shown.is_empty() { k.draft.everyone() } else { k.shown.clone() };
        let ours = |m: &Message| {
            let Raw::Head(h) = &m.raw else { return false };
            let head = crate::mail::Head::read(h);
            sent.as_ref().is_some_and(|s| m.places.contains(s)) && m.at / 1000 > k.due - 3600 && crate::list::bare(&head.subject) == subject && compose::recipients(h) == everyone
        };
        let newest = found.iter().filter_map(|g| if let Got::Here(m) = g { Some(m) } else { None }).filter(|m| ours(m)).max_by_key(|m| m.at);
        if let Some(m) = newest {
            return self.went(&k, &m.id.clone(), &m.thread.clone());
        }
        // (It may take them a moment to put it there.)
        if k.tries + 1 < LOOKS {
            self.own.set_rows("UPDATE drafts SET state=2, tries=tries+1, next=?2 WHERE n=?1", [k.n, self.now + (LOOK << k.tries)])?;
            return Ok(());
        }
        // They have it no more, so here it is ours alone again. (Who is given
        // a mail apart from its draft still has that.)
        let there = if k.there.draft.is_empty() { None } else { self.api.draft(&k.there.draft)? };
        if there.is_none_or(|t| t.message != k.there.message) {
            self.store.take_out(&k.message())?;
            self.own.set_rows("UPDATE drafts SET draft='', message='' WHERE n=?1", [k.n])?;
        }
        self.say(k.n, State::Unsure, "")?;
        Ok(self.own.draft(k.n)?.map_or(Ok(()), |k| show(self.own, self.store, &k))?)
    }

    fn went(&mut self, k: &Kept, message: &str, thread: &str) -> Step {
        let how = if k.draft.size() > LARGE { How::Slim } else { How::Whole };
        let got = self.api.fetch(&[message.to_owned()], how).unwrap_or_default().pop();
        let m = match got {
            Some(Got::Here(m)) => *m,
            // It went, whatever the network does now.
            _ => {
                let places = self.store.places()?.role(Role::Sent).map(|p| p.1.id.clone()).into_iter().collect();
                let raw = Raw::Slim(written(self.own, k, k.due, true)?);
                Message { id: message.into(), thread: thread.into(), at: self.now * 1000, size: k.draft.size(), places, unread: false, starred: false, snippet: String::new(), raw }
            }
        };
        self.store.put(&k.message(), &m)?;
        if k.draft.remind > 0 {
            let at = crate::later::after_days(self.now, k.draft.remind, crate::clock::now().time_zone());
            self.own.set_time(&Time { account: k.account.clone(), thread: m.thread.clone(), wait: Wait::Answer, at, days: k.draft.remind, message: m.id.clone(), back: false })?;
        }
        // (The mail told who invited the person. Their own calendar hears it
        // too.)
        if let Some(s) = Some(&k.draft.calendar).filter(|c| !c.is_empty()).and_then(|c| crate::invite::Invitation::read(c)?.said()) {
            self.own.say(&s, self.now)?;
        }
        self.own.forget_draft(k.n)?;
        self.report.sent.push(Sent { n: k.n, thread: m.thread, message: m.id, subject: k.draft.subject.clone() });
        self.report.changed = true;
        Ok(())
    }

    fn thrown(&mut self, mut k: Kept) -> Step {
        self.meet(&mut k)?;
        self.store.take_out(&k.message())?;
        if !k.there.draft.is_empty() {
            match self.api.drop_draft(&k.there.draft) {
                Ok(()) | Err(Fault::Unknown) => {}
                Err(e) => return Err(e.into()),
            }
            self.own.set_rows("UPDATE drafts SET draft='', message='', thread='', saved=0 WHERE n=?1", [k.n])?;
        }
        if self.now >= k.changed + THROWN {
            self.own.forget_draft(k.n)?;
        } else {
            self.own.set_rows("UPDATE drafts SET next=?2 WHERE n=?1", [k.n, k.changed + THROWN])?;
        }
        Ok(())
    }
}
