//! What time it is. `MAILROOM_NOW` sets another start for a test or a
//! picture, and the clock goes on from there.

use std::{sync::OnceLock, time::Instant};

use jiff::{Timestamp, Zoned, tz::TimeZone};

static FROM: OnceLock<Option<(Zoned, Instant)>> = OnceLock::new();

/// The same for the tests of one program: before anyone asks for the time.
pub fn set(now: &Zoned) {
    let _ = FROM.set(Some((now.clone(), Instant::now())));
}

/// Now, in this computer's zone (or the one `MAILROOM_NOW` names).
pub fn now() -> Zoned {
    let set = FROM.get_or_init(|| Some((std::env::var("MAILROOM_NOW").ok()?.parse().ok()?, Instant::now())));
    match set {
        Some((z, at)) => z.saturating_add(jiff::Span::new().seconds(at.elapsed().as_secs() as i64)),
        None => Timestamp::now().to_zoned(TimeZone::system()),
    }
}

/// The same in seconds since 1970.
pub fn seconds() -> i64 {
    now().timestamp().as_second()
}
