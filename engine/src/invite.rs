//! Invitations: what is in the calendar part of a mail, and the answer to
//! it, which is a mail with a calendar part of its own (RFC 5546, 6047).

use jiff::{Timestamp, Zoned, tz::TimeZone};
pub use olo_calendar::event::{Answer, Status};
use olo_calendar::{
    event::{Event, Person, When, occurrences},
    ical::{self, Component, Line},
};

use crate::{
    clean,
    model::Address,
    post::{Answers, Draft, Piece},
};

/// What a calendar part is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// Someone asks whether you come.
    Asks,
    /// It is off.
    Cancels,
    /// Someone says whether they come.
    Answers,
    /// Only to know: nobody waits for an answer.
    Tells,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Invitation {
    pub method: Method,
    pub event: Event,
    /// Its lines, for the answer, and the zones that came with it.
    lines: Vec<Line>,
    zones: Vec<Component>,
}

/// An answer that went, for a calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// The address that was invited.
    pub me: String,
    pub uid: String,
    /// The one time of a series that it is about, as it was planned first: a
    /// moment with its distance from UTC, or a day. Empty: all of it.
    pub start: String,
    /// When the event begins (`Invitation::begins`).
    pub begins: i64,
    pub answer: Answer,
    /// Empty: nothing was added.
    pub note: String,
}

/// Longer than this isn't an invitation.
const LONGEST: usize = 512 << 10;

fn address(p: &Person) -> Address {
    Address::new(&crate::mail::line(&p.name), &crate::mail::line(&p.address))
}

impl Invitation {
    pub fn read(text: &str) -> Option<Invitation> {
        if text.len() > LONGEST {
            return None;
        }
        let all = ical::parse(text);
        let cal = all.iter().find(|c| c.name == "VCALENDAR")?;
        let method = match cal.text("METHOD").unwrap_or_default().to_ascii_uppercase().as_str() {
            "REQUEST" => Method::Asks,
            "CANCEL" => Method::Cancels,
            "REPLY" => Method::Answers,
            _ => Method::Tells,
        };
        // (With days that were changed by themselves, the series is first.)
        let events: Vec<&Component> = cal.children_named("VEVENT").collect();
        let c = events.iter().find(|c| c.get("RECURRENCE-ID").is_none()).or(events.first())?;
        let mut event = Event::read(c)?;
        for s in [&mut event.summary, &mut event.location] {
            *s = crate::mail::line(s);
        }
        let zones: Vec<Component> = cal.children_named("VTIMEZONE").cloned().collect();
        let occurrence = event.recurrence_id.as_mut().map(|id| (id, "RECURRENCE-ID"));
        for (at, name) in [(&mut event.start, "DTSTART"), (&mut event.end, "DTEND")].into_iter().chain(occurrence) {
            // (A zone that nobody else knows by its name has its rules in
            // the mail. An end without a line follows from the start.)
            let named = c.get(name).or_else(|| c.get("DTSTART")).and_then(|l| l.param("TZID"));
            if let When::Floating(t) = at
                && let Some(zone) = named.and_then(|id| zones.iter().find(|z| z.text("TZID").as_deref() == Some(id))).and_then(rules)
                && let Ok(z) = t.to_zoned(zone)
            {
                *at = When::Zoned(z);
            }
        }
        Some(Invitation { method, event, lines: c.lines.clone(), zones })
    }

    /// When it is, for someone in this zone. Of a series: the first time
    /// from now on, else the first of all.
    pub fn when(&self, now: &Zoned) -> (Zoned, Zoned) {
        let zone = now.time_zone();
        let first = (self.event.start.moment(zone), self.event.end.moment(zone));
        if !self.event.repeats || first.1 > *now {
            return first;
        }
        let far = now.checked_add(jiff::Span::new().years(2)).unwrap_or_else(|_| now.clone());
        occurrences(&self.event, &[], now, &far, zone).into_iter().next().map_or(first, |o| (o.start, o.end))
    }

    /// When it begins as the mail has it, in seconds. With the event's name
    /// this is what an answer was about: another day of a series has the
    /// same name, and so has the event after it was moved.
    pub fn begins(&self) -> i64 {
        self.event.start.moment(&TimeZone::UTC).timestamp().as_second()
    }

    pub fn all_day(&self) -> bool {
        self.event.all_day()
    }

    pub fn is_cancelled(&self) -> bool {
        self.method == Method::Cancels || self.event.status == Status::Cancelled
    }

    pub fn organizer(&self) -> Option<Address> {
        self.event.organizer.as_ref().map(address).filter(|a| a.email.contains('@'))
    }

    /// Which of these addresses was invited.
    pub fn invited(&self, mine: &[Address]) -> Option<(Address, Answer)> {
        let at = |a: &Address| self.event.attendees.iter().find(|p| p.address.eq_ignore_ascii_case(&a.email));
        mine.iter().find_map(|a| at(a).map(|p| (a.clone(), p.answer)))
    }

    /// Who is invited beside the person, and what they said.
    pub fn others(&self, mine: &[Address]) -> Vec<(Address, Answer)> {
        self.event.attendees.iter().map(|p| (address(p), p.answer)).filter(|(a, _)| !mine.iter().any(|m| m.email == a.email)).collect()
    }

    /// Someone's answer, when that is what it is.
    pub fn answer(&self) -> Option<(Address, Answer)> {
        (self.method == Method::Answers).then(|| self.event.attendees.first().map(|p| (address(p), p.answer))).flatten()
    }

    /// What the person's own calendar has to know, when this is an answer of
    /// theirs. The mail tells only who invited them.
    pub fn said(&self) -> Option<Said> {
        let (me, answer) = self.answer().filter(|(me, a)| me.email.contains('@') && *a != Answer::NotYet)?;
        let mut c = Component::new("VEVENT");
        c.lines = self.lines.clone();
        let at = |z: &Zoned| z.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string();
        let start = match &self.event.recurrence_id {
            None => String::new(),
            Some(When::Date(d)) => d.to_string(),
            Some(When::Zoned(z)) => at(z),
            Some(id) => at(&id.moment(&TimeZone::system())),
        };
        let uid = self.event.uid.clone();
        (!uid.trim().is_empty() && !uid.contains('\0')).then(|| Said { me: me.email, uid, start, begins: self.begins(), answer, note: c.text("COMMENT").unwrap_or_default().trim().replace('\0', "") })
    }

    /// It is there to be answered.
    pub fn can_answer(&self) -> bool {
        self.method == Method::Asks && !self.is_cancelled() && self.organizer().is_some()
    }

    /// It waits for an answer: it was asked, and it isn't over.
    pub fn asks(&self, now: &Zoned) -> bool {
        self.can_answer() && self.when(now).1 > *now
    }

    /// The answer as a calendar part. `me` is the address that was invited,
    /// so that the organizer's program knows whose it is.
    pub fn reply(&self, me: &Address, answer: Answer, note: &str, now: Timestamp) -> String {
        let mut e = Component::new("VEVENT");
        // (As they came: another zone's name or another way to write a time
        // would be another event to some programs.)
        for name in ["UID", "RECURRENCE-ID", "SEQUENCE", "ORGANIZER", "DTSTART", "DTEND", "DURATION", "SUMMARY"] {
            e.lines.extend(self.lines.iter().find(|l| l.name == name).cloned());
        }
        let was = self.lines.iter().find(|l| l.name == "ATTENDEE" && l.value.trim().rsplit(':').next().is_some_and(|a| a.eq_ignore_ascii_case(&me.email)));
        let mut line = Line::new("ATTENDEE", was.map_or_else(|| format!("mailto:{}", me.email), |l| l.value.clone())).with("PARTSTAT", answer.partstat());
        if !me.name.is_empty() {
            line = line.with("CN", me.name.as_str());
        }
        e.lines.push(line);
        e.lines.push(Line::new("DTSTAMP", now.strftime("%Y%m%dT%H%M%SZ").to_string()));
        if !note.trim().is_empty() {
            e.lines.push(Line::text("COMMENT", note.trim()));
        }
        let mut cal = Component::new("VCALENDAR");
        cal.lines = vec![Line::new("PRODID", "-//Mailroom//Mailroom for Olo//EN"), Line::new("VERSION", "2.0"), Line::new("CALSCALE", "GREGORIAN"), Line::new("METHOD", "REPLY")];
        // (The times are as they came, so their zones go along.)
        cal.children = self.zones.clone();
        cal.children.push(e);
        cal.write()
    }

    /// The same as a mail to the organizer, which says it in words too.
    /// None: there is nobody to answer.
    pub fn draft(&self, me: &Address, answer: Answer, note: &str, mail: Option<Answers>, now: &Zoned) -> Option<Draft> {
        let title = if self.event.summary.is_empty() { "your invitation" } else { &self.event.summary };
        let who = if me.name.is_empty() { &me.email } else { &me.name };
        let says = match answer {
            Answer::Yes => "is coming",
            Answer::Maybe => "may come",
            _ => "isn’t coming",
        };
        let (from, to) = self.when(now);
        let time = match self.all_day() {
            true => from.strftime("%A %-d %B %Y").to_string(),
            false => format!("{} to {}", from.strftime("%A %-d %B %Y, %H:%M"), to.strftime("%H:%M (%Z)")),
        };
        let note = note.trim();
        let mut text = format!("{who} {says}: {title}\n{time}");
        if !note.is_empty() {
            text = format!("{note}\n\n{text}");
        }
        let html = text.split("\n\n").map(|p| format!("<p>{}</p>", clean::escape(p).replace('\n', "<br>"))).collect();
        Some(Draft {
            from: me.clone(),
            to: vec![self.organizer()?],
            subject: format!("{}: {title}", word(answer)),
            text: Piece { html, text },
            answers: mail,
            calendar: self.reply(me, answer, note, now.timestamp()),
            ..Draft::default()
        })
    }

    /// Its zone, when that isn't the person's: a time is said in both.
    pub fn zone(&self, home: &TimeZone) -> Option<Zoned> {
        match &self.event.start {
            When::Zoned(z) if z.time_zone() != &TimeZone::UTC && z.offset() != z.with_time_zone(home.clone()).offset() => Some(z.clone()),
            _ => None,
        }
    }
}

/// A zone from the rules in a mail: one time all year, or two with a day on
/// which each begins.
fn rules(z: &Component) -> Option<TimeZone> {
    let latest = |name: &str| z.children.iter().filter(|c| c.name == name).max_by_key(|c| c.text("DTSTART").unwrap_or_default());
    let offset = |c: &Component| -> Option<i32> {
        let t = c.text("TZOFFSETTO")?;
        let (sign, digits) = t.trim().split_at_checked(1)?;
        let n = |r: std::ops::Range<usize>| digits.get(r).unwrap_or("0").parse::<i32>().ok();
        Some((n(0..2)? * 3600 + n(2..4)? * 60 + n(4..6).unwrap_or(0)) * if sign == "-" { -1 } else { 1 })
    };
    let standard = latest("STANDARD").or_else(|| latest("DAYLIGHT"))?;
    let fixed = || jiff::tz::Offset::from_seconds(offset(standard)?).ok().map(TimeZone::fixed);
    // (As POSIX has them: the sign is the other way around, and the last
    // Sunday is the fifth.)
    let part = |c: &Component| -> Option<(String, String)> {
        let o = -offset(c)?;
        let time = format!("<{}{:02}{:02}>{}{}:{:02}", if o > 0 { "-" } else { "+" }, o.abs() / 3600, o.abs() / 60 % 60, if o < 0 { "-" } else { "" }, o.abs() / 3600, o.abs() / 60 % 60);
        let rule = c.text("RRULE")?.to_ascii_uppercase();
        let of = |key: &str| rule.split(';').find_map(|p| p.strip_prefix(key)?.strip_prefix('='));
        let (week, day) = of("BYDAY")?.split_at_checked(of("BYDAY")?.len() - 2)?;
        let day = ["SU", "MO", "TU", "WE", "TH", "FR", "SA"].iter().position(|d| *d == day)?;
        let week = if week == "-1" { 5 } else { week.trim_start_matches('+').parse::<u8>().ok().filter(|w| (1..=4).contains(w))? };
        let at = olo_calendar::rrule::civil(&c.text("DTSTART")?)?;
        Some((time, format!("M{}.{week}.{day}/{}:{:02}", of("BYMONTH")?, at.hour(), at.minute())))
    };
    let both = || -> Option<TimeZone> {
        let ((s, winter), (d, summer)) = (part(standard)?, part(latest("DAYLIGHT")?)?);
        TimeZone::posix(&format!("{s}{d},{summer},{winter}")).ok()
    };
    both().or_else(fixed)
}

/// The word for an answer, as the subject of the mail begins.
pub fn word(a: Answer) -> &'static str {
    match a {
        Answer::Yes => "Accepted",
        Answer::Maybe => "Tentative",
        Answer::No => "Declined",
        Answer::NotYet => "No answer",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Zoned {
        "2027-01-12T09:30[Europe/Amsterdam]".parse().unwrap()
    }

    fn made(lines: &str, method: &str) -> Invitation {
        let t = format!("BEGIN:VCALENDAR\nVERSION:2.0\nMETHOD:{method}\n{lines}\nEND:VCALENDAR\n");
        Invitation::read(&t.replace('\n', "\r\n")).unwrap()
    }

    const FAIR: &str = "BEGIN:VEVENT\nUID:fair@x\nSEQUENCE:2\nSUMMARY:Plan the\u{202e} spring fair\nDTSTART:20270114T140000Z\nDURATION:PT1H\nLOCATION:Room 2\nORGANIZER;CN=Joost Bakker:mailto:Joost@fair.example\nATTENDEE;CN=\"Example, Sam\";RSVP=TRUE:MAILTO:Sam@harbour.example\nATTENDEE;PARTSTAT=ACCEPTED:mailto:mona@harbour.example\nEND:VEVENT";

    #[test]
    fn a_question_and_its_answer() {
        let i = made(FAIR, "REQUEST");
        let sam = Address::new("Sam Example", "sam@harbour.example");
        assert_eq!((i.event.summary.as_str(), i.method, i.asks(&now())), ("Plan the spring fair", Method::Asks, true));
        let (from, to) = i.when(&now());
        assert_eq!((from.strftime("%a %H:%M").to_string(), to.strftime("%H:%M").to_string()), ("Thu 15:00".into(), "16:00".into()));
        assert_eq!(i.organizer().unwrap().email, "joost@fair.example");
        assert_eq!(i.invited(std::slice::from_ref(&sam)), Some((sam.clone(), Answer::NotYet)));
        assert_eq!(i.invited(&[Address::new("", "info@harbour.example")]), None);
        assert_eq!(i.others(std::slice::from_ref(&sam)), [(Address::new("", "mona@harbour.example"), Answer::Yes)]);

        let r = i.reply(&sam, Answer::Maybe, "Perhaps later,\nif I can", now().timestamp());
        for has in ["METHOD:REPLY\r\n", "UID:fair@x\r\n", "SEQUENCE:2\r\n", "DTSTART:20270114T140000Z\r\n", "DTSTAMP:20270112T083000Z\r\n", "COMMENT:Perhaps later\\,\\nif I can\r\n"] {
            assert!(r.contains(has), "{has} in {r}");
        }
        assert!(!r.contains("mona") && !r.contains("LOCATION"), "{r}");
        // It reads as an answer of that person.
        let back = Invitation::read(&r).unwrap();
        assert_eq!(back.method, Method::Answers);
        assert_eq!(back.answer(), Some((sam, Answer::Maybe)));
    }

    /// What a calendar hears of an answer: whose, of what, and of which time.
    #[test]
    fn what_was_said() {
        let sam = Address::new("Sam Example", "sam@harbour.example");
        let said = |lines: &str, a, note: &str| Invitation::read(&made(lines, "REQUEST").reply(&sam, a, note, now().timestamp())).unwrap().said().unwrap();
        let begins = "2027-01-14T15:00:00+01:00".parse::<Timestamp>().unwrap().as_second();
        let all = Said { me: sam.email.clone(), uid: "fair@x".into(), start: String::new(), begins, answer: Answer::Maybe, note: "Late,\nif I can".into() };
        assert_eq!(said(FAIR, Answer::Maybe, " Late,\nif I can "), all);
        // One day of a series, whatever way its time is written.
        let one = |id: &str| said(&FAIR.replace("SEQUENCE:2", id), Answer::No, "");
        assert_eq!((one("RECURRENCE-ID:20270114T140000Z").start.as_str(), one("RECURRENCE-ID:20270114T140000Z").note.as_str()), ("2027-01-14T14:00:00+00:00", ""));
        assert_eq!(one("RECURRENCE-ID;TZID=W. Europe Standard Time:20270714T150000").start, "2027-07-14T15:00:00+02:00");
        assert_eq!(one("RECURRENCE-ID;VALUE=DATE:20270114").start, "2027-01-14");
        let flat = "BEGIN:VTIMEZONE\nTZID:Flat\nBEGIN:STANDARD\nDTSTART:16010101T000000\nTZOFFSETFROM:+0530\nTZOFFSETTO:+0530\nEND:STANDARD\nEND:VTIMEZONE\n";
        assert_eq!(said(&format!("{flat}{}", FAIR.replace("SEQUENCE:2", "RECURRENCE-ID;TZID=Flat:20270114T193000")), Answer::Yes, "").start, "2027-01-14T19:30:00+05:30");
        // The question itself says nothing, and neither does another's answer
        // without words.
        assert_eq!(made(FAIR, "REQUEST").said(), None);
        assert_eq!(made(&FAIR.replace("RSVP=TRUE", "PARTSTAT=NEEDS-ACTION"), "REPLY").said(), None);
    }

    #[test]
    fn what_asks_nothing() {
        assert!(!made(FAIR, "CANCEL").asks(&now()) && made(FAIR, "CANCEL").is_cancelled());
        assert!(!made(&FAIR.replace("20270114", "20270111"), "REQUEST").asks(&now()));
        assert!(!made(FAIR, "PUBLISH").asks(&now()));
        assert_eq!(Invitation::read("BEGIN:VCALENDAR\nEND:VCALENDAR"), None);
        assert_eq!(Invitation::read("hello"), None);
    }

    #[test]
    fn a_series_is_shown_at_its_next_time() {
        let i = made("BEGIN:VEVENT\nUID:w\nDTSTART;TZID=Europe/Amsterdam:20260105T100000\nDTEND;TZID=Europe/Amsterdam:20260105T103000\nRRULE:FREQ=WEEKLY\nEND:VEVENT", "REQUEST");
        assert_eq!(i.when(&now()).0.strftime("%F %H:%M").to_string(), "2027-01-18 10:00");
    }

    /// Outlook's own names, and rules that are only in the mail.
    #[test]
    fn zones() {
        let at = |lines: &str| made(lines, "REQUEST").when(&now()).0.strftime("%H:%M").to_string();
        let event = |zone: &str, day: &str| format!("BEGIN:VEVENT\nUID:z\nDTSTART;TZID={zone}:{day}T150000\nDTEND;TZID={zone}:{day}T160000\nEND:VEVENT");
        assert_eq!(at(&event("W. Europe Standard Time", "20270114")), "15:00");
        assert_eq!(at(&event("Eastern Standard Time", "20270114")), "21:00");
        let own = "BEGIN:VTIMEZONE\nTZID:Our Office\nBEGIN:STANDARD\nDTSTART:16010101T030000\nTZOFFSETFROM:-0400\nTZOFFSETTO:-0500\nRRULE:FREQ=YEARLY;BYDAY=1SU;BYMONTH=11\nEND:STANDARD\nBEGIN:DAYLIGHT\nDTSTART:16010101T020000\nTZOFFSETFROM:-0500\nTZOFFSETTO:-0400\nRRULE:FREQ=YEARLY;BYDAY=2SU;BYMONTH=3\nEND:DAYLIGHT\nEND:VTIMEZONE\n";
        assert_eq!(at(&format!("{own}{}", event("Our Office", "20270114"))), "21:00");
        // (On 20 March they have changed their clocks, and Amsterdam hasn't.)
        assert_eq!(at(&format!("{own}{}", event("Our Office", "20270320"))), "20:00");
        let flat = "BEGIN:VTIMEZONE\nTZID:Flat\nBEGIN:STANDARD\nDTSTART:16010101T000000\nTZOFFSETFROM:+0530\nTZOFFSETTO:+0530\nEND:STANDARD\nEND:VTIMEZONE\n";
        assert_eq!(at(&format!("{flat}{}", event("Flat", "20270114"))), "10:30");
        // Its zone goes along with the answer.
        let i = made(&format!("{flat}{}", event("Flat", "20270114")), "REQUEST");
        assert!(i.reply(&Address::new("", "a@b.example"), Answer::Yes, "", now().timestamp()).contains("TZID:Flat"));
        assert_eq!(i.zone(now().time_zone()).unwrap().strftime("%H:%M").to_string(), "15:00");
    }
}
