//! A made-up mail taken apart, for the stand-ins that give its parts. It
//! reads what [`super::Letter`] writes, and no more.

use base64::{Engine as _, engine::general_purpose::STANDARD};

/// Its headers, and what comes after them.
pub fn halves(raw: &[u8]) -> (&str, &[u8]) {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(raw.len());
    (std::str::from_utf8(&raw[..end]).unwrap_or(""), raw.get(end + 4..).unwrap_or(&[]))
}

/// What a header says.
pub fn value<'a>(head: &'a str, name: &str) -> &'a str {
    head.split("\r\n").filter_map(|l| l.split_once(": ")).find(|(k, _)| k.eq_ignore_ascii_case(name)).map_or("", |h| h.1)
}

/// A word that a header has after its first: `name="…"`.
pub fn named<'a>(v: &'a str, k: &str) -> &'a str {
    v.split_once(&format!("{k}=\"")).and_then(|v| v.1.split_once('"')).map_or("", |v| v.0)
}

/// The parts of one that has several.
pub fn parts<'a>(kind: &str, body: &'a [u8]) -> Vec<&'a [u8]> {
    let edge = format!("--{}", named(kind, "boundary")).into_bytes();
    if !kind.starts_with("multipart/") || edge.len() < 3 {
        return Vec::new();
    }
    let mut at: Vec<usize> = Vec::new();
    let mut i = 0;
    while let Some(p) = body[i..].windows(edge.len()).position(|w| w == edge) {
        at.push(i + p);
        i += p + edge.len();
    }
    at.windows(2).map(|w| &body[w[0] + edge.len() + 2..w[1] - 2]).collect()
}

/// The bytes of one part.
pub fn plain(head: &str, body: &[u8]) -> Vec<u8> {
    match value(head, "Content-Transfer-Encoding") {
        "base64" => STANDARD.decode(body.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect::<Vec<_>>()).unwrap_or_default(),
        _ => body.to_vec(),
    }
}
