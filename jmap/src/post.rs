//! Drafts, and sending them. A mail never changes at a JMAP server: one that
//! was written on is another mail there. So a draft goes by its `Message-ID`,
//! which stays the same.
//!
//! What is sent is a mail that is there already. The server takes the line
//! with the hidden addresses out of what it sends (RFC 8621, 7.5).

use std::collections::BTreeSet;

use mailroom_engine::{
    answer,
    compose::recipients,
    mail::Head,
    model::{Address, Role},
    post::why,
    provider::{Alias, Fault, There, Went},
};
use serde_json::{Value, json};

use crate::{Jmap, by_id, heads, list, of, set, text, words, words::Ask};

/// A draft as the server has it.
struct Draft {
    id: String,
    thread: String,
    /// What it goes by here.
    name: String,
    head: Vec<u8>,
}

impl Draft {
    fn there(self) -> There {
        There { to: recipients(&self.head), draft: self.name, message: self.id, thread: self.thread }
    }
}

/// (One that another program left without a `Message-ID` goes by the
/// server's name for it.)
fn named(head: &Head, id: &str) -> String {
    if head.message_id.is_empty() { format!("#{id}") } else { head.message_id.clone() }
}

/// Why something wasn't made, in the server's words, with the addresses that
/// it is about.
fn refused(why: &Value) -> Fault {
    let kind = text(why, "type");
    if kind == "rateLimit" {
        return Fault::Wait(None);
    }
    let whom: Vec<&str> = list(why, "invalidRecipients").filter_map(Value::as_str).collect();
    let said = [text(why, "description"), kind].into_iter().find(|t| !t.is_empty()).unwrap_or("no reason");
    Fault::Refused(400, if whom.is_empty() { said.into() } else { format!("{said} ({})", whom.join(", ")) })
}

/// The one thing that was to be made, or why it wasn't.
fn made<'a>(said: &'a Value, name: &str) -> Result<&'a Value, Fault> {
    let new = &said["created"][name];
    if new.is_object() { Ok(new) } else { Err(refused(&said["notCreated"][name])) }
}

impl Jmap {
    fn place_of(&self, r: Role) -> Result<String, Fault> {
        self.role(r)?.ok_or_else(|| Fault::Refused(400, format!("there is no folder for this ({r:?})")))
    }

    /// The drafts there are, the newest first, until `enough` of them came.
    fn read_drafts(&self, enough: &dyn Fn(&[Draft]) -> bool) -> Result<Vec<Draft>, Fault> {
        let ask = Ask::Is(json!({ "inMailbox": self.place_of(Role::Drafts)? }));
        let properties: Vec<&str> = ["id", "threadId"].into_iter().chain(heads::PROPERTIES).collect();
        let (mut out, mut from) = (Vec::new(), None::<String>);
        loop {
            let get = json!({ "#ids": of(0, "Email/query", "/ids"), "properties": properties });
            let (ids, said, next) = self.query(&ask, crate::page(from.as_deref())?, self.api.session()?.most_get.min(100), false, vec![("Email/get", get)])?;
            let by = by_id(&said[0]);
            for m in ids.iter().filter_map(|id| by.get(id.as_str())) {
                let head = heads::lines(m);
                out.push(Draft { id: text(m, "id").into(), thread: text(m, "threadId").into(), name: named(&Head::read(&head), text(m, "id")), head });
            }
            from = next;
            if from.is_none() || enough(&out) {
                return Ok(out);
            }
        }
    }

    /// (When a try ended halfway there can be two. The newest is the one.)
    fn find(&self, draft: &str) -> Result<Option<Draft>, Fault> {
        let is = |d: &Draft| d.name == draft;
        Ok(self.read_drafts(&|all| all.iter().any(is))?.into_iter().find(is))
    }

    /// Takes away all that go by one of these names, but for `keep`. How many
    /// there were.
    fn drop_named(&self, names: &[&str], keep: &str) -> Result<usize, Fault> {
        let old: Vec<String> = self.read_drafts(&|_| false)?.into_iter().filter(|d| d.id != keep && names.contains(&d.name.as_str())).map(|d| d.id).collect();
        for some in old.chunks(self.api.session()?.most_set) {
            let said = self.api.one("Email/set", json!({ "destroy": some }))?;
            // (One that is gone already is fine.)
            if let Some(why) = said["notDestroyed"].as_object().into_iter().flatten().map(|w| w.1).find(|w| text(w, "type") != "notFound") {
                return Err(refused(why));
            }
        }
        Ok(old.len())
    }

    /// The new one is there before the old one goes.
    pub(crate) fn keep(&self, draft: Option<&str>, raw: &[u8]) -> Result<There, Fault> {
        let (head, place) = (Head::read(raw), self.place_of(Role::Drafts)?);
        let blob = self.api.upload(raw)?;
        // (It has the time that is written in it: that of a mail that goes
        // later is when it goes.)
        let mut new = json!({ "blobId": blob, "mailboxIds": { place: true }, "keywords": { "$draft": true, "$seen": true } });
        if let Some(at) = head.date {
            new["receivedAt"] = json!(words::moment(at));
        }
        let said = self.api.one("Email/import", json!({ "emails": { "new": new } }))?;
        let id = match made(&said, "new") {
            Ok(new) => text(new, "id").to_owned(),
            // The very same mail is there: an answer was lost.
            Err(f) => Some(text(&said["notCreated"]["new"], "existingId").to_owned()).filter(|id| !id.is_empty()).ok_or(f)?,
        };
        let name = named(&head, &id);
        self.drop_named(&[draft.unwrap_or(&name), &name], &id)?;
        // (Its conversation can be another one now that the old one is gone.)
        let said = self.api.one("Email/get", json!({ "ids": [id], "properties": ["id", "threadId"] }))?;
        let thread = list(&said, "list").map(|m| text(m, "threadId").to_owned()).next().ok_or(Fault::Unknown)?;
        Ok(There { draft: name, message: id, thread, to: recipients(raw) })
    }

    pub(crate) fn all_drafts(&self) -> Result<Vec<There>, Fault> {
        let mut had = BTreeSet::new();
        Ok(self.read_drafts(&|_| false)?.into_iter().filter(|d| had.insert(d.name.clone())).map(|d| There { to: BTreeSet::new(), ..d.there() }).collect())
    }

    pub(crate) fn one_draft(&self, draft: &str) -> Result<Option<There>, Fault> {
        Ok(self.find(draft)?.map(Draft::there))
    }

    pub(crate) fn drop_one(&self, draft: &str) -> Result<(), Fault> {
        if self.drop_named(&[draft], "")? == 0 { Err(Fault::Unknown) } else { Ok(()) }
    }

    /// Changes with every mail that is sent, by whichever program.
    fn sends_state(&self) -> Result<String, Fault> {
        let said = self.api.one("EmailSubmission/get", json!({ "ids": [] }))?;
        Some(text(&said, "state").to_owned()).filter(|s| !s.is_empty()).ok_or_else(|| Fault::Unreachable("an answer without a state".into()))
    }

    fn identities(&self) -> Result<Vec<Value>, Fault> {
        Ok(list(&self.api.one("Identity/get", json!({ "ids": null }))?, "list").cloned().collect())
    }

    /// The one that this address is written from with. (Fastmail has some for
    /// all addresses of a domain: `*@example.com`.)
    fn identity(&self, from: &str) -> Result<String, Fault> {
        let all = self.identities()?;
        let domain = from.rsplit_once('@').map_or(String::new(), |d| format!("*@{}", d.1));
        let by = |email: &str| all.iter().find(|i| text(i, "email").eq_ignore_ascii_case(email)).map(|i| text(i, "id").to_owned());
        by(from).or_else(|| by(&domain)).ok_or_else(|| Fault::Refused(403, format!("this account doesn’t write from {from}")))
    }

    pub(crate) fn send(&self, draft: &str) -> Result<Went, Fault> {
        if !self.api.session()?.sends {
            return Err(Fault::Refused(403, why::TOKEN.into()));
        }
        let d = self.find(draft)?.ok_or(Fault::Unknown)?;
        let (from, to) = (Head::read(&d.head).from.email, recipients(&d.head));
        let (identity, patch) = (self.identity(&from)?, self.filing()?);
        // Once more for the same mail: only if nothing was sent since before
        // the first time. The server itself sees to that, so a first request
        // that is still on its way there can't become a second mail.
        let known = self.sends.lock().unwrap().get(&d.id).cloned();
        let (before, again) = match known {
            Some(s) => (s, true),
            None => (self.sends_state()?, false),
        };
        self.sends.lock().unwrap().insert(d.id.clone(), before.clone());
        let new = json!({
            "identityId": identity,
            "emailId": d.id,
            "envelope": { "mailFrom": { "email": from, "parameters": null }, "rcptTo": to.iter().map(|a| json!({ "email": a, "parameters": null })).collect::<Vec<_>>() },
        });
        let said = self.api.one("EmailSubmission/set", json!({ "ifInState": before, "create": { "send": new }, "onSuccessUpdateEmail": { "#send": patch } }));
        let forget = || _ = self.sends.lock().unwrap().remove(&d.id);
        let said = match said {
            Ok(said) => said,
            Err(Fault::Refused(crate::api::MISMATCH, _)) if again => return Ok(Went::Unsure),
            // Another program sent something at this very moment.
            Err(Fault::Refused(crate::api::MISMATCH, _)) => {
                forget();
                return Ok(Went::No);
            }
            // (Nobody knows. What was before stays known.)
            Err(f @ (Fault::Unreachable(_) | Fault::Server(_) | Fault::Stopped)) => return Err(f),
            Err(f) => {
                forget();
                return Err(f);
            }
        };
        if let Err(f) = made(&said, "send") {
            forget();
            return Err(f);
        }
        // A server whose state stays the same can't tell a second try.
        if text(&said, "newState") == before {
            self.steady.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        // (It is in Sent by now, unless that went wrong.)
        Ok(self.file(&d.id).map_or(Went::Handed, |(m, t)| Went::Yes(m, t)))
    }

    /// What makes a draft a mail that was sent.
    fn filing(&self) -> Result<Value, Fault> {
        let mut patch = json!({ "keywords/$draft": null });
        patch[format!("mailboxIds/{}", self.place_of(Role::Drafts)?)] = Value::Null;
        patch[format!("mailboxIds/{}", self.place_of(Role::Sent)?)] = json!(true);
        Ok(patch)
    }

    /// The mail with this name, and whether it is still a draft.
    fn look_at(&self, id: &str) -> Result<Option<(String, bool)>, Fault> {
        let drafts = self.place_of(Role::Drafts)?;
        let said = self.api.one("Email/get", json!({ "ids": [id], "properties": ["id", "threadId", "mailboxIds", "keywords"] }))?;
        Ok(list(&said, "list").next().map(|m| (text(m, "threadId").to_owned(), m["keywords"]["$draft"] == true || set(&m["mailboxIds"]).contains(&drafts))))
    }

    pub(crate) fn file(&self, id: &str) -> Result<(String, String), Fault> {
        let (mut thread, draft) = self.look_at(id)?.ok_or(Fault::Unknown)?;
        if draft {
            let said = self.api.one("Email/set", json!({ "update": { id: self.filing()? } }))?;
            if let Some((_, why)) = said["notUpdated"].as_object().into_iter().flatten().next() {
                return Err(if text(why, "type") == "notFound" { Fault::Unknown } else { refused(why) });
            }
            thread = self.look_at(id)?.ok_or(Fault::Unknown)?.0;
        }
        self.sends.lock().unwrap().remove(id);
        Ok((id.to_owned(), thread))
    }

    pub(crate) fn became(&self, there: &There) -> Result<Went, Fault> {
        match self.look_at(&there.message)? {
            None => return Ok(Went::Unsure),
            Some((thread, false)) => return Ok(Went::Yes(there.message.clone(), thread)),
            Some(_) => {}
        }
        // The server can have it as sent, and the draft where it was.
        // (Not every server can be asked that.)
        let said = match self.api.one("EmailSubmission/query", json!({ "filter": { "emailIds": [there.message] } })) {
            Err(Fault::Refused(..)) => Value::Null,
            other => other?,
        };
        if list(&said, "ids").next().is_some() {
            return Ok(Went::Handed);
        }
        let before = self.sends.lock().unwrap().get(&there.message).cloned();
        let steady = self.steady.load(std::sync::atomic::Ordering::Relaxed);
        // (Without what was before, this program began after that try.)
        Ok(if !steady && before.is_some() && before == Some(self.sends_state()?) { Went::No } else { Went::Unsure })
    }

    pub(crate) fn read_aliases(&self) -> Result<Vec<Alias>, Fault> {
        if !self.api.session()?.sends {
            return Ok(Vec::new());
        }
        let all = self.identities()?;
        let html = |i: &Value| match (text(i, "htmlSignature"), text(i, "textSignature")) {
            ("", t) => t.trim().lines().map(|l| l.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")).collect::<Vec<_>>().join("<br>"),
            (h, _) => h.to_owned(),
        };
        let mut out: Vec<Alias> = all
            .iter()
            .filter(|i| text(i, "email").contains('@'))
            .map(|i| Alias {
                who: Address::new(text(i, "name"), text(i, "email")),
                reply_to: list(i, "replyTo").next().map(|r| Address::new(text(r, "name"), text(r, "email"))).filter(|r| !r.email.is_empty()),
                signature: html(i),
                usual: text(i, "email").eq_ignore_ascii_case(&self.api.address),
            })
            .collect();
        if !out.iter().any(|a| a.usual)
            && let Some(a) = out.iter_mut().find(|a| !answer::is_whole(a))
        {
            a.usual = true;
        }
        Ok(out)
    }
}
