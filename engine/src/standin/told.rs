//! What a script can tell the invented accounts while they are in use, at
//! whichever provider they are.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{Letter, Mailbox, World};
use crate::{
    clock,
    mail::{Body, Head, Mail},
    model::{Address, Role},
    provider::Mark,
};

/// A word that a script gave, or nothing.
pub fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}

/// The same where nothing isn't an answer.
pub fn some(v: &Value, k: &str) -> Option<String> {
    v[k].as_str().map(str::to_owned)
}

fn list(v: &Value, k: &str) -> Vec<String> {
    v[k].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
}

/// - `{"deliver": {"account", "from", "name", "to", "subject", "text",
///   "html", "labels": […], "after": "words of a subject", "brought"}}`: a
///   message arrives, now. `after` makes it an answer, `labels` says where
///   it is (`INBOX` and `UNREAD` unless given), and `brought` is the address
///   that the server writes on it.
/// - `{"mark": {"account", "about", "add": […], "remove": […]}}`: changed
///   elsewhere, all messages of that conversation.
///   `{"remove": {"account", "about"}}`: that one message is deleted.
///   `{"draft": {"account", "about", "text"}}`: another program writes this
///   in that draft.
/// - `{"message": {"account", "about"}}`: how the newest one about that is
///   now, what is in it, and how many its conversation has.
///   `{"count": {"account", "place"}}`: how many a place has.
///   `{"sent": "sam@boat.example"}`: who got each mail that was sent from
///   there, in the order in which they went.
///   `{"own": "sam@boat.example"}`: its own labels by name, each with how
///   many mails are in it.
///
/// None: it is about none of these. `arrived` hears of each message that is
/// delivered.
pub fn told(world: &mut World, v: &Value, arrived: impl Fn(&mut Mailbox, u64)) -> Option<Value> {
    if let Some(p) = v.get("count") {
        return Some(json!(world.boxes.get(text(p, "account")).map(|b| b.messages.values().filter(|k| k.places.contains(text(p, "place"))).count())));
    }
    if let Some(a) = v["own"].as_str() {
        let many = |b: &Mailbox, id: &str| b.messages.values().filter(|k| k.places.contains(id)).count();
        return Some(json!(world.boxes.get(a).map(|b| b.places.iter().filter(|p| p.role == Role::Own).map(|p| (p.name.clone(), many(b, &p.id))).collect::<BTreeMap<_, _>>())));
    }
    if let Some(a) = v["sent"].as_str() {
        return Some(json!(world.boxes.get(a).map(|b| b.sent.iter().map(|s| &s.1).collect::<Vec<_>>())));
    }
    let mut any = None;
    for what in ["deliver", "mark", "remove", "message", "draft"] {
        let Some(p) = v.get(what) else { continue };
        any = Some(json!({ "ok": true }));
        let Some(b) = world.boxes.get_mut(text(p, "account")) else { return Some(json!({ "error": "no such account" })) };
        if what == "deliver" {
            let mut l = Letter::from(text(p, "name"), text(p, "from")).subject(text(p, "subject")).text(text(p, "text")).at(clock::now().timestamp().as_millisecond());
            if let Some(h) = some(p, "html") {
                l = l.html(&h);
            }
            if let Some(t) = some(p, "to") {
                l = l.to(&t);
            }
            if let Some(b) = some(p, "brought") {
                l = l.header("X-Delivered-To", &b);
            }
            if let Some(c) = some(p, "calendar") {
                l = l.calendar(&c);
            }
            if let Some(after) = some(p, "after") {
                let Some(n) = b.about(&after) else { return Some(json!({ "error": "no such message" })) };
                l = l.thread(b.messages[&n].thread);
            }
            let labels = if p["labels"].is_array() { list(p, "labels") } else { vec!["INBOX".into(), "UNREAD".into()] };
            let n = b.deliver(&l.labels(&labels.iter().map(String::as_str).collect::<Vec<_>>()));
            arrived(b, n);
            continue;
        }
        // The message that a script means: by words of its subject.
        let Some(n) = b.about(text(p, "about")) else { return Some(json!({ "error": "no such message" })) };
        match what {
            "mark" => {
                let (add, remove) = (list(p, "add"), list(p, "remove"));
                let of = |l: &str| add.iter().any(|a| a == l).then_some(true).or(remove.iter().any(|a| a == l).then_some(false));
                let rest = |l: &[String]| l.iter().filter(|l| !matches!(l.as_str(), "UNREAD" | "STARRED")).cloned().collect();
                let mark = Mark { add: rest(&add), remove: rest(&remove), unread: of("UNREAD"), starred: of("STARRED") };
                for n in b.thread(b.messages[&n].thread) {
                    b.mark(n, &mark);
                }
            }
            "remove" => _ = b.remove(n),
            "draft" => {
                let id = b.drafts.iter().find(|d| *d.1 == n).map(|d| d.0.clone());
                let (Some(id), Some(head)) = (id, b.raw(n).map(|r| Head::read(&r))) else { return Some(json!({ "error": "no such draft" })) };
                let to = head.to.first().map(|a| a.email.clone()).unwrap_or_default();
                let raw = Letter::from("", text(p, "account")).to(&to).subject(&head.subject).text(text(p, "text")).raw(text(p, "account"));
                b.keep_draft(Some(&id), None, &raw, clock::now().timestamp().as_millisecond());
            }
            _ => {
                let (k, m) = (&b.messages[&n], Mail::read(&b.raw(n).unwrap_or_default(), false));
                let to = |l: &[Address]| l.iter().map(|a| a.email.clone()).collect::<Vec<_>>();
                let words = match &m.body {
                    Body::Html(h) => h.clone(),
                    Body::Text(t) => t.clone(),
                };
                return Some(json!({
                    "places": k.places, "unread": k.unread, "starred": k.starred, "with": b.thread(k.thread).len(),
                    "from": m.head.from.email, "to": to(&m.head.to), "cc": to(&m.head.cc), "bcc": to(&m.head.bcc), "subject": m.head.subject, "words": words, "calendar": m.calendar,
                    "files": m.files.iter().map(|f| f.name.clone()).collect::<Vec<_>>(),
                }));
            }
        }
    }
    any
}
