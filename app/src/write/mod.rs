//! A letter that is being written: under the mail that it answers, or in a
//! window of its own. Both are this one view.

mod look;
pub mod open;
pub mod people;
mod sign;
mod text;

pub(crate) use look::quiet_button;

use std::{
    cell::Cell,
    collections::{BTreeSet, HashMap},
    ops::Range,
    path::PathBuf,
    time::{Duration, Instant},
};

use mailroom_engine::{
    answer::{self, Doubt, How},
    clock,
    model::Address,
    post::{Along, Draft, From, Piece, State},
};
use olo_kit::{
    Child, ClipboardItem, Cx, FocusHandle, KeyDownEvent, Menu, Pixels, Point, ScrollHandle, SharedString, TimerId, WindowCx, agent, clipboard,
    editor::{self, Editor, EditorHost},
    file_panel::{self, FilePanel, PanelResult},
    spell,
    undo::edit_items_named,
    widgets::{TextField, TextFieldEvent, open_alert, text_field},
};
use olo_sync::Mutex;

use crate::{
    acts::{On, Reply},
    at::At,
    begin::{self, Drawn, Letter, THEIRS, Why},
    forms,
    hub::hub,
    later,
    outbox::{self, Go},
    rich::{
        self, Doc,
        doc::{self, Align, Change, List, Style},
        table,
    },
    settings::Settings,
    words::{self, w},
};
use text::{Pasted, Text};

/// So long nobody types before it is kept, and so long at the most.
const PAUSE: Duration = Duration::from_millis(800);
const MOST: Duration = Duration::from_secs(5);
/// So many people are offered.
const HINTS: usize = 6;

/// What its window hears.
pub enum Event {
    /// Nothing was written, or it was laid aside: it needs no place now.
    Closed,
    /// It is on its way. Whether the conversation is done with it.
    Sent(bool),
    /// It goes on in a window of its own, under this number.
    Window(i64),
    /// Another program sent it or threw it away.
    Gone,
    /// The draft that was to show wasn't there any more as it was read.
    Lost,
    /// It wants another height.
    Sized,
    /// A text that is no letter changed.
    Written,
}

/// The people that go with what is typed.
#[derive(Default)]
struct Hints {
    /// Which field they are for.
    at: usize,
    list: Vec<Address>,
    chosen: usize,
    asked: u64,
}

struct Misspelled {
    at: Range<usize>,
    guesses: Vec<String>,
}

/// Where the text that is chosen begins and ends, for the bar beside it: how
/// far in, and how far down from what shows first. Before that, what it was
/// so for: the text, its width, the part, and what shows first.
type ChosenAt = ((u64, u32, Range<usize>, usize), Option<(f32, f32, f32)>);

pub struct Write {
    /// Under a mail, and not in a window of its own.
    pub card: bool,
    /// Only a text with its tools: a signature or a template.
    bare: bool,
    /// It went, and can come back for the seconds of Undo Send.
    pub waits: bool,
    /// The keyboard is somewhere in it.
    within: FocusHandle,
    /// All addresses and the subject have a row.
    full: bool,
    /// None: it is on its way.
    letter: Option<Letter>,
    /// The account of the mail that it answers.
    home: String,
    /// Why it can't be written.
    trouble: Option<String>,
    doc: Doc,
    pictures: HashMap<String, Drawn>,
    /// All that was ever added. What the text no longer shows stays behind
    /// when the mail goes.
    along: Vec<Along>,
    editor: Editor,
    /// To, Cc and Bcc: what is typed of the next address.
    inputs: [Child<TextField>; 3],
    subject: Child<TextField>,
    /// Which of those have a row.
    rows: [bool; 3],
    hints: Hints,
    timer: Option<TimerId>,
    since: Option<Instant>,
    /// Goes up with every change, and what it was when it was kept.
    version: u64,
    kept: u64,
    /// The person wrote in it.
    written: bool,
    sending: bool,
    sent: bool,
    note: Option<String>,
    pasted: Option<Pasted>,
    spell: Option<Misspelled>,
    /// The original, once it was left out.
    left: Option<Piece>,
    quote_shown: bool,
    quote_scroll: ScrollHandle,
    /// What is done with it when it goes.
    pub about: Option<(On, At)>,
    /// Where it stands in the window: its width and height.
    room: Cell<(f32, f32)>,
    /// The height of the text: for which text and width.
    high: Cell<Option<(u64, u32, f32)>>,
    /// The pointer is choosing text.
    pressed: bool,
    chosen_at: Option<ChosenAt>,
    /// Where that bar is, from the top left of the text, and how wide.
    beside: Option<(f32, f32, f32)>,
    claim: Option<open::Claim>,
    /// Another window has it.
    away: Option<i64>,
    /// All of a long list of people shows.
    unfolded: bool,
    /// It gets the keyboard, and hears of no key before it is drawn. Whether
    /// that is in To.
    coming: Option<bool>,
    /// It was drawn, and can hear of keys.
    drawn: bool,
    /// The height that its owner knows it wants.
    told: f32,
    /// Its rows, in a window too low for all, and the one with the keyboard.
    rows_scroll: ScrollHandle,
    row_on: Cell<Option<usize>>,
    /// Where the rows of people and the subject are.
    spans: Vec<(f32, f32)>,
    /// The menu with the signatures stands in the row above the text.
    sign_above: bool,
    /// The file under the text that was clicked.
    file_on: Option<String>,
}

/// The kit's editor has no name for agents, so its window gives it one.
fn name_text(cx: &mut WindowCx, name: SharedString) {
    agent::tree_from(cx, move |cx, mut tree| {
        for n in tree.nodes().iter_mut().filter(|n| n.role == "TextInput" && n.name.is_none()) {
            n.name = Some(name.to_string());
        }
        tree.finish(cx);
    });
}

impl Write {
    /// `focus`: the person asked for it, and goes on typing here.
    pub fn new(cx: &mut Cx<Write>, why: Why, card: bool, focus: bool, claim: Option<open::Claim>) -> Write {
        let mut v = Write::empty(cx, card);
        name_text(cx, w("Message"));
        v.claim = claim;
        // (What is typed before it is there isn't lost, and is in the field
        // that the keyboard would be in.)
        if focus {
            let to = match &why {
                Why::Answer { how, .. } => *how == How::Forward,
                Why::New { to, .. } => to.is_empty(),
                _ => false,
            };
            if to {
                v.inputs[0].focus(cx)
            } else {
                v.enter_text(cx)
            }
            v.coming = Some(to);
        }
        v.begin(why, focus, cx);
        v
    }

    /// Only a text, for what isn't a letter.
    pub fn bare(cx: &mut Cx<Write>) -> Write {
        name_text(cx, w("Text"));
        Write { bare: true, ..Write::empty(cx, false) }
    }

    /// Another text in place of what is there.
    pub fn set_text(&mut self, d: Doc, cx: &mut Cx<Self>) {
        self.doc = d;
        self.high.set(None);
        self.editor.reset(self.doc.text());
        cx.invalidate();
    }

    pub fn doc(&self) -> &Doc {
        &self.doc
    }

    fn empty(cx: &mut Cx<Write>, card: bool) -> Write {
        let names = [w("To"), w("Cc"), w("Bcc")];
        let inputs = names.map(|n| text_field(cx, |f| f.name(n).no_controls().keeps_enter()));
        for (at, f) in inputs.iter().enumerate() {
            cx.subscribe(f, move |v: &mut Write, e: &TextFieldEvent, cx| match e {
                TextFieldEvent::Changed => v.typed(at, cx),
                TextFieldEvent::Entered => _ = v.next_field(at, cx),
                _ => {}
            });
        }
        let subject = text_field(cx, |f| f.name(w("Subject")).no_controls().keeps_enter().max_len(900));
        cx.subscribe(&subject, |v: &mut Write, e: &TextFieldEvent, cx| match e {
            TextFieldEvent::Changed => {
                let said = v.subject.read(cx).text().trim().to_owned();
                if let Some(l) = v.letter.as_mut().filter(|l| l.draft.subject != said) {
                    l.draft.subject = said;
                    v.touched(cx);
                }
            }
            TextFieldEvent::Entered => v.enter_text(cx),
            _ => {}
        });
        Write {
            card,
            bare: false,
            waits: false,
            within: FocusHandle::new(),
            full: !card,
            letter: None,
            home: String::new(),
            trouble: None,
            doc: Doc::new(String::new(), None),
            pictures: HashMap::new(),
            along: Vec::new(),
            editor: Editor::new(),
            inputs,
            subject,
            rows: [true, false, false],
            hints: Hints::default(),
            timer: None,
            since: None,
            version: 0,
            kept: 0,
            written: false,
            sending: false,
            sent: false,
            note: None,
            pasted: None,
            spell: None,
            left: None,
            quote_shown: false,
            quote_scroll: ScrollHandle::new(),
            about: None,
            room: Cell::default(),
            high: Cell::default(),
            pressed: false,
            chosen_at: None,
            beside: None,
            claim: None,
            away: None,
            unfolded: false,
            coming: None,
            drawn: false,
            told: 0.0,
            rows_scroll: ScrollHandle::new(),
            row_on: Cell::default(),
            spans: Vec::new(),
            sign_above: false,
            file_on: None,
        }
    }

    fn begin(&mut self, why: Why, focus: bool, cx: &mut Cx<Self>) {
        let doer = cx.doer();
        hub().read(move |desk| {
            let l = begin::begin(desk, &hub().book(), &why).map(Box::new);
            doer.run(move |v: &mut Write, cx| v.loaded(l, focus, cx));
        });
    }

    fn loaded(&mut self, l: Result<Box<Letter>, String>, focus: bool, cx: &mut Cx<Self>) {
        cx.invalidate();
        let mut l = match l {
            Ok(l) => *l,
            Err(e) => {
                self.trouble = Some(e);
                return cx.emit(Event::Lost);
            }
        };
        // (A window has it before it is read. An answer that became another
        // mail has a new number.)
        if self.claim.is_none() || self.letter.as_ref().is_some_and(|was| was.n != l.n) {
            self.claim = open::claim(l.n);
        }
        let Some(claim) = &self.claim else {
            self.away = Some(l.n);
            return;
        };
        let doer = Mutex::new(cx.doer());
        claim.raises(move || _ = doer.lock().unwrap().run(|_: &mut Write, cx| cx.activate_window()));
        self.away = None;
        let typed = std::mem::replace(&mut self.doc, std::mem::replace(&mut l.doc, Doc::new(String::new(), None)));
        self.pictures = std::mem::take(&mut l.pictures);
        self.along = l.draft.along.clone();
        self.home = l.account.clone();
        self.written = l.saved.is_some();
        (self.left, self.quote_shown, self.trouble) = (None, false, None);
        self.rows = [true, !l.draft.cc.is_empty(), !l.draft.bcc.is_empty()];
        // (A mail that answers nothing needs its subject.)
        self.full |= l.draft.answers.is_none();
        self.subject.update(cx, |f, cx| f.set_text(&l.draft.subject, cx));
        let (to, fresh) = (l.draft.to.is_empty(), l.draft.answers.is_none() && l.saved.is_none());
        let empty = l.draft.subject.is_empty();
        self.letter = Some(l);
        self.high.set(None);
        self.editor.reset(self.doc.text());
        let end = self.doc.text().len();
        self.editor.select(self.doc.text(), end..end);
        // (A space is something too.)
        if !typed.text().is_empty() {
            let mut typed = typed;
            typed.dress(&self.doc.usual.clone());
            let change = self.doc.insert_doc(end..end, &typed, end..end, "Typing");
            let to = change.removed.start + change.inserted;
            self.changed(change, to..to);
            self.touched(cx);
        }
        if focus {
            if to {
                self.inputs[0].focus(cx);
                if !self.inputs[0].read(cx).text().is_empty() {
                    self.typed(0, cx);
                }
            } else if fresh && empty {
                self.subject.focus(cx);
            } else {
                self.enter_text(cx);
            }
        }
    }

    pub fn n(&self) -> Option<i64> {
        self.letter.as_ref().map(|l| l.n)
    }

    /// The name of its window.
    pub fn title(&self) -> SharedString {
        match &self.letter {
            Some(l) if !l.draft.subject.is_empty() => l.draft.subject.clone().into(),
            Some(l) if l.draft.answers.is_some() => w("Answer"),
            _ => w("New Mail"),
        }
    }

    /// Whether the keyboard is in it.
    pub fn has_keys(&self, cx: &WindowCx) -> bool {
        self.within.contains_focused(cx)
    }

    /// Nothing was written in it yet.
    pub fn is_fresh(&self) -> bool {
        !self.written && self.version == self.kept
    }

    /// The field that has the keyboard.
    fn field(&self, cx: &WindowCx) -> Option<&Child<TextField>> {
        self.inputs.iter().chain([&self.subject]).find(|f| f.read(cx).is_focused())
    }

    /// The keyboard goes to the text. (Drawn again: the caret is there now.)
    fn enter_text(&mut self, cx: &mut Cx<Self>) {
        self.editor.focus(cx);
        cx.invalidate();
    }

    pub fn take_keys(&mut self, cx: &mut Cx<Self>) {
        if !self.drawn {
            self.coming = Some(false);
        }
        self.enter_text(cx);
        cx.invalidate();
    }

    /// It has the keyboard, and doesn't hear of it yet.
    pub fn is_coming(&self) -> bool {
        self.coming.is_some()
    }

    /// What was typed for one that didn't come.
    pub fn unheard(&self) -> String {
        if self.letter.is_none() { self.doc.text().to_owned() } else { String::new() }
    }

    /// What was typed before it was here.
    pub fn early(&mut self, text: &str, cx: &mut Cx<Self>) {
        if text.is_empty() {
            return;
        }
        if self.coming == Some(true) {
            let said = format!("{}{}", self.inputs[0].read(cx).text(), text.replace('\n', ","));
            self.inputs[0].update(cx, |f, cx| {
                f.set_text(said, cx);
                f.caret_to_end(cx);
            });
            if self.letter.is_some() {
                self.typed(0, cx);
            }
            return;
        }
        let end = self.doc.text().len();
        let change = self.doc.replace(end..end, text, end..end);
        let to = change.removed.start + change.inserted;
        self.changed(change, to..to);
        // (`loaded` puts it in the letter that is still being read.)
        if self.letter.is_some() {
            self.touched(cx);
        }
        cx.invalidate();
    }

    fn is_forward(&self) -> bool {
        self.letter.as_ref().is_some_and(|l| l.draft.forward)
    }

    // ---- People ----

    fn list(&mut self, at: usize) -> Option<&mut Vec<Address>> {
        let d = &mut self.letter.as_mut()?.draft;
        Some(match at {
            0 => &mut d.to,
            1 => &mut d.cc,
            _ => &mut d.bcc,
        })
    }

    fn typed(&mut self, at: usize, cx: &mut Cx<Self>) {
        let said = self.inputs[at].read(cx).text().to_owned();
        // (With a comma or a space after it, an address is whole.)
        let whole = said.contains([',', ';', '\n']) || said.ends_with(' ') && people::is_address(said.trim());
        if whole && !people::read(&said).0.is_empty() {
            self.take_typed(at, cx);
            return;
        }
        self.hints.asked += 1;
        self.note = None;
        let (asked, words) = (self.hints.asked, said.trim().to_owned());
        if words.is_empty() {
            self.hints.list.clear();
            return cx.invalidate();
        }
        let not = self.letter.as_ref().map(|l| l.draft.everyone()).unwrap_or_default();
        let doer = cx.doer();
        hub().find(move |desk| {
            let list = begin::suggest(desk, &words, &not, HINTS);
            doer.run(move |v: &mut Write, cx| {
                if v.hints.asked == asked {
                    v.hints = Hints { at, list, chosen: 0, asked };
                    cx.invalidate();
                }
            });
        });
    }

    fn end_hints(&mut self) {
        self.hints.asked += 1;
        self.hints.list.clear();
    }

    /// Makes what was typed into people. False: some of it is no address.
    fn take_typed(&mut self, at: usize, cx: &mut Cx<Self>) -> bool {
        let said = self.inputs[at].read(cx).text().to_owned();
        if said.trim().is_empty() {
            return true;
        }
        let (all, rest) = people::read(&said);
        if !all.is_empty() {
            self.inputs[at].update(cx, |f, cx| {
                f.set_text(&rest, cx);
                f.caret_to_end(cx);
            });
            self.end_hints();
            self.add(at, all, cx);
        }
        rest.is_empty()
    }

    fn add(&mut self, at: usize, all: Vec<Address>, cx: &mut Cx<Self>) {
        let was = self.letter.as_ref().map(|l| l.draft.everyone()).unwrap_or_default();
        let first = was.is_empty();
        let Some(list) = self.list(at) else { return };
        // (Typed or pasted as an address alone.)
        let mut bare: Vec<Address> = all.iter().filter(|a| a.name.is_empty()).cloned().collect();
        for a in all {
            if !was.contains(&a.email) && !list.iter().any(|x| x.email == a.email) {
                list.push(a);
            }
        }
        self.rows[at] = true;
        self.people_changed(first, cx);
        if bare.is_empty() {
            return;
        }
        let doer = cx.doer();
        hub().find(move |desk| {
            begin::named(desk, &mut bare);
            bare.retain(|a| !a.name.is_empty());
            if bare.is_empty() {
                return;
            }
            doer.run(move |v: &mut Write, cx| {
                let Some(l) = v.letter.as_mut().filter(|_| !v.sending) else { return };
                let d = &mut l.draft;
                for a in d.to.iter_mut().chain(&mut d.cc).chain(&mut d.bcc).filter(|a| a.name.is_empty()) {
                    if let Some(b) = bare.iter().find(|b| b.email == a.email) {
                        a.name = b.name.clone();
                    }
                }
                v.touched(cx);
            });
        });
    }

    fn people_changed(&mut self, first: bool, cx: &mut Cx<Self>) {
        self.touched(cx);
        let Some(l) = &mut self.letter else { return };
        let gets = l.draft.everyone();
        l.left_out.retain(|a| !gets.contains(&a.email));
        // Who writes follows from who gets it, until the person says so.
        let to = l.draft.to.first().or(l.draft.cc.first()).cloned();
        let (true, false, None, Some(to)) = (first, l.fixed, &l.draft.answers, to) else { return };
        if l.mine.len() < 2 {
            return;
        }
        let (doer, mine) = (cx.doer(), l.mine.clone());
        hub().find(move |desk| {
            let last = begin::last_from(desk, &mine, &to);
            let mut to = [to];
            begin::named(desk, &mut to);
            let [to] = to;
            doer.run(move |v: &mut Write, cx| {
                let Some(l) = v.letter.as_mut().filter(|l| !l.fixed) else { return };
                let usual = begin::usual_from(&l.mine, &hub().book());
                begin::from(l, last, Some(&to), usual);
                v.doc.usual = begin::look_of(l);
                v.touched(cx);
            });
        });
    }

    /// Return in a field for people.
    fn next_field(&mut self, at: usize, cx: &mut Cx<Self>) -> bool {
        if !self.take_hint(at, cx) {
            let empty = self.inputs[at].read(cx).text().trim().is_empty();
            if !self.take_typed(at, cx) {
                self.not_address(at, cx);
            } else if empty {
                self.after_people(cx);
            }
        }
        true
    }

    fn after_people(&mut self, cx: &mut Cx<Self>) {
        if self.full && self.subject.read(cx).text().trim().is_empty() {
            self.subject.focus(cx)
        } else {
            self.enter_text(cx)
        }
        cx.invalidate();
    }

    fn not_address(&mut self, at: usize, cx: &mut Cx<Self>) {
        let said = self.inputs[at].read(cx).text().trim().to_owned();
        self.note = Some(say!("“{}” isn’t an address.", said));
        self.inputs[at].focus(cx);
        cx.invalidate();
    }

    /// Takes the person that is lit in the list under the field.
    fn take_hint(&mut self, at: usize, cx: &mut Cx<Self>) -> bool {
        let Some(who) = self.hints.list.get(self.hints.chosen).filter(|_| self.hints.at == at).cloned() else { return false };
        // (An address that was typed whole is meant as it is.)
        let said = self.inputs[at].read(cx).text().trim().to_lowercase();
        if people::is_address(&said) && said != who.email {
            return false;
        }
        self.end_hints();
        self.inputs[at].update(cx, |f, cx| f.set_text("", cx));
        self.add(at, vec![who], cx);
        true
    }

    /// A key in a field for people, before the field sees it.
    fn field_key(&mut self, at: usize, e: &KeyDownEvent, cx: &mut Cx<Self>) -> bool {
        let k = e.keystroke.modifiers;
        if k.control || k.alt || k.platform {
            return false;
        }
        let (open, n) = (!self.hints.list.is_empty() && self.hints.at == at, self.hints.list.len());
        let empty = self.inputs[at].read(cx).text().is_empty();
        match e.keystroke.key.as_str() {
            "down" if open => self.hints.chosen = (self.hints.chosen + 1) % n,
            "up" if open => self.hints.chosen = (self.hints.chosen + n - 1) % n,
            "escape" if open => self.end_hints(),
            "tab" if !k.shift && !empty => {
                if !self.take_hint(at, cx) && !self.take_typed(at, cx) {
                    self.not_address(at, cx);
                }
            }
            "tab" if !k.shift => match (at + 1..3).find(|n| self.rows[*n]) {
                Some(next) => self.inputs[next].focus(cx),
                None if self.full => self.subject.focus(cx),
                None => self.enter_text(cx),
            },
            "backspace" if empty => {
                let last = self.list(at).and_then(Vec::pop);
                if last.is_none() {
                    return false;
                }
                self.people_changed(false, cx);
            }
            _ => return false,
        }
        cx.invalidate();
        true
    }

    /// The keyboard left a field: what is an address in it becomes one.
    fn left_field(&mut self, at: usize, cx: &mut Cx<Self>) {
        self.take_typed(at, cx);
        self.end_hints();
        cx.invalidate();
    }

    // ---- What was written ----

    fn touched(&mut self, cx: &mut Cx<Self>) {
        self.version += 1;
        if self.bare {
            cx.emit(Event::Written);
            return cx.invalidate();
        }
        self.note = None;
        let since = *self.since.get_or_insert_with(Instant::now);
        if since.elapsed() < MOST
            && let Some(t) = self.timer.take()
        {
            cx.cancel(t);
        }
        if self.timer.is_none() {
            self.timer = Some(cx.after_do(PAUSE, |v: &mut Write, cx| {
                v.timer = None;
                v.save(false, cx);
            }));
        }
        cx.invalidate();
    }

    /// What goes along: a picture only while the text or the quote shows it.
    fn goes(&self) -> Vec<Along> {
        let quote = self.letter.as_ref().map_or("", |l| &l.draft.quote.html);
        let shown: BTreeSet<&str> = self.doc.pictures().map(|p| p.cid.as_str()).collect();
        self.along.iter().filter(|a| a.cid.is_empty() || shown.contains(a.cid.as_str()) || quote.contains(&a.cid)).cloned().collect()
    }

    /// The letter as it is now.
    fn draft(&self) -> Option<Draft> {
        let l = self.letter.as_ref()?;
        let mut d = Draft { doc: self.doc.keep(), text: begin::piece(&self.doc), along: self.goes(), ..l.draft.clone() };
        if l.account != self.home
            && let Some(a) = &mut d.answers
        {
            // (Another account doesn't have that conversation.)
            (a.thread, a.message) = (String::new(), String::new());
        }
        Some(d)
    }

    fn too_large(&self, size: u64) -> Option<String> {
        let account = self.letter.as_ref().map(|l| l.account.as_str()).unwrap_or_default();
        let most = outbox::most(account);
        (size > most).then(|| say!("With its files this mail is {}, and {} takes {}.", words::size(size), hub().book().at(Some(account)), words::size(most)))
    }

    /// Its files are more than its provider takes.
    fn heavy(&self) -> Option<String> {
        let size = self.goes().iter().map(|a| a.size * 78 / 57).sum::<u64>();
        self.too_large(size)
    }

    /// Keeps it on this computer. From there it goes to Gmail's drafts once
    /// nobody writes in it for a while, or at once when it is laid `aside`.
    fn save(&mut self, aside: bool, cx: &mut Cx<Self>) {
        if let Some(t) = self.timer.take() {
            cx.cancel(t);
        }
        self.since = None;
        let changed = self.version != self.kept;
        if self.sending || self.sent || !(changed || aside && self.written) {
            return;
        }
        let (Some(d), Some(l)) = (self.draft(), &self.letter) else { return };
        let (n, account, doer) = (l.n, l.account.clone(), cx.doer());
        (self.kept, self.written) = (self.version, true);
        hub().job(move |desk| {
            let mut new = None;
            let mut done = begin::save(desk, n, &account, &d, aside);
            if changed && done == Ok(None) {
                // Nothing that was written is lost.
                done = begin::anew(desk, &account, &d).map(|m| {
                    new = Some(m);
                    Some(clock::seconds())
                });
            }
            doer.run(move |v: &mut Write, cx| v.saved(done, new, cx));
        });
    }

    fn saved(&mut self, done: Result<Option<i64>, String>, new: Option<i64>, cx: &mut Cx<Self>) {
        cx.invalidate();
        match done {
            Ok(at) => {
                if let Some(l) = &mut self.letter {
                    l.saved = at.or(l.saved);
                    if let Some(n) = new {
                        l.n = n;
                        l.draft.along.clear();
                        l.state = State::Writing;
                    }
                }
                if let Some(n) = new {
                    self.claim.as_ref().inspect(|c| c.moves(n));
                    let files = !std::mem::take(&mut self.along).is_empty();
                    let said = w("Another program sent this draft or threw it away. What you write now is a new one.");
                    self.note = Some(if files { format!("{said} {}", w("Add its files again.")) } else { said.into() });
                }
                if let Some(l) = self.letter.as_mut().filter(|l| matches!(l.state, State::Refused | State::Late | State::Unsure)) {
                    l.state = State::Writing;
                }
            }
            Err(e) => {
                self.kept = u64::MAX;
                self.note = Some(say!("This couldn’t be kept: {}", e));
            }
        }
    }

    /// Something changed in the copies: whether the draft is still as this
    /// window has it.
    pub fn look_again(&mut self, cx: &mut Cx<Self>) {
        if self.letter.as_ref().is_some_and(|l| l.account.is_empty()) {
            return self.renew(cx);
        }
        let Some(n) = self.n().filter(|_| self.written && !self.sending && !self.sent && self.away.is_none()) else { return };
        let doer = cx.doer();
        hub().job(move |desk| {
            let now = desk.own().and_then(|o| o.draft(n)).map(|k| k.map(|k| (k.state, k.why)));
            doer.run(move |v: &mut Write, cx| {
                if v.n() != Some(n) || v.sending || v.sent {
                    return;
                }
                match now {
                    // (With something new in it the next save tells.)
                    Ok(None) if v.version == v.kept => cx.emit(Event::Gone),
                    Ok(Some((state, why))) => {
                        if let Some(l) = v.letter.as_mut().filter(|l| l.state != state && (state == State::Elsewhere || l.state == State::Elsewhere)) {
                            (l.state, l.why) = (state, why);
                            cx.invalidate();
                        }
                    }
                    _ => {}
                }
            });
        });
    }

    /// Signatures, templates or addresses changed, or another window let a
    /// draft go.
    pub fn renew(&mut self, cx: &mut Cx<Self>) {
        if let Some(n) = self.away.filter(|n| !open::is_open(*n)) {
            self.away = None;
            return self.begin(Why::Ours(n), false, cx);
        }
        let doer = cx.doer();
        hub().find(move |desk| {
            let lists = begin::lists(desk, &hub().book());
            doer.run(move |v: &mut Write, cx| {
                if let Some(l) = &mut v.letter {
                    begin::take(l, lists);
                    cx.invalidate();
                    // (There was no account before.)
                    if l.account.is_empty() && !l.mine.is_empty() {
                        let usual = begin::usual_from(&l.mine, &hub().book());
                        begin::from(l, None, None, usual);
                        v.doc.usual = begin::look_of(l);
                        v.touched(cx);
                    }
                }
            });
        });
    }

    /// Its window goes on without it: what was written stays as a draft, and
    /// what wasn't is forgotten.
    pub fn leave(&mut self, cx: &mut Cx<Self>) {
        for at in 0..3 {
            self.take_typed(at, cx);
        }
        if let Some(n) = self.n().filter(|_| !self.sent && self.away.is_none()) {
            if self.written || self.version != self.kept {
                self.save(true, cx);
            } else {
                hub().job(move |desk| begin::close(desk, n));
            }
        }
        self.claim = None;
    }

    /// Keeps it at once, and says which one it is: its window closes for an
    /// upgrade.
    pub fn keep_now(&mut self, cx: &mut Cx<Self>) -> Option<i64> {
        for at in 0..3 {
            self.take_typed(at, cx);
        }
        self.save(true, cx);
        self.n().filter(|_| !self.sent)
    }

    /// Another program sent it or threw it away while a window shows it.
    pub fn gone(&mut self, cx: &mut Cx<Self>) {
        self.trouble = Some(w("This draft was sent or thrown away in another program.").into());
        self.sent = true;
        cx.invalidate();
    }

    /// It couldn't go. It is a letter again, with the reason.
    pub fn back(&mut self, n: i64, cx: &mut Cx<Self>) {
        (self.sent, self.sending, self.waits) = (false, false, false);
        // (What stands here is what it was sent with, and not typed early.)
        self.doc = Doc::new(String::new(), None);
        self.editor.reset("");
        self.kept = self.version;
        self.begin(Why::Ours(n), true, cx);
    }

    /// Escape: the list of people, then the letter when nothing was written,
    /// then only the keyboard. False: the window has it to itself.
    pub fn escape(&mut self, cx: &mut Cx<Self>) -> bool {
        if !self.hints.list.is_empty() {
            self.end_hints();
            cx.invalidate();
            return true;
        }
        if self.card && self.is_fresh() {
            cx.emit(Event::Closed);
            return true;
        }
        false
    }

    // ---- Sending ----

    fn send(&mut self, done: bool, later: Option<i64>, cx: &mut Cx<Self>) {
        if self.sending || self.letter.is_none() {
            return;
        }
        for at in 0..3 {
            if !self.take_typed(at, cx) {
                return self.not_address(at, cx);
            }
        }
        cx.invalidate();
        let Some(d) = self.draft() else { return };
        if d.everyone().is_empty() {
            self.note = Some(w("Who is it for?").into());
            return self.inputs[0].focus(cx);
        }
        if let Some(no) = self.too_large(d.size()) {
            self.note = Some(no);
            return;
        }
        if self.letter.as_ref().is_some_and(|l| l.account.is_empty()) {
            self.note = Some(w("There is no account to send it from. Sign in to one under Integrations in Preferences.").into());
            return;
        }
        self.sending = true;
        let templates = self.letter.as_ref().map(|l| l.templates.clone()).unwrap_or_default();
        let (words, doer) = (self.doc.text().to_owned(), cx.doer());
        hub().find(move |desk| {
            let doubts = begin::doubts(desk, &d, &words, &templates);
            doer.run(move |v: &mut Write, cx| v.doubted(doubts, done, later, cx));
        });
    }

    fn doubted(&mut self, doubts: Vec<Doubt>, done: bool, later: Option<i64>, cx: &mut Cx<Self>) {
        if doubts.is_empty() {
            return self.go(done, later, cx);
        }
        let said: Vec<String> = doubts
            .iter()
            .map(|d| match d {
                Doubt::File(word) => say!("The text says “{}”, and there is no file with it.", word),
                Doubt::Subject => w("It has no subject.").into(),
                Doubt::Blank(b) => say!("“{}” is still empty.", b),
                Doubt::Alike(new, known) => say!("You never wrote to {}. You did write to {}.", new, known),
            })
            .collect();
        let blank = doubts.iter().find_map(|d| if let Doubt::Blank(b) = d { Some(b.clone()) } else { None });
        let me = cx.view_ref();
        let shown = open_alert(cx, &w("Send This Mail?"), "warning", &said.join("\n\n"), &[&w("Cancel"), &w("Send Anyway")], move |n: &Option<usize>, cx| {
            let (yes, blank) = (*n == Some(1), blank.clone());
            me.update(cx, move |v: &mut Write, cx| {
                if yes {
                    return v.go(done, later, cx);
                }
                v.sending = false;
                if let Some(at) = blank.and_then(|b| Some((v.doc.text().find(&b)?, b.len()))) {
                    v.editor.select(v.doc.text(), at.0..at.0 + at.1);
                }
                v.enter_text(cx);
                cx.invalidate();
            });
        });
        if shown.is_none() {
            self.sending = false;
        }
    }

    fn go(&mut self, done: bool, later: Option<i64>, cx: &mut Cx<Self>) {
        if let Some(t) = self.timer.take() {
            cx.cancel(t);
        }
        let (Some(draft), Some(l)) = (self.draft(), &self.letter) else { return };
        self.sending = true;
        let doer = cx.doer();
        let go = Go { n: l.n, account: l.account.clone(), draft, later, done: self.about.clone().filter(|_| done), window: !self.card };
        let done = go.done.is_some();
        self.waits = later.is_none();
        outbox::send(go, move |r| {
            doer.run(move |v: &mut Write, cx| match r {
                Ok(()) => {
                    (v.sent, v.claim) = (true, None);
                    cx.emit(Event::Sent(done));
                }
                Err(why) => {
                    v.sending = false;
                    v.note = Some(why);
                    cx.invalidate();
                }
            });
        });
        cx.invalidate();
    }

    fn discard(&mut self, cx: &mut Cx<Self>) {
        let Some(l) = &self.letter else { return cx.emit(Event::Closed) };
        let (n, account, thread) = (l.n, l.account.clone(), l.draft.answers.as_ref().map(|a| a.thread.clone()).unwrap_or_default());
        // (What wasn't kept yet comes back with ⌘Z too.)
        self.save(false, cx);
        self.sent = true;
        outbox::throw(Reply { n, account, thread, window: !self.card });
        cx.emit(Event::Closed);
    }

    /// Answers someone else than it did, or passes the mail on.
    fn answer(&mut self, how: How, cx: &mut Cx<Self>) {
        let Some(l) = &self.letter else { return };
        let Some(message) = l.original else { return };
        let (doer, home, mine) = (cx.doer(), self.home.clone(), l.mine.clone());
        if how != How::Forward && !l.draft.forward {
            hub().read(move |desk| {
                let got = begin::people(desk, &mine, &home, message, how);
                doer.run(move |v: &mut Write, cx| {
                    if let (Some((to, cc, out)), Some(l)) = (got, &mut v.letter) {
                        (l.draft.to, l.draft.cc, l.left_out) = (to, cc, out);
                        v.rows[1] |= !l.draft.cc.is_empty();
                        v.touched(cx);
                        v.enter_text(cx);
                    }
                });
            });
            return;
        }
        if how == How::Forward && l.draft.forward {
            return;
        }
        // Another text goes along, and another subject: it is another mail,
        // with what the person wrote so far.
        self.save(false, cx);
        let (was, files) =
            (self.n().unwrap_or_default(), self.along.iter().filter(|a| !self.is_forward() && (a.cid.is_empty() || self.doc.pictures().any(|p| p.cid == a.cid))).cloned().collect::<Vec<_>>());
        let why = Why::Answer { account: home, message, how, words: None };
        // (After the save, which another thread does.)
        hub().job(move |desk| {
            let l = begin::begin(desk, &hub().book(), &why).and_then(|mut l| begin::carry(desk, &mut l, was, &files).map(|()| Box::new(l)));
            doer.run(move |v: &mut Write, cx| {
                let pictures = std::mem::take(&mut v.pictures);
                match l {
                    Ok(l) => v.loaded(Ok(l), true, cx),
                    Err(e) => v.note = Some(e),
                }
                v.pictures.extend(pictures);
                v.touched(cx);
            });
        });
    }

    // ---- Its text ----

    fn changed(&mut self, change: Change, select: Range<usize>) {
        self.spell = None;
        self.high.set(None);
        self.editor.replaced(self.doc.text(), change.removed, change.inserted);
        self.editor.select(self.doc.text(), select);
    }

    /// Where the caret is, or the start of what is chosen.
    fn style(&self) -> Style {
        self.doc.style_at(self.editor.selection().start)
    }

    fn para(&self) -> &doc::Para {
        &self.doc.paras()[self.doc.para_index(self.editor.selection().start)]
    }

    /// A command about the text. False: it isn't one.
    fn text_command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        let sel = self.editor.selection();
        let restyle = |v: &mut Write, f: &dyn Fn(&mut Style)| {
            v.doc.restyle(sel.clone(), sel.clone(), f);
            v.editor.restyled(sel.clone());
        };
        let (name, rest) = command.split_once(':').unwrap_or((command, ""));
        match name {
            "undo" | "redo" => {
                let to = if name == "undo" { self.doc.undo(sel) } else { self.doc.redo(sel) };
                let Some((to, change)) = to else { return true };
                self.changed(change, to);
                self.editor.relayout();
            }
            "copy" => {
                editor::edit(self, 0, editor::Edit::Copy, cx);
                return true;
            }
            "cut" => editor::edit(self, 0, editor::Edit::Cut, cx),
            "paste" => {
                editor::edit(self, 0, editor::Edit::Paste, cx);
                return true;
            }
            "paste-plain" => {
                let doer = cx.doer();
                clipboard::paste_item(move |item| {
                    let Some(text) = item.and_then(|i| i.text()) else { return };
                    doer.run(move |v: &mut Write, cx| {
                        let sel = v.editor.selection();
                        let change = v.doc.replace(sel.clone(), &text.replace("\r\n", "\n"), sel);
                        let to = change.removed.start + change.inserted;
                        v.changed(change, to..to);
                        v.touched(cx);
                    });
                });
                return true;
            }
            "select-all" => {
                self.editor.select(self.doc.text(), 0..self.doc.text().len());
                cx.invalidate();
                return true;
            }
            "bold" => {
                let on = !self.style().bold;
                restyle(self, &|s| s.bold = on);
            }
            "italic" => {
                let on = !self.style().italic;
                restyle(self, &|s| s.italic = on);
            }
            "underline" => {
                let on = !self.style().underline;
                restyle(self, &|s| s.underline = on);
            }
            "strikeout" => {
                let on = !self.style().strikeout;
                restyle(self, &|s| s.strikeout = on);
            }
            "size" => {
                let Ok(size) = rest.parse::<f32>() else { return false };
                restyle(self, &|s| s.size = size);
            }
            "text-larger" | "text-smaller" => {
                let now = self.style().size;
                let to = if name == "text-larger" { doc::SIZES.into_iter().find(|s| *s > now) } else { doc::SIZES.into_iter().rev().find(|s| *s < now) };
                if let Some(to) = to {
                    restyle(self, &|s| s.size = to);
                }
            }
            "font" => restyle(self, &|s| s.family = rest.to_owned()),
            "colour-text" => {
                let to = COLOURS.iter().find(|c| c.0 == rest).and_then(|c| c.1);
                restyle(self, &|s| s.color = to);
            }
            "plain" => {
                let plain = self.doc.plain();
                restyle(self, &|s| *s = Style { link: s.link.clone(), picture: s.picture.clone(), ..plain.clone() });
            }
            "align" => {
                let to = match rest {
                    "center" => Align::Center,
                    "right" => Align::Right,
                    _ => Align::Left,
                };
                self.doc.set_paras(sel.clone(), sel, |p| p.align = to);
            }
            "bullets" | "numbers" => {
                let list = if name == "bullets" { List::Bullet } else { List::Number };
                let on = self.para().list != list;
                self.doc.set_paras(sel.clone(), sel, |p| p.list = if on { list } else { List::None });
            }
            "quote" => {
                let on = self.para().quote == 0;
                self.doc.set_paras(sel.clone(), sel, |p| p.quote = u8::from(on));
            }
            "indent" => self.doc.set_paras(sel.clone(), sel, |p| p.level = (p.level + 1).min(doc::MAX_LEVEL)),
            "outdent" => self.doc.set_paras(sel.clone(), sel, |p| p.level = p.level.saturating_sub(1)),
            "spell" => {
                let guess = rest.parse::<usize>().ok().and_then(|k| Some((self.spell.as_ref()?.at.clone(), self.spell.as_ref()?.guesses.get(k)?.clone())));
                let Some((at, guess)) = guess.filter(|g| self.doc.text().get(g.0.clone()).is_some()) else { return false };
                let change = self.doc.replace(at.clone(), &guess, sel);
                self.changed(change, at.start + guess.len()..at.start + guess.len());
            }
            "table" => {
                let i = self.doc.para_index(sel.start);
                let (doc, at) = (&mut self.doc, sel.start);
                let done = match rest {
                    "insert" => table::insert(doc, i, 3, 3, sel),
                    "header" => table::toggle_header(doc, i, sel),
                    "row" => table::add_row(doc, i, true, sel),
                    "column" => table::add_column(doc, i, at, true, sel),
                    "less-row" => table::delete_rows(doc, i..i + 1, sel),
                    "less-column" => table::delete_column(doc, i, at, sel),
                    "none" => table::table_of(doc, i).and_then(|t| table::delete_rows(doc, t, sel)),
                    _ => None,
                };
                let Some((change, select)) = done else { return true };
                self.changed(change, select);
                self.editor.relayout();
            }
            _ => return false,
        }
        if matches!(name, "font" | "size" | "text-larger" | "text-smaller") {
            self.keep_look();
        }
        self.enter_text(cx);
        self.touched(cx);
        true
    }

    /// The account goes on in the font and the size that were chosen just
    /// now, unless that was for some of the words only.
    fn keep_look(&mut self) {
        let sel = self.editor.selection();
        let (text, now) = (self.doc.text(), self.style());
        if !sel.is_empty() && !(text[..sel.start].trim().is_empty() && text[sel.end..].trim().is_empty()) {
            return;
        }
        let Some(l) = self.letter.as_mut().filter(|l| !l.account.is_empty()) else { return };
        let look = doc::Look { family: now.family, size: now.size };
        l.mine.iter_mut().filter(|m| m.account == l.account).for_each(|m| m.look = look.clone());
        self.doc.usual = look.clone();
        let account = l.account.clone();
        hub().choose(move |own| begin::set_look(own, &account, &look));
    }

    /// Asks where the chosen words lead.
    fn ask_link(&mut self, cx: &mut Cx<Self>) {
        let sel = self.editor.selection();
        let (range, was) = match self.doc.link_around(sel.start) {
            Some((r, url)) if sel.is_empty() || r.start <= sel.start && sel.end <= r.end => (r, url),
            _ => (sel, String::new()),
        };
        let doer = Mutex::new(cx.doer());
        forms::link(was, move |url| {
            let range = range.clone();
            doer.lock().unwrap().run(move |v: &mut Write, cx| v.set_link(range, &url, cx));
        });
    }

    fn set_link(&mut self, range: Range<usize>, url: &str, cx: &mut Cx<Self>) {
        if self.doc.text().get(range.clone()).is_none() {
            return;
        }
        let to = links_to(url);
        let mut range = range;
        if range.is_empty() && to.is_some() {
            let change = self.doc.replace(range.clone(), url.trim(), range.clone());
            range = range.start..range.start + change.inserted;
            self.changed(change, range.end..range.end);
        }
        self.doc.restyle(range.clone(), range.clone(), |s| s.link = to.clone());
        self.editor.restyled(range);
        self.enter_text(cx);
        self.touched(cx);
    }

    /// A text with its looks, in place of what is chosen.
    fn insert(&mut self, d: &Doc, name: &str, cx: &mut Cx<Self>) -> Range<usize> {
        let sel = self.editor.selection();
        let change = self.doc.insert_doc(sel.clone(), d, sel, name);
        let put = change.removed.start..change.removed.start + change.inserted;
        self.changed(change, put.end..put.end);
        self.editor.relayout();
        self.touched(cx);
        put
    }

    fn template(&mut self, n: i64, cx: &mut Cx<Self>) {
        let Some(t) = self.letter.as_ref().and_then(|l| l.templates.iter().find(|t| t.n == n)).cloned() else { return };
        let mut d = Doc::read(&t.doc);
        d.dress(&self.doc.usual);
        let put = self.insert(&d, "Template", cx);
        if self.subject.read(cx).text().trim().is_empty() && !t.subject.is_empty() {
            self.subject.update(cx, |f, cx| f.set_text(&t.subject, cx));
            if let Some(l) = &mut self.letter {
                l.draft.subject = t.subject;
            }
        }
        self.enter_text(cx);
        self.next_blank(put.start);
    }

    /// Chooses the next blank, such as [name], from a place on.
    fn next_blank(&mut self, from: usize) -> bool {
        let next = answer::blanks(self.doc.text()).into_iter().find(|b| b.0 >= from).map(|b| b.0..b.0 + b.1.len());
        next.map(|r| self.editor.select(self.doc.text(), r)).is_some()
    }

    /// Tab goes from one blank to the next.
    fn text_key(&mut self, e: &KeyDownEvent, cx: &mut Cx<Self>) -> bool {
        let sel = self.editor.selection();
        let on = e.keystroke.key == "tab" && !e.keystroke.modifiers.modified() && answer::blanks(self.doc.text()).iter().any(|b| b.0 == sel.start && b.0 + b.1.len() == sel.end);
        if on && self.next_blank(sel.end) {
            cx.invalidate();
            return true;
        }
        false
    }

    // ---- What goes along ----

    fn choose_files(&mut self, pictures: bool, cx: &mut Cx<Self>) {
        let doer = cx.doer();
        let mut panel = FilePanel::open(crate::reader::downloads()).multiple().app(crate::APP_ID);
        if pictures {
            panel = panel.types(&["png", "jpg", "jpeg"]);
        }
        file_panel::show(if pictures { w("Insert Picture") } else { w("Attach Files") }, panel, move |a| {
            let paths = match a.result {
                PanelResult::Chosen(p) => vec![p],
                PanelResult::Several(p) => p,
                PanelResult::Cancelled => return,
            };
            doer.run(move |v: &mut Write, cx| if pictures { paths.into_iter().for_each(|p| v.picture(Err(p), cx)) } else { v.attach(paths, cx) });
        });
    }

    /// Copies files into the letter.
    pub fn attach(&mut self, paths: Vec<PathBuf>, cx: &mut Cx<Self>) {
        let Some(n) = self.n() else { return };
        let doer = cx.doer();
        hub().job(move |desk| {
            let (mut all, mut why) = (Vec::new(), None);
            for p in paths {
                let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                if p.is_dir() {
                    why = Some(say!("“{}” is a folder. Make one file of it first.", name));
                    continue;
                }
                match begin::attach(desk, n, &name, "", "", From::File(&p)) {
                    Ok(a) => all.push(a),
                    Err(e) => why = Some(e),
                }
            }
            doer.run(move |v: &mut Write, cx| {
                if !all.is_empty() && v.n() == Some(n) {
                    v.along.extend(all);
                    v.touched(cx);
                }
                v.note = why;
                cx.invalidate();
            });
        });
    }

    /// Puts a picture in the text, from the clipboard or from a file.
    fn picture(&mut self, from: Result<Vec<u8>, PathBuf>, cx: &mut Cx<Self>) {
        let Some(n) = self.n() else { return };
        let doer = cx.doer();
        hub().job(move |desk| {
            let name = from.as_ref().err().and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned())).unwrap_or_else(|| w("Picture.png").into());
            let cid = format!("{}@mailroom", mailroom_engine::compose::chance());
            let done = from.or_else(|p| std::fs::read(p).map_err(|e| e.to_string())).and_then(|b| {
                let d = begin::drawn(&b).ok_or_else(|| say!("“{}” isn’t a picture that can stand in a mail.", name))?;
                let kind = if b.starts_with(b"\x89PNG") { "image/png" } else { "image/jpeg" };
                Ok((begin::attach(desk, n, &name, kind, &cid, From::Bytes(&b))?, d))
            });
            doer.run(move |v: &mut Write, cx| {
                match done {
                    Ok((a, d)) if v.n() == Some(n) => {
                        let (wide, high) = (d.size.0 as f32, d.size.1 as f32);
                        let k = (begin::WIDEST / wide).min(1.0);
                        let pic = doc::Picture { cid: a.cid.clone(), width: (wide * k).round(), height: (high * k).round().max(1.0), alt: a.name.clone() };
                        v.pictures.insert(a.cid.clone(), d);
                        v.along.push(a);
                        let sel = v.editor.selection();
                        let change = v.doc.insert_picture(sel.clone(), pic, sel);
                        let to = change.removed.start + change.inserted;
                        v.changed(change, to..to);
                        v.touched(cx);
                    }
                    Ok(_) => {}
                    Err(e) => v.note = Some(e),
                }
                cx.invalidate();
            });
        });
    }

    fn open_along(&mut self, file: &str, cx: &mut Cx<Self>) {
        let (Some(n), Some(a)) = (self.n(), self.along.iter().find(|a| a.file == file).cloned()) else { return };
        // (What is passed on came from someone else.)
        if let Some(why) = crate::reader::is_program(&look::as_file(&a)) {
            self.note = Some(why);
            return cx.invalidate();
        }
        let doer = cx.doer();
        hub().read(move |desk| {
            let to = crate::reader::looked_at().join(format!("draft-{n}")).join(crate::mail::safe_name(&a.name));
            let done = desk.own().map_err(|e| e.to_string()).and_then(|o| {
                let copy = || -> std::io::Result<()> {
                    std::fs::create_dir_all(to.parent().unwrap_or(&to))?;
                    std::fs::copy(o.draft_folder(n).join(&a.file), &to).map(|_| ())
                };
                copy().map_err(|e| e.to_string())?;
                crate::apps::open_file(&to)
            });
            if let Err(e) = done {
                doer.run(move |v: &mut Write, cx| {
                    v.note = Some(say!("“{}” can’t be opened: {}", a.name, e));
                    cx.invalidate();
                });
            }
        });
    }

    /// The original becomes text that can be written in.
    fn open_quote(&mut self, cx: &mut Cx<Self>) {
        let (Some(n), Some(l)) = (self.n(), &self.letter) else { return };
        let (html, along, doer) = (l.draft.quote.html.clone(), self.along.clone(), cx.doer());
        hub().read(move |desk| {
            let pictures = begin::of_quote(desk, n, &along);
            let sizes: HashMap<String, (f32, f32)> = pictures.iter().map(|(c, d)| (c.clone(), (d.size.0 as f32, d.size.1 as f32))).collect();
            let d = rich::read::read(&html, &|cid| sizes.get(cid).copied());
            doer.run(move |v: &mut Write, cx| {
                v.pictures.extend(pictures);
                let end = v.doc.text().len();
                v.editor.select(v.doc.text(), end..end);
                let (mut all, sel) = (Doc::new("\n\n".into(), None), 2..2);
                all.insert_doc(sel.clone(), &d, sel, "");
                let put = v.insert(&all, "Original as Text", cx);
                if let Some(l) = &mut v.letter {
                    l.draft.quote = Piece::default();
                }
                v.editor.select(v.doc.text(), put.start..put.start);
                v.enter_text(cx);
            });
        });
    }

    fn resign(&mut self, to: Option<i64>, cx: &mut Cx<Self>) {
        if let Some(l) = &mut self.letter {
            let alias = l.mine.iter().find(|m| m.account == l.account && m.alias.who.email == l.draft.from.email).map(|m| m.alias.clone()).unwrap_or_default();
            l.draft.signature = to;
            l.draft.sign = begin::sign(to, &alias, &l.signatures);
            self.touched(cx);
        }
    }

    /// The signatures to choose from, in a menu.
    fn sign_menu(&self) -> Menu {
        let now = self.letter.as_ref().and_then(|l| l.draft.signature);
        self.signs().into_iter().fold(Menu::new(w("Signature")), |menu, (n, name)| {
            let menu = if n.is_none() { menu.separator() } else { menu };
            menu.item(name, n.map_or_else(|| "sign:".into(), |n| format!("sign:{n}"))).checked(n == now)
        })
    }

    /// The signatures that this address can have, with none at the end.
    fn signs(&self) -> Vec<(Option<i64>, SharedString)> {
        let Some(l) = &self.letter else { return Vec::new() };
        let theirs = l.mine.iter().any(|m| m.account == l.account && m.alias.who.email == l.draft.from.email && !m.alias.signature.is_empty());
        let mut all: Vec<_> = theirs.then(|| (Some(THEIRS), w("Gmail’s"))).into_iter().chain(l.signatures.iter().map(|s| (Some(s.n), s.name.clone().into()))).collect();
        if !all.is_empty() {
            all.push((None, w("No Signature")));
        }
        all
    }

    // ---- Commands ----

    /// None: it isn't about the letter.
    pub fn run(&mut self, command: &str, cx: &mut Cx<Self>) -> Option<bool> {
        let (name, rest) = command.split_once(':').unwrap_or((command, ""));
        if matches!(name, "copy" | "cut" | "paste" | "paste-plain" | "select-all" | "undo" | "redo") {
            if let Some(f) = self.field(cx) {
                f.update(cx, |f, cx| field_command(f, name, cx));
                return Some(true);
            }
            if !self.editor.is_focused(cx) {
                return None;
            }
        }
        let two = || rest.split_once(':').and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b)));
        let done = match name {
            _ if self.bare => return self.text_command(command, cx).then_some(true),
            // (It is still being read. Whoever asked hears that it didn't happen.)
            "send" | "send-done" | "send-at" | "send-later" | "attach" | "picture" | "template" if self.letter.is_none() => false,
            "send" | "send-done" => {
                self.send(name == "send-done", None, cx);
                true
            }
            "fonts" => {
                let mut s = Settings::shared();
                s.fonts ^= true;
                s.save();
                // (A click there leaves the keyboard nowhere.)
                if self.field(cx).is_none() {
                    self.take_keys(cx);
                }
                cx.invalidate();
                true
            }
            "send-at" => {
                let Ok(at) = rest.parse() else { return Some(false) };
                self.send(self.about.is_some(), Some(at), cx);
                true
            }
            "send-later" => {
                let doer = Mutex::new(cx.doer());
                let send = move |at| _ = doer.lock().unwrap().run(move |v: &mut Write, cx| v.send(v.about.is_some(), Some(at), cx));
                later::open(w("Send Later"), None, None, outbox::goes, send, cx);
                true
            }
            // In so many days without an answer it comes back. 0: it doesn't.
            "remind" => {
                let Ok(days) = rest.parse::<i64>() else { return Some(false) };
                let Some(l) = self.letter.as_mut() else { return Some(false) };
                l.draft.remind = days.clamp(0, 365);
                self.touched(cx);
                true
            }
            "discard" => {
                self.discard(cx);
                true
            }
            "attach" | "picture" if rest.is_empty() => {
                self.choose_files(name == "picture", cx);
                true
            }
            "attach" => {
                self.attach(vec![rest.into()], cx);
                true
            }
            "picture" => {
                self.picture(Err(rest.into()), cx);
                true
            }
            "along-drop" => {
                self.along.retain(|a| a.file != rest);
                self.touched(cx);
                true
            }
            "along-open" => {
                self.open_along(rest, cx);
                true
            }
            "template" => {
                self.template(rest.parse().unwrap_or(0), cx);
                true
            }
            "save-template" => {
                let l = self.letter.as_ref()?;
                forms::save_template(l.draft.subject.clone(), self.doc.keep());
                true
            }
            "link" => {
                self.ask_link(cx);
                true
            }
            "open-link-here" => {
                if let Some(url) = self.doc.link_at(self.editor.caret()) {
                    crate::apps::open_page(url);
                }
                true
            }
            "sign" => {
                self.resign(rest.parse().ok(), cx);
                true
            }
            "from" => {
                let l = self.letter.as_mut()?;
                let Some(m) = rest.parse::<usize>().ok().and_then(|n| l.mine.get(n)).cloned() else { return Some(false) };
                begin::write_from(l, &m);
                (l.fixed, l.chosen) = (true, None);
                // (The next text begins in that font. What was written stays
                // as it is.)
                self.doc.usual = begin::look_of(l);
                self.touched(cx);
                true
            }
            "answer" => {
                let how = match rest {
                    "all" => How::All,
                    "forward" => How::Forward,
                    _ => How::Sender,
                };
                self.answer(how, cx);
                true
            }
            // (Too low for rows. A window has room for them.)
            "addresses" | "show-row" if self.card && self.is_flat() => return self.run("to-window", cx),
            "addresses" => {
                self.full = true;
                self.inputs[0].focus(cx);
                cx.invalidate();
                true
            }
            "show-row" => {
                let at = rest.parse().unwrap_or(1).min(2);
                self.rows[at] = true;
                self.inputs[at].focus(cx);
                cx.invalidate();
                true
            }
            "people-all" => {
                self.unfolded = true;
                cx.invalidate();
                true
            }
            "add-left-out" => {
                let out = self.letter.as_mut().map(|l| std::mem::take(&mut l.left_out)).unwrap_or_default();
                self.add(1, out, cx);
                true
            }
            "chip-drop" | "chip-edit" | "chip-copy" | "chip-move" => {
                let (at, more) = two()?;
                let (k, to) = more.split_once(':').unwrap_or((more, ""));
                let k: usize = k.parse().ok()?;
                let list = self.list(at.min(2))?;
                let who = list.get(k)?.clone();
                match name {
                    "chip-copy" => clipboard::write(ClipboardItem::new_string(who.email)),
                    "chip-edit" => {
                        list.remove(k);
                        let said = if who.name.is_empty() { who.email } else { format!("{} <{}>", who.name, who.email) };
                        self.inputs[at].update(cx, |f, cx| {
                            f.set_text(&said, cx);
                            f.caret_to_end(cx);
                        });
                        self.end_hints();
                        self.inputs[at].focus(cx);
                        self.people_changed(false, cx);
                    }
                    _ => {
                        list.remove(k);
                        if let Some(to) = to.parse::<usize>().ok().filter(|_| name == "chip-move") {
                            self.rows[to.min(2)] = true;
                            self.list(to)?.push(who);
                        }
                        self.people_changed(false, cx);
                    }
                }
                true
            }
            "quote-show" => {
                self.quote_shown ^= true;
                cx.invalidate();
                true
            }
            "quote-drop" => {
                let l = self.letter.as_mut()?;
                self.left = Some(std::mem::take(&mut l.draft.quote));
                self.quote_shown = false;
                self.touched(cx);
                true
            }
            "quote-back" => {
                let (l, left) = (self.letter.as_mut()?, self.left.take()?);
                l.draft.quote = left;
                self.touched(cx);
                true
            }
            "quote-text" => {
                self.open_quote(cx);
                true
            }
            "keep-mine" => {
                let n = self.n()?;
                if let Some(l) = &mut self.letter {
                    l.state = State::Writing;
                }
                hub().choose(move |own| own.keep_ours(n).map(|_| ()));
                cx.invalidate();
                true
            }
            "take-theirs" => {
                let (n, doer) = (self.n()?, cx.doer());
                hub().job(move |desk| {
                    let l = begin::theirs(desk, &hub().book(), n).map(Box::new);
                    hub().refresh();
                    doer.run(move |v: &mut Write, cx| match l {
                        Ok(l) => {
                            v.doc = Doc::new(String::new(), None);
                            v.loaded(Ok(l), false, cx);
                            (v.kept, v.written) = (v.version, true);
                        }
                        Err(e) => {
                            v.note = Some(e);
                            cx.invalidate();
                        }
                    });
                });
                true
            }
            "to-window" if self.card => {
                for at in 0..3 {
                    self.take_typed(at, cx);
                }
                let n = self.n()?;
                // (It is kept, so that the window finds all of it.)
                if self.version != self.kept {
                    self.save(true, cx);
                }
                self.sent = true;
                self.claim = None;
                cx.emit(Event::Window(n));
                true
            }
            "raise" => self.away.is_some_and(open::raise),
            "give-up" => {
                cx.emit(Event::Closed);
                true
            }
            _ => return self.text_command(command, cx).then_some(true),
        };
        Some(done)
    }

    fn menu_at(&mut self, menu: Menu, at: Point<Pixels>, cx: &mut Cx<Self>) {
        let me = cx.view_ref();
        olo_kit::menu::context_menu(cx, menu, at, move |command, cx| {
            let command = command.to_owned();
            me.update(cx, move |v: &mut Write, cx| _ = v.run(&command, cx));
        });
    }

    /// The menu Edit while the keyboard is in the letter.
    pub fn edit_menu(&self, cx: &WindowCx) -> Option<Menu> {
        if let Some(f) = self.field(cx) {
            return Some(field_menu(f, cx));
        }
        self.editor.is_focused(cx).then(|| {
            let menu = edit_items_named(Menu::new(w("Edit")), self.doc.undo_name(), self.doc.redo_name());
            clip_items(menu, true, !self.doc.is_empty(), !self.editor.selection().is_empty())
        })
    }

    /// Sending it, for the menu Message or Mail.
    pub fn send_items(&self, menu: Menu) -> Menu {
        let may = self.letter.is_some() && !self.sending;
        let done = self.about.is_some();
        let send = |m: Menu| m.item(w("Send"), "send").english("Send");
        let and_done = |m: Menu| m.item(w("Send and Done"), "send-done").english("Send and Done");
        let menu = if !done {
            send(menu).key("enter").enabled(may)
        } else if Settings::shared().keys.sends_and_done() {
            send(and_done(menu).key("enter").enabled(may)).shift_key("enter").enabled(may)
        } else {
            and_done(send(menu).key("enter").enabled(may)).shift_key("enter").enabled(may)
        };
        let menu = menu.submenu(self.later_menu()).enabled(may).submenu(self.answer_menu()).enabled(may).separator().item(w("Attach Files…"), "attach").english("Attach Files…").enabled(may);
        // (In the window with the list these keys select all mail.)
        let menu = if self.card { menu } else { menu.shift_key("a") };
        menu.submenu(self.template_menu()).enabled(may).separator().item(w("Discard Draft"), "discard").english("Discard Draft").enabled(may)
    }

    fn later_menu(&self) -> Menu {
        let now = clock::now();
        let mut menu = Menu::new(w("Send Later"));
        for (name, at) in outbox::moments(&now, &Settings::shared().times) {
            menu = menu.item(name, format!("send-at:{}", at.timestamp().as_second())).detail(words::ahead(&at, &now));
        }
        menu.separator().item(w("Another Time…"), "send-later").english("Another Time…")
    }

    /// After how long without an answer it comes back into the inbox.
    fn answer_menu(&self) -> Menu {
        let now = self.letter.as_ref().map_or(0, |l| l.draft.remind);
        let mut menu = Menu::new(w("Tell Me When Nobody Answers"));
        for n in [1, 2, 4, 7, 14] {
            menu = menu.item(words::count(n, "In 1 Day", "In {n} Days"), format!("remind:{n}")).checked(now == n as i64);
        }
        menu.separator().item(w("Don’t Tell Me"), "remind:0").english("Don’t Tell Me").checked(now == 0)
    }

    fn template_menu(&self) -> Menu {
        let mut menu = Menu::new(w("Templates"));
        let all = self.letter.as_ref().map(|l| l.templates.as_slice()).unwrap_or_default();
        for t in all {
            menu = menu.item(t.name.clone(), format!("template:{}", t.n));
        }
        if !all.is_empty() {
            menu = menu.separator();
        }
        menu.item(w("Save as Template…"), "save-template").english("Save as Template…").enabled(!self.doc.is_empty())
    }

    pub fn format_menu(&self) -> Menu {
        let (s, p) = (self.style(), self.para());
        let mut sizes = Menu::new(w("Size"));
        for n in doc::SIZES {
            sizes = sizes.item(n.to_string(), format!("size:{n}")).checked(s.size == n);
        }
        let sizes = sizes.separator().item(w("Larger"), "text-larger").english("Larger").shift_key("=").item(w("Smaller"), "text-smaller").english("Smaller").shift_key("-");
        let mut colours = Menu::new(w("Colour"));
        for (name, rgb) in COLOURS {
            colours = colours.item(w(name), format!("colour-text:{name}")).english(name).checked(s.color == rgb);
            if let Some([r, g, b]) = rgb {
                colours = colours.swatch(olo_kit::style::c([r, g, b, 255]));
            }
        }
        let align = Menu::new(w("Align"))
            .item(w("Left"), "align:left")
            .english("Left")
            .checked(p.align == Align::Left)
            .item(w("Centre"), "align:center")
            .english("Centre")
            .checked(p.align == Align::Center)
            .item(w("Right"), "align:right")
            .english("Right")
            .checked(p.align == Align::Right);
        let within = p.row.is_some();
        let table = Menu::new(w("Table"))
            .item(w("Insert Table"), "table:insert")
            .english("Insert Table")
            .enabled(!within)
            .separator()
            .item(w("Add Row"), "table:row")
            .english("Add Row")
            .enabled(within)
            .item(w("Add Column"), "table:column")
            .english("Add Column")
            .enabled(within)
            .item(w("Header Row"), "table:header")
            .english("Header Row")
            .checked(p.row.as_ref().is_some_and(|r| r.header))
            .enabled(within)
            .separator()
            .item(w("Delete Row"), "table:less-row")
            .english("Delete Row")
            .enabled(within)
            .item(w("Delete Column"), "table:less-column")
            .english("Delete Column")
            .enabled(within)
            .item(w("Delete Table"), "table:none")
            .english("Delete Table")
            .enabled(within);
        Menu::new(w("Format"))
            .item(w("Bold"), "bold")
            .english("Bold")
            .key("b")
            .checked(s.bold)
            .item(w("Italic"), "italic")
            .english("Italic")
            .key("i")
            .checked(s.italic)
            .item(w("Underline"), "underline")
            .english("Underline")
            .key("u")
            .checked(s.underline)
            .item(w("Strikethrough"), "strikeout")
            .english("Strikethrough")
            .checked(s.strikeout)
            .submenu(self.font_menu())
            .submenu(sizes)
            .submenu(colours)
            .item(w("Always Show Fonts"), "fonts")
            .english("Always Show Fonts")
            .checked(Settings::has_fonts())
            .enabled(!self.bare)
            .item(w("Without Looks"), "plain")
            .english("Without Looks")
            .key("\\")
            .separator()
            .item(w("Bulleted List"), "bullets")
            .english("Bulleted List")
            .shift_key("8")
            .checked(p.list == List::Bullet)
            .item(w("Numbered List"), "numbers")
            .english("Numbered List")
            .shift_key("7")
            .checked(p.list == List::Number)
            .item(w("Quotation"), "quote")
            .english("Quotation")
            .shift_key("9")
            .checked(p.quote > 0)
            .item(w("Indent More"), "indent")
            .english("Indent More")
            .key("]")
            .item(w("Indent Less"), "outdent")
            .english("Indent Less")
            .key("[")
            .enabled(p.level > 0)
            .submenu(align)
            .submenu(table)
            .separator()
            .item(w("Link…"), "link")
            .english("Link…")
            .shift_key("k")
            .item(w("Picture…"), "picture")
            .english("Picture…")
    }

    fn font_menu(&self) -> Menu {
        let now = self.style().family;
        let mut menu = Menu::new(w("Font"));
        for (at, (name, family)) in FONTS.iter().enumerate() {
            if at == 4 {
                menu = menu.separator();
            }
            menu = menu.item(w(name), format!("font:{family}")).english(*name).checked(now == *family);
        }
        if !FONTS.iter().any(|f| f.1 == now) {
            menu = menu.item(now.clone(), format!("font:{now}")).checked(true);
        }
        menu
    }
}

/// What most computers and phones have, so that a mail looks there as it
/// does here. The first is the font that whoever reads it has chosen.
const FONTS: [(&str, &str); 9] = [
    ("Default Font", ""),
    ("Sans Serif", "sans-serif"),
    ("Serif", "serif"),
    ("Fixed Width", doc::MONOSPACE),
    ("Arial", "Arial"),
    ("Georgia", "Georgia"),
    ("Tahoma", "Tahoma"),
    ("Times New Roman", "Times New Roman"),
    ("Verdana", "Verdana"),
];

/// Colours that can be read on white and on what is dark.
const COLOURS: [(&str, Option<[u8; 3]>); 8] = [
    ("Automatic", None),
    ("Red", Some([196, 43, 28])),
    ("Orange", Some([176, 88, 0])),
    ("Green", Some([24, 122, 52])),
    ("Teal", Some([0, 118, 128])),
    ("Blue", Some([30, 96, 200])),
    ("Purple", Some([122, 60, 180])),
    ("Grey", Some([112, 116, 122])),
];

/// Where a link leads, as it was typed. None: no link.
fn links_to(url: &str) -> Option<String> {
    let url = url.trim();
    if url.is_empty() || url.contains(char::is_whitespace) {
        return None;
    }
    if people::is_address(url) {
        return Some(format!("mailto:{url}"));
    }
    let known = ["https://", "http://", "mailto:", "tel:"].iter().any(|s| url.to_ascii_lowercase().starts_with(s));
    Some(if known { url.to_owned() } else { format!("https://{url}") })
}

impl EditorHost for Write {
    fn editor(&mut self, _: usize, cx: &mut Cx<Self>, f: &mut dyn FnMut(&mut Editor, &mut dyn editor::Document, &mut Cx<Self>)) {
        let room = self.editor.text_span().map_or(400.0, |s| s.1);
        let mut text = Text { doc: &mut self.doc, pictures: &self.pictures, pasted: &mut self.pasted, room };
        f(&mut self.editor, &mut text, cx);
    }

    fn editor_shown(&self, _: usize) -> Option<(&Editor, &str)> {
        Some((&self.editor, self.doc.text()))
    }

    fn edited(&mut self, _: usize, cx: &mut Cx<Self>) {
        self.spell = None;
        match self.pasted.take() {
            Some(Pasted::Picture(bytes)) => return self.picture(Ok(bytes), cx),
            Some(Pasted::Html) => {
                let doer = cx.doer();
                clipboard::paste_as(vec!["text/html".into()], move |got| {
                    let Some((_, bytes)) = got else { return };
                    // (No picture comes with it: only its address would.)
                    let d = rich::read::read(&String::from_utf8_lossy(&bytes), &|_| None);
                    doer.run(move |v: &mut Write, cx| _ = v.insert(&d, "Paste", cx));
                });
                return;
            }
            None => {}
        }
        let sel = self.editor.selection();
        if sel.is_empty()
            && let Some((r, list)) = text::begins_list(&self.doc, sel.start)
        {
            let at = r.start;
            if let Some(change) = self.doc.replace_paras(&[r], "", sel, |_| at..at, |_, p| p.list = list) {
                self.changed(change, at..at);
            }
        }
        self.touched(cx);
    }

    fn open_link(&mut self, _: usize, link: String, _: &mut Cx<Self>) {
        crate::apps::open_page(&link);
    }

    fn context_menu(&mut self, _: usize, at: Point<Pixels>, cx: &mut Cx<Self>) {
        self.spell = None;
        let mut menu = Menu::new(w("Edit"));
        if let Some(checker) = spell::checker(&cx.invalidator())
            && let Some(r) = spell::word_at(self.doc.text(), self.editor.caret())
            && !checker.check(&self.doc.text()[r.clone()])
        {
            let guesses: Vec<String> = checker.suggest(&self.doc.text()[r.clone()]).into_iter().take(5).collect();
            for (k, g) in guesses.iter().enumerate() {
                menu = menu.item(g.clone(), format!("spell:{k}"));
            }
            if guesses.is_empty() {
                menu = menu.item(w("No Guesses Found"), "").enabled(false);
            }
            menu = menu.separator();
            self.spell = Some(Misspelled { at: r, guesses });
        }
        if self.doc.link_at(self.editor.caret()).is_some() {
            menu = menu.item(w("Open Link"), "open-link-here").item(w("Change Link…"), "link").separator();
        }
        let chosen = !self.editor.selection().is_empty();
        let menu = menu
            .item(w("Cut"), "cut")
            .key("x")
            .enabled(chosen)
            .item(w("Copy"), "copy")
            .key("c")
            .enabled(chosen)
            .item(w("Paste"), "paste")
            .key("v")
            .item(w("Paste Without Look"), "paste-plain")
            .shift_key("v")
            .separator()
            .item(w("Select All"), "select-all")
            .key("a")
            .separator()
            .submenu(self.format_menu());
        self.menu_at(menu, at, cx);
    }
}

/// The menu Edit for a field of one line.
pub fn field_menu(f: &Child<TextField>, cx: &WindowCx) -> Menu {
    let f = f.read(cx);
    let menu = edit_items_named(Menu::new(w("Edit")), f.can_undo().then_some("Typing"), f.can_redo().then_some("Typing"));
    clip_items(menu, true, !f.text().is_empty(), !f.selection().is_empty())
}

/// The same while the keyboard is nowhere.
pub fn no_menu() -> Menu {
    clip_items(edit_items_named(Menu::new(w("Edit")), None, None), false, false, false)
}

fn clip_items(menu: Menu, may: bool, some: bool, chosen: bool) -> Menu {
    menu.separator()
        .item(w("Cut"), "cut")
        .english("Cut")
        .key("x")
        .enabled(chosen)
        .item(w("Copy"), "copy")
        .english("Copy")
        .key("c")
        .enabled(chosen)
        .item(w("Paste"), "paste")
        .english("Paste")
        .key("v")
        .enabled(may)
        .item(w("Paste Without Look"), "paste-plain")
        .english("Paste Without Look")
        .shift_key("v")
        .enabled(may)
        .item(w("Select All"), "select-all")
        .english("Select All")
        .key("a")
        .enabled(some)
}

/// What these commands do in a field of one line. False: nothing.
pub fn field_command(f: &mut TextField, command: &str, cx: &mut Cx<TextField>) -> bool {
    match command {
        "copy" => f.copy_to_clipboard(),
        "cut" => {
            f.copy_to_clipboard();
            f.insert("", cx);
        }
        "paste" | "paste-plain" => f.paste_from_clipboard(cx),
        "select-all" => f.select_all_text(cx),
        "undo" => f.undo_step(cx),
        "redo" => f.redo_step(cx),
        _ => return false,
    }
    true
}
