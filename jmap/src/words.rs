//! A question in words like Gmail's, as a JMAP server can answer it.

use mailroom_engine::{
    model::{Place, Role},
    search::{Field, Node, Term, Where},
};
use serde_json::{Value, json};

/// A question, or a part of one whose answer is known already.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Always,
    Never,
    Is(Value),
}

/// What the question is about.
pub struct Asked<'a> {
    pub places: &'a [Place],
    /// The person's own address.
    pub me: &'a str,
    /// Whether a mail has a file with such a name. No server can be asked
    /// that in the standard's words, so whoever asks tries both.
    pub file: &'a dyn Fn(&str) -> bool,
}

pub fn all(each: Vec<Ask>) -> Ask {
    let mut some = Vec::new();
    for a in each {
        match a {
            Ask::Always => {}
            Ask::Never => return Ask::Never,
            Ask::Is(v) => some.push(v),
        }
    }
    match some.len() {
        0 => Ask::Always,
        1 => Ask::Is(some.remove(0)),
        _ => Ask::Is(json!({ "operator": "AND", "conditions": some })),
    }
}

pub fn any(each: Vec<Ask>) -> Ask {
    let mut some = Vec::new();
    for a in each {
        match a {
            Ask::Never => {}
            Ask::Always => return Ask::Always,
            Ask::Is(v) => some.push(v),
        }
    }
    match some.len() {
        0 => Ask::Never,
        1 => Ask::Is(some.remove(0)),
        _ => Ask::Is(json!({ "operator": "OR", "conditions": some })),
    }
}

fn not(a: Ask) -> Ask {
    match a {
        Ask::Always => Ask::Never,
        Ask::Never => Ask::Always,
        Ask::Is(v) => Ask::Is(json!({ "operator": "NOT", "conditions": [v] })),
    }
}

/// The names of files that are asked for, each once.
pub fn files(n: &Node) -> Vec<String> {
    let mut out: Vec<String> = match n {
        Node::All(v) | Node::Any(v) => v.iter().flat_map(files).collect(),
        Node::Not(n) => files(n),
        Node::Term(Term::Words(Field::File, w)) => vec![w.clone()],
        Node::Term(_) => Vec::new(),
    };
    out.sort();
    out.dedup();
    out
}

pub fn question(n: &Node, at: &Asked) -> Ask {
    match n {
        Node::All(v) => all(v.iter().map(|n| question(n, at)).collect()),
        Node::Any(v) => any(v.iter().map(|n| question(n, at)).collect()),
        Node::Not(n) => not(question(n, at)),
        Node::Term(t) => term(t, at),
    }
}

/// From and before a moment, as the standard writes one.
pub fn moment(seconds: i64) -> String {
    jiff::Timestamp::from_second(seconds).unwrap_or_default().to_string()
}

/// Mail from or to somebody.
pub fn to(who: &str) -> Ask {
    any(["to", "cc", "bcc"].iter().map(|f| Ask::Is(json!({ *f: phrase(who) }))).collect())
}

/// Several words stand next to each other only when they are in quotes.
pub fn phrase(s: &str) -> String {
    let s = s.replace(['"', '\\'], " ");
    let s = s.trim();
    if s.contains(char::is_whitespace) { format!("\"{s}\"") } else { s.to_owned() }
}

fn term(t: &Term, at: &Asked) -> Ask {
    let when = |yes: bool| if yes { Ask::Always } else { Ask::Never };
    let within = |f: &dyn Fn(&Place) -> bool| any(at.places.iter().filter(|p| f(p)).map(|p| Ask::Is(json!({ "inMailbox": p.id }))).collect());
    let role = |r: Role| within(&|p| p.role == r);
    let has = |field: &str, w: &str| match phrase(w) {
        p if p.is_empty() => Ask::Always,
        p => Ask::Is(json!({ field: p })),
    };
    match t {
        Term::Words(Field::Any, w) => has("text", w),
        Term::Words(Field::From, w) => has("from", w),
        Term::Words(Field::To, w) if phrase(w).is_empty() => Ask::Always,
        Term::Words(Field::To, w) => to(w),
        Term::Words(Field::Subject, w) => has("subject", w),
        Term::Words(Field::File, w) => when((at.file)(w)),
        Term::FromMe => has("from", at.me),
        Term::ToMe => to(at.me),
        Term::Unread(true) => Ask::Is(json!({ "notKeyword": "$seen" })),
        Term::Unread(false) => Ask::Is(json!({ "hasKeyword": "$seen" })),
        Term::Starred => Ask::Is(json!({ "hasKeyword": "$flagged" })),
        Term::HasFile => Ask::Is(json!({ "hasAttachment": true })),
        // (Nobody but Gmail sorts mail into these.)
        Term::Category(_) => Ask::Never,
        Term::In(w) => match w {
            Where::Inbox => role(Role::Inbox),
            Where::Sent => role(Role::Sent),
            Where::Drafts => role(Role::Drafts),
            Where::Spam => role(Role::Spam),
            Where::Trash => role(Role::Trash),
            Where::Anywhere => Ask::Always,
        },
        Term::Label(l) => within(&|p| same(l, &p.name)),
        Term::Since(s) => Ask::Is(json!({ "after": moment(*s) })),
        Term::Until(s) => Ask::Is(json!({ "before": moment(*s) })),
        // (The standard says “at least” for the one and “less” for the other.)
        Term::Larger(n) => Ask::Is(json!({ "minSize": n + 1 })),
        Term::Smaller(n) => Ask::Is(json!({ "maxSize": n })),
        Term::There(words) => match words.split_once(':') {
            Some(("list", l)) => Ask::Is(json!({ "header": ["List-ID", l] })),
            Some(("rfc822msgid", i)) => Ask::Is(json!({ "header": ["Message-ID", i.trim_matches(['<', '>'])] })),
            _ => Ask::Never,
        },
    }
}

/// As Gmail reads a label: small or large, and a space or a line between.
fn same(a: &str, b: &str) -> bool {
    let flat = |s: &str| s.to_lowercase().replace([' ', '-', '/', '&'], "-");
    flat(a) == flat(b)
}

#[cfg(test)]
mod tests {
    use mailroom_engine::{model::Shown, search::Query};

    use super::*;

    #[test]
    fn as_the_server_reads_it() {
        let place = |id: &str, name: &str, role| Place { id: id.into(), name: name.into(), role, alone: false, shown: Shown::Always, unlisted: false, colour: None };
        let places = [place("a", "Inbox", Role::Inbox), place("b", "Clients/Museum", Role::Own)];
        let ask = |q: &str| question(&Query::read(q, &"2027-01-13T14:00[UTC]".parse().unwrap()).node, &Asked { places: &places, me: "sam@harbour.example", file: &|n| n == "plan" });
        let is = |v: Value| Ask::Is(v);
        assert_eq!(ask("boat"), is(json!({ "text": "boat" })));
        assert_eq!(ask("\"darker blue\" from:mona"), is(json!({ "operator": "AND", "conditions": [{ "text": "\"darker blue\"" }, { "from": "mona" }] })));
        assert_eq!(ask("-to:mona"), is(json!({ "operator": "NOT", "conditions": [{ "operator": "OR", "conditions": [{ "to": "mona" }, { "cc": "mona" }, { "bcc": "mona" }] }] })));
        assert_eq!(ask("in:inbox is:unread"), is(json!({ "operator": "AND", "conditions": [{ "inMailbox": "a" }, { "notKeyword": "$seen" }] })));
        assert_eq!(ask("label:clients-museum is:read"), is(json!({ "operator": "AND", "conditions": [{ "inMailbox": "b" }, { "hasKeyword": "$seen" }] })));
        assert_eq!((ask("label:nothing boat"), ask("-label:nothing"), ask("in:sent OR boat")), (Ask::Never, Ask::Always, is(json!({ "text": "boat" }))));
        assert_eq!((ask("in:anywhere"), ask("category:social"), ask("")), (Ask::Always, Ask::Never, Ask::Always));
        assert_eq!(ask("after:2026/12/24 larger:1k"), is(json!({ "operator": "AND", "conditions": [{ "after": "2026-12-24T00:00:00Z" }, { "minSize": 1025 }] })));
        assert_eq!((ask("filename:plan boat"), ask("filename:x boat"), ask("-filename:x boat")), (is(json!({ "text": "boat" })), Ask::Never, is(json!({ "text": "boat" }))));
        assert_eq!(ask("rfc822msgid:<a@b>"), is(json!({ "header": ["Message-ID", "a@b"] })));
        assert_eq!(files(&Query::read("filename:b (-filename:a OR filename:b)", &jiff::Zoned::now()).node), ["a", "b"]);
    }
}
