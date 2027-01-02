//! Filling the copy: what a person wants to see first comes first, and the
//! rest follows at a pace that leaves room for their own work. It goes on
//! where it stopped.

use std::time::Duration;

use jiff::{ToSpan as _, Zoned};
use rusqlite::{TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::{
    model::Role,
    own::Settings,
    provider::{How, Page, Provider, Which},
    store::{Kept, Places, Result as Kept_, Store},
    sync::{Failure, LARGE},
};

/// How many messages are fetched in one step.
const HEADS: usize = 50;
const WHOLE: usize = 20;

/// Where the filling is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Plan {
    stage: usize,
    /// The next page of the step's IDs; empty when all are listed.
    page: Option<String>,
    /// How many were listed in it.
    #[serde(default)]
    listed: usize,
    /// The beginning of the period, in seconds. 0 is everything.
    since: i64,
    months: i64,
    files: bool,
}

/// What came of a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// There is more to do.
    More,
    /// And not before this long.
    Wait(Duration),
    Done,
}

/// How far it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    /// Messages that are here whole, and those that still come.
    pub here: i64,
    pub coming: i64,
    pub done: bool,
}

struct Stage {
    which: Which,
    how: How,
    /// Only so many of the newest.
    most: Option<usize>,
}

/// The steps: what is in each, or none after the last.
fn stage(n: usize, plan: &Plan, places: &Places, now: i64) -> Option<Stage> {
    let since = (plan.since > 0).then_some(plan.since);
    let role = |r| places.role(r).map(|p| p.1.id.clone());
    let month = Some(plan.since.max(now - 30 * 86400));
    let inbox = || Which { place: role(Role::Inbox), ..Which::default() };
    Some(match n {
        // Which ones are large. (Their IDs alone, for later.)
        0 => Stage { which: Which { larger: Some(LARGE), since, everywhere: true, ..Which::default() }, how: How::State, most: None },
        1 => Stage { which: inbox(), how: How::Head, most: Some(100) },
        INBOX => Stage { which: inbox(), how: How::Whole, most: Some(500) },
        MONTH => Stage { which: Which { since: month, ..Which::default() }, how: How::Whole, most: None },
        4 => Stage { which: Which { starred: true, ..Which::default() }, how: How::Whole, most: None },
        5 => Stage { which: Which { place: role(Role::Drafts), ..Which::default() }, how: How::Whole, most: None },
        6 => Stage { which: inbox(), how: How::Head, most: None },
        // (Their headers. Few people read them, and Gmail empties both.)
        7 => Stage { which: Which { place: role(Role::Spam), everywhere: true, ..Which::default() }, how: How::Head, most: None },
        8 => Stage { which: Which { place: role(Role::Trash), everywhere: true, ..Which::default() }, how: How::Head, most: None },
        PERIOD => Stage { which: Which { since, ..Which::default() }, how: How::Whole, most: None },
        _ => return None,
    })
}

/// The step after which the inbox is here, those after which a time is here
/// whole, and the last one.
const INBOX: usize = 2;
const MONTH: usize = 3;
const PERIOD: usize = 9;
const LAST: usize = 10;

impl Store {
    pub fn progress(&self) -> Kept_<Progress> {
        let plan = self.plan()?;
        let db = self.db.lock().unwrap();
        let coming = db.query_row("SELECT count(*) FROM wanted WHERE how>0", [], |r| r.get(0))?;
        let here = db.query_row("SELECT count(*) FROM bodies", [], |r| r.get(0))?;
        Ok(Progress { here, coming, done: plan.is_some_and(|p| p.stage >= LAST) && coming == 0 })
    }

    /// The inbox is here, so there is something to read. The rest follows.
    pub fn readable(&self) -> Kept_<bool> {
        Ok(self.plan()?.is_some_and(|p| p.stage > INBOX))
    }

    fn plan(&self) -> Kept_<Option<Plan>> {
        Ok(self.meta("fill")?.and_then(|p| serde_json::from_str(&p).ok()))
    }

    fn set_plan(&self, p: &Plan) -> Kept_<()> {
        self.set_meta("fill", serde_json::to_string(p).ok().as_deref())
    }

    /// Lets go of the text of mail from before `since`: here, and nowhere
    /// else. What has a star and drafts stay whole.
    fn trim(&self, since: i64, places: &Places) -> Kept_<()> {
        let drafts = places.role(Role::Drafts).map_or(0, |p| p.0);
        loop {
            let some: Vec<i64> = {
                let db = self.db.lock().unwrap();
                let mut s = db.prepare_cached(
                    "SELECT m.n FROM messages m JOIN bodies b ON b.n=m.n WHERE m.at<?1 AND m.flags & 2 = 0 AND NOT EXISTS(SELECT 1 FROM placed WHERE message=m.n AND place=?2) LIMIT 500",
                )?;
                s.query_map([since * 1000, drafts], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
            };
            if some.is_empty() {
                return Ok(());
            }
            self.write(|w| {
                for n in some {
                    let line = w.t.query_row(&format!("SELECT {} FROM messages m WHERE m.n=?1", crate::store::LINE), [n], crate::store::Line::read)?;
                    let all: Vec<String> = line.others.to.iter().chain(&line.others.cc).chain(&line.others.bcc).map(|a| format!("{} {}", a.name, a.email)).collect();
                    w.t.execute("DELETE FROM bodies WHERE n=?1", [n])?;
                    w.t.execute("UPDATE messages SET kept=0 WHERE n=?1", [n])?;
                    w.t.execute("DELETE FROM words WHERE rowid=?1", [n])?;
                    w.t.execute(
                        "INSERT INTO words(rowid, sender, others, subject, text, files) VALUES(?1, ?2, ?3, ?4, ?5, '')",
                        params![n, format!("{} {}", line.from.name, line.from.email), all.join("\n"), line.subject, line.first],
                    )?;
                }
                Ok(())
            })?;
        }
    }
}

/// The beginning of a period of so many months, in seconds.
pub fn begins(months: i64, now: &Zoned) -> i64 {
    if months == 0 {
        return 0;
    }
    now.checked_sub(months.months()).and_then(|z| z.start_of_day()).map_or(0, |z| z.timestamp().as_second())
}

/// One step: a page of IDs, or some messages. Nothing is asked for that is
/// here already.
pub fn step(store: &Store, api: &dyn Provider, set: &Settings, now: &Zoned) -> Result<Step, Failure> {
    let (since, seconds) = (begins(set.months, now), now.timestamp().as_second());
    if store.read_again()? {
        return Ok(Step::More);
    }
    let mut plan = match store.plan()? {
        Some(p) if (p.months, p.files) == (set.months, set.files) => p,
        old => {
            // Another period. A shorter one has less to fetch and some to let
            // go of; a longer one begins at its last step.
            if let Some(old) = &old {
                store.db.lock().unwrap().execute("DELETE FROM wanted", [])?;
                if since > 0 && (old.since == 0 || since > old.since) {
                    store.trim(since, &store.places()?)?;
                }
                if let Some(c) = store.complete_since()? {
                    store.set_meta("since", Some(&c.max(since).to_string()))?;
                }
            }
            let begun = old.as_ref().is_some_and(|p| p.stage >= PERIOD);
            let p = Plan { stage: if begun { PERIOD } else { 0 }, page: None, listed: 0, since, months: set.months, files: set.files };
            store.set_plan(&p)?;
            p
        }
    };
    if store.meta("cursor")?.is_none() {
        // A round has to come first.
        return Ok(Step::Wait(Duration::from_secs(1)));
    }
    let next: Vec<(String, i64)> = {
        let db = store.db.lock().unwrap();
        let mut s = db.prepare_cached("SELECT id, how FROM wanted ORDER BY position LIMIT ?1")?;
        s.query_map([HEADS as i64], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
    };
    let places = store.places()?;
    let this = stage(plan.stage, &plan, &places, seconds);
    // The IDs of a step all come before its messages. They cost next to
    // nothing, and then it can say how many follow.
    let listing = this.is_some() && plan.page.as_deref() != Some("");
    if next.is_empty() && !listing && this.is_none() {
        return Ok(Step::Done);
    }
    let wait = api.room();
    if !wait.is_zero() {
        return Ok(Step::Wait(wait));
    }
    if let (Some(s), true) = (&this, listing) {
        if s.which.place.is_none() && matches!(plan.stage, 1 | 2 | 5..=8) {
            // (It has no such place.)
            plan.page = Some(String::new());
            store.set_plan(&plan)?;
            return Ok(Step::More);
        }
        let page = api.list(&s.which, plan.page.as_deref())?;
        listed(store, &plan, s, &page)?;
        // (How many are on a page is up to the provider.)
        plan.listed += page.ids.len();
        plan.page = Some(page.next.filter(|_| s.most.is_none_or(|m| plan.listed < m)).unwrap_or_default());
        store.set_plan(&plan)?;
        return Ok(Step::More);
    }
    let Some((_, how)) = next.first() else {
        // All of this step is here.
        match plan.stage {
            MONTH => complete(store, plan.since.max(seconds - 30 * 86400))?,
            PERIOD => complete(store, plan.since)?,
            _ => {}
        }
        plan = Plan { stage: plan.stage + 1, page: None, listed: 0, ..plan };
        store.set_plan(&plan)?;
        return Ok(Step::More);
    };
    if let Some(wait) = store.taken_over()? {
        return Ok(Step::Wait(wait));
    }
    let fetch = |ids: &[String], how: How| {
        api.fetch(ids, how).inspect_err(|f| {
            if f.is_ours() {
                store.not_taken();
            }
        })
    };
    let some: Vec<String> = next.iter().take_while(|n| n.1 == *how).take(if *how == 0 { HEADS } else { WHOLE }).map(|n| n.0.clone()).collect();
    let mut oldest = i64::MAX;
    if *how == 0 {
        store.keep(&fetch(&some, How::Head)?)?;
    } else {
        let is_big = |id: &String| -> Kept_<bool> { Ok(store.db.lock().unwrap().prepare_cached("SELECT EXISTS(SELECT 1 FROM big WHERE id=?1)")?.query_row([id], |r| r.get(0))?) };
        let (mut big, mut small) = (Vec::new(), Vec::new());
        for id in &some {
            if is_big(id)? && !plan.files { big.push(id.clone()) } else { small.push(id.clone()) }
        }
        for (ids, how) in [(small, How::Whole), (big, How::Slim)] {
            if ids.is_empty() {
                continue;
            }
            let got = fetch(&ids, how)?;
            oldest = got.iter().filter_map(|g| if let crate::provider::Got::Here(m) = g { Some(m.at / 1000) } else { None }).fold(oldest, i64::min);
            store.keep(&got)?;
        }
    }
    {
        // (Whatever they answered: it isn't asked for again.)
        let db = store.db.lock().unwrap();
        for id in &some {
            db.execute("DELETE FROM wanted WHERE id=?1", [id])?;
        }
    }
    // The last step goes back in time, so all after its oldest is here.
    if plan.stage == PERIOD && oldest < i64::MAX && store.complete_since()?.is_some_and(|c| oldest < c) {
        complete(store, oldest)?;
    }
    Ok(Step::More)
}

fn complete(store: &Store, since: i64) -> Kept_<()> {
    let had = store.complete_since()?;
    if had.is_none_or(|h| since < h) {
        store.set_meta("since", Some(&since.to_string()))?;
    }
    Ok(())
}

fn listed(store: &Store, plan: &Plan, s: &Stage, page: &Page) -> Kept_<()> {
    let ids: Vec<String> = page.ids.iter().take(s.most.map_or(usize::MAX, |m| m.saturating_sub(plan.listed))).map(|i| i.0.clone()).collect();
    if plan.stage == 0 {
        let mut db = store.db.lock().unwrap();
        let t = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for id in &ids {
            t.execute("INSERT OR IGNORE INTO big VALUES(?1)", [id])?;
        }
        return Ok(t.commit()?);
    }
    let whole = s.how == How::Whole;
    let least = match (whole, plan.files) {
        (false, _) => Kept::Head,
        (true, false) => Kept::Slim,
        (true, true) => Kept::Whole,
    };
    let missing = store.missing(&ids, least)?;
    let mut db = store.db.lock().unwrap();
    let t = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut last: i64 = t.query_row("SELECT coalesce(max(position), 0) FROM wanted", [], |r| r.get(0))?;
    for id in &missing {
        last += 1;
        t.prepare_cached("INSERT INTO wanted VALUES(?1, ?2, ?3) ON CONFLICT DO NOTHING")?.execute(params![id, if whole { 2 } else { 0 }, last])?;
    }
    Ok(t.commit()?)
}
