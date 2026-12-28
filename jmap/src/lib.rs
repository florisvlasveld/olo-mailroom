//! Mail over JMAP (RFC 8620 and 8621), for Fastmail. The engine asks through
//! [`mailroom_engine::Provider`]; here that becomes calls to the server, past
//! a guard that looks at each.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::atomic::AtomicBool,
};

use mailroom_engine::{
    clock,
    model::{Place, Role},
    provider::{Alias, Can, Changes, Cursor, Event, Fault, Found, Got, Hello, How, Mark, Message, Page, Provider, Raw, There, Went, Which},
    search::Query,
};
use olo_sync::Mutex;
use serde_json::{Map, Value, json};

mod api;
mod guard;
mod heads;
pub mod keys;
pub mod net;
pub mod oauth;
mod places;
mod post;
mod slim;
pub mod standin;
mod words;

use api::{ABREAST, of};
pub use api::{Api, Session, Tokens};
pub use net::Token;
use words::Ask;

/// The conversations on a page of what was found.
const THREADS: usize = 20;
/// The names of files are looked for in so many mails at a time, and in so
/// many for one page of what was found.
const LOOK: usize = 100;
const LOOKED: usize = 2000;
/// Names of files in one question.
const NAMES: usize = 4;
/// Mail that came in this long before the last look, in seconds, is still
/// new: two clocks aren't the same.
const SLACK: i64 = 86400;
/// So far before a mail that is gone the next page of a list begins.
const STEP_BACK: u64 = 20;

/// What is known of a mail without its text.
const STATE: [&str; 7] = ["id", "threadId", "mailboxIds", "keywords", "receivedAt", "size", "preview"];

pub struct Jmap {
    api: Api,
    /// The conversations that the last question about files found, for its
    /// next pages.
    found: Mutex<(String, BTreeSet<String>)>,
    /// For each mail that was to be sent, and of which it isn't known yet
    /// whether it went: the state of the server before the first try.
    sends: Mutex<HashMap<String, String>>,
    /// That state was seen to stay the same when a mail was sent, so it says
    /// nothing.
    steady: AtomicBool,
}

pub(crate) fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn list<'a>(v: &'a Value, k: &str) -> impl Iterator<Item = &'a Value> {
    v.get(k).and_then(Value::as_array).into_iter().flatten()
}

fn names(v: &Value, k: &str) -> Vec<String> {
    list(v, k).filter_map(Value::as_str).map(str::to_owned).collect()
}

/// What is true in a set of JMAP's: `{"a": true}`.
fn set(v: &Value) -> Vec<String> {
    v.as_object().into_iter().flatten().filter(|e| *e.1 == true).map(|e| e.0.clone()).collect()
}

/// By their IDs: a server may give them in any order.
fn by_id(v: &Value) -> HashMap<&str, &Value> {
    list(v, "list").map(|m| (text(m, "id"), m)).collect()
}

/// In thousandths of a second.
fn moment(s: &str) -> i64 {
    s.parse::<jiff::Timestamp>().map_or(0, |t| t.as_millisecond())
}

fn message(m: &Value, raw: Raw) -> Message {
    let on = |k: &str| m["keywords"][k] == true;
    Message {
        id: text(m, "id").into(),
        thread: text(m, "threadId").into(),
        at: moment(text(m, "receivedAt")),
        size: m["size"].as_u64().unwrap_or(0),
        places: set(&m["mailboxIds"]),
        unread: !on("$seen"),
        starred: on("$flagged"),
        snippet: text(m, "preview").into(),
        raw,
    }
}

/// The IDs of mails, what else was asked about them, and where the next page
/// begins.
type Hits = (Vec<String>, Vec<Value>, Option<String>);

/// Where a page of a list begins: after this mail, which was at this place in
/// it.
fn page(p: Option<&str>) -> Result<Option<(u64, &str)>, Fault> {
    p.map(|p| p.split_once(' ').and_then(|(n, id)| Some((n.parse().ok()?, id))).ok_or(Fault::Unknown)).transpose()
}

/// Why one thing of a change wasn't done.
fn refused(why: &Value) -> Fault {
    Fault::Refused(400, [text(why, "description"), text(why, "type")].into_iter().find(|t| !t.is_empty()).unwrap_or("no reason").to_owned())
}

impl Jmap {
    pub fn new(api: Api) -> Jmap {
        Jmap { api, found: Mutex::default(), sends: Mutex::default(), steady: AtomicBool::new(false) }
    }

    fn role(&self, r: Role) -> Result<Option<String>, Fault> {
        Ok(self.api.places()?.iter().find(|p| p.role == r).map(|p| p.id.clone()))
    }

    /// Not in Spam or Trash.
    fn shown(&self) -> Result<Ask, Fault> {
        let hidden: Vec<Value> = self.api.places()?.iter().filter(|p| matches!(p.role, Role::Spam | Role::Trash)).map(|p| json!({ "inMailbox": p.id })).collect();
        Ok(if hidden.is_empty() { Ask::Always } else { Ask::Is(json!({ "operator": "NOT", "conditions": hidden })) })
    }

    /// The mails that answer a question, the newest first, and what `then`
    /// asks about them.
    fn query(&self, ask: &Ask, from: Option<(u64, &str)>, most: usize, threads: bool, then: Vec<(&str, Value)>) -> Result<Hits, Fault> {
        let filter = match ask {
            Ask::Never => return Ok((Vec::new(), vec![Value::Null; then.len()], None)),
            Ask::Always => Value::Null,
            Ask::Is(v) => v.clone(),
        };
        let call = |place: Value| {
            let mut a = json!({ "filter": filter, "sort": [{ "property": "receivedAt", "isAscending": false }], "limit": most, "collapseThreads": threads });
            a.as_object_mut().unwrap().extend(place.as_object().unwrap().clone());
            self.api.call([("Email/query", a)].into_iter().chain(then.iter().cloned()).collect())
        };
        let mut said = match from {
            None => call(json!({ "position": 0 }))?,
            // (New mail that comes in meanwhile moves the others.)
            Some((n, id)) => match call(json!({ "anchor": id, "anchorOffset": 1 })) {
                // The one we stopped at is gone.
                Err(Fault::Unknown) => call(json!({ "position": n.saturating_sub(STEP_BACK) }))?,
                other => other?,
            },
        };
        let first = said.remove(0);
        let ids = names(&first, "ids");
        let begins = first["position"].as_u64().unwrap_or(0);
        // (A server may give fewer than it was asked for, and says so.)
        let most = first["limit"].as_u64().map_or(most, |l| most.min(l as usize));
        let next = ids.last().filter(|_| ids.len() >= most).map(|id| format!("{} {id}", begins + ids.len() as u64));
        Ok((ids, said, next))
    }

    /// The same question about many mails, some side by side.
    fn each<T: Send, A: Sync>(&self, all: &[A], f: impl Fn(&A) -> Result<T, Fault> + Sync) -> Result<Vec<T>, Fault> {
        let mut out = Vec::with_capacity(all.len());
        for some in all.chunks(ABREAST) {
            let answers: Vec<Result<T, Fault>> = std::thread::scope(|s| {
                let runs: Vec<_> = some.iter().map(|a| s.spawn(|| f(a))).collect();
                runs.into_iter().map(|r| r.join().unwrap_or_else(|_| Err(Fault::Unreachable("a request ended by itself".into())))).collect()
            });
            for a in answers {
                out.push(a?);
            }
        }
        Ok(out)
    }

    /// Mails that this change would leave nowhere. A mail is always
    /// somewhere, so these go to the archive.
    fn nowhere(&self, ids: &[String], mark: &Mark) -> Result<BTreeSet<String>, Fault> {
        if mark.remove.is_empty() || !mark.add.is_empty() {
            return Ok(BTreeSet::new());
        }
        let said = self.api.one("Email/get", json!({ "ids": ids, "properties": ["id", "mailboxIds"] }))?;
        Ok(list(&said, "list").filter(|m| set(&m["mailboxIds"]).iter().all(|p| mark.remove.contains(p))).map(|m| text(m, "id").to_owned()).collect())
    }

    fn archive(&self) -> Result<String, Fault> {
        match self.role(Role::Archive)? {
            Some(a) => Ok(a),
            None => Ok(self.make_place("Archive")?.id),
        }
    }

    fn change(&self, ids: &[String], mark: &Mark) -> Result<(), Fault> {
        let mut patch = Map::new();
        for (all, on) in [(&mark.remove, Value::Null), (&mark.add, json!(true))] {
            patch.extend(all.iter().map(|p| (format!("mailboxIds/{p}"), on.clone())));
        }
        for (word, on) in [("$seen", mark.unread.map(|u| !u)), ("$flagged", mark.starred)] {
            patch.extend(on.map(|on| (format!("keywords/{word}"), if on { json!(true) } else { Value::Null })));
        }
        let nowhere = self.nowhere(ids, mark)?;
        let archive = if nowhere.is_empty() { None } else { Some(format!("mailboxIds/{}", self.archive()?)) };
        let each = |id: &String| {
            let mut p = patch.clone();
            if let Some(a) = archive.as_ref().filter(|_| nowhere.contains(id)) {
                p.insert(a.clone(), json!(true));
            }
            (id.clone(), Value::Object(p))
        };
        let update: Map<String, Value> = ids.iter().map(each).collect();
        let said = self.api.one("Email/set", json!({ "update": update }))?;
        let mut gone = false;
        for (_, why) in said["notUpdated"].as_object().into_iter().flatten() {
            match text(why, "type") {
                "notFound" => gone = true,
                "rateLimit" => return Err(Fault::Wait(None)),
                _ => return Err(refused(why)),
            }
        }
        if gone { Err(Fault::Unknown) } else { Ok(()) }
    }

    /// The conversations of these mails, each once and in their order.
    fn threads(ids: &[String], said: &Value) -> Vec<String> {
        let (by, mut had) = (by_id(said), BTreeSet::new());
        ids.iter().filter_map(|id| by.get(id.as_str())).map(|m| text(m, "threadId").to_owned()).filter(|t| had.insert(t.clone())).collect()
    }

    /// The mails of these conversations.
    fn mails(said: &Value) -> Vec<String> {
        list(said, "list").flat_map(|t| names(t, "emailIds")).collect()
    }

    /// A question about the names of files. The standard has no words for
    /// that. So the rest of it is asked once for each way that the names can
    /// be answered, and of what comes back the names are looked at.
    ///
    /// (With more than one way, those of the first come before those of the
    /// next. `filename:plan`, alone or with other words, has one way.)
    fn with_files(&self, q: &Query, files: &[String], from: Option<&str>) -> Result<(Vec<String>, Option<String>), Fault> {
        if files.len() > NAMES {
            return Err(Fault::Refused(400, "too many names of files".into()));
        }
        let question = format!("{:?}", q.node);
        let mut found = self.found.lock().unwrap();
        if from.is_none() || found.0 != question {
            *found = (question, BTreeSet::new());
        }
        let (mut way, mut after) = match from.map(|f| f.split_once(':').and_then(|(w, p)| Some((w.parse::<usize>().ok()?, p))).ok_or(Fault::Unknown)).transpose()? {
            None => ((1 << files.len()) - 1, None),
            Some((w, p)) => (w.min((1 << files.len()) - 1), Some(p.to_owned()).filter(|p| !p.is_empty())),
        };
        let (places, shown) = (self.api.places()?, if q.everywhere() { Ask::Always } else { self.shown()? });
        let (mut out, mut looked) = (Vec::new(), 0);
        loop {
            let has = |n: &str| files.iter().position(|f| f == n).is_some_and(|i| way & (1 << i) != 0);
            let some = if way == 0 { Ask::Always } else { Ask::Is(json!({ "hasAttachment": true })) };
            let ask = words::all(vec![words::question(&q.node, &words::Asked { places: &places, me: &self.api.address, file: &has }), some, shown.clone()]);
            let get = json!({ "#ids": of(0, "Email/query", "/ids"), "properties": ["id", "threadId", "attachments"], "bodyProperties": ["name"] });
            let (ids, said, next) = self.query(&ask, page(after.as_deref())?, LOOK, false, vec![("Email/get", get)])?;
            let by = by_id(&said[0]);
            for m in ids.iter().filter_map(|id| by.get(id.as_str())) {
                let theirs: Vec<String> = list(m, "attachments").map(|a| text(a, "name").to_lowercase()).collect();
                let is: usize = files.iter().enumerate().filter(|(_, f)| theirs.iter().any(|t| t.contains(&f.to_lowercase()))).map(|(i, _)| 1 << i).sum();
                let thread = text(m, "threadId").to_owned();
                if is == way && found.1.insert(thread.clone()) {
                    out.push(thread);
                }
            }
            looked += ids.len();
            match (next, way) {
                (None, 0) => return Ok((out, None)),
                (None, _) => (way, after) = (way - 1, None),
                (some, _) => after = some,
            }
            if out.len() >= THREADS || looked >= LOOKED {
                return Ok((out, Some(format!("{way}:{}", after.unwrap_or_default()))));
            }
        }
    }
}

impl Provider for Jmap {
    fn address(&self) -> &str {
        &self.api.address
    }

    fn can(&self) -> Can {
        Can { search: true, places: true, change: self.api.may_change(), write: self.api.most_mail(), filters: false }
    }

    fn hello(&self) -> Result<Hello, Fault> {
        // (The cursor first: what changes between the two is heard of later.)
        let said = self.api.call(vec![("Email/get", json!({ "ids": [], "properties": ["id"] })), ("Email/query", json!({ "filter": null, "limit": 1, "calculateTotal": true }))])?;
        Ok(Hello { messages: said[1]["total"].as_u64().unwrap_or(0), cursor: cursor(text(&said[0], "state")) })
    }

    fn places(&self) -> Result<Vec<Place>, Fault> {
        Ok(self.api.read_places()?.to_vec())
    }

    fn list(&self, w: &Which, from: Option<&str>) -> Result<Page, Fault> {
        let is = |on: bool, v: Value| if on { Ask::Is(v) } else { Ask::Always };
        let ask = words::all(vec![
            is(w.place.is_some(), json!({ "inMailbox": w.place })),
            is(w.unread, json!({ "notKeyword": "$seen" })),
            is(w.starred, json!({ "hasKeyword": "$flagged" })),
            is(w.since.is_some(), json!({ "after": words::moment(w.since.unwrap_or(0)) })),
            is(w.until.is_some(), json!({ "before": words::moment(w.until.unwrap_or(0)) })),
            is(w.larger.is_some(), json!({ "minSize": w.larger.unwrap_or(0) + 1 })),
            if w.everywhere { Ask::Always } else { self.shown()? },
        ]);
        let get = json!({ "#ids": of(0, "Email/query", "/ids"), "properties": ["id", "threadId"] });
        let (ids, said, next) = self.query(&ask, page(from)?, self.api.session()?.most_get, false, vec![("Email/get", get)])?;
        let by = by_id(&said[0]);
        // (One that is gone in between isn't there any more.)
        Ok(Page { ids: ids.iter().filter_map(|id| Some((id.clone(), text(by.get(id.as_str())?, "threadId").to_owned()))).collect(), next })
    }

    fn changes(&self, since: &Cursor) -> Result<Changes, Fault> {
        let (before, state) = since.0.split_once(' ').and_then(|(at, s)| Some((at.parse::<i64>().ok()?, s))).ok_or(Fault::Expired)?;
        let new = (before.min(clock::now().timestamp().as_second()) - SLACK) * 1000;
        let (mut events, mut state) = (Vec::new(), state.to_owned());
        loop {
            let of = |path: &str| of(0, "Email/changes", path);
            let said = self.api.call(vec![
                ("Email/changes", json!({ "sinceState": state, "maxChanges": self.api.session()?.most_get })),
                ("Email/get", json!({ "#ids": of("/created"), "properties": ["id", "threadId", "receivedAt"] })),
                ("Email/get", json!({ "#ids": of("/updated"), "properties": ["id", "threadId", "mailboxIds", "keywords"] })),
                ("Mailbox/get", json!({ "ids": null, "properties": ["id"] })),
            ])?;
            for m in list(&said[1], "list") {
                let (id, thread, at) = (text(m, "id").to_owned(), text(m, "threadId").to_owned(), moment(text(m, "receivedAt")));
                events.push(if at >= new { Event::New { id, thread } } else { Event::Here { id, thread, at } });
            }
            // It says which mails changed, and not what changed about them.
            // So the change is all of it: where it is now, and where not.
            let all: Vec<&str> = list(&said[3], "list").map(|m| text(m, "id")).collect();
            for m in list(&said[2], "list") {
                let on = |k: &str| m["keywords"][k] == true;
                let add = set(&m["mailboxIds"]);
                let remove = all.iter().filter(|p| !add.iter().any(|a| a == *p)).map(|p| (*p).to_owned()).collect();
                events.push(Event::Changed { id: text(m, "id").into(), thread: text(m, "threadId").into(), change: Mark { add, remove, unread: Some(!on("$seen")), starred: Some(on("$flagged")) } });
            }
            events.extend(names(&said[0], "destroyed").into_iter().map(|id| Event::Gone { id }));
            let now = text(&said[0], "newState");
            if now.is_empty() {
                return Err(Fault::Unreachable("changes without a state".into()));
            }
            let more = said[0]["hasMoreChanges"] == true && now != state;
            state = now.to_owned();
            if !more {
                return Ok(Changes { events, cursor: cursor(&state) });
            }
        }
    }

    fn fetch(&self, ids: &[String], how: How) -> Result<Vec<Got>, Fault> {
        let mut a = json!({ "properties": STATE });
        let more: &[&str] = match how {
            How::State => &[],
            How::Head => &heads::PROPERTIES,
            How::Whole => &["blobId"],
            How::Slim => {
                a["bodyProperties"] = json!(slim::PART);
                &["headers", "bodyStructure"]
            }
        };
        a["properties"].as_array_mut().unwrap().extend(more.iter().map(|p| json!(p)));
        let mut out = Vec::with_capacity(ids.len());
        for some in ids.chunks(self.api.session()?.most_get) {
            a["ids"] = json!(some);
            let said = self.api.one("Email/get", a.clone())?;
            let mails: Vec<&Value> = list(&said, "list").collect();
            let raws = match how {
                How::State => mails.iter().map(|_| Some(Raw::Nothing)).collect(),
                How::Head => mails.iter().map(|m| Some(Raw::Head(heads::lines(m)))).collect(),
                How::Whole => self.each(&mails, |m| there(self.api.load(text(m, "blobId"))).map(|r| r.map(Raw::Whole)))?,
                How::Slim => self.each(&mails, |m| there(slim::slim(m, &|blob| self.api.load(blob))).map(|r| r.map(Raw::Slim)))?,
            };
            // (One that is thrown away while it is on its way.)
            out.extend(mails.iter().zip(raws).map(|(m, raw)| match raw {
                Some(raw) => Got::Here(Box::new(message(m, raw))),
                None => Got::Gone(text(m, "id").into()),
            }));
            out.extend(names(&said, "notFound").into_iter().map(Got::Gone));
        }
        Ok(out)
    }

    fn conversation(&self, thread: &str) -> Result<Vec<Got>, Fault> {
        let ids = Jmap::mails(&self.api.one("Thread/get", json!({ "ids": [thread] }))?);
        if ids.is_empty() { Err(Fault::Unknown) } else { self.fetch(&ids, How::Head) }
    }

    fn file(&self, message: &str, part: &str) -> Result<Vec<u8>, Fault> {
        let said = self.api.one("Email/get", json!({ "ids": [message], "properties": ["bodyStructure"], "bodyProperties": ["partId", "blobId", "subParts"] }))?;
        let found = list(&said, "list").find_map(|m| slim::find(&m["bodyStructure"], part)).ok_or(Fault::Unknown)?;
        self.api.load(text(found, "blobId"))
    }

    fn apply(&self, ids: &[String], mark: &Mark) -> Result<(), Fault> {
        for some in ids.chunks(self.api.session()?.most_set) {
            match self.change(some, mark) {
                // Another program took it from its last other place at this
                // very moment: then it goes to the archive after all.
                Err(Fault::Refused(..)) if !mark.remove.is_empty() && mark.add.is_empty() => self.change(some, mark)?,
                other => other?,
            }
        }
        Ok(())
    }

    fn search(&self, q: &Query, from: Option<&str>, known: &dyn Fn(&str) -> bool) -> Result<Found, Fault> {
        let files = words::files(&q.node);
        let (threads, next, all) = if files.is_empty() {
            let shown = if q.everywhere() { Ask::Always } else { self.shown()? };
            let ask = words::all(vec![words::question(&q.node, &words::Asked { places: &self.api.places()?, me: &self.api.address, file: &|_| false }), shown]);
            let then =
                vec![("Email/get", json!({ "#ids": of(0, "Email/query", "/ids"), "properties": ["id", "threadId"] })), ("Thread/get", json!({ "#ids": of(1, "Email/get", "/list/*/threadId") }))];
            let (ids, said, next) = self.query(&ask, page(from)?, THREADS, true, then)?;
            (Jmap::threads(&ids, &said[0]), next, said.into_iter().nth(1).unwrap_or_default())
        } else {
            let (threads, next) = self.with_files(q, &files, from)?;
            let all = if threads.is_empty() { Value::Null } else { self.api.one("Thread/get", json!({ "ids": threads }))? };
            (threads, next, all)
        };
        let by: BTreeMap<&str, &Value> = by_id(&all).into_iter().collect();
        let new: Vec<String> = threads.iter().filter(|t| !known(t)).filter_map(|t| by.get(t.as_str())).flat_map(|t| names(t, "emailIds")).collect();
        let messages = if new.is_empty() { Vec::new() } else { self.fetch(&new, How::Head)? };
        Ok(Found { threads, messages, next })
    }

    fn make_place(&self, name: &str) -> Result<Place, Fault> {
        let all = self.api.read_places()?;
        // It stands below another one, which may have to be made first.
        let (above, last) = match name.rsplit_once('/') {
            Some((a, last)) if !a.is_empty() && !last.is_empty() => {
                let there = all.iter().find(|p| p.name == a).cloned();
                (Some(there.map_or_else(|| self.make_place(a), Ok)?.id), last)
            }
            _ => (None, name),
        };
        let said = self.api.one("Mailbox/set", json!({ "create": { "new": { "name": last, "parentId": above, "isSubscribed": true } } }))?;
        let id = text(&said["created"]["new"], "id").to_owned();
        if id.is_empty() {
            return Err(refused(&said["notCreated"]["new"]));
        }
        self.api.read_places()?.iter().find(|p| p.id == id).cloned().ok_or_else(|| Fault::Unreachable("a label that isn’t there".into()))
    }

    /// (Each has a name of its own there, so those below need nothing.)
    fn rename_place(&self, id: &str, name: &str) -> Result<Vec<(String, String)>, Fault> {
        let last = name.rsplit('/').next().unwrap_or(name);
        let said = self.api.one("Mailbox/set", json!({ "update": { id: { "name": last } } }))?;
        if said["updated"].get(id).is_none() {
            return Err(refused(&said["notUpdated"][id]));
        }
        self.api.read_places()?;
        Ok(Vec::new())
    }

    fn alone_in(&self, id: &str) -> Result<usize, Fault> {
        let elsewhere = json!({ "operator": "NOT", "conditions": [{ "inMailboxOtherThan": [id] }] });
        let said = self.api.one("Email/query", json!({ "filter": { "operator": "AND", "conditions": [{ "inMailbox": id }, elsewhere] }, "limit": 1, "calculateTotal": true }))?;
        said["total"].as_u64().map(|n| n as usize).ok_or_else(|| Fault::Unreachable("an answer without a number".into()))
    }

    /// (The server is told to refuse it as long as any mail has it.)
    fn drop_place(&self, id: &str) -> Result<bool, Fault> {
        let said = self.api.one("Mailbox/set", json!({ "destroy": [id], "onDestroyRemoveEmails": false }))?;
        if !names(&said, "destroyed").iter().any(|d| d == id) {
            let why = &said["notDestroyed"][id];
            match text(why, "type") {
                "mailboxHasEmail" => return Ok(false),
                "notFound" => {}
                _ => return Err(refused(why)),
            }
        }
        self.api.read_places()?;
        Ok(true)
    }

    fn met(&self, email: &str, before: i64) -> Result<bool, Fault> {
        let spam = self.role(Role::Spam)?.map_or(Ask::Always, |s| Ask::Is(json!({ "operator": "NOT", "conditions": [{ "inMailbox": s }] })));
        let who = words::any(vec![Ask::Is(json!({ "from": words::phrase(email) })), words::to(email)]);
        let ask = words::all(vec![who, Ask::Is(json!({ "before": words::moment(before) })), spam]);
        Ok(!self.query(&ask, None, 1, false, Vec::new())?.0.is_empty())
    }

    /// (The server sees for itself to which conversation it belongs.)
    fn keep_draft(&self, draft: Option<&str>, _thread: Option<&str>, raw: &[u8]) -> Result<There, Fault> {
        self.keep(draft, raw)
    }

    fn draft(&self, draft: &str) -> Result<Option<There>, Fault> {
        self.one_draft(draft)
    }

    fn drafts(&self) -> Result<Vec<There>, Fault> {
        self.all_drafts()
    }

    fn drop_draft(&self, draft: &str) -> Result<(), Fault> {
        self.drop_one(draft)
    }

    fn send_draft(&self, draft: &str) -> Result<Went, Fault> {
        self.send(draft)
    }

    fn file_sent(&self, there: &There) -> Result<(String, String), Fault> {
        self.file(&there.message)
    }

    fn went(&self, there: &There) -> Result<Went, Fault> {
        self.became(there)
    }

    fn sends(&self) -> Option<bool> {
        self.api.sends()
    }

    fn aliases(&self) -> Result<Vec<Alias>, Fault> {
        self.read_aliases()
    }
}

/// One that is gone is no fault.
fn there<T>(r: Result<T, Fault>) -> Result<Option<T>, Fault> {
    match r {
        Err(Fault::Unknown) => Ok(None),
        other => other.map(Some),
    }
}

fn cursor(state: &str) -> Cursor {
    Cursor(format!("{} {state}", clock::now().timestamp().as_second()))
}
