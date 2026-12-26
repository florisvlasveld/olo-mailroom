//! `mailroom-page`: draws mail for Mailroom, in a room without a network,
//! without the home folder and without the desktop's bus. Mailroom starts it
//! and talks to it over the socket that is its standard input.
//! See “Showing mail” in `docs/DESIGN.md`.
mod platform;
mod room;
mod web;

use glib_sys::{G_IO_ERR, G_IO_HUP, G_IO_IN, G_SOURCE_CONTINUE, GIOCondition, gboolean, gpointer};
use mailroom_wire::{Ask, Told};
use rustix::{fs::OFlags, io::FdFlags};
use std::{
    io,
    os::fd::{AsRawFd as _, BorrowedFd, OwnedFd},
    process::exit,
    sync::OnceLock,
};

static SOCKET: OnceLock<OwnedFd> = OnceLock::new();

fn socket() -> &'static OwnedFd {
    SOCKET.get().expect("set at the start")
}

/// Tells Mailroom. When it has gone there is nothing left to do.
pub fn tell(told: &Told, files: &[BorrowedFd<'_>]) {
    if let Err(e) = mailroom_wire::send(socket(), told, files) {
        eprintln!("mailroom-page: {e}");
        exit(0);
    }
}

/// A lock doesn't hold: no mail is drawn at all.
pub fn stop(why: &str) -> ! {
    tell(&Told::Refused { why: why.to_owned() }, &[]);
    exit(1);
}

fn next() -> io::Result<(Ask, Vec<OwnedFd>)> {
    mailroom_wire::receive(socket())
}

unsafe extern "C" {
    // (Of GLib itself, but the crate leaves it out.)
    fn g_unix_fd_add(fd: i32, condition: GIOCondition, call: unsafe extern "C" fn(i32, GIOCondition, gpointer) -> gboolean, data: gpointer) -> u32;
}

unsafe extern "C" fn ready(_: i32, _: GIOCondition, _: gpointer) -> gboolean {
    // Everything that waits is taken at once, so that of several positions
    // or sizes only the last costs a frame.
    let mut asks: Vec<(Ask, Vec<OwnedFd>)> = Vec::new();
    while waits() {
        match next() {
            Ok((ask, files)) => {
                let same = |last: &Ask| matches!((last, &ask), (Ask::Scroll { .. }, Ask::Scroll { .. }) | (Ask::Size { .. }, Ask::Size { .. }) | (Ask::Show { .. }, Ask::Show { .. }));
                if asks.last().is_some_and(|(last, _)| same(last)) {
                    asks.pop();
                }
                asks.push((ask, files));
            }
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => exit(0),
            Err(e) => {
                eprintln!("mailroom-page: {e}");
                exit(1);
            }
        }
    }
    for (ask, files) in asks {
        web::ask(ask, files);
    }
    G_SOURCE_CONTINUE
}

/// Whether a message waits.
fn waits() -> bool {
    let mut wait = libc::pollfd { fd: socket().as_raw_fd(), events: libc::POLLIN, revents: 0 };
    // SAFETY: one live entry, and no waiting.
    unsafe { libc::poll(&mut wait, 1, 0) > 0 }
}

fn main() {
    // The socket moves away from standard input, so that no program that
    // WebKit starts can have it.
    let own = rustix::io::fcntl_dupfd_cloexec(rustix::stdio::stdin(), 3).expect("a socket as standard input");
    let null = rustix::fs::open("/dev/null", OFlags::RDONLY, rustix::fs::Mode::empty()).expect("/dev/null");
    rustix::stdio::dup2_stdin(&null).expect("standard input");
    let _ = rustix::io::fcntl_setfd(&null, FdFlags::CLOEXEC);
    let _ = SOCKET.set(own);

    let (gpu, modifiers, look, size) = match next() {
        Ok((Ask::Start { gpu, modifiers, look, width, height, scale }, _)) => (gpu, modifiers, look, (width, height, scale)),
        other => {
            eprintln!("mailroom-page: started without a start: {:?}", other.err());
            exit(2);
        }
    };
    web::start(gpu.as_deref(), &modifiers, look, size);
    // SAFETY: GLib's main loop on this thread, for as long as we live.
    unsafe {
        g_unix_fd_add(socket().as_raw_fd(), G_IO_IN | G_IO_HUP | G_IO_ERR, ready, std::ptr::null_mut());
        glib_sys::g_main_loop_run(glib_sys::g_main_loop_new(std::ptr::null_mut(), 0));
    }
}
