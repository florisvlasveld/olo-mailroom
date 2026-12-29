//! What can be done with a conversation beside its labels: it comes back at
//! a moment, it becomes a task or an event, and something is decided about
//! who wrote it. Both windows that show mail have these.

use std::sync::Arc;

use mailroom_engine::{
    clock,
    mail::{Leave, Mail},
    model::{Address, Group, flag},
    queue::Verb,
    store::Store,
};
use mailroom_gmail::outside::Outside;
use olo_kit::{Cx, Menu, Pixels, Point, widgets::open_alert};

use crate::{
    acts::{self, About},
    apps, fastmail, filters, forms,
    hub::{Book, hub},
    invite, later,
    lay::Id,
    mail::Conv,
    outbox,
    reader::{self, Msg, Shows},
    sender,
    settings::Settings,
    words::{self, count, w},
};

/// The one conversation that a command is about.
#[derive(Debug, Clone)]
pub struct One {
    pub id: Id,
    /// The provider's ID.
    pub thread: String,
    pub subject: String,
    /// Who wrote it, when that wasn't only the person.
    pub who: Option<Address>,
    /// As much of its words as is known here, and when they were sent.
    pub words: String,
    pub sent: i64,
}

impl One {
    pub fn of(c: &Conv) -> One {
        let last = c.messages.iter().rev().find(|m| m.body.is_some()).or(c.messages.last());
        let words = last.map(|m| m.body.as_ref().map_or_else(|| m.line.first.clone(), |b| b.words.chars().take(6000).collect())).unwrap_or_default();
        One { id: c.id.clone(), thread: c.thread.clone(), subject: c.subject.clone(), who: reader::sender(c), words, sent: last.map_or(0, |m| m.line.at) }
    }

    fn title(&self) -> String {
        if self.subject.is_empty() { self.who.as_ref().map(|w| say!("Mail from {}", w.shown())).unwrap_or_default() } else { self.subject.clone() }
    }
}

/// When it can come back. The day that the mail names is first.
pub fn snooze_menu(one: Option<&One>) -> Menu {
    outbox::moments_menu(w("Snooze"), "snooze:@", named(one)).item(w("Another Time…"), "snooze").english("Another Time…").item(w("Times…"), "later-times").english("Times…")
}

/// The day that a mail names.
fn named(one: Option<&One>) -> Option<jiff::Zoned> {
    let now = clock::now();
    one.and_then(|o| outbox::named(&format!("{}\n{}", o.subject, o.words), &words::at(o.sent, &now), &now, &Settings::shared().times))
}

/// The panel that asks when it comes back.
pub fn snooze<V: Shows>(v: &mut V, press: Option<Point<Pixels>>, cx: &mut Cx<V>) -> bool {
    if !v.some() || !v.may_some() {
        return false;
    }
    let (named, doer) = (named(v.one().as_ref()), cx.doer());
    let says = |z: &jiff::Zoned, now: &jiff::Zoned| say!("It comes back {}.", words::ahead(z, now));
    later::open(w("Snooze"), named, press, says, move |at| _ = doer.run(move |v: &mut V, cx| v.does(&format!("snooze:@{at}"), cx)), cx);
    true
}

/// None: it is no command of these.
pub fn command<V: Shows>(v: &mut V, name: &str, rest: &str, cx: &mut Cx<V>) -> Option<bool> {
    Some(match name {
        "snooze" if rest.is_empty() => snooze(v, None, cx),
        "later-times" => {
            later::times();
            true
        }
        "toggle-mute" => {
            let muted = v.one().zip(v.reader_ref().conv.as_ref()).is_some_and(|(o, c)| o.id == c.id && c.muted);
            v.does(if muted { "unmute" } else { "mute" }, cx);
            true
        }
        "task" => task(v, cx),
        "event" => event(v),
        "sender" => {
            let Some(who) = v.one().and_then(|o| o.who).filter(|_| rest.is_empty()).or_else(|| (!rest.is_empty()).then(|| Address::new("", rest))) else { return Some(false) };
            sender::open(v, who, None, cx);
            true
        }
        "stop-waiting" => {
            let Some(o) = v.one() else { return Some(false) };
            let (account, thread) = (o.id.account.to_string(), o.thread);
            hub().choose(move |own| own.forget_time(&account, &thread, mailroom_engine::own::Wait::Answer));
            true
        }
        "unsubscribe" => leave(v, cx),
        "accept" | "block" | "unblock" => {
            let who = if rest.is_empty() { v.senders() } else { vec![rest.to_owned()] };
            decide(
                match name {
                    "accept" => About::Accept(None),
                    "block" => About::Block,
                    _ => About::Unblock,
                },
                &who,
                &v.book(),
            )
        }
        "block-there" | "unblock-there" => {
            let Some(who) = Some(rest.to_owned()).filter(|r| !r.is_empty()).or_else(|| v.senders().into_iter().next()) else { return Some(false) };
            filters::block_there(v, &who, name == "block-there", cx)
        }
        "filter" => filters::like_this(v, cx),
        // (`goes-to:GROUP:EMAIL`: they may write, and that is where.)
        "goes-to" => {
            let Some((group, who)) = rest.split_once(':') else { return Some(false) };
            let Some(group) = acts::kind_of(group) else { return Some(false) };
            decide(About::Accept(Some(group)), &[who.to_owned()], &v.book())
        }
        "clear" => decide(About::Clear, &if rest.is_empty() { v.senders() } else { vec![rest.to_owned()] }, &v.book()),
        // (The answer is a mail.)
        "invite" => match v.one().filter(|_| rest != "datebook") {
            Some(o) if fastmail::sends_none(&o.id.account, cx) => true,
            _ => invite::command(v, rest),
        },
        "invite-note" if v.one().is_some_and(|o| fastmail::sends_none(&o.id.account, cx)) => true,
        "invite-note" => {
            let to = v.reader_ref().conv.as_ref().and_then(|c| c.invite.clone()).filter(|i| i.asks && v.may()).and_then(|i| i.of.organizer());
            let Some(to) = to else { return Some(false) };
            let doer = cx.doer();
            forms::note(to.shown().to_owned(), move |answer, note| _ = doer.run(move |v: &mut V, cx| v.does(&format!("invite:{answer}:{note}"), cx)));
            true
        }
        _ => return None,
    })
}

fn decide(what: About, who: &[String], book: &Arc<Book>) -> bool {
    if who.is_empty() || book.read_only && matches!(what, About::Block | About::Clear) {
        return false;
    }
    acts::about(what, who, book);
    true
}

/// What the foot of the mail says about it.
pub fn note<V: Shows>(v: &mut V, said: String, cx: &mut Cx<V>) {
    reader::message(v, Msg::Note(said), cx);
}

fn task<V: Shows>(v: &mut V, cx: &mut Cx<V>) -> bool {
    let Some(one) = v.one() else { return false };
    if !apps::has("tickbox") {
        note(v, w("Tickbox isn’t on this computer.").into(), cx);
        return false;
    }
    let doer = cx.doer();
    forms::task(one.title(), reader::page_of(&one.id.account, &one.thread).unwrap_or_default(), move || _ = doer.run(|v: &mut V, cx| note(v, w("The task is in Tickbox.").into(), cx)));
    true
}

fn event<V: Shows>(v: &V) -> bool {
    let Some(one) = v.one().filter(|_| apps::has("datebook")) else { return false };
    let now = clock::now();
    let at = outbox::day_in(&format!("{}\n{}", one.subject, one.words), &words::at(one.sent, &now), &now);
    hub().read(move |desk| {
        let people = desk.store(&one.id.account).and_then(|s| people(s, one.id.thread)).unwrap_or_default();
        apps::event(apps::New { title: one.title(), at, account: one.id.account.to_string(), people });
    });
    true
}

/// Who the last mail of a conversation is between, beside the person.
/// Nobody, when a program wrote it.
fn people(s: &Store, thread: i64) -> Option<Vec<Address>> {
    let lines = s.conversation(thread).ok()?;
    let last = lines.iter().rev().find(|l| !l.is(flag::DRAFT))?;
    if !last.is(flag::MINE) && !matches!(last.group, Group::Priority | Group::People | Group::Invitations) {
        return None;
    }
    let mine = s.aliases().ok()?;
    let mut all: Vec<Address> = Vec::new();
    for a in [&last.from].into_iter().chain(&last.others.to).chain(&last.others.cc) {
        if !mine.iter().any(|m| m.who.email.eq_ignore_ascii_case(&a.email)) && !all.iter().any(|b| b.email.eq_ignore_ascii_case(&a.email)) {
            all.push(a.clone());
        }
    }
    Some(all)
}

// ---- Leaving a mailing list ----

/// Finds the way off the list, and says what it is before it is taken.
fn leave<V: Shows>(v: &mut V, cx: &mut Cx<V>) -> bool {
    let Some(one) = v.one() else { return false };
    let doer = cx.doer();
    hub().read(move |desk| {
        let way = desk.store(&one.id.account).and_then(|s| {
            let lines = s.conversation(one.id.thread).ok()?;
            lines.iter().rev().filter(|l| one.who.as_ref().is_some_and(|w| w.email == l.from.email)).find_map(|l| {
                let (raw, slim) = s.raw(l.n).ok()??;
                Mail::read(&raw, slim).leave
            })
        });
        doer.run(move |v: &mut V, cx| ask(v, one, way, cx));
    });
    true
}

fn ask<V: Shows>(v: &mut V, one: One, way: Option<Leave>, cx: &mut Cx<V>) {
    let Some(who) = one.who.clone() else { return };
    let only = !v.may();
    let name = who.shown().to_owned();
    match way {
        Some(Leave::Once(address)) if !only => {
            let doer = cx.doer();
            let said = say!("Mailroom asks “{}” to take you off this list. Nothing else is sent, and no page opens.", name);
            open_alert(cx, &w("Unsubscribe"), "info", &said, &[&w("Cancel"), &w("Unsubscribe")], move |n, _| {
                if *n != Some(1) {
                    return;
                }
                let (doer, address, who) = (doer.clone(), address.clone(), who.clone());
                let asks = move || {
                    let done = Outside::default().leave(&address);
                    if done {
                        let email = who.email.clone();
                        hub().choose(move |own| {
                            let mut c = own.choices()?.senders.get(&email).cloned().unwrap_or_default();
                            c.unsubscribed = Some(clock::seconds());
                            own.choose(&email, &c)
                        });
                    }
                    let email = who.email.clone();
                    hub().read(move |desk| {
                        let rest = desk.stores.iter().filter_map(|s| s.1.edits_from(&Verb::Done, &email).ok()).flatten().map(|e| e.messages.len()).sum();
                        doer.run(move |v: &mut V, cx| left(v, who, done, rest, cx));
                    });
                };
                if let Err(e) = std::thread::Builder::new().name("mailroom-leave".into()).spawn(asks) {
                    tracing::warn!("no thread to leave a list with: {e}");
                }
            });
        }
        Some(Leave::Page(address)) => {
            let host = address.split_once("://").map_or(address.as_str(), |p| p.1).split(['/', '?']).next().unwrap_or_default().to_owned();
            let said = say!("“{}” has a page of its own to unsubscribe on, at {}. You go on there.", name, host);
            open_alert(cx, &w("Unsubscribe"), "info", &said, &[&w("Cancel"), &w("Open Page")], move |n, _| {
                if *n == Some(1) {
                    crate::apps::open_page(&address);
                }
            });
        }
        Some(Leave::Mail(_)) if !only && fastmail::sends_none(&one.id.account, cx) => {}
        Some(Leave::Mail(link)) if !only => {
            crate::letter::link(&link);
            note(v, w("Send this mail to be taken off the list.").into(), cx);
        }
        Some(_) => note(v, w("Mailroom is read-only now, so it asks nothing.").into(), cx),
        None => note(v, say!("“{}” doesn’t say how to unsubscribe. Block keeps this mail away.", name), cx),
    }
}

/// It was asked. What is still in the inbox can go too.
fn left<V: Shows>(v: &mut V, who: Address, done: bool, rest: usize, cx: &mut Cx<V>) {
    let name = who.shown().to_owned();
    let doer = cx.doer();
    if !done {
        let said = say!("“{}” didn’t take the request. You can try again later, or block this sender: then its mail goes to Trash.", name);
        // (Escape takes the first button when none is called “Cancel”, and
        // that in English: Olo says it in the person's language.)
        open_alert(cx, &w("Still on the List"), "warning", &said, &[&w("Block"), "Cancel"], move |n, _| {
            if *n == Some(0) {
                let email = who.email.clone();
                doer.run(move |v: &mut V, cx| v.does(&format!("block:{email}"), cx));
            }
        });
        return;
    }
    note(v, say!("You’re off the list of “{}”. A last mail may still come.", name), cx);
    if rest > 0 && v.may() {
        let said = count(rest, "Your inbox has 1 mail of “{}”. Is it done too?", "Your inbox has {n} mails of “{}”. Are they done too?").replace("{}", &name);
        open_alert(cx, &w("Off the List"), "info", &said, &[&w("Keep"), &w("Done")], move |n, _| {
            if *n == Some(1) {
                let email = who.email.clone();
                doer.run(move |v: &mut V, cx| v.does(&format!("clear:{email}"), cx));
            }
        });
    }
}

/// Why a mail is in its group, in the words of the rules.
pub fn why(rule: i64, group: Group) -> &'static str {
    match rule {
        1 => "Goes to {} because you put this sender there.",
        2 if group == Group::People => "Goes to {} because you wrote to this address before.",
        3 => "Goes to {} because it is an invitation.",
        4 => "Goes to {} because Gmail counts it as promotions.",
        5 => "Goes to {} because Gmail counts it as updates.",
        6 => "Goes to {} because it is a mailing list.",
        8 => "Goes to {} because a program sent it.",
        _ => "Goes to {} because no other rule fits.",
    }
}
