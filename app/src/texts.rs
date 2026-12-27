//! The windows Signatures and Templates: a list of texts that go into
//! letters, and the one that is chosen, to write in. A signature can be
//! written as HTML too, with what becomes of it beside it.

use std::{collections::HashMap, time::Duration};

use mailroom_engine::{
    clean::{self, REMOTE},
    own::{Signature, Template},
};
use mailroom_wire::{Part, Title};
use olo_kit::{
    Child, ClickEvent, Cx, Element, InteractiveElement as _, IntoElement as _, KeyDownEvent, Menu, MenuBar, MouseButton, MouseDownEvent, ParentElement as _, ScrollHandle, SharedString, Styled as _,
    TimerId, View, WindowOptions,
    app_menu::{ABOUT, SHORTCUTS, on_about},
    canvas, div, metrics as m, open_window, px, style, theme,
    widgets::{Button, ControlState, MenuField, ScrollView, StringView, TextControl, TextField, TextFieldEvent, control, text_field},
};
use olo_sync::Mutex;

use crate::{
    begin::{self, Mine, THEIRS},
    hub::{Ear, Told, hub},
    pane::{self, Holds, OnPage, Pane, Size},
    rich::{self, Doc},
    room::Said,
    win::{LEAST, first_items},
    words::{count, w},
    write::{self, Event, Write},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Signatures,
    Templates,
}

#[derive(Debug, Clone, Default)]
struct Entry {
    n: i64,
    name: String,
    subject: String,
    doc: String,
    /// It is written as HTML.
    html: bool,
}

/// A picture, and what kind of file it is.
type Picture = Option<(String, Vec<u8>)>;

pub enum Msg {
    Told(Told),
    Raise,
    Said(Said),
    Sized(Size),
    /// A picture that the preview wants: its page, its number there, its
    /// address.
    Picture(u64, u64, String, Picture),
}

struct Texts {
    kind: Kind,
    all: Vec<Entry>,
    on: Option<i64>,
    name: Child<TextField>,
    subject: Child<TextField>,
    text: Child<Write>,
    source: Child<TextField>,
    source_scroll: ScrollHandle,
    /// What becomes of that HTML, and what is to be said about it.
    pane: Pane,
    note: SharedString,
    /// The pictures that it had, by their address.
    pictures: HashMap<String, Picture>,
    /// The addresses, and which signature each has.
    mine: Vec<Mine>,
    usual: HashMap<String, Option<i64>>,
    timer: Option<TimerId>,
    scroll: ScrollHandle,
    below: ScrollHandle,
    _ear: Ear,
}

type Raise = Box<dyn Fn() -> bool + Send>;

/// The window of each kind that is open.
static OPEN: Mutex<[Option<Raise>; 2]> = Mutex::new([None, None]);

pub fn signatures() {
    show(Kind::Signatures);
}

pub fn templates() {
    show(Kind::Templates);
}

fn list_wide() -> f32 {
    // (Its two buttons have room in every language.)
    (Button::new(w("Add")).natural_width() + Button::new(w("Remove")).natural_width() + m::TIGHT).ceil().max(176.0)
}

/// Narrower than this the list is above the text.
const NARROW: f32 = 480.0;
/// Lower than this the addresses are beside the text, or not there.
const LOW: f32 = 290.0;
/// How wide the addresses are beside the text.
const BESIDE: f32 = 330.0;
/// With this much room the preview is beside the HTML, and not below it.
const SIDE_BY_SIDE: f32 = 540.0;
/// And with less than this in height there is no preview.
const BOTH: f32 = 130.0;

fn show(kind: Kind) {
    if OPEN.lock().unwrap()[kind as usize].as_ref().is_some_and(|raise| raise()) {
        return;
    }
    let (title, keep) = if kind == Kind::Signatures { (w("Signatures"), "signatures") } else { (w("Templates"), "templates") };
    open_window(WindowOptions::new(title, 700.0, 440.0).min_size(LEAST.0, LEAST.1).keep_size(keep), move |cx| {
        let raise = cx.messenger();
        OPEN.lock().unwrap()[kind as usize] = Some(Box::new(move || raise.send(Msg::Raise)));
        let messenger = cx.messenger();
        let ear = hub().listen(move |t| _ = messenger.send(Msg::Told(t)));
        on_about(cx, crate::forms::about);
        let name = text_field(cx, |f| f.name(w("Name")).hint(w("Name")).max_len(80));
        let subject = text_field(cx, |f| f.name(w("Subject")).hint(w("Subject")).max_len(900));
        for f in [&name, &subject] {
            cx.subscribe(f, |v: &mut Texts, e: &TextFieldEvent, cx| {
                if matches!(e, TextFieldEvent::Changed) {
                    v.wrote(cx);
                }
            });
        }
        let text = cx.new_view(Write::bare);
        cx.subscribe(&text, |v: &mut Texts, e: &Event, cx| {
            if matches!(e, Event::Written) {
                v.wrote(cx);
            }
        });
        let source_scroll = ScrollHandle::new();
        let source = text_field(cx, |f| f.name("HTML").hint(w("Write or paste HTML here")).multiline(false).font(style::mono_font(olo_kit::FontWeight::NORMAL)).scrolled_by(&source_scroll));
        cx.subscribe(&source, |v: &mut Texts, e: &TextFieldEvent, cx| {
            if matches!(e, TextFieldEvent::Changed) {
                v.wrote(cx);
            }
        });
        let mut pane = Pane::new();
        pane.name = w("Preview");
        let mut v = Texts {
            kind,
            all: Vec::new(),
            on: None,
            name,
            subject,
            text,
            source,
            source_scroll,
            pane,
            note: SharedString::default(),
            pictures: HashMap::new(),
            mine: Vec::new(),
            usual: HashMap::new(),
            timer: None,
            scroll: ScrollHandle::new(),
            below: ScrollHandle::new(),
            _ear: ear,
        };
        v.read(cx);
        v
    });
}

impl Texts {
    fn read(&mut self, cx: &mut Cx<Self>) {
        let doer = cx.doer();
        hub().job(move |desk| {
            let (mine, usual, signatures, templates) = begin::lists(desk, &hub().book());
            doer.run(move |v: &mut Texts, cx| {
                (v.mine, v.usual) = (mine, usual);
                // (What is open may have been changed since this was read.)
                let open = v.chosen().cloned();
                v.all = match v.kind {
                    Kind::Signatures => signatures.into_iter().map(|s| Entry { n: s.n, name: s.name, subject: String::new(), html: begin::source(&s.doc).is_some(), doc: s.doc }).collect(),
                    Kind::Templates => templates.into_iter().map(|t| Entry { n: t.n, name: t.name, subject: t.subject, doc: t.doc, html: false }).collect(),
                };
                if let Some((e, open)) = open.and_then(|o| v.all.iter_mut().find(|e| e.n == o.n).map(|e| (e, o))) {
                    *e = open;
                }
                if v.on.is_none_or(|n| !v.all.iter().any(|e| e.n == n)) {
                    v.choose(v.all.first().map(|e| e.n), cx);
                }
                cx.invalidate();
            });
        });
    }

    fn choose(&mut self, n: Option<i64>, cx: &mut Cx<Self>) {
        self.keep(cx);
        self.on = n;
        let e = self.all.iter().find(|e| Some(e.n) == n).cloned().unwrap_or_default();
        anew(&self.name, &e.name, cx);
        anew(&self.subject, &e.subject, cx);
        self.fill(&e, cx);
    }

    /// Puts the text of one where it is written.
    fn fill(&mut self, e: &Entry, cx: &mut Cx<Self>) {
        let html = begin::source(&e.doc).filter(|_| e.html);
        self.text.update(cx, |t, cx| t.set_text(if e.html { Doc::new(String::new(), None) } else { Doc::read(&e.doc) }, cx));
        anew(&self.source, html.as_deref().unwrap_or_default(), cx);
        self.source_scroll.set_offset_once_laid_out(cx, olo_kit::point(px(0.0), px(0.0)));
        self.preview(html.as_deref());
        cx.invalidate();
    }

    fn chosen(&self) -> Option<&Entry> {
        self.on.and_then(|n| self.all.iter().find(|e| e.n == n))
    }

    fn is_html(&self) -> bool {
        self.chosen().is_some_and(|e| e.html)
    }

    /// Draws what becomes of the HTML, as others get it.
    fn preview(&mut self, source: Option<&str>) {
        let Some(source) = source.filter(|s| !s.trim().is_empty()) else {
            self.note = SharedString::default();
            return self.pane.clear();
        };
        let s = clean::signature(source);
        self.note = if s.words {
            w("This HTML can’t be read for certain, so only its words are sent.")
        } else if s.unseen > 0 {
            count(s.unseen, "1 picture isn’t on the web, so others won’t see it.", "{n} pictures aren’t on the web, so others won’t see them.").into()
        } else if s.sheet {
            w("Many mail programs leave out style sheets.")
        } else {
            w("As others see it")
        };
        self.pane.said = rich::html::plain(&rich::read::read(&s.html, &|_| None)).into();
        // (On white, as most people read their mail.)
        let part = Part { html: Some(s.page), designed: true, zoom: 1.0, ..Part::default() };
        self.pane.change(Title::default(), vec![part]);
    }

    /// Goes on with the same signature as HTML, or as a text with looks.
    fn turn(&mut self, cx: &mut Cx<Self>) {
        let Some(e) = self.chosen().filter(|_| self.kind == Kind::Signatures) else { return };
        if !e.html {
            let html = begin::readable(self.text.read(cx).doc());
            return self.become_like(begin::as_source(&html), true, cx);
        }
        let (doc, whole) = begin::as_text(self.source.read(cx).text());
        let doc = doc.keep();
        if whole {
            return self.become_like(doc, false, cx);
        }
        let (doer, n) = (cx.doer(), self.on);
        let said = w("The words, the links and their looks stay. Pictures and the layout are lost.");
        olo_kit::widgets::open_alert(cx, &w("Edit This Signature as Text?"), "warning", &said, &[&w("Cancel"), &w("Edit as Text")], move |answer, _| {
            if *answer == Some(1) {
                let doc = doc.clone();
                doer.run(move |v: &mut Texts, cx| {
                    if v.on == n {
                        v.become_like(doc, false, cx);
                    }
                });
            }
        });
    }

    fn become_like(&mut self, doc: String, html: bool, cx: &mut Cx<Self>) {
        let Some(e) = self.on.and_then(|n| self.all.iter_mut().find(|e| e.n == n)) else { return };
        (e.doc, e.html) = (doc, html);
        let e = e.clone();
        self.fill(&e, cx);
        if html {
            self.source.focus(cx)
        } else {
            self.text.update(cx, |t, cx| t.take_keys(cx))
        }
        self.soon(cx);
    }

    /// A signature that begins as the one that Gmail has for an address.
    fn adopt(&mut self, email: &str, cx: &mut Cx<Self>) {
        let Some(html) = self.mine.iter().find(|a| a.alias.who.email == email).map(|a| a.alias.signature.clone()).filter(|s| !s.is_empty()) else { return };
        let (doc, whole) = begin::as_text(&html);
        let doc = if whole { doc.keep() } else { begin::as_source(&html) };
        self.new_one(Entry { name: email.to_owned(), doc, html: !whole, ..Entry::default() }, cx);
    }

    /// Something was typed: it is kept a moment later.
    fn wrote(&mut self, cx: &mut Cx<Self>) {
        let Some(n) = self.on else { return };
        let (name, subject) = (self.name.read(cx).text().trim().to_owned(), self.subject.read(cx).text().trim().to_owned());
        let doc = if self.is_html() { begin::as_source(self.source.read(cx).text()) } else { self.text.read(cx).doc().keep() };
        let Some(e) = self.all.iter_mut().find(|e| e.n == n) else { return };
        if (&e.name, &e.subject, &e.doc) == (&name, &subject, &doc) {
            return;
        }
        (e.name, e.subject, e.doc) = (name, subject, doc);
        self.soon(cx);
    }

    fn soon(&mut self, cx: &mut Cx<Self>) {
        if let Some(t) = self.timer.take() {
            cx.cancel(t);
        }
        self.timer = Some(cx.after_do(Duration::from_millis(500), |v: &mut Texts, cx| v.keep(cx)));
        cx.invalidate();
    }

    fn keep(&mut self, cx: &mut Cx<Self>) {
        let Some(t) = self.timer.take() else { return };
        cx.cancel(t);
        let Some(e) = self.chosen().cloned() else { return };
        if e.html {
            self.preview(begin::source(&e.doc).as_deref());
            cx.invalidate();
        }
        put(self.kind, e, |_| {});
    }

    fn add(&mut self, cx: &mut Cx<Self>) {
        let name = if self.kind == Kind::Signatures { w("New Signature") } else { w("New Template") };
        self.new_one(Entry { name: name.into(), ..Entry::default() }, cx);
    }

    fn new_one(&mut self, e: Entry, cx: &mut Cx<Self>) {
        self.keep(cx);
        let doer = cx.doer();
        put(self.kind, e.clone(), move |n| {
            doer.run(move |v: &mut Texts, cx| {
                v.all.push(Entry { n, ..e });
                v.choose(Some(n), cx);
                v.name.focus(cx);
                v.name.update(cx, |f, cx| f.select_all_text(cx));
            });
        });
    }

    fn remove(&mut self, cx: &mut Cx<Self>) {
        let Some(at) = self.on.and_then(|n| self.all.iter().position(|e| e.n == n)) else { return };
        if let Some(t) = self.timer.take() {
            cx.cancel(t);
        }
        let (kind, n) = (self.kind, self.all.remove(at).n);
        hub().choose(move |own| if kind == Kind::Signatures { own.forget_signature(n) } else { own.forget_template(n) });
        hub().say(Told::Drafts);
        let next = self.all.get(at).or(self.all.last()).map(|e| e.n);
        self.choose(next, cx);
    }

    fn row(&self, e: &Entry, across: f32, cx: &Cx<Self>) -> Element {
        let (n, on) = (e.n, self.on == Some(e.n));
        let name: SharedString = if e.name.is_empty() { w("(no name)") } else { e.name.clone().into() };
        let said = name.clone();
        control(format!("text-{n}"), across, m::LIST_ROW, move |g, b, s: ControlState| {
            let p = theme::palette();
            let b = style::snap(g, b);
            if on {
                style::fill_rect(g, b, style::c(p.list_selected_background));
            }
            if s.focused {
                style::frame_rect(g, b, style::c(p.control_highlight));
            }
            let ink = style::c(if on { p.list_selected_item_text } else { p.document_text });
            style::label_fit(g, b.left() + px(8.0), b.center().y, style::Align::Left, said.clone(), style::PLAIN_SIZE, crate::marks::plain(), ink, b.size.width - px(16.0));
        })
        .look((name.clone(), on))
        .focusable()
        .agent("Row", name, Some(on))
        .on_click(cx.listener(move |v: &mut Texts, _: &ClickEvent, cx| v.choose(Some(n), cx)))
        .into_element()
    }

    fn uses_high(&self) -> f32 {
        self.mine.len().clamp(1, 3) as f32 * (m::CONTROL_HEIGHT + m::TIGHT) - m::TIGHT
    }

    /// Which signature each address has.
    fn uses(&self, cx: &Cx<Self>) -> Element {
        let rows = self.mine.iter().map(|a| {
            let email = a.alias.who.email.clone();
            let mut all: Vec<(Option<i64>, SharedString)> = Vec::new();
            if !a.alias.signature.is_empty() {
                all.push((Some(THEIRS), w("Gmail’s")));
            }
            all.extend(self.all.iter().map(|e| (Some(e.n), e.name.clone().into())));
            all.push((None, w("No Signature")));
            let now = self.usual.get(&email).copied().flatten();
            let at = all.iter().position(|x| x.0 == now).unwrap_or(all.len() - 1);
            let keys: Vec<Option<i64>> = all.iter().map(|x| x.0).collect();
            let who = email.clone();
            let field =
                MenuField::new(format!("use-{email}"), all.into_iter().map(|x| x.1).collect(), at).name(email.clone()).width(170.0).on_change(cx.listener(move |v: &mut Texts, k: &usize, cx| {
                    let Some(n) = keys.get(*k).copied() else { return };
                    v.usual.insert(who.clone(), n);
                    let who = who.clone();
                    hub().choose(move |own| begin::set_usual(own, &who, n));
                    hub().say(Told::Drafts);
                    cx.invalidate();
                }));
            div().w_full().flex().flex_row().items_center().gap(px(m::SPACING)).child(div().flex_1().min_w_0().child(StringView::new(email).cut(true))).child(field)
        });
        let all = div().w_full().flex().flex_col().gap(px(m::TIGHT)).children(rows);
        div().w_full().h(px(self.uses_high())).flex_shrink_0().child(ScrollView::new(&self.below).border(false).auto_hide(true).child(all)).into_element()
    }
}

/// Another text in a field. Undo doesn't bring the one before back, since
/// that is another signature's.
fn anew(field: &Child<TextField>, text: &str, cx: &mut Cx<Texts>) {
    field.update(cx, |f, cx| {
        f.clear_secret(cx);
        f.set_text(text, cx);
    });
}

/// The HTML of a signature, with what becomes of it beside it or below it.
fn html_view(v: &mut Texts, room: (f32, f32), cx: &mut Cx<Texts>) -> Element {
    let p = theme::palette();
    let across = room.0 >= SIDE_BY_SIDE;
    // (In a very low window there is room for one of them.)
    let alone = !across && room.1 < BOTH;
    let half = if across {
        (((room.0 - m::SPACING) / 2.0).floor(), room.1)
    } else if alone {
        room
    } else {
        (room.0, ((room.1 - m::STACK) / 2.0).floor())
    };
    let focused = v.source.is_focused(cx);
    let all = |v: &mut Texts, _: &MouseDownEvent, cx: &mut Cx<Texts>| {
        v.source.focus(cx);
        v.source.update(cx, |f, cx| f.caret_to_end(cx));
    };
    let field = div().min_h(px(half.1 - 4.0)).flex().flex_col().px(px(m::TEXT_INSET)).py(px(3.0)).child(&v.source).child(div().flex_1().on_mouse_down(MouseButton::Left, cx.listener(all)));
    let source = div()
        .w(px(half.0))
        .h(px(half.1))
        .flex_shrink_0()
        .on_focus_changed(cx.listener(|_: &mut Texts, _: &bool, cx| cx.invalidate()))
        .child(ScrollView::new(&v.source_scroll).auto_hide(true).focused(focused).background(p.document_background).child(field));
    let edge = canvas(|g, b| style::frame_rect(g, style::snap(g, b), crate::marks::line(&theme::palette()))).paint_key(33).absolute().inset_0();
    let page = match v.pane.trouble.clone() {
        Some(why) => div().size_full().p(px(m::SPACING)).child(StringView::new(why).dim(true).wrap(true)).into_element(),
        None => pane::body(v, cx),
    };
    let note = div().w_full().h(px(m::CONTROL_HEIGHT)).flex_shrink_0().flex().items_center().child(StringView::new(v.note.clone()).dim(true).cut_words(true));
    let page = div().relative().w_full().flex_1().min_h_0().child(div().size_full().p(px(1.0)).child(page)).child(edge);
    let page = div().w(px(half.0)).flex_1().min_h_0().min_w_0().flex().flex_col().child(page).child(note);
    let both = div().w(px(room.0)).h(px(room.1)).flex_shrink_0().flex();
    let both = if across { both.flex_row().gap(px(m::SPACING)) } else { both.flex_col().gap(px(m::STACK)) };
    both.child(source).children((!alone).then_some(page)).into_element()
}

/// Tab goes from the last field to the text, over its tools.
fn tab(last: bool, cx: &Cx<Texts>) -> impl Fn(&KeyDownEvent, &mut olo_kit::WindowCx) + 'static {
    cx.listener(move |v: &mut Texts, e: &KeyDownEvent, cx| {
        let k = e.keystroke.modifiers;
        if last && e.keystroke.key == "tab" && !(k.shift || k.control || k.alt || k.platform) {
            if v.is_html() {
                v.source.focus(cx)
            } else {
                v.text.update(cx, |t, cx| t.take_keys(cx))
            }
            cx.stop_propagation();
        }
    })
}

/// Keeps one. `then` hears its number.
fn put(kind: Kind, e: Entry, then: impl FnOnce(i64) + Send + 'static) {
    hub().choose(move |own| {
        let n = match kind {
            Kind::Signatures => {
                let sign = begin::signed(&e.doc);
                own.save_signature(&Signature { n: e.n, name: e.name, doc: e.doc, sign })?
            }
            Kind::Templates => own.save_template(&Template { n: e.n, name: e.name, subject: e.subject, doc: e.doc })?,
        };
        then(n);
        Ok(())
    });
    hub().say(Told::Drafts);
}

impl View for Texts {
    type Message = Msg;

    fn message(&mut self, m: Msg, cx: &mut Cx<Self>) {
        match m {
            Msg::Raise => cx.activate_window(),
            // (One was saved from a letter. What is typed here goes first.)
            Msg::Told(Told::Drafts) if self.timer.is_none() => self.read(cx),
            Msg::Told(_) => {}
            Msg::Said(said) => pane::heard(self, said, cx),
            Msg::Sized(size) => pane::sized(self, size, cx),
            Msg::Picture(page, want, address, picture) => {
                if page == self.pane.page() {
                    self.pane.picture(want, picture.clone());
                }
                self.pictures.insert(address, picture);
            }
        }
    }

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        if let Some(email) = command.strip_prefix("from-gmail:") {
            self.adopt(email, cx);
            return true;
        }
        match command {
            "close" => cx.close_window(),
            "html" => self.turn(cx),
            "add" => self.add(cx),
            "remove" => self.remove(cx),
            ABOUT | SHORTCUTS => return olo_kit::app_menu::run(command, cx),
            _ => {
                for f in [&self.name, &self.subject, &self.source] {
                    if !f.read(cx).is_focused() {
                        continue;
                    }
                    return f.update(cx, |f, cx| write::field_command(f, command, cx));
                }
                return self.text.update(cx, |t, cx| t.run(command, cx)).unwrap_or(false);
            }
        }
        true
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let vs = cx.viewport_size();
        let (wide, high) = (f32::from(vs.width), f32::from(vs.height) - olo_kit::menu::BAR_HEIGHT);
        let signs = self.kind == Kind::Signatures;
        let some = self.on.is_some();
        let (low, narrow) = (high < LOW, wide < NARROW);
        let above = narrow && !low;
        let side = list_wide();
        let uses = signs && !self.mine.is_empty();
        let beside = uses && low && wide >= side + BESIDE + 320.0;
        let uses = uses && !low;
        let uses_high = if uses { self.uses_high() + 8.0 + 2.0 * m::STACK } else { 0.0 };
        let fields = if signs { m::CONTROL_HEIGHT + m::STACK } else { 2.0 * (m::CONTROL_HEIGHT + m::STACK) };
        let note = if signs { 0.0 } else { m::CONTROL_HEIGHT + m::STACK };
        let (list_wide, list_high) = if above { (wide - 2.0 * m::WINDOW_INSET, (high * 0.25).floor()) } else { (side, high - 2.0 * m::WINDOW_INSET) };
        let mut room = (wide - 2.0 * m::WINDOW_INSET, high - 2.0 * m::WINDOW_INSET - fields - uses_high - note);
        if above {
            room.1 -= list_high + m::SPACING;
        } else {
            room.0 -= side + m::SPACING;
        }
        if beside {
            room.0 -= BESIDE + m::WINDOW_INSET;
        }
        room.1 = room.1.max(0.0);
        let html = self.is_html();
        self.text.update(cx, |t, cx| t.set_room(if html { (0.0, 0.0) } else { room }, cx));
        let rows: Vec<Element> = self.all.iter().map(|e| self.row(e, list_wide - 4.0, cx)).collect();
        let small = |word: SharedString, id: &'static str, cx: &Cx<Self>| Button::new(word).id(id).on_click(cx.listener(move |v: &mut Texts, _: &ClickEvent, cx| _ = v.command(id, cx)));
        let list = div()
            .w(px(list_wide))
            .h(px(list_high))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(m::STACK))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(ScrollView::new(&self.scroll).auto_hide(true).background(theme::palette().document_background).child(div().w_full().flex().flex_col().children(rows))),
            )
            .child(
                div()
                    .h(px(m::CONTROL_HEIGHT))
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(m::TIGHT))
                    .child(small(w("Add"), "add", cx))
                    .child(small(w("Remove"), "remove", cx).enabled(some)),
            );
        let mut right = div().flex_1().min_w_0().min_h_0().flex().flex_col().gap(px(m::STACK));
        right = if above { right.w_full() } else { right.h_full() };
        if some {
            let name = div().flex_1().min_w_0().capture_key_down(tab(signs, cx)).child(TextControl::new(cx, &self.name));
            let turn = signs.then(|| small(if html { w("Edit as Text") } else { w("Edit as HTML") }, "html", cx));
            right = right.child(div().w_full().flex().flex_row().items_center().gap(px(m::TIGHT)).child(name).children(turn));
            if !signs {
                right = right.child(div().w_full().capture_key_down(tab(true, cx)).child(TextControl::new(cx, &self.subject)));
            }
            right = right.child(if html { html_view(self, room, cx) } else { div().w(px(room.0)).h(px(room.1)).flex_shrink_0().child(&self.text).into_element() });
            if !signs {
                let note = StringView::new(w("Words in [brackets] are blanks. Mailroom asks you to fill them in.")).dim(true).cut(true);
                right = right.child(div().w_full().h(px(m::CONTROL_HEIGHT)).flex_shrink_0().flex().items_center().child(note));
            }
        } else {
            let said = if signs { w("Add a signature to put it under your letters.") } else { w("Add a text that you send more often.") };
            right = right.child(div().flex_1().w_full().flex().items_center().justify_center().child(div().max_w_full().child(StringView::new(said).dim(true).wrap(true))));
        }
        if uses {
            let line = canvas(|g, b| style::hline(g, b.left(), b.right(), b.center().y, crate::marks::line(&theme::palette()))).paint_key(31).w_full().h(px(8.0)).flex_shrink_0();
            right = right.child(line).child(self.uses(cx));
        }
        let beside = beside.then(|| div().w(px(BESIDE)).flex_shrink_0().ml(px(m::WINDOW_INSET - m::SPACING)).child(self.uses(cx)));
        let bar = MenuBar::of(self, cx, |v, cx| {
            let (add, remove) = if v.kind == Kind::Signatures { ("New Signature", "Remove Signature") } else { ("New Template", "Remove Template") };
            let mut file = first_items(Menu::new(w("Mail"))).separator().item(w(add), "add").english(add).key("n");
            if v.kind == Kind::Signatures {
                let theirs: Vec<&str> = v.mine.iter().filter(|a| !a.alias.signature.is_empty()).map(|a| a.alias.who.email.as_str()).collect();
                file = match theirs[..] {
                    [] => file,
                    [one] => file.item(w("New from Gmail’s Signature"), format!("from-gmail:{one}")).english("New from Gmail’s Signature"),
                    _ => file.submenu(theirs.iter().fold(Menu::new(w("New from Gmail’s Signature")), |m, a| m.item(a.to_string(), format!("from-gmail:{a}")))),
                };
                let word = if v.is_html() { "Edit as Text" } else { "Edit as HTML" };
                file = file.item(w(word), "html").english(word).enabled(v.on.is_some());
            }
            let file = file.item(w(remove), "remove").english(remove).enabled(v.on.is_some()).separator().item(w("Close Window"), "close").english("Close Window").key("w");
            let t = v.text.read(cx);
            let field = [&v.name, &v.subject, &v.source].into_iter().find(|f| f.read(cx).is_focused());
            let mut all = vec![file, field.map(|f| write::field_menu(f, cx)).or_else(|| t.edit_menu(cx)).unwrap_or_else(write::no_menu)];
            if v.on.is_some() && !v.is_html() {
                all.push(t.format_menu());
            }
            all
        });
        let parts = div().flex_1().min_h_0().w_full().p(px(m::WINDOW_INSET)).flex().gap(px(m::SPACING));
        let parts = if above { parts.flex_col() } else { parts.flex_row() };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(style::c(theme::palette().panel_background))
            .on_key_down(cx.listener(|_: &mut Texts, e: &KeyDownEvent, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.close_window();
                }
            }))
            .child(bar)
            .child(parts.child(list).child(right).children(beside))
            .into_element()
    }

    fn window_closing(&mut self, cx: &mut Cx<Self>) {
        self.keep(cx);
        OPEN.lock().unwrap()[self.kind as usize] = None;
    }
}

impl Holds for Texts {
    fn pane(&mut self) -> &mut Pane {
        &mut self.pane
    }

    fn pane_ref(&self) -> &Pane {
        &self.pane
    }

    fn said(said: Said) -> Msg {
        Msg::Said(said)
    }

    fn sized(size: Size) -> Msg {
        Msg::Sized(size)
    }

    fn on_page(&mut self, what: OnPage, cx: &mut Cx<Self>) {
        match what {
            // (The person's own, so nothing is held back. One that is asked
            // for again after each change comes once from the internet.)
            OnPage::Wants(want, address) => {
                if let Some(had) = self.pictures.get(&address) {
                    return self.pane.picture(want, had.clone());
                }
                let Some(there) = address.strip_prefix(REMOTE) else { return self.pane.picture(want, None) };
                let (messenger, page) = (cx.messenger(), self.pane.page());
                crate::reader::from_outside(there.to_owned(), move |p| _ = messenger.send(Msg::Picture(page, want, address, p)));
            }
            OnPage::Link(link) if link.starts_with("mailto:") => crate::letter::link(&link),
            OnPage::Link(link) => crate::apps::open_page(&link),
            _ => {}
        }
    }
}
