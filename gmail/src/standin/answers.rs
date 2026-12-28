//! What the Gmail API says, from the accounts in memory.

use std::cmp::Reverse;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use mailroom_engine::{
    clock,
    filter::Filter,
    mail::Mail,
    model::{Place, Role, Shown},
    provider::Mark,
    search::Query,
    standin::{Happened, Ill, Kept, Mailbox, hex, letters, number},
};
use serde_json::{Value, json};

use super::{Fields, State, find, refusal, tree};
use crate::text;

/// Google's price list, as it was on 2026-12-25.
pub fn units(method: &str, path: &str, format: &str) -> u32 {
    let parts: Vec<&str> = path.split('/').collect();
    let light = matches!(format, "minimal" | "metadata");
    match (method, parts.as_slice()) {
        ("GET", ["profile" | "labels"]) => 1,
        ("GET", ["history"]) => 2,
        ("GET", ["messages"]) => 5,
        ("GET", ["threads"]) => 10,
        ("GET", ["messages", _]) if light => 20,
        ("GET", ["messages", _]) => 60,
        ("GET", ["threads", _]) if light => 40,
        ("GET", ["threads", _]) => 120,
        ("GET", ["messages", _, "attachments", _]) => 20,
        ("POST", ["messages", "batchModify"]) => 50,
        ("POST", ["labels"]) => 5,
        ("GET", ["drafts"]) => 5,
        ("GET", ["drafts", _]) if light => 20,
        ("GET", ["drafts", _]) => 60,
        ("POST", ["drafts"]) | ("DELETE", ["drafts", _]) => 10,
        ("PUT", ["drafts", _]) => 15,
        ("POST", ["drafts", "send"]) => 100,
        ("GET", ["settings", "sendAs" | "filters"]) => 1,
        _ => 5,
    }
}

fn labels(k: &Kept) -> Vec<&str> {
    let mut l: Vec<&str> = k.places.iter().map(String::as_str).collect();
    l.extend(k.unread.then_some("UNREAD"));
    l.extend(k.starred.then_some("STARRED"));
    l
}

fn label(p: &Place) -> Value {
    let user = p.role == Role::Own;
    let mut v = json!({ "id": p.id, "name": p.name, "type": if user { "user" } else { "system" } });
    if user {
        v["labelListVisibility"] = json!(match p.shown {
            Shown::Always => "labelShow",
            Shown::WhenUnread => "labelShowIfUnread",
            Shown::Never => "labelHide",
        });
    }
    if let Some((back, front)) = p.colour {
        let hex = |c: mailroom_engine::Rgb| format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2);
        v["color"] = json!({ "backgroundColor": hex(back), "textColor": hex(front) });
    }
    v
}

fn escaped(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

impl State {
    fn message(&mut self, whose: &str, n: u64, format: &str, only: &[&str]) -> Option<Value> {
        let b = self.world.boxes.get(whose)?;
        let k = b.messages.get(&n)?;
        let mut v = json!({ "id": hex(n), "threadId": hex(k.thread), "labelIds": labels(k), "internalDate": k.at.to_string(), "sizeEstimate": k.size, "historyId": b.change.to_string() });
        if format == "minimal" {
            // (Gmail gives the first words here too.)
            v["snippet"] = json!("");
            return Some(v);
        }
        let raw = b.raw(n)?;
        v["snippet"] = json!(escaped(&Mail::read(&raw, false).first()));
        match format {
            "raw" => v["raw"] = json!(URL_SAFE_NO_PAD.encode(&raw)),
            "metadata" => v["payload"] = json!({ "mimeType": "", "headers": tree::headers(&raw, only) }),
            _ => {
                let given = self.files.len();
                let mut files = Vec::new();
                v["payload"] = tree::read(&raw, "", &mut |part| {
                    let name = format!("ANGjdJ8-{:06x}-{part}", given + files.len());
                    files.push((name.clone(), (n, part.to_owned())));
                    name
                });
                self.files.extend(files);
            }
        }
        Some(v)
    }

    pub(super) fn answer(&mut self, whose: &str, path: &str, q: &Fields) -> (u16, Value) {
        let page = self.page;
        let Some(b) = self.world.boxes.get(whose) else { return refusal(404, "notFound") };
        match b.ill {
            Ill::Off => return refusal(403, "SERVICE_DISABLED"),
            Ill::NotAllowed => return refusal(403, "ACCESS_TOKEN_SCOPE_INSUFFICIENT"),
            Ill::Well => {}
        }
        let parts: Vec<&str> = path.split('/').collect();
        let format = q.get("format").unwrap_or("full").to_owned();
        let only: Vec<&str> = q.all("metadataHeaders").collect();
        match parts.as_slice() {
            ["profile"] => (200, json!({ "emailAddress": whose, "messagesTotal": b.messages.len(), "historyId": b.change.to_string() })),
            ["labels"] => {
                let marks = [("UNREAD", "UNREAD"), ("STARRED", "STARRED")].map(|(i, n)| json!({ "id": i, "name": n, "type": "system" }));
                (200, json!({ "labels": b.places.iter().map(label).chain(marks).collect::<Vec<_>>() }))
            }
            ["labels", id] => {
                let name = b.places.iter().find(|p| p.id == **id).map(|p| p.name.as_str()).or(["UNREAD", "STARRED"].into_iter().find(|n| n == id));
                name.map_or_else(|| (404, json!({ "error": { "code": 404, "errors": [{ "reason": "notFound" }] } })), |n| (200, json!({ "id": id, "name": n })))
            }
            ["messages"] => {
                let (found, next) = listed(b, q, q.most(100, 500, page));
                let mut v = json!({ "messages": found.iter().map(|n| json!({ "id": hex(*n), "threadId": hex(b.messages[n].thread) })).collect::<Vec<_>>(), "resultSizeEstimate": found.len() });
                if let Some(n) = next {
                    v["nextPageToken"] = json!(n);
                }
                (200, v)
            }
            ["threads"] => {
                // Each once, at its newest message that answers.
                let most = q.most(100, 500, page);
                let (mut threads, mut next) = (Vec::new(), q.get("pageToken").map(str::to_owned));
                let (all, _) = listed(b, q, usize::MAX);
                let mut seen = std::collections::HashSet::new();
                for n in all {
                    let t = b.messages[&n].thread;
                    // (Those of an earlier page don't come again.)
                    if seen.insert(t) && !newer_in(b, q, t, n) {
                        threads.push(t);
                        if threads.len() == most {
                            next = Some(token(b, n));
                            break;
                        }
                    }
                }
                let more = threads.len() == most;
                let mut v = json!({ "threads": threads.iter().map(|t| json!({ "id": hex(*t), "historyId": b.change.to_string(), "snippet": "" })).collect::<Vec<_>>() });
                if let (true, Some(n)) = (more, next) {
                    v["nextPageToken"] = json!(n);
                }
                (200, v)
            }
            ["messages", id] => {
                let only: Vec<String> = only.iter().map(|o| (*o).to_owned()).collect();
                let only: Vec<&str> = only.iter().map(String::as_str).collect();
                match number(id).and_then(|n| self.message(whose, n, &format, &only)) {
                    Some(v) => (200, v),
                    None => refusal(404, "notFound"),
                }
            }
            ["threads", id] => {
                let Some(t) = number(id) else { return refusal(400, "Invalid id value") };
                let all = b.thread(t);
                if all.is_empty() {
                    return refusal(404, "notFound");
                }
                let messages: Vec<Value> = all.into_iter().filter_map(|n| self.message(whose, n, &format, &only)).collect();
                (200, json!({ "id": id, "messages": messages }))
            }
            ["messages", id, "attachments", file] => {
                let Some((n, part)) = self.files.get(*file).filter(|f| hex(f.0) == **id).cloned() else { return refusal(400, "Invalid attachment token") };
                match self.world.boxes[whose].raw(n).and_then(|r| tree::content(&r, &part)) {
                    Some(c) => (200, json!({ "size": c.len(), "data": URL_SAFE_NO_PAD.encode(c) })),
                    None => refusal(404, "notFound"),
                }
            }
            ["drafts"] => {
                let all: Vec<Value> = b.drafts.iter().map(|(d, n)| json!({ "id": d, "message": { "id": hex(*n), "threadId": hex(b.messages[n].thread) } })).collect();
                (200, if all.is_empty() { json!({ "resultSizeEstimate": 0 }) } else { json!({ "resultSizeEstimate": all.len(), "drafts": all }) })
            }
            ["drafts", id] => {
                let Some(n) = b.drafts.get(*id).copied() else { return refusal(404, "notFound") };
                (200, json!({ "id": id, "message": self.message(whose, n, &format, &[]) }))
            }
            ["settings", "sendAs"] => {
                let all = b.aliases.iter().map(|a| {
                    let main = a.who.email == whose;
                    let mut v = json!({ "sendAsEmail": a.who.email, "displayName": a.who.name, "replyToAddress": a.reply_to.as_ref().map_or("", |r| &r.email), "signature": a.signature });
                    for (k, yes) in [("isPrimary", main), ("isDefault", a.usual), ("treatAsAlias", !main)] {
                        if yes {
                            v[k] = json!(true);
                        }
                    }
                    if !main {
                        v["verificationStatus"] = json!("accepted");
                    }
                    v
                });
                (200, json!({ "sendAs": all.collect::<Vec<_>>() }))
            }
            ["settings", "filters"] => {
                let all: Vec<Value> = b
                    .filters
                    .iter()
                    .map(|f| {
                        let mut v = crate::as_filter(f);
                        v["id"] = json!(f.id);
                        v
                    })
                    .collect();
                (200, if all.is_empty() { json!({}) } else { json!({ "filter": all }) })
            }
            ["history"] => {
                let Some(since) = q.get("startHistoryId").and_then(|s| s.parse::<u64>().ok()) else { return refusal(400, "Missing startHistoryId") };
                if since < b.floor {
                    return refusal(404, "notFound");
                }
                let from: usize = q.get("pageToken").and_then(|p| p.parse().ok()).unwrap_or(0);
                let all: Vec<&(u64, Happened)> = b.history.iter().filter(|h| h.0 > since).collect();
                let most = q.most(100, 500, page);
                let end = (from + most).min(all.len());
                let mut v = json!({ "historyId": b.change.to_string() });
                if from < end {
                    v["history"] = all[from..end].iter().map(|(id, h)| happened(b, *id, h)).collect();
                }
                if end < all.len() {
                    v["nextPageToken"] = json!(end.to_string());
                }
                (200, v)
            }
            _ => refusal(404, "notFound"),
        }
    }

    /// A draft as an answer has it.
    fn draft(&mut self, whose: &str, id: &str, n: u64) -> (u16, Value) {
        let m = self.message(whose, n, "minimal", &[]).unwrap_or_default();
        (200, json!({ "id": id, "message": { "id": m["id"], "threadId": m["threadId"], "labelIds": m["labelIds"] } }))
    }

    pub(super) fn change(&mut self, whose: &str, method: &str, path: &str, said: &Value, mail: Option<&[u8]>) -> (u16, Value) {
        let now = clock::now().timestamp().as_millisecond();
        if (method, path) == ("POST", "drafts/send") && self.world.boxes.get(whose).is_some_and(|b| b.ill == Ill::Well) {
            let id = text(said, "id");
            let b = &self.world.boxes[whose];
            let Some(n) = b.drafts.get(id) else { return refusal(404, "notFound") };
            if b.raw(*n).is_none_or(|r| mailroom_engine::compose::recipients(&r).is_empty()) {
                return refusal(400, "Recipient address required");
            }
            let Some(n) = self.world.send(whose, id, now) else { return refusal(404, "notFound") };
            let m = self.message(whose, n, "minimal", &[]).unwrap_or_default();
            return (200, json!({ "id": m["id"], "threadId": m["threadId"], "labelIds": m["labelIds"] }));
        }
        let Some(b) = self.world.boxes.get_mut(whose) else { return refusal(404, "notFound") };
        match b.ill {
            Ill::Off => return refusal(403, "SERVICE_DISABLED"),
            Ill::NotAllowed => return refusal(403, "ACCESS_TOKEN_SCOPE_INSUFFICIENT"),
            Ill::Well => {}
        }
        let names = |k: &str| said[k].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>();
        if let Some(mail) = mail {
            let thread = said["message"]["threadId"].as_str();
            if thread.is_some_and(|t| number(t).is_none_or(|t| b.thread(t).is_empty())) {
                return refusal(404, "notFound");
            }
            if mail.len() > 36_700_160 {
                return refusal(413, "Request Entity Too Large");
            }
            let draft = match (method, path.strip_prefix("drafts/")) {
                ("POST", None) if path == "drafts" => None,
                ("PUT", Some(d)) => Some(d),
                _ => return refusal(404, "notFound"),
            };
            return match b.keep_draft(draft, thread.and_then(number), mail, now) {
                Some((id, n)) => self.draft(whose, &id, n),
                None => refusal(404, "notFound"),
            };
        }
        match (method, path) {
            ("DELETE", p) if p.starts_with("drafts/") => match b.drafts.get(&p[7..]).copied() {
                Some(n) => {
                    b.remove(n);
                    (204, Value::Null)
                }
                None => refusal(404, "notFound"),
            },
            ("DELETE", p) if p.starts_with("settings/filters/") => {
                let before = b.filters.len();
                b.filters.retain(|f| f.id != p["settings/filters/".len()..]);
                if b.filters.len() < before { (204, Value::Null) } else { refusal(404, "notFound") }
            }
            ("POST", "settings/filters") => {
                let f = crate::filter(said);
                let known = |l: &String| b.places.iter().any(|p| p.id == *l);
                let own = f.does.add.iter().filter(|l| b.places.iter().any(|p| p.id == **l && p.role == Role::Own)).count();
                if !f.is_whole() || !f.does.add.iter().chain(&f.does.remove).all(known) || own > 1 {
                    return refusal(400, "Invalid filter settings");
                }
                if b.filters.iter().any(|x| x.is_like(&f)) {
                    return refusal(400, "Filter already exists");
                }
                let id = new_filter(b);
                b.filters.push(Filter { id: id.clone(), ..f });
                let mut v = said.clone();
                v["id"] = json!(id);
                (200, v)
            }
            ("POST", "messages/batchModify") => {
                let (ids, add, remove) = (names("ids"), names("addLabelIds"), names("removeLabelIds"));
                let known = |l: &String| matches!(l.as_str(), "UNREAD" | "STARRED") || b.places.iter().any(|p| p.id == *l);
                if ids.is_empty() || ids.len() > 1000 {
                    return refusal(400, "Invalid number of ids");
                }
                if add.iter().any(|l| matches!(l.as_str(), "SENT" | "DRAFT")) || !add.iter().chain(&remove).all(known) {
                    return refusal(400, "Invalid label");
                }
                for n in ids.iter().filter_map(|i| number(i)) {
                    // What goes to Trash or Spam leaves the inbox.
                    let mut mark = Mark::default();
                    for (l, on) in add.iter().map(|l| (l, true)).chain(remove.iter().map(|l| (l, false))) {
                        match l.as_str() {
                            "UNREAD" => mark.unread = Some(on),
                            "STARRED" => mark.starred = Some(on),
                            _ if on => mark.add.push(l.clone()),
                            _ => mark.remove.push(l.clone()),
                        }
                    }
                    if add.iter().any(|l| matches!(l.as_str(), "TRASH" | "SPAM")) {
                        mark.remove.push("INBOX".into());
                    }
                    // (One that is gone is passed over in silence.)
                    b.mark(n, &mark);
                }
                (204, Value::Null)
            }
            ("POST", "labels") => {
                let name = text(said, "name").trim().to_owned();
                if name.is_empty() || b.places.iter().any(|p| p.name.eq_ignore_ascii_case(&name)) {
                    return refusal(409, "Label name exists or conflicts");
                }
                let id = format!("Label_{}", b.places.iter().filter(|p| p.role == Role::Own).count() + 1);
                let place = Place { id, ..letters::labels(&[(&name, "")]).pop().expect("a label") };
                b.places.push(place.clone());
                (200, label(&place))
            }
            ("PATCH" | "DELETE", p) if p.starts_with("labels/") => {
                let Some(old) = b.places.iter().find(|x| x.id == p["labels/".len()..]).cloned() else { return refusal(404, "notFound") };
                if old.role != Role::Own {
                    return refusal(400, "Invalid delete request");
                }
                if method == "DELETE" {
                    b.drop_place(&old.id);
                    return (204, Value::Null);
                }
                // (It has one name, and others keep theirs.)
                let name = text(said, "name").trim().to_owned();
                if name.is_empty() || b.places.iter().any(|x| x.id != old.id && x.name.eq_ignore_ascii_case(&name)) {
                    return refusal(409, "Label name exists or conflicts");
                }
                let one = b.places.iter_mut().find(|x| x.id == old.id).expect("it is there");
                one.name = name;
                (200, label(one))
            }
            _ => refusal(404, "notFound"),
        }
    }
}

/// The ID of the next filter.
pub(super) fn new_filter(b: &Mailbox) -> String {
    format!("ANe1Bmj{:04}", b.filters.iter().filter_map(|f| f.id.get(7..)?.parse::<u32>().ok()).max().unwrap_or(0) + 1)
}

/// Gmail follows its filters when a message comes in.
pub(super) fn filtered(b: &mut Mailbox, n: u64) {
    let mut all = Mark::default();
    for f in &b.filters {
        let w = &f.when;
        let mut q: Vec<String> = [("from", &w.from), ("to", &w.to), ("subject", &w.subject)].iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{k}:({v})")).collect();
        q.extend((!w.has.is_empty()).then(|| w.has.clone()));
        q.extend((!w.hasnt.is_empty()).then(|| format!("-({})", w.hasnt)));
        q.extend(w.file.then(|| "has:attachment".to_owned()));
        q.extend(w.size.map(|(larger, s)| format!("{}:{s}", if larger { "larger" } else { "smaller" })));
        if find::fits(b, n, &Query::read(&format!("{} ", q.join(" ")), &clock::now()).node) {
            all.add.extend(f.does.add.iter().cloned());
            all.remove.extend(f.does.remove.iter().cloned());
            all.unread = all.unread.or(f.does.unread);
            all.starred = all.starred.or(f.does.starred);
        }
    }
    if all.add.iter().any(|l| l == "TRASH") {
        all.remove.push("INBOX".into());
    }
    if !all.is_empty() {
        b.mark(n, &all);
    }
}

/// Whether a newer message than `n` of the same conversation answers too:
/// then that one stood on an earlier page.
fn newer_in(b: &Mailbox, q: &Fields, t: u64, n: u64) -> bool {
    if q.get("pageToken").is_none() {
        return false;
    }
    let ask = Asks::read(q);
    b.thread(t).into_iter().any(|m| (b.messages[&m].at, m) > (b.messages[&n].at, n) && ask.takes(b, m))
}

fn token(b: &Mailbox, n: u64) -> String {
    format!("{}-{n}", b.messages[&n].at)
}

struct Asks<'a> {
    labels: Vec<&'a str>,
    everywhere: bool,
    query: Option<Query>,
}

impl<'a> Asks<'a> {
    fn read(q: &'a Fields) -> Asks<'a> {
        Asks { labels: q.all("labelIds").collect(), everywhere: q.yes("includeSpamTrash"), query: q.get("q").map(|q| Query::read(&format!("{q} "), &clock::now())) }
    }

    fn takes(&self, b: &Mailbox, n: u64) -> bool {
        let k = &b.messages[&n];
        let has = |l: &str| match l {
            "UNREAD" => k.unread,
            "STARRED" => k.starred,
            l => k.places.contains(l),
        };
        // (Naming one of the two is enough to be given it, as a real account showed.)
        let named = self.labels.iter().any(|l| matches!(*l, "SPAM" | "TRASH"));
        (self.everywhere || named || !(has("SPAM") || has("TRASH"))) && self.labels.iter().all(|l| has(l)) && self.query.as_ref().is_none_or(|q| find::fits(b, n, &q.node))
    }
}

/// The messages that a list has, the newest first, and where it goes on.
fn listed(b: &Mailbox, q: &Fields, most: usize) -> (Vec<u64>, Option<String>) {
    let ask = Asks::read(q);
    let from = q.get("pageToken").and_then(|p| p.split_once('-')).and_then(|(at, n)| Some((Reverse(at.parse().ok()?), n.parse::<u64>().ok()?)));
    let mut out = Vec::new();
    for (at, n) in b.order.range(from.unwrap_or((Reverse(i64::MAX), 0))..).filter(|o| Some(**o) != from) {
        let _ = at;
        if ask.takes(b, *n) {
            if out.len() == most {
                return (out.clone(), out.last().map(|n| token(b, *n)));
            }
            out.push(*n);
        }
    }
    (out, None)
}

fn happened(b: &Mailbox, id: u64, h: &Happened) -> Value {
    let of = |n: &u64| {
        let k = b.messages.get(n);
        json!({ "id": hex(*n), "threadId": hex(k.map_or(*n, |k| k.thread)), "labelIds": k.map(labels).unwrap_or_default() })
    };
    let mut v = json!({ "id": id.to_string() });
    match h {
        Happened::New(n) => v["messagesAdded"] = json!([{ "message": of(n) }]),
        Happened::Gone(n) => v["messagesDeleted"] = json!([{ "message": of(n) }]),
        Happened::Changed(n, m) => {
            let (add, remove) = crate::marks(m);
            if !add.is_empty() {
                v["labelsAdded"] = json!([{ "message": of(n), "labelIds": add }]);
            }
            if !remove.is_empty() {
                v["labelsRemoved"] = json!([{ "message": of(n), "labelIds": remove }]);
            }
        }
    }
    v
}
