//! Gmail's own filters: the window that lists them, the one to write one
//! in, and the step before the first change, where Mailroom explains the
//! permission that Google wants for it.
//!
//! Nothing of them is kept here. What shows is what Gmail said a moment ago.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use mailroom_engine::{
    Fault, Provider as _, Role,
    account::Kind,
    filter::{Filter, When},
    provider::Mark,
    store::Places,
};
use mailroom_gmail::{
    Gmail,
    consent::{self, No},
};
use olo_kit::{
    Child, ClickEvent, Cx, Element, InteractiveElement as _, IntoElement as _, KeyDownEvent, Menu, MenuBar, ParentElement as _, ScrollHandle, SharedString, Styled as _, View, WindowOptions,
    app_menu::{ABOUT, SHORTCUTS, on_about},
    div, metrics as m, open_window, px, style, theme,
    widgets::{Button, CheckBox, ControlState, MenuField, ScrollView, StringView, TextControl, TextField, TextFieldEvent, button_width, control, divider_for, open_alert, open_app_alert, text_field},
};
use olo_sync::Mutex;

use crate::{
    acts::{self, About},
    apps, at, forms,
    hub::{Acc, Book, Ear, Told, hub},
    more,
    reader::Shows,
    view::no_keyring,
    win::{LEAST, first_items},
    words::{self, w},
    write,
};

/// Asks Gmail something on a thread of its own.
fn away<T: Send + 'static>(address: &str, f: impl FnOnce(&Gmail) -> T + Send + 'static, then: impl FnOnce(T) + Send + 'static) {
    let Some(api) = hub().gmail(address) else { return };
    let started = std::thread::Builder::new().name("mailroom-filters".into()).spawn(move || then(f(&api)));
    if let Err(e) = started {
        tracing::warn!("no thread for the filters: {e}");
    }
}

/// The accounts that have filters.
pub fn has(book: &Book) -> impl Iterator<Item = &Arc<Acc>> {
    book.ready().filter(|a| a.is_google())
}

/// The ID of an account's place of one kind.
fn place(places: &Places, role: Role) -> Option<String> {
    places.all.iter().find(|p| p.1.role == role).map(|p| p.1.id.clone())
}

/// Why something didn't go.
fn why(address: &str, fault: &Fault) -> String {
    match fault {
        Fault::NotAllowed => {
            // (It was taken back at Google. What is left of it here is worth
            // nothing, and the next try asks again.)
            consent::forget(address);
            w("Google doesn’t give this permission any more. Try again to ask for it.").into()
        }
        Fault::SignIn => w("Google doesn’t accept this account’s sign-in any more. You can sign in again in Preferences, under Integrations.").into(),
        f if f.is_ours() => no_keyring(*f == Fault::Locked).into(),
        Fault::Off(_) => w("The Gmail API is off for this account.").into(),
        Fault::Guarded(_) => w("Mailroom is read-only now.").into(),
        Fault::Refused(_, said) if !said.is_empty() => say!("Gmail’s answer: {}", said),
        Fault::Refused(..) => w("Gmail refused it and didn’t say why.").into(),
        Fault::Wait(_) => w("Gmail wants a pause. Try again in a minute.").into(),
        _ => w("Gmail can’t be reached now.").into(),
    }
}

// ---- In plain words ----

/// Which mail a filter is about.
fn which(f: &When) -> String {
    let mut out: Vec<String> = Vec::new();
    for (text, said) in [(&f.from, "From {}"), (&f.to, "To {}"), (&f.subject, "Subject: {}"), (&f.has, "Has: {}"), (&f.hasnt, "Doesn’t have: {}")] {
        if !text.is_empty() {
            out.push(words::fill(w(said), &[text]));
        }
    }
    if f.file {
        out.push(w("Has a file").into());
    }
    out.extend(sizes(f));
    if out.is_empty() { w("All mail").into() } else { out.join(", ") }
}

fn sizes(f: &When) -> Option<String> {
    f.size.map(|(larger, n)| if larger { say!("Larger than {}", words::size(n)) } else { say!("Smaller than {}", words::size(n)) })
}

/// What it does with that.
fn does(f: &Filter, places: &Places) -> String {
    let find = |id: &String| places.all.iter().find(|p| p.1.id == *id).map(|p| &p.1);
    let name = |id: &String| at::spaced(find(id).map_or(id, |p| &p.name));
    let role = |id: &String| find(id).map_or(Role::Other, |p| p.role);
    let mut out: Vec<String> = Vec::new();
    for id in &f.does.add {
        out.push(match (role(id), id.as_str()) {
            (Role::Trash, _) => w("Delete it").into(),
            (_, "IMPORTANT") => w("Mark as important").into(),
            _ => say!("Label {}", name(id)),
        });
    }
    for id in &f.does.remove {
        out.push(match (role(id), id.as_str()) {
            (Role::Inbox, _) => w("Skip the inbox").into(),
            (Role::Spam, _) => w("Never send to Spam").into(),
            (_, "IMPORTANT") => w("Never mark as important").into(),
            _ => say!("Remove label {}", name(id)),
        });
    }
    out.extend(f.does.unread.map(|on| if on { w("Mark as unread") } else { w("Mark as read") }.to_string()));
    out.extend(f.does.starred.map(|on| if on { w("Star it") } else { w("Remove the star") }.to_string()));
    if !f.forward.is_empty() {
        out.push(say!("Send a copy to {}", f.forward));
    }
    out.join(", ")
}

// ---- The permission ----

/// Goes on with `then` once the person has given the permission for this
/// account. Without it a window explains it first. When they don't give it,
/// nothing more happens.
pub fn allowed<V: View>(address: &str, cx: &mut Cx<V>, then: impl FnOnce(&mut V, &mut Cx<V>) + Send + 'static) {
    let (address, doer) = (address.to_owned(), cx.doer());
    // (The keyring may take a moment.)
    let started = std::thread::Builder::new().name("mailroom-filters".into()).spawn(move || {
        let goes_on = move || _ = doer.run(then);
        if consent::given(&address) { goes_on() } else { permission(address, Box::new(goes_on)) }
    });
    if let Err(e) = started {
        tracing::warn!("no thread to look for a permission: {e}");
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Step {
    Before,
    Waiting,
    Wrong(String),
}

struct Permission {
    address: String,
    step: Step,
    /// Ends the wait for an answer.
    stop: Arc<AtomicBool>,
    page: Option<String>,
    then: Option<Box<dyn FnOnce() + Send>>,
}

fn permission(address: String, then: Box<dyn FnOnce() + Send>) {
    let options = WindowOptions { fixed: true, ..WindowOptions::new(w("Permission for Filters"), 420.0, 60.0).dialog() };
    open_window(options.child(), move |_| Permission { address, step: Step::Before, stop: Arc::default(), page: None, then: Some(then) });
}

impl Permission {
    fn begin(&mut self, cx: &mut Cx<Self>) {
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Arc::default();
        (self.step, self.page) = (Step::Waiting, None);
        let (address, stop, doer) = (self.address.clone(), self.stop.clone(), cx.doer());
        let started = std::thread::Builder::new().name("mailroom-permission".into()).spawn(move || {
            let shows = doer.clone();
            let done = consent::ask(&address, &stop, move |page| {
                let page = page.to_owned();
                apps::open_page(&page);
                shows.run(move |v: &mut Permission, _| v.page = Some(page));
            });
            doer.run(move |v: &mut Permission, cx| v.answered(done, &stop, cx));
        });
        if let Err(e) = started {
            self.step = Step::Wrong(e.to_string());
        }
        cx.invalidate();
    }

    fn answered(&mut self, done: Result<(), No>, of: &Arc<AtomicBool>, cx: &mut Cx<Self>) {
        // (Another try has begun since.)
        if !Arc::ptr_eq(of, &self.stop) {
            return;
        }
        self.step = Step::Wrong(match done {
            Ok(()) => {
                hub().say(Told::Filters);
                if let Some(then) = self.then.take() {
                    then();
                }
                return cx.close_window();
            }
            Err(No::Stopped) => {
                self.step = Step::Before;
                return cx.invalidate();
            }
            Err(No::Refused) => w("Google says that you didn’t give this permission. Nothing was changed.").into(),
            Err(No::Other(who)) => say!("You gave it for {}. Mailroom needs it for {}, so it kept nothing.", who, self.address),
            Err(No::SignIn) => w("Olo has no sign-in for this account. You can sign in again in Preferences, under Integrations.").into(),
            Err(No::Unreachable) => w("Google can’t be reached now.").into(),
            Err(No::Failed(e)) => say!("It didn’t work: {}", e),
        });
        cx.activate_window();
        cx.invalidate();
    }
}

impl View for Permission {
    type Message = ();

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        match command {
            "close" => cx.close_window(),
            "ask" if self.step != Step::Waiting => self.begin(cx),
            "ask" => match &self.page {
                Some(p) => apps::open_page(p),
                None => return false,
            },
            _ => return false,
        }
        true
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let waits = self.step == Step::Waiting;
        let verb = if waits { w("Open It Again") } else { w("Open Google’s Page") };
        let least = button_width(&w("Cancel"), false);
        let buttons = div()
            .mt(px(m::TIGHT))
            .flex()
            .justify_end()
            .gap(px(m::SPACING))
            .child(Button::new(w("Cancel")).id("cancel").min_width(least).on_click(cx.listener(|_: &mut Permission, _: &ClickEvent, cx| cx.close_window())))
            .child(Button::new(verb).id("ask").default(!waits).enabled(!waits || self.page.is_some()).on_click(cx.listener(|v: &mut Permission, _: &ClickEvent, cx| _ = v.command("ask", cx))));
        let said = |text: SharedString| StringView::new(text).wrap(true);
        let now = match &self.step {
            Step::Before => said(w("Google may say that it hasn’t checked the app. That is the one you made for Olo yourself.")).dim(true),
            Step::Waiting => said(w("Mailroom waits for your answer on Google’s page…")).bold(true),
            Step::Wrong(e) => said(e.clone().into()).bold(true),
        };
        forms::form(cx)
            .child(said(say!("To change filters, Gmail wants a permission that Olo’s sign-in doesn’t have. Google asks you for it on a page of its own, for {}.", self.address).into()))
            .child(said(w("Mailroom uses it for filters and nothing else, and keeps it in your keyring. Forget Permission, in the window Filters, takes it off this computer again.")))
            .child(now)
            .child(buttons)
            .into_element()
    }

    fn window_closing(&mut self, _: &mut Cx<Self>) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

// ---- The list ----

pub enum Msg {
    Told(Told),
    Raise,
}

struct Filters {
    account: String,
    book: Arc<Book>,
    /// None: Gmail hasn't answered yet.
    all: Option<Result<Vec<Filter>, String>>,
    /// Whether the permission is here for this account.
    given: bool,
    on: Option<String>,
    busy: bool,
    /// Which question the answer has to be to.
    asked: u64,
    scroll: ScrollHandle,
    _ear: Ear,
}

type Raise = Box<dyn Fn() -> bool + Send>;

static OPEN: Mutex<Option<Raise>> = Mutex::new(None);

/// A row has two lines.
const ROW: f32 = 42.0;

pub fn open() -> bool {
    if OPEN.lock().unwrap().as_ref().is_some_and(|raise| raise()) {
        return true;
    }
    let book = hub().book();
    let Some(account) = has(&book).next().map(|a| a.key.clone()) else { return false };
    open_window(WindowOptions::new(w("Filters"), 620.0, 400.0).min_size(LEAST.0, LEAST.1).keep_size("filters"), move |cx| {
        let raise = cx.messenger();
        *OPEN.lock().unwrap() = Some(Box::new(move || raise.send(Msg::Raise)));
        let messenger = cx.messenger();
        let ear = hub().listen(move |t| _ = messenger.send(Msg::Told(t)));
        on_about(cx, forms::about);
        let mut v = Filters { account, book, all: None, given: false, on: None, busy: false, asked: 0, scroll: ScrollHandle::new(), _ear: ear };
        v.look(cx);
        v
    });
    true
}

impl Filters {
    /// Asks Gmail what there is.
    fn look(&mut self, cx: &mut Cx<Self>) {
        self.asked += 1;
        let (of, address, doer) = (self.asked, self.account.clone(), cx.doer());
        away(
            &self.account,
            move |api| (api.filters().map_err(|e| why(&address, &e)), consent::given(&address)),
            move |(all, given)| {
                doer.run(move |v: &mut Filters, cx| {
                    if v.asked != of {
                        return;
                    }
                    if v.on.as_ref().is_none_or(|on| all.as_ref().is_ok_and(|a| !a.iter().any(|f| f.id == *on))) {
                        v.on = all.as_ref().ok().and_then(|a| a.first()).map(|f| f.id.clone());
                    }
                    (v.all, v.given) = (Some(all), given);
                    cx.invalidate();
                });
            },
        );
        cx.invalidate();
    }

    fn turn_to(&mut self, account: String, cx: &mut Cx<Self>) {
        if account != self.account {
            (self.account, self.all, self.on) = (account, None, None);
            self.look(cx);
        }
    }

    fn list(&self) -> &[Filter] {
        self.all.as_ref().and_then(|a| a.as_ref().ok()).map_or(&[], Vec::as_slice)
    }

    fn chosen(&self) -> Option<&Filter> {
        self.on.as_ref().and_then(|on| self.list().iter().find(|f| f.id == *on))
    }

    fn may(&self) -> bool {
        self.book.may(&self.account) && !self.busy
    }

    fn step(&mut self, by: isize, cx: &mut Cx<Self>) {
        let all = self.list();
        let now = self.on.as_ref().and_then(|on| all.iter().position(|f| f.id == *on));
        let Some(last) = all.len().checked_sub(1) else { return };
        let to = now.map_or(0, |n| n.saturating_add_signed(by).min(last));
        self.on = Some(all[to].id.clone());
        let (top, high) = (to as f32 * ROW, f32::from(self.scroll.bounds().size.height));
        let at = -f32::from(self.scroll.offset().y);
        if top < at || top + ROW > at + high {
            let y = if top < at { top } else { top + ROW - high };
            self.scroll.set_offset(cx, olo_kit::point(px(0.0), px(-y)));
        }
        cx.invalidate();
    }

    fn write(&self, filter: Filter, cx: &mut Cx<Self>) -> bool {
        if !self.may() || !filter.forward.is_empty() {
            return false;
        }
        let account = self.account.clone();
        allowed(&self.account, cx, move |_, _| edit(account, filter));
        true
    }

    fn remove(&mut self, cx: &mut Cx<Self>) -> bool {
        let Some(f) = self.chosen().filter(|_| self.may()).cloned() else { return false };
        allowed(&self.account, cx, move |v: &mut Filters, cx| {
            let places = v.book.account(&v.account).map(|a| a.places.clone()).unwrap_or_default();
            let said = format!("{}\n{}\n\n{}", which(&f.when), does(&f, &places), w("Gmail won’t do this any more with new mail. What came in before stays as it is."));
            let doer = cx.doer();
            open_alert(cx, &w("Remove Filter"), "warning", &said, &[&w("Cancel"), &w("Remove")], move |n, _| {
                if *n == Some(1) {
                    let id = f.id.clone();
                    doer.run(move |v: &mut Filters, cx| v.drop_it(id, cx));
                }
            });
        });
        true
    }

    fn drop_it(&mut self, id: String, cx: &mut Cx<Self>) {
        self.busy = true;
        let (address, doer) = (self.account.clone(), cx.doer());
        away(
            &self.account,
            move |api| api.drop_filter(&id).map_err(|e| why(&address, &e)),
            move |done| {
                doer.run(move |v: &mut Filters, cx| {
                    v.busy = false;
                    match done {
                        Ok(()) => hub().say(Told::Filters),
                        Err(e) => _ = open_alert(cx, &w("Remove Filter"), "stop", &say!("The filter is still there. {}", e), &[&w("OK")], |_, _| {}),
                    }
                    cx.invalidate();
                });
            },
        );
        cx.invalidate();
    }

    fn forget(&mut self, cx: &mut Cx<Self>) {
        let doer = cx.doer();
        let address = self.account.clone();
        let said = say!("Mailroom takes its permission for the filters of {} off this computer. The filters stay, and go on working. To change one again, Google asks you again.", address);
        open_alert(cx, &w("Forget Permission"), "info", &said, &[&w("Cancel"), &w("Forget")], move |n, _| {
            if *n == Some(1) {
                let (address, doer) = (address.clone(), doer.clone());
                away(&address.clone(), move |_| consent::forget(&address), move |()| _ = doer.run(|v: &mut Filters, cx| v.look(cx)));
            }
        });
    }

    fn row(&self, f: &Filter, places: &Places, across: f32, cx: &Cx<Self>) -> Element {
        let (id, on) = (f.id.clone(), self.on.as_ref() == Some(&f.id));
        let (title, what): (SharedString, SharedString) = (which(&f.when).into(), does(f, places).into());
        let (first, second) = (title.clone(), what.clone());
        control(format!("filter-{id}"), across, ROW, move |g, b, s: ControlState| {
            let p = theme::palette();
            let b = style::snap(g, b);
            if on {
                style::fill_rect(g, b, style::c(p.list_selected_background));
            }
            if s.focused {
                style::frame_rect(g, b, style::c(p.control_highlight));
            }
            let (ink, quiet) = if on { (style::c(p.list_selected_item_text), style::c(p.list_selected_item_text)) } else { (style::c(p.document_text), style::secondary_text(&p)) };
            let (x, room) = (b.left() + px(10.0), b.size.width - px(20.0));
            style::label_fit(g, x, b.top() + px(13.0), style::Align::Left, first.clone(), style::PLAIN_SIZE, crate::marks::plain(), ink, room);
            style::label_fit(g, x, b.top() + px(29.0), style::Align::Left, second.clone(), style::PLAIN_SIZE, crate::marks::plain(), quiet, room);
        })
        .look((title.clone(), what.clone(), on))
        .focusable()
        .agent("Row", format!("{title}: {what}"), Some(on))
        .on_click(cx.listener(move |v: &mut Filters, e: &ClickEvent, cx| {
            v.on = Some(id.clone());
            if e.click_count() == 2 {
                v.command("edit", cx);
            }
            cx.invalidate();
        }))
        .into_element()
    }
}

impl View for Filters {
    type Message = Msg;

    fn message(&mut self, m: Msg, cx: &mut Cx<Self>) {
        match m {
            Msg::Raise => cx.activate_window(),
            Msg::Told(Told::Filters) => self.look(cx),
            Msg::Told(Told::Book(b)) => {
                self.book = b;
                let first = has(&self.book).next().map(|a| a.key.clone());
                match first {
                    None => cx.close_window(),
                    Some(first) if self.book.account(&self.account).is_none() => self.turn_to(first, cx),
                    Some(_) => cx.invalidate(),
                }
            }
            Msg::Told(_) => {}
        }
    }

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        let (name, rest) = command.split_once(':').unwrap_or((command, ""));
        match name {
            "close" => cx.close_window(),
            "add" => return self.write(Filter::default(), cx),
            "edit" => return self.chosen().cloned().is_some_and(|f| self.write(f, cx)),
            "remove" => return self.remove(cx),
            "look" => {
                self.all = None;
                self.look(cx);
            }
            "forget" if self.given => self.forget(cx),
            "account" if self.book.account(rest).is_some() => self.turn_to(rest.to_owned(), cx),
            ABOUT | SHORTCUTS => return olo_kit::app_menu::run(command, cx),
            _ => return false,
        }
        true
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let p = theme::palette();
        let wide = f32::from(cx.viewport_size().width);
        let across = wide - 2.0 * m::WINDOW_INSET - 4.0;
        let ready: Vec<_> = has(&self.book).cloned().collect();
        let which_account = (ready.len() > 1).then(|| {
            let at = ready.iter().position(|a| a.key == self.account).unwrap_or(0);
            let all: Vec<String> = ready.iter().map(|a| a.key.clone()).collect();
            MenuField::new("account", ready.iter().map(|a| a.name.clone().into()).collect(), at).label(w("Account:")).on_change(cx.listener(move |v: &mut Filters, n: &usize, cx| {
                if let Some(a) = all.get(*n) {
                    v.turn_to(a.clone(), cx);
                }
            }))
        });
        let places = self.book.account(&self.account).map(|a| a.places.clone()).unwrap_or_default();
        let middle = |said: SharedString| {
            let text = div().max_w(px(380.0)).child(StringView::new(said).dim(true).wrap(true));
            div().size_full().flex().flex_col().items_center().justify_center().gap(px(m::SPACING)).p(px(m::WINDOW_INSET)).bg(style::c(p.document_background)).child(text)
        };
        let list: Element = match &self.all {
            None => middle(w("Asking Gmail…")).into_element(),
            Some(Err(e)) => {
                middle(e.clone().into()).child(Button::new(w("Try Again")).id("look").on_click(cx.listener(|v: &mut Filters, _: &ClickEvent, cx| _ = v.command("look", cx)))).into_element()
            }
            Some(Ok(all)) if all.is_empty() => middle(w("This account has no filters. One sorts mail at Gmail as it comes in, also when this computer is off.")).into_element(),
            Some(Ok(all)) => {
                let rows: Vec<Element> = all.iter().map(|f| self.row(f, &places, across, cx)).collect();
                ScrollView::new(&self.scroll).auto_hide(true).background(p.document_background).child(div().w_full().flex().flex_col().children(rows)).into_element()
            }
        };
        let (may, chosen) = (self.may() && matches!(self.all, Some(Ok(_))), self.chosen());
        let copies = chosen.is_some_and(|f| !f.forward.is_empty());
        let note = if !self.book.may(&self.account) {
            w("Mailroom is read-only for this account.")
        } else if copies {
            w("It sends copies, so you change it at Gmail.")
        } else {
            "".into()
        };
        let button = |word: SharedString, id: &'static str| Button::new(word).id(id).on_click(cx.listener(move |v: &mut Filters, _: &ClickEvent, cx| _ = v.command(id, cx)));
        let foot = div()
            .w_full()
            .h(px(m::CONTROL_HEIGHT))
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(m::SPACING))
            .child(button(w("Add…"), "add").enabled(may))
            .child(button(w("Edit…"), "edit").enabled(may && chosen.is_some() && !copies))
            .child(button(w("Remove…"), "remove").enabled(may && chosen.is_some()))
            .child(div().flex_1().min_w_0().child(StringView::new(note).dim(true).cut(true)));
        let bar = MenuBar::of(self, cx, |v, _| {
            let (may, chosen) = (v.may() && matches!(v.all, Some(Ok(_))), v.chosen());
            let file = first_items(Menu::new(w("Mail")))
                .separator()
                .item(w("New Filter…"), "add")
                .english("New Filter…")
                .key("n")
                .enabled(may)
                .item(w("Edit Filter…"), "edit")
                .english("Edit Filter…")
                .key("e")
                .enabled(may && chosen.is_some_and(|f| f.forward.is_empty()))
                .item(w("Remove Filter…"), "remove")
                .english("Remove Filter…")
                .key("backspace")
                .enabled(may && chosen.is_some())
                .separator()
                .item(w("Check Again"), "look")
                .english("Check Again")
                .key("r")
                .item(w("Forget Permission…"), "forget")
                .english("Forget Permission…")
                .enabled(v.given)
                .separator()
                .item(w("Close Window"), "close")
                .english("Close Window")
                .key("w");
            vec![file, write::no_menu()]
        });
        let parts = div().flex_1().min_h_0().w_full().p(px(m::WINDOW_INSET)).flex().flex_col().gap(px(m::STACK));
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(style::c(p.panel_background))
            .on_window_key_down(cx.listener(|v: &mut Filters, e: &KeyDownEvent, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => cx.close_window(),
                    "up" => v.step(-1, cx),
                    "down" => v.step(1, cx),
                    "enter" if v.chosen().is_some() => _ = v.command("edit", cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(bar)
            .child(parts.children(which_account).child(div().flex_1().min_h_0().w_full().child(list)).child(foot))
            .into_element()
    }

    fn window_closing(&mut self, _: &mut Cx<Self>) {
        *OPEN.lock().unwrap() = None;
    }
}

// ---- One of them ----

/// What a filter does that has a tick here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tick {
    File,
    Skip,
    Read,
    Star,
    Never,
    Trash,
}

const TICKS: [(Tick, &str, &str); 5] = [
    (Tick::Skip, "skip", "Skip the inbox"),
    (Tick::Read, "read", "Mark as read"),
    (Tick::Star, "star", "Star it"),
    (Tick::Never, "never-spam", "Never send to Spam"),
    (Tick::Trash, "delete", "Delete it"),
];

const FIELDS: [(&str, &str); 5] = [("From:", "Such as: news@example.org, or example.org"), ("To:", ""), ("Subject:", ""), ("Has:", "Such as: invoice OR receipt"), ("Doesn’t have:", "")];

struct Edit {
    account: String,
    several: bool,
    places: Places,
    /// As it is at Gmail. Without an ID it is a new one.
    was: Filter,
    fields: Vec<Child<TextField>>,
    ticks: Vec<Tick>,
    label: Option<String>,
    busy: bool,
    wrong: Option<String>,
}

/// Opens one to write in, with what it is now.
/// The names beside the fields end here.
fn divider() -> f32 {
    let names: Vec<SharedString> = FIELDS.iter().map(|f| w(f.0)).chain([w("Label:")]).collect();
    divider_for(&names.iter().map(|n| n.as_ref()).collect::<Vec<_>>())
}

/// How wide the window is: both columns of choices have room, whatever the
/// language.
fn wide() -> f32 {
    let column = |some: &[(Tick, &str, &'static str)]| some.iter().map(|t| f32::from(style::text_width(w(t.2), style::PLAIN_SIZE, crate::marks::plain()))).fold(0.0, f32::max) + 24.0;
    (2.0 * m::WINDOW_INSET + divider() + column(&TICKS[..3]) + m::SPACING + column(&TICKS[3..])).ceil().clamp(440.0, 620.0)
}

fn edit(account: String, was: Filter) {
    let book = hub().book();
    let Some(acc) = book.account(&account).cloned() else { return };
    let title = if was.id.is_empty() { w("New Filter") } else { w("Edit Filter") };
    let several = book.several();
    forms::open(title, wide(), move |cx| {
        let (places, w0) = (acc.places.clone(), was.when.clone());
        let fields: Vec<Child<TextField>> = FIELDS
            .iter()
            .zip([&w0.from, &w0.to, &w0.subject, &w0.has, &w0.hasnt])
            .map(|((name, hint), text)| {
                let field = text_field(cx, |f| f.name(w(name).trim_end_matches([':', '：', '\u{a0}', ' ']).to_owned()).hint(if hint.is_empty() { "".into() } else { w(hint) }).max_len(1000));
                field.update(cx, |f, cx| f.set_text(text, cx));
                cx.subscribe(&field, |v: &mut Edit, e: &TextFieldEvent, cx| match e {
                    TextFieldEvent::Entered => v.save(cx),
                    TextFieldEvent::Changed => {
                        v.wrong = None;
                        cx.invalidate();
                    }
                    _ => {}
                });
                field
            })
            .collect();
        fields[0].focus(cx);
        let has = |all: &[String], role: Role| all.iter().any(|id| places.all.iter().any(|p| p.1.id == *id && p.1.role == role));
        let mut ticks = Vec::new();
        for (tick, on) in [
            (Tick::File, was.when.file),
            (Tick::Skip, has(&was.does.remove, Role::Inbox)),
            (Tick::Read, was.does.unread == Some(false)),
            (Tick::Star, was.does.starred == Some(true)),
            (Tick::Never, has(&was.does.remove, Role::Spam)),
            (Tick::Trash, has(&was.does.add, Role::Trash)),
        ] {
            if on {
                ticks.push(tick);
            }
        }
        let label = was.does.add.iter().find(|id| places.all.iter().any(|p| p.1.id == **id && p.1.role == Role::Own)).cloned();
        Edit { account, several, places, was, fields, ticks, label, busy: false, wrong: None }
    });
}

impl Edit {
    fn on(&self, tick: Tick) -> bool {
        self.ticks.contains(&tick)
    }

    /// What it has that this window has no place for. It stays.
    fn rest(&self) -> Filter {
        let role = |id: &String| self.places.all.iter().find(|p| p.1.id == *id).map_or(Role::Other, |p| p.1.role);
        let does = Mark {
            add: self.was.does.add.iter().filter(|id| !matches!(role(id), Role::Trash | Role::Own)).cloned().collect(),
            remove: self.was.does.remove.iter().filter(|id| !matches!(role(id), Role::Inbox | Role::Spam)).cloned().collect(),
            unread: self.was.does.unread.filter(|on| *on),
            starred: self.was.does.starred.filter(|on| !*on),
        };
        Filter { when: When { size: self.was.when.size, no_chats: self.was.when.no_chats, ..When::default() }, does, ..Filter::default() }
    }

    fn filter(&self, cx: &Cx<Self>) -> Filter {
        let text = |n: usize| self.fields[n].read(cx).text().trim().to_owned();
        let mut f = self.rest();
        f.id.clone_from(&self.was.id);
        f.when = When { from: text(0), to: text(1), subject: text(2), has: text(3), hasnt: text(4), file: self.on(Tick::File), ..f.when };
        f.does.add.extend(self.label.clone());
        for (tick, role) in [(Tick::Trash, Role::Trash), (Tick::Skip, Role::Inbox), (Tick::Never, Role::Spam)] {
            if let Some(id) = place(&self.places, role).filter(|_| self.on(tick)) {
                if tick == Tick::Trash { &mut f.does.add } else { &mut f.does.remove }.push(id);
            }
        }
        if self.on(Tick::Read) {
            f.does.unread = Some(false);
        }
        if self.on(Tick::Star) {
            f.does.starred = Some(true);
        }
        f
    }

    fn turn(&mut self, tick: Tick, cx: &mut Cx<Self>) {
        if self.on(tick) {
            self.ticks.retain(|t| *t != tick);
        } else {
            self.ticks.push(tick);
        }
        self.wrong = None;
        cx.invalidate();
    }

    fn save(&mut self, cx: &mut Cx<Self>) {
        if self.busy || !self.filter(cx).is_whole() {
            return;
        }
        // (It was here when this window opened. It may be gone since.)
        allowed(&self.account.clone(), cx, |v: &mut Edit, cx| v.put(cx));
    }

    fn put(&mut self, cx: &mut Cx<Self>) {
        let (new, was) = (self.filter(cx), self.was.clone());
        if self.busy || !new.is_whole() {
            return;
        }
        (self.busy, self.wrong) = (true, None);
        let (address, doer) = (self.account.clone(), cx.doer());
        away(
            &self.account,
            move |api| {
                put(api, &was, &new).map_err(|(half, e)| {
                    let said = why(&address, &e);
                    if half { say!("The new filter is there, and so is the old one. {}", said) } else { said }
                })
            },
            move |done| {
                doer.run(move |v: &mut Edit, cx| {
                    v.busy = false;
                    hub().say(Told::Filters);
                    match done {
                        Ok(()) => cx.close_window(),
                        Err(e) => v.wrong = Some(e),
                    }
                    cx.invalidate();
                });
            },
        );
        cx.invalidate();
    }
}

/// Gmail can't change a filter, so the new one is made and then the old one
/// goes. In that order there is one at every moment. An error says whether
/// it was half done.
fn put(api: &Gmail, was: &Filter, new: &Filter) -> Result<(), (bool, Fault)> {
    if !was.id.is_empty() && was.is_like(new) {
        return Ok(());
    }
    if let Err(e) = api.make_filter(new) {
        // (It refuses one that it has. That is the one that was asked for,
        // unless it takes the old one for the same.)
        let has = matches!(e, Fault::Refused(400, _)) && api.filters().map_err(|e| (false, e))?.iter().any(|f| f.id != was.id && f.is_like(new));
        if !has {
            return Err((false, e));
        }
    }
    if was.id.is_empty() { Ok(()) } else { api.drop_filter(&was.id).map_err(|e| (true, e)) }
}

impl View for Edit {
    type Message = ();

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        let (name, rest) = command.split_once(':').unwrap_or((command, ""));
        match name {
            "close" => cx.close_window(),
            "done" => self.save(cx),
            "file" => self.turn(Tick::File, cx),
            "label" => {
                self.label = (!rest.is_empty()).then(|| rest.to_owned());
                self.wrong = None;
                cx.invalidate();
            }
            _ => match TICKS.iter().find(|t| t.1 == name) {
                Some(t) => self.turn(t.0, cx),
                None => return false,
            },
        }
        true
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let names: Vec<SharedString> = FIELDS.iter().map(|f| w(f.0)).chain([w("Label:")]).collect();
        let divider = divider();
        let mut all = forms::form(cx);
        let tick = |(tick, id, name): (Tick, &'static str, &'static str)| {
            CheckBox::new(w(name), self.on(tick)).id(id).on_toggle(cx.listener(move |v: &mut Edit, _: &bool, cx| v.turn(tick, cx))).into_element()
        };
        if self.several {
            all = all.child(StringView::new(say!("For mail that comes in at {}.", self.account)).dim(true).cut(true));
        }
        for (field, name) in self.fields.iter().zip(&names) {
            all = all.child(TextControl::new(cx, field).label(name.clone()).divider(divider));
        }
        all = all.child(div().pl(px(divider)).child(tick((Tick::File, "file", "Has a file"))));
        // (Half of the room each, or more for a long word. If they don't fit
        // beside each other they stand in one column.)
        let half = |some: &[(Tick, &'static str, &'static str)]| div().flex_1().flex().flex_col().gap(px(m::STACK)).children(some.iter().map(|t| tick(*t)));
        let labels: Vec<(String, SharedString)> = self.places.all.iter().filter(|p| p.1.role == Role::Own).map(|p| (p.1.id.clone(), at::spaced(&p.1.name).into())).collect();
        let now = self.label.as_ref().and_then(|l| labels.iter().position(|x| x.0 == *l)).map_or(0, |n| n + 1);
        let ids: Vec<String> = labels.iter().map(|l| l.0.clone()).collect();
        let options = std::iter::once(w("No Label")).chain(labels.into_iter().map(|l| l.1)).collect();
        let label = MenuField::new("label", options, now).label(w("Label:")).divider(divider).on_change(cx.listener(move |v: &mut Edit, n: &usize, cx| {
            v.label = n.checked_sub(1).and_then(|n| ids.get(n).cloned());
            v.wrong = None;
            cx.invalidate();
        }));
        all = all
            .child(div().mt(px(m::SPACING)).child(StringView::new(w("What Gmail does with it")).bold(true)))
            .child(div().pl(px(divider)).flex().flex_row().flex_wrap().gap_x(px(m::SPACING)).gap_y(px(m::STACK)).child(half(&TICKS[..3])).child(half(&TICKS[3..])))
            .child(label);
        let f = self.filter(cx);
        let rest = self.rest();
        let also: Vec<String> = sizes(&rest.when).into_iter().chain(Some(does(&rest, &self.places)).filter(|s| !s.is_empty())).collect();
        if !also.is_empty() {
            all = all.child(StringView::new(say!("It also has this, which stays: {}.", also.join(", "))).dim(true).wrap(true));
        }
        let ready = f.is_whole();
        let said: SharedString = match &self.wrong {
            Some(e) => e.clone().into(),
            None if self.busy => w("Telling Gmail…"),
            None if ready => w("Gmail does this from now on, also when this computer is off. Mail that is there already stays as it is."),
            None => w("Choose which mail it is about, and what Gmail does with it."),
        };
        // (Two lines high, so that the window doesn't jump.)
        let line = style::PLAIN_SIZE * style::LINE_HEIGHT;
        let said = StringView::new(said).dim(self.wrong.is_none()).bold(self.wrong.is_some()).wrap(true);
        let least = button_width(&w("Cancel"), false);
        let buttons = div()
            .mt(px(m::TIGHT))
            .flex()
            .justify_end()
            .gap(px(m::SPACING))
            .child(Button::new(w("Cancel")).id("cancel").min_width(least).on_click(cx.listener(|_: &mut Edit, _: &ClickEvent, cx| cx.close_window())))
            .child(Button::new(w("Save")).id("done").default(true).enabled(ready && !self.busy).min_width(least).on_click(cx.listener(|v: &mut Edit, _: &ClickEvent, cx| v.save(cx))));
        all.child(div().mt(px(m::TIGHT)).min_h(px((2.0 * line).ceil())).child(said)).child(buttons).into_element()
    }
}

/// One for mail such as this, from the menu of a mail.
pub fn like_this<V: Shows>(v: &mut V, cx: &mut Cx<V>) -> bool {
    let Some(one) = v.one().filter(|o| v.may() && Kind::of(&o.id.account) == Kind::Google) else { return false };
    let Some(who) = one.who.clone() else { return false };
    let account = one.id.account.to_string();
    allowed(&account.clone(), cx, move |_, _| edit(account, Filter { when: When { from: who.email, ..When::default() }, ..Filter::default() }));
    true
}

// ---- Block, at Gmail as well ----

/// Whether Gmail itself throws away what an address writes. None: it isn't
/// known.
pub fn blocked_there(account: &str, email: String, then: impl FnOnce(Option<bool>) + Send + 'static) {
    let Some(trash) = hub().book().account(account).filter(|a| a.is_google()).and_then(|a| place(&a.places, Role::Trash)) else { return then(None) };
    away(account, move |api| api.filters().ok().map(|all| all.iter().any(|f| f.blocks(&email, &trash))), then);
}

/// Blocks a sender at Gmail too, or no longer there.
pub fn block_there<V: Shows>(v: &mut V, email: &str, on: bool, cx: &mut Cx<V>) -> bool {
    let (book, email) = (v.book(), email.to_lowercase());
    let Some(account) = v.one().map(|o| o.id.account.to_string()).filter(|a| book.may(a)) else { return false };
    let Some(trash) = book.account(&account).filter(|a| a.is_google()).and_then(|a| place(&a.places, Role::Trash)) else { return false };
    if email.is_empty() {
        return false;
    }
    allowed(&account.clone(), cx, move |_: &mut V, cx| {
        let book = hub().book();
        if on && !book.choices.is_blocked(&email) {
            acts::about(About::Block, std::slice::from_ref(&email), &book);
        }
        let (doer, address, who) = (cx.doer(), account.clone(), email.clone());
        away(
            &account,
            move |api| if on { put(api, &Filter::default(), &Filter::block(&who, &trash)).map_err(|e| e.1) } else { drop_block(api, &who, &trash) }.map_err(|e| why(&address, &e)),
            move |done| {
                hub().say(Told::Filters);
                doer.run(move |v: &mut V, cx| match done {
                    Ok(()) => more::note(v, if on { say!("Gmail throws away what {} writes, also when this computer is off.", email) } else { say!("Gmail doesn’t block {} any more.", email) }, cx),
                    Err(e) => {
                        let said = if on { say!("Gmail doesn’t block {} yet. {}", email, e) } else { say!("Gmail still blocks {}. {}", email, e) };
                        open_alert(cx, &w("Block in Gmail Too"), "stop", &said, &[&w("OK")], |_, _| {});
                    }
                });
            },
        );
    });
    true
}

fn drop_block(api: &Gmail, email: &str, trash: &str) -> Result<(), Fault> {
    for f in api.filters()?.iter().filter(|f| f.blocks(email, trash)) {
        api.drop_filter(&f.id)?;
    }
    Ok(())
}

/// These senders aren't blocked any more, so Gmail lets go of them too,
/// wherever Mailroom may change filters.
pub fn let_back(emails: Vec<String>) {
    let book = hub().book();
    let places: Vec<(String, String)> = book.accounts.iter().filter(|a| a.is_google() && book.may(&a.key)).filter_map(|a| Some((a.key.clone(), place(&a.places, Role::Trash)?))).collect();
    let started = std::thread::Builder::new().name("mailroom-filters".into()).spawn(move || {
        for (address, trash) in places.into_iter().filter(|p| consent::given(&p.0)) {
            let Some(api) = hub().gmail(&address) else { continue };
            for email in &emails {
                if let Err(e) = drop_block(&api, email, &trash) {
                    let said = say!("In Mailroom {} isn’t blocked any more, but Gmail still throws away that mail, for {}. {}", email, address, why(&address, &e));
                    let again = email.clone();
                    open_app_alert(&w("Still Blocked at Gmail"), "warning", &said, &[&w("Cancel"), &w("Try Again")], move |n| {
                        if n == Some(1) {
                            let_back(vec![again.clone()]);
                        }
                    });
                }
            }
        }
        hub().say(Told::Filters);
    });
    if let Err(e) = started {
        tracing::warn!("no thread for the filters: {e}");
    }
}

#[cfg(test)]
mod tests {
    use mailroom_engine::model::Place;

    use super::*;

    fn places() -> Places {
        let one = |n: i64, id: &str, name: &str, role: Role| (n, Place { id: id.into(), name: name.into(), role, alone: false, shown: Default::default(), unlisted: false, colour: None });
        Places { all: vec![one(1, "INBOX", "INBOX", Role::Inbox), one(2, "TRASH", "TRASH", Role::Trash), one(3, "SPAM", "SPAM", Role::Spam), one(4, "Label_4", "Clients/Ferry", Role::Own)] }
    }

    #[test]
    fn a_filter_in_plain_words() {
        let mut f = Filter::block("news@shop.example", "TRASH");
        assert_eq!((which(&f.when).as_str(), does(&f, &places()).as_str()), ("From news@shop.example", "Delete it"));
        f.when = When { subject: "Invoice".into(), hasnt: "paid".into(), file: true, size: Some((true, 5 << 20)), ..When::default() };
        assert!(which(&f.when).starts_with("Subject: Invoice, Doesn’t have: paid, Has a file, Larger than 5"), "{}", which(&f.when));
        f.does = Mark { add: vec!["Label_4".into(), "IMPORTANT".into()], remove: vec!["INBOX".into(), "SPAM".into()], unread: Some(false), starred: Some(true) };
        f.forward = "eva@example.com".into();
        assert_eq!(does(&f, &places()), "Label Clients / Ferry, Mark as important, Skip the inbox, Never send to Spam, Mark as read, Star it, Send a copy to eva@example.com");
        assert_eq!(which(&When::default()), "All mail");
    }
}
