//! A copy as Datebook keeps it, with invented events, for tests and
//! pictures of an invitation.

use std::path::Path;

use rusqlite::{Connection, params};
use serde_json::{Value, json};

/// An event, as few lines as possible.
#[derive(Debug, Clone)]
pub struct Has {
    pub id: String,
    pub title: String,
    /// “2027-01-14T13:30”, or a day.
    pub from: String,
    pub to: String,
    /// Empty: the main one.
    pub calendar: String,
    /// As Google says it. Empty: nobody was invited.
    pub answer: String,
    /// What else Google has of it.
    pub json: Value,
}

impl Has {
    pub fn new(id: &str, title: &str, from: &str, to: &str) -> Has {
        Has { id: id.into(), title: title.into(), from: from.into(), to: to.into(), calendar: String::new(), answer: String::new(), json: json!({}) }
    }
}

/// Writes the copy anew.
pub fn write(folder: &Path, account: &str, all: &[Has]) -> rusqlite::Result<()> {
    _ = std::fs::create_dir_all(folder);
    let path = folder.join("copy.db");
    _ = std::fs::remove_file(&path);
    let db = Connection::open(path)?;
    db.execute_batch(
        "CREATE TABLE calendars(account TEXT NOT NULL, id TEXT NOT NULL, json TEXT NOT NULL, own TEXT NOT NULL DEFAULT '{}', standing INTEGER NOT NULL, closed TEXT, token TEXT, reading INTEGER NOT NULL DEFAULT 0, seen INTEGER NOT NULL DEFAULT 0, change INTEGER NOT NULL, PRIMARY KEY(account, id)) WITHOUT ROWID;
         CREATE TABLE events(account TEXT NOT NULL, calendar TEXT NOT NULL, id TEXT NOT NULL, json TEXT NOT NULL, standing INTEGER NOT NULL, seen INTEGER NOT NULL DEFAULT 0, change INTEGER NOT NULL, PRIMARY KEY(account, calendar, id)) WITHOUT ROWID;
         CREATE TABLE rang(key TEXT PRIMARY KEY, shown INTEGER NOT NULL, until INTEGER) WITHOUT ROWID;
         PRAGMA user_version=2;",
    )?;
    let zone = "Europe/Amsterdam";
    let when = |t: &str| match t.contains('T') {
        true => {
            json!({ "dateTime": format!("{t}:00").parse::<jiff::civil::DateTime>().ok().and_then(|d| d.in_tz(zone).ok()).map(|z| z.strftime("%FT%T%:z").to_string()).unwrap_or_default(), "timeZone": zone })
        }
        false => json!({ "date": t }),
    };
    for e in all {
        let calendar = if e.calendar.is_empty() { account } else { &e.calendar };
        // (The second one is that of another account of the person.)
        let about = json!({ "id": calendar, "summary": calendar, "selected": true, "primary": true, "timeZone": zone });
        db.execute("INSERT OR IGNORE INTO calendars(account, id, json, standing, change) VALUES(?1, ?2, ?3, 0, 1)", params![calendar, calendar, about.to_string()])?;
        let mut v = json!({ "id": e.id, "iCalUID": e.id, "summary": e.title, "status": "confirmed", "start": when(&e.from), "end": when(&e.to) });
        if !e.answer.is_empty() {
            v["attendees"] = json!([{ "email": calendar, "self": true, "responseStatus": e.answer }]);
        }
        for (k, x) in e.json.as_object().into_iter().flatten() {
            v[k] = x.clone();
        }
        db.execute("INSERT INTO events(account, calendar, id, json, standing, change) VALUES(?1, ?2, ?3, ?4, 0, 1)", params![calendar, calendar, e.id, v.to_string()])?;
    }
    Ok(())
}
