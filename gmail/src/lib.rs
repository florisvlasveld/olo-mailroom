//! The only code of Mailroom that knows Gmail. The engine asks through
//! [`mailroom_engine::Provider`]; here that becomes requests to Gmail's API,
//! at the pace Google allows, past two guards.

use std::{collections::BTreeSet, time::Duration};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use mailroom_engine::{
    filter::{Filter, When},
    model::{Address, Category, Place, Rgb, Role, Shown},
    provider::{Alias, Can, Changes, Cursor, Event, Fault, Found, Got, Hello, How, Mark, Message, Page, Provider, Raw, There, Went, Which},
    search::Query,
};
use serde_json::{Value, json};

pub mod consent;
mod mime;
mod net;
pub mod outside;
mod pace;
pub mod standin;
mod words;

pub use mailroom_engine::guard::Mode;
use net::Change;
pub use net::{Api, Token, escape};
pub use pace::Pace;

/// The page that turns the Gmail API on.
const ENABLE_PAGE: &str = "https://console.cloud.google.com/flows/enableapi?apiid=gmail.googleapis.com";
/// The headers that a list and the rules need.
const HEADERS: [&str; 15] =
    ["From", "Sender", "To", "Cc", "Bcc", "Reply-To", "Subject", "Date", "Message-ID", "In-Reply-To", "Content-Type", "List-Unsubscribe", "List-Unsubscribe-Post", "List-ID", "Auto-Submitted"];
/// How many requests go out side by side. (Google refuses too many at once.)
const ABREAST: usize = 6;
/// `batchModify` takes this many messages.
const MOST: usize = 1000;
/// The most bytes a mail may have, by the description of `drafts.send`.
const LARGEST: u64 = 36_700_160;

/// The page that turns the API on for this account: that of its own
/// project, as Google's refusal has it, when it named one.
pub fn enable_page(address: &str, project: &str) -> String {
    let who = escape(address);
    match project {
        "" => format!("{ENABLE_PAGE}&authuser={who}"),
        n => format!("https://console.developers.google.com/apis/api/gmail.googleapis.com/overview?project={}&authuser={who}", escape(n)),
    }
}

/// The page where a conversation is at Gmail.
pub fn page(address: &str, thread: &str) -> String {
    format!("https://mail.google.com/mail/u/?authuser={}#all/{thread}", escape(address))
}

pub struct Gmail {
    api: Api,
}

impl Gmail {
    pub fn new(api: Api) -> Gmail {
        Gmail { api }
    }

    /// The same question about many messages, some side by side.
    fn each<T: Send>(&self, ids: &[String], f: impl Fn(&str) -> Result<T, Fault> + Sync) -> Result<Vec<T>, Fault> {
        let mut out = Vec::with_capacity(ids.len());
        for some in ids.chunks(ABREAST) {
            let answers: Vec<Result<T, Fault>> = std::thread::scope(|s| {
                let runs: Vec<_> = some.iter().map(|id| s.spawn(|| f(id))).collect();
                runs.into_iter().map(|r| r.join().unwrap_or_else(|_| Err(Fault::Unreachable("a request ended by itself".into())))).collect()
            });
            for a in answers {
                out.push(a?);
            }
        }
        Ok(out)
    }

    fn one(&self, id: &str, how: How) -> Result<Got, Fault> {
        let (format, units) = match how {
            How::State => ("minimal".to_owned(), 20),
            How::Head => (heads(), 20),
            How::Whole => ("raw".to_owned(), 60),
            How::Slim => ("full".to_owned(), 60),
        };
        let said = match self.api.get(&format!("messages/{}?format={format}", escape(id)), units) {
            Err(Fault::Unknown) => return Ok(Got::Gone(id.to_owned())),
            other => other?,
        };
        let raw = match how {
            How::State => Raw::Nothing,
            How::Head => Raw::Head(head(&said)),
            How::Whole => Raw::Whole(bytes(text(&said, "raw")).ok_or_else(|| Fault::Unreachable("a message that can't be read".into()))?),
            How::Slim => Raw::Slim(mime::slim(&said, &|part| self.attachment(id, part))?),
        };
        Ok(Got::Here(Box::new(message(&said, raw))))
    }

    fn attachment(&self, message: &str, id: &str) -> Result<Vec<u8>, Fault> {
        let said = self.api.get(&format!("messages/{}/attachments/{}", escape(message), escape(id)), 20)?;
        bytes(text(&said, "data")).ok_or_else(|| Fault::Unreachable("a file that can't be read".into()))
    }
}

fn heads() -> String {
    HEADERS.iter().fold("metadata".to_owned(), |f, h| f + "&metadataHeaders=" + h)
}

pub(crate) fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn bytes(s: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')).ok()
}

fn list<'a>(v: &'a Value, k: &str) -> impl Iterator<Item = &'a Value> {
    v.get(k).and_then(Value::as_array).into_iter().flatten()
}

/// The headers, as lines again.
fn head(said: &Value) -> Vec<u8> {
    let mut out = String::new();
    for h in said.get("payload").into_iter().flat_map(|p| list(p, "headers")) {
        let value: String = text(h, "value").chars().map(|c| if matches!(c, '\r' | '\n') { ' ' } else { c }).collect();
        out.push_str(&format!("{}: {value}\r\n", text(h, "name")));
    }
    (out + "\r\n").into_bytes()
}

fn message(said: &Value, raw: Raw) -> Message {
    let labels: Vec<&str> = list(said, "labelIds").filter_map(Value::as_str).collect();
    let (mut places, mut unread, mut starred) = (Vec::new(), false, false);
    for l in labels {
        match l {
            "UNREAD" => unread = true,
            "STARRED" => starred = true,
            l => places.push(l.to_owned()),
        }
    }
    Message {
        id: text(said, "id").into(),
        thread: text(said, "threadId").into(),
        at: text(said, "internalDate").parse().unwrap_or(0),
        size: said.get("sizeEstimate").and_then(Value::as_u64).unwrap_or(0),
        places,
        unread,
        starred,
        snippet: unescaped(text(said, "snippet")),
        raw,
    }
}

/// Gmail writes a message's first words as HTML.
fn unescaped(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&nbsp;", " ").replace("&amp;", "&")
}

/// Gmail's labels for a change: a read mark and a star are labels there.
fn marks(m: &Mark) -> (Vec<&str>, Vec<&str>) {
    let (mut add, mut remove): (Vec<&str>, Vec<&str>) = (m.add.iter().map(String::as_str).collect(), m.remove.iter().map(String::as_str).collect());
    for (label, to) in [("UNREAD", m.unread), ("STARRED", m.starred)] {
        match to {
            Some(true) => add.push(label),
            Some(false) => remove.push(label),
            None => {}
        }
    }
    (add, remove)
}

/// The same the other way.
fn marked(labels: &Value, on: bool) -> Mark {
    let mut m = Mark::default();
    for l in labels.as_array().into_iter().flatten().filter_map(Value::as_str) {
        match l {
            "UNREAD" => m.unread = Some(on),
            "STARRED" => m.starred = Some(on),
            l if on => m.add.push(l.to_owned()),
            l => m.remove.push(l.to_owned()),
        }
    }
    m
}

fn place(l: &Value) -> Option<Place> {
    let id = text(l, "id");
    let role = match id {
        "INBOX" => Role::Inbox,
        "SENT" => Role::Sent,
        "DRAFT" => Role::Drafts,
        "SPAM" => Role::Spam,
        "TRASH" => Role::Trash,
        "CATEGORY_PERSONAL" => Role::Category(Category::Personal),
        "CATEGORY_SOCIAL" => Role::Category(Category::Social),
        "CATEGORY_PROMOTIONS" => Role::Category(Category::Promotions),
        "CATEGORY_UPDATES" => Role::Category(Category::Updates),
        "CATEGORY_FORUMS" => Role::Category(Category::Forums),
        // These two are marks, and what is in no other place is nowhere.
        "UNREAD" | "STARRED" | "" => return None,
        _ if text(l, "type") == "user" => Role::Own,
        _ => Role::Other,
    };
    let colour = |k: &str| Rgb::read(text(l.get("color")?, k));
    Some(Place {
        id: id.into(),
        name: text(l, "name").into(),
        role,
        alone: false,
        shown: match text(l, "labelListVisibility") {
            "labelHide" => Shown::Never,
            "labelShowIfUnread" => Shown::WhenUnread,
            _ => Shown::Always,
        },
        unlisted: text(l, "messageListVisibility") == "hide",
        colour: colour("backgroundColor").map(|c| (c, colour("textColor").unwrap_or(Rgb(255, 255, 255)))),
    })
}

impl Provider for Gmail {
    fn address(&self) -> &str {
        &self.api.address
    }

    fn can(&self) -> Can {
        Can { search: true, places: true, change: self.api.may_change(), write: LARGEST, filters: true }
    }

    fn hello(&self) -> Result<Hello, Fault> {
        let said = self.api.get("profile", 1)?;
        Ok(Hello { messages: said.get("messagesTotal").and_then(Value::as_u64).unwrap_or(0), cursor: Cursor(text(&said, "historyId").into()) })
    }

    fn places(&self) -> Result<Vec<Place>, Fault> {
        let said = self.api.get("labels", 1)?;
        let mut all: Vec<Place> = list(&said, "labels").filter_map(place).collect();
        // Gmail gives them in no order.
        all.sort_by_key(|p| (p.role == Role::Own, if p.role == Role::Own { p.name.to_lowercase() } else { p.id.clone() }));
        Ok(all)
    }

    fn list(&self, w: &Which, page: Option<&str>) -> Result<Page, Fault> {
        let mut path = format!("messages?maxResults=500&includeSpamTrash={}", w.everywhere);
        for l in w.place.as_deref().into_iter().chain(w.unread.then_some("UNREAD")).chain(w.starred.then_some("STARRED")) {
            path.push_str(&format!("&labelIds={}", escape(l)));
        }
        let q: Vec<String> = [("after", w.since), ("before", w.until), ("larger", w.larger.map(|l| l as i64))].iter().filter_map(|(k, v)| Some(format!("{k}:{}", v.as_ref()?))).collect();
        if !q.is_empty() {
            path.push_str(&format!("&q={}", escape(&q.join(" "))));
        }
        if let Some(p) = page {
            path.push_str(&format!("&pageToken={}", escape(p)));
        }
        let said = self.api.get(&path, 5)?;
        Ok(Page { ids: list(&said, "messages").map(|m| (text(m, "id").into(), text(m, "threadId").into())).collect(), next: next(&said) })
    }

    fn changes(&self, since: &Cursor) -> Result<Changes, Fault> {
        let (mut events, mut page, mut cursor) = (Vec::new(), None::<String>, since.clone());
        loop {
            let more = page.as_ref().map(|p| format!("&pageToken={}", escape(p))).unwrap_or_default();
            let said = match self.api.get(&format!("history?startHistoryId={}&maxResults=500{more}", escape(&since.0)), 2) {
                Err(Fault::Unknown) => return Err(Fault::Expired),
                other => other?,
            };
            for h in list(&said, "history") {
                let of = |v: &Value| (text(&v["message"], "id").to_owned(), text(&v["message"], "threadId").to_owned());
                events.extend(list(h, "messagesAdded").map(of).map(|(id, thread)| Event::New { id, thread }));
                for (k, on) in [("labelsAdded", true), ("labelsRemoved", false)] {
                    for v in list(h, k) {
                        let (id, thread) = of(v);
                        events.push(Event::Changed { id, thread, change: marked(&v["labelIds"], on) });
                    }
                }
                events.extend(list(h, "messagesDeleted").map(|v| Event::Gone { id: of(v).0 }));
            }
            if let Some(id) = said.get("historyId").and_then(Value::as_str) {
                cursor = Cursor(id.into());
            }
            page = next(&said);
            if page.is_none() {
                return Ok(Changes { events, cursor });
            }
        }
    }

    fn fetch(&self, ids: &[String], how: How) -> Result<Vec<Got>, Fault> {
        self.each(ids, |id| self.one(id, how))
    }

    fn conversation(&self, thread: &str) -> Result<Vec<Got>, Fault> {
        let said = self.api.get(&format!("threads/{}?format={}", escape(thread), heads()), 40)?;
        Ok(list(&said, "messages").map(|m| Got::Here(Box::new(message(m, Raw::Head(head(m)))))).collect())
    }

    fn file(&self, id: &str, part: &str) -> Result<Vec<u8>, Fault> {
        // (The name Gmail gives a file is another one each time. The number
        // of its part stays.)
        let said = self.api.get(&format!("messages/{}?format=full", escape(id)), 60)?;
        let found = mime::find(&said["payload"], part).ok_or(Fault::Unknown)?;
        match text(&found["body"], "attachmentId") {
            "" => bytes(text(&found["body"], "data")).ok_or(Fault::Unknown),
            a => self.attachment(id, a),
        }
    }

    fn apply(&self, ids: &[String], mark: &Mark) -> Result<(), Fault> {
        let (add, remove) = marks(mark);
        for some in ids.chunks(MOST) {
            self.api.change(&post("messages/batchModify", &json!({ "ids": some, "addLabelIds": add, "removeLabelIds": remove })), 50)?;
        }
        Ok(())
    }

    fn search(&self, q: &Query, page: Option<&str>, known: &dyn Fn(&str) -> bool) -> Result<Found, Fault> {
        let more = page.map(|p| format!("&pageToken={}", escape(p))).unwrap_or_default();
        let said = self.api.get(&format!("threads?maxResults=8&includeSpamTrash={}&q={}{more}", q.everywhere(), escape(&words::gmail(q))), 10)?;
        let threads: Vec<String> = list(&said, "threads").map(|t| text(t, "id").to_owned()).collect();
        let new: Vec<String> = threads.iter().filter(|t| !known(t)).cloned().collect();
        let messages = self.each(&new, |t| match self.conversation(t) {
            Err(Fault::Unknown) => Ok(Vec::new()),
            other => other,
        })?;
        Ok(Found { threads, messages: messages.into_iter().flatten().collect(), next: next(&said) })
    }

    fn make_place(&self, name: &str) -> Result<Place, Fault> {
        let said = self.api.change(&post("labels", &json!({ "name": name, "labelListVisibility": "labelShow", "messageListVisibility": "show" })), 5)?;
        place(&json!({ "id": said["id"], "name": said["name"], "type": "user" })).ok_or_else(|| Fault::Unreachable("a label that can't be read".into()))
    }

    /// (A label has its whole name at Gmail, so those that stand in it get
    /// theirs one by one. They go first: when it stops halfway, the same
    /// once more does the rest.)
    fn rename_place(&self, id: &str, name: &str) -> Result<Vec<(String, String)>, Fault> {
        let all = self.places()?;
        let was = format!("{}/", all.iter().find(|p| p.id == id && p.role == Role::Own).ok_or(Fault::Unknown)?.name);
        let below = all.iter().filter(|p| p.role == Role::Own).filter_map(|p| Some((p.id.as_str(), format!("{name}/{}", p.name.strip_prefix(&was)?))));
        for (id, name) in below.chain([(id, name.to_owned())]) {
            self.api.change(&Change { method: "PATCH", path: &format!("labels/{}", escape(id)), body: &json!({ "name": name }), mail: None }, 5)?;
        }
        Ok(Vec::new())
    }

    /// (A mail needs no label at Gmail.)
    fn drop_place(&self, id: &str) -> Result<bool, Fault> {
        match self.api.change(&Change { method: "DELETE", path: &format!("labels/{}", escape(id)), body: &Value::Null, mail: None }, 5) {
            Ok(_) | Err(Fault::Unknown) => Ok(true),
            Err(f) => Err(f),
        }
    }

    fn met(&self, email: &str, before: i64) -> Result<bool, Fault> {
        let who = email.replace(['"', ' ', '(', ')', '{', '}'], "");
        let q = format!("{{from:{who} to:{who} cc:{who} bcc:{who}}} -in:spam before:{before}");
        let said = self.api.get(&format!("messages?maxResults=1&includeSpamTrash=true&q={}", escape(&q)), 5)?;
        Ok(list(&said, "messages").next().is_some())
    }

    fn keep_draft(&self, draft: Option<&str>, thread: Option<&str>, raw: &[u8]) -> Result<There, Fault> {
        let body = match thread {
            Some(t) => json!({ "message": { "threadId": t } }),
            None => json!({ "message": {} }),
        };
        let path = draft.map_or_else(|| "drafts".to_owned(), |d| format!("drafts/{}", escape(d)));
        let (method, units) = if draft.is_some() { ("PUT", 15) } else { ("POST", 10) };
        let said = self.api.change(&Change { method, path: &path, body: &body, mail: Some(raw) }, units)?;
        there(&said).ok_or_else(|| Fault::Unreachable("a draft that can't be read".into()))
    }

    fn draft(&self, draft: &str) -> Result<Option<There>, Fault> {
        match self.api.get(&format!("drafts/{}?format=metadata", escape(draft)), 20) {
            Err(Fault::Unknown) => Ok(None),
            Err(e) => Err(e),
            Ok(said) => {
                let to = mailroom_engine::compose::recipients(&head(&said["message"]));
                there(&said).map(|t| Some(There { to, ..t })).ok_or_else(|| Fault::Unreachable("a draft that can't be read".into()))
            }
        }
    }

    fn drafts(&self) -> Result<Vec<There>, Fault> {
        let (mut out, mut page) = (Vec::new(), None::<String>);
        loop {
            let more = page.map(|p| format!("&pageToken={}", escape(&p))).unwrap_or_default();
            let said = self.api.get(&format!("drafts?maxResults=500{more}"), 5)?;
            out.extend(list(&said, "drafts").filter_map(there));
            page = next(&said);
            if page.is_none() {
                return Ok(out);
            }
        }
    }

    fn drop_draft(&self, draft: &str) -> Result<(), Fault> {
        self.api.change(&Change { method: "DELETE", path: &format!("drafts/{}", escape(draft)), body: &Value::Null, mail: None }, 10).map(|_| ())
    }

    fn send_draft(&self, draft: &str) -> Result<Went, Fault> {
        let said = self.api.change(&post("drafts/send", &json!({ "id": draft })), 100)?;
        match (text(&said, "id"), text(&said, "threadId")) {
            ("", _) | (_, "") => Err(Fault::Unreachable("an answer that names no message".into())),
            (id, thread) => Ok(Went::Yes(id.into(), thread.into())),
        }
    }

    /// Gmail sends the draft itself: while that is there the mail didn't go.
    fn went(&self, there: &There) -> Result<Went, Fault> {
        Ok(if self.draft(&there.draft)?.is_some() { Went::No } else { Went::Unsure })
    }

    fn aliases(&self) -> Result<Vec<Alias>, Fault> {
        let said = self.api.get("settings/sendAs", 1)?;
        let on = |a: &Value, k: &str| a.get(k).and_then(Value::as_bool).unwrap_or(false);
        // (One that waits for its owner to agree can't send yet.)
        let all = list(&said, "sendAs").filter(|a| on(a, "isPrimary") || matches!(text(a, "verificationStatus"), "accepted" | ""));
        Ok(all
            .map(|a| Alias {
                who: Address::new(text(a, "displayName"), text(a, "sendAsEmail")),
                reply_to: Some(Address::new("", text(a, "replyToAddress"))).filter(|r| !r.email.is_empty()),
                signature: text(a, "signature").into(),
                usual: on(a, "isDefault"),
            })
            .filter(|a| !a.who.email.is_empty())
            .collect())
    }

    fn filters(&self) -> Result<Vec<Filter>, Fault> {
        Ok(list(&self.api.get("settings/filters", 1)?, "filter").map(filter).collect())
    }

    fn make_filter(&self, f: &Filter) -> Result<(), Fault> {
        self.api.change(&post("settings/filters", &as_filter(f)), 5).map(|_| ())
    }

    fn drop_filter(&self, id: &str) -> Result<(), Fault> {
        match self.api.change(&Change { method: "DELETE", path: &format!("settings/filters/{}", escape(id)), body: &Value::Null, mail: None }, 5) {
            Ok(_) | Err(Fault::Unknown) => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn room(&self) -> Duration {
        self.api.pace.room()
    }
}

/// A filter as Gmail has it.
pub(crate) fn filter(said: &Value) -> Filter {
    let (c, a) = (&said["criteria"], &said["action"]);
    let (words, on) = (|k: &str| text(c, k).to_owned(), |k: &str| c.get(k).and_then(Value::as_bool).unwrap_or(false));
    // (A number that JSON has as text comes from some of Google's servers.)
    let size = c.get("size").and_then(|s| s.as_u64().or_else(|| s.as_str()?.parse().ok())).filter(|s| *s > 0);
    let (add, remove) = (marked(&a["addLabelIds"], true), marked(&a["removeLabelIds"], false));
    Filter {
        id: text(said, "id").into(),
        when: When {
            from: words("from"),
            to: words("to"),
            subject: words("subject"),
            has: words("query"),
            hasnt: words("negatedQuery"),
            file: on("hasAttachment"),
            size: size.map(|s| (text(c, "sizeComparison") != "smaller", s)),
            no_chats: on("excludeChats"),
        },
        does: Mark { add: add.add, remove: remove.remove, unread: add.unread.or(remove.unread), starred: add.starred.or(remove.starred) },
        forward: text(a, "forward").into(),
    }
}

/// The same the other way: what isn't set isn't said.
pub(crate) fn as_filter(f: &Filter) -> Value {
    let (w, mut c, mut a) = (&f.when, json!({}), json!({}));
    for (k, v) in [("from", &w.from), ("to", &w.to), ("subject", &w.subject), ("query", &w.has), ("negatedQuery", &w.hasnt)] {
        if !v.trim().is_empty() {
            c[k] = json!(v.trim());
        }
    }
    for (k, on) in [("hasAttachment", w.file), ("excludeChats", w.no_chats)] {
        if on {
            c[k] = json!(true);
        }
    }
    if let Some((larger, size)) = w.size {
        c["size"] = json!(size);
        c["sizeComparison"] = json!(if larger { "larger" } else { "smaller" });
    }
    let (add, remove) = marks(&f.does);
    for (k, l) in [("addLabelIds", add), ("removeLabelIds", remove)] {
        if !l.is_empty() {
            a[k] = json!(l);
        }
    }
    if !f.forward.is_empty() {
        a["forward"] = json!(f.forward);
    }
    json!({ "criteria": c, "action": a })
}

fn post<'a>(path: &'a str, body: &'a Value) -> Change<'a> {
    Change { method: "POST", path, body, mail: None }
}

fn there(said: &Value) -> Option<There> {
    let m = &said["message"];
    let t = There { draft: text(said, "id").into(), message: text(m, "id").into(), thread: text(m, "threadId").into(), to: BTreeSet::new() };
    (!t.draft.is_empty() && !t.message.is_empty()).then_some(t)
}

fn next(said: &Value) -> Option<String> {
    Some(text(said, "nextPageToken")).filter(|p| !p.is_empty()).map(str::to_owned)
}
