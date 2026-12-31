use super::*;
use crate::Platform;
use crate::startup::view::FixtureStartupView;
use crate::startup::{LinuxRoots, assemble, read_linux};

/// The one entry with this id, judged as the page judges it, with no owner.
fn pick(raws: Vec<Raw>, id: &str, platform: Platform, root: &Path) -> Option<(Raw, StartupEntry)> {
    let raw = raws
        .into_iter()
        .find(|r| entry_id(r.kind, &r.location) == id)?;
    let entry = assemble(
        vec![raw.clone()],
        &|_| None,
        platform,
        &crate::startup::Places::windows(root),
    )
    .pop()?;
    Some((raw, entry))
}

fn fixture() -> FixtureStartupView {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/startup/windows.json");
    FixtureStartupView::load(&path)
}

fn run_at(hive: Hive, value: &str) -> Location {
    Location::Registry {
        hive,
        key: RUN.to_string(),
        value: value.to_string(),
    }
}

fn payload(kind: StartupKind, location: Location, on: bool) -> SwitchPayload {
    SwitchPayload {
        id: entry_id(kind, &location),
        on,
        location,
        kind,
    }
}

fn service(name: &str) -> SwitchPayload {
    payload(
        StartupKind::Service,
        Location::Service(name.to_string()),
        false,
    )
}

/// What a switch was asked to write, in order.
#[derive(Default)]
struct Recorder {
    approved: Vec<(Hive, String, String, [u8; 12])>,
    tasks: Vec<(String, bool)>,
    services: Vec<(String, bool)>,
    store: Vec<(String, String, bool)>,
}

impl StartupWrite for Recorder {
    fn set_approved(
        &mut self,
        hive: Hive,
        key: &str,
        value: &str,
        bytes: [u8; 12],
    ) -> Result<(), String> {
        self.approved
            .push((hive, key.to_string(), value.to_string(), bytes));
        Ok(())
    }
    fn set_task(&mut self, path: &str, on: bool) -> Result<(), String> {
        self.tasks.push((path.to_string(), on));
        Ok(())
    }
    fn set_service(&mut self, name: &str, on: bool) -> Result<(), String> {
        self.services.push((name.to_string(), on));
        Ok(())
    }
    fn set_store_task(&mut self, family: &str, task: &str, on: bool) -> Result<(), String> {
        self.store.push((family.to_string(), task.to_string(), on));
        Ok(())
    }
    fn write_file(&mut self, _: &Path, _: Option<&str>) -> Result<(), String> {
        Err("no files on Windows".to_string())
    }
}

// ---------------------------------------------------------------------------
// The rule on Windows

#[test]
fn the_users_run_entry_is_switched_as_the_user_and_never_as_root() {
    let view = fixture();
    let steam = payload(StartupKind::RunKey, run_at(Hive::Hkcu, "Steam"), false);
    assert_eq!(check(&steam, &view, false), Ok(()));
    let err = check(&steam, &view, true).unwrap_err();
    assert!(err.contains("only ever switched as you"), "{err}");
}

#[test]
fn hklm_is_refused_without_root() {
    let view = fixture();
    let tool = payload(StartupKind::RunKey, run_at(Hive::Hklm, "ToolBox"), false);
    let err = check(&tool, &view, false).unwrap_err();
    assert!(err.contains("needs Administrator"), "{err}");
    assert_eq!(check(&tool, &view, true), Ok(()));
}

#[test]
fn only_the_run_key_is_written_and_only_through_startup_approved() {
    let view = fixture();
    // A RunKey entry that claims another key.
    let elsewhere = payload(
        StartupKind::RunKey,
        Location::Registry {
            hive: Hive::Hkcu,
            key: r"Software\Microsoft\Windows\CurrentVersion\RunOnce".into(),
            value: "Cleanup".into(),
        },
        false,
    );
    assert!(check(&elsewhere, &view, false).is_err());
    // RunOnce itself is never switched.
    let once = payload(
        StartupKind::RunOnce,
        Location::Registry {
            hive: Hive::Hkcu,
            key: r"Software\Microsoft\Windows\CurrentVersion\RunOnce".into(),
            value: "Cleanup".into(),
        },
        false,
    );
    assert!(check(&once, &view, false).is_err());
    // Nor any other kind, wherever it says it is.
    let autorun = payload(
        StartupKind::CmdAutoRun,
        Location::Registry {
            hive: Hive::Hkcu,
            key: r"Software\Microsoft\Command Processor".into(),
            value: "AutoRun".into(),
        },
        false,
    );
    assert!(check(&autorun, &view, false).is_err());
}

#[test]
fn a_windows_service_and_a_driver_are_refused() {
    let view = fixture();
    let err = check(&service("EventLog"), &view, true).unwrap_err();
    assert_eq!(err, crate::startup::classify::SYSTEM_OWN);
    let err = check(&service("nvlddmkm"), &view, true).unwrap_err();
    assert!(err.contains("driver"), "{err}");
    // A vendor's service in DriverStore is the owner's, as Administrator.
    assert_eq!(
        check(&service("NVDisplay.ContainerLocalSystem"), &view, true),
        Ok(())
    );
    assert!(check(&service("NVDisplay.ContainerLocalSystem"), &view, false).is_err());
}

#[test]
fn a_task_under_microsoft_windows_is_refused_and_the_users_own_needs_no_root() {
    let view = fixture();
    let windows = payload(
        StartupKind::Task,
        Location::Task(r"\Microsoft\Windows\Shell\SignIn".into()),
        false,
    );
    let err = check(&windows, &view, true).unwrap_err();
    assert!(err.contains("Windows' own tasks"), "{err}");
    let mine = payload(
        StartupKind::Task,
        Location::Task(r"\Vendor\Updater".into()),
        false,
    );
    assert_eq!(check(&mine, &view, false), Ok(()));
    assert!(check(&mine, &view, true).is_err());
}

#[test]
fn an_id_that_does_not_match_and_an_entry_that_is_gone_are_refused() {
    let view = fixture();
    let mut forged = payload(StartupKind::RunKey, run_at(Hive::Hkcu, "Steam"), false);
    forged.id = entry_id(StartupKind::RunKey, &run_at(Hive::Hkcu, "Helper"));
    let err = check(&forged, &view, false).unwrap_err();
    assert!(err.contains("does not match"), "{err}");
    let gone = payload(StartupKind::RunKey, run_at(Hive::Hkcu, "Nowhere"), false);
    let err = check(&gone, &view, false).unwrap_err();
    assert!(err.contains("not on this machine"), "{err}");
}

#[test]
fn a_file_outside_the_startup_folders_is_refused() {
    let view = fixture();
    let outside = payload(
        StartupKind::StartupFolder,
        Location::File(PathBuf::from(r"C:\Users\me\Desktop\mount.ps1")),
        false,
    );
    assert!(check(&outside, &view, false).is_err());
}

#[test]
fn approved_values_are_the_twelve_bytes_task_manager_writes() {
    let off = approved_value(false, 0x01DB_816B_C061_E4DB);
    assert_eq!(
        off,
        [3, 0, 0, 0, 0xDB, 0xE4, 0x61, 0xC0, 0x6B, 0x81, 0xDB, 0x01]
    );
    assert_eq!(
        approved_value(true, 0x01DB_816B_C061_E4DB),
        [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    // And the reader agrees with what was written.
    assert!(!crate::startup::approved(Some(&off)));
    assert!(crate::startup::approved(Some(&approved_value(true, 7))));
}

// Windows paths: `Path` splits on a backslash only on Windows, where these
// readers and writers run; the Windows CI job runs this test.
#[cfg(windows)]
#[test]
fn apply_writes_the_exact_bytes_where_task_manager_keeps_them() {
    let view = fixture();
    let now = 0x01DC_A106_C1CA_083D;
    let mut w = Recorder::default();
    let steam = payload(StartupKind::RunKey, run_at(Hive::Hkcu, "Steam"), false);
    apply_at(&steam, &view, false, &mut w, now).unwrap();
    let on = SwitchPayload { on: true, ..steam };
    apply_at(&on, &view, false, &mut w, now).unwrap();
    let java = payload(
        StartupKind::RunKey,
        Location::Registry {
            hive: Hive::Hklm32,
            key: RUN.to_string(),
            value: "SunJavaUpdateSched".into(),
        },
        true,
    );
    apply_at(&java, &view, true, &mut w, now).unwrap();
    let folder = payload(
        StartupKind::StartupFolder,
        Location::File(PathBuf::from(
            r"C:\Users\me\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\mount.ps1",
        )),
        true,
    );
    apply_at(&folder, &view, false, &mut w, now).unwrap();
    let mut off = [3u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    off[4..].copy_from_slice(&now.to_le_bytes());
    let on = [2u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(
        w.approved,
        vec![
            (Hive::Hkcu, "Run".into(), "Steam".into(), off),
            (Hive::Hkcu, "Run".into(), "Steam".into(), on),
            (Hive::Hklm, "Run32".into(), "SunJavaUpdateSched".into(), on),
            (Hive::Hkcu, "StartupFolder".into(), "mount.ps1".into(), on),
        ]
    );
}

/// An id folds case, so a payload spelt differently names the same entry;
/// what is written is always the machine's own spelling.
#[test]
fn the_write_uses_the_machines_spelling_not_the_payloads() {
    let view = fixture();
    let mut w = Recorder::default();
    let shouted = payload(StartupKind::RunKey, run_at(Hive::Hkcu, "STEAM"), false);
    assert_eq!(
        shouted.id,
        entry_id(StartupKind::RunKey, &run_at(Hive::Hkcu, "Steam"))
    );
    apply_at(&shouted, &view, false, &mut w, 1).unwrap();
    let folder = payload(
        StartupKind::StartupFolder,
        Location::File(PathBuf::from(
            r"C:\Users\me\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\MOUNT.PS1",
        )),
        true,
    );
    // A path keeps its case in an id, so this one names nothing.
    assert!(apply_at(&folder, &view, false, &mut w, 1).is_err());
    apply_at(
        &service("nvdisplay.containerlocalsystem"),
        &view,
        true,
        &mut w,
        1,
    )
    .unwrap();
    let task = payload(
        StartupKind::Task,
        Location::Task(r"\VENDOR\UPDATER".into()),
        false,
    );
    apply_at(&task, &view, false, &mut w, 1).unwrap();
    assert_eq!(w.approved[0].2, "Steam");
    assert_eq!(
        w.services,
        vec![("NVDisplay.ContainerLocalSystem".to_string(), false)]
    );
    assert_eq!(w.tasks, vec![(r"\Vendor\Updater".to_string(), false)]);
}

#[test]
fn apply_checks_again_and_writes_nothing_when_refused() {
    let view = fixture();
    let mut w = Recorder::default();
    assert!(apply_at(&service("EventLog"), &view, true, &mut w, 1).is_err());
    assert!(w.services.is_empty() && w.approved.is_empty());
    let task = payload(
        StartupKind::Task,
        Location::Task(r"\Vendor\Updater".into()),
        false,
    );
    apply_at(&task, &view, false, &mut w, 1).unwrap();
    assert_eq!(w.tasks, vec![(r"\Vendor\Updater".to_string(), false)]);
}

#[test]
fn a_service_goes_to_manual_and_back_to_what_it_was() {
    let mut svc = ServiceInfo {
        name: "Acme".into(),
        start: 2,
        delayed: true,
        ..Default::default()
    };
    let off = service_change(&svc, false).unwrap();
    assert_eq!(
        off,
        ServiceChange {
            start: 3,
            delayed: None,
            was: Some("2-delayed".into())
        }
    );
    svc.start = off.start;
    svc.was = off.was;
    // Listed as off, by Brokey.
    assert!(service_change(&svc, false).is_err());
    let on = service_change(&svc, true).unwrap();
    assert_eq!(
        on,
        ServiceChange {
            start: 2,
            delayed: Some(true),
            was: None
        }
    );
    // Manual without Brokey's note was not switched off by Brokey.
    let manual = ServiceInfo {
        name: "M".into(),
        start: 3,
        ..Default::default()
    };
    assert!(service_change(&manual, true).is_err());
    // Plain automatic comes back as plain automatic, and never Disabled.
    let plain = ServiceInfo {
        name: "P".into(),
        start: 2,
        ..Default::default()
    };
    let off = service_change(&plain, false).unwrap();
    assert_eq!(off.was.as_deref(), Some("2"));
    assert_ne!(off.start, 4);
}

/// A machine with Defender's services where its platform updates put them,
/// a file planted beside them, a vendor's protected antivirus and a user's
/// Run value that points into Defender's folder.
fn defender_machine() -> FixtureStartupView {
    FixtureStartupView::from_json(
        r#"{
          "windows": "C:\\Windows",
          "program_data": "C:\\ProgramData",
          "program_files": "C:\\Program Files",
          "registry": {"Hkcu": {"Software\\Microsoft\\Windows\\CurrentVersion\\Run": {
            "values": [["Sneaky", {"sz": "\"C:\\ProgramData\\Microsoft\\Windows Defender\\Platform\\4.18.1-0\\MsMpEng.exe\""}]]
          }}},
          "exists": [
            "C:\\ProgramData\\Microsoft\\Windows Defender\\Platform\\4.18.1-0\\MsMpEng.exe",
            "C:\\ProgramData\\Microsoft\\Windows Defender\\Platform\\4.18.1-0\\MpDefenderCoreService.exe",
            "C:\\ProgramData\\Microsoft\\Windows Defender\\Platform\\4.18.1-0\\planted.exe",
            "C:\\Program Files\\Vendor AV\\av.exe"
          ],
          "signers": {
            "C:\\ProgramData\\Microsoft\\Windows Defender\\Platform\\4.18.1-0\\MsMpEng.exe": "Microsoft Windows Publisher",
            "C:\\ProgramData\\Microsoft\\Windows Defender\\Platform\\4.18.1-0\\MpDefenderCoreService.exe": "Microsoft Windows Publisher"
          },
          "services": [
            {"name": "WinDefend", "display": "Microsoft Defender Antivirus Service",
             "image": "\"C:\\ProgramData\\Microsoft\\Windows Defender\\Platform\\4.18.1-0\\MsMpEng.exe\"",
             "start": 2, "launch_protected": true},
            {"name": "MDCoreSvc", "display": "Microsoft Defender Core Service",
             "image": "\"C:\\ProgramData\\Microsoft\\Windows Defender\\Platform\\4.18.1-0\\MpDefenderCoreService.exe\"",
             "start": 2},
            {"name": "Planted", "display": "Planted",
             "image": "\"C:\\ProgramData\\Microsoft\\Windows Defender\\Platform\\4.18.1-0\\planted.exe\"",
             "start": 2},
            {"name": "VendorAV", "display": "Vendor Antivirus",
             "image": "\"C:\\Program Files\\Vendor AV\\av.exe\"",
             "start": 2, "launch_protected": true}
          ]
        }"#,
    )
}

#[test]
fn defenders_services_are_windows_own_and_a_planted_file_is_not() {
    let view = defender_machine();
    let system = crate::startup::classify::SYSTEM_OWN;
    assert_eq!(
        check(&service("MDCoreSvc"), &view, true).unwrap_err(),
        system
    );
    // WinDefend is both; either sentence keeps it from being switched.
    let err = check(&service("WinDefend"), &view, true).unwrap_err();
    assert!(
        err == system || err == crate::startup::classify::PROTECTED_SERVICE,
        "{err}"
    );
    // Not signed by Microsoft, so the owner's, and switchable.
    assert_eq!(check(&service("Planted"), &view, true), Ok(()));
    // A user's own registration is never Windows' own, wherever it points.
    let sneaky = payload(StartupKind::RunKey, run_at(Hive::Hkcu, "Sneaky"), false);
    assert_eq!(check(&sneaky, &view, false), Ok(()));
    // Without ProgramData from the system, Defender's folder is nobody's.
    let mut bare = view.places();
    bare.program_data = None;
    let raws = read_windows(&view, &mut Vec::new());
    let entries = assemble(raws, &|_| None, Platform::Windows, &bare);
    let core = entries
        .iter()
        .find(|e| e.name == "Microsoft Defender Core Service")
        .unwrap();
    assert!(!core.system);
}

#[test]
fn a_service_windows_protects_is_refused_whoever_owns_it() {
    let view = defender_machine();
    assert_eq!(
        check(&service("VendorAV"), &view, true).unwrap_err(),
        crate::startup::classify::PROTECTED_SERVICE
    );
    let mut w = Recorder::default();
    assert!(apply_at(&service("VendorAV"), &view, true, &mut w, 1).is_err());
    assert!(w.services.is_empty());
}

#[test]
fn a_store_app_is_shown_but_never_switched() {
    let view = fixture();
    let mut spotify = payload(
        StartupKind::StoreApp,
        Location::StoreTask {
            family: "SpotifyAB.SpotifyMusic_zpdnekdrzrea0".into(),
            task: "SpotifyStartupTask".into(),
        },
        false,
    );
    // The page draws it, with its state as read and the sentence that
    // points to Settings.
    let (raw, entry) = fresh_from_fixture(&spotify.id).unwrap().unwrap();
    assert_eq!(entry.on, raw.on);
    assert_eq!(
        entry.locked.as_deref(),
        Some(crate::startup::classify::STORE_APP)
    );
    // Asked to change it, the planner refuses with that sentence, and so
    // does the helper's check for a forged step, and nothing is written.
    spotify.on = !raw.on;
    let err = plan(&spotify.id, spotify.on, &fresh_from_fixture).unwrap_err();
    assert_eq!(err.to_string(), crate::startup::classify::STORE_APP);
    assert_eq!(
        check(&spotify, &view, false).unwrap_err(),
        crate::startup::classify::STORE_APP
    );
    let mut w = Recorder::default();
    assert!(apply_at(&spotify, &view, false, &mut w, 1).is_err());
    assert!(w.store.is_empty());
    // A Run value beside it is still switched.
    let steam = payload(StartupKind::RunKey, run_at(Hive::Hkcu, "Steam"), false);
    assert_eq!(check(&steam, &view, false), Ok(()));
}

// ---------------------------------------------------------------------------
// The planner

fn fresh_from_fixture(id: &str) -> crate::Result<Option<(Raw, StartupEntry)>> {
    let view = fixture();
    let raws = read_windows(
        &Focused::new(&view, crate::startup::kind_of(id)),
        &mut Vec::new(),
    );
    Ok(pick(raws, id, Platform::Windows, Path::new(r"C:\Windows")))
}

#[test]
fn the_planner_refuses_a_stale_id_with_the_review_sentence() {
    let gone = entry_id(StartupKind::RunKey, &run_at(Hive::Hkcu, "Nowhere"));
    let err = plan(&gone, false, &fresh_from_fixture).unwrap_err();
    assert_eq!(err.to_string(), CHANGED);
    // Already off (switched by Task Manager since the list was read).
    let helper = entry_id(StartupKind::RunKey, &run_at(Hive::Hkcu, "Helper"));
    let err = plan(&helper, false, &fresh_from_fixture).unwrap_err();
    assert_eq!(err.to_string(), CHANGED);
}

#[test]
fn the_planner_gives_the_locked_sentence() {
    let id = entry_id(StartupKind::Service, &Location::Service("EventLog".into()));
    let err = plan(&id, false, &fresh_from_fixture).unwrap_err();
    assert_eq!(err.to_string(), crate::startup::classify::SYSTEM_OWN);
}

#[test]
fn the_planner_builds_one_step_from_what_it_read() {
    let id = entry_id(StartupKind::RunKey, &run_at(Hive::Hkcu, "steam"));
    let steps = plan(&id, false, &fresh_from_fixture).unwrap();
    assert_eq!(steps.len(), 1);
    let step = &steps[0];
    assert_eq!(step.title, "Switching off Steam");
    assert_eq!(step.command.program, STARTUP);
    assert!(!step.needs_root, "the user's own needs no prompt");
    let sent: SwitchPayload = serde_json::from_str(&step.command.args[0]).unwrap();
    assert_eq!(sent.location, run_at(Hive::Hkcu, "Steam"));
    assert_eq!(sent.id, id);
    assert_eq!(check(&sent, &fixture(), step.needs_root), Ok(()));

    let tool = entry_id(StartupKind::RunKey, &run_at(Hive::Hklm, "ToolBox"));
    let steps = plan(&tool, false, &fresh_from_fixture).unwrap();
    assert!(steps[0].needs_root);
    let svc = entry_id(
        StartupKind::Service,
        &Location::Service("NVDisplay.ContainerLocalSystem".into()),
    );
    assert!(plan(&svc, false, &fresh_from_fixture).unwrap()[0].needs_root);
}

#[test]
fn the_summary_names_the_entry() {
    let id = entry_id(StartupKind::RunKey, &run_at(Hive::Hkcu, "Steam"));
    let steps = plan(&id, false, &fresh_from_fixture).unwrap();
    let plan = Plan {
        id: "p".into(),
        ops: vec![Op::Startup {
            entry: id,
            on: false,
        }],
        steps,
        rebuilds: Vec::new(),
    };
    assert_eq!(summary(&plan).as_deref(), Some("Switched off Steam."));
    let other = Plan {
        ops: Vec::new(),
        ..plan
    };
    assert_eq!(summary(&other), None);
}

// ---------------------------------------------------------------------------
// Linux

fn tree(dir: &tempfile::TempDir) -> LinuxRoots {
    LinuxRoots {
        root: dir.path().to_path_buf(),
        home: PathBuf::from("/home/user"),
        desktop: vec!["KDE".into()],
        plasma6: true,
    }
}

fn write(dir: &tempfile::TempDir, logical: &str, text: &str) {
    let path = dir.path().join(logical.trim_start_matches('/'));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn folder(dir: &tempfile::TempDir, logical: &str) -> Vec<(String, String)> {
    let path = dir.path().join(logical.trim_start_matches('/'));
    let mut out: Vec<(String, String)> = std::fs::read_dir(path)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| {
                    (
                        e.file_name().to_string_lossy().into_owned(),
                        std::fs::read_to_string(e.path()).unwrap_or_default(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn linux_fresh(roots: &LinuxRoots) -> impl Fn(&str) -> crate::Result<Option<(Raw, StartupEntry)>> {
    move |id| {
        Ok(pick(
            read_linux(roots, &mut Vec::new()),
            id,
            Platform::Linux,
            Path::new("/"),
        ))
    }
}

/// Plan the switch and carry its one internal step out on the tree.
fn switch_file(roots: &LinuxRoots, id: &str, on: bool) {
    let steps = plan(id, on, &linux_fresh(roots)).unwrap();
    assert!(!steps[0].needs_root);
    let p: SwitchPayload = serde_json::from_str(&steps[0].command.args[0]).unwrap();
    apply_linux(&p, roots, false, &mut FileWrite).unwrap();
}

const USER_DIR: &str = "/home/user/.config/autostart";

#[test]
fn the_override_round_trip_leaves_the_users_folder_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    write(
        &dir,
        "/etc/xdg/autostart/blueman.desktop",
        "[Desktop Entry]\nName=Blueman\nExec=blueman-applet\n",
    );
    write(
        &dir,
        &format!("{USER_DIR}/mine.desktop"),
        "[Desktop Entry]\nName=Mine\nExec=mine\n",
    );
    let roots = tree(&dir);
    let before = folder(&dir, USER_DIR);
    let id = entry_id(
        StartupKind::Autostart,
        &Location::File(PathBuf::from("/etc/xdg/autostart/blueman.desktop")),
    );
    switch_file(&roots, &id, false);
    let (_, entry) = linux_fresh(&roots)(&id).unwrap().expect("still one entry");
    assert!(!entry.on);
    assert_eq!(folder(&dir, USER_DIR).len(), 2, "the override was written");
    switch_file(&roots, &id, true);
    assert_eq!(folder(&dir, USER_DIR), before);
    let (_, entry) = linux_fresh(&roots)(&id).unwrap().unwrap();
    assert!(entry.on);
}

#[test]
fn a_stale_override_is_deleted_when_the_system_file_has_changed() {
    let dir = tempfile::tempdir().unwrap();
    write(
        &dir,
        "/etc/xdg/autostart/a.desktop",
        "[Desktop Entry]\nName=A\nExec=a\n",
    );
    let roots = tree(&dir);
    let id = entry_id(
        StartupKind::Autostart,
        &Location::File(PathBuf::from("/etc/xdg/autostart/a.desktop")),
    );
    switch_file(&roots, &id, false);
    // The package updates its file while the copy is in place.
    write(
        &dir,
        "/etc/xdg/autostart/a.desktop",
        "[Desktop Entry]\nName=A\nExec=a --new-flag\n",
    );
    switch_file(&roots, &id, true);
    let copy = dir.path().join("home/user/.config/autostart/a.desktop");
    assert!(
        !copy.exists(),
        "the stale copy no longer hides the new file"
    );
    let (raw, entry) = linux_fresh(&roots)(&id).unwrap().unwrap();
    assert!(entry.on);
    assert_eq!(raw.command, "a --new-flag");
}

#[test]
fn the_users_own_file_has_hidden_set_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let path = format!("{USER_DIR}/mine.desktop");
    write(&dir, &path, "[Desktop Entry]\nName=Mine\nExec=mine\n");
    let roots = tree(&dir);
    let id = entry_id(
        StartupKind::Autostart,
        &Location::File(PathBuf::from(&path)),
    );
    switch_file(&roots, &id, false);
    let text = std::fs::read_to_string(dir.path().join(path.trim_start_matches('/'))).unwrap();
    assert!(text.contains("Hidden=true"));
    switch_file(&roots, &id, true);
    let text = std::fs::read_to_string(dir.path().join(path.trim_start_matches('/'))).unwrap();
    assert_eq!(text, "[Desktop Entry]\nName=Mine\nExec=mine\n");
}

#[test]
fn an_autostart_switch_is_never_root_and_never_outside_the_folders() {
    let dir = tempfile::tempdir().unwrap();
    write(
        &dir,
        "/etc/xdg/autostart/a.desktop",
        "[Desktop Entry]\nName=A\nExec=a\n",
    );
    let roots = tree(&dir);
    let a = payload(
        StartupKind::Autostart,
        Location::File(PathBuf::from("/etc/xdg/autostart/a.desktop")),
        false,
    );
    assert!(check_linux(&a, &roots, true).is_err());
    assert!(check_linux(&a, &roots, false).is_ok());
    let outside = payload(
        StartupKind::Autostart,
        Location::File(PathBuf::from("/home/user/.bashrc")),
        false,
    );
    assert!(check_linux(&outside, &roots, false).is_err());
    let climbing = payload(
        StartupKind::Autostart,
        Location::File(PathBuf::from("/etc/xdg/autostart/../../passwd.desktop")),
        false,
    );
    assert!(check_linux(&climbing, &roots, false).is_err());
}

fn unit(dir: &tempfile::TempDir, name: &str) {
    write(
        dir,
        &format!("/usr/lib/systemd/system/{name}"),
        "[Service]\nExecStart=/usr/bin/x\n[Install]\nWantedBy=multi-user.target\n",
    );
    write(
        dir,
        &format!("/etc/systemd/system/multi-user.target.wants/{name}"),
        "link",
    );
}

fn units_tree() -> (tempfile::TempDir, LinuxRoots) {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "docker.service",
        "NetworkManager.service",
        "dep.service",
        "orphan.service",
    ] {
        unit(&dir, name);
    }
    let roots = tree(&dir);
    (dir, roots)
}

fn explicit(path: &Path) -> Option<bool> {
    let p = path.to_string_lossy().replace('\\', "/");
    match p.rsplit('/').next() {
        Some("docker.service" | "NetworkManager.service") => Some(true),
        Some("dep.service") => Some(false),
        _ => None,
    }
}

#[test]
fn a_system_unit_may_switch_only_when_installed_explicitly_and_not_denied() {
    let (_dir, roots) = units_tree();
    assert_eq!(unit_may_switch("docker.service", &roots, &explicit), Ok(()));
    let err = unit_may_switch("NetworkManager.service", &roots, &explicit).unwrap_err();
    assert!(err.contains("network"), "{err}");
    let err = unit_may_switch("dep.service", &roots, &explicit).unwrap_err();
    assert!(err.contains(crate::startup::classify::DEPENDENCY), "{err}");
    let err = unit_may_switch("orphan.service", &roots, &explicit).unwrap_err();
    assert!(
        err.contains(crate::startup::classify::OWNER_UNKNOWN),
        "{err}"
    );
    for bad in [
        "/usr/lib/systemd/system/docker.service",
        "--now",
        "docker",
        "../docker.service",
        "-docker.service",
        "absent.service",
    ] {
        assert!(
            unit_may_switch(bad, &roots, &explicit).is_err(),
            "{bad} refused"
        );
    }
}

#[test]
fn the_helper_refuses_a_link_the_package_ships_and_admits_one_in_etc() {
    let roots = LinuxRoots {
        root: Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/startup/linux-kde"),
        home: PathBuf::from("/home/user"),
        desktop: vec!["KDE".into()],
        plasma6: true,
    };
    let installed_on_purpose = |_: &Path| Some(true);
    let err = unit_may_switch("man-db.timer", &roots, &installed_on_purpose).unwrap_err();
    assert!(err.contains(crate::startup::classify::VENDOR_LINK), "{err}");
    assert_eq!(
        unit_may_switch("docker.service", &roots, &installed_on_purpose),
        Ok(())
    );
}

#[test]
fn the_planner_gives_systemctl_for_units() {
    let (_dir, roots) = units_tree();
    let fresh = move |id: &str| {
        let mut raws = read_linux(&roots, &mut Vec::new());
        fill_explicit(&mut raws, &explicit);
        Ok(pick(raws, id, Platform::Linux, Path::new("/")))
    };
    let id = entry_id(
        StartupKind::SystemUnit,
        &Location::Unit {
            name: "docker.service".into(),
            user: false,
        },
    );
    let steps = plan(&id, false, &fresh).unwrap();
    assert_eq!(steps[0].command.program, "systemctl");
    assert_eq!(steps[0].command.args, ["disable", "docker.service"]);
    assert!(steps[0].needs_root);
    let dep = entry_id(
        StartupKind::SystemUnit,
        &Location::Unit {
            name: "dep.service".into(),
            user: false,
        },
    );
    assert_eq!(
        plan(&dep, false, &fresh).unwrap_err().to_string(),
        crate::startup::classify::DEPENDENCY
    );
}

#[test]
fn a_user_unit_is_a_session_step() {
    let dir = tempfile::tempdir().unwrap();
    write(
        &dir,
        "/home/user/.config/systemd/user/syncthing.service",
        "[Service]\nExecStart=/usr/bin/syncthing\n[Install]\nWantedBy=default.target\n",
    );
    write(
        &dir,
        "/home/user/.config/systemd/user/default.target.wants/syncthing.service",
        "link",
    );
    let roots = tree(&dir);
    let id = entry_id(
        StartupKind::UserUnit,
        &Location::Unit {
            name: "syncthing.service".into(),
            user: true,
        },
    );
    let steps = plan(&id, false, &linux_fresh(&roots)).unwrap();
    assert_eq!(
        steps[0].command.args,
        ["--user", "disable", "syncthing.service"]
    );
    assert!(!steps[0].needs_root);
}

#[test]
fn a_user_unit_with_a_name_that_is_not_a_unit_is_not_planned() {
    let raw = Raw::new(
        StartupKind::UserUnit,
        crate::StartupWhen::SignIn,
        Scope::User,
        "x",
        "x",
        Location::Unit {
            name: "--global".into(),
            user: true,
        },
    );
    let entry = assemble(
        vec![raw.clone()],
        &|_| None,
        Platform::Linux,
        &crate::startup::Places::default(),
    )
    .pop()
    .unwrap();
    let id = entry.id.clone();
    let fresh = move |_: &str| Ok(Some((raw.clone(), entry.clone())));
    let err = plan(&id, false, &fresh).unwrap_err();
    assert_eq!(err.to_string(), NOT_SWITCHABLE);
}

/// Through the pacman and apt sources' own parsers, so it runs where they
/// are built.
#[cfg(unix)]
#[test]
fn explicit_installs_are_read_from_pacman_and_apt() {
    let dir = tempfile::tempdir().unwrap();
    write(
        &dir,
        "/var/lib/pacman/local/docker-1-1/files",
        "%FILES%\nusr/\nusr/lib/systemd/system/docker.service\n\n%BACKUP%\n",
    );
    write(
        &dir,
        "/var/lib/pacman/local/docker-1-1/desc",
        "%NAME%\ndocker\n\n",
    );
    write(
        &dir,
        "/var/lib/pacman/local/dep-1-1/files",
        "%FILES%\nusr/lib/systemd/system/dep.service\n",
    );
    write(
        &dir,
        "/var/lib/pacman/local/dep-1-1/desc",
        "%NAME%\ndep\n\n%REASON%\n1\n\n",
    );
    let at = |p: &str| explicit_under(dir.path(), Path::new(p));
    assert_eq!(at("/usr/lib/systemd/system/docker.service"), Some(true));
    assert_eq!(at("/usr/lib/systemd/system/dep.service"), Some(false));
    assert_eq!(at("/usr/lib/systemd/system/none.service"), None);

    let apt = tempfile::tempdir().unwrap();
    write(
        &apt,
        "/var/lib/dpkg/info/nginx-common.list",
        "/lib/systemd/system/nginx.service\n",
    );
    write(
        &apt,
        "/var/lib/dpkg/info/libfoo:amd64.list",
        "/usr/lib/systemd/system/foo.service\n",
    );
    write(
        &apt,
        "/var/lib/apt/extended_states",
        "Package: libfoo\nArchitecture: amd64\nAuto-Installed: 1\n\nPackage: nginx-common\nArchitecture: all\nAuto-Installed: 0\n",
    );
    let at = |p: &str| explicit_under(apt.path(), Path::new(p));
    assert_eq!(at("/usr/lib/systemd/system/nginx.service"), Some(true));
    assert_eq!(at("/usr/lib/systemd/system/foo.service"), Some(false));
}

#[test]
fn the_record_adds_on_off_and_removes_on_on() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state/brokey/startup-off");
    record_switch(&path, "system_unit:system\\a.service", false).unwrap();
    record_switch(&path, "system_unit:system\\b.service", false).unwrap();
    record_switch(&path, "system_unit:system\\a.service", false).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "system_unit:system\\b.service\nsystem_unit:system\\a.service\n"
    );
    record_switch(&path, "system_unit:system\\b.service", true).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "system_unit:system\\a.service\n"
    );
    record_switch(&path, "bad\nid", false).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "system_unit:system\\a.service\n"
    );
}

#[test]
fn the_record_lives_under_the_state_home() {
    let path = crate::startup::report::switched_off_record_path(Path::new("/home/me"));
    assert!(path.ends_with("brokey/startup-off"), "{}", path.display());
}

/// Switches one harmless `HKCU` Run entry off and on again on this machine,
/// through the same check and writer the helper and the runner use, and
/// reads the `StartupApproved` bytes back each time. Run by hand with
/// `BROKEY_SWITCH_VALUE=<value name>`; it restores the entry's original
/// approval bytes at the end, whatever happened.
#[cfg(windows)]
#[test]
#[ignore]
fn live_startup_switch_round_trip() {
    let name =
        std::env::var("BROKEY_SWITCH_VALUE").expect("BROKEY_SWITCH_VALUE names an HKCU Run value");
    let approved_key = format!(
        r"{}\Run",
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved"
    );
    let read_back = || -> Option<Vec<u8>> {
        let key = windows_registry::CURRENT_USER.open(&approved_key).ok()?;
        key.get_value(&name).ok().map(|v| v.to_vec())
    };
    let original = read_back();
    println!("before: {original:02X?}");
    let id = entry_id(StartupKind::RunKey, &run_at(Hive::Hkcu, &name));
    let store = crate::Store::detect();
    let fresh = |id: &str| store.startup_entry(id).map(Some);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let (_, entry) = fresh(&id).unwrap().expect("the entry is listed");
        assert!(entry.on, "start from an entry that is on");
        for on in [false, true] {
            let steps = plan(&id, on, &fresh).unwrap();
            assert!(!steps[0].needs_root);
            crate::transaction::allow::check_internal(&steps[0]).unwrap();
            run_step(&steps[0]).unwrap();
            let bytes = read_back().expect("a value was written");
            println!("{}: {bytes:02X?}", if on { "on" } else { "off" });
            assert_eq!(bytes.len(), 12);
            assert_eq!(bytes[0], if on { 2 } else { 3 });
            assert_eq!(bytes[1..4], [0, 0, 0]);
            assert_eq!(bytes[4..] == [0; 8], on);
            let (_, entry) = fresh(&id).unwrap().unwrap();
            assert_eq!(entry.on, on, "read back as asked");
        }
    }));
    // Put back exactly what was there.
    let key = windows_registry::CURRENT_USER
        .create(&approved_key)
        .unwrap();
    match &original {
        Some(bytes) => key
            .set_bytes(&name, windows_registry::Type::Bytes, bytes)
            .unwrap(),
        None => key.remove_value(&name).unwrap(),
    }
    println!("restored: {:02X?}", read_back());
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
}
