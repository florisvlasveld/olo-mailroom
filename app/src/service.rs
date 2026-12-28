//! `mailroom --service`: keeps the copies in step and tells of new mail
//! while no window is open. The session starts it at login, and a window
//! starts it when it isn't there.
//!
//! It sleeps until something changes: the hub's threads talk with Gmail,
//! and wake it when a copy, a setting or a notification's button does
//! something.

use std::{
    collections::HashMap,
    fs::{File, OpenOptions, TryLockError},
    os::unix::process::CommandExt as _,
    path::PathBuf,
    process::{Command, ExitCode, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use mailroom_engine::{
    account,
    clock::seconds,
    datebook,
    model::{Address, Group, Role, flag},
    own::{Hold, Time, Wait},
    store::Store,
};
use olo_kit::{
    clock::Alarm,
    notify::{Note, NoteEvent, NoteId, Notifier},
};
use olo_sync::Mutex;

use crate::{
    APP_ID,
    acts::{self, Act, On},
    apps,
    at::At,
    hub::{Book, Desk, Told, hub},
    invite::{self, Tells},
    keys::{self, Keys},
    lay::Id,
    marks,
    settings::{self, Settings},
    update,
    words::{self, count, w},
};

/// Mail that comes in this soon after another is told of together with it.
const GATHER: i64 = 2;
/// More than two within this long are one notification.
const TOGETHER: i64 = 60;
const FEW: usize = 2;
/// The last arrival that a person was told of, in the account's copy.
const TOLD: &str = "told";
/// Invitations that wait for Datebook to tell of them, in the account's
/// copy: the number of each message, and until when it waits.
const HELD: &str = "held";
/// Google puts an event in the calendar within so long, and Datebook reads
/// it there. After that we tell of the invitation ourselves.
const THEIRS: i64 = 5 * 60;

/// Beside the copies: there is one service for them.
fn lock_file() -> PathBuf {
    account::data().join("service.lock")
}

/// Holds the lock that says a service runs. None while another has it.
fn hold() -> Option<File> {
    _ = std::fs::create_dir_all(account::data());
    let f = OpenOptions::new().create(true).truncate(false).write(true).open(lock_file()).ok()?;
    f.try_lock().ok().map(|()| f)
}

pub fn running() -> bool {
    let Ok(f) = File::open(lock_file()) else { return false };
    matches!(f.try_lock_shared(), Err(TryLockError::WouldBlock))
}

fn program() -> Option<PathBuf> {
    // (An update replaced the file: the new one has its old name.)
    let exe = std::env::current_exe().ok()?;
    Some(PathBuf::from(exe.to_string_lossy().trim_end_matches(" (deleted)")))
}

fn login_item() -> Option<PathBuf> {
    Some(olo_xdg::user_config_home()?.join("autostart").join(format!("{APP_ID}.Service.desktop")))
}

/// Makes sure the service runs now and after each login, when the person
/// wants it. Not for a window's own thread.
pub fn keep_running() {
    let s = Settings::load();
    // (Not before the person has seen the page with the accounts.)
    if !s.background || !s.welcomed || !account::all().iter().any(|a| a.is_here()) {
        return;
    }
    let (Some(exe), Some(item)) = (program(), login_item()) else { return };
    let text = format!("[Desktop Entry]\nType=Application\nName=Mailroom’s new mail\nExec=\"{}\" --service\nNoDisplay=true\nOnlyShowIn=Olo;\nX-GNOME-Autostart-enabled=true\n", exe.display());
    if std::fs::read_to_string(&item).ok().as_deref() != Some(&text) {
        if let Some(dir) = item.parent() {
            _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = olo_xdg::replace_file(&item, text.as_bytes()) {
            tracing::warn!("the login item: {e}");
        }
    }
    if running() {
        return;
    }
    let started = Command::new(exe).arg("--service").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn();
    match started {
        Ok(child) => _ = olo_xdg::reap_child(child),
        Err(e) => return tracing::warn!("starting the service: {e}"),
    }
    let until = Instant::now() + Duration::from_secs(3);
    while !running() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Starts this program, on its own.
pub fn start(args: &[&str], token: Option<String>) {
    let Some(exe) = program() else { return };
    let mut c = Command::new(exe);
    c.args(args);
    if let Some(t) = token {
        c.env("XDG_ACTIVATION_TOKEN", t);
    }
    if let Ok(child) = c.stdin(Stdio::null()).stdout(Stdio::null()).process_group(0).spawn() {
        olo_xdg::reap_child(child);
    }
}

/// An update put another file in this one's place, or it was removed.
fn replaced() -> bool {
    std::fs::read_link("/proc/self/exe").is_ok_and(|p| p.to_string_lossy().ends_with(" (deleted)"))
}

/// A conversation with mail that a person may want to hear of.
#[derive(Debug, Clone, PartialEq)]
struct News {
    account: String,
    thread: i64,
    /// The provider's ID.
    id: String,
    /// The last message of it that came.
    upto: i64,
    who: Address,
    subject: String,
    first: String,
    /// It came back by itself: after a moment, or so many days without an
    /// answer.
    back: Option<Option<i64>>,
}

/// What a notification is about.
#[derive(Clone)]
enum Shown {
    Mail(Box<News>),
    /// Several, since this moment.
    Several,
}

/// Mail this new is told of even when the service has only begun.
const JUST_NOW: i64 = 120;

/// What came to an account since the last time.
struct Came {
    account: String,
    /// Up to this arrival.
    last: i64,
    news: Vec<News>,
    held: Vec<(i64, i64)>,
}

fn waiting(s: &Store) -> Vec<(i64, i64)> {
    s.meta(HELD).ok().flatten().and_then(|h| serde_json::from_str(&h).ok()).unwrap_or_default()
}

/// Nothing at first: what was there before Mailroom was stays quiet.
fn news(s: &Store, address: &str, book: &Book, set: &Settings) -> Option<Came> {
    let now = seconds();
    let last = s.last_arrival().ok()?;
    let Some(told) = s.meta(TOLD).ok()?.and_then(|t| t.parse::<i64>().ok()) else {
        // (Not before the account was read once. What came just now, while it
        // was read, is news all the same.)
        if s.state().ok()?.synced > 0 {
            let old = (seconds() - JUST_NOW) * 1000;
            let before = s.arrivals(last - 20).ok()?.into_iter().rev().find(|a| a.1.at < old).map_or((last - 20).max(0), |a| a.0);
            _ = s.set_meta(TOLD, Some(&before.to_string()));
            return if before < last { news(s, address, book, set) } else { None };
        }
        return None;
    };
    let waited = waiting(s);
    if last <= told && waited.iter().all(|h| h.1 > now) {
        return None;
    }
    let inbox = s.places().ok()?.role(Role::Inbox)?.0;
    let mut lines = Vec::new();
    for (n, until) in waited {
        // (Not when more came after it: that is told of by itself, such as
        // that the event is off.)
        if let Some(l) = s.line(n).ok()?
            && s.conversation(l.thread).ok()?.iter().rev().find(|l| !l.is(flag::DRAFT)).is_some_and(|l| l.n == n)
        {
            lines.push((l, until));
        }
    }
    lines.extend(s.arrivals(told).ok()?.into_iter().map(|a| (a.1, now + THEIRS)));
    let theirs = apps::has("datebook") && datebook::tells(&datebook::folder());
    let (mut out, mut held): (Vec<News>, Vec<(i64, i64)>) = Default::default();
    for (l, until) in lines {
        if l.flags & flag::UNREAD == 0 || l.flags & (flag::MINE | flag::DRAFT) != 0 || !s.places_of(l.thread).ok()?.contains(&inbox) {
            continue;
        }
        let Some(row) = s.rows(inbox, &[l.thread]).ok()?.pop() else { continue };
        let choice = book.choices.senders.get(&l.from.email).cloned().unwrap_or_default();
        // (Who waits to be let in is quiet, unless that was chosen, and who
        // is kept out always.)
        if choice.is_blocked() || row.flags & flag::NEW != 0 && book.choices.hold(address) == Hold::Hold {
            continue;
        }
        let group = if row.group == Group::Priority { Group::Priority } else { l.group };
        let usual = matches!(group, Group::Priority | Group::People | Group::Invitations)
            && !set.quiet_groups.iter().any(|q| q == acts::kind_word(if group == Group::Invitations { Group::People } else { group }));
        if !set.notify || set.quiet_accounts.iter().any(|q| q == address) || !choice.notify.unwrap_or(usual) {
            continue;
        }
        // (Only one of the two programs tells of an invitation.)
        if theirs && l.is(flag::INVITE) {
            match invite::tells(s, address, &l) {
                Tells::Datebook => continue,
                Tells::NotKnown if until > now => {
                    held.push((l.n, until));
                    continue;
                }
                _ => {}
            }
        }
        // (Two answers in one conversation are one notification.)
        out.retain(|n| n.thread != l.thread);
        out.push(News { account: address.to_owned(), thread: l.thread, id: row.id, upto: l.n, who: l.from, subject: l.subject, first: l.first, back: None });
    }
    Some(Came { account: address.to_owned(), last, news: out, held })
}

/// What came back by itself since the last time. It is given to whoever
/// asks first.
fn came_back(desk: &mut Desk, set: &Settings) -> Vec<News> {
    let all = desk.own().and_then(|o| o.take_untold()).unwrap_or_default();
    let quiet = |a: &str| !set.notify || set.quiet_accounts.iter().any(|q| q == a);
    let one = |t: Time| {
        let s = desk.store(&t.account)?;
        let thread = s.thread(&t.thread).ok()??;
        let inbox = s.places().ok()?.role(Role::Inbox)?.0;
        let row = s.rows(inbox, &[thread]).ok()?.pop()?;
        let back = Some((t.wait == Wait::Answer).then_some(t.days));
        Some(News { account: t.account, thread, id: row.id, upto: row.shown.upto, who: row.who, subject: row.subject, first: row.first, back })
    };
    all.into_iter().filter(|t| !quiet(&t.account)).filter_map(one).collect()
}

/// Whether a notification still says something: its mail isn't read and is
/// in the inbox. What came back was read before.
fn still(desk: &Desk, n: &News) -> bool {
    let Some(s) = desk.store(&n.account) else { return false };
    let inbox = s.places().ok().and_then(|p| Some(p.role(Role::Inbox)?.0));
    let Some(inbox) = inbox else { return false };
    s.places_of(n.thread).is_ok_and(|p| p.contains(&inbox)) && (n.back.is_some() || s.rows(inbox, &[n.thread]).is_ok_and(|r| r.first().is_some_and(|r| r.flags & flag::UNREAD != 0)))
}

/// The person looks at the list: what came needs no notification.
pub fn seen_all() {
    hub().job(|desk| {
        for (_, s) in &desk.stores {
            if let (Ok(last), Ok(Some(_))) = (s.last_arrival(), s.meta(TOLD)) {
                _ = s.set_meta(TOLD, Some(&last.to_string()));
                _ = s.set_meta(HELD, None);
            }
        }
        _ = desk.own().and_then(|o| o.take_untold());
    });
}

fn note_of(n: &News, book: &Book) -> Note {
    let title = if n.who.shown().is_empty() { w("New mail").to_string() } else { n.who.shown().to_owned() };
    let subject = if n.subject.is_empty() { w("(no subject)").to_string() } else { n.subject.clone() };
    let first: String = n.first.chars().take(160).collect();
    let (title, body) = match n.back {
        Some(Some(days)) => (say!("Back: {}", subject), words::count(days as usize, "No answer from {} for 1 day", "No answer from {} for {n} days").replace("{}", &title)),
        Some(None) => (say!("Back: {}", subject), if first.is_empty() { title } else { format!("{title}\n{first}") }),
        None => (title, if first.is_empty() { subject } else { format!("{subject}\n{first}") }),
    };
    let mut note = Note::new(title).body(body).icon(APP_ID).shows(["--show".to_owned(), n.id.clone()]);
    if let Some(a) = book.account(&n.account).filter(|_| book.several()) {
        let [r, g, b, _] = marks::ACCOUNTS[a.colour % marks::ACCOUNTS.len()];
        note = note.accent([r, g, b]).subtitle(a.name.clone());
    }
    if book.may(&n.account) {
        note = note.action("done", w("Done"));
    }
    note.action("show", w("Show"))
}

/// Of many at once: who they are from.
fn note_of_many(all: &[News]) -> Note {
    let mut who: Vec<String> = Vec::new();
    for n in all.iter().rev() {
        let name = n.who.shown().to_owned();
        if !who.contains(&name) {
            who.push(name);
        }
    }
    let rest = who.len().saturating_sub(4);
    who.truncate(4);
    let said = if rest > 0 { say!("{} and {}", who.join(", "), count(rest, "1 other", "{n} others")) } else { words::list(&who) };
    let title = if all.iter().all(|n| n.back.is_some()) { count(all.len(), "1 mail is back", "{n} mails are back") } else { count(all.len(), "1 new mail", "{n} new mails") };
    Note::new(title).body(said).icon(APP_ID).shows(["--show", "inbox"]).action("show", w("Show"))
}

type Showing = Mutex<HashMap<NoteId, Shown>>;

pub fn run() -> ExitCode {
    let Some(held) = hold() else { return ExitCode::SUCCESS };
    let alarm = match Alarm::new() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("mailroom: no timer to wait with: {e}");
            return ExitCode::FAILURE;
        }
    };
    let showing: Arc<Showing> = Arc::default();
    let asked: Arc<Mutex<Vec<(NoteId, News)>>> = Arc::default();
    let notes = {
        let (showing, asked, waker) = (showing.clone(), asked.clone(), alarm.waker());
        Notifier::with_events("Mailroom", APP_ID, move |e| match e {
            NoteEvent::Action { id, key, token } => {
                let Some(shown) = showing.lock().unwrap().get(&id).cloned() else { return };
                match shown {
                    Shown::Several => start(&["--show", "inbox"], token),
                    Shown::Mail(n) if key == "done" => {
                        asked.lock().unwrap().push((id, *n));
                        waker.wake();
                    }
                    Shown::Mail(n) => start(&["--show", &n.id], token),
                }
            }
            NoteEvent::Closed { id } => _ = showing.lock().unwrap().remove(&id),
            _ => {}
        })
    };
    let waker = alarm.waker();
    let _ear = hub().listen(move |t| {
        if !matches!(t, Told::Sync) {
            waker.wake();
        }
    });
    let waker = alarm.waker();
    let folder = program().and_then(|p| p.parent().map(PathBuf::from));
    let _watch = olo_kit::watch::watch(folder.into_iter().chain([settings::path()]), move |_| waker.wake());
    hub().stay_behind();
    hub().start();
    let mut held_keys: Option<Keys> = None;
    // New mail was seen, and waits for more of it until then.
    let mut gathers: Option<i64> = None;
    // What was told of in the last minute, for one notification of many.
    let mut lately: Vec<(i64, NoteId, News)> = Vec::new();
    loop {
        if replaced() {
            let Some(exe) = program().filter(|p| p.is_file()) else { return ExitCode::SUCCESS };
            drop(held);
            let e = Command::new(exe).arg("--service").exec();
            eprintln!("mailroom: starting the new version: {e}");
            return ExitCode::FAILURE;
        }
        let set = Settings::load();
        let book = hub().book();
        if !set.background || book.loaded && book.accounts.is_empty() {
            if let Some(item) = login_item() {
                _ = std::fs::remove_file(item);
            }
            return ExitCode::SUCCESS;
        }
        olo_kit::words::choose();
        let gone = |id: NoteId| {
            showing.lock().unwrap().remove(&id);
            notes.close(id);
        };
        for (id, n) in std::mem::take(&mut *asked.lock().unwrap()) {
            gone(id);
            let on = On { id: Id { account: n.account.as_str().into(), thread: n.thread }, upto: n.upto, flags: flag::UNREAD };
            acts::act(&Act::Done, vec![on], &At::default(), &book, |_| {});
        }
        let at = seconds();
        let mut next = None;
        if book.loaded {
            // (Not again after a no.)
            let refused = book.new_key == format!("{} {}", set.new_key, keys::NO);
            let said = |k: &str, s: &'static str| {
                let line = format!("{k} {s}");
                hub().choose(move |o| o.set(keys::STATE, Some(&line)));
            };
            keys::hold(&mut held_keys, if refused || book.read_only { "" } else { &set.new_key }, said, || start(&["--new"], None));
            // What was read or dealt with elsewhere needs none any more.
            let shown: Vec<(NoteId, News)> = showing.lock().unwrap().iter().filter_map(|(id, s)| if let Shown::Mail(n) = s { Some((*id, News::clone(n))) } else { None }).collect();
            if !shown.is_empty() {
                let over = hub().wait(move |desk| shown.into_iter().filter(|(_, n)| !still(desk, n)).map(|s| s.0).collect::<Vec<_>>());
                over.unwrap_or_default().into_iter().for_each(gone);
            }
            let (b, s) = (book.clone(), set.clone());
            let read = move |desk: &mut Desk| desk.stores.iter().filter_map(|(a, x)| news(x, a, &b, &s)).collect::<Vec<_>>();
            let came = hub().wait(read).unwrap_or_default();
            let back = hub().wait(|desk| desk.own().and_then(|o| o.untold()).is_ok_and(|t| !t.is_empty())).unwrap_or(false);
            let any = back || came.iter().any(|c| !c.news.is_empty());
            match gathers {
                _ if came.is_empty() && !back => gathers = None,
                None if any => gathers = Some(at + GATHER),
                Some(until) if any && at < until => {}
                _ => {
                    gathers = None;
                    tell(&notes, &showing, &mut lately, came, &book, &set, at);
                }
            }
            let waits = hub().wait(|desk| desk.stores.iter().flat_map(|(_, s)| waiting(s)).map(|h| h.1).min()).flatten();
            next = gathers.into_iter().chain(waits).min();
        }
        // A new Mailroom, which a window tells of. (On a round that is made
        // anyway.)
        if let Some(u) = update::updates().filter(|u| set.updates && u.wait().is_zero()) {
            _ = std::thread::Builder::new().name("mailroom-update".into()).spawn(|| u.wake(true));
        }
        // (The clock may be a test's: the alarm goes by the real one.)
        let real = jiff::Timestamp::now().as_second() - seconds();
        alarm.wait(next.map(|n: i64| n.max(at + 1) + real));
    }
}

/// Shows what came. It is written down first: a notification that fails is
/// better than the same one for ever.
fn tell(notes: &Notifier, showing: &Showing, lately: &mut Vec<(i64, NoteId, News)>, came: Vec<Came>, book: &Book, set: &Settings, at: i64) {
    let marks: Vec<(String, i64, Option<String>)> = came.iter().map(|c| (c.account.clone(), c.last, (!c.held.is_empty()).then(|| serde_json::json!(c.held).to_string()))).collect();
    let kept = hub().wait(move |desk| {
        // (What waits first: told of twice is better than never.)
        let keep = |s: &Store, last: i64, held: Option<&str>| s.set_meta(HELD, held).and_then(|()| s.set_meta(TOLD, Some(&last.to_string())));
        marks.iter().all(|(a, last, held)| desk.store(a).is_none_or(|s| keep(s, *last, held.as_deref()).inspect_err(|e| tracing::warn!("writing down what was told: {e}")).is_ok()))
    });
    if kept != Some(true) {
        return;
    }
    let mut new: Vec<News> = came.into_iter().flat_map(|c| c.news).collect();
    let s = set.clone();
    let back = hub().wait(move |desk| came_back(desk, &s)).unwrap_or_default();
    // (An answer to what was put off is new mail.)
    new.extend(back.into_iter().filter(|b| !new.iter().any(|n| n.account == b.account && n.thread == b.thread)).collect::<Vec<_>>());
    if new.is_empty() {
        return;
    }
    lately.retain(|l| at - l.0 < TOGETHER && !new.iter().any(|n| n.account == l.2.account && n.thread == l.2.thread));
    if lately.len() + new.len() > FEW {
        // One for all of the last minute, in place of theirs.
        let mut all: Vec<News> = Vec::new();
        for (_, id, n) in lately.iter() {
            if showing.lock().unwrap().remove(id).is_some() {
                notes.close(*id);
            }
            all.push(n.clone());
        }
        all.extend(new.iter().cloned());
        let id = notes.new_id();
        showing.lock().unwrap().insert(id, Shown::Several);
        notes.show(Some(id), note_of_many(&all));
        lately.iter_mut().for_each(|l| l.1 = id);
        lately.extend(new.into_iter().map(|n| (at, id, n)));
        return;
    }
    for n in new {
        // (An earlier one of the same conversation makes room.)
        let old: Vec<NoteId> = showing.lock().unwrap().iter().filter(|(_, s)| matches!(s, Shown::Mail(o) if o.account == n.account && o.thread == n.thread)).map(|s| *s.0).collect();
        for id in old {
            showing.lock().unwrap().remove(&id);
            notes.close(id);
        }
        let id = notes.new_id();
        showing.lock().unwrap().insert(id, Shown::Mail(Box::new(n.clone())));
        notes.show(Some(id), note_of(&n, book));
        lately.push((at, id, n));
    }
}
