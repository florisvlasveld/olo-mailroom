//! The headers of a mail, as lines again.

use serde_json::Value;

use crate::slim::line;

/// The headers that a list and the rules need, as they are in the mail.
pub const PROPERTIES: [&str; 15] = [
    "header:From",
    "header:Sender",
    "header:To",
    "header:Cc",
    "header:Bcc",
    "header:Reply-To",
    "header:Subject",
    "header:Date",
    "header:Message-ID",
    "header:In-Reply-To",
    "header:Content-Type",
    "header:List-Unsubscribe",
    "header:List-Unsubscribe-Post",
    "header:List-ID",
    "header:Auto-Submitted",
];

pub fn lines(mail: &Value) -> Vec<u8> {
    let mut out = String::new();
    for (k, v) in mail.as_object().into_iter().flatten() {
        if let (Some(name), Some(v)) = (k.strip_prefix("header:"), v.as_str()) {
            out.push_str(&format!("{name}: {}\r\n", line(v)));
        }
    }
    (out + "\r\n").into_bytes()
}
