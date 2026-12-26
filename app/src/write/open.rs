//! Which drafts are open in a window. One is open in one place only: with
//! two, each would write over what the other had.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use olo_sync::Mutex;

use crate::hub::{Told, hub};

type Raise = Arc<dyn Fn() + Send + Sync>;

static OPEN: Mutex<Vec<(i64, u64, Raise)>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);

/// While it lives, its window has the draft.
pub struct Claim(u64);

/// None: another window has it.
pub fn claim(n: i64) -> Option<Claim> {
    let me = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut all = OPEN.lock().unwrap();
    if all.iter().any(|o| o.0 == n) {
        return None;
    }
    all.push((n, me, Arc::new(|| {})));
    Some(Claim(me))
}

impl Claim {
    /// How its window comes to the front.
    pub fn raises(&self, raise: impl Fn() + Send + Sync + 'static) {
        let mut all = OPEN.lock().unwrap();
        let was = all.iter_mut().find(|o| o.1 == self.0).map(|o| std::mem::replace(&mut o.2, Arc::new(raise)));
        drop(all);
        drop(was);
    }

    /// The draft has another number now.
    pub fn moves(&self, n: i64) {
        if let Some(o) = OPEN.lock().unwrap().iter_mut().find(|o| o.1 == self.0) {
            o.0 = n;
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        // (What raises a window goes only after the lock is let go.)
        let gone = {
            let mut all = OPEN.lock().unwrap();
            let at = all.iter().position(|o| o.1 == self.0);
            at.map(|i| all.remove(i))
        };
        drop(gone);
        hub().say(Told::Drafts);
    }
}

pub fn is_open(n: i64) -> bool {
    OPEN.lock().unwrap().iter().any(|o| o.0 == n)
}

/// Brings the window that has it to the front.
pub fn raise(n: i64) -> bool {
    let raise = OPEN.lock().unwrap().iter().find(|o| o.0 == n).map(|o| o.2.clone());
    raise.map(|r| r()).is_some()
}
