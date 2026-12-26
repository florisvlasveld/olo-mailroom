//! A person in a list and on the page: the first letter of their name on
//! their colour, with the account's colour around it.

use mailroom_engine::model::Address;
use olo_kit::{Painter, Pixels, Point, person, px, style};
use olo_theme::{Hue, Palette, Rgba, ThemeMode, mix, readable};

use crate::marks;

pub fn letter(a: &Address) -> String {
    a.shown().chars().find(|c| c.is_alphanumeric()).and_then(|c| c.to_uppercase().next()).unwrap_or('?').to_string()
}

/// Olo's own people have five hues, those that never mean a state. In a list
/// of mail that is too few to tell people apart, so there are three more.
/// Red isn't one of them.
const HUES: [Hue; 8] = [Hue::Teal, Hue::Blue, Hue::Purple, Hue::Pink, Hue::Brown, Hue::Green, Hue::Orange, Hue::Gray];

fn hue(address: &str) -> Hue {
    // (The upper half: the lower bits of this sum hardly differ between
    // addresses that end alike.)
    HUES[(person::id_of(address) as u64 >> 32) as usize % HUES.len()]
}

/// The colour behind the letter, and the letter's. An address has the same
/// one everywhere.
pub fn colours(a: &Address, p: &Palette) -> (Rgba, Rgba) {
    let ink = if p.mode == ThemeMode::Light { [255, 255, 255, 255] } else { mix(p.panel_background, [0, 0, 0, 255], 0.6) };
    (readable(p.hue(hue(&a.email)), ink, 4.0), ink)
}

/// A person at `middle`, `across` points wide without the ring.
pub fn face(g: &mut Painter, middle: Point<Pixels>, across: f32, who: &Address, ring: Option<Rgba>, p: &Palette) {
    let r = style::snap_centred(g, middle, across, across);
    if let Some(c) = ring {
        let (line, gap) = (marks::whole(g, 2.0), marks::whole(g, 1.5));
        let out = r.size.width / 2.0 + px(gap + line);
        g.paint_sector(r.center(), out - px(line), out, 0.0, std::f32::consts::TAU, style::c(c));
    }
    let (fill, ink) = colours(who, p);
    g.paint_sector(r.center(), px(0.0), r.size.width / 2.0, 0.0, std::f32::consts::TAU, style::c(fill));
    style::label(g, r.center().x, r.center().y, style::Align::Center, letter(who), (across * 0.46).round(), marks::bold(), style::c(ink));
}
