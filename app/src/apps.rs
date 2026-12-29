//! The two other apps that a mail leads to: Tickbox for a task and Datebook
//! for a day. They are asked for something as anyone can ask them, with
//! their own commands, and nothing of theirs is changed here.

use std::{
    os::unix::process::CommandExt as _,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use olo_kit::links::{self, Policy};
use olo_xdg::open::{self, Target};

use mailroom_engine::{
    account, clock,
    invite::{Answer, Said},
    model::Address,
    own::Own,
};

use crate::words::w;

/// Where a program is. With a stand-in for Gmail it finds none but those that
/// a test puts in a folder of its own, since the real ones have a person's
/// tasks and days behind them. That counts for every build: a release is
/// tested too.
fn program(name: &str) -> Option<PathBuf> {
    let tried = account::standin();
    let path = if tried { std::env::var_os("MAILROOM_APPS") } else { std::env::var_os("PATH") }?;
    let home = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/bin")).filter(|_| !tried);
    std::env::split_paths(&path).chain(home).map(|d| d.join(name)).find(|p| p.is_file())
}

pub fn has(name: &str) -> bool {
    program(name).is_some()
}

fn command(name: &str, args: &[&str]) -> Option<Command> {
    let mut c = Command::new(program(name)?);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).process_group(0);
    Some(c)
}

/// Shows something in it. False: it isn't here.
pub fn show(name: &str, args: &[&str]) -> bool {
    let Some(mut c) = command(name, args) else { return false };
    match c.stderr(Stdio::null()).spawn() {
        Ok(child) => {
            olo_xdg::reap_child(child);
            true
        }
        Err(e) => {
            tracing::warn!("{name}: {e}");
            false
        }
    }
}

/// Opens a file in the program for its kind: Viewer for a PDF. (With a
/// stand-in for Gmail it is the test's own, which hears what would open it.)
pub fn open_file(path: &Path) -> Result<(), String> {
    let none = || w("There’s no program for it on this computer.").to_string();
    let target = Target::Path(path.to_owned());
    if account::standin() {
        let with = open::handler(&target.mime()).as_ref().and_then(open::handler_id).ok_or_else(none)?;
        return if show("opener", &[&with, &path.to_string_lossy()]) { Ok(()) } else { Err(none()) };
    }
    open::open(&target).map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { none() } else { e.to_string() })
}

/// Opens a page of the web in the browser. (With a stand-in for Gmail that is
/// the test's own: a page of Google's or a sender's is never fetched there.)
pub fn open_page(address: &str) {
    if account::standin() {
        show("browser", &[address]);
    } else {
        links::open_with_policy(address, Policy::WebOnly);
    }
}

/// Has it do something, and says how that went.
pub fn ask(name: &'static str, args: Vec<String>, then: impl FnOnce(Result<(), String>) + Send + 'static) {
    let waits = move || {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let Some(mut c) = command(name, &args) else { return then(Err(w("It isn’t on this computer.").into())) };
        then(match c.stderr(Stdio::piped()).output() {
            Ok(o) if o.status.success() => Ok(()),
            Ok(o) => {
                let said = String::from_utf8_lossy(&o.stderr);
                let last = said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
                Err(last.strip_prefix(&format!("{name}: ")).unwrap_or(last).to_owned())
            }
            Err(e) => Err(e.to_string()),
        });
    };
    if let Err(e) = std::thread::Builder::new().name(format!("mailroom-{name}")).spawn(waits) {
        tracing::warn!("no thread to ask {name} with: {e}");
    }
}

/// What a mail gives a new event.
pub struct New {
    pub title: String,
    pub at: Option<(jiff::civil::Date, Option<(i8, i8)>)>,
    /// The account whose mail it is.
    pub account: String,
    pub people: Vec<Address>,
}

/// Opens Datebook's New Event. The person looks at it there, and adds it.
pub fn event(n: New) {
    let opens = move || {
        // (One that is older reads the day out of a text, as from what a
        // person types.)
        let apart = run(&["--help"]).is_some_and(|r| r.1.contains("--new --title"));
        let args = if apart { n.apart() } else { vec!["--new".into(), n.text()] };
        show("datebook", &args.iter().map(String::as_str).collect::<Vec<_>>());
    };
    if let Err(e) = std::thread::Builder::new().name("mailroom-datebook".into()).spawn(opens) {
        tracing::warn!("no thread to ask datebook with: {e}");
    }
}

impl New {
    fn apart(&self) -> Vec<String> {
        let mut all = vec!["--new".to_owned(), "--title".into(), self.title.clone()];
        if let Some((day, time)) = self.at {
            let at = time.and_then(|(h, m)| day.at(h, m, 0, 0).to_zoned(clock::now().time_zone().clone()).ok());
            all.extend(["--at".into(), at.map_or_else(|| day.to_string(), |z| z.strftime("%FT%T%:z").to_string())]);
        }
        all.extend(["--account".into(), self.account.clone()]);
        for p in &self.people {
            all.extend(["--guest".into(), if p.name.is_empty() { p.email.clone() } else { format!("{} <{}>", p.name, p.email) }]);
        }
        all
    }

    fn text(&self) -> String {
        let Some((day, time)) = self.at else { return self.title.clone() };
        format!("{} {} {}{}", self.title, day.strftime("%-d %B"), day.year(), time.map(|(h, m)| format!(" {h:02}:{m:02}")).unwrap_or_default())
    }
}

/// Datebook may take so long over an answer: it can ask Google first.
const PATIENCE: Duration = Duration::from_secs(90);
/// Nobody else says the same in the meantime.
const HELD: i64 = 120;
/// The event wasn't in the calendar. Google may still put it there.
const ONCE_MORE: i64 = 15 * 60;
/// What Datebook ends with then.
const NOT_THERE: i32 = 3;

/// Has Datebook write down the answers to invitations that went by mail, so
/// that the person's own calendar knows them too. It sends no mail about
/// them. This waits for it, so it is for a thread of its own.
pub fn tell_datebook() {
    // (One at a time, whatever windows there are: of two answers the later
    // one counts.)
    let folder = account::data();
    let Ok(turn) = std::fs::File::create(folder.join("said.lock")) else { return };
    if turn.try_lock().is_err() {
        return;
    }
    let own = match Own::open(&folder) {
        Ok(o) => o,
        Err(e) => return tracing::warn!("Mailroom's own file: {e}"),
    };
    let mut can = None;
    loop {
        let now = clock::seconds();
        let (n, said, tries) = match own.take_said(now, now + HELD) {
            Ok(Some(s)) => s,
            Ok(None) => return,
            Err(e) => return tracing::warn!("what the calendar has to hear: {e}"),
        };
        let can = *can.get_or_insert_with(|| run(&["--help"]).is_some_and(|r| r.1.contains("--answer")));
        let done = if can { run(&words(&said).iter().map(String::as_str).collect::<Vec<_>>()).map(|r| r.0) } else { Some(0) };
        let kept = match done {
            Some(NOT_THERE) | None if tries == 0 => own.say_later(n, clock::seconds() + ONCE_MORE),
            Some(NOT_THERE) => own.forget_said(n),
            Some(0) => own.forget_said(n).and_then(|()| if can { own.heard(&said, true) } else { Ok(()) }),
            // (Without what it said: that can have an address in it.)
            _ => {
                tracing::warn!("Datebook didn't take an answer ({done:?})");
                own.forget_said(n).and_then(|()| own.heard(&said, false))
            }
        };
        if let Err(e) = kept {
            return tracing::warn!("what the calendar has to hear: {e}");
        }
    }
}

fn words(s: &Said) -> Vec<String> {
    let answer = match s.answer {
        Answer::Yes => "yes",
        Answer::No => "no",
        _ => "maybe",
    };
    let mut all = vec!["--answer", answer, &s.uid, "--account", &s.me];
    if !s.note.is_empty() {
        all.extend(["--note", &s.note]);
    }
    if !s.start.is_empty() {
        all.extend(["--at", &s.start]);
    }
    all.into_iter().map(str::to_owned).collect()
}

/// Runs Datebook to its end: what it ended with, and what it printed. None:
/// it isn't here, or it took too long.
fn run(args: &[&str]) -> Option<(i32, String)> {
    let mut child = command("datebook", args)?.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let until = Instant::now() + PATIENCE;
    let ended = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                _ = child.kill();
                _ = child.wait();
                return None;
            }
        }
    };
    let mut said = String::new();
    if let Some(mut out) = child.stdout.take() {
        _ = std::io::Read::read_to_string(&mut out, &mut said);
    }
    Some((ended.code()?, said))
}
