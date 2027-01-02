//! An account as Olo keeps it: the servers in its list, and the password in
//! the keyring. Both are looked up for each new connection and only read.

use mailroom_engine::{Fault, account::no_sign_in};
use olo_mail::{
    Auth, SentCopy, Server,
    servers::{self, Security},
};

use crate::{
    Door, Out,
    post::{LOCKED, NO_KEYRING},
};

impl Door {
    /// The way in for the account with this address.
    pub fn of(address: &str) -> Result<Door, Fault> {
        let Some(listed) = servers::imap_accounts().into_iter().find(|a| a.address.trim().eq_ignore_ascii_case(address)) else { return Err(Fault::Stopped) };
        let account = listed.account();
        // (Why there is none can have a name in it. That stays in the log of
        // whoever wrote it.)
        let auth = olo_mail::auth_of(&account).map_err(|_| no_sign_in())?;
        // A password goes only to the servers that it was typed for.
        let servers = servers::servers_for(&account, &auth).map_err(|_| Fault::Unreachable("the account is being changed in Olo".into()))?;
        let (Auth::Password(password) | Auth::Saved(_, password)) = auth else { return Err(Fault::SignIn) };
        match Server::of(&account).map_err(|_| Fault::Stopped)? {
            // (A test's.)
            Server::Plain(at) => {
                let (host, port) = at.rsplit_once(':').and_then(|(h, p)| Some((h.to_owned(), p.parse().ok()?))).ok_or(Fault::Stopped)?;
                Ok(Door { host, port, pinned: None, plain: true, user: account.address, password })
            }
            Server::Remote(_) => {
                let s = servers.imap;
                Ok(Door { host: s.host, port: s.port, pinned: s.pinned, plain: s.security == Security::Plain, user: servers.username, password })
            }
        }
    }
}

impl Out {
    /// The way out of the account with this address: the server that Olo's
    /// list has for it, and never another one than its password was typed for.
    pub fn of(address: &str) -> Out {
        let (a, b) = (address.to_owned(), address.to_owned());
        let account = |address: &str| servers::imap_accounts().into_iter().find(|a| a.address.trim().eq_ignore_ascii_case(address)).map(|a| a.account());
        Out {
            hand: Box::new(move |from, to, raw| {
                let account = account(&a).ok_or("the account isn’t in Olo any more")?;
                // (Why there is none can have a name in it.)
                let auth = olo_mail::auth_of(&account).map_err(|_| match no_sign_in() {
                    Fault::NoKeyring => NO_KEYRING,
                    Fault::Locked => LOCKED,
                    _ => "there is no password for the account’s sign-in for sending",
                })?;
                olo_mail::smtp::send(&account, &auth, from, to, raw)
            }),
            copy: Box::new(move || account(&b).and_then(|a| servers::servers_of(&a)).map_or(SentCopy::Detect, |s| s.sent_copy)),
        }
    }
}
