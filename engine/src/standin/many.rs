//! A very full account: hundreds of thousands of messages, each made again
//! from its number when someone asks for it.

use std::collections::BTreeSet;

use jiff::Zoned;

use super::{Kept, Letter, Mailbox, Raw, letters};

const WHO: [(&str, &str); 12] = [
    ("Printworks", "status@printworks.example"),
    ("Build Server", "build@ci.example"),
    ("Kade Bank", "post@kadebank.example"),
    ("Ferry Booking", "tickets@ferry.example"),
    ("Mona Visser", "mona@harbour.example"),
    ("Issue Tracker", "tracker@harbour.example"),
    ("The Harbour Post", "news@harbourpost.example"),
    ("Karim Aziz", "karim@harbour.example"),
    ("Backup", "backup@harbour.example"),
    ("City Library", "desk@library.example"),
    ("Joost Bakker", "joost@fair.example"),
    ("Monitoring", "alerts@monitor.example"),
];
const WHAT: [&str; 12] = [
    "Job finished",
    "Your statement",
    "Proof ready",
    "Report of the night",
    "Ticket was changed",
    "Timetable",
    "Cover for the folder",
    "Backup complete",
    "Books are due",
    "Stand at the fair",
    "Disk is filling",
    "Invoice",
];
const WORDS: [&str; 24] = [
    "harbour", "paper", "boat", "press", "cover", "number", "morning", "window", "ferry", "museum", "garden", "invoice", "proof", "sheet", "colour", "station", "report", "server", "weekend",
    "letter", "customer", "delivery", "meeting", "quay",
];

/// The same number for the same seed, and no order in them.
fn mix(seed: u32) -> u64 {
    let mut x = u64::from(seed).wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(0x1234_5678);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

pub fn raw(seed: u32, at: i64, to: &str) -> Vec<u8> {
    let r = mix(seed);
    let (name, address) = WHO[(r % 12) as usize];
    let words: Vec<&str> = (0..30 + (r >> 9) % 60).map(|i| WORDS[(mix(seed.wrapping_add(i as u32 * 7919)) % 24) as usize]).collect();
    let mut l = Letter::from(name, address).subject(&format!("{} {}", WHAT[((r >> 5) % 12) as usize], seed)).text(&format!("{}.\n\nNumber {seed}.", words.join(" "))).at(at);
    if r % 12 % 5 != 4 {
        l = l.header("List-Unsubscribe", "<https://lists.example/leave>");
    }
    l.raw(to)
}

pub fn full(conversations: u32, now: &Zoned) -> Mailbox {
    let mut b = Mailbox::new("full@harbour.example", letters::labels(&[("Builds", "#4986e7"), ("Builds/Nightly", ""), ("Invoices", "#ffad47"), ("Reports", "")]));
    let end = now.timestamp().as_millisecond();
    // Three years of it, the oldest first.
    let gap = 3 * 365 * 86_400_000 / i64::from(conversations.max(1));
    let mut thread = 0;
    for seed in 0..conversations + conversations / 2 {
        let r = mix(seed);
        let at = end - (i64::from(conversations + conversations / 2 - seed)) * gap * 2 / 3;
        // Every third is an answer to the one before.
        if seed % 3 != 2 {
            thread = 0;
        }
        let mut places: BTreeSet<String> = BTreeSet::new();
        let machine = r % 12 % 5 != 4;
        if machine {
            places.insert("CATEGORY_UPDATES".into());
        }
        if r % 7 < 2 || seed + 400 > conversations {
            places.insert("INBOX".into());
        }
        if r % 4 == 0 {
            places.insert(format!("Label_{}", 1 + (r >> 3) % 4));
        }
        let n = b.put(Kept { thread, at, places, unread: r % 5 == 0, starred: r % 400 == 0, size: 900, raw: Raw::Made(seed) });
        thread = b.messages[&n].thread;
    }
    // (Nobody has heard of any of it yet.)
    b.history.clear();
    b
}
