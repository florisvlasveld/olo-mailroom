//! The windows Signatures and Templates: a list of texts that go into
//! letters, and the one that is chosen, to write in.

use std::{collections::HashMap, time::Duration};

use mailroom_engine::own::{Signature, Template};
use olo_kit::{
    Child, ClickEvent, Cx, Element, InteractiveElement as _, IntoElement as _, KeyDownEvent, Menu, MenuBar, ParentElement as _, ScrollHandle, SharedString, Styled as _, TimerId, View, WindowOptions,
    app_menu::{ABOUT, SHORTCUTS, on_about},
    canvas, div, metrics as m, open_window, px, style, theme,
    widgets::{Button, ControlState, MenuField, ScrollView, StringView, TextControl, TextField, TextFieldEvent, control, text_field},
};
use olo_sync::Mutex;

use crate::{
    begin::{self, Mine, THEIRS},
    hub::{Ear, Told, hub},
    rich::Doc,
    win::{LEAST, first_items},
    words::w,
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
}

pub enum Msg {
    Told(Told),
    Raise,
}

struct Texts {
    kind: Kind,
    all: Vec<Entry>,
    on: Option<i64>,
    name: Child<TextField>,
    subject: Child<TextField>,
    text: Child<Write>,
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
        let mut v =
            Texts { kind, all: Vec::new(), on: None, name, subject, text, mine: Vec::new(), usual: HashMap::new(), timer: None, scroll: ScrollHandle::new(), below: ScrollHandle::new(), _ear: ear };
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
                v.all = match v.kind {
                    Kind::Signatures => signatures.into_iter().map(|s| Entry { n: s.n, name: s.name, subject: String::new(), doc: s.doc }).collect(),
                    Kind::Templates => templates.into_iter().map(|t| Entry { n: t.n, name: t.name, subject: t.subject, doc: t.doc }).collect(),
                };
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
        self.name.update(cx, |f, cx| f.set_text(&e.name, cx));
        self.subject.update(cx, |f, cx| f.set_text(&e.subject, cx));
        self.text.update(cx, |t, cx| t.set_text(Doc::read(&e.doc), cx));
        cx.invalidate();
    }

    /// Something was typed: it is kept a moment later.
    fn wrote(&mut self, cx: &mut Cx<Self>) {
        let Some(n) = self.on else { return };
        let (name, subject, doc) = (self.name.read(cx).text().trim().to_owned(), self.subject.read(cx).text().trim().to_owned(), self.text.read(cx).doc().keep());
        let Some(e) = self.all.iter_mut().find(|e| e.n == n) else { return };
        if (&e.name, &e.subject, &e.doc) == (&name, &subject, &doc) {
            return;
        }
        (e.name, e.subject, e.doc) = (name, subject, doc);
        if let Some(t) = self.timer.take() {
            cx.cancel(t);
        }
        self.timer = Some(cx.after_do(Duration::from_millis(500), |v: &mut Texts, cx| v.keep(cx)));
        cx.invalidate();
    }

    fn keep(&mut self, cx: &mut Cx<Self>) {
        let Some(t) = self.timer.take() else { return };
        cx.cancel(t);
        let Some(e) = self.on.and_then(|n| self.all.iter().find(|e| e.n == n)).cloned() else { return };
        put(self.kind, e, |_| {});
    }

    fn add(&mut self, cx: &mut Cx<Self>) {
        self.keep(cx);
        let doer = cx.doer();
        let name = if self.kind == Kind::Signatures { w("New Signature") } else { w("New Template") };
        let e = Entry { name: name.into(), ..Entry::default() };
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

/// Tab goes from the last field to the text, over its tools.
fn tab(last: bool, cx: &Cx<Texts>) -> impl Fn(&KeyDownEvent, &mut olo_kit::WindowCx) + 'static {
    cx.listener(move |v: &mut Texts, e: &KeyDownEvent, cx| {
        let k = e.keystroke.modifiers;
        if last && e.keystroke.key == "tab" && !(k.shift || k.control || k.alt || k.platform) {
            v.text.update(cx, |t, cx| t.take_keys(cx));
            cx.stop_propagation();
        }
    })
}

/// Keeps one. `then` hears its number.
fn put(kind: Kind, e: Entry, then: impl FnOnce(i64) + Send + 'static) {
    hub().choose(move |own| {
        let n = match kind {
            Kind::Signatures => {
                let sign = begin::piece(&Doc::read(&e.doc));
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
        }
    }

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        match command {
            "close" => cx.close_window(),
            "add" => self.add(cx),
            "remove" => self.remove(cx),
            ABOUT | SHORTCUTS => return olo_kit::app_menu::run(command, cx),
            _ => {
                for f in [&self.name, &self.subject] {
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
        self.text.update(cx, |t, cx| t.set_room(room, cx));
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
            right = right.child(div().w_full().capture_key_down(tab(signs, cx)).child(TextControl::new(cx, &self.name)));
            if !signs {
                right = right.child(div().w_full().capture_key_down(tab(true, cx)).child(TextControl::new(cx, &self.subject)));
            }
            right = right.child(div().w(px(room.0)).h(px(room.1)).flex_shrink_0().child(&self.text));
            if !signs {
                let note = StringView::new(w("Words in [brackets] are blanks. Mailroom asks you to fill them in.")).dim(true).cut(true);
                right = right.child(div().w_full().h(px(m::CONTROL_HEIGHT)).flex_shrink_0().flex().items_center().child(note));
            }
        } else {
            let said = if signs { w("Add a signature to put it under your letters.") } else { w("Add a text that you send more often.") };
            right = right.child(div().flex_1().w_full().flex().items_center().justify_center().child(StringView::new(said).dim(true)));
        }
        if uses {
            let line = canvas(|g, b| style::hline(g, b.left(), b.right(), b.center().y, crate::marks::line(&theme::palette()))).paint_key(31).w_full().h(px(8.0)).flex_shrink_0();
            right = right.child(line).child(self.uses(cx));
        }
        let beside = beside.then(|| div().w(px(BESIDE)).flex_shrink_0().ml(px(m::WINDOW_INSET - m::SPACING)).child(self.uses(cx)));
        let bar = MenuBar::of(self, cx, |v, cx| {
            let (add, remove) = if v.kind == Kind::Signatures { ("New Signature", "Remove Signature") } else { ("New Template", "Remove Template") };
            let file = first_items(Menu::new(w("Mail")))
                .separator()
                .item(w(add), "add")
                .english(add)
                .key("n")
                .item(w(remove), "remove")
                .english(remove)
                .enabled(v.on.is_some())
                .separator()
                .item(w("Close Window"), "close")
                .english("Close Window")
                .key("w");
            let t = v.text.read(cx);
            let field = [&v.name, &v.subject].into_iter().find(|f| f.read(cx).is_focused());
            let mut all = vec![file, field.map(|f| write::field_menu(f, cx)).or_else(|| t.edit_menu(cx)).unwrap_or_else(write::no_menu)];
            if v.on.is_some() {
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
