//! Reading a message as it came: its headers, its text, its files.

use std::borrow::Cow;

use mail_parser::{AddressList, HeaderName, MessageParser, MessagePart, PartKind, html_to_text};

use crate::model::Address;

/// How much of a text is read for the index. (A mail with a log file as its
/// text has megabytes of it.)
const LONGEST: usize = 256 * 1024;
/// How many letters of its first words a message keeps.
const FIRST: usize = 220;
/// The header that stands for a file that stayed at the provider. Only a
/// message we put together ourselves has it.
pub const AWAY: &str = "X-Mailroom-Away";

/// What the headers say.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Head {
    pub from: Address,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub bcc: Vec<Address>,
    pub reply_to: Vec<Address>,
    pub subject: String,
    /// In seconds, as the sender's computer had it.
    pub date: Option<i64>,
    pub message_id: String,
    pub in_reply_to: String,
    /// The conversation before it, by their IDs, the oldest first.
    pub references: Vec<String>,
    /// It has an address to unsubscribe at.
    pub list: bool,
    /// A mailing list passed it on.
    pub through: bool,
    /// A program wrote it by itself, as an answer.
    pub auto: bool,
    /// Made to hold files.
    pub mixed: bool,
    /// The addresses that the servers on its way brought it to, as they
    /// wrote them on it: the one that it was sent to comes first.
    pub brought: Vec<String>,
}

/// A file that came with a message.
#[derive(Debug, Clone, PartialEq)]
pub struct File {
    pub name: String,
    pub kind: String,
    pub size: u64,
    pub at: At,
}

/// Where a file's contents are.
#[derive(Debug, Clone, PartialEq)]
pub enum At {
    /// In the message, at this part of it.
    Here(usize),
    /// At the provider, under this name.
    Away(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    Html(String),
    Text(String),
}

/// A picture in the text of a mail.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    /// What the text calls it.
    pub id: String,
    pub name: String,
    pub kind: String,
    pub at: At,
}

/// A message, read.
#[derive(Debug, Clone, PartialEq)]
pub struct Mail {
    pub head: Head,
    pub body: Body,
    pub files: Vec<File>,
    /// Pictures in the text.
    pub pictures: Vec<Picture>,
    /// It is an invitation, or an answer to one.
    pub invite: bool,
    /// The calendar part of it, for `invite::Invitation`.
    pub calendar: Option<String>,
    /// How to get off the mailing list that it came from.
    pub leave: Option<Leave>,
}

/// A way to get off a mailing list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leave {
    /// One question to this address does it (RFC 8058).
    Once(String),
    /// A page, where the person goes on.
    Page(String),
    /// A mail to send, as a `mailto:` link.
    Mail(String),
}

impl Leave {
    /// From the headers. The one question is only for a mail whose sender
    /// was checked: else anyone could have such a question asked.
    fn read(h: &mail_parser::Headers) -> Option<Leave> {
        let said = |name: &'static str| h.all(name).next().map(|v| String::from_utf8_lossy(v.raw_value()).chars().filter(|c| !c.is_whitespace()).collect::<String>());
        let all = said("List-Unsubscribe")?;
        let ways: Vec<&str> = match all.contains('<') {
            true => all.split('<').filter_map(|w| Some(w.split_once('>')?.0)).collect(),
            false => all.split(',').collect(),
        };
        let first = |begins: &str| ways.iter().find(|w| w.get(..begins.len()).is_some_and(|b| b.eq_ignore_ascii_case(begins))).map(|w| (*w).to_owned());
        let once = said("List-Unsubscribe-Post").is_some_and(|v| v.eq_ignore_ascii_case("List-Unsubscribe=One-Click"));
        // (The first one is of the server that took the mail in. Those below
        // it can be the sender's own, and `get` would give the last.)
        let checked = said("Authentication-Results").is_some_and(|v| v.to_ascii_lowercase().split(';').any(|p| p.starts_with("dkim=pass")));
        match first("https://") {
            Some(a) if once && checked => Some(Leave::Once(a)),
            Some(a) => Some(Leave::Page(a)),
            None => first("mailto:").map(Leave::Mail).or_else(|| first("http://").map(Leave::Page)),
        }
    }
}

/// Text without what would break a line of ours: line ends, signs that turn
/// the direction of writing, and signs that take no room.
pub fn line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{34f}' | '\u{ad}' | '\u{61c}' | '\u{180e}' => {}
            c if c.is_whitespace() || c.is_control() => {
                if !out.ends_with(' ') && !out.is_empty() {
                    out.push(' ');
                }
            }
            c => out.push(c),
        }
    }
    out.truncate(out.trim_end().len());
    out
}

fn addresses(list: Option<AddressList>) -> Vec<Address> {
    list.iter().flat_map(|l| l.mailboxes()).filter_map(|m| Some(Address::new(&line(m.name().unwrap_or("")), &line(m.address()?)))).filter(|a| !a.email.is_empty()).collect()
}

impl Head {
    pub fn read(raw: &[u8]) -> Head {
        MessageParser::new().parse_headers(raw).map(|m| head(&m)).unwrap_or_default()
    }
}

fn head(m: &mail_parser::Message) -> Head {
    let h = m.root_part().headers();
    let from = addresses(m.from()).into_iter().next().or_else(|| addresses(m.sender()).into_iter().next()).unwrap_or_default();
    let references = m.references().into_iter().flat_map(|l| l.iter()).map(str::to_owned).collect();
    let ids = |l: Option<mail_parser::TextList>| l.into_iter().flat_map(|l| l.iter()).last().unwrap_or("").to_owned();
    Head {
        from,
        to: addresses(m.to()),
        cc: addresses(m.cc()),
        bcc: addresses(m.bcc()),
        reply_to: addresses(m.reply_to()),
        subject: line(m.subject().unwrap_or("")),
        date: m.date().map(|d| d.to_timestamp()),
        message_id: m.message_id().unwrap_or("").to_owned(),
        in_reply_to: ids(m.in_reply_to()),
        references,
        list: h.contains(HeaderName::ListUnsubscribe),
        through: h.contains(HeaderName::ListId) || h.contains(HeaderName::ListPost),
        auto: h.get("Auto-Submitted").and_then(|v| std::str::from_utf8(v.raw_value()).ok()).is_some_and(|v| !v.trim().is_empty() && !v.trim().to_ascii_lowercase().starts_with("no")),
        mixed: m.is_content_type("multipart", "mixed"),
        // (Fastmail, Postfix, and most others. A server writes on top of what
        // is there, so the first of a name is that of the person's own.)
        brought: ["X-Delivered-To", "X-Original-To", "Delivered-To"]
            .into_iter()
            .filter_map(|n| h.iter().find(|x| x.name().as_str().eq_ignore_ascii_case(n)))
            .filter_map(|x| std::str::from_utf8(x.raw_value()).ok())
            .map(|v| v.trim().trim_matches(['<', '>']).to_lowercase())
            .filter(|v| v.contains('@'))
            .collect(),
    }
}

fn kind(p: &MessagePart) -> String {
    match p.content_type() {
        Some(t) => format!("{}/{}", t.ctype(), t.subtype().unwrap_or("octet-stream")).to_lowercase(),
        None => "text/plain".into(),
    }
}

fn away(p: &MessagePart) -> Option<(String, u64)> {
    let said = p.headers().get(AWAY)?;
    let (name, size) = std::str::from_utf8(said.raw_value()).ok()?.trim().rsplit_once(' ')?;
    Some((name.to_owned(), size.parse().ok()?))
}

/// A file's name, which never leads out of a folder.
fn name(p: &MessagePart, kind: &str) -> String {
    // (Many programs write it twice: with its foreign letters lost, for old
    // programs, and whole.)
    let whole = [p.content_disposition().map(|d| (d, "filename")), p.content_type().map(|t| (t, "name"))]
        .into_iter()
        .flatten()
        .flat_map(|(t, key)| t.attributes().filter(move |a| a.0.eq_ignore_ascii_case(key)))
        .map(|a| a.1)
        .find(|n| !n.is_ascii());
    let given = whole.or_else(|| p.attachment_name()).map(line).unwrap_or_default();
    let given: String = given.chars().map(|c| if matches!(c, '/' | '\\' | '\0') { '_' } else { c }).collect();
    let given = given.trim_start_matches('.').trim();
    if !given.is_empty() {
        return given.chars().take(200).collect();
    }
    if let Some(m) = p.nested() {
        let subject: String = m.subject().map(line).unwrap_or_default().chars().map(|c| if matches!(c, '/' | '\\' | '\0') { '_' } else { c }).take(120).collect();
        return format!("{}.eml", if subject.is_empty() { "Mail" } else { subject.trim_start_matches('.') });
    }
    let end = match kind {
        "image/jpeg" => "jpg",
        "text/calendar" => "ics",
        "text/plain" => "txt",
        k => k.split('/').next_back().filter(|e| e.len() < 6 && e.bytes().all(|b| b.is_ascii_alphanumeric())).unwrap_or("bin"),
    };
    format!("{}.{end}", if kind.starts_with("image/") { "Picture" } else { "File" })
}

impl Mail {
    /// `slim`: we put it together, and some of its files stayed away.
    pub fn read(raw: &[u8], slim: bool) -> Mail {
        let Some(m) = MessageParser::new().parse(raw) else {
            return Mail { head: Head::default(), body: Body::Text(String::from_utf8_lossy(raw).into_owned()), files: Vec::new(), pictures: Vec::new(), invite: false, calendar: None, leave: None };
        };
        let number = |p: &MessagePart| m.parts().position(|q| q.id() == p.id()).unwrap_or(usize::MAX);
        let at = |p: &MessagePart| match away(p).filter(|_| slim) {
            Some((name, _)) => At::Away(name),
            None => At::Here(number(p)),
        };
        // (Apple Mail cuts a text in pieces around each picture in it.)
        let shown: Vec<MessagePart> = m.html_body().collect();
        let html = shown.iter().any(|p| p.kind_is_html());
        let mut pictures = Vec::new();
        let names =
            |words: &str, p: &MessagePart| p.content_id().map(|i| i.trim_matches(['<', '>']).to_owned()).filter(|i| !i.is_empty() && (words.contains(i.as_str()) || words.contains(&escaped(i))));
        let body = if html || shown.iter().any(|p| !p.is_text()) {
            let mut out = String::new();
            let all: String = shown.iter().filter(|p| p.kind_is_html()).filter_map(|p| p.text()).collect();
            for p in &shown {
                match p.kind() {
                    PartKind::Html => out.push_str(&p.text().unwrap_or_default()),
                    PartKind::Text => out.push_str(&crate::clean::text(&p.text().unwrap_or_default(), flowed(p))),
                    // (Loose beside the text, and named in it: its place is
                    // there.)
                    _ if kind(p).starts_with("image/") && names(&all, p).is_some() => {
                        pictures.push(Picture { id: names(&all, p).unwrap_or_default(), name: name(p, &kind(p)), kind: kind(p), at: at(p) });
                    }
                    _ if kind(p).starts_with("image/") => {
                        let id = format!("part{}@mailroom", number(p));
                        out.push_str(&format!("<p><img src=\"cid:{id}\" style=\"max-width:100%\"></p>"));
                        pictures.push(Picture { id, name: name(p, &kind(p)), kind: kind(p), at: at(p) });
                    }
                    _ => {}
                }
            }
            Body::Html(out)
        } else {
            let texts: Vec<String> = shown.iter().filter_map(|p| Some(if flowed(p) { unfold(&p.text()?, flowed_apart(p)) } else { p.text()?.into_owned() })).collect();
            Body::Text(texts.join("\n"))
        };
        let words = match &body {
            Body::Html(h) => Cow::Borrowed(h.as_str()),
            Body::Text(_) => Cow::Borrowed(""),
        };
        let (mut files, mut invite, mut calendar) = (Vec::new(), false, None);
        for p in m.attachments().chain(m.parts().filter(|p| !p.is_attachment() && !p.is_multipart() && kind(p) == "text/calendar" && p.message().id() == m.root().id())) {
            let kind = kind(&p);
            if kind == "text/calendar" && p.content_type().is_some_and(|t| t.has_attribute("method")) {
                invite = true;
                calendar = calendar.or_else(|| Some(p.text()?.into_owned()));
                // (Most of them come twice: to be read by programs, and as
                // a file. The first has no name.)
                if p.attachment_name().is_none() {
                    continue;
                }
            }
            if let Some(id) = names(&words, &p) {
                // (It may be there already.)
                if !pictures.iter().any(|x| x.id == id) {
                    pictures.push(Picture { id, name: name(&p, &kind), kind: kind.clone(), at: at(&p) });
                }
                if kind.starts_with("image/") {
                    continue;
                }
            }
            // (The same text once more, for programs that show it another
            // way.)
            if kind == "text/x-amp-html" && p.attachment_name().is_none() || files.iter().any(|f: &File| f.at == at(&p)) {
                continue;
            }
            let size = away(&p).filter(|_| slim).map_or_else(|| p.decoded_len() as u64, |a| a.1);
            files.push(File { name: name(&p, &kind), kind, size, at: at(&p) });
        }
        Mail { head: head(&m), body, files, pictures, invite, calendar, leave: Leave::read(&m.root_part().headers()) }
    }

    /// All the text of it, for the index.
    pub fn words(&self) -> String {
        let mut t = match &self.body {
            Body::Html(h) => html_to_text(short(h, 4 * LONGEST)),
            Body::Text(t) => t.clone(),
        };
        t.truncate(t.floor_char_boundary(LONGEST));
        t
    }

    /// The first words, without what was quoted.
    pub fn first(&self) -> String {
        let text = match &self.body {
            Body::Html(h) => html_to_text(short(before_quote(h), LONGEST)),
            Body::Text(t) => own_lines(t),
        };
        let text = line(&text);
        let mut cut: String = text.chars().take(FIRST).collect();
        if cut.len() < text.len() {
            cut.truncate(cut.rfind(' ').unwrap_or(cut.len()));
        }
        cut
    }
}

/// The contents of a part of a message, and what it says it is.
pub fn part(raw: &[u8], n: usize) -> Option<(String, Vec<u8>)> {
    let m = MessageParser::new().parse(raw)?;
    let p = m.parts().nth(n)?;
    Some((kind(&p), p.decoded().into_owned()))
}

trait IsHtml {
    fn kind_is_html(&self) -> bool;
}

impl IsHtml for MessagePart<'_> {
    fn kind_is_html(&self) -> bool {
        matches!(self.kind(), PartKind::Html)
    }
}

fn short(s: &str, most: usize) -> &str {
    &s[..s.floor_char_boundary(most.min(s.len()))]
}

fn escaped(id: &str) -> String {
    id.replace('@', "%40")
}

fn flowed(p: &MessagePart) -> bool {
    p.content_type().and_then(|t| t.attribute("format")).is_some_and(|f| f.eq_ignore_ascii_case("flowed"))
}

fn flowed_apart(p: &MessagePart) -> bool {
    p.content_type().and_then(|t| t.attribute("delsp")).is_some_and(|f| f.eq_ignore_ascii_case("yes"))
}

/// Lines that belong together (RFC 3676): one that ends in a space goes on
/// in the next.
pub fn unfold(text: &str, delsp: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut open: Option<usize> = None;
    for l in text.lines() {
        let depth = l.bytes().take_while(|b| *b == b'>').count();
        let rest = &l[depth..];
        let rest = rest.strip_prefix(' ').unwrap_or(rest);
        if open != Some(depth) {
            if open.is_some() {
                out.push('\n');
            }
            for _ in 0..depth {
                out.push('>');
            }
            if depth > 0 {
                out.push(' ');
            }
        }
        let soft = rest.ends_with(' ') && rest != "-- ";
        out.push_str(if soft && delsp { &rest[..rest.len() - 1] } else { rest });
        open = soft.then_some(depth);
        if !soft {
            out.push('\n');
        }
    }
    out
}

/// Where the text that an answer quotes begins, in HTML: the marks of the
/// programs that most people use.
pub const QUOTES: [&str; 9] = [
    "class=\"gmail_quote",
    "id=\"divRplyFwdMsg\"",
    "id=\"appendonsend\"",
    "class=\"yahoo_quoted\"",
    "class=\"moz-cite-prefix\"",
    "id=\"isReplyContent\"",
    "class=\"protonmail_quote\"",
    "class=\"mailroom_quote\"",
    "<blockquote type=\"cite\"",
];

fn before_quote(html: &str) -> &str {
    let first = QUOTES.iter().filter_map(|q| html.find(q)).min();
    match first.map(|at| &html[..html[..at].rfind('<').unwrap_or(at)]) {
        // (A forwarded mail is all quote.)
        Some(own) if html_to_text(short(own, LONGEST)).trim().chars().count() > 1 => own,
        _ => html,
    }
}

fn own_lines(text: &str) -> String {
    let mut own: Vec<&str> = Vec::new();
    for l in text.lines() {
        if l.starts_with('>') {
            // "On Tuesday Mona wrote:" goes with what it quotes.
            while own.last().is_some_and(|l| l.trim().is_empty()) {
                own.pop();
            }
            if own.last().is_some_and(|l| l.trim_end().ends_with(':')) {
                own.pop();
            }
            break;
        }
        if l == "-- " {
            break;
        }
        own.push(l);
    }
    let own = own.join("\n");
    if own.trim().is_empty() { text.to_owned() } else { own }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RICH: &str = "From: \"Visser, Mona\" <Mona@Harbour.example>\r\nTo: Sam <sam@harbour.example>, eva@example.com\r\nCc: =?utf-8?q?Jo=C3=ABl?= <joel@example.com>\r\nSubject: Cover,\r\n second =?utf-8?q?r=C3=B3und?=\r\nDate: Thu, 7 Jan 2027 13:41:00 +0100\r\nMessage-ID: <a@x>\r\nIn-Reply-To: <b@x>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=m\r\n\r\n--m\r\nContent-Type: multipart/related; boundary=r\r\n\r\n--r\r\nContent-Type: multipart/alternative; boundary=a\r\n\r\n--a\r\nContent-Type: text/plain\r\n\r\nHi Sam\r\n--a\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<html><head><style>p{}</style></head><body><p>Hi Sam,</p><p>Both&nbsp;versions <img src=\"cid:one@x\"></p><div class=\"gmail_quote\">On Monday Sam wrote: older words</div></body></html>\r\n--a--\r\n--r\r\nContent-Type: image/png\r\nContent-ID: <one@x>\r\nContent-Transfer-Encoding: base64\r\n\r\nUE5H\r\n--r--\r\n--m\r\nContent-Type: application/pdf; name=\"../Cover A.pdf\"\r\nContent-Disposition: attachment; filename=\"../Cover A.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nUERG\r\n--m--\r\n";

    #[test]
    fn a_message_with_everything() {
        let m = Mail::read(RICH.as_bytes(), false);
        assert_eq!((m.head.from.short(), m.head.from.email.as_str()), ("Mona", "mona@harbour.example"));
        assert_eq!((m.head.subject.as_str(), m.head.cc[0].name.as_str(), m.head.to.len()), ("Cover, second róund", "Joël", 2));
        assert_eq!((m.head.message_id.as_str(), m.head.in_reply_to.as_str(), m.head.date), ("a@x", "b@x", Some(1799325660)));
        assert_eq!(m.first(), "Hi Sam, Both versions");
        assert!(m.words().contains("older words"));
        assert_eq!(m.files.iter().map(|f| (f.name.as_str(), f.size)).collect::<Vec<_>>(), [("_Cover A.pdf", 3)]);
        assert_eq!(m.pictures.len(), 1);
        let At::Here(n) = m.pictures[0].at else { panic!("{:?}", m.pictures) };
        assert_eq!(part(RICH.as_bytes(), n), Some(("image/png".into(), b"PNG".to_vec())));
        let At::Here(n) = m.files[0].at else { panic!() };
        assert_eq!(part(RICH.as_bytes(), n).unwrap().1, b"PDF");
        assert_eq!(Head::read(RICH.as_bytes()), m.head);
    }

    /// The servers of the person wrote theirs on top.
    #[test]
    fn where_it_was_brought() {
        let raw = "Delivered-To: sam@boat.example\r\nx-original-to: <Shop@Boat.example>\r\nReceived: from x\r\nX-Original-To: other@boat.example\r\nDelivered-To: mona@x.example\r\nTo: a@x.example\r\n\r\nHello";
        assert_eq!(Head::read(raw.as_bytes()).brought, ["shop@boat.example", "sam@boat.example"]);
        assert!(Head::read(b"To: sam@boat.example\r\n\r\nHello").brought.is_empty());
    }

    #[test]
    fn a_file_that_stayed_away() {
        let raw = "From: a@x.example\r\nContent-Type: multipart/mixed; boundary=m\r\n\r\n--m\r\n\r\nHello\r\n--m\r\nContent-Type: video/mp4\r\nContent-Disposition: attachment; filename=boat.mp4\r\nX-Mailroom-Away: 1.2 52428800\r\n\r\n\r\n--m--\r\n";
        let slim = Mail::read(raw.as_bytes(), true);
        assert_eq!(slim.files, [File { name: "boat.mp4".into(), kind: "video/mp4".into(), size: 52428800, at: At::Away("1.2".into()) }]);
        // Somebody else's mail can say what it wants.
        assert_eq!(Mail::read(raw.as_bytes(), false).files[0].at, At::Here(2));
    }

    #[test]
    fn an_invitation() {
        let raw = "From: a@x.example\r\nContent-Type: multipart/mixed; boundary=m\r\n\r\n--m\r\nContent-Type: multipart/alternative; boundary=a\r\n\r\n--a\r\n\r\nCome\r\n--a\r\nContent-Type: text/calendar; method=REQUEST\r\n\r\nBEGIN:VCALENDAR\r\n--a--\r\n--m\r\nContent-Type: application/ics; name=invite.ics\r\nContent-Disposition: attachment; filename=invite.ics\r\n\r\nBEGIN:VCALENDAR\r\n--m--\r\n";
        let m = Mail::read(raw.as_bytes(), false);
        assert!(m.invite);
        assert_eq!(m.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["invite.ics"]);
    }

    #[test]
    fn ways_off_a_list() {
        let of = |h: &str| Mail::read(format!("Authentication-Results: mx.google.com;\r\n dkim=pass header.i=@x.example;\r\n spf=pass\r\nFrom: a@x.example\r\n{h}\r\n\r\nHi").as_bytes(), false).leave;
        let ways = "List-Unsubscribe: <mailto:off@x.example?subject=off>,\r\n <https://x.example/off?\r\n u=1>";
        let page = "https://x.example/off?u=1".to_owned();
        assert_eq!(of(&format!("{ways}\r\nList-Unsubscribe-Post: List-Unsubscribe=One-Click")), Some(Leave::Once(page.clone())));
        assert_eq!(of(ways), Some(Leave::Page(page.clone())));
        assert_eq!(of("List-Unsubscribe: <mailto:off@x.example?subject=off>"), Some(Leave::Mail("mailto:off@x.example?subject=off".into())));
        assert_eq!(of("List-Unsubscribe: https://x.example/off?u=1"), Some(Leave::Page(page.clone())));
        assert_eq!(of("List-Unsubscribe: <javascript:alert(1)>, <file:///etc/passwd>"), None);
        assert_eq!(of("Subject: Hi"), None);
        // Nobody checked who sent it, or only the sender says so.
        for h in ["", "Authentication-Results: mx.google.com; dkim=fail\r\nAuthentication-Results: x.example; dkim=pass\r\n"] {
            let raw = format!("{h}From: a@x.example\r\n{ways}\r\nList-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n\r\nHi");
            assert_eq!(Mail::read(raw.as_bytes(), false).leave, Some(Leave::Page(page.clone())), "{h}");
        }
    }

    #[test]
    fn plain_text() {
        let raw = "From: a@x.example\r\nContent-Type: text/plain; format=flowed\r\n\r\nThis line goes \r\non here.\r\nNext\r\n\r\nOn Tuesday Mona wrote:\r\n> older \r\n> words\r\n>> oldest\r\n";
        let m = Mail::read(raw.as_bytes(), false);
        assert_eq!(m.body, Body::Text("This line goes on here.\nNext\n\nOn Tuesday Mona wrote:\n> older words\n>> oldest\n".into()));
        assert_eq!(m.first(), "This line goes on here. Next");
        // A name can't turn the direction of our own lines.
        assert_eq!(line("in\u{202e}voice\r\n\t exe "), "invoice exe");
        // Nothing at all is still a message.
        assert_eq!(Mail::read(b"", false).body, Body::Text(String::new()));
    }

    #[test]
    fn a_loose_picture_goes_where_the_text_names_it() {
        let mail = concat!(
            "From: a@example.org\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=x\r\n\r\n",
            "--x\r\nContent-Type: text/html\r\n\r\n<p>See <img src=\"cid:one@e\"> here.</p>\r\n",
            "--x\r\nContent-Type: image/png; name=one.png\r\nContent-ID: <one@e>\r\nContent-Disposition: inline\r\nContent-Transfer-Encoding: base64\r\n\r\niVBORw0KGgo=\r\n",
            "--x\r\nContent-Type: image/png; name=two.png\r\nContent-ID: <two@e>\r\nContent-Disposition: inline\r\nContent-Transfer-Encoding: base64\r\n\r\niVBORw0KGgo=\r\n",
            "--x--\r\n"
        );
        let m = Mail::read(mail.as_bytes(), false);
        let Body::Html(h) = &m.body else { panic!("{:?}", m.body) };
        // The first where it is named, once. The second below the text.
        assert_eq!(h.matches("<img").count(), 2, "{h}");
        assert_eq!(m.pictures.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["one.png", "two.png"]);
        assert!(m.pictures.iter().all(|p| h.contains(&format!("cid:{}", p.id))), "{:?} {h}", m.pictures);
        assert!(m.files.is_empty(), "{:?}", m.files);
    }
}
