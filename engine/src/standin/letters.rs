//! The letters in the invented accounts, and how one is made.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use jiff::{ToSpan as _, Zoned, civil::Time};

use super::{Mailbox, hex};
use crate::{
    model::{Address, Category, Place, Rgb, Role, Shown},
    provider::Alias,
};

/// A file that goes with a letter.
#[derive(Debug, Clone)]
struct With {
    name: String,
    kind: String,
    bytes: Vec<u8>,
    /// Its ID in the text, for a picture there.
    id: Option<String>,
}

/// A message being written.
#[derive(Debug, Clone, Default)]
pub struct Letter {
    from: (String, String),
    to: Option<String>,
    cc: String,
    subject: String,
    text: Option<String>,
    html: Option<String>,
    calendar: Option<String>,
    files: Vec<With>,
    headers: Vec<(String, String)>,
    /// The number it gets there, which its `Message-ID` has too: so an answer
    /// names what it answers.
    number: u64,
    pub at: i64,
    pub thread: u64,
    pub places: Vec<String>,
    pub unread: bool,
    pub starred: bool,
}

impl Letter {
    pub fn from(name: &str, address: &str) -> Letter {
        Letter { from: (name.into(), address.into()), ..Letter::default() }
    }

    /// To someone else than the account it is in.
    pub fn to(mut self, to: &str) -> Letter {
        self.to = Some(to.into());
        self
    }

    pub fn cc(mut self, cc: &str) -> Letter {
        self.cc = cc.into();
        self
    }

    pub fn subject(mut self, s: &str) -> Letter {
        self.subject = s.into();
        self
    }

    pub fn text(mut self, t: &str) -> Letter {
        self.text = Some(t.into());
        self
    }

    pub fn html(mut self, h: &str) -> Letter {
        self.html = Some(h.into());
        self
    }

    pub fn calendar(mut self, c: &str) -> Letter {
        self.calendar = Some(c.into());
        self
    }

    pub fn file(mut self, name: &str, kind: &str, bytes: &[u8]) -> Letter {
        self.files.push(With { name: name.into(), kind: kind.into(), bytes: bytes.into(), id: None });
        self
    }

    /// A picture in its text, at `cid:ID`.
    pub fn picture(mut self, id: &str, kind: &str, bytes: &[u8]) -> Letter {
        self.files.push(With { name: format!("{id}.svg"), kind: kind.into(), bytes: bytes.into(), id: Some(id.into()) });
        self
    }

    pub fn header(mut self, name: &str, value: &str) -> Letter {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn at(mut self, at: i64) -> Letter {
        self.at = at;
        self
    }

    /// So many days ago, at this time of the day.
    pub fn on(self, now: &Zoned, days: i64, time: &str) -> Letter {
        let t: Time = time.parse().expect("a time");
        let day = now.checked_sub(days.days()).expect("a day");
        self.at(day.with().time(t).build().expect("a moment").timestamp().as_millisecond())
    }

    pub fn thread(mut self, t: u64) -> Letter {
        self.thread = t;
        self.header("In-Reply-To", &format!("<{}@first.example>", hex(t)))
    }

    pub(super) fn numbered(self, number: u64) -> Letter {
        Letter { number, ..self }
    }

    /// Where it is, and `UNREAD` or `STARRED`, as Gmail has them.
    pub fn labels(mut self, l: &[&str]) -> Letter {
        self.unread = l.contains(&"UNREAD");
        self.starred = l.contains(&"STARRED");
        self.places = l.iter().filter(|l| !matches!(**l, "UNREAD" | "STARRED")).map(|l| (*l).to_owned()).collect();
        self
    }

    /// The bytes of it, as they go over the wire.
    pub fn raw(&self, me: &str) -> Vec<u8> {
        let word = |s: &str| if s.is_ascii() { s.to_owned() } else { format!("=?utf-8?B?{}?=", STANDARD.encode(s)) };
        let mut out = Vec::new();
        let mut line = |k: &str, v: &str| out.extend_from_slice(format!("{k}: {v}\r\n").as_bytes());
        line("From", &if self.from.0.is_empty() { self.from.1.clone() } else { format!("{} <{}>", word(&self.from.0), self.from.1) });
        line("To", self.to.as_deref().unwrap_or(me));
        if !self.cc.is_empty() {
            line("Cc", &self.cc);
        }
        line("Subject", &word(&self.subject));
        let at = jiff::Timestamp::from_millisecond(self.at).unwrap_or_default();
        line("Date", &jiff::fmt::rfc2822::to_string(&at.to_zoned(jiff::tz::TimeZone::UTC)).unwrap_or_default());
        line("Message-ID", &if self.number == 0 { format!("<{}.{}@first.example>", self.at, self.subject.len()) } else { format!("<{}@first.example>", hex(self.number)) });
        for (k, v) in &self.headers {
            line(k, v);
        }
        line("MIME-Version", "1.0");
        let text = |kind: &str, body: &str| (format!("{kind}; charset=utf-8\r\nContent-Transfer-Encoding: base64"), wrapped(body.as_bytes()));
        // From the inside out: the text in its two forms, with its pictures,
        // with its files.
        let mut forms = Vec::new();
        if let Some(t) = &self.text {
            forms.push(text("text/plain", &t.replace('\n', "\r\n")));
        }
        if let Some(h) = &self.html {
            forms.push(text("text/html", h));
        }
        if let Some(c) = &self.calendar {
            forms.push(text("text/calendar; method=REQUEST", c));
        }
        if forms.is_empty() {
            forms.push(text("text/plain", ""));
        }
        let mut body = join("alternative", forms);
        let part = |f: &With| {
            let how = if f.id.is_some() { "inline" } else { "attachment" };
            let id = f.id.as_ref().map(|i| format!("\r\nContent-ID: <{i}>")).unwrap_or_default();
            (format!("{}; name=\"{}\"\r\nContent-Disposition: {how}; filename=\"{}\"{id}\r\nContent-Transfer-Encoding: base64", f.kind, f.name, f.name), wrapped(&f.bytes))
        };
        for (kind, inline) in [("related", true), ("mixed", false)] {
            let files: Vec<_> = self.files.iter().filter(|f| f.id.is_some() == inline).map(part).collect();
            if !files.is_empty() {
                body = join(kind, std::iter::once(body).chain(files).collect());
            }
        }
        out.extend_from_slice(format!("Content-Type: {}\r\n\r\n{}", body.0, body.1).as_bytes());
        out
    }
}

fn wrapped(b: &[u8]) -> String {
    let all = STANDARD.encode(b);
    let mut out = String::with_capacity(all.len() + all.len() / 38);
    for l in all.as_bytes().chunks(76) {
        out.push_str(std::str::from_utf8(l).unwrap_or(""));
        out.push_str("\r\n");
    }
    out
}

fn join(kind: &str, mut parts: Vec<(String, String)>) -> (String, String) {
    if parts.len() == 1 {
        return parts.remove(0);
    }
    let edge = format!("part-{kind}-7f3a");
    let mut out = String::new();
    for (head, body) in parts {
        out.push_str(&format!("--{edge}\r\nContent-Type: {head}\r\n\r\n{body}\r\n"));
    }
    (format!("multipart/{kind}; boundary=\"{edge}\""), out + &format!("--{edge}--\r\n"))
}

/// The labels of an account: Gmail's own, and these of the person.
pub fn labels(own: &[(&str, &str)]) -> Vec<Place> {
    let place = |id: &str, name: &str, role| Place { id: id.into(), name: name.into(), role, alone: false, shown: Shown::Always, unlisted: false, colour: None };
    let mut all = vec![
        place("INBOX", "INBOX", Role::Inbox),
        place("SENT", "SENT", Role::Sent),
        place("DRAFT", "DRAFT", Role::Drafts),
        place("SPAM", "SPAM", Role::Spam),
        place("TRASH", "TRASH", Role::Trash),
        place("IMPORTANT", "IMPORTANT", Role::Other),
        place("CATEGORY_PERSONAL", "CATEGORY_PERSONAL", Role::Category(Category::Personal)),
        place("CATEGORY_SOCIAL", "CATEGORY_SOCIAL", Role::Category(Category::Social)),
        place("CATEGORY_PROMOTIONS", "CATEGORY_PROMOTIONS", Role::Category(Category::Promotions)),
        place("CATEGORY_UPDATES", "CATEGORY_UPDATES", Role::Category(Category::Updates)),
        place("CATEGORY_FORUMS", "CATEGORY_FORUMS", Role::Category(Category::Forums)),
    ];
    for (i, (name, colour)) in own.iter().enumerate() {
        all.push(Place { colour: Rgb::read(colour).map(|c| (c, Rgb(255, 255, 255))), ..place(&format!("Label_{}", i + 1), name, Role::Own) });
    }
    all
}

const COVER_A: &str = include_str!("art/cover-a.svg");
const COVER_B: &str = include_str!("art/cover-b.svg");
const PAPER: &str = include_str!("art/paper.html");
const MUSEUM: &str = include_str!("art/museum.html");
const PRINTWORKS: &str = include_str!("art/printworks.html");
/// Every way we know to call home or to do something.
pub const HOSTILE: &str = include_str!("art/hostile.html");
const SVG: &str = "image/svg+xml";

/// What the stand-in's second server has: the pictures of its newsletters.
pub fn picture(path: &str) -> Option<&'static str> {
    Some(match path.rsplit('/').next()? {
        "sheets.svg" => include_str!("art/sheets.svg"),
        "stripes.svg" => include_str!("art/stripes.svg"),
        "dots.svg" => include_str!("art/dots.svg"),
        "boats.svg" => include_str!("art/boats.svg"),
        "mark.svg" => include_str!("art/mark.svg"),
        "studio.svg" => include_str!("art/studio.svg"),
        _ => return None,
    })
}

/// So many bytes that look like a file.
fn pdf(size: usize) -> Vec<u8> {
    let mut b = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj 2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj 3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 420 595]>>endobj\n".to_vec();
    let mut x: u32 = 0x2545_f491;
    while b.len() < size {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        b.extend_from_slice(&x.to_le_bytes());
    }
    b.truncate(size);
    b
}

fn quoted(who: &str, when: &str, html: &str) -> String {
    format!(
        "<br><div class=\"gmail_quote\"><div dir=\"ltr\" class=\"gmail_attr\">On {when}, {who} wrote:<br></div><blockquote class=\"gmail_quote\" style=\"margin:0px 0px 0px 0.8ex;border-left:1px solid rgb(204,204,204);padding-left:1ex\">{html}</blockquote></div>"
    )
}

const SAM: (&str, &str) = ("Sam Example", "sam@harbour.example");

fn list(l: Letter) -> Letter {
    l.header("List-Unsubscribe", "<https://lists.example/leave?u=82>, <mailto:leave@lists.example>")
        .header("List-Unsubscribe-Post", "List-Unsubscribe=One-Click")
        .header("Authentication-Results", "mx.google.com; dkim=pass header.i=@lists.example; spf=pass")
}

/// The work account.
pub fn harbour(now: &Zoned) -> Mailbox {
    let mut b = Mailbox::new(SAM.1, labels(&[("Clients", "#4986e7"), ("Clients/Ferry", "#2da2bb"), ("Clients/Museum", "#b99aff"), ("Invoices", "#ffad47"), ("Trade fair", "#fb4c2f")]));
    let signed = |line: &str| format!("<div dir=\"ltr\"><b>Sam Example</b><br><span style=\"color:#666666\">{line}</span></div>");
    let alias = |name: &str, email: &str, line: &str, usual| Alias { who: Address::new(name, email), reply_to: None, signature: signed(line), usual };
    b.aliases = vec![alias(SAM.0, SAM.1, "Harbour Studio, Kade 12", true), alias("Harbour Studio", "info@harbour.example", "", false)];
    // (As a company has them made: laid out in a table, with a picture.)
    b.aliases[1].signature = concat!(
        "<table cellpadding=\"0\" cellspacing=\"0\" style=\"font-family:Arial,sans-serif;font-size:13px;color:#333333\">\n",
        "  <tr>\n",
        "    <td style=\"padding-right:14px;border-right:2px solid #e36414\"><img src=\"https://harbour.example/studio.svg\" width=\"64\" height=\"64\" alt=\"Harbour Studio\"></td>\n",
        "    <td style=\"padding-left:14px;line-height:1.5\">\n",
        "      <b style=\"font-size:15px;color:#0f4c5c\">Harbour Studio</b><br>\n",
        "      Open from Monday to Friday<br>\n",
        "      <a href=\"https://harbour.example\" style=\"color:#0f4c5c\">harbour.example</a>\n",
        "    </td>\n",
        "  </tr>\n",
        "</table>"
    )
    .into();
    let (museum, ferry, invoices, fair) = ("Label_3", "Label_2", "Label_4", "Label_5");
    let mona = || Letter::from("Mona Visser", "mona@harbour.example");
    let karim = || Letter::from("Karim Aziz", "karim@harbour.example");
    let hanna = || Letter::from("Hanna Mulder", "hanna@muldertrade.example");
    let sam = || Letter::from(SAM.0, SAM.1);
    old(&mut b, now);

    let two = "<div dir=\"ltr\"><p>Two directions for the cover. The museum wants to see both before they print the invitations.</p><p>Mona</p></div>";
    let t = b.deliver(&mona().cc("Eva de Wit <eva@harbour.example>").subject("Cover, second round").html(two).on(now, 2, "09:12").labels(&["INBOX", museum]));
    let both = format!(
        "<div dir=\"ltr\">Both are good. In A the blue could be darker, and B needs room for the title. Is there a link to it?</div>{}",
        quoted("Mona Visser", "Mon, 11 Jan 2027 at 09:12", two)
    );
    b.deliver(
        &sam().to("Mona Visser <mona@harbour.example>").cc("Eva de Wit <eva@harbour.example>").subject("Re: Cover, second round").html(&both).on(now, 2, "11:40").thread(t).labels(&["SENT", museum]),
    );
    let here = "<div dir=\"ltr\"><p>Hi Sam,</p><p>Here are both versions with the changes from Monday:</p><ul><li><b>A</b> keeps the sail, with a darker blue</li><li><b>B</b> has the red sun, and <a href=\"https://harbour.example/boats/title\">the new title</a></li></ul><p>I like B more now that the title has room. Can you choose <b>before Thursday</b>?</p><p><img src=\"cid:cover-a\" width=\"118\" height=\"149\" alt=\"Cover A\" style=\"margin-right:14px\"><img src=\"cid:cover-b\" width=\"118\" height=\"149\" alt=\"Cover B\"></p></div>";
    b.deliver(
        &mona()
            .cc("Eva de Wit <eva@harbour.example>")
            .subject("Re: Cover, second round")
            .html(&format!("{here}{}", quoted("Sam Example", "Mon, 11 Jan 2027 at 11:40", &both)))
            .picture("cover-a", SVG, COVER_A.as_bytes())
            .picture("cover-b", SVG, COVER_B.as_bytes())
            .file("Cover A.pdf", "application/pdf", &pdf(2_201_000))
            .file("Cover B.pdf", "application/pdf", &pdf(2_517_000))
            .on(now, 0, "13:41")
            .thread(t)
            .labels(&["INBOX", "UNREAD", museum]),
    );
    let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:fair-2027@example.com\r\nSUMMARY:Plan the spring fair\r\nDTSTART:20270114T140000Z\r\nDTEND:20270114T150000Z\r\nLOCATION:Room 2\r\nORGANIZER;CN=Joost Bakker:mailto:joost@fair.example\r\nATTENDEE:mailto:sam@harbour.example\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    b.deliver(
        &Letter::from("Joost Bakker", "joost@fair.example")
            .to("sam@harbour.example, Mona Visser <mona@harbour.example>, Karim Aziz <karim@harbour.example>")
            .subject("Plan the spring fair")
            .text("Thursday 14 January, 15:00 to 16:00, Room 2.\n\nShall we go through the stands and the posters? I have the floor plan with me.\n\nJoost\n")
            .calendar(ics)
            .on(now, 0, "12:58")
            .labels(&["INBOX", "UNREAD", fair]),
    );
    b.deliver(
        &karim()
            .subject("Proofs are at the printer")
            .text("Hi Sam,\n\nThey promise them for Thursday morning. The paper is the one we chose, 120 grams.\n\nThe job is at https://printworks.example/jobs/4471 (number 4471).\n\nKarim\n\n-- \nKarim Aziz\nHarbour Studio, Kade 12\n")
            .file("Order 4471.pdf", "application/pdf", &pdf(84_000))
            .on(now, 0, "10:05")
            .labels(&["INBOX"]),
    );
    let word = "<html xmlns:o=\"urn:schemas-microsoft-com:office:office\"><head><meta http-equiv=Content-Type content=\"text/html; charset=utf-8\"><style><!--\n@font-face {font-family:Calibri;}\np.MsoNormal, li.MsoNormal {margin:0cm; font-size:11.0pt; font-family:\"Calibri\",sans-serif;}\na:link {color:#0563C1; text-decoration:underline;}\n--></style></head><body lang=EN-GB link=\"#0563C1\"><div class=WordSection1><p class=MsoNormal><span style='color:#1F497D'>Hi Sam,<o:p></o:p></span></p><p class=MsoNormal><o:p>&nbsp;</o:p></p><p class=MsoNormal><span style='color:black'>Thank you, it’s paid. See you at the trade fair in Utrecht.</span></p><p class=MsoNormal><o:p>&nbsp;</o:p></p><p class=MsoNormal><b>Hanna Mulder</b></p><p class=MsoNormal><span style='color:gray'>Mulder Trade, Utrecht</span></p></div></body></html>";
    b.deliver(&hanna().subject("RE: Invoice 2026-114").html(word).on(now, 1, "16:22").labels(&["INBOX", invoices]));
    b.deliver(
        &sam()
            .to("Signmakers <quotes@signmakers.example>")
            .subject("Quote for the signs")
            .text("Hello,\n\nCould you send a price for twelve signs? The drawing is with this mail.\n\nSam\n")
            .file("Signs.pdf", "application/pdf", &pdf(61_000))
            .on(now, 4, "15:30")
            .labels(&["SENT"]),
    );

    for (i, (s, t, time)) in [
        ("Your proofs are on the press", "Job 4471, three hours to go", "13:05"),
        ("Job 4471 is planned", "It goes on the press today", "09:30"),
        ("Job 4466 was sent", "With Parcel Point, in two boxes", "08:50"),
        ("Job 4466 is packed", "It leaves this afternoon", "08:12"),
        ("We have your files", "Job 4471, two sheets", "07:40"),
    ]
    .into_iter()
    .enumerate()
    {
        let l =
            Letter::from("Printworks", "status@printworks.example").subject(s).html(&PRINTWORKS.replace("Your proofs are on the press", s).replace("Job 4471, three hours to go", t)).on(now, 0, time);
        b.deliver(&l.labels(if i < 3 { &["INBOX", "UNREAD", "CATEGORY_UPDATES"] } else { &["INBOX", "CATEGORY_UPDATES"] }));
    }
    b.deliver(
        &list(Letter::from("Paper & Ink Weekly", "weekly@paperink.example"))
            .header("Reply-To", "Ruth Blum <ruth@paperink.example>")
            .subject("The return of the risograph")
            .html(PAPER)
            .on(now, 0, "08:00")
            .labels(&["INBOX", "UNREAD", "CATEGORY_PROMOTIONS"]),
    );
    b.deliver(
        &list(Letter::from("Paper & Ink Weekly", "weekly@paperink.example"))
            .subject("Which glue for which paper")
            .html(&PAPER.replace("The return of the risograph", "Which glue for which paper"))
            .on(now, 7, "08:00")
            .labels(&["INBOX", "CATEGORY_PROMOTIONS"]),
    );
    b.deliver(&list(Letter::from("Museum Noord", "news@museumnoord.example")).subject("New: Boats on Paper").html(MUSEUM).on(now, 0, "07:30").labels(&["INBOX", "UNREAD", "CATEGORY_PROMOTIONS"]));
    for (d, s) in [(0, "Ferry timetable for the spring"), (2, "The lock is closed on Sunday"), (6, "New cranes for the east quay")] {
        let l = list(Letter::from("The Harbour Post", "news@harbourpost.example"))
            .subject(s)
            .text("More crossings on Friday evenings from March.\n\nRead it at https://harbourpost.example/today\n")
            .on(now, d, "06:45");
        b.deliver(&l.labels(if d < 3 { &["INBOX", "UNREAD", "CATEGORY_PROMOTIONS"] } else { &["INBOX", "CATEGORY_PROMOTIONS"] }));
    }
    b.deliver(
        &list(Letter::from("Letters & Type", "hello@letterstype.example"))
            .subject("Ten free typefaces")
            .text("And why the ampersand looks the way it does.\n")
            .on(now, 1, "18:03")
            .labels(&["INBOX", "CATEGORY_PROMOTIONS"]),
    );

    // What is done, and what is elsewhere.
    for (i, s) in ["Sketches for the ferry", "Timetable, first draft", "Colours of the line", "Photos of the quay"].into_iter().enumerate() {
        let labels: &[&str] = if i < 2 { &["UNREAD"] } else { &[] };
        let l =
            Letter::from("Dirk Post", "dirk@ferry.example").subject(s).text("Hello Sam,\n\nHere it is, as we spoke on the phone. Tell me what you think.\n\nDirk\n").on(now, 6 + 5 * i as i64, "10:20");
        b.deliver(&l.labels(&[&[ferry], labels].concat()));
    }
    b.deliver(&hanna().subject("Invoice 2026-101").text("Attached.\n\nHanna\n").file("Invoice 2026-101.pdf", "application/pdf", &pdf(40_000)).on(now, 40, "09:00").labels(&[invoices, "UNREAD"]));
    b.deliver(&karim().subject("Keys of the studio").text("The spare ones are with the neighbours, number 14.\n\nKarim\n").on(now, 25, "17:15").labels(&["STARRED"]));
    b.deliver(&sam().to("Mona Visser <mona@harbour.example>").subject("Poster for the fair").text("Hi Mona,\n\nA first idea for the poster:\n").on(now, 1, "17:50").labels(&["DRAFT"]));
    b.deliver(&Letter::from("Prize Office", "win@prize.example").subject("You have been chosen").html(HOSTILE).on(now, 3, "03:14").labels(&["SPAM", "UNREAD"]));
    b.deliver(&Letter::from("Printworks", "status@printworks.example").subject("Your password was used").text("From a new computer.\n").on(now, 9, "11:11").labels(&["TRASH"]));
    // (As Outlook on the web passes a mail on: only the subject says so.)
    let passed = "<html><body dir=\"ltr\"><div class=\"elementToProof\">Hi Sam,</div><div class=\"elementToProof\"><br></div><div class=\"elementToProof\">Can we still be there with the stand on Friday? Then I’ll ask for a mooring close by.</div><div class=\"elementToProof\"><br></div><div class=\"elementToProof\">Karim</div><div id=\"appendonsend\"></div><hr style=\"display:inline-block;width:98%\" tabindex=\"-1\"><div id=\"divRplyFwdMsg\" dir=\"ltr\"><font face=\"Calibri, sans-serif\" style=\"font-size:11pt\"><b>From:</b> Harbour Office &lt;office@quay.example&gt;<br><b>Sent:</b> Monday, 11 January 2027 08:30<br><b>To:</b> Karim Aziz &lt;karim@harbour.example&gt;<br><b>Subject:</b> Moorings on the east quay</font><div>&nbsp;</div></div><div><p>Dear guests,</p><p>The east quay is closed from <b>Friday 15 to Sunday 17 January</b>. Two places are free on the north side:</p><ul><li>number 12, up to 14 metres</li><li>number 15, up to 9 metres, with electricity</li></ul><p>Tell us before Wednesday which one you want.</p><p>The Harbour Office</p></div></body></html>";
    b.deliver(&karim().subject("FW: Moorings on the east quay").html(passed).on(now, 2, "08:52").labels(&[]));
    b
}

/// Older mail of the work account: a good year of it, and some from before.
fn old(b: &mut Mailbox, now: &Zoned) {
    let mona = || Letter::from("Mona Visser", "mona@harbour.example");
    let sam = || Letter::from(SAM.0, SAM.1);
    let words = "Final files for the printer. Everything is in the shared folder too.\n\nMona\n";
    // (Days back from 13 January 2027.)
    for (days, s, n, first) in [
        (2380i64, "Record cover", 5, "Twelve inches is a lot of room."),
        (2020, "Cover for the boat club", 2, "A quick one, for the anniversary."),
        (1890, "Cover letter", 1, "Would you read this before I send it?"),
        (1700, "Another cover, for the choir", 1, "They sing on boats, so there's a boat."),
        (1650, "Under cover", 1, "The tarpaulin is back from the repair."),
        (1240, "Book cover, the long version", 7, "All eleven versions, with notes."),
        (225, "Cover photo by Hanna", 1, "We may use it for the folder, with her name."),
        (117, "Menu cover, final", 4, words),
        (40, "Cover for the spring folder", 1, "The first sketches. Which one goes on?"),
    ] {
        let mut t = 0;
        for i in 0..n {
            let l = if i % 2 == 0 { mona() } else { sam().to("Mona Visser <mona@harbour.example>") };
            let l = l
                .subject(&if i == 0 { s.to_owned() } else { format!("Re: {s}") })
                .text(if i == 0 { first } else { "Good. Shall we go on with that one?\n" })
                .file("Cover.pdf", "application/pdf", &pdf(30_000))
                .on(now, days - i as i64 / 2, if i % 2 == 0 { "10:10" } else { "15:45" });
            let l = l.labels(if i % 2 == 0 { &["Label_3"] } else { &["SENT", "Label_3"] });
            let n = b.deliver(&if t == 0 { l } else { l.thread(t) });
            t = if t == 0 { n } else { t };
        }
    }
    let who = [("Karim Aziz", "karim@harbour.example"), ("Hanna Mulder", "hanna@muldertrade.example"), ("Joost Bakker", "joost@fair.example"), ("Dirk Post", "dirk@ferry.example")];
    for i in 0..48i64 {
        let (name, address) = who[i as usize % 4];
        let s = ["Plan for the week", "Lunch on Thursday", "Paper samples", "Opening hours", "The van", "Notes of the meeting"][i as usize % 6];
        let t = b.deliver(
            &Letter::from(name, address)
                .subject(s)
                .text("Hi Sam,\n\nA short one: is the plan for next week still the same? I can be there from ten.\n\nUntil then,\n")
                .on(now, 8 + 7 * i, "09:41")
                .labels(&[]),
        );
        if i % 3 == 0 {
            b.deliver(&sam().to(&format!("{name} <{address}>")).subject(&format!("Re: {s}")).text("Yes, from ten is fine.\n\nSam\n").on(now, 8 + 7 * i, "14:20").thread(t).labels(&["SENT"]));
        }
    }
}

/// The person's own account.
pub fn private(now: &Zoned) -> Mailbox {
    const ME: &str = "sam@example.org";
    let mut b = Mailbox::new(ME, labels(&[("Home", "#16a766"), ("Rowing club", "#2da2bb"), ("Travel", "#f691b3")]));
    b.aliases = vec![Alias { who: Address::new(SAM.0, ME), usual: true, ..Alias::default() }];
    let club = "Label_2";
    let crew = "Lotte Smit <lotte@rowing.example>, Dirk Post <dirk@ferry.example>, Eva de Wit <eva@example.com>";
    let who = |n: &str| match n {
        "eva" => Letter::from("Eva de Wit", "eva@example.com"),
        "lotte" => Letter::from("Lotte Smit", "lotte@rowing.example"),
        "dirk" => Letter::from("Dirk Post", "dirk@ferry.example"),
        "dad" => Letter::from("Dad", "wim@example.net"),
        _ => Letter::from("Sam Example", ME).to(crew),
    };
    let mut talk = |subject: &str, label: &[&str], lines: &[(&str, i64, &str, &str, bool)]| {
        let mut t = 0;
        for (n, days, time, words, unread) in lines {
            let mine = *n == "me";
            let mut labels = label.to_vec();
            labels.push(if mine { "SENT" } else { "INBOX" });
            if *unread {
                labels.push("UNREAD");
            }
            let l = who(n).subject(&if t == 0 { subject.to_owned() } else { format!("Re: {subject}") }).text(words).on(now, *days, time).labels(&labels);
            let l = if mine { l } else { l.cc(crew) };
            let n = b.deliver(&if t == 0 { l } else { l.thread(t) });
            t = if t == 0 { n } else { t };
        }
    };
    talk(
        "Saturday: who drives?",
        &[],
        &[
            ("lotte", 2, "19:02", "The start is at half past ten, so we have to leave early. Who has a car?\n", false),
            ("dirk", 2, "20:15", "Mine is with the garage until Monday, sorry.\n", false),
            ("me", 1, "08:30", "I can take two, but no oars.\n", false),
            ("lotte", 1, "21:47", "Then we need one more. The start is at half past ten, so not much later than nine.\n", false),
            ("eva", 0, "11:20", "I can take three people and the oars. We leave from the boathouse at nine.\n\nEva\n", true),
        ],
    );
    talk(
        "A name for the new boat",
        &[club],
        &[
            ("lotte", 9, "18:00", "The new eight comes in March and has no name yet. Who has an idea?\n", false),
            ("dirk", 9, "18:20", "Kade 12.\n", false),
            ("eva", 9, "19:01", "Something with wings, please.\n", false),
            ("me", 8, "08:10", "Zeemeeuw?\n", false),
            ("dirk", 8, "09:44", "They steal your lunch.\n", false),
            ("eva", 7, "12:00", "Which is why it fits.\n", false),
            ("lotte", 5, "20:30", "I made a vote of it: https://rowing.example/vote\n", false),
            ("me", 4, "07:55", "Voted.\n", false),
            ("lotte", 1, "20:41", "The vote is open until Sunday. So far “Zeemeeuw” is ahead by two.\n\nLotte\n", true),
        ],
    );
    let garden = |n: u32| match n {
        1 => include_str!("art/garden1.svg"),
        2 => include_str!("art/garden2.svg"),
        _ => include_str!("art/garden3.svg"),
    };
    let mut l = who("dad").subject("The garden in the snow").text("Three photos from this morning. The robin came back.\n\nDad\n");
    for n in 1..4 {
        l = l.file(&format!("garden {n}.svg"), SVG, garden(n).as_bytes());
    }
    b.deliver(&l.on(now, 1, "10:12").labels(&["INBOX", "UNREAD"]));
    b.deliver(&who("me").to("Dad <wim@example.net>").subject("Sunday lunch").text("We come at one. Shall I bring bread?\n\nSam\n").on(now, 12, "10:00").labels(&["SENT"]));
    let auto = |name: &str, address: &str, s: &str, t: &str| Letter::from(name, address).subject(s).text(&format!("{t}.\n\nThis mail was sent by a program. Nobody reads your answer.\n"));
    for (d, time, s, t, unread) in [
        (0, "12:40", "Boarding pass for Friday", "The 17:40 from the north quay, two bicycles", true),
        (0, "09:20", "Your crossing on Friday", "Booking KD204, two people", true),
        (3, "14:00", "How was your crossing?", "It takes a minute", false),
    ] {
        b.deliver(&auto("Ferry Booking", "tickets@ferrybooking.example", s, t).on(now, d, time).labels(if unread {
            &["INBOX", "UNREAD", "CATEGORY_UPDATES", "Label_3"]
        } else {
            &["INBOX", "CATEGORY_UPDATES"]
        }));
    }
    b.deliver(&auto("Kade Bank", "post@kadebank.example", "Your statement is ready", "December 2026, account ending in 204").on(now, 0, "10:52").labels(&["INBOX", "UNREAD", "CATEGORY_UPDATES"]));
    b.deliver(&auto("Kade Bank", "post@kadebank.example", "A new card is on its way", "It comes with the post this week").on(now, 5, "10:52").labels(&["INBOX", "CATEGORY_UPDATES"]));
    b.deliver(&auto("Parcel Point", "parcels@parcelpoint.example", "Your parcel is waiting", "Pick it up before Tuesday at the corner shop").on(now, 0, "09:12").labels(&[
        "INBOX",
        "UNREAD",
        "CATEGORY_UPDATES",
    ]));
    b.deliver(&auto("City Library", "desk@library.example", "Two books are due", "You can renew them once more").on(now, 1, "08:00").labels(&["INBOX", "CATEGORY_UPDATES"]));
    b.deliver(
        &list(Letter::from("Kade Cycling", "routes@kadecycling.example"))
            .subject("Three routes along the dunes")
            .text("With a map to print and a stop for soup.\n\nhttps://kadecycling.example/dunes\n")
            .on(now, 1, "17:00")
            .labels(&["INBOX", "UNREAD", "CATEGORY_PROMOTIONS"]),
    );
    b.deliver(&Letter::from("Neighbours of number 9", "nine@example.net").subject("The gate").text("It sticks again. Shall we oil it on Saturday?\n").on(now, 20, "12:30").labels(&["Label_1"]));
    b
}

/// An account that is no Gmail: nobody sorts its mail, and what programs
/// send says so itself or not at all.
pub fn boat(now: &Zoned, me: &str) -> Mailbox {
    let mut b = Mailbox::new(me, labels(&[("Boat", "#2da2bb"), ("Boat/Papers", "#2da2bb"), ("Winter work", "#ffad47")]));
    b.aliases = vec![Alias { who: Address::new(SAM.0, me), usual: true, ..Alias::default() }];
    let mut talk = |subject: &str, label: &[&str], lines: &[(&str, &str, i64, &str, &str, bool)]| {
        let mut t = 0;
        for (name, address, days, time, words, unread) in lines {
            let mine = address.is_empty();
            let mut labels = label.to_vec();
            if mine {
                labels.push("SENT");
            } else if label.is_empty() {
                labels.push("INBOX");
            }
            if *unread {
                labels.push("UNREAD");
            }
            let l = if mine { Letter::from(SAM.0, me).to(&format!("{} <{}>", lines[0].0, lines[0].1)) } else { Letter::from(name, address) };
            let l = l.subject(&if t == 0 { subject.to_owned() } else { format!("Re: {subject}") }).text(words).on(now, *days, time).labels(&labels);
            let n = b.deliver(&if t == 0 { l } else { l.thread(t) });
            t = if t == 0 { n } else { t };
        }
    };
    const NOOR: (&str, &str) = ("Noor Bakker", "noor@sailmaker.example");
    const RUBEN: (&str, &str) = ("Ruben Mol", "ruben@haven.example");
    talk(
        "The new mainsail",
        &[],
        &[
            (NOOR.0, NOOR.1, 3, "10:12", "Hello Sam,\n\nThe cloth is here. Do you want two rows of reefs or three?\n\nNoor\n", false),
            ("", "", 3, "12:40", "Two is enough, we never go out in more than that.\n", false),
            (NOOR.0, NOOR.1, 0, "11:05", "Two it is. It is ready on 12 February, and you can pick it up in the loft.\n\nNoor\n", true),
        ],
    );
    talk(
        "Your place this winter",
        &[],
        &[(RUBEN.0, RUBEN.1, 1, "16:20", "Hi Sam,\n\nThe jetty is repaired in week 4. Can the boat lie on the other side until then? The water is on again from March.\n\nRuben\n", true)],
    );
    talk(
        "Who takes the varnish?",
        &["Label_3"],
        &[("Joris Kok", "joris@example.net", 16, "19:30", "I have half a tin left, and two brushes that still bend.\n", false), ("", "", 15, "08:15", "Bring both. I have the sandpaper.\n", false)],
    );
    talk("Survey of the hull", &["Label_2"], &[("Marit Dijk", "marit@surveyor.example", 40, "09:00", "The report goes with this. In short: she is dry, and the rudder needs a new bush.\n", false)]);
    // (From before the time that is kept on the computer.)
    talk("The old mainsail", &["Label_1"], &[(NOOR.0, NOOR.1, 500, "14:00", "I can mend the tear, but the cloth is tired. Think of a new one in a year or two.\n", false)]);
    let auto = |name: &str, address: &str, s: &str, t: &str| Letter::from(name, address).subject(s).text(&format!("{t}.\n"));
    b.deliver(&auto("Harbour Office", "no-reply@haven.example", "Your invoice for January", "Berth 14, one month. It is paid on the 20th").on(now, 0, "08:30").labels(&["INBOX", "UNREAD"]));
    b.deliver(&auto("Tide Alarm", "alarm@tides.example", "High water at 04:12", "2.31 m at the lock").header("Auto-Submitted", "auto-generated").on(now, 0, "06:00").labels(&["INBOX", "UNREAD"]));
    b.deliver(
        &list(Letter::from("Classic Boats", "letter@classicboats.example"))
            .subject("Six yawls for the spring")
            .text("One of them needs a new deck, and says so.\n\nhttps://classicboats.example/spring\n")
            .on(now, 2, "17:00")
            .labels(&["INBOX", "UNREAD"]),
    );
    b.deliver(&Letter::from("Winning Mail", "you@prizes.example").subject("You won a boat").text("Only today.\n").on(now, 4, "03:00").labels(&["SPAM", "UNREAD"]));
    b
}

/// An account that only programs write to.
pub fn machine(now: &Zoned) -> Mailbox {
    let mut b = Mailbox::new("builds@harbour.example", labels(&[("Builds", "#4986e7")]));
    for i in 0..30i64 {
        let l = Letter::from("Build Server", "build@ci.example").subject(&format!("Build {} finished", 9000 - i)).text("All 412 tests passed in 3 minutes.\n").on(now, i / 6, "12:00");
        b.deliver(&l.labels(if i % 5 == 0 { &["INBOX", "UNREAD", "CATEGORY_UPDATES"] } else { &["INBOX", "CATEGORY_UPDATES"] }));
    }
    b
}
