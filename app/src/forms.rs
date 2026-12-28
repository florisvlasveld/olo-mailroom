//! The small windows: a name for a search or an account, the changes that
//! Gmail refused, and the single keys.

use std::{cell::RefCell, sync::Arc};

use mailroom_engine::{model::Address, own};
use olo_kit::{
    Child, ClickEvent, Cx, Element, InteractiveElement as _, IntoElement as _, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, ScrollHandle, SharedString, Styled as _, View, WindowCx,
    WindowOptions, div, metrics as m, open_window, px, style, theme,
    widgets::{Button, CheckBox, RadioButton, ScrollView, StringView, TextControl, TextField, TextFieldEvent, button_width, open_alert, text_field},
};

use crate::{
    hub::{self, Book, Ear, Told, hub},
    settings::Settings,
    single::Keys,
    words::w,
    write::people,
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

/// The addresses that mail goes from, for an account whose server has no list
/// of them.
struct WriteFrom {
    key: String,
    field: Child<TextField>,
    scroll: ScrollHandle,
    wrong: Option<String>,
}

impl WriteFrom {
    fn done(&mut self, cx: &mut Cx<Self>) {
        let (all, rest) = people::read(self.field.read(cx).text());
        if !rest.is_empty() {
            self.wrong = Some(say!("“{}” isn’t an address.", rest));
            self.field.focus(cx);
            return cx.invalidate();
        }
        hub::write_from(self.key.clone(), all);
        cx.close_window();
    }
}

impl View for WriteFrom {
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
        let p = theme::palette();
        let least = button_width(&w("Cancel"), false).max(button_width(&w("Done"), false));
        let buttons = div()
            .mt(px(m::TIGHT))
            .flex()
            .justify_end()
            .gap(px(m::SPACING))
            .child(Button::new(w("Cancel")).id("cancel").min_width(least).on_click(cx.listener(|_: &mut WriteFrom, _: &ClickEvent, cx| cx.close_window())))
            .child(Button::new(w("Done")).id("done").default(true).min_width(least).on_click(cx.listener(|v: &mut WriteFrom, _: &ClickEvent, cx| v.done(cx))));
        let said = |text: SharedString| StringView::new(text).wrap(true);
        // (Room for five.)
        const HIGH: f32 = 96.0;
        let focused = self.field.is_focused(cx);
        let all = |v: &mut WriteFrom, _: &MouseDownEvent, cx: &mut Cx<WriteFrom>| {
            v.field.focus(cx);
            v.field.update(cx, |f, cx| f.caret_to_end(cx));
        };
        let text = div().min_h(px(HIGH - 4.0)).flex().flex_col().px(px(m::TEXT_INSET)).py(px(3.0)).child(&self.field).child(div().flex_1().on_mouse_down(MouseButton::Left, cx.listener(all)));
        let field = div().w_full().h(px(HIGH)).child(ScrollView::new(&self.scroll).auto_hide(true).focused(focused).background(p.document_background).child(text));
        let note = match &self.wrong {
            Some(e) => said(e.clone().into()).bold(true),
            None => said(w("Your mail server decides which of these it sends for you.")).dim(true),
        };
        form(cx).child(said(w("One address on each line, with the name that people see before it."))).child(field).child(note).child(buttons).into_element()
    }
}

/// Asks which addresses mail goes from.
pub fn write_from(key: String, now: Vec<Address>) {
    open(w("Addresses to Write From"), 400.0, move |cx| {
        let scroll = ScrollHandle::new();
        let text = now.iter().map(|a| if a.name.is_empty() { a.email.clone() } else { format!("{} <{}>", a.name, a.email) }).collect::<Vec<_>>().join("\n");
        let field = text_field(cx, |f| f.name(w("Addresses to Write From")).hint(w("Your Name <you@example.org>")).multiline(false).with_text(text).scrolled_by(&scroll));
        cx.subscribe(&field, |v: &mut WriteFrom, e: &TextFieldEvent, cx| {
            if matches!(e, TextFieldEvent::Changed) {
                v.wrong = None;
                cx.invalidate();
            }
        });
        field.update(cx, |f, cx| f.caret_to_end(cx));
        field.focus(cx);
        WriteFrom { key, field, scroll, wrong: None }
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
        let text = if self.with && !self.link.is_empty() { format!("{title} // {}", self.link) } else { title };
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
        // (Not every provider has a page to link to.)
        let link = (!self.link.is_empty()).then_some(link);
        form(cx).child(TextControl::new(cx, &self.field)).child(StringView::new(said).small(true).dim(self.wrong.is_none()).wrap(true)).children(link).child(buttons).into_element()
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
        let all: Vec<(String, i64)> = self.book.accounts.iter().flat_map(|a| a.waiting.refused.iter().map(|r| (a.key.clone(), r.n))).collect();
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
        let (several, at) = (self.book.several(), self.book.at_some(|a| !a.waiting.refused.is_empty()));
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
                let why = if r.why == "?" { say!("{} didn’t say why.", a.at) } else { say!("The answer of {}: {}", a.at, r.why) };
                list = list.child(
                    div().w_full().flex().flex_col().child(StringView::new(title).bold(true).cut(true)).child(StringView::new(said).wrap(true)).child(StringView::new(why).dim(true).wrap(true)),
                );
            }
        }
        let list: Element = if n > 4 { div().h(px(220.0)).w_full().child(ScrollView::new(&self.scroll).background(p.panel_background).child(list)).into_element() } else { list.into_element() };
        form(cx)
            .child(
                StringView::new(if n == 1 {
                    say!("{} refused this change. Until you choose, your mail shows it as done.", at)
                } else {
                    say!("{} refused these changes. Until you choose, your mail shows them as done.", at)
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
                            .tip(say!("Your mail shows again as {} has it", at))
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

/// The keys and what they do.
struct SingleKeys;

impl View for SingleKeys {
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
        let now = Settings::shared().keys;
        let lines = now.lines();
        let (a, b) = lines.split_at(lines.len().div_ceil(2));
        let said = match now {
            Keys::Gmail => w("These keys work while you aren’t typing. They follow Gmail’s own."),
            Keys::Spark => w("These keys work while you aren’t typing. They follow Spark’s own."),
        };
        let choice = Keys::ALL.into_iter().map(|k| {
            RadioButton::new(w(k.name()), k == now).id(format!("keys-{}", k.word())).on_select(cx.listener(move |_: &mut SingleKeys, _: &(), cx| {
                let mut s = Settings::shared();
                s.keys = k;
                s.save();
                cx.invalidate();
            }))
        });
        let choice: Vec<_> = choice.collect();
        form(cx)
            .child(div().flex().flex_row().gap(px(m::WINDOW_INSET)).children(choice))
            .child(StringView::new(said).wrap(true))
            .child(div().mt(px(m::TIGHT)).flex().flex_row().gap(px(m::WINDOW_INSET * 2.0)).child(half(a, 48.0)).child(half(b, 62.0)))
            .child(
                div().mt(px(m::SPACING)).flex().justify_end().child(Button::new(w("Done")).id("done").default(true).on_click(cx.listener(|_: &mut SingleKeys, _: &ClickEvent, cx| cx.close_window()))),
            )
            .into_element()
    }
}

pub fn keys() {
    open(w("Single Keys"), 520.0, |_| SingleKeys);
}

pub fn about(cx: &mut WindowCx) {
    let said = format!("Mailroom {}\n\n{}", crate::version(), w("A mail client for Gmail, Fastmail and IMAP. It wasn’t made by Google, Fastmail or the makers of Olo."));
    open_alert(cx, &say!("About {}", "Mailroom"), crate::APP_ID, &said, &[&w("OK")], |_, _| {});
}
