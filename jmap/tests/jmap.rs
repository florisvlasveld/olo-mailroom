//! The scenes with the stand-in for Fastmail, and what only JMAP has.

mod own;
#[path = "../../mailroom-engine/tests/scenes/mod.rs"]
mod scenes;

use std::sync::Arc;

use mailroom_engine::{
    Address, Fault, Own, Provider, Role, Store,
    guard::Mode,
    post::{self, Draft, Kept, Piece, State, why},
    provider::{Cursor, Event, How, Mark, Which},
    queue::Verb,
    search::Query,
    standin::{Letter, Mailbox, World},
    sync,
};
use mailroom_jmap::{
    Api, Jmap, Token,
    standin::{self, Standin},
};
use olo_sync::Mutex;
use own::{SAM, places};
use scenes::Desk;

struct There {
    world: Arc<Mutex<World>>,
    server: Standin,
}

fn there() -> Arc<There> {
    // (Every test has the same clock. It is set before any of them asks.)
    static CLOCK: std::sync::Once = std::sync::Once::new();
    CLOCK.call_once(|| mailroom_engine::clock::set(&scenes::now()));
    let mut w = World::new("ordinary", &scenes::now());
    w.boxes.values_mut().for_each(standin::labels);
    let world = Arc::new(Mutex::new(w));
    Arc::new(There { server: Standin::start(world.clone()).unwrap(), world })
}

fn api(t: &Arc<There>, address: &str, mode: Mode) -> Jmap {
    let (u, a) = (t.clone(), address.to_owned());
    let last = Mutex::new(None::<String>);
    let keys = move |fresh: bool| {
        let mut last = last.lock().unwrap();
        if fresh || last.is_none() {
            *last = Some(u.server.key(&a));
        }
        Ok(Token::new(last.as_ref().unwrap()))
    };
    Jmap::new(Api::new(&t.server.session(), address, Box::new(keys), Box::new(move || mode.clone())))
}

fn with(t: Arc<There>, address: &str, mode: Mode) -> Desk {
    let folder = tempfile::Builder::new().prefix("mailroom-").tempdir_in("/var/tmp").unwrap();
    let (w, f, l, c) = (t.clone(), t.clone(), t.clone(), t.clone());
    Desk {
        api: Box::new(api(&t, address, mode)),
        store: Store::open(&folder.path().join("copy"), address).unwrap(),
        world: Box::new(move |g| g(&mut w.world.lock().unwrap())),
        fault: Box::new(move |g| {
            f.server.fault(
                "",
                match g {
                    Fault::Unreachable(_) => standin::Fault::Away,
                    Fault::Server(n) => standin::Fault::Status(n),
                    Fault::Wait(_) => standin::Fault::Status(429),
                    other => panic!("no way to make {other:?}"),
                },
            )
        }),
        lost: Box::new(move |what| l.server.fault(if what == "send" { "EmailSubmission/set" } else { "Email/import" }, standin::Fault::Lost)),
        cut: Box::new(move || c.server.fault("EmailSubmission/set", standin::Fault::Away)),
        names: Box::new(standin::called),
        now: scenes::now(),
        folder: folder.path().to_owned(),
        keep: vec![Box::new(folder), Box::new(t)],
    }
}

fn desk(address: &str) -> Desk {
    with(there(), address, Mode::Everything)
}

scenes!(desk);

/// What real servers are tried with too.
macro_rules! own {
    ($($name:ident)*) => { $( #[test] fn $name() { own::$name(desk(SAM)); } )* };
}

own! { done_goes_to_the_archive a_mail_with_two_labels to_trash_and_back a_large_file_stays_there a_label_below_another }

#[test]
fn a_search_finds_the_same_here_and_there() {
    own::a_search_finds_the_same_here_and_there(with(there(), SAM, Mode::ReadOnly), true);
}

#[test]
fn a_search_reaches_behind_the_copy() {
    scenes::search::a_search_reaches_behind_the_copy(with(there(), SAM, Mode::ReadOnly));
}

/// What the server was asked that could change something.
fn changes(t: &There) -> Vec<String> {
    t.server.asked().into_iter().filter(standin::is_change).map(|c| c.0).collect()
}

/// With changes off not one call goes out that could change something,
/// whatever is looked at.
#[test]
fn reading_only() {
    let t = there();
    let d = with(t.clone(), SAM, Mode::ReadOnly).full();
    d.act(&Verb::Done, d.about("Invoice 2026-114"));
    let r = d.round().unwrap();
    assert_eq!((r.sent, r.refused, d.store.waiting().unwrap().refused.len()), (0, 1, 1));
    assert!(matches!(d.api.make_place("New"), Err(Fault::Guarded(_))) && !d.api.can().change);
    sync::search(&d.store, &*d.api, &Query::read("cover filename:pdf ", &d.now), None).unwrap();
    let l = d.store.conversation(d.about("Cover, second round").thread).unwrap().pop().unwrap();
    d.api.fetch(std::slice::from_ref(&l.id), How::Whole).unwrap();
    d.api.conversation(&d.there(|b| (d.names)(b, b.about("Cover, second round").unwrap()).1)).unwrap();
    d.api.file(&l.id, "2").unwrap();
    assert!(d.api.met("mona@harbour.example", d.seconds()).unwrap() && !d.api.met("nobody@else.example", d.seconds()).unwrap());
    assert_eq!(changes(&t), Vec::<String>::new());
}

/// The server says how many requests it takes at once. Another program of the
/// person's counts too, and then ours waits for a moment.
#[test]
fn not_too_many_at_once() {
    let t = there();
    let d = with(t.clone(), SAM, Mode::ReadOnly).full();
    let (one, all) = (api(&t, SAM, Mode::ReadOnly), d.there(|b| b.messages.keys().map(|n| standin::called(b, *n).0).collect::<Vec<_>>()));
    std::thread::scope(|s| {
        for api in [&*d.api, &one] {
            for _ in 0..3 {
                s.spawn(|| assert_eq!(api.fetch(&all, How::Whole).unwrap().len(), all.len()));
            }
        }
    });
    assert!(t.server.abreast() > 1);
}

/// A key that the person made for reading only.
#[test]
fn a_key_that_only_reads() {
    let t = there();
    t.server.only_read(true);
    let d = with(t, SAM, Mode::Everything).full();
    assert!(!d.api.can().change);
    d.act(&Verb::Done, d.about("Invoice 2026-114"));
    assert_eq!(d.round().unwrap().refused, 1);
    assert!(d.store.waiting().unwrap().refused[0].why.contains("can only read"));
}

/// The person takes the key back, and gives another one.
#[test]
fn a_key_that_ended() {
    let t = there();
    let d = with(t.clone(), SAM, Mode::Everything).full();
    t.server.end_keys();
    // (It asks for the key once more, and gets a new one here.)
    d.round().unwrap();
    let old = Jmap::new(Api::new(&t.server.session(), SAM, Box::new(|_| Ok(Token::new("fmu1-old"))), Box::new(|| Mode::ReadOnly)));
    assert!(matches!(old.hello(), Err(Fault::SignIn)), "{:?}", old.hello());
}

/// More mail than goes into one answer, one page or one change.
#[test]
fn a_little_at_a_time() {
    let t = there();
    t.server.most(7, 3);
    let d = with(t.clone(), SAM, Mode::Everything).full();
    // (All of it, each once.)
    let mut all = Vec::new();
    let mut page = None;
    loop {
        let p = d.api.list(&Which { everywhere: true, ..Which::default() }, page.as_deref()).unwrap();
        assert!(p.ids.len() <= 7);
        all.extend(p.ids.into_iter().map(|i| i.0));
        page = p.next;
        if page.is_none() {
            break;
        }
    }
    let there: Vec<String> = d.there(|b| b.order.iter().map(|o| standin::called(b, o.1).0).collect());
    assert_eq!(all, there);
    d.api.apply(&all, &Mark { starred: Some(true), ..Mark::default() }).unwrap();
    d.round().unwrap();
    d.agree();
    assert!(d.there(|b| b.messages.values().all(|k| k.starred)));
}

/// A list goes on when the mail that it stopped at is thrown away meanwhile,
/// and when new mail comes in.
#[test]
fn a_page_after_one_that_is_gone() {
    let t = there();
    t.server.most(30, 30);
    let d = with(t, SAM, Mode::ReadOnly);
    let which = Which { everywhere: true, ..Which::default() };
    for gone in [false, true] {
        let first = d.api.list(&which, None).unwrap();
        let last = first.ids.last().unwrap().0.clone();
        let rest: Vec<String> = d.there(|b| b.order.iter().map(|o| standin::called(b, o.1).0).skip_while(|i| *i != last).skip(1).take(5).collect());
        d.there(|b| {
            b.deliver(&Letter::from("Pim", "pim@example.net").subject("Hello").text("Hello.").at(scenes::now().timestamp().as_millisecond()).labels(&["INBOX"]));
            if gone {
                let n = *b.messages.keys().find(|n| standin::called(b, **n).0 == last).unwrap();
                b.remove(n);
            }
        });
        let next = d.api.list(&which, first.next.as_deref()).unwrap();
        let at = next.ids.iter().position(|i| i.0 == rest[0]).expect("where it stopped");
        assert!(next.ids[at..].iter().map(|i| &i.0).take(5).eq(&rest), "gone: {gone}");
        assert_eq!(at == 0, !gone);
    }
}

/// Old mail that another program puts there isn't new, and a cursor that this
/// server never gave is too old.
#[test]
fn what_is_new() {
    let d = desk(SAM);
    let since = d.api.hello().unwrap().cursor;
    let put = |days: i64| d.there(|b| b.deliver(&Letter::from("Pim", "pim@example.net").subject("Hello").text("Hello.").at((d.seconds() - days * 86400) * 1000).labels(&["INBOX"])));
    let (old, new) = (put(3), put(0));
    let c = d.api.changes(&since).unwrap();
    let id = |n: u64| d.there(|b| standin::called(b, n).0);
    assert!(c.events.iter().any(|e| matches!(e, Event::Here { id: i, .. } if *i == id(old))), "{:?}", c.events);
    assert!(c.events.iter().any(|e| matches!(e, Event::New { id: i, .. } if *i == id(new))), "{:?}", c.events);
    assert_eq!(d.api.changes(&c.cursor).unwrap().events, []);
    for wrong in ["", "x", "12", "12 other", "x 1000"] {
        assert!(matches!(d.api.changes(&Cursor(wrong.into())), Err(Fault::Expired)), "{wrong}");
    }
}

/// An answer that never comes. The change goes again, which does no harm.
#[test]
fn a_change_without_an_answer() {
    let t = there();
    let d = with(t.clone(), SAM, Mode::Everything).full();
    t.server.fault("Email/set", standin::Fault::Lost);
    d.act(&Verb::Done, d.about("Invoice 2026-101"));
    let s = d.about("Invoice 2026-114");
    d.act(&Verb::Done, s);
    assert!(d.round().is_err());
    d.round().unwrap();
    assert_eq!(d.store.waiting().unwrap().changes, 0);
    d.agree();
}

/// Between our look and our change another program takes the other label.
#[test]
fn nowhere_after_all() {
    let t = there();
    let d = with(t.clone(), SAM, Mode::Everything).full();
    t.server.fault("Email/set", standin::Fault::No("invalidProperties".into()));
    d.act(&Verb::Done, d.about("Invoice 2026-114"));
    let r = d.round().unwrap();
    assert_eq!((r.sent, r.refused), (1, 0));
    d.agree();
}

/// Many mails change at once, more than one answer has.
#[test]
fn many_changes() {
    let t = there();
    t.server.most(10, 500);
    let d = with(t, SAM, Mode::Everything).full();
    d.there(|b: &mut Mailbox| {
        let all: Vec<u64> = b.messages.keys().copied().collect();
        for (i, n) in all.into_iter().enumerate() {
            if i % 5 == 0 {
                b.remove(n);
            } else {
                b.mark(n, &Mark { unread: Some(i % 2 == 0), starred: Some(i % 3 == 0), ..Mark::default() });
            }
        }
    });
    d.round().unwrap();
    d.agree();
}

/// A trial with one label: what isn't in it stays as it is.
#[test]
fn one_label_only() {
    let t = there();
    let invoices = t.world.lock().unwrap().boxes[SAM].places.iter().find(|p| p.name == "Invoices").unwrap().id.clone();
    let d = with(t.clone(), SAM, Mode::Only(invoices)).full();
    d.act(&Verb::Done, d.about("Cover, second round"));
    d.act(&Verb::Done, d.about("Invoice 2026-114"));
    let r = d.round().unwrap();
    assert_eq!((r.sent, r.refused), (1, 1));
    assert_eq!(places(&d, "Invoice 2026-114"), ["Invoices"]);
    assert!(places(&d, "Cover, second round").contains(&"Inbox".to_owned()));
    assert!(d.store.places().unwrap().role(Role::Archive).is_some());
}

/// One who writes from this account.
struct Writer {
    t: Arc<There>,
    d: Desk,
    own: Own,
    n: i64,
}

impl Writer {
    fn new(from: &str, to: &str) -> Writer {
        let t = there();
        let d = with(t.clone(), SAM, Mode::Everything).full();
        let own = Own::open(&d.folder.join("own")).unwrap();
        let n = own.new_draft(&d.store.key, &Writer::letter(from, to), d.seconds()).unwrap();
        Writer { t, d, own, n }
    }

    fn letter(from: &str, to: &str) -> Draft {
        let text = |t: &str| Piece { html: format!("<p>{t}</p>"), text: t.into() };
        Draft { from: Address::new("Sam Example", from), to: vec![Address::new("", to)], subject: "The mooring".into(), text: text("Pier 4."), ..Draft::default() }
    }

    fn it(&self) -> Kept {
        self.own.draft(self.n).unwrap().expect("the letter")
    }

    fn state(&self) -> Option<State> {
        self.own.draft(self.n).unwrap().map(|k| k.state)
    }

    fn at(&self, after: i64) -> Result<post::Report, sync::Failure> {
        post::round(&self.own, &self.d.store, &*self.d.api, self.d.seconds() + after, false, &|| false)
    }

    /// It goes ten seconds after this.
    fn send(&self, after: i64) {
        assert!(self.own.post_draft(self.n, self.d.seconds() + after + 10, false, &self.it().draft.everyone()).unwrap());
        self.at(after + 1).unwrap();
    }

    fn sent(&self) -> usize {
        self.d.there(|b| b.sent.len())
    }
}

/// It went, and the server left it among the drafts. It is brought to Sent as
/// often as that takes, and nobody can send it a second time meanwhile.
#[test]
fn what_went_is_only_filed() {
    let w = Writer::new(SAM, "mona@harbour.example");
    w.send(0);
    w.t.server.leaves(true);
    // (It is tried twice at once.)
    (0..2).for_each(|_| w.t.server.fault("Email/set", standin::Fault::Status(503)));
    assert!(w.at(10).is_err());
    assert_eq!((w.sent(), w.state(), w.it().why.as_str()), (1, Some(State::Going), why::HANDED));
    assert_eq!(places(&w.d, "The mooring"), ["Drafts"]);
    // No window says that it is still on its way, and nobody can hold it,
    // write in it, throw it away or send it.
    assert_eq!(w.own.errands().unwrap(), []);
    let (now, it) = (w.d.seconds() + 11, w.it());
    assert!(!w.own.hold_draft(w.n).unwrap() && !w.own.throw_draft(w.n, now).unwrap() && !w.own.post_draft(w.n, now, false, &it.draft.everyone()).unwrap());
    assert!(!w.own.save_draft(w.n, &it.account, &it.draft, now, true).unwrap());
    // The server doesn't answer for a while.
    for t in [100, 200] {
        w.t.server.fault("Email/get", standin::Fault::Status(503));
        assert!(w.at(t).is_err());
    }
    let r = w.at(900).unwrap();
    assert_eq!((r.sent.len(), w.sent(), w.state()), (1, 1, None));
    assert_eq!(places(&w.d, "The mooring"), ["Sent"]);
    w.d.round().unwrap();
    w.d.agree();
}

/// It went, and somebody threw it away there before it was filed.
#[test]
fn what_went_and_is_gone() {
    let w = Writer::new(SAM, "mona@harbour.example");
    w.send(0);
    w.t.server.leaves(true);
    // (It is tried twice at once.)
    (0..2).for_each(|_| w.t.server.fault("Email/set", standin::Fault::Status(503)));
    assert!(w.at(10).is_err());
    w.d.there(|b| b.about("The mooring").map(|n| b.remove(n)));
    let r = w.at(100).unwrap();
    assert_eq!((r.sent.len(), w.sent(), w.state()), (1, 1, None));
    w.d.round().unwrap();
    w.d.agree();
}

/// The answer was lost, and the server has it as sent while the draft is
/// where it was.
#[test]
fn a_lost_answer_and_a_draft_that_stayed() {
    let w = Writer::new(SAM, "mona@harbour.example");
    w.send(0);
    w.t.server.leaves(true);
    w.t.server.fault("EmailSubmission/set", standin::Fault::Lost);
    assert!(w.at(10).is_err());
    assert_eq!((w.sent(), w.state()), (1, Some(State::Going)));
    w.at(100).unwrap();
    assert_eq!((w.sent(), w.state()), (1, None));
    assert_eq!(places(&w.d, "The mooring"), ["Sent"]);
}

/// The request never arrived, and another program sent something since. So
/// the state is another one, and nobody can tell: the person is asked.
#[test]
fn two_programs_send() {
    let w = Writer::new(SAM, "mona@harbour.example");
    w.send(0);
    w.t.server.fault("EmailSubmission/set", standin::Fault::Away);
    assert!(w.at(10).is_err());
    w.t.server.another_sends(SAM);
    for t in 1..20 {
        w.at(10 + t * 400).unwrap();
    }
    assert_eq!((w.sent(), w.state()), (0, Some(State::Unsure)));
    // The draft is still there, and it is this one.
    w.d.round().unwrap();
    w.d.agree();
    assert_eq!(places(&w.d, "The mooring"), ["Drafts"]);
    // They look, and send it again.
    w.send(9000);
    w.at(9010).unwrap();
    assert_eq!((w.sent(), w.state()), (1, None));
    w.d.round().unwrap();
    w.d.agree();
}

/// A server whose state says nothing can't tell a second try either.
#[test]
fn a_state_that_says_nothing() {
    let w = Writer::new(SAM, "mona@harbour.example");
    w.t.server.still();
    w.send(0);
    w.at(10).unwrap();
    assert_eq!((w.sent(), w.state()), (1, None));
    let n = w.own.new_draft(&w.d.store.key, &Writer::letter(SAM, "eva@harbour.example"), w.d.seconds() + 20).unwrap();
    let w = Writer { n, ..w };
    w.send(20);
    w.t.server.fault("EmailSubmission/set", standin::Fault::Away);
    assert!(w.at(30).is_err());
    for t in 1..20 {
        w.at(30 + t * 400).unwrap();
    }
    assert_eq!((w.sent(), w.state()), (1, Some(State::Unsure)));
}

/// What the server says no to doesn't go, and says why.
#[test]
fn what_is_refused_says_why() {
    let w = Writer::new(SAM, "nobody@harbour.example");
    w.send(0);
    w.at(10).unwrap();
    assert_eq!((w.sent(), w.state(), w.it().why.as_str()), (0, Some(State::Refused), "There is nobody by this name (nobody@harbour.example)"));
    // From an address that isn't the person's.
    let w = Writer::new("sam@elsewhere.example", "mona@harbour.example");
    w.send(0);
    w.at(10).unwrap();
    assert!(w.sent() == 0 && w.state() == Some(State::Refused) && w.it().why.contains("sam@elsewhere.example"), "{}", w.it().why);
    // One of a whole domain is.
    let w = Writer::new("race@boat.example", "mona@harbour.example");
    w.send(0);
    w.at(10).unwrap();
    assert_eq!((w.sent(), w.state()), (1, None));
}

/// With a key that can't send, a draft is kept there and nothing goes.
#[test]
fn a_key_that_cannot_send() {
    let w = Writer::new(SAM, "mona@harbour.example");
    w.t.server.sends(false);
    let one = api(&w.t, SAM, Mode::Everything);
    let round = |after: i64| post::round(&w.own, &w.d.store, &one, w.d.seconds() + after, false, &|| false).unwrap();
    round(60);
    assert_eq!(places(&w.d, "The mooring"), ["Drafts"]);
    assert!(one.aliases().unwrap().is_empty());
    assert!(w.own.post_draft(w.n, w.d.seconds() + 70, false, &w.it().draft.everyone()).unwrap());
    round(70);
    round(80);
    assert_eq!((w.sent(), w.state(), w.it().why.as_str()), (0, Some(State::Refused), why::TOKEN));
}

/// The addresses to write from, with what the person signs with at Fastmail.
#[test]
fn addresses_to_write_from() {
    let all = api(&there(), SAM, Mode::ReadOnly).aliases().unwrap();
    assert_eq!(
        all.iter().map(|a| (a.who.name.as_str(), a.who.email.as_str(), a.usual)).collect::<Vec<_>>(),
        [("Sam Example", SAM, true), ("Harbour Studio", "info@harbour.example", false), ("", "*@boat.example", false)]
    );
    assert!(all[0].signature.contains("Kade 12"));
}

/// With changes off no draft leaves this computer, and no bytes of one.
#[test]
fn nothing_is_written_when_changes_are_off() {
    let w = Writer::new(SAM, "mona@harbour.example");
    let one = api(&w.t, SAM, Mode::ReadOnly);
    changes(&w.t);
    let round = |after: i64| post::round(&w.own, &w.d.store, &one, w.d.seconds() + after, false, &|| false).unwrap();
    round(60);
    assert_eq!(w.state(), Some(State::Writing));
    assert!(w.own.post_draft(w.n, w.d.seconds() + 70, false, &w.it().draft.everyone()).unwrap());
    round(80);
    assert_eq!((w.state(), w.it().why.as_str()), (Some(State::Refused), why::OFF));
    for f in [one.send_draft("x"), one.keep_draft(None, None, b"To: a@b.example\r\n\r\nHi").map(|_| mailroom_engine::provider::Went::No)] {
        assert!(matches!(f, Err(Fault::Guarded(_) | Fault::Unknown)), "{f:?}");
    }
    assert_eq!((changes(&w.t), w.sent()), (Vec::<String>::new(), 0));
}
