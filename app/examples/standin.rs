//! The stand-ins for Google, for an IMAP server and for Fastmail as one
//! program, for the tests of the windows, for pictures and for trying things
//! by hand:
//!
//!     standin ACCOUNTS PORT FOLDER [DATEBOOK]
//!
//! ACCOUNTS names one of the sets of accounts that Google has (`ordinary`,
//! `start`, `one`, `machine`, `empty`, `off`, `full:N`, `none`), after a `+`
//! one that the IMAP server has (`boat`, `twin`), and after an `@` one that
//! Fastmail has (the same two). With a `?` behind that, only Olo has those at
//! Fastmail: Mailroom has no token yet. FOLDER gets the lists of accounts and
//! the stand-ins' own sign-ins, as Olo and Mailroom would have them. It
//! prints the variables a program needs to use them, as JSON. DATEBOOK gets
//! a copy as Datebook keeps it, with an invented day in it.
//!
//! Google is told things at `/standin`, and the other two there too, as
//! `{"imap": …}` and `{"fastmail": …}`.

use std::sync::Arc;

use mailroom_engine::{
    clock,
    standin::{
        World,
        day::{self, Has},
    },
};
use mailroom_gmail::standin::Standin;
use mailroom_imap::standin::{self as imap, Able};
use mailroom_jmap::standin as jmap;
use olo_sync::Mutex;

/// Its name, wherever a window says who has the mail.
const HOST: &str = "imap.boat.example";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ([accounts, port, folder] | [accounts, port, folder, _]) = args.as_slice() else {
        eprintln!("usage: standin ACCOUNTS PORT FOLDER [DATEBOOK]");
        std::process::exit(2);
    };
    if let Some(to) = args.get(3) {
        let on = |id: &str, title: &str, from: &str, to: &str| Has::new(id, title, &format!("2027-01-14T{from}"), &format!("2027-01-14T{to}"));
        let days = [on("a", "Proofs come in", "09:30", "10:30"), on("b", "Lunch with Karim", "12:30", "13:30"), on("c", "Museum by phone", "16:30", "17:15")];
        day::write(to.as_ref(), "sam@harbour.example", &days).unwrap_or_else(|e| panic!("writing {to}: {e}"));
    }
    let (accounts, fastmail) = accounts.split_once('@').unwrap_or((accounts, "none"));
    let (google, others) = accounts.split_once('+').unwrap_or((accounts, "none"));
    let server = Standin::at(google, port.parse().unwrap_or(0));
    let mut set = server.sign_in(folder.as_ref()).unwrap_or_else(|e| panic!("writing {folder}: {e}"));
    let mut world = World::new(others, &clock::now());
    world.boxes.values_mut().for_each(imap::folders);
    // (Always there, so that nothing ever looks for a real one.)
    let second = imap::Standin::start(Arc::new(Mutex::new(world)), Able::FULL).unwrap_or_else(|e| panic!("a port: {e}"));
    set.extend(second.sign_in(folder.as_ref(), HOST).unwrap_or_else(|e| panic!("writing {folder}: {e}")));
    server.beside("imap", move |v| second.told(v));
    let mut world = World::new(fastmail.trim_end_matches('?'), &clock::now());
    world.boxes.values_mut().for_each(jmap::labels);
    let third = jmap::Standin::start(Arc::new(Mutex::new(world))).unwrap_or_else(|e| panic!("a port: {e}"));
    set.extend(third.sign_in(folder.as_ref(), fastmail.ends_with('?')).unwrap_or_else(|e| panic!("writing {folder}: {e}")));
    server.beside("fastmail", move |v| third.told(v));
    let set: serde_json::Map<String, serde_json::Value> = set.into_iter().map(|(k, v)| (k.to_owned(), v.into())).collect();
    println!("{}", serde_json::Value::Object(set));
    loop {
        std::thread::park();
    }
}
