//! What a letter begins with, made away from the window: an answer, one
//! that is passed on, a new one, or a draft that is there already. And how
//! it is kept.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use jiff::Zoned;
use mailroom_engine::{
    answer::{self, Above, How},
    clean, clock,
    mail::{At as Where, Body, Mail},
    model::{Address, flag},
    own::{Own, Signature, Template},
    post::{self, Along, Draft, From, Kept, Piece, State},
    provider::{Alias, There},
    store::{Kept as Part, Trouble},
};

use crate::{
    hub::{Book, Desk, hub},
    rich::{
        self, Doc,
        doc::{self, Look},
    },
    words::{self, w},
};

/// What a letter is begun for.
#[derive(Debug, Clone, PartialEq)]
pub enum Why {
    /// An answer to a message of the copy, with the words that were chosen
    /// in it.
    Answer {
        account: String,
        message: i64,
        how: How,
        words: Option<String>,
    },
    New {
        to: Vec<Address>,
        cc: Vec<Address>,
        bcc: Vec<Address>,
        subject: String,
        text: String,
    },
    /// A draft of ours, by its number.
    Ours(i64),
    /// A draft that another program began: a message of the copy.
    Theirs {
        account: String,
        message: i64,
    },
}

/// An address to send from.
#[derive(Debug, Clone, PartialEq)]
pub struct Mine {
    /// The account, and its colour.
    pub account: String,
    pub colour: usize,
    pub alias: Alias,
    /// The font and the size that the account writes in.
    pub look: Look,
}

/// The signature that a provider keeps for an address.
pub const THEIRS: i64 = 0;

/// Everything that a window needs to write a letter.
pub struct Letter {
    pub n: i64,
    pub account: String,
    pub draft: Draft,
    pub doc: Doc,
    pub state: State,
    pub why: String,
    /// When it was kept last. None: nobody wrote in it yet.
    pub saved: Option<i64>,
    pub mine: Vec<Mine>,
    /// Those for a whole domain (`*@example.com`). Nobody writes from one as
    /// it is: an address that it covers comes in `mine`, for this letter.
    pub whole: Vec<Mine>,
    pub signatures: Vec<Signature>,
    /// Which one an address has as its own. None in it: no signature.
    pub usual: HashMap<String, Option<i64>>,
    pub templates: Vec<Template>,
    /// Those who got the mail too and don't get the answer.
    pub left_out: Vec<Address>,
    /// Why this address was chosen to write from.
    pub chosen: Option<String>,
    /// The pictures in its text, as they are drawn.
    pub pictures: HashMap<String, Drawn>,
    /// The person chose the address themselves.
    pub fixed: bool,
    /// The message that it answers or passes on, where the copy has it.
    pub original: Option<i64>,
}

/// A picture, read: its pixels across and down.
#[derive(Clone)]
pub struct Drawn {
    pub image: std::sync::Arc<olo_kit::RenderImage>,
    pub size: (u32, u32),
}

/// The widest a picture stands in a text, in points.
pub const WIDEST: f32 = 560.0;
/// More pixels than this across are of no use to anyone in a text.
const MOST_PIXELS: u32 = 1600;

/// Reads a picture for drawing it. Not for a window's own thread.
pub fn drawn(bytes: &[u8]) -> Option<Drawn> {
    let i = olo_kit::pictures::decode_only(bytes, 64 << 20)?;
    let size = (i.width(), i.height());
    let i = if size.0 > MOST_PIXELS { i.thumbnail(MOST_PIXELS, u32::MAX) } else { i };
    let mut p = i.into_rgba8();
    // (The kit draws blue first.)
    p.pixels_mut().for_each(|p| p.0.swap(0, 2));
    let (wide, high) = p.dimensions();
    Some(Drawn { image: olo_kit::pictures::from_bgra(wide, high, p.into_raw())?, size })
}

/// The setting that says which signature an address has.
fn key(email: &str) -> String {
    format!("signature:{email}")
}

pub fn set_usual(own: &Own, email: &str, n: Option<i64>) -> Result<(), Trouble> {
    own.set(&key(email), Some(&n.map_or("none".to_owned(), |n| n.to_string())))
}

/// The setting that says which font and size an account writes in.
fn look_key(account: &str) -> String {
    format!("look:{account}")
}

/// Keeps the font and the size that the person chose last.
pub fn set_look(own: &Own, account: &str, look: &Look) -> Result<(), Trouble> {
    let kept = (*look != Look::default()).then(|| serde_json::to_string(look).unwrap_or_default());
    own.set(&look_key(account), kept.as_deref())
}

fn look(own: &Own, account: &str) -> Look {
    own.setting(&look_key(account)).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// All addresses that can be written from, and what each signs with.
fn mine(desk: &mut Desk, book: &Book) -> (Vec<Mine>, HashMap<String, Option<i64>>) {
    let mut all = Vec::new();
    // (With changes off for all of them, a letter that is open keeps its own.)
    for a in book.accounts.iter().filter(|a| a.allowed && a.sends && (book.read_only || !a.read_only)) {
        let aliases = desk.store(&a.key).and_then(|s| s.aliases().ok()).unwrap_or_default();
        let look = desk.own().map(|o| look(o, &a.key)).unwrap_or_default();
        all.extend(aliases.into_iter().map(|alias| Mine { account: a.key.clone(), colour: a.colour, alias, look: look.clone() }));
    }
    let own = desk.own().ok();
    let usual = all.iter().map(|m| {
        let email = &m.alias.who.email;
        let n = match own.and_then(|o| o.setting(&key(email)).ok().flatten()).as_deref() {
            Some("none") => None,
            Some(n) => n.parse().ok(),
            None => (!m.alias.signature.is_empty()).then_some(THEIRS),
        };
        (email.clone(), n)
    });
    let usual = usual.collect();
    (all, usual)
}

/// The addresses, what each signs with, the signatures and the templates.
pub type Lists = (Vec<Mine>, HashMap<String, Option<i64>>, Vec<Signature>, Vec<Template>);

pub fn lists(desk: &mut Desk, book: &Book) -> Lists {
    let (all, usual) = mine(desk, book);
    let signatures = desk.own().and_then(Own::signatures).unwrap_or_default();
    (all, usual, signatures, desk.own().and_then(Own::templates).unwrap_or_default())
}

/// Gives a letter what there is to choose from.
pub fn take(l: &mut Letter, (all, usual, signatures, templates): Lists) {
    (l.whole, l.mine) = all.into_iter().partition(|m| answer::is_whole(&m.alias));
    (l.usual, l.signatures, l.templates) = (usual, signatures, templates);
    known(l);
}

/// The address that a letter goes from is among those to choose from, also
/// where only one for its whole domain covers it.
fn known(l: &mut Letter) {
    let who = l.draft.from.clone();
    if l.mine.iter().any(|m| m.account == l.account && m.alias.who.email == who.email) {
        return;
    }
    let Some(w) = l.whole.iter().find(|w| w.account == l.account && answer::covers(&w.alias, &who.email)).cloned() else { return };
    l.usual.insert(who.email.clone(), l.usual.get(&w.alias.who.email).copied().flatten());
    l.mine.push(Mine { alias: Alias { who, usual: false, ..w.alias.clone() }, ..w });
}

/// What a signature says.
pub fn sign(n: Option<i64>, alias: &Alias, all: &[Signature]) -> Piece {
    match n {
        None => Piece::default(),
        Some(THEIRS) => {
            let html = alias.signature.clone();
            let text = rich::html::plain(&rich::read::read(&html, &|_| None));
            Piece { html, text }
        }
        Some(n) => all.iter().find(|s| s.n == n).map(|s| s.sign.clone()).unwrap_or_default(),
    }
}

/// A signature that is written as HTML: that HTML, from what is kept of it.
pub fn source(doc: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Kept {
        html: String,
    }
    serde_json::from_str::<Kept>(doc).ok().map(|k| k.html)
}

/// How that HTML is kept.
pub fn as_source(html: &str) -> String {
    serde_json::json!({ "html": html }).to_string()
}

/// What goes with a mail of a signature that is kept like this.
pub fn signed(doc: &str) -> Piece {
    match source(doc) {
        Some(s) => {
            let html = clean::signature(&s).html;
            let text = rich::html::plain(&rich::read::read(&html, &|_| None));
            Piece { html, text }
        }
        None => piece(&Doc::read(doc)),
    }
}

/// A text as HTML that a person can read and change: a line for each of its
/// own.
pub fn readable(d: &Doc) -> String {
    let mut out = if d.is_empty() { String::new() } else { rich::html::html(d) };
    for end in ["</div>", "</li>", "</ul>", "</ol>", "</tr>", "</table>", "</blockquote>"] {
        out = out.replace(&format!("{end}<"), &format!("{end}\n<"));
    }
    out
}

/// The same signature as a text to write in, and whether that is all of it.
pub fn as_text(source: &str) -> (Doc, bool) {
    let d = rich::read::read(&clean::signature(source).html, &|_| None);
    let bare = |s: &str| s.split_whitespace().collect::<String>();
    let whole = bare(&readable(&d)) == bare(source);
    (d, whole)
}

/// The letter's own piece of the mail.
pub fn piece(d: &Doc) -> Piece {
    Piece { html: rich::html::html(d), text: rich::html::plain(d) }
}

pub fn now() -> i64 {
    clock::seconds()
}

pub fn begin(desk: &mut Desk, book: &Book, why: &Why) -> Result<Letter, String> {
    let bad = |t: Trouble| say!("The copy on this computer can’t be used: {}", t);
    let mut l = Letter {
        n: 0,
        account: String::new(),
        draft: Draft::default(),
        doc: Doc::new(String::new(), None),
        state: State::Writing,
        why: String::new(),
        saved: None,
        mine: Vec::new(),
        whole: Vec::new(),
        signatures: Vec::new(),
        usual: HashMap::new(),
        templates: Vec::new(),
        left_out: Vec::new(),
        chosen: None,
        pictures: HashMap::new(),
        fixed: false,
        original: None,
    };
    take(&mut l, lists(desk, book));
    // (An answer never goes from another account than the one it came in at,
    // without a word.)
    let of = match why {
        Why::Answer { account, .. } | Why::Theirs { account, .. } => cannot(account),
        Why::New { .. } if l.mine.is_empty() && !book.accounts.is_empty() => {
            book.accounts.iter().filter(|a| a.allowed).map(|a| cannot(&a.key)).collect::<Option<Vec<_>>>().and_then(|all| all.into_iter().next())
        }
        _ => None,
    };
    if let Some(no) = of {
        return Err(no);
    }
    match why {
        Why::Ours(n) => {
            let k = desk.own().and_then(|o| o.draft(*n)).map_err(bad)?.ok_or_else(|| w("This draft isn’t there any more.").to_string())?;
            open(desk, &mut l, k);
        }
        Why::Theirs { account, message } => {
            // (Two windows may ask for it.)
            let s = desk.store(account).ok_or_else(gone)?;
            let line = s.line(*message).map_err(bad)?.ok_or_else(gone)?;
            let raw = s.raw(*message).map_err(bad)?.filter(|r| !r.1).ok_or_else(|| w("This draft isn’t on this computer yet.").to_string())?.0;
            let thread = s.thread_id(line.thread).map_err(bad)?.unwrap_or_default();
            let known = desk.own().and_then(Own::drafts).map_err(bad)?.into_iter().find(|k| k.account == *account && k.message() == line.id);
            let k = match known {
                // (It was sent since.)
                Some(k) if !k.is_open() => return Err(gone()),
                Some(k) => k,
                None => take_up(desk, &l.mine, account, &line.id, &thread, line.at / 1000, &raw).map_err(bad)?,
            };
            open(desk, &mut l, k);
        }
        Why::New { to, cc, bcc, subject, text } => {
            let (mut to, mut cc, mut bcc) = (to.clone(), cc.clone(), bcc.clone());
            [&mut to, &mut cc, &mut bcc].into_iter().for_each(|l| named(desk, l));
            l.draft = Draft { to: to.clone(), cc: cc.clone(), bcc, subject: subject.clone(), ..Draft::default() };
            l.doc = rich::read::words(text);
            let first = usual_from(&l.mine, book);
            let to = to.first().or(cc.first());
            let last = to.and_then(|a| last_from(desk, &l.mine, a));
            from(&mut l, last, to, first);
            finish(desk, &mut l).map_err(bad)?;
            // (What a link filled in is there to be kept.)
            if !text.is_empty() {
                l.saved = save(desk, l.n, &l.account, &l.draft, false)?;
            }
        }
        Why::Answer { account, message, how, words } => {
            answer(desk, &mut l, account, *message, *how, words.as_deref())?;
        }
    }
    known(&mut l);
    Ok(l)
}

/// Why nothing can be written from an account: its token is for reading and
/// sorting alone.
pub fn cannot(account: &str) -> Option<String> {
    let book = crate::hub::hub().book();
    book.account(account).filter(|a| !a.sends).map(|a| no_sending(&a.email))
}

pub fn no_sending(email: &str) -> String {
    say!("The token for {} can’t send mail. Make one in Fastmail’s settings that has “Email submission” too, and add it under Accounts… in the menu Mail.", email)
}

fn gone() -> String {
    w("This mail isn’t there any more.").into()
}

/// The address that new mail is written from when nothing says otherwise.
pub fn usual_from(mine: &[Mine], book: &Book) -> Option<usize> {
    book.ready().find_map(|a| {
        let of = |m: &&Mine| m.account == a.key;
        mine.iter().position(|m| of(&m) && m.alias.usual).or_else(|| mine.iter().position(|m| of(&m)))
    })
}

/// Gives those who are only an address the name that they have in the mail
/// of any account.
pub fn named(desk: &Desk, all: &mut [Address]) {
    for a in all.iter_mut().filter(|a| a.name.is_empty()) {
        if let Some(name) = desk.stores.iter().find_map(|(_, s)| s.called(&a.email).ok().flatten()) {
            a.name = name;
        }
    }
}

/// The address of the person's that wrote to someone last.
pub fn last_from(desk: &Desk, mine: &[Mine], to: &Address) -> Option<usize> {
    let mut last: Option<(usize, i64)> = None;
    for (a, s) in &desk.stores {
        let Ok(Some((from, at))) = s.wrote_from(&to.email) else { continue };
        let n = mine.iter().position(|m| m.account == *a && m.alias.who.email == from.email);
        if let Some(n) = n.filter(|_| last.is_none_or(|l| at > l.1)) {
            last = Some((n, at));
        }
    }
    last.map(|l| l.0)
}

/// Chooses who writes: the address that wrote to them last.
pub fn from(l: &mut Letter, last: Option<usize>, to: Option<&Address>, usual: Option<usize>) {
    l.chosen = match (last, to) {
        (Some(_), Some(to)) if l.mine.len() > 1 => Some(say!("as last time with {}", to.short())),
        _ => None,
    };
    if let Some(m) = last.or(usual).or(Some(0)).and_then(|n| l.mine.get(n)).cloned() {
        write_from(l, &m);
    }
}

pub fn write_from(l: &mut Letter, m: &Mine) {
    l.account = m.account.clone();
    l.draft.from = m.alias.who.clone();
    l.draft.reply_to = m.alias.reply_to.clone();
    l.draft.signature = l.usual.get(&m.alias.who.email).copied().flatten();
    l.draft.sign = sign(l.draft.signature, &m.alias, &l.signatures);
}

/// The font and the size of the account that it is written from.
pub fn look_of(l: &Letter) -> Look {
    l.mine.iter().find(|m| m.account == l.account).map(|m| m.look.clone()).unwrap_or_default()
}

/// Gives it a number and a place of its own.
fn finish(desk: &mut Desk, l: &mut Letter) -> Result<(), Trouble> {
    l.doc.dress(&look_of(l));
    l.draft.doc = l.doc.keep();
    l.draft.text = piece(&l.doc);
    l.n = desk.own()?.begin_draft(&l.account, &l.draft, now())?;
    Ok(())
}

/// Opens one that was kept.
fn open(desk: &mut Desk, l: &mut Letter, k: Kept) {
    if let Ok(own) = desk.own() {
        for a in k.draft.along.iter().filter(|a| !a.cid.is_empty()) {
            if let Some(d) = std::fs::read(own.draft_folder(k.n).join(&a.file)).ok().and_then(|b| drawn(&b)) {
                l.pictures.insert(a.cid.clone(), d);
            }
        }
    }
    // (What it answers, for whoever wants to answer someone else after all.)
    l.original = k.draft.answers.as_ref().filter(|a| !a.message.is_empty()).and_then(|a| {
        let s = desk.store(&k.account)?;
        s.conversation(s.thread(&a.thread).ok()??).ok()?.into_iter().find(|m| m.id == a.message).map(|m| m.n)
    });
    l.doc = Doc::read(&k.draft.doc);
    (l.n, l.account, l.state, l.why, l.saved, l.fixed) = (k.n, k.account, k.state, k.why, Some(k.changed), true);
    l.doc.usual = look_of(l);
    l.draft = k.draft;
}

/// A draft of another program becomes one of ours: its text can be written
/// in, and what it answers stays below it as it was.
fn take_up(desk: &mut Desk, mine: &[Mine], account: &str, id: &str, thread: &str, written: i64, raw: &[u8]) -> Result<Kept, Trouble> {
    let m = Mail::read(raw, false);
    let (own_part, quote) = match &m.body {
        Body::Html(h) => answer::apart(h),
        Body::Text(t) => (clean::text(t, false), String::new()),
    };
    let quote = if quote.is_empty() { Piece::default() } else { Piece { text: rich::html::plain(&rich::read::read(&quote, &|_| None)), html: quote } };
    let mut pictures = BTreeMap::new();
    let mut parts = Vec::new();
    let bytes = |at: &Where| if let Where::Here(p) = at { mailroom_engine::mail::part(raw, *p) } else { None };
    for p in &m.pictures {
        if let Some((_, b)) = bytes(&p.at) {
            if let Some(d) = drawn(&b) {
                pictures.insert(p.id.clone(), (d.size.0 as f32, d.size.1 as f32));
            }
            parts.push((p.name.clone(), p.kind.clone(), p.id.clone(), b));
        }
    }
    for f in &m.files {
        if let Some((_, b)) = bytes(&f.at) {
            parts.push((f.name.clone(), f.kind.clone(), String::new(), b));
        }
    }
    let doc = rich::read::read(&own_part, &|cid| pictures.get(cid).copied());
    let from = mine.iter().find(|x| x.account == account && x.alias.who.email == m.head.from.email).map_or_else(|| m.head.from.clone(), |x| x.alias.who.clone());
    let answers = (!m.head.in_reply_to.is_empty()).then(|| {
        let references = m.head.references.iter().filter(|r| **r != m.head.in_reply_to).cloned().collect();
        post::Answers { thread: thread.into(), message: String::new(), id: m.head.in_reply_to.clone(), references, subject: m.head.subject.clone() }
    });
    let mut d = Draft {
        from,
        reply_to: m.head.reply_to.first().cloned(),
        to: m.head.to.clone(),
        cc: m.head.cc.clone(),
        bcc: m.head.bcc.clone(),
        subject: m.head.subject.clone(),
        doc: doc.keep(),
        text: piece(&doc),
        quote,
        answers,
        ..Draft::default()
    };
    let own = desk.own()?;
    let there = There { message: id.into(), thread: thread.into(), ..There::default() };
    let n = own.take_up(account, &d, &there, written)?;
    for (name, kind, cid, b) in parts {
        d.along.push(own.put_along(n, &name, &kind, &cid, From::Bytes(&b))?);
    }
    own.set_begun(n, &d)?;
    own.draft(n)?.ok_or(Trouble::Other(String::new()))
}

/// The date and the time, as a sentence has them.
fn when(ms: i64) -> String {
    let z: Zoned = words::at(ms, &clock::now());
    let d = z.date();
    say!("{} at {}", olo_kit::clock::written_date(d.year().into(), d.month() as u8, d.day() as u8, false, true), words::time(&z))
}

fn answer(desk: &mut Desk, l: &mut Letter, account: &str, message: i64, how: How, chosen: Option<&str>) -> Result<(), String> {
    let bad = |t: Trouble| say!("The copy on this computer can’t be used: {}", t);
    let s = desk.store(account).ok_or_else(gone)?;
    let line = s.line(message).map_err(bad)?.ok_or_else(gone)?;
    let (raw, _) = s.raw(message).map_err(bad)?.ok_or_else(|| w("This mail isn’t on this computer yet.").to_string())?;
    let thread = s.thread_id(line.thread).map_err(bad)?.unwrap_or_default();
    let m = Mail::read(&raw, line.kept == Part::Slim);
    let all: Vec<Alias> = l.mine.iter().chain(&l.whole).filter(|x| x.account == account).map(|x| x.alias.clone()).collect();
    let (me, also) = (answer::me(&m.head, line.is(flag::MINE), &all), answer::also(&m.head, line.is(flag::MINE), &all));
    let (to, cc) = answer::people(how, &m.head, &me);
    let gets: BTreeSet<String> = to.iter().chain(&cc).map(|a| a.email.clone()).collect();
    if how == How::Sender {
        l.left_out = answer::left_out(&m.head, &me, &gets);
    }
    l.account = account.to_owned();
    l.original = Some(message);
    if let Some(a) = &also {
        l.draft.from = a.who.clone();
        known(l);
    }
    if let Some(a) = also.as_ref().or_else(|| answer::from(&m.head, &me))
        && let Some(x) = l.mine.iter().find(|x| x.account == account && x.alias == *a).cloned()
    {
        write_from(l, &x);
    }
    let all = |list: &[Address]| list.iter().map(|a| if a.name.is_empty() { a.email.clone() } else { format!("{} <{}>", a.name, a.email) }).collect::<Vec<_>>().join(", ");
    let quote = if how == How::Forward {
        let lines = [
            (w("From").to_string(), all(std::slice::from_ref(&m.head.from))),
            (w("Date").into(), when(line.at)),
            (w("Subject").into(), m.head.subject.clone()),
            (w("To").into(), all(&m.head.to)),
            (w("Cc").into(), all(&m.head.cc)),
        ];
        answer::quote(&m, &Above::Forward(&w("Forwarded message"), &lines))
    } else {
        // (The name stands between: it is a link to write to.)
        let said = say!("On {}, {} wrote:", when(line.at), "\u{1}");
        let (before, after) = said.split_once('\u{1}').unwrap_or((&said, ""));
        answer::quote(&m, &Above::Answer(before, &m.head.from, after))
    };
    l.draft = Draft {
        to,
        cc,
        subject: answer::subject(how, &m.head.subject),
        quote,
        answers: Some(answer::answers(&m.head, &thread, &line.id)),
        forward: how == How::Forward,
        ..std::mem::take(&mut l.draft)
    };
    if let Some(said) = chosen.map(str::trim).filter(|s| !s.is_empty()) {
        l.doc = quoted(said);
    }
    // What goes along with the original.
    let want = answer::with(how, &m);
    let mut parts = Vec::new();
    for (name, kind, cid, at) in want {
        let got = match &at {
            Where::Here(p) => mailroom_engine::mail::part(&raw, *p).map(|p| p.1),
            Where::Away(part) => {
                let api = hub().api(account);
                mailroom_engine::sync::file(s, &*api, &line.id, part).ok()
            }
        };
        match got {
            Some(b) => parts.push((name, kind, cid, b)),
            // (A picture that can't be had is missing in the quote. A file
            // is what it was passed on for.)
            None if cid.is_empty() => return Err(say!("“{}” isn’t on this computer yet, and {} can’t be reached.", name, hub().book().at(Some(account)))),
            None => {}
        }
    }
    finish(desk, l).map_err(bad)?;
    if !parts.is_empty() {
        let own = desk.own().map_err(bad)?;
        for (name, kind, cid, b) in parts {
            l.draft.along.push(own.put_along(l.n, &name, &kind, &cid, From::Bytes(&b)).map_err(bad)?);
        }
        own.set_begun(l.n, &l.draft).map_err(bad)?;
    }
    Ok(())
}

/// Who gets the answer when it goes to others than it did: to, a copy, and
/// who is left out.
pub fn people(desk: &Desk, l: &[Mine], account: &str, message: i64, how: How) -> Option<(Vec<Address>, Vec<Address>, Vec<Address>)> {
    let s = desk.store(account)?;
    let (raw, line) = (s.raw(message).ok()??, s.line(message).ok()??);
    let m = Mail::read(&raw.0, raw.1);
    let all: Vec<Alias> = l.iter().filter(|x| x.account == account).map(|x| x.alias.clone()).collect();
    let me = answer::me(&m.head, line.is(flag::MINE), &all);
    let (to, cc) = answer::people(how, &m.head, &me);
    let gets: BTreeSet<String> = to.iter().chain(&cc).map(|a| a.email.clone()).collect();
    let out = if how == How::Sender { answer::left_out(&m.head, &me, &gets) } else { Vec::new() };
    Some((to, cc, out))
}

/// What the person had added to a letter goes along with the one that takes
/// its place, which then is a draft that they wrote.
pub fn carry(desk: &mut Desk, l: &mut Letter, was: i64, along: &[Along]) -> Result<(), String> {
    let bad = |t: Trouble| say!("The copy on this computer can’t be used: {}", t);
    let own = desk.own().map_err(bad)?;
    let folder = own.draft_folder(was);
    for a in along {
        let new = own.put_along(l.n, &a.name, &a.kind, &a.cid, From::File(&folder.join(&a.file))).map_err(bad)?;
        l.draft.along.push(new);
    }
    throw(desk, was, 0).map(|_| ()).map_err(bad)
}

/// Throws a draft away: one that was written in after so many seconds, in
/// which it can come back. Whether it was one of those.
pub fn throw(desk: &mut Desk, n: i64, wait: i64) -> Result<bool, Trouble> {
    let own = desk.own()?;
    let Some(k) = own.draft(n)? else { return Ok(false) };
    if !own.is_begun(n)? {
        return own.forget_draft(n).map(|()| false);
    }
    let gone = own.throw_draft(n, now() + wait)?;
    if gone && let Some(s) = desk.store(&k.account) {
        s.take_out(&k.message())?;
    }
    Ok(gone)
}

/// A draft that is no longer kept anywhere, once more. Its files went with
/// it.
pub fn anew(desk: &mut Desk, account: &str, d: &Draft) -> Result<i64, String> {
    let make = |desk: &mut Desk| {
        let n = desk.own()?.new_draft(account, d, now())?;
        if let Some(k) = desk.own()?.draft(n)? {
            desk.draw(&k)?;
        }
        Ok(n)
    };
    make(desk).map_err(|t: Trouble| say!("The copy on this computer can’t be used: {}", t))
}

/// What another program made of a draft, in place of ours.
pub fn theirs(desk: &mut Desk, book: &Book, n: i64) -> Result<Letter, String> {
    let bad = |t: Trouble| say!("The copy on this computer can’t be used: {}", t);
    let k = desk.own().and_then(|o| o.draft(n)).map_err(bad)?.ok_or_else(gone)?;
    let s = desk.store(&k.account).ok_or_else(gone)?;
    // (The outbox saw it at the provider. The copy may not have it yet.)
    let api = hub().api(&k.account);
    let got = mailroom_engine::sync::whole(s, &*api, std::slice::from_ref(&k.why), &|| false);
    let here = s.message(&k.why).map_err(bad)?.filter(|n| s.raw(*n).is_ok_and(|r| r.is_some_and(|r| !r.1)));
    let line = here.ok_or_else(|| match got {
        Err(e) => crate::reader::why_not(&e, &k.account),
        Ok(()) => w("What the other program wrote is gone there by now.").into(),
    })?;
    // (Ours is in the copy under the name that it had before.)
    s.take_out(&k.message()).map_err(bad)?;
    desk.own().and_then(|o| o.forget_draft(n)).map_err(bad)?;
    begin(desk, book, &Why::Theirs { account: k.account, message: line })
}

/// The pictures that a quoted mail shows, read for one's own text: they
/// become part of it.
pub fn of_quote(desk: &mut Desk, n: i64, along: &[Along]) -> HashMap<String, Drawn> {
    let Ok(own) = desk.own() else { return HashMap::new() };
    let folder = own.draft_folder(n);
    along.iter().filter(|a| !a.cid.is_empty()).filter_map(|a| Some((a.cid.clone(), drawn(&std::fs::read(folder.join(&a.file)).ok()?)?))).collect()
}

/// The words that were chosen in the mail, above one's own.
fn quoted(said: &str) -> Doc {
    let mut lines: Vec<&str> = said.lines().map(str::trim_end).collect();
    lines.push("");
    let n = lines.len();
    let paras = (0..n).map(|i| doc::Para { quote: u8::from(i + 1 < n), ..doc::Para::default() }).collect();
    Doc::with_paras(lines.join("\n"), None, Some(paras))
}

/// Keeps what was written, and shows it among the drafts of its account.
/// Says when it was kept. None: the draft is gone, or on its way.
pub fn save(desk: &mut Desk, n: i64, account: &str, d: &Draft, aside: bool) -> Result<Option<i64>, String> {
    let done = (|| {
        let was = desk.own()?.draft(n)?;
        let Some(was) = was else { return Ok(None) };
        let begun = desk.own()?.is_begun(n)?;
        if !desk.own()?.save_draft(n, account, d, now(), aside)? {
            return Ok(None);
        }
        let own = desk.own()?;
        let Some(k) = own.draft(n)? else { return Ok(None) };
        if k.version == was.version && begun {
            return Ok(Some(k.changed));
        }
        if was.account != account
            && let Some(s) = desk.store(&was.account)
        {
            s.take_out(&was.message())?;
        }
        desk.draw(&k)?;
        Ok(Some(k.changed))
    })();
    done.map_err(|e: Trouble| e.to_string())
}

/// Puts a letter away that nobody wrote in, or lays it aside.
pub fn close(desk: &mut Desk, n: i64) {
    let done = desk.own().and_then(|own| if own.is_begun(n)? { Ok(()) } else { own.forget_draft(n) });
    if let Err(e) = done {
        tracing::warn!("putting a draft away: {e}");
    }
}

/// Drafts that were opened and never written in, from before.
pub fn sweep(desk: &mut Desk) {
    let done = desk.own().and_then(|own| {
        for k in own.drafts()? {
            if !own.is_begun(k.n)? && k.changed + 24 * 3600 < now() {
                own.forget_draft(k.n)?;
            }
        }
        Ok(())
    });
    if let Err(e) = done {
        tracing::warn!("old drafts: {e}");
    }
}

/// What may be wrong with a mail just before it goes.
pub fn doubts(desk: &Desk, l: &Draft, words: &str, templates: &[Template]) -> Vec<answer::Doubt> {
    use answer::Doubt;
    let mut out = Vec::new();
    let of_templates: BTreeSet<String> = templates.iter().flat_map(|t| answer::blanks(Doc::read(&t.doc).text()).into_iter().map(|b| b.1.to_owned()).collect::<Vec<_>>()).collect();
    if let Some(b) = answer::blanks(words).into_iter().map(|b| b.1).find(|b| of_templates.contains(*b)) {
        out.push(Doubt::Blank(b.to_owned()));
    }
    if l.subject.trim().is_empty() {
        out.push(Doubt::Subject);
    }
    if !l.along.iter().any(|a| a.cid.is_empty())
        && let Some(word) = answer::promises_file(words)
    {
        out.push(Doubt::File(word));
    }
    let known: Vec<String> = desk.stores.iter().flat_map(|s| s.1.wrote_to().unwrap_or_default()).collect();
    for a in l.everyone() {
        if desk.stores.iter().any(|s| s.1.knows(&a).unwrap_or(true)) {
            continue;
        }
        if let Some(like) = answer::alike(&a, known.iter().map(String::as_str)) {
            out.push(Doubt::Alike(a.clone(), like.to_owned()));
        }
    }
    out
}

/// People whose name or address begins so, those that the person writes to
/// first, and without those who are there already.
pub fn suggest(desk: &Desk, begins: &str, not: &BTreeSet<String>, most: usize) -> Vec<Address> {
    let mut all: Vec<Address> = Vec::new();
    for (_, s) in &desk.stores {
        for p in s.people(begins, most + not.len().min(8)).unwrap_or_default() {
            if !not.contains(&p.email) && !all.iter().any(|x| x.email == p.email) {
                all.push(p);
            }
        }
    }
    all.truncate(most);
    all
}

/// A file or a picture for a letter. The bytes go into its own folder.
pub fn attach(desk: &mut Desk, n: i64, name: &str, kind: &str, cid: &str, from: From) -> Result<Along, String> {
    desk.own().and_then(|o| o.put_along(n, name, kind, cid, from)).map_err(|e| say!("“{}” can’t be added: {}", name, e))
}

impl Desk {
    /// Shows a draft among those of its account.
    pub fn draw(&mut self, k: &Kept) -> Result<(), Trouble> {
        let (own, stores) = self.both()?;
        stores.iter().find(|s| s.0 == k.account).map_or(Ok(()), |s| post::show(own, &s.1, k))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_as_html_and_as_text() {
        let d = rich::read::read("<div><b>Sam</b> Example</div><ul><li>Kade 12</li><li><a href=\"https://h.example\">here</a></li></ul>", &|_| None);
        // A text is no HTML until someone makes it that, and then it is the
        // same one.
        assert_eq!((source(&d.keep()), source(&as_source("<b>x</b>")).as_deref()), (None, Some("<b>x</b>")));
        let html = readable(&d);
        assert!(html.lines().count() > 3, "{html}");
        let (back, whole) = as_text(&html);
        assert_eq!((back.keep(), whole), (d.keep(), true), "{html}");
        assert_eq!(signed(&as_source(&html)).text, signed(&d.keep()).text);
        assert_eq!(readable(&Doc::new(String::new(), None)), "");
        // A layout is lost in a text.
        let own = "<table><tr><td><img src=\"https://h.example/a.png\"></td><td>Sam</td></tr></table>";
        let (d, whole) = as_text(own);
        assert!(!whole && d.text().contains("Sam"));
        let s = signed(&as_source(own));
        assert!(s.html.contains("https://h.example/a.png") && s.html.starts_with("<div class=\"mr-sign\">") && s.text.trim() == "Sam", "{s:?}");
        assert_eq!(signed(&as_source("  ")), Piece::default());
    }
}
