//! HTML as a document: a draft that another program began, the original of
//! an answer that the person wants to cut in, and what is pasted.
//!
//! It keeps what the person can change here: words and how they look,
//! lists, quotations, links, pictures of the mail itself, and tables of
//! words. What only places things on a page goes.

use std::collections::HashMap;

use mailroom_engine::{
    Rgb,
    clean::{colour, decode, links},
};
use olo_kit::editor::PICTURE;

use super::doc::{Align, DEFAULT_SIZE, Doc, List, MAX_LEVEL, MONOSPACE, Para, Picture, Row, Run, Style};

/// More than this of a page isn't read.
const LONGEST: usize = 2 << 20;
/// Deeper elements are read as if they stood at this depth.
const DEEPEST: usize = 120;

#[derive(Debug, Default)]
struct Node {
    /// Empty for words.
    tag: String,
    words: String,
    with: HashMap<String, String>,
    inside: Vec<Node>,
}

const ALONE: [&str; 14] = ["br", "img", "hr", "meta", "link", "input", "area", "base", "col", "embed", "source", "track", "wbr", "param"];
const UNSEEN: [&str; 9] = ["head", "style", "script", "title", "template", "noscript", "object", "svg", "colgroup"];
const BLOCKS: [&str; 30] = [
    "html",
    "body",
    "div",
    "p",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "li",
    "dl",
    "dt",
    "dd",
    "blockquote",
    "pre",
    "table",
    "tbody",
    "thead",
    "tfoot",
    "tr",
    "td",
    "th",
    "center",
    "section",
    "article",
    "header",
    "footer",
];

/// `html` as a document. `keep` says whether a picture of this name comes
/// along, and its size.
pub fn read(html: &str, keep: &dyn Fn(&str) -> Option<(f32, f32)>) -> Doc {
    let html = &html[..html.floor_char_boundary(LONGEST)];
    let page = tree(html);
    let mut w = Writer { text: String::new(), runs: Vec::new(), paras: Vec::new(), line: Line::default(), gap: false, keep };
    w.nodes(&page, &Look::default());
    w.end();
    // (Room at the ends says nothing.)
    while w.paras.last().is_some_and(|p| *p == Para::default()) && w.text.ends_with('\n') {
        w.text.pop();
        w.paras.pop();
        if let Some(r) = w.runs.last_mut() {
            r.len -= 1;
        }
    }
    Doc::with_paras(w.text, Some(w.runs), Some(w.paras))
}

/// Words alone as a document, with their quotations.
pub fn words(text: &str) -> Doc {
    let mut paras = Vec::new();
    let mut lines = Vec::new();
    for l in text.lines() {
        let (mut quote, mut rest) = (0, l);
        while let Some(r) = rest.strip_prefix('>') {
            quote += 1;
            rest = r.strip_prefix(' ').unwrap_or(r);
        }
        paras.push(Para { quote: quote.min(MAX_LEVEL), ..Para::default() });
        lines.push(rest);
    }
    let text = lines.join("\n");
    let mut doc = Doc::with_paras(text, None, Some(paras));
    let found: Vec<_> = (0..doc.paras().len())
        .flat_map(|i| {
            let r = doc.para_range(i);
            links(&doc.text()[r.clone()]).into_iter().map(move |(l, url)| (r.start + l.start..r.start + l.end, url)).collect::<Vec<_>>()
        })
        .collect();
    for (r, url) in found {
        doc.restyle(r, 0..0, |s| s.link = Some(url.clone()));
    }
    Doc::read(&doc.keep())
}

/// The page's elements. Tags that were never closed are closed where a
/// browser would.
fn tree(html: &str) -> Vec<Node> {
    let mut open: Vec<Node> = vec![Node::default()];
    let close = |open: &mut Vec<Node>| {
        if let Some(n) = open.pop().filter(|_| !open.is_empty()) {
            open.last_mut().expect("the page").inside.push(n);
        }
    };
    let mut rest = html;
    while !rest.is_empty() {
        let Some(at) = rest.find('<') else {
            say(&mut open, rest);
            break;
        };
        say(&mut open, &rest[..at]);
        rest = &rest[at..];
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.find("-->").map_or("", |e| &r[e + 3..]);
            continue;
        }
        let after = &rest[1..];
        if after.starts_with(['!', '?']) {
            rest = after.find('>').map_or("", |e| &after[e + 1..]);
            continue;
        }
        let closing = after.starts_with('/');
        let body = after.strip_prefix('/').unwrap_or(after);
        if !body.starts_with(|c: char| c.is_ascii_alphabetic()) {
            say(&mut open, "<");
            rest = after;
            continue;
        }
        let len = body.find(|c: char| c.is_whitespace() || c == '>' || c == '/').unwrap_or(body.len());
        let tag = body[..len].to_ascii_lowercase();
        let (with, left) = attributes(&body[len..]);
        rest = left;
        if closing {
            // (A closing tag for nothing that is open closes nothing.)
            let fence = |t: &str| matches!(t, "table" | "td" | "th") && !matches!(tag.as_str(), "table" | "tr" | "tbody" | "thead" | "tfoot" | "td" | "th" | "body" | "html");
            let found = open.iter().enumerate().skip(1).rev().take_while(|(_, n)| !fence(&n.tag)).find(|(_, n)| n.tag == tag).map(|(i, _)| i);
            if let Some(i) = found {
                while open.len() > i {
                    close(&mut open);
                }
            }
            continue;
        }
        // Words of these aren't HTML.
        if matches!(tag.as_str(), "style" | "script" | "title" | "textarea") {
            let end = format!("</{tag}");
            rest = find_tag(rest, &end).map_or("", |e| rest[e..].find('>').map_or("", |g| &rest[e + g + 1..]));
            continue;
        }
        let shut: &[&str] = match tag.as_str() {
            "li" => &["li"],
            "dt" | "dd" => &["dt", "dd"],
            "td" | "th" => &["td", "th"],
            "tr" => &["td", "th", "tr"],
            "tbody" | "thead" | "tfoot" => &["td", "th", "tr", "tbody", "thead", "tfoot"],
            t if BLOCKS.contains(&t) => &["p"],
            _ => &[],
        };
        let wall: &[&str] = match tag.as_str() {
            "li" => &["ul", "ol"],
            _ => &["table", "blockquote", "div"],
        };
        while let Some(i) = open.iter().enumerate().skip(1).rev().take_while(|(_, n)| !wall.contains(&n.tag.as_str())).find(|(_, n)| shut.contains(&n.tag.as_str())).map(|(i, _)| i) {
            while open.len() > i {
                close(&mut open);
            }
        }
        let node = Node { tag, with, ..Node::default() };
        if ALONE.contains(&node.tag.as_str()) || open.len() > DEEPEST {
            open.last_mut().expect("the page").inside.push(node);
        } else {
            open.push(node);
        }
    }
    while open.len() > 1 {
        close(&mut open);
    }
    open.pop().map(|n| n.inside).unwrap_or_default()
}

fn find_tag(s: &str, tag: &str) -> Option<usize> {
    s.char_indices().filter(|(_, c)| *c == '<').map(|(i, _)| i).find(|&i| s.get(i..i + tag.len()).is_some_and(|t| t.eq_ignore_ascii_case(tag)))
}

fn say(open: &mut [Node], words: &str) {
    if !words.is_empty() {
        open.last_mut().expect("the page").inside.push(Node { words: decode(words), ..Node::default() });
    }
}

/// The attributes of a tag, and what follows it.
fn attributes(s: &str) -> (HashMap<String, String>, &str) {
    let mut out = HashMap::new();
    let mut rest = s;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        if rest.is_empty() {
            return (out, "");
        }
        if let Some(r) = rest.strip_prefix('>') {
            return (out, r);
        }
        let len = rest.char_indices().skip(1).find(|(_, c)| c.is_whitespace() || matches!(c, '=' | '>' | '/')).map_or(rest.len(), |(i, _)| i);
        let name = rest[..len].to_ascii_lowercase();
        rest = rest[len..].trim_start();
        let mut value = "";
        if let Some(r) = rest.strip_prefix('=') {
            let r = r.trim_start();
            if let Some(q) = r.chars().next().filter(|c| matches!(c, '"' | '\'')) {
                let end = r[1..].find(q).map_or(r.len(), |e| e + 1);
                value = &r[1..end];
                rest = r.get(end + 1..).unwrap_or("");
            } else {
                let end = r.find(|c: char| c.is_whitespace() || c == '>').unwrap_or(r.len());
                value = &r[..end];
                rest = &r[end..];
            }
        }
        out.entry(name).or_insert_with(|| decode(value));
    }
}

/// How what stands inside an element looks and is set.
#[derive(Clone, Default)]
struct Look {
    style: Style,
    para: Para,
    /// The lists it is in: numbered or not.
    lists: Vec<bool>,
    /// Spaces and line ends count.
    pre: bool,
}

#[derive(Default)]
struct Line {
    text: String,
    runs: Vec<Run>,
    para: Para,
    /// A list's item that hasn't had its line yet.
    item: bool,
}

struct Writer<'a> {
    text: String,
    runs: Vec<Run>,
    paras: Vec<Para>,
    line: Line,
    /// Room is to be kept before the next line.
    gap: bool,
    keep: &'a dyn Fn(&str) -> Option<(f32, f32)>,
}

impl Writer<'_> {
    fn nodes(&mut self, nodes: &[Node], look: &Look) {
        for n in nodes {
            self.node(n, look);
        }
    }

    fn node(&mut self, n: &Node, look: &Look) {
        if n.tag.is_empty() {
            return self.words(&n.words, look);
        }
        if UNSEEN.contains(&n.tag.as_str()) || n.with.contains_key("hidden") {
            return;
        }
        let css = declarations(n.with.get("style").map_or("", String::as_str));
        if css.get("display").is_some_and(|v| v == "none") {
            return;
        }
        let mut inner = look.clone();
        dress(&mut inner, n, &css);
        match n.tag.as_str() {
            "br" => return self.next(look),
            "hr" => {
                self.end();
                return self.gap = !self.paras.is_empty();
            }
            "img" => return self.picture(n, &inner),
            "table" => return self.table(n, &inner),
            _ => {}
        }
        if !BLOCKS.contains(&n.tag.as_str()) && css.get("display").is_none_or(|d| d != "block") {
            return self.nodes(&n.inside, &inner);
        }
        // Paragraphs have room around them, unless they say otherwise. (Word
        // says it in its style sheet.)
        let none = |side: &str| css.get(side).or(css.get("margin")).is_some_and(|m| m.starts_with('0'));
        let word = n.with.get("class").is_some_and(|c| c.contains("Mso"));
        let roomy = matches!(n.tag.as_str(), "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "pre" | "dl") || (matches!(n.tag.as_str(), "ul" | "ol") && look.lists.is_empty());
        let room = |side: &str| roomy && !word && !none(side);
        self.end();
        self.gap |= room("margin-top") && !self.paras.is_empty();
        if n.tag == "li" {
            self.line.item = true;
        }
        self.line.para = inner.para.clone();
        self.nodes(&n.inside, &inner);
        if n.tag == "li" && self.line.item && !n.inside.iter().any(|c| matches!(c.tag.as_str(), "ul" | "ol")) {
            // An empty item is one all the same.
            self.next(&inner);
        }
        self.end();
        self.line.item = false;
        self.line.para = look.para.clone();
        self.gap |= room("margin-bottom");
    }

    fn words(&mut self, words: &str, look: &Look) {
        if look.pre {
            for (i, l) in words.split('\n').enumerate() {
                if i > 0 {
                    self.next(look);
                }
                self.put(l.trim_end_matches('\r'), &look.style, look);
            }
            return;
        }
        let mut out = String::new();
        for c in words.chars() {
            if matches!(c, ' ' | '\n' | '\t' | '\r' | '\u{c}') {
                let before = out.chars().next_back().or_else(|| self.line.text.chars().next_back());
                if before.is_some_and(|b| b != ' ') {
                    out.push(' ');
                }
            } else if !matches!(c, '\u{200b}' | '\u{feff}' | '\u{ad}' | PICTURE) {
                out.push(c);
            }
        }
        self.put(&out, &look.style, look);
    }

    fn put(&mut self, words: &str, style: &Style, look: &Look) {
        if words.is_empty() {
            return;
        }
        if self.line.text.is_empty() {
            self.line.para = look.para.clone();
        }
        self.line.text.push_str(words);
        self.line.runs.push(Run { len: words.len(), style: style.clone() });
    }

    /// The line ends here, if there is one.
    fn end(&mut self) {
        if !self.line.text.is_empty() {
            self.push();
        }
    }

    /// The line ends here, also when nothing is on it.
    fn next(&mut self, look: &Look) {
        if self.line.text.is_empty() {
            self.line.para = look.para.clone();
        }
        self.push();
    }

    fn push(&mut self) {
        let para = self.line.para.clone();
        let line = std::mem::replace(&mut self.line, Line { para, ..Line::default() });
        if std::mem::take(&mut self.gap) && self.paras.last().is_some_and(|_| !self.text.ends_with("\n\n")) {
            self.write("", Vec::new(), Para { quote: line.para.quote.min(self.paras.last().map_or(0, |p| p.quote)), ..Para::default() });
        }
        let mut para = line.para;
        if para.list != List::None && !line.item {
            // More lines of an item stand under its words.
            para.list = List::None;
            para.level = (para.level + 1).min(MAX_LEVEL);
        }
        let (mut text, mut runs) = (line.text, line.runs);
        // (Hard spaces become plain ones, which are a byte shorter.)
        let mut at = 0;
        for r in &mut runs {
            let hard = text[at..at + r.len].matches('\u{a0}').count();
            at += r.len;
            r.len -= hard;
        }
        text = text.replace('\u{a0}', "\u{1}");
        if text.ends_with(' ') {
            text.pop();
            if let Some(r) = runs.last_mut() {
                r.len -= 1;
            }
        }
        // (A hard space alone on a line only gives it its height.)
        if text == "\u{1}" {
            text.clear();
            runs.clear();
        }
        self.write(&text.replace('\u{1}', " "), runs, para);
    }

    fn write(&mut self, text: &str, runs: Vec<Run>, para: Para) {
        if !self.paras.is_empty() {
            self.text.push('\n');
            // (A line's end looks as its line does, and is no link.)
            let style = self.runs.last().map_or_else(Style::default, |r| Style { link: None, picture: None, ..r.style.clone() });
            self.runs.push(Run { len: 1, style });
        }
        self.text.push_str(text);
        self.runs.extend(runs);
        self.paras.push(para);
    }

    fn picture(&mut self, n: &Node, look: &Look) {
        let Some(cid) = n.with.get("src").and_then(|s| s.strip_prefix("cid:")) else { return };
        let Some((w, h)) = (self.keep)(cid) else { return };
        let side = |k: &str| n.with.get(k).and_then(|v| v.trim_end_matches("px").parse::<f32>().ok()).filter(|v| *v >= 1.0);
        let (w, h) = match (side("width"), side("height")) {
            (Some(w), Some(h)) => (w, h),
            (Some(to), None) => (to, h * to / w.max(1.0)),
            (None, Some(to)) => (w * to / h.max(1.0), to),
            (None, None) => (w, h),
        };
        let style = Style { picture: Some(Picture { cid: cid.to_owned(), width: w, height: h, alt: n.with.get("alt").cloned().unwrap_or_default() }), link: None, ..look.style.clone() };
        self.put(PICTURE.encode_utf8(&mut [0; 4]), &style, look);
    }

    /// A table of words stays one. A table that only places things becomes
    /// what is in it, one after another.
    fn table(&mut self, n: &Node, look: &Look) {
        let mut rows: Vec<&Node> = Vec::new();
        for c in &n.inside {
            match c.tag.as_str() {
                "tr" => rows.push(c),
                "tbody" | "thead" | "tfoot" => rows.extend(c.inside.iter().filter(|r| r.tag == "tr")),
                _ => {}
            }
        }
        let cells = |r: &Node| -> Vec<usize> { r.inside.iter().enumerate().filter(|(_, c)| matches!(c.tag.as_str(), "td" | "th")).map(|(i, _)| i).collect() };
        let columns = rows.first().map_or(0, |r| cells(r).len());
        // (A logo beside a name: without the logo that is the name alone.)
        let logo = rows.len() == 1 && cells(rows[0]).iter().any(|&i| only_pictures(&rows[0].inside[i]));
        let words = columns > 1 && !logo && rows.iter().all(|r| cells(r).len() == columns && cells(r).iter().all(|&i| one_line(&r.inside[i])));
        self.end();
        if !words {
            for r in rows {
                for i in cells(r) {
                    let mut inner = look.clone();
                    dress(&mut inner, &r.inside[i], &declarations(r.inside[i].with.get("style").map_or("", String::as_str)));
                    self.line.para = inner.para.clone();
                    self.nodes(&r.inside[i].inside, &inner);
                    self.end();
                }
            }
            return;
        }
        for r in rows {
            let header = cells(r).iter().all(|&i| r.inside[i].tag == "th");
            let para = Para { quote: look.para.quote, row: Some(Row { columns: Vec::new(), header }), ..Para::default() };
            self.line = Line { para: para.clone(), ..Line::default() };
            for (k, i) in cells(r).into_iter().enumerate() {
                let mut inner = look.clone();
                dress(&mut inner, &r.inside[i], &declarations(r.inside[i].with.get("style").map_or("", String::as_str)));
                inner.para = para.clone();
                inner.style.bold &= !header;
                if k > 0 {
                    // (No space before a tab, which ends its cell.)
                    if self.line.text.ends_with(' ') {
                        self.line.text.pop();
                        self.line.runs.last_mut().expect("the space").len -= 1;
                    }
                    self.line.text.push('\t');
                    self.line.runs.push(Run { len: 1, style: look.style.clone() });
                }
                for c in &r.inside[i].inside {
                    self.cell(c, &inner);
                }
            }
            self.line.para = para;
            self.push();
        }
    }

    /// The words of a cell, all on one line.
    fn cell(&mut self, n: &Node, look: &Look) {
        match n.tag.as_str() {
            "" => {
                let start = self.line.text.is_empty() || self.line.text.ends_with('\t');
                let words = n.words.replace('\t', " ");
                self.words(if start { words.trim_start() } else { &words }, look);
            }
            "br" => {}
            "img" => self.picture(n, look),
            _ => {
                let mut inner = look.clone();
                dress(&mut inner, n, &declarations(n.with.get("style").map_or("", String::as_str)));
                inner.para = look.para.clone();
                for c in &n.inside {
                    self.cell(c, &inner);
                }
            }
        }
    }
}

/// Nothing but pictures from the internet, which don't come along.
fn only_pictures(n: &Node) -> bool {
    fn all(n: &Node, seen: &mut bool) -> bool {
        match n.tag.as_str() {
            "" => n.words.trim().is_empty(),
            "img" => {
                *seen = true;
                n.with.get("src").is_none_or(|s| !s.starts_with("cid:"))
            }
            _ => n.inside.iter().all(|c| all(c, seen)),
        }
    }
    let mut seen = false;
    all(n, &mut seen) && seen
}

/// A cell that shows one line of words.
fn one_line(n: &Node) -> bool {
    fn lines(n: &Node, blocks: &mut usize) -> bool {
        n.inside.iter().enumerate().all(|(i, c)| match c.tag.as_str() {
            "" => true,
            // (One at the end shows nothing.)
            "br" => i + 1 == n.inside.len(),
            "table" | "ul" | "ol" | "blockquote" | "pre" | "hr" => false,
            t => {
                *blocks += usize::from(BLOCKS.contains(&t));
                *blocks < 2 && lines(c, blocks)
            }
        })
    }
    lines(n, &mut 0)
}

fn declarations(css: &str) -> HashMap<String, String> {
    css.split(';')
        .filter_map(|d| {
            let (k, v) = d.split_once(':')?;
            let v = v.trim().trim_end_matches("!important").trim();
            // (A family's name keeps its capitals.)
            let k = k.trim().to_ascii_lowercase();
            let v = if k == "font-family" { v.to_owned() } else { v.to_ascii_lowercase() };
            Some((k, v))
        })
        .collect()
}

fn dress(look: &mut Look, n: &Node, css: &HashMap<String, String>) {
    let s = &mut look.style;
    match n.tag.as_str() {
        "b" | "strong" | "th" => s.bold = true,
        "i" | "em" | "cite" | "address" => s.italic = true,
        "u" | "ins" => s.underline = true,
        "s" | "strike" | "del" => s.strikeout = true,
        "code" | "tt" | "kbd" | "samp" => s.family = MONOSPACE.into(),
        "pre" => {
            s.family = MONOSPACE.into();
            look.pre = true;
        }
        "h1" => (s.size, s.bold) = (24.0, true),
        "h2" => (s.size, s.bold) = (18.0, true),
        "h3" => (s.size, s.bold) = (15.0, true),
        "h4" | "h5" | "h6" => s.bold = true,
        "center" => look.para.align = Align::Center,
        "blockquote" => {
            // (Older programs indent with quotations that have no line.)
            if css.get("border").is_some_and(|b| b.starts_with("none")) && !n.with.contains_key("type") && !n.with.get("class").is_some_and(|c| c.contains("quote")) {
                look.para.level = (look.para.level + 1).min(MAX_LEVEL);
            } else {
                look.para.quote = (look.para.quote + 1).min(MAX_LEVEL);
            }
        }
        "ul" | "ol" => {
            look.lists.push(n.tag == "ol");
            look.para.list = if n.tag == "ol" { List::Number } else { List::Bullet };
            look.para.level = (look.lists.len() as u8 - 1).min(MAX_LEVEL);
        }
        "a" => {
            if let Some(url) = n.with.get("href").map(|h| h.trim()).filter(|h| h.starts_with("http://") || h.starts_with("https://") || h.starts_with("mailto:") || h.starts_with("tel:")) {
                s.link = Some(url.to_owned());
            }
        }
        "font" => {
            if let Some(f) = n.with.get("face") {
                family(s, f);
            }
            if let Some(c) = n.with.get("color") {
                ink(s, c);
            }
            if let Some(k) = n.with.get("size").and_then(|k| k.trim().parse::<i32>().ok()) {
                s.size = [9.0, 11.0, DEFAULT_SIZE, 15.0, 18.0, 24.0, 32.0][(k - 1).clamp(0, 6) as usize];
            }
        }
        _ => {}
    }
    // (Outside a list its items are items too.)
    if n.tag == "li" && look.lists.is_empty() {
        look.para.list = List::Bullet;
    }
    match css.get("text-align").map(String::as_str).or(n.with.get("align").map(String::as_str).filter(|_| BLOCKS.contains(&n.tag.as_str()) && n.tag != "table")) {
        Some("center") => look.para.align = Align::Center,
        Some("right" | "end") => look.para.align = Align::Right,
        Some("justify") => look.para.align = Align::Justify,
        Some("left" | "start") => look.para.align = Align::Left,
        _ => {}
    }
    match css.get("white-space").map(String::as_str) {
        Some("pre" | "pre-wrap" | "pre-line" | "break-spaces") => look.pre = true,
        Some("normal" | "nowrap") => look.pre = false,
        _ => {}
    }
    if let Some(m) = css.get("margin-left").and_then(|m| m.trim_end_matches("px").parse::<f32>().ok()).filter(|m| *m >= 30.0 && n.tag == "div") {
        look.para.level = (look.para.level + (m / 40.0).round() as u8).min(MAX_LEVEL);
    }
    let s = &mut look.style;
    if let Some(w) = css.get("font-weight") {
        s.bold = matches!(w.as_str(), "bold" | "bolder") || w.parse::<u32>().is_ok_and(|w| w >= 600);
    }
    if let Some(f) = css.get("font-style") {
        s.italic = f.starts_with("italic") || f.starts_with("oblique");
    }
    if let Some(d) = css.get("text-decoration").or(css.get("text-decoration-line")) {
        s.underline |= d.contains("underline") && s.link.is_none();
        s.strikeout |= d.contains("line-through");
    }
    if let Some(f) = css.get("font-family") {
        family(s, f);
    }
    if let Some(c) = css.get("color") {
        ink(s, c);
    }
    if let Some(z) = css.get("font-size") {
        s.size = size(z, s.size);
    }
}

/// A family that says something. (What mail programs write for their usual
/// text says nothing, and `sans-serif` alone neither.)
fn family(s: &mut Style, said: &str) {
    let first = said.split(',').next().unwrap_or("").trim().trim_matches(['"', '\'']).trim();
    s.family = match first.to_lowercase().as_str() {
        "" | "arial" | "helvetica" | "helvetica neue" | "sans-serif" | "inherit" | "initial" | "calibri" | "aptos" | "segoe ui" | "system-ui" | "-apple-system" | "verdana" | "tahoma" => String::new(),
        "monospace" | "courier" | "courier new" | "consolas" | "menlo" | "monaco" => MONOSPACE.into(),
        _ => first.to_owned(),
    };
}

/// A colour that says something: near black is the usual text.
fn ink(s: &mut Style, said: &str) {
    let said = said.trim().to_ascii_lowercase();
    match colour(&said) {
        Some(Rgb(r, g, b)) => s.color = (r.max(g).max(b) > 0x40).then_some([r, g, b]),
        None if matches!(said.as_str(), "initial" | "windowtext" | "canvastext") => s.color = None,
        None => {}
    }
    // (A link's own blue is the link's.)
    if s.link.is_some() && s.color.is_some_and(|[r, _, b]| b > 0x90 && r < 0x60) {
        s.color = None;
    }
}

/// Sizes near a program's usual text are the usual size.
fn size(said: &str, now: f32) -> f32 {
    let number = |unit: &str| said.strip_suffix(unit).and_then(|n| n.trim().parse::<f32>().ok());
    let px = if let Some(n) = number("rem") {
        n * 16.0
    } else if let Some(n) = number("em") {
        return snap(now * n);
    } else if let Some(n) = number("%") {
        return snap(now * n / 100.0);
    } else if let Some(n) = number("pt") {
        n * 4.0 / 3.0
    } else if let Some(n) = number("px") {
        n
    } else {
        return match said {
            "xx-small" => 9.0,
            "x-small" => 11.0,
            "small" | "medium" | "initial" => DEFAULT_SIZE,
            "large" => 18.0,
            "x-large" => 24.0,
            "xx-large" => 32.0,
            "smaller" => snap(now / 1.2),
            "larger" => snap(now * 1.2),
            _ => now,
        };
    };
    snap(px)
}

fn snap(px: f32) -> f32 {
    if (12.5..=16.5).contains(&px) { DEFAULT_SIZE } else { px.clamp(6.0, 96.0).round() }
}
