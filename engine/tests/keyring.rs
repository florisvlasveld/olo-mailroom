//! Why a sign-in isn't there. This has a program of its own, as it changes
//! where that one looks.

use mailroom_engine::{
    Fault,
    account::{SECRETS, no_sign_in},
};

#[test]
fn no_keyring_is_no_reason_to_sign_in() {
    let folder = tempfile::tempdir().unwrap();
    let with = |name: &str, value: Option<&std::path::Path>| {
        // SAFETY: nothing else runs in this program yet.
        unsafe {
            match value {
                Some(v) => std::env::set_var(name, v),
                None => std::env::remove_var(name),
            }
        }
    };
    with(SECRETS, Some(folder.path()));
    assert_eq!(no_sign_in(), Fault::SignIn);
    with(SECRETS, Some(&folder.path().join("none")));
    assert_eq!(no_sign_in(), Fault::NoKeyring);
    // (A bus that nobody is on, as far as a keyring goes.)
    with(SECRETS, None);
    with("DBUS_SESSION_BUS_ADDRESS", Some(std::path::Path::new("unix:path=/nonexistent/bus")));
    assert_eq!(no_sign_in(), Fault::NoKeyring);
}
