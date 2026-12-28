//! The card of someone who wrote, or who got a mail too: a mail to them,
//! where theirs goes, and everything else that can be decided about them.

use std::{cell::RefCell, sync::Arc};

use mailroom_engine::{
    account::Kind,
    clock,
    model::{Address, Group},
    own::Choice,
};
use olo_kit::{
    Bounds, ClickEvent, Corner, Cx, Doer, Element, FocusHandle, InteractiveElement as _, IntoElement as _, KeyDownEvent, Menu, ParentElement as _, Pixels, SharedString, Styled as _, View, WindowCx,
    WindowKind, WindowSpec, canvas, div, metrics as m, point, px, size, style, theme,
    widgets::{Button, CheckBox, StringView},
};

use crate::{
    acts, filters,
    hub::{Book, Ear, Told, hub},
    marks::{self, Mark},
    more, people,
    reader::{self, Shows},
    view::tool,
    words::{self, count, figure, w},
};

type Closer = Box<dyn Fn(&mut WindowCx)>;

thread_local! {
    static KEPT: RefCell<Option<Closer>> = const { RefCell::new(None) };
}

const INSET: f32 = 16.0;
const FACE: f32 = 34.0;
const ROWS: [&str; 4] = ["Goes to", "Pictures", "Notify", "Priority"];

/// How wide the names of the rows are.
fn names() -> f32 {
    ROWS.iter().map(|n| style::text_width_app(&w(n), style::PLAIN_SIZE, &marks::plain()).ceil() + 14.0).fold(76.0, f32::max)
}

/// How wide the card is: its buttons and its rows have room in every language.
fn wide() -> f32 {
    let button = |word: &'static str| Button::new(w(word)).natural_width();
    let first = button("Unsubscribe…").max(button("Accept"));
    let foot = first + button("Block") + 3.0 * m::SPACING;
    let head = button("New Mail") + button("Copy Address").max(button("Copied")) + button("Show All") + 2.0 * m::SPACING;
    let rows = ["As in View", "As for Its Group"].map(|n| Button::new(w(n)).menu().natural_width()).into_iter().fold(0.0, f32::max);
    (2.0 * INSET + foot.max(head).max(names() + rows)).ceil().max(336.0)
}

pub struct Card {
    who: Address,
    account: String,
    book: Arc<Book>,
    /// The group that its last mail is in, and the rule that put it there.
    sorted: Option<(Group, i64)>,
    /// How much came in a year, and how much of it was read.
    came: Option<(usize, usize)>,
    /// Whether Gmail itself throws their mail away. None: it isn't known.
    there: Option<bool>,
    /// Commands for the window that it belongs to.
    does: Box<dyn Fn(String)>,
    /// It is who wrote the mail that shows, and not the person's own address.
    wrote: bool,
    mine: bool,
    copied: bool,
    focus: FocusHandle,
    high: f32,
    _ear: Ear,
}

pub enum Msg {
    Told(Told),
    Came(usize, usize, Address, Option<(Group, i64)>),
    There(Option<bool>),
}

/// A line of who it is.
const LINE: f32 = 18.0;

/// Opens the card under what was clicked, or at the right of the window under
/// its header.
pub fn open<V: Shows>(v: &mut V, who: Address, under: Option<Bounds<Pixels>>, cx: &mut Cx<V>) {
    if let Some(close) = KEPT.take() {
        close(cx);
    }
    let account = v.one().map(|o| o.id.account.to_string()).unwrap_or_default();
    let sorted = v.reader_ref().conv.as_ref().and_then(|c| c.messages.iter().rev().find(|m| m.line.from.email == who.email)).map(|m| (m.line.group, m.line.rule));
    let card = wide();
    let right = (f32::from(cx.viewport_size().width) - card - 14.0).max(8.0);
    let (x, y) = match under {
        Some(b) => (f32::from(b.left()).min(right).max(8.0), f32::from(b.bottom()) + 4.0),
        None => (right, olo_kit::menu::BAR_HEIGHT + crate::view::HEADER + reader::BAR + 6.0),
    };
    let anchor = Bounds { origin: point(px(x.round()), px(y.round())), size: size(px(1.0), px(1.0)) };
    let wrote = v.one().and_then(|o| o.who).is_some_and(|w| w.email == who.email);
    let spec = WindowSpec { kind: WindowKind::Popup { parent: cx.window_id(), anchor, corner: Corner::TopLeft, offset: point(px(0.0), px(0.0)) }, ..WindowSpec::new(w("Sender"), card, 300.0) };
    let (book, doer): (_, Doer<V>) = (v.book(), cx.doer());
    let mine = book.accounts.iter().any(|a| a.email.eq_ignore_ascii_case(&who.email));
    let window = cx.open_window_here(spec, move |cx| {
        let messenger = cx.messenger();
        let (to, email, of) = (messenger.clone(), who.email.clone(), account.clone());
        hub().read(move |desk| {
            let since = clock::now().checked_sub(jiff::Span::new().years(1)).map_or(0, |z| z.timestamp().as_millisecond());
            let mut came = (0, 0);
            for s in &desk.stores {
                let (n, read) = s.1.mail_of(&email, since).unwrap_or_default();
                came = (came.0 + n, came.1 + read);
            }
            // (Opened from a letter in the list, it knows the address only.)
            let last = desk.store(&of).and_then(|s| s.last_of(&email).ok()?).or_else(|| desk.stores.iter().find_map(|s| s.1.last_of(&email).ok()?));
            let who = last.as_ref().map_or_else(|| Address::new("", &email), |l| l.from.clone());
            to.send(Msg::Came(came.0, came.1, who, last.map(|l| (l.group, l.rule))));
        });
        let focus = FocusHandle::new();
        focus.focus(cx);
        let does = move |c: String| _ = doer.run(move |v: &mut V, cx| v.does(&c, cx));
        let card = Card {
            who,
            account,
            book,
            sorted,
            came: None,
            there: None,
            does: Box::new(does),
            wrote,
            mine,
            copied: false,
            focus,
            high: 0.0,
            _ear: hub().listen(move |t| _ = messenger.send(Msg::Told(t))),
        };
        card.ask(cx);
        card
    });
    if let Some(window) = window {
        KEPT.set(Some(Box::new(move |cx| window.close(cx))));
    }
}

impl Card {
    fn choice(&self) -> Choice {
        self.book.choices.senders.get(&self.who.email).cloned().unwrap_or_default()
    }

    /// Asks Gmail about a sender who is blocked here.
    fn ask(&self, cx: &Cx<Self>) {
        if self.choice().is_blocked() && self.book.may(&self.account) {
            let messenger = cx.messenger();
            filters::blocked_there(&self.account, self.who.email.clone(), move |there| _ = messenger.send(Msg::There(there)));
        }
    }

    fn set(&self, f: impl FnOnce(&mut Choice)) {
        let (email, mut c) = (self.who.email.clone(), self.choice());
        f(&mut c);
        hub().choose(move |own| own.choose(&email, &c));
    }

    fn say(&self, command: String, cx: &mut Cx<Self>) {
        (self.does)(command);
        cx.close_window();
    }

    fn row(&self, name: SharedString, of: Element) -> Element {
        let line = canvas(|g, b| style::hline(g, b.left(), b.right(), b.top(), marks::ruled(&theme::palette(), theme::palette().document_background))).paint_key(41).absolute().inset_0();
        div().relative().w_full().h(px(36.0)).flex().flex_row().items_center().child(line).child(div().w(px(names())).flex_shrink_0().child(StringView::new(name).dim(true))).child(of).into_element()
    }

    /// A button with what it is now, and the others in its menu.
    fn one_of(&self, id: &'static str, now: SharedString, all: Vec<(SharedString, String, bool)>, cx: &Cx<Self>) -> Element {
        let open = cx.listener(move |_: &mut Card, e: &ClickEvent, cx| {
            let mut menu = Menu::new("");
            for (name, command, on) in &all {
                if command.is_empty() {
                    menu = menu.separator();
                } else {
                    menu = menu.item(name.clone(), command.clone()).checked(*on);
                }
            }
            let me = cx.view_ref();
            olo_kit::menu::context_menu(cx, menu, e.position(), move |c, cx| {
                let c = c.to_owned();
                me.update(cx, move |v: &mut Card, cx| _ = v.command(&c, cx));
            });
        });
        Button::new(now.clone()).id(id).menu().agent_value(now).on_click(open).into_element()
    }
}

impl View for Card {
    type Message = Msg;

    fn message(&mut self, m: Msg, cx: &mut Cx<Self>) {
        match m {
            Msg::Told(Told::Book(b)) => self.book = b,
            Msg::Told(Told::Filters) => return self.ask(cx),
            Msg::Told(_) => return,
            Msg::There(there) => self.there = there,
            Msg::Came(n, read, who, sorted) => {
                self.came = Some((n, read));
                self.sorted = self.sorted.or(sorted);
                if self.who.name.is_empty() {
                    self.who = who;
                }
            }
        }
        cx.invalidate();
    }

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        let (name, rest) = command.split_once(':').unwrap_or((command, ""));
        let three = match rest {
            "always" => Some(true),
            "never" => Some(false),
            _ => None,
        };
        match name {
            "close" => cx.close_window(),
            "group" => {
                let to = acts::kind_of(rest);
                self.set(|c| c.group = to);
            }
            "pictures" => self.set(|c| c.pictures = three),
            "notify" => self.set(|c| c.notify = three),
            "priority" => self.set(|c| c.priority ^= true),
            "unsubscribe" => self.say("unsubscribe".into(), cx),
            "new-mail" => self.say(format!("new-mail:{}", self.who.email), cx),
            "copy" => {
                olo_kit::clipboard::write(olo_kit::ClipboardItem::new_string(self.who.email.clone()));
                self.copied = true;
            }
            "all" => self.say(format!("go:search:from:{} ", self.who.email), cx),
            "accept" | "block" | "unblock" | "block-there" | "unblock-there" => self.say(format!("{name}:{}", self.who.email), cx),
            _ => return false,
        }
        cx.invalidate();
        true
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let p = theme::palette();
        let c = self.choice();
        let ring = self.book.account(&self.account).filter(|_| self.book.several()).map(|a| marks::account(a.colour, p.document_background));
        let who = self.who.clone();
        let key = style::key((&who.email, &who.name, ring));
        let face = canvas(move |g, b| people::face(g, b.center(), FACE, &who, ring, &theme::palette())).paint_key(key).w(px(FACE + 6.0)).h(px(FACE + 6.0)).flex_shrink_0();
        let mut names = div().flex_1().min_w_0().flex().flex_col().child(StringView::new(self.who.shown().to_owned()).bold(true).height(LINE).cut(true));
        if !self.who.name.is_empty() {
            names = names.child(StringView::new(self.who.email.clone()).dim(true).height(LINE).cut(true));
        }
        let head = div().w_full().flex().flex_row().items_center().gap(px(10.0)).child(face).child(names).child(tool(
            "close",
            w("Close"),
            Mark::Cross,
            cx.listener(|v: &mut Card, _: &ClickEvent, cx| _ = v.command("close", cx)),
        ));
        let came = match self.came {
            None => String::new(),
            Some((0, _)) => w("Nothing from this address in a year.").into(),
            // (What the copy knows is whether it was read.)
            Some((n, 0)) => count(n, "1 mail in a year. You didn’t open it.", "{n} mails in a year. You opened none."),
            Some((n, read)) if n == read => count(n, "1 mail in a year. You opened it.", "{n} mails in a year. You opened all of them."),
            Some((n, read)) => say!("{} mails in a year. You opened {}.", figure(n), figure(read)),
        };
        let rules = self.sorted.map(|s| s.0);
        let group = c.group.or(rules).unwrap_or(Group::People);
        let mut groups: Vec<(SharedString, String, bool)> =
            Group::ALL.into_iter().filter(|g| !matches!(g, Group::Priority | Group::Invitations)).map(|g| (acts::kind(g), format!("group:{}", acts::kind_word(g)), c.group == Some(g))).collect();
        groups.push(("".into(), String::new(), false));
        groups.push((w("As the Rules Have It"), "group:rules".into(), c.group.is_none()));
        let three = |word: &str, now: Option<bool>, usual: &'static str| -> Vec<(SharedString, String, bool)> {
            [("Always", "always", Some(true)), ("Never", "never", Some(false)), (usual, "usual", None)].into_iter().map(|(n, r, is)| (w(n), format!("{word}:{r}"), now == is)).collect()
        };
        let said = |now: Option<bool>, usual: &'static str| match now {
            Some(true) => w("Always"),
            Some(false) => w("Never"),
            None => w(usual),
        };
        let does = |command: &'static str| cx.listener(move |v: &mut Card, _: &ClickEvent, cx| _ = v.command(command, cx));
        let may = !self.book.read_only;
        let mut all = div()
            .w_full()
            .p(px(INSET))
            .flex()
            .flex_col()
            .on_bounds_changed(cx.listener(|v: &mut Card, b: &Bounds<Pixels>, cx| {
                let high = f32::from(b.size.height).ceil();
                if (v.high - high).abs() > 0.5 {
                    v.high = high;
                    cx.resize_window(size(px(wide()), px(high)));
                }
            }))
            .child(head)
            .child(div().mt(px(8.0)).mb(px(10.0)).child(StringView::new(came).dim(true).wrap(true)))
            .child(
                div()
                    .mb(px(12.0))
                    .flex()
                    .flex_row()
                    .gap(px(m::SPACING))
                    .child(Button::new(w("New Mail")).id("new-mail").enabled(may).on_click(does("new-mail")))
                    .child(Button::new(w(if self.copied { "Copied" } else { "Copy Address" })).id("copy").on_click(does("copy")))
                    .child(Button::new(w("Show All")).id("all").on_click(does("all"))),
            );
        if self.mine {
            // (Nothing to decide about oneself.)
        } else if c.is_blocked() {
            all = all.child(div().mb(px(8.0)).child(StringView::new(w("Blocked. What this sender writes goes to Trash.")).wrap(true)));
            if self.book.may(&self.account) && Kind::of(&self.account) == Kind::Google {
                let on = self.there == Some(true);
                let too = CheckBox::new(w("Block in Gmail too"), on)
                    .id("block-there")
                    .enabled(self.there.is_some())
                    .tip(w("Gmail then does it by itself, also when this computer is off"))
                    .on_toggle(cx.listener(move |v: &mut Card, _: &bool, cx| _ = v.command(if on { "unblock-there" } else { "block-there" }, cx)));
                all = all.child(div().mb(px(12.0)).child(too));
            }
            all = all.child(div().flex().flex_row().gap(px(m::SPACING)).child(Button::new(w("Unblock")).id("unblock").default(true).enabled(may).on_click(does("unblock"))));
        } else {
            let priority = CheckBox::new(w("On top of the inbox"), c.priority).id("priority").on_toggle(cx.listener(|v: &mut Card, _: &bool, cx| _ = v.command("priority", cx)));
            all = all
                .child(self.row(w(ROWS[0]), self.one_of("group", acts::kind(group), groups, cx)))
                .child(self.row(w(ROWS[1]), self.one_of("pictures", said(c.pictures, "As in View"), three("pictures", c.pictures, "As in View"), cx)))
                .child(self.row(w(ROWS[2]), self.one_of("notify", said(c.notify, "As for Its Group"), three("notify", c.notify, "As for Its Group"), cx)))
                .child(self.row(w(ROWS[3]), priority.into_element()));
            if let Some((g, rule)) = self.sorted.filter(|_| c.group.is_none()) {
                all = all.child(div().mt(px(4.0)).child(StringView::new(words::fill(w(more::why(rule, g)), &[&acts::kind(g)])).small(true).dim(true).wrap(true)));
            }
            let lets = !c.is_let_in() && self.sorted.is_some_and(|s| s.1 != 2);
            let mut buttons = div().mt(px(12.0)).flex().flex_row().gap(px(m::SPACING));
            if let Some(at) = c.unsubscribed {
                all = all.child(div().mt(px(4.0)).child(StringView::new(say!("You left its list on {}.", words::date(at))).small(true).dim(true).wrap(true)));
            } else if self.wrote && self.sorted.is_some_and(|s| matches!(s.0, Group::Newsletters | Group::Notifications)) {
                buttons = buttons.child(Button::new(w("Unsubscribe…")).id("unsubscribe").on_click(does("unsubscribe")));
            } else if lets {
                buttons = buttons.child(Button::new(w("Accept")).id("accept").on_click(does("accept")));
            }
            buttons = buttons.child(div().flex_1()).child(Button::new(w("Block")).id("block").enabled(may).on_click(does("block")));
            all = all.child(buttons);
        }
        let edge = canvas(|g, b| style::frame_rect(g, style::snap(g, b), marks::line(&theme::palette()))).paint_key(3).absolute().inset_0();
        let focus = self.focus.clone();
        div()
            .size_full()
            .relative()
            .font_family(style::UI_FONT)
            .text_size(px(style::PLAIN_SIZE))
            .line_height(olo_kit::relative(style::LINE_HEIGHT))
            .text_color(style::c(p.document_text))
            .bg(style::c(p.document_background))
            .track_focus(&focus)
            .on_key_down(cx.listener(|_: &mut Card, e: &KeyDownEvent, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.close_window();
                }
            }))
            .child(all)
            .child(edge)
            .into_element()
    }
}
