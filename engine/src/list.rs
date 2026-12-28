//! What a window reads from the copy. A list has one small entry for every
//! conversation, and the words of the few that are in view: a mailbox can
//! have hundreds of thousands.

use std::collections::HashMap;

use rusqlite::{OptionalExtension as _, params, types::Value as Sql};

use olo_calendar::event::Answer;

use crate::{
    model::{Address, Group, NEW, Role, flag},
    queue::Shown,
    search::{Look, Named, Query},
    store::{LINE, Line, Result, Store},
};

/// A conversation in a list, without its words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub thread: i64,
    /// When its newest message in this place came, in thousandths of a
    /// second since 1970.
    pub at: i64,
    pub group: Group,
    pub flags: u16,
}

impl Entry {
    pub fn is(&self, f: i64) -> bool {
        i64::from(self.flags) & f != 0
    }
}

/// The words of a conversation in a list.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub shown: Shown,
    /// The provider's ID of the conversation.
    pub id: String,
    /// Who it is from, or to whom when the person wrote all of it.
    pub who: Address,
    pub to: bool,
    /// How many more it went to.
    pub others: usize,
    pub subject: String,
    /// The first words of its newest message, and whether the person wrote
    /// that one.
    pub first: String,
    pub mine: bool,
    pub count: usize,
    /// Where it stands: what came back is as new as that.
    pub at: i64,
    /// When its last mail was sent.
    pub sent: i64,
    pub flags: i64,
    pub group: Group,
    /// A change of it was refused.
    pub refused: bool,
    /// The message with the invitation that it ends with, apart from the
    /// person's own answer to it.
    pub invite: Option<i64>,
    /// The labels of its messages, without the one whose list this is.
    pub labels: Vec<i64>,
    /// What the person said to that. (`Store::rows` doesn't know it.)
    pub said: Option<Answer>,
}

/// How many conversations a place has, and how many of them aren't read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Count {
    pub all: i64,
    pub unread: i64,
    /// Those of them whose senders are all new.
    pub new: i64,
    pub new_unread: i64,
}

impl Count {
    /// Without what is held.
    pub fn known(self) -> Count {
        Count { all: self.all - self.new, unread: self.unread - self.new_unread, new: 0, new_unread: 0 }
    }
}

/// Someone whose mail is in a list: how many conversations, and in how many
/// of them something isn't read.
#[derive(Debug, Clone, PartialEq, Hash)]
pub struct Sender {
    pub who: Address,
    pub all: usize,
    pub unread: usize,
}

impl Sender {
    /// Adds them to `all`, or to who is there already under this address or
    /// this name.
    pub fn join(self, all: &mut Vec<Sender>) {
        match all.iter_mut().find(|o| o.who.email == self.who.email || (!self.who.name.is_empty() && o.who.name == self.who.name)) {
            Some(o) => (o.all, o.unread) = (o.all + self.all, o.unread + self.unread),
            None => all.push(self),
        }
    }
}

/// Someone who never wrote before and that the person hasn't decided about.
#[derive(Debug, Clone, PartialEq)]
pub struct Stranger {
    pub who: Address,
    /// Their conversations in the inbox, the newest first.
    pub threads: Vec<i64>,
}

/// A subject without what programs put before it for an answer.
pub fn bare(subject: &str) -> &str {
    let mut s = subject.trim();
    loop {
        let Some((before, rest)) = s.split_once(':') else { return s };
        // ("Re[2]: " too.)
        let word = before.split('[').next().unwrap_or(before).trim().to_lowercase();
        if !matches!(word.as_str(), "re" | "fw" | "fwd" | "aw" | "wg" | "antw" | "doorst" | "sv" | "vs" | "vb" | "rv" | "tr" | "res" | "enc" | "odp" | "ynt") || rest.trim().is_empty() {
            return s;
        }
        s = rest.trim_start();
    }
}

/// [`flag::UNSENT`], when that is so.
pub fn unsent(all: &[Line]) -> i64 {
    if !all.is_empty() && all.iter().all(|l| l.is(flag::DRAFT)) { flag::UNSENT } else { 0 }
}

impl Store {
    /// Everything in a place, the newest first.
    pub fn entries(&self, place: i64) -> Result<Vec<Entry>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT thread, at, kind, flags FROM rows WHERE place=?1 ORDER BY at DESC, thread DESC")?;
        Ok(s.query_map([place], entry)?.collect::<rusqlite::Result<_>>()?)
    }

    /// How many conversations there are in each place, by kind.
    pub fn counts(&self) -> Result<HashMap<(i64, Group), Count>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT place, kind, threads, unread FROM counts WHERE threads>0")?;
        let mut out: HashMap<(i64, Group), Count> = HashMap::new();
        for r in s.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?)))? {
            let (place, kind, all, unread) = r?;
            let c = out.entry((place, Group::from_code(kind))).or_default();
            (c.all, c.unread) = (c.all + all, c.unread + unread);
            if kind & NEW != 0 {
                (c.new, c.new_unread) = (all, unread);
            }
        }
        Ok(out)
    }

    /// Who is new in the inbox, those with the newest mail first.
    pub fn strangers(&self) -> Result<Vec<Stranger>> {
        let Some(inbox) = self.places()?.role(Role::Inbox).map(|p| p.0) else { return Ok(Vec::new()) };
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached(
            "SELECT r.thread, m.from_name, m.from_email FROM rows r JOIN messages m ON m.n=(SELECT n FROM messages WHERE thread=r.thread AND flags & 48 = 0 ORDER BY at DESC, n DESC LIMIT 1)
             WHERE r.place=?1 AND r.kind & ?2 <> 0 ORDER BY r.at DESC, r.thread DESC",
        )?;
        let mut out: Vec<Stranger> = Vec::new();
        for r in s.query_map([inbox, NEW], |r| Ok((r.get::<_, i64>(0)?, Address { name: r.get(1)?, email: r.get(2)? })))? {
            let (thread, who) = r?;
            match out.iter_mut().find(|s| s.who.email == who.email) {
                Some(s) => s.threads.push(thread),
                None => out.push(Stranger { who, threads: vec![thread] }),
            }
        }
        Ok(out)
    }

    /// These conversations as entries of a list, the newest first: for one
    /// that is no place.
    pub fn some(&self, threads: &[i64]) -> Result<Vec<Entry>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT thread, at, kind, flags FROM rows WHERE thread=?1 ORDER BY place=1 DESC LIMIT 1")?;
        let mut out = Vec::new();
        for t in threads {
            out.extend(s.query_row([t], entry).optional()?);
        }
        out.sort_by_key(|e: &Entry| std::cmp::Reverse((e.at, e.thread)));
        Ok(out)
    }

    /// How much came from this address since then, and how much of it was
    /// read.
    pub fn mail_of(&self, email: &str, since: i64) -> Result<(usize, usize)> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT count(*), coalesce(sum(flags & ?3 = 0), 0) FROM messages WHERE from_email=?1 AND at>=?2")?;
        Ok(s.query_row(rusqlite::params![email, since, flag::UNREAD], |r| Ok((r.get::<_, i64>(0)? as usize, r.get::<_, i64>(1)? as usize)))?)
    }

    /// The words of these conversations, as they are in `place`. One that
    /// went meanwhile is left out.
    pub fn rows(&self, place: i64, threads: &[i64]) -> Result<Vec<Row>> {
        let places = self.places()?;
        let outbound = places.get(place).is_some_and(|p| matches!(p.role, Role::Sent | Role::Drafts));
        let db = self.db.lock().unwrap();
        let mut lines = db.prepare_cached(&format!("SELECT {LINE} FROM messages m WHERE m.thread=?1 ORDER BY m.at, m.n"))?;
        let mut head = db.prepare_cached(
            "SELECT t.id, r.at, r.kind, EXISTS(SELECT 1 FROM changes c JOIN changing g ON g.change=c.n JOIN messages m ON m.n=g.message WHERE m.thread=t.n AND c.why<>''), r.flags
             FROM threads t LEFT JOIN rows r ON r.thread=t.n AND r.place=?2 WHERE t.n=?1",
        )?;
        let mut labels = db.prepare_cached("SELECT DISTINCT p.place FROM messages m JOIN placed p ON p.message=m.n WHERE m.thread=?1 AND p.place<>?2")?;
        let mut out = Vec::with_capacity(threads.len());
        for t in threads {
            type Head = (String, Option<i64>, Option<i64>, bool, Option<i64>);
            let found: Option<Head> = head.query_row([*t, place], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).optional()?;
            let all: Vec<Line> = lines.query_map([t], Line::read)?.collect::<rusqlite::Result<_>>()?;
            let (Some((id, at, kind, refused, flags)), Some(last), Some(first)) = (found, all.last(), all.first()) else { continue };
            let theirs = all.iter().rev().find(|l| !l.is(flag::MINE | flag::DRAFT));
            // In Sent it matters to whom, elsewhere from whom.
            let to = outbound || theirs.is_none();
            let shown = if outbound { all.iter().rev().find(|l| l.is(flag::MINE | flag::DRAFT)).unwrap_or(last) } else { last };
            let (who, others) = match theirs.filter(|_| !to) {
                Some(l) => (l.from.clone(), 0),
                None => {
                    let to = &shown.others;
                    let mut all = to.to.iter().chain(&to.cc).chain(&to.bcc);
                    (all.next().cloned().unwrap_or_default(), all.count())
                }
            };
            let invite = all.iter().rev().find(|l| !l.is(flag::DRAFT) && !(l.is(flag::MINE) && l.is(flag::INVITE))).filter(|l| !outbound && l.is(flag::INVITE));
            out.push(Row {
                shown: Shown { thread: *t, upto: all.iter().map(|l| l.n).max().unwrap_or(0) },
                id,
                who,
                to,
                others,
                subject: bare(&first.subject).to_owned(),
                first: shown.first.clone(),
                mine: shown.is(flag::MINE) && !to,
                count: all.len(),
                at: at.unwrap_or(last.at),
                sent: last.at,
                flags: flags.unwrap_or_else(|| all.iter().fold(0, |f, l| f | l.flags)) | new(kind.unwrap_or(0)) | unsent(&all),
                group: Group::from_code(kind.unwrap_or(last.group.code())),
                refused,
                invite: invite.map(|l| l.n),
                // (In the order of the places.)
                labels: {
                    let on: Vec<i64> = labels.query_map([*t, place], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
                    places.all.iter().filter(|p| p.1.role == Role::Own && on.contains(&p.0)).map(|p| p.0).collect()
                },
                said: None,
            });
        }
        Ok(out)
    }

    /// Who the mail of a kind in a place is from: those with something unread
    /// first, and of both the one with the newest. Only the newest 300
    /// conversations are looked at.
    /// Without new senders when those are held.
    pub fn senders(&self, place: i64, group: Group, hold: bool) -> Result<Vec<Sender>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached(
            "SELECT (SELECT m.from_name || char(0) || m.from_email FROM messages m WHERE m.thread=r.thread AND m.flags & 48 = 0 ORDER BY m.at DESC LIMIT 1), r.flags & 1 FROM rows r WHERE r.place=?1 AND r.kind IN (?2, ?3) ORDER BY r.at DESC LIMIT 300",
        )?;
        let mut out: Vec<Sender> = Vec::new();
        for r in s.query_map([place, group.code(), group.code() | if hold { 0 } else { NEW }], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, bool>(1)?)))? {
            let (who, new) = r?;
            let who = who.unwrap_or_default();
            let (name, email) = who.split_once('\0').unwrap_or(("", &who));
            Sender { who: Address { name: name.into(), email: email.into() }, all: 1, unread: usize::from(new) }.join(&mut out);
        }
        out.sort_by_key(|s| s.unread == 0);
        Ok(out)
    }

    /// All messages of a conversation, the oldest first.
    pub fn conversation(&self, thread: i64) -> Result<Vec<Line>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached(&format!("SELECT {LINE} FROM messages m WHERE m.thread=?1 ORDER BY m.at, m.n"))?;
        Ok(s.query_map([thread], Line::read)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn line(&self, n: i64) -> Result<Option<Line>> {
        let db = self.db.lock().unwrap();
        Ok(db.prepare_cached(&format!("SELECT {LINE} FROM messages m WHERE m.n=?1"))?.query_row([n], Line::read).optional()?)
    }

    /// The last message that came from this address.
    pub fn last_of(&self, email: &str) -> Result<Option<Line>> {
        let db = self.db.lock().unwrap();
        Ok(db.prepare_cached(&format!("SELECT {LINE} FROM messages m WHERE m.from_email=?1 ORDER BY m.at DESC LIMIT 1"))?.query_row([email], Line::read).optional()?)
    }

    /// The places that a conversation is in.
    pub fn places_of(&self, thread: i64) -> Result<Vec<i64>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT place FROM rows WHERE thread=?1 ORDER BY place")?;
        Ok(s.query_map([thread], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// A conversation by the provider's ID, of itself or of a message in it.
    pub fn thread(&self, id: &str) -> Result<Option<i64>> {
        let db = self.db.lock().unwrap();
        Ok(db.query_row("SELECT n FROM threads WHERE id=?1 UNION ALL SELECT thread FROM messages WHERE id=?1 LIMIT 1", [id], |r| r.get(0)).optional()?)
    }

    /// A message by the provider's ID.
    pub fn message(&self, id: &str) -> Result<Option<i64>> {
        Ok(self.db.lock().unwrap().query_row("SELECT n FROM messages WHERE id=?1", [id], |r| r.get(0)).optional()?)
    }

    pub fn thread_id(&self, thread: i64) -> Result<Option<String>> {
        Ok(self.db.lock().unwrap().query_row("SELECT id FROM threads WHERE n=?1", [thread], |r| r.get(0)).optional()?)
    }

    /// The conversations with a message that answers this question, the
    /// newest first, `most` at most.
    pub fn find(&self, q: &Query, most: usize) -> Result<Vec<Entry>> {
        self.find_after(q, most, 2000)
    }

    /// The same, where the first look is at this many of the newest.
    #[doc(hidden)]
    pub fn find_after(&self, q: &Query, most: usize, newest: usize) -> Result<Vec<Entry>> {
        let places = self.places()?;
        let named = |n: &Named| match n {
            Named::Role(r) => places.all.iter().filter(|p| p.1.role == *r).map(|p| p.0).collect(),
            Named::Label(l) => places.named(l),
        };
        const FLAGS: &str = "(SELECT max(flags & 1) | max(flags & 2) | max(flags & 4) FROM messages WHERE thread=m.thread)";
        let db = self.db.lock().unwrap();
        // A word that most mails have is in the newest ones too. Looking
        // those over first is much quicker than gathering all that have it.
        let since: Option<i64> = db.prepare_cached("SELECT at FROM messages WHERE at<?2 ORDER BY at DESC LIMIT 1 OFFSET ?1")?.query_row(params![newest as i64, q.until()], |r| r.get(0)).optional()?;
        if let Some(since) = since {
            let mut params: Vec<Sql> = Vec::new();
            let condition = q.sql(&named, &self.me, Look::Each, &mut params);
            params.push(Sql::Integer(since));
            let mut s = db.prepare(&format!("SELECT m.thread, m.at, m.kind, {FLAGS} FROM messages m INDEXED BY messages_at WHERE {condition} AND m.at>? ORDER BY m.at DESC, m.thread DESC"))?;
            let (mut out, mut seen) = (Vec::new(), std::collections::HashSet::new());
            for e in s.query_map(rusqlite::params_from_iter(params), entry)? {
                let e = e?;
                if seen.insert(e.thread) {
                    out.push(e);
                }
                if out.len() == most {
                    return Ok(out);
                }
            }
        }
        let mut params: Vec<Sql> = Vec::new();
        let condition = q.sql(&named, &self.me, Look::All, &mut params);
        params.push(Sql::Integer(most as i64));
        let sql = format!("SELECT m.thread, max(m.at), m.kind, {FLAGS} FROM messages m WHERE {condition} GROUP BY m.thread ORDER BY 2 DESC, 1 DESC LIMIT ?");
        let mut s = db.prepare(&sql)?;
        Ok(s.query_map(rusqlite::params_from_iter(params), entry)?.collect::<rusqlite::Result<_>>()?)
    }

    /// People whose name or address has a word that begins so. Those the
    /// person writes to come first.
    pub fn people(&self, begins: &str, most: usize) -> Result<Vec<Address>> {
        let b = begins.to_lowercase().replace(['%', '_', '\\'], "");
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached(
            "SELECT name, email FROM people WHERE email<>?4 AND (email LIKE ?1 OR name LIKE ?1 OR name LIKE ?2 OR email LIKE ?5) ORDER BY wrote>0 DESC, min(wrote, 20) + min(got, 5) DESC, last DESC LIMIT ?3",
        )?;
        Ok(s.query_map(params![format!("{b}%"), format!("% {b}%"), most as i64, self.me, format!("%@{b}%")], |r| Ok(Address { name: r.get(0)?, email: r.get(1)? }))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// What someone with this address is called, as far as the mail says.
    pub fn called(&self, email: &str) -> Result<Option<String>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT name FROM people WHERE email=?1 AND name<>'' AND name<>email")?;
        Ok(s.query_row([email], |r| r.get(0)).optional()?)
    }

    /// Everyone who wrote in a conversation, but the person.
    pub fn senders_of(&self, thread: &str) -> Result<Vec<String>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT DISTINCT m.from_email FROM messages m JOIN threads t ON t.n=m.thread WHERE t.id=?1 AND m.flags & ?2=0")?;
        Ok(s.query_map(params![thread, flag::MINE | flag::DRAFT], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Whom the person writes to most.
    pub fn answered_most(&self, most: usize) -> Result<Vec<(Address, i64)>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT name, email, wrote FROM people WHERE wrote>1 AND got>0 AND email<>?2 ORDER BY wrote DESC, last DESC LIMIT ?1")?;
        Ok(s.query_map(params![most as i64, self.me], |r| Ok((Address { name: r.get(0)?, email: r.get(1)? }, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Where mail of this sender was put before: the label that most of it
    /// has.
    pub fn went_to(&self, email: &str) -> Result<Option<i64>> {
        let places = self.places()?;
        let own: Vec<String> = places.all.iter().filter(|p| p.1.role == Role::Own).map(|p| p.0.to_string()).collect();
        let db = self.db.lock().unwrap();
        let sql = format!(
            "SELECT p.place FROM messages m JOIN placed p ON p.message=m.n WHERE m.from_email=?1 AND p.place IN ({}) GROUP BY p.place ORDER BY count(*) DESC, max(m.at) DESC LIMIT 1",
            own.join(",")
        );
        Ok(db.query_row(&sql, [email], |r| r.get(0)).optional()?)
    }

    /// Mail that came in after arrival number `after`: the number of each,
    /// and the message.
    pub fn arrivals(&self, after: i64) -> Result<Vec<(i64, Line)>> {
        let db = self.db.lock().unwrap();
        let mut s = db.prepare_cached(&format!("SELECT {LINE}, a.n FROM arrivals a JOIN messages m ON m.n=a.message WHERE a.n>?1 ORDER BY a.n"))?;
        Ok(s.query_map([after], |r| Ok((r.get(15)?, Line::read(r)?)))?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn last_arrival(&self) -> Result<i64> {
        Ok(self.db.lock().unwrap().query_row("SELECT seq FROM sqlite_sequence WHERE name='arrivals'", [], |r| r.get(0)).optional()?.unwrap_or(0))
    }
}

fn entry(r: &rusqlite::Row) -> rusqlite::Result<Entry> {
    let kind = r.get(2)?;
    Ok(Entry { thread: r.get(0)?, at: r.get(1)?, group: Group::from_code(kind), flags: (r.get::<_, i64>(3)? | new(kind)) as u16 })
}

/// The mark for a conversation of new senders.
fn new(kind: i64) -> i64 {
    if kind & NEW != 0 { flag::NEW } else { 0 }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_subject_without_its_answers() {
        for (s, bare) in [("Re: Fwd: Cover", "Cover"), ("RE[2]: Antw: Cover", "Cover"), ("Saturday: who drives?", "Saturday: who drives?"), ("Re:", "Re:"), ("", ""), ("  Aw: x", "x")] {
            assert_eq!(super::bare(s), bare);
        }
    }
}
