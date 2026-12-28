//! How the list looks, and what a press in it does. Rows are made as they
//! come into view and drawn again when what they show changes.

use std::{collections::HashSet, ops::Range, sync::Arc};

use mailroom_engine::{
    list::{Row, Sender},
    model::{Group, Rgb, flag},
    own::Wait,
    post::State,
    search::Query,
};
use olo_kit::{
    Bounds, ClickEvent, Cx, Element, Hsla, InteractiveElement as _, IntoElement as _, Messenger, MouseButton, MouseDownEvent, MouseMoveEvent, Painter, ParentElement as _, Pixels, Point, SharedString,
    Styled as _, WindowCx, agent, canvas, div, metrics as m, point, px, size, style, theme, tip,
    widgets::{Button, EmptyState, ScrollView},
};
use olo_theme::{Hue, Palette, Rgba, ThemeMode, mix};

use crate::{
    acts,
    at::{At, Mailbox, spaced},
    invite,
    lay::{Id, Laid, Line, Looking, Under},
    marks::{self, Mark},
    more,
    motion::{self, Slide},
    people,
    settings::List,
    sizes::sized,
    view::does_that,
    win::{Drag, Main, Msg, Spot},
    words::{self, count, figure, w},
};

const PAD: f32 = 4.0;

/// Above the first line. (A card begins at the header.)
fn pad(v: &Main) -> f32 {
    if v.at.is_new() { 0.0 } else { PAD }
}

/// The yellow box stands this far from the list's edges.
const BOX: f32 = 6.0;
const DOT_X: f32 = 14.0;
const RIGHT: f32 = 15.0;
/// Between the words of a row.
const GAP: f32 = 6.0;
/// A name begins only where it has this much room.
const LEAST_NAME: f32 = 34.0;
/// A list this wide has room for a mail in one line.
pub const ONE: f32 = 520.0;
/// The sender of a mail in one line.
const WHO: f32 = 172.0;
/// From there to what it is about.
const ABOUT: f32 = 12.0;
/// A sign that does something.
const TOOL: f32 = 22.0;

// ---- Where the lines are ----

/// A mail is one line here.
fn one(v: &Main) -> bool {
    v.settings.over && v.wide >= ONE
}

fn heights(v: &Main) -> impl Iterator<Item = f32> + use<'_> {
    let (z, one, lines, scale) = (sized(), one(v), v.settings.lines.clamp(1, 3), v.scale);
    let whole = move |p: f32| (p * scale).round().max(1.0) / scale;
    v.laid.lines.iter().enumerate().map(move |(n, l)| {
        whole(match l {
            Line::Day(_) => z.day(),
            Line::Priority(_) => z.day() + if n == 0 { 4.0 } else { 8.0 },
            Line::Mail(_, Under::New(_)) => z.stranger(),
            Line::Mail(_, u) => (if one { z.one() } else { z.row(lines) }) + if *u == (Under::Priority { last: true }) { BOX } else { 0.0 },
            Line::New(_) => z.one() + if v.laid.lines.get(n + 1).is_some_and(|l| matches!(l, Line::Priority(_))) { 4.0 } else { 0.0 },
            Line::About => 3.0 * z.line() + 16.0,
            Line::Kind(..) => {
                if one {
                    z.one()
                } else {
                    z.kind()
                }
            }
            Line::Card(..) | Line::Seen(..) => z.card(),
            Line::Here(_) | Line::There => z.day() + 4.0,
            Line::More(g, _) => z.day() + if *g == Group::Priority { BOX } else { 0.0 },
            Line::MoreThere => z.day(),
            Line::Note(_) => z.one(),
        })
    })
}

/// What names each line, whatever else about it changes.
fn keys(laid: &Laid) -> Vec<u64> {
    let one = |l: &Line| match l {
        Line::Mail(i, _) => motion::key(("mail", laid.id(*i as usize))),
        Line::Day(d) => motion::key(("day", d)),
        Line::Priority(_) => motion::key("priority"),
        Line::Kind(g, _) => motion::key(("kind", g)),
        Line::Card(g, _) => motion::key(("card", g)),
        Line::More(g, _) => motion::key(("more", g)),
        Line::Seen(..) => motion::key("seen"),
        Line::New(_) => motion::key("new"),
        l => motion::key(format!("{l:?}")),
    };
    laid.lines.iter().map(one).collect()
}

/// Longer lists change at once: what moves would be out of view.
const MOVES: usize = 2000;

/// The list has other lines than `was`.
pub fn settled(v: &mut Main, was: &Laid, same: bool, cx: &mut Cx<Main>) {
    settle(v, was, same, cx);
    if v.hover.is_none() {
        unexplain(v, cx);
    }
}

fn settle(v: &mut Main, was: &Laid, same: bool, cx: &mut Cx<Main>) {
    let old = was.lines.len() + 1;
    let tops = olo_kit::row_tops(heights(v));
    let before = std::mem::replace(&mut v.tops, tops);
    let way = v.slide.take();
    let under = v.hover.take();
    if !same {
        return;
    }
    // (A pointer that rests on a mail keeps its signs, while that mail stays
    // where it is. Else a click there would do something else.)
    v.hover = under.and_then(|l| {
        let to = v.laid.line_of(&was.id_at(l)?)?;
        ((v.tops[to] - before.get(l)?).abs() < 0.1).then_some(to)
    });
    let few = was.lines.len().max(v.laid.lines.len()) < MOVES;
    if few && motion::moves() && (v.here.is() || way.is_some()) && old == before.len() {
        let stood = keys(was).into_iter().zip(was.lines.iter().cloned()).zip(before.windows(2)).map(|((key, what), t)| motion::Row { key, high: t[1] - t[0], what }).collect();
        let now = keys(&v.laid).into_iter().zip(v.tops.windows(2)).map(|(key, t)| motion::To { key, high: t[1] - t[0], still: false }).collect();
        v.slide = Slide::on(way, stood, now, f32::from(v.scroll.bounds().size.height), v.scale);
        v.gone = was.clone();
        if v.slide.is_some() {
            v.here.forget();
            return;
        }
    }
    // What came or went above doesn't move what is looked at. At the very
    // top the newest comes into view.
    let y = -f32::from(v.scroll.offset().y);
    if y > 1.0 {
        let first = before.partition_point(|t| *t <= y - pad(v)).saturating_sub(1);
        let stays = (first..was.lines.len()).take(60).find_map(|l| Some((l, v.laid.line_of(&was.id_at(l)?)?)));
        if let Some((from, to)) = stays {
            let moved = v.tops[to] - before[from];
            if moved.abs() > 0.1 {
                v.hover = None;
                v.scroll.set_offset_once_laid_out(cx, point(px(0.0), px(-(y + moved).max(0.0))));
            }
        }
    }
}

/// The same lines at another size.
pub fn sized_again(v: &mut Main) {
    v.slide = None;
    v.tops = olo_kit::row_tops(heights(v));
}

fn high(v: &Main) -> f32 {
    let h = f32::from(v.scroll.bounds().size.height);
    if h < 1.0 { 900.0 } else { h }
}

/// The line at the top of what shows.
pub fn first_line(v: &Main) -> usize {
    let y = -f32::from(v.scroll.offset().y) - pad(v);
    v.tops.partition_point(|t| *t <= y).saturating_sub(1).min(v.laid.lines.len().saturating_sub(1))
}

/// The lines that show, and a few after them.
pub fn in_view(v: &Main) -> Range<usize> {
    let from = first_line(v);
    let y = -f32::from(v.scroll.offset().y) + high(v) * 1.5;
    let to = v.tops.partition_point(|t| *t <= y).min(v.laid.lines.len());
    from.saturating_sub(4).min(to)..to
}

fn span(v: &Main, i: usize) -> (f32, f32) {
    let at = |n: usize| pad(v) + v.tops.get(n).copied().unwrap_or(0.0);
    (at(i), at(i + 1))
}

/// Brings a line into view, with the heading over it.
pub fn reveal(v: &Main, i: usize) {
    let from = if i > 0 && v.stops_at(i - 1).is_none() { i - 1 } else { i };
    v.scroll.reveal_span(px(if from == 0 { 0.0 } else { span(v, from).0 }), px(span(v, i).1 + pad(v)));
}

pub fn leaf(v: &mut Main, down: bool, cx: &mut Cx<Main>) -> bool {
    let (y, most) = (-f32::from(v.scroll.offset().y), f32::from(v.scroll.max_offset().height));
    let by = (high(v) - 40.0).max(40.0);
    let to = if down { y + by } else { y - by };
    v.scroll.set_offset(cx, point(px(0.0), px(-to.clamp(0.0, most.max(0.0)))));
    v.want(cx);
    true
}

pub fn to_end(v: &mut Main, end: bool, cx: &mut Cx<Main>) -> bool {
    let n = v.laid.lines.len();
    let to = if end { (0..n).rev().find(|l| v.stops_at(*l).is_some()) } else { (0..n).find(|l| v.stops_at(*l).is_some()) };
    let Some(l) = to else { return false };
    let spot = v.stops_at(l);
    v.choose(spot, cx);
    reveal(v, l);
    v.want(cx);
    true
}

/// The line a point is on, and how far it is from its left.
fn line_at(v: &Main, at: Point<Pixels>) -> Option<(usize, f32)> {
    let b = v.scroll.bounds();
    if !b.contains(&at) {
        return None;
    }
    let y = f32::from(at.y - b.top() - v.scroll.offset().y) - pad(v);
    let tops = v.slide.as_ref().map_or(&v.tops, |s| &s.at.tops);
    let i = tops.get(1..).unwrap_or_default().partition_point(|end| *end <= y);
    let on = i < v.laid.lines.len() && y >= tops[i] && v.slide.as_ref().is_none_or(|s| y < tops[i] + s.at.own[i]);
    on.then(|| (i, f32::from(at.x - b.left())))
}

// ---- What a row offers ----

/// Its sign, what it says, and the command it stands for (`Act::read`).
type Tool = (Mark, &'static str, &'static str);

/// What can be done to a mail under the pointer, from right to left. The
/// left half of a row always opens the mail: in a narrow list some signs
/// stay away.
fn tools(v: &Main, id: &Id) -> Vec<Tool> {
    let (mut all, row) = (all_tools(v, id).to_vec(), v.row(id));
    for t in &mut all {
        let on = |f| row.is_some_and(|r| r.flags & f != 0);
        match t.2 {
            "star" if on(flag::STARRED) => *t = (Mark::Starred, "Remove Star", "unstar"),
            "read" if !on(flag::UNREAD) => *t = (Mark::Unread, "Mark as Unread", "unread"),
            "priority" if row.is_some_and(|r| r.group == Group::Priority) => *t = (Mark::Bolt, "Remove Priority from This Mail", "priority"),
            _ => {}
        }
    }
    let wide = f32::from(v.scroll.bounds().size.width);
    let fit = if wide < 1.0 { all.len() } else { (((wide / 2.0 - RIGHT - BOX) / TOOL).floor() as usize).max(1) };
    for least in [&["priority"][..], &["read", "unread"], &["set-aside", "to-inbox"], &["snooze"], &["star", "unstar"]] {
        if all.len() > fit {
            all.retain(|t| !least.contains(&t.2));
        }
    }
    all
}

fn all_tools(v: &Main, id: &Id) -> &'static [Tool] {
    const USUAL: &[(Mark, &str, &str)] = &[
        (Mark::Clock, "Snooze…", "snooze"),
        (Mark::Aside, "Set Aside", "set-aside"),
        (Mark::Star, "Star", "star"),
        (Mark::Read, "Mark as Read", "read"),
        (Mark::BoltOff, "Priority", "priority"),
        (Mark::Tick, "Done", "done"),
    ];
    // (That is only between the person and this computer.)
    const KEPT: &[(Mark, &str, &str)] = &[(Mark::More, "More", "menu"), (Mark::BoltOff, "Priority", "priority")];
    const ASIDE: &[(Mark, &str, &str)] =
        &[(Mark::Clock, "Snooze…", "snooze"), (Mark::Inbox, "Back to the Inbox", "to-inbox"), (Mark::Star, "Star", "star"), (Mark::Read, "Mark as Read", "read"), (Mark::Tick, "Done", "done")];
    const GONE: &[(Mark, &str, &str)] = &[(Mark::More, "More", "menu")];
    match v.at {
        At::Mailbox(Mailbox::Spam | Mailbox::Trash, _) => GONE,
        _ if !v.book.may(&id.account) => KEPT,
        _ if v.row(id).is_some_and(|r| r.flags & flag::UNSENT != 0) => GONE,
        // (Its card has buttons.)
        At::Mailbox(Mailbox::New, _) => &[],
        At::Mailbox(Mailbox::Aside | Mailbox::Snoozed, _) => ASIDE,
        _ => USUAL,
    }
}

/// Which of them `x` is on, in a row that ends at `right`.
fn tool_at(v: &Main, id: &Id, x: f32, right: f32) -> Option<usize> {
    let n = ((right - x) / TOOL).floor();
    (n >= 0.0 && (n as usize) < tools(v, id).len()).then_some(n as usize)
}

fn right_of(under: Under) -> f32 {
    if matches!(under, Under::Priority { .. }) { RIGHT + BOX } else { RIGHT }
}

/// A heading has a tick that marks all under it done.
pub fn ticks(v: &Main) -> bool {
    v.at.is_inbox() && v.at.may(&v.book)
}

// ---- Drawing ----

/// The colour and the sign of a kind.
pub fn kind_mark(g: Group) -> (Mark, Hue) {
    match g {
        Group::Priority => (Mark::Bolt, Hue::Yellow),
        Group::People => (Mark::People, Hue::Blue),
        Group::Invitations => (Mark::Invite, Hue::Green),
        Group::Notifications => (Mark::Bell, Hue::Teal),
        Group::Newsletters => (Mark::News, Hue::Orange),
    }
}

fn is_on(v: &Main, i: usize) -> bool {
    match v.laid.lines.get(i) {
        Some(Line::Mail(n, _)) => {
            let id = v.laid.id(*n as usize);
            if v.marked.is_empty() { v.spot == Some(Spot::Mail(id)) } else { v.marked.contains(&id) }
        }
        Some(Line::Kind(g, _)) => v.marked.is_empty() && v.spot == Some(Spot::Kind(*g)),
        _ => false,
    }
}

/// Where the keys are while several are marked with X.
fn is_cursor(v: &Main, i: usize) -> bool {
    v.ticking && !v.marked.is_empty() && matches!(&v.spot, Some(Spot::Mail(id)) if v.laid.line_of(id) == Some(i))
}

type Colour = Option<(Rgb, Rgb)>;

/// The labels that stand in a row: their whole names, and their colours.
fn labels(v: &Main, account: &str, row: &Row) -> Vec<(String, Colour)> {
    let Some(a) = v.book.account(account).filter(|_| v.settings.labels) else { return Vec::new() };
    row.labels.iter().filter_map(|n| a.places.get(*n)).filter(|p| v.settings.lists(account, p)).map(|p| (p.name.clone(), p.colour)).collect()
}

/// Every label that a mail in this list has: its account, its ID and its name,
/// and whether it stands in the rows.
pub fn labels_here(v: &Main) -> Vec<(String, String, String, bool)> {
    let mut on: HashSet<(Arc<str>, i64)> = HashSet::new();
    for i in 0..v.laid.items.len() {
        let id = v.laid.id(i);
        if let Some(row) = v.row(&id) {
            on.extend(row.labels.iter().map(|l| (id.account.clone(), *l)));
        }
    }
    let one = |(account, n): (Arc<str>, i64)| {
        let p = v.book.account(&account)?.places.get(n)?.clone();
        Some((account.to_string(), p.id.clone(), spaced(&p.name), v.settings.lists(&account, &p)))
    };
    let mut all: Vec<_> = on.into_iter().filter_map(one).collect();
    all.sort_by_key(|l| (l.2.to_lowercase(), l.0.clone()));
    all
}

/// Draws labels with their right side at `end`, as many as fit in `room`, and
/// how many more there are. Where they begin.
#[allow(clippy::too_many_arguments)]
fn tags(g: &mut Painter, all: &[(String, Colour)], end: Pixels, cy: Pixels, room: f32, ground: Rgba, sel: Option<Hsla>, p: &Palette) -> Pixels {
    let z = sized();
    // (Only its own name, without the label that it is in.)
    let name = |l: &str| l.rsplit('/').next().unwrap_or(l).trim().to_owned();
    let wide = |s: &str| (style::text_width_app(s, z.small(), &marks::plain()) + 12.0).ceil();
    let mut fit = 0;
    let mut used = 0.0;
    for (n, (l, _)) in all.iter().enumerate() {
        let more = if n + 1 < all.len() { wide(&format!("+{}", all.len() - n - 1)) } else { 0.0 };
        // (The first one is cut when it has to be.)
        used += wide(&name(l)) + 4.0;
        if n > 0 && used + more > room {
            break;
        }
        fit = n + 1;
    }
    let mut x = end;
    // (On one line with the larger words beside it.)
    let on = style::baseline_at(g, cy, z.plain());
    let cy = on - px(z.small() * style::CAP_HEIGHT / 2.0);
    let mut tag = |g: &mut Painter, said: String, most: f32, colour: Colour| {
        let r = Bounds { origin: point(x - px(most), cy - px(z.small() * 0.85)), size: size(px(most), px((z.small() * 1.7).round())) };
        let r = style::snap(g, r);
        let sign = marks::label_sign(colour, p, ground);
        let behind = mix(ground, sign, if p.mode == ThemeMode::Light { 0.14 } else { 0.24 });
        g.paint_quad(olo_kit::fill(r, style::c(behind)).corner_radii(px(3.0)));
        let ink = sel.unwrap_or(style::c(olo_theme::readable(mix(behind, p.document_text, 0.8), behind, 4.5)));
        style::label_on_baseline_fit(g, r.left() + px(6.0), on, style::Align::Left, said, z.small(), marks::plain(), ink, r.size.width - px(11.0));
        x = r.left() - px(4.0);
    };
    if fit < all.len() {
        let said = format!("+{}", all.len() - fit);
        let most = wide(&said);
        tag(g, said, most, None);
    }
    for (l, colour) in all[..fit].iter().rev() {
        let said = name(l);
        let most = wide(&said).min(room);
        tag(g, said, most, *colour);
    }
    x
}

fn line_key(v: &Main, i: usize) -> u64 {
    let way = v.slide.as_ref().filter(|s| i < s.at.own.len()).and_then(|s| s.stands(i)).map(|(own, strong)| (own.to_bits(), strong.to_bits()));
    let hover = v.hover == Some(i);
    let z = (sized().text(), sized().spacing, one(v), v.settings.lines);
    let may = if let Some(Line::Mail(n, _)) = v.laid.lines.get(i) { v.book.may(&v.laid.id(*n as usize).account) } else { v.at.may(&v.book) };
    let state = (is_on(v, i), is_cursor(v, i), v.focused, hover, hover.then_some(v.on_tool), may);
    let what = match v.laid.lines.get(i) {
        Some(Line::Mail(n, u)) => {
            let id = v.laid.id(*n as usize);
            let e = v.laid.items[*n as usize].e;
            let back = v.laid.back.get(&(v.laid.items[*n as usize].account, id.thread));
            let named = v.row(&id).map(|r| labels(v, &id.account, r));
            style::key((v.words.get(&id).map(|w| w.0), named, id, u, e.at, e.flags, e.group, ring(v, &v.laid, *n as usize), v.now.date(), back))
        }
        Some(Line::Kind(g, open)) => style::key((g, open, v.laid.kinds.get(g), v.laid.senders.get(g))),
        Some(l @ Line::New(_)) => style::key((format!("{l:?}"), &v.laid.strangers)),
        Some(l) => style::key(format!("{l:?}")),
        None => 0,
    };
    let next = matches!(v.laid.lines.get(i + 1), Some(Line::Mail(..)));
    let marks = if v.at.is_search() { style::key(v.at.word()) } else { 0 };
    style::key((what, state, way, z, next, marks, matches!(v.away.state, Looking::Yes)))
}

fn paint(v: &Main, g: &mut Painter, b: Bounds<Pixels>, i: usize) {
    let b = style::snap(g, b);
    let Some(line) = v.laid.lines.get(i) else { return };
    match v.slide.as_ref().filter(|s| i < s.at.own.len()).and_then(|s| s.stands(i)) {
        None => paint_line(v, &v.laid, g, b, line, Some(i)),
        Some((own, strong)) => motion::partly(g, b, own, strong, theme::palette().document_background, |g| {
            let b = Bounds { origin: b.origin, size: size(b.size.width, px(v.tops[i + 1] - v.tops[i])) };
            paint_line(v, &v.laid, g, b, line, Some(i));
        }),
    }
}

/// The rows of a run that goes, in the room it still has.
fn paint_gone(v: &Main, g: &mut Painter, b: Bounds<Pixels>, n: usize) {
    let Some((s, gone)) = v.slide.as_ref().and_then(|s| Some((s, s.gone.get(n)?))) else { return };
    let b = style::snap(g, b);
    motion::partly(g, b, f32::from(b.size.height), 1.0 - s.far, theme::palette().document_background, |g| {
        let mut y = b.top();
        for r in &gone.rows {
            paint_line(v, &v.gone, g, Bounds { origin: point(b.left(), y), size: size(b.size.width, px(r.high)) }, &r.what, None);
            y += px(r.high);
            if y >= b.bottom() {
                break;
            }
        }
    });
}

/// The account's colour round a letter, with more than one account.
fn ring(v: &Main, laid: &Laid, item: usize) -> Option<usize> {
    if !v.book.several() {
        return None;
    }
    v.book.account(&laid.accounts[laid.items[item].account as usize]).map(|a| a.colour)
}

/// `at`: which line it is. None when it isn't in the list any more, so
/// nobody is told of it.
fn paint_line(v: &Main, laid: &Laid, g: &mut Painter, b: Bounds<Pixels>, line: &Line, at: Option<usize>) {
    let p = theme::palette();
    let z = sized();
    let hover = at.is_some() && v.hover == at;
    let on = at.is_some_and(|i| is_on(v, i));
    let ink = style::c(p.document_text);
    let quiet = marks::quiet(&p, p.document_background);
    let link = style::c(p.hue_text(Hue::Blue));
    let (cy, right) = (b.center().y, b.right() - px(RIGHT));
    let text_x = b.left() + px(text_x());
    let tell = |g: &mut Painter, node: agent::Node| {
        if at.is_some() {
            g.agent(node);
        }
    };
    let press = |role: &'static str, name: String, value: Option<String>| agent::Node {
        role,
        name: Some(name.into()),
        value: value.map(Into::into),
        bounds: b,
        enabled: true,
        clickable: true,
        ..Default::default()
    };
    // (Only drawn under the pointer, but for the round one. It is told of all
    // the same, at the edge, where no name of a group runs and where a press is
    // one on the tick: who presses it by its name brings the pointer there.)
    let tick = |g: &mut Painter, cy: Pixels, round: bool, name: String, ground: Rgba| {
        if !ticks(v) {
            return;
        }
        let c = point(right - px(marks::SIGN / 2.0), cy);
        let drawn = hover || round;
        let mut place = style::snap_centred(g, c, TOOL, TOOL).intersect(&b);
        if !drawn {
            (place.origin.x, place.size.width) = (right, b.right() - right);
        }
        tell(g, agent::Node { role: "Button", name: Some(name.into()), bounds: place, enabled: true, clickable: true, ..Default::default() });
        if !drawn {
            return;
        }
        let lit = hover && v.on_tool == Some(0);
        if round {
            let r = style::snap_centred(g, c, 22.0, 22.0);
            let line = px(marks::whole(g, 1.0));
            g.paint_sector(r.center(), r.size.width / 2.0 - line, r.size.width / 2.0, 0.0, std::f32::consts::TAU, if lit { ink } else { marks::line(&p) });
        }
        if lit && !round {
            pointed(g, c, ground, &p);
        }
        marks::mark(g, Mark::Tick, c, if hover { marks::done(&p, ground) } else { quiet });
    };
    match line {
        Line::Day(said) => {
            let base = px(f32::from(cy) + 3.0);
            style::label(g, b.left() + px(face_left()), base, style::Align::Left, said.to_uppercase(), z.small(), marks::bold(), quiet);
            let mut node = press("Heading", said.clone(), None);
            node.clickable = false;
            tell(g, node);
            tick(g, base, false, fill_all(said), p.document_background);
        }
        Line::Priority(_) => {
            let c = marks::priority(&p);
            let r = Bounds { origin: point(b.left() + px(BOX), b.bottom() - px(z.day())), size: size(b.size.width - px(2.0 * BOX), px(z.day())) };
            boxed(g, r, true, false);
            let cy = r.center().y;
            marks::mark(g, Mark::Bolt, point(r.left() + px(17.0), cy), style::c(c.ink));
            style::label(g, r.left() + px(31.0), cy, style::Align::Left, acts::kind(Group::Priority).to_uppercase(), z.small(), marks::bold(), style::c(c.ink));
            let mut node = press("Heading", acts::kind(Group::Priority).into(), None);
            node.clickable = false;
            tell(g, node);
        }
        Line::New(n) => {
            // (Room below it for the yellow box.)
            let b = Bounds { origin: b.origin, size: size(b.size.width, px(z.one())) };
            let cy = b.center().y;
            if hover {
                style::fill_rect(g, b, style::c(style::hovered_ground(&p, p.document_background)));
            }
            marks::mark(g, Mark::Person, point(b.left() + px(face_x()), cy), quiet);
            let said = count(*n, "1 new sender", "{n} new senders");
            let r = style::label(g, text_x, cy, style::Align::Left, said.clone(), z.plain(), marks::bold(), ink);
            marks::mark(g, Mark::Right, point(right - px(7.0), cy), quiet);
            let names = laid.strangers.iter().map(|s| s.0.shown().to_owned()).collect::<Vec<_>>().join(", ");
            let x = r.right() + px(GAP);
            style::label_fit(g, x, cy, style::Align::Left, names.clone(), z.plain(), marks::plain(), quiet, right - px(22.0) - x);
            style::hline_above(g, b.left(), b.right(), b.bottom(), marks::ruled(&p, p.document_background));
            tell(g, agent::Node { bounds: b, ..press("Button", said, Some(names)) });
        }
        Line::About => {
            let x = b.left() + px(face_left());
            let holds = !v.at.may(&v.book);
            let said = if holds { w("Their mail waits here and doesn’t notify.") } else { w("Their mail waits here and doesn’t notify. What a blocked sender writes goes to Trash.") };
            for (n, line) in wrapped(&said, z.plain(), f32::from(right - x), 3).into_iter().enumerate() {
                style::label_fit(g, x, b.top() + px(16.0 + z.line() * (n as f32 + 0.5)), style::Align::Left, line, z.plain(), marks::plain(), quiet, right - x);
            }
            tell(g, agent::Node { clickable: false, ..press("Label", said.into(), None) });
        }
        Line::Mail(n, Under::New(_)) => stranger(v, laid, g, b, *n as usize, at, on, hover, &p),
        Line::Mail(n, under) => mail(v, laid, g, b, (*n as usize, *under), at, on, hover, &p),
        Line::Kind(kind, open) => {
            let (ground, sel) = ground(v, on, hover, p.document_background, &p);
            if on || hover {
                style::fill_rect(g, b, style::c(ground));
            }
            let (all, unread) = laid.kinds.get(kind).copied().unwrap_or_default();
            let (ink, quiet) = (sel.unwrap_or(ink), sel.unwrap_or(marks::quiet(&p, ground)));
            if unread > 0 {
                marks::disc(g, point(b.left() + px(DOT_X), cy), 8.0, sel.unwrap_or(style::c(marks::accent(&p, p.document_background))));
            }
            let (k, hue) = kind_mark(*kind);
            let tint = readable_tint(p.hue(hue), ground);
            let r = style::snap_centred(g, point(b.left() + px(face_x()), cy), z.face(), z.face());
            g.paint_quad(olo_kit::fill(r, style::c(mix(ground, p.hue(hue), 0.18))).corner_radii(px(5.0)));
            marks::mark(g, k, r.center(), style::c(tint));
            let mut end = right;
            tick(g, cy, false, fill_all(&acts::kind(*kind)), ground);
            if hover && ticks(v) {
                end -= px(TOOL);
            }
            if hover || *open {
                marks::mark(g, if *open { Mark::Down } else { Mark::Right }, point(end - px(7.0), cy), quiet);
                end -= px(18.0);
            }
            let name = acts::kind(*kind);
            let r = style::label(g, text_x, cy, style::Align::Left, name.clone(), z.plain(), if unread > 0 { marks::bold() } else { marks::plain() }, ink);
            let mut x = r.right() + px(GAP);
            let n = figure(if unread > 0 { unread } else { all });
            x = style::label(g, x, cy, style::Align::Left, n.clone(), z.plain(), marks::plain(), quiet).right() + px(GAP);
            let senders = laid.senders.get(kind).map(Vec::as_slice).unwrap_or_default();
            let dot = sel.unwrap_or(style::c(marks::accent(&p, ground)));
            if one(v) && !*open {
                // (Under each other, where the mails say what they are about.)
                let x = x.max(text_x + px(z.wide(WHO) + ABOUT));
                chips(g, senders, x, end, cy, ground, (quiet, dot), &p);
            } else if !*open {
                names(g, senders, x, end, cy, (ink, quiet, dot));
            }
            let mut node = press("ListItem", name.into(), Some(n));
            (node.selected, node.focused) = (Some(on), on && v.focused);
            tell(g, node);
        }
        Line::Card(kind, unread) => {
            let (k, hue) = kind_mark(*kind);
            marks::mark(g, k, point(b.left() + px(face_x()), marks::level(g, cy, z.plain())), style::c(readable_tint(p.hue(hue), p.document_background)));
            let r = style::label(g, text_x, cy, style::Align::Left, acts::kind(*kind), z.plain(), marks::bold(), ink);
            style::label(g, r.right() + px(8.0), cy, style::Align::Left, figure(*unread), z.plain(), marks::plain(), quiet);
            style::hline_above(g, b.left() + px(BOX), b.right() - px(BOX), b.bottom(), marks::ruled(&p, p.document_background));
            let mut node = press("Heading", acts::kind(*kind).into(), Some(unread.to_string()));
            node.clickable = false;
            tell(g, node);
            tick(g, cy, true, fill_all(&acts::kind(*kind)), p.document_background);
        }
        Line::More(of, n) => {
            let said = count(*n, "Show 1", "Show All {n}");
            let (cy, text_x, link) = if *of == Group::Priority {
                let r = Bounds { origin: point(b.left() + px(BOX), b.top()), size: size(b.size.width - px(2.0 * BOX), px(z.day())) };
                boxed(g, r, false, true);
                (r.center().y, text_x + px(BOX), style::c(marks::accent(&p, marks::priority(&p).ground)))
            } else {
                (cy, text_x, link)
            };
            let r = style::label(g, text_x, cy, style::Align::Left, said.clone(), z.plain(), marks::plain(), link);
            if hover {
                style::hline(g, r.left(), r.right(), r.bottom() - px(2.0), link);
            }
            tell(g, press("Button", said, None));
        }
        Line::Seen(n, open) => {
            if hover {
                style::fill_rect(g, b, style::c(style::hovered_ground(&p, p.document_background)));
            }
            marks::mark(g, Mark::Tick, point(b.left() + px(face_x()), cy), quiet);
            let r = style::label(g, text_x, cy, style::Align::Left, w("Seen"), z.plain(), marks::plain(), ink);
            style::label(g, r.right() + px(8.0), cy, style::Align::Left, figure(*n), z.plain(), marks::plain(), quiet);
            marks::mark(g, if *open { Mark::Down } else { Mark::Right }, point(right - px(7.0), cy), quiet);
            tell(g, press("Button", w("Seen").into(), Some(n.to_string())));
        }
        Line::Here(since) => {
            let more = since.map(|s| words::fill(w("complete since {}"), &[&words::month_of(s, &v.now)]));
            section(g, b, &w("On This Computer"), more.as_deref(), quiet);
            tell(g, agent::Node { clickable: false, ..press("Heading", w("On This Computer").into(), more) });
        }
        Line::There => {
            let more = (v.away.state == Looking::Yes).then(|| w("Looking…"));
            let said = say!("Older, Found at {}", v.book.at(None));
            section(g, b, &said, more.as_ref().map(|m| m.as_ref()), quiet);
            tell(g, agent::Node { clickable: false, ..press("Heading", said, more.map(Into::into)) });
        }
        Line::Note(said) => {
            let x = b.left() + px(face_left());
            let r = style::label_fit(g, x, cy, style::Align::Left, said.clone(), z.plain(), marks::plain(), quiet, right - x);
            olo_kit::cut::note(g, said.clone().into(), r);
            tell(g, agent::Node { clickable: false, ..press("Label", said.clone(), None) });
        }
        Line::MoreThere => {
            let said = SharedString::from(say!("Show More from {}", v.book.at(None)));
            style::label(g, b.left() + px(face_left()), cy, style::Align::Left, said.clone(), z.plain(), marks::plain(), link);
            tell(g, press("Button", said.into(), None));
        }
    }
}

fn fill_all(of: &str) -> String {
    words::fill(w("Mark All Done: {}"), &[&of])
}

/// A kind's colour as a sign's.
fn readable_tint(c: Rgba, ground: Rgba) -> Rgba {
    olo_theme::readable(c, ground, 3.2)
}

/// The heading of a part of what was found.
fn section_ground(p: &Palette) -> Hsla {
    style::c(mix(p.document_background, p.panel_background, 0.6))
}

fn section(g: &mut Painter, b: Bounds<Pixels>, said: &str, more: Option<&str>, quiet: Hsla) {
    let p = theme::palette();
    let z = sized();
    style::fill_rect(g, b, section_ground(&p));
    style::hline_above(g, b.left(), b.right(), b.bottom(), marks::ruled(&p, p.document_background));
    let r = style::label(g, b.left() + px(DOT_X), b.center().y, style::Align::Left, said.to_uppercase(), z.small(), marks::bold(), quiet);
    if let Some(more) = more {
        let x = r.right() + px(8.0);
        style::label_fit(g, x, b.center().y, style::Align::Left, more.to_owned(), z.small(), marks::plain(), quiet, b.right() - px(RIGHT) - x);
    }
}

/// A sender in the line of a kind, for the tree.
fn tell(g: &mut Painter, s: &Sender, at: Bounds<Pixels>) {
    g.agent(agent::Node { role: "Label", name: Some(s.who.shown().to_owned().into()), value: (s.unread > 0).then(|| w("unread")), bounds: at, enabled: true, ..Default::default() });
}

/// The names of a kind's senders, those with something unread first, each
/// with a dot.
fn names(g: &mut Painter, senders: &[Sender], mut x: Pixels, end: Pixels, cy: Pixels, (ink, quiet, dot): (Hsla, Hsla, Hsla)) {
    let z = sized();
    let level = marks::level(g, cy, z.plain());
    for (n, s) in senders.iter().enumerate() {
        let (new, last) = (s.unread > 0, n + 1 == senders.len());
        if end - x < px(LEAST_NAME) {
            return;
        }
        if new {
            marks::disc(g, point(x + px(3.0), level), 6.0, dot);
            x += px(10.0);
        }
        let said = if last { s.who.shown().to_owned() } else { format!("{},", s.who.shown()) };
        let at = style::label_fit(g, x, cy, style::Align::Left, said, z.plain(), marks::plain(), if new { ink } else { quiet }, end - x);
        tell(g, s, at);
        x = at.right() + px(GAP);
    }
}

/// The names of a kind's senders, each with how many.
#[allow(clippy::too_many_arguments)]
fn chips(g: &mut Painter, senders: &[Sender], mut x: Pixels, end: Pixels, cy: Pixels, ground: Rgba, (quiet, dot): (Hsla, Hsla), p: &Palette) {
    let z = sized();
    for s in senders {
        let (name, n) = (s.who.shown().to_owned(), figure(s.all));
        let (a, c) = (style::text_width_app(&name, z.small(), &marks::plain()), style::text_width_app(&n, z.small(), &marks::plain()));
        let new = if s.unread > 0 { 9.0 } else { 0.0 };
        let wide = (new + a + c + 4.0 + 16.0).ceil();
        if x + px(wide) > end {
            return;
        }
        let r = style::snap(g, Bounds { origin: point(x, cy - px(z.small() * 0.85)), size: size(px(wide), px((z.small() * 1.7).round())) });
        g.paint_quad(olo_kit::fill(r, style::c(mix(ground, p.document_text, 0.07))).corner_radii(px(3.0)));
        if s.unread > 0 {
            marks::disc(g, point(r.left() + px(10.0), marks::level(g, cy, z.plain())), 6.0, dot);
        }
        let at = marks::beside(g, r.left() + px(8.0 + new), cy, style::Align::Left, name, (z.small(), z.plain()), marks::plain(), style::c(p.document_text));
        marks::beside(g, at.right() + px(4.0), cy, style::Align::Left, n, (z.small(), z.plain()), marks::plain(), quiet);
        tell(g, s, r);
        x += px(wide + 6.0);
    }
}

/// The middle of the letter, the left of it, and where the words begin.
fn face_x() -> f32 {
    28.0 + sized().face() / 2.0
}

fn face_left() -> f32 {
    28.0
}

fn text_x() -> f32 {
    face_x() + sized().face() / 2.0 + 13.0
}

/// A piece of the yellow box: `first` has its top, `last` its foot.
fn boxed(g: &mut Painter, r: Bounds<Pixels>, first: bool, last: bool) {
    let c = marks::priority(&theme::palette());
    let r = style::snap(g, r);
    let line = style::c(c.line);
    style::fill_rect(g, r, style::c(c.ground));
    style::vline(g, r.left(), r.top(), r.bottom(), line);
    style::vline_left_of(g, r.right(), r.top(), r.bottom(), line);
    if first {
        style::hline(g, r.left(), r.right(), r.top(), line);
    }
    if last {
        style::hline_above(g, r.left(), r.right(), r.bottom(), line);
    }
}

/// The ground of a row that stands on `on`, and its one ink when it is
/// selected.
fn ground(v: &Main, selected: bool, hover: bool, on: Rgba, p: &Palette) -> (Rgba, Option<Hsla>) {
    if selected {
        (style::selection_ground(p, on, v.focused), v.focused.then(|| style::c(p.list_selected_item_text)))
    } else if hover {
        (style::hovered_ground(p, on), None)
    } else {
        (on, None)
    }
}

/// Words with what was looked for marked.
#[allow(clippy::too_many_arguments)]
fn marked(g: &mut Painter, x: Pixels, cy: Pixels, said: &str, points: f32, font: olo_kit::Font, ink: Hsla, room: Pixels, find: &[String]) -> Bounds<Pixels> {
    if !find.is_empty() {
        let p = theme::palette();
        let low: Vec<char> = said.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect();
        let ground = style::c(marks::found(&p));
        for word in find.iter().map(|f| f.to_lowercase().chars().collect::<Vec<_>>()).filter(|f| !f.is_empty() && f.len() <= low.len()) {
            for from in (0..=low.len() - word.len()).filter(|i| low[*i..].starts_with(&word) && (*i == 0 || !low[*i - 1].is_alphanumeric())).take(4) {
                let to = from + word.len();
                let wide = |n: usize| f32::from(style::text_width(said.chars().take(n).collect::<String>(), points, font.clone()));
                let (a, e) = (wide(from), wide(to));
                if px(e) < room {
                    // (A comma behind the word isn't what was found.)
                    let e = if low.get(to).is_none_or(|c| c.is_whitespace()) { e + 1.0 } else { e };
                    let r = Bounds { origin: point(x + px(a - 1.0), cy - px(points * 0.6)), size: size(px(e - a + 1.0), px(points * 1.2)) };
                    style::fill_rect(g, style::snap(g, r), ground);
                }
            }
        }
    }
    style::label_fit(g, x, cy, style::Align::Left, said.to_owned(), points, font, ink, room)
}

/// `said` over so many lines of `room` points.
fn wrapped(said: &str, points: f32, room: f32, lines: usize) -> Vec<String> {
    let font = marks::plain();
    let (mut out, mut line) = (Vec::new(), String::new());
    let mut all = said.split_whitespace().peekable();
    while let Some(word) = all.peek() {
        let longer = if line.is_empty() { (*word).to_owned() } else { format!("{line} {word}") };
        if out.len() + 1 < lines && !line.is_empty() && style::text_width_app(&longer, points, &font) > room {
            out.push(std::mem::take(&mut line));
            continue;
        }
        line = longer;
        all.next();
        // (The last line is cut where it is drawn.)
        if out.len() + 1 == lines && line.chars().count() > 300 {
            break;
        }
    }
    out.push(line);
    out
}

/// The ground of the button under the pointer. (Lower than the button is: the
/// labels of a mail begin right below it.)
fn pointed(g: &mut Painter, c: Point<Pixels>, ground: Rgba, p: &Palette) {
    let r = style::snap_centred(g, c, TOOL - 2.0, 17.0);
    g.paint_quad(olo_kit::fill(r, style::c(mix(ground, p.document_text, 0.12))).corner_radii(px(4.0)));
}

/// Someone who wrote for the first time. The buttons of the card stand over
/// the drawing.
#[allow(clippy::too_many_arguments)]
fn stranger(v: &Main, laid: &Laid, g: &mut Painter, b: Bounds<Pixels>, item: usize, at: Option<usize>, on: bool, hover: bool, p: &Palette) {
    let z = sized();
    let id = laid.id(item);
    let (ground, sel) = ground(v, on, hover, p.document_background, p);
    if ground != p.document_background {
        style::fill_rect(g, b, style::c(ground));
    }
    style::hline_above(g, b.left(), b.right(), b.bottom(), marks::ruled(p, p.document_background));
    let Some(row) = v.row(&id) else { return };
    let (ink, quiet) = (sel.unwrap_or(style::c(p.document_text)), sel.unwrap_or(marks::quiet(p, ground)));
    let (left, right, line) = (b.left() + px(face_left()), b.right() - px(RIGHT), px(z.line()));
    let y = b.top() + px(CARD) + line / 2.0;
    let ring = ring(v, laid, item).map(|c| marks::account(c, ground));
    people::face(g, point(b.left() + px(face_x()), y + line / 2.0), z.face(), &row.who, ring, p);
    let x = b.left() + px(text_x());
    let when = style::label(g, right, y, style::Align::Right, words::when_short(row.at, &v.now), z.plain(), marks::plain(), quiet);
    style::label_fit(g, x, y, style::Align::Left, row.who.shown().to_owned(), z.plain(), marks::bold(), ink, when.left() - px(GAP) - x);
    let other = laid.strangers.iter().position(|s| s.0.email == row.who.email).is_some_and(|n| laid.others[n]);
    let in_by = if other { px(marks::SIGN + 5.0) } else { px(0.0) };
    if other {
        marks::mark(g, Mark::Warning, point(x + px(marks::SIGN / 2.0), marks::level(g, y + line, z.plain())), sel.unwrap_or(style::c(p.hue_text(Hue::Red))));
    }
    let r = style::label_fit(g, x + in_by, y + line, style::Align::Left, row.who.email.clone(), z.plain(), marks::plain(), quiet, right - x - in_by);
    // (The address is what tells who this is.)
    olo_kit::cut::note(g, row.who.email.clone().into(), r);
    let subject: String = if row.subject.is_empty() { w("(no subject)").into() } else { row.subject.clone() };
    let r = style::label_fit(g, left, y + line * 2.0 + px(6.0), style::Align::Left, subject.clone(), z.plain(), marks::plain(), ink, right - left);
    if right - r.right() > px(30.0) {
        let x = r.right() + px(GAP);
        style::label_fit(g, x, y + line * 2.0 + px(6.0), style::Align::Left, row.first.clone(), z.plain(), marks::plain(), quiet, right - x);
    }
    if at.is_some() {
        g.agent(agent::Node {
            role: "ListItem",
            name: Some(row.who.shown().to_owned().into()),
            value: Some(if other { say!("{}, not the address you know, {}", row.who.email, subject) } else { format!("{}, {subject}", row.who.email) }.into()),
            bounds: b,
            enabled: true,
            clickable: true,
            selected: Some(on),
            focused: on && v.focused,
            ..Default::default()
        });
    }
}

/// Above the first line of a card, and below its buttons.
const CARD: f32 = 11.0;

const BUTTONS: f32 = m::CONTROL_HEIGHT + 8.0;

/// What the buttons of a card are about.
#[derive(Clone)]
struct Card {
    email: String,
    group: Group,
    may: bool,
}

fn card(v: &Main, i: usize) -> Option<Card> {
    let Line::Mail(n, Under::New(who)) = v.laid.lines.get(i)? else { return None };
    Some(Card { email: v.laid.strangers.get(*who)?.0.email.clone(), group: v.laid.items[*n as usize].e.group, may: v.book.may(&v.laid.id(*n as usize).account) })
}

/// The buttons of a card. (Rows are made as they come into view, away from
/// the window.)
fn decides(c: &Card, to: &Messenger<Msg>) -> Element {
    let does = |command: String| {
        let to = to.clone();
        move |_: &ClickEvent, _: &mut WindowCx| _ = to.send(Msg::Command(command.clone()))
    };
    let accept = Button::new(w("Accept")).id("accept").beside(sized().plain()).on_click(does(format!("accept:{}", c.email)));
    let (who, group, menu) = (c.email.clone(), c.group, to.clone());
    let goes = Button::new(words::fill(w("as {}"), &[&acts::kind(group)])).id("as").menu().beside(sized().plain()).agent_value(acts::kind(group));
    let goes = goes.on_click(move |e: &ClickEvent, _| _ = menu.send(Msg::GoesTo(who.clone(), group, e.position())));
    let block = Button::new(w("Block")).id("block").enabled(c.may).beside(sized().plain()).on_click(does(format!("block:{}", c.email)));
    div().absolute().left(px(face_left())).right(px(RIGHT)).bottom(px(CARD + 1.0)).flex().flex_row().items_center().gap(px(10.0)).child(accept).child(goes).child(div().flex_1()).child(block)
}

/// Which group a sender goes to. That lets them in too.
pub fn groups_menu(who: &str, now: Option<Group>) -> olo_kit::Menu {
    let mut menu = olo_kit::Menu::new(w("Goes To"));
    for g in Group::ALL.into_iter().filter(|g| *g != Group::Invitations) {
        menu = menu.item(acts::kind(g), format!("goes-to:{}:{who}", acts::kind_word(g))).checked(Some(g) == now);
    }
    menu
}

#[allow(clippy::too_many_arguments)]
fn mail(v: &Main, laid: &Laid, g: &mut Painter, b: Bounds<Pixels>, (item, under): (usize, Under), at: Option<usize>, on: bool, hover: bool, p: &Palette) {
    let z = sized();
    let e = laid.items[item].e;
    let id = laid.id(item);
    // What it stands on.
    let first = matches!(under, Under::Priority { .. });
    let r = if let Under::Priority { last } = under {
        let r = Bounds { origin: point(b.left() + px(BOX), b.top()), size: size(b.size.width - px(2.0 * BOX), b.size.height - if last { px(BOX) } else { px(0.0) }) };
        boxed(g, r, false, last);
        r
    } else {
        b
    };
    let plain = if first || v.is_priority(item, under) { marks::priority(p).ground } else { p.document_background };
    let (ground, sel) = ground(v, on, hover, plain, p);
    if ground != p.document_background && !(first && ground == plain) {
        let inner = if first {
            Bounds { origin: point(r.left() + px(1.0), r.top()), size: size(r.size.width - px(2.0), r.size.height - if matches!(under, Under::Priority { last: true }) { px(1.0) } else { px(0.0) }) }
        } else {
            r
        };
        style::fill_rect(g, style::snap(g, inner), style::c(ground));
    }
    if at.is_some_and(|i| is_cursor(v, i)) {
        style::frame_rect(g, r, style::c(marks::accent(p, ground)));
    }
    let (ink, quiet) = (sel.unwrap_or(style::c(p.document_text)), sel.unwrap_or(marks::quiet(p, ground)));
    let unread = e.is(flag::UNREAD);
    let cy = r.center().y;
    // (In the box everything stands a little further in.)
    let left = r.left();
    if unread {
        marks::disc(g, point(left + px(DOT_X), cy), 8.0, sel.unwrap_or(style::c(marks::accent(p, p.document_background))));
    }
    let Some(row) = v.row(&id) else {
        // (Its words are on their way.)
        let bar = |g: &mut Painter, y: Pixels, wide: f32| {
            let r = Bounds { origin: point(left + px(text_x()), y - px(4.0)), size: size(px(wide), px(8.0)) };
            style::fill_rect(g, style::snap(g, r), style::c(mix(ground, p.document_text, 0.07)));
        };
        bar(g, cy - px(9.0), 90.0);
        bar(g, cy + px(9.0), 180.0);
        return;
    };
    let ring = ring(v, laid, item).map(|c| marks::account(c, ground));
    people::face(g, point(left + px(face_x()), cy), z.face(), &row.who, ring, p);
    let right = r.right() - px(RIGHT);
    let find = &v.finds.what;
    let offers = hover && v.drag.as_ref().is_none_or(|d| !d.moves);
    let one = one(v);
    let line = z.line();
    let top = if one { cy } else { cy - px(line * v.settings.lines.clamp(1, 3) as f32 / 2.0) };
    // What waits says when it comes back.
    let time = laid.back.get(&(laid.items[item].account, id.thread));
    let waits = time.filter(|t| t.as_ref().is_none_or(|t| !t.back));
    // At the right: when, and what it has.
    let mut end = right;
    if offers {
        let y = if one { cy } else { top };
        for (n, (of, name, _)) in tools(v, &id).iter().enumerate() {
            let c = point(right - px(TOOL * n as f32 + TOOL / 2.0), y);
            let lit = v.on_tool == Some(n);
            if lit {
                pointed(g, c, ground, p);
            }
            marks::mark(
                g,
                *of,
                c,
                if *of == Mark::Starred {
                    marks::star(ground)
                } else if *of == Mark::Tick {
                    marks::done(p, ground)
                } else if *of == Mark::Bolt {
                    sel.unwrap_or(style::c(marks::priority(p).ink))
                } else if lit {
                    ink
                } else {
                    quiet
                },
            );
            if at.is_some() {
                g.agent(agent::Node { role: "Button", name: Some(w(name)), bounds: style::snap_centred(g, c, TOOL, TOOL), enabled: true, clickable: true, ..Default::default() });
            }
        }
        end = right - px(TOOL * tools(v, &id).len() as f32 + GAP);
    } else {
        // (A letter in it that waits for its moment, or that couldn't go.)
        let letter = v.book.errands.iter().find(|e| e.thread == row.id && e.state != State::Thrown);
        let when = match letter {
            _ if waits.is_some() => match waits.and_then(|t| t.as_ref()) {
                Some(t) => words::back_short(t.at * 1000, &v.now),
                None => w("No time").into(),
            },
            Some(l) if l.state == State::Waiting && l.later => words::goes_short(l.due * 1000, &v.now),
            // (What was snoozed stands at the time that it came back.)
            _ => match time {
                Some(Some(t)) if t.back && t.wait == Wait::Snooze => words::when_short(t.at * 1000, &v.now),
                Some(_) => words::when_short(row.sent, &v.now),
                None => words::when_short(row.at, &v.now),
            },
        };
        end = style::label(g, end, top, style::Align::Right, when, z.plain(), marks::plain(), quiet).left() - px(GAP + 2.0);
        let mut sign = |g: &mut Painter, k: Mark, c: Hsla| {
            marks::mark(g, k, point(end - px(6.0), marks::level(g, top, z.plain())), c);
            end -= px(marks::SIGN + 4.0);
        };
        if row.flags & flag::FILE != 0 && !one {
            sign(g, Mark::Clip, quiet);
        }
        if time.is_some_and(|t| t.as_ref().is_some_and(|t| t.back && t.wait == Wait::Snooze)) {
            sign(g, Mark::Clock, quiet);
        }
        if e.is(flag::STARRED) {
            sign(g, Mark::Starred, sel.unwrap_or(marks::star(ground)));
        }
        if row.refused || letter.is_some_and(|l| !matches!(l.state, State::Waiting | State::Going)) {
            sign(g, Mark::Warning, sel.unwrap_or(style::c(p.hue_text(Hue::Red))));
        }
    }
    // Who.
    let x = left + px(text_x());
    let mut who: String = row.who.shown().into();
    if row.to {
        who = words::fill(w("To {}"), &[&who]);
        if row.others > 0 {
            who = format!("{who} +{}", row.others);
        }
    }
    let n = (row.count > 1).then(|| row.count.to_string());
    let n_wide = n.as_ref().filter(|_| !one).map_or(0.0, |n| style::text_width_app(n, z.small(), &marks::plain()).ceil() + GAP);
    let who_end = if one { x + px(z.wide(WHO)) } else { end };
    let font = if unread { marks::bold() } else { marks::plain() };
    let who_at = marked(g, x, top, &who, z.plain(), font, ink, (who_end - x - px(n_wide)).max(px(20.0)), &v.finds.who);
    if let Some(n) = n.as_ref().filter(|_| !one) {
        marks::beside(g, who_at.right() + px(GAP), top, style::Align::Left, n.clone(), (z.small(), z.plain()), marks::plain(), quiet);
    }
    // What about, and how it begins.
    let subject: String = if row.subject.is_empty() { w("(no subject)").into() } else { row.subject.clone() };
    let unanswered = time.and_then(|t| t.as_ref()).filter(|t| t.back && t.wait == Wait::Answer);
    let begins: String = match unanswered {
        Some(t) => no_answer(row.sent, t.days, &v.now),
        None if let Some(said) = row.said.and_then(invite::you_said) => said.to_string(),
        None if row.mine && !row.to => words::fill(w("You: {}"), &[&row.first]),
        None => row.first.clone(),
    };
    let along = |g: &mut Painter, x: Pixels, y: Pixels, end: Pixels| {
        let font = if one && unread { marks::bold() } else { marks::plain() };
        let r = marked(g, x, y, &subject, z.plain(), font, ink, end - x, find);
        let mut x = r.right() + px(GAP);
        // (In one line these stand with the subject.)
        if let Some(n) = n.as_ref().filter(|_| one && end - x > px(40.0)) {
            x = marks::beside(g, x + px(3.0), y, style::Align::Left, n.clone(), (z.small(), z.plain()), marks::plain(), quiet).right() + px(GAP + 3.0);
        }
        if one && row.flags & flag::FILE != 0 && end - x > px(40.0) {
            marks::mark(g, Mark::Clip, point(x + px(7.0), marks::level(g, y, z.plain())), quiet);
            x += px(marks::SIGN + GAP);
        }
        if end - x > px(24.0) {
            marked(g, x, y, &begins, z.plain(), marks::plain(), quiet, end - x, find);
        }
    };
    let lines = v.settings.lines.clamp(1, 3) as usize;
    let named = labels(v, &id.account, row);
    let mut until = if one { end } else { right };
    let begin = if one { who_end + px(ABOUT) } else { x };
    // (In one line the buttons take their place.)
    if !named.is_empty() && !(one && offers) {
        let room = f32::from(until - begin) * if one { 0.3 } else { 0.4 };
        until = tags(g, &named, until, if one { cy } else { top + px(line) }, room, ground, sel, p) - px(GAP);
    }
    if one {
        along(g, begin, cy, until);
    } else if lines == 1 {
        along(g, x, top + px(line), until);
    } else {
        marked(g, x, top + px(line), &subject, z.plain(), marks::plain(), ink, until - x, find);
        for (n, said) in wrapped(&begins, z.plain(), f32::from(right - x), lines - 1).iter().enumerate() {
            marked(g, x, top + px(line * (n + 2) as f32), said, z.plain(), marks::plain(), quiet, right - x, find);
        }
    }
    if at.is_some() {
        let mut said = vec![subject.clone(), words::when(row.at, &v.now)];
        if let Some(t) = time {
            said.push(match t {
                Some(t) if t.back && t.wait == Wait::Answer => begins.clone(),
                Some(t) if t.back => say!("came back {}", words::when(t.at * 1000, &v.now)),
                Some(t) => words::fill(w("back {}"), &[&words::ahead(&words::at(t.at * 1000, &v.now), &v.now)]),
                None => w("no time").into(),
            });
        }
        for (f, name) in [(flag::UNREAD, w("unread")), (flag::STARRED, w("starred")), (flag::FILE, w("with files"))] {
            if row.flags & f != 0 || i64::from(e.flags) & f != 0 {
                said.push(name.into());
            }
        }
        if row.count > 1 {
            said.push(count(row.count, "1 message", "{n} messages"));
        }
        said.extend(row.said.and_then(invite::you_said).map(|s| s.to_string()));
        said.extend(named.iter().map(|l| spaced(&l.0)));
        let node = agent::Node {
            role: "ListItem",
            name: Some(who.into()),
            value: Some(said.join(", ").into()),
            bounds: r,
            enabled: true,
            clickable: true,
            selected: Some(on),
            focused: on && v.focused,
            ..Default::default()
        };
        g.agent(node);
    }
}

/// “No answer for 4 days”.
pub fn no_answer(sent: i64, days: i64, now: &jiff::Zoned) -> String {
    let gone = (now.date() - words::at(sent, now).date()).get_days().max(1);
    count(gone.max(days as i32) as usize, "No answer for 1 day", "No answer for {n} days")
}

// ---- What it is made of ----

/// What an empty place says, with which sign, and a button with its command.
type Empty = (SharedString, &'static str, Option<(SharedString, &'static str)>);

fn empty(v: &Main) -> Option<Empty> {
    if !v.laid.lines.is_empty() || v.laid.list.is_none() {
        return None;
    }
    let filling = v.book.ready().any(|a| a.state.synced == 0 && a.state.why == mailroom_engine::sync::Why::Fine);
    Some(match &v.at {
        At::Search(q) if Query::read(q, &v.now).is_empty() => (w("Type a word, a name or a label"), "search", None),
        At::Search(_) => return None,
        _ if filling => (say!("Getting your mail from {}…", v.book.at(v.at.account())).into(), "mail", None),
        At::Mailbox(Mailbox::Inbox, _) => (w("The inbox is empty"), "mail", None),
        At::Mailbox(Mailbox::Spam, _) => (w("No spam"), "mail", None),
        At::Mailbox(Mailbox::Trash, _) => (w("The Trash is empty"), "trash", None),
        At::Mailbox(Mailbox::Aside, _) => (w("Nothing is set aside"), "mail", None),
        At::Mailbox(Mailbox::Snoozed, _) => (w("Nothing is snoozed"), "mail", None),
        At::Mailbox(Mailbox::Waiting, _) => (w("You aren’t waiting for an answer"), "mail", None),
        At::Mailbox(Mailbox::New, _) => (w("Nobody new"), "mail", Some((w("Back to the Inbox"), "back"))),
        _ => (w("No mail here"), "mail", None),
    })
}

/// The list. Its header is the window's.
pub fn view(v: &mut Main, cx: &mut Cx<Main>) -> Element {
    if v.scale != cx.scale_factor() {
        v.scale = cx.scale_factor();
        sized_again(v);
    }
    if let Some((said, icon, act)) = empty(v).filter(|_| v.slide.is_none()) {
        let mut e = EmptyState::new(said).icon(icon);
        if let Some((word, command)) = act {
            e = e.action(word, does_that(cx, command.to_owned()));
        }
        return e.into_element();
    }
    let tops = v.slide.as_ref().map_or(&v.tops, |s| &s.at.tops).clone();
    let cards: Vec<Option<Card>> = if matches!(v.at, At::Mailbox(Mailbox::New, _)) { (0..v.laid.lines.len()).map(|i| card(v, i)).collect() } else { Vec::new() };
    let to = cx.messenger();
    let row = move |i: usize| {
        let drawn = olo_kit::view_canvas::<Main>(move |v, g, b| paint(v, g, b, i)).key_by::<Main>(move |v| line_key(v, i));
        match cards.get(i).and_then(Option::as_ref) {
            Some(c) => div().relative().w_full().child(drawn.absolute().inset_0()).child(decides(c, &to)).id(i),
            None => drawn.id(i).w_full(),
        }
    };
    let rows = olo_kit::sized_rows(tops.clone(), move |near| near.map(&row).collect()).row_key_by::<Main>(line_key).absolute().left(px(0.0)).right(px(0.0)).top(px(pad(v)));
    let foot = |tops: &[f32]| tops.last().copied().unwrap_or(0.0);
    let gone = v.slide.as_ref().map(|s| s.at.gone.clone()).unwrap_or_default().into_iter().enumerate().filter(|(_, (_, high))| *high > 0.0).map(|(n, (top, high))| {
        olo_kit::view_canvas::<Main>(move |v, g, b| paint_gone(v, g, b, n))
            .key_by::<Main>(move |v| style::key((n, v.slide.as_ref().map(|s| s.far.to_bits()))))
            .absolute()
            .left(px(0.0))
            .right(px(0.0))
            .top(px(pad(v) + top))
            .h(px(high))
    });
    let inner = div()
        .relative()
        .w_full()
        .h(px(foot(&tops).max(foot(&v.tops)) + 2.0 * pad(v)))
        .min_h_full()
        .child(canvas(olo_kit::review::own_grid).absolute().inset_0())
        // (The first heading of a search begins at the header.)
        .children(matches!(v.laid.lines.first(), Some(Line::Here(_))).then(|| div().absolute().top(px(0.0)).left(px(0.0)).right(px(0.0)).h(px(pad(v))).bg(section_ground(&theme::palette()))))
        .children(gone)
        .child(rows)
        .on_mouse_down(MouseButton::Left, cx.listener(|v: &mut Main, e: &MouseDownEvent, cx| press(v, e, cx)))
        .on_mouse_down(MouseButton::Right, cx.listener(|v: &mut Main, e: &MouseDownEvent, cx| menu(v, e, cx)))
        .on_mouse_move(cx.listener(|v: &mut Main, e: &MouseMoveEvent, cx| {
            if e.pressed_button.is_none() {
                hover(v, e.position, cx);
            }
        }))
        .on_hover(cx.listener(|v: &mut Main, on: &bool, cx| {
            if !on && v.hover.take().is_some() {
                explain(v, cx);
                cx.invalidate();
            }
        }));
    let scroll = v.scroll.clone();
    let list = ScrollView::new(&v.scroll).border(false).auto_hide(true).child(inner);
    let turned = cx.listener(|v: &mut Main, _: &Point<Pixels>, cx| {
        unexplain(v, cx);
        v.want(cx)
    });
    div().relative().size_full().on_scroll_of(&scroll, turned).child(list).into_element()
}

/// Which of a line's signs `x` is on: those of a mail from the right, or
/// the tick of a heading.
fn sign_at(v: &Main, i: usize, x: f32) -> Option<usize> {
    let wide = f32::from(v.scroll.bounds().size.width);
    match &v.laid.lines[i] {
        Line::Mail(n, u) => tool_at(v, &v.laid.id(*n as usize), x, wide - right_of(*u)),
        Line::Day(_) | Line::Kind(..) | Line::Card(..) if ticks(v) => (x > wide - RIGHT - TOOL).then_some(0),
        _ => None,
    }
}

fn hover(v: &mut Main, at: Point<Pixels>, cx: &mut Cx<Main>) {
    let hit = line_at(v, at);
    let (over, sign) = (hit.map(|h| h.0), hit.and_then(|(i, x)| sign_at(v, i, x)));
    // (The signs of a mail are at its first line.)
    if (v.hover, v.on_tool) != (over, sign) {
        (v.hover, v.on_tool) = (over, sign);
        cx.invalidate();
    }
    explain(v, cx);
}

/// What the sign under the pointer does, and the single key that does it to
/// the mail that is chosen. With what tells it from the others, and where it is.
fn sign_said(v: &Main) -> Option<(SharedString, String, Bounds<Pixels>)> {
    let (i, n) = (v.hover?, v.on_tool?);
    let b = v.scroll.bounds();
    let (what, said, right) = match v.laid.lines.get(i)? {
        Line::Mail(m, under) => {
            let id = v.laid.id(*m as usize);
            let (_, name, does) = *tools(v, &id).get(n)?;
            let key = match does {
                "star" | "unstar" => v.settings.key_of("toggle-star"),
                "priority" => v.settings.key_of("toggle-priority"),
                // (One key for both, or one for each.)
                "read" | "unread" => Some(v.settings.key_of("toggle-read")).filter(|k| !k.is_empty()).unwrap_or_else(|| v.settings.key_of(does)),
                _ => v.settings.key_of(does),
            };
            let name = w(name);
            let name = name.trim_end_matches('…').trim_end();
            (format!("{id:?}"), if key.is_empty() { name.to_owned() } else { format!("{name} ({key})") }, b.right() - px(right_of(*under)))
        }
        Line::Day(said) => (said.clone(), fill_all(said), b.right() - px(RIGHT)),
        Line::Kind(g, _) | Line::Card(g, _) => (acts::kind_word(*g).to_owned(), fill_all(&acts::kind(*g)), b.right() - px(RIGHT)),
        _ => return None,
    };
    // (Under the whole row: its words stay in sight.)
    let (top, foot) = span(v, i);
    let at = Bounds { origin: point(right - px(TOOL * (n + 1) as f32), b.top() + v.scroll.offset().y + px(top)), size: size(px(TOOL), px(foot - top)) };
    Some((format!("sign {n} of {what}").into(), said, at))
}

/// Says it once the pointer rests there, and no longer when it has left.
fn explain(v: &mut Main, cx: &mut Cx<Main>) {
    let now = sign_said(v);
    if now.as_ref().map(|n| &n.0) == v.said.as_ref() {
        return;
    }
    unexplain(v, cx);
    if let Some((key, said, at)) = now {
        tip::hover(cx, key.clone(), said, at, true);
        v.said = Some(key);
    }
}

fn unexplain(v: &mut Main, cx: &mut Cx<Main>) {
    if let Some(was) = v.said.take() {
        tip::hover(cx, was, "", Bounds::default(), false);
    }
}

fn press(v: &mut Main, e: &MouseDownEvent, cx: &mut Cx<Main>) {
    v.focus.focus(cx);
    if let Some(key) = v.said.clone() {
        tip::pressed(cx, key);
    }
    let Some((i, x)) = line_at(v, e.position) else {
        return cx.invalidate();
    };
    let sign = sign_at(v, i, x);
    let line = v.laid.lines[i].clone();
    match line {
        Line::Mail(n, under) => {
            let id = v.laid.id(n as usize);
            if let Some(s) = sign.filter(|_| v.hover == Some(i) && !e.modifiers.platform && !e.modifiers.shift) {
                match tools(v, &id)[s].2 {
                    "menu" => row_menu(v, &id, e.position, cx),
                    "snooze" => {
                        if !v.marked.contains(&id) && v.spot != Some(Spot::Mail(id.clone())) {
                            v.choose(Some(Spot::Mail(id)), cx);
                        }
                        more::snooze(v, Some(e.position), cx);
                    }
                    what => v.command_later(format!("row:{what}:{i}"), cx),
                }
                return;
            }
            if e.modifiers.platform {
                return v.mark(id, cx);
            }
            if e.modifiers.shift {
                return v.reach(i, cx);
            }
            if e.click_count == 2 {
                v.command_later("open-window".into(), cx);
                return;
            }
            // (One of several that are marked: they stay so, for a drag.)
            if !v.marked.contains(&id) {
                v.choose(Some(Spot::Mail(id)), cx);
            }
            if matches!(under, Under::New(_)) && f32::from(e.position.y - v.scroll.bounds().top() - v.scroll.offset().y) > span(v, i).1 - CARD - BUTTONS {
                // (Its buttons.)
                return cx.invalidate();
            }
            v.drag = Some(Drag { from: e.position, at: e.position, on: v.on(), moves: false });
        }
        Line::Kind(g, _) => {
            if sign.is_some() {
                v.command_later(format!("kind-done:{}", acts::kind_word(g)), cx);
            } else {
                v.choose(Some(Spot::Kind(g)), cx);
                v.turn_kind(g, cx);
            }
        }
        Line::Day(_) if sign.is_some() => v.command_later(format!("day-done:{i}"), cx),
        Line::Card(g, _) if sign.is_some() => v.command_later(format!("kind-done:{}", acts::kind_word(g)), cx),
        Line::More(g, _) => v.command_later(format!("all:{}", acts::kind_word(g)), cx),
        Line::Seen(..) => v.command_later("seen".into(), cx),
        Line::New(_) => {
            let only = if let At::Mailbox(_, a) = &v.at { a.clone() } else { None };
            v.command_later(format!("go:{}", At::Mailbox(Mailbox::New, only).word()), cx);
        }
        Line::MoreThere => v.command_later("more-there".into(), cx),
        _ => {}
    }
    cx.invalidate();
}

fn row_menu(v: &mut Main, id: &Id, at: Point<Pixels>, cx: &mut Cx<Main>) {
    if !v.marked.contains(id) && v.spot != Some(Spot::Mail(id.clone())) {
        v.choose(Some(Spot::Mail(id.clone())), cx);
    }
    let menu = v.short_menu(cx);
    v.menu_at_point(menu, at, cx);
}

fn menu(v: &mut Main, e: &MouseDownEvent, cx: &mut Cx<Main>) {
    v.focus.focus(cx);
    unexplain(v, cx);
    let Some((i, _)) = line_at(v, e.position) else { return };
    match v.laid.lines[i].clone() {
        Line::Mail(n, _) => {
            let id = v.laid.id(n as usize);
            row_menu(v, &id, e.position, cx);
        }
        Line::Kind(g, open) => {
            let word = acts::kind_word(g);
            let full = if g == Group::Invitations { "invitations".to_owned() } else { format!("full:{word}") };
            let menu = olo_kit::Menu::new(acts::kind(g))
                .item(if open { w("Close") } else { w("Open") }, format!("kind:{word}"))
                .item(w("Mark All Done"), format!("kind-done:{word}"))
                .enabled(ticks(v))
                .separator()
                .item(w("Show Among People’s Mail"), full);
            v.menu_at_point(menu, e.position, cx);
        }
        _ => {}
    }
}

// ---- Dragging ----

/// The pointer moves with the button down.
pub fn moved(v: &mut Main, e: &MouseMoveEvent, cx: &mut Cx<Main>) {
    let Some(d) = &mut v.drag else { return };
    if e.pressed_button != Some(MouseButton::Left) {
        v.drag = None;
        return cx.invalidate();
    }
    if !d.moves {
        let (dx, dy) = (f32::from(e.position.x - d.from.x).abs(), f32::from(e.position.y - d.from.y).abs());
        if dx.max(dy) < 5.0 || !acts::may_sort(&d.on, &v.book) {
            return;
        }
        d.moves = true;
        v.hover = None;
        v.slide = None;
    }
    d.at = e.position;
    cx.invalidate();
}

pub fn released(v: &mut Main, e: &olo_kit::MouseUpEvent, cx: &mut Cx<Main>) {
    let Some(d) = v.drag.take() else { return };
    cx.invalidate();
    if d.moves {
        if let Some(to) = crate::side::place_at(v, e.position) {
            crate::side::drop_on(v, d.on, &to, e.modifiers.alt, cx);
        }
        return;
    }
    // (A click on one of several: only that one now.)
    if !v.marked.is_empty()
        && let Some((i, _)) = line_at(v, e.position)
    {
        let spot = v.stops_at(i);
        return v.choose(spot, cx);
    }
    // (On the letter of who wrote it: their card.)
    if let Some((i, x)) = line_at(v, e.position)
        && (face_left()..face_left() + sized().face()).contains(&x)
        && matches!(v.laid.lines[i], Line::Mail(_, under) if !matches!(under, Under::New(_)))
        && v.marked.is_empty()
        && !e.modifiers.platform
        && !e.modifiers.shift
    {
        return v.command_later("sender".into(), cx);
    }
    if v.over_list() && !v.marked.contains(&d.on.first().map(|o| o.id.clone()).unwrap_or_else(|| Id { account: "".into(), thread: 0 })) {
        v.enter(cx);
    }
}

/// What is dragged, under the pointer.
pub fn ghost(v: &Main, origin: Point<Pixels>) -> Option<Element> {
    let d = v.drag.as_ref().filter(|d| d.moves)?;
    let said = match d.on.as_slice() {
        [one] => v.row(&one.id).map(|r| r.subject.clone()).unwrap_or_default(),
        all => count(all.len(), "1 conversation", "{n} conversations"),
    };
    let wide = (style::text_width_app(&said, sized().plain(), &marks::plain()) + 4.0).min(240.0) + 20.0;
    let ghost = canvas({
        let said = said.clone();
        move |g, b| {
            let p = theme::palette();
            let b = style::snap(g, b);
            style::fill_rect(g, b, style::c(p.document_background));
            style::frame_rect(g, b, style::c(p.control_highlight));
            style::label_fit(g, b.left() + px(10.0), b.center().y, style::Align::Left, said.clone(), sized().plain(), marks::plain(), style::c(p.document_text), b.size.width - px(18.0));
        }
    })
    .paint_key(style::key(said))
    .absolute()
    .left(d.at.x - origin.x + px(10.0))
    .top(d.at.y - origin.y + px(8.0))
    .w(px(wide))
    .h(px(sized().side_row()));
    Some(ghost.into_element())
}

/// Which list shows, for the button in the header.
pub fn list_name(l: List) -> SharedString {
    w(l.name())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_over_lines() {
        assert_eq!(wrapped("one two three", 12.0, 10_000.0, 2), ["one two three"]);
        let two = wrapped("one two three four five six", 12.0, 60.0, 2);
        assert_eq!((two.len(), two.join(" ")), (2, "one two three four five six".to_owned()));
        assert_eq!(wrapped("", 12.0, 60.0, 2), [""]);
    }
}
