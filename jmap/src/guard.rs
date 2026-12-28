//! The last look at a request, just before it leaves. It reads the finished
//! request, not what made it, and refuses any kind it doesn't know. The list
//! is short on purpose.

use std::collections::BTreeSet;

use mailroom_engine::{compose::recipients, guard::Mode, model::Role, provider::Fault};
use serde_json::{Map, Value};

/// What the guard has to look up.
pub(crate) trait Knows {
    /// Whether a mail has this label.
    fn has(&self, mail: &str, label: &str) -> Result<bool, Fault>;
    /// Whether the owner wrote a mail, to nobody else.
    fn own(&self, mail: &str) -> Result<bool, Fault>;
    /// The name of a label, with those above it, and what it is for.
    fn label(&self, id: &str) -> Result<(String, Role), Fault>;
    /// The address of the owner.
    fn me(&self) -> &str;
    /// Everyone that a draft would go to. None: it isn't a draft, or it is
    /// somewhere else than among them too.
    fn draft(&self, mail: &str) -> Result<Option<BTreeSet<String>>, Fault>;
    /// Whether these bytes were brought there by us, past [`check_mail`].
    fn brought(&self, blob: &str) -> bool;
}

const OFF: Fault = Fault::Guarded("changes are off");
const UNKNOWN: Fault = Fault::Guarded("a kind of change Mailroom doesn’t know");
const NOTHING: Fault = Fault::Guarded("a change that doesn’t say what it changes");
const OTHERS: Fault = Fault::Guarded("this build changes mail with one label only");
const LATER: Fault = Fault::Guarded("this build snoozes, sets aside and is done, and that is all");
const NO_MAIL: Fault = Fault::Guarded("this build writes no mail");
const NOT_YOURS: Fault = Fault::Guarded("this build writes to its owner only");
const NO_DRAFT: Fault = Fault::Guarded("a draft that isn’t one");
const LABELS: Fault = Fault::Guarded("this build makes no labels");

fn is_later(r: Role) -> bool {
    matches!(r, Role::Aside | Role::Snoozed)
}

pub(crate) fn check(mode: &Mode, calls: &[(&str, Value)], knows: &dyn Knows) -> Result<(), Fault> {
    calls.iter().try_for_each(|(method, a)| {
        let (what, verb) = method.split_once('/').ok_or(UNKNOWN)?;
        match (what, verb) {
            ("Mailbox" | "Email" | "Thread" | "Identity", "get") | ("Mailbox" | "Email", "query" | "changes") | ("EmailSubmission", "get" | "query") => Ok(()),
            _ if *mode == Mode::ReadOnly => Err(OFF),
            ("Email", "set") if a.get("destroy").is_some() => dropped(mode, a, knows),
            ("Email", "set") => mails(mode, part(a, "update")?, knows),
            ("Email", "import") => kept(mode, part(a, "emails")?, knows),
            ("EmailSubmission", "set") => sent(mode, a, knows),
            ("Mailbox", "set") if a.get("create").is_none() => label(mode, a, knows),
            ("Mailbox", "set") => labels(mode, part(a, "create")?, knows),
            _ => Err(UNKNOWN),
        }
    })
}

/// The one thing that a change does. (What else can stand beside it, such as
/// `destroy`, isn't ours.)
fn part<'a>(a: &'a Value, only: &str) -> Result<&'a Map<String, Value>, Fault> {
    let all = a.as_object().ok_or(UNKNOWN)?;
    if all.keys().any(|k| k != only && k != "accountId") {
        return Err(UNKNOWN);
    }
    all.get(only).and_then(Value::as_object).filter(|o| !o.is_empty()).ok_or(NOTHING)
}

/// Who may be written to: in a trial nobody but the owner.
fn may_write(mode: &Mode, to: &BTreeSet<String>, knows: &dyn Knows) -> Result<(), Fault> {
    match mode {
        Mode::Everything => Ok(()),
        Mode::Only(_) if to.iter().all(|a| a == knows.me()) => Ok(()),
        Mode::Only(_) => Err(NOT_YOURS),
        Mode::ReadOnly => Err(OFF),
        Mode::Later(_) | Mode::Label(_) => Err(NO_MAIL),
    }
}

/// The bytes of a mail, before they are brought there.
pub(crate) fn check_mail(mode: &Mode, raw: &[u8], knows: &dyn Knows) -> Result<(), Fault> {
    if raw.is_empty() {
        return Err(NOTHING);
    }
    may_write(mode, &recipients(raw), knows)
}

/// What we brought becomes a draft, and nothing else.
fn kept(mode: &Mode, mails: &Map<String, Value>, knows: &dyn Knows) -> Result<(), Fault> {
    may_write(mode, &BTreeSet::new(), knows)?;
    for new in mails.values() {
        let new = new.as_object().ok_or(NOTHING)?;
        let only = |k: &str| new.get(k).and_then(Value::as_object).filter(|o| o.values().all(|v| *v == Value::Bool(true))).ok_or(UNKNOWN);
        let (places, words) = (only("mailboxIds")?, only("keywords")?);
        if new.keys().any(|k| !matches!(k.as_str(), "blobId" | "mailboxIds" | "keywords" | "receivedAt")) || places.len() != 1 || !words.keys().map(String::as_str).eq(["$draft", "$seen"]) {
            return Err(UNKNOWN);
        }
        for p in places.keys() {
            if !is_id(p) || knows.label(p)?.1 != Role::Drafts {
                return Err(NO_DRAFT);
            }
        }
        if !new.get("blobId").and_then(Value::as_str).is_some_and(|b| knows.brought(b)) {
            return Err(NO_DRAFT);
        }
    }
    Ok(())
}

/// Only a draft ever goes for good.
fn dropped(mode: &Mode, a: &Value, knows: &dyn Knows) -> Result<(), Fault> {
    let all = a.as_object().filter(|o| o.keys().all(|k| matches!(k.as_str(), "accountId" | "destroy"))).ok_or(UNKNOWN)?;
    let ids = all["destroy"].as_array().filter(|i| !i.is_empty()).ok_or(NOTHING)?;
    for id in ids {
        let id = id.as_str().filter(|i| is_id(i)).ok_or(UNKNOWN)?;
        may_write(mode, &knows.draft(id)?.ok_or(NO_DRAFT)?, knows)?;
    }
    Ok(())
}

/// Out of the drafts and into Sent: that, and nothing beside it.
fn is_filing(patch: &Map<String, Value>, knows: &dyn Knows) -> Result<bool, Fault> {
    if patch.len() != 3 || patch.get("keywords/$draft") != Some(&Value::Null) {
        return Ok(false);
    }
    let (mut from, mut to) = (false, false);
    for (p, v) in patch.iter().filter_map(|(k, v)| Some((k.strip_prefix("mailboxIds/").filter(|p| is_id(p))?, v))) {
        let role = knows.label(p)?.1;
        from |= role == Role::Drafts && v.is_null();
        to |= role == Role::Sent && *v == Value::Bool(true);
    }
    Ok(from && to)
}

/// One draft goes, to everyone it names and to nobody else, and only if
/// nothing went since the state that it names.
fn sent(mode: &Mode, a: &Value, knows: &dyn Knows) -> Result<(), Fault> {
    let all = a.as_object().filter(|o| o.keys().all(|k| matches!(k.as_str(), "accountId" | "ifInState" | "create" | "onSuccessUpdateEmail"))).ok_or(UNKNOWN)?;
    let one = |k: &str| all.get(k).and_then(Value::as_object).filter(|o| o.len() == 1).and_then(|o| o.iter().next()).ok_or(UNKNOWN);
    if !all.get("ifInState").and_then(Value::as_str).is_some_and(|s| !s.is_empty()) {
        return Err(UNKNOWN);
    }
    let ((name, new), (whose, patch)) = (one("create")?, one("onSuccessUpdateEmail")?);
    let new = new.as_object().filter(|n| n.keys().all(|k| matches!(k.as_str(), "identityId" | "emailId" | "envelope"))).ok_or(UNKNOWN)?;
    if *whose != format!("#{name}") || !is_filing(patch.as_object().ok_or(UNKNOWN)?, knows)? {
        return Err(UNKNOWN);
    }
    let mail = new.get("emailId").and_then(Value::as_str).filter(|i| is_id(i)).ok_or(UNKNOWN)?;
    let envelope = new.get("envelope").and_then(Value::as_object).filter(|e| e.len() == 2 && e.contains_key("mailFrom")).ok_or(UNKNOWN)?;
    let bare = |v: &Value| v.as_object().filter(|o| o.iter().all(|(k, v)| k == "email" || (k == "parameters" && v.is_null()))).and_then(|o| o.get("email")?.as_str().map(str::to_owned));
    let to: Option<BTreeSet<String>> = envelope.get("rcptTo").and_then(Value::as_array).ok_or(UNKNOWN)?.iter().map(bare).collect();
    let everyone = knows.draft(mail)?.ok_or(NO_DRAFT)?;
    if everyone.is_empty() || to.as_ref() != Some(&everyone) {
        return Err(Fault::Guarded("it would go to others than the draft names"));
    }
    may_write(mode, &everyone, knows)
}

fn is_id(s: &str) -> bool {
    !s.is_empty() && s.len() < 256 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn mails(mode: &Mode, update: &Map<String, Value>, knows: &dyn Knows) -> Result<(), Fault> {
    for (id, patch) in update {
        let patch = patch.as_object().filter(|p| !p.is_empty()).ok_or(NOTHING)?;
        if !is_id(id) {
            return Err(UNKNOWN);
        }
        if is_filing(patch, knows)? {
            may_write(mode, &knows.draft(id)?.ok_or(NO_DRAFT)?, knows)?;
            continue;
        }
        // (All of a mail but its labels and two marks is as it came.)
        let mut places = Vec::new();
        for (k, v) in patch {
            if !(v.is_null() || *v == Value::Bool(true)) {
                return Err(UNKNOWN);
            }
            match k.split_once('/') {
                Some(("mailboxIds", p)) if is_id(p) => places.push(p),
                Some(("keywords", "$seen")) => {}
                Some(("keywords", "$flagged")) if !matches!(mode, Mode::Later(_)) => {}
                Some(("keywords", "$flagged")) => return Err(LATER),
                _ => return Err(UNKNOWN),
            }
        }
        match mode {
            Mode::Everything => {}
            Mode::Only(l) => {
                let labels = patch.len() == 1 && patch.get(&format!("mailboxIds/{l}")) == Some(&Value::Bool(true));
                if !knows.has(id, l)? && !(labels && knows.own(id)?) {
                    return Err(OTHERS);
                }
            }
            Mode::Later(l) => {
                for p in places {
                    let role = knows.label(p)?.1;
                    if role != Role::Inbox && !is_later(role) {
                        return Err(LATER);
                    }
                }
                if !knows.has(id, l)? {
                    return Err(OTHERS);
                }
            }
            Mode::Label(_) => return Err(Fault::Guarded("this makes one label")),
            Mode::ReadOnly => return Err(OFF),
        }
    }
    Ok(())
}

/// A label of the person's own gets another name, or goes. One goes alone,
/// and the server is told to refuse it as long as mail has it.
fn label(mode: &Mode, a: &Value, knows: &dyn Knows) -> Result<(), Fault> {
    let all = a.as_object().ok_or(UNKNOWN)?;
    let id = if all.contains_key("update") {
        let (id, patch) = part(a, "update")?.iter().next().filter(|_| all["update"].as_object().is_some_and(|u| u.len() == 1)).ok_or(UNKNOWN)?;
        let name = patch.as_object().filter(|p| p.len() == 1).and_then(|p| p.get("name")?.as_str()).ok_or(UNKNOWN)?;
        if name.trim().is_empty() || name.contains('/') {
            return Err(UNKNOWN);
        }
        id.as_str()
    } else {
        let known = all.keys().all(|k| matches!(k.as_str(), "accountId" | "destroy" | "onDestroyRemoveEmails"));
        if !known || all.get("onDestroyRemoveEmails") != Some(&Value::Bool(false)) {
            return Err(UNKNOWN);
        }
        match all.get("destroy").and_then(Value::as_array).map(Vec::as_slice) {
            Some([one]) => one.as_str().ok_or(UNKNOWN)?,
            _ => return Err(UNKNOWN),
        }
    };
    if *mode != Mode::Everything {
        return Err(LABELS);
    }
    if is_id(id) && knows.label(id)?.1 == Role::Own { Ok(()) } else { Err(Fault::Guarded("only a label of the person’s own changes")) }
}

fn labels(mode: &Mode, create: &Map<String, Value>, knows: &dyn Knows) -> Result<(), Fault> {
    for new in create.values() {
        let new = new.as_object().ok_or(NOTHING)?;
        if new.keys().any(|k| !matches!(k.as_str(), "name" | "parentId" | "isSubscribed")) {
            return Err(UNKNOWN);
        }
        let name = new.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).ok_or(NOTHING)?;
        let above = match new.get("parentId") {
            None | Some(Value::Null) => String::new(),
            Some(p) => knows.label(p.as_str().ok_or(UNKNOWN)?)?.0 + "/",
        };
        let whole = above + name;
        let may = match mode {
            Mode::Everything => true,
            Mode::Label(l) => whole == *l,
            Mode::Later(_) => whole == "Mailroom" || mailroom_engine::model::OURS.iter().any(|(r, n)| is_later(*r) && *n == whole),
            _ => false,
        };
        if !may {
            return Err(LABELS);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    struct Some_;

    impl Knows for Some_ {
        fn has(&self, mail: &str, label: &str) -> Result<bool, Fault> {
            Ok(mail == "in" && label == "trial")
        }
        fn own(&self, mail: &str) -> Result<bool, Fault> {
            Ok(mail == "own")
        }
        fn label(&self, id: &str) -> Result<(String, Role), Fault> {
            Ok(match id {
                "inbox" => ("Inbox".into(), Role::Inbox),
                "top" => ("Mailroom".into(), Role::Own),
                "snoozed" => ("Mailroom/Snoozed".into(), Role::Snoozed),
                "muted" => ("Mailroom/Muted".into(), Role::Muted),
                "drafts" => ("Drafts".into(), Role::Drafts),
                "sent" => ("Sent".into(), Role::Sent),
                other => (other.into(), Role::Own),
            })
        }
        fn me(&self) -> &str {
            "sam@example.com"
        }
        fn draft(&self, mail: &str) -> Result<Option<BTreeSet<String>>, Fault> {
            Ok(match mail {
                "letter" => Some(["eva@example.com".to_owned(), "mona@example.com".to_owned()].into()),
                "note" => Some([self.me().to_owned()].into()),
                "blank" => Some(BTreeSet::new()),
                _ => None,
            })
        }
        fn brought(&self, blob: &str) -> bool {
            blob == "ours"
        }
    }

    #[test]
    fn what_may_leave() {
        let all = [Mode::ReadOnly, Mode::Only("trial".into()), Mode::Later("trial".into()), Mode::Label("Trial".into()), Mode::Everything];
        let who = |method: &str, a: Value| all.iter().map(|m| if check(m, &[(method, a.clone())], &Some_).is_ok() { 'y' } else { '-' }).collect::<String>();
        for m in ["Mailbox/get", "Email/get", "Email/query", "Email/changes", "Thread/get", "Identity/get"] {
            assert_eq!(who(m, json!({ "ids": null })), "yyyyy", "{m}");
        }
        // What isn't on the list goes with no mode.
        for m in ["Email/import", "Email/copy", "EmailSubmission/set", "Identity/set", "VacationResponse/set", "MaskedEmail/set", "PushSubscription/set", "Email", "", "Email/set/x", "Blob/upload"] {
            assert_eq!(who(m, json!({ "update": { "in": { "keywords/$seen": true } } })), "-----", "{m}");
        }
        let mark = |id: &str, patch: Value| who("Email/set", json!({ "accountId": "a", "update": { id: patch } }));
        // A trial stays with its label. What the owner wrote to themselves
        // may get it, and nothing else.
        assert_eq!(mark("in", json!({ "keywords/$seen": true })), "-yy-y");
        assert_eq!(mark("in", json!({ "keywords/$flagged": null })), "-y--y");
        assert_eq!(mark("out", json!({ "keywords/$seen": true })), "----y");
        assert_eq!(mark("own", json!({ "mailboxIds/trial": true })), "-y--y");
        assert_eq!((mark("own", json!({ "mailboxIds/trial": null })), mark("own", json!({ "mailboxIds/trial": true, "keywords/$seen": true }))), ("----y".into(), "----y".into()));
        assert_eq!(mark("in", json!({ "mailboxIds/inbox": null, "mailboxIds/snoozed": true })), "-yy-y");
        assert_eq!(mark("in", json!({ "mailboxIds/muted": true })), "-y--y");
        for patch in [
            json!({}),
            json!(null),
            json!({ "mailboxIds": { "x": true } }),
            json!({ "keywords": {} }),
            json!({ "keywords/$draft": true }),
            json!({ "keywords/$seen": false }),
            json!({ "keywords/$seen": "yes" }),
            json!({ "mailboxIds/a/b": true }),
            json!({ "mailboxIds/": true }),
            json!({ "subject": true }),
        ] {
            assert_eq!(mark("in", patch.clone()), "-----", "{patch}");
        }
        for a in [
            json!({}),
            json!({ "update": {} }),
            json!({ "update": null }),
            json!({ "destroy": ["in"] }),
            json!({ "update": { "in": { "keywords/$seen": true } }, "destroy": ["in"] }),
            json!({ "create": { "a": {} } }),
            json!({ "update": { "#a": { "keywords/$seen": true } } }),
        ] {
            assert_eq!(who("Email/set", a.clone()), "-----", "{a}");
        }
        let make = |new: Value| who("Mailbox/set", json!({ "create": { "a": new } }));
        assert_eq!((make(json!({ "name": "Trial", "isSubscribed": true })), make(json!({ "name": "x", "parentId": null }))), ("---yy".into(), "----y".into()));
        assert_eq!(
            (make(json!({ "name": "Mailroom" })), make(json!({ "name": "Snoozed", "parentId": "top" })), make(json!({ "name": "Muted", "parentId": "top" }))),
            ("--y-y".into(), "--y-y".into(), "----y".into())
        );
        assert_eq!((make(json!({ "name": "Snoozed" })), make(json!({ "name": "Trial", "parentId": "top" }))), ("----y".into(), "----y".into()));
        for new in [json!({}), json!({ "name": "" }), json!({ "name": "x", "role": "inbox" }), json!({ "name": "x", "shareWith": {} })] {
            assert_eq!(make(new.clone()), "-----", "{new}");
        }
        // One of the person's own gets a name or goes, and never with mail.
        let set = |a: Value| who("Mailbox/set", a);
        assert_eq!((set(json!({ "update": { "trial": { "name": "x" } } })), set(json!({ "destroy": ["trial"], "onDestroyRemoveEmails": false }))), ("----y".into(), "----y".into()));
        for a in [
            json!({ "destroy": ["trial"], "onDestroyRemoveEmails": true }),
            json!({ "destroy": ["trial"] }),
            json!({ "destroy": ["trial", "other"], "onDestroyRemoveEmails": false }),
            json!({ "destroy": [], "onDestroyRemoveEmails": false }),
            json!({ "destroy": ["inbox"], "onDestroyRemoveEmails": false }),
            json!({ "destroy": ["trial"], "onDestroyRemoveEmails": false, "update": { "trial": { "name": "x" } } }),
            json!({ "destroy": ["trial"], "onDestroyRemoveEmails": false, "create": { "a": { "name": "x" } } }),
            json!({ "update": { "inbox": { "name": "x" } } }),
            json!({ "update": { "trial": { "name": "" } } }),
            json!({ "update": { "trial": { "name": "a/b" } } }),
            json!({ "update": { "trial": { "name": "x", "parentId": null } } }),
            json!({ "update": { "trial": { "role": "inbox" } } }),
            json!({ "update": { "trial": { "name": "x" }, "other": { "name": "y" } } }),
        ] {
            assert_eq!(set(a.clone()), "-----", "{a}");
        }
        // One that may go doesn't take another along.
        let two = [("Email/get", json!({})), ("Email/set", json!({ "destroy": ["in"] }))];
        assert!(check(&Mode::Everything, &two, &Some_).is_err());
    }
    /// Only a draft is made, only a draft goes for good, and only a draft is
    /// sent: to whom it names. (In a trial to the owner alone.)
    #[test]
    fn what_may_be_written() {
        let all = [Mode::ReadOnly, Mode::Only("trial".into()), Mode::Later("trial".into()), Mode::Label("Trial".into()), Mode::Everything];
        let who = |f: &dyn Fn(&Mode) -> Result<(), Fault>| all.iter().map(|m| if f(m).is_ok() { 'y' } else { '-' }).collect::<String>();
        let ask = |method: &str, a: Value| who(&|m| check(m, &[(method, a.clone())], &Some_));
        for m in ["EmailSubmission/get", "EmailSubmission/query"] {
            assert_eq!(ask(m, json!({ "ids": [] })), "yyyyy");
        }
        let mail = |to: &str| who(&|m| check_mail(m, format!("To: {to}\r\n\r\nHi").as_bytes(), &Some_));
        assert_eq!((mail("sam@example.com"), mail("sam@example.com, eva@example.com"), who(&|m| check_mail(m, b"", &Some_))), ("-y--y".into(), "----y".into(), "-----".into()));

        let import = |new: Value| ask("Email/import", json!({ "accountId": "a", "emails": { "new": new } }));
        let marks = json!({ "$draft": true, "$seen": true });
        assert_eq!(import(json!({ "blobId": "ours", "mailboxIds": { "drafts": true }, "keywords": marks, "receivedAt": "2027-01-13T14:05:00Z" })), "-y--y");
        for new in [
            json!({ "blobId": "theirs", "mailboxIds": { "drafts": true }, "keywords": marks }),
            json!({ "blobId": "ours", "mailboxIds": { "inbox": true }, "keywords": marks }),
            json!({ "blobId": "ours", "mailboxIds": { "drafts": true, "inbox": true }, "keywords": marks }),
            json!({ "blobId": "ours", "mailboxIds": {}, "keywords": marks }),
            json!({ "blobId": "ours", "mailboxIds": { "drafts": true }, "keywords": { "$seen": true } }),
            json!({ "blobId": "ours", "mailboxIds": { "drafts": true }, "keywords": marks, "more": 1 }),
            json!({}),
        ] {
            assert_eq!(import(new.clone()), "-----", "{new}");
        }

        let drop = |ids: Value| ask("Email/set", json!({ "destroy": ids }));
        assert_eq!((drop(json!(["letter"])), drop(json!(["note"])), drop(json!(["note", "letter"]))), ("----y".into(), "-y--y".into(), "----y".into()));
        for no in [json!(["in"]), json!(["letter", "in"]), json!([]), json!("letter"), json!([1]), Value::Null] {
            assert_eq!(drop(no.clone()), "-----", "{no}");
        }

        let filing = json!({ "mailboxIds/drafts": null, "mailboxIds/sent": true, "keywords/$draft": null });
        let file = |id: &str, patch: &Value| ask("Email/set", json!({ "update": { id: patch } }));
        assert_eq!((file("letter", &filing), file("note", &filing), file("in", &filing)), ("----y".into(), "-y--y".into(), "-----".into()));
        for no in [
            json!({ "mailboxIds/drafts": null, "mailboxIds/inbox": true, "keywords/$draft": null }),
            json!({ "mailboxIds/sent": true, "keywords/$draft": null }),
            json!({ "mailboxIds/drafts": true, "mailboxIds/sent": true, "keywords/$draft": null }),
        ] {
            assert_eq!(file("letter", &no), "-----", "{no}");
        }

        let send = |id: &str, to: &[&str], change: &dyn Fn(&mut Value)| {
            let to: Vec<Value> = to.iter().map(|t| json!({ "email": t, "parameters": null })).collect();
            let mut a = json!({
                "accountId": "a", "ifInState": "7",
                "create": { "send": { "identityId": "i", "emailId": id, "envelope": { "mailFrom": { "email": "sam@example.com", "parameters": null }, "rcptTo": to } } },
                "onSuccessUpdateEmail": { "#send": filing },
            });
            change(&mut a);
            ask("EmailSubmission/set", a)
        };
        let (both, same) = (["mona@example.com", "eva@example.com"], |_: &mut Value| {});
        assert_eq!((send("letter", &both, &same), send("note", &["sam@example.com"], &same)), ("----y".into(), "-y--y".into()));
        // To one less, to one more, to nobody, and what is no draft.
        for (id, to) in [("letter", &both[..1]), ("letter", &["mona@example.com", "eva@example.com", "x@example.com"][..]), ("blank", &[][..]), ("in", &both[..])] {
            assert_eq!(send(id, to, &same), "-----", "{id} {to:?}");
        }
        let changes: [&dyn Fn(&mut Value); 7] = [
            &|a| _ = a.as_object_mut().unwrap().remove("ifInState"),
            &|a| a["ifInState"] = json!(""),
            &|a| a["create"]["other"] = a["create"]["send"].clone(),
            &|a| a["update"] = json!({ "x": { "undoStatus": "canceled" } }),
            &|a| a["create"]["send"]["envelope"]["rcptTo"][0]["parameters"] = json!({ "HOLDFOR": "60" }),
            &|a| a["onSuccessDestroyEmail"] = json!(["#send"]),
            &|a| a["onSuccessUpdateEmail"] = json!({ "in": filing }),
        ];
        for (i, c) in changes.into_iter().enumerate() {
            assert_eq!(send("letter", &both, c), "-----", "{i}");
        }
    }
}
