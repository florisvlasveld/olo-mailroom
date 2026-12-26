//! The words of Gmail's search box, read once and asked twice: of the copy
//! on this computer, and of a provider that knows the same words.

use jiff::{Span, ToSpan as _, Zoned, civil::Date};
use rusqlite::types::Value as Sql;

use crate::model::{Category, Role, flag};

/// Where a search looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Where {
    Inbox,
    Sent,
    Drafts,
    Spam,
    Trash,
    /// Spam and Trash too.
    Anywhere,
}

/// Whose words are looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// All of it.
    Any,
    From,
    /// To, Cc and Bcc.
    To,
    Subject,
    /// The names of its files.
    File,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Term {
    /// Words that stand next to each other. Most often it is one.
    Words(Field, String),
    /// Written by or to the person.
    FromMe,
    ToMe,
    Label(String),
    In(Where),
    Unread(bool),
    Starred,
    HasFile,
    Category(Category),
    /// From and before a moment, in seconds.
    Since(i64),
    Until(i64),
    Larger(u64),
    Smaller(u64),
    /// What only the provider can answer, as it was typed.
    There(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    All(Vec<Node>),
    Any(Vec<Node>),
    Not(Box<Node>),
    Term(Term),
}

/// A question, read.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    pub node: Node,
    /// The last word may go on: it is still being typed.
    pub open: bool,
}

impl Query {
    pub fn read(text: &str, now: &Zoned) -> Query {
        let mut r = Reader { rest: text, now };
        let node = r.all(None, Field::Any);
        Query { node, open: !text.ends_with(char::is_whitespace) && !text.ends_with(['"', ')', '}']) }
    }

    pub fn is_empty(&self) -> bool {
        matches!(&self.node, Node::All(n) if n.is_empty())
    }

    fn each<'a>(node: &'a Node, f: &mut impl FnMut(&'a Term, bool), not: bool) {
        match node {
            Node::All(n) | Node::Any(n) => n.iter().for_each(|n| Query::each(n, f, not)),
            Node::Not(n) => Query::each(n, f, !not),
            Node::Term(t) => f(t, not),
        }
    }

    /// The parts of it that only the provider can answer.
    pub fn there(&self) -> Vec<&str> {
        let mut out = Vec::new();
        Query::each(
            &self.node,
            &mut |t, _| {
                if let Term::There(s) = t {
                    out.push(s.as_str());
                }
            },
            false,
        );
        out
    }

    /// The words to mark in what was found, and where they were asked for.
    pub fn marks(&self) -> Vec<(Field, String)> {
        let mut out = Vec::new();
        Query::each(
            &self.node,
            &mut |t, not| {
                if let (Term::Words(f, s), false) = (t, not) {
                    out.push((*f, s.to_lowercase()));
                }
            },
            false,
        );
        out
    }

    /// It says itself whether Spam and Trash count.
    pub fn everywhere(&self) -> bool {
        let mut yes = false;
        Query::each(&self.node, &mut |t, _| yes |= matches!(t, Term::In(Where::Spam | Where::Trash | Where::Anywhere)), false);
        yes
    }

    /// The condition for a message `m` of the copy. `places` says which
    /// numbers a role or a label's name stands for.
    pub(crate) fn sql(&self, places: &dyn Fn(&Named) -> Vec<i64>, me: &str, how: Look, params: &mut Vec<Sql>) -> String {
        let mut last = self.last_word();
        let s = condition(&self.node, places, me, how, params, &mut last);
        if self.everywhere() {
            return s;
        }
        let mut hidden = places(&Named::Role(Role::Spam));
        hidden.extend(places(&Named::Role(Role::Trash)));
        format!("({s}) AND NOT {}", within(&hidden))
    }

    /// Nothing that it finds is from this moment or later, in milliseconds.
    pub(crate) fn until(&self) -> i64 {
        let all = if let Node::All(n) = &self.node { n.as_slice() } else { std::slice::from_ref(&self.node) };
        all.iter().filter_map(|n| if let Node::Term(Term::Until(s)) = n { Some(s * 1000) } else { None }).min().unwrap_or(i64::MAX)
    }

    /// How many words come before the one that is still being typed.
    fn last_word(&self) -> Option<usize> {
        let mut n = 0;
        let mut last_is_word = false;
        Query::each(
            &self.node,
            &mut |t, _| {
                last_is_word = matches!(t, Term::Words(..));
                n += usize::from(last_is_word);
            },
            false,
        );
        (self.open && last_is_word).then(|| n - 1)
    }
}

/// How the words of a question are looked up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    /// First everything that has them: quick for words that few mails have.
    All,
    /// Mail by mail: quick when the first mails looked at have them.
    Each,
}

/// What a query needs a place's number for.
pub(crate) enum Named<'a> {
    Role(Role),
    Label(&'a str),
}

fn within(places: &[i64]) -> String {
    let list = places.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    format!("EXISTS(SELECT 1 FROM placed p WHERE p.message=m.n AND p.place IN ({list}))")
}

/// What the table of words is asked for a term that is about words. None: the
/// term is about something else, or has nothing but signs, which nothing
/// looks for.
fn matching(term: &Term, me: &str, last: &mut Option<usize>) -> Option<Matching> {
    match term {
        Term::Words(field, words) => {
            let open = *last == Some(0);
            *last = last.and_then(|n| n.checked_sub(1));
            if !words.chars().any(char::is_alphanumeric) {
                return None;
            }
            let quoted = format!("\"{}\"{}", words.replace('"', "\"\""), if open { " *" } else { "" });
            let column = match field {
                Field::Any => "",
                Field::From => "sender : ",
                Field::To => "others : ",
                Field::Subject => "subject : ",
                Field::File => "files : ",
            };
            Some(Matching { text: format!("{column}{quoted}"), open })
        }
        Term::ToMe => Some(Matching { text: format!("others : \"{}\"", me.replace('"', "")), open: false }),
        _ => None,
    }
}

struct Matching {
    text: String,
    /// Any word that begins so. To ask this for one mail costs as much as for
    /// all of them.
    open: bool,
}

const FOUND: &str = "m.n IN (SELECT rowid FROM words WHERE words MATCH ?)";

fn condition(node: &Node, places: &dyn Fn(&Named) -> Vec<i64>, me: &str, how: Look, params: &mut Vec<Sql>, last: &mut Option<usize>) -> String {
    let term = match node {
        Node::All(all) if how == Look::All => {
            // (Words that have to be there together are asked for in one
            // question: then the rare one saves the common one's work.)
            let (mut c, mut together) = (Vec::new(), Vec::new());
            for n in all {
                match n {
                    Node::Term(t @ (Term::Words(..) | Term::ToMe)) => together.extend(matching(t, me, last).map(|m| format!("({})", m.text))),
                    n => c.push(condition(n, places, me, how, params, last)),
                }
            }
            if !together.is_empty() {
                params.push(Sql::Text(together.join(" AND ")));
                c.push(FOUND.into());
            }
            return if c.is_empty() { "1".into() } else { format!("({})", c.join(" AND ")) };
        }
        Node::All(n) | Node::Any(n) => {
            let (with, none) = if matches!(node, Node::All(_)) { (" AND ", "1") } else { (" OR ", "0") };
            let c: Vec<String> = n.iter().map(|n| condition(n, places, me, how, params, last)).collect();
            return if c.is_empty() { none.into() } else { format!("({})", c.join(with)) };
        }
        Node::Not(n) => return format!("NOT ({})", condition(n, places, me, how, params, last)),
        Node::Term(t) => t,
    };
    match term {
        Term::Words(..) | Term::ToMe => {
            let Some(m) = matching(term, me, last) else { return "1".into() };
            params.push(Sql::Text(m.text));
            if how == Look::All || m.open { FOUND } else { "EXISTS(SELECT 1 FROM words WHERE words MATCH ? AND rowid=m.n)" }.into()
        }
        Term::FromMe => format!("m.flags & {} != 0", flag::MINE),
        Term::Label(name) => within(&places(&Named::Label(name))),
        Term::In(w) => match w {
            Where::Inbox => within(&places(&Named::Role(Role::Inbox))),
            Where::Sent => within(&places(&Named::Role(Role::Sent))),
            Where::Drafts => within(&places(&Named::Role(Role::Drafts))),
            Where::Spam => within(&places(&Named::Role(Role::Spam))),
            Where::Trash => within(&places(&Named::Role(Role::Trash))),
            Where::Anywhere => "1".into(),
        },
        Term::Unread(yes) => format!("m.flags & {} {} 0", flag::UNREAD, if *yes { "!=" } else { "=" }),
        Term::Starred => format!("m.flags & {} != 0", flag::STARRED),
        Term::HasFile => format!("m.flags & {} != 0", flag::FILE),
        Term::Category(c) => within(&places(&Named::Role(Role::Category(*c)))),
        Term::Since(s) => format!("m.at >= {}", s * 1000),
        Term::Until(s) => format!("m.at < {}", s * 1000),
        Term::Larger(n) => format!("m.size > {n}"),
        Term::Smaller(n) => format!("m.size < {n}"),
        // The copy can't tell. The window says so.
        Term::There(_) => "1".into(),
    }
}

struct Reader<'a> {
    rest: &'a str,
    now: &'a Zoned,
}

impl<'a> Reader<'a> {
    fn space(&mut self) {
        self.rest = self.rest.trim_start();
    }

    /// Everything until the bracket that closes, all of which has to be so.
    fn all(&mut self, close: Option<char>, field: Field) -> Node {
        let mut out: Vec<Node> = Vec::new();
        loop {
            self.space();
            if self.rest.is_empty() {
                break;
            }
            if let Some(c) = self.rest.chars().next().filter(|c| matches!(c, ')' | '}')) {
                self.rest = &self.rest[1..];
                if close == Some(c) {
                    break;
                }
                continue;
            }
            // OR binds what is on both sides of it.
            let or = self.rest.strip_prefix("OR").or_else(|| self.rest.strip_prefix('|')).filter(|r| r.starts_with(char::is_whitespace));
            if let (Some(rest), false) = (or, out.is_empty()) {
                self.rest = rest;
                if let Some(next) = self.one(field) {
                    match out.pop() {
                        Some(Node::Any(mut n)) => {
                            n.push(next);
                            out.push(Node::Any(n));
                        }
                        Some(n) => out.push(Node::Any(vec![n, next])),
                        None => {}
                    }
                }
                continue;
            }
            if let Some(rest) = self.rest.strip_prefix("AND").filter(|r| r.starts_with(char::is_whitespace)) {
                self.rest = rest;
                continue;
            }
            out.extend(self.one(field));
        }
        if close == Some('}') { Node::Any(out) } else { Node::All(out) }
    }

    fn one(&mut self, field: Field) -> Option<Node> {
        self.space();
        if let Some(rest) = self.rest.strip_prefix('-').filter(|r| !r.is_empty() && !r.starts_with(char::is_whitespace)) {
            self.rest = rest;
            return self.one(field).map(|n| Node::Not(Box::new(n)));
        }
        let c = self.rest.chars().next()?;
        if matches!(c, '(' | '{') {
            self.rest = &self.rest[1..];
            return Some(self.all(Some(if c == '(' { ')' } else { '}' }), field));
        }
        if let Some((name, _)) = self.rest.split_once(':').filter(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')) {
            let rest = &self.rest[name.len() + 1..];
            if let Some(n) = self.named(&name.to_ascii_lowercase(), rest) {
                return n;
            }
        }
        let word = self.word();
        (!word.is_empty()).then_some(Node::Term(Term::Words(field, word)))
    }

    /// A word, or several in quotes.
    fn word(&mut self) -> String {
        // ("+word" is Gmail's way to say: exactly this.)
        self.rest = self.rest.strip_prefix('+').unwrap_or(self.rest);
        if let Some(rest) = self.rest.strip_prefix('"') {
            let end = rest.find('"').unwrap_or(rest.len());
            self.rest = rest.get(end + 1..).unwrap_or("");
            return rest[..end].split_whitespace().collect::<Vec<_>>().join(" ");
        }
        let end = self.rest.find(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '{' | '}' | '"')).unwrap_or(self.rest.len());
        // (A bracket alone doesn't stop the reading.)
        let end = end.max(usize::from(end == 0 && !self.rest.is_empty()));
        let end = (end..=self.rest.len()).find(|e| self.rest.is_char_boundary(*e)).unwrap_or(self.rest.len());
        let w = &self.rest[..end];
        self.rest = &self.rest[end..];
        w.to_owned()
    }

    /// `name:value`. None: that isn't one of Gmail's words, so it is an
    /// ordinary one.
    fn named(&mut self, name: &str, rest: &'a str) -> Option<Option<Node>> {
        let field = match name {
            "from" => Some(Field::From),
            "to" | "cc" | "bcc" | "deliveredto" => Some(Field::To),
            "subject" => Some(Field::Subject),
            "filename" => Some(Field::File),
            _ => None,
        };
        let known = field.is_some()
            || matches!(
                name,
                "label" | "in" | "is" | "has" | "category" | "after" | "newer" | "before" | "older" | "newer_than" | "older_than" | "larger" | "size" | "smaller" | "list" | "rfc822msgid"
            );
        if !known {
            return None;
        }
        self.rest = rest;
        // Nothing behind it yet: it is being typed.
        if rest.is_empty() || rest.starts_with(char::is_whitespace) {
            return Some(None);
        }
        let term = |t| Some(Some(Node::Term(t)));
        if let Some(f) = field {
            if rest.starts_with(['(', '{']) {
                return Some(self.one(f));
            }
            let w = self.word();
            return term(match (f, w.as_str()) {
                (Field::From, "me") => Term::FromMe,
                (Field::To, "me") => Term::ToMe,
                _ => Term::Words(f, w),
            });
        }
        let from = self.rest;
        let value = self.word();
        let typed = || Term::There(format!("{name}:{}", from[..from.len() - self.rest.len()].trim()));
        let v = value.to_lowercase();
        term(match (name, v.as_str()) {
            ("in", "inbox") => Term::In(Where::Inbox),
            ("in", "sent") | ("is", "sent") => Term::In(Where::Sent),
            ("in", "draft" | "drafts") | ("is", "draft") => Term::In(Where::Drafts),
            ("in" | "is", "spam") => Term::In(Where::Spam),
            ("in", "trash" | "bin") => Term::In(Where::Trash),
            ("in", "anywhere") => Term::In(Where::Anywhere),
            ("in" | "is", "unread") => Term::Unread(true),
            ("in" | "is", "read") => Term::Unread(false),
            ("in" | "is", "starred") => Term::Starred,
            ("has", "attachment") => Term::HasFile,
            ("category", "primary") => Term::Category(Category::Personal),
            ("category", "social") => Term::Category(Category::Social),
            ("category", "promotions") => Term::Category(Category::Promotions),
            ("category", "updates") => Term::Category(Category::Updates),
            ("category", "forums") => Term::Category(Category::Forums),
            ("label", _) => Term::Label(value),
            ("after" | "newer", _) => self.day(&v).map_or_else(typed, Term::Since),
            ("before" | "older", _) => self.day(&v).map_or_else(typed, Term::Until),
            ("newer_than", _) => self.ago(&v).map_or_else(typed, Term::Since),
            ("older_than", _) => self.ago(&v).map_or_else(typed, Term::Until),
            ("larger" | "size", _) => bytes(&v).map_or_else(typed, Term::Larger),
            ("smaller", _) => bytes(&v).map_or_else(typed, Term::Smaller),
            _ => typed(),
        })
    }

    /// The beginning of a day in this computer's zone, in seconds.
    fn day(&self, s: &str) -> Option<i64> {
        let parts: Vec<i32> = s.split(['/', '-', '.']).map(str::parse).collect::<Result<_, _>>().ok()?;
        let date = match parts[..] {
            // (Gmail also takes the moment itself.)
            [n] if n > 9999 => return Some(i64::from(n)),
            [y] if y > 1969 => Date::new(y as i16, 1, 1),
            [y, m] if y > 1969 => Date::new(y as i16, m as i8, 1),
            [y, m, d] if y > 1969 => Date::new(y as i16, m as i8, d as i8),
            [m, d, y] if y > 1969 => Date::new(y as i16, m as i8, d as i8),
            _ => return None,
        };
        Some(date.ok()?.to_zoned(self.now.time_zone().clone()).ok()?.timestamp().as_second())
    }

    fn ago(&self, s: &str) -> Option<i64> {
        let (n, unit) = s.split_at_checked(s.len().checked_sub(1)?)?;
        let n: i64 = n.parse().ok().filter(|n| *n < 1000)?;
        let span: Span = match unit {
            "h" => n.hours(),
            "d" => n.days(),
            "w" => n.weeks(),
            "m" => n.months(),
            "y" => n.years(),
            _ => return None,
        };
        Some(self.now.checked_sub(span).ok()?.timestamp().as_second())
    }
}

fn bytes(s: &str) -> Option<u64> {
    let s = s.trim_end_matches('b');
    let (n, times) = match s.chars().next_back()? {
        'k' => (&s[..s.len() - 1], 1 << 10),
        'm' => (&s[..s.len() - 1], 1 << 20),
        'g' => (&s[..s.len() - 1], 1 << 30),
        _ => (s, 1),
    };
    n.parse::<u64>().ok()?.checked_mul(times)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(s: &str) -> Node {
        Query::read(s, &"2027-01-07T14:00[Europe/Amsterdam]".parse().unwrap()).node
    }
    fn w(f: Field, s: &str) -> Node {
        Node::Term(Term::Words(f, s.into()))
    }
    fn t(t: Term) -> Node {
        Node::Term(t)
    }

    #[test]
    fn as_gmail_reads_it() {
        let all = |n: Vec<Node>| Node::All(n);
        assert_eq!(read("from:mona has:attachment cover"), all(vec![w(Field::From, "mona"), t(Term::HasFile), w(Field::Any, "cover")]));
        assert_eq!(read("a b OR c OR d"), all(vec![w(Field::Any, "a"), Node::Any(vec![w(Field::Any, "b"), w(Field::Any, "c"), w(Field::Any, "d")])]));
        assert_eq!(read("subject:(spring fair) -in:trash"), all(vec![all(vec![w(Field::Subject, "spring"), w(Field::Subject, "fair")]), Node::Not(Box::new(t(Term::In(Where::Trash))))]));
        assert_eq!(read("from:{mona karim@x.example} \"second  round\""), all(vec![Node::Any(vec![w(Field::From, "mona"), w(Field::From, "karim@x.example")]), w(Field::Any, "second round")]));
        assert_eq!(read("is:unread label:Clients/Museum from:me"), all(vec![t(Term::Unread(true)), t(Term::Label("Clients/Museum".into())), t(Term::FromMe)]));
        assert_eq!(read("larger:10M smaller:5kb"), all(vec![t(Term::Larger(10 << 20)), t(Term::Smaller(5 << 10))]));
        // What only Gmail knows is passed on as it was typed.
        assert_eq!(
            read("is:muted has:yellow-star list:a@b.example"),
            all(vec![t(Term::There("is:muted".into())), t(Term::There("has:yellow-star".into())), t(Term::There("list:a@b.example".into()))])
        );
        // An ordinary word may have a colon in it.
        assert_eq!(read("re: 12:30"), all(vec![w(Field::Any, "re:"), w(Field::Any, "12:30")]));
        // While it is being typed.
        assert_eq!(read("from: "), all(vec![]));
        for odd in ["(", ")", "((", "-", "\"", "{a", "OR", "a OR", "from:(", "-(", "é(", ":", "from:)"] {
            read(odd);
        }
    }

    #[test]
    fn days_are_those_of_this_computer() {
        let day = |s: &str| s.parse::<Zoned>().unwrap().timestamp().as_second();
        assert_eq!(read("after:2026/12/24"), Node::All(vec![t(Term::Since(day("2026-12-24T00:00[Europe/Amsterdam]")))]));
        assert_eq!(read("before:12/24/2026"), Node::All(vec![t(Term::Until(day("2026-12-24T00:00[Europe/Amsterdam]")))]));
        assert_eq!(read("after:1798000000"), Node::All(vec![t(Term::Since(1798000000))]));
        assert_eq!(read("newer_than:2d"), Node::All(vec![t(Term::Since(day("2027-01-05T14:00[Europe/Amsterdam]")))]));
        assert_eq!(read("older_than:1y"), Node::All(vec![t(Term::Until(day("2026-01-07T14:00[Europe/Amsterdam]")))]));
        assert_eq!(read("after:soon"), Node::All(vec![t(Term::There("after:soon".into()))]));
    }
}
