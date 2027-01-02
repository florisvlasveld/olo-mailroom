//! The mail: a conversation in its pane, with the bar above it and the
//! line at its foot. The main window has one, and a window of its own has
//! another.

use std::{
    collections::HashSet,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, OnceLock, mpsc},
    time::{Duration, Instant},
};

use jiff::Zoned;
use mailroom_engine::{
    account::Kind,
    answer::{self, How},
    clean::REMOTE,
    datebook,
    doubt::Blind,
    mail::{At as Where, File},
    model::{Address, Group, Role, flag},
    own::{Choice, Wait},
    provider::Fault,
    store::Kept,
    sync::{self, Failure},
};
use mailroom_gmail::outside::Outside;
use mailroom_wire::{Chip, Heading, Paper, Part, People, Title, Who};
use olo_kit::{
    Bounds, Child, ClickEvent, ClipboardItem, Cx, Element, InteractiveElement as _, IntoElement as _, KeyDownEvent, Menu, ParentElement as _, Pixels, Point, ScrollHandle, SharedString, Styled as _,
    WindowCx, canvas, clipboard, div,
    file_panel::{self, FilePanel, PanelResult},
    metrics as m, point, px, style, theme,
    widgets::{Button, ScrollView, StringView, TextControl, TextField, TextFieldEvent, button_width, open_alert, text_field},
};
use olo_print::panel::{Choice as Choose, kit};
use olo_theme::Palette;

use crate::{
    acts::{self, On},
    at::{At, spaced},
    begin::Why,
    hub::{Acc, Book, Told, away, hub},
    invite,
    lay::Id,
    mail::{self, Begun, Conv, Message, Stands},
    marks::{self, Mark},
    more::{self, One},
    pane::{self, Holds, OnPage, Pane, Size},
    people,
    print::{self, Step},
    rich::{self, markdown},
    room::{Engine, Said},
    settings::{self, Settings},
    sizes::sized,
    view::{no_keyring, signed, tool},
    win::alt,
    words::{self, count, figure, w},
    write::{Event, Write},
};

/// The line under a mail, and the same with buttons in it.
pub const FOOT: f32 = 30.0;
pub const ANSWERS: f32 = 42.0;
pub const BAR: f32 = 36.0;
/// So long a mail shows before it counts as read.
const READ_AFTER: Duration = Duration::from_millis(900);
/// More folded messages than this before the first open one stand in one
/// line together.
const FOLDED: usize = 4;

/// How a window has a reader.
pub trait Shows: Holds {
    fn reader(&mut self) -> &mut Reader;
    fn reader_ref(&self) -> &Reader;
    fn heard(m: Msg) -> Self::Message;
    fn book(&self) -> Arc<Book>;
    /// Whether the person looks at what shows here, and asked for it.
    fn looked_at(&self) -> bool;
    fn now(&self) -> Zoned;
    /// A command of the window's.
    fn does(&mut self, command: &str, cx: &mut Cx<Self>);
    /// What a right click offers for what shows.
    fn menu(&self, cx: &WindowCx) -> Menu;
    fn menu_at(&mut self, menu: Menu, at: Point<Pixels>, cx: &mut Cx<Self>);
    /// The list that it was opened from.
    fn list_at(&self) -> At;
    /// Its letter went. Whether the conversation is done with it.
    fn went(&mut self, done: bool, cx: &mut Cx<Self>);
    /// The keyboard goes from the letter back to the window.
    fn take_keys(&mut self, cx: &mut Cx<Self>);
    /// The conversation that commands are about, when it is one.
    fn one(&self) -> Option<One> {
        self.reader_ref().conv.as_deref().map(One::of)
    }
    /// Something may be changed about the mail that shows.
    fn may(&self) -> bool {
        self.reader_ref().id.as_ref().is_some_and(|id| self.book().may(&id.account))
    }
    /// The same about what commands are about.
    fn may_some(&self) -> bool {
        self.may() && !self.reader_ref().on().is_some_and(|o| o.is(flag::UNSENT))
    }
    /// Commands are about something.
    fn some(&self) -> bool {
        self.reader_ref().conv.is_some()
    }
    /// Who the commands about a sender are about.
    fn senders(&self) -> Vec<String> {
        self.reader_ref().conv.as_deref().and_then(sender).map(|a| a.email).into_iter().collect()
    }
    /// Which conversation of a list this is, and of how many.
    fn place(&self) -> Option<(usize, usize)> {
        None
    }
}

pub enum Msg {
    Said(Said),
    Sized(Size),
    Read(u64, Box<Option<Conv>>),
    /// What was missing came from the provider, or why not.
    Fetched(Id, Result<(), Failure>),
    /// Something changed in Datebook, and an invitation shows.
    Day,
    Picture(u64, u64, Option<(String, Vec<u8>)>),
    /// The mail has shown long enough to be read.
    Seen(Id, i64),
    /// Something to say at the foot.
    Note(String),
    /// What the Print panel chose, and the file that a PDF goes in.
    Print(Box<print::Job>, Option<Choose>, Option<PathBuf>),
    Printing(Step),
}

/// What becomes of the mail on paper.
enum Print {
    No,
    /// A panel asks where it goes.
    Asked,
    Going(Engine, Box<print::Job>),
}

/// What is missing of the conversation.
#[derive(Debug, Clone, PartialEq, Default)]
enum Fetch {
    #[default]
    No,
    Going,
    /// Why it didn't come.
    Failed(String),
}

/// Looking for words in this mail.
struct Find {
    field: Child<TextField>,
    found: Option<u32>,
}

pub struct Reader {
    pub pane: Pane,
    pub id: Option<Id>,
    pub conv: Option<Arc<Conv>>,
    /// On Datebook's copy, while an invitation shows: the person may answer
    /// it there.
    day: Option<olo_kit::watch::Watch>,
    stands: Stands,
    /// The folded messages at its start are one line.
    together: bool,
    run: u64,
    /// The person asked for the pictures of this conversation.
    allowed: bool,
    /// A designed mail in the dark, for this conversation.
    pub night: bool,
    fetch: Fetch,
    /// What the foot says until the next conversation.
    note: Option<String>,
    find: Option<Find>,
    print: Print,
    /// Where the plain words are, when no mail can be drawn.
    scroll: ScrollHandle,
    /// The answer that is being written.
    pub write: Option<Rc<Child<Write>>>,
    /// An answer waits for the conversation, or for the words that are
    /// chosen in it. Whether it gets a window of its own.
    asking: Option<(How, bool)>,
    /// The words that are chosen are asked for to copy them as Markdown.
    as_markdown: bool,
    /// The draft that couldn't be read. Once, the conversation is read again
    /// for it.
    lost: Option<Begun>,
    /// Until when what is typed is meant for a letter that isn't there: it
    /// is on its way, or another program took it away. No key does anything
    /// else then.
    deaf: Option<Instant>,
    /// What was typed for it.
    early: String,
    /// The messages that were open before the answer took their place.
    folded: Option<HashSet<i64>>,
    /// The messages that show every address.
    full: HashSet<i64>,
    /// The room for the mail and its answer.
    area: (f32, f32),
    /// How wide the whole of it is.
    wide: f32,
}

impl Reader {
    pub fn new() -> Reader {
        Reader {
            pane: Pane::new(),
            id: None,
            day: None,
            conv: None,
            stands: Stands::default(),
            together: true,
            run: 0,
            allowed: false,
            night: false,
            fetch: Fetch::No,
            note: None,
            find: None,
            print: Print::No,
            scroll: ScrollHandle::new(),
            write: None,
            asking: None,
            as_markdown: false,
            lost: None,
            deaf: None,
            early: String::new(),
            folded: None,
            full: HashSet::new(),
            area: (0.0, 0.0),
            wide: 0.0,
        }
    }

    /// What commands are about here.
    pub fn on(&self) -> Option<On> {
        let c = self.conv.as_ref()?;
        Some(On { id: c.id.clone(), upto: c.upto, flags: c.flags })
    }

    /// Whether what is typed was meant for a letter that isn't there now.
    pub fn deaf(&self) -> bool {
        self.deaf.is_some_and(|d| Instant::now() < d)
    }

    /// A letter is on its way, and gets the keyboard.
    pub fn expects(&mut self) {
        if !self.deaf() {
            self.early.clear();
        }
        self.deaf = Some(Instant::now() + DEAF);
    }

    /// None is expected any more. What was typed for it.
    pub fn heard(&mut self) -> String {
        let deaf = self.deaf();
        self.deaf = None;
        std::mem::take(&mut self.early).chars().filter(|_| deaf).collect()
    }

    fn dark() -> bool {
        theme::palette().mode != olo_theme::ThemeMode::Light
    }
}

/// Whether the pictures of a message from the internet may be fetched.
fn may_fetch(m: &Message, c: &Conv, allowed: bool, set: settings::Pictures) -> bool {
    if m.pictures == Some(false) {
        return false;
    }
    if allowed || m.pictures == Some(true) || m.mine() {
        return true;
    }
    match set {
        // (Nor of someone who may not be who the name says.)
        _ if c.other.is_some() && !m.known => false,
        // (Not in Spam and not of someone who waits, whatever the setting.)
        _ if c.refused || c.held => false,
        settings::Pictures::Ask => false,
        settings::Pictures::Known => m.known,
        settings::Pictures::Always => true,
    }
}

/// How many pictures are held back in what shows.
fn held(c: &Conv, allowed: bool, set: settings::Pictures) -> usize {
    c.messages.iter().filter(|m| !may_fetch(m, c, allowed, set)).filter_map(|m| m.body.as_ref()).map(|b| b.remote).sum()
}

fn css(c: olo_theme::Rgba) -> String {
    format!("rgb({} {} {})", c[0], c[1], c[2])
}

/// “to you, Eva and 2 others”.
fn to(m: &Message, me: &str) -> String {
    let o = &m.line.others;
    let mut names: Vec<String> = o.to.iter().chain(&o.cc).map(|a| if a.email == me { w("you").into() } else { a.short().to_owned() }).collect();
    if names.is_empty() {
        names = o.bcc.iter().map(|a| a.short().to_owned()).collect();
    }
    if names.is_empty() {
        return String::new();
    }
    let more = names.len().saturating_sub(3);
    if more > 0 {
        names.truncate(3);
        return count(more, "to {} and 1 other", "to {} and {n} others").replace("{}", &names.join(", "));
    }
    say!("to {}", words::list(&names))
}

fn heading(m: &Message, a: Option<&Acc>, ring: bool, now: &Zoned, p: &Palette) -> Heading {
    let (fill, ink) = people::colours(&m.line.from, p);
    let me = a.map_or("", |a| a.email.as_str());
    let from = &m.line.from;
    Heading {
        initials: people::letter(from),
        colour: css(fill),
        letters: css(ink),
        ring: a.filter(|_| ring).map(|a| css(marks::account(a.colour, p.document_background))),
        name: if m.mine() { w("You").into() } else { from.shown().to_owned() },
        address: if from.name.is_empty() && !m.mine() { String::new() } else { from.email.clone() },
        to: to(m, me),
        when: match m.goes {
            Some((_, at)) if at > now.timestamp().as_second() + 60 => say!("Goes {}", words::ahead(&words::at(at * 1000, now), now)),
            Some(_) => w("Sending…").into(),
            None => words::when(m.line.at, now),
        },
        first: m.line.first.clone(),
        unread: m.line.is(flag::UNREAD),
        starred: m.line.is(flag::STARRED),
        ..Heading::default()
    }
}

/// Who a message is from and to, by the name of their line on the page.
fn those<'a>(m: &'a Message, line: &str) -> &'a [Address] {
    let o = &m.line.others;
    match line {
        "from" => std::slice::from_ref(&m.line.from),
        "reply" => m.body.as_ref().map_or(&[], |b| &b.reply_to),
        "to" => &o.to,
        "cc" => &o.cc,
        "bcc" => &o.bcc,
        _ => &[],
    }
}

/// What can be clicked in the heading of the open message `at`: everyone in
/// it, and the line that shows and hides all of their addresses.
fn clickable(h: &mut Heading, m: &Message, at: usize, full: bool, now: &Zoned) {
    h.who = format!("who:{at}:from:0");
    (h.unfolds, h.full) = (format!("people:{at}"), full);
    let lines = [("Reply to", "reply"), ("To", "to"), ("Cc", "cc"), ("Bcc", "bcc")];
    for (word, line) in lines.into_iter().filter(|l| full || l.1 == "reply" && !m.mine()) {
        let who: Vec<Who> = those(m, line).iter().enumerate().map(|(i, a)| Who { act: format!("who:{at}:{line}:{i}"), name: a.name.clone(), address: a.email.clone() }).collect();
        if !who.is_empty() {
            h.people.push(People { word: w(word).into(), who, said: String::new() });
        }
    }
    if full && m.goes.is_none() {
        h.people.push(People { word: w("Date").into(), who: Vec::new(), said: words::in_full(m.line.at, now) });
    }
}

/// Puts the messages that are open on the clipboard as Markdown, each with who
/// and when.
fn copy_whole<V: Shows>(v: &mut V) {
    let now = v.now();
    let Some(c) = &v.reader_ref().conv else { return };
    let sign = |a: &Address| if a.name.is_empty() { format!("<{}>", a.email) } else { format!("{} <{}>", markdown::escape(&a.name), a.email) };
    let mut parts = Vec::new();
    for (n, m) in c.messages.iter().enumerate().filter(|(_, m)| m.open) {
        let Some(b) = &m.body else { continue };
        let mut head = Vec::new();
        let mut line = |word: &'static str, said: String| {
            if !said.is_empty() {
                head.push(format!("**{}:** {said}", w(word)));
            }
        };
        for (word, of) in [("From", "from"), ("Reply to", "reply"), ("To", "to"), ("Cc", "cc")] {
            line(word, those(m, of).iter().map(sign).collect::<Vec<_>>().join(", "));
        }
        line("Date", words::in_full(m.line.at, &now));
        line("Files", b.files.iter().map(|f| markdown::escape(&f.name)).collect::<Vec<_>>().join(", "));
        let whole = rich::read::read(&b.html, &|_| Some((1.0, 1.0)));
        // (What stands above it in the conversation needn't come again.)
        let own = if n > 0 { markdown::without_quote(&whole) } else { None };
        let mut said = markdown::markdown(own.as_ref().unwrap_or(&whole), 1);
        if own.is_some() {
            said.push_str(&format!("\n\n*{}*", w("Quoted text left out")));
        }
        parts.push(format!("{}\n\n{said}", head.join("  \n")));
    }
    if parts.is_empty() {
        return;
    }
    let subject = if c.subject.is_empty() { w("(no subject)").into() } else { markdown::escape(&c.subject) };
    clipboard::write(ClipboardItem::new_string(format!("# {subject}\n\n{}\n", parts.join("\n\n---\n\n"))));
    v.reader().note = Some(w("Copied as Markdown.").into());
}

/// Paper has every name and address, and the whole date.
fn in_full(h: &mut Heading, m: &Message, now: &Zoned) {
    let all = |list: &[Address]| list.iter().map(|a| if a.name.is_empty() { a.email.clone() } else { format!("{} <{}>", a.name, a.email) }).collect::<Vec<_>>().join(", ");
    let (from, o) = (&m.line.from, &m.line.others);
    (h.name, h.address) = if from.name.is_empty() { (from.email.clone(), String::new()) } else { (from.name.clone(), from.email.clone()) };
    let lines = [(w("to {}"), &o.to), (w("copy to {}"), &o.cc), (w("blind copy to {}"), &o.bcc)];
    h.to = lines.into_iter().filter(|l| !l.1.is_empty()).map(|(how, who)| words::fill(how, &[&all(who)])).collect::<Vec<_>>().join(" · ");
    if m.goes.is_none() {
        h.when = words::in_full(m.line.at, now);
    }
}

/// How large this sender's designed mail is shown.
fn zoom(m: &Message, s: &Settings) -> f64 {
    s.zoom.get(&m.line.from.email).copied().unwrap_or(1.0)
}

impl Reader {
    /// Every open message shows all of its addresses.
    pub fn is_full(&self) -> bool {
        self.conv.as_ref().is_some_and(|c| c.messages.iter().filter(|m| m.open).all(|m| self.full.contains(&m.line.n)))
    }

    /// Whether there is something to be done with: it is in the inbox, or it
    /// waits to come back there. (Yes while nobody knows.)
    pub fn in_inbox(&self, book: &Book) -> bool {
        let Some((c, a)) = self.conv.as_ref().and_then(|c| Some((c, book.account(&c.id.account)?))) else { return true };
        let there = |r| a.places.role(r).map(|p| c.places.contains(&p.0));
        there(Role::Inbox).is_none_or(|i| i) || !c.times.is_empty() || [Role::Aside, Role::Snoozed].into_iter().any(|r| there(r) == Some(true))
    }

    /// The page for what the window has.
    fn page(&self, book: &Book, now: &Zoned) -> (Title, Vec<Part>) {
        self.page_for(book, now, false)
    }

    /// The same, for the screen or for paper.
    fn page_for(&self, book: &Book, now: &Zoned, paper: bool) -> (Title, Vec<Part>) {
        let Some(c) = &self.conv else { return Default::default() };
        let (p, s) = (if paper { Arc::new(Palette::light()) } else { theme::palette() }, Settings::shared());
        let a = book.account(&c.id.account).map(|a| &**a);
        let chips = a.into_iter().flat_map(|a| c.places.iter().filter_map(|n| a.places.get(*n))).filter(|p| p.role == Role::Own).map(|l| {
            let (behind, sign) = marks::label(l.colour, &p);
            Chip { act: format!("label:{}", l.id), name: spaced(&l.name), colour: css(sign), ground: css(behind) }
        });
        let folded = c.messages.iter().take_while(|m| !m.open).count();
        // (The one before the first open one keeps its line: that is what it
        // answers.)
        let earlier = (self.together && folded > FOLDED).then(|| {
            let some = &c.messages[..folded - 1];
            let mut names: Vec<String> = Vec::new();
            for m in some {
                let n = if m.mine() { w("You").to_string() } else { m.line.from.short().to_owned() };
                if !names.contains(&n) {
                    names.push(n);
                }
            }
            names.truncate(4);
            let of = heading(&some[0], a, false, now, &p);
            (some.len(), Heading { name: count(some.len(), "1 earlier message", "{n} earlier messages"), first: words::list(&names), when: String::new(), ..of })
        });
        let title = Title { subject: if c.subject.is_empty() { w("(no subject)").into() } else { c.subject.clone() }, chips: chips.collect(), earlier };
        let parts = c.messages.iter().enumerate().map(|(at, m)| {
            let mut heading = heading(m, a, book.several(), now, &p);
            if paper {
                in_full(&mut heading, m, now);
            } else if m.open {
                clickable(&mut heading, m, at, self.full.contains(&m.line.n), now);
            }
            let mut part = Part { heading: Some(heading), folded: !m.open, zoom: zoom(m, &s), subject: m.line.subject.clone(), passed: answer::passed(&m.line.subject), ..Part::default() };
            match &m.body {
                Some(b) if m.open => {
                    let html = if may_fetch(m, c, self.allowed, s.pictures) { b.html.clone() } else { b.html.replace(REMOTE, "olo-held:") };
                    (part.html, part.designed, part.dark) = (Some(html), b.designed, self.night && b.designed && !paper);
                    part.papers = b.files.iter().map(|f| Paper { name: f.name.clone(), size: words::size(f.size), sign: mail::sign(f).into(), preview: mail::previews(f) }).collect();
                }
                _ if m.open => {
                    part.note = Some(match &self.fetch {
                        Fetch::Failed(why) => why.clone(),
                        _ => say!("Getting this message from {}…", book.at(self.id.as_ref().map(|i| &*i.account))),
                    });
                }
                _ => {}
            }
            part
        });
        (title, parts.collect())
    }

    fn words(&self) -> String {
        let Some(c) = &self.conv else { return String::new() };
        let mut out = c.subject.clone();
        for m in c.messages.iter().filter(|m| m.open) {
            out += &format!("\n\n{}:\n{}", m.line.from.shown(), m.body.as_ref().map_or("", |b| b.words.trim()));
        }
        out.truncate(out.floor_char_boundary(20_000));
        out
    }
}

/// Shows another conversation, or none.
pub fn show<V: Shows>(v: &mut V, id: Option<Id>, cx: &mut Cx<V>) {
    let r = v.reader();
    if r.id == id {
        return;
    }
    // (What was written stays as the draft of its conversation.)
    let write = r.write.take();
    if let Some(w) = write {
        w.update(cx, |w, cx| w.leave(cx));
    }
    let r = v.reader();
    if r.asking.take().is_some() {
        r.heard();
    }
    (r.folded, r.lost) = (None, None);
    (r.stands, r.together, r.allowed, r.night, r.fetch, r.note) = (Stands::default(), true, false, false, Fetch::No, None);
    (r.id, r.conv, r.day) = (id, None, None);
    stop_finding(v, cx);
    if v.reader().id.is_none() {
        v.reader().run += 1;
        v.reader().pane.clear();
    }
    read(v, cx);
}

/// Its letter is in another conversation by now, and stays on the screen.
pub fn follow<V: Shows>(v: &mut V, id: Id, cx: &mut Cx<V>) {
    let r = v.reader();
    (r.id, r.conv, r.stands, r.folded) = (Some(id), None, Stands::default(), None);
    r.full.clear();
    read(v, cx);
}

/// Reads the conversation again: something about it changed.
pub fn read<V: Shows>(v: &mut V, cx: &mut Cx<V>) {
    let (messenger, choices) = (cx.messenger(), v.book().choices.clone());
    let r = v.reader();
    let Some(id) = r.id.clone() else { return };
    r.run += 1;
    let dark = Reader::dark();
    if r.pane_dark() != dark {
        // (Its colours were made for the other look. So the page is made
        // again, also when nothing else changed.)
        r.stands.was = None;
    }
    let (run, stands) = (r.run, r.stands.clone());
    hub().read(move |desk| {
        let c = mail::read(desk, &choices, &id, &stands, dark).unwrap_or_else(|e| {
            tracing::warn!("reading a conversation: {e}");
            None
        });
        messenger.send(V::heard(Msg::Read(run, Box::new(c))));
    });
}

impl Reader {
    fn pane_dark(&self) -> bool {
        self.pane.is_dark()
    }
}

/// Its page is made again from what the window has.
pub fn renew<V: Shows>(v: &mut V, again: bool) {
    let (book, now) = (v.book(), v.now());
    let r = v.reader();
    let (title, parts) = r.page(&book, &now);
    r.pane.said = r.words().into();
    if again { r.pane.show_again(title, parts) } else { r.pane.change(title, parts) }
}

pub fn message<V: Shows>(v: &mut V, message: Msg, cx: &mut Cx<V>) {
    match message {
        Msg::Said(said) => return pane::heard(v, said, cx),
        Msg::Sized(size) => return pane::sized(v, size, cx),
        Msg::Read(run, c) => {
            if run != v.reader().run {
                return;
            }
            let (book, now) = (v.book(), v.now());
            let r = v.reader();
            let Some(c) = *c else {
                // (Who writes in it goes on: the letter is here.)
                if r.write.is_some() {
                    return;
                }
                // (It went for good.)
                (r.conv, r.id) = (None, None);
                r.pane.clear();
                cx.invalidate();
                return;
            };
            let c = Arc::new(c);
            let first = r.conv.is_none();
            if r.conv.as_deref() == Some(&*c) && r.stands.was.is_some() {
                return;
            }
            r.stands = Stands { open: c.messages.iter().filter(|m| m.open).map(|m| m.line.n).collect(), known: c.messages.iter().map(|m| m.line.n).collect(), was: Some(c.clone()) };
            r.conv = Some(c.clone());
            r.pane.said = r.words().into();
            if !c.invite.as_ref().is_some_and(|i| i.asks) {
                r.day = None;
            } else if r.day.is_none() {
                let messenger = cx.messenger();
                r.day = olo_kit::watch::watch([datebook::marker()], move |_| _ = messenger.send(V::heard(Msg::Day)));
            }
            draft(v, cx);
            let r = v.reader();
            if first {
                let (title, parts) = r.page(&book, &now);
                r.pane.show(title, parts);
                if c.more {
                    fetch(v, cx);
                }
                seen_later(v, cx);
            } else {
                renew(v, false);
            }
            if first && let Some((how, window)) = v.reader().asking.take() {
                // (Only now is it known whether the others know of the person.)
                if how == How::All && asks_first(v, window, cx) {
                    v.reader().heard();
                } else {
                    answer(v, how, window, String::new(), cx);
                }
            }
        }
        // (What is the same stays as it is.)
        Msg::Day => return read(v, cx),
        Msg::Fetched(id, done) => {
            if v.reader().id.as_ref() != Some(&id) {
                return;
            }
            v.reader().fetch = match done {
                Ok(()) => Fetch::No,
                Err(e) => Fetch::Failed(why_not(&e, &id.account)),
            };
            read(v, cx);
            renew(v, false);
        }
        Msg::Picture(print::PAGE, want, picture) => {
            if let Print::Going(engine, _) = &v.reader().print {
                engine.picture(want, picture);
            }
            return;
        }
        Msg::Print(job, choice, file) => prints(v, job, choice, file, cx),
        Msg::Printing(Step::Wants(want, address)) => return wants(v, Want::Paper(want), address, cx),
        Msg::Printing(Step::Done(said)) => {
            let r = v.reader();
            (r.print, r.note) = (Print::No, Some(said));
        }
        Msg::Picture(page, want, picture) => {
            if v.reader().pane.page() == page {
                v.reader().pane.picture(want, picture);
            }
            return;
        }
        Msg::Seen(id, upto) => {
            let (on, looks, book) = (v.reader().on(), v.looked_at(), v.book());
            if let Some(on) = on.filter(|o| o.id == id && looks && o.is(flag::UNREAD) && book.may(&o.id.account)) {
                acts::act(&acts::Act::Read(true), vec![On { upto, ..on }], &crate::at::At::default(), &book, |_| {});
            }
            return;
        }
        Msg::Note(said) => v.reader().note = Some(said),
    }
    cx.invalidate();
}

// ---- Its answer ----

/// Answers the conversation or passes it on. Words that are chosen in it are
/// what the answer is about, so the page is asked for them first.
fn ask<V: Shows>(v: &mut V, how: How, window: bool, cx: &mut Cx<V>) {
    let r = v.reader();
    if let Some(c) = &r.write {
        // (There is an answer already: it goes to others.)
        let word = match how {
            How::All => "answer:all",
            How::Forward => "answer:forward",
            How::Sender => "answer:sender",
        };
        c.update(cx, |c, cx| _ = c.run(word, cx));
        return;
    }
    if r.conv.is_none() || r.pane.ask_words() {
        // (Also while the conversation is on its way: `message` goes on.)
        r.asking = Some((how, window));
        r.expects();
        // A page that is just being replaced never says it. Then the answer
        // is one to all of the mail.
        cx.after_do(SAYS, |v: &mut V, cx| {
            if v.reader_ref().conv.is_some()
                && let Some((how, window)) = v.reader().asking.take()
            {
                answer(v, how, window, String::new(), cx);
            }
        });
        return;
    }
    answer(v, how, window, String::new(), cx);
}

fn answer<V: Shows>(v: &mut V, how: How, window: bool, words: String, cx: &mut Cx<V>) {
    let Some(c) = v.reader_ref().conv.clone() else { return };
    let Some(m) = c.messages.iter().rev().find(|m| m.goes.is_none()) else { return };
    let words = Some(words).filter(|w| !w.trim().is_empty() && how != How::Forward);
    let why = Why::Answer { account: c.id.account.to_string(), message: m.line.n, how, words };
    if window { crate::letter::open(why) } else { write(v, why, true, cx) }
}

/// Puts a letter under the mail.
fn write<V: Shows>(v: &mut V, why: Why, focus: bool, cx: &mut Cx<V>) {
    let child = cx.new_view(|cx| Write::new(cx, why, true, focus, None));
    cx.subscribe(&child, |v: &mut V, e: &Event, cx| written(v, e, cx));
    let r = v.reader();
    r.write = Some(Rc::new(child));
    if focus {
        let early = r.heard();
        if let Some(w) = &r.write {
            w.update(cx, |w, cx| w.early(&early, cx));
        }
        let r = v.reader();
        // The messages fold, so that there is room for both.
        r.folded = Some(std::mem::take(&mut r.stands.open));
        read(v, cx);
    }
    cx.invalidate();
}

fn let_go() -> String {
    w("The draft was sent or thrown away in another program.").into()
}

/// Shows the draft that the conversation has.
fn draft<V: Shows>(v: &mut V, cx: &mut Cx<V>) {
    let r = v.reader_ref();
    let Some(c) = r.conv.as_ref().filter(|_| r.write.is_none()) else { return };
    let why = match c.draft {
        Some(Begun::Ours(n)) => Why::Ours(n),
        Some(Begun::Theirs(message)) => Why::Theirs { account: c.id.account.to_string(), message },
        None => return,
    };
    write(v, why, false, cx);
    // (It was only changed there, and shows as it is now.)
    if v.reader_ref().note == Some(let_go()) {
        v.reader().note = None;
    }
    // (It was held, or another program changed the one that someone wrote
    // in.)
    if v.reader_ref().deaf() {
        into_letter(v, cx);
    }
}

/// The messages are open again as they were.
fn unfold<V: Shows>(v: &mut V, cx: &mut Cx<V>) {
    let r = v.reader();
    if let Some(open) = r.folded.take() {
        r.stands.open.extend(open);
    }
    read(v, cx);
}

fn written<V: Shows>(v: &mut V, e: &Event, cx: &mut Cx<V>) {
    match e {
        Event::Sized | Event::Written => return cx.invalidate(),
        Event::Closed => {}
        Event::Sent(_) => {}
        Event::Lost => {
            // (Another program changed it between the reading of the
            // conversation and that of the draft. An answer that can't be
            // made says why, and so does a draft that is lost twice.)
            let r = v.reader();
            let draft = r.conv.as_ref().and_then(|c| c.draft.clone()).filter(|d| r.lost.as_ref() != Some(d));
            if draft.is_none() {
                return cx.invalidate();
            }
            (r.lost, r.stands.was) = (draft, None);
        }
        Event::Window(n) => crate::letter::open(Why::Ours(*n)),
        Event::Gone => {
            // (The conversation may have been read since. What it has now is
            // to show, also when it is the same once more.)
            let r = v.reader();
            (r.note, r.stands.was) = (Some(let_go()), None);
        }
    }
    let r = v.reader();
    if matches!(e, Event::Sent(_) | Event::Closed)
        && let Some(c) = &mut r.conv
    {
        // (What was read before still names the draft. It would open once
        // more, and then say that another program sent it.)
        Arc::make_mut(c).draft = None;
    }
    let write = r.write.take();
    if let Some(w) = write {
        let keys = w.read(cx).has_keys(cx);
        let early = w.read(cx).unheard();
        w.update(cx, |w, cx| w.leave(cx));
        if keys {
            if matches!(e, Event::Gone | Event::Lost) {
                v.reader().expects();
                v.reader().early = early;
            }
            v.take_keys(cx);
        }
    }
    let done = matches!(e, Event::Sent(true));
    if matches!(e, Event::Sent(_)) {
        v.went(done, cx);
    }
    if !done {
        unfold(v, cx);
    }
    cx.invalidate();
}

/// Something is other than it was in the copies, or in another window.
pub fn told<V: Shows>(v: &mut V, told: &Told, cx: &mut Cx<V>) {
    let Some(w) = v.reader_ref().write.clone() else {
        // (A draft that another window let go shows here again.)
        if matches!(told, Told::Drafts) && v.reader_ref().conv.as_ref().is_some_and(|c| c.draft.is_some()) {
            draft(v, cx);
        }
        return;
    };
    match told {
        Told::Book(_) => w.update(cx, |w, cx| w.look_again(cx)),
        Told::Drafts => w.update(cx, |w, cx| w.renew(cx)),
        Told::Settings => w.update(cx, |_, cx| cx.invalidate()),
        _ => {}
    }
}

/// The keyboard goes to the draft that shows with the mail. False: there is
/// none.
pub fn into_letter<V: Shows>(v: &mut V, cx: &mut Cx<V>) -> bool {
    let Some(w) = v.reader_ref().write.clone() else { return false };
    let early = v.reader().heard();
    w.update(cx, |w, cx| {
        w.take_keys(cx);
        w.early(&early, cx);
    });
    true
}

/// A key while a letter is expected. False: none is, or it is a key of the
/// window's.
pub fn hears<V: Shows>(v: &mut V, e: &KeyDownEvent, cx: &mut Cx<V>) -> bool {
    let k = e.keystroke.modifiers;
    if k.control || k.alt || k.platform {
        return false;
    }
    let text = match e.keystroke.key.as_str() {
        "enter" => "\n",
        _ => e.keystroke.key_char.as_deref().unwrap_or_default(),
    };
    let r = v.reader();
    if r.deaf() {
        if e.keystroke.key == "backspace" {
            r.early.pop();
        }
        r.early.push_str(text);
        return true;
    }
    let Some(w) = r.write.clone().filter(|w| w.read(cx).is_coming()) else { return false };
    w.update(cx, |w, cx| w.early(text, cx));
    true
}

/// Whether the keyboard is in the answer.
pub fn writing<V: Shows>(v: &V, cx: &Cx<V>) -> bool {
    v.reader_ref().write.as_ref().is_some_and(|c| c.read(cx).has_keys(cx))
}

/// Escape in the answer, or next to one that nothing was written in. False:
/// it is the window's.
pub fn escape<V: Shows>(v: &mut V, cx: &mut Cx<V>) -> bool {
    if v.reader_ref().deaf() {
        v.reader().heard();
        return true;
    }
    let Some(c) = v.reader_ref().write.clone() else { return false };
    let keys = c.read(cx).has_keys(cx);
    if !keys && !c.read(cx).is_fresh() {
        return false;
    }
    if !c.update(cx, |c, cx| c.escape(cx)) {
        v.take_keys(cx);
    }
    true
}

/// The window closes, or goes on in another program.
pub fn lay_aside<V: Shows>(v: &mut V, cx: &mut Cx<V>) {
    if let Some(c) = v.reader().write.take() {
        c.update(cx, |c, cx| c.leave(cx));
    }
}

/// The menus of the answer, in place of the window's or beside them.
pub fn answer_menus<V: Shows>(v: &V, menus: &mut Vec<Menu>, cx: &Cx<V>) {
    let Some(c) = &v.reader_ref().write else { return };
    let c = c.read(cx);
    if c.has_keys(cx)
        && let Some(edit) = c.edit_menu(cx)
    {
        menus[1] = edit;
    }
    menus.insert(3, c.format_menu());
}

/// What a letter can do, for the top of the menu Message.
pub fn answer_items<V: Shows>(v: &V, menu: Menu, may: bool, cx: &WindowCx) -> Menu {
    let s = Settings::shared();
    let r = v.reader_ref();
    let menu = match &r.write {
        Some(c) => c.read(cx).send_items(menu).separator(),
        None => menu,
    };
    menu.item(w("Reply"), "reply")
        .english("Reply")
        .key("r")
        .detail(s.key_of("reply"))
        .enabled(may)
        .item(w("Reply to All"), "reply:all")
        .english("Reply to All")
        .shift_key("r")
        .detail(s.key_of("reply:all"))
        .enabled(may)
        .item(w("Forward"), "reply:forward")
        .english("Forward")
        .keys(s.key_of("reply:forward"))
        .enabled(may)
        .separator()
}

/// Opening and folding all messages, for the menu View.
pub fn fold_items<V: Shows>(v: &V, menu: Menu) -> Menu {
    let s = Settings::shared();
    let messages = v.reader_ref().conv.as_ref().map(|c| &c.messages[..]).filter(|m| m.len() > 1).unwrap_or_default();
    menu.item(w("Expand All"), "expand-all")
        .english("Expand All")
        .keys(s.key_of("expand-all"))
        .enabled(messages.iter().any(|m| !m.open))
        .item(w("Collapse All"), "collapse-all")
        .english("Collapse All")
        .keys(s.key_of("collapse-all"))
        .enabled(messages.iter().any(|m| m.open))
}

/// Why something at the provider of an account didn't come.
pub fn why_not(e: &Failure, account: &str) -> String {
    let at = hub().book().at(Some(account));
    match e {
        Failure::There(Fault::Unreachable(_)) => say!("This isn’t on this computer yet, and {} can’t be reached.", at),
        Failure::There(Fault::Unknown) => say!("{} doesn’t have this any more.", at),
        Failure::There(Fault::SignIn | Fault::NotAllowed) if Kind::of(account) == Kind::Fastmail => {
            w("Fastmail doesn’t accept the API token any more. Under Mail ▸ Accounts… you can give another one.").into()
        }
        Failure::There(Fault::SignIn | Fault::NotAllowed) => say!("{} doesn’t accept the sign-in. Sign in again in Integrations.", at),
        Failure::There(f) if f.is_ours() => no_keyring(*f == Fault::Locked).into(),
        Failure::There(f) => say!("{} didn’t send this: {}", at, f),
        Failure::Here(t) => say!("The copy on this computer can’t be used: {}", t),
    }
}

/// Asks the provider for what isn't here.
fn fetch<V: Shows>(v: &mut V, cx: &mut Cx<V>) {
    let r = v.reader();
    let Some(id) = r.id.clone() else { return };
    r.fetch = Fetch::Going;
    let (messenger, thread) = (cx.messenger(), id.thread);
    away(&id.account.clone(), move |s, api| sync::conversation(s, api, thread), move |done| _ = messenger.send(V::heard(Msg::Fetched(id, done))));
}

/// The person comes back from Datebook, maybe: the day beside an invitation
/// may be another now.
pub fn look_at_day<V: Shows>(v: &mut V, cx: &mut Cx<V>) {
    if v.reader_ref().conv.as_ref().is_some_and(|c| c.invite.is_some()) {
        read(v, cx);
    }
}

/// A mail that is looked at for a moment has been read.
pub fn seen_later<V: Shows>(v: &mut V, cx: &mut Cx<V>) {
    let Some(on) = v.reader().on().filter(|o| o.is(flag::UNREAD)) else { return };
    cx.after_do(READ_AFTER, move |v: &mut V, cx| message(v, Msg::Seen(on.id, on.upto), cx));
}

/// Opens a folded message, or folds an open one.
fn turn<V: Shows>(v: &mut V, n: usize, cx: &mut Cx<V>) {
    let r = v.reader();
    let Some(m) = r.conv.as_ref().and_then(|c| c.messages.get(n)) else { return };
    let (line, open, missing) = (m.line.n, m.open, m.line.kept == Kept::Head);
    if open {
        r.stands.open.remove(&line);
    } else {
        r.stands.open.insert(line);
    }
    if !open && missing && matches!(r.fetch, Fetch::Failed(_)) {
        fetch(v, cx);
    }
    read(v, cx);
}

/// Opens or folds all messages of a conversation. One that is alone stays
/// open.
fn turn_all<V: Shows>(v: &mut V, open: bool, cx: &mut Cx<V>) -> bool {
    let r = v.reader();
    let Some(c) = r.conv.clone().filter(|c| c.messages.len() > 1) else { return false };
    r.stands.open = if open { c.messages.iter().map(|m| m.line.n).collect() } else { HashSet::new() };
    // (What was folded for a letter isn't opened again behind the person's
    // back.)
    if !open && r.folded.is_some() {
        r.folded = Some(HashSet::new());
    }
    if open && matches!(r.fetch, Fetch::Failed(_)) && c.messages.iter().any(|m| m.line.kept == Kept::Head) {
        fetch(v, cx);
    }
    read(v, cx);
    true
}

type Job = Box<dyn FnOnce(&Outside) + Send>;

fn pictures_lane() -> mpsc::Sender<Job> {
    static LANE: OnceLock<olo_sync::Mutex<mpsc::Sender<Job>>> = OnceLock::new();
    let lane = LANE.get_or_init(|| {
        let (to, jobs) = mpsc::channel::<Job>();
        let (jobs, pictures) = (Arc::new(olo_sync::Mutex::new(jobs)), Arc::new(Outside::default()));
        for _ in 0..6 {
            let (jobs, pictures) = (jobs.clone(), pictures.clone());
            _ = std::thread::Builder::new().name("mailroom-pictures".into()).spawn(move || {
                loop {
                    let next = jobs.lock().unwrap().recv();
                    let Ok(job) = next else { return };
                    job(&pictures);
                }
            });
        }
        olo_sync::Mutex::new(to)
    });
    lane.lock().unwrap().clone()
}

/// Fetches a picture from the internet. `then` hears of it on another
/// thread.
pub fn from_outside(address: String, then: impl FnOnce(Option<(String, Vec<u8>)>) + Send + 'static) {
    if olo_net::online() { _ = pictures_lane().send(Box::new(move |p: &Outside| then(p.picture(&address)))) } else { then(None) }
}

/// The page asks for a picture: one of the mail's own, a small one of a
/// file, or one from the internet. Those that are held back never get
/// here, since the page has another address for them.
fn wants<V: Shows>(v: &mut V, want: Want, address: String, cx: &mut Cx<V>) {
    let messenger = cx.messenger();
    let r = v.reader();
    let (page, want, c, id, allowed) = match (want, &r.print) {
        (Want::Shown(want), _) => {
            let (Some(c), Some(id)) = (r.conv.clone(), r.id.clone()) else { return r.pane.picture(want, None) };
            (r.pane.page(), want, c, id, r.allowed)
        }
        (Want::Paper(want), Print::Going(_, job)) => (print::PAGE, want, job.conv.clone(), job.id.clone(), job.allowed),
        _ => return,
    };
    let none = move || _ = messenger.send(V::heard(Msg::Picture(page, want, None)));
    let messenger = cx.messenger();
    let set = Settings::shared().pictures;
    if let Some(remote) = address.strip_prefix(REMOTE) {
        if !c.messages.iter().any(|m| may_fetch(m, &c, allowed, set)) {
            return none();
        }
        return from_outside(remote.to_owned(), move |p| _ = messenger.send(V::heard(Msg::Picture(page, want, p))));
    }
    let name = address.strip_prefix("cid:").unwrap_or(&address).to_owned();
    let of_file = name.strip_prefix("olo-file-").and_then(|r| r.split_once('-')).and_then(|(p, n)| Some((p.parse::<usize>().ok()?, n.parse::<usize>().ok()?)));
    let found = match of_file {
        Some((part, n)) => c.messages.get(part).and_then(|m| Some((m.line.n, m.line.id.clone(), m.body.as_ref()?.files.get(n)?.at.clone()))),
        None => c.messages.iter().find_map(|m| {
            let at = m.body.as_ref()?.pictures.iter().find(|p| p.id == name || p.id.replace('@', "%40") == name)?.at.clone();
            Some((m.line.n, m.line.id.clone(), at))
        }),
    };
    let Some((n, message, at)) = found else { return none() };
    contents(&id, n, message, at, move |bytes| {
        let bytes = bytes.ok().and_then(|b| Some((kind_of(&b)?.to_owned(), b)));
        _ = messenger.send(V::heard(Msg::Picture(page, want, bytes)));
    });
}

/// Who asks for a picture: the page in the window, or the one for paper.
enum Want {
    Shown(u64),
    Paper(u64),
}

// ---- On paper ----

/// Asks where the mail goes: a printer or a PDF. It is printed as it shows
/// now, whatever the window does in the meantime.
fn print<V: Shows>(v: &mut V, cx: &mut Cx<V>) {
    let (book, now, messenger) = (v.book(), v.now(), cx.messenger());
    let r = v.reader();
    let (Some(id), Some(conv), Print::No) = (r.id.clone(), r.conv.clone(), &r.print) else { return };
    let (title, parts) = r.page_for(&book, &now, true);
    let job = Box::new(print::Job { id, conv, allowed: r.allowed, title, parts });
    r.print = Print::Asked;
    kit::show(kit::window_options(w("Print")), None, move |choice| _ = messenger.send(V::heard(Msg::Print(job, choice, None))));
}

/// Goes on with what the panel chose. A PDF asks for its name first.
fn prints<V: Shows>(v: &mut V, job: Box<print::Job>, choice: Option<Choose>, file: Option<PathBuf>, cx: &mut Cx<V>) {
    let messenger = cx.messenger();
    let r = v.reader();
    let Some(choice) = choice else {
        r.print = Print::No;
        return;
    };
    if choice.printer.is_none() && file.is_none() {
        let name = mail::safe_name(&format!("{}.pdf", if job.title.subject.is_empty() { w("Mail") } else { job.title.subject.clone().into() }));
        file_panel::show(w("Save as PDF"), FilePanel::save(downloads(), name).app(crate::APP_ID), move |a| {
            let (choice, file) = match a.result {
                PanelResult::Chosen(to) => (Some(choice), Some(to)),
                _ => (None, None),
            };
            messenger.send(V::heard(Msg::Print(job, choice, file)));
        });
        return;
    }
    r.note = Some(w("Preparing the pages…").into());
    let engine = print::start(&job, choice, file, move |step| _ = messenger.send(V::heard(Msg::Printing(step))));
    r.print = Print::Going(engine, job);
}

/// What a picture is, by how it begins.
fn kind_of(b: &[u8]) -> Option<&'static str> {
    Some(match b {
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [0xff, 0xd8, 0xff, ..] => "image/jpeg",
        [b'G', b'I', b'F', b'8', ..] => "image/gif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
        _ if b.len() > 12 && &b[4..12] == b"ftypavif" => "image/avif",
        _ if b.starts_with(b"BM") => "image/bmp",
        _ => {
            let head = String::from_utf8_lossy(&b[..b.len().min(512)]).to_ascii_lowercase();
            return head.contains("<svg").then_some("image/svg+xml");
        }
    })
}

/// The contents of a file of a message, from here or from the provider.
fn contents(id: &Id, n: i64, message: String, at: Where, then: impl FnOnce(Result<Vec<u8>, Failure>) + Send + 'static) {
    let account = id.account.to_string();
    match at {
        Where::Here(_) => hub().read(move |desk| {
            let bytes = desk.store(&account).and_then(|s| mail::file(s, n, &at));
            then(bytes.ok_or(Failure::There(Fault::Unknown)));
        }),
        Where::Away(part) => away(&account, move |s, api| sync::file(s, api, &message, &part), then),
    }
}

/// A file that the page's words name: `PART:N`.
fn file_named(c: &Conv, rest: &str) -> Option<(i64, String, File)> {
    let (part, n) = rest.split_once(':')?;
    let m = c.messages.get(part.parse::<usize>().ok()?)?;
    Some((m.line.n, m.line.id.clone(), m.body.as_ref()?.files.get(n.parse::<usize>().ok()?)?.clone()))
}

/// A folder of this session's own for files that are only looked at. It is
/// empty again after a restart.
pub fn looked_at() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from).join("mailroom")
}

pub fn downloads() -> PathBuf {
    olo_xdg::user_dir("DOWNLOAD").unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()))
}

/// Opens a file in the program for its kind.
fn open_file<V: Shows>(v: &mut V, rest: &str, cx: &mut Cx<V>) {
    let Some((id, (n, message, f))) = v.reader_ref().conv.as_ref().and_then(|c| Some((c.id.clone(), file_named(c, rest)?))) else { return };
    let messenger = cx.messenger();
    if let Some(why) = is_program(&f) {
        v.reader().note = Some(why);
        return cx.invalidate();
    }
    let (name, account) = (mail::safe_name(&f.name), id.account.clone());
    contents(&id, n, message, f.at, move |bytes| {
        let opened = bytes.map_err(|e| why_not(&e, &account)).and_then(|b| {
            let dir = looked_at().join(format!("{n}"));
            std::fs::create_dir_all(&dir).and_then(|()| olo_xdg::replace_file(&dir.join(&name), &b)).map_err(|e| e.to_string())?;
            crate::apps::open_file(&dir.join(&name))
        });
        if let Err(why) = opened {
            messenger.send(V::heard(Msg::Note(say!("“{}” can’t be opened: {}", name, why))));
        }
    });
}

/// Why this one isn't opened, when it is a program.
pub fn is_program(f: &File) -> Option<String> {
    runs(f).then(|| say!("“{}” is a program, so it isn’t opened from a mail. Save it if you trust the sender.", f.name))
}

/// A file that would do something by itself when it is opened.
fn runs(f: &File) -> bool {
    let end = f.name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    matches!(
        end.as_str(),
        "desktop" | "appimage" | "sh" | "run" | "bash" | "zsh" | "ksh" | "csh" | "fish" | "py" | "pl" | "rb" | "exe" | "msi" | "bat" | "cmd" | "com" | "scr" | "pif" | "lnk" | "hta" | "js" | "vbs" | "ps1" | "jar" | "rpm" | "deb" | "snap" | "flatpak" | "flatpakref" | "flatpakrepo"
    ) || matches!(f.kind.as_str(), "application/x-desktop" | "application/x-executable" | "application/x-sh" | "application/x-shellscript")
}

/// Writes a file under its own name, or one beside it when there is one.
fn put(dir: &std::path::Path, name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let path = olo_kit::save_folder::free_name(&dir.join(name), &[])?;
    olo_xdg::replace_file(&path, bytes)?;
    Ok(path)
}

/// Asks where, and saves a file there.
fn save_as<V: Shows>(v: &mut V, rest: &str, cx: &mut Cx<V>) {
    let Some((id, (n, message, f))) = v.reader_ref().conv.as_ref().and_then(|c| Some((c.id.clone(), file_named(c, rest)?))) else { return };
    let messenger = cx.messenger();
    file_panel::show(w("Save File"), FilePanel::save(downloads(), mail::safe_name(&f.name)).app(crate::APP_ID), move |a| {
        let PanelResult::Chosen(to) = a.result else { return };
        let account = id.account.clone();
        contents(&id, n, message, f.at, move |bytes| {
            let done = bytes.map_err(|e| why_not(&e, &account)).and_then(|b| olo_xdg::replace_file(&to, &b).map_err(|e| e.to_string()));
            let name = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
            messenger.send(V::heard(Msg::Note(match done {
                Ok(()) => say!("Saved “{}”.", name),
                Err(e) => say!("“{}” wasn’t saved: {}", name, e),
            })));
        });
    });
}

/// Saves all files of a message in Downloads.
fn save_all<V: Shows>(v: &mut V, part: &str, cx: &mut Cx<V>) {
    let Some((id, n, message, files)) = v.reader_ref().conv.as_ref().and_then(|c| {
        let m = c.messages.get(part.parse::<usize>().ok()?)?;
        Some((c.id.clone(), m.line.n, m.line.id.clone(), m.body.as_ref()?.files.clone()))
    }) else {
        return;
    };
    let messenger = cx.messenger();
    let (to, from) = mpsc::channel();
    let all = files.len();
    for f in files {
        let (to, name, account) = (to.clone(), mail::safe_name(&f.name), id.account.clone());
        contents(&id, n, message.clone(), f.at, move |b| _ = to.send((name, b.map_err(|e| why_not(&e, &account)))));
    }
    drop(to);
    let waits = std::thread::Builder::new().name("mailroom-save".into()).spawn(move || {
        let (dir, mut saved, mut why) = (downloads(), 0, String::new());
        for (name, bytes) in from {
            match bytes.and_then(|b| put(&dir, &name, &b).map_err(|e| e.to_string())) {
                Ok(_) => saved += 1,
                Err(e) => why = say!("“{}” wasn’t saved: {}", name, e),
            }
        }
        let place = olo_kit::save_folder::name(&dir);
        let said = if saved == all { count(saved, "Saved 1 file in {}.", "Saved {n} files in {}.").replace("{}", &place) } else { why };
        messenger.send(V::heard(Msg::Note(said)));
    });
    if let Err(e) = waits {
        tracing::warn!("no thread to save with: {e}");
    }
}

/// What the person chose for everyone whose pictures are held back here.
fn always<V: Shows>(v: &mut V) {
    let (book, r) = (v.book(), v.reader());
    let Some(c) = &r.conv else { return };
    let set = Settings::shared().pictures;
    let mut who: Vec<(String, Choice)> = Vec::new();
    for m in c.messages.iter().filter(|m| m.body.as_ref().is_some_and(|b| b.remote > 0) && !may_fetch(m, c, false, set)) {
        let email = m.line.from.email.clone();
        if !who.iter().any(|w| w.0 == email) {
            who.push((email.clone(), Choice { pictures: Some(true), ..book.choices.senders.get(&email).cloned().unwrap_or_default() }));
        }
    }
    hub().choose(move |own| who.iter().try_for_each(|(email, c)| own.choose(email, c)));
}

/// The commands that are about the mail that shows. None when it isn't one
/// of them.
pub fn command<V: Shows>(v: &mut V, command: &str, cx: &mut Cx<V>) -> Option<bool> {
    let (name, rest) = command.split_once(':').unwrap_or((command, ""));
    if let Some(w) = v.reader_ref().write.clone()
        && let Some(did) = w.update(cx, |w, cx| w.run(command, cx))
    {
        cx.invalidate();
        return Some(did);
    }
    if let Some(did) = more::command(v, name, rest, cx) {
        cx.invalidate();
        return Some(did);
    }
    let shows = v.reader_ref().conv.is_some();
    let done = match name {
        "show-both" => show_both(v, cx),
        "reply" | "reply-window" if v.may() => {
            let of = v.reader_ref().id.as_ref().map(|i| i.account.clone());
            if of.is_some_and(|key| crate::fastmail::sends_none(&key, cx)) {
                return Some(true);
            }
            if rest == "all" && asks_first(v, name == "reply-window", cx) {
                return Some(true);
            }
            let how = match rest {
                "all" | "everyone" => How::All,
                "forward" => How::Forward,
                _ => How::Sender,
            };
            ask(v, how, name == "reply-window", cx);
            true
        }
        "copy" => {
            v.reader().pane.copy(false);
            true
        }
        "copy-markdown" if shows => {
            // (What is chosen of it, or else all of it: the page knows.)
            let r = v.reader();
            r.as_markdown = r.pane.ask_words();
            if !r.as_markdown {
                copy_whole(v);
            }
            true
        }
        "select-all" => {
            v.reader_ref().pane.select_all();
            true
        }
        "show-pictures" if shows => {
            v.reader().allowed = true;
            renew(v, true);
            true
        }
        "always-pictures" if shows => {
            v.reader().allowed = true;
            always(v);
            renew(v, true);
            true
        }
        "next-message" | "previous-message" if shows => {
            step(v, name == "next-message", cx);
            true
        }
        "expand-all" | "collapse-all" if shows => turn_all(v, name == "expand-all", cx),
        "all-addresses" if shows => {
            let r = v.reader();
            let open: HashSet<i64> = r.conv.iter().flat_map(|c| &c.messages).filter(|m| m.open).map(|m| m.line.n).collect();
            r.full = if open.is_subset(&r.full) { HashSet::new() } else { open };
            renew(v, false);
            true
        }
        "night" if shows => {
            v.reader().night ^= true;
            renew(v, false);
            true
        }
        "zoom-in" | "zoom-out" | "zoom-usual" if shows => {
            grow(v, name);
            true
        }
        "find-in-mail" if shows => {
            find(v, cx);
            true
        }
        "found-next" | "found-previous" if v.reader_ref().find.is_some() => {
            look(v, name == "found-previous", cx);
            true
        }
        "find-end" => stop_finding(v, cx),
        "file" => {
            open_file(v, rest, cx);
            true
        }
        "file-save" => {
            save_as(v, rest, cx);
            true
        }
        "file-all" => {
            save_all(v, rest, cx);
            true
        }
        "gmail" if shows => {
            if let Some(a) = address_of(v) {
                crate::apps::open_page(&a);
            }
            true
        }
        "copy-link" if shows => {
            if let Some(a) = address_of(v) {
                clipboard::write(ClipboardItem::new_string(a));
                v.reader().note = Some(w("Copied the mail’s address at Gmail.").into());
            }
            true
        }
        "print" if shows => {
            print(v, cx);
            true
        }
        "save-mail" | "source" if shows => {
            keep(v, name == "source", cx);
            true
        }
        "try-again" => {
            v.reader().pane.try_again();
            fetch(v, cx);
            renew(v, true);
            true
        }
        _ => return None,
    };
    cx.invalidate();
    Some(done)
}

/// The page that a provider has for a conversation. Only Gmail has one.
pub fn page_of(account: &str, thread: &str) -> Option<String> {
    (Kind::of(account) == Kind::Google).then(|| mailroom_gmail::page(account, thread))
}

fn address_of<V: Shows>(v: &V) -> Option<String> {
    let c = v.reader_ref().conv.as_ref()?;
    page_of(&c.id.account, &c.thread)
}

/// The message as it came: to look at, or saved as a file.
fn keep<V: Shows>(v: &mut V, look: bool, cx: &mut Cx<V>) {
    let r = v.reader_ref();
    let Some(c) = r.conv.clone() else { return };
    let Some(m) = c.messages.get(r.pane.at_part()).filter(|m| m.open).or(c.messages.last()) else { return };
    let (account, n, messenger) = (c.id.account.clone(), m.line.n, cx.messenger());
    let name = mail::safe_name(&format!("{}.eml", if c.subject.is_empty() { "Mail" } else { &c.subject }));
    let write = move |to: PathBuf| {
        hub().read(move |desk| {
            let raw = desk.store(&account).and_then(|s| s.raw(n).ok()?).map(|r| r.0);
            let name = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let Some(raw) = raw else {
                messenger.send(V::heard(Msg::Note(w("This message isn’t on this computer yet.").into())));
                return;
            };
            let done = to.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| olo_xdg::replace_file(&to, &raw));
            match done {
                Ok(()) if look => {
                    if let Err(why) = crate::apps::open_file(&to) {
                        messenger.send(V::heard(Msg::Note(say!("“{}” can’t be opened: {}", name, why))));
                    }
                }
                Ok(()) => _ = messenger.send(V::heard(Msg::Note(say!("Saved “{}”.", name)))),
                Err(e) => _ = messenger.send(V::heard(Msg::Note(say!("“{}” wasn’t saved: {}", name, e)))),
            }
        });
    };
    if look {
        // (As text, which is what the source is for.)
        return write(looked_at().join(format!("{n}")).join(name.replace(".eml", ".txt")));
    }
    file_panel::show(w("Save Mail"), FilePanel::save(downloads(), name).app(crate::APP_ID), move |a| {
        if let PanelResult::Chosen(to) = a.result {
            write(to);
        }
    });
}

/// Another size for the designed mail of whoever wrote what shows.
fn grow<V: Shows>(v: &mut V, how: &str) {
    let r = v.reader_ref();
    let Some(c) = &r.conv else { return };
    let Some(m) = c.messages.get(r.pane.at_part()).filter(|m| m.open).or(c.messages.last()) else { return };
    let email = m.line.from.email.clone();
    let mut s = Settings::shared();
    let was = s.zoom.get(&email).copied().unwrap_or(1.0);
    let to = match how {
        "zoom-in" => (was * 1.1).min(3.0),
        "zoom-out" => (was / 1.1).max(0.5),
        _ => 1.0,
    };
    if (to - 1.0).abs() < 0.03 {
        _ = s.zoom.remove(&email)
    } else {
        _ = s.zoom.insert(email, to)
    }
    s.save();
    renew(v, false);
}

/// To the next message, opened when it was folded.
fn step<V: Shows>(v: &mut V, forward: bool, cx: &mut Cx<V>) {
    let r = v.reader();
    let Some(c) = r.conv.clone() else { return };
    let at = r.pane.at_part();
    if c.messages.is_empty() {
        return;
    }
    let next = if forward { (at + 1).min(c.messages.len() - 1) } else { at.saturating_sub(1) };
    if r.pane.places.get(next).is_none_or(|p| p.height == 0.0) {
        r.together = false;
        renew(v, false);
    }
    let r = v.reader();
    if !c.messages[next].open {
        r.pane.go_when_there(next);
        return turn(v, next, cx);
    }
    r.pane.show_part(next);
}

fn find<V: Shows>(v: &mut V, cx: &mut Cx<V>) {
    if v.reader().find.is_none() {
        let field = text_field(cx, |f| f.name(w("Find in This Mail")).hint(w("Find in this mail")).no_controls());
        cx.subscribe(&field, |v: &mut V, e: &TextFieldEvent, cx| match e {
            TextFieldEvent::Changed => look(v, false, cx),
            TextFieldEvent::Entered => look(v, false, cx),
            _ => {}
        });
        v.reader().find = Some(Find { field, found: None });
    }
    if let Some(f) = &v.reader().find {
        f.field.focus(cx);
    }
    cx.invalidate();
}

fn look<V: Shows>(v: &mut V, back: bool, cx: &mut Cx<V>) {
    let r = v.reader();
    let Some(f) = &r.find else { return };
    let words = f.field.read(cx).text().trim().to_owned();
    r.pane.find((!words.is_empty()).then_some(words), back);
    cx.invalidate();
}

/// False when nothing was looked for.
pub fn stop_finding<V: Shows>(v: &mut V, cx: &mut Cx<V>) -> bool {
    let r = v.reader();
    if r.find.take().is_none() {
        return false;
    }
    r.pane.find(None, false);
    cx.invalidate();
    true
}

/// Whether the keyboard is in the field for words in this mail.
pub fn finding<V: Shows>(v: &V, cx: &Cx<V>) -> bool {
    v.reader_ref().find.as_ref().is_some_and(|f| f.field.read(cx).is_focused())
}

/// A link that says it leads somewhere else than it does.
fn differs(shown: &str, link: &str) -> Option<String> {
    let host = |a: &str| {
        let a = a.trim().to_ascii_lowercase();
        let rest = a.split_once("://").map_or(a.as_str(), |p| p.1).to_owned();
        let h = rest.split(['/', '?', '#', ' ']).next().unwrap_or_default().trim_start_matches("www.").to_owned();
        (h.contains('.') && !h.contains('@') && h.split('.').next_back().is_some_and(|e| e.len() >= 2 && e.chars().all(char::is_alphabetic)) && !h.contains(' ')).then_some(h)
    };
    let shown_host = (!shown.trim().contains(' ')).then(|| host(shown)).flatten()?;
    let real = host(link)?;
    let same = real == shown_host || real.ends_with(&format!(".{shown_host}")) || shown_host.ends_with(&format!(".{real}"));
    (!same).then_some(real)
}

/// What the page asks for.
pub fn on_page<V: Shows>(v: &mut V, what: OnPage, cx: &mut Cx<V>) {
    match what {
        OnPage::Wants(want, address) => wants(v, Want::Shown(want), address, cx),
        OnPage::Whole => {}
        OnPage::Words(words) => {
            if std::mem::take(&mut v.reader().as_markdown) {
                if words.trim().is_empty() {
                    copy_whole(v);
                } else {
                    v.reader().pane.copy(true);
                    v.reader().note = Some(w("Copied as Markdown.").into());
                }
                cx.invalidate();
            } else if let Some((how, window)) = v.reader().asking.take() {
                answer(v, how, window, words, cx);
            }
        }
        OnPage::Look => read(v, cx),
        OnPage::Found(n) => {
            if let Some(f) = &mut v.reader().find {
                f.found = Some(n);
            }
            cx.invalidate();
        }
        OnPage::Link(link) if link.starts_with("mailto:") => {
            if !v.book().read_only {
                crate::letter::link(&link);
            }
        }
        OnPage::Link(link) => {
            let shown = v.reader_ref().pane.over_words.clone().unwrap_or_default();
            let Some(real) = differs(&shown, &link) else {
                crate::apps::open_page(&link);
                return;
            };
            // (The oldest trick in mail.)
            let said = format!("{}\n\n{link}", say!("The mail shows “{}”, but the link goes to {}.", shown.trim(), real));
            olo_kit::widgets::open_alert(cx, &w("This link leads somewhere else"), "warning", &said, &[&w("Cancel"), &w("Open Anyway")], move |n, _| {
                if *n == Some(1) {
                    crate::apps::open_page(&link);
                }
            });
        }
        OnPage::Act(act) => {
            let (name, rest) = act.split_once(':').unwrap_or((&act, ""));
            match name {
                "part" => {
                    if let Ok(n) = rest.parse() {
                        turn(v, n, cx);
                    }
                }
                "earlier" => {
                    v.reader().together = false;
                    renew(v, false);
                    cx.invalidate();
                }
                "people" => {
                    let r = v.reader();
                    let Some(n) = rest.parse::<usize>().ok().and_then(|n| Some(r.conv.as_ref()?.messages.get(n)?.line.n)) else { return };
                    if !r.full.remove(&n) {
                        r.full.insert(n);
                    }
                    renew(v, false);
                    cx.invalidate();
                }
                "who" => {
                    if let (Some(who), Some(at)) = (someone(v, rest), v.reader_ref().pane.where_is(&act)) {
                        crate::sender::open(v, who, Some(at), cx);
                    }
                }
                "file" => open_file(v, rest, cx),
                "save" => save_all(v, rest, cx),
                "label" => {
                    let menu = label_menu(v, rest);
                    if let (Some(menu), Some(at)) = (menu, v.reader_ref().pane.where_is(&act)) {
                        v.menu_at(menu, point(at.left(), at.bottom()), cx);
                    }
                }
                _ => {}
            }
        }
        OnPage::Menu(at, link, thing) => {
            let menu = match (link, thing.as_deref().and_then(|t| t.split_once(':'))) {
                (Some(link), _) => {
                    let mail = link.strip_prefix("mailto:").map(|a| a.split('?').next().unwrap_or(a).to_owned());
                    let menu = Menu::new(w("Link"));
                    match mail {
                        Some(a) => to_address(menu, &a, v.book().read_only),
                        None => menu.item(w("Open Link"), format!("open-link:{link}")).item(w("Copy Link"), format!("copy-text:{link}")),
                    }
                }
                (None, Some(("file", rest))) => Menu::new(w("File"))
                    .item(w("Open"), format!("file:{rest}"))
                    .item(w("Save As…"), format!("file-save:{rest}"))
                    .separator()
                    .item(w("Save All in Downloads"), format!("file-all:{}", rest.split(':').next().unwrap_or("0"))),
                (None, Some(("who", rest))) if let Some(who) = someone(v, rest) => {
                    to_address(Menu::new(who.shown().to_owned()), &who.email, v.book().read_only).separator().item(w("Show All"), format!("go:search:from:{} ", who.email))
                }
                (None, Some(("label", rest))) => label_menu(v, rest).unwrap_or_else(|| v.menu(cx)),
                _ => Menu::new(w("Mail"))
                    .item(w("Copy"), "copy")
                    .key("c")
                    .item(w("Copy as Markdown"), "copy-markdown")
                    .shortcut(alt("c"))
                    .item(w("Select All"), "select-all")
                    .separator()
                    .submenu(v.menu(cx)),
            };
            v.menu_at(menu, at, cx);
        }
    }
}

/// Who stands there in a heading: “1:to:0”.
fn someone<V: Shows>(v: &V, at: &str) -> Option<Address> {
    let mut at = at.split(':');
    let m = v.reader_ref().conv.as_ref()?.messages.get(at.next()?.parse::<usize>().ok()?)?;
    those(m, at.next()?).get(at.next()?.parse::<usize>().ok()?).cloned()
}

fn to_address(menu: Menu, a: &str, read_only: bool) -> Menu {
    menu.item(w("New Mail to This Address"), format!("new-mail:{a}")).enabled(!read_only).item(w("Copy Address"), format!("copy-text:{a}"))
}

fn label_menu<V: Shows>(v: &V, id: &str) -> Option<Menu> {
    let c = v.reader_ref().conv.as_ref()?;
    let may = v.may();
    Some(Menu::new(w("Label")).item(w("Show This Label"), format!("go:label:{}:{id}", c.id.account)).item(w("Remove Label"), format!("remove-label:{id}")).enabled(may))
}

// ---- What shows ----

/// The bar under the header: one fact, with what can be done about it.
fn bar<V: Shows>(v: &mut V, cx: &mut Cx<V>) -> Option<Element> {
    let r = v.reader_ref();
    let p = theme::palette();
    if let Some(f) = &r.find {
        let said = match f.found {
            _ if f.field.read(cx).text().trim().is_empty() => String::new(),
            Some(0) => w("Not found").into(),
            Some(n) => count(n as usize, "1 place", "{n} places"),
            None => String::new(),
        };
        let row = div()
            .w_full()
            .h(px(BAR))
            .px(px(m::WINDOW_INSET))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(m::TIGHT))
            .child(div().w(px(240.0)).max_w_full().min_w_0().child(TextControl::new(cx, &f.field)))
            .child(tool("found-previous", w("Previous Place"), Mark::Up, does(cx, "found-previous")))
            .child(tool("found-next", w("Next Place"), Mark::Down, does(cx, "found-next")))
            .child(div().flex_1().min_w_0().child(StringView::new(said).dim(true).cut(true)))
            .child(tool("find-end", w("Close"), Mark::Cross, does(cx, "find-end")));
        return Some(edged(row, &p));
    }
    let c = r.conv.clone()?;
    let n = held(&c, r.allowed, Settings::shared().pictures);
    let wide = if r.wide > 0.0 { r.wide } else { f32::from(cx.viewport_size().width) };
    let row = || div().w_full().h(px(BAR)).px(px(m::WINDOW_INSET)).flex().flex_row().items_center().gap(px(m::SPACING));
    let button = |word: SharedString, id: &'static str| Button::new(word).id(id).small().beside(style::PLAIN_SIZE).on_click(does(cx, id));
    let quiet = |said: String| div().flex_1().min_w_0().child(StringView::new(said).color(style::secondary_text(&p)).cut(true));
    let from = sender(&c);
    let choice = from.as_ref().and_then(|f| v.book().choices.senders.get(&f.email).cloned()).unwrap_or_default();
    let may = v.may();
    // Someone who is kept out, or who nobody decided about yet.
    if choice.is_blocked() {
        let said = quiet(w("You blocked this sender. Their mail goes to Trash.").into());
        return Some(edged(row().child(sign(Mark::Block)).child(said).child(button(w("Unblock"), "unblock").enabled(may)), &p));
    }
    if let Some(o) = c.other.as_ref().filter(|_| !choice.is_let_in()) {
        let said = if o.name.is_empty() { w("The name shows another address than it came from.").into() } else { say!("The name is {}’s, the address isn’t.", o.short()) };
        let said = div().flex_1().min_w_0().child(StringView::new(said).bold(true).cut(true));
        let row = row().child(sign(Mark::Warning)).child(said).child(button(w("Show Both"), "show-both"));
        return Some(edged(row.child(button(w("Block"), "block").enabled(may)), &p));
    }
    if c.new && !c.refused {
        let said = if n > 0 {
            count(n, "Its picture is held back.", "Its pictures are held back.")
        } else if c.held {
            w("It waits until you decide.").into()
        } else {
            String::new()
        };
        let mut row = row().child(sign(Mark::Person));
        row = if wide > 330.0 { row.child(crate::view::line(w("First mail from this address."), style::PLAIN_SIZE, true)) } else { row };
        row = row.child(quiet(if wide > 330.0 { said } else { w("First mail").into() }));
        // (Return is for the mail, so neither is the default.)
        return Some(edged(row.child(button(w("Accept"), "accept")).child(button(w("Block"), "block").enabled(may)), &p));
    }
    // A mailing list, with the way off it.
    let list = c.messages.iter().rev().find(|m| !m.mine()).filter(|m| matches!(m.line.group, Group::Newsletters | Group::Notifications) && m.body.as_ref().is_some_and(|b| b.leave.is_some()));
    // When it comes back by itself, and that nobody hears of answers.
    let waits = c.times.iter().find(|t| !t.back).filter(|_| n == 0);
    if let Some(t) = waits {
        let when = words::ahead(&words::at(t.at * 1000, &v.now()), &v.now());
        let (said, word, does) = match t.wait {
            Wait::Snooze => (say!("It comes back {}.", when), w("Back to the Inbox"), "to-inbox"),
            Wait::Answer => (say!("It comes back {} when nobody answers.", when), w("Don’t Wait"), "stop-waiting"),
        };
        return Some(edged(row().child(sign(if t.wait == Wait::Snooze { Mark::Clock } else { Mark::Waiting })).child(quiet(said)).child(button(word, does).enabled(may)), &p));
    }
    if n == 0 && c.muted {
        return Some(edged(row().child(sign(Mark::Mute)).child(quiet(w("Muted. Answers don’t come in the inbox.").into())).child(button(w("Unmute"), "unmute").enabled(may)), &p));
    }
    if n == 0
        && let Some(b) = c.blind.filter(|_| reaches_others(&c))
    {
        let said = match b {
            Blind::Said => w("You’re on Bcc. The others don’t see that you got this."),
            Blind::Unnamed => w("This mail doesn’t name you. The others may not know that you got it."),
        };
        return Some(edged(row().child(sign(Mark::People)).child(quiet(said.into())), &p));
    }
    if n == 0 {
        let m = list.filter(|_| !c.refused)?;
        let more = Button::new(w("Sender")).id("sender").menu().small().beside(style::PLAIN_SIZE).on_click(does(cx, "sender"));
        let row = row().child(sign(Mark::News));
        let row = match choice.unsubscribed {
            Some(at) => row.child(quiet(say!("You left this list on {}.", words::date(at)))).child(more).child(button(w("Block"), "block").enabled(may)),
            None => {
                let from = if wide > 440.0 { vec![crate::view::line(w("Mailing list from"), style::PLAIN_SIZE, false)] } else { Vec::new() };
                let name = div().flex_1().min_w_0().child(StringView::new(m.line.from.shown().to_owned()).bold(true).cut(true));
                row.child(div().flex_1().min_w_0().flex().flex_row().gap(px(4.0)).children(from).child(name)).child(more).child(button(w("Unsubscribe…"), "unsubscribe"))
            }
        };
        return Some(edged(row, &p));
    }
    let said = count(n, "1 picture from the internet is held back.", "{n} pictures from the internet are held back.");
    let who: HashSet<&str> = c.messages.iter().filter(|m| m.body.as_ref().is_some_and(|b| b.remote > 0)).map(|m| m.line.from.email.as_str()).collect();
    let mut row = row().child(sign(Mark::Picture)).child(quiet(said)).child(button(w("Show"), "show-pictures"));
    if wide > 480.0 && !c.refused {
        row = row.child(button(if who.len() > 1 { w("Always for These Senders") } else { w("Always for This Sender") }, "always-pictures"));
    }
    if wide > 640.0 && !c.refused && list.is_some() && choice.unsubscribed.is_none() {
        row = row.child(button(w("Unsubscribe…"), "unsubscribe"));
    }
    Some(edged(row, &p))
}

/// An answer to everyone goes to more people than the sender.
fn reaches_others(c: &Conv) -> bool {
    c.answers.1.len() > c.answers.0.len()
}

/// The two addresses that go with one name.
fn show_both<V: Shows>(v: &V, cx: &mut Cx<V>) -> bool {
    let Some((o, from)) = v.reader_ref().conv.as_ref().and_then(|c| Some((c.other.clone()?, sender(c)?))) else { return false };
    let said = if o.name.is_empty() {
        say!("The name says {}. The mail came from {}.", o.email, from.email)
    } else {
        say!("You write to {} at {}. This mail came from {}. Ask them another way if you aren’t sure.", o.short(), o.email, from.email)
    };
    let me = cx.view_ref();
    // (Escape takes the first button when none is called “Cancel”, and that
    // in English: Olo says it in the person's language.)
    open_alert(cx, &w("Two Addresses"), "warning", &said, &[&w("Trust This Address"), "Cancel"], move |n, cx| {
        if *n == Some(0) {
            me.update(cx, |v: &mut V, cx| v.does("accept", cx));
        }
    });
    true
}

/// Asks before an answer to everyone, when the others may not know that the
/// person got the mail. False when there is nothing to ask.
fn asks_first<V: Shows>(v: &V, window: bool, cx: &mut Cx<V>) -> bool {
    let Some(b) = v.reader_ref().conv.as_ref().filter(|c| reaches_others(c)).and_then(|c| c.blind) else { return false };
    let said = match b {
        Blind::Said => w("You’re on Bcc, so the others don’t see that you got this mail. An answer to everyone tells them."),
        Blind::Unnamed => w("This mail doesn’t name you, so the others may not know that you got it. An answer to everyone tells them."),
    };
    let me = cx.view_ref();
    open_alert(cx, &w("Reply to Everyone"), "info", &said, &[&w("Cancel"), &w("Reply to All")], move |n, cx| {
        if *n == Some(1) {
            me.update(cx, move |v: &mut V, cx| v.does(if window { "reply-window:everyone" } else { "reply:everyone" }, cx));
        }
    });
    true
}

fn sign(k: Mark) -> Element {
    canvas(move |g, b| marks::mark(g, k, b.center(), style::secondary_text(&theme::palette()))).paint_key(k as u64).w(px(marks::SIGN)).h(px(marks::SIGN)).flex_shrink_0()
}

fn edged(row: Element, p: &Palette) -> Element {
    let line = canvas(|g, b| style::hline_above(g, b.left(), b.right(), b.bottom(), marks::line(&theme::palette()))).paint_key(12).absolute().inset_0();
    div().relative().w_full().flex_shrink_0().bg(style::c(p.panel_background)).child(line).child(row).into_element()
}

pub fn does<V: Shows>(cx: &Cx<V>, command: &'static str) -> impl Fn(&ClickEvent, &mut olo_kit::WindowCx) + 'static {
    cx.listener(move |v: &mut V, _: &ClickEvent, cx| v.does(command, cx))
}

/// The line at the foot: where a link leads, and which mail of the list
/// this is.
/// The buttons that answer: who gets it is in their words.
fn answers<V: Shows>(v: &V) -> Vec<(&'static str, [SharedString; 2], Mark)> {
    let Some(c) = v.reader_ref().conv.as_ref().filter(|c| v.may() && c.messages.iter().any(|m| m.goes.is_none())) else { return Vec::new() };
    let (one, all) = &c.answers;
    let names = |l: &[String]| match l {
        [] => None,
        [a] => Some(a.clone()),
        [a, b] => Some(say!("{} and {}", a, b)),
        [a, rest @ ..] => Some(say!("{} and {} others", a, figure(rest.len()))),
    };
    let word = |l: &[String], plain: SharedString| names(l).map_or(plain, |n| say!("Reply to {}", n).into());
    let mut out = vec![("reply", [word(one, w("Reply")), w("Reply")], Mark::Reply)];
    if all.len() > one.len() {
        out.push(("reply:all", [word(all, w("Reply to All")), w("Reply to All")], Mark::ReplyAll));
    }
    out.push(("reply:forward", [w("Forward"), w("Forward")], Mark::Forward));
    out
}

fn foot<V: Shows>(v: &mut V, cx: &mut Cx<V>) -> Element {
    let p = theme::palette();
    let r = v.reader_ref();
    let failed = matches!(r.fetch, Fetch::Failed(_));
    let said = match (&r.pane.over, &r.note, &r.fetch) {
        (Some(link), ..) => link.strip_prefix("mailto:").unwrap_or(link).to_owned(),
        (None, Some(n), _) => n.clone(),
        (None, None, Fetch::Failed(why)) => why.clone(),
        _ => String::new(),
    };
    let line = canvas(|g, b| {
        let p = theme::palette();
        style::fill_rect(g, style::snap(g, b), style::c(p.panel_background));
        style::hline(g, b.left(), b.right(), b.top(), marks::line(&p));
    })
    .paint_key(5)
    .absolute()
    .inset_0();
    let answers = if r.write.is_some() { Vec::new() } else { answers(v) };
    // (One that goes later is the last of its conversation.)
    let waits = r.conv.as_ref().and_then(|c| c.messages.last()?.goes).filter(|g| g.1 > v.now().timestamp().as_second() + 60 && v.may());
    let high = if answers.is_empty() && waits.is_none() { FOOT } else { ANSWERS };
    let mut row = div().relative().w_full().h(px(high)).flex_shrink_0().px(px(m::WINDOW_INSET)).flex().flex_row().items_center().gap(px(m::TIGHT)).child(line);
    let place = v.place().map(|(at, of)| (at, of, say!("{} of {}", figure(at), figure(of))));
    let beside = place.as_ref().map_or(0.0, |p| style::text_width_app(&p.2, style::PLAIN_SIZE, &marks::plain()).ceil() + 2.0 * TOOL + 4.0 * m::TIGHT);
    let (r, mut room) = (v.reader_ref(), v.reader_ref().wide - 2.0 * m::WINDOW_INSET - beside);
    if let Some((n, _)) = waits.filter(|_| r.pane.over.is_none() && !failed) {
        for (word, command) in [(w("Edit…"), "hold"), (w("Send Now"), "hurry")] {
            let on = cx.listener(move |v: &mut V, _: &ClickEvent, cx| v.does(&format!("{command}:{n}"), cx));
            room -= button_width(&word, false) + m::TIGHT;
            row = row.child(Button::new(word).id(command).beside(style::PLAIN_SIZE).on_click(on));
        }
    }
    // (Where a link leads takes their place while the pointer is on it.)
    if r.pane.over.is_none() && !failed {
        for (id, words, k) in &answers {
            // Whole names where they fit, then only what it does, then only
            // the sign.
            let wide = |at: usize| answers.iter().map(|a| style::text_width_app(&a.1[at], style::PLAIN_SIZE, &marks::plain()) + marks::SIGN + 8.0 + 28.0 + m::TIGHT).sum::<f32>();
            row = match (0..2).find(|at| wide(*at) <= room) {
                Some(at) => row.child(signed(id, words[at].clone(), *k, false, does(cx, id))),
                None if room >= answers.len() as f32 * (TOOL + m::TIGHT) => row.child(tool(*id, words[1].clone(), *k, does(cx, id))),
                // (The Message menu has them.)
                None => row,
            };
        }
    }
    row = row.child(div().flex_1().min_w_0().child(StringView::new(said).color(style::secondary_text(&p)).cut(true)));
    if failed {
        row = row.child(Button::new(w("Try Again")).id("try-again").small().beside(style::PLAIN_SIZE).on_click(does(cx, "try-again")));
    }
    if let Some((at, of, said)) = place {
        row = row
            .child(StringView::new(said).color(style::secondary_text(&p)))
            .child(tool("previous", w("Previous"), Mark::Up, does(cx, "previous")).enabled(at > 1))
            .child(tool("next", w("Next"), Mark::Down, does(cx, "next")).enabled(at < of));
    }
    row.into_element()
}

/// The words of a mail that can't be drawn.
fn plain<V: Shows>(v: &mut V, why: String, cx: &mut Cx<V>) -> Element {
    let p = theme::palette();
    let r = v.reader_ref();
    let mut all = div().w_full().p(px(m::WINDOW_INSET)).flex().flex_col().gap(px(m::STACK));
    let said = say!("{} These are its words without the layout.", why);
    all = all.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(m::SPACING))
            .child(div().flex_1().min_w_0().child(StringView::new(said).color(style::secondary_text(&p)).wrap(true)))
            .child(Button::new(w("Try Again")).id("try-again").small().on_click(does(cx, "try-again"))),
    );
    if let Some(c) = &r.conv {
        all = all.child(StringView::new(c.subject.clone()).size(sized().heading()).bold(true).wrap(true));
        for m in c.messages.iter().filter(|m| m.open) {
            let words = m.body.as_ref().map_or_else(String::new, |b| b.words.trim().to_owned());
            all = all.child(StringView::new(m.line.from.shown().to_owned()).bold(true).cut(true)).child(StringView::new(words).size(sized().plain()).wrap(true));
        }
    }
    div().size_full().bg(style::c(p.document_background)).child(ScrollView::new(&r.scroll).border(false).auto_hide(true).child(all)).into_element()
}

/// How wide a button with only a sign is.
const TOOL: f32 = 26.0;
/// So long nothing that is typed does anything after a letter was taken away.
const DEAF: Duration = Duration::from_secs(3);
/// How long an answer waits for the page to say which words are chosen.
const SAYS: Duration = Duration::from_millis(600);
/// Round a letter below the mail.
const ROUND: f32 = 14.0;
/// Lower than this there is no room for the mail above its answer.
const BOTH: f32 = 300.0;
/// An answer that wants so much gets it before the mail above it.
const COSY: f32 = 310.0;
/// Between a mail that is cut off and its answer.
const CUT: f32 = 8.0;

/// How high the mail and its answer are, in so much room. The mail gets
/// close to half when both want more than there is.
fn shares(room: f32, mail: f32, letter: f32) -> (f32, f32) {
    if room < BOTH {
        return (0.0, (room - ROUND).max(0.0));
    }
    let both = room - ROUND;
    if mail + letter <= both {
        return (mail.floor(), letter);
    }
    // (What is cut off keeps clear of what comes below it.)
    let mail = mail.min((both - CUT - letter).max(room * 0.42)).min((both - CUT - letter.min(COSY)).max(room * 0.25)).floor();
    (mail, letter.min(both - CUT - mail))
}

/// The mail with its bar and its foot. The header is the window's.
pub fn view<V: Shows>(v: &mut V, cx: &mut Cx<V>) -> Element {
    let bar = bar(v, cx);
    let write = v.reader_ref().write.clone();
    // (An answer that is written needs the room.)
    let tall = f32::from(cx.viewport_size().height);
    let card = if write.is_some() && tall < 760.0 { None } else { invite::card(v, v.reader_ref().wide, cx) };
    let alone = v.reader_ref().conv.as_ref().is_none_or(|c| c.messages.is_empty());
    // (By its name it is another box than the one with "nothing chosen" that
    // was here: a box that keeps its size isn't told of it.)
    let mut all = div()
        .id("reader")
        .size_full()
        .flex()
        .flex_col()
        .on_bounds_changed(cx.listener(|v: &mut V, b: &Bounds<Pixels>, cx| {
            let to = f32::from(b.size.width);
            if v.reader_ref().wide != to {
                v.reader().wide = to;
                cx.invalidate();
            }
        }))
        .children(bar)
        .children(card);
    let page = |v: &mut V, cx: &mut Cx<V>| match v.reader_ref().pane.trouble.clone() {
        Some(why) => plain(v, why, cx),
        None => pane::body(v, cx),
    };
    let Some(write) = write else {
        let (body, foot) = (page(v, cx), foot(v, cx));
        return all.child(div().flex_1().min_h_0().w_full().child(body)).child(foot).into_element();
    };
    let area = v.reader_ref().area;
    let about = v.reader_ref().on().filter(|_| v.reader_ref().in_inbox(&v.book()) && !alone).map(|on| (on, v.list_at()));
    let wide = (area.0 - 2.0 * ROUND).max(0.0);
    let (mail, letter) = write.update(cx, |w, cx| {
        if w.about.is_some() != about.is_some() {
            cx.invalidate();
        }
        w.about = about;
        if wide <= 0.0 { (0.0, 0.0) } else { (0.0, w.wants(wide, cx)) }
    });
    let natural = match v.reader_ref().pane.high() {
        _ if v.reader_ref().pane.trouble.is_some() => area.1 * 0.42,
        0.0 => 120.0,
        h => h,
    };
    let (mail, letter) = if alone { (mail, area.1 - 2.0 * ROUND) } else { shares(area.1, natural, letter) };
    write.update(cx, |w, cx| w.set_room((wide, letter.max(0.0)), cx));
    let above = if mail <= 0.0 {
        ROUND / 2.0
    } else if mail < natural.floor() {
        CUT
    } else {
        0.0
    };
    // (It has a name for the same reason. With a foot under it, it is as large
    // as the box with only the mail was.)
    let both = div()
        .id("mail-and-letter")
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .bg(style::c(pane::ground(&theme::palette())))
        .on_bounds_changed(cx.listener(|v: &mut V, b: &Bounds<Pixels>, cx| {
            let to = (f32::from(b.size.width), f32::from(b.size.height));
            if v.reader_ref().area != to {
                v.reader().area = to;
                cx.invalidate();
            }
        }))
        .children((mail > 0.0).then(|| div().w_full().h(px(mail)).flex_shrink_0().child(page(v, cx))))
        .child(div().ml(px(ROUND)).mt(px(if alone { ROUND } else { above })).w(px(wide)).h(px(letter.max(0.0))).flex_shrink_0().child(&*write));
    all = all.child(both);
    // (With an answer below the mail its foot has nothing to say, unless a
    // link or a fault has.)
    if foot_says(v) {
        all = all.child(foot(v, cx));
    }
    all.into_element()
}

fn foot_says<V: Shows>(v: &V) -> bool {
    let r = v.reader_ref();
    r.pane.over.is_some() || r.note.is_some() || matches!(r.fetch, Fetch::Failed(_))
}

/// Everyone who may read this, for the header of a window of its own.
pub fn title_of(c: &Conv) -> SharedString {
    if c.subject.is_empty() { w("(no subject)") } else { c.subject.clone().into() }
}

/// The sender that a command about a sender means: of the last message that
/// the person didn't write.
pub fn sender(c: &Conv) -> Option<Address> {
    c.messages.iter().rev().find(|m| !m.mine()).map(|m| m.line.from.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_that_says_another_address() {
        for (shown, link) in
            [("https://bank.example/login", "https://bank.example.evil.test/login"), ("www.bank.example", "http://evil.test/bank.example"), ("bank.example", "https://track.test/c?u=bank.example")]
        {
            assert!(differs(shown, link).is_some(), "{shown} {link}");
        }
        for (shown, link) in [
            ("Read more", "https://evil.test"),
            ("https://shop.example/a", "https://www.shop.example/a?x=1"),
            ("mona@shop.example", "https://a.test"),
            ("shop.example", "https://click.shop.example/1"),
            ("", "https://a.test"),
            ("e.g.", "https://a.test"),
        ] {
            assert!(differs(shown, link).is_none(), "{shown} {link}");
        }
    }

    #[test]
    fn a_program_is_not_opened() {
        let f = |name: &str, kind: &str| File { name: name.into(), kind: kind.into(), size: 1, at: Where::Here(1) };
        assert!(runs(&f("photo.jpg.desktop", "image/jpeg")) && runs(&f("x", "application/x-sh")) && !runs(&f("cover.pdf", "application/pdf")));
    }
}
