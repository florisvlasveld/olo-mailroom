//! What comes back into the inbox by itself: a conversation that was snoozed,
//! and the person's own mail when nobody answered it. That something waits
//! is a label at the provider; until when is only here.
//!
//! Several programs of ours may do this at the same moment. Each step does
//! no harm when it is done twice, and only one of them gets to tell of it.

use jiff::{Timestamp, ToSpan as _, tz::TimeZone};

use crate::{
    model::{Role, flag},
    own::{Own, Time, Wait},
    provider::Mark,
    queue::{Done, Edit, Shown, Verb},
    store::{Result, Store},
};

/// What came back stands on top for so long, when the person leaves it in
/// the inbox. In seconds.
const LONG: i64 = 60 * 24 * 3600;
/// The hour at which "no answer" comes.
const MORNING: i8 = 8;

/// It was due and its mail isn't here yet: so many seconds until another
/// look.
const AGAIN: i64 = 300;

/// The times of a conversation, as they were before something was done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Was {
    pub thread: String,
    pub times: Vec<Time>,
}

/// What becomes of the times of a conversation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Then {
    /// What goes with what is done to it.
    #[default]
    Usual,
    /// Snoozed until then.
    Until(i64),
    /// Nobody waits for an answer any more, either.
    Stop,
}

fn was(own: &Own, store: &Store, on: &[Shown]) -> Result<Vec<Was>> {
    let all = own.times(&store.address)?;
    let mut out = Vec::new();
    for s in on {
        let Some(thread) = store.thread_id(s.thread)? else { continue };
        let times = all.iter().filter(|t| t.thread == thread).cloned().collect();
        out.push(Was { thread, times });
    }
    Ok(out)
}

/// Does something to conversations, and to when they come back: a snooze
/// ends with whatever else is done, and what came back is dealt with.
pub fn act(own: &Own, store: &Store, verb: &Verb, on: &[Shown], then: Then, now: i64) -> Result<(Done, Vec<Was>)> {
    let edits = store.edits(verb, on)?;
    let mut was = was(own, store, on)?;
    let done = if edits.is_empty() { Done::default() } else { store.act(&edits, now)? };
    let ends = |t: &Time| match verb {
        _ if then == Then::Stop => true,
        Verb::Done | Verb::Move { .. } | Verb::ToInbox | Verb::Aside | Verb::Snooze | Verb::Mute(true) => t.wait == Wait::Snooze || t.back,
        Verb::Trash | Verb::Spam => true,
        _ => false,
    };
    let mut keep = Vec::new();
    for w in &was {
        let mut times: Vec<Time> = w.times.iter().filter(|t| !ends(t)).cloned().collect();
        if let (Verb::Snooze, Then::Until(at)) = (verb, then) {
            times.push(Time { account: store.address.clone(), thread: w.thread.clone(), wait: Wait::Snooze, at, days: 0, message: String::new(), back: false });
        }
        let new = times != w.times;
        if new {
            own.put_times(&store.address, &w.thread, &times)?;
        }
        keep.push(new);
    }
    let mut keep = keep.into_iter();
    was.retain(|_| keep.next().unwrap_or(false));
    Ok((done, was))
}

/// Takes that back. What it gives does it again.
pub fn undo(own: &Own, store: &Store, done: &Done, was: &[Was], now: i64) -> Result<(Done, Vec<Was>)> {
    let all = own.times(&store.address)?;
    let again = was.iter().map(|w| Was { thread: w.thread.clone(), times: all.iter().filter(|t| t.thread == w.thread).cloned().collect() }).collect();
    // (The label first: a time without it is forgotten.)
    let done = if done.is_empty() { Done::default() } else { store.undo(done, now)? };
    for w in was {
        own.put_times(&store.address, &w.thread, &w.times)?;
    }
    Ok((done, again))
}

/// When a mail that is sent now comes back after so many days without an
/// answer: in the morning.
pub fn after_days(now: i64, days: i64, zone: &TimeZone) -> i64 {
    let z = Timestamp::from_second(now).unwrap_or_default().to_zoned(zone.clone());
    let day = z.date().checked_add(days.clamp(1, 365).days()).unwrap_or(z.date());
    day.at(MORNING, 0, 0, 0).to_zoned(zone.clone()).map_or(now + days * 86400, |z| z.timestamp().as_second())
}

/// Brings back what is due in this account, and forgets what nobody waits
/// for any more. True: something changed.
pub fn round(own: &Own, store: &Store, now: i64) -> Result<bool> {
    let mut changed = false;
    // (While the copy is being filled the first time, what isn't here says
    // nothing.)
    let whole = store.complete_since()?.is_some();
    for t in own.times(&store.address)? {
        // (A due one that can't be dealt with now isn't looked at all the
        // time.)
        let wait = || if t.back || t.at > now { Ok(()) } else { own.look_later(&t, now + AGAIN) };
        let Some(thread) = store.thread(&t.thread)? else {
            wait()?;
            continue;
        };
        let forget = || own.forget_time(&t.account, &t.thread, t.wait);
        if t.back && t.at + LONG < now {
            forget()?;
            changed = true;
            continue;
        }
        let places = store.places()?;
        match t.wait {
            Wait::Snooze if t.back => {}
            Wait::Snooze => {
                let waits = places.role(Role::Snoozed).is_some_and(|s| store.places_of(thread).is_ok_and(|p| p.contains(&s.0)));
                if !waits {
                    // The label was taken off, here or on a phone, or an
                    // answer came.
                    if whole {
                        forget()?;
                        changed = true;
                    } else {
                        wait()?;
                    }
                    continue;
                }
                if t.at <= now {
                    store.act(&store.edits(&Verb::Back, &[Shown { thread, upto: i64::MAX }])?, now)?;
                    changed |= own.came_back(&t)?;
                }
            }
            Wait::Answer => {
                let all = store.conversation(thread)?;
                let Some(sent) = all.iter().find(|l| l.id == t.message) else {
                    wait()?;
                    continue;
                };
                let hidden = |n: i64| [Role::Trash, Role::Spam].iter().filter_map(|r| places.role(*r)).any(|p| store.is_placed(n, p.0).unwrap_or(false));
                // (That somebody is away until Monday is no answer.)
                let answered = all.iter().any(|l| (l.at, l.n) > (sent.at, sent.n) && !l.is(flag::MINE | flag::DRAFT | flag::AUTO));
                if answered || hidden(sent.n) {
                    forget()?;
                    changed = true;
                } else if !t.back && t.at <= now {
                    let inbox = places.role(Role::Inbox).map(|p| p.1.id.clone()).into_iter().collect();
                    store.act(&[Edit { messages: vec![sent.n], mark: Mark { add: inbox, ..Mark::default() } }], now)?;
                    changed |= own.came_back(&t)?;
                }
            }
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_answer_comes_in_the_morning() {
        let zone = TimeZone::get("Europe/Amsterdam").unwrap();
        let at = |s: &str| s.parse::<jiff::Zoned>().unwrap().timestamp().as_second();
        assert_eq!(after_days(at("2027-01-13T23:40[Europe/Amsterdam]"), 4, &zone), at("2027-01-17T08:00[Europe/Amsterdam]"));
        // Over the night in which the clock goes forward.
        assert_eq!(after_days(at("2027-03-27T10:00[Europe/Amsterdam]"), 1, &zone), at("2027-03-28T08:00[Europe/Amsterdam]"));
    }
}
