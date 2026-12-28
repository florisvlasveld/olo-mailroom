//! One field for finding and one for doing. Both are pop-ups over the
//! window, because nothing of the window's own can lie over a mail.
//!
//! ⌘K has every command by name, and behind Label, Move and Go what they
//! need. ⌘F has the question that the list shows the answer to: what is
//! known of it stands as tokens before the words.

use std::sync::Arc;

use jiff::{ToSpan as _, Zoned};
use mailroom_engine::{account, model::Address};
use olo_kit::{
    Bounds, Child, Corner, Cx, Element, InteractiveElement as _, IntoElement as _, KeyDownEvent, LocalWindow, Menu, Messenger, MouseButton, MouseDownEvent, MouseMoveEvent, Painter,
    ParentElement as _, Pixels, Point, ScrollHandle, SharedString, Styled as _, View, WindowKind, WindowSpec, agent, canvas, div,
    menu::MenuItem,
    point, px, size, style, theme,
    widgets::{ScrollView, TextField, TextFieldEvent, text_field},
};

use crate::{
    acts::{self, On},
    at::{At, Mailbox, last, spaced},
    hub::{Book, hub},
    marks::{self, Mark},
    outbox, people,
    settings::Settings,
    side,
    sizes::sized,
    win::{Main, Msg, Spot},
    words::{self, count, w},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Commands,
    Search,
}

pub struct Open {
    pub mode: Mode,
    window: LocalWindow<Finder>,
}

/// What the field tells its window.
pub enum Said {
    /// A command was chosen.
    Do(String),
    /// The question is this now.
    Ask(String),
    /// It is put away. Whether by Escape.
    Closed(bool),
}

/// The words of a row, and a quiet part behind them.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    mark: Option<Mark>,
    /// The colour of a label.
    tint: Option<olo_theme::Rgba>,
    /// Quiet words before the name: “From”.
    before: SharedString,
    name: SharedString,
    more: SharedString,
    keys: SharedString,
    /// It is on already: a label that all of them have.
    on: bool,
    does: Does,
}

#[derive(Debug, Clone, PartialEq)]
enum Does {
    Command(String),
    /// Puts this word into the field.
    Type(&'static str),
    /// Adds a token to the question.
    Token(String),
}

impl Row {
    fn new(mark: Option<Mark>, name: impl Into<SharedString>, does: Does) -> Row {
        Row { mark, tint: None, before: "".into(), name: name.into(), more: "".into(), keys: "".into(), on: false, does }
    }

    fn command(mark: Mark, name: impl Into<SharedString>, command: impl Into<String>) -> Row {
        Row::new(Some(mark), name, Does::Command(command.into()))
    }
}

/// A line over some of the rows.
#[derive(Debug, Clone, PartialEq)]
enum Line {
    Heading(SharedString),
    Row(Row),
    Gap,
}

pub enum FinderMsg {
    People(u64, Vec<Address>),
    /// Where this sender's mail went before.
    Went(Option<(String, String)>),
}

pub struct Finder {
    mode: Mode,
    to: Messenger<Msg>,
    book: Arc<Book>,
    now: Zoned,
    on: Vec<On>,
    /// What it is about: who, and the subject.
    about: Option<(Address, String)>,
    /// Every command of the menus, with the path to it.
    menus: Vec<Row>,
    /// Those for the conversation, in the menu's order.
    first: Vec<Row>,
    field: Child<TextField>,
    /// The parts of a question that are known, each in Gmail's words.
    tokens: Vec<String>,
    people: Vec<Address>,
    asked: u64,
    went: Option<(String, String)>,
    lines: Vec<Line>,
    chosen: Option<usize>,
    scroll: ScrollHandle,
    escaped: bool,
    done: bool,
}

const ROW: f32 = 32.0;
const HEAD: f32 = 34.0;
const FIELD: f32 = 44.0;
const HEADING: f32 = 30.0;
const GAP: f32 = 7.0;
const PAD: f32 = 6.0;
const WIDE: f32 = 560.0;
const WIDE_SEARCH: f32 = 424.0;
/// As much of the rows as shows at once.
const ROWS: f32 = 420.0;

/// Opens the field over the window.
pub fn open(v: &mut Main, mode: Mode, words: &str, cx: &mut Cx<Main>) {
    if let Some(o) = v.finder.take() {
        o.window.close(cx);
    }
    let vs = cx.viewport_size();
    let (wide, high) = (f32::from(vs.width), f32::from(vs.height));
    let on = v.on();
    let about = match on.as_slice() {
        [one] => v.row(&one.id).map(|r| (r.who.clone(), r.subject.clone())),
        _ => None,
    };
    let menus = v.menus(cx);
    let first = menus.get(2).map(|m| rows_of(m, "")).unwrap_or_default();
    let rest = menus.iter().enumerate().filter(|(n, _)| *n != 2).flat_map(|(_, m)| rows_of(m, "")).collect();
    let tokens = match (mode, &v.at) {
        (Mode::Search, At::Search(q)) => split(q),
        _ => (Vec::new(), String::new()),
    };
    let text = if mode == Mode::Search { tokens.1.clone() } else { words.to_owned() };
    let (to, book, now) = (cx.messenger(), v.book.clone(), v.now.clone());
    let w = (if mode == Mode::Search { WIDE_SEARCH } else { WIDE }).min(wide - 16.0);
    // (Under the menu bar: over the field that it takes the place of, or in
    // the middle.)
    let (x, y) = match mode {
        Mode::Search => (wide - w - 8.0, olo_kit::menu::BAR_HEIGHT + 4.0),
        Mode::Commands => (((wide - w) / 2.0).round(), (high * 0.09).round().max(olo_kit::menu::BAR_HEIGHT + 4.0)),
    };
    let anchor = Bounds { origin: point(px(x), px(y)), size: size(px(1.0), px(1.0)) };
    let spec = WindowSpec {
        kind: WindowKind::Popup { parent: cx.window_id(), anchor, corner: Corner::TopLeft, offset: point(px(0.0), px(0.0)) },
        ..WindowSpec::new(if mode == Mode::Search { words::w("Find") } else { words::w("Commands") }, w, 120.0)
    };
    let window = cx.open_window_here(spec, move |cx| {
        let hint = if mode == Mode::Search { words::w("Search all mail") } else { words::w("What do you want to do?") };
        let field = text_field(cx, |f| {
            f.name(if mode == Mode::Search { words::w("Find") } else { words::w("Command") }).hint(hint).no_controls().font_size(if mode == Mode::Search { 13.0 } else { 15.0 }).with_text(text)
        });
        cx.subscribe(&field, |f: &mut Finder, e: &TextFieldEvent, cx| match e {
            TextFieldEvent::Changed => f.typed(cx),
            TextFieldEvent::Entered => f.enter(cx),
            _ => {}
        });
        field.focus(cx);
        let mut f = Finder {
            mode,
            to,
            book,
            now,
            on,
            about,
            menus: rest,
            first,
            field,
            tokens: tokens.0,
            people: Vec::new(),
            asked: 0,
            went: None,
            lines: Vec::new(),
            chosen: None,
            scroll: ScrollHandle::new(),
            escaped: false,
            done: false,
        };
        f.field.update(cx, |f, cx| f.caret_to_end(cx));
        f.ask_where(cx);
        f.ask_people(cx);
        f.lay(cx);
        f
    });
    v.finder = window.map(|window| Open { mode, window });
    cx.invalidate();
}

/// What the field said.
pub fn heard(v: &mut Main, said: Said, cx: &mut Cx<Main>) {
    match said {
        Said::Do(command) => _ = v.command(&command, cx),
        Said::Ask(q) => {
            if q.trim().is_empty() {
                // (Nothing is looked for: the place it came from.)
                if v.at.is_search() {
                    v.end_search(cx);
                }
            } else {
                v.go(At::Search(q), cx);
            }
        }
        Said::Closed(escaped) => {
            let search = v.finder.take().is_some_and(|f| f.mode == Mode::Search);
            v.focus.focus(cx);
            if search && !escaped && v.at.is_search() && v.spot.is_none() && !v.over_list() {
                let first = (0..v.laid.lines.len()).find_map(|l| v.laid.id_at(l)).map(Spot::Mail);
                v.choose(first, cx);
            }
        }
    }
}

/// A question as its tokens and the words after them.
fn split(q: &str) -> (Vec<String>, String) {
    let (mut tokens, mut words) = (Vec::new(), Vec::new());
    for part in parts(q) {
        if token(&part) { tokens.push(part) } else { words.push(part) }
    }
    (tokens, words.join(" "))
}

/// The words of a question. What stands in quotation marks or brackets is
/// one with the word before it.
fn parts(q: &str) -> Vec<String> {
    let (mut out, mut one, mut quoted, mut deep) = (Vec::new(), String::new(), false, 0i32);
    for c in q.chars() {
        match c {
            '"' => quoted = !quoted,
            '(' | '{' if !quoted => deep += 1,
            ')' | '}' if !quoted => deep -= 1,
            c if c.is_whitespace() && !quoted && deep <= 0 => {
                if !one.is_empty() {
                    out.push(std::mem::take(&mut one));
                }
                continue;
            }
            _ => {}
        }
        one.push(c);
    }
    if !one.is_empty() {
        out.push(one);
    }
    out
}

/// Whether a word is one of those that say what they are about, with
/// something behind it.
fn token(word: &str) -> bool {
    let word = word.trim_start_matches('-');
    const NAMES: [&str; 17] = ["from", "to", "cc", "subject", "filename", "label", "in", "is", "has", "category", "after", "before", "newer_than", "older_than", "larger", "smaller", "list"];
    word.split_once(':').is_some_and(|(n, v)| NAMES.contains(&n) && !v.trim_matches('"').is_empty() && v.matches('"').count().is_multiple_of(2))
}

/// Of `from:mo` the field, its sign, and what is typed of the name.
fn person_field(word: &str) -> Option<(&'static str, Mark, &str)> {
    [("from", Mark::People), ("to", Mark::Sent), ("cc", Mark::Sent)].into_iter().find_map(|(n, k)| Some((n, k, word.strip_prefix(n)?.strip_prefix(':')?)))
}

/// What a token says.
fn token_words(t: &str) -> String {
    let (not, t) = t.strip_prefix('-').map_or((false, t), |t| (true, t));
    let (name, value) = t.split_once(':').unwrap_or(("", t));
    let v = value.trim_matches('"').trim_matches(['(', ')']);
    let said = match (name, v) {
        ("from", _) => words::fill(w("From: {}"), &[&v]),
        ("to" | "cc", _) => words::fill(w("To: {}"), &[&v]),
        ("subject", _) => words::fill(w("Subject: {}"), &[&v]),
        ("filename", _) => words::fill(w("File: {}"), &[&v]),
        ("label", _) => words::fill(w("Label: {}"), &[&spaced(v)]),
        ("has", "attachment") => w("Has a file").into(),
        ("is", "unread") => w("Unread").into(),
        ("is", "starred") => w("Starred").into(),
        ("after", _) => words::fill(w("After {}"), &[&v.replace('/', "-")]),
        ("before", _) => words::fill(w("Before {}"), &[&v.replace('/', "-")]),
        _ => t.to_owned(),
    };
    if not { words::fill(w("Not {}"), &[&said]) } else { said }
}

fn quoted(s: &str) -> String {
    let s = s.replace('"', "");
    if s.contains(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '{' | '}')) { format!("\"{s}\"") } else { s }
}

/// The items of a menu that can be chosen, one after another.
fn rows_of(menu: &Menu, path: &str) -> Vec<Row> {
    let mut out = Vec::new();
    for i in &menu.items {
        match i {
            MenuItem::Action(a) if a.enabled && !a.heading && !a.informational => {
                let command = a.command.to_string();
                let mut r = Row::new(mark_for(&command), a.label.clone(), Does::Command(command.clone()));
                match command.as_str() {
                    "label" => r.does = Does::Type("label "),
                    "move" => r.does = Does::Type("move "),
                    "go-label" => r.does = Does::Type("go "),
                    "commands" => continue,
                    _ => {}
                }
                r.keys = a.keys.clone().unwrap_or_default();
                r.on = a.checked;
                r.more = path.to_owned().into();
                out.push(r);
            }
            MenuItem::Submenu(m) => {
                let path = if path.is_empty() { m.title.to_string() } else { format!("{path} ▸ {}", m.title) };
                out.extend(rows_of(m, &path));
            }
            _ => {}
        }
    }
    out
}

fn mark_for(command: &str) -> Option<Mark> {
    Some(match command.split(':').next().unwrap_or(command) {
        "done" => Mark::Tick,
        "to-inbox" => Mark::Inbox,
        "toggle-star" => Mark::Star,
        "toggle-read" => Mark::Read,
        "label" | "favorite" => Mark::Tag,
        "move" => Mark::Move,
        "spam" => Mark::Spam,
        "trash" => Mark::Trash,
        "open-window" => Mark::Window,
        "priority-mail" | "priority-people" => Mark::Bolt,
        "group" => Mark::People,
        "pictures-sender" | "pictures" => Mark::Picture,
        "set-aside" => Mark::Aside,
        "snooze" => Mark::Clock,
        "toggle-mute" => Mark::Mute,
        "task" => Mark::Task,
        "event" | "invite" => Mark::Invite,
        "sender" | "accept" | "unblock" | "all-addresses" => Mark::Person,
        "block" | "block-there" => Mark::Block,
        "filters" | "filter" => Mark::Move,
        "unsubscribe" => Mark::Leave,
        "hold-new" => Mark::Person,
        "gmail" => Mark::Out,
        "copy-link" | "copy-markdown" => Mark::Copy,
        "source" => Mark::Page,
        "save-mail" | "print" => Mark::Files,
        "undo" | "redo" => Mark::Undo,
        "find" | "find-in-mail" => Mark::Find,
        "sync" => Mark::Check,
        "accounts" => Mark::Settings,
        "read-only" => Mark::Lock,
        "notify" | "notify-group" | "notify-account" => Mark::Bell,
        "night" => Mark::Moon,
        "sidebar" => Mark::Side,
        "go" => Mailbox::ALL.into_iter().find(|b| command == format!("go:{}", b.word())).map(side::mark_of)?,
        _ => return None,
    })
}

/// Whether every word that was typed begins a word of `said`.
pub fn fits(typed: &str, said: &str) -> bool {
    let said = said.to_lowercase();
    let mut has = said.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    let all: Vec<&str> = has.by_ref().collect();
    // (Chinese and Japanese don't put spaces between words.)
    let within = |t: &str| t.chars().any(|c| c >= '\u{2e80}') && said.contains(t);
    typed.to_lowercase().split_whitespace().all(|t| all.iter().any(|w| w.starts_with(t)) || within(t))
}

/// What a command is called elsewhere, in Gmail for one. It is found by these
/// words too.
fn also(does: &Does) -> &'static str {
    match does {
        Does::Type("label ") => "tag",
        Does::Type("move ") => "folder file",
        Does::Type(_) | Does::Token(_) => "",
        Does::Command(c) => match c.as_str() {
            "done" => "archive",
            "trash" => "bin remove",
            "spam" => "junk",
            "to-inbox" => "unarchive",
            "toggle-star" => "flag",
            "set-aside" => "later pin",
            "toggle-mute" => "ignore",
            "task" => "todo tickbox",
            "event" => "calendar appointment datebook",
            "sender" => "contact",
            "all-addresses" => "recipients headers to cc",
            "copy-markdown" => "md notes text",
            "filters" | "filter" => "rule rules sort",
            "keys" => "shortcuts keyboard",
            "sync" => "refresh reload",
            "accounts" => "settings preferences",
            "night" => "dark",
            _ => "",
        },
    }
}

impl Finder {
    fn text(&self, cx: &Cx<Self>) -> String {
        self.field.read(cx).text().to_owned()
    }

    /// The question as Gmail would have it.
    fn question(&self, cx: &Cx<Self>) -> String {
        let mut all = self.tokens.clone();
        let text = self.text(cx);
        if !text.trim().is_empty() {
            // (A blank after the last word says that it is whole.)
            all.push(text.trim_start().to_owned());
        }
        all.join(" ")
    }

    fn say(&self, said: Said) {
        self.to.send(Msg::Finder(said));
    }

    /// Where this sender's mail went before.
    fn ask_where(&self, cx: &mut Cx<Self>) {
        let (Mode::Commands, Some((who, _)), [on]) = (self.mode, &self.about, self.on.as_slice()) else { return };
        let (email, account, me) = (who.email.clone(), on.id.account.to_string(), cx.messenger());
        hub().read(move |desk| {
            let went = desk.store(&account).and_then(|s| {
                let n = s.went_to(&email).ok()??;
                let places = s.places().ok()?;
                places.get(n).map(|p| (p.id.clone(), p.name.clone()))
            });
            me.send(FinderMsg::Went(went));
        });
    }

    /// The word that may be the beginning of a name.
    fn begun(&self, cx: &Cx<Self>) -> Option<String> {
        let text = self.text(cx);
        let words = match self.mode {
            Mode::Search => text.rsplit(' ').next().unwrap_or("").to_owned(),
            Mode::Commands => text.strip_prefix("from ").unwrap_or(&text).trim().to_owned(),
        };
        // (Who is asked for by name of the field is looked up from the first letter.)
        if self.mode == Mode::Search
            && let Some((_, _, rest)) = person_field(&words)
        {
            return (!rest.is_empty()).then(|| rest.to_owned());
        }
        (words.chars().count() >= 2 && !words.contains(':')).then_some(words)
    }

    fn ask_people(&mut self, cx: &mut Cx<Self>) {
        self.asked += 1;
        let Some(begins) = self.begun(cx) else {
            self.people.clear();
            return;
        };
        let (run, me) = (self.asked, cx.messenger());
        let accounts: Vec<String> = self.book.ready().map(|a| a.key.clone()).collect();
        hub().read(move |desk| {
            let mut all: Vec<Address> = Vec::new();
            for a in accounts {
                for p in desk.store(&a).and_then(|s| s.people(&begins, 5).ok()).unwrap_or_default() {
                    if !all.iter().any(|x| x.email == p.email) {
                        all.push(p);
                    }
                }
            }
            all.truncate(5);
            me.send(FinderMsg::People(run, all));
        });
    }

    fn typed(&mut self, cx: &mut Cx<Self>) {
        if self.mode == Mode::Search {
            // A word that is whole and says what it is about is a token.
            let text = self.text(cx);
            if text.ends_with(' ') && parts(&text).iter().any(|p| token(p)) {
                let (tokens, words) = split(&text);
                self.tokens.extend(tokens);
                let words = if words.is_empty() { words } else { format!("{words} ") };
                self.field.update(cx, |f, cx| {
                    f.set_text(words, cx);
                    f.caret_to_end(cx);
                });
            }
            self.say(Said::Ask(self.question(cx)));
        }
        self.ask_people(cx);
        self.lay(cx);
    }

    /// The labels that the words fit, of the account that this is about.
    fn labels(&self, typed: &str, of: Option<&str>) -> Vec<(String, String, olo_theme::Rgba)> {
        let p = theme::palette();
        let mut all = Vec::new();
        for a in self.book.ready().filter(|a| of.is_none_or(|o| o == a.key)) {
            for (_, l) in acts::labels(&self.book, &a.key) {
                if fits(typed, &l.name) {
                    all.push((format!("{}:{}", a.key, l.id), l.name.clone(), marks::label_sign(l.colour, &p, p.document_background)));
                }
            }
        }
        // (Whose own name begins so comes before one it is in.)
        let low = typed.to_lowercase();
        all.sort_by_key(|(_, n, _)| (!last(n).to_lowercase().starts_with(&low), n.to_lowercase()));
        all
    }

    fn lay(&mut self, cx: &mut Cx<Self>) {
        self.lines = if self.mode == Mode::Search { self.suggest(cx) } else { self.commands(cx) };
        // (In a search Return without a choice closes the field, with what
        // was found under it.)
        self.chosen = (self.mode == Mode::Commands).then(|| self.lines.iter().position(|l| matches!(l, Line::Row(_)))).flatten();
        self.scroll.set_offset(cx, point(px(0.0), px(0.0)));
        // (And the line between the field and the rows.)
        let high = self.head() + if self.lines.is_empty() { 0.0 } else { 1.0 + self.rows_high().min(ROWS) };
        let wide = cx.viewport_size().width;
        if (f32::from(cx.viewport_size().height) - high).abs() > 0.5 {
            cx.resize_window(size(wide, px(high)));
        }
        cx.invalidate();
    }

    fn head(&self) -> f32 {
        FIELD + if self.mode == Mode::Commands && (self.about.is_some() || self.on.len() > 1) { HEAD } else { 0.0 }
    }

    fn rows_high(&self) -> f32 {
        if self.lines.is_empty() { 0.0 } else { self.lines.iter().map(high).sum::<f32>() + 2.0 * PAD }
    }

    fn commands(&self, cx: &Cx<Self>) -> Vec<Line> {
        let text = self.text(cx);
        let typed = text.trim_start();
        let account = self.on.first().map(|o| o.id.account.to_string());
        let one_account = self.on.iter().all(|o| Some(&*o.id.account) == account.as_deref());
        let rows = |all: Vec<Row>| all.into_iter().map(Line::Row).collect::<Vec<_>>();
        // What a command needs behind it.
        for (word, does) in [("label ", "add-label"), ("move ", "move-to")] {
            let Some(name) = typed.strip_prefix(word) else { continue };
            if !one_account {
                return vec![Line::Heading(w("Choose mail of one account for this"))];
            }
            let Some(a) = &account else { return vec![Line::Heading(w("Choose a mail first"))] };
            let mut all: Vec<Row> = Vec::new();
            for (word, name, tint) in self.labels(name, Some(a)) {
                let id = account::split(&word).1.unwrap_or_default().to_owned();
                all.push(Row { tint: Some(tint), ..Row::command(if does == "move-to" { Mark::Move } else { Mark::Tag }, spaced(&name), format!("{does}:{id}")) });
            }
            // (Where such mail went before, first.)
            if let Some((id, name)) = self.went.as_ref().filter(|_| does == "move-to" && typed.trim_end() == "move") {
                all.retain(|r| r.does != Does::Command(format!("move-to:{id}")));
                all.insert(0, self.went_row(id, name));
            }
            // (Two that differ by their capitals alone don't exist anywhere.)
            let new = mailroom_engine::labels::tidy(name).filter(|n| self.book.may(a) && !acts::labels(&self.book, a).iter().any(|l| l.1.name.to_lowercase() == n.to_lowercase()));
            if let Some(n) = new {
                let does = if does == "move-to" { "move-to-new" } else { "add-new-label" };
                all.push(Row::command(Mark::Plus, words::fill(w("New label “{}”"), &[&spaced(&n)]), format!("{does}:{n}")));
            }
            if all.is_empty() {
                return vec![Line::Heading(w("No label with that name"))];
            }
            return rows(all);
        }
        if let Some(when) = typed.strip_prefix("snooze ") {
            return self.moments(when);
        }
        if let Some(name) = typed.strip_prefix("go ") {
            return rows(self.places(name));
        }
        if let Some(name) = typed.strip_prefix("from ") {
            let mut all: Vec<Row> = self.people.iter().map(|p| self.mail_from(p)).collect();
            if !name.trim().is_empty() {
                all.push(Row::command(Mark::Find, words::fill(w("Mail from “{}”"), &[&name.trim()]), format!("go:search:from:{} ", quoted(name.trim()))));
            }
            return rows(all);
        }
        if typed.is_empty() {
            let mut out = Vec::new();
            if !self.first.is_empty() && !self.on.is_empty() {
                out.push(Line::Heading(if self.on.len() == 1 { w("For this conversation") } else { count(self.on.len(), "For 1 conversation", "For {n} conversations").into() }));
                let mut first: Vec<Row> = self.first.iter().filter(|r| r.more.is_empty()).cloned().collect();
                if let Some((id, name)) = &self.went {
                    let at = first.iter().position(|r| r.does == Does::Type("move ")).map_or(first.len(), |i| i + 1);
                    first.insert(at, self.went_row(id, name));
                }
                out.extend(rows(first));
                out.push(Line::Gap);
            }
            out.push(Line::Heading(w("Go to")));
            out.extend(rows(self.places("").into_iter().take(7).collect()));
            return out;
        }
        // Everything that fits: the commands, then places and people.
        let found = |r: &&Row| fits(typed, &format!("{} {} {}", r.name, r.more, also(&r.does)));
        let mut all: Vec<Row> = self.first.iter().chain(&self.menus).filter(found).cloned().collect();
        let low = typed.trim().to_lowercase();
        all.sort_by_key(|r| !r.name.to_lowercase().starts_with(&low));
        all.truncate(12);
        for mut r in self.places(typed).into_iter().take(6) {
            if !all.iter().any(|a| a.does == r.does) {
                r.before = w("Go to");
                all.push(r);
            }
        }
        if account.as_ref().is_some_and(|a| self.book.may(a)) && one_account {
            for (word, name, tint) in self.labels(typed, account.as_deref()).into_iter().take(4) {
                let id = account::split(&word).1.unwrap_or_default().to_owned();
                all.push(Row { tint: Some(tint), before: w("Label"), ..Row::command(Mark::Tag, spaced(&name), format!("add-label:{id}")) });
            }
        }
        all.extend(self.people.iter().take(3).map(|p| self.mail_from(p)));
        all.push(Row::command(Mark::Find, words::fill(w("Search all mail for “{}”"), &[&typed.trim()]), format!("go:search:{}", typed.trim())));
        rows(all)
    }

    /// When it can come back: as it was typed, or as the menu has it.
    fn moments(&self, typed: &str) -> Vec<Line> {
        if !acts::may_sort(&self.on, &self.book) {
            return vec![Line::Heading(w("Choose a mail first"))];
        }
        let times = Settings::shared().times;
        let row = |z: &Zoned, name: String| Line::Row(Row { more: words::ahead(z, &self.now).into(), ..Row::command(Mark::Clock, name, format!("snooze:@{}", z.timestamp().as_second())) });
        if !typed.trim().is_empty() {
            return match outbox::moment(typed, &self.now, &times) {
                Some(z) => vec![row(&z, w("Snooze").into())],
                None => vec![Line::Heading(w("Such as: friday 9, tomorrow, in 3 days"))],
            };
        }
        outbox::moments(&self.now, &times).iter().map(|(name, z)| row(z, name.to_string())).collect()
    }

    fn went_row(&self, id: &str, name: &str) -> Row {
        let who = self.about.as_ref().map(|a| a.0.short().to_owned()).unwrap_or_default();
        Row { more: words::fill(w("where {}’s mail went before"), &[&who]).into(), ..Row::command(Mark::Move, words::fill(w("Move to {}"), &[&spaced(name)]), format!("move-to:{id}")) }
    }

    fn mail_from(&self, p: &Address) -> Row {
        Row {
            before: w("Mail from"),
            more: if p.name.is_empty() { "".into() } else { p.email.clone().into() },
            ..Row::command(Mark::People, p.shown().to_owned(), format!("go:search:from:{} ", p.email))
        }
    }

    /// Mailboxes, labels and saved searches.
    fn places(&self, typed: &str) -> Vec<Row> {
        let mut out: Vec<Row> = Mailbox::ALL.into_iter().filter(|b| fits(typed, &b.name())).map(|b| Row::command(side::mark_of(b), b.name(), format!("go:{}", b.word()))).collect();
        if self.book.several() {
            for a in self.book.ready().filter(|a| fits(typed, &format!("{} {}", w("Inbox"), a.name))) {
                out.push(Row { more: a.name.clone().into(), ..Row::command(Mark::Inbox, w("Inbox"), format!("go:inbox:{}", a.key)) });
            }
        }
        for (word, name, tint) in self.labels(typed, None) {
            let account = self.book.account(account::split(&word).0).filter(|_| self.book.several()).map(|a| a.name.clone()).unwrap_or_default();
            out.push(Row { tint: Some(tint), more: account.into(), ..Row::command(Mark::Tag, spaced(&name), format!("go:label:{word}")) });
        }
        for s in self.book.searches.iter().filter(|s| fits(typed, &s.name)) {
            out.push(Row { more: w("saved search"), ..Row::command(Mark::Find, s.name.clone(), format!("go:search:{}", s.query)) });
        }
        out
    }

    /// What the last word may mean, and without one what is often looked
    /// for.
    fn suggest(&self, cx: &Cx<Self>) -> Vec<Line> {
        let text = self.text(cx);
        let last_word = text.rsplit(' ').next().unwrap_or("").to_owned();
        let row = |k: Mark, before: SharedString, name: String, t: String| Row { before, ..Row::new(Some(k), name, Does::Token(t)) };
        let has = |t: &str| self.tokens.iter().any(|x| x == t);
        let mut out: Vec<Row> = Vec::new();
        if last_word.is_empty() {
            for (k, name, t) in [(Mark::Unread, "Unread", "is:unread"), (Mark::Clip, "Has a file", "has:attachment"), (Mark::Star, "Starred", "is:starred")] {
                if !has(t) {
                    out.push(row(k, "".into(), w(name).into(), t.into()));
                }
            }
            if !self.tokens.iter().any(|t| t.starts_with("after:") || t.starts_with("newer_than:")) {
                let day = |z: &Zoned| z.strftime("%Y/%m/%d").to_string();
                let week = self.now.checked_sub(7.days()).unwrap_or_else(|_| self.now.clone());
                out.push(row(Mark::Clock, w("When"), w("the last 7 days").into(), format!("after:{}", day(&week))));
                out.push(row(Mark::Clock, w("When"), words::fill(w("this year, {}"), &[&self.now.year()]), format!("after:{}/01/01", self.now.year())));
            }
            return out.into_iter().map(Line::Row).collect();
        }
        if let Some((name, k, _)) = person_field(&last_word) {
            let one = |p: &Address| {
                let more = if p.name.is_empty() { "".into() } else { p.email.clone().into() };
                Line::Row(Row { more, ..row(k, w(if name == "from" { "From" } else { "To" }), p.shown().into(), format!("{name}:{}", p.email)) })
            };
            return self.people.iter().map(one).collect();
        }
        if let Some(rest) = last_word.strip_prefix("label:") {
            let one = |(_, name, tint): (_, String, _)| Line::Row(Row { tint: Some(tint), ..row(Mark::Tag, w("Label"), spaced(&name), format!("label:{}", quoted(&name))) });
            return self.labels(rest, None).into_iter().take(6).map(one).collect();
        }
        if last_word.contains(':') || last_word.chars().count() < 2 {
            return Vec::new();
        }
        for p in self.people.iter().take(3) {
            let more = if p.name.is_empty() { "".into() } else { p.email.clone().into() };
            out.push(Row { more, ..row(Mark::People, w("From"), p.shown().into(), format!("from:{}", p.email)) });
        }
        if let Some(p) = self.people.first() {
            out.push(row(Mark::Sent, w("To"), p.shown().into(), format!("to:{}", p.email)));
        }
        for (word, name, tint) in self.labels(&last_word, None).into_iter().take(2) {
            _ = word;
            out.push(Row { tint: Some(tint), ..row(Mark::Tag, w("Label"), spaced(&name), format!("label:{}", quoted(&name))) });
        }
        if let Some(y) = last_word.parse::<i16>().ok().filter(|y| (1990..=self.now.year()).contains(y)) {
            out.push(row(Mark::Clock, w("When"), y.to_string(), format!("after:{y}/01/01 before:{}/01/01", y + 1)));
        }
        let contains = words::fill(w("contains “{}”"), &[&last_word]);
        out.push(row(Mark::Page, w("Subject"), contains.clone(), format!("subject:{}", quoted(&last_word))));
        out.push(row(Mark::Clip, w("File name"), contains, format!("filename:{}", quoted(&last_word))));
        out.into_iter().map(Line::Row).collect()
    }

    fn close(&mut self, cx: &mut Cx<Self>) {
        if !std::mem::replace(&mut self.done, true) {
            self.say(Said::Closed(self.escaped));
        }
        cx.close_window();
    }

    fn enter(&mut self, cx: &mut Cx<Self>) {
        match self.chosen {
            Some(i) => self.take(i, cx),
            None if self.mode == Mode::Search => self.close(cx),
            None => {}
        }
    }

    /// Does what a row is for.
    fn take(&mut self, i: usize, cx: &mut Cx<Self>) {
        let Some(Line::Row(r)) = self.lines.get(i).cloned() else { return };
        match r.does {
            Does::Command(c) => {
                self.say(Said::Do(c));
                self.close(cx);
            }
            Does::Type(word) => {
                self.field.update(cx, |f, cx| {
                    f.set_text(word, cx);
                    f.caret_to_end(cx);
                });
                self.typed(cx);
            }
            Does::Token(t) => {
                // (It takes the place of the word it was made from.)
                let text = self.text(cx);
                let before = text.rfind(' ').map_or("", |i| &text[..=i]).to_owned();
                self.tokens.extend(parts(&t));
                self.field.update(cx, |f, cx| {
                    f.set_text(before, cx);
                    f.caret_to_end(cx);
                });
                self.typed(cx);
            }
        }
    }

    fn key(&mut self, e: &KeyDownEvent, cx: &mut Cx<Self>) {
        let k = &e.keystroke;
        let rows: Vec<usize> = (0..self.lines.len()).filter(|i| matches!(self.lines[*i], Line::Row(_))).collect();
        let at = self.chosen.and_then(|c| rows.iter().position(|r| *r == c));
        match k.key.as_str() {
            "escape" => {
                self.escaped = true;
                self.close(cx);
            }
            "down" => self.chosen = rows.get(at.map_or(0, |a| (a + 1).min(rows.len().saturating_sub(1)))).copied(),
            "up" => self.chosen = at.and_then(|a| if a == 0 { (self.mode == Mode::Commands).then_some(0) } else { Some(a - 1) }).and_then(|a| rows.get(a).copied()),
            "tab" if self.mode == Mode::Search && !rows.is_empty() => self.take(self.chosen.unwrap_or(rows[0]), cx),
            "backspace" if self.mode == Mode::Search && self.text(cx).is_empty() && !self.tokens.is_empty() => {
                self.tokens.pop();
                self.typed(cx);
            }
            "k" | "f" if k.modifiers.platform => self.close(cx),
            _ => return,
        }
        if let Some(i) = self.chosen {
            let top: f32 = PAD + self.lines[..i].iter().map(high).sum::<f32>();
            self.scroll.reveal_span(px(if i <= 1 { 0.0 } else { top }), px(top + ROW + PAD));
        }
        cx.stop_propagation();
        cx.invalidate();
    }

    fn line_at(&self, at: Point<Pixels>) -> Option<usize> {
        let b = self.scroll.bounds();
        if !b.contains(&at) {
            return None;
        }
        let mut y = f32::from(at.y - b.top() - self.scroll.offset().y) - PAD;
        self.lines.iter().position(|l| {
            y -= high(l);
            y < 0.0
        })
    }

    fn token_menu(&mut self, n: usize, at: Point<Pixels>, cx: &mut Cx<Self>) {
        let Some(t) = self.tokens.get(n).cloned() else { return };
        let (bare, not) = t.strip_prefix('-').map_or((t.as_str(), false), |b| (b, true));
        let (name, value) = bare.split_once(':').unwrap_or(("", bare));
        let mut menu = Menu::new(token_words(&t));
        if matches!(name, "from" | "to") {
            menu = menu.item(w("From"), format!("from:{value}")).checked(name == "from").item(w("To"), format!("to:{value}")).checked(name == "to").separator();
        }
        if matches!(name, "subject" | "filename") {
            menu = menu
                .item(w("Subject"), format!("subject:{value}"))
                .checked(name == "subject")
                .item(w("File Name"), format!("filename:{value}"))
                .checked(name == "filename")
                .item(w("Anywhere"), format!("={value}"))
                .separator();
        }
        let menu = menu.item(w("Everything Else"), if not { bare.to_owned() } else { format!("-{bare}") }).checked(not).separator().item(w("Remove"), "");
        let me = cx.view_ref();
        olo_kit::menu::context_menu(cx, menu, at, move |c, cx| {
            let c = c.to_owned();
            me.update(cx, move |f: &mut Finder, cx| {
                if c.is_empty() {
                    f.tokens.remove(n);
                } else if let Some(word) = c.strip_prefix('=') {
                    f.tokens.remove(n);
                    let text = format!("{} {}", word.trim_matches('"'), f.text(cx));
                    f.field.update(cx, |x, cx| x.set_text(text.trim_end().to_owned(), cx));
                } else {
                    f.tokens[n] = c;
                }
                f.typed(cx);
            });
        });
    }
}

fn high(l: &Line) -> f32 {
    match l {
        Line::Heading(_) => HEADING,
        Line::Row(_) => ROW,
        Line::Gap => GAP,
    }
}

impl View for Finder {
    type Message = FinderMsg;

    fn message(&mut self, m: FinderMsg, cx: &mut Cx<Self>) {
        match m {
            FinderMsg::People(run, all) => {
                if run != self.asked || self.people == all {
                    return;
                }
                self.people = all;
            }
            FinderMsg::Went(w) => self.went = w,
        }
        // (What was chosen with the arrow keys stays so.)
        let chosen = self.chosen.and_then(|i| self.lines.get(i).cloned());
        self.lay(cx);
        if let Some(i) = chosen.and_then(|c| self.lines.iter().position(|l| *l == c)) {
            self.chosen = Some(i);
        }
    }

    fn window_closing(&mut self, _: &mut Cx<Self>) {
        // (A press beside it closes it too.)
        if !std::mem::replace(&mut self.done, true) {
            self.say(Said::Closed(false));
        }
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let p = theme::palette();
        let search = self.mode == Mode::Search;
        let mut col = div().size_full().relative().bg(style::c(p.document_background)).flex().flex_col();
        // What it is about.
        if !search && (self.about.is_some() || self.on.len() > 1) {
            let (about, n) = (self.about.clone(), self.on.len());
            let key = style::key((about.as_ref().map(|a| (a.0.email.clone(), a.1.clone())), n));
            col = col.child(canvas(move |g, b| head(g, b, about.as_ref(), n)).paint_key(key).w_full().h(px(HEAD)).flex_shrink_0());
        }
        let mut row = div().w_full().h(px(FIELD)).flex_shrink_0().px(px(14.0)).flex().flex_row().items_center().gap(px(8.0));
        row = row.child(canvas(|g, b| marks::mark(g, Mark::Find, b.center(), style::secondary_text(&theme::palette()))).paint_key(1).w(px(marks::SIGN)).h(px(marks::SIGN)).flex_shrink_0());
        for (n, t) in self.tokens.iter().enumerate() {
            row = row.child(pill(n, token_words(t), cx));
        }
        row = row.child(div().flex_1().min_w(px(80.0)).h(px(22.0)).child(&self.field));
        col = col.child(row);
        if !self.lines.is_empty() {
            let rows = olo_kit::view_canvas::<Finder>(|f, g, b| f.paint(g, b)).key_by::<Finder>(|f| style::key((format!("{:?}", f.lines), f.chosen))).absolute().inset_0();
            let inner = div()
                .relative()
                .w_full()
                .h(px(self.rows_high()))
                .child(rows)
                .on_mouse_move(cx.listener(|f: &mut Finder, e: &MouseMoveEvent, cx| {
                    let at = f.line_at(e.position).filter(|i| matches!(f.lines[*i], Line::Row(_)));
                    if at.is_some() && at != f.chosen {
                        f.chosen = at;
                        cx.invalidate();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|f: &mut Finder, e: &MouseDownEvent, cx| {
                        if let Some(i) = f.line_at(e.position) {
                            f.take(i, cx);
                        }
                    }),
                );
            let line =
                canvas(|g, b| style::hline(g, b.left(), b.right(), b.top(), marks::ruled(&theme::palette(), theme::palette().document_background))).paint_key(2).w_full().h(px(1.0)).flex_shrink_0();
            col = col.child(line).child(div().flex_1().min_h_0().w_full().child(ScrollView::new(&self.scroll).border(false).auto_hide(true).child(inner)));
        }
        let edge = canvas(|g, b| style::frame_rect(g, style::snap(g, b), marks::line(&theme::palette()))).paint_key(3).absolute().inset_0();
        col.child(edge).capture_key_down(cx.listener(|f: &mut Finder, e: &KeyDownEvent, cx| f.key(e, cx))).into_element()
    }
}

/// The conversation that the commands are for.
fn head(g: &mut Painter, b: Bounds<Pixels>, about: Option<&(Address, String)>, n: usize) {
    let p = theme::palette();
    let b = style::snap(g, b);
    let cy = b.center().y;
    style::fill_rect(g, b, style::c(p.panel_background));
    style::hline_above(g, b.left(), b.right(), b.bottom(), marks::line(&p));
    let plain = style::PLAIN_SIZE;
    let Some((who, subject)) = about else {
        style::label(g, b.left() + px(14.0), cy, style::Align::Left, count(n, "1 conversation", "{n} conversations"), plain, marks::bold(), style::c(p.panel_text));
        return;
    };
    people::face(g, point(b.left() + px(23.0), cy), 18.0, who, None, &p);
    let at = style::label_fit(g, b.left() + px(42.0), cy, style::Align::Left, who.shown().to_owned(), plain, marks::bold(), style::c(p.panel_text), px(200.0));
    let x = at.right() + px(7.0);
    style::label_fit(g, x, cy, style::Align::Left, subject.clone(), plain, marks::plain(), style::secondary_text(&p), b.right() - px(14.0) - x);
}

fn pill(n: usize, said: String, cx: &mut Cx<Finder>) -> Element {
    let wide = (style::text_width_app(&said, 12.0, &marks::plain()).ceil() + 34.0).min(190.0);
    let name = said.clone();
    div()
        .w(px(wide))
        .h(px(22.0))
        .flex_shrink_0()
        .child(
            canvas(move |g, b| {
                let p = theme::palette();
                let b = style::snap(g, b);
                let ground = olo_theme::mix(p.document_background, p.hue(olo_theme::Hue::Blue), 0.16);
                g.paint_quad(olo_kit::fill(b, style::c(ground)).corner_radii(b.size.height / 2.0));
                let ink = style::c(p.document_text);
                style::label_fit(g, b.left() + px(10.0), b.center().y, style::Align::Left, name.clone(), 12.0, marks::plain(), ink, b.size.width - px(32.0));
                marks::mark_of(g, Mark::Down, point(b.right() - px(13.0), b.center().y), 11.0, ink);
                g.agent(agent::Node { role: "Button", name: Some(name.clone().into()), bounds: b, enabled: true, clickable: true, ..Default::default() });
            })
            .paint_key(style::key(said))
            .size_full(),
        )
        .on_mouse_down(MouseButton::Left, cx.listener(move |f: &mut Finder, e: &MouseDownEvent, cx| f.token_menu(n, e.position, cx)))
        .into_element()
}

impl Finder {
    fn paint(&self, g: &mut Painter, b: Bounds<Pixels>) {
        let p = theme::palette();
        let plain = sized().plain().min(14.0);
        let quiet = marks::quiet(&p, p.document_background);
        let mut y = b.top() + px(PAD);
        for (i, l) in self.lines.iter().enumerate() {
            let r = style::snap(g, Bounds { origin: point(b.left(), y), size: size(b.size.width, px(high(l))) });
            y += px(high(l));
            let cy = r.center().y;
            let row = match l {
                Line::Heading(said) => {
                    style::label(g, r.left() + px(14.0), cy + px(2.0), style::Align::Left, said.to_uppercase(), style::SMALL_SIZE, marks::bold(), quiet);
                    g.agent(agent::Node { role: "Heading", name: Some(said.clone()), bounds: r, enabled: true, ..Default::default() });
                    continue;
                }
                Line::Gap => {
                    style::hline(g, r.left(), r.right(), cy, marks::ruled(&p, p.document_background));
                    continue;
                }
                Line::Row(row) => row,
            };
            let on = self.chosen == Some(i);
            let ground = if on { style::selection_ground(&p, p.document_background, true) } else { p.document_background };
            let (ink, quiet) = if on { (style::c(p.list_selected_item_text), style::c(p.list_selected_item_text)) } else { (style::c(p.document_text), quiet) };
            if on {
                style::fill_rect(g, r, style::c(ground));
            }
            if let Some(k) = row.mark {
                let c = match row.tint {
                    Some(t) => style::c(olo_theme::readable(t, ground, 2.4)),
                    None => quiet,
                };
                marks::mark(g, k, point(r.left() + px(22.0), cy), c);
            }
            let mut end = r.right() - px(14.0);
            if !row.keys.is_empty() {
                let wide = style::text_width_app(&row.keys, 11.0, &marks::plain()).ceil() + 12.0;
                let k = style::snap(g, Bounds { origin: point(end - px(wide), cy - px(9.0)), size: size(px(wide), px(18.0)) });
                style::fill_rect(g, k, style::c(p.document_background));
                style::frame_rect(g, k, marks::ruled(&p, p.document_background));
                style::label(g, k.center().x, cy, style::Align::Center, row.keys.clone(), 11.0, marks::plain(), marks::quiet(&p, p.document_background));
                end = k.left() - px(8.0);
            }
            if row.on {
                marks::mark(g, Mark::Tick, point(end - px(7.0), cy), ink);
                end -= px(22.0);
            }
            let mut x = r.left() + px(40.0);
            if !row.before.is_empty() {
                x = style::label(g, x, cy, style::Align::Left, row.before.clone(), plain, marks::plain(), quiet).right() + px(8.0);
            }
            let at = style::label_fit(g, x, cy, style::Align::Left, row.name.clone(), plain, marks::plain(), ink, end - x);
            x = at.right() + px(10.0);
            if !row.more.is_empty() && end - x > px(30.0) {
                style::label_fit(g, x, cy, style::Align::Left, row.more.clone(), plain, marks::plain(), quiet, end - x);
            }
            let name = if row.before.is_empty() { row.name.to_string() } else { format!("{} {}", row.before, row.name) };
            g.agent(agent::Node {
                role: "ListItem",
                name: Some(name.into()),
                value: (!row.more.is_empty()).then(|| row.more.clone()),
                bounds: r,
                enabled: true,
                clickable: true,
                selected: Some(on),
                focused: on,
                ..Default::default()
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_in_parts() {
        let (tokens, words) = split("from:mona@studio.example has:attachment second round label:\"Clients/Boat club\" http://x");
        assert_eq!((tokens.len(), words.as_str()), (3, "second round http://x"));
        assert_eq!(tokens[2], "label:\"Clients/Boat club\"");
        assert!(!token("from:") && !token("label:\"Boat") && token("-is:unread") && !token("mona"));
        assert_eq!(token_words("-is:unread"), "Not Unread");
        assert_eq!(token_words(&tokens[2]), "Label: Clients / Boat club");
    }

    #[test]
    fn words_that_fit() {
        assert!(fits("arch", also(&Does::Command("done".into()))) && fits("fold", also(&Does::Type("move "))));
        assert!(fits("mu cl", "Clients / Museum") && fits("", "x") && !fits("seum", "Museum"));
    }
}
