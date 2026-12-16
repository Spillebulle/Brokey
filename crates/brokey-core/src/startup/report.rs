//! The report the Startup page draws: what the readers found, joined to the
//! packages Brokey already knows, so an entry can say "Steam, winget" and
//! link to that application.
//!
//! Who owns an entry is asked of the sources ([`crate::Source::owners_of`]),
//! once for the whole list. The owner's name and icon come from the
//! installed list, read once per report. Icons for the rest are read only for
//! the entries that are shown and have none, from files that are there, and
//! are cached by path, size and date. Nothing here writes anything but that
//! cache, and nothing starts a program.

use super::classify::{self, MASKED};
use super::scripts::has_script_extension;
use super::view::{Broad, StartupView};
use super::windows::{STORE_STATE, filetime_text, key_text};
use super::{LinuxRoots, Location, Raw, assemble, entry_id, preview, read_linux, read_windows};
use crate::{
    App, Claim, Error, PackageRef, Picture, Platform, Result, SourceKind, StartupDetail,
    StartupEntry, StartupFact, StartupKind, StartupOwner, StartupReport, StartupWhen, Store,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// What the planner and the detail say when an id no longer names an entry.
pub const CHANGED: &str =
    "This entry has changed since the list was read. The list has been read again.";
/// The detail's line for a program that is not where the entry says.
pub const NO_LONGER_THERE: &str = "The program is no longer there.";
/// No preview reads more of a file than this.
pub const PREVIEW_BYTES: usize = 64 * 1024;
const NO_WINDOWS_FOLDER: &str =
    "Windows did not say where its own folder is, so nothing is marked as Windows' own.";
#[cfg(unix)]
const NO_HOME: &str = "Brokey could not find your home folder, so it cannot read what starts. Set HOME and open Brokey again.";

/// The Linux machine as the report reads it.
#[derive(Clone, Debug)]
pub struct LinuxMachine {
    pub roots: LinuxRoots,
    /// `PATH`, split, for finding the program a user's own entry runs.
    pub path: Vec<String>,
    /// The ids Brokey switched off ([`read_switched_off`]).
    pub switched_off: HashSet<String>,
}

#[cfg(unix)]
impl LinuxMachine {
    /// This machine, from the environment.
    pub fn live() -> Option<LinuxMachine> {
        let roots = LinuxRoots::live()?;
        let path = std::env::var("PATH")
            .ok()
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| "/usr/local/sbin:/usr/local/bin:/usr/bin".to_string())
            .split(':')
            .filter(|d| !d.is_empty())
            .map(str::to_string)
            .collect();
        let switched_off = read_switched_off(&switched_off_record_path(&roots.home));
        Some(LinuxMachine {
            roots,
            path,
            switched_off,
        })
    }
}

// ── Brokey's record of what it switched off (Linux) ─────────────────────────

/// Where Brokey records the units it switched off:
/// `$XDG_STATE_HOME/brokey/startup-off`, or `~/.local/state/brokey/startup-off`.
/// A unit that is off with no link is listed only when it is masked or named
/// here, so that one Brokey switched off can be switched on again and the
/// hundreds the system never enabled stay out of the list.
pub fn switched_off_record_path(home: &Path) -> PathBuf {
    record_path_with(home, std::env::var("XDG_STATE_HOME").ok().as_deref())
}

/// [`switched_off_record_path`] with `XDG_STATE_HOME` given. A relative value
/// is ignored, as the XDG specification says.
pub fn record_path_with(home: &Path, xdg_state_home: Option<&str>) -> PathBuf {
    let base = match xdg_state_home {
        Some(dir) if dir.starts_with('/') => PathBuf::from(dir),
        _ => home.join(".local/state"),
    };
    base.join("brokey/startup-off")
}

/// The entry ids in the record, one per line. A record that is not there is
/// empty.
pub fn read_switched_off(path: &Path) -> HashSet<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

// ── Owners by install folder (Windows) ──────────────────────────────────────

/// A Windows folder made comparable: lower case, backslashes, no trailing
/// separator.
fn folder_key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .to_lowercase()
        .trim_end_matches('\\')
        .to_string()
}

/// A drive's root, a bare name, one of the folders that hold many
/// packages' folders, or anything in the Windows folder: none says which
/// package a file belongs to.
fn too_broad(key: &str, windows: Option<&str>, exact: &HashSet<String>) -> bool {
    !key.contains('\\')
        || exact.contains(key)
        || windows.is_some_and(|w| key == w || key.starts_with(&format!("{w}\\")))
}

/// Every claim the install folders make: each path, with each package
/// whose folder holds it and that folder, compared without regard to case
/// or to which slash. Which claim wins is decided across all sources by
/// [`best_claims`].
pub fn owned_by_folders(paths: &[PathBuf], folders: &[(PathBuf, String)]) -> Vec<Claim> {
    let keyed: Vec<(String, &PathBuf, &String)> = folders
        .iter()
        .map(|(folder, id)| (folder_key(folder), folder, id))
        .filter(|(key, _, _)| key.contains('\\'))
        .collect();
    let mut out = Vec::new();
    for path in paths {
        let key = folder_key(path);
        for (folder_key, folder, id) in &keyed {
            if key.len() > folder_key.len() + 1
                && key.starts_with(folder_key.as_str())
                && key.as_bytes()[folder_key.len()] == b'\\'
            {
                out.push(Claim {
                    path: path.clone(),
                    id: (*id).clone(),
                    folder: Some((*folder).clone()),
                });
            }
        }
    }
    out
}

/// The claims on one path that decide its owner, across every source.
///
/// A claim on the file itself is the most specific; otherwise the longest
/// install folder wins, and a folder that is [`too_broad`] never does. At
/// that length, two packages managers' claims (or, with none, two
/// Add/Remove Programs entries) naming different packages are a guess, so
/// nothing is returned. A package manager's claim comes before an Add/Remove
/// Programs one for the same folder, which is that same installation as
/// Windows lists it.
pub fn best_claims(claims: &[(SourceKind, Claim)], broad: &Broad) -> Vec<PackageRef> {
    let windows = broad.windows.as_deref().map(folder_key);
    let exact: HashSet<String> = broad.exact.iter().map(|f| folder_key(f)).collect();
    let scored: Vec<(usize, PackageRef)> = claims
        .iter()
        .filter_map(|(source, claim)| {
            let depth = match &claim.folder {
                None => usize::MAX,
                Some(folder) => {
                    let key = folder_key(folder);
                    if too_broad(&key, windows.as_deref(), &exact) {
                        return None;
                    }
                    key.len()
                }
            };
            Some((
                depth,
                PackageRef {
                    source: *source,
                    id: claim.id.clone(),
                },
            ))
        })
        .collect();
    let Some(deepest) = scored.iter().map(|(depth, _)| *depth).max() else {
        return Vec::new();
    };
    let mut top: Vec<PackageRef> = Vec::new();
    for (depth, package) in scored {
        let seen = top
            .iter()
            .any(|p| p.source == package.source && p.id.eq_ignore_ascii_case(&package.id));
        if depth == deepest && !seen {
            top.push(package);
        }
    }
    let managers = top.iter().filter(|p| p.source != SourceKind::Arp).count();
    let deciding = if managers > 0 { managers } else { top.len() };
    if deciding > 1 {
        return Vec::new();
    }
    // Stable: the package manager first, then the same folder's entry.
    top.sort_by_key(|p| p.source == SourceKind::Arp);
    top
}

/// The install folders of Add/Remove Programs entries, each with the id the
/// caller gives it, found as the leftover scan finds them: a Steam game's
/// folder is the game's own, never Steam's.
pub fn arp_folders<'a>(
    entries: impl IntoIterator<Item = (&'a crate::sources::windows::arp::RawEntry, String)>,
) -> Vec<(PathBuf, String)> {
    entries
        .into_iter()
        .filter_map(|(entry, id)| {
            crate::cleanup::hints::from_arp(entry, Vec::new(), &crate::cleanup::steam::read_file)
                .install_dir
                .map(|dir| (dir, id))
        })
        .collect()
}

// ── Joining entries to packages ─────────────────────────────────────────────

/// The installed list, grouped, read once and looked up by package.
struct Installed {
    apps: Vec<App>,
    by_ref: HashMap<(SourceKind, String), usize>,
}

impl Installed {
    fn read(store: &Store) -> Installed {
        let apps = store.installed().apps;
        let mut by_ref = HashMap::new();
        for (i, app) in apps.iter().enumerate() {
            for edition in &app.editions {
                by_ref
                    .entry((edition.package.source, edition.package.id.to_lowercase()))
                    .or_insert(i);
            }
        }
        Installed { apps, by_ref }
    }

    fn find(&self, package: &PackageRef) -> Option<&App> {
        self.by_ref
            .get(&(package.source, package.id.to_lowercase()))
            .map(|&i| &self.apps[i])
    }

    /// The app a claim names. A package pacman owns that no repository
    /// provides is listed by the AUR source, so it is looked for there too.
    fn app_of(&self, claim: &PackageRef) -> Option<(PackageRef, &App)> {
        if let Some(app) = self.find(claim) {
            return Some((claim.clone(), app));
        }
        if claim.source == SourceKind::Pacman {
            let aur = PackageRef {
                source: SourceKind::Aur,
                id: claim.id.clone(),
            };
            return self.find(&aur).map(|app| (aur, app));
        }
        None
    }
}

type Owner = (StartupOwner, Option<Picture>);

/// The owner the page draws for an entry the sources claimed. A claim the
/// installed list knows gives the application's name and icon, a package
/// manager's edition before an Add/Remove Programs one. A claim it does not
/// know is still the package that owns the file, named by its id.
fn choose_owner(claims: &[PackageRef], installed: Option<&Installed>) -> Option<Owner> {
    let first = claims.first()?;
    if let Some(installed) = installed {
        let mut known: Vec<(PackageRef, &App)> =
            claims.iter().filter_map(|c| installed.app_of(c)).collect();
        // Stable: among package managers, the store's own order.
        known.sort_by_key(|(r, _)| r.source == SourceKind::Arp);
        if let Some((package, app)) = known.into_iter().next() {
            return Some((
                StartupOwner {
                    package,
                    name: app.name.clone(),
                },
                app.icon.clone(),
            ));
        }
    }
    Some((
        StartupOwner {
            package: first.clone(),
            name: first.id.clone(),
        },
        None,
    ))
}

/// Ask every source which of the paths it owns, once for the whole list,
/// and give each entry the claims that decide its owner ([`best_claims`])
/// for the first of its paths that has any, after a Store task's own
/// package, which is its owner whatever else claims the program.
fn claims(
    store: &Store,
    raws: &[Raw],
    lookups: &dyn Fn(&Raw) -> Vec<PathBuf>,
    broad: &Broad,
) -> Vec<Vec<PackageRef>> {
    let per_raw: Vec<Vec<PathBuf>> = raws.iter().map(lookups).collect();
    let mut all: Vec<PathBuf> = per_raw.iter().flatten().cloned().collect();
    all.sort();
    all.dedup();
    let mut found: HashMap<PathBuf, Vec<(SourceKind, Claim)>> = HashMap::new();
    if !all.is_empty() {
        for source in &store.sources {
            for claim in source.owners_of(&all) {
                found
                    .entry(claim.path.clone())
                    .or_default()
                    .push((source.kind(), claim));
            }
        }
    }
    raws.iter()
        .zip(&per_raw)
        .map(|(raw, paths)| {
            if let Location::StoreTask { family, .. } = &raw.location {
                return vec![PackageRef {
                    source: SourceKind::Msix,
                    id: family.clone(),
                }];
            }
            paths
                .iter()
                .filter_map(|p| found.get(p))
                .map(|claimed| best_claims(claimed, broad))
                .find(|best| !best.is_empty())
                .unwrap_or_default()
        })
        .collect()
}

/// Judge the entries and pair each with what it was read from, sorted as
/// the page lists them.
fn judge(
    raws: Vec<Raw>,
    claims: &[Vec<PackageRef>],
    installed: Option<&Installed>,
    platform: Platform,
    system_root: &Path,
) -> Vec<(Raw, StartupEntry)> {
    let owners: HashMap<String, Owner> = raws
        .iter()
        .zip(claims)
        .filter_map(|(raw, claims)| {
            choose_owner(claims, installed).map(|o| (entry_id(raw.kind, &raw.location), o))
        })
        .collect();
    let owner_of = |raw: &Raw| owners.get(&entry_id(raw.kind, &raw.location)).cloned();
    let entries = assemble(raws.clone(), &owner_of, platform, system_root);
    let mut by_id: HashMap<String, Vec<Raw>> = HashMap::new();
    for raw in raws {
        by_id
            .entry(entry_id(raw.kind, &raw.location))
            .or_default()
            .push(raw);
    }
    entries
        .into_iter()
        .filter_map(|entry| {
            let raw = by_id.get_mut(&entry.id)?.pop()?;
            Some((raw, entry))
        })
        .collect()
}

fn report_of(pairs: Vec<(Raw, StartupEntry)>, unreadable: Vec<String>) -> StartupReport {
    StartupReport {
        available: true,
        note: None,
        entries: pairs.into_iter().map(|(_, e)| e).collect(),
        unreadable,
    }
}

// ── Windows ─────────────────────────────────────────────────────────────────

/// The Windows folder the view reports, or, when it will not say, a path
/// nothing lies inside, with a sentence for the page.
fn system_root(view: &dyn StartupView, unreadable: &mut Vec<String>) -> PathBuf {
    match view.windows_folder() {
        Some(root) => root,
        None => {
            unreadable.push(NO_WINDOWS_FOLDER.to_string());
            PathBuf::new()
        }
    }
}

fn windows_pairs(
    store: &Store,
    view: &dyn StartupView,
    names: bool,
    only: Option<&str>,
    unreadable: &mut Vec<String>,
) -> Vec<(Raw, StartupEntry)> {
    let mut raws = read_windows(view, unreadable);
    if let Some(id) = only {
        raws.retain(|r| entry_id(r.kind, &r.location) == id);
    }
    let root = system_root(view, unreadable);
    let claims = claims(
        store,
        &raws,
        &|raw| raw.program.iter().cloned().collect(),
        &view.broad_folders(),
    );
    let installed = (names && !raws.is_empty()).then(|| Installed::read(store));
    judge(raws, &claims, installed.as_ref(), Platform::Windows, &root)
}

/// A program's own icon, for an entry whose owner has none: only an `.exe`
/// that is there, cached by its path, size and date so that it is read once.
fn exe_icon(view: &dyn StartupView, program: &Path, cache: &Path) -> Option<Picture> {
    if !program.to_string_lossy().to_lowercase().ends_with(".exe") {
        return None;
    }
    let info = view.file_info(program)?;
    let stamp = info.size.rotate_left(32) ^ info.modified.unwrap_or(0) as u64;
    let reference = crate::sources::windows::icon::Reference {
        path: program.to_path_buf(),
        wanted: crate::sources::windows::pe::Wanted::Nth(0),
    };
    crate::sources::windows::icon::cached_stamped(cache, &reference, stamp).map(Picture::File)
}

fn windows_icons(view: &dyn StartupView, pairs: &mut [(Raw, StartupEntry)], cache: &Path) {
    for (raw, entry) in pairs {
        if entry.icon.is_none()
            && let Some(program) = &raw.program
        {
            entry.icon = exe_icon(view, program, cache);
        }
    }
}

/// Everything that starts on Windows, read through `view`.
pub fn windows_report(
    store: &Store,
    view: &dyn StartupView,
    show_system: bool,
    cache: &Path,
) -> StartupReport {
    let mut unreadable = Vec::new();
    let mut pairs = windows_pairs(store, view, true, None, &mut unreadable);
    if !show_system {
        pairs.retain(|(_, e)| !e.system);
    }
    windows_icons(view, &mut pairs, cache);
    report_of(pairs, unreadable)
}

/// One Windows entry read afresh by id, without names or icons.
pub fn windows_entry(
    store: &Store,
    view: &dyn StartupView,
    id: &str,
) -> Result<(Raw, StartupEntry)> {
    // The planner needs the entry and how it is judged, not who owns it,
    // so only the id's kind is read and no source is asked.
    let _ = store;
    let focused = super::switch::Focused::new(view, super::kind_of(id));
    let mut raws = read_windows(&focused, &mut Vec::new());
    raws.retain(|r| entry_id(r.kind, &r.location) == id);
    let root = system_root(view, &mut Vec::new());
    let unowned = vec![Vec::new(); raws.len()];
    judge(raws, &unowned, None, Platform::Windows, &root)
        .into_iter()
        .find(|(_, e)| e.id == id)
        .ok_or_else(|| Error::new(CHANGED))
}

/// Where a Windows entry is registered, the folder to open for it, and the
/// value's name when it is a registry value.
fn windows_location(location: &Location) -> (String, Option<PathBuf>, Option<String>) {
    let parent = |path: &Path| {
        crate::sources::windows::arp::windows_parent(&path.to_string_lossy()).map(PathBuf::from)
    };
    match location {
        Location::Registry { hive, key, value } => {
            (key_text(*hive, key), None, Some(value.clone()))
        }
        Location::File(path) => (path.to_string_lossy().into_owned(), parent(path), None),
        Location::PolicyIni { file, .. } => {
            (file.to_string_lossy().into_owned(), parent(file), None)
        }
        Location::Task(path) => (path.clone(), None, None),
        Location::Service(name) => (
            format!(r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\{name}"),
            None,
            None,
        ),
        Location::StoreTask { family, task } => (
            format!(r"HKEY_CURRENT_USER\{STORE_STATE}\{family}\{task}"),
            None,
            None,
        ),
        Location::Unit { name, .. } => (name.clone(), None, None),
    }
}

/// Everything Brokey can read about one Windows entry, read afresh.
pub fn windows_detail(
    store: &Store,
    view: &dyn StartupView,
    id: &str,
    cache: &Path,
) -> Result<StartupDetail> {
    let mut unreadable = Vec::new();
    let mut pairs = windows_pairs(store, view, true, Some(id), &mut unreadable);
    let at = pairs
        .iter()
        .position(|(_, e)| e.id == id)
        .ok_or_else(|| Error::new(CHANGED))?;
    windows_icons(view, &mut pairs[at..=at], cache);
    let (raw, entry) = pairs.swap_remove(at);
    let root = view.windows_folder();

    let (location, open, value) = windows_location(&raw.location);
    let mut facts = Facts::new(&raw, &location);
    if let Some(value) = value {
        facts.add("Value", value, true);
    }
    let mut running = None;
    if let Some(program) = &raw.program {
        facts.program(&raw, &entry);
        if view.exists(program) {
            let inside = root
                .as_deref()
                .is_some_and(|r| classify::inside_system_root(program, r));
            let version = view.version_info(program).unwrap_or_default();
            let company = trimmed(version.company.clone());
            // Outside the Windows folder no signature is verified, so none
            // is claimed either way.
            let (publisher, signature) = if inside {
                let signature = match &raw.signer {
                    Some(signer) => format!("Signed by {signer}"),
                    None => "Not signed".to_string(),
                };
                (raw.signer.clone().or(company), signature)
            } else {
                (company, "Not checked".to_string())
            };
            if let Some(publisher) = publisher.or_else(|| trimmed(raw.publisher.clone())) {
                facts.add("Publisher", publisher, false);
            }
            facts.add("Signature", signature, false);
            if let Some(v) = trimmed(version.version) {
                facts.add("Version", v, true);
            }
            if let Some(d) = trimmed(version.description) {
                facts.add("File description", d, false);
            }
            if let Some(info) = view.file_info(program) {
                facts.add("Size", size_text(info.size), false);
                if let Some(when) = info
                    .modified
                    .and_then(unix_to_filetime)
                    .and_then(|ft| view.to_local(ft))
                    .and_then(filetime_text)
                {
                    facts.add("Modified", when, false);
                }
            }
            running = view.running(program);
        } else {
            facts.add("File", NO_LONGER_THERE, false);
            running = Some(false);
        }
    } else if let Some(publisher) = trimmed(raw.publisher.clone()) {
        facts.add("Publisher", publisher, false);
    }

    // A script, or a program that is itself a script file, is shown as text.
    let script = entry.script.clone().or_else(|| {
        raw.program.clone().filter(|p| {
            let text = p.to_string_lossy();
            has_script_extension(&text) && !text.to_lowercase().ends_with(".exe")
        })
    });
    let preview_text = script
        .and_then(|s| view.read_head(&s, PREVIEW_BYTES))
        .map(|t| preview(&t));

    Ok(StartupDetail {
        entry,
        facts: facts.done(),
        location,
        open,
        running,
        preview: preview_text,
    })
}

// ── Linux ───────────────────────────────────────────────────────────────────

fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// A unit that is off with no link is kept only when it is masked or Brokey
/// switched it off; every other unit the system never enabled stays out.
fn keeps_off_unit(raw: &Raw, switched_off: &HashSet<String>) -> bool {
    let unit = matches!(
        raw.kind,
        StartupKind::SystemUnit | StartupKind::UserUnit | StartupKind::Timer
    );
    if !unit || raw.on {
        return true;
    }
    let masked = raw
        .linux
        .as_ref()
        .is_some_and(|l| l.held.as_deref() == Some(MASKED));
    masked || switched_off.contains(&entry_id(raw.kind, &raw.location))
}

/// The file a program name runs, found on `PATH` under the root, as a
/// logical path. An absolute path is taken as it is.
fn resolve_program(machine: &LinuxMachine, program: &Path) -> Option<PathBuf> {
    let text = slash(program);
    if text.starts_with('/') {
        return Some(PathBuf::from(text));
    }
    if text.is_empty() || text.contains('/') {
        return None;
    }
    machine.path.iter().find_map(|dir| {
        let logical = super::linux::j(dir, &text);
        machine
            .roots
            .root
            .join(logical.trim_start_matches('/'))
            .is_file()
            .then(|| PathBuf::from(logical))
    })
}

/// What a program entry runs, for finding its package: the script when an
/// interpreter runs one, else the program on `PATH`.
fn program_lookup(machine: &LinuxMachine, raw: &Raw) -> Option<PathBuf> {
    let program = raw.program.as_ref()?;
    match super::script_of(program, &raw.args) {
        Some(script) => slash(&script)
            .starts_with('/')
            .then(|| PathBuf::from(slash(&script))),
        None => resolve_program(machine, program),
    }
}

/// The file a registration names: the system file an override stands for,
/// or the file itself.
fn registered_file(raw: &Raw) -> Option<String> {
    raw.linux
        .as_ref()
        .and_then(|l| l.owning_file.clone())
        .or_else(|| match &raw.location {
            Location::File(path) => Some(path.clone()),
            _ => None,
        })
        .map(|p| slash(&p))
}

fn under(path: &str, dir: &str) -> bool {
    let dir = dir.trim_end_matches('/');
    path == dir || path.starts_with(&format!("{dir}/"))
}

/// The paths a package would list for an entry: the `.desktop` or unit
/// file, and the file a link there points at; for a file in the user's own
/// folders, the program it runs.
fn linux_lookups(machine: &LinuxMachine, raw: &Raw) -> Vec<PathBuf> {
    let home = slash(&machine.roots.home);
    match registered_file(raw) {
        Some(file) if !under(&file, &home) => {
            let mut out = vec![PathBuf::from(&file)];
            let real = machine.roots.root.join(file.trim_start_matches('/'));
            if let Ok(target) = std::fs::read_link(real) {
                let target = slash(&target);
                if target.starts_with('/') {
                    out.push(PathBuf::from(target));
                }
            }
            out
        }
        _ => program_lookup(machine, raw).into_iter().collect(),
    }
}

fn linux_pairs(
    store: &Store,
    machine: &LinuxMachine,
    names: bool,
    only: Option<&str>,
    unreadable: &mut Vec<String>,
) -> Vec<(Raw, StartupEntry)> {
    let mut raws = read_linux(&machine.roots, unreadable);
    raws.retain(|r| keeps_off_unit(r, &machine.switched_off));
    if let Some(id) = only {
        raws.retain(|r| entry_id(r.kind, &r.location) == id);
    }
    let all_claims = claims(
        store,
        &raws,
        &|raw| linux_lookups(machine, raw),
        &Broad::default(),
    );
    // A file in /etc/profile.d that a package installed is the system's
    // plumbing; only the ones somebody put there by hand are shown.
    let mut kept_raws = Vec::new();
    let mut kept_claims = Vec::new();
    for (mut raw, claimed) in raws.into_iter().zip(all_claims) {
        let profile_d = raw.kind == StartupKind::ShellFile
            && registered_file(&raw).is_some_and(|f| under(&f, "/etc/profile.d"));
        if profile_d && !claimed.is_empty() {
            continue;
        }
        if let Some(first) = claimed.first() {
            if let Some(linux) = raw.linux.as_mut() {
                linux.explicit = store
                    .source(first.source)
                    .and_then(|s| s.installed_explicitly(&first.id));
            }
            raw.facts.push(StartupFact {
                label: "Package".into(),
                value: first.id.clone(),
                copy: true,
            });
        }
        kept_raws.push(raw);
        kept_claims.push(claimed);
    }
    let installed = (names && !kept_raws.is_empty()).then(|| Installed::read(store));
    judge(
        kept_raws,
        &kept_claims,
        installed.as_ref(),
        Platform::Linux,
        Path::new("/"),
    )
}

/// The `.desktop` file's `Icon=`, through the icon themes under the root.
fn linux_icons(machine: &LinuxMachine, pairs: &mut [(Raw, StartupEntry)]) {
    let mut roots: Option<Vec<PathBuf>> = None;
    for (raw, entry) in pairs {
        if entry.icon.is_some() {
            continue;
        }
        let Some(name) = raw.linux.as_ref().and_then(|l| l.icon.as_deref()) else {
            continue;
        };
        let roots = roots.get_or_insert_with(|| {
            crate::launch::icon_roots_under(&machine.roots.root.join("usr/share/icons"))
        });
        entry.icon = crate::launch::resolve_icon(name, roots).map(Picture::File);
    }
}

/// Everything that starts on Linux.
pub fn linux_report(store: &Store, machine: &LinuxMachine, show_system: bool) -> StartupReport {
    let mut unreadable = Vec::new();
    let mut pairs = linux_pairs(store, machine, true, None, &mut unreadable);
    if !show_system {
        pairs.retain(|(_, e)| !e.system);
    }
    linux_icons(machine, &mut pairs);
    report_of(pairs, unreadable)
}

/// One Linux entry read afresh by id, without names or icons.
pub fn linux_entry(store: &Store, machine: &LinuxMachine, id: &str) -> Result<(Raw, StartupEntry)> {
    linux_pairs(store, machine, false, Some(id), &mut Vec::new())
        .into_iter()
        .find(|(_, e)| e.id == id)
        .ok_or_else(|| Error::new(CHANGED))
}

/// Whether a process runs this file now, from `/proc/*/exe` under the root,
/// both sides canonicalised through the root. `None` when there is no
/// `/proc` to read; see [`running_among`] for the rest.
fn linux_running(machine: &LinuxMachine, program: &Path) -> Option<bool> {
    let proc_dir = machine.roots.root.join("proc");
    let entries = std::fs::read_dir(proc_dir).ok()?;
    let exes = entries
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .bytes()
                .all(|b| b.is_ascii_digit())
        })
        .map(|e| std::fs::read_link(e.path().join("exe")));
    let canonical = |logical: &Path| {
        let real = machine
            .roots
            .root
            .join(slash(logical).trim_start_matches('/'));
        std::fs::canonicalize(&real).unwrap_or(real)
    };
    running_among(program, exes, &canonical)
}

/// `Some(true)` when one of the processes' executables is `program`;
/// `None` when none is but some process's link could not be read, so it
/// might have been; `Some(false)` otherwise. A link that is not there (a
/// kernel thread, a process that has just ended) says nothing. A file
/// replaced since it started reads `<path> (deleted)` and is still that
/// program. `canonical` makes both sides comparable.
fn running_among(
    program: &Path,
    exes: impl Iterator<Item = std::io::Result<PathBuf>>,
    canonical: &dyn Fn(&Path) -> PathBuf,
) -> Option<bool> {
    let wanted = canonical(program);
    let mut unknown = false;
    for exe in exes {
        match exe {
            Ok(target) => {
                let text = slash(&target);
                let text = text.strip_suffix(" (deleted)").unwrap_or(&text);
                if canonical(Path::new(text)) == wanted {
                    return Some(true);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => unknown = true,
        }
    }
    if unknown { None } else { Some(false) }
}

/// Everything Brokey can read about one Linux entry, read afresh.
pub fn linux_detail(store: &Store, machine: &LinuxMachine, id: &str) -> Result<StartupDetail> {
    let mut unreadable = Vec::new();
    let mut pairs = linux_pairs(store, machine, true, Some(id), &mut unreadable);
    let at = pairs
        .iter()
        .position(|(_, e)| e.id == id)
        .ok_or_else(|| Error::new(CHANGED))?;
    linux_icons(machine, &mut pairs[at..=at]);
    let (mut raw, entry) = pairs.swap_remove(at);

    // The reader keeps a script's first lines as a fact; the detail shows
    // them as the preview instead.
    let preview_text = raw
        .facts
        .iter()
        .position(|f| f.label == "Script")
        .map(|i| raw.facts.remove(i).value);
    let file = registered_file(&raw);
    let location = match (&raw.location, &file) {
        (_, Some(file)) => file.clone(),
        (Location::Unit { name, .. }, None) => name.clone(),
        (other, None) => windows_location(other).0,
    };
    let open = file.as_deref().and_then(|f| {
        let parent = f.rsplit_once('/').map(|(dir, _)| dir)?;
        Some(machine.roots.root.join(parent.trim_start_matches('/')))
    });
    let mut facts = Facts::new(&raw, &location);
    let mut running = None;
    if raw.program.is_some() {
        facts.program(&raw, &entry);
        let found = raw
            .program
            .as_deref()
            .and_then(|p| resolve_program(machine, p))
            .filter(|p| {
                machine
                    .roots
                    .root
                    .join(slash(p).trim_start_matches('/'))
                    .is_file()
            });
        match found {
            Some(path) => {
                let real = machine
                    .roots
                    .root
                    .join(slash(&path).trim_start_matches('/'));
                if let Ok(meta) = std::fs::metadata(&real) {
                    facts.add("Size", size_text(meta.len()), false);
                    if let Some(day) = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .and_then(|d| i64::try_from(d.as_secs()).ok())
                        .and_then(unix_to_filetime)
                        .and_then(filetime_text)
                    {
                        // No time zone is read here, so the day alone.
                        facts.add("Modified", day[..10].to_string(), false);
                    }
                }
                running = linux_running(machine, &path);
            }
            None => {
                facts.add("File", NO_LONGER_THERE, false);
                running = Some(false);
            }
        }
    }
    if let Some(publisher) = trimmed(raw.publisher.clone()) {
        facts.add("Publisher", publisher, false);
    }
    Ok(StartupDetail {
        entry,
        facts: facts.done(),
        location,
        open,
        running,
        preview: preview_text,
    })
}

// ── The detail's facts, both platforms ──────────────────────────────────────

/// The facts list being built: the reader's own first, then what the detail
/// reads, never the same label twice.
struct Facts {
    list: Vec<StartupFact>,
}

impl Facts {
    /// The reader's facts, without a "Registered in" that only repeats the
    /// location, and when it starts, in words, if the reader did not say.
    fn new(raw: &Raw, location: &str) -> Facts {
        let mut list: Vec<StartupFact> = raw
            .facts
            .iter()
            .filter(|f| !(f.label == "Registered in" && f.value == location))
            .cloned()
            .collect();
        if !list.iter().any(|f| f.label == "Starts") {
            let when = match raw.when {
                StartupWhen::SignIn => "When you sign in",
                StartupWhen::Boot => "When the machine starts",
                StartupWhen::ShellStart => "Whenever a shell or command prompt opens",
            };
            list.insert(
                0,
                StartupFact {
                    label: "Starts".into(),
                    value: when.into(),
                    copy: false,
                },
            );
        }
        Facts { list }
    }

    fn add(&mut self, label: &str, value: impl Into<String>, copy: bool) {
        let value = value.into();
        if value.trim().is_empty() || self.list.iter().any(|f| f.label == label) {
            return;
        }
        self.list.push(StartupFact {
            label: label.into(),
            value,
            copy,
        });
    }

    /// The program, its arguments and the script it runs.
    fn program(&mut self, raw: &Raw, entry: &StartupEntry) {
        if let Some(program) = &raw.program {
            self.add("Program", program.to_string_lossy(), true);
        }
        if !raw.args.is_empty() {
            self.add("Arguments", raw.args.join(" "), true);
        }
        if let Some(script) = &entry.script {
            self.add("Script file", script.to_string_lossy(), true);
        }
    }

    fn done(self) -> Vec<StartupFact> {
        self.list
    }
}

fn trimmed(text: Option<String>) -> Option<String> {
    text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

/// Unix seconds as a FILETIME, both UTC.
fn unix_to_filetime(unix: i64) -> Option<u64> {
    u64::try_from(unix.checked_add(11_644_473_600)?)
        .ok()?
        .checked_mul(10_000_000)
}

/// A size as a person reads it: "812 bytes", "4.2 MB".
fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes == 1 {
        return "1 byte".to_string();
    }
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

// ── This machine ────────────────────────────────────────────────────────────

#[cfg(windows)]
fn cache_dir() -> PathBuf {
    crate::system::Dirs::new().cache
}

/// [`Store::startup`] on this machine.
pub fn live_report(store: &Store, show_system: bool) -> StartupReport {
    #[cfg(windows)]
    {
        let view = super::LiveStartupView::new();
        windows_report(store, &view, show_system, &cache_dir())
    }
    #[cfg(unix)]
    {
        match LinuxMachine::live() {
            Some(machine) => linux_report(store, &machine, show_system),
            None => StartupReport {
                available: false,
                note: Some(NO_HOME.to_string()),
                ..StartupReport::default()
            },
        }
    }
}

/// [`Store::startup_detail`] on this machine.
pub fn live_detail(store: &Store, id: &str) -> Result<StartupDetail> {
    #[cfg(windows)]
    {
        let view = super::LiveStartupView::new();
        windows_detail(store, &view, id, &cache_dir())
    }
    #[cfg(unix)]
    {
        let machine = LinuxMachine::live().ok_or_else(|| Error::new(NO_HOME))?;
        linux_detail(store, &machine, id)
    }
}

/// [`Store::startup_entry`] on this machine.
pub fn live_entry(store: &Store, id: &str) -> Result<(Raw, StartupEntry)> {
    #[cfg(windows)]
    {
        let view = super::LiveStartupView::new();
        windows_entry(store, &view, id)
    }
    #[cfg(unix)]
    {
        let machine = LinuxMachine::live().ok_or_else(|| Error::new(NO_HOME))?;
        linux_entry(store, &machine, id)
    }
}

#[cfg(test)]
mod tests;
