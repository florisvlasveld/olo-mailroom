//! When the older mail waits, though there is some to fetch: while the
//! battery is low, and on a network that is paid for by the byte. The inbox
//! and new mail never wait.

use std::{
    sync::Once,
    time::{Duration, Instant},
};

use olo_sync::Mutex;

/// The battery is low below this, in percent.
const LOW: u32 = 20;
/// What was found is good for so long. (Every step of the filling asks.)
const GOOD: Duration = Duration::from_secs(30);
/// A battery that is charged and another network wake the filling. This is
/// for a network whose price became known late.
pub const LOOK_AGAIN: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Battery,
    Metered,
}

static FOUND: Mutex<Option<(Instant, Option<Why>)>> = Mutex::new(None);

/// Whether it waits now. Asks the system, so not on a window's thread.
/// `changed` is called when the power is another.
pub fn now(changed: fn()) -> Option<Why> {
    if let Some((at, why)) = *FOUND.lock().unwrap()
        && at.elapsed() < GOOD
    {
        return why;
    }
    let why = look();
    *FOUND.lock().unwrap() = Some((Instant::now(), why));
    if why == Some(Why::Battery) {
        static WATCH: Once = Once::new();
        WATCH.call_once(|| {
            olo_system::battery::watch_supply(move |_, _| {
                forget();
                changed();
            })
        });
    }
    why
}

/// What was found last, for a window.
pub fn known() -> Option<Why> {
    FOUND.lock().unwrap().and_then(|f| f.1)
}

/// Another network, or other power: the next one looks again.
pub fn forget() {
    if let Some(f) = &mut *FOUND.lock().unwrap() {
        f.0 = Instant::now().checked_sub(GOOD).unwrap_or(f.0);
    }
}

fn look() -> Option<Why> {
    // (A test can't empty the battery.)
    if mailroom_engine::account::standin()
        && let Ok(set) = std::env::var("MAILROOM_REST")
    {
        return match set.as_str() {
            "battery" => Some(Why::Battery),
            "metered" => Some(Why::Metered),
            _ => None,
        };
    }
    if olo_system::battery::battery().is_some_and(|b| b.percent < LOW && !b.plugged_in()) {
        return Some(Why::Battery);
    }
    olo_system::network::metered().unwrap_or(false).then_some(Why::Metered)
}
