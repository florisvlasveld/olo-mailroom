//! A rule that the provider keeps, and follows by itself for all mail that
//! comes in. Mailroom shows them, makes them and takes them away.

use crate::provider::Mark;

/// Which mail it is about. All that is set has to be so.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct When {
    pub from: String,
    pub to: String,
    pub subject: String,
    /// In the words of the provider's own search: what is in it, and what
    /// isn't.
    pub has: String,
    pub hasnt: String,
    pub file: bool,
    /// Larger than so many bytes, or smaller.
    pub size: Option<(bool, u64)>,
    pub no_chats: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// Empty: it isn't there yet.
    pub id: String,
    pub when: When,
    pub does: Mark,
    /// Sends a copy to this address. Mailroom shows it and never makes one.
    pub forward: String,
}

impl Filter {
    /// Throws away all that an address writes, at a provider whose Trash has
    /// this ID.
    pub fn block(email: &str, trash: &str) -> Filter {
        Filter { when: When { from: email.into(), ..When::default() }, does: Mark { add: vec![trash.into()], ..Mark::default() }, ..Filter::default() }
    }

    /// Whether it does that, and nothing else.
    pub fn blocks(&self, email: &str, trash: &str) -> bool {
        let from = self.when.from.trim();
        from.eq_ignore_ascii_case(email) && *self == Filter { id: self.id.clone(), ..Filter::block(from, trash) }
    }

    /// It says which mail, and what is to be done with it. (One without the
    /// first would be about all mail.)
    pub fn is_whole(&self) -> bool {
        let w = &self.when;
        let some = [&w.from, &w.to, &w.subject, &w.has, &w.hasnt].iter().any(|s| !s.trim().is_empty()) || w.file || w.size.is_some();
        some && (!self.does.is_empty() || !self.forward.is_empty())
    }

    /// The same, whatever its number and the order of its labels.
    pub fn is_like(&self, other: &Filter) -> bool {
        let plain = |f: &Filter| {
            let mut f = Filter { id: String::new(), ..f.clone() };
            f.does.add.sort();
            f.does.remove.sort();
            f
        };
        plain(self) == plain(other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_is_one_address_and_the_trash() {
        let f = Filter { id: "7".into(), ..Filter::block("News@Shop.example", "TRASH") };
        assert!(f.blocks("news@shop.example", "TRASH") && !f.blocks("shop.example", "TRASH"));
        let mut more = f.clone();
        more.when.subject = "sale".into();
        assert!(!more.blocks("news@shop.example", "TRASH"));
        let mut also = f.clone();
        also.does.add.push("Label_1".into());
        assert!(!also.blocks("news@shop.example", "TRASH"));
        assert!(!Filter { forward: "eva@example.com".into(), ..f }.blocks("news@shop.example", "TRASH"));
    }

    #[test]
    fn one_that_says_nothing_isnt_whole() {
        let mark = Mark { starred: Some(true), ..Mark::default() };
        assert!(!Filter { does: mark.clone(), ..Filter::default() }.is_whole());
        assert!(!Filter { when: When { from: " ".into(), no_chats: true, ..When::default() }, does: mark.clone(), ..Filter::default() }.is_whole());
        assert!(!Filter { when: When { from: "a@b.example".into(), ..When::default() }, ..Filter::default() }.is_whole());
        assert!(Filter { when: When { file: true, ..When::default() }, does: mark, ..Filter::default() }.is_whole());
    }

    #[test]
    fn the_order_of_labels_says_nothing() {
        let of = |l: &[&str], id: &str| Filter { id: id.into(), does: Mark { add: l.iter().map(|s| (*s).into()).collect(), ..Mark::default() }, ..Filter::default() };
        assert!(of(&["a", "b"], "1").is_like(&of(&["b", "a"], "2")) && !of(&["a"], "1").is_like(&of(&["b"], "1")));
    }
}
