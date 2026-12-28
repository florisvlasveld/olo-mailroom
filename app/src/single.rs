//! The single keys: what each does while nobody is typing. There are two
//! sets, as Gmail has them and as Spark does. What the menus and the window
//! Single Keys show comes from the same table as what a key does.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Keys {
    Gmail,
    Spark,
}

/// Those of Gmail that mean something else in Spark, or nothing. (G is the
/// first of two: see `after_g`. Of two keys for one command the menus show
/// the first.)
const GMAIL: [(&str, &str); 11] = [
    ("r", "reply"),
    ("R", "reply-window"),
    ("o", "open"),
    ("u", "back"),
    ("p", "previous-message"),
    ("s", "toggle-star"),
    ("e", "done"),
    ("b", "snooze"),
    ("/", "find"),
    // (Olo Mail's, for who comes from there.)
    ("y", "done"),
    ("h", "snooze"),
];

/// Spark's, of its set “Spark Desktop”. (⇧N is ours: P prints there.)
const SPARK: [(&str, &str); 15] = [
    ("right", "next"),
    ("left", "previous"),
    ("r", "reply:all"),
    ("R", "reply"),
    ("e", "done"),
    ("s", "snooze"),
    ("d", "toggle-star"),
    ("g", "set-aside"),
    ("u", "toggle-read"),
    ("p", "print"),
    ("o", "collapse-all"),
    ("O", "expand-all"),
    ("/", "sidebar"),
    ("N", "previous-message"),
    // (It means nothing there, so it stays.)
    ("b", "snooze"),
];

const BOTH: [(&str, &str); 24] = [
    ("j", "next"),
    ("k", "previous"),
    ("n", "next-message"),
    ("a", "reply:all"),
    ("f", "reply:forward"),
    ("A", "reply-window:all"),
    ("F", "reply-window:forward"),
    ("c", "new-mail"),
    ("x", "select"),
    ("[", "done-previous"),
    ("]", "done-next"),
    ("i", "toggle-priority"),
    ("w", "set-aside"),
    ("m", "toggle-mute"),
    ("S", "sender"),
    ("T", "task"),
    ("E", "event"),
    ("l", "label"),
    ("v", "move"),
    ("#", "trash"),
    ("!", "spam"),
    ("I", "read"),
    ("U", "unread"),
    ("z", "undo"),
];

/// The keys of the window Single Keys, and what it says of them.
const GMAIL_LINES: [(&str, &str); 33] = [
    ("J", "The next mail"),
    ("K", "The previous one"),
    ("O, ↩", "Open"),
    ("U", "Back to the list"),
    ("N", "The next message in it"),
    ("P", "The previous message"),
    ("X", "Select"),
    ("⇧↓", "Select more"),
    ("/", "Search"),
    ("⌘K", "Every command"),
    ("G, I", "The inbox"),
    ("G, S", "Starred. B for Snoozed, T for Sent, D for Drafts, A for All Mail, L for a label"),
    ("C", "New mail"),
    ("R", "Reply to the sender. ⇧R in a window"),
    ("A", "Reply to everyone. ⇧A in a window"),
    ("F", "Forward. ⇧F in a window"),
    ("E, Y", "Done"),
    ("[ ]", "Done, and to the previous or the next"),
    ("S", "Star"),
    ("I", "Priority"),
    ("W", "Set aside"),
    ("B, H", "Snooze…"),
    ("M", "Mute"),
    ("L", "Label…"),
    ("V", "Move…"),
    ("⇧I", "Mark as read"),
    ("⇧U", "Mark as unread"),
    ("#", "Delete"),
    ("!", "Spam"),
    ("⇧S", "The sender’s card"),
    ("⇧T", "Make a task"),
    ("⇧E", "New event"),
    ("Z", "Undo"),
];

const SPARK_LINES: [(&str, &str); 38] = [
    ("→, J", "The next mail"),
    ("←, K", "The previous one"),
    ("↩", "Open"),
    ("N", "The next message in it"),
    ("⇧N", "The previous message"),
    ("⇧O", "Expand All"),
    ("O", "Collapse All"),
    ("X", "Select"),
    ("⇧↓", "Select more"),
    ("/", "The sidebar"),
    ("⌘F", "Search"),
    ("⌘K", "Every command"),
    ("C", "New mail"),
    ("R, A", "Reply to everyone. ⇧A in a window"),
    ("⇧R", "Reply to the sender"),
    ("F", "Forward. ⇧F in a window"),
    ("⌘↩", "Send"),
    ("⇧⌘↩", "Send and Done"),
    ("P", "Print…"),
    ("E", "Done"),
    ("[ ]", "Done, and to the previous or the next"),
    ("⇧⌘E", "Mark All Done"),
    ("D", "Star"),
    ("I", "Priority"),
    ("G, W", "Set aside"),
    ("S, B", "Snooze…"),
    ("M", "Mute"),
    ("L", "Label…"),
    ("V", "Move…"),
    ("U", "Mark as read or unread"),
    ("⇧I", "Mark as read"),
    ("⇧U", "Mark as unread"),
    ("#", "Delete"),
    ("!", "Spam"),
    ("⇧S", "The sender’s card"),
    ("⇧T", "Make a task"),
    ("⇧E", "New event"),
    ("Z", "Undo"),
];

impl Keys {
    pub const ALL: [Keys; 2] = [Keys::Gmail, Keys::Spark];

    pub fn word(self) -> &'static str {
        match self {
            Keys::Gmail => "gmail",
            Keys::Spark => "spark",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Keys::Gmail => "Like Gmail",
            Keys::Spark => "Like Spark",
        }
    }

    pub fn of(word: &str) -> Option<Keys> {
        Keys::ALL.into_iter().find(|k| k.word() == word)
    }

    /// Every key and its command, those of this set alone first.
    fn all(self) -> impl Iterator<Item = (&'static str, &'static str)> {
        let own: &'static [_] = match self {
            Keys::Gmail => &GMAIL,
            Keys::Spark => &SPARK,
        };
        own.iter().chain(&BOTH).copied()
    }

    /// What a key does: the letter that was typed, or the key's name.
    pub fn command(self, typed: &str) -> Option<&'static str> {
        // (The window that lists them.)
        if typed == "?" { Some("keys") } else { self.all().find(|(k, _)| *k == typed).map(|(_, c)| c) }
    }

    /// The key of a command, as a menu shows it. Empty: it has none.
    pub fn shown(self, command: &str) -> String {
        self.all().find(|(_, c)| *c == command).map(|(k, _)| written(k)).unwrap_or_default()
    }

    /// What the window Single Keys shows.
    pub fn lines(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Keys::Gmail => &GMAIL_LINES,
            Keys::Spark => &SPARK_LINES,
        }
    }

    /// ⌘Return sends an answer and has its mail done, and with Shift it only
    /// sends. In Spark it is the other way round.
    pub fn sends_and_done(self) -> bool {
        self == Keys::Gmail
    }
}

/// Where Gmail's G and another key go.
pub fn after_g(typed: &str) -> Option<&'static str> {
    Some(match typed {
        "i" => "go:inbox",
        "s" => "go:starred",
        "b" => "go:snoozed",
        "t" => "go:sent",
        "d" => "go:drafts",
        "a" => "go:all",
        "l" => "go-label",
        _ => return None,
    })
}

fn written(key: &str) -> String {
    match key {
        "right" => "→".into(),
        "left" => "←".into(),
        k if k.chars().all(char::is_uppercase) => format!("⇧{k}"),
        k => k.to_uppercase(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    /// A key that stands in two places would do the first and show the
    /// second.
    #[test]
    fn a_key_does_one_thing() {
        for set in Keys::ALL {
            let mut seen = HashSet::new();
            assert_eq!(set.all().map(|(k, _)| k).filter(|k| !seen.insert(*k)).collect::<Vec<_>>(), [""; 0], "{set:?}");
        }
    }

    /// The window names every key there is, and none that does nothing.
    #[test]
    fn the_window_lists_what_the_keys_do() {
        for set in Keys::ALL {
            let does: HashSet<String> = set.all().map(|(k, _)| written(k)).collect();
            let mut listed = HashSet::new();
            for (keys, says) in set.lines() {
                // (Also those that a line ends with: “⇧A in a window”.)
                let more = says.split(' ').filter(|w| w.starts_with('⇧'));
                // (G, I and G, S are two keys after each other in Gmail's.)
                let keys: Vec<&str> = if set == Keys::Gmail && keys.starts_with('G') { Vec::new() } else { keys.split([',', ' ']).filter(|k| !k.is_empty()).collect() };
                listed.extend(keys.into_iter().chain(more).filter(|k| !k.contains(['⌘', '↩', '↓'])).map(str::to_owned));
            }
            assert_eq!(listed, does, "{set:?}");
        }
    }

    #[test]
    fn a_menu_shows_the_key_of_its_set() {
        let of = |command| Keys::ALL.map(|k| k.shown(command));
        assert_eq!(of("reply"), ["R", "⇧R"]);
        assert_eq!(of("reply:all"), ["A", "R"]);
        assert_eq!(of("toggle-star"), ["S", "D"]);
        assert_eq!(of("set-aside"), ["W", "G"]);
        assert_eq!(of("done"), ["E", "E"]);
        assert_eq!(of("snooze"), ["B", "S"]);
        assert_eq!(of("next"), ["J", "→"]);
        assert_eq!(of("toggle-read"), ["", "U"]);
        assert_eq!(of("gmail"), ["", ""]);
    }
}
