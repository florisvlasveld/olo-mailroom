//! Which accounts there are, and where Mailroom keeps things. Most accounts
//! are Olo's, from Preferences, Integrations. Those lists are read here and
//! never written. The ones at Fastmail are Mailroom's own ([`crate::ours`]).

use std::path::{Path, PathBuf};

use olo_google::accounts::{self, Service};
use olo_mail::servers;
use olo_system::secrets;

use crate::{ours, provider::Fault};

pub const APP_ID: &str = "io.github.florisvlasveld.Mailroom";

/// Who has an account's mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Google,
    Fastmail,
    Imap,
}

impl Kind {
    /// What a key of this kind begins with. Google's have nothing in front of
    /// them: those were there first, and their copies stay where they are.
    fn word(self) -> &'static str {
        match self {
            Kind::Google => "",
            Kind::Fastmail => "fastmail:",
            Kind::Imap => "imap:",
        }
    }

    /// The name that an account of it has everywhere here: in Mailroom's own
    /// file, in a command, and for the folder of its copy. The same address
    /// can be at two providers, so an address alone doesn't tell.
    pub fn key(self, email: &str) -> String {
        format!("{}{}", self.word(), email.trim().to_lowercase())
    }

    pub fn of(key: &str) -> Kind {
        [Kind::Fastmail, Kind::Imap].into_iter().find(|k| key.starts_with(k.word())).unwrap_or(Kind::Google)
    }
}

/// The mail address in a key.
pub fn email(key: &str) -> &str {
    &key[Kind::of(key).word().len()..]
}

/// Takes a key off the front of a command's words: `imap:sam@boat.example:12`
/// is that account and `12`. (An address has no colon in it.)
pub fn split(words: &str) -> (&str, Option<&str>) {
    let begins = Kind::of(words).word().len();
    match words[begins..].split_once(':') {
        Some((a, rest)) => (&words[..begins + a.len()], Some(rest)),
        None => (words, None),
    }
}

/// One of the accounts that there are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// [`Kind::key`]. This is how it is known everywhere here.
    pub key: String,
    /// What Olo calls it, where the person gave it a name there.
    pub name: String,
    /// Mail was allowed when it signed in. (Whether it is ticked for Olo's
    /// own Mail is of no interest here.) One at Fastmail that only Olo has
    /// isn't: Olo's password opens no JMAP.
    pub allowed: bool,
    /// Who has its mail, as a sentence says it: “Gmail”, or the server's name.
    pub at: String,
    /// The server and who signs in there. When that is another one, all that
    /// is known of the mail there begins again. (Empty for a provider that
    /// has one way in.)
    pub reach: String,
}

impl Account {
    /// Not one at Fastmail that only Olo has. That is on the page with the
    /// accounts and nowhere else: not everyone wants its mail here.
    pub fn is_here(&self) -> bool {
        self.allowed || Kind::of(&self.key) != Kind::Fastmail
    }
}

/// All accounts, in Olo's order: Google's, those at Fastmail, and then those
/// with a server of their own.
pub fn all() -> Vec<Account> {
    let google =
        accounts::accounts().into_iter().map(|a| Account { key: Kind::Google.key(&a.address), name: String::new(), allowed: a.allowed(Service::Mail), at: "Gmail".into(), reach: String::new() });
    let imap = servers::imap_accounts().into_iter().map(|a| {
        let (at, port) = (a.servers.imap.host.trim().to_lowercase(), a.servers.imap.port);
        Account { key: Kind::Imap.key(&a.address), name: a.name.trim().to_owned(), allowed: true, reach: format!("{at}:{port}:{}", a.servers.username), at }
    });
    let own = ours::all();
    let known: Vec<String> = own.iter().map(|a| Kind::Fastmail.key(&a.address)).collect();
    let fastmail = |key: String, reach: String| Account { key, name: String::new(), allowed: !reach.is_empty(), at: "Fastmail".into(), reach };
    let theirs = olo_fastmail::accounts().into_iter().map(|a| Kind::Fastmail.key(&a.address)).filter(|k| !known.contains(k)).map(|k| fastmail(k, String::new()));
    let own = own.iter().map(|a| fastmail(Kind::Fastmail.key(&a.address), format!("fastmail:{}", a.since)));
    google.chain(own).chain(theirs).chain(imap).filter(|a| !email(&a.key).is_empty()).collect()
}

/// The files they are in, to be watched.
pub fn listed() -> Vec<PathBuf> {
    vec![accounts::path(), servers::path(), ours::path(), olo_fastmail::path()]
}

/// Whether this program meets stand-ins and no real account.
pub fn standin() -> bool {
    std::env::var(GOOGLE).is_ok_and(|v| is_here(&v))
}

const GOOGLE: &str = "OLO_GOOGLE_API";
/// The server to talk to instead of Fastmail's.
pub const FASTMAIL: &str = "MAILROOM_FASTMAIL";
/// The list of [`crate::ours`], and a folder instead of the keyring for its
/// keys.
pub const OURS: &str = "MAILROOM_ACCOUNTS";
pub const SECRETS: &str = "MAILROOM_SECRETS";

/// What a test gives a program: whom to talk to instead of a provider, and
/// its own lists of accounts and its own sign-ins. The first four name a
/// server.
const TESTS: [&str; 12] = [
    GOOGLE,
    "OLO_MAIL_IMAP",
    "OLO_MAIL_SMTP",
    FASTMAIL,
    "OLO_GOOGLE_ACCOUNTS",
    "OLO_GOOGLE_SECRETS",
    "OLO_MAIL_ACCOUNTS",
    "OLO_MAIL_SECRETS",
    "OLO_FASTMAIL_ACCOUNTS",
    "OLO_FASTMAIL_SECRETS",
    OURS,
    SECRETS,
];
const SERVERS: usize = 4;

/// A stand-in is on this computer.
fn is_here(server: &str) -> bool {
    server.strip_prefix("http://").unwrap_or(server).strip_prefix("127.0.0.1:").is_some_and(|port| port.parse::<u16>().is_ok())
}

/// Why there is no sign-in for an account. A program that can't reach the
/// keyring finds none either, and that is no reason to sign in again. It asks
/// the session bus, so not on a window's thread.
pub fn no_sign_in() -> Fault {
    // (A test has a folder for its keyring, and without that folder none.)
    if let Some(folder) = std::env::var_os(SECRETS) {
        return if Path::new(&folder).is_dir() { Fault::SignIn } else { Fault::NoKeyring };
    }
    if !secrets::present() {
        Fault::NoKeyring
    } else if secrets::locked() {
        Fault::Locked
    } else {
        Fault::SignIn
    }
}

/// Whether this program may start. A test has all of [`TESTS`], or none: a
/// real token or password never goes to a test's server, and a test never
/// opens the real lists or the real keyring. This is one question for all
/// kinds of accounts, so that a test which forgets one doesn't start. A
/// program built for trying things out meets only stand-ins.
pub fn check() -> Result<(), String> {
    may_start(&|k| std::env::var(k).ok().filter(|v| !v.is_empty()), cfg!(debug_assertions))
}

fn may_start(set: &dyn Fn(&str) -> Option<String>, trying: bool) -> Result<(), String> {
    let missing: Vec<&str> = TESTS.into_iter().filter(|k| set(k).is_none()).collect();
    if missing.len() == TESTS.len() {
        return if trying { Err(format!("this build is for tests and meets only stand-ins: set {}", TESTS.join(", "))) } else { Ok(()) };
    }
    if !missing.is_empty() {
        return Err(format!("a test has stand-ins for everything or for nothing. Not set: {}", missing.join(", ")));
    }
    match TESTS[..SERVERS].iter().find(|k| !set(k).is_some_and(|v| is_here(&v))) {
        Some(k) => Err(format!("{k} has to be a stand-in on this computer (127.0.0.1:…)")),
        None => Ok(()),
    }
}

/// Where the copies and Mailroom's own file are.
pub fn data() -> PathBuf {
    olo_xdg::user_data_home().unwrap_or_else(|| PathBuf::from("/nonexistent")).join("mailroom")
}

/// The folder of one account's copy. A key can have any sign in it, so all
/// but the plain ones are written as numbers.
pub fn folder(data: &std::path::Path, key: &str) -> PathBuf {
    let mut name = String::new();
    for b in key.bytes() {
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
        let value = |k: &str| {
            if k == GOOGLE {
                "http://127.0.0.1:4711"
            } else if TESTS[..SERVERS].contains(&k) {
                "127.0.0.1:4712"
            } else {
                "/a"
            }
            .to_owned()
        };
        let all = |k: &str| Some(value(k));
        assert!(may_start(&all, true).is_ok() && may_start(&all, false).is_ok());
        assert!(may_start(&|_| None, false).is_ok());
        assert!(may_start(&|_| None, true).is_err());
        // Each of them left out, and each of them alone.
        for one in TESTS {
            for trying in [true, false] {
                assert!(may_start(&|k| (k != one).then(|| value(k)), trying).unwrap_err().contains(one), "without {one}");
                assert!(may_start(&|k| (k == one).then(|| value(k)), trying).is_err(), "{one} alone");
            }
        }
        for one in &TESTS[..SERVERS] {
            for real in ["https://www.googleapis.com", "imap.boat.example:993", "127.0.0.1.boat.example:993", "http://127.0.0.1:4711@boat.example", "127.0.0.1:"] {
                assert!(may_start(&|k| Some(if k == *one { real.to_owned() } else { value(k) }), false).is_err(), "{one} at {real}");
            }
        }
    }

    #[test]
    fn a_key_says_which_provider() {
        for (kind, key) in [(Kind::Google, "sam@boat.example"), (Kind::Imap, "imap:sam@boat.example"), (Kind::Fastmail, "fastmail:sam@boat.example")] {
            assert_eq!(kind.key(" Sam@Boat.example"), key);
            assert_eq!((Kind::of(key), email(key)), (kind, "sam@boat.example"));
            assert_eq!(split(key), (key, None));
            assert_eq!(split(&format!("{key}:12")), (key, Some("12")));
            assert_eq!(split(&format!("{key}:a:b")), (key, Some("a:b")));
        }
        assert_eq!(split(""), ("", None));
    }

    #[test]
    fn a_folder_stays_in_its_place() {
        let at = |a: &str| folder("/d".as_ref(), a).to_string_lossy().into_owned();
        assert_eq!(at("sam@harbour.example"), "/d/sam@harbour.example");
        assert_eq!(at("imap:sam@harbour.example"), "/d/imap%3asam@harbour.example");
        assert_eq!(at("../x"), "/d/..%2fx");
        assert_eq!(at(".."), "/d/account2");
        assert_eq!(at(""), "/d/account0");
    }
}
