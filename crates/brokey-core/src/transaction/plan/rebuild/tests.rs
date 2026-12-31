use super::*;
use crate::upgrade::Need;
use crate::{Op, Query, Rebuilding, Source};

/// A pacman whose update breaks what the test says, and an AUR that
/// rebuilds whatever it is asked to with one step per package.
struct Fake {
    kind: SourceKind,
    outlook: Outlook,
}

impl Source for Fake {
    fn kind(&self) -> SourceKind {
        self.kind
    }
    fn status(&self) -> SourceStatus {
        unreachable!("the planner does not ask")
    }
    fn search(&self, _: &Query) -> Result<Vec<Package>> {
        Ok(Vec::new())
    }
    fn installed(&self) -> Result<Vec<Package>> {
        Ok(Vec::new())
    }
    fn updates(&self) -> Result<Vec<Update>> {
        Ok(Vec::new())
    }
    fn details(&self, id: &str) -> Result<Package> {
        Err(Error::new(id))
    }
    fn plan(&self, _: &Op) -> Result<Vec<Step>> {
        Ok(Vec::new())
    }
    fn upgrade_outlook(&self, targets: &[String], removed: &[String]) -> Option<Outlook> {
        let mut outlook = self.outlook.clone();
        outlook.broken.retain(|b| !removed.contains(&b.name));
        if targets.iter().any(|t| t == "harmless") {
            outlook.broken.clear();
        }
        (self.kind == SourceKind::Pacman).then_some(outlook)
    }
    fn rebuild(&self, outlook: &Outlook, rest: Vec<Step>) -> Result<Rebuilding> {
        let mut steps: Vec<Step> = outlook
            .broken
            .iter()
            .flat_map(|b| [step("makepkg", &[&b.name], false), install(&b.name)])
            .collect();
        steps.extend(rest);
        Ok(Rebuilding {
            tools: vec!["git".into()],
            steps,
        })
    }
}

fn step(program: &str, args: &[&str], root: bool) -> Step {
    Step {
        source: SourceKind::Pacman,
        title: args.join(" "),
        command: Command {
            program: program.into(),
            args: args.iter().map(|a| a.to_string()).collect(),
            env: Vec::new(),
            cwd: None,
        },
        needs_root: root,
        weight: 1,
    }
}

fn pacman(args: &[&str]) -> Step {
    step("pacman", args, true)
}

fn install(name: &str) -> Step {
    pacman(&["-U", "--noconfirm", &format!("/c/{name}-*.pkg.tar*")])
}

fn broken(name: &str, origin: Origin, used_by: &[&str]) -> Broken {
    Broken {
        name: name.into(),
        version: "1-1".into(),
        needs: vec![Need {
            dep: "libfoo.so=1-64".into(),
            cause: "libfoo".into(),
            assume: "libfoo.so=1-64".into(),
        }],
        origin,
        used_by: used_by.iter().map(|u| u.to_string()).collect(),
    }
}

fn store(broken: Vec<Broken>, kinds: &[SourceKind]) -> Store {
    let outlook = Outlook {
        broken,
        ..Outlook::default()
    };
    Store {
        system: crate::system::from_os_release("ID=arch\n"),
        sources: kinds
            .iter()
            .map(|kind| {
                Box::new(Fake {
                    kind: *kind,
                    outlook: outlook.clone(),
                }) as Box<dyn Source>
            })
            .collect(),
    }
}

const BOTH: [SourceKind; 2] = [SourceKind::Pacman, SourceKind::Aur];

fn commands(steps: &[Step]) -> Vec<String> {
    steps
        .iter()
        .map(|s| format!("{} {}", s.command.program, s.command.args.join(" ")))
        .collect()
}

#[test]
fn the_update_takes_the_lost_dependency_for_granted_and_the_rebuild_follows_at_once() {
    let store = store(vec![broken("bar", Origin::Foreign, &["app"])], &BOTH);
    let steps = vec![
        step("curl", &["x"], false),
        pacman(&["-Syu", "--noconfirm", "--needed", "steam"]),
        step("true", &["after"], false),
    ];
    let (steps, rebuilds) = mend(&store, steps).unwrap();
    assert_eq!(
        commands(&steps),
        [
            "curl x",
            "pacman -Syu --noconfirm --needed --assume-installed=libfoo.so=1-64 steam git",
            "makepkg bar",
            "pacman -U --noconfirm /c/bar-*.pkg.tar*",
            "true after",
        ]
    );
    assert_eq!(
        rebuilds,
        [Rebuild {
            name: "bar".into(),
            needs: vec!["libfoo.so=1-64".into()],
            used_by: vec!["app".into()],
        }]
    );
    let (steps, _) = mend(&store, vec![pacman(&["-Syu", "--noconfirm"])]).unwrap();
    assert_eq!(
        commands(&steps)[0],
        "pacman -Syu --noconfirm --needed --assume-installed=libfoo.so=1-64 git"
    );
}

#[test]
fn a_plan_without_a_system_update_or_with_a_harmless_one_is_left_alone() {
    let store = store(vec![broken("bar", Origin::Foreign, &[])], &BOTH);
    for steps in [
        vec![pacman(&["-Rs", "--noconfirm", "x"])],
        vec![pacman(&["-S", "--noconfirm", "x"])],
        vec![pacman(&["-Syu", "--noconfirm", "--needed", "harmless"])],
        vec![step("flatpak", &["-Syu"], false)],
        vec![],
    ] {
        assert_eq!(mend(&store, steps.clone()).unwrap(), (steps, Vec::new()));
    }
}

#[test]
fn a_package_the_plan_removes_first_is_not_rebuilt() {
    let store = store(vec![broken("bar", Origin::Foreign, &[])], &BOTH);
    let steps = vec![
        pacman(&["-Rs", "--noconfirm", "bar"]),
        pacman(&["-Syu", "--noconfirm"]),
    ];
    assert_eq!(mend(&store, steps.clone()).unwrap(), (steps, Vec::new()));
}

#[test]
fn what_brokey_cannot_rebuild_is_refused_with_the_package_and_what_to_do() {
    let said = |origin: Origin| {
        let store = store(vec![broken("bar", origin, &[])], &BOTH);
        let e = mend(&store, vec![pacman(&["-Syu", "--noconfirm"])]).unwrap_err();
        assert!(
            e.message
                .contains("bar needs libfoo.so=1-64, which the update of libfoo takes away."),
            "{}",
            e.message
        );
        assert!(e.message.ends_with("Nothing was changed."), "{}", e.message);
        assert!(!e.message.contains('\u{2014}'));
        e.message
    };
    let s = said(Origin::Repository {
        repo: "extra".into(),
    });
    assert!(s.contains("the extra repository"), "{s}");
    assert!(s.contains("try again later"), "{s}");
    let s = said(Origin::Held);
    assert!(s.contains("IgnorePkg"), "{s}");
    assert!(s.contains("hold libfoo back as well"), "{s}");
    let s = said(Origin::Newer);
    assert!(s.contains("Remove bar, update"), "{s}");
}

#[test]
fn without_an_aur_source_a_foreign_package_cannot_be_rebuilt() {
    let store = store(
        vec![broken("bar", Origin::Foreign, &[])],
        &[SourceKind::Pacman],
    );
    let e = mend(&store, vec![pacman(&["-Syu", "--noconfirm"])]).unwrap_err();
    assert!(e.message.contains("Remove bar, update"), "{}", e.message);
}

#[test]
fn a_dependency_an_arriving_package_needs_too_is_never_taken_for_granted() {
    let mut store = store(Vec::new(), &[SourceKind::Aur]);
    store.sources.push(Box::new(Fake {
        kind: SourceKind::Pacman,
        outlook: Outlook {
            broken: vec![broken("bar", Origin::Foreign, &[])],
            arriving: vec![("tool".into(), "libfoo.so=1-64".into())],
            ..Outlook::default()
        },
    }));
    let e = mend(&store, vec![pacman(&["-Syu", "--noconfirm"])]).unwrap_err();
    assert!(
        e.message
            .contains("tool, which comes with the update, needs libfoo.so=1-64 as well"),
        "{}",
        e.message
    );
}

fn plan(rebuilds: Vec<Rebuild>) -> Plan {
    let mut steps = vec![pacman(&["-Syu", "--noconfirm"])];
    for r in &rebuilds {
        steps.push(step("makepkg", &[&r.name], false));
        steps.push(install(&r.name));
    }
    Plan {
        id: "p".into(),
        ops: Vec::new(),
        steps,
        rebuilds,
    }
}

fn rebuild(name: &str, used_by: &[&str]) -> Rebuild {
    Rebuild {
        name: name.into(),
        needs: vec!["libfoo.so=1-64".into()],
        used_by: used_by.iter().map(|u| u.to_string()).collect(),
    }
}

#[test]
fn the_confirm_step_says_what_is_rebuilt_and_what_does_not_work_meanwhile() {
    assert_eq!(rebuild_notice(&plan(Vec::new())), None);
    assert_eq!(
        rebuild_notice(&plan(vec![rebuild("bar", &["app"])])).unwrap(),
        "bar was built from the AUR and needs libraries this update replaces (libfoo.so=1-64). The system is updated first, then it is built again from the AUR and installed, which can take several minutes for a large package. Until then it does not work, and neither does app, which uses it."
    );
    assert_eq!(
        rebuild_notice(&plan(vec![
            rebuild("bar", &["foo", "a", "b", "c", "d", "e"]),
            rebuild("foo", &[]),
        ]))
        .unwrap(),
        "bar and foo were built from the AUR and need libraries this update replaces (libfoo.so=1-64). The system is updated first, then they are built again from the AUR and installed, which can take several minutes for a large package. Until then they do not work, and neither do a, b, c, d and 1 more, which use them."
    );
}

#[test]
fn a_change_that_stops_half_way_says_only_what_is_really_left() {
    let p = plan(vec![rebuild("bar", &["app"]), rebuild("foo", &[])]);
    let after = |done: [bool; 5]| left_behind(&p, &done);
    assert_eq!(after([false; 5]), None, "the update never went in");
    assert_eq!(
        after([true, true, true, false, false]).unwrap(),
        "The system itself is updated. foo was not built again, and does not work until it is. It is listed under Updates, where Update tries the build again."
    );
    let both = after([true, true, false, false, false]).unwrap();
    assert!(both.contains("bar and foo were not built again"), "{both}");
    assert!(both.contains("neither does app, which uses them"), "{both}");
    assert_eq!(after([true; 5]), None, "everything is built");
}
