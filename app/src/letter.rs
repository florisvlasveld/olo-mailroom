//! A letter in a window of its own.

use std::time::Duration;

use mailroom_engine::{clock, post::State};
use olo_kit::{
    Child, ClickEvent, Cx, Element, FocusHandle, InteractiveElement as _, IntoElement as _, KeyDownEvent, Menu, MenuBar, ParentElement as _, Styled as _, View, WindowOptions,
    app_menu::{ABOUT, SHORTCUTS, on_about},
    div, metrics as m, open_window, px, style, theme,
    widgets::{Button, StringView},
};
use serde::{Deserialize, Serialize};

use crate::{
    acts,
    begin::Why,
    hub::{Ear, Told, hub},
    motion, outbox,
    settings::Settings,
    sizes, win,
    words::w,
    write::{Event, Write, open as drafts, people},
};

/// So many seconds after its time a letter may still be leaving. Then its
/// window goes, and what runs without one sees to it.
const LEAVES: i64 = 20;

/// What the window is after an upgrade.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Saved {
    pub letter: i64,
}

pub enum Msg {
    Told(Told),
}

pub struct Letter {
    write: Child<Write>,
    focus: FocusHandle,
    named: String,
    active: bool,
    /// The letter is on its way: its number, and when it goes.
    goes: Option<(i64, i64)>,
    _ear: Ear,
}

/// Opens a letter. One that a window has already comes to the front.
pub fn open(why: Why) {
    let claim = match &why {
        Why::Ours(n) => match drafts::claim(*n) {
            Some(c) => Some(c),
            None => {
                drafts::raise(*n);
                return;
            }
        },
        _ => None,
    };
    let options = WindowOptions::new(w("New Mail"), 690.0, 540.0).min_size(crate::win::LEAST.0, crate::win::LEAST.1).keep_size("letter");
    open_window(options, move |cx| {
        let messenger = cx.messenger();
        let ear = hub().listen(move |t| _ = messenger.send(Msg::Told(t)));
        on_about(cx, crate::forms::about);
        let settings = Settings::shared();
        sizes::set(settings.sizes());
        motion::set(settings.animations);
        let write = cx.new_view(|cx| Write::new(cx, why, false, true, claim));
        cx.subscribe(&write, |v: &mut Letter, e: &Event, cx| match e {
            // (The window with the list counts the seconds at its foot. When
            // it is closed this one does, or nobody could stop the letter.)
            Event::Sent(_) if !win::is_open() && v.write.read(cx).waits => {
                v.goes = v.write.read(cx).n().map(|n| (n, clock::seconds() + i64::from(Settings::shared().undo_send)));
                cx.invalidate();
            }
            Event::Closed | Event::Sent(_) => cx.close_window(),
            Event::Gone => {
                // (What was written before is in the other program's hands.)
                v.write.update(cx, |w, cx| w.gone(cx));
            }
            _ => {}
        });
        Letter { write, focus: FocusHandle::new(), named: String::new(), active: false, goes: None, _ear: ear }
    });
}

/// A new mail to nobody yet.
pub fn new() {
    open(Why::New { to: Vec::new(), cc: Vec::new(), bcc: Vec::new(), subject: String::new(), text: String::new() });
}

/// A new mail as a `mailto:` link, or only an address, asks for it.
pub fn link(link: &str) {
    open(people::link(link));
}

/// A new mail with a text, from the command line.
pub fn with(to: &str, text: &str) {
    let mut why = people::link(to);
    if let Why::New { text: t, .. } = &mut why
        && !text.is_empty()
    {
        *t = text.to_owned();
    }
    open(why);
}

impl Letter {
    fn menus(&self, cx: &Cx<Self>) -> Vec<Menu> {
        let write = self.write.read(cx);
        let file = win::write_items(win::first_items(Menu::new(w("Mail"))).separator()).separator();
        let file = write.send_items(file).separator().item(w("Close Window"), "close").english("Close Window").key("w").item(w("Quit Mailroom"), "quit").english("Quit Mailroom").key("q");
        // (Without the keyboard in the letter ⌘Z is about what was done to
        // mail, such as sending one.)
        let edit = write.edit_menu(cx).unwrap_or_else(|| acts::steps(|h| h.edit_items(Menu::new(w("Edit")))));
        vec![file, edit, write.format_menu(), win::undo_send(Menu::new(w("View")), &Settings::shared())]
    }

    /// In place of the letter: how long it can still come back, and then that
    /// it goes. (When this is the last window, closing it ends the program,
    /// in the middle of sending.)
    fn leaving(&mut self, n: i64, due: i64, cx: &mut Cx<Self>) -> Element {
        let left = due - clock::seconds();
        let state = hub().book().errands.iter().find(|e| e.n == n).map(|e| e.state);
        let after = |wait: Duration, cx: &mut Cx<Self>| _ = cx.after_do(wait, |_: &mut Letter, cx| cx.invalidate());
        let frame = div().size_full().flex().flex_col().items_center().justify_center().gap(px(m::SPACING));
        if left <= 0 {
            match state {
                Some(State::Waiting | State::Going) if left > -LEAVES => after(Duration::from_secs(1), cx),
                // (It couldn't go, and says why.)
                Some(State::Refused | State::Elsewhere) => {
                    _ = cx.after_do(Duration::ZERO, move |v: &mut Letter, cx| {
                        if v.goes.take().is_some() {
                            v.write.update(cx, |w, cx| w.back(n, cx));
                        }
                    })
                }
                _ => _ = cx.after_do(Duration::ZERO, |_: &mut Letter, cx| cx.close_window()),
            }
            return frame.child(StringView::new(say!("Sending “{}”…", outbox::name(&self.named)))).into_element();
        }
        after(Duration::from_secs(1), cx);
        let undo = cx.listener(move |v: &mut Letter, _: &ClickEvent, cx| _ = v.command(&format!("hold:{n}"), cx));
        let now = cx.listener(move |v: &mut Letter, _: &ClickEvent, cx| _ = v.command(&format!("hurry:{n}"), cx));
        frame
            .child(StringView::new(say!("Sending “{}” in {}", outbox::name(&self.named), left)))
            .child(div().flex().flex_row().gap(px(m::SPACING)).child(Button::new(w("Undo")).id("hold").on_click(undo)).child(Button::new(w("Send Now")).id("hurry").on_click(now)))
            .into_element()
    }

    fn key(&mut self, e: &KeyDownEvent, cx: &mut Cx<Self>) -> bool {
        if e.keystroke.key != "escape" {
            return false;
        }
        // (A letter isn't closed by a key that is pressed too easily.)
        self.write.update(cx, |w, cx| w.escape(cx))
    }
}

impl View for Letter {
    type Message = Msg;

    fn message(&mut self, m: Msg, cx: &mut Cx<Self>) {
        match m {
            Msg::Told(Told::Book(_)) => self.write.update(cx, |w, cx| w.look_again(cx)),
            Msg::Told(Told::Drafts) => self.write.update(cx, |w, cx| w.renew(cx)),
            Msg::Told(Told::Settings) => {
                sizes::set(Settings::shared().sizes());
                self.write.update(cx, |_, cx| cx.invalidate());
            }
            Msg::Told(_) => {}
        }
        cx.invalidate();
    }

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        if let Some(did) = self.write.update(cx, |w, cx| w.run(command, cx)) {
            return did;
        }
        let (name, rest) = command.split_once(':').unwrap_or((command, ""));
        match name {
            "close" => cx.close_window(),
            "quit" => olo_kit::quit(),
            "hold" | "hurry" => {
                let now = clock::seconds();
                let Some((n, due)) = self.goes.filter(|g| g.1 > now) else { return false };
                if name == "hurry" {
                    self.goes = Some((n, due.min(now)));
                    outbox::hurry(n);
                    cx.invalidate();
                } else {
                    self.goes = None;
                    outbox::hold(acts::Reply { n, account: String::new(), thread: String::new(), window: true });
                    cx.close_window();
                }
            }
            ABOUT | SHORTCUTS => return olo_kit::app_menu::run(name, cx),
            "undo" | "redo" => return acts::again(if name == "undo" { olo_kit::undo::Purpose::Undo } else { olo_kit::undo::Purpose::Redo }),
            "new-mail" | "new-key" | "signatures" | "templates" => return win::writes(name, rest),
            "undo-send" => return win::set_undo_send(rest),
            _ => return false,
        }
        true
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let title = self.write.read(cx).title();
        if title.as_ref() != self.named {
            self.named = title.to_string();
            cx.set_window_title(&self.named);
        }
        let vs = cx.viewport_size();
        let room = (f32::from(vs.width), f32::from(vs.height) - olo_kit::menu::BAR_HEIGHT);
        self.write.update(cx, |w, cx| w.set_room(room, cx));
        let bar = MenuBar::of(self, cx, |v, cx| v.menus(cx));
        let focus = self.focus.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(style::c(theme::palette().document_background))
            .track_focus(&focus)
            .on_key_down(cx.listener(|v: &mut Letter, e: &KeyDownEvent, cx| {
                if v.key(e, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(bar)
            .child(div().w_full().h(px(room.1)).child(match self.goes {
                Some((n, due)) => self.leaving(n, due, cx),
                None => self.write.element(),
            }))
            .into_element()
    }

    fn window_activated(&mut self, active: bool, _: &mut Cx<Self>) {
        if self.active != active {
            self.active = active;
            hub().front(active);
        }
    }

    fn window_closing(&mut self, cx: &mut Cx<Self>) {
        self.write.update(cx, |w, cx| w.leave(cx));
        if std::mem::take(&mut self.active) {
            hub().front(false);
        }
    }

    fn save_state(&mut self, cx: &mut Cx<Self>) -> Option<String> {
        let n = self.write.update(cx, |w, cx| w.keep_now(cx))?;
        serde_json::to_string(&Saved { letter: n }).ok()
    }
}

/// Opens the letters that an upgrade closed.
pub fn restore(windows: &[String]) {
    for s in windows.iter().filter_map(|w| serde_json::from_str::<Saved>(w).ok()) {
        open(Why::Ours(s.letter));
    }
}
