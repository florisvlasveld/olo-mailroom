//! The text of a letter in the kit's editor: what the editor may do with
//! the document, and how high the text is.

use std::{collections::HashMap, ops::Range};

use olo_kit::{
    ClipboardEntry, ClipboardItem, Hsla, clipboard,
    editor::{self, Document, EditKey, Laid, Paragraph, Params, Span},
    style, theme,
};

use crate::{
    begin::Drawn,
    marks,
    rich::{
        self, Doc,
        doc::{self, List, Para},
        table,
    },
    sizes::sized,
};

/// Something on the clipboard that is more than text. It is put in once it
/// has been read.
pub enum Pasted {
    Picture(Vec<u8>),
    Html,
}

pub struct Text<'a> {
    pub doc: &'a mut Doc,
    pub pictures: &'a HashMap<String, Drawn>,
    pub pasted: &'a mut Option<Pasted>,
    /// The width there is, in points.
    pub room: f32,
}

/// The colour of a link in a text.
pub fn link() -> Hsla {
    let p = theme::palette();
    style::c(marks::accent(&p, p.document_background))
}

/// How much larger a text shows than the sizes that it names: Mailroom's
/// own size is what a mail that names none is read in.
pub fn grow() -> f32 {
    sized().plain() / doc::DEFAULT_SIZE
}

/// Keeps a picture within the text's width.
fn within((w, h): (f32, f32), room: f32) -> (f32, f32) {
    if w > room && room > 8.0 { (room, (h * room / w).max(1.0)) } else { (w, h) }
}

impl Document for Text<'_> {
    fn text(&self) -> &str {
        self.doc.text()
    }

    fn spans(&mut self, range: Range<usize>, out: &mut Vec<Span>) {
        let from = out.len();
        self.doc.spans(range, &mut rich::font, link(), grow(), out);
        for s in &mut out[from..] {
            s.picture = s.picture.map(|p| within(p, self.room));
        }
    }

    fn paragraph(&mut self, range: Range<usize>) -> Paragraph {
        let p = theme::palette();
        let bar = style::c(olo_theme::mix(p.document_background, p.document_text, 0.3));
        let mut f = self.doc.format(self.doc.para_index(range.start), bar);
        for (at, pic) in self.doc.pictures_in(range) {
            let image = self.pictures.get(&pic.cid).map(|d| d.image.clone());
            f.pictures.push((at, editor::Picture { image, size: within((pic.width, pic.height), self.room) }));
        }
        f
    }

    fn replace(&mut self, range: Range<usize>, text: &str, selection: Range<usize>) {
        self.doc.edit(range, text, selection);
        self.doc.name_next(None);
    }

    fn copied(&mut self, range: Range<usize>) {
        self.doc.copied(range);
    }

    fn set_columns(&mut self, range: Range<usize>, columns: Vec<f32>) {
        table::set_columns(self.doc, self.doc.para_index(range.start), columns, range.start..range.start);
    }

    fn move_text(&mut self, from: Range<usize>, to: usize, selection: Range<usize>) -> Range<usize> {
        self.doc.move_text(from, to, selection)
    }

    fn takes_pictures(&self) -> bool {
        true
    }

    fn paste(&mut self, item: &ClipboardItem, _: Range<usize>) -> Option<String> {
        for e in item.entries() {
            let bytes: &[u8] = match e {
                ClipboardEntry::Image(i) => &i.bytes,
                ClipboardEntry::Data(d) if d.mime.starts_with("image/") => &d.bytes,
                _ => continue,
            };
            if bytes.starts_with(b"\x89PNG") || bytes.starts_with(&[0xff, 0xd8, 0xff]) {
                *self.pasted = Some(Pasted::Picture(bytes.to_vec()));
                return None;
            }
        }
        // (What was copied here comes back with its looks by itself.)
        if clipboard::types().iter().any(|t| t == "text/html") {
            *self.pasted = Some(Pasted::Html);
            return None;
        }
        item.text()
    }

    /// Return in an empty item ends its list, and in an empty quoted line
    /// the quotation. Tab and ⇧Tab move an item in and out, and Backspace at
    /// its start takes its sign away.
    fn key(&mut self, key: EditKey, sel: Range<usize>) -> bool {
        let i = self.doc.para_index(sel.start);
        let para = self.doc.paras()[i].clone();
        if para.row.is_some() || para.list == List::None && para.quote == 0 {
            return false;
        }
        let range = self.doc.para_range(i);
        let (empty, first) = (sel.is_empty() && range.is_empty(), sel.is_empty() && sel.start == range.start);
        let item = para.list != List::None;
        let to: fn(&mut Para) = match key {
            EditKey::Enter if empty && item && para.level > 0 => |p| p.level -= 1,
            EditKey::Enter | EditKey::Backspace if (empty || first && key == EditKey::Backspace) && item => |p| p.list = List::None,
            EditKey::Enter | EditKey::Backspace if empty || first && key == EditKey::Backspace => |p| p.quote -= 1,
            EditKey::Tab if item => |p| p.level = (p.level + 1).min(doc::MAX_LEVEL),
            EditKey::BackTab if item => |p| p.level = p.level.saturating_sub(1),
            _ => return false,
        };
        self.doc.set_paras(sel.clone(), sel, to);
        true
    }

    fn link_at(&mut self, at: usize) -> Option<String> {
        self.doc.link_at(at).map(str::to_owned)
    }
}

/// What a line begins with that starts a list: “- ” or “1. ”. The bytes of
/// it, and the list.
pub fn begins_list(d: &Doc, caret: usize) -> Option<(Range<usize>, List)> {
    let i = d.para_index(caret);
    let (p, r) = (&d.paras()[i], d.para_range(i));
    if p.list != List::None || p.row.is_some() {
        return None;
    }
    let (list, n) = match &d.text()[r.start..caret.max(r.start)] {
        "- " | "* " => (List::Bullet, 2),
        "1. " | "1) " => (List::Number, 3),
        _ => return None,
    };
    Some((r.start..r.start + n, list))
}

/// Where a part of a text is, laid out `wide` points wide: how far in it
/// begins, and how far down it begins and ends.
pub fn place(d: &mut dyn Document, wide: f32, part: Range<usize>) -> Option<(f32, f32, f32)> {
    let mut found: Option<(f32, f32, f32)> = None;
    lay(d, wide, f32::INFINITY, &mut |at, top, left, _, laid| {
        let end = at.end + 1;
        if part.start < end && part.end >= at.start {
            let within = part.start.saturating_sub(at.start)..part.end.min(at.end) - at.start;
            for (x, y, _, bottom) in laid.range_rects(within, part.end > at.end) {
                found = Some(found.map_or((left + x, top + y, top + bottom), |f| (f.0, f.1, f.2.max(top + bottom))));
            }
        }
    });
    found
}

/// Gets a piece of a text that was laid out.
pub type Each<'a> = &'a mut dyn FnMut(Range<usize>, f32, f32, &Paragraph, &Laid);

/// How far down the piece that begins at `at` is.
pub fn start(d: &mut dyn Document, wide: f32, at: usize) -> f32 {
    let mut found = 0.0;
    lay(d, wide, f32::INFINITY, &mut |r, top, _, f, _| {
        if r.start == at {
            found = top - if f.row.is_some() { editor::CELL_INSET.1 } else { f.above };
        }
    });
    found
}

/// Lays a text out `wide` points wide, and hands over each piece: which bytes
/// it is, and how far down and how far in. The height of all of it, or of so much as
/// is more than `most`.
pub fn lay(d: &mut dyn Document, wide: f32, most: f32, each: Each) -> f32 {
    let sh = olo_kit::thread_text_system();
    let (mut y, mut at) = (0.0f32, 0);
    let mut spans = Vec::new();
    loop {
        let end = d.text()[at..].find('\n').map_or(d.text().len(), |i| at + i);
        let f = d.paragraph(at..end);
        let width = (wide - f.left - f.right).max(1.0);
        let params =
            |width: f32, space: f32| Params { wrap: Some(width), width, first: f.first, align: f.align.unwrap_or_default(), justify: f.justify.unwrap_or_default(), tabs: f.layout_tabs(space) };
        match &f.row {
            None => {
                spans.clear();
                d.spans(at..end, &mut spans);
                let space = spans.first().map_or(4.0, |s| f32::from(style::text_width(" ", s.size, s.font.clone())));
                let laid = editor::lay_out(&*sh, &d.text()[at..end], &spans, &params(width, space));
                y += f.above;
                each(at..end, y, f.left, &f, &laid);
                y += laid.height() + f.below;
            }
            Some(row) => {
                let text = d.text()[at..end].to_owned();
                let cells = editor::cells(&text);
                let mut tall = 0.0f32;
                for ((from, len), (x, w)) in cells.iter().zip(editor::cell_columns(row, cells.len(), wide)) {
                    spans.clear();
                    d.spans(at + from..at + from + len, &mut spans);
                    let laid = editor::lay_out(&*sh, &text[*from..from + len], &spans, &params((w - 2.0 * editor::CELL_INSET.0).max(1.0), 4.0));
                    each(at + from..at + from + len, y + editor::CELL_INSET.1, x + editor::CELL_INSET.0, &f, &laid);
                    tall = tall.max(laid.height());
                }
                y += (tall + 2.0 * editor::CELL_INSET.1).round();
            }
        }
        if end >= d.text().len() || y > most {
            return y;
        }
        at = end + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(d: &mut Doc, key: EditKey, sel: Range<usize>) -> bool {
        Text { doc: d, pictures: &HashMap::new(), pasted: &mut None, room: 400.0 }.key(key, sel)
    }

    #[test]
    fn a_list_ends_with_an_empty_item() {
        let item = |level| Para { list: List::Bullet, level, ..Para::default() };
        let mut d = Doc::with_paras("one\n".into(), None, Some(vec![item(0), item(1)]));
        assert!(!text(&mut d, EditKey::Enter, 3..3), "a full item goes on by itself");
        for (list, level) in [(List::Bullet, 0), (List::None, 0)] {
            assert!(text(&mut d, EditKey::Enter, 4..4));
            assert_eq!((d.paras()[1].list, d.paras()[1].level), (list, level));
        }
        assert!(!text(&mut d, EditKey::Enter, 4..4) && !text(&mut d, EditKey::Tab, 4..4));
        assert!(text(&mut d, EditKey::Tab, 1..1) && d.paras()[0].level == 1);
        assert!(text(&mut d, EditKey::Backspace, 0..0) && d.paras()[0].list == List::None);
    }

    #[test]
    fn a_quotation_ends_with_an_empty_line() {
        let quoted = Para { quote: 1, ..Para::default() };
        let mut d = Doc::with_paras("said\n".into(), None, Some(vec![quoted.clone(), quoted]));
        assert!(text(&mut d, EditKey::Enter, 5..5) && d.paras()[1].quote == 0 && d.paras()[0].quote == 1);
    }

    #[test]
    fn what_starts_a_list() {
        let is = |t: &str| begins_list(&Doc::new(t.into(), None), t.len()).map(|b| (b.0, b.1));
        assert_eq!(is("- "), Some((0..2, List::Bullet)));
        assert_eq!(is("Hi\n1. "), Some((3..6, List::Number)));
        for no in ["-", "a - ", "2. ", "- a", ""] {
            assert_eq!(is(no), None, "{no}");
        }
    }
}
