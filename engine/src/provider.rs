//! What the engine asks of whoever has the mail. `mailroom-gmail` and
//! `mailroom-imap` answer for real ones. The rest of the engine and the windows ask what
//! is possible, never who it is.

use std::{collections::BTreeSet, time::Duration};

use serde::{Deserialize, Serialize};

use crate::{
    filter::Filter,
    model::{Address, Place},
    search::Query,
};

/// Why a request brought nothing.
#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    /// No connection, no answer in time, or one that can't be read.
    Unreachable(String),
    /// A fault on their side, likely to pass.
    Server(u16),
    /// Asked too often. Seconds to wait, when they say how many.
    Wait(Option<i64>),
    /// The stored sign-in isn't there or isn't accepted any more.
    SignIn,
    /// The way in for programs is off for this account. The text says where
    /// (for Google, the number of its project; empty when it didn't say).
    Off(String),
    /// Mail wasn't allowed when the account signed in.
    NotAllowed,
    /// This program can't reach the keyring with the sign-ins, as on a
    /// desktop of an agent's own.
    NoKeyring,
    /// The keyring is there and locked.
    Locked,
    /// They don't have it.
    Unknown,
    /// The cursor is too old.
    Expired,
    /// One of our own guards held it: nothing was sent.
    Guarded(&'static str),
    /// Any other refusal, in their words.
    Refused(u16, String),
    Stopped,
}

impl Fault {
    /// It is about this program, and says nothing about the account: another
    /// program of ours may well get in. So it goes in no file that they share.
    pub fn is_ours(&self) -> bool {
        matches!(self, Fault::NoKeyring | Fault::Locked)
    }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fault::Unreachable(e) => write!(f, "can't be reached: {e}"),
            Fault::Server(n) => write!(f, "a fault on their side ({n})"),
            Fault::Wait(Some(s)) => write!(f, "asked too often: wait {s} seconds"),
            Fault::Wait(None) => f.write_str("asked too often"),
            Fault::SignIn => f.write_str("the sign-in isn't accepted"),
            Fault::Off(_) => f.write_str("the way in for programs is off for this account"),
            Fault::NotAllowed => f.write_str("mail wasn't allowed at sign-in"),
            Fault::NoKeyring => f.write_str("this program finds no keyring"),
            Fault::Locked => f.write_str("the keyring is locked"),
            Fault::Unknown => f.write_str("not found"),
            Fault::Expired => f.write_str("the cursor is too old"),
            Fault::Guarded(why) => f.write_str(why),
            Fault::Refused(n, e) => write!(f, "{e} ({n})"),
            Fault::Stopped => f.write_str("stopped"),
        }
    }
}

/// Where the last look at the changes ended. Only the provider can read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor(pub String);

/// The first answer of an account.
#[derive(Debug, Clone, PartialEq)]
pub struct Hello {
    pub messages: u64,
    pub cursor: Cursor,
}

/// Which messages to list, the newest first. All that is set has to be so.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Which {
    pub place: Option<String>,
    pub unread: bool,
    pub starred: bool,
    /// From and before a moment, in seconds.
    pub since: Option<i64>,
    pub until: Option<i64>,
    /// Larger than this many bytes.
    pub larger: Option<u64>,
    /// Spam and Trash too.
    pub everywhere: bool,
}

/// One page of messages: the ID of each, and of its conversation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    pub ids: Vec<(String, String)>,
    pub next: Option<String>,
}

/// How much of a message to bring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// Where it is and its marks.
    State,
    Head,
    Whole,
    /// All but its large files.
    Slim,
}

/// What came of a message.
#[derive(Debug, Clone, PartialEq)]
pub enum Raw {
    Nothing,
    Head(Vec<u8>),
    Whole(Vec<u8>),
    /// Each file that stayed there has a header `X-Mailroom-Away` with the
    /// name the provider knows it by, and its size.
    Slim(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub id: String,
    pub thread: String,
    /// When it came in, in thousandths of a second since 1970.
    pub at: i64,
    pub size: u64,
    pub places: Vec<String>,
    pub unread: bool,
    pub starred: bool,
    /// Its first words, as the provider gives them.
    pub snippet: String,
    pub raw: Raw,
}

/// The answer about one message that was asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum Got {
    Here(Box<Message>),
    /// They say that they don't have it any more.
    Gone(String),
}

/// A page of what was found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    /// The IDs of the conversations, in their order.
    pub threads: Vec<String>,
    pub messages: Vec<Got>,
    pub next: Option<String>,
}

/// Something that happened since the cursor.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    New {
        id: String,
        thread: String,
    },
    /// It wasn't there and is now, without being new mail: it was thrown away
    /// and came back, or another program put old mail there. `at`: when it
    /// came in, in thousandths of a second.
    Here {
        id: String,
        thread: String,
        at: i64,
    },
    Gone {
        id: String,
    },
    Changed {
        id: String,
        thread: String,
        change: Mark,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Changes {
    pub events: Vec<Event>,
    pub cursor: Cursor,
}

/// What changes about a message. Doing it twice does no harm.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Mark {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub add: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unread: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starred: Option<bool>,
}

impl Mark {
    pub fn is_empty(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty() && self.unread.is_none() && self.starred.is_none()
    }

    /// A later change about the same makes this one old: about one of its
    /// places, or, when it has none, about the same mark.
    pub fn is_old_after(&self, later: &Mark) -> bool {
        let mut places = self.add.iter().chain(&self.remove).peekable();
        match places.peek() {
            Some(_) => places.any(|p| later.add.contains(p) || later.remove.contains(p)),
            None => (self.unread.is_some() && later.unread.is_some()) || (self.starred.is_some() && later.starred.is_some()),
        }
    }
}

/// What a provider can do beyond the least.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Can {
    /// Find mail that isn't here, in words like Gmail's.
    pub search: bool,
    /// Make a new label or folder.
    pub places: bool,
    /// Anything may be changed there now. (The person can turn that off.)
    pub change: bool,
    /// Keep drafts and send them: the most bytes a mail may have. 0: it
    /// can't.
    pub write: u64,
    /// Rules of its own, for mail that comes in.
    pub filters: bool,
}

/// A draft as the provider has it. Its own ID stays, and that of its
/// message is another one after each change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct There {
    pub draft: String,
    pub message: String,
    pub thread: String,
    /// Everyone it would go to. Empty in a list of drafts.
    pub to: BTreeSet<String>,
}

/// An address that the person may write from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alias {
    pub who: Address,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<Address>,
    /// What they sign with there, as HTML.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub signature: String,
    /// The one that is used when nothing says otherwise.
    #[serde(default)]
    pub usual: bool,
}

/// What became of a mail that was to be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Went {
    /// It is in Sent: its message there, and the conversation of that.
    Yes(String, String),
    /// It went, and nothing may send it again. It still has to come into
    /// Sent, and the draft has to go: [`Provider::file_sent`].
    Handed,
    No,
    /// It can't be told, or not yet.
    Unsure,
}

pub trait Provider: Send + Sync {
    fn address(&self) -> &str;

    fn can(&self) -> Can;

    fn hello(&self) -> Result<Hello, Fault>;

    fn places(&self) -> Result<Vec<Place>, Fault>;

    fn list(&self, which: &Which, page: Option<&str>) -> Result<Page, Fault>;

    /// What happened since `since`, or [`Fault::Expired`].
    fn changes(&self, since: &Cursor) -> Result<Changes, Fault>;

    /// An answer for each of these, in any order.
    fn fetch(&self, ids: &[String], how: How) -> Result<Vec<Got>, Fault>;

    /// The headers of all messages of a conversation.
    fn conversation(&self, thread: &str) -> Result<Vec<Got>, Fault>;

    /// A file that stayed there.
    fn file(&self, message: &str, part: &str) -> Result<Vec<u8>, Fault>;

    /// The same change to all of these.
    fn apply(&self, ids: &[String], mark: &Mark) -> Result<(), Fault>;

    /// The conversations that answer a question, the newest first, with the
    /// headers of all their messages. Those that are `known` come without.
    fn search(&self, _query: &Query, _page: Option<&str>, _known: &dyn Fn(&str) -> bool) -> Result<Found, Fault> {
        Err(Fault::Unknown)
    }

    fn make_place(&self, _name: &str) -> Result<Place, Fault> {
        Err(Fault::Unknown)
    }

    /// Gives a place of the person's own another name: the whole of it, with
    /// those it stands in. What stands in it goes along. The answer has the
    /// places with another ID now, before and after. (At some providers the
    /// name is the ID.)
    fn rename_place(&self, _id: &str, _name: &str) -> Result<Vec<(String, String)>, Fault> {
        Err(Fault::Unknown)
    }

    /// How many mails are in a place and in no other. None, where a mail
    /// needs no place.
    fn alone_in(&self, _id: &str) -> Result<usize, Fault> {
        Ok(0)
    }

    /// Takes a place of the person's own away, and never a mail. False:
    /// there is mail in it that would go along, so it stays.
    fn drop_place(&self, _id: &str) -> Result<bool, Fault> {
        Err(Fault::Unknown)
    }

    /// Whether there was mail from or to this address before a moment, in
    /// seconds. A provider that can't tell says yes, so that nobody is taken
    /// for a stranger.
    fn met(&self, _email: &str, _before: i64) -> Result<bool, Fault> {
        Ok(true)
    }

    /// Keeps a mail as a draft: a new one, or in the place of `draft`. In
    /// the conversation `thread`, when it belongs to one.
    fn keep_draft(&self, _draft: Option<&str>, _thread: Option<&str>, _raw: &[u8]) -> Result<There, Fault> {
        Err(Fault::Unknown)
    }

    /// None: there is no such draft (any more).
    fn draft(&self, _draft: &str) -> Result<Option<There>, Fault> {
        Err(Fault::Unknown)
    }

    fn drafts(&self) -> Result<Vec<There>, Fault> {
        Err(Fault::Unknown)
    }

    fn drop_draft(&self, _draft: &str) -> Result<(), Fault> {
        Err(Fault::Unknown)
    }

    /// Whether mail may be sent from here: a key can be for reading and
    /// sorting alone. None: it isn't known yet.
    fn sends(&self) -> Option<bool> {
        Some(true)
    }

    /// Sends a draft. After a fault that isn't a refusal nobody knows whether
    /// it went, until [`Provider::went`] says so.
    fn send_draft(&self, _draft: &str) -> Result<Went, Fault> {
        Err(Fault::Unknown)
    }

    /// Puts a mail that went into Sent and takes its draft away. It looks
    /// first what of that is done, so it does no harm twice. The answer
    /// names the message in Sent, and its conversation.
    fn file_sent(&self, _there: &There) -> Result<(String, String), Fault> {
        Err(Fault::Unknown)
    }

    /// Whether that draft was sent. Only the provider can say what its answer
    /// is worth: one that sends the draft itself has it no more, and one that
    /// is given the mail apart from the draft keeps that either way. A second
    /// mail to somebody is worse than a late one, so who doesn't know says so.
    fn went(&self, _there: &There) -> Result<Went, Fault> {
        Ok(Went::Unsure)
    }

    fn aliases(&self) -> Result<Vec<Alias>, Fault> {
        Ok(Vec::new())
    }

    /// Its own rules, in no order.
    fn filters(&self) -> Result<Vec<Filter>, Fault> {
        Err(Fault::Unknown)
    }

    /// Makes one. [`Fault::NotAllowed`]: the person has to allow it first.
    fn make_filter(&self, _filter: &Filter) -> Result<(), Fault> {
        Err(Fault::Unknown)
    }

    /// Takes one away. One that is gone already is fine too.
    fn drop_filter(&self, _id: &str) -> Result<(), Fault> {
        Err(Fault::Unknown)
    }

    /// How long the filling has to wait before it may ask for more, so that
    /// the person's own work always has room.
    fn room(&self) -> Duration {
        Duration::ZERO
    }
}

impl<P: Provider + ?Sized> Provider for std::sync::Arc<P> {
    fn address(&self) -> &str {
        (**self).address()
    }
    fn can(&self) -> Can {
        (**self).can()
    }
    fn hello(&self) -> Result<Hello, Fault> {
        (**self).hello()
    }
    fn places(&self) -> Result<Vec<Place>, Fault> {
        (**self).places()
    }
    fn list(&self, which: &Which, page: Option<&str>) -> Result<Page, Fault> {
        (**self).list(which, page)
    }
    fn changes(&self, since: &Cursor) -> Result<Changes, Fault> {
        (**self).changes(since)
    }
    fn fetch(&self, ids: &[String], how: How) -> Result<Vec<Got>, Fault> {
        (**self).fetch(ids, how)
    }
    fn conversation(&self, thread: &str) -> Result<Vec<Got>, Fault> {
        (**self).conversation(thread)
    }
    fn file(&self, message: &str, part: &str) -> Result<Vec<u8>, Fault> {
        (**self).file(message, part)
    }
    fn apply(&self, ids: &[String], mark: &Mark) -> Result<(), Fault> {
        (**self).apply(ids, mark)
    }
    fn search(&self, query: &Query, page: Option<&str>, known: &dyn Fn(&str) -> bool) -> Result<Found, Fault> {
        (**self).search(query, page, known)
    }
    fn make_place(&self, name: &str) -> Result<Place, Fault> {
        (**self).make_place(name)
    }
    fn rename_place(&self, id: &str, name: &str) -> Result<Vec<(String, String)>, Fault> {
        (**self).rename_place(id, name)
    }
    fn alone_in(&self, id: &str) -> Result<usize, Fault> {
        (**self).alone_in(id)
    }
    fn drop_place(&self, id: &str) -> Result<bool, Fault> {
        (**self).drop_place(id)
    }
    fn met(&self, email: &str, before: i64) -> Result<bool, Fault> {
        (**self).met(email, before)
    }
    fn keep_draft(&self, draft: Option<&str>, thread: Option<&str>, raw: &[u8]) -> Result<There, Fault> {
        (**self).keep_draft(draft, thread, raw)
    }
    fn draft(&self, draft: &str) -> Result<Option<There>, Fault> {
        (**self).draft(draft)
    }
    fn drafts(&self) -> Result<Vec<There>, Fault> {
        (**self).drafts()
    }
    fn drop_draft(&self, draft: &str) -> Result<(), Fault> {
        (**self).drop_draft(draft)
    }
    fn send_draft(&self, draft: &str) -> Result<Went, Fault> {
        (**self).send_draft(draft)
    }
    fn file_sent(&self, there: &There) -> Result<(String, String), Fault> {
        (**self).file_sent(there)
    }
    fn went(&self, there: &There) -> Result<Went, Fault> {
        (**self).went(there)
    }
    fn sends(&self) -> Option<bool> {
        (**self).sends()
    }
    fn aliases(&self) -> Result<Vec<Alias>, Fault> {
        (**self).aliases()
    }
    fn filters(&self) -> Result<Vec<Filter>, Fault> {
        (**self).filters()
    }
    fn make_filter(&self, filter: &Filter) -> Result<(), Fault> {
        (**self).make_filter(filter)
    }
    fn drop_filter(&self, id: &str) -> Result<(), Fault> {
        (**self).drop_filter(id)
    }
    fn room(&self) -> Duration {
        (**self).room()
    }
}
