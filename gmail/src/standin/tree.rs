//! A message as the tree of parts that `format=full` gives. It reads what
//! [`mailroom_engine::standin::Letter`] writes, and no more.

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use mailroom_engine::standin::parts::{halves, named, parts, plain, value};
use serde_json::{Value, json};

/// The headers, decoded as Gmail does, or some of them.
pub fn headers(raw: &[u8], only: &[&str]) -> Vec<Value> {
    // (Gmail gives one that goes on in the next lines as one line.)
    let whole = halves(raw).0.replace("\r\n ", " ").replace("\r\n\t", " ");
    let lines = whole.split("\r\n").filter_map(|l| l.split_once(": "));
    lines.filter(|(k, _)| only.is_empty() || only.iter().any(|o| o.eq_ignore_ascii_case(k))).map(|(k, v)| json!({ "name": k, "value": decoded(v) })).collect()
}

/// `=?utf-8?B?…?=`, the only way our letters write a name.
fn decoded(v: &str) -> String {
    let Some((before, rest)) = v.split_once("=?utf-8?B?") else { return v.to_owned() };
    let Some((word, after)) = rest.split_once("?=") else { return v.to_owned() };
    format!("{before}{}{}", String::from_utf8_lossy(&STANDARD.decode(word).unwrap_or_default()), decoded(after))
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
