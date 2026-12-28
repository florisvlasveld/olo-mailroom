//! The client for an account, by who has its mail. Everything asks through
//! [`Provider`]. Only what Google alone has knows its client: the filters.

use std::{collections::HashMap, sync::Arc};

use mailroom_engine::{
    account::{self, Kind},
    guard::Mode,
    model::Place,
    provider::{Can, Changes, Cursor, Fault, Got, Hello, How, Mark, Page, Provider, Which},
};
use mailroom_gmail::{Api, Gmail};
use mailroom_imap::{Door, Imap, Out};
use mailroom_jmap::{Jmap, keys};

#[derive(Clone)]
struct Client {
    api: Arc<dyn Provider>,
    gmail: Option<Arc<Gmail>>,
    /// Which server it talks with ([`account::Account::reach`]).
    reach: String,
}

#[derive(Default)]
pub struct Clients(HashMap<String, Client>);

impl Clients {
    /// `mode`: what may be written now, asked for each request that writes.
    pub fn get(&mut self, key: &str, mode: fn(&str) -> Mode) -> Arc<dyn Provider> {
        self.client(key, mode).api
    }

    /// None: this account isn't Google's.
    pub fn gmail(&mut self, key: &str, mode: fn(&str) -> Mode) -> Option<Arc<Gmail>> {
        self.client(key, mode).gmail
    }

    fn client(&mut self, key: &str, mode: fn(&str) -> Mode) -> Client {
        let of = key.to_owned();
        let now = move || mode(&of);
        // (The person can give an account another server, or another key.)
        let reach = match Kind::of(key) {
            Kind::Google => String::new(),
            _ => account::all().into_iter().find(|a| a.key == key).map(|a| a.reach).unwrap_or_default(),
        };
        // (Nothing is asked with a key that was taken away.)
        let left = reach.is_empty() && Kind::of(key) != Kind::Fastmail;
        if let Some(c) = self.0.get(key).filter(|c| c.reach == reach || left) {
            return c.clone();
        }
        let shut = |why: Fault| Client { api: Arc::new(Shut { key: key.to_owned(), why }), gmail: None, reach: String::new() };
        let c = match Kind::of(key) {
            Kind::Google => {
                let g = Arc::new(Gmail::new(Api::new(key, now)));
                Client { api: g.clone(), gmail: Some(g), reach }
            }
            Kind::Imap if !reach.is_empty() => {
                let email = account::email(key).to_owned();
                let doors = move || Door::of(&email);
                match Imap::new(account::email(key), Box::new(doors), Out::of(account::email(key)), Box::new(now), &account::folder(&account::data(), key), &reach) {
                    Ok(i) => Client { api: Arc::new(i), gmail: None, reach },
                    Err(e) => {
                        tracing::warn!("what is known of an account’s mail can’t be read: {e}");
                        return shut(e);
                    }
                }
            }
            Kind::Fastmail if !reach.is_empty() => {
                let email = account::email(key);
                let api = mailroom_jmap::Api::new(&keys::server().session, email, keys::tokens(email), Box::new(now));
                Client { api: Arc::new(Jmap::new(api)), gmail: None, reach }
            }
            // (It went just now.)
            _ => return shut(Fault::Stopped),
        };
        self.0.insert(key.to_owned(), c.clone());
        c
    }
}

/// Stands where a client can't be made. It is tried again for each question.
struct Shut {
    key: String,
    why: Fault,
}

impl Shut {
    fn no<T>(&self) -> Result<T, Fault> {
        Err(self.why.clone())
    }
}

impl Provider for Shut {
    fn address(&self) -> &str {
        account::email(&self.key)
    }

    fn can(&self) -> Can {
        Can::default()
    }

    fn sends(&self) -> Option<bool> {
        None
    }

    fn hello(&self) -> Result<Hello, Fault> {
        self.no()
    }

    fn places(&self) -> Result<Vec<Place>, Fault> {
        self.no()
    }

    fn list(&self, _: &Which, _: Option<&str>) -> Result<Page, Fault> {
        self.no()
    }

    fn changes(&self, _: &Cursor) -> Result<Changes, Fault> {
        self.no()
    }

    fn fetch(&self, _: &[String], _: How) -> Result<Vec<Got>, Fault> {
        self.no()
    }

    fn conversation(&self, _: &str) -> Result<Vec<Got>, Fault> {
        self.no()
    }

    fn file(&self, _: &str, _: &str) -> Result<Vec<u8>, Fault> {
        self.no()
    }

    fn apply(&self, _: &[String], _: &Mark) -> Result<(), Fault> {
        self.no()
    }
}
