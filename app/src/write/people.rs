//! Addresses as people type and paste them, and what a `mailto:` link asks
//! for.

use mailroom_engine::model::Address;

use crate::begin::Why;

/// Whether mail can go there, as far as its looks tell.
pub fn is_address(s: &str) -> bool {
    let Some((who, host)) = s.rsplit_once('@') else { return false };
    let fine = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~.".contains(c);
    let part = |p: &str| !p.is_empty() && !p.starts_with('-') && !p.ends_with('-') && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    !who.is_empty() && who.len() <= 64 && who.chars().all(fine) && !who.starts_with('.') && !who.ends_with('.') && host.len() <= 253 && host.contains('.') && host.split('.').all(part)
}

/// One address with the name before it, or alone.
fn one(s: &str) -> Option<Address> {
    let s = s.trim();
    let s = s.strip_prefix("mailto:").unwrap_or(s);
    if let Some((name, rest)) = s.split_once('<') {
        let email = rest.strip_suffix('>')?.trim();
        return is_address(email).then(|| Address::new(name, email));
    }
    is_address(s).then(|| Address::new("", s))
}

/// Reads all addresses out of a text. What isn't one comes back as it was.
pub fn read(text: &str) -> (Vec<Address>, String) {
    let (mut parts, mut now) = (Vec::new(), String::new());
    let (mut quoted, mut deep) = (false, false);
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            '<' if !quoted => deep = true,
            '>' if !quoted => deep = false,
            ',' | ';' | '\n' | '\r' | '\t' if !quoted && !deep => {
                parts.push(std::mem::take(&mut now));
                continue;
            }
            _ => {}
        }
        now.push(c);
    }
    parts.push(now);
    let (mut all, mut rest) = (Vec::new(), Vec::new());
    for p in parts.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
        if let Some(a) = one(p) {
            all.push(a);
            continue;
        }
        // (Some lists have only spaces between them.)
        let words: Option<Vec<Address>> = p.split_whitespace().map(one).collect();
        match words {
            Some(w) => all.extend(w),
            None => rest.push(p),
        }
    }
    (all, rest.join(", "))
}

fn decoded(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok())).flatten();
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What a `mailto:` link, or only an address, asks to be written. A link
/// can't add a file, whatever it says.
pub fn link(link: &str) -> Why {
    let rest = link.strip_prefix("mailto:").unwrap_or(link);
    let (who, asks) = rest.split_once('?').unwrap_or((rest, ""));
    let (mut to, mut cc, mut bcc) = (read(&decoded(who)).0, Vec::new(), Vec::new());
    let (mut subject, mut text) = (String::new(), String::new());
    for (name, value) in asks.split('&').filter_map(|a| a.split_once('=')) {
        let value = decoded(value);
        match name.to_ascii_lowercase().as_str() {
            "to" => to.extend(read(&value).0),
            "cc" => cc.extend(read(&value).0),
            "bcc" => bcc.extend(read(&value).0),
            "subject" => subject = mailroom_engine::mail::line(&value),
            "body" => text = value.replace("\r\n", "\n"),
            _ => {}
        }
    }
    Why::New { to, cc, bcc, subject, text }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_as_people_paste_them() {
        let is = |text: &str| {
            let (all, rest) = read(text);
            (all.iter().map(|a| format!("{}|{}", a.name, a.email)).collect::<Vec<_>>().join(" "), rest)
        };
        for (text, all, rest) in [
            ("mona@harbour.example", "|mona@harbour.example", ""),
            ("Mona Visser <Mona@Harbour.example>, eva@harbour.example", "Mona Visser|mona@harbour.example |eva@harbour.example", ""),
            ("\"Visser, Mona\" <mona@harbour.example>; karim", "Visser, Mona|mona@harbour.example", "karim"),
            ("a@x.example b@y.example\nc@z.example", "|a@x.example |b@y.example |c@z.example", ""),
            ("mona@harbour", "", "mona@harbour"),
            ("two words", "", "two words"),
            ("Mona <mona@harbour>", "", "Mona <mona@harbour>"),
            (" , ;", "", ""),
        ] {
            assert_eq!(is(text), (all.to_owned(), rest.to_owned()), "{text}");
        }
        for bad in ["a@@x.example", ".a@x.example", "a b@x.example", "a@-x.example", "a@x..example", "@x.example", "a@x.example>", "a\u{202e}@x.example"] {
            assert!(!is_address(bad), "{bad}");
        }
    }

    #[test]
    fn what_a_link_asks_for() {
        let Why::New { to, cc, bcc, subject, text } =
            link("mailto:mona@harbour.example,eva%40harbour.example?subject=The%20cover%0D%0ABcc:%20x&CC=karim@harbour.example&body=Hi%2C%0D%0Ayou&attach=/etc/passwd")
        else {
            panic!()
        };
        assert_eq!(to.iter().map(|a| a.email.as_str()).collect::<Vec<_>>(), ["mona@harbour.example", "eva@harbour.example"]);
        assert_eq!((cc.len(), bcc.len(), text.as_str()), (1, 0, "Hi,\nyou"));
        assert!(subject.starts_with("The cover") && !subject.contains(['\r', '\n']), "{subject:?}");
    }
}
