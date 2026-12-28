//! The scenes about writing: what leaves, how often, and to whom.

use std::collections::BTreeSet;

use mailroom_engine::{
    Address, Fault, Own, Role,
    invite::{Answer, Invitation, Method},
    later,
    mail::{Body, Mail},
    model::flag,
    own::{Reply, Wait},
    post::{self, Along, Answers, Draft, From, Kept, LATE, Piece, QUIET, State, why},
    provider::There,
    queue::{Shown, Verb},
    standin::{Letter, Mailbox, hex},
    sync::Failure,
};

use super::Desk;

/// Someone who writes at this desk.
struct Writer {
    d: Desk,
    own: Own,
    n: i64,
}

fn piece(t: &str) -> Piece {
    Piece { html: format!("<p>{t}</p>"), text: t.into() }
}

fn draft(d: &Desk) -> Draft {
    Draft {
        from: Address::new("Sam Example", &d.store.me),
        to: vec![Address::new("Mona Visser", "mona@harbour.example")],
        cc: vec![Address::new("", "eva@harbour.example")],
        bcc: vec![Address::new("", "archive@harbour.example")],
        subject: "The colour of the hull".into(),
        text: piece("Blue it is."),
        sign: piece("Sam"),
        ..Draft::default()
    }
}

impl Writer {
    fn new(d: Desk, f: impl FnOnce(&mut Draft, &Desk)) -> Writer {
        let d = d.full();
        let own = Own::open(&d.folder.join("own")).unwrap();
        let mut w = draft(&d);
        f(&mut w, &d);
        let n = own.new_draft(&d.store.key, &w, d.seconds()).unwrap();
        let w = Writer { d, own, n };
        post::show(&w.own, &w.d.store, &w.it()).unwrap();
        w
    }

    fn it(&self) -> Kept {
        self.own.draft(self.n).unwrap().expect("the draft")
    }

    fn state(&self) -> Option<State> {
        self.own.draft(self.n).unwrap().map(|k| k.state)
    }

    /// A round so many seconds after the beginning.
    fn at(&self, after: i64) -> Result<post::Report, Failure> {
        post::round(&self.own, &self.d.store, &*self.d.api, self.d.seconds() + after, false, &|| false)
    }

    fn change(&self, after: i64, f: impl FnOnce(&mut Draft)) {
        let mut k = self.it();
        f(&mut k.draft);
        assert!(self.own.save_draft(self.n, &k.account, &k.draft, self.d.seconds() + after, false).unwrap());
        post::show(&self.own, &self.d.store, &self.it()).unwrap();
    }

    /// Presses Send. It goes ten seconds later.
    fn send(&self, after: i64) {
        assert!(self.own.post_draft(self.n, self.d.seconds() + after + 10, false, &self.it().draft.everyone()).unwrap());
    }

    fn sent(&self) -> Vec<(u64, BTreeSet<String>)> {
        self.d.there(|b| b.sent.clone())
    }

    fn drafts(&self) -> usize {
        self.d.there(|b| b.drafts.len())
    }

    /// The copy has what is there, once it has heard of it.
    fn agree(&self) {
        self.d.round().unwrap();
        self.d.agree();
        self.d.lists();
    }
}

fn people(all: &[&str]) -> BTreeSet<String> {
    all.iter().map(|a| (*a).to_owned()).collect()
}

pub fn a_mail_goes_once(d: Desk) {
    let w = Writer::new(d, |_, _| {});
    let before = w.drafts();
    // It is among the drafts here before the provider hears of it.
    let s = w.d.about("The colour of the hull");
    assert!(w.d.is_in(Role::Drafts, s) && w.d.store.conversation(s.thread).unwrap()[0].is(flag::DRAFT));
    assert_eq!(w.own.next_post(&w.d.store.key).unwrap(), Some(w.d.seconds() + QUIET));
    w.at(1).unwrap();
    assert_eq!(w.drafts(), before);
    w.at(QUIET).unwrap();
    assert_eq!((w.drafts(), w.own.next_post(&w.d.store.key).unwrap()), (before + 1, None));
    // It is the same conversation, for a window that shows it.
    assert_eq!(w.d.about("The colour of the hull").thread, s.thread);
    w.agree();
    // It is written on, and stays one draft.
    w.change(20, |d| d.text = piece("Blue it is, and a white line."));
    w.at(30).unwrap();
    assert_eq!(w.drafts(), before + 1);
    w.agree();
    // Send, and it can still be held.
    w.send(40);
    w.at(41).unwrap();
    assert_eq!((w.sent().len(), w.state()), (0, Some(State::Waiting)));
    assert!(!w.own.save_draft(w.n, &w.d.store.key, &w.it().draft, w.d.seconds() + 42, true).unwrap(), "nobody writes in what is on its way");
    assert!(w.own.hold_draft(w.n).unwrap() && !w.own.hold_draft(w.n).unwrap());
    w.at(60).unwrap();
    assert_eq!(w.sent().len(), 0);
    w.send(60);
    w.at(61).unwrap();
    assert_eq!(w.own.next_post(&w.d.store.key).unwrap(), Some(w.d.seconds() + 70));
    let r = w.at(70).unwrap();
    assert_eq!(r.sent.iter().map(|s| (s.n, s.subject.as_str())).collect::<Vec<_>>(), [(w.n, "The colour of the hull")]);
    let sent = w.sent();
    assert_eq!(sent.iter().map(|s| &s.1).collect::<Vec<_>>(), [&people(&["archive@harbour.example", "eva@harbour.example", "mona@harbour.example"])]);
    assert_eq!((w.state(), w.drafts(), w.own.next_post(&w.d.store.key).unwrap()), (None, before, None));
    // It is in Sent, where the draft was, and says when it went.
    // (At Gmail that is another conversation than it was at first.)
    let lines = w.d.store.conversation(w.d.about("The colour of the hull").thread).unwrap();
    assert!(lines.len() == 1 && lines[0].is(flag::MINE) && !lines[0].is(flag::DRAFT));
    w.agree();
    let m = Mail::read(&w.d.there(|b| b.raw(sent[0].0).unwrap()), false);
    if !w.d.there(|b| b.gmail) {
        assert_eq!(m.head.date, Some(w.d.seconds() + 70));
    }
    assert!(matches!(&m.body, Body::Html(h) if h.contains("white line") && h.contains("gmail_signature")));
    // And nothing more leaves.
    for t in [71, 200, 4000] {
        w.at(t).unwrap();
    }
    assert_eq!(w.sent().len(), 1);
}

/// Each stands on a line of its own in the mail. Those who get it are the same
/// here, in the draft at the provider, and when it goes.
pub fn many_people_get_one(d: Desk) {
    let a = |n: &str, e: &str| Address::new(n, e);
    let w = Writer::new(d, |m, _| {
        m.to = vec![a("Mona Visser", "mona@harbour.example"), a("Harbour, Office", "office@harbour.example"), a("", "karim@quay.example")];
        m.cc = vec![a("Joël", "joel@quay.example"), a("", "eva@harbour.example")];
        m.bcc = vec![a("", "archive@harbour.example"), a("", "lena@quay.example")];
    });
    let all = w.it().draft.everyone();
    w.send(0);
    w.at(10).unwrap();
    w.at(20).unwrap();
    assert_eq!((w.sent().iter().map(|s| s.1.clone()).collect::<Vec<_>>(), w.state()), (vec![all], None));
}

pub fn an_answer_stays_in_its_conversation(d: Desk) {
    let w = Writer::new(d, |a, d| {
        let s = d.about("Cover, second round");
        let last = d.store.conversation(s.thread).unwrap().pop().unwrap();
        let thread = d.there(|b| b.messages.keys().map(|n| (d.names)(b, *n)).find(|n| n.0 == last.id).unwrap().1);
        a.subject = "Re: Cover, second round".into();
        a.answers = Some(Answers { thread, message: last.id, id: last.message_id, references: vec!["older@first.example".into()], subject: last.subject });
    });
    let s = w.d.about("Cover, second round");
    let had = w.d.store.conversation(s.thread).unwrap().len();
    assert_eq!(had, 4, "the three that were there, and this one");
    w.at(QUIET).unwrap();
    w.agree();
    assert_eq!(w.d.store.conversation(s.thread).unwrap().len(), had);
    w.send(20);
    w.at(30).unwrap();
    w.agree();
    let lines = w.d.store.conversation(s.thread).unwrap();
    assert!(lines.len() == had && lines[had - 1].is(flag::MINE | flag::ANSWER));
    let m = Mail::read(&w.d.there(|b| b.raw(b.sent[0].0).unwrap()), false);
    assert_eq!((m.head.references.len(), m.head.references.last()), (2, Some(&m.head.in_reply_to)));
}

pub fn a_lost_answer_never_makes_a_second(d: Desk) {
    let w = Writer::new(d, |_, _| {});
    let before = w.drafts();
    // Of a new draft, and of a change to one.
    (w.d.lost)("keep");
    assert!(w.at(QUIET).is_err());
    assert_eq!(w.drafts(), before + 1);
    w.change(10, |d| d.text = piece("Green, then."));
    w.at(60).unwrap();
    assert_eq!(w.drafts(), before + 1);
    w.change(70, |d| d.text = piece("Or grey."));
    (w.d.lost)("keep");
    assert!(w.at(80).is_err());
    w.change(90, |d| d.text = piece("Grey."));
    w.at(200).unwrap();
    assert_eq!((w.drafts(), w.state()), (before + 1, Some(State::Writing)));
    w.agree();
    // Of the mail that was sent.
    w.send(210);
    w.at(211).unwrap();
    (w.d.lost)("send");
    assert!(w.at(220).is_err());
    assert_eq!((w.sent().len(), w.state()), (1, Some(State::Going)));
    // Held too late, and not sent again.
    assert!(!w.own.hold_draft(w.n).unwrap() && !w.own.post_draft(w.n, 0, false, &w.it().draft.everyone()).unwrap());
    let r = w.at(400).unwrap();
    assert_eq!((r.sent.len(), w.sent().len(), w.state()), (1, 1, None));
    w.agree();
}

pub fn what_never_left_is_sent_again(d: Desk) {
    let w = Writer::new(d, |_, _| {});
    w.send(0);
    w.at(1).unwrap();
    // The connection is gone: at the question before, and at the sending.
    (w.d.fault)(Fault::Unreachable("no way out".into()));
    assert!(w.at(10).is_err());
    assert_eq!(w.state(), Some(State::Waiting));
    // Another program of ours ended while it was sending. (All that is left
    // of that is what stands on the disk.)
    let s = w.d.store.places().unwrap();
    assert!(s.role(Role::Sent).is_some());
    (w.d.cut)();
    assert!(w.at(100).is_err());
    assert_eq!((w.state(), w.sent().len()), (Some(State::Going), 0));
    w.at(200).unwrap();
    assert_eq!((w.state(), w.sent().len()), (None, 1));
    w.agree();
}

pub fn when_nobody_knows_the_person_is_asked(d: Desk) {
    let w = Writer::new(d, |_, _| {});
    w.send(0);
    w.at(1).unwrap();
    (w.d.lost)("send");
    assert!(w.at(10).is_err());
    // It is gone from there without a trace.
    w.d.there(|b| {
        let n = b.sent[0].0;
        b.remove(n);
    });
    for t in 1..20 {
        let _ = w.at(10 + t * 400);
    }
    assert_eq!((w.state(), w.sent().len()), (Some(State::Unsure), 1));
    assert!(w.own.look_again(w.n).unwrap());
    w.at(9000).unwrap();
    assert_eq!((w.state(), w.sent().len()), (Some(State::Unsure), 1));
    // The person says it didn't go.
    w.send(9000);
    w.at(9001).unwrap();
    w.at(9010).unwrap();
    let _ = w.at(9100);
    assert_eq!(w.sent().len(), 2, "{:?}", w.state());
}

pub fn a_draft_that_was_changed_elsewhere(d: Desk) {
    let w = Writer::new(d, |_, _| {});
    w.at(QUIET).unwrap();
    let elsewhere = |text: &str| {
        w.d.there(|b| {
            let old = b.about("The colour of the hull").unwrap();
            let id = b.drafts.iter().find(|d| *d.1 == old).unwrap().0.clone();
            let raw = String::from_utf8(b.raw(old).unwrap()).unwrap().replace("Blue it is.", text);
            b.keep_draft(Some(&id), None, raw.as_bytes(), 1_799_845_600_000).unwrap();
        });
    };
    // (Something changes each time: the very same mail once more is no other
    // one everywhere.)
    let once_more = |b: &mut Mailbox| {
        let old = b.about("The colour of the hull").unwrap();
        let id = b.drafts.iter().find(|d| *d.1 == old).unwrap().0.clone();
        let raw = [&b.raw(old).unwrap()[..], b"\r\n"].concat();
        b.keep_draft(Some(&id), None, &raw, 1_799_845_600_000).unwrap();
    };
    // Written on here too: both stay, and the person says which.
    elsewhere("Red it is.");
    w.change(20, |d| d.text = piece("Yellow it is."));
    w.at(30).unwrap();
    assert_eq!(w.state(), Some(State::Elsewhere));
    // (Who writes on hasn't answered that yet.)
    let theirs = w.it().why;
    w.change(35, |d| d.text = piece("Yellow it is."));
    w.change(36, |d| d.text = piece("Yellow it is, then."));
    assert_eq!((w.state(), w.it().why == theirs), (Some(State::Elsewhere), true));
    let there = |w: &Writer| w.d.there(|b| String::from_utf8(b.raw(b.about("The colour of the hull").unwrap()).unwrap()).unwrap());
    assert!(there(&w).contains("Red it is."));
    assert!(w.own.keep_ours(w.n).unwrap());
    w.at(40).unwrap();
    assert!(there(&w).contains("Yellow it is, then.") && w.state() == Some(State::Writing));
    w.agree();
    // A mail that was changed since the window showed it doesn't go.
    w.send(50);
    w.at(51).unwrap();
    w.d.there(once_more);
    w.at(60).unwrap();
    assert_eq!((w.state(), w.sent().len()), (Some(State::Elsewhere), 0));
    assert!(w.own.keep_ours(w.n).unwrap());
    w.at(70).unwrap();
    w.agree();
    // Only there: then ours is of no use any more.
    w.d.there(once_more);
    w.agree();
    w.at(80).unwrap();
    assert_eq!(w.state(), None);
    w.agree();
}

pub fn it_goes_to_whom_the_window_showed(d: Desk) {
    let w = Writer::new(d, |_, _| {});
    assert!(w.own.post_draft(w.n, w.d.seconds() + 10, false, &people(&["mona@harbour.example", "eva@harbour.example"])).unwrap());
    w.at(1).unwrap();
    w.at(10).unwrap();
    assert_eq!((w.state(), w.it().why.as_str(), w.sent().len()), (Some(State::Refused), why::PEOPLE, 0));
    // To nobody at all.
    w.change(20, |d| (d.to, d.cc, d.bcc) = Default::default());
    w.send(20);
    w.at(21).unwrap();
    assert_eq!((w.state(), w.it().why.as_str(), w.sent().len()), (Some(State::Refused), why::NOBODY, 0));
}

pub fn send_later(d: Desk) {
    let w = Writer::new(d, |_, _| {});
    let later = |due: i64| assert!(w.own.post_draft(w.n, w.d.seconds() + due, true, &w.it().draft.everyone()).unwrap());
    later(60_000);
    w.at(1).unwrap();
    // Undo Send is about others.
    assert!(!w.own.hurry(None, w.d.seconds() + 5).unwrap());
    w.at(59_999).unwrap();
    assert_eq!((w.sent().len(), w.own.next_post(&w.d.store.key).unwrap()), (0, Some(w.d.seconds() + 60_000)));
    // The computer was off for too long: the person is asked.
    w.at(60_001 + LATE).unwrap();
    assert_eq!((w.sent().len(), w.state()), (0, Some(State::Late)));
    // And for a little while: it goes.
    later(70_000);
    w.at(69_000).unwrap();
    w.at(70_000 + LATE - 60).unwrap();
    assert_eq!((w.sent().len(), w.state()), (1, None));
    let m = Mail::read(&w.d.there(|b| b.raw(b.sent[0].0).unwrap()), false);
    // (Gmail writes that itself.)
    if !w.d.there(|b| b.gmail) {
        assert_eq!(m.head.date, Some(w.d.seconds() + 70_000 + LATE - 60), "it says when it went, and not when it should have");
    }
    w.agree();
}

pub fn send_later_goes_now(d: Desk) {
    let w = Writer::new(d, |_, _| {});
    assert!(w.own.post_draft(w.n, w.d.seconds() + 60_000, true, &w.it().draft.everyone()).unwrap());
    w.at(1).unwrap();
    assert!(w.own.hurry(Some(w.n), w.d.seconds() + 5).unwrap());
    w.at(5).unwrap();
    assert_eq!((w.sent().len(), w.state()), (1, None));
    w.agree();
}

/// What the program that ends asks, and what it leaves for another run.
pub fn the_program_ends(d: Desk) {
    let w = Writer::new(d, |_, _| {});
    let now = w.d.seconds();
    assert!(w.own.let_go(now).unwrap(), "it isn't at the provider yet");
    w.at(QUIET).unwrap();
    assert!(!w.own.let_go(now + QUIET).unwrap(), "it is there");
    let everyone = w.it().draft.everyone();
    assert!(w.own.post_draft(w.n, now + 60_000, true, &everyone).unwrap());
    w.at(QUIET + 1).unwrap();
    assert!(!w.own.let_go(now + 20).unwrap(), "it goes later");
    assert!(w.own.hold_draft(w.n).unwrap() && w.own.post_draft(w.n, now + 30, false, &everyone).unwrap());
    assert!(w.own.let_go(now + 21).unwrap());
    w.at(21).unwrap();
    assert_eq!((w.sent().len(), w.own.let_go(now + 22).unwrap()), (1, false), "nobody can hold it any more");
}

pub fn a_draft_is_thrown_away(d: Desk) {
    let w = Writer::new(d, |_, _| {});
    let before = w.drafts();
    w.at(QUIET).unwrap();
    assert!(w.own.throw_draft(w.n, w.d.seconds() + 20).unwrap());
    w.at(20).unwrap();
    assert_eq!(w.drafts(), before);
    w.agree();
    assert!(w.own.unthrow_draft(w.n).unwrap());
    post::show(&w.own, &w.d.store, &w.it()).unwrap();
    w.at(30).unwrap();
    assert_eq!(w.drafts(), before + 1);
    w.agree();
    assert!(w.own.throw_draft(w.n, w.d.seconds() + 40).unwrap());
    w.at(40).unwrap();
    w.at(40 + 25 * 3600).unwrap();
    assert_eq!((w.state(), w.drafts(), w.sent().len()), (None, before, 0));
    // Another From brings it to another account, and none stays behind.
    let w = Writer { n: w.own.new_draft(&w.d.store.key, &draft(&w.d), w.d.seconds()).unwrap(), ..w };
    w.at(QUIET).unwrap();
    assert_eq!(w.drafts(), before + 1);
    let old = w.it().message();
    assert!(w.own.save_draft(w.n, "other@example.org", &w.it().draft, w.d.seconds() + 60, false).unwrap());
    assert_ne!(w.it().message(), old);
    w.at(61).unwrap();
    assert_eq!(w.drafts(), before);
    w.agree();
}

pub fn files_go_along(d: Desk) {
    let w = Writer::new(d, |_, _| {});
    let file = w.d.folder.join("Plan.pdf");
    std::fs::write(&file, vec![7; 2 << 20]).unwrap();
    let picture = w.own.put_along(w.n, "Boat.png", "", "boat@mailroom", From::Bytes(b"\x89PNG boat")).unwrap();
    let plan = w.own.put_along(w.n, "Plan.pdf", "", "", From::File(&file)).unwrap();
    // (It is copied: what happens to the file now is of no interest.)
    std::fs::remove_file(&file).unwrap();
    w.change(1, |d| {
        d.text.html = "<p>Look: <img src=\"cid:boat@mailroom\"></p>".into();
        d.along = vec![picture, plan];
    });
    w.at(10).unwrap();
    w.agree();
    w.send(10);
    w.at(11).unwrap();
    w.at(20).unwrap();
    let m = Mail::read(&w.d.there(|b| b.raw(b.sent[0].0).unwrap()), false);
    assert_eq!((m.pictures.len(), m.files.iter().map(|f| (f.name.as_str(), f.kind.as_str(), f.size)).collect::<Vec<_>>()), (1, vec![("Plan.pdf", "application/pdf", 2 << 20)]));
    w.agree();
    assert!(!w.own.draft_folder(w.n).exists());
    // One that is gone, and one that is too large.
    let w = Writer { n: w.own.new_draft(&w.d.store.key, &draft(&w.d), w.d.seconds()).unwrap(), ..w };
    w.change(1, |d| d.along = vec![Along { name: "Gone.txt".into(), file: "nothing".into(), ..Along::default() }]);
    w.at(10).unwrap();
    assert_eq!((w.state(), w.it().why.as_str()), (Some(State::Refused), why::FILE));
    let large = w.own.put_along(w.n, "Film.mp4", "", "", From::Bytes(&vec![0; 40 << 20])).unwrap();
    w.change(20, |d| d.along = vec![large]);
    w.at(30).unwrap();
    assert_eq!(w.state(), Some(State::Writing), "it is safe here");
    w.send(30);
    w.at(31).unwrap();
    assert_eq!((w.state(), w.it().why.as_str(), w.sent().len()), (Some(State::Refused), why::SIZE, 1));
}

pub fn a_draft_of_another_program(d: Desk) {
    let w = Writer::new(d, |_, _| {});
    let line = w.d.store.conversation(w.d.about("Poster for the fair").thread).unwrap().pop().unwrap();
    assert!(line.is(flag::DRAFT));
    let there: There = w.d.api.drafts().unwrap().into_iter().find(|t| t.message == line.id).unwrap();
    let n = w.own.take_up(&w.d.store.key, &Draft { subject: line.subject.clone(), ..draft(&w.d) }, &there, w.d.seconds()).unwrap();
    let w = Writer { n, ..w };
    // Nothing happens until someone writes in it.
    let before = w.drafts();
    w.at(10).unwrap();
    assert_eq!(w.it().message(), line.id);
    w.change(20, |d| d.text = piece("A better idea."));
    assert_eq!(w.d.store.conversation(w.d.about("Poster for the fair").thread).unwrap().len(), 1);
    w.at(30).unwrap();
    assert_eq!(w.drafts(), before + 1, "(the one that every writer here begins with came too)");
    w.agree();
    let s: Shown = w.d.about("Poster for the fair");
    assert!(w.d.is_in(Role::Drafts, s));
}

/// The window knows only the message of such a draft, until it is written in.
pub fn a_draft_known_by_its_message(d: Desk) {
    let w = Writer::new(d, |_, _| {});
    let begun = |w: Writer| {
        let line = w.d.store.conversation(w.d.about("Poster for the fair").thread).unwrap().pop().unwrap();
        let thread = w.d.store.thread_id(line.thread).unwrap().unwrap();
        let there = There { message: line.id.clone(), thread, ..There::default() };
        let n = w.own.take_up(&w.d.store.key, &Draft { subject: line.subject.clone(), ..draft(&w.d) }, &there, w.d.seconds()).unwrap();
        Writer { n, ..w }
    };
    let w = begun(w);
    w.at(5).unwrap();
    let before = w.drafts();
    w.change(10, |d| d.text = piece("A better idea."));
    w.at(20).unwrap();
    assert_eq!((w.drafts(), w.state()), (before, Some(State::Writing)));
    w.agree();
    w.own.forget_draft(w.n).unwrap();
    // The other program was quicker: both stay.
    let w = begun(w);
    w.d.there(|b| {
        let old = b.about("Poster for the fair").unwrap();
        let id = b.drafts.iter().find(|d| *d.1 == old).unwrap().0.clone();
        let raw = [&b.raw(old).unwrap()[..], b"\r\n"].concat();
        b.keep_draft(Some(&id), None, &raw, 1_799_845_600_000).unwrap();
    });
    w.change(30, |d| d.text = piece("The best idea."));
    w.at(40).unwrap();
    assert_eq!((w.drafts(), w.state()), (before + 1, Some(State::Writing)));
    w.agree();
}

/// A draft gets another name when it is kept there, and the copy can hear of
/// that before our own file does. It is still that draft, and never one that
/// another program wrote.
pub fn a_draft_with_two_names(d: Desk) {
    let w = Writer::new(d, |_, _| {});
    w.at(QUIET).unwrap();
    let names = |w: &Writer| -> Vec<String> {
        let lines = w.d.store.conversation(w.d.about("The colour of the hull").thread).unwrap();
        lines.into_iter().filter(|l| l.is(flag::DRAFT)).map(|l| l.id).collect()
    };
    let whose = |w: &Writer, also: &[&str]| {
        let names = names(w);
        let all: Vec<&str> = names.iter().map(String::as_str).chain(also.iter().copied()).collect();
        post::ours(&w.own.drafts().unwrap(), &w.it().thread(), &all)
    };
    // Each knows it by the same name, and another one is somebody else's.
    assert_eq!(names(&w), [w.it().message()]);
    assert_eq!(whose(&w, &["another"]), Some(vec![Some(0), None]));
    // It is on its way, and is kept there once more. The answer is lost.
    w.change(10, |d| d.text = piece("Green, then."));
    w.send(11);
    (w.d.lost)("keep");
    assert!(w.at(12).is_err());
    w.d.round().unwrap();
    // (Where a mail can't change, the new one is there before the old one
    // goes.)
    assert!(names(&w).iter().any(|n| *n != w.it().message()), "{:?}", names(&w));
    assert!(whose(&w, &[]).unwrap().iter().all(|o| *o == Some(0)) && w.state() == Some(State::Waiting));
    // Then both say the same again.
    w.at(200).unwrap();
    assert_eq!((w.sent().len(), w.state()), (1, None));
    w.agree();
}

/// Our own file and the copy were read at different moments.
pub fn a_draft_that_was_renamed_between(d: Desk) {
    let w = Writer::new(d, |_, _| {});
    w.at(QUIET).unwrap();
    let (all, thread, was) = (w.own.drafts().unwrap(), w.it().thread(), w.it().message());
    w.change(10, |d| d.text = piece("Green, then."));
    w.at(20).unwrap();
    let is = w.it().message();
    assert_ne!(was, is);
    assert_eq!(post::ours(&all, &thread, &[&is]), None);
    // (A mail that answers nothing got another conversation with it.)
    let (all_now, thread_now) = (w.own.drafts().unwrap(), w.it().thread());
    assert_eq!(post::ours(&all_now, &thread_now, &[&was]), None);
    assert_eq!(post::ours(&all_now, &thread_now, &[&is]), Some(vec![Some(0)]));
    // In another conversation it is of no account.
    assert_eq!(post::ours(&all, "another", &[&is]), Some(vec![None]));
}

/// Another From leaves what the other program wrote where it is.
pub fn a_new_from_leaves_the_draft_of_another_program(d: Desk) {
    let w = Writer::new(d, |_, _| {});
    w.at(QUIET).unwrap();
    let before = w.drafts();
    w.d.there(|b| {
        let old = b.about("The colour of the hull").unwrap();
        let id = b.drafts.iter().find(|d| *d.1 == old).unwrap().0.clone();
        let raw = String::from_utf8(b.raw(old).unwrap()).unwrap().replace("Blue it is.", "Red it is.");
        b.keep_draft(Some(&id), None, raw.as_bytes(), 1_799_845_600_000).unwrap();
    });
    w.change(20, |d| d.text = piece("Yellow it is."));
    w.at(30).unwrap();
    assert_eq!(w.state(), Some(State::Elsewhere));
    assert!(w.own.save_draft(w.n, "other@example.org", &w.it().draft, w.d.seconds() + 31, false).unwrap());
    w.at(32).unwrap();
    assert_eq!((w.drafts(), w.state(), w.it().why), (before, Some(State::Writing), String::new()));
}

/// Who asked for it hears of a mail that nobody answered.
pub fn nobody_answers(d: Desk) {
    let w = Writer::new(d, |d, _| d.remind = 4);
    let address = w.d.store.key.clone();
    let now = w.d.seconds();
    w.send(0);
    w.at(10).unwrap();
    let t = w.own.times(&address).unwrap().pop().expect("it waits for an answer");
    let s = w.d.about("The colour of the hull");
    assert_eq!((t.days, t.wait, t.back, t.thread.as_str()), (4, Wait::Answer, false, w.d.store.thread_id(s.thread).unwrap().unwrap().as_str()));
    assert_eq!(w.own.next(&address).unwrap(), Some(t.at));
    let round = |at: i64| later::round(&w.own, &w.d.store, at).unwrap();
    // Somebody is away, which is no answer.
    let come = |who: (&str, &str), auto: bool, at: i64| {
        let inbox = w.d.store.places().unwrap().role(Role::Inbox).unwrap().1.id.clone();
        let (thread, id) = w.d.there(|b| {
            let n = b.about("The colour of the hull").unwrap();
            (b.messages[&n].thread, Mail::read(&b.raw(n).unwrap(), false).head.message_id)
        });
        let l = Letter::from(who.0, who.1).subject("Re: The colour of the hull").text("Hm.\n").at(at * 1000).thread(thread).header("References", &format!("<{id}>")).labels(&[&inbox, "UNREAD"]);
        w.d.there(|b| b.deliver(&if auto { l.clone().header("Auto-Submitted", "auto-replied") } else { l.clone() }));
        w.d.round().unwrap();
    };
    come(("Mona Visser", "mona@harbour.example"), true, now + 60);
    assert!(!round(t.at - 1) && !w.own.choices().unwrap().times[0].back);
    // The person clears that, and at the time their own mail comes back.
    w.d.act(&Verb::Done, Shown { upto: i64::MAX, ..s });
    assert!(!w.d.is_in(Role::Inbox, s) && round(t.at));
    w.d.store.choose(std::sync::Arc::new(w.own.choices().unwrap())).unwrap();
    assert!(w.d.is_in(Role::Inbox, s));
    let first = w.d.store.entries(w.d.place(Role::Inbox)).unwrap()[0];
    assert_eq!((first.thread, first.at), (s.thread, t.at * 1000));
    assert_eq!(w.own.take_untold().unwrap().len(), 1);
    w.agree();
    // Now there is one, and nobody says any more that there isn't.
    come(("Eva Lind", "eva@harbour.example"), false, t.at + 60);
    assert!(round(t.at + 61) && w.own.times(&address).unwrap().is_empty());
}

/// An answer to an invitation is a mail through the same outbox, with a
/// part that the organizer's calendar reads.
pub fn an_invitation_is_answered(d: Desk) {
    let sam = Address::new("Sam Example", "sam@harbour.example");
    let read = |d: &Desk| {
        let s = d.about("Plan the spring fair");
        let l = d.store.conversation(s.thread).unwrap();
        assert!(l[0].is(flag::INVITE));
        let (raw, slim) = d.store.raw(l[0].n).unwrap().unwrap();
        Invitation::read(&Mail::read(&raw, slim).calendar.unwrap()).unwrap()
    };
    let w = Writer::new(d, |w, d| {
        let i = read(d);
        assert!(i.asks(&super::now()));
        assert_eq!(i.invited(std::slice::from_ref(&sam)), Some((sam.clone(), Answer::NotYet)));
        *w = i.draft(&sam, Answer::Yes, "I bring the posters.", None, &super::now()).unwrap();
    });
    w.at(QUIET).unwrap();
    w.agree();
    w.send(5);
    w.at(15).unwrap();
    let sent = w.sent();
    assert_eq!(sent.iter().map(|s| &s.1).collect::<Vec<_>>(), [&people(&["joost@fair.example"])]);
    let m = Mail::read(&w.d.there(|b| b.raw(sent[0].0).unwrap()), false);
    assert_eq!(m.head.subject, "Accepted: Plan the spring fair");
    assert!(m.files.is_empty() && m.first().starts_with("I bring the posters. Sam Example is coming: Plan the spring fair Thursday 14 January 2027, 15:00 to 16:00"), "{}", m.first());
    let back = Invitation::read(&m.calendar.unwrap()).unwrap();
    assert_eq!((back.method, back.event.uid.as_str(), back.answer()), (Method::Answers, "fair-2027@example.com", Some((sam.clone(), Answer::Yes))));
    // The person's calendar hears of it once it went, one program at a time.
    let t = w.own.next_said().unwrap().unwrap();
    let (n, said, tries) = w.own.take_said(t, t + 120).unwrap().unwrap();
    assert_eq!((said.me.as_str(), said.uid.as_str(), said.answer, said.note.as_str(), tries), ("sam@harbour.example", "fair-2027@example.com", Answer::Yes, "I bring the posters.", 0));
    assert_eq!((w.own.take_said(t + 119, t + 300).unwrap(), w.own.next_said().unwrap()), (None, Some(t + 120)));
    w.own.say_later(n, t + 500).unwrap();
    assert_eq!(w.own.take_said(t + 500, t + 600).unwrap().map(|t| (t.0, t.2)), Some((n, 1)));
    // Another answer to the same takes its place.
    w.own.say(&mailroom_engine::invite::Said { answer: Answer::No, ..said }, t + 501).unwrap();
    w.own.forget_said(n).unwrap();
    let (n, said, tries) = w.own.take_said(t + 501, t + 600).unwrap().unwrap();
    assert_eq!((said.answer, tries), (Answer::No, 0));
    w.own.forget_said(n).unwrap();
    assert_eq!(w.own.next_said().unwrap(), None);
    // What was said is kept, and can be taken back.
    let (me, uid, begins) = ("sam@harbour.example", back.event.uid.as_str(), back.begins());
    assert_eq!(said.begins, begins);
    let reply = |begins| w.own.choices().unwrap().reply(me, uid, begins);
    w.own.set_reply(me, uid, begins, Some(Answer::Yes), 1).unwrap();
    assert_eq!(reply(begins), Some((Reply { answer: Answer::Yes, heard: None }, true)));
    // (That is about this time, and not about another day of it.)
    assert_eq!(reply(begins + 7 * 86400), None);
    // The calendar says of the last answer whether it took it.
    w.own.heard(&said, false).unwrap();
    assert_eq!(reply(begins).unwrap().0.heard, None);
    w.own.heard(&mailroom_engine::invite::Said { answer: Answer::Yes, ..said }, true).unwrap();
    assert_eq!(reply(begins).unwrap().0.heard, Some(true));
    w.own.set_reply(me, uid, begins, None, 2).unwrap();
    assert!(w.own.choices().unwrap().replies.is_empty());
    w.agree();
}
