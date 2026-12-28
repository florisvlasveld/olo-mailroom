//! A stand-in for Google, for tests and pictures: invented accounts, kept
//! in memory, on a port of this computer. It gives access tokens, answers
//! the parts of the Gmail API that Mailroom uses as Google's documentation
//! describes them, counts units as Google does, and has the pictures that
//! its newsletters ask for. It can be told to go wrong, and keeps a list
//! of what it was asked.
//!
//! Where the documentation says nothing, what it does is our assumption;
//! `docs/HACKING.md` lists those.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use mailroom_engine::{clock, standin::World};
use olo_sync::Mutex;
use serde_json::{Value, json};

use crate::{Pace, text};

mod answers;
mod find;
mod told;
mod tree;

/// A request it got.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub method: String,
    pub path: String,
    /// Whose token it had. Empty: none that is known.
    pub account: String,
    /// The token stood in the header, and nowhere else.
    pub clean: bool,
    /// What it brought, for a change.
    pub body: Value,
    pub units: u32,
}

/// What goes wrong next.
#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    /// This status, with Google's reason for it.
    Status(u16, String),
    /// It is done, and the answer stops halfway.
    Cut,
    /// The connection closes, and nothing was done.
    Drop,
    /// It is done, and the answer never comes.
    Lost,
    /// No answer until the server is stopped or this is let go.
    Hang,
}

#[derive(Debug, Clone)]
struct Trouble {
    fault: Fault,
    /// Only for this account's requests.
    account: Option<String>,
    /// Only for paths with this in them.
    path: Option<String>,
    /// It stays, and isn't used up by the first request it spoils.
    always: bool,
}

/// What the person does on the page where Google asks for the permission.
#[derive(Debug, Clone, PartialEq)]
enum Consent {
    Yes,
    No,
    /// They go on without the tick.
    Without,
    /// They are signed in as somebody else.
    As(String),
}

struct State {
    world: World,
    /// Access tokens and whose they are.
    tokens: HashMap<String, String>,
    /// Those for the filters, which are good for nothing else.
    more: HashMap<String, String>,
    /// What the person answers on Google's page for that.
    consents: Consent,
    /// Codes that the page gave: for whom, and how it was asked.
    codes: HashMap<String, (String, String)>,
    given: u64,
    /// The names of files given so far, and what they stand for: Gmail
    /// makes new ones for each answer.
    files: HashMap<String, (u64, String)>,
    /// What each account may ask in a minute, and that minute.
    limit: (u32, Duration),
    spent: HashMap<String, Pace>,
    /// At most this many in one page.
    page: usize,
    troubles: Vec<Trouble>,
    asked: Vec<Asked>,
    /// The addresses of pictures that were asked for.
    pictures: Vec<String>,
    /// The lists that someone left, and what they were told.
    left: Vec<(String, String)>,
    /// Stand-ins of other kinds, by the name they are told things under.
    beside: Vec<(String, Told)>,
}

/// What is asked of another stand-in, and its answer.
type Told = Box<dyn Fn(&Value) -> Value + Send>;

/// The server: gone when dropped.
pub struct Standin {
    pub port: u16,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
}

impl Standin {
    /// Started with accounts of this name: see [`World::new`].
    pub fn start(accounts: &str) -> Standin {
        Standin::at(accounts, 0)
    }

    pub fn at(accounts: &str, port: u16) -> Standin {
        let listener = TcpListener::bind(("127.0.0.1", port)).expect("a port of this computer");
        let port = listener.local_addr().unwrap().port();
        let mut world = World::new(accounts, &clock::now());
        world.boxes.values_mut().for_each(|b| b.gmail = true);
        let state = State {
            world,
            tokens: HashMap::new(),
            more: HashMap::new(),
            consents: Consent::Yes,
            codes: HashMap::new(),
            given: 0,
            files: HashMap::new(),
            limit: (6000, Duration::from_secs(60)),
            spent: HashMap::new(),
            page: 500,
            troubles: Vec::new(),
            asked: Vec::new(),
            pictures: Vec::new(),
            left: Vec::new(),
            beside: Vec::new(),
        };
        let state = Arc::new(Mutex::new(state));
        let stop = Arc::new(AtomicBool::new(false));
        let (s, st) = (state.clone(), stop.clone());
        std::thread::Builder::new()
            .name("google-standin".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if st.load(Ordering::Relaxed) {
                        break;
                    }
                    if let Ok(stream) = stream {
                        let (s, st) = (s.clone(), st.clone());
                        let _ = std::thread::Builder::new().name("google-standin-conn".into()).spawn(move || serve(stream, &s, &st));
                    }
                }
            })
            .expect("thread");
        Standin { port, state, stop }
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// The addresses of its accounts.
    pub fn addresses(&self) -> Vec<String> {
        self.state.lock().unwrap().world.boxes.keys().cloned().collect()
    }

    /// Looks into the accounts, or changes them as another program would.
    pub fn world<R>(&self, f: impl FnOnce(&mut World) -> R) -> R {
        f(&mut self.state.lock().unwrap().world)
    }

    /// Writes what Olo would have after signing in to its accounts: the
    /// list, and what signs each in. Answers with the variables that a
    /// program needs to use them.
    pub fn sign_in(&self, folder: &Path) -> std::io::Result<Vec<(&'static str, String)>> {
        let secrets = folder.join("secrets");
        std::fs::create_dir_all(&secrets)?;
        let s = self.state.lock().unwrap();
        let list: Vec<Value> = s
            .world
            .boxes
            .iter()
            .map(|(a, b)| {
                let mail = b.ill != mailroom_engine::standin::Ill::NotAllowed;
                let mut scopes = vec!["openid", "https://www.googleapis.com/auth/calendar"];
                scopes.extend(mail.then_some("https://mail.google.com/"));
                json!({ "address": a, "services": if mail { vec!["mail"] } else { vec![] }, "scopes": scopes })
            })
            .collect();
        let accounts = folder.join("google-accounts.json");
        std::fs::write(&accounts, serde_json::to_vec_pretty(&list)?)?;
        for a in s.world.boxes.keys() {
            let secret = json!({ "client": { "id": "standin.apps.googleusercontent.com", "secret": "standin" }, "refresh_token": refresh(a) });
            std::fs::write(secrets.join(format!("{a}.json")), secret.to_string())?;
        }
        let at = |p: &Path| p.to_string_lossy().into_owned();
        Ok(vec![("OLO_GOOGLE_API", self.url()), ("OLO_GOOGLE_ACCOUNTS", at(&accounts)), ("OLO_GOOGLE_SECRETS", at(&secrets))])
    }

    /// An access token, as the sign-in would give it.
    pub fn token(&self, address: &str) -> String {
        self.state.lock().unwrap().give(address)
    }

    /// The same for the filters alone.
    pub fn filter_token(&self, address: &str) -> String {
        self.state.lock().unwrap().give_more(address)
    }

    /// Access tokens given so far are no longer good.
    pub fn end_tokens(&self) {
        let mut s = self.state.lock().unwrap();
        s.tokens.clear();
        s.more.clear();
    }

    pub fn asked(&self) -> Vec<Asked> {
        self.state.lock().unwrap().asked.clone()
    }

    pub fn forget_asked(&self) {
        self.state.lock().unwrap().asked.clear();
    }

    /// The pictures from the internet that someone asked for.
    pub fn pictures(&self) -> Vec<String> {
        self.state.lock().unwrap().pictures.clone()
    }

    /// The mailing lists that someone left, and what they were told.
    pub fn left(&self) -> Vec<(String, String)> {
        self.state.lock().unwrap().left.clone()
    }

    /// The next request goes wrong.
    pub fn fault(&self, fault: Fault) {
        self.state.lock().unwrap().troubles.push(Trouble { fault, account: None, path: None, always: false });
    }

    /// The next request whose path has `path` in it goes wrong.
    pub fn once(&self, path: &str, fault: Fault) {
        self.state.lock().unwrap().troubles.push(Trouble { fault, account: None, path: Some(path.into()), always: false });
    }

    /// Every request of this account whose path has `path` in it goes
    /// wrong.
    pub fn always(&self, account: &str, path: &str, fault: Fault) {
        self.state.lock().unwrap().troubles.push(Trouble { fault, account: Some(account.into()), path: Some(path.into()), always: true });
    }

    pub fn clear_faults(&self) {
        self.state.lock().unwrap().troubles.clear();
    }

    /// Another stand-in runs in the same program. It is told `{NAME: …}`
    /// through this one.
    pub fn beside(&self, name: &str, told: impl Fn(&Value) -> Value + Send + 'static) {
        self.state.lock().unwrap().beside.push((name.into(), Box::new(told)));
    }

    pub fn page(&self, items: usize) {
        self.state.lock().unwrap().page = items;
    }

    /// So many units in this time.
    pub fn limit(&self, units: u32, minute: Duration) {
        let mut s = self.state.lock().unwrap();
        s.limit = (units, minute);
        s.spent.clear();
    }

    /// What `/standin` can be told. A test that names something that isn't
    /// there fails here.
    pub fn tell(&self, v: &Value) -> Value {
        let answer = self.state.lock().unwrap().told(v);
        assert!(answer.get("error").is_none(), "{answer} for {v}");
        answer
    }
}

impl Drop for Standin {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.clear_faults();
        // (Its loop waits for a connection: here is one.)
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

fn refresh(address: &str) -> String {
    format!("standin-refresh-{address}")
}

fn refresh_more(address: &str) -> String {
    format!("standin-filters-{address}")
}

/// The permission to change the filters, by Google's name.
const FILTERS: &str = "https://www.googleapis.com/auth/gmail.settings.basic";

fn unescape(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::with_capacity(s.len()), 0);
    while i < b.len() {
        match (b[i], s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(c)) => {
                out.push(c);
                i += 3;
            }
            (b'+', _) => {
                out.push(b' ');
                i += 1;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What a request says after its question mark. A name may come twice.
struct Fields(Vec<(String, String)>);

impl Fields {
    fn read(s: &str) -> Fields {
        Fields(s.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (unescape(k), unescape(v))).collect())
    }

    fn all<'a>(&'a self, k: &'a str) -> impl Iterator<Item = &'a str> {
        self.0.iter().filter(move |f| f.0 == k).map(|f| f.1.as_str())
    }

    fn get<'a>(&'a self, k: &'a str) -> Option<&'a str> {
        self.all(k).next()
    }

    fn yes(&self, k: &str) -> bool {
        self.get(k) == Some("true")
    }

    fn most(&self, usual: usize, most: usize, page: usize) -> usize {
        self.get("maxResults").and_then(|m| m.parse().ok()).unwrap_or(usual).clamp(1, most).min(page)
    }
}

/// An error as Google words it: the older list and the newer details.
fn refusal(status: u16, reason: &str) -> (u16, Value) {
    let message = match reason {
        "SERVICE_DISABLED" => "Gmail API has not been used in project 1 before or it is disabled.",
        "notFound" => "Requested entity was not found.",
        "rateLimitExceeded" => "Quota exceeded for quota metric 'Total quota units' and limit 'Units per minute per user'.",
        "ACCESS_TOKEN_SCOPE_INSUFFICIENT" => "Request had insufficient authentication scopes.",
        "" => "The server is told to say this",
        r => r,
    };
    let reason = if reason.contains(' ') { "invalidArgument" } else { reason };
    let v = json!({ "error": { "code": status, "message": message, "errors": [{ "domain": "global", "reason": reason, "message": message }],
        "details": [{ "@type": "type.googleapis.com/google.rpc.ErrorInfo", "reason": reason, "domain": "googleapis.com" }] } });
    (status, v)
}

fn serve(stream: TcpStream, state: &Mutex<State>, stop: &AtomicBool) {
    let _ = stream.set_nodelay(true);
    let Ok(mut write) = stream.try_clone() else { return };
    let mut read = BufReader::new(stream);
    // One request after the other, for as long as the other side likes.
    while one(&mut read, &mut write, state, stop).is_some() {}
}

fn one(read: &mut BufReader<TcpStream>, write: &mut TcpStream, state: &Mutex<State>, stop: &AtomicBool) -> Option<()> {
    let mut line = String::new();
    if read.read_line(&mut line).unwrap_or(0) == 0 || stop.load(Ordering::Relaxed) {
        return None;
    }
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or("").to_owned(), parts.next().unwrap_or("").to_owned());
    let (mut length, mut auth, mut kind) = (0usize, String::new(), String::new());
    loop {
        let mut h = String::new();
        if read.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            match k.to_ascii_lowercase().as_str() {
                "content-length" => length = v.trim().parse().unwrap_or(0),
                "authorization" => auth = v.trim().to_owned(),
                "content-type" => kind = v.trim().to_owned(),
                _ => {}
            }
        }
    }
    let mut body = vec![0; length.min(64 << 20)];
    read.read_exact(&mut body).ok()?;
    let mut send = |status: u16, kind: &str, body: &[u8], cut: bool| {
        let head = format!("HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n", body.len());
        // (In one piece: two would wait for each other.)
        let mut all = [head.as_bytes(), body].concat();
        if cut {
            // (Of an answer with nothing in it, the head stops halfway.)
            all.truncate(if body.is_empty() { head.len() / 2 } else { head.len() + body.len() / 2 });
        }
        write.write_all(&all).ok()?;
        (!cut).then_some(())
    };
    let mut say = |status: u16, body: &Value, cut: bool| send(status, "application/json; charset=UTF-8", if body.is_null() { String::new() } else { body.to_string() }.as_bytes(), cut);
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let q = Fields::read(query);
    if path == "/standin" {
        let answer = state.lock().unwrap().told(&serde_json::from_slice(&body).unwrap_or_default());
        return say(200, &answer, false);
    }
    // The page where a person allows something. They have answered already.
    if path == "/auth" {
        let get = |k: &str| q.get(k).unwrap_or_default().to_owned();
        let asked = [("response_type", "code"), ("code_challenge_method", "S256"), ("access_type", "offline"), ("client_id", "standin.apps.googleusercontent.com")];
        if asked.iter().any(|(k, v)| q.get(k) != Some(v)) || get("scope") != format!("openid email {FILTERS}") || !get("redirect_uri").starts_with("http://127.0.0.1:") {
            return send(400, "text/plain", b"not a question that Mailroom asks", false);
        }
        let mut s = state.lock().unwrap();
        let answer = if s.consents == Consent::No {
            "error=access_denied".to_owned()
        } else {
            let code = format!("standin-code-{}", s.codes.len() + 1);
            s.codes.insert(code.clone(), (get("login_hint"), get("redirect_uri")));
            format!("code={code}")
        };
        drop(s);
        let to = format!("Location: {}/?state={}&{answer}", get("redirect_uri"), crate::escape(&get("state")));
        write.write_all(format!("HTTP/1.1 302 X\r\n{to}\r\nContent-Length: 0\r\n\r\n").as_bytes()).ok()?;
        return Some(());
    }
    if path == "/token" {
        let form = Fields::read(&String::from_utf8_lossy(&body));
        let mut s = state.lock().unwrap();
        if form.get("grant_type") == Some("authorization_code") {
            let known = form.get("code").and_then(|c| s.codes.remove(c)).filter(|c| form.get("redirect_uri") == Some(&c.1) && form.get("code_verifier").is_some_and(|v| v.len() > 42));
            let Some((address, _)) = known else { return say(400, &json!({ "error": "invalid_grant" }), false) };
            let address = if let Consent::As(other) = &s.consents { other.clone() } else { address };
            let scope = if s.consents == Consent::Without { "openid email".to_owned() } else { format!("openid email {FILTERS}") };
            let whose = URL_SAFE_NO_PAD.encode(json!({ "email": address }).to_string());
            let token = s.give_more(&address);
            drop(s);
            return say(
                200,
                &json!({ "access_token": token, "expires_in": 3599, "refresh_token": refresh_more(&address), "scope": scope, "id_token": format!("e30.{whose}.x"), "token_type": "Bearer" }),
                false,
            );
        }
        let more = form.get("refresh_token").and_then(|r| s.world.boxes.keys().find(|a| refresh_more(a) == *r).cloned());
        if let Some(a) = more.filter(|_| s.consents != Consent::No) {
            let token = s.give_more(&a);
            drop(s);
            return say(200, &json!({ "access_token": token, "expires_in": 3599, "token_type": "Bearer" }), false);
        }
        let whose = form.get("refresh_token").and_then(|r| s.world.boxes.keys().find(|a| refresh(a) == *r).cloned());
        let answer = whose.map(|a| (200, json!({ "access_token": s.give(&a), "expires_in": 3599, "token_type": "Bearer" })));
        drop(s);
        let (status, answer) = answer.unwrap_or((400, json!({ "error": "invalid_grant", "error_description": "Token has been expired or revoked." })));
        return say(status, &answer, false);
    }
    if path == "/pictures" {
        let address = q.get("address").unwrap_or_default().to_owned();
        let found = mailroom_engine::standin::letters::picture(address.split('?').next().unwrap_or(""));
        state.lock().unwrap().pictures.push(address);
        return match found {
            Some(p) => send(200, "image/svg+xml", p.as_bytes(), false),
            None => send(404, "text/plain", b"no such picture", false),
        };
    }
    if path == "/leave" && method == "POST" {
        let address = q.get("address").unwrap_or_default().to_owned();
        let mut s = state.lock().unwrap();
        let ill = s.troubles.iter().position(|t| t.path.as_deref() == Some("/leave")).map(|i| s.troubles.remove(i));
        let status = if address.contains("broken") || ill.is_some() { 500 } else { 200 };
        s.left.push((address, String::from_utf8_lossy(&body).into_owned()));
        drop(s);
        return send(status, "text/plain", b"", false);
    }
    let mut s = state.lock().unwrap();
    let token = auth.strip_prefix("Bearer ").unwrap_or("");
    let narrow = s.more.get(token).cloned();
    let whose = s.tokens.get(token).cloned().or(narrow.clone()).unwrap_or_default();
    let clean = !token.is_empty() && !target.contains(token) && !String::from_utf8_lossy(&body).contains(token);
    // An upload has two parts, and an address of its own.
    let upload = path.strip_prefix("/upload/gmail/v1/users/me/").filter(|_| q.get("uploadType") == Some("multipart"));
    let brought = upload.and_then(|_| uploaded(&kind, &body));
    let said: Value = brought.as_ref().map_or_else(|| serde_json::from_slice(&body).unwrap_or_default(), |b| b.0.clone());
    let at = upload.or(path.strip_prefix("/gmail/v1/users/me/")).unwrap_or("?");
    let units = answers::units(&method, at, q.get("format").unwrap_or("full"));
    s.asked.push(Asked { method: method.clone(), path: target.clone(), account: whose.clone(), clean, body: said.clone(), units });
    if whose.is_empty() {
        let (n, v) = refusal(401, "authError");
        return say(n, &v, false);
    }
    let (most, minute) = s.limit;
    let spent = s.spent.entry(whose.clone()).or_insert_with(|| Pace::new(most, minute));
    if spent.spent() + units > most {
        let (n, v) = refusal(403, "rateLimitExceeded");
        return say(n, &v, false);
    }
    spent.spend(units);
    let hit = s.troubles.iter().position(|t| t.account.as_ref().is_none_or(|a| *a == whose) && t.path.as_ref().is_none_or(|p| path.contains(p.as_str())));
    let fault = hit.map(|i| if s.troubles[i].always || s.troubles[i].fault == Fault::Hang { s.troubles[i].fault.clone() } else { s.troubles.remove(i).fault });
    match &fault {
        Some(Fault::Status(n, reason)) => {
            drop(s);
            let (n, v) = refusal(*n, reason);
            return say(n, &v, false);
        }
        Some(Fault::Drop) => return None,
        Some(Fault::Hang) => {
            drop(s);
            while !stop.load(Ordering::Relaxed) && state.lock().unwrap().troubles.iter().any(|t| t.fault == Fault::Hang) {
                std::thread::sleep(Duration::from_millis(20));
            }
            return None;
        }
        _ => {}
    }
    // Each of the two sign-ins is good for its own part.
    let settings = at.starts_with("settings/filters");
    if narrow.is_some() != (settings && method != "GET") && !(narrow.is_some() && settings) {
        drop(s);
        let (n, v) = refusal(403, "ACCESS_TOKEN_SCOPE_INSUFFICIENT");
        return say(n, &v, false);
    }
    let (status, answer) = if method == "GET" { s.answer(&whose, at, &q) } else { s.change(&whose, &method, at, &said, brought.as_ref().map(|b| b.1)) };
    drop(s);
    if fault == Some(Fault::Lost) {
        return None;
    }
    say(status, &answer, fault == Some(Fault::Cut))
}

/// The two parts of an upload: JSON, and the mail.
fn uploaded<'a>(kind: &str, body: &'a [u8]) -> Option<(Value, &'a [u8])> {
    let line = format!("--{}", kind.strip_prefix("multipart/related; boundary=")?);
    let find = |from: usize, what: &str| body[from..].windows(what.len()).position(|w| w == what.as_bytes()).map(|p| p + from);
    let part = |from: usize, kind: &str| {
        let head = format!("{line}\r\nContent-Type: {kind}\r\n\r\n");
        let begin = find(from, &head).filter(|p| *p == from)? + head.len();
        Some((begin, find(begin, &format!("\r\n{line}"))?))
    };
    let (a, b) = part(0, "application/json; charset=UTF-8")?;
    let (c, d) = part(b + 2, "message/rfc822")?;
    (body[d + 2..] == *format!("{line}--\r\n").as_bytes()).then_some(())?;
    Some((serde_json::from_slice(&body[a..b]).ok()?, &body[c..d]))
}

impl State {
    fn give(&mut self, address: &str) -> String {
        self.given += 1;
        let token = format!("standin-access-{}-{}", self.given, address.replace('@', "-at-"));
        self.tokens.insert(token.clone(), address.to_owned());
        token
    }

    fn give_more(&mut self, address: &str) -> String {
        self.given += 1;
        let token = format!("standin-more-{}-{}", self.given, address.replace('@', "-at-"));
        self.more.insert(token.clone(), address.to_owned());
        token
    }
}

fn yes(v: &Value, k: &str) -> bool {
    v.get(k).and_then(Value::as_bool).unwrap_or(false)
}

fn some(v: &Value, k: &str) -> Option<String> {
    Some(text(v, k).to_owned()).filter(|s| !s.is_empty())
}
