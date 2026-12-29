//! Mailroom: a mail client for Olo. See `docs/DESIGN.md`.

#[macro_use]
mod words;

mod acts;
mod alone;
mod apps;
mod at;
mod begin;
mod cli;
mod client;
mod fastmail;
mod filled;
mod filters;
mod finder;
mod first;
mod float;
mod forms;
mod hub;
mod invite;
mod keys;
mod labels;
mod lacks;
mod later;
mod lay;
mod letter;
mod list;
mod mail;
mod mailto;
mod marks;
mod more;
mod motion;
mod outbox;
mod pane;
mod people;
mod print;
mod reader;
mod rest;
mod rich;
mod room;
mod sender;
mod service;
mod settings;
mod side;
mod single;
mod sizes;
mod texts;
mod update;
mod view;
mod welcome;
mod win;
mod write;

use std::{cell::RefCell, process::ExitCode, rc::Rc};

use olo_kit::{
    WindowHandle,
    instance::{self, Launch},
};

use win::{Main, Msg};

pub use mailroom_engine::account::APP_ID;
use mailroom_engine::guard;

/// The release this is, "2026.12.23-1", or the Olo release it was built
/// for from source, "2026.12.23-dev".
pub fn version() -> String {
    let of = |tag: &str| tag.trim_start_matches('v').to_owned();
    match (option_env!("MAILROOM_RELEASE"), option_env!("MAILROOM_OLO_TAG")) {
        (Some(release), _) if !release.is_empty() => of(release),
        (_, tag) => format!("{}-dev", of(tag.unwrap_or(env!("CARGO_PKG_VERSION")))),
    }
}

/// A new mail that a launch asks for.
fn writes(args: &[String]) -> bool {
    let of = |n: usize| args.get(n).map_or("", String::as_str);
    let new = of(0) == "--new";
    if new {
        letter::with(of(1), of(2));
    } else if of(0).starts_with("mailto:") {
        letter::link(of(0));
    }
    new || of(0).starts_with("mailto:")
}

/// What a launch asks of the window.
fn command(args: &[String]) -> Option<String> {
    let at = args.iter().position(|a| a == "--show")?;
    Some(format!("show:{}", args.get(at + 1)?))
}

fn main() -> ExitCode {
    olo_crash::install();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let service = args.first().is_some_and(|a| a == "--service");
    // (A one-job command says what went wrong itself.)
    let quiet = if service || args.is_empty() { "info" } else { "error" };
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(quiet));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).try_init();
    let first = args.first().map(String::as_str);
    match first {
        Some("--help" | "-h") => {
            print!("{}", cli::HELP);
            return ExitCode::SUCCESS;
        }
        Some("--version") => {
            let less = if guard::stays_read_only() {
                " (read-only)".to_owned()
            } else {
                let begins = if guard::read_only(None) { " (begins read-only)" } else { "" };
                guard::only_label().map_or_else(|| begins.to_owned(), |l| format!(" (only {l}{})", if guard::only_later() { ", later" } else { "" }))
            };
            println!("mailroom {}{less}", version());
            return ExitCode::SUCCESS;
        }
        Some("--engine") => return cli::engine(),
        Some("--lacks") => return lacks::command(),
        _ => {}
    }
    if let Err(e) = mailroom_engine::account::check() {
        eprintln!("mailroom: {e}");
        return ExitCode::FAILURE;
    }
    // (It needs nothing of the mail: it helps where the window can't open.)
    if let Some(done) = update::command(&args) {
        return done;
    }
    // (Now, while the program that runs still has its name.)
    _ = update::updates();
    match first {
        Some("--print") => return cli::print(args.get(1).map(String::as_str)),
        Some("--sync") => return cli::sync(),
        Some("--service") => return service::run(),
        Some("--show") if args.len() > 1 => {}
        Some("--new") => {}
        Some(link) if link.starts_with("mailto:") => {}
        None => {}
        Some(_) => {
            eprint!("{}", cli::HELP);
            return ExitCode::FAILURE;
        }
    }
    if instance::forward(APP_ID, &args) {
        return ExitCode::SUCCESS;
    }
    hub::hub().start();
    hub::hub().job(begin::sweep);
    olo_kit::run(APP_ID, |app| {
        olo_kit::on_upgrade(|windows| {
            // (What was done last is on its way to the disk.)
            _ = hub::hub().wait(|_| ());
            serde_json::to_string(&windows).ok()
        });
        let open = || win::main(win::Saved::default());
        let window: Rc<RefCell<Option<WindowHandle<Main>>>> = Rc::default();
        if let Some(state) = olo_kit::restored_state() {
            let windows: Vec<String> = serde_json::from_str(&state).unwrap_or_default();
            alone::restore(&windows);
            letter::restore(&windows);
            *window.borrow_mut() = win::restore(&windows).or_else(|| windows.is_empty().then(open));
        } else if !writes(&args) {
            let w = open();
            if let Some(c) = command(&args) {
                w.messenger().send(Msg::Command(c));
            }
            *window.borrow_mut() = Some(w);
        }
        instance::listen(APP_ID, olo_kit::proxy());
        olo_kit::message_handler(app, move |message, _| {
            let Ok(launch) = message.downcast::<Launch>() else { return };
            if writes(&launch.args) {
                return;
            }
            let mut window = window.borrow_mut();
            if !olo_kit::raise(window.as_ref()) {
                *window = Some(open());
            }
            if let (Some(c), Some(w)) = (command(&launch.args), &*window) {
                w.messenger().send(Msg::Command(c));
            }
        });
    });
    hub::hub().finish();
    ExitCode::SUCCESS
}
