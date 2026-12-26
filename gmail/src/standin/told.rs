//! What a script can tell the stand-in while it runs.

use mailroom_engine::{
    clock,
    filter::Filter,
    mail::{Body, Head, Mail},
    model::Address,
    provider::Mark,
    standin::{Ill, Letter, Mailbox},
};
use serde_json::{Value, json};

use super::{Consent, Fault, State, Trouble, some, yes};
use crate::text;

fn list(v: &Value, k: &str) -> Vec<String> {
    v[k].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
}

/// The message that a script means: by words of its subject.
fn meant(b: &Mailbox, v: &Value) -> Option<u64> {
    b.about(text(v, "about"))
}

impl State {
    /// - `{"fault": {"status": 500, "reason": "", "account", "path",
    ///   "always"}}` or `{"fault": {"kind": "cut"|"drop"|"lost"|"hang", …}}`,
    ///   and `{"clear": true}`.
    /// - `{"deliver": {"account", "from", "name", "to", "subject", "text",
    ///   "html", "labels": […], "after": "words of a subject"}}`: a message
    ///   arrives, now. `after` makes it an answer.
    /// - `{"mark": {"account", "about", "add": […], "remove": […]}}`:
    ///   changed elsewhere, all messages of that conversation.
    ///   `{"remove": {"account", "about"}}`: that one message is deleted.
    ///   `{"draft": {"account", "about", "text"}}`: another program writes
    ///   this in that draft.
    /// - `{"consent": "yes"|"no"|"without"|ADDRESS}`: what the person does on
    ///   Google's page for the extra permission; the last is signed in as
    ///   somebody else. With "no" one that was given is taken back too.
    /// - `{"forget": "account"}`: its cursors are too old.
    /// - `{"api": {"account", "on"}}`, `{"end-tokens": true}`,
    ///   `{"page": 10}`, `{"asked": true}`, `{"pictures": true}`,
    ///   `{"left": true}`: the lists that someone left.
    /// - `{"message": {"account", "about"}}`: how the newest one about that
    ///   is now, what is in it, and how many its conversation has.
    ///   `{"count": {"account", "place"}}`: how many a place has.
    pub(super) fn told(&mut self, v: &Value) -> Value {
        if let Some(f) = v.get("fault") {
            let fault = match text(f, "kind") {
                "cut" => Fault::Cut,
                "drop" => Fault::Drop,
                "lost" => Fault::Lost,
                "hang" => Fault::Hang,
                _ => Fault::Status(f["status"].as_u64().unwrap_or(500) as u16, text(f, "reason").into()),
            };
            self.troubles.push(Trouble { fault, account: some(f, "account"), path: some(f, "path"), always: yes(f, "always") });
        }
        match text(v, "consent") {
            "" => {}
            "yes" => self.consents = Consent::Yes,
            "no" => self.consents = Consent::No,
            "without" => self.consents = Consent::Without,
            other => self.consents = Consent::As(other.into()),
        }
        if yes(v, "clear") {
            self.troubles.clear();
        }
        if yes(v, "end-tokens") {
            self.tokens.clear();
            self.more.clear();
        }
        if let Some(n) = v["page"].as_u64() {
            self.page = n as usize;
        }
        if yes(v, "asked") {
            return self.asked.iter().map(|a| json!({ "method": a.method, "path": a.path, "account": a.account, "clean": a.clean, "body": a.body, "units": a.units })).collect();
        }
        if yes(v, "left") {
            return json!(self.left);
        }
        if yes(v, "pictures") {
            return json!(self.pictures);
        }
        if let Some(a) = v["forget"].as_str() {
            let Some(b) = self.world.boxes.get_mut(a) else { return json!({ "error": "no such account" }) };
            b.forget_cursors();
        }
        if let Some(p) = v.get("count") {
            return json!(self.world.boxes.get(text(p, "account")).map(|b| b.messages.values().filter(|k| k.places.contains(text(p, "place"))).count()));
        }
        // `{"filters": ACCOUNT}`: those it has. `{"filter": {"account",
        // "criteria", "action"}}`: one that was made at Gmail itself.
        if let Some(a) = v["filters"].as_str() {
            return self.world.boxes.get(a).map(|b| b.filters.iter().map(crate::as_filter).collect()).unwrap_or_default();
        }
        if let Some(b) = v.get("filter").and_then(|f| self.world.boxes.get_mut(text(f, "account"))) {
            let id = super::answers::new_filter(b);
            b.filters.push(Filter { id, ..crate::filter(&v["filter"]) });
        }
        for what in ["deliver", "mark", "remove", "message", "draft", "api"] {
            let Some(p) = v.get(what) else { continue };
            let Some(b) = self.world.boxes.get_mut(text(p, "account")) else { return json!({ "error": "no such account" }) };
            if what == "api" {
                b.ill = if yes(p, "on") { Ill::Well } else { Ill::Off };
                continue;
            }
            if what == "deliver" {
                let mut l = Letter::from(text(p, "name"), text(p, "from")).subject(text(p, "subject")).text(text(p, "text")).at(clock::now().timestamp().as_millisecond());
                if let Some(h) = some(p, "html") {
                    l = l.html(&h);
                }
                if let Some(t) = some(p, "to") {
                    l = l.to(&t);
                }
                if let Some(c) = some(p, "calendar") {
                    l = l.calendar(&c);
                }
                if let Some(after) = some(p, "after") {
                    let Some(n) = b.about(&after) else { return json!({ "error": "no such message" }) };
                    l = l.thread(b.messages[&n].thread);
                }
                let labels = if p["labels"].is_array() { list(p, "labels") } else { vec!["INBOX".into(), "UNREAD".into()] };
                let n = b.deliver(&l.labels(&labels.iter().map(String::as_str).collect::<Vec<_>>()));
                super::answers::filtered(b, n);
                continue;
            }
            let Some(n) = meant(b, p) else { return json!({ "error": "no such message" }) };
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
                    let (Some(id), Some(head)) = (id, b.raw(n).map(|r| Head::read(&r))) else { return json!({ "error": "no such draft" }) };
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
                    return json!({
                        "places": k.places, "unread": k.unread, "starred": k.starred, "with": b.thread(k.thread).len(),
                        "from": m.head.from.email, "to": to(&m.head.to), "cc": to(&m.head.cc), "bcc": to(&m.head.bcc), "subject": m.head.subject, "words": words, "calendar": m.calendar,
                        "files": m.files.iter().map(|f| f.name.clone()).collect::<Vec<_>>(),
                    });
                }
            }
        }
        json!({ "ok": true })
    }
}
