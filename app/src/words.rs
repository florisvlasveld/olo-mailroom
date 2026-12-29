//! Mailroom's words in the person's language, the one Olo is set to, and how
//! dates and times are said. The words it shares with Olo's own programs
//! (Cancel, Reply, Trash) are in Olo's catalogs and the kit finds them. Its own
//! are in `words/CODE.txt` in this crate, in the format of Olo's, because a
//! program beside Olo can't add to Olo's catalogs.
//!
//! A word that a person reads is handed over as [`w`], [`say!`] or [`count`]
//! with the English as a literal. The test below finds them so in the code,
//! and checks that each is in every language.

use std::{collections::HashMap, fmt::Display, sync::OnceLock};

use jiff::{Timestamp, Zoned, civil::Date};
use olo_kit::{SharedString, clock, style, words as kit};

const CATALOGS: [(&str, &str); 12] = [
    ("de", include_str!("../words/de.txt")),
    ("es", include_str!("../words/es.txt")),
    ("fr", include_str!("../words/fr.txt")),
    ("hi", include_str!("../words/hi.txt")),
    ("it", include_str!("../words/it.txt")),
    ("ja", include_str!("../words/ja.txt")),
    ("ko", include_str!("../words/ko.txt")),
    ("nl", include_str!("../words/nl.txt")),
    ("pt-BR", include_str!("../words/pt-BR.txt")),
    ("ru", include_str!("../words/ru.txt")),
    ("zh-Hans", include_str!("../words/zh-Hans.txt")),
    ("zh-Hant", include_str!("../words/zh-Hant.txt")),
];

/// `english` in the language Olo is set to: from Mailroom's catalog, else
/// from Olo's, else as it is. Where one English word is two in another
/// language, what it is about stands behind it: `Set Aside [mailbox]`. Nobody
/// sees that.
pub fn w(english: &'static str) -> SharedString {
    if marks() {
        return SharedString::from(format!("⟦{}⟧", bare(english)));
    }
    let language = kit::current();
    if language.code != "en"
        && let Some([first, ..]) = own(language.code).and_then(|words| words.get(english)).map(Vec::as_slice)
    {
        // (Not a literal: the kit shows it as it is, and doesn't look it up
        // again in Olo's catalog.)
        return SharedString::new(*first);
    }
    let said = bare(english);
    if said == english { kit::of(english) } else { SharedString::new(said) }
}

/// Without what it is about.
fn bare(english: &'static str) -> &'static str {
    english.strip_suffix(']').and_then(|e| e.split_once(" [")).map_or(english, |(said, _)| said)
}

/// `MAILROOM_WORDS=marks` puts marks around every word that comes from here,
/// in a debug build. What a window shows without them can't be translated.
fn marks() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    cfg!(debug_assertions) && *ON.get_or_init(|| std::env::var("MAILROOM_WORDS").is_ok_and(|v| v == "marks"))
}

/// A sentence with its parts put in: `say!("Reply to {}", name)`.
#[macro_export]
macro_rules! say {
    ($pattern:literal $(, $part:expr)* $(,)?) => {
        $crate::words::fill($crate::words::w($pattern), &[$(&$part as &dyn std::fmt::Display),*])
    };
}

pub fn fill(pattern: SharedString, parts: &[&dyn Display]) -> String {
    kit::fill(&pattern, parts)
}

/// A sentence that counts something: `one` and `other` are the English, with
/// `{n}` where the figure goes. A catalog has it under `other`, with a line
/// for each of its language's forms. When `one` has no figure in it, it has
/// words of its own in each language.
pub fn count(n: usize, one: &'static str, other: &'static str) -> String {
    let language = kit::current();
    let put = |s: &str| s.replace("{n}", &figure(n));
    if marks() {
        return format!("⟦{}⟧", put(if n == 1 { one } else { other }));
    }
    if n == 1 && !one.contains('1') {
        return w(one).into();
    }
    let Some(forms) = own(language.code).and_then(|words| words.get(other)) else { return put(if n == 1 { one } else { other }) };
    let name = match language.counting.form(n as u64) {
        kit::Form::One => "one: ",
        kit::Form::Few => "few: ",
        kit::Form::Many => "many: ",
        kit::Form::Other => "other: ",
    };
    let form = forms.iter().find_map(|f| f.strip_prefix(name)).or_else(|| forms.last().map(|f| f.split_once(": ").map_or(*f, |f| f.1)));
    put(form.unwrap_or(other))
}

type Catalog = HashMap<&'static str, Vec<&'static str>>;

/// The words in the language with this tag, read the first time that a
/// language other than English is wanted.
fn own(code: &str) -> Option<&'static Catalog> {
    static READ: OnceLock<HashMap<&'static str, Catalog>> = OnceLock::new();
    READ.get_or_init(|| CATALOGS.iter().map(|(code, text)| (*code, read(text))).collect()).get(code)
}

/// A catalog: blocks apart by an empty line, the English and then the
/// translation (or a line for each form of a count). `#` begins a comment.
fn read(text: &'static str) -> Catalog {
    let mut words = HashMap::new();
    let mut block: Vec<&'static str> = Vec::new();
    for line in text.lines().chain([""]) {
        if line.trim().is_empty() {
            if block.len() > 1 {
                words.insert(block[0], block[1..].to_vec());
            }
            block.clear();
        } else if !line.starts_with('#') {
            block.push(line);
        }
    }
    words
}

/// `15,400`, as the language writes it.
pub fn figure(n: usize) -> String {
    style::thousands(n)
}

/// A moment, given in thousandths of a second, where the person is.
pub fn at(ms: i64, now: &Zoned) -> Zoned {
    Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned(now.time_zone().clone())
}

pub fn time(z: &Zoned) -> String {
    clock::time(z.hour() as u32, z.minute() as u32, None, clock::twenty_four_hour())
}

fn written(d: Date, short: bool, year: bool) -> String {
    clock::written_date(d.year().into(), d.month() as u8, d.day() as u8, short, year)
}

fn weekday(d: Date, short: bool) -> String {
    clock::weekday_name(d.weekday().to_monday_zero_offset() as u8, short).to_owned()
}

/// “Tue 12 Jan”: a day with its weekday, as the language puts them.
fn on_day(d: Date, date: &str, short: bool) -> String {
    if kit::current().code == "en" {
        return format!("{} {date}", weekday(d, short));
    }
    clock::with_weekday(d.weekday().to_monday_zero_offset() as u8, date, short)
}

fn away(d: Date, today: Date) -> i32 {
    (d - today).get_days()
}

/// When, as short as it can be in a list: a time, a weekday, a day or a
/// year.
pub fn when_short(ms: i64, now: &Zoned) -> String {
    let z = at(ms, now);
    let (d, today) = (z.date(), now.date());
    match away(d, today) {
        0 => time(&z),
        -6..=-1 => weekday(d, true),
        _ if d.year() == today.year() || away(d, today) > -200 => written(d, true, false),
        _ => clock::month_year(d.year().into(), d.month() as u8, true),
    }
}

/// When something goes that is still to come, in a list: “Goes Fri”.
pub fn goes_short(ms: i64, now: &Zoned) -> String {
    let d = at(ms, now).date();
    let when = if (1..=6).contains(&away(d, now.date())) { weekday(d, true) } else { when_short(ms, now) };
    say!("Goes {}", when)
}

/// When something comes back, in a list: “16:00”, “Fri 09:00”, “3 Mar”.
pub fn back_short(ms: i64, now: &Zoned) -> String {
    let z = at(ms, now);
    match away(z.date(), now.date()) {
        0 => time(&z),
        1..=6 => format!("{} {}", weekday(z.date(), true), time(&z)),
        _ => when_short(ms, now),
    }
}

/// The same on paper, which is read on another day: “Tuesday 12 January 2027,
/// 13:41”.
pub fn in_full(ms: i64, now: &Zoned) -> String {
    let z = at(ms, now);
    clock::with_time(&on_day(z.date(), &written(z.date(), false, true), false), &time(&z))
}

/// When, over a message: “Today, 13:41”.
pub fn when(ms: i64, now: &Zoned) -> String {
    let z = at(ms, now);
    let (d, today) = (z.date(), now.date());
    let day = match away(d, today) {
        0 => w("Today").to_string(),
        -1 => w("Yesterday").to_string(),
        -6..=-2 => weekday(d, false),
        _ if d.year() == today.year() => on_day(d, &written(d, true, false), true),
        _ => written(d, true, true),
    };
    clock::with_time(&day, &time(&z))
}

/// The heading over the mail of a day or of a longer time, and when what
/// stands under it begins.
pub fn period(ms: i64, now: &Zoned) -> (String, i64) {
    period_from(ms, now, clock::week_start())
}

/// `first`: the day that a week begins on, 0 for Monday.
fn period_from(ms: i64, now: &Zoned, first: u8) -> (String, i64) {
    let d = at(ms, now).date();
    let today = now.date();
    let month = Date::constant(d.year(), d.month(), 1);
    let into = (i64::from(today.weekday().to_monday_zero_offset()) - i64::from(first)).rem_euclid(7);
    let week = |back: i64| today.checked_sub(jiff::Span::new().days(into + 7 * back)).unwrap_or(d);
    let (said, from) = match away(d, today) {
        0.. => (w("Today").into(), today),
        -1 => (w("Yesterday").into(), d),
        _ if d >= week(0) => (w("This Week").into(), week(0)),
        _ if d >= week(1) => (w("Last Week").into(), week(1)),
        _ if (d.year(), d.month()) == (today.year(), today.month()) => (w("Earlier This Month").into(), month),
        _ if d.year() == today.year() => (clock::month_name(d.month() as u8, false).to_owned(), month),
        _ => (clock::month_year(d.year().into(), d.month() as u8, false), month),
    };
    let begins = from.to_zoned(now.time_zone().clone()).map_or(i64::MIN, |z| z.timestamp().as_millisecond());
    (said, begins)
}

/// `January 2026`, from seconds.
pub fn month_of(seconds: i64, now: &Zoned) -> String {
    let d = at(seconds * 1000, now).date();
    clock::month_year(d.year().into(), d.month() as u8, false)
}

/// “14:05”, or the day with it when that isn't today.
pub fn moment(seconds: i64, now: &Zoned) -> String {
    let z = at(seconds * 1000, now);
    if z.date() == now.date() { time(&z) } else { format!("{} {}", written(z.date(), true, false), time(&z)) }
}

/// “12 January”, from seconds.
pub fn date(seconds: i64) -> String {
    let now = mailroom_engine::clock::now();
    let d = at(seconds * 1000, &now).date();
    written(d, false, d.year() != now.year())
}

/// A day as a card has it: “Thursday”, and the date with it when that isn't
/// near.
pub fn day(d: Date, now: &Zoned) -> String {
    let today = now.date();
    match away(d, today) {
        0 => w("Today").to_string(),
        1 => w("Tomorrow").to_string(),
        2..=6 => weekday(d, false),
        _ => on_day(d, &written(d, false, d.year() != today.year()), false),
    }
}

/// A moment that is still to come: “tomorrow at 08:00”.
pub fn ahead(z: &Zoned, now: &Zoned) -> String {
    let (d, today) = (z.date(), now.date());
    let day = match away(d, today) {
        0 => w("today").to_string(),
        1 => w("tomorrow").to_string(),
        2..=6 => weekday(d, false),
        _ => written(d, false, d.year() != today.year()),
    };
    say!("{} at {}", day, time(z))
}

/// “Mona, Eva and Karim”.
pub fn list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [all @ .., last] => say!("{} and {}", all.join(", "), last),
    }
}

/// The size of a file.
pub fn size(bytes: u64) -> String {
    olo_kit::files::format_size(bytes)
}

/// What Mailroom's own catalogs make of a text.
#[cfg(test)]
pub fn everywhere(english: &str) -> Vec<(&'static str, &'static str)> {
    CATALOGS.iter().map(|(code, text)| (*code, read(text).get(english).unwrap_or_else(|| panic!("{code} has no {english}"))[0])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Zoned {
        "2027-01-13T14:05:00+01:00[Europe/Amsterdam]".parse().unwrap()
    }

    fn ms(s: &str) -> i64 {
        format!("{s}+01:00[Europe/Amsterdam]").parse::<Zoned>().unwrap().timestamp().as_millisecond()
    }

    #[test]
    fn nobody_sees_what_a_word_is_about() {
        assert_eq!(["Set Aside [mailbox]", "Set Aside", "[ ]"].map(bare), ["Set Aside", "Set Aside", "[ ]"]);
        assert_eq!(w("Set Aside [mailbox]"), "Set Aside");
    }

    #[test]
    fn days_as_people_say_them() {
        let n = now();
        let h = |s, first| period_from(ms(s), &n, first).0;
        // (Now it is a Wednesday, and a week begins on Monday, or on Sunday.)
        assert_eq!([h("2027-01-13T09:00", 0), h("2027-01-12T23:59", 0), h("2027-01-11T09:00", 0)], ["Today", "Yesterday", "This Week"]);
        assert_eq!([h("2027-01-10T09:00", 0), h("2027-01-10T09:00", 6), h("2027-01-04T00:00", 0)], ["Last Week", "This Week", "Last Week"]);
        assert_eq!([h("2027-01-02T09:00", 0), h("2026-12-31T09:00", 0)], ["Earlier This Month", "December 2026"]);
        assert_eq!(period(ms("2027-01-12T23:59"), &n).1, ms("2027-01-12T00:00"));
        assert_eq!([period_from(ms("2027-01-11T09:00"), &n, 0).1, period_from(ms("2027-01-06T09:00"), &n, 0).1], [ms("2027-01-11T00:00"), ms("2027-01-04T00:00")]);
        // On the first day of a week there is no This Week, and Yesterday was
        // in the last one.
        let monday = "2027-01-11T10:00+01:00[Europe/Amsterdam]".parse().unwrap();
        assert_eq!([period_from(ms("2027-01-10T09:00"), &monday, 0).0, period_from(ms("2027-01-09T09:00"), &monday, 0).0], ["Yesterday", "Last Week"]);
        assert_eq!(when_short(ms("2027-01-12T13:41"), &n), "Tue");
        assert_eq!(count(1, "1 mail", "{n} mails"), "1 mail");
        assert_eq!(count(15400, "1 mail", "{n} mails"), "15,400 mails");
        assert_eq!(list(&["Mona".into(), "Eva".into(), "Karim".into()]), "Mona, Eva and Karim");
    }

    /// Escape takes the button that says “Cancel” in English, else the first.
    /// So where another one comes first, Cancel isn't handed over translated.
    #[test]
    fn escape_is_cancel_in_every_language() {
        let mut left = vec![std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"))];
        while let Some(path) = left.pop() {
            if path.is_dir() {
                left.extend(std::fs::read_dir(&path).unwrap().map(|f| f.unwrap().path()));
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(!text.contains(concat!(", &w(", "\"Cancel\")")), "{} has an alert with a translated Cancel behind another button", path.display());
        }
    }

    /// The string that begins at `at`, and where it ends.
    fn literal(text: &str, at: usize) -> Option<(String, usize)> {
        let rest = text.get(at..)?.strip_prefix('"')?;
        let mut out = String::new();
        let mut chars = rest.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => return Some((out, at + i + 2)),
                '\\' => match chars.next()?.1 {
                    'n' => out.push('\n'),
                    c => out.push(c),
                },
                c => out.push(c),
            }
        }
        None
    }

    /// The strings handed to `call`, after `before` other arguments.
    fn handed(text: &str, call: &str, before: usize) -> Vec<(String, usize)> {
        let mut found = Vec::new();
        for (i, _) in text.match_indices(call) {
            if text[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_') {
                continue;
            }
            let mut at = i + call.len();
            for _ in 0..before {
                at += text[at..].find(',').map_or(0, |n| n + 1);
            }
            at += text[at..].len() - text[at..].trim_start().len();
            found.extend(literal(text, at));
        }
        found
    }

    /// Roles in a window's tree, names that are the same in every language,
    /// and what only the log says.
    const NO_WORDS: [&str; 25] = [
        // (A name.)
        "Gmail",
        // (What the installer says.)
        "To show mail as it was made, Mailroom needs something that isn't on this computer: {}",
        "ListItem",
        "MenuItem",
        "ProgressBar",
        "SearchInput",
        "TextInput",
        "Sidebar",
        "Button",
        "Row",
        "Mso",
        "Vec::is_empty",
        "Page out",
        "Picture.png",
        "Mailroom",
        "Datebook",
        "Arial",
        "Georgia",
        "Tahoma",
        "Times New Roman",
        "Verdana",
        "Noto Sans",
        "Noto Sans Mono",
        "Mailroom's own file: {e}",
        "Datebook didn't take an answer ({done:?})",
    ];

    /// Words that Olo's catalogs have in another meaning.
    /// “Forward” is the arrow there, “Mute” is about sound, and “From” is when
    /// something begins. “Full” is a battery, “File” the menu, and “Mail”
    /// the name of a program.
    const OUR_MEANING: [&str; 25] = [
        "In:",
        "Full",
        "File",
        "Mail",
        "From:",
        "To:",
        "From {}",
        "Forward",
        "Answer",
        "From",
        "To",
        "To {}",
        "Move…",
        "Move",
        "Mute",
        "Unmute",
        "You",
        "you",
        "{} more",
        "Edit…",
        "Print",
        "{} and {} others",
        "{}, {}",
        "Forget",
        "Snooze",
    ];

    /// Every word a person reads, plain and counted, as the code has it.
    fn said() -> (Vec<String>, Vec<String>) {
        let (mut plain, mut counted, mut ones, mut loose) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut left = vec![std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"))];
        while let Some(path) = left.pop() {
            if path.is_dir() {
                left.extend(std::fs::read_dir(&path).unwrap().map(|f| f.unwrap().path()));
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            // (Only the tests at a file's end. A function for the tests alone
            // can stand anywhere, with a window's words below it.)
            let text = text.split("#[cfg(test)]\nmod ").next().unwrap();
            let code: String = text.lines().filter(|l| !l.trim_start().starts_with("//")).flat_map(|l| [l, "\n"]).collect();
            for (call, before) in [("w(", 0), ("say!(", 0), ("add(", 0)] {
                plain.extend(handed(&code, call, before).into_iter().map(|(s, _)| s));
            }
            // (The figure may be a sum with commas in it. What is wanted is
            // the second string after it. Olo's `style::count` draws one.)
            for (i, _) in code.match_indices("count(").filter(|(i, _)| code[..*i].ends_with([' ', '(', '\n', ':', '|', '!', '&']) && !["fn ", "style::"].iter().any(|s| code[..*i].ends_with(s))) {
                let next = |from: usize| code[from..].find('"').and_then(|n| literal(&code, from + n));
                let one = next(i);
                ones.extend(one.clone().map(|o| o.0));
                counted.extend(one.and_then(|(_, end)| next(end)).map(|(s, _)| s));
            }
            // (A word in a list is handed over by its name. Everything that
            // looks like one has to be known, or to be no word at all.)
            let quiet = ["cli.rs", "keys.rs"].iter().any(|n| path.ends_with(n));
            for (i, _) in code.match_indices('"').filter(|_| !quiet) {
                let Some((s, _)) = literal(&code, i) else { continue };
                let mut c = s.chars();
                if c.next().is_some_and(|c| c.is_ascii_uppercase())
                    && (c.next().is_some_and(|c| c.is_ascii_lowercase()) || s.starts_with("A ") || s.starts_with("I "))
                    && !s.contains("{}\n")
                    && !s.contains('"')
                {
                    loose.push(s);
                }
            }
        }
        // (`count` says these as they are when it is about one.)
        plain.extend(ones.iter().filter(|o| !o.contains('1')).cloned());
        plain.extend(loose.into_iter().filter(|s| !NO_WORDS.contains(&s.as_str()) && !ones.contains(s) && !counted.contains(s)));
        plain.sort();
        plain.dedup();
        counted.sort();
        counted.dedup();
        (plain, counted)
    }

    /// A word that is English in another language's window.
    #[test]
    fn every_word_is_in_every_language() {
        let (plain, counted) = said();
        assert!(plain.len() > 300 && counted.len() >= 30, "{} and {}: the search found too few", plain.len(), counted.len());
        let mut missing = Vec::new();
        for (code, text) in CATALOGS {
            let own = read(text);
            let olo = std::fs::read_to_string(format!("{}/../../data/words/{code}.txt", env!("CARGO_MANIFEST_DIR"))).expect("Olo's catalog");
            let olo = read(olo.leak());
            missing.extend(plain.iter().filter(|p| !own.contains_key(p.as_str()) && (OUR_MEANING.contains(&p.as_str()) || !olo.contains_key(p.as_str()))).map(|p| format!("{code}: {p}")));
            // (`count` looks in our own only.)
            missing.extend(counted.iter().filter(|p| !own.contains_key(p.as_str())).map(|p| format!("{code}, counted: {p}")));
        }
        assert!(missing.is_empty(), "{}", missing.join("\n"));
    }

    /// The app is called Mailroom in every language, with nothing added to
    /// the name. (Japanese, Korean and Chinese can leave out who does it.)
    #[test]
    fn the_name_of_the_app_is_never_translated() {
        let times = |s: &str| s.matches("Mailroom").count();
        for (code, text) in CATALOGS {
            for (english, forms) in read(text) {
                for f in forms.iter().filter(|_| times(english) > 0) {
                    let kept = times(f) >= times(english) || ["ja", "ko", "zh-Hans", "zh-Hant"].contains(&code);
                    let longer = f.split("Mailroom").skip(1).any(|after| after.starts_with(|c: char| c.is_alphabetic() && c < '\u{0900}'));
                    assert!(kept && !longer, "{code}: {f}");
                }
            }
        }
    }

    /// A sentence that loses the name in it, or has one form of a count
    /// too few.
    #[test]
    fn a_translation_keeps_its_parts() {
        let (_, all_counted) = said();
        for (code, text) in CATALOGS {
            for (english, forms) in read(text) {
                // (“Its pictures are held back” counts without a figure.)
                let counted = all_counted.iter().any(|c| c == english);
                assert!(counted || !english.contains("{n}"), "{code}: nothing counts {english}");
                for f in &forms {
                    let named = ["one: ", "few: ", "many: ", "other: "].iter().any(|n| f.starts_with(n));
                    assert_eq!(counted, named, "{code}: {english}");
                    // (A language with another order names the parts: {1} before {0}.)
                    let parts = english.matches("{}").count();
                    let named = (0..parts).filter(|n| f.contains(&format!("{{{n}}}"))).count();
                    assert!(if named > 0 { named == parts && !f.contains("{}") } else { f.matches("{}").count() == parts }, "{code}: {f}");
                    assert!(!f.contains(['"', '\u{2014}', '\u{2013}']), "{code}: {f}");
                }
                let want = match code {
                    "ja" | "ko" | "zh-Hans" | "zh-Hant" => 1,
                    "ru" => 3,
                    _ => 2,
                };
                assert_eq!(forms.len(), if counted { want } else { 1 }, "{code}: {english}");
            }
        }
    }
}
