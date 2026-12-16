//! The Windows machine as the Startup page reads it: a read-only view.
//!
//! [`StartupView`] has no method that writes, which is what lets
//! [`super::windows::read_windows`] be proved to change nothing and be tested
//! against a JSON snapshot of a machine ([`FixtureStartupView`]). The trait
//! and its types compile on every OS; the live view is Windows only and sits
//! in `startup/windows.rs`.

use crate::cleanup::view::{Hive, Listed, ViewError};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The folders the readers need. `User` and `Common` are `shell:startup` and
/// `shell:common startup`; `Documents` is where the user's PowerShell
/// profiles live, wherever it has been moved to.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum StartupFolder {
    User,
    Common,
    Documents,
}

/// A registry value as far as the readers care.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegValue {
    Sz(String),
    ExpandSz(String),
    Binary(Vec<u8>),
    Dword(u32),
    Other,
}

impl RegValue {
    /// The text of a string value, expandable or not.
    pub fn text(&self) -> Option<&str> {
        match self {
            RegValue::Sz(s) | RegValue::ExpandSz(s) => Some(s),
            _ => None,
        }
    }
}

/// A program's version resource.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct VersionInfo {
    pub company: Option<String>,
    pub description: Option<String>,
    pub version: Option<String>,
}

/// A file's size and when it last changed.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct FileInfo {
    pub size: u64,
    /// Unix seconds, UTC.
    pub modified: Option<i64>,
}

/// One key under `HKLM\SYSTEM\CurrentControlSet\Services`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct ServiceInfo {
    /// The key's name.
    pub name: String,
    /// `DisplayName`, resolved when it is an `@file,-id` reference.
    pub display: Option<String>,
    pub description: Option<String>,
    /// `ImagePath` as registered.
    pub image: String,
    /// `Start`: 2 automatic, 3 manual, 4 disabled.
    pub start: u32,
    /// `DelayedAutostart` is 1.
    pub delayed: bool,
    /// `BrokeyStartWas`: what Brokey switched it off from.
    pub was: Option<String>,
    /// `ObjectName`, the account it runs as.
    pub account: Option<String>,
    /// `Type` has neither of the service bits (0x10, 0x20).
    pub is_driver: bool,
    /// `DependOnService`.
    pub depends_on: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TriggerKind {
    Logon,
    Boot,
    #[default]
    Other,
}

/// One enabled trigger of a task.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct TaskTrigger {
    pub kind: TriggerKind,
    /// The trigger's delay as the scheduler writes it, `PT30S`.
    pub delay: Option<String>,
}

/// One `Exec` action of a task.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct TaskAction {
    pub path: String,
    pub arguments: String,
}

/// A scheduled task as the Task Scheduler's COM interface gives it.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct TaskInfo {
    /// `\Vendor\Updater`.
    pub path: String,
    pub enabled: bool,
    /// The enabled triggers only.
    pub triggers: Vec<TaskTrigger>,
    /// The `Exec` actions only.
    pub actions: Vec<TaskAction>,
    pub author: Option<String>,
    pub run_as: Option<String>,
    /// Local time, `2026-12-16 09:30`, or `None` when it has never run.
    pub last_run: Option<String>,
    pub last_result: Option<i32>,
    /// Registered to run as the signed-in user.
    pub user_owned: bool,
}

/// One `windows.startupTask` in an installed package's manifest.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct StoreTask {
    pub family: String,
    pub task_id: String,
    /// The task's own `DisplayName`, when it is text rather than a resource.
    pub display_name: Option<String>,
    /// The package's display name.
    pub package_name: Option<String>,
    pub publisher: Option<String>,
    /// The executable, inside the package's folder.
    pub exe: Option<PathBuf>,
    /// The manifest's `Enabled`, which holds until the task has a `State`.
    pub default_enabled: bool,
}

/// Everything the Windows readers ask of the machine. Nothing here writes.
pub trait StartupView {
    fn values(&self, hive: Hive, key: &str) -> Result<Vec<(String, RegValue)>, ViewError>;
    fn subkeys(&self, hive: Hive, key: &str) -> Result<Vec<String>, ViewError>;
    fn folder(&self, which: StartupFolder) -> Option<PathBuf>;
    /// The files in a folder, as full paths.
    fn list(&self, dir: &Path) -> Result<Vec<PathBuf>, ViewError>;
    /// A shortcut's target and arguments.
    fn shortcut(&self, lnk: &Path) -> Option<(PathBuf, Vec<String>)>;
    /// A text file's first `max_lines` lines.
    fn read_text(&self, path: &Path, max_lines: usize) -> Option<String>;
    fn exists(&self, path: &Path) -> bool;
    /// The simple display name of whoever signed the file, for a file
    /// inside the Windows folder (as `classify::inside_system_root` judges
    /// it) whose signature verifies, embedded or through a catalogue. `None`
    /// anywhere else: there the signer decides nothing, and an unverified
    /// name must never be taken for Windows'.
    fn signer(&self, program: &Path) -> Option<String>;
    fn version_info(&self, program: &Path) -> Option<VersionInfo>;
    fn services(&self) -> Listed<ServiceInfo>;
    fn tasks(&self) -> Listed<TaskInfo>;
    fn store_tasks(&self) -> Listed<StoreTask>;
    fn env(&self, name: &str) -> Option<String>;
    /// A UTC FILETIME as the same instant in this machine's local time, so
    /// that every time the page shows is local, as the Task Scheduler's are.
    fn to_local(&self, utc_filetime: u64) -> Option<u64>;
    /// The Windows folder as the system reports it
    /// (`GetSystemWindowsDirectoryW`), never from the environment, which the
    /// user can change. Used for every judgement about Windows' own files.
    fn windows_folder(&self) -> Option<PathBuf>;
    /// A file's size and date, for a file that is there.
    fn file_info(&self, path: &Path) -> Option<FileInfo>;
    /// At most the first `max_bytes` of a file, as text, for a preview.
    fn read_head(&self, path: &Path, max_bytes: usize) -> Option<String>;
    /// Whether a process is running this program now, judged from the
    /// processes this user may ask about. `None` when that cannot be read.
    fn running(&self, program: &Path) -> Option<bool>;
}

/// A value in a snapshot. Binary is written as hex, so a `StartupApproved`
/// value reads as Task Manager's registry export does.
#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "snake_case")]
enum SnapValue {
    Sz(String),
    ExpandSz(String),
    Binary(String),
    Dword(u32),
}

impl SnapValue {
    fn value(&self) -> RegValue {
        match self {
            SnapValue::Sz(s) => RegValue::Sz(s.clone()),
            SnapValue::ExpandSz(s) => RegValue::ExpandSz(s.clone()),
            SnapValue::Dword(n) => RegValue::Dword(*n),
            SnapValue::Binary(hex) => {
                let digits: Vec<u8> = hex
                    .bytes()
                    .filter(u8::is_ascii_hexdigit)
                    .map(|c| (c as char).to_digit(16).unwrap_or(0) as u8)
                    .collect();
                RegValue::Binary(digits.chunks(2).map(|p| p[0] << 4 | p[1]).collect())
            }
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SnapKey {
    values: Vec<(String, SnapValue)>,
    subkeys: Vec<String>,
    unreadable: bool,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Snapshot {
    env: HashMap<String, String>,
    folders: HashMap<StartupFolder, String>,
    /// Hive to key path to the key.
    registry: HashMap<Hive, HashMap<String, SnapKey>>,
    /// Folder to the names of the files in it.
    dirs: HashMap<String, Vec<String>>,
    unreadable_dirs: Vec<String>,
    /// Shortcut path to target and arguments.
    shortcuts: HashMap<String, (String, Vec<String>)>,
    /// Text file path to its contents.
    files: HashMap<String, String>,
    /// Other paths that exist, such as programs.
    exists: Vec<String>,
    signers: HashMap<String, String>,
    versions: HashMap<String, VersionInfo>,
    services: Vec<ServiceInfo>,
    tasks: Vec<TaskInfo>,
    store_tasks: Vec<StoreTask>,
    unreadable_services: u32,
    unreadable_tasks: u32,
    unreadable_store_tasks: u32,
    /// Local time's offset from UTC, in minutes.
    utc_offset_minutes: i64,
    /// The Windows folder the system reports.
    windows: Option<String>,
    file_info: HashMap<String, FileInfo>,
    /// The programs running now.
    running: Vec<String>,
}

/// A Windows machine described in JSON, for tests.
pub struct FixtureStartupView {
    env: HashMap<String, String>,
    folders: HashMap<StartupFolder, String>,
    registry: HashMap<(Hive, String), SnapKey>,
    dirs: HashMap<String, Vec<String>>,
    unreadable_dirs: HashSet<String>,
    shortcuts: HashMap<String, (String, Vec<String>)>,
    files: HashMap<String, String>,
    exists: HashSet<String>,
    signers: HashMap<String, String>,
    versions: HashMap<String, VersionInfo>,
    services: Listed<ServiceInfo>,
    tasks: Listed<TaskInfo>,
    store_tasks: Listed<StoreTask>,
    utc_offset_minutes: i64,
    windows: Option<String>,
    file_info: HashMap<String, FileInfo>,
    running: HashSet<String>,
}

/// Windows paths and keys compare without regard to case or to which slash.
fn norm(path: &str) -> String {
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn norm_path(path: &Path) -> String {
    norm(&path.to_string_lossy())
}

fn keyed<V>(map: HashMap<String, V>) -> HashMap<String, V> {
    map.into_iter().map(|(k, v)| (norm(&k), v)).collect()
}

impl FixtureStartupView {
    /// Panics on a file that is not a snapshot: it is a test's own input.
    pub fn load(path: &Path) -> FixtureStartupView {
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
        Self::from_json(&text)
    }

    pub fn from_json(text: &str) -> FixtureStartupView {
        let snap: Snapshot =
            serde_json::from_str(text).unwrap_or_else(|e| panic!("bad snapshot: {e}"));
        let mut registry = HashMap::new();
        for (hive, keys) in snap.registry {
            for (path, key) in keys {
                registry.insert((hive, norm(&path)), key);
            }
        }
        FixtureStartupView {
            env: snap
                .env
                .into_iter()
                .map(|(k, v)| (k.to_lowercase(), v))
                .collect(),
            folders: snap.folders,
            registry,
            dirs: keyed(snap.dirs),
            unreadable_dirs: snap.unreadable_dirs.iter().map(|d| norm(d)).collect(),
            shortcuts: keyed(snap.shortcuts),
            files: keyed(snap.files),
            exists: snap.exists.iter().map(|p| norm(p)).collect(),
            signers: keyed(snap.signers),
            versions: keyed(snap.versions),
            services: Listed {
                items: snap.services,
                unreadable: snap.unreadable_services,
            },
            tasks: Listed {
                items: snap.tasks,
                unreadable: snap.unreadable_tasks,
            },
            store_tasks: Listed {
                items: snap.store_tasks,
                unreadable: snap.unreadable_store_tasks,
            },
            utc_offset_minutes: snap.utc_offset_minutes,
            windows: snap.windows,
            file_info: keyed(snap.file_info),
            running: snap.running.iter().map(|p| norm(p)).collect(),
        }
    }

    fn key(&self, hive: Hive, key: &str) -> Result<&SnapKey, ViewError> {
        match self.registry.get(&(hive, norm(key))) {
            Some(k) if k.unreadable => Err(ViewError::Unreadable(key.to_string())),
            Some(k) => Ok(k),
            None => Err(ViewError::Missing(key.to_string())),
        }
    }

    fn in_a_dir(&self, path: &str) -> bool {
        let Some((parent, name)) = path.rsplit_once('\\') else {
            return false;
        };
        self.dirs
            .get(parent)
            .is_some_and(|names| names.iter().any(|n| n.to_lowercase() == name))
    }
}

impl StartupView for FixtureStartupView {
    fn values(&self, hive: Hive, key: &str) -> Result<Vec<(String, RegValue)>, ViewError> {
        let key = self.key(hive, key)?;
        Ok(key
            .values
            .iter()
            .map(|(name, v)| (name.clone(), v.value()))
            .collect())
    }

    fn subkeys(&self, hive: Hive, key: &str) -> Result<Vec<String>, ViewError> {
        Ok(self.key(hive, key)?.subkeys.clone())
    }

    fn folder(&self, which: StartupFolder) -> Option<PathBuf> {
        self.folders.get(&which).map(PathBuf::from)
    }

    fn list(&self, dir: &Path) -> Result<Vec<PathBuf>, ViewError> {
        let key = norm_path(dir);
        if self.unreadable_dirs.contains(&key) {
            return Err(ViewError::Unreadable(dir.display().to_string()));
        }
        match self.dirs.get(&key) {
            Some(names) => Ok(names.iter().map(|n| dir.join(n)).collect()),
            None => Err(ViewError::Missing(dir.display().to_string())),
        }
    }

    fn shortcut(&self, lnk: &Path) -> Option<(PathBuf, Vec<String>)> {
        self.shortcuts
            .get(&norm_path(lnk))
            .map(|(target, args)| (PathBuf::from(target), args.clone()))
    }

    fn read_text(&self, path: &Path, max_lines: usize) -> Option<String> {
        self.files
            .get(&norm_path(path))
            .map(|t| t.lines().take(max_lines).collect::<Vec<_>>().join("\n"))
    }

    fn exists(&self, path: &Path) -> bool {
        let key = norm_path(path);
        self.exists.contains(&key) || self.files.contains_key(&key) || self.in_a_dir(&key)
    }

    fn signer(&self, program: &Path) -> Option<String> {
        self.signers.get(&norm_path(program)).cloned()
    }

    fn version_info(&self, program: &Path) -> Option<VersionInfo> {
        self.versions.get(&norm_path(program)).cloned()
    }

    fn services(&self) -> Listed<ServiceInfo> {
        self.services.clone()
    }

    fn tasks(&self) -> Listed<TaskInfo> {
        self.tasks.clone()
    }

    fn store_tasks(&self) -> Listed<StoreTask> {
        self.store_tasks.clone()
    }

    fn env(&self, name: &str) -> Option<String> {
        self.env.get(&name.to_lowercase()).cloned()
    }

    fn windows_folder(&self) -> Option<PathBuf> {
        self.windows.as_ref().map(PathBuf::from)
    }

    fn file_info(&self, path: &Path) -> Option<FileInfo> {
        self.file_info.get(&norm_path(path)).copied()
    }

    fn read_head(&self, path: &Path, max_bytes: usize) -> Option<String> {
        let text = self.files.get(&norm_path(path))?;
        let mut end = max_bytes.min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        Some(text[..end].to_string())
    }

    fn running(&self, program: &Path) -> Option<bool> {
        Some(self.running.contains(&norm_path(program)))
    }

    fn to_local(&self, utc_filetime: u64) -> Option<u64> {
        let shift = self.utc_offset_minutes * 60 * 10_000_000;
        u64::try_from(i128::from(utc_filetime) + i128::from(shift)).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_values_are_read_from_hex() {
        let v = SnapValue::Binary("03 00 00 00 cb ee".into()).value();
        assert_eq!(v, RegValue::Binary(vec![3, 0, 0, 0, 0xCB, 0xEE]));
    }

    #[test]
    fn keys_and_paths_ignore_case_and_slashes() {
        let view = FixtureStartupView::from_json(
            r#"{
                "registry": {"Hkcu": {"Software\\A": {"values": [["x", {"sz": "y"}]]}}},
                "dirs": {"C:\\S": ["a.lnk"]},
                "env": {"SystemRoot": "C:\\Windows"}
            }"#,
        );
        assert_eq!(
            view.values(Hive::Hkcu, "software/a").unwrap(),
            vec![("x".to_string(), RegValue::Sz("y".into()))]
        );
        assert!(matches!(
            view.values(Hive::Hklm, "Software\\A"),
            Err(ViewError::Missing(_))
        ));
        assert!(view.exists(Path::new("c:/s/A.LNK")));
        assert_eq!(view.env("SYSTEMROOT").as_deref(), Some("C:\\Windows"));
    }
}
