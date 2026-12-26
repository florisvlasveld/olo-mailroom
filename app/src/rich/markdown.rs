//! A document as Markdown, for notes and for programs that read it: what a
//! browser shows of it is the same as what the mail showed.

use std::ops::Range;

use olo_kit::editor::cells;

use super::{
    doc::{Doc, List, MONOSPACE, Run, Style, list_number},
    html::same,
};

/// How far an item stands in for each list around it. (Four does for every
/// mark: a deeper item needs two under a dot, and three under a number.)
const DEEPER: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Block {
    Text,
    Heading(usize),
    /// How deep it is.
    Item(usize),
    /// More of an item, under its first line.
    Under(usize),
    Row,
    Code,
}

/// `under`: so many headings stand above it already.
pub fn markdown(doc: &Doc, under: usize) -> String {
    let paras = doc.paras();
    let empty = |i: usize| paras[i].row.is_none() && doc.text()[doc.para_range(i)].trim().is_empty();
    // (Where all of it is in letters of one width, that is no code.)
    let some_code = (0..paras.len()).any(|i| !empty(i) && !is_code(doc, i));
    let mut out = String::new();
    let mut last: Option<(Block, u8)> = None;
    let mut gap = false;
    let mut i = 0;
    while i < paras.len() {
        let p = &paras[i];
        if empty(i) {
            gap = true;
            i += 1;
            continue;
        }
        let here = last.filter(|l| l.1 == p.quote).map(|l| l.0);
        let block = if p.row.is_some() {
            Block::Row
        } else if some_code && is_code(doc, i) {
            Block::Code
        } else if p.list != List::None {
            let most = match here {
                Some(Block::Item(d) | Block::Under(d)) => d + 1,
                _ => 0,
            };
            Block::Item(usize::from(p.level).min(most))
        } else if let (Some(Block::Item(d) | Block::Under(d)), 1..) = (here, p.level) {
            Block::Under(d)
        } else {
            heading(doc, i).map_or(Block::Text, |n| Block::Heading((n + under).min(6)))
        };
        let quoted = "> ".repeat(usize::from(p.quote));
        if let Some((_, quote)) = last {
            let on = match (here, block) {
                // Lines that stand together stay lines.
                (Some(Block::Text), Block::Text) | (Some(Block::Item(_) | Block::Under(_)), Block::Under(_)) if !gap => Some("  "),
                (Some(Block::Item(_) | Block::Under(_)), Block::Item(_)) | (Some(Block::Row), Block::Row) => Some(""),
                _ => None,
            };
            match on {
                Some(end) => out.push_str(end),
                None => {
                    out.push('\n');
                    out.push_str("> ".repeat(usize::from(quote.min(p.quote))).trim_end());
                }
            }
            out.push('\n');
        }
        out.push_str(&quoted);
        match block {
            Block::Text => out.push_str(&line(&words(doc, doc.para_range(i), (false, some_code)))),
            Block::Heading(n) => out.push_str(&format!("{} {}", "#".repeat(n), words(doc, doc.para_range(i), (true, some_code)))),
            Block::Item(d) => {
                let mark = if p.list == List::Number { format!("{}.", list_number(paras, i)) } else { "-".to_owned() };
                out.push_str(&format!("{}{mark} {}", " ".repeat(d * DEEPER), line(&words(doc, doc.para_range(i), (false, some_code)))));
            }
            Block::Under(d) => out.push_str(&format!("{}{}", " ".repeat((d + 1) * DEEPER), line(&words(doc, doc.para_range(i), (false, some_code))))),
            Block::Row => out.push_str(&row(doc, i, (here != Some(Block::Row), some_code), &quoted)),
            Block::Code => {
                // It goes on over empty lines, to its last one.
                let end = (i..paras.len()).take_while(|k| paras[*k].quote == p.quote && paras[*k].row.is_none() && (empty(*k) || is_code(doc, *k))).filter(|k| !empty(*k)).last().unwrap_or(i);
                let lines: Vec<&str> = (i..=end).map(|k| doc.text()[doc.para_range(k)].trim_end()).collect();
                let mut fence = "```".to_owned();
                while lines.iter().any(|l| l.contains(&fence)) {
                    fence.push('`');
                }
                out.push_str(&fence);
                for l in lines.iter().chain([&fence.as_str()]) {
                    out.push('\n');
                    out.push_str(format!("{quoted}{l}").trim_end());
                }
                i = end;
            }
        }
        last = Some((block, p.quote));
        gap = false;
        i += 1;
    }
    out
}

/// What programs write above a mail that is passed on. (As `passed` in
/// page.js has it.)
const PASSED: &[&str] = &[
    "forwarded message",
    "begin forwarded",
    "doorgestuurd",
    "weitergeleitete",
    "weergeleitet",
    "reenviado",
    "message transféré",
    "messaggio inoltrato",
    "mensagem encaminhada",
    "пересылаемое",
    "пересланное",
    "転送",
    "전달된",
    "转发",
    "轉寄",
    "轉發",
    "फ़ॉरवर्ड",
    "vidarebefordrat",
    "videresendt",
];

/// The document without the quotation that it ends with, and without the line
/// that says whose it is. None: it doesn't end with one, is nothing else, or
/// passes on a mail that nobody here has.
pub fn without_quote(doc: &Doc) -> Option<Doc> {
    let paras = doc.paras();
    let said = |i: usize| !doc.text()[doc.para_range(i)].trim().is_empty();
    let own = (0..paras.len()).rev().find(|i| said(*i) && paras[*i].quote == 0)?;
    let quote = (own + 1..paras.len()).find(|i| said(*i))?;
    let passes = |i: usize| {
        let line = doc.text()[doc.para_range(i)].to_lowercase();
        PASSED.iter().any(|p| line.contains(p))
    };
    if passes(own) || passes(quote) {
        return None;
    }
    let names = doc.text()[doc.para_range(own)].trim_end().ends_with(':');
    let last = if names { (0..own).rev().find(|i| said(*i))? } else { own };
    let end = doc.para_range(last).end;
    let runs = doc.styles(0..end).map(|(r, s)| Run { len: r.len(), style: s.clone() }).collect();
    Some(Doc::with_paras(doc.text()[..end].to_owned(), Some(runs), Some(paras[..=last].to_vec())))
}

/// The styles of a part of the text, without those of spaces.
fn seen(doc: &Doc, r: Range<usize>) -> impl Iterator<Item = &Style> {
    doc.styles(r).filter(|(r, _)| !doc.text()[r.clone()].trim().is_empty()).map(|s| s.1)
}

fn is_code(doc: &Doc, i: usize) -> bool {
    let p = &doc.paras()[i];
    p.list == List::None && p.row.is_none() && seen(doc, doc.para_range(i)).all(|s| s.family == MONOSPACE && s.link.is_none() && s.picture.is_none())
}

/// A line that is larger than the text is a heading. The largest is 1.
fn heading(doc: &Doc, i: usize) -> Option<usize> {
    let r = doc.para_range(i);
    if doc.paras()[i].quote > 0 || r.len() > 200 {
        return None;
    }
    seen(doc, r)
        .map(|s| match s.size {
            _ if s.picture.is_some() => None,
            24.0.. => Some(1),
            18.0.. => Some(2),
            15.0.. if s.bold => Some(3),
            _ => None,
        })
        .reduce(|a, b| Some(a?.max(b?)))?
}

fn row(doc: &Doc, i: usize, (first, some_code): (bool, bool), quoted: &str) -> String {
    let (r, p) = (doc.para_range(i), &doc.paras()[i]);
    let all: Vec<String> = cells(&doc.text()[r.clone()]).into_iter().map(|(at, len)| words(doc, r.start + at..r.start + at + len, (false, some_code)).replace('|', "\\|")).collect();
    let said = |c: &[String]| format!("| {} |", c.join(" | "));
    let rule = said(&vec!["---".to_owned(); all.len()]);
    match (first, p.row.as_ref().is_some_and(|r| r.header)) {
        (true, true) => format!("{}\n{quoted}{rule}", said(&all)),
        // (A table has to have a header. This one has none, and says so.)
        (true, false) => format!("{}\n{quoted}{rule}\n{quoted}{}", said(&vec![String::new(); all.len()]), said(&all)),
        _ => said(&all),
    }
}

/// What would make something else of a line by how it begins. A person who
/// typed “- one” or “1. one” meant a list, so that stays one.
fn line(said: &str) -> String {
    let only = |c: char| !said.is_empty() && said.trim_end().chars().all(|x| x == c);
    let hashes = said.trim_start_matches('#');
    if said.starts_with('>') || only('-') || only('=') || said.starts_with("~~~") || (hashes.len() < said.len() && (hashes.is_empty() || hashes.starts_with(' '))) {
        return format!("\\{said}");
    }
    said.to_owned()
}

/// What Markdown can say of a look.
#[derive(Debug, Clone, PartialEq)]
struct Says {
    bold: bool,
    italic: bool,
    strikeout: bool,
    code: bool,
    picture: Option<String>,
}

/// The parts of a line that lead to the same place, or to none.
type Linked<'a> = (Option<&'a str>, Vec<(String, Says)>);

/// The words of one line. A heading is bold already.
fn words(doc: &Doc, r: Range<usize>, (is_heading, some_code): (bool, bool)) -> String {
    // (A link stays one, also with a bold word in it.)
    let mut links: Vec<Linked> = Vec::new();
    for (r, s) in doc.styles(r) {
        let said = doc.text()[r].replace('\t', " ");
        let says =
            Says { bold: s.bold && !is_heading, italic: s.italic, strikeout: s.strikeout, code: some_code && s.family == MONOSPACE, picture: s.picture.as_ref().map(|p| p.alt.trim().to_owned()) };
        let link = s.link.as_deref();
        if links.last().is_none_or(|l| l.0 != link) {
            links.push((link, Vec::new()));
        }
        let parts = &mut links.last_mut().expect("it was put there").1;
        match parts.last_mut() {
            Some(l) if l.1 == says && says.picture.is_none() => l.0.push_str(&said),
            _ => parts.push((said, says)),
        }
    }
    let mut out = String::new();
    for (link, parts) in links {
        let plain: String = parts.iter().map(|p| p.0.as_str()).collect();
        let said = match link.filter(|url| same(url, &plain)) {
            Some(url) => around(&plain, |_| format!("<{}>", url.trim_start_matches("mailto:"))),
            // (Pictures beside each other stay apart.)
            None => parts.iter().map(|(said, says)| dressed(said, says)).collect::<String>().replace("\\]\\[", "\\] \\["),
        };
        out.push_str(&match link {
            Some(url) if !same(url, &plain) => {
                let url = if url.contains([' ', '(', ')']) { format!("<{}>", url.replace(['<', '>'], "")) } else { url.to_owned() };
                around(&said, |s| format!("[{s}]({url})"))
            }
            _ => said,
        });
    }
    out.trim().to_owned()
}

fn dressed(said: &str, says: &Says) -> String {
    if let Some(alt) = &says.picture {
        return if alt.is_empty() { String::new() } else { format!("\\[{}\\]", escape(alt)) };
    }
    around(said, |core| {
        let mut s = if says.code {
            let fence = if core.contains('`') { ("`` ", " ``") } else { ("`", "`") };
            format!("{}{core}{}", fence.0, fence.1)
        } else {
            escape(core)
        };
        for (on, sign) in [(says.strikeout, "~~"), (says.italic, "*"), (says.bold, "**")] {
            if on {
                s = format!("{sign}{s}{sign}");
            }
        }
        s
    })
}

/// `with` on the words, and not on the space around them: a sign that closes
/// stands right after a word.
fn around(said: &str, with: impl Fn(&str) -> String) -> String {
    let core = said.trim();
    if core.is_empty() {
        return said.to_owned();
    }
    let from = said.len() - said.trim_start().len();
    format!("{}{}{}", &said[..from], with(core), &said[from + core.len()..])
}

/// Signs that say something in Markdown, as signs.
pub fn escape(said: &str) -> String {
    let mut out = String::new();
    let mut before = ' ';
    let mut rest = said.chars().peekable();
    while let Some(c) = rest.next() {
        let next = rest.peek().copied().unwrap_or(' ');
        let says = match c {
            '\\' | '*' | '`' | '[' | ']' | '<' => true,
            // (In the middle of a word it says nothing.)
            '_' => !(before.is_alphanumeric() && next.is_alphanumeric()),
            '~' => next == '~',
            '&' => next == '#' || next.is_alphabetic() && rest.clone().take(12).find(|c| !c.is_alphanumeric()) == Some(';'),
            _ => false,
        };
        if says {
            out.push('\\');
        }
        out.push(c);
        before = c;
    }
    out
}
