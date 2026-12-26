//! How large and how roomy it is: Text Size and Spacing, as in Tickbox and
//! Datebook. Everything that is measured by its text asks here.

use std::sync::atomic::{AtomicU16, Ordering};

use olo_kit::style;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Spacing {
    Compact,
    Standard,
    Roomy,
}

impl Spacing {
    pub const ALL: [Spacing; 3] = [Spacing::Compact, Spacing::Standard, Spacing::Roomy];

    pub fn word(self) -> &'static str {
        match self {
            Spacing::Compact => "compact",
            Spacing::Standard => "standard",
            Spacing::Roomy => "roomy",
        }
    }

    pub fn of(word: &str) -> Option<Spacing> {
        Spacing::ALL.into_iter().find(|s| s.word() == word)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sizes {
    text: u8,
    pub spacing: Spacing,
}

pub const USUAL_TEXT: u8 = style::PLAIN_SIZE as u8;
pub const LEAST_TEXT: u8 = 11;
pub const MOST_TEXT: u8 = 16;

static NOW: AtomicU16 = AtomicU16::new(u16::from_be_bytes([USUAL_TEXT, Spacing::Standard as u8]));

/// The sizes in force.
pub fn sized() -> Sizes {
    let [text, spacing] = NOW.load(Ordering::Relaxed).to_be_bytes();
    Sizes { text, spacing: Spacing::ALL[spacing as usize] }
}

pub fn set(to: Sizes) {
    NOW.store(u16::from_be_bytes([to.text, to.spacing as u8]), Ordering::Relaxed);
}

impl Sizes {
    pub fn new(text: u8, spacing: Spacing) -> Sizes {
        Sizes { text: text.clamp(LEAST_TEXT, MOST_TEXT), spacing }
    }

    pub fn text(self) -> u8 {
        self.text
    }

    pub fn plain(self) -> f32 {
        self.text as f32
    }

    pub fn small(self) -> f32 {
        self.plain() + style::SMALL_SIZE - style::PLAIN_SIZE
    }

    pub fn heading(self) -> f32 {
        self.plain() + 7.0
    }

    fn more(self) -> f32 {
        self.plain() - style::PLAIN_SIZE
    }

    /// `points` at the usual text, and `by` more for each point of text.
    fn grown(self, points: f32, by: f32) -> f32 {
        (points + self.more() * by).round()
    }

    /// A width that holds the same words at any size.
    pub fn wide(self, points: f32) -> f32 {
        (points * self.plain() / style::PLAIN_SIZE).round()
    }

    fn air(self) -> f32 {
        match self.spacing {
            Spacing::Compact => -4.0,
            Spacing::Standard => 0.0,
            Spacing::Roomy => 8.0,
        }
    }

    /// The room in the page of a mail: 1 is the usual.
    pub fn space(self) -> f64 {
        match self.spacing {
            Spacing::Compact => 0.75,
            Spacing::Standard => 1.0,
            Spacing::Roomy => 1.35,
        }
    }

    /// Between two lines of text in one row.
    pub fn line(self) -> f32 {
        self.grown(17.0, 1.35)
    }

    /// A mail beside its text, with so many lines of it.
    pub fn row(self, lines: u8) -> f32 {
        self.grown(16.0 + self.air(), 0.0) + self.line() * (1.0 + lines as f32)
    }

    /// A mail in one line, for a wide list.
    pub fn one(self) -> f32 {
        self.grown(38.0 + self.air() * 0.75, 1.5)
    }

    /// Someone new: who, the address, the mail, and the buttons.
    pub fn stranger(self) -> f32 {
        self.grown(62.0 + self.air(), 0.0) + 3.0 * self.line()
    }

    /// The line of a kind of mail.
    pub fn kind(self) -> f32 {
        self.grown(44.0 + self.air() * 0.75, 1.5)
    }

    pub fn day(self) -> f32 {
        self.grown(32.0 + self.air() * 0.5, 1.5)
    }

    pub fn card(self) -> f32 {
        self.grown(42.0 + self.air() * 0.5, 1.5)
    }

    pub fn side_row(self) -> f32 {
        self.grown(26.0 + self.air() * 0.5, 1.5)
    }

    pub fn side_heading(self) -> f32 {
        self.grown(36.0 + self.air() * 0.5, 1.5)
    }

    pub fn face(self) -> f32 {
        self.grown(26.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_line_is_cut_at_any_size() {
        for s in (LEAST_TEXT..=MOST_TEXT).flat_map(|t| Spacing::ALL.map(|s| Sizes::new(t, s))) {
            let high = s.plain() * style::LINE_HEIGHT;
            assert!(s.line() >= high - 1.0, "{s:?}");
            for (row, what) in [(s.one(), "a mail in one line"), (s.kind(), "a kind"), (s.day(), "a day"), (s.side_row(), "the sidebar")] {
                assert!(row >= high, "{s:?}: {what} is cut");
            }
            assert!(s.row(1) >= 2.0 * s.line() + 6.0 && s.row(1) >= s.face() + 8.0, "{s:?}");
        }
        let s = Sizes::new(12, Spacing::Standard);
        assert_eq!((s.row(1), s.one(), s.side_row(), s.face()), (50.0, 38.0, 26.0, 26.0));
    }
}
