//! A signature with a layout of its own, as a picture under the letter: what
//! others will see. The page process draws it once, and it is kept for every
//! letter that has it. Until it is there, and when it can't be made, the
//! letter shows the signature's words.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use mailroom_engine::clean::{self, REMOTE};
use mailroom_wire::{Ask, Look, Part, Title, Told, contents};
use olo_kit::{RenderImage, theme};
use olo_sync::Mutex;
use olo_theme::ThemeMode;

use crate::{
    pane,
    reader::from_outside,
    room::{Engine, Said},
};

/// What it depends on.
#[derive(Clone, PartialEq)]
struct Key {
    html: String,
    /// How wide it is laid out, in points, and the pixels in one, as bits.
    wide: u32,
    scale: u32,
    dark: bool,
    /// The paper behind it, the font and its size.
    look: (String, String, u64),
}

pub struct Shot {
    pub image: Arc<RenderImage>,
    /// Its size, in points.
    pub wide: f32,
    pub high: f32,
    /// A picture in it didn't come, so it is drawn again after this.
    until: Option<Instant>,
}

enum State {
    /// It is being drawn. These want to know.
    Comes(Engine, Vec<Box<dyn Fn() + Send>>),
    Is(Arc<Shot>),
    Never,
}

static KEPT: Mutex<Vec<(u64, Key, State)>> = Mutex::new(Vec::new());
/// So many are kept.
const MOST: usize = 12;
/// No signature is laid out wider, or drawn higher.
const WIDEST: u32 = 600;
const HIGHEST: u32 = 900;
/// The widths that it is laid out for: a window that is dragged smaller
/// doesn't ask for a picture at each point.
const STEP: u32 = 60;
const PAGE: u64 = 1;
const AGAIN: Duration = Duration::from_secs(300);

/// Whether the letter can show this one as it is, without a picture of it.
fn is_plain(html: &str) -> bool {
    const TAGS: [&str; 17] = ["div", "p", "br", "b", "strong", "i", "em", "u", "s", "a", "span", "font", "ul", "ol", "li", "html", "body"];
    const LAYOUT: [&str; 13] = ["background", "border", "padding", "margin", "line-height", "width", "height", "display", "float", "position", "class=", "letter-spacing", "text-transform"];
    let html = html.to_ascii_lowercase();
    let known = |t: &str| {
        let name = t.trim_start_matches('/');
        TAGS.contains(&&name[..name.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(name.len())])
    };
    html.split('<').skip(1).all(known) && !LAYOUT.iter().any(|l| html.contains(l))
}

/// The picture of a signature in this much room. None: it isn't there, or
/// not yet, and then `heard` is called when it is.
pub fn picture(html: &str, across: f32, scale: f32, heard: impl Fn() + Send + 'static) -> Option<Arc<Shot>> {
    if html.trim().is_empty() || across < 40.0 || is_plain(html) {
        return None;
    }
    let p = theme::palette();
    let look = Look { bare: true, print: true, dark: false, ground: pane::look().paper, ..pane::look() };
    let wide = (across as u32).min(WIDEST) / STEP * STEP;
    let wide = if wide == 0 { across as u32 } else { wide };
    let key = Key { html: html.to_owned(), wide, scale: scale.to_bits(), dark: p.mode != ThemeMode::Light, look: (look.paper.clone(), look.font.clone(), look.size.to_bits()) };
    let mut kept = KEPT.lock().unwrap();
    // (It serves as one of another width until the new one is there.)
    if let Some(k) = kept.iter_mut().find(|k| k.1 == key && matches!(&k.2, State::Is(s) if s.until.is_some_and(|u| u < Instant::now()))) {
        k.1.wide = 0;
    }
    match kept.iter_mut().find(|k| k.1 == key) {
        Some((_, _, State::Is(shot))) => return Some(shot.clone()),
        Some((_, _, State::Never)) => return None,
        Some((_, _, State::Comes(_, ears))) => ears.push(Box::new(heard)),
        None => {
            // (One at a time. The next is asked for when this one is there.)
            if let Some(ears) = kept.iter_mut().find_map(|k| if let State::Comes(_, ears) = &mut k.2 { Some(ears) } else { None }) {
                ears.push(Box::new(heard));
            } else {
                if kept.len() >= MOST {
                    kept.remove(0);
                }
                static NEXT: Mutex<u64> = Mutex::new(0);
                let n = {
                    let mut next = NEXT.lock().unwrap();
                    *next += 1;
                    *next
                };
                let engine = draw(n, &key, look);
                kept.push((n, key.clone(), State::Comes(engine, vec![Box::new(heard)])));
            }
        }
    }
    // The same one for another width does until then.
    kept.iter().rev().find_map(|(_, k, s)| match s {
        State::Is(shot) if (&k.html, k.scale, k.dark, &k.look) == (&key.html, key.scale, key.dark, &key.look) && shot.wide <= across => Some(shot.clone()),
        _ => None,
    })
}

fn draw(n: u64, key: &Key, look: Look) -> Engine {
    let scale = f32::from_bits(key.scale);
    let short = Arc::new(AtomicBool::new(false));
    let engine = Engine::for_paper(look, (key.wide, HIGHEST, f64::from(scale)), move |said| match said {
        // (It is the person's own, so its pictures are fetched.)
        Said::Told(Told::Wants { want, address, .. }) => match address.strip_prefix(REMOTE) {
            Some(there) => {
                let short = short.clone();
                from_outside(there.to_owned(), move |p| {
                    short.fetch_or(p.is_none(), Ordering::Relaxed);
                    with(n, |e| e.picture(want, p));
                });
            }
            None => with(n, |e| e.picture(want, None)),
        },
        Said::Told(Told::Sheets { sheets }) if sheets.is_empty() => done(n, None),
        Said::Sheet([width, height, stride], file) => {
            let shot = contents(file, 64 << 20).ok().and_then(|b| shot(&b, (width, height, stride), scale));
            let until = short.load(Ordering::Relaxed).then(|| Instant::now() + AGAIN);
            done(n, shot.map(|s| Shot { until, ..s }));
        }
        Said::Ended(why) => {
            tracing::warn!("a signature's picture: {why}");
            done(n, None);
        }
        _ => {}
    });
    let part = Part { html: Some(clean::signature(&key.html).page), designed: true, dark: key.dark, zoom: 1.0, ..Part::default() };
    engine.ask(Ask::Show { page: PAGE, title: Title::default(), parts: vec![part] });
    engine.ask(Ask::Sheets);
    engine
}

fn with(n: u64, does: impl FnOnce(&Engine)) {
    if let Some((_, _, State::Comes(engine, _))) = KEPT.lock().unwrap().iter().find(|k| k.0 == n) {
        does(engine);
    }
}

/// It is there, or never will be. Its page process ends with that.
fn done(n: u64, shot: Option<Shot>) {
    let was = {
        let mut kept = KEPT.lock().unwrap();
        let Some(k) = kept.iter_mut().find(|k| k.0 == n && matches!(k.2, State::Comes(..))) else { return };
        std::mem::replace(&mut k.2, shot.map_or(State::Never, |s| State::Is(Arc::new(s))))
    };
    if let State::Comes(_, ears) = was {
        ears.iter().for_each(|heard| heard());
    }
}

/// The picture without the empty paper at its right and its foot.
fn shot(bytes: &[u8], (width, height, stride): (u32, u32, u32), scale: f32) -> Option<Shot> {
    let (w, row) = (width as usize, stride as usize);
    if w == 0 || height == 0 || row < w * 4 || bytes.len() < row * (height as usize - 1) + w * 4 {
        return None;
    }
    let rows = || bytes.chunks(row).take(height as usize).map(|r| r[..w * 4].as_chunks::<4>().0);
    let paper = rows().next()?[w - 1];
    let (mut right, mut foot) = (0, 0);
    for (y, r) in rows().enumerate() {
        if let Some(x) = r.iter().rposition(|p| *p != paper) {
            (right, foot) = (right.max(x + 1), y + 1);
        }
    }
    if right == 0 {
        return None;
    }
    let pixels: Vec<u8> = rows().take(foot).flat_map(|r| r[..right].iter().flat_map(|p| [p[0], p[1], p[2], 255])).collect();
    let image = olo_kit::pictures::from_bgra(right as u32, foot as u32, pixels)?;
    Some(Shot { image, wide: right as f32 / scale, high: foot as f32 / scale, until: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_loses_its_empty_paper() {
        // Four by three, with one dark pixel at the second place of the
        // second row.
        let mut b = vec![250; 4 * 4 * 3];
        b[4 * 4 + 4..4 * 4 + 8].fill(10);
        let s = shot(&b, (4, 3, 16), 2.0).unwrap();
        assert_eq!((s.wide, s.high), (1.0, 1.0));
        assert!(shot(&[250; 48], (4, 3, 16), 2.0).is_none() && shot(&b, (4, 4, 16), 2.0).is_none());
    }

    #[test]
    fn only_a_layout_needs_a_picture() {
        assert!(is_plain("<div dir=\"ltr\"><b>Sam</b><br><span style=\"color:#666666\">Kade 12</span></div>") && is_plain("Sam"));
        for no in
            ["<table><tr><td>Sam</td></tr></table>", "<p>Sam <IMG src=\"https://x.example/a.png\"></p>", "<div style=\"border-left:2px solid red\">Sam</div>", "<hr>Sam", "<style>b{color:red}</style>"]
        {
            assert!(!is_plain(no), "{no}");
        }
    }
}
