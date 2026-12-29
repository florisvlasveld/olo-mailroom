//! How a letter looks: who gets it, the tools, the text with what stands
//! under it, and the buttons at its foot. What fits is counted here, so
//! that a low or narrow window loses the least of it first.

use std::{cell::RefCell, collections::HashMap, sync::Arc};

use mailroom_engine::{answer::outside, clock, model::Address, post::State};
use olo_kit::{
    Bounds, ClickEvent, Corner, Cx, Element, FontStyle, FontWeight, InteractiveElement as _, IntoElement as _, KeyDownEvent, Menu, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Painter,
    ParentElement as _, Pixels, SharedString, Styled as _, View, WindowCx, agent, canvas, div,
    editor::{self, Options},
    menu::popup,
    metrics as m, point, px, quad, size, style, theme,
    widgets::{Button, Control, ControlState, MenuField, SCROLL_BAR, ScrollView, StringView, button_face, control},
};

use super::{Event, FONTS, Write, sign, text};
use crate::{
    begin::Drawn,
    filled,
    hub::hub,
    marks::{self, Mark},
    outbox, people,
    rich::{self, Doc, doc},
    settings::Settings,
    sizes::sized,
    view::{Room, SIGN_BUTTON, signed, signed_width, tool},
    words::{self, count, w},
};

/// A line of people, and the room above and below the lines.
const LINE: f32 = 28.0;
const PAD: f32 = 4.0;
/// The tools, and the buttons at the foot.
const TOOLS: f32 = 36.0;
/// How wide it is with everything in it, without the fonts, and without the
/// sizes too.
const ALL_TOOLS: f32 = 536.0;
const FEWER_TOOLS: f32 = 366.0;
const LEAST_TOOLS: f32 = 302.0;
/// How far it is from the text that it is about.
const BESIDE: f32 = 6.0;
const FOOT: f32 = 46.0;
/// The text is never lower than this, and is this high when it is empty.
const LEAST: f32 = 52.0;
/// The same where even that isn't there, and over a signature, which stands
/// as far below the last line as others will see it: one line.
const ONE: f32 = 42.0;
/// An answer with less room than this for its rows has them on one line.
const FEW: f32 = 100.0;
const USUAL: f32 = 108.0;
/// The text's own margins.
const INSET: (f32, f32) = (18.0, 12.0);
/// A file under the text.
const FILE: f32 = 34.0;
/// Words before a row.
const NAMES: f32 = 72.0;
/// Between things in a line of people.
const GAP: f32 = 6.0;
/// The room above the signature and below what is under the text.
const UNDER: f32 = 6.0;
/// A signature in one line, where there is no room for it.
const SIGN_LINE: f32 = 22.0;

thread_local! {
    /// The signature that was read last. Several letters show the same one.
    static SIGNED: RefCell<Option<(String, Doc)>> = const { RefCell::new(None) };
}

/// Something in a line of people.
enum Item {
    Word(SharedString),
    Person(usize, usize),
    Does(SharedString, &'static str),
    More(usize),
    Typed(usize),
}

/// Lays out things of these widths over lines. The last one takes what is
/// left of its line, and at least its own width. Where each is, and how many
/// lines there are.
fn flow(wides: &[f32], gap: f32, room: f32) -> (Vec<(f32, usize)>, usize) {
    let (mut x, mut line) = (0.0, 0);
    let mut out = Vec::with_capacity(wides.len());
    for w in wides {
        if x > 0.0 && x + w > room {
            (x, line) = (0.0, line + 1);
        }
        out.push((x, line));
        x += w + gap;
    }
    (out, line + 1)
}

fn wide(said: &str, points: f32) -> f32 {
    style::text_width_app(said, points, &marks::plain()).ceil()
}

fn does(cx: &Cx<Write>, command: impl Into<String>) -> impl Fn(&ClickEvent, &mut WindowCx) + 'static {
    let command = command.into();
    cx.listener(move |v: &mut Write, _: &ClickEvent, cx| _ = v.run(&command, cx))
}

/// A line under a row of the letter.
fn rule() -> Element {
    canvas(|g, b| {
        let p = theme::palette();
        style::hline_above(g, b.left(), b.right(), b.bottom(), marks::ruled(&p, p.document_background));
    })
    .paint_key(21)
    .absolute()
    .inset_0()
}

/// The panel's ground, for the tools and the foot, with a line over it.
fn panel(above: bool, below: bool) -> Element {
    canvas(move |g, b| {
        let p = theme::palette();
        style::fill_rect(g, style::snap(g, b), style::c(p.panel_background));
        if above {
            style::hline(g, b.left(), b.right(), b.top(), marks::line(&p));
        }
        if below {
            style::hline_above(g, b.left(), b.right(), b.bottom(), marks::line(&p));
        }
    })
    .paint_key(22 + u64::from(above) * 2 + u64::from(below))
    .absolute()
    .inset_0()
}

/// The middle for words of this size, that puts them on the line of plain
/// words with their middle at `y`.
fn on_line(g: &Painter, y: Pixels, size: f32) -> Pixels {
    y + style::baseline_at(g, y, style::PLAIN_SIZE) - style::baseline_at(g, y, size)
}

/// The name before a row, or between people: on the line of what is beside
/// it, at every scale.
fn before(said: SharedString, across: f32, high: f32) -> Element {
    let key = style::key((said.as_ref(), across.to_bits(), high.to_bits()));
    canvas(move |g, b| {
        let p = theme::palette();
        let on = style::label_fit(g, b.left(), b.center().y, style::Align::Left, said.clone(), style::PLAIN_SIZE, marks::plain(), marks::quiet(&p, p.document_background), b.size.width);
        agent::record(g, agent::Node { role: "Label", name: Some(said.clone()), bounds: on, enabled: true, ..Default::default() });
    })
    .paint_key(key)
    .w(px(across))
    .h(px(high))
    .into_element()
}

/// Quiet words on the letter's own ground.
fn quiet(said: impl Into<SharedString>) -> StringView {
    let p = theme::palette();
    StringView::new(said).color(marks::quiet(&p, p.document_background))
}

/// Words that do something, without a button around them.
pub(crate) fn quiet_button(id: impl Into<SharedString>, said: SharedString, on_click: impl Fn(&ClickEvent, &mut WindowCx) + 'static) -> Control {
    let name = said.clone();
    control(id.into(), wide(&said, style::PLAIN_SIZE) + 8.0, 22.0, move |g, b, s: ControlState| {
        let p = theme::palette();
        let ink = if s.hovered || s.pressed { style::c(p.document_text) } else { marks::quiet(&p, p.document_background) };
        let on = style::label(g, b.center().x, b.center().y, style::Align::Center, name.clone(), style::PLAIN_SIZE, marks::plain(), ink);
        if s.hovered || s.focused {
            style::hline(g, on.left(), on.right(), style::baseline_at(g, b.center().y, style::PLAIN_SIZE) + px(2.0), ink);
        }
    })
    .look(said.clone())
    .focusable()
    .agent("Button", said, None)
    .on_click(on_click)
}

/// A tool of the text: a letter or a sign, that stays down while it is on.
/// It leaves the keyboard where it is.
fn format(id: &'static str, name: SharedString, sign: Result<Mark, char>, on: bool, cx: &Cx<Write>) -> Control {
    control(id, 26.0, 24.0, move |g, b, s: ControlState| {
        let p = theme::palette();
        let middle = b.center().y;
        let b = style::snap(g, b);
        if s.pressed || on {
            style::fill_rect(g, b, style::shade(&p, p.panel_background, 0.9));
            style::sunken(g, b, &p, false);
        } else if s.hovered && s.enabled {
            style::raised(g, b, &p);
        }
        let ink = style::c(p.panel_text);
        match sign {
            Ok(k) => marks::mark(g, k, b.center(), ink),
            Err(c) => {
                let mut font = style::ui_font(if c == 'B' { FontWeight::BOLD } else { FontWeight::MEDIUM });
                if c == 'I' {
                    font.style = FontStyle::Italic;
                }
                // (Larger than the words beside it, on their line.)
                let at = style::label(g, b.center().x, on_line(g, middle, 15.0), style::Align::Center, c.to_string(), 15.0, font, ink);
                if c == 'U' {
                    style::hline(g, at.left(), at.right(), style::baseline_at(g, middle, style::PLAIN_SIZE) + px(2.0), ink);
                }
            }
        }
    })
    .look((id, on))
    .agent("Button", name.clone(), Some(on))
    .tip(name)
    .on_click(does(cx, id))
}

fn stroke() -> Element {
    canvas(|g, b| style::vline(g, b.center().x, b.top(), b.bottom(), marks::line(&theme::palette()))).paint_key(23).w(px(3.0)).h(px(18.0)).flex_shrink_0()
}

/// A file that goes along, as one of a mail.
pub(super) fn as_file(a: &mailroom_engine::post::Along) -> mailroom_engine::mail::File {
    mailroom_engine::mail::File { name: a.name.clone(), kind: a.kind.clone(), size: a.size, at: mailroom_engine::mail::At::Here(0) }
}

/// Words that open a menu, as wide as the button that they become under the
/// pointer.
fn menu_words(id: &'static str, said: SharedString, on_click: impl Fn(&ClickEvent, &mut WindowCx) + 'static) -> Control {
    let across = Button::new(said.clone()).menu().natural_width();
    let name = said.clone();
    control(id, across, m::CONTROL_HEIGHT, move |g, b, s: ControlState| {
        let p = theme::palette();
        if s.enabled && (s.hovered || s.pressed) {
            button_face(g, style::snap(g, b), s);
        }
        let ink = if s.enabled { style::c(p.panel_text) } else { style::disabled_text(&p) };
        let text = style::text_width_app(&name, style::PLAIN_SIZE, &marks::plain());
        let x = b.center().x - px((text + 15.0) / 2.0);
        let at = style::label(g, x, b.center().y, style::Align::Left, name.clone(), style::PLAIN_SIZE, marks::plain(), ink);
        let (ax, ay) = (style::snap_coord(g, x + px(text + 11.0)), px(f32::from(b.center().y).round()));
        let mut path = olo_kit::PathBuilder::fill();
        path.move_to(point(ax - px(4.0), ay - px(2.0)));
        path.line_to(point(ax + px(4.0), ay - px(2.0)));
        path.line_to(point(ax, ay + px(2.5)));
        path.close();
        if let Ok(path) = path.build() {
            g.paint_path(path, ink);
        }
        if s.focused {
            style::hline(g, at.left(), at.right(), style::baseline_at(g, b.center().y, style::PLAIN_SIZE) + px(2.0), ink);
        }
    })
    .look(said.clone())
    .focusable()
    .agent("Button", said, None)
    .on_click(on_click)
}

/// Opens a menu under what was clicked.
fn drops(cx: &Cx<Write>, menu: fn(&Write) -> Menu) -> impl Fn(&ClickEvent, &mut WindowCx) + 'static {
    let me = cx.view_ref();
    cx.listener(move |v: &mut Write, _: &ClickEvent, cx| {
        let (menu, me, at) = (menu(v), me, cx.listener_bounds());
        popup(cx, menu, at, Corner::BottomLeft, move |command, cx| {
            let command = command.to_owned();
            me.update(cx, move |v: &mut Write, cx| _ = v.run(&command, cx));
        });
    })
}

impl Write {
    /// Its owner says how much room there is.
    pub fn set_room(&mut self, room: (f32, f32), cx: &mut Cx<Self>) {
        if self.room.replace(room) != room {
            cx.invalidate();
        }
    }

    // ---- Who gets it ----

    fn chip_wide(&self, a: &Address) -> f32 {
        (wide(a.shown(), 12.0) + 32.0).min(230.0)
    }

    fn chip(&self, at: usize, k: usize, a: &Address, cx: &Cx<Self>) -> Control {
        let from = self.letter.as_ref().map(|l| l.draft.from.clone()).unwrap_or_default();
        let (name, out) = (SharedString::from(a.shown().to_owned()), outside(a, &from));
        let said = name.clone();
        let me = cx.view_ref();
        let tip = if out { say!("{}, outside {}", a.email, from.domain()) } else { a.email.clone() };
        control(format!("chip-{at}-{k}"), self.chip_wide(a), 22.0, move |g, b, s: ControlState| {
            let p = theme::palette();
            let middle = on_line(g, b.center().y, 12.0);
            let b = style::snap(g, b);
            let hue = if out { olo_theme::Hue::Orange } else { olo_theme::Hue::Blue };
            let ground = olo_theme::mix(p.document_background, p.hue(hue), if s.pressed || s.hovered { 0.26 } else { 0.16 });
            g.paint_quad(olo_kit::fill(b, style::c(ground)).corner_radii(b.size.height / 2.0));
            let ink = style::c(p.document_text);
            style::label_fit(g, b.left() + px(10.0), middle, style::Align::Left, said.clone(), 12.0, marks::plain(), ink, b.size.width - px(31.0));
            marks::mark_of(g, Mark::Cross, point(b.right() - px(13.0), b.center().y), 9.0, ink);
        })
        .look((a.email.clone(), name.clone(), out))
        .agent("Button", name, None)
        .tip(tip)
        .on_click(cx.listener(move |v: &mut Write, e: &ClickEvent, cx| {
            let b = cx.listener_bounds();
            if e.position().x > b.right() - px(22.0) {
                _ = v.run(&format!("chip-drop:{at}:{k}"), cx);
                return;
            }
            let (menu, me) = (v.chip_menu(at, k), me);
            popup(cx, menu, b, Corner::BottomLeft, move |command, cx| {
                let command = command.to_owned();
                me.update(cx, move |v: &mut Write, cx| _ = v.run(&command, cx));
            });
        }))
    }

    fn chip_menu(&self, at: usize, k: usize) -> Menu {
        let who = self.letter.as_ref().and_then(|l| [&l.draft.to, &l.draft.cc, &l.draft.bcc][at.min(2)].get(k)).cloned().unwrap_or_default();
        let mut menu = Menu::new(w("Person")).note(who.email).item(w("Copy Address"), format!("chip-copy:{at}:{k}")).item(w("Change…"), format!("chip-edit:{at}:{k}")).separator();
        for (to, name) in [(0, w("Move to To")), (1, w("Move to Cc")), (2, w("Move to Bcc"))] {
            if to != at {
                menu = menu.item(name, format!("chip-move:{at}:{k}:{to}"));
            }
        }
        menu.separator().item(w("Remove"), format!("chip-drop:{at}:{k}"))
    }

    fn persons(&self, at: usize) -> &[Address] {
        self.letter.as_ref().map_or(&[], |l| [&l.draft.to, &l.draft.cc, &l.draft.bcc][at])
    }

    /// Lines of people from `left` on, `room` wide: what they are, how many
    /// lines, and where the list of suggestions goes.
    fn lines(&self, items: Vec<Item>, left: f32, room: f32, cx: &mut Cx<Self>) -> (Vec<Element>, usize, Option<(usize, f32, f32)>) {
        let wides: Vec<f32> = items
            .iter()
            .map(|i| match i {
                Item::Word(s) => wide(s, style::PLAIN_SIZE),
                Item::Does(s, _) => wide(s, style::PLAIN_SIZE) + 8.0,
                Item::Person(at, k) => self.chip_wide(&self.persons(*at)[*k]),
                Item::More(n) => wide(&say!("{} more", n), style::PLAIN_SIZE) + 8.0,
                // (Nothing is typed in it: then it needs no line of its own.)
                Item::Typed(at) if self.inputs[*at].read(cx).text().is_empty() => 22.0,
                Item::Typed(at) => (wide(self.inputs[*at].read(cx).text(), style::PLAIN_SIZE) + 12.0).max(70.0).min(room),
            })
            .collect();
        let (places, n) = flow(&wides, GAP, room);
        let mut under = None;
        let mut out = Vec::with_capacity(items.len());
        for ((item, (x, line)), w0) in items.into_iter().zip(places).zip(&wides) {
            let (x, y) = (left + x, PAD + line as f32 * LINE);
            let put = |e: Element, high: f32| div().absolute().left(px(x)).top(px(y + ((LINE - high) / 2.0).round())).h(px(high)).child(e).into_element();
            out.push(match item {
                Item::Word(s) => put(before(s, *w0, 22.0), 22.0),
                Item::Does(s, command) => put(quiet_button(command, s, does(cx, command)).into_element(), 22.0),
                Item::More(n) => put(quiet_button("people-all", say!("{} more", n).into(), does(cx, "people-all")).into_element(), 22.0),
                Item::Person(at, k) => put(self.chip(at, k, &self.persons(at)[k], cx).into_element(), 22.0),
                Item::Typed(at) => {
                    under = Some((at, x, y + LINE));
                    let to_end = (left + room - x).max(*w0);
                    let field = div()
                        .w(px(to_end))
                        .h(px(22.0))
                        .on_focus_changed(cx.listener(move |v: &mut Write, on: &bool, cx| {
                            if !on {
                                v.left_field(at, cx);
                            }
                        }))
                        .capture_key_down(cx.listener(move |v: &mut Write, e: &KeyDownEvent, cx| {
                            if v.field_key(at, e, cx) {
                                cx.stop_propagation();
                            }
                        }))
                        .child(&self.inputs[at]);
                    put(field.into_element(), 22.0)
                }
            });
        }
        (out, n, under)
    }

    /// The people of a field. With very many the last ones are one word.
    fn crowd(&self, at: usize) -> Vec<Item> {
        const MANY: usize = 12;
        let n = self.persons(at).len();
        let shown = if self.unfolded || n <= MANY + 1 { n } else { MANY };
        let mut out: Vec<Item> = (0..shown).map(|k| Item::Person(at, k)).collect();
        if shown < n {
            out.push(Item::More(n - shown));
        }
        out
    }

    /// Who writes.
    fn sender_field(&self, short: bool, cx: &Cx<Self>) -> Option<MenuField> {
        let l = self.letter.as_ref()?;
        let p = theme::palette();
        let names: Vec<SharedString> = l.mine.iter().map(|m| m.alias.who.email.clone().into()).collect();
        let at = l.mine.iter().position(|m| m.account == l.account && m.alias.who.email == l.draft.from.email)?;
        let colours = l.mine.iter().map(|m| Some((marks::account(m.colour, p.menu_background), SharedString::default()))).collect();
        let field = MenuField::new("from", names, at).name(w("From")).swatches(colours).opens_below().on_change(cx.listener(|v: &mut Write, n: &usize, cx| _ = v.run(&format!("from:{n}"), cx)));
        let natural = field.natural_width();
        Some(field.width(if short { 150.0f32.min(natural) } else { natural.min(260.0) }))
    }

    /// The line of people of an answer: how it answers, who gets it, and who
    /// it is from.
    fn people_line(&self, room: f32, cx: &mut Cx<Self>) -> (Element, f32, Option<(usize, f32, f32)>) {
        let from = self.letter.as_ref().filter(|l| l.mine.len() > 1 && room > 460.0).and_then(|_| self.sender_field(room < 620.0, cx));
        let from_wide = from.as_ref().map_or(0.0, |f| f.natural_width().min(if room < 620.0 { 150.0 } else { 260.0 }) + wide(&w("from"), style::PLAIN_SIZE) + 14.0);
        let mut items = self.crowd(0);
        // (Else nothing says what the empty place is for.)
        if items.is_empty() {
            items.push(Item::Word(w("To")));
        }
        for (at, name) in [(1, w("Cc")), (2, w("Bcc"))] {
            if !self.persons(at).is_empty() {
                items.push(Item::Word(name));
                items.extend(self.crowd(at));
            }
        }
        if let Some(l) = self.letter.as_ref().filter(|l| !l.left_out.is_empty()) {
            let said = if l.left_out.len() > 2 { say!("Add {} others", l.left_out.len()) } else { say!("Add {}", words::list(&l.left_out.iter().map(|a| a.short().to_owned()).collect::<Vec<_>>())) };
            items.push(Item::Does(said.into(), "add-left-out"));
        }
        items.push(Item::Typed(0));
        let right = from_wide + 34.0;
        let left = 50.0;
        let (lines, n, under) = self.lines(items, left, (room - left - right).max(90.0), cx);
        let high = PAD * 2.0 + n as f32 * LINE;
        let how = match &self.letter {
            Some(l) if l.draft.forward => (Mark::Forward, w("Forward")),
            Some(l) if l.draft.to.len() + l.draft.cc.len() > 1 => (Mark::ReplyAll, w("Reply to All")),
            _ => (Mark::Reply, w("Reply")),
        };
        let sign = control("answer-how", 36.0, 24.0, move |g, b, s: ControlState| {
            let p = theme::palette();
            let b = style::snap(g, b);
            if s.hovered || s.pressed {
                style::fill_rect(g, b, style::c(olo_theme::mix(p.document_background, p.document_text, 0.08)));
            }
            if s.focused {
                style::frame_rect(g, b, style::c(p.control_highlight));
            }
            let ink = marks::quiet(&p, p.document_background);
            marks::mark(g, how.0, point(b.left() + px(12.0), b.center().y), ink);
            marks::mark_of(g, Mark::Down, point(b.right() - px(8.0), b.center().y), 10.0, ink);
        })
        .look((how.0, true))
        .focusable()
        .agent("Button", how.1.clone(), None)
        .tip(how.1)
        .on_click(drops(cx, Write::how_menu));
        let end = div()
            .absolute()
            .right(px(8.0))
            .top(px(PAD))
            .h(px(LINE))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(m::TIGHT))
            .children(from.map(|f| div().flex().flex_row().items_center().gap(px(8.0)).child(before(w("from"), wide(&w("from"), style::PLAIN_SIZE), m::CONTROL_HEIGHT)).child(f)))
            .child(tool("to-window", w("Go On in Its Own Window"), Mark::Out, does(cx, "to-window")).enabled(self.letter.is_some()));
        let row = div().relative().w_full().h(px(high)).flex_shrink_0().child(div().absolute().left(px(8.0)).top(px(PAD + 2.0)).child(sign)).children(lines).child(end);
        (row.into_element(), high, under)
    }

    fn how_menu(&self) -> Menu {
        let l = self.letter.as_ref();
        let may = l.is_some_and(|l| l.original.is_some());
        let forward = l.is_some_and(|l| l.draft.forward);
        Menu::new(w("Answer"))
            .item(w("Reply"), "answer:sender")
            .enabled(may)
            .item(w("Reply to All"), "answer:all")
            .enabled(may)
            .item(w("Forward"), "answer:forward")
            .checked(forward)
            .enabled(may)
            .separator()
            .item(w("Addresses and Subject"), "addresses")
    }

    /// A row with a name before it. `beside`: how high what follows the name
    /// is.
    fn named(&self, name: SharedString, high: f32, beside: f32, inside: Vec<Element>) -> Element {
        div()
            .relative()
            .w_full()
            .h(px(high))
            .flex_shrink_0()
            .child(rule())
            .child(div().absolute().left(px(INSET.0)).top(px(PAD + (LINE - beside) / 2.0)).child(before(name, NAMES - 8.0, beside)))
            .children(inside)
            .into_element()
    }

    /// Every address and the subject, a row each.
    fn rows(&mut self, room: f32, cx: &mut Cx<Self>) -> (Vec<Element>, f32, Option<(usize, f32, f32)>) {
        let (mut out, mut high, mut under) = (Vec::new(), 0.0, None);
        self.spans.clear();
        let left = INSET.0 + NAMES;
        let one = PAD * 2.0 + LINE;
        let (from, signs) = (self.sender_field(room < 480.0, cx), self.signs());
        let now = self.letter.as_ref().and_then(|l| l.draft.signature);
        self.sign_above = !signs.is_empty() && room > 480.0;
        let sign = self.sign_above.then(|| {
            let at = signs.iter().position(|s| s.0 == now).unwrap_or(signs.len() - 1);
            let keys: Vec<Option<i64>> = signs.iter().map(|s| s.0).collect();
            let field = MenuField::new("signature", signs.into_iter().map(|s| s.1).collect(), at).name(w("Signature")).opens_below().on_change(cx.listener(move |v: &mut Write, n: &usize, cx| {
                if let Some(k) = keys.get(*n) {
                    v.resign(*k, cx);
                }
            }));
            let across = field.natural_width().min(150.0);
            field.width(across)
        });
        let why = self.letter.as_ref().and_then(|l| l.chosen.clone()).filter(|_| room > 640.0);
        let row = div()
            .absolute()
            .left(px(left))
            .right(px(if self.card { 8.0 } else { INSET.0 }))
            .top(px(PAD))
            .h(px(LINE))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .children(from)
            .child(div().flex_1().min_w_0().children(why.map(|c| quiet(c).cut(true))))
            .children((room > 560.0 && sign.is_some()).then(|| before(w("Signature"), wide(&w("Signature"), style::PLAIN_SIZE), m::CONTROL_HEIGHT)))
            .children(sign)
            .children(self.card.then(|| tool("to-window", w("Go On in Its Own Window"), Mark::Out, does(cx, "to-window")).enabled(self.letter.is_some())));
        out.push(self.named(w("From"), one, m::CONTROL_HEIGHT, vec![row.into_element()]));
        high += one;
        for (at, name) in [w("To"), w("Cc"), w("Bcc")].into_iter().enumerate() {
            if !self.rows[at] {
                continue;
            }
            let mut items = self.crowd(at);
            items.push(Item::Typed(at));
            let hidden: Vec<(SharedString, &'static str)> =
                if at == 0 { [(1, w("Cc"), "show-row:1"), (2, w("Bcc"), "show-row:2")].into_iter().filter(|r| !self.rows[r.0]).map(|r| (r.1, r.2)).collect() } else { Vec::new() };
            let right = INSET.0 + if hidden.is_empty() { 0.0 } else { hidden.iter().map(|h| wide(&h.0, style::PLAIN_SIZE) + 8.0 + m::TIGHT).sum::<f32>() + m::SPACING };
            let (mut lines, n, u) = self.lines(items, left, (room - left - right).max(90.0), cx);
            if let Some((a, x, y)) = u.filter(|u| u.0 == self.hints.at) {
                under = Some((a, x, high + y));
            }
            if !hidden.is_empty() {
                let more = div().absolute().right(px(INSET.0 - 4.0)).top(px(PAD + 3.0)).flex().flex_row().gap(px(m::TIGHT));
                lines.push(more.children(hidden.into_iter().map(|(name, command)| quiet_button(command, name, does(cx, command)))).into_element());
            }
            let tall = PAD * 2.0 + n as f32 * LINE;
            out.push(self.named(name, tall, 22.0, lines));
            self.spans.push((high, high + tall));
            high += tall;
        }
        // (Tab goes on to the text. The tools in between have menus and keys.)
        let on = cx.listener(|v: &mut Write, e: &KeyDownEvent, cx| {
            let k = e.keystroke.modifiers;
            if e.keystroke.key == "tab" && !(k.shift || k.control || k.alt || k.platform) {
                v.enter_text(cx);
                cx.stop_propagation();
            }
        });
        let subject = div().absolute().left(px(left)).right(px(INSET.0)).top(px(PAD + 3.0)).h(px(22.0)).capture_key_down(on).child(&self.subject);
        out.push(self.named(w("Subject"), one, 22.0, vec![subject.into_element()]));
        self.spans.push((high, high + one));
        (out, high + one, under)
    }

    /// The people that go with what is typed, under its field.
    fn hints_list(&self, (x, y): (f32, f32), room: f32, cx: &Cx<Self>) -> Element {
        const ROW: f32 = 28.0;
        const EDGE: f32 = 5.0;
        let n = self.hints.list.len();
        let across = self
            .hints
            .list
            .iter()
            .map(|a| wide(a.shown(), style::PLAIN_SIZE) + if a.name.is_empty() { 0.0 } else { wide(&a.email, style::PLAIN_SIZE) + 10.0 } + 60.0)
            .fold(240.0, f32::max)
            .min(420.0)
            .min(room - 16.0);
        let at = move |b: Bounds<Pixels>, y: Pixels| Some((f32::from(y - b.top()) - EDGE) / ROW).filter(|k| *k >= 0.0 && *k < n as f32).map(|k| k as usize);
        let list = cx
            .canvas(|v: &Write, g, b| v.paint_hints(g, b, ROW, EDGE))
            .size_full()
            .on_mouse_move(cx.listener(move |v: &mut Write, e: &MouseMoveEvent, cx| {
                if let Some(k) = at(cx.listener_bounds(), e.position.y).filter(|k| *k != v.hints.chosen) {
                    v.hints.chosen = k;
                    cx.invalidate();
                }
            }))
            // (At the press: with the click the field has lost the keyboard,
            // and its list with it.)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v: &mut Write, e: &MouseDownEvent, cx| {
                    if let Some(k) = at(cx.listener_bounds(), e.position.y) {
                        v.hints.chosen = k;
                        let field = v.hints.at;
                        v.inputs[field].update(cx, |f, cx| f.set_text("", cx));
                        v.take_hint(field, cx);
                        v.inputs[field].focus(cx);
                    }
                    cx.stop_propagation();
                }),
            );
        div().raised().occlude().absolute().left(px(x.min(room - across - 8.0).max(8.0))).top(px(y)).w(px(across)).h(px(n as f32 * ROW + 2.0 * EDGE)).child(list).into_element()
    }

    fn paint_hints(&self, g: &mut Painter, b: Bounds<Pixels>, row: f32, edge: f32) {
        let p = theme::palette();
        let b = style::snap(g, b);
        style::soft_shadow(g, b, &p);
        g.paint_quad(quad(b, px(3.0), style::c(p.menu_background), style::hairline(g), style::shade(&p, p.menu_background, 1.4), olo_kit::BorderStyle::Solid));
        for (k, a) in self.hints.list.iter().enumerate() {
            let r = style::snap(g, Bounds { origin: point(b.left() + px(1.0), b.top() + px(edge + k as f32 * row)), size: size(b.size.width - px(2.0), px(row)) });
            let lit = k == self.hints.chosen;
            if lit {
                style::fill_rect(g, r, style::c(p.menu_selected_background));
            }
            let ink = style::c(if lit { p.menu_selected_item_text } else { p.menu_item_text });
            let cy = r.center().y;
            people::face(g, point(r.left() + px(19.0), cy), 18.0, a, None, &p);
            let x = r.left() + px(36.0);
            let name = style::label_fit(g, x, cy, style::Align::Left, a.shown().to_owned(), style::PLAIN_SIZE, marks::plain(), ink, r.right() - px(10.0) - x);
            if !a.name.is_empty() {
                let x = name.right() + px(10.0);
                let soft = if lit { ink } else { marks::quiet(&p, p.menu_background) };
                style::label_fit(g, x, cy, style::Align::Left, a.email.clone(), style::PLAIN_SIZE, marks::plain(), soft, r.right() - px(10.0) - x);
            }
            agent::record(
                g,
                agent::Node { role: "MenuItem", name: Some(format!("{} {}", a.shown(), a.email).into()), bounds: r, enabled: true, clickable: true, selected: Some(lit), ..Default::default() },
            );
        }
    }

    // ---- The tools ----

    /// The row of fonts, over the text.
    fn tools(&self, room: f32, cx: &mut Cx<Self>) -> Element {
        self.tools_in(div().relative().w_full().h(px(TOOLS)).flex_shrink_0().child(panel(true, true)), room, cx)
    }

    /// The same beside the text that is chosen, while the row itself is
    /// hidden. `text`: how far down the text is, and how high.
    fn tools_beside(&mut self, text: (f32, f32), room: (f32, f32), cx: &mut Cx<Self>) -> Option<Element> {
        let part = self.editor.selection();
        // (Not while the pointer is still choosing: it would be in its way.)
        if part.is_empty() || self.pressed || !self.editor.is_focused(cx) {
            return None;
        }
        let across = room.0 - 2.0 * INSET.0;
        let (top, down) = self.editor.view();
        let key = (self.version, across.to_bits(), part.clone(), top);
        if self.chosen_at.as_ref().is_none_or(|c| c.0 != key) {
            let mut t = text::Text { doc: &mut self.doc, pictures: &self.pictures, pasted: &mut None, room: across };
            // (The text is scrolled to a paragraph, and a way into it: at the
            // top of all of it that is less than nothing, by the margin.)
            let gone = if top == 0 { 0.0 } else { text::start(&mut t, across, top) };
            let at = text::place(&mut t, across, part).map(|(x, from, to)| (x, from - gone, to - gone));
            self.chosen_at = Some((key, at));
        }
        let (x, from, to) = self.chosen_at.as_ref()?.1?;
        let shown = |y: f32| text.0 + y - down;
        let (from, to) = (shown(from), shown(to));
        if to <= text.0 || from >= text.0 + text.1 {
            return None;
        }
        // Above it, and where there is no room, under it.
        let above = from.max(text.0) - TOOLS - BESIDE;
        let y = if above >= BESIDE { above } else { (to + BESIDE).min(text.0 + text.1 - TOOLS) };
        let wide = [ALL_TOOLS, FEWER_TOOLS].into_iter().find(|w| *w <= room.0 - 16.0).unwrap_or(LEAST_TOOLS).min(room.0 - 16.0);
        let x = (INSET.0 + x - 10.0).min(room.0 - wide - 8.0).max(8.0);
        self.beside = Some((x, y.round() - text.0, wide));
        let ground = canvas(|g, b| {
            let p = theme::palette();
            let b = style::snap(g, b);
            style::soft_shadow(g, b, &p);
            g.paint_quad(quad(b, px(3.0), style::c(p.panel_background), style::hairline(g), style::shade(&p, p.panel_background, 1.4), olo_kit::BorderStyle::Solid));
        })
        .paint_key(38)
        .absolute()
        .inset_0();
        Some(self.tools_in(div().raised().occlude().absolute().left(px(x)).top(px(y.round())).w(px(wide)).h(px(TOOLS)).child(ground), wide, cx))
    }

    fn tools_in(&self, row: Element, room: f32, cx: &mut Cx<Self>) -> Element {
        let (s, para) = (self.style(), self.para().clone());
        let mut row = row.px(px(10.0)).flex().flex_row().items_center().gap(px(m::TIGHT));
        if room > if self.bare { 470.0 } else { 502.0 } {
            let mut names: Vec<SharedString> = FONTS.iter().map(|f| w(f.0)).collect();
            let at = FONTS.iter().position(|f| f.1 == s.family).unwrap_or_else(|| {
                names.push(s.family.clone().into());
                names.len() - 1
            });
            let field = MenuField::new("font", names, at)
                .name(w("Font"))
                .width(134.0)
                .opens_below()
                .on_change(cx.listener(|v: &mut Write, n: &usize, cx| _ = v.run(&format!("font:{}", FONTS.get(*n).map_or("", |f| f.1)), cx)));
            row = row.child(field);
        }
        if room > if self.bare { 330.0 } else { 362.0 } {
            let mut sizes: Vec<f32> = doc::SIZES.to_vec();
            if !sizes.contains(&s.size) {
                sizes.push(s.size);
            }
            let at = sizes.iter().position(|n| *n == s.size).unwrap_or(0);
            let names = sizes.iter().map(|n| SharedString::from(n.to_string())).collect();
            let field = MenuField::new("size", names, at)
                .name(w("Size"))
                .width(58.0)
                .opens_below()
                .on_change(cx.listener(move |v: &mut Write, n: &usize, cx| _ = v.run(&format!("size:{}", sizes.get(*n).unwrap_or(&13.0)), cx)));
            row = row.child(field).child(stroke());
        }
        row = row
            .child(format("bold", w("Bold"), Err('B'), s.bold, cx))
            .child(format("italic", w("Italic"), Err('I'), s.italic, cx))
            .child(format("underline", w("Underline"), Err('U'), s.underline, cx))
            .child(stroke())
            .child(format("bullets", w("Bulleted List"), Ok(Mark::Bullets), para.list == doc::List::Bullet, cx))
            .child(format("numbers", w("Numbered List"), Ok(Mark::Numbers), para.list == doc::List::Number, cx));
        if room > 300.0 {
            row = row
                .child(format("quote", w("Quotation"), Ok(Mark::Quote), para.quote > 0, cx))
                .child(stroke())
                .child(format("link", w("Link…"), Ok(Mark::Link), s.link.is_some(), cx))
                .children((!self.bare).then(|| format("picture", w("Picture…"), Ok(Mark::Picture), false, cx)));
        }
        // (A signature is about its looks: there the row stays.)
        if !self.bare && room >= ALL_TOOLS {
            let shows = Settings::has_fonts();
            let (word, mark) = if shows { (w("Hide Fonts"), Mark::Up) } else { (w("Always Show Fonts"), Mark::Down) };
            row = row.child(div().flex_1()).child(tool("fonts", word, mark, does(cx, "fonts")));
        }
        row.into_element()
    }

    // ---- What stands under the text ----

    /// Its text's height at this width.
    fn text_high(&mut self, across: f32) -> f32 {
        let key = (self.version, across.to_bits());
        if let Some((v, a, high)) = self.high.get()
            && (v, a) == key
        {
            return high;
        }
        let across = across - 2.0 * INSET.0;
        let mut t = text::Text { doc: &mut self.doc, pictures: &self.pictures, pasted: &mut None, room: across };
        let high = (text::lay(&mut t, across, 4000.0, &mut |_, _, _, _, _| {}) + 2.0 * INSET.1).ceil();
        self.high.set(Some((key.0, key.1, high)));
        high
    }

    /// The signature as others will see it, when its words alone don't say
    /// that.
    fn sign_shot(&self, across: f32, cx: &Cx<Self>) -> Option<Arc<sign::Shot>> {
        let html = &self.letter.as_ref()?.draft.sign.html;
        let to = cx.messenger();
        sign::picture(html, across, cx.scale_factor(), move || _ = to.send(()))
    }

    /// The signature: its height, when there is one. Without one it is the
    /// line that says so, where another can be chosen.
    fn sign_high(&self, across: f32, cx: &Cx<Self>) -> f32 {
        if let Some(shot) = self.sign_shot(across, cx) {
            return shot.high.ceil();
        }
        match self.letter.as_ref() {
            Some(l) if !l.draft.sign.html.is_empty() => signature(&l.draft.sign.html, across, &mut |_, _, _, _, _| {}).ceil(),
            _ if self.sign_turns() => SIGN_LINE,
            _ => 0.0,
        }
    }

    /// Whether another signature is chosen where this one stands. (Not when
    /// the menu for it is in the row above.)
    fn sign_turns(&self) -> bool {
        !self.sign_above && !self.signs().is_empty()
    }

    fn is_signed(&self) -> bool {
        self.letter.as_ref().is_some_and(|l| !l.draft.sign.html.is_empty())
    }

    /// The arrows beside the signature, with a menu of all there are. `none`:
    /// they stand behind the words that there is none.
    fn sign_control(&self, none: bool, cx: &Cx<Self>) -> Control {
        let said = none.then(|| w("No Signature"));
        let now = self.letter.as_ref().and_then(|l| l.draft.signature);
        let name = self.signs().into_iter().find(|s| s.0 == now).map_or_else(|| w("No Signature"), |s| s.1);
        let across = 22.0 + said.as_ref().map_or(0.0, |s| (wide(s, sized().plain()) + GAP).ceil());
        let key = said.clone();
        let sign = control("sign-menu", across, 22.0, move |g, b, s: ControlState| {
            let p = theme::palette();
            let ink = if s.hovered || s.pressed { style::c(p.document_text) } else { marks::quiet(&p, p.document_background) };
            if let Some(said) = &said {
                style::label(g, b.left(), b.center().y, style::Align::Left, said.clone(), sized().plain(), marks::plain(), ink);
            }
            if s.focused {
                style::frame_rect(g, style::snap(g, b), style::c(p.control_highlight));
            }
            marks::mark(g, Mark::UpDown, point(b.right() - px(11.0), b.center().y), ink);
        });
        sign.look((24, key)).focusable().agent_value("Button", w("Choose a Signature"), name).tip(w("Choose a Signature")).on_click(drops(cx, Write::sign_menu))
    }

    /// A click below the text goes on where it ends.
    fn after_the_end(&mut self, _: &MouseDownEvent, cx: &mut Cx<Self>) {
        let end = self.doc.text().len();
        self.editor.select(self.doc.text(), end..end);
        self.take_keys(cx);
    }

    fn sign_view(&self, across: f32, high: f32, cx: &Cx<Self>) -> Element {
        if !self.is_signed() {
            let below = div().absolute().inset_0().on_mouse_down(MouseButton::Left, cx.listener(Self::after_the_end));
            return div().relative().w_full().h(px(high)).flex_shrink_0().child(below).child(div().absolute().left(px(INSET.0)).top_0().child(self.sign_control(true, cx))).into_element();
        }
        let l = self.letter.as_ref().map(|l| &l.draft.sign);
        let (html, words) = l.map(|s| (s.html.clone(), s.text.clone())).unwrap_or_default();
        let shot = self.sign_shot(across, cx);
        let shown = shot.as_ref().map(|s| s.wide);
        let key = style::key((&html, across.to_bits(), shot.as_ref().map(|s| Arc::as_ptr(s) as usize)));
        let drawn = canvas(move |g, b| {
            if let Some(shot) = &shot {
                let at = style::snap(g, Bounds { origin: b.origin, size: olo_kit::size(px(shot.wide), px(shot.high)) });
                _ = g.paint_image(at, olo_kit::Corners::default(), shot.image.clone(), 0, false);
                agent::record(g, agent::Node { role: "Image", name: Some(w("Signature")), value: Some(words.clone().into()), bounds: at, enabled: true, ..Default::default() });
                return;
            }
            let ink = style::c(theme::palette().document_text);
            signature(&html, across, &mut |_, y, x, _, laid| laid.paint(g, point(b.left() + px(x), b.top() + px(y)), ink, (f32::from(b.top()), f32::from(b.bottom()))));
            agent::record(g, agent::Node { role: "Label", name: Some(w("Signature")), value: Some(words.clone().into()), bounds: b, enabled: true, ..Default::default() });
        })
        .paint_key(key)
        .w(px(across))
        .h(px(high));
        let turn = self.sign_turns().then(|| self.sign_control(false, cx));
        let said = || SIGNED.with_borrow(|s| s.as_ref().map_or(0.0, |s| s.1.text().lines().map(|l| wide(l, sized().plain())).fold(0.0, f32::max)));
        let beside = shown.unwrap_or_else(said).min(across - 30.0);
        div()
            .relative()
            .w_full()
            .h(px(high))
            .flex_shrink_0()
            .child(div().absolute().inset_0().pl(px(INSET.0)).on_mouse_down(MouseButton::Left, cx.listener(Self::after_the_end)).child(drawn))
            .children(turn.map(|t| div().absolute().left(px(INSET.0 + beside + 12.0)).top(px(((high - 22.0) / 2.0).max(m::TIGHT).round())).child(t)))
            .into_element()
    }

    /// The signature where it has no room: its first words, so that nobody
    /// has to wonder whether it goes along.
    fn sign_words(&self) -> Element {
        let said = self.letter.as_ref().map(|l| l.draft.sign.text.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default();
        let node = SharedString::from(said.clone());
        let known = canvas(move |g, b| {
            agent::record(g, agent::Node { role: "Label", name: Some(w("Signature")), value: Some(node.clone()), bounds: b, enabled: true, ..Default::default() });
        });
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(SIGN_LINE))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(GAP))
            .child(known.absolute().inset_0())
            .child(quiet(w("Signature")))
            .child(div().flex_1().min_w_0().child(StringView::new(said).color(style::c(theme::palette().document_text)).cut(true)))
            .into_element()
    }

    /// The original: a small sign with a menu, and its words when they are
    /// asked for.
    fn quote_high(&self) -> f32 {
        let there = self.letter.as_ref().is_some_and(|l| !l.draft.quote.html.is_empty());
        match (there, self.quote_shown) {
            (true, true) => 34.0 + 130.0,
            (true, false) => 34.0,
            _ if self.left.is_some() => 34.0,
            _ => 0.0,
        }
    }

    /// `sign`: the words of the signature stand before it.
    fn quote_view(&self, sign: Option<Element>, cx: &Cx<Self>) -> Element {
        let row = div().relative().w_full().flex_shrink_0().px(px(INSET.0)).pt(px(8.0));
        let line = |e: Element| match sign {
            Some(s) => div().w_full().h(px(SIGN_LINE)).flex().flex_row().items_center().gap(px(m::SPACING)).child(s).child(e).into_element(),
            None => e,
        };
        if self.letter.as_ref().is_none_or(|l| l.draft.quote.html.is_empty()) {
            return row.h(px(34.0)).child(line(div().ml(px(-4.0)).child(quiet_button("quote-back", w("Quote the Original"), does(cx, "quote-back"))).into_element())).into_element();
        }
        let pill = control("quote", 28.0, 16.0, |g, b, s: ControlState| {
            let p = theme::palette();
            let b = style::snap(g, b);
            let ground = olo_theme::mix(p.document_background, p.document_text, if s.hovered || s.pressed { 0.24 } else { 0.13 });
            g.paint_quad(olo_kit::fill(b, style::c(ground)).corner_radii(b.size.height / 2.0));
            if s.focused {
                g.paint_quad(quad(b, b.size.height / 2.0, olo_kit::transparent_black(), style::hairline(g), style::c(p.control_highlight), olo_kit::BorderStyle::Solid));
            }
            marks::mark_of(g, Mark::More, b.center(), 11.0, style::c(p.document_text));
        })
        .look(25)
        .focusable()
        .agent("Button", w("The Original"), None)
        .tip(w("The original goes along below this"))
        .on_click(drops(cx, |v| {
            Menu::new(w("The Original")).item(w("Show the Original"), "quote-show").checked(v.quote_shown).item(w("Turn into Text"), "quote-text").separator().item(w("Leave It Out"), "quote-drop")
        }));
        let words = self.quote_shown.then(|| {
            let said = self.letter.as_ref().map(|l| l.draft.quote.text.clone()).unwrap_or_default();
            let (own, quoted) = apart(&said);
            let text = |s: String| quiet(s).size(sized().plain()).wrap(true);
            let line = canvas(|g, b| style::vline(g, b.left(), b.top(), b.bottom(), marks::line(&theme::palette()))).paint_key(29).absolute().left(px(0.0)).top(px(0.0)).bottom(px(0.0)).w(px(2.0));
            let quoted = (!quoted.is_empty()).then(|| div().relative().w_full().pl(px(11.0)).child(line).child(text(quoted)));
            let all = div().w_full().flex().flex_col().gap(px(6.0)).child(text(own)).children(quoted);
            div().mt(px(8.0)).w_full().h(px(118.0)).child(ScrollView::new(&self.quote_scroll).border(false).auto_hide(true).child(all))
        });
        row.h(px(self.quote_high())).child(line(pill.into_element())).children(words).into_element()
    }

    fn choose_file(&mut self, file: Option<String>, cx: &mut Cx<Self>) {
        if self.file_on != file {
            self.file_on = file;
            cx.invalidate();
        }
    }

    /// The files that go along. (A picture in the text isn't one.)
    fn files(&self, room: f32, cx: &Cx<Self>) -> (Option<Element>, f32) {
        let all: Vec<_> = self.along.iter().filter(|a| a.cid.is_empty()).collect();
        if all.is_empty() {
            return (None, 0.0);
        }
        let name = |a: &mailroom_engine::post::Along| (wide(&a.name, style::PLAIN_SIZE), wide(&words::size(a.size), style::PLAIN_SIZE));
        let wides: Vec<f32> = all.iter().map(|a| (name(a).0 + name(a).1 + 74.0).min(280.0).min(room - 2.0 * INSET.0)).collect();
        let (places, n) = flow(&wides, 8.0, room - 2.0 * INSET.0);
        let boxes = all.into_iter().zip(places).zip(wides).map(|((a, (x, line)), across)| {
            let k = match crate::mail::sign(&as_file(a)) {
                "image" => Mark::Picture,
                "pdf" => Mark::Pdf,
                "event" => Mark::Invite,
                "box" => Mark::Files,
                _ => Mark::Page,
            };
            let (said, much, file) = (a.name.clone(), words::size(a.size), a.file.clone());
            let chosen = self.file_on.as_ref() == Some(&a.file);
            let shown = control(format!("along-{file}"), across, FILE, move |g, b, s: ControlState| {
                let p = theme::palette();
                let b = style::snap(g, b);
                // (Chosen as a file in a mail is.)
                let accent = marks::accent(&p, p.document_background);
                if chosen {
                    style::fill_rect(g, b, style::c(olo_theme::mix(p.document_background, accent, 0.12)));
                } else if s.hovered || s.pressed {
                    style::fill_rect(g, b, style::c(olo_theme::mix(p.document_background, p.document_text, 0.05)));
                }
                style::frame_rect(g, b, if s.focused { style::c(p.control_highlight) } else if chosen { style::c(accent) } else { marks::line(&p) });
                let (cy, soft) = (b.center().y, marks::quiet(&p, p.document_background));
                let at = point(b.left() + px(18.0), cy);
                if k == Mark::Pdf { marks::pdf(g, at, soft) } else { marks::mark(g, k, at, soft) }
                let end = b.right() - px(32.0);
                let size = wide(&much, style::PLAIN_SIZE);
                let x = b.left() + px(33.0);
                let at = style::label_fit(g, x, cy, style::Align::Left, said.clone(), style::PLAIN_SIZE, marks::plain(), style::c(p.document_text), end - px(size + 6.0) - x);
                style::label(g, at.right() + px(6.0), cy, style::Align::Left, much.clone(), style::PLAIN_SIZE, marks::plain(), soft);
                marks::mark_of(g, Mark::Cross, point(b.right() - px(16.0), cy), 10.0, soft);
            })
            .look((a.name.clone(), a.size, k, chosen))
            .focusable()
            .agent_value("Button", a.name.clone(), words::size(a.size))
            .tip(w("Double-click to open. The cross takes it away."))
            .on_click(cx.listener(move |v: &mut Write, e: &ClickEvent, cx| {
                // (One click chooses it, as in a mail. After the cross the
                // next file is under the pointer, and stays.)
                let away = e.mouse_position().is_some_and(|at| at.x > cx.listener_bounds().right() - px(28.0));
                let what = match (e, e.click_count()) {
                    (ClickEvent::Keyboard(_), _) => "along-open",
                    (_, 1) if away => "along-drop",
                    (_, 2) if !away => "along-open",
                    _ => return v.choose_file(Some(file.clone()), cx),
                };
                _ = v.run(&format!("{what}:{file}"), cx);
            }));
            div().absolute().left(px(INSET.0 + x)).top(px(6.0 + line as f32 * (FILE + 6.0))).child(shown)
        });
        let high = 6.0 + n as f32 * (FILE + 6.0) + 6.0;
        (Some(div().relative().w_full().h(px(high)).flex_shrink_0().children(boxes).into_element()), high)
    }

    // ---- Below it all ----

    /// What the person has to know or to choose.
    fn strip(&self) -> Option<(String, Vec<(SharedString, &'static str)>)> {
        let l = self.letter.as_ref()?;
        if let Some(n) = &self.note {
            return Some((n.clone(), Vec::new()));
        }
        match l.state {
            State::Elsewhere => Some((w("Another program changed this draft.").into(), vec![(w("Take Theirs"), "take-theirs"), (w("Keep Mine"), "keep-mine")])),
            State::Refused => Some((outbox::refused(&l.why, &l.account), Vec::new())),
            State::Late => Some((w("Its moment has passed while this computer was off. Send it now, or choose another moment.").into(), Vec::new())),
            State::Unsure => Some((say!("{} didn’t answer, so it isn’t certain that this went. Look in Sent before you send it again.", hub().book().at(Some(&l.account))), Vec::new())),
            _ => self.heavy().map(|said| (said, Vec::new())),
        }
    }

    fn strip_view(&self, room: f32, cx: &Cx<Self>) -> (Option<Element>, f32) {
        let Some((said, buttons)) = self.strip() else { return (None, 0.0) };
        let taken: f32 = buttons.iter().map(|b| olo_kit::widgets::button_width(&b.0, false) + m::SPACING).sum();
        let across = (room - 2.0 * INSET.0 - 22.0 - taken).max(80.0);
        let lines = (wide(&said, style::PLAIN_SIZE) * 1.06 / across).ceil().clamp(1.0, 4.0);
        let high = 14.0 + lines * (style::PLAIN_SIZE * style::LINE_HEIGHT).ceil();
        let high = high.max(if buttons.is_empty() { 0.0 } else { 34.0 });
        let sign = canvas(|g, b| {
            let p = theme::palette();
            marks::mark(g, Mark::Warning, b.center(), style::c(p.warning));
        })
        .paint_key(26)
        .w(px(marks::SIGN))
        .h(px(marks::SIGN))
        .flex_shrink_0();
        let ground = canvas(|g, b| {
            let p = theme::palette();
            let of = |k| style::c(olo_theme::mix(p.document_background, p.warning, k));
            style::fill_rect(g, style::snap(g, b), of(0.1));
            style::hline(g, b.left(), b.right(), b.top(), of(0.4));
        })
        .paint_key(27)
        .absolute()
        .inset_0();
        let row = div()
            .relative()
            .w_full()
            .h(px(high))
            .flex_shrink_0()
            .px(px(INSET.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(ground)
            .child(sign)
            .child(div().flex_1().min_w_0().child(StringView::new(said).color(style::c(theme::palette().document_text)).wrap(true)))
            .children(buttons.into_iter().map(|(word, command)| Button::new(word).id(command).small().beside(style::PLAIN_SIZE).on_click(does(cx, command))));
        (Some(row.into_element()), high)
    }

    fn foot(&self, room: f32, cx: &Cx<Self>) -> Element {
        let may = self.letter.is_some() && !self.sending;
        let days = self.letter.as_ref().map_or(0, |l| l.draft.remind);
        let reminds: SharedString = count(days as usize, "Tell me in 1 day", "Tell me in {n} days").into();
        let button = |word: SharedString, menu: bool| if menu { Button::new(word).menu() } else { Button::new(word) }.natural_width();
        // (The filled one is what ⌘Return does, which the set of keys says.)
        let (send, and_done) = (("send", w("Send")), ("send-done", w("Send and Done")));
        let (main, other) = match self.about.is_some() {
            true if Settings::shared().keys.sends_and_done() => (and_done, Some(send)),
            true => (send, Some(and_done)),
            false => (send, None),
        };
        let mut left = Room(room - 24.0 - 3.0 * (SIGN_BUTTON + m::TIGHT) - filled::width(&main.1, filled::Size::Usual, 0.0) - m::SPACING);
        let mut fits = |usual: f32, more: f32| room > usual && left.fits(more);
        let other = other.filter(|o| fits(300.0, button(o.1.clone(), false)));
        let later = fits(460.0, button(w("Send Later"), true));
        let told = days > 0 && fits(520.0, button(reminds.clone(), true) - SIGN_BUTTON - m::TIGHT);
        // (When it was saved comes before a menu that the bar has too.)
        let templates = fits(if days > 0 { 680.0 } else { 560.0 }, button(w("Templates"), true));
        let attach = !self.card && fits(620.0, signed_width(&w("Attach")) - SIGN_BUTTON - m::TIGHT);
        let mut row = div().relative().w_full().h(px(FOOT)).flex_shrink_0().px(px(12.0)).flex().flex_row().items_center().gap(px(m::TIGHT)).child(panel(true, false));
        row = if attach {
            row.child(signed("attach", w("Attach"), Mark::Clip, true, does(cx, "attach")).enabled(may))
        } else {
            row.child(tool("attach", w("Attach Files…"), Mark::Clip, does(cx, "attach")).enabled(may))
        };
        if templates {
            row = row.child(menu_words("templates", w("Templates"), drops(cx, Write::template_menu)).enabled(may));
        }
        row = row.child(tool("discard", w("Discard Draft"), Mark::Trash, does(cx, "discard")).enabled(may));
        let said = match self.letter.as_ref().and_then(|l| l.saved) {
            _ if self.sending => w("Sending…").to_string(),
            Some(at) if self.version == self.kept => say!("Saved {}", words::moment(at, &clock::now())),
            _ => String::new(),
        };
        row = row.child(div().flex_1().min_w_0().ml(px(4.0)).child(crate::view::remark(said)));
        // (What it says when it is on is why it has words then.)
        let open = drops(cx, Write::answer_menu);
        row = if told {
            row.child(Button::new(reminds).id("remind").menu().enabled(may).on_click(open))
        } else {
            row.child(
                tool(
                    "remind",
                    if days > 0 { count(days as usize, "Tell Me When Nobody Answers in 1 Day", "Tell Me When Nobody Answers in {n} Days").into() } else { w("Tell Me When Nobody Answers") },
                    Mark::Waiting,
                    open,
                )
                .enabled(may),
            )
        };
        if later {
            row = row.child(menu_words("send-later", w("Send Later"), drops(cx, Write::later_menu)).enabled(may));
        }
        if let Some((id, said)) = other {
            row = row.child(Button::new(said).id(id).min_width(56.0).enabled(may).on_click(does(cx, id)));
        }
        row.child(filled::filled(main.0, main.1, filled::Size::Usual, 0.0, does(cx, main.0)).enabled(may)).into_element()
    }

    /// An answer in a window with no room for its rows.
    pub(super) fn is_flat(&self) -> bool {
        let high = self.room.get().1;
        high > 0.0 && high - FOOT - ONE < FEW
    }

    /// What it would take to show all of it, `room` points wide.
    pub fn wants(&mut self, room: f32, cx: &mut Cx<Self>) -> f32 {
        if self.trouble.is_some() || self.away.is_some() {
            return 72.0;
        }
        self.sign_above = false;
        let head = if self.full { self.rows(room, cx).1 } else { self.people_line(room, cx).1 };
        let across = room - 2.0 * INSET.0;
        let sign = self.sign_high(across, cx);
        let text = self.text_high(room).max(if sign > 0.0 { ONE } else { USUAL });
        head + if Settings::has_fonts() { TOOLS } else { 0.0 } + text + sign + self.quote_high() + UNDER + self.files(room, cx).1 + self.strip_view(room, cx).1 + FOOT
    }

    /// Instead of a letter: why there is none here.
    fn instead(&self, said: String, buttons: Vec<(SharedString, &'static str)>, cx: &Cx<Self>) -> Element {
        div()
            .size_full()
            .px(px(INSET.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(m::SPACING))
            .child(div().flex_1().min_w_0().child(StringView::new(said).color(style::c(theme::palette().document_text)).wrap(true)))
            .children(buttons.into_iter().map(|(word, command)| Button::new(word).id(command).on_click(does(cx, command))))
            .into_element()
    }

    /// The text in its editor. (The kit's editor has a frame and room for a
    /// bar. Both are put outside what shows, the bar only while there is
    /// nothing to scroll.)
    fn text_view(&mut self, natural: f32, high: f32, cx: &mut Cx<Self>) -> Element {
        let scale = cx.scale_factor();
        let frame = style::line_pixels(scale) * 2.0 / scale;
        // (Without a bar only some of the room under the last line is lost.)
        let bar = if natural > high + INSET.1 * 0.75 { 0.0 } else { SCROLL_BAR };
        let ground = theme::palette().document_background;
        let options = Options { margin: INSET, background: Some(ground), spelling: olo_kit::spell::checker(&cx.invalidator()).is_some(), ..Options::default() };
        let text = editor::view(self, 0, options, cx);
        div()
            .relative()
            .w_full()
            .h(px(high))
            .flex_shrink_0()
            .overflow_hidden()
            .capture_key_down(cx.listener(|v: &mut Write, e: &KeyDownEvent, cx| {
                if v.text_key(e, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_window_mouse_down(cx.listener(|v: &mut Write, e: &MouseDownEvent, cx| {
                let b = cx.listener_bounds();
                let at = (f32::from(e.position.x - b.left()), f32::from(e.position.y - b.top()));
                // (The bar is over the text, and is no part of it.)
                let on_bar = v.beside.is_some_and(|(x, y, wide)| (x..x + wide).contains(&at.0) && (y..y + TOOLS).contains(&at.1));
                v.pressed = e.button == MouseButton::Left && b.contains(&e.position) && !on_bar;
                if e.click_count == 1 {
                    v.choose_file(None, cx);
                }
            }))
            .on_window_mouse_up(cx.listener(|v: &mut Write, _: &MouseUpEvent, cx| {
                if std::mem::take(&mut v.pressed) {
                    cx.invalidate();
                }
            }))
            .child(div().absolute().left(px(-frame)).top(px(-frame)).right(px(-frame - bar)).bottom(px(-frame)).child(text))
            .into_element()
    }

    /// Only the tools and the text.
    fn bare_view(&mut self, (room, high): (f32, f32), cx: &mut Cx<Self>) -> Element {
        let natural = self.text_high(room);
        let tools = high - TOOLS >= LEAST;
        let text = self.text_view(natural, if tools { high - TOOLS } else { high }, cx);
        div().size_full().flex().flex_col().children(tools.then(|| self.tools(room, cx))).child(text).into_element()
    }

    /// The rows of a letter in a window too low for all of them: they
    /// scroll, so that the text and the buttons keep their place.
    fn rows_scrolled(&mut self, room: f32, high: f32, cx: &mut Cx<Self>) -> (Vec<Element>, f32, Option<(usize, f32, f32)>) {
        let (rows, _, under) = self.rows(room - SCROLL_BAR, cx);
        // (The field that got the keyboard comes into view.)
        let on = (0..3).filter(|at| self.rows[*at]).map(|at| self.inputs[at].read(cx).is_focused()).chain([self.subject.read(cx).is_focused()]).position(|f| f);
        if on != self.row_on.replace(on)
            && let Some((top, bottom)) = on.and_then(|k| self.spans.get(k).copied())
        {
            self.rows_scroll.reveal(cx, px(top), px(bottom));
        }
        let top = f32::from(self.rows_scroll.offset().y);
        let all = ScrollView::new(&self.rows_scroll).border(false).background(theme::palette().document_background).child(div().w_full().flex().flex_col().children(rows));
        let line = canvas(|g, b| style::hline(g, b.left(), b.right(), b.bottom(), marks::line(&theme::palette()))).paint_key(37).absolute().left_0().right_0().bottom_0().h(px(1.0));
        let all = div().relative().w_full().h(px(high)).flex_shrink_0().child(all).child(line).into_element();
        (vec![all], high, under.map(|(at, x, y)| (at, x, (y + top).clamp(0.0, high))))
    }

    fn letter_view(&mut self, (room, high): (f32, f32), cx: &mut Cx<Self>) -> Element {
        let across = room - 2.0 * INSET.0;
        let (strip, strip_high) = self.strip_view(room, cx);
        // (One line of text keeps its place.)
        let most = high - strip_high - FOOT - ONE;
        let (head, head_high, under) = if self.full && !(self.card && most < FEW) {
            let all = self.rows(room, cx);
            if all.1 <= most { all } else { self.rows_scrolled(room, most.max(PAD * 2.0 + LINE), cx) }
        } else {
            self.sign_above = false;
            let (row, high, under) = self.people_line(room, cx);
            (vec![row], high, under)
        };
        // (In a small window the text needs the room more. The Format menu
        // has all of them.)
        let fits = high - head_high - strip_high - FOOT - TOOLS >= LEAST + UNDER;
        let tools = fits && Settings::has_fonts();
        let mut left = high - head_high - if tools { TOOLS } else { 0.0 } - strip_high - FOOT;
        // What is under the text gives way to it, the last first.
        let (files, files_high) = self.files(room, cx);
        let files = files.filter(|_| left - files_high >= LEAST);
        left -= if files.is_some() { files_high } else { 0.0 };
        let (quote_high, sign_high) = (self.quote_high(), self.sign_high(across, cx));
        let natural = self.text_high(room);
        // (One line needs no more than that.)
        let need = natural.clamp(ONE, LEAST);
        let holds = |left: f32, high: f32| left - UNDER - high >= need;
        let below = |left: f32| if quote_high > 0.0 && holds(left, quote_high) { quote_high } else { 0.0 };
        let sign = sign_high > 0.0 && holds(left, below(left) + sign_high);
        let short = sign_high > 0.0 && !sign && self.is_signed();
        // (The two stand on one line when they can.)
        let one = short && !self.quote_shown && below(left) > 0.0;
        let own = short && !one && holds(left, SIGN_LINE);
        left -= if own { SIGN_LINE } else { 0.0 };
        let quote = below(left) > 0.0;
        left -= UNDER + below(left) + if sign { sign_high } else { 0.0 };
        let least = match (sign, self.card) {
            (true, _) => ONE,
            (false, true) => USUAL,
            (false, false) => LEAST,
        };
        let text_high = natural.max(least).min(left).max(0.0);

        self.beside = None;
        let beside = if fits && !tools { self.tools_beside((head_high, text_high), (room, high), cx) } else { None };
        let text = self.text_view(natural, text_high, cx);
        let sign = if sign { Some(self.sign_view(across, sign_high, cx)) } else { own.then(|| div().w_full().flex_shrink_0().px(px(INSET.0)).flex().child(self.sign_words()).into_element()) };
        let quote = quote.then(|| self.quote_view(one.then(|| self.sign_words()), cx));
        let empty = div().flex_1().min_h_0().w_full().on_mouse_down(MouseButton::Left, cx.listener(Self::after_the_end));
        let hints = under.filter(|u| u.0 == self.hints.at && !self.hints.list.is_empty()).map(|(_, x, y)| self.hints_list((x, y), room, cx));
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .children(head)
            .children(tools.then(|| self.tools(room, cx)))
            .child(text)
            .children(sign)
            .children(quote)
            .child(empty)
            .children(files)
            .children(strip)
            .child(self.foot(room, cx))
            .children(beside)
            .children(hints)
            .into_element()
    }
}

/// Lays out a signature, `across` points wide. Its height.
fn signature(html: &str, across: f32, each: text::Each) -> f32 {
    SIGNED.with_borrow_mut(|kept| {
        if kept.as_ref().is_none_or(|k| k.0 != html) {
            // (A picture from the internet is not fetched for this.)
            *kept = Some((html.to_owned(), rich::read::read(html, &|_| None)));
        }
        let Some((_, doc)) = kept else { return 0.0 };
        let none: HashMap<String, Drawn> = HashMap::new();
        text::lay(&mut text::Text { doc, pictures: &none, pasted: &mut None, room: across }, across, 400.0, each)
    })
}

impl View for Write {
    type Message = ();

    /// The picture of the signature is there.
    fn message(&mut self, _: (), cx: &mut Cx<Self>) {
        cx.invalidate();
    }

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        self.run(command, cx).unwrap_or(false)
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let p = theme::palette();
        let room = self.room.get();
        if room.0 >= 1.0 {
            (self.coming, self.drawn) = (None, true);
        }
        let inside = if room.0 < 1.0 {
            div().into_element()
        } else if let Some(why) = self.trouble.clone() {
            self.instead(why, vec![(w("Close"), "give-up")], cx)
        } else if self.away.is_some() {
            self.instead(w("This draft is open in another window.").into(), vec![(w("Show"), "raise")], cx)
        } else if self.bare {
            self.bare_view(room, cx)
        } else {
            self.letter_view(room, cx)
        };
        let card = self.card || self.bare;
        let edge = canvas(move |g, b| {
            if card {
                style::frame_rect(g, style::snap(g, b), marks::line(&theme::palette()));
            }
        })
        .paint_key(28)
        .absolute()
        .inset_0();
        // Its owner gives it as much room as it wants, when there is.
        let wants = if room.0 < 1.0 { 0.0 } else { self.wants(room.0, cx) };
        if self.card && (wants - self.told).abs() > 0.5 {
            self.told = wants;
            cx.emit(Event::Sized);
        }
        div()
            .relative()
            .w(px(room.0))
            .h(px(room.1))
            .bg(style::c(p.document_background))
            .with_focus_handle(&self.within)
            .on_drop(cx.listener(|v: &mut Write, d: &olo_kit::ExternalPaths, cx| v.attach(d.paths().to_vec(), cx)))
            .child(inside)
            .child(edge)
            .into_element()
    }
}

/// The words of a quotation: what stands above it, and what was written,
/// without the signs that say so.
fn apart(said: &str) -> (String, String) {
    let at = said.lines().position(|l| l.starts_with('>')).unwrap_or(usize::MAX);
    let own: Vec<&str> = said.lines().take(at).collect();
    let quoted: Vec<&str> = said.lines().skip(at).map(|l| l.strip_prefix("> ").or(l.strip_prefix('>')).unwrap_or(l)).collect();
    (own.join("\n").trim().to_owned(), quoted.join("\n").trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_go_on_on_the_next_line() {
        assert_eq!(flow(&[40.0, 40.0, 40.0], 5.0, 100.0), (vec![(0.0, 0), (45.0, 0), (0.0, 1)], 2));
        assert_eq!(flow(&[140.0, 10.0], 5.0, 100.0), (vec![(0.0, 0), (0.0, 1)], 2));
        assert_eq!(flow(&[], 5.0, 100.0), (vec![], 1));
    }

    #[test]
    fn a_quotation_shows_without_its_signs() {
        assert_eq!(apart("On Monday Eva wrote:\n\n> Hi,\n>\n> > who?\n> Eva\n"), ("On Monday Eva wrote:".into(), "Hi,\n\n> who?\nEva".into()));
        assert_eq!(apart("From: Eva\n\nHi"), ("From: Eva\n\nHi".into(), String::new()));
    }
}
