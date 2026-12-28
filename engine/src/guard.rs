//! What may be written at a provider: a setting of the person's, and what a
//! build was made for. Each provider asks it for the finished request, just
//! before that leaves.

/// Asked before every change.
pub type Modes = Box<dyn Fn() -> Mode + Send + Sync>;

/// What may be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    ReadOnly,
    /// Changes to messages with this one label, by its ID, and mail to the
    /// owner alone. What the owner wrote to themselves may get the label. A
    /// build for a first try with a real account is made with
    /// `MAILROOM_ONLY_LABEL`.
    Only(String),
    /// Snoozing, setting aside and Done, of messages with this one label:
    /// they go in and out of the inbox, are read or not, and get Mailroom's
    /// own two labels, which can be made. Nothing is written and nothing
    /// thrown away. Such a build has `MAILROOM_ONLY_LATER` too.
    Later(String),
    /// A label with this name can be made, and that is all.
    Label(String),
    Everything,
}

impl Mode {
    /// From the setting that turns every change off.
    pub fn read(setting: Option<&str>) -> Mode {
        match (read_only(setting), only_label()) {
            (true, _) => Mode::ReadOnly,
            (false, Some(id)) if only_later() => Mode::Later(id.to_owned()),
            (false, Some(id)) => Mode::Only(id.to_owned()),
            _ => Mode::Everything,
        }
    }
}

/// The one label of a build for a first try.
pub fn only_label() -> Option<&'static str> {
    option_env!("MAILROOM_ONLY_LABEL").filter(|id| !id.is_empty())
}

/// And whether it does nothing with it but what comes back later.
pub fn only_later() -> bool {
    option_env!("MAILROOM_ONLY_LATER").is_some_and(|v| !v.is_empty())
}

/// What the setting means. A build made with `MAILROOM_READ_ONLY=1`
/// begins read-only. One made with `MAILROOM_READ_ONLY=always` stays so,
/// whatever the setting says: that one is for the first look at real mail.
pub fn read_only(setting: Option<&str>) -> bool {
    turned_off(BUILD, setting)
}

const BUILD: &str = match option_env!("MAILROOM_READ_ONLY") {
    Some(v) => v,
    None => "",
};

/// Whether this build can't change anything at a provider.
pub fn stays_read_only() -> bool {
    turned_off(BUILD, Some("no"))
}

fn turned_off(build: &str, setting: Option<&str>) -> bool {
    match (build, setting) {
        ("always", _) => true,
        (_, Some(s)) => s == "yes",
        (build, None) => !build.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_for_a_first_look_stays_read_only() {
        for setting in [None, Some("no"), Some(""), Some("yes")] {
            assert!(turned_off("always", setting), "{setting:?}");
        }
        assert!(turned_off("1", None) && !turned_off("1", Some("no")) && turned_off("", Some("yes")) && !turned_off("", None));
    }
}
