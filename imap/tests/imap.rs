//! The scenes with the stand-in IMAP server, once with all the ways that
//! make a server quick and once with none, and what only IMAP has.

mod own;
#[path = "../../mailroom-engine/tests/scenes/mod.rs"]
mod scenes;

use std::{path::Path, sync::Arc};

use mailroom_engine::{
    Address, Fault, Own, Provider, Role, Store,
    guard::Mode,
    mail::Mail,
    own::Settings,
    post::{self, Draft, Kept, Piece, State, why},
    provider::{Cursor, How, Mark, There as Named, Went},
    queue::Verb,
    search::Query,
    standin::{Letter, Mailbox, World},
    sync,
};
use mailroom_imap::{
    Door, Imap, Out,
    standin::{self, Able, PASSWORD, Standin},
};
use olo_mail::SentCopy;
use olo_sync::Mutex;
use own::{SAM, places};
use scenes::Desk;

struct There {
    world: Arc<Mutex<World>>,
    server: Standin,
    /// What Olo's list says of the copy in Sent.
    copy: SentCopy,
    password: Mutex<String>,
}

fn there(able: Able) -> Arc<There> {
    sends(able, SentCopy::Append, false)
}

/// `copy`: what Olo's list says of the copy in Sent. `keeps`: what the server
/// does.
fn sends(able: Able, copy: SentCopy, keeps: bool) -> Arc<There> {
    // (Every test has the same clock. It is set before any of them asks.)
    static CLOCK: std::sync::Once = std::sync::Once::new();
    CLOCK.call_once(|| mailroom_engine::clock::set(&scenes::now()));
    let mut w = World::new("ordinary", &scenes::now());
    w.boxes.values_mut().for_each(standin::folders);
    let world = Arc::new(Mutex::new(w));
    let server = Standin::start(world.clone(), able).unwrap();
    server.keeps(keeps);
    Arc::new(There { server, world, copy, password: Mutex::new(PASSWORD.into()) })
}

fn door(t: &There, address: &str) -> Door {
    Door { host: "127.0.0.1".into(), port: t.server.port(), pinned: None, plain: true, user: address.into(), password: PASSWORD.into() }
}

/// Mail goes out through the stand-in. Who files it is found out each time.
fn out(t: &Arc<There>, address: &str) -> Out {
    let at = olo_mail::smtp::Submission::Plain(t.server.out());
    let account = olo_mail::Account { address: address.into(), provider: olo_mail::Provider::Imap };
    let (t, copy) = (t.clone(), t.copy);
    Out { hand: Box::new(move |from, to, raw| olo_mail::smtp::send_at(&at, &account, &olo_mail::Auth::Password(t.password.lock().unwrap().clone()), from, to, raw)), copy: Box::new(move || copy) }
}

fn api(t: &Arc<There>, address: &str, mode: Mode, folder: &Path) -> Imap {
    called("a stand-in", t, address, mode, folder)
}

fn called(server: &str, t: &Arc<There>, address: &str, mode: Mode, folder: &Path) -> Imap {
    let (u, a) = (t.clone(), address.to_owned());
    Imap::new(address, Box::new(move || Ok(door(&u, &a))), out(t, address), Box::new(move || mode.clone()), folder, server).unwrap()
}

fn with(t: Arc<There>, address: &str, mode: Mode, own: bool) -> Desk {
    let folder = tempfile::Builder::new().prefix("mailroom-").tempdir_in("/var/tmp").unwrap();
    let copy = folder.path().join("copy");
    let store = Store::open(&copy, address).unwrap();
    let (w, f, l, c) = (t.clone(), t.clone(), t.clone(), t.clone());
    Desk {
        api: Box::new(api(&t, address, mode, &copy)),
        store,
        world: Box::new(move |g| g(&mut w.world.lock().unwrap())),
        fault: Box::new(move |g| {
            f.server.fault(
                "",
                match g {
                    Fault::Unreachable(_) => standin::Fault::Away,
                    Fault::Server(_) => standin::Fault::No("UNAVAILABLE".into()),
                    Fault::Wait(_) => standin::Fault::No("LIMIT".into()),
                    other => panic!("no way to make {other:?}"),
                },
            )
        }),
        lost: Box::new(move |what| l.server.fault(if what == "send" { "DATA" } else { "APPEND" }, standin::Fault::Lost)),
        cut: Box::new(move || c.server.fault("DATA", standin::Fault::Away)),
        names: if own { Box::new(Standin::names) } else { Box::new(scenes::numbers) },
        now: scenes::now(),
        folder: folder.path().to_owned(),
        keep: vec![Box::new(folder), Box::new(t)],
    }
}

mod full {
    use super::*;

    fn desk(address: &str) -> Desk {
        with(sends(Able::FULL, SentCopy::Detect, true), address, Mode::Everything, false)
    }

    scenes!(desk);
}

/// It leaves the copy in Sent to us, as most do. (Whether a mail went whose
/// answer was lost can't be seen there: `nobody_knows` in here.)
macro_rules! writing {
    ($desk:path) => {
        scenes! { $desk: a_mail_goes_once an_answer_stays_in_its_conversation what_never_left_is_sent_again when_nobody_knows_the_person_is_asked a_draft_that_was_changed_elsewhere
        it_goes_to_whom_the_window_showed send_later send_later_goes_now the_program_ends a_draft_is_thrown_away files_go_along a_draft_of_another_program a_draft_known_by_its_message
        a_draft_with_two_names a_draft_that_was_renamed_between a_new_from_leaves_the_draft_of_another_program nobody_answers an_invitation_is_answered }
    };
}

mod moves {
    use super::*;

    fn desk(address: &str) -> Desk {
        with(there(Able::FULL), address, Mode::Everything, false)
    }

    writing!(desk);
}

mod bare {
    use super::*;

    fn desk(address: &str) -> Desk {
        with(there(Able::BARE), address, Mode::Everything, true)
    }

    reading!(desk);
    writing!(desk);
}

/// The lasting names in their newer form: a server can have only that one.
mod newer {
    use super::*;

    fn desk(address: &str) -> Desk {
        with(there(Able { newer: true, ..Able::FULL }), address, Mode::Everything, false)
    }

    scenes! { desk: everything_comes_and_is_sorted a_conversation_by_its_id moves_and_what_they_leave a_snooze_comes_back_on_top }
}

/// Once with a server that can do everything, once with one that can't, and
/// with two that don't look for headers.
fn both(f: impl Fn(Arc<There>, bool)) {
    for (able, own) in [(Able::FULL, false), (Able::BARE, true), (Able { newer: true, headers: false, ..Able::FULL }, false), (Able { headers: false, ..Able::BARE }, true)] {
        f(there(able), own);
    }
}

fn index(d: &Desk) -> std::path::PathBuf {
    d.folder.join("copy/imap.db")
}

/// What the server was asked that could change something.
fn changes(t: &There) -> Vec<String> {
    t.server.asked().into_iter().filter(|a| standin::is_change(a)).collect()
}

/// With changes off not one command goes out that could change something,
/// whatever is looked at: a folder is opened to be read.
#[test]
fn reading_only() {
    both(|t, own| {
        let d = with(t.clone(), SAM, Mode::ReadOnly, own).full();
        d.act(&Verb::Done, d.about("Invoice 2026-114"));
        let r = d.round().unwrap();
        assert_eq!((r.sent, r.refused, d.store.waiting().unwrap().refused.len()), (0, 1, 1));
        assert!(d.api.make_place("New").is_err());
        sync::search(&d.store, &*d.api, &Query::read("cover ", &d.now), None).unwrap();
        let l = d.store.conversation(d.about("Cover, second round").thread).unwrap().pop().unwrap();
        let k = d.api.fetch(std::slice::from_ref(&l.id), How::Whole).unwrap();
        d.api.conversation(&d.there(|b| (d.names)(b, b.about("Cover, second round").unwrap()).1)).unwrap();
        d.api.file(&l.id, "2").unwrap();
        assert!(d.api.met("mona@harbour.example", d.seconds()).unwrap() && !d.api.met("nobody@else.example", d.seconds()).unwrap());
        assert_eq!((k.len(), changes(&t)), (1, vec![]));
    });
}

/// A folder takes its mail along when it goes. So the server is asked for that
/// only right after it said that there is none in it.
#[test]
fn a_folder_with_mail_in_it_stays() {
    both(|t, own| {
        let d = with(t.clone(), SAM, Mode::Everything, own).full();
        let p = d.api.make_place("Norway").unwrap();
        d.round().unwrap();
        // Another program puts a mail there that nobody here has seen.
        let mut letter = Letter::from("Mona Visser", "mona@harbour.example").subject("Boats");
        letter.places = vec!["Norway".into()];
        let n = d.there(|b| b.deliver(&letter));
        t.server.asked();
        assert_eq!((d.api.alone_in(&p.id), d.api.drop_place(&p.id)), (Ok(1), Ok(false)));
        assert_eq!(changes(&t), Vec::<String>::new());
        for id in ["INBOX", "Archive", "Sent"] {
            let id = d.called(id);
            assert!(d.api.drop_place(&id).is_err() && d.api.rename_place(&id, "Else").is_err() && d.api.alone_in(&id).is_err(), "{id}");
        }
        assert_eq!(changes(&t), Vec::<String>::new());
        mailroom_engine::labels::delete(&d.store, &*d.api, &p.id, d.seconds()).unwrap();
        let asked = t.server.asked();
        let at = asked.iter().position(|a| a.starts_with("DELETE")).unwrap();
        let before = &asked[at - 3..at];
        assert!(before[2].starts_with("EXAMINE") && before[2].contains("INBOX") && before.iter().any(|a| a.starts_with("EXAMINE") && a.contains("Norway")), "{before:?}");
        assert!(!before.iter().any(|a| standin::is_change(a)), "{before:?}");
        assert_eq!(asked.iter().filter(|a| a.starts_with("DELETE")).count(), 1);
        assert!(d.there(|b| b.messages[&n].places.iter().eq(["Archive"])));
    });
}

/// The server gives all mails of a folder other numbers, which it may do at
/// any time. Nothing is new, nothing is gone, and a change still reaches the
/// right mail.
#[test]
fn another_numbering() {
    both(|t, own| {
        let d = with(t.clone(), SAM, Mode::Everything, own).full();
        let (s, before) = (d.about("Invoice 2026-114"), d.store.last_arrival().unwrap());
        t.server.renumber(SAM, "INBOX");
        // (A change that waits doesn't touch another mail.)
        d.act(&Verb::Done, s);
        for _ in 0..3 {
            _ = d.round();
        }
        assert_eq!((d.store.waiting().unwrap().changes, d.store.last_arrival().unwrap()), (0, before));
        assert_eq!(places(&d, "Invoice 2026-114"), ["Archive"]);
        d.agree();
    });
}

/// The index can be made again from nothing, and the copy stays as it is.
#[test]
fn a_lost_index() {
    both(|t, own| {
        let mut d = with(t.clone(), SAM, Mode::Everything, own).full();
        let before = d.store.last_arrival().unwrap();
        std::fs::create_dir(d.folder.join("other")).unwrap();
        d.api = Box::new(api(&t, SAM, Mode::Everything, &d.folder.join("other")));
        d.there(|b| {
            let n = b.about("Invoice 2026-114").unwrap();
            b.mark(n, &Mark { starred: Some(true), unread: Some(false), ..Mark::default() });
        });
        d.round().unwrap();
        d.round().unwrap();
        d.agree();
        assert_eq!(d.store.last_arrival().unwrap(), before);
        d.act(&Verb::Done, d.about("Invoice 2026-114"));
        d.round().unwrap();
        d.agree();
        // (A place in the list of changes that isn't this index's.)
        assert!(matches!(d.api.changes(&Cursor("old:3".into())), Err(Fault::Expired)));
    });
}

/// The account moves to another server, and a program that runs already
/// still talks with the old one. Its mail doesn't get among that of the new
/// one, and nothing it wants to change goes to the wrong mail.
#[test]
fn another_server() {
    both(|t, own| {
        let mut d = with(t.clone(), SAM, Mode::Everything, own).full();
        let new = there(if own { Able::BARE } else { Able::FULL });
        let gone = |b: &mut Mailbox| {
            let n = b.about("Invoice 2026-114").unwrap();
            assert!(b.remove(n));
        };
        gone(new.world.lock().unwrap().boxes.get_mut(SAM).unwrap());
        let mut other: Box<dyn Provider> = Box::new(called("the new one", &new, SAM, Mode::Everything, &d.folder.join("copy")));
        std::mem::swap(&mut d.api, &mut other);
        let w = new.clone();
        d.world = Box::new(move |g| g(&mut w.world.lock().unwrap()));
        // The old one, before the new one has looked and after it.
        for _ in 0..2 {
            std::mem::swap(&mut d.api, &mut other);
            t.world
                .lock()
                .unwrap()
                .boxes
                .get_mut(SAM)
                .unwrap()
                .deliver(&Letter::from("Pim", "pim@example.net").subject("To the old address").text("Hello.").at(d.now.timestamp().as_millisecond()).labels(&["INBOX", "UNREAD"]));
            assert!(d.round().is_err());
            std::mem::swap(&mut d.api, &mut other);
            for _ in 0..3 {
                _ = d.round();
            }
            d.agree();
        }
        d.act(&Verb::Done, d.about("Cover, second round"));
        d.round().unwrap();
        d.agree();
        assert_eq!(changes(&t), Vec::<String>::new());
    });
}

/// A server that takes one connection, or two.
#[test]
fn few_connections() {
    for most in [1, 2] {
        both(|t, own| {
            t.server.limit(most);
            let d = with(t.clone(), SAM, Mode::Everything, own).full();
            std::thread::scope(|s| {
                let all: Vec<_> = ["cover ", "invoice ", "boats ", "chosen "].map(|q| s.spawn(|| sync::search(&d.store, &*d.api, &Query::read(q, &d.now), None).map(|_| ()))).into_iter().collect();
                all.into_iter().for_each(|a| a.join().unwrap().unwrap());
            });
            assert!(t.server.connections() <= most);
        });
    }
}

/// Connections end without a word, and nobody notices.
#[test]
fn a_connection_that_is_gone() {
    both(|t, own| {
        let d = with(t.clone(), SAM, Mode::Everything, own).full();
        for _ in 0..3 {
            t.server.hang_up();
            d.round().unwrap();
        }
        t.server.hang_up();
        d.act(&Verb::Done, d.about("Invoice 2026-114"));
        // (A change goes out once on one connection. The next round sends it
        // when that one was gone.)
        _ = d.round();
        d.round().unwrap();
        assert_eq!(d.store.waiting().unwrap().changes, 0);
        d.agree();
    });
}

/// A move stops at each of its steps, before or after the server did it.
/// The mail is in one place afterwards, once.
#[test]
fn a_move_that_stops_halfway() {
    let steps: [(Able, bool, &[&str]); 3] =
        [(Able::FULL, false, &["UID MOVE"]), (Able { moves: false, ..Able::FULL }, false, &["UID COPY", "UID STORE", "UID EXPUNGE"]), (Able::BARE, true, &["UID COPY", "UID STORE"])];
    for (able, own, steps) in steps {
        for step in steps {
            for f in [standin::Fault::Away, standin::Fault::Lost, standin::Fault::No("UNAVAILABLE".into())] {
                let t = there(able);
                let d = with(t.clone(), SAM, Mode::Everything, own).full();
                let before = t.server.numbers(SAM, "Archive");
                t.server.fault(step, f.clone());
                d.act(&Verb::Done, d.about("Invoice 2026-114"));
                let one = d.round();
                assert!(one.is_err() || f == standin::Fault::Lost || d.store.waiting().unwrap().changes == 1, "{step} {f:?} {one:?}");
                // (As when the program ended there.)
                let d = Desk { api: Box::new(api(&t, SAM, Mode::Everything, &d.folder.join("copy"))), ..d };
                _ = d.round();
                d.round().unwrap();
                d.round().unwrap();
                assert_eq!(d.store.waiting().unwrap().changes, 0, "{step} {f:?}");
                assert_eq!((places(&d, "Invoice 2026-114"), t.server.numbers(SAM, "Archive")), (vec!["Archive".to_owned()], before + 1), "{step} {f:?}");
                d.agree();
            }
        }
    }
}

/// Another program marks a mail as deleted and leaves it there, as many do.
/// It is out of sight, and it comes back when that is taken back.
#[test]
fn marked_as_deleted() {
    both(|t, own| {
        let d = with(t.clone(), SAM, Mode::Everything, own).full();
        let s = d.about("Invoice 2026-114");
        let (n, before) = (d.there(|b| b.about("Invoice 2026-114").unwrap()), d.store.last_arrival().unwrap());
        t.server.deleted(SAM, "INBOX", n, true);
        // (A server that doesn't count its changes says so after a while.)
        let look = || {
            if own {
                let db = rusqlite::Connection::open(index(&d)).unwrap();
                db.execute_batch("UPDATE folders SET compared=0; DELETE FROM meta WHERE key='others'").unwrap();
            }
            d.round().unwrap();
        };
        look();
        assert!(!d.is_in(Role::Inbox, s));
        t.server.deleted(SAM, "INBOX", n, false);
        look();
        d.agree();
        // The same for one that isn't in the inbox.
        let (s, n) = (d.about("Book cover, the long version"), d.there(|b| b.about("Book cover, the long version").unwrap()));
        let there = places(&d, "Book cover, the long version").remove(0);
        t.server.deleted(SAM, &there, n, true);
        look();
        assert!(d.store.conversation(s.thread).unwrap().iter().all(|l| l.id != (d.there(|b| (d.names)(b, n).0))));
        t.server.deleted(SAM, &there, n, false);
        look();
        d.agree();
        assert_eq!(d.store.last_arrival().unwrap(), before);
    });
}

/// Nobody gets in with another password, and the person hears why.
#[test]
fn a_password_that_changed() {
    let t = there(Able::FULL);
    let folder = tempfile::Builder::new().prefix("mailroom-").tempdir_in("/var/tmp").unwrap();
    let u = t.clone();
    let api = Imap::new(SAM, Box::new(move || Ok(Door { password: "old".into(), ..door(&u, SAM) })), out(&t, SAM), Box::new(|| Mode::ReadOnly), folder.path(), "a stand-in").unwrap();
    assert!(matches!(api.hello(), Err(Fault::SignIn)), "{:?}", api.hello());
}

/// The copy goes on where it stopped when the filling is interrupted, and a
/// round tells of new mail while most of the account is still unknown.
#[test]
fn new_mail_while_it_is_filled() {
    both(|t, own| {
        let d = with(t, SAM, Mode::Everything, own);
        d.round().unwrap();
        _ = d.fill(&Settings { months: 0, ..Settings::default() }, 2);
        d.there(|b| b.deliver(&Letter::from("Hanna", "hanna@boats.example").subject("Now").text("Now.").at(d.seconds() * 1000).labels(&["INBOX", "UNREAD"])));
        d.round().unwrap();
        assert!(d.is_in(Role::Inbox, d.about("Now")));
        assert!(d.fill(&Settings { months: 0, ..Settings::default() }, 2000));
        d.agree();
    });
}

/// What real servers are tried with too.
macro_rules! own {
    ($($name:ident)*) => { $( #[test] fn $name() { both(|t, own| own::$name(with(t, SAM, Mode::Everything, own))); } )* };
}

own! { in_two_places a_large_file_stays_there }

#[test]
fn a_search_finds_the_same_here_and_there() {
    both(|t, own| own::a_search_finds_the_same_here_and_there(with(t, SAM, Mode::ReadOnly, own), true));
}

#[test]
fn a_search_reaches_behind_the_copy() {
    both(|t, own| scenes::search::a_search_reaches_behind_the_copy(with(t, SAM, Mode::ReadOnly, own)));
}

/// (A server that has names for conversations knows best which are one.)
#[test]
fn two_conversations_are_one() {
    own::two_conversations_are_one(with(there(Able::BARE), SAM, Mode::Everything, true));
}

/// Someone who writes at one of these servers.
struct Writer {
    t: Arc<There>,
    d: Desk,
    own: Own,
    n: i64,
}

impl Writer {
    fn new(t: &Arc<There>, to: &str) -> Writer {
        let own_names = !t.server.can().names;
        let d = with(t.clone(), SAM, Mode::Everything, own_names).full();
        let own = Own::open(&d.folder.join("own")).unwrap();
        let n = own.new_draft(&d.store.key, &Writer::letter(to), d.seconds()).unwrap();
        Writer { t: t.clone(), d, own, n }
    }

    fn letter(to: &str) -> Draft {
        let text = |t: &str| Piece { html: format!("<p>{t}</p>"), text: t.into() };
        let bcc = vec![Address::new("", "archive@harbour.example")];
        Draft { from: Address::new("Sam Example", SAM), to: vec![Address::new("", to)], bcc, subject: "The mooring".into(), text: text("Pier 4."), ..Draft::default() }
    }

    fn it(&self) -> Kept {
        self.own.draft(self.n).unwrap().expect("the letter")
    }

    /// The draft as the server has it.
    fn there(&self) -> Named {
        let id = self.it().message();
        self.d.api.drafts().unwrap().into_iter().find(|t| t.message == id).expect("the draft")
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

    fn agree(&self) {
        self.d.round().unwrap();
        self.d.agree();
        self.d.lists();
    }

    /// Another program of ours has the account now, with the same index.
    fn another(mut self) -> Writer {
        self.d.api = Box::new(api(&self.t, SAM, Mode::Everything, &self.d.folder.join("copy")));
        self
    }
}

/// The answer is lost, and this server puts nothing in Sent. So nobody knows,
/// and it doesn't go again until the person says so.
#[test]
fn nobody_knows() {
    both(|t, _| {
        let w = Writer::new(&t, "mona@harbour.example");
        w.send(0);
        t.server.fault("DATA", standin::Fault::Lost);
        assert!(w.at(10).is_err());
        assert_eq!((w.sent(), w.state()), (1, Some(State::Going)));
        // (Also when a new program looks after it.)
        let w = w.another();
        for t in 1..20 {
            w.at(10 + t * 400).unwrap();
        }
        assert_eq!((w.sent(), w.state()), (1, Some(State::Unsure)));
        w.agree();
        assert_eq!(places(&w.d, "The mooring"), ["Drafts"]);
        // They looked, and send it again.
        w.send(9000);
        w.at(9010).unwrap();
        assert_eq!((w.sent(), w.state()), (2, None));
        assert_eq!(places(&w.d, "The mooring"), ["Sent"]);
        w.agree();
    });
}

/// The program ends while the mail is on its way out: just before the server
/// got it, and just after.
#[test]
fn the_program_dies() {
    for after in [false, true] {
        both(|t, own| {
            let mut w = Writer::new(&t, "mona@harbour.example");
            w.send(0);
            let way = out(&t, SAM);
            let dies = Out {
                hand: Box::new(move |from, to, raw| {
                    if after {
                        (way.hand)(from, to, raw).unwrap();
                    }
                    panic!("it ends here")
                }),
                copy: Box::new(|| SentCopy::Append),
            };
            let u = t.clone();
            let i = Imap::new(SAM, Box::new(move || Ok(door(&u, SAM))), dies, Box::new(|| Mode::Everything), &w.d.folder.join("copy"), "a stand-in").unwrap();
            w.d.api = Box::new(i);
            assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| w.at(10))).is_err());
            let w = w.another();
            assert_eq!((w.sent(), w.state()), (usize::from(after), Some(State::Going)), "{own}");
            assert_eq!(w.d.api.went(&w.there()).unwrap(), Went::Unsure);
            // (Whoever asks for it once more gets no second one.)
            assert_eq!(w.d.api.send_draft(&w.there().draft).unwrap(), Went::Unsure);
            for t in 1..20 {
                w.at(10 + t * 400).unwrap();
            }
            assert_eq!((w.sent(), w.state()), (usize::from(after), Some(State::Unsure)));
        });
    }
}

/// The index is made again while a mail is on its way. Then nobody knows how
/// far it came.
#[test]
fn an_index_that_forgot() {
    let t = there(Able::FULL);
    let mut w = Writer::new(&t, "mona@harbour.example");
    w.send(0);
    t.server.fault("DATA", standin::Fault::Away);
    assert!(w.at(10).is_err());
    assert_eq!(w.d.api.went(&w.there()).unwrap(), Went::No);
    let new = w.d.folder.join("new");
    std::fs::create_dir(&new).unwrap();
    w.d.api = Box::new(api(&t, SAM, Mode::Everything, &new));
    assert_eq!(w.d.api.went(&w.there()).unwrap(), Went::Unsure);
}

/// It went, and the draft can't be brought to Sent for a while.
#[test]
fn what_went_is_only_filed() {
    both(|t, _| {
        let w = Writer::new(&t, "mona@harbour.example");
        w.send(0);
        t.server.fault(if t.server.can().moves { "UID MOVE" } else { "UID COPY" }, standin::Fault::No("UNAVAILABLE".into()));
        assert!(w.at(10).is_err());
        assert_eq!((w.sent(), w.state(), w.it().why.as_str(), w.own.errands().unwrap().len()), (1, Some(State::Going), why::HANDED, 0));
        assert_eq!(places(&w.d, "The mooring"), ["Drafts"]);
        // (And nobody can have it sent again.)
        assert_eq!(w.d.api.send_draft(&w.there().draft).unwrap(), Went::Handed);
        assert_eq!(w.d.api.went(&w.there()).unwrap(), Went::Handed);
        let w = w.another();
        let there = w.there();
        w.at(400).unwrap();
        assert_eq!((w.sent(), w.state()), (1, None));
        assert_eq!(places(&w.d, "The mooring"), ["Sent"]);
        // Once more does no harm.
        w.d.api.file_sent(&there).unwrap();
        w.agree();
        assert_eq!((places(&w.d, "The mooring"), w.sent()), (vec!["Sent".to_owned()], 1));
    });
}

/// The writer sees who got it in secret, and nobody else does.
#[test]
fn who_gets_it_in_secret() {
    both(|t, _| {
        let w = Writer::new(&t, "eva@harbour.example");
        w.d.there(|b| b.deliver(&Letter::from("Someone", "someone@else.example")));
        t.world.lock().unwrap().boxes.insert("archive@harbour.example".into(), {
            let mut b = Mailbox::new("archive@harbour.example", Vec::new());
            standin::folders(&mut b);
            b
        });
        w.send(0);
        t.server.asked();
        w.at(10).unwrap();
        let mut to: Vec<String> = t.server.asked().into_iter().filter(|a| a.starts_with("RCPT")).collect();
        to.sort();
        assert_eq!(to, ["RCPT TO:<archive@harbour.example>", "RCPT TO:<eva@harbour.example>"]);
        let ours = w.d.there(|b| Mail::read(&b.raw(b.about("The mooring").unwrap()).unwrap(), false).head);
        assert_eq!(ours.bcc.iter().map(|a| a.email.as_str()).collect::<Vec<_>>(), ["archive@harbour.example"]);
        let all = t.world.lock().unwrap();
        let b = &all.boxes["archive@harbour.example"];
        let raw = String::from_utf8(b.raw(b.about("The mooring").unwrap()).unwrap()).unwrap();
        // (An ID can have these letters in it by chance.)
        assert!(!raw.to_lowercase().contains("\nbcc") && !raw.contains("archive@"), "{raw}");
    });
}

/// What a server says when it takes a mail not at all, or not now.
#[test]
fn what_is_refused_says_why() {
    let t = there(Able::FULL);
    let w = Writer::new(&t, "nobody@else.example");
    w.send(0);
    w.at(10).unwrap();
    let why = w.it().why;
    assert!(w.state() == Some(State::Refused) && why.contains("nobody@else.example") && why.contains("550 5.1.1 No such person"), "{why}");
    // (Then it went to nobody: also not to the others.)
    assert_eq!((w.sent(), places(&w.d, "The mooring")), (0, vec!["Drafts".to_owned()]));

    let w = Writer::new(&t, "mona@harbour.example");
    w.send(0);
    t.server.fault("DATA", standin::Fault::No("451 4.3.0 Come back later".into()));
    assert!(matches!(w.at(10), Err(sync::Failure::There(Fault::Wait(_)))));
    assert_eq!((w.sent(), w.state()), (0, Some(State::Waiting)));
    // Another password there than here.
    *t.password.lock().unwrap() = "old".into();
    assert!(matches!(w.at(100), Err(sync::Failure::There(Fault::SignIn))));
    assert_eq!((w.sent(), w.state()), (0, Some(State::Waiting)));
    *t.password.lock().unwrap() = PASSWORD.into();
    w.at(200).unwrap();
    assert_eq!((w.sent(), w.state()), (1, None));
}

/// Whoever puts the copy in Sent, there is one.
#[test]
fn one_copy_in_sent() {
    for (copy, keeps) in [(SentCopy::Append, false), (SentCopy::Detect, false), (SentCopy::Detect, true), (SentCopy::ServerKeeps, true), (SentCopy::Append, true)] {
        let t = sends(Able::FULL, copy, keeps);
        let w = Writer::new(&t, "mona@harbour.example");
        w.send(0);
        w.at(10).unwrap();
        assert_eq!((w.sent(), w.state()), (1, None), "{copy:?} {keeps}");
        w.agree();
        let all = |b: &mut Mailbox, folder: &str| b.messages.iter().filter(|m| m.1.places.contains(folder)).filter(|m| Mail::read(&b.raw(*m.0).unwrap(), false).head.subject == "The mooring").count();
        assert_eq!(w.d.there(|b| (all(b, "Sent"), all(b, "Drafts"))), (1, 0), "{copy:?} {keeps}");
        if copy == SentCopy::Detect && !keeps {
            // It has learned that nobody else does, and doesn't wait again.
            let n = w.own.new_draft(&w.d.store.key, &Writer::letter("eva@harbour.example"), w.d.seconds() + 20).unwrap();
            let w = Writer { n, ..w };
            w.send(20);
            let began = std::time::Instant::now();
            w.at(30).unwrap();
            assert!((w.sent(), w.state()) == (2, None) && began.elapsed() < std::time::Duration::from_secs(3));
        }
    }
}

/// An account that has no folder for it yet.
#[test]
fn no_drafts_and_no_sent() {
    both(|t, _| {
        t.world.lock().unwrap().boxes.values_mut().for_each(|b| {
            let gone: Vec<u64> = b.messages.iter().filter(|m| m.1.places.contains("Drafts") || m.1.places.contains("Sent")).map(|m| *m.0).collect();
            gone.into_iter().for_each(|n| _ = b.remove(n));
            b.places.retain(|p| !matches!(p.role, Role::Drafts | Role::Sent));
        });
        let w = Writer::new(&t, "mona@harbour.example");
        assert!(w.d.api.drafts().unwrap().is_empty());
        w.send(0);
        assert_eq!(places(&w.d, "The mooring"), ["Drafts"]);
        w.at(10).unwrap();
        assert_eq!((w.sent(), w.state(), places(&w.d, "The mooring")), (1, None, vec!["Sent".to_owned()]));
    });
}

/// All mails get other numbers between two versions of a draft, and just
/// before it goes.
#[test]
fn a_draft_with_another_number() {
    both(|t, _| {
        let w = Writer::new(&t, "mona@harbour.example");
        w.at(5).unwrap();
        t.server.renumber(SAM, "Drafts");
        let mut k = w.it();
        k.draft.text.text = "Pier 5.".into();
        assert!(w.own.save_draft(w.n, &k.account, &k.draft, w.d.seconds() + 6, false).unwrap());
        w.at(12).unwrap();
        assert_eq!(w.d.api.drafts().unwrap().iter().filter(|d| d.draft == w.there().draft).count(), 1);
        w.send(20);
        t.server.renumber(SAM, "Drafts");
        t.server.renumber(SAM, "Sent");
        w.at(30).unwrap();
        assert_eq!((w.sent(), w.state(), places(&w.d, "The mooring")), (1, None, vec!["Sent".to_owned()]));
    });
}

/// Its own address, by the name that the person writes with.
#[test]
fn an_address_to_write_from() {
    both(|t, own| {
        let d = with(t.clone(), SAM, Mode::Everything, own).full();
        let all = d.api.aliases().unwrap();
        assert_eq!(all.iter().map(|a| (a.who.name.as_str(), a.who.email.as_str(), a.usual)).collect::<Vec<_>>(), [("Sam Example", SAM, true)]);
    });
}

/// With changes off no draft is written and no mail leaves, and nobody even
/// connects to the server that sends.
#[test]
fn nothing_is_written_when_changes_are_off() {
    both(|t, own| {
        for mode in [Mode::ReadOnly, Mode::Only("Trial".into()), Mode::Later("Trial".into()), Mode::Label("Trial".into())] {
            let d = with(t.clone(), SAM, mode, own).full();
            let there = d.api.drafts().unwrap().into_iter().next().expect("a draft");
            let raw = b"From: sam@harbour.example\r\nTo: mona@harbour.example\r\nSubject: Hm\r\n\r\nHm.\r\n";
            t.server.asked();
            assert!(matches!(d.api.keep_draft(None, None, raw), Err(Fault::Guarded(_))));
            assert!(matches!(d.api.keep_draft(Some(&there.draft), None, raw), Err(Fault::Guarded(_))));
            assert!(matches!(d.api.drop_draft(&there.draft), Err(Fault::Guarded(_))));
            assert!(matches!(d.api.send_draft(&there.draft), Err(Fault::Guarded(_))));
            assert!(matches!(d.api.file_sent(&there), Err(Fault::Guarded(_))));
            let asked = t.server.asked();
            assert!(asked.iter().all(|a| !standin::is_change(a) && !a.starts_with("EHLO")), "{asked:?}");
        }
    });
}
