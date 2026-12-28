//! What a list can show: a mailbox of all accounts or of one, a label, or
//! what a search finds. Each has a word, for commands and settings.

use mailroom_engine::{
    account,
    model::{Place, Role},
    own::Wait,
    store,
};
use olo_kit::SharedString;

use crate::{
    hub::{Acc, Book},
    words::w,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mailbox {
    Inbox,
    Starred,
    /// Later, without a time.
    Aside,
    Snoozed,
    /// The person's own mail that nobody has answered.
    Waiting,
    Drafts,
    Sent,
    All,
    Spam,
    Trash,
    /// Who wrote for the first time. It opens from the inbox.
    New,
}

impl Mailbox {
    pub const ALL: [Mailbox; 11] =
        [Mailbox::Inbox, Mailbox::Starred, Mailbox::Aside, Mailbox::Snoozed, Mailbox::Waiting, Mailbox::Drafts, Mailbox::Sent, Mailbox::All, Mailbox::Spam, Mailbox::Trash, Mailbox::New];

    pub fn word(self) -> &'static str {
        match self {
            Mailbox::Inbox => "inbox",
            Mailbox::Starred => "starred",
            Mailbox::Aside => "aside",
            Mailbox::Snoozed => "snoozed",
            Mailbox::Waiting => "no-answer",
            Mailbox::Drafts => "drafts",
            Mailbox::Sent => "sent",
            Mailbox::All => "all",
            Mailbox::Spam => "spam",
            Mailbox::Trash => "trash",
            Mailbox::New => "new-senders",
        }
    }

    pub fn name(self) -> SharedString {
        w(match self {
            Mailbox::Inbox => "Inbox",
            Mailbox::Starred => "Starred",
            Mailbox::Aside => "Set Aside [mailbox]",
            Mailbox::Snoozed => "Snoozed",
            Mailbox::Waiting => "No Answer Yet",
            Mailbox::Drafts => "Drafts",
            Mailbox::Sent => "Sent",
            Mailbox::All => "All Mail",
            Mailbox::Spam => "Spam",
            Mailbox::Trash => "Trash",
            Mailbox::New => "New Senders",
        })
    }

    /// Its number in an account's copy.
    pub fn number(self, a: &Acc) -> Option<i64> {
        let role = match self {
            Mailbox::Starred => return Some(store::STARRED),
            // (No place holds what waits for an answer: `lay` finds it.)
            Mailbox::All | Mailbox::Waiting => return Some(store::ALL),
            Mailbox::Inbox | Mailbox::New => Role::Inbox,
            // (There from the first time it is used.)
            Mailbox::Aside => Role::Aside,
            Mailbox::Snoozed => Role::Snoozed,
            Mailbox::Drafts => Role::Drafts,
            Mailbox::Sent => Role::Sent,
            Mailbox::Spam => Role::Spam,
            Mailbox::Trash => Role::Trash,
        };
        a.places.role(role).map(|p| p.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum At {
    /// Of every account, or of the one with this address.
    Mailbox(Mailbox, Option<String>),
    /// The account, and the provider's ID of the label.
    Label(String, String),
    /// The words that are looked for, and the name it was saved under.
    Search(String),
}

impl Default for At {
    fn default() -> At {
        At::Mailbox(Mailbox::Inbox, None)
    }
}

impl At {
    pub fn word(&self) -> String {
        match self {
            At::Mailbox(b, None) => b.word().into(),
            At::Mailbox(b, Some(a)) => format!("{}:{a}", b.word()),
            At::Label(a, id) => format!("label:{a}:{id}"),
            At::Search(q) => format!("search:{q}"),
        }
    }

    /// The one account whose mail this shows.
    pub fn account(&self) -> Option<&str> {
        match self {
            At::Mailbox(_, a) => a.as_deref(),
            At::Label(a, _) => Some(a),
            _ => None,
        }
    }

    /// Something may be changed about the mail there.
    pub fn may(&self, book: &Book) -> bool {
        self.account().map_or(!book.read_only, |a| book.may(a))
    }

    pub fn read(word: &str) -> Option<At> {
        let (name, rest) = word.split_once(':').map_or((word, None), |(n, r)| (n, Some(r)));
        match (name, rest) {
            ("search", q) => Some(At::Search(q.unwrap_or_default().to_owned())),
            ("label", Some(r)) => match account::split(r) {
                (a, Some(id)) => Some(At::Label(a.into(), id.into())),
                _ => None,
            },
            (name, a) => Mailbox::ALL.into_iter().find(|b| b.word() == name).map(|b| At::Mailbox(b, a.map(str::to_owned))),
        }
    }

    pub fn is_new(&self) -> bool {
        matches!(self, At::Mailbox(Mailbox::New, _))
    }

    pub fn is_inbox(&self) -> bool {
        matches!(self, At::Mailbox(Mailbox::Inbox, _))
    }

    pub fn is_search(&self) -> bool {
        matches!(self, At::Search(_))
    }

    /// The accounts it is about, by their place in the book, and its number
    /// in the copy of each.
    pub fn places(&self, book: &Book) -> Vec<(usize, i64)> {
        let of = |f: &dyn Fn(&Acc) -> Option<i64>| book.accounts.iter().enumerate().filter_map(|(i, a)| f(a).map(|n| (i, n))).collect();
        match self {
            At::Mailbox(b, only) => of(&|a| if only.as_ref().is_none_or(|o| *o == a.key) { b.number(a) } else { None }),
            At::Label(address, id) => of(&|a| if a.key == *address { a.places.number(id) } else { None }),
            At::Search(_) => of(&|_| Some(store::ALL)),
        }
    }

    pub fn label<'a>(&self, book: &'a Book) -> Option<&'a Place> {
        let At::Label(address, id) = self else { return None };
        book.account(address)?.places.all.iter().find(|p| p.1.id == *id).map(|p| &p.1)
    }

    /// What stands over its list.
    pub fn name(&self, book: &Book) -> SharedString {
        match self {
            At::Mailbox(b, _) => b.name(),
            At::Label(..) => self.label(book).map_or_else(|| w("Label"), |p| last(&p.name).to_owned().into()),
            At::Search(q) => book.searches.iter().find(|s| s.query == *q).map_or_else(|| w("Search"), |s| s.name.clone().into()),
        }
    }

    /// How many conversations in it aren't read. In an inbox those of
    /// people alone: the other kinds say it on their own line, and new
    /// senders do. At Drafts and at what waits it is how many there are.
    pub fn number(&self, book: &Book) -> usize {
        let sum = |all: bool, f: &dyn Fn(mailroom_engine::model::Group) -> bool| {
            let mut n = 0;
            for (i, place) in self.places(book) {
                let a = &book.accounts[i];
                let holds = self.is_inbox() && book.choices.hold(&a.key).holds();
                let known = |c: &mailroom_engine::list::Count| if holds { c.known() } else { *c };
                n += a.counts.iter().filter(|((p, g), _)| *p == place && f(*g)).map(|(_, c)| if all { known(c).all } else { known(c).unread }).sum::<i64>();
            }
            n.max(0) as usize
        };
        use mailroom_engine::model::Group::{Invitations, People, Priority};
        match self {
            At::Mailbox(Mailbox::Inbox, _) => sum(false, &|g| matches!(g, Priority | People | Invitations)),
            At::Mailbox(Mailbox::Drafts | Mailbox::Aside | Mailbox::Snoozed, _) => sum(true, &|_| true),
            At::Mailbox(Mailbox::Waiting, only) => {
                book.choices.times.iter().filter(|t| t.wait == Wait::Answer && only.as_ref().is_none_or(|o| *o == t.account) && book.account(&t.account).is_some()).count()
            }
            At::Label(..) => sum(false, &|_| true),
            _ => 0,
        }
    }
}

/// `Museum` of `Clients/Museum`.
pub fn last(name: &str) -> &str {
    name.rsplit('/').next().filter(|l| !l.is_empty()).unwrap_or(name)
}

/// `Clients / Museum`.
pub fn spaced(name: &str) -> String {
    name.split('/').collect::<Vec<_>>().join(" / ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_and_its_word() {
        for at in [
            At::default(),
            At::Mailbox(Mailbox::Inbox, Some("sam@harbour.example".into())),
            At::Label("sam@harbour.example".into(), "Label_3:x".into()),
            At::Search("from:mona has:attachment".into()),
            At::Mailbox(Mailbox::Trash, None),
            At::Mailbox(Mailbox::New, None),
        ] {
            assert_eq!(At::read(&at.word()), Some(at));
        }
        assert_eq!(At::read("nowhere"), None);
    }
}
