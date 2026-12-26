//! The small windows: a name for a search or an account, the changes that
//! Gmail refused, and the single keys.

use std::{cell::RefCell, sync::Arc};

use mailroom_engine::own;
use olo_kit::{
    Child, ClickEvent, Cx, Element, InteractiveElement as _, IntoElement as _, KeyDownEvent, ParentElement as _, ScrollHandle, SharedString, Styled as _, View, WindowCx, WindowOptions, div,
    metrics as m, open_window, px, style, theme,
    widgets::{Button, CheckBox, ScrollView, StringView, TextControl, TextField, TextFieldEvent, button_width, open_alert, text_field},
};

use crate::{
    hub::{Book, Ear, Told, hub},
    words::w,
};

/// Closes the small window that is open.
type Closer = Box<dyn Fn()>;

thread_local! {
    static KEPT: RefCell<Option<Closer>> = const { RefCell::new(None) };
}

/// Opens a small window as tall as what it shows. One that was open closes.
pub fn open<V: View>(title: impl Into<SharedString>, wide: f32, build: impl FnOnce(&mut Cx<V>) -> V + Send + 'static) {
    if let Some(close) = KEPT.take() {
        close();
    }
    let window = open_window(WindowOptions { fixed: true, ..WindowOptions::new(title, wide, 60.0).dialog() }.child(), build);
    KEPT.set(Some(Box::new(move || window.with(|cx| cx.close_window()))));
}

/// The frame of a form: its inset, its gaps, and Escape.
pub fn form<V: View>(cx: &mut Cx<V>) -> Element {
    div().w_full().p(px(m::WINDOW_INSET)).flex().flex_col().gap(px(m::STACK)).on_window_key_down(cx.listener(|_: &mut V, e: &KeyDownEvent, cx| {
        if e.keystroke.key == "escape" {
            cx.stop_propagation();
            cx.close_window();
        }
    }))
}

/// The width of most of these windows.
const NARROW: f32 = 320.0;

/// A name for something.
struct Name {
    field: Child<TextField>,
    note: SharedString,
    verb: SharedString,
    /// It may be empty: then it has the name it began with.
    bare: bool,
    done: Box<dyn Fn(String) + Send>,
}

impl Name {
    fn new(cx: &mut Cx<Name>, (name, hint): (SharedString, SharedString), (note, verb): (SharedString, SharedString), text: String, bare: bool, done: Box<dyn Fn(String) + Send>) -> Name {
        let field = text_field(cx, |f| f.name(name).hint(hint).max_len(80));
        if !text.is_empty() {
            field.update(cx, |f, cx| {
                f.set_text(&text, cx);
                f.select_all_text(cx);
            });
        }
        cx.subscribe(&field, |v: &mut Name, e: &TextFieldEvent, cx| match e {
            TextFieldEvent::Entered => v.done(cx),
            TextFieldEvent::Changed => cx.invalidate(),
            _ => {}
        });
        field.focus(cx);
        Name { field, note, verb, bare, done }
    }

    fn done(&mut self, cx: &mut Cx<Self>) {
        let text = self.field.read(cx).text().trim().to_owned();
        if self.bare || !text.is_empty() {
            (self.done)(text);
            cx.close_window();
        }
    }
}

impl View for Name {
    type Message = ();

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        match command {
            "close" => cx.close_window(),
            "done" => self.done(cx),
            _ => return false,
        }
        true
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let ready = self.bare || !self.field.read(cx).text().trim().is_empty();
        let least = button_width(&w("Cancel"), false).max(button_width(&self.verb, false));
        let buttons = div()
            .mt(px(m::TIGHT))
            .flex()
            .justify_end()
            .gap(px(m::SPACING))
            .child(Button::new(w("Cancel")).id("cancel").min_width(least).on_click(cx.listener(|_: &mut Name, _: &ClickEvent, cx| cx.close_window())))
            .child(Button::new(self.verb.clone()).id("done").default(true).enabled(ready).min_width(least).on_click(cx.listener(|v: &mut Name, _: &ClickEvent, cx| v.done(cx))));
        form(cx).child(TextControl::new(cx, &self.field)).child(StringView::new(self.note.clone()).small(true).dim(true).wrap(true)).child(buttons).into_element()
    }
}

/// Keeps a question under a name, for the sidebar.
pub fn save_search(query: String) {
    open(w("Save Search"), NARROW, move |cx| {
        // (Its own words are as good a name as any.)
        let (hint, name): (SharedString, _) = (query.clone().into(), query.clone());
        let done = move |name: String| {
            let query = query.clone();
            hub().choose(move |own| own.save_search(&name, &query));
        };
        Name::new(cx, (w("Name"), hint), (w("It stands in the sidebar, under Saved Searches."), w("Save")), name, false, Box::new(done))
    });
}

/// What an account is called in this program.
pub fn name_account(address: String, was: own::Settings) {
    open(w("Name of This Account"), NARROW, move |cx| {
        let hint: SharedString = address.clone().into();
        let name = was.name.clone();
        let done = move |name: String| {
            let (address, set) = (address.clone(), own::Settings { name, ..was.clone() });
            hub().choose(move |own| own.set_account(&address, &set));
        };
        Name::new(cx, (w("Name"), hint), (w("Only Mailroom uses this name. Without one it shows the address."), w("Done")), name, true, Box::new(done))
    });
}

/// Where the words that are chosen in a letter lead. Without an address
/// they lead nowhere.
pub fn link(was: String, then: impl Fn(String) + Send + 'static) {
    open(w("Link"), 400.0, move |cx| {
        let (note, verb) = if was.is_empty() { (w("A page on the web, or an address to write to."), w("Add")) } else { (w("Empty it to take the link away."), w("Done")) };
        let bare = !was.is_empty();
        Name::new(cx, (w("Address"), w("example.org")), (note, verb), was, bare, Box::new(then))
    });
}

/// Keeps a text for other letters.
pub fn save_template(subject: String, doc: String) {
    open(w("Save as Template"), NARROW, move |cx| {
        let name = subject.clone();
        let done = move |name: String| {
            let t = own::Template { n: 0, name, subject: subject.clone(), doc: doc.clone() };
            hub().choose(move |own| own.save_template(&t).map(|_| ()));
            hub().say(Told::Drafts);
        };
        Name::new(cx, (w("Name"), w("Name")), (w("Words in [brackets] are blanks. Mailroom asks you to fill them in."), w("Save")), name, false, Box::new(done))
    });
}

/// A moment of one's own, for a letter to go or for a mail to come back.
struct Later {
    field: Child<TextField>,
    verb: SharedString,
    /// The sentence for a moment that was understood.
    says: fn(&jiff::Zoned, &jiff::Zoned) -> String,
    done: Box<dyn Fn(i64) + Send>,
}

impl Later {
    fn at(&self, cx: &Cx<Self>) -> Option<jiff::Zoned> {
        crate::outbox::moment(self.field.read(cx).text(), &mailroom_engine::clock::now())
    }

    fn done(&mut self, cx: &mut Cx<Self>) {
        if let Some(at) = self.at(cx) {
            (self.done)(at.timestamp().as_second());
            cx.close_window();
        }
    }
}

impl View for Later {
    type Message = ();

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        match command {
            "close" => cx.close_window(),
            "done" => self.done(cx),
            _ => return false,
        }
        true
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let now = mailroom_engine::clock::now();
        let at = self.at(cx);
        let said = match &at {
            Some(z) => (self.says)(z, &now),
            None if self.field.read(cx).text().trim().is_empty() => w("Such as: tomorrow 9:00, Friday 14:30, in 2 hours, 3 March.").into(),
            None => w("This isn’t a moment ahead.").into(),
        };
        let least = button_width(&self.verb, false).max(button_width(&w("Cancel"), false));
        let buttons = div()
            .mt(px(m::TIGHT))
            .flex()
            .justify_end()
            .gap(px(m::SPACING))
            .child(Button::new(w("Cancel")).id("cancel").min_width(least).on_click(cx.listener(|_: &mut Later, _: &ClickEvent, cx| cx.close_window())))
            .child(Button::new(self.verb.clone()).id("done").default(true).enabled(at.is_some()).min_width(least).on_click(cx.listener(|v: &mut Later, _: &ClickEvent, cx| v.done(cx))));
        // (As high with one line as with two: the window doesn't jump while
        // someone types.)
        let line = style::PLAIN_SIZE * style::LINE_HEIGHT;
        form(cx).child(TextControl::new(cx, &self.field)).child(div().h(px((2.0 * line).ceil())).child(StringView::new(said).dim(true).wrap(true))).child(buttons).into_element()
    }
}

/// Asks when a letter goes.
pub fn later(then: impl Fn(i64) + Send + 'static) {
    moment(w("Send Later"), w("Send Later"), crate::outbox::goes, then);
}

/// Asks when a mail comes back.
pub fn snooze(then: impl Fn(i64) + Send + 'static) {
    moment(w("Snooze"), w("Snooze"), |z, now| say!("It comes back {}.", crate::words::ahead(z, now)), then);
}

fn moment(title: SharedString, verb: SharedString, says: fn(&jiff::Zoned, &jiff::Zoned) -> String, then: impl Fn(i64) + Send + 'static) {
    open(title, NARROW, move |cx| {
        let field = text_field(cx, |f| f.name(w("When")).hint(w("When")).max_len(60));
        cx.subscribe(&field, |v: &mut Later, e: &TextFieldEvent, cx| match e {
            TextFieldEvent::Entered => v.done(cx),
            TextFieldEvent::Changed => cx.invalidate(),
            _ => {}
        });
        field.focus(cx);
        Later { field, verb, says, done: Box::new(then) }
    });
}

/// A few words to go with the answer to an invitation.
struct Note {
    field: Child<TextField>,
    to: String,
    done: Box<dyn Fn(&'static str, String) + Send>,
}

impl Note {
    fn done(&mut self, answer: &'static str, cx: &mut Cx<Self>) {
        (self.done)(answer, self.field.read(cx).text().trim().to_owned());
        cx.close_window();
    }
}

impl View for Note {
    type Message = ();

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        match command {
            "close" => cx.close_window(),
            "yes" | "done" => self.done("yes", cx),
            "maybe" => self.done("maybe", cx),
            "no" => self.done("no", cx),
            _ => return false,
        }
        true
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let mut buttons = div().mt(px(m::TIGHT)).flex().flex_row().gap(px(m::SPACING));
        buttons = buttons.child(Button::new(w("Cancel")).id("cancel").on_click(cx.listener(|_: &mut Note, _: &ClickEvent, cx| cx.close_window()))).child(div().flex_1());
        for (word, id) in ANSWERS {
            buttons = buttons.child(Button::new(w(word)).id(id).default(id == "yes").on_click(cx.listener(move |v: &mut Note, _: &ClickEvent, cx| v.done(id, cx))));
        }
        let said = say!("It goes to {} with your answer.", self.to);
        form(cx).child(TextControl::new(cx, &self.field)).child(StringView::new(said).small(true).dim(true).wrap(true)).child(buttons).into_element()
    }
}

const ANSWERS: [(&str, &str); 3] = [("No", "no"), ("Maybe", "maybe"), ("Yes", "yes")];

/// Asks for a note and the answer that it goes with.
pub fn note(to: String, then: impl Fn(&'static str, String) + Send + 'static) {
    // (Its four buttons have room in every language.)
    let buttons: f32 = [w("Cancel")].into_iter().chain(ANSWERS.map(|a| w(a.0))).map(|word| Button::new(word).natural_width()).sum();
    let wide = (2.0 * m::WINDOW_INSET + buttons + 4.0 * m::SPACING).ceil().max(400.0);
    open(w("Answer with a Note"), wide, move |cx| {
        let field = text_field(cx, |f| f.name(w("Note")).hint(w("Such as: I’ll be ten minutes late")).max_len(1000));
        cx.subscribe(&field, |v: &mut Note, e: &TextFieldEvent, cx| {
            if matches!(e, TextFieldEvent::Entered) {
                v.done("yes", cx);
            }
        });
        field.focus(cx);
        Note { field, to, done: Box::new(then) }
    });
}

/// A task that is made from a mail.
struct Task {
    field: Child<TextField>,
    /// Where the mail is, to put with the task.
    link: String,
    with: bool,
    busy: bool,
    wrong: Option<String>,
    then: Option<Box<dyn FnOnce() + Send>>,
}

impl Task {
    fn done(&mut self, cx: &mut Cx<Self>) {
        // (After “ // ” Tickbox reads a description.)
        let title = self.field.read(cx).text().trim().replace(" // ", " / ");
        if title.is_empty() || self.busy {
            return;
        }
        (self.busy, self.wrong) = (true, None);
        let doer = cx.doer();
        let text = if self.with { format!("{title} // {}", self.link) } else { title };
        crate::apps::ask("tickbox", vec!["--add".into(), text], move |r| {
            doer.run(move |v: &mut Task, cx| {
                v.busy = false;
                match r {
                    Ok(()) => {
                        if let Some(then) = v.then.take() {
                            then();
                        }
                        cx.close_window();
                    }
                    Err(e) => v.wrong = Some(say!("Tickbox didn’t add it: {}", e)),
                }
                cx.invalidate();
            });
        });
        cx.invalidate();
    }
}

impl View for Task {
    type Message = ();

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        match command {
            "close" => cx.close_window(),
            "done" => self.done(cx),
            "link" => {
                self.with ^= true;
                cx.invalidate();
            }
            _ => return false,
        }
        true
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let ready = !self.busy && !self.field.read(cx).text().trim().is_empty();
        let least = button_width(&w("Add Task"), false);
        let buttons = div()
            .mt(px(m::TIGHT))
            .flex()
            .justify_end()
            .gap(px(m::SPACING))
            .child(Button::new(w("Cancel")).id("cancel").min_width(least).on_click(cx.listener(|_: &mut Task, _: &ClickEvent, cx| cx.close_window())))
            .child(Button::new(w("Add Task")).id("done").default(true).enabled(ready).min_width(least).on_click(cx.listener(|v: &mut Task, _: &ClickEvent, cx| v.done(cx))));
        let said = match &self.wrong {
            Some(e) => e.clone(),
            None => w("A date, #project, @label and p1 work here as they do in Tickbox.").into(),
        };
        let link = CheckBox::new(w("With a link to this mail"), self.with).id("link").on_toggle(cx.listener(|v: &mut Task, on: &bool, cx| {
            v.with = *on;
            cx.invalidate();
        }));
        form(cx).child(TextControl::new(cx, &self.field)).child(StringView::new(said).small(true).dim(self.wrong.is_none()).wrap(true)).child(link).child(buttons).into_element()
    }
}

/// Makes a task in Tickbox. `then`: it is there.
pub fn task(title: String, link: String, then: impl FnOnce() + Send + 'static) {
    open(w("Make a Task"), 400.0, move |cx| {
        let field = text_field(cx, |f| f.name(w("Task")).hint(w("Task")).max_len(500));
        field.update(cx, |f, cx| {
            f.set_text(&title, cx);
            f.select_all_text(cx);
        });
        cx.subscribe(&field, |v: &mut Task, e: &TextFieldEvent, cx| match e {
            TextFieldEvent::Entered => v.done(cx),
            TextFieldEvent::Changed => cx.invalidate(),
            _ => {}
        });
        field.focus(cx);
        Task { field, link, with: true, busy: false, wrong: None, then: Some(Box::new(then)) }
    });
}

/// The changes that the provider refused.
struct Refused {
    book: Arc<Book>,
    scroll: ScrollHandle,
    _ear: Ear,
}

impl Refused {
    fn each(&self, cx: &mut Cx<Self>, retry: bool) {
        let all: Vec<(String, i64)> = self.book.accounts.iter().flat_map(|a| a.waiting.refused.iter().map(|r| (a.address.clone(), r.n))).collect();
        hub().job(move |desk| {
            for (a, n) in all {
                if let Some(s) = desk.store(&a) {
                    let done = if retry { s.retry(n) } else { s.discard(n) };
                    if let Err(e) = done {
                        tracing::warn!("a refused change: {e}");
                    }
                }
            }
        });
        hub().refresh();
        if retry {
            hub().sync_now();
        }
        cx.close_window();
    }
}

impl View for Refused {
    type Message = Told;

    fn message(&mut self, m: Told, cx: &mut Cx<Self>) {
        if let Told::Book(b) = m {
            self.book = b;
            if self.book.accounts.iter().all(|a| a.waiting.refused.is_empty()) {
                cx.close_window();
            }
            cx.invalidate();
        }
    }

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        match command {
            "close" => cx.close_window(),
            "try-again" => self.each(cx, true),
            "let-go" => self.each(cx, false),
            _ => return false,
        }
        true
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let p = theme::palette();
        let several = self.book.several();
        let mut list = div().w_full().flex().flex_col().gap(px(m::SPACING));
        let mut n = 0;
        for a in &self.book.accounts {
            for r in &a.waiting.refused {
                n += 1;
                let title = if r.subject.is_empty() { w("(no subject)") } else { SharedString::from(r.subject.clone()) };
                let mut said = crate::acts::said(&r.mark, &a.places);
                if several {
                    said = format!("{}: {said}", a.name);
                }
                let why = if r.why == "?" { w("Gmail didn’t say why.").to_string() } else { say!("Gmail’s answer: {}", r.why) };
                list = list.child(
                    div().w_full().flex().flex_col().child(StringView::new(title).bold(true).cut(true)).child(StringView::new(said).wrap(true)).child(StringView::new(why).dim(true).wrap(true)),
                );
            }
        }
        let list: Element = if n > 4 { div().h(px(220.0)).w_full().child(ScrollView::new(&self.scroll).background(p.panel_background).child(list)).into_element() } else { list.into_element() };
        form(cx)
            .child(
                StringView::new(if n == 1 {
                    w("Gmail refused this change. Until you choose, your mail shows it as done.")
                } else {
                    w("Gmail refused these changes. Until you choose, your mail shows them as done.")
                })
                .wrap(true),
            )
            .child(list)
            .child(
                div()
                    .mt(px(m::TIGHT))
                    .flex()
                    .justify_end()
                    .gap(px(m::SPACING))
                    .child(
                        Button::new(if n == 1 { w("Discard Change") } else { w("Discard Changes") })
                            .id("let-go")
                            .tip(w("Your mail shows again as Gmail has it"))
                            .on_click(cx.listener(|v: &mut Refused, _: &ClickEvent, cx| v.each(cx, false))),
                    )
                    .child(Button::new(w("Try Again")).id("try-again").default(true).on_click(cx.listener(|v: &mut Refused, _: &ClickEvent, cx| v.each(cx, true)))),
            )
            .into_element()
    }
}

pub fn refused(book: Arc<Book>) {
    open(w("Refused Changes"), 420.0, move |cx| {
        let messenger = cx.messenger();
        Refused { book, scroll: ScrollHandle::new(), _ear: hub().listen(move |t| _ = messenger.send(t)) }
    });
}

/// The keys and what they do, as Gmail has them where it has them.
const KEYS: [(&str, &str); 33] = [
    ("J", "The next mail"),
    ("K", "The previous one"),
    ("O, ↩", "Open"),
    ("U", "Back to the list"),
    ("N", "The next message in it"),
    ("P", "The previous message"),
    ("X", "Select"),
    ("⇧↓", "Select more"),
    ("/", "Search"),
    ("⌘K", "Every command"),
    ("G, I", "The inbox"),
    ("G, S", "Starred. B for Snoozed, T for Sent, D for Drafts, A for All Mail, L for a label"),
    ("C", "New mail"),
    ("R", "Reply to the sender. ⇧R in a window"),
    ("A", "Reply to everyone. ⇧A in a window"),
    ("F", "Forward. ⇧F in a window"),
    ("E", "Done"),
    ("[ ]", "Done, and to the previous or the next"),
    ("S", "Star"),
    ("I", "Priority"),
    ("W", "Set aside"),
    ("B", "Snooze…"),
    ("M", "Mute"),
    ("L", "Label…"),
    ("V", "Move…"),
    ("⇧I", "Mark as read"),
    ("⇧U", "Mark as unread"),
    ("#", "Delete"),
    ("!", "Spam"),
    ("⇧S", "The sender’s card"),
    ("⇧T", "Make a task"),
    ("⇧E", "New event"),
    ("Z", "Undo"),
];

struct Keys;

impl View for Keys {
    type Message = ();

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        if command == "close" {
            cx.close_window();
        }
        command == "close"
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let line = style::PLAIN_SIZE * style::LINE_HEIGHT;
        // (Not as a literal: the kit would look it up, and has E, S and W as
        // points of the compass.)
        let half = |some: &[(&'static str, &'static str)], keys: f32| {
            div().min_w_0().flex_1().flex().flex_col().gap(px(m::TIGHT)).children(some.iter().map(|(key, what)| {
                div()
                    .flex()
                    .flex_row()
                    .child(div().w(px(keys)).flex_shrink_0().child(StringView::new(SharedString::from((*key).to_owned())).bold(true).line(line)))
                    .child(div().flex_1().min_w_0().child(StringView::new(w(what)).wrap(true)))
            }))
        };
        let (a, b) = KEYS.split_at(17);
        form(cx)
            .child(StringView::new(w("These keys work while you aren’t typing. They follow Gmail’s own.")).wrap(true))
            .child(div().mt(px(m::TIGHT)).flex().flex_row().gap(px(m::WINDOW_INSET * 2.0)).child(half(a, 48.0)).child(half(b, 62.0)))
            .child(div().mt(px(m::SPACING)).flex().justify_end().child(Button::new(w("Done")).id("done").default(true).on_click(cx.listener(|_: &mut Keys, _: &ClickEvent, cx| cx.close_window()))))
            .into_element()
    }
}

pub fn keys() {
    open(w("Single Keys"), 520.0, |_| Keys);
}

pub fn about(cx: &mut WindowCx) {
    let said = format!("Mailroom {}\n\n{}", crate::version(), w("A mail client, Gmail first. Neither Google nor the makers of Olo made it."));
    open_alert(cx, &say!("About {}", "Mailroom"), crate::APP_ID, &said, &[&w("OK")], |_, _| {});
}
