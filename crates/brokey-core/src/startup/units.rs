//! systemd units: which are wanted by a sign-in or boot target, whether the
//! link that enables each one exists, presets and masks.
//!
//! A unit is listed when its `[Install] WantedBy` names one of the targets
//! below, or when a link for it sits in one of their `.wants` folders, and it
//! is on when the link exists. A link is looked for by name with
//! `symlink_metadata`, so a link to nothing counts and a plain file of that
//! name stands for one in the fixtures. Brokey disables a unit and never
//! masks one; a mask someone else made is read, shown as off and locked.

use super::classify::MASKED;
use super::desktop::parse_ini;
use super::linux::{Fs, j, set_program};
use super::{LinuxFacts, Location, Raw};
use crate::{Scope, StartupFact, StartupKind, StartupWhen};
use std::collections::BTreeMap;
use std::path::PathBuf;

const USER_TARGETS: [&str; 3] = [
    "default.target",
    "graphical-session.target",
    "timers.target",
];
const SYSTEM_TARGETS: [&str; 3] = ["multi-user.target", "graphical.target", "timers.target"];

fn is_unit(name: &str) -> bool {
    name.ends_with(".service") || name.ends_with(".timer")
}

/// `syncthing@user.service` is an instance of `syncthing@.service`.
fn template_of(name: &str) -> Option<String> {
    let (stem, ext) = name.rsplit_once('.')?;
    let (base, instance) = stem.split_once('@')?;
    (!instance.is_empty()).then(|| format!("{base}@.{ext}"))
}

/// `*` and `?`, as in a preset line.
fn glob(pattern: &[u8], text: &[u8]) -> bool {
    match pattern.split_first() {
        None => text.is_empty(),
        Some((b'*', rest)) => (0..=text.len()).any(|i| glob(rest, &text[i..])),
        Some((b'?', rest)) => !text.is_empty() && glob(rest, &text[1..]),
        Some((c, rest)) => text.first() == Some(c) && glob(rest, &text[1..]),
    }
}

/// The presets of one kind of unit. Files of the same name in `/etc` shadow
/// those in `/usr/lib`, files are read in name order and the first line that
/// matches a unit decides, as systemd does.
struct Presets {
    lines: Vec<(bool, String)>,
}

impl Presets {
    fn load(fs: &Fs, user: bool) -> Presets {
        let kind = if user { "user" } else { "system" };
        let mut files: BTreeMap<String, String> = BTreeMap::new();
        for dir in [
            format!("/usr/lib/systemd/{kind}-preset"),
            format!("/etc/systemd/{kind}-preset"),
        ] {
            for name in fs.names(&dir) {
                if name.ends_with(".preset") {
                    files.insert(name.clone(), j(&dir, &name));
                }
            }
        }
        let mut lines = Vec::new();
        for path in files.values() {
            for line in fs.read(path).unwrap_or_default().lines() {
                let line = line.trim();
                if let Some(pattern) = line.strip_prefix("enable ") {
                    lines.push((true, pattern.trim().to_string()));
                } else if let Some(pattern) = line.strip_prefix("disable ") {
                    lines.push((false, pattern.trim().to_string()));
                }
            }
        }
        Presets { lines }
    }

    fn enabled(&self, unit: &str) -> bool {
        let template = template_of(unit);
        self.lines
            .iter()
            .find(|(_, pattern)| {
                glob(pattern.as_bytes(), unit.as_bytes())
                    || template
                        .as_ref()
                        .is_some_and(|t| glob(pattern.as_bytes(), t.as_bytes()))
            })
            .is_some_and(|(enable, _)| *enable)
    }
}

#[derive(Default)]
struct Cand {
    file: Option<String>,
    masked: bool,
    /// A link in the user's own folder, or in `/etc/systemd/system`.
    own_link: bool,
    /// A link in a folder that serves every user.
    global_link: bool,
    /// A system unit's link under `/usr/lib/systemd/system`, which its
    /// package ships and `systemctl disable` does not remove.
    vendor_link: bool,
}

/// The first value of `key` in `section`, with the prefixes systemd allows
/// on `ExecStart` taken off.
fn exec_start(text: &str) -> Option<String> {
    parse_ini(text)
        .into_iter()
        .find(|(s, k, _)| s == "Service" && k == "ExecStart")
        .map(|(_, _, v)| v.trim_start_matches(['@', '-', ':', '+', '!']).to_string())
}

fn value(text: &str, section: &str, key: &str) -> Option<String> {
    parse_ini(text)
        .into_iter()
        .find(|(s, k, _)| s == section && k == key)
        .map(|(_, _, v)| v)
}

fn wanted_by(text: &str) -> Vec<String> {
    parse_ini(text)
        .into_iter()
        .filter(|(s, k, _)| s == "Install" && k == "WantedBy")
        .flat_map(|(_, _, v)| v.split_whitespace().map(str::to_string).collect::<Vec<_>>())
        .collect()
}

pub(super) fn read_units(fs: &Fs, out: &mut Vec<Raw>) {
    read_scope(fs, true, out);
    read_scope(fs, false, out);
    count_unread(fs);
}

/// Sockets, `bluetooth.target.wants` and the display manager alias are not
/// read. Each is counted, so the page can say so.
fn count_unread(fs: &Fs) {
    let home = fs.home();
    let socket_dirs = [
        "/etc/systemd/system/sockets.target.wants".to_string(),
        "/etc/systemd/user/sockets.target.wants".to_string(),
        format!("{home}/.config/systemd/user/sockets.target.wants"),
    ];
    let sockets = socket_dirs
        .iter()
        .flat_map(|dir| fs.names(dir))
        .filter(|n| n.ends_with(".socket"))
        .count();
    if sockets > 0 {
        fs.note(if sockets == 1 {
            "1 socket is not read in this version.".to_string()
        } else {
            format!("{sockets} sockets are not read in this version.")
        });
    }
    let bluetooth = fs.names("/etc/systemd/system/bluetooth.target.wants").len();
    if bluetooth > 0 {
        fs.note(if bluetooth == 1 {
            "1 unit started with Bluetooth is not read in this version.".to_string()
        } else {
            format!("{bluetooth} units started with Bluetooth are not read in this version.")
        });
    }
    if fs.present("/etc/systemd/system/display-manager.service") {
        fs.note("The display manager is not read in this version.".to_string());
    }
}

fn read_scope(fs: &Fs, user: bool, out: &mut Vec<Raw>) {
    let home = fs.home();
    // Highest priority first. For the user's units the first folder is the
    // user's own, the second serves every user.
    let dirs: Vec<String> = if user {
        vec![
            format!("{home}/.config/systemd/user"),
            "/etc/systemd/user".into(),
            "/usr/lib/systemd/user".into(),
        ]
    } else {
        vec![
            "/etc/systemd/system".into(),
            "/usr/lib/systemd/system".into(),
        ]
    };
    let targets: &[&str] = if user { &USER_TARGETS } else { &SYSTEM_TARGETS };
    let presets = Presets::load(fs, user);

    let mut cands: BTreeMap<String, Cand> = BTreeMap::new();
    // Unit files: the highest one gives the text, a mask in any folder masks.
    for dir in &dirs {
        for name in fs.names(dir) {
            if !is_unit(&name) || name.contains("@.") {
                continue;
            }
            let path = j(dir, &name);
            // An alias (`dbus-org.freedesktop.NetworkManager.service` ->
            // `NetworkManager.service`) is the same unit under another name,
            // not a unit of its own.
            if fs.is_alias(&path, &name) {
                continue;
            }
            let cand = cands.entry(name).or_default();
            if fs.is_mask(&path) {
                cand.masked = true;
            } else if cand.file.is_none() && fs.is_file(&path) {
                cand.file = Some(path);
            }
        }
    }
    // Links: they name instances of templates too.
    for target in targets {
        for (i, dir) in dirs.iter().enumerate() {
            let global = user && i > 0;
            for name in fs.names(&j(dir, &format!("{target}.wants"))) {
                if !is_unit(&name) {
                    continue;
                }
                let cand = cands.entry(name).or_default();
                if global {
                    cand.global_link = true;
                } else if !user && i > 0 {
                    cand.vendor_link = true;
                } else {
                    cand.own_link = true;
                }
            }
        }
    }
    let find = |name: &str| -> Option<String> {
        let template = template_of(name);
        for candidate in std::iter::once(name.to_string()).chain(template) {
            for dir in &dirs {
                let path = j(dir, &candidate);
                if !fs.is_mask(&path) && fs.is_file(&path) {
                    return Some(path);
                }
            }
        }
        None
    };

    for (name, mut cand) in cands {
        if cand.file.is_none() {
            cand.file = find(&name);
        }
        let text = cand.file.as_deref().and_then(|p| fs.read(p));
        let linked = cand.own_link || cand.global_link || cand.vendor_link;
        let wanted = text
            .as_deref()
            .is_some_and(|t| wanted_by(t).iter().any(|w| targets.contains(&w.as_str())));
        if !(linked || (wanted && cand.file.is_some())) {
            continue;
        }
        let text = text.unwrap_or_default();
        let is_timer = name.ends_with(".timer");
        // A timer shows what it starts.
        let service_text = if is_timer {
            let target =
                value(&text, "Timer", "Unit").unwrap_or_else(|| name.replace(".timer", ".service"));
            find(&target).and_then(|p| fs.read(&p))
        } else {
            None
        };
        let command = exec_start(service_text.as_deref().unwrap_or(&text)).unwrap_or_default();
        let kind = match (user, is_timer) {
            (false, true) => StartupKind::Timer,
            (false, false) => StartupKind::SystemUnit,
            (true, _) => StartupKind::UserUnit,
        };
        let global = user && cand.global_link;
        let mut raw = Raw::new(
            kind,
            if user {
                StartupWhen::SignIn
            } else {
                StartupWhen::Boot
            },
            if user && !global {
                Scope::User
            } else {
                Scope::Machine
            },
            name.strip_suffix(".service").unwrap_or(&name),
            &command,
            Location::Unit {
                name: name.clone(),
                user,
            },
        );
        raw.on = linked && !cand.masked;
        raw.linux = Some(LinuxFacts {
            preset_enabled: presets.enabled(&name),
            global_user_unit: global,
            vendor_link: cand.vendor_link,
            plasma6: fs.roots.plasma6,
            owning_file: cand.file.as_ref().map(PathBuf::from),
            held: cand.masked.then(|| MASKED.to_string()),
            ..Default::default()
        });
        if let Some(description) = value(&text, "Unit", "Description") {
            raw.facts.push(StartupFact {
                label: "Description".into(),
                value: description,
                copy: false,
            });
        }
        set_program(fs, &mut raw, &command);
        out.push(raw);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_match_stars_and_question_marks() {
        assert!(glob(b"*", b"anything.service"));
        assert!(glob(
            b"NetworkManager*",
            b"NetworkManager-wait-online.service"
        ));
        assert!(glob(b"a?c.service", b"abc.service"));
        assert!(!glob(b"a?c.service", b"ac.service"));
        assert!(!glob(b"cups.service", b"cups.socket"));
    }

    #[test]
    fn an_instance_has_its_template() {
        assert_eq!(
            template_of("syncthing@user.service").as_deref(),
            Some("syncthing@.service")
        );
        assert_eq!(template_of("syncthing@.service"), None);
        assert_eq!(template_of("docker.service"), None);
    }

    #[test]
    fn the_first_matching_preset_line_wins() {
        let presets = Presets {
            lines: vec![
                (true, "NetworkManager.service".into()),
                (false, "*".into()),
                (true, "late.service".into()),
            ],
        };
        assert!(presets.enabled("NetworkManager.service"));
        assert!(!presets.enabled("cups.service"));
        assert!(!presets.enabled("late.service"));
    }

    #[test]
    fn exec_start_loses_its_prefixes() {
        assert_eq!(
            exec_start("[Service]\nExecStart=-/usr/bin/x --y\n").as_deref(),
            Some("/usr/bin/x --y")
        );
    }
}
