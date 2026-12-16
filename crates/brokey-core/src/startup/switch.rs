//! Switching a startup entry off and on.
//!
//! The page sends an entry's id and nothing else. [`plan`] reads the entry
//! again by that id and builds the step from what it reads, so whatever the
//! page sends can only name an entry that is on the machine now.
//!
//! On Windows, and for Linux autostart files, the step is Brokey's own
//! [`STARTUP`], carrying a [`SwitchPayload`]. Its rule is [`check`], asked
//! twice as the cleanup's are: by the closed list before the plan runs, and
//! again by [`apply`] immediately before it writes. Both read the entry
//! from the live machine by its id and judge it with the same
//! [`windows_own`] and [`locked`] the page was drawn with, so a step that
//! reached the helper some other way still names only an entry Brokey would
//! have offered to switch. What may be written, and nothing else:
//!
//! - a `StartupApproved` value under `Run`, `Run32` or `StartupFolder`, in
//!   `HKCU` as the user or in `HKLM` as Administrator, exactly as Task
//!   Manager writes it: 12 bytes, [`approved_value`];
//! - a scheduled task's enabled bit, as the user for the user's own task and
//!   otherwise as Administrator, never under `\Microsoft\Windows\`;
//! - a service's start type between automatic and manual, as Administrator,
//!   never for Windows' own service or a driver, with what it was kept in
//!   `BrokeyStartWas` ([`service_change`]);
//! - a Store app's startup task `State`, as the user;
//! - on Linux, an autostart file in the user's own folder, as the user.
//!
//! Linux units are commands: `systemctl --user` as the user, and
//! `systemctl enable|disable` through the helper, whose closed list asks
//! [`unit_may_switch`] the same question the page was drawn with.

mod linux;
#[cfg(windows)]
mod live;
#[cfg(test)]
mod tests;

#[cfg(unix)]
pub use linux::explicit_under;
pub use linux::{
    FileWrite, apply_linux, check_linux, fill_explicit, is_unit_name, record_switch,
    unit_may_switch,
};

use super::view::{
    Broad, FileInfo, RegValue, ServiceInfo, StartupFolder, StartupView, StoreTask, TaskInfo,
    VersionInfo,
};
use super::{Location, Raw, entry_id, locked, read_windows, windows_own};
use crate::cleanup::internal::STARTUP;
use crate::cleanup::view::{Hive, Listed, ViewError};
use crate::model::{Command, Op, Plan, Step};
use crate::{Scope, SourceKind, StartupEntry, StartupKind};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The planner's answer for an entry that is gone, or is already in the
/// state asked for: the list was stale.
pub use super::report::CHANGED;
/// A switch is a plan of its own, so that its read-again is the last word.
pub const STARTUP_ALONE: &str = "Switching a startup entry is a change of its own. Switch it first, then make the other \
     changes.";
pub const NO_WINDOWS_FOLDER: &str =
    "Windows did not say where its own folder is, so Brokey switches nothing. Try again.";
pub const NO_HOME: &str = "Brokey could not tell where your home folder is, so it switches nothing. Sign in again and \
     try again.";
pub const NOT_SWITCHABLE: &str = "Brokey cannot switch this kind of entry.";

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// What [`STARTUP`] carries: the entry's id, and where and what it is, which
/// must agree with each other and with the machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwitchPayload {
    pub id: String,
    pub on: bool,
    pub location: Location,
    pub kind: StartupKind,
}

/// "Switching off Steam".
pub fn title(name: &str, on: bool) -> String {
    format!("Switching {} {name}", word(on))
}

fn word(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// The closing sentence for a plan that only switched one entry: "Switched
/// off Steam.", with the name taken from the step's own title.
pub fn summary(plan: &Plan) -> Option<String> {
    let [Op::Startup { on, .. }] = plan.ops.as_slice() else {
        return None;
    };
    let name = plan.steps.first()?.title.strip_prefix(&title("", *on))?;
    let name = name.trim_end_matches('.');
    (!name.is_empty()).then(|| format!("Switched {} {name}.", word(*on)))
}

/// What the planner asks for the entry as it is now: the raw entry and how
/// it is judged, or `None` when it is no longer there.
pub type Fresh<'a> = &'a dyn Fn(&str) -> crate::Result<Option<(Raw, StartupEntry)>>;

/// The steps that switch entry `id` on or off. The entry is read again
/// through `fresh` and the step is built from that, never from the page.
pub fn plan(id: &str, on: bool, fresh: Fresh) -> crate::Result<Vec<Step>> {
    let Some((raw, entry)) = fresh(id)? else {
        return Err(crate::Error::new(CHANGED));
    };
    if entry.on == on {
        return Err(crate::Error::new(CHANGED));
    }
    if let Some(why) = entry.locked {
        return Err(crate::Error::new(why));
    }
    let title = title(&entry.name, on);
    let verb = if on { "enable" } else { "disable" };
    let step = match (&raw.kind, &raw.location) {
        (
            StartupKind::RunKey
            | StartupKind::StartupFolder
            | StartupKind::StoreApp
            | StartupKind::Task
            | StartupKind::Service,
            _,
        ) => internal_step(&raw, &entry, on, title, SourceKind::Arp),
        (StartupKind::Autostart | StartupKind::KdeScript, Location::File(_)) => {
            internal_step(&raw, &entry, on, title, linux_source())
        }
        (StartupKind::UserUnit, Location::Unit { name, user: true }) if is_unit_name(name) => {
            command_step(title, &["--user", verb, name], false)
        }
        (StartupKind::SystemUnit | StartupKind::Timer, Location::Unit { name, user: false }) => {
            command_step(title, &[verb, name], true)
        }
        _ => return Err(crate::Error::new(NOT_SWITCHABLE)),
    };
    Ok(vec![step])
}

/// Steps need a source and a switch has none of its own. Nothing reads it
/// for these steps: the closed list asks Brokey's own steps and `systemctl`
/// their own questions whatever source they claim.
fn linux_source() -> SourceKind {
    SourceKind::Pacman
}

fn internal_step(
    raw: &Raw,
    entry: &StartupEntry,
    on: bool,
    title: String,
    source: SourceKind,
) -> Step {
    let payload = SwitchPayload {
        id: entry.id.clone(),
        on,
        location: raw.location.clone(),
        kind: raw.kind,
    };
    Step {
        source,
        title,
        command: Command {
            program: STARTUP.to_string(),
            args: vec![serde_json::to_string(&payload).unwrap_or_default()],
            env: Vec::new(),
            cwd: None,
        },
        needs_root: needs_root(raw),
        weight: 1,
    }
}

fn command_step(title: String, args: &[&str], root: bool) -> Step {
    Step {
        source: linux_source(),
        title,
        command: Command {
            program: "systemctl".to_string(),
            args: args.iter().map(|a| a.to_string()).collect(),
            env: Vec::new(),
            cwd: None,
        },
        needs_root: root,
        weight: 1,
    }
}

/// Whether switching this entry needs Administrator: everything registered
/// for the machine on Windows. A Linux autostart file is always switched in
/// the user's own folder.
fn needs_root(raw: &Raw) -> bool {
    match (&raw.kind, &raw.location) {
        (_, Location::Registry { hive, .. }) => *hive != Hive::Hkcu,
        (StartupKind::StartupFolder | StartupKind::Task, _) => raw.scope == Scope::Machine,
        (StartupKind::Service, _) => true,
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// The rule, on Windows

fn refuse(why: &str) -> String {
    format!(
        "Brokey refused to switch this entry, because {why}. Read the list again and switch it \
         from there."
    )
}

fn same_path(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    n(a) == n(b)
}

/// Whether a step may switch this entry on Windows, as Administrator when
/// `as_root`. See the module's description for what that admits.
pub fn check(p: &SwitchPayload, view: &dyn StartupView, as_root: bool) -> Result<(), String> {
    verify(p, view, as_root).map(|_| ())
}

/// Which entries may be written at all, and whether the place itself says
/// it needs Administrator (`None` for a task, which says by how it is
/// registered). Asked of the payload, and again of the entry as it is read
/// back, whose names are the ones written.
fn shape(
    kind: StartupKind,
    location: &Location,
    view: &dyn StartupView,
) -> Result<Option<bool>, String> {
    match (kind, location) {
        (StartupKind::RunKey, Location::Registry { hive, key, .. })
            if key.eq_ignore_ascii_case(RUN) =>
        {
            Ok(Some(*hive != Hive::Hkcu))
        }
        (StartupKind::StartupFolder, Location::File(path)) => {
            let parent = path.parent().unwrap_or(Path::new(""));
            let is = |which| view.folder(which).is_some_and(|f| same_path(&f, parent));
            if is(StartupFolder::User) {
                Ok(Some(false))
            } else if is(StartupFolder::Common) {
                Ok(Some(true))
            } else {
                Err(refuse("the file is not in a Startup folder"))
            }
        }
        (StartupKind::StoreApp, Location::StoreTask { .. }) => Ok(Some(false)),
        (StartupKind::Task, Location::Task(path)) => {
            if path.to_lowercase().starts_with("\\microsoft\\windows\\") {
                return Err(refuse("Windows' own tasks are never switched"));
            }
            Ok(None)
        }
        (StartupKind::Service, Location::Service(name)) => {
            if view
                .services()
                .items
                .iter()
                .any(|s| s.name.eq_ignore_ascii_case(name) && s.is_driver)
            {
                return Err(refuse("it is a driver, and drivers are never switched"));
            }
            Ok(Some(true))
        }
        _ => Err(refuse(
            "only Run entries, Startup folder items, Store apps, scheduled tasks and services \
             are switched on Windows",
        )),
    }
}

/// [`check`], answering the entry as it was read back. Every name a write
/// uses comes from that entry, never from the payload: an id folds case, so
/// a payload spelt differently still names the same entry, and only the
/// machine's own spelling is written.
fn verify(p: &SwitchPayload, view: &dyn StartupView, as_root: bool) -> Result<Raw, String> {
    if entry_id(p.kind, &p.location) != p.id {
        return Err(refuse("its id does not match where it says it is"));
    }
    shape(p.kind, &p.location, view)?;
    if view.windows_folder().is_none() {
        return Err(NO_WINDOWS_FOLDER.to_string());
    }
    let places = view.places();
    let raws = read_windows(&Focused::new(view, Some(p.kind)), &mut Vec::new());
    let Some(raw) = raws
        .into_iter()
        .find(|r| r.kind == p.kind && entry_id(r.kind, &r.location) == p.id)
    else {
        return Err(refuse("it is not on this machine any more"));
    };
    // A task is the user's own or not by how it is registered.
    let root = shape(raw.kind, &raw.location, view)?.unwrap_or(raw.scope == Scope::Machine);
    if root && !as_root {
        return Err(refuse("it belongs to the machine and needs Administrator"));
    }
    if !root && as_root {
        return Err(refuse("it is yours and is only ever switched as you"));
    }
    let system = windows_own(&raw, &places);
    if let Some(why) = locked(&raw, system) {
        return Err(why);
    }
    Ok(raw)
}

/// What a switch writes to the machine. The live one is Windows' registry,
/// Task Scheduler and service manager, or the files of a Linux home; a test
/// records what it is asked.
pub trait StartupWrite {
    /// One `StartupApproved` value: `key` is `Run`, `Run32` or
    /// `StartupFolder` under `hive`'s `StartupApproved`.
    fn set_approved(
        &mut self,
        hive: Hive,
        key: &str,
        value: &str,
        bytes: [u8; 12],
    ) -> Result<(), String>;
    fn set_task(&mut self, path: &str, on: bool) -> Result<(), String>;
    /// `Start` and `BrokeyStartWas`, by [`service_change`].
    fn set_service(&mut self, name: &str, on: bool) -> Result<(), String>;
    fn set_store_task(&mut self, family: &str, task: &str, on: bool) -> Result<(), String>;
    /// Write a file whole, or delete it when `text` is `None`.
    fn write_file(&mut self, path: &Path, text: Option<&str>) -> Result<(), String>;
}

/// A `StartupApproved` value as Task Manager writes it: `02` for on or `03`
/// for off, three zero bytes, then the FILETIME it was switched off, which is
/// zero when on.
pub fn approved_value(on: bool, filetime: u64) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[0] = if on { 0x02 } else { 0x03 };
    if !on {
        out[4..].copy_from_slice(&filetime.to_le_bytes());
    }
    out
}

/// Now, as a UTC FILETIME.
pub fn filetime_now() -> u64 {
    const UNIX_EPOCH_AS_FILETIME: u64 = 116_444_736_000_000_000;
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    UNIX_EPOCH_AS_FILETIME + (since.as_nanos() / 100) as u64
}

/// What a service's key becomes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceChange {
    pub start: u32,
    /// `DelayedAutostart`, or `None` to leave it.
    pub delayed: Option<bool>,
    /// `BrokeyStartWas`, or `None` to delete it.
    pub was: Option<String>,
}

/// Off: automatic, or delayed automatic, becomes Manual (3), never Disabled,
/// and what it was is kept as `"2"` or `"2-delayed"`. On: what was kept is
/// put back and the value deleted.
pub fn service_change(info: &ServiceInfo, on: bool) -> Result<ServiceChange, String> {
    if on {
        if info.start != 3 || info.was.is_none() {
            return Err(format!(
                "{} was not switched off by Brokey, so there is nothing to switch on. Read the \
                 list again.",
                info.name
            ));
        }
        let delayed = info.was.as_deref() == Some("2-delayed");
        Ok(ServiceChange {
            start: 2,
            delayed: Some(delayed),
            was: None,
        })
    } else {
        if info.start != 2 {
            return Err(format!(
                "{} does not start automatically, so there is nothing to switch off. Read the \
                 list again.",
                info.name
            ));
        }
        Ok(ServiceChange {
            start: 3,
            delayed: None,
            was: Some(if info.delayed { "2-delayed" } else { "2" }.to_string()),
        })
    }
}

/// Check the entry again, then write. Windows' entries only; Linux has
/// [`linux::apply_linux`].
pub fn apply(
    p: &SwitchPayload,
    view: &dyn StartupView,
    as_root: bool,
    w: &mut dyn StartupWrite,
) -> Result<Option<String>, String> {
    apply_at(p, view, as_root, w, filetime_now())
}

/// [`apply`] at a given time.
pub fn apply_at(
    p: &SwitchPayload,
    view: &dyn StartupView,
    as_root: bool,
    w: &mut dyn StartupWrite,
    now: u64,
) -> Result<Option<String>, String> {
    let raw = verify(p, view, as_root)?;
    let bytes = approved_value(p.on, now);
    match &raw.location {
        Location::Registry { hive, value, .. } => {
            let (hive, key) = match hive {
                Hive::Hklm32 => (Hive::Hklm, "Run32"),
                other => (*other, "Run"),
            };
            w.set_approved(hive, key, value, bytes)?;
        }
        Location::File(path) => {
            let hive = if raw.scope == Scope::Machine {
                Hive::Hklm
            } else {
                Hive::Hkcu
            };
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            w.set_approved(hive, "StartupFolder", &name, bytes)?;
        }
        Location::StoreTask { family, task } => w.set_store_task(family, task, p.on)?,
        Location::Task(path) => w.set_task(path, p.on)?,
        Location::Service(name) => w.set_service(name, p.on)?,
        _ => return Err(refuse(NOT_SWITCHABLE.trim_end_matches('.'))),
    }
    Ok(None)
}

// ---------------------------------------------------------------------------
// The step

fn payload(step: &Step) -> Result<SwitchPayload, String> {
    if !step.command.env.is_empty() || step.command.cwd.is_some() {
        return Err(format!(
            "Brokey refused {STARTUP}, because it carries an environment or a working folder \
             and Brokey's own steps never do. Switch it again from the Startup page."
        ));
    }
    let [one] = step.command.args.as_slice() else {
        return Err(format!(
            "Brokey refused {STARTUP}, because it takes exactly one entry. Switch it again from \
             the Startup page."
        ));
    };
    serde_json::from_str(one).map_err(|_| {
        format!(
            "Brokey refused {STARTUP}, because it could not read which entry to switch. Switch \
             it again from the Startup page."
        )
    })
}

/// The closed list's question for a [`STARTUP`] step, put to this machine.
pub fn check_step(step: &Step) -> Result<(), String> {
    let p = payload(step)?;
    #[cfg(windows)]
    {
        check(&p, &super::LiveStartupView::new(), step.needs_root)
    }
    #[cfg(unix)]
    {
        let roots = super::LinuxRoots::live().ok_or_else(|| NO_HOME.to_string())?;
        check_linux(&p, &roots, step.needs_root).map(|_| ())
    }
}

/// Carry a [`STARTUP`] step out on this machine, checking it again first.
pub fn run_step(step: &Step) -> Result<Option<String>, String> {
    let p = payload(step)?;
    #[cfg(windows)]
    {
        apply(
            &p,
            &super::LiveStartupView::new(),
            step.needs_root,
            &mut live::LiveWrite,
        )
    }
    #[cfg(unix)]
    {
        let roots = super::LinuxRoots::live().ok_or_else(|| NO_HOME.to_string())?;
        linux::apply_linux(&p, &roots, step.needs_root, &mut FileWrite)
    }
}

// ---------------------------------------------------------------------------
// Reading one kind only

/// A view that shows only what one kind of entry is read from, so that
/// reading one entry again does not walk every task and service on the
/// machine. Registry values pass through, which are cheap; the lists and
/// folders that are not this kind's are empty.
pub struct Focused<'a> {
    inner: &'a dyn StartupView,
    kind: Option<StartupKind>,
}

impl<'a> Focused<'a> {
    pub fn new(inner: &'a dyn StartupView, kind: Option<StartupKind>) -> Focused<'a> {
        Focused { inner, kind }
    }

    fn wants(&self, kind: StartupKind) -> bool {
        self.kind.is_none_or(|k| k == kind)
    }
}

impl StartupView for Focused<'_> {
    fn values(&self, hive: Hive, key: &str) -> Result<Vec<(String, RegValue)>, ViewError> {
        self.inner.values(hive, key)
    }
    fn subkeys(&self, hive: Hive, key: &str) -> Result<Vec<String>, ViewError> {
        self.inner.subkeys(hive, key)
    }
    fn folder(&self, which: StartupFolder) -> Option<PathBuf> {
        let kind = match which {
            StartupFolder::User | StartupFolder::Common => StartupKind::StartupFolder,
            StartupFolder::Documents => StartupKind::PowerShellProfile,
        };
        self.wants(kind).then(|| self.inner.folder(which)).flatten()
    }
    fn list(&self, dir: &Path) -> Result<Vec<PathBuf>, ViewError> {
        self.inner.list(dir)
    }
    fn shortcut(&self, lnk: &Path) -> Option<(PathBuf, Vec<String>)> {
        self.inner.shortcut(lnk)
    }
    fn read_text(&self, path: &Path, max_lines: usize) -> Option<String> {
        self.inner.read_text(path, max_lines)
    }
    fn exists(&self, path: &Path) -> bool {
        self.inner.exists(path)
    }
    fn signer(&self, program: &Path) -> Option<String> {
        self.inner.signer(program)
    }
    fn version_info(&self, program: &Path) -> Option<VersionInfo> {
        self.inner.version_info(program)
    }
    fn services(&self) -> Listed<ServiceInfo> {
        if self.wants(StartupKind::Service) {
            self.inner.services()
        } else {
            Listed::default()
        }
    }
    fn tasks(&self) -> Listed<TaskInfo> {
        if self.wants(StartupKind::Task) {
            self.inner.tasks()
        } else {
            Listed::default()
        }
    }
    fn store_tasks(&self) -> Listed<StoreTask> {
        if self.wants(StartupKind::StoreApp) {
            self.inner.store_tasks()
        } else {
            Listed::default()
        }
    }
    fn env(&self, name: &str) -> Option<String> {
        self.inner.env(name)
    }
    fn to_local(&self, utc_filetime: u64) -> Option<u64> {
        self.inner.to_local(utc_filetime)
    }
    fn windows_folder(&self) -> Option<PathBuf> {
        self.inner.windows_folder()
    }
    fn program_data(&self) -> Option<PathBuf> {
        self.inner.program_data()
    }
    fn program_files(&self) -> Option<PathBuf> {
        self.inner.program_files()
    }
    fn file_info(&self, path: &Path) -> Option<FileInfo> {
        self.inner.file_info(path)
    }
    fn read_head(&self, path: &Path, max_bytes: usize) -> Option<String> {
        self.inner.read_head(path, max_bytes)
    }
    fn running(&self, program: &Path) -> Option<bool> {
        self.inner.running(program)
    }
    fn broad_folders(&self) -> Broad {
        self.inner.broad_folders()
    }
}
