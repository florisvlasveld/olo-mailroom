//! The accounts that the person signs in to from Mailroom itself: those at
//! Fastmail. Olo has a list of its own for Fastmail, with passwords that open
//! no JMAP. That one is only read, for the names in it
//! ([`crate::account::all`]).
//!
//! This list has no secret in it. The keys are in the login keyring, under
//! Mailroom's name.

use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::account;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ours {
    pub address: String,
    /// When its key was given, in milliseconds: another key, another number.
    pub since: i64,
}

/// (A test has a list of its own.)
pub fn path() -> PathBuf {
    std::env::var_os(account::OURS).map(PathBuf::from).unwrap_or_else(|| account::data().join("fastmail.json"))
}

/// In the order in which they were added.
pub fn all() -> Vec<Ours> {
    read(&path()).unwrap_or_else(|e| {
        tracing::warn!("the list of accounts at Fastmail: {e}");
        Vec::new()
    })
}

/// An account that is there already keeps its place, with the new number.
pub fn add(address: &str, now: i64) -> io::Result<()> {
    change(&path(), |all| put(all, address, now))
}

pub fn remove(address: &str) -> io::Result<()> {
    change(&path(), |all| all.retain(|a| !a.address.eq_ignore_ascii_case(address.trim())))
}

fn put(all: &mut Vec<Ours>, address: &str, now: i64) {
    let address = address.trim().to_lowercase();
    match all.iter_mut().find(|a| a.address == address) {
        // (Two in the same moment are two.)
        Some(a) => a.since = now.max(a.since + 1),
        None => all.push(Ours { address, since: now }),
    }
}

fn read(at: &Path) -> io::Result<Vec<Ours>> {
    match std::fs::read(at) {
        Ok(raw) => Ok(serde_json::from_slice(&raw)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// One program at a time. A list that can't be read isn't written over.
fn change(at: &Path, f: impl FnOnce(&mut Vec<Ours>)) -> io::Result<()> {
    if let Some(folder) = at.parent() {
        crate::store::private(folder).map_err(|e| io::Error::other(e.to_string()))?;
    }
    let lock = File::create(at.with_extension("lock"))?;
    lock.lock()?;
    let mut all = read(at)?;
    f(&mut all);
    olo_xdg::replace_file(at, &serde_json::to_vec_pretty(&all)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_keeps_what_it_has() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("mailroom/fastmail.json");
        assert!(read(&at).unwrap().is_empty());
        change(&at, |all| put(all, " Sam@Boat.example", 5)).unwrap();
        change(&at, |all| put(all, "board@rowing.example", 6)).unwrap();
        // Another key for the first one, by a clock that went back.
        change(&at, |all| put(all, "sam@boat.example", 1)).unwrap();
        let now = read(&at).unwrap();
        assert_eq!(now.iter().map(|a| (a.address.as_str(), a.since)).collect::<Vec<_>>(), [("sam@boat.example", 6), ("board@rowing.example", 6)]);
        // What can't be read stays as it is.
        std::fs::write(&at, "[{").unwrap();
        assert!(change(&at, |all| put(all, "sam@boat.example", 9)).is_err());
        assert_eq!(std::fs::read(&at).unwrap(), b"[{");
    }
}
