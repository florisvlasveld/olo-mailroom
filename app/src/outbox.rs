//! What becomes of a letter once Send was pressed: it waits for the seconds
//! of Undo Send or for its time, and says at the foot of the window how it
//! is. And the times that a person can type for Send Later.

use std::sync::Mutex;

use jiff::{ToSpan as _, Zoned, civil::Weekday};
use mailroom_engine::{
    clock,
    invite::Invitation,
    post::{Draft, Errand, State, why},
};
use olo_kit::SharedString;

use crate::{
    acts::{self, Back, On, Reply},
    at::At,
    begin::Why,
    hub::{Did, hub},
    settings::{Settings, Times},
    words::{self, w},
};

/// So many seconds a draft that was thrown away can come back.
const THROWN: i64 = 60;
/// Most letters are sent within so many seconds.
const MOMENT: i64 = 3;

/// The last letter that was given a moment, and until when the foot says so.
static LATER: Mutex<Option<(i64, i64)>> = Mutex::new(None);

/// The letters that were written in a window of their own. Who takes one
/// back goes on with it there.
static APART: Mutex<Vec<i64>> = Mutex::new(Vec::new());

/// The seconds that Undo Send can have.
pub const WAITS: [u8; 4] = [5, 10, 20, 30];

/// A letter that is to go.
pub struct Go {
    pub n: i64,
    pub account: String,
    pub draft: Draft,
    /// The moment it goes. None: after the seconds of Undo Send.
    pub later: Option<i64>,
    /// The conversation is done with it.
    pub done: Option<(On, At)>,
    /// It was written in a window of its own.
    pub window: bool,
}

/// Sends it on its way. `then` hears why it can't.
pub fn send(go: Go, then: impl FnOnce(Result<(), String>) + Send + 'static) {
    let wait = i64::from(Settings::shared().undo_send);
    hub().job(move |desk| {
        let now = clock::seconds();
        let done = (|| {
            let own = desk.own()?;
            if !own.save_draft(go.n, &go.account, &go.draft, now, true)? || !own.post_draft(go.n, go.later.unwrap_or(now + wait), go.later.is_some(), &go.draft.everyone())? {
                return Ok(None);
            }
            let k = own.draft(go.n)?;
            if let Some(k) = &k {
                desk.draw(k)?;
            }
            Ok(k)
        })();
        match done {
            Ok(Some(k)) => {
                *LATER.lock().unwrap() = go.later.map(|_| (go.n, now + wait));
                remember(go.n, go.window);
                let letter = Reply { n: go.n, account: go.account, thread: k.thread(), window: go.window };
                let name = if go.later.is_some() { w("Send Later") } else { w("Send") };
                match go.done {
                    Some((on, at)) => acts::done_with(desk, on, &at, letter, || then(Ok(()))),
                    None => {
                        acts::steps(|s| s.done(name, Back { did: Did::default(), letter: Some(letter) }));
                        hub().steps_changed();
                        then(Ok(()));
                    }
                }
            }
            Ok(None) => then(Err(w("This draft was sent or thrown away in another program.").into())),
            Err(e) => then(Err(say!("The copy on this computer can’t be used: {}", mailroom_engine::store::Trouble::to_string(&e)))),
        }
        hub().refresh();
    });
}

fn remember(n: i64, window: bool) {
    let mut all = APART.lock().unwrap();
    all.retain(|m| *m != n);
    if window {
        all.push(n);
    }
}

/// Whether this one was written in a window of its own.
pub fn is_apart(n: i64) -> bool {
    APART.lock().unwrap().contains(&n)
}

/// Whether this command brings a letter to the window that it is given in.
pub fn comes_here(what: &str, n: &str) -> bool {
    match what {
        "draft" => true,
        "hold" => !n.parse().is_ok_and(is_apart),
        _ => false,
    }
}

/// Holds one that waits, or takes one back that was thrown away, and shows
/// it again.
pub fn hold(letter: Reply) {
    hub().job(move |desk| {
        let held = desk.own().and_then(|o| Ok(if o.hold_draft(letter.n)? || o.unthrow_draft(letter.n)? { o.draft(letter.n)? } else { None }));
        if let Ok(Some(k)) = held {
            // (An answer to an invitation is no letter to go on with: it is as
            // if nothing was said.)
            if let Some(i) = Some(&k.draft.calendar).filter(|c| !c.is_empty()).and_then(|c| Invitation::read(c)) {
                let gone = crate::begin::throw(desk, k.n, 0).and_then(|_| desk.own()?.set_reply(&k.draft.from.email, &i.event.uid, i.begins(), None, clock::seconds()));
                if let Err(e) = gone {
                    tracing::warn!("taking an answer back: {e}");
                }
                return hub().refresh();
            }
            if let Err(e) = desk.draw(&k) {
                tracing::warn!("showing a draft: {e}");
            }
            hub().refresh();
            open(k.n, &k.account, &k.thread(), letter.window);
        }
        hub().refresh();
    });
}

/// Shows a draft where it was written: with its conversation, or in a
/// window of its own.
pub fn open(n: i64, account: &str, thread: &str, window: bool) {
    if window || !crate::win::show_draft(account, thread) {
        crate::letter::open(Why::Ours(n));
    }
}

/// Throws one away. ⌘Z brings it back for a while.
pub fn throw(letter: Reply) {
    hub().job(move |desk| {
        match crate::begin::throw(desk, letter.n, THROWN) {
            Ok(true) => {
                acts::steps(|s| s.done(w("Discard Draft"), Back { did: Did::default(), letter: Some(letter) }));
                hub().steps_changed();
            }
            Ok(false) => {}
            Err(e) => tracing::warn!("throwing a draft away: {e}"),
        }
        hub().refresh();
    });
}

/// It goes now.
pub fn hurry(n: i64) {
    hub().choose(move |own| own.hurry(Some(n), clock::seconds()).map(|_| ()));
}

/// Asks Gmail once more what became of it.
pub fn look_again(n: i64) {
    hub().choose(move |own| own.look_again(n).map(|_| ()));
}

/// What the buttons beside a letter on its way do.
pub fn command(errands: &[Errand], what: &str, n: &str) -> bool {
    let Some(e) = n.parse().ok().and_then(|n: i64| errands.iter().find(|e| e.n == n)) else { return false };
    match what {
        "draft" => open(e.n, &e.account, &e.thread, false),
        "hold" => hold(Reply { n: e.n, account: e.account.clone(), thread: e.thread.clone(), window: is_apart(e.n) }),
        "hurry" => hurry(e.n),
        _ => look_again(e.n),
    }
    true
}

/// What a letter is called in a sentence.
pub fn name(subject: &str) -> String {
    if subject.trim().is_empty() { w("a mail without a subject").into() } else { subject.to_owned() }
}

/// The most bytes that a mail from this account may have.
pub fn most(account: &str) -> u64 {
    hub().book().account(account).map_or(35 << 20, |a| a.most)
}

/// Why it couldn't go.
pub fn refused(why: &str, account: &str) -> String {
    let at = || hub().book().at(Some(account));
    match why {
        why::PEOPLE => say!("The draft at {} goes to other people than this window showed. Look at who gets it and send it again.", at()),
        why::SIZE => say!("It is larger than the {} that {} takes.", words::size(most(account)), at()),
        why::TOKEN => crate::begin::no_sending(mailroom_engine::account::email(account)),
        why::NOBODY => w("Nobody is named to send it to.").into(),
        why::FILE => w("One of its files is no longer on this computer.").into(),
        why::OFF => w("Changes are off, so nothing is sent.").into(),
        said => say!("{} refused it: {}", at(), said),
    }
}

type Line = (String, Vec<(SharedString, String)>);

/// The line at the foot about a letter that needs the person.
pub fn trouble(errands: &[Errand]) -> Option<Line> {
    let of = |s: State| errands.iter().find(move |e| e.state == s);
    if let Some(e) = of(State::Unsure) {
        return Some((say!("Did this go? {}", name(&e.subject)), vec![(w("Show"), format!("draft:{}", e.n)), (w("Check"), format!("look-again:{}", e.n))]));
    }
    let e = of(State::Refused).or_else(|| of(State::Late))?;
    Some((say!("Not sent: {}", name(&e.subject)), vec![(w("Show"), format!("draft:{}", e.n))]))
}

/// The line about one that is going. `but`: another place tells of that one.
pub fn going(errands: &[Errand], now: i64, but: Option<i64>) -> Option<Line> {
    let late = errands.iter().find(|e| matches!(e.state, State::Waiting | State::Going) && e.due <= now && Some(e.n) != but);
    late.map(|e| (say!("Sending “{}”…", name(&e.subject)), Vec::new()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// The seconds of Undo Send.
    Counts,
    /// Send Later was chosen a moment ago.
    Later,
    /// It can't be stopped any more: it goes.
    Goes,
}

/// A letter that can still be stopped, or could until a moment ago.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leaves {
    pub n: i64,
    pub how: How,
    /// Until when it can be stopped with one click.
    pub until: i64,
    subject: String,
    due: i64,
}

/// The one that a person may want back.
pub fn leaves(errands: &[Errand], now: i64, offline: bool) -> Option<Leaves> {
    let of = |e: &Errand, how, until| Leaves { n: e.n, how, until, subject: e.subject.clone(), due: e.due };
    // (The last one that was sent.)
    if let Some(e) = errands.iter().rfind(|e| e.state == State::Waiting && !e.later && e.due > now) {
        return Some(of(e, How::Counts, e.due));
    }
    if let Some((e, until)) = just_later(errands, now) {
        return Some(of(e, How::Later, until));
    }
    let went = |e: &&Errand| matches!(e.state, State::Waiting | State::Going) && !e.later && (e.due..e.due + MOMENT).contains(&now);
    errands.iter().rfind(went).filter(|_| !offline).map(|e| of(e, How::Goes, e.due))
}

impl Leaves {
    pub fn said(&self) -> String {
        match self.how {
            How::Later => {
                let z = clock::now();
                say!("“{}” goes {}", name(&self.subject), words::ahead(&words::at(self.due * 1000, &z), &z))
            }
            _ => say!("Sending “{}”…", name(&self.subject)),
        }
    }

    /// What can be done, as a command.
    pub fn undo(&self) -> Option<String> {
        (self.how != How::Goes).then(|| format!("hold:{}", self.n))
    }

    pub fn hurry(&self) -> Option<String> {
        (self.how == How::Counts).then(|| format!("hurry:{}", self.n))
    }

    /// The same at the foot, which has no bar that shows the time.
    pub fn line(&self, now: i64) -> Line {
        let said = if self.how == How::Counts { say!("Sending “{}” in {}", name(&self.subject), self.until - now) } else { self.said() };
        (said, self.undo().map(|c| (w("Undo"), c)).into_iter().chain(self.hurry().map(|c| (w("Send Now"), c))).collect())
    }
}

/// The one that Send Later was chosen for a moment ago.
fn just_later(errands: &[Errand], now: i64) -> Option<(&Errand, i64)> {
    let (n, until) = (*LATER.lock().unwrap())?;
    errands.iter().find(|e| e.n == n && now < until && e.state == State::Waiting && e.later && e.due > now).map(|e| (e, until))
}

/// When a letter goes, and what it needs.
pub fn goes(at: &Zoned, now: &Zoned) -> String {
    let when = words::ahead(at, now);
    // (Without the service it is this program that has to be there.)
    if Settings::shared().background { say!("Goes {}, if this computer is on.", when) } else { say!("Goes {}, if Mailroom is open.", when) }
}

// ---- Send Later, and Snooze ----

/// An hour and a minute.
fn hour(minutes: u16) -> (i8, i8) {
    ((minutes / 60) as i8, (minutes % 60) as i8)
}

/// The moments that are offered, in order.
pub fn moments(now: &Zoned, times: &Times) -> Vec<(SharedString, Zoned)> {
    let at = |days: i64, minutes: u16| {
        let (h, m) = hour(minutes);
        now.checked_add(days.days()).ok().and_then(|z| z.date().at(h, m, 0, 0).to_zoned(now.time_zone().clone()).ok())
    };
    let next = |day: Weekday| (1..=7).find(|d| now.checked_add(d.days()).is_ok_and(|z| z.weekday() == day)).unwrap_or(7);
    let mut out = Vec::new();
    // (Not when it is evening within the hour.)
    out.extend(at(0, times.evening).filter(|z| now.checked_add(1.hours()).is_ok_and(|soon| soon < *z)).map(|z| (w("This Evening"), z)));
    out.extend(at(1, times.morning).map(|z| (w("Tomorrow Morning"), z)));
    out.extend(at(1, times.afternoon).map(|z| (w("Tomorrow Afternoon"), z)));
    // (On Friday tomorrow says it already.)
    let (saturday, monday) = (next(Weekday::Saturday), next(Weekday::Monday));
    let mut later = Vec::new();
    if saturday > 1 {
        let name = if saturday > 5 { w("Next Weekend") } else { w("This Weekend") };
        later.extend(at(saturday, times.weekend).map(|z| (name, z)));
    }
    if monday > 1 {
        later.extend(at(monday, times.morning).map(|z| (w("Monday Morning"), z)));
    }
    later.sort_by(|a, b| a.1.cmp(&b.1));
    out.extend(later);
    out
}

/// In English, Dutch, German and Spanish.
const WEEKDAYS: [&[&str]; 7] = [
    &["monday", "maandag", "ma", "montag", "mo", "lunes", "lu"],
    &["tuesday", "dinsdag", "di", "dienstag", "martes"],
    &["wednesday", "woensdag", "wo", "mittwoch", "miércoles", "miercoles", "mi"],
    &["thursday", "donderdag", "do", "donnerstag", "jueves", "ju"],
    &["friday", "vrijdag", "vr", "freitag", "fr", "viernes", "vi"],
    &["saturday", "zaterdag", "za", "samstag", "sa", "sábado", "sabado"],
    &["sunday", "zondag", "zo", "sonntag", "so", "domingo"],
];
const MONTHS: [&[&str]; 12] = [
    &["january", "januari", "januar", "enero", "jan"],
    &["february", "februari", "februar", "febrero", "feb"],
    &["march", "maart", "mrt", "märz", "marzo", "mar"],
    &["april", "abril", "apr"],
    &["may", "mei", "mai", "mayo"],
    &["june", "juni", "junio", "jun"],
    &["july", "juli", "julio", "jul"],
    &["august", "augustus", "agosto", "aug"],
    &["september", "septiembre", "sept", "sep"],
    &["october", "oktober", "octubre", "okt", "oct"],
    &["november", "noviembre", "nov"],
    &["december", "dezember", "diciembre", "dec", "dez"],
];

/// Reads a moment as a person types it: “tomorrow 8”, “fri 14:30”, “in 2
/// hours”, “14 jan 9:00”, “Jan 12, 2027”, “18:00”. None: not a moment, or one
/// that has gone.
pub fn moment(said: &str, now: &Zoned, times: &Times) -> Option<Zoned> {
    let said = said.to_lowercase().replace([',', '@'], " ");
    let small = ["at", "on", "of", "next", "the", "om", "op", "de", "volgende", "um", "am", "den", "nächsten", "a", "las", "el", "de", "la", "por", "próximo", "uur", "uhr"];
    // (“3. März”, and “fr.”)
    let mut words: Vec<&str> = said.split_whitespace().map(|x| x.trim_end_matches('.')).collect();
    if let ["in" | "over" | "en", n, unit] = words.as_slice() {
        let n: i64 = if matches!(*n, "a" | "an" | "one" | "een" | "één" | "einer" | "einem" | "un" | "una") { 1 } else { n.parse().ok()? };
        let span = match *unit {
            "min" | "mins" | "minute" | "minutes" | "minuut" | "minuten" | "minuto" | "minutos" => n.minutes(),
            "hour" | "hours" | "h" | "uur" | "uren" | "stunde" | "stunden" | "hora" | "horas" => n.hours(),
            "day" | "days" | "dag" | "dagen" | "tag" | "tagen" | "día" | "días" | "dia" | "dias" => n.days(),
            "week" | "weeks" | "weken" | "woche" | "wochen" | "semana" | "semanas" => n.weeks(),
            _ => return None,
        };
        return now.checked_add(span).ok().filter(|z| z > now);
    }
    // (“5 am” is a time, and “am Freitag” is a day.)
    words = words.iter().enumerate().filter(|(n, x)| !small.contains(x) || **x == "am" && *n > 0 && words[n - 1].parse::<i8>().is_ok()).map(|x| *x.1).collect();
    let named = |word: &str, all: &[&[&str]]| all.iter().position(|names| names.iter().any(|d| word.chars().count() >= 3 && d.starts_with(word) || *d == word));
    let mut date = None;
    let (mut day, mut month, mut year): (Option<i8>, Option<i8>, Option<i16>) = (None, None, None);
    let mut time = None;
    let mut number: Option<i8> = None;
    let mut late = false;
    for word in words {
        if matches!(word, "today" | "vandaag" | "heute" | "hoy") {
            date = Some(now.date());
        } else if matches!(word, "tonight" | "vanavond") {
            (date, time, late) = (Some(now.date()), time.or(Some((20, 0))), true);
        } else if matches!(word, "tomorrow" | "tom" | "mañana" | "manana") || word == "morgen" && date.is_none() {
            date = now.date().tomorrow().ok();
        } else if let Some(d) = named(word, &WEEKDAYS).filter(|_| word != "mar" || number.is_none() && olo_kit::words::current().code == "es") {
            // (“mar” is a Tuesday in Spanish alone, and not in “3 mar”.)
            let to = (1..=7).find(|n| now.date().checked_add(n.days()).is_ok_and(|x| x.weekday().to_monday_zero_offset() as usize == d))?;
            date = now.date().checked_add(to.days()).ok();
        } else if let Some(m) = named(word, &MONTHS) {
            month = Some(m as i8 + 1);
            if day.is_none() {
                day = number.take();
            }
        } else if matches!(word, "morning" | "ochtend" | "morgen" | "vormittag" | "früh") {
            time = time.or(Some(hour(times.morning)));
        } else if matches!(word, "noon" | "mittag" | "mediodía") {
            time = Some((12, 0));
        } else if matches!(word, "afternoon" | "middag" | "nachmittag" | "tarde") {
            time = time.or(Some(hour(times.afternoon)));
        } else if matches!(word, "evening" | "avond" | "abend" | "noche") {
            (time, late) = (time.or(Some(hour(times.evening))), true);
        } else if word == "am" || word == "pm" {
            let (h, m) = number.take().map(|n| (n, 0)).or(time)?;
            time = Some(half(h, m, word == "pm")?);
        } else if let Some(d) = ["st", "nd", "rd", "th"].iter().find_map(|end| word.strip_suffix(end)?.parse().ok()) {
            day = Some(d);
        } else if word.len() == 4 && word.bytes().all(|b| b.is_ascii_digit()) {
            year = word.parse().ok();
        } else {
            let (digits, half_day) = word.strip_suffix("pm").map(|d| (d, Some(true))).or_else(|| word.strip_suffix("am").map(|d| (d, Some(false)))).unwrap_or((word, None));
            let (h, m) = match digits.split_once([':', '.']) {
                Some((h, m)) => (h.parse().ok()?, Some(m.parse().ok()?)),
                None => (digits.trim_end_matches(['h', 'u']).parse().ok()?, None),
            };
            match (half_day, m) {
                (Some(pm), m) => time = Some(half(h, m.unwrap_or(0), pm)?),
                (None, Some(m)) => time = Some((h, m)),
                // (“jan 12”.)
                (None, None) if month.is_some() && day.is_none() => day = Some(h),
                // (A day of a month, or an hour: the next word tells.)
                (None, None) if number.is_none() => number = Some(h),
                _ => return None,
            }
        }
    }
    match (day, month) {
        (Some(d), Some(m)) => {
            let on = jiff::civil::Date::new(year.unwrap_or(now.year()), m, d).ok()?;
            // (Without a year it is the next one with that date.)
            date = Some(if year.is_none() && on < now.date() { on.checked_add(1.years()).ok()? } else { on });
        }
        (None, None) if year.is_none() => {}
        _ => return None,
    }
    let (mut h, m) = match (number, time) {
        (Some(n), _) => (n, 0),
        (None, Some(t)) => t,
        (None, None) if date.is_some() => hour(times.morning),
        _ => return None,
    };
    if late && h < 12 {
        h += 12;
    }
    let on = |d: jiff::civil::Date| d.at(h, m, 0, 0).to_zoned(now.time_zone().clone()).ok();
    if !(0..24).contains(&h) || !(0..60).contains(&m) {
        return None;
    }
    match date {
        Some(d) => on(d).filter(|z| z > now),
        None => on(now.date()).filter(|z| z > now).or_else(|| on(now.date().tomorrow().ok()?)),
    }
}

/// The moments for a menu: `command` with the second behind it.
pub fn moments_menu(title: SharedString, command: &str, named: Option<Zoned>) -> olo_kit::Menu {
    let now = clock::now();
    let mut menu = olo_kit::Menu::new(title);
    let rest = moments(&now, &Settings::shared().times).into_iter().filter(|m| named.as_ref() != Some(&m.1));
    for (name, at) in named.iter().map(|z| (w("The Day in the Mail"), z.clone())).chain(rest) {
        menu = menu.item(name, format!("{command}{}", at.timestamp().as_second())).detail(words::ahead(&at, &now));
    }
    menu.separator()
}

/// The day that a mail names, if it is still to come: it comes back in the
/// morning of that day, or two hours before the time beside it.
pub fn named(text: &str, sent: &Zoned, now: &Zoned, times: &Times) -> Option<Zoned> {
    let (day, time) = day_in(text, sent, now)?;
    let (h, m) = hour(times.morning);
    let morning = day.at(h, m, 0, 0).to_zoned(now.time_zone().clone()).ok()?;
    let before = time.and_then(|(h, m)| day.at(h, m, 0, 0).to_zoned(now.time_zone().clone()).ok()?.checked_sub(2.hours()).ok());
    Some(before.map_or(morning.clone(), |z| z.min(morning))).filter(|z| z > now)
}

/// The first day in a text that is still to come, and the time close behind
/// it. Only what surely is a day counts: “14 January”, “Saturday”,
/// “tomorrow”.
pub fn day_in(text: &str, sent: &Zoned, now: &Zoned) -> Option<(jiff::civil::Date, Option<(i8, i8)>)> {
    let text: String = text.chars().take(6000).collect::<String>().to_lowercase();
    let all: Vec<&str> = text.split(|c: char| c.is_whitespace() || matches!(c, ',' | '(' | ')' | ';' | '!' | '?')).map(|x| x.trim_end_matches(['.', ':'])).filter(|x| !x.is_empty()).collect();
    let whole = |x: &str, list: &[&[&str]]| list.iter().position(|names| names.contains(&x));
    // (“May” and “mar” are words of their own too. Beside a figure they are
    // months.)
    let number = |x: Option<&&str>| x.and_then(|x| x.trim_end_matches(['s', 't', 'n', 'd', 'r', 'h', '.']).parse::<i8>().ok()).filter(|n| (1..=31).contains(n));
    let date = |d: i8, m: usize| {
        let day = jiff::civil::Date::new(sent.year(), m as i8 + 1, d).ok()?;
        if day < sent.date() { day.checked_add(1.years()).ok() } else { Some(day) }
    };
    for (n, x) in all.iter().enumerate() {
        let before = n.checked_sub(1).and_then(|b| all.get(b));
        let day = if let Some(m) = whole(x, &MONTHS) {
            number(before).or_else(|| number(all.get(n + 1))).and_then(|d| date(d, m))
        } else if let Some(d) = whole(x, &WEEKDAYS).filter(|_| x.chars().count() > 3) {
            // (“The changes from Monday” were on a day that has been.)
            let past = before.is_some_and(|b| matches!(*b, "last" | "from" | "since" | "vorige" | "afgelopen" | "van" | "sinds" | "letzten" | "vom" | "von" | "seit" | "pasado" | "del" | "desde"));
            // (“Thursday 14 January” is said by its date.)
            let dated = number(all.get(n + 1)).is_some() && all.get(n + 2).is_some_and(|m| whole(m, &MONTHS).is_some());
            (1..=7).filter(|_| !past && !dated).find_map(|k| sent.date().checked_add(k.days()).ok().filter(|z| z.weekday().to_monday_zero_offset() as usize == d))
        } else if matches!(*x, "tomorrow" | "morgen" | "mañana") && !before.is_some_and(|b| matches!(*b, "goede" | "guten" | "la" | "jeden")) {
            sent.date().tomorrow().ok()
        } else {
            None
        };
        let Some(day) = day.filter(|d| *d >= now.date()) else { continue };
        let time = all[n + 1..].iter().take(4).find_map(|t| {
            let (h, m) = t.split_once(':')?;
            Some((h.parse::<i8>().ok().filter(|h| (0..24).contains(h))?, m.get(..2)?.parse::<i8>().ok().filter(|m| (0..60).contains(m))?))
        });
        return Some((day, time));
    }
    None
}

fn half(h: i8, m: i8, pm: bool) -> Option<(i8, i8)> {
    (1..=12).contains(&h).then_some((h % 12 + if pm { 12 } else { 0 }, m))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The examples beside the fields can be typed as they stand there.
    #[test]
    fn the_examples_are_understood_in_every_language() {
        let now: Zoned = "2027-01-13T14:05:00+01:00[Europe/Amsterdam]".parse().unwrap();
        for english in ["Such as: tomorrow 9:00, Friday 14:30, in 2 hours, 3 March.", "Such as: friday 9, tomorrow, in 3 days"] {
            let meant: Vec<_> = english.split_once(':').unwrap().1.trim_end_matches('.').split(',').map(|x| moment(x, &now, &Times::default())).collect();
            assert!(meant.iter().all(Option::is_some), "{meant:?}");
            for (code, said) in words::everywhere(english) {
                let examples = said.split_once([':', '：']).unwrap().1.trim_end_matches(['.', '。']);
                let read: Vec<_> = examples.split([',', '、', '，']).map(|x| moment(x, &now, &Times::default())).collect();
                assert_eq!(read, meant, "{code}: {examples}");
            }
        }
    }

    #[test]
    fn moments_as_people_type_them() {
        // A Wednesday.
        let now: Zoned = "2027-01-13T14:05:00+01:00[Europe/Amsterdam]".parse().unwrap();
        for (said, is) in [
            ("tomorrow", "2027-01-14T08:00"),
            ("Tomorrow at 9", "2027-01-14T09:00"),
            ("tomorrow afternoon", "2027-01-14T13:00"),
            ("fri 14:30", "2027-01-15T14:30"),
            ("wednesday", "2027-01-20T08:00"),
            ("next Monday 9.15", "2027-01-18T09:15"),
            ("18:00", "2027-01-13T18:00"),
            ("8:00", "2027-01-14T08:00"),
            ("5pm", "2027-01-13T17:00"),
            ("5 pm", "2027-01-13T17:00"),
            ("12 am", "2027-01-14T00:00"),
            ("tonight", "2027-01-13T20:00"),
            ("tonight at 9", "2027-01-13T21:00"),
            ("in 2 hours", "2027-01-13T16:05"),
            ("in an hour", "2027-01-13T15:05"),
            ("in 3 days", "2027-01-16T14:05"),
            ("3 march 10:00", "2027-03-03T10:00"),
            ("2 jan", "2028-01-02T08:00"),
            ("14 january 2027", "2027-01-14T08:00"),
            ("January 14, 2027", "2027-01-14T08:00"),
            ("jan 14 2027", "2027-01-14T08:00"),
            ("Thu, Jan 14, 2027, 12:00", "2027-01-14T12:00"),
            ("jan 14 2028 9", "2028-01-14T09:00"),
            ("29 feb 2028", "2028-02-29T08:00"),
            ("jan 14", "2027-01-14T08:00"),
            ("jan 14 9", "2027-01-14T09:00"),
            ("jan 14 at 5 pm", "2027-01-14T17:00"),
            ("jan 2", "2028-01-02T08:00"),
            ("14th of January", "2027-01-14T08:00"),
            ("March 3rd 10:00", "2027-03-03T10:00"),
            ("mar 3", "2027-03-03T08:00"),
            ("3 mar 10:00", "2027-03-03T10:00"),
            ("14 de enero de 2027", "2027-01-14T08:00"),
            ("morgen 9:00", "2027-01-14T09:00"),
            ("morgenochtend", ""),
            ("vrijdagmiddag", ""),
            ("vrijdag om 9 uur", "2027-01-15T09:00"),
            ("over 2 dagen", "2027-01-15T14:05"),
            ("vanavond", "2027-01-13T20:00"),
            ("3 maart 10:00", "2027-03-03T10:00"),
            ("3. März 10:00", "2027-03-03T10:00"),
            ("Fr. 14:30", "2027-01-15T14:30"),
            ("Mo 9", "2027-01-18T09:00"),
            ("am Freitag um 9 Uhr", "2027-01-15T09:00"),
            ("morgen Nachmittag", "2027-01-14T13:00"),
            ("in 3 Tagen", "2027-01-16T14:05"),
            ("el viernes a las 9", "2027-01-15T09:00"),
            ("en 2 horas", "2027-01-13T16:05"),
        ] {
            assert_eq!(moment(said, &now, &Times::default()).map(|z| z.strftime("%Y-%m-%dT%H:%M").to_string()).unwrap_or_default(), is, "{said}");
        }
        for said in
            ["", "soon", "today 9:00", "in 0 hours", "25:00", "31 feb", "8 9", "13pm", "tomorrow 8 cows", "jan", "jan 2027", "friday 2027", "friday 9th", "12 jan 2027", "jan 12 2026", "jan 14 9 8"]
        {
            assert_eq!(moment(said, &now, &Times::default()), None, "{said}");
        }
        // The day that a mail names, sent on Tuesday.
        let sent: Zoned = "2027-01-12T09:00:00+01:00[Europe/Amsterdam]".parse().unwrap();
        for (text, is) in [
            ("Thursday 14 January, 15:00 to 16:00 in Room 2", "2027-01-14T08:00"),
            ("We leave on Saturday at nine.", "2027-01-16T08:00"),
            ("The train goes on January 20th at 9:10.", "2027-01-20T07:10"),
            ("Zullen we vrijdag bellen?", "2027-01-15T08:00"),
            ("It was fine last Friday, thank you", ""),
            ("With the changes from Monday. Can you choose before Thursday?", "2027-01-14T08:00"),
            ("De proeven van maandag zijn goed", ""),
            ("You may march on, in May or so", ""),
            ("tomorrow at the latest", ""),
            ("Goede morgen Sam, hoe gaat het?", ""),
            ("Invoice 2026-114 is paid. See you", ""),
        ] {
            assert_eq!(named(text, &sent, &now, &Times::default()).map(|z| z.strftime("%Y-%m-%dT%H:%M").to_string()).unwrap_or_default(), is, "{text}");
        }
        let offers: Vec<String> = moments(&now, &Times::default()).iter().map(|m| m.1.strftime("%a %H:%M").to_string()).collect();
        assert_eq!(offers, ["Wed 18:00", "Thu 08:00", "Thu 13:00", "Sat 09:00", "Mon 08:00"]);
    }
}
