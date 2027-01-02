//! Drafts, and sending them. A mail never changes at an IMAP server: one that
//! was written on is another mail there. So a draft goes by its `Message-ID`,
//! which stays the same.
//!
//! What sends a mail is another server than the one that has it, and that one
//! remembers nothing. So the index knows how far each sending came: that is
//! on the disk before the mail is handed over, and nothing goes a second time
//! unless it is certain that the first try didn't.

use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

use mailroom_engine::{
    clock,
    compose::{recipients, without},
    mail::Head,
    model::{Address, Role},
    provider::{Alias, Fault, How, Raw, There, Went},
};
use olo_mail::{SentCopy, smtp::MAYBE_SENT};

use crate::{
    Imap, guard,
    index::{Folder, In, Sending, Step},
    look::CHUNK,
    said,
    wire::Wire,
};

/// Hands a mail over: from whom, to whom, and its bytes. The words of a
/// refusal are Olo's ([`olo_mail::smtp::send`]).
pub type Hand = Box<dyn Fn(&str, &[String], &[u8]) -> Result<(), String> + Send + Sync>;

/// Who takes the mail that goes out.
pub struct Out {
    pub hand: Hand,
    /// Who puts a copy of it in Sent.
    pub copy: Box<dyn Fn() -> SentCopy + Send + Sync>,
}

/// So long a server has to put what it took in Sent, before we do that.
const PATIENCE: Duration = Duration::from_secs(5);
/// So many of the newest mails in Sent are looked at for one that went.
const NEWEST: usize = 100;
/// Says that nobody but us puts a copy in Sent.
const OURS: &str = "sent";

/// A draft as the server has it.
struct Draft {
    uid: u32,
    id: String,
    thread: String,
    /// What it goes by here.
    name: String,
}

/// (One that another program left without a `Message-ID` goes by the name
/// that it has here.)
fn draft(i: In) -> Draft {
    Draft { name: if i.message_id.is_empty() { format!("#{}", i.id) } else { i.message_id }, uid: i.uid, id: i.id, thread: i.thread }
}

/// What our own way out says when it can't look up the password.
pub(crate) const NO_KEYRING: &str = "this program finds no keyring";
pub(crate) const LOCKED: &str = "the keyring is locked";

/// Why a mail wasn't taken, for certain. Olo says it in words alone: the ones
/// that are known mean that the way there was closed, and all others are for
/// the person to read.
fn refused(words: String) -> Fault {
    match words.as_str() {
        NO_KEYRING => return Fault::NoKeyring,
        LOCKED => return Fault::Locked,
        _ => {}
    }
    // (A code is where a server's answer begins.)
    let begins = std::iter::once(0).chain(words.match_indices('(').map(|m| m.0 + 1));
    let code = begins.filter_map(|i| words.get(i..i + 3)).find(|w| w.bytes().all(|b| b.is_ascii_digit()) && matches!(w.as_bytes()[0], b'4' | b'5')).map(str::to_owned);
    let closed = ["couldn’t be reached", "couldn’t be found", "stopped answering", "closed the connection", "couldn’t write to the mail server"];
    match code {
        // (Not now: a server that asks for some patience.)
        Some(c) if c.starts_with('4') => Fault::Wait(None),
        _ if words.contains("sign-in for sending") => Fault::SignIn,
        Some(c) => Fault::Refused(c.parse().unwrap_or(500), words),
        None if closed.iter().any(|c| words.contains(c)) => Fault::Unreachable(words),
        None => Fault::Refused(400, words),
    }
}

impl Imap {
    /// The folder for this. (An index that is new knows none yet.)
    fn folder_for(&self, role: Role) -> Result<Option<String>, Fault> {
        if self.index.meta("epoch")?.is_none() {
            let _one = self.looking.lock().unwrap();
            self.pool.read(None, |w| self.begin(w))?;
        }
        self.of_role(role)
    }

    /// The same, made when there is none.
    pub(crate) fn place_for(&self, role: Role) -> Result<String, Fault> {
        if let Some(p) = self.folder_for(role)? {
            return Ok(p);
        }
        let name = match role {
            Role::Drafts => "Drafts",
            Role::Sent => "Sent",
            _ => "Archive",
        };
        use mailroom_engine::Provider as _;
        match self.make_place(name) {
            Ok(p) => Ok(p.id),
            // It is there, and wasn't on the list yet.
            Err(Fault::Refused(..)) => {
                self.places()?;
                self.of_role(role)?.ok_or(Fault::Unknown)
            }
            Err(f) => Err(f),
        }
    }

    /// The mails that are in a folder at this moment, the newest first: at
    /// least so many of them.
    fn within(&self, place: &str, most: usize) -> Result<(Folder, Vec<In>), Fault> {
        let _one = self.looking.lock().unwrap();
        self.pool.read(Some(place), |w| {
            let f = self.look_in(w, place)?;
            let new: Vec<u32> = self.index.below(f.n, u32::MAX, most)?.into_iter().filter(|u| !u.1).map(|u| u.0).collect();
            if !new.is_empty() {
                self.enter(w, &f, &[])?;
                new.chunks(CHUNK).try_for_each(|c| self.see(w, f.n, c, crate::index::Seen::Before))?;
            }
            Ok((f.clone(), self.index.within(f.n)?))
        })
    }

    fn read_drafts(&self, place: &str) -> Result<(Folder, Vec<Draft>), Fault> {
        let (f, all) = self.within(place, usize::MAX)?;
        Ok((f, all.into_iter().map(draft).collect()))
    }

    /// The new one is there before the old one goes.
    pub(crate) fn keep(&self, old: Option<&str>, raw: &[u8]) -> Result<There, Fault> {
        let mode = (self.modes)();
        let (to, head) = (recipients(raw), Head::read(raw));
        guard::may_write(&mode)?;
        let place = self.place_for(Role::Drafts)?;
        // (It has the time that is written in it: that of a mail that goes
        // later is when it goes.)
        let at = head.date.unwrap_or_else(|| clock::now().timestamp().as_second());
        let given = match self.pool.change(None, |w| w.append(&mode, &place, at, raw)) {
            // The folder went away since the last list.
            Err(Fault::Unknown) => {
                use mailroom_engine::Provider as _;
                self.places()?;
                return Err(Fault::Server(503));
            }
            other => other?,
        };
        let (f, all) = self.read_drafts(&place)?;
        // (Not every server says which number it got. The last one with this
        // name is it.)
        let by_number = given.filter(|g| g.0.max(1) == f.validity).and_then(|g| all.iter().find(|d| d.uid == g.1));
        let new = by_number.or_else(|| all.iter().find(|d| head.message_id.is_empty() || d.name == head.message_id)).ok_or(Fault::Server(503))?;
        let others: Vec<&Draft> = all.iter().filter(|d| d.uid != new.uid && (d.name == new.name || Some(d.name.as_str()) == old)).collect();
        // Nothing was sent of this one: that is known from here on.
        self.index.surely(|s| {
            others.iter().filter(|o| o.id != new.id).try_for_each(|o| s.sending(&o.id, None))?;
            s.sending(&new.id, Some(Sending::Kept))
        })?;
        self.drop_all(&place, &others.iter().map(|d| d.uid).collect::<Vec<_>>())?;
        let thread = self.index.known(&new.id)?.map_or(new.thread.clone(), |k| k.thread);
        Ok(There { draft: new.name.clone(), message: new.id.clone(), thread, to })
    }

    /// Takes these out of the drafts for good. (Without the way to take away
    /// these alone they stay, marked, and nobody sees them.)
    fn drop_all(&self, place: &str, uids: &[u32]) -> Result<(), Fault> {
        if uids.is_empty() {
            return Ok(());
        }
        let mode = (self.modes)();
        self.in_folder(place, &mode, |w, f| {
            for c in uids.chunks(CHUNK) {
                let (set, all) = (said::set(c), w.can("UIDPLUS"));
                w.uid(&mode, &format!("STORE {set} +FLAGS.SILENT (\\Deleted)"))?;
                if all {
                    w.uid(&mode, &format!("EXPUNGE {set}"))?;
                }
                self.index.write(|s: &mut Step| c.iter().try_for_each(|u| if all { s.away(f.n, *u) } else { s.change(f.n, *u, None, None, Some(true)) }))?;
            }
            Ok(())
        })
    }

    pub(crate) fn all_drafts(&self) -> Result<Vec<There>, Fault> {
        let Some(place) = self.folder_for(Role::Drafts)? else { return Ok(Vec::new()) };
        let mut had = BTreeSet::new();
        Ok(self.read_drafts(&place)?.1.into_iter().filter(|d| had.insert(d.name.clone())).map(|d| There { draft: d.name, message: d.id, thread: d.thread, to: BTreeSet::new() }).collect())
    }

    /// The draft with this name, and what `how` asks for of it.
    fn draft_of(&self, name: &str, how: How) -> Result<Option<(Draft, Vec<u8>)>, Fault> {
        let Some(place) = self.folder_for(Role::Drafts)? else { return Ok(None) };
        let (f, all) = self.read_drafts(&place)?;
        let Some(d) = all.into_iter().find(|d| d.name == name) else { return Ok(None) };
        let raw = self.pool.read(Some(&place), |w: &mut Wire| self.bring(w, &f, &[d.uid], how))?.remove(&d.uid);
        Ok(match raw {
            Some(Raw::Head(r) | Raw::Whole(r)) => Some((d, r)),
            _ => None,
        })
    }

    pub(crate) fn one_draft(&self, name: &str) -> Result<Option<There>, Fault> {
        Ok(self.draft_of(name, How::Head)?.map(|(d, head)| There { draft: d.name, message: d.id, thread: d.thread, to: recipients(&head) }))
    }

    pub(crate) fn drop_one(&self, name: &str) -> Result<(), Fault> {
        guard::may_write(&(self.modes)())?;
        let place = self.folder_for(Role::Drafts)?.ok_or(Fault::Unknown)?;
        let these: Vec<Draft> = self.read_drafts(&place)?.1.into_iter().filter(|d| d.name == name).collect();
        if these.is_empty() {
            return Err(Fault::Unknown);
        }
        self.drop_all(&place, &these.iter().map(|d| d.uid).collect::<Vec<_>>())?;
        self.index.write(|s| these.iter().try_for_each(|d| s.sending(&d.id, None)))
    }

    pub(crate) fn send(&self, name: &str) -> Result<Went, Fault> {
        let mode = (self.modes)();
        guard::may_write(&mode)?;
        let (d, raw) = self.draft_of(name, How::Whole)?.ok_or(Fault::Unknown)?;
        match self.index.sending(&d.id)? {
            Some(Sending::Begun) => return Ok(Went::Unsure),
            Some(Sending::Taken) => return Ok(Went::Handed),
            Some(Sending::Kept) | None => {}
        }
        let (from, to) = (Head::read(&raw).from.email, recipients(&raw));
        // Who got it in secret is for the writer alone.
        let bare = without(&raw, "bcc", "");
        guard::leaves(&mode, &bare, &to)?;
        self.index.surely(|s| s.sending(&d.id, Some(Sending::Begun)))?;
        let to: Vec<String> = to.into_iter().collect();
        match (self.out.hand)(&from, &to, &bare) {
            Ok(()) => {
                // (Who asked writes it down too. So it is known when this
                // can't be written.)
                if let Err(e) = self.index.surely(|s| s.sending(&d.id, Some(Sending::Taken))) {
                    tracing::warn!("a mail went, and the index can't say so: {e}");
                }
                Ok(Went::Handed)
            }
            // Nobody knows.
            Err(e) if e.starts_with(MAYBE_SENT) => Err(Fault::Unreachable(e)),
            Err(e) => {
                self.index.surely(|s| s.sending(&d.id, Some(Sending::Kept)))?;
                Err(refused(e))
            }
        }
    }

    /// A mail that went, by the name that its draft had.
    fn in_sent(&self, name: &str) -> Result<Option<(String, String)>, Fault> {
        let Some(place) = self.folder_for(Role::Sent)?.filter(|_| !name.starts_with('#')) else { return Ok(None) };
        Ok(self.within(&place, NEWEST)?.1.into_iter().find(|i| i.message_id == name).map(|i| (i.id, i.thread)))
    }

    pub(crate) fn became(&self, there: &There) -> Result<Went, Fault> {
        let step = self.index.sending(&there.message)?;
        if step == Some(Sending::Taken) {
            return Ok(Went::Handed);
        }
        let here = match self.folder_for(Role::Drafts)? {
            Some(p) => self.read_drafts(&p)?.1.iter().any(|d| d.id == there.message),
            None => false,
        };
        // The server put it there itself. Then it went, whatever became of
        // the answer.
        if let Some((message, thread)) = self.in_sent(&there.draft)? {
            if !here {
                return Ok(Went::Yes(message, thread));
            }
            self.index.surely(|s| s.sending(&there.message, Some(Sending::Taken)))?;
            return Ok(Went::Handed);
        }
        // (Of one that isn't in the index nobody knows how far it came.)
        Ok(if here && step == Some(Sending::Kept) { Went::No } else { Went::Unsure })
    }

    /// The draft has all that a copy in Sent needs, so it goes there itself,
    /// unless the server has put one there.
    pub(crate) fn file(&self, there: &There) -> Result<(String, String), Fault> {
        let mode = (self.modes)();
        guard::may_write(&mode)?;
        let sent = self.place_for(Role::Sent)?;
        let copy = (self.out.copy)();
        let alone = copy == SentCopy::Append || (copy == SentCopy::Detect && self.index.meta(OURS)?.is_some_and(|m| m == "ours"));
        let mut found = self.in_sent(&there.draft)?;
        let until = Instant::now() + PATIENCE;
        while found.is_none() && !alone && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(500));
            found = self.in_sent(&there.draft)?;
        }
        let drafts = self.folder_for(Role::Drafts)?.ok_or(Fault::Unknown)?;
        let these: Vec<Draft> = self.read_drafts(&drafts)?.1.into_iter().filter(|d| d.name == there.draft).collect();
        // (One that says that it puts them there does so sooner or later.)
        if found.is_none() && copy != SentCopy::ServerKeeps {
            if copy == SentCopy::Detect {
                self.index.write(|s| s.set_meta(OURS, "ours"))?;
            }
            let d = these.iter().find(|d| d.id == there.message).or(these.first()).ok_or(Fault::Unknown)?;
            let open = self.in_folder(&drafts, &mode, |w, f| {
                w.uid(&mode, &format!("STORE {} -FLAGS.SILENT (\\Draft)", d.uid))?;
                let (go, _) = self.not_there_yet(w, f, &[d.uid], &sent)?;
                if go.is_empty() { Ok(true) } else { Ok(!self.go(w, &mode, f, &go, &sent)?.is_empty()) }
            })?;
            // The server didn't say where it went: a look does.
            if open {
                self.look_again()?;
            }
            found = self.index.known(&d.id)?.map(|k| (d.id.clone(), k.thread));
        } else if found.is_some() && copy == SentCopy::Detect {
            self.index.write(|s| s.set_meta(OURS, ""))?;
        }
        let left: Vec<u32> = these.iter().filter(|d| found.as_ref().is_none_or(|f| f.0 != d.id)).map(|d| d.uid).collect();
        self.drop_all(&drafts, &left)?;
        self.index.write(|s| {
            these.iter().try_for_each(|d| s.sending(&d.id, None))?;
            s.sending(&there.message, None)
        })?;
        found.ok_or(Fault::Unknown)
    }

    /// Its own address, with the name that the last mail from it had.
    pub(crate) fn own_address(&self) -> Result<Vec<Alias>, Fault> {
        let mut name = String::new();
        if let Some(sent) = self.folder_for(Role::Sent)? {
            let (f, all) = self.within(&sent, NEWEST)?;
            let uids: Vec<u32> = all.iter().take(NEWEST).map(|i| i.uid).collect();
            if !uids.is_empty() {
                let raws = self.pool.read(Some(&sent), |w| self.bring(w, &f, &uids, How::Head))?;
                let from = |u: &u32| match raws.get(u) {
                    Some(Raw::Head(h)) => Some(Head::read(h).from),
                    _ => None,
                };
                name = uids.iter().filter_map(from).find(|a| a.email.eq_ignore_ascii_case(&self.address) && !a.name.is_empty()).map(|a| a.name).unwrap_or_default();
            }
        }
        Ok(vec![Alias { who: Address::new(&name, &self.address), reply_to: None, signature: String::new(), usual: true }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_refusal_means() {
        for (words, is) in [
            ("someone@else.example was refused (550 5.1.1 No such person)", Fault::Refused(550, String::new())),
            ("the message wasn’t taken (554 It looks like an advertisement)", Fault::Refused(554, String::new())),
            ("the message is 40.0 MB, and smtp.boat.example takes at most 25.0 MB", Fault::Refused(400, String::new())),
            ("smtp.boat.example can’t send to or from an address with letters outside ASCII (it has no SMTPUTF8)", Fault::Refused(400, String::new())),
            ("smtp.boat.example didn’t take the account’s sign-in for sending (535 5.7.8)", Fault::SignIn),
            (NO_KEYRING, Fault::NoKeyring),
            (LOCKED, Fault::Locked),
            ("421 Too many connections", Fault::Wait(None)),
            ("someone@else.example was refused (450 4.2.0 Greylisted, come back later)", Fault::Wait(None)),
            ("smtp.boat.example couldn’t be reached (timed out)", Fault::Unreachable(String::new())),
            ("the message is 450 KB, and smtp.boat.example takes at most 400 KB", Fault::Refused(400, String::new())),
            ("the mail server closed the connection", Fault::Unreachable(String::new())),
            ("the mail server stopped answering (timed out)", Fault::Unreachable(String::new())),
        ] {
            match (refused(words.into()), is) {
                (Fault::Refused(a, w), Fault::Refused(b, _)) => assert_eq!((a, w.as_str()), (b, words)),
                (Fault::Unreachable(_), Fault::Unreachable(_)) => {}
                (a, b) => assert_eq!(a, b, "{words}"),
            }
        }
    }
}
