//! The person's own day, for beside an invitation. It is read from the copy
//! that Datebook keeps on this computer, and nothing is ever written there.
//! Datebook reads the tasks of Tickbox in the same way.

use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
    time::{Duration, SystemTime},
};

use jiff::{Timestamp, ToSpan as _, Zoned, tz::TimeZone};
use olo_calendar::{
    event::{Answer, Event, Status, When, occurrences},
    ical::Line,
    rrule::{Freq, Rule},
};
use olo_sync::Mutex;
use rusqlite::{Connection, OpenFlags, params};
use serde_json::Value;

/// The newest way of writing that we know. Of a newer one nothing is read.
const FORMAT: i64 = 2;

/// The time around an event that someone was invited to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Day {
    /// What else is there. What the person said no to isn't.
    pub taken: Vec<Taken>,
    /// The event itself is in the calendar of whoever was invited, at the
    /// same time, and this is what the calendar has as their answer.
    pub answer: Option<Answer>,
}

/// An event that a mail is about, for looking it up.
#[derive(Debug, Clone, Copy)]
pub struct About<'a> {
    pub uid: &'a str,
    pub from: &'a Zoned,
    /// The address that was invited, and the account whose mail it is. The
    /// person's other accounts may have an answer of their own to it.
    pub me: &'a str,
    pub account: &'a str,
}

impl About<'_> {
    /// The answer to it, of all days with its name.
    fn answer(&self, own: &[Taken]) -> Option<Answer> {
        let same = || own.iter().filter(|t| t.from.timestamp() == self.from.timestamp());
        same().find(|t| t.me == self.me).or_else(|| same().find(|t| t.account == self.account))?.answer
    }
}

impl Day {
    /// What takes the same time.
    pub fn crossed(&self, from: &Zoned, to: &Zoned) -> impl Iterator<Item = &Taken> {
        self.taken.iter().filter(move |t| !t.free && !t.all_day && t.from < *to && t.to > *from)
    }
}

/// Something in the person's calendar.
#[derive(Debug, Clone, PartialEq)]
pub struct Taken {
    /// What it is called in every calendar it is in.
    pub uid: String,
    /// Empty when it has none.
    pub title: String,
    pub from: Zoned,
    pub to: Zoned,
    pub all_day: bool,
    /// It takes no time.
    pub free: bool,
    /// What the person answered, when they were invited.
    pub answer: Option<Answer>,
    /// The address that was invited, and the account that has it.
    me: String,
    account: String,
    /// Datebook put it here to keep the time of another event, whose name
    /// has this number.
    keeps: Option<u64>,
}

/// The number that Datebook gives an event (`busy::sign` there).
fn sign(uid: &str) -> u64 {
    uid.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// Where Datebook keeps its copy.
pub fn folder() -> PathBuf {
    olo_xdg::user_data_home().unwrap_or_else(|| PathBuf::from("/nonexistent")).join("datebook")
}

/// The file that Datebook touches when something in its copy changed.
pub fn marker() -> PathBuf {
    folder().join("changed")
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn yes(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// `{"date": …}` or `{"dateTime": …, "timeZone": …}`, as Google has them.
fn when(v: Option<&Value>, home: &TimeZone) -> Option<When> {
    let v = v?;
    if let Some(d) = v.get("date").and_then(Value::as_str) {
        return d.parse().ok().map(When::Date);
    }
    let at: Timestamp = text(v, "dateTime").parse().ok()?;
    let zone = Some(text(v, "timeZone")).filter(|z| !z.is_empty()).and_then(olo_calendar::event::zone).unwrap_or_else(|| home.clone());
    Some(When::Zoned(at.to_zoned(zone)))
}

fn answer(v: &Value) -> Option<Answer> {
    let me = v.get("attendees")?.as_array()?.iter().find(|a| yes(a, "self"))?;
    Some(match text(me, "responseStatus") {
        "accepted" => Answer::Yes,
        "declined" => Answer::No,
        "tentative" => Answer::Maybe,
        _ => Answer::NotYet,
    })
}

fn invited(v: &Value) -> String {
    let all = v.get("attendees").and_then(Value::as_array).into_iter().flatten();
    all.filter(|a| yes(a, "self")).map(|a| text(a, "email").to_lowercase()).next().unwrap_or_default()
}

fn uid(v: &Value) -> String {
    match text(v, "iCalUID") {
        "" => text(v, "id").to_owned(),
        u => u.to_owned(),
    }
}

fn event(v: &Value, home: &TimeZone) -> Option<Event> {
    let original = when(v.get("originalStartTime"), home);
    let cancelled = text(v, "status") == "cancelled";
    let start = when(v.get("start"), home).or_else(|| original.clone().filter(|_| cancelled))?;
    let end = when(v.get("end"), home).filter(|e| e.is_date() == start.is_date()).unwrap_or_else(|| start.clone());
    let mut e = Event::new(&uid(v), text(v, "summary").trim(), start, end);
    e.recurrence_id = original;
    if cancelled {
        e.status = Status::Cancelled;
    }
    for l in v.get("recurrence").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).filter_map(Line::parse) {
        let times = || l.value.split(',').filter_map(|t| When::read(&Line { value: t.trim().to_owned(), ..l.clone() })).collect::<Vec<_>>();
        match l.name.to_ascii_uppercase().as_str() {
            "RRULE" => {
                e.repeats = true;
                e.rule = Rule::parse(&l.value).map(|mut r| {
                    // ("Every year on the 14th" is once a year to Google.)
                    if r.freq == Freq::Yearly && r.by_month.is_empty() && !r.by_month_day.is_empty() {
                        r.by_month.push(e.start.local().month());
                    }
                    r
                });
            }
            "EXDATE" => e.exdates.extend(times()),
            "RDATE" => {
                e.repeats = true;
                e.rdates.extend(times());
            }
            _ => {}
        }
    }
    Some(e)
}

/// What is in the person's own calendars between two moments, in order,
/// around an event. None: Datebook isn't here, or has nothing to read yet.
pub fn day(folder: &std::path::Path, from: &Zoned, to: &Zoned, about: About<'_>) -> Option<Day> {
    match read(folder, from, to, "") {
        Ok(all) => {
            let (own, mut taken): (Vec<Taken>, Vec<Taken>) = all?.into_iter().partition(|t| t.uid == about.uid);
            // (The same event is in the calendar of each account that was
            // invited.)
            taken.dedup_by(|b, a| a.uid == b.uid && a.from == b.from);
            // (A block that keeps the time of this event, or of one that is
            // here itself, isn't something else.)
            let here: BTreeSet<u64> = taken.iter().map(|t| t.uid.as_str()).chain([about.uid]).map(sign).collect();
            taken.retain(|t| t.answer != Some(Answer::No) && t.keeps.is_none_or(|k| !here.contains(&k)));
            Some(Day { taken, answer: about.answer(&own) })
        }
        Err(e) => {
            tracing::debug!("the day from Datebook: {e}");
            None
        }
    }
}

/// What Datebook said of each event, since its marker had this time.
type Known = (Option<(PathBuf, SystemTime)>, HashMap<(String, i64, String, String), Option<Answer>>);

/// Only the answer to one event, which ends at `to`. None: Datebook isn't
/// here, or doesn't have it. A list asks this for each of its invitations
/// whenever it is read, and a look takes 30 ms in a calendar with 10,000
/// events. So what it found counts until something changes there.
pub fn answered(folder: &std::path::Path, to: &Zoned, about: About<'_>) -> Option<Answer> {
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    // (Read before the copy: Datebook writes it after.)
    let Some(since) = std::fs::metadata(folder.join("changed")).and_then(|m| m.modified()).ok() else { return look(folder, to, about) };
    let since = Some((folder.to_owned(), since));
    let key = (about.uid.to_owned(), about.from.timestamp().as_second(), about.me.to_owned(), about.account.to_owned());
    if let Some(k) = KNOWN.lock().unwrap().as_ref().filter(|k| k.0 == since).and_then(|k| k.1.get(&key)) {
        return *k;
    }
    let found = look(folder, to, about);
    let mut known = KNOWN.lock().unwrap();
    let known = known.get_or_insert_default();
    if known.0 != since {
        *known = (since, HashMap::new());
    }
    known.1.insert(key, found);
    found
}

fn look(folder: &std::path::Path, to: &Zoned, about: About<'_>) -> Option<Answer> {
    let mut own = read(folder, about.from, to, about.uid).inspect_err(|e| tracing::debug!("an answer from Datebook: {e}")).ok()??;
    own.retain(|t| t.uid == about.uid);
    about.answer(&own)
}

/// Whether it tells the person of invitations, as its settings have it.
pub fn tells(folder: &std::path::Path) -> bool {
    let set = olo_xdg::user_config_home().and_then(|c| std::fs::read(c.join("datebook/settings.json")).ok());
    folder.join("copy.db").exists() && says(&set.and_then(|s| serde_json::from_slice(&s).ok()).unwrap_or_default())
}

/// (What isn't there is on.)
fn says(set: &Value) -> bool {
    ["background", "invitations"].iter().all(|k| set.get(k).and_then(Value::as_bool).unwrap_or(true))
}

/// Whether it told the person of the invitation to this event, a series by
/// its first day. `Some(false)`: it saw it and won't. None: it doesn't know
/// of it yet.
pub fn told(folder: &std::path::Path, uid: &str, from: &Zoned) -> Option<bool> {
    let db = Connection::open_with_flags(folder.join("copy.db"), OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?;
    db.busy_timeout(Duration::from_secs(5)).ok()?;
    if db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).ok()? > FORMAT {
        return None;
    }
    db.query_row("SELECT shown > 0 FROM rang WHERE key=?1", [format!("invite {uid} {}", from.timestamp().as_second())], |r| r.get(0)).ok()
}

/// (`only`: the events with this name. SQLite looks for it in the text of
/// each, which costs far less than reading them.)
fn read(folder: &std::path::Path, from: &Zoned, to: &Zoned, only: &str) -> rusqlite::Result<Option<Vec<Taken>>> {
    let path = folder.join("copy.db");
    if !path.exists() {
        return Ok(None);
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch("BEGIN")?;
    if db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? > FORMAT {
        return Ok(None);
    }
    let viewer = from.time_zone();
    let mut calendars = Vec::new();
    let mut s = db.prepare("SELECT account, id, json FROM calendars WHERE standing IN (0, 1) AND closed IS NULL")?;
    let mut rows = s.query([])?;
    while let Some(r) = rows.next()? {
        let (account, id): (String, String) = (r.get(0)?, r.get(1)?);
        let v: Value = serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default();
        // (A colleague's calendar isn't the person's time.)
        let another = id.contains('@') && !id.ends_with("calendar.google.com");
        if yes(&v, "primary") || (yes(&v, "selected") && !yes(&v, "hidden") && !another) {
            calendars.push((account, id, olo_calendar::event::zone(text(&v, "timeZone")).unwrap_or_else(|| viewer.clone())));
        }
    }
    if calendars.is_empty() {
        return Ok(None);
    }
    // SQLite looks at the days, so that not every event is read here: those
    // near these, every series, and each day that was taken out of one.
    let day = |z: &Zoned, n: i64| z.date().checked_add(n.days()).unwrap_or(z.date()).to_string();
    let (first, last) = (day(from, -1), day(to, 1));
    let mut s = db.prepare(
        "SELECT json FROM events WHERE account=?1 AND calendar=?2 AND standing IN (0, 1) AND (?5='' OR instr(json, ?5)>0) AND (
           json_extract(json, '$.recurrence') IS NOT NULL
           OR substr(coalesce(json_extract(json, '$.originalStartTime.dateTime'), json_extract(json, '$.originalStartTime.date'), ''), 1, 10) BETWEEN ?3 AND ?4
           OR (substr(coalesce(json_extract(json, '$.start.dateTime'), json_extract(json, '$.start.date'), '9'), 1, 10) <= ?4
               AND substr(coalesce(json_extract(json, '$.end.dateTime'), json_extract(json, '$.end.date'), ''), 1, 10) >= ?3))",
    )?;
    // (As it stands in there, with its signs written another way.)
    let only = Value::from(only).to_string().trim_matches('"').to_owned();
    let mut all: Vec<Taken> = Vec::new();
    for (account, id, home) in &calendars {
        let rows: Vec<Value> = s.query_map(params![account, id, first, last, only], |r| r.get::<_, String>(0))?.filter_map(|t| serde_json::from_str(&t.ok()?).ok()).collect();
        let series: BTreeSet<&str> = rows.iter().filter(|v| v.get("recurrence").is_some()).map(|v| text(v, "id")).collect();
        for v in rows.iter().filter(|v| !matches!(text(v, "eventType"), "workingLocation" | "birthday") && text(v, "status") != "cancelled") {
            // (A changed day of a series stands in for the day it was.)
            if series.contains(text(v, "recurringEventId")) {
                continue;
            }
            let Some(e) = event(v, home) else { continue };
            let changed: Vec<&Value> = rows.iter().filter(|d| !text(v, "id").is_empty() && text(d, "recurringEventId") == text(v, "id")).collect();
            let days: Vec<Event> = changed.iter().filter_map(|d| event(d, home)).collect();
            for o in occurrences(&e, &days, from, to, viewer) {
                let (of, v) = o.changed.and_then(|i| Some((days.get(i)?, *changed.get(i)?))).unwrap_or((&e, v));
                all.push(Taken {
                    uid: of.uid.clone(),
                    title: crate::mail::line(&of.summary),
                    from: o.start,
                    to: o.end,
                    all_day: o.all_day,
                    free: text(v, "transparency") == "transparent",
                    answer: answer(v),
                    me: invited(v),
                    account: account.clone(),
                    keeps: v.pointer("/extendedProperties/private/datebookBusy").and_then(Value::as_str).and_then(|n| u64::from_str_radix(n, 16).ok()),
                });
            }
        }
    }
    all.sort_by(|a, b| (a.from.timestamp(), b.to.timestamp(), &a.uid, a.answer.is_none()).cmp(&(b.from.timestamp(), a.to.timestamp(), &b.uid, b.answer.is_none())));
    Ok(Some(all))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::standin::day::{self, Has};

    fn at(t: &str) -> Zoned {
        format!("2027-01-14T{t}[Europe/Amsterdam]").parse().unwrap()
    }

    #[test]
    fn a_day_with_series_and_copies() {
        let folder = tempfile::tempdir_in("/var/tmp").unwrap();
        let home = "sam@harbour.example";
        let asked = |uid: &str, from: &str, me: &str| {
            let about = || at(from);
            let day = super::day(folder.path(), &at("00:00"), &at("23:59"), About { uid, from: &about(), me, account: me });
            // The short way says the same, whatever is in the day.
            let short = super::answered(folder.path(), &at(from).checked_add(1.hours()).unwrap(), About { uid, from: &about(), me, account: me });
            assert_eq!(short, day.as_ref().and_then(|d| d.answer), "{uid} at {from} for {me}");
            day
        };
        let look = |uid: &str| asked(uid, "15:00", home);
        assert_eq!(look(""), None);
        let weekly = |id: &str, title: &str| Has { json: serde_json::json!({ "recurrence": ["RRULE:FREQ=WEEKLY"] }), ..Has::new(id, title, "2026-11-05T09:00", "2026-11-05T09:30") };
        let mut all = vec![
            Has::new("print", "Print meeting", "2027-01-14T13:30", "2027-01-14T14:30"),
            Has { calendar: "other@harbour.example".into(), ..Has::new("print", "Print meeting", "2027-01-14T13:30", "2027-01-14T14:30") },
            Has { answer: "declined".into(), ..Has::new("no", "Not this one", "2027-01-14T15:00", "2027-01-14T16:00") },
            Has { answer: "tentative".into(), ..Has::new("fair", "Plan the spring fair", "2027-01-14T15:00", "2027-01-14T16:00") },
            Has { json: serde_json::json!({ "transparency": "transparent" }), ..Has::new("free", "Mona is away", "2027-01-14T08:00", "2027-01-14T18:00") },
            Has { json: serde_json::json!({ "eventType": "workingLocation" }), ..Has::new("home", "Home", "2027-01-14", "2027-01-15") },
            Has::new("tomorrow", "Tomorrow", "2027-01-15T09:00", "2027-01-15T10:00"),
            weekly("start", "Start of the day"),
            weekly("moved", "Moved to another day"),
            Has {
                json: serde_json::json!({ "recurringEventId": "moved", "originalStartTime": { "dateTime": "2027-01-14T09:00:00+01:00" } }),
                ..Has::new("moved_1", "Moved to another day", "2027-01-20T09:00", "2027-01-20T09:30")
            },
        ];
        day::write(folder.path(), home, &all).unwrap();
        let d = look("fair").unwrap();
        let names: Vec<&str> = d.taken.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(names, ["Mona is away", "Start of the day", "Print meeting"]);
        assert_eq!(d.answer, Some(Answer::Maybe));
        assert_eq!(d.crossed(&at("14:00"), &at("15:30")).map(|t| t.title.as_str()).collect::<Vec<_>>(), ["Print meeting"]);
        assert_eq!(d.crossed(&at("14:30"), &at("15:30")).count(), 0);
        assert_eq!(look("no").unwrap().answer, Some(Answer::No));
        // What it said once counts until its marker says that something changed.
        let short = |t: SystemTime| {
            std::fs::File::create(folder.path().join("changed")).unwrap().set_modified(t).unwrap();
            super::answered(folder.path(), &at("16:00"), About { uid: "no", from: &at("15:00"), me: home, account: home })
        };
        let early = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        assert_eq!(short(early), Some(Answer::No));
        let copy = Connection::open(folder.path().join("copy.db")).unwrap();
        copy.execute("UPDATE events SET json=replace(json, 'declined', 'accepted') WHERE id='no'", []).unwrap();
        assert_eq!(short(early), Some(Answer::No));
        assert_eq!(short(early + Duration::from_secs(1)), Some(Answer::Yes));
        copy.execute("UPDATE events SET json=replace(json, 'accepted', 'declined') WHERE id='no'", []).unwrap();
        std::fs::remove_file(folder.path().join("changed")).unwrap();
        // What was said about another time, or by another account, isn't it.
        assert_eq!(asked("fair", "16:00", home).unwrap().answer, None);
        assert_eq!(asked("fair", "15:00", "sam@example.org").unwrap().answer, None);
        let of = |calendar: &str, answer: &str| Has { calendar: calendar.into(), answer: answer.into(), ..Has::new("both", "For both", "2027-01-14T15:00", "2027-01-14T16:00") };
        // (Datebook keeps the time of an event in the other calendar.)
        let keeps = |id: &str, uid: &str, from: &str| Has {
            json: serde_json::json!({ "extendedProperties": { "private": { "datebookBusy": format!("{:016x}", sign(uid)) } } }),
            ..Has::new(id, "Busy", &format!("2027-01-14T{from}:00"), "2027-01-14T17:00")
        };
        let two = [of(home, "needsAction"), of("sam@example.org", "accepted"), keeps("b1", "both", "15"), keeps("b2", "print", "13"), keeps("b3", "elsewhere", "16"), all[0].clone()];
        day::write(folder.path(), home, &two).unwrap();
        assert_eq!(look("both").unwrap().answer, Some(Answer::NotYet));
        assert_eq!(asked("both", "15:00", "sam@example.org").unwrap().answer, Some(Answer::Yes));
        let d = look("both").unwrap();
        assert_eq!(d.taken.iter().map(|t| (t.title.as_str(), t.from.hour())).collect::<Vec<_>>(), [("Print meeting", 13), ("Busy", 16)]);
        // Which invitations it told of. A moved event is another one.
        assert_eq!(told(folder.path(), "both", &at("15:00")), None);
        let db = Connection::open(folder.path().join("copy.db")).unwrap();
        db.execute(
            "INSERT INTO rang VALUES(?1, 5, NULL), (?2, 0, NULL)",
            [format!("invite both {}", at("15:00").timestamp().as_second()), format!("invite print {}", at("13:30").timestamp().as_second())],
        )
        .unwrap();
        let asked = [("both", "15:00"), ("both", "16:00"), ("print", "13:30")].map(|(uid, t)| told(folder.path(), uid, &at(t)));
        assert_eq!(asked, [Some(true), None, Some(false)]);
        assert!(says(&Value::Null) && says(&serde_json::json!({ "background": true })) && !says(&serde_json::json!({ "invitations": false })));
        // It reads and never writes, and leaves a newer copy alone.
        all.truncate(1);
        day::write(folder.path(), home, &all).unwrap();
        assert_eq!(look("").unwrap().taken.len(), 1);
        Connection::open(folder.path().join("copy.db")).unwrap().execute_batch("PRAGMA user_version=3").unwrap();
        assert_eq!(look(""), None);
    }
}
