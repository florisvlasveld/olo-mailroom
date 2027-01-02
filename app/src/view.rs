//! How the window is put together: its columns, their headers and the line
//! at the foot.

use mailroom_engine::{
    clock,
    model::{Group, flag},
    post::State,
    sync::Why,
};
use olo_kit::{
    Bounds, ClickEvent, Cx, Element, InteractiveElement as _, IntoElement as _, KeyDownEvent, Menu, MenuBar, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels,
    SharedString, Styled as _, WindowCx, agent, canvas, div, metrics as m, point, px, style, theme,
    widgets::{Button, Control, ControlState, EmptyState, StringView, button_width, control, side_divider_within, side_pane::Panes, sidebar},
};
use olo_theme::Palette;

use crate::{
    acts,
    at::{At, Mailbox},
    float,
    hub::Acc,
    lay::Looking,
    list,
    mailto::Opens,
    marks::{self, Mark},
    more,
    outbox::{self, Leaves},
    reader,
    settings::{List, Side},
    side,
    update::{Doing, Offer},
    welcome,
    win::{BESIDE, FULL, MAIL, Main, Msg, STRIP, Spot},
    words::{self, count, figure, w},
};

pub const HEADER: f32 = 46.0;
const FOOT: f32 = 30.0;
/// A window lower than this has no line at its foot.
const LOW: f32 = 300.0;

pub fn does(cx: &Cx<Main>, command: &'static str) -> impl Fn(&ClickEvent, &mut WindowCx) + 'static {
    does_that(cx, command.to_owned())
}

pub fn does_that(cx: &Cx<Main>, command: String) -> impl Fn(&ClickEvent, &mut WindowCx) + 'static {
    cx.msg_with(move |_: &ClickEvent| Msg::Command(command.clone()))
}

/// A sign that does something.
pub fn tool(id: impl Into<SharedString>, name: impl Into<SharedString>, k: Mark, on_click: impl Fn(&ClickEvent, &mut WindowCx) + 'static) -> Control {
    let name: SharedString = name.into();
    control(id.into(), 26.0, 24.0, move |g, b, s: ControlState| {
        let p = theme::palette();
        let b = style::snap(g, b);
        if s.pressed {
            style::fill_rect(g, b, style::shade(&p, p.panel_background, 0.9));
            style::sunken(g, b, &p, false);
        } else if s.hovered && s.enabled {
            style::raised(g, b, &p);
        }
        if s.focused {
            style::frame_rect(g, b, style::c(p.control_highlight));
        }
        let ink = match k {
            Mark::Starred => marks::star(p.panel_background),
            Mark::Tick => marks::done(&p, p.panel_background),
            _ => style::c(p.panel_text),
        };
        marks::mark(g, k, b.center(), ink);
    })
    .look(k)
    .focusable()
    .agent("Button", name.clone(), None)
    .tip(name)
    .on_click(on_click)
}

/// A button with a sign before its word.
pub fn signed_width(word: &SharedString) -> f32 {
    (style::text_width_app(word, style::PLAIN_SIZE, &marks::plain()) + marks::SIGN + 8.0 + 28.0).ceil()
}

/// The room that is left in a bar. What matters most asks first, so that a
/// language with longer words has fewer things there and none outside.
pub struct Room(pub f32);

impl Room {
    /// Takes it, if there is so much, with the gap beside it.
    pub fn fits(&mut self, wide: f32) -> bool {
        let yes = self.0 >= wide + m::TIGHT;
        if yes {
            self.0 -= wide + m::TIGHT;
        }
        yes
    }
}

/// How wide a button with only a sign is.
pub const SIGN_BUTTON: f32 = 26.0;

pub fn signed(id: &'static str, word: SharedString, k: Mark, quiet: bool, on_click: impl Fn(&ClickEvent, &mut WindowCx) + 'static) -> Control {
    let wide = signed_width(&word);
    let said = word.clone();
    control(id, wide, m::CONTROL_HEIGHT, move |g, b, s: ControlState| {
        let p = theme::palette();
        let b = style::snap(g, b);
        if !quiet || (s.enabled && (s.hovered || s.pressed)) {
            olo_kit::widgets::button_face(g, b, s);
        }
        let ink = style::c(p.control_text);
        let text = style::text_width_app(&said, style::PLAIN_SIZE, &marks::plain());
        let all = marks::SIGN + 8.0 + text;
        let x = b.center().x - px(all / 2.0);
        let sign = if matches!(id, "done" | "all-done") && k == Mark::Tick { marks::done(&p, p.button_face(s.pressed, s.hovered).gradient.1) } else { ink };
        marks::mark(g, k, point(x + px(marks::SIGN / 2.0), b.center().y), sign);
        style::label(g, x + px(marks::SIGN + 8.0), b.center().y, style::Align::Left, said.clone(), style::PLAIN_SIZE, marks::plain(), ink);
    })
    .look((k, word.clone(), quiet))
    .focusable()
    .agent("Button", word, None)
    .on_click(on_click)
}

/// The frame of a header: its ground and the line under it.
fn header() -> Element {
    let ground = canvas(|g, b| {
        let p = theme::palette();
        style::fill_rect(g, style::snap(g, b), style::c(p.panel_background));
        style::hline_above(g, b.left(), b.right(), b.bottom(), marks::line(&p));
    })
    .paint_key(1)
    .absolute()
    .inset_0();
    div().relative().w_full().h(px(HEADER)).flex_shrink_0().px(px(14.0)).flex().flex_row().items_center().gap(px(m::TIGHT)).child(ground)
}

fn space() -> Element {
    div().flex_1().min_w(px(4.0))
}

/// A line of text as wide as its words, that is cut where there is less
/// room. (Text that may be cut has no width of its own.)
pub fn line(said: impl Into<SharedString>, points: f32, bold: bool) -> Element {
    let said = said.into();
    let font = if bold { marks::bold() } else { marks::plain() };
    let wide = style::text_width(said.clone(), points, font).ceil() + px(1.0);
    div().w(wide).flex_shrink().min_w(px(24.0)).child(StringView::new(said).size(points).bold(bold).cut(true))
}

/// The title of what the list shows. Its words stand on the line of the
/// smaller ones beside it, as a button's do.
const TITLE: f32 = 19.0;

fn title(said: impl Into<SharedString>) -> Element {
    const POINTS: f32 = TITLE;
    let said = said.into();
    let wide = style::text_width(said.clone(), POINTS, marks::bold()).ceil() + px(1.0);
    let key = style::key(&said);
    canvas(move |g, b| {
        let on = style::baseline_at(g, b.center().y, style::PLAIN_SIZE);
        style::label_on_baseline_fit(g, b.left(), on, style::Align::Left, said.clone(), POINTS, marks::bold(), style::c(theme::palette().panel_text), b.size.width);
        olo_kit::agent::record(g, olo_kit::agent::Node { role: "Heading", name: Some(said.clone()), bounds: b, enabled: true, ..Default::default() });
    })
    .paint_key(key)
    .w(wide)
    .h_full()
    .flex_shrink()
    .min_w(px(40.0))
}

/// The field that opens the search. It only looks like one: what is typed
/// goes in the pop-up that takes its place.
fn find_field(cx: &Cx<Main>, v: &Main, wide: f32) -> Element {
    let words = if let At::Search(q) = &v.at { q.clone() } else { String::new() };
    let empty = words.is_empty();
    let said = if empty { w("Search") } else { words.clone().into() };
    control("find", wide, m::CONTROL_HEIGHT, move |g, b, s: ControlState| {
        let p = theme::palette();
        let b = style::snap(g, b);
        style::fill_rect(g, b, style::c(p.document_background));
        style::frame_rect(g, b, if s.focused { style::c(p.control_highlight) } else { style::shade(&p, p.panel_background, 1.4) });
        let quiet = marks::quiet(&p, p.document_background);
        let cy = b.center().y;
        marks::mark(g, Mark::Find, point(b.left() + px(15.0), cy), quiet);
        let mut end = b.right() - px(9.0);
        if wide > 120.0 && empty {
            end = style::label(g, end, cy, style::Align::Right, "⌘F", 12.0, marks::plain(), quiet).left() - px(6.0);
        }
        let x = b.left() + px(28.0);
        style::label_fit(g, x, cy, style::Align::Left, said.clone(), style::PLAIN_SIZE, marks::plain(), if empty { quiet } else { style::c(p.document_text) }, end - x);
    })
    .look(words.clone())
    .focusable()
    .agent_value("SearchInput", w("Search"), words)
    .tip(w("Search all mail"))
    .on_click(does(cx, "find"))
    .into_element()
}

fn quiet(said: impl Into<SharedString>) -> StringView {
    StringView::new(said).color(style::secondary_text(&theme::palette()))
}

/// A remark in a bar, in the room that its buttons leave: all of it, or
/// nothing. A few letters of it would say nothing.
pub fn remark(said: String) -> Element {
    let line = px(style::PLAIN_SIZE * style::LINE_HEIGHT);
    let draws = canvas(move |g, b| {
        if said.is_empty() || style::text_width(said.clone(), style::PLAIN_SIZE, marks::plain()) > b.size.width {
            return;
        }
        let ink = style::secondary_text(&theme::palette());
        style::label(g, b.left(), b.center().y, style::Align::Left, said.clone(), style::PLAIN_SIZE, marks::plain(), ink);
        g.agent(agent::Node { role: "Label", name: Some(said.clone().into()), bounds: b, enabled: true, ..Default::default() });
    });
    div().flex_1().min_w_0().h(line).child(draws.w_full().h(line)).into_element()
}

/// How much is unread from people, and how much came by itself.
fn unread_words(v: &Main) -> Option<String> {
    if !matches!(v.at, At::Mailbox(Mailbox::Inbox, _)) {
        return None;
    }
    let places = v.at.places(&v.book);
    let of = |groups: &[Group]| -> i64 {
        let unread = |a: &Acc, n: i64, g: Group| a.counts.get(&(n, g)).map_or(0, |c| if v.book.choices.hold(&a.key).holds() { c.known().unread } else { c.unread });
        places.iter().map(|(a, n)| groups.iter().map(|g| unread(&v.book.accounts[*a], *n, *g)).sum::<i64>()).sum()
    };
    let people = of(&[Group::Priority, Group::People]);
    let rest = of(&[Group::Notifications, Group::Newsletters]);
    Some(match (people, rest) {
        (0, 0) => w("All read").into(),
        (p, 0) => say!("{} from people", figure(p as usize)),
        (0, r) => say!("{} automatic", figure(r as usize)),
        (p, r) => say!("{} from people, {} automatic", figure(p as usize), figure(r as usize)),
    })
}

/// Over the list: where it is, and which list it is.
fn list_header(v: &mut Main, wide: f32, cx: &mut Cx<Main>) -> Element {
    let mut row = header();
    let without_side = v.wide < STRIP || v.settings.side == Side::Hidden;
    if without_side {
        row = row.child(tool("open-side", w("Sidebar"), Mark::Side, does(cx, "sidebar")));
    }
    let search = v.at.is_search();
    if v.at.is_new() {
        let all = Button::new(w("Accept All")).id("accept-all").beside(style::PLAIN_SIZE).enabled(v.laid.others.iter().any(|o| !o)).on_click(does(cx, "accept-all"));
        return row.child(tool("back", w("Back to the Inbox"), Mark::Left, does(cx, "back"))).child(title(v.at.name(&v.book))).child(space()).child(all).into_element();
    }
    if let Some(g) = v.only {
        // The page of a kind, with what does something to all of it.
        let (all, unread) = v.laid.kinds.get(&g).copied().unwrap_or_default();
        let (word, all_done) = (w("Mark All Done"), does_that(cx, format!("kind-done:{}", acts::kind_word(g))));
        // (With its word where that leaves room for the name and what is at
        // the end. Not after ‹: a mail has its own Done there, and a click
        // for one mail would do it to all of them.)
        let name = f32::from(style::text_width(acts::kind(g), TITLE, marks::bold()));
        let new = if wide > 330.0 { button_width(&w("New Mail"), false) } else { SIGN_BUTTON };
        let find = match v.over_list() {
            false => 0.0,
            true if wide > 640.0 => 200.0,
            true => SIGN_BUTTON,
        };
        let signs = if without_side { 2.0 } else { 1.0 } * (SIGN_BUTTON + m::TIGHT);
        let done = if name + signed_width(&word) + new + find + signs + 2.0 * 14.0 + 8.0 + 4.0 * m::TIGHT <= wide {
            signed("all-done", word, Mark::Tick, false, all_done)
        } else {
            tool("all-done", word, Mark::Tick, all_done)
        };
        let done = done.enabled(v.at.may(&v.book) && v.at.is_inbox());
        let said = if unread > 0 { count(unread, "1 unread", "{n} unread") } else { count(all, "1 conversation", "{n} conversations") };
        row = row.child(tool("back", w("Back to the Inbox"), Mark::Left, does(cx, "back"))).child(title(acts::kind(g)));
        row = if wide > 420.0 { row.child(div().ml(px(8.0)).flex_1().min_w_0().child(remark(said))) } else { row.child(space()) };
        row = row.child(done);
        return ends(v, row, wide, cx).into_element();
    }
    row = row.child(title(if search { w("Search") } else { v.at.name(&v.book) }));
    let from = v.place_words();
    if !from.is_empty() && wide > 380.0 {
        row = row.child(line(from, style::PLAIN_SIZE, false).ml(px(4.0)).text_color(style::secondary_text(&theme::palette())));
    }
    if search {
        let saved = matches!(&v.at, At::Search(q) if v.book.searches.iter().any(|s| s.query == *q));
        row = row.child(div().ml(px(4.0)).flex_1().min_w_0().child(quiet(searched(v)).cut(true)));
        if !saved && wide > 300.0 && !matches!(&v.at, At::Search(q) if q.trim().is_empty()) {
            row = row.child(Button::new(w("Save Search…")).id("save-search").beside(style::PLAIN_SIZE).on_click(does(cx, "save-search")));
        }
    } else {
        let kind = list::list_name(v.list_kind());
        let lists = cx.listener(|v: &mut Main, e: &ClickEvent, cx| {
            let on = v.list_kind();
            let mut menu = Menu::new(w("List"));
            for l in List::ALL {
                menu = menu.item(list::list_name(l), format!("list:{}", l.word())).checked(l == on);
            }
            let menu = menu.separator().item(w("Open Mail Over the List"), "open-mail").checked(v.settings.over);
            v.menu_at_point(menu, e.position(), cx);
        });
        // (Room for the word it is for comes first, and the name of the place
        // before that. View ▸ List has the same.)
        let word = if wide > 280.0 { kind.clone() } else { w("List") };
        let name = f32::from(style::text_width(v.at.name(&v.book), TITLE, marks::bold()));
        let others = if wide > 330.0 { button_width(&w("New Mail"), false) } else { 28.0 };
        // (With the arrow of a menu, and what is around them all.)
        if name + button_width(&word, false) + 16.0 + others + 2.0 * 14.0 + 3.0 * m::TIGHT <= wide {
            row = row.child(div().ml(px(m::TIGHT)).child(Button::new(word).id("list").menu().beside(style::PLAIN_SIZE).agent_value(kind).on_click(lists)));
        }
        if let Some(said) = unread_words(v).filter(|_| wide > 520.0) {
            row = row.child(div().ml(px(8.0)).flex_1().min_w_0().child(remark(said)));
        } else {
            row = row.child(space());
        }
    }
    ends(v, row, wide, cx).into_element()
}

/// New Mail, and the field for search when no mail stands beside the list.
fn ends(v: &mut Main, mut row: Element, wide: f32, cx: &mut Cx<Main>) -> Element {
    let may = !v.book.read_only;
    if !v.at.is_search() {
        let new = if wide > 330.0 {
            Button::new(w("New Mail")).id("new-mail").beside(style::PLAIN_SIZE).enabled(may).on_click(does(cx, "new-mail")).into_element()
        } else {
            tool("new-mail", w("New Mail"), Mark::Draft, does(cx, "new-mail")).enabled(may).into_element()
        };
        row = row.child(new);
    }
    if v.over_list() {
        let find = if wide > 640.0 { find_field(cx, v, 200.0) } else { tool("find", w("Search"), Mark::Find, does(cx, "find")).into_element() };
        row = row.child(find);
    }
    row
}

/// Where was looked, and whether it goes on.
fn searched(v: &Main) -> String {
    let n = v.laid.items.len();
    match &v.away.state {
        _ if matches!(&v.at, At::Search(q) if q.trim().is_empty()) => w("All mail").into(),
        Looking::Yes => say!("Looking at {} too…", v.book.at(None)),
        _ => count(n, "1 found", "{n} found"),
    }
}

/// What can be done with what is chosen.
fn mail_header(v: &mut Main, wide: f32, cx: &mut Cx<Main>) -> Element {
    let mut row = header();
    let over = v.over_list();
    // (Done, Star, Delete, More and Search are always there.)
    let mut left = Room(wide - 2.0 * 14.0 - if over { 6.0 } else { 5.0 } * (SIGN_BUTTON + m::TIGHT) - m::SPACING);
    if over {
        row = row.child(tool("back", w("Back to the List"), Mark::Left, does(cx, "back")));
    }
    let on = v.on();
    let some = !on.is_empty() && matches!(v.spot, Some(Spot::Mail(_)));
    let may = some && acts::may(&on, &v.book);
    // (A draft by itself has none of what sorts mail.)
    let mail = some && !acts::unsent(&on);
    let gone = matches!(v.at, At::Mailbox(Mailbox::Trash | Mailbox::Spam, _));
    let starred = acts::all(&on, flag::STARRED);
    let done = may && (gone || v.in_inbox());
    if mail {
        let (word, k, command) = if gone { (w("Move to Inbox"), Mark::Inbox, "to-inbox") } else { (w("Done"), Mark::Tick, "done") };
        row = if wide > 340.0 && left.fits(signed_width(&word) - SIGN_BUTTON - m::TIGHT) {
            row.child(signed("done", word, k, false, does(cx, command)).enabled(done))
        } else {
            row.child(tool("done", word, k, does(cx, command)).enabled(done))
        };
        let star = if starred { (w("Remove Star"), Mark::Starred) } else { (w("Star"), Mark::Star) };
        row = row.child(tool("star", star.0, star.1, does(cx, "toggle-star")).enabled(may));
        // (What has no room is in the menu behind the last sign. Search and
        // Done with its word come after all of them.)
        let room = wide - if over { 32.0 } else { 0.0 };
        if room > 360.0 && left.fits(2.0 * SIGN_BUTTON + m::TIGHT) {
            let snooze = cx.listener(|v: &mut Main, e: &ClickEvent, cx| _ = more::snooze(v, Some(e.position()), cx));
            row = row.child(tool("set-aside", w("Set Aside"), Mark::Aside, does(cx, "set-aside")).enabled(may && !gone));
            row = row.child(tool("snooze", w("Snooze"), Mark::Clock, snooze).enabled(may && !gone));
        }
        if room > 420.0 && left.fits(SIGN_BUTTON) {
            row = row.child(tool("label", w("Label…"), Mark::Tag, does(cx, "label")).enabled(may));
        }
    }
    if some {
        let room = wide - if over { 32.0 } else { 0.0 };
        if room > 520.0 && v.marked.is_empty() && crate::apps::has("tickbox") && left.fits(SIGN_BUTTON) {
            row = row.child(tool("task", w("Make a Task…"), Mark::Task, does(cx, "task")));
        }
        row = row.child(tool("trash", w("Delete"), Mark::Trash, does(cx, "trash")).enabled(may && !matches!(v.at, At::Mailbox(Mailbox::Trash, _))));
        let more = cx.listener(|v: &mut Main, e: &ClickEvent, cx| {
            let menu = v.short_menu(cx);
            v.menu_at_point(menu, e.position(), cx);
        });
        row = row.child(tool("more", w("More"), Mark::More, more));
    }
    row = row.child(space());
    if some && v.marked.is_empty() && wide > 440.0 && left.fits(SIGN_BUTTON) {
        row = row.child(tool("open-window", w("Open in Its Own Window"), Mark::Window, does(cx, "open-window")));
    }
    let field = (wide * 0.24).clamp(120.0, 200.0).round();
    let find = if wide > 560.0 && left.fits(field - SIGN_BUTTON - m::TIGHT) { find_field(cx, v, field) } else { tool("find", w("Search"), Mark::Find, does(cx, "find")).into_element() };
    row = row.child(find);
    row.into_element()
}

/// Which mail of the list this is, and how many there are.
pub fn place_in_list(v: &Main) -> Option<(usize, usize)> {
    let Some(Spot::Mail(id)) = &v.spot else { return None };
    let at = v.laid.line_of(id)?;
    let mails = |to: usize| v.laid.lines[..to].iter().filter(|l| matches!(l, crate::lay::Line::Mail(..))).count();
    Some((mails(at) + 1, mails(v.laid.lines.len())))
}

/// In place of a mail, when several are marked.
fn several(v: &mut Main, cx: &mut Cx<Main>) -> Element {
    let on = v.on();
    let (may, any) = (acts::may_sort(&on, &v.book), acts::may(&on, &v.book));
    // (Wide enough for the longest of them, so that they are two columns.)
    let button = |word: SharedString, command: &'static str| {
        let may = if command == "trash" { any } else { may };
        Button::new(word).id(format!("all-{command}")).enabled(may).min_width(124.0).on_click(does(cx, command))
    };
    let unread = acts::any_unread(&on);
    let row = |a: Button, b: Button| div().flex().flex_row().gap(px(m::SPACING)).child(a).child(b);
    let read = if unread { w("Mark as Read") } else { w("Mark as Unread") };
    let at = cx.listener(|v: &mut Main, e: &ClickEvent, cx| _ = more::snooze(v, Some(e.position()), cx));
    let snooze = Button::new(w("Snooze…")).id("all-snooze").enabled(may).min_width(124.0).on_click(at);
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(m::SPACING))
        .child(StringView::new(v.marked_words()).size(19.0).bold(true))
        .child(div().h(px(4.0)))
        .child(row(button(w("Done"), "done"), button(read, "toggle-read")))
        .child(row(button(w("Set Aside"), "set-aside"), snooze))
        .child(row(button(w("Label…"), "label"), button(w("Move…"), "move")))
        .child(row(button(w("Delete"), "trash"), Button::new(w("Select None")).id("select-none").min_width(124.0).on_click(does(cx, "select-none"))))
        .into_element()
}

/// The mail, or what stands in its place.
fn mail(v: &mut Main, wide: f32, cx: &mut Cx<Main>) -> Element {
    let p = theme::palette();
    let head = mail_header(v, wide, cx);
    let body = if !v.marked.is_empty() {
        several(v, cx)
    } else if v.reader.id.is_none() {
        // (Nothing is chosen, or the line of a kind is.)
        let said = match &v.spot {
            Some(Spot::Kind(g)) => {
                let all = v.laid.of(*g);
                let unread = all.iter().filter(|i| v.laid.items[**i].e.is(flag::UNREAD)).count();
                format!(
                    "{}: {}",
                    acts::kind(*g),
                    if unread > 0 {
                        say!("{}, {}", count(all.len(), "1 conversation", "{n} conversations"), count(unread, "1 unread", "{n} unread"))
                    } else {
                        count(all.len(), "1 conversation", "{n} conversations")
                    }
                )
            }
            _ => String::new(),
        };
        div().size_full().flex().items_center().justify_center().child(quiet(said)).into_element()
    } else {
        reader::view(v, cx)
    };
    div().size_full().flex().flex_col().bg(style::c(crate::pane::ground(&p))).child(head).child(div().flex_1().min_h_0().w_full().child(body)).into_element()
}

/// The list under its header.
fn list_part(v: &mut Main, wide: f32, cx: &mut Cx<Main>) -> Element {
    let p = theme::palette();
    let head = list_header(v, wide, cx);
    div().size_full().flex().flex_col().bg(style::c(p.document_background)).child(head).child(div().flex_1().min_h_0().w_full().child(list::view(v, cx))).into_element()
}

/// Why this program can't look up a sign-in, in the words that Olo has for it.
pub fn no_keyring(locked: bool) -> SharedString {
    if locked { w("The login keyring is locked.") } else { w("There is no login keyring.") }
}

/// What is wrong with an account, in a few words, and what helps.
pub fn wrong(a: &Acc) -> Option<(String, Option<(SharedString, String)>)> {
    let integrations = || Some((w("Open Integrations"), "integrations".to_owned()));
    if let Some(t) = &a.trouble {
        return Some((say!("the copy on this computer can’t be used: {}", t), Some((w("Try Now"), "sync".into()))));
    }
    let token = || Some((w("New Token…"), format!("fastmail-token:{}", a.key)));
    if !a.allowed {
        return Some((w("Olo may not read this account’s mail.").into(), integrations()));
    }
    let now = mailroom_engine::clock::seconds();
    Some(match a.state.why {
        Why::Fine | Why::Offline => return None,
        Why::SignIn if a.is_fastmail() => (w("Fastmail doesn’t accept the API token any more.").into(), token()),
        Why::NotAllowed if a.is_fastmail() => (w("the API token opens no mail.").into(), token()),
        Why::SignIn => (w("sign in again.").into(), integrations()),
        why @ (Why::NoKeyring | Why::Locked) => (no_keyring(why == Why::Locked).into(), Some((w("Try Now"), "sync".into()))),
        Why::NotAllowed => (w("Olo may not read this account’s mail.").into(), integrations()),
        Why::Off => (w("the Gmail API is off for this account.").into(), Some((w("Turn On…"), format!("turn-on:{}", a.key)))),
        Why::Later => {
            let left = (a.state.until - now).max(0);
            let again = match left {
                0..60 => w("Trying again in a moment.").to_string(),
                l => count(((l + 30) / 60) as usize, "Trying again in 1 minute.", "Trying again in {n} minutes."),
            };
            (say!("{} can’t be reached. {}", a.at, again), Some((w("Try Now"), "sync".into())))
        }
        Why::Other => {
            (if a.state.words.is_empty() { say!("{} refused the last check.", a.at) } else { say!("{} refused the last check: {}", a.at, a.state.words) }, Some((w("Try Now"), "sync".into())))
        }
    })
}

type Foot = (String, Vec<(SharedString, String)>);

/// The least width of a window that offers to open email links.
const OFFER: f32 = 560.0;

fn is_offline(v: &Main) -> bool {
    !olo_net::online() || v.book.accounts.iter().filter(|a| a.allowed).any(|a| a.state.why == Why::Offline)
}

/// The one thing that is worth a line now. `floats`: the panel tells of the
/// letter that leaves.
fn state_line(v: &Main, leaves: Option<&Leaves>, floats: bool) -> Option<Foot> {
    let b = &v.book;
    let waiting: usize = b.accounts.iter().map(|a| a.waiting.changes).sum();
    let refused: usize = b.accounts.iter().map(|a| a.waiting.refused.len()).sum();
    let offline = is_offline(v);
    let now = clock::seconds();
    if let Some(l) = outbox::trouble(&b.errands) {
        return Some(l);
    }
    if let Some(l) = leaves.filter(|_| !floats) {
        return Some(l.line(now));
    }
    if let Some(l) = outbox::going(&b.errands, now, leaves.map(|l| l.n)).filter(|_| !offline) {
        return Some(l);
    }
    if refused > 0 {
        let at = b.at_some(|a| !a.waiting.refused.is_empty());
        return Some((words::fill(count(refused, "{} refused 1 change.", "{} refused {n} changes.").into(), &[&at]), vec![(w("Show"), "refused".into())]));
    }
    let of = |a: &Acc, said: String| {
        let mut c = said.chars();
        let capital = c.next().map(|x| x.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
        if b.accounts.iter().filter(|a| a.is_here()).count() > 1 { format!("{}: {said}", a.name) } else { capital }
    };
    if offline {
        // (One that goes later isn't waiting for this.)
        let mails = b.errands.iter().filter(|e| matches!(e.state, State::Waiting | State::Going) && e.due <= now).count();
        let at = b.at_some(|a| a.waiting.changes > 0);
        let said = match (waiting, mails) {
            (0, 0) => None,
            (n, 0) => Some(words::fill(count(n, "Offline. 1 change goes to {} when you’re back.", "Offline. {n} changes go to {} when you’re back.").into(), &[&at])),
            (0, n) => Some(count(n, "Offline. 1 mail goes out when you’re back.", "Offline. {n} mails go out when you’re back.")),
            (n, k) => Some(say!("Offline. {} and {} go out when you’re back.", count(n, "1 change", "{n} changes"), count(k, "1 mail", "{n} mails"))),
        };
        if let Some(said) = said {
            return Some((said, Vec::new()));
        }
        let last = b.accounts.iter().map(|a| a.state.synced).max().unwrap_or(0);
        let said = if last > 0 { say!("Offline. Last checked at {}.", words::moment(last, &v.now)) } else { w("Offline.").into() };
        return Some((said, Vec::new()));
    }
    // (This is about the window, and not about one account.)
    if let Some((said, act)) = b.accounts.iter().filter(|a| a.allowed).find(|a| matches!(a.state.why, Why::NoKeyring | Why::Locked)).and_then(|a| wrong(a)) {
        return Some((said, act.into_iter().collect()));
    }
    // (One that was never allowed is on the page with the accounts, not
    // here for ever.)
    if let Some((a, (said, act))) = b.accounts.iter().filter(|a| a.allowed).find_map(|a| wrong(a).map(|f| (a, f))) {
        return Some((of(a, said), act.into_iter().collect()));
    }
    // (What follows can stay for good. Who leaves it standing hears of a new
    // version all the same.)
    if let Some(l) = update_line(v) {
        return Some(l);
    }
    // (A build that stays so has nothing to turn off.)
    if mailroom_engine::guard::stays_read_only() {
        return Some((w("This version only reads. Nothing changes in your accounts.").into(), Vec::new()));
    }
    if b.read_only {
        return Some((w("Read-only. Changes are off.").into(), vec![(w("Turn Off…"), "read-only:ask".into())]));
    }
    // One account that is, when this is about its mail.
    let here = v.on().first().map(|o| o.id.account.to_string()).or_else(|| v.at.account().map(str::to_owned));
    if let Some(a) = here.and_then(|a| b.account(&a)).filter(|a| a.read_only) {
        return Some((of(a, w("read-only. Changes are off.").into()), vec![(w("Turn Off…"), format!("read-only:ask:{}", a.key))]));
    }
    // An offer comes last, and only where its buttons leave room for it.
    let Opens::Elsewhere(app) = &v.links else { return None };
    if !v.settings.ask_links || v.not_now || v.wide < OFFER {
        return None;
    }
    let said = app.as_ref().map_or_else(|| w("No app opens email links.").into(), |a| say!("Email links open in {}.", a));
    Some((said, vec![(w("Don’t Ask Again"), "ask-links:no".into()), (w("Not Now"), "mail-links-later".into()), (w("Use Mailroom"), "mail-links".into())]))
}

/// A new version of Mailroom, and how far it is. What there is needs room for
/// its buttons; what happens is told in any window. What goes on is at the
/// right, as in an alert.
fn update_line(v: &Main) -> Option<Foot> {
    let of = |word: &'static str, command: &str| (w(word), command.to_owned());
    Some(match &v.doing {
        Doing::Asks => (w("Asking GitHub…").into(), vec![of("Stop", "update:stop")]),
        Doing::Gets(r, part) => (say!("Getting Mailroom {}… {}%", r, part), vec![of("Stop", "update:stop")]),
        Doing::Installs(r) => (say!("Installing Mailroom {}…", r), Vec::new()),
        Doing::Waits(r) => (say!("Mailroom {} is ready to install.", r), Vec::new()),
        Doing::Installed(r) => (say!("Mailroom {} is installed. Quit Mailroom and start it again.", r), Vec::new()),
        Doing::Failed(r, why) => (say!("Mailroom {} couldn’t be installed: {}. Nothing was changed.", r, why), vec![of("Later", "update:later"), of("Try Again", "update:install")]),
        Doing::Nothing if v.wide < OFFER => return None,
        Doing::Nothing => match v.update? {
            // (Where its installer didn't put it, the person knows how it came there.)
            Offer::New(r) | Offer::NewerOlo(r) => {
                let get = v.can_update.then(|| of("Install", "update:install"));
                (say!("Mailroom {} is available.", r), [of("Later", "update:later"), of("What’s New", "update:news")].into_iter().chain(get).collect())
            }
        },
    })
}

fn foot_line(f: Foot, cx: &mut Cx<Main>) -> Element {
    let line = canvas(|g, b| {
        let p = theme::palette();
        style::fill_rect(g, style::snap(g, b), style::c(p.panel_background));
        style::hline(g, b.left(), b.right(), b.top(), marks::line(&p));
    })
    .paint_key(4)
    .absolute()
    .inset_0();
    let mut row = div().relative().w_full().h(px(FOOT)).flex_shrink_0().px(px(m::WINDOW_INSET)).flex().flex_row().items_center().gap(px(m::SPACING)).child(line);
    row = row.child(div().flex_1().min_w_0().child(quiet(f.0).cut(true)));
    for (word, command) in f.1 {
        let id = format!("state-{command}");
        row = row.child(Button::new(word).id(id).small().beside(style::PLAIN_SIZE).on_click(does_that(cx, command)));
    }
    row.into_element()
}

/// The line between two columns.
fn column_edge(at: f32) -> Element {
    canvas(|g, b| style::vline_left_of(g, b.right(), b.top(), b.bottom(), marks::line(&theme::palette()))).paint_key(6).absolute().top(px(0.0)).bottom(px(0.0)).left(px(at - 2.0)).w(px(2.0))
}

/// What the sidebar takes: itself, the strip, or nothing.
fn side_width(v: &Main, wide: f32) -> (f32, bool) {
    match v.settings.side {
        Side::Hidden => (0.0, false),
        _ if wide < STRIP => (0.0, false),
        Side::Full if wide >= FULL => match v.side_pane.panes(wide, LEAST_REST) {
            Panes::Both(w) => (w, true),
            _ => (side::STRIP, false),
        },
        _ => (side::STRIP, false),
    }
}

/// The list and a mail need this much beside the sidebar.
const LEAST_REST: f32 = 700.0;

/// How wide the list is beside a mail.
fn list_width(v: &Main, rest: f32) -> f32 {
    match v.list_pane.panes(rest, MAIL) {
        Panes::Both(w) => w,
        _ => rest - MAIL,
    }
}

/// Where a mail stands: from where, and how wide.
fn mail_part(v: &Main, wide: f32) -> (f32, f32) {
    let at = side_width(v, wide).0;
    let list = if v.over_list() { 0.0 } else { list_width(v, wide - at) };
    (at + list, wide - at - list)
}

fn columns(v: &mut Main, (wide, high): (f32, f32), cx: &mut Cx<Main>) -> Element {
    let p = theme::palette();
    let (at, full) = side_width(v, wide);
    let rest = wide - at;
    let over = v.over_list();
    let mut row = div().relative().flex_1().min_h_0().flex().flex_row();
    if at > 0.0 {
        let part = if full { side::view(v, cx) } else { side::strip(v, high, cx) };
        row = row.child(div().w(px(at)).flex_shrink_0().h_full().child(part));
    } else {
        v.side.shown = false;
    }
    let mut list_wide = rest;
    // (While the sidebar lies over it a mail doesn't show: the page would lie
    // over the sidebar.)
    if over && v.shows_mail() {
        row = row.child(div().flex_1().min_w_0().h_full().child(mail(v, rest, cx)));
    } else if over {
        row = row.child(div().flex_1().min_w_0().h_full().child(list_part(v, rest, cx)));
    } else {
        list_wide = list_width(v, rest);
        row = row
            .child(div().w(px(list_wide)).flex_shrink_0().h_full().child(list_part(v, list_wide, cx)))
            .child(div().flex_1().min_w_0().h_full().child(mail(v, rest - list_wide, cx)))
            .child(column_edge(at + list_wide));
    }
    if full {
        let moved = cx.listener(|v: &mut Main, _: &(), cx| {
            if v.side_pane.collapsed() {
                v.side_pane.set_collapsed(false);
                v.settings.side = Side::Strip;
            }
            v.settings.side_width = Some(v.side_pane.width());
            if !v.side_pane.dragging() {
                v.save();
            }
            cx.invalidate();
        });
        row = row.child(side_divider_within(&v.side_pane, at, "Sidebar", moved));
    }
    if !over {
        let moved = cx.listener(|v: &mut Main, _: &(), cx| {
            // (It has no way to be put away: mail can open over it.)
            v.list_pane.set_collapsed(false);
            v.settings.list_width = Some(v.list_pane.width());
            if !v.list_pane.dragging() {
                v.save();
            }
            cx.invalidate();
        });
        row = row.child(side_divider_within(&v.list_pane, at + list_wide, "List", moved));
    }
    if v.over {
        let sw = v.side_pane.width().min(wide - 60.0).max(170.0);
        let shadow = canvas(|g, b| style::soft_shadow(g, style::snap(g, b), &theme::palette())).paint_key(8).absolute().inset_0();
        let away = cx.listener(|v: &mut Main, _: &MouseDownEvent, cx| {
            v.over = false;
            cx.stop_propagation();
            cx.invalidate();
        });
        row = row
            .child(div().absolute().inset_0().occlude().on_mouse_down(MouseButton::Left, away))
            .child(div().absolute().left(px(0.0)).top(px(0.0)).bottom(px(0.0)).w(px(sw)).occlude().bg(sidebar::ground(&p)).child(shadow).child(side::view(v, cx)));
    }
    row.into_element()
}

pub fn body(v: &mut Main, cx: &mut Cx<Main>) -> Element {
    let p = theme::palette();
    v.go_on(cx);
    let vs = cx.viewport_size();
    let (wide, high) = (f32::from(vs.width), f32::from(vs.height) - olo_kit::menu::BAR_HEIGHT);
    if v.wide != wide {
        let was = std::mem::replace(&mut v.wide, wide);
        // (A mail that stood beside its list stays, with room for one only
        // when it was opened.)
        if (was < BESIDE) != (wide < BESIDE) || (was < list::ONE) != (wide < list::ONE) {
            cx.send(Msg::Command("fits".into()));
        }
    }
    v.focused = v.focus.is_focused(cx) && cx.is_window_active();
    let mut floating = None;
    let main = if let Some(t) = &v.book.trouble {
        EmptyState::new(w("Mailroom’s own file can’t be used")).icon("warning").detail(t.to_string()).action(w("Try Again"), does(cx, "sync")).into_element()
    } else if !v.book.loaded {
        ground(&p)
    } else if v.welcomes() {
        welcome::view(v, wide, high, cx)
    } else {
        let leaves = outbox::leaves(&v.book.errands, clock::seconds(), is_offline(v));
        v.count_down(leaves.is_some(), cx);
        let part = mail_part(v, wide);
        let floats = high >= LOW && leaves.as_ref().is_some_and(|l| float::fits(v, l, part.1));
        let foot = state_line(v, leaves.as_ref(), floats).filter(|_| high >= LOW || leaves.is_some());
        let room = high - olo_kit::menu::BAR_HEIGHT - if foot.is_some() { FOOT } else { 0.0 };
        let row = columns(v, (wide, room), cx);
        let mut all = div().relative().size_full().flex().flex_col().child(row);
        // (A mail has its buttons at its foot, and a list has nothing there.)
        let under = if foot.is_some() { FOOT } else { 0.0 } + if v.shows_mail() { reader::ANSWERS } else { 0.0 };
        floating = leaves.filter(|_| floats).map(|l| (l, part, f32::from(vs.height) - under));
        if let Some(f) = foot {
            all = all.child(foot_line(f, cx));
        }
        all.into_element()
    };
    let (leaves, part, end) = floating.map_or((None, (0.0, 0.0), 0.0), |(l, part, end)| (Some(l), part, end));
    float::keep(v, leaves, part, end, cx);
    // (The menus last: they are checked as things show now.)
    let bar = MenuBar::of(v, cx, |v, cx| v.menus(cx));
    let focus = v.focus.clone();
    let ghost = list::ghost(v, point(px(0.0), px(0.0)));
    div()
        .size_full()
        .relative()
        .flex()
        .flex_col()
        .bg(style::c(p.panel_background))
        .track_focus(&focus)
        .on_key_down(cx.listener(|v: &mut Main, e: &KeyDownEvent, cx| {
            if v.key(e, cx) {
                cx.stop_propagation();
            }
        }))
        .on_mouse_move(cx.listener(|v: &mut Main, e: &MouseMoveEvent, cx| list::moved(v, e, cx)))
        .on_mouse_up(MouseButton::Left, cx.listener(|v: &mut Main, e: &MouseUpEvent, cx| list::released(v, e, cx)))
        .child(bar)
        .child(div().flex_1().min_h_0().w_full().child(main))
        .children(ghost)
        .into_element()
}

fn ground(p: &Palette) -> Element {
    // (The copies are being opened: that takes a moment, and no words.)
    let mark =
        canvas(|g, b: Bounds<Pixels>| g.agent(agent::Node { role: "Status", name: Some(w("Opening your mail")), bounds: b, enabled: true, ..Default::default() })).paint_key(9).absolute().inset_0();
    div().relative().size_full().bg(style::c(p.document_background)).child(mark).into_element()
}
