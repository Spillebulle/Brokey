//! Yours or the system's own, and whether an entry may be switched. Pure
//! functions of the entry and what the reader knew about the machine.

use super::{Location, Raw};
use crate::StartupKind;
use std::path::Path;

/// The spec's sentence for the always-refused list of Linux services.
pub const DENY_LISTED: &str =
    "Switching this off could leave you without a network, a login screen or sound.";
/// The spec's sentence for a unit with no known owner.
pub const OWNER_UNKNOWN: &str = "Brokey cannot tell who installed this, so it leaves it alone.";
pub const SYSTEM_OWN: &str = "This belongs to the system, so Brokey does not switch it.";
pub const RUN_ONCE: &str = "This runs once and then removes itself, so there is nothing to switch.";
pub const CMD_AUTORUN: &str =
    "This runs whenever a command prompt opens, and Brokey only shows it.";
pub const POLICY_SCRIPT: &str =
    "A policy runs this script, so it can only be changed where the policy is set.";
pub const WINLOGON: &str = "Windows runs this to sign you in, so Brokey does not switch it.";
pub const POWERSHELL_PROFILE: &str =
    "This runs whenever PowerShell opens, and Brokey only shows it.";
pub const SHELL_FILE: &str = "Your shell runs this whenever it starts, and Brokey only shows it.";
pub const CRON_REBOOT: &str = "Cron runs this at boot, and Brokey only shows it.";
pub const RC_LOCAL: &str = "The system runs this script at boot, and Brokey only shows it.";
pub const KDE_SCRIPT_PLASMA5: &str =
    "Plasma 5 does not let a script be switched, so Brokey only shows it.";
pub const GLOBAL_USER_UNIT: &str =
    "This service is turned on for every user of the machine, so Brokey does not switch it.";
pub const DEPENDENCY: &str =
    "This was installed to support another package, so Brokey does not switch it.";
pub const MASKED: &str = "Something else masked this unit. Brokey does not unmask it.";
pub const POLICY_HOLDS: &str = "A policy holds this setting, so it cannot be changed here.";

/// Normalise a Windows path for comparison: lower case, backslashes.
fn norm(path: &str) -> String {
    path.to_lowercase().replace('/', "\\")
}

/// Folders inside the Windows folder that a standard user can write to, as
/// paths below it. A file in one is never Windows' own, whoever signed it.
pub const WRITABLE_UNDER_SYSTEM_ROOT: &[&str] = &[
    "temp",
    "tasks",
    "tracing",
    "debug",
    "registration\\crmlog",
    "system32\\tasks",
    "syswow64\\tasks",
    "system32\\spool\\drivers\\color",
    "system32\\microsoft\\crypto\\rsa\\machinekeys",
    "syswow64\\microsoft\\crypto\\rsa\\machinekeys",
    "system32\\com\\dmp",
    "syswow64\\com\\dmp",
];

/// A path made comparable: lower case, backslashes, quotes and a `\\?\`
/// prefix gone, `.` and `..` resolved. `None` for one that cannot be judged:
/// relative, or carrying a stream name (`x.exe:ads`).
fn canonical(path: &str) -> Option<String> {
    let mut p = norm(path.trim().trim_matches('"'));
    if let Some(rest) = p.strip_prefix("\\\\?\\") {
        p = rest.to_string();
    }
    let unc = p.starts_with("\\\\");
    let drive = p.len() >= 3 && p.as_bytes()[1] == b':' && p.as_bytes()[2] == b'\\';
    if !unc && !drive {
        return None;
    }
    if !unc && p[2..].contains(':') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    let body = if unc { &p[2..] } else { &p[..] };
    for part in body.split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.len() <= 1 {
                    return None;
                }
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("\\");
    Some(if unc { format!("\\\\{joined}") } else { joined })
}

/// Whether `path` lies inside the Windows folder `root`, compared without
/// regard to case or to which slash. The page and the live view both ask
/// this, so a signature is verified exactly where it decides something.
pub fn inside_system_root(path: &Path, root: &Path) -> bool {
    let (Some(path), Some(root)) = (
        canonical(&path.to_string_lossy()),
        canonical(&root.to_string_lossy()),
    ) else {
        return false;
    };
    path.starts_with(&format!("{root}\\"))
}

/// Inside the Windows folder, and not in a part of it a standard user can
/// write to or where vendors' drivers keep their programs.
fn in_windows_proper(path: &Path, root: &Path) -> bool {
    if !inside_system_root(path, root) {
        return false;
    }
    let (Some(path), Some(root)) = (
        canonical(&path.to_string_lossy()),
        canonical(&root.to_string_lossy()),
    ) else {
        return false;
    };
    let below = &path[root.len() + 1..];
    let under = |dir: &str| below == dir || below.starts_with(&format!("{dir}\\"));
    !under("system32\\driverstore") && !WRITABLE_UNDER_SYSTEM_ROOT.iter().any(|w| under(w))
}

/// Programs that run whatever their arguments name. A signature on one of
/// these says nothing about what it is told to run.
fn is_host(program: &Path, args: &[String]) -> bool {
    let text = program.to_string_lossy();
    if super::scripts::is_interpreter(&text) {
        return true;
    }
    match super::scripts::file_stem(&text).as_str() {
        "rundll32" | "regsvr32" | "msiexec" | "conhost" => true,
        "explorer" => args.iter().any(|a| !a.trim().is_empty()),
        _ => false,
    }
}

/// Whether a host's arguments keep it inside Windows' own files: every
/// argument that names a file names one in the Windows folder proper. An
/// interpreter's bare word may be inline code, so it is not accepted either.
fn host_arguments_are_windows(program: &Path, args: &[String], root: &Path) -> bool {
    let interpreter = super::scripts::is_interpreter(&program.to_string_lossy());
    for word in super::scripts::words(&args.join(" ")) {
        let word = word.trim();
        if word.is_empty() {
            continue;
        }
        let lower = word.to_lowercase();
        // A path anywhere in the word: `C:\x\a.dll,Entry`, `/i:C:\x\a.sct`.
        let start = lower
            .char_indices()
            .find(|&(i, _)| {
                let b = lower.as_bytes();
                (b[i].is_ascii_alphabetic()
                    && b.get(i + 1) == Some(&b':')
                    && matches!(b.get(i + 2), Some(b'\\' | b'/')))
                    || lower[i..].starts_with("\\\\")
                    || lower[i..].starts_with("//")
            })
            .map(|(i, _)| i);
        if let Some(start) = start {
            let path = word[start..].split([',', '"', ';']).next().unwrap_or("");
            if !in_windows_proper(Path::new(path), root) {
                return false;
            }
            continue;
        }
        if lower.starts_with('-') || lower.starts_with('/') {
            // A flag; one with a relative path in it names a file elsewhere.
            if lower[1..].contains('\\') || lower[1..].contains('/') {
                return false;
            }
            continue;
        }
        // A bare word: a file name relative to wherever it runs, or, for an
        // interpreter, code. Either is not Windows' own.
        let names_file = word.contains('\\') || word.contains('/') || {
            let name = word.split(',').next().unwrap_or(word);
            name.rsplit_once('.').is_some_and(|(stem, ext)| {
                !stem.is_empty()
                    && (1..=4).contains(&ext.len())
                    && ext.chars().all(|c| c.is_ascii_alphanumeric())
                    && ext.chars().any(|c| c.is_ascii_alphabetic())
            })
        };
        if names_file || interpreter {
            return false;
        }
    }
    true
}

/// Windows' own: a program inside the Windows folder signed by Microsoft, or
/// a task under `\Microsoft\Windows\`. Vendor services in `DriverStore`,
/// files in the parts of the Windows folder a user can write to, unsigned
/// files in System32 and Microsoft's applications elsewhere (OneDrive, Edge's
/// updater) are the owner's. A host (an interpreter, `rundll32`, `regsvr32`,
/// `msiexec`, `conhost`, `explorer` with arguments) is Windows' own only when
/// everything it is told to run is too.
pub fn windows_own(raw: &Raw, system_root: &Path) -> bool {
    if let Location::Task(path) = &raw.location
        && norm(path).starts_with("\\microsoft\\windows\\")
    {
        return true;
    }
    let Some(program) = &raw.program else {
        return false;
    };
    if !in_windows_proper(program, system_root) {
        return false;
    }
    let signed = raw.signer.as_ref().is_some_and(|signer| {
        let signer = signer.to_lowercase();
        signer.contains("microsoft windows") || signer.contains("microsoft corporation")
    });
    if !signed {
        return false;
    }
    !is_host(program, &raw.args) || host_arguments_are_windows(program, &raw.args, system_root)
}

/// The system's own on Linux: what the distribution's presets enable, the
/// desktop's own autostart entries and globally enabled user services.
/// Brokey's call, and less certain than the Windows rule.
pub fn linux_system_own(raw: &Raw) -> bool {
    let Some(facts) = &raw.linux else {
        return false;
    };
    let unit = matches!(
        raw.kind,
        StartupKind::UserUnit | StartupKind::SystemUnit | StartupKind::Timer
    );
    if unit && (facts.preset_enabled || facts.global_user_unit) {
        return true;
    }
    if facts.desktop_component {
        let path = match &raw.location {
            Location::File(path) => Some(path.as_path()),
            _ => facts.owning_file.as_deref(),
        };
        return path.is_some_and(|p| {
            p.to_string_lossy()
                .replace('\\', "/")
                .starts_with("/etc/xdg/autostart")
        });
    }
    false
}

const DENY: &[&str] = &[
    "NetworkManager*",
    "systemd-networkd*",
    "iwd",
    "wpa_supplicant*",
    "connman*",
    "display-manager",
    "sddm",
    "gdm",
    "lightdm",
    "ly",
    "dbus*",
    "polkit*",
    "systemd-*",
    "pipewire*",
    "wireplumber*",
    "bluetooth",
    "cachyos-*",
];

/// Whether a unit is on the list that is refused whoever installed it. A
/// trailing `*` is a prefix; `.service` and `.timer` are ignored.
pub fn deny_listed(unit: &str) -> bool {
    let name = unit
        .strip_suffix(".service")
        .or_else(|| unit.strip_suffix(".timer"))
        .unwrap_or(unit);
    DENY.iter().any(|pattern| match pattern.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => name == *pattern,
    })
}

/// Why an entry cannot be switched, or `None` when it can. `system` is the
/// answer of [`windows_own`] or [`linux_system_own`] for this entry.
pub fn locked(raw: &Raw, system: bool) -> Option<String> {
    if let Some(held) = raw.linux.as_ref().and_then(|l| l.held.clone()) {
        return Some(held);
    }
    let fixed = match raw.kind {
        StartupKind::RunOnce => Some(RUN_ONCE),
        StartupKind::CmdAutoRun => Some(CMD_AUTORUN),
        StartupKind::PolicyScript => Some(POLICY_SCRIPT),
        StartupKind::Winlogon => Some(WINLOGON),
        StartupKind::PowerShellProfile => Some(POWERSHELL_PROFILE),
        StartupKind::ShellFile => Some(SHELL_FILE),
        StartupKind::CronReboot => Some(CRON_REBOOT),
        StartupKind::RcLocal => Some(RC_LOCAL),
        StartupKind::KdeScript if !raw.linux.as_ref().is_some_and(|l| l.plasma6) => {
            Some(KDE_SCRIPT_PLASMA5)
        }
        StartupKind::UserUnit if raw.linux.as_ref().is_some_and(|l| l.global_user_unit) => {
            Some(GLOBAL_USER_UNIT)
        }
        _ => None,
    };
    if let Some(sentence) = fixed {
        return Some(sentence.to_string());
    }
    if matches!(raw.kind, StartupKind::SystemUnit | StartupKind::Timer)
        && let Location::Unit { name, .. } = &raw.location
        && deny_listed(name)
    {
        return Some(DENY_LISTED.to_string());
    }
    if system {
        return Some(SYSTEM_OWN.to_string());
    }
    if raw.policy_locked {
        return Some(POLICY_HOLDS.to_string());
    }
    if matches!(raw.kind, StartupKind::SystemUnit | StartupKind::Timer) {
        return match raw.linux.as_ref().and_then(|l| l.explicit) {
            Some(true) => None,
            Some(false) => Some(DEPENDENCY.to_string()),
            None => Some(OWNER_UNKNOWN.to_string()),
        };
    }
    None
}

#[cfg(test)]
mod tests {
    use super::super::{LinuxFacts, Location};
    use super::*;
    use crate::cleanup::view::Hive;
    use crate::{Scope, StartupWhen};
    use std::path::PathBuf;

    const ROOT: &str = "C:\\Windows";

    fn win(program: &str, signer: Option<&str>) -> Raw {
        let mut r = Raw::new(
            StartupKind::Service,
            StartupWhen::Boot,
            Scope::Machine,
            "S",
            program,
            Location::Service("S".into()),
        );
        r.program = Some(PathBuf::from(program));
        r.signer = signer.map(str::to_string);
        r
    }

    fn own(program: &str, signer: Option<&str>) -> bool {
        windows_own(&win(program, signer), Path::new(ROOT))
    }

    #[test]
    fn a_microsoft_signed_file_in_the_windows_folder_is_the_systems() {
        assert!(own(
            "C:\\Windows\\System32\\svchost.exe",
            Some("CN=Microsoft Windows, O=Microsoft Corporation")
        ));
        assert!(own(
            "c:/windows/system32/a.exe",
            Some("CN=Microsoft Corporation")
        ));
    }

    fn own_with(program: &str, args: &[&str]) -> bool {
        let mut r = win(program, Some("Microsoft Windows"));
        r.args = args.iter().map(|a| a.to_string()).collect();
        windows_own(&r, Path::new(ROOT))
    }

    #[test]
    fn inside_the_windows_folder_is_judged_whatever_the_slashes() {
        let root = Path::new(ROOT);
        assert!(inside_system_root(Path::new("C:/Windows/Temp/x.exe"), root));
        assert!(inside_system_root(
            Path::new("c:\\WINDOWS\\system32\\a.exe"),
            root
        ));
        assert!(inside_system_root(
            Path::new("C:\\Windows\\a.exe"),
            Path::new("c:/windows/")
        ));
        assert!(!inside_system_root(
            Path::new("C:\\WindowsApps\\a.exe"),
            root
        ));
        assert!(!inside_system_root(
            Path::new("C:\\Windows\\..\\Users\\x\\a.exe"),
            root
        ));
        assert!(!inside_system_root(
            Path::new("C:\\Windows\\a.exe:ads"),
            root
        ));
        assert!(!inside_system_root(Path::new("Windows\\a.exe"), root));
        // Forward slashes into a writable folder are still that folder.
        assert!(!own("C:/Windows/Temp/x.exe", Some("Microsoft Windows")));
    }

    #[test]
    fn a_microsoft_signed_file_where_a_user_can_write_is_yours() {
        let ms = Some("Microsoft Windows");
        assert!(!own("C:\\Windows\\Temp\\x.exe", ms));
        assert!(!own("C:\\Windows\\Tasks\\x.exe", ms));
        assert!(!own(
            "C:\\Windows\\System32\\spool\\drivers\\color\\x.exe",
            ms
        ));
        assert!(!own("C:\\Windows\\SysWOW64\\com\\dmp\\x.exe", ms));
        assert!(own("C:\\Windows\\System32\\tasklist.exe", ms));
    }

    #[test]
    fn a_host_is_windows_own_only_with_windows_arguments() {
        let rundll = "C:\\Windows\\System32\\rundll32.exe";
        assert!(!own_with(rundll, &["C:\\Users\\x\\evil.dll,Run"]));
        assert!(own_with(
            rundll,
            &["C:\\Windows\\System32\\shell32.dll,Control_RunDLL"]
        ));
        assert!(!own_with(rundll, &["C:\\Windows\\Temp\\a.dll,Run"]));
        assert!(!own_with(rundll, &["evil.dll,Run"]));
        let ps = "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe";
        assert!(!own_with(ps, &["-File", "C:\\Users\\x\\a.ps1"]));
        assert!(!own_with(ps, &["-Command", "iex", "(gc", "x)"]));
        assert!(own_with(
            ps,
            &["-NoProfile", "-File", "\"C:\\Windows\\System32\\a.ps1\""]
        ));
        assert!(!own_with(
            "C:\\Windows\\System32\\regsvr32.exe",
            &["/s", "/i:C:\\Users\\x\\a.sct", "scrobj.dll"]
        ));
        assert!(!own_with(
            "C:\\Windows\\explorer.exe",
            &["C:\\Users\\x\\a.vbs"]
        ));
        assert!(own_with("C:\\Windows\\explorer.exe", &[]));
        // Not a host: its arguments are its own business.
        assert!(own_with(
            "C:\\Windows\\System32\\svchost.exe",
            &["-k", "netsvcs", "-p"]
        ));
    }

    #[test]
    fn vendor_unsigned_and_other_microsoft_files_are_yours() {
        let ms = Some("CN=Microsoft Corporation");
        assert!(!own(
            "C:\\Windows\\System32\\DriverStore\\FileRepository\\nv\\nvc.exe",
            ms
        ));
        assert!(!own("C:\\Windows\\System32\\dropped.exe", None));
        assert!(!own(
            "C:\\Users\\a\\AppData\\Local\\Microsoft\\OneDrive\\OneDrive.exe",
            ms
        ));
        assert!(!own(
            "C:\\Program Files (x86)\\Microsoft\\EdgeUpdate\\MicrosoftEdgeUpdate.exe",
            ms
        ));
        assert!(!own("C:\\Windows\\System32\\a.exe", Some("CN=NVIDIA")));
        assert!(!own("C:\\WindowsApps\\a.exe", ms));
    }

    #[test]
    fn a_task_under_microsoft_windows_is_the_systems() {
        let task = |p: &str| {
            Raw::new(
                StartupKind::Task,
                StartupWhen::SignIn,
                Scope::Machine,
                "t",
                "",
                Location::Task(p.into()),
            )
        };
        assert!(windows_own(
            &task("\\Microsoft\\Windows\\Defender\\Scan"),
            Path::new(ROOT)
        ));
        assert!(!windows_own(
            &task("\\Microsoft\\Teams\\Update"),
            Path::new(ROOT)
        ));
        assert!(!windows_own(&task("\\Vendor\\Update"), Path::new(ROOT)));
    }

    fn unit(kind: StartupKind, name: &str, facts: LinuxFacts) -> Raw {
        let mut r = Raw::new(
            kind,
            StartupWhen::Boot,
            Scope::Machine,
            name,
            "",
            Location::Unit {
                name: name.into(),
                user: kind == StartupKind::UserUnit,
            },
        );
        r.linux = Some(facts);
        r
    }

    #[test]
    fn the_linux_rule_fires_where_the_spec_says_and_not_elsewhere() {
        let preset = LinuxFacts {
            preset_enabled: true,
            ..Default::default()
        };
        assert!(linux_system_own(&unit(
            StartupKind::SystemUnit,
            "cups",
            preset
        )));
        let global = LinuxFacts {
            global_user_unit: true,
            ..Default::default()
        };
        assert!(linux_system_own(&unit(
            StartupKind::UserUnit,
            "pipewire",
            global
        )));
        let mut component = Raw::new(
            StartupKind::Autostart,
            StartupWhen::SignIn,
            Scope::Machine,
            "polkit-kde",
            "",
            Location::File("/etc/xdg/autostart/polkit-kde.desktop".into()),
        );
        component.linux = Some(LinuxFacts {
            desktop_component: true,
            ..Default::default()
        });
        assert!(linux_system_own(&component));
        let mut mine = Raw::new(
            StartupKind::Autostart,
            StartupWhen::SignIn,
            Scope::User,
            "steam",
            "",
            Location::File("/home/a/.config/autostart/steam.desktop".into()),
        );
        mine.linux = Some(LinuxFacts::default());
        assert!(!linux_system_own(&mine));
        mine.linux = None;
        assert!(!linux_system_own(&mine));
    }

    fn kind_raw(kind: StartupKind) -> Raw {
        Raw::new(
            kind,
            StartupWhen::SignIn,
            Scope::User,
            "x",
            "",
            Location::Registry {
                hive: Hive::Hkcu,
                key: "k".into(),
                value: "x".into(),
            },
        )
    }

    #[test]
    fn the_fixed_kinds_are_locked_with_their_own_sentence() {
        for (kind, sentence) in [
            (StartupKind::RunOnce, RUN_ONCE),
            (StartupKind::CmdAutoRun, CMD_AUTORUN),
            (StartupKind::PolicyScript, POLICY_SCRIPT),
            (StartupKind::Winlogon, WINLOGON),
            (StartupKind::PowerShellProfile, POWERSHELL_PROFILE),
            (StartupKind::ShellFile, SHELL_FILE),
            (StartupKind::CronReboot, CRON_REBOOT),
            (StartupKind::RcLocal, RC_LOCAL),
            (StartupKind::KdeScript, KDE_SCRIPT_PLASMA5),
        ] {
            assert_eq!(locked(&kind_raw(kind), false).as_deref(), Some(sentence));
        }
        assert_eq!(
            locked(&kind_raw(StartupKind::RunKey), true).as_deref(),
            Some(SYSTEM_OWN)
        );
        assert_eq!(locked(&kind_raw(StartupKind::RunKey), false), None);
    }

    #[test]
    fn a_reason_the_reader_gives_wins() {
        let mut r = kind_raw(StartupKind::UserUnit);
        r.linux = Some(LinuxFacts {
            held: Some(MASKED.to_string()),
            ..Default::default()
        });
        assert_eq!(locked(&r, false).as_deref(), Some(MASKED));
    }

    #[test]
    fn a_kde_script_is_switchable_on_plasma_6_only() {
        let mut r = kind_raw(StartupKind::KdeScript);
        r.linux = Some(LinuxFacts {
            plasma6: true,
            ..Default::default()
        });
        assert_eq!(locked(&r, false), None);
        r.linux = Some(LinuxFacts::default());
        assert_eq!(locked(&r, false).as_deref(), Some(KDE_SCRIPT_PLASMA5));
    }

    #[test]
    fn a_global_user_unit_is_locked_and_a_users_own_is_not() {
        let global = LinuxFacts {
            global_user_unit: true,
            preset_enabled: true,
            ..Default::default()
        };
        assert_eq!(
            locked(
                &unit(StartupKind::UserUnit, "x.service", global.clone()),
                true
            )
            .as_deref(),
            Some(GLOBAL_USER_UNIT)
        );
        assert_eq!(
            locked(
                &unit(StartupKind::UserUnit, "x.service", LinuxFacts::default()),
                false
            ),
            None
        );
    }

    #[test]
    fn a_system_unit_is_switchable_only_when_installed_explicitly() {
        let facts = |explicit| LinuxFacts {
            explicit,
            ..Default::default()
        };
        let u = |explicit| {
            unit(
                StartupKind::SystemUnit,
                "syncthing.service",
                facts(explicit),
            )
        };
        assert_eq!(locked(&u(Some(true)), false), None);
        assert_eq!(locked(&u(Some(false)), false).as_deref(), Some(DEPENDENCY));
        assert_eq!(
            locked(&u(None), false).as_deref(),
            Some("Brokey cannot tell who installed this, so it leaves it alone.")
        );
        let mut no_facts = u(None);
        no_facts.linux = None;
        assert_eq!(locked(&no_facts, false).as_deref(), Some(OWNER_UNKNOWN));
    }

    #[test]
    fn the_deny_list_wins_even_for_an_explicit_install() {
        for name in [
            "NetworkManager.service",
            "NetworkManager-dispatcher.service",
            "systemd-networkd.service",
            "iwd.service",
            "wpa_supplicant.service",
            "connman.service",
            "display-manager.service",
            "sddm.service",
            "gdm.service",
            "lightdm.service",
            "ly.service",
            "dbus-broker.service",
            "polkit.service",
            "systemd-timesyncd.service",
            "pipewire.service",
            "wireplumber.service",
            "bluetooth.service",
            "cachyos-ksm.service",
            "systemd-tmpfiles-clean.timer",
        ] {
            let facts = LinuxFacts {
                explicit: Some(true),
                ..Default::default()
            };
            let kind = if name.ends_with(".timer") {
                StartupKind::Timer
            } else {
                StartupKind::SystemUnit
            };
            assert_eq!(
                locked(&unit(kind, name, facts), false).as_deref(),
                Some(
                    "Switching this off could leave you without a network, a login screen or sound."
                ),
                "{name}"
            );
        }
        for name in [
            "lyrics.service",
            "syncthing.service",
            "docker.service",
            "blueman.service",
        ] {
            assert!(!deny_listed(name), "{name}");
        }
    }

    #[test]
    fn a_policy_hold_locks_whatever_the_owner() {
        let mut r = kind_raw(StartupKind::StoreApp);
        r.policy_locked = true;
        assert_eq!(locked(&r, false).as_deref(), Some(POLICY_HOLDS));
    }
}
