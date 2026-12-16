//! What starts on Windows, read through a [`StartupView`].
//!
//! [`read_windows`] is pure over the view, so it runs against a JSON
//! snapshot on any OS, and the tests do. It reads; it never decides whether
//! an entry is the system's own or may be switched, which is
//! [`super::assemble`]'s. The live view, `LiveStartupView`, is Windows only
//! and reads the registry, files, the Task Scheduler through COM and the
//! Appx state through the Windows Runtime. Nothing here starts a program.

use super::view::{RegValue, StartupFolder, StartupView, TaskInfo, TriggerKind};
use super::{Location, Raw, expand, split};
use crate::cleanup::view::{Hive, ViewError};
use crate::{Scope, StartupFact, StartupKind, StartupWhen};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[cfg(windows)]
mod live;
#[cfg(windows)]
pub use live::{LiveStartupView, broad_known_folders, windows_folder};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_ONCE: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const COMMAND_PROCESSOR: &str = r"Software\Microsoft\Command Processor";
const WINLOGON: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon";
const POLICY_SCRIPTS: &str = r"Software\Microsoft\Windows\CurrentVersion\Group Policy\Scripts";
/// Where a Store app's startup task keeps its `State`, per user.
pub const STORE_STATE: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";
const SERVICES: &str = r"SYSTEM\CurrentControlSet\Services";

/// Whether a `StartupApproved` value says on. A missing value is on; any
/// odd first byte is off and any even one is on, as Task Manager reads it.
pub fn approved(bytes: Option<&[u8]>) -> bool {
    match bytes.and_then(|b| b.first()) {
        None => true,
        Some(first) => first % 2 == 0,
    }
}

/// Every place on Windows that starts something, as it is registered.
/// `unreadable` takes one sentence for each place that could not be read.
pub fn read_windows(view: &dyn StartupView, unreadable: &mut Vec<String>) -> Vec<Raw> {
    let mut r = Reader {
        view,
        notes: Vec::new(),
        out: Vec::new(),
    };
    r.run_keys();
    r.run_once();
    r.startup_folders();
    r.store_tasks();
    r.tasks();
    r.services();
    r.cmd_autorun();
    r.policy_scripts();
    r.winlogon();
    r.powershell_profiles();
    let Reader { notes, mut out, .. } = r;
    for raw in &mut out {
        about_the_program(view, raw);
    }
    for sentence in notes {
        if !unreadable.contains(&sentence) {
            unreadable.push(sentence);
        }
    }
    out
}

/// The signer and the publisher, for a program that is there, and the
/// signer of every further program it runs.
fn about_the_program(view: &dyn StartupView, raw: &mut Raw) {
    for action in &mut raw.also {
        if view.exists(&action.program) {
            action.signer = view.signer(&action.program);
        }
    }
    let Some(program) = raw.program.clone() else {
        return;
    };
    if !view.exists(&program) {
        return;
    }
    raw.signer = view.signer(&program);
    if raw.publisher.is_none() {
        raw.publisher = view
            .version_info(&program)
            .and_then(|v| v.company)
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty());
    }
}

fn hive_name(hive: Hive) -> &'static str {
    match hive {
        Hive::Hkcu => "HKEY_CURRENT_USER",
        Hive::Hklm | Hive::Hklm32 => "HKEY_LOCAL_MACHINE",
    }
}

/// The full name of a key, as Registry Editor's address bar shows it.
pub(super) fn key_text(hive: Hive, key: &str) -> String {
    let key = match hive {
        Hive::Hklm32 => match key.split_once('\\') {
            Some((first, rest)) if first.eq_ignore_ascii_case("software") => {
                format!(r"{first}\WOW6432Node\{rest}")
            }
            _ => key.to_string(),
        },
        _ => key.to_string(),
    };
    format!(r"{}\{key}", hive_name(hive))
}

fn scope_of(hive: Hive) -> Scope {
    match hive {
        Hive::Hkcu => Scope::User,
        Hive::Hklm | Hive::Hklm32 => Scope::Machine,
    }
}

fn fact(raw: &mut Raw, label: &str, value: impl Into<String>, copy: bool) {
    let value = value.into();
    if value.trim().is_empty() {
        return;
    }
    raw.facts.push(StartupFact {
        label: label.to_string(),
        value,
        copy,
    });
}

fn plural(n: u32, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// The Windows folder as the system reports it, never as the environment
/// says: a user can set `SystemRoot` in `HKCU\Environment`. Empty when the
/// system will not say, which is the safe direction: nothing is looked for
/// in, or judged as, Windows' own folder. The report agrees (see
/// `report::system_root`).
fn system_root(view: &dyn StartupView) -> String {
    view.windows_folder()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A module given to `rundll32` or `regsvr32` by name alone is loaded from
/// System32 first, since that is where both live. When it is there, write
/// it out as that path, so the rules judge the file that runs.
fn resolve_modules(view: &dyn StartupView, program: &Path, args: &mut [String]) {
    let stem = super::scripts::file_stem(&program.to_string_lossy());
    let modules = match stem.as_str() {
        "rundll32" => 1,
        "regsvr32" => usize::MAX,
        _ => return,
    };
    let root = system_root(view);
    if root.is_empty() {
        return;
    }
    let mut seen = 0;
    for arg in args.iter_mut() {
        if seen >= modules {
            break;
        }
        let word = arg.trim().trim_matches('"');
        if word.is_empty() || word.starts_with('-') || word.starts_with('/') {
            continue;
        }
        seen += 1;
        if has_separator(word) {
            continue;
        }
        let (name, rest) = match word.split_once(',') {
            Some((name, rest)) => (name, format!(",{rest}")),
            None => (word, String::new()),
        };
        let name = if name.contains('.') {
            name.to_string()
        } else {
            format!("{name}.dll")
        };
        let path = format!(r"{root}\System32\{name}");
        if view.exists(Path::new(&path)) {
            *arg = format!("{path}{rest}");
        }
    }
}

fn has_separator(s: &str) -> bool {
    s.contains('\\') || s.contains('/')
}

/// What a registered command runs: expanded, its kernel-style prefixes
/// (`\SystemRoot\`, `\??\`) made into paths, split as Windows splits it, and
/// a bare name looked for where Windows keeps its own programs.
fn program_of(view: &dyn StartupView, command: &str) -> Option<(PathBuf, Vec<String>)> {
    let env = |name: &str| view.env(name);
    let root = system_root(view);
    let mut line = expand(command, &env).trim().to_string();
    if let Some(rest) = line.strip_prefix(r"\??\") {
        line = rest.to_string();
    }
    let lower = line.to_lowercase();
    if root.is_empty() {
        // Nowhere to put a `\SystemRoot\` path: it stays as written.
    } else if lower.starts_with(r"\systemroot\") {
        line = format!(r"{root}\{}", &line[r"\systemroot\".len()..]);
    } else if lower.starts_with(r"system32\") {
        line = format!(r"{root}\{line}");
    }
    let exists = |p: &Path| view.exists(p);
    let (program, args) = split(&line, &exists)?;
    Some((found_bare(view, program), args))
}

/// A bare program name (`doskey`, `explorer.exe`) looked for where Windows
/// keeps its own programs; any other path as it is.
fn found_bare(view: &dyn StartupView, program: PathBuf) -> PathBuf {
    let root = system_root(view);
    let text = program.to_string_lossy().into_owned();
    if !root.is_empty() && !has_separator(&text) {
        let named = |name: &str| {
            [
                format!(r"{root}\System32\{name}"),
                format!(r"{root}\{name}"),
            ]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| view.exists(p))
        };
        let found = named(&text).or_else(|| {
            (!text.contains('.'))
                .then(|| named(&format!("{text}.exe")))
                .flatten()
        });
        if let Some(found) = found {
            return found;
        }
    }
    program
}

fn set_program(view: &dyn StartupView, raw: &mut Raw, command: &str) {
    if let Some((program, mut args)) = program_of(view, command) {
        resolve_modules(view, &program, &mut args);
        raw.program = Some(program);
        raw.args = args;
    }
}

/// A scheduled task's action: its path is the program as it is, expanded,
/// and only its arguments are split.
fn action_program(
    view: &dyn StartupView,
    path: &str,
    arguments: &str,
) -> Option<(PathBuf, Vec<String>)> {
    let env = |name: &str| view.env(name);
    let path = expand(path, &env);
    let path = path.trim().trim_matches('"').trim();
    if path.is_empty() {
        return None;
    }
    let program = found_bare(view, PathBuf::from(path));
    let mut args = split_args(&expand(arguments, &env));
    resolve_modules(view, &program, &mut args);
    Some((program, args))
}

/// Arguments as a list, split as Windows splits a command line.
fn split_args(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    crate::sources::windows::arp::split_command_line(&format!("x {text}"))
        .map(|(_, args)| args)
        .unwrap_or_default()
}

/// A path quoted when it holds a space and is not quoted already.
fn quoted(path: &str) -> String {
    if path.contains(' ') && !path.starts_with('"') {
        format!("\"{path}\"")
    } else {
        path.to_string()
    }
}

fn join_command(path: &str, args: &str) -> String {
    let args = args.trim();
    if args.is_empty() {
        quoted(path)
    } else {
        format!("{} {args}", quoted(path))
    }
}

struct Reader<'a> {
    view: &'a dyn StartupView,
    notes: Vec<String>,
    out: Vec<Raw>,
}

impl Reader<'_> {
    fn note(&mut self, sentence: String) {
        if !self.notes.contains(&sentence) {
            self.notes.push(sentence);
        }
    }

    /// A key's values; a key that is not there has none, and one that may
    /// not be read is noted.
    fn values(&mut self, hive: Hive, key: &str) -> Vec<(String, RegValue)> {
        match self.view.values(hive, key) {
            Ok(values) => values,
            Err(ViewError::Missing(_)) => Vec::new(),
            Err(ViewError::Unreadable(_)) => {
                self.note(format!("{} could not be read.", key_text(hive, key)));
                Vec::new()
            }
        }
    }

    fn subkeys(&mut self, hive: Hive, key: &str) -> Vec<String> {
        match self.view.subkeys(hive, key) {
            Ok(names) => names,
            Err(ViewError::Missing(_)) => Vec::new(),
            Err(ViewError::Unreadable(_)) => {
                self.note(format!("{} could not be read.", key_text(hive, key)));
                Vec::new()
            }
        }
    }

    /// A `StartupApproved` key's values by name, case-insensitively.
    fn approvals(&mut self, hive: Hive, which: &str) -> HashMap<String, Vec<u8>> {
        let hive = match hive {
            Hive::Hklm32 => Hive::Hklm,
            other => other,
        };
        self.values(hive, &format!(r"{APPROVED}\{which}"))
            .into_iter()
            .filter_map(|(name, v)| match v {
                RegValue::Binary(bytes) => Some((name.to_lowercase(), bytes)),
                _ => None,
            })
            .collect()
    }

    fn registry_raw(
        &self,
        kind: StartupKind,
        when: StartupWhen,
        hive: Hive,
        key: &str,
        value: &str,
        command: &str,
    ) -> Raw {
        let name = value.trim();
        let mut raw = Raw::new(
            kind,
            when,
            scope_of(hive),
            if name.is_empty() { "(Default)" } else { name },
            command,
            Location::Registry {
                hive,
                key: key.to_string(),
                value: value.to_string(),
            },
        );
        set_program(self.view, &mut raw, command);
        fact(&mut raw, "Registered in", key_text(hive, key), true);
        raw
    }

    fn run_keys(&mut self) {
        for (hive, approved_key) in [
            (Hive::Hkcu, "Run"),
            (Hive::Hklm, "Run"),
            (Hive::Hklm32, "Run32"),
        ] {
            let values = self.values(hive, RUN);
            if values.is_empty() {
                continue;
            }
            let approvals = self.approvals(hive, approved_key);
            for (name, value) in values {
                let Some(command) = value.text().filter(|c| !c.trim().is_empty()) else {
                    continue;
                };
                let mut raw = self.registry_raw(
                    StartupKind::RunKey,
                    StartupWhen::SignIn,
                    hive,
                    RUN,
                    &name,
                    command,
                );
                switched(self.view, &mut raw, approvals.get(&name.to_lowercase()));
                self.out.push(raw);
            }
        }
    }

    fn run_once(&mut self) {
        for hive in [Hive::Hkcu, Hive::Hklm] {
            for (name, value) in self.values(hive, RUN_ONCE) {
                let Some(command) = value.text().filter(|c| !c.trim().is_empty()) else {
                    continue;
                };
                let raw = self.registry_raw(
                    StartupKind::RunOnce,
                    StartupWhen::SignIn,
                    hive,
                    RUN_ONCE,
                    &name,
                    command,
                );
                self.out.push(raw);
            }
        }
    }

    /// Every file in each Startup folder, not only shortcuts: a script there
    /// runs as well.
    fn startup_folders(&mut self) {
        for (which, hive) in [
            (StartupFolder::User, Hive::Hkcu),
            (StartupFolder::Common, Hive::Hklm),
        ] {
            let Some(dir) = self.view.folder(which) else {
                continue;
            };
            let files = match self.view.list(&dir) {
                Ok(files) => files,
                Err(ViewError::Missing(_)) => continue,
                Err(ViewError::Unreadable(_)) => {
                    self.note(format!("{} could not be read.", dir.display()));
                    continue;
                }
            };
            let approvals = self.approvals(hive, "StartupFolder");
            for file in files {
                let Some(file_name) = file.file_name().map(|n| n.to_string_lossy().into_owned())
                else {
                    continue;
                };
                if file_name.eq_ignore_ascii_case("desktop.ini") {
                    continue;
                }
                let stem = file
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| file_name.clone());
                let is_link = file
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
                let target = if is_link {
                    self.view.shortcut(&file)
                } else {
                    None
                };
                let command = match &target {
                    Some((target, args)) => {
                        join_command(&target.to_string_lossy(), &args.join(" "))
                    }
                    None => file.to_string_lossy().into_owned(),
                };
                let mut raw = Raw::new(
                    StartupKind::StartupFolder,
                    StartupWhen::SignIn,
                    scope_of(hive),
                    stem,
                    command,
                    Location::File(file.clone()),
                );
                match target {
                    Some((target, args)) => {
                        raw.program = Some(target);
                        raw.args = args;
                    }
                    // A shortcut that cannot be read names no program; any
                    // other file is the program itself.
                    None if !is_link => raw.program = Some(file.clone()),
                    None => {}
                }
                fact(&mut raw, "Registered in", dir.to_string_lossy(), true);
                switched(
                    self.view,
                    &mut raw,
                    approvals.get(&file_name.to_lowercase()),
                );
                self.out.push(raw);
            }
        }
    }

    fn store_tasks(&mut self) {
        let listed = self.view.store_tasks();
        if listed.unreadable > 0 {
            self.note(format!(
                "{} could not be read.",
                plural(
                    listed.unreadable,
                    "Store app's startup task",
                    "Store apps' startup tasks"
                )
            ));
        }
        for task in listed.items {
            let key = format!(r"{STORE_STATE}\{}\{}", task.family, task.task_id);
            let state = self
                .values(Hive::Hkcu, &key)
                .into_iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("State"))
                .and_then(|(_, v)| match v {
                    RegValue::Dword(n) => Some(n),
                    _ => None,
                });
            let name = task
                .display_name
                .clone()
                .or_else(|| task.package_name.clone())
                .unwrap_or_else(|| task.task_id.clone());
            let command = task
                .exe
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mut raw = Raw::new(
                StartupKind::StoreApp,
                StartupWhen::SignIn,
                Scope::User,
                name,
                command,
                Location::StoreTask {
                    family: task.family.clone(),
                    task: task.task_id.clone(),
                },
            );
            raw.program = task.exe.clone();
            raw.publisher = task.publisher.clone();
            // 0 and 1 are off, 2 is on, 3 and 4 are a policy's off and on.
            // With no State yet the manifest's own Enabled holds.
            raw.on = match state {
                Some(n) => matches!(n, 2 | 4),
                None => task.default_enabled,
            };
            raw.policy_locked = matches!(state, Some(3 | 4));
            fact(&mut raw, "Package", task.family.clone(), true);
            if let Some(package) = &task.package_name {
                fact(&mut raw, "App", package.clone(), false);
            }
            self.out.push(raw);
        }
    }

    fn tasks(&mut self) {
        let listed = self.view.tasks();
        if listed.unreadable > 0 {
            self.note(format!(
                "{} could not be read.",
                plural(listed.unreadable, "scheduled task", "scheduled tasks")
            ));
        }
        for task in listed.items {
            if let Some(raw) = task_raw(self.view, &task) {
                self.out.push(raw);
            }
        }
    }

    /// Automatic services, and those Brokey switched to Manual. A driver is
    /// not a service here.
    fn services(&mut self) {
        let listed = self.view.services();
        if listed.unreadable > 0 {
            self.note(format!(
                "{} could not be read.",
                plural(listed.unreadable, "service", "services")
            ));
        }
        let shown = |name: &str| {
            listed
                .items
                .iter()
                .find(|s| s.name.eq_ignore_ascii_case(name))
                .and_then(|s| s.display.clone())
                .unwrap_or_else(|| name.to_string())
        };
        for service in &listed.items {
            if service.is_driver {
                continue;
            }
            let off_by_brokey = service.start == 3 && service.was.is_some();
            if service.start != 2 && !off_by_brokey {
                continue;
            }
            let name = service
                .display
                .clone()
                .filter(|d| !d.trim().is_empty())
                .unwrap_or_else(|| service.name.clone());
            let mut raw = Raw::new(
                StartupKind::Service,
                StartupWhen::Boot,
                Scope::Machine,
                name,
                service.image.clone(),
                Location::Service(service.name.clone()),
            );
            raw.on = service.start == 2;
            raw.launch_protected = service.launch_protected;
            set_program(self.view, &mut raw, &service.image);
            fact(&mut raw, "Service name", service.name.clone(), true);
            let starts = if off_by_brokey {
                let was = if service.was.as_deref() == Some("2-delayed") {
                    "automatic, delayed"
                } else {
                    "automatic"
                };
                format!("Manual, switched off by Brokey from {was}")
            } else if service.delayed {
                "Automatic, delayed".to_string()
            } else {
                "Automatic".to_string()
            };
            fact(&mut raw, "Starts", starts, false);
            if let Some(account) = &service.account {
                fact(&mut raw, "Runs as", account.clone(), false);
            }
            if let Some(description) = &service.description {
                fact(&mut raw, "Description", description.clone(), false);
            }
            let needed_by: Vec<String> = listed
                .items
                .iter()
                .filter(|s| {
                    s.depends_on
                        .iter()
                        .any(|d| d.eq_ignore_ascii_case(&service.name))
                })
                .map(|s| shown(&s.name))
                .collect();
            if !needed_by.is_empty() {
                fact(&mut raw, "Needed by", needed_by.join(", "), false);
            }
            fact(
                &mut raw,
                "Registered in",
                format!(r"HKEY_LOCAL_MACHINE\{SERVICES}\{}", service.name),
                true,
            );
            self.out.push(raw);
        }
    }

    fn cmd_autorun(&mut self) {
        for hive in [Hive::Hkcu, Hive::Hklm] {
            let values = self.values(hive, COMMAND_PROCESSOR);
            let Some((name, command)) = values.into_iter().find_map(|(name, v)| {
                let command = v.text()?.to_string();
                (name.eq_ignore_ascii_case("AutoRun") && !command.trim().is_empty())
                    .then_some((name, command))
            }) else {
                continue;
            };
            let mut raw = self.registry_raw(
                StartupKind::CmdAutoRun,
                StartupWhen::ShellStart,
                hive,
                COMMAND_PROCESSOR,
                &name,
                &command,
            );
            raw.name = "Command prompt AutoRun".to_string();
            self.out.push(raw);
        }
    }

    /// Group Policy sign-in and start-up scripts: the local policy's
    /// `scripts.ini` and `psscripts.ini`, then what the registry records
    /// for every policy, the same script once.
    fn policy_scripts(&mut self) {
        let root = system_root(self.view);
        let mut seen: HashSet<(String, String)> = HashSet::new();
        // The local policy's files are in the Windows folder: without it,
        // only the registry's record is read.
        let local: &[(&str, &str, Scope, StartupWhen)] = if root.is_empty() {
            &[]
        } else {
            &[
                ("User", "Logon", Scope::User, StartupWhen::SignIn),
                ("Machine", "Startup", Scope::Machine, StartupWhen::Boot),
            ]
        };
        for &(scope_dir, section, scope, when) in local {
            let scripts_dir = format!(r"{root}\System32\GroupPolicy\{scope_dir}\Scripts");
            for ini in ["scripts.ini", "psscripts.ini"] {
                let file = PathBuf::from(format!(r"{scripts_dir}\{ini}"));
                let Some(text) = self.view.read_text(&file, 2000) else {
                    continue;
                };
                for (found, index, cmd, params) in ini_scripts(&text) {
                    if !found.eq_ignore_ascii_case(section) {
                        continue;
                    }
                    let place = PolicyPlace {
                        base: format!(r"{scripts_dir}\{section}"),
                        scope,
                        when,
                        location: Location::PolicyIni {
                            file: file.clone(),
                            section: found.clone(),
                            index,
                        },
                        registered: file.to_string_lossy().into_owned(),
                    };
                    if let Some(raw) = policy_raw(self.view, &cmd, &params, place, &mut seen) {
                        self.out.push(raw);
                    }
                }
            }
        }
        for (hive, section, when) in [
            (Hive::Hkcu, "Logon", StartupWhen::SignIn),
            (Hive::Hklm, "Startup", StartupWhen::Boot),
        ] {
            let list = format!(r"{POLICY_SCRIPTS}\{section}");
            for gpo in self.subkeys(hive, &list) {
                let gpo_key = format!(r"{list}\{gpo}");
                let folder = text_value(&self.values(hive, &gpo_key), "FileSysPath");
                for item in self.subkeys(hive, &gpo_key) {
                    let key = format!(r"{gpo_key}\{item}");
                    let values = self.values(hive, &key);
                    let place = PolicyPlace {
                        base: format!(r"{folder}\Scripts\{section}"),
                        scope: scope_of(hive),
                        when,
                        location: Location::Registry {
                            hive,
                            key: key.clone(),
                            value: "Script".to_string(),
                        },
                        registered: key_text(hive, &key),
                    };
                    let (script, params) = (
                        text_value(&values, "Script"),
                        text_value(&values, "Parameters"),
                    );
                    if let Some(raw) = policy_raw(self.view, &script, &params, place, &mut seen) {
                        self.out.push(raw);
                    }
                }
            }
        }
    }

    /// `Userinit` and `Shell`, only when they differ from Windows' own.
    fn winlogon(&mut self) {
        let root = system_root(self.view);
        for (name, value) in self.values(Hive::Hklm, WINLOGON) {
            let Some(text) = value.text() else { continue };
            let env = |n: &str| self.view.env(n);
            let expanded = expand(text, &env);
            let extra = if name.eq_ignore_ascii_case("Userinit") {
                userinit_extra(&expanded, &root)
            } else if name.eq_ignore_ascii_case("Shell") {
                shell_extra(&expanded, &root)
            } else {
                continue;
            };
            let Some(first) = extra.first() else { continue };
            let mut raw = self.registry_raw(
                StartupKind::Winlogon,
                StartupWhen::SignIn,
                Hive::Hklm,
                WINLOGON,
                &name,
                text,
            );
            raw.name = format!("Winlogon {name}");
            raw.program = None;
            raw.args = Vec::new();
            set_program(self.view, &mut raw, first);
            self.out.push(raw);
        }
    }

    /// Each PowerShell profile that exists, for Windows PowerShell and
    /// PowerShell 7, every user's and this user's.
    fn powershell_profiles(&mut self) {
        let root = system_root(self.view);
        let program_files = self
            .view
            .env("ProgramFiles")
            .unwrap_or_else(|| r"C:\Program Files".to_string());
        let mut places: Vec<(PathBuf, Scope, &str)> = vec![(
            PathBuf::from(format!(r"{program_files}\PowerShell\7")),
            Scope::Machine,
            "PowerShell 7",
        )];
        if !root.is_empty() {
            places.insert(
                0,
                (
                    PathBuf::from(format!(r"{root}\System32\WindowsPowerShell\v1.0")),
                    Scope::Machine,
                    "Windows PowerShell",
                ),
            );
        }
        if let Some(docs) = self.view.folder(StartupFolder::Documents) {
            places.push((
                docs.join("WindowsPowerShell"),
                Scope::User,
                "Windows PowerShell",
            ));
            places.push((docs.join("PowerShell"), Scope::User, "PowerShell 7"));
        }
        for (dir, scope, shell) in places {
            for (file, console) in [
                ("profile.ps1", false),
                ("Microsoft.PowerShell_profile.ps1", true),
            ] {
                let path = dir.join(file);
                if !self.view.exists(&path) {
                    continue;
                }
                let mut name = format!("{shell} {}profile", if console { "console " } else { "" });
                if scope == Scope::Machine {
                    name.push_str(" for every user");
                }
                let mut raw = Raw::new(
                    StartupKind::PowerShellProfile,
                    StartupWhen::ShellStart,
                    scope,
                    name,
                    path.to_string_lossy(),
                    Location::File(path.clone()),
                );
                raw.program = Some(path);
                self.out.push(raw);
            }
        }
    }
}

/// Whether a `StartupApproved` value says on, and when it was switched off.
/// The time is shown in local time, as a task's last run is.
fn switched(view: &dyn StartupView, raw: &mut Raw, approval: Option<&Vec<u8>>) {
    raw.on = approved(approval.map(Vec::as_slice));
    if !raw.on
        && let Some(time) = approval.and_then(|b| b.get(4..12))
        && let Ok(time) = <[u8; 8]>::try_from(time)
        && let Some(local) = view.to_local(u64::from_le_bytes(time))
        && let Some(text) = filetime_text(local)
    {
        fact(raw, "Switched off", text, false);
    }
}

fn text_value(values: &[(String, RegValue)], name: &str) -> String {
    values
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .and_then(|(_, v)| v.text().map(str::to_string))
        .unwrap_or_default()
}

fn task_raw(view: &dyn StartupView, task: &TaskInfo) -> Option<Raw> {
    let logon = task.triggers.iter().find(|t| t.kind == TriggerKind::Logon);
    let boot = task.triggers.iter().find(|t| t.kind == TriggerKind::Boot);
    if logon.is_none() && boot.is_none() {
        return None;
    }
    let name = task
        .path
        .rsplit('\\')
        .find(|s| !s.is_empty())
        .unwrap_or(&task.path);
    let command = task
        .actions
        .first()
        .map(|a| join_command(&a.path, &a.arguments))
        .unwrap_or_default();
    let mut raw = Raw::new(
        StartupKind::Task,
        if boot.is_some() {
            StartupWhen::Boot
        } else {
            StartupWhen::SignIn
        },
        if task.user_owned {
            Scope::User
        } else {
            Scope::Machine
        },
        name,
        command.clone(),
        Location::Task(task.path.clone()),
    );
    raw.on = task.enabled;
    // The scheduler keeps the program and its arguments apart, so the path
    // is the program as it is, expanded, and only the arguments are split.
    if let Some(action) = task.actions.first()
        && let Some((program, args)) = action_program(view, &action.path, &action.arguments)
    {
        raw.program = Some(program);
        raw.args = args;
    }
    for action in task.actions.iter().skip(1) {
        if let Some((program, args)) = action_program(view, &action.path, &action.arguments) {
            raw.also.push(super::Action {
                program,
                args,
                signer: None,
            });
        }
    }
    let when = |label: &str, delay: Option<&String>| match delay.and_then(|d| delay_text(d)) {
        Some(after) => format!("{label}, after {after}"),
        None => label.to_string(),
    };
    let starts: Vec<String> = [
        boot.map(|t| when("At boot", t.delay.as_ref())),
        logon.map(|t| when("At sign-in", t.delay.as_ref())),
    ]
    .into_iter()
    .flatten()
    .collect();
    fact(&mut raw, "Task", task.path.clone(), true);
    fact(&mut raw, "Starts", starts.join(", and "), false);
    if let Some(author) = &task.author {
        fact(&mut raw, "Author", author.clone(), false);
    }
    if let Some(run_as) = &task.run_as {
        fact(&mut raw, "Runs as", run_as.clone(), false);
    }
    if let Some(last) = &task.last_run {
        fact(&mut raw, "Last run", last.clone(), false);
    }
    if let Some(result) = task.last_result {
        fact(&mut raw, "Last result", format!("0x{result:08X}"), true);
    }
    let more: Vec<String> = task
        .actions
        .iter()
        .skip(1)
        .map(|a| join_command(&a.path, &a.arguments))
        .collect();
    if !more.is_empty() {
        fact(&mut raw, "Also runs", more.join("\n"), true);
    }
    Some(raw)
}

/// Where a policy script was found, and what it is.
struct PolicyPlace {
    /// The folder a relative script name is in.
    base: String,
    scope: Scope,
    when: StartupWhen,
    location: Location,
    registered: String,
}

/// A policy script's entry, or `None` for an empty one or one already seen
/// through the other record.
fn policy_raw(
    view: &dyn StartupView,
    script: &str,
    params: &str,
    place: PolicyPlace,
    seen: &mut HashSet<(String, String)>,
) -> Option<Raw> {
    let script = script.trim();
    if script.is_empty() {
        return None;
    }
    let env = |name: &str| view.env(name);
    let expanded = expand(script, &env);
    let absolute = expanded.starts_with(r"\\") || expanded.get(1..2) == Some(":");
    let program = if absolute {
        PathBuf::from(&expanded)
    } else {
        PathBuf::from(format!(r"{}\{expanded}", place.base))
    };
    let key = (
        program.to_string_lossy().to_lowercase(),
        params.trim().to_lowercase(),
    );
    if !seen.insert(key) {
        return None;
    }
    let name = program
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| script.to_string());
    let mut raw = Raw::new(
        StartupKind::PolicyScript,
        place.when,
        place.scope,
        name,
        join_command(script, params),
        place.location,
    );
    raw.program = Some(program);
    raw.args = split_args(params);
    fact(&mut raw, "Registered in", place.registered, true);
    Some(raw)
}

/// The programs in a `Userinit` value besides Windows' own `userinit.exe`.
pub fn userinit_extra(value: &str, system_root: &str) -> Vec<String> {
    let own = format!(
        r"{}\system32\userinit.exe",
        system_root.trim_end_matches('\\')
    )
    .to_lowercase();
    value
        .split(',')
        .map(|p| p.trim().trim_matches('"').trim())
        .filter(|p| !p.is_empty())
        .filter(|p| {
            let lower = p.to_lowercase();
            lower != own && lower != "userinit.exe" && lower != "userinit"
        })
        .map(str::to_string)
        .collect()
}

/// The programs in a `Shell` value besides Windows' own `explorer.exe`.
pub fn shell_extra(value: &str, system_root: &str) -> Vec<String> {
    let own = format!(r"{}\explorer.exe", system_root.trim_end_matches('\\')).to_lowercase();
    value
        .split(',')
        .map(|p| p.trim().trim_matches('"').trim())
        .filter(|p| !p.is_empty())
        .filter(|p| {
            let lower = p.to_lowercase();
            lower != own && lower != "explorer.exe" && lower != "explorer"
        })
        .map(str::to_string)
        .collect()
}

/// An ISO 8601 duration as the Task Scheduler writes a delay (`PT1M30S`),
/// as words. `None` for no delay.
pub fn delay_text(iso: &str) -> Option<String> {
    let rest = iso.trim().strip_prefix('P')?;
    let mut words = Vec::new();
    let mut number = String::new();
    let mut in_time = false;
    for c in rest.chars() {
        match c {
            'T' => in_time = true,
            '0'..='9' => number.push(c),
            unit => {
                let n: u64 = number.parse().ok()?;
                number.clear();
                let (one, many) = match (unit, in_time) {
                    ('D', _) => ("day", "days"),
                    ('W', _) => ("week", "weeks"),
                    ('H', true) => ("hour", "hours"),
                    ('M', true) => ("minute", "minutes"),
                    ('S', true) => ("second", "seconds"),
                    _ => return None,
                };
                if n > 0 {
                    words.push(format!("{n} {}", if n == 1 { one } else { many }));
                }
            }
        }
    }
    (!words.is_empty()).then(|| words.join(" "))
}

/// Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

fn date_text(unix_seconds: i64) -> String {
    let (y, m, d) = civil(unix_seconds.div_euclid(86_400));
    let secs = unix_seconds.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        secs / 3600,
        secs / 60 % 60
    )
}

/// A FILETIME (100 ns since 1601) as text, in whatever zone it is already
/// in: the readers turn it into local time first. `None` when it is zero.
pub fn filetime_text(filetime: u64) -> Option<String> {
    if filetime == 0 {
        return None;
    }
    let unix = (filetime / 10_000_000) as i64 - 11_644_473_600;
    Some(date_text(unix))
}

/// An OLE automation date (days since 1899-12-30, local time) as text.
/// `None` for the scheduler's "never", which is that zero day.
pub fn ole_date_text(date: f64) -> Option<String> {
    if !date.is_finite() || date < 1.0 {
        return None;
    }
    let seconds = ((date - 25_569.0) * 86_400.0).round() as i64;
    Some(date_text(seconds))
}

/// One `windows.startupTask` in a manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManifestStartupTask {
    pub task_id: String,
    /// Relative to the package's folder: the extension's own `Executable`,
    /// or its application's.
    pub executable: Option<String>,
    pub enabled: bool,
    /// The task's `DisplayName` when it is text, not an `ms-resource:`.
    pub display_name: Option<String>,
}

/// Every startup task an `AppxManifest.xml` declares. Elements are matched
/// by local name, as `msix::parse_manifest` matches them, so `uap5:` and
/// `desktop:` read alike. Malformed XML gives what was read before the fault.
pub fn manifest_startup_tasks(xml: &[u8]) -> Vec<ManifestStartupTask> {
    use quick_xml::Reader;
    use quick_xml::events::Event;

    let xml = xml.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(xml);
    let mut reader = Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut out = Vec::new();
    let mut app_exe: Option<String> = None;
    // Inside a startup extension: its own executable, when it names one.
    let mut extension: Option<Option<String>> = None;
    let attribute = |e: &quick_xml::events::BytesStart, name: &str| -> Option<String> {
        e.attributes()
            .flatten()
            .find(|a| a.key.local_name().as_ref() == name)
            .map(|a| a.value.to_string())
    };
    loop {
        let (e, empty) = match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => (e.into_owned(), false),
            Ok(Event::Empty(e)) => (e.into_owned(), true),
            Ok(Event::End(e)) => {
                match e.local_name().as_ref() {
                    "Extension" => extension = None,
                    "Application" => app_exe = None,
                    _ => {}
                }
                buf.clear();
                continue;
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {
                buf.clear();
                continue;
            }
        };
        match e.local_name().as_ref() {
            "Application" if !empty => app_exe = attribute(&e, "Executable"),
            "Extension"
                if !empty
                    && attribute(&e, "Category")
                        .is_some_and(|c| c.eq_ignore_ascii_case("windows.startupTask")) =>
            {
                extension = Some(attribute(&e, "Executable"));
            }
            "StartupTask" => {
                if let Some(exe) = &extension
                    && let Some(id) = attribute(&e, "TaskId").filter(|i| !i.is_empty())
                {
                    out.push(ManifestStartupTask {
                        task_id: id,
                        executable: exe.clone().or_else(|| app_exe.clone()),
                        enabled: attribute(&e, "Enabled")
                            .is_some_and(|v| v.eq_ignore_ascii_case("true")),
                        display_name: attribute(&e, "DisplayName")
                            .filter(|n| !n.trim().is_empty() && !n.starts_with("ms-resource:")),
                    });
                }
            }
            _ => {}
        }
        buf.clear();
    }
    out
}

/// The scripts in a Group Policy `scripts.ini`: section, number, `CmdLine`
/// and `Parameters`, in the order they are written.
pub fn ini_scripts(text: &str) -> Vec<(String, u32, String, String)> {
    let mut out: Vec<(String, u32, String, String)> = Vec::new();
    let mut section = String::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim().to_string();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_lowercase();
        let digits: String = key.chars().take_while(char::is_ascii_digit).collect();
        let Ok(index) = digits.parse::<u32>() else {
            continue;
        };
        let value = value.trim().to_string();
        match &key[digits.len()..] {
            "cmdline" => out.push((section.clone(), index, value, String::new())),
            "parameters" => {
                if let Some(entry) = out
                    .iter_mut()
                    .rev()
                    .find(|(s, i, ..)| *s == section && *i == index)
                {
                    entry.3 = value;
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests;
