//! The one permission that Mailroom asks for itself: to change Gmail's
//! filters. Olo's own sign-in covers mail and no settings.
//!
//! It is a second sign-in, with the app that the person made for Olo, for
//! this alone. What Google gives for it stands in the login keyring under
//! Mailroom's name, beside Olo's entries and never in their place.
//!
//! Mailroom never asks Google to take it back: that ends every sign-in of
//! that app at once, so also those of Olo's Mail and Calendar. It forgets
//! its own key, and that is all.

use std::{
    path::PathBuf,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use mailroom_engine::{account, provider::Fault};
use olo_google::{
    SignIn,
    accounts::{self, Secret},
};
use olo_sync::Mutex;

use crate::net::{AGENT, Token};

const SCOPE: &str = "https://www.googleapis.com/auth/gmail.settings.basic";

/// Why it wasn't given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum No {
    /// The person stopped it here.
    Stopped,
    /// They said no at Google, or left it out.
    Refused,
    /// They gave it for this other account.
    Other(String),
    /// Olo has no sign-in for the account.
    SignIn,
    Unreachable,
    /// The keyring, or something that Google said.
    Failed(String),
}

fn attributes(address: &str) -> [(&str, &str); 3] {
    [("application", "mailroom"), ("service", "gmail-filters"), ("account", address)]
}

/// With a test's own keyring (`OLO_GOOGLE_SECRETS`) it is a file there.
fn file(address: &str) -> Option<PathBuf> {
    let name: String = address.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '@') { c } else { '_' }).collect();
    Some(PathBuf::from(std::env::var_os("OLO_GOOGLE_SECRETS")?).join("mailroom").join(format!("{name}.json")))
}

fn keep(address: &str, secret: &Secret) -> Result<(), String> {
    let (address, json) = (address.to_lowercase(), serde_json::to_vec(secret).map_err(|e| e.to_string())?);
    if let Some(f) = file(&address) {
        return f.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&f, json)).map_err(|e| e.to_string());
    }
    olo_system::secrets::store(&format!("Gmail filters: {address} (Mailroom)"), &attributes(&address), &json).map_err(|e| e.to_string())
}

fn kept(address: &str) -> Option<Secret> {
    let address = address.to_lowercase();
    let json = match file(&address) {
        Some(f) => std::fs::read(f).ok()?,
        None => olo_system::secrets::lookup(&attributes(&address)).ok()??,
    };
    serde_json::from_slice(&json).ok()
}

/// Whether the person gave it for this account. It asks the keyring, so not
/// on a window's thread.
pub fn given(address: &str) -> bool {
    kept(address).is_some()
}

/// Forgets it on this computer.
pub fn forget(address: &str) {
    let address = address.to_lowercase();
    held(|h| h.retain(|t| t.0 != address));
    match file(&address) {
        Some(f) => _ = std::fs::remove_file(f),
        None => {
            if let Err(e) = olo_system::secrets::delete(&attributes(&address)) {
                tracing::warn!("the keyring: {e}");
            }
        }
    }
}

/// Asks for it: `open` gets the address of Google's page, for the browser.
/// Then it waits until the person has answered there, for 15 minutes at
/// most, or until `stop`.
pub fn ask(address: &str, stop: &AtomicBool, open: impl FnOnce(&str)) -> Result<(), No> {
    let client = accounts::secret(address).ok_or(No::SignIn)?.client;
    let begun = SignIn::start_as(&client, &accounts::endpoints(), &format!("openid email {SCOPE}"), AGENT, Some(address)).map_err(|e| No::Failed(e.to_string()))?;
    open(begun.url());
    let signed = begun.wait(&olo_google::agent(AGENT), stop).map_err(|e| match e.as_str() {
        "stopped" => No::Stopped,
        "Google said no: you didn't allow it" => No::Refused,
        e if olo_google::unreachable(e) => No::Unreachable,
        e => No::Failed(e.to_owned()),
    })?;
    if !signed.email.trim().eq_ignore_ascii_case(address) {
        return Err(No::Other(signed.email));
    }
    if !signed.scopes.iter().any(|s| s == SCOPE) {
        return Err(No::Refused);
    }
    held(|h| h.retain(|t| !t.0.eq_ignore_ascii_case(address)));
    keep(address, &Secret { client, refresh_token: signed.refresh_token }).map_err(No::Failed)
}

type Held = Vec<(String, String, Instant)>;

/// The access tokens in hand, and until when they are good.
fn held<T>(f: impl FnOnce(&mut Held) -> T) -> T {
    static HELD: Mutex<Held> = Mutex::new(Vec::new());
    f(&mut HELD.lock().unwrap())
}

/// An access token for the filters alone. Without the permission, or when
/// Google took it back: [`Fault::NotAllowed`].
pub(crate) fn token(address: &str, fresh: bool) -> Result<Token, Fault> {
    let address = address.to_lowercase();
    if !fresh && let Some(t) = held(|h| h.iter().find(|t| t.0 == address && Instant::now() < t.2).map(|t| Token::new(&t.1))) {
        return Ok(t);
    }
    let secret = kept(&address).ok_or_else(|| match account::no_sign_in() {
        Fault::SignIn => Fault::NotAllowed,
        ours => ours,
    })?;
    let (token, lasts) = olo_google::access_token(&olo_google::agent(AGENT), &accounts::endpoints(), &secret.client, &secret.refresh_token).map_err(|e| {
        if olo_google::unreachable(&e) || e.starts_with("Google said 5") {
            Fault::Unreachable(e)
        } else {
            tracing::warn!("no access token for the filters: {e}");
            Fault::NotAllowed
        }
    })?;
    if !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Fault::Unreachable("an access token that can't be used".into()));
    }
    held(|h| {
        h.retain(|t| t.0 != address);
        h.push((address, token.clone(), Instant::now() + lasts.saturating_sub(Duration::from_secs(60))));
    });
    Ok(Token::new(&token))
}
