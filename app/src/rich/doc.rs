//! The text of a mail being written: the words, runs of styles over them
//! (byte lengths that add up to the text's), how each paragraph is set, and
//! what can be undone. Positions and selections are bytes.
//!
//! Taken over from StyledEdit of Olo (`apps/styled-edit/src/doc.rs`),
//! Copyright (c) 2026 the authors of Olo, under the MIT licence, and changed
//! for mail: quotations go deeper, pictures go along by name, and pages,
//! rulers, tab stops, source code and files are gone.

use std::{
    ops::Range,
    time::{Duration, Instant},
};

use olo_kit::{
    Font, Hsla,
    editor::{self, PICTURE, Span},
};
use serde::{Deserialize, Serialize};

/// The sizes the Size menu offers. (Any size can come in with other text.)
pub const SIZES: [f32; 13] = [9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 18.0, 24.0, 32.0, 48.0, 72.0];
/// The size of text that says nothing about its size: whoever gets the mail
/// sees it as they see all their mail.
pub const DEFAULT_SIZE: f32 = 13.0;
/// The family of code.
pub const MONOSPACE: &str = "monospace";
/// The deepest indent, and the deepest quotation.
pub const MAX_LEVEL: u8 = 8;
/// An indent level, a quotation, and the room for a list's marker.
pub const INDENT: f32 = 24.0;

fn usual<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// How characters look.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    /// A font family. Empty: as whoever reads it has it.
    #[serde(skip_serializing_if = "usual")]
    pub family: String,
    #[serde(skip_serializing_if = "is_default_size")]
    pub size: f32,
    #[serde(skip_serializing_if = "usual")]
    pub bold: bool,
    #[serde(skip_serializing_if = "usual")]
    pub italic: bool,
    #[serde(skip_serializing_if = "usual")]
    pub underline: bool,
    #[serde(skip_serializing_if = "usual")]
    pub strikeout: bool,
    #[serde(skip_serializing_if = "usual")]
    pub color: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "usual")]
    pub link: Option<String>,
    /// A picture: the text is its character (`editor::PICTURE`).
    #[serde(skip_serializing_if = "usual")]
    pub picture: Option<Picture>,
}

/// The font and the size of text that nobody chose another for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub family: String,
    pub size: f32,
}

impl Default for Look {
    fn default() -> Look {
        Look { family: String::new(), size: DEFAULT_SIZE }
    }
}

fn is_default_size(s: &f32) -> bool {
    *s == DEFAULT_SIZE
}

/// A picture in the text. Its bytes go along with the mail, under its name.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Picture {
    pub cid: String,
    /// Points across and down.
    pub width: f32,
    pub height: f32,
    /// What it shows, for whoever can't see it.
    pub alt: String,
}

impl Default for Style {
    fn default() -> Self {
        Style { family: String::new(), size: DEFAULT_SIZE, bold: false, italic: false, underline: false, strikeout: false, color: None, link: None, picture: None }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    /// Bytes of text in this style.
    pub len: usize,
    pub style: Style,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum List {
    #[default]
    None,
    Bullet,
    Number,
}

/// How a paragraph is set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Para {
    /// How deep it is quoted.
    #[serde(skip_serializing_if = "usual")]
    pub quote: u8,
    #[serde(skip_serializing_if = "usual")]
    pub list: List,
    /// How far it is indented, or how deep in lists.
    #[serde(skip_serializing_if = "usual")]
    pub level: u8,
    #[serde(skip_serializing_if = "usual")]
    pub align: Align,
    #[serde(skip_serializing_if = "usual")]
    pub row: Option<Row>,
}

/// A table's row: its cells are the paragraph's text, a tab apart. A table
/// is the rows one after another.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Row {
    /// Each column's share of the width (equal ones when there aren't as
    /// many as cells).
    pub columns: Vec<f32>,
    /// The table's header row.
    pub header: bool,
}

/// A step to undo: bytes `at..at + now` of the text were `was`, and of
/// the runs and the paragraphs' settings, what the step changed. (Only
/// what changed: a long document isn't copied for every word typed.)
#[derive(Clone)]
struct State {
    at: usize,
    now: usize,
    was: String,
    /// The runs over the bytes the step changed (its text, the styles it
    /// set), by bytes.
    runs: Window<Run>,
    /// The paragraphs it changed, by index.
    paras: Window<Para>,
    /// Selection to restore.
    selection: Range<usize>,
    /// What to call it (Edit ▸ Undo *Typing*).
    name: String,
}

/// Part of a list as a step found it: from `at` to `tail` before the end
/// (in bytes for the runs, in paragraphs for theirs), `was`. What follows
/// is untouched by the step, so counting from the end finds the part
/// again, before the step or after it, however long it became.
#[derive(Clone)]
struct Window<T> {
    at: usize,
    tail: usize,
    was: Vec<T>,
}

/// What an edit did to the text: bytes `removed` became `inserted` bytes
/// (for the editor to lay out again).
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub removed: Range<usize>,
    pub inserted: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum EditKind {
    Typing,
    Deleting,
    Other,
}

pub struct Doc {
    text: String,
    runs: Vec<Run>,
    /// Where each run starts (to find one without walking them all).
    starts: Vec<usize>,
    /// Each paragraph's setting, and where it starts (a byte after a
    /// newline, or 0).
    paras: Vec<Para>,
    para_starts: Vec<usize>,
    /// Style for text typed next at `typing.0` (bytes), set by a style
    /// command with nothing selected.
    pub typing: Option<(usize, Style)>,
    /// How text looks where there is none yet to go on from.
    pub usual: Look,
    /// Text and styles last copied here, to paste with styles.
    clip: Option<(String, Vec<Run>)>,
    undo: Vec<State>,
    redo: Vec<State>,
    /// The next step's name, as the command making it says (`name_next`).
    naming: Option<String>,
    last_edit: Option<(EditKind, Instant, usize)>,
    /// Bumped on every change.
    pub generation: u64,
}

/// What is kept of it.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Kept {
    text: String,
    runs: Vec<Run>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    paras: Vec<Para>,
}

/// Paragraph `i`'s number in its numbered list: items at its level before
/// it, back to one of another kind there or to a paragraph outside the list.
pub fn list_number(paras: &[Para], i: usize) -> usize {
    let Some((level, quote)) = paras.get(i).map(|p| (p.level, p.quote)) else { return 1 };
    let mut n = 1;
    for p in paras[..i].iter().rev() {
        if p.list == List::None || p.level < level || p.quote != quote {
            break;
        }
        if p.level == level {
            if p.list != List::Number {
                break;
            }
            n += 1;
        }
    }
    n
}

/// A colour as the text shows it. On a dark ground it is made light enough
/// to read; what is sent stays as it was chosen.
fn shown([r, g, b]: [u8; 3]) -> Hsla {
    let (p, own) = (olo_kit::theme::palette(), [r, g, b, 255]);
    olo_kit::style::c(if p.mode == olo_theme::ThemeMode::Light { own } else { olo_theme::readable(own, p.document_background, 4.5) })
}

/// Merge neighbouring runs of the same style and drop empty ones.
fn normalize(runs: &mut Vec<Run>) {
    let mut out: Vec<Run> = Vec::with_capacity(runs.len());
    for r in runs.drain(..) {
        if r.len == 0 {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.style == r.style => last.len += r.len,
            _ => out.push(r),
        }
    }
    *runs = out;
}

/// Split `runs` so a run boundary falls at byte `at`; returns the index of
/// the run starting there.
fn split_at(runs: &mut Vec<Run>, at: usize) -> usize {
    let mut pos = 0;
    for i in 0..runs.len() {
        if pos == at {
            return i;
        }
        let end = pos + runs[i].len;
        if at < end {
            let tail = Run { len: end - at, style: runs[i].style.clone() };
            runs[i].len = at - pos;
            runs.insert(i + 1, tail);
            return i + 1;
        }
        pos = end;
    }
    runs.len()
}

impl Doc {
    /// As [`Doc::keep`] wrote it.
    pub fn read(kept: &str) -> Doc {
        let k: Kept = serde_json::from_str(kept).unwrap_or_default();
        Doc::with_paras(k.text, Some(k.runs), Some(k.paras))
    }

    pub fn keep(&self) -> String {
        let paras = if self.paras.iter().all(usual) { Vec::new() } else { self.paras.clone() };
        serde_json::to_string(&Kept { text: self.text.clone(), runs: self.runs.clone(), paras }).unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }

    pub fn new(text: String, runs: Option<Vec<Run>>) -> Doc {
        Doc::with_paras(text, runs, None)
    }

    /// A document with its paragraphs set as `paras` says (dropped unless
    /// there is one for each).
    pub fn with_paras(text: String, runs: Option<Vec<Run>>, paras: Option<Vec<Para>>) -> Doc {
        let mut runs = runs.unwrap_or_default();
        // Styles that don't fit the text (edited elsewhere) are dropped.
        let fits = runs.iter().try_fold(0usize, |pos, run| pos.checked_add(run.len).filter(|&end| text.is_char_boundary(end))) == Some(text.len());
        if !fits {
            runs = vec![Run { len: text.len(), style: Style::default() }];
        }
        normalize(&mut runs);
        let count = text.bytes().filter(|&b| b == b'\n').count() + 1;
        let paras = paras.filter(|p| p.len() == count).unwrap_or_else(|| vec![Para::default(); count]);
        let mut d = Doc {
            text,
            runs,
            starts: Vec::new(),
            paras,
            para_starts: Vec::new(),
            typing: None,
            usual: Look::default(),
            clip: None,
            undo: Vec::new(),
            redo: Vec::new(),
            naming: None,
            last_edit: None,
            generation: 1,
        };
        d.index_runs();
        d.index_paras();
        d
    }

    fn index_paras(&mut self) {
        self.para_starts.clear();
        self.para_starts.push(0);
        self.para_starts.extend(self.text.match_indices('\n').map(|(i, _)| i + 1));
        debug_assert_eq!(self.para_starts.len(), self.paras.len());
    }

    pub fn paras(&self) -> &[Para] {
        &self.paras
    }

    /// The paragraph holding byte `at` (a newline belongs to the one it
    /// ends).
    pub fn para_index(&self, at: usize) -> usize {
        self.para_starts.partition_point(|&s| s <= at).saturating_sub(1)
    }

    /// Paragraph `i`'s bytes, without its newline.
    pub fn para_range(&self, i: usize) -> Range<usize> {
        let start = self.para_starts[i];
        let end = self.para_starts.get(i + 1).map_or(self.text.len(), |&n| n - 1);
        start..end
    }

    /// The paragraphs bytes `range` touch.
    pub fn paras_in(&self, range: Range<usize>) -> Range<usize> {
        self.para_index(range.start)..self.para_index(range.end) + 1
    }

    /// Paragraph `i`'s number in its list (1 for the first of a numbered
    /// list at its level, counting on past deeper items under it).
    pub fn number(&self, i: usize) -> usize {
        list_number(&self.paras, i)
    }

    /// Change the paragraphs bytes `range` touch with `f`, as one step to
    /// undo.
    pub fn set_paras(&mut self, range: Range<usize>, selection: Range<usize>, f: impl Fn(&mut Para)) {
        let r = self.paras_in(range);
        let mut changed = self.paras[r.clone()].to_vec();
        for p in &mut changed {
            f(p);
        }
        if changed[..] == self.paras[r.clone()] {
            return;
        }
        let bytes = self.para_range(r.start).start..self.para_range(r.end - 1).end;
        self.push_undo(selection.start..selection.start, 0, selection, "Paragraph", bytes);
        self.last_edit = None;
        self.paras.splice(r, changed);
        self.redo.clear();
        self.generation += 1;
    }

    fn index_runs(&mut self) {
        self.starts.clear();
        let mut pos = 0;
        for r in &self.runs {
            self.starts.push(pos);
            pos += r.len;
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    #[cfg(test)]
    pub fn runs(&self) -> &[Run] {
        &self.runs
    }

    /// The style of the character before byte `at` (what typing there
    /// continues), or after it at the start.
    pub fn style_at(&self, at: usize) -> Style {
        if let Some((pos, style)) = &self.typing
            && *pos == at
        {
            return style.clone();
        }
        // The run with the character before `at` (the first, at 0).
        let i = if at == 0 { 0 } else { self.starts.partition_point(|&s| s < at).saturating_sub(1) };
        self.runs.get(i).or(self.runs.last()).map(|r| r.style.clone()).unwrap_or_else(|| self.plain())
    }

    /// The style of text that nobody chose another for.
    pub fn plain(&self) -> Style {
        Style { family: self.usual.family.clone(), size: self.usual.size, ..Style::default() }
    }

    /// What has no font and no size of its own gets these. It is no step to
    /// undo: it is for a text before anyone writes in it.
    pub fn dress(&mut self, look: &Look) {
        for s in self.runs.iter_mut().map(|r| &mut r.style).filter(|s| s.family.is_empty() && is_default_size(&s.size)) {
            (s.family, s.size) = (look.family.clone(), look.size);
        }
        self.usual = look.clone();
        normalize(&mut self.runs);
        self.index_runs();
        self.generation += 1;
    }

    /// Replace bytes `removed` with `inserted`, as typed: the styles move
    /// to match, and typing (or deleting) runs together into one step to
    /// undo. `selection` is the selection before the change, for undo.
    pub fn edit(&mut self, removed: Range<usize>, inserted: &str, selection: Range<usize>) {
        if removed.is_empty() && inserted.is_empty() {
            return;
        }
        let p = removed.start;
        // Typing over a selection starts a step that what's typed next
        // joins, so one undo brings the selection back.
        let kind = match (removed.is_empty(), inserted.chars().count()) {
            (_, 1) if !inserted.contains(char::is_whitespace) => EditKind::Typing,
            (false, 0) if removed.len() <= 4 => EditKind::Deleting,
            _ => EditKind::Other,
        };
        let joins = matches!(self.last_edit, Some((k, t, at)) if k == kind && kind != EditKind::Other
            && t.elapsed() < Duration::from_secs(2)
            && (at == p || at == removed.end))
            && (kind != EditKind::Typing || removed.is_empty())
            && !self.undo.is_empty();
        if joins {
            self.extend_undo(removed.clone(), inserted.len());
        } else {
            let name = match kind {
                EditKind::Typing => "Typing",
                EditKind::Deleting => "Delete",
                EditKind::Other if inserted.is_empty() => "Delete",
                EditKind::Other => "Typing",
            };
            self.push_undo(removed.clone(), inserted.len(), selection, name, removed.clone());
        }
        self.last_edit = Some((kind, Instant::now(), p + inserted.len()));
        self.splice(removed, inserted);
        self.redo.clear();
        self.generation += 1;
    }

    /// Replace bytes `removed` with `inserted` in the text and the runs.
    /// Pasting what was copied here brings its styles; other text takes
    /// the pending typing style, the style of what it replaces, or the
    /// style of the character before it.
    fn splice(&mut self, removed: Range<usize>, inserted: &str) {
        let p = removed.start;
        let added = match &self.clip {
            Some((text, runs)) if text == inserted => runs.clone(),
            _ => {
                let style = match &self.typing {
                    Some((pos, style)) if *pos == p => style.clone(),
                    _ => {
                        let mut s = if removed.is_empty() { self.style_at(p) } else { self.style_at(p + self.text[p..].chars().next().map_or(0, char::len_utf8)) };
                        // (Text typed beside a picture is text, and after a
                        // link it is no link.)
                        s.picture = None;
                        if removed.is_empty() && s.link.is_some() && self.link_at(p) != s.link.as_deref() {
                            s.link = None;
                        }
                        s
                    }
                };
                vec![Run { len: inserted.len(), style }]
            }
        };
        let start = split_at(&mut self.runs, removed.start);
        let end = split_at(&mut self.runs, removed.end);
        self.runs.splice(start..end, added);
        normalize(&mut self.runs);
        // The paragraphs the removed bytes spanned become one (the
        // first's setting); newlines put back in their place start ones set
        // as those were (a table's rows stay rows when the text between
        // goes), and any more start ones set like the first.
        let (p0, p1) = (self.para_index(removed.start), self.para_index(removed.end));
        let first = self.paras[p0].clone();
        let new_starts: Vec<usize> = inserted.match_indices('\n').map(|(i, _)| p + i + 1).collect();
        let were = &self.paras[p0 + 1..p1 + 1];
        let added_paras: Vec<Para> = (0..new_starts.len()).map(|k| were.get(k).cloned().unwrap_or_else(|| first.clone())).collect();
        let delta = inserted.len() as isize - removed.len() as isize;
        self.paras.splice(p0 + 1..p1 + 1, added_paras);
        let n = new_starts.len();
        self.para_starts.splice(p0 + 1..p1 + 1, new_starts);
        for s in &mut self.para_starts[p0 + 1 + n..] {
            *s = (*s as isize + delta) as usize;
        }
        self.text.replace_range(removed, inserted);
        if self.runs.is_empty() && !self.text.is_empty() {
            self.runs.push(Run { len: self.text.len(), style: self.plain() });
        }
        self.index_runs();
        debug_assert_eq!(self.runs.iter().map(|r| r.len).sum::<usize>(), self.text.len());
        // Typing at the remembered spot used the pending style; it moves on.
        self.typing = self.typing.take().filter(|(pos, _)| *pos == p && inserted.is_empty());
    }

    /// Replace every range (bytes, in order, not overlapping) with `with`,
    /// as one undoable step.
    pub fn replace_all(&mut self, ranges: &[Range<usize>], with: &str, selection: Range<usize>) -> Option<Change> {
        let (first, last) = (ranges.first()?, ranges.last()?);
        let removed = first.start..last.end;
        let inserted = removed.len() + ranges.len() * with.len() - ranges.iter().map(|r| r.len()).sum::<usize>();
        self.push_undo(removed.clone(), inserted, selection, if ranges.len() > 1 { "Replace All" } else { "Replace" }, removed.clone());
        self.last_edit = None;
        self.typing = None;
        for r in ranges.iter().rev() {
            self.splice(r.clone(), with);
        }
        self.redo.clear();
        self.generation += 1;
        Some(Change { removed, inserted })
    }

    /// Before bytes `removed` become `inserted` bytes, and the styles and
    /// paragraphs over bytes `touched` change: a step to undo it.
    fn push_undo(&mut self, removed: Range<usize>, inserted: usize, selection: Range<usize>, name: &str, touched: Range<usize>) {
        let name = self.naming.take().unwrap_or_else(|| name.to_owned());
        // (A step that leaves the text alone is where it sets, wherever
        // the selection is.)
        let text = !removed.is_empty() || inserted > 0;
        let bytes = if text { removed.start.min(touched.start)..removed.end.max(touched.end) } else { touched };
        let p = self.para_index(bytes.start);
        let mut step = State {
            at: removed.start,
            now: inserted,
            was: self.text[removed].to_owned(),
            runs: Window { at: bytes.start, tail: self.text.len() - bytes.start, was: Vec::new() },
            paras: Window { at: p, tail: self.paras.len() - p, was: Vec::new() },
            selection,
            name,
        };
        if text || !bytes.is_empty() {
            self.widen(&mut step, bytes);
        }
        self.undo.push(step);
        // Plenty, without keeping every keystroke of a long session.
        if self.undo.len() > 500 {
            self.undo.remove(0);
        }
    }

    /// Before bytes `removed` become `inserted` bytes, next to (or in) what
    /// the last step changed: that step takes this in too.
    fn extend_undo(&mut self, removed: Range<usize>, inserted: usize) {
        let Some(mut top) = self.undo.pop() else { return };
        let (lo, hi) = (removed.start.min(top.at), removed.end.max(top.at + top.now));
        let mut was = String::with_capacity(hi - lo);
        was.push_str(&self.text[lo..top.at]);
        was.push_str(&top.was);
        was.push_str(&self.text[(top.at + top.now).min(hi)..hi]);
        top.was = was;
        top.now = hi - lo - removed.len() + inserted;
        top.at = lo;
        self.widen(&mut top, removed);
        self.undo.push(top);
    }

    /// Step `s` (the one being taken) takes in the runs over bytes `bytes`
    /// and the paragraphs they touch, as they are (the step hasn't changed
    /// them yet).
    fn widen(&self, s: &mut State, bytes: Range<usize>) {
        let (at, end) = (s.runs.at, self.text.len() - s.runs.tail);
        let (lo, hi) = (bytes.start.min(at), bytes.end.max(end));
        if (lo, hi) != (at, end) {
            let mut was = self.runs_over(lo..at);
            was.append(&mut s.runs.was);
            was.extend(self.runs_over(end..hi));
            s.runs = Window { at: lo, tail: self.text.len() - hi, was };
        }
        self.widen_paras(s, self.paras_in(bytes));
    }

    /// Step `s` takes in paragraphs `r` as they are.
    fn widen_paras(&self, s: &mut State, r: Range<usize>) {
        let (at, end) = (s.paras.at, self.paras.len() - s.paras.tail);
        if at == end && s.paras.was.is_empty() {
            // None yet: these, wherever they are.
            s.paras = Window { at: r.start, tail: self.paras.len() - r.end, was: self.paras[r].to_vec() };
            return;
        }
        let (lo, hi) = (r.start.min(at), r.end.max(end));
        if (lo, hi) == (at, end) {
            return;
        }
        let mut was = Vec::with_capacity(hi - lo - (end - at) + s.paras.was.len());
        was.extend_from_slice(&self.paras[lo..at]);
        was.append(&mut s.paras.was);
        was.extend_from_slice(&self.paras[end..hi]);
        s.paras = Window { at: lo, tail: self.paras.len() - hi, was };
    }

    /// The runs over bytes `r`, cut to it.
    fn runs_over(&self, r: Range<usize>) -> Vec<Run> {
        let mut out = Vec::new();
        if r.is_empty() {
            return out;
        }
        let mut i = self.starts.partition_point(|&s| s <= r.start).saturating_sub(1);
        while i < self.runs.len() && self.starts[i] < r.end {
            let (a, b) = (self.starts[i].max(r.start), (self.starts[i] + self.runs[i].len).min(r.end));
            if b > a {
                out.push(Run { len: b - a, style: self.runs[i].style.clone() });
            }
            i += 1;
        }
        out
    }

    /// Change the style over `range` (bytes) with `f`. With nothing
    /// selected, the change applies to what is typed next there.
    pub fn restyle(&mut self, range: Range<usize>, selection: Range<usize>, f: impl Fn(&mut Style)) {
        if range.is_empty() {
            let mut style = self.style_at(range.start);
            f(&mut style);
            // (Text typed beside a picture is text.)
            style.picture = None;
            self.typing = Some((range.start, style));
            return;
        }
        self.push_undo(range.start..range.start, 0, selection, "Style", range.clone());
        self.last_edit = None;
        let start = split_at(&mut self.runs, range.start);
        let end = split_at(&mut self.runs, range.end);
        for r in &mut self.runs[start..end] {
            f(&mut r.style);
        }
        normalize(&mut self.runs);
        self.index_runs();
        self.redo.clear();
        self.generation += 1;
    }

    /// Move bytes `from` to byte `to` (of the text before the move),
    /// styles and all, as one undoable step (text dragged within the
    /// document). Where it went, in bytes.
    pub fn move_text(&mut self, from: Range<usize>, to: usize, selection: Range<usize>) -> Range<usize> {
        if (from.start..=from.end).contains(&to) {
            return from;
        }
        let text = self.text[from.clone()].to_owned();
        let clip = self.clip.take();
        self.copied(from.clone());
        let region = from.start.min(to)..from.end.max(to);
        self.push_undo(region.clone(), region.len(), selection, "Move", region.clone());
        self.last_edit = None;
        self.typing = None;
        self.splice(from.clone(), "");
        let at = if to > from.end { to - from.len() } else { to };
        self.splice(at..at, &text);
        self.clip = clip;
        self.redo.clear();
        self.generation += 1;
        at..at + text.len()
    }

    /// Remember a copy, so pasting it here keeps its styles.
    pub fn copied(&mut self, range: Range<usize>) {
        let text = self.text[range.clone()].to_owned();
        let mut runs = self.runs.clone();
        let start = split_at(&mut runs, range.start);
        let end = split_at(&mut runs, range.end);
        self.clip = Some((text, runs[start..end].to_vec()));
    }

    /// The step the command about to run makes, named (Edit ▸ Undo *Bold*)
    /// in place of what the edit would call it; `None` again after.
    pub fn name_next(&mut self, name: Option<&str>) {
        self.naming = name.map(str::to_owned);
    }

    /// What Undo and Redo would take back, by name.
    pub fn undo_name(&self) -> Option<&str> {
        self.undo.last().map(|s| s.name.as_str())
    }

    pub fn redo_name(&self) -> Option<&str> {
        self.redo.last().map(|s| s.name.as_str())
    }

    /// Step back; returns the selection to show and what changed.
    pub fn undo(&mut self, selection: Range<usize>) -> Option<(Range<usize>, Change)> {
        let prev = self.undo.pop()?;
        let (to, change) = self.restore(prev, selection, false);
        Some((to, change))
    }

    pub fn redo(&mut self, selection: Range<usize>) -> Option<(Range<usize>, Change)> {
        let next = self.redo.pop()?;
        Some(self.restore(next, selection, true))
    }

    /// Put `s` back, keeping what it replaces on the other stack.
    fn restore(&mut self, s: State, selection: Range<usize>, redoing: bool) -> (Range<usize>, Change) {
        let removed = s.at..s.at + s.now;
        // Each window as it is now, swapped for what it was.
        let (a, b) = (s.runs.at, self.text.len() - s.runs.tail);
        let (i, j) = (split_at(&mut self.runs, a), split_at(&mut self.runs, b));
        let runs: Vec<Run> = self.runs.splice(i..j, s.runs.was).collect();
        normalize(&mut self.runs);
        let paras: Vec<Para> = self.paras.splice(s.paras.at..self.paras.len() - s.paras.tail, s.paras.was).collect();
        let back =
            State { at: s.at, now: s.was.len(), was: self.text[removed.clone()].to_owned(), runs: Window { was: runs, ..s.runs }, paras: Window { was: paras, ..s.paras }, selection, name: s.name };
        self.text.replace_range(removed.clone(), &s.was);
        self.index_runs();
        self.index_paras();
        if redoing {
            self.undo.push(back)
        } else {
            self.redo.push(back)
        }
        self.last_edit = None;
        self.typing = None;
        self.generation += 1;
        (s.selection, Change { removed, inserted: s.was.len() })
    }

    /// Put picture `pic` in place of bytes `range`: its character in the
    /// style around it, as one step to undo.
    pub fn insert_picture(&mut self, range: Range<usize>, pic: Picture, selection: Range<usize>) -> Change {
        let mut style = self.style_at(range.start);
        style.picture = Some(pic);
        style.link = None;
        let ch = PICTURE.to_string();
        self.push_undo(range.clone(), ch.len(), selection, "Insert Picture", range.clone());
        self.last_edit = None;
        let clip = self.clip.take();
        self.typing = Some((range.start, style));
        self.splice(range.clone(), &ch);
        self.typing = None;
        self.clip = clip;
        self.redo.clear();
        self.generation += 1;
        Change { removed: range, inserted: ch.len() }
    }

    /// Replace `range` (bytes) with `with`, as one undoable step (Replace).
    pub fn replace(&mut self, range: Range<usize>, with: &str, selection: Range<usize>) -> Change {
        self.replace_all(std::slice::from_ref(&range), with, selection).unwrap_or(Change { removed: range.start..range.start, inserted: 0 })
    }

    /// Replace every range (bytes, in order, not overlapping; `with` each)
    /// and then set the paragraphs bytes `after` (of the text then) touch,
    /// `set` given each one's place among them: one step to undo (a
    /// table's rows made, added or taken away).
    pub fn replace_paras(&mut self, ranges: &[Range<usize>], with: &str, selection: Range<usize>, after: impl Fn(&Doc) -> Range<usize>, set: impl Fn(usize, &mut Para)) -> Option<Change> {
        let change = if ranges.iter().all(|r| r.is_empty()) && with.is_empty() {
            // Only the paragraphs: a step of its own still.
            let at = selection.start;
            self.push_undo(at..at, 0, selection, "Table", at..at);
            self.redo.clear();
            self.generation += 1;
            Change { removed: 0..0, inserted: 0 }
        } else {
            self.replace_all(ranges, with, selection)?
        };
        self.last_edit = None;
        let r = self.paras_in(after(self));
        // The step takes in what's set, as it was.
        if let Some(mut top) = self.undo.pop() {
            self.widen_paras(&mut top, r.clone());
            self.undo.push(top);
        }
        for (k, i) in r.enumerate() {
            set(k, &mut self.paras[i]);
        }
        Some(change)
    }

    /// How paragraph `i` is drawn: `bar` is the colour of a quotation's.
    pub fn format(&self, i: usize, bar: Hsla) -> editor::Paragraph {
        let p = &self.paras[i];
        let (align, justify) = match p.align {
            Align::Left => (editor::Align::Left, false),
            Align::Justify => (editor::Align::Left, true),
            Align::Center => (editor::Align::Center, false),
            Align::Right => (editor::Align::Right, false),
        };
        let marker = match p.list {
            List::None => None,
            List::Bullet => Some(["•", "◦", "▪"][p.level as usize % 3].to_owned()),
            List::Number => Some(format!("{}.", self.number(i))),
        };
        let quoted = f32::from(p.quote) * (INDENT * 0.5);
        editor::Paragraph {
            left: quoted + if p.row.is_some() { 0.0 } else { f32::from(p.level) * INDENT + if marker.is_some() { INDENT } else { 0.0 } },
            align: Some(align),
            justify: Some(justify),
            marker: marker.filter(|_| p.row.is_none()),
            row: p.row.as_ref().map(|r| editor::Row { columns: r.columns.clone(), header: r.header, cells: None, aligns: Vec::new() }),
            bar: (p.quote > 0).then_some(bar),
            ..Default::default()
        }
    }

    /// The link at byte `at`.
    pub fn link_at(&self, at: usize) -> Option<&str> {
        let i = self.starts.partition_point(|&s| s <= at).saturating_sub(1);
        self.runs.get(i).filter(|r| at < self.starts[i] + r.len)?.style.link.as_deref()
    }

    /// The whole of the link that byte `at` is in or just after.
    pub fn link_around(&self, at: usize) -> Option<(Range<usize>, String)> {
        let link = |i: usize| self.runs.get(i).and_then(|r| r.style.link.clone());
        let mut i = self.starts.partition_point(|&s| s <= at).saturating_sub(1);
        if link(i).is_none() && self.starts.get(i) == Some(&at) && i > 0 {
            i -= 1;
        }
        let url = link(i)?;
        let (mut a, mut b) = (i, i);
        while a > 0 && link(a - 1).as_ref() == Some(&url) {
            a -= 1;
        }
        while link(b + 1).as_ref() == Some(&url) {
            b += 1;
        }
        Some((self.starts[a]..self.starts[b] + self.runs[b].len, url))
    }

    /// Other text with its own looks in place of bytes `range`, as one step
    /// to undo.
    pub fn insert_doc(&mut self, range: Range<usize>, other: &Doc, selection: Range<usize>, name: &str) -> Change {
        let whole = other.paras.len() > 1 || other.paras.iter().any(|p| !usual(p));
        let (first, last) = (self.para_index(range.start), self.para_index(range.end));
        // (Its first paragraph is set as it was there when it begins one here.)
        let fresh = whole && self.para_range(first).start == range.start && self.paras[first].row.is_none();
        let end = self.para_range(last).end == range.end;
        self.push_undo(range.clone(), other.text.len(), selection, name, range.clone());
        self.last_edit = None;
        self.typing = None;
        let clip = self.clip.replace((other.text.clone(), other.runs.clone()));
        let into_table = self.paras[first].row.is_some();
        self.splice(range.clone(), &other.text);
        self.clip = clip;
        if whole && !into_table {
            let n = other.paras.len();
            for (k, p) in other.paras.iter().enumerate() {
                if (k > 0 || fresh) && (k + 1 < n || end || n == 1) {
                    self.paras[first + k] = p.clone();
                }
            }
        }
        self.redo.clear();
        self.generation += 1;
        Change { removed: range, inserted: other.text.len() }
    }

    /// The names of the pictures in it.
    pub fn pictures(&self) -> impl Iterator<Item = &Picture> {
        self.runs.iter().filter_map(|r| r.style.picture.as_ref())
    }

    /// The pictures in bytes `range` (a paragraph): the place of each one's
    /// character from `range.start`, and the picture.
    pub fn pictures_in(&self, range: Range<usize>) -> Vec<(usize, &Picture)> {
        let mut out = Vec::new();
        for (r, s) in self.styles(range.clone()) {
            if let Some(pic) = &s.picture {
                out.extend(self.text[r.clone()].char_indices().filter(|(_, c)| *c == PICTURE).map(|(k, _)| (r.start + k - range.start, pic)));
            }
        }
        out
    }

    /// The runs over bytes `range`, cut to it.
    pub fn styles(&self, range: Range<usize>) -> impl Iterator<Item = (Range<usize>, &Style)> {
        let i = self.starts.partition_point(|&s| s <= range.start).saturating_sub(1);
        self.runs[i.min(self.runs.len())..]
            .iter()
            .zip(&self.starts[i.min(self.starts.len())..])
            .take_while(move |(_, s)| **s < range.end)
            .map(move |(r, s)| ((*s).max(range.start)..(*s + r.len).min(range.end), &r.style))
            .filter(|(r, _)| !r.is_empty())
    }

    /// The styles of bytes `range` (one paragraph) as the editor's spans,
    /// in `out`. `font` gives the face a style is drawn in, `link` is the
    /// colour of links, and `grow` makes all of it larger or smaller.
    pub fn spans(&self, range: Range<usize>, font: &mut dyn FnMut(&Style) -> Font, link: Hsla, grow: f32, out: &mut Vec<Span>) {
        let mut span = |len: usize, s: &Style, picture: Option<(f32, f32)>| Span {
            len,
            font: font(s),
            size: s.size * grow,
            color: s.color.map(shown).or(s.link.as_ref().map(|_| link)),
            underline: s.underline || s.link.is_some(),
            strike: s.strikeout,
            picture,
            hidden: false,
            background: None,
        };
        if range.is_empty() {
            // An empty line still needs a height (for the caret).
            let mut s = self.style_at(range.start);
            s.link = None;
            out.push(span(0, &s, None));
            return;
        }
        for (r, s) in self.styles(range) {
            match &s.picture {
                Some(pic) => out.extend(self.text[r].chars().map(|c| span(c.len_utf8(), s, (c == PICTURE).then_some((pic.width, pic.height))))),
                None => out.push(span(r.len(), s, None)),
            }
        }
    }
}
