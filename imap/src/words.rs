//! A question in words like Gmail's, as an IMAP server can answer it. It
//! looks in one folder at a time, so what is about folders is decided here.

use mailroom_engine::{
    model::Role,
    search::{Field, Node, Query, Term, Where},
};

/// A piece of a question to the server.
#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    Is(String),
    Text(String),
}

/// The folder that is asked.
#[derive(Debug, Clone, Copy)]
pub struct Asked<'a> {
    pub name: &'a str,
    pub role: Role,
    /// The person's own address.
    pub me: &'a str,
    /// The server finds mail by any header.
    pub headers: bool,
}

fn is(s: impl Into<String>) -> Vec<Key> {
    vec![Key::Is(s.into())]
}

fn has(field: &str, text: &str) -> Vec<Key> {
    vec![Key::Is(field.into()), Key::Text(text.into())]
}

fn all() -> Vec<Key> {
    is("ALL")
}

fn none() -> Vec<Key> {
    is("NOT ALL")
}

fn either(mut each: Vec<Vec<Key>>) -> Vec<Key> {
    // `OR a OR b c`: it takes two at a time.
    let Some(mut out) = each.pop() else { return none() };
    while let Some(k) = each.pop() {
        out = [is("OR"), group(k), group(out)].concat();
    }
    out
}

fn group(k: Vec<Key>) -> Vec<Key> {
    [is("("), k, is(")")].concat()
}

/// A day as the server knows it, of a moment in this computer's zone. `up`:
/// a moment within a day means the day after it.
pub fn day(seconds: i64, up: bool) -> String {
    let z = jiff::Timestamp::from_second(seconds).unwrap_or_default().to_zoned(jiff::tz::TimeZone::system());
    let begins = z.start_of_day().is_ok_and(|s| s == z);
    let z = if up && !begins { z.tomorrow().unwrap_or(z) } else { z };
    z.strftime("%-d-%b-%Y").to_string()
}

/// Whether Spam and Trash are looked in too: only when they are named.
pub fn everywhere(n: &Node) -> bool {
    match n {
        Node::All(v) | Node::Any(v) => v.iter().any(everywhere),
        Node::Not(_) => false,
        Node::Term(Term::In(w)) => matches!(w, Where::Spam | Where::Trash | Where::Anywhere),
        Node::Term(_) => false,
    }
}

/// The names of files that are asked for. No server looks for those, so
/// they are looked at first and stand in the question as numbers.
/// (An empty one is any file, where a header can't tell.)
pub fn files(n: &Node, headers: bool) -> Vec<String> {
    match n {
        Node::All(v) | Node::Any(v) => v.iter().flat_map(|n| files(n, headers)).collect(),
        Node::Not(n) => files(n, headers),
        Node::Term(Term::Words(Field::File, w)) => vec![w.clone()],
        Node::Term(Term::HasFile) if !headers => vec![String::new()],
        Node::Term(_) => Vec::new(),
    }
}

/// Whether a file is asked for only as one of several things that all have to
/// be so: then the others say which mails to look at.
pub fn narrows(n: &Node) -> bool {
    match n {
        Node::All(v) => v.iter().all(|n| matches!(n, Node::Term(_)) || narrows(n) || files(n, false).is_empty()),
        Node::Any(v) => v.iter().all(narrows),
        Node::Not(n) => files(n, false).is_empty(),
        Node::Term(_) => true,
    }
}

/// The question. `file`: the mails in this folder that have a file with such
/// a name, as a set of numbers, or nothing.
pub fn question(q: &Query, at: Asked, file: &dyn Fn(&str) -> String) -> Vec<Key> {
    ask(&q.node, at, file)
}

fn ask(n: &Node, at: Asked, file: &dyn Fn(&str) -> String) -> Vec<Key> {
    match n {
        Node::All(v) if v.is_empty() => all(),
        Node::All(v) => v.iter().flat_map(|n| group(ask(n, at, file))).collect(),
        Node::Any(v) => either(v.iter().map(|n| ask(n, at, file)).collect()),
        Node::Not(n) => [is("NOT"), group(ask(n, at, file))].concat(),
        Node::Term(t) => term(t, at, file),
    }
}

fn numbers(set: String) -> Vec<Key> {
    if set.is_empty() { none() } else { is(format!("UID {set}")) }
}

fn term(t: &Term, at: Asked, file: &dyn Fn(&str) -> String) -> Vec<Key> {
    let when = |yes: bool| if yes { all() } else { none() };
    let to = |who: &str| either(["TO", "CC", "BCC"].iter().map(|f| has(f, who)).collect());
    match t {
        Term::Words(Field::Any, w) => has("TEXT", w),
        Term::Words(Field::From, w) => has("FROM", w),
        Term::Words(Field::To, w) => to(w),
        Term::Words(Field::Subject, w) => has("SUBJECT", w),
        Term::Words(Field::File, w) => numbers(file(w)),
        Term::FromMe => has("FROM", at.me),
        Term::ToMe => to(at.me),
        Term::Unread(true) => is("UNSEEN"),
        Term::Unread(false) => is("SEEN"),
        Term::Starred => is("FLAGGED"),
        Term::HasFile if !at.headers => numbers(file("")),
        Term::HasFile => [is("HEADER Content-Type"), vec![Key::Text("multipart/mixed".into())]].concat(),
        // (No server but Gmail sorts mail into these.)
        Term::Category(_) => none(),
        Term::In(w) => when(match w {
            Where::Inbox => at.role == Role::Inbox,
            Where::Sent => at.role == Role::Sent,
            Where::Drafts => at.role == Role::Drafts,
            Where::Spam => at.role == Role::Spam,
            Where::Trash => at.role == Role::Trash,
            Where::Anywhere => true,
        }),
        Term::Label(l) => when(same(l, at.name)),
        Term::Since(s) => is(format!("SINCE {}", day(*s, false))),
        Term::Until(s) => is(format!("BEFORE {}", day(*s, true))),
        Term::Larger(n) => is(format!("LARGER {n}")),
        Term::Smaller(n) => is(format!("SMALLER {n}")),
        Term::There(words) => match words.split_once(':') {
            Some(("list", l)) => [is("HEADER List-ID"), vec![Key::Text(l.into())]].concat(),
            Some(("rfc822msgid", i)) => [is("HEADER Message-ID"), vec![Key::Text(i.trim_matches(['<', '>']).into())]].concat(),
            _ => none(),
        },
    }
}

/// As Gmail reads a label: small or large, and a space or a line between.
fn same(a: &str, b: &str) -> bool {
    let flat = |s: &str| s.to_lowercase().replace([' ', '-', '/'], "-");
    flat(a) == flat(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(q: &str, name: &str, role: Role) -> String {
        let q = Query::read(q, &jiff::Zoned::now());
        question(&q, Asked { name, role, me: "sam@harbour.example", headers: true }, &|w| if w == "plan" { "3:4".into() } else { String::new() })
            .iter()
            .map(|k| match k {
                Key::Is(w) => w.clone(),
                Key::Text(t) => format!("{t:?}"),
            })
            .collect::<Vec<_>>()
            .join(" ")
            .replace("( ", "(")
            .replace(" )", ")")
    }

    #[test]
    fn as_the_server_reads_it() {
        let inbox = |q| asked(q, "INBOX", Role::Inbox);
        assert_eq!(inbox("boat from:mona"), "(TEXT \"boat\") (FROM \"mona\")");
        assert_eq!(inbox("a OR b OR c"), "(OR (TEXT \"a\") (OR (TEXT \"b\") (TEXT \"c\")))");
        assert_eq!(inbox("-to:mona"), "(NOT (OR (TO \"mona\") (OR (CC \"mona\") (BCC \"mona\"))))");
        assert_eq!(inbox("in:inbox is:unread from:me"), "(ALL) (UNSEEN) (FROM \"sam@harbour.example\")");
        assert_eq!(asked("in:inbox", "Sent", Role::Sent), "(NOT ALL)");
        assert_eq!(asked("label:clients-museum", "Clients/Museum", Role::Own), "(ALL)");
        assert_eq!(inbox("filename:plan OR filename:x"), "(OR (UID 3:4) (NOT ALL))");
        assert_eq!(inbox("after:2026/12/24 before:2026/12/26 larger:1k"), "(SINCE 24-Dec-2026) (BEFORE 26-Dec-2026) (LARGER 1024)");
        assert_eq!(inbox("rfc822msgid:<a@b> is:muted"), "(HEADER Message-ID \"a@b\") (NOT ALL)");
        assert_eq!(inbox(""), "ALL");
        let node = |q| Query::read(q, &jiff::Zoned::now()).node;
        assert!(everywhere(&node("a in:trash")) && !everywhere(&node("a -in:trash")) && !everywhere(&node("a")));
        assert_eq!(files(&node("-filename:a (b OR filename:c)"), true), ["a", "c"]);
        // Where a header can't tell which mails have a file, any file is
        // asked for too, and the rest of the question says where to look.
        assert_eq!((files(&node("from:x has:attachment"), true), files(&node("from:x has:attachment"), false)), (vec![], vec![String::new()]));
        assert!(narrows(&node("from:x has:attachment")) && narrows(&node("filename:a from:x")));
        assert!(!narrows(&node("-has:attachment from:x")));
    }

    #[test]
    fn a_moment_within_a_day() {
        let at = |s: &str| s.parse::<jiff::civil::DateTime>().unwrap().to_zoned(jiff::tz::TimeZone::system()).unwrap().timestamp().as_second();
        assert_eq!((day(at("2027-01-07T00:00"), true), day(at("2027-01-07T14:00"), true), day(at("2027-01-07T14:00"), false)), ("7-Jan-2027".into(), "8-Jan-2027".into(), "7-Jan-2027".into()));
    }
}
