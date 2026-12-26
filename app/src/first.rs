//! Who has priority: the people whose mail stands on top of the inbox, and
//! those the person writes to most, to choose from. The first start offers
//! them, and View ▸ Groups has a window for it.

use std::{collections::BTreeMap, sync::Arc};

use mailroom_engine::{model::Address, own::Choices};
use olo_kit::{
    ClickEvent, Cx, Element, IntoElement as _, ParentElement as _, ScrollHandle, Styled as _, View, div, metrics as m, px, style,
    widgets::{Button, CheckBox, ScrollView, StringView},
};

use crate::{
    forms,
    hub::{Book, Desk, Ear, Told, hub},
    marks, win,
    words::w,
};

/// So many people are offered who have no priority yet.
const OFFERED: usize = 8;

/// Whom the person writes to most, in all accounts together, and before them
/// who has priority but isn't written to so often.
fn people(desk: &mut Desk, choices: &Choices, most: usize) -> Vec<Address> {
    let mut wrote: BTreeMap<String, (i64, String)> = BTreeMap::new();
    for (_, s) in &desk.stores {
        for (who, n) in s.answered_most(most * 3).unwrap_or_default() {
            let kept = wrote.entry(who.email).or_default();
            kept.0 += n;
            if kept.1.is_empty() {
                kept.1 = who.name;
            }
        }
    }
    let own: Vec<String> = desk.stores.iter().flat_map(|(a, s)| std::iter::once(a.clone()).chain(s.aliases().unwrap_or_default().into_iter().map(|a| a.who.email))).collect();
    let mut all: Vec<_> = wrote.into_iter().filter(|(e, _)| !own.contains(e) && !choices.is_blocked(e)).collect();
    all.sort_by(|a, b| b.1.0.cmp(&a.1.0).then_with(|| a.0.cmp(&b.0)));
    all.truncate(most);
    let offered: Vec<Address> = all.into_iter().map(|(email, (_, name))| Address { name, email }).collect();
    let has = choices.senders.iter().filter(|(e, c)| c.priority && !offered.iter().any(|o| o.email == **e));
    let mut first: Vec<Address> = has
        .map(|(e, _)| {
            let name = desk.stores.iter().find_map(|(_, s)| s.called(e).ok()?).unwrap_or_default();
            Address { name, email: e.clone() }
        })
        .collect();
    first.sort_by_key(|a| a.shown().to_lowercase());
    first.extend(offered);
    first
}

/// Looks who they are, and tells it.
pub fn look(book: &Book, most: usize, then: impl FnOnce(Vec<Address>) + Send + 'static) {
    let choices = book.choices.clone();
    hub().read(move |desk| then(people(desk, &choices, most)));
}

/// A line for each of them, with a tick when they have priority.
pub fn rows(book: &Arc<Book>, all: &[Address], dim: olo_kit::Hsla) -> Element {
    // (The addresses stand below each other.)
    let named = all.iter().map(|a| style::text_width_app(a.shown(), style::PLAIN_SIZE, &marks::plain())).fold(0.0, f32::max).min(200.0).ceil() + 30.0;
    let mut list = div().w_full().flex().flex_col().gap(px(m::TIGHT));
    for who in all {
        let on = book.choices.senders.get(&who.email).is_some_and(|c| c.priority);
        let (book, email) = (book.clone(), who.email.clone());
        let tick = CheckBox::new(who.shown().to_owned(), on).id(format!("first-{}", who.email)).on_toggle(move |on: &bool, _| {
            win::choose(&book, "priority-sender", if *on { "" } else { "no" }, vec![email.clone()], Vec::new());
        });
        let mut row = div().w_full().flex().flex_row().items_center().gap(px(m::SPACING)).child(div().w(px(named)).flex_shrink_0().child(tick));
        if !who.name.is_empty() {
            row = row.child(div().flex_1().min_w_0().child(StringView::new(who.email.clone()).color(dim).cut(true)));
        }
        list = list.child(row);
    }
    list.into_element()
}

struct First {
    book: Arc<Book>,
    /// None: they are being looked up.
    all: Option<Vec<Address>>,
    scroll: ScrollHandle,
    _ear: Ear,
}

enum Msg {
    Told(Told),
    People(Vec<Address>),
}

impl View for First {
    type Message = Msg;

    fn message(&mut self, m: Msg, cx: &mut Cx<Self>) {
        match m {
            Msg::Told(Told::Book(b)) => self.book = b,
            Msg::Told(_) => return,
            Msg::People(all) => self.all = Some(all),
        }
        cx.invalidate();
    }

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        if command == "close" {
            cx.close_window();
        }
        command == "close"
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let p = olo_kit::theme::palette();
        let mut all = forms::form(cx).child(StringView::new(w("Their mail stands on top of the inbox until it’s done, also when you’ve read it.")).wrap(true));
        match &self.all {
            None => all = all.child(StringView::new(w("Looking…")).dim(true)),
            Some(a) if a.is_empty() => {
                all = all.child(StringView::new(w("The people you write to most appear here once Mailroom has your sent mail.")).dim(true).wrap(true));
            }
            Some(a) => {
                let rows = rows(&self.book, a, style::secondary_text(&p));
                all = all.child(if a.len() > 12 { div().h(px(300.0)).w_full().child(ScrollView::new(&self.scroll).background(p.panel_background).child(rows)).into_element() } else { rows });
                all = all.child(StringView::new(w("These are the people you write to most. For anyone else, use the card of the sender.")).small(true).dim(true).wrap(true));
            }
        }
        let done = Button::new(w("Done")).id("done").default(true).on_click(cx.listener(|_: &mut First, _: &ClickEvent, cx| cx.close_window()));
        all.child(div().mt(px(m::TIGHT)).flex().justify_end().child(done)).into_element()
    }
}

/// The window People with Priority.
pub fn open(book: Arc<Book>) {
    forms::open(w("People with Priority"), 400.0, move |cx| {
        let messenger = cx.messenger();
        let to = messenger.clone();
        look(&book, OFFERED, move |all| _ = to.send(Msg::People(all)));
        First { book, all: None, scroll: ScrollHandle::new(), _ear: hub().listen(move |t| _ = messenger.send(Msg::Told(t))) }
    });
}
