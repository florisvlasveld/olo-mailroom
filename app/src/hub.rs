//! What this program's windows share: the copies of all accounts, two
//! threads that read and write them, and for each account one that talks
//! with its provider and one that fills its copy.
//!
//! Every change of a copy, by this program or another, reaches the windows
//! as [`Told::Book`]. An account that fails has threads of its own, so it
//! never holds up another.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use mailroom_engine::{
    account::{self, Account},
    clock,
    fill::{self, Progress, Step},
    later::{self, Then, Was},
    list::Count,
    model::Group,
    own::{self, Choice, Choices, Own, Saved},
    post::{self, Errand},
    provider::{Fault, Provider},
    queue::{Done, Shown, Verb, Waiting},
    store::{Places, Store, Trouble},
    sync::{self, Failure, State, Why},
};
use mailroom_gmail::{Api, Gmail, Mode, consent};
use olo_sync::{Condvar, Mutex};

use crate::rest;

/// With a window in front, and without one.
const IN_FRONT: Duration = Duration::from_secs(15);
const BEHIND: Duration = Duration::from_secs(60);
/// A window that comes forward asks unless it was asked just now.
const FRESH: Duration = Duration::from_secs(8);
/// Another program of ours is at it: look again.
const BUSY: Duration = Duration::from_secs(3);
/// A change leaves this long after it was made, so that a few in a row go
/// together. The service leaves it to a window for a while.
const SEND: Duration = Duration::from_millis(800);
const SEND_FOR_OTHERS: Duration = Duration::from_secs(6);
/// While a copy is being filled the windows hear of it so often.
const CALM: Duration = Duration::from_millis(250);

/// An account, as the windows show it.
#[derive(Debug, Clone, PartialEq)]
pub struct Acc {
    pub address: String,
    /// Olo may read its mail.
    pub allowed: bool,
    /// Nothing changes there: the person chose that, or the copies can't say.
    pub read_only: bool,
    /// What the person calls it.
    pub name: String,
    /// Which of the account colours it has.
    pub colour: usize,
    pub set: own::Settings,
    pub places: Places,
    pub counts: HashMap<(i64, Group), Count>,
    pub state: State,
    pub waiting: Waiting,
    /// All mail since then is here whole, in seconds.
    pub since: Option<i64>,
    pub progress: Progress,
    pub version: i64,
    pub trouble: Option<Trouble>,
}

/// All there is, at one moment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Book {
    pub accounts: Vec<Arc<Acc>>,
    pub searches: Vec<Saved>,
    pub choices: Arc<Choices>,
    /// Mail of the person's that is on its way, or that couldn't go.
    pub errands: Vec<Errand>,
    /// What the desktop answered about the keys that work everywhere
    /// ([`crate::keys::STATE`]).
    pub new_key: String,
    /// Every draft that is kept here, so that a window hears when the one it
    /// shows goes.
    pub drafts: Vec<i64>,
    /// Changes are off for every account.
    pub read_only: bool,
    pub loaded: bool,
    /// Why Mailroom's own file can't be used.
    pub trouble: Option<Trouble>,
}

impl Book {
    pub fn account(&self, address: &str) -> Option<&Arc<Acc>> {
        self.accounts.iter().find(|a| a.address == address)
    }

    /// Whether something may be changed at this account.
    pub fn may(&self, address: &str) -> bool {
        !self.read_only && self.account(address).is_some_and(|a| !a.read_only)
    }

    /// Accounts whose mail can be shown.
    pub fn ready(&self) -> impl Iterator<Item = &Arc<Acc>> {
        self.accounts.iter().filter(|a| a.allowed || !a.places.all.is_empty())
    }

    /// The provider's name for a sender's picture ring: with one account
    /// there is nothing to tell apart.
    pub fn several(&self) -> bool {
        self.ready().count() > 1
    }
}

#[derive(Clone)]
pub enum Told {
    Book(Arc<Book>),
    /// A round began or ended, or the network changed.
    Sync,
    /// A window saved the settings.
    Settings,
    /// Something was done that can be taken back, or it was.
    Steps,
    /// A draft that was open in some window no longer is, or the other way
    /// around.
    Drafts,
    /// Gmail's own filters changed, or the permission for them.
    Filters,
}

/// What a person asks for: in the mail, and about senders.
#[derive(Debug, Clone, Default)]
pub struct Ask {
    pub mail: Vec<(String, Verb, Vec<Shown>)>,
    /// What becomes of the times of those conversations.
    pub then: Then,
    /// All mail in the inbox of these senders, in every account.
    pub from: Option<(Verb, Vec<String>)>,
    pub senders: Vec<(String, Choice)>,
}

/// What was done, as it was before: it takes that back.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Did {
    pub mail: Vec<(String, Done, Vec<Was>)>,
    pub senders: Vec<(String, Choice)>,
}

impl Did {
    pub fn is_empty(&self) -> bool {
        self.mail.is_empty() && self.senders.is_empty()
    }

    fn mail(&mut self, address: &str, did: Result<(Done, Vec<Was>), Trouble>) {
        match did {
            Ok((d, w)) if d.is_empty() && w.is_empty() => {}
            Ok((d, w)) => self.mail.push((address.to_owned(), d, w)),
            Err(e) => tracing::warn!("a change: {e}"),
        }
    }

    fn senders(&mut self, own: &Own, new: &[(String, Choice)]) {
        let was = own.choices().unwrap_or_default().senders;
        for (email, c) in new {
            let old = was.get(email).cloned().unwrap_or_default();
            match own.choose(email, c) {
                Ok(()) if old == *c => {}
                Ok(()) => self.senders.push((email.clone(), old)),
                Err(e) => tracing::warn!("a sender: {e}"),
            }
        }
    }
}

type Ears = Vec<(u64, Arc<dyn Fn(Told) + Send + Sync>)>;
type Job = Box<dyn FnOnce(&mut Desk) + Send>;
/// An account's address, and what is here of its mail.
pub type Kept = (String, Store);

/// The copies, as one thread has them.
pub struct Desk {
    own: Option<Own>,
    pub stores: Vec<Kept>,
}

impl Desk {
    fn new() -> Desk {
        Desk { own: None, stores: Vec::new() }
    }

    pub fn store(&self, address: &str) -> Option<&Store> {
        self.stores.iter().find(|s| s.0 == address).map(|s| &s.1)
    }

    pub fn own(&mut self) -> Result<&Own, Trouble> {
        if self.own.is_none() {
            self.own = Some(Own::open(&account::data())?);
        }
        Ok(self.own.as_ref().expect("just opened"))
    }

    /// Both at once: what is written goes from one into the other.
    pub fn both(&mut self) -> Result<(&Own, &[Kept]), Trouble> {
        self.own()?;
        Ok((self.own.as_ref().expect("just opened"), &self.stores))
    }

    /// Opens the copy of each account that has none open here yet.
    fn fit(&mut self, accounts: &[Account]) -> Vec<(String, Trouble)> {
        self.stores.retain(|s| accounts.iter().any(|a| a.address == s.0));
        let mut bad = Vec::new();
        for a in accounts {
            if self.store(&a.address).is_none() {
                match Store::open(&account::folder(&account::data(), &a.address), &a.address) {
                    Ok(s) => self.stores.push((a.address.clone(), s)),
                    Err(e) => bad.push((a.address.clone(), e)),
                }
            }
        }
        bad
    }
}

/// One account's talk with its provider.
#[derive(Debug, Default, Clone)]
struct Talk {
    running: bool,
    due: Option<Instant>,
    last: Option<Instant>,
    /// The next change that waits can go.
    send: Option<Instant>,
    /// Someone asked for it: also an account that has to wait.
    thorough: bool,
    /// Its account left Olo: the threads end.
    gone: bool,
    /// When something is to be done about a mail that the person wrote, in
    /// seconds, and whether someone asked for it now.
    post: Option<i64>,
    ask: bool,
    /// The copy was brought up to date: the outbox looks whether its drafts
    /// are still there.
    look: bool,
}

struct Shared {
    book: Arc<Book>,
    talks: HashMap<String, Talk>,
    ears: Ears,
    front: usize,
    /// The copies changed since the windows heard of them.
    stale: bool,
    /// Something the filling waits for has changed.
    fill: u64,
}

pub struct Hub {
    shared: Mutex<Shared>,
    bell: Condvar,
    desk: Mutex<mpsc::Sender<Job>>,
    /// Two more threads, so that a long mail or a search never holds up a
    /// click.
    reads: Mutex<mpsc::Sender<Job>>,
    finds: Mutex<mpsc::Sender<Job>>,
    apis: Mutex<HashMap<String, Arc<Gmail>>>,
    next_ear: AtomicU64,
    /// No thread talks with a provider: a one-job command.
    quiet: AtomicBool,
    /// A window sends first.
    behind: AtomicBool,
}

/// While it lives, its window hears what changes.
pub struct Ear(u64);

impl Drop for Ear {
    fn drop(&mut self) {
        let gone = {
            let mut s = hub().shared.lock().unwrap();
            let at = s.ears.iter().position(|e| e.0 == self.0);
            at.map(|i| s.ears.remove(i))
        };
        drop(gone);
    }
}

fn lane(name: &str) -> mpsc::Sender<Job> {
    let (jobs, inbox) = mpsc::channel::<Job>();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let mut desk = Desk::new();
            while let Ok(job) = inbox.recv() {
                job(&mut desk);
            }
        })
        .expect("a thread for the copies");
    jobs
}

/// This program's one hub, started the first time it is asked for.
pub fn hub() -> &'static Hub {
    static HUB: OnceLock<Hub> = OnceLock::new();
    HUB.get_or_init(|| Hub {
        shared: Mutex::new(Shared { book: Arc::default(), talks: HashMap::new(), ears: Vec::new(), front: 0, stale: false, fill: 0 }),
        bell: Condvar::new(),
        desk: Mutex::new(lane("mailroom-store")),
        reads: Mutex::new(lane("mailroom-read")),
        finds: Mutex::new(lane("mailroom-find")),
        apis: Mutex::default(),
        next_ear: AtomicU64::new(1),
        quiet: AtomicBool::new(false),
        behind: AtomicBool::new(false),
    })
}

/// Whether changes are off for an account.
fn held(own: &Own, address: &str) -> Result<bool, Trouble> {
    Ok(mailroom_gmail::stays_read_only() || own.is_held(address, mailroom_gmail::read_only(None))?)
}

/// What may be written, looked up for each request that writes. When it
/// can't be read nothing may.
fn mode(address: &str) -> Mode {
    match Own::open(&account::data()).and_then(|o| held(&o, address)) {
        Ok(held) => Mode::read(Some(if held { "yes" } else { "no" })),
        Err(e) => {
            tracing::warn!("no change leaves: {e}");
            Mode::ReadOnly
        }
    }
}

impl Hub {
    /// Reads the copies and the accounts, watches them, and starts the
    /// sync.
    pub fn start(&'static self) {
        olo_net::watch();
        olo_net::on_change(|| {
            rest::forget();
            if olo_net::online() {
                hub().sync_now();
            }
            // (The foot says when it was checked last.)
            hub().stir();
            hub().tell(Told::Sync);
        });
        // (Olo's list of accounts, which Preferences writes.)
        std::mem::forget(olo_kit::watch::watch([account::listed()], move |_| hub().stir()));
        std::thread::Builder::new().name("mailroom-calm".into()).spawn(move || self.calm()).expect("a thread that waits");
        self.refresh();
    }

    /// Without a sync of its own.
    pub fn start_quietly(&'static self) {
        self.quiet.store(true, Ordering::Relaxed);
        self.refresh();
    }

    /// For the service: a window that is open sends its own changes.
    pub fn stay_behind(&self) {
        self.behind.store(true, Ordering::Relaxed);
    }

    /// The copies changed: the windows hear of it, but not all the time.
    fn stir(&self) {
        self.shared.lock().unwrap().stale = true;
        self.bell.notify_all();
    }

    fn calm(&'static self) {
        loop {
            {
                let mut s = self.shared.lock().unwrap();
                while !s.stale {
                    s = self.bell.wait(s).unwrap();
                }
                s.stale = false;
            }
            self.refresh();
            std::thread::sleep(CALM);
        }
    }

    /// Does something with the copies, on their thread.
    pub fn job(&self, f: impl FnOnce(&mut Desk) + Send + 'static) {
        let _ = self.desk.lock().unwrap().send(Box::new(f));
    }

    /// The same for reading a mail, which may take a moment and changes
    /// nothing.
    pub fn read(&'static self, f: impl FnOnce(&mut Desk) + Send + 'static) {
        self.known(move || _ = self.reads.lock().unwrap().send(self.beside(f)));
    }

    /// The same for a search.
    pub fn find(&'static self, f: impl FnOnce(&mut Desk) + Send + 'static) {
        self.known(move || _ = self.finds.lock().unwrap().send(self.beside(f)));
    }

    /// Once the accounts are known, which is at once but for the first
    /// moment of the program. (A link can start it. Its letter would have
    /// nobody to come from.)
    fn known(&'static self, then: impl FnOnce() + Send + 'static) {
        if self.book().loaded { then() } else { self.job(move |_| then()) }
    }

    fn beside(&self, f: impl FnOnce(&mut Desk) + Send + 'static) -> Job {
        let accounts: Vec<Account> = self.book().accounts.iter().map(|a| Account { address: a.address.clone(), allowed: a.allowed }).collect();
        Box::new(move |desk| {
            desk.fit(&accounts);
            f(desk);
        })
    }

    /// Does something with the copies and waits for it: for a program
    /// without a window, and for a thread of our own.
    pub fn wait<T: Send + 'static>(&self, f: impl FnOnce(&mut Desk) -> T + Send + 'static) -> Option<T> {
        let (to, from) = mpsc::channel();
        self.job(move |desk| _ = to.send(f(desk)));
        from.recv().ok()
    }

    /// Changes something the person chose, and tells everyone.
    pub fn choose(&'static self, f: impl FnOnce(&Own) -> Result<(), Trouble> + Send + 'static) {
        self.job(move |desk| {
            if let Err(e) = desk.own().and_then(f) {
                tracing::warn!("Mailroom's own file: {e}");
            }
            self.look(desk);
            self.fill_on();
        });
    }

    /// Puts conversations on top of the inbox, or takes them away from there.
    pub fn first(&'static self, all: Vec<(String, String)>, on: bool) {
        self.job(move |desk| {
            let done = desk.both().and_then(|(own, stores)| {
                for (address, thread) in &all {
                    if let Some((_, s)) = stores.iter().find(|s| s.0 == *address) {
                        own.set_priority(s, thread, on)?;
                    }
                }
                Ok(())
            });
            if let Err(e) = done {
                tracing::warn!("Mailroom's own file: {e}");
            }
            self.look(desk);
        });
    }

    /// Changes off, or on again, for all accounts or for one.
    pub fn read_only(&'static self, on: bool, one: Option<String>) {
        let all: Vec<String> = self.book().accounts.iter().map(|a| a.address.clone()).collect();
        self.choose(move |own| own.hold(&all, one.as_deref(), on, mailroom_gmail::read_only(None)));
    }

    /// The filling looks again at what there is to do.
    fn fill_on(&self) {
        self.shared.lock().unwrap().fill += 1;
        self.bell.notify_all();
    }

    /// Does what a person asked for, in every account it touches. `then`
    /// hears how it can be taken back before any window has the new copy.
    /// When changes are off nothing happens to the mail.
    pub fn act(&'static self, ask: Ask, then: impl FnOnce(Did) + Send + 'static) {
        self.job(move |desk| self.act_now(desk, ask, then));
    }

    /// The same as a part of a job.
    pub fn act_now(&'static self, desk: &mut Desk, ask: Ask, then: impl FnOnce(Did)) {
        self.change_now(
            desk,
            move |own, stores, book, did| {
                let now = clock::seconds();
                // (First, so that what comes in is sorted by it.)
                did.senders(own, &ask.senders);
                for (address, store) in stores.iter().filter(|s| book.may(&s.0)) {
                    for (_, verb, on) in ask.mail.iter().filter(|w| w.0 == *address) {
                        did.mail(address, later::act(own, store, verb, on, ask.then, now));
                    }
                    for (verb, email) in ask.from.iter().flat_map(|(v, all)| all.iter().map(move |e| (v, e))) {
                        let edits = store.edits_from(verb, email);
                        did.mail(address, edits.and_then(|e| if e.is_empty() { Ok(Done::default()) } else { store.act(&e, now) }).map(|d| (d, Vec::new())));
                    }
                }
            },
            then,
        );
    }

    /// Takes steps back. What `then` gets does them again.
    pub fn undo(&'static self, was: Did, then: impl FnOnce(Did) + Send + 'static) {
        self.change(
            move |own, stores, book, did| {
                did.senders(own, &was.senders);
                for (address, done, times) in was.mail.iter().rev().filter(|m| book.may(&m.0)) {
                    if let Some((_, store)) = stores.iter().find(|s| s.0 == *address) {
                        did.mail(address, later::undo(own, store, done, times, clock::seconds()));
                    }
                }
            },
            then,
        );
    }

    fn change(&'static self, f: impl FnOnce(&Own, &[Kept], &Book, &mut Did) + Send + 'static, then: impl FnOnce(Did) + Send + 'static) {
        self.job(move |desk| self.change_now(desk, f, then));
    }

    fn change_now(&'static self, desk: &mut Desk, f: impl FnOnce(&Own, &[Kept], &Book, &mut Did), then: impl FnOnce(Did)) {
        let mut did = Did::default();
        let book = self.book();
        match desk.both() {
            Ok((own, stores)) => f(own, stores, &book, &mut did),
            Err(e) => tracing::warn!("Mailroom's own file: {e}"),
        }
        // (Who was blocked and isn't now, whatever took it back.)
        let after = desk.own().and_then(|o| o.choices()).unwrap_or_default();
        let back: Vec<String> = did.senders.iter().filter(|(e, was)| was.is_blocked() && !after.is_blocked(e)).map(|s| s.0.clone()).collect();
        if !back.is_empty() {
            crate::filters::let_back(back);
        }
        then(did);
        self.look(desk);
    }

    /// What the copies say now goes to every window that doesn't have it.
    pub fn refresh(&'static self) {
        self.job(move |desk| self.look(desk));
    }

    fn look(&'static self, desk: &mut Desk) {
        let accounts = account::all();
        let bad = desk.fit(&accounts);
        let was = self.book();
        // (Who left Olo takes the permission for filters along.)
        let gone: Vec<String> = was.accounts.iter().map(|a| a.address.clone()).filter(|a| !accounts.is_empty() && !accounts.iter().any(|b| b.address == *a)).collect();
        if !gone.is_empty() {
            _ = std::thread::Builder::new().name("mailroom-gone".into()).spawn(move || gone.iter().for_each(|a| consent::forget(a)));
        }
        let mut book = Book { loaded: true, ..Book::default() };
        let mut own = HashMap::new();
        let mut post = Vec::new();
        let mut held_now = HashMap::new();
        match desk.own() {
            Ok(o) => {
                book.errands = o.errands().unwrap_or_default();
                book.drafts = o.begun().unwrap_or_default();
                book.searches = o.searches().unwrap_or_default();
                book.choices = Arc::new(o.choices().unwrap_or_default());
                let off = accounts.iter().map(|a| Ok((a.address.clone(), held(o, &a.address)?))).collect::<Result<HashMap<_, _>, Trouble>>();
                match off {
                    Ok(all) => (book.read_only, held_now) = (!all.is_empty() && all.values().all(|h| *h), all),
                    Err(e) => (book.read_only, book.trouble) = (true, Some(e)),
                }
                book.new_key = o.setting(crate::keys::STATE).ok().flatten().unwrap_or_default();
                own = accounts.iter().map(|a| (a.address.clone(), o.account(&a.address).unwrap_or_default())).collect();
                post = accounts.iter().map(|a| (a.address.clone(), next(o, &a.address, is_held(&held_now, &a.address)))).collect();
            }
            Err(e) => (book.read_only, book.trouble) = (true, Some(e)),
        }
        // (Colours that were chosen are taken first.)
        let taken: Vec<usize> = own.values().filter_map(|s| s.colour).map(|c| c as usize).collect();
        let mut free = (0..).filter(|c| !taken.contains(c));
        for a in &accounts {
            let set = own.remove(&a.address).unwrap_or_default();
            let colour = set.colour.map_or_else(|| free.next().unwrap_or(0), |c| c as usize);
            let name = if set.name.is_empty() { a.address.clone() } else { set.name.clone() };
            let mut acc = Acc {
                address: a.address.clone(),
                allowed: a.allowed,
                read_only: is_held(&held_now, &a.address),
                name,
                colour,
                set,
                places: Places::default(),
                counts: HashMap::new(),
                state: State::default(),
                waiting: Waiting::default(),
                since: None,
                progress: Progress::default(),
                version: 0,
                trouble: bad.iter().find(|b| b.0 == a.address).map(|b| b.1.clone()),
            };
            if let Some(s) = desk.store(&a.address)
                && let Err(e) = s.choose(book.choices.clone()).and_then(|()| show(s, &mut acc))
            {
                tracing::warn!("reading a copy: {e}");
                acc.trouble = Some(e);
            }
            // (The same one again where nothing changed.)
            book.accounts.push(match was.account(&a.address) {
                Some(o) if **o == acc => o.clone(),
                _ => Arc::new(acc),
            });
        }
        // Every copy has a marker that is written with each change.
        self.watch(desk);
        if book == *was {
            return self.post_at(post);
        }
        let book = Arc::new(book);
        self.shared.lock().unwrap().book = book.clone();
        self.staff(&book);
        if book.errands != was.errands {
            crate::acts::gone(&book.errands);
        }
        self.post_at(post);
        self.tell(Told::Book(book));
    }

    fn watch(&'static self, desk: &Desk) {
        type Watched = (Vec<PathBuf>, Option<olo_kit::watch::Watch>);
        static WATCH: Mutex<Watched> = Mutex::new((Vec::new(), None));
        let files: Vec<PathBuf> = desk.stores.iter().map(|s| s.1.marker()).chain(desk.own.iter().map(Own::marker)).collect();
        let mut w = WATCH.lock().unwrap();
        if w.0 != files {
            *w = (files.clone(), olo_kit::watch::watch(files, move |_| hub().stir()));
            // (What was written between the reading and this is seen now.)
            self.stir();
        }
    }

    /// When each account's mail is to be looked after next.
    fn post_at(&self, at: Vec<(String, Option<i64>)>) {
        let mut changed = false;
        {
            let mut s = self.shared.lock().unwrap();
            for (address, at) in at {
                if let Some(t) = s.talks.get_mut(&address)
                    && t.post != at
                {
                    (t.post, changed) = (at, true);
                }
            }
        }
        if changed {
            self.bell.notify_all();
        }
    }

    /// The client for an account's mail.
    pub fn api(&self, address: &str) -> Arc<Gmail> {
        self.apis
            .lock()
            .unwrap()
            .entry(address.to_owned())
            .or_insert_with(|| {
                Arc::new(Gmail::new(Api::new(address, {
                    let a = address.to_owned();
                    move || mode(&a)
                })))
            })
            .clone()
    }

    /// Three threads for each account that Olo has, and none for the others.
    fn staff(&'static self, book: &Book) {
        if self.quiet.load(Ordering::Relaxed) {
            return;
        }
        let mut new = Vec::new();
        {
            let mut s = self.shared.lock().unwrap();
            for (address, t) in &mut s.talks {
                t.gone = !book.accounts.iter().any(|a| a.address == *address && a.allowed);
            }
            for a in book.accounts.iter().filter(|a| a.allowed) {
                if !s.talks.contains_key(&a.address) {
                    s.talks.insert(a.address.clone(), Talk { due: Some(Instant::now()), ask: true, ..Talk::default() });
                    new.push(a.address.clone());
                }
                let t = s.talks.get_mut(&a.address).expect("just put there");
                let first = Instant::now() + if self.behind.load(Ordering::Relaxed) { SEND_FOR_OTHERS } else { SEND };
                // (Another change doesn't put the first one off.)
                t.send = (a.waiting.changes > 0 && !a.read_only).then(|| t.send.filter(|was| *was > Instant::now()).map_or(first, |was| was.min(first)));
            }
        }
        self.bell.notify_all();
        for address in new {
            let (fills, posts) = (address.clone(), address.clone());
            let started = std::thread::Builder::new()
                .name("mailroom-sync".into())
                .spawn(move || self.syncing(&address))
                .and_then(|_| std::thread::Builder::new().name("mailroom-fill".into()).spawn(move || self.filling(&fills)))
                .and_then(|_| std::thread::Builder::new().name("mailroom-post".into()).spawn(move || self.posting(&posts)));
            if let Err(e) = started {
                tracing::warn!("no thread for the sync: {e}");
            }
        }
    }

    /// The person asked for it.
    pub fn sync_now(&self) {
        {
            let mut s = self.shared.lock().unwrap();
            for t in s.talks.values_mut() {
                (t.due, t.thorough, t.ask) = (Some(Instant::now()), true, true);
            }
            s.fill += 1;
        }
        self.bell.notify_all();
    }

    /// A window came to the front, or left it.
    pub fn front(&self, on: bool) {
        {
            let mut s = self.shared.lock().unwrap();
            s.front = if on { s.front + 1 } else { s.front.saturating_sub(1) };
            if on {
                for t in s.talks.values_mut().filter(|t| t.last.is_none_or(|l| l.elapsed() > FRESH)) {
                    t.due = Some(Instant::now());
                }
            }
        }
        self.bell.notify_all();
    }

    pub fn book(&self) -> Arc<Book> {
        self.shared.lock().unwrap().book.clone()
    }

    /// Whether a round is running for any account.
    pub fn running(&self) -> bool {
        self.shared.lock().unwrap().talks.values().any(|t| t.running)
    }

    /// Calls `f` with what changes from now on, on another thread: a
    /// window sends itself a message.
    #[must_use]
    pub fn listen(&self, f: impl Fn(Told) + Send + Sync + 'static) -> Ear {
        let id = self.next_ear.fetch_add(1, Ordering::Relaxed);
        self.shared.lock().unwrap().ears.push((id, Arc::new(f)));
        Ear(id)
    }

    pub fn settings(&self) {
        self.tell(Told::Settings);
    }

    pub fn say(&self, told: Told) {
        self.tell(told);
    }

    fn tell(&self, told: Told) {
        let ears: Vec<_> = self.shared.lock().unwrap().ears.iter().map(|e| e.1.clone()).collect();
        for f in ears {
            f(told.clone());
        }
    }

    /// The last thing a program does: what was done just before its last
    /// window closed still leaves when no service is there to send it.
    pub fn finish(&'static self) {
        let waits = self.wait(|desk| {
            // (Also one that is on its way: this program's end cuts it off.)
            let mail = desk.own().is_ok_and(|o| o.let_go(clock::seconds()).unwrap_or(false));
            mail || desk.stores.iter().any(|s| self.book().may(&s.0) && s.1.waiting().is_ok_and(|w| w.changes > 0))
        });
        if waits == Some(true) && !self.book().read_only && olo_net::online() && !crate::service::running() {
            crate::service::start(&["--sync"], None);
        }
    }

    fn gone(&self, address: &str) -> bool {
        self.shared.lock().unwrap().talks.get(address).is_none_or(|t| t.gone)
    }

    /// One account's thread: sleeps until a round is due.
    fn syncing(&'static self, address: &str) {
        let api = self.api(address);
        let mut store: Option<Store> = None;
        loop {
            let thorough = {
                let mut s = self.shared.lock().unwrap();
                loop {
                    let now = Instant::now();
                    let Some(t) = s.talks.get_mut(address) else { return };
                    if t.gone {
                        s.talks.remove(address);
                        return;
                    }
                    match [t.due, t.send].into_iter().flatten().min() {
                        Some(due) if due <= now => {
                            (t.due, t.send, t.running) = (None, None, true);
                            break std::mem::take(&mut t.thorough);
                        }
                        Some(due) => s = self.bell.wait_timeout(s, due - now).unwrap().0,
                        None => s = self.bell.wait(s).unwrap(),
                    }
                }
            };
            self.tell(Told::Sync);
            if store.is_none() {
                store = Store::open(&account::folder(&account::data(), address), address).inspect_err(|e| tracing::warn!("sync: {e}")).ok();
            }
            let done = match &store {
                Some(s) => {
                    _ = s.choose(self.book().choices.clone());
                    sync::round(s, &*api, clock::seconds(), thorough, &|| self.gone(address))
                }
                None => Err(Failure::There(Fault::Stopped)),
            };
            let state = store.as_ref().and_then(|s| s.state().ok()).unwrap_or_default();
            if let Err(e) = &done {
                tracing::info!("sync: {e}");
            }
            {
                let mut s = self.shared.lock().unwrap();
                let usual = if s.front > 0 { IN_FRONT } else { BEHIND };
                let Some(t) = s.talks.get_mut(address) else { return };
                (t.running, t.last) = (false, Some(Instant::now()));
                let after = match &done {
                    Ok(r) if r.skipped && state.until <= clock::seconds() => BUSY,
                    Err(Failure::Here(_)) => Duration::from_secs(60),
                    // (With a window in front it is tried again when it may.
                    // What needs the person waits for them.)
                    _ if state.until > clock::seconds() => Duration::from_secs((state.until - clock::seconds()) as u64 + 1),
                    _ => usual,
                };
                // (A draft that was only looked at here may be another one
                // there by now.)
                if done.as_ref().is_ok_and(|r| !r.skipped) {
                    t.look = true;
                    self.bell.notify_all();
                }
                let next = Instant::now() + after;
                // (Someone may have asked during the round.)
                t.due = Some(t.due.map_or(next, |d| d.min(next)));
            }
            self.refresh();
            self.tell(Told::Sync);
        }
    }

    /// Answers to invitations go on to Datebook, which can take a while.
    fn tell_datebook(&self) {
        if let Err(e) = std::thread::Builder::new().name("mailroom-datebook".into()).spawn(crate::apps::tell_datebook) {
            tracing::warn!("no thread to ask Datebook with: {e}");
        }
    }

    /// One account's third thread: keeps drafts, and sends mail when its time
    /// has come.
    fn posting(&'static self, address: &str) {
        let api = self.api(address);
        let mut desk = None;
        loop {
            let asked = {
                let mut s = self.shared.lock().unwrap();
                loop {
                    let now = clock::seconds();
                    let Some(t) = s.talks.get_mut(address).filter(|t| !t.gone) else { return };
                    let look = std::mem::take(&mut t.look);
                    if std::mem::take(&mut t.ask) {
                        break true;
                    }
                    if look {
                        break false;
                    }
                    s = match t.post {
                        Some(at) if at <= now => {
                            t.post = None;
                            break false;
                        }
                        // (Asleep the clock that counts this down stands
                        // still.)
                        Some(at) => self.bell.wait_timeout(s, Duration::from_secs((at - now).clamp(1, 900) as u64)).unwrap().0,
                        None => self.bell.wait(s).unwrap(),
                    };
                }
            };
            if desk.is_none() {
                let store = Store::open(&account::folder(&account::data(), address), address);
                desk = Own::open(&account::data()).and_then(|o| Ok((o, store?))).inspect_err(|e| tracing::warn!("the outbox: {e}")).ok();
            }
            let again = match &desk {
                Some((own, store)) => {
                    _ = store.choose(self.book().choices.clone());
                    aliases(store, &*api);
                    let done = post::round(own, store, &*api, clock::seconds(), asked, &|| self.gone(address));
                    let busy = done.as_ref().is_ok_and(|r| r.skipped);
                    if let Err(e) = done {
                        tracing::info!("the outbox: {e}");
                    }
                    let off = !self.book().may(address);
                    if !off && let Err(e) = later::round(own, store, clock::seconds()) {
                        tracing::warn!("what comes back: {e}");
                    }
                    if !off && own.next_said().is_ok_and(|at| at.is_some_and(|at| at <= clock::seconds())) {
                        self.tell_datebook();
                    }
                    let next = next(own, address, off);
                    next.map(|n| n.max(clock::seconds() + if busy { 2 } else { 1 }))
                }
                None => Some(clock::seconds() + 60),
            };
            if let Some(t) = self.shared.lock().unwrap().talks.get_mut(address) {
                t.post = again;
            }
            self.refresh();
        }
    }

    /// One account's other thread: fetches what isn't here yet.
    fn filling(&'static self, address: &str) {
        let api = self.api(address);
        let mut store: Option<Store> = None;
        let mut seen = 0;
        while !self.gone(address) {
            if store.is_none() {
                store = Store::open(&account::folder(&account::data(), address), address).ok();
            }
            let set = self.book().account(address).map(|a| a.set.clone()).unwrap_or_default();
            let was = rest::known();
            let why = rest::now(|| hub().fill_on());
            if was != why {
                self.tell(Told::Sync);
            }
            let step = match &store {
                Some(s) if why.is_some() && s.readable().unwrap_or(false) => Ok(Step::Wait(rest::LOOK_AGAIN)),
                Some(s) => match s.lock("fill") {
                    Ok(Some(_turn)) => {
                        _ = s.choose(self.book().choices.clone());
                        fill::step(s, &*api, &set, &clock::now())
                    }
                    // (Another program of ours does it.)
                    _ => Ok(Step::Wait(Duration::from_secs(5))),
                },
                None => Ok(Step::Wait(Duration::from_secs(60))),
            };
            let wait = match step {
                Ok(Step::More) => continue,
                Ok(Step::Wait(d)) => d,
                // (Tomorrow the period begins a day later.)
                Ok(Step::Done) => Duration::from_secs(3600),
                Err(e) => {
                    tracing::info!("filling: {e}");
                    match e {
                        Failure::There(Fault::Wait(Some(n))) => Duration::from_secs(n.clamp(1, 3600) as u64),
                        Failure::There(Fault::Wait(None)) => Duration::from_secs(20),
                        _ => Duration::from_secs(60),
                    }
                }
            };
            let until = Instant::now() + wait;
            let mut s = self.shared.lock().unwrap();
            while s.fill == seen && !s.talks.get(address).is_none_or(|t| t.gone) {
                let now = Instant::now();
                if now >= until {
                    break;
                }
                s = self.bell.wait_timeout(s, until - now).unwrap().0;
            }
            seen = s.fill;
        }
    }
}

/// When something is to be done by itself in this account: a letter goes,
/// or a conversation comes back. That changes mail, so not when changes are
/// off.
/// (What isn't known is off.)
fn is_held(all: &HashMap<String, bool>, address: &str) -> bool {
    all.get(address).copied().unwrap_or(true)
}

fn next(own: &Own, address: &str, off: bool) -> Option<i64> {
    if off { own.next_post(address) } else { own.next(address) }.unwrap_or_default()
}

/// The addresses that the person may write from, asked for once a day.
pub fn aliases(store: &Store, api: &dyn Provider) {
    const AT: &str = "aliases-at";
    let now = clock::seconds();
    let last = store.meta(AT).ok().flatten().and_then(|t| t.parse::<i64>().ok()).unwrap_or(0);
    if now - last < 24 * 3600 || !olo_net::online() {
        return;
    }
    match api.aliases() {
        Ok(all) => {
            let kept = store.set_aliases(&all).and_then(|()| store.set_meta(AT, Some(&now.to_string())));
            if let Err(e) = kept {
                tracing::warn!("the addresses to write from: {e}");
            }
        }
        Err(e) => tracing::info!("the addresses to write from: {e}"),
    }
}

/// What a window shows of a copy.
fn show(s: &Store, a: &mut Acc) -> Result<(), Trouble> {
    a.version = s.version()?;
    a.places = s.places()?;
    a.counts = s.counts()?;
    a.waiting = s.waiting()?;
    a.since = s.complete_since()?;
    a.progress = s.progress()?;
    // (When it was asked last changes with every round. Nobody has to hear
    // of that by itself, but for whoever has no network now.)
    a.state = s.state()?;
    if a.state.why == Why::Fine && olo_net::online() {
        a.state = State { synced: a.state.synced.min(1), ..State::default() };
    }
    Ok(())
}

/// Runs something that asks a provider, on a thread of its own with a copy
/// of its own.
pub fn away<T: Send + 'static>(address: &str, f: impl FnOnce(&Store, &dyn Provider) -> Result<T, Failure> + Send + 'static, then: impl FnOnce(Result<T, Failure>) + Send + 'static) {
    let address = address.to_owned();
    let started = std::thread::Builder::new().name("mailroom-away".into()).spawn(move || {
        let api = hub().api(&address);
        let done = Store::open(&account::folder(&account::data(), &address), &address).map_err(Failure::from).and_then(|s| {
            _ = s.choose(hub().book().choices.clone());
            f(&s, &*api)
        });
        then(done);
    });
    if let Err(e) = started {
        tracing::warn!("no thread for a request: {e}");
    }
}
