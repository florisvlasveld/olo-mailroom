//! The sidebar: the mailboxes, each account's labels and the saved
//! searches. It can shrink to a strip of signs.

use std::rc::Rc;

use mailroom_engine::{
    model::{Rgb, Role, Shown},
    sync::Why,
};
use olo_kit::{
    Bounds, ClickEvent, Cx, Element, InteractiveElement as _, IntoElement as _, Menu, MouseButton, MouseDownEvent, MouseMoveEvent, Painter, ParentElement as _, Pixels, Point, ScrollHandle,
    SharedString, Styled as _, agent, canvas, div, metrics as m, point, px, size, style, theme,
    widgets::{ControlState, ScrollView, control, sidebar},
};

use olo_theme::mix;

use crate::{
    acts::{Act, On},
    at::{At, Mailbox, spaced},
    labels,
    marks::{self, Mark},
    settings::{self, Settings},
    sizes::sized,
    view::does_that,
    win::Main,
    words::{figure, w},
};

const PAD: f32 = 5.0;

/// Above the first row, which stands level with the header beside it.
fn above(high: f32) -> f32 {
    ((crate::view::HEADER - high) / 2.0).max(PAD).round()
}

const ICON_X: f32 = 14.0;
const NAME_X: f32 = 37.0;
const LEVEL: f32 = 18.0;
/// The strip of signs, and how high one stands in it.
pub const STRIP: f32 = 50.0;
const SIGN: f32 = 36.0;
/// An account's circle there, and what is left free under the last one.
const ACCOUNT: f32 = 31.0;
const UNDER: f32 = 12.0;

#[derive(Debug, Clone, PartialEq)]
enum Row {
    Place(At, Mark),
    /// The inbox of one account: its name and colour.
    Inbox(String, SharedString, usize),
    /// Spam and Trash, folded away or not.
    More(bool),
    /// Of an account's labels: its word for folding, its name and colour,
    /// and whether they are folded away.
    Heading(String, SharedString, Option<usize>, bool),
    Label {
        account: String,
        id: String,
        name: String,
        colour: Option<(Rgb, Rgb)>,
        depth: usize,
        /// It has others in it, and whether they are folded away.
        folds: Option<bool>,
    },
    Search(i64, String, String),
    /// Something about an account, under its heading.
    Says(SharedString),
}

pub struct State {
    rows: Vec<Row>,
    tops: Rc<[f32]>,
    pub hover: Option<usize>,
    pub scroll: ScrollHandle,
    /// It is drawn, as a sidebar.
    pub shown: bool,
}

impl Default for State {
    fn default() -> State {
        State { rows: Vec::new(), tops: Rc::from([PAD]), hover: None, scroll: ScrollHandle::new(), shown: false }
    }
}

/// The word under which a label's folding is remembered.
fn fold_word(account: &str, id: &str) -> String {
    format!("label:{account}:{id}")
}

pub fn mark_of(b: Mailbox) -> Mark {
    match b {
        Mailbox::Inbox => Mark::Inbox,
        Mailbox::Starred => Mark::Star,
        Mailbox::Aside => Mark::Aside,
        Mailbox::Snoozed => Mark::Clock,
        Mailbox::Waiting => Mark::Waiting,
        Mailbox::New => Mark::Person,
        Mailbox::Drafts => Mark::Draft,
        Mailbox::Sent => Mark::Sent,
        Mailbox::All => Mark::All,
        Mailbox::Spam => Mark::Spam,
        Mailbox::Trash => Mark::Trash,
    }
}

/// A label that stands by itself.
#[derive(Clone, Hash, PartialEq)]
struct Favorite {
    account: String,
    id: String,
    name: String,
    colour: Option<(Rgb, Rgb)>,
}

/// The labels that the person put there and that are still at the provider.
/// Each has the last part of its name, or all of it where another ends the
/// same.
fn favorites(v: &Main) -> Vec<Favorite> {
    let found: Vec<(&str, &mailroom_engine::model::Place)> = v
        .settings
        .favorites
        .iter()
        .filter_map(|f| {
            let (account, id) = f.split_once('/')?;
            let a = v.book.account(account)?;
            Some((a.key.as_str(), &a.places.all.iter().find(|p| p.1.id == id && p.1.role == Role::Own)?.1))
        })
        .collect();
    let last = |p: &mailroom_engine::model::Place| p.name.rsplit('/').next().unwrap_or(&p.name).to_owned();
    found
        .iter()
        .map(|(account, p)| {
            let alone = found.iter().filter(|o| last(o.1) == last(p)).count() == 1;
            Favorite { account: (*account).into(), id: p.id.clone(), name: if alone { last(p) } else { spaced(&p.name) }, colour: p.colour }
        })
        .collect()
}

/// Puts a label among the favorites, or takes it from there. In a menu it is
/// one item, that says which of the two it does.
pub fn favorite_item(v: &Main, menu: Menu, account: &str, id: &str) -> Menu {
    let Some(p) = v.book.account(account).and_then(|a| a.places.all.iter().find(|p| p.1.id == *id)) else { return menu };
    let (word, name) = (settings::label_word(account, id), spaced(&p.1.name));
    let there = v.settings.favorites.contains(&word);
    menu.item(if there { say!("Remove “{}” from Favorites", name) } else { say!("Add “{}” to Favorites", name) }, format!("favorite:{word}"))
}

pub fn lay(v: &mut Main) {
    let folded = |s: &Settings, word: &str| s.folded.iter().any(|f| f == word);
    let (s, book) = (&v.settings, &v.book);
    let several = book.several();
    let mut rows = Vec::new();
    let place = |b: Mailbox| Row::Place(At::Mailbox(b, None), mark_of(b));
    rows.push(place(Mailbox::Inbox));
    if several {
        rows.extend(book.ready().map(|a| Row::Inbox(a.key.clone(), a.name.clone().into(), a.colour)));
    }
    rows.extend([Mailbox::Starred, Mailbox::Aside, Mailbox::Snoozed, Mailbox::Waiting, Mailbox::Drafts, Mailbox::Sent, Mailbox::All].map(place));
    // (Where the person is always shows.)
    let more = folded(s, "more") && !matches!(v.at, At::Mailbox(Mailbox::Spam | Mailbox::Trash, _));
    rows.push(Row::More(more));
    if !more {
        rows.extend([Mailbox::Spam, Mailbox::Trash].map(place));
    }
    let favorites = favorites(v);
    if !favorites.is_empty() {
        let shut = folded(s, "favorites");
        rows.push(Row::Heading("favorites".into(), w("Favorites"), None, shut));
        if !shut {
            rows.extend(favorites.into_iter().map(|f| Row::Label { account: f.account, id: f.id, name: f.name, colour: f.colour, depth: 0, folds: None }));
        }
    }
    for a in book.accounts.iter().filter(|a| a.is_here()) {
        // (A label that Gmail hides is hidden here, unless it is one that
        // shows with something unread in it.)
        let shows = |n: i64, p: &mailroom_engine::model::Place| match p.shown {
            Shown::Always => true,
            Shown::WhenUnread => a.counts.iter().any(|((at, _), c)| *at == n && c.unread > 0),
            Shown::Never => false,
        };
        let mut all: Vec<&(i64, mailroom_engine::model::Place)> = a.places.all.iter().filter(|(n, p)| p.role == Role::Own && shows(*n, p)).collect();
        all.sort_by_key(|p| p.1.name.to_lowercase().replace('/', "\u{1}"));
        let says = match a.state.why {
            _ if !a.allowed => Some(w("May not be read")),
            Why::Off => Some(w("The Gmail API is off")),
            Why::SignIn => Some(w("Sign in again")),
            _ if a.trouble.is_some() => Some(w("Its copy can’t be read")),
            _ => None,
        };
        if all.is_empty() && says.is_none() {
            continue;
        }
        let word = format!("account:{}", a.key);
        let shut = folded(s, &word);
        let name = if several || says.is_some() { a.name.clone().into() } else { w("Labels") };
        rows.push(Row::Heading(word, name, several.then_some(a.colour), shut));
        rows.extend(says.map(Row::Says));
        if shut {
            continue;
        }
        // The names of the labels it is in, as far as they show.
        let mut over: Vec<(String, bool)> = Vec::new();
        for (n, (_, p)) in all.iter().enumerate() {
            while over.last().is_some_and(|o| !p.name.starts_with(&format!("{}/", o.0))) {
                over.pop();
            }
            let hidden = over.iter().any(|o| o.1);
            let has = all.get(n + 1).is_some_and(|next| next.1.name.starts_with(&format!("{}/", p.name)));
            let shut = has && folded(s, &fold_word(&a.key, &p.id));
            if !hidden {
                let name = over.last().map_or_else(|| spaced(&p.name), |o| spaced(&p.name[o.0.len() + 1..]));
                rows.push(Row::Label { account: a.key.clone(), id: p.id.clone(), name, colour: p.colour, depth: over.len(), folds: has.then_some(shut) });
            }
            over.push((p.name.clone(), shut));
        }
    }
    if !book.searches.is_empty() {
        let shut = folded(s, "searches");
        rows.push(Row::Heading("searches".into(), w("Saved Searches"), None, shut));
        if !shut {
            rows.extend(book.searches.iter().map(|x| Row::Search(x.n, x.name.clone(), x.query.clone())));
        }
    }
    let z = sized();
    let mut y = above(z.side_row());
    let mut tops = vec![y];
    for r in &rows {
        y += if matches!(r, Row::Heading(..)) { z.side_heading() } else { z.side_row() };
        tops.push(y);
    }
    (v.side.rows, v.side.tops) = (rows, tops.into());
}

fn place(r: &Row) -> Option<At> {
    match r {
        Row::Place(at, _) => Some(at.clone()),
        Row::Inbox(a, ..) => Some(At::Mailbox(Mailbox::Inbox, Some(a.clone()))),
        Row::Label { account, id, .. } => Some(At::Label(account.clone(), id.clone())),
        Row::Search(_, _, q) => Some(At::Search(q.clone())),
        _ => None,
    }
}

fn row_at(v: &Main, at: Point<Pixels>) -> Option<(usize, f32)> {
    let b = v.side.scroll.bounds();
    if !v.side.shown || !b.contains(&at) {
        return None;
    }
    let y = f32::from(at.y - b.top() - v.side.scroll.offset().y);
    let i = v.side.tops.get(1..).unwrap_or_default().partition_point(|end| *end <= y);
    (v.side.tops.first().is_some_and(|t| y >= *t) && i < v.side.rows.len()).then(|| (i, f32::from(at.x - b.left())))
}

/// The place under dragged mail.
pub fn place_at(v: &Main, at: Point<Pixels>) -> Option<At> {
    place(v.side.rows.get(row_at(v, at)?.0)?)
}

/// What it does to mail to drop it on a place. None: nothing.
fn does_there(to: &At, on: &[On]) -> Option<Act> {
    Some(match to {
        At::Mailbox(Mailbox::Inbox, _) => Act::ToInbox,
        At::Mailbox(Mailbox::Starred, _) => Act::Star(true),
        At::Mailbox(Mailbox::Aside, _) => Act::Aside,
        At::Mailbox(Mailbox::All, _) => Act::Done,
        At::Mailbox(Mailbox::Spam, _) => Act::Spam,
        At::Mailbox(Mailbox::Trash, _) => Act::Trash,
        At::Label(a, id) if on.iter().any(|o| *o.id.account == **a) => Act::Label(id.clone(), true),
        _ => return None,
    })
}

/// Mail that was dropped on a place. With `away` it leaves where it was.
pub fn drop_on(v: &mut Main, on: Vec<On>, to: &At, away: bool, cx: &mut Cx<Main>) {
    let Some(mut act) = does_there(to, &on) else { return };
    let on: Vec<On> = match to {
        At::Label(a, _) => on.into_iter().filter(|o| *o.id.account == **a).collect(),
        _ => on,
    };
    if let (Act::Label(id, _), true) = (&act, away) {
        act = Act::Move(id.clone());
    }
    v.act_on(act, on, None, cx);
}

fn figure_of(v: &Main, r: &Row) -> usize {
    match r {
        Row::Search(..) => 0,
        r => place(r).map_or(0, |at| at.number(&v.book)),
    }
}

fn paint(v: &Main, g: &mut Painter, b: Bounds<Pixels>) {
    let p = theme::palette();
    let z = sized();
    let target = v.drag.as_ref().filter(|d| d.moves).and_then(|d| Some((place_at(v, d.at)?, d))).filter(|(at, d)| does_there(at, &d.on).is_some()).map(|t| t.0);
    // (New senders are a part of the inbox.)
    let here = if matches!(v.at, At::Mailbox(Mailbox::New, _)) { At::default() } else { v.at.clone() };
    let chosen = v.side.rows.iter().position(|r| place(r).as_ref() == Some(&here));
    for (i, row) in v.side.rows.iter().enumerate() {
        let r = style::snap(g, Bounds { origin: point(b.left(), b.top() + px(v.side.tops[i])), size: size(b.size.width, px(v.side.tops[i + 1] - v.side.tops[i])) });
        let (hover, selected) = (v.side.hover == Some(i), chosen == Some(i));
        let quiet = style::secondary_text(&p);
        let right = r.right() - px(ICON_X);
        if let Row::Heading(_, name, colour, folded) = row {
            let cy = r.bottom() - px(z.side_row() / 2.0);
            let mut x = r.left() + px(ICON_X);
            if let Some(c) = colour {
                let s = style::snap_centred(g, point(x + px(5.0), marks::level(g, cy, z.small())), 9.0, 9.0);
                g.paint_quad(olo_kit::fill(s, style::c(marks::account(*c, sidebar::row_behind(&p, false, false)))).corner_radii(px(2.0)));
                x += px(16.0);
            }
            let at = style::label_fit(g, x, cy, style::Align::Left, name.to_uppercase(), z.small(), marks::bold(), quiet, right - x - px(16.0));
            if hover || *folded {
                marks::mark_of(g, if *folded { Mark::Right } else { Mark::Down }, point(at.right() + px(9.0), cy), 11.0, quiet);
            }
            g.agent(agent::Node { role: "Heading", name: Some(name.clone()), bounds: r, enabled: true, clickable: true, ..Default::default() });
            continue;
        }
        if let Some(c) = sidebar::row_ground(&p, selected, v.focused, hover && v.drag.is_none()) {
            style::fill_rect(g, r, c);
        }
        if target.is_some() && target == place(row) {
            style::frame_rect(g, r, style::c(p.control_highlight));
        }
        let ink = sidebar::row_text(&p, selected, v.focused);
        let behind = sidebar::row_behind(&p, selected, v.focused);
        let quiet = if selected { ink } else { quiet };
        // (Not the middle of what was snapped: words snap by themselves.)
        let cy = b.top() + px((v.side.tops[i] + v.side.tops[i + 1]) / 2.0);
        let level = marks::level(g, cy, z.plain());
        let sign = |x: f32| point(r.left() + px(x + marks::SIGN / 2.0), level);
        let mut x = NAME_X;
        let mut fold = None;
        let name: SharedString = match row {
            Row::Place(at, k) => {
                marks::mark(g, *k, sign(ICON_X), quiet);
                at.name(&v.book)
            }
            Row::More(folded) => {
                marks::mark(g, if *folded { Mark::Right } else { Mark::Down }, sign(ICON_X), quiet);
                w("Spam, Trash")
            }
            Row::Inbox(_, name, c) => {
                x += LEVEL;
                let s = style::snap_centred(g, point(r.left() + px(x - 14.0), level), 9.0, 9.0);
                g.paint_quad(olo_kit::fill(s, style::c(marks::account(*c, behind))).corner_radii(px(2.0)));
                name.clone()
            }
            Row::Label { name, colour, depth, folds, .. } => {
                let more = LEVEL * (*depth).min(5) as f32;
                x += more;
                let c = marks::label_sign(*colour, &p, behind);
                marks::mark(g, Mark::Tag, sign(ICON_X + more), style::c(c));
                fold = *folds;
                name.clone().into()
            }
            Row::Search(_, name, _) => {
                marks::mark(g, Mark::Find, sign(ICON_X), quiet);
                name.clone().into()
            }
            Row::Says(said) => {
                style::label_fit(g, r.left() + px(ICON_X), cy, style::Align::Left, said.clone(), z.small(), marks::plain(), quiet, right - r.left() - px(ICON_X));
                g.agent(agent::Node { role: "Label", name: Some(said.clone()), bounds: r, enabled: true, ..Default::default() });
                continue;
            }
            Row::Heading(..) => continue,
        };
        let n = figure_of(v, row);
        let mut end = right;
        if n > 0 {
            end = style::label(g, end, cy, style::Align::Right, figure(n), z.plain(), marks::plain(), quiet).left() - px(m::TIGHT);
        }
        let from = r.left() + px(x);
        if let Some(folded) = fold.filter(|f| hover || *f) {
            end -= px(14.0);
            let at = style::label_fit(g, from, cy, style::Align::Left, name.clone(), z.plain(), marks::plain(), ink, end - from);
            marks::mark_of(g, if folded { Mark::Right } else { Mark::Down }, point(at.right() + px(10.0), cy), 11.0, quiet);
            olo_kit::cut::note(g, name.clone(), at);
        } else {
            let at = style::label_fit(g, from, cy, style::Align::Left, name.clone(), z.plain(), marks::plain(), ink, end - from);
            olo_kit::cut::note(g, name.clone(), at);
        }
        g.agent(agent::Node {
            role: "ListItem",
            name: Some(name),
            value: (n > 0).then(|| n.to_string().into()),
            bounds: r,
            enabled: true,
            clickable: true,
            selected: Some(selected),
            ..Default::default()
        });
    }
}

fn key(v: &Main) -> u64 {
    let n: Vec<usize> = v.side.rows.iter().map(|r| figure_of(v, r)).collect();
    let drag = v.drag.as_ref().filter(|d| d.moves).and_then(|d| Some(place_at(v, d.at)?.word()));
    style::key((format!("{:?}", v.side.rows), n, v.at.word(), v.side.hover, v.focused, drag, v.drag.is_some(), (sized().text(), sized().spacing)))
}

/// The sidebar with its words.
pub fn view(v: &mut Main, cx: &mut Cx<Main>) -> Element {
    v.side.shown = true;
    let p = theme::palette();
    let high = v.side.tops.last().copied().unwrap_or(0.0) + PAD;
    let rows = olo_kit::view_canvas::<Main>(paint).key_by::<Main>(key).absolute().inset_0();
    let inner = div()
        .relative()
        .w_full()
        .h(px(high))
        .min_h_full()
        .child(rows)
        .on_mouse_down(MouseButton::Left, cx.listener(|v: &mut Main, e: &MouseDownEvent, cx| press(v, e, cx)))
        .on_mouse_down(MouseButton::Right, cx.listener(|v: &mut Main, e: &MouseDownEvent, cx| menu(v, e, cx)))
        .on_mouse_move(cx.listener(|v: &mut Main, e: &MouseMoveEvent, cx| {
            let over = row_at(v, e.position).map(|r| r.0);
            if v.side.hover != over && e.pressed_button.is_none() {
                v.side.hover = over;
                cx.invalidate();
            }
        }))
        .on_hover(cx.listener(|v: &mut Main, on: &bool, cx| {
            if !on && v.side.hover.take().is_some() {
                cx.invalidate();
            }
        }));
    div()
        .size_full()
        .relative()
        .bg(sidebar::ground(&p))
        .child(ScrollView::new(&v.side.scroll).border(false).auto_hide(true).background(sidebar::row_behind(&p, false, false)).child(inner))
        .child(edge())
        .into_element()
}

fn edge() -> Element {
    canvas(|g, b| style::vline_left_of(g, b.right(), b.top(), b.bottom(), sidebar::edge(&theme::palette()))).paint_key(3).absolute().inset_0().into_element()
}

fn press(v: &mut Main, e: &MouseDownEvent, cx: &mut Cx<Main>) {
    v.focus.focus(cx);
    let Some((i, x)) = row_at(v, e.position) else { return };
    let row = v.side.rows[i].clone();
    let fold = |v: &Main, cx: &mut Cx<Main>, word: String| v.command_to(format!("fold:{word}"), cx);
    match &row {
        Row::More(_) => fold(v, cx, "more".into()),
        Row::Heading(word, ..) => fold(v, cx, word.clone()),
        Row::Says(_) => v.command_to("accounts".into(), cx),
        Row::Label { account, id, folds: Some(folded), name, depth, .. } => {
            // (Its small arrow, right after the name.)
            let after = NAME_X + LEVEL * (*depth).min(5) as f32 + style::text_width_app(name, sized().plain(), &marks::plain());
            if (*folded || v.side.hover == Some(i)) && (after..after + 20.0).contains(&x) {
                return fold(v, cx, fold_word(account, id));
            }
            go(v, &row, cx);
        }
        r => go(v, r, cx),
    }
}

fn go(v: &mut Main, r: &Row, cx: &mut Cx<Main>) {
    if let Some(at) = place(r) {
        v.go(at, cx);
    }
}

fn menu(v: &mut Main, e: &MouseDownEvent, cx: &mut Cx<Main>) {
    let Some((i, _)) = row_at(v, e.position) else { return };
    let menu = match &v.side.rows[i] {
        Row::Search(n, name, _) => Menu::new(name.clone()).item(w("Remove Saved Search"), format!("forget-search:{n}")),
        Row::Heading(word, name, ..) if word.starts_with("account:") => {
            let address = word.trim_start_matches("account:");
            of_account(v, name, address)
        }
        Row::Inbox(address, name, _) => of_account(v, name, address),
        Row::Label { account, id, name, .. } => {
            let Some(p) = v.book.account(account).and_then(|a| a.places.all.iter().find(|p| p.1.id == *id)) else { return };
            let word = format!("label-in-list:{}", settings::label_word(account, id));
            let menu = Menu::new(name.clone()).item(w("Show in the List"), word).english("Show in the List").checked(v.settings.lists(account, &p.1)).enabled(v.settings.labels);
            let menu = favorite_item(v, menu, account, id).separator();
            labels::items(&v.book, labels::new_item(&v.book, menu, Some(account), Some(id)), account, id)
        }
        _ => return,
    };
    v.menu_at_point(menu, e.position, cx);
}

fn of_account(v: &Main, name: &SharedString, key: &str) -> Menu {
    let menu = Menu::new(name.clone()).item(w("Name and Colour…"), format!("name-account:{key}")).item(w("Accounts…"), "accounts").separator();
    labels::new_item(&v.book, menu, Some(key), None)
}

// ---- The strip ----

/// The number on a sign of the strip.
#[derive(Clone, Copy, PartialEq, Hash)]
enum Number {
    None,
    /// So much isn't read.
    New(usize),
    /// So much waits there.
    Waits(usize),
}

/// A sign in the strip, with a number on it.
fn sign(cx: &Cx<Main>, id: String, name: SharedString, k: Mark, number: Number, on: bool, command: String) -> Element {
    let said = match number {
        Number::New(n @ 1..) | Number::Waits(n @ 1..) => SharedString::from(format!("{name}, {}", figure(n))),
        _ => name.clone(),
    };
    control(SharedString::from(id), STRIP - 1.0, SIGN, move |g, b, s: ControlState| {
        let p = theme::palette();
        let r = style::snap(g, Bounds { origin: point(b.left() + px(6.0), b.top() + px(1.0)), size: size(b.size.width - px(12.0), b.size.height - px(2.0)) });
        if let Some(c) = sidebar::row_ground(&p, on, true, s.hovered) {
            style::fill_rect(g, r, c);
        }
        if s.focused {
            style::frame_rect(g, r, style::c(p.control_highlight));
        }
        marks::mark_of(g, k, r.center(), 16.0, if on { sidebar::row_text(&p, true, true) } else { style::secondary_text(&p) });
        badge(g, r, number, &p);
    })
    .look((k, number, on))
    .focusable()
    .agent("Button", said, Some(on))
    .tip(name)
    .on_click(does_that(cx, command))
    .into_element()
}

/// How many, in the corner of a sign that is at `r`.
fn badge(g: &mut Painter, r: Bounds<Pixels>, number: Number, p: &olo_theme::Palette) {
    let (Number::New(n @ 1..) | Number::Waits(n @ 1..)) = number else { return };
    let said = if n > 99 { "99+".into() } else { n.to_string() };
    let wide = (style::text_width_app(&said, 9.0, &marks::bold()) + 8.0).max(14.0).ceil();
    let at = style::snap(g, Bounds { origin: point(r.right() - px(wide - 1.0), r.top() + px(1.0)), size: size(px(wide), px(14.0)) });
    let (ground, ink) = if matches!(number, Number::New(_)) {
        let ground = marks::accent(p, [255, 255, 255, 255]);
        (ground, olo_theme::readable([255, 255, 255, 255], ground, 4.5))
    } else {
        let ground = mix(sidebar::row_behind(p, false, false), p.document_text, 0.2);
        (ground, olo_theme::readable(p.document_text, ground, 4.5))
    };
    g.paint_quad(olo_kit::fill(at, style::c(ground)).corner_radii(px(7.0)));
    style::label(g, at.center().x, at.center().y, style::Align::Center, said, 9.0, marks::bold(), style::c(ink));
}

/// A label's sign there: the first letter of its name, in its colours.
fn square(cx: &Cx<Main>, f: &Favorite, unread: usize, on: bool, command: String) -> Element {
    let (name, colour) = (SharedString::from(f.name.clone()), f.colour);
    let letter = f.name.chars().find(|c| c.is_alphanumeric()).unwrap_or('?').to_uppercase().to_string();
    let said = if unread > 0 { SharedString::from(format!("{name}, {}", figure(unread))) } else { name.clone() };
    let look = (f.clone(), unread, on);
    control(SharedString::from(format!("strip-label-{}-{}", f.account, f.id)), STRIP - 1.0, SIGN, move |g, b, s: ControlState| {
        let p = theme::palette();
        let r = style::snap(g, Bounds { origin: point(b.left() + px(6.0), b.top() + px(1.0)), size: size(b.size.width - px(12.0), b.size.height - px(2.0)) });
        if let Some(c) = sidebar::row_ground(&p, on, true, s.hovered) {
            style::fill_rect(g, r, c);
        }
        if s.focused {
            style::frame_rect(g, r, style::c(p.control_highlight));
        }
        let sign = marks::label_sign(colour, &p, sidebar::row_behind(&p, on, true));
        let at = style::snap_centred(g, r.center(), 20.0, 20.0);
        g.paint_quad(olo_kit::fill(at, style::c(sign)).corner_radii(px(4.0)));
        style::label(g, at.center().x, at.center().y, style::Align::Center, letter.clone(), 11.0, marks::bold(), style::c(olo_theme::readable([255, 255, 255, 255], sign, 4.5)));
        badge(g, r, Number::New(unread), &p);
    })
    .look(look)
    .focusable()
    .agent("Button", said, Some(on))
    .tip(name)
    .on_click(does_that(cx, command))
    .into_element()
}

/// The same places as signs under each other. `find`: the way to search is
/// here, when the header has none.
pub fn strip(v: &mut Main, high: f32, cx: &mut Cx<Main>) -> Element {
    v.side.shown = false;
    let p = theme::palette();
    let mut col = div().w_full().flex_1().min_h_0().overflow_hidden().pt(px(above(SIGN))).flex().flex_col();
    // (As many as there is room for. The last sign has them all.)
    let accounts = if v.book.several() { v.book.ready().count() } else { 0 };
    let below = SIGN * 2.0 + accounts as f32 * ACCOUNT + UNDER;
    let fit = ((high - above(SIGN) - below) / SIGN).max(0.0) as usize;
    let boxes = [Mailbox::Inbox, Mailbox::Starred, Mailbox::Aside, Mailbox::Snoozed, Mailbox::Waiting, Mailbox::Drafts, Mailbox::Sent, Mailbox::All];
    for b in boxes.into_iter().take(fit) {
        let on = matches!(&v.at, At::Mailbox(x, _) if *x == b || b == Mailbox::Inbox && *x == Mailbox::New);
        let n = At::Mailbox(b, None).number(&v.book);
        let number = match b {
            Mailbox::Inbox => Number::New(n),
            Mailbox::Aside => Number::Waits(n),
            _ => Number::None,
        };
        col = col.child(sign(cx, format!("strip-{}", b.word()), b.name(), mark_of(b), number, on, format!("go:{}", b.word())));
    }
    let favorites = favorites(v);
    let room = fit.saturating_sub(boxes.len());
    for f in favorites.iter().take(room) {
        let at = At::Label(f.account.clone(), f.id.clone());
        col = col.child(square(cx, f, at.number(&v.book), v.at == at, format!("go:{}", at.word())));
    }
    let on = matches!(&v.at, At::Label(a, id) if !favorites.iter().take(room).any(|f| f.account == *a && f.id == *id));
    let labels = cx.listener(|v: &mut Main, e: &ClickEvent, cx| {
        let menu = places_menu(v);
        v.menu_at_point(menu, e.position(), cx);
    });
    let name = w("Labels and More");
    let tag = control("strip-labels", STRIP - 1.0, SIGN, move |g, b, s: ControlState| {
        let p = theme::palette();
        let r = style::snap(g, Bounds { origin: point(b.left() + px(6.0), b.top() + px(1.0)), size: size(b.size.width - px(12.0), b.size.height - px(2.0)) });
        if let Some(c) = sidebar::row_ground(&p, on, true, s.hovered) {
            style::fill_rect(g, r, c);
        }
        if s.focused {
            style::frame_rect(g, r, style::c(p.control_highlight));
        }
        marks::mark_of(g, Mark::Tag, r.center(), 16.0, if on { sidebar::row_text(&p, true, true) } else { style::secondary_text(&p) });
    })
    .look(on)
    .focusable()
    .agent("Button", name.clone(), Some(on))
    .tip(name)
    .on_click(labels);
    let mut foot = div().w_full().flex_shrink_0().pb(px(UNDER)).flex().flex_col().child(sign(cx, "strip-find".into(), w("Find"), Mark::Find, Number::None, v.at.is_search(), "find".into()));
    if v.book.several() {
        for a in v.book.ready() {
            foot = foot.child(account(cx, a, letter_of(v, a), matches!(&v.at, At::Mailbox(Mailbox::Inbox, Some(x)) if *x == a.key)));
        }
    }
    div().size_full().relative().bg(sidebar::ground(&p)).flex().flex_col().child(col.child(tag)).child(foot).child(edge()).into_element()
}

/// The first letter of an account's name. Where another account has the
/// same one, that of what follows the @, if it has no name of its own.
fn letter_of(v: &Main, a: &crate::hub::Acc) -> String {
    let first = |s: &str| s.chars().find(|c| c.is_alphanumeric()).unwrap_or('?').to_uppercase().to_string();
    let same = v.book.ready().filter(|b| first(&b.name) == first(&a.name)).count() > 1;
    match a.name.split_once('@') {
        Some((_, rest)) if same => first(rest),
        _ => first(&a.name),
    }
}

/// An account's circle, for its inbox.
fn account(cx: &Cx<Main>, a: &crate::hub::Acc, letter: String, on: bool) -> Element {
    let c = a.colour;
    let name: SharedString = a.name.clone().into();
    let look = (c, letter.clone(), on);
    control(SharedString::from(format!("strip-{}", a.key)), STRIP - 1.0, ACCOUNT, move |g, b, s: ControlState| {
        let p = theme::palette();
        let ground = sidebar::row_behind(&p, false, false);
        let colour = olo_theme::readable(marks::ACCOUNTS[c % marks::ACCOUNTS.len()], [255, 255, 255, 255], 4.5);
        marks::disc(g, b.center(), 24.0, style::c(colour));
        if on || s.hovered || s.focused {
            let r = style::snap_centred(g, b.center(), 24.0, 24.0);
            let (line, gap) = (marks::whole(g, if on { 2.0 } else { 1.0 }), marks::whole(g, 1.0));
            let out = r.size.width / 2.0 + px(gap + line);
            g.paint_sector(r.center(), out - px(line), out, 0.0, std::f32::consts::TAU, style::c(marks::account(c, ground)));
        }
        style::label(g, b.center().x, b.center().y, style::Align::Center, letter.clone(), 11.0, marks::bold(), style::c([255, 255, 255, 255]));
    })
    .look(look)
    .focusable()
    .agent("Button", name.clone(), Some(on))
    .tip(name)
    .on_click(does_that(cx, format!("go:inbox:{}", a.key)))
    .into_element()
}

/// Labels, saved searches, Spam and Trash: what the strip has no sign for.
fn places_menu(v: &Main) -> Menu {
    let mut menu = Menu::new(w("Go"));
    for a in v.book.ready() {
        let all: Vec<_> = a.places.all.iter().filter(|(_, p)| p.role == Role::Own && p.shown != Shown::Never).collect();
        if all.is_empty() {
            continue;
        }
        menu = menu.heading(if v.book.several() { a.name.clone().into() } else { w("Labels") });
        let mut all = all;
        all.sort_by_key(|p| p.1.name.to_lowercase());
        for (_, l) in all {
            let at = At::Label(a.key.clone(), l.id.clone());
            menu = menu.item(spaced(&l.name), format!("go:{}", at.word())).checked(v.at == at);
        }
        menu = menu.separator();
    }
    menu = labels::new_item(&v.book, menu, None, None).separator();
    if !v.book.searches.is_empty() {
        menu = menu.heading(w("Saved Searches"));
        for x in &v.book.searches {
            menu = menu.item(x.name.clone(), format!("go:search:{}", x.query));
        }
        menu = menu.separator();
    }
    for b in [Mailbox::Spam, Mailbox::Trash] {
        menu = menu.item(b.name(), format!("go:{}", b.word())).checked(v.at == At::Mailbox(b, None));
    }
    menu
}
