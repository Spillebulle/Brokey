//! Switching on Linux: autostart files in the user's own folder, and the
//! rule the helper asks of `systemctl enable|disable`.
//!
//! Everything reads under a root path, as the readers do, so it runs and is
//! tested on either OS.

use super::super::desktop::{hidden_override, is_brokey_override, set_hidden};
use super::super::{LinuxRoots, Location, Raw, entry_id, linux_system_own, locked, read_linux};
use super::{StartupWrite, SwitchPayload};
use crate::StartupKind;
use crate::cleanup::view::Hive;
use std::path::{Path, PathBuf};

const SYSTEM_AUTOSTART: &str = "/etc/xdg/autostart";

fn refuse(why: &str) -> String {
    super::refuse(why)
}

/// A file's place under the root.
fn real(roots: &LinuxRoots, logical: &str) -> PathBuf {
    roots.root.join(logical.trim_start_matches('/'))
}

fn home(roots: &LinuxRoots) -> String {
    roots.home.to_string_lossy().replace('\\', "/")
}

fn user_autostart(roots: &LinuxRoots) -> String {
    format!("{}/.config/autostart", home(roots).trim_end_matches('/'))
}

/// The file name of a `.desktop` file directly inside `dir`, and nothing
/// that could lead out of it.
fn name_in<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    let name = path.strip_prefix(dir)?.strip_prefix('/')?;
    (name.ends_with(".desktop") && !name.contains(['/', '\\', '\0']) && !name.starts_with('.'))
        .then_some(name)
}

/// Whether a step may switch this autostart entry: as the user only, a
/// `.desktop` file directly in the user's autostart folder or the system's,
/// on the machine now under this id, and not locked.
pub fn check_linux(p: &SwitchPayload, roots: &LinuxRoots, as_root: bool) -> Result<Raw, String> {
    if as_root {
        return Err(refuse(
            "autostart files are only ever switched as you, in your own folder",
        ));
    }
    if entry_id(p.kind, &p.location) != p.id {
        return Err(refuse("its id does not match where it says it is"));
    }
    let (StartupKind::Autostart | StartupKind::KdeScript, Location::File(path)) =
        (p.kind, &p.location)
    else {
        return Err(refuse(
            "only autostart files are switched by Brokey itself on Linux",
        ));
    };
    let path = path.to_string_lossy().replace('\\', "/");
    if name_in(&path, &user_autostart(roots)).is_none()
        && name_in(&path, SYSTEM_AUTOSTART).is_none()
    {
        return Err(refuse("the file is not in an autostart folder"));
    }
    let raw = read_linux(roots, &mut Vec::new())
        .into_iter()
        .find(|r| entry_id(r.kind, &r.location) == p.id)
        .ok_or_else(|| refuse("it is not on this machine any more"))?;
    if let Some(why) = locked(&raw, linux_system_own(&raw)) {
        return Err(why);
    }
    Ok(raw)
}

/// Check again, then write the user's autostart folder:
/// - the user's own file has `Hidden=true` set, or removed, in place;
/// - a system file is switched off by a copy in the user's folder made with
///   [`hidden_override`], and on again by deleting any copy that still
///   carries Brokey's marker, or by removing `Hidden` from a copy without it.
pub fn apply_linux(
    p: &SwitchPayload,
    roots: &LinuxRoots,
    as_root: bool,
    w: &mut dyn StartupWrite,
) -> Result<Option<String>, String> {
    check_linux(p, roots, as_root)?;
    let Location::File(path) = &p.location else {
        return Err(refuse(
            "only autostart files are switched by Brokey itself on Linux",
        ));
    };
    let path = path.to_string_lossy().replace('\\', "/");
    let user_dir = user_autostart(roots);
    let read = |logical: &str| std::fs::read_to_string(real(roots, logical)).ok();
    if name_in(&path, &user_dir).is_some() {
        let text = read(&path).ok_or_else(|| refuse("the file could not be read"))?;
        w.write_file(&real(roots, &path), Some(&set_hidden(&text, !p.on)))?;
        return Ok(None);
    }
    let name = name_in(&path, SYSTEM_AUTOSTART).unwrap_or_default();
    let copy = format!("{user_dir}/{name}");
    let system = read(&path).ok_or_else(|| refuse("the system's file could not be read"))?;
    let existing = read(&copy);
    let target = real(roots, &copy);
    match (p.on, existing) {
        (false, None) => w.write_file(&target, Some(&hidden_override(&system)))?,
        (false, Some(text)) => w.write_file(&target, Some(&set_hidden(&text, true)))?,
        // A copy that still carries Brokey's marker is deleted even when the
        // system file has changed since it was made, so a stale copy never
        // hides the system's newer file.
        (true, Some(text)) if is_brokey_override(&text) => w.write_file(&target, None)?,
        (true, Some(text)) => w.write_file(&target, Some(&set_hidden(&text, false)))?,
        (true, None) => {
            return Err(
                "The system's own file switches this off, and Brokey does not change the \
                 system's files."
                    .to_string(),
            );
        }
    }
    Ok(None)
}

/// Writes files under a Linux home: whole, through a temporary file beside
/// the target so that a half-written file is never read, or deleted.
pub struct FileWrite;

impl StartupWrite for FileWrite {
    fn set_approved(&mut self, _: Hive, _: &str, _: &str, _: [u8; 12]) -> Result<(), String> {
        Err(super::NOT_SWITCHABLE.to_string())
    }
    fn set_task(&mut self, _: &str, _: bool) -> Result<(), String> {
        Err(super::NOT_SWITCHABLE.to_string())
    }
    fn set_service(&mut self, _: &str, _: bool) -> Result<(), String> {
        Err(super::NOT_SWITCHABLE.to_string())
    }
    fn set_store_task(&mut self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Err(super::NOT_SWITCHABLE.to_string())
    }
    fn write_file(&mut self, path: &Path, text: Option<&str>) -> Result<(), String> {
        let failed = |e: std::io::Error| {
            format!(
                "Brokey could not write {}: {e}. Check that the folder is yours and try again.",
                path.display()
            )
        };
        let Some(text) = text else {
            return match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(failed(e)),
                _ => Ok(()),
            };
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(failed)?;
        }
        let mut temporary = path.as_os_str().to_owned();
        temporary.push(".brokey-new");
        let temporary = PathBuf::from(temporary);
        std::fs::write(&temporary, text).map_err(failed)?;
        std::fs::rename(&temporary, path).map_err(|e| {
            let _ = std::fs::remove_file(&temporary);
            failed(e)
        })
    }
}

// ---------------------------------------------------------------------------
// System units

/// A unit name as `systemctl` is given it here: letters, digits and
/// `@._:-`, ending in `.service` or `.timer`, and never an option or a path.
pub fn is_unit_name(unit: &str) -> bool {
    let stem = unit
        .strip_suffix(".service")
        .or_else(|| unit.strip_suffix(".timer"));
    stem.is_some_and(|s| !s.is_empty())
        && unit.len() <= 256
        && !unit.starts_with(['-', '.'])
        && unit
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "@._:-".contains(c))
}

/// Whether the helper may `systemctl enable` or `disable` this system unit:
/// a plain unit name, listed by the reader as a system unit or timer, and not
/// locked by the same rule the page was drawn with. That rule refuses the
/// deny-list whoever installed it, the system's own, and any unit whose
/// package was not installed explicitly or has no known owner. `explicit`
/// answers for the unit's file, as the package manager records it.
pub fn unit_may_switch(
    unit: &str,
    roots: &LinuxRoots,
    explicit: &dyn Fn(&Path) -> Option<bool>,
) -> Result<(), String> {
    if !is_unit_name(unit) {
        return Err(format!(
            "{unit} is not a unit name. Brokey switches a unit by its name and never by a path."
        ));
    }
    let mut raws: Vec<Raw> = read_linux(roots, &mut Vec::new())
        .into_iter()
        .filter(|r| {
            matches!(r.kind, StartupKind::SystemUnit | StartupKind::Timer)
                && matches!(&r.location, Location::Unit { name, user: false } if name == unit)
        })
        .collect();
    fill_explicit(&mut raws, explicit);
    let Some(raw) = raws.first() else {
        return Err(format!(
            "{unit} is not a system unit that starts with the machine, so Brokey does not switch \
             it."
        ));
    };
    match locked(raw, linux_system_own(raw)) {
        Some(why) => Err(format!("{unit}: {why}")),
        None => Ok(()),
    }
}

/// Fill in, for every system unit and timer, whether the package that owns
/// its file was installed explicitly.
pub fn fill_explicit(raws: &mut [Raw], explicit: &dyn Fn(&Path) -> Option<bool>) {
    for raw in raws {
        if !matches!(raw.kind, StartupKind::SystemUnit | StartupKind::Timer) {
            continue;
        }
        if let Some(facts) = raw.linux.as_mut() {
            facts.explicit = facts.owning_file.as_deref().and_then(explicit);
        }
    }
}

/// The two spellings of a file under a merged `/usr`: `/lib/x` and
/// `/usr/lib/x` are the same file, and a package list may use either.
#[cfg(unix)]
fn spellings(path: &str) -> Vec<PathBuf> {
    let path = path.trim_start_matches('/');
    let mut out = vec![PathBuf::from(format!("/{path}"))];
    if let Some(rest) = path.strip_prefix("usr/lib/") {
        out.push(PathBuf::from(format!("/lib/{rest}")));
    } else if let Some(rest) = path.strip_prefix("lib/") {
        out.push(PathBuf::from(format!("/usr/lib/{rest}")));
    }
    out
}

/// Whether the package that owns `file` (a logical path) was installed
/// explicitly, as pacman or dpkg and apt record it under `root`. `None` when
/// no package owns it or the database could not be read.
///
/// The helper asks this without building a [`crate::Store`], so it reads
/// the databases directly, through the same parsers the pacman and apt
/// sources answer `owners_of` and `installed_explicitly` with.
#[cfg(unix)]
pub fn explicit_under(root: &Path, file: &Path) -> Option<bool> {
    use crate::sources::linux::{alpmdb, apt};
    let paths = spellings(&file.to_string_lossy());
    let local = root.join("var/lib/pacman/local");
    if let Some((_, name)) = alpmdb::owners(&local, &paths).into_iter().next() {
        return alpmdb::installed_explicitly(&local, &name);
    }
    let (_, name) = apt::list_owners(&root.join("var/lib/dpkg/info"), &paths)
        .into_iter()
        .next()?;
    match std::fs::read_to_string(root.join("var/lib/apt/extended_states")) {
        Ok(text) => Some(!apt::auto_installed(&text, &name)),
        // No file at all: apt has marked nothing as automatic.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(true),
        Err(_) => None,
    }
}

// ---------------------------------------------------------------------------
// The record of what Brokey switched off

/// Note in the record at `path` that `id` was switched off, or remove it
/// when it was switched on. One id per line; the file is made when needed.
pub fn record_switch(path: &Path, id: &str, on: bool) -> std::io::Result<()> {
    if id.contains(['\n', '\r']) || id.trim().is_empty() {
        return Ok(());
    }
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let mut ids: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim().is_empty() && *l != id)
        .collect();
    if !on {
        ids.push(id);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut out = ids.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    std::fs::write(path, out)
}
