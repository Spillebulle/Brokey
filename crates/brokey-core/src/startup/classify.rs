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

/// Windows' own: a program inside the Windows folder signed by Microsoft, or
/// a task under `\Microsoft\Windows\`. Vendor services in `DriverStore`,
/// unsigned files in System32 and Microsoft's applications elsewhere (OneDrive,
/// Edge's updater) are the owner's.
pub fn windows_own(raw: &Raw, system_root: &Path) -> bool {
    if let Location::Task(path) = &raw.location
        && norm(path).starts_with("\\microsoft\\windows\\")
    {
        return true;
    }
    let Some(program) = &raw.program else {
        return false;
    };
    let program = norm(&program.to_string_lossy());
    let mut root = norm(&system_root.to_string_lossy());
    while root.ends_with('\\') {
        root.pop();
    }
    if root.is_empty() || !program.starts_with(&format!("{root}\\")) {
        return false;
    }
    if program.contains("\\system32\\driverstore\\") {
        return false;
    }
    raw.signer.as_ref().is_some_and(|signer| {
        let signer = signer.to_lowercase();
        signer.contains("microsoft windows") || signer.contains("microsoft corporation")
    })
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
