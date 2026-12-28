//! A finished mail as the bytes that leave. It is written the way Gmail
//! writes its own: the text as words and as HTML, the pictures that stand
//! in it beside those, and the files around both.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use jiff::Zoned;

use crate::{mail::AWAY, model::Address};

/// Something that goes along: a file, or a picture in the text.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub name: String,
    pub kind: String,
    /// What the text calls a picture by. Empty for a file.
    pub cid: String,
    pub bytes: Vec<u8>,
    /// It isn't written, only that it is there and how large it is: for the
    /// copy.
    pub away: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct Outgoing<'a> {
    pub from: &'a Address,
    pub reply_to: Option<&'a Address>,
    pub to: &'a [Address],
    pub cc: &'a [Address],
    pub bcc: &'a [Address],
    pub subject: &'a str,
    pub html: &'a str,
    pub text: &'a str,
    /// An answer to an invitation, as iCalendar has it. Empty: it is none.
    pub calendar: &'a str,
    pub parts: &'a [Part],
    /// The IDs, without their brackets.
    pub id: &'a str,
    pub in_reply_to: &'a str,
    pub references: &'a [String],
    pub at: &'a Zoned,
}

/// An ID that no other message has, at the sender's domain.
pub fn new_id(from: &str) -> String {
    let domain = from.rsplit_once('@').map(|d| d.1).filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))).unwrap_or("mailroom.invalid");
    format!("{}@{domain}", chance())
}

/// Letters and digits that come once.
pub fn chance() -> String {
    use std::hash::{BuildHasher as _, Hasher as _};
    let one = || {
        let mut h = std::hash::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
        h.write_u32(std::process::id());
        h.finish()
    };
    format!("{:016x}{:016x}", one(), one())
}

/// An ID as a header may have it: nothing in it that ends the header or
/// begins another.
fn is_id(id: &str) -> bool {
    !id.is_empty() && id.len() < 900 && id.chars().all(|c| !c.is_control() && !matches!(c, '<' | '>' | ' '))
}

/// Without what would end the header it goes into.
fn one_line(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_owned()
}

/// Words for a header: as they are in ASCII, else encoded (RFC 2047).
fn words(s: &str) -> String {
    let s = one_line(s);
    // ("=?" would be read as the beginning of encoded words.)
    if s.is_ascii() && !s.contains("=?") && s.len() < 900 {
        return folded(&s);
    }
    let (mut out, mut piece) = (Vec::new(), String::new());
    let encoded = |p: &str| format!("=?utf-8?B?{}?=", STANDARD.encode(p));
    for c in s.chars() {
        if piece.len() + c.len_utf8() > 42 {
            out.push(encoded(&piece));
            piece.clear();
        }
        piece.push(c);
    }
    out.push(encoded(&piece));
    out.join("\r\n ")
}

/// Long lines go on in the next, at a space.
fn folded(s: &str) -> String {
    let (mut out, mut wide) = (String::new(), 0);
    for (i, w) in s.split(' ').enumerate() {
        if i > 0 {
            if wide + w.len() > 66 && !w.is_empty() {
                out.push_str("\r\n ");
                wide = 0;
            } else {
                out.push(' ');
            }
        }
        out.push_str(w);
        wide += w.len() + 1;
    }
    out
}

fn person(a: &Address) -> String {
    let (name, email) = (one_line(&a.name), one_line(&a.email));
    if name.is_empty() {
        return email;
    }
    if !name.is_ascii() || name.contains("=?") {
        return format!("{} <{email}>", words(&name));
    }
    if name.chars().all(|c| c.is_ascii_alphanumeric() || " !#$%&'*+-/=?^_`{|}~".contains(c)) {
        return format!("{name} <{email}>");
    }
    format!("\"{}\" <{email}>", name.replace('\\', "\\\\").replace('"', "\\\""))
}

fn people(all: &[Address]) -> String {
    all.iter().map(person).collect::<Vec<_>>().join(",\r\n ")
}

/// Text in lines of at most 76, with every other sign as `=XX`.
fn quoted_printable(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    for (n, line) in text.split('\n').enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if n > 0 {
            out.push_str("\r\n");
        }
        let mut wide = 0;
        for (i, b) in line.bytes().enumerate() {
            let last = i + 1 == line.len();
            // (A dot at the beginning of a line, and "From ", mean something
            // to some programs on the way.)
            let plain = match b {
                b'.' | b'F' if wide == 0 => false,
                b' ' | b'\t' => !last,
                b'=' => false,
                33..=126 => true,
                _ => false,
            };
            if wide + if plain { 1 } else { 3 } > 75 {
                out.push_str("=\r\n");
                wide = 0;
            }
            if plain {
                out.push(b as char);
                wide += 1;
            } else {
                out.push_str(&format!("={b:02X}"));
                wide += 3;
            }
        }
    }
    out
}

/// A name in a header: in ASCII, or as RFC 2231 has it. Some programs know
/// only the first, so both are there.
fn named(key: &str, name: &str) -> String {
    let name: String = one_line(name).chars().map(|c| if matches!(c, '"' | '\\' | '/') { '_' } else { c }).collect();
    let plain: String = name.chars().map(|c| if c.is_ascii() { c } else { '_' }).collect();
    let mut out = format!("; {key}=\"{plain}\"");
    if plain != name {
        let coded: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        out.push_str(&format!(";\r\n {key}*=utf-8''{coded}"));
    }
    out
}

/// One part, or several with a line between them.
enum Tree {
    One(String, Vec<u8>),
    Many(&'static str, Vec<Tree>),
}

impl Tree {
    fn write(self, out: &mut Vec<u8>) {
        match self {
            Tree::One(head, body) => {
                out.extend_from_slice(head.as_bytes());
                out.extend_from_slice(b"\r\n\r\n");
                out.extend_from_slice(&body);
            }
            Tree::Many(kind, parts) => {
                let line = format!("mailroom-{}", &chance()[..24]);
                out.extend_from_slice(format!("Content-Type: multipart/{kind}; boundary=\"{line}\"\r\n\r\n").as_bytes());
                for p in parts {
                    out.extend_from_slice(format!("--{line}\r\n").as_bytes());
                    p.write(out);
                    out.extend_from_slice(b"\r\n");
                }
                out.extend_from_slice(format!("--{line}--\r\n").as_bytes());
            }
        }
    }
}

fn is_kind(kind: &str) -> bool {
    let part = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b));
    kind.split_once('/').is_some_and(|(a, b)| part(a) && part(b) && a != "multipart")
}

fn attached(p: &Part) -> Tree {
    let kind = if is_kind(&p.kind) { p.kind.as_str() } else { "application/octet-stream" };
    let mut head = format!("Content-Type: {kind}{}\r\nContent-Transfer-Encoding: base64\r\n", named("name", &p.name));
    if is_id(&p.cid) {
        head.push_str(&format!("Content-ID: <{}>\r\nContent-Disposition: inline{}", p.cid, named("filename", &p.name)));
    } else {
        head.push_str(&format!("Content-Disposition: attachment{}", named("filename", &p.name)));
    }
    if let Some(size) = p.away {
        head.push_str(&format!("\r\n{AWAY}: 0 {size}"));
    }
    Tree::One(head, lines(&p.bytes))
}

/// Bytes in lines of base64.
fn lines(bytes: &[u8]) -> Vec<u8> {
    let coded = STANDARD.encode(bytes).into_bytes();
    let mut out = Vec::with_capacity(coded.len() + coded.len() / 38);
    for l in coded.chunks(76) {
        out.extend_from_slice(l);
        out.extend_from_slice(b"\r\n");
    }
    out
}

/// The whole mail. Bcc is in it: Gmail reads there who gets it, and takes it
/// out before it leaves.
pub fn message(o: &Outgoing) -> Vec<u8> {
    let mut out = String::new();
    let mut header = |name: &str, value: &str| {
        if !value.is_empty() {
            out.push_str(&format!("{name}: {value}\r\n"));
        }
    };
    header("Date", &o.at.strftime("%a, %d %b %Y %H:%M:%S %z").to_string());
    header("From", &person(o.from));
    header("Reply-To", &o.reply_to.map(person).unwrap_or_default());
    header("To", &people(o.to));
    header("Cc", &people(o.cc));
    header("Bcc", &people(o.bcc));
    header("Subject", &if o.subject.is_empty() { String::new() } else { words(o.subject) });
    let id = |id: &str| if is_id(id) { format!("<{id}>") } else { String::new() };
    header("Message-ID", &id(o.id));
    header("In-Reply-To", &id(o.in_reply_to));
    // (The first says which conversation it is, and the last ones what it
    // answers. In a long one those between can go.)
    let some: Vec<&String> = o.references.iter().filter(|r| is_id(r)).collect();
    let kept = if some.len() > 30 { [&some[..1], &some[some.len() - 29..]].concat() } else { some };
    header("References", &kept.into_iter().map(|r| format!("<{r}>")).collect::<Vec<_>>().join("\r\n "));
    header("MIME-Version", "1.0");
    let text = |kind: &str, s: &str| Tree::One(format!("Content-Type: text/{kind}; charset=\"utf-8\"\r\nContent-Transfer-Encoding: quoted-printable"), quoted_printable(s).into_bytes());
    let mut forms = vec![text("plain", o.text), text("html", o.html)];
    if !o.calendar.is_empty() {
        // (Programs look for it as another form of the same mail.)
        forms.push(Tree::One("Content-Type: text/calendar; charset=\"utf-8\"; method=REPLY\r\nContent-Transfer-Encoding: base64".into(), lines(o.calendar.as_bytes())));
    }
    let mut tree = Tree::Many("alternative", forms);
    for (kind, picture) in [("related", true), ("mixed", false)] {
        let some: Vec<Tree> = o.parts.iter().filter(|p| is_id(&p.cid) == picture).map(attached).collect();
        if !some.is_empty() {
            tree = Tree::Many(kind, std::iter::once(tree).chain(some).collect());
        }
    }
    let mut out = out.into_bytes();
    tree.write(&mut out);
    out
}

/// A mail with this header gone, and `new` before all others.
pub fn without(raw: &[u8], header: &str, new: &str) -> Vec<u8> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").map_or(raw.len(), |e| e + 2);
    let (mut out, mut drop) = (new.as_bytes().to_vec(), false);
    for l in raw[..end].split_inclusive(|b| *b == b'\n') {
        if !l.starts_with(b" ") && !l.starts_with(b"\t") {
            drop = l.len() > header.len() && l[header.len()] == b':' && l[..header.len()].eq_ignore_ascii_case(header.as_bytes());
        }
        if !drop {
            out.extend_from_slice(l);
        }
    }
    out.extend_from_slice(&raw[end..]);
    out
}

/// Everyone the finished mail goes to, as its own headers have it.
pub fn recipients(raw: &[u8]) -> std::collections::BTreeSet<String> {
    let h = crate::mail::Head::read(raw);
    h.to.into_iter().chain(h.cc).chain(h.bcc).map(|a| a.email).collect()
}

/// What a file is, by the end of its name.
pub fn kind_of(name: &str) -> &'static str {
    let end = name.rsplit_once('.').map(|e| e.1.to_ascii_lowercase()).unwrap_or_default();
    match end.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "svg" => "image/svg+xml",
        "txt" | "md" | "log" => "text/plain",
        "csv" => "text/csv",
        "htm" | "html" => "text/html",
        "ics" => "text/calendar",
        "vcf" => "text/vcard",
        "zip" => "application/zip",
        "gz" => "application/gzip",
        "json" => "application/json",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "odt" => "application/vnd.oasis.opendocument.text",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "rtf" => "application/rtf",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "eml" => "message/rfc822",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::{Body, Mail};

    fn at() -> Zoned {
        "2027-01-13T14:05:00+01:00[Europe/Amsterdam]".parse().unwrap()
    }

    fn a(name: &str, email: &str) -> Address {
        Address { name: name.into(), email: email.into() }
    }

    fn plain<'a>(from: &'a Address, to: &'a [Address], at: &'a Zoned) -> Outgoing<'a> {
        Outgoing { from, reply_to: None, to, cc: &[], bcc: &[], subject: "Boat", html: "<p>Hi</p>", text: "Hi", calendar: "", parts: &[], id: "x1@example.com", in_reply_to: "", references: &[], at }
    }

    #[test]
    fn a_mail_reads_back_as_it_was_written() {
        let (from, now) = (a("Sam Éxample", "sam@example.com"), at());
        let to = [a("Visser, Mona", "mona@example.net"), a("", "eva@example.net"), a("Zoë \"Z\" Ångström, met een heel lange naam erbij", "zoe@example.net")];
        let (cc, bcc) = ([a("Joost", "joost@example.org")], [a("", "dad@example.org")]);
        let subject = "Voorstel: €100 voor de böot, en nog veel meer woorden zodat de regel lang genoeg wordt om te vouwen";
        let long = format!("Dag Mona,\n\n.punt\nFrom hier\n{} = gelijk \nregel met spatie \n", "lange regel ".repeat(30));
        let html = format!("<p>Dag Mona, <b>café</b> {}</p><img src=\"cid:p1@mailroom\">", "x".repeat(300));
        let parts = [
            Part { name: "Omslag.png".into(), kind: "image/png".into(), cid: "p1@mailroom".into(), bytes: vec![1, 2, 3], away: None },
            Part { name: "Één “plan”.pdf".into(), kind: "application/pdf".into(), cid: String::new(), bytes: (0..=255).cycle().take(5000).collect(), away: None },
        ];
        let refs = ["a@b".to_owned(), "c@d".to_owned()];
        let raw = message(&Outgoing { cc: &cc, bcc: &bcc, subject, html: &html, text: &long, parts: &parts, in_reply_to: "c@d", references: &refs, ..plain(&from, &to, &now) });
        assert!(raw.split(|b| *b == b'\n').all(|l| l.len() <= 200), "no line is too long for the way");
        assert!(raw.is_ascii());
        let m = Mail::read(&raw, false);
        assert_eq!(m.head.from, from);
        assert_eq!((m.head.to.as_slice(), m.head.cc.as_slice(), m.head.bcc.as_slice()), (&[to[0].clone(), to[1].clone(), Address::new(&to[2].name, &to[2].email)][..], &cc[..], &bcc[..]));
        assert_eq!((m.head.subject.as_str(), m.head.message_id.as_str(), m.head.in_reply_to.as_str()), (subject, "x1@example.com", "c@d"));
        assert_eq!(m.head.references, refs);
        assert_eq!(m.head.date, Some(now.timestamp().as_second()));
        assert_eq!(m.body, Body::Html(html));
        assert_eq!(m.pictures.len(), 1);
        assert_eq!(m.files.iter().map(|f| (f.name.as_str(), f.size)).collect::<Vec<_>>(), [("Één “plan”.pdf", 5000)]);
        assert_eq!(recipients(&raw), ["dad@example.org", "eva@example.net", "joost@example.org", "mona@example.net", "zoe@example.net"].map(str::to_owned).into());
        // The words are there too, for who reads no HTML.
        let text = String::from_utf8(crate::mail::part(&raw, 3).unwrap().1).unwrap();
        assert_eq!(text.replace("\r\n", "\n").trim_end(), long.trim_end());
    }

    /// Encoded words may stand for a name and never for an address (RFC 2047),
    /// which goes as it is (RFC 6532).
    #[test]
    fn an_address_with_an_accent_stays_that_address() {
        let (from, now) = (a("", "sam@example.com"), at());
        let to = [a("Zoë", "zoë@example.net")];
        let raw = message(&plain(&from, &to, &now));
        assert!(String::from_utf8(raw.clone()).unwrap().contains("\r\nTo: =?utf-8?B?Wm/Dqw==?= <zoë@example.net>\r\n"));
        assert_eq!(Mail::read(&raw, false).head.to, to);
    }

    #[test]
    fn nothing_that_was_typed_becomes_a_header() {
        let (from, now) = (a("Sam\r\nBcc: spy@example.org", "sam@example.com"), at());
        let to = [a("Mona\nBcc: spy@example.org", "mona@example.net\r\nBcc: spy@example.org")];
        let raw = message(&Outgoing { subject: "Hi\r\nBcc: spy@example.org", in_reply_to: "x>\r\nBcc: spy@example.org", ..plain(&from, &to, &now) });
        let text = String::from_utf8(raw.clone()).unwrap();
        let headers = text.split("\r\n\r\n").next().unwrap();
        assert!(!headers.lines().any(|l| l.to_ascii_lowercase().starts_with("bcc")), "{headers}");
        assert!(!headers.contains("In-Reply-To"));
        assert!(!recipients(&raw).contains("spy@example.org"));
    }

    #[test]
    fn a_mail_without_files_is_words_and_html() {
        let (from, now) = (a("", "sam@example.com"), at());
        let raw = String::from_utf8(message(&plain(&from, &[a("", "eva@example.net")], &now))).unwrap();
        assert!(raw.starts_with("Date: Wed, 13 Jan 2027 14:05:00 +0100\r\nFrom: sam@example.com\r\nTo: eva@example.net\r\nSubject: Boat\r\nMessage-ID: <x1@example.com>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/alternative;"), "{raw}");
        assert!(!raw.contains("multipart/mixed") && !raw.contains("multipart/related") && !raw.contains("Bcc"));
        assert_ne!(new_id("sam@example.com"), new_id("sam@example.com"));
        assert!(new_id("sam@example.com").ends_with("@example.com") && new_id("a b").ends_with(".invalid"));
    }
}
