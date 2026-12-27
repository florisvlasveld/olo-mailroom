//! What the engine takes from the system, and this computer doesn't have: said
//! by the installer, and before an update takes the place of this Mailroom.

use std::{
    fmt,
    path::Path,
    process::{Command, ExitCode, Stdio},
};

/// How the name of a library or a program begins, its package in Fedora, and
/// Arch's.
const PACKAGES: &[(&str, &str, &str)] = &[
    ("bwrap", "bubblewrap", "bubblewrap"),
    ("xdg-dbus-proxy", "xdg-dbus-proxy", "xdg-dbus-proxy"),
    ("libatk", "at-spi2-atk", "at-spi2-core"),
    ("libatspi", "at-spi2-atk", "at-spi2-core"),
    ("libatomic", "libatomic", "libatomic"),
    ("libavif", "libavif", "libavif"),
    ("libepoxy", "libepoxy", "libepoxy"),
    ("libgcrypt", "libgcrypt", "libgcrypt"),
    ("libharfbuzz", "harfbuzz", "harfbuzz"),
    ("libhyphen", "hyphen", "hyphen"),
    ("liblcms2", "lcms2", "lcms2"),
    ("libseccomp", "libseccomp", "libseccomp"),
    ("libsoup", "libsoup3", "libsoup3"),
    ("libsqlite3", "sqlite-libs", "sqlite"),
    ("libtasn1", "libtasn1", "libtasn1"),
    ("libwebp", "libwebp", "libwebp"),
    ("libsharpyuv", "libwebp", "libwebp"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lacks {
    pub what: Vec<String>,
    /// What installs it. None: only the person knows which package has it.
    pub command: Option<String>,
}

/// As the installer says it.
impl fmt::Display for Lacks {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "To show mail as it was made, Mailroom needs something that isn't on this computer: {}", self.what.join(" "))?;
        self.command.as_ref().map_or(Ok(()), |c| write!(f, "\nInstall it with: {c}"))
    }
}

/// `engine` is the folder lib/mailroom of an installed or an unpacked one.
pub fn of(engine: &Path) -> Option<Lacks> {
    let mut what: Vec<String> = ["bwrap", "xdg-dbus-proxy"].into_iter().filter(|p| olo_xdg::find_program(p).is_none()).map(str::to_owned).collect();
    // (What ldd does: the loader says what it finds, and the program doesn't run.)
    let said = Command::new(engine.join("libexec/mailroom-page")).env("LD_TRACE_LOADED_OBJECTS", "1").env("LD_LIBRARY_PATH", engine.join("lib")).stdin(Stdio::null()).stderr(Stdio::null()).output();
    what.extend(said.map(|s| missing(&String::from_utf8_lossy(&s.stdout))).unwrap_or_default());
    if cfg!(debug_assertions) {
        what.extend(std::env::var("MAILROOM_LACKS").ok().filter(|l| !l.is_empty()));
    }
    lacks(what, olo_xdg::find_program("pacman").is_some())
}

fn missing(said: &str) -> Vec<String> {
    said.lines().filter_map(|l| l.trim().split_once(" => not found").map(|x| x.0.to_owned())).collect()
}

fn lacks(mut what: Vec<String>, arch: bool) -> Option<Lacks> {
    what.sort();
    what.dedup();
    if what.is_empty() {
        return None;
    }
    let mut packages: Vec<String> = what
        .iter()
        .filter_map(|l| match PACKAGES.iter().find(|p| l.starts_with(p.0)) {
            Some(p) => Some(if arch { p.2 } else { p.1 }.to_owned()),
            // (dnf finds a package by a library in it. pacman doesn't.)
            None => (!arch).then(|| format!("'{l}()(64bit)'")),
        })
        .collect();
    packages.sort();
    packages.dedup();
    let with = if arch { "sudo pacman -S --needed" } else { "sudo dnf install" };
    Some(Lacks { what, command: (!packages.is_empty()).then(|| format!("{with} {}", packages.join(" "))) })
}

/// `mailroom --lacks`, for the installer: nothing when nothing is.
pub fn command() -> ExitCode {
    if let Some(l) = crate::room::engine().ok().and_then(|f| of(&f)) {
        println!("{l}");
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_missing_has_a_command() {
        let said = "\tlinux-vdso.so.1 (0x0000ffff)\n\tlibavif.so.16 => not found\n\tlibc.so.6 => /lib64/libc.so.6 (0x0000ffff)\n\tlibwebp.so.7 => not found\n\tlibsharpyuv.so.0 => not found\n\tlibnew.so.1 => not found\n\tlibavif.so.16 => not found\n";
        let what = missing(said);
        assert_eq!(what.len(), 5);
        let fedora = lacks(what.clone(), false).unwrap();
        assert_eq!(fedora.what, ["libavif.so.16", "libnew.so.1", "libsharpyuv.so.0", "libwebp.so.7"]);
        assert_eq!(fedora.command.as_deref(), Some("sudo dnf install 'libnew.so.1()(64bit)' libavif libwebp"));
        assert_eq!(lacks(what, true).unwrap().command.as_deref(), Some("sudo pacman -S --needed libavif libwebp"));
        // Nothing that Arch's user could be told to type.
        assert_eq!(lacks(vec!["libnew.so.1".into()], true).unwrap().command, None);
        assert_eq!(lacks(Vec::new(), false), None);
    }
}
