//! Who writes for the first time. Being new is worked out once, when the
//! first mail of someone comes in; whether such mail is held is only a view
//! of that. A mail that someone is waiting for is never from a stranger.

use rusqlite::params;

use crate::{
    model::{Role, flag},
    provider::{Fault, Provider},
    store::{Line, Store},
    sync::Failure,
};

/// The provider is asked about so many in one round. (After a long absence
/// there can be more, and those are let through.)
const MOST: usize = 40;

/// Where everyone can get an address: two people there have nothing to do
/// with each other.
const PUBLIC: &[&str] = &[
    "gmail.com",
    "googlemail.com",
    "outlook.com",
    "hotmail.com",
    "live.com",
    "msn.com",
    "yahoo.com",
    "ymail.com",
    "rocketmail.com",
    "icloud.com",
    "me.com",
    "mac.com",
    "aol.com",
    "gmx.com",
    "gmx.de",
    "gmx.net",
    "gmx.at",
    "gmx.ch",
    "web.de",
    "t-online.de",
    "freenet.de",
    "posteo.de",
    "mailbox.org",
    "proton.me",
    "protonmail.com",
    "pm.me",
    "tutanota.com",
    "tuta.com",
    "fastmail.com",
    "hey.com",
    "zoho.com",
    "mail.com",
    "mail.ru",
    "yandex.com",
    "yandex.ru",
    "qq.com",
    "163.com",
    "126.com",
    "naver.com",
    "orange.fr",
    "wanadoo.fr",
    "free.fr",
    "laposte.net",
    "sfr.fr",
    "libero.it",
    "virgilio.it",
    "ziggo.nl",
    "kpnmail.nl",
    "kpnplanet.nl",
    "planet.nl",
    "xs4all.nl",
    "hetnet.nl",
    "home.nl",
    "upcmail.nl",
    "casema.nl",
    "chello.nl",
    "quicknet.nl",
    "telfort.nl",
    "tele2.nl",
    "zonnet.nl",
    "solcon.nl",
    "telenet.be",
    "skynet.be",
    "proximus.be",
    "comcast.net",
    "verizon.net",
    "att.net",
    "sbcglobal.net",
    "cox.net",
    "btinternet.com",
    "sky.com",
    "virginmedia.com",
    "bluewin.ch",
    "telia.com",
    "seznam.cz",
    "wp.pl",
    "o2.pl",
    "onet.pl",
];

/// Whether an address is of a service that gives them to everyone. (Yahoo
/// and Hotmail have one in most countries.)
pub fn is_public(domain: &str) -> bool {
    PUBLIC.contains(&domain) || ["yahoo.", "hotmail.", "live.", "outlook.", "gmx."].iter().any(|d| domain.strip_prefix(d).is_some_and(|rest| rest.len() <= 6))
}

/// A mail with a code or a link that the person asked for a moment ago: to
/// sign in, for a new password, to say that an address is theirs.
pub fn is_awaited(subject: &str, text: &str) -> bool {
    let read = |s: &str| s.chars().take(1500).collect::<String>().to_lowercase().replace('’', "'");
    let (subject, text) = (read(subject), read(text));
    let has = |s: &str, words: &[&str]| words.iter().any(|w| s.contains(w));
    const SAID: &[&str] = &[
        "verification code",
        "security code",
        "login code",
        "log-in code",
        "sign-in code",
        "one-time",
        "one time code",
        "one time password",
        "passcode",
        "access code",
        "confirmation code",
        "authentication code",
        "activation code",
        "verificatiecode",
        "beveiligingscode",
        "inlogcode",
        "bevestigingscode",
        "toegangscode",
        "eenmalige",
        "bestätigungscode",
        "sicherheitscode",
        "anmeldecode",
        "einmal",
        "code de vérification",
        "code de sécurité",
        "código de verificación",
        "your code",
        "je code",
        "uw code",
    ];
    // (A code stands alone, or in two halves: 4 to 8 letters and digits with
    // three digits at least. A year isn't one.)
    let code = |s: &str| {
        s.split(|c: char| !c.is_alphanumeric() && c != '-')
            .filter(|w| w.is_ascii())
            .map(|w| w.replace('-', ""))
            .any(|w| (4..=8).contains(&w.len()) && w.bytes().filter(u8::is_ascii_digit).count() >= 3 && !(w.len() == 4 && (w.starts_with("19") || w.starts_with("20"))))
    };
    if (has(&subject, SAID) || has(&text, SAID)) && (code(&subject) || code(&text)) {
        return true;
    }
    const ASKED: &[&str] = &[
        "verify your email",
        "verify your e-mail",
        "confirm your email",
        "confirm your e-mail",
        "confirm your address",
        "reset your password",
        "password reset",
        "sign-in link",
        "sign in link",
        "login link",
        "magic link",
        "activate your account",
        "bevestig je e-mail",
        "bevestig uw e-mail",
        "bevestig je account",
        "wachtwoord opnieuw",
        "wachtwoord herstellen",
        "nieuw wachtwoord",
        "activeer je account",
        "activeer uw account",
        "e-mail-adresse bestätigen",
        "passwort zurücksetzen",
    ];
    has(&subject, ASKED)
}

/// Those of the messages that just came whose sender never wrote before and
/// isn't expected. Said by their addresses.
pub(crate) fn among(store: &Store, api: &dyn Provider, came: &[String]) -> Result<Vec<String>, Failure> {
    let choices = store.choices();
    let places = store.places()?;
    let (inbox, spam) = (places.role(Role::Inbox).map(|p| p.0), places.role(Role::Spam).map(|p| p.0).unwrap_or(0));
    let me = crate::model::Address::new("", &store.address);
    let mine: Vec<String> = store.aliases()?.into_iter().map(|a| a.who.email).chain([me.email.clone()]).collect();
    // (With all mail here there is nobody else to ask.)
    let all_here = store.complete_since()? == Some(0);
    let mut new: Vec<Line> = Vec::new();
    for id in came {
        let line = store.message(id)?.map(|n| store.line(n)).transpose()?.flatten();
        new.extend(line.filter(|l| !l.is(flag::MINE | flag::DRAFT)));
    }
    let mut out: Vec<String> = Vec::new();
    let mut asked = 0;
    // The oldest first: who is let through by one mail is known at the next.
    new.sort_by_key(|l| (l.at, l.n));
    let mut seen: Vec<&str> = Vec::new();
    for l in &new {
        let e = l.from.email.as_str();
        if e.is_empty() || seen.contains(&e) || !inbox.is_some_and(|i| store.is_placed(l.n, i).unwrap_or(false)) {
            continue;
        }
        seen.push(e);
        let shares = l.from.domain() == me.domain() && !is_public(me.domain());
        if shares || mine.iter().any(|m| m == e) || choices.senders.get(e).is_some_and(|c| c.is_let_in() || c.is_blocked()) || store.is_met(e, came, spam)? {
            continue;
        }
        // (Who is still new writes again.)
        if store.is_stranger(e)? {
            out.push(e.to_owned());
            continue;
        }
        let text = store.raw(l.n)?.map(|(raw, slim)| crate::mail::Mail::read(&raw, slim).words()).unwrap_or_else(|| l.first.clone());
        if is_awaited(&l.subject, &text) {
            continue;
        }
        // An answer to the person, or someone who was brought in by one they
        // know.
        let mut all = store.conversation(l.thread)?;
        if all.len() == 1
            && l.is(flag::ANSWER)
            && !all_here
            && let Some(id) = store.thread_id(l.thread)?
        {
            match api.conversation(&id) {
                Ok(got) => store.keep(&got)?,
                Err(Fault::Unknown) => {}
                Err(f) => return Err(f.into()),
            }
            all = store.conversation(l.thread)?;
        }
        if all.iter().any(|m| m.is(flag::MINE) || (m.from.email != e && !came.contains(&m.id) && !store.is_stranger(&m.from.email).unwrap_or(false))) {
            continue;
        }
        if !all_here {
            asked += 1;
            if asked > MOST {
                break;
            }
            let first = new.iter().filter(|m| m.from.email == e).map(|m| m.at).min().unwrap_or(l.at);
            match api.met(e, first / 1000) {
                Ok(true) | Err(Fault::Refused(..) | Fault::Unknown | Fault::Guarded(_)) => continue,
                Ok(false) => {}
                Err(f) => return Err(f.into()),
            }
        }
        out.push(e.to_owned());
    }
    Ok(out)
}

impl Store {
    pub(crate) fn is_placed(&self, message: i64, place: i64) -> crate::store::Result<bool> {
        Ok(self.db.lock().unwrap().prepare_cached("SELECT EXISTS(SELECT 1 FROM placed WHERE message=?1 AND place=?2)")?.query_row([message, place], |r| r.get(0))?)
    }

    pub fn is_stranger(&self, email: &str) -> crate::store::Result<bool> {
        Ok(self.db.lock().unwrap().prepare_cached("SELECT EXISTS(SELECT 1 FROM strangers WHERE email=?1)")?.query_row([email], |r| r.get(0))?)
    }

    /// The person wrote to them, or there is other mail of theirs here than
    /// what just came, and it isn't spam.
    fn is_met(&self, email: &str, came: &[String], spam: i64) -> crate::store::Result<bool> {
        let db = self.db.lock().unwrap();
        if db.prepare_cached("SELECT EXISTS(SELECT 1 FROM people WHERE email=?1 AND wrote>0)")?.query_row([email], |r| r.get(0))? {
            return Ok(true);
        }
        if db.prepare_cached("SELECT EXISTS(SELECT 1 FROM strangers WHERE email=?1)")?.query_row([email], |r| r.get(0))? {
            return Ok(false);
        }
        let mut s = db.prepare_cached("SELECT id FROM messages m WHERE from_email=?1 AND NOT EXISTS(SELECT 1 FROM placed WHERE message=m.n AND place=?2) LIMIT 500")?;
        for id in s.query_map(params![email, spam], |r| r.get::<_, String>(0))? {
            if !came.contains(&id?) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_someone_waits_for() {
        for (subject, text) in [
            ("482913 is your verification code", ""),
            ("Sign in to Ledger", "Your one-time code is 48-29-13. It works for ten minutes."),
            ("Je inlogcode", "Gebruik 7731 om in te loggen."),
            ("Verify your email address", "Click the button below."),
            ("Bevestig je e-mailadres", ""),
        ] {
            assert!(is_awaited(subject, text), "{subject}");
        }
        for (subject, text) in [
            ("Ten more signups by Friday", "We looked at your site. Reply YES in 2027 for a free audit."),
            ("Mooring for the season", "I have a place free from April. It is number 482913 on the map."),
            ("Our code of conduct", "Twelve pages, since 1998."),
        ] {
            assert!(!is_awaited(subject, text), "{subject}");
        }
        assert!(is_public("gmail.com") && is_public("yahoo.co.uk") && is_public("live.nl") && !is_public("harbour.example") && !is_public("live.performances.example"));
    }
}
