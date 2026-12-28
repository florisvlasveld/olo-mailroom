//! What the person does to mail. Each change is on the disk before it
//! shows, names messages and never a conversation, and can be taken back.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{OptionalExtension as _, params};

use crate::{
    model::{Role, flag},
    provider::Mark,
    store::{LOCAL, Places, Result, Store, TO_MAKE, Trouble, Work, numbers},
};

/// The same change to some messages, by their number in the copy.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Edit {
    pub messages: Vec<i64>,
    pub mark: Mark,
}

/// Something that was done, and how to take it back.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Done {
    /// The changes it put in the queue.
    pub changes: Vec<i64>,
    pub back: Vec<Edit>,
}

impl Done {
    /// Nothing changed.
    pub fn is_empty(&self) -> bool {
        self.back.is_empty()
    }
}

/// A conversation as a window had it: an answer that came later isn't
/// touched by what is done to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Shown {
    pub thread: i64,
    /// The last message of it that the window knew. Below zero: it only
    /// knew when the last one came, in milliseconds.
    pub upto: i64,
}

/// What can be done to a conversation.
#[derive(Debug, Clone, PartialEq)]
pub enum Verb {
    /// Out of the inbox, and read.
    Done,
    /// Back into the inbox, from wherever it is.
    ToInbox,
    Star(bool),
    Read(bool),
    /// Adds this place, or takes it away.
    Label(i64, bool),
    /// Into this place, and out of the inbox and the one it is shown in.
    Move {
        to: i64,
        from: Option<i64>,
    },
    Trash,
    Spam,
    /// Out of the inbox for later: without a time, or at one that Mailroom's
    /// own file has.
    Aside,
    Snooze,
    /// What was snoozed into the inbox again.
    Back,
    /// Out of the inbox, with every answer that comes.
    Mute(bool),
}

/// The two places where something waits for later.
const LATER: [Role; 2] = [Role::Aside, Role::Snoozed];

/// A change on its way to the provider.
#[derive(Debug, Clone, PartialEq)]
pub struct Going {
    pub n: i64,
    /// The provider's IDs.
    pub ids: Vec<String>,
    pub mark: Mark,
}

/// A change that was refused.
#[derive(Debug, Clone, PartialEq)]
pub struct Refused {
    pub n: i64,
    pub why: String,
    /// The conversation of one of its messages, to show it.
    pub thread: Option<i64>,
    pub subject: String,
    /// What was to be done.
    pub mark: Mark,
}

/// What the provider doesn't have yet.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Waiting {
    pub changes: usize,
    pub refused: Vec<Refused>,
}

impl Store {
    /// What a verb means for these conversations. Nothing, when it is so
    /// already.
    pub fn edits(&self, verb: &Verb, on: &[Shown]) -> Result<Vec<Edit>> {
        match verb {
            Verb::Aside => self.ours(Role::Aside)?,
            Verb::Snooze => self.ours(Role::Snoozed)?,
            Verb::Mute(true) => self.ours(Role::Muted)?,
            _ => {}
        }
        let places = self.places()?;
        let id = |n: i64| places.get(n).map(|p| p.id.clone());
        let role = |r: Role| places.role(r).map(|p| p.1.id.clone());
        let ids = |r: &[Role]| r.iter().filter_map(|r| role(*r)).collect::<Vec<String>>();
        // Where the archive is a label, a mail that goes to a place of its
        // own again loses it.
        let archive = |to: Option<i64>| places.role(Role::Archive).filter(|a| !a.1.alone && to != Some(a.0)).map(|a| a.1.id.clone());
        let mark = match verb {
            Verb::Done => Mark { remove: ids(&[Role::Inbox, Role::Aside, Role::Snoozed]), unread: Some(false), ..Mark::default() },
            Verb::ToInbox => {
                let remove = ids(&[Role::Trash, Role::Spam, Role::Aside, Role::Snoozed, Role::Muted]);
                Mark { add: ids(&[Role::Inbox]), remove: remove.into_iter().chain(archive(None)).collect(), ..Mark::default() }
            }
            Verb::Star(yes) => Mark { starred: Some(*yes), ..Mark::default() },
            Verb::Read(yes) => Mark { unread: Some(!yes), ..Mark::default() },
            Verb::Label(n, true) => Mark { add: id(*n).into_iter().collect(), ..Mark::default() },
            Verb::Label(n, false) => Mark { remove: id(*n).into_iter().collect(), ..Mark::default() },
            Verb::Move { to, from } => {
                let from = from.and_then(|n| places.get(n)).filter(|p| p.role == Role::Own).map(|p| p.id.clone());
                Mark { add: id(*to).into_iter().collect(), remove: ids(&[Role::Inbox, Role::Aside, Role::Snoozed]).into_iter().chain(from).chain(archive(Some(*to))).collect(), ..Mark::default() }
            }
            Verb::Trash => trashed(&places),
            Verb::Spam => away(&places, Role::Spam, &[Role::Inbox, Role::Aside, Role::Snoozed]),
            Verb::Aside => Mark { add: ids(&[Role::Aside]), remove: ids(&[Role::Inbox, Role::Snoozed]).into_iter().chain(archive(None)).collect(), ..Mark::default() },
            Verb::Snooze => Mark { add: ids(&[Role::Snoozed]), remove: ids(&[Role::Inbox, Role::Aside]).into_iter().chain(archive(None)).collect(), ..Mark::default() },
            Verb::Back => Mark { add: ids(&[Role::Inbox]), remove: ids(&[Role::Snoozed]), ..Mark::default() },
            Verb::Mute(true) => Mark { add: ids(&[Role::Muted]), remove: ids(&[Role::Inbox, Role::Aside, Role::Snoozed]), unread: Some(false), ..Mark::default() },
            Verb::Mute(false) => Mark { remove: ids(&[Role::Muted]), ..Mark::default() },
        };
        let number = |r: Role| places.role(r).map(|p| p.0);
        let (inbox, snoozed, later) = (number(Role::Inbox), number(Role::Snoozed), LATER.map(number));
        let db = self.db.lock().unwrap();
        let mut all =
            db.prepare_cached("SELECT m.n, m.flags, (SELECT group_concat(place, ' ') FROM placed WHERE message=m.n) FROM messages m WHERE m.thread=?1 AND CASE WHEN ?2<0 THEN m.at<=-?2 ELSE m.n<=?2 END ORDER BY m.at DESC, m.n DESC")?;
        let mut messages = Vec::new();
        for s in on {
            let of: Vec<(i64, i64, BTreeSet<i64>)> =
                all.query_map(params![s.thread, s.upto], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<String>>(2)?.map(|p| numbers(&p)).unwrap_or_default())))?.collect::<rusqlite::Result<_>>()?;
            // (A draft in a conversation stays where it is.)
            let mail = || of.iter().filter(|m| m.1 & flag::DRAFT == 0);
            let at = |m: &(i64, i64, BTreeSet<i64>), p: Option<i64>| p.is_some_and(|p| m.2.contains(&p));
            let shows = |m: &(i64, i64, BTreeSet<i64>)| at(m, inbox) || later.iter().any(|p| at(m, *p));
            let newest = || mail().find(|m| m.1 & flag::MINE == 0).or_else(|| mail().next());
            match verb {
                Verb::Done => messages.extend(mail().filter(|m| shows(m)).map(|m| m.0)),
                // What waits is what was in the inbox, and that comes back.
                Verb::Aside | Verb::Snooze if mail().any(shows) => messages.extend(mail().filter(|m| shows(m)).map(|m| m.0)),
                Verb::Aside | Verb::Snooze => messages.extend(newest().map(|m| m.0)),
                // (What the person sent stays among what they sent.)
                Verb::Mute(true) if mail().any(|m| m.1 & flag::MINE == 0) => messages.extend(mail().filter(|m| m.1 & flag::MINE == 0 || shows(m)).map(|m| m.0)),
                Verb::Back => messages.extend(mail().filter(|m| at(m, snoozed)).map(|m| m.0)),
                // As Gmail does it: the newest gets the star, and all lose it.
                Verb::Star(true) => messages.extend(mail().next().map(|m| m.0)),
                Verb::Read(false) => messages.extend(newest().map(|m| m.0)),
                // What the person wrote doesn't come into the inbox.
                Verb::ToInbox => messages.extend(mail().filter(|m| m.1 & flag::MINE == 0 || of.len() == 1 || shows(m)).map(|m| m.0)),
                Verb::Trash | Verb::Spam => messages.extend(of.iter().map(|m| m.0)),
                _ => messages.extend(mail().map(|m| m.0)),
            }
        }
        Ok(if messages.is_empty() || mark.is_empty() { Vec::new() } else { vec![Edit { messages, mark }] })
    }

    /// The same for all mail of one sender that is in the inbox, whoever else
    /// writes in those conversations.
    pub fn edits_from(&self, verb: &Verb, email: &str) -> Result<Vec<Edit>> {
        let places = self.places()?;
        let mark = match verb {
            Verb::Trash => trashed(&places),
            _ => Mark { remove: places.role(Role::Inbox).map(|p| p.1.id.clone()).into_iter().collect(), unread: Some(false), ..Mark::default() },
        };
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT m.n FROM messages m JOIN placed p ON p.message=m.n AND p.place=?2 WHERE m.from_email=?1 AND m.flags & ?3 = 0 ORDER BY m.n")?;
        let messages: Vec<i64> = s.query_map(params![email, places.role(Role::Inbox).map(|p| p.0), flag::DRAFT], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(if messages.is_empty() { Vec::new() } else { vec![Edit { messages, mark }] })
    }

    /// Puts changes in the queue. Messages that are so already are left out.
    pub fn act(&self, edits: &[Edit], now: i64) -> Result<Done> {
        if edits.iter().all(|e| e.messages.is_empty() || e.mark.is_empty()) {
            return Ok(Done::default());
        }
        self.write(|w| {
            let mut done = Done::default();
            let mut back: BTreeMap<String, Edit> = BTreeMap::new();
            for e in edits {
                // (What takes something back was written down a while ago.)
                let e = Edit { messages: e.messages.clone(), mark: w.as_now(&e.mark)? };
                done.changes.extend(queue(w, &e, now, &mut back)?);
            }
            done.back = back.into_values().collect();
            Ok(done)
        })
    }

    /// Takes something back: before it was sent it is taken out of the
    /// queue, and after that the opposite goes. The answer takes this back
    /// again.
    pub fn undo(&self, done: &Done, now: i64) -> Result<Done> {
        let taken = self.write(|w| {
            let mut edits = Vec::new();
            for c in &done.changes {
                let found: Option<String> = w.t.query_row("SELECT mark FROM changes WHERE n=?1 AND going=0", [c], |r| r.get(0)).optional()?;
                let Some(mark) = found else { return Ok(None) };
                edits.push((*c, Edit { messages: messages_of(w, *c)?, mark: serde_json::from_str(&mark).unwrap_or_default() }));
            }
            for (c, e) in &edits {
                drop_change(w, *c, &e.messages)?;
            }
            Ok(Some(edits.into_iter().map(|e| e.1).collect::<Vec<_>>()))
        })?;
        match taken {
            Some(back) if !back.is_empty() => Ok(Done { changes: Vec::new(), back }),
            _ => self.act(&done.back, now),
        }
    }

    pub fn waiting(&self) -> Result<Waiting> {
        let db = self.db.lock().unwrap();
        let changes = db.prepare_cached("SELECT count(*) FROM changes WHERE why=''")?.query_row([], |r| r.get::<_, i64>(0))? as usize;
        let mut s = db.prepare_cached(
            "SELECT c.n, c.why, m.thread, m.subject, c.mark FROM changes c LEFT JOIN messages m ON m.n=(SELECT min(message) FROM changing WHERE change=c.n) WHERE c.why<>'' ORDER BY c.n",
        )?;
        let refused = s
            .query_map([], |r| {
                let mark = serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default();
                Ok(Refused { n: r.get(0)?, why: r.get(1)?, thread: r.get(2)?, subject: r.get::<_, Option<String>>(3)?.unwrap_or_default(), mark })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Waiting { changes, refused })
    }

    /// The next change to send. From here on it counts as sent when someone
    /// takes it back.
    pub(crate) fn next_change(&self, after: i64) -> Result<Option<Going>> {
        let db = self.db.lock().unwrap();
        let found: Option<(i64, String)> = db.query_row("SELECT n, mark FROM changes WHERE why='' AND n>?1 ORDER BY n LIMIT 1", [after], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let Some((n, mark)) = found else { return Ok(None) };
        db.execute("UPDATE changes SET going=1 WHERE n=?1", [n])?;
        let mut s = db.prepare_cached("SELECT m.id FROM changing g JOIN messages m ON m.n=g.message WHERE g.change=?1 ORDER BY m.n")?;
        let ids = s.query_map([n], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(Some(Going { n, ids, mark: serde_json::from_str(&mark).unwrap_or_default() }))
    }

    /// The provider has it. What was refused before and is about the same
    /// no longer counts: the person has done something else since.
    pub(crate) fn arrived(&self, g: &Going) -> Result<()> {
        self.write(|w| {
            let on = messages_of(w, g.n)?;
            let refused: Vec<(i64, String)> = {
                let mut s = w.t.prepare_cached("SELECT n, mark FROM changes WHERE why<>'' AND n<?1")?;
                s.query_map([g.n], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
            };
            for (n, _) in refused.iter().filter(|r| serde_json::from_str::<Mark>(&r.1).is_ok_and(|m| m.is_old_after(&g.mark))) {
                for m in &on {
                    w.t.prepare_cached("DELETE FROM changing WHERE change=?1 AND message=?2")?.execute([n, m])?;
                }
                w.t.prepare_cached("DELETE FROM changes WHERE n=?1 AND NOT EXISTS(SELECT 1 FROM changing WHERE change=?1)")?.execute([n])?;
            }
            w.t.execute("DELETE FROM changing WHERE change=?1", [g.n])?;
            w.t.execute("DELETE FROM changes WHERE n=?1", [g.n])?;
            for n in on {
                let id: Option<String> = w.t.prepare_cached("SELECT id FROM messages WHERE n=?1")?.query_row([n], |r| r.get(0)).optional()?;
                if let Some(id) = id {
                    w.said(&id, &g.mark)?;
                }
            }
            Ok(())
        })
    }

    pub(crate) fn refuse(&self, n: i64, why: &str) -> Result<()> {
        self.write(|w| Ok(w.t.execute("UPDATE changes SET why=?2, going=0 WHERE n=?1", params![n, if why.is_empty() { "?" } else { why }]).map(|_| ())?))
    }

    /// Sends a refused change once more.
    pub fn retry(&self, n: i64) -> Result<()> {
        self.write(|w| Ok(w.t.execute("UPDATE changes SET why='' WHERE n=?1", [n]).map(|_| ())?))
    }

    /// Lets a refused change go: the mail shows as the provider has it.
    pub fn discard(&self, n: i64) -> Result<()> {
        self.write(|w| {
            let on = messages_of(w, n)?;
            drop_change(w, n, &on)
        })
    }
}

/// To Trash, from wherever it is.
pub(crate) fn trashed(places: &Places) -> Mark {
    away(places, Role::Trash, &[Role::Inbox, Role::Spam, Role::Aside, Role::Snoozed])
}

/// To Trash or Spam, and out of these. Where a mail with labels always has
/// one, it leaves the others too: such a provider shows it at each label that
/// it still has, also from Trash. (Gmail doesn't.)
fn away(places: &Places, to: Role, from: &[Role]) -> Mark {
    let id = |r: Role| places.role(r).map(|p| p.1.id.clone());
    let add: Vec<String> = id(to).into_iter().collect();
    let mut remove: Vec<String> = from.iter().filter_map(|r| id(*r)).collect();
    if !add.is_empty() && places.role(Role::Archive).is_some_and(|a| !a.1.alone) {
        let others = places.all.iter().map(|p| &p.1.id).filter(|p| !p.starts_with(TO_MAKE) && !add.contains(p) && !remove.contains(p));
        let others: Vec<String> = others.cloned().collect();
        remove.extend(others);
    }
    Mark { add, remove, ..Mark::default() }
}

/// Puts one change in the queue and lays it over the copy. The answer is its
/// number, and `back` gets what takes it back.
pub(crate) fn queue(w: &mut Work, e: &Edit, now: i64, back: &mut BTreeMap<String, Edit>) -> Result<Option<i64>> {
    let mut changed = Vec::new();
    for n in &e.messages {
        if let Some(b) = opposite(w, *n, &e.mark)? {
            back.entry(serde_json::to_string(&b).unwrap_or_default()).or_insert_with(|| Edit { messages: Vec::new(), mark: b }).messages.push(*n);
            changed.push(*n);
        }
    }
    if changed.is_empty() {
        return Ok(None);
    }
    w.t.execute("INSERT INTO changes(mark, at) VALUES(?1, ?2)", params![serde_json::to_string(&e.mark).unwrap_or_default(), now])?;
    let c = w.t.last_insert_rowid();
    for n in changed {
        w.t.prepare_cached("INSERT OR IGNORE INTO changing VALUES(?1, ?2)")?.execute([n, c])?;
        w.settle(n)?;
    }
    Ok(Some(c))
}

fn messages_of(w: &Work, change: i64) -> Result<Vec<i64>> {
    let mut s = w.t.prepare_cached("SELECT message FROM changing WHERE change=?1")?;
    Ok(s.query_map([change], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
}

fn drop_change(w: &mut Work, change: i64, on: &[i64]) -> Result<()> {
    w.t.execute("DELETE FROM changing WHERE change=?1", [change])?;
    w.t.execute("DELETE FROM changes WHERE n=?1", [change])?;
    on.iter().try_for_each(|n| w.settle(*n))
}

/// What would make a message as it is now again, once `mark` is done. None:
/// it is so already.
fn opposite(w: &Work, n: i64, mark: &Mark) -> Result<Option<Mark>> {
    let flags: Option<i64> = w.t.prepare_cached(&format!("SELECT flags FROM messages WHERE n=?1 AND id NOT LIKE '{LOCAL}%'"))?.query_row([n], |r| r.get(0)).optional()?;
    // (What is only here has no marks there.)
    let Some(flags) = flags else { return Ok(None) };
    let before: BTreeSet<i64> = {
        let mut s = w.t.prepare_cached("SELECT place FROM placed WHERE message=?1")?;
        s.query_map([n], |r| r.get(0))?.collect::<rusqlite::Result<_>>().map_err(Trouble::from)?
    };
    let mut after = before.clone();
    w.places.mark(&mut after, mark);
    let ids = |places: &Places, a: &BTreeSet<i64>, b: &BTreeSet<i64>| a.difference(b).filter_map(|n| places.get(*n)).map(|p| p.id.clone()).collect::<Vec<_>>();
    let was = |to: Option<bool>, bit: i64| to.filter(|t| *t != (flags & bit != 0)).map(|t| !t);
    let back = Mark { add: ids(&w.places, &before, &after), remove: ids(&w.places, &after, &before), unread: was(mark.unread, flag::UNREAD), starred: was(mark.starred, flag::STARRED) };
    Ok((!back.is_empty()).then_some(back))
}
