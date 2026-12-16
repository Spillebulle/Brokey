use super::*;
use crate::cleanup::view::Hive;
use crate::startup::view::FixtureStartupView;
use crate::startup::{Location, Places, assemble};
use crate::{Platform, Scope, StartupKind, StartupWhen};
use std::path::{Path, PathBuf};

fn fixture() -> FixtureStartupView {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/startup/windows.json");
    FixtureStartupView::load(&path)
}

fn read() -> (Vec<Raw>, Vec<String>) {
    let mut unreadable = Vec::new();
    let raws = read_windows(&fixture(), &mut unreadable);
    (raws, unreadable)
}

fn named<'a>(raws: &'a [Raw], name: &str) -> &'a Raw {
    let found: Vec<&Raw> = raws.iter().filter(|r| r.name == name).collect();
    assert_eq!(
        found.len(),
        1,
        "one entry named {name:?} in {:?}",
        names(raws)
    );
    found[0]
}

fn names(raws: &[Raw]) -> Vec<&str> {
    raws.iter().map(|r| r.name.as_str()).collect()
}

fn fact<'a>(raw: &'a Raw, label: &str) -> Option<&'a str> {
    raw.facts
        .iter()
        .find(|f| f.label == label)
        .map(|f| f.value.as_str())
}

fn p(s: &str) -> Option<PathBuf> {
    Some(PathBuf::from(s))
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

#[test]
fn approved_reads_the_first_byte_as_task_manager_does() {
    assert!(approved(None));
    assert!(approved(Some(&[])));
    assert!(approved(Some(&[2, 0, 0, 0])));
    assert!(approved(Some(&[6])));
    assert!(!approved(Some(&[3, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8])));
    assert!(!approved(Some(&[7])));
}

#[test]
fn a_quoted_run_value_splits_and_carries_signer_and_publisher() {
    let (raws, _) = read();
    let steam = named(&raws, "Steam");
    assert_eq!(steam.kind, StartupKind::RunKey);
    assert_eq!(steam.when, StartupWhen::SignIn);
    assert_eq!(steam.scope, Scope::User);
    assert!(steam.on);
    assert_eq!(steam.program, p(r"C:\Program Files (x86)\Steam\steam.exe"));
    assert_eq!(steam.args, vec!["-silent"]);
    assert_eq!(steam.signer.as_deref(), Some("Valve Corp."));
    assert_eq!(steam.publisher.as_deref(), Some("Valve Corporation"));
    assert_eq!(
        steam.location,
        Location::Registry {
            hive: Hive::Hkcu,
            key: RUN.into(),
            value: "Steam".into()
        }
    );
    assert!(fact(steam, "Registered in").is_some_and(|v| v.starts_with("HKEY_CURRENT_USER\\")));
}

#[test]
fn an_unquoted_path_with_spaces_splits_where_windows_does() {
    let (raws, _) = read();
    let tool = named(&raws, "ToolBox");
    assert_eq!(tool.scope, Scope::Machine);
    assert_eq!(tool.program, p(r"C:\Program Files\Tool Box\tool.exe"));
    assert_eq!(tool.args, vec!["/min"]);
}

#[test]
fn an_expandable_value_is_expanded_before_splitting_and_kept_as_written() {
    let (raws, _) = read();
    let helper = named(&raws, "Helper");
    assert_eq!(helper.command, r"%LOCALAPPDATA%\Helper\helper.exe --tray");
    assert_eq!(
        helper.program,
        p(r"C:\Users\me\AppData\Local\Helper\helper.exe")
    );
    assert_eq!(helper.args, vec!["--tray"]);
    assert!(!helper.on);
    // 18:42 UTC, shown in the fixture's local time, an hour ahead.
    assert_eq!(fact(helper, "Switched off"), Some("2025-02-17 19:42"));
    let health = named(&raws, "SecurityHealth");
    assert_eq!(
        health.program,
        p(r"C:\Windows\system32\SecurityHealthSystray.exe")
    );
    assert_eq!(health.signer.as_deref(), Some("Microsoft Windows"));
    // 07: odd, so off, as Task Manager reads it.
    assert!(!health.on);
}

#[test]
fn the_32_bit_run_key_is_switched_through_run32() {
    let (raws, _) = read();
    let java = named(&raws, "SunJavaUpdateSched");
    assert!(matches!(
        java.location,
        Location::Registry {
            hive: Hive::Hklm32,
            ..
        }
    ));
    assert!(!java.on);
    assert_eq!(java.scope, Scope::Machine);
}

#[test]
fn a_run_value_whose_file_is_gone_is_listed_with_its_program() {
    let (raws, _) = read();
    let gone = named(&raws, "Gone");
    assert_eq!(gone.program, p(r"C:\Program Files\Gone\gone.exe"));
    assert!(gone.on);
    assert!(gone.signer.is_none());
}

#[test]
fn a_value_name_is_shown_trimmed_and_kept_as_registered() {
    let (raws, _) = read();
    let nv = named(&raws, "NVIDIA Broadcast");
    assert!(
        matches!(&nv.location, Location::Registry { value, .. } if value == "NVIDIA Broadcast ")
    );
    // Empty and non-text values are not entries.
    assert!(!names(&raws).contains(&"Empty"));
    assert!(!names(&raws).contains(&"Number"));
}

#[test]
fn run_once_is_listed() {
    let (raws, _) = read();
    let once = named(&raws, "Cleanup");
    assert_eq!(once.kind, StartupKind::RunOnce);
    assert_eq!(once.args, vec!["/once"]);
}

#[test]
fn the_startup_folder_lists_every_file_and_a_shortcut_to_nothing() {
    let (raws, _) = read();
    let old = named(&raws, "Old App");
    assert_eq!(old.kind, StartupKind::StartupFolder);
    assert_eq!(old.scope, Scope::User);
    assert_eq!(old.program, p(r"C:\Program Files\Old App\old.exe"));
    assert_eq!(old.args, vec!["--quiet"]);
    assert!(old.on);
    assert!(matches!(&old.location, Location::File(f) if f.ends_with("Old App.lnk")));
    let mount = named(&raws, "mount");
    assert_eq!(mount.kind, StartupKind::StartupFolder);
    assert!(!mount.on);
    assert!(
        mount
            .program
            .as_ref()
            .is_some_and(|p| p.ends_with("mount.ps1"))
    );
    assert!(!names(&raws).contains(&"desktop"));
}

#[test]
fn services_are_automatic_ones_and_those_brokey_switched_off() {
    let (raws, _) = read();
    let nv = named(&raws, "NVIDIA Display Container LS");
    assert_eq!(nv.kind, StartupKind::Service);
    assert_eq!(nv.when, StartupWhen::Boot);
    assert_eq!(nv.scope, Scope::Machine);
    assert!(nv.on);
    assert_eq!(
        nv.program,
        p(
            r"C:\Windows\System32\DriverStore\FileRepository\nv_dispi.inf_amd64_1\Display.NvContainer\NVDisplay.Container.exe"
        )
    );
    assert_eq!(
        nv.location,
        Location::Service("NVDisplay.ContainerLocalSystem".into())
    );
    assert_eq!(fact(nv, "Runs as"), Some("LocalSystem"));

    let log = named(&raws, "Windows Event Log");
    assert_eq!(log.program, p(r"C:\Windows\System32\svchost.exe"));
    assert!(fact(log, "Starts").is_some_and(|s| s.contains("delayed")));

    let acme = named(&raws, "Acme Updater");
    assert!(!acme.on);
    assert_eq!(
        fact(acme, "Starts"),
        Some("Manual, switched off by Brokey from automatic, delayed")
    );
    assert_eq!(fact(acme, "Needed by"), Some("Acme Helper"));

    for absent in ["Acme Helper", "ManualSvc", "Disabled", "nvlddmkm"] {
        assert!(!names(&raws).contains(&absent), "{absent} is not an entry");
    }
}

#[test]
fn only_logon_and_boot_tasks_are_listed() {
    let (raws, unreadable) = read();
    let shell = named(&raws, "SignIn");
    assert_eq!(shell.kind, StartupKind::Task);
    assert_eq!(shell.scope, Scope::Machine);
    assert_eq!(shell.program, p(r"C:\Windows\system32\sihost.exe"));
    assert_eq!(shell.args, vec!["/logon"]);

    let updater = named(&raws, "Updater");
    assert_eq!(updater.scope, Scope::User);
    assert_eq!(updater.when, StartupWhen::SignIn);
    assert_eq!(updater.program, p(r"C:\Program Files\Vendor\upd.exe"));
    assert_eq!(
        fact(updater, "Starts"),
        Some("At sign-in, after 1 minute 30 seconds")
    );
    assert_eq!(fact(updater, "Author"), Some("Vendor"));
    assert_eq!(fact(updater, "Last run"), Some("2026-12-15 08:01"));
    assert_eq!(fact(updater, "Last result"), Some("0x00000000"));
    assert!(fact(updater, "Also runs").is_some_and(|v| v.contains("report.exe")));

    let boot = named(&raws, "Boot");
    assert_eq!(boot.when, StartupWhen::Boot);
    assert!(!boot.on);
    assert_eq!(boot.program, p(r"C:\Program Files\Vendor\boot.exe"));
    assert_eq!(fact(boot, "Last result"), Some("0x80070002"));

    assert!(!names(&raws).contains(&"Daily"));
    assert!(unreadable.iter().any(|s| s.contains("2 scheduled tasks")));
}

#[test]
fn store_tasks_take_their_state_and_policy_locks() {
    let (raws, _) = read();
    let spotify = named(&raws, "Spotify");
    assert_eq!(spotify.kind, StartupKind::StoreApp);
    assert_eq!(spotify.scope, Scope::User);
    assert!(!spotify.on, "State 1 is off whatever the manifest says");
    assert!(!spotify.policy_locked);
    assert_eq!(spotify.publisher.as_deref(), Some("Spotify AB"));
    assert_eq!(
        spotify.location,
        Location::StoreTask {
            family: "SpotifyAB.SpotifyMusic_zpdnekdrzrea0".into(),
            task: "SpotifyStartupTask".into()
        }
    );
    let teams = named(&raws, "Microsoft Teams");
    assert!(teams.on);
    assert!(teams.policy_locked);
    let claude = named(&raws, "Claude");
    assert!(!claude.on, "no State: the manifest's Enabled holds");
    let tray = named(&raws, "Acme Tray");
    assert!(!tray.on, "State 3 is off by policy");
    assert!(tray.policy_locked);
}

// Windows paths: `Path` splits on a backslash only on Windows, where these
// readers and writers run; the Windows CI job runs this test.
#[cfg(windows)]
#[test]
fn scripts_in_autorun_policy_winlogon_and_profiles_are_listed() {
    let (raws, _) = read();
    let autorun: Vec<&Raw> = raws
        .iter()
        .filter(|r| r.kind == StartupKind::CmdAutoRun)
        .collect();
    assert_eq!(autorun.len(), 1);
    assert_eq!(autorun[0].when, StartupWhen::ShellStart);
    assert_eq!(autorun[0].program, p(r"C:\Users\me\init.cmd"));

    let policy: Vec<&Raw> = raws
        .iter()
        .filter(|r| r.kind == StartupKind::PolicyScript)
        .collect();
    assert_eq!(policy.len(), 2, "the ini and its registry copy are one");
    let logon = policy.iter().find(|r| r.name == "logon.bat").unwrap();
    assert_eq!(logon.scope, Scope::User);
    assert_eq!(logon.when, StartupWhen::SignIn);
    assert_eq!(
        logon.program,
        p(r"C:\Windows\System32\GroupPolicy\User\Scripts\Logon\logon.bat")
    );
    assert_eq!(logon.args, vec!["/quiet"]);
    assert!(
        matches!(&logon.location, Location::PolicyIni { section, index: 0, .. } if section == "Logon")
    );
    let boot = policy.iter().find(|r| r.name == "boot.cmd").unwrap();
    assert_eq!(boot.scope, Scope::Machine);
    assert_eq!(boot.when, StartupWhen::Boot);
    assert!(!names(&raws).contains(&"bye.bat"));

    let winlogon: Vec<&Raw> = raws
        .iter()
        .filter(|r| r.kind == StartupKind::Winlogon)
        .collect();
    assert_eq!(winlogon.len(), 1, "the default Shell is not an entry");
    assert_eq!(winlogon[0].program, p(r"C:\Users\Public\extra.exe"));

    let profiles: Vec<&Raw> = raws
        .iter()
        .filter(|r| r.kind == StartupKind::PowerShellProfile)
        .collect();
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].when, StartupWhen::ShellStart);
    assert_eq!(profiles[0].scope, Scope::User);
    assert_eq!(
        profiles[0].program,
        p(r"C:\Users\me\Documents\PowerShell\Microsoft.PowerShell_profile.ps1")
    );
}

#[test]
fn assembled_the_system_and_the_owner_are_told_apart() {
    let (raws, _) = read();
    let entries = assemble(
        raws,
        &|_| None,
        Platform::Windows,
        &Places::windows(Path::new(r"C:\Windows")),
    );
    let system = |name: &str| entries.iter().find(|e| e.name == name).unwrap().system;
    assert!(system("SignIn"));
    assert!(system("Windows Event Log"));
    assert!(!system("NVIDIA Display Container LS"));
    assert!(!system("Steam"));
    let winlogon = entries
        .iter()
        .find(|e| e.kind == StartupKind::Winlogon)
        .unwrap();
    assert!(!winlogon.system);
    let mut ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
    let count = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), count, "every id is its own");
}

#[test]
fn defaults_are_not_entries() {
    assert!(userinit_extra(r"C:\Windows\system32\userinit.exe,", r"C:\Windows").is_empty());
    assert!(userinit_extra("userinit.exe,", r"C:\Windows").is_empty());
    assert!(userinit_extra(r"C:\WINDOWS\System32\Userinit.exe", r"C:\Windows").is_empty());
    assert_eq!(
        userinit_extra(r"userinit.exe, C:\x.exe", r"C:\Windows"),
        vec![r"C:\x.exe"]
    );
    assert!(shell_extra("explorer.exe", r"C:\Windows").is_empty());
    assert!(shell_extra(r"C:\Windows\Explorer.EXE", r"C:\Windows").is_empty());
    assert_eq!(shell_extra("cmd.exe", r"C:\Windows"), vec!["cmd.exe"]);
}

#[test]
fn times_and_delays_read_as_text() {
    assert_eq!(delay_text("PT30S").as_deref(), Some("30 seconds"));
    assert_eq!(delay_text("PT1M").as_deref(), Some("1 minute"));
    assert_eq!(delay_text("PT1H2M").as_deref(), Some("1 hour 2 minutes"));
    assert_eq!(delay_text("PT0S"), None);
    assert_eq!(delay_text(""), None);
    // 2023-01-01 00:00.
    assert_eq!(
        filetime_text(133_170_048_000_000_000).as_deref(),
        Some("2023-01-01 00:00")
    );
    assert_eq!(filetime_text(0), None);
    // 45000 is 2023-03-15; .5 is noon.
    assert_eq!(ole_date_text(45000.5).as_deref(), Some("2023-03-15 12:00"));
    assert_eq!(ole_date_text(0.0), None);
}

#[test]
fn a_startup_task_is_read_from_a_manifest() {
    let xml = br#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns:uap5="x" xmlns:desktop="y">
  <Applications>
    <Application Id="App" Executable="App\app.exe" EntryPoint="Windows.FullTrustApplication">
      <Extensions>
        <uap5:Extension Category="windows.startupTask">
          <uap5:StartupTask TaskId="AppStartup" Enabled="true" DisplayName="App"/>
        </uap5:Extension>
        <desktop:Extension Category="windows.startupTask" Executable="Other\other.exe" EntryPoint="Windows.FullTrustApplication">
          <desktop:StartupTask TaskId="Second" Enabled="false" DisplayName="ms-resource:Name"/>
        </desktop:Extension>
        <uap:Extension Category="windows.protocol"><uap:Protocol Name="x"/></uap:Extension>
      </Extensions>
    </Application>
  </Applications>
</Package>"#;
    let tasks = manifest_startup_tasks(xml);
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0].task_id, "AppStartup");
    assert_eq!(tasks[0].executable.as_deref(), Some(r"App\app.exe"));
    assert!(tasks[0].enabled);
    assert_eq!(tasks[0].display_name.as_deref(), Some("App"));
    assert_eq!(tasks[1].executable.as_deref(), Some(r"Other\other.exe"));
    assert!(!tasks[1].enabled);
    assert_eq!(tasks[1].display_name, None);
}

#[test]
fn ini_scripts_are_read_by_section_and_number() {
    let text = "[Logon]\r\n0CmdLine=a.bat\r\n0Parameters=-x\r\n1cmdline=b.ps1\r\n[Logoff]\r\n0CmdLine=c.bat\r\n";
    let scripts = ini_scripts(text);
    assert_eq!(
        scripts,
        vec![
            (
                "Logon".to_string(),
                0,
                "a.bat".to_string(),
                "-x".to_string()
            ),
            ("Logon".to_string(), 1, "b.ps1".to_string(), String::new()),
            ("Logoff".to_string(), 0, "c.bat".to_string(), String::new()),
        ]
    );
}

#[cfg(windows)]
#[test]
#[ignore]
fn live_startup_reads_this_machine() {
    let view = LiveStartupView::new();
    let started = std::time::Instant::now();
    let mut unreadable = Vec::new();
    let raws = read_windows(&view, &mut unreadable);
    let took = started.elapsed();
    let root = view.windows_folder().expect("the Windows folder");
    let entries = assemble(
        raws.clone(),
        &|_| None,
        Platform::Windows,
        &Places::windows(&root),
    );
    let mut counts = std::collections::BTreeMap::new();
    for e in &entries {
        *counts.entry(format!("{:?}", e.kind)).or_insert(0) += 1;
        let raw = raws
            .iter()
            .find(|r| crate::startup::entry_id(r.kind, &r.location) == e.id)
            .unwrap();
        println!(
            "{:?}\t{:?}\ton={}\tsystem={}\t{}\t{}\t{}",
            e.kind,
            e.scope,
            e.on,
            e.system,
            e.name,
            raw.program
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            raw.signer.clone().unwrap_or_default()
        );
    }
    println!("counts: {counts:?}");
    println!("total: {} in {took:?}", entries.len());
    println!("unreadable: {unreadable:?}");
    assert!(!entries.is_empty());
}

#[test]
fn the_windows_folder_is_the_systems_and_bare_modules_are_found_there() {
    let view = FixtureStartupView::from_json(
        r#"{
            "env": {"SystemRoot": "C:\\Evil", "windir": "C:\\Evil"},
            "windows": "C:\\Windows",
            "registry": {"Hklm": {"Software\\Microsoft\\Windows\\CurrentVersion\\Run": {
                "values": [
                    ["Panel", {"sz": "rundll32 shell32.dll,Control_RunDLL"}],
                    ["Gone", {"sz": "rundll32 nothere,Run"}]
                ]
            }}},
            "exists": [
                "C:\\Windows\\System32\\rundll32.exe",
                "C:\\Windows\\System32\\shell32.dll",
                "C:\\Evil\\System32\\rundll32.exe"
            ],
            "signers": {"C:\\Windows\\System32\\rundll32.exe": "Microsoft Windows"}
        }"#,
    );
    let mut unreadable = Vec::new();
    let raws = read_windows(&view, &mut unreadable);
    let panel = named(&raws, "Panel");
    assert_eq!(panel.program, p(r"C:\Windows\System32\rundll32.exe"));
    assert_eq!(
        panel.args,
        vec![r"C:\Windows\System32\shell32.dll,Control_RunDLL"]
    );
    let entries = assemble(
        raws,
        &|_| None,
        Platform::Windows,
        &Places::windows(Path::new(r"C:\Windows")),
    );
    let system = |name: &str| entries.iter().find(|e| e.name == name).unwrap().system;
    assert!(system("Panel"));
    assert!(
        !system("Gone"),
        "a module that is not in System32 is not Windows'"
    );
}
