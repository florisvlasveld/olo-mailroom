//! Labels themselves: the window for a new one or for another name, and the
//! one that says what becomes of the mail before a label goes. Each asks the
//! provider and waits for it.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use mailroom_engine::{
    Fault, Provider, Role, Store, account, clock,
    labels::{self, No},
    model::Place,
    store::Places,
    sync::Failure,
};
use olo_kit::{
    Child, ClickEvent, Cx, Element, IntoElement as _, Menu, ParentElement as _, SharedString, Styled as _, View, div, metrics as m, px, style,
    widgets::{Button, MenuField, StringView, TextControl, TextField, TextFieldEvent, button_width, divider_for, text_field},
};
use olo_sync::Mutex;

use crate::{
    acts,
    at::spaced,
    forms,
    hub::{Acc, Book, Told, hub},
    settings::Settings,
    view::no_keyring,
    words::{count, w},
};

const WIDE: f32 = 380.0;

/// Labels of one account with another ID now, or none: what a window has open
/// can be one, and what the person chose for each goes along.
#[derive(Debug)]
pub struct Followed {
    pub account: String,
    pub ids: Vec<(String, Option<String>)>,
}

/// Those since the start, in the order in which it was done.
static FOLLOWED: Mutex<Vec<Followed>> = Mutex::new(Vec::new());

/// So many are being changed at this moment. A window that can't find the
/// label it has open waits then for what becomes of it.
static WORKING: AtomicUsize = AtomicUsize::new(0);

/// What became of a label that isn't in the book.
pub enum Became {
    /// It has this ID now.
    Other(String),
    Gone,
    /// That isn't known yet.
    Wait,
}

pub fn became(account: &str, id: &str) -> Became {
    // (In this order: first it is written down, and then the work is over.)
    let working = WORKING.load(Ordering::SeqCst) > 0;
    let mut now = Some(id.to_owned());
    for f in FOLLOWED.lock().unwrap().iter().filter(|f| f.account == account) {
        if let Some((_, new)) = now.as_ref().and_then(|n| f.ids.iter().find(|i| i.0 == *n)) {
            now.clone_from(new);
        }
    }
    match now {
        Some(n) if n != id => Became::Other(n),
        Some(_) if working => Became::Wait,
        _ => Became::Gone,
    }
}

/// Writes down what labels are called now, and lets the settings know, which
/// name them by their ID.
fn follow(key: &str, ids: Vec<(String, Option<String>)>) {
    if ids.is_empty() {
        return;
    }
    let f = Followed { account: key.to_owned(), ids };
    let mut s = Settings::shared();
    if s.follow(&f) {
        s.save();
    }
    FOLLOWED.lock().unwrap().push(f);
}

/// Does something with an account's labels on a thread of its own.
fn away<T: Send + 'static>(key: &str, f: impl FnOnce(&Store, &dyn Provider, i64) -> Result<T, No> + Send + 'static, then: impl FnOnce(Result<T, String>) + Send + 'static) {
    let key = key.to_owned();
    WORKING.fetch_add(1, Ordering::SeqCst);
    let started = std::thread::Builder::new().name("mailroom-labels".into()).spawn(move || {
        let done = Store::open(&account::folder(&account::data(), &key), &key).map_err(No::from).and_then(|s| {
            s.choose(hub().book().choices.clone())?;
            f(&s, &*hub().api(&key), clock::seconds())
        });
        let done = done.map_err(|no| why(&key, &no));
        WORKING.fetch_sub(1, Ordering::SeqCst);
        // (First the windows have what the copy says now.)
        hub().refresh();
        hub().job(move |_| {
            hub().say(Told::Labels);
            then(done);
        });
    });
    if let Err(e) = started {
        WORKING.fetch_sub(1, Ordering::SeqCst);
        tracing::warn!("no thread for the labels: {e}");
    }
}

/// Why it wasn't done.
fn why(key: &str, no: &No) -> String {
    let at = hub().book().at(Some(key));
    match no {
        No::Name => w("This can’t be the name of a label.").into(),
        No::Taken => w("There is a label with this name already.").into(),
        No::Holds => w("There are other labels in it. Delete those first.").into(),
        No::Busy => w("Mailroom is busy with this account. Try again in a minute.").into(),
        No::Failed(Failure::Here(e)) => {
            tracing::warn!("a label: {e}");
            w("Its copy can’t be read").into()
        }
        No::Failed(Failure::There(f)) => match f {
            _ if !hub().book().may(key) => w("Mailroom is read-only now.").into(),
            Fault::SignIn => say!("{} doesn’t accept the sign-in. Sign in again in Integrations.", at),
            Fault::NotAllowed => say!("{} doesn’t allow this for your account.", at),
            f if f.is_ours() => no_keyring(*f == Fault::Locked).into(),
            Fault::Refused(_, said) if !said.is_empty() => say!("The answer of {}: {}", at, said),
            Fault::Refused(..) | Fault::Guarded(_) | Fault::Unknown => say!("{} refused it and didn’t say why.", at),
            Fault::Wait(_) => say!("{} wants a pause. Try again in a minute.", at),
            _ => say!("{} can’t be reached now.", at),
        },
    }
}

/// Makes one, and tells its ID.
pub fn make(key: &str, name: String, then: impl FnOnce(Result<String, String>) + Send + 'static) {
    away(key, move |s, api, now| labels::make(s, api, &name, now).map(|p| p.id), then);
}

/// An account whose labels can be changed now.
fn may(book: &Book, key: &str) -> bool {
    book.may(key) && book.account(key).is_some_and(|a| a.allowed && !a.places.all.is_empty())
}

/// The account that a new label is for, when nothing says which.
pub fn usual(book: &Book) -> Option<String> {
    book.ready().find(|a| may(book, &a.key)).map(|a| a.key.clone())
}

fn find<'a>(places: &'a Places, id: &str) -> Option<&'a Place> {
    places.all.iter().map(|p| &p.1).find(|p| p.id == id)
}

/// What can be done to a label itself, in a menu.
pub fn items(book: &Book, menu: Menu, key: &str, id: &str) -> Menu {
    let Some(a) = book.account(key) else { return menu };
    let Some(p) = find(&a.places, id) else { return menu };
    let (word, name, free) = (crate::settings::label_word(key, id), spaced(&p.name), may(book, key) && labels::is_free(&a.places, p));
    menu.item(say!("Rename “{}”…", name), format!("rename-label:{word}")).enabled(free).item(say!("Delete “{}”…", name), format!("delete-label:{word}")).enabled(free)
}

/// The item for a new one: in the account `key`, or in the label `id` of it.
pub fn new_item(book: &Book, menu: Menu, key: Option<&str>, id: Option<&str>) -> Menu {
    let word = match (key, id) {
        (Some(k), Some(i)) => format!("new-label:{}", crate::settings::label_word(k, i)),
        (Some(k), None) => format!("new-label:{k}"),
        _ => "new-label".into(),
    };
    menu.item(w("New Label…"), word).english("New Label…").enabled(key.map_or_else(|| usual(book).is_some(), |k| may(book, k)))
}

/// A command about labels themselves, from any window.
pub fn command(book: &Arc<Book>, name: &str, rest: &str) -> bool {
    let (key, id) = rest.split_once('/').map_or((rest, None), |(k, i)| (k, Some(i)));
    let label = || book.account(key).filter(|_| may(book, key)).and_then(|a| find(&a.places, id?).filter(|p| labels::is_free(&a.places, p)).cloned());
    match name {
        "new-label" => {
            let key = if key.is_empty() { usual(book) } else { Some(key.to_owned()).filter(|k| may(book, k)) };
            let Some(key) = key else { return false };
            // (Not in one of Mailroom's own.)
            let above = id.filter(|i| book.account(&key).and_then(|a| find(&a.places, i)).is_some_and(|p| p.role == Role::Own));
            new(key, above.map(str::to_owned), None);
            true
        }
        "rename-label" => label().map(|p| rename(key.to_owned(), p)).is_some(),
        "delete-label" => label().map(|p| delete(key.to_owned(), p)).is_some(),
        _ => false,
    }
}

/// What is done with a new one: it hears its ID.
type Then = Box<dyn FnOnce(&str) + Send>;

/// Asks for the name of a new one. With `then` it is for mail of this
/// account.
pub fn new(key: String, above: Option<String>, then: Option<Then>) {
    forms::open(w("New Label"), WIDE, move |cx| Form::new(cx, key, None, above, then));
}

fn rename(key: String, p: Place) {
    forms::open(w("Rename Label"), WIDE, move |cx| Form::new(cx, key, Some(p), None, None));
}

fn delete(key: String, p: Place) {
    forms::open(w("Delete Label"), WIDE, move |cx| {
        let doer = cx.doer();
        let (id, holds) = (p.id.clone(), hub().book().account(&key).is_some_and(|a| labels::holds(&a.places, &p)));
        let mut v = Goes { key: key.clone(), name: spaced(&p.name), id: p.id, folder: p.alone, now: Now::Looks };
        if holds {
            v.now = Now::Wrong(why(&key, &No::Holds));
        } else {
            away(
                &key,
                move |s, api, now| labels::alone_in(s, api, &id, now),
                move |n| {
                    doer.run(move |v: &mut Goes, cx| {
                        v.now = n.map_or_else(Now::Wrong, Now::Asks);
                        cx.invalidate();
                    });
                },
            );
        }
        v
    });
}

// ---- A name ----

struct Form {
    key: String,
    /// This one gets another name. None: a new one.
    was: Option<Place>,
    /// The ID of the one that it goes into.
    above: Option<String>,
    then: Option<Then>,
    book: Arc<Book>,
    field: Child<TextField>,
    busy: bool,
    wrong: Option<String>,
}

fn last(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

impl Form {
    fn new(cx: &mut Cx<Form>, key: String, was: Option<Place>, above: Option<String>, then: Option<Then>) -> Form {
        // (As long as Gmail takes them.)
        let field = text_field(cx, |f| f.name(w("Name")).max_len(200));
        if let Some(p) = &was {
            let name = last(&p.name).to_owned();
            field.update(cx, |f, cx| {
                f.set_text(&name, cx);
                f.select_all_text(cx);
            });
        }
        cx.subscribe(&field, |v: &mut Form, e: &TextFieldEvent, cx| match e {
            TextFieldEvent::Entered => v.done(cx),
            TextFieldEvent::Changed => {
                v.wrong = None;
                cx.invalidate();
            }
            _ => {}
        });
        field.focus(cx);
        Form { key, was, above, then, book: hub().book(), field, busy: false, wrong: None }
    }

    fn account(&self) -> Option<&Arc<Acc>> {
        self.book.account(&self.key)
    }

    /// The name as it is typed, when it can be one.
    fn name(&self, cx: &Cx<Self>) -> Option<String> {
        let name = labels::tidy(self.field.read(cx).text())?;
        // (A slash would put it in another one. That isn't another name.)
        (self.was.is_none() || !name.contains('/')).then_some(name)
    }

    fn done(&mut self, cx: &mut Cx<Self>) {
        let Some(name) = self.name(cx).filter(|_| !self.busy) else { return };
        (self.busy, self.wrong) = (true, None);
        let (key, doer) = (self.key.clone(), cx.doer());
        match &self.was {
            Some(p) => {
                let id = p.id.clone();
                let does = move |s: &Store, api: &dyn Provider, now| {
                    let (_, pairs) = labels::rename(s, api, &id, &name, now)?;
                    follow(&key, pairs.into_iter().map(|(old, new)| (old, Some(new))).collect());
                    Ok(())
                };
                away(&self.key, does, move |done| _ = doer.run(move |v: &mut Form, cx| v.over(done, cx)));
            }
            None => {
                let above = self.above.as_ref().and_then(|i| Some(find(&self.account()?.places, i)?.name.clone()));
                let whole = above.map_or_else(|| name.clone(), |a| format!("{a}/{name}"));
                let then = self.then.take();
                make(&self.key, whole, move |done| {
                    // (It comes back when this has to be tried again.)
                    let (done, then) = match (done, then) {
                        (Ok(id), Some(f)) => {
                            f(&id);
                            (Ok(()), None)
                        }
                        (done, then) => (done.map(|_| ()), then),
                    };
                    doer.run(move |v: &mut Form, cx| {
                        v.then = then;
                        v.over(done, cx);
                    });
                });
            }
        }
        cx.invalidate();
    }

    fn over(&mut self, done: Result<(), String>, cx: &mut Cx<Self>) {
        self.busy = false;
        match done {
            Ok(()) => cx.close_window(),
            Err(e) => self.wrong = Some(e),
        }
        cx.invalidate();
    }
}

/// The buttons of one of these windows.
fn buttons<V: View>(cx: &Cx<V>, verb: Option<(SharedString, bool)>, close: SharedString, does: impl Fn(&mut V, &mut Cx<V>) + 'static) -> Element {
    let least = verb.iter().map(|v| button_width(&v.0, false)).fold(button_width(&close, false), f32::max);
    let shut = Button::new(close).id("cancel").min_width(least).on_click(cx.listener(|_: &mut V, _: &ClickEvent, cx| cx.close_window()));
    let row = div().mt(px(m::TIGHT)).flex().justify_end().gap(px(m::SPACING)).child(shut);
    match verb {
        Some((verb, ready)) => row.child(Button::new(verb).id("done").default(true).enabled(ready).min_width(least).on_click(cx.listener(move |v: &mut V, _: &ClickEvent, cx| does(v, cx)))),
        None => row,
    }
    .into_element()
}

/// What such a window says, in as much room as two lines need: so it doesn't
/// jump when it says something else.
fn says(said: impl Into<SharedString>, wrong: bool) -> Element {
    let line = style::PLAIN_SIZE * style::LINE_HEIGHT;
    div().min_h(px((2.0 * line).ceil())).child(StringView::new(said).dim(!wrong).bold(wrong).wrap(true)).into_element()
}

impl View for Form {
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
        let ready = !self.busy && self.name(cx).is_some_and(|n| self.was.as_ref().is_none_or(|p| last(&p.name) != n));
        let at = self.account().map(|a| a.at.clone()).unwrap_or_default();
        let divider = divider_for(&[&w("Name:"), &w("Account:"), &w("In:")]);
        let mut all = forms::form(cx).child(TextControl::new(cx, &self.field).label(w("Name:")).divider(divider));
        // (For mail it is one of the account that has the mail.)
        let others: Vec<(String, SharedString)> = self.book.ready().filter(|a| may(&self.book, &a.key)).map(|a| (a.key.clone(), a.name.clone().into())).collect();
        if self.was.is_none() && self.then.is_none() && self.book.several() && !others.is_empty() {
            let now = others.iter().position(|a| a.0 == self.key).unwrap_or(0);
            let (keys, names): (Vec<String>, Vec<SharedString>) = others.into_iter().unzip();
            all = all.child(MenuField::new("account", names, now).label(w("Account:")).divider(divider).on_change(cx.listener(move |v: &mut Form, n: &usize, cx| {
                // (Not while the provider is asked about the first.)
                if let Some(k) = keys.get(*n).filter(|k| **k != v.key && !v.busy) {
                    (v.key, v.above, v.wrong) = (k.clone(), None, None);
                    cx.invalidate();
                }
            })));
        }
        if self.was.is_none() {
            let (mut ids, mut names) = (vec![None], vec![w("No Other Label")]);
            for (_, p) in acts::labels(&self.book, &self.key) {
                ids.push(Some(p.id.clone()));
                names.push(spaced(&p.name).into());
            }
            let now = ids.iter().position(|i| *i == self.above).unwrap_or(0);
            all = all.child(MenuField::new("above", names, now).label(w("In:")).divider(divider).on_change(cx.listener(move |v: &mut Form, n: &usize, cx| {
                if !v.busy {
                    (v.above, v.wrong) = (ids.get(*n).cloned().flatten(), None);
                }
                cx.invalidate();
            })));
        }
        let said = match (&self.wrong, self.busy, &self.was) {
            (Some(e), ..) => e.clone(),
            (_, true, _) => say!("Asking {}…", at),
            (_, _, Some(_)) => say!("It changes at {} too, for all your mail programs.", at),
            (_, _, None) => say!("It is made at {} too, for all your mail programs.", at),
        };
        let verb = if self.was.is_some() { w("Rename") } else { w("Make") };
        all.child(says(said, self.wrong.is_some())).child(buttons(cx, Some((verb, ready)), w("Cancel"), |v: &mut Form, cx| v.done(cx))).into_element()
    }
}

// ---- One that goes ----

/// How far it is.
enum Now {
    /// What would become of its mail is being looked at.
    Looks,
    /// So many mails are in it and nowhere else.
    Asks(usize),
    Goes,
    Wrong(String),
}

struct Goes {
    key: String,
    id: String,
    name: String,
    /// All that is in it is nowhere else.
    folder: bool,
    now: Now,
}

impl Goes {
    fn done(&mut self, cx: &mut Cx<Self>) {
        if !matches!(self.now, Now::Asks(_)) {
            return;
        }
        self.now = Now::Goes;
        let (key, id, doer) = (self.key.clone(), self.id.clone(), cx.doer());
        let does = move |s: &Store, api: &dyn Provider, now| {
            labels::delete(s, api, &id, now)?;
            follow(&key, vec![(id, None)]);
            Ok(())
        };
        away(&self.key, does, move |done| {
            doer.run(move |v: &mut Goes, cx| {
                match done {
                    Ok(()) => cx.close_window(),
                    Err(e) => v.now = Now::Wrong(e),
                }
                cx.invalidate();
            });
        });
        cx.invalidate();
    }
}

impl View for Goes {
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
        let said: SharedString = match &self.now {
            Now::Looks => w("Mailroom looks at the mail in it…"),
            Now::Asks(0) if self.folder => w("There is no mail in it."),
            Now::Asks(0) => w("Its mail stays where it is, without this label."),
            Now::Asks(n) => count(*n, "1 mail is nowhere else. It goes to the archive. No mail is deleted.", "{n} mails are nowhere else. They go to the archive. No mail is deleted.").into(),
            Now::Goes => w("Its mail comes out of it first…"),
            Now::Wrong(e) => e.clone().into(),
        };
        let wrong = matches!(self.now, Now::Wrong(_));
        let verb = (!wrong).then(|| (w("Delete"), matches!(self.now, Now::Asks(_))));
        forms::form(cx)
            .child(StringView::new(say!("Delete the label “{}”?", self.name)).bold(true).wrap(true))
            .child(says(said, false))
            .child(buttons(cx, verb, if wrong { w("OK") } else { w("Cancel") }, |v: &mut Goes, cx| v.done(cx)))
            .into_element()
    }
}
