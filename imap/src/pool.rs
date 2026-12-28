//! The connections of one account. Most servers allow few, and other
//! programs of the person's want some of those: at most three are ours.

use std::time::{Duration, Instant};

use mailroom_engine::provider::Fault;
use olo_sync::{Condvar, Mutex};

use crate::wire::{Door, Wire};

/// Asked before each new connection: a password can change.
pub type Doors = Box<dyn Fn() -> Result<Door, Fault> + Send + Sync>;

const MOST: usize = 3;
/// A connection that was quiet for so long may be gone without a word.
const QUIET: Duration = Duration::from_secs(10);
/// And one that nobody used for so long is let go of.
const OLD: Duration = Duration::from_secs(20 * 60);
/// So long somebody waits for one of the others to be free.
const PATIENCE: Duration = Duration::from_secs(200);

#[derive(Default)]
struct Held {
    free: Vec<Wire>,
    out: usize,
    /// Fewer, when the server refused one more.
    most: usize,
    network: u64,
}

pub struct Pool {
    doors: Doors,
    held: Mutex<Held>,
    back: Condvar,
}

/// Gives the place of a connection back, whatever happens to it.
struct Turn<'a> {
    pool: &'a Pool,
    wire: Option<Wire>,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut h = self.pool.held.lock().unwrap();
        h.out -= 1;
        if let Some(w) = self.wire.take().filter(|w| !w.broken && !std::thread::panicking()) {
            h.free.push(w);
        }
        drop(h);
        self.pool.back.notify_one();
    }
}

impl Pool {
    pub fn new(doors: Doors) -> Pool {
        olo_net::watch();
        Pool { doors, held: Mutex::new(Held { most: MOST, ..Held::default() }), back: Condvar::new() }
    }

    /// A connection to work with, one that has this folder open if there is
    /// one. The answer says whether it was used before.
    fn take(&self, folder: Option<&str>) -> Result<(Turn<'_>, bool), Fault> {
        let until = Instant::now() + PATIENCE;
        let mut h = self.held.lock().unwrap();
        loop {
            // (Those of another network lead nowhere.)
            let network = olo_net::generation();
            if h.network != network {
                h.network = network;
                h.free.clear();
                h.most = MOST;
            }
            h.free.retain(|w| w.used.elapsed() < OLD);
            if !h.free.is_empty() {
                let at = h.free.iter().position(|w| folder.is_some() && w.open.as_ref().map(|o| o.folder.as_str()) == folder).unwrap_or(h.free.len() - 1);
                let w = h.free.remove(at);
                h.out += 1;
                return Ok((Turn { pool: self, wire: Some(w) }, true));
            }
            if h.out < h.most {
                h.out += 1;
                break;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Fault::Unreachable("all connections are busy".into()));
            }
            h = self.back.wait_timeout(h, left).unwrap().0;
        }
        drop(h);
        let mut turn = Turn { pool: self, wire: None };
        match (self.doors)().and_then(|d| Wire::open(&d)) {
            Ok(w) => {
                turn.wire = Some(w);
                Ok((turn, false))
            }
            Err(f @ (Fault::Wait(_) | Fault::Server(_) | Fault::Unreachable(_))) => {
                // One too many for this server: those that it took have to do.
                let mut h = self.held.lock().unwrap();
                let others = h.out - 1 + h.free.len();
                if others == 0 {
                    return Err(f);
                }
                h.most = others;
                drop(h);
                drop(turn);
                self.take(folder)
            }
            Err(f) => Err(f),
        }
    }

    /// Lets go of the connections that nobody uses and that have one of these
    /// folders open: it goes away, or gets another name.
    pub fn leave(&self, folders: &[String]) {
        self.held.lock().unwrap().free.retain(|w| !w.open.as_ref().is_some_and(|o| folders.contains(&o.folder)));
    }

    /// Does something that only reads. When a connection turns out to be
    /// gone it is done once more, on a new one.
    pub fn read<T>(&self, folder: Option<&str>, f: impl Fn(&mut Wire) -> Result<T, Fault>) -> Result<T, Fault> {
        loop {
            let (mut turn, used) = self.take(folder)?;
            let Some(w) = turn.wire.as_mut() else { return Err(Fault::Unreachable("no connection".into())) };
            match f(w) {
                Err(Fault::Unreachable(_)) if used && w.broken => {}
                other => return other,
            }
        }
    }

    /// Does something that changes mail: once. A connection that was quiet is
    /// asked first whether it is still there.
    pub fn change<T>(&self, folder: Option<&str>, f: impl FnOnce(&mut Wire) -> Result<T, Fault>) -> Result<T, Fault> {
        loop {
            let (mut turn, used) = self.take(folder)?;
            let Some(w) = turn.wire.as_mut() else { return Err(Fault::Unreachable("no connection".into())) };
            if used && w.used.elapsed() > QUIET && w.noop().is_err() {
                w.broken = true;
                continue;
            }
            return f(w);
        }
    }
}
