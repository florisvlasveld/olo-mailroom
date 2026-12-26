//! Which accounts there are, and where Mailroom keeps things. The accounts
//! are Olo's, from Preferences, Integrations. They are read here and never
//! written.

use std::path::PathBuf;

use olo_google::accounts::{self, Service};

pub const APP_ID: &str = "io.github.florisvlasveld.Mailroom";

/// One of Olo's Google accounts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// In small letters, which is how it is known everywhere here.
    pub address: String,
    /// Mail was allowed when it signed in. (Whether it is ticked for Olo's
    /// own Mail is of no interest here.)
    pub allowed: bool,
}

/// The accounts connected to Olo, in Olo's order.
pub fn all() -> Vec<Account> {
    accounts::accounts().into_iter().filter(|a| !a.address.trim().is_empty()).map(|a| Account { address: a.address.trim().to_lowercase(), allowed: a.allowed(Service::Mail) }).collect()
}

/// The file they are in, to be watched.
pub fn listed() -> PathBuf {
    accounts::path()
}

/// Whether this program meets a stand-in and no real account.
pub fn standin() -> bool {
    std::env::var("OLO_GOOGLE_API").is_ok_and(|v| v.starts_with("http://127.0.0.1:"))
}

/// Whether this program may start. A test has its own accounts, its own
/// sign-ins and its own Google, or it has none of the three: a real token
/// never goes to a test's server, and a test never opens the real
/// keyring. A program built for trying things out meets only a stand-in.
pub fn check() -> Result<(), String> {
    let set = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    may_start([set("OLO_GOOGLE_API"), set("OLO_GOOGLE_ACCOUNTS"), set("OLO_GOOGLE_SECRETS")], cfg!(debug_assertions))
}

fn may_start(three: [Option<String>; 3], trying: bool) -> Result<(), String> {
    match &three {
        [Some(api), Some(_), Some(_)] if api.starts_with("http://127.0.0.1:") => Ok(()),
        [Some(_), Some(_), Some(_)] => Err("OLO_GOOGLE_API has to be a stand-in on this computer (http://127.0.0.1:…)".into()),
        [None, None, None] if trying => Err("this build is for tests and meets only a stand-in: set OLO_GOOGLE_API, OLO_GOOGLE_ACCOUNTS and OLO_GOOGLE_SECRETS".into()),
        [None, None, None] => Ok(()),
        _ => Err("OLO_GOOGLE_API, OLO_GOOGLE_ACCOUNTS and OLO_GOOGLE_SECRETS go together: set all three or none".into()),
    }
}

/// Where the copies and Mailroom's own file are.
pub fn data() -> PathBuf {
    olo_xdg::user_data_home().unwrap_or_else(|| PathBuf::from("/nonexistent")).join("mailroom")
}

/// The folder of one account's copy. An address can have any sign in it, so
/// all but the plain ones are written as numbers.
pub fn folder(data: &std::path::Path, address: &str) -> PathBuf {
    let mut name = String::new();
    for b in address.bytes() {
        match b {
            b'a'..=b'z' | b'0'..=b'9' | b'@' | b'.' | b'-' | b'_' | b'+' => name.push(b as char),
            _ => name.push_str(&format!("%{b:02x}")),
        }
    }
    // (Never a folder that isn't one: "..", or nothing.)
    if name.trim_matches('.').is_empty() {
        name = format!("account{}", name.len());
    }
    data.join(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_and_a_real_account_never_meet() {
        let s = |v: &str| Some(v.to_owned());
        let here = s("http://127.0.0.1:4711");
        assert!(may_start([here.clone(), s("a"), s("b")], true).is_ok());
        assert!(may_start([s("https://www.googleapis.com"), s("a"), s("b")], false).is_err());
        assert!(may_start([None, None, None], false).is_ok());
        assert!(may_start([None, None, None], true).is_err());
        for few in [[here.clone(), None, None], [None, s("a"), s("b")], [here, s("a"), None]] {
            assert!(may_start(few, false).is_err());
        }
    }

    #[test]
    fn a_folder_stays_in_its_place() {
        let at = |a: &str| folder("/d".as_ref(), a).to_string_lossy().into_owned();
        assert_eq!(at("sam@harbour.example"), "/d/sam@harbour.example");
        assert_eq!(at("../x"), "/d/..%2fx");
        assert_eq!(at(".."), "/d/account2");
        assert_eq!(at(""), "/d/account0");
    }
}
