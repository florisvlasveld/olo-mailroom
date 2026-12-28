//! A provider with folders and none of Gmail's ways, for tests: it shows
//! where Gmail leaked into the engine. A message is in one folder at a
//! time, what leaves the inbox goes to an archive, and it can't search.

use std::sync::Arc;

use olo_sync::Mutex;

use super::{Happened, Ill, Mailbox, World, hex, number};
use crate::{
    model::{Place, Role},
    provider::{Alias, Can, Changes, Cursor, Event, Fault, Got, Hello, How, Mark, Message, Page, Provider, Raw, There, Went, Which},
};

pub struct Folders {
    pub world: Arc<Mutex<World>>,
    pub address: String,
    /// The next requests end so.
    pub faults: Mutex<Vec<Fault>>,
    /// The next requests of this name bring no answer. Whether they are done.
    pub lost: Mutex<Vec<(String, bool)>>,
    /// Requests that were answered, by name.
    pub asked: Mutex<Vec<String>>,
}

impl Folders {
    pub fn new(world: Arc<Mutex<World>>, address: &str) -> Folders {
        {
            // The labels of the letters become folders: the first own one a
            // message has, or the place it is in.
            let mut w = world.lock().unwrap();
            let b = w.boxes.get_mut(address).expect("an account of the stand-in");
            let folder = |id: &str, name: &str, role| Place { id: id.into(), name: name.into(), role, alone: true, shown: Default::default(), unlisted: false, colour: None };
            let mut places = vec![
                folder("in", "Inbox", Role::Inbox),
                folder("sent", "Sent", Role::Sent),
                folder("drafts", "Drafts", Role::Drafts),
                folder("archive", "Archive", Role::Archive),
                folder("junk", "Junk", Role::Spam),
                folder("trash", "Trash", Role::Trash),
            ];
            for p in b.places.iter().filter(|p| p.role == Role::Own) {
                places.push(Place { alone: true, ..p.clone() });
            }
            for k in b.messages.values_mut() {
                let has = |id: &str| k.places.contains(id);
                let own = k.places.iter().find(|p| p.starts_with("Label_")).cloned();
                let one = match () {
                    () if has("TRASH") => "trash".into(),
                    () if has("SPAM") => "junk".into(),
                    () if has("DRAFT") => "drafts".into(),
                    () if has("INBOX") => "in".into(),
                    () if own.is_some() => own.unwrap_or_default(),
                    () if has("SENT") => "sent".into(),
                    () => "archive".into(),
                };
                k.places = [one].into();
            }
            b.places = places;
            b.history.clear();
            b.drafts = b.drafts.values().map(|n| (hex(*n), *n)).collect();
        }
        Folders { world, address: address.into(), faults: Mutex::default(), lost: Mutex::default(), asked: Mutex::default() }
    }

    fn lost(&self, what: &str) -> Option<bool> {
        let mut all = self.lost.lock().unwrap();
        let at = all.iter().position(|l| l.0 == what)?;
        Some(all.remove(at).1)
    }

    fn ask<T>(&self, what: &str, f: impl FnOnce(&mut Mailbox) -> Result<T, Fault>) -> Result<T, Fault> {
        if let Some(e) = self.faults.lock().unwrap().pop() {
            return Err(e);
        }
        self.asked.lock().unwrap().push(what.to_owned());
        let mut w = self.world.lock().unwrap();
        let b = w.boxes.get_mut(&self.address).ok_or(Fault::SignIn)?;
        match b.ill {
            Ill::Well => f(b),
            Ill::Off => Err(Fault::Off(String::new())),
            Ill::NotAllowed => Err(Fault::NotAllowed),
        }
    }
}

impl Provider for Folders {
    fn address(&self) -> &str {
        &self.address
    }

    fn can(&self) -> Can {
        Can { write: 10 << 20, places: true, change: true, ..Can::default() }
    }

    fn hello(&self) -> Result<Hello, Fault> {
        self.ask("hello", |b| Ok(Hello { messages: b.messages.len() as u64, cursor: Cursor(format!("at {}", b.change)) }))
    }

    fn places(&self) -> Result<Vec<Place>, Fault> {
        self.ask("places", |b| Ok(b.places.clone()))
    }

    fn list(&self, w: &Which, page: Option<&str>) -> Result<Page, Fault> {
        self.ask("list", |b| {
            let hidden: Vec<String> = [Role::Spam, Role::Trash].into_iter().filter_map(|r| b.place(r)).collect();
            let all = b.order.iter().map(|o| o.1).filter(|n| {
                let k = &b.messages[n];
                w.place.as_ref().is_none_or(|p| k.places.contains(p))
                    && (!w.unread || k.unread)
                    && (!w.starred || k.starred)
                    && w.since.is_none_or(|s| k.at >= s * 1000)
                    && w.until.is_none_or(|s| k.at < s * 1000)
                    && w.larger.is_none_or(|l| k.size as u64 > l)
                    && (w.everywhere || w.place.is_some() || !hidden.iter().any(|h| k.places.contains(h)))
            });
            let from: usize = page.and_then(|p| p.parse().ok()).unwrap_or(0);
            let mut ids: Vec<u64> = all.skip(from).take(8).collect();
            let more = ids.len() == 8;
            ids.truncate(7);
            Ok(Page { ids: ids.iter().map(|n| (hex(*n), hex(b.messages[n].thread))).collect(), next: more.then(|| (from + 7).to_string()) })
        })
    }

    fn changes(&self, since: &Cursor) -> Result<Changes, Fault> {
        self.ask("changes", |b| {
            let since: u64 = since.0.strip_prefix("at ").and_then(|s| s.parse().ok()).ok_or(Fault::Expired)?;
            if since < b.floor {
                return Err(Fault::Expired);
            }
            let thread = |n: &u64| b.messages.get(n).map(|k| hex(k.thread)).unwrap_or_default();
            let events = b
                .history
                .iter()
                .filter(|h| h.0 > since)
                .map(|(_, h)| match h {
                    Happened::New(n) => Event::New { id: hex(*n), thread: thread(n) },
                    Happened::Gone(n) => Event::Gone { id: hex(*n) },
                    Happened::Changed(n, m) => Event::Changed { id: hex(*n), thread: thread(n), change: m.clone() },
                })
                .collect();
            Ok(Changes { events, cursor: Cursor(format!("at {}", b.change)) })
        })
    }

    fn fetch(&self, ids: &[String], how: How) -> Result<Vec<Got>, Fault> {
        self.ask("fetch", |b| Ok(ids.iter().map(|id| got(b, id, how)).collect()))
    }

    fn conversation(&self, thread: &str) -> Result<Vec<Got>, Fault> {
        self.ask("conversation", |b| Ok(b.thread(number(thread).ok_or(Fault::Unknown)?).into_iter().map(|n| got(b, &hex(n), How::Head)).collect()))
    }

    fn file(&self, _message: &str, _part: &str) -> Result<Vec<u8>, Fault> {
        Err(Fault::Unknown)
    }

    fn apply(&self, ids: &[String], mark: &Mark) -> Result<(), Fault> {
        self.ask("apply", |b| {
            let all: Vec<u64> = ids.iter().filter_map(|i| number(i)).collect();
            if all.iter().any(|n| !b.messages.contains_key(n)) {
                return Err(Fault::Unknown);
            }
            all.iter().for_each(|n| {
                b.mark(*n, mark);
            });
            Ok(())
        })
    }

    fn make_place(&self, name: &str) -> Result<Place, Fault> {
        self.ask("make_place", |b| {
            if b.places.iter().any(|p| p.name == name) {
                return Err(Fault::Refused(409, "There is a folder by that name".into()));
            }
            let p = Place { id: format!("folder {}", b.places.len()), name: name.into(), role: Role::Own, alone: true, shown: Default::default(), unlisted: false, colour: None };
            b.places.push(p.clone());
            Ok(p)
        })
    }

    fn rename_place(&self, id: &str, name: &str) -> Result<Vec<(String, String)>, Fault> {
        self.ask("rename_place", |b| if b.call(id, name, false) { Ok(Vec::new()) } else { Err(Fault::Unknown) })
    }

    fn alone_in(&self, id: &str) -> Result<usize, Fault> {
        self.ask("alone_in", |b| Ok(b.messages.values().filter(|k| k.places.iter().all(|p| p == id)).count()))
    }

    fn drop_place(&self, id: &str) -> Result<bool, Fault> {
        self.ask("drop_place", |b| {
            let empty = !b.messages.values().any(|k| k.places.contains(id));
            if empty {
                b.drop_place(id);
            }
            Ok(empty)
        })
    }

    fn met(&self, email: &str, before: i64) -> Result<bool, Fault> {
        self.ask("met", |b| {
            let junk = b.place(Role::Spam);
            Ok(b.messages.iter().filter(|m| m.1.at / 1000 < before && !junk.as_ref().is_some_and(|j| m.1.places.contains(j))).any(|(n, _)| {
                let raw = b.raw(*n).unwrap_or_default();
                crate::mail::Head::read(&raw).from.email == email || crate::compose::recipients(&raw).contains(email)
            }))
        })
    }

    fn keep_draft(&self, draft: Option<&str>, thread: Option<&str>, raw: &[u8]) -> Result<There, Fault> {
        let lost = self.lost("keep_draft");
        let done = self.ask("keep_draft", |b| {
            let (id, n) = b.keep_draft(draft, thread.and_then(number), raw, crate::clock::now().timestamp().as_millisecond()).ok_or(Fault::Unknown)?;
            Ok(there(b, &id, n))
        });
        if lost.is_some() { Err(Fault::Unreachable("no answer".into())) } else { done }
    }

    fn draft(&self, draft: &str) -> Result<Option<There>, Fault> {
        self.ask("draft", |b| Ok(b.drafts.get(draft).map(|n| there(b, draft, *n))))
    }

    fn drafts(&self) -> Result<Vec<There>, Fault> {
        self.ask("drafts", |b| Ok(b.drafts.iter().map(|(d, n)| there(b, d, *n)).collect()))
    }

    fn drop_draft(&self, draft: &str) -> Result<(), Fault> {
        self.ask("drop_draft", |b| {
            let n = *b.drafts.get(draft).ok_or(Fault::Unknown)?;
            b.remove(n);
            Ok(())
        })
    }

    fn send_draft(&self, draft: &str) -> Result<Went, Fault> {
        self.ask("send_draft", |_| Ok(()))?;
        let lost = self.lost("send_draft");
        if lost == Some(false) {
            return Err(Fault::Unreachable("no way out".into()));
        }
        let mut w = self.world.lock().unwrap();
        let n = w.send(&self.address, draft, crate::clock::now().timestamp().as_millisecond()).ok_or(Fault::Unknown)?;
        if lost.is_some() {
            return Err(Fault::Unreachable("no answer".into()));
        }
        Ok(Went::Yes(hex(n), hex(w.boxes[&self.address].messages[&n].thread)))
    }

    fn went(&self, there: &There) -> Result<Went, Fault> {
        Ok(if self.draft(&there.draft)?.is_some() { Went::No } else { Went::Unsure })
    }

    fn aliases(&self) -> Result<Vec<Alias>, Fault> {
        self.ask("aliases", |b| Ok(b.aliases.clone()))
    }
}

fn there(b: &Mailbox, draft: &str, n: u64) -> There {
    There { draft: draft.into(), message: hex(n), thread: hex(b.messages[&n].thread), to: b.raw(n).map(|r| crate::compose::recipients(&r)).unwrap_or_default() }
}

fn got(b: &Mailbox, id: &str, how: How) -> Got {
    let Some((n, k)) = number(id).and_then(|n| Some((n, b.messages.get(&n)?))) else { return Got::Gone(id.into()) };
    let raw = b.raw(n).unwrap_or_default();
    let head = raw.windows(4).position(|w| w == b"\r\n\r\n").map_or(raw.len(), |e| e + 4);
    Got::Here(Box::new(Message {
        id: id.into(),
        thread: hex(k.thread),
        at: k.at,
        size: k.size as u64,
        places: k.places.iter().cloned().collect(),
        unread: k.unread,
        starred: k.starred,
        snippet: String::new(),
        raw: match how {
            How::State => Raw::Nothing,
            How::Head => Raw::Head(raw[..head].to_vec()),
            How::Whole | How::Slim => Raw::Whole(raw),
        },
    }))
}
