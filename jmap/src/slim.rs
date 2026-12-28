//! A mail with large files, put together from its parts. A large file stays
//! at the server, and a header stands in its place.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use mailroom_engine::{mail::AWAY, provider::Fault, sync::LARGE};
use serde_json::Value;

use crate::{list, text};

/// How deep parts may stand in each other.
const DEEPEST: usize = 40;

/// What is asked of each part.
pub const PART: [&str; 7] = ["partId", "blobId", "size", "type", "name", "headers", "subParts"];

/// The part with this name.
pub fn find<'a>(part: &'a Value, id: &str) -> Option<&'a Value> {
    if text(part, "partId") == id && !id.is_empty() {
        return Some(part);
    }
    list(part, "subParts").find_map(|p| find(p, id))
}

/// `mail`: its headers and `bodyStructure`. `load` brings what a part holds.
pub fn slim(mail: &Value, load: &dyn Fn(&str) -> Result<Vec<u8>, Fault>) -> Result<Vec<u8>, Fault> {
    let mut out = Vec::new();
    // (Its own headers are the mail's. Not every server gives them with the
    // first part.)
    part(&mail["bodyStructure"], &mail["headers"], load, &mut out, 0)?;
    Ok(out)
}

/// A header on one line.
pub fn line(value: &str) -> String {
    value.replace(['\r', '\n'], " ").trim().to_owned()
}

fn part(p: &Value, headers: &Value, load: &dyn Fn(&str) -> Result<Vec<u8>, Fault>, out: &mut Vec<u8>, depth: usize) -> Result<(), Fault> {
    let kind = text(p, "type");
    let many = kind.starts_with("multipart/");
    if many && depth >= DEEPEST {
        return Ok(());
    }
    for h in headers.as_array().into_iter().flatten() {
        let name = text(h, "name");
        let lower = name.to_ascii_lowercase();
        if lower.is_empty() || lower == "content-transfer-encoding" || lower == AWAY.to_ascii_lowercase() || (many && lower == "content-type") {
            continue;
        }
        out.extend_from_slice(format!("{name}: {}\r\n", line(text(h, "value"))).as_bytes());
    }
    if many {
        let edge = format!("mailroom-{depth}-{}", out.len());
        out.extend_from_slice(format!("Content-Type: {kind}; boundary=\"{edge}\"\r\n\r\n").as_bytes());
        for q in list(p, "subParts") {
            out.extend_from_slice(format!("--{edge}\r\n").as_bytes());
            part(q, &q["headers"], load, out, depth + 1)?;
        }
        out.extend_from_slice(format!("--{edge}--\r\n").as_bytes());
        return Ok(());
    }
    let size = p["size"].as_u64().unwrap_or(0);
    if size > LARGE {
        out.extend_from_slice(format!("{AWAY}: {} {size}\r\n\r\n\r\n", text(p, "partId")).as_bytes());
        return Ok(());
    }
    // (It comes as it was written, in the letters that its header names.)
    let content = if size == 0 { Vec::new() } else { load(text(p, "blobId"))? };
    out.extend_from_slice(b"Content-Transfer-Encoding: base64\r\n\r\n");
    for l in STANDARD.encode(&content).as_bytes().chunks(76) {
        out.extend_from_slice(l);
        out.extend_from_slice(b"\r\n");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use mailroom_engine::mail::{At, Body, Mail};
    use serde_json::json;

    use super::*;

    #[test]
    fn a_mail_from_its_parts() {
        let h = |n: &str, v: &str| json!({ "name": n, "value": v });
        let mail = json!({ "headers": [h("From", " a@x.example"), h("Subject", " Boats\r\n and more"), h("Content-Type", " multipart/mixed; boundary=old")], "bodyStructure": { "partId": null, "type": "multipart/mixed", "headers": [h("From", " twice")], "subParts": [
            { "partId": "1", "blobId": "text", "size": 30, "type": "text/html", "headers": [h("Content-Type", " text/html; charset=iso-8859-1"), h("Content-Transfer-Encoding", " quoted-printable")] },
            { "partId": "2", "blobId": "small", "size": 3, "type": "image/png", "headers": [h("Content-Type", " image/png; name=i.png"), h("Content-ID", " <i>")] },
            { "partId": "3", "blobId": "large", "size": 9 << 20, "type": "video/mp4", "headers": [h("Content-Type", " video/mp4"), h("Content-Disposition", " attachment;\r\n filename=boat.mp4"), h("X-Mailroom-Away", " 9 9")] },
        ] } });
        let raw = slim(&mail, &|id| match id {
            "text" => Ok(b"<p>Zee\xEBend <img src=\"cid:i\">".to_vec()),
            "small" => Ok(b"PNG".to_vec()),
            other => panic!("{other} was fetched"),
        })
        .unwrap();
        let m = Mail::read(&raw, true);
        assert_eq!((m.head.subject.as_str(), m.head.from.email.as_str()), ("Boats and more", "a@x.example"));
        assert!(matches!(&m.body, Body::Html(h) if h.contains("Zeeëend")), "{:?}", m.body);
        assert_eq!(m.pictures.len(), 1);
        assert_eq!((m.files.len(), &m.files[0].at, m.files[0].size), (1, &At::Away("3".into()), 9 << 20));
        assert_eq!(find(&mail["bodyStructure"], "2").unwrap()["blobId"], "small");
        assert_eq!((find(&mail["bodyStructure"], "9"), find(&mail["bodyStructure"], "")), (None, None));
    }
}
