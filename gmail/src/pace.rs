//! Gmail counts units: so many a minute for each account, and each kind of
//! request costs its own number. The filling keeps to less than is allowed,
//! so that what the person does always has room.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use olo_sync::Mutex;

/// What Google allows in a minute, and how much of that the filling takes.
const ALLOWED: u32 = 6000;
const FILLING: u32 = 4000;
/// What one step of the filling costs at most: 20 whole messages, or 50
/// headers.
const STEP: u32 = 1200;

pub struct Pace {
    allowed: u32,
    minute: Duration,
    spent: Mutex<VecDeque<(Instant, u32)>>,
}

impl Default for Pace {
    fn default() -> Pace {
        Pace::new(ALLOWED, Duration::from_secs(60))
    }
}

impl Pace {
    /// So many units in this time.
    pub fn new(allowed: u32, minute: Duration) -> Pace {
        Pace { allowed, minute, spent: Mutex::default() }
    }

    pub fn spend(&self, units: u32) {
        self.spent.lock().unwrap().push_back((Instant::now(), units));
    }

    /// What was spent in the last minute.
    pub fn spent(&self) -> u32 {
        let mut s = self.spent.lock().unwrap();
        while s.front().is_some_and(|f| f.0.elapsed() >= self.minute) {
            s.pop_front();
        }
        s.iter().map(|s| s.1).sum()
    }

    /// How long until the filling may take its next step.
    pub(crate) fn room(&self) -> Duration {
        let most = (u64::from(self.allowed) * u64::from(FILLING) / u64::from(ALLOWED)) as u32;
        let mut over = (self.spent() + STEP.min(most)).saturating_sub(most);
        if over == 0 {
            return Duration::ZERO;
        }
        // Until enough of the oldest is a minute ago.
        for (at, units) in self.spent.lock().unwrap().iter() {
            over = over.saturating_sub(*units);
            if over == 0 {
                return self.minute.saturating_sub(at.elapsed()).max(Duration::from_millis(1));
            }
        }
        self.minute
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filling_leaves_room() {
        let p = Pace::new(6000, Duration::from_millis(300));
        assert_eq!(p.room(), Duration::ZERO);
        p.spend(2800);
        assert_eq!(p.room(), Duration::ZERO);
        p.spend(20);
        assert!(!p.room().is_zero() && p.room() <= Duration::from_millis(300));
        std::thread::sleep(p.room() + Duration::from_millis(5));
        assert_eq!((p.room(), p.spent() < 2800), (Duration::ZERO, true));
    }
}
