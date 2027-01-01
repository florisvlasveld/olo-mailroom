//! Starts the page process (`page/`) in a room of its own and carries what
//! the two say. The room has no network, no home folder, no bus and no
//! desktop: it has the engine, the system's libraries and fonts, and the GPU.
use mailroom_wire::{Ask, Frame, Look, Told};
use olo_kit::{ExternalBuffer, ExternalFrame, ExternalMemory, ExternalPlane, FramePresentation};
use std::{
    ffi::{OsStr, OsString},
    io,
    os::fd::OwnedFd,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
};

use crate::words::w;

/// What the page process says, for the window.
pub enum Said {
    Told(Told),
    /// A picture of the page, and its size in device pixels.
    Frame(ExternalFrame, (u32, u32)),
    /// A sheet for paper: its width, height and the length of a row, and its
    /// pixels.
    Sheet([u32; 3], OwnedFd),
    /// It has gone, or never came. No designed mail can be shown.
    Ended(String),
}

/// What to say and the files with it, or that this is the end.
type Letter = Option<(Ask, Vec<OwnedFd>)>;

/// The page process. It ends when this is dropped, and says nothing more.
pub struct Engine {
    out: mpsc::Sender<Letter>,
    over: Arc<AtomicBool>,
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Release);
        _ = self.out.send(None);
    }
}

impl Engine {
    /// Starts it on threads of its own. `to` hears everything it says, on a
    /// thread that isn't the window's.
    pub fn start(look: Look, size: (u32, u32, f64), to: impl Fn(Said) + Send + Sync + 'static) -> Engine {
        Engine::begin(look, size, true, to)
    }

    /// One that nobody sees: it gives sheets for paper, and no frames.
    pub fn for_paper(look: Look, size: (u32, u32, f64), to: impl Fn(Said) + Send + Sync + 'static) -> Engine {
        Engine::begin(look, size, false, to)
    }

    fn begin(look: Look, size: (u32, u32, f64), seen: bool, to: impl Fn(Said) + Send + Sync + 'static) -> Engine {
        let (out, asks) = mpsc::channel::<Letter>();
        let back = out.clone();
        let over = Arc::new(AtomicBool::new(false));
        let quiet = over.clone();
        let to = move |said| {
            if !quiet.load(Ordering::Acquire) {
                to(said);
            }
        };
        let started = thread::Builder::new().name("Page".into()).spawn(move || {
            let why = match run(look, size, seen, asks, back, &to) {
                Ok(why) => why,
                Err(e) => say!("The engine that draws mail didn’t start: {}", e),
            };
            to(Said::Ended(why));
        });
        if let Err(e) = started {
            tracing::error!("no thread for the page: {e}");
        }
        Engine { out, over }
    }

    pub fn ask(&self, ask: Ask) {
        _ = self.out.send(Some((ask, Vec::new())));
    }

    /// A picture that `Told::Wants` asked for, or none.
    pub fn picture(&self, want: u64, picture: Option<(String, Vec<u8>)>) {
        let sent = picture.and_then(|(kind, bytes)| Some((kind, mailroom_wire::sealed(&bytes).ok()?)));
        let (kind, file) = sent.unzip();
        _ = self.out.send(Some((Ask::Picture { want, kind }, file.into_iter().collect())));
    }
}

/// Where the engine is: beside the program, or where `MAILROOM_ENGINE` says.
pub fn engine() -> io::Result<PathBuf> {
    let here = match std::env::var_os("MAILROOM_ENGINE") {
        Some(p) => PathBuf::from(p),
        None => std::env::current_exe()?.parent().and_then(Path::parent).map(|p| p.join("lib/mailroom")).unwrap_or_default(),
    };
    if here.join("libexec/mailroom-page").is_file() { Ok(here) } else { Err(io::Error::new(io::ErrorKind::NotFound, format!("{} has no engine", here.display()))) }
}

/// The layouts in memory that the desktop shows, and the number of the GPU
/// that it draws with, where Olo says so.
fn layouts() -> (Vec<u64>, Option<u64>) {
    let format = u32::from_le_bytes(*b"XR24");
    #[cfg(olo_names_the_gpu)]
    {
        let olo_kit::ExternalLayouts { modifiers, gpu, .. } = olo_kit::external_layouts(format);
        (modifiers, gpu)
    }
    #[cfg(not(olo_names_the_gpu))]
    (olo_kit::external_modifiers(format), None)
}

/// The GPU the engine draws with: the desktop's own, or the first where Olo
/// doesn't say which that is (before v2026.12.25). If its frames can't be
/// shown, `MAILROOM_GPU` names another.
fn render_node(desktop: Option<u64>) -> Option<PathBuf> {
    if let Some(named) = std::env::var_os("MAILROOM_GPU") {
        return Some(PathBuf::from(named)).filter(|n| n.starts_with("/dev/dri"));
    }
    let nodes = |folder: &Path| -> Vec<PathBuf> {
        let mut all: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.file_name()).filter(|n| n.to_string_lossy().starts_with("renderD")).collect();
        all.sort();
        all.iter().map(|n| Path::new("/dev/dri").join(n)).collect()
    };
    let named = desktop.and_then(|n| {
        // (Olo names the card or its render node. Both are nodes of one device.)
        let device = format!("/sys/dev/char/{}:{}/device/drm", libc::major(n), libc::minor(n));
        nodes(Path::new(&device)).into_iter().next()
    });
    named.or_else(|| nodes(Path::new("/dev/dri")).into_iter().next())
}

/// What bwrap is asked for.
fn room(engine: &Path, gpu: Option<&Path>) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    let mut add = |list: &[&dyn AsRef<OsStr>]| args.extend(list.iter().map(|a| a.as_ref().to_owned()));
    for one in ["--unshare-user", "--unshare-ipc", "--unshare-pid", "--unshare-net", "--unshare-uts", "--unshare-cgroup-try", "--die-with-parent", "--new-session", "--clearenv"] {
        add(&[&one]);
    }
    add(&[&"--ro-bind", &"/usr", &"/usr"]);
    for path in ["/bin", "/sbin", "/lib", "/lib64"] {
        match std::fs::read_link(path) {
            Ok(to) => add(&[&"--symlink", &to, &path]),
            Err(_) => add(&[&"--ro-bind-try", &path, &path]),
        }
    }
    // (What libraries and fonts need of /etc, and nothing about the person.)
    for path in ["/etc/fonts", "/etc/ld.so.cache", "/etc/ld.so.conf", "/etc/ld.so.conf.d", "/etc/alternatives", "/etc/glvnd", "/etc/egl", "/etc/drirc", "/etc/crypto-policies", "/var/cache/fontconfig"]
    {
        add(&[&"--ro-bind-try", &path, &path]);
    }
    add(&[&"--dev", &"/dev", &"--proc", &"/proc", &"--tmpfs", &"/tmp", &"--tmpfs", &"/run", &"--dir", &"/run/mailroom", &"--dir", &"/run/home"]);
    for path in ["/sys/block", "/sys/bus", "/sys/class", "/sys/dev", "/sys/devices"] {
        add(&[&"--ro-bind", &path, &path]);
    }
    if let Some(gpu) = gpu {
        add(&[&"--dev-bind", &gpu, &gpu]);
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        for fonts in [".local/share/fonts", ".fonts", ".config/fontconfig"] {
            add(&[&"--ro-bind-try", &home.join(fonts), &Path::new("/run/home").join(fonts)]);
        }
    }
    add(&[&"--ro-bind", &engine, &"/mailroom"]);
    for (name, value) in [("HOME", "/run/home"), ("XDG_RUNTIME_DIR", "/run/mailroom"), ("PATH", "/usr/bin"), ("LANG", "C.UTF-8"), ("LD_LIBRARY_PATH", "/mailroom/lib")] {
        add(&[&"--setenv", &name, &value]);
    }
    add(&[&"--chdir", &"/", &"--", &"/mailroom/libexec/mailroom-page"]);
    args
}

/// Starts the page process in its room. What it writes when something goes
/// wrong stands with what we write.
fn spawn(args: &[OsString]) -> io::Result<(OwnedFd, Child)> {
    let (ours, theirs) = mailroom_wire::pair()?;
    let child = Command::new("bwrap").args(args).stdin(Stdio::from(theirs)).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn().map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => io::Error::new(e.kind(), say!("“{}” isn’t on this computer.", "bubblewrap")),
        _ => e,
    })?;
    Ok((ours, child))
}

fn run(look: Look, (width, height, scale): (u32, u32, f64), seen: bool, asks: mpsc::Receiver<Letter>, back: mpsc::Sender<Letter>, to: &(impl Fn(Said) + Send + Sync + 'static)) -> io::Result<String> {
    let engine = engine()?;
    let (modifiers, desktop) = if seen { layouts() } else { Default::default() };
    let gpu = render_node(desktop).filter(|_| !modifiers.is_empty());
    let (ours, mut child) = spawn(&room(&engine, gpu.as_deref()))?;
    let start = Ask::Start { gpu: gpu.map(|g| g.to_string_lossy().into_owned()), modifiers, look, width, height, scale };
    mailroom_wire::send(&ours, &start, &[])?;
    let write = ours.try_clone()?;
    let writer = thread::Builder::new().name("Page out".into()).spawn(move || {
        while let Ok(Some((ask, files))) = asks.recv() {
            let files: Vec<_> = files.iter().map(std::os::fd::AsFd::as_fd).collect();
            if mailroom_wire::send(&write, &ask, &files).is_err() {
                break;
            }
        }
        // The window has gone, or the page process has. Without the socket
        // both sides end.
        _ = shut(&write);
    })?;
    // (For the frames, which say when they were shown and are free.)
    let back = Arc::new(olo_sync::Mutex::new(Some(back)));
    // To Olo a buffer's number means the same memory for as long as Mailroom
    // runs, and each page process counts from 1.
    static STARTED: AtomicU64 = AtomicU64::new(1);
    let series = STARTED.fetch_add(1, Ordering::Relaxed);
    let mut why = String::from(w("The engine that draws mail stopped."));
    loop {
        let (told, files) = match mailroom_wire::receive::<Told>(&ours) {
            Ok(next) => next,
            Err(e) => {
                if e.kind() != io::ErrorKind::UnexpectedEof {
                    tracing::warn!("the page process said something wrong: {e}");
                }
                break;
            }
        };
        match told {
            Told::Frame(f) if !seen => {
                for ask in [Ask::Shown { frame: f.frame }, Ask::Free { frame: f.frame }] {
                    if let Some(back) = &*back.lock().unwrap() {
                        _ = back.send(Some((ask, Vec::new())));
                    }
                }
            }
            Told::Sheet { width, height, stride } => {
                if let Some(file) = files.into_iter().next() {
                    to(Said::Sheet([width, height, stride], file));
                }
            }
            Told::Frame(f) => {
                let size = (f.width, f.height);
                match frame(f, files, series, back.clone()) {
                    Ok(f) => to(Said::Frame(f, size)),
                    Err(e) => tracing::warn!("a frame of the page can't be shown: {e}"),
                }
            }
            Told::Refused { why: it } => why = say!("Mail can’t be shown safely here: {}", it),
            told => to(Said::Told(told)),
        }
    }
    // (The writer may be waiting for something to say.)
    if let Some(back) = back.lock().unwrap().take() {
        _ = back.send(None);
    }
    _ = shut(&ours);
    end(&mut child);
    _ = writer.join();
    Ok(why)
}

/// Draws a mail that nobody sees, and says with what. For `mailroom --engine`,
/// which the installer asks.
pub fn check() -> io::Result<String> {
    let (ours, mut child) = spawn(&room(&engine()?, None))?;
    let tried = first_page(&ours);
    _ = shut(&ours);
    end(&mut child);
    tried
}

fn first_page(ours: &OwnedFd) -> io::Result<String> {
    let wait = libc::timeval { tv_sec: 30, tv_usec: 0 };
    // SAFETY: an option of a live socket. Without it this could wait for ever.
    unsafe { libc::setsockopt(std::os::fd::AsRawFd::as_raw_fd(ours), libc::SOL_SOCKET, libc::SO_RCVTIMEO, (&raw const wait).cast(), size_of_val(&wait) as u32) };
    mailroom_wire::send(ours, &Ask::Start { gpu: None, modifiers: Vec::new(), look: look(), width: 600, height: 400, scale: 1. }, &[])?;
    let part = mailroom_wire::Part { html: Some("<p>Mailroom</p>".into()), designed: true, ..Default::default() };
    mailroom_wire::send(ours, &Ask::Show { page: 1, title: mailroom_wire::Title::default(), parts: vec![part] }, &[])?;
    let (mut name, mut drawn) = (None, false);
    loop {
        match mailroom_wire::receive::<Told>(ours) {
            Ok((Told::Ready { engine }, _)) => name = Some(engine),
            Ok((Told::Frame(f), _)) => {
                drawn = true;
                mailroom_wire::send(ours, &Ask::Shown { frame: f.frame }, &[])?;
            }
            Ok((Told::Refused { why }, _)) => return Err(io::Error::other(say!("Mail can’t be shown safely here: {}", why))),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Err(io::Error::other(w("The engine that draws mail stopped.").to_string())),
            Err(e) => return Err(e),
        }
        if let (Some(name), true) = (&name, drawn) {
            return Ok(name.clone());
        }
    }
}

/// Black on white, where nobody sees it.
fn look() -> Look {
    let c = |v: &str| v.to_owned();
    Look {
        dark: false,
        ground: c("rgb(240 240 240)"),
        paper: c("rgb(255 255 255)"),
        ink: c("rgb(0 0 0)"),
        quiet: c("gray"),
        line: c("silver"),
        accent: c("blue"),
        button: [c("black"), c("white"), c("silver")],
        font: c("Noto Sans"),
        mono: c("Noto Sans Mono"),
        size: 13.,
        space: 1.,
        print: false,
        bare: false,
        words: mailroom_wire::Words { save_all: c("Save All"), ..Default::default() },
    }
}

fn shut(socket: &OwnedFd) -> io::Result<()> {
    use std::os::fd::AsRawFd as _;
    // SAFETY: a call on a live socket.
    if unsafe { libc::shutdown(socket.as_raw_fd(), libc::SHUT_RDWR) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// It ends by itself when the socket closes. If it hangs it is killed, and
/// everything in its room with it.
fn end(child: &mut Child) {
    for _ in 0..40 {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        thread::sleep(std::time::Duration::from_millis(50));
    }
    _ = child.kill();
    _ = child.wait();
}

type Back = Arc<olo_sync::Mutex<Option<mpsc::Sender<Letter>>>>;

/// A frame for the desktop. The page process hears when the screen shows it,
/// which lets it draw the next, and when its memory is free.
fn frame(f: Frame, files: Vec<OwnedFd>, series: u64, back: Back) -> io::Result<ExternalFrame> {
    if files.len() != f.planes.len() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let tell = move |ask: Ask| {
        if let Some(back) = &*back.lock().unwrap() {
            _ = back.send(Some((ask, Vec::new())));
        }
    };
    let (free, number) = (tell.clone(), f.frame);
    let buffer = ExternalBuffer {
        id: series << 32 | f.buffer & 0xffff_ffff,
        width: f.width,
        height: f.height,
        fourcc: f.fourcc,
        modifier: f.modifier,
        planes: f.planes.iter().zip(files).map(|(p, file)| ExternalPlane { fd: Arc::new(file), offset: p.offset, stride: p.stride }).collect(),
        released: Arc::new(move |_| free(Ask::Free { frame: number })),
        // (The frame around it hears that.)
        #[cfg(olo_names_the_gpu)]
        refused: None,
    };
    let memory = if f.plain { ExternalMemory::Bitmap } else { ExternalMemory::DmaBuf };
    let refused = Arc::new(move |_| tracing::warn!("the desktop didn't take frame {number}"));
    let frame = ExternalFrame::checked(buffer, memory, [f.width, f.height], f.damage, refused)?;
    Ok(frame.on_presentation(move |_: FramePresentation| tell(Ask::Shown { frame: number })))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The card and its render node lead to the same node, and a number that
    /// is no GPU to the first one.
    #[test]
    fn the_desktops_gpu_is_found() {
        use std::os::unix::fs::MetadataExt as _;
        let Some(first) = render_node(None) else { return };
        assert_eq!(render_node(Some(libc::makedev(1, 3))), Some(first));
        for node in std::fs::read_dir("/dev/dri").unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("renderD")) {
            let number = node.metadata().unwrap().rdev();
            assert_eq!(render_node(Some(number)), Some(node.path()));
            for sister in std::fs::read_dir(format!("/sys/dev/char/{}:{}/device/drm", libc::major(number), libc::minor(number))).unwrap().flatten() {
                if let Ok(card) = std::fs::metadata(Path::new("/dev/dri").join(sister.file_name())) {
                    assert_eq!(render_node(Some(card.rdev())), Some(node.path()));
                }
            }
        }
    }
    use mailroom_wire::{Chip, Heading, Paper, Part, People, Place, Pointer, Title, Who, receive, send};
    use std::time::Duration;

    /// A page process that draws to plain memory, and what it said so far.
    struct Page {
        socket: OwnedFd,
        child: Child,
        heard: Vec<Told>,
        pictures: Vec<(Frame, Vec<OwnedFd>)>,
    }

    impl Drop for Page {
        fn drop(&mut self) {
            _ = shut(&self.socket);
            end(&mut self.child);
        }
    }

    /// A mail with colours of its own: nothing is added to it.
    fn part(html: &str) -> Part {
        Part { html: Some(html.into()), designed: true, ..Part::default() }
    }

    /// The colour of a frame at a point.
    fn point((f, files): &(Frame, Vec<OwnedFd>), x: f64, y: f64) -> [u8; 3] {
        let bytes = mailroom_wire::contents(files[0].try_clone().unwrap(), 64 << 20).unwrap();
        let i = y as usize * f.planes[0].stride as usize + x as usize * 4;
        [bytes[i + 2], bytes[i + 1], bytes[i]]
    }

    impl Page {
        fn with(args: &[OsString]) -> Page {
            let (socket, child) = spawn(args).expect("bwrap");
            let page = Page { socket, child, heard: Vec::new(), pictures: Vec::new() };
            let wait = libc::timeval { tv_sec: 20, tv_usec: 0 };
            // SAFETY: an option of a live socket. Without it a test could
            // wait for ever.
            unsafe { libc::setsockopt(std::os::fd::AsRawFd::as_raw_fd(&page.socket), libc::SOL_SOCKET, libc::SO_RCVTIMEO, (&raw const wait).cast(), size_of_val(&wait) as u32) };
            page.ask(Ask::Start { gpu: None, modifiers: Vec::new(), look: look(), width: 600, height: 400, scale: 1. });
            page
        }

        fn new() -> Page {
            Page::with(&room(&engine().expect("MAILROOM_ENGINE names the engine"), None))
        }

        fn ask(&self, ask: Ask) {
            send(&self.socket, &ask, &[]).unwrap();
        }

        fn show(&self, page: u64, mails: &[&str]) {
            self.ask(Ask::Show { page, title: Title::default(), parts: mails.iter().map(|html| part(html)).collect() });
        }

        /// The middle of something of ours, once it is on the page.
        fn thing(&mut self, act: &str) -> (f64, f64) {
            let find = |t: &Told| match t {
                Told::Laid { things, .. } => Some(things.iter().find(|t| t.act == act).map(|t| (t.at[0] + t.at[2] / 2., t.at[1] + t.at[3] / 2.))),
                _ => None,
            };
            if let Some(Some(at)) = self.heard.iter().rev().find_map(find) {
                return at;
            }
            self.until(|t| find(t).flatten())
        }

        /// Goes on until it says this. Every frame counts as shown.
        fn until<T>(&mut self, mut this: impl FnMut(&Told) -> Option<T>) -> T {
            loop {
                let (told, files) = receive::<Told>(&self.socket).unwrap_or_else(|e| panic!("{e}, after {:?}", self.heard));
                if let Told::Frame(f) = &told {
                    self.ask(Ask::Shown { frame: f.frame });
                    if let Some((before, _)) = self.pictures.last() {
                        self.ask(Ask::Free { frame: before.frame });
                    }
                    self.pictures.push((f.clone(), files));
                }
                let found = this(&told);
                self.heard.push(told);
                if let Some(found) = found {
                    return found;
                }
            }
        }

        fn whole(&mut self, page: u64) -> Vec<Place> {
            let mut last = Vec::new();
            self.until(|t| match t {
                Told::Laid { page: p, parts, .. } if *p == page => {
                    last = parts.clone();
                    None
                }
                Told::Whole { page: p } if *p == page => Some(()),
                _ => None,
            });
            last
        }

        fn click(&self, x: f64, y: f64) {
            for (what, held) in [(Pointer::Move, 0), (Pointer::Down, 0), (Pointer::Up, 1)] {
                self.ask(Ask::Pointer { what, x, y, button: u32::from(what != Pointer::Move), count: 1, held, shift: false, ctrl: false, alt: false });
            }
        }
    }

    const OLD: &str = "<body style='margin:0'><div style='width:100;height:300;background:#c00'></div>";
    const NEW: &str = "<!doctype html><body style='margin:0'><div style='height:120px;background:#00c'></div>";

    #[test]
    fn each_mail_has_its_own_height_by_the_rules_it_was_made_for() {
        let mut p = Page::new();
        // A length without a unit counts in a mail without a doctype only.
        p.show(1, &[OLD, NEW, "<!doctype html><body style='margin:0'><div style='height:300'>x</div>"]);
        let at = p.whole(1);
        assert_eq!(at.len(), 3);
        assert_eq!([at[0].height.round(), at[1].height.round()], [302., 122.], "with the lines around a message");
        assert!(at[2].height < 60., "{at:?}");
        assert!(at[1].top >= 302. && at[2].top > at[1].top);
        // The first is red where it is, in the first frame that has it.
        let red = |(f, files): &(Frame, Vec<OwnedFd>)| {
            let bytes = mailroom_wire::contents(files[0].try_clone().unwrap(), 64 << 20).unwrap();
            let i = (150 * f.planes[0].stride + 50 * 4) as usize;
            bytes[i..i + 3] == [0, 0, 0xcc]
        };
        while !p.pictures.last().is_some_and(red) {
            p.until(|t| matches!(t, Told::Frame(_)).then_some(()));
        }
        let (f, _) = p.pictures.last().unwrap();
        assert_eq!((f.width, f.height, f.plain), (600, 400, true));
    }

    #[test]
    fn a_wide_mail_is_made_to_fit() {
        let mut p = Page::new();
        p.show(1, &["<!doctype html><body style='margin:0'><table width=800 cellspacing=0 cellpadding=0><tr><td height=400></table>"]);
        let high = p.whole(1)[0].height;
        assert!((275. ..=302.).contains(&high), "400 high in 570 of 800 is {high}");
        // And it follows the window.
        p.ask(Ask::Size { width: 900, height: 400, scale: 1. });
        p.until(|t| matches!(t, Told::Laid { parts, .. } if (400. ..=402.).contains(&parts[0].height)).then_some(()));
    }

    #[test]
    fn a_link_is_told_of_and_opens_nothing() {
        let mut p = Page::new();
        let link = |to: &str, more: &str| format!("<!doctype html><body style='margin:0;font:20px/40px sans-serif'><a href='{to}' {more} style='display:block'>words</a>");
        let mails = [
            link("https://example.com/a?b=1", ""),
            link("https://example.com/new", "target=_blank"),
            link("https://example.com/top", "target=_top"),
            link("mailto:noor@example.com", ""),
            link("javascript:document.body.remove()", ""),
            link("offers/today", ""),
            link("file:///etc/passwd", ""),
        ];
        p.show(1, &mails.iter().map(String::as_str).collect::<Vec<_>>());
        let at = p.whole(1);
        let real = ["https://example.com/a?b=1", "https://example.com/new", "https://example.com/top", "mailto:noor@example.com"];
        for (i, to) in real.iter().enumerate() {
            p.click(20., at[i].top + 20.);
            assert_eq!(p.until(|t| if let Told::Clicked { link } = t { Some(link.clone()) } else { None }), *to);
        }
        for i in [4, 5, 6] {
            p.click(20., at[i].top + 20.);
        }
        // The page is still the same one, and it goes on.
        p.show(2, &[NEW]);
        assert_eq!(p.whole(2).len(), 1);
        // The last three are no links, not under the pointer either.
        for t in &p.heard {
            if let Told::Clicked { link } | Told::Over { link: Some(link), .. } = t {
                assert!(real.contains(&link.as_str()), "{link}");
            }
        }
    }

    /// What an agent reads of the links, and that a click in the middle of
    /// each one is a click on it.
    #[test]
    fn every_link_is_listed_where_a_click_lands_on_it() {
        let mut p = Page::new();
        let mails = [
            // Over two lines, around a picture and around a block.
            "<!doctype html><body style='margin:0;font:20px/24px sans-serif'><p style='margin:0;width:200px'>Do you see <a href='https://example.com/two'>the long road\n to it</a> there?</p>\
             <a href='https://example.com/picture'><img alt='The harbour' width=120 height=60 src='data:,'></a>\
             <p><a href='https://example.com/block'><div style='padding:12px;width:200px'>Read more</div></a></p>",
            // Made for a wider window, so it is drawn smaller.
            "<!doctype html><body style='margin:0'><table width=1000 cellspacing=0 cellpadding=0><tr><td height=60>x<td align=right><a href='https://example.com/right'>right</a></table>",
            // Links that nobody sees or that lead nowhere, and one to a place in the mail.
            "<!doctype html><body><a href='https://example.com/none' style='display:none'>none</a><a href='https://example.com/hidden' style='visibility:hidden'>hidden</a>\
             <a href='javascript:0'>script</a><a href='offers/today'>offers</a><a href='#end'>To the end</a><i id=end></i><a href='https://example.com/bare'><img width=20 height=20 src='data:,'></a>",
        ];
        for (n, mail) in mails.iter().enumerate() {
            p.show(n as u64 + 1, &[mail]);
            p.whole(n as u64 + 1);
            let links = p.heard.iter().rev().find_map(|t| if let Told::Laid { links, .. } = t { Some(links.clone()) } else { None }).unwrap();
            let said: Vec<_> = links.iter().map(|l| (l.name.as_str(), l.to.strip_prefix("https://example.com").unwrap_or(&l.to))).collect();
            match n {
                0 => assert_eq!(said, [("the long road to it", "/two"), ("The harbour", "/picture"), ("Read more", "/block")]),
                1 => assert_eq!(said, [("right", "/right")]),
                _ => assert_eq!(said, [("To the end", "#end"), ("", "/bare")]),
            }
            for l in links.iter().filter(|l| !l.to.starts_with('#')) {
                p.ask(Ask::Pointer { what: Pointer::Move, x: 599., y: 399., button: 0, count: 1, held: 0, shift: false, ctrl: false, alt: false });
                p.ask(Ask::Pointer { what: Pointer::Move, x: l.at[0] + l.at[2] / 2., y: l.at[1] + l.at[3] / 2., button: 0, count: 1, held: 0, shift: false, ctrl: false, alt: false });
                assert_eq!(p.until(|t| if let Told::Over { link: Some(to), .. } = t { Some(to.clone()) } else { None }), l.to, "{l:?}");
            }
        }
    }

    #[test]
    fn a_link_within_a_mail_says_where_to_go() {
        let mut p = Page::new();
        p.show(
            1,
            &[NEW, "<!doctype html><body style='margin:0;font:20px/40px sans-serif'><a href='#the%20end' style='display:block'>words</a><div style='height:900px'></div><h1 id='the end'>x</h1>"],
        );
        let at = p.whole(1);
        p.click(20., at[1].top + 20.);
        let to = p.until(|t| if let Told::Seek { to, .. } = t { Some(*to) } else { None });
        assert!(to > at[1].top + 940. && to < at[1].top + at[1].height, "{to} in {at:?}");
        assert!(!p.heard.iter().any(|t| matches!(t, Told::Clicked { .. })));
    }

    #[test]
    fn a_hostile_mail_stays_where_it_is_and_asks_only_us() {
        let mut p = Page::new();
        let mail = "<!doctype html><title>x</title><meta http-equiv=refresh content='0;url=https://example.com/away'>\
            <link rel=preconnect href=https://example.com><link rel=stylesheet href=https://example.com/a.css><style>@import 'https://example.com/b.css';div{background:url(https://example.com/c.png)}</style>\
            <body style='margin:0' onload='document.body.style.height=\"5000px\"'><script>document.body.style.height='5000px'</script><img src=x: onerror='document.body.style.height=\"5000px\"'>\
            <img src='cid:logo@example.com' width=50 height=50><img src='https://example.com/spy.gif'><iframe src='https://example.com/'></iframe><iframe src='olo-mail://page/1/0'></iframe><iframe src='?'></iframe><iframe src='../1/'></iframe><iframe src='#x'></iframe>\
            <object data='https://example.com/o'></object><form action='https://example.com/f'><input autofocus></form><div style='height:100px'>words</div>";
        p.show(1, &[mail]);
        let asked = |p: &Page| p.heard.iter().filter_map(|t| if let Told::Wants { address, want, .. } = t { Some((address.clone(), *want)) } else { None }).collect::<Vec<_>>();
        p.until(|t| matches!(t, Told::Wants { .. }).then_some(()));
        for (_, want) in asked(&p) {
            p.ask(Ask::Picture { want, kind: None });
        }
        let at = p.whole(1);
        assert!(at[0].height < 5000., "a script of the mail ran: {at:?}");
        // Time for the refresh to try.
        std::thread::sleep(Duration::from_millis(400));
        // Wider, more of it stands side by side: it is still there.
        p.ask(Ask::Size { width: 900, height: 400, scale: 1. });
        p.until(|t| matches!(t, Told::Laid { page: 1, parts, .. } if parts[0].height < at[0].height).then_some(()));
        // Its picture was asked for once: it isn't in a frame of itself.
        assert_eq!(asked(&p).into_iter().map(|a| a.0).collect::<Vec<_>>(), ["cid:logo@example.com"]);
        assert!(!p.heard.iter().any(|t| matches!(t, Told::Clicked { .. } | Told::Gone { .. })));
    }

    #[test]
    fn a_picture_in_the_mail_is_given_by_us() {
        let mut p = Page::new();
        p.show(1, &["<!doctype html><body style='margin:0'><img src='cid:a@b' style='display:block'>"]);
        let want = p.until(|t| if let Told::Wants { want, address, .. } = t { (address == "cid:a@b").then_some(*want) } else { None });
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg' width='90' height='70'/>";
        send(&p.socket, &Ask::Picture { want, kind: Some("image/svg+xml".into()) }, &[std::os::fd::AsFd::as_fd(&mailroom_wire::sealed(svg).unwrap())]).unwrap();
        assert_eq!(p.whole(1)[0].height.round(), 72.);
    }

    /// A file that is chosen has the accent round it, also once its message
    /// was folded and is open again.
    #[test]
    fn a_file_that_is_chosen_shows_it() {
        let mut p = Page::new();
        let paper = |name: &str| Paper { name: name.into(), size: "2.1 MB".into(), sign: "pdf".into(), preview: false };
        let heading = Some(Heading { initials: "M".into(), colour: "purple".into(), letters: "white".into(), name: "Mona".into(), ..Heading::default() });
        let open = Part { heading, papers: vec![paper("Cover A.pdf"), paper("Cover B.pdf")], ..part(NEW) };
        p.ask(Ask::Show { page: 1, title: Title::default(), parts: vec![open.clone()] });
        p.whole(1);
        let edges = [p.thing("file:0:0"), p.thing("file:0:1")].map(|(x, y)| (x, y - 19.));
        // (Blue is the accent of these tests.)
        let blue = |f: &(Frame, Vec<OwnedFd>), (x, y)| point(f, x, y) == [0, 0, 255];
        let mut sees = |ask: Ask, wanted: [bool; 2]| {
            p.ask(ask);
            while !p.pictures.last().is_some_and(|f| edges.map(|at| blue(f, at)) == wanted) {
                p.until(|t| matches!(t, Told::Frame(_)).then_some(()));
            }
        };
        sees(Ask::Choose { act: Some("file:0:1".into()) }, [false, true]);
        sees(Ask::Part { page: 1, at: 0, part: Part { folded: true, ..open.clone() } }, [false, false]);
        sees(Ask::Part { page: 1, at: 0, part: open }, [false, true]);
        sees(Ask::Choose { act: Some("file:0:0".into()) }, [true, false]);
        sees(Ask::Choose { act: None }, [false, false]);
    }

    /// What is clicked of ours is told by its name, and a mail that has our
    /// addresses in it can't pretend.
    #[test]
    fn what_is_ours_on_the_page() {
        let mut p = Page::new();
        let heading = |name: &str| {
            Some(Heading {
                initials: "M".into(),
                colour: "purple".into(),
                letters: "white".into(),
                name: name.into(),
                to: "to you".into(),
                when: "13:41".into(),
                first: "Here are both".into(),
                ..Heading::default()
            })
        };
        let paper = |name: &str| Paper { name: name.into(), size: "2.1 MB".into(), sign: "file".into(), preview: false };
        let title =
            Title { subject: "Cover <b>".into(), chips: vec![Chip { act: "label:Clients/Museum".into(), name: "Museum".into(), colour: "purple".into(), ground: "#eee".into() }], earlier: None };
        let fake =
            "<!doctype html><body style='margin:0;font:20px/40px sans-serif'><a href='olo-mail://act//part:0' style='display:block'>a</a><a href='olo-mail://act/x/part:0' style='display:block'>b</a>";
        // (Who it is from and to lie over what folds it.)
        let who = |n: usize| Who { act: format!("who:1:cc:{n}"), name: "Eva".into(), address: format!("eva{n}@x.example") };
        let people = vec![People { word: "Cc".into(), who: vec![who(0), who(1)], said: String::new() }];
        let mona = heading("Mona").map(|h| Heading { who: "who:1:from:0".into(), unfolds: "people:1".into(), full: true, people, ..h });
        let open = Part { heading: mona, papers: vec![paper("Cover A.pdf"), paper("Cover B.pdf")], ..part(fake) };
        let folded = Part { heading: heading("You"), folded: true, html: None, ..Part::default() };
        p.ask(Ask::Show { page: 1, title, parts: vec![folded.clone(), open] });
        let at = p.whole(1);
        assert!(at[0].height < 40. && at[1].height > 150., "{at:?}");
        for act in ["label:Clients/Museum", "part:0", "part:1", "who:1:from:0", "people:1", "who:1:cc:1", "file:1:1", "save:1"] {
            let (x, y) = p.thing(act);
            p.click(x, y);
            assert_eq!(p.until(|t| if let Told::Acted { act, page: 1 } = t { Some(act.clone()) } else { None }), act);
        }
        // The mail ends just above its files: two lines of 40 points.
        let end = p.thing("file:1:0").1 - 33.;
        for y in [end - 60., end - 20.] {
            p.click(30., y);
            // Time for the click, and then an answer from the page: what comes
            // after this can't move something else under the pointer.
            std::thread::sleep(Duration::from_millis(200));
            p.ask(Ask::Find { words: Some(format!("no {y}")), back: false });
            p.until(|t| matches!(t, Told::Found { .. }).then_some(()));
        }
        // It unfolds, and nothing else moves but what is below it.
        p.ask(Ask::Part { page: 1, at: 0, part: Part { folded: false, html: Some(NEW.into()), ..folded } });
        p.until(|t| matches!(t, Told::Laid { parts, .. } if parts[0].height > 120. && parts[1].top > at[1].top + 80.).then_some(()));
        let acted: Vec<_> = p.heard.iter().filter(|t| matches!(t, Told::Acted { .. })).cloned().collect();
        assert_eq!(acted.len(), 8, "{acted:?}");
        assert!(!p.heard.iter().any(|t| matches!(t, Told::Clicked { .. })));
    }

    /// A mail is marked read just after it opens, and then the page has
    /// another message in its place. Who had pressed something had nothing.
    #[test]
    fn a_click_outlives_a_change_of_the_message() {
        let mut p = Page::new();
        let heading = |unread| Some(Heading { name: "Mona".into(), to: "to you".into(), unread, ..Heading::default() });
        let mail = |unread, html| Part { heading: heading(unread), ..part(html) };
        p.ask(Ask::Show { page: 1, title: Title::default(), parts: vec![mail(true, OLD)] });
        let was = p.whole(1)[0].height;
        let (x, y) = p.thing("part:0");
        let does = |p: &Page, what, held| p.ask(Ask::Pointer { what, x, y, button: u32::from(what != Pointer::Move), count: 1, held, shift: false, ctrl: false, alt: false });
        does(&p, Pointer::Move, 0);
        does(&p, Pointer::Down, 0);
        std::thread::sleep(Duration::from_millis(100));
        p.ask(Ask::Part { page: 1, at: 0, part: mail(false, NEW) });
        std::thread::sleep(Duration::from_millis(300));
        does(&p, Pointer::Up, 1);
        p.until(|t| matches!(t, Told::Acted { act, .. } if act == "part:0").then_some(()));
        // And then the change is there.
        p.until(|t| matches!(t, Told::Laid { parts, .. } if parts[0].height < was - 100.).then_some(()));
    }

    #[test]
    fn a_message_that_changes_before_the_page_is_there() {
        let mut page = Page::new();
        page.show(1, &[OLD, OLD]);
        // (The marks and the pictures of a mail can follow at once.)
        page.ask(Ask::Part { page: 1, at: 1, part: part("<!doctype html><body style='margin:0'><div style='height:70px;background:#0c0'></div>") });
        let parts = page.whole(1);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[1].height.round(), 72., "{parts:?}");
        // Nor is one lost that changes while a page is coming in.
        for n in 2..12 {
            page.show(n, &[OLD, OLD]);
            page.ask(Ask::Part { page: n, at: 1, part: part("<!doctype html><body style='margin:0'><div style='height:70px;background:#0c0'></div>") });
            page.until(|t| matches!(t, Told::Laid { page, parts, .. } if *page == n && parts.len() == 2 && parts[1].height.round() == 72.).then_some(()));
        }
    }

    #[test]
    fn messages_that_stand_together_in_one_line() {
        let mut p = Page::new();
        let one = |s: &str| Part { heading: Some(Heading { name: s.into(), ..Heading::default() }), folded: true, ..Part::default() };
        let title = Title { earlier: Some((2, Heading { name: "Mona, you".into(), first: "2 earlier messages".into(), ..Heading::default() })), ..Title::default() };
        p.ask(Ask::Show { page: 1, title, parts: vec![one("a"), one("b"), part(NEW)] });
        let at = p.whole(1);
        assert_eq!((at[0].height, at[1].height), (0., 0.));
        let (x, y) = p.thing("earlier");
        p.click(x, y);
        p.until(|t| matches!(t, Told::Acted { act, .. } if act == "earlier").then_some(()));
        p.ask(Ask::Title { page: 1, title: Title::default() });
        p.until(|t| matches!(t, Told::Laid { parts, .. } if parts[0].height > 20. && parts[1].height > 20.).then_some(()));
    }

    /// The text of the message before folds, where something stands above it
    /// and nothing below.
    #[test]
    fn quoted_text_folds() {
        let mut p = Page::new();
        let quote = |class: &str, tag: &str| format!("<{tag} class={class} type=cite style='height:500px;margin:0'>old words</{tag}>");
        let begin = "<!doctype html><body style='margin:0;font:20px/40px sans-serif'>";
        let mails = [
            format!("{begin}<div>new</div>{}", quote("gmail_quote", "div")),
            format!("{begin}<div>new<div class=moz-cite-prefix>On Monday</div>{}</div>", quote("x", "blockquote")),
            format!("{begin}{}", quote("gmail_quote", "div")),
            format!("{begin}<div>new</div>{}<div>below</div>", quote("x", "blockquote")),
            format!("{begin}<div>new</div><div class=gmail_quote style='height:500px'>---------- Forwarded message ---------</div>"),
        ];
        p.show(1, &mails.iter().map(String::as_str).collect::<Vec<_>>());
        let at = p.whole(1);
        for (i, folds) in [true, true, false, false, false].into_iter().enumerate() {
            assert_eq!(at[i].height < 120., folds, "{i}: {:?}", at[i]);
        }
        // A click on the sign opens it, in that message alone.
        p.click(12. + 14., at[1].top + 40. + 17.);
        p.until(|t| matches!(t, Told::Laid { parts, .. } if parts[1].height > 500. && parts[0].height < 120.).then_some(()));
    }

    /// The words on the page, one after another, for each of these mails: its
    /// subject, and its HTML.
    fn read(mails: &[(&str, String)]) -> Vec<String> {
        let (tell, heard) = mpsc::channel();
        let words = mailroom_wire::Words { forwarded: "PASSED".into(), to: "to {}".into(), ..Default::default() };
        let engine = Engine::for_paper(Look { print: true, words, ..look() }, (700, 2000, 1.), move |said| _ = tell.send(said));
        let one = |(n, (subject, html)): (usize, &(&str, String))| {
            let part = Part { subject: (*subject).into(), passed: mailroom_engine::answer::passed(subject), designed: false, ..part(html) };
            engine.ask(Ask::Show { page: n as u64 + 1, title: Title::default(), parts: vec![part] });
            engine.ask(Ask::Sheets);
            let mut words = None;
            loop {
                match heard.recv_timeout(Duration::from_secs(20)).unwrap() {
                    Said::Told(Told::Sheets { sheets }) => words = Some(sheets.iter().flat_map(|s| s.words.iter().map(|w| w.text.clone())).collect::<Vec<_>>().join(" ")),
                    // (Its picture comes after its words.)
                    Said::Sheet(..) if words.is_some() => return words.unwrap(),
                    Said::Ended(why) => panic!("{why}"),
                    _ => {}
                }
            }
        };
        mails.iter().enumerate().map(one).collect()
    }

    #[test]
    fn a_mail_that_was_passed_on_has_a_card() {
        let text = "See below.\n\n---------- Forwarded message ---------\nFrom: Jo Post <jo@post.example>\nDate: Thu, 24 Dec 2026 at 16:01\nSubject: The quay\nTo: Mona <mona@harbour.example>,\n  Eva <eva@harbour.example>\n\n\nHello all,\nTo: is a word too.";
        let outlook = "<b>From:</b> Jo Post &lt;jo@post.example&gt;<br><b>Sent:</b> Thursday, 24 December 2026 16:01<br><b>To:</b> Mona &lt;mona@harbour.example&gt;<br><b>Subject:</b> The quay";
        let mails = [
            ("Fwd: The quay", "<div dir=ltr>See below.<br><br><div class=gmail_quote><div dir=ltr class=gmail_attr>---------- Forwarded message ---------<br>Van: <strong class=gmail_sendername dir=auto>Jo Post</strong> <span dir=auto>&lt;<a href='mailto:jo@post.example'>jo@post.example</a>&gt;</span><br>Date: do 24 dec 2026 om 16:01<br>Subject: The quay<br>To: Mona &lt;<a href='mailto:mona@harbour.example'>mona@harbour.example</a>&gt;<br></div><br><br><div dir=ltr>Hello all,</div></div></div>".to_owned()),
            // Apple's, with another subject than the mail has now.
            ("For you", "<body>See below.<br><div><br><blockquote type=cite><div>Begin forwarded message:</div><br><div style='margin:0'><span><b>From: </b></span><span>Jo Post &lt;jo@post.example&gt;<br></span></div><div><span><b>Subject: </b></span><span><b>The quay</b><br></span></div><div><span><b>Date: </b></span><span>24 December 2026 at 16:01:10 CET<br></span></div><div><span><b>To: </b></span><span>Mona &lt;mona@harbour.example&gt;<br></span></div><br><div><div>Hello all,</div></div></blockquote></div></body>".into()),
            // Outlook's on the web, and the one with windows. Only the subject
            // says that it isn't an answer.
            ("FW: The quay", format!("<div class=elementToProof>See below.</div><div id=appendonsend></div><hr><div id=divRplyFwdMsg dir=ltr><font>{outlook}</font><div>&nbsp;</div></div><div>Hello all,</div>")),
            ("Fw: The quay", format!("<div class=WordSection1><p class=MsoNormal>See below.<o:p></o:p></p><div><div style='border:none;border-top:solid #E1E1E1 1.0pt'><p class=MsoNormal>{outlook}<br><b>Importance:</b> High<o:p></o:p></p></div></div><p class=MsoNormal><o:p>&nbsp;</o:p></p><p class=MsoNormal>Hello all,</p></div>")),
            ("Fwd: The quay", "<p>See below.</p><div class=moz-forward-container><br><br>-------- Forwarded Message --------<table class=moz-email-headers-table><tbody><tr><th>Subject: </th><td>The quay</td></tr><tr><th>Date: </th><td>Thu, 24 Dec 2026 16:01:10 +0100</td></tr><tr><th>From: </th><td>Jo Post <a href='mailto:jo@post.example'>&lt;jo@post.example&gt;</a></td></tr><tr><th>To: </th><td>Mona &lt;mona@harbour.example&gt;</td></tr></tbody></table><br><br>Hello all,</div>".into()),
            ("Fwd: The quay", mailroom_engine::clean::text(text, false)),
        ];
        let said = read(&mails);
        for (said, wants) in said.iter().zip([
            "See below. Jo Post jo@post.example do 24 dec 2026 om 16:01 · to Mona <mona@harbour.example> PASSED Hello all,",
            "See below. Jo Post jo@post.example The quay 24 December 2026 at 16:01:10 CET · to Mona <mona@harbour.example> PASSED Hello all,",
            "See below. Jo Post jo@post.example Thursday, 24 December 2026 16:01 · to Mona <mona@harbour.example> PASSED Hello all,",
            "See below. Jo Post jo@post.example Thursday, 24 December 2026 16:01 · to Mona <mona@harbour.example> PASSED Importance: High Hello all,",
            "See below. Jo Post jo@post.example Thu, 24 Dec 2026 16:01:10 +0100 · to Mona <mona@harbour.example> PASSED Hello all,",
            "See below. Jo Post jo@post.example Thu, 24 Dec 2026 at 16:01 · to Mona <mona@harbour.example>, Eva <eva@harbour.example> PASSED Hello all, To: is a word too.",
        ]) {
            assert_eq!(said, wants);
        }
        // Mailroom's own, in every language it speaks.
        // (Two of these words are Olo's.)
        let own = |english: &str| crate::words::everywhere(english).into_iter().map(|(_, said)| said.to_owned()).collect::<Vec<_>>();
        let olos = |english: &str| {
            let said = |code| {
                let all = std::fs::read_to_string(format!("{}/../../data/words/{code}.txt", env!("CARGO_MANIFEST_DIR"))).unwrap();
                all.split_once(&format!("\n{english}\n")).unwrap_or_else(|| panic!("{code} has no {english}")).1.lines().next().unwrap().to_owned()
            };
            crate::words::everywhere("From").into_iter().map(|(code, _)| said(code)).collect::<Vec<_>>()
        };
        let words = [own("Forwarded message"), own("From"), olos("Date"), olos("Subject"), own("To"), own("Cc")];
        let ours: Vec<[String; 6]> = (0..words[0].len()).map(|n| std::array::from_fn(|i| words[i][n].clone())).collect();
        let own = |w: &[String; 6]| {
            let lines = [(1, "Jo Post <jo@post.example>"), (2, "16:01"), (3, "The quay"), (4, "Mona"), (5, "Eva")].map(|(n, said)| (w[n].clone(), said.to_owned()));
            let mail = mailroom_engine::mail::Mail::read(b"Subject: The quay\r\n\r\nHello all,", false);
            ("The quay", mailroom_engine::answer::quote(&mail, &mailroom_engine::answer::Above::Forward(&w[0], &lines)).html)
        };
        for (said, w) in read(&ours.iter().map(own).collect::<Vec<_>>()).iter().zip(&ours) {
            assert_eq!(said, "Jo Post jo@post.example 16:01 · to Mona, Eva PASSED Hello all,", "{w:?}");
        }
    }

    /// An answer to such a mail folds as any other does, and what only looks
    /// like one stays as it is.
    #[test]
    fn an_answer_has_no_card() {
        let lines = "From: Jo Post &lt;jo@post.example&gt;<br>Sent: Thursday<br>To: Mona<br>Subject: The quay";
        let passed = format!("<div class=gmail_quote>---------- Forwarded message ---------<br>{lines}<br><br><div style='height:500px'>Hello</div></div>");
        let mails = [
            ("Re: Fwd: The quay", format!("<div>Yes.</div><div class=gmail_quote><div class=gmail_attr>On Monday Eva wrote:</div><blockquote class=gmail_quote>{passed}</blockquote></div>")),
            ("RE: The quay", format!("<div>Yes.</div><div id=appendonsend></div><div id=divRplyFwdMsg>{lines}</div><div style='height:500px'>Hello</div>")),
            ("The quay", format!("<div>{lines}</div><div style='height:500px'>Hello</div>")),
            // It can't be read who wrote it. It shows all the same.
            ("FW: The quay", "<div>See below.</div><div id=appendonsend></div><div id=divRplyFwdMsg>Od koho: Jo Post</div><div style='height:500px'>Hello</div>".into()),
            ("Fwd: The quay", passed),
        ];
        let mut p = Page::new();
        let parts = mails.iter().map(|(s, html)| Part { subject: (*s).into(), passed: mailroom_engine::answer::passed(s), ..part(html) }).collect();
        p.ask(Ask::Show { page: 1, title: Title::default(), parts });
        let at = p.whole(1);
        for (i, folds) in [true, true, false, false, false].into_iter().enumerate() {
            assert_eq!(at[i].height < 120., folds, "{i}: {:?}", at[i]);
        }
        assert_eq!(read(&mails[2..3]), ["From: Jo Post <jo@post.example> Sent: Thursday To: Mona Subject: The quay Hello"]);
    }

    /// Mail without colours takes those of the desktop, in the dark too. A
    /// designed one stays as it was made.
    #[test]
    fn plain_mail_takes_the_look() {
        let mut p = Page::new();
        p.ask(Ask::Look { look: Look { dark: true, paper: "rgb(10 20 30)".into(), ink: "rgb(250 240 230)".into(), ground: "rgb(10 20 30)".into(), ..look() } });
        let html = "<div style='width:200px;height:100px;background:currentColor'></div>";
        p.ask(Ask::Show { page: 1, title: Title::default(), parts: vec![Part { designed: false, ..part(html) }, part(html)] });
        let at = p.whole(1);
        let wanted = |f: &(Frame, Vec<OwnedFd>)| {
            let own = point(f, 100., at[0].top + 50.) == [250, 240, 230] && point(f, 500., at[0].top + 50.) == [10, 20, 30];
            own && point(f, 100., at[1].top + 50.) == [0, 0, 0] && point(f, 500., at[1].top + 50.) == [255, 255, 255]
        };
        while !p.pictures.last().is_some_and(wanted) {
            p.until(|t| matches!(t, Told::Frame(_)).then_some(()));
        }
    }

    /// WebKit also draws frames with nothing in them, while a page loads. The
    /// window never gets one: it would be a black or a white flash.
    #[test]
    fn every_frame_has_the_page_in_it() {
        const GROUNDS: [[u8; 3]; 2] = [[240, 240, 240], [10, 20, 30]];
        let mut p = Page::new();
        for n in 1..=12 {
            let ground = GROUNDS[usize::from(n % 3 == 0)];
            let [r, g, b] = ground;
            p.ask(Ask::Look { look: Look { ground: format!("rgb({r} {g} {b})"), ..look() } });
            p.ask(Ask::Size { width: 500 + 40 * (n % 5) as u32, height: 400, scale: 1. });
            p.show(n, &[OLD, OLD]);
            let there = |t: &Told| match t {
                Told::Frame(_) => Some(false),
                Told::Whole { page } if *page == n => Some(true),
                _ => None,
            };
            // Until all of it came, and a frame on its own ground.
            let (mut whole, mut drawn) = (false, false);
            while !(whole && drawn) {
                if p.until(there) {
                    whole = true;
                    continue;
                }
                let corner = point(p.pictures.last().unwrap(), 0., 0.);
                assert!(GROUNDS.contains(&corner), "{n}: {corner:?}");
                drawn = corner == ground;
            }
        }
    }

    #[test]
    fn words_are_found_and_the_page_goes_there() {
        let mut p = Page::new();
        p.show(1, &["<!doctype html><p>boats</p><div style='height:2000px'></div><p>Boats and boats</p>"]);
        p.whole(1);
        p.ask(Ask::Find { words: Some("boats".into()), back: false });
        assert_eq!(p.until(|t| if let Told::Found { count } = t { Some(*count) } else { None }), 3);
        p.ask(Ask::Find { words: Some("boats".into()), back: true });
        p.until(|t| matches!(t, Told::At { to, .. } if *to > 1500.).then_some(()));
        p.ask(Ask::Find { words: None, back: false });
    }

    #[test]
    fn nothing_is_drawn_in_a_room_with_a_network() {
        let args = room(&engine().expect("MAILROOM_ENGINE names the engine"), None);
        let leaky: Vec<_> = args.into_iter().filter(|a| a != "--unshare-net").collect();
        let mut p = Page::with(&leaky);
        p.show(1, &[NEW]);
        let why = p.until(|t| if let Told::Refused { why } = t { Some(why.clone()) } else { None });
        assert!(why.contains("network"), "{why}");
        assert!(!p.heard.iter().any(|t| matches!(t, Told::Laid { .. } | Told::Ready { .. })));
    }

    #[test]
    fn on_paper_no_line_is_cut_and_every_sheet_is_the_right_one() {
        let (tell, heard) = mpsc::channel();
        let engine = Engine::for_paper(Look { print: true, ..look() }, (600, 400, 2.), move |said| _ = tell.send(said));
        // Lines that don't end where a sheet does, each with a stripe of its
        // own colour, and a picture that is too high for the rest of a sheet.
        let line = |n: usize| format!("<div style='height:37px;background:rgb({},0,200);font:20px/37px sans-serif'>line{n}</div>", n * 5);
        let picture = "<img style='display:block' width=100 height=300 src=\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='100' height='300'><rect width='100' height='300' fill='lime'/></svg>\">";
        let mail = format!("<!doctype html><body style='margin:0'>{}{picture}{}", (0..8).map(line).collect::<String>(), (8..40).map(line).collect::<String>());
        engine.ask(Ask::Show { page: 1, title: Title::default(), parts: vec![part(&mail)] });
        engine.ask(Ask::Sheets);
        let (mut plan, mut taken) = (Vec::new(), Vec::new());
        while plan.is_empty() || taken.len() < plan.len() {
            match heard.recv_timeout(Duration::from_secs(20)).unwrap() {
                Said::Told(Told::Sheets { sheets }) => plan = sheets,
                Said::Sheet(size, file) => taken.push((size, mailroom_wire::contents(file, 64 << 20).unwrap())),
                Said::Frame(..) => panic!("a frame that nobody sees"),
                Said::Ended(why) => panic!("{why}"),
                Said::Told(_) => {}
            }
        }
        let words: Vec<_> = plan.iter().flat_map(|s| s.words.iter().map(|w| w.text.clone())).collect();
        assert_eq!(words, (0..40).map(|n| format!("line{n}")).collect::<Vec<_>>());
        for (n, s) in plan.iter().enumerate() {
            assert!(s.high <= 400. && s.words.iter().all(|w| w.y >= -0.5 && w.y + w.high <= s.high + 0.5), "{s:?}");
            assert_eq!(plan.get(n + 1).map_or(s.top + s.high, |next| next.top), s.top + s.high, "nothing between two sheets");
            let ([width, height, stride], bytes) = &taken[n];
            assert_eq!((*width, f64::from(*height)), (1200, (s.high * 2.).ceil()));
            // Beside each word is the colour of its line.
            for w in &s.words {
                let i = ((w.y + w.high / 2.) * 2.) as usize * *stride as usize + 1000 * 4;
                let red = w.text[4..].parse::<u8>().unwrap() * 5;
                assert_eq!(bytes[i..i + 3], [200, 0, red], "{} on sheet {n}", w.text);
            }
        }
        // The picture went to the next sheet as a whole.
        assert!(plan[1].words[0].y >= 300., "{:?}", plan[1]);
    }

    #[test]
    fn the_page_process_ends_with_its_engine_and_says_no_more() {
        let (tell, heard) = mpsc::channel();
        let engine = Engine::start(look(), (600, 400, 1.), move |said| _ = tell.send(said));
        engine.ask(Ask::Show { page: 1, title: Title::default(), parts: vec![part(NEW)] });
        let mut frames = Vec::new();
        loop {
            match heard.recv_timeout(Duration::from_secs(20)).unwrap() {
                Said::Told(Told::Whole { .. }) => break,
                Said::Frame(f, _) => frames.push(f),
                Said::Ended(why) => panic!("{why}"),
                Said::Told(_) | Said::Sheet(..) => {}
            }
        }
        // The frames may stay longer than the engine does.
        drop(engine);
        loop {
            match heard.recv_timeout(Duration::from_secs(10)) {
                Ok(Said::Ended(why)) => panic!("told of the end that was asked for: {why}"),
                Ok(_) => {}
                // The thread that carries what it says is over, and with it the process.
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(e) => panic!("{e}"),
            }
        }
    }

    #[test]
    fn the_window_hears_at_once_that_the_page_process_has_gone() {
        let (tell, heard) = mpsc::channel();
        let engine = Engine::start(look(), (600, 400, 1.), move |said| _ = tell.send(said));
        while !matches!(heard.recv_timeout(Duration::from_secs(20)).unwrap(), Said::Told(Told::Ready { .. })) {}
        // It stops when it is started twice.
        let gone = std::time::Instant::now();
        engine.ask(Ask::Start { gpu: None, modifiers: Vec::new(), look: look(), width: 600, height: 400, scale: 1. });
        while !matches!(heard.recv_timeout(Duration::from_secs(20)).expect("it hears of the end"), Said::Ended(_)) {}
        assert!(gone.elapsed() < Duration::from_secs(3), "{:?}", gone.elapsed());
    }
}
