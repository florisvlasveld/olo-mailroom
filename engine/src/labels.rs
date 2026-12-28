//! The labels and folders themselves: a new one, another name, and one that
//! goes. A person asks for it and waits, so it happens at the provider at
//! once, and the copy here follows. What becomes of mail is in [`crate::queue`].

use std::time::{Duration, Instant};

use crate::{
    model::{OURS, Place, Role},
    provider::{Fault, Mark, Provider, Which},
    store::{Places, Store, TO_MAKE, Trouble},
    sync::{self, Failure},
};

/// So long it waits for a round that is going on.
const PATIENCE: Duration = Duration::from_secs(30);
/// Mail can come into a folder while it is being emptied: so often it is
/// looked at again.
const TRIES: usize = 5;

/// Why it wasn't done.
#[derive(Debug)]
pub enum No {
    /// It isn't a name.
    Name,
    /// There is one that is called so.
    Taken,
    /// Others stand in it.
    Holds,
    /// A round takes long, or mail keeps coming in.
    Busy,
    Failed(Failure),
}

impl From<Fault> for No {
    fn from(f: Fault) -> No {
        No::Failed(f.into())
    }
}

impl From<Trouble> for No {
    fn from(t: Trouble) -> No {
        No::Failed(t.into())
    }
}

impl From<Failure> for No {
    fn from(f: Failure) -> No {
        No::Failed(f)
    }
}

/// A name as a person typed it, with those it stands in: without the spaces
/// around each, and without a sign that no server takes. None: it is empty.
pub fn tidy(name: &str) -> Option<String> {
    let clean: String = name.chars().filter(|c| !c.is_control()).collect();
    let levels: Vec<&str> = clean.split('/').map(str::trim).filter(|l| !l.is_empty()).collect();
    (!levels.is_empty()).then(|| levels.join("/"))
}

/// Whether a person can rename it or take it away: one of their own, and not
/// where Mailroom's own labels stand.
pub fn is_free(places: &Places, p: &Place) -> bool {
    let below = format!("{}/", p.name);
    p.role == Role::Own && !p.id.starts_with(TO_MAKE) && !OURS.iter().any(|o| o.1.starts_with(&below)) && !places.all.iter().any(|q| q.1.name.starts_with(&below) && q.1.role != Role::Own)
}

/// Whether others stand in it.
pub fn holds(places: &Places, p: &Place) -> bool {
    let below = format!("{}/", p.name);
    places.all.iter().any(|q| q.1.name.starts_with(&below))
}

fn called<'a>(places: &'a Places, name: &str) -> Option<&'a Place> {
    let name = name.to_lowercase();
    places.all.iter().map(|p| &p.1).find(|p| p.name.to_lowercase() == name)
}

/// Does something in the place of a round, after a whole one. So what waits
/// here has been sent, and names the labels as they were.
fn after_a_round<T>(store: &Store, api: &dyn Provider, now: i64, f: impl FnOnce() -> Result<T, No>) -> Result<T, No> {
    let until = Instant::now() + PATIENCE;
    let _turn = loop {
        if let Some(t) = store.lock("sync")? {
            break t;
        }
        if Instant::now() > until {
            return Err(No::Busy);
        }
        std::thread::sleep(Duration::from_millis(40));
    };
    sync::held_round(store, api, now, true, &|| false)?;
    f()
}

/// The place with this ID, if a person can change it.
fn free(store: &Store, id: &str) -> Result<Place, No> {
    let places = store.places()?;
    places.all.iter().find(|p| p.1.id == id).map(|p| p.1.clone()).filter(|p| is_free(&places, p)).ok_or_else(|| Fault::Unknown.into())
}

/// Makes a label or a folder, and those that it stands in when they aren't
/// there.
pub fn make(store: &Store, api: &dyn Provider, name: &str, now: i64) -> Result<Place, No> {
    let name = tidy(name).ok_or(No::Name)?;
    after_a_round(store, api, now, || {
        if called(&store.places()?, &name).is_some() {
            return Err(No::Taken);
        }
        let (mut whole, mut id) = (String::new(), String::new());
        for level in name.split('/') {
            let wanted = if whole.is_empty() { level.to_owned() } else { format!("{whole}/{level}") };
            // (One that is there keeps its own capitals.)
            match called(&store.places()?, &wanted) {
                Some(p) => whole.clone_from(&p.name),
                None => {
                    let p = api.make_place(&wanted)?;
                    store.made(&wanted, &p)?;
                    (whole, id) = (wanted, p.id);
                }
            }
        }
        // (The list of theirs says where it stands.)
        if let Ok(all) = api.places() {
            store.keep_places(&all)?;
        }
        store.places()?.all.into_iter().map(|p| p.1).find(|p| p.id == id).ok_or_else(|| Fault::Unknown.into())
    })
}

/// Gives one another name, in the place where it stands. The answer: it as
/// it is now, and the IDs that are others now, before and after.
pub fn rename(store: &Store, api: &dyn Provider, id: &str, last: &str, now: i64) -> Result<(Place, Vec<(String, String)>), No> {
    let last = tidy(last).filter(|n| !n.contains('/')).ok_or(No::Name)?;
    after_a_round(store, api, now, || {
        let p = free(store, id)?;
        let name = p.name.rsplit_once('/').map_or_else(|| last.clone(), |(above, _)| format!("{above}/{last}"));
        if name == p.name {
            return Ok((p, Vec::new()));
        }
        if called(&store.places()?, &name).is_some_and(|q| q.id != p.id) {
            return Err(No::Taken);
        }
        let pairs = match api.rename_place(&p.id, &name) {
            Ok(pairs) => pairs,
            // (Of several, some can have their new name already.)
            Err(f) => {
                if let Ok(all) = api.places() {
                    store.keep_places(&all)?;
                }
                return Err(f.into());
            }
        };
        store.other_ids(&pairs)?;
        store.keep_places(&api.places()?)?;
        let id = pairs.iter().find(|x| x.0 == p.id).map_or(&p.id, |x| &x.1);
        let p = store.places()?.all.into_iter().map(|p| p.1).find(|q| q.id == *id).ok_or(Fault::Unknown)?;
        Ok((p, pairs))
    })
}

/// How many mails are in one and nowhere else: they go to the archive when it
/// is taken away.
pub fn alone_in(store: &Store, api: &dyn Provider, id: &str, now: i64) -> Result<usize, No> {
    after_a_round(store, api, now, || {
        let p = free(store, id)?;
        if holds(&store.places()?, &p) {
            return Err(No::Holds);
        }
        Ok(api.alone_in(&p.id)?)
    })
}

/// Takes one away, and never a mail: where a mail has to be somewhere, all of
/// its mail goes out of it first.
pub fn delete(store: &Store, api: &dyn Provider, id: &str, now: i64) -> Result<(), No> {
    after_a_round(store, api, now, || {
        let p = free(store, id)?;
        if holds(&store.places()?, &p) {
            return Err(No::Holds);
        }
        for _ in 0..TRIES {
            if api.drop_place(&p.id)? {
                // (Gone there, so gone here, also when the list doesn't come.)
                let all = api.places().unwrap_or_else(|_| store.places().map(|l| l.all.into_iter().map(|q| q.1).filter(|q| !q.id.starts_with(TO_MAKE)).collect()).unwrap_or_default());
                store.keep_places(&all.into_iter().filter(|q| q.id != p.id).collect::<Vec<_>>())?;
                return Ok(());
            }
            empty(store, api, &p)?;
        }
        Err(No::Busy)
    })
}

/// Takes all mail out of a place. What is in no other one goes to the
/// archive: the provider sees to that, and the copy does the same.
fn empty(store: &Store, api: &dyn Provider, p: &Place) -> Result<(), No> {
    let mark = Mark { remove: vec![p.id.clone()], ..Mark::default() };
    let which = Which { place: Some(p.id.clone()), everywhere: true, ..Which::default() };
    let (mut page, mut done) = (None, std::collections::HashSet::new());
    loop {
        let got = api.list(&which, page.as_deref())?;
        let ids: Vec<String> = got.ids.into_iter().map(|i| i.0).filter(|id| !done.contains(id)).collect();
        if ids.is_empty() {
            let Some(next) = got.next else { return Ok(()) };
            page = Some(next);
            continue;
        }
        api.apply(&ids, &mark)?;
        // The archive can be new.
        if store.places()?.role(Role::Archive).is_none() {
            store.keep_places(&api.places()?)?;
        }
        store.write(|w| ids.iter().try_for_each(|id| w.said(id, &mark).map(|_| ())))?;
        // (What is left moved up in the list.)
        done.extend(ids);
        page = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_as_they_are_typed() {
        for (typed, name) in [("Fair", Some("Fair")), ("  Fair / 2027 ", Some("Fair/2027")), ("/Fair//2027/", Some("Fair/2027")), ("Fa\u{7}ir\n", Some("Fair")), (" / ", None), ("", None)] {
            assert_eq!(tidy(typed).as_deref(), name, "{typed:?}");
        }
    }
}
