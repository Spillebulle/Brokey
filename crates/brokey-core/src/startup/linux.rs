//! What starts on Linux, read from files under a root path.
//!
//! Every reader takes the root as a parameter, so the whole of it runs
//! against a small tree standing for `/` on any OS, and the tests do. The
//! paths a [`Raw`] carries are the logical ones (`/etc/xdg/autostart/x.desktop`,
//! `/home/me/.profile`), never the root-prefixed ones, so the rules that look
//! at a path (the system's own) judge the same text on a real machine and in a
//! fixture.
//!
//! Nothing here starts a program or asks one a question. A link in a
//! `.wants` folder is found by the directory entry's existence, so a plain
//! file of that name stands for one where a checkout cannot make symlinks.

use super::desktop::read_autostart;
use super::scripts::{preview, script_of};
use super::units::read_units;
use super::{LinuxFacts, Location, Raw};
use crate::{Scope, StartupFact, StartupKind, StartupWhen};
use std::cell::RefCell;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Where to read, and which desktop this is.
#[derive(Clone, Debug)]
pub struct LinuxRoots {
    /// Stands for `/`. On a real machine, `/`.
    pub root: PathBuf,
    /// The user's home as a logical path (`/home/me`), not under `root`.
    pub home: PathBuf,
    /// `$XDG_CURRENT_DESKTOP`, split on colons.
    pub desktop: Vec<String>,
    /// The desktop is Plasma 6, where an autostart script is a `.desktop`
    /// file and can be switched.
    pub plasma6: bool,
}

#[cfg(unix)]
impl LinuxRoots {
    /// This machine. `HOME` and `XDG_CURRENT_DESKTOP` are read from the
    /// environment, and Plasma 6 is told from the files it installs (see
    /// [`plasma6_under`]), because nothing here may run a program, and
    /// `plasmashell --version` is one.
    pub fn live() -> Option<LinuxRoots> {
        let home = std::env::var_os("HOME").map(PathBuf::from)?;
        let desktop = std::env::var("XDG_CURRENT_DESKTOP")
            .unwrap_or_default()
            .split(':')
            .filter(|d| !d.is_empty())
            .map(str::to_string)
            .collect();
        let root = PathBuf::from("/");
        let plasma6 = plasma6_under(&root);
        Some(LinuxRoots {
            root,
            home,
            desktop,
            plasma6,
        })
    }
}

/// Plasma 6 is installed when `plasmashell` is and a `libplasma.so.6` sits in
/// a library folder. Plasma 5 ships `libKF5Plasma.so.5` and has no such file.
pub fn plasma6_under(root: &Path) -> bool {
    let at = |p: &str| root.join(p.trim_start_matches('/'));
    if !at("/usr/bin/plasmashell").exists() {
        return false;
    }
    [
        "/usr/lib",
        "/usr/lib64",
        "/usr/lib/x86_64-linux-gnu",
        "/usr/lib/aarch64-linux-gnu",
    ]
    .iter()
    .filter_map(|dir| std::fs::read_dir(at(dir)).ok())
    .flatten()
    .flatten()
    .any(|e| {
        e.file_name()
            .to_string_lossy()
            .starts_with("libplasma.so.6")
    })
}

/// No file Brokey reads is read past this: a script's preview is 40 lines.
const MAX_READ: u64 = 64 * 1024;

/// Join logical path pieces with `/`, whatever OS this runs on.
pub(super) fn j(dir: &str, name: &str) -> String {
    format!("{}/{name}", dir.trim_end_matches('/'))
}

/// The reading side of a root: logical paths in, files under the root out,
/// and a note of everything that could not be read.
pub(super) struct Fs<'a> {
    pub roots: &'a LinuxRoots,
    notes: RefCell<Vec<String>>,
}

impl<'a> Fs<'a> {
    fn new(roots: &'a LinuxRoots) -> Fs<'a> {
        Fs {
            roots,
            notes: RefCell::new(Vec::new()),
        }
    }

    pub fn home(&self) -> String {
        self.roots.home.to_string_lossy().replace('\\', "/")
    }

    fn user_name(&self) -> String {
        self.home().rsplit('/').next().unwrap_or("").to_string()
    }

    fn real(&self, logical: &str) -> PathBuf {
        self.roots.root.join(logical.trim_start_matches('/'))
    }

    pub fn note(&self, sentence: String) {
        let mut notes = self.notes.borrow_mut();
        if !notes.contains(&sentence) {
            notes.push(sentence);
        }
    }

    /// The text of a file, or `None` when there is none. A file that exists
    /// and cannot be read is noted, so it is counted and not skipped.
    pub fn read(&self, logical: &str) -> Option<String> {
        use std::io::Read;
        let path = self.real(logical);
        match std::fs::metadata(&path) {
            Ok(meta) if !meta.is_file() => {
                // A folder where a file should be is counted. A FIFO or a
                // device is never opened: reading it could block.
                if meta.is_dir() {
                    self.note(format!("{logical} could not be read."));
                }
                return None;
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => return None,
            Err(_) => {
                self.note(format!("{logical} could not be read."));
                return None;
            }
        }
        let mut bytes = Vec::new();
        match std::fs::File::open(&path).and_then(|f| f.take(MAX_READ).read_to_end(&mut bytes)) {
            Ok(_) => Some(String::from_utf8_lossy(&bytes).into_owned()),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(_) => {
                self.note(format!("{logical} could not be read."));
                None
            }
        }
    }

    /// The names in a folder, sorted. A folder that is not there is empty.
    pub fn names(&self, logical: &str) -> Vec<String> {
        let mut names = match std::fs::read_dir(self.real(logical)) {
            Ok(entries) => entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect(),
            Err(e) => {
                if e.kind() != ErrorKind::NotFound && e.kind() != ErrorKind::NotADirectory {
                    self.note(format!("{logical} could not be read."));
                }
                Vec::new()
            }
        };
        names.sort();
        names
    }

    /// Whether a directory entry exists, a link to nothing included.
    pub fn present(&self, logical: &str) -> bool {
        std::fs::symlink_metadata(self.real(logical)).is_ok()
    }

    pub fn is_file(&self, logical: &str) -> bool {
        std::fs::metadata(self.real(logical)).is_ok_and(|m| m.is_file())
    }

    /// A link whose target has another file name: an alias of that unit. A
    /// link to `/dev/null` is a mask, not an alias. Links that keep the name
    /// (`/etc/.../x.service` -> `/usr/lib/.../x.service`) are the unit itself.
    pub fn is_alias(&self, logical: &str, name: &str) -> bool {
        let path = self.real(logical);
        if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_symlink()) {
            return false;
        }
        std::fs::read_link(&path).is_ok_and(|target| {
            let target = target.to_string_lossy().replace('\\', "/");
            !target.ends_with("/dev/null") && target.rsplit('/').next() != Some(name)
        })
    }

    /// What `systemctl mask` leaves: a link to `/dev/null`. An empty regular
    /// file of the unit's name is taken for one as well, for a tree that
    /// cannot hold links.
    pub fn is_mask(&self, logical: &str) -> bool {
        let path = self.real(logical);
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            return false;
        };
        if meta.is_symlink() {
            return std::fs::read_link(&path).is_ok_and(|t| {
                t.to_string_lossy()
                    .replace('\\', "/")
                    .ends_with("/dev/null")
            });
        }
        meta.is_file() && meta.len() == 0
    }
}

/// Split a command as `Exec=` and `ExecStart=` write it: words, double
/// quotes with a backslash, and the field codes (`%U`, `%f`) dropped.
pub(super) fn exec_words(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut quoted = false;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '\\' if quoted => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    words.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        words.push(current);
    }
    words
        .into_iter()
        .filter(|w| !(w.len() == 2 && w.starts_with('%') && !w.starts_with("%%")))
        .map(|w| w.replace("%%", "%"))
        .collect()
}

/// Fill in the program and arguments of an entry from its command, and, when
/// the program is an interpreter running a file, the first lines of that file.
pub(super) fn set_program(fs: &Fs, raw: &mut Raw, command: &str) {
    let mut words = exec_words(command).into_iter();
    let Some(program) = words.next() else {
        return;
    };
    raw.args = words.collect();
    let program = PathBuf::from(program);
    if let Some(script) = script_of(&program, &raw.args)
        && let Some(text) = fs.read(&script.to_string_lossy())
    {
        raw.facts.push(StartupFact {
            label: "Script".into(),
            value: preview(&text),
            copy: false,
        });
    }
    raw.program = Some(program);
}

/// Every place on Linux that starts something, as it is registered.
/// `unreadable` takes one sentence for each thing that could not be read or
/// is not read in this version.
pub fn read_linux(roots: &LinuxRoots, unreadable: &mut Vec<String>) -> Vec<Raw> {
    let fs = Fs::new(roots);
    let mut out = Vec::new();
    read_autostart(&fs, &mut out);
    read_kde_scripts(&fs, &mut out);
    read_units(&fs, &mut out);
    read_shell_files(&fs, &mut out);
    read_cron(&fs, &mut out);
    read_rc_local(&fs, &mut out);
    for sentence in fs.notes.into_inner() {
        if !unreadable.contains(&sentence) {
            unreadable.push(sentence);
        }
    }
    out
}

fn file_raw(
    fs: &Fs,
    kind: StartupKind,
    when: StartupWhen,
    scope: Scope,
    path: &str,
    command: &str,
) -> Raw {
    let name = path.rsplit('/').next().unwrap_or(path);
    let mut raw = Raw::new(
        kind,
        when,
        scope,
        name,
        command,
        Location::File(PathBuf::from(path)),
    );
    raw.linux = Some(LinuxFacts {
        plasma6: fs.roots.plasma6,
        ..Default::default()
    });
    raw
}

fn script_fact(raw: &mut Raw, text: &str) {
    raw.facts.push(StartupFact {
        label: "Script".into(),
        value: preview(text),
        copy: false,
    });
}

/// `~/.config/autostart-scripts` on Plasma 5, where a script is read and
/// cannot be switched, and `~/.config/plasma-workspace/env`, which Plasma runs
/// before the session on either version. On Plasma 6 the first folder's
/// scripts have become `.desktop` files, which the autostart reader has. The
/// `shutdown` folder runs when the session ends, not when it starts, so it is
/// not an entry.
fn read_kde_scripts(fs: &Fs, out: &mut Vec<Raw>) {
    let home = fs.home();
    let mut folders = vec![(format!("{home}/.config/plasma-workspace/env"), true)];
    if !fs.roots.plasma6 {
        folders.insert(0, (format!("{home}/.config/autostart-scripts"), false));
    }
    for (dir, held) in folders {
        for name in fs.names(&dir) {
            let path = j(&dir, &name);
            if !fs.is_file(&path) {
                continue;
            }
            let mut raw = file_raw(
                fs,
                StartupKind::KdeScript,
                StartupWhen::SignIn,
                Scope::User,
                &path,
                &path,
            );
            raw.program = Some(PathBuf::from(&path));
            if let Some(text) = fs.read(&path) {
                script_fact(&mut raw, &text);
            }
            if held && let Some(linux) = raw.linux.as_mut() {
                linux.held = Some(
                    "Plasma runs this before the session starts, and Brokey only shows it."
                        .to_string(),
                );
            }
            out.push(raw);
        }
    }
}

/// The lines of a shell file that start a program, as far as a line can say:
/// not a comment, an assignment, `export`, `alias` or part of an `if`.
fn program_lines(text: &str) -> Vec<String> {
    const SYNTAX: &[&str] = &[
        "export",
        "alias",
        "unset",
        "set",
        "local",
        "readonly",
        "declare",
        "typeset",
        "umask",
        "ulimit",
        "shopt",
        "if",
        "then",
        "else",
        "elif",
        "fi",
        "for",
        "do",
        "done",
        "while",
        "until",
        "case",
        "esac",
        "function",
        "return",
        "}",
        "{",
        ";;",
        ":",
        "[",
        "[[",
        "test",
        "source",
        ".",
        "trap",
        "setenv",
        "fish_add_path",
        "end",
        "switch",
        "echo",
        "printf",
    ];
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter(|line| {
            let first = line.split_whitespace().next().unwrap_or("");
            let assignment = first.split_once('=').is_some_and(|(k, _)| {
                !k.is_empty() && k.chars().all(|c| c.is_alphanumeric() || c == '_')
            });
            !assignment && !SYNTAX.contains(&first)
        })
        .map(str::to_string)
        .collect()
}

/// Sign-in shell files. Listed when the file exists, with the lines that
/// start a program as its command, or the file's own path when it has none.
/// The files in `/etc/profile.d` are all listed here; leaving out the ones a
/// package owns is the owner lookup's, which knows the file lists.
fn read_shell_files(fs: &Fs, out: &mut Vec<Raw>) {
    let home = fs.home();
    let mut files: Vec<(String, StartupWhen, Scope)> = [
        (".profile", StartupWhen::ShellStart),
        (".bash_profile", StartupWhen::ShellStart),
        (".zprofile", StartupWhen::ShellStart),
        (".xprofile", StartupWhen::SignIn),
        (".xinitrc", StartupWhen::SignIn),
        (".xsession", StartupWhen::SignIn),
    ]
    .iter()
    .map(|(name, when)| (format!("{home}/{name}"), *when, Scope::User))
    .collect();
    for dir in [
        (format!("{home}/.config/fish/conf.d"), Scope::User),
        ("/etc/profile.d".to_string(), Scope::Machine),
    ] {
        for name in fs.names(&dir.0) {
            files.push((j(&dir.0, &name), StartupWhen::ShellStart, dir.1));
        }
    }
    for (path, when, scope) in files {
        if !fs.is_file(&path) {
            continue;
        }
        let Some(text) = fs.read(&path) else {
            continue;
        };
        let lines = program_lines(&text);
        let command = if lines.is_empty() {
            path.clone()
        } else {
            lines.join("; ")
        };
        let mut raw = file_raw(fs, StartupKind::ShellFile, when, scope, &path, &command);
        script_fact(&mut raw, &text);
        out.push(raw);
    }
}

/// `@reboot` lines. A user crontab has no user column and the system ones
/// do. One entry per file, with its commands joined, because the file is what
/// has a place to be shown.
fn read_cron(fs: &Fs, out: &mut Vec<Raw>) {
    let user = fs.user_name();
    let mut files: Vec<(String, bool, Scope)> = Vec::new();
    for dir in ["/var/spool/cron", "/var/spool/cron/crontabs"] {
        if user.is_empty() {
            break;
        }
        let path = j(dir, &user);
        match std::fs::symlink_metadata(fs.real(&path)) {
            Ok(_) => files.push((path, false, Scope::User)),
            // Most systems close the folder to everyone but root.
            Err(e) if e.kind() == ErrorKind::PermissionDenied => fs.note(
                "Your crontab could not be read, so its @reboot lines are not listed.".to_string(),
            ),
            Err(_) => {}
        }
    }
    files.push(("/etc/crontab".into(), true, Scope::Machine));
    for name in fs.names("/etc/cron.d") {
        files.push((j("/etc/cron.d", &name), true, Scope::Machine));
    }
    for (path, has_user_column, scope) in files {
        let text = match std::fs::read(fs.real(&path)) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(_) => {
                fs.note(if scope == Scope::User {
                    "Your crontab could not be read, so its @reboot lines are not listed."
                        .to_string()
                } else {
                    format!("{path} could not be read, so its @reboot lines are not listed.")
                });
                continue;
            }
        };
        let commands: Vec<String> = text
            .lines()
            .map(str::trim)
            .filter_map(|l| l.strip_prefix("@reboot"))
            .filter(|rest| rest.starts_with(char::is_whitespace))
            .filter_map(|rest| {
                let rest = rest.trim();
                if has_user_column {
                    rest.split_once(char::is_whitespace).map(|(_, c)| c.trim())
                } else {
                    Some(rest)
                }
            })
            .filter(|c| !c.is_empty())
            .map(str::to_string)
            .collect();
        if commands.is_empty() {
            continue;
        }
        let mut raw = file_raw(
            fs,
            StartupKind::CronReboot,
            StartupWhen::Boot,
            scope,
            &path,
            &commands.join("; "),
        );
        if scope == Scope::User {
            raw.name = "Your crontab".into();
        }
        set_program(fs, &mut raw, &commands[0]);
        out.push(raw);
    }
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

/// A file system that has no execute bit has every file executable.
#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// `/etc/rc.local`, when it exists and is executable: that is when systemd's
/// compatibility unit runs it.
fn read_rc_local(fs: &Fs, out: &mut Vec<Raw>) {
    let path = "/etc/rc.local";
    if !fs.is_file(path) || !is_executable(&fs.real(path)) {
        return;
    }
    let mut raw = file_raw(
        fs,
        StartupKind::RcLocal,
        StartupWhen::Boot,
        Scope::Machine,
        path,
        path,
    );
    raw.program = Some(PathBuf::from(path));
    if let Some(text) = fs.read(path) {
        script_fact(&mut raw, &text);
    }
    out.push(raw);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::startup::{is_brokey_override, linux_system_own, locked};

    fn tree(name: &str, desktop: &str, plasma6: bool) -> LinuxRoots {
        LinuxRoots {
            root: Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/startup")
                .join(name),
            home: PathBuf::from("/home/user"),
            desktop: desktop.split(':').map(str::to_string).collect(),
            plasma6,
        }
    }

    fn read(roots: &LinuxRoots) -> (Vec<Raw>, Vec<String>) {
        let mut unreadable = Vec::new();
        let raws = read_linux(roots, &mut unreadable);
        (raws, unreadable)
    }

    fn find<'a>(raws: &'a [Raw], kind: StartupKind, name: &str) -> &'a Raw {
        raws.iter()
            .find(|r| r.kind == kind && r.name == name)
            .unwrap_or_else(|| {
                panic!(
                    "no {kind:?} named {name}; have {:?}",
                    raws.iter().map(|r| (r.kind, &r.name)).collect::<Vec<_>>()
                )
            })
    }

    fn has(raws: &[Raw], name: &str) -> bool {
        raws.iter().any(|r| r.name == name)
    }

    #[test]
    fn a_user_copy_overrides_the_system_entry_and_it_is_one_entry() {
        let (raws, _) = read(&tree("linux-kde", "KDE", true));
        let blueman: Vec<_> = raws.iter().filter(|r| r.name == "Blueman Applet").collect();
        assert_eq!(blueman.len(), 1);
        let b = blueman[0];
        assert!(!b.on, "the override hides it");
        assert_eq!(b.kind, StartupKind::Autostart);
        assert_eq!(b.when, StartupWhen::SignIn);
        assert_eq!(b.scope, Scope::Machine);
        // Brokey's own override stays registered at the system path.
        assert_eq!(
            b.location,
            Location::File(PathBuf::from("/etc/xdg/autostart/blueman.desktop"))
        );
        let facts = b.linux.as_ref().unwrap();
        assert_eq!(
            facts.owning_file,
            Some(PathBuf::from("/etc/xdg/autostart/blueman.desktop"))
        );
        assert!(is_brokey_override(
            &std::fs::read_to_string(
                tree("linux-kde", "KDE", true)
                    .root
                    .join("home/user/.config/autostart/blueman.desktop")
            )
            .unwrap()
        ));
    }

    #[test]
    fn a_full_user_copy_is_the_users_own_but_keeps_the_systems_facts() {
        let (raws, _) = read(&tree("linux-gnome", "GNOME", false));
        let geary: Vec<_> = raws
            .iter()
            .filter(|r| r.kind == StartupKind::Autostart && r.name.starts_with("Geary"))
            .collect();
        assert_eq!(geary.len(), 1);
        assert_eq!(geary[0].name, "Geary (mine)");
        assert_eq!(geary[0].scope, Scope::User);
        assert_eq!(
            geary[0].location,
            Location::File(PathBuf::from(
                "/home/user/.config/autostart/geary-autostart.desktop"
            ))
        );
        assert_eq!(
            geary[0].linux.as_ref().unwrap().owning_file,
            Some(PathBuf::from("/etc/xdg/autostart/geary-autostart.desktop"))
        );
        assert!(geary[0].on);
    }

    #[test]
    fn a_desktop_component_stays_the_systems_own() {
        let (raws, _) = read(&tree("linux-gnome", "GNOME", false));
        let power = find(&raws, StartupKind::Autostart, "Power");
        assert!(power.linux.as_ref().unwrap().desktop_component);
        assert!(linux_system_own(power));
        let (raws, _) = read(&tree("linux-kde", "KDE", true));
        let plasma = find(&raws, StartupKind::Autostart, "Plasma");
        assert!(linux_system_own(plasma));
    }

    #[test]
    fn an_entry_for_another_desktop_is_absent() {
        let (kde, _) = read(&tree("linux-kde", "KDE", true));
        assert!(!has(&kde, "Power"), "GNOME-only entry under KDE");
        let (gnome, _) = read(&tree("linux-gnome", "GNOME", false));
        assert!(!has(&gnome, "KDE Connect"), "KDE-only entry under GNOME");
        assert!(has(&gnome, "Power"));
    }

    #[test]
    fn gnome_autostart_enabled_false_is_off_and_listed() {
        let (raws, _) = read(&tree("linux-gnome", "GNOME", false));
        let discord = find(&raws, StartupKind::Autostart, "Discord");
        assert!(!discord.on);
        assert_eq!(discord.scope, Scope::User);
        assert_eq!(discord.command, "discord --start-minimized");
    }

    #[test]
    fn a_users_own_autostart_entry_is_on_with_its_command_split() {
        let (raws, _) = read(&tree("linux-kde", "KDE", true));
        let steam = find(&raws, StartupKind::Autostart, "Steam");
        assert!(steam.on);
        assert_eq!(steam.program, Some(PathBuf::from("/usr/bin/steam")));
        assert_eq!(steam.args, vec!["-silent"], "the %U field code is dropped");
        assert!(!linux_system_own(steam));
    }

    #[test]
    fn a_kde_script_is_switchable_on_plasma_6_and_read_only_on_plasma_5() {
        let (p6, _) = read(&tree("linux-kde", "KDE", true));
        let script = find(&p6, StartupKind::KdeScript, "mount-nas.sh");
        assert!(script.on);
        assert_eq!(locked(script, false), None);
        assert!(
            !has(&p6, "backup.sh"),
            "the old folder is not read on Plasma 6"
        );
        assert!(script.facts.iter().any(|f| f.label == "Script"));

        let (p5, _) = read(&tree("linux-kde", "KDE", false));
        let backup = find(&p5, StartupKind::KdeScript, "backup.sh");
        assert_eq!(backup.when, StartupWhen::SignIn);
        assert!(locked(backup, false).is_some());
        assert!(
            backup
                .facts
                .iter()
                .any(|f| f.value.contains("rsync -a ~/docs"))
        );
    }

    #[test]
    fn plasma_workspace_env_scripts_are_shown_and_locked_on_either_version() {
        for plasma6 in [true, false] {
            let (raws, _) = read(&tree("linux-kde", "KDE", plasma6));
            let env = find(&raws, StartupKind::KdeScript, "proxy.sh");
            assert!(locked(env, false).unwrap().contains("before the session"));
        }
    }

    #[test]
    fn a_preset_enabled_system_service_is_on_and_the_systems_own() {
        let (raws, _) = read(&tree("linux-kde", "KDE", true));
        let nm = find(&raws, StartupKind::SystemUnit, "NetworkManager");
        assert!(nm.on);
        assert_eq!(nm.when, StartupWhen::Boot);
        assert_eq!(nm.scope, Scope::Machine);
        assert_eq!(nm.command, "/usr/bin/NetworkManager --no-daemon");
        assert!(nm.linux.as_ref().unwrap().preset_enabled);
        assert!(linux_system_own(nm));
        assert_eq!(
            nm.location,
            Location::Unit {
                name: "NetworkManager.service".into(),
                user: false
            }
        );
    }

    #[test]
    fn a_service_the_user_enabled_is_on_and_not_the_systems() {
        let (raws, _) = read(&tree("linux-kde", "KDE", true));
        let docker = find(&raws, StartupKind::SystemUnit, "docker");
        assert!(docker.on);
        assert!(!docker.linux.as_ref().unwrap().preset_enabled);
        assert!(!linux_system_own(docker));
    }

    #[test]
    fn a_link_the_package_ships_is_on_and_locked_and_one_in_etc_is_not() {
        let (raws, _) = read(&tree("linux-kde", "KDE", true));
        let mut man = find(&raws, StartupKind::Timer, "man-db.timer").clone();
        assert!(man.on);
        assert!(man.linux.as_ref().unwrap().vendor_link);
        // Even from a package installed on purpose, `systemctl disable`
        // cannot remove the package's own link.
        man.linux.as_mut().unwrap().explicit = Some(true);
        assert_eq!(
            locked(&man, linux_system_own(&man)).as_deref(),
            Some(crate::startup::classify::VENDOR_LINK)
        );
        let mut docker = find(&raws, StartupKind::SystemUnit, "docker").clone();
        assert!(!docker.linux.as_ref().unwrap().vendor_link);
        docker.linux.as_mut().unwrap().explicit = Some(true);
        assert_eq!(locked(&docker, linux_system_own(&docker)), None);
    }

    #[test]
    fn a_unit_with_no_link_is_listed_as_off() {
        let (raws, _) = read(&tree("linux-kde", "KDE", true));
        let sshd = find(&raws, StartupKind::SystemUnit, "sshd");
        assert!(!sshd.on);
    }

    #[test]
    fn a_masked_unit_is_off_and_locked_with_the_spec_sentence() {
        let (raws, _) = read(&tree("linux-kde", "KDE", true));
        let cups = find(&raws, StartupKind::SystemUnit, "cups");
        assert!(!cups.on);
        assert_eq!(
            locked(cups, false).as_deref(),
            Some("Something else masked this unit. Brokey does not unmask it.")
        );
    }

    #[test]
    fn a_timer_is_a_kind_of_its_own_and_shows_what_it_starts() {
        let (raws, _) = read(&tree("linux-kde", "KDE", true));
        let timer = find(&raws, StartupKind::Timer, "backup.timer");
        assert!(timer.on);
        assert_eq!(timer.when, StartupWhen::Boot);
        assert_eq!(timer.command, "/usr/local/bin/backup.sh");
        assert!(!has(&raws, "backup"), "the service it starts is not wanted");
    }

    #[test]
    fn a_template_instance_is_listed_by_its_instance_name() {
        let (raws, _) = read(&tree("linux-kde", "KDE", true));
        let sync = find(&raws, StartupKind::UserUnit, "syncthing@user");
        assert!(sync.on);
        assert_eq!(sync.when, StartupWhen::SignIn);
        assert_eq!(sync.scope, Scope::User);
        assert_eq!(sync.command, "/usr/bin/syncthing serve --no-browser");
        assert_eq!(locked(sync, false), None);
        assert!(
            !raws.iter().any(|r| r.name == "syncthing@"),
            "the template itself is not an entry"
        );
    }

    #[test]
    fn a_user_unit_enabled_for_everyone_is_global_and_locked() {
        let (raws, _) = read(&tree("linux-kde", "KDE", true));
        let pw = find(&raws, StartupKind::UserUnit, "pipewire");
        assert!(pw.on);
        assert_eq!(pw.scope, Scope::Machine);
        let facts = pw.linux.as_ref().unwrap();
        assert!(facts.global_user_unit);
        assert!(facts.preset_enabled);
        assert!(linux_system_own(pw));
        assert!(locked(pw, true).is_some());
    }

    #[test]
    fn sockets_bluetooth_and_the_display_manager_are_counted_not_listed() {
        let (raws, unreadable) = read(&tree("linux-kde", "KDE", true));
        assert!(!has(&raws, "docker.socket"));
        assert!(!has(&raws, "bluetooth"));
        assert!(unreadable.contains(&"1 socket is not read in this version.".to_string()));
        assert!(
            unreadable.contains(
                &"1 unit started with Bluetooth is not read in this version.".to_string()
            )
        );
        assert!(
            unreadable.contains(&"The display manager is not read in this version.".to_string())
        );
    }

    #[test]
    fn a_sign_in_shell_file_shows_the_lines_that_start_a_program() {
        let (raws, _) = read(&tree("linux-kde", "KDE", true));
        let profile = find(&raws, StartupKind::ShellFile, ".profile");
        assert_eq!(profile.command, "syncthing-tray &");
        assert_eq!(profile.when, StartupWhen::ShellStart);
        assert_eq!(profile.scope, Scope::User);
        assert!(locked(profile, false).is_some());
        assert!(!has(&raws, ".bash_profile"), "a file that is not there");
    }

    #[test]
    fn cron_reboot_lines_are_read_from_the_system_files_only() {
        let (raws, _) = read(&tree("linux-kde", "KDE", true));
        let cron = find(&raws, StartupKind::CronReboot, "crontab");
        assert_eq!(cron.command, "/usr/local/bin/warmup --quick");
        assert_eq!(cron.when, StartupWhen::Boot);
        assert_eq!(cron.scope, Scope::Machine);
        assert!(!has(&raws, "nothing"), "a cron.d file with no @reboot");
    }

    #[test]
    fn a_user_crontab_that_cannot_be_read_is_counted_and_never_an_error() {
        let dir = tempfile::tempdir().unwrap();
        // A folder where the file should be: it exists and cannot be read.
        std::fs::create_dir_all(dir.path().join("var/spool/cron/user")).unwrap();
        let roots = LinuxRoots {
            root: dir.path().to_path_buf(),
            home: PathBuf::from("/home/user"),
            desktop: vec![],
            plasma6: false,
        };
        let (raws, unreadable) = read(&roots);
        assert!(raws.is_empty());
        assert_eq!(
            unreadable,
            vec!["Your crontab could not be read, so its @reboot lines are not listed."]
        );
    }

    #[test]
    fn a_user_crontab_with_reboot_lines_has_no_user_column() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("var/spool/cron")).unwrap();
        std::fs::write(
            dir.path().join("var/spool/cron/user"),
            "0 * * * * x\n@reboot /home/user/bin/sync.sh --now\n",
        )
        .unwrap();
        let roots = LinuxRoots {
            root: dir.path().to_path_buf(),
            home: PathBuf::from("/home/user"),
            desktop: vec![],
            plasma6: false,
        };
        let (raws, unreadable) = read(&roots);
        assert!(unreadable.is_empty());
        assert_eq!(raws.len(), 1);
        assert_eq!(raws[0].name, "Your crontab");
        assert_eq!(raws[0].scope, Scope::User);
        assert_eq!(raws[0].command, "/home/user/bin/sync.sh --now");
    }

    fn rc_local_roots(mode: u32) -> (tempfile::TempDir, LinuxRoots) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("etc")).unwrap();
        let file = dir.path().join("etc/rc.local");
        std::fs::write(&file, "#!/bin/sh\n/usr/bin/tune-disk\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        let _ = mode;
        let roots = LinuxRoots {
            root: dir.path().to_path_buf(),
            home: PathBuf::from("/home/user"),
            desktop: vec![],
            plasma6: false,
        };
        (dir, roots)
    }

    #[test]
    fn rc_local_is_read_when_it_is_there_and_can_run() {
        let (_dir, roots) = rc_local_roots(0o755);
        let (raws, _) = read(&roots);
        assert_eq!(raws.len(), 1);
        assert_eq!(raws[0].kind, StartupKind::RcLocal);
        assert_eq!(raws[0].when, StartupWhen::Boot);
        assert!(raws[0].facts.iter().any(|f| f.value.contains("tune-disk")));
    }

    /// Without an execute bit systemd does not run it. A host with no such
    /// bit (Windows) cannot show this.
    #[cfg(unix)]
    #[test]
    fn rc_local_that_cannot_run_is_not_listed() {
        let (_dir, roots) = rc_local_roots(0o644);
        assert!(read(&roots).0.is_empty());
    }

    #[test]
    fn plasma_6_is_told_from_the_files_it_installs() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!plasma6_under(dir.path()));
        std::fs::create_dir_all(dir.path().join("usr/bin")).unwrap();
        std::fs::create_dir_all(dir.path().join("usr/lib")).unwrap();
        std::fs::write(dir.path().join("usr/bin/plasmashell"), "").unwrap();
        std::fs::write(dir.path().join("usr/lib/libKF5Plasma.so.5"), "").unwrap();
        assert!(!plasma6_under(dir.path()));
        std::fs::write(dir.path().join("usr/lib/libplasma.so.6.2.1"), "").unwrap();
        assert!(plasma6_under(dir.path()));
    }

    fn bare_roots(dir: &tempfile::TempDir) -> LinuxRoots {
        LinuxRoots {
            root: dir.path().to_path_buf(),
            home: PathBuf::from("/home/user"),
            desktop: vec!["KDE".into()],
            plasma6: false,
        }
    }

    #[test]
    fn an_override_with_only_hidden_takes_name_and_command_from_the_system_file() {
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path().join("etc/xdg/autostart");
        let user = dir.path().join("home/user/.config/autostart");
        std::fs::create_dir_all(&sys).unwrap();
        std::fs::create_dir_all(&user).unwrap();
        std::fs::write(
            sys.join("a.desktop"),
            "[Desktop Entry]\nName=Alpha\nExec=alpha --tray\n",
        )
        .unwrap();
        std::fs::write(user.join("a.desktop"), "[Desktop Entry]\nHidden=true\n").unwrap();
        let (raws, _) = read(&bare_roots(&dir));
        assert_eq!(raws.len(), 1);
        assert_eq!(raws[0].name, "Alpha");
        assert_eq!(raws[0].command, "alpha --tray");
        assert!(!raws[0].on);
    }

    /// A user copy that says only `Hidden=false` still starts only where the
    /// system file says, and is still a KDE script when the system file is.
    #[test]
    fn an_override_with_only_hidden_keeps_where_and_what_from_the_system_file() {
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path().join("etc/xdg/autostart");
        let user = dir.path().join("home/user/.config/autostart");
        std::fs::create_dir_all(&sys).unwrap();
        std::fs::create_dir_all(&user).unwrap();
        std::fs::write(
            sys.join("gnome-only.desktop"),
            "[Desktop Entry]\nName=Gnome only\nExec=g\nOnlyShowIn=GNOME;\n",
        )
        .unwrap();
        std::fs::write(
            sys.join("not-kde.desktop"),
            "[Desktop Entry]\nName=Not KDE\nExec=n\nNotShowIn=KDE;\n",
        )
        .unwrap();
        std::fs::write(
            sys.join("script.desktop"),
            "[Desktop Entry]\nName=Script\nExec=/x/s.sh\nX-KDE-AutostartScript=true\n",
        )
        .unwrap();
        for name in ["gnome-only", "not-kde", "script"] {
            std::fs::write(
                user.join(format!("{name}.desktop")),
                "[Desktop Entry]\nHidden=false\n",
            )
            .unwrap();
        }
        let (raws, _) = read(&bare_roots(&dir));
        let names: Vec<_> = raws.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Script"], "only the script shows under KDE");
        assert_eq!(raws[0].kind, StartupKind::KdeScript);
    }

    /// An alias link in `/etc/systemd/system` is not a second entry. Needs
    /// real symlinks, so it runs on Linux only.
    #[cfg(unix)]
    #[test]
    fn an_alias_symlink_is_not_a_unit_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("usr/lib/systemd/system");
        let etc = dir.path().join("etc/systemd/system");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::create_dir_all(etc.join("multi-user.target.wants")).unwrap();
        std::fs::write(
            lib.join("NetworkManager.service"),
            "[Service]\nExecStart=/usr/bin/nm\n[Install]\nWantedBy=multi-user.target\n",
        )
        .unwrap();
        let target = lib.join("NetworkManager.service");
        std::os::unix::fs::symlink(
            &target,
            etc.join("dbus-org.freedesktop.NetworkManager.service"),
        )
        .unwrap();
        std::os::unix::fs::symlink(
            &target,
            etc.join("multi-user.target.wants/NetworkManager.service"),
        )
        .unwrap();
        // A link that keeps its name is the unit itself.
        std::os::unix::fs::symlink(&target, etc.join("NetworkManager.service")).unwrap();
        let (raws, _) = read(&bare_roots(&dir));
        let names: Vec<_> = raws.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["NetworkManager"]);
        assert!(raws[0].on);
    }

    #[test]
    fn a_big_file_is_read_only_as_far_as_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("big"), vec![b'a'; 200_000]).unwrap();
        let roots = LinuxRoots {
            root: dir.path().to_path_buf(),
            home: PathBuf::from("/home/user"),
            desktop: vec![],
            plasma6: false,
        };
        let fs = Fs::new(&roots);
        assert_eq!(fs.read("/big").unwrap().len(), 64 * 1024);
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_is_never_opened() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("pipe");
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        unsafe extern "C" {
            fn mkfifo(path: *const std::ffi::c_char, mode: u32) -> i32;
        }
        assert_eq!(unsafe { mkfifo(c.as_ptr(), 0o600) }, 0);
        let roots = LinuxRoots {
            root: dir.path().to_path_buf(),
            home: PathBuf::from("/home/user"),
            desktop: vec![],
            plasma6: false,
        };
        assert!(Fs::new(&roots).read("/pipe").is_none());
    }

    #[test]
    fn exec_lines_split_like_the_desktop_specification() {
        assert_eq!(
            exec_words("\"/opt/My App/run\" --x %U %%"),
            vec!["/opt/My App/run", "--x", "%"]
        );
    }
}
