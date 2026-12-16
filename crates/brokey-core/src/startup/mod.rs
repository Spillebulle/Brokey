//! Everything that starts by itself, read from both platforms and judged by
//! one set of pure rules.
//!
//! A reader (one per place an entry can live) produces [`Raw`]s and never
//! decides anything. [`assemble`] turns them into the entries the page draws:
//! the id, whether the system owns the entry, why it cannot be switched, and
//! the script behind an interpreter. Nothing here reads a file or runs a
//! program, so every rule is a fixture.

pub mod classify;
pub mod desktop;
pub mod linux;
pub mod report;
pub mod scripts;
pub mod switch;
pub mod units;
pub mod view;
pub mod windows;

use crate::cleanup::view::Hive;
use crate::{
    Picture, Platform, Scope, StartupEntry, StartupFact, StartupKind, StartupOwner, StartupWhen,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub use classify::{linux_system_own, locked, windows_own};
pub use desktop::{hidden_override, is_brokey_override, set_hidden};
pub use linux::{LinuxRoots, read_linux};
pub use scripts::{preview, script_of};
pub use view::{FixtureStartupView, StartupView};
#[cfg(windows)]
pub use windows::LiveStartupView;
pub use windows::{approved, read_windows};

/// What a Linux reader knows about an entry that the rules need.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinuxFacts {
    /// The distribution's presets enable this unit.
    pub preset_enabled: bool,
    /// An `/etc/xdg/autostart` entry that marks itself as part of the desktop:
    /// `X-GNOME-AutoRestart`, `X-KDE-autostart-phase` or an `OnlyShowIn`
    /// naming the desktop.
    pub desktop_component: bool,
    /// A user unit enabled for every user.
    pub global_user_unit: bool,
    /// The desktop is Plasma 6, where a script can be switched.
    pub plasma6: bool,
    /// The file that owns the entry, when it is not the one in `location`.
    pub owning_file: Option<PathBuf>,
    /// Whether the package that owns the unit was installed explicitly.
    /// `None` when the package manager could not say.
    pub explicit: Option<bool>,
    /// A sentence the reader gives for why this cannot be switched, which
    /// wins over every other reason: a masked unit, a Plasma session script.
    pub held: Option<String>,
    /// An autostart entry's `Icon=`, a theme name or a path.
    pub icon: Option<String>,
}

/// Where an entry is registered. Serialised only inside a switch's own
/// step, which the closed list checks against the machine again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Location {
    Registry {
        hive: Hive,
        key: String,
        value: String,
    },
    File(PathBuf),
    /// One script in a Group Policy `scripts.ini` or `psscripts.ini`, which
    /// can hold several: the file, its section (`Logon`, `Startup`) and the
    /// number before `CmdLine`.
    PolicyIni {
        file: PathBuf,
        section: String,
        index: u32,
    },
    Task(String),
    Service(String),
    StoreTask {
        family: String,
        task: String,
    },
    Unit {
        name: String,
        user: bool,
    },
}

/// What a reader gives: one entry as registered, before any judgement.
#[derive(Clone, Debug)]
pub struct Raw {
    pub kind: StartupKind,
    pub when: StartupWhen,
    pub scope: Scope,
    pub name: String,
    /// As registered, unexpanded.
    pub command: String,
    /// After expansion and split.
    pub program: Option<PathBuf>,
    pub args: Vec<String>,
    pub on: bool,
    pub location: Location,
    /// Authenticode subject of the program, Windows.
    pub signer: Option<String>,
    /// Version resource CompanyName, or `.desktop` or unit text.
    pub publisher: Option<String>,
    pub linux: Option<LinuxFacts>,
    /// Detail facts the reader knows.
    pub facts: Vec<StartupFact>,
    /// A policy holds this entry (a Store app disabled by policy): locked
    /// whoever the owner is.
    pub policy_locked: bool,
    /// Further programs the entry runs: a scheduled task's other actions.
    pub also: Vec<Action>,
}

/// One more program an entry runs, as `program`, `args` and `signer` are
/// for the first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Action {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub signer: Option<String>,
}

impl Raw {
    /// An entry that is on, with nothing else known. Readers fill in the rest.
    pub fn new(
        kind: StartupKind,
        when: StartupWhen,
        scope: Scope,
        name: impl Into<String>,
        command: impl Into<String>,
        location: Location,
    ) -> Raw {
        Raw {
            kind,
            when,
            scope,
            name: name.into(),
            command: command.into(),
            program: None,
            args: Vec::new(),
            on: true,
            location,
            signer: None,
            publisher: None,
            linux: None,
            facts: Vec::new(),
            policy_locked: false,
            also: Vec::new(),
        }
    }
}

fn kind_word(kind: StartupKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn hive_word(hive: Hive) -> &'static str {
    match hive {
        Hive::Hklm => "hklm",
        Hive::Hklm32 => "hklm32",
        Hive::Hkcu => "hkcu",
    }
}

/// The opaque id the page sends back: `<kind>:<location text>`. The same
/// for two reads of the same place. Registry names are case-insensitive, so
/// they are folded; a path is kept as written.
pub fn entry_id(kind: StartupKind, location: &Location) -> String {
    let text = match location {
        Location::Registry { hive, key, value } => format!(
            "{}\\{}\\{}",
            hive_word(*hive),
            key.to_lowercase(),
            value.to_lowercase()
        ),
        Location::File(path) => path.to_string_lossy().into_owned(),
        Location::PolicyIni {
            file,
            section,
            index,
        } => format!(
            "{}#{}{index}",
            file.to_string_lossy(),
            section.to_lowercase()
        ),
        Location::Task(path) => path.to_lowercase(),
        Location::Service(name) => name.to_lowercase(),
        Location::StoreTask { family, task } => {
            format!("{}\\{}", family.to_lowercase(), task.to_lowercase())
        }
        Location::Unit { name, user } => {
            format!("{}\\{name}", if *user { "user" } else { "system" })
        }
    };
    format!("{}:{text}", kind_word(kind))
}

/// Expand `%NAME%` as Windows does. `env` is asked with the name as written,
/// then upper case, then lower case, so a case-insensitive environment is not
/// required of the caller. A variable it does not know is left as written.
pub fn expand(s: &str, env: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => {
                let name = &after[..end];
                let found = env(name)
                    .or_else(|| env(&name.to_uppercase()))
                    .or_else(|| env(&name.to_lowercase()));
                match found {
                    Some(value) => out.push_str(&value),
                    None => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            _ => {
                // A lone percent sign, or `%%`: written as it is.
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Split a command line into program and arguments as Windows reads it: a
/// quoted program, or an unquoted one that may hold spaces. `exists` answers
/// whether a path names a file, so this stays pure.
pub fn split(command: &str, exists: &dyn Fn(&Path) -> bool) -> Option<(PathBuf, Vec<String>)> {
    crate::sources::windows::arp::read_command_line(command, &|p| exists(Path::new(p)))
        .map(|(program, args)| (PathBuf::from(program), args))
}

/// Finds the installed application and icon an entry belongs to.
pub type Owners<'a> = &'a dyn Fn(&Raw) -> Option<(StartupOwner, Option<Picture>)>;

/// Judge every raw entry and sort them by name, case-insensitively.
/// `owners` finds the installed application and icon for an entry. On
/// Windows "the system's own" is judged against `system_root`.
pub fn assemble(
    raws: Vec<Raw>,
    owners: Owners,
    platform: Platform,
    system_root: &Path,
) -> Vec<StartupEntry> {
    let root = system_root;
    let mut entries: Vec<StartupEntry> = raws
        .iter()
        .map(|raw| {
            let system = match platform {
                Platform::Windows => windows_own(raw, root),
                Platform::Linux => linux_system_own(raw),
            };
            let (owner, icon) = match owners(raw) {
                Some((owner, icon)) => (Some(owner), icon),
                None => (None, None),
            };
            StartupEntry {
                id: entry_id(raw.kind, &raw.location),
                name: raw.name.clone(),
                command: raw.command.clone(),
                kind: raw.kind,
                when: raw.when,
                scope: raw.scope,
                on: raw.on,
                system,
                locked: locked(raw, system),
                owner,
                icon,
                publisher: raw.publisher.clone(),
                script: raw
                    .program
                    .as_deref()
                    .and_then(|program| script_of(program, &raw.args)),
            }
        })
        .collect();
    entries.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    entries
}

/// The one entry with this id among `raws`, judged as [`assemble`] judges
/// it, with no owner: the planner and the closed list need its state and
/// whether it may be switched, not who installed it.
pub fn pick(
    raws: Vec<Raw>,
    id: &str,
    platform: Platform,
    system_root: &Path,
) -> Option<(Raw, StartupEntry)> {
    let raw = raws
        .into_iter()
        .find(|r| entry_id(r.kind, &r.location) == id)?;
    let entry = assemble(vec![raw.clone()], &|_| None, platform, system_root).pop()?;
    Some((raw, entry))
}

/// The kind an id names, from the word before its first colon.
pub fn kind_of(id: &str) -> Option<StartupKind> {
    let word = id.split_once(':')?.0;
    serde_json::from_value(serde_json::Value::String(word.to_string())).ok()
}

/// One entry, read again from this machine by its id: what the planner acts
/// on, never what the page last saw. `None` when it is no longer there.
/// The Windows folder is the one the system reports, never the
/// environment's.
pub fn read_entry(id: &str) -> crate::Result<Option<(Raw, StartupEntry)>> {
    #[cfg(windows)]
    {
        let view = LiveStartupView::new();
        let Some(root) = view.windows_folder() else {
            return Err(crate::Error::new(switch::NO_WINDOWS_FOLDER));
        };
        let focused = switch::Focused::new(&view, kind_of(id));
        let raws = read_windows(&focused, &mut Vec::new());
        Ok(pick(raws, id, Platform::Windows, &root))
    }
    #[cfg(unix)]
    {
        let Some(roots) = LinuxRoots::live() else {
            return Err(crate::Error::new(switch::NO_HOME));
        };
        let mut raws = read_linux(&roots, &mut Vec::new());
        switch::fill_explicit(&mut raws, &|p| switch::explicit_under(&roots.root, p));
        Ok(pick(raws, id, Platform::Linux, Path::new("/")))
    }
}

/// Where Brokey notes the entries it switched off on Linux, one id per
/// line: `$XDG_STATE_HOME/brokey/startup-off`, or
/// `~/.local/state/brokey/startup-off` when that is not set to a full path,
/// as the XDG specification says. A unit with no link is otherwise not
/// listed at all, so this is how one Brokey switched off stays on the page.
pub fn switched_off_record_path(home: &Path) -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".local").join("state"));
    state.join("brokey").join("startup-off")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_value(hive: Hive, value: &str) -> Location {
        Location::Registry {
            hive,
            key: "Software\\Microsoft\\Windows\\CurrentVersion\\Run".into(),
            value: value.into(),
        }
    }

    fn raw(name: &str) -> Raw {
        Raw::new(
            StartupKind::RunKey,
            StartupWhen::SignIn,
            Scope::User,
            name,
            "x.exe",
            run_value(Hive::Hkcu, name),
        )
    }

    #[test]
    fn the_id_is_stable_and_tells_the_hives_apart() {
        let a = entry_id(StartupKind::RunKey, &run_value(Hive::Hkcu, "Steam"));
        let b = entry_id(StartupKind::RunKey, &run_value(Hive::Hkcu, "steam"));
        let c = entry_id(StartupKind::RunKey, &run_value(Hive::Hklm, "Steam"));
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert!(a.starts_with("run_key:"));
    }

    #[test]
    fn expansion_is_case_insensitive_and_leaves_unknowns() {
        let env = |name: &str| match name {
            "PROGRAMFILES" | "ProgramFiles" => Some("C:\\Program Files".to_string()),
            _ => None,
        };
        assert_eq!(
            expand("\"%ProgramFiles%\\X\\x.exe\" --tray", &env),
            "\"C:\\Program Files\\X\\x.exe\" --tray"
        );
        assert_eq!(expand("%programfiles%\\a", &env), "C:\\Program Files\\a");
        assert_eq!(expand("%NOPE%\\a 100%", &env), "%NOPE%\\a 100%");
        assert_eq!(expand("%%", &env), "%%");
    }

    #[test]
    fn a_quoted_command_splits_into_program_and_arguments() {
        let (program, args) = split("\"C:\\Program Files\\X\\x.exe\" --tray", &|_| false).unwrap();
        assert_eq!(program, PathBuf::from("C:\\Program Files\\X\\x.exe"));
        assert_eq!(args, vec!["--tray"]);
    }

    #[test]
    fn an_unquoted_command_with_spaces_splits_at_the_exe() {
        let (program, args) = split("C:\\Program Files\\X\\x.exe /min", &|_| false).unwrap();
        assert_eq!(program, PathBuf::from("C:\\Program Files\\X\\x.exe"));
        assert_eq!(args, vec!["/min"]);
        assert!(split("   ", &|_| false).is_none());
    }

    #[test]
    fn assemble_sorts_by_name_without_regard_to_case() {
        let raws = vec![raw("zoom"), raw("Alpha"), raw("beta")];
        let entries = assemble(raws, &|_| None, Platform::Windows, Path::new("C:\\Windows"));
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "beta", "zoom"]);
    }

    #[test]
    fn assemble_fills_system_locked_script_and_owner() {
        let mut task = Raw::new(
            StartupKind::Task,
            StartupWhen::SignIn,
            Scope::Machine,
            "Defender",
            "x",
            Location::Task("\\Microsoft\\Windows\\Defender\\Scan".into()),
        );
        task.program = Some(PathBuf::from("C:\\Windows\\System32\\x.exe"));
        task.signer = Some("Microsoft Windows".into());
        let mut ps = raw("Script");
        ps.program = Some(PathBuf::from("powershell.exe"));
        ps.args = vec!["-File".into(), "C:\\x\\a.ps1".into()];
        let owner = StartupOwner {
            package: crate::PackageRef {
                source: crate::SourceKind::Arp,
                id: "x".into(),
            },
            name: "X".into(),
        };
        let owner_for = owner.clone();
        let owners = move |r: &Raw| (r.name == "Script").then(|| (owner_for.clone(), None));
        let entries = assemble(
            vec![task, ps],
            &owners,
            Platform::Windows,
            Path::new("C:\\Windows"),
        );
        assert!(entries[0].system);
        assert!(entries[0].locked.is_some());
        assert_eq!(entries[1].script, Some(PathBuf::from("C:\\x\\a.ps1")));
        assert_eq!(entries[1].owner, Some(owner));
        assert!(entries[1].locked.is_none());
    }

    #[test]
    fn the_system_root_is_the_one_given() {
        let mut svc = Raw::new(
            StartupKind::Service,
            StartupWhen::Boot,
            Scope::Machine,
            "S",
            "x",
            Location::Service("S".into()),
        );
        svc.program = Some(PathBuf::from("D:\\Win\\System32\\x.exe"));
        svc.signer = Some("CN=Microsoft Windows".into());
        let on_d = assemble(
            vec![svc.clone()],
            &|_| None,
            Platform::Windows,
            Path::new("D:\\Win"),
        );
        assert!(on_d[0].system);
        let on_c = assemble(
            vec![svc],
            &|_| None,
            Platform::Windows,
            Path::new("C:\\Windows"),
        );
        assert!(!on_c[0].system);
    }

    #[test]
    fn split_asks_the_caller_whether_a_file_exists() {
        let exists = |p: &Path| p == Path::new("D:\\My Apps\\run.exe");
        let (program, args) = split("D:\\My Apps\\run /x", &exists).unwrap();
        assert_eq!(program, PathBuf::from("D:\\My Apps\\run.exe"));
        assert_eq!(args, vec!["/x"]);
    }
}
