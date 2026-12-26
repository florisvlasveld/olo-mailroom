//! A message as the tree of parts that `format=full` gives. It reads what
//! [`mailroom_engine::standin::Letter`] writes, and no more.

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use serde_json::{Value, json};

fn halves(raw: &[u8]) -> (&str, &[u8]) {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(raw.len());
    (std::str::from_utf8(&raw[..end]).unwrap_or(""), raw.get(end + 4..).unwrap_or(&[]))
}

/// The headers, decoded as Gmail does, or some of them.
pub fn headers(raw: &[u8], only: &[&str]) -> Vec<Value> {
    let lines = halves(raw).0.split("\r\n").filter_map(|l| l.split_once(": "));
    lines.filter(|(k, _)| only.is_empty() || only.iter().any(|o| o.eq_ignore_ascii_case(k))).map(|(k, v)| json!({ "name": k, "value": decoded(v) })).collect()
}

/// `=?utf-8?B?…?=`, the only way our letters write a name.
fn decoded(v: &str) -> String {
    let Some((before, rest)) = v.split_once("=?utf-8?B?") else { return v.to_owned() };
    let Some((word, after)) = rest.split_once("?=") else { return v.to_owned() };
    format!("{before}{}{}", String::from_utf8_lossy(&STANDARD.decode(word).unwrap_or_default()), decoded(after))
}

fn value<'a>(head: &'a str, name: &str) -> &'a str {
    head.split("\r\n").filter_map(|l| l.split_once(": ")).find(|(k, _)| k.eq_ignore_ascii_case(name)).map_or("", |h| h.1)
}

fn named<'a>(v: &'a str, k: &str) -> &'a str {
    v.split_once(&format!("{k}=\"")).and_then(|v| v.1.split_once('"')).map_or("", |v| v.0)
}

fn parts<'a>(kind: &str, body: &'a [u8]) -> Vec<&'a [u8]> {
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

fn plain(head: &str, body: &[u8]) -> Vec<u8> {
    match value(head, "Content-Transfer-Encoding") {
        "base64" => STANDARD.decode(body.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect::<Vec<_>>()).unwrap_or_default(),
        _ => body.to_vec(),
    }
}

fn child(id: &str, n: usize) -> String {
    if id.is_empty() { n.to_string() } else { format!("{id}.{n}") }
}

pub fn read(raw: &[u8], id: &str, file: &mut dyn FnMut(&str) -> String) -> Value {
    let (head, body) = halves(raw);
    let kind = value(head, "Content-Type");
    let name = named(value(head, "Content-Disposition"), "filename");
    let mut v = json!({ "partId": id, "mimeType": kind.split(';').next().unwrap_or(""), "filename": name, "headers": headers(raw, &[]) });
    let inside = parts(kind, body);
    if !inside.is_empty() {
        v["body"] = json!({ "size": 0 });
        v["parts"] = inside.iter().enumerate().map(|(i, p)| read(p, &child(id, i), file)).collect();
        return v;
    }
    let content = plain(head, body);
    v["body"] = match name {
        "" => json!({ "size": content.len(), "data": URL_SAFE_NO_PAD.encode(&content) }),
        _ => json!({ "size": content.len(), "attachmentId": file(id) }),
    };
    v
}

/// The bytes of one part.
pub fn content(raw: &[u8], id: &str) -> Option<Vec<u8>> {
    let mut at = raw;
    for n in id.split('.').filter(|n| !n.is_empty()) {
        let (head, body) = halves(at);
        at = parts(value(head, "Content-Type"), body).get(n.parse::<usize>().ok()?).copied()?;
    }
    let (head, body) = halves(at);
    Some(plain(head, body))
}
