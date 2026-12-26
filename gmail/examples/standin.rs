//! The stand-in Google as a program, for pictures and for trying things
//! by hand:
//!
//!     standin ACCOUNTS PORT FOLDER [DATEBOOK]
//!
//! ACCOUNTS names one of its sets of accounts (`ordinary`, `start`, `one`,
//! `machine`, `empty`, `off`, `full:N`, `none`). FOLDER gets the list of
//! accounts and the stand-in's own sign-ins, as Olo would have them. It
//! prints the variables a program needs to use them, as JSON. DATEBOOK gets
//! a copy as Datebook keeps it, with an invented day in it.

use mailroom_engine::standin::day::{self, Has};
use mailroom_gmail::standin::Standin;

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
    let server = Standin::at(accounts, port.parse().unwrap_or(0));
    let set = server.sign_in(folder.as_ref()).unwrap_or_else(|e| panic!("writing {folder}: {e}"));
    let set: serde_json::Map<String, serde_json::Value> = set.into_iter().map(|(k, v)| (k.to_owned(), v.into())).collect();
    println!("{}", serde_json::Value::Object(set));
    loop {
        std::thread::park();
    }
}
