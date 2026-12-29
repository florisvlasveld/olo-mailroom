//! A conversation in a window of its own.

use std::sync::Arc;

use jiff::Zoned;
use mailroom_engine::{clock, model::flag};
use olo_kit::{
    ClickEvent, Cx, Element, FocusHandle, InteractiveElement as _, IntoElement as _, KeyDownEvent, Menu, MenuBar, ParentElement as _, Pixels, Point, Styled as _, View, WindowOptions,
    app_menu::{ABOUT, SHORTCUTS, on_about},
    canvas, div, metrics as m, open_window, px, style, theme,
    undo::Purpose,
};
use serde::{Deserialize, Serialize};

use crate::{
    acts::{self, Act},
    at::{At, spaced},
    hub::{Book, Ear, Told, hub},
    lay::Id,
    marks::{self, Mark},
    motion,
    pane::{Holds, OnPage, Pane, Size},
    reader::{self, Reader, Shows},
    room::Said,
    settings::Settings,
    sizes,
    view::{HEADER, tool},
    win::{self, About, alt, menu_of},
    words::w,
};

/// What the window is after an upgrade.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Saved {
    pub alone: (String, i64),
    pub at: String,
}

pub enum Msg {
    Told(Told),
    Reader(reader::Msg),
    Command(String),
}

pub struct Alone {
    id: Id,
    /// The list that it was opened from: that decides what Move takes it
    /// out of.
    at: At,
    book: Arc<Book>,
    settings: Settings,
    now: Zoned,
    focus: FocusHandle,
    active: bool,
    reader: Reader,
    /// The title shows the subject.
    named: String,
    _ear: Ear,
}

pub fn open(id: Id, at: At) {
    let options = WindowOptions::new(w("Mail"), 780.0, 720.0).min_size(crate::win::LEAST.0, crate::win::LEAST.1).keep_size("mail");
    open_window(options, move |cx| {
        let messenger = cx.messenger();
        let ear = hub().listen(move |t| _ = messenger.send(Msg::Told(t)));
        let focus = FocusHandle::new();
        focus.focus(cx);
        on_about(cx, crate::forms::about);
        let settings = Settings::shared();
        sizes::set(settings.sizes());
        motion::set(settings.animations);
        let mut v = Alone { id: id.clone(), at, book: hub().book(), settings, now: clock::now(), focus, active: false, reader: Reader::new(), named: String::new(), _ear: ear };
        if v.book.loaded {
            reader::show(&mut v, Some(id), cx);
        }
        v
    });
}

impl Alone {
    fn run(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        if let Some(did) = reader::command(self, command, cx) {
            return did;
        }
        let on = self.reader.on();
        if let Some(act) = Act::read(command) {
            let Some(on) = on.filter(|o| self.may() && acts::takes(&act, o, &self.book)) else { return false };
            let leaves = act.leaves(&At::default()) && act != Act::ToInbox;
            acts::act(&act, vec![on], &self.at, &self.book.clone(), |_| {});
            // (It is dealt with: the window goes too.)
            if leaves {
                cx.close_window();
            }
            return true;
        }
        let (name, rest) = command.split_once(':').unwrap_or((command, ""));
        match name {
            "toggle-star" => {
                let on = !on.is_some_and(|o| o.is(flag::STARRED));
                self.run(if on { "star" } else { "unstar" }, cx)
            }
            "toggle-priority" => {
                let on = self.reader.conv.as_ref().is_some_and(|c| !c.is_first(&self.book));
                self.command(if on { "priority-mail" } else { "priority-mail:no" }, cx)
            }
            "toggle-read" => {
                let read = on.is_some_and(|o| o.is(flag::UNREAD));
                self.run(if read { "read" } else { "unread" }, cx)
            }
            // (It is for this mail, whatever becomes of the window meanwhile.)
            "add-new-label" | "move-to-new" => {
                let Some(on) = on.filter(|_| self.may()) else { return false };
                let (moves, at, doer) = (name == "move-to-new", self.at.clone(), cx.doer());
                let then = move |id: &str| {
                    let act = if moves { Act::Move(id.to_owned()) } else { Act::Label(id.to_owned(), true) };
                    acts::act(&act, vec![on], &at, &hub().book(), |_| {});
                    if moves {
                        doer.run(|_: &mut Alone, cx| cx.close_window());
                    }
                };
                crate::labels::new(self.id.account.to_string(), None, Some(Box::new(then)));
                true
            }
            "undo" | "redo" => acts::again(if name == "undo" { Purpose::Undo } else { Purpose::Redo }),
            "open-link" => {
                crate::apps::open_page(rest);
                true
            }
            "copy-text" => {
                olo_kit::clipboard::write(olo_kit::ClipboardItem::new_string(rest.to_owned()));
                true
            }
            "new-mail" | "new-key" | "signatures" | "templates" => win::writes(name, rest),
            "hold" | "hurry" => crate::outbox::command(&self.book.errands, name, rest),
            ABOUT | SHORTCUTS => olo_kit::app_menu::run(name, cx),
            "keys" => {
                crate::forms::keys();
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
            "group" | "priority-sender" | "priority-mail" | "pictures-sender" | "notify-sender" => {
                let Some(c) = &self.reader.conv else { return false };
                let who = reader::sender(c).map(|a| a.email).into_iter().collect();
                win::choose(&self.book, name, rest, who, vec![(self.id.account.to_string(), c.thread.clone())])
            }
            // (Where to go is for the window with the list.)
            "go" => win::show(command),
            _ => false,
        }
    }

    /// The labels of its account, to put on it or to move it to.
    fn labels(&self, moves: bool) -> Menu {
        let there = self.reader.conv.as_ref().map(|c| c.places.clone()).unwrap_or_default();
        let mut menu = Menu::new(if moves { w("Move To") } else { w("Label") });
        for (n, l) in acts::labels(&self.book, &self.id.account) {
            let on = there.contains(&n);
            let command = if moves { format!("move-to:{}", l.id) } else { format!("{}:{}", if on { "remove-label" } else { "add-label" }, l.id) };
            menu = menu.item(spaced(&l.name), command).checked(on && !moves);
        }
        if menu.items.is_empty() {
            menu = menu.item(w("No labels in this account"), "").enabled(false);
        }
        menu.separator().item(w("New Label…"), if moves { "move-to-new" } else { "add-new-label" }).english("New Label…").enabled(self.may())
    }

    fn message_menu(&self, cx: &olo_kit::WindowCx) -> Menu {
        let on: Vec<_> = self.reader.on().into_iter().collect();
        let may = !on.is_empty() && self.may();
        let (some, one) = (!on.is_empty(), !on.is_empty());
        let conv = self.reader.conv.as_ref();
        let priority = conv.is_some_and(|c| c.is_first(&self.book));
        let chosen = conv.and_then(|c| reader::sender(c)).map(|a| self.book.choices.senders.get(&a.email).cloned().unwrap_or_default());
        let mut menu = {
            let muted = conv.is_some_and(|c| c.muted);
            let about = About { one: self.one(), muted, priority, chosen: chosen.as_ref(), keys: self.settings.single(), gmail: self.book.any_google() };
            menu_of(Menu::new(w("Message")), &on, &self.at, about, may, some, one, self.reader.in_inbox(&self.book))
        };
        // (It has its window already, and its labels in a menu.)
        menu.items.drain(..2);
        let mut all = reader::answer_items(self, Menu::new(w("Message")), may && one, cx);
        all.items.append(&mut menu.items);
        all
    }

    fn menus(&self, cx: &Cx<Self>) -> Vec<Menu> {
        let shows = self.reader.conv.is_some();
        let file = win::write_items(win::first_items(Menu::new(w("Mail"))).separator())
            .separator()
            .item(w("Close Window"), "close")
            .english("Close Window")
            .key("w")
            .item(w("Quit Mailroom"), "quit")
            .english("Quit Mailroom")
            .key("q");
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
            .item(w("Select All"), "select-all")
            .english("Select All")
            .key("a")
            .enabled(shows)
            .separator()
            .item(w("Find in This Mail…"), "find-in-mail")
            .english("Find in This Mail…")
            .key("f")
            .enabled(shows);
        let look = Menu::new(w("View"))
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
        let look = reader::fold_items(self, look).item(w("Darken This Mail"), "night").english("Darken This Mail").checked(self.reader.night).enabled(shows);
        let mut all = vec![file, edit, self.message_menu(cx), look];
        reader::answer_menus(self, &mut all, cx);
        all
    }

    fn key(&mut self, e: &KeyDownEvent, cx: &mut Cx<Self>) -> bool {
        let (key, k) = (e.keystroke.key.as_str(), e.keystroke.modifiers);
        if key == "escape" {
            if !reader::stop_finding(self, cx) && !reader::escape(self, cx) {
                cx.close_window();
            }
            return true;
        }
        if reader::hears(self, e, cx) {
            return true;
        }
        if reader::finding(self, cx) || reader::writing(self, cx) || k.control || k.alt || k.platform {
            return false;
        }
        if key == "space" {
            self.reader.pane.leaf(!k.shift);
            return true;
        }
        if key == "enter"
            && let Some(file) = self.reader.pane.chosen().map(str::to_owned)
        {
            return self.command(&file, cx);
        }
        let Some(command) = self.settings.single().and_then(|k| k.command(e.keystroke.key_char.as_deref().unwrap_or(key))) else { return false };
        let command = match command {
            "back" => "close",
            // (What the list has, and this window doesn't.)
            "next" | "previous" | "open" | "select" | "done-next" | "done-previous" | "label" | "move" | "find" | "sidebar" => return false,
            c => c,
        };
        self.command(command, cx)
    }

    fn does(cx: &Cx<Self>, command: &'static str) -> impl Fn(&ClickEvent, &mut olo_kit::WindowCx) + 'static {
        cx.msg_with(move |_: &ClickEvent| Msg::Command(command.into()))
    }

    fn header(&mut self, cx: &mut Cx<Self>) -> Element {
        let on = self.reader.on();
        let may = on.is_some() && self.may();
        let starred = on.as_ref().is_some_and(|o| o.is(flag::STARRED));
        // (A draft by itself has none of what sorts mail.)
        let mail = !on.as_ref().is_some_and(|o| o.is(flag::UNSENT));
        let ground = canvas(|g, b| {
            let p = theme::palette();
            style::fill_rect(g, style::snap(g, b), style::c(p.panel_background));
            style::hline_above(g, b.left(), b.right(), b.bottom(), marks::line(&p));
        })
        .paint_key(1)
        .absolute()
        .inset_0();
        let labels = |moves: bool| {
            cx.listener(move |v: &mut Alone, e: &ClickEvent, cx| {
                let menu = v.labels(moves);
                v.menu_at(menu, e.position(), cx);
            })
        };
        let snooze = cx.listener(|v: &mut Alone, e: &ClickEvent, cx| _ = crate::more::snooze(v, Some(e.position()), cx));
        let more = cx.listener(|v: &mut Alone, e: &ClickEvent, cx| {
            let menu = v.menu(cx);
            v.menu_at(menu, e.position(), cx);
        });
        let star = if starred { (w("Remove Star"), Mark::Starred) } else { (w("Star"), Mark::Star) };
        div()
            .relative()
            .w_full()
            .h(px(HEADER))
            .flex_shrink_0()
            .px(px(14.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(m::TIGHT))
            .child(ground)
            .children(mail.then(|| crate::view::signed("done", w("Done"), Mark::Tick, false, Self::does(cx, "done")).enabled(may && self.reader.in_inbox(&self.book))))
            .children(mail.then(|| tool("star", star.0, star.1, Self::does(cx, "toggle-star")).enabled(may)))
            .children(mail.then(|| tool("set-aside", w("Set Aside"), Mark::Aside, Self::does(cx, "set-aside")).enabled(may)))
            .children(mail.then(|| tool("snooze", w("Snooze"), Mark::Clock, snooze).enabled(may)))
            .children(mail.then(|| tool("label", w("Label…"), Mark::Tag, labels(false)).enabled(may)))
            .children(crate::apps::has("tickbox").then(|| tool("task", w("Make a Task…"), Mark::Task, Self::does(cx, "task"))))
            .child(tool("trash", w("Delete"), Mark::Trash, Self::does(cx, "trash")).enabled(may))
            .child(tool("more", w("More"), Mark::More, more))
            .into_element()
    }
}

impl Holds for Alone {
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
}

impl Shows for Alone {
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
        self.active
    }

    fn now(&self) -> Zoned {
        self.now.clone()
    }

    fn does(&mut self, command: &str, cx: &mut Cx<Self>) {
        self.command(command, cx);
    }

    fn menu(&self, cx: &olo_kit::WindowCx) -> Menu {
        win::short(self.message_menu(cx))
    }

    fn list_at(&self) -> At {
        self.at.clone()
    }

    fn went(&mut self, done: bool, cx: &mut Cx<Self>) {
        // (It is dealt with: the window goes too.)
        if done {
            cx.close_window();
        }
    }

    fn take_keys(&mut self, cx: &mut Cx<Self>) {
        self.focus.focus(cx);
    }

    fn menu_at(&mut self, menu: Menu, at: Point<Pixels>, cx: &mut Cx<Self>) {
        let to = cx.messenger();
        olo_kit::menu::context_menu(cx, menu, at, move |command, _| _ = to.send(Msg::Command(command.to_owned())));
    }
}

impl View for Alone {
    type Message = Msg;

    fn message(&mut self, m: Msg, cx: &mut Cx<Self>) {
        match m {
            Msg::Reader(m) => {
                reader::message(self, m, cx);
                if let Some(c) = &self.reader.conv {
                    let title = reader::title_of(c);
                    if title != self.named {
                        self.named = title.to_string();
                        cx.set_window_title(&self.named);
                    }
                }
                return;
            }
            Msg::Command(c) => _ = self.command(&c, cx),
            Msg::Told(Told::Book(b)) => {
                reader::told(self, &Told::Book(b.clone()), cx);
                let was = std::mem::replace(&mut self.book, b);
                self.now = clock::now();
                let of = |b: &Book| b.account(&self.id.account).map(|a| (a.version, a.places.clone()));
                if self.reader.id.is_none() {
                    reader::show(self, Some(self.id.clone()), cx);
                } else if of(&was) != of(&self.book) || was.errands != self.book.errands || was.choices != self.book.choices {
                    reader::read(self, cx);
                }
            }
            Msg::Told(Told::Settings) => {
                let was = std::mem::replace(&mut self.settings, Settings::shared());
                reader::renew(self, was.pictures != self.settings.pictures);
                reader::told(self, &Told::Settings, cx);
            }
            Msg::Told(t) => reader::told(self, &t, cx),
        }
        cx.invalidate();
    }

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        // (From the menu, where the pointer is not on a button.)
        let command = match command {
            "label" | "move" => {
                let menu = self.labels(command == "move");
                self.menu_at(menu, olo_kit::point(px(60.0), px(HEADER + olo_kit::menu::BAR_HEIGHT)), cx);
                return true;
            }
            c => c.to_owned(),
        };
        let did = self.run(&command, cx);
        cx.invalidate();
        did
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let p = theme::palette();
        let head = self.header(cx);
        let mail = reader::view(self, cx);
        let bar = MenuBar::of(self, cx, |v, cx| v.menus(cx));
        let focus = self.focus.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(style::c(crate::pane::ground(&p)))
            .track_focus(&focus)
            .on_key_down(cx.listener(|v: &mut Alone, e: &KeyDownEvent, cx| {
                if v.key(e, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(bar)
            .child(head)
            .child(div().flex_1().min_h_0().w_full().child(mail))
            .into_element()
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
            // (And again when what had it goes: see `win.rs`.)
            self.focus.focus_if_none(cx);
            reader::seen_later(self, cx);
            reader::look_at_day(self, cx);
        }
    }

    fn window_closing(&mut self, cx: &mut Cx<Self>) {
        reader::lay_aside(self, cx);
        if std::mem::take(&mut self.active) {
            hub().front(false);
        }
    }

    fn save_state(&mut self, cx: &mut Cx<Self>) -> Option<String> {
        reader::lay_aside(self, cx);
        serde_json::to_string(&Saved { alone: (self.id.account.to_string(), self.id.thread), at: self.at.word() }).ok()
    }
}

/// Opens the windows of this kind that an upgrade closed.
pub fn restore(windows: &[String]) {
    for s in windows.iter().filter_map(|w| serde_json::from_str::<Saved>(w).ok()) {
        open(Id { account: s.alone.0.into(), thread: s.alone.1 }, At::read(&s.at).unwrap_or_default());
    }
}
