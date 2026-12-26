//! Whether a message answers a question in Gmail's words. Gmail finds whole
//! words, whatever their case.

use mailroom_engine::{
    mail::Mail,
    model::{Category, Role},
    search::{Field, Node, Term, Where},
    standin::Mailbox,
};

pub fn fits(b: &Mailbox, n: u64, node: &Node) -> bool {
    match node {
        Node::All(all) => all.iter().all(|x| fits(b, n, x)),
        Node::Any(any) => any.iter().any(|x| fits(b, n, x)),
        Node::Not(x) => !fits(b, n, x),
        Node::Term(t) => term(b, n, t),
    }
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect()
}

fn has(within: &str, what: &str) -> bool {
    let (w, what) = (words(within), words(what));
    what.is_empty() || w.windows(what.len()).any(|x| x == what)
}

fn term(b: &Mailbox, n: u64, t: &Term) -> bool {
    let k = &b.messages[&n];
    let role = |r: Role| b.places.iter().any(|p| p.role == r && k.places.contains(&p.id));
    let read = || Mail::read(&b.raw(n).unwrap_or_default(), false);
    let people = |m: &Mail| m.head.to.iter().chain(&m.head.cc).chain(&m.head.bcc).map(|a| format!("{} {}", a.name, a.email)).collect::<Vec<_>>().join(" ; ");
    match t {
        Term::Words(f, s) => {
            let m = read();
            let from = format!("{} {}", m.head.from.name, m.head.from.email);
            let files = m.files.iter().map(|f| f.name.clone()).collect::<Vec<_>>().join(" ; ");
            match f {
                Field::Any => [m.head.subject.as_str(), &from, &people(&m), &files, &m.words()].iter().any(|x| has(x, s)),
                Field::From => has(&from, s),
                Field::To => has(&people(&m), s),
                Field::Subject => has(&m.head.subject, s),
                Field::File => has(&files, s),
            }
        }
        Term::FromMe => read().head.from.email == b.address,
        Term::ToMe => has(&people(&read()), &b.address),
        Term::Label(l) => {
            let plain = |s: &str| s.to_lowercase().replace([' ', '/', '&', '(', ')'], "-");
            b.places.iter().any(|p| plain(&p.name) == plain(l) && k.places.contains(&p.id))
        }
        Term::In(w) => match w {
            Where::Inbox => role(Role::Inbox),
            Where::Sent => role(Role::Sent),
            Where::Drafts => role(Role::Drafts),
            Where::Spam => role(Role::Spam),
            Where::Trash => role(Role::Trash),
            Where::Anywhere => true,
        },
        Term::Unread(u) => k.unread == *u,
        Term::Starred => k.starred,
        Term::HasFile => !read().files.is_empty(),
        Term::Category(c) => role(Role::Category(*c)) || (*c == Category::Personal && role(Role::Inbox) && !k.places.iter().any(|p| p.starts_with("CATEGORY_"))),
        Term::Since(s) => k.at >= s * 1000,
        Term::Until(s) => k.at < s * 1000,
        Term::Larger(l) => k.size as u64 > *l,
        Term::Smaller(l) => (k.size as u64) < *l,
        Term::There(s) => match s.as_str() {
            // (Words that only Gmail knows: enough of them to try one.)
            "has:userlabels" => role(Role::Own),
            "has:nouserlabels" => !role(Role::Own),
            _ => false,
        },
    }
}
