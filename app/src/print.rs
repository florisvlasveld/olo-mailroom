//! A conversation on paper. A page process of its own lays it out as wide as
//! the paper and gives a picture of each sheet, and Olo makes a PDF of them
//! for a printer or a file. The words go under their picture, so a mail that
//! was saved can be searched.
use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
};

use mailroom_wire::{Ask, Look, Part, Sheet, Title, Told, Words};
use olo_print::{Font, Item, Page, Paper, ipp, panel::Choice};

use crate::{
    lay::Id,
    mail::Conv,
    room::{Engine, Said},
    words::w,
};

/// Its page has this number, which no page in a window has.
pub const PAGE: u64 = u64::MAX;
/// White at the edges, and more at the foot for its line, in points.
const EDGE: f32 = 36.0;
const FOOT: f32 = 22.0;
/// The page's points are smaller than those of paper.
const POINT: f32 = 72.0 / 96.0;
/// Pixels to one of the page's points: 288 to an inch.
const SHARP: f64 = 3.0;

/// What is to be printed, as it was when that was asked.
pub struct Job {
    pub id: Id,
    pub conv: Arc<Conv>,
    /// The person asked for the pictures in it.
    pub allowed: bool,
    pub title: Title,
    pub parts: Vec<Part>,
}

/// What the page process needs from the window, or how it ended.
pub enum Step {
    Wants(u64, String),
    /// What to say, and whether it went wrong.
    Done(String),
}

/// Black on white, whatever the desktop looks like.
fn look() -> Look {
    let c = |v: &str| v.to_owned();
    Look {
        dark: false,
        ground: c("rgb(255 255 255)"),
        paper: c("rgb(255 255 255)"),
        ink: c("rgb(0 0 0)"),
        quiet: c("rgb(85 85 85)"),
        line: c("rgb(180 180 180)"),
        accent: c("rgb(20 70 160)"),
        button: std::array::from_fn(|_| c("rgb(255 255 255)")),
        size: 13.0,
        space: 1.0,
        print: true,
        words: Words { left_out: w("Quoted text left out").into(), forwarded: w("Forwarded message").into(), to: w("to {}").into(), ..Words::default() },
        ..crate::pane::look()
    }
}

/// Starts it. `to` hears what it needs and how it went, on another thread.
/// It stops when what comes back is dropped.
pub fn start(job: &Job, choice: Choice, file: Option<PathBuf>, to: impl Fn(Step) + Send + Sync + 'static) -> Engine {
    let paper = choice.paper;
    let wide = (paper.width - 2.0 * EDGE) / POINT;
    let high = (paper.height - 2.0 * EDGE - FOOT) / POINT;
    let name = if job.title.subject.is_empty() { w("Mail").to_string() } else { job.title.subject.clone() };
    // (Making the pictures small takes longer than taking them, and the
    // page process shouldn't wait for that.)
    let (sheets, come) = mpsc::channel::<Come>();
    let to = Arc::new(to);
    let done = to.clone();
    std::thread::spawn(move || {
        if let Some(said) = made(&come, &name, &choice, file) {
            done(Step::Done(said));
        }
    });
    let engine = Engine::for_paper(look(), (wide as u32, high as u32, SHARP), move |said| match said {
        Said::Told(Told::Wants { want, address, .. }) => to(Step::Wants(want, address)),
        Said::Told(Told::Sheets { sheets: all }) => _ = sheets.send(Come::Plan(all)),
        Said::Sheet(size, file) => _ = sheets.send(Come::Sheet(size, file)),
        Said::Ended(why) => _ = sheets.send(Come::Ended(why)),
        _ => {}
    });
    engine.ask(Ask::Show { page: PAGE, title: job.title.clone(), parts: job.parts.clone() });
    engine.ask(Ask::Sheets);
    engine
}

enum Come {
    Plan(Vec<Sheet>),
    /// Its width, height and the length of a row.
    Sheet([u32; 3], std::os::fd::OwnedFd),
    Ended(String),
}

/// Waits for all sheets and does with them what was chosen. What to say of
/// it, or nothing when nobody waits any more.
fn made(come: &mpsc::Receiver<Come>, name: &str, choice: &Choice, file: Option<PathBuf>) -> Option<String> {
    let failed = |why: &str| {
        tracing::warn!("printing: {why}");
        Some(w("The mail couldn’t be prepared for printing.").to_string())
    };
    let (mut plan, mut pages): (Vec<Sheet>, Vec<Page>) = Default::default();
    while plan.is_empty() || pages.len() < plan.len() {
        match come.recv().ok()? {
            Come::Plan(all) if all.is_empty() => return failed("the page has no sheets"),
            Come::Plan(all) => plan = all,
            Come::Sheet(size, pixels) => {
                let (n, of) = (pages.len(), plan.len());
                let Some(sheet) = plan.get(n) else { return failed("a sheet too many") };
                match page(choice.paper, sheet, size, pixels, &format!("{} · {name}", say!("Page {} of {}", n + 1, of))) {
                    Ok(p) => pages.push(p),
                    Err(why) => return failed(&why),
                }
            }
            Come::Ended(why) => return failed(&why),
        }
    }
    if let Some((from, to)) = choice.pages {
        pages = pages.into_iter().skip(from.max(1) as usize - 1).take((to + 1).saturating_sub(from.max(1)) as usize).collect();
        if pages.is_empty() {
            return Some(say!("This mail has no page {}.", from));
        }
    }
    let pdf = match olo_print::pdf(&pages, name) {
        Ok(pdf) => pdf,
        Err(why) => return failed(&why),
    };
    Some(match (&choice.printer, file) {
        (Some(printer), _) => {
            let job = ipp::Job { name: name.to_owned(), copies: choice.copies, media: Some(choice.paper.pwg.into()), pages: None, two_sided: false };
            match ipp::print(printer, &pdf, &job) {
                Ok(_) => say!("Sent to {}.", printer),
                Err(why) => say!("It wasn’t printed: {}", why),
            }
        }
        (None, Some(file)) => {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            match olo_xdg::replace_file(&file, &pdf) {
                Ok(()) => say!("Saved “{}”.", name),
                Err(why) => say!("“{}” wasn’t saved: {}", name, why),
            }
        }
        (None, None) => return None,
    })
}

/// One sheet of paper: its words, their picture over them, and its line.
fn page(paper: Paper, sheet: &Sheet, [width, height, stride]: [u32; 3], pixels: std::os::fd::OwnedFd, foot: &str) -> Result<Page, String> {
    let bytes = mailroom_wire::contents(pixels, 256 << 20).map_err(|e| e.to_string())?;
    let picture = png(&bytes, width, height, stride).ok_or("a sheet that can’t be read")?;
    let mut items: Vec<Item> = sheet
        .words
        .iter()
        .map(|t| Item::Text {
            x: EDGE + t.x as f32 * POINT,
            y: EDGE + (t.y + t.high * 0.78) as f32 * POINT,
            text: t.text.clone(),
            font: Font::default(),
            size: t.high as f32 * 0.74 * POINT,
            color: [255; 3],
            width: 0.0,
            underline: false,
            strike: false,
        })
        .collect();
    let scale = POINT / SHARP as f32;
    items.push(Item::Image { x: EDGE, y: EDGE, w: width as f32 * scale, h: height as f32 * scale, data: Arc::new(picture) });
    let foot = foot.chars().take(110).collect();
    items.push(Item::Text { x: EDGE, y: paper.height - EDGE, text: foot, font: Font::default(), size: 8.0, color: [110; 3], width: 0.0, underline: false, strike: false });
    Ok(Page { width: paper.width, height: paper.height, items })
}

/// Rows of blue, green, red and one more as a PNG.
fn png(bytes: &[u8], width: u32, height: u32, stride: u32) -> Option<Vec<u8>> {
    let (row, stride) = (width as usize * 4, stride as usize);
    if width == 0 || height == 0 || stride < row || bytes.len() < stride * (height as usize - 1) + row {
        return None;
    }
    let rgb: Vec<u8> = bytes.chunks(stride).take(height as usize).flat_map(|r| r[..row].as_chunks::<4>().0).flat_map(|p| [p[2], p[1], p[0]]).collect();
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, width, height);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::Fast);
    e.write_header().ok()?.write_image_data(&rgb).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_keeps_its_colours_and_its_rows() {
        // Two rows of one pixel, with something else after each.
        let made = png(&[1, 2, 3, 0, 9, 9, 9, 9, 4, 5, 6, 0], 1, 2, 8).unwrap();
        let mut read = png::Decoder::new(std::io::Cursor::new(made)).read_info().unwrap();
        let mut out = vec![0; read.output_buffer_size().unwrap()];
        read.next_frame(&mut out).unwrap();
        assert_eq!(out, [3, 2, 1, 6, 5, 4]);
        assert_eq!(png(&[0; 7], 1, 2, 4), None, "a row is missing");
        assert_eq!(png(&[0; 8], 2, 1, 4), None, "a row is longer than it says");
    }
}
