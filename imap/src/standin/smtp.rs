//! The other half of the stand-in: the server that takes mail to send. What
//! it takes comes in at whoever has an account here, and goes nowhere else.

use std::{
    collections::BTreeSet,
    io::{BufRead, BufReader, Write},
    net::TcpStream,
    sync::atomic::Ordering,
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use mailroom_engine::{clock, mail::Head, model::Role};

use super::{Fault, Inner, PASSWORD};

/// The largest mail that it takes.
pub const LARGEST: usize = 60 << 20;

pub(super) fn serve(inner: &Inner, s: &TcpStream) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(600)))?;
    s.set_nodelay(true)?;
    let mut from = BufReader::new(s);
    let say = |words: &str| (&*s).write_all(format!("{words}\r\n").as_bytes());
    say("220 A stand-in")?;
    let (mut who, mut sender, mut to) = (String::new(), String::new(), BTreeSet::new());
    loop {
        let mut line = String::new();
        if from.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let line = line.trim_end();
        let verb = line.split([' ', ':']).next().unwrap_or("").to_uppercase();
        inner.asked.lock().unwrap().push(if verb == "AUTH" { verb.clone() } else { line.to_owned() });
        let fault = {
            let mut f = inner.faults.lock().unwrap();
            f.iter().position(|(c, _)| !c.is_empty() && line.to_uppercase().starts_with(&c.to_uppercase())).map(|i| f.remove(i).1)
        };
        match &fault {
            Some(Fault::Away) => return Ok(()),
            // (Its code has to be one of SMTP's.)
            Some(Fault::No(words)) => {
                say(words)?;
                continue;
            }
            _ => {}
        }
        let address = || line.split_once('<').and_then(|a| a.1.split_once('>')).map(|a| a.0.to_lowercase()).unwrap_or_default();
        match verb.as_str() {
            "EHLO" => say(&format!("250-stand-in\r\n250-AUTH PLAIN\r\n250-8BITMIME\r\n250 SIZE {LARGEST}"))?,
            "AUTH" => {
                let said = STANDARD.decode(line.rsplit(' ').next().unwrap_or("")).unwrap_or_default();
                let said = String::from_utf8_lossy(&said).into_owned();
                let mut parts = said.split('\0').skip(1);
                let (user, password) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
                if password == PASSWORD && inner.world.lock().unwrap().boxes.contains_key(user) {
                    who = user.to_owned();
                    say("235 2.7.0 Hello")?;
                } else {
                    say("535 5.7.8 Not that one")?;
                }
            }
            "MAIL" if who.is_empty() => say("530 5.7.0 Who is it?")?,
            "MAIL" => {
                (sender, to) = (address(), BTreeSet::new());
                say("250 2.1.0 Go on")?;
            }
            "RCPT" if address().starts_with("nobody@") => say("550 5.1.1 No such person")?,
            "RCPT" => {
                to.insert(address());
                say("250 2.1.5 Go on")?;
            }
            "DATA" if to.is_empty() => say("503 5.5.1 To whom?")?,
            "DATA" => {
                say("354 Go on")?;
                let mut raw = Vec::new();
                loop {
                    let mut l = Vec::new();
                    if from.read_until(b'\n', &mut l)? == 0 {
                        return Ok(());
                    }
                    if l == b".\r\n" {
                        break;
                    }
                    raw.extend_from_slice(l.strip_prefix(b".").unwrap_or(&l));
                }
                taken(inner, &who, &sender, &to, &raw);
                if fault == Some(Fault::Lost) {
                    return Ok(());
                }
                say("250 2.0.0 Taken")?;
            }
            "RSET" | "NOOP" => say("250 2.0.0 Fine")?,
            "QUIT" => return say("221 2.0.0 Bye"),
            _ => say("502 5.5.1 What is that?")?,
        }
    }
}

fn taken(inner: &Inner, who: &str, sender: &str, to: &BTreeSet<String>, raw: &[u8]) {
    let mut w = inner.world.lock().unwrap();
    let at = clock::now().timestamp().as_millisecond();
    if let Some(b) = w.boxes.get_mut(who) {
        // The draft that it was, which the person still has.
        let id = Head::read(raw).message_id;
        let mut n = b.about_id(&id);
        if inner.keeps.load(Ordering::Relaxed) {
            let thread = n.map(|n| b.messages[&n].thread);
            n = Some(b.import(Role::Sent, thread, raw, at));
        }
        b.sent.push((n.unwrap_or(0), to.clone()));
    }
    w.arrives(raw, to.iter().filter(|t| *t != sender), at);
}
