//! An invitation in a mail: a card above the mail with the day beside it,
//! as Datebook has it, and the buttons that answer.

use jiff::{ToSpan as _, Zoned};
use mailroom_engine::{
    account,
    answer::me,
    clock,
    datebook::{self, About, Day},
    invite::{Answer, Invitation},
    mail::{Head, Mail},
    model::{Address, Group, flag},
    own::{Choices, Reply},
    post::Answers,
    store::{Line, Store, Trouble},
};
use std::sync::Arc;

use olo_kit::{
    Bounds, ClickEvent, Cx, Element, InteractiveElement as _, IntoElement as _, Painter, ParentElement as _, Pixels, SharedString, Styled as _, agent, canvas, div, metrics as m, point, px, size,
    style, theme,
    widgets::{Button, StringView, button_width},
};
use olo_theme::{Hue, Palette, mix, readable};

use crate::{
    apps, begin,
    hub::hub,
    lay::Id,
    mail::Message,
    marks::{self, Mark},
    outbox::{self, Go},
    reader::Shows,
    sizes::sized,
    view::signed,
    words::{self, w},
};

/// The last invitation of a conversation, with what the person's own day
/// has beside it.
#[derive(Debug, Clone, PartialEq)]
pub struct Invite {
    /// The message that it came with.
    pub message: i64,
    pub of: Invitation,
    pub sender: Address,
    /// The address that was invited.
    pub me: Option<Address>,
    pub from: Zoned,
    pub to: Zoned,
    /// None: Datebook isn't here.
    pub day: Option<Day>,
    /// What the person said to it, here or in Datebook.
    pub said: Answer,
    /// The person answered here, and Datebook didn't write that down.
    missed: bool,
    /// It waits for an answer.
    pub asks: bool,
    answers: Answers,
}

/// Reads the last one. It is in a message that is open, or in one that was
/// sorted as an invitation.
pub fn read(store: &Store, choices: &Choices, id: &Id, messages: &[Message]) -> Result<Option<Arc<Invite>>, Trouble> {
    let now = clock::now();
    for m in messages.iter().rev().filter(|m| !m.mine() && m.goes.is_none()) {
        let has = m.body.as_ref().is_some_and(|b| b.calendar.is_some()) || m.body.is_none() && m.line.group == Group::Invitations;
        if !has {
            continue;
        }
        let Some((raw, slim)) = store.raw(m.line.n)? else { continue };
        let mail = Mail::read(&raw, slim);
        let Some(of) = mail.calendar.as_deref().and_then(Invitation::read) else { continue };
        let (me, by_mail) = whose(store, &of, &mail.head, &m.line)?;
        let (from, to) = of.when(&now);
        let (dawn, night) = (from.start_of_day().unwrap_or_else(|_| from.clone()), to.end_of_day().unwrap_or_else(|_| to.clone()));
        let account = account::email(&id.account);
        let who = me.as_ref().map_or(account, |m| m.email.as_str());
        let day = datebook::day(&datebook::folder(), &dawn, &night, About { uid: &of.event.uid, from: &from, me: who, account });
        let ours = choices.reply(who, &of.event.uid, of.begins());
        let there = day.as_ref().and_then(|d| d.answer);
        let (said, missed) = said(there, ours, by_mail);
        let thread = store.thread_id(m.line.thread)?.unwrap_or_default();
        let answers = mailroom_engine::answer::answers(&mail.head, &thread, &m.line.id);
        return Ok(Some(Arc::new(Invite { message: m.line.n, asks: of.asks(&now), of, sender: m.line.from.clone(), me, from, to, day, said, missed, answers })));
    }
    Ok(None)
}

/// The address of the person's that an invitation is for, and the answer that
/// it has itself.
fn whose(store: &Store, of: &Invitation, head: &Head, line: &Line) -> Result<(Option<Address>, Answer), Trouble> {
    let aliases: Vec<Address> = me(head, line.is(flag::MINE), &store.aliases()?).into_iter().map(|a| a.who).collect();
    Ok(match of.invited(&aliases) {
        Some((me, a)) => (Some(me), a),
        // (An invitation to a list names nobody of the person's. The one that
        // it came to answers.)
        None => (aliases.into_iter().find(|a| line.others.to.iter().chain(&line.others.cc).any(|t| t.email == a.email)), Answer::NotYet),
    })
}

/// What the person said to the invitation in this message, for its row in the
/// list: the same as the card says.
pub fn answered(store: &Store, choices: &Choices, account: &str, message: i64) -> Option<Answer> {
    let account = account::email(account);
    let line = store.line(message).ok()??;
    let (raw, slim) = store.raw(message).ok()??;
    let mail = Mail::read(&raw, slim);
    let of = mail.calendar.as_deref().and_then(Invitation::read).filter(Invitation::can_answer)?;
    let (me, by_mail) = whose(store, &of, &mail.head, &line).ok()?;
    let who = me.as_ref().map_or(account, |m| m.email.as_str());
    let (from, to) = of.when(&clock::now());
    let there = datebook::answered(&datebook::folder(), &to, About { uid: &of.event.uid, from: &from, me: who, account });
    Some(said(there, choices.reply(who, &of.event.uid, of.begins()), by_mail).0).filter(|a| *a != Answer::NotYet)
}

/// “You said yes”.
pub fn you_said(a: Answer) -> Option<SharedString> {
    Some(match a {
        Answer::Yes => w("You said yes"),
        Answer::Maybe => w("You said maybe"),
        Answer::No => w("You said no"),
        Answer::NotYet => return None,
    })
}

/// Whose it is to tell the person of an invitation that came by mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tells {
    Mailroom,
    /// Datebook did, or the person answered there already.
    Datebook,
    /// Datebook may still do it: Google hasn't put the event in the calendar
    /// yet, or it wasn't read there.
    NotKnown,
}

pub fn tells(store: &Store, account: &str, line: &Line) -> Tells {
    // (Its text may still be on its way.)
    let Ok(Some((raw, slim))) = store.raw(line.n) else { return Tells::NotKnown };
    let account = account::email(account);
    let now = clock::now();
    let mail = Mail::read(&raw, slim);
    let Some(of) = mail.calendar.as_deref().and_then(Invitation::read).filter(|i| i.asks(&now)) else { return Tells::Mailroom };
    let folder = datebook::folder();
    match datebook::told(&folder, &of.event.uid, &of.event.start.moment(now.time_zone())) {
        Some(true) => return Tells::Datebook,
        Some(false) => return Tells::Mailroom,
        None => {}
    }
    let aliases: Vec<Address> = me(&mail.head, line.is(flag::MINE), &store.aliases().unwrap_or_default()).into_iter().map(|a| a.who).collect();
    let me = of.invited(&aliases).map_or_else(|| account.to_owned(), |i| i.0.email);
    let (from, to) = of.when(&now);
    let there = datebook::answered(&folder, &to, About { uid: &of.event.uid, from: &from, me: &me, account });
    if there.is_some_and(|a| a != Answer::NotYet) { Tells::Datebook } else { Tells::NotKnown }
}

/// What the person said, and whether their calendar should have known that
/// and doesn't. `there` is what the calendar has as their answer, `ours` what
/// they said here, and whether that was about this very time, and `mail` what
/// the invitation has.
fn said(there: Option<Answer>, ours: Option<(Reply, bool)>, mail: Answer) -> (Answer, bool) {
    match (there.filter(|a| *a != Answer::NotYet), ours) {
        (Some(a), _) => (a, false),
        // (The calendar took it, so if it asks again there is a reason.)
        (None, Some((Reply { heard: Some(true), .. }, _)) | None) if there.is_some() => (Answer::NotYet, false),
        // (Nor does an answer count of which nobody knows the time, when the
        // calendar has another.)
        (None, Some((_, false))) if there.is_some() => (Answer::NotYet, false),
        (None, Some((r, _))) => (r.answer, r.heard == Some(false)),
        (None, None) => (mail, false),
    }
}

impl Invite {
    fn title(&self) -> SharedString {
        if self.of.event.summary.is_empty() { w("(no title)") } else { self.of.event.summary.clone().into() }
    }

    fn one_day(&self) -> bool {
        self.of.all_day() && self.to.duration_since(&self.from).as_hours() < 36 || !self.of.all_day() && self.from.date() == self.to.date()
    }

    /// “Thursday, 15:00 to 16:00”.
    pub fn time(&self, now: &Zoned) -> String {
        let day = |z: &Zoned| words::day(z.date(), now);
        let last = if self.of.all_day() { self.to.checked_sub(1.minutes()).unwrap_or_else(|_| self.to.clone()) } else { self.to.clone() };
        let said = match (self.of.all_day(), self.one_day()) {
            (true, true) => say!("{}, all day", day(&self.from)),
            (true, false) => say!("{} to {}", day(&self.from), day(&last)),
            (false, true) => say!("{}, {} to {}", day(&self.from), words::time(&self.from), words::time(&self.to)),
            (false, false) => say!("{}, {} to {}, {}", day(&self.from), words::time(&self.from), day(&self.to), words::time(&self.to)),
        };
        if self.of.event.repeats { say!("{}, and more times", said) } else { said }
    }

    /// What the person's own day says about it, and whether that is good
    /// news. None: nothing to say.
    fn fits(&self) -> Option<(String, bool)> {
        let day = self.day.as_ref()?;
        let all: Vec<&str> = day.crossed(&self.from, &self.to).map(|t| t.title.as_str()).collect();
        Some(match all.as_slice() {
            [] => (w("You’re free").into(), true),
            [""] => (w("You have something else then").into(), false),
            [one] => (say!("You have “{}” then", one), false),
            [one, more @ ..] if !one.is_empty() => (words::count(more.len(), "You have “{}” and 1 other then", "You have “{}” and {n} others then").replace("{}", one), false),
            more => (words::count(more.len(), "You have 1 other thing then", "You have {n} other things then"), false),
        })
    }

    /// The line under the time.
    fn stands(&self, now: &Zoned) -> Option<(String, Tone)> {
        if let Some((who, a)) = self.of.answer() {
            let name = who.short().to_owned();
            return Some(match a {
                Answer::Yes => (say!("{} is coming", name), Tone::Good),
                Answer::No => (say!("{} isn’t coming", name), Tone::Bad),
                Answer::Maybe => (say!("{} may come", name), Tone::Quiet),
                Answer::NotYet => return None,
            });
        }
        if self.of.is_cancelled() {
            return Some((w("This was cancelled").into(), Tone::Bad));
        }
        if self.to <= *now {
            return Some((w("This has been").into(), Tone::Quiet));
        }
        if self.missed {
            let said = match self.said {
                Answer::Yes => w("You said yes, but Datebook didn’t write it down"),
                Answer::Maybe => w("You said maybe, but Datebook didn’t write it down"),
                _ => w("You said no, but Datebook didn’t write it down"),
            };
            return Some((said.into(), Tone::Quiet));
        }
        if let Some(said) = you_said(self.said) {
            return Some((said.to_string(), if self.said == Answer::Yes { Tone::Good } else { Tone::Quiet }));
        }
        self.fits().map(|(s, good)| (s, if good { Tone::Good } else { Tone::Bad }))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Tone {
    Good,
    Bad,
    Quiet,
}

impl Tone {
    fn ink(self, p: &Palette, ground: olo_theme::Rgba) -> olo_kit::Hsla {
        match self {
            Tone::Good => style::c(readable(p.hue_text(Hue::Green), ground, 4.5)),
            Tone::Bad => style::c(readable(p.hue_text(Hue::Red), ground, 4.5)),
            Tone::Quiet => marks::quiet(p, ground),
        }
    }
}

// ---- The answer ----

/// Mails the answer to whoever invited, after the seconds of Undo Send.
pub fn answer<V: Shows>(v: &mut V, a: Answer, note: &str) -> bool {
    let Some(c) = v.reader_ref().conv.clone().filter(|_| v.may()) else { return false };
    let Some(i) = c.invite.clone().filter(|i| i.asks) else { return false };
    let Some(me) = i.me.clone() else { return false };
    let Some(draft) = i.of.draft(&me, a, note, Some(i.answers.clone()), &clock::now()) else { return false };
    let account = c.id.account.to_string();
    hub().job(move |desk| {
        let made = begin::anew(desk, &account, &draft).and_then(|n| {
            let own = desk.own().map_err(|e| e.to_string())?;
            own.set_reply(&me.email, &i.of.event.uid, i.of.begins(), Some(a), clock::seconds()).map_err(|e| e.to_string())?;
            Ok(n)
        });
        match made {
            Ok(n) => outbox::send(Go { n, account, draft, later: None, done: None, window: true }, |r| {
                if let Err(e) = r {
                    tracing::warn!("answering an invitation: {e}");
                }
            }),
            Err(e) => tracing::warn!("answering an invitation: {e}"),
        }
    });
    true
}

/// The commands of the card.
pub fn command<V: Shows>(v: &mut V, rest: &str) -> bool {
    let Some(i) = v.reader_ref().conv.as_ref().and_then(|c| c.invite.clone()) else { return false };
    match rest.split_once(':').unwrap_or((rest, "")) {
        ("yes", note) => answer(v, Answer::Yes, note),
        ("maybe", note) => answer(v, Answer::Maybe, note),
        ("no", note) => answer(v, Answer::No, note),
        ("datebook", _) => apps::show("datebook", &["--show", &i.from.strftime("%Y-%m-%d").to_string()]),
        _ => false,
    }
}

// ---- The card ----

/// Lower than this the card leaves the day out, and lower than the second
/// all but the answer.
const DAY: f32 = 520.0;
const LOW: f32 = 380.0;
/// Narrower than this its buttons stand under the words.
const WIDE: f32 = 520.0;
const EDGE: f32 = 16.0;
const LEAF: f32 = 46.0;
const STRIP: f32 = 58.0;
const HOUR_WORDS: f32 = 16.0;

/// The card above the mail, for so much room.
pub fn card<V: Shows>(v: &V, wide: f32, cx: &Cx<V>) -> Option<Element> {
    let c = v.reader_ref().conv.as_ref()?;
    let i = c.invite.clone()?;
    if wide <= 0.0 {
        return None;
    }
    let (now, p) = (v.now(), theme::palette());
    let tall = f32::from(cx.viewport_size().height);
    let (low, beside) = (tall < LOW, wide >= WIDE);
    let may = i.asks && v.may() && i.me.is_some();
    let does = |command: &'static str| cx.listener(move |v: &mut V, _: &ClickEvent, cx| v.does(command, cx));
    // The answers. What was said has a tick.
    let mut answers = div().flex().flex_row().items_center().gap(px(m::SPACING)).flex_shrink_0();
    if i.asks {
        for (a, id) in [(Answer::Yes, "invite:yes"), (Answer::Maybe, "invite:maybe"), (Answer::No, "invite:no")] {
            answers = if i.said == a {
                answers.child(signed(id, w(word_short(a)), Mark::Tick, false, does(id)).enabled(may))
            } else {
                answers.child(Button::new(w(word_short(a))).id(id).enabled(may).beside(style::PLAIN_SIZE).on_click(does(id)))
            };
        }
    }
    let text = sized().plain();
    let high = sized().line() + 2.0;
    let title = StringView::new(i.title()).size(text).height(high).bold(true).cut(true);
    let place = i.of.event.location.clone();
    let wide_of = |said: &str| style::text_width_app(said, text, &marks::plain());
    // (Of a long place the first words are enough.)
    let first = wide_of(&i.time(&now)) + if place.is_empty() || low { 0.0 } else { 7.0 + wide_of(&place).min(140.0) };
    let mut when = div().h(px(high)).flex().flex_row().items_center().gap(px(7.0)).min_w_0().child(crate::view::line(i.time(&now), text, false));
    if !place.is_empty() && !low {
        when = when.child(div().flex_1().min_w_0().child(StringView::new(place).size(text).height(high).dim(true).cut(true)));
    }
    let mut lines = div().flex_1().min_w_0().flex().flex_col();
    lines = lines.child(title).child(when);
    if let Some((said, tone)) = i.stands(&now).filter(|_| !low) {
        lines = lines.child(StringView::new(said).size(text).height(high).color(tone.ink(&p, p.document_background)).cut(true));
    }
    let mut top = div().w_full().px(px(EDGE)).py(px(if low { 6.0 } else { 14.0 })).flex().flex_row().items_center().gap(px(14.0));
    if !low {
        top = top.child(leaf(&i.from));
    }
    top = top.child(lines);
    let mut all = div().w_full().flex().flex_col();
    let words = [Answer::Yes, Answer::Maybe, Answer::No].iter().map(|a| button_width(word_short(*a), false) + m::SPACING).sum::<f32>();
    let fits = if low { wide > words + 200.0 } else { beside && wide >= 2.0 * EDGE + LEAF + 28.0 + first + words };
    all = if fits { all.child(top.child(answers)) } else { all.child(top).children(i.asks.then(|| div().w_full().px(px(EDGE)).pb(px(12.0)).child(answers))) };
    // The day.
    let strip = i.day.is_some() && i.one_day() && !i.of.all_day() && i.of.answer().is_none() && tall >= DAY && wide > 300.0;
    if strip {
        let of = i.clone();
        let key = style::key((format!("{:?}", of.day), of.from.timestamp(), of.to.timestamp(), of.asks));
        let day = canvas(move |g, b| hours(g, b, &of)).paint_key(key).w_full().h(px(STRIP));
        all = all.child(line()).child(div().w_full().px(px(EDGE)).pt(px(10.0)).pb(px(12.0)).child(day));
    }
    // The foot: where all of this is from, and where the answer goes.
    if !low {
        let mut said = Vec::new();
        if strip {
            said.push(w("Your day, from Datebook.").to_string());
        }
        if let (true, Some(me)) = (i.asks, &i.me) {
            said.push(match i.of.organizer().filter(|o| o.email != i.sender.email) {
                // (The answer goes to somebody else than who wrote.)
                Some(o) => say!("Answers from {} to {}", me.email, o.email),
                None => say!("Answers from {}", me.email),
            });
        } else if i.asks {
            said.push(w("None of your addresses was invited.").into());
        }
        let ink = marks::quiet(&p, p.panel_background);
        let mut foot = div().w_full().px(px(EDGE)).py(px(7.0)).flex().flex_row().items_center().gap(px(m::SPACING)).bg(style::c(p.panel_background));
        foot = foot.child(div().flex_1().min_w_0().child(StringView::new(said.join(" ")).color(ink).cut(true)));
        if may {
            let note = cx.listener(|v: &mut V, _: &ClickEvent, cx| v.does("invite-note", cx));
            foot = foot.child(Button::new(w("Add a Note…")).id("invite-note").beside(style::PLAIN_SIZE).on_click(note));
        }
        if apps::has("datebook") {
            let word = if beside { w("Open in Datebook") } else { w("Datebook") };
            foot = foot.child(Button::new(word).id("invite:datebook").beside(style::PLAIN_SIZE).on_click(does("invite:datebook")));
        }
        all = all.child(line()).child(foot);
    }
    let frame = canvas(|g, b| style::frame_rect(g, style::snap(g, b), marks::line(&theme::palette()))).paint_key(31).absolute().inset_0();
    let card = div().relative().w_full().bg(style::c(p.document_background)).child(all).child(frame).id("invitation");
    let ground = crate::pane::ground(&p);
    let edge = if low { 6.0 } else { 14.0 };
    Some(div().w_full().flex_shrink_0().px(px(edge)).pt(px(edge)).bg(style::c(ground)).child(card).into_element())
}

fn word_short(a: Answer) -> &'static str {
    match a {
        Answer::Yes => "Yes",
        Answer::Maybe => "Maybe",
        _ => "No",
    }
}

fn line() -> Element {
    canvas(|g, b| style::hline(g, b.left(), b.right(), b.top(), marks::ruled(&theme::palette(), theme::palette().document_background))).paint_key(32).w_full().h(px(1.0))
}

/// A leaf of the calendar with its day.
fn leaf(z: &Zoned) -> Element {
    let (month, day) = (olo_kit::clock::month_name(z.month() as u8, true).to_uppercase(), z.day().to_string());
    let key = style::key((&month, &day));
    canvas(move |g, b| {
        let p = theme::palette();
        let b = style::snap(g, b);
        let head = Bounds { origin: b.origin, size: size(b.size.width, px(marks::whole(g, 17.0))) };
        style::fill_rect(g, b, style::c(p.document_background));
        style::fill_rect(g, head, style::c(mix(p.panel_background, p.panel_text, 0.08)));
        style::frame_rect(g, b, marks::line(&p));
        style::label(g, b.center().x, head.center().y, style::Align::Center, month.clone(), 10.0, marks::bold(), style::c(p.panel_text));
        let y = head.bottom() + (b.bottom() - head.bottom()) / 2.0;
        style::label(g, b.center().x, y, style::Align::Center, day.clone(), 19.0, marks::bold(), style::c(p.document_text));
    })
    .paint_key(key)
    .w(px(LEAF))
    .h(px(LEAF))
    .flex_shrink_0()
}

/// Which hours the strip shows: a working day, and what is asked for with
/// an hour on both sides.
fn span(from: &Zoned, to: &Zoned) -> (f64, f64) {
    let hour = |z: &Zoned| f64::from(z.hour()) + f64::from(z.minute()) / 60.0;
    let end = if to.date() > from.date() { 24.0 } else { hour(to) };
    ((hour(from).floor() - 1.0).clamp(0.0, 9.0), (end.ceil() + 1.0).clamp(18.0, 24.0))
}

/// Things that take the same time stand under each other: which line each is
/// on, and how many lines there are.
fn lanes(all: &[(f64, f64)]) -> (Vec<usize>, usize) {
    let mut ends: Vec<f64> = Vec::new();
    let of = all
        .iter()
        .map(|(from, to)| match ends.iter().position(|e| e <= from) {
            Some(n) => {
                ends[n] = *to;
                n
            }
            None => {
                ends.push(*to);
                ends.len() - 1
            }
        })
        .collect();
    (of, ends.len().max(1))
}

/// The hours of the day with what is in them.
fn hours(g: &mut Painter, b: Bounds<Pixels>, i: &Invite) {
    let p = theme::palette();
    let ground = p.document_background;
    let (first, last) = span(&i.from, &i.to);
    let wide = f32::from(b.size.width);
    let (left, scale) = (b.left(), g.scale_factor());
    let x = move |h: f64| left + px((wide * ((h.clamp(first, last) - first) / (last - first)) as f32 * scale).round() / scale);
    let dawn = i.from.start_of_day().unwrap_or_else(|_| i.from.clone());
    let hour = |z: &Zoned| z.duration_since(&dawn).as_secs_f64() / 3600.0;
    // The hours, as many as their words have room for.
    let each = wide / (last - first) as f32;
    let sample = style::text_width_app("00:00 PM", 10.5, &marks::plain());
    let step = [1, 2, 3, 6].into_iter().find(|s| each * *s as f32 > sample).unwrap_or(6);
    let xs: Vec<(Pixels, i64)> = (first as i64..last as i64).step_by(step).map(|h| (x(h as f64), h)).collect();
    let top = b.top() + px(HOUR_WORDS);
    // What is there, and this one among it.
    let taken: Vec<_> = i.day.iter().flat_map(|d| &d.taken).filter(|t| !t.all_day).map(|t| ((hour(&t.from), hour(&t.to)), Some(t))).collect();
    let mut all = taken;
    all.push(((hour(&i.from), hour(&i.to)), None));
    all.retain(|((from, to), _)| *to > first && *from < last);
    all.sort_by(|a, b| a.0.0.total_cmp(&b.0.0).then(a.1.is_none().cmp(&b.1.is_none())));
    for (at, h) in xs {
        let said = olo_kit::clock::time(h as u32, 0, None, olo_kit::clock::twenty_four_hour());
        style::label(g, at, b.top() + px(HOUR_WORDS / 2.0 - 1.0), style::Align::Left, said, 10.5, marks::plain(), marks::quiet(&p, ground));
        // (Where something begins or ends, its own edge is the line. Two beside each other look like a fault.)
        let edge = |x: Pixels| f32::from(x - at).abs() < 3.0;
        if !all.iter().any(|((from, to), _)| edge(x(*from)) || edge(x(*to))) {
            let to = Bounds { origin: point(at, top), size: size(style::hairline(g), b.bottom() - top) };
            style::fill_rect(g, to, marks::ruled(&p, ground));
        }
    }
    let (of, n) = lanes(&all.iter().map(|a| a.0).collect::<Vec<_>>());
    let gap = if n > 1 { 2.0 } else { 0.0 };
    let high = (f32::from(b.bottom() - top) - gap * (n - 1) as f32) / n as f32;
    let edge = px(marks::whole(g, 3.0));
    for (((from, to), t), lane) in all.into_iter().zip(of) {
        let (left, right) = (x(from), x(to));
        let y = top + px((high + gap) * lane as f32);
        let r = style::snap(g, Bounds { origin: point(left, y), size: size((right - left - px(1.0)).max(px(4.0)), px(high)) });
        let said: SharedString = match t {
            Some(t) => t.title.clone().into(),
            None => w("This one"),
        };
        let ink = match t {
            Some(t) => {
                let hue = p.hue_text(if t.free { Hue::Gray } else { Hue::Blue });
                let behind = mix(ground, hue, if t.free { 0.06 } else { 0.14 });
                style::fill_rect(g, r, style::c(behind));
                style::fill_rect(g, Bounds { origin: r.origin, size: size(edge.min(r.size.width), r.size.height) }, style::c(readable(hue, behind, 2.6)));
                style::c(readable(p.document_text, behind, 4.5))
            }
            None => {
                let hue = readable(p.hue_text(Hue::Green), ground, 3.0);
                style::fill_rect(g, r, style::c(ground));
                dashed(g, r, style::c(hue));
                style::c(p.document_text)
            }
        };
        let points = if high >= 17.0 { 11.0 } else { 0.0 };
        let room = r.size.width - edge - px(7.0);
        // (A word of which only a letter would show says nothing.)
        if points > 0.0 && (f32::from(room) >= 30.0 || style::text_width_app(&said, points, &marks::plain()) <= f32::from(room)) {
            style::label_fit(g, r.left() + edge + px(4.0), r.center().y, style::Align::Left, said.clone(), points, marks::plain(), ink, room);
        }
        let time = |h: f64| olo_kit::clock::time(h.clamp(0.0, 24.0) as u32 % 24, ((h.fract() * 60.0).round() as u32).min(59), None, olo_kit::clock::twenty_four_hour());
        agent::record(g, agent::Node { role: "Label", name: Some(said), value: Some(format!("{} to {}", time(from), time(to)).into()), bounds: r, enabled: true, ..Default::default() });
    }
}

/// A frame of short lines.
fn dashed(g: &mut Painter, r: Bounds<Pixels>, ink: olo_kit::Hsla) {
    let thick = px(marks::whole(g, 1.0));
    let (dash, gap) = (4.0, 3.0);
    let mut run = |from: f32, to: f32, make: &dyn Fn(f32, f32) -> Bounds<Pixels>| {
        // (Whole dashes: the corners are always closed.)
        let n = (((to - from) + gap) / (dash + gap)).round().max(1.0);
        let one = ((to - from) + gap) / n;
        for k in 0..n as usize {
            let at = from + one * k as f32;
            let b = style::snap(g, make(at, (one - gap).max(1.0)));
            style::fill_rect(g, b, ink);
        }
    };
    let (l, t, right, b) = (f32::from(r.left()), f32::from(r.top()), f32::from(r.right()), f32::from(r.bottom()));
    for y in [r.top(), r.bottom() - thick] {
        run(l, right, &|x, w| Bounds { origin: point(px(x), y), size: size(px(w), thick) });
    }
    for x in [r.left(), r.right() - thick] {
        run(t, b, &|y, h| Bounds { origin: point(x, px(y)), size: size(thick, px(h)) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_said_is_what_the_calendar_has() {
        let (yes, no, not) = (Answer::Yes, Answer::No, Answer::NotYet);
        let ours = |answer, heard, same| Some((Reply { answer, heard }, same));
        // Of a moment ago, and without Datebook.
        assert_eq!(said(Some(not), ours(yes, None, true), not), (yes, false));
        assert_eq!(said(None, ours(yes, Some(true), true), not), (yes, false));
        // The calendar knew it and asks again, or has something else.
        assert_eq!(said(Some(not), ours(yes, Some(true), true), not), (not, false));
        assert_eq!(said(Some(no), ours(yes, Some(true), true), not), (no, false));
        // It didn't want to hear it.
        assert_eq!(said(Some(not), ours(yes, Some(false), true), not), (yes, true));
        // Nobody knows which time it was about.
        assert_eq!(said(Some(not), ours(yes, None, false), not), (not, false));
        assert_eq!(said(None, ours(yes, None, false), not), (yes, false));
        // Only the mail says something.
        assert_eq!(said(None, None, yes), (yes, false));
    }

    #[test]
    fn what_takes_the_same_time_stands_under_each_other() {
        assert_eq!(lanes(&[(9.0, 10.0), (10.0, 11.0), (15.0, 16.0)]), (vec![0, 0, 0], 1));
        assert_eq!(lanes(&[(9.0, 12.0), (10.0, 11.0), (11.0, 13.0), (12.0, 13.0)]), (vec![0, 1, 1, 0], 2));
        assert_eq!(lanes(&[]), (vec![], 1));
    }

    #[test]
    fn the_strip_has_the_hours_around_it() {
        let z = |s: &str| format!("2027-01-14T{s}+01:00[Europe/Amsterdam]").parse::<Zoned>().unwrap();
        assert_eq!(span(&z("15:00"), &z("16:00")), (9.0, 18.0));
        assert_eq!(span(&z("07:30"), &z("08:00")), (6.0, 18.0));
        assert_eq!(span(&z("20:00"), &z("22:30")), (9.0, 24.0));
        assert_eq!(span(&z("00:15"), &z("00:45")), (0.0, 18.0));
    }
}
