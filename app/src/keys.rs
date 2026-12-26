//! The keys that begin a new mail whatever app is in front. The desktop has
//! them, through its GlobalShortcuts portal: it asks the person the first
//! time, and says when they were pressed. The service holds them, so they
//! also work with no window open. (Taken over from Datebook.)

use std::{collections::HashMap, time::Duration};

use zbus::{
    blocking::{Connection, MessageIterator, connection::Builder, fdo::DBusProxy},
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

use crate::{APP_ID, words::w};

/// The keys to choose from: as the portal reads them, and as Olo writes
/// them.
pub const CHOICES: [(&str, &str); 4] = [("ALT+LOGO+m", "⌥⌘M"), ("CTRL+ALT+m", "⌃⌥M"), ("CTRL+ALT+c", "⌃⌥C"), ("CTRL+SHIFT+LOGO+m", "⌃⇧⌘M")];

/// What came of asking for them, kept beside the copies: the keys, a space
/// and one of these.
pub const STATE: &str = "new-key";
pub const YES: &str = "yes";
/// The person said no to the desktop's question. It isn't asked again
/// until they choose keys again.
pub const NO: &str = "no";
/// Another app or the desktop has them.
pub const TAKEN: &str = "taken";

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";

/// The keys that are held now. Dropped, they are free again.
pub struct Keys {
    keys: String,
    bus: Option<Connection>,
}

impl Drop for Keys {
    fn drop(&mut self) {
        // (Its thread ends with it.)
        if let Some(c) = self.bus.take() {
            _ = c.close();
        }
    }
}

/// Holds other keys than before, or none. `said` hears what the desktop
/// answered, `pressed` when they were pressed.
pub fn hold(now: &mut Option<Keys>, keys: &str, said: impl Fn(&str, &'static str) + Send + 'static, pressed: impl Fn() + Send + 'static) {
    if now.as_ref().map_or("", |k| &k.keys) == keys {
        return;
    }
    *now = None;
    if keys.is_empty() {
        return;
    }
    let bus = match Builder::session().and_then(|b| b.build()) {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("no keys for New Mail: {e}");
            return;
        }
    };
    let (mine, wanted) = (bus.clone(), keys.to_owned());
    let started = std::thread::Builder::new().name("mailroom-keys".into()).spawn(move || {
        if let Err(e) = listen(&mine, &wanted, &said, &pressed) {
            tracing::info!("the keys for New Mail: {e}");
        }
    });
    if started.is_ok() {
        *now = Some(Keys { keys: keys.to_owned(), bus: Some(bus) });
    }
}

type Told = HashMap<String, OwnedValue>;

/// Asks for the keys, and hears of them until the connection closes.
fn listen(bus: &Connection, keys: &str, said: &dyn Fn(&str, &'static str), pressed: &dyn Fn()) -> zbus::Result<()> {
    let mut all = MessageIterator::from(bus);
    let desk = DBusProxy::new(bus)?;
    for rule in [
        format!("type='signal',sender='{PORTAL}',interface='org.freedesktop.portal.Request',member='Response'"),
        format!("type='signal',sender='{PORTAL}',interface='{SHORTCUTS}',member='Activated'"),
        format!("type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',arg0='{PORTAL}'"),
    ] {
        desk.add_match_rule(rule.as_str().try_into()?)?;
    }
    let mut session = ask(bus, &mut all, keys, said)?;
    // (`ask` reads on from the same messages.)
    #[allow(clippy::while_let_on_iterator)]
    while let Some(m) = all.next() {
        let m = m?;
        let h = m.header();
        match h.member().map(|n| n.as_str()) {
            Some("Activated") => {
                let (of, _, _, _): (OwnedObjectPath, String, u64, Told) = m.body().deserialize()?;
                if session.as_ref() == Some(&of) {
                    pressed();
                }
            }
            // (The portal went with its sessions, and came back.)
            Some("NameOwnerChanged") => {
                let (_, _, new): (String, String, String) = m.body().deserialize()?;
                session = if new.is_empty() { None } else { ask(bus, &mut all, keys, said)? };
            }
            _ => {}
        }
    }
    Ok(())
}

/// The session that has the keys. None: they weren't given.
fn ask(bus: &Connection, all: &mut MessageIterator, keys: &str, said: &dyn Fn(&str, &'static str)) -> zbus::Result<Option<OwnedObjectPath>> {
    // (Without this the portal goes by how the program was started. Not
    // every portal knows it.)
    let none: HashMap<&str, Value> = HashMap::new();
    if let Err(e) = bus.call_method(Some(PORTAL), PATH, Some("org.freedesktop.host.portal.Registry"), "Register", &(APP_ID, none)) {
        tracing::debug!("the portal's registry: {e}");
    }
    let options = HashMap::from([("handle_token", Value::from("mailroom_session")), ("session_handle_token", Value::from("mailroom"))]);
    let (no, told) = request(bus, all, "mailroom_session", || bus.call_method(Some(PORTAL), PATH, Some(SHORTCUTS), "CreateSession", &(options,)))?;
    let session = told.get("session_handle").and_then(|v| String::try_from(v.try_clone().ok()?).ok()).filter(|_| no == 0);
    let Some(session) = session.and_then(|s| OwnedObjectPath::try_from(s).ok()) else { return Ok(None) };
    let of = HashMap::from([("description", Value::from(w("New Mail").to_string())), ("preferred_trigger", Value::from(keys))]);
    let options = HashMap::from([("handle_token", Value::from("mailroom_keys"))]);
    let (no, told) = request(bus, all, "mailroom_keys", || bus.call_method(Some(PORTAL), PATH, Some(SHORTCUTS), "BindShortcuts", &(&session, vec![("new-mail", of)], "", options)))?;
    match no {
        0 => {
            let bound: Vec<(String, Told)> = told.get("shortcuts").and_then(|v| v.try_clone().ok()?.try_into().ok()).unwrap_or_default();
            let has = bound.iter().any(|(_, t)| t.get("trigger_description").and_then(|v| <&str>::try_from(v).ok()).is_some_and(|t| !t.is_empty()));
            said(keys, if has { YES } else { TAKEN });
            Ok(Some(session))
        }
        1 => {
            said(keys, NO);
            Ok(None)
        }
        _ => Ok(None),
    }
}

/// Calls the portal and waits for its answer, which comes as a signal: a
/// question to the person can take as long as it takes.
fn request(bus: &Connection, all: &mut MessageIterator, token: &str, call: impl FnOnce() -> zbus::Result<zbus::Message>) -> zbus::Result<(u32, Told)> {
    let me = bus.unique_name().map(|n| n.trim_start_matches(':').replace('.', "_")).unwrap_or_default();
    let handle: OwnedObjectPath = call()?.body().deserialize()?;
    let expected = format!("{PATH}/request/{me}/{token}");
    for m in all.by_ref() {
        let m = m?;
        let h = m.header();
        let on = h.path().map(|p| p.as_str());
        if h.member().is_some_and(|n| n == "Response") && (on == Some(handle.as_str()) || on == Some(expected.as_str())) {
            return m.body().deserialize();
        }
        if h.member().is_some_and(|n| n == "NameOwnerChanged") {
            break;
        }
    }
    // (The portal went while it was asking: it is asked again when it is
    // back.)
    std::thread::sleep(Duration::from_millis(200));
    Ok((2, Told::new()))
}
