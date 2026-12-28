//! The window that signs in to Fastmail: the person makes an API token there
//! and types it here. And what is asked before an account goes again.
//!
//! (Fastmail lets nobody in yet through the sign-in in a browser. The program
//! for that is `mailroom_jmap::oauth`.)

use mailroom_engine::{account, account::Kind, clock, guard, ours, provider::Fault};
use mailroom_jmap::{
    Token,
    keys::{self, Whose},
};
use olo_kit::{
    Child, ClickEvent, Cx, Element, IntoElement as _, ParentElement as _, SharedString, Styled as _, View, WindowCx, div, metrics as m, px,
    widgets::{Button, StringView, TextControl, TextField, TextFieldEvent, button_width, open_alert, text_field},
};

use crate::{
    apps, begin, forms,
    hub::{Acc, hub},
    words::{count, w},
};

const WIDE: f32 = 440.0;

/// Asks for a token. `of`: the address it has to be for, when the account is
/// here already or in Olo's list.
struct Add {
    field: Child<TextField>,
    of: Option<String>,
    /// Fastmail is being asked about it.
    busy: bool,
    wrong: Option<String>,
    /// It is kept, and can't do everything.
    kept: bool,
}

pub fn add(of: Option<String>) {
    let title = if of.is_some() { w("API Token for Fastmail") } else { w("Add Fastmail Account") };
    forms::open(title, WIDE, move |cx| {
        let field = text_field(cx, |f| f.name(w("API token")).hint(w("API token")).password(true).no_controls().max_len(1000));
        cx.subscribe(&field, |v: &mut Add, e: &TextFieldEvent, cx| match e {
            TextFieldEvent::Entered => v.done(cx),
            TextFieldEvent::Changed => {
                v.wrong = None;
                cx.invalidate();
            }
            _ => {}
        });
        field.focus(cx);
        Add { field, of, busy: false, wrong: None, kept: false }
    });
}

/// Keeps the token when it opens the mail of the right account. False: it
/// changes mail there and sends none, which the person may not know.
fn sign_in(token: &Token, of: Option<&str>) -> Result<bool, String> {
    let Whose { address, read_only, sends } = keys::whose(token).map_err(|f| why(&f))?;
    if let Some(of) = of.filter(|of| !of.eq_ignore_ascii_case(&address)) {
        return Err(say!("This token is for {}. Mailroom needs one for {}.", address, of));
    }
    let failed = |e: String| say!("It didn’t work: {}", e);
    keys::keep(&address, token).map_err(failed)?;
    // (Before it is on the list, so that nothing is tried there that the token
    // doesn't allow.)
    if read_only {
        let key = Kind::Fastmail.key(&address);
        let mut all: Vec<String> = hub().book().accounts.iter().filter(|a| a.is_here()).map(|a| a.key.clone()).collect();
        if !all.contains(&key) {
            all.push(key.clone());
        }
        let kept = hub().wait(move |desk| desk.own().and_then(|o| o.hold(&all, Some(&key), true, guard::read_only(None))).map_err(|e| e.to_string()));
        kept.unwrap_or(Ok(())).map_err(failed)?;
    }
    ours::add(&address, clock::now().timestamp().as_millisecond()).map_err(|e| failed(e.to_string()))?;
    hub().refresh();
    // (One that waited for another token waits no longer.)
    hub().sync_now();
    Ok(sends || read_only)
}

fn why(f: &Fault) -> String {
    match f {
        Fault::SignIn => w("Fastmail doesn’t know this token. Copy it whole, or make a new one.").into(),
        Fault::NotAllowed => w("This token opens no mail. Make a new one, and tick “Email”.").into(),
        Fault::Unreachable(_) | Fault::Server(_) | Fault::Wait(_) => w("Fastmail can’t be reached now.").into(),
        f => say!("It didn’t work: {}", f),
    }
}

impl Add {
    fn done(&mut self, cx: &mut Cx<Self>) {
        if self.kept {
            return cx.close_window();
        }
        let text = self.field.read(cx).text().to_owned();
        if self.busy || text.trim().is_empty() {
            return;
        }
        let Some(token) = keys::typed(&text) else { return self.answered(Err(why(&Fault::SignIn)), cx) };
        (self.busy, self.wrong) = (true, None);
        self.field.update(cx, |f, cx| f.set_enabled(false, cx));
        let (of, doer) = (self.of.clone(), cx.doer());
        let started = std::thread::Builder::new().name("mailroom-fastmail".into()).spawn(move || {
            let done = sign_in(&token, of.as_deref());
            doer.run(move |v: &mut Add, cx| v.answered(done, cx));
        });
        if let Err(e) = started {
            self.answered(Err(e.to_string()), cx);
        }
        cx.invalidate();
    }

    fn answered(&mut self, done: Result<bool, String>, cx: &mut Cx<Self>) {
        self.busy = false;
        match done {
            Ok(all) => {
                self.field.update(cx, |f, cx| f.clear_secret(cx));
                if all {
                    return cx.close_window();
                }
                self.kept = true;
                return cx.invalidate();
            }
            Err(e) => self.wrong = Some(e),
        }
        self.field.update(cx, |f, cx| {
            f.set_enabled(true, cx);
            f.select_all_text(cx);
        });
        self.field.focus(cx);
        cx.invalidate();
    }
}

impl View for Add {
    type Message = ();

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        match command {
            "close" => cx.close_window(),
            "page" => {
                apps::open_page(keys::PAGE);
                // (For who comes back with the token and pastes it.)
                self.field.focus(cx);
            }
            "done" => self.done(cx),
            _ => return false,
        }
        true
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let ready = !self.busy && !self.field.read(cx).text().trim().is_empty();
        let verb = if self.of.is_some() { w("Done") } else { w("Add Account") };
        let least = button_width(&w("Cancel"), false).max(button_width(&verb, false));
        let buttons = div()
            .mt(px(m::TIGHT))
            .flex()
            .justify_end()
            .gap(px(m::SPACING))
            .child(Button::new(w("Cancel")).id("cancel").min_width(least).on_click(cx.listener(|_: &mut Add, _: &ClickEvent, cx| cx.close_window())))
            .child(Button::new(verb).id("done").default(true).enabled(ready).min_width(least).on_click(cx.listener(|v: &mut Add, _: &ClickEvent, cx| v.done(cx))));
        let said = |text: SharedString| StringView::new(text).wrap(true);
        if self.kept {
            let close = Button::new(w("Done")).id("done").default(true).on_click(cx.listener(|_: &mut Add, _: &ClickEvent, cx| cx.close_window()));
            return forms::form(cx)
                .child(said(w("The account is here now. With this token you can read and sort its mail.")))
                .child(said(w("You can’t send with it. For that, make a token that has “Email submission” too, and add it under Accounts… in the menu Mail.")))
                .child(div().mt(px(m::TIGHT)).flex().justify_end().child(close))
                .into_element();
        }
        let first = match &self.of {
            Some(of) => say!("For the mail of {}, Mailroom needs an API token. You make it once, in Fastmail’s settings.", of).into(),
            None => w("For your mail, Mailroom needs an API token. You make it once, in Fastmail’s settings."),
        };
        let page = Button::new(w("Open Fastmail’s Settings")).id("page").on_click(cx.listener(|v: &mut Add, _: &ClickEvent, cx| _ = v.command("page", cx)));
        let now = match (&self.wrong, self.busy) {
            (Some(e), _) => said(e.clone().into()).bold(true),
            (None, true) => said(w("Mailroom asks Fastmail whose token this is…")).dim(true),
            (None, false) => said(w("Mailroom keeps it in your keyring, and sends it to nobody but Fastmail.")).dim(true),
        };
        forms::form(cx)
            .child(said(first))
            .child(said(w("Click “New API token” there. Choose “JMAP” as its type. Tick “Email”, and “Email submission” to send mail too. Then copy the token, and paste it here.")))
            .child(div().flex().child(page))
            .child(TextControl::new(cx, &self.field))
            .child(now)
            .child(buttons)
            .into_element()
    }
}

/// Whether no mail can be sent from this account. The person hears why, and
/// can give it another token.
pub fn sends_none(key: &str, cx: &mut WindowCx) -> bool {
    if begin::cannot(key).is_none() {
        return false;
    }
    let of = account::email(key).to_owned();
    let said = say!("The token for {} is for reading and sorting. Make one in Fastmail’s settings that has “Email submission” too.", of);
    open_alert(cx, &w("Mail Can’t Be Sent"), "warning", &said, &[&w("Cancel"), &w("New Token…")], move |n, _| {
        if *n == Some(1) {
            add(Some(of.clone()));
        }
    });
    true
}

/// Asks before the account goes from this computer.
pub fn remove(a: &Acc, cx: &mut WindowCx) {
    let mut said = say!(
        "The copy of its mail goes from this computer, and so does its token. At Fastmail nothing changes: your mail stays there, and the token works until you remove it in Fastmail’s settings."
    );
    if a.waiting.changes > 0 {
        said = format!("{said}\n\n{}", count(a.waiting.changes, "1 change hasn’t gone to Fastmail yet. It will be lost.", "{n} changes haven’t gone to Fastmail yet. They will be lost."));
    }
    let key = a.key.clone();
    open_alert(cx, &say!("Remove {}", account::email(&a.key)), "warning", &said, &[&w("Cancel"), &w("Remove Account")], move |n, _| {
        if *n == Some(1) {
            hub().sign_out(key.clone());
        }
    });
}
