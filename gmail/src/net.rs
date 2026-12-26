//! The requests themselves. A change passes two guards just before it
//! leaves, whatever a window allowed: whether anything may be written at
//! all, and whether it is of a kind that Mailroom knows.

use std::{collections::BTreeSet, time::Duration};

use mailroom_engine::{
    compose::recipients,
    mail::Head,
    model::{OURS, Role},
    provider::Fault,
};
use olo_google::accounts::{self, NoToken};
use serde_json::Value;

use crate::{Pace, consent, text};

/// Who asks, as Google sees it.
pub(crate) const AGENT: &str = "Mailroom";

/// What signs a request. It prints as "(token)", so that no message can
/// hold it.
pub struct Token(String);

impl Token {
    pub fn new(token: &str) -> Token {
        Token(token.to_owned())
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("(token)")
    }
}

/// Where an account's access tokens come from. With true, the one it gave
/// last was refused.
type Tokens = Box<dyn Fn(bool) -> Result<Token, Fault> + Send + Sync>;
type Modes = Box<dyn Fn() -> Mode + Send + Sync>;

/// What may be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    ReadOnly,
    /// Changes to messages with this one label, by its ID, and mail to the
    /// owner alone. What the owner wrote to themselves may get the label. A
    /// build for a first try with a real account is made with
    /// `MAILROOM_ONLY_LABEL`.
    Only(String),
    /// Snoozing, setting aside and Done, of messages with this one label:
    /// they go in and out of the inbox, are read or not, and get Mailroom's
    /// own two labels, which can be made. Nothing is written and nothing
    /// thrown away. Such a build has `MAILROOM_ONLY_LATER` too.
    Later(String),
    /// A label with this name can be made, and that is all.
    Label(String),
    Everything,
}

impl Mode {
    /// From the setting that turns every change off.
    pub fn read(setting: Option<&str>) -> Mode {
        match (read_only(setting), only_label()) {
            (true, _) => Mode::ReadOnly,
            (false, Some(id)) if only_later() => Mode::Later(id.to_owned()),
            (false, Some(id)) => Mode::Only(id.to_owned()),
            _ => Mode::Everything,
        }
    }
}

/// The one label of a build for a first try.
pub fn only_label() -> Option<&'static str> {
    option_env!("MAILROOM_ONLY_LABEL").filter(|id| !id.is_empty())
}

/// And whether it does nothing with it but what comes back later.
pub fn only_later() -> bool {
    option_env!("MAILROOM_ONLY_LATER").is_some_and(|v| !v.is_empty())
}

/// What the setting means. A build made with `MAILROOM_READ_ONLY=1`
/// begins read-only. One made with `MAILROOM_READ_ONLY=always` stays so,
/// whatever the setting says: that one is for the first look at real mail.
pub fn read_only(setting: Option<&str>) -> bool {
    turned_off(BUILD, setting)
}

const BUILD: &str = match option_env!("MAILROOM_READ_ONLY") {
    Some(v) => v,
    None => "",
};

/// Whether this build can't change anything at Gmail.
pub fn stays_read_only() -> bool {
    turned_off(BUILD, Some("no"))
}

fn turned_off(build: &str, setting: Option<&str>) -> bool {
    match (build, setting) {
        ("always", _) => true,
        (_, Some(s)) => s == "yes",
        (build, None) => !build.is_empty(),
    }
}

/// Requests for one account.
pub struct Api {
    agent: olo_net::PerNetwork<ureq::Agent>,
    base: String,
    pub address: String,
    tokens: Tokens,
    /// Those for a change of the filters, which are another sign-in's.
    more: Tokens,
    mode: Modes,
    pub(crate) pace: Pace,
}

/// Where Gmail has the filters.
const FILTERS: &str = "settings/filters";

fn agent() -> ureq::Agent {
    // TLS by rustls with the system's certificates, as Olo's own clients.
    // A redirect isn't followed: the token goes to the address it is for.
    olo_pqc::tls::install_default();
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(90)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .into()
}

/// An access token from Olo's own sign-in.
fn ask_olo(address: &str, fresh: bool) -> Result<Token, Fault> {
    match accounts::token(address, fresh, AGENT) {
        Ok(t) if t.bytes().all(|b| b.is_ascii_graphic()) => Ok(Token(t)),
        Ok(_) => Err(Fault::Unreachable("an access token that can't be used".into())),
        Err(NoToken::NotConnected) => Err(Fault::SignIn),
        Err(NoToken::Network(e)) => Err(Fault::Unreachable(e)),
        // (A fault of Google's own comes here too, and that is no reason
        // to sign in again.)
        Err(NoToken::Refused(e)) if e.starts_with("Google said 5") => Err(Fault::Unreachable(e)),
        Err(NoToken::Refused(e)) => {
            tracing::warn!("no access token: {e}");
            Err(Fault::SignIn)
        }
    }
}

/// Letters and digits stay; everything else as %XX.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// What Google's answer means. The reason is in one of two places: the
/// older list of errors, or the newer details.
fn fault(status: u16, retry_after: Option<i64>, said: &Value) -> Fault {
    let reasons: Vec<&str> = ["/error/errors", "/error/details"].iter().filter_map(|p| said.pointer(p)?.as_array()).flatten().filter_map(|e| e.get("reason")?.as_str()).collect();
    let any = |of: &[&str]| reasons.iter().any(|r| of.contains(r));
    let words = said.pointer("/error/message").and_then(Value::as_str).unwrap_or("").to_owned();
    match status {
        401 => Fault::SignIn,
        403 if any(&["SERVICE_DISABLED", "accessNotConfigured"]) => Fault::Off(project(said)),
        403 if any(&["ACCESS_TOKEN_SCOPE_INSUFFICIENT", "insufficientPermissions"]) => Fault::NotAllowed,
        403 if any(&["rateLimitExceeded", "userRateLimitExceeded", "quotaExceeded", "dailyLimitExceeded", "RATE_LIMIT_EXCEEDED"]) => Fault::Wait(retry_after),
        429 => Fault::Wait(retry_after),
        404 => Fault::Unknown,
        500.. => Fault::Server(status),
        n => Fault::Refused(n, words),
    }
}

/// The number of the project that an error is about.
fn project(said: &Value) -> String {
    let consumer = said.pointer("/error/details").and_then(Value::as_array).into_iter().flatten().find_map(|d| d.pointer("/metadata/consumer")?.as_str()?.strip_prefix("projects/"));
    let named = || said.pointer("/error/message")?.as_str()?.split_once("project ")?.1.split_whitespace().next();
    consumer.or_else(named).filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).unwrap_or_default().to_owned()
}

/// A request that changes something.
#[derive(Clone, Copy)]
pub(crate) struct Change<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub body: &'a Value,
    /// A mail that goes along.
    pub mail: Option<&'a [u8]>,
}

/// What the guards have to look up.
trait Knows {
    /// Whether a message has a label.
    fn has(&self, message: &str, label: &str) -> Result<bool, Fault>;
    /// Who a draft would go to.
    fn to(&self, draft: &str) -> Result<BTreeSet<String>, Fault>;
    /// Whether the owner wrote a message, to nobody else.
    fn own(&self, message: &str) -> Result<bool, Fault>;
    /// What a label is called.
    fn name(&self, label: &str) -> Result<String, Fault>;
    /// The owner's own address.
    fn me(&self) -> &str;
}

/// The two guards. They read the finished request, not what made it, and
/// refuse any kind they don't know.
fn guard(mode: &Mode, c: &Change, knows: &dyn Knows) -> Result<(), Fault> {
    if *mode == Mode::ReadOnly {
        return Err(Fault::Guarded("changes are off"));
    }
    let body = c.body;
    if let Mode::Label(name) = mode {
        let it = c.method == "POST" && c.path == "labels" && c.mail.is_none() && body["name"].as_str() == Some(name);
        return if it { Ok(()) } else { Err(Fault::Guarded("this makes one label")) };
    }
    let later = |name: &str| OURS.iter().any(|(r, n)| *n == name && matches!(r, Role::Aside | Role::Snoozed));
    if matches!(mode, Mode::Later(_)) && !matches!(c.path, "messages/batchModify" | "labels") {
        return Err(Fault::Guarded("this build writes no mail"));
    }
    let trial = matches!(mode, Mode::Only(_));
    // In a trial nothing is written to anyone but the owner.
    let own = |to: &BTreeSet<String>| if trial && to.iter().any(|a| a != knows.me()) { Err(Fault::Guarded("this build writes to its owner only")) } else { Ok(()) };
    let id = |s: &str| !s.is_empty() && s.len() < 200 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    let draft = c.path.strip_prefix("drafts/").filter(|d| id(d) && *d != "send");
    match (c.method, c.path, c.mail) {
        ("POST", "drafts", Some(mail)) if !mail.is_empty() => return own(&recipients(mail)),
        ("PUT", _, Some(mail)) if draft.is_some() && !mail.is_empty() => return own(&recipients(mail)),
        // (A filter that sends mail on to someone is none of ours.)
        ("POST", FILTERS, None) if *mode == Mode::Everything => {
            let some = |k: &str| body.get(k).and_then(Value::as_object).filter(|o| !o.is_empty());
            return match (body.as_object().map(serde_json::Map::len), some("criteria"), some("action")) {
                (Some(2), Some(c), Some(a)) if c.keys().any(|k| k != "excludeChats") && a.keys().all(|k| matches!(k.as_str(), "addLabelIds" | "removeLabelIds")) => Ok(()),
                _ => Err(Fault::Guarded("a filter that Mailroom doesn't make")),
            };
        }
        ("DELETE", p, None) if *mode == Mode::Everything && body.is_null() && p.strip_prefix(FILTERS).and_then(|p| p.strip_prefix('/')).is_some_and(id) => return Ok(()),
        ("DELETE", _, None) if draft.is_some() && body.is_null() => return if trial { own(&knows.to(draft.unwrap_or_default())?) } else { Ok(()) },
        ("POST", "drafts/send", None) => {
            let which = body.as_object().filter(|o| o.len() == 1).and_then(|o| o.get("id")?.as_str()).filter(|i| id(i)).ok_or(Fault::Guarded("a mail to send that isn't named"))?;
            return if trial { own(&knows.to(which)?) } else { Ok(()) };
        }
        ("POST", _, None) => {}
        _ => return Err(Fault::Guarded("a kind of change Mailroom doesn't know")),
    }
    let named = |k: &str| body.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>());
    match c.path {
        "messages/batchModify" => {
            let (Some(ids), Some(add), Some(remove)) = (named("ids"), named("addLabelIds"), named("removeLabelIds")) else { return Err(Fault::Guarded("a change that doesn't say what it changes")) };
            if ids.is_empty() || ids.len() > crate::MOST || (add.is_empty() && remove.is_empty()) || add.iter().any(|a| matches!(*a, "SENT" | "DRAFT")) {
                return Err(Fault::Guarded("a change that doesn't say what it changes"));
            }
            if let Mode::Only(label) = mode {
                let labels = remove.is_empty() && add == [label.as_str()];
                for id in &ids {
                    if !knows.has(id, label)? && !(labels && knows.own(id)?) {
                        return Err(Fault::Guarded("this build changes mail with one label only"));
                    }
                }
            }
            if let Mode::Later(label) = mode {
                for l in add.iter().chain(&remove) {
                    if !matches!(*l, "INBOX" | "UNREAD") && !(id(l) && later(&knows.name(l)?)) {
                        return Err(Fault::Guarded("this build snoozes, sets aside and is done, and that is all"));
                    }
                }
                for id in &ids {
                    if !knows.has(id, label)? {
                        return Err(Fault::Guarded("this build changes mail with one label only"));
                    }
                }
            }
            Ok(())
        }
        "labels" if *mode == Mode::Everything || matches!(mode, Mode::Later(_)) && c.mail.is_none() && body["name"].as_str().is_some_and(later) => Ok(()),
        "labels" => Err(Fault::Guarded("this build makes no labels")),
        _ => Err(Fault::Guarded("a kind of change Mailroom doesn't know")),
    }
}

impl Api {
    /// Requests signed by `address`, one of Olo's Google accounts. `mode`
    /// is asked before every change.
    pub fn new(address: &str, mode: impl Fn() -> Mode + Send + Sync + 'static) -> Api {
        let (who, whose) = (address.to_owned(), address.to_owned());
        Api::at(&accounts::endpoints().api, address, Box::new(move |fresh| ask_olo(&who, fresh)), Box::new(mode), Pace::default()).with_filters(Box::new(move |fresh| consent::token(&whose, fresh)))
    }

    /// With tokens that may change the filters. Without them nothing does.
    pub fn with_filters(self, more: Tokens) -> Api {
        Api { more, ..self }
    }

    pub fn at(base: &str, address: &str, tokens: Tokens, mode: Modes, pace: Pace) -> Api {
        // (Olo names the host that all of Google's APIs answer at. Gmail's
        // own is the one its documentation gives.)
        let base = if base.starts_with("http://127.0.0.1:") { base } else { "https://gmail.googleapis.com" };
        Api { agent: olo_net::PerNetwork::new(agent), base: base.trim_end_matches('/').to_owned(), address: address.to_owned(), tokens, more: Box::new(|_| Err(Fault::NotAllowed)), mode, pace }
    }

    /// Reads `path`, which begins after `/gmail/v1/users/me/`. A token
    /// Google refuses is asked for anew, once.
    pub fn get(&self, path: &str, units: u32) -> Result<Value, Fault> {
        self.signed(&Change { method: "GET", path, body: &Value::Null, mail: None }, units)
    }

    /// Every kind of change may leave now.
    pub(crate) fn may_change(&self) -> bool {
        (self.mode)() == Mode::Everything
    }

    /// Sends a change, if both guards let it.
    pub(crate) fn change(&self, c: &Change, units: u32) -> Result<Value, Fault> {
        guard(&(self.mode)(), c, self)?;
        self.signed(c, units)
    }

    fn signed(&self, c: &Change, units: u32) -> Result<Value, Fault> {
        let tokens = if c.method != "GET" && c.path.starts_with(FILTERS) { &self.more } else { &self.tokens };
        match self.ask(c, units, &tokens(false)?) {
            Err(Fault::SignIn) => self.ask(c, units, &tokens(true)?),
            other => other,
        }
    }

    fn ask(&self, c: &Change, units: u32, token: &Token) -> Result<Value, Fault> {
        use std::io::Read as _;
        let lost = |e: &dyn std::fmt::Display| Fault::Unreachable(e.to_string());
        let mut request = ureq::http::Request::builder()
            .method(c.method)
            .uri(match c.mail {
                Some(_) => format!("{}/upload/gmail/v1/users/me/{}?uploadType=multipart", self.base, c.path),
                None => format!("{}/gmail/v1/users/me/{}", self.base, c.path),
            })
            .header("Authorization", format!("Bearer {}", token.0))
            .header("User-Agent", concat!("Mailroom/", env!("CARGO_PKG_VERSION"), " (gzip)"));
        let body = match c.mail {
            // Two parts: which conversation, and the mail as it is.
            Some(mail) => {
                let line = format!("mailroom-{}", mailroom_engine::compose::chance());
                request = request.header("Content-Type", format!("multipart/related; boundary={line}"));
                let head = format!("--{line}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{}\r\n--{line}\r\nContent-Type: message/rfc822\r\n\r\n", c.body);
                [head.as_bytes(), mail, format!("\r\n--{line}--\r\n").as_bytes()].concat()
            }
            None if c.body.is_null() => Vec::new(),
            None => {
                request = request.header("Content-Type", "application/json");
                c.body.to_string().into_bytes()
            }
        };
        let large = body.len() > 1 << 20;
        let request = request.body(body).map_err(|e| lost(&e))?;
        self.pace.spend(units);
        let agent = self.agent.get();
        // (35 MB over a slow line takes its time.)
        let request = if large { agent.configure_request(request).timeout_global(Some(Duration::from_secs(900))).build() } else { request };
        let mut answer = agent.run(request).map_err(|e| lost(&e))?;
        let retry_after = answer.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok());
        let mut read = Vec::new();
        // (Gmail takes mail up to 50 MB, and base64 makes a third more.)
        answer.body_mut().as_reader().take(128 << 20).read_to_end(&mut read).map_err(|e| lost(&e))?;
        let said: Result<Value, _> = serde_json::from_slice(&read);
        match answer.status().as_u16() {
            // (A change's answer has nothing in it.)
            200..=299 if read.is_empty() => Ok(Value::Null),
            200..=299 => said.map_err(|e| Fault::Unreachable(format!("an answer that can't be read ({e})"))),
            n => {
                let said = said.unwrap_or_default();
                tracing::debug!("Gmail said {n}: {}", text(&said["error"], "status"));
                Err(fault(n, retry_after, &said))
            }
        }
    }
}

impl Knows for Api {
    fn has(&self, message: &str, label: &str) -> Result<bool, Fault> {
        Ok(self.get(&format!("messages/{}?format=minimal", escape(message)), 20)?["labelIds"].as_array().is_some_and(|l| l.iter().any(|l| l == label)))
    }

    fn to(&self, draft: &str) -> Result<BTreeSet<String>, Fault> {
        Ok(recipients(&crate::head(&self.get(&format!("drafts/{}?format=metadata", escape(draft)), 20)?["message"])))
    }

    fn own(&self, message: &str) -> Result<bool, Fault> {
        let head = crate::head(&self.get(&format!("messages/{}?format=metadata", escape(message)), 20)?);
        Ok(Head::read(&head).from.email == self.address && recipients(&head) == BTreeSet::from([self.address.clone()]))
    }

    fn name(&self, label: &str) -> Result<String, Fault> {
        Ok(text(&self.get(&format!("labels/{}", escape(label)), 1)?, "name").to_owned())
    }

    fn me(&self) -> &str {
        &self.address
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Google's own answers, as its documentation and two real accounts
    /// gave them.
    #[test]
    fn what_an_error_means() {
        let old = |reason: &str| json!({ "error": { "code": 403, "message": "m", "errors": [{ "domain": "usageLimits", "reason": reason }] } });
        let new = json!({ "error": { "code": 403, "status": "PERMISSION_DENIED", "details": [{ "@type": "type.googleapis.com/google.rpc.ErrorInfo", "reason": "SERVICE_DISABLED", "metadata": { "consumer": "projects/1234567" } }] } });
        assert_eq!(fault(403, None, &new), Fault::Off("1234567".into()));
        assert_eq!(fault(403, None, &old("accessNotConfigured")), Fault::Off(String::new()));
        assert_eq!(fault(403, Some(7), &old("rateLimitExceeded")), Fault::Wait(Some(7)));
        assert_eq!(fault(403, None, &old("insufficientPermissions")), Fault::NotAllowed);
        assert_eq!(fault(403, None, &old("domainPolicy")), Fault::Refused(403, "m".into()));
        assert_eq!(fault(429, None, &Value::Null), Fault::Wait(None));
        assert_eq!(fault(404, None, &old("notFound")), Fault::Unknown);
        assert_eq!(fault(503, None, &Value::Null), Fault::Server(503));
    }

    #[test]
    fn what_the_guards_let_through() {
        let only = Mode::Only("Label_9".into());
        struct Some_;
        impl Knows for Some_ {
            fn has(&self, id: &str, label: &str) -> Result<bool, Fault> {
                Ok(id == "in" && label == "Label_9")
            }
            fn to(&self, draft: &str) -> Result<BTreeSet<String>, Fault> {
                Ok([if draft == "mine" { "sam@x.example" } else { "eva@x.example" }.to_owned()].into())
            }
            fn own(&self, id: &str) -> Result<bool, Fault> {
                Ok(id == "own")
            }
            fn name(&self, label: &str) -> Result<String, Fault> {
                Ok(match label {
                    "Label_1" => "Mailroom/Snoozed",
                    "Label_2" => "Mailroom/Set Aside",
                    "Label_3" => "Mailroom/Muted",
                    "Label_9" => "Mailroom test",
                    other => other,
                }
                .to_owned())
            }
            fn me(&self) -> &str {
                "sam@x.example"
            }
        }
        let any = |mode: &Mode, method: &str, path: &str, body: &Value, mail: Option<&[u8]>| guard(mode, &Change { method, path, body, mail }, &Some_).is_ok();
        let try_it = |mode: &Mode, path: &str, body: &Value| any(mode, "POST", path, body, None);
        let change = |ids: &[&str]| json!({ "ids": ids, "addLabelIds": ["STARRED"], "removeLabelIds": [] });
        assert!(try_it(&Mode::Everything, "messages/batchModify", &change(&["out"])) && !try_it(&Mode::ReadOnly, "messages/batchModify", &change(&["in"])));
        assert!(try_it(&only, "messages/batchModify", &change(&["in"])) && !try_it(&only, "messages/batchModify", &change(&["in", "out"])));
        assert!(try_it(&Mode::Everything, "labels", &json!({ "name": "x" })) && !try_it(&only, "labels", &json!({ "name": "x" })) && !try_it(&Mode::ReadOnly, "labels", &json!({ "name": "x" })));
        // What the owner wrote to themselves gets that label and no other.
        let label = |id: &str, add: &[&str], remove: &[&str]| try_it(&only, "messages/batchModify", &json!({ "ids": [id], "addLabelIds": add, "removeLabelIds": remove }));
        assert!(label("own", &["Label_9"], &[]) && !label("out", &["Label_9"], &[]));
        assert!(!label("own", &["Label_9", "STARRED"], &[]) && !label("own", &["Label_9"], &["INBOX"]) && !label("own", &["TRASH"], &[]));
        // What comes back later, of mail with the label, and nothing else.
        let later = Mode::Later("Label_9".into());
        let mark = |id: &str, add: &[&str], remove: &[&str]| try_it(&later, "messages/batchModify", &json!({ "ids": [id], "addLabelIds": add, "removeLabelIds": remove }));
        for (add, remove) in [(&["Label_1"][..], &["INBOX", "Label_2"][..]), (&["Label_2"], &["INBOX"]), (&["INBOX", "UNREAD"], &["Label_1"]), (&[], &["INBOX", "UNREAD"])] {
            assert!(mark("in", add, remove) && !mark("out", add, remove) && !mark("own", add, remove), "{add:?} {remove:?}");
        }
        for l in ["TRASH", "SPAM", "STARRED", "IMPORTANT", "Label_3", "Label_9", "Label_4", "a/b", ""] {
            assert!(!mark("in", &[l], &[]) && !mark("in", &["Label_1"], &["INBOX", l]), "{l}");
        }
        for (name, may) in [("Mailroom/Snoozed", true), ("Mailroom/Set Aside", true), ("Mailroom/Muted", false), ("Mailroom", false), ("x", false)] {
            assert_eq!(try_it(&later, "labels", &json!({ "name": name })), may, "{name}");
        }
        assert!(
            !any(&later, "POST", "drafts", &json!({}), Some(b"To: sam@x.example\r\n\r\nHi"))
                && !try_it(&later, "drafts/send", &json!({ "id": "mine" }))
                && !any(&later, "DELETE", "drafts/mine", &Value::Null, None)
        );
        // The label itself, and nothing beside it.
        let make = Mode::Label("Test".into());
        assert!(try_it(&make, "labels", &json!({ "name": "Test" })) && !try_it(&make, "labels", &json!({ "name": "Other" })));
        assert!(
            !try_it(&make, "messages/batchModify", &change(&["in"]))
                && !any(&make, "POST", "drafts", &json!({}), Some(b"To: sam@x.example\r\n\r\nHi"))
                && !try_it(&make, "drafts/send", &json!({ "id": "mine" }))
        );
        // Drafts and sending: in a trial to the owner alone, and read-only
        // not at all.
        let (mine, theirs) = (&b"To: Sam <sam@x.example>\r\n\r\nHi"[..], &b"To: sam@x.example\r\nBcc: eva@x.example\r\n\r\nHi"[..]);
        let (none, send) = (Value::Null, |id: &str| json!({ "id": id }));
        for (mode, mail, may) in [(&Mode::Everything, theirs, true), (&only, mine, true), (&only, theirs, false), (&Mode::ReadOnly, mine, false)] {
            assert_eq!(any(mode, "POST", "drafts", &json!({}), Some(mail)), may);
            assert_eq!(any(mode, "PUT", "drafts/r-12", &json!({}), Some(mail)), may);
        }
        for (mode, id, may) in [(&Mode::Everything, "theirs", true), (&only, "mine", true), (&only, "theirs", false), (&Mode::ReadOnly, "mine", false)] {
            assert_eq!(any(mode, "POST", "drafts/send", &send(id), None), may);
            assert_eq!(any(mode, "DELETE", &format!("drafts/{id}"), &none, None), may);
        }
        for (method, path, body, mail) in [
            ("POST", "drafts/send", json!({ "id": "r1", "message": { "raw": "x" } }), None),
            ("POST", "drafts/send", json!({}), None),
            ("POST", "drafts/send", send("r1"), Some(mine)),
            ("POST", "messages/send", json!({}), Some(mine)),
            ("POST", "drafts", json!({}), None),
            ("PUT", "drafts/send", json!({}), Some(mine)),
            ("PUT", "drafts/a/b", json!({}), Some(mine)),
            ("DELETE", "drafts/", Value::Null, None),
            ("DELETE", "messages/a", Value::Null, None),
            ("DELETE", "threads/a", Value::Null, None),
            ("PATCH", "settings/sendAs/a", json!({}), None),
        ] {
            assert!(!any(&Mode::Everything, method, path, &body, mail), "{method} {path} {body}");
        }
        // Filters: whole ones, that keep the mail where it is, and never in
        // a trial.
        let filter = |c: Value, a: Value| json!({ "criteria": c, "action": a });
        let good = filter(json!({ "from": "a@b.example" }), json!({ "addLabelIds": ["TRASH"] }));
        for (mode, may) in [(&Mode::Everything, true), (&only, false), (&later, false), (&make, false), (&Mode::ReadOnly, false)] {
            assert_eq!(try_it(mode, "settings/filters", &good), may, "{mode:?}");
            assert_eq!(any(mode, "DELETE", "settings/filters/ANe1Bmj_x-7", &none, None), may, "{mode:?}");
        }
        for body in [
            filter(json!({ "from": "a@b.example" }), json!({ "addLabelIds": ["TRASH"], "forward": "eva@x.example" })),
            filter(json!({ "from": "a@b.example" }), json!({ "forward": "eva@x.example" })),
            filter(json!({ "from": "a@b.example" }), json!({})),
            filter(json!({}), json!({ "addLabelIds": ["TRASH"] })),
            filter(json!({ "excludeChats": true }), json!({ "addLabelIds": ["TRASH"] })),
            json!({ "criteria": { "from": "a@b.example" }, "action": { "addLabelIds": ["TRASH"] }, "id": "x" }),
        ] {
            assert!(!try_it(&Mode::Everything, "settings/filters", &body), "{body}");
        }
        for (method, path) in [("DELETE", "settings/filters"), ("DELETE", "settings/filters/"), ("DELETE", "settings/filters/a/b"), ("DELETE", "settings/filtersx"), ("PUT", "settings/filters/a")] {
            assert!(!any(&Mode::Everything, method, path, &none, None), "{method} {path}");
        }
        // Kinds it doesn't know, whatever the mode; and a change of nothing.
        for path in ["messages/send", "drafts", "messages/a/trash", "messages/batchDelete", "settings/filters", "messages/batchModify/", "labels/Label_1"] {
            assert!(!try_it(&Mode::Everything, path, &change(&["in"])), "{path}");
        }
        for body in [change(&[]), json!({ "ids": ["a"] }), json!({ "ids": ["a"], "addLabelIds": [], "removeLabelIds": [] }), json!({ "ids": ["a"], "addLabelIds": ["SENT"], "removeLabelIds": [] })] {
            assert!(!try_it(&Mode::Everything, "messages/batchModify", &body), "{body}");
        }
    }

    #[test]
    fn a_build_for_a_first_look_stays_read_only() {
        for setting in [None, Some("no"), Some(""), Some("yes")] {
            assert!(turned_off("always", setting), "{setting:?}");
        }
        assert!(turned_off("1", None) && !turned_off("1", Some("no")) && turned_off("", Some("yes")) && !turned_off("", None));
    }

    #[test]
    fn a_token_never_prints() {
        assert_eq!(format!("{:?}", Token("ya29.secret".into())), "(token)");
    }
}
