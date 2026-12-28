//! What a mail begins as: an answer to another, one that is passed on, or a
//! draft that another program began. And what may be wrong with it just
//! before it goes.

use std::collections::BTreeSet;

use lol_html::{RewriteStrSettings, element, rewrite_str};

use crate::{
    clean,
    list::bare,
    mail::{At, Body, Head, Mail},
    model::Address,
    post::{Answers, Piece},
    provider::Alias,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    Sender,
    All,
    Forward,
}

/// Programs that write "Re:" in other languages, too.
fn has_mark(subject: &str, marks: &[&str]) -> bool {
    subject.trim().split_once(':').is_some_and(|(b, _)| marks.contains(&b.split('[').next().unwrap_or(b).trim().to_lowercase().as_str()))
}

/// Whether a subject says that the mail was passed on, or that it is an
/// answer, in what programs write before it.
pub fn passed(subject: &str) -> Option<bool> {
    if has_mark(subject, &["fwd", "fw", "wg", "doorst", "tr", "rv", "enc", "vb", "i", "转发", "轉寄", "轉發", "転送", "전달"]) {
        Some(true)
    } else {
        has_mark(subject, ANSWERS).then_some(false)
    }
}

const ANSWERS: &[&str] = &["re", "aw", "antw", "sv", "vs", "res", "odp", "ynt", "回复", "回覆", "答复"];

pub fn subject(how: How, subject: &str) -> String {
    let s = subject.trim();
    match how {
        How::Forward if passed(s) == Some(true) => s.into(),
        How::Forward if s.is_empty() => "Fwd:".into(),
        // (It isn't an answer any more.)
        How::Forward => format!("Fwd: {}", crate::list::bare(s)),
        _ if passed(s) == Some(false) => s.into(),
        _ => format!("Re: {s}").trim_end().into(),
    }
}

pub(crate) fn is_mine(email: &str, me: &[Alias]) -> bool {
    me.iter().any(|a| a.who.email == email)
}

/// Whether it stands for all addresses of a domain: `*@example.com`.
pub fn is_whole(a: &Alias) -> bool {
    a.who.email.starts_with("*@")
}

/// Whether an address for a whole domain stands for this one too.
pub fn covers(whole: &Alias, email: &str) -> bool {
    is_whole(whole) && !email.starts_with('*') && email.strip_suffix(&whole.who.email[1..]).is_some_and(|who| !who.is_empty() && !who.contains('@'))
}

/// The address that this mail is about, where only one for a whole domain
/// covers it: it was brought there, or the person wrote it from there
/// (`mine`). Another address of the domain in To can be a colleague's, so
/// that alone says nothing.
pub fn also(h: &Head, mine: bool, all: &[Alias]) -> Option<Alias> {
    let from = std::slice::from_ref(&h.from.email);
    let who = if mine { from } else { &h.brought };
    let (email, whole) = who.iter().find_map(|e| Some((e, all.iter().find(|a| covers(a, e))?)))?;
    let name = if whole.who.name.is_empty() { usual(all).map_or("", |a| &a.who.name) } else { &whole.who.name };
    (!is_mine(email, all)).then(|| Alias { who: Address::new(name, email), usual: false, ..whole.clone() })
}

/// The person's own addresses, as far as this mail is about them.
pub fn me(h: &Head, mine: bool, all: &[Alias]) -> Vec<Alias> {
    all.iter().filter(|a| !is_whole(a)).cloned().chain(also(h, mine, all)).collect()
}

/// Adds people that aren't in any of the lists yet.
fn add(to: &mut Vec<Address>, who: &[Address], not: &[Address]) {
    for a in who {
        if !to.iter().chain(not).any(|x| x.email == a.email) {
            to.push(a.clone());
        }
    }
}

/// Who gets it: To and Cc.
pub fn people(how: How, h: &Head, me: &[Alias]) -> (Vec<Address>, Vec<Address>) {
    if how == How::Forward {
        return Default::default();
    }
    let others = |l: &[Address]| l.iter().filter(|a| !is_mine(&a.email, me)).cloned().collect::<Vec<_>>();
    let (mut to, mut cc) = (Vec::new(), Vec::new());
    let mine = is_mine(&h.from.email, me);
    if mine {
        // (Going on after one's own mail: to the same people.)
        add(&mut to, &others(&h.to), &[]);
    } else {
        let back = if h.reply_to.is_empty() { std::slice::from_ref(&h.from) } else { &h.reply_to };
        add(&mut to, back, &[]);
    }
    if how == How::All {
        add(&mut to, &others(&h.to), &[]);
        let was = to.clone();
        add(&mut cc, &others(&h.cc), &was);
    }
    if to.is_empty() {
        // (A mail to oneself, or one with hidden receivers.)
        to = if cc.is_empty() { vec![h.from.clone()] } else { std::mem::take(&mut cc) };
    }
    (to, cc)
}

/// Those who got the mail as well and don't get the answer.
pub fn left_out(h: &Head, me: &[Alias], gets: &BTreeSet<String>) -> Vec<Address> {
    let (mut to, cc) = people(How::All, h, me);
    let was = to.clone();
    add(&mut to, &cc, &was);
    to.into_iter().filter(|a| !gets.contains(&a.email)).collect()
}

/// The address that the mail came to, or the usual one.
pub fn from<'a>(h: &Head, me: &'a [Alias]) -> Option<&'a Alias> {
    let got = std::iter::once(&h.from).chain(&h.to).chain(&h.cc).chain(&h.bcc);
    got.filter_map(|a| me.iter().find(|m| m.who.email == a.email)).next().or_else(|| usual(me))
}

pub fn usual(me: &[Alias]) -> Option<&Alias> {
    me.iter().find(|a| a.usual).or(me.iter().find(|a| !is_whole(a)))
}

pub fn answers(h: &Head, thread: &str, message: &str) -> Answers {
    let mut references = if h.references.is_empty() && !h.in_reply_to.is_empty() { vec![h.in_reply_to.clone()] } else { h.references.clone() };
    // (A long conversation keeps its first and its last ones.)
    if references.len() > 40 {
        references.drain(1..references.len() - 39);
    }
    Answers { thread: thread.into(), message: message.into(), id: h.message_id.clone(), references, subject: h.subject.clone() }
}

/// What stands above the original: one line for an answer, and a few with
/// their names for one that is passed on.
pub enum Above<'a> {
    /// Before the address, the address, and after it.
    Answer(&'a str, &'a Address, &'a str),
    Forward(&'a str, &'a [(String, String)]),
}

fn person(a: &Address) -> String {
    let link = format!("&lt;<a href=\"mailto:{0}\">{0}</a>&gt;", clean::escape(&a.email));
    if a.name.is_empty() { link } else { format!("{} {link}", clean::escape(&a.name)) }
}

/// The original below an answer, with the names that Gmail gives its own,
/// so that programs fold it.
pub fn quote(m: &Mail, above: &Above) -> Piece {
    let (inner, words) = match &m.body {
        Body::Html(h) => (clean::along(h, "mr-quote"), m.words()),
        Body::Text(t) => (clean::text(t, false), t.clone()),
    };
    let words = words.trim_end();
    match above {
        Above::Answer(before, who, after) => {
            let mut text = format!("{before}{}{after}\n\n", if who.name.is_empty() { format!("<{}>", who.email) } else { format!("{} <{}>", who.name, who.email) });
            for l in words.lines() {
                // (One sign more, without a blank between them: "flowed" text
                // has it so.)
                text += if l.starts_with('>') || l.is_empty() { ">" } else { "> " };
                text += l;
                text.push('\n');
            }
            let said = format!("{}{}{}", clean::escape(before), person(who), clean::escape(after));
            let style = "margin:0 0 0 .8ex;border-left:1px solid #ccc;padding-left:1ex";
            Piece {
                html: format!("<div class=\"gmail_quote\"><div dir=\"auto\" class=\"gmail_attr\">{said}<br></div><blockquote class=\"gmail_quote\" style=\"{style}\">{inner}</blockquote></div>"),
                text,
            }
        }
        Above::Forward(title, lines) => {
            let line = format!("---------- {title} ---------");
            let (mut html, mut text) = (format!("<div class=\"gmail_quote\"><div dir=\"auto\" class=\"gmail_attr\">{}<br>", clean::escape(&line)), format!("{line}\n"));
            for (name, said) in lines.iter().filter(|l| !l.1.is_empty()) {
                html += &format!("{}: {}<br>", clean::escape(name), clean::escape(said));
                text += &format!("{name}: {said}\n");
            }
            html += &format!("</div><br>{inner}</div>");
            Piece { html, text: format!("{text}\n{words}\n") }
        }
    }
}

/// What goes along with the original: the pictures in its text, and for one
/// that is passed on its files.
pub fn with(how: How, m: &Mail) -> Vec<(String, String, String, At)> {
    let html = if let Body::Html(h) = &m.body { h.as_str() } else { "" };
    let mut out: Vec<_> = m.pictures.iter().filter(|p| html.contains(p.id.as_str())).map(|p| (p.name.clone(), p.kind.clone(), p.id.clone(), p.at.clone())).collect();
    if how == How::Forward {
        out.extend(m.files.iter().filter(|f| !out.iter().any(|o| o.3 == f.at)).map(|f| (f.name.clone(), f.kind.clone(), String::new(), f.at.clone())).collect::<Vec<_>>());
    }
    out
}

/// The text of a draft that another program began, apart from the original
/// below it.
pub fn apart(html: &str) -> (String, String) {
    const HERE: &str = "\u{1}olo-quote\u{1}";
    let found = std::cell::Cell::new(false);
    let marked = rewrite_str(
        html,
        RewriteStrSettings::new().append_element_content_handler(element!(".gmail_quote, .gmail_quote_container, blockquote[type=cite], #divRplyFwdMsg, #appendonsend", |e| {
            if !found.replace(true) {
                e.before(HERE, lol_html::html_content::ContentType::Html);
            }
            Ok(())
        })),
    );
    match marked.ok().as_deref().and_then(|m| m.split_once(HERE)) {
        Some((own, quote)) => (own.trim().into(), clean::along(quote, "mr-quote")),
        None => (html.into(), String::new()),
    }
}

/// Mail at one of these is no organisation's.
const FOR_ANYONE: [&str; 26] = [
    "gmail.com",
    "googlemail.com",
    "outlook.com",
    "hotmail.com",
    "live.com",
    "msn.com",
    "yahoo.com",
    "icloud.com",
    "me.com",
    "mac.com",
    "aol.com",
    "gmx.net",
    "gmx.de",
    "gmx.com",
    "web.de",
    "t-online.de",
    "proton.me",
    "protonmail.com",
    "fastmail.com",
    "hey.com",
    "mail.com",
    "zoho.com",
    "ziggo.nl",
    "kpnmail.nl",
    "hetnet.nl",
    "orange.fr",
];

/// Whether someone is outside the organisation of whoever writes. No where
/// there is none.
pub fn outside(who: &Address, from: &Address) -> bool {
    let (a, b) = (who.domain(), from.domain());
    let part = |x: &str, y: &str| x == y || x.ends_with(&format!(".{y}"));
    !b.is_empty() && !a.is_empty() && !FOR_ANYONE.contains(&b) && !part(a, b) && !part(b, a)
}

/// Something that may be wrong with a mail that is about to go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Doubt {
    /// Its text says that a file goes along, and none does. The word it
    /// uses.
    File(String),
    Subject,
    /// A blank of a template that nobody filled in.
    Blank(String),
    /// An address nobody wrote to before, and the one it looks like.
    Alike(String, String),
}

/// Words that promise a file.
const FILES: [&str; 26] = [
    "attached",
    "attachment",
    "attachments",
    "attaching",
    "enclosed",
    "bijlage",
    "bijlagen",
    "bijgevoegd",
    "bijgevoegde",
    "bijgesloten",
    "bijgaand",
    "bijgaande",
    "toegevoegd",
    "anhang",
    "anhänge",
    "angehängt",
    "angehängte",
    "anbei",
    "beigefügt",
    "ci-joint",
    "ci-jointe",
    "ci-joints",
    "pièce jointe",
    "adjunto",
    "adjunta",
    "allegato",
];

pub fn promises_file(text: &str) -> Option<String> {
    let low = text.to_lowercase();
    let whole = |at: usize, len: usize| {
        let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric() && c != '-');
        edge(low[..at].chars().next_back()) && edge(low[at + len..].chars().next())
    };
    FILES.iter().filter_map(|w| Some((low.match_indices(w).find(|(at, _)| whole(*at, w.len()))?.0, *w))).min().map(|f| f.1.to_owned())
}

/// The blanks in a text: "[name]".
pub fn blanks(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(from) = text[at..].find('[').map(|i| at + i) {
        let rest = &text[from + 1..];
        let end = rest.find([']', '[', '\n']).filter(|e| rest[*e..].starts_with(']'));
        match end {
            Some(e) if e > 0 && e <= 60 && rest.chars().next().is_some_and(char::is_alphabetic) => {
                out.push((from, &text[from..from + e + 2]));
                at = from + e + 2;
            }
            _ => at = from + 1,
        }
    }
    out
}

/// How many signs differ, when it is no more than `most`. (Two that changed
/// places count as one.)
fn differ(a: &str, b: &str, most: usize) -> Option<usize> {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > most {
        return None;
    }
    let mut rows = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            rows[i][j] = if i == 0 || j == 0 {
                i + j
            } else {
                let mut n = (rows[i - 1][j] + 1).min(rows[i][j - 1] + 1).min(rows[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]));
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    n = n.min(rows[i - 2][j - 2] + 1);
                }
                n
            };
        }
    }
    Some(rows[a.len()][b.len()]).filter(|n| *n <= most)
}

/// The address that a new one looks like: another domain that reads the
/// same, or a slip in a name at the same one.
pub fn alike<'a>(new: &str, known: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let (name, domain) = new.split_once('@')?;
    known
        .filter(|k| *k != new)
        .filter_map(|k| {
            let (n, d) = k.split_once('@')?;
            let far = if d == domain {
                // (Anna and Anne are two people: a slip is only seen in
                // longer names.)
                if name.len() < 7 { None } else { differ(name, n, 1) }
            } else if FOR_ANYONE.contains(&d) && FOR_ANYONE.contains(&domain) {
                None
            } else {
                differ(domain, d, if d.len() > 9 { 2 } else { 1 }).filter(|_| n == name || !FOR_ANYONE.contains(&domain))
            }?;
            Some((n != name, far, k))
        })
        .min()
        .map(|k| k.2)
}

/// Whether two subjects are of one conversation.
pub fn same_subject(a: &str, b: &str) -> bool {
    bare(a) == bare(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::Picture;

    fn a(email: &str) -> Address {
        Address::new("", email)
    }

    fn me() -> Vec<Alias> {
        let one = |e: &str, usual| Alias { who: a(e), reply_to: None, signature: String::new(), usual };
        vec![one("sam@harbour.example", true), one("info@harbour.example", false)]
    }

    fn head(from: &str, to: &[&str], cc: &[&str]) -> Head {
        let all = |l: &[&str]| l.iter().map(|e| a(e)).collect();
        Head { from: a(from), to: all(to), cc: all(cc), message_id: "3@x".into(), references: vec!["1@x".into(), "2@x".into()], subject: "Cover".into(), ..Head::default() }
    }

    /// All addresses of a domain are the person's to write from, and most of
    /// them can be other people's.
    #[test]
    fn a_whole_domain() {
        let mut all = me();
        all[0].who.name = "Sam".into();
        all.push(Alias { who: a("*@harbour.example"), signature: "Harbour".into(), ..Alias::default() });
        let at = |to: &str, brought: &[&str]| Head { brought: brought.iter().map(|b| b.to_string()).collect(), ..head("mona@x.example", &[to, "eva@harbour.example"], &[]) };
        let h = at("shop@harbour.example", &["shop@harbour.example"]);
        let new = also(&h, false, &all).unwrap();
        assert_eq!((new.who.name.as_str(), new.who.email.as_str(), new.signature.as_str(), new.usual), ("Sam", "shop@harbour.example", "Harbour", false));
        assert_eq!(people(How::All, &h, &me_of(&h, false, &all)).0, [a("mona@x.example"), a("eva@harbour.example")]);
        // One that has a name of its own needs nothing.
        assert_eq!(also(&at("info@harbour.example", &["info@harbour.example"]), false, &all), None);
        // Nobody says that it is theirs.
        for h in [at("shop@harbour.example", &[]), at("shop@harbour.example", &["shop@x.example"]), at("shop@harbour.example", &["shop@old.harbour.example"])] {
            assert_eq!(also(&h, false, &all), None, "{h:?}");
            assert_eq!(from(&h, &me_of(&h, false, &all)).unwrap().who.email, "sam@harbour.example");
        }
        // What the person wrote from there goes on to the same people. What
        // a colleague wrote is answered.
        let h = head("shop@harbour.example", &["mona@x.example"], &[]);
        assert_eq!(people(How::Sender, &h, &me_of(&h, true, &all)).0, [a("mona@x.example")]);
        assert_eq!(people(How::Sender, &h, &me_of(&h, false, &all)).0, [a("shop@harbour.example")]);
        assert_eq!(usual(&all[2..]), None);
    }

    fn me_of(h: &Head, mine: bool, all: &[Alias]) -> Vec<Alias> {
        super::me(h, mine, all)
    }

    #[test]
    fn who_gets_an_answer() {
        let h = head("mona@x.example", &["info@harbour.example", "eva@x.example"], &["karim@x.example", "sam@harbour.example", "mona@x.example"]);
        assert_eq!(people(How::Sender, &h, &me()), (vec![a("mona@x.example")], vec![]));
        let (to, cc) = people(How::All, &h, &me());
        assert_eq!((to, cc), (vec![a("mona@x.example"), a("eva@x.example")], vec![a("karim@x.example")]));
        assert_eq!(left_out(&h, &me(), &BTreeSet::from(["mona@x.example".into()])), [a("eva@x.example"), a("karim@x.example")]);
        assert_eq!(from(&h, &me()).unwrap().who, a("info@harbour.example"));
        // After one's own mail it goes to the same people again.
        let own = head("sam@harbour.example", &["mona@x.example"], &["eva@x.example"]);
        assert_eq!(people(How::Sender, &own, &me()).0, [a("mona@x.example")]);
        assert_eq!(people(How::All, &own, &me()).1, [a("eva@x.example")]);
        // A list says where answers go.
        let list = Head { reply_to: vec![a("club@lists.example")], ..h };
        assert_eq!(people(How::Sender, &list, &me()).0, [a("club@lists.example")]);
        assert_eq!(people(How::Sender, &head("sam@harbour.example", &["sam@harbour.example"], &[]), &me()).0, [a("sam@harbour.example")]);
        assert_eq!(people(How::Forward, &own, &me()), (vec![], vec![]));
    }

    #[test]
    fn subjects_and_the_conversation() {
        for (how, was, is) in [
            (How::Sender, "Cover", "Re: Cover"),
            (How::All, "RE: Cover", "RE: Cover"),
            (How::Sender, "Antw: Cover", "Antw: Cover"),
            (How::Sender, "Fwd: Cover", "Re: Fwd: Cover"),
            (How::Forward, "Re: Cover", "Fwd: Cover"),
            (How::Forward, "", "Fwd:"),
            (How::Forward, "Fwd: Cover", "Fwd: Cover"),
            (How::Sender, "", "Re:"),
        ] {
            assert_eq!(subject(how, was), is);
        }
        let of = answers(&head("mona@x.example", &[], &[]), "t1", "m1");
        assert_eq!((of.id.as_str(), of.references.len(), of.thread.as_str()), ("3@x", 2, "t1"));
        let long = Head { references: (0..90).map(|n| n.to_string()).collect(), ..Head::default() };
        let kept = answers(&long, "", "").references;
        assert_eq!((kept.len(), kept[0].as_str(), kept[39].as_str()), (40, "0", "89"));
    }

    #[test]
    fn the_original_goes_along() {
        let html = "<html><head><style>p{margin:0} @media (max-width:600px){.b, body .c{color:red}} body{background:#eee}</style></head><body bgcolor=\"#eeeeee\"><p class=b onclick=\"x()\">Hi <img src=\"cid:one@x\"><img src=\"https://x.example/a.png\"><script>x</script></p></div></body></html>";
        let m = Mail {
            head: head("mona@x.example", &[], &[]),
            body: Body::Html(html.into()),
            files: Vec::new(),
            pictures: ["one@x", "two@x"].map(|id| Picture { id: id.into(), name: "Sail.png".into(), kind: "image/png".into(), at: At::Here(2) }).into(),
            invite: false,
            calendar: None,
            leave: None,
        };
        let who = Address::new("Mona <V>", "mona@x.example");
        let q = quote(&m, &Above::Answer("On Thursday, ", &who, " wrote:"));
        assert!(q.html.contains("On Thursday, Mona &lt;V&gt; &lt;<a href=\"mailto:mona@x.example\">"), "{}", q.html);
        assert!(
            q.html.contains("cid:one@x")
                && q.html.contains("https://x.example/a.png")
                && !q.html.contains("script")
                && !q.html.contains("onclick")
                && !q.html.contains("<body")
                && !q.html.contains("olo-"),
            "{}",
            q.html
        );
        assert!(q.html.contains(".mr-quote p{") && q.html.contains(".mr-quote .b,.mr-quote .c{") && q.html.contains(".mr-quote{"), "{}", q.html);
        assert!(q.text.starts_with("On Thursday, Mona <V> <mona@x.example> wrote:\n\n> Hi"), "{}", q.text);
        let along = with(How::Sender, &m);
        assert_eq!(along.iter().map(|a| (a.0.as_str(), a.1.as_str(), a.2.as_str())).collect::<Vec<_>>(), [("Sail.png", "image/png", "one@x")]);
        let f = quote(&m, &Above::Forward("Forwarded message", &[("From".into(), "Mona".into()), ("Cc".into(), String::new())]));
        assert!(f.html.contains("From: Mona<br>") && !f.html.contains("Cc") && f.text.contains("From: Mona\n\nHi"), "{}\n{}", f.html, f.text);
        // And back, when another program began it.
        let (own, rest) = apart(&format!("<div dir=\"ltr\">My words</div><br>{}", q.html));
        assert_eq!(own, "<div dir=\"ltr\">My words</div><br>");
        assert!(rest.contains("cid:one@x") && rest.contains("gmail_attr"));
        assert_eq!(apart("<p>All mine</p>"), ("<p>All mine</p>".into(), String::new()));
    }

    #[test]
    fn what_may_be_wrong() {
        for (text, word) in [
            ("The proof is attached.", Some("attached")),
            ("Zie de bijlage", Some("bijlage")),
            ("Anbei der Plan, im Anhang", Some("anbei")),
            ("We became attachedly fond", None),
            ("un-attached", None),
        ] {
            assert_eq!(promises_file(text).as_deref(), word, "{text}");
        }
        assert_eq!(blanks("Dear [name], see [1] and [the date] [] [a\nb]").iter().map(|b| b.1).collect::<Vec<_>>(), ["[name]", "[the date]"]);
        let known = ["mona@harbour.example", "karim.aziz@harbour.example", "anna@museum.example", "joost@gmail.com"];
        let like = |s: &str| alike(s, known.iter().copied());
        assert_eq!(like("mona@harbuor.example"), Some("mona@harbour.example"));
        assert_eq!(like("karim.azis@harbour.example"), Some("karim.aziz@harbour.example"));
        assert_eq!(like("anne@museum.example"), None);
        assert_eq!(like("joost@hotmail.com"), None);
        assert_eq!(like("someone@else.test"), None);
    }

    #[test]
    fn who_is_outside() {
        let out = |who: &str, from: &str| outside(&a(who), &a(from));
        assert!(out("anna@museum.example", "sam@harbour.example"));
        assert!(!out("eva@harbour.example", "sam@harbour.example") && !out("eva@print.harbour.example", "sam@harbour.example"));
        assert!(!out("eva@x.example", "sam@gmail.com"));
    }
}
