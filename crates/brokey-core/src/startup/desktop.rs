//! `.desktop` files: reading them, the XDG autostart folders, and the text
//! Brokey writes to switch a system entry off.
//!
//! `Exec=` is read to show the command and to find the owner. Nothing here
//! starts anything.

use super::linux::{Fs, j, set_program};
use super::{LinuxFacts, Location, Raw};
use crate::{Scope, StartupFact, StartupKind, StartupWhen};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// The system folder every user shares. `$XDG_CONFIG_DIRS` is not consulted:
/// `/etc/xdg` is the one every distribution this reads uses.
pub(super) const SYSTEM_AUTOSTART: &str = "/etc/xdg/autostart";

/// The marker Brokey puts in a copy it wrote only to switch a system entry
/// off, so that switching it on can tell the copy from one the user made.
const OVERRIDE_KEY: &str = "X-Brokey-Override";

/// Every `(section, key, value)` of an ini-style file, in order. Keys repeat
/// (`ExecStart`), and a localised key (`Name[de]`) is a different key.
pub(super) fn parse_ini(text: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let mut section = String::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.to_string();
        } else if let Some((key, value)) = line.split_once('=') {
            out.push((
                section.clone(),
                key.trim().to_string(),
                value.trim().to_string(),
            ));
        }
    }
    out
}

/// The `[Desktop Entry]` group of a file.
pub(super) struct Desktop {
    keys: Vec<(String, String)>,
}

impl Desktop {
    pub(super) fn parse(text: &str) -> Desktop {
        Desktop {
            keys: parse_ini(text)
                .into_iter()
                .filter(|(section, _, _)| section == "Desktop Entry")
                .map(|(_, key, value)| (key, value))
                .collect(),
        }
    }

    pub(super) fn get(&self, key: &str) -> Option<&str> {
        self.keys
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    fn flag(&self, key: &str) -> Option<bool> {
        self.get(key).map(|v| v.eq_ignore_ascii_case("true"))
    }

    fn list(&self, key: &str) -> Vec<&str> {
        self.get(key)
            .map(|v| v.split(';').filter(|s| !s.is_empty()).collect())
            .unwrap_or_default()
    }

    /// Whether `OnlyShowIn` and `NotShowIn` let this entry start under the
    /// given desktops (`$XDG_CURRENT_DESKTOP`, split on colons).
    pub(super) fn shows_in(&self, desktops: &[String]) -> bool {
        let named = |list: &[&str]| {
            list.iter()
                .any(|name| desktops.iter().any(|d| d.eq_ignore_ascii_case(name)))
        };
        let only = self.list("OnlyShowIn");
        if !only.is_empty() && !named(&only) {
            return false;
        }
        !named(&self.list("NotShowIn"))
    }

    /// `Hidden=true` and `X-GNOME-Autostart-enabled=false` both mean off.
    pub(super) fn is_on(&self) -> bool {
        self.flag("Hidden") != Some(true) && self.flag("X-GNOME-Autostart-enabled") != Some(false)
    }

    /// An entry that marks itself as part of the desktop.
    fn is_component(&self) -> bool {
        self.get("X-GNOME-AutoRestart").is_some()
            || self.get("X-KDE-autostart-phase").is_some()
            || !self.list("OnlyShowIn").is_empty()
    }
}

/// The text Brokey writes into `~/.config/autostart` to switch a system
/// entry off: the system file, with `Hidden=true` and the marker added and
/// nothing else changed. Switching it on again deletes this file, and the
/// marker is how Brokey knows it wrote it.
pub fn hidden_override(system_entry: &str) -> String {
    let text = system_entry.trim_start_matches('\u{feff}');
    let mut out = String::new();
    let mut in_main = false;
    let mut inserted = false;
    let insert = |out: &mut String| {
        out.push_str("Hidden=true\n");
        out.push_str(OVERRIDE_KEY);
        out.push_str("=true\n");
    };
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_main = trimmed == "[Desktop Entry]";
            out.push_str(line);
            out.push('\n');
            if in_main && !inserted {
                insert(&mut out);
                inserted = true;
            }
            continue;
        }
        if in_main {
            let key = trimmed.split_once('=').map(|(k, _)| k.trim());
            if matches!(key, Some("Hidden" | "X-GNOME-Autostart-enabled"))
                || key == Some(OVERRIDE_KEY)
            {
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    if !inserted {
        let mut head = String::from("[Desktop Entry]\n");
        insert(&mut head);
        out = head + &out;
    }
    out
}

/// The keys a user copy takes from the system file when it does not set
/// them itself.
const INHERITED: [&str; 3] = ["OnlyShowIn", "NotShowIn", "X-KDE-AutostartScript"];

/// The user's own file with `Hidden=true` set, or with `Hidden` removed
/// (and a GNOME `X-GNOME-Autostart-enabled=false`, which also means off) so
/// that it starts again. Nothing else is changed.
pub fn set_hidden(text: &str, hidden: bool) -> String {
    let text = text.trim_start_matches('\u{feff}');
    let mut out = String::new();
    let mut in_main = false;
    let mut inserted = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_main = trimmed == "[Desktop Entry]";
            out.push_str(line);
            out.push('\n');
            if in_main && hidden && !inserted {
                out.push_str("Hidden=true\n");
                inserted = true;
            }
            continue;
        }
        if in_main {
            let pair = trimmed.split_once('=').map(|(k, v)| (k.trim(), v.trim()));
            let drop = match pair {
                Some(("Hidden", _)) => true,
                Some(("X-GNOME-Autostart-enabled", v)) => {
                    !hidden && v.eq_ignore_ascii_case("false")
                }
                _ => false,
            };
            if drop {
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    if hidden && !inserted {
        out = format!("[Desktop Entry]\nHidden=true\n{out}");
    }
    out
}

/// Whether a file is a copy Brokey wrote with [`hidden_override`].
pub fn is_brokey_override(text: &str) -> bool {
    Desktop::parse(text).flag(OVERRIDE_KEY) == Some(true)
}

/// `~/.config/autostart` over `/etc/xdg/autostart`, as the XDG specification
/// says: a file of the same name in the user's folder replaces the system's.
///
/// One entry per name. For a user file that overrides a system one:
/// - a copy Brokey wrote ([`is_brokey_override`]) is the system's entry with
///   its `on` read from the copy, registered at the system path;
/// - any other copy is the user's own entry, but the facts about the desktop
///   still come from the system file, so the entry is not hidden by the copy.
pub(super) fn read_autostart(fs: &Fs, out: &mut Vec<Raw>) {
    let user_dir = format!("{}/.config/autostart", fs.home());
    let mut names = BTreeSet::new();
    for dir in [user_dir.as_str(), SYSTEM_AUTOSTART] {
        for name in fs.names(dir) {
            if name.ends_with(".desktop") {
                names.insert(name);
            }
        }
    }
    for name in names {
        let user_path = j(&user_dir, &name);
        let system_path = j(SYSTEM_AUTOSTART, &name);
        let user_text = fs.read(&user_path);
        let system_text = fs.read(&system_path);
        let Some(effective) = user_text.as_deref().or(system_text.as_deref()) else {
            continue;
        };
        let system = system_text.as_deref().map(Desktop::parse);
        // A user copy that leaves out where it starts, or that it is a KDE
        // script, still starts where and as the system file says: the copy
        // may carry only `Hidden`.
        let mut entry = Desktop::parse(effective);
        if let Some(system) = &system {
            for key in INHERITED {
                if entry.get(key).is_none()
                    && let Some(value) = system.get(key)
                {
                    entry.keys.push((key.to_string(), value.to_string()));
                }
            }
        }
        if !entry.shows_in(&fs.roots.desktop) {
            continue;
        }
        let (path, scope) = match &user_text {
            Some(text) if system_text.is_some() && is_brokey_override(text) => {
                (system_path.clone(), Scope::Machine)
            }
            Some(_) => (user_path, Scope::User),
            None => (system_path.clone(), Scope::Machine),
        };
        // An override that carries only `Hidden=true` has no name or command
        // of its own, so the system file's are used.
        let pick = |key: &str| {
            entry
                .get(key)
                .or_else(|| system.as_ref().and_then(|s| s.get(key)))
        };
        let stem = name.trim_end_matches(".desktop");
        let name_text = pick("Name").unwrap_or(stem);
        let exec_text = pick("Exec").unwrap_or("");
        let script = entry.flag("X-KDE-AutostartScript") == Some(true);
        let mut raw = Raw::new(
            if script {
                StartupKind::KdeScript
            } else {
                StartupKind::Autostart
            },
            StartupWhen::SignIn,
            scope,
            name_text,
            exec_text,
            Location::File(PathBuf::from(&path)),
        );
        raw.on = entry.is_on();
        raw.linux = Some(LinuxFacts {
            desktop_component: system.as_ref().is_some_and(Desktop::is_component),
            plasma6: fs.roots.plasma6,
            owning_file: system.is_some().then(|| PathBuf::from(&system_path)),
            icon: pick("Icon").map(str::to_string),
            ..Default::default()
        });
        if let Some(comment) = entry.get("Comment") {
            raw.facts.push(StartupFact {
                label: "Comment".into(),
                value: comment.into(),
                copy: false,
            });
        }
        set_program(fs, &mut raw, exec_text);
        out.push(raw);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYSTEM: &str = "[Desktop Entry]\nType=Application\nName=Blueman\nExec=blueman-applet\nX-GNOME-Autostart-enabled=true\n\n[Desktop Action x]\nName=X\nHidden=false\n";

    #[test]
    fn the_override_hides_marks_and_changes_nothing_else() {
        let text = hidden_override(SYSTEM);
        let d = Desktop::parse(&text);
        assert_eq!(d.flag("Hidden"), Some(true));
        assert!(!d.is_on());
        assert!(is_brokey_override(&text));
        assert_eq!(d.get("Name"), Some("Blueman"));
        assert_eq!(d.get("X-GNOME-Autostart-enabled"), None);
        assert!(text.contains("[Desktop Action x]\nName=X\nHidden=false\n"));
        assert!(!is_brokey_override(SYSTEM));
    }

    #[test]
    fn the_override_is_stable_when_made_twice() {
        let once = hidden_override(SYSTEM);
        assert_eq!(hidden_override(&once), once);
    }

    #[test]
    fn an_existing_hidden_line_is_replaced_not_doubled() {
        let text = hidden_override("[Desktop Entry]\nHidden=false\nName=A\n");
        assert_eq!(text.matches("Hidden=").count(), 1);
    }

    #[test]
    fn a_file_without_a_header_gets_one() {
        let text = hidden_override("Name=A\n");
        assert!(text.starts_with("[Desktop Entry]\nHidden=true\n"));
        assert!(is_brokey_override(&text));
    }

    #[test]
    fn only_show_in_and_not_show_in_decide_whether_it_starts() {
        let kde = vec!["KDE".to_string()];
        let only = Desktop::parse("[Desktop Entry]\nOnlyShowIn=GNOME;Unity;\n");
        assert!(!only.shows_in(&kde));
        assert!(only.shows_in(&["GNOME".to_string()]));
        let not = Desktop::parse("[Desktop Entry]\nNotShowIn=KDE;\n");
        assert!(!not.shows_in(&kde));
        assert!(not.shows_in(&["GNOME".to_string()]));
        // Desktops are colon lists; the caller splits them.
        assert!(only.shows_in(&["ubuntu".to_string(), "GNOME".to_string()]));
        assert!(Desktop::parse("[Desktop Entry]\n").shows_in(&[]));
    }

    #[test]
    fn set_hidden_sets_and_removes_only_hidden() {
        let mine = "[Desktop Entry]\nName=Mine\nExec=mine\n\n[Desktop Action a]\nHidden=true\n";
        let off = set_hidden(mine, true);
        assert!(!Desktop::parse(&off).is_on());
        assert!(!is_brokey_override(&off));
        assert_eq!(set_hidden(&off, false), mine);
        let gnome_off = "[Desktop Entry]\nName=G\nX-GNOME-Autostart-enabled=false\n";
        assert!(Desktop::parse(&set_hidden(gnome_off, false)).is_on());
    }

    #[test]
    fn hidden_and_gnome_disabled_are_off() {
        assert!(!Desktop::parse("[Desktop Entry]\nHidden=true\n").is_on());
        assert!(!Desktop::parse("[Desktop Entry]\nX-GNOME-Autostart-enabled=false\n").is_on());
        assert!(Desktop::parse("[Desktop Entry]\nHidden=false\n").is_on());
    }
}
