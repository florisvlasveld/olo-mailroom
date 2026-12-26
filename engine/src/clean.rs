//! What a stranger's HTML has to lose before the browser engine sees it:
//! scripts, forms, frames, outside style sheets and automatic forwarding.
//! Its pictures from the internet get an address of ours, so that each one
//! is a question to Mailroom. The engine has locks of its own behind this
//! one.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use lol_html::{
    RewriteStrSettings, comments, doc_comments, doctype, element,
    html_content::{ContentType, Element, TextChunk},
    rewrite_str, text as chunk,
};
use mail_parser::{decoders::html::add_html_token, html_to_text};

use crate::model::Rgb;

/// The scheme of a picture from the internet, before its own address.
pub const REMOTE: &str = "olo-remote:";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cleaned {
    pub html: String,
    /// How many pictures from the internet it asks for.
    pub remote: usize,
    /// How many of those only tell that it was opened. They are out.
    pub trackers: usize,
    /// It has grounds or a layout of its own, so it keeps its colours in
    /// any look. Other mail takes those of the desktop.
    pub designed: bool,
    /// Its markup couldn't be read for certain, so only its words are here.
    pub words: bool,
}

/// Addresses that exist to tell a sender that a mail was opened.
const TRACKERS: [&str; 34] = [
    "/wf/open",
    "/track/open",
    "/trk/open",
    "/open.aspx",
    "/open.php",
    "/open.gif",
    "/o.gif",
    "/pixel.gif",
    "/pixel.png",
    "/spacer.gif?",
    "/beacon",
    "/e3t/",
    "/o/eJ",
    "/oo/",
    "//pixel.",
    "//track.",
    "//tracking.",
    "//open.",
    "//opens.",
    "//trk.",
    "bananatag.com",
    "cirrusinsight.com",
    "emltrk.com",
    "facebook.com/tr",
    "getnotify.com",
    "google-analytics.com",
    "googleadservices.com",
    "doubleclick.net",
    "mailfoogae.appspot.com",
    "mailtrack.io",
    "mixmax.com/api/track",
    "outreach.io",
    "salesloft.com",
    "yesware.com",
];

pub fn is_tracker(address: &str) -> bool {
    let a = address.to_ascii_lowercase();
    TRACKERS.iter().any(|t| a.contains(&t.to_ascii_lowercase()))
}

/// A stranger's HTML, made safe to show. `dark` counts for mail that takes
/// the desktop's colours: its own few have to be readable there.
pub fn html(dirty: &str, dark: bool) -> Cleaned {
    let Some(first) = pass(dirty, None) else {
        // Markup that browsers and we could read differently is shown as
        // its words alone.
        return Cleaned { html: text(&html_to_text(dirty), false), words: true, ..Cleaned::default() };
    };
    if first.designed {
        return first;
    }
    match pass(&first.html, Some(dark)) {
        Some(again) => Cleaned { html: again.html, ..first },
        None => first,
    }
}

/// The same HTML to send along with an answer or to pass on: without what
/// other programs would leave out and without what tells that it was opened,
/// and otherwise as it came. Its style sheet holds for this part alone, which
/// has the class `scope`.
pub fn along(dirty: &str, scope: &str) -> String {
    let Some(first) = pass(dirty, None) else { return text(&html_to_text(dirty), false) };
    let sheet = RefCell::new(String::new());
    let ground = RefCell::new(String::new());
    let done = rewrite_str(
        &first.html,
        RewriteStrSettings::new()
            .append_element_content_handler(element!("html, head", |e| {
                e.remove_and_keep_content();
                Ok(())
            }))
            .append_element_content_handler(element!("body", |e| {
                // (What the page has behind it becomes the part's.)
                let mut g = ground.borrow_mut();
                if let Some(c) = e.get_attribute("bgcolor").filter(|c| c.chars().all(|c| c.is_ascii_alphanumeric() || c == '#')) {
                    *g = format!("background-color:{c};");
                }
                g.push_str(&e.get_attribute("style").unwrap_or_default());
                e.remove_and_keep_content();
                Ok(())
            }))
            .append_element_content_handler(chunk!("style", |t: &mut TextChunk| {
                let mut s = sheet.borrow_mut();
                s.push_str(t.as_str());
                if t.last_in_text_node() {
                    t.replace(&scoped(&std::mem::take(&mut *s), scope), ContentType::Html);
                } else {
                    t.remove();
                }
                Ok(())
            }))
            .append_document_content_handler(doctype!(|d| {
                d.remove();
                Ok(())
            })),
    );
    let Ok(done) = done else { return text(&html_to_text(dirty), false) };
    let style = Some(ground.take()).filter(|g| !g.is_empty()).map(|g| format!(" style=\"{g}\"")).unwrap_or_default();
    format!("<div class=\"{scope}\"{style}>{}</div>", done.trim()).replace(REMOTE, "")
}

/// A signature that a person wrote as HTML.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Signed {
    /// What goes with a mail.
    pub html: String,
    /// The same as a page of its own, for the browser engine: in its own
    /// colours, whatever they are.
    pub page: String,
    /// It couldn't be read for certain, so only its words go.
    pub words: bool,
    /// Pictures that have no address on the web: nobody else gets them.
    pub unseen: usize,
    /// It has a style sheet, which many mail programs leave out.
    pub sheet: bool,
}

/// What goes with a mail of a signature that a person wrote as HTML. It
/// loses what [`along`] takes out, and shows the same to everyone.
pub fn signature(source: &str) -> Signed {
    if source.trim().is_empty() {
        return Signed::default();
    }
    let html = along(source, "mr-sign");
    let (unseen, sheet) = (Cell::new(0), Cell::new(false));
    _ = rewrite_str(
        &html,
        RewriteStrSettings::new()
            .append_element_content_handler(element!("img", |e| {
                if e.get_attribute("src").is_none_or(|s| remote(&s).is_none()) {
                    unseen.set(unseen.get() + 1);
                }
                Ok(())
            }))
            .append_element_content_handler(element!("style", |_| {
                sheet.set(true);
                Ok(())
            })),
    );
    let page = format!("<!DOCTYPE html><html><body>{}</body></html>", pass(&html, None).map_or_else(String::new, |c| c.html));
    let (unseen, sheet) = (unseen.get(), sheet.get());
    Signed { html, page, words: pass(source, None).is_none(), unseen, sheet }
}

/// A style sheet that holds within the class `scope` alone.
fn scoped(css: &str, scope: &str) -> String {
    let mut out = String::with_capacity(css.len() * 2);
    let mut rest = css;
    while let Some(open) = rest.find('{') {
        // (What stands before it may be a whole statement of its own, that
        // ends with a semicolon.)
        let head = rest[..open].rsplit(';').next().unwrap_or("").trim();
        let body = &rest[open + 1..];
        let end = closing_brace(body);
        let inner = &body[..end];
        if head.starts_with("@media") || head.starts_with("@supports") {
            out.push_str(&format!("{head}{{{}}}", scoped(inner, scope)));
        } else if head.starts_with('@') {
            out.push_str(&format!("{head}{{{inner}}}"));
        } else if !head.is_empty() {
            let within = |s: &str| {
                let mut s = s.trim();
                // (The page itself is the part here.)
                while let Some(r) = ["html", "body"].iter().find_map(|w| s.strip_prefix(w)).filter(|r| r.is_empty() || r.starts_with([' ', '.', '#', '[', ':', '>'])) {
                    s = r.trim_start_matches([' ', '>']);
                    if r.starts_with(['.', '#', '[', ':']) {
                        return format!(".{scope} {r}");
                    }
                }
                if s.is_empty() { format!(".{scope}") } else { format!(".{scope} {s}") }
            };
            out.push_str(&selectors(head).into_iter().filter(|s| !s.trim().is_empty()).map(within).collect::<Vec<_>>().join(","));
            out.push_str(&format!("{{{inner}}}"));
        }
        rest = body.get(end + 1..).unwrap_or("");
    }
    out
}

/// Where the block ends that began just before this.
fn closing_brace(s: &str) -> usize {
    let (mut deep, mut quote) = (0, None);
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => deep += 1,
            (None, '}') if deep == 0 => return i,
            (None, '}') => deep -= 1,
            _ => {}
        }
    }
    s.len()
}

/// The parts of a selector between its commas, but not those in brackets.
fn selectors(s: &str) -> Vec<&str> {
    let (mut out, mut from, mut deep) = (Vec::new(), 0, 0);
    for (i, c) in s.char_indices() {
        match c {
            '(' | '[' => deep += 1,
            ')' | ']' => deep -= 1,
            ',' if deep == 0 => {
                out.push(&s[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[from..]);
    out
}

#[derive(Default)]
struct Found {
    remote: usize,
    trackers: usize,
    designed: bool,
}

fn pass(dirty: &str, plain: Option<bool>) -> Option<Cleaned> {
    let found = Rc::new(RefCell::new(Found::default()));
    let sheet = Rc::new(RefCell::new(String::new()));
    let (f, g) = (found.clone(), found.clone());
    let done = rewrite_str(
        dirty,
        RewriteStrSettings::new()
            .append_element_content_handler(element!("*", move |e| {
                one(e, &mut f.borrow_mut(), plain);
                Ok(())
            }))
            .append_element_content_handler(chunk!("style", move |t: &mut TextChunk| {
                let mut s = sheet.borrow_mut();
                s.push_str(t.as_str());
                if t.last_in_text_node() {
                    let css = css(&std::mem::take(&mut *s), &mut g.borrow_mut(), plain);
                    // (Nothing in it can end the element.)
                    t.replace(&css.replace("</", "<\\/"), ContentType::Html);
                } else {
                    t.remove();
                }
                Ok(())
            }))
            .append_element_content_handler(comments!("*", |c| {
                c.remove();
                Ok(())
            }))
            .append_document_content_handler(doc_comments!(|c| {
                c.remove();
                Ok(())
            })),
    )
    .map_err(|e| tracing::debug!("a mail's HTML can't be read for certain: {e}"))
    .ok()?;
    let f = found.take();
    Some(Cleaned { html: done, remote: f.remote, trackers: f.trackers, designed: f.designed, words: false })
}

fn one(e: &mut Element, found: &mut Found, plain: Option<bool>) {
    let tag = e.tag_name();
    match tag.as_str() {
        "script" | "iframe" | "frame" | "frameset" | "object" | "embed" | "applet" | "param" | "audio" | "video" | "source" | "track" | "canvas" | "link" | "base" | "meta" | "title" | "template"
        | "slot" | "dialog" | "input" | "select" | "textarea" | "foreignobject" | "animate" | "set" | "portal" | "marquee" | "bgsound" => {
            // (A page of frames has its words in <noframes>.)
            e.remove();
            return;
        }
        "form" | "button" | "noscript" | "noframes" | "fieldset" | "legend" | "label" | "option" => {
            e.remove_and_keep_content();
            return;
        }
        _ => {}
    }
    let names: Vec<String> = e.attributes().iter().map(|a| a.name()).collect();
    for name in &names {
        let keep = !name.starts_with("on")
            && !name.starts_with("xmlns:")
            && !matches!(
                name.as_str(),
                "srcset"
                    | "imagesrcset"
                    | "poster"
                    | "lowsrc"
                    | "dynsrc"
                    | "longdesc"
                    | "ping"
                    | "action"
                    | "formaction"
                    | "autofocus"
                    | "contenteditable"
                    | "accesskey"
                    | "tabindex"
                    | "xlink:href"
                    | "manifest"
                    | "srcdoc"
                    | "popover"
            );
        if !keep {
            e.remove_attribute(name);
        }
    }
    let number = |e: &Element, k: &str| e.get_attribute(k).and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok());
    let style = e.get_attribute("style").map(|s| decode(&s));
    if let Some(src) = e.get_attribute("src").or_else(|| (tag == "image").then(|| e.get_attribute("href")).flatten()) {
        let src = address(&src);
        let small = |k: &str| {
            number(e, k).or_else(|| {
                let s: String = style.as_deref()?.to_ascii_lowercase().split_whitespace().collect();
                s.split(';').find_map(|d| d.strip_prefix(k)?.strip_prefix(':')?.trim_end_matches("!important").trim_end_matches("px").parse().ok())
            })
        };
        match remote(&src) {
            Some(there) if is_tracker(&there) || (small("width").is_some_and(|w| w <= 2.0) && small("height").is_some_and(|h| h <= 2.0)) => {
                found.remote += 1;
                found.trackers += 1;
                e.remove();
                return;
            }
            Some(there) => {
                found.remote += 1;
                put(e, "src", &format!("{REMOTE}{there}"));
            }
            None if src.starts_with("cid:") || src.starts_with("data:image/") || src.starts_with(REMOTE) => put(e, "src", &src),
            None => e.remove_attribute("src"),
        }
        e.remove_attribute("href");
    } else if let Some(href) = e.get_attribute("href") {
        let href = address(&href);
        let scheme = href.split(':').next().unwrap_or("").to_ascii_lowercase();
        if href.starts_with('#') || (href.contains(':') && matches!(scheme.as_str(), "http" | "https" | "mailto" | "tel")) {
            put(e, "href", &href);
        } else {
            e.remove_attribute("href");
        }
    }
    if let Some(b) = e.get_attribute("background") {
        found.designed = true;
        let b = address(&b);
        match remote(&b) {
            Some(there) => {
                found.remote += 1;
                put(e, "background", &format!("{REMOTE}{there}"));
            }
            None if b.starts_with("cid:") || b.starts_with(REMOTE) => put(e, "background", &b),
            None => e.remove_attribute("background"),
        }
    }
    for k in ["bgcolor", "color", "text"] {
        let Some(c) = e.get_attribute(k) else { continue };
        if k == "text" && tag != "body" {
            continue;
        }
        match (plain, ink(&c, k == "bgcolor")) {
            (None, Ink::Own(_)) if k == "bgcolor" => found.designed = true,
            (Some(_), Ink::Usual) => e.remove_attribute(k),
            (Some(true), Ink::Own(c)) => put(e, k, &lighter(c)),
            _ => {}
        }
    }
    // Mail that is laid out in a table of a fixed width was made for white.
    if tag == "table" && (number(e, "width").is_some_and(|w| w >= 300.0) || style.as_deref().is_some_and(|s| s.contains("max-width"))) {
        found.designed = true;
    }
    if let Some(s) = style {
        let s = css(&s, found, plain);
        if s.trim().is_empty() { e.remove_attribute("style") } else { put(e, "style", &s) }
    }
}

fn put(e: &mut Element, name: &str, value: &str) {
    let _ = e.set_attribute(name, &value.replace('&', "&amp;").replace('<', "&lt;"));
}

/// What a browser reads in an attribute, or in words between tags.
pub fn decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let (mut out, mut rest) = (String::with_capacity(s.len()), s);
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let name: String = rest[1..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '#').take(32).collect();
        let sign = match name.to_ascii_lowercase().as_str() {
            "quot" => Some('"'),
            "amp" => Some('&'),
            "apos" => Some('\''),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "nbsp" => Some('\u{a0}'),
            "colon" => Some(':'),
            "tab" => Some('\t'),
            "newline" => Some('\n'),
            n if n.starts_with('#') => n.strip_prefix('#').and_then(|n| n.strip_prefix('x').map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok())).and_then(char::from_u32),
            // (Any other needs its semicolon: "?a=1&copy=2" is an address.)
            _ if rest[1 + name.len()..].starts_with(';') => {
                let mut sign = String::new();
                add_html_token(&mut sign, &rest.as_bytes()[..name.len() + 2], false);
                let mut c = sign.chars();
                c.next().filter(|s| *s != '&' && c.next().is_none())
            }
            _ => None,
        };
        match sign {
            Some(c) => {
                out.push(c);
                rest = &rest[1 + name.len()..];
                rest = rest.strip_prefix(';').unwrap_or(rest);
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// An address as a browser reads it: without line ends and tabs, and
/// without space or control signs around it.
fn address(s: &str) -> String {
    let s: String = decode(s).chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
    s.trim_matches(|c: char| c <= ' ').to_owned()
}

/// The address of a picture on the internet, if this is one.
fn remote(a: &str) -> Option<String> {
    let lower = a.get(..8).unwrap_or(a).to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") { Some(a.to_owned()) } else { a.strip_prefix("//").map(|r| format!("https://{r}")) }
}

/// Style sheets and style attributes: every address in them, and what they
/// would bring in.
fn css(s: &str, found: &mut Found, plain: Option<bool>) -> String {
    if plain.is_none() && s.contains("@media") {
        found.designed = true;
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    // (Comments first: they can stand in the middle of a word.)
    let bare;
    if s.contains("/*") {
        let mut b = String::with_capacity(s.len());
        let mut r = s;
        while let Some(at) = r.find("/*") {
            b.push_str(&r[..at]);
            r = r[at + 2..].find("*/").map_or("", |e| &r[at + 2 + e + 2..]);
        }
        bare = b + r;
        rest = &bare;
    }
    let lower = rest.to_ascii_lowercase();
    let whole = rest;
    let mut at = 0;
    while at < whole.len() {
        let next = ["url(", "@import", "expression(", "behavior", "-moz-binding"].iter().filter_map(|w| lower[at..].find(w).map(|i| (at + i, *w))).min();
        let Some((i, word)) = next else { break };
        out.push_str(&whole[at..i]);
        match word {
            "url(" => {
                let inner = &whole[i + 4..];
                let end = closing(inner);
                let a = address(inner[..end].trim().trim_matches(['"', '\'']));
                match remote(&a) {
                    Some(there) if is_tracker(&there) => {
                        found.remote += 1;
                        found.trackers += 1;
                        out.push_str("url(\"data:,\")");
                    }
                    Some(there) => {
                        found.remote += 1;
                        found.designed = true;
                        out.push_str(&format!("url(\"{REMOTE}{}\")", there.replace(['"', '\\', '(', ')'], "")));
                    }
                    None if a.starts_with("cid:") || a.starts_with("data:") || a.starts_with(REMOTE) || a.starts_with('#') => out.push_str(&format!("url(\"{}\")", a.replace(['"', '\\'], ""))),
                    None => out.push_str("url(\"data:,\")"),
                }
                at = (i + 4 + end + 1).min(whole.len());
            }
            "@import" => at = whole[i..].find(';').map_or(whole.len(), |e| i + e + 1),
            _ => {
                out.push_str("x-");
                out.push_str(&whole[i..i + word.len()]);
                at = i + word.len();
            }
        }
    }
    out.push_str(&whole[at..]);
    colours(&out, found, plain)
}

/// Where the bracket that is open here closes.
fn closing(s: &str) -> usize {
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, ')') => return i,
            _ => {}
        }
    }
    s.find(')').unwrap_or(s.len())
}

/// Looks at each colour in a style. For mail in the desktop's look the
/// usual black on white is taken out, and what is left is made readable.
fn colours(s: &str, found: &mut Found, plain: Option<bool>) -> String {
    let lower = s.to_ascii_lowercase();
    let mut out = String::with_capacity(s.len());
    let mut at = 0;
    while let Some(i) = ["color", "background"].iter().filter_map(|w| lower[at..].find(w).map(|i| at + i)).min() {
        // The whole name of the property, and what it is set to.
        let from = lower[..i].rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).map_or(0, |b| b + 1).max(at);
        let to = lower[i..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).map_or(lower.len(), |e| i + e);
        let value = lower[to..].trim_start().strip_prefix(':').map(|v| lower.len() - v.len());
        let Some(begin) = value else {
            out.push_str(&s[at..to]);
            at = to;
            continue;
        };
        let end = lower[begin..].find([';', '}', '{']).map_or(lower.len(), |e| begin + e);
        let name = &lower[from..to];
        let said = lower[begin..end].trim().trim_end_matches("!important").trim();
        out.push_str(&s[at..from]);
        let ground = name.starts_with("background");
        if !matches!(name, "color" | "background" | "background-color") || lower[end..].starts_with('{') {
            out.push_str(&s[from..end]);
            at = end;
            continue;
        }
        match (plain, ink(said, ground)) {
            (None, Ink::Own(_)) if ground => {
                found.designed = true;
                out.push_str(&s[from..end]);
            }
            (Some(_), Ink::Usual) => {}
            (Some(true), Ink::Own(c)) if !ground => out.push_str(&format!("color:{}", lighter(c))),
            _ => out.push_str(&s[from..end]),
        }
        at = end;
    }
    out.push_str(&s[at..]);
    out
}

enum Ink {
    /// Black or grey text, or a white ground: what any program writes.
    Usual,
    Own(Rgb),
    /// Not a colour we can read.
    Other,
}

fn ink(said: &str, ground: bool) -> Ink {
    let said = said.trim().to_ascii_lowercase();
    let Some(Rgb(r, g, b)) = colour(&said) else {
        return if matches!(said.as_str(), "windowtext" | "initial" | "inherit" | "window" | "transparent" | "none" | "auto" | "canvas" | "canvastext" | "text" | "") {
            Ink::Usual
        } else {
            Ink::Other
        };
    };
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let usual = if ground { least >= 0xfa } else { most - least <= 0x14 && most <= 0xa0 };
    if usual { Ink::Usual } else { Ink::Own(Rgb(r, g, b)) }
}

/// A colour of a style sheet, in small letters.
pub fn colour(s: &str) -> Option<Rgb> {
    let s = s.split_whitespace().next().filter(|_| !s.starts_with("rgb")).unwrap_or(s);
    if let Some(h) = s.strip_prefix('#') {
        return match h.len() {
            3 | 4 if h.is_ascii() => Rgb::read(&h[..3].chars().fold(String::from("#"), |a, c| a + &c.to_string() + &c.to_string())),
            6 | 8 if h.is_ascii() => Rgb::read(&format!("#{}", &h[..6])),
            _ => None,
        };
    }
    if let Some(n) = s.strip_prefix("rgba(").or_else(|| s.strip_prefix("rgb(")) {
        let n: Vec<f32> = n.trim_end_matches(')').split([',', ' ', '/']).filter(|p| !p.is_empty()).filter_map(|p| p.trim().parse().ok()).collect();
        return match n[..] {
            [_, _, _, 0.0] => None,
            [r, g, b, ..] => Some(Rgb(r as u8, g as u8, b as u8)),
            _ => None,
        };
    }
    Some(match s {
        "black" => Rgb(0, 0, 0),
        "white" => Rgb(255, 255, 255),
        "red" => Rgb(255, 0, 0),
        "blue" => Rgb(0, 0, 255),
        "navy" => Rgb(0, 0, 128),
        "green" => Rgb(0, 128, 0),
        "maroon" => Rgb(128, 0, 0),
        "purple" => Rgb(128, 0, 128),
        "gray" | "grey" => Rgb(128, 128, 128),
        "dimgray" | "dimgrey" => Rgb(105, 105, 105),
        "darkblue" => Rgb(0, 0, 139),
        "darkgreen" => Rgb(0, 100, 0),
        "darkred" => Rgb(139, 0, 0),
        "yellow" => Rgb(255, 255, 0),
        "orange" => Rgb(255, 165, 0),
        _ => return None,
    })
}

/// The colour as it can be read on a dark ground: lighter until it stands
/// out enough.
fn lighter(Rgb(r, g, b): Rgb) -> String {
    let light = |c: [f32; 3]| {
        let l = |v: f32| if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * l(c[0]) + 0.7152 * l(c[1]) + 0.0722 * l(c[2])
    };
    let mut c = [r, g, b].map(|v| f32::from(v) / 255.0);
    while light(c) < 0.24 {
        c = c.map(|v| v + (1.0 - v) * 0.12);
    }
    let [r, g, b] = c.map(|v| (v * 255.0).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Plain text as HTML of ours: links can be clicked, and what was quoted
/// stands in quotes that can be folded.
pub fn text(text: &str, flowed: bool) -> String {
    let unfolded;
    let text = if flowed {
        unfolded = crate::mail::unfold(text, false);
        &unfolded
    } else {
        text
    };
    let mut out = String::from("<div class=\"mailroom_text\">");
    let mut depth = 0;
    for l in text.lines() {
        // (">From" is an old way to hide a word from a program.)
        let mut deep = 0;
        let mut rest = l;
        while let Some(r) = rest.strip_prefix('>') {
            deep += 1;
            rest = r.strip_prefix(' ').unwrap_or(r);
        }
        while depth < deep {
            out.push_str("<blockquote type=\"cite\">");
            depth += 1;
        }
        while depth > deep {
            out.push_str("</blockquote>");
            depth -= 1;
        }
        linked(rest, &mut out);
        out.push_str("<br>");
    }
    for _ in 0..depth {
        out.push_str("</blockquote>");
    }
    out + "</div>"
}

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Where web addresses and mail addresses are in a text.
pub fn links(line: &str) -> Vec<(std::ops::Range<usize>, String)> {
    let mut out: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    let mut at = 0;
    for word in line.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '“' | '”' | '«' | '»')) {
        let begin = at;
        at += word.len();
        at += line[at..].chars().next().map_or(0, char::len_utf8);
        let lower = word.to_ascii_lowercase();
        let start = ["https://", "http://", "www."].iter().filter_map(|p| lower.find(p)).min();
        let (from, web) = match start {
            Some(s) => (s, true),
            None if word.contains('@') => (word.len() - word.trim_start_matches(|c: char| !c.is_ascii_alphanumeric()).len(), false),
            None => continue,
        };
        let mut end = word.len();
        // A sign at the end belongs to the sentence, and so does a bracket
        // that doesn't open in the address.
        while let Some(c) = word[from..end].chars().next_back() {
            let alone = |open: char| word[from..end].matches(c).count() > word[from..end].matches(open).count();
            let extra = matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '’' | '*' | '_') || (c == ')' && alone('(')) || (c == ']' && alone('['));
            if !extra {
                break;
            }
            end -= c.len_utf8();
        }
        let found = &word[from..end];
        if web {
            if found.len() > 8 && found.contains('.') {
                let address = if found.to_ascii_lowercase().starts_with("www.") { format!("https://{found}") } else { found.to_owned() };
                out.push((begin + from..begin + end, address));
            }
        } else if let Some((who, at_)) = found.split_once('@')
            && !who.is_empty()
            && at_.contains('.')
            && at_.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
            && who.bytes().all(|b| b.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(&b))
        {
            out.push((begin + from..begin + end, format!("mailto:{found}")));
        }
    }
    out
}

fn linked(line: &str, out: &mut String) {
    let mut at = 0;
    for (range, address) in links(line) {
        out.push_str(&escape(&line[at..range.start]));
        out.push_str(&format!("<a href=\"{}\">{}</a>", escape(&address), escape(&line[range.clone()])));
        at = range.end;
    }
    out.push_str(&escape(&line[at..]));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(s: &str) -> Cleaned {
        html(s, false)
    }

    #[test]
    fn what_goes() {
        let c = clean(
            r##"<!doctype html><html><head><title>x</title><base href="http://e/"><meta http-equiv="refresh" content="0;url=http://e/"><link rel=stylesheet href="http://e/a.css"><script>1</script></head>
            <body onload="a()"><!--[if mso]><p>Word</p><![endif]--><form action="http://e/"><input name=a><button>Go</button></form><iframe src="http://e/"></iframe>
            <a href="java&#115;cript:a()" onclick="b()">one</a> <a href="  jAva
script:a()">two</a> <a href="https://e.example/a?b=1&amp;c=2">three</a> <a href="#four">four</a> <a href="file:///etc/passwd">five</a><svg><a xlink:href="javascript:a()"><text>six</text></a></svg>
            <img src="x.png"><img srcset="http://e/1.png 2x" src="cid:a@b"></body></html>"##,
        );
        for no in ["script", "refresh", "a.css", "base", "Word", "<form", "<input", "iframe", "onload", "onclick", "srcset", "file:", "x.png", "title"] {
            assert!(!c.html.to_lowercase().contains(no), "{no} in {}", c.html);
        }
        for yes in ["<!doctype html>", "Go", "one", "two", r#"href="https://e.example/a?b=1&amp;c=2""#, r##"href="#four""##, r#"src="cid:a@b""#, "six"] {
            assert!(c.html.contains(yes), "{yes} in {}", c.html);
        }
        assert_eq!((c.remote, c.trackers, c.designed), (0, 0, false));
    }

    #[test]
    fn every_picture_asks_us() {
        let c = clean(
            r#"<style>@import "http://e/a.css"; td{background:URL( 'http://p.example/a.png' )} p{list-style:url(//p.example/b.png)}</style>
            <table background="http://p.example/c.png"><td style="background-image:url(&quot;https://p.example/d.png?a=1&amp;b=2&quot;)"><img src="HTTP://p.example/e.png"></td></table>
            <img src="http://p.example/f.png" width=1 height="1"><img src="https://p.example/wf/open?u=9"><img src="http://p.example/g.png" style="width: 1px; height:1px !important">"#,
        );
        assert_eq!((c.remote, c.trackers, c.designed), (8, 3, true));
        let bare = c.html.replace("olo-remote:", "");
        assert_eq!(c.html.matches("olo-remote:").count(), 5, "{}", c.html);
        assert_eq!(bare.to_lowercase().matches("p.example").count(), 5, "{bare}");
        assert!(!c.html.contains("import") && c.html.contains("olo-remote:https://p.example/d.png?a=1&amp;b=2"), "{}", c.html);
        // Cleaning it once more changes nothing.
        assert_eq!(clean(&c.html).html, c.html);
    }

    #[test]
    fn plain_mail_takes_the_look() {
        let mail = r##"<body bgcolor=white style="color:black"><p style="color:#1F497D;font-size:11pt">Blue</p><font color="gray">Grey</font><span style="background:white;color:windowtext">x</span></body>"##;
        let c = html(mail, false);
        assert!(!c.designed && !c.html.contains("black") && !c.html.contains("gray") && !c.html.contains("windowtext") && !c.html.contains("white"), "{}", c.html);
        assert!(c.html.contains("#1F497D;font-size:11pt"), "{}", c.html);
        let dark = html(mail, true).html;
        assert!(!dark.contains("1F497D") && dark.contains("font-size:11pt"), "{dark}");
        // A ground or a layout of its own keeps everything as it was.
        for own in
            [r##"<td bgcolor="#eeeeee"><p style="color:black">x</p>"##, r##"<table width=600><td style="color:#333">x</table>"##, "<style>.a{background-color:#123456}</style><p style='color:#000'>x"]
        {
            let c = html(own, true);
            assert!(c.designed && c.html.contains("color"), "{}", c.html);
        }
    }

    #[test]
    fn what_can_be_read_in_two_ways_is_shown_as_words() {
        let c = clean("<select><xmp><script>\"use strict\";</script></select>Hello");
        assert!(!c.html.contains("<script") && c.html.contains("mailroom_text"), "{}", c.html);
    }

    #[test]
    fn a_signature_written_as_html() {
        let s = signature(
            "<html><head><style>b{color:red}</style></head><body onload=x()><table><tr><td><img src=\"https://h.example/logo.png\" width=40><td><b>Sam</b><script>x()</script></table><img src=\"data:image/png;base64,AA==\"><img src=logo.png></body></html>",
        );
        assert_eq!((s.words, s.unseen, s.sheet), (false, 2, true), "{}", s.html);
        assert!(s.html.starts_with("<div class=\"mr-sign\">") && s.html.contains(".mr-sign b{color:red}") && s.html.contains("src=\"https://h.example/logo.png\""), "{}", s.html);
        assert!(!s.html.contains("script") && !s.html.contains("onload") && !s.html.contains(REMOTE), "{}", s.html);
        assert!(s.page.contains("color:red") && s.page.contains("src=\"olo-remote:https://h.example/logo.png\""), "{}", s.page);
        let s = signature("<b>Sam</b>");
        assert_eq!((s.html.as_str(), s.words, s.unseen, s.sheet), ("<div class=\"mr-sign\"><b>Sam</b></div>", false, 0, false));
        assert!(signature("<select><xmp><script>x</script></select>Sam").words);
        assert_eq!(signature(" \n"), Signed::default());
    }

    #[test]
    fn text_with_links_and_quotes() {
        let t = text("See (https://a.example/b_(c)?d=1&e). Or www.b.example, or mona@x.example!\n> old <b>\n>> older\nend", false);
        assert_eq!(
            t,
            "<div class=\"mailroom_text\">See (<a href=\"https://a.example/b_(c)?d=1&amp;e\">https://a.example/b_(c)?d=1&amp;e</a>). Or <a href=\"https://www.b.example\">www.b.example</a>, or <a href=\"mailto:mona@x.example\">mona@x.example</a>!<br><blockquote type=\"cite\">old &lt;b&gt;<br><blockquote type=\"cite\">older<br></blockquote></blockquote>end<br></div>"
        );
        assert!(links("a@b é@x.example mona@ http://x").is_empty());
    }
}
