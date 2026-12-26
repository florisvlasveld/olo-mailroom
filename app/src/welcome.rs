//! The page with the accounts: what Mailroom has of each, how far back it
//! keeps mail here, and what is left to do. It shows at first, and from
//! Mail ▸ Accounts….

use std::sync::Arc;

use mailroom_engine::own::PERIODS;
use olo_kit::{
    ClickEvent, Cx, Element, IntoElement as _, Menu, ParentElement as _, SharedString, Styled as _, agent, canvas, div, metrics as m, px, style, theme,
    widgets::{Button, CheckBox, EmptyState, ScrollView, StringView},
};
use olo_theme::Hue;

use crate::{
    first,
    hub::{Acc, hub},
    marks::{self, Mark},
    rest,
    view::{does, does_that, line, tool, wrong},
    win::Main,
    words::{count, figure, w},
};

const WIDE: f32 = 740.0;
/// So many people are offered priority.
pub const OFFERED: usize = 5;

fn period(months: i64) -> SharedString {
    match months {
        0 => w("Everything"),
        1 => w("1 Month"),
        12 => w("1 Year"),
        n if n % 12 == 0 => count((n / 12) as usize, "1 Year", "{n} Years").into(),
        n => count(n as usize, "1 Month", "{n} Months").into(),
    }
}

/// The names of the account colours, in their order.
const COLOURS: [&str; marks::ACCOUNTS.len()] = ["Blue", "Green", "Orange", "Purple", "Pink", "Teal", "Brown", "Grey"];

/// What an account has, or what is wrong with it. Whether it is ready.
fn standing(a: &Acc) -> (String, bool) {
    if !a.allowed {
        return (w("Olo may not read this account’s mail. Sign in again and allow Gmail.").into(), false);
    }
    if let Some((said, _)) = wrong(a) {
        let mut all = said.chars();
        return (all.next().map(|c| c.to_uppercase().collect::<String>() + all.as_str()).unwrap_or_default(), false);
    }
    let (here, coming) = (a.progress.here.max(0) as usize, a.progress.coming.max(0) as usize);
    if a.places.all.is_empty() || a.state.synced == 0 && here == 0 {
        return (w("Getting its mail…").into(), true);
    }
    if a.progress.done {
        return (say!("Ready. {}", count(here, "1 message", "{n} messages")), true);
    }
    if here + coming == 0 {
        return (w("Ready. No messages").into(), true);
    }
    match rest::known() {
        Some(rest::Why::Battery) => return (w("Ready to read. Older mail follows when the battery is charged").into(), true),
        Some(rest::Why::Metered) => return (w("Ready to read. Older mail follows on a network that isn’t metered").into(), true),
        None => {}
    }
    if coming == 0 {
        // (Which mail comes next is still to be asked.)
        return (w("Ready to read. Older mail follows").into(), true);
    }
    (say!("Ready to read. Older mail follows: {} of {}", figure(here), figure(here + coming)), true)
}

fn card(v: &Main, a: &Arc<Acc>, wide: f32, cx: &mut Cx<Main>) -> Element {
    let p = theme::palette();
    let (mut said, ready) = standing(a);
    if ready && a.read_only {
        said = say!("{}. Read-only", said.trim_end_matches(['…', ' ']));
    }
    let act = wrong(a).and_then(|f| f.1);
    let (name, address) = (a.name.clone(), a.address.clone());
    let named = name != address;
    let colour = if a.allowed { marks::account(a.colour, p.document_background) } else { olo_theme::mix(p.document_background, p.document_text, 0.5) };
    let square = canvas(move |g, b| {
        let b = style::snap_centred(g, b.center(), 14.0, 14.0);
        g.paint_quad(olo_kit::fill(b, style::c(colour)).corner_radii(px(2.0)));
    })
    .paint_key(style::key(colour))
    .w(px(14.0))
    .h(px(40.0))
    .flex_shrink_0();
    let mut title = div().w_full().flex().flex_row().gap(px(5.0)).child(line(name.clone(), style::PLAIN_SIZE, true));
    if named {
        title = title.child(div().flex_1().min_w_0().child(StringView::new(address.clone()).color(marks::quiet(&p, p.document_background)).cut(true)));
    }
    let ink = if ready { style::c(p.hue_text(Hue::Green)) } else { marks::quiet(&p, p.document_background) };
    let words = div().flex_1().min_w_0().flex().flex_col().child(title).child(StringView::new(said.clone()).color(ink).wrap(true));
    let node = canvas({
        let (name, said) = (format!("{name} {address}"), said.clone());
        move |g, b| g.agent(agent::Node { role: "ListItem", name: Some(name.clone().into()), value: Some(said.clone().into()), bounds: b, enabled: true, ..Default::default() })
    })
    .paint_key(style::key((&name, &said)))
    .absolute()
    .inset_0();
    let rim = canvas(|g, b| {
        let p = theme::palette();
        let b = style::snap(g, b);
        style::fill_rect(g, b, style::c(p.document_background));
        style::frame_rect(g, b, marks::line(&p));
    })
    .paint_key(2)
    .absolute()
    .inset_0();
    let mut row = div().relative().w_full().px(px(16.0)).py(px(12.0)).flex().flex_row().items_center().gap(px(14.0)).child(rim).child(node).child(square).child(words);
    if let Some((word, command)) = act.filter(|_| !ready) {
        row = row.child(Button::new(word).id(format!("fix-{address}")).on_click(does_that(cx, command)));
    }
    if a.allowed {
        if ready && wide > 600.0 {
            row = row.child(StringView::new(w("Keep complete mail of the last")).color(marks::quiet(&p, p.document_background)));
        }
        let (months, of) = (a.set.months, address.clone());
        let periods = cx.listener(move |v: &mut Main, e: &ClickEvent, cx| {
            let mut menu = Menu::new(w("Keep Complete Mail Of"));
            for n in PERIODS {
                menu = menu.item(period(n), format!("months:{of}:{n}")).checked(n == months);
            }
            v.menu_at_point(menu, e.position(), cx);
        });
        if ready {
            row = row.child(Button::new(period(months)).id(format!("period-{address}")).menu().tip(w("Older mail stays at Gmail")).on_click(periods));
        }
        let (of, files, colour, held) = (address.clone(), a.set.files, a.colour, a.read_only);
        let more = cx.listener(move |v: &mut Main, e: &ClickEvent, cx| {
            let mut colours = Menu::new(w("Colour"));
            for (n, c) in COLOURS.iter().enumerate() {
                colours = colours.item(w(c), format!("colour:{of}:{n}")).swatch(style::c(marks::ACCOUNTS[n])).checked(n == colour % COLOURS.len());
            }
            let menu = Menu::new(w("Account")).item(w("Name…"), format!("name-account:{of}")).submenu(colours).separator().item(w("Keep Files Too"), format!("files:{of}")).checked(files);
            let menu = menu.item(w("Read-only"), format!("read-only:{}:{of}", if held { "no" } else { "yes" })).checked(held).enabled(!mailroom_gmail::stays_read_only());
            v.menu_at_point(menu, e.position(), cx);
        });
        row = row.child(tool(format!("more-{address}"), w("More"), Mark::More, more));
    }
    _ = v;
    row.into_element()
}

pub fn view(v: &mut Main, wide: f32, high: f32, cx: &mut Cx<Main>) -> Element {
    let p = theme::palette();
    if v.book.accounts.is_empty() {
        let none = EmptyState::new(w("Olo has no Google accounts yet"))
            .icon("mail")
            .detail(w("Mailroom shows the mail of the Google accounts you sign in to under Integrations. Sign in there and allow Gmail."))
            .action(w("Open Integrations"), does(cx, "integrations"));
        return div().size_full().child(none).into_element();
    }
    let all = v.book.accounts.clone();
    let ground = crate::pane::ground(&p);
    let inner = WIDE.min(wide - 2.0 * m::WINDOW_INSET);
    let quiet = |said: SharedString| StringView::new(said).color(style::secondary_text(&p)).wrap(true);
    let mut col = div()
        .w(px(inner))
        .flex()
        .flex_col()
        .child(StringView::new(w("Your mail, from the accounts Olo already has")).size(23.0).bold(true).wrap(true))
        .child(div().mt(px(6.0)).child(quiet(w("You don’t sign in again. Mailroom reads the list in Preferences ▸ Integrations and never changes it."))));
    let mut list = div().w_full().mt(px(20.0)).flex().flex_col().gap(px(8.0));
    for a in &all {
        list = list.child(card(v, a, inner, cx));
    }
    col = col.child(list);
    let notes = quiet(w("Older mail stays at Gmail. Search finds it there, and you can read it while you’re online."));
    col = col.child(div().mt(px(12.0)).child(notes));
    if all.iter().any(|a| a.state.why == mailroom_engine::sync::Why::Off) {
        col = col.child(div().mt(px(8.0)).child(quiet(w(
            "Turn On… opens Google’s page for that account in your browser. Click Enable there. If Google asks for a project, choose the one Olo uses. Mailroom checks again when you come back.",
        ))));
    }
    let rule = canvas(|g, b| style::hline(g, b.left(), b.right(), b.top(), marks::line(&theme::palette()))).paint_key(3).w_full().h(px(1.0));
    col = col.child(div().mt(px(24.0)).mb(px(18.0)).child(rule));
    if !v.most.is_empty() {
        col = col
            .child(StringView::new(w("Whose mail comes first?")).bold(true))
            .child(div().mt(px(2.0)).mb(px(m::SPACING)).child(quiet(w("These are the people you write to most. Tick whose mail stands on top of the inbox until it’s done."))))
            .child(first::rows(&v.book, &v.most, style::secondary_text(&p)))
            .child(div().h(px(18.0)));
    }
    // Olo's own Mail beside this one.
    let beside = w(
        "Mailroom notifies you of new mail, and so does Olo’s Mail. To hear of it once, quit Olo’s Mail there with Mail ▸ Quit. Leave Mail ticked under Integrations: Olo fills in one-time codes from your mail through it.",
    );
    col = col.child(StringView::new(w("If you use Olo’s Mail too")).bold(true)).child(div().mt(px(2.0)).mb(px(18.0)).child(quiet(beside)));
    let on = v.book.read_only;
    let read_only = CheckBox::new(w("Read-only"), on)
        .enabled(!mailroom_gmail::stays_read_only())
        .on_toggle(cx.listener(|v: &mut Main, on: &bool, cx| _ = olo_kit::View::command(v, if *on { "read-only:yes" } else { "read-only:no" }, cx)));
    let mut last = div().w_full().flex().gap(px(m::WINDOW_INSET));
    last = if inner > 460.0 { last.flex_row().items_center() } else { last.flex_col() };
    let open = Button::new(w("Open the Inbox")).id("welcomed").default(true).enabled(v.book.ready().next().is_some()).on_click(does(cx, "welcomed"));
    col = col.child(
        last.child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(m::TIGHT))
                .child(read_only)
                .child(quiet(say!("Nothing changes at Gmail: no read marks, no labels, no mail. You can turn it on and off in the menu {}.", w("Mail")).into())),
        )
        .child(div().flex().justify_end().child(open)),
    );
    let top = if high >= 560.0 { ((high - 420.0) * 0.28).clamp(36.0, 110.0).round() } else { m::WINDOW_INSET };
    let page = div().w_full().min_h_full().pt(px(top)).pb(px(m::WINDOW_INSET + 4.0)).flex().flex_col().items_center().child(col);
    div().size_full().bg(style::c(ground)).child(ScrollView::new(&v.page_scroll).border(false).auto_hide(true).background(ground).child(page)).into_element()
}

/// `colour:ADDRESS:N`, `months:ADDRESS:N` and `files:ADDRESS`.
pub fn set(v: &mut Main, what: &str, rest: &str) -> bool {
    let (address, n) = match rest.rsplit_once(':') {
        Some((a, n)) => (a, n.parse::<i64>().ok()),
        None => (rest, None),
    };
    let Some(a) = v.book.account(address) else { return false };
    let mut set = a.set.clone();
    match (what, n) {
        ("colour", Some(n)) => set.colour = Some(n),
        ("months", Some(n)) if PERIODS.contains(&n) => set.months = n,
        ("files", None) => set.files ^= true,
        _ => return false,
    }
    let address = address.to_owned();
    hub().choose(move |own| own.set_account(&address, &set));
    true
}
