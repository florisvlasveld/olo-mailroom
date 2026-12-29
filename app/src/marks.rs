//! The small signs Mailroom draws, and the text and lines they stand with.
//! (Taken over from Datebook, with other signs.)

use olo_kit::{Bounds, Font, FontWeight, Hsla, Painter, PathBuilder, Pixels, Point, SharedString, point, px, size, style};
use olo_theme::{Hue, Palette, Rgba, ThemeMode, mix, readable};

/// `points` as a whole number of device pixels, one at the least.
pub fn whole(g: &Painter, points: f32) -> f32 {
    (points * g.scale_factor()).round().max(1.0) / g.scale_factor()
}

pub fn plain() -> Font {
    style::ui_font(FontWeight::NORMAL)
}

pub fn bold() -> Font {
    style::ui_font(FontWeight::BOLD)
}

/// A line between the window's parts, on the panel's ground.
pub fn line(p: &Palette) -> Hsla {
    style::c(mix(p.panel_background, p.panel_text, 0.22))
}

/// Quiet text on `ground`.
pub fn quiet(p: &Palette, ground: Rgba) -> Hsla {
    style::c(olo_theme::readable(mix(ground, p.document_text, 0.66), ground, 4.5))
}

/// A line of the list, on the document's ground.
pub fn ruled(p: &Palette, ground: Rgba) -> Hsla {
    style::c(mix(ground, p.document_text, if p.mode == ThemeMode::Light { 0.1 } else { 0.16 }))
}

pub fn disc(g: &mut Painter, middle: Point<Pixels>, across: f32, c: Hsla) {
    let b = style::snap_centred(g, middle, across, across);
    g.paint_quad(olo_kit::fill(b, c).corner_radii(b.size.width / 2.0));
}

/// The middle of the capitals of text of `points` that is drawn at `cy`:
/// a sign that is put there stands level with its words.
pub fn level(g: &Painter, cy: Pixels, points: f32) -> Pixels {
    style::baseline_at(g, cy, points) - px(points * style::CAP_HEIGHT / 2.0)
}

/// Words of another size than those beside them, which are `larger` points
/// and drawn at `cy`: on one baseline with them. (With both in the middle of
/// the row they are a pixel off.)
#[allow(clippy::too_many_arguments)]
pub fn beside(g: &mut Painter, x: Pixels, cy: Pixels, align: style::Align, said: impl Into<SharedString>, (points, larger): (f32, f32), font: Font, ink: Hsla) -> Bounds<Pixels> {
    let on = style::baseline_at(g, cy, larger);
    style::label_on_baseline(g, x, on, align, said, points, font, ink)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mark {
    Inbox,
    Star,
    Starred,
    Draft,
    Sent,
    All,
    Spam,
    Trash,
    Tag,
    Find,
    Left,
    Right,
    Up,
    Down,
    Cross,
    More,
    Tick,
    Bolt,
    /// What has no priority yet.
    BoltOff,
    Bell,
    News,
    Invite,
    People,
    Clip,
    Out,
    Side,
    Plus,
    Minus,
    Warning,
    Cloud,
    Picture,
    Unread,
    Read,
    Move,
    Undo,
    Moon,
    Copy,
    Page,
    /// The page of a PDF, which has a band across it ([`pdf`]).
    Pdf,
    Files,
    Window,
    Settings,
    Check,
    Lock,
    Clock,
    Reply,
    ReplyAll,
    Forward,
    Bullets,
    Numbers,
    Quote,
    Link,
    UpDown,
    Aside,
    /// Nobody has answered: an arrow that turns back.
    Waiting,
    Person,
    Task,
    Mute,
    Block,
    Leave,
}

/// A piece of a drawing.
pub enum P {
    Line(f32, &'static str),
    /// A shape that is filled.
    Full(&'static str),
    Disc(f32, f32, f32),
}

const STAR: &str = "M6.5 1.2 L8.15 4.65 L11.95 5.15 L9.15 7.75 L9.85 11.5 L6.5 9.7 L3.15 11.5 L3.85 7.75 L1.05 5.15 L4.85 4.65 Z";
const BOLT: &str = "M7.6 0.8 L2.6 7.3 L6 7.3 L5.4 12.2 L10.4 5.7 L7 5.7 Z";

/// On a grid of 13: a line through a whole number covers whole points.
const DRAWN: &[(Mark, &[P])] = &[
    (Mark::Inbox, &[P::Line(1.2, "M1 7.5 L3 2 L10 2 L12 7.5 L12 10.5 C12 11.1 11.6 11.5 11 11.5 L2 11.5 C1.4 11.5 1 11.1 1 10.5 Z M1 7.5 L4 7.5 C4 8.9 5 9.5 6.5 9.5 C8 9.5 9 8.9 9 7.5 L12 7.5")]),
    (Mark::Star, &[P::Line(1.2, STAR)]),
    (Mark::Starred, &[P::Full(STAR), P::Line(1.2, STAR)]),
    (Mark::Draft, &[P::Line(1.2, "M1.5 11.5 L2.25 8.5 L9 1.75 C9.4 1.35 10 1.35 10.4 1.75 L11.25 2.6 C11.65 3 11.65 3.6 11.25 4 L4.5 10.75 Z M7.75 3 L10 5.25")]),
    (Mark::Sent, &[P::Line(1.2, "M1 6 L12 1.25 L8.25 12 L6 7.25 Z M6 7.25 L12 1.25")]),
    (Mark::All, &[P::Line(1.2, "M1 2 L12 2 L12 5 L1 5 Z M2 5 L2 11 L11 11 L11 5 M5 7.5 L8 7.5")]),
    (Mark::Spam, &[P::Line(1.2, "M4.25 1 L8.75 1 L12 4.25 L12 8.75 L8.75 12 L4.25 12 L1 8.75 L1 4.25 Z M6.5 3.75 L6.5 7"), P::Disc(6.5, 9.1, 0.8)]),
    (Mark::Trash, &[P::Line(1.2, "M1.5 3 L11.5 3 M4.5 3 L4.5 1.25 L8.5 1.25 L8.5 3 M2.75 3 L3.4 11.75 L9.6 11.75 L10.25 3 M5.25 5.5 L5.45 9.25 M7.75 5.5 L7.55 9.25")]),
    (Mark::Tag, &[P::Line(1.2, "M1.5 2.5 C1.5 1.9 1.9 1.5 2.5 1.5 L6.5 1.5 L11.7 6.7 C12.1 7.1 12.1 7.6 11.7 8 L8 11.7 C7.6 12.1 7.1 12.1 6.7 11.7 L1.5 6.5 Z"), P::Disc(4.1, 4.1, 0.95)]),
    (Mark::Find, &[P::Line(1.4, "M5.5 1 C8 1 10 3 10 5.5 C10 8 8 10 5.5 10 C3 10 1 8 1 5.5 C1 3 3 1 5.5 1 Z M8.7 8.7 L12 12")]),
    (Mark::Left, &[P::Line(1.4, "M8 2 L3.5 6.5 L8 11")]),
    (Mark::Right, &[P::Line(1.4, "M5 2 L9.5 6.5 L5 11")]),
    (Mark::Up, &[P::Line(1.4, "M3 8.5 L6.5 5 L10 8.5")]),
    (Mark::Down, &[P::Line(1.4, "M3 5 L6.5 8.5 L10 5")]),
    (Mark::Cross, &[P::Line(1.3, "M2.5 2.5 L10.5 10.5 M10.5 2.5 L2.5 10.5")]),
    (Mark::More, &[P::Disc(2.5, 6.5, 1.25), P::Disc(6.5, 6.5, 1.25), P::Disc(10.5, 6.5, 1.25)]),
    (Mark::Tick, &[P::Line(1.5, "M2 7 L5 10 L11 3.5")]),
    (Mark::Bolt, &[P::Full(BOLT)]),
    (Mark::BoltOff, &[P::Line(1.2, "M7.4 1.4 L2.9 7.4 L6.1 7.4 L5.6 11.6 L10.1 5.6 L6.9 5.6 Z")]),
    (Mark::Bell, &[P::Line(1.2, "M2 10 C3 8.8 3 7.5 3 5.5 C3 3 4.5 1.5 6.5 1.5 C8.5 1.5 10 3 10 5.5 C10 7.5 10 8.8 11 10 Z M5 12 C5.8 12.8 7.2 12.8 8 12")]),
    (Mark::News, &[P::Line(1.2, "M1 2 L10 2 L10 10.5 C10 11.1 10.4 11.5 11 11.5 L2 11.5 C1.4 11.5 1 11.1 1 10.5 Z M10 5 L12 5 L12 10.5 C12 11.1 11.6 11.5 11 11.5 M3 8 L8 8 M3 5 L8 5")]),
    (
        Mark::Invite,
        &[P::Line(1.2, "M2.5 2 L10.5 2 C11.4 2 12 2.6 12 3.5 L12 10.5 C12 11.4 11.4 12 10.5 12 L2.5 12 C1.6 12 1 11.4 1 10.5 L1 3.5 C1 2.6 1.6 2 2.5 2 Z M1 5 L12 5 M4 0.5 L4 2 M9 0.5 L9 2")],
    ),
    (
        Mark::People,
        &[P::Line(
            1.2,
            "M5 2 C6.3 2 7.25 3 7.25 4.25 C7.25 5.5 6.3 6.5 5 6.5 C3.7 6.5 2.75 5.5 2.75 4.25 C2.75 3 3.7 2 5 2 Z M1 11.5 C1 9.3 2.75 8.25 5 8.25 C7.25 8.25 9 9.3 9 11.5 M9 2.25 C10 2.6 10.6 3.4 10.6 4.3 C10.6 5.2 10 6 9 6.35 M10.4 8.5 C11.5 9 12.1 10 12.1 11.5",
        )],
    ),
    (
        Mark::Clip,
        &[P::Line(
            1.2,
            "M10.5 6 L6.25 10.25 C5.1 11.4 3.4 11.4 2.4 10.4 C1.4 9.4 1.4 7.7 2.5 6.6 L7.25 1.85 C8 1.1 9.2 1.1 9.95 1.85 C10.7 2.6 10.7 3.8 9.95 4.55 L5.5 9 C5.1 9.4 4.5 9.4 4.1 9 C3.7 8.6 3.7 8 4.1 7.6 L8 3.7",
        )],
    ),
    (Mark::Out, &[P::Line(1.2, "M7.5 2 L11 2 L11 5.5 M11 2 L6 7 M5.5 3 L3 3 C2.4 3 2 3.4 2 4 L2 10 C2 10.6 2.4 11 3 11 L9 11 C9.6 11 10 10.6 10 10 L10 7.5")]),
    (Mark::Side, &[P::Line(1.2, "M2 2 L11 2 C11.6 2 12 2.4 12 3 L12 10 C12 10.6 11.6 11 11 11 L2 11 C1.4 11 1 10.6 1 10 L1 3 C1 2.4 1.4 2 2 2 Z M5 2 L5 11")]),
    (Mark::Plus, &[P::Line(1.4, "M6.5 2 L6.5 11 M2 6.5 L11 6.5")]),
    (Mark::Minus, &[P::Line(1.4, "M2 6.5 L11 6.5")]),
    (Mark::Warning, &[P::Line(1.2, "M6.5 1.5 L12.25 11.5 L0.75 11.5 Z M6.5 5 L6.5 8"), P::Disc(6.5, 9.8, 0.75)]),
    (Mark::Cloud, &[P::Line(1.2, "M3.75 10.5 C2.2 10.5 1 9.4 1 8 C1 6.7 2 5.7 3.3 5.5 C3.6 3.8 5 2.5 6.75 2.5 C8.5 2.5 9.9 3.8 10.1 5.5 C11.2 5.7 12 6.7 12 8 C12 9.4 10.9 10.5 9.5 10.5 Z")]),
    (
        Mark::Picture,
        &[P::Line(1.2, "M2 2 L11 2 C11.6 2 12 2.4 12 3 L12 10 C12 10.6 11.6 11 11 11 L2 11 C1.4 11 1 10.6 1 10 L1 3 C1 2.4 1.4 2 2 2 Z M1 9 L4.5 6 L7 8.5 L9 7 L12 9.5"), P::Disc(8.75, 4.5, 0.9)],
    ),
    (Mark::Unread, &[P::Disc(6.5, 6.5, 3.5)]),
    (Mark::Read, &[P::Line(1.2, "M1 5 L6.5 1.25 L12 5 L12 11 C12 11.6 11.6 12 11 12 L2 12 C1.4 12 1 11.6 1 11 Z M1 5 L6.5 8.5 L12 5")]),
    (
        Mark::Move,
        &[P::Line(1.2, "M1 3 C1 2.4 1.4 2 2 2 L4.5 2 L6 3.5 L11 3.5 C11.6 3.5 12 3.9 12 4.5 L12 10 C12 10.6 11.6 11 11 11 L2 11 C1.4 11 1 10.6 1 10 Z M4 7.25 L9 7.25 M7.25 5.5 L9 7.25 L7.25 9")],
    ),
    (Mark::Undo, &[P::Line(1.3, "M4 2 L1.5 4.5 L4 7 M1.5 4.5 L8 4.5 C10 4.5 11.5 5.9 11.5 7.75 C11.5 9.6 10 11 8 11 L5 11")]),
    (Mark::Moon, &[P::Line(1.2, "M11 8.25 C10.3 8.6 9.5 8.8 8.7 8.8 C5.9 8.8 3.9 6.8 3.9 4.1 C3.9 3.2 4.1 2.4 4.5 1.6 C2.4 2.4 1 4.3 1 6.6 C1 9.6 3.4 12 6.4 12 C8.6 12 10.3 10.5 11 8.25 Z")]),
    (
        Mark::Copy,
        &[P::Line(
            1.2,
            "M5.5 4 L10.5 4 C11.4 4 12 4.6 12 5.5 L12 10.5 C12 11.4 11.4 12 10.5 12 L5.5 12 C4.6 12 4 11.4 4 10.5 L4 5.5 C4 4.6 4.6 4 5.5 4 Z M2 9 C1.4 8.8 1 8.2 1 7.5 L1 2.5 C1 1.6 1.6 1 2.5 1 L7.5 1 C8.2 1 8.8 1.4 9 2",
        )],
    ),
    (Mark::Page, &[P::Line(1.2, "M3.5 1 L8 1 L11 4 L11 11 C11 11.6 10.6 12 10 12 L3.5 12 C2.9 12 2.5 11.6 2.5 11 L2.5 2 C2.5 1.4 2.9 1 3.5 1 Z M8 1 L8 4 L11 4")]),
    (Mark::Pdf, &[P::Line(1.0, "M2.5 5 L2.5 2 C2.5 1.4 2.9 1 3.5 1 L8 1 L11 4 L11 5 M8 1 L8 4 L11 4 M2.5 11.5 L2.5 12 L11 12 L11 11.5")]),
    (Mark::Files, &[P::Line(1.2, "M1 3 C1 2.4 1.4 2 2 2 L4.5 2 L6 3.5 L11 3.5 C11.6 3.5 12 3.9 12 4.5 L12 10 C12 10.6 11.6 11 11 11 L2 11 C1.4 11 1 10.6 1 10 Z")]),
    (Mark::Window, &[P::Line(1.2, "M2 2 L11 2 C11.6 2 12 2.4 12 3 L12 10 C12 10.6 11.6 11 11 11 L2 11 C1.4 11 1 10.6 1 10 L1 3 C1 2.4 1.4 2 2 2 Z M1 4.75 L12 4.75")]),
    (
        Mark::Settings,
        &[P::Line(
            1.2,
            "M1 3.5 L6 3.5 M9 3.5 L12 3.5 M1 9.5 L4 9.5 M7 9.5 L12 9.5 M7.5 2 C8.4 2 9 2.7 9 3.5 C9 4.3 8.4 5 7.5 5 C6.6 5 6 4.3 6 3.5 C6 2.7 6.6 2 7.5 2 Z M5.5 8 C6.4 8 7 8.7 7 9.5 C7 10.3 6.4 11 5.5 11 C4.6 11 4 10.3 4 9.5 C4 8.7 4.6 8 5.5 8 Z",
        )],
    ),
    (Mark::Check, &[P::Line(1.3, "M11.25 6.5 C11.25 9.1 9.1 11.25 6.5 11.25 C3.9 11.25 1.75 9.1 1.75 6.5 C1.75 3.9 3.9 1.75 6.5 1.75 C8.1 1.75 9.5 2.5 10.4 3.7 M10.75 1 L10.75 4 L7.75 4")]),
    (
        Mark::Lock,
        &[P::Line(1.2, "M3 6 L10 6 C10.6 6 11 6.4 11 7 L11 11 C11 11.6 10.6 12 10 12 L3 12 C2.4 12 2 11.6 2 11 L2 7 C2 6.4 2.4 6 3 6 Z M4 6 L4 3.75 C4 2.2 5 1 6.5 1 C8 1 9 2.2 9 3.75 L9 6")],
    ),
    (Mark::Clock, &[P::Line(1.2, "M6.5 1 C9.54 1 12 3.46 12 6.5 C12 9.54 9.54 12 6.5 12 C3.46 12 1 9.54 1 6.5 C1 3.46 3.46 1 6.5 1 Z M6.5 3.5 L6.5 6.5 L8.75 8")]),
    (Mark::Reply, &[P::Line(1.3, "M5 2 L1.5 5.5 L5 9 M1.5 5.5 L7.5 5.5 C10 5.5 11.5 7.2 11.5 9.5 L11.5 11")]),
    (Mark::ReplyAll, &[P::Line(1.3, "M4 2.5 L1 5.5 L4 8.5 M7.5 2.5 L4.5 5.5 L7.5 8.5 M4.5 5.5 L8.5 5.5 C10.8 5.5 12 7 12 9 L12 11")]),
    (Mark::Forward, &[P::Line(1.3, "M8 2 L11.5 5.5 L8 9 M11.5 5.5 L5.5 5.5 C3 5.5 1.5 7.2 1.5 9.5 L1.5 11")]),
    (Mark::Bullets, &[P::Line(1.2, "M5 2.5 L12 2.5 M5 6.5 L12 6.5 M5 10.5 L12 10.5"), P::Disc(1.9, 2.5, 1.0), P::Disc(1.9, 6.5, 1.0), P::Disc(1.9, 10.5, 1.0)]),
    (Mark::Numbers, &[P::Line(1.2, "M6 2.5 L12 2.5 M6 6.5 L12 6.5 M6 10.5 L12 10.5"), P::Line(1.0, "M1.25 1.75 L2.5 1 L2.5 5 M1 8.6 C1.2 7.7 3.4 7.7 3.3 9 C3.2 10 1 11 1 12 L3.5 12")]),
    (Mark::Quote, &[P::Line(1.4, "M2 1.5 L2 11.5"), P::Line(1.2, "M5 3 L12 3 M5 6.5 L12 6.5 M5 10 L9.5 10")]),
    (
        Mark::Link,
        &[P::Line(
            1.3,
            "M5.4 7.6 C4.4 6.6 4.4 5.1 5.4 4.1 L7.5 2 C8.5 1 10 1 11 2 C12 3 12 4.5 11 5.5 L9.9 6.6 M7.6 5.4 C8.6 6.4 8.6 7.9 7.6 8.9 L5.5 11 C4.5 12 3 12 2 11 C1 10 1 8.5 2 7.5 L3.1 6.4",
        )],
    ),
    (Mark::Aside, &[P::Line(1.3, "M10.5 2.5 L3 10 M3 4.5 L3 10 L8.5 10")]),
    (Mark::Waiting, &[P::Line(1.3, "M1.25 6.5 C1.25 9.4 3.6 11.75 6.5 11.75 C9.4 11.75 11.75 9.4 11.75 6.5 C11.75 3.6 9.4 1.25 6.5 1.25 C4.5 1.25 2.9 2.2 2 3.75 M1.75 1 L1.75 4 L4.75 4")]),
    (Mark::Person, &[P::Line(1.2, "M6.5 1 C7.9 1 9 2.1 9 3.5 C9 4.9 7.9 6 6.5 6 C5.1 6 4 4.9 4 3.5 C4 2.1 5.1 1 6.5 1 Z M2 12 C2 9.5 4 8 6.5 8 C9 8 11 9.5 11 12")]),
    (Mark::Task, &[P::Line(1.2, "M6.5 1 C9.54 1 12 3.46 12 6.5 C12 9.54 9.54 12 6.5 12 C3.46 12 1 9.54 1 6.5 C1 3.46 3.46 1 6.5 1 Z M4 6.75 L5.8 8.5 L9 4.75")]),
    (
        Mark::Mute,
        &[P::Line(
            1.2,
            "M1.5 1.5 L11.5 11.5 M9 10 L2 10 C3 8.8 3 7.5 3 5.5 C3 4.9 3.1 4.3 3.3 3.8 M5 1.9 C5.5 1.6 6 1.5 6.5 1.5 C8.5 1.5 10 3 10 5.5 C10 6.3 10 7 10.1 7.6 M5 12 C5.8 12.8 7.2 12.8 8 12",
        )],
    ),
    (Mark::Block, &[P::Line(1.2, "M6.5 1 C9.54 1 12 3.46 12 6.5 C12 9.54 9.54 12 6.5 12 C3.46 12 1 9.54 1 6.5 C1 3.46 3.46 1 6.5 1 Z M2.7 2.7 L10.3 10.3")]),
    (Mark::Leave, &[P::Line(1.2, "M8 2 L2 2 L2 11 L8 11 M5.5 6.5 L12 6.5 M9.5 4 L12 6.5 L9.5 9")]),
    (Mark::UpDown, &[P::Line(1.3, "M3.5 4.5 L6.5 1.5 L9.5 4.5 M3.5 8.5 L6.5 11.5 L9.5 8.5")]),
];

/// How wide a sign is.
pub const SIGN: f32 = 14.0;

fn path(data: &str, o: Point<Pixels>, k: f32, mut path: PathBuilder) -> Option<olo_kit::Path<Pixels>> {
    let mut words = data.split_whitespace();
    let at = |x: f32, y: f32| point(o.x + px(x * k), o.y + px(y * k));
    let mut next: Option<char> = None;
    while let Some(mut word) = words.next() {
        if let Some(c) = word.chars().next().filter(char::is_ascii_alphabetic) {
            word = &word[1..];
            next = Some(c);
            if c == 'Z' {
                path.close();
                continue;
            }
        }
        let mut n = [word.parse::<f32>().ok()?, 0.0, 0.0, 0.0, 0.0, 0.0];
        let all = if next == Some('C') { 6 } else { 2 };
        for slot in &mut n[1..all] {
            *slot = words.next()?.parse().ok()?;
        }
        match next {
            Some('M') => path.move_to(at(n[0], n[1])),
            Some('C') => path.cubic_bezier_to(at(n[4], n[5]), at(n[0], n[1]), at(n[2], n[3])),
            _ => path.line_to(at(n[0], n[1])),
        }
    }
    path.build().ok()
}

/// A sign of [`SIGN`] points round `middle`.
pub fn mark(g: &mut Painter, k: Mark, middle: Point<Pixels>, ink: Hsla) {
    mark_of(g, k, middle, SIGN, ink);
}

pub fn mark_of(g: &mut Painter, k: Mark, middle: Point<Pixels>, across: f32, ink: Hsla) {
    let scale = across / SIGN;
    // (Half a line in, so that a straight one covers whole pixels.)
    let half = px(whole(g, scale) / 2.0);
    let o = point(style::snap_coord(g, middle.x - px(across / 2.0)) + half, style::snap_coord(g, middle.y - px(across / 2.0)) + half);
    let Some((_, pieces)) = DRAWN.iter().find(|d| d.0 == k) else { return };
    for p in *pieces {
        match p {
            P::Line(wide, d) => {
                let wide = whole(g, wide * scale);
                if let Some(path) = path(d, o, scale, PathBuilder::stroke(px(wide))) {
                    g.paint_path(path, ink);
                }
            }
            P::Full(d) => {
                if let Some(path) = path(d, o, scale, PathBuilder::fill()) {
                    g.paint_path(path, ink);
                }
            }
            P::Disc(x, y, r) => {
                let b = Bounds { origin: point(o.x + px((x - r) * scale), o.y + px((y - r) * scale)), size: size(px(2.0 * r * scale), px(2.0 * r * scale)) };
                g.paint_quad(olo_kit::fill(b, ink).corner_radii(px(r * scale)));
            }
        }
    }
}

/// A PDF: a page with a red band across it, as Olo draws one, and what it is
/// in the band. (The same as in a mail: `sign` in `page/src/web.rs`.)
pub fn pdf(g: &mut Painter, middle: Point<Pixels>, ink: Hsla) {
    mark_of(g, Mark::Pdf, middle, 20.0, ink);
    let band = Bounds { origin: point(middle.x - px(10.0), middle.y - px(3.0)), size: size(px(20.0), px(9.0)) };
    let band = style::snap(g, band);
    g.paint_quad(olo_kit::fill(band, style::c([0xd8, 0x32, 0x2c, 0xff])));
    style::label(g, band.center().x, band.center().y, style::Align::Center, "PDF", 7.0, bold(), style::c([0xff, 0xff, 0xff, 0xff]));
}

/// The colours an account can have. They are for the ring around a letter
/// and the square in the sidebar.
pub const ACCOUNTS: [Rgba; 8] = [
    [0x2f, 0x73, 0xc9, 0xff],
    [0x2f, 0x9e, 0x6b, 0xff],
    [0xd0, 0x7a, 0x2c, 0xff],
    [0x8e, 0x5b, 0xc4, 0xff],
    [0xc9, 0x4f, 0x7c, 0xff],
    [0x2a, 0x96, 0xa5, 0xff],
    [0x9a, 0x7b, 0x3f, 0xff],
    [0x6c, 0x74, 0x80, 0xff],
];

pub fn account(n: usize, ground: Rgba) -> Rgba {
    readable(ACCOUNTS[n % ACCOUNTS.len()], ground, 2.6)
}

/// The colour of a link and of the dot that says unread, on `ground`.
pub fn accent(p: &Palette, ground: Rgba) -> Rgba {
    readable(p.hue_text(Hue::Blue), ground, 4.5)
}

/// A label's name over a mail: what is behind it, and its sign.
/// Gmail's own pairs of colours are made to stand on white. Here a
/// label is its one colour, thin behind the words and whole in the sign.
pub fn label(colour: Option<(mailroom_engine::model::Rgb, mailroom_engine::model::Rgb)>, p: &Palette) -> (Rgba, Rgba) {
    let sign = label_sign(colour, p, p.document_background);
    let behind = mix(p.document_background, sign, if p.mode == ThemeMode::Light { 0.1 } else { 0.2 });
    (behind, readable(sign, behind, 3.0))
}

/// One colour for a label: of its sign in the sidebar.
pub fn label_sign(colour: Option<(mailroom_engine::model::Rgb, mailroom_engine::model::Rgb)>, p: &Palette, ground: Rgba) -> Rgba {
    let Some((ink, back)) = colour else { return mix(ground, p.panel_text, 0.6) };
    let (ink, back) = ([ink.0, ink.1, ink.2, 255], [back.0, back.1, back.2, 255]);
    // (Whichever of the two has more colour in it.)
    let much = |c: Rgba| c[..3].iter().max().unwrap() - c[..3].iter().min().unwrap();
    readable(if much(back) > 60 || much(back) >= much(ink) { back } else { ink }, ground, 2.4)
}

/// The colour of Priority.
pub struct Priority {
    pub ground: Rgba,
    pub line: Rgba,
    pub ink: Rgba,
}

pub fn priority(p: &Palette) -> Priority {
    if p.mode == ThemeMode::Light {
        Priority { ground: [0xff, 0xf6, 0xdc, 0xff], line: [0xe6, 0xcf, 0x8c, 0xff], ink: [0x7a, 0x52, 0x00, 0xff] }
    } else {
        let ground = mix(p.document_background, [0xf0, 0xc0, 0x40, 0xff], 0.12);
        Priority { ground, line: mix(ground, [0xf0, 0xc0, 0x40, 0xff], 0.3), ink: readable([0xf0, 0xcc, 0x6a, 0xff], ground, 4.5) }
    }
}

/// Behind a word that was looked for.
pub fn found(p: &Palette) -> Rgba {
    if p.mode == ThemeMode::Light { [0xff, 0xe0, 0x7a, 0xff] } else { mix(p.document_background, [0xf0, 0xc0, 0x40, 0xff], 0.38) }
}

/// The star's own yellow.
pub fn star(ground: Rgba) -> Hsla {
    style::c(readable([0xe0, 0x9b, 0x12, 0xff], ground, 2.2))
}

/// The tick of Done, wherever it finishes a mail. (A tick that says how
/// something is, such as Seen, has the colour of the words beside it.)
pub fn done(p: &Palette, ground: Rgba) -> Hsla {
    style::c(readable(p.hue_text(Hue::Green), ground, 3.5))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drawing with a slip in its path would show as nothing.
    #[test]
    fn every_drawing_can_be_read() {
        for (k, pieces) in DRAWN {
            for p in *pieces {
                let (P::Line(_, d) | P::Full(d)) = p else { continue };
                assert!(path(d, point(px(0.0), px(0.0)), 1.0, PathBuilder::stroke(px(1.0))).is_some(), "{k:?}: {d}");
                assert!(d.split_whitespace().all(|w| w == "Z" || w.trim_start_matches(['M', 'L', 'C']).parse::<f32>().is_ok_and(|n| (0.0..=13.0).contains(&n))), "{k:?}: {d}");
            }
        }
    }
}
