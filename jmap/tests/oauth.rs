//! A whole sign-in with a server on this computer: the page, the answer in
//! the browser, the keys, the next keys and giving them back.

use std::{
    io::{BufRead as _, BufReader, Read as _, Write as _},
    net::TcpListener,
    sync::{Arc, Mutex, atomic::AtomicBool},
};

use mailroom_jmap::{
    net,
    oauth::{self, No, Server, SignIn},
};

/// A server that gives keys once for each code and each refresh key. The
/// list is of what it was sent.
fn server() -> (Server, Arc<Mutex<Vec<String>>>) {
    let on = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", on.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let list = asked.clone();
    std::thread::spawn(move || {
        let (mut good, mut n) = ("the-code".to_owned(), 0);
        for c in on.incoming().flatten() {
            let mut r = BufReader::new(&c);
            let (mut first, mut long) = (String::new(), 0);
            r.read_line(&mut first).unwrap();
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                if h.trim().is_empty() {
                    break;
                }
                if let Some(l) = h.to_lowercase().strip_prefix("content-length:") {
                    long = l.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; long];
            r.read_exact(&mut body).unwrap();
            let body = String::from_utf8(body).unwrap();
            let (status, said) = if first.starts_with("POST /oauth/revoke ") {
                good.clear();
                (200, String::new())
            } else if !good.is_empty() && body.contains(&good) {
                n += 1;
                good = format!("refresh-{n}");
                (200, format!(r#"{{"access_token":"access-{n}","token_type":"bearer","expires_in":3600,"scope":"mail","refresh_token":"{good}"}}"#))
            } else {
                (400, r#"{"error":"invalid_grant"}"#.to_owned())
            };
            list.lock().unwrap().push(format!("{} {body}", first.trim()));
            (&c).write_all(format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{said}", said.len()).as_bytes()).unwrap();
        }
    });
    (Server::at(&base), asked)
}

/// What the page's address has under this name.
fn has(url: &str, name: &str) -> String {
    let v = url.split(['?', '&']).find_map(|p| p.strip_prefix(&format!("{name}="))).unwrap();
    v.replace("%3A", ":").replace("%2F", "/")
}

#[test]
fn from_the_page_to_the_end() {
    let (server, asked) = server();
    let http = net::agent();
    let s = SignIn::begin(&server, "mail offline").unwrap();
    let url = s.url().to_owned();
    assert!(url.starts_with(&server.authorize) && has(&url, "scope") == "mail%20offline" && has(&url, "client_id") == oauth::CLIENT && has(&url, "resource") == server.session);
    let (back, state) = (has(&url, "redirect_uri"), has(&url, "state"));
    let browser = std::thread::spawn(move || {
        let http = net::agent();
        // (Another page tries first, and the browser asks for a picture.)
        for (path, status) in [(format!("{back}?code=bad&state=guessed"), 404), (back.replace("/fastmail", "/favicon.ico"), 404), (format!("{back}?code=the-code&state={state}"), 200)] {
            assert_eq!(http.get(path).call().unwrap().status().as_u16(), status);
        }
    });
    let k = s.wait(&http, &AtomicBool::new(false), ["Yes", "No"]).unwrap();
    browser.join().unwrap();
    assert_eq!(k.scopes, ["mail"]);
    let next = oauth::renew(&http, &server, &k.refresh).unwrap();
    assert!(next.refresh != k.refresh && next.access != k.access);
    // An old one is of no use any more, and neither is one that was given back.
    assert_eq!(oauth::renew(&http, &server, &k.refresh).unwrap_err(), No::Ended);
    oauth::give_back(&http, &server, &next.refresh).unwrap();
    assert_eq!(oauth::renew(&http, &server, &next.refresh).unwrap_err(), No::Ended);
    let asked = asked.lock().unwrap();
    assert!(asked[0].contains("grant_type=authorization_code") && asked[0].contains("&code_verifier=") && asked[0].contains("&redirect_uri=http%3A%2F%2F127.0.0.1%3A"), "{asked:?}");
    assert_eq!(asked.len(), 5);
}

#[test]
fn nobody_answers() {
    let s = SignIn::begin(&Server::at("http://127.0.0.1:9"), "mail").unwrap();
    assert_eq!(s.wait(&net::agent(), &AtomicBool::new(true), ["", ""]).unwrap_err(), No::Stopped);
}
