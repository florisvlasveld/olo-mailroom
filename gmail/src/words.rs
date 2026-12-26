//! A question in the words of Gmail's search box.

use mailroom_engine::{
    model::Category,
    search::{Field, Node, Query, Term, Where},
};

pub fn gmail(q: &Query) -> String {
    let out = node(&q.node);
    // (The outermost brackets say nothing.)
    out.strip_prefix('(').and_then(|o| o.strip_suffix(')')).filter(|o| !o.contains(['(', ')'])).map(str::to_owned).unwrap_or(out)
}

fn node(n: &Node) -> String {
    let many = |n: &[Node]| n.iter().map(node).filter(|n| !n.is_empty()).collect::<Vec<_>>();
    match n {
        Node::All(n) => match many(n) {
            n if n.len() < 2 => n.concat(),
            n => format!("({})", n.join(" ")),
        },
        Node::Any(n) => match many(n) {
            n if n.len() < 2 => n.concat(),
            n => format!("{{{}}}", n.join(" ")),
        },
        Node::Not(n) => format!("-{}", node(n)),
        Node::Term(t) => term(t),
    }
}

fn term(t: &Term) -> String {
    let quoted = |s: &str| {
        let s = s.replace('"', " ");
        if s.is_empty() || s.contains(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '{' | '}' | ':' | '|')) || s.starts_with('-') || matches!(s.as_str(), "OR" | "AND" | "AROUND") {
            format!("\"{s}\"")
        } else {
            s
        }
    };
    match t {
        Term::Words(f, s) => {
            let name = match f {
                Field::Any => "",
                Field::From => "from:",
                // (Gmail's own "to" leaves out the other two.)
                Field::To => return format!("{{to:{0} cc:{0} bcc:{0}}}", quoted(s)),
                Field::Subject => "subject:",
                Field::File => "filename:",
            };
            format!("{name}{}", quoted(s))
        }
        Term::FromMe => "from:me".into(),
        Term::ToMe => "to:me".into(),
        Term::Label(l) => format!("label:{}", l.to_lowercase().replace([' ', '/', '&', '(', ')'], "-")),
        Term::In(w) => match w {
            Where::Inbox => "in:inbox",
            Where::Sent => "in:sent",
            Where::Drafts => "in:drafts",
            Where::Spam => "in:spam",
            Where::Trash => "in:trash",
            Where::Anywhere => "in:anywhere",
        }
        .into(),
        Term::Unread(true) => "is:unread".into(),
        Term::Unread(false) => "is:read".into(),
        Term::Starred => "is:starred".into(),
        Term::HasFile => "has:attachment".into(),
        Term::Category(c) => format!(
            "category:{}",
            match c {
                Category::Personal => "primary",
                Category::Social => "social",
                Category::Promotions => "promotions",
                Category::Updates => "updates",
                Category::Forums => "forums",
            }
        ),
        // In seconds: Gmail counts days in Pacific time.
        Term::Since(s) => format!("after:{s}"),
        Term::Until(s) => format!("before:{s}"),
        Term::Larger(n) => format!("larger:{n}"),
        Term::Smaller(n) => format!("smaller:{n}"),
        Term::There(s) => s.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_read_is_written_the_same() {
        let now = "2027-01-13T14:00[Europe/Amsterdam]".parse().unwrap();
        for (typed, sent) in [
            ("from:mona has:attachment cover", "from:mona has:attachment cover"),
            ("cover OR folder -in:trash", "{cover folder} -in:trash"),
            ("subject:(spring fair) \"two words\" is:muted", "((subject:spring subject:fair) \"two words\" is:muted)"),
            ("to:eva@example.com", "{to:eva@example.com cc:eva@example.com bcc:eva@example.com}"),
            ("label:Clients/Museum after:2026/12/24 larger:1M", "label:clients-museum after:1798066800 larger:1048576"),
            ("re: \"or", "\"re:\" or"),
            ("", ""),
        ] {
            assert_eq!(gmail(&Query::read(typed, &now)), sent);
        }
    }
}
