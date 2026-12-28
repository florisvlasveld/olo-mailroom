//! The commands without a window.

use std::process::ExitCode;

use mailroom_engine::{
    clock,
    fill::{self, Step},
    invite::Answer,
    model::flag,
    post,
    provider::Provider,
    store::Store,
    sync::{self, Failure},
};
use serde_json::{Value, json};

use crate::{
    acts,
    at::At,
    hub::{Book, hub},
    lay::{self, Ask, Away, Id},
    reader,
    settings::List,
};

pub const HELP: &str = "Mailroom, a mail client for Gmail, Fastmail and IMAP

  mailroom                    opens the window
  mailroom --show WHAT        opens a mail, by the ID that --print gives, or a
                              place: inbox, starred, or a search
  mailroom --new [ADDRESS] [TEXT]
                              begins a mail; so does a mailto: link
  mailroom --print [WHAT]     prints the conversations of a place as JSON:
                              inbox (without a word), starred, sent, drafts,
                              all, spam, trash, a label’s name, or a search:
                              “from:mona has:attachment”. 50 at most
  mailroom --sync             sends your changes, gets what is new and says
                              what happened. A new copy gets the inbox; the
                              rest follows while Mailroom runs
  mailroom --service          checks for mail and tells of it without a window
  mailroom --engine           draws a mail that nobody sees, and says with what
  mailroom --lacks            says what the engine needs and this computer
                              doesn’t have, and nothing when it has all of it
  mailroom --check-update     asks GitHub for a newer Mailroom, and prints as
                              JSON what there is
  mailroom --update           installs it, and an open window goes on as it

It wasn’t made by Google, Fastmail or the makers of Olo.
";

/// `--sync` waits so many seconds at a time for a mail that is on its way.
const MOMENT: i64 = 70;
/// `--print` gives this many.
const MOST: usize = 50;

/// Whether this computer has all that the engine needs.
pub fn engine() -> ExitCode {
    match crate::room::check() {
        Ok(name) => {
            println!("{name} draws mail on this computer.");
            ExitCode::SUCCESS
        }
        Err(e) => fail(e),
    }
}

fn fail(why: impl std::fmt::Display) -> ExitCode {
    eprintln!("mailroom: {why}");
    ExitCode::FAILURE
}

/// What the copies have. None, said, when there is nothing to read.
fn book() -> Option<std::sync::Arc<Book>> {
    hub().start_quietly();
    _ = hub().wait(|_| ());
    let book = hub().book();
    if let Some(t) = &book.trouble {
        _ = fail(format!("the copy on this computer can’t be used: {t}"));
        return None;
    }
    if book.accounts.is_empty() {
        _ = fail("there is no mail account: add one under Integrations in Olo’s Preferences, or one at Fastmail in Mailroom’s window");
        return None;
    }
    Some(book)
}

/// A place by its word, a label by its name, and else a search.
fn place(b: &Book, what: Option<&str>) -> At {
    let Some(what) = what else { return At::default() };
    if let Some(at @ (At::Mailbox(..) | At::Label(..))) = At::read(what) {
        return at;
    }
    let label = b.ready().find_map(|a| acts::labels(b, &a.key).into_iter().find(|l| l.1.name.eq_ignore_ascii_case(what)).map(|l| At::Label(a.key.clone(), l.1.id.clone())));
    label.unwrap_or_else(|| At::Search(what.strip_prefix("search:").unwrap_or(what).to_owned()))
}

/// `--print [WHAT]`.
pub fn print(what: Option<&str>) -> ExitCode {
    let Some(b) = book() else { return ExitCode::FAILURE };
    let ask = Ask {
        at: place(&b, what),
        list: List::Simple,
        only: None,
        open: Vec::new(),
        all: Vec::new(),
        seen: false,
        stay: None,
        letter: None,
        full: Vec::new(),
        invitations: true,
        under_today: false,
        first: 0,
        now: clock::now(),
        away: Away::default(),
        from: 0,
    };
    let out = hub().wait(move |desk| {
        let laid = lay::read(desk, &b, &ask);
        if let Some(t) = &laid.trouble {
            return Err(t.to_string());
        }
        let items: Vec<usize> = (0..laid.items.len().min(MOST)).collect();
        let rows = lay::rows(desk, &b.choices, &laid, &items).map_err(|e| e.to_string())?;
        Ok(rows.iter().map(|(id, r)| told(&b, id, r)).collect::<Vec<Value>>())
    });
    match out {
        Some(Ok(all)) => {
            println!("{}", serde_json::to_string_pretty(&all).unwrap_or_default());
            ExitCode::SUCCESS
        }
        Some(Err(e)) => fail(e),
        None => fail("the copy on this computer can’t be read"),
    }
}

fn told(b: &Book, id: &Id, r: &mailroom_engine::list::Row) -> Value {
    let when = jiff::Timestamp::from_millisecond(r.at).map(|t| t.to_zoned(jiff::tz::TimeZone::system()).to_string()).unwrap_or_default();
    let mut v = json!({
        "id": r.id,
        "account": &*id.account,
        (if r.to { "to" } else { "from" }): { "name": r.who.name, "address": r.who.email },
        "subject": r.subject,
        "text": r.first,
        "messages": r.count,
        "at": when,
        "group": acts::kind_word(r.group),
        "unread": r.flags & flag::UNREAD != 0,
        "starred": r.flags & flag::STARRED != 0,
        "files": r.flags & flag::FILE != 0,
        "page": reader::page_of(&id.account, &r.id),
    });
    if let Some(a) = r.said {
        v["answered"] = json!(match a {
            Answer::Yes => "yes",
            Answer::No => "no",
            _ => "maybe",
        });
    }
    if b.accounts.iter().filter(|a| a.is_here()).count() > 1 {
        v["account_name"] = json!(b.account(&id.account).map(|a| a.name.clone()));
    }
    v
}

/// Fetches the inbox of a copy that is new. The rest follows when a window or
/// the service runs.
fn inbox(s: &Store, api: &dyn Provider, set: &mailroom_engine::own::Settings) -> Result<(), Failure> {
    while !s.readable()? {
        let Some(_turn) = s.lock("fill")? else { return Ok(()) };
        match fill::step(s, api, set, &clock::now())? {
            Step::More => {}
            Step::Wait(d) => std::thread::sleep(d.min(std::time::Duration::from_secs(20))),
            Step::Done => return Ok(()),
        }
    }
    Ok(())
}

/// `--sync`.
pub fn sync() -> ExitCode {
    let Some(b) = book() else { return ExitCode::FAILURE };
    let mut well = true;
    for a in b.accounts.iter().filter(|a| a.is_here()) {
        if !a.allowed {
            println!("{}: Olo may not read this account’s mail", a.name);
            continue;
        }
        let api = hub().api(&a.key);
        let address = a.key.clone();
        let set = a.set.clone();
        let done = hub().wait(move |desk| {
            let (own, stores) = desk.both().ok()?;
            let s = &stores.iter().find(|s| s.0 == address)?.1;
            // (What was written goes first.)
            crate::hub::aliases(own, s, &*api);
            // (The program that started this one may just be ending.)
            let mut sent = post::round(own, s, &*api, clock::seconds(), true, &|| false);
            for _ in 0..10 {
                if !sent.as_ref().is_ok_and(|r| r.skipped) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
                sent = post::round(own, s, &*api, clock::seconds(), true, &|| false);
            }
            // (One of which no answer came, or whose program ended while it
            // was sending, can still be on its way. It is asked about a while
            // later. By then it went, or it goes now.)
            while sent.as_ref().is_ok_and(|r| !r.skipped)
                && let Some(at) = own.next_look(&address).ok()?.filter(|at| *at < clock::seconds() + MOMENT)
            {
                std::thread::sleep(std::time::Duration::from_secs((at - clock::seconds()).clamp(1, MOMENT) as u64));
                sent = post::round(own, s, &*api, clock::seconds(), true, &|| false);
            }
            let round = sync::round(s, &*api, clock::seconds(), true, &|| false);
            _ = crate::hub::able(s, &*api);
            Some(sent.and(round).and_then(|r| inbox(s, &*api, &set).map(|()| r)))
        });
        match done {
            Some(Some(Ok(r))) if r.skipped => println!("{}: another Mailroom is at it", a.name),
            Some(Some(Ok(_))) => println!("{}: checked", a.name),
            Some(Some(Err(e))) => {
                well = false;
                println!("{}: {}", a.name, reader::why_not(&e, &a.key));
            }
            _ => {
                well = false;
                println!("{}: its copy can’t be used", a.name);
            }
        }
    }
    // (The program with the last window may have left this to us.)
    crate::apps::tell_datebook();
    if well { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
