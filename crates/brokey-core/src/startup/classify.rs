//! Yours or the system's own, and whether an entry may be switched. Pure
//! functions of the entry and what the reader knew about the machine.

use super::{Location, Raw};
use crate::{Scope, StartupKind};
use std::path::{Path, PathBuf};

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
/// A service whose `LaunchProtected` is set: the service manager refuses to
/// change it, even for Administrator.
pub const PROTECTED_SERVICE: &str = "Windows protects this service, so it cannot be switched.";
/// A Store app's startup task. Its `State` value has not yet been shown to
/// be what Windows honours, so the switch is left to Settings until it has.
pub const STORE_APP: &str = "Switch this in Windows Settings, under Apps, then Startup.";
/// A unit its package ships already linked under `/usr/lib/systemd`:
/// `systemctl disable` removes only links in `/etc`, so it cannot switch it.
pub const VENDOR_LINK: &str =
    "Its package switches it on itself, so it cannot be switched off here.";

/// The folders that decide whether a program can be Windows' own, as the
/// system reports them (`GetSystemWindowsDirectoryW` and the known-folder
/// API), never from the environment, which the user can change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Places {
    /// The Windows folder. Empty when the system would not say, and then
    /// nothing lies inside it.
    pub windows: PathBuf,
    /// `FOLDERID_ProgramData`.
    pub program_data: Option<PathBuf>,
    /// `FOLDERID_ProgramFiles`.
    pub program_files: Option<PathBuf>,
}

impl Places {
    /// Only the Windows folder known.
    pub fn windows(root: &Path) -> Places {
        Places {
            windows: root.to_path_buf(),
            ..Places::default()
        }
    }

    /// Microsoft Defender's own folders. Its platform updates move its
    /// programs out of the Windows folder into ProgramData; every one of
    /// these needs Administrator to write.
    pub fn defender(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Some(data) = &self.program_data {
            out.push(data.join("Microsoft\\Windows Defender\\Platform"));
        }
        if let Some(files) = &self.program_files {
            out.push(files.join("Windows Defender"));
            out.push(files.join("Windows Defender Advanced Threat Protection"));
        }
        out
    }

    /// Whether `path` lies in one of Defender's folders.
    pub fn in_defender(&self, path: &Path) -> bool {
        self.defender()
            .iter()
            .any(|folder| inside_system_root(path, folder))
    }

    /// Whether a program's signer decides anything: inside the Windows
    /// folder or Defender's. The page and the live view both ask this, so a
    /// signature is verified exactly where it counts.
    pub fn signer_decides(&self, program: &Path) -> bool {
        inside_system_root(program, &self.windows) || self.in_defender(program)
    }
}

/// Normalise a Windows path for comparison: ASCII lower case, backslashes.
/// Only ASCII is folded, so a byte offset in the result is one in the
/// original, and a look-alike letter (the Kelvin sign) stays itself, as it
/// does to the file system.
fn norm(path: &str) -> String {
    path.to_ascii_lowercase().replace('/', "\\")
}

/// Folders inside the Windows folder that a standard user can write to, as
/// paths below it. A file in one is never Windows' own, whoever signed it.
/// The registration gate in [`windows_own`] is the boundary; this list is
/// defence in depth and is not expected to be complete.
pub const WRITABLE_UNDER_SYSTEM_ROOT: &[&str] = &[
    "temp",
    "tasks",
    "tracing",
    "debug",
    "registration\\crmlog",
    "system32\\tasks",
    "system32\\tasks_migrated",
    "syswow64\\tasks",
    "system32\\spool\\drivers\\color",
    "system32\\spool\\printers",
    "system32\\spool\\servers",
    "system32\\microsoft\\crypto\\rsa\\machinekeys",
    "syswow64\\microsoft\\crypto\\rsa\\machinekeys",
    "system32\\com\\dmp",
    "syswow64\\com\\dmp",
    "system32\\fxstmp",
    "syswow64\\fxstmp",
    "system32\\logfiles\\wmi",
];

/// An 8.3 alias such as `PROGRA~1`: a tilde followed by a digit. It may
/// name any folder, so a path holding one is never judged inside.
fn short_alias(part: &str) -> bool {
    part.as_bytes()
        .windows(2)
        .any(|w| w[0] == b'~' && w[1].is_ascii_digit())
}

/// A path made comparable: ASCII lower case, backslashes, quotes and a
/// `\\?\` prefix gone, each component without the trailing dots and spaces
/// Windows ignores, `.` and `..` resolved. `None` for one that cannot be
/// judged: relative, carrying a stream name (`x.exe:ads`) or an 8.3 alias.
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
        let part = match part {
            "." | ".." => part,
            other => other.trim_end_matches(['.', ' ']),
        };
        if short_alias(part) {
            return None;
        }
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

/// Where a path starts in a word, found with ASCII tests on the word's own
/// bytes: `C:\x\a.dll,Entry`, `/i:C:\x\a.sct`, `\\server\share`.
fn path_start(word: &str) -> Option<usize> {
    let b = word.as_bytes();
    (0..b.len()).find(|&i| {
        (b[i].is_ascii_alphabetic()
            && b.get(i + 1) == Some(&b':')
            && matches!(b.get(i + 2), Some(b'\\' | b'/')))
            || (matches!(b[i], b'\\' | b'/') && matches!(b.get(i + 1), Some(b'\\' | b'/')))
    })
}

/// Whether a bare word names a file: a name with an extension.
fn names_file(word: &str) -> bool {
    let name = word.split(',').next().unwrap_or(word);
    word.contains('\\')
        || word.contains('/')
        || name.rsplit_once('.').is_some_and(|(stem, ext)| {
            !stem.is_empty()
                && (1..=4).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
                && ext.chars().any(|c| c.is_ascii_alphabetic())
        })
}

/// Whether a host's arguments keep it inside Windows' own files: every
/// argument that names a file names one in the Windows folder proper. An
/// interpreter's bare word may be inline code, and a module given to
/// `rundll32` or `regsvr32` without a path is loaded from wherever it is
/// found, so neither is accepted. The reader has already written a module
/// that exists in System32 out as its full path.
fn host_arguments_are_windows(program: &Path, args: &[String], root: &Path) -> bool {
    let text = program.to_string_lossy();
    let interpreter = super::scripts::is_interpreter(&text);
    let stem = super::scripts::file_stem(&text);
    let mut modules_left = match stem.as_str() {
        "rundll32" => 1,
        "regsvr32" => usize::MAX,
        _ => 0,
    };
    for word in super::scripts::words(&args.join(" ")) {
        let mut word = word.trim().to_string();
        if word.is_empty() {
            continue;
        }
        if word.starts_with('-') || word.starts_with('/') {
            // A flag with a value attached is judged by its value:
            // `/i:evil`, `-Command:...`, and cmd's `/ccalc`.
            let flag = &word[1..];
            let attached = match flag.find([':', '=']) {
                Some(at) => Some(flag[at + 1..].to_string()),
                None if stem == "cmd"
                    && flag.len() > 1
                    && matches!(flag.as_bytes()[0].to_ascii_lowercase(), b'c' | b'k' | b'r') =>
                {
                    Some(flag[1..].to_string())
                }
                None => None,
            };
            match attached {
                Some(value) if !value.trim().is_empty() => word = value.trim().to_string(),
                _ => {
                    if flag.contains('\\') || flag.contains('/') {
                        return false;
                    }
                    continue;
                }
            }
        }
        if let Some(start) = path_start(&word) {
            let path = word[start..].split([',', '"', ';']).next().unwrap_or("");
            if !in_windows_proper(Path::new(path), root) {
                return false;
            }
            modules_left = modules_left.saturating_sub(1);
            continue;
        }
        // A bare word: a module or file found relative to wherever it runs,
        // or, for an interpreter, code. None of them is Windows' own.
        if modules_left > 0 || names_file(&word) || interpreter {
            return false;
        }
    }
    true
}

/// Whether a program and its arguments are Windows' own files: inside the
/// Windows folder proper or Defender's folders, verified as signed by
/// Microsoft, and, for a host, told to run only Windows' own files too.
fn program_is_windows(
    program: &Path,
    args: &[String],
    signer: Option<&str>,
    places: &Places,
) -> bool {
    let root = places.windows.as_path();
    if !in_windows_proper(program, root) && !places.in_defender(program) {
        return false;
    }
    let signed = signer.is_some_and(|signer| {
        let signer = signer.to_lowercase();
        signer.contains("microsoft windows") || signer.contains("microsoft corporation")
    });
    signed && (!is_host(program, args) || host_arguments_are_windows(program, args, root))
}

/// Windows' own, decided first by who can write the registration.
///
/// **The gate.** An entry can be Windows' own only if writing its
/// registration needs Administrator. Whatever the user can register, the
/// user (or anything running as the user) can point at a Microsoft-signed
/// program in System32 with arguments of its choosing, and an entry judged
/// Windows' own is hidden and locked, which is where such a thing would
/// want to be. So these are never Windows' own, whatever they run:
/// everything in the user's scope (HKCU `Run`, `RunOnce`, Command Processor
/// `AutoRun` and policy scripts, the user's Startup folder, PowerShell
/// profiles in Documents, tasks the user owns), every Store app's startup
/// task (registered per user), and every task outside `\Microsoft\Windows\`.
/// What may be Windows' own: `HKLM` entries, the common Startup folder,
/// services, `HKLM` Winlogon, machine policy scripts and tasks under
/// `\Microsoft\Windows\`. Malware with Administrator rights is out of scope:
/// it can hide from anything.
///
/// **Then the programs**, as defence in depth: every program the entry runs
/// lies inside the Windows folder, outside its user-writable parts and
/// `DriverStore`, is verified as signed by Microsoft, and, if it is a host
/// (an interpreter, `rundll32`, `regsvr32`, `msiexec`, `conhost`, `explorer`
/// with arguments), is told to run only Windows' own files. A task under
/// `\Microsoft\Windows\` that starts no program (a COM handler) passes on
/// its registration alone. Microsoft Defender's folders (see
/// [`Places::defender`]) count as the Windows folder proper, since Defender's
/// platform updates move its services there and only Administrator can write
/// them. Microsoft's other applications outside the Windows folder
/// (OneDrive, Edge's updater, Office) are the owner's.
pub fn windows_own(raw: &Raw, places: &Places) -> bool {
    if raw.scope != Scope::Machine {
        return false;
    }
    let windows_task = match &raw.location {
        Location::StoreTask { .. } => return false,
        Location::Task(path) if norm(path).starts_with("\\microsoft\\windows\\") => true,
        Location::Task(_) => return false,
        _ => false,
    };
    let Some(program) = &raw.program else {
        return windows_task && raw.also.is_empty();
    };
    program_is_windows(program, &raw.args, raw.signer.as_deref(), places)
        && raw
            .also
            .iter()
            .all(|a| program_is_windows(&a.program, &a.args, a.signer.as_deref(), places))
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
    // A link the package ships stays whatever `systemctl disable` does, so
    // even an `/etc` link beside it would leave the unit on.
    if matches!(raw.kind, StartupKind::SystemUnit | StartupKind::Timer)
        && raw.linux.as_ref().is_some_and(|l| l.vendor_link)
    {
        return Some(VENDOR_LINK.to_string());
    }
    if raw.kind == StartupKind::Service && raw.launch_protected {
        return Some(PROTECTED_SERVICE.to_string());
    }
    if system {
        return Some(SYSTEM_OWN.to_string());
    }
    if raw.policy_locked {
        return Some(POLICY_HOLDS.to_string());
    }
    if raw.kind == StartupKind::StoreApp {
        return Some(STORE_APP.to_string());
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

    fn places() -> Places {
        Places {
            windows: PathBuf::from(ROOT),
            program_data: Some(PathBuf::from("C:\\ProgramData")),
            program_files: Some(PathBuf::from("C:\\Program Files")),
        }
    }

    const MSMPENG: &str =
        "C:\\ProgramData\\Microsoft\\Windows Defender\\Platform\\4.18.26110.10-0\\MsMpEng.exe";

    #[test]
    fn defenders_signed_programs_are_windows_own() {
        let ms = Some("CN=Microsoft Windows Publisher, O=Microsoft Corporation");
        assert!(own(MSMPENG, ms));
        assert!(own(
            "C:\\Program Files\\Windows Defender Advanced Threat Protection\\MsSense.exe",
            ms
        ));
        // Unsigned, or signed by someone else, in the same folder.
        assert!(!own(MSMPENG, None));
        assert!(!own(MSMPENG, Some("CN=Contoso")));
        // Elsewhere in ProgramData, or a look-alike folder beside it.
        assert!(!own("C:\\ProgramData\\Microsoft\\Other\\MsMpEng.exe", ms));
        assert!(!own(
            "C:\\ProgramData\\Microsoft\\Windows Defender\\PlatformX\\MsMpEng.exe",
            ms
        ));
        // ProgramData is the one the system reports, not a guess.
        let mut moved = places();
        moved.program_data = Some(PathBuf::from("D:\\Data"));
        assert!(!windows_own(&win(MSMPENG, ms), &moved));
        let unknown = Places::windows(Path::new(ROOT));
        assert!(!windows_own(&win(MSMPENG, ms), &unknown));
        assert!(places().signer_decides(Path::new(MSMPENG)));
        assert!(!unknown.signer_decides(Path::new(MSMPENG)));
    }

    #[test]
    fn a_user_registration_pointing_into_defender_is_yours() {
        let mut r = run_entry(Hive::Hkcu);
        r.program = Some(PathBuf::from(MSMPENG));
        r.command = MSMPENG.to_string();
        r.signer = Some("Microsoft Windows".into());
        assert!(!windows_own(&r, &places()));
        r.scope = Scope::Machine;
        r.location = Location::Registry {
            hive: Hive::Hklm,
            key: "Software\\Microsoft\\Windows\\CurrentVersion\\Run".into(),
            value: "SecurityHealth".into(),
        };
        assert!(windows_own(&r, &places()));
    }

    #[test]
    fn a_launch_protected_service_is_locked_whoever_owns_it() {
        let mut r = win("C:\\Program Files\\Vendor AV\\av.exe", None);
        assert!(!windows_own(&r, &places()));
        assert_eq!(locked(&r, false), None);
        r.launch_protected = true;
        assert_eq!(locked(&r, false).as_deref(), Some(PROTECTED_SERVICE));
        // Only a service carries it.
        let mut run = kind_raw(StartupKind::RunKey);
        run.launch_protected = true;
        assert_eq!(locked(&run, false), None);
    }

    #[test]
    fn a_store_app_is_locked_and_points_to_settings() {
        let r = kind_raw(StartupKind::StoreApp);
        assert_eq!(locked(&r, false).as_deref(), Some(STORE_APP));
        assert_eq!(locked(&kind_raw(StartupKind::RunKey), false), None);
    }

    #[test]
    fn a_unit_its_package_links_is_locked_and_one_linked_in_etc_is_not() {
        let facts = |vendor_link| LinuxFacts {
            explicit: Some(true),
            vendor_link,
            ..Default::default()
        };
        for kind in [StartupKind::SystemUnit, StartupKind::Timer] {
            assert_eq!(
                locked(&unit(kind, "man-db.timer", facts(true)), false).as_deref(),
                Some(VENDOR_LINK)
            );
            assert_eq!(
                locked(&unit(kind, "man-db.timer", facts(false)), false),
                None
            );
        }
    }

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
        windows_own(&win(program, signer), &places())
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
        windows_own(&r, &places())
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
            &places()
        ));
        assert!(!windows_own(&task("\\Microsoft\\Teams\\Update"), &places()));
        assert!(!windows_own(&task("\\Vendor\\Update"), &places()));
    }

    const HEALTH: &str = "C:\\Windows\\System32\\SecurityHealthSystray.exe";

    fn run_entry(hive: Hive) -> Raw {
        let scope = if hive == Hive::Hkcu {
            Scope::User
        } else {
            Scope::Machine
        };
        let mut r = Raw::new(
            StartupKind::RunKey,
            StartupWhen::SignIn,
            scope,
            "SecurityHealth",
            HEALTH,
            Location::Registry {
                hive,
                key: "Software\\Microsoft\\Windows\\CurrentVersion\\Run".into(),
                value: "SecurityHealth".into(),
            },
        );
        r.program = Some(PathBuf::from(HEALTH));
        r.signer = Some("Microsoft Windows".into());
        r
    }

    #[test]
    fn what_the_user_can_register_is_never_windows_own() {
        let root = &places();
        assert!(!windows_own(&run_entry(Hive::Hkcu), root));
        assert!(windows_own(&run_entry(Hive::Hklm), root));
        // A task the user owns, outside \Microsoft\Windows\, running a
        // Microsoft-signed System32 program.
        let mut task = Raw::new(
            StartupKind::Task,
            StartupWhen::SignIn,
            Scope::User,
            "t",
            HEALTH,
            Location::Task("\\Updater".into()),
        );
        task.program = Some(PathBuf::from(HEALTH));
        task.signer = Some("Microsoft Windows".into());
        assert!(!windows_own(&task, root));
        task.scope = Scope::Machine;
        assert!(!windows_own(&task, root), "outside \\Microsoft\\Windows\\");
        task.location = Location::Task("\\Microsoft\\Windows\\X\\Y".into());
        assert!(windows_own(&task, root));
        task.scope = Scope::User;
        assert!(!windows_own(&task, root), "the user's own, even there");
        let mut store = run_entry(Hive::Hklm);
        store.location = Location::StoreTask {
            family: "f".into(),
            task: "t".into(),
        };
        assert!(!windows_own(&store, root));
    }

    #[test]
    fn a_task_is_windows_own_only_if_every_action_is() {
        let mut task = Raw::new(
            StartupKind::Task,
            StartupWhen::SignIn,
            Scope::Machine,
            "t",
            HEALTH,
            Location::Task("\\Microsoft\\Windows\\X\\Y".into()),
        );
        task.program = Some(PathBuf::from(HEALTH));
        task.signer = Some("Microsoft Windows".into());
        assert!(windows_own(&task, &places()));
        task.also.push(super::super::Action {
            program: PathBuf::from("C:\\Users\\x\\evil.exe"),
            args: Vec::new(),
            signer: None,
        });
        assert!(!windows_own(&task, &places()));
    }

    #[test]
    fn non_ascii_words_neither_panic_nor_pass() {
        let rundll = "C:\\Windows\\System32\\rundll32.exe";
        assert!(!own_with(rundll, &["\u{212A}c:\\x"]));
        assert!(!own_with(rundll, &["İ"]));
        let ps = "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe";
        assert!(!own_with(ps, &["-File", "C:\\Users\\\u{212A}\\a.ps1"]));
        // The Kelvin sign is not a K to the file system, so it is not one here.
        assert!(!inside_system_root(
            Path::new("C:\\Windows\\Tas\u{212A}s\\x.exe"),
            Path::new("C:\\Windows\\Tasks")
        ));
    }

    #[test]
    fn trailing_dots_and_short_names_do_not_get_past_the_lists() {
        let ms = Some("Microsoft Windows");
        assert!(!own("C:\\Windows\\Temp.\\x.exe", ms));
        assert!(!own("C:\\Windows\\Temp. .\\x.exe", ms));
        assert!(!own("C:\\Windows\\System32\\Tasks \\x.exe", ms));
        assert!(!own("C:\\Windows\\TEMP~1\\x.exe", ms));
        assert!(!own("C:\\Windows\\SYSTEM~1\\x.exe", ms));
        assert!(!inside_system_root(
            Path::new("C:\\WINDOW~1\\System32\\x.exe"),
            Path::new(ROOT)
        ));
        assert!(!own("C:\\Windows\\System32\\FxsTmp\\x.exe", ms));
        assert!(!own("C:\\Windows\\System32\\spool\\PRINTERS\\x.exe", ms));
        assert!(!own("C:\\Windows\\System32\\Tasks_Migrated\\x.exe", ms));
        assert!(!own("C:\\Windows\\System32\\LogFiles\\WMI\\x.exe", ms));
    }

    #[test]
    fn attached_flag_values_and_bare_modules_are_judged() {
        let rundll = "C:\\Windows\\System32\\rundll32.exe";
        assert!(!own_with(rundll, &["evil,Run"]));
        assert!(!own_with(rundll, &["shell32.dll,Control_RunDLL"]));
        assert!(own_with(
            rundll,
            &[
                "/d",
                "C:\\Windows\\System32\\acproxy.dll,PerformAutochkOperations"
            ]
        ));
        // After the module, rundll32's own parameters are its business.
        assert!(own_with(
            rundll,
            &["C:\\Windows\\System32\\x.dll,Run", "1", "2"]
        ));
        let cmd = "C:\\Windows\\System32\\cmd.exe";
        assert!(!own_with(cmd, &["/ccalc"]));
        assert!(!own_with(cmd, &["/c", "calc"]));
        assert!(own_with(cmd, &["/c", "C:\\Windows\\System32\\a.cmd"]));
        let ps = "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe";
        assert!(!own_with(ps, &["-Command:iex"]));
        assert!(!own_with(
            "C:\\Windows\\System32\\regsvr32.exe",
            &["/i:evil", "C:\\Windows\\System32\\scrobj.dll"]
        ));
        assert!(!own_with(
            "C:\\Windows\\System32\\regsvr32.exe",
            &["/s", "scrobj.dll"]
        ));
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
