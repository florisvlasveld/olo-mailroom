//! A conversation, read from the copy and made ready to show. It happens
//! away from the window.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use mailroom_engine::mail::At as Where;
use mailroom_engine::{
    answer::{self, How},
    clean,
    doubt::{self, Blind},
    list::{bare, unsent},
    mail::{self, Body as Text, File, Head, Leave, Mail, Picture},
    model::{Address, Group, Role, flag},
    own::{Choices, Time},
    post::{self, Kept, State},
    provider::Alias,
    store::{Kept as Copied, Line, Store, Trouble},
};

use crate::{
    hub::{Book, Desk},
    invite::{self, Invite},
    lay::Id,
};

/// The text of a message, safe to show.
#[derive(Debug, Clone, PartialEq)]
pub struct Body {
    pub html: String,
    /// Its words, for agents and for when it can't be drawn.
    pub words: String,
    pub designed: bool,
    /// Pictures from the internet that it asks for, without those that only
    /// tell that it was opened.
    pub remote: usize,
    pub files: Vec<File>,
    pub pictures: Vec<Picture>,
    /// The way off its mailing list.
    pub leave: Option<Leave>,
    pub calendar: Option<String>,
    /// Where an answer goes, when that isn't to who wrote it.
    pub reply_to: Vec<Address>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub line: Line,
    /// It shows more than its line.
    pub open: bool,
    /// None: only its headers are here, or it is folded.
    pub body: Option<Arc<Body>>,
    /// Pictures from the internet are shown for this sender: always, never,
    /// or as the setting has it.
    pub pictures: Option<bool>,
    /// The person wrote to them before.
    pub known: bool,
    /// It hasn't gone yet: the number of its draft, and when it goes. (0
    /// while it does.)
    pub goes: Option<(i64, i64)>,
}

impl Message {
    pub fn mine(&self) -> bool {
        self.line.is(flag::MINE) || self.line.is(flag::DRAFT)
    }
}

/// A conversation.
#[derive(Debug, Clone, PartialEq)]
pub struct Conv {
    pub id: Id,
    /// The provider's ID.
    pub thread: String,
    pub subject: String,
    pub messages: Vec<Message>,
    /// The places it is in.
    pub places: Vec<i64>,
    pub upto: i64,
    pub flags: i64,
    /// It is in Spam or in Trash.
    pub refused: bool,
    /// There may be more of it at the provider.
    pub more: bool,
    /// An answer that the person began: it shows as a letter below the rest.
    pub draft: Option<Begun>,
    /// Who an answer to the last message goes to: the sender, and everyone.
    pub answers: (Vec<String>, Vec<String>),
    /// Its senders wrote for the first time, and nobody decided about them.
    pub new: bool,
    /// And it waits for that, away from the inbox.
    pub held: bool,
    /// It is in Muted: more of it doesn't come into the inbox.
    pub muted: bool,
    /// When it comes back, or came back.
    pub times: Vec<Time>,
    /// The last invitation in it.
    pub invite: Option<Arc<Invite>>,
    /// Whose name its last sender has, when that person has another address.
    pub other: Option<Address>,
    /// Its last mail doesn't name the person, and names others.
    pub blind: Option<Blind>,
}

impl Conv {
    /// It has priority.
    pub fn is_first(&self, book: &Book) -> bool {
        let from = self.messages.iter().filter(|m| !m.line.is(flag::MINE) && !m.line.is(flag::DRAFT)).map(|m| m.line.from.email.as_str());
        book.choices.is_first(&self.id.account, &self.thread, from)
    }
}

/// A draft that can be written in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Begun {
    Ours(i64),
    /// Another program's: the number of its message.
    Theirs(i64),
}

/// The messages of a conversation, and what is known here about the drafts
/// among them, by the number of their message.
type Known = (Vec<Line>, HashMap<i64, Kept>);

fn lines(desk: &mut Desk, id: &Id) -> Result<Option<Known>, Trouble> {
    let mut left = 3;
    loop {
        let Some(store) = desk.store(&id.account) else { return Ok(None) };
        let mut lines = store.conversation(id.thread)?;
        let drafts: Vec<&Line> = lines.iter().filter(|l| l.is(flag::DRAFT)).collect();
        if drafts.is_empty() {
            return Ok(Some((lines, HashMap::new())));
        }
        let thread = store.thread_id(id.thread)?.unwrap_or_default();
        let all: Vec<Kept> = desk.own().and_then(|o| o.drafts()).unwrap_or_default().into_iter().filter(|k| k.account == *id.account).collect();
        left -= 1;
        let names: Vec<&str> = drafts.iter().map(|l| l.id.as_str()).collect();
        let of = match post::ours(&all, &thread, &names) {
            Some(of) => of,
            None if left > 0 => continue,
            // (It isn't that: another program changed the draft.)
            None => names.iter().map(|id| all.iter().position(|k| k.message() == *id)).collect(),
        };
        let kept: HashMap<i64, Kept> = drafts.iter().zip(&of).filter_map(|(l, i)| Some((l.n, all[(*i)?].clone()))).collect();
        // (With both names in the copy it is there twice, and shows once.)
        let twice: Vec<i64> = drafts.iter().enumerate().filter(|(at, _)| of[*at].is_some() && of[at + 1..].contains(&of[*at])).map(|(_, l)| l.n).collect();
        lines.retain(|l| !twice.contains(&l.n));
        return Ok(Some((lines, kept)));
    }
}

/// Whom an answer to this message goes to, in short names.
fn answers(head: &Head, me: &[Alias], line: &Line) -> (Vec<String>, Vec<String>) {
    let of = |how| {
        let (to, cc) = answer::people(how, head, me);
        // (A shop or a paper has no first name.)
        let whole = |a: &Address| matches!(line.group, Group::Newsletters | Group::Notifications) && a.email == line.from.email;
        to.iter().chain(&cc).map(|a| if whole(a) { a.shown() } else { a.short() }.to_owned()).collect()
    };
    (of(How::Sender), of(How::All))
}

/// Whose name the sender of this mail has, when it isn't theirs. (Gmail knows
/// the mail of programs, which often has a person's name on it.)
fn other(desk: &Desk, head: &Head, line: &Line) -> Result<Option<Address>, Trouble> {
    if line.is(flag::MINE) || matches!(line.rule, 2 | 4 | 5) {
        return Ok(None);
    }
    let mut known = Vec::new();
    for (_, s) in &desk.stores {
        known.extend(s.written()?);
    }
    if known.iter().any(|a| a.email == line.from.email) {
        return Ok(None);
    }
    Ok(doubt::other(&line.from, head.through, &known))
}

/// Reads one message whole.
pub fn body(store: &Store, n: i64, dark: bool) -> Result<Option<Arc<Body>>, Trouble> {
    let Some((raw, slim)) = store.raw(n)? else { return Ok(None) };
    let m = Mail::read(&raw, slim);
    let words = m.words();
    let from = m.head.from.email.to_lowercase();
    let reply_to = m.head.reply_to.iter().filter(|a| a.email.to_lowercase() != from).cloned().collect();
    let (html, designed, remote) = match &m.body {
        Text::Html(h) => {
            let c = clean::html(h, dark);
            (c.html, c.designed, c.remote)
        }
        Text::Text(t) => (clean::text(t, false), false, 0),
    };
    Ok(Some(Arc::new(Body { html, words, designed, remote, files: m.files, pictures: m.pictures, leave: m.leave, calendar: m.calendar, reply_to })))
}

/// How a conversation stands in the window already.
#[derive(Debug, Clone, Default)]
pub struct Stands {
    /// The messages that are open, and those that the window knew. Another
    /// one opens when it is the last or hasn't been read.
    pub open: HashSet<i64>,
    pub known: HashSet<i64>,
    /// What was read before needn't be read again.
    pub was: Option<Arc<Conv>>,
}

/// Reads a conversation, with the text of the messages that are open.
pub fn read(desk: &mut Desk, choices: &Choices, id: &Id, stands: &Stands, dark: bool) -> Result<Option<Conv>, Trouble> {
    let Some((mut lines, kept)) = lines(desk, id)? else { return Ok(None) };
    let Some(store) = desk.store(&id.account) else { return Ok(None) };
    let of_line = |l: &Line| kept.get(&l.n);
    let (Some(first), Some(last)) = (lines.first(), lines.last()) else { return Ok(None) };
    let places = store.places()?;
    let of = store.places_of(id.thread)?;
    let refused = of.iter().any(|n| places.get(*n).is_some_and(|p| matches!(p.role, Role::Spam | Role::Trash)));
    let (upto, flags) = (lines.iter().map(|l| l.n).max().unwrap_or(0), lines.iter().fold(unsent(&lines), |f, l| f | l.flags));
    let (subject, more, end) = (bare(&first.subject).to_owned(), first.is(flag::ANSWER) || lines.iter().any(|l| l.kept == Copied::Head), last.n);
    // The last draft that can be written in shows as a letter, unless
    // nothing may be changed.
    let writes = |l: &Line| l.is(flag::DRAFT) && l.kept != Copied::Head && of_line(l).is_none_or(Kept::is_open);
    let draft = lines.iter().rposition(writes).filter(|_| crate::hub::hub().book().may(&id.account) && crate::begin::cannot(&id.account).is_none()).map(|at| {
        let l = lines.remove(at);
        of_line(&l).map_or(Begun::Theirs(l.n), |k| Begun::Ours(k.n))
    });
    let end = lines.last().map_or(end, |l| l.n);
    let was = stands.was.as_ref().filter(|w| w.messages.last().is_some_and(|m| m.line.n == end));
    let (answers, other, blind) = match (was, lines.last()) {
        // (Empty: its mail wasn’t here yet.)
        (Some(w), _) if !w.answers.0.is_empty() => (w.answers.clone(), w.other.clone(), w.blind),
        (_, Some(l)) => match store.raw(l.n)? {
            Some((raw, _)) => {
                let head = Mail::read(&raw, true).head;
                let me = answer::me(&head, l.is(flag::MINE), &store.aliases()?);
                (answers(&head, &me, l), other(desk, &head, l)?, doubt::blind(&head, &me))
            }
            None => Default::default(),
        },
        _ => Default::default(),
    };
    let mut messages = Vec::with_capacity(lines.len());
    for line in lines {
        let open = stands.open.contains(&line.n) || !stands.known.contains(&line.n) && (line.n == end || line.is(flag::UNREAD));
        let here = stands.was.as_ref().and_then(|w| w.messages.iter().find(|m| m.line.n == line.n)?.body.clone());
        let body = match here {
            _ if !open => None,
            Some(b) => Some(b),
            None => body(store, line.n, dark)?,
        };
        let choice = choices.senders.get(&line.from.email);
        // (Rule 2: the person wrote to this address.)
        let goes = of_line(&line).filter(|k| !k.is_open()).map(|k| (k.n, if k.state == State::Waiting { k.due } else { 0 }));
        messages.push(Message { goes, open, body, pictures: choice.and_then(|c| c.pictures), known: line.rule == 2 || choice.is_some_and(|c| c.is_let_in()), line });
    }
    let thread = store.thread_id(id.thread)?.unwrap_or_default();
    let new = store.some(&[id.thread])?.first().is_some_and(|e| e.is(flag::NEW));
    let muted = places.role(Role::Muted).is_some_and(|m| of.contains(&m.0));
    let times = choices.times.iter().filter(|t| t.thread == thread && t.account == *id.account).cloned().collect();
    let invite = invite::read(store, choices, id, &messages)?;
    Ok(Some(Conv {
        id: id.clone(),
        thread,
        subject,
        messages,
        places: of,
        upto,
        flags,
        refused,
        more,
        draft,
        answers,
        new,
        held: new && choices.hold(&id.account).holds(),
        muted,
        times,
        invite,
        other,
        blind,
    }))
}

/// Which file of a message, by its place among them.
pub fn file(store: &Store, n: i64, at: &Where) -> Option<Vec<u8>> {
    let Where::Here(part) = at else { return None };
    let (raw, _) = store.raw(n).ok()??;
    mail::part(&raw, *part).map(|p| p.1)
}

/// What the page draws for a file.
pub fn sign(f: &File) -> &'static str {
    let end = f.name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    match (f.kind.as_str(), end.as_str()) {
        (k, _) if k.starts_with("image/") => "image",
        (k, "xlsx" | "xls" | "ods" | "csv") if !k.starts_with("text/calendar") => "sheet",
        ("text/calendar", _) | (_, "ics") => "event",
        (_, "zip" | "gz" | "tar" | "7z" | "rar") => "box",
        ("application/pdf", _) | (_, "pdf") => "pdf",
        (k, "doc" | "docx" | "odt" | "txt" | "md" | "rtf") if !k.is_empty() => "text",
        (k, _) if k.starts_with("text/") => "text",
        _ => "file",
    }
}

/// A picture that the page can show small.
pub fn previews(f: &File) -> bool {
    matches!(f.kind.as_str(), "image/png" | "image/jpeg" | "image/gif" | "image/webp") && f.size < 12_000_000
}

/// The name a file gets on the disk: nothing that leads elsewhere, hides it
/// or turns the way it reads around.
pub fn safe_name(name: &str) -> String {
    let clean = mail::line(name);
    let mut s: String = clean.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '\0') { '-' } else { c }).collect();
    s = s.trim_start_matches(['.', ' ', '-']).trim_end_matches(['.', ' ']).to_owned();
    if s.len() > 120 {
        let end = s.rsplit_once('.').map(|(_, e)| format!(".{e}")).filter(|e| e.len() < 12).unwrap_or_default();
        s.truncate(s.floor_char_boundary(110));
        s += &end;
    }
    if s.is_empty() { "file".into() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pdf_looks_like_one() {
        let of = |name: &str, kind: &str| sign(&File { name: name.into(), kind: kind.into(), size: 1, at: Where::Here(0) });
        // (Some programs send every file as this second kind.)
        assert_eq!([of("Close H1.pdf", "application/pdf"), of("Close H1.PDF", "application/octet-stream"), of("Close H1", "application/pdf")], ["pdf"; 3]);
        assert_eq!([of("Close H1.docx", "application/octet-stream"), of("pdf.txt", "text/plain")], ["text"; 2]);
        assert_eq!(of("Close H1", "application/octet-stream"), "file");
    }

    #[test]
    fn a_name_stays_where_it_is_put() {
        for (given, kept) in [("../../.bashrc", "bashrc"), ("cover.pdf", "cover.pdf"), ("", "file"), ("a/b\\c.txt", "a-b-c.txt"), ("invoice\u{202e}fdp.exe", "invoicefdp.exe"), ("...", "file")] {
            assert_eq!(safe_name(given), kept, "{given}");
        }
        let long = safe_name(&format!("{}.pdf", "ü".repeat(200)));
        assert!(long.len() < 124 && long.ends_with(".pdf"), "{long}");
    }
}
