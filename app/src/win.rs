//! The main window: which place it shows, what is chosen in it, and what
//! every command does. How it looks is in `view`, `side` and `list`.

use std::{
    collections::HashMap,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use jiff::Zoned;
use mailroom_engine::{
    Provider, Store,
    account::Kind,
    clock, datebook,
    list::Row,
    model::{Address, Group, Role, flag},
    own::{self, Choice, Hold},
    post::Errand,
    search::{Field, Query},
    sync::{self, Failure},
};
use olo_kit::{
    Cx, Element, FocusHandle, KeyDownEvent, Menu, Messenger, Pixels, Point, ScrollHandle, SharedString, View, WindowCx, WindowHandle, WindowOptions,
    app_menu::{ABOUT, SHORTCUTS, on_about},
    keys::Shortcut,
    menu::MenuItem,
    open_window, point, px,
    undo::Purpose,
    widgets::{SidePane, side_pane},
};
use olo_sync::Mutex;
use serde::{Deserialize, Serialize};

use crate::{
    acts::{self, Act, On},
    apps,
    at::{At, Mailbox},
    fastmail, filters, finder, float, forms,
    hub::{Book, Ear, Told, away, hub},
    keys,
    labels::{self, Became},
    lay::{self, Ask, Away, Id, Laid, Line, Looking, Under},
    list, mailto,
    more::{self, One as More},
    motion::{self, Here, Slide},
    outbox,
    pane::{Holds, OnPage, Pane, Size},
    reader::{self, Reader, Shows},
    room::Said,
    settings::{self, List, Pictures, Settings, Side},
    side,
    single::{self, Keys},
    sizes::{self, Spacing, sized},
    update, view, welcome,
    words::{count, figure, w},
};

/// The narrowest a window can be: Olo's smallest tile.
pub const LEAST: (f32, f32) = (346.0, 220.0);
const SIZE: (f32, f32) = (1240.0, 780.0);
pub const SIDE: (f32, f32) = (208.0, 160.0);
pub const LIST: (f32, f32) = (344.0, 260.0);
/// A mail gets at least this beside the list.
pub const MAIL: f32 = 380.0;
/// The window's widths where its parts change.
pub const FULL: f32 = 1040.0;
pub const BESIDE: f32 = 760.0;
pub const STRIP: f32 = 480.0;
/// Rows whose words are kept.
const KEPT: usize = 1500;
/// A word that is being typed waits this long before Gmail is asked too.
const TYPING: Duration = Duration::from_millis(450);

/// What is chosen in the list.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Spot {
    Mail(Id),
    /// The line of a kind.
    Kind(Group),
}

pub enum Msg {
    Told(Told),
    /// Whom the person writes to most, for the first start.
    Most(Vec<Address>),
    Laid(u64, Box<Laid>),
    /// The words of rows that came into view.
    Words(u64, Vec<(Id, Arc<Row>)>),
    /// Something changed in Datebook, and an invitation is in the list.
    Day,
    Reader(reader::Msg),
    Command(String),
    /// What the provider found: for which question, from which account, and
    /// where its next page begins.
    Found(u64, Arc<str>, Result<(Vec<i64>, Option<String>), String>),
    Service(bool),
    /// Where email links open, and why that couldn't be changed.
    Links(mailto::Opens, Option<String>),
    Update(update::Told),
    /// The mail that a launch asked for, by the provider's ID.
    Show(At, Option<Id>),
    /// From the field for commands and search.
    Finder(finder::Said),
    /// From the window of one conversation: come forward and do this.
    Front(String),
    /// A draft to go on with: its account and its conversation.
    Draft(String, String),
    /// The button of a new sender's card: which group is meant, and where it
    /// was pressed.
    GoesTo(String, Group, Point<Pixels>),
}

/// A row being dragged to a place in the sidebar.
pub struct Drag {
    pub from: Point<Pixels>,
    pub at: Point<Pixels>,
    pub on: Vec<On>,
    /// It has left the place where it was pressed.
    pub moves: bool,
}

/// What the window looks like when it comes back.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub at: String,
    pub on: Option<(String, i64)>,
    pub open: bool,
    /// The kind that has the page to itself.
    pub kind: Option<String>,
}

/// The words to mark in what a search found.
#[derive(Default, Clone, PartialEq)]
pub struct Finds {
    /// In the name.
    pub who: Vec<String>,
    /// In the subject and the text.
    pub what: Vec<String>,
}

impl Finds {
    fn of(all: Vec<(Field, String)>) -> Finds {
        let of = |fields: [Field; 3]| all.iter().filter(|(f, _)| fields.contains(f)).map(|(_, s)| s.clone()).collect();
        Finds { who: of([Field::Any, Field::From, Field::To]), what: of([Field::Any, Field::Subject, Field::Any]) }
    }
}

pub struct Main {
    pub focus: FocusHandle,
    pub focused: bool,
    active: bool,
    _ear: Ear,
    pub book: Arc<Book>,
    pub settings: Settings,
    pub now: Zoned,
    pub running: bool,
    pub service: Option<bool>,
    /// Where email links open.
    pub links: mailto::Opens,
    /// What there is of new versions of Mailroom, and what it does with it.
    pub update: Option<update::Offer>,
    pub doing: update::Doing,
    /// It is where its installer put it.
    pub can_update: bool,
    /// What Check for Updates… found.
    asked_update: Option<update::Offer>,
    /// The question whether the Olo here is the one it is for.
    which_olo: Option<olo_kit::LocalWindow<olo_kit::widgets::Alert>>,
    stops_update: update::Stop,
    /// It waits for an answer. Dropped, it is gone.
    ready: Option<update::Prepared>,
    /// The person doesn't want to choose that now.
    pub not_now: bool,
    pub wide: f32,
    pub scale: f32,
    // The sidebar.
    pub side: side::State,
    pub side_pane: SidePane,
    /// The sidebar lies over a narrow window.
    pub over: bool,
    // The list.
    pub at: At,
    /// Where a search was begun from.
    before: Option<At>,
    pub list_pane: SidePane,
    open: Vec<Group>,
    all: Vec<Group>,
    /// The kind that has the page to itself, and how far the list was
    /// scrolled before.
    pub only: Option<Group>,
    above: Option<Pixels>,
    seen: bool,
    pub laid: Rc<Laid>,
    run: u64,
    laying: Option<Instant>,
    pub tops: Rc<[f32]>,
    pub words: HashMap<Id, (u64, Arc<Row>)>,
    /// Goes up with every other place: words that were asked for in the
    /// one before are of no use.
    visit: u64,
    serial: u64,
    /// The rows whose words are on their way.
    wanted: Vec<Id>,
    /// On Datebook's copy, while an invitation is in the list: its row says
    /// what the person answered, also there.
    day: Option<olo_kit::watch::Watch>,
    pub scroll: ScrollHandle,
    pub hover: Option<usize>,
    /// Which of the signs of that line the pointer is on.
    pub on_tool: Option<usize>,
    /// The sign whose label shows, or is about to.
    pub said: Option<SharedString>,
    pub slide: Option<Slide<Line>>,
    /// The list as it was, for the rows that go.
    pub gone: Laid,
    /// The words a search marks in what it found.
    pub finds: Finds,
    /// What shows was not chosen by the person: the first of the list, or
    /// what came in the place of a mail that went elsewhere.
    by_itself: bool,
    /// A draft was sent from here, and nobody chose another one: nothing
    /// shows until somebody does.
    rests: bool,
    /// The letters that went last, by account and conversation: their rows
    /// leave Drafts at about that moment.
    sent: Vec<(String, String)>,
    /// X was pressed: going on keeps what is marked, and a frame shows where
    /// the keys are.
    pub ticking: bool,
    /// The seconds at the foot go on by themselves.
    ticks: bool,
    /// The panel with Undo, while a letter leaves.
    pub float: float::Float,
    /// Opened from elsewhere: the list still has to show where it is.
    reveal: Option<Id>,
    /// Something was done here a moment ago: what changes may move.
    pub here: Here,
    pub spot: Option<Spot>,
    /// Several that something will be done to at once.
    pub marked: Vec<Id>,
    /// Where a run of them began.
    anchor: Option<Id>,
    pub drag: Option<Drag>,
    /// After this key, one more says where to go.
    go: Option<Instant>,
    // The mail.
    pub reader: Reader,
    /// In a window without room for both, or with mail over the list: the
    /// mail shows, and not the list.
    pub mail: bool,
    // The search.
    pub away: Away,
    /// How often the question changed.
    question: u64,
    pub finder: Option<finder::Open>,
    /// A launch asked for this before anything was read.
    starting: Option<String>,
    /// Accounts… was chosen.
    pub accounts: bool,
    /// The people it offers priority for.
    pub most: Vec<Address>,
    pub page_scroll: ScrollHandle,
}

fn side_pane(s: &Settings) -> SidePane {
    SidePane::new(SIDE.0, SIDE.1).first(side_pane::Front::Rest).restored(s.side_width, false)
}

fn list_pane(s: &Settings) -> SidePane {
    SidePane::new(LIST.0, LIST.1).restored(s.list_width, false)
}

impl Main {
    pub fn new(cx: &mut Cx<Main>, saved: Saved) -> Main {
        let messenger = cx.messenger();
        let ear = hub().listen(move |t| _ = messenger.send(Msg::Told(t)));
        let settings = Settings::shared();
        sizes::set(settings.sizes());
        motion::set(settings.animations);
        let focus = FocusHandle::new();
        focus.focus(cx);
        on_about(cx, forms::about);
        let mut v = Main {
            focus,
            focused: true,
            active: false,
            _ear: ear,
            book: hub().book(),
            now: clock::now(),
            running: hub().running(),
            service: None,
            links: mailto::Opens::default(),
            update: None,
            doing: update::Doing::default(),
            can_update: false,
            asked_update: None,
            which_olo: None,
            stops_update: update::Stop::default(),
            ready: None,
            not_now: false,
            wide: SIZE.0,
            scale: cx.scale_factor(),
            side: side::State::default(),
            side_pane: side_pane(&settings),
            over: false,
            at: At::read(&saved.at).unwrap_or_default(),
            before: None,
            list_pane: list_pane(&settings),
            only: saved.kind.and_then(|k| acts::kind_of(&k)),
            above: None,
            open: Vec::new(),
            all: Vec::new(),
            seen: false,
            laid: Rc::default(),
            run: 0,
            laying: None,
            tops: Rc::from([0.0]),
            words: HashMap::new(),
            visit: 0,
            serial: 0,
            wanted: Vec::new(),
            day: None,
            scroll: ScrollHandle::new(),
            hover: None,
            on_tool: None,
            said: None,
            slide: None,
            gone: Laid::default(),
            finds: Finds::default(),
            by_itself: false,
            rests: false,
            sent: Vec::new(),
            ticking: false,
            ticks: false,
            float: float::Float::default(),
            reveal: None,
            here: Here::default(),
            spot: saved.on.map(|(a, thread)| Spot::Mail(Id { account: a.into(), thread })),
            marked: Vec::new(),
            anchor: None,
            drag: None,
            go: None,
            reader: Reader::new(),
            mail: saved.open,
            away: Away::default(),
            question: 0,
            finder: None,
            starting: None,
            accounts: false,
            most: Vec::new(),
            page_scroll: ScrollHandle::new(),
            settings,
        };
        *MAIN.lock().unwrap() = Some(cx.messenger());
        side::lay(&mut v);
        if v.book.loaded {
            v.lay(cx);
        }
        v.look_for_service(cx);
        if v.settings.ask_links {
            v.look_for_links(false, cx);
        }
        v.look_for_update(cx);
        v.tick(cx);
        v
    }

    // ---- What there is ----

    /// The page with the accounts shows.
    pub fn welcomes(&self) -> bool {
        self.accounts || self.greets()
    }

    /// It can't be left: the first start, and as long as no account can be
    /// read.
    fn greets(&self) -> bool {
        self.book.loaded && (!self.settings.welcomed || self.book.ready().next().is_none())
    }

    /// Whom the page with the accounts offers priority for.
    fn look_for_people(&self, cx: &mut Cx<Self>) {
        let to = cx.messenger();
        crate::first::look(&self.book, welcome::OFFERED, move |all| _ = to.send(Msg::Most(all)));
    }

    pub fn list_kind(&self) -> List {
        if self.at.is_search() {
            return List::Simple;
        }
        self.settings.lists.get(&self.at.word()).copied().unwrap_or(if self.at.is_inbox() { List::Focused } else { List::Simple })
    }

    /// A mail opens over the list, for want of room or by choice.
    pub fn over_list(&self) -> bool {
        self.settings.over || self.wide < BESIDE
    }

    /// The mail is in the window, beside the list or over it.
    pub fn shows_mail(&self) -> bool {
        !self.over_list() || self.mail && !self.over
    }

    pub fn row(&self, id: &Id) -> Option<&Arc<Row>> {
        self.words.get(id).map(|r| &r.1)
    }

    /// What a command is about: what is marked, else what is chosen.
    pub fn on(&self) -> Vec<On> {
        let of = |id: &Id| self.row(id).map(|r| On::of(id, r));
        if !self.marked.is_empty() {
            return self.marked.iter().filter_map(of).collect();
        }
        match &self.spot {
            // (The mail may know more than its row.)
            Some(Spot::Mail(id)) => self.reader.on().filter(|o| o.id == *id).or_else(|| of(id)).into_iter().collect(),
            Some(Spot::Kind(g)) => self.of(self.laid.of(*g)),
            None => Vec::new(),
        }
    }

    /// Conversations of the list, for something that is done to many. One
    /// whose words aren't here is known by its time: what came after that
    /// isn't touched.
    pub fn of(&self, items: Vec<usize>) -> Vec<On> {
        items
            .into_iter()
            .map(|i| {
                let id = self.laid.id(i);
                match self.row(&id) {
                    Some(r) => On::of(&id, r),
                    None => On { upto: -self.laid.items[i].e.at, flags: i64::from(self.laid.items[i].e.flags), id },
                }
            })
            .collect()
    }

    // ---- The list ----

    fn ask(&self) -> Ask {
        let kinds = |all: &[String]| all.iter().filter_map(|w| acts::kind_of(w)).collect::<Vec<_>>();
        Ask {
            at: self.at.clone(),
            list: self.list_kind(),
            only: self.only,
            open: self.open.clone(),
            all: self.all.clone(),
            seen: self.seen,
            stay: if let Some(Spot::Mail(id)) = &self.spot { Some(id.clone()) } else { None },
            letter: None,
            full: kinds(&self.settings.full),
            invitations: self.settings.invitations,
            under_today: self.settings.under_today,
            first: self.settings.first,
            now: self.now.clone(),
            away: self.away.clone(),
            from: list::first_line(self),
        }
    }

    /// Has the list laid out again.
    pub fn lay(&mut self, cx: &mut Cx<Self>) {
        if !self.book.loaded {
            return;
        }
        self.run += 1;
        self.laying.get_or_insert_with(Instant::now);
        let (run, book, messenger) = (self.run, self.book.clone(), cx.messenger());
        let ask = Ask { letter: self.reader.write.as_ref().and_then(|w| w.read(cx).n()), ..self.ask() };
        let read = move |desk: &mut crate::hub::Desk| _ = messenger.send(Msg::Laid(run, Box::new(lay::read(desk, &book, &ask))));
        if self.at.is_search() { hub().find(read) } else { hub().job(read) }
    }

    fn laid(&mut self, mut laid: Laid, cx: &mut Cx<Self>) {
        self.laying = None;
        if laid.only.is_some_and(|g| laid.only == self.only && !laid.kinds.contains_key(&g)) {
            // (Its last mail went.)
            self.only = None;
            return self.lay(cx);
        }
        let same = self.laid.at == laid.at && self.laid.list == laid.list && self.laid.only == laid.only;
        for (id, r) in std::mem::take(&mut laid.rows) {
            self.keep(id, r);
        }
        let was = std::mem::replace(&mut self.laid, Rc::new(laid));
        self.marked.retain(|id| self.laid.item_of(id).is_some());
        // What was chosen went: the one after it is next, and at the end the
        // one before.
        // (One from elsewhere can be here before the list knows it.)
        let gone = |v: &Main| if let Some(Spot::Mail(id)) = &v.spot { v.laid.line_of(id).is_none() && v.reveal.as_ref() != Some(id) } else { false };
        // A letter that got a conversation of its own, or another account's
        // address, takes the choice along.
        if (gone(self) || self.reader.conv.as_ref().is_some_and(|c| c.messages.is_empty()))
            && let Some(id) = self.laid.letter.clone().filter(|i| self.laid.line_of(i).is_some() && self.reader.id.as_ref() != Some(i))
        {
            self.spot = Some(Spot::Mail(id.clone()));
            reader::follow(self, id, cx);
        }
        // And while someone writes, nothing takes the letter away.
        if let Some(Spot::Mail(id)) = self.spot.clone()
            && gone(self)
            && !reader::writing(self, cx)
        {
            let next = same.then(|| was.line_of(&id)).flatten().and_then(|at| {
                let there = |l: usize| was.id_at(l).filter(|i| self.laid.line_of(i).is_some());
                (at + 1..was.lines.len()).find_map(there).or_else(|| (0..at).rev().find_map(there))
            });
            // (In a search, or when its kind was folded, it still shows.)
            let there = self.laid.item_of(&id).is_some();
            if next.is_some() || !there {
                self.by_itself = true;
                self.rests = self.was_sent(&id);
                self.spot = next.filter(|_| !self.rests).map(Spot::Mail);
                if self.over_list() && self.spot.is_none() {
                    self.mail = false;
                }
            }
        }
        if matches!(&self.spot, Some(Spot::Kind(g)) if !self.laid.lines.iter().any(|l| matches!(l, Line::Kind(k, _) if k == g))) {
            self.spot = None;
        }
        list::settled(self, &was, same, cx);
        if let Some(y) = self.above.take_if(|_| self.laid.only.is_none()) {
            self.scroll.set_offset_once_laid_out(cx, point(px(0.0), y));
        }
        self.reveal(cx);
        self.rests &= self.spot.is_none();
        if self.spot.is_none() && !self.over_list() && !self.at.is_search() {
            self.spot_first();
        }
        self.show_spot(cx);
        self.want(cx);
        cx.invalidate();
    }

    /// Unfolds the kind of a mail that was opened from elsewhere, and goes
    /// to its row.
    fn reveal(&mut self, cx: &mut Cx<Self>) {
        let Some(id) = self.reveal.clone() else { return };
        if !matches!(&self.spot, Some(Spot::Mail(i)) if *i == id) {
            self.reveal = None;
            return;
        }
        if let Some(line) = self.laid.line_of(&id) {
            self.reveal = None;
            list::reveal(self, line);
            return;
        }
        // (The kind first, and all of it when that wasn't enough.)
        let kind = self.laid.item_of(&id).map(|i| i.e.group).filter(|_| self.laid.list.is_some());
        match kind {
            g if self.only.is_some() && self.only != g => self.only = None,
            Some(g) if self.over_list() && lay::can_fold(g) && self.only.is_none() => self.only = Some(g),
            Some(g) if !self.open.contains(&g) => self.open.push(g),
            Some(g) if !self.all.contains(&g) => self.all.push(g),
            // Not in the list, or not yet.
            _ => return,
        }
        self.lay(cx);
    }

    /// A draft that left Drafts because it is on its way.
    fn was_sent(&self, id: &Id) -> bool {
        let is = |r: &Row, (account, thread): (&str, &str)| *account == *id.account && *thread == *r.id;
        let sent = |r: &Arc<Row>| self.book.errands.iter().map(|e| (&*e.account, &*e.thread)).chain(self.sent.iter().map(|s| (&*s.0, &*s.1))).any(|s| is(r, s));
        matches!(self.at, At::Mailbox(Mailbox::Drafts, _)) && self.row(id).is_some_and(sent)
    }

    /// Shows the first mail in a window that has nothing chosen. The person
    /// didn't ask for it, so it isn't marked as read.
    fn spot_first(&mut self) {
        if self.rests {
            return;
        }
        self.spot = (0..self.laid.lines.len()).find_map(|l| self.laid.id_at(l)).map(Spot::Mail);
        self.by_itself = true;
    }

    /// The person did something with what shows.
    fn asked_for(&mut self, cx: &mut Cx<Self>) {
        if std::mem::replace(&mut self.by_itself, false) {
            reader::seen_later(self, cx);
        }
    }

    fn keep(&mut self, id: Id, r: Arc<Row>) {
        if self.words.get(&id).is_some_and(|w| w.1 == r) {
            return;
        }
        self.serial += 1;
        self.words.insert(id, (self.serial, r));
    }

    /// Asks for the words of the rows in view that aren't here.
    pub fn want(&mut self, cx: &mut Cx<Self>) {
        if self.day.is_none() && self.words.values().any(|r| r.1.invite.is_some()) {
            let messenger = cx.messenger();
            self.day = olo_kit::watch::watch([datebook::marker()], move |_| _ = messenger.send(Msg::Day));
        }
        let need: Vec<usize> = list::in_view(self).filter_map(|l| self.laid.mail(l).map(|m| m.0)).filter(|i| !self.words.contains_key(&self.laid.id(*i))).take(lay::WORDS * 2).collect();
        let ids: Vec<Id> = need.iter().map(|i| self.laid.id(*i)).collect();
        if ids.is_empty() || ids == self.wanted {
            return;
        }
        self.wanted = ids;
        let (run, book, laid, messenger) = (self.visit, self.book.clone(), Laid { rows: Vec::new(), ..Laid::clone(&self.laid) }, cx.messenger());
        hub().job(move |desk| {
            let rows = lay::rows(desk, &book.choices, &laid, &need).unwrap_or_default();
            messenger.send(Msg::Words(run, rows));
        });
    }

    /// The mail that is chosen shows beside the list.
    pub fn show_spot(&mut self, cx: &mut Cx<Self>) {
        let id = match &self.spot {
            _ if !self.marked.is_empty() => None,
            Some(Spot::Mail(id)) if !self.over_list() || self.mail => Some(id.clone()),
            _ => None,
        };
        reader::show(self, id, cx);
    }

    /// Chooses something, by a click or a key.
    pub fn choose(&mut self, spot: Option<Spot>, cx: &mut Cx<Self>) {
        self.marked.clear();
        self.ticking = false;
        self.reader.pane.choose(None);
        let cards = self.list_kind() == List::Cards;
        let changed = self.spot != spot;
        self.spot = spot;
        if let Some(Spot::Mail(id)) = &self.spot {
            self.anchor = Some(id.clone());
        }
        self.show_spot(cx);
        self.asked_for(cx);
        // (What was read before it goes to Seen.)
        if cards && changed {
            self.here.now();
            self.lay(cx);
        }
        cx.invalidate();
    }

    /// Opens what is chosen: a mail over the list, or a kind in its place.
    pub fn enter(&mut self, cx: &mut Cx<Self>) {
        match self.spot.clone() {
            Some(Spot::Kind(g)) => self.turn_kind(g, cx),
            Some(Spot::Mail(_)) if self.over_list() => {
                self.mail = true;
                self.show_spot(cx);
                self.asked_for(cx);
            }
            _ => {}
        }
        cx.invalidate();
    }

    /// Back to the list, and from the page of a kind to the inbox. False
    /// when that shows already.
    pub fn leave(&mut self, cx: &mut Cx<Self>) -> bool {
        if !self.over_list() || !self.mail {
            let Some(g) = self.only else { return false };
            self.page(None, cx);
            self.spot = Some(Spot::Kind(g));
            return true;
        }
        self.mail = false;
        self.show_spot(cx);
        cx.invalidate();
        true
    }

    /// The lines that can be chosen.
    pub fn stops_at(&self, l: usize) -> Option<Spot> {
        match self.laid.lines.get(l)? {
            Line::Mail(i, _) => Some(Spot::Mail(self.laid.id(*i as usize))),
            Line::Kind(g, _) => Some(Spot::Kind(*g)),
            _ => None,
        }
    }

    pub fn line_of(&self, s: &Spot) -> Option<usize> {
        match s {
            Spot::Mail(id) => self.laid.line_of(id),
            Spot::Kind(g) => self.laid.lines.iter().position(|l| matches!(l, Line::Kind(k, _) if k == g)),
        }
    }

    /// To the next or the previous one. `run`: what lies between is marked.
    pub fn step(&mut self, forward: bool, run: bool, cx: &mut Cx<Self>) {
        let n = self.laid.lines.len();
        let from = self.spot.as_ref().and_then(|s| self.line_of(s));
        let ticks = self.ticking && !self.marked.is_empty() && !run;
        // (With a mail over the list only mail is next.)
        let only_mail = self.over_list() && self.mail || run || ticks;
        let ok = |l: &usize| self.stops_at(*l).is_some_and(|s| !only_mail || matches!(s, Spot::Mail(_)));
        let to = match (from, forward) {
            (Some(l), true) => (l + 1..n).find(ok),
            (Some(l), false) => (0..l).rev().find(ok),
            (None, true) => (0..n).find(ok),
            (None, false) => (0..n).rev().find(ok),
        };
        let Some(to) = to else { return };
        let spot = self.stops_at(to);
        if run {
            self.reach(to, cx);
        } else if ticks {
            self.spot = spot;
            cx.invalidate();
        } else {
            self.choose(spot, cx);
        }
        list::reveal(self, to);
    }

    /// Marks everything from where a run began up to this line.
    pub fn reach(&mut self, to: usize, cx: &mut Cx<Self>) {
        let from = self.anchor.as_ref().and_then(|a| self.laid.line_of(a)).unwrap_or(to);
        let (a, b) = (from.min(to), from.max(to));
        self.marked = (a..=b).filter_map(|l| self.laid.id_at(l)).collect();
        if let Some(id) = self.laid.id_at(to) {
            self.spot = Some(Spot::Mail(id));
        }
        self.words_of_marked(cx);
        self.show_spot(cx);
        cx.invalidate();
    }

    /// Marks one more, or one less.
    pub fn mark(&mut self, id: Id, cx: &mut Cx<Self>) {
        if self.marked.is_empty()
            && let Some(Spot::Mail(on)) = &self.spot
            && *on != id
        {
            self.marked.push(on.clone());
        }
        match self.marked.iter().position(|i| *i == id) {
            Some(i) => _ = self.marked.remove(i),
            None => self.marked.push(id.clone()),
        }
        self.anchor = Some(id.clone());
        self.spot = Some(Spot::Mail(id));
        self.show_spot(cx);
        cx.invalidate();
    }

    /// The words of all that is marked have to be here, for what is done to
    /// it.
    fn words_of_marked(&mut self, cx: &mut Cx<Self>) {
        let need: Vec<usize> = self
            .marked
            .iter()
            .filter(|i| !self.words.contains_key(i))
            .filter_map(|id| self.laid.items.iter().position(|i| i.e.thread == id.thread && self.laid.accounts[i.account as usize] == id.account))
            .collect();
        if need.is_empty() {
            return;
        }
        let (run, book, laid, messenger) = (self.visit, self.book.clone(), Laid::clone(&self.laid), cx.messenger());
        hub().job(move |desk| {
            let rows = lay::rows(desk, &book.choices, &laid, &need).unwrap_or_default();
            messenger.send(Msg::Words(run, rows));
        });
    }

    /// The page of one kind, or the whole list again.
    fn page(&mut self, only: Option<Group>, cx: &mut Cx<Self>) {
        if only.is_some() {
            self.above = Some(self.scroll.offset().y);
        }
        self.scroll.set_offset(cx, point(px(0.0), px(0.0)));
        self.only = only;
        (self.spot, self.mail, self.slide, self.hover) = (None, false, None, None);
        self.marked.clear();
        self.here.forget();
        self.show_spot(cx);
        self.lay(cx);
        cx.invalidate();
    }

    /// Beside the mail a kind is open in its place in the list. Where mail
    /// opens over the list it has a page, and what was open is that page when
    /// the chosen mail is in it, and closed when not.
    fn settle(&mut self, cx: &mut Cx<Self>) {
        if !self.over_list() {
            let Some(g) = self.only.take() else { return };
            self.open.push(g);
        } else if self.list_kind() == List::Focused && !self.open.is_empty() {
            let on = if let Some(Spot::Mail(id)) = &self.spot { self.laid.item_of(id).map(|i| i.e.group) } else { None };
            self.only = self.only.or(on.filter(|g| self.open.contains(g) && lay::can_fold(*g)));
            self.open.clear();
        } else {
            return;
        }
        self.lay(cx);
    }

    /// Opens a kind in its place, or closes it. Where mail opens over the
    /// list, a kind has a page.
    pub fn turn_kind(&mut self, g: Group, cx: &mut Cx<Self>) {
        if self.over_list() && self.list_kind() == List::Focused && !self.open.contains(&g) {
            return self.page(Some(g), cx);
        }
        self.here.now();
        match self.open.iter().position(|o| *o == g) {
            Some(i) => {
                self.open.remove(i);
                self.all.retain(|a| *a != g);
            }
            None => self.open.push(g),
        }
        self.lay(cx);
    }

    // ---- Where it is ----

    /// Shows another place.
    pub fn go(&mut self, at: At, cx: &mut Cx<Self>) {
        self.accounts = false;
        self.over = false;
        if at == self.at {
            if self.mail && self.over_list() {
                self.leave(cx);
            }
            if self.only.is_some() {
                self.leave(cx);
            }
            return;
        }
        if !at.is_search() {
            self.before = None;
        } else if !self.at.is_search() {
            self.before = Some(self.at.clone());
        }
        (self.open, self.all, self.seen) = (Vec::new(), Vec::new(), false);
        (self.only, self.above) = (None, None);
        (self.spot, self.mail, self.slide, self.hover) = (None, false, None, None);
        self.rests = false;
        self.marked.clear();
        self.at = at;
        self.scroll.set_offset(cx, point(px(0.0), px(0.0)));
        self.words.clear();
        self.wanted.clear();
        self.visit += 1;
        self.here.forget();
        self.away = Away::default();
        side::lay(self);
        self.finds = if let At::Search(q) = &self.at { Finds::of(Query::read(q, &self.now).marks()) } else { Finds::default() };
        if self.at.is_search() {
            self.ask_away(None, cx);
        }
        self.lay(cx);
        cx.invalidate();
    }

    /// Asks the provider of each account the same question, after a moment
    /// without typing. `more`: for its next page.
    fn ask_away(&mut self, more: Option<Vec<(Arc<str>, String)>>, cx: &mut Cx<Self>) {
        let At::Search(text) = &self.at else { return };
        let text = text.clone();
        self.question += 1;
        let q = Query::read(&text, &self.now);
        if q.is_empty() || text.trim().chars().count() < 2 {
            self.away = Away::default();
            return;
        }
        if !olo_net::online() {
            self.away.state = Looking::Offline;
            return;
        }
        self.away.state = Looking::Yes;
        let (run, typed) = (self.question, more.is_none());
        cx.after_do(if typed { TYPING } else { Duration::ZERO }, move |v: &mut Main, cx| {
            if v.question != run {
                return;
            }
            let from: Vec<(Arc<str>, Option<String>)> = match more {
                Some(next) => next.into_iter().map(|(a, n)| (a, Some(n))).collect(),
                None => v.book.accounts.iter().filter(|a| a.allowed).map(|a| (Arc::from(a.key.as_str()), None)).collect(),
            };
            v.away.next.clear();
            for (account, page) in from {
                let (messenger, q, name, of) = (cx.messenger(), q.clone(), account.clone(), account.clone());
                away(&account, move |s, api| sync::search_beyond(s, api, &q, page.as_deref()), move |found| _ = messenger.send(Msg::Found(run, name, found.map_err(|e| reader::why_not(&e, &of)))));
            }
        });
    }

    fn found(&mut self, account: Arc<str>, found: Result<(Vec<i64>, Option<String>), String>, cx: &mut Cx<Self>) {
        match found {
            Ok((threads, next)) => {
                match self.away.found.iter_mut().find(|f| f.0 == account) {
                    Some(f) => f.1.extend(threads.into_iter().filter(|t| !f.1.contains(t)).collect::<Vec<_>>()),
                    None => self.away.found.push((account.clone(), threads)),
                }
                self.away.next.extend(next.map(|n| (account, n)));
                self.away.state = Looking::Done;
            }
            Err(why) => self.away.state = Looking::Failed(why),
        }
        self.lay(cx);
    }

    // ---- What happens by itself ----

    /// Looks whether the service runs, and starts it.
    fn look_for_service(&mut self, cx: &mut Cx<Self>) {
        let messenger = cx.messenger();
        _ = std::thread::Builder::new().name("mailroom-look".into()).spawn(move || {
            crate::service::keep_running();
            messenger.send(Msg::Service(crate::service::running()));
        });
    }

    /// Something about new versions, off the window's thread: it reads files
    /// or waits for the network.
    fn with_updates(&self, cx: &mut Cx<Self>, does: impl FnOnce(&'static update::Updates, &dyn Fn(update::Told)) + Send + 'static) {
        let (Some(u), messenger) = (update::updates(), cx.messenger()) else { return };
        _ = std::thread::Builder::new().name("mailroom-update".into()).spawn(move || does(u, &|t| _ = messenger.send(Msg::Update(t))));
    }

    /// What there is of new versions. It asks GitHub when it is time to; the
    /// service does so too, and either reads what the other found.
    fn look_for_update(&mut self, cx: &mut Cx<Self>) {
        let automatic = self.settings.updates;
        self.with_updates(cx, move |u, tell| {
            u.wake(automatic);
            update::offer(u, || (), tell);
        });
    }

    fn updates(&mut self, what: &str, cx: &mut Cx<Self>) -> bool {
        use update::{Doing, Offer, Told};
        let Some(u) = update::updates() else { return false };
        let free = matches!(self.doing, Doing::Nothing | Doing::Failed(..));
        // (Which one the line is about, or else the alert. What failed was
        // said yes to before.)
        let (there, unsure) = match (&self.doing, self.update.or(self.asked_update)) {
            (Doing::Failed(r, _), _) => (Some(*r), false),
            (_, Some(Offer::New(r))) => (Some(r), false),
            (_, Some(Offer::NewerOlo(r))) => (Some(r), true),
            _ => (None, false),
        };
        match (what, there) {
            ("look", _) if free => {
                (self.doing, self.stops_update) = (Doing::Asks, update::Stop::default());
                let stop = self.stops_update.clone();
                self.with_updates(cx, move |u, tell| {
                    let answer = u.ask(&stop);
                    update::offer(u, || (), tell);
                    tell(Told::Answer(answer));
                });
            }
            ("automatic", _) => {
                self.change(|s| s.updates ^= true);
                self.look_for_update(cx);
            }
            ("later", _) => {
                (self.update, self.doing) = (None, Doing::Nothing);
                self.with_updates(cx, |u, tell| update::offer(u, || u.later(), tell));
            }
            ("stop", _) => self.stops_update.stop(),
            ("news", Some(r)) => crate::apps::open_page(&u.page(r)),
            ("install", Some(r)) if free && self.can_update => {
                if unsure {
                    self.ask_which_olo(r, cx);
                } else {
                    self.install_update(r, cx);
                }
            }
            // What lies ready is given up. The line offers it again.
            ("cancel", _) => (self.ready, self.doing) = (None, Doing::Nothing),
            // It waited for the answer about what the computer lacks.
            ("place", _) => {
                let Some(ready) = self.ready.take() else { return false };
                self.doing = Doing::Installs(ready.release());
                self.with_updates(cx, move |_, tell| tell(update::place(ready)));
            }
            _ => return false,
        }
        cx.invalidate();
        true
    }

    fn install_update(&mut self, r: update::Release, cx: &mut Cx<Self>) {
        use update::Doing;
        if !matches!(self.doing, Doing::Nothing | Doing::Failed(..)) {
            return;
        }
        (self.doing, self.stops_update) = (Doing::Gets(r, 0), update::Stop::default());
        let stop = self.stops_update.clone();
        self.with_updates(cx, move |u, tell| update::install(u, r, &stop, tell));
        cx.invalidate();
    }

    /// Nothing tells whether the Olo here is the one that this Mailroom was
    /// made for: only the person knows. With another one it may not work, so
    /// all but a click on Install is Cancel.
    fn ask_which_olo(&mut self, r: update::Release, cx: &mut Cx<Self>) {
        // (It is open, as after a double click on Install.)
        if self.which_olo.as_ref().is_some_and(|asks| asks.with(cx, |c| c.activate_window()).is_some()) {
            return;
        }
        let why = say!("Mailroom {} is made for it. Mailroom can’t tell, because your Olo was built from source. Without that release, Mailroom may not work properly.", r);
        let said = format!("{}\n\n{why}", say!("Does your Olo include release {}?", r.olo));
        let doer = cx.doer();
        // (In English: `update_alert` says why.)
        self.which_olo = olo_kit::widgets::open_alert(cx, &w("Check for Updates"), "info", &said, &["Install", "Cancel"], move |n, _| {
            if *n == Some(0) {
                _ = doer.run(move |v: &mut Main, cx| v.install_update(r, cx));
            }
        });
    }

    fn update_told(&mut self, told: update::Told, cx: &mut Cx<Self>) {
        use update::{Answer, Doing, Offer, Told};
        match told {
            // (Turned off, only the answer to the person's own question tells of it.)
            Told::Offer(offer, can) => (self.update, self.can_update) = (offer.filter(|_| self.settings.updates), can),
            Told::Doing(doing) => self.doing = doing,
            Told::Placed(r) => {
                // The window goes on as the new one, with all that is open.
                self.doing = Doing::Installed(r);
                if update::restarts() {
                    update::restart();
                }
            }
            Told::Ready(ready, lacks) => {
                self.doing = Doing::Waits(ready.release());
                self.ready = Some(ready);
                let said = match &lacks.command {
                    Some(c) => say!("To show mail as it was made, the new Mailroom needs something that isn’t on this computer. Install it in Terminal first, with: {}", c),
                    None => say!("To show mail as it was made, the new Mailroom needs something that isn’t on this computer: {}", lacks.what.join(", ")),
                };
                self.update_alert(&said, &[("Install Anyway", "place"), ("Cancel", "cancel")], cx);
            }
            Told::Answer(answer) => {
                if self.doing == Doing::Asks {
                    self.doing = Doing::Nothing;
                }
                let own = update::updates().map(update::Updates::own);
                let news = |r: &update::Release| say!("Mailroom {} is available.", r);
                self.asked_update = match &answer {
                    Ok(Answer::New(r)) => Some(Offer::New(*r)),
                    Ok(Answer::Beyond(r)) => Some(Offer::NewerOlo(*r)),
                    _ => None,
                };
                match (&answer, own) {
                    (Ok(Answer::New(r) | Answer::Beyond(r)), _) if self.can_update => self.update_alert(&news(r), &[("Later", "later"), ("What’s New", "news"), ("Install", "install")], cx),
                    (Ok(Answer::New(r) | Answer::Beyond(r)), _) => self.update_alert(&news(r), &[("Later", "later"), ("What’s New", "news")], cx),
                    (Ok(Answer::Newest), Some(own)) => self.update_alert(&say!("You have the newest Mailroom for your Olo ({}).", own), &[("OK", "")], cx),
                    (Ok(Answer::NotYet(olo)), Some(own)) => self.update_alert(&say!("There is no Mailroom for Olo {} yet. The one you have was made for Olo {}.", olo, own.olo), &[("OK", "")], cx),
                    (Err(e), _) => {
                        // (Nothing is said to who stopped it.)
                        if let Some(why) = update::why(e) {
                            self.update_alert(&say!("Mailroom couldn’t look for a new version: {}.", why), &[("OK", "")], cx);
                        }
                    }
                    (_, None) => {}
                }
            }
        }
        cx.invalidate();
    }

    /// The buttons with what each does; the last is the one that Return
    /// presses. Escape and closing it are Cancel or Later, where there is one.
    ///
    /// Olo looks each button up as if it were English. Our own translations
    /// pass as they are, but Olo's of Install doesn't: in French that is
    /// “Installer”, which is also English for a program that installs. And by
    /// “Cancel” Olo knows which one is Escape's, else it is the first. So
    /// those two go in English, and Olo translates them.
    fn update_alert(&self, said: &str, does: &'static [(&'static str, &'static str)], cx: &mut Cx<Self>) {
        let (doer, words) = (cx.doer(), does.iter().map(|d| if matches!(d.0, "Install" | "Cancel") { d.0.into() } else { w(d.0) }).collect::<Vec<_>>());
        olo_kit::widgets::open_alert(cx, &w("Check for Updates"), "info", said, &words.iter().map(|x| x.as_ref()).collect::<Vec<&str>>(), move |n, _| {
            let closed = || does.iter().map(|d| d.1).find(|d| ["cancel", "later"].contains(d)).unwrap_or("");
            let what = n.and_then(|n| does.get(n)).map_or_else(closed, |d| d.1);
            _ = doer.run(move |v: &mut Main, cx| _ = v.updates(what, cx));
        });
    }

    /// Looks where email links open. `ours`: in Mailroom, from now on.
    fn look_for_links(&mut self, ours: bool, cx: &mut Cx<Self>) {
        let messenger = cx.messenger();
        _ = std::thread::Builder::new().name("mailroom-links".into()).spawn(move || {
            let trouble = if ours { mailto::choose().err() } else { None };
            messenger.send(Msg::Links(mailto::look(), trouble));
        });
    }

    /// The day has changed: “Today” is another.
    fn tick(&mut self, cx: &mut Cx<Self>) {
        let was = std::mem::replace(&mut self.now, clock::now());
        if was.date() != self.now.date() {
            self.lay(cx);
            reader::renew(self, false);
        }
        let next = self.now.date().tomorrow().ok().and_then(|d| d.to_zoned(self.now.time_zone().clone()).ok());
        let left = next.map_or(3600, |n| (n.timestamp().as_second() - self.now.timestamp().as_second()).clamp(1, 3600));
        cx.after_do(Duration::from_secs(left as u64 + 1), |v: &mut Main, cx| {
            // (One of these at a time: a window that came forward looked
            // too.)
            if v.now.date() != clock::now().date() || v.now.timestamp().as_second() + 3000 < clock::seconds() {
                v.tick(cx);
            } else {
                v.tick_later(cx);
            }
        });
    }

    fn tick_later(&mut self, cx: &mut Cx<Self>) {
        cx.after_do(Duration::from_secs(3600), |v: &mut Main, cx| v.tick(cx));
    }

    fn told(&mut self, told: Told, cx: &mut Cx<Self>) {
        match told {
            Told::Book(b) => {
                reader::told(self, &Told::Book(b.clone()), cx);
                let was = std::mem::replace(&mut self.book, b);
                self.now = clock::now();
                side::lay(self);
                self.still_there(cx);
                let book = self.book.clone();
                if self.welcomes() && was.choices == self.book.choices {
                    self.look_for_people(cx);
                }
                let changed = |a: &str| was.account(a).map(|x| (x.version, x.places.clone(), x.colour)) != book.account(a).map(|x| (x.version, x.places.clone(), x.colour));
                let places = self.at.places(&self.book);
                // (That a mail couldn't go is only in the outbox.)
                let errands = was.errands != self.book.errands;
                if errands {
                    // (One that was taken back wasn't due yet.)
                    let now = clock::seconds();
                    let went = |e: &&Errand| e.due <= now && !self.book.errands.iter().any(|b| b.n == e.n);
                    self.sent = was.errands.iter().filter(went).map(|e| (e.account.clone(), e.thread.clone())).collect();
                }
                if !was.loaded || errands || was.accounts.len() != self.book.accounts.len() || was.choices != self.book.choices || places.iter().any(|(n, _)| changed(&self.book.accounts[*n].key)) {
                    self.lay(cx);
                }
                if self.reader.id.as_ref().is_some_and(|i| changed(&i.account)) || errands || was.choices != self.book.choices {
                    reader::read(self, cx);
                }
                // (Who looks at the inbox needs no notification.)
                if self.active && self.at.is_inbox() {
                    crate::service::seen_all();
                }
                if let Some(what) = self.starting.take() {
                    self.start_with(&what, cx);
                }
            }
            Told::Sync => self.running = hub().running(),
            Told::Settings => {
                let was = std::mem::replace(&mut self.settings, Settings::shared());
                sizes::set(self.settings.sizes());
                motion::set(self.settings.animations);
                side::lay(self);
                list::sized_again(self);
                if (&was.full, &was.lists, was.invitations, was.under_today, was.first)
                    != (&self.settings.full, &self.settings.lists, self.settings.invitations, self.settings.under_today, self.settings.first)
                {
                    self.lay(cx);
                }
                self.show_spot(cx);
                reader::renew(self, was.pictures != self.settings.pictures);
                reader::told(self, &Told::Settings, cx);
            }
            Told::Steps | Told::Filters => {}
            Told::Drafts => reader::told(self, &Told::Drafts, cx),
            Told::Labels => self.still_there(cx),
        }
    }

    /// The label that is open can have another ID, or be gone, here or on
    /// another computer. Then the inbox comes.
    fn still_there(&mut self, cx: &mut Cx<Self>) {
        let At::Label(account, id) = &self.at else { return };
        if self.at.label(&self.book).is_some() || self.book.account(account).is_none_or(|a| a.places.all.is_empty()) {
            return;
        }
        match labels::became(account, id) {
            // (It is the same list, so it stays where it is.)
            Became::Other(new) => {
                self.at = At::Label(account.clone(), new);
                side::lay(self);
                self.lay(cx);
            }
            Became::Gone => self.go(At::default(), cx),
            Became::Wait => {}
        }
    }

    /// What a launch asked for: a mail by its ID, or a search.
    fn start_with(&mut self, what: &str, cx: &mut Cx<Self>) {
        fn found(s: &Store, account: &str, thread: i64) -> Msg {
            let inbox = s.places().ok().and_then(|p| Some(p.role(Role::Inbox)?.0));
            let there = s.places_of(thread).unwrap_or_default();
            let at = if inbox.is_some_and(|i| there.contains(&i)) { At::default() } else { At::Mailbox(Mailbox::All, None) };
            Msg::Show(at, Some(Id { account: account.into(), thread }))
        }
        let (what, messenger) = (what.to_owned(), cx.messenger());
        let accounts: Vec<String> = self.book.accounts.iter().map(|a| a.key.clone()).collect();
        hub().job(move |desk| {
            for a in &accounts {
                let Some(s) = desk.store(a) else { continue };
                if let Ok(Some(thread)) = s.thread(&what) {
                    messenger.send(found(s, a, thread));
                    return;
                }
            }
            let otherwise = Msg::Show(At::read(&what).unwrap_or_else(|| At::Search(what.clone())), None);
            let is_id = what.len() >= 15 && what.bytes().all(|b| b.is_ascii_hexdigit());
            if !is_id || accounts.is_empty() {
                messenger.send(otherwise);
                return;
            }
            // The provider may have what isn't here. The last account to
            // answer that it hasn't is the end of it.
            let left = Arc::new(Mutex::new((accounts.len(), Some(otherwise))));
            for a in accounts {
                let (what, left, messenger, name) = (what.clone(), left.clone(), messenger.clone(), a.clone());
                let look = move |s: &Store, api: &dyn Provider| Ok(sync::by_id(s, api, &what)?.map(|n| found(s, &name, n)));
                away(&a, look, move |done: Result<Option<Msg>, Failure>| {
                    let mut left = left.lock().unwrap();
                    left.0 -= 1;
                    let msg = match done {
                        Ok(Some(m)) => {
                            left.1 = None;
                            Some(m)
                        }
                        _ if left.0 == 0 => left.1.take(),
                        _ => None,
                    };
                    if let Some(m) = msg {
                        messenger.send(m);
                    }
                });
            }
        });
    }

    // ---- Commands ----

    pub fn save(&mut self) {
        self.settings.save();
    }

    fn change(&mut self, f: impl FnOnce(&mut Settings)) -> bool {
        f(&mut self.settings);
        self.save();
        true
    }

    /// Before changes go on again, for one account or for all.
    fn ask_for_changes(&mut self, one: Option<String>, cx: &mut Cx<Self>) -> bool {
        let name = match &one {
            Some(a) => match self.book.account(a) {
                Some(a) => Some(a.name.clone()),
                None => return false,
            },
            None => None,
        };
        let said = match name {
            Some(n) => say!("Mailroom may then change the mail of {}: read marks, labels, and what you send.", n),
            None => w("Mailroom may then change the mail in your accounts: read marks, labels, and what you send.").into(),
        };
        olo_kit::widgets::open_alert(cx, &w("Turn Off Read-only"), "info", &said, &[&w("Cancel"), &w("Turn Off")], move |n, _| {
            if *n == Some(1) {
                hub().read_only(false, one.clone());
            }
        });
        true
    }

    /// Does something to what is chosen or marked. `then`: where to go when
    /// it leaves the list.
    fn act(&mut self, act: Act, then: Option<bool>, cx: &mut Cx<Self>) -> bool {
        let on = self.on();
        self.act_on(act, on, then, cx)
    }

    pub fn act_on(&mut self, act: Act, on: Vec<On>, then: Option<bool>, cx: &mut Cx<Self>) -> bool {
        // (Of several, those of an account that is read-only stay.)
        let on: Vec<On> = on.into_iter().filter(|o| acts::takes(&act, o, &self.book)).collect();
        if on.is_empty() {
            return false;
        }
        self.reveal = None;
        if act.leaves(&self.at) {
            let ids: Vec<Id> = on.iter().map(|o| o.id.clone()).collect();
            self.leaving(&ids, then, cx);
            self.marked.clear();
        }
        self.here.now();
        acts::act(&act, on, &self.at, &self.book.clone(), |_| {});
        cx.invalidate();
        true
    }

    /// Makes a label, and then puts it on the mail that is chosen now, or
    /// moves that there.
    fn puts_in_new(&mut self, moves: bool, name: &str, cx: &mut Cx<Self>) -> bool {
        let on = self.on();
        let Some(account) = on.first().map(|o| o.id.account.to_string()).filter(|a| self.book.may(a) && on.iter().all(|o| *o.id.account == **a)) else { return false };
        let doer = cx.doer();
        labels::make(&account, name.to_owned(), move |made| {
            doer.run(move |v: &mut Main, cx| match made {
                Ok(id) => _ = v.act_on(if moves { Act::Move(id) } else { Act::Label(id, true) }, on, None, cx),
                Err(e) => _ = olo_kit::widgets::open_alert(cx, &w("New Label"), "stop", &e, &[&w("OK")], |_, _| {}),
            });
        });
        true
    }

    /// The seconds before a letter goes, for as long as there are any.
    pub fn count_down(&mut self, counts: bool, cx: &mut Cx<Self>) {
        if counts && !self.ticks {
            self.ticks = true;
            cx.after_do(Duration::from_secs(1), |v: &mut Main, cx| {
                v.ticks = false;
                cx.invalidate();
            });
        }
    }

    /// These leave the list. Where to next is chosen before it knows.
    fn leaving(&mut self, ids: &[Id], then: Option<bool>, cx: &mut Cx<Self>) {
        let whole = matches!(self.spot, Some(Spot::Kind(_))) && self.marked.is_empty();
        let gone = |v: &Main, l: usize| v.laid.id_at(l).is_some_and(|i| ids.contains(&i));
        let from = self.spot.as_ref().and_then(|s| self.line_of(s));
        let Some(l) = from.filter(|_| !whole && matches!(&self.spot, Some(Spot::Mail(i)) if ids.contains(i))) else { return };
        let ok = |i: &usize| matches!(self.stops_at(*i), Some(Spot::Mail(_))) && !gone(self, *i);
        let (after, before) = ((l + 1..self.laid.lines.len()).find(ok), (0..l).rev().find(ok));
        let to = if then == Some(false) { before.or(after) } else { after.or(before) };
        let shows = self.mail;
        self.marked.clear();
        self.spot = to.and_then(|l| self.stops_at(l));
        self.by_itself = false;
        // (Over the list it goes back there, unless a next one was asked
        // for.)
        self.mail = shows && then.is_some() && self.spot.is_some();
        self.show_spot(cx);
        if let Some(l) = to {
            list::reveal(self, l);
        }
    }

    /// Shows the conversation of a draft, with the draft to go on in.
    fn show_draft(&mut self, account: String, thread: String, cx: &mut Cx<Self>) {
        let doer = cx.doer();
        hub().job(move |desk| {
            let n = desk.store(&account).and_then(|s| s.thread(&thread).ok().flatten().map(|n| (n, s)));
            let Some((n, s)) = n else { return };
            let inbox = s.places().ok().and_then(|p| Some(p.role(Role::Inbox)?.0));
            let there = s.places_of(n).unwrap_or_default();
            let at = if inbox.is_some_and(|i| there.contains(&i)) { At::default() } else { At::Mailbox(Mailbox::Drafts, None) };
            let id = Id { account: account.as_str().into(), thread: n };
            doer.run(move |v: &mut Main, cx| {
                v.reader.expects();
                // (It is there already, in whatever list that is.)
                if v.reader.id.as_ref() != Some(&id) {
                    v.message(Msg::Show(at, Some(id)), cx);
                } else {
                    reader::into_letter(v, cx);
                }
            });
        });
    }

    fn whose(&self) -> Vec<String> {
        let on = self.on();
        match (&self.reader.conv, on.as_slice()) {
            (Some(c), [one]) if c.id == one.id => reader::sender(c).map(|a| a.email).into_iter().collect(),
            _ => on.iter().filter_map(|o| self.row(&o.id)).filter(|r| !r.to).map(|r| r.who.email.clone()).collect(),
        }
    }

    /// Back from a search to where it was begun.
    pub fn end_search(&mut self, cx: &mut Cx<Self>) {
        let to = self.before.take().unwrap_or_default();
        self.go(to, cx);
    }

    /// Back from the new senders to the inbox that they wait before.
    fn leave_new(&mut self, cx: &mut Cx<Self>) {
        let At::Mailbox(_, only) = self.at.clone() else { return };
        self.go(At::Mailbox(Mailbox::Inbox, only), cx);
    }

    /// An answer to a mail that is only in the list: it opens first.
    fn open_to_answer(&mut self, cx: &mut Cx<Self>) {
        let on = self.on();
        let [one] = on.as_slice() else { return };
        if self.reader.id.is_some() || !self.book.may(&one.id.account) {
            return;
        }
        self.mail |= self.over_list();
        self.choose(Some(Spot::Mail(one.id.clone())), cx);
    }

    fn open_in_window(&mut self, cx: &mut Cx<Self>) -> bool {
        let Some(Spot::Mail(id)) = &self.spot else { return false };
        crate::alone::open(id.clone(), self.at.clone());
        cx.invalidate();
        true
    }

    /// Escape, one step back each time. False when there is nothing left.
    fn escape(&mut self, cx: &mut Cx<Self>) -> bool {
        if self.drag.take().is_some() || reader::stop_finding(self, cx) || reader::escape(self, cx) {
            cx.invalidate();
            return true;
        }
        if self.over {
            self.over = false;
        } else if !self.marked.is_empty() {
            self.marked.clear();
            self.show_spot(cx);
        } else if self.leave(cx) {
        } else if self.accounts && self.settings.welcomed {
            self.accounts = false;
        } else if self.at.is_search() {
            self.end_search(cx);
        } else if self.at.is_new() {
            self.leave_new(cx);
        } else {
            return false;
        }
        cx.invalidate();
        true
    }

    pub fn key(&mut self, e: &KeyDownEvent, cx: &mut Cx<Self>) -> bool {
        let (key, k) = (e.keystroke.key.as_str(), e.keystroke.modifiers);
        if key == "escape" {
            return self.escape(cx);
        }
        if reader::hears(self, e, cx) {
            return true;
        }
        if reader::finding(self, cx) || reader::writing(self, cx) || self.welcomes() || k.control || k.alt || k.platform {
            return false;
        }
        // (In Spark's keys → and ← are the next and the previous mail, and
        // nothing else.)
        let steps = self.settings.single() == Some(Keys::Spark);
        // (The keys of a list, whatever the letters are set to.)
        let done = match (key, k.shift) {
            ("down", s) => {
                self.step(true, s, cx);
                true
            }
            ("up", s) => {
                self.step(false, s, cx);
                true
            }
            // (A file in the mail that was clicked, else the mail.)
            ("enter", false) => {
                let file = self.reader.pane.chosen().map(str::to_owned);
                self.does_it(file.as_deref().unwrap_or("open"), cx)
            }
            ("space", s) => {
                self.reader.pane.leaf(!s);
                self.asked_for(cx);
                true
            }
            ("pagedown", _) => list::leaf(self, true, cx),
            ("pageup", _) => list::leaf(self, false, cx),
            ("home", _) => list::to_end(self, false, cx),
            ("end", _) => list::to_end(self, true, cx),
            ("right", false) if !steps && matches!(self.spot, Some(Spot::Kind(g)) if !self.open.contains(&g)) => self.does_it("open", cx),
            ("left", false) if !steps => match self.spot.clone() {
                Some(Spot::Kind(g)) if self.open.contains(&g) => {
                    self.turn_kind(g, cx);
                    true
                }
                _ => self.leave(cx),
            },
            ("delete" | "backspace", _) => self.does_it("trash", cx),
            _ => false,
        };
        if done {
            cx.invalidate();
            return true;
        }
        let Some(keys) = self.settings.single() else { return false };
        let typed = e.keystroke.key_char.as_deref().unwrap_or(key);
        // After Gmail's G: where to.
        if keys == Keys::Gmail {
            if self.go.take().is_some_and(|at| at.elapsed() < Duration::from_secs(3)) {
                return single::after_g(typed).is_some_and(|to| self.does_it(to, cx));
            }
            if typed == "g" {
                self.go = Some(Instant::now());
                return true;
            }
        }
        let Some(command) = keys.command(typed) else { return false };
        self.does_it(command, cx)
    }

    fn does_it(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        self.command(command, cx)
    }

    pub fn command_to(&self, command: String, cx: &mut Cx<Self>) {
        cx.send(Msg::Command(command));
    }

    pub fn command_later(&mut self, command: String, cx: &mut Cx<Self>) {
        cx.send(Msg::Command(command));
    }

    fn set_kind(&mut self, l: List, cx: &mut Cx<Self>) -> bool {
        self.settings.lists.insert(self.at.word(), l);
        self.only = None;
        self.settle(cx);
        self.save();
        self.lay(cx);
        true
    }

    /// Everything of a kind or a day, marked done.
    fn all_done(&mut self, items: Vec<usize>, cx: &mut Cx<Self>) -> bool {
        let on = self.of(items);
        self.act_on(Act::Done, on, None, cx)
    }

    fn run_command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        let (name, rest) = command.split_once(':').unwrap_or((command, ""));
        // (While the accounts show there is no mail to do anything to.)
        let anywhere = matches!(
            name,
            ABOUT
                | SHORTCUTS
                | "keys"
                | "sync"
                | "accounts"
                | "integrations"
                | "add-fastmail"
                | "fastmail-token"
                | "remove-account"
                | "turn-on"
                | "welcomed"
                | "read-only"
                | "show"
                | "close"
                | "quit"
                | "colour"
                | "months"
                | "files"
                | "name-account"
                | "write-from"
                | "background"
                | "mail-links"
                | "update"
                | "mail-links-later"
                | "ask-links"
                | "notify"
                | "undo"
                | "redo"
                | "new-mail"
                | "signatures"
                | "new-key"
                | "templates"
                | "filters"
                | "undo-send"
                | "hold-new"
                | "draft"
                | "hold"
                | "hurry"
                | "look-again"
        );
        let leaves = name == "go" && !self.greets();
        if !anywhere && (self.welcomes() && !leaves || !self.book.loaded) {
            return false;
        }
        if matches!(name, "reply" | "reply-window") {
            self.open_to_answer(cx);
        }
        if let Some(did) = reader::command(self, command, cx) {
            return did;
        }
        if let Some(act) = Act::read(command) {
            return self.act(act, None, cx);
        }
        match name {
            // Letters.
            "new-mail" | "new-key" | "signatures" | "templates" => {
                let did = writes(name, rest);
                if did && name == "new-mail" {
                    self.reader.expects();
                }
                did
            }
            "undo-send" => set_undo_send(rest),
            "draft" | "hold" | "hurry" | "look-again" => {
                let did = outbox::command(&self.book.errands, name, rest);
                if did && outbox::comes_here(name, rest) {
                    self.reader.expects();
                }
                did
            }
            // Where to.
            "go" => At::read(rest).map(|at| self.go(at, cx)).is_some(),
            "find" => {
                finder::open(self, finder::Mode::Search, "", cx);
                true
            }
            "commands" => {
                finder::open(self, finder::Mode::Commands, rest, cx);
                true
            }
            "label" => self.finds("label ", cx),
            "move" => self.finds("move ", cx),
            "go-label" => self.finds("go ", cx),
            "back" => {
                if !self.leave(cx) && (self.at.is_search() || self.at.is_new()) {
                    self.escape(cx);
                }
                true
            }
            "next" | "previous" => {
                self.step(name == "next", false, cx);
                true
            }
            "extend-next" | "extend-previous" => {
                self.step(name == "extend-next", true, cx);
                true
            }
            "open" => {
                if !self.over_list() && self.marked.is_empty() && reader::into_letter(self, cx) {
                    return true;
                }
                if self.over_list() || matches!(self.spot, Some(Spot::Kind(_))) {
                    self.enter(cx)
                } else {
                    return self.open_in_window(cx);
                }
                true
            }
            "open-window" => self.open_in_window(cx),
            "select" => {
                if let Some(Spot::Mail(id)) = self.spot.clone() {
                    self.ticking = true;
                    if self.marked.is_empty() {
                        self.marked.push(id.clone());
                        self.anchor = Some(id);
                        self.show_spot(cx);
                    } else {
                        self.mark(id, cx);
                    }
                }
                true
            }
            "select-list" => {
                self.marked = (0..self.laid.lines.len()).filter_map(|l| self.laid.id_at(l)).collect();
                self.words_of_marked(cx);
                self.show_spot(cx);
                true
            }
            "select-none" => {
                self.marked.clear();
                self.show_spot(cx);
                true
            }
            // What is done to mail.
            "done-next" | "done-previous" => self.act(Act::Done, Some(name == "done-next"), cx),
            "toggle-star" => {
                let on = !acts::all(&self.on(), flag::STARRED);
                self.act(Act::Star(on), None, cx)
            }
            "toggle-priority" => {
                let on = self.on().iter().filter_map(|o| self.row(&o.id)).any(|r| r.group != Group::Priority);
                self.does_it(if on { "priority-mail" } else { "priority-mail:no" }, cx)
            }
            "toggle-read" => {
                let read = acts::any_unread(&self.on());
                self.act(Act::Read(read), None, cx)
            }
            "row" => {
                // A button on a row: `row:done:LINE`.
                let Some((what, line)) = rest.split_once(':') else { return false };
                let Some(id) = line.parse().ok().and_then(|l| self.laid.id_at(l)) else { return false };
                let Some(on) = self.row(&id).map(|r| On::of(&id, r)) else { return false };
                if what == "priority" {
                    let Some(row) = self.row(&id) else { return false };
                    let word = if row.group == Group::Priority { "no" } else { "" };
                    return choose(&self.book, "priority-mail", word, Vec::new(), vec![(id.account.to_string(), row.id.clone())]);
                }
                let Some(act) = Act::read(what) else { return false };
                self.act_on(act, vec![on], None, cx)
            }
            "day-done" => rest.parse().is_ok_and(|l: usize| {
                let items = self.laid.under(l);
                self.all_done(items, cx)
            }),
            "kind-done" => acts::kind_of(rest).is_some_and(|g| {
                let items = match self.list_kind() {
                    // (A card has what isn't read.)
                    List::Cards => self.laid.of(g).into_iter().filter(|i| self.laid.items[*i].e.is(flag::UNREAD)).collect(),
                    _ => self.laid.of(g),
                };
                self.all_done(items, cx)
            }),
            "kind" => acts::kind_of(rest).map(|g| self.turn_kind(g, cx)).is_some(),
            "all" => {
                let Some(g) = acts::kind_of(rest) else { return false };
                self.here.now();
                self.all.push(g);
                self.lay(cx);
                true
            }
            "seen" => {
                self.here.now();
                self.seen ^= true;
                self.lay(cx);
                true
            }
            "more-there" => {
                let next = std::mem::take(&mut self.away.next);
                self.ask_away(Some(next), cx);
                self.lay(cx);
                true
            }
            "undo" | "redo" => {
                self.here.now();
                if name == "undo" && acts::steps(|h| h.next_undo().is_some_and(|s| s.change.letter.as_ref().is_some_and(|l| !l.window))) {
                    self.reader.expects();
                }
                acts::again(if name == "undo" { Purpose::Undo } else { Purpose::Redo })
            }
            "group" | "priority-sender" | "priority-mail" | "pictures-sender" | "notify-sender" => {
                let threads = self.on().iter().filter_map(|o| Some((o.id.account.to_string(), self.row(&o.id)?.id.clone()))).collect();
                choose(&self.book, name, rest, self.whose(), threads)
            }
            "accept-all" => {
                // (Not who has another's name: that asks for a look.)
                let all: Vec<String> = self.laid.strangers.iter().zip(&self.laid.others).filter(|(_, other)| !**other).map(|(s, _)| s.0.email.clone()).collect();
                let some = !all.is_empty();
                acts::about(acts::About::Accept(None), &all, &self.book.clone());
                some
            }
            // `hold-new:notify`, or `hold-new:off:ACCOUNT`.
            "hold-new" => hold_new(&self.book, rest),
            // Searches.
            "save-search" => {
                let At::Search(q) = &self.at else { return false };
                forms::save_search(q.clone());
                true
            }
            "forget-search" => {
                let Ok(n) = rest.parse::<i64>() else { return false };
                hub().choose(move |own| own.forget_search(n));
                true
            }
            // How it looks.
            "list" => List::of(rest).is_some_and(|l| self.set_kind(l, cx)),
            "open-mail" => {
                let over = match rest {
                    "over" => true,
                    "beside" => false,
                    _ => !self.settings.over,
                };
                self.settings.over = over;
                self.mail = false;
                self.settle(cx);
                self.save();
                list::sized_again(self);
                if !over && self.spot.is_none() {
                    self.spot_first();
                }
                self.show_spot(cx);
                true
            }
            // The window has another width.
            "fits" => {
                self.settle(cx);
                list::sized_again(self);
                if !self.over_list() && self.spot.is_none() && !self.at.is_search() {
                    self.spot_first();
                }
                if self.wide >= FULL {
                    self.over = false;
                }
                self.show_spot(cx);
                true
            }
            "sidebar" => {
                let side = match rest {
                    "full" => Side::Full,
                    "strip" => Side::Strip,
                    "hidden" => Side::Hidden,
                    // (A narrow window has no room beside it, so it comes over
                    // the list.)
                    _ if self.wide < FULL => {
                        self.over ^= true;
                        return true;
                    }
                    _ if self.settings.side == Side::Full => Side::Strip,
                    _ => Side::Full,
                };
                self.change(|s| s.side = side)
            }
            "fold" => {
                let word = rest.to_owned();
                self.change(|s| match s.folded.iter().position(|f| *f == word) {
                    Some(i) => _ = s.folded.remove(i),
                    None => s.folded.push(word),
                });
                side::lay(self);
                true
            }
            "lines" => rest.parse().is_ok_and(|n: u8| {
                self.change(|s| s.lines = n.clamp(1, 3));
                list::sized_again(self);
                true
            }),
            "labels" => self.change(|s| s.labels ^= true),
            "label-in-list" => {
                let Some((account, id)) = rest.split_once('/') else { return false };
                let Some(p) = self.book.account(account).and_then(|a| a.places.all.iter().find(|p| p.1.id == id)).map(|p| p.1.clone()) else { return false };
                let to = !self.settings.lists(account, &p);
                // (As Gmail has it isn't a choice.)
                self.change(|s| _ = if to == p.unlisted { s.label.insert(rest.to_owned(), to) } else { s.label.remove(rest) })
            }
            "favorite" => {
                let word = rest.to_owned();
                self.change(|s| match s.favorites.iter().position(|f| *f == word) {
                    Some(i) => _ = s.favorites.remove(i),
                    None => s.favorites.push(word),
                });
                side::lay(self);
                true
            }
            "full" => {
                let word = rest.to_owned();
                self.change(|s| match s.full.iter().position(|f| *f == word) {
                    Some(i) => _ = s.full.remove(i),
                    None => s.full.push(word),
                });
                self.lay(cx);
                true
            }
            "invitations" => {
                self.change(|s| s.invitations ^= true);
                self.lay(cx);
                true
            }
            "first" => {
                let Some(n) = rest.parse().ok().filter(|n| settings::FIRST.contains(n)) else { return false };
                self.change(|s| s.first = n);
                self.all.retain(|g| *g != Group::Priority);
                self.lay(cx);
                true
            }
            "priority-people" => {
                crate::first::open(self.book.clone());
                true
            }
            "under-today" => {
                self.change(|s| s.under_today ^= true);
                self.lay(cx);
                true
            }
            "pictures" => {
                let to = match rest {
                    "ask" => Pictures::Ask,
                    "known" => Pictures::Known,
                    "always" => Pictures::Always,
                    _ => return false,
                };
                self.change(|s| s.pictures = to)
            }
            "text-size" => {
                let now = sized().text();
                let to = match rest {
                    "more" => Some(now + 1),
                    "less" => Some(now - 1),
                    "usual" => Some(sizes::USUAL_TEXT),
                    _ => rest.parse().ok(),
                };
                to.is_some_and(|n| self.change(|s| s.text_size = n.clamp(sizes::LEAST_TEXT, sizes::MOST_TEXT)))
            }
            "spacing" => Spacing::of(rest).is_some_and(|to| self.change(|s| s.spacing = to.word().into())),
            "animations" => self.change(|s| s.animations ^= true),
            "letters" => self.change(|s| s.letters ^= true),
            "keys-like" => Keys::of(rest).is_some_and(|k| self.change(|s| s.keys = k)),
            "group-done" => self.group_here().is_some_and(|g| self.command(&format!("kind-done:{}", acts::kind_word(g)), cx)),
            "background" => {
                self.change(|s| s.background ^= true);
                self.look_for_service(cx);
                true
            }
            "notify" => self.change(|s| s.notify ^= true),
            "update" => self.updates(rest, cx),
            "mail-links" => {
                self.look_for_links(true, cx);
                true
            }
            "mail-links-later" => {
                self.not_now = true;
                true
            }
            "ask-links" => {
                self.not_now = false;
                self.change(|s| s.ask_links = rest != "no" && !s.ask_links);
                if self.settings.ask_links {
                    self.look_for_links(false, cx);
                }
                true
            }
            "notify-group" => {
                let word = rest.to_owned();
                self.change(|s| match s.quiet_groups.iter().position(|f| *f == word) {
                    Some(i) => _ = s.quiet_groups.remove(i),
                    None => s.quiet_groups.push(word),
                })
            }
            "notify-account" => {
                let word = rest.to_owned();
                self.change(|s| match s.quiet_accounts.iter().position(|f| *f == word) {
                    Some(i) => _ = s.quiet_accounts.remove(i),
                    None => s.quiet_accounts.push(word),
                })
            }
            // Accounts and the rest.
            "sync" => {
                hub().sync_now();
                self.running = true;
                true
            }
            "accounts" => {
                self.accounts = true;
                self.over = false;
                self.look_for_people(cx);
                true
            }
            "welcomed" => {
                self.accounts = false;
                self.settings.welcomed = true;
                self.save();
                self.look_for_service(cx);
                true
            }
            "colour" | "months" | "files" => welcome::set(self, name, rest),
            "new-label" | "rename-label" | "delete-label" => labels::command(&self.book, name, rest),
            "add-new-label" | "move-to-new" if !rest.is_empty() => self.puts_in_new(name == "move-to-new", rest, cx),
            "name-account" => {
                forms::name_account(rest.to_owned(), self.book.account(rest).map(|a| a.set.clone()).unwrap_or_default());
                true
            }
            "write-from" => {
                if self.book.account(rest).is_none_or(|a| !a.is_imap()) {
                    return false;
                }
                let (key, doer) = (rest.to_owned(), cx.doer());
                hub().job(move |desk| {
                    let all = desk.store(&key).and_then(|s| s.aliases().ok()).unwrap_or_default();
                    doer.run(move |_: &mut Main, _| forms::write_from(key, all.into_iter().map(|a| a.who).collect()));
                });
                true
            }
            "add-fastmail" => {
                fastmail::add(None);
                true
            }
            "fastmail-token" | "remove-account" => {
                let Some(a) = self.book.account(rest).filter(|a| a.is_fastmail()).cloned() else { return false };
                if name == "fastmail-token" {
                    fastmail::add(Some(a.email.clone()))
                } else {
                    fastmail::remove(&a, cx)
                }
                true
            }
            "integrations" => {
                olo_kit::app_menu::open_settings("integrations");
                true
            }
            "turn-on" => {
                let a = self.book.accounts.iter().find(|a| if rest.is_empty() { a.state.why == sync::Why::Off } else { a.key == rest });
                if let Some(a) = a {
                    // (Only Google has such a page.)
                    crate::apps::open_page(&mailroom_gmail::enable_page(&a.key, &a.state.words));
                }
                a.is_some()
            }
            "read-only" if !mailroom_engine::guard::stays_read_only() => {
                let (word, one) = rest.split_once(':').map_or((rest, None), |(w, a)| (w, Some(a)));
                let on = match word {
                    "ask" => return self.ask_for_changes(one.map(str::to_owned), cx),
                    "yes" => true,
                    "no" => false,
                    _ => !self.book.read_only,
                };
                let known = one.is_none_or(|a| self.book.account(a).is_some());
                if known {
                    hub().read_only(on, one.map(str::to_owned));
                }
                known
            }
            "filters" => filters::open(),
            "refused" => {
                forms::refused(self.book.clone());
                true
            }
            "start-service" => {
                self.look_for_service(cx);
                true
            }
            "open-link" => {
                crate::apps::open_page(rest);
                true
            }
            "copy-text" => {
                olo_kit::clipboard::write(olo_kit::ClipboardItem::new_string(rest.to_owned()));
                true
            }
            "keys" => {
                forms::keys();
                true
            }
            ABOUT | SHORTCUTS => olo_kit::app_menu::run(name, cx),
            "show" => {
                if self.book.loaded {
                    self.start_with(rest, cx)
                } else {
                    self.starting = Some(rest.to_owned())
                }
                true
            }
            "close" => {
                cx.close_window();
                true
            }
            "quit" => {
                olo_kit::quit();
                true
            }
            _ => false,
        }
    }

    /// Opens the field for commands with a word in it already.
    fn finds(&mut self, words: &str, cx: &mut Cx<Self>) -> bool {
        if words != "go " && self.on().is_empty() {
            return false;
        }
        finder::open(self, finder::Mode::Commands, words, cx);
        true
    }

    // ---- Menus ----

    pub fn menus(&self, cx: &Cx<Self>) -> Vec<Menu> {
        let mut all = self.own_menus(cx);
        reader::answer_menus(self, &mut all, cx);
        all
    }

    fn own_menus(&self, cx: &Cx<Self>) -> Vec<Menu> {
        let (s, b) = (&self.settings, &self.book);
        let mail = !self.welcomes() && b.loaded;
        let list = self.list_kind();
        let may = mail && !b.read_only;
        let mut notes = Menu::new(w("Notifications")).item(w("Show Notifications"), "notify").english("Show Notifications").checked(s.notify).separator();
        for g in [Group::Priority, Group::People] {
            notes = notes.item(acts::kind(g), format!("notify-group:{}", acts::kind_word(g))).checked(!s.quiet_groups.iter().any(|q| q == acts::kind_word(g))).enabled(s.notify);
        }
        if b.several() {
            notes = notes.separator();
            for a in b.ready() {
                notes = notes.item(a.name.clone(), format!("notify-account:{}", a.key)).checked(!s.quiet_accounts.contains(&a.key)).enabled(s.notify);
            }
        }
        let links = Menu::new(w("Email Links"))
            .item(w("Use Mailroom"), "mail-links")
            .english("Use Mailroom")
            .enabled(self.links != mailto::Opens::Here)
            .separator()
            .item(w("Check When Mailroom Opens"), "ask-links")
            .english("Check When Mailroom Opens")
            .checked(s.ask_links);
        let mut first = about_item(Menu::new(w("Mail")));
        // (One that was built from source never looks.)
        if update::updates().is_some() {
            first = first
                .item(w("Check for Updates…"), "update:look")
                .english("Check for Updates…")
                .item(w("Check for Updates Automatically"), "update:automatic")
                .english("Check for Updates Automatically")
                .checked(s.updates);
        }
        let file = write_items(shortcuts_item(first).item(w("Single Keys…"), "keys").english("Single Keys…").separator())
            .separator()
            .item(w("Check Now"), "sync")
            .english("Check Now")
            .shift_key("n")
            .separator()
            .item(w("Accounts…"), "accounts")
            .english("Accounts…")
            .checked(self.accounts)
            .submenu(notes);
        // (Only Gmail has them.)
        let file = if b.any_google() { file.item(w("Filters…"), "filters").english("Filters…").enabled(filters::has(b).next().is_some()) } else { file };
        let file = file
            .submenu(new_menu(b))
            .item(w("Check with No Window Open"), "background")
            .english("Check with No Window Open")
            .checked(s.background)
            .submenu(links)
            .item(w("Read-only"), "read-only")
            .english("Read-only")
            .checked(b.read_only)
            .enabled(!mailroom_engine::guard::stays_read_only())
            .separator()
            .item(w("Close Window"), "close")
            .english("Close Window")
            .key("w")
            .item(w("Quit Mailroom"), "quit")
            .english("Quit Mailroom")
            .key("q");
        let shows = self.reader.conv.is_some() && mail;
        let edit = acts::steps(|h| h.edit_items(Menu::new(w("Edit"))))
            .separator()
            .item(w("Copy"), "copy")
            .english("Copy")
            .key("c")
            .enabled(shows)
            .item(w("Copy as Markdown"), "copy-markdown")
            .english("Copy as Markdown")
            .shortcut(alt("c"))
            .enabled(shows)
            .item(w("Select All in This Mail"), "select-all")
            .english("Select All in This Mail")
            .key("a")
            .enabled(shows)
            .item(w("Select All Mail"), "select-list")
            .english("Select All Mail")
            .shift_key("a")
            .enabled(mail)
            .separator()
            .item(w("Find…"), "find")
            .english("Find…")
            .key("f")
            .enabled(mail)
            .item(w("Find in This Mail…"), "find-in-mail")
            .english("Find in This Mail…")
            .shift_key("f")
            .enabled(shows);
        let edit = match &self.at {
            At::Search(q) => {
                let saved = b.searches.iter().find(|x| x.query == *q);
                let edit = edit.separator().item(w("Save Search…"), "save-search").english("Save Search…").enabled(saved.is_none() && !q.trim().is_empty());
                match saved {
                    Some(x) => edit.item(w("Remove Saved Search"), format!("forget-search:{}", x.n)).english("Remove Saved Search"),
                    None => edit,
                }
            }
            _ => edit,
        };
        let go = |m: Menu, b: Mailbox, key: &'static str| {
            let m = m.item(b.name(), format!("go:{}", b.word())).english(b.word());
            let m = if key.is_empty() { m } else { m.key(key) };
            m.checked(!self.accounts && self.at == At::Mailbox(b, None)).enabled(self.book.loaded && !self.greets())
        };
        let mut to = Menu::new(w("Go")).item(w("Commands…"), "commands").english("Commands…").key("k").enabled(mail).separator();
        for (b, key) in [
            (Mailbox::Inbox, "1"),
            (Mailbox::Starred, "2"),
            (Mailbox::Aside, "3"),
            (Mailbox::Snoozed, "4"),
            (Mailbox::Waiting, ""),
            (Mailbox::Drafts, "5"),
            (Mailbox::Sent, "6"),
            (Mailbox::All, "7"),
            (Mailbox::Spam, ""),
            (Mailbox::Trash, ""),
            (Mailbox::New, ""),
        ] {
            to = go(to, b, key);
        }
        let to = to.item(w("Label…"), "go-label").english("Label…").key("l").enabled(mail);
        let to = match &self.at {
            At::Label(account, id) => {
                let to = side::favorite_item(self, to, account, id).separator();
                labels::items(&self.book, labels::new_item(&self.book, to, Some(account), Some(id)), account, id)
            }
            at => labels::new_item(&self.book, to.separator(), at.account(), None),
        };
        let to = to
            .separator()
            .item(w("Next"), "next")
            .english("Next")
            .keys(s.key_of("next"))
            .enabled(mail)
            .item(w("Previous"), "previous")
            .english("Previous")
            .keys(s.key_of("previous"))
            .enabled(mail)
            .item(w("Back to the List"), "back")
            .english("Back to the List")
            .keys(s.key_of("back"))
            .enabled(mail && (self.over_list() && self.mail || self.at.is_search() || self.at.is_new() || self.only.is_some()));
        let mut lists = Menu::new(w("List"));
        for (l, key) in List::ALL.into_iter().zip(["1", "2", "3"]) {
            lists = lists.item(w(l.name()), format!("list:{}", l.word())).english(l.name()).shortcut(alt(key)).checked(list == l).enabled(mail && !self.at.is_search());
        }
        let opens = Menu::new(w("Open Mail"))
            .item(w("Beside the List"), "open-mail:beside")
            .english("Beside the List")
            .checked(!s.over)
            .item(w("Over the List"), "open-mail:over")
            .english("Over the List")
            .shortcut(alt("4"))
            .checked(s.over);
        let mut groups = Menu::new(w("Groups"));
        for g in [Group::Notifications, Group::Newsletters] {
            groups = groups.item(say!("{} in One Line", acts::kind(g)), format!("full:{}", acts::kind_word(g))).checked(!s.full.iter().any(|f| f == acts::kind_word(g)));
        }
        let mut first = Menu::new(w("Priority Shows"));
        for n in settings::FIRST {
            first = first.item(if n == 0 { w("All") } else { SharedString::from(figure(n)) }, format!("first:{n}")).checked(s.first == n);
        }
        let groups = groups
            .item(w("Invitations in One Line"), "invitations")
            .english("Invitations in One Line")
            .checked(s.invitations)
            .separator()
            .item(w("Always Under Today"), "under-today")
            .english("Always Under Today")
            .checked(s.under_today)
            .separator()
            .submenu(first)
            .item(w("People with Priority…"), "priority-people")
            .english("People with Priority…");
        let mut sides = Menu::new(w("Sidebar"));
        for (side, word, name) in [(Side::Full, "full", "Full"), (Side::Strip, "strip", "Narrow"), (Side::Hidden, "hidden", "Hidden")] {
            sides = sides.item(w(name), format!("sidebar:{word}")).english(name).checked(s.side == side);
        }
        let sides = sides.separator().item(w("Switch"), "sidebar").english("Switch").key("s").detail(s.key_of("sidebar"));
        let mut single = Menu::new(w("Single Keys"));
        for k in Keys::ALL {
            single = single.item(w(k.name()), format!("keys-like:{}", k.word())).english(k.name()).checked(s.keys == k);
        }
        let single = single.separator().item(w("Single Keys Do Things"), "letters").english("Single Keys Do Things").checked(s.letters);
        let mut lines = Menu::new(w("Preview Lines"));
        for n in 1..=3 {
            lines = lines.item(n.to_string(), format!("lines:{n}")).checked(s.lines == n);
        }
        let mut labels = Menu::new(w("Labels in the List")).item(w("Show Labels"), "labels").english("Show Labels").checked(s.labels);
        for (n, (account, id, name, on)) in list::labels_here(self).into_iter().take(30).enumerate() {
            labels = if n == 0 { labels.separator() } else { labels };
            labels = labels.item(name, format!("label-in-list:{}", settings::label_word(&account, &id))).checked(on).enabled(s.labels);
        }
        let mut pictures = Menu::new(w("Pictures from the Internet"));
        for (to, word, name) in [(Pictures::Ask, "ask", "Ask for Each Sender"), (Pictures::Known, "known", "Show for Senders I Know"), (Pictures::Always, "always", "Always Show")] {
            pictures = pictures.item(w(name), format!("pictures:{word}")).english(name).checked(s.pictures == to);
        }
        // (⌘ with these keys zooms the mail that is read. Olo gives them to
        // any command that is called "bigger" or "smaller".)
        let size = sized().text();
        let mut text = Menu::new(w("Text Size"))
            .item(w("Bigger Text"), "text-size:more")
            .english("Bigger Text")
            .shortcut(alt("="))
            .enabled(size < sizes::MOST_TEXT)
            .item(w("Smaller Text"), "text-size:less")
            .english("Smaller Text")
            .shortcut(alt("-"))
            .enabled(size > sizes::LEAST_TEXT)
            .item(w("Usual Text Size"), "text-size:usual")
            .english("Usual Text Size")
            .shortcut(alt("0"))
            .enabled(size != sizes::USUAL_TEXT)
            .separator();
        for n in sizes::LEAST_TEXT..=sizes::MOST_TEXT {
            text = text.item(say!("{} Points", n), format!("text-size:{n}")).checked(size == n);
        }
        let mut air = Menu::new(w("Spacing"));
        for (sp, name) in Spacing::ALL.into_iter().zip(["Compact", "Standard", "Roomy"]) {
            air = air.item(w(name), format!("spacing:{}", sp.word())).english(name).checked(sized().spacing == sp);
        }
        let look = Menu::new(w("View"))
            .submenu(lists)
            .submenu(opens)
            .submenu(groups)
            .submenu(sides)
            .submenu(lines)
            .submenu(labels)
            .submenu(pictures)
            .separator()
            .item(w("Zoom In on This Sender"), "zoom-in")
            .english("Zoom In on This Sender")
            .key("=")
            .enabled(shows)
            .item(w("Zoom Out on This Sender"), "zoom-out")
            .english("Zoom Out on This Sender")
            .key("-")
            .enabled(shows)
            .item(w("Usual Size"), "zoom-usual")
            .english("Usual Size")
            .key("0")
            .enabled(shows)
            .item(w("All Addresses"), "all-addresses")
            .english("All Addresses")
            .checked(self.reader.is_full())
            .enabled(shows);
        let look = reader::fold_items(self, look)
            .item(w("Darken This Mail"), "night")
            .english("Darken This Mail")
            .checked(self.reader.night)
            .enabled(shows && self.reader.conv.as_ref().is_some_and(|c| c.messages.iter().any(|m| m.body.as_ref().is_some_and(|b| b.designed))))
            .separator()
            .submenu(text)
            .submenu(air)
            .item(w("Animations"), "animations")
            .english("Animations")
            .checked(s.animations)
            .submenu(single);
        let mut message = self.about(may, mail, cx);
        // (After Done. Not in the menu of a right click, where a group has it
        // already.)
        if let Some(at) = message.items.iter().position(|i| matches!(i, MenuItem::Action(a) if a.command == "done")) {
            let all = Menu::new("").item(w("Mark All Done"), "group-done").english("Mark All Done").enabled(mail && list::ticks(self) && self.group_here().is_some());
            let mut all = if s.keys == Keys::Spark { all.shift_key("e") } else { all };
            message.items.insert(at + 1, all.items.remove(0));
        }
        vec![file, edit, message, to, undo_send(look.separator(), s)]
    }

    /// The menu Message: everything for what is chosen.
    pub fn about(&self, may: bool, mail: bool, cx: &WindowCx) -> Menu {
        let on = self.on();
        let may = may && acts::may(&on, &self.book);
        let (some, one) = (mail && !on.is_empty(), mail && on.len() == 1);
        let rows: Vec<_> = on.iter().filter_map(|o| Some((o, self.row(&o.id)?))).collect();
        let priority = !rows.is_empty() && rows.iter().all(|(_, r)| r.group == Group::Priority);
        let who = self.whose();
        let chosen = (who.len() == 1).then(|| self.book.choices.senders.get(&who[0]).cloned().unwrap_or_default());
        let shows = one && self.reader.id.as_ref() == on.first().map(|o| &o.id);
        let menu = reader::answer_items(self, Menu::new(w("Message")), may && one, cx);
        let muted = self.reader.conv.as_ref().is_some_and(|c| shows && c.muted);
        menu_of(
            menu,
            &on,
            &self.at,
            About { one: self.one(), muted, priority, chosen: chosen.as_ref(), keys: self.settings.single(), gmail: self.book.any_google() },
            may && some,
            some,
            one,
            self.in_inbox(),
        )
    }

    /// What a right click and “…” have of it.
    pub fn short_menu(&self, cx: &WindowCx) -> Menu {
        short(self.about(true, true, cx))
    }

    /// Whether there is anything to be done with: mail in the inbox.
    /// The group that the person is in: its page, its line, or a mail of it
    /// where it is open in the list.
    fn group_here(&self) -> Option<Group> {
        self.only.or_else(|| match self.spot.as_ref()? {
            Spot::Kind(g) => Some(*g),
            Spot::Mail(id) => self.row(id).map(|r| r.group).filter(|g| self.list_kind() == List::Focused && self.open.contains(g)),
        })
    }

    pub fn in_inbox(&self) -> bool {
        let waits = matches!(self.at, At::Mailbox(Mailbox::Aside | Mailbox::Snoozed | Mailbox::Waiting | Mailbox::New, _));
        self.at.is_inbox() || waits || self.on().len() != 1 || self.reader.in_inbox(&self.book)
    }

    pub fn menu_at_point(&mut self, menu: Menu, at: Point<Pixels>, cx: &mut Cx<Self>) {
        let target = cx.messenger();
        olo_kit::menu::context_menu(cx, menu, at, move |command, _| _ = target.send(Msg::Command(command.to_owned())));
    }

    /// The window as it was, for after an upgrade.
    pub fn saved(&self) -> Saved {
        let on = if let Some(Spot::Mail(id)) = &self.spot { Some((id.account.to_string(), id.thread)) } else { None };
        Saved { at: self.at.word(), on, open: self.mail, kind: self.only.map(|g| acts::kind_word(g).into()) }
    }

    /// How many are marked, in words.
    pub fn marked_words(&self) -> String {
        count(self.marked.len(), "1 selected", "{n} selected")
    }

    /// What stands beside the name of the place in the header.
    pub fn place_words(&self) -> String {
        match &self.at {
            At::Mailbox(_, Some(a)) => self.book.account(a).map(|a| a.name.clone()).unwrap_or_default(),
            At::Label(a, _) if self.book.several() => self.book.account(a).map(|a| a.name.clone()).unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// What moves goes on to where it is by now, and asks for the next
    /// frame while it isn't there. Nothing runs once it is.
    pub fn go_on(&mut self, cx: &mut Cx<Self>) {
        let on = self.slide.as_mut().is_some_and(|s| s.step());
        if on {
            let me = cx.view_ref();
            cx.on_next_frame(move |cx| me.update(cx, |_: &mut Main, cx| cx.invalidate()));
        } else {
            self.slide = None;
        }
    }

    /// Whether a row is under Priority, for its ground in the Simple List.
    pub fn is_priority(&self, item: usize, under: Under) -> bool {
        under == Under::Day && self.at.is_inbox() && self.laid.items.get(item).is_some_and(|i| i.e.group == Group::Priority)
    }
}

/// ⌥⌘ and a key.
pub fn alt(key: &str) -> Shortcut {
    Shortcut { alt: true, ..Shortcut::command(olo_kit::keys::evdev(key)) }
}

/// What every window's first menu begins with. (`Menu::app_items` names an
/// app that isn't one of Olo's by its ID.)
pub fn first_items(menu: Menu) -> Menu {
    shortcuts_item(about_item(menu))
}

fn about_item(menu: Menu) -> Menu {
    menu.item(say!("About {}", "Mailroom"), ABOUT).english("About Mailroom")
}

fn shortcuts_item(menu: Menu) -> Menu {
    menu.separator().item(w("Keyboard Shortcuts…"), SHORTCUTS).english("Keyboard Shortcuts…")
}

/// What begins a letter, and what goes into one. In every window.
pub fn write_items(menu: Menu) -> Menu {
    let may = !hub().book().read_only;
    menu.item(w("New Mail"), "new-mail")
        .english("New Mail")
        .key("n")
        .enabled(may)
        .item(w("Signatures…"), "signatures")
        .english("Signatures…")
        .item(w("Templates…"), "templates")
        .english("Templates…")
        .submenu(keys_menu())
}

/// The keys that begin a mail whatever app is in front.
fn keys_menu() -> Menu {
    let (s, book) = (Settings::shared(), hub().book());
    let now = &s.new_key;
    let mut menu = Menu::new(w("New Mail from Anywhere")).item(w("Off"), "new-key:off").english("Off").checked(now.is_empty()).separator();
    for (n, (keys, said)) in keys::CHOICES.iter().enumerate() {
        menu = menu.item(*said, format!("new-key:{}", n + 1)).checked(now == keys).enabled(s.background);
    }
    let state = book.new_key.strip_prefix(now.as_str()).map(str::trim).filter(|_| !now.is_empty());
    match state {
        _ if !s.background => menu.separator().note(w("They need Mailroom to run with no window open.")),
        Some(keys::NO) => menu.separator().note(w("You said no to these keys. Choose them again to be asked again.")),
        Some(keys::TAKEN) => menu.separator().note(w("Another app has these keys.")),
        _ => menu,
    }
}

pub fn writes(what: &str, rest: &str) -> bool {
    match what {
        "signatures" => crate::texts::signatures(),
        "templates" => crate::texts::templates(),
        "new-key" => {
            let n = rest.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
            let Some(keys) = n.map_or((rest == "off").then_some(""), |n| Some(keys::CHOICES.get(n)?.0)) else { return false };
            // (Chosen again, the desktop asks again.)
            hub().choose(|o| o.set(keys::STATE, None));
            let mut s = Settings::shared();
            s.new_key = keys.into();
            s.save();
        }
        _ if hub().book().read_only => return false,
        _ if rest.is_empty() => crate::letter::new(),
        _ => crate::letter::link(rest),
    }
    true
}

/// How long a letter waits before it goes.
pub fn undo_send(menu: Menu, s: &Settings) -> Menu {
    let mut waits = Menu::new(w("Undo Send"));
    for n in outbox::WAITS {
        waits = waits.item(say!("{} seconds", n), format!("undo-send:{n}")).checked(s.undo_send == n);
    }
    menu.submenu(waits)
}

pub fn set_undo_send(rest: &str) -> bool {
    let Some(n) = rest.parse().ok().filter(|n| outbox::WAITS.contains(n)) else { return false };
    let mut s = Settings::shared();
    s.undo_send = n;
    s.save();
    true
}

/// What happens to mail of someone who never wrote before: everywhere, and
/// in the accounts that differ.
fn new_menu(b: &Book) -> Menu {
    let names = |m: Menu, now: Option<Hold>, account: &str| {
        let mut m = m;
        for (h, word, name) in [(Hold::Hold, "hold", "Hold"), (Hold::Notify, "notify", "Hold and Notify"), (Hold::Off, "off", "Don’t Hold")] {
            m = m.item(w(name), if account.is_empty() { format!("hold-new:{word}") } else { format!("hold-new:{word}:{account}") }).english(name).checked(now == Some(h));
        }
        m
    };
    let mut menu = names(Menu::new(w("New Senders")), Some(b.choices.hold), "");
    if b.several() {
        menu = menu.separator();
        for a in b.ready() {
            let own = b.choices.holds.get(&a.key).copied();
            let of = names(Menu::new(a.name.clone()), own, &a.key);
            menu = menu.submenu(of.separator().item(w("As for All Accounts"), format!("hold-new:usual:{}", a.key)).english("As for All Accounts").checked(own.is_none()));
        }
    }
    menu
}

fn hold_new(b: &Book, rest: &str) -> bool {
    let (word, account) = rest.split_once(':').unwrap_or((rest, ""));
    let to = match word {
        "hold" => Some(Hold::Hold),
        "notify" => Some(Hold::Notify),
        "off" => Some(Hold::Off),
        "usual" => None,
        _ => return false,
    };
    if account.is_empty() {
        let Some(to) = to else { return false };
        hub().choose(move |own| own.set_hold(to));
        return true;
    }
    let Some(a) = b.account(account) else { return false };
    let (address, set) = (a.key.clone(), own::Settings { hold: to, ..a.set.clone() });
    hub().choose(move |own| own.set_account(&address, &set));
    true
}

/// What the menu knows about the conversations that it is for.
pub struct About<'a> {
    pub one: Option<More>,
    pub muted: bool,
    pub priority: bool,
    /// What the person chose for their one sender.
    pub chosen: Option<&'a Choice>,
    /// The single keys, when they do something.
    pub keys: Option<Keys>,
    /// There is an account at Google. What only Gmail has isn't there for who
    /// has none.
    pub gmail: bool,
}

/// What can be done to these conversations, as a menu: all of it, for the
/// menu bar and ⌘K. (`short` is what a right click has.)
#[allow(clippy::too_many_arguments)]
pub fn menu_of(menu: Menu, on: &[On], at: &At, about: About, may: bool, some: bool, one: bool, inbox: bool) -> Menu {
    let About { one: which, muted, priority, chosen, keys, gmail } = about;
    let key = |command: &str| keys.map(|k| k.shown(command)).unwrap_or_default();
    let starred = acts::all(on, flag::STARRED);
    let unread = acts::any_unread(on);
    let gone = matches!(at, At::Mailbox(Mailbox::Trash | Mailbox::Spam, _));
    // (A draft by itself can only be thrown away.)
    let (any, may) = (may, may && !acts::unsent(on));
    let mut menu = menu.item(w("Open in Its Own Window"), "open-window").english("Open in Its Own Window").key("o").enabled(one).separator();
    menu = if gone {
        menu.item(w("Move to Inbox"), "to-inbox").english("Move to Inbox").keys(key("done")).enabled(may)
    } else {
        menu.item(w("Done"), "done").english("Done").keys(key("done")).enabled(may && inbox)
    };
    menu = menu
        .item(if starred { w("Remove Star") } else { w("Star") }, "toggle-star")
        .english("Star")
        .keys(key("toggle-star"))
        .enabled(may)
        .item(w("Set Aside"), "set-aside")
        .english("Set Aside")
        .keys(key("set-aside"))
        .enabled(may && !gone && !matches!(at, At::Mailbox(Mailbox::Aside, _)))
        .submenu(more::snooze_menu(which.as_ref()))
        .enabled(may && !gone)
        .item(if unread { w("Mark as Read") } else { w("Mark as Unread") }, "toggle-read")
        .english("Mark as Read")
        .keys(Some(key("toggle-read")).filter(|k| !k.is_empty()).unwrap_or_else(|| key(if unread { "read" } else { "unread" })))
        .enabled(may)
        .item(w("Label…"), "label")
        .english("Label…")
        .keys(key("label"))
        .enabled(may)
        .item(w("Move…"), "move")
        .english("Move…")
        .keys(key("move"))
        .enabled(may);
    if !gone && !at.is_inbox() {
        menu = menu.item(w("Move to Inbox"), "to-inbox").english("Move to Inbox").enabled(may && !(one && inbox));
    }
    menu = menu
        .item(if muted { w("Unmute") } else { w("Mute") }, "toggle-mute")
        .english("Mute")
        .keys(key("toggle-mute"))
        .enabled(may && !gone)
        .separator()
        .item(w("Spam"), "spam")
        .english("Spam")
        .keys(key("spam"))
        .enabled(may && !matches!(at, At::Mailbox(Mailbox::Spam, _)))
        .item(w("Delete"), "trash")
        .english("Delete")
        .key("backspace")
        .enabled(any && !matches!(at, At::Mailbox(Mailbox::Trash, _)))
        .separator()
        .item(w("Make a Task…"), "task")
        .english("Make a Task…")
        .keys(key("task"))
        .enabled(one && apps::has("tickbox"))
        .item(w("New Event…"), "event")
        .english("New Event…")
        .keys(key("event"))
        .enabled(one && apps::has("datebook"))
        .separator()
        .item(w("Sender…"), "sender")
        .english("Sender…")
        .keys(key("sender"))
        .enabled(one && which.as_ref().is_some_and(|o| o.who.is_some()));
    let google = which.as_ref().is_some_and(|o| Kind::of(&o.id.account) == Kind::Google);
    if on.iter().all(|o| o.is(flag::NEW)) && some {
        menu = menu.item(w("Accept This Sender"), "accept").english("Accept This Sender");
    }
    menu = menu.item(w("Unsubscribe…"), "unsubscribe").english("Unsubscribe…").enabled(one);
    menu = if chosen.is_some_and(Choice::is_blocked) {
        menu.item(w("Unblock This Sender"), "unblock").english("Unblock This Sender").enabled(may)
    } else {
        menu.item(w("Block This Sender"), "block").english("Block This Sender").enabled(may)
    };
    if gmail {
        menu = menu
            .item(w("Block in Gmail Too"), "block-there")
            .english("Block in Gmail Too")
            .enabled(may && one && google)
            .item(w("Filter Mail Like This…"), "filter")
            .english("Filter Mail Like This…")
            .enabled(may && one && google && which.as_ref().is_some_and(|o| o.who.is_some()));
    }
    let mut group = Menu::new(w("This Sender Goes To"));
    let now = chosen.map(|c| if c.priority { Some(Group::Priority) } else { c.group });
    for g in Group::ALL {
        group = group.item(acts::kind(g), format!("group:{}", acts::kind_word(g))).checked(now == Some(Some(g)));
    }
    group = group.separator().item(w("As the Rules Have It"), "group:rules").english("As the Rules Have It").checked(now == Some(None));
    let three = |title, word: &str, of: fn(&Choice) -> Option<bool>, names: [&'static str; 3]| {
        let now = chosen.map(of);
        let mut m = Menu::new(w(title));
        for (name, rest, is) in [(names[0], "always", Some(true)), (names[1], "never", Some(false)), (names[2], "usual", None)] {
            m = m.item(w(name), format!("{word}:{rest}")).english(name).checked(now == Some(is));
        }
        m
    };
    let pictures = three("Pictures of This Sender", "pictures-sender", |c| c.pictures, ["Always Show", "Never Show", "As in View"]);
    let notes = three("Notify of This Sender", "notify-sender", |c| c.notify, ["Always", "Never", "As for Its Group"]);
    menu = menu
        .item(if priority { w("Remove Priority from This Mail") } else { w("Give This Mail Priority") }, if priority { "priority-mail:no" } else { "priority-mail" })
        .english("Give This Mail Priority")
        .keys(key("toggle-priority"))
        .enabled(some)
        .submenu(group)
        .enabled(some)
        .submenu(pictures)
        .enabled(some)
        .submenu(notes)
        .enabled(some)
        .separator();
    if gmail {
        menu = menu
            .item(w("Open in Gmail"), "gmail")
            .english("Open in Gmail")
            .enabled(one && google)
            .item(w("Copy Link to This Mail"), "copy-link")
            .english("Copy Link to This Mail")
            .enabled(one && google);
    }
    menu.item(w("Show Source"), "source")
        .english("Show Source")
        .enabled(one)
        .item(w("Save as File…"), "save-mail")
        .english("Save as File…")
        .enabled(one)
        .item(w("Print…"), "print")
        .english("Print…")
        .key("p")
        .detail(key("print"))
        .enabled(one)
}

/// The menu Message for a right click and for “…”: what is done often, and
/// the rest in two menus. What is decided about a sender for good (where
/// their mail goes, pictures, notifications) is in the sender's card.
pub fn short(mut menu: Menu) -> Menu {
    fn is(i: &MenuItem, command: &str) -> bool {
        match i {
            MenuItem::Action(a) => a.command == command,
            MenuItem::Submenu(m) => m.find_action(command).is_some(),
            MenuItem::Separator => false,
        }
    }
    let mut all = std::mem::take(&mut menu.items);
    // (What a letter that is being written can do stays at the top.)
    let letter = all.iter().position(|i| is(i, "reply")).unwrap_or(0);
    menu.items = all.drain(..letter).collect();
    // (In Trash and Spam, Move to Inbox has the place of Done.)
    let first = if all.iter().any(|i| is(i, "done")) { "done" } else { "to-inbox" };
    let mut put = |mut to: Menu, commands: &[&str]| {
        for c in commands {
            if let Some(n) = all.iter().position(|i| is(i, c)) {
                to.items.push(all.remove(n));
            }
        }
        to
    };
    menu = put(menu, &["reply", "reply:all", "reply:forward"]).separator();
    menu = put(menu, &[first, "toggle-star", "set-aside", "snooze", "toggle-read"]).separator();
    menu = put(menu, &["label", "move", "to-inbox", "task", "event"]).separator();
    let sender = put(Menu::new(w("Sender")), &["sender"]).separator();
    let sender = put(sender, &["unsubscribe", "filter"]).separator();
    let sender = put(sender, &["block", "unblock", "block-there"]);
    let more = put(Menu::new(w("More")), &["priority-mail", "priority-mail:no", "toggle-mute"]).separator();
    let more = put(more, &["open-window", "gmail", "copy-link"]).separator();
    let more = put(more, &["source", "save-mail", "print"]);
    menu = put(menu, &["accept"]);
    for m in [sender, more] {
        let some = m.items.iter().any(|i| matches!(i, MenuItem::Action(a) if a.enabled));
        menu = menu.submenu(m).enabled(some);
    }
    put(menu.separator(), &["spam", "trash"])
}

/// What the person decides about senders and conversations, for every window
/// that has a command for it.
pub fn choose(book: &Book, what: &str, word: &str, senders: Vec<String>, threads: Vec<(String, String)>) -> bool {
    if what == "priority-mail" {
        let on = word != "no";
        let some = !threads.is_empty();
        hub().first(threads, on);
        return some;
    }
    let three = match word {
        "always" => Some(true),
        "never" => Some(false),
        _ => None,
    };
    let group = acts::kind_of(word);
    let all: Vec<(String, Choice)> = senders
        .into_iter()
        .map(|e| {
            let mut c = book.choices.senders.get(&e).cloned().unwrap_or_default();
            match what {
                "group" => (c.group, c.priority) = (group.filter(|g| *g != Group::Priority), group == Some(Group::Priority)),
                "priority-sender" => c.priority = word != "no",
                "pictures-sender" => c.pictures = three,
                _ => c.notify = three,
            }
            (e, c)
        })
        .collect();
    let some = !all.is_empty();
    hub().choose(move |own| all.iter().try_for_each(|(e, c)| own.choose(e, c)));
    some
}

/// The window with the list, for the others.
static MAIN: Mutex<Option<Messenger<Msg>>> = Mutex::new(None);

/// Has it show the conversation of a draft. False when it is closed.
pub fn show_draft(account: &str, thread: &str) -> bool {
    let main = MAIN.lock().unwrap().clone();
    main.is_some_and(|m| m.send(Msg::Draft(account.to_owned(), thread.to_owned())))
}

/// Whether the window with the list is open.
pub fn is_open() -> bool {
    MAIN.lock().unwrap().is_some()
}

/// Has the window with the list show a place. False when it is closed.
pub fn show(command: &str) -> bool {
    let main = MAIN.lock().unwrap().clone();
    main.is_some_and(|m| m.send(Msg::Front(command.to_owned())))
}

/// The windows of before an upgrade.
pub fn restore(windows: &[String]) -> Option<WindowHandle<Main>> {
    // (A mail in its own window has a state of its own.)
    let is_main = |w: &&String| serde_json::from_str::<serde_json::Value>(w).is_ok_and(|v| v.get("alone").is_none() && v.get("letter").is_none());
    windows.iter().filter(is_main).find_map(|w| serde_json::from_str(w).ok()).map(main)
}

pub fn main(saved: Saved) -> WindowHandle<Main> {
    open_window(WindowOptions::new("Mailroom", SIZE.0, SIZE.1).min_size(LEAST.0, LEAST.1).keep_size("main"), move |cx| Main::new(cx, saved))
}

impl Holds for Main {
    fn pane(&mut self) -> &mut Pane {
        &mut self.reader.pane
    }

    fn pane_ref(&self) -> &Pane {
        &self.reader.pane
    }

    fn said(said: Said) -> Msg {
        Msg::Reader(reader::Msg::Said(said))
    }

    fn sized(size: Size) -> Msg {
        Msg::Reader(reader::Msg::Sized(size))
    }

    fn on_page(&mut self, what: OnPage, cx: &mut Cx<Self>) {
        reader::on_page(self, what, cx);
    }

    fn touched(&mut self, cx: &mut Cx<Self>) {
        self.asked_for(cx);
    }
}

impl Shows for Main {
    fn reader(&mut self) -> &mut Reader {
        &mut self.reader
    }

    fn reader_ref(&self) -> &Reader {
        &self.reader
    }

    fn heard(m: reader::Msg) -> Msg {
        Msg::Reader(m)
    }

    fn book(&self) -> Arc<Book> {
        self.book.clone()
    }

    fn looked_at(&self) -> bool {
        self.active && !self.by_itself
    }

    fn now(&self) -> Zoned {
        self.now.clone()
    }

    fn does(&mut self, command: &str, cx: &mut Cx<Self>) {
        self.command(command, cx);
    }

    fn menu(&self, cx: &WindowCx) -> Menu {
        self.short_menu(cx)
    }

    fn list_at(&self) -> At {
        self.at.clone()
    }

    fn may_some(&self) -> bool {
        acts::may_sort(&self.on(), &self.book)
    }

    fn went(&mut self, done: bool, cx: &mut Cx<Self>) {
        // (A draft leaves Drafts as it is sent. The next one there is
        // another letter, which nobody asked for.)
        if matches!(self.at, At::Mailbox(Mailbox::Drafts, _)) {
            (self.spot, self.mail, self.rests) = (None, false, true);
            return self.show_spot(cx);
        }
        // (The conversation leaves the list, and the next one shows.)
        if done
            && Act::Done.leaves(&self.at)
            && let Some(id) = self.reader.id.clone()
        {
            self.leaving(&[id], None, cx);
        }
    }

    fn take_keys(&mut self, cx: &mut Cx<Self>) {
        self.focus.focus(cx);
    }

    fn menu_at(&mut self, menu: Menu, at: Point<Pixels>, cx: &mut Cx<Self>) {
        self.menu_at_point(menu, at, cx);
    }

    fn place(&self) -> Option<(usize, usize)> {
        crate::view::place_in_list(self)
    }

    fn one(&self) -> Option<More> {
        let on = self.on();
        let [one] = on.as_slice() else { return None };
        if let Some(c) = self.reader.conv.as_ref().filter(|c| c.id == one.id) {
            return Some(More::of(c));
        }
        let r = self.row(&one.id)?;
        Some(More { id: one.id.clone(), thread: r.id.clone(), subject: r.subject.clone(), who: (!r.to).then(|| r.who.clone()), words: r.first.clone(), sent: r.sent })
    }

    fn some(&self) -> bool {
        !self.on().is_empty()
    }

    fn senders(&self) -> Vec<String> {
        self.whose()
    }
}

impl View for Main {
    type Message = Msg;

    fn message(&mut self, message: Msg, cx: &mut Cx<Self>) {
        match message {
            Msg::Told(t) => self.told(t, cx),
            Msg::Most(all) => {
                self.most = all;
                cx.invalidate();
            }
            Msg::Laid(run, laid) => {
                // (An older one is on its way out already.)
                if run == self.run {
                    self.laid(*laid, cx);
                }
            }
            Msg::Words(visit, _) if visit != self.visit => {}
            Msg::Words(_, rows) => {
                for (id, r) in rows {
                    self.keep(id, r);
                }
                self.wanted.clear();
                if self.words.len() > KEPT {
                    let near: Vec<Id> = list::in_view(self).filter_map(|l| self.laid.id_at(l)).collect();
                    self.words.retain(|id, _| near.contains(id) || self.marked.contains(id));
                }
                self.want(cx);
            }
            Msg::Day => {
                // (What isn't in view is read again when it comes there.)
                let near: Vec<Id> = list::in_view(self).filter_map(|l| self.laid.id_at(l)).collect();
                self.words.retain(|id, r| r.1.invite.is_none() || near.contains(id));
                self.lay(cx);
            }
            Msg::Reader(m) => return reader::message(self, m, cx),
            Msg::Command(c) => _ = self.command(&c, cx),
            Msg::Found(run, account, found) => {
                if run == self.question {
                    self.found(account, found, cx);
                }
            }
            Msg::Service(on) => self.service = Some(on),
            Msg::Update(told) => self.update_told(told, cx),
            Msg::Links(opens, trouble) => {
                self.links = opens;
                if let Some(why) = trouble {
                    let said = say!("Mailroom couldn’t be chosen for email links: {}", why);
                    olo_kit::widgets::open_alert(cx, &w("Email Links"), "stop", &said, &[&w("OK")], |_, _| {});
                }
                cx.invalidate();
            }
            Msg::Show(at, id) => {
                self.go(at, cx);
                if let Some(id) = id {
                    self.mail = true;
                    self.reveal = Some(id.clone());
                    self.choose(Some(Spot::Mail(id)), cx);
                    self.reveal(cx);
                }
            }
            Msg::Finder(said) => finder::heard(self, said, cx),
            Msg::Draft(account, thread) => {
                cx.activate_window();
                self.show_draft(account, thread, cx);
            }
            Msg::GoesTo(who, group, at) => self.menu_at_point(list::groups_menu(&who, Some(group)), at, cx),
            Msg::Front(c) => {
                cx.activate_window();
                self.command(&c, cx);
            }
        }
        cx.invalidate();
    }

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        let did = self.run_command(command, cx);
        cx.invalidate();
        did
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        view::body(self, cx)
    }

    fn window_activated(&mut self, active: bool, cx: &mut Cx<Self>) {
        if self.active != active {
            self.active = active;
            hub().front(active);
        }
        // (The window of a letter has the keyboard now.)
        if !active {
            self.reader.heard();
        }
        if active {
            // (And again when what had it goes, as an answer does with its
            // mail. The kit's frame says the same of itself as the window
            // is made, and the last one counts.)
            self.focus.focus_if_none(cx);
            self.now = clock::now();
            if self.at.is_inbox() {
                crate::service::seen_all();
            }
            self.look_for_update(cx);
            // (Back from Preferences, maybe, where it can be chosen too.)
            if matches!(self.links, mailto::Opens::Elsewhere(_)) && self.settings.ask_links && !self.not_now {
                self.look_for_links(false, cx);
            }
            // (Back from the page where the API is turned on.)
            if self.book.accounts.iter().any(|a| a.state.why == sync::Why::Off) {
                hub().sync_now();
            }
            reader::seen_later(self, cx);
            reader::look_at_day(self, cx);
        }
    }

    fn window_closing(&mut self, cx: &mut Cx<Self>) {
        reader::lay_aside(self, cx);
        *MAIN.lock().unwrap() = None;
        if std::mem::take(&mut self.active) {
            hub().front(false);
        }
    }

    fn save_state(&mut self, cx: &mut Cx<Self>) -> Option<String> {
        reader::lay_aside(self, cx);
        serde_json::to_string(&self.saved()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every command of a menu, with those of the menus in it.
    fn commands(m: &Menu) -> Vec<String> {
        m.items
            .iter()
            .flat_map(|i| match i {
                MenuItem::Action(a) => vec![a.command.to_string()],
                MenuItem::Submenu(m) => commands(m),
                MenuItem::Separator => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn a_right_click_leaves_out_only_what_the_senders_card_has() {
        let blocked = Choice { pass: Some(false), ..Choice::default() };
        for at in [At::default(), At::Mailbox(Mailbox::Starred, None), At::Mailbox(Mailbox::Trash, None), At::Mailbox(Mailbox::Spam, None)] {
            for (priority, chosen, gmail) in [(false, None, true), (true, Some(&blocked), true), (false, None, false)] {
                let about = About { one: None, muted: false, priority, chosen, keys: Some(Keys::Gmail), gmail };
                let answers = Menu::new("Message").item("Send", "send").separator().item("Reply", "reply").item("Reply to All", "reply:all").item("Forward", "reply:forward").separator();
                let whole = menu_of(answers, &[], &at, about, true, true, true, true);
                let (mut all, mut short) = (commands(&whole), commands(&short(whole)));
                assert_eq!(short[..2], ["send", "reply"], "{at:?}");
                all.retain(|c| !["group:", "pictures-sender:", "notify-sender:"].iter().any(|w| c.starts_with(w)));
                all.sort();
                short.sort();
                assert_eq!(short, all, "{at:?}");
            }
        }
    }
}
