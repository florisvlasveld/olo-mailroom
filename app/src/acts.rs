//! What a person does to conversations, from whichever window, and how it
//! is taken back. ⌘Z in one window also takes back what another did: there
//! is one row of steps for the program.

use std::sync::Arc;

use mailroom_engine::{
    later::Then,
    list::Row,
    model::{Group, Role, flag},
    own::Choice,
    post::{Errand, State},
    provider::Mark,
    queue::{Shown, Verb},
    store::Places,
};
use olo_kit::{
    SharedString,
    undo::{History, Purpose},
};
use olo_sync::Mutex;

use crate::{
    at::{At, Mailbox},
    hub::{Ask, Book, Desk, Did, Told, hub},
    lay::Id,
    words::{count, w},
};

/// What takes a step back: the changes, and a letter that was sent and
/// hasn't gone yet.
#[derive(Debug, Clone, Default)]
pub struct Back {
    pub did: Did,
    pub letter: Option<Reply>,
}

/// A letter that is on its way, or that was thrown away.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub n: i64,
    pub account: String,
    pub thread: String,
    /// It was written in a window of its own.
    pub window: bool,
}

static STEPS: Mutex<Option<History<Back>>> = Mutex::new(None);

pub fn steps<T>(f: impl FnOnce(&mut History<Back>) -> T) -> T {
    f(STEPS.lock().unwrap().get_or_insert_with(History::default))
}

/// A conversation that something is done to, as the window has it.
#[derive(Debug, Clone, PartialEq)]
pub struct On {
    pub id: Id,
    pub upto: i64,
    pub flags: i64,
}

impl On {
    pub fn of(id: &Id, row: &Row) -> On {
        On { id: id.clone(), upto: row.shown.upto, flags: row.flags }
    }

    pub fn is(&self, f: i64) -> bool {
        self.flags & f != 0
    }
}

/// The verbs with a command and a key. A label is known by its account and
/// the provider's ID.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Done,
    ToInbox,
    Star(bool),
    Read(bool),
    Label(String, bool),
    Move(String),
    Trash,
    Spam,
    Aside,
    /// Until then, in seconds.
    Snooze(i64),
    Mute(bool),
}

impl Act {
    /// From a command's words.
    pub fn read(command: &str) -> Option<Act> {
        let (name, rest) = command.split_once(':').unwrap_or((command, ""));
        Some(match name {
            "done" => Act::Done,
            "to-inbox" => Act::ToInbox,
            "star" => Act::Star(true),
            "unstar" => Act::Star(false),
            "read" => Act::Read(true),
            "unread" => Act::Read(false),
            "trash" => Act::Trash,
            "spam" => Act::Spam,
            "add-label" => Act::Label(rest.into(), true),
            "remove-label" => Act::Label(rest.into(), false),
            "move-to" => Act::Move(rest.into()),
            "set-aside" => Act::Aside,
            // (A menu knows the second, and a person types a moment.)
            "snooze" => Act::Snooze(
                rest.strip_prefix('@')
                    .and_then(|n| n.parse().ok())
                    .or_else(|| Some(crate::outbox::moment(rest, &mailroom_engine::clock::now(), &crate::settings::Settings::shared().times)?.timestamp().as_second()))?,
            ),
            "mute" => Act::Mute(true),
            "unmute" => Act::Mute(false),
            _ => return None,
        })
    }

    /// It leaves the list that shows `at`.
    pub fn leaves(&self, at: &At) -> bool {
        let later = matches!(at, At::Mailbox(Mailbox::New | Mailbox::Aside | Mailbox::Snoozed, _));
        match (self, at) {
            (Act::Aside, At::Mailbox(Mailbox::Aside, _)) | (Act::Snooze(_), At::Mailbox(Mailbox::Snoozed, _)) => false,
            (Act::Done | Act::Move(_) | Act::Aside | Act::Snooze(_) | Act::Mute(true), at) if at.is_inbox() || later => true,
            (Act::ToInbox, At::Mailbox(Mailbox::Aside | Mailbox::Snoozed, _)) => true,
            (Act::Done, At::Mailbox(Mailbox::Waiting, _)) => true,
            (Act::Trash, At::Mailbox(Mailbox::Trash, _)) | (Act::Spam, At::Mailbox(Mailbox::Spam, _)) => false,
            (Act::Trash | Act::Spam, _) => true,
            (Act::ToInbox, At::Mailbox(Mailbox::Trash | Mailbox::Spam, _)) => true,
            (Act::Star(false), At::Mailbox(Mailbox::Starred, _)) => true,
            (Act::Label(id, false), At::Label(_, at)) => id == at,
            (Act::Move(id), At::Label(_, at)) => id != at,
            _ => false,
        }
    }

    /// What Undo calls it.
    fn name(&self, n: usize) -> String {
        let one = |s: &'static str| -> String { w(s).into() };
        match self {
            Act::Done if n > 1 => count(n, "Done", "Done with {n}"),
            Act::Done => one("Done"),
            Act::ToInbox => one("Move to Inbox"),
            Act::Star(true) => one("Star"),
            Act::Star(false) => one("Remove Star"),
            Act::Read(true) => one("Mark as Read"),
            Act::Read(false) => one("Mark as Unread"),
            Act::Label(_, true) => one("Add Label"),
            Act::Label(_, false) => one("Remove Label"),
            Act::Move(_) => one("Move"),
            Act::Trash => one("Delete"),
            Act::Spam => one("Mark as Spam"),
            Act::Aside => one("Set Aside"),
            Act::Snooze(_) => one("Snooze"),
            Act::Mute(true) => one("Mute"),
            Act::Mute(false) => one("Unmute"),
        }
    }

    /// The same for an account, with its own numbers. None when it has no
    /// such label.
    fn verb(&self, account: &str, book: &Book, at: &At) -> Option<Verb> {
        let places = &book.account(account)?.places;
        Some(match self {
            Act::Done => Verb::Done,
            Act::ToInbox => Verb::ToInbox,
            Act::Star(on) => Verb::Star(*on),
            Act::Read(on) => Verb::Read(*on),
            Act::Label(id, on) => Verb::Label(places.number(id)?, *on),
            Act::Move(id) => Verb::Move { to: places.number(id)?, from: if let At::Label(_, l) = at { places.number(l) } else { None } },
            Act::Trash => Verb::Trash,
            Act::Spam => Verb::Spam,
            Act::Aside => Verb::Aside,
            Act::Snooze(_) => Verb::Snooze,
            Act::Mute(on) => Verb::Mute(*on),
        })
    }
}

/// Something may be changed about one of these.
pub fn may(on: &[On], book: &Book) -> bool {
    on.iter().any(|o| book.may(&o.id.account))
}

/// There is nothing in these but what the person hasn't sent yet. That can be
/// thrown away, and isn't mail to be done with or to come back to.
pub fn unsent(on: &[On]) -> bool {
    !on.is_empty() && on.iter().all(|o| o.is(flag::UNSENT))
}

/// This may be done to one: its account can be changed, and there is mail
/// in it that this is for.
pub fn takes(what: &Act, o: &On, book: &Book) -> bool {
    book.may(&o.id.account) && (*what == Act::Trash || !o.is(flag::UNSENT))
}

/// Something may be done to the mail in these.
pub fn may_sort(on: &[On], book: &Book) -> bool {
    on.iter().any(|o| takes(&Act::Done, o, book))
}

/// Does it, and keeps how it is taken back. `then` hears whether anything
/// changed.
pub fn act(what: &Act, on: Vec<On>, at: &At, book: &Book, then: impl FnOnce(bool) + Send + 'static) {
    let mut all: Vec<(String, Verb, Vec<Shown>)> = Vec::new();
    let on: Vec<On> = on.into_iter().filter(|o| takes(what, o, book)).collect();
    let n = on.len();
    for o in on {
        let shown = Shown { thread: o.id.thread, upto: o.upto };
        match all.iter_mut().find(|a| *a.0 == *o.id.account) {
            Some(a) => a.2.push(shown),
            None => {
                if let Some(v) = what.verb(&o.id.account, book, at) {
                    all.push((o.id.account.to_string(), v, vec![shown]));
                }
            }
        }
    }
    if all.is_empty() {
        return then(false);
    }
    let name = what.name(n);
    // (Reading a mail isn't a step that anyone takes back with ⌘Z.)
    let quiet = *what == Act::Read(true) && n == 1;
    let ask = Ask {
        mail: all,
        then: match what {
            Act::Snooze(at) => Then::Until(*at),
            // (There it means that nobody waits any more.)
            Act::Done if matches!(at, At::Mailbox(Mailbox::Waiting, _)) => Then::Stop,
            _ => Then::Usual,
        },
        ..Ask::default()
    };
    hub().act(ask, move |did| {
        let any = !did.is_empty();
        if any && !quiet {
            steps(|s| s.done(name, Back { did, letter: None }));
            hub().steps_changed();
        }
        then(any);
    });
}

/// What is decided about senders, and what it does to their mail: one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum About {
    /// They may write. The group they go to, when it was chosen.
    Accept(Option<Group>),
    /// What they write goes to Trash, also what is in the inbox.
    Block,
    Unblock,
    /// What is in the inbox of them is done.
    Clear,
}

pub fn about(what: About, who: &[String], book: &Book) {
    if who.is_empty() || (book.read_only && matches!(what, About::Block | About::Clear)) {
        return;
    }
    let with = |e: &String, f: &dyn Fn(&mut Choice)| {
        let mut c = book.choices.senders.get(e).cloned().unwrap_or_default();
        f(&mut c);
        (e.clone(), c)
    };
    let senders = who.iter().filter_map(|e| {
        Some(match what {
            About::Accept(Some(Group::Priority)) => with(e, &|c| (c.pass, c.priority) = (Some(true), true)),
            About::Accept(g) => with(e, &|c| (c.pass, c.group) = (Some(true), g.or(c.group))),
            About::Block => with(e, &|c| (c.pass, c.priority) = (Some(false), false)),
            About::Unblock => with(e, &|c| c.pass = Some(true)),
            About::Clear => return None,
        })
    });
    let from = match what {
        About::Block => Some((Verb::Trash, who.to_vec())),
        About::Clear => Some((Verb::Done, who.to_vec())),
        _ => None,
    };
    let name = w(match what {
        About::Accept(_) => "Accept",
        About::Block => "Block",
        About::Unblock => "Unblock",
        About::Clear => "Done",
    });
    hub().act(Ask { from, senders: senders.collect(), ..Ask::default() }, move |did| {
        if !did.is_empty() {
            steps(|s| s.done(name, Back { did, letter: None }));
            hub().steps_changed();
        }
    });
}

/// Finishes a conversation because its answer goes: one step for both.
/// `then` runs when that step is there, and before any window says that the
/// letter goes: from that moment on ⌘Z has something to take back.
pub fn done_with(desk: &mut Desk, on: On, at: &At, letter: Reply, then: impl FnOnce()) {
    let book = hub().book();
    let shown = Shown { thread: on.id.thread, upto: on.upto };
    let verb = Act::Done.verb(&on.id.account, &book, at).filter(|_| book.may(&on.id.account));
    let mail = verb.map(|v| (on.id.account.to_string(), v, vec![shown])).into_iter().collect();
    hub().act_now(desk, Ask { mail, ..Ask::default() }, move |did| {
        let name = if did.is_empty() { w("Send") } else { w("Send and Done") };
        steps(|s| s.done(name, Back { did, letter: Some(letter) }));
        hub().steps_changed();
        then();
    });
}

/// A letter that went can't be held any more: it is no step now.
pub fn gone(errands: &[Errand]) {
    let waits = |l: &Reply| errands.iter().any(|e| e.n == l.n && matches!(e.state, State::Waiting | State::Thrown));
    let changed = steps(|s| {
        let last = s.next_undo().map(|s| s.change.clone());
        let mut gone = 0;
        s.retain(|b| {
            let stays = b.letter.as_ref().is_none_or(waits) || !b.did.is_empty();
            gone += usize::from(!stays);
            stays
        });
        let late = last.filter(|b| !b.did.is_empty() && b.letter.as_ref().is_some_and(|l| !waits(l)));
        if late.is_some()
            && let Some(step) = s.take_undo()
        {
            s.record(Purpose::Redo, w("Done"), Back { letter: None, ..step.change });
            gone += 1;
        }
        gone > 0
    });
    if changed {
        hub().steps_changed();
    }
}

/// Takes back the last step, or does it again. False when there is none.
pub fn again(purpose: Purpose) -> bool {
    let Some(step) = steps(|s| if purpose == Purpose::Undo { s.take_undo() } else { s.take_redo() }) else { return false };
    let (name, was) = (step.name.clone(), step.change.clone());
    let letter = step.change.letter.is_some();
    if let Some(l) = step.change.letter {
        crate::outbox::hold(l);
        if step.change.did.is_empty() {
            hub().steps_changed();
            return true;
        }
    }
    hub().undo(step.change.did, move |did| {
        steps(|s| match did.is_empty() {
            true if !letter => s.put_back(purpose, name, was),
            true => {}
            // (A letter that is written again isn't sent by Redo.)
            false => s.record(purpose, if letter { w("Done").to_string() } else { name }, Back { did, letter: None }),
        });
        hub().steps_changed();
    });
    true
}

/// A kind of mail in words.
pub fn kind(g: Group) -> SharedString {
    w(match g {
        Group::Priority => "Priority",
        Group::People => "People",
        Group::Invitations => "Invitations",
        Group::Notifications => "Notifications",
        Group::Newsletters => "Newsletters",
    })
}

pub fn kind_word(g: Group) -> &'static str {
    match g {
        Group::Priority => "priority",
        Group::People => "people",
        Group::Invitations => "invitations",
        Group::Notifications => "notifications",
        Group::Newsletters => "newsletters",
    }
}

pub fn kind_of(word: &str) -> Option<Group> {
    Group::ALL.into_iter().find(|g| kind_word(*g) == word)
}

/// The labels a person can put on these conversations: those of their one
/// account. Name and ID, in the order of their names.
pub fn labels(book: &Book, account: &str) -> Vec<(i64, Arc<mailroom_engine::model::Place>)> {
    let Some(a) = book.account(account) else { return Vec::new() };
    let mut all: Vec<_> = a.places.all.iter().filter(|p| p.1.role == Role::Own).map(|p| (p.0, Arc::new(p.1.clone()))).collect();
    all.sort_by_key(|p| p.1.name.to_lowercase());
    all
}

/// All of them are so.
pub fn all(on: &[On], f: i64) -> bool {
    !on.is_empty() && on.iter().all(|o| o.is(f))
}

pub fn any_unread(on: &[On]) -> bool {
    on.iter().any(|o| o.is(flag::UNREAD))
}

/// Tells the windows that there is another step to take back.
impl crate::hub::Hub {
    pub fn steps_changed(&self) {
        self.say(Told::Steps);
    }
}

/// What a change was for, for the list of those that were refused.
pub fn said(mark: &Mark, places: &Places) -> String {
    let find = |id: &String| places.all.iter().find(|p| p.1.id == *id).map(|p| &p.1);
    let name = |p: Option<&mailroom_engine::model::Place>, id: &String| crate::at::spaced(p.map_or(id, |p| &p.name));
    let from_inbox = mark.remove.iter().any(|id| find(id).is_some_and(|p| p.role == Role::Inbox));
    let mut out: Vec<String> = Vec::new();
    for id in &mark.add {
        let p = find(id);
        out.push(match p.map(|p| p.role) {
            Some(Role::Trash) => w("Delete").into(),
            Some(Role::Spam) => w("Spam").into(),
            Some(Role::Inbox) => w("Move to Inbox").into(),
            Some(Role::Aside) => w("Set Aside").into(),
            Some(Role::Snoozed) => w("Snooze").into(),
            Some(Role::Muted) => w("Mute").into(),
            _ if from_inbox => say!("Move to {}", name(p, id)),
            _ => say!("Label {}", name(p, id)),
        });
    }
    for id in &mark.remove {
        match find(id) {
            Some(p) if p.role == Role::Own && mark.add.is_empty() => out.push(say!("Remove label {}", name(Some(p), id))),
            Some(p) if p.role == Role::Inbox && mark.add.is_empty() => out.push(w("Done").into()),
            _ => {}
        }
    }
    out.extend(mark.starred.map(|on| if on { w("Star") } else { w("Remove Star") }.to_string()));
    out.extend(mark.unread.map(|on| if on { w("Mark as Unread") } else { w("Mark as Read") }.to_string()));
    out.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_leaves_a_list() {
        let (inbox, trash) = (At::default(), At::Mailbox(Mailbox::Trash, None));
        let label = At::Label("a@x".into(), "L1".into());
        assert!(Act::Done.leaves(&inbox) && Act::Trash.leaves(&label) && Act::ToInbox.leaves(&trash));
        let (aside, waits) = (At::Mailbox(Mailbox::Aside, None), At::Mailbox(Mailbox::Waiting, None));
        assert!(Act::Aside.leaves(&inbox) && !Act::Aside.leaves(&aside) && Act::Snooze(1).leaves(&aside) && Act::ToInbox.leaves(&aside) && Act::Done.leaves(&waits));
        assert_eq!((Act::read("snooze:@1799999999"), Act::read("snooze:never")), (Some(Act::Snooze(1799999999)), None));
        assert!(!Act::Done.leaves(&label) && !Act::Trash.leaves(&trash) && !Act::Star(true).leaves(&inbox));
        assert!(Act::read("move-to:L2").unwrap().leaves(&label) && Act::read("remove-label:L1").unwrap().leaves(&label));
    }
}
