//! What a script can tell the stand-in while it runs.

use mailroom_engine::{
    filter::Filter,
    standin::{Ill, told::told},
};
use serde_json::{Value, json};

use super::{Consent, Fault, State, Trouble, some, yes};
use crate::text;

impl State {
    /// - `{"fault": {"status": 500, "reason": "", "account", "path",
    ///   "always"}}` or `{"fault": {"kind": "cut"|"drop"|"lost"|"hang", …}}`,
    ///   and `{"clear": true}`.
    /// - What every stand-in can be told (`mailroom_engine::standin::told`).
    /// - `{"consent": "yes"|"no"|"without"|ADDRESS}`: what the person does on
    ///   Google's page for the extra permission; the last is signed in as
    ///   somebody else. With "no" one that was given is taken back too.
    /// - `{"forget": "account"}`: its cursors are too old.
    /// - `{"api": {"account", "on"}}`, `{"end-tokens": true}`,
    ///   `{"page": 10}`, `{"asked": true}`, `{"pictures": true}`,
    ///   `{"left": true}`: the lists that someone left.
    /// - `{NAME: …}`: for who stands beside it by that name
    ///   ([`super::Standin::beside`]).
    pub(super) fn told(&mut self, v: &Value) -> Value {
        if let Some((other, v)) = self.beside.iter().find_map(|(name, other)| Some((other, v.get(name)?))) {
            return other(v);
        }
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
        // `{"filters": ACCOUNT}`: those it has. `{"filter": {"account",
        // "criteria", "action"}}`: one that was made at Gmail itself.
        if let Some(a) = v["filters"].as_str() {
            return self.world.boxes.get(a).map(|b| b.filters.iter().map(crate::as_filter).collect()).unwrap_or_default();
        }
        if let Some(b) = v.get("filter").and_then(|f| self.world.boxes.get_mut(text(f, "account"))) {
            let id = super::answers::new_filter(b);
            b.filters.push(Filter { id, ..crate::filter(&v["filter"]) });
        }
        if let Some(p) = v.get("api") {
            let Some(b) = self.world.boxes.get_mut(text(p, "account")) else { return json!({ "error": "no such account" }) };
            b.ill = if yes(p, "on") { Ill::Well } else { Ill::Off };
        }
        told(&mut self.world, v, super::answers::filtered).unwrap_or_else(|| json!({ "ok": true }))
    }
}
