//! What Mailroom and its page process say to each other: one packet for one
//! message, in JSON, with the files it is about. A long message goes in a
//! file of its own.
//!
//! The page process reads mail from strangers. So Mailroom checks whatever
//! comes back, and nothing here can make it open a file or an address.
use rustix::{
    fs::{MemfdFlags, SealFlags},
    net::{self, AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketFlags, SocketType},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs::File,
    io::{self, IoSlice, IoSliceMut, Read as _, Write as _},
    mem::MaybeUninit,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
};

/// A message up to this long goes in the packet itself.
const PACKET: usize = 48 * 1024;
/// The longest message in a file. Gmail takes mail up to 25 MB, and its
/// pictures aren't in here.
const LONGEST: u64 = 64 << 20;
/// A frame has four planes at most.
const FILES: usize = 4;

/// The colours and letters of the desktop, for what is ours on the page and
/// for plain mail. Colours are CSS colours.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Look {
    pub dark: bool,
    /// Behind the messages, and behind the words.
    pub ground: String,
    pub paper: String,
    pub ink: String,
    pub quiet: String,
    pub line: String,
    pub accent: String,
    /// A button: its edge, its upper and its lower half.
    pub button: [String; 3],
    pub font: String,
    pub mono: String,
    /// The size of the letters, in points.
    pub size: f64,
    /// How roomy it is: 1 is the usual.
    pub space: f64,
    pub words: Words,
    /// For paper: what is there to click is left out.
    pub print: bool,
    /// Only what the one message says, with nothing around it.
    pub bare: bool,
}

/// The line above a message, or all there is of one that is folded.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Heading {
    pub initials: String,
    pub colour: String,
    /// The colour of the letters on it.
    pub letters: String,
    /// The colour of the account around it, with more than one account.
    pub ring: Option<String>,
    pub name: String,
    pub address: String,
    pub to: String,
    pub when: String,
    /// The first words, for a folded one.
    pub first: String,
    pub unread: bool,
    pub starred: bool,
    /// What a click on who wrote it does, and one on `to`. Empty: nothing of
    /// their own.
    pub who: String,
    pub unfolds: String,
    /// The people of the message, line by line, while they show. (Where an
    /// answer goes always does, when that is somewhere else.)
    pub people: Vec<People>,
    pub full: bool,
}

/// A line of the people of a message.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct People {
    /// “To”.
    pub word: String,
    pub who: Vec<Who>,
    /// Without people: what it says.
    pub said: String,
}

/// Someone who can be clicked.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Who {
    pub act: String,
    pub name: String,
    pub address: String,
}

/// A file of a message.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Paper {
    pub name: String,
    /// Its size, in words.
    pub size: String,
    /// One of `image`, `pdf`, `text`, `sheet`, `event`, `box` and `file`.
    pub sign: String,
    /// A picture that can be shown: it is asked for as `cid:olo-file-PART-N`.
    pub preview: bool,
}

/// One message of a conversation.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub heading: Option<Heading>,
    /// Only its line shows.
    pub folded: bool,
    /// Not there yet, or it can't be had: `note` says which.
    pub html: Option<String>,
    pub note: Option<String>,
    /// It has colours of its own and keeps them, on white. Else it takes
    /// those of the desktop.
    pub designed: bool,
    /// Someone asked to see this designed one dark.
    pub dark: bool,
    pub zoom: f64,
    pub papers: Vec<Paper>,
    pub subject: String,
    /// Its subject says that it was passed on, or that it is an answer.
    pub passed: Option<bool>,
}

/// A label at the title.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Chip {
    pub act: String,
    pub name: String,
    pub colour: String,
    pub ground: String,
}

/// What stands above the messages.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Title {
    pub subject: String,
    pub chips: Vec<Chip>,
    /// So many messages from the first on are one line together, with these
    /// words.
    pub earlier: Option<(usize, Heading)>,
}

/// The words of our own page.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Words {
    pub save_all: String,
    pub quoted: String,
    pub remove: String,
    /// On paper, in place of the sign for what was quoted.
    pub left_out: String,
    /// Above a mail that was passed on, and to whom that was: “to {}”.
    pub forwarded: String,
    pub to: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pointer {
    Down,
    Up,
    Move,
    Leave,
}

/// What Mailroom asks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
pub enum Ask {
    /// The first message. `gpu` is the device that the desktop draws with and
    /// `modifiers` are the layouts it can show. Without them the frames come
    /// as plain memory.
    Start {
        gpu: Option<String>,
        modifiers: Vec<u64>,
        look: Look,
        width: u32,
        height: u32,
        scale: f64,
    },
    /// Show this conversation, in place of the one before. `page` is a number
    /// that comes back with everything said about it.
    Show {
        page: u64,
        title: Title,
        parts: Vec<Part>,
    },
    /// Another title for the page that shows.
    Title {
        page: u64,
        title: Title,
    },
    /// One message of it in another way: unfolded, or there at last.
    Part {
        page: u64,
        at: usize,
        part: Part,
    },
    Look {
        look: Look,
    },
    /// In points. The frames are this times `scale`.
    Size {
        width: u32,
        height: u32,
        scale: f64,
    },
    Scroll {
        to: f64,
    },
    /// Moves a message that is wider than its place.
    Pan {
        part: usize,
        to: f64,
    },
    /// Looks for words in all that shows and marks them. None ends it.
    Find {
        words: Option<String>,
        /// The one before this one.
        back: bool,
    },
    Pointer {
        what: Pointer,
        x: f64,
        y: f64,
        button: u32,
        count: u32,
        held: u32,
        shift: bool,
        ctrl: bool,
        alt: bool,
    },
    Focus {
        on: bool,
    },
    /// The file that is chosen, by what a click on it does. None: no file.
    Choose {
        act: Option<String>,
    },
    SelectAll,
    Copy,
    /// The words that are chosen, for an answer. Always answered, also when
    /// there are none.
    Words,
    /// Pictures of the whole page that shows, for paper: `Told::Sheets`, and
    /// then a `Told::Sheet` for each. Asked before the page is whole, and a
    /// sheet is as high as the view.
    Sheets,
    /// The picture that `Told::Wants` asked for: in the file that comes with
    /// it, or none.
    Picture {
        want: u64,
        kind: Option<String>,
    },
    /// The screen shows this frame.
    Shown {
        frame: u64,
    },
    /// The desktop is done with this frame's memory.
    Free {
        frame: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plane {
    pub offset: u32,
    pub stride: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub frame: u64,
    /// The memory it is in. The same number means the same memory.
    pub buffer: u64,
    pub width: u32,
    pub height: u32,
    pub fourcc: u32,
    pub modifier: u64,
    /// Plain memory, not the GPU's.
    pub plain: bool,
    pub planes: Vec<Plane>,
    /// What changed since the frame before: left, top, width, height.
    pub damage: [i32; 4],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub top: f64,
    pub height: f64,
    /// How much of its mail is out of sight at the right.
    #[serde(default)]
    pub over: f64,
}

/// Something of our own on the page that can be clicked.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Thing {
    pub act: String,
    pub name: String,
    /// Left, top, width and height on the page.
    pub at: [f64; 4],
}

/// A link of a mail.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Link {
    /// What it says, or what its picture does.
    pub name: String,
    /// A page or someone to write to, or `#` and the name of a place in the
    /// same mail.
    pub to: String,
    /// Left, top, width and height on the page: of the part to click.
    pub at: [f64; 4],
}

/// The place that our own sign for quoted text leads to.
pub const QUOTED: &str = "#mailroom-quoted";

/// What the page process tells.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "told", rename_all = "snake_case")]
pub enum Told {
    /// The engine runs, and every lock holds.
    Ready {
        engine: String,
    },
    /// It doesn't, so no designed mail may be shown.
    Refused {
        why: String,
    },
    /// With a file for each plane.
    Frame(Frame),
    /// How high the page is and where its messages are, whenever it changes.
    Laid {
        page: u64,
        height: f64,
        parts: Vec<Place>,
        things: Vec<Thing>,
        links: Vec<Link>,
    },
    /// The page moved by itself, while someone selects or looks for words.
    At {
        page: u64,
        to: f64,
    },
    /// Something of ours was clicked.
    Acted {
        page: u64,
        act: String,
    },
    /// How often the words were found.
    Found {
        count: u32,
    },
    /// A link to another place in the same message was clicked.
    Seek {
        page: u64,
        to: f64,
    },
    /// Everything of the page is there, its pictures too, and measured.
    Whole {
        page: u64,
    },
    /// The mail has a picture at this address: `cid:…` or `olo-remote:…`.
    Wants {
        page: u64,
        want: u64,
        address: String,
    },
    /// The pointer is over a link, or over none.
    Over {
        link: Option<String>,
        words: Option<String>,
    },
    Cursor {
        name: String,
    },
    /// A person clicked a link. Nothing was opened.
    Clicked {
        link: String,
    },
    /// The words that are chosen.
    Words {
        page: u64,
        words: String,
    },
    /// How the page is cut into sheets.
    Sheets {
        sheets: Vec<Sheet>,
    },
    /// The next of them, with its picture as a file: rows of pixels as
    /// blue, green, red and one more.
    Sheet {
        width: u32,
        height: u32,
        stride: u32,
    },
    Copied {
        text: String,
        html: Option<String>,
    },
    /// The process that draws has ended. The page is empty until the next
    /// `Show`.
    Gone {
        why: String,
    },
}

/// A part of the page that goes on one sheet of paper, in points.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sheet {
    /// Where on the page it begins.
    pub top: f64,
    pub high: f64,
    pub words: Vec<Word>,
}

/// A word on a sheet: where it is, from the sheet's own corner.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub high: f64,
}

pub fn pair() -> io::Result<(OwnedFd, OwnedFd)> {
    Ok(net::socketpair(AddressFamily::UNIX, SocketType::SEQPACKET, SocketFlags::CLOEXEC, None)?)
}

/// A file in memory that nobody can change any more.
pub fn sealed(bytes: &[u8]) -> io::Result<OwnedFd> {
    let mut file = File::from(rustix::fs::memfd_create(c"mailroom", MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING)?);
    file.write_all(bytes)?;
    rustix::fs::fcntl_add_seals(&file, SealFlags::SHRINK | SealFlags::GROW | SealFlags::WRITE | SealFlags::SEAL)?;
    Ok(file.into())
}

/// What is in a file that came with a message. It is read, never mapped, so
/// the other side can't pull it away under us.
pub fn contents(file: OwnedFd, most: u64) -> io::Result<Vec<u8>> {
    use std::io::{Seek as _, SeekFrom};
    let mut file = File::from(file);
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    file.take(most + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > most { Err(io::ErrorKind::InvalidData.into()) } else { Ok(bytes) }
}

pub fn send<T: Serialize>(socket: impl AsFd, message: &T, files: &[BorrowedFd<'_>]) -> io::Result<()> {
    let bytes = serde_json::to_vec(message)?;
    if bytes.len() <= PACKET {
        return packet(socket, &bytes, files);
    }
    if !files.is_empty() || bytes.len() as u64 > LONGEST {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    packet(socket, b"@", &[sealed(&bytes)?.as_fd()])
}

fn packet(socket: impl AsFd, bytes: &[u8], files: &[BorrowedFd<'_>]) -> io::Result<()> {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(FILES))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    if files.len() > FILES || (!files.is_empty() && !control.push(SendAncillaryMessage::ScmRights(files))) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let sent = rustix::io::retry_on_intr(|| net::sendmsg(&socket, &[IoSlice::new(bytes)], &mut control, SendFlags::NOSIGNAL))?;
    if sent == bytes.len() { Ok(()) } else { Err(io::ErrorKind::WriteZero.into()) }
}

/// The next message, and the files that came with it. `UnexpectedEof` when
/// the other side has gone.
pub fn receive<T: DeserializeOwned>(socket: impl AsFd) -> io::Result<(T, Vec<OwnedFd>)> {
    let mut bytes = vec![0; PACKET + 1];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(FILES))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let got = rustix::io::retry_on_intr(|| net::recvmsg(&socket, &mut [IoSliceMut::new(&mut bytes)], &mut control, RecvFlags::CMSG_CLOEXEC))?;
    if got.bytes == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    let mut files = Vec::new();
    for message in control.drain() {
        if let RecvAncillaryMessage::ScmRights(rights) = message {
            files.extend(rights);
        }
    }
    if got.flags.intersects(ReturnFlags::TRUNC | ReturnFlags::CTRUNC) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let bytes = &bytes[..got.bytes];
    if bytes == b"@" {
        let file = files.pop().ok_or(io::ErrorKind::InvalidData)?;
        return Ok((serde_json::from_slice(&contents(file, LONGEST)?)?, files));
    }
    Ok((serde_json::from_slice(bytes)?, files))
}

/// Whether an address in a mail counts as a link: a page or an address to
/// write to. Not a file, a script, or an address that only means something
/// next to the mail itself.
pub fn is_link(address: &str) -> bool {
    let Some((scheme, rest)) = address.split_once(':') else { return false };
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" => rest.strip_prefix("//").is_some_and(|r| !r.is_empty() && !r.starts_with('/')),
        "mailto" => !rest.is_empty(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_mail_arrives_whole_and_the_next_message_keeps_its_file() {
        let (a, b) = pair().unwrap();
        let long = Ask::Show { page: 7, title: Title::default(), parts: vec![Part { html: Some("é".repeat(PACKET)), ..Part::default() }] };
        send(&a, &long, &[]).unwrap();
        send(&a, &Ask::Picture { want: 3, kind: Some("image/png".into()) }, &[sealed(b"png").unwrap().as_fd()]).unwrap();
        let (first, files) = receive::<Ask>(&b).unwrap();
        assert_eq!(first, long);
        assert!(files.is_empty());
        let (next, mut files) = receive::<Ask>(&b).unwrap();
        assert_eq!(next, Ask::Picture { want: 3, kind: Some("image/png".into()) });
        assert_eq!(contents(files.remove(0), 10).unwrap(), b"png");
        drop(a);
        assert_eq!(receive::<Ask>(&b).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn a_file_longer_than_agreed_is_refused() {
        assert_eq!(contents(sealed(&[0; 11]).unwrap(), 10).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn a_link_is_a_page_or_someone_to_write_to() {
        for yes in ["https://example.com/a?b", "HTTP://example.com", "mailto:noor@example.com"] {
            assert!(is_link(yes), "{yes}");
        }
        for no in ["olo-mail://page/1/0/x", "file:///etc/passwd", "javascript:alert(1)", "https:", "https:///x", "mailto:", "a/b", "", "data:text/html,x", "about:blank"] {
            assert!(!is_link(no), "{no}");
        }
    }
}
