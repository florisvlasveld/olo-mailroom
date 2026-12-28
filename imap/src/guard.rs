//! The last look at a command, just before it leaves. What isn't known here
//! doesn't go, whoever asked for it: this list is short on purpose. With
//! changes off a folder is only ever opened to be read, so the server itself
//! refuses the rest.

use std::collections::BTreeSet;

use mailroom_engine::{
    compose::recipients,
    guard::Mode,
    mail::Head,
    model::{OURS, Role},
    provider::Fault,
};

/// What the connection has open, which most changes are about.
#[derive(Debug, Clone, Copy)]
pub struct At<'a> {
    pub folder: &'a str,
    /// What a level of folders is written with.
    pub between: &'a str,
}

/// The folder that the last look of this connection, just now, found to have
/// no mail in it.
pub type Bare<'a> = Option<&'a str>;

const OFF: Fault = Fault::Guarded("changes are off");
const UNKNOWN: Fault = Fault::Guarded("Mailroom doesn’t send such a command");
const OTHERS: Fault = Fault::Guarded("this build changes only mail in one folder");

/// Mail is written with no trial: that is for accounts at Google and Fastmail.
pub fn may_write(mode: &Mode) -> Result<(), Fault> {
    match mode {
        Mode::Everything => Ok(()),
        Mode::ReadOnly => Err(OFF),
        Mode::Only(_) | Mode::Later(_) | Mode::Label(_) => Err(Fault::Guarded("this build writes no mail")),
    }
}

/// The last look at a mail before it goes out: `to` are all who get it.
pub fn leaves(mode: &Mode, raw: &[u8], to: &BTreeSet<String>) -> Result<(), Fault> {
    may_write(mode)?;
    let head = Head::read(raw);
    if !head.bcc.is_empty() {
        return Err(Fault::Guarded("it would say who gets it in secret"));
    }
    let named = recipients(raw);
    if to.is_empty() || !named.is_subset(to) { Err(Fault::Guarded("it would go to others than the draft names")) } else { Ok(()) }
}

/// `line`: the command without its tag, with a text that was counted left
/// out. `folder`: the folder that it names, if it does.
pub fn check(mode: &Mode, line: &str, folder: Option<&str>, at: Option<At>, bare: Bare) -> Result<(), Fault> {
    let upper = line.to_ascii_uppercase();
    let mut words = upper.split(' ');
    let first = words.next().unwrap_or("");
    let verb = if first == "UID" { format!("UID {}", words.next().unwrap_or("")) } else { first.to_owned() };
    match verb.as_str() {
        "CAPABILITY" | "NOOP" | "LOGOUT" | "ID" | "ENABLE" | "NAMESPACE" | "LIST" | "STATUS" | "EXAMINE" | "UID SEARCH" | "LOGIN" | "AUTHENTICATE" => return Ok(()),
        // (Without PEEK a server marks what it gives as read.)
        "UID FETCH" => {
            let plain = upper.replace("BODY.PEEK[", "");
            return if plain.contains("BODY[") || plain.contains("BINARY[") || plain.contains("RFC822.TEXT") || plain.split(['(', ')', ' ']).any(|w| w == "RFC822") { Err(UNKNOWN) } else { Ok(()) };
        }
        "SELECT" | "UID STORE" | "UID MOVE" | "UID COPY" | "UID EXPUNGE" | "CREATE" | "SUBSCRIBE" => {}
        // (Another name for the inbox means that all its mail moves.)
        "RENAME" | "UNSUBSCRIBE" => {
            return match (mode, folder) {
                (Mode::ReadOnly, _) => Err(OFF),
                (Mode::Everything, Some(f)) if !f.eq_ignore_ascii_case("INBOX") => Ok(()),
                _ => Err(OTHERS),
            };
        }
        // (A folder takes its mail along. So only one goes that was seen to
        // have none.)
        "DELETE" => {
            return match (mode, folder) {
                (Mode::ReadOnly, _) => Err(OFF),
                (Mode::Everything, Some(f)) if bare == Some(f) && !f.eq_ignore_ascii_case("INBOX") => Ok(()),
                (Mode::Everything, Some(_)) => Err(Fault::Guarded("there may be mail in this folder")),
                _ => Err(OTHERS),
            };
        }
        // (What we put there is a draft, and nothing else.)
        "APPEND" => return if folder.is_some() && upper.contains(" (\\DRAFT \\SEEN) ") && upper.ends_with(" {}") { may_write(mode) } else { Err(UNKNOWN) },
        _ => return Err(UNKNOWN),
    }
    if *mode == Mode::ReadOnly {
        return Err(OFF);
    }
    // (All of a mail but its marks is as it came.)
    if verb == "UID STORE" {
        let marks = upper.split_once('(').and_then(|m| m.1.strip_suffix(')'));
        let known = marks.is_some_and(|m| !m.is_empty() && m.split(' ').all(|f| matches!(f, "\\SEEN" | "\\FLAGGED" | "\\DELETED")));
        let way = upper.split(' ').nth(3).unwrap_or("");
        // (A mail that went is no draft any more.)
        if marks == Some("\\DRAFT") && way == "-FLAGS.SILENT" {
            return if at.is_some() { may_write(mode) } else { Err(OTHERS) };
        }
        if !known || !matches!(way, "+FLAGS.SILENT" | "-FLAGS.SILENT") {
            return Err(UNKNOWN);
        }
    }
    let within = |name: &str, folder: &str| name == folder || at.is_some_and(|a| !a.between.is_empty() && name.starts_with(&format!("{folder}{}", a.between)));
    let ours = |name: &str| {
        let between = at.map_or("/", |a| a.between);
        OURS.iter().any(|(r, n)| matches!(r, Role::Aside | Role::Snoozed) && name.ends_with(&n.replace('/', between))) || name.rsplit(between).next() == Some("Mailroom")
    };
    let may = |name: &str| match mode {
        Mode::Everything => true,
        Mode::ReadOnly => false,
        Mode::Only(f) => within(name, f),
        Mode::Later(f) => within(name, f) || ours(name),
        Mode::Label(_) => false,
    };
    let yes = match verb.as_str() {
        "SELECT" => folder.is_some_and(may),
        "CREATE" | "SUBSCRIBE" => folder.is_some_and(|f| matches!(mode, Mode::Label(l) if l == f) || matches!(mode, Mode::Everything) || matches!(mode, Mode::Later(_)) && ours(f)),
        "UID MOVE" | "UID COPY" => folder.is_some_and(may) && at.is_some_and(|a| may(a.folder)),
        _ => at.is_some_and(|a| may(a.folder)),
    };
    if yes { Ok(()) } else { Err(OTHERS) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_may_leave() {
        let all = [Mode::ReadOnly, Mode::Only("Trial".into()), Mode::Later("Trial".into()), Mode::Label("Trial".into()), Mode::Everything];
        let at = |f| Some(At { folder: f, between: "/" });
        let who = |line: &str, folder, open| all.iter().map(|m| if check(m, line, folder, open, None).is_ok() { 'y' } else { '-' }).collect::<String>();
        // Reading is always allowed, and never leaves a mark.
        for line in [
            "NOOP",
            "LIST \"\" \"*\"",
            "EXAMINE \"INBOX\"",
            "UID FETCH 1:* (UID FLAGS RFC822.SIZE BODY.PEEK[HEADER.FIELDS (DATE)])",
            "UID SEARCH ALL",
            "uid fetch 1 (BODY.PEEK[])",
            "UID FETCH 1 (BODYSTRUCTURE)",
        ] {
            assert_eq!(who(line, None, None), "yyyyy", "{line}");
        }
        for line in ["UID FETCH 1 (BODY[])", "UID FETCH 1 RFC822", "UID FETCH 1 (UID RFC822)", "UID FETCH 1 (RFC822.TEXT)", "UID FETCH 1 (BODY.PEEK[] BODY[1])", "UID FETCH 1 (BINARY[1])"] {
            assert_eq!(who(line, None, at("INBOX")), "-----", "{line}");
        }
        // What isn't on the list goes with no mode.
        for line in [
            "EXPUNGE",
            "CLOSE",
            "DELETE \"x\"",
            "STORE 1 +FLAGS.SILENT (\\Seen)",
            "APPEND \"x\"",
            "APPEND \"x\" {}",
            "APPEND \"x\" (\\Seen) \"14-Jan-2026 14:05:00 +0000\" {}",
            "UID STORE 1 +FLAGS.SILENT (\\Draft)",
            "UID STORE 1 -FLAGS.SILENT (\\Draft \\Seen)",
            "UNSELECT",
            "SETACL x",
            "UID",
            "",
            "UID STORE 1 FLAGS.SILENT (\\Seen)",
            "UID STORE 1 +FLAGS.SILENT (\\Answered)",
            "UID STORE 1 +FLAGS.SILENT ()",
            "UID STORE 1 +FLAGS.SILENT \\Seen",
            "UID STORE 1 +FLAGS (\\Seen)",
        ] {
            assert_eq!(who(line, Some("Trial"), at("Trial")), "-----", "{line}");
        }
        // Mail is written with no trial.
        assert_eq!(who("APPEND \"Drafts\" (\\Draft \\Seen) \"14-Jan-2026 14:05:00 +0000\" {}", Some("Drafts"), None), "----y");
        assert_eq!(who("UID STORE 1 -FLAGS.SILENT (\\Draft)", None, at("Drafts")), "----y");
        // A trial stays with its folder.
        let mark = "UID STORE 1 +FLAGS.SILENT (\\Seen \\Flagged)";
        assert_eq!(
            (who(mark, None, at("Trial")), who(mark, None, at("Trial/a")), who(mark, None, at("Trials")), who(mark, None, at("INBOX")), who(mark, None, None)),
            ("-yy-y".into(), "-yy-y".into(), "----y".into(), "----y".into(), "-----".into())
        );
        assert_eq!((who("SELECT \"\"", Some("Trial"), None), who("SELECT \"\"", Some("INBOX"), None)), ("-yy-y".into(), "----y".into()));
        let go = |from, to| who("UID MOVE 1 \"\"", Some(to), at(from));
        assert_eq!(
            (go("Trial", "Trial/a"), go("Trial", "Mailroom/Snoozed"), go("Mailroom/Snoozed", "Trial"), go("Trial", "INBOX"), go("INBOX", "Trial")),
            ("-yy-y".into(), "--y-y".into(), "--y-y".into(), "----y".into(), "----y".into())
        );
        // Another name, and a folder that goes: seen to have no mail in it a
        // moment ago, and never the inbox.
        let name = |f| who("RENAME \"\" \"\"", Some(f), None);
        assert_eq!((name("Trial"), name("x"), name("INBOX"), name("Inbox"), who("RENAME \"\" \"\"", None, None)), ("----y".into(), "----y".into(), "-----".into(), "-----".into(), "-----".into()));
        assert_eq!((who("UNSUBSCRIBE \"\"", Some("x"), None), who("UNSUBSCRIBE \"\"", Some("INBOX"), None)), ("----y".into(), "-----".into()));
        let drop = |f, bare| all.iter().map(|m| if check(m, "DELETE \"\"", f, None, bare).is_ok() { 'y' } else { '-' }).collect::<String>();
        assert_eq!((drop(Some("x"), Some("x")), drop(Some("x"), Some("y")), drop(Some("x"), None)), ("----y".into(), "-----".into(), "-----".into()));
        assert_eq!((drop(Some("INBOX"), Some("INBOX")), drop(Some("inbox"), Some("inbox")), drop(None, None)), ("-----".into(), "-----".into(), "-----".into()));
        let make = |f| who("CREATE \"\"", Some(f), None);
        assert_eq!((make("Trial"), make("Mailroom/Snoozed"), make("Mailroom/Muted"), make("x")), ("---yy".into(), "--y-y".into(), "----y".into(), "----y".into()));
    }

    #[test]
    fn what_goes_out() {
        let to = |all: &[&str]| all.iter().map(|a| (*a).to_owned()).collect::<BTreeSet<_>>();
        let mail = |more: &str| format!("From: sam@boat.example\r\nTo: eva@boat.example\r\n{more}Subject: Hm\r\n\r\nHello.\r\n").into_bytes();
        let all = [Mode::ReadOnly, Mode::Only("Trial".into()), Mode::Later("Trial".into()), Mode::Label("Trial".into()), Mode::Everything];
        let who = |raw: &[u8], to: &BTreeSet<String>| all.iter().map(|m| if leaves(m, raw, to).is_ok() { 'y' } else { '-' }).collect::<String>();
        assert_eq!(who(&mail(""), &to(&["eva@boat.example"])), "----y");
        assert_eq!(who(&mail(""), &to(&["eva@boat.example", "in@secret.example"])), "----y");
        // Someone in secret is named, somebody gets nothing, or nobody does.
        assert_eq!(who(&mail("Bcc: in@secret.example\r\n"), &to(&["eva@boat.example", "in@secret.example"])), "-----");
        assert_eq!((who(&mail("Cc: pim@boat.example\r\n"), &to(&["eva@boat.example"])), who(&mail(""), &to(&[]))), ("-----".into(), "-----".into()));
    }
}
