//! Where a conversation shows: the engine's frames, our scroll bar beside
//! them, and the pointer and keys on their way back.
use mailroom_wire::{Ask, Link, Look, Part, Place, Pointer, QUOTED, Thing, Title, Told, Words, is_link};
use olo_kit::{
    Bounds, ClipboardItem, Cx, Element, InteractiveElement as _, IntoElement as _, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, ScrollWheelEvent,
    SharedString, Styled as _, View, agent, clipboard, div, metrics as m, point, px, style, theme,
    widgets::{SLIM_BAR, SlimScrollBar},
};
use std::cell::Cell;

use crate::{
    rich,
    room::{Engine, Said},
    sizes::sized as sizes,
    words::w,
};

/// How the pane reaches the view it is in.
pub trait Holds: View<Message: Send> {
    fn pane(&mut self) -> &mut Pane;
    fn pane_ref(&self) -> &Pane;
    fn said(said: Said) -> Self::Message;
    fn sized(size: Size) -> Self::Message;
    /// Something on the page is the window's to do.
    fn on_page(&mut self, what: OnPage, cx: &mut Cx<Self>);
    /// The person clicked in the mail or moved it.
    fn touched(&mut self, _: &mut Cx<Self>) {}
}

/// What the page asks of its window.
pub enum OnPage {
    /// A person clicked a link in the mail.
    Link(String),
    /// Something of ours was clicked.
    Act(String),
    /// The right button, with what is under the pointer: a link, or
    /// something of ours.
    Menu(Point<Pixels>, Option<String>, Option<String>),
    /// The mail has a picture at this address.
    Wants(u64, String),
    Found(u32),
    /// The words that are chosen, or none.
    Words(String),
    /// Everything of the page is there.
    Whole,
    /// The look is about to change, and the colours that are in the title
    /// and the messages with it.
    Look,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    width: u32,
    height: u32,
    scale: f64,
}

pub struct Pane {
    engine: Option<Engine>,
    /// The number of this pane's picture in the window.
    surface: u64,
    /// The size of its last picture, in device pixels.
    drawn: (u32, u32),
    /// Where it was drawn last, and the size that the engine knows.
    at: Cell<Bounds<Pixels>>,
    measured: Cell<Option<Size>>,
    look: Look,
    page: u64,
    title: Title,
    parts: Vec<Part>,
    /// Where the messages are on the page, and what of ours can be clicked.
    pub places: Vec<Place>,
    pub things: Vec<Thing>,
    /// The links of the mails, for agents.
    links: Vec<Link>,
    /// What it is and the words on it, for agents.
    pub name: SharedString,
    pub said: SharedString,
    /// How high the page is and how far down it shows.
    height: f64,
    top: f64,
    held: u32,
    cursor: String,
    /// Where the link under the pointer leads, and its words.
    pub over: Option<String>,
    pub over_words: Option<String>,
    /// A message to go to once it has opened.
    going: Option<usize>,
    /// This page was tried once more after its process ended.
    again: bool,
    /// How far down it was then.
    back_to: Option<f64>,
    /// Why no mail can be drawn.
    pub trouble: Option<String>,
    pub engine_name: Option<String>,
    /// What the page copies next goes on the clipboard as Markdown.
    as_markdown: bool,
    /// The file that was clicked, by what a click on it does.
    chosen: Option<String>,
    /// How many clicks the last press was. 0: it has done something already.
    clicks: usize,
}

/// What a click on a file is called: `file:MESSAGE:FILE`.
const FILE: &str = "file:";

fn css(c: olo_theme::Rgba) -> String {
    format!("rgb({} {} {})", c[0], c[1], c[2])
}

pub fn look() -> Look {
    let p = theme::palette();
    let mix = |t: f32| olo_theme::mix(p.document_text, p.document_background, t);
    let dark = p.mode != olo_theme::ThemeMode::Light;
    let face = |t: f32| if dark { olo_theme::mix(p.control_background, [255, 255, 255, 255], t) } else { olo_theme::mix(p.control_background, [255, 255, 255, 255], t * 6.0) };
    Look {
        dark,
        ground: css(ground(&p)),
        paper: css(p.document_background),
        ink: css(p.document_text),
        quiet: css(mix(0.38)),
        line: css(mix(if dark { 0.8 } else { 0.86 })),
        accent: css(crate::marks::accent(&p, p.document_background)),
        font: style::UI_FONT.into(),
        mono: style::MONO_FONT.into(),
        size: f64::from(sizes().plain()) + 1.0,
        space: sizes().space(),
        print: false,
        bare: false,
        button: [css(olo_theme::mix(p.control_background, p.document_text, 0.45)), css(face(0.08)), css(face(0.0))],
        words: Words {
            save_all: w("Save All").into(),
            quoted: w("Quoted text").into(),
            remove: w("Remove").into(),
            forwarded: w("Forwarded message").into(),
            to: w("to {}").into(),
            ..Words::default()
        },
    }
}

/// Behind the messages.
pub fn ground(p: &olo_theme::Palette) -> olo_theme::Rgba {
    olo_theme::mix(p.document_background, p.panel_background, if p.mode == olo_theme::ThemeMode::Light { 0.45 } else { 0.35 })
}

impl Pane {
    pub fn new() -> Pane {
        Pane {
            engine: None,
            surface: 1,
            drawn: (0, 0),
            at: Cell::default(),
            measured: Cell::default(),
            look: look(),
            page: 0,
            title: Title::default(),
            parts: Vec::new(),
            places: Vec::new(),
            things: Vec::new(),
            links: Vec::new(),
            name: w("Conversation"),
            said: SharedString::default(),
            height: 0.,
            top: 0.,
            held: 0,
            cursor: String::new(),
            over: None,
            over_words: None,
            going: None,
            again: false,
            back_to: None,
            trouble: None,
            engine_name: None,
            as_markdown: false,
            chosen: None,
            clicks: 0,
        }
    }

    fn ask(&self, ask: Ask) {
        if let Some(e) = &self.engine {
            e.ask(ask);
        }
    }

    /// Shows a conversation from its top.
    pub fn show(&mut self, title: Title, parts: Vec<Part>) {
        self.top = 0.;
        (self.over, self.places, self.things, self.links) = (None, Vec::new(), Vec::new(), Vec::new());
        self.back_to = None;
        self.set(title, parts);
    }

    /// The same page once more, where it stood: its pictures are asked for
    /// again.
    pub fn show_again(&mut self, title: Title, parts: Vec<Part>) {
        (self.back_to, self.top) = (Some(self.top), 0.);
        self.set(title, parts);
    }

    fn set(&mut self, title: Title, parts: Vec<Part>) {
        self.page += 1;
        (self.title, self.parts, self.again, self.chosen) = (title, parts, false, None);
        self.start_anew();
        self.ask_page();
    }

    fn ask_page(&self) {
        self.ask(Ask::Show { page: self.page, title: self.title.clone(), parts: self.parts.clone() });
    }

    /// Nothing shows.
    pub fn clear(&mut self) {
        if !self.parts.is_empty() {
            self.show(Title::default(), Vec::new());
        }
    }

    /// Changes what differs, and leaves the rest as it is.
    pub fn change(&mut self, title: Title, parts: Vec<Part>) {
        if parts.len() != self.parts.len() {
            return self.show_again(title, parts);
        }
        if title != self.title {
            self.title = title;
            self.ask(Ask::Title { page: self.page, title: self.title.clone() });
        }
        for (at, part) in parts.into_iter().enumerate() {
            if self.parts[at] != part {
                self.parts[at] = part.clone();
                self.ask(Ask::Part { page: self.page, at, part });
            }
        }
    }

    /// Words to look for in all that shows; none ends it.
    pub fn find(&self, words: Option<String>, back: bool) {
        self.ask(Ask::Find { words, back });
    }

    pub fn picture(&self, want: u64, picture: Option<(String, Vec<u8>)>) {
        if let Some(e) = &self.engine {
            e.picture(want, picture);
        }
    }

    /// The message at the top of what shows.
    pub fn at_part(&self) -> usize {
        self.places.iter().rposition(|p| p.height > 0. && p.top <= self.top + 24.).unwrap_or(0)
    }

    pub fn show_part(&mut self, n: usize) {
        if let Some(p) = self.places.get(n) {
            self.scroll_to(p.top - 8.);
        }
    }

    pub fn go_when_there(&mut self, n: usize) {
        self.going = Some(n);
    }

    /// How high the messages are, with the space below the last one. 0:
    /// nobody knows yet. (The page itself is never lower than its window.)
    pub fn high(&self) -> f32 {
        self.places.iter().map(|p| p.top + p.height).fold(0., f64::max) as f32 + if self.places.is_empty() { 0.0 } else { 12.0 }
    }

    pub fn page(&self) -> u64 {
        self.page
    }

    pub fn is_dark(&self) -> bool {
        self.look.dark
    }

    pub fn try_again(&mut self) {
        self.trouble = None;
        self.again = false;
        self.measured.set(None);
    }

    /// What of ours is at a place in the window.
    fn thing_at(&self, at: Point<Pixels>) -> Option<&Thing> {
        let o = self.at.get().origin;
        let (x, y) = (f64::from(f32::from(at.x - o.x)), f64::from(f32::from(at.y - o.y)) + self.top);
        self.things.iter().rev().find(|t| x >= t.at[0] && y >= t.at[1] && x < t.at[0] + t.at[2] && y < t.at[1] + t.at[3])
    }

    /// Where something of ours is in the window.
    pub fn where_is(&self, act: &str) -> Option<Bounds<Pixels>> {
        let t = self.things.iter().find(|t| t.act == act)?;
        let o = self.at.get().origin;
        Some(Bounds { origin: point(o.x + px(t.at[0] as f32), o.y + px((t.at[1] - self.top) as f32)), size: olo_kit::size(px(t.at[2] as f32), px(t.at[3] as f32)) })
    }

    /// After an end, the next drawing starts the engine again (`sized`). Not
    /// an engine that never worked, or that found its room unsafe.
    fn start_anew(&mut self) {
        if self.engine.is_none() && self.engine_name.is_some() {
            self.trouble = None;
            self.measured.set(None);
        }
    }

    /// A process that draws has gone. Its page is tried once more: a mail
    /// that ends it each time must not keep the computer busy.
    fn once_more(&mut self) -> bool {
        if std::mem::replace(&mut self.again, true) {
            return false;
        }
        (self.back_to, self.top, self.chosen) = (Some(self.top), 0., None);
        true
    }

    /// The file that is chosen, as the command that opens it.
    pub fn chosen(&self) -> Option<&str> {
        self.chosen.as_deref()
    }

    /// Chooses a file, or none.
    pub fn choose(&mut self, file: Option<String>) {
        if self.chosen != file {
            self.chosen = file;
            self.ask(Ask::Choose { act: self.chosen.clone() });
        }
    }

    /// Whether a click on this file opens it: the second one does, and the
    /// first chooses it. (The page tells of a click a moment later. When the
    /// second press is there before that, both are told after it, and one of
    /// them opens it.)
    fn opens(&mut self, act: &str) -> bool {
        if std::mem::take(&mut self.clicks) == 2 {
            return true;
        }
        self.choose(Some(act.to_owned()));
        false
    }

    pub fn select_all(&self) {
        self.ask(Ask::SelectAll);
    }

    /// Asks for the words that are chosen: they come as [`OnPage::Words`].
    /// False when no page is there to ask.
    pub fn ask_words(&self) -> bool {
        let there = self.engine.is_some() && self.trouble.is_none() && !self.parts.is_empty();
        if there {
            self.ask(Ask::Words);
        }
        there
    }

    pub fn copy(&mut self, as_markdown: bool) {
        self.as_markdown = as_markdown;
        self.ask(Ask::Copy);
    }

    fn shown(&self) -> f64 {
        self.measured.get().map_or(0., |s| f64::from(s.height))
    }

    pub fn scroll_to(&mut self, to: f64) {
        let to = to.clamp(0., (self.height - self.shown()).max(0.));
        if to != self.top {
            self.top = to;
            self.ask(Ask::Scroll { to });
        }
    }

    pub fn scroll_by(&mut self, by: f64) {
        self.scroll_to(self.top + by);
    }

    /// A screenful down or up, less a line to go on from.
    pub fn leaf(&mut self, down: bool) {
        let by = (self.shown() - 40.).max(40.);
        self.scroll_by(if down { by } else { -by });
    }

    fn pointer(&self, what: Pointer, at: Point<Pixels>, button: u32, count: usize, k: olo_kit::Modifiers) -> Ask {
        let o = self.at.get().origin;
        Ask::Pointer {
            what,
            x: f64::from(f32::from(at.x - o.x)),
            y: f64::from(f32::from(at.y - o.y)),
            button,
            count: count.clamp(1, 3) as u32,
            held: self.held,
            shift: k.shift,
            ctrl: k.control,
            alt: k.alt,
        }
    }
}

fn number(button: MouseButton) -> Option<(u32, u32)> {
    match button {
        MouseButton::Left => Some((1, 1)),
        MouseButton::Middle => Some((2, 2)),
        MouseButton::Right => Some((3, 4)),
        MouseButton::Navigate(_) => None,
    }
}

/// The view was told its size by its own drawing.
pub fn sized<V: Holds>(v: &mut V, size: Size, cx: &mut Cx<V>) {
    let messenger = cx.messenger();
    let p = v.pane();
    if p.engine.is_none() && p.trouble.is_none() {
        let engine = Engine::start(p.look.clone(), (size.width, size.height, size.scale), move |said| _ = messenger.send(V::said(said)));
        if p.page > 0 {
            engine.ask(Ask::Show { page: p.page, title: p.title.clone(), parts: p.parts.clone() });
        }
        p.engine = Some(engine);
    } else {
        p.ask(Ask::Size { width: size.width, height: size.height, scale: size.scale });
        p.scroll_by(0.);
    }
}

pub fn heard<V: Holds>(v: &mut V, said: Said, cx: &mut Cx<V>) {
    let p = v.pane();
    match said {
        // (That is for paper.)
        Said::Sheet(..) => {}
        Said::Frame(frame, size) => {
            cx.present_external(p.surface, frame);
            // (Its place follows from its size.)
            if std::mem::replace(&mut p.drawn, size) != size {
                cx.invalidate();
            }
            return;
        }
        Said::Ended(why) => {
            tracing::warn!("the page process has gone: {why}");
            // (The last picture stays the surface's. Olo hides it when it isn't
            // placed. Taken away, it would lose its place and not get it back.)
            (p.engine, p.trouble) = (None, Some(why));
            if p.engine_name.is_some() && p.once_more() {
                p.start_anew();
            }
        }
        Said::Told(told) => match told {
            Told::Ready { engine } => p.engine_name = Some(engine),
            Told::Laid { page, height, parts, things, links } if page == p.page => {
                (p.height, p.places, p.things, p.links) = (height, parts, things, links);
                if let Some(n) = p.going.take() {
                    p.show_part(n);
                }
                if p.back_to.is_some_and(|to| to + p.shown() <= height) {
                    // (High enough to be where it was.)
                    let to = p.back_to.take().unwrap_or_default();
                    p.scroll_to(to);
                }
                p.scroll_by(0.);
            }
            Told::Whole { page } if page == p.page => {
                if let Some(to) = p.back_to.take() {
                    p.scroll_to(to);
                }
                v.on_page(OnPage::Whole, cx);
            }
            // (It went there by itself.)
            Told::At { page, to } if page == p.page => p.top = to.clamp(0., (p.height - p.shown()).max(0.)),
            Told::Acted { page, act } if page == p.page => {
                if !act.starts_with(FILE) || p.opens(&act) {
                    return v.on_page(OnPage::Act(act), cx);
                }
            }
            Told::Found { count } => return v.on_page(OnPage::Found(count), cx),
            Told::Seek { page, to } if page == p.page => p.scroll_to(to),
            // (Looked at once more here: what the page process says is no
            // more to be trusted than the mail that it draws.)
            Told::Over { link, words } => (p.over, p.over_words) = (link.filter(|l| is_link(l)), words),
            Told::Cursor { name } => p.cursor = name,
            Told::Clicked { link } if is_link(&link) => return v.on_page(OnPage::Link(link), cx),
            Told::Words { page, words } if page == p.page => return v.on_page(OnPage::Words(words), cx),
            Told::Copied { text, html } => {
                let html = html.filter(|_| std::mem::take(&mut p.as_markdown));
                clipboard::write(ClipboardItem::new_string(html.map_or(text, |h| rich::markdown::markdown(&rich::read::read(&h, &|_| Some((1.0, 1.0))), 0))));
            }
            Told::Wants { page, want, address } => {
                if page == p.page {
                    return v.on_page(OnPage::Wants(want, address), cx);
                }
                p.picture(want, None);
            }
            Told::Gone { why } => {
                tracing::warn!("the process that draws mail has gone: {why}");
                if p.once_more() {
                    p.ask_page();
                } else {
                    (p.engine, p.trouble) = (None, Some(w("The engine that draws mail stopped twice on this one.").into()));
                }
            }
            _ => {}
        },
    }
    cx.invalidate();
}

/// Where the last picture of the page goes in its area. After a change of
/// size the page needs a moment for the next one. Meanwhile a picture that
/// is almost as large stretches, a smaller one keeps its size, and one that
/// is much too large would be squeezed: it is a dot in the corner. (Not
/// placed at all, Olo lets go of it. A page that has its old size again
/// draws nothing new, and would stay away.)
fn place(area: Bounds<Pixels>, drawn: (u32, u32), scale: f32) -> Bounds<Pixels> {
    let (w, h) = (f32::from(area.size.width), f32::from(area.size.height));
    let own = (drawn.0 as f32 / scale, drawn.1 as f32 / scale);
    let near = |own: f32, room: f32| (own - room).abs() <= room * 0.1 + 1.0;
    if drawn == (0, 0) || near(own.0, w) && near(own.1, h) {
        return area;
    }
    let fits = own.0 <= w * 1.1 + 1.0 && own.1 <= h + 1.0;
    let (w, h) = if fits { (own.0.min(w).floor(), own.1.min(h).floor()) } else { (1.0, 1.0) };
    Bounds { origin: area.origin, size: olo_kit::size(px(w), px(h)) }
}

pub fn body<V: Holds>(v: &mut V, cx: &mut Cx<V>) -> Element {
    let now = look();
    if v.pane().look != now {
        v.on_page(OnPage::Look, cx);
        let p = v.pane();
        p.look = now.clone();
        p.ask(Ask::Look { look: now });
    }
    let p = v.pane();
    let (top, shown, height) = (p.top as f32, p.shown() as f32, p.height as f32);
    let hand = match p.cursor.as_str() {
        "pointer" => olo_kit::CursorStyle::PointingHand,
        "text" => olo_kit::CursorStyle::IBeam,
        _ => olo_kit::CursorStyle::Arrow,
    };
    let target = cx.messenger();
    let picture = cx.canvas(move |v: &V, g, area| {
        let area = area.intersect(&g.clip());
        let whole = Bounds::from_corners(point(px(f32::from(area.left()).ceil()), px(f32::from(area.top()).ceil())), point(px(f32::from(area.right()).floor()), px(f32::from(area.bottom()).floor())));
        if whole.size.width < px(1.) || whole.size.height < px(1.) {
            return;
        }
        let p = v.pane_ref();
        let size = Size { width: f32::from(whole.size.width) as u32, height: f32::from(whole.size.height) as u32, scale: g.scale_factor().into() };
        if p.measured.replace(Some(size)) != Some(size) {
            target.send(V::sized(size));
        }
        p.at.set(whole);
        // (Its ground is the whole pane's, below: a page on whole points may
        // end a device pixel before it.)
        g.place_external(p.surface, place(whole, p.drawn, g.scale_factor()));
        agent::record(g, agent::Node { role: "Document", name: Some(p.name.clone()), value: Some(p.said.clone()), bounds: whole, enabled: true, ..Default::default() });
        // What of ours can be clicked there. (It is in the picture, so
        // nothing else tells an agent.)
        let there =
            |[left, top, wide, high]: [f64; 4]| Bounds { origin: point(whole.left() + px(left as f32), whole.top() + px((top - p.top) as f32)), size: olo_kit::size(px(wide as f32), px(high as f32)) };
        for t in &p.things {
            let selected = t.act.starts_with(FILE).then(|| p.chosen.as_ref() == Some(&t.act));
            let at = there(t.at);
            let seen = at.intersect(&whole);
            if seen.size.width > px(1.) && seen.size.height > px(1.) {
                // (Who a mail is from and to are words in a line.)
                let role = if t.act.starts_with("who:") || t.act.starts_with("people:") { "Link" } else { "Button" };
                agent::record(g, agent::Node { role, name: Some(t.name.clone().into()), bounds: seen, enabled: true, clickable: true, selected, ..Default::default() });
            }
        }
        // And the links of the mail, each with where it really leads. Those
        // further down are there too, as what doesn't show.
        for l in &p.links {
            let (role, to) = if l.to == QUOTED { ("Button", None) } else { ("Link", Some(l.to.clone().into())) };
            let said = if l.name.is_empty() { &l.to } else { &l.name };
            agent::record(g, agent::Node { role, name: Some(said.clone().into()), value: to, bounds: there(l.at), enabled: true, clickable: true, clip: Some(whole), ..Default::default() });
        }
    });
    let bar = SlimScrollBar::new("page-scroll", top, shown, height).on_scroll(cx.listener(|v: &mut V, to: &f32, cx| {
        v.pane().scroll_to(f64::from(*to));
        v.touched(cx);
        cx.invalidate();
    }));
    // The picture lies over everything that this window draws, so the bar has
    // a strip of its own beside it.
    div()
        .size_full()
        .flex()
        .bg(style::c(ground(&theme::palette())))
        .cursor(hand)
        .child(div().flex_1().min_w(px(0.)).h_full().child(picture.size_full()))
        .child(div().relative().flex_none().w(px(SLIM_BAR)).h_full().child(bar))
        .on_any_mouse_down(cx.listener(|v: &mut V, e: &MouseDownEvent, cx| {
            if e.button == MouseButton::Right && v.pane().at.get().contains(&e.position) {
                let p = v.pane();
                let (link, thing) = (p.over.clone(), p.thing_at(e.position).map(|t| t.act.clone()));
                p.choose(thing.clone().filter(|t| t.starts_with(FILE)));
                v.on_page(OnPage::Menu(e.position, link, thing), cx);
                cx.stop_propagation();
                return;
            }
            // (Not the scroll bar's.)
            if let Some((button, bit)) = number(e.button).filter(|_| v.pane().at.get().contains(&e.position)) {
                let p = v.pane();
                p.clicks = e.click_count;
                if p.thing_at(e.position).is_none_or(|t| !t.act.starts_with(FILE)) {
                    p.choose(None);
                }
                p.ask(p.pointer(Pointer::Down, e.position, button, e.click_count, e.modifiers));
                p.held |= bit;
                v.touched(cx);
                cx.stop_propagation();
            }
        }))
        .on_window_mouse_up(cx.listener(|v: &mut V, e: &MouseUpEvent, _| {
            let p = v.pane();
            if let Some((button, bit)) = number(e.button).filter(|(_, bit)| p.held & bit != 0) {
                p.ask(p.pointer(Pointer::Up, e.position, button, e.click_count, e.modifiers));
                p.held &= !bit;
            }
        }))
        .on_window_mouse_move(cx.listener(|v: &mut V, e: &MouseMoveEvent, _| {
            let p = v.pane();
            if p.held != 0 || p.at.get().contains(&e.position) {
                p.ask(p.pointer(Pointer::Move, e.position, 0, 1, e.modifiers));
            }
        }))
        .on_scroll_wheel(cx.listener(|v: &mut V, e: &ScrollWheelEvent, cx| {
            let by = f32::from(e.delta.pixel_delta(px(m::LIST_ROW)).y);
            v.pane().scroll_by(-f64::from(by));
            v.touched(cx);
            cx.invalidate();
        }))
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One click chooses a file and the second opens it, also when the page
    /// tells of the first one late.
    #[test]
    fn a_file_opens_with_two_clicks() {
        let mut p = Pane::new();
        p.clicks = 1;
        assert!(!p.opens("file:0:1"));
        assert_eq!(p.chosen(), Some("file:0:1"));
        p.clicks = 2;
        assert!(p.opens("file:0:1"));
        // A third does nothing more.
        p.clicks = 3;
        assert!(!p.opens("file:0:1"));
        // Both clicks are told after the second press: it opens once.
        p.clicks = 2;
        assert_eq!([p.opens("file:0:0"), p.opens("file:0:0")], [true, false]);
        assert_eq!(p.chosen(), Some("file:0:0"));
        // Another conversation has nothing chosen.
        p.show(Title::default(), Vec::new());
        assert_eq!(p.chosen(), None);
    }

    #[test]
    fn an_old_picture_is_never_squeezed() {
        let area = Bounds { origin: point(px(10.), px(20.)), size: olo_kit::size(px(600.), px(200.)) };
        let at = |w: u32, h: u32| {
            let b = place(area, (w, h), 2.);
            (f32::from(b.size.width), f32::from(b.size.height))
        };
        assert_eq!(at(1200, 400), (600., 200.));
        // An edge that is dragged.
        assert_eq!(at(1170, 416), (600., 200.));
        // It was lower than it is now, or higher.
        assert_eq!(at(1200, 240), (600., 120.));
        assert_eq!(at(1200, 1280), (1., 1.));
        assert_eq!(at(2000, 400), (1., 1.));
    }
}
