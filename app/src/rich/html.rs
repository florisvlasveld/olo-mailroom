//! A document as HTML for a mail, and as plain text.
//!
//! Mail programs drop style sheets and know few tags, so each look stands on
//! its own element, and what says nothing about its look says nothing: it
//! shows as the reader's own text.

use mailroom_engine::clean::escape;
use olo_kit::editor::{PICTURE, cells};

use super::doc::{Align, Doc, List, MONOSPACE, Para, Style, list_number};

const QUOTE: &str = "<blockquote style=\"margin:0 0 0 .8ex;border-left:2px solid #ccc;padding-left:1ex\">";

pub fn html(doc: &Doc) -> String {
    let mut out = String::new();
    let mut quotes = 0;
    // The lists that are open, numbered or not, the innermost last. An item
    // stays open until the next one, since a deeper list belongs in it.
    let mut lists: Vec<bool> = Vec::new();
    let mut table = false;
    for (i, p) in doc.paras().iter().enumerate() {
        let r = doc.para_range(i);
        if table && (p.row.is_none() || p.quote != quotes) {
            out.push_str("</table>");
            table = false;
        }
        let depth = if p.list == List::None || p.row.is_some() || p.quote != quotes { 0 } else { usize::from(p.level) + 1 };
        let numbered = p.list == List::Number;
        while lists.len() > depth || (depth > 0 && lists.len() == depth && lists.last() != Some(&numbered)) {
            out.push_str(if lists.pop() == Some(true) { "</li></ol>" } else { "</li></ul>" });
        }
        while quotes > p.quote {
            out.push_str("</blockquote>");
            quotes -= 1;
        }
        while quotes < p.quote {
            out.push_str(QUOTE);
            quotes += 1;
        }
        if let Some(row) = &p.row {
            if !table {
                out.push_str("<table cellspacing=\"0\" cellpadding=\"0\" style=\"border-collapse:collapse\">");
                table = true;
            }
            let found = cells(&doc.text()[r.clone()]);
            let total: f32 = row.columns.iter().sum();
            let shares = row.columns.len() == found.len() && total > 0.0;
            out.push_str("<tr>");
            for (k, (at, len)) in found.into_iter().enumerate() {
                let width = if shares { format!(";width:{:.0}%", row.columns[k] / total * 100.0) } else { String::new() };
                let head = if row.header { ";background:#f0f0f0;font-weight:bold;text-align:left" } else { "" };
                let tag = if row.header { "th" } else { "td" };
                out.push_str(&format!("<{tag} style=\"border:1px solid #999;padding:3px 6px;vertical-align:top{width}{head}\">"));
                let from = out.len();
                words(doc, r.start + at..r.start + at + len, &mut out);
                if out.len() == from {
                    out.push_str("<br>");
                }
                out.push_str(&format!("</{tag}>"));
            }
            out.push_str("</tr>");
            continue;
        }
        let align = match p.align {
            Align::Left => "",
            Align::Center => "text-align:center",
            Align::Right => "text-align:right",
            Align::Justify => "text-align:justify",
        };
        if p.list == List::None {
            let indent = if p.level > 0 { format!("margin-left:{}px", u32::from(p.level) * 40) } else { String::new() };
            let style = [align, &indent].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(";");
            out.push_str(&if style.is_empty() { "<div>".to_owned() } else { format!("<div style=\"{style}\">") });
        } else {
            let depth = usize::from(p.level) + 1;
            if lists.len() == depth {
                out.push_str("</li>");
            }
            while lists.len() < depth {
                // (An item only to hold a deeper list has no mark.)
                if !lists.is_empty() && out.ends_with("0\">") {
                    out.push_str("<li style=\"list-style:none\">");
                }
                out.push_str(&format!("<{} style=\"margin-top:0;margin-bottom:0\">", if numbered { "ol" } else { "ul" }));
                lists.push(numbered);
            }
            out.push_str(&if align.is_empty() { "<li>".to_owned() } else { format!("<li style=\"{align}\">") });
        }
        if r.is_empty() {
            out.push_str("<br>");
        } else {
            words(doc, r, &mut out);
        }
        if p.list == List::None {
            out.push_str("</div>");
        }
    }
    if table {
        out.push_str("</table>");
    }
    while let Some(numbered) = lists.pop() {
        out.push_str(if numbered { "</li></ol>" } else { "</li></ul>" });
    }
    (0..quotes).for_each(|_| out.push_str("</blockquote>"));
    out
}

fn words(doc: &Doc, r: std::ops::Range<usize>, out: &mut String) {
    // (A space at either end, and more than one, would be lost.)
    let mut before = ' ';
    let end = r.end;
    for (r, s) in doc.styles(r) {
        let text = &doc.text()[r.clone()];
        if let Some(p) = &s.picture {
            for c in text.chars().filter(|c| *c == PICTURE) {
                before = c;
                out.push_str(&format!("<img src=\"cid:{}\" width=\"{}\" height=\"{}\" alt=\"{}\">", escape(&p.cid), p.width.round(), p.height.round(), escape(&p.alt)));
            }
            continue;
        }
        let (open, close) = tags(s);
        out.push_str(&open);
        for (k, c) in text.char_indices() {
            match c {
                ' ' if before == ' ' || r.start + k + 1 == end => out.push_str("&nbsp;"),
                '\t' => out.push_str("<span style=\"white-space:pre\">\t</span>"),
                c => out.push_str(&escape(c.encode_utf8(&mut [0; 4]))),
            }
            before = c;
        }
        out.push_str(&close);
    }
}

fn tags(s: &Style) -> (String, String) {
    let mut css = Vec::new();
    if s.family == MONOSPACE {
        css.push("font-family:monospace".to_owned());
    } else if !s.family.is_empty() {
        css.push(format!("font-family:'{}',sans-serif", s.family.replace(['\'', '"', '<', '>', '&', ';'], "")));
    }
    if s.size != super::doc::DEFAULT_SIZE {
        css.push(format!("font-size:{}px", s.size));
    }
    if let Some([r, g, b]) = s.color {
        css.push(format!("color:#{r:02x}{g:02x}{b:02x}"));
    }
    let (mut open, mut close) = (String::new(), String::new());
    let mut put = |o: String, tag: &str| {
        open.push_str(&o);
        close.insert_str(0, &format!("</{tag}>"));
    };
    if let Some(url) = &s.link {
        put(format!("<a href=\"{}\">", escape(url)), "a");
    }
    if !css.is_empty() {
        put(format!("<span style=\"{}\">", css.join(";")), "span");
    }
    for (on, tag) in [(s.bold, "b"), (s.italic, "i"), (s.underline, "u"), (s.strikeout, "s")] {
        if on {
            put(format!("<{tag}>"), tag);
        }
    }
    (open, close)
}

/// The words alone, for whoever reads mail without HTML.
pub fn plain(doc: &Doc) -> String {
    let mut out = String::new();
    for (i, p) in doc.paras().iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let from = out.len();
        out.push_str(&">".repeat(usize::from(p.quote)));
        if p.quote > 0 {
            out.push(' ');
        }
        mark(doc.paras(), i, p, &mut out);
        let r = doc.para_range(i);
        let row = p.row.is_some();
        for (r, s) in doc.styles(r) {
            let text = &doc.text()[r];
            match (&s.picture, &s.link) {
                (Some(pic), _) => out.push_str(&if pic.alt.is_empty() { String::new() } else { format!("[{}]", pic.alt) }),
                (None, Some(url)) if !same(url, text) => out.push_str(&format!("{text} <{url}>")),
                _ if row => out.push_str(&text.replace('\t', " | ")),
                _ => out.push_str(text),
            }
        }
        let end = out[from..].trim_end().len();
        out.truncate(from + end);
    }
    out
}

fn mark(paras: &[Para], i: usize, p: &Para, out: &mut String) {
    if p.row.is_some() {
        return;
    }
    out.push_str(&"  ".repeat(usize::from(p.level)));
    match p.list {
        List::None => {}
        List::Bullet => out.push_str("- "),
        List::Number => out.push_str(&format!("{}. ", list_number(paras, i))),
    }
}

/// The text of a link says where it goes.
pub(super) fn same(url: &str, text: &str) -> bool {
    let bare = |s: &str| s.trim().trim_start_matches("mailto:").trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/').to_lowercase();
    bare(url) == bare(text)
}
