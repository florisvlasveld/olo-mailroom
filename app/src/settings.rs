//! What this computer keeps about the windows. What the person chose about
//! accounts and senders is in the engine's own file (`mailroom_engine::own`).

use std::{collections::BTreeMap, path::PathBuf};

use mailroom_engine::model::Place;
use olo_sync::Mutex;
use serde::{Deserialize, Serialize};

use crate::{
    hub::hub,
    single::Keys,
    sizes::{self, Sizes, Spacing},
};

/// How the sidebar stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Full,
    Strip,
    Hidden,
}

/// The three lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum List {
    Focused,
    Cards,
    Simple,
}

impl List {
    pub const ALL: [List; 3] = [List::Focused, List::Cards, List::Simple];

    pub fn word(self) -> &'static str {
        match self {
            List::Focused => "focused",
            List::Cards => "cards",
            List::Simple => "simple",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            List::Focused => "Focused List",
            List::Cards => "Unread Cards",
            List::Simple => "Simple List",
        }
    }

    pub fn of(word: &str) -> Option<List> {
        List::ALL.into_iter().find(|l| l.word() == word)
    }
}

/// What happens with pictures from the internet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pictures {
    Ask,
    /// Of people the person wrote to.
    Known,
    Always,
}

/// When a day begins to be morning, and so on: what Snooze and Send Later
/// offer. In minutes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Times {
    pub morning: u16,
    pub afternoon: u16,
    pub evening: u16,
    /// On Saturday.
    pub weekend: u16,
}

impl Default for Times {
    fn default() -> Times {
        Times { morning: 8 * 60, afternoon: 13 * 60, evening: 18 * 60, weekend: 9 * 60 }
    }
}

impl Times {
    /// By its word.
    pub fn of(&mut self, word: &str) -> &mut u16 {
        match word {
            "morning" => &mut self.morning,
            "afternoon" => &mut self.afternoon,
            "evening" => &mut self.evening,
            _ => &mut self.weekend,
        }
    }
}

/// What `Settings::first` can be.
pub const FIRST: [usize; 5] = [0, 1, 3, 5, 10];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub side: Side,
    pub side_width: Option<f32>,
    pub list_width: Option<f32>,
    /// Which list a place has, by its word. One that isn't here has the
    /// Focused List as an inbox, and else the Simple List.
    pub lists: BTreeMap<String, List>,
    /// A mail opens over the list, and not beside it.
    pub over: bool,
    /// Lines of the mail's text in the list.
    pub lines: u8,
    pub times: Times,
    /// The labels of a mail stand in its row.
    pub labels: bool,
    /// What the person chose for one label, by its account and its ID. Else
    /// it is as at Gmail.
    pub label: BTreeMap<String, bool>,
    /// The row of fonts and lists shows while writing. Without it, it comes
    /// beside text that is chosen.
    pub fonts: bool,
    /// The labels that stand by themselves under the mailboxes, each by its
    /// account and its ID, as the person added them.
    pub favorites: Vec<String>,
    /// Kinds that show in full, like people's mail.
    pub full: Vec<String>,
    /// Invitations are a kind of their own.
    pub invitations: bool,
    /// The lines of the kinds stand under Today, and not on the day of
    /// their newest mail.
    pub under_today: bool,
    /// So many conversations of Priority show until the person asks for all.
    /// 0: all of them, always.
    pub first: usize,
    pub pictures: Pictures,
    pub text_size: u8,
    pub spacing: String,
    pub animations: bool,
    /// Single letters do things.
    pub letters: bool,
    /// Whose keys they are, and ⌘Return.
    pub keys: Keys,
    /// Reading and notifying go on with no window open.
    pub background: bool,
    pub notify: bool,
    /// Priority and People, unless one of them is here.
    pub quiet_groups: Vec<String>,
    pub quiet_accounts: Vec<String>,
    /// Mailroom looks, when it opens, whether email links open in it, and
    /// offers that when they don't.
    pub ask_links: bool,
    /// Mailroom looks for new versions of itself once a day.
    pub updates: bool,
    /// The person has seen the page with the accounts.
    pub welcomed: bool,
    /// The parts of the sidebar that are folded.
    pub folded: Vec<String>,
    /// So many seconds a mail can still be held after Send.
    pub undo_send: u8,
    /// The keys that begin a mail in every program, as the desktop reads
    /// them. Empty: none.
    pub new_key: String,
    /// How large the designed mail of a sender is.
    pub zoom: BTreeMap<String, f64>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            side: Side::Full,
            side_width: None,
            list_width: None,
            lists: BTreeMap::new(),
            over: false,
            lines: 1,
            times: Times::default(),
            labels: true,
            label: BTreeMap::new(),
            fonts: true,
            favorites: Vec::new(),
            full: Vec::new(),
            invitations: false,
            under_today: false,
            first: 0,
            pictures: Pictures::Ask,
            text_size: sizes::USUAL_TEXT,
            spacing: Spacing::Standard.word().into(),
            animations: true,
            letters: true,
            keys: Keys::Gmail,
            background: true,
            notify: true,
            quiet_groups: Vec::new(),
            quiet_accounts: Vec::new(),
            ask_links: true,
            updates: true,
            welcomed: false,
            folded: vec!["more".into()],
            undo_send: 10,
            new_key: String::new(),
            zoom: BTreeMap::new(),
        }
    }
}

pub fn path() -> PathBuf {
    olo_xdg::user_config_home().unwrap_or_else(|| PathBuf::from("/nonexistent")).join("mailroom").join("settings.json")
}

/// The word that `Settings::label` has for one.
pub fn label_word(account: &str, id: &str) -> String {
    format!("{account}/{id}")
}

static SHARED: Mutex<Option<Settings>> = Mutex::new(None);

impl Settings {
    /// As the file has them.
    pub fn load() -> Settings {
        olo_kit::store::load(&path()).unwrap_or_default()
    }

    /// As this program's windows have them.
    pub fn shared() -> Settings {
        SHARED.lock().unwrap().get_or_insert_with(Settings::load).clone()
    }

    /// Whether the row of fonts always shows.
    pub fn has_fonts() -> bool {
        SHARED.lock().unwrap().get_or_insert_with(Settings::load).fonts
    }

    pub fn save(&self) {
        *SHARED.lock().unwrap() = Some(self.clone());
        olo_kit::store::save(path(), self);
        hub().settings();
    }

    /// Labels that are known by another ID now, or are gone: what was chosen
    /// for each goes along with it. Whether anything was.
    pub fn follow(&mut self, f: &crate::labels::Followed) -> bool {
        let was = serde_json::to_string(self).unwrap_or_default();
        for (old, new) in &f.ids {
            // (Two ways to write it: `account/ID`, and as a place to go to.)
            let word = |id: &String| label_word(&f.account, id);
            let place = |id: &String| crate::at::At::Label(f.account.clone(), id.clone()).word();
            for (from, to) in [(word(old), new.as_ref().map(word)), (place(old), new.as_ref().map(place))] {
                for all in [&mut self.favorites, &mut self.folded] {
                    if let Some(i) = all.iter().position(|x| *x == from) {
                        match &to {
                            Some(to) => all[i].clone_from(to),
                            None => _ = all.remove(i),
                        }
                    }
                }
                if let (Some(on), Some(to)) = (self.label.remove(&from), &to) {
                    self.label.insert(to.clone(), on);
                }
                if let (Some(l), Some(to)) = (self.lists.remove(&from), &to) {
                    self.lists.insert(to.clone(), l);
                }
            }
        }
        serde_json::to_string(self).unwrap_or_default() != was
    }

    /// Whether this label stands in the rows of the list.
    pub fn lists(&self, account: &str, p: &Place) -> bool {
        self.labels && self.label.get(&label_word(account, &p.id)).copied().unwrap_or(!p.unlisted)
    }

    /// The single keys, when they do something.
    pub fn single(&self) -> Option<Keys> {
        self.letters.then_some(self.keys)
    }

    /// The single key of a command, for a menu. Empty: it has none now.
    pub fn key_of(&self, command: &str) -> String {
        self.single().map(|k| k.shown(command)).unwrap_or_default()
    }

    pub fn sizes(&self) -> Sizes {
        Sizes::new(self.text_size, Spacing::of(&self.spacing).unwrap_or(Spacing::Standard))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{at::At, labels::Followed};

    /// On a mail server a label's ID is its name, and the settings have it in
    /// four places.
    #[test]
    fn what_was_chosen_for_a_label_goes_along() {
        let key = "imap:sam@boat.example";
        let at = |id: &str| At::Label(key.into(), id.into()).word();
        let mut s = Settings {
            favorites: vec![label_word(key, "Boat"), label_word("sam@example.org", "Boat"), label_word(key, "Boat/Papers")],
            folded: vec!["more".into(), at("Boat")],
            label: [(label_word(key, "Boat"), false)].into(),
            lists: [(at("Boat"), List::Simple), (at("Winter work"), List::Simple)].into(),
            ..Settings::default()
        };
        let ids = vec![("Boat".into(), Some("Ship".into())), ("Boat/Papers".into(), Some("Ship/Papers".into())), ("Winter work".into(), None)];
        assert!(s.follow(&Followed { account: key.into(), ids }));
        assert_eq!(s.favorites, [label_word(key, "Ship"), label_word("sam@example.org", "Boat"), label_word(key, "Ship/Papers")]);
        assert_eq!(s.folded, ["more".to_owned(), at("Ship")]);
        assert_eq!(s.label, [(label_word(key, "Ship"), false)].into());
        assert_eq!(s.lists.keys().collect::<Vec<_>>(), [&at("Ship")]);
        assert!(!s.follow(&Followed { account: key.into(), ids: vec![("Boat".into(), None)] }));
    }
}
