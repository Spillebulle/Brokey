//! Add/Remove Programs: the three uninstall keys, which between them are
//! the only record of the software a Windows machine has that no package
//! manager put there.
//!
//! This source answers `installed` and `plan(Remove)` and nothing else.
//! The registry knows what is on the machine and has no notion of a newer
//! version, so it never searches and never reports an update.
//!
//! Everything here is a pure function of [`RawEntry`], and is tested against
//! a fixture rather than against whatever happens to be installed on the
//! machine running the tests, with three exceptions: [`read`], which is what
//! turns the registry into a `RawEntry` in the first place;
//! [`msiexec_program`], which asks the machine for its own system directory
//! rather than for anything installed on it; and [`icon`], which is the only
//! thing in this module that touches the disk at all and the only one that
//! writes. It hands the entry's `DisplayIcon` value to [`icon::reference`]
//! to be parsed, which is pure, and then to [`icon::cached`], which reads
//! the file that value names and writes an `.ico` into the cache directory.
//! [`to_package`] calls it on every entry, so listing what is installed
//! reads a file per application and can leave new files behind.
//! `msiexec_program` still has a machine-dependent test beside its
//! fixture-driven callers, in this same module, because it is the only test
//! that would catch a mistake in the syscall behind it; `icon` is covered by
//! `icon.rs`'s own tests, which write their sources into a temporary
//! directory.

use super::icon;
use crate::model::{Command, Op, Package, PackageKind, Picture, SourceKind, Step};
use crate::{Error, Query, Result, Source, SourceStatus, Update};
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// Which of the three uninstall keys an entry came from. It is part of the
/// package id, because the same key name can appear in more than one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Hive {
    /// `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall`
    Machine,
    /// The same under `WOW6432Node`: 32-bit software on a 64-bit machine.
    Machine32,
    /// `HKCU\...`: installed for this user, and removable without elevating.
    User,
}

impl Hive {
    pub fn id(self) -> &'static str {
        match self {
            Hive::Machine => "HKLM",
            Hive::Machine32 => "HKLM32",
            Hive::User => "HKCU",
        }
    }

    /// Removing something the whole machine has needs Administrator;
    /// removing something only this user has does not.
    pub fn needs_elevation(self) -> bool {
        !matches!(self, Hive::User)
    }
}

/// One uninstall key, as its values stand. Nothing is interpreted here.
#[derive(Clone, Debug, Deserialize)]
pub struct RawEntry {
    pub hive: Hive,
    /// The key's own name: an MSI ProductCode in braces, or a word the
    /// installer chose. Unique within its hive.
    pub key_name: String,
    pub display_name: Option<String>,
    pub display_version: Option<String>,
    pub publisher: Option<String>,
    /// Empty for 221 of the reference machine's 317 entries. Never trusted
    /// on its own; see `install_dir`.
    pub install_location: Option<String>,
    pub uninstall_string: Option<String>,
    pub quiet_uninstall_string: Option<String>,
    /// `1` when the Windows Installer owns this product. It is the flag
    /// Windows itself sets, and the only trustworthy way to tell a real MSI
    /// from an entry that merely happens to be keyed by a GUID, which the
    /// driver packages on the reference machine are.
    #[serde(default, deserialize_with = "registry_number")]
    pub windows_installer: Option<u32>,
    /// A path to an `.exe` or `.ico`, optionally followed by `,` and a
    /// resource index.
    pub display_icon: Option<String>,
    #[serde(default, deserialize_with = "registry_number")]
    pub system_component: Option<u32>,
    pub parent_key_name: Option<String>,
    /// "Security Update", "Update", "Hotfix" for the things Windows
    /// installed itself.
    pub release_type: Option<String>,
    /// Kilobytes, as the registry stores it.
    #[serde(default, deserialize_with = "registry_number")]
    pub estimated_size: Option<u64>,
    pub url_info_about: Option<String>,
}

/// Whether this key is software a person would say they installed.
///
/// The reference machine has 343 keys and 317 with a name, of which 160 are
/// `SystemComponent`. What is left is roughly 157 applications. Each rule
/// here has a fixture entry where it fires and the fixture as a whole has a
/// test that the count does not drift.
pub fn is_application(e: &RawEntry) -> bool {
    if e.display_name.as_deref().unwrap_or("").trim().is_empty() {
        return false;
    }
    // Settings hides these and so does the store: runtimes, redistributables
    // and the plumbing of larger suites.
    if e.system_component.unwrap_or(0) != 0 {
        return false;
    }
    // A part of something else that has its own entry. Listing it would
    // show one application twice.
    if e.parent_key_name.is_some() {
        return false;
    }
    // Windows installed these itself and Brokey does not manage them. Only
    // the three the spec names: a fourth value needs a fixture entry where
    // it fires before it is added here.
    if matches!(
        e.release_type.as_deref(),
        Some("Security Update") | Some("Update") | Some("Hotfix")
    ) {
        return false;
    }
    true
}

/// Split a registry command line into a program and its arguments, the way
/// Windows does it: a leading quoted token may hold spaces, everything
/// after is split on whitespace. `None` when there is nothing to run.
///
/// This matters more than it looks. An uninstall string of
/// `"C:\Program Files\X\unins.exe" /S` split naively runs `C:\Program`.
pub fn split_command_line(s: &str) -> Option<(String, Vec<String>)> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let (program, rest) = if let Some(after) = s.strip_prefix('"') {
        let (program, rest) = after.split_once('"')?;
        (program.to_string(), rest)
    } else {
        match s.split_once(char::is_whitespace) {
            Some((program, rest)) => (program.to_string(), rest),
            None => (s.to_string(), ""),
        }
    };
    if program.is_empty() {
        return None;
    }
    let args = rest.split_whitespace().map(str::to_string).collect();
    Some((program, args))
}

/// Read a registry command line the way `CreateProcess` reads it, which is
/// how Windows itself runs an uninstall string. Pure: `exists` answers
/// whether a path names a file, so every case is a fixture.
///
/// A quoted program is [`split_command_line`]'s. An unquoted one may still
/// hold spaces: Steam, Plex, WinRAR and Tesseract write
/// `C:\Program Files (x86)\Steam\uninstall.exe` with no quotes, and split on
/// the first space that runs `C:\Program`. So, in order:
///
/// 1. As `CreateProcess` does, the prefixes that end at a space, shortest
///    first, each as written and with `.exe` added when it has no extension
///    of its own; the first that names a file is the program.
/// 2. When none does (a machine where the file has gone, or a host that is
///    not Windows), the program ends at the first `.exe` followed by a space
///    or the end, which is what every such value on the reference machine
///    looks like.
/// 3. Otherwise the first word, as before.
pub fn read_command_line(
    line: &str,
    exists: &dyn Fn(&str) -> bool,
) -> Option<(String, Vec<String>)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('"') {
        return split_command_line(line);
    }
    let rest_after = |end: usize| -> Vec<String> {
        line[end..].split_whitespace().map(str::to_string).collect()
    };
    let ends = line
        .char_indices()
        .filter(|(_, c)| c.is_whitespace())
        .map(|(i, _)| i)
        .chain(std::iter::once(line.len()));
    for end in ends {
        let candidate = &line[..end];
        if candidate.trim().is_empty() {
            continue;
        }
        if exists(candidate) {
            return Some((candidate.to_string(), rest_after(end)));
        }
        let has_extension = windows_file_name(candidate).contains('.');
        if !has_extension {
            let with_exe = format!("{candidate}.exe");
            if exists(&with_exe) {
                return Some((with_exe, rest_after(end)));
            }
        }
    }
    let lower = line.to_ascii_lowercase();
    let exe_end = lower
        .match_indices(".exe")
        .map(|(i, _)| i + 4)
        .find(|&end| line[end..].is_empty() || line[end..].starts_with(char::is_whitespace));
    match exe_end {
        Some(end) => Some((line[..end].to_string(), rest_after(end))),
        None => split_command_line(line),
    }
}

/// [`read_command_line`] against this machine's disk. Off Windows nothing
/// a registry names is on the disk, so only the shape is read.
pub fn command_line(line: &str) -> Option<(String, Vec<String>)> {
    read_command_line(line, &file_exists)
}

#[cfg(windows)]
fn file_exists(path: &str) -> bool {
    std::path::Path::new(path).is_file()
}

#[cfg(not(windows))]
fn file_exists(_path: &str) -> bool {
    false
}

/// The last component of a Windows path, as text.
fn windows_file_name(path: &str) -> &str {
    match path.rfind(['\\', '/']) {
        Some(cut) => &path[cut + 1..],
        None => path,
    }
}

/// The directory part of a Windows path, as text.
///
/// `std::path::Path` cannot do this. Off Windows a backslash is an ordinary
/// character, so `Path::new(r"C:\Program Files\X\unins.exe").parent()` answers
/// `Some("")` and every derivation below would be quietly wrong on the machine
/// most of this project's tests run on. These strings come out of a Windows
/// registry and describe a Windows machine whatever host is reading them, so
/// the splitting is spelt out and behaves the same everywhere.
///
/// Takes a path to a file. Given a path that already ends in a separator it
/// answers that same directory rather than its parent, which no caller here
/// wants and none asks for: the only input is an executable path out of
/// [`split_command_line`].
pub(crate) fn windows_parent(path: &str) -> Option<String> {
    let cut = path.rfind(['\\', '/'])?;
    Some(windows_dir(&path[..cut]))
}

/// A directory as text, with any trailing separator removed unless removing
/// it would change which directory is named.
///
/// `C:\` is a drive's root and `C:` is that drive's current directory, which
/// is somewhere else entirely and is never what a registry value meant. A
/// leftover scan reads [`install_dir`], so the difference between the two is
/// the difference between one folder and a whole drive.
fn windows_dir(text: &str) -> String {
    let trimmed = text.trim_end_matches(['\\', '/']);
    if trimmed.is_empty() || trimmed.ends_with(':') {
        format!("{trimmed}\\")
    } else {
        trimmed.to_string()
    }
}

/// The file name without its extension, as text, for the reason given on
/// [`windows_parent`].
fn windows_file_stem(path: &str) -> &str {
    let name = match path.rfind(['\\', '/']) {
        Some(cut) => &path[cut + 1..],
        None => path,
    };
    match name.rfind('.') {
        // A leading dot is the whole name, not an empty stem.
        Some(dot) if dot > 0 => &name[..dot],
        _ => name,
    }
}

/// Whether a program is the Windows Installer rather than the
/// application's own uninstaller.
fn is_msiexec(program: &str) -> bool {
    windows_file_stem(program).eq_ignore_ascii_case("msiexec")
}

/// Where the application lives.
///
/// `InstallLocation` is empty for 221 of the reference machine's 317
/// entries, including every NSIS-built application on it, so the directory
/// of the uninstaller is the first answer and `InstallLocation` the
/// fallback. An `msiexec` uninstaller lives in the Windows directory and
/// says nothing about the application, so it never supplies one.
///
/// The `PathBuf` is a Windows path and is only a path on Windows.
/// Off it, take it apart with [`windows_parent`] rather than with `std::path`.
pub fn install_dir(e: &RawEntry) -> Option<PathBuf> {
    let from_uninstaller = e
        .uninstall_string
        .as_deref()
        .and_then(command_line)
        .filter(|(program, _)| !is_msiexec(program))
        .and_then(|(program, _)| windows_parent(&program))
        .map(PathBuf::from);
    from_uninstaller.or_else(|| {
        e.install_location
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| PathBuf::from(windows_dir(s)))
    })
}

/// The application's own icon, extracted into the cache and served from
/// there.
///
/// `DisplayIcon` is a path, optionally followed by a comma and a resource
/// index. Nothing here asks the shell for the picture: nothing in this
/// codebase does, and believing otherwise is why the index used to be
/// dropped. The index names which icon group the file carries, and 52 of the
/// reference machine's 112 `DisplayIcon` values carry one, so discarding it
/// meant drawing the wrong icon, or none, on nearly half the machine.
/// [`icon::reference`] splits the value into a file and which icon inside it;
/// [`icon::cached`] does the extracting, writing an `.ico` under `cache` that
/// the asset protocol is allowed to serve, which the original path in
/// Program Files is not.
///
/// This value is never used as something to launch: it frequently points at
/// an uninstaller or at a file with no code in it at all.
pub fn icon(e: &RawEntry, cache: &Path) -> Option<Picture> {
    let raw = e.display_icon.as_deref()?;
    let reference = icon::reference(raw)?;
    let path = icon::cached(cache, &reference)?;
    Some(Picture::File(path))
}

/// The fact that names an entry's uninstall key, as [`package_id`] spells it.
/// Every entry carries it, and so does a package manager's package that was
/// matched to an entry, which is how `group.rs` joins the two exactly.
pub const REGISTRY_KEY_FACT: &str = "Registry key";

/// The `DisplayName` and `Publisher` Brokey's own MSI writes, which are the
/// `Name` and `Manufacturer` of the `Package` element in
/// `packaging/windows/brokey.wxs`. A test reads that file and fails if the
/// two drift apart.
pub const SELF_DISPLAY_NAME: &str = "Brokey";
pub const SELF_PUBLISHER: &str = "Brokey contributors";

/// Whether this entry is Brokey's own MSI. The key name cannot say: WiX
/// generates a new ProductCode for every build, and the UpgradeCode that
/// stays the same is not written to the uninstall key. So it is told by
/// the name and the publisher together, and only for an entry the Windows
/// Installer owns under a well-formed ProductCode, which is what the MSI
/// leaves and what a hand-made key called "Brokey" does not.
pub fn is_self(e: &RawEntry) -> bool {
    e.display_name.as_deref().map(str::trim) == Some(SELF_DISPLAY_NAME)
        && e.publisher.as_deref().map(str::trim) == Some(SELF_PUBLISHER)
        && e.windows_installer == Some(1)
        && product_code(&e.key_name).is_some()
}

/// The id this source uses, naming the hive as well as the key, because the
/// same key name can appear in more than one of the three.
pub fn package_id(e: &RawEntry) -> String {
    format!("{}\\{}", e.hive.id(), e.key_name)
}

/// Whether the entry describes a driver rather than an application. Told by
/// the uninstaller being the Driver Install Frameworks tool, which is the
/// same on every machine, rather than by the display name, which is in the
/// language the machine was installed in.
fn is_driver(e: &RawEntry) -> bool {
    e.uninstall_string
        .as_deref()
        .and_then(command_line)
        .is_some_and(|(program, _)| {
            windows_file_stem(&program)
                .to_ascii_uppercase()
                .starts_with("DPINST")
        })
}

/// Everything the page draws for one entry. The registry records one version
/// and knows nothing about a newer one, so the installed version is also the
/// available version; saying anything else would draw an update that is not
/// there.
pub fn to_package(e: &RawEntry, cache: &Path) -> Package {
    let name = e.display_name.clone().unwrap_or_default();
    let mut p = Package::new(SourceKind::Arp, package_id(e), name);
    p.kind = if is_driver(e) {
        PackageKind::Driver
    } else {
        PackageKind::App
    };
    p.installed = true;
    p.installed_version = e.display_version.clone();
    // The registry records one version and it is the installed one. Saying
    // it is also the available version keeps the Installed page from
    // drawing an update that does not exist.
    p.version = e.display_version.clone();
    p.developer = e.publisher.clone();
    p.homepage = e.url_info_about.clone();
    p.icon = icon(e, cache);
    // EstimatedSize is kilobytes; Package counts bytes.
    p.installed_size = e.estimated_size.map(|kb| kb * 1024);
    if let Some(dir) = install_dir(e) {
        p.facts
            .push(("Installed to".to_string(), dir.display().to_string()));
    }
    p.facts.push((REGISTRY_KEY_FACT.to_string(), package_id(e)));
    p
}

/// How an entry comes off the machine, best route first.
///
/// The two silent routes have to be counted together. On the reference
/// machine 64 of 317 entries carry a `QuietUninstallString` and 204 are
/// named by an MSI ProductCode, and 23 are both, so between them the two
/// cover 64 + 204 - 23 = 245 and leave 72 that need a window the user
/// clicks through. The 23 are the entries with a quiet string *and* a
/// ProductCode, not the 253 without a quiet string that have one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Removal {
    /// The publisher gave a silent switch. Nothing opens.
    Quiet(Command),
    /// The uninstall key carries `WindowsInstaller = 1` and is named by a
    /// well-formed ProductCode, so the Windows Installer removes it silently
    /// whatever the uninstall string says.
    Msi { product_code: String },
    /// The publisher's own uninstaller opens a window the user clicks
    /// through. The interface says so rather than drawing a progress rail.
    Interactive(Command),
    /// A Steam game: `"…\steam.exe" steam://uninstall/<appid>`, carrying the
    /// app id. Run as the user and never through the helper; Steam asks for
    /// its own confirmation.
    Steam(String),
}

/// The Steam app id of an uninstall command that is exactly
/// `"…\steam.exe" steam://uninstall/<digits>`, and of nothing else.
fn steam_app(command: &Command) -> Option<String> {
    if !windows_file_name(&command.program).eq_ignore_ascii_case("steam.exe") {
        return None;
    }
    let [only] = command.args.as_slice() else {
        return None;
    };
    let id = only.strip_prefix("steam://uninstall/")?;
    crate::cleanup::internal::is_steam_app_id(id).then(|| id.to_string())
}

/// Whether a key name is shaped like an MSI ProductCode: braces around a
/// GUID. The shape alone proves nothing, because plenty of things are keyed
/// by a GUID without being MSI products; `removal` asks for the
/// `WindowsInstaller` flag as well.
pub fn product_code(key_name: &str) -> Option<&str> {
    let inner = key_name.strip_prefix('{')?.strip_suffix('}')?;
    let groups: Vec<&str> = inner.split('-').collect();
    let expected = [8, 4, 4, 4, 12];
    if groups.len() != expected.len() {
        return None;
    }
    for (group, length) in groups.iter().zip(expected) {
        if group.len() != length || !group.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
    }
    Some(key_name)
}

fn command(line: &str) -> Option<Command> {
    let (program, args) = command_line(line)?;
    Some(Command {
        program,
        args,
        env: Vec::new(),
        cwd: None,
    })
}

pub fn removal(e: &RawEntry) -> Option<Removal> {
    // First, so that a Steam game never reaches the helper whatever else
    // its key says.
    if let Some(app) = e
        .uninstall_string
        .as_deref()
        .and_then(command)
        .and_then(|c| steam_app(&c))
    {
        return Some(Removal::Steam(app));
    }
    if let Some(quiet) = e.quiet_uninstall_string.as_deref().and_then(command) {
        return Some(Removal::Quiet(quiet));
    }
    // The flag says the Windows Installer owns this product; the shape says
    // the key name is safe to hand it as an argument. A DIFX driver package
    // is keyed by a GUID and has the shape without the flag, and msiexec
    // would fail on it while Brokey reported a silent removal.
    if e.windows_installer == Some(1)
        && let Some(code) = product_code(&e.key_name)
    {
        return Some(Removal::Msi {
            product_code: code.to_string(),
        });
    }
    let interactive = e.uninstall_string.as_deref().and_then(command)?;
    Some(Removal::Interactive(interactive))
}

/// The full path to `msiexec.exe`, which is what an MSI removal runs and
/// the one program in a removal command that the registry does not name in
/// full.
///
/// A path rather than the bare name, because the helper never searches for
/// a program: it refuses anything that is not a full path, so a bare name
/// would fail every MSI removal on the machine (179 of 280 on the
/// development machine's registry).
///
/// The system directory comes from `GetSystemDirectoryW` and not from
/// `%SystemRoot%`. The elevated helper inherits the environment of the
/// unelevated process that started it, so an environment variable is a
/// thing an unprivileged caller can choose, and this one would choose which
/// program runs as Administrator. The kernel's answer cannot be chosen.
#[cfg(windows)]
pub fn msiexec_program() -> String {
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    let mut buffer = [0u16; 260];
    // SAFETY: `buffer` is a writable array of exactly the length passed
    // alongside it, which is what this call is documented to fill.
    let written = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    // Zero is failure, and anything longer than the buffer means it wrote
    // nothing and is reporting the size it wanted. Neither is worth a
    // second attempt: `System32` is not somewhere else on a machine where
    // this fails, and a wrong answer here is worse than a fixed one.
    let directory = if written == 0 || written > buffer.len() {
        r"C:\Windows\System32".to_string()
    } else {
        String::from_utf16_lossy(&buffer[..written])
    };
    format!(r"{directory}\msiexec.exe")
}

/// Off Windows there is no system directory to ask about and no MSI to
/// remove. The bare name keeps `removal_step` an ordinary function of its
/// fixture on the platform where the fixture tests run.
#[cfg(not(windows))]
pub fn msiexec_program() -> String {
    "msiexec.exe".to_string()
}

/// The step that removes the entry. `needs_root` means Administrator here:
/// software the whole machine has needs it, software only this user has
/// does not, which is what keeps the common case free of a prompt.
///
/// `msiexec` is the full path to `msiexec.exe`, which an MSI removal runs
/// and which the registry never names in full. It is a parameter, exactly
/// as `winget::operation_step`'s `program` is, so that this stays a pure
/// function of its fixture: asking the kernel for the system directory in
/// here would make the module's fixture tests depend on the machine that
/// runs them, which is what the module comment at the top promises they do
/// not. [`msiexec_program`] is what both call sites pass, and they must
/// pass the same value: the runner and the helper each build the closed
/// list from this function, and a disagreement between them would refuse
/// every MSI removal after the prompt rather than before it.
pub fn removal_step(e: &RawEntry, msiexec: &str) -> Option<Step> {
    let name = e.display_name.clone().unwrap_or_else(|| e.key_name.clone());
    let command = match removal(e)? {
        // Not `steam.exe` itself: when Steam is not running that process is
        // the Steam client, and the step would last until Steam closed. The
        // address goes to Explorer, which hands it to Steam and returns, and
        // the step after it waits for the key to go.
        Removal::Steam(app) => {
            return Some(Step {
                source: SourceKind::Arp,
                title: format!("Removing {name} through Steam"),
                command: Command {
                    program: crate::cleanup::internal::STEAM_UNINSTALL.to_string(),
                    args: vec![app],
                    env: Vec::new(),
                    cwd: None,
                },
                needs_root: false,
                weight: 10,
            });
        }
        Removal::Quiet(c) | Removal::Interactive(c) => c,
        Removal::Msi { product_code } => Command {
            program: msiexec.to_string(),
            args: vec![
                "/x".to_string(),
                product_code,
                "/qn".to_string(),
                "/norestart".to_string(),
            ],
            env: Vec::new(),
            cwd: None,
        },
    };
    Some(Step {
        source: SourceKind::Arp,
        title: format!("Removing {name}"),
        command,
        needs_root: e.hive.needs_elevation(),
        weight: 10,
    })
}

/// "1 application" or "5 applications". The same shape as
/// `sources/linux/pacman.rs`'s `count`, kept local because that one is
/// private to its own module.
fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// The Add/Remove Programs source. The entries are read once when the
/// source is built, as the pacman source reads its database once.
pub struct Arp {
    pub(crate) entries: Vec<RawEntry>,
    /// Where extracted icons are written. `crate::system::Dirs::new().cache`
    /// on a real machine; a temporary directory in every test, so a test run
    /// never writes into the user's actual cache.
    pub(crate) cache: PathBuf,
}

impl Arp {
    /// Gated because it reads the registry. The `Source` implementation
    /// below is not: it answers from `entries`, so the fixture tests
    /// compile and run on Linux as well.
    #[cfg(windows)]
    pub fn new() -> Arp {
        Arp {
            entries: read(),
            cache: crate::system::Dirs::new().cache,
        }
    }

    /// Built from entries already in hand, with an explicit cache directory
    /// rather than `crate::system::Dirs::new().cache`. Tests use this so
    /// icon extraction writes into a temporary directory instead of the
    /// user's real cache.
    #[cfg(test)]
    pub(crate) fn with_cache(entries: Vec<RawEntry>, cache: PathBuf) -> Arp {
        Arp { entries, cache }
    }

    fn applications(&self) -> impl Iterator<Item = &RawEntry> {
        self.entries.iter().filter(|e| is_application(e))
    }

    fn find(&self, id: &str) -> Option<&RawEntry> {
        self.applications().find(|e| package_id(e) == id)
    }
}

#[cfg(windows)]
impl Default for Arp {
    fn default() -> Arp {
        Arp::new()
    }
}

impl Source for Arp {
    fn kind(&self) -> SourceKind {
        SourceKind::Arp
    }

    fn status(&self) -> SourceStatus {
        let found = self.applications().count();
        SourceStatus {
            kind: SourceKind::Arp,
            available: true,
            reason: None,
            detail: Some(count(found, "application")),
            searchable: false,
            setup: None,
        }
    }

    /// The registry is a record of what is here, not a catalogue of what
    /// could be. Searching it would return only what is already installed,
    /// which the Installed page already shows.
    fn search(&self, _query: &Query) -> Result<Vec<crate::Package>> {
        Ok(Vec::new())
    }

    fn installed(&self) -> Result<Vec<crate::Package>> {
        Ok(self
            .applications()
            .map(|e| to_package(e, &self.cache))
            .collect())
    }

    /// An uninstall key records one version, the installed one, and knows
    /// nothing about a newer one.
    fn updates(&self) -> Result<Vec<Update>> {
        Ok(Vec::new())
    }

    fn details(&self, id: &str) -> Result<crate::Package> {
        self.find(id)
            .map(|e| to_package(e, &self.cache))
            .ok_or_else(|| {
                Error::from_source(
                    SourceKind::Arp,
                    format!(
                        "{id} is not in the uninstall registry. It may have been removed already."
                    ),
                )
            })
    }

    /// The Start Menu shortcut whose target lies inside the directory the
    /// uninstaller lives in. See [`super::shortcut`].
    fn launcher(&self, id: &str) -> Option<crate::launch::Launch> {
        let entry = self.find(id)?;
        super::shortcut::launch_for_entries(&[entry], &super::shortcut::start_menu())
    }

    fn add_remove_entry(&self, package_id: &str) -> Option<RawEntry> {
        self.find(package_id).cloned()
    }

    /// A path inside an application's install folder is that
    /// application's; see [`crate::startup::report::owned_by_folders`].
    fn owners_of(&self, paths: &[PathBuf]) -> Vec<(PathBuf, String)> {
        use crate::startup::report::{arp_folders, broad_folders, owned_by_folders};
        let folders = arp_folders(self.applications().map(|e| (e, package_id(e))));
        owned_by_folders(paths, &folders, &broad_folders())
    }

    /// Removal is the only operation this source has. Any other kind is
    /// nothing for it to do, which is an empty list. An id it does not hold
    /// is a different thing and is an error: an empty list would be carried
    /// to a successful outcome, and the user would be told a removal worked
    /// when nothing had happened.
    fn plan(&self, op: &Op) -> Result<Vec<Step>> {
        let Op::Remove { package } = op else {
            return Ok(Vec::new());
        };
        let entry = self.find(&package.id).ok_or_else(|| {
            Error::from_source(
                SourceKind::Arp,
                format!(
                    "{} is not in the uninstall registry, so there is nothing to remove.",
                    package.id
                ),
            )
        })?;
        Ok(removal_step(entry, &msiexec_program())
            .into_iter()
            .collect())
    }
}

/// A number an installer wrote as text: `"1"`, or `"0x1"` from one that
/// formats like `reg.exe`. Surrounding whitespace is tolerated, nothing else
/// is: a value that is not a number reads as absent, as it did before.
pub fn number_from_text<T: TryFrom<u64>>(text: &str) -> Option<T> {
    let text = text.trim();
    let n = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16).ok()?,
        None => text.parse::<u64>().ok()?,
    };
    T::try_from(n).ok()
}

/// How the fixture spells a registry number, which is how the registry
/// stores one: a JSON number for a `REG_DWORD`, a JSON string for an
/// installer that wrote `REG_SZ` instead. The string goes through
/// [`number_from_text`], exactly as [`read`] treats it, so the fixture
/// exercises the fallback rather than describing it.
fn registry_number<'de, D, T>(deserializer: D) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: TryFrom<u64>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        Dword(u64),
        Text(String),
    }
    Ok(
        Option::<Stored>::deserialize(deserializer)?.and_then(|stored| match stored {
            Stored::Dword(n) => T::try_from(n).ok(),
            Stored::Text(text) => number_from_text(&text),
        }),
    )
}

/// A number from an uninstall key, whatever type the installer stored it
/// as. `windows-registry`'s `get_u32` refuses a `REG_SZ`, and an installer
/// that wrote `SystemComponent` as the string `"1"` would otherwise let a
/// runtime through the filter, as would a string `WindowsInstaller` demote
/// a real MSI to the interactive route. So: a `REG_DWORD`, then a
/// `REG_QWORD`, then text through [`number_from_text`].
#[cfg(windows)]
fn read_dword<T: TryFrom<u64>>(key: &windows_registry::Key, name: &str) -> Option<T> {
    if let Ok(n) = key.get_u32(name) {
        return T::try_from(u64::from(n)).ok();
    }
    if let Ok(n) = key.get_u64(name) {
        return T::try_from(n).ok();
    }
    key.get_string(name)
        .ok()
        .and_then(|text| number_from_text(&text))
}

/// Read the three uninstall keys. The only impure function in the module,
/// and the only one gated: `windows-registry` is a Windows-only dependency,
/// so everything else here stays compiled and tested on both platforms.
#[cfg(windows)]
pub fn read() -> Vec<RawEntry> {
    let mut entries = Vec::new();
    let roots: [(Hive, &windows_registry::Key, &str); 3] = [
        (
            Hive::Machine,
            windows_registry::LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            Hive::Machine32,
            windows_registry::LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            Hive::User,
            windows_registry::CURRENT_USER,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
    ];
    for (hive, root, path) in roots {
        let Ok(key) = root.open(path) else { continue };
        let Ok(names) = key.keys() else { continue };
        for name in names {
            let Ok(sub) = key.open(&name) else { continue };
            entries.push(RawEntry {
                hive,
                key_name: name,
                display_name: sub.get_string("DisplayName").ok(),
                display_version: sub.get_string("DisplayVersion").ok(),
                publisher: sub.get_string("Publisher").ok(),
                install_location: sub.get_string("InstallLocation").ok(),
                uninstall_string: sub.get_string("UninstallString").ok(),
                quiet_uninstall_string: sub.get_string("QuietUninstallString").ok(),
                windows_installer: read_dword(&sub, "WindowsInstaller"),
                display_icon: sub.get_string("DisplayIcon").ok(),
                system_component: read_dword(&sub, "SystemComponent"),
                parent_key_name: sub.get_string("ParentKeyName").ok(),
                release_type: sub.get_string("ReleaseType").ok(),
                estimated_size: read_dword(&sub, "EstimatedSize"),
                url_info_about: sub.get_string("URLInfoAbout").ok(),
            });
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Op, Query, Source};

    fn fixture() -> Vec<RawEntry> {
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/windows/arp/entries.json"
        ))
        .expect("the fixture is checked in beside the source");
        serde_json::from_str(&text).expect("the fixture parses")
    }

    fn named<'a>(entries: &'a [RawEntry], name: &str) -> &'a RawEntry {
        entries
            .iter()
            .find(|e| e.display_name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("{name} is not in the fixture"))
    }

    /// A cache directory for a test to extract icons into, so a test run
    /// never touches the user's real cache. Dropping the returned `TempDir`
    /// removes it; callers keep it alive for as long as the path is used.
    fn tempdir() -> tempfile::TempDir {
        tempfile::tempdir().expect("a temporary directory")
    }

    /// An ordinary application with a name and an uninstaller is kept.
    #[test]
    fn a_plain_application_is_kept() {
        let entries = fixture();
        assert!(is_application(named(&entries, "7-Zip 26.00 (x64)")));
        assert!(is_application(named(&entries, "Obsidian")));
        assert!(is_application(named(&entries, "A per-user application")));
    }

    /// 160 of the reference machine's 317 named entries are
    /// SystemComponent=1: runtimes and redistributables that Settings
    /// itself hides. A store that showed them would be listing plumbing.
    #[test]
    fn a_system_component_is_dropped() {
        let entries = fixture();
        assert!(!is_application(named(
            &entries,
            "Office 16 Click-to-Run Licensing Component"
        )));
    }

    /// An installer that wrote `SystemComponent` as the string `"1"` rather
    /// than a DWORD is still a system component. Read as absent, it would
    /// let a runtime through the filter and onto the Installed page.
    #[test]
    fn a_system_component_written_as_text_is_dropped() {
        let entries = fixture();
        let runtime = named(&entries, "A runtime that wrote SystemComponent as text");
        assert_eq!(runtime.system_component, Some(1));
        assert!(!is_application(runtime));
    }

    /// The same for `WindowsInstaller`: read as absent, a real MSI would be
    /// demoted to its publisher's interactive uninstaller. A string `"0"`
    /// `SystemComponent` beside it keeps it listed, and a hexadecimal
    /// `EstimatedSize` with spaces round it still counts.
    #[test]
    fn an_msi_flag_written_as_text_still_removes_silently() {
        let entries = fixture();
        let msi = named(&entries, "An MSI that wrote WindowsInstaller as text");
        assert_eq!(msi.windows_installer, Some(1));
        assert_eq!(msi.system_component, Some(0));
        assert_eq!(msi.estimated_size, Some(0x800));
        assert!(is_application(msi));
        let Some(Removal::Msi { product_code }) = removal(msi) else {
            panic!("a text WindowsInstaller flag is still the Windows Installer's");
        };
        assert_eq!(product_code, "{0b7e3f6a-2c41-4d8e-9a55-000000000003}");
    }

    /// Brokey's own MSI entry is recognised by its name and publisher on a
    /// key the Windows Installer owns. Another product called Brokey, a
    /// hand-made key, or the same name without the Windows Installer's flag
    /// is not Brokey.
    #[test]
    fn brokey_knows_its_own_entry_and_nothing_else() {
        let entries = fixture();
        let own: Vec<&RawEntry> = entries.iter().filter(|e| is_self(e)).collect();
        assert_eq!(own.len(), 1, "{own:?}");
        assert_eq!(own[0].key_name, "{3D5A2C8E-7B14-4F0A-9C61-2E8B7D4A1F05}");
        assert!(is_application(own[0]), "it is listed like any application");

        let impostor = entries
            .iter()
            .find(|e| e.display_name.as_deref() == Some("Brokey") && e.hive == Hive::User)
            .expect("the fixture has another Brokey");
        assert!(!is_self(impostor), "another publisher's Brokey");

        let unowned = RawEntry {
            windows_installer: None,
            ..own[0].clone()
        };
        assert!(
            !is_self(&unowned),
            "a key the Windows Installer does not own"
        );
        let renamed = RawEntry {
            key_name: "Brokey".to_string(),
            ..own[0].clone()
        };
        assert!(!is_self(&renamed), "a key name that is not a ProductCode");
    }

    /// The two values Brokey recognises itself by are the ones the MSI
    /// writes. A rename in `brokey.wxs` that is not made here would leave
    /// every installed copy unable to see itself.
    #[test]
    fn the_names_brokey_looks_for_are_the_ones_its_installer_writes() {
        let wxs = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packaging/windows/brokey.wxs"
        ))
        .expect("the installer source is in the repository");
        let package = wxs
            .split("<Package ")
            .nth(1)
            .and_then(|rest| rest.split('>').next())
            .expect("brokey.wxs has a Package element");
        assert!(
            package.contains(&format!("Name=\"{SELF_DISPLAY_NAME}\"")),
            "{package}"
        );
        assert!(
            package.contains(&format!("Manufacturer=\"{SELF_PUBLISHER}\"")),
            "{package}"
        );
    }

    /// Steam writes its uninstaller unquoted, with spaces in the path. Split
    /// on the first space it runs `C:\Program`; read as Windows reads it, it
    /// runs Steam's own uninstaller, from Steam's directory.
    #[test]
    fn an_unquoted_uninstaller_with_spaces_is_the_whole_path() {
        let entries = fixture();
        let steam = named(&entries, "Steam");
        let Some(Removal::Interactive(command)) = removal(steam) else {
            panic!("Steam opens its own uninstaller");
        };
        assert_eq!(
            command.program,
            "C:\\Program Files (x86)\\Steam\\uninstall.exe"
        );
        assert!(command.args.is_empty(), "{:?}", command.args);
        assert_eq!(
            install_dir(steam),
            Some(PathBuf::from("C:\\Program Files (x86)\\Steam"))
        );
    }

    /// Plex has spaces in the directory and in the file name, and an
    /// argument after it, which stays an argument.
    #[test]
    fn an_unquoted_uninstaller_keeps_its_arguments() {
        let entries = fixture();
        let plex = named(&entries, "Plex Media Server");
        let Some(Removal::Interactive(command)) = removal(plex) else {
            panic!("Plex opens its own uninstaller");
        };
        assert_eq!(
            command.program,
            "C:\\Program Files\\Plex\\Plex Media Server\\Plex Media Server Uninstaller.exe"
        );
        assert_eq!(command.args, ["/uninstall"]);
        assert_eq!(
            install_dir(plex),
            Some(PathBuf::from("C:\\Program Files\\Plex\\Plex Media Server"))
        );
    }

    /// With the disk asked, as `CreateProcess` asks it: the shortest prefix
    /// ending at a space that names a file wins, with `.exe` added to one
    /// that has no extension, and a directory is not a file.
    #[test]
    fn the_shortest_prefix_that_names_a_file_is_the_program() {
        let on_disk = |path: &str| {
            [
                "C:\\Program Files\\Tesseract-OCR\\tesseract-uninstall.exe",
                "C:\\Program Files\\Odd App\\uninst.exe",
                "C:\\Program.exe",
            ]
            .contains(&path)
        };
        let nothing = |_: &str| false;
        assert_eq!(
            read_command_line(
                "C:\\Program Files\\Tesseract-OCR\\tesseract-uninstall.exe",
                &|p| on_disk(p) && p != "C:\\Program.exe"
            ),
            Some((
                "C:\\Program Files\\Tesseract-OCR\\tesseract-uninstall.exe".to_string(),
                vec![]
            ))
        );
        // No extension written, as Windows allows: `.exe` is tried.
        assert_eq!(
            read_command_line("C:\\Program Files\\Odd App\\uninst /S", &|p| on_disk(p)
                && p != "C:\\Program.exe"),
            Some((
                "C:\\Program Files\\Odd App\\uninst.exe".to_string(),
                vec!["/S".to_string()]
            ))
        );
        // `C:\Program.exe` existing is the hazard Windows warns about, and
        // is exactly what Windows would run, so it is what this reads.
        assert_eq!(
            read_command_line("C:\\Program Files\\Odd App\\uninst /S", &on_disk).map(|(p, _)| p),
            Some("C:\\Program.exe".to_string())
        );
        // Nothing on the disk: the first `.exe` that ends a word.
        assert_eq!(
            read_command_line(
                "C:\\Program Files (x86)\\WinRAR\\uninstall.exe /s",
                &nothing
            ),
            Some((
                "C:\\Program Files (x86)\\WinRAR\\uninstall.exe".to_string(),
                vec!["/s".to_string()]
            ))
        );
        // Not `.exe` inside a directory name.
        assert_eq!(
            read_command_line("C:\\Tools\\app.exe.d\\run.exe /x", &nothing).map(|(p, _)| p),
            Some("C:\\Tools\\app.exe.d\\run.exe".to_string())
        );
    }

    /// A quoted program is already unambiguous and is never re-read, even
    /// when a shorter prefix would name a file.
    #[test]
    fn a_quoted_uninstaller_is_read_as_quoted() {
        let everything = |_: &str| true;
        assert_eq!(
            read_command_line(
                "\"C:\\Program Files\\Obsidian\\Uninstall Obsidian.exe\" /allusers /S",
                &everything
            ),
            Some((
                "C:\\Program Files\\Obsidian\\Uninstall Obsidian.exe".to_string(),
                vec!["/allusers".to_string(), "/S".to_string()]
            ))
        );
        let entries = fixture();
        let Some(Removal::Quiet(command)) = removal(named(&entries, "Obsidian")) else {
            panic!("Obsidian has a quiet uninstaller");
        };
        assert_eq!(
            command.program,
            "C:\\Program Files\\Obsidian\\Uninstall Obsidian.exe"
        );
    }

    /// What counts as a number written as text, and what does not.
    #[test]
    fn a_number_written_as_text_is_read_and_anything_else_is_absent() {
        assert_eq!(number_from_text::<u32>("1"), Some(1));
        assert_eq!(number_from_text::<u32>(" 1 "), Some(1));
        assert_eq!(number_from_text::<u32>("0x1"), Some(1));
        assert_eq!(number_from_text::<u32>("0X1F"), Some(31));
        assert_eq!(number_from_text::<u64>("40960"), Some(40960));
        assert_eq!(number_from_text::<u32>(""), None);
        assert_eq!(number_from_text::<u32>("yes"), None);
        assert_eq!(number_from_text::<u32>("-1"), None);
        assert_eq!(
            number_from_text::<u32>("4294967296"),
            None,
            "too big for a DWORD"
        );
    }

    /// Updates and hotfixes are not software a person installed.
    #[test]
    fn an_update_is_dropped() {
        let entries = fixture();
        assert!(!is_application(named(&entries, "Update for Windows")));
    }

    /// A ParentKeyName means the entry is a part of something else that
    /// has its own entry, so listing it would show one application twice.
    #[test]
    fn a_child_of_another_entry_is_dropped() {
        let entries = fixture();
        assert!(!is_application(named(&entries, "A component of a suite")));
    }

    /// Nothing without a name can be drawn.
    #[test]
    fn an_entry_with_no_display_name_is_dropped() {
        let entries = fixture();
        let nameless = entries
            .iter()
            .find(|e| e.key_name == "NoName")
            .expect("the fixture has one");
        assert!(!is_application(nameless));
    }

    /// Driver packages are kept rather than dropped. They are real things
    /// on the machine and the second spec will want them listed. There is no
    /// driver rule in the filter and there must not be one: a package like
    /// this is kept because it has a name, no SystemComponent, no
    /// ParentKeyName and no ReleaseType, exactly like any other entry. What
    /// this test guards is that nobody later reaches for a name prefix such
    /// as "Windows Driver Package", which would drop every driver on a
    /// machine running in another language.
    #[test]
    fn a_driver_package_is_kept() {
        let entries = fixture();
        let driver = entries
            .iter()
            .find(|e| {
                e.display_name
                    .as_deref()
                    .is_some_and(|n| n.contains("Arduino"))
            })
            .expect("the fixture has one");
        assert!(is_application(driver));
    }

    /// The whole fixture at once, so a heuristic added later cannot quietly
    /// change the answer for everything.
    #[test]
    fn the_fixture_yields_exactly_the_ten_applications() {
        let entries = fixture();
        let kept: Vec<&str> = entries
            .iter()
            .filter(|e| is_application(e))
            .filter_map(|e| e.display_name.as_deref())
            .collect();
        assert_eq!(kept.len(), 10, "{kept:?}");
    }

    /// Windows quoting: a quoted first token can hold spaces, and what
    /// follows is split on whitespace. Getting this wrong means running
    /// "C:\Program" with an argument of "Files\...".
    #[test]
    fn a_quoted_program_with_spaces_splits_correctly() {
        let (program, args) = split_command_line(
            "\"C:\\Program Files\\Obsidian\\Uninstall Obsidian.exe\" /allusers /S",
        )
        .expect("it splits");
        assert_eq!(
            program,
            "C:\\Program Files\\Obsidian\\Uninstall Obsidian.exe"
        );
        assert_eq!(args, ["/allusers", "/S"]);
    }

    /// The DIFX driver uninstallers are unquoted, in 8.3 short form, and
    /// take a path as an argument.
    #[test]
    fn an_unquoted_program_splits_on_whitespace() {
        let (program, args) = split_command_line(
            "C:\\PROGRA~1\\DIFX\\873032~1\\DPINST~1.EXE /u C:\\WINDOWS\\System32\\a.inf",
        )
        .expect("it splits");
        assert_eq!(program, "C:\\PROGRA~1\\DIFX\\873032~1\\DPINST~1.EXE");
        assert_eq!(args, ["/u", "C:\\WINDOWS\\System32\\a.inf"]);
    }

    #[test]
    fn an_empty_command_line_is_not_a_command() {
        assert_eq!(split_command_line("   "), None);
    }

    /// The registry's paths are Windows paths whatever host reads them, so the
    /// splitting is done on the text. `std::path::Path` would answer `Some("")`
    /// for the first of these off Windows, and the install directory would be
    /// silently wrong on the machine most of these tests run on.
    #[test]
    fn a_windows_parent_is_the_same_on_every_host() {
        assert_eq!(
            windows_parent("C:\\Program Files\\7-Zip\\Uninstall.exe"),
            Some("C:\\Program Files\\7-Zip".to_string())
        );
        // Installers write forward slashes too, and Windows accepts them.
        assert_eq!(
            windows_parent("C:/Program Files/7-Zip/Uninstall.exe"),
            Some("C:/Program Files/7-Zip".to_string())
        );
        // The drive's root. "C:" alone would name the drive's current
        // directory, which is somewhere else.
        assert_eq!(windows_parent("C:\\setup.exe"), Some("C:\\".to_string()));
        // The root of the current drive, which a registry value can name.
        assert_eq!(windows_parent("\\setup.exe"), Some("\\".to_string()));
        assert_eq!(windows_parent("setup.exe"), None);
    }

    /// `C:\` and `C:` name different places: the second is the drive's
    /// current directory. A leftover scan reads this value, so trimming the
    /// separator away would point it at a whole drive instead of a folder.
    #[test]
    fn a_drive_root_install_location_keeps_its_separator() {
        let entries = fixture();
        let odd = RawEntry {
            install_location: Some("C:\\".to_string()),
            ..named(&entries, "A per-user application").clone()
        };
        assert_eq!(install_dir(&odd), Some(std::path::PathBuf::from("C:\\")));
    }

    #[test]
    fn a_windows_file_stem_is_the_same_on_every_host() {
        assert_eq!(
            windows_file_stem("C:\\PROGRA~1\\DIFX\\873032~1\\DPINST~1.EXE"),
            "DPINST~1"
        );
        assert_eq!(windows_file_stem("MsiExec.exe"), "MsiExec");
        assert_eq!(windows_file_stem("C:\\bin\\thing"), "thing");
        // A leading dot is the whole name, not an empty stem.
        assert_eq!(windows_file_stem(".gitignore"), ".gitignore");
    }

    /// The directory comes from the uninstaller, because InstallLocation is
    /// empty for 221 of the reference machine's 317 entries.
    #[test]
    fn the_install_directory_comes_from_the_uninstaller() {
        let entries = fixture();
        let obsidian = named(&entries, "Obsidian");
        assert_eq!(obsidian.install_location, None);
        assert_eq!(
            install_dir(obsidian),
            Some(std::path::PathBuf::from("C:\\Program Files\\Obsidian"))
        );
    }

    /// Where both agree, the answer is the same, which is what makes the
    /// derivation safe to rely on.
    #[test]
    fn install_location_and_the_uninstaller_agree_where_both_are_present() {
        let entries = fixture();
        assert_eq!(
            install_dir(named(&entries, "7-Zip 26.00 (x64)")),
            Some(std::path::PathBuf::from("C:\\Program Files\\7-Zip"))
        );
    }

    /// An MSI uninstaller lives in the Windows directory and says nothing
    /// about where the application is, so it is never used as the source of
    /// a directory. InstallLocation is the only answer here.
    #[test]
    fn an_msiexec_uninstaller_never_supplies_a_directory() {
        let entries = fixture();
        let per_user = named(&entries, "A per-user application");
        assert_eq!(
            install_dir(per_user),
            Some(std::path::PathBuf::from(
                "C:\\Users\\test\\AppData\\Local\\Example"
            ))
        );
    }

    /// A `DisplayIcon` naming a file that is not there gives nothing back:
    /// nothing about the value can be extracted without reading a real file.
    /// The path is inside a directory that is created but never written to,
    /// rather than one of the fixture's own paths, because the fixture's
    /// paths are Program Files paths from the reference machine and this
    /// suite also runs on that same machine, where some of them are real.
    /// `a_display_icon_becomes_a_cached_picture_file`, below, is where a
    /// file the test itself wrote goes all the way to a `Picture::File`
    /// under the cache.
    #[test]
    fn a_display_icon_naming_a_file_that_is_not_there_gives_no_icon() {
        let entries = fixture();
        let cache = tempdir();
        let missing = tempdir();
        let mut entry = named(&entries, "Obsidian").clone();
        entry.display_icon = Some(
            missing
                .path()
                .join("nothing-here.exe")
                .display()
                .to_string(),
        );
        assert_eq!(icon(&entry, cache.path()), None);
    }

    #[test]
    fn an_entry_with_no_icon_has_none() {
        let entries = fixture();
        let cache = tempdir();
        assert_eq!(
            icon(named(&entries, "A per-user application"), cache.path()),
            None
        );
    }

    /// The whole way, end to end: a `DisplayIcon` naming a real file the
    /// test wrote produces a `Package` whose icon is a `Picture::File` under
    /// the cache directory, not the original path.
    #[test]
    fn a_display_icon_becomes_a_cached_picture_file() {
        let cache = tempdir();
        let source_dir = tempdir();
        let icon_path = source_dir.path().join("app.ico");
        let mut bytes = vec![0x00, 0x00, 0x01, 0x00];
        bytes.extend_from_slice(b"pretend icon directory bytes");
        std::fs::write(&icon_path, &bytes).unwrap();

        let entries = fixture();
        let mut entry = named(&entries, "Obsidian").clone();
        entry.display_icon = Some(icon_path.display().to_string());

        let package = to_package(&entry, cache.path());
        let Some(Picture::File(path)) = package.icon else {
            panic!("expected a Picture::File icon, got {:?}", package.icon);
        };
        assert!(
            path.starts_with(cache.path()),
            "{} should be under {}",
            path.display(),
            cache.path().display()
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);

        // The index has to reach `cached` through `arp::icon`, not just
        // through `reference` and `cached` separately: a second entry naming
        // the same file with a different index must produce a different
        // cached file. This is what catches `arp::icon` dropping the index
        // and always asking for the first icon, which is the exact defect
        // this task exists to fix.
        let mut second = entry.clone();
        second.display_icon = Some(format!("{},1", icon_path.display()));
        let second_package = to_package(&second, cache.path());
        let Some(Picture::File(second_path)) = second_package.icon else {
            panic!(
                "expected a Picture::File icon, got {:?}",
                second_package.icon
            );
        };
        assert_ne!(
            path, second_path,
            "the same file at two different indices must cache to two different files"
        );
    }

    /// The id names the hive as well as the key, because the same key name
    /// can appear in more than one of the three. The second spec addresses
    /// entries by this id.
    #[test]
    fn the_id_names_the_hive_and_the_key() {
        let entries = fixture();
        assert_eq!(
            package_id(named(&entries, "7-Zip 26.00 (x64)")),
            "HKLM\\7-Zip"
        );
        assert_eq!(
            package_id(named(&entries, "A per-user application")),
            "HKCU\\{6f320b93-ee3c-4826-85e0-000000000002}"
        );
    }

    #[test]
    fn a_package_carries_what_the_page_draws() {
        let entries = fixture();
        let cache = tempdir();
        let p = to_package(named(&entries, "7-Zip 26.00 (x64)"), cache.path());
        assert_eq!(p.source, crate::model::SourceKind::Arp);
        assert_eq!(p.name, "7-Zip 26.00 (x64)");
        assert_eq!(p.installed_version.as_deref(), Some("26.00"));
        assert_eq!(p.version.as_deref(), Some("26.00"));
        assert!(p.installed);
        assert_eq!(p.developer.as_deref(), Some("Igor Pavlov"));
        assert_eq!(p.homepage.as_deref(), Some("https://www.7-zip.org/"));
        assert_eq!(p.kind, crate::model::PackageKind::App);
        // EstimatedSize is kilobytes in the registry and bytes in Package.
        assert_eq!(p.installed_size, Some(5133 * 1024));
    }

    /// A driver package is an application by the filter and a driver by
    /// kind, so the page can tell them apart without reading the name.
    #[test]
    fn a_driver_package_is_marked_as_a_driver() {
        let entries = fixture();
        let driver = entries
            .iter()
            .find(|e| {
                e.display_name
                    .as_deref()
                    .is_some_and(|n| n.contains("Arduino"))
            })
            .expect("the fixture has one");
        let cache = tempdir();
        assert_eq!(
            to_package(driver, cache.path()).kind,
            crate::model::PackageKind::Driver
        );
    }

    /// The quiet string is preferred wherever there is one: nothing opens
    /// and the plan can report honestly that it finished.
    #[test]
    fn a_quiet_uninstall_string_is_preferred() {
        let entries = fixture();
        let Some(Removal::Quiet(command)) = removal(named(&entries, "Obsidian")) else {
            panic!("Obsidian has a quiet uninstall string");
        };
        assert_eq!(
            command.program,
            "C:\\Program Files\\Obsidian\\Uninstall Obsidian.exe"
        );
        assert_eq!(command.args, ["/allusers", "/S"]);
    }

    /// 253 of the reference machine's 317 entries have no quiet string, but
    /// 204 are MSI ProductCodes and msiexec removes those silently. Only 72
    /// are left that genuinely cannot be, which is a quarter of the machine
    /// rather than most of it.
    #[test]
    fn an_msi_without_a_quiet_string_is_still_silent() {
        let entries = fixture();
        let per_user = named(&entries, "A per-user application");
        assert_eq!(per_user.quiet_uninstall_string, None);
        let Some(Removal::Msi { product_code }) = removal(per_user) else {
            panic!("an MSI ProductCode key is removable by msiexec");
        };
        assert_eq!(product_code, "{6f320b93-ee3c-4826-85e0-000000000002}");
    }

    /// The flag alone is not enough either. An entry can say the Windows
    /// Installer owns it and still carry a key name msiexec cannot be given,
    /// and then the only honest route left is the publisher's uninstaller.
    #[test]
    fn the_windows_installer_flag_alone_is_not_an_msi() {
        let entries = fixture();
        let odd = RawEntry {
            quiet_uninstall_string: None,
            windows_installer: Some(1),
            ..named(&entries, "Obsidian").clone()
        };
        let Some(Removal::Interactive(command)) = removal(&odd) else {
            panic!("a key name that is not a ProductCode cannot go to msiexec");
        };
        assert_eq!(
            command.program,
            "C:\\Program Files\\Obsidian\\Uninstall Obsidian.exe"
        );
    }

    /// What is left opens the publisher's own uninstaller, and the
    /// interface says so rather than drawing a rail that cannot move.
    ///
    /// The driver package is the entry that makes this rule load-bearing. Its
    /// key name is a well-formed GUID, so a filter that went on shape alone
    /// would call it an MSI and answer `msiexec /x` on something the Windows
    /// Installer has never heard of. It has no `WindowsInstaller` flag, which
    /// is what settles it.
    #[test]
    fn everything_else_opens_the_publishers_uninstaller() {
        let entries = fixture();
        let driver = entries
            .iter()
            .find(|e| {
                e.display_name
                    .as_deref()
                    .is_some_and(|n| n.contains("Arduino"))
            })
            .expect("the fixture has one");
        let Some(Removal::Interactive(command)) = removal(driver) else {
            panic!("a DIFX driver has no quiet string and is not a Windows Installer product");
        };
        assert_eq!(
            command.program,
            "C:\\PROGRA~1\\DIFX\\873032~1\\DPINST~1.EXE"
        );
    }

    #[test]
    fn an_entry_with_no_uninstaller_at_all_cannot_be_removed() {
        let entries = fixture();
        assert!(removal(named(&entries, "Update for Windows")).is_none());
    }

    /// A key name that merely looks a bit like a GUID is not one. Only the
    /// exact ProductCode shape is treated as an MSI.
    #[test]
    fn a_key_name_that_is_not_a_product_code_is_not_an_msi() {
        let entries = fixture();
        assert!(matches!(
            removal(named(&entries, "7-Zip 26.00 (x64)")),
            Some(Removal::Quiet(_))
        ));
    }

    /// Removing what the whole machine has needs Administrator; removing
    /// what only this user has does not. This is what keeps the common
    /// case free of a prompt.
    #[test]
    fn only_a_machine_wide_entry_needs_elevation() {
        let entries = fixture();
        let machine = removal_step(named(&entries, "Obsidian"), MSIEXEC).expect("a step");
        let user =
            removal_step(named(&entries, "A per-user application"), MSIEXEC).expect("a step");
        assert!(machine.needs_root);
        assert!(!user.needs_root);
        assert_eq!(machine.source, crate::model::SourceKind::Arp);
        assert_eq!(machine.title, "Removing Obsidian");
    }

    /// The path the caller resolves and hands in, so the fixture tests stay
    /// a pure function of the fixture on both platforms.
    const MSIEXEC: &str = r"C:\Windows\System32\msiexec.exe";

    /// `msiexec_program` itself, which the fixture tests deliberately do not
    /// exercise: they are handed a path rather than asking for one. This is
    /// the only test that would catch a length or slicing mistake in the
    /// `unsafe` block, or the hard-coded fallback being taken on a machine
    /// where `GetSystemDirectoryW` answers perfectly well.
    #[cfg(windows)]
    #[test]
    fn msiexec_is_a_real_program_in_the_system_directory() {
        let program = msiexec_program();
        let path = std::path::Path::new(&program);
        assert!(path.is_absolute(), "{program}");
        assert_eq!(
            path.file_name().map(|n| n.to_string_lossy().to_lowercase()),
            Some("msiexec.exe".to_string()),
            "{program}"
        );
        assert!(
            path.is_file(),
            "{program} is not a file, so the system directory was read wrongly"
        );
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
        let parent = path
            .parent()
            .expect("a full path has a parent")
            .to_string_lossy()
            .to_lowercase();
        assert!(
            parent.starts_with(&root.to_lowercase()),
            "{program} is not under {root}"
        );
    }

    #[test]
    fn an_msi_step_runs_msiexec_quietly() {
        let entries = fixture();
        let step =
            removal_step(named(&entries, "A per-user application"), MSIEXEC).expect("a step");
        assert_eq!(step.command.program, MSIEXEC);
        assert_eq!(
            windows_file_stem(&step.command.program).to_lowercase(),
            "msiexec"
        );
        assert_eq!(
            step.command.args,
            [
                "/x",
                "{6f320b93-ee3c-4826-85e0-000000000002}",
                "/qn",
                "/norestart"
            ]
        );
    }

    /// Some of the fixture's `DisplayIcon` paths are real files on the
    /// machine the fixture was recorded from (Obsidian's and the Arduino
    /// driver's, at least), so `installed()` and `details()` below may really
    /// extract an icon here and write it into the returned cache directory,
    /// and not in CI, where none of those paths exist. No test in this group
    /// asserts on `Package::icon`, so no result depends on which machine runs
    /// it; only the side effect (a written file) and the runtime differ. The
    /// caller keeps the returned guard alive for as long as `Arp` is used, so
    /// the directory is removed when the test is done with it rather than
    /// leaked.
    /// An entry with only what removal reads.
    fn entry(hive: Hive, key: &str, name: &str, uninstall: &str) -> RawEntry {
        serde_json::from_value(serde_json::json!({
            "hive": match hive { Hive::Machine => "machine", Hive::Machine32 => "machine32", Hive::User => "user" },
            "key_name": key,
            "display_name": name,
            "uninstall_string": uninstall,
        }))
        .unwrap()
    }

    #[test]
    fn a_steam_game_is_removed_through_steam_as_the_user() {
        let game = entry(
            Hive::Machine32,
            "Steam App 1091500",
            "Cyberpunk 2077",
            r#""C:\Program Files (x86)\Steam\steam.exe" steam://uninstall/1091500"#,
        );
        assert_eq!(removal(&game), Some(Removal::Steam("1091500".to_string())));
        let step = removal_step(&game, "msiexec.exe").unwrap();
        assert!(!step.needs_root, "never through the helper");
        assert_eq!(
            step.command.program,
            crate::cleanup::internal::STEAM_UNINSTALL,
            "handed to Explorer as an address, never steam.exe itself"
        );
        assert_eq!(step.command.args, vec!["1091500"]);
        assert_eq!(step.title, "Removing Cyberpunk 2077 through Steam");
    }

    #[test]
    fn only_exactly_steams_uninstall_command_is_a_steam_removal() {
        for line in [
            // Steam's own uninstaller is an ordinary one.
            r#""C:\Program Files (x86)\Steam\uninstall.exe""#,
            // Another program handed the same address.
            r#""C:\Tools\notsteam.exe" steam://uninstall/10"#,
            // Something besides the address.
            r#""C:\Steam\steam.exe" steam://uninstall/10 -silent"#,
            r#""C:\Steam\steam.exe" steam://uninstall/10x"#,
            r#""C:\Steam\steam.exe" steam://run/10"#,
            r#""C:\Steam\steam.exe" steam://uninstall/"#,
        ] {
            let e = entry(Hive::Machine, "X", "X", line);
            assert!(
                !matches!(removal(&e), Some(Removal::Steam(_))),
                "{line} is not a Steam removal"
            );
        }
    }

    fn source_from_fixture() -> (Arp, tempfile::TempDir) {
        let cache = tempdir();
        let arp = Arp::with_cache(fixture(), cache.path().to_path_buf());
        (arp, cache)
    }

    /// The registry has no notion of a newer version, so this source never
    /// searches and never reports an update. A source that answered either
    /// would be inventing something.
    #[test]
    fn it_neither_searches_nor_updates() {
        let (arp, _cache) = source_from_fixture();
        assert!(arp.search(&Query::new("obsidian")).unwrap().is_empty());
        assert!(arp.updates().unwrap().is_empty());
    }

    #[test]
    fn installed_is_the_filtered_entries_as_packages() {
        let (arp, _cache) = source_from_fixture();
        let installed = arp.installed().unwrap();
        assert_eq!(installed.len(), 10);
        assert!(installed.iter().all(|p| p.installed));
        assert!(
            installed
                .iter()
                .any(|p| p.name == "Obsidian" && p.id == "HKLM\\Obsidian")
        );
    }

    #[test]
    fn details_answers_for_an_id_it_has_and_says_so_for_one_it_does_not() {
        let (arp, _cache) = source_from_fixture();
        assert_eq!(arp.details("HKLM\\Obsidian").unwrap().name, "Obsidian");
        let e = arp.details("HKLM\\Nothing").unwrap_err();
        assert!(e.message.contains("HKLM\\Nothing"), "{}", e.message);
    }

    /// The only operation this source plans. Anything else is a source that
    /// has nothing to do, which is an empty list rather than an error.
    #[test]
    fn it_plans_a_removal_and_nothing_else() {
        let (arp, _cache) = source_from_fixture();
        let reference = crate::model::PackageRef {
            source: SourceKind::Arp,
            id: "HKLM\\Obsidian".to_string(),
        };
        let steps = arp
            .plan(&Op::Remove {
                package: reference.clone(),
            })
            .unwrap();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].title, "Removing Obsidian");

        let install = arp.plan(&Op::Install { package: reference }).unwrap();
        assert!(install.is_empty());
    }

    /// An id this source does not hold is an error rather than an empty
    /// list. Empty means the source has nothing to do, which the Runner
    /// carries to a successful outcome, so a removal that found nothing to
    /// remove would report that it worked.
    #[test]
    fn planning_a_removal_for_an_id_it_does_not_have_says_so() {
        let (arp, _cache) = source_from_fixture();
        let e = arp
            .plan(&Op::Remove {
                package: crate::model::PackageRef {
                    source: SourceKind::Arp,
                    id: "HKLM\\Nothing".to_string(),
                },
            })
            .unwrap_err();
        assert!(e.message.contains("HKLM\\Nothing"), "{}", e.message);
        assert!(e.message.contains("nothing to remove"), "{}", e.message);
    }

    /// Ties `Arp::plan` to `allow`'s closed list, the same way the winget
    /// coverage test in `sources::windows::winget` ties `plan_with` to it.
    /// `Arp`'s `entries` field is `pub(crate)`, so a fixture builds one
    /// without the registry, and this drives every fixture application's
    /// removal through the real `plan` and checks whatever comes back with
    /// `needs_root` against an `Allowed` built the way the runner builds it
    /// (`with_registered_removals`), except sourced from the fixture rather
    /// than the live registry so the test does not depend on what is
    /// installed on the machine running it.
    ///
    /// `Op` has other variants, but `Arp::plan` answers all of them with an
    /// empty list; only `Op::Remove` is exercised here for that reason, the
    /// same as `it_plans_a_removal_and_nothing_else` above.
    #[cfg(windows)]
    #[test]
    fn every_removal_plan_step_that_needs_root_passes_the_closed_list() {
        use crate::transaction::allow::{self, Allowed};

        let (arp, _cache) = source_from_fixture();
        let msiexec = msiexec_program();
        let removals: Vec<Command> = arp
            .entries
            .iter()
            .filter(|e| e.hive.needs_elevation())
            .filter_map(|e| removal_step(e, &msiexec))
            .map(|step| step.command)
            .collect();
        let allowed = Allowed {
            removals,
            ..Allowed::system()
        };

        for entry in arp.applications() {
            let package = crate::model::PackageRef {
                source: SourceKind::Arp,
                id: package_id(entry),
            };
            for step in arp.plan(&Op::Remove { package }).unwrap_or_default() {
                if step.needs_root {
                    let verdict = allow::check_step(&step, &allowed);
                    // A fixture path that is also real on this machine is
                    // judged by its real permissions, and Steam's folder is
                    // one every user may write to. Refusing that is the
                    // closed list working, not the plan's shape failing.
                    if std::path::Path::new(&step.command.program).is_file()
                        && verdict.as_ref().is_err_and(|m| {
                            m.starts_with("The helper refused a program this account can replace")
                        })
                    {
                        continue;
                    }
                    assert_eq!(
                        verdict,
                        Ok(()),
                        "removing {:?} produced a step the closed list refuses: {:?}",
                        entry.display_name,
                        step.command
                    );
                }
            }
        }
    }

    /// The source is always there: the registry is part of Windows. It says
    /// how many applications it found, for the status bar.
    #[test]
    fn it_is_always_available_and_says_how_much_it_found() {
        let (arp, _cache) = source_from_fixture();
        let status = arp.status();
        assert!(status.available);
        assert_eq!(status.reason, None);
        assert_eq!(status.detail.as_deref(), Some("10 applications"));
    }

    /// A machine with exactly one is not told it has "1 applications".
    #[test]
    fn one_application_is_singular() {
        assert_eq!(count(1, "application"), "1 application");
        assert_eq!(count(5, "application"), "5 applications");
    }

    /// The real registry on the machine running the tests. Ignored by
    /// default because its answer depends on what is installed, and run
    /// with `cargo test -- --ignored live_arp` when the parser changes.
    #[test]
    #[ignore]
    #[cfg(windows)]
    fn live_arp_reads_this_machine() {
        let arp = Arp::new();
        let installed = arp.installed().unwrap();
        assert!(
            installed.len() > 10,
            "a real Windows machine has more than ten applications, found {}",
            installed.len()
        );
        assert!(installed.iter().all(|p| !p.name.is_empty()));
        // Every one of them must be removable somehow, or the ladder has a
        // gap that the fixture did not show.
        let stuck: Vec<&str> = arp
            .applications()
            .filter(|e| removal(e).is_none())
            .filter_map(|e| e.display_name.as_deref())
            .collect();
        assert!(stuck.is_empty(), "no route off the machine for {stuck:?}");
    }
}
