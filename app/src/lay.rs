//! What a list shows, line by line: the three lists, and what a search
//! found. It is worked out from the spine of a place (which conversations,
//! when, which kind), away from the window. The words of a row are read
//! only for the rows in view.

use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
};

use jiff::Zoned;
use mailroom_engine::{
    doubt,
    list::{Entry, Row},
    model::{Address, Group, flag},
    own::{Choices, Time, Wait},
    search::Query,
    store::{Store, Trouble},
    sync::{FOUND, search_here},
};

use crate::{
    at::{At, Mailbox},
    hub::{Book, Desk},
    invite,
    settings::List,
    words,
};

/// A conversation, whichever account it is in.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Id {
    pub account: Arc<str>,
    pub thread: i64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Item {
    /// Which of [`Laid::accounts`].
    pub account: u16,
    pub e: Entry,
}

/// What a row of mail stands under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Under {
    Day,
    /// In the yellow box; the last one closes it.
    Priority {
        last: bool,
    },
    /// In a kind that was opened in its place.
    Kind(Group),
    Card(Group),
    /// What the provider found.
    There,
    /// Someone who wrote for the first time: which of [`Laid::strangers`].
    New(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    /// A day, and how many rows until the next heading.
    Day(String),
    Priority(usize),
    Mail(u32, Under),
    /// All mail of a kind in one line, open or not.
    Kind(Group, bool),
    /// The heading of a card, and how many aren't read.
    Card(Group, usize),
    /// So many more of a kind.
    More(Group, usize),
    /// What was read, and whether it shows.
    Seen(usize, bool),
    /// Search: what this computer has, complete since then (in seconds).
    Here(Option<i64>),
    /// Search: what the provider found.
    There,
    /// Something in words, such as that nothing was found.
    Note(String),
    /// The provider has more.
    MoreThere,
    /// So many people wrote for the first time, and wait behind this line.
    New(usize),
    /// What becomes of them.
    About,
}

/// How far the provider is with a question.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Looking {
    #[default]
    No,
    Yes,
    Done,
    Offline,
    /// Why not, in words.
    Failed(String),
}

/// What the provider found: conversations that this computer didn't.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Away {
    pub state: Looking,
    /// In the order they came, by account.
    pub found: Vec<(Arc<str>, Vec<i64>)>,
    /// Where the next page begins, for each account that has one.
    pub next: Vec<(Arc<str>, String)>,
}

/// What is asked of the list.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub at: At,
    pub list: List,
    /// This kind has the page to itself.
    pub only: Option<Group>,
    /// Kinds that are open in their place, and those that show in full.
    pub open: Vec<Group>,
    pub all: Vec<Group>,
    pub seen: bool,
    /// In Unread Cards this one keeps its place although it was read.
    pub stay: Option<Id>,
    /// The letter that is being written beside the list.
    pub letter: Option<i64>,
    /// Kinds that stand among people's mail.
    pub full: Vec<Group>,
    pub invitations: bool,
    pub under_today: bool,
    /// So many of Priority show at first. 0: all.
    pub first: usize,
    pub now: Zoned,
    pub away: Away,
    /// The line at the top of the window: the words of those after it come
    /// with the answer.
    pub from: usize,
}

/// A list, laid out.
#[derive(Debug, Clone, Default)]
pub struct Laid {
    pub at: At,
    pub list: Option<List>,
    pub only: Option<Group>,
    pub accounts: Vec<Arc<str>>,
    /// The number of the place in the copy of each.
    pub places: Vec<i64>,
    pub items: Vec<Item>,
    pub lines: Vec<Line>,
    /// Of each kind: how many there are, and how many aren't read.
    pub kinds: HashMap<Group, (usize, usize)>,
    pub senders: HashMap<Group, Vec<(Address, usize)>>,
    /// Who wrote for the first time, with how many conversations.
    pub strangers: Vec<(Address, usize)>,
    /// Those of them with the name of somebody who has another address.
    pub others: Vec<bool>,
    /// The words of the first rows.
    pub rows: Vec<(Id, Arc<Row>)>,
    /// What waits, or came back by itself. Without a time it was snoozed by
    /// another program.
    pub back: HashMap<(u16, i64), Option<Time>>,
    /// The conversation that the letter beside the list belongs to by now.
    pub letter: Option<Id>,
    pub trouble: Option<Trouble>,
}

/// So many of an opened kind before Show All.
const OPENED: usize = 25;
/// The same in a card.
const CARD: usize = 3;
const CARD_OF_PEOPLE: usize = 8;
/// So many rows' words come at once.
pub const WORDS: usize = 60;

impl Laid {
    pub fn id(&self, item: usize) -> Id {
        let i = self.items[item];
        Id { account: self.accounts[i.account as usize].clone(), thread: i.e.thread }
    }

    /// The conversation on a line.
    pub fn mail(&self, line: usize) -> Option<(usize, Under)> {
        match self.lines.get(line)? {
            Line::Mail(i, u) => Some((*i as usize, *u)),
            _ => None,
        }
    }

    pub fn id_at(&self, line: usize) -> Option<Id> {
        self.mail(line).map(|(i, _)| self.id(i))
    }

    pub fn line_of(&self, id: &Id) -> Option<usize> {
        let account = self.accounts.iter().position(|a| *a == id.account)? as u16;
        self.lines.iter().position(|l| matches!(l, Line::Mail(i, _) if { let i = self.items[*i as usize]; i.e.thread == id.thread && i.account == account }))
    }

    pub fn item_of(&self, id: &Id) -> Option<&Item> {
        let account = self.accounts.iter().position(|a| *a == id.account)? as u16;
        self.items.iter().find(|i| i.e.thread == id.thread && i.account == account)
    }

    /// The rows of mail under a heading.
    pub fn under(&self, heading: usize) -> Vec<usize> {
        let ends = |l: &Line| matches!(l, Line::Day(_) | Line::Card(..) | Line::Seen(..) | Line::Here(_) | Line::There);
        self.lines[heading + 1..].iter().take_while(|l| !ends(l)).filter_map(|l| if let Line::Mail(i, Under::Day | Under::Card(_)) = l { Some(*i as usize) } else { None }).collect()
    }

    /// Every conversation of a kind.
    pub fn of(&self, g: Group) -> Vec<usize> {
        (0..self.items.len()).filter(|i| self.items[*i].e.group == g).collect()
    }
}

/// Lays out a place that isn't a search, from what each account has there,
/// the newest first.
pub fn lay(sets: Vec<(Arc<str>, i64, Vec<Entry>)>, ask: &Ask) -> Laid {
    let mut out = Laid { at: ask.at.clone(), list: Some(ask.list), only: ask.only, ..Laid::default() };
    let several = sets.len() > 1;
    for (n, (account, place, entries)) in sets.into_iter().enumerate() {
        out.accounts.push(account);
        out.places.push(place);
        out.items.extend(entries.into_iter().map(|mut e| {
            if e.group == Group::Invitations && !ask.invitations {
                e.group = Group::People;
            }
            Item { account: n as u16, e }
        }));
    }
    if several {
        out.items.sort_by_key(|i| std::cmp::Reverse(i.e.at));
    }
    for i in &out.items {
        let k = out.kinds.entry(i.e.group).or_default();
        k.0 += 1;
        k.1 += usize::from(i.e.is(flag::UNREAD));
    }
    match ask.list {
        _ if ask.only.is_some() => simple(&mut out, ask),
        List::Simple => simple(&mut out, ask),
        List::Focused => focused(&mut out, ask),
        List::Cards => cards(&mut out, ask),
    }
    out
}

/// Puts headings between lines that are in order of their time.
struct Days<'a> {
    now: &'a Zoned,
    begins: i64,
}

impl Days<'_> {
    fn before(&mut self, at: i64, lines: &mut Vec<Line>) {
        if at < self.begins {
            let (said, begins) = words::period(at, self.now);
            self.begins = begins;
            lines.push(Line::Day(said));
        }
    }
}

fn simple(out: &mut Laid, ask: &Ask) {
    let mut days = Days { now: &ask.now, begins: i64::MAX };
    for (n, i) in out.items.iter().enumerate().filter(|(_, i)| ask.only.is_none_or(|g| g == i.e.group)) {
        days.before(i.e.at, &mut out.lines);
        out.lines.push(Line::Mail(n as u32, Under::Day));
    }
}

/// The rows of a kind that was opened.
fn opened(items: &[Item], g: Group, ask: &Ask, lines: &mut Vec<Line>) {
    let of = items.iter().enumerate().filter(|(_, i)| i.e.group == g);
    let count = of.clone().count();
    let shows = if ask.all.contains(&g) || count <= OPENED + 3 { count } else { OPENED };
    lines.extend(of.take(shows).map(|(n, _)| Line::Mail(n as u32, Under::Kind(g))));
    if shows < count {
        lines.push(Line::More(g, count));
    }
}

/// The kinds that can be one line.
pub fn can_fold(g: Group) -> bool {
    matches!(g, Group::Invitations | Group::Notifications | Group::Newsletters)
}

/// The kinds that are one line.
fn folds(g: Group, ask: &Ask) -> bool {
    can_fold(g) && !ask.full.contains(&g)
}

fn priority(out: &mut Laid, ask: &Ask) {
    let first: Vec<u32> = (0..out.items.len()).filter(|n| out.items[*n].e.group == Group::Priority).map(|n| n as u32).collect();
    if first.is_empty() {
        return;
    }
    let all = first.len();
    out.lines.push(Line::Priority(all));
    let shows = if ask.first == 0 || ask.all.contains(&Group::Priority) { all } else { ask.first.min(all) };
    out.lines.extend(first.into_iter().take(shows).enumerate().map(|(i, n)| Line::Mail(n, Under::Priority { last: i + 1 == all })));
    if shows < all {
        // (It closes the box in place of the last.)
        out.lines.push(Line::More(Group::Priority, all));
    }
}

fn focused(out: &mut Laid, ask: &Ask) {
    priority(out, ask);
    let mut days = Days { now: &ask.now, begins: i64::MAX };
    let mut done: Vec<Group> = Vec::new();
    let mut lines = std::mem::take(&mut out.lines);
    if ask.under_today {
        for g in Group::ALL.into_iter().filter(|g| folds(*g, ask) && out.kinds.contains_key(g)) {
            if done.is_empty() {
                days.before(ask.now.timestamp().as_millisecond(), &mut lines);
            }
            lines.push(Line::Kind(g, ask.open.contains(&g)));
            if ask.open.contains(&g) {
                opened(&out.items, g, ask, &mut lines);
            }
            done.push(g);
        }
    }
    for (n, i) in out.items.iter().enumerate() {
        let g = i.e.group;
        if g == Group::Priority {
            continue;
        }
        if !folds(g, ask) {
            days.before(i.e.at, &mut lines);
            lines.push(Line::Mail(n as u32, Under::Day));
        } else if !done.contains(&g) {
            // (The newest of its kind: the line stands on that day.)
            done.push(g);
            days.before(i.e.at, &mut lines);
            let open = ask.open.contains(&g);
            lines.push(Line::Kind(g, open));
            if open {
                opened(&out.items, g, ask, &mut lines);
            }
        }
    }
    out.lines = lines;
}

fn cards(out: &mut Laid, ask: &Ask) {
    priority(out, ask);
    let stays = |i: &Item| ask.stay.as_ref().is_some_and(|s| s.thread == i.e.thread && s.account == out.accounts[i.account as usize]);
    let mut lines = std::mem::take(&mut out.lines);
    let fresh = |i: &Item| i.e.is(flag::UNREAD) || stays(i);
    for g in Group::ALL.into_iter().filter(|g| *g != Group::Priority) {
        let of: Vec<u32> = out.items.iter().enumerate().filter(|(_, i)| i.e.group == g && fresh(i)).map(|(n, _)| n as u32).collect();
        if of.is_empty() {
            continue;
        }
        lines.push(Line::Card(g, out.kinds.get(&g).map_or(0, |k| k.1)));
        let few = if g == Group::People { CARD_OF_PEOPLE } else { CARD };
        let shows = if ask.all.contains(&g) || of.len() <= few + 1 { of.len() } else { few };
        lines.extend(of.iter().take(shows).map(|n| Line::Mail(*n, Under::Card(g))));
        if shows < of.len() {
            lines.push(Line::More(g, of.len()));
        }
    }
    let seen: Vec<usize> = out.items.iter().enumerate().filter(|(_, i)| i.e.group != Group::Priority && !fresh(i)).map(|(n, _)| n).collect();
    if !seen.is_empty() {
        lines.push(Line::Seen(seen.len(), ask.seen));
        if ask.seen {
            let mut days = Days { now: &ask.now, begins: i64::MAX };
            for n in seen {
                days.before(out.items[n].e.at, &mut lines);
                lines.push(Line::Mail(n as u32, Under::Day));
            }
        }
    }
    out.lines = lines;
}

/// What a search found here, and what the provider found after it.
fn searched(desk: &Desk, book: &Book, text: &str, ask: &Ask) -> Result<Laid, Trouble> {
    let q = Query::read(text, &ask.now);
    let mut out = Laid { at: ask.at.clone(), list: Some(List::Simple), ..Laid::default() };
    let mut there: Vec<Item> = Vec::new();
    let mut since: Option<i64> = None;
    for (n, place) in ask.at.places(book) {
        let a = &book.accounts[n];
        let Some(store) = desk.store(&a.address) else { continue };
        let account: Arc<str> = a.address.as_str().into();
        let index = out.accounts.len() as u16;
        since = since.max(a.since);
        // (Mail from before the time that is here whole was found or read once.
        // It stands with the older.)
        let (here, older) = search_here(store, &q)?;
        let known: BTreeSet<i64> = here.iter().chain(&older).map(|e| e.thread).collect();
        out.items.extend(here.into_iter().map(|e| Item { account: index, e }));
        there.extend(older.into_iter().map(|e| Item { account: index, e }));
        if let Some((_, threads)) = ask.away.found.iter().find(|f| f.0 == account) {
            let new: Vec<i64> = threads.iter().copied().filter(|t| !known.contains(t)).collect();
            for r in store.rows(place, &new)? {
                let e = Entry { thread: r.shown.thread, at: r.at, group: r.group, flags: r.flags as u16 };
                there.push(Item { account: index, e });
            }
        }
        out.accounts.push(account);
        out.places.push(place);
    }
    out.items.sort_by_key(|i| std::cmp::Reverse(i.e.at));
    out.items.truncate(FOUND);
    there.sort_by_key(|i| std::cmp::Reverse(i.e.at));
    if q.is_empty() {
        return Ok(out);
    }
    let here = out.items.len();
    out.lines.push(Line::Here(since));
    out.lines.extend((0..here).map(|n| Line::Mail(n as u32, Under::Day)));
    if here == 0 {
        out.lines.push(Line::Note(words::w("Nothing on this computer.").into()));
    }
    out.lines.push(Line::There);
    out.lines.extend((here..here + there.len()).map(|n| Line::Mail(n as u32, Under::There)));
    let none = there.is_empty();
    out.items.extend(there);
    match &ask.away.state {
        Looking::No | Looking::Yes => {}
        Looking::Offline => out.lines.push(Line::Note(words::w("Older mail can’t be searched while you’re offline.").into())),
        Looking::Failed(why) => out.lines.push(Line::Note(why.clone())),
        Looking::Done if none && ask.away.next.is_empty() => out.lines.push(Line::Note(words::w("Nothing more at Gmail.").into())),
        Looking::Done => {}
    }
    if !ask.away.next.is_empty() && ask.away.state == Looking::Done {
        out.lines.push(Line::MoreThere);
    }
    Ok(out)
}

/// The times of an account by the conversation they are of.
fn times(store: &Store, book: &Book, account: &str, which: impl Fn(&Time) -> bool) -> Result<HashMap<i64, Time>, Trouble> {
    let mut out = HashMap::new();
    for t in book.choices.times.iter().filter(|t| t.account == account && which(t)) {
        if let Some(thread) = store.thread(&t.thread)? {
            out.insert(thread, t.clone());
        }
    }
    Ok(out)
}

/// What waits: a place without days, in the order in which it comes back.
/// What has no time is at the end, the newest first.
fn waits(desk: &Desk, book: &Book, ask: &Ask, wait: Wait) -> Result<Laid, Trouble> {
    let mut out = Laid { at: ask.at.clone(), list: Some(List::Simple), ..Laid::default() };
    for (n, place) in ask.at.places(book) {
        let a = &book.accounts[n];
        let Some(store) = desk.store(&a.address) else { continue };
        let times = times(store, book, &a.address, |t| t.wait == wait)?;
        let entries = match wait {
            Wait::Snooze => store.entries(place)?,
            Wait::Answer => store.some(&times.keys().copied().collect::<Vec<_>>())?,
        };
        let index = out.accounts.len() as u16;
        out.accounts.push(a.address.as_str().into());
        out.places.push(place);
        out.back.extend(entries.iter().map(|e| ((index, e.thread), times.get(&e.thread).cloned())));
        out.items.extend(entries.into_iter().map(|e| Item { account: index, e }));
    }
    let back = std::mem::take(&mut out.back);
    out.items.sort_by_key(|i| (back.get(&(i.account, i.e.thread)).and_then(|t| Some(t.as_ref()?.at)).unwrap_or(i64::MAX), std::cmp::Reverse(i.e.at)));
    out.back = back;
    out.lines = (0..out.items.len()).map(|n| Line::Mail(n as u32, Under::Day)).collect();
    Ok(out)
}

/// Who wrote for the first time: a card for each, with their newest mail.
fn strangers(desk: &Desk, book: &Book, ask: &Ask) -> Result<Laid, Trouble> {
    let mut out = Laid { at: ask.at.clone(), list: Some(List::Simple), ..Laid::default() };
    let mut all: Vec<(Address, Vec<Item>)> = Vec::new();
    for (n, place) in ask.at.places(book) {
        let a = &book.accounts[n];
        let Some(store) = desk.store(&a.address) else { continue };
        let index = out.accounts.len() as u16;
        out.accounts.push(a.address.as_str().into());
        out.places.push(place);
        for s in store.strangers()? {
            let items = store.some(&s.threads)?.into_iter().map(|e| Item { account: index, e });
            // (One person who wrote to two accounts is decided about once.)
            match all.iter_mut().find(|o| o.0.email == s.who.email) {
                Some(o) => o.1.extend(items),
                None => all.push((s.who, items.collect())),
            }
        }
    }
    all.retain(|s| !s.1.is_empty());
    let known = desk.stores.iter().map(|s| s.1.written()).collect::<Result<Vec<_>, _>>()?.concat();
    for s in &mut all {
        s.1.sort_by_key(|i| std::cmp::Reverse(i.e.at));
    }
    all.sort_by_key(|s| std::cmp::Reverse(s.1[0].e.at));
    for (who, items) in all {
        out.lines.push(Line::Mail(out.items.len() as u32, Under::New(out.strangers.len())));
        out.others.push(items[0].e.group != Group::Notifications && doubt::other(&who, false, &known).is_some());
        out.strangers.push((who, items.len()));
        out.items.push(items[0]);
    }
    if !out.lines.is_empty() {
        out.lines.push(Line::About);
    }
    Ok(out)
}

/// Where a draft of ours is.
fn letter_at(desk: &mut Desk, n: i64) -> Option<Id> {
    let k = desk.own().and_then(|o| o.draft(n)).ok()??;
    let thread = desk.store(&k.account)?.thread(&k.thread()).ok()??;
    Some(Id { account: k.account.into(), thread })
}

/// Reads and lays out what `ask` is about, with the words of the first rows
/// in view.
pub fn read(desk: &mut Desk, book: &Book, ask: &Ask) -> Laid {
    let mut laid = || -> Result<Laid, Trouble> {
        let mut laid = match &ask.at {
            At::Search(q) => searched(desk, book, q, ask)?,
            At::Mailbox(Mailbox::Snoozed, _) => waits(desk, book, ask, Wait::Snooze)?,
            At::Mailbox(Mailbox::Waiting, _) => waits(desk, book, ask, Wait::Answer)?,
            At::Mailbox(Mailbox::New, _) => strangers(desk, book, ask)?,
            _ => {
                let (mut sets, mut new, mut back) = (Vec::new(), Vec::new(), HashMap::new());
                for (n, place) in ask.at.places(book) {
                    let a = &book.accounts[n];
                    let Some(s) = desk.store(&a.address) else { continue };
                    let mut entries = s.entries(place)?;
                    if ask.at.is_inbox() && book.choices.hold(&a.address).holds() {
                        entries.retain(|e| !e.is(flag::NEW));
                        for s in s.strangers()? {
                            if !new.iter().any(|n: &(Address, usize)| n.0.email == s.who.email) {
                                new.push((s.who, s.threads.len()));
                            }
                        }
                    }
                    let times = if ask.at.is_inbox() { times(s, book, &a.address, |t| t.back)? } else { HashMap::new() };
                    back.extend(times.into_iter().map(|(thread, t)| ((sets.len() as u16, thread), Some(t))));
                    sets.push((Arc::from(a.address.as_str()), place, entries));
                }
                let mut laid = lay(sets, ask);
                laid.back = back;
                if !new.is_empty() {
                    laid.lines.insert(0, Line::New(new.len()));
                    laid.strangers = new;
                }
                laid
            }
        };
        // Who is in each kind, for its line.
        let lined: Vec<Group> = laid.lines.iter().filter_map(|l| if let Line::Kind(g, _) = l { Some(*g) } else { None }).collect();
        for g in lined {
            let mut all: Vec<(Address, usize)> = Vec::new();
            for (a, place) in laid.accounts.iter().zip(&laid.places) {
                let holds = ask.at.is_inbox() && book.choices.hold(a).holds();
                for (who, n) in desk.store(a).map(|s| s.senders(*place, g, holds)).transpose()?.unwrap_or_default() {
                    match all.iter_mut().find(|o| o.0.email == who.email) {
                        Some(o) => o.1 += n,
                        None => all.push((who, n)),
                    }
                }
            }
            laid.senders.insert(g, all);
        }
        laid.letter = ask.letter.and_then(|n| letter_at(desk, n));
        let from = ask.from.min(laid.lines.len());
        let first: Vec<usize> = (from..laid.lines.len()).filter_map(|l| laid.mail(l).map(|m| m.0)).take(WORDS).collect();
        laid.rows = rows(desk, &book.choices, &laid, &first)?;
        Ok(laid)
    };
    laid().unwrap_or_else(|e| {
        tracing::warn!("reading a list: {e}");
        Laid { at: ask.at.clone(), list: Some(ask.list), trouble: Some(e), ..Laid::default() }
    })
}

/// The words of some of its conversations.
pub fn rows(desk: &Desk, choices: &Choices, laid: &Laid, items: &[usize]) -> Result<Vec<(Id, Arc<Row>)>, Trouble> {
    let mut out = Vec::with_capacity(items.len());
    for (n, account) in laid.accounts.iter().enumerate() {
        let threads: Vec<i64> = items.iter().map(|i| laid.items[*i]).filter(|i| i.account as usize == n).map(|i| i.e.thread).collect();
        let Some(store) = desk.store(account).filter(|_| !threads.is_empty()) else { continue };
        out.extend(store.rows(laid.places[n], &threads)?.into_iter().map(|mut r| {
            r.said = r.invite.and_then(|m| invite::answered(store, choices, account, m));
            (Id { account: account.clone(), thread: r.shown.thread }, Arc::new(r))
        }));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Zoned {
        "2027-01-13T14:05:00+01:00[Europe/Amsterdam]".parse().unwrap()
    }

    fn e(thread: i64, hours: i64, group: Group, unread: bool) -> Entry {
        Entry { thread, at: now().timestamp().as_millisecond() - hours * 3_600_000, group, flags: u16::from(unread) }
    }

    fn ask(list: List) -> Ask {
        Ask {
            at: At::default(),
            list,
            only: None,
            open: vec![],
            all: vec![],
            seen: false,
            stay: None,
            letter: None,
            full: vec![],
            invitations: false,
            under_today: false,
            first: 0,
            now: now(),
            away: Away::default(),
            from: 0,
        }
    }

    fn some() -> Vec<(Arc<str>, i64, Vec<Entry>)> {
        use Group::*;
        vec![
            ("a@x".into(), 3, vec![e(1, 1, People, true), e(2, 2, Newsletters, true), e(3, 20, People, false), e(4, 22, Newsletters, false)]),
            ("b@y".into(), 7, vec![e(1, 3, Priority, false), e(2, 21, Invitations, true), e(3, 30, Notifications, false)]),
        ]
    }

    /// The lines as one word each.
    fn said(l: &Laid) -> Vec<String> {
        l.lines
            .iter()
            .map(|x| match x {
                Line::Mail(i, u) => {
                    let id = l.id(*i as usize);
                    format!("{}{}{}", &id.account[..1], id.thread, if *u == Under::Day { "" } else { "!" })
                }
                Line::Day(d) => d.clone(),
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn the_focused_list() {
        let l = lay(some(), &ask(List::Focused));
        assert_eq!(said(&l), ["Priority(1)", "b1!", "Today", "a1", "Kind(Newsletters, false)", "Yesterday", "a3", "b2", "Kind(Notifications, false)"]);
        let l = lay(some(), &Ask { open: vec![Group::Newsletters], under_today: true, ..ask(List::Focused) });
        assert_eq!(said(&l), ["Priority(1)", "b1!", "Today", "Kind(Notifications, false)", "Kind(Newsletters, true)", "a2!", "a4!", "a1", "Yesterday", "a3", "b2"]);
        assert_eq!(l.kinds[&Group::Newsletters], (2, 1));
        // Its own page has days, and nothing else.
        let l = lay(some(), &Ask { only: Some(Group::Newsletters), ..ask(List::Focused) });
        assert_eq!(said(&l), ["Today", "a2", "Yesterday", "a4"]);
        assert_eq!(l.kinds[&Group::Newsletters], (2, 1));
        let l = lay(some(), &Ask { full: vec![Group::Newsletters], invitations: true, ..ask(List::Focused) });
        assert_eq!(said(&l), ["Priority(1)", "b1!", "Today", "a1", "a2", "Yesterday", "a3", "Kind(Invitations, false)", "a4", "Kind(Notifications, false)"]);
    }

    #[test]
    fn unread_cards() {
        let l = lay(some(), &ask(List::Cards));
        assert_eq!(said(&l), ["Priority(1)", "b1!", "Card(People, 2)", "a1!", "b2!", "Card(Newsletters, 1)", "a2!", "Seen(3, false)"]);
        // What was just read stays while it is the one that shows.
        let l = lay(some(), &Ask { stay: Some(Id { account: "a@x".into(), thread: 3 }), seen: true, ..ask(List::Cards) });
        assert_eq!(said(&l), ["Priority(1)", "b1!", "Card(People, 2)", "a1!", "a3!", "b2!", "Card(Newsletters, 1)", "a2!", "Seen(2, true)", "Yesterday", "a4", "b3"]);
    }

    #[test]
    fn everything_by_date() {
        let l = lay(some(), &ask(List::Simple));
        assert_eq!(said(&l), ["Today", "a1", "a2", "b1", "Yesterday", "a3", "b2", "a4", "b3"]);
        assert_eq!(l.under(0).len(), 3);
        assert_eq!(l.line_of(&Id { account: "b@y".into(), thread: 2 }), Some(6));
    }

    #[test]
    fn a_kind_shows_some_and_then_all() {
        let many = || vec![("a@x".into(), 3, (0..90).map(|n| e(n, 1, Group::Newsletters, true)).collect())];
        let open = Ask { open: vec![Group::Newsletters], ..ask(List::Focused) };
        let l = lay(many(), &open);
        assert_eq!(l.lines.len(), 1 + 1 + OPENED + 1);
        assert_eq!(l.lines.last(), Some(&Line::More(Group::Newsletters, 90)));
        assert_eq!(lay(many(), &Ask { all: vec![Group::Newsletters], ..open }).lines.len(), 92);
        assert_eq!(lay(many(), &ask(List::Cards)).lines.len(), 1 + CARD + 1);
    }
}
