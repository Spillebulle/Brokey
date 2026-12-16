use super::*;
use crate::Platform;
use crate::startup::pick;
use crate::startup::view::FixtureStartupView;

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

// ---------------------------------------------------------------------------
// The planner

fn fresh_from_fixture(id: &str) -> crate::Result<Option<(Raw, StartupEntry)>> {
    let view = fixture();
    let raws = read_windows(&Focused::new(&view, kind_of(id)), &mut Vec::new());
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
    };
    assert_eq!(summary(&plan).as_deref(), Some("Switched off Steam."));
    let other = Plan {
        ops: Vec::new(),
        ..plan
    };
    assert_eq!(summary(&other), None);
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
    let result = std::panic::catch_unwind(|| {
        let (_, entry) = crate::startup::read_entry(&id)
            .unwrap()
            .expect("the entry is listed");
        assert!(entry.on, "start from an entry that is on");
        for on in [false, true] {
            let steps = plan(&id, on, &crate::startup::read_entry).unwrap();
            assert!(!steps[0].needs_root);
            crate::transaction::allow::check_internal(&steps[0]).unwrap();
            run_step(&steps[0]).unwrap();
            let bytes = read_back().expect("a value was written");
            println!("{}: {bytes:02X?}", if on { "on" } else { "off" });
            assert_eq!(bytes.len(), 12);
            assert_eq!(bytes[0], if on { 2 } else { 3 });
            assert_eq!(bytes[1..4], [0, 0, 0]);
            assert_eq!(bytes[4..] == [0; 8], on);
            let (_, entry) = crate::startup::read_entry(&id).unwrap().unwrap();
            assert_eq!(entry.on, on, "read back as asked");
        }
    });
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
