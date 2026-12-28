//! The labels of an account. JMAP calls them mailboxes: a mail can be in
//! several, and is always in one.

use mailroom_engine::model::{OURS, Place, Role, Shown};
use serde_json::Value;

use crate::{list, text};

/// How deep they may stand in each other.
const DEEPEST: usize = 20;

/// What the server says that one is for.
fn role(said: &str) -> Option<Role> {
    Some(match said {
        "" => return None,
        "inbox" => Role::Inbox,
        "drafts" => Role::Drafts,
        "sent" => Role::Sent,
        "archive" => Role::Archive,
        "junk" => Role::Spam,
        "trash" => Role::Trash,
        // (Fastmail's own, such as what it sends later.)
        _ => Role::Other,
    })
}

/// All of them, each below the one it is in, in the person's own order.
pub fn read(said: &Value) -> Vec<Place> {
    let mut all: Vec<&Value> = list(said, "list").collect();
    all.sort_by_cached_key(|m| (m["sortOrder"].as_u64().unwrap_or(0), text(m, "name").to_lowercase()));
    let mut out = Vec::new();
    below(&all, None, "", 0, &mut out);
    // One without an archive that says so may have one by that name.
    if !out.iter().any(|p| p.role == Role::Archive)
        && let Some(p) = out.iter_mut().find(|p| p.role == Role::Own && p.name.eq_ignore_ascii_case("archive"))
    {
        p.role = Role::Archive;
    }
    let order = |r: Role| [Role::Inbox, Role::Drafts, Role::Sent, Role::Archive, Role::Spam, Role::Trash].iter().position(|o| *o == r).unwrap_or(9);
    out.sort_by_key(|p| order(p.role));
    out
}

fn below(all: &[&Value], above: Option<&str>, path: &str, depth: usize, out: &mut Vec<Place>) {
    if depth > DEEPEST {
        return;
    }
    for m in all.iter().filter(|m| m["parentId"].as_str() == above) {
        let (id, name) = (text(m, "id"), format!("{path}{}", text(m, "name")));
        let own = || OURS.iter().find(|o| o.1 == name).map_or(Role::Own, |o| o.0);
        out.push(Place { id: id.into(), role: role(text(m, "role")).unwrap_or_else(own), name: name.clone(), alone: false, shown: Shown::Always, unlisted: false, colour: None });
        below(all, Some(id), &format!("{name}/"), depth + 1, out);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn each_below_its_own() {
        let one = |id: &str, name: &str, above: Option<&str>, role: Option<&str>, order: u32| json!({ "id": id, "name": name, "parentId": above, "role": role, "sortOrder": order });
        let all = |v: Vec<Value>| read(&json!({ "list": v })).into_iter().map(|p| (p.name, p.role)).collect::<Vec<_>>();
        let said = all(vec![
            one("a", "Trash", None, Some("trash"), 7),
            one("b", "Museum", Some("c"), None, 1),
            one("c", "Clients", None, None, 10),
            one("d", "Boats", None, None, 10),
            one("e", "Inbox", None, Some("inbox"), 1),
            one("f", "Set Aside", Some("g"), None, 1),
            one("g", "Mailroom", None, None, 11),
            one("h", "Scheduled", None, Some("scheduled"), 2),
            one("i", "archive", None, None, 12),
        ]);
        let name = |n: &str, r| (n.to_owned(), r);
        assert_eq!(
            said,
            [
                name("Inbox", Role::Inbox),
                name("archive", Role::Archive),
                name("Trash", Role::Trash),
                name("Scheduled", Role::Other),
                name("Boats", Role::Own),
                name("Clients", Role::Own),
                name("Clients/Museum", Role::Own),
                name("Mailroom", Role::Own),
                name("Mailroom/Set Aside", Role::Aside),
            ]
        );
        // (Two that are in each other are in nothing.)
        assert_eq!(all(vec![one("a", "A", Some("b"), None, 0), one("b", "B", Some("a"), None, 0)]), []);
    }
}
