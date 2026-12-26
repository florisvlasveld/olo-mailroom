//! Which kind of mail a message is. Seven rules that a person can read; the
//! first that applies wins, and the message remembers which one it was.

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
}

/// The group, and the number of the rule that decided.
pub fn sort(f: &Facts) -> (Group, i64) {
    match f {
        Facts { chosen: Some(g), .. } => (*g, 1),
        Facts { written: true, .. } => (Group::People, 2),
        Facts { invite: true, .. } => (Group::Invitations, 3),
        Facts { category: Some(Category::Promotions), .. } => (Group::Newsletters, 4),
        Facts { category: Some(Category::Updates | Category::Social | Category::Forums), .. } => (Group::Notifications, 5),
        Facts { list: true, .. } => (Group::Newsletters, 6),
        _ => (Group::People, 7),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_that_applies_wins() {
        let all = Facts { chosen: Some(Group::Notifications), written: true, invite: true, category: Some(Category::Promotions), list: true };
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
    }
}
