//! The key that the person gives Mailroom for an account at Fastmail: an API
//! token that they make in Fastmail's settings. It is in the login keyring
//! under Mailroom's name, beside Olo's entries and never in their place.
//!
//! (Fastmail lets the sign-in of [`crate::oauth`] in for nobody yet. What is
//! kept here has room for its keys.)

use std::path::PathBuf;

use mailroom_engine::{account, guard::Mode, provider::Fault};
use olo_sync::Mutex;
use serde_json::json;

use crate::{Api, Token, Tokens, oauth::Server};

/// Where the person makes one: Fastmail's settings, API tokens.
pub const PAGE: &str = "https://app.fastmail.com/settings/security/tokens";

/// Fastmail's servers, or a test's.
pub fn server() -> Server {
    std::env::var(account::FASTMAIL).ok().filter(|v| !v.is_empty()).map_or_else(Server::fastmail, |v| Server::at(&v))
}

fn attributes(address: &str) -> [(&str, &str); 3] {
    [("application", "mailroom"), ("service", "fastmail"), ("account", address)]
}

/// With a test's own keyring it is a file there.
fn file(address: &str) -> Option<PathBuf> {
    let name: String = address.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '@') { c } else { '_' }).collect();
    Some(PathBuf::from(std::env::var_os(account::SECRETS)?).join("fastmail").join(format!("{name}.json")))
}

pub fn keep(address: &str, token: &Token) -> Result<(), String> {
    let (address, json) = (address.to_lowercase(), json!({ "token": token.bare() }).to_string());
    if let Some(f) = file(&address) {
        return f.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&f, json)).map_err(|e| e.to_string());
    }
    olo_system::secrets::store(&format!("Fastmail: {address} (Mailroom)"), &attributes(&address), json.as_bytes()).map_err(|e| e.to_string())
}

/// The key as it is now. It asks the keyring, so not on a window's thread.
fn kept(address: &str) -> Result<Token, Fault> {
    let address = address.to_lowercase();
    let json = match file(&address) {
        Some(f) => std::fs::read(f).ok(),
        None => olo_system::secrets::lookup(&attributes(&address)).map_err(|e| {
            tracing::warn!("the keyring: {e}");
            match account::no_sign_in() {
                Fault::SignIn => Fault::Unreachable("the keyring didn’t give the key".into()),
                ours => ours,
            }
        })?,
    };
    let v: serde_json::Value = json.and_then(|j| serde_json::from_slice(&j).ok()).ok_or_else(account::no_sign_in)?;
    v["token"].as_str().and_then(typed).ok_or(Fault::SignIn)
}

/// Forgets it on this computer. At Fastmail it stays good until the person
/// takes it away there: a program can't do that with a token.
pub fn forget(address: &str) {
    let address = address.to_lowercase();
    match file(&address) {
        Some(f) => _ = std::fs::remove_file(f),
        None => {
            if let Err(e) = olo_system::secrets::delete(&attributes(&address)) {
                tracing::warn!("the keyring: {e}");
            }
        }
    }
}

/// Gives the key for an account's requests. When one is refused the keyring
/// is asked again: the person may have given another since.
pub fn tokens(address: &str) -> Tokens {
    let (address, held) = (address.to_owned(), Mutex::new(None::<Token>));
    Box::new(move |refused| {
        let mut held = held.lock().unwrap();
        if let Some(t) = held.as_ref().filter(|_| !refused) {
            return Ok(t.clone());
        }
        let t = kept(&address)?;
        *held = Some(t.clone());
        Ok(t)
    })
}

/// What the person typed or pasted, when it can be a token at all.
pub fn typed(text: &str) -> Option<Token> {
    let text = text.trim();
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_graphic())).then(|| Token::new(text))
}

/// Whose key it is, and what it may do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Whose {
    pub address: String,
    pub read_only: bool,
    /// Mail may be sent with it.
    pub sends: bool,
}

/// Asks the server about a key. This only reads.
/// [`Fault::SignIn`]: it isn't one. [`Fault::NotAllowed`]: it opens no mail.
pub fn whose(token: &Token) -> Result<Whose, Fault> {
    let t = token.clone();
    let api = Api::new(&server().session, "", Box::new(move |_| Ok(t.clone())), Box::new(|| Mode::ReadOnly));
    let s = api.session()?;
    // (Everything here goes by the address.)
    if !s.username.contains('@') {
        return Err(Fault::Refused(200, "it doesn’t say whose key this is".into()));
    }
    Ok(Whose { address: s.username.clone(), read_only: s.read_only, sends: s.sends })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_can_be_a_token() {
        assert_eq!(typed(" fmu1-abc_123\n").map(|t| t.bare().to_owned()).as_deref(), Some("fmu1-abc_123"));
        // (Nothing of these may end up in the header of a request.)
        for no in ["", "  ", "two words", "a\r\nHost: b", "“quoted”", "Basic c2FtOnNhbQ=="] {
            assert!(typed(no).is_none(), "{no}");
        }
    }
}
