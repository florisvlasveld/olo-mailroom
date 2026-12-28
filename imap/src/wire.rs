//! One connection to an IMAP server: made safe as Olo makes its own, signed
//! in, and used for one command at a time. Every command passes the guard as
//! its last step before it leaves.

use std::{
    collections::BTreeSet,
    io::{self, BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpStream, ToSocketAddrs},
    sync::Arc,
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use mailroom_engine::{guard::Mode, provider::Fault};
use rustls::{
    DigitallySignedStruct, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime},
};

use crate::{
    guard,
    said::{How, Item, Piece, Said, counted, uncounted},
};

/// So long for a connection, for an answer, and for one to a search, which a
/// server may read every mail for.
const CONNECT: Duration = Duration::from_secs(15);
pub const ANSWER: Duration = Duration::from_secs(60);
pub const SEARCH: Duration = Duration::from_secs(180);
/// The most bytes in one line, and in one counted text. More is no mail.
const LINE: usize = 16 << 20;
const TEXT: usize = 100 << 20;

/// What signs an account in. It prints without its password, so that no
/// message can hold that.
#[derive(Clone)]
pub struct Door {
    pub host: String,
    pub port: u16,
    /// The one certificate that the person trusted for this server.
    pub pinned: Option<String>,
    /// Without TLS: only to this computer.
    pub plain: bool,
    pub user: String,
    pub password: String,
}

impl std::fmt::Debug for Door {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{} (sign-in)", self.host, self.port)
    }
}

enum Stream {
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
    Plain(TcpStream),
}

impl Stream {
    fn socket(&self) -> &TcpStream {
        match self {
            Stream::Tls(s) => &s.sock,
            Stream::Plain(s) => s,
        }
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Stream::Tls(s) => s.read(buf),
            Stream::Plain(s) => s.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Stream::Tls(s) => s.write(buf),
            Stream::Plain(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Stream::Tls(s) => s.flush(),
            Stream::Plain(s) => s.flush(),
        }
    }
}

/// The system's certificates decide, or the one that the person trusted in
/// Olo's own settings. (Olo's verifier does the same, and is its own.)
#[derive(Debug)]
struct Trust {
    system: rustls_platform_verifier::Verifier,
    pinned: Option<String>,
}

impl ServerCertVerifier for Trust {
    fn verify_server_cert(&self, cert: &CertificateDer<'_>, between: &[CertificateDer<'_>], name: &ServerName<'_>, ocsp: &[u8], now: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        if self.pinned.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(&olo_mail::cert::fingerprint(cert.as_ref()))) {
            return Ok(ServerCertVerified::assertion());
        }
        self.system.verify_server_cert(cert, between, name, ocsp, now)
    }
    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.system.verify_tls12_signature(message, cert, dss)
    }
    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.system.verify_tls13_signature(message, cert, dss)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.system.supported_verify_schemes()
    }
}

/// What a command is made of.
pub enum Part<'a> {
    Words(&'a str),
    /// Any text, written as the server can read it.
    Text(&'a str),
    /// A whole mail.
    Bytes(&'a [u8]),
}

/// The folder that is open.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Open {
    pub folder: String,
    pub to_read: bool,
    pub validity: u32,
    pub next: u32,
    pub mails: u32,
    /// The number of its last change. None: it doesn't count them.
    pub change: Option<u64>,
}

/// All that a server said until a command was done.
#[derive(Debug, Default)]
pub struct Answer {
    pub data: Vec<Vec<Item>>,
    /// The codes in brackets, those along the way too.
    pub codes: Vec<Vec<Item>>,
}

impl Answer {
    pub fn code(&self, name: &str) -> Option<&[Item]> {
        self.codes.iter().find(|c| c.first().is_some_and(|w| w.is(name))).map(|c| &c[1..])
    }

    /// What it said of mails, by their number: `* 12 FETCH (…)`.
    pub fn fetched(&self) -> impl Iterator<Item = Fetched<'_>> {
        self.data.iter().filter(|d| d.get(1).is_some_and(|w| w.is("FETCH"))).filter_map(|d| Some(Fetched(d.get(2)?.list())))
    }

    /// The rest of the lines that begin with this word.
    pub fn lines<'a>(&'a self, word: &'a str) -> impl Iterator<Item = &'a [Item]> {
        self.data.iter().filter(move |d| d.first().is_some_and(|w| w.is(word))).map(|d| &d[1..])
    }
}

/// Names and values, in turn.
#[derive(Clone, Copy)]
pub struct Fetched<'a>(&'a [Item]);

impl<'a> Fetched<'a> {
    pub fn get(&self, name: &str) -> Option<&'a Item> {
        self.0.as_chunks::<2>().0.iter().find(|p| p[0].is(name)).map(|p| &p[1])
    }

    /// The one part of its text that was asked for, whatever it is called.
    pub fn body(&self) -> Option<&'a [u8]> {
        self.0.as_chunks::<2>().0.iter().find(|p| p[0].word().is_some_and(|w| w.get(..5).is_some_and(|b| b.eq_ignore_ascii_case("BODY[")))).and_then(|p| p[1].bytes())
    }

    pub fn uid(&self) -> Option<u32> {
        self.get("UID")?.number()
    }

    pub fn flags(&self) -> Option<Vec<&'a str>> {
        self.get("FLAGS").map(|f| f.list().iter().filter_map(Item::word).collect())
    }
}

pub struct Wire {
    stream: BufReader<Stream>,
    can: BTreeSet<String>,
    pub open: Option<Open>,
    /// What a level of folders is written with, for the guard.
    pub between: String,
    /// The folder that was just seen to have no mail in it, for the guard.
    /// The next command forgets it.
    bare: Option<String>,
    n: u32,
    pub used: Instant,
    /// An answer was cut off: what comes next can't be told apart.
    pub broken: bool,
    fast: bool,
}

fn lost(e: impl std::fmt::Display) -> Fault {
    Fault::Unreachable(e.to_string())
}

fn reach(host: &str, port: u16, plain: bool) -> Result<TcpStream, Fault> {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let all: Vec<SocketAddr> = (bare, port).to_socket_addrs().map_err(lost)?.collect();
    if plain && (!olo_mail::loopback(host) || !all.iter().all(|a| a.ip().is_loopback())) {
        return Err(Fault::Guarded("a connection without TLS goes only to this computer"));
    }
    let mut last = lost("no such server");
    for a in &all {
        match TcpStream::connect_timeout(a, CONNECT) {
            Ok(s) => return Ok(s),
            Err(e) => last = lost(e),
        }
    }
    Err(last)
}

fn safe(host: &str, pinned: Option<&str>, socket: TcpStream) -> Result<Stream, Fault> {
    let provider = Arc::new(olo_pqc::tls::provider());
    let system = rustls_platform_verifier::Verifier::new(provider.clone()).map_err(lost)?;
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(lost)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Trust { system, pinned: pinned.map(str::to_owned) }))
        .with_no_client_auth();
    let bare = host.trim_start_matches('[').trim_end_matches(']').to_owned();
    let client = rustls::ClientConnection::new(Arc::new(config), ServerName::try_from(bare).map_err(lost)?).map_err(lost)?;
    let mut s = rustls::StreamOwned::new(client, socket);
    // (Its certificate is looked at here, before a word is sent.)
    while s.conn.is_handshaking() {
        s.conn.complete_io(&mut s.sock).map_err(lost)?;
    }
    Ok(Stream::Tls(Box::new(s)))
}

/// `"…"`, where that can be written so.
fn quoted(s: &str) -> Option<String> {
    let fits = s.len() < 1000 && s.bytes().all(|b| (0x20..0x7f).contains(&b));
    fits.then(|| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")))
}

/// What a refusal means.
fn fault(how: How, code: &[Item], words: &str) -> Fault {
    let code = code.first().and_then(Item::word).unwrap_or("").to_ascii_uppercase();
    match code.as_str() {
        "UNAVAILABLE" | "SERVERBUG" | "CONTACTADMIN" => Fault::Server(503),
        "INUSE" | "LIMIT" => Fault::Wait(None),
        "NONEXISTENT" | "TRYCREATE" => Fault::Unknown,
        "AUTHENTICATIONFAILED" | "AUTHORIZATIONFAILED" | "EXPIRED" => Fault::SignIn,
        "ALREADYEXISTS" => Fault::Refused(409, words.to_owned()),
        _ if how == How::Bad => Fault::Refused(400, words.to_owned()),
        _ if how == How::Bye => lost(if words.is_empty() { "the server hung up" } else { words }),
        _ => Fault::Refused(403, words.to_owned()),
    }
}

impl Wire {
    pub fn open(door: &Door) -> Result<Wire, Fault> {
        let socket = reach(&door.host, door.port, door.plain)?;
        socket.set_read_timeout(Some(ANSWER)).map_err(lost)?;
        socket.set_write_timeout(Some(ANSWER)).map_err(lost)?;
        _ = socket.set_nodelay(true);
        let stream = if door.plain { Stream::Plain(socket) } else { safe(&door.host, door.pinned.as_deref(), socket)? };
        let mut w =
            Wire { stream: BufReader::with_capacity(1 << 16, stream), can: BTreeSet::new(), open: None, between: "/".into(), bare: None, n: 0, used: Instant::now(), broken: false, fast: false };
        let Said::Status { tag: None, how, code, words } = w.said()? else { return Err(lost("that isn't an IMAP server")) };
        match how {
            How::Ok | How::Already => {}
            other => return Err(fault(other, &code, &words)),
        }
        w.learn(&code);
        if w.can.is_empty() {
            w.abilities()?;
        }
        if how != How::Already {
            w.sign_in(door)?;
            // (Most say more once it is known who asks.)
            w.abilities()?;
        }
        if w.can("ID") {
            // (Some servers open no folder for a program that didn't say who
            // it is.)
            _ = w.ask(&Mode::ReadOnly, &[Part::Words("ID (\"name\" \"Mailroom\")")], None, ANSWER);
        }
        // (Folders are named in UTF-8 only by servers that say so.)
        if w.can("ENABLE") && w.can("QRESYNC") {
            let said = w.ask(&Mode::ReadOnly, &[Part::Words("ENABLE QRESYNC")], None, ANSWER)?;
            w.fast = said.lines("ENABLED").flatten().any(|i| i.is("QRESYNC"));
        }
        Ok(w)
    }

    pub fn can(&self, what: &str) -> bool {
        self.can.contains(what)
    }

    /// It has lasting names for mails, in the form of RFC 8474 or the one that
    /// is to come after it.
    pub fn names(&self) -> bool {
        self.can("OBJECTID") || self.can("OBJECTID+")
    }

    /// It tells what changed in a folder since a number, and what is gone.
    pub fn resyncs(&self) -> bool {
        self.fast
    }

    fn learn(&mut self, said: &[Item]) {
        if said.first().is_some_and(|w| w.is("CAPABILITY")) {
            self.can = said[1..].iter().filter_map(Item::word).map(str::to_ascii_uppercase).collect();
        }
    }

    fn abilities(&mut self) -> Result<(), Fault> {
        let said = self.ask(&Mode::ReadOnly, &[Part::Words("CAPABILITY")], None, ANSWER)?;
        for d in &said.data {
            self.learn(d);
        }
        Ok(())
    }

    fn sign_in(&mut self, door: &Door) -> Result<(), Fault> {
        // (Whatever a server calls it: this refusal is about the sign-in,
        // unless it says that it can't look now.)
        let no = |f| match f {
            Fault::Refused(..) | Fault::Unknown => Fault::SignIn,
            other => other,
        };
        if self.can("AUTH=PLAIN") {
            let said = STANDARD.encode(format!("\0{}\0{}", door.user, door.password));
            if self.can("SASL-IR") {
                self.ask(&Mode::ReadOnly, &[Part::Words(&format!("AUTHENTICATE PLAIN {said}"))], None, ANSWER).map_err(no)?;
                return Ok(());
            }
            let tag = self.tag();
            self.send(format!("{tag} AUTHENTICATE PLAIN\r\n").as_bytes())?;
            match self.said()? {
                Said::Go => {}
                Said::Status { how, code, words, .. } => return Err(no(fault(how, &code, &words))),
                Said::Data(_) => return Err(self.odd()),
            }
            self.send(format!("{said}\r\n").as_bytes())?;
            return self.until(&tag).map(|_| ()).map_err(no);
        }
        if self.can("LOGINDISABLED") {
            tracing::warn!("{} takes no password over this connection", door.host);
            return Err(Fault::SignIn);
        }
        self.ask(&Mode::ReadOnly, &[Part::Words("LOGIN"), Part::Text(&door.user), Part::Text(&door.password)], None, ANSWER).map_err(no)?;
        Ok(())
    }

    fn tag(&mut self) -> String {
        self.n += 1;
        format!("m{}", self.n)
    }

    fn odd(&mut self) -> Fault {
        self.broken = true;
        lost("an answer that can't be read")
    }

    fn send(&mut self, bytes: &[u8]) -> Result<(), Fault> {
        let s = self.stream.get_mut();
        s.write_all(bytes).and_then(|()| s.flush()).map_err(|e| {
            self.broken = true;
            lost(e)
        })
    }

    /// One command, and all that is said until it is done. `folder`: the one
    /// that it names, for the guard.
    pub fn ask(&mut self, mode: &Mode, parts: &[Part], folder: Option<&str>, patience: Duration) -> Result<Answer, Fault> {
        let whole: Vec<String> = parts
            .iter()
            .map(|p| match p {
                Part::Words(w) => (*w).to_owned(),
                Part::Text(t) => quoted(t).unwrap_or_else(|| "{}".into()),
                Part::Bytes(_) => "{}".into(),
            })
            .collect();
        // (No space behind a bracket that opens or before one that closes.)
        let close = |a: &str, b: &str| a.ends_with('(') || b.starts_with(')');
        let mut line = String::new();
        for w in &whole {
            if !line.is_empty() && !close(&line, w) {
                line.push(' ');
            }
            line.push_str(w);
        }
        if line.contains(['\r', '\n']) {
            return Err(Fault::Guarded("a command of more than one line"));
        }
        let at = self.open.as_ref().map(|o| guard::At { folder: &o.folder, between: &self.between });
        guard::check(mode, &line, folder, at, self.bare.take().as_deref())?;
        self.used = Instant::now();
        _ = self.stream.get_ref().socket().set_read_timeout(Some(patience));
        let tag = self.tag();
        let mut out = tag.clone().into_bytes();
        let mut last = "";
        for (p, written) in parts.iter().zip(&whole) {
            if !close(last, written) {
                out.push(b' ');
            }
            last = written;
            let counted = match p {
                Part::Text(t) if quoted(t).is_none() => Some(t.as_bytes()),
                Part::Bytes(b) => Some(*b),
                _ => None,
            };
            match counted {
                Some(t) => {
                    // A text that has to be counted: the server first says
                    // that it may come.
                    out.extend_from_slice(format!("{{{}}}\r\n", t.len()).as_bytes());
                    self.send(&out)?;
                    loop {
                        match self.said()? {
                            Said::Go => break,
                            Said::Status { tag: Some(_), how, code, words } => return Err(fault(how, &code, &words)),
                            Said::Status { how: How::Bye, code, words, .. } => return Err(fault(How::Bye, &code, &words)),
                            _ => {}
                        }
                    }
                    out = t.to_vec();
                }
                None => out.extend_from_slice(written.as_bytes()),
            }
        }
        out.extend_from_slice(b"\r\n");
        self.send(&out)?;
        let said = self.until(&tag);
        self.used = Instant::now();
        said
    }

    fn until(&mut self, tag: &str) -> Result<Answer, Fault> {
        let mut out = Answer::default();
        loop {
            match self.said()? {
                Said::Data(d) => out.data.push(d),
                Said::Status { tag: Some(t), how, code, words } if t == tag => {
                    self.learn(&code);
                    if how != How::Ok {
                        return Err(fault(how, &code, &words));
                    }
                    out.codes.push(code);
                    return Ok(out);
                }
                Said::Status { tag: Some(_), .. } => return Err(self.odd()),
                Said::Status { how: How::Bye, code, words, .. } => {
                    self.broken = true;
                    // (A reason to wait is one here too.)
                    return Err(match fault(How::Bye, &code, &words) {
                        Fault::Refused(..) | Fault::Unknown => lost(words),
                        other => other,
                    });
                }
                Said::Status { code, .. } => out.codes.push(code),
                Said::Go => self.send(b"\r\n")?,
            }
        }
    }

    /// The next line, with the texts that belong in it.
    fn said(&mut self) -> Result<Said, Fault> {
        let mut pieces = Vec::new();
        let mut sum = 0;
        loop {
            let mut line = Vec::new();
            let n = (&mut self.stream).take(LINE as u64).read_until(b'\n', &mut line).map_err(|e| {
                self.broken = true;
                lost(e)
            })?;
            if n == 0 {
                self.broken = true;
                return Err(lost("the server hung up"));
            }
            sum += n;
            if line.pop() != Some(b'\n') || sum > LINE {
                return Err(self.odd());
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            let Some(count) = counted(&line) else {
                pieces.push(Piece::Line(line));
                break;
            };
            if count > TEXT {
                return Err(self.odd());
            }
            pieces.push(Piece::Line(uncounted(&line).to_vec()));
            let mut text = Vec::new();
            let n = (&mut self.stream).take(count as u64).read_to_end(&mut text).map_err(|e| {
                self.broken = true;
                lost(e)
            })?;
            if n != count {
                self.broken = true;
                return Err(lost("the server hung up"));
            }
            pieces.push(Piece::Counted(text));
        }
        match Said::read(pieces) {
            Some(s) => Ok(s),
            None => Err(self.odd()),
        }
    }

    /// Opens a folder: only to be read, unless something changes in it.
    pub fn enter(&mut self, mode: &Mode, folder: &str, to_read: bool) -> Result<Open, Fault> {
        self.enter_since(mode, folder, to_read, None).map(|a| a.0)
    }

    /// The same, and what happened since an earlier look: its validity, the
    /// number of the last change then, and the mails that were known.
    pub fn enter_since(&mut self, mode: &Mode, folder: &str, to_read: bool, since: Option<(u32, u64, &str)>) -> Result<(Open, Answer), Fault> {
        let raw = olo_mail::utf7::encode(folder);
        let verb = if to_read { "EXAMINE" } else { "SELECT" };
        // (Whatever becomes of it, the one that was open isn't any more.)
        let mut open = Open { folder: folder.to_owned(), to_read, ..Open::default() };
        let since = since.map(|(v, c, known)| if known.is_empty() { format!("(QRESYNC ({v} {c}))") } else { format!("(QRESYNC ({v} {c} {known}))") });
        let mut parts = vec![Part::Words(verb), Part::Text(&raw)];
        match &since {
            Some(s) => parts.push(Part::Words(s)),
            None if self.can("CONDSTORE") || self.can("QRESYNC") => parts.push(Part::Words("(CONDSTORE)")),
            None => {}
        }
        let was = self.open.take();
        let said = match self.ask(mode, &parts, Some(folder), ANSWER) {
            Err(f @ Fault::Guarded(_)) => {
                self.open = was;
                return Err(f);
            }
            // (Not every server has a code for it.)
            Err(Fault::Refused(403, _)) => return Err(Fault::Unknown),
            other => other?,
        };
        let number = |name: &str| said.code(name).and_then(|c| c.first()?.number::<u64>());
        open.validity = number("UIDVALIDITY").unwrap_or(0) as u32;
        open.next = number("UIDNEXT").unwrap_or(0) as u32;
        open.change = number("HIGHESTMODSEQ").filter(|_| said.code("NOMODSEQ").is_none());
        open.mails = said.data.iter().rev().find(|d| d.get(1).is_some_and(|w| w.is("EXISTS"))).and_then(|d| d[0].number()).unwrap_or(0);
        self.open = Some(open.clone());
        Ok((open, said))
    }

    /// How many mails are in a folder, without those that are marked to be
    /// thrown away. It isn't open afterwards, and with none in it, it may go.
    pub fn held(&mut self, folder: &str) -> Result<usize, Fault> {
        let read = &Mode::ReadOnly;
        let open = self.enter(read, folder, true)?;
        let n = if open.mails == 0 { 0 } else { crate::look::found(&self.ask(read, &[Part::Words("UID SEARCH UNDELETED")], None, SEARCH)?)?.len() };
        self.enter(read, "INBOX", true)?;
        self.bare = (n == 0).then(|| folder.to_owned());
        Ok(n)
    }

    /// Puts a mail among the drafts, with the time `at` (in seconds). The
    /// answer is what number it got: that of the folder, and its own.
    pub fn append(&mut self, mode: &Mode, folder: &str, at: i64, raw: &[u8]) -> Result<Option<(u32, u32)>, Fault> {
        let name = olo_mail::utf7::encode(folder);
        let at = jiff::Timestamp::from_second(at).unwrap_or_default().to_zoned(jiff::tz::TimeZone::UTC).strftime("%d-%b-%Y %H:%M:%S %z");
        let said = self.ask(mode, &[Part::Words("APPEND"), Part::Text(&name), Part::Words(&format!("(\\Draft \\Seen) \"{at}\"")), Part::Bytes(raw)], Some(folder), SEARCH)?;
        Ok(said.code("APPENDUID").and_then(|c| Some((c.first()?.number()?, c.get(1)?.number()?))))
    }

    pub fn noop(&mut self) -> Result<(), Fault> {
        self.ask(&Mode::ReadOnly, &[Part::Words("NOOP")], None, ANSWER).map(|_| ())
    }

    /// A command about mails in the open folder.
    pub fn uid(&mut self, mode: &Mode, words: &str) -> Result<Answer, Fault> {
        self.ask(mode, &[Part::Words(&format!("UID {words}"))], None, ANSWER)
    }
}
