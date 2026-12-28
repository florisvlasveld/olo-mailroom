//! What mail is made of, for every provider.

use serde::{Deserialize, Serialize};

/// A person or a program with an address.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Address {
    #[serde(default, rename = "n", skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// In small letters.
    #[serde(rename = "e")]
    pub email: String,
}

impl Address {
    pub fn new(name: &str, email: &str) -> Address {
        let name = name.trim().trim_matches('"').trim();
        let email = email.trim().to_lowercase();
        // (Many programs write the address in the place of the name.)
        let name = if name.eq_ignore_ascii_case(&email) { "" } else { name };
        Address { name: name.split_whitespace().collect::<Vec<_>>().join(" "), email }
    }

    /// The name, or the part of the address that is most like one.
    pub fn shown(&self) -> &str {
        if self.name.is_empty() { &self.email } else { &self.name }
    }

    /// The name to call someone by in a line with others.
    pub fn short(&self) -> &str {
        let n = self.shown();
        if self.name.is_empty() {
            return n.split('@').next().unwrap_or(n);
        }
        // "Visser, Mona" is how some companies write it.
        if let Some((_, first)) = n.split_once(", ")
            && !first.is_empty()
            && n.matches(',').count() == 1
        {
            return first.split(' ').next().unwrap_or(first);
        }
        n.split(' ').next().unwrap_or(n)
    }

    pub fn domain(&self) -> &str {
        self.email.rsplit_once('@').map_or("", |p| p.1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// `#16a766`.
    pub fn read(s: &str) -> Option<Rgb> {
        let h = s.strip_prefix('#').filter(|h| h.len() == 6 && h.is_ascii())?;
        let two = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
        Some(Rgb(two(0)?, two(2)?, two(4)?))
    }
}

/// What a provider itself sorts mail into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Category {
    Personal,
    Social,
    Promotions,
    Updates,
    Forums,
}

/// What a place is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Role {
    Inbox,
    Sent,
    Drafts,
    /// Where mail goes that left the inbox, for a provider that has such a
    /// place. Gmail has none: there it is in no place at all.
    Archive,
    Spam,
    Trash,
    Category(Category),
    /// The person's own label or folder.
    Own,
    /// Mailroom's own three: for later without a time, for later at a time,
    /// and a conversation whose answers stay out of the inbox.
    Aside,
    Snoozed,
    Muted,
    /// The provider's own, of no interest to a window.
    Other,
}

/// The places that Mailroom makes at a provider, the first time that each is
/// used. They have a name there that a person can read, so that a phone
/// shows them too.
pub const OURS: [(Role, &str); 3] = [(Role::Aside, "Mailroom/Set Aside"), (Role::Snoozed, "Mailroom/Snoozed"), (Role::Muted, "Mailroom/Muted")];

/// Whether a provider's own list has a place in it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shown {
    #[default]
    Always,
    WhenUnread,
    Never,
}

/// A label or a folder: a place a message can be in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    /// The provider's name for it.
    pub id: String,
    /// With `/` between a place and the one it is in.
    pub name: String,
    pub role: Role,
    /// A message is in one of these at a time: a folder.
    #[serde(default)]
    pub alone: bool,
    #[serde(default)]
    pub shown: Shown,
    /// The provider doesn't name it in a list, beside a mail that is in it.
    #[serde(default)]
    pub unlisted: bool,
    /// The ground and the text on it, as the provider draws it.
    #[serde(default)]
    pub colour: Option<(Rgb, Rgb)>,
}

/// The kinds of mail that a list keeps together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Group {
    /// Chosen by the person: a sender, or one conversation.
    Priority,
    People,
    /// Shown with People, unless the person wants them apart.
    Invitations,
    Notifications,
    Newsletters,
}

impl Group {
    pub const ALL: [Group; 5] = [Group::Priority, Group::People, Group::Invitations, Group::Notifications, Group::Newsletters];

    pub fn code(self) -> i64 {
        self as i64
    }

    /// (A row of the copy says with one number which kind it is and whether
    /// its senders are new: [`NEW`].)
    pub fn from_code(n: i64) -> Group {
        Group::ALL.get((n & (NEW - 1)) as usize).copied().unwrap_or(Group::People)
    }
}

/// Added to the number of a group: everyone who wrote in this conversation
/// is someone the person never had mail from, and hasn't decided about.
pub const NEW: i64 = 8;

/// What is so about a message or a conversation.
pub mod flag {
    pub const UNREAD: i64 = 1;
    pub const STARRED: i64 = 2;
    /// It has a file with it.
    pub const FILE: i64 = 4;
    pub const INVITE: i64 = 8;
    /// The person wrote it.
    pub const MINE: i64 = 16;
    pub const DRAFT: i64 = 32;
    /// It has an address to unsubscribe at.
    pub const LIST: i64 = 64;
    /// Its text says that it is an answer to another.
    pub const ANSWER: i64 = 128;
    /// Of a conversation: [`super::NEW`].
    pub const NEW: i64 = 256;
    /// A program answered, such as one that says that somebody is away.
    pub const AUTO: i64 = 512;
    /// Of a conversation: there is nothing in it but what the person hasn't
    /// sent yet.
    pub const UNSENT: i64 = 1024;
    /// The two that a provider tells apart from what a message says.
    pub const SAID: i64 = UNREAD | STARRED;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_as_people_write_them() {
        let short = |n: &str, e: &str| Address::new(n, e).short().to_owned();
        assert_eq!(short("Mona Visser", "mona@x.example"), "Mona");
        assert_eq!(short("Visser, Mona", "mona@x.example"), "Mona");
        assert_eq!(short("", "Mona.V@x.example"), "mona.v");
        assert_eq!(short("mona@x.example", "mona@x.example"), "mona");
        assert_eq!(Address::new("\"Karim  Aziz\"", "K@X.example"), Address { name: "Karim Aziz".into(), email: "k@x.example".into() });
        assert_eq!(Rgb::read("#16a766"), Some(Rgb(0x16, 0xa7, 0x66)));
        assert_eq!(Rgb::read("16a766"), None);
        assert_eq!(Rgb::read("#é6a76"), None);
    }
}
