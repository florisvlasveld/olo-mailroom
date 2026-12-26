//! What a mail says about itself that doesn't fit: a name that belongs to
//! somebody with another address, and a mail that doesn't name the person it
//! came to. Neither proves anything, so the program only says what it sees.

use crate::{answer::is_mine, mail::Head, model::Address, provider::Alias};

/// Why a mail came without naming the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blind {
    /// It says so itself: only this one receiver sees that.
    Said,
    /// Nobody of those it names is the person.
    Unnamed,
}

/// The words of a name, in the order of the alphabet: “Visser, Mona” is
/// “Mona Visser”.
fn words(name: &str) -> Vec<String> {
    let mut all: Vec<String> = name.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect();
    all.sort();
    all
}

/// The part of an address that somebody has registered: of
/// `mona@mail.harbour.example` that is `harbour.example`.
fn site(email: &str) -> &str {
    let host = email.rsplit('@').next().unwrap_or(email);
    let parts: Vec<&str> = host.rsplit('.').collect();
    // (As in `co.uk` and `com.au`.)
    let shared = parts.len() > 2 && parts[0].len() == 2 && matches!(parts[1], "co" | "com" | "org" | "net" | "gov" | "ac" | "edu" | "or" | "ne");
    let has = if shared { 3 } else { 2 };
    let long: usize = parts.iter().take(has).map(|p| p.len() + 1).sum();
    &host[host.len().saturating_sub(long.saturating_sub(1))..]
}

/// The address in a name, if it holds one.
fn written(name: &str) -> Option<String> {
    let word = name.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '(' | ')' | '"' | '\'' | '[' | ']' | ',' | ';')).find(|w| {
        let mut half = w.split('@');
        matches!((half.next(), half.next(), half.next()), (Some(a), Some(b), None) if !a.is_empty() && b.contains('.') && !b.starts_with('.') && !b.ends_with('.'))
    })?;
    Some(word.to_lowercase())
}

/// Whom the name of a sender makes one think of, when the mail is of
/// somebody else: one of those the person wrote to, or the address that
/// stands in the name itself. `through`: a mailing list passed it on, and
/// those put the sender's address in the name.
pub fn other<'a>(from: &Address, through: bool, wrote_to: impl IntoIterator<Item = &'a Address>) -> Option<Address> {
    if let Some(a) = written(&from.name) {
        return (!through && site(&a) != site(&from.email)).then(|| Address { name: String::new(), email: a });
    }
    // (One word is no name: there are many Annas, and every shop is “Info”.)
    let name = words(&from.name);
    if name.len() < 2 {
        return None;
    }
    let mut same = wrote_to.into_iter().filter(|a| words(&a.name) == name).peekable();
    same.peek()?;
    // (Another address at the same place is that person's, or a colleague's
    // of the same name.)
    let all: Vec<&Address> = same.collect();
    all.iter().all(|a| site(&a.email) != site(&from.email)).then(|| all[0].clone())
}

/// Whether the person got a mail that doesn't name them, while it names
/// others. A mailing list does that with every mail.
pub fn blind(h: &Head, me: &[Alias]) -> Option<Blind> {
    let mine = |l: &[Address]| l.iter().any(|a| is_mine(&a.email, me));
    if h.through || h.list || is_mine(&h.from.email, me) || mine(&h.to) || mine(&h.cc) || h.to.is_empty() && h.cc.is_empty() {
        return None;
    }
    Some(if mine(&h.bcc) { Blind::Said } else { Blind::Unnamed })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(name: &str, email: &str) -> Address {
        Address { name: name.into(), email: email.into() }
    }

    #[test]
    fn a_name_that_belongs_to_another_address() {
        let known = [a("Mona Visser", "mona@harbour.example"), a("Info", "info@shop.example"), a("Karim Aziz", "karim@print.co.uk")];
        let of = |name: &str, email: &str| other(&a(name, email), false, &known).map(|a| a.email);
        assert_eq!(of("Mona Visser", "mona@elsewhere.example").as_deref(), Some("mona@harbour.example"));
        assert_eq!(of("VISSER, Mona", "x@elsewhere.example").as_deref(), Some("mona@harbour.example"));
        // At the same place it is no other.
        assert_eq!(of("Mona Visser", "m.visser@mail.harbour.example"), None);
        // One that ends alike isn't the same place.
        assert_eq!(of("Karim Aziz", "karim@other.co.uk").as_deref(), Some("karim@print.co.uk"));
        assert_eq!(of("Karim Aziz", "karim@post.print.co.uk"), None);
        assert_eq!(of("Mona Visser", "mona@notharbour.example").as_deref(), Some("mona@harbour.example"));
        // Too little of a name, or another one.
        assert_eq!(of("Info", "info@elsewhere.example"), None);
        assert_eq!(of("Mona Visser (Tickets)", "bot@elsewhere.example"), None);
        assert_eq!(of("", "mona@elsewhere.example"), None);
    }

    #[test]
    fn a_name_that_is_an_address() {
        let of = |name: &str, email: &str, through| other(&a(name, email), through, []).map(|a| a.email);
        assert_eq!(of("mona@harbour.example", "x@elsewhere.example", false).as_deref(), Some("mona@harbour.example"));
        assert_eq!(of("Mona (Mona@Harbour.example)", "x@elsewhere.example", false).as_deref(), Some("mona@harbour.example"));
        assert_eq!(of("mona@harbour.example", "mona@mail.harbour.example", false), None);
        assert_eq!(of("'mona@harbour.example' via Crew", "crew@elsewhere.example", true), None);
        assert_eq!(of("Mona @ Harbour", "x@elsewhere.example", false), None);
    }

    #[test]
    fn a_mail_that_does_not_name_me() {
        let me = [Alias { who: a("Sam", "sam@example.org"), ..Alias::default() }];
        let all = Head { from: a("Eva", "eva@example.com"), to: vec![a("Dirk", "dirk@x.example")], ..Head::default() };
        assert_eq!(blind(&all, &me), Some(Blind::Unnamed));
        assert_eq!(blind(&Head { bcc: vec![a("", "sam@example.org")], ..all.clone() }, &me), Some(Blind::Said));
        assert_eq!(blind(&Head { cc: vec![a("", "sam@example.org")], ..all.clone() }, &me), None);
        assert_eq!(blind(&Head { through: true, ..all.clone() }, &me), None);
        assert_eq!(blind(&Head { list: true, ..all.clone() }, &me), None);
        // To nobody that it names: there is nobody to answer beside the sender.
        assert_eq!(blind(&Head { to: Vec::new(), ..all.clone() }, &me), None);
        assert_eq!(blind(&Head { from: a("Sam", "sam@example.org"), ..all }, &me), None);
    }
}
