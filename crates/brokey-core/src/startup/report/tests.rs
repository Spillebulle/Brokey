use super::*;
use crate::startup::FixtureStartupView;
use crate::{
    Op, Package, Query, SourceKind, SourceStatus, StartupKind, Step, Store, Update, system,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A source that owns what the test says, by exact path or by install
/// folder, and says what the test says about explicit installs.
struct Fake {
    kind: SourceKind,
    installed: Vec<Package>,
    files: HashMap<String, String>,
    folders: Vec<(PathBuf, String)>,
    explicit: HashMap<String, bool>,
}

impl Fake {
    fn new(kind: SourceKind) -> Fake {
        Fake {
            kind,
            installed: Vec::new(),
            files: HashMap::new(),
            folders: Vec::new(),
            explicit: HashMap::new(),
        }
    }

    fn package(mut self, id: &str, name: &str) -> Fake {
        let mut p = Package::new(self.kind, id, name);
        p.installed = true;
        self.installed.push(p);
        self
    }

    fn file(mut self, path: &str, id: &str) -> Fake {
        self.files.insert(path.to_string(), id.to_string());
        self
    }

    fn folder(mut self, folder: &str, id: &str) -> Fake {
        self.folders.push((PathBuf::from(folder), id.to_string()));
        self
    }

    fn explicit(mut self, id: &str, explicit: bool) -> Fake {
        self.explicit.insert(id.to_string(), explicit);
        self
    }
}

impl crate::Source for Fake {
    fn kind(&self) -> SourceKind {
        self.kind
    }
    fn status(&self) -> SourceStatus {
        SourceStatus {
            kind: self.kind,
            available: true,
            reason: None,
            detail: None,
            searchable: false,
            setup: None,
        }
    }
    fn search(&self, _query: &Query) -> crate::Result<Vec<Package>> {
        Ok(Vec::new())
    }
    fn installed(&self) -> crate::Result<Vec<Package>> {
        Ok(self.installed.clone())
    }
    fn updates(&self) -> crate::Result<Vec<Update>> {
        Ok(Vec::new())
    }
    fn details(&self, id: &str) -> crate::Result<Package> {
        Err(crate::Error::new(format!("{id} is not known.")))
    }
    fn plan(&self, _op: &Op) -> crate::Result<Vec<Step>> {
        Ok(Vec::new())
    }
    fn owners_of(&self, paths: &[PathBuf]) -> Vec<crate::Claim> {
        let mut out: Vec<crate::Claim> = paths
            .iter()
            .filter_map(|p| {
                let key = p.to_string_lossy().replace('\\', "/");
                self.files
                    .get(&key)
                    .map(|id| crate::Claim::exact(p.clone(), id.clone()))
            })
            .collect();
        out.extend(owned_by_folders(paths, &self.folders));
        out
    }
    fn installed_explicitly(&self, id: &str) -> Option<bool> {
        self.explicit.get(id).copied()
    }
}

fn store(sources: Vec<Fake>) -> Store {
    Store {
        system: system::from_os_release("ID=arch\n"),
        sources: sources
            .into_iter()
            .map(|s| Box::new(s) as Box<dyn crate::Source>)
            .collect(),
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/startup")
}

fn kde() -> LinuxMachine {
    LinuxMachine {
        roots: LinuxRoots {
            root: fixtures().join("linux-kde"),
            home: PathBuf::from("/home/user"),
            desktop: vec!["KDE".into()],
            plasma6: true,
        },
        path: vec!["/usr/local/bin".into(), "/usr/bin".into()],
        switched_off: HashSet::new(),
    }
}

fn windows_view() -> FixtureStartupView {
    FixtureStartupView::load(&fixtures().join("windows.json"))
}

fn named<'a>(report: &'a StartupReport, name: &str) -> &'a StartupEntry {
    report
        .entries
        .iter()
        .find(|e| e.name == name)
        .unwrap_or_else(|| {
            panic!(
                "no entry named {name}; have {:?}",
                report.entries.iter().map(|e| &e.name).collect::<Vec<_>>()
            )
        })
}

fn cache() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

const DOCKER_UNIT: &str = "/usr/lib/systemd/system/docker.service";

#[test]
fn a_pacman_owned_unit_is_switchable_only_when_installed_explicitly() {
    let report_with = |pacman: Fake| linux_report(&store(vec![pacman]), &kde(), true);

    let explicit = report_with(
        Fake::new(SourceKind::Pacman)
            .package("docker", "Docker")
            .file(DOCKER_UNIT, "docker")
            .explicit("docker", true),
    );
    let docker = named(&explicit, "docker");
    assert_eq!(docker.locked, None);
    let owner = docker.owner.as_ref().expect("pacman owns the unit");
    assert_eq!(owner.package.source, SourceKind::Pacman);
    assert_eq!(owner.package.id, "docker");
    assert_eq!(owner.name, "Docker");

    let dependency = report_with(
        Fake::new(SourceKind::Pacman)
            .package("docker", "Docker")
            .file(DOCKER_UNIT, "docker")
            .explicit("docker", false),
    );
    assert_eq!(
        named(&dependency, "docker").locked.as_deref(),
        Some(crate::startup::classify::DEPENDENCY)
    );

    let unknown = report_with(Fake::new(SourceKind::Pacman).package("docker", "Docker"));
    let docker = named(&unknown, "docker");
    assert_eq!(
        docker.locked.as_deref(),
        Some("Brokey cannot tell who installed this, so it leaves it alone.")
    );
    assert_eq!(docker.owner, None, "unknown stays unknown");
}

#[test]
fn a_foreign_package_is_the_aurs_when_pacman_owns_its_file() {
    let pacman = Fake::new(SourceKind::Pacman)
        .file(DOCKER_UNIT, "docker")
        .explicit("docker", true);
    let aur = Fake::new(SourceKind::Aur).package("docker", "Docker (AUR)");
    let report = linux_report(&store(vec![pacman, aur]), &kde(), true);
    let owner = named(&report, "docker").owner.clone().unwrap();
    assert_eq!(owner.package.source, SourceKind::Aur);
    assert_eq!(owner.name, "Docker (AUR)");
}

#[test]
fn a_users_own_autostart_entry_is_owned_through_its_program_on_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("home/user/.config/autostart")).unwrap();
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    std::fs::write(
        root.join("home/user/.config/autostart/steam.desktop"),
        "[Desktop Entry]\nName=Steam\nExec=steam -silent %U\nIcon=steam\n",
    )
    .unwrap();
    std::fs::write(root.join("usr/bin/steam"), "").unwrap();
    let machine = LinuxMachine {
        roots: LinuxRoots {
            root: root.to_path_buf(),
            home: PathBuf::from("/home/user"),
            desktop: vec!["KDE".into()],
            plasma6: true,
        },
        path: vec!["/usr/local/bin".into(), "/usr/bin".into()],
        switched_off: HashSet::new(),
    };
    let pacman = Fake::new(SourceKind::Pacman)
        .package("steam", "Steam")
        .file("/usr/bin/steam", "steam");
    let report = linux_report(&store(vec![pacman]), &machine, true);
    let steam = named(&report, "Steam");
    assert_eq!(steam.owner.as_ref().unwrap().package.id, "steam");
}

#[test]
fn an_off_unit_is_listed_only_if_masked_or_switched_off_by_brokey() {
    let store = store(vec![]);
    let report = linux_report(&store, &kde(), true);
    assert!(
        !report.entries.iter().any(|e| e.name == "sshd"),
        "off with no link, and not Brokey's doing"
    );
    assert!(!named(&report, "cups").on, "a masked unit stays");

    let mut machine = kde();
    machine.switched_off.insert(crate::startup::entry_id(
        StartupKind::SystemUnit,
        &Location::Unit {
            name: "sshd.service".into(),
            user: false,
        },
    ));
    let report = linux_report(&store, &machine, true);
    assert!(!named(&report, "sshd").on);
}

#[test]
fn a_profile_d_file_a_package_owns_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("etc/profile.d")).unwrap();
    std::fs::write(root.join("etc/profile.d/locale.sh"), "export LANG=C\n").unwrap();
    std::fs::write(root.join("etc/profile.d/mine.sh"), "/opt/x/run &\n").unwrap();
    let machine = LinuxMachine {
        roots: LinuxRoots {
            root: root.to_path_buf(),
            home: PathBuf::from("/home/user"),
            desktop: vec![],
            plasma6: false,
        },
        path: vec!["/usr/bin".into()],
        switched_off: HashSet::new(),
    };
    let pacman = Fake::new(SourceKind::Pacman).file("/etc/profile.d/locale.sh", "filesystem");
    let report = linux_report(&store(vec![pacman]), &machine, true);
    let names: Vec<_> = report.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["mine.sh"]);
}

#[test]
fn the_record_of_what_brokey_switched_off_is_one_id_per_line() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    assert_eq!(
        record_path_with(home, None),
        home.join(".local/state/brokey/startup-off")
    );
    assert_eq!(
        record_path_with(home, Some("/x/state")),
        PathBuf::from("/x/state").join("brokey/startup-off")
    );
    assert_eq!(
        record_path_with(home, Some("relative")),
        home.join(".local/state/brokey/startup-off"),
        "a relative XDG_STATE_HOME is ignored, as the specification says"
    );
    let file = home.join("startup-off");
    std::fs::write(
        &file,
        "system_unit:system\\sshd.service\n\n  user_unit:x \n",
    )
    .unwrap();
    let read = read_switched_off(&file);
    assert_eq!(read.len(), 2);
    assert!(read.contains("system_unit:system\\sshd.service"));
    assert!(read.contains("user_unit:x"));
    assert!(read_switched_off(&home.join("none")).is_empty());
}

#[test]
fn a_run_entry_under_a_winget_packages_folder_gets_that_owner() {
    let arp = Fake::new(SourceKind::Arp)
        .package("hkcu\\Steam", "Steam")
        .folder("C:\\Program Files (x86)\\Steam", "hkcu\\Steam");
    let winget = Fake::new(SourceKind::Winget)
        .package("Valve.Steam", "Steam")
        .folder("c:/program files (x86)/steam/", "Valve.Steam");
    let cache = cache();
    let report = windows_report(
        &store(vec![arp, winget]),
        &windows_view(),
        true,
        cache.path(),
    );
    let steam = named(&report, "Steam");
    let owner = steam.owner.as_ref().expect("the folder is winget's");
    assert_eq!(owner.package.source, SourceKind::Winget);
    assert_eq!(owner.package.id, "Valve.Steam");
    assert_eq!(owner.name, "Steam");
    // A program in no package's folder has no owner.
    assert_eq!(named(&report, "Helper").owner, None);
}

#[test]
fn a_store_task_belongs_to_its_own_package() {
    let msix = Fake::new(SourceKind::Msix)
        .package("SpotifyAB.SpotifyMusic_zpdnekdrzrea0", "Spotify Music");
    let cache = cache();
    let report = windows_report(&store(vec![msix]), &windows_view(), true, cache.path());
    let owner = named(&report, "Spotify").owner.clone().unwrap();
    assert_eq!(owner.package.source, SourceKind::Msix);
    assert_eq!(owner.name, "Spotify Music");
}

#[test]
fn the_longest_folder_wins_and_broad_folders_and_ties_are_ignored() {
    let p = |s: &str| PathBuf::from(s);
    let folders = vec![
        (p("C:\\Program Files (x86)\\Steam"), "steam".to_string()),
        (
            p("C:\\Program Files (x86)\\Steam\\steamapps\\common\\Game"),
            "game".to_string(),
        ),
        (p("C:\\Program Files"), "everything".to_string()),
        (p("D:\\"), "drive".to_string()),
        (p("C:\\Windows"), "windows".to_string()),
        (p("C:\\WINDOWS\\SysWOW64"), "rundll".to_string()),
        (p("C:\\ProgramData"), "data".to_string()),
        (
            p("C:\\Users\\me\\AppData\\Local\\Programs"),
            "programs".to_string(),
        ),
        (p("C:\\Twin"), "a".to_string()),
        (p("C:\\Twin\\"), "b".to_string()),
    ];
    let broad = Broad {
        windows: Some(p("C:\\Windows")),
        exact: vec![
            p("C:\\Program Files"),
            p("C:\\Program Files (x86)"),
            p("C:\\ProgramData"),
            p("C:\\Users\\me\\AppData\\Local\\Programs"),
        ],
    };
    let paths = vec![
        p("C:\\Program Files (x86)\\Steam\\steam.exe"),
        p("c:/program files (x86)/steam/steamapps/common/game/game.exe"),
        p("C:\\Program Files\\Other\\o.exe"),
        p("D:\\Tools\\t.exe"),
        p("C:\\Windows\\System32\\x.exe"),
        p("C:\\Windows\\SysWOW64\\XtuService.exe"),
        p("C:\\ProgramData\\Vendor\\v.exe"),
        p("C:\\Users\\me\\AppData\\Local\\Programs\\x\\x.exe"),
        p("C:\\Twin\\t.exe"),
        p("C:\\Program Files (x86)\\Steamy\\s.exe"),
    ];
    let claims = owned_by_folders(&paths, &folders);
    let owner = |path: &PathBuf| {
        let on: Vec<(SourceKind, crate::Claim)> = claims
            .iter()
            .filter(|c| &c.path == path)
            .map(|c| (SourceKind::Arp, c.clone()))
            .collect();
        best_claims(&on, &broad).first().map(|r| r.id.clone())
    };
    let owners: Vec<Option<String>> = paths.iter().map(owner).collect();
    let s = |x: &str| Some(x.to_string());
    assert_eq!(
        owners,
        [
            s("steam"),
            s("game"),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None
        ]
    );
}

#[test]
fn across_sources_the_most_specific_folder_wins() {
    let text = std::fs::read_to_string(fixtures().join("windows.json")).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    json["registry"]["Hkcu"]["Software\\Microsoft\\Windows\\CurrentVersion\\Run"]["values"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!([
            "Game",
            {"sz": "\"C:\\Program Files (x86)\\Steam\\steamapps\\common\\Game\\game.exe\""}
        ]));
    let view = FixtureStartupView::from_json(&json.to_string());
    let winget = Fake::new(SourceKind::Winget)
        .package("Valve.Steam", "Steam")
        .folder("C:\\Program Files (x86)\\Steam", "Valve.Steam");
    let arp = Fake::new(SourceKind::Arp)
        .package("hkcu\\Steam App 1", "The Game")
        .folder(
            "C:\\Program Files (x86)\\Steam\\steamapps\\common\\Game",
            "hkcu\\Steam App 1",
        );
    let cache = cache();
    let report = windows_report(&store(vec![winget, arp]), &view, true, cache.path());
    let game = named(&report, "Game")
        .owner
        .clone()
        .expect("the game's folder");
    assert_eq!(game.package.source, SourceKind::Arp);
    assert_eq!(game.name, "The Game");
    let steam = named(&report, "Steam").owner.clone().unwrap();
    assert_eq!(steam.package.id, "Valve.Steam");

    // Two package managers claiming the same folder for different packages
    // is a guess: no owner.
    let a = Fake::new(SourceKind::Winget)
        .package("A", "A")
        .folder("C:\\Program Files (x86)\\Steam", "A");
    let b = Fake::new(SourceKind::Scoop)
        .package("B", "B")
        .folder("C:\\Program Files (x86)\\Steam", "B");
    let report = windows_report(&store(vec![a, b]), &view, true, cache.path());
    assert_eq!(named(&report, "Steam").owner, None);
}

#[test]
fn a_program_running_in_a_process_that_will_not_say_its_path_is_unknown() {
    let text = std::fs::read_to_string(fixtures().join("windows.json")).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    json["opaque_processes"] = serde_json::json!(["Steam.exe"]);
    let view = FixtureStartupView::from_json(&json.to_string());
    assert_eq!(windows_detail_of(&view, "Steam").running, None);
    assert_eq!(windows_detail_of(&view, "Helper").running, Some(false));
}

#[test]
fn on_linux_an_unreadable_exe_link_makes_running_unknown() {
    use std::io::{Error, ErrorKind};
    let same = |p: &Path| PathBuf::from(slash(p));
    let program = Path::new("/usr/bin/steam");
    let ok = |s: &str| Ok(PathBuf::from(s));
    let gone = || Err(Error::from(ErrorKind::NotFound));
    let denied = || Err(Error::from(ErrorKind::PermissionDenied));
    assert_eq!(
        running_among(program, [denied(), ok("/usr/bin/steam")].into_iter(), &same),
        Some(true)
    );
    assert_eq!(
        running_among(program, [ok("/usr/bin/steam (deleted)")].into_iter(), &same),
        Some(true)
    );
    assert_eq!(
        running_among(program, [ok("/usr/bin/bash"), denied()].into_iter(), &same),
        None
    );
    assert_eq!(
        running_among(program, [ok("/usr/bin/bash"), gone()].into_iter(), &same),
        Some(false)
    );
}

#[test]
fn the_broad_folders_come_from_the_view() {
    let text = std::fs::read_to_string(fixtures().join("windows.json")).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    json["broad"] = serde_json::json!(["C:\\Program Files (x86)"]);
    let view = FixtureStartupView::from_json(&json.to_string());
    let arp = Fake::new(SourceKind::Arp)
        .package("hklm\\Everything", "Everything")
        .folder("C:\\Program Files (x86)", "hklm\\Everything");
    let cache = cache();
    let report = windows_report(&store(vec![arp]), &view, true, cache.path());
    assert_eq!(named(&report, "Steam").owner, None);
    let report = windows_report(
        &store(vec![
            Fake::new(SourceKind::Arp)
                .package("hklm\\Everything", "Everything")
                .folder("C:\\Program Files (x86)", "hklm\\Everything"),
        ]),
        &windows_view(),
        true,
        cache.path(),
    );
    assert!(
        named(&report, "Steam").owner.is_some(),
        "not broad in the plain fixture"
    );
}

#[test]
fn hiding_the_systems_own_keeps_what_could_not_be_read() {
    let cache = cache();
    let store = store(vec![]);
    let all = windows_report(&store, &windows_view(), true, cache.path());
    let shown = windows_report(&store, &windows_view(), false, cache.path());
    assert!(all.available);
    assert!(all.entries.iter().any(|e| e.system));
    assert!(!shown.entries.iter().any(|e| e.system));
    assert!(shown.entries.len() < all.entries.len());
    assert!(!all.unreadable.is_empty());
    assert_eq!(shown.unreadable, all.unreadable);
    assert!(
        shown
            .unreadable
            .contains(&"2 scheduled tasks could not be read.".to_string())
    );
}

#[test]
fn the_windows_folder_comes_from_the_view_not_the_environment() {
    let cache = cache();
    let report = windows_report(&store(vec![]), &windows_view(), true, cache.path());
    assert!(named(&report, "SecurityHealth").system);
    // The environment still says C:, the system says D:. What the system
    // says is what counts.
    let text = std::fs::read_to_string(fixtures().join("windows.json")).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    json["windows"] = "D:\\Windows".into();
    let view = FixtureStartupView::from_json(&json.to_string());
    let report = windows_report(&store(vec![]), &view, true, cache.path());
    assert!(!named(&report, "SecurityHealth").system);
    // And when it will not say, nothing is Windows' own, and the page is told.
    json["windows"] = serde_json::Value::Null;
    let view = FixtureStartupView::from_json(&json.to_string());
    let report = windows_report(&store(vec![]), &view, true, cache.path());
    assert!(!report.entries.iter().any(|e| e.system));
    assert!(report.unreadable.iter().any(|u| u.contains("Windows' own")));
}

fn fact<'a>(detail: &'a StartupDetail, label: &str) -> Option<&'a str> {
    detail
        .facts
        .iter()
        .find(|f| f.label == label)
        .map(|f| f.value.as_str())
}

fn windows_detail_of(view: &FixtureStartupView, name: &str) -> StartupDetail {
    let cache = cache();
    let store = store(vec![]);
    let report = windows_report(&store, view, true, cache.path());
    let id = named(&report, name).id.clone();
    windows_detail(&store, view, &id, cache.path()).unwrap()
}

#[test]
fn the_detail_of_a_program_outside_windows_does_not_claim_a_signature() {
    let detail = windows_detail_of(&windows_view(), "Steam");
    assert_eq!(fact(&detail, "Signature"), Some("Not checked"));
    assert_eq!(fact(&detail, "Publisher"), Some("Valve Corporation"));
    assert_eq!(fact(&detail, "Version"), Some("9.0.0.0"));
    assert_eq!(
        fact(&detail, "Program"),
        Some("C:\\Program Files (x86)\\Steam\\steam.exe")
    );
    assert_eq!(fact(&detail, "Arguments"), Some("-silent"));
    assert!(
        detail
            .facts
            .iter()
            .all(|f| !f.value.to_lowercase().contains("verified"))
    );
    assert_eq!(
        detail.location,
        "HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run"
    );
    assert_eq!(fact(&detail, "Value"), Some("Steam"));
}

#[test]
fn the_detail_inside_windows_says_who_signed_it() {
    let detail = windows_detail_of(&windows_view(), "SecurityHealth");
    assert_eq!(
        fact(&detail, "Signature"),
        Some("Signed by Microsoft Windows")
    );
}

#[test]
fn the_detail_says_a_missing_program_is_no_longer_there() {
    let detail = windows_detail_of(&windows_view(), "Gone");
    assert_eq!(fact(&detail, "File"), Some(NO_LONGER_THERE));
    assert_eq!(detail.running, Some(false));
    assert_eq!(fact(&detail, "Signature"), None, "nothing to check");
}

#[test]
fn the_detail_has_size_date_running_and_a_preview() {
    let text = std::fs::read_to_string(fixtures().join("windows.json")).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    json["file_info"] = serde_json::json!({
        "C:\\Program Files (x86)\\Steam\\steam.exe": {"size": 4_404_019, "modified": 1_765_929_600}
    });
    json["running"] = serde_json::json!(["c:/program files (x86)/steam/STEAM.EXE"]);
    let view = FixtureStartupView::from_json(&json.to_string());
    let detail = windows_detail_of(&view, "Steam");
    assert_eq!(fact(&detail, "Size"), Some("4.2 MB"));
    // 2025-12-17 00:00 UTC, an hour ahead in the fixture's zone.
    assert_eq!(fact(&detail, "Modified"), Some("2025-12-17 01:00"));
    assert_eq!(detail.running, Some(true));
    assert_eq!(detail.preview, None, "a program is not a script");

    let profile = windows_detail_of(&view, "PowerShell 7 console profile");
    assert_eq!(
        profile.preview.as_deref(),
        Some("Set-Alias ll Get-ChildItem")
    );
    let open = profile.open.unwrap().to_string_lossy().replace('/', "\\");
    assert_eq!(open, "C:\\Users\\me\\Documents\\PowerShell");
}

#[test]
fn a_detail_for_an_id_that_is_gone_says_the_list_changed() {
    let cache = cache();
    let err = windows_detail(
        &store(vec![]),
        &windows_view(),
        "run_key:nothing",
        cache.path(),
    )
    .unwrap_err();
    assert_eq!(err.message, CHANGED);
}

#[test]
fn an_entry_read_by_id_carries_its_raw_and_its_lock() {
    let pacman = Fake::new(SourceKind::Pacman)
        .file(DOCKER_UNIT, "docker")
        .explicit("docker", false);
    let store = store(vec![pacman]);
    let id = crate::startup::entry_id(
        StartupKind::SystemUnit,
        &Location::Unit {
            name: "docker.service".into(),
            user: false,
        },
    );
    let (raw, entry) = linux_entry(&store, &kde(), &id).unwrap();
    assert_eq!(raw.name, "docker");
    assert_eq!(
        entry.locked.as_deref(),
        Some(crate::startup::classify::DEPENDENCY)
    );
    assert!(linux_entry(&store, &kde(), "system_unit:system\\nothing.service").is_err());
}

#[test]
fn the_linux_detail_moves_the_script_into_the_preview_and_names_the_package() {
    let pacman = Fake::new(SourceKind::Pacman)
        .package("docker", "Docker")
        .file(DOCKER_UNIT, "docker")
        .explicit("docker", true);
    let store = store(vec![pacman]);
    let report = linux_report(&store, &kde(), true);
    let id = named(&report, "docker").id.clone();
    let detail = linux_detail(&store, &kde(), &id).unwrap();
    assert_eq!(fact(&detail, "Package"), Some("docker"));
    assert_eq!(detail.location, DOCKER_UNIT);

    let id = named(&report, ".profile").id.clone();
    let detail = linux_detail(&store, &kde(), &id).unwrap();
    assert!(
        detail
            .preview
            .as_deref()
            .unwrap()
            .contains("syncthing-tray")
    );
    assert_eq!(fact(&detail, "Script"), None);
}

/// This machine, read-only: prints how long the report takes and what it
/// found. Run with `cargo test -p brokey-core -- --ignored live_startup_report`.
#[test]
#[ignore]
fn live_startup_report_on_this_machine() {
    use std::time::Instant;
    let started = Instant::now();
    let store = Store::detect();
    println!("detect: {:?}", started.elapsed());
    for round in ["first", "second"] {
        let started = Instant::now();
        let installed = store.installed();
        println!(
            "{round} installed: {:?}, {} apps",
            started.elapsed(),
            installed.apps.len()
        );
        let started = Instant::now();
        let shown = store.startup(false);
        let shown_time = started.elapsed();
        let started = Instant::now();
        let all = store.startup(true);
        let all_time = started.elapsed();
        let owned = all.entries.iter().filter(|e| e.owner.is_some()).count();
        let icons = all.entries.iter().filter(|e| e.icon.is_some()).count();
        println!(
            "{round} startup(false): {shown_time:?}, {} entries; startup(true): {all_time:?}, {} entries, {} system, {owned} with an owner, {icons} with an icon, {} unreadable",
            shown.entries.len(),
            all.entries.len(),
            all.entries.iter().filter(|e| e.system).count(),
            all.unreadable.len()
        );
        if round == "first" {
            for e in shown.entries.iter() {
                println!(
                    "  {:<40} {:<14} {}",
                    e.name,
                    format!("{:?}", e.kind),
                    e.owner
                        .as_ref()
                        .map(|o| format!("{}, {:?}", o.name, o.package.source))
                        .unwrap_or_else(|| "-".into())
                );
            }
            for u in &all.unreadable {
                println!("  unreadable: {u}");
            }
        }
        assert!(all.available);
        assert!(!all.entries.is_empty());
    }
    #[cfg(windows)]
    {
        let view = crate::startup::LiveStartupView::new();
        let started = Instant::now();
        let raws = read_windows(&view, &mut Vec::new());
        println!("read_windows: {:?}", started.elapsed());
        let started = Instant::now();
        let claimed = claims(
            &store,
            &raws,
            &|raw| raw.program.iter().cloned().collect(),
            &view.broad_folders(),
        );
        println!(
            "owners_of: {:?}, {} claimed",
            started.elapsed(),
            claimed.iter().filter(|c| !c.is_empty()).count()
        );
        for source in &store.sources {
            let paths: Vec<PathBuf> = raws.iter().filter_map(|r| r.program.clone()).collect();
            let started = Instant::now();
            let n = source.owners_of(&paths).len();
            println!("  {:?}: {:?}, {n}", source.kind(), started.elapsed());
        }
        let started = Instant::now();
        let _ = Installed::read(&store);
        println!("installed: {:?}", started.elapsed());
        let dir = tempfile::tempdir().unwrap();
        let mut pairs = windows_pairs(&store, &view, true, None, &mut Vec::new());
        pairs.retain(|(_, e)| !e.system);
        let started = Instant::now();
        windows_icons(&view, &mut pairs, dir.path());
        println!("icons, cold cache: {:?}", started.elapsed());
        let started = Instant::now();
        windows_icons(&view, &mut pairs, dir.path());
        println!("icons, warm cache: {:?}", started.elapsed());
    }
    let first = store.startup(false).entries.into_iter().next().unwrap();
    let started = Instant::now();
    let detail = store.startup_detail(&first.id).unwrap();
    println!("detail of {}: {:?}", first.name, started.elapsed());
    for f in &detail.facts {
        println!("  {}: {}", f.label, f.value);
    }
    println!(
        "  location: {}, running: {:?}",
        detail.location, detail.running
    );
    let (_, again) = store.startup_entry(&first.id).unwrap();
    assert_eq!(again.id, first.id);
}
