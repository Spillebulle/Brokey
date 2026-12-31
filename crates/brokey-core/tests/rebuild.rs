//! A system update that would break a package from the AUR, from the
//! databases to the finished plan: the pacman and AUR sources together in a
//! store, over tiny databases written here by hand. `live_saved_databases`
//! runs the same code over the databases of a real machine, and
//! `live_container_*` runs whole changes with a real pacman and the real
//! helper, from `packaging/linux/test-arch-rebuild.sh`.

#![cfg(unix)]

use brokey_core::appstream::Catalogue;
use brokey_core::http::Client;
use brokey_core::sources::linux::aur::{self, Aur};
use brokey_core::sources::linux::pacman::{self, Pacman};
use brokey_core::system::from_os_release;
use brokey_core::transaction::allow;
use brokey_core::transaction::plan::rebuild::rebuild_notice;
use brokey_core::upgrade::Origin;
use brokey_core::{Error, Op, PackageRef, Plan, Rebuild, Result, Source, SourceKind, Store};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// `(name, version, [(FIELD, values)])`.
type Desc<'a> = (&'a str, &'a str, &'a [(&'a str, &'a [&'a str])]);

fn text((name, version, fields): &Desc) -> String {
    let mut out = format!("%NAME%\n{name}\n\n%VERSION%\n{version}\n\n");
    for (key, values) in *fields {
        out.push_str(&format!("%{key}%\n{}\n\n", values.join("\n")));
    }
    out
}

struct Machine {
    dir: tempfile::TempDir,
}

impl Machine {
    fn new(conf_extra: &str, installed: &[Desc], extra: &[Desc]) -> Machine {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(
            root.join("pacman.conf"),
            format!("[options]\n{conf_extra}\n[extra]\nInclude = /dev/null\n"),
        )
        .unwrap();
        for package in installed {
            let at = root
                .join("local")
                .join(format!("{}-{}", package.0, package.1));
            std::fs::create_dir_all(&at).unwrap();
            std::fs::write(at.join("desc"), text(package)).unwrap();
        }
        let mut tar = tar::Builder::new(Vec::new());
        for package in extra {
            let text = text(package);
            let mut header = tar::Header::new_gnu();
            header.set_size(text.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(
                &mut header,
                format!("{}-{}/desc", package.0, package.1),
                text.as_bytes(),
            )
            .unwrap();
        }
        std::fs::create_dir_all(root.join("sync")).unwrap();
        std::fs::write(root.join("sync/extra.db"), tar.into_inner().unwrap()).unwrap();
        Machine { dir }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn cache(&self) -> PathBuf {
        self.root().join(".cache/brokey/aur")
    }

    fn pacman(&self) -> Pacman {
        Pacman::with_paths(
            pacman::Paths {
                conf: self.root().join("pacman.conf"),
                sync_dir: self.root().join("sync"),
                local_dir: self.root().join("local"),
                cache_dir: self.root().join("cache"),
                pacman: None,
            },
            Arc::new(Catalogue::default()),
        )
    }

    fn aur(&self, rpc: impl Fn(&str) -> Result<String> + Send + Sync + 'static) -> Aur {
        Aur::new(
            &from_os_release("ID=arch\n"),
            Arc::new(Client::new(self.root().join("http"))),
            Arc::new(Catalogue::default()),
        )
        .with_paths(aur::Paths {
            pacman_conf: self.root().join("pacman.conf"),
            local_db: self.root().join("local"),
            sync_dir: self.root().join("sync"),
            cache: self.cache(),
            root: self.root().to_path_buf(),
        })
        .with_rpc(rpc)
    }

    fn store(&self, records: Vec<serde_json::Value>) -> Store {
        self.store_with(answering(records))
    }

    fn store_with(&self, rpc: impl Fn(&str) -> Result<String> + Send + Sync + 'static) -> Store {
        Store {
            system: from_os_release("ID=arch\n"),
            sources: vec![Box::new(self.pacman()), Box::new(self.aur(rpc))],
        }
    }
}

/// An AUR record: name, base, version, depends, make depends.
fn record(
    name: &str,
    base: &str,
    version: &str,
    depends: &[&str],
    make: &[&str],
) -> serde_json::Value {
    serde_json::json!({
        "Name": name, "PackageBase": base, "Version": version, "Description": "x",
        "Depends": depends, "MakeDepends": make,
    })
}

/// The AUR's `info` for one or several names, from `records`.
fn answering(
    records: Vec<serde_json::Value>,
) -> impl Fn(&str) -> Result<String> + Send + Sync + 'static {
    move |url: &str| {
        if url.contains(".SRCINFO") {
            return Err(Error::new("404"));
        }
        let asked: Vec<&str> = url
            .split_once("/info?")
            .map(|(_, q)| {
                q.split('&')
                    .filter_map(|a| a.strip_prefix("arg[]="))
                    .collect()
            })
            .unwrap_or_default();
        let found: Vec<&serde_json::Value> = records
            .iter()
            .filter(|r| asked.contains(&r["Name"].as_str().unwrap()))
            .collect();
        Ok(serde_json::json!({"type": "multiinfo", "results": found}).to_string())
    }
}

const TOOLS: [Desc; 2] = [("base-devel", "1-1", &[]), ("git", "2-1", &[])];

/// The failure of 31 December 2026 in small.
fn jxl() -> Machine {
    let mut installed = TOOLS.to_vec();
    installed.extend::<Vec<Desc>>(vec![
        ("libjxl", "0.12-1", &[("PROVIDES", &["libjxl.so=0.12-64"])]),
        ("python", "3.14-1", &[]),
        (
            "python-dlib",
            "20.0.1-2",
            &[
                ("BASE", &["python-dlib"]),
                ("DEPENDS", &["libjxl.so=0.12-64", "python"]),
            ],
        ),
        ("howdy", "1-1", &[("DEPENDS", &["python-dlib"])]),
    ]);
    Machine::new(
        "",
        &installed,
        &[
            ("libjxl", "0.13-1", &[("PROVIDES", &["libjxl.so=0.13-64"])]),
            ("python", "3.14-1", &[]),
            ("cmake", "4-1", &[]),
            ("steam", "1-1", &[]),
        ],
    )
}

fn dlib(version: &str) -> serde_json::Value {
    record(
        "python-dlib",
        "python-dlib",
        version,
        &["libjxl.so", "python"],
        &["cmake"],
    )
}

fn howdy() -> serde_json::Value {
    record("howdy", "howdy", "1-1", &["python-dlib"], &[])
}

fn package(source: SourceKind, id: &str) -> PackageRef {
    PackageRef {
        source,
        id: id.into(),
    }
}

fn update_all(source: SourceKind) -> Op {
    Op::UpdateAll { source }
}

/// Program and arguments, with the build folder written as `@`.
fn commands(machine: &Machine, plan: &Plan) -> Vec<String> {
    let cache = machine.cache().display().to_string();
    plan.steps
        .iter()
        .map(|s| format!("{} {}", s.command.program, s.command.args.join(" ")).replace(&cache, "@"))
        .collect()
}

const DLIB_STEPS: [&str; 4] = [
    "git clone --depth 1 https://aur.archlinux.org/python-dlib.git @/python-dlib",
    "makepkg --force --clean --cleanbuild --noconfirm",
    "pacman -U --noconfirm @/out/python-dlib/python-dlib-*.pkg.tar*",
    "rm -rf -- @/out/python-dlib",
];
const UPDATE: &str = "pacman -Syu --noconfirm --assume-installed=libjxl.so=0.12-64";
const MAKE: &str = "pacman -S --noconfirm --needed --asdeps cmake";

#[test]
fn an_update_that_leaves_an_aur_package_behind_updates_and_then_builds_it() {
    let machine = jxl();
    let store = machine.store(vec![dlib("20.1-1"), howdy()]);
    let plan = store.plan(&[update_all(SourceKind::Pacman)]).unwrap();
    let mut expected = vec![UPDATE, MAKE];
    expected.extend(DLIB_STEPS);
    assert_eq!(commands(&machine, &plan), expected);
    assert_eq!(
        plan.rebuilds,
        [Rebuild {
            name: "python-dlib".into(),
            needs: vec!["libjxl.so=0.12-64".into()],
            used_by: vec!["howdy".into()],
        }]
    );
    assert!(rebuild_notice(&plan).unwrap().contains("python-dlib"));

    // Every root step is one the helper runs.
    let mut root = plan.clone();
    root.steps.retain(|s| s.needs_root);
    allow::validate_with(&root, &allow::Allowed::for_home(Some(machine.root()))).unwrap();
}

#[test]
fn an_install_from_the_repositories_carries_the_rebuild_too() {
    let machine = jxl();
    let store = machine.store(vec![dlib("20.0.1-2")]);
    let plan = store
        .plan(&[Op::Install {
            package: package(SourceKind::Pacman, "steam"),
        }])
        .unwrap();
    let commands = commands(&machine, &plan);
    assert_eq!(
        commands[0],
        "pacman -Syu --noconfirm --needed --assume-installed=libjxl.so=0.12-64 steam"
    );
    // The AUR has the installed version still: it is built all the same.
    assert_eq!(commands[2..], DLIB_STEPS);
}

#[test]
fn an_aur_update_in_the_same_change_is_built_once_and_first() {
    let machine = jxl();
    let store = machine.store(vec![
        dlib("20.1-1"),
        record("howdy", "howdy", "2-1", &["python-dlib"], &[]),
    ]);
    let plan = store
        .plan(&[update_all(SourceKind::Pacman), update_all(SourceKind::Aur)])
        .unwrap();
    let commands = commands(&machine, &plan);
    assert_eq!(commands[..2], [UPDATE, MAKE]);
    assert_eq!(commands[2..6], DLIB_STEPS);
    let clones: Vec<&String> = commands.iter().filter(|c| c.contains("clone")).collect();
    assert_eq!(clones.len(), 2, "{commands:#?}");
    assert!(clones[1].contains("howdy.git"));

    // And the way in that used to be a deadlock: updating the package
    // itself starts with the system update it blocks.
    let plan = store
        .plan(&[Op::Update {
            package: package(SourceKind::Aur, "python-dlib"),
        }])
        .unwrap();
    let mut expected = vec![
        "pacman -Syu --noconfirm --needed --assume-installed=libjxl.so=0.12-64",
        MAKE,
    ];
    expected.extend(DLIB_STEPS);
    let commands = self::commands(&machine, &plan);
    assert_eq!(commands[0], expected[0]);
    let builds: Vec<&String> = commands
        .iter()
        .filter(|c| !c.starts_with("pacman -S"))
        .collect();
    assert_eq!(builds, DLIB_STEPS.iter().collect::<Vec<_>>());
}

#[test]
fn packages_left_behind_are_built_in_the_order_they_need_each_other() {
    // `a` needs `middle`, which is fine itself but needs `z`: z first.
    let mut installed = TOOLS.to_vec();
    installed.extend::<Vec<Desc>>(vec![
        ("lib", "1-1", &[("PROVIDES", &["lib.so=1-64"])]),
        ("a", "1-1", &[("DEPENDS", &["lib.so=1-64", "middle"])]),
        ("middle", "1-1", &[("DEPENDS", &["z"])]),
        ("z", "1-1", &[("DEPENDS", &["lib.so=1-64"])]),
    ]);
    let machine = Machine::new(
        "",
        &installed,
        &[("lib", "2-1", &[("PROVIDES", &["lib.so=2-64"])])],
    );
    let store = machine.store(vec![
        record("a", "a", "1-1", &["lib.so", "middle"], &[]),
        record("middle", "middle", "1-1", &["z"], &[]),
        record("z", "z", "1-1", &["lib.so"], &[]),
    ]);
    let plan = store.plan(&[update_all(SourceKind::Pacman)]).unwrap();
    let built: Vec<&str> = plan
        .steps
        .iter()
        .filter(|s| s.command.program == "makepkg")
        .map(|s| s.title.as_str())
        .collect();
    assert_eq!(built, ["Building z", "Building a"]);
}

#[test]
fn of_a_split_package_what_is_installed_is_replaced_together_and_nothing_else() {
    let mut installed = TOOLS.to_vec();
    installed.extend::<Vec<Desc>>(vec![
        ("lib", "1-1", &[("PROVIDES", &["lib.so=1-64"])]),
        (
            "app",
            "1-1",
            &[
                ("BASE", &["app"]),
                ("DEPENDS", &["lib.so=1-64", "app-data=1-1"]),
            ],
        ),
        ("app-data", "1-1", &[("BASE", &["app"])]),
    ]);
    let machine = Machine::new(
        "",
        &installed,
        &[("lib", "2-1", &[("PROVIDES", &["lib.so=2-64"])])],
    );
    let store = machine.store(vec![
        record("app", "app", "2-1", &["lib.so", "app-data=2-1"], &[]),
        record("app-data", "app", "2-1", &[], &[]),
        record("app-cuda", "app", "2-1", &["lib.so"], &[]),
    ]);
    let plan = store.plan(&[update_all(SourceKind::Pacman)]).unwrap();
    let commands = commands(&machine, &plan);
    let install: Vec<&String> = commands.iter().filter(|c| c.contains(" -U ")).collect();
    assert_eq!(install.len(), 1, "{commands:#?}");
    assert!(install[0].contains("/app-*.pkg"), "{}", install[0]);
    assert!(install[0].contains("/app-data-*.pkg"), "{}", install[0]);
    assert!(!install[0].contains("cuda"), "{}", install[0]);
    assert!(!install[0].contains("--asdeps"), "the reason is kept");
}

fn refused(store: &Store) -> String {
    let e = store.plan(&[update_all(SourceKind::Pacman)]).unwrap_err();
    assert!(e.message.ends_with("Nothing was changed."), "{}", e.message);
    e.message
}

#[test]
fn a_package_the_aur_does_not_have_is_refused_with_what_to_do() {
    let s = refused(&jxl().store(vec![]));
    assert!(
        s.contains("python-dlib needs libjxl.so=0.12-64, which the update of libjxl takes away."),
        "{s}"
    );
    assert!(s.contains("built by hand"), "{s}");
    assert!(s.contains("Remove python-dlib, update"), "{s}");
}

#[test]
fn a_recipe_that_has_not_caught_up_is_said_before_anything_runs() {
    let machine = jxl();
    let old = record(
        "python-dlib",
        "python-dlib",
        "20.0.1-2",
        &["libjxl<0.13"],
        &[],
    );
    let s = refused(&machine.store(vec![old]));
    assert!(s.contains("still asks for libjxl<0.13"), "{s}");
    assert!(s.contains("maintainer"), "{s}");
}

#[test]
fn an_aur_that_does_not_answer_stops_it_before_anything_runs() {
    let machine = jxl();
    let s = refused(&machine.store_with(|_: &str| Err(Error::new("no route to host"))));
    assert!(s.contains("python-dlib"), "{s}");
    assert!(s.contains("The AUR did not answer"), "{s}");
}

#[test]
fn a_package_tied_to_the_version_being_replaced_is_said_before_anything_runs() {
    let mut installed = TOOLS.to_vec();
    installed.extend::<Vec<Desc>>(vec![
        ("lib", "1-1", &[("PROVIDES", &["lib.so=1-64"])]),
        ("app", "1-1", &[("DEPENDS", &["lib.so=1-64"])]),
        ("plugin", "1-1", &[("DEPENDS", &["app=1"])]),
    ]);
    let machine = Machine::new(
        "",
        &installed,
        &[("lib", "2-1", &[("PROVIDES", &["lib.so=2-64"])])],
    );
    let app = |version: &str| record("app", "app", version, &["lib.so"], &[]);
    let s = refused(&machine.store(vec![app("2-1")]));
    assert!(s.contains("plugin needs app=1"), "{s}");
    assert!(
        machine
            .store(vec![app("1-2")])
            .plan(&[update_all(SourceKind::Pacman)])
            .is_ok()
    );
}

#[test]
fn a_package_held_in_pacman_conf_is_named_as_held() {
    let installed: Vec<Desc> = vec![
        ("lib", "1-1", &[("PROVIDES", &["lib.so=1-64"])]),
        ("viewer", "1-1", &[("DEPENDS", &["lib.so=1-64"])]),
    ];
    let machine = Machine::new(
        "IgnorePkg = view*",
        &installed,
        &[
            ("lib", "2-1", &[("PROVIDES", &["lib.so=2-64"])]),
            ("viewer", "2-1", &[("DEPENDS", &["lib.so=2-64"])]),
        ],
    );
    assert_eq!(machine.pacman().origin_of("viewer"), Some(Origin::Held));
    assert_eq!(machine.pacman().origin_of("not-installed"), None);
    let s = refused(&machine.store(vec![]));
    assert!(s.contains("holds viewer back"), "{s}");
}

/// After an update whose rebuild failed: the library is new, the package is
/// not, and the AUR has the version that is installed.
#[test]
fn a_package_left_broken_is_listed_under_updates_until_it_is_built() {
    let machine = Machine::new(
        "",
        &[
            ("libjxl", "0.13-1", &[("PROVIDES", &["libjxl.so=0.13-64"])]),
            (
                "python-dlib",
                "20.0.1-2",
                &[("DEPENDS", &["libjxl.so=0.12-64"])],
            ),
            ("fine", "1-1", &[("DEPENDS", &["libjxl.so=0.13-64"])]),
        ],
        &[("libjxl", "0.13-1", &[])],
    );
    let listed = |records: Vec<serde_json::Value>| {
        machine
            .aur(answering(records))
            .updates()
            .unwrap()
            .into_iter()
            .map(|u| {
                (
                    u.package.id,
                    u.from.unwrap(),
                    u.to,
                    u.summary.unwrap_or_default(),
                )
            })
            .collect::<Vec<_>>()
    };
    let fine = || record("fine", "fine", "1-1", &["libjxl.so"], &[]);
    let updates = listed(vec![dlib("20.0.1-2"), fine()]);
    assert_eq!(updates.len(), 1, "{updates:?}");
    let (name, from, to, why) = &updates[0];
    assert_eq!(
        (name.as_str(), from.as_str(), to.as_str()),
        ("python-dlib", "20.0.1-2", "20.0.1-2")
    );
    assert!(why.contains("libjxl.so=0.12-64"), "{why}");
    // A recipe that asks for the old version itself is not helped by it.
    assert!(
        listed(vec![
            record(
                "python-dlib",
                "python-dlib",
                "20.0.1-2",
                &["libjxl.so=0.12-64"],
                &[]
            ),
            fine()
        ])
        .is_empty()
    );
}

/// The plan for the databases of a real machine: `BROKEY_PACMAN_ROOT` is a
/// folder with its `sync`, `local` and `pacman.conf`. The AUR is asked.
/// Prints what breaks and the plan; changes nothing.
#[test]
#[ignore = "needs a machine's databases in BROKEY_PACMAN_ROOT and asks aur.archlinux.org"]
fn live_saved_databases() {
    let root = PathBuf::from(std::env::var_os("BROKEY_PACMAN_ROOT").expect("BROKEY_PACMAN_ROOT"));
    let tmp = tempfile::tempdir().unwrap();
    let catalogue = Arc::new(Catalogue::default());
    let pacman = Pacman::with_paths(
        pacman::Paths {
            conf: root.join("pacman.conf"),
            sync_dir: root.join("sync"),
            local_dir: root.join("local"),
            cache_dir: tmp.path().join("cache"),
            pacman: None,
        },
        catalogue.clone(),
    );
    let started = std::time::Instant::now();
    println!("{} updates", pacman.updates().unwrap().len());
    println!("loaded in {:?}", started.elapsed());
    let started = std::time::Instant::now();
    let outlook = pacman.upgrade_outlook(&[], &[]).unwrap();
    println!("worked out in {:?}", started.elapsed());
    println!("{:#?}", outlook.broken);
    println!("arriving: {:?}", outlook.arriving);
    let aur = Aur::new(
        &from_os_release("ID=arch\n"),
        Arc::new(Client::new(tmp.path().join("http"))),
        catalogue,
    )
    .with_paths(aur::Paths {
        pacman_conf: root.join("pacman.conf"),
        local_db: root.join("local"),
        sync_dir: root.join("sync"),
        cache: tmp.path().join("aur"),
        root,
    });
    let store = Store {
        system: from_os_release("ID=arch\n"),
        sources: vec![Box::new(pacman), Box::new(aur)],
    };
    match store.plan(&[update_all(SourceKind::Pacman)]) {
        Ok(plan) => {
            println!("{}", rebuild_notice(&plan).unwrap_or_default());
            for (i, s) in plan.steps.iter().enumerate() {
                println!(
                    "{}. [{}] {}: {} {}",
                    i + 1,
                    if s.needs_root { "root" } else { "user" },
                    s.title,
                    s.command.program,
                    s.command.args.join(" ")
                );
            }
        }
        Err(e) => println!("no plan: {}", e.message),
    }
}

// ---- with a real pacman ------------------------------------------------

/// What the shell says, with its exit code: the machine as pacman sees it.
fn shell(command: &str) -> (bool, String) {
    let out = std::process::Command::new("sh")
        .args(["-c", &format!("export LC_ALL=C.UTF-8; ({command}) 2>&1")])
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).trim().to_string(),
    )
}

fn sh(command: &str) -> String {
    let (ok, text) = shell(command);
    assert!(ok, "{command}: {text}");
    text
}

/// This machine, with an AUR that knows what the test tells it to.
struct Container {
    top: PathBuf,
    known: Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    _tmp: tempfile::TempDir,
    store: Store,
}

impl Container {
    fn new() -> Container {
        let top = PathBuf::from(std::env::var_os("BROKEY_E2E").expect("BROKEY_E2E"));
        let tmp = tempfile::tempdir().unwrap();
        let known = Arc::new(std::sync::Mutex::new(vec![demo_tool()]));
        let system = from_os_release("ID=arch\n");
        let catalogue = Arc::new(Catalogue::default());
        let answers = known.clone();
        let aur = Aur::new(
            &system,
            Arc::new(Client::new(tmp.path().join("http"))),
            catalogue.clone(),
        )
        .with_rpc(move |url| answering(answers.lock().unwrap().clone())(url));
        let store = Store {
            sources: vec![Box::new(Pacman::new(&system, catalogue)), Box::new(aur)],
            system,
        };
        Container {
            top,
            known,
            _tmp: tmp,
            store,
        }
    }

    fn publish(&self, version: u32) {
        sh(&format!("{}/publish.sh {version}", self.top.display()));
        println!("\n== libdemo {version} is in the repository");
    }

    fn recipe(&self, kind: &str) {
        sh(&format!("{}/recipe.sh {kind}", self.top.display()));
    }

    /// `name` built against the library installed now, and installed.
    fn build_by_hand(&self, name: &str) {
        sh(&format!(
            "d=$(mktemp -d) && cd $d && cp {}/aur/{name}.git/PKGBUILD . && makepkg -f --noconfirm \
             && sudo pacman -U --noconfirm {name}-1-1-*.pkg.tar.zst",
            self.top.display()
        ));
    }

    /// Run a plan as the application does, the real helper through sudo in
    /// place of pkexec, and print its log.
    fn run(&self, plan: &Plan) -> (bool, String) {
        let uid = sh("id -u");
        let runner = brokey_core::transaction::Runner::new()
            .with_helper(Some(self.top.join("brokey-helper")))
            .with_wrapper(vec![
                "sudo".into(),
                "env".into(),
                format!("PKEXEC_UID={uid}"),
            ]);
        let mut sink = |event: brokey_core::Event| match event {
            brokey_core::Event::StepStarted { step, title, .. } => {
                println!("   step {}: {title}", step + 1)
            }
            brokey_core::Event::Log { line, .. }
                if line.starts_with("::") || line.contains("rror") =>
            {
                println!("      {line}")
            }
            _ => {}
        };
        let outcome = runner.execute(plan, &mut sink);
        println!("   {}: {}", outcome.ok, outcome.message);
        (outcome.ok, outcome.message)
    }
}

fn demo_plain() -> serde_json::Value {
    record(
        "demo-plain",
        "demo-plain",
        "1-1",
        &["libdemo"],
        &["libdemo"],
    )
}

fn demo_tool() -> serde_json::Value {
    record(
        "demo-tool",
        "demo-tool",
        "1-1",
        &["libdemo.so"],
        &["libdemo"],
    )
}

fn installed() -> String {
    sh("pacman -Q")
}

fn needs() -> String {
    sh("pacman -Qi demo-tool | sed -n 's/^Depends On *: //p'")
}

#[test]
#[ignore = "changes the machine: run by packaging/linux/test-arch-rebuild.sh in a throwaway container"]
fn live_container_an_aur_package_no_longer_blocks_an_update() {
    let c = Container::new();
    let update = [update_all(SourceKind::Pacman)];
    c.build_by_hand("demo-tool");
    assert_eq!(needs(), "libdemo.so=1-64");

    // pacman alone.
    c.publish(2);
    let before = installed();
    let (ok, said) = shell("sudo pacman -Syu --noconfirm");
    println!("== pacman -Syu alone: {ok}\n{said}");
    assert!(!ok);
    assert!(said.contains("breaks dependency 'libdemo.so=1-64' required by demo-tool"));
    assert_eq!(installed(), before);

    // Brokey.
    let plan = c.store.plan(&update).unwrap();
    println!("== {}", rebuild_notice(&plan).unwrap());
    for s in &plan.steps {
        println!("   {} {}", s.command.program, s.command.args.join(" "));
    }
    assert!(c.run(&plan).0);
    assert_eq!(needs(), "libdemo.so=2-64");
    assert_eq!(sh("demo-tool"), "2");
    assert_eq!(sh("pacman -Q libdemo"), "libdemo 2-1");
    assert!(
        !shell("pacman -Q demo-tool-extra").0,
        "only what was installed"
    );
    println!("== pacman -Dk: {}", sh("pacman -Dk"));

    // The lists change between the plan and the run: pacman stops, the
    // message says to start again, and that works.
    let stale = c.store.plan(&[Op::Update {
        package: package(SourceKind::Pacman, "libdemo"),
    }]);
    let stale = stale.unwrap();
    assert!(stale.rebuilds.is_empty());
    c.publish(3);
    let before = installed();
    let (ok, message) = c.run(&stale);
    assert!(!ok);
    assert!(
        message.contains("demo-tool needs libdemo.so=2-64"),
        "{message}"
    );
    assert!(message.contains("Start it again"), "{message}");
    assert_eq!(installed(), before);
    let again = c.store.plan(&update).unwrap();
    assert_eq!(again.rebuilds.len(), 1);

    // A recipe that does not build: the update stays in, the message says
    // what is left, and Updates has it until it is mended.
    c.recipe("bad");
    let (ok, message) = c.run(&again);
    assert!(!ok);
    assert!(
        message.contains("The system itself is updated."),
        "{message}"
    );
    assert!(
        message.contains("demo-tool was not built again"),
        "{message}"
    );
    assert_eq!(sh("pacman -Q libdemo"), "libdemo 3-1");
    assert!(!shell("demo-tool").0);
    let aur = c.store.source(SourceKind::Aur).unwrap();
    let listed = aur.updates().unwrap();
    assert_eq!(listed.len(), 1);
    println!("== Updates: {}", listed[0].summary.as_deref().unwrap());
    c.recipe("good");
    let retry = c
        .store
        .plan(&[Op::Update {
            package: listed[0].package.clone(),
        }])
        .unwrap();
    assert!(c.run(&retry).0);
    assert_eq!(sh("demo-tool"), "3");
    assert!(aur.updates().unwrap().is_empty());

    // Not on the AUR: no plan, and nothing changes.
    c.publish(4);
    c.known.lock().unwrap().clear();
    sh("sudo pacman -Sy");
    let before = installed();
    let e = c.store.plan(&update).unwrap_err();
    println!("== refused: {}", e.message);
    assert!(
        e.message.contains("demo-tool needs libdemo.so=3-64"),
        "{}",
        e.message
    );
    assert!(
        e.message.contains("Remove demo-tool, update"),
        "{}",
        e.message
    );
    assert_eq!(installed(), before);
}

/// Runs after the one above, which leaves demo-tool in the way.
#[test]
#[ignore = "changes the machine: run by packaging/linux/test-arch-rebuild.sh in a throwaway container"]
fn live_container_then_a_library_pacman_does_not_know_about() {
    let c = Container::new();
    sh("sudo pacman -Rns --noconfirm demo-tool && sudo pacman -Syu --noconfirm libdemo");
    let now: u32 = sh("ls /usr/lib/libdemo.so.*")
        .rsplit_once('.')
        .unwrap()
        .1
        .parse()
        .unwrap();
    *c.known.lock().unwrap() = vec![demo_plain()];
    c.build_by_hand("demo-plain");
    assert_eq!(sh("demo-plain"), now.to_string());
    // Built and moved on in the same second is not what happens.
    std::thread::sleep(std::time::Duration::from_secs(2));

    c.publish(now + 1);
    let plan = c.store.plan(&[update_all(SourceKind::Pacman)]).unwrap();
    assert!(plan.rebuilds.is_empty(), "nothing to foresee it by");
    let (ok, message) = c.run(&plan);
    assert!(ok);
    let gone = format!("demo-plain was built against libdemo.so.{now}, which is no longer");
    assert!(message.contains(&gone), "{message}");
    assert!(!shell("demo-plain").0);

    let aur = c.store.source(SourceKind::Aur).unwrap();
    let listed = aur.updates().unwrap();
    assert_eq!(listed.len(), 1);
    println!("== Updates: {}", listed[0].summary.as_deref().unwrap());
    let retry = [Op::Update {
        package: listed[0].package.clone(),
    }];
    let (ok, message) = c.run(&c.store.plan(&retry).unwrap());
    assert!(ok);
    assert!(!message.contains("built against"), "{message}");
    assert_eq!(sh("demo-plain"), (now + 1).to_string());
    assert!(aur.updates().unwrap().is_empty());
}
