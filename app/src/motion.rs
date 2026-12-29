//! What moves: rows that make room, and rows that go. It answers what the
//! person just did, and is over in a fifth of a second. What the sync
//! brings appears at once.
//!
//! A list is laid out as it will stand before anything moves, and the rows
//! that a click or a key finds are those of the moment. How far a movement
//! is follows from when it began. (Taken over from Tickbox.)

use std::{
    collections::{HashMap, HashSet},
    hash::Hash,
    ops::Range,
    rc::Rc,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use olo_kit::{Bounds, ContentMask, Painter, Pixels, px, style};
use olo_theme::Rgba;

/// Rows that make room, and a dropped task on its way to its place.
pub const SLIDE: Duration = Duration::from_millis(200);
/// An edit made here is in the windows well within this. What changes a
/// list later is somebody else's.
const HERE: Duration = Duration::from_millis(600);
/// In so many places at once a list can open and close. With more, rows go
/// every way and none can be followed.
const MOST: usize = 6;

static ON: AtomicBool = AtomicBool::new(true);

/// Whether anything moves (View ▸ Animations).
pub fn set(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// `MAILROOM_MOTION` makes every movement so many times slower, for a test
/// or a picture. With 0 nothing moves.
fn slower() -> f32 {
    static BY: OnceLock<f32> = OnceLock::new();
    *BY.get_or_init(|| std::env::var("MAILROOM_MOTION").ok().and_then(|n| n.parse().ok()).unwrap_or(1.0))
}

/// Olo's Reduce motion (Preferences ▸ Appearance), from v2026.12.29 on. The
/// kit keeps up with it, and draws the windows again when it changes.
fn reduced() -> bool {
    #[cfg(olo_reduces_motion)]
    return olo_kit::reduce_motion();
    #[cfg(not(olo_reduces_motion))]
    false
}

pub fn moves() -> bool {
    ON.load(Ordering::Relaxed) && !reduced() && slower() > 0.0
}

/// How far what began at `since` is, from 0 to 1.
pub fn progress(since: Instant, long: Duration) -> f32 {
    if moves() { (since.elapsed().as_secs_f32() / (long.as_secs_f32() * slower())).min(1.0) } else { 1.0 }
}

/// Fast at first, and slowing down to where it ends, as Olo's windows do.
pub fn eased(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

/// An edit made in this window a moment ago.
#[derive(Default)]
pub struct Here(Option<Instant>);

impl Here {
    pub fn now(&mut self) {
        self.0 = Some(Instant::now());
    }

    pub fn is(&self) -> bool {
        self.0.is_some_and(|at| at.elapsed() < HERE)
    }

    pub fn forget(&mut self) {
        self.0 = None;
    }
}

/// A row as it stands once nothing moves: which it is, how tall, and what
/// it is, to draw it while it goes.
pub struct Row<T> {
    pub key: u64,
    pub high: f32,
    pub what: T,
}

/// A row as it will stand.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct To {
    pub key: u64,
    pub high: f32,
    /// Somebody types in it: it has its new height at once.
    pub still: bool,
}

/// Rows that went, in the room they still have before row `before`.
pub struct Gone<T> {
    pub before: usize,
    pub rows: Vec<Row<T>>,
    high: f32,
}

/// The rows at one moment.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Placed {
    /// Where each begins, and last where they end.
    pub tops: Rc<[f32]>,
    /// How much of each shows.
    pub own: Vec<f32>,
    /// The room of each [`Gone`]: its top and its height.
    pub gone: Vec<(f32, f32)>,
}

/// A column of rows on its way from how it stood to how it will stand.
/// Rows that come are uncovered from their top, rows that go are covered
/// from their foot, and the others move over by as much. So no row ever
/// lies over another, and none is squeezed.
pub struct Slide<T> {
    since: Instant,
    rows: Vec<To>,
    /// Each row's height as this began.
    from: Vec<f32>,
    came: Vec<Range<usize>>,
    pub gone: Vec<Gone<T>>,
    /// How much of the column can be seen: a longer run of rows than that
    /// needn't take its time.
    seen: f32,
    scale: f32,
    /// How far it is, eased, and where that puts the rows.
    pub far: f32,
    pub at: Placed,
}

impl<T> Slide<T> {
    /// From the rows that stood there, some of them on their way (`way`),
    /// to those that will. None when nothing moves, or too much at once.
    pub fn on(way: Option<Slide<T>>, stood: Vec<Row<T>>, now: Vec<To>, seen: f32, scale: f32) -> Option<Slide<T>> {
        // (The same rows, one of them taller: they were on their way there
        // and still are.)
        let mut way = way.filter(|w| w.far < 1.0);
        if let Some(w) = way.as_mut().filter(|w| w.rows.iter().map(|r| r.key).eq(now.iter().map(|r| r.key))) {
            for (i, to) in now.iter().enumerate() {
                if !w.came(i) {
                    w.from[i] = if to.still { to.high } else { (w.at.own[i] - to.high * w.far) / (1.0 - w.far) };
                }
            }
            (w.rows, w.scale) = (now, scale);
            w.place();
            return way;
        }
        Slide::between(merged(way, stood), now, seen, scale)
    }

    fn between(was: Vec<(f32, Row<T>)>, now: Vec<To>, seen: f32, scale: f32) -> Option<Slide<T>> {
        let at: HashMap<u64, usize> = was.iter().enumerate().map(|(i, w)| (w.1.key, i)).collect();
        let old: Vec<Option<usize>> = now.iter().map(|n| at.get(&n.key).copied()).collect();
        let stays = longest(&old);
        // (Those that moved, counted by what moved together.)
        let moved = |i: usize| old[i].filter(|_| !stays[i]);
        let blocks = (0..now.len()).filter(|i| moved(*i).is_some_and(|o| *i == 0 || moved(*i - 1).is_none_or(|b| b + 1 != o))).count();
        if blocks > MOST {
            return None;
        }
        let mut came: Vec<Range<usize>> = Vec::new();
        let mut from = Vec::with_capacity(now.len());
        let mut to: Vec<Option<usize>> = vec![None; was.len()];
        for (i, n) in now.iter().enumerate() {
            if let Some(w) = old[i].filter(|_| stays[i]) {
                to[w] = Some(i);
                from.push(if n.still { n.high } else { was[w].0 });
                continue;
            }
            match came.last_mut() {
                Some(run) if run.end == i => run.end = i + 1,
                _ => came.push(i..i + 1),
            }
            from.push(0.0);
        }
        let (mut gone, mut before): (Vec<Gone<T>>, usize) = (Vec::new(), 0);
        for ((high, row), to) in was.into_iter().zip(to) {
            match to {
                Some(i) => before = i + 1,
                None => match gone.last_mut() {
                    Some(g) if g.before == before => {
                        g.high += high;
                        g.rows.push(row);
                    }
                    _ => gone.push(Gone { before, high, rows: vec![row] }),
                },
            }
        }
        for g in &mut gone {
            g.high = g.high.min(seen);
        }
        let still = came.is_empty() && gone.is_empty() && from.iter().zip(&now).all(|(a, b)| (a - b.high).abs() < 0.01);
        if still || came.len() + gone.len() > MOST {
            return None;
        }
        let mut s = Slide { since: Instant::now(), rows: now, from, came, gone, seen, scale, far: 0.0, at: Placed::default() };
        s.place();
        Some(s)
    }

    /// Goes on to where it is by now. False once it is over.
    pub fn step(&mut self) -> bool {
        let t = progress(self.since, SLIDE);
        self.far = eased(t);
        self.place();
        t < 1.0
    }

    /// Whether this row came, or moved here from elsewhere in the column.
    pub fn came(&self, row: usize) -> bool {
        self.came.iter().any(|r| r.contains(&row))
    }

    /// How a row stands: how much of it shows, and how strongly it is
    /// drawn. None when it is as it will be.
    pub fn stands(&self, row: usize) -> Option<(f32, f32)> {
        let (own, high) = (self.at.own[row], self.rows[row].high);
        let strong = if self.came(row) { self.far } else { 1.0 };
        let room = self.at.tops[row + 1] - self.at.tops[row];
        let whole = [own, room].iter().all(|h| (h - high).abs() < 0.5 / self.scale);
        (!whole || strong < 1.0).then_some((own, strong))
    }

    fn place(&mut self) {
        let e = self.far;
        // (A height on a whole device pixel, whatever stands above it.)
        let whole = |y: f32| (y * self.scale).round() / self.scale;
        let mut own: Vec<f32> = self.from.iter().zip(&self.rows).map(|(a, b)| a + (b.high - a) * e).collect();
        for run in &self.came {
            let all: f32 = self.rows[run.clone()].iter().map(|r| r.high).sum();
            let mut left = if e < 1.0 { all.min(self.seen) * e } else { all };
            for i in run.clone() {
                own[i] = left.clamp(0.0, self.rows[i].high);
                left -= self.rows[i].high;
            }
        }
        let mut tops = Vec::with_capacity(own.len() + 1);
        let (mut shown, mut rooms) = (Vec::with_capacity(own.len()), Vec::with_capacity(self.gone.len()));
        let mut y = 0.0;
        let mut gone = self.gone.iter().peekable();
        for i in 0..=own.len() {
            if let Some(g) = gone.next_if(|g| g.before == i) {
                let foot = y + g.high * (1.0 - e);
                rooms.push((whole(y), whole(foot) - whole(y)));
                y = foot;
            }
            tops.push(whole(y));
            if let Some(high) = own.get(i) {
                shown.push(whole(y + high) - whole(y));
                y += high;
            }
        }
        self.at = Placed { tops: tops.into(), own: shown, gone: rooms };
    }
}

/// The rows that stood there with those among them that were still going,
/// and how much of each showed.
fn merged<T>(way: Option<Slide<T>>, stood: Vec<Row<T>>) -> Vec<(f32, Row<T>)> {
    let Some(w) = way.filter(|w| w.rows.len() == stood.len()) else { return stood.into_iter().map(|r| (r.high, r)).collect() };
    let there: HashSet<u64> = stood.iter().map(|r| r.key).collect();
    let mut out = Vec::with_capacity(stood.len() + w.gone.len());
    let mut stood = stood.into_iter().zip(w.at.own);
    let mut rooms = w.at.gone.into_iter();
    let mut nth = 0;
    for g in w.gone {
        out.extend(stood.by_ref().take(g.before - nth).map(|(r, own)| (own, r)));
        nth = g.before;
        let mut left = rooms.next().map_or(0.0, |r| r.1);
        for mut r in g.rows {
            let own = left.clamp(0.0, r.high);
            left -= r.high;
            // (One that moved is there twice for a while.)
            if there.contains(&r.key) {
                r.key = key(("gone", r.key));
            }
            if own > 0.0 {
                out.push((own, r));
            }
        }
    }
    out.extend(stood.map(|(r, own)| (own, r)));
    out
}

/// Which rows stay where they are when others move: the longest run of
/// them that is in the order it was in.
fn longest(from: &[Option<usize>]) -> Vec<bool> {
    // (`ends[n]`: the row that ends the best run of n + 1 so far.)
    let mut ends: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = vec![None; from.len()];
    for (i, at) in from.iter().enumerate() {
        let Some(at) = at else { continue };
        let n = ends.partition_point(|e| from[*e] < Some(*at));
        before[i] = n.checked_sub(1).map(|n| ends[n]);
        if n == ends.len() {
            ends.push(i);
        } else {
            ends[n] = i;
        }
    }
    let mut stays = vec![false; from.len()];
    let mut at = ends.last().copied();
    while let Some(i) = at {
        stays[i] = true;
        at = before[i];
    }
    stays
}

/// Draws a row or a card that comes or goes: `shown` of its height, from
/// its top, and as strongly as `strong` on its `ground`.
pub fn partly(g: &mut Painter, b: Bounds<Pixels>, shown: f32, strong: f32, ground: Rgba, f: impl FnOnce(&mut Painter)) {
    let bounds = Bounds { origin: b.origin, size: olo_kit::size(b.size.width, px(shown)) };
    g.with_content_mask(Some(ContentMask { bounds }), |g| {
        f(g);
        // (The ground over it. Each piece drawn paler would show what is
        // under it: a circle's ring through its middle.)
        if strong < 1.0 {
            let mut over = style::c(ground);
            over.a = 1.0 - strong;
            style::fill_rect(g, bounds, over);
        }
    });
}

/// What names a row, whatever else about it changes.
pub fn key(of: impl Hash) -> u64 {
    style::key(of)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(s: &str) -> Vec<Row<char>> {
        s.chars().map(|c| Row { key: c as u64, high: 30.0, what: c }).collect()
    }

    fn to(s: &str) -> Vec<To> {
        s.chars().map(|c| To { key: c as u64, high: 30.0, still: false }).collect()
    }

    fn slide(was: &str, now: &str) -> Option<Slide<char>> {
        Slide::on(None, rows(was), to(now), 500.0, 2.0)
    }

    fn at(s: &mut Slide<char>, e: f32) -> Placed {
        s.far = e;
        s.place();
        s.at.clone()
    }

    /// A list that jumps as a movement begins or ends, or rows that lie
    /// over each other on the way.
    #[test]
    fn rows_leave_from_where_they_stood_and_never_overlap() {
        for (was, now) in [("abcd", "abd"), ("abcd", "bcd"), ("abcd", "abc"), ("abd", "abcd"), ("abcde", "aebcd"), ("abcde", "bcdea"), ("abc", "axyzc"), ("abcdef", "afx"), ("", "a"), ("a", "")] {
            let mut s = slide(was, now).unwrap();
            let n = now.len();
            // As it begins, a row that stays is where it was.
            let begins = at(&mut s, 0.0);
            for (i, c) in now.chars().enumerate().filter(|(i, _)| !s.came(*i)) {
                assert_eq!(begins.tops[i], 30.0 * was.find(c).unwrap() as f32, "{was} to {now}: {c} at the start");
            }
            assert_eq!(begins.tops[n], 30.0 * was.len() as f32, "{was} to {now}: the foot at the start");
            // At the end, each is where the list has it.
            let ends = at(&mut s, 1.0);
            assert!((0..=n).all(|i| ends.tops[i] == 30.0 * i as f32) && ends.own.iter().all(|h| *h == 30.0), "{was} to {now}: {ends:?}");
            assert!(ends.gone.iter().all(|g| g.1 == 0.0));
            // In between, no row begins before the one above it ends.
            for e in [0.1, 0.35, 0.5, 0.77, 0.9] {
                let p = at(&mut s, e);
                assert!((0..n).all(|i| p.own[i] >= 0.0 && p.tops[i] + p.own[i] <= p.tops[i + 1]), "{was} to {now} at {e}: {p:?}");
                for (g, (top, high)) in s.gone.iter().zip(&p.gone) {
                    assert!(top + high <= p.tops[g.before], "{was} to {now} at {e}: {p:?}");
                }
            }
        }
    }

    /// Every row moving because one did: only that one goes and comes.
    #[test]
    fn a_task_that_moves_is_the_only_one_that_does() {
        let s = slide("abcde", "acdbe").unwrap();
        let gone: Vec<char> = s.gone[0].rows.iter().map(|r| r.what).collect();
        assert_eq!(((0..5).filter(|i| s.came(*i)).collect::<Vec<_>>(), s.gone.len(), s.gone[0].before, gone), (vec![3], 1, 1, vec!['b']));
    }

    /// A second change while the first is on its way: the rows go on from
    /// where they are.
    #[test]
    fn a_change_on_the_way_goes_on_from_there() {
        let mut first = slide("abc", "ac").unwrap();
        at(&mut first, 0.5);
        // It is undone: the row comes back from as much as still showed.
        let mut back = Slide::on(Some(first), rows("ac"), to("abc"), 500.0, 2.0).unwrap();
        assert!(back.gone.is_empty() && back.came.is_empty());
        assert_eq!(*at(&mut back, 0.0).tops, [0.0, 30.0, 45.0, 75.0]);
        assert_eq!(*at(&mut back, 1.0).tops, [0.0, 30.0, 60.0, 90.0]);
        // A task that moved, and moves again before it is there.
        let mut first = slide("abcd", "acdb").unwrap();
        let mid = at(&mut first, 0.5);
        let mut next = Slide::on(Some(first), rows("acdb"), to("bacd"), 500.0, 2.0).unwrap();
        assert_eq!(at(&mut next, 0.0).tops[4], mid.tops[4]);
        assert_eq!(*at(&mut next, 1.0).tops, [0.0, 30.0, 60.0, 90.0, 120.0]);
    }

    /// The line for a new task empties a moment after its task came, and is
    /// lower then: nothing begins again, and nothing jumps.
    #[test]
    fn a_row_that_changes_on_the_way_stops_nothing() {
        let with = |now: &str, high: f32| -> Vec<To> { to(now).into_iter().map(|t| if t.key == 'e' as u64 { To { high, still: true, ..t } } else { t }).collect() };
        let mut stood = rows("abe");
        stood[2].high = 44.0;
        let mut s = Slide::on(None, stood, with("abxe", 44.0), 500.0, 2.0).unwrap();
        let mid = at(&mut s, 0.4);
        let s = Slide::on(Some(s), rows("abxe"), with("abxe", 30.0), 500.0, 2.0).unwrap();
        assert_eq!((s.far, &s.at.tops[..4], s.at.own[3]), (0.4, &mid.tops[..4], 30.0));
        assert!(s.came(2));
        // A row that got a second line meanwhile grows from where it is.
        let mut tall = with("abxe", 30.0);
        tall[0].high = 44.0;
        let s = Slide::on(Some(s), rows("abxe"), tall, 500.0, 2.0).unwrap();
        assert_eq!(s.at.own[0], 30.0);
    }

    /// A list sorted another way whirls about.
    #[test]
    fn a_list_in_another_order_only_changes() {
        assert!(slide("abcdefghijklmnop", "ponmlkjihgfedcba").is_none());
        assert!(slide("abc", "abc").is_none());
    }

    /// A section of a thousand tasks that folds takes no longer to clear
    /// the view than one of ten.
    #[test]
    fn a_long_run_moves_only_as_far_as_can_be_seen() {
        let was: Vec<Row<u64>> = (0..1002).map(|k| Row { key: k, high: 30.0, what: k }).collect();
        let now = [0, 1001].map(|key| To { key, high: 30.0, still: false });
        let s = Slide::on(None, was, now.into(), 500.0, 1.0).unwrap();
        assert_eq!(*s.at.tops, [0.0, 530.0, 560.0]);
    }
}
