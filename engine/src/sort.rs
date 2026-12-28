//! Which kind of mail a message is. Eight rules that a person can read; the
//! first that applies wins, and the message remembers which one it was.
//!
//! Gmail's categories do most of the work for its accounts. Those of other
//! providers have none, and there rule 8 stands in for them. Measured on two
//! copies with Gmail's categories, 25,000 mails received: without it 67 and 31
//! percent land in the group where the categories put them, with it 83 and 50,
//! and after the rule about lists instead of before it 83 and 44.

use crate::model::{Category, Group};

/// What the rules look at.
#[derive(Debug, Clone, Copy, Default)]
pub struct Facts {
    /// What the person chose for this sender.
    pub chosen: Option<Group>,
    /// The person has written to this address.
    pub written: bool,
    /// An invitation, or an answer to one.
    pub invite: bool,
    pub category: Option<Category>,
    /// It has an address to unsubscribe at.
    pub list: bool,
    /// A program sent it, and its provider has no categories that say more.
    pub machine: bool,
}

/// Whether nobody reads what is sent to this address, by its name: a program
/// writes from it.
pub fn is_machine(email: &str) -> bool {
    let name = email.split('@').next().unwrap_or("").to_lowercase();
    let words: Vec<&str> = name.split(['-', '_', '.', '+']).filter(|w| !w.is_empty()).collect();
    const TOGETHER: [&str; 8] = ["noreply", "donotreply", "dontreply", "noresponder", "nepasrepondre", "nichtantworten", "nietbeantwoorden", "mailerdaemon"];
    const ALONE: [&str; 12] = ["notification", "notifications", "notify", "alert", "alerts", "postmaster", "bounce", "bounces", "automated", "automailer", "autoconfirm", "system"];
    let whole = words.concat();
    TOGETHER.iter().any(|t| whole.contains(t)) || words.first().into_iter().chain(words.last()).any(|w| ALONE.contains(w))
}

/// The group, and the number of the rule that decided.
pub fn sort(f: &Facts) -> (Group, i64) {
    match f {
        Facts { chosen: Some(g), .. } => (*g, 1),
        Facts { written: true, .. } => (Group::People, 2),
        Facts { invite: true, .. } => (Group::Invitations, 3),
        Facts { category: Some(Category::Promotions), .. } => (Group::Newsletters, 4),
        Facts { category: Some(Category::Updates | Category::Social | Category::Forums), .. } => (Group::Notifications, 5),
        Facts { machine: true, .. } => (Group::Notifications, 8),
        Facts { list: true, .. } => (Group::Newsletters, 6),
        _ => (Group::People, 7),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_that_applies_wins() {
        let all = Facts { chosen: Some(Group::Notifications), written: true, invite: true, category: Some(Category::Promotions), list: true, machine: false };
        assert_eq!(sort(&all), (Group::Notifications, 1));
        let f = Facts { chosen: None, ..all };
        assert_eq!(sort(&f), (Group::People, 2));
        let f = Facts { written: false, ..f };
        assert_eq!(sort(&f), (Group::Invitations, 3));
        let f = Facts { invite: false, ..f };
        assert_eq!(sort(&f), (Group::Newsletters, 4));
        for c in [Category::Updates, Category::Social, Category::Forums] {
            assert_eq!(sort(&Facts { category: Some(c), ..f }), (Group::Notifications, 5));
        }
        let f = Facts { category: Some(Category::Personal), ..f };
        assert_eq!(sort(&f), (Group::Newsletters, 6));
        assert_eq!(sort(&Facts { list: false, ..f }), (Group::People, 7));
        // Where there are no categories.
        let f = Facts { category: None, machine: true, ..f };
        assert_eq!(sort(&f), (Group::Notifications, 8));
        assert_eq!((sort(&Facts { written: true, ..f }).1, sort(&Facts { invite: true, ..f }).1), (2, 3));
    }

    #[test]
    fn who_is_a_program() {
        for e in [
            "noreply@x.example",
            "no-reply@x.example",
            "No_Reply@x.example",
            "do-not-reply@x.example",
            "shop.noreply+82@x.example",
            "notifications@x.example",
            "calendar-notification@x.example",
            "MAILER-DAEMON@x.example",
            "alerts.bank@x.example",
        ] {
            assert!(is_machine(e), "{e}");
        }
        for e in ["mona@noreply.example", "nora.eply@x.example", "norbert@x.example", "info@x.example", "systems@x.example", "albert@x.example", "", "@x.example", "a.notify.b@x.example"] {
            assert!(!is_machine(e), "{e}");
        }
    }
}
