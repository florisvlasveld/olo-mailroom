//! A message with large files, put together from its parts: what Gmail gives
//! as a tree becomes a message again. A large file stays at Gmail, and a
//! header stands in its place.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use mailroom_engine::{mail::AWAY, provider::Fault, sync::LARGE};
use serde_json::Value;

use crate::{bytes, list, text};

/// How deep parts may stand in each other.
const DEEPEST: usize = 40;

/// The part with this number.
pub fn find<'a>(part: &'a Value, id: &str) -> Option<&'a Value> {
    if text(part, "partId") == id && part.get("body").is_some() && list(part, "parts").next().is_none() {
        return Some(part);
    }
    list(part, "parts").find_map(|p| find(p, id))
}

pub fn slim(said: &Value, fetch: &dyn Fn(&str) -> Result<Vec<u8>, Fault>) -> Result<Vec<u8>, Fault> {
    let mut out = Vec::new();
    part(&said["payload"], fetch, &mut out, 0)?;
    Ok(out)
}

fn part(p: &Value, fetch: &dyn Fn(&str) -> Result<Vec<u8>, Fault>, out: &mut Vec<u8>, depth: usize) -> Result<(), Fault> {
    let parts: Vec<&Value> = list(p, "parts").collect();
    let kind = text(p, "mimeType");
    // (A mail inside this one: Gmail gives its text as parts of it. It goes
    // along as they are.)
    let many = !parts.is_empty() && depth < DEEPEST;
    let edge = format!("mailroom-{depth}-{}", out.len());
    let mut utf8 = false;
    let (mut content, mut away) = (Vec::new(), None);
    if !many {
        let body = &p["body"];
        let size = body.get("size").and_then(Value::as_u64).unwrap_or(0);
        match text(body, "attachmentId") {
            "" => content = bytes(text(body, "data")).unwrap_or_default(),
            _ if size > LARGE => away = Some(size),
            id => content = fetch(id)?,
        }
        // Gmail turns a text into UTF-8, and leaves its header as it was.
        utf8 = kind.starts_with("text/") && !content.is_ascii() && std::str::from_utf8(&content).is_ok();
    }
    for h in list(p, "headers") {
        let name = text(h, "name");
        let value: String = text(h, "value").chars().map(|c| if matches!(c, '\r' | '\n') { ' ' } else { c }).collect();
        let lower = name.to_ascii_lowercase();
        if lower == "content-transfer-encoding" || lower == AWAY.to_ascii_lowercase() || lower.is_empty() || (lower == "content-type" && (many || utf8)) {
            continue;
        }
        out.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
    }
    if many {
        let kind = if kind.starts_with("multipart/") { kind } else { "multipart/mixed" };
        out.extend_from_slice(format!("Content-Type: {kind}; boundary=\"{edge}\"\r\n\r\n").as_bytes());
        for q in parts {
            out.extend_from_slice(format!("--{edge}\r\n").as_bytes());
            part(q, fetch, out, depth + 1)?;
        }
        out.extend_from_slice(format!("--{edge}--\r\n").as_bytes());
        return Ok(());
    }
    if utf8 {
        let name = Some(text(p, "filename")).filter(|n| !n.is_empty()).map(|n| format!("; name=\"{}\"", n.replace(['"', '\\'], "_"))).unwrap_or_default();
        out.extend_from_slice(format!("Content-Type: {kind}; charset=utf-8{name}\r\n").as_bytes());
    }
    if let Some(size) = away {
        out.extend_from_slice(format!("{AWAY}: {} {size}\r\n\r\n\r\n", text(p, "partId")).as_bytes());
        return Ok(());
    }
    out.extend_from_slice(b"Content-Transfer-Encoding: base64\r\n\r\n");
    for l in STANDARD.encode(&content).as_bytes().chunks(76) {
        out.extend_from_slice(l);
        out.extend_from_slice(b"\r\n");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use mailroom_engine::mail::{At, Body, Mail};
    use serde_json::json;

    use super::*;

    #[test]
    fn a_message_from_its_parts() {
        let h = |n: &str, v: &str| json!({ "name": n, "value": v });
        let data = |s: &[u8]| json!({ "data": URL_SAFE_NO_PAD.encode(s), "size": s.len() });
        let said = json!({ "payload": { "partId": "", "mimeType": "multipart/mixed", "headers": [h("From", "a@x.example"), h("Subject", "Boats"), h("Content-Type", "multipart/mixed; boundary=old")], "body": { "size": 0 }, "parts": [
            { "partId": "0", "mimeType": "text/html", "filename": "", "headers": [h("Content-Type", "text/html; charset=iso-8859-1"), h("Content-Transfer-Encoding", "quoted-printable")], "body": data("<p>Zeeëend <img src=\"cid:i\">".as_bytes()) },
            { "partId": "1", "mimeType": "image/png", "filename": "i.png", "headers": [h("Content-Type", "image/png; name=i.png"), h("Content-ID", "<i>")], "body": { "attachmentId": "small", "size": 3 } },
            { "partId": "2", "mimeType": "video/mp4", "filename": "boat.mp4", "headers": [h("Content-Type", "video/mp4"), h("Content-Disposition", "attachment; filename=boat.mp4"), h("X-Mailroom-Away", "9 9")], "body": { "attachmentId": "large", "size": 9 << 20 } },
        ] } });
        let raw = slim(&said, &|id| if id == "small" { Ok(b"PNG".to_vec()) } else { panic!("{id} was fetched") }).unwrap();
        let m = Mail::read(&raw, true);
        assert_eq!(m.head.subject, "Boats");
        assert!(matches!(&m.body, Body::Html(h) if h.contains("Zeeëend")), "{:?}", m.body);
        assert_eq!(m.pictures.len(), 1);
        assert_eq!((m.files.len(), &m.files[0].at, m.files[0].size), (1, &At::Away("2".into()), 9 << 20));
        assert_eq!(find(&said["payload"], "1").unwrap()["filename"], "i.png");
    }
}
