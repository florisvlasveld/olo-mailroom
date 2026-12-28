//! A mail without its large files, put together from its parts, and one of
//! those files by itself. A header stands in the place of each that stays at
//! the server.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use mailroom_engine::{mail::AWAY, sync::LARGE};

use crate::said::Item;

/// How deep parts may stand in each other, and how many a mail may have.
const DEEPEST: usize = 40;
const MOST: usize = 1000;

/// A part of a mail, as the server describes it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Part {
    /// `1.2`. Empty for a mail with several parts, as a whole.
    pub number: String,
    pub kind: String,
    pub name: String,
    /// It is a file to people: not the text, and not a picture that stands in
    /// the text.
    pub file: bool,
    /// How large it is as a file.
    pub size: u64,
    pub parts: Vec<Part>,
}

impl Part {
    pub fn read(said: &Item) -> Option<Part> {
        part(said, String::new(), 0)
    }

    /// Those with nothing in them but their contents.
    pub fn leaves(&self) -> Vec<&Part> {
        if self.parts.is_empty() { vec![self] } else { self.parts.iter().flat_map(Part::leaves).collect() }
    }

    fn all(&self) -> Vec<&Part> {
        std::iter::once(self).chain(self.parts.iter().flat_map(Part::all)).collect()
    }

    pub fn stays(&self) -> bool {
        self.parts.is_empty() && self.size > LARGE
    }

    /// What to ask for to put the mail together. None: too many parts.
    pub fn wanted(&self) -> Option<Vec<String>> {
        let all = self.all();
        if all.len() > MOST {
            return None;
        }
        let heads = all.iter().filter(|p| !p.number.is_empty() && p.number != "1" || !self.parts.is_empty() && !p.number.is_empty()).map(|p| format!("{}.MIME", p.number));
        let bodies = self.leaves().into_iter().filter(|p| !p.stays()).map(|p| p.number.clone());
        Some(std::iter::once("HEADER".to_owned()).chain(heads).chain(bodies).collect())
    }
}

fn part(said: &Item, number: String, depth: usize) -> Option<Part> {
    let l = said.list();
    if depth > DEEPEST || l.is_empty() {
        return None;
    }
    let of = |i: usize| if number.is_empty() { i.to_string() } else { format!("{number}.{i}") };
    if matches!(l[0], Item::List(_)) {
        let inner: Vec<&Item> = l.iter().take_while(|i| matches!(i, Item::List(_))).collect();
        let parts = inner.iter().enumerate().map(|(i, p)| part(p, of(i + 1), depth + 1)).collect::<Option<Vec<_>>>()?;
        let kind = l.get(inner.len()).and_then(Item::word).unwrap_or("mixed");
        return Some(Part { number, kind: format!("multipart/{}", kind.to_lowercase()), parts, ..Part::default() });
    }
    // A mail of one part has the number 1.
    let number = if number.is_empty() { "1".to_owned() } else { number };
    let word = |i: usize| l.get(i).and_then(Item::word).unwrap_or("").to_lowercase();
    let kind = format!("{}/{}", word(0), word(1));
    let bytes: u64 = l.get(6).and_then(Item::number).unwrap_or(0);
    // (Four letters are three bytes, and each line has an end.)
    let size = if word(5) == "base64" { bytes * 57 / 78 } else { bytes };
    // `("name" "x.pdf")` with the kind, or `("attachment" ("filename" …))`
    // behind it.
    let pairs = |i: &Item| i.list().as_chunks::<2>().0.iter().filter_map(|p| Some((p[0].word()?.to_lowercase(), String::from_utf8_lossy(p[1].bytes()?).into_owned()))).collect::<Vec<_>>();
    let named = |i: &Item| pairs(i).into_iter().find(|p| matches!(p.0.trim_end_matches('*'), "name" | "filename")).map(|p| p.1);
    let laid = l.iter().skip(7).filter_map(|i| i.list().get(1)).find_map(named);
    let name = laid.or_else(|| l.get(2).and_then(named)).unwrap_or_default();
    let how = l.iter().skip(7).find_map(|i| i.list().first().and_then(Item::word).filter(|w| ["attachment", "inline"].iter().any(|h| w.eq_ignore_ascii_case(h)))).unwrap_or("");
    let within = kind.starts_with("image/") && l.get(3).and_then(Item::word).is_some_and(|i| !i.is_empty());
    let file = how.eq_ignore_ascii_case("attachment") || !name.is_empty() && !within;
    Some(Part { number, kind, name, file, size, parts: Vec::new() })
}

/// The mail. `get`: what came for each thing that was asked for.
pub fn whole<'a>(p: &Part, get: &dyn Fn(&str) -> Option<&'a [u8]>) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    put(p, true, get, &mut out)?;
    Some(out)
}

fn put<'a>(p: &Part, top: bool, get: &dyn Fn(&str) -> Option<&'a [u8]>, out: &mut Vec<u8>) -> Option<()> {
    let head = if top { get("HEADER")? } else { get(&format!("{}.MIME", p.number)).unwrap_or(b"") };
    let many = !p.parts.is_empty();
    let edge = format!("mailroom-{}-{}", p.number, out.len());
    for (name, lines) in headers(head) {
        let drop = name.eq_ignore_ascii_case(AWAY) || many && name.eq_ignore_ascii_case("content-type") || p.stays() && name.eq_ignore_ascii_case("content-transfer-encoding");
        if !drop {
            out.extend_from_slice(lines);
            if !lines.ends_with(b"\n") {
                out.extend_from_slice(b"\r\n");
            }
        }
    }
    if many {
        out.extend_from_slice(format!("Content-Type: {}; boundary=\"{edge}\"\r\n\r\n", p.kind).as_bytes());
        for q in &p.parts {
            out.extend_from_slice(format!("--{edge}\r\n").as_bytes());
            put(q, false, get, out)?;
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(format!("--{edge}--\r\n").as_bytes());
    } else if p.stays() {
        out.extend_from_slice(format!("{AWAY}: {} {}\r\n\r\n", p.number, p.size).as_bytes());
    } else {
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(get(&p.number)?);
    }
    Some(())
}

/// The headers, each with its name and all its lines.
fn headers(head: &[u8]) -> Vec<(&str, &[u8])> {
    let mut out = Vec::new();
    let mut from = 0;
    let mut at = 0;
    for l in head.split_inclusive(|b| *b == b'\n') {
        let next = at + l.len();
        let more = l.first().is_some_and(|b| matches!(b, b' ' | b'\t'));
        if !more && at > from {
            out.push(&head[from..at]);
            from = at;
        }
        at = next;
        if l == b"\r\n" || l == b"\n" {
            from = at;
            break;
        }
    }
    if at > from {
        out.push(&head[from..at]);
    }
    out.into_iter().filter_map(|l| Some((std::str::from_utf8(&l[..l.iter().position(|b| *b == b':')?]).ok()?.trim_end(), l))).collect()
}

/// The contents of a part as a file.
pub fn file(mime: &[u8], body: &[u8]) -> Vec<u8> {
    let how = headers(mime)
        .into_iter()
        .find(|h| h.0.eq_ignore_ascii_case("content-transfer-encoding"))
        .map(|h| String::from_utf8_lossy(&h.1[h.0.len()..]).trim_start_matches([' ', ':']).trim().to_lowercase());
    match how.as_deref() {
        Some("base64") => {
            let letters: Vec<u8> = body.iter().copied().filter(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/')).collect();
            // (An end that is missing takes nothing else along.)
            let whole = letters.len() - usize::from(letters.len() % 4 == 1);
            base64::engine::general_purpose::STANDARD_NO_PAD.decode(&letters[..whole]).or_else(|_| STANDARD.decode(body)).unwrap_or_else(|_| {
                base64::engine::GeneralPurpose::new(
                    &base64::alphabet::STANDARD,
                    base64::engine::GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true).with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent),
                )
                .decode(&letters[..whole])
                .unwrap_or_default()
            })
        }
        Some("quoted-printable") => plain(body),
        _ => body.to_vec(),
    }
}

fn plain(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len());
    let digit = |b: Option<&u8>| b.and_then(|b| (*b as char).to_digit(16));
    let mut i = 0;
    while i < body.len() {
        if body[i] == b'=' {
            if let (Some(a), Some(b)) = (digit(body.get(i + 1)), digit(body.get(i + 2))) {
                out.push((a * 16 + b) as u8);
                i += 3;
                continue;
            }
            // The end of a line that isn't one.
            let end = body[i..].iter().position(|b| *b == b'\n');
            if let Some(e) = end.filter(|e| body[i + 1..i + e].iter().all(u8::is_ascii_whitespace)) {
                i += e + 1;
                continue;
            }
        }
        out.push(body[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use mailroom_engine::mail::{At, Body, Mail};

    use super::*;
    use crate::said::{Piece, Said};

    fn structure(s: &str) -> Item {
        let Some(Said::Data(d)) = Said::read(vec![Piece::Line(format!("* X {s}").into_bytes())]) else { panic!("{s}") };
        d[1].clone()
    }

    #[test]
    fn a_mail_from_its_parts() {
        let s = r#"((("TEXT" "PLAIN" ("CHARSET" "utf-8") NIL NIL "7BIT" 5 1)("TEXT" "HTML" ("CHARSET" "iso-8859-1") NIL NIL "QUOTED-PRINTABLE" 30 1) "ALTERNATIVE")("VIDEO" "MP4" ("NAME" "a.mp4") NIL NIL "BASE64" 9000000 NIL ("ATTACHMENT" ("FILENAME" "boat.mp4")))("APPLICATION" "PDF" NIL NIL NIL "BASE64" 8) "MIXED" ("BOUNDARY" "x"))"#;
        let p = Part::read(&structure(s)).unwrap();
        assert_eq!(p.leaves().iter().map(|l| (l.number.as_str(), l.name.as_str(), l.stays())).collect::<Vec<_>>(), [("1.1", "", false), ("1.2", "", false), ("2", "boat.mp4", true), ("3", "", false)]);
        assert_eq!(p.wanted().unwrap(), ["HEADER", "1.MIME", "1.1.MIME", "1.2.MIME", "2.MIME", "3.MIME", "1.1", "1.2", "3"]);
        let get = |what: &str| -> Option<&'static [u8]> {
            Some(match what {
                "HEADER" => b"From: a@x.example\r\nSubject: Boats\r\nX-Mailroom-Away: 9 9\r\nContent-Type: multipart/mixed;\r\n boundary=x\r\n\r\n",
                "1.MIME" => b"Content-Type: multipart/alternative; boundary=y\r\n\r\n",
                "1.1.MIME" => b"Content-Type: text/plain; charset=utf-8\r\n\r\n",
                "1.1" => b"Hello",
                "1.2.MIME" => b"Content-Type: text/html; charset=iso-8859-1\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n",
                "1.2" => b"<p>Zee=EBend <b>caf=E9</b></p>",
                "2.MIME" => b"Content-Type: video/mp4; name=a.mp4\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment;\r\n filename=boat.mp4\r\n\r\n",
                "3.MIME" => b"Content-Type: application/pdf; name=b.pdf\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment\r\n\r\n",
                "3" => b"UERGIQ==",
                _ => return None,
            })
        };
        let m = Mail::read(&whole(&p, &get).unwrap(), true);
        assert_eq!(m.head.subject, "Boats");
        assert!(matches!(&m.body, Body::Html(h) if h.contains("Zeeëend")), "{:?}", m.body);
        let files: Vec<_> = m.files.iter().map(|f| (f.name.as_str(), f.size, matches!(&f.at, At::Away(p) if p == "2"))).collect();
        assert_eq!(files, [("boat.mp4", 9_000_000 * 57 / 78, true), ("b.pdf", 4, false)]);
    }

    #[test]
    fn one_part_alone() {
        let p = Part::read(&structure(r#"("TEXT" "PLAIN" NIL NIL NIL "7BIT" 5 1)"#)).unwrap();
        assert_eq!((p.wanted().unwrap(), p.number.as_str()), (vec!["HEADER".to_owned(), "1".to_owned()], "1"));
        let get = |w: &str| Some(if w == "1" { &b"Hello"[..] } else { &b"Subject: x\r\n\r\n"[..] });
        assert_eq!(whole(&p, &get).unwrap(), b"Subject: x\r\n\r\nHello");
        for odd in ["()", "NIL", "(NIL NIL)", "((()))"] {
            _ = Part::read(&structure(odd));
        }
    }

    #[test]
    fn a_file_by_itself() {
        let h = |how: &str| format!("Content-Type: x/y\r\nContent-Transfer-Encoding:\r\n {how}\r\n\r\n").into_bytes();
        assert_eq!(file(&h("BASE64"), b"UERG\r\nIQ==\r\n"), b"PDF!");
        assert_eq!(file(&h("base64"), b"UERGI"), b"PDF");
        assert_eq!(file(&h("quoted-printable"), b"caf=C3=A9=\r\n =3D = x=  \r\ny"), "café = = xy".as_bytes());
        assert_eq!(file(b"", b"a=20"), b"a=20");
    }
}
