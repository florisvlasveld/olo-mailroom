//! Which app email links (`mailto:`) open in on this computer: whether it is
//! Mailroom, and how it becomes that. The choice is Olo's own, the one in
//! Preferences ▸ Default Applications. It is looked at when Mailroom opens,
//! unless the person doesn't want that.

use mailroom_engine::account::APP_ID;
use olo_xdg::open::{self, Handler};

use crate::words::w;

const KIND: &str = "x-scheme-handler/mailto";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Opens {
    /// Nobody looked, or Olo doesn't know Mailroom as an app for them (one
    /// that isn't installed).
    #[default]
    Unknown,
    Here,
    /// The name of the other app. None: no app opens them.
    Elsewhere(Option<String>),
}

fn ours() -> Option<Handler> {
    open::handler_of_id(&format!("{APP_ID}.desktop")).filter(|h| matches!(h, Handler::Entry(e) if e.mime_types.iter().any(|m| m == KIND)))
}

/// Reads files, so never on a window's thread.
pub fn look() -> Opens {
    let Some(ours) = ours() else { return Opens::Unknown };
    match open::handler(KIND) {
        Some(h) if open::handler_id(&h) == open::handler_id(&ours) => Opens::Here,
        other => Opens::Elsewhere(other.map(|h| h.name())),
    }
}

/// From now on they open in Mailroom. Or why not. (Writes files.)
pub fn choose() -> Result<(), String> {
    let ours = ours().ok_or_else(|| w("Olo has no entry for Mailroom.").to_string())?;
    open::set_default(KIND, Some(&ours)).map_err(|e| e.to_string())
}
