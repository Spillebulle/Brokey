use super::*;

/// A package written the way the tests read best:
/// `pkg("bar 1-1").needs(&["libfoo.so=1-64"])`.
#[derive(Clone, Default)]
struct P {
    name: String,
    version: String,
    base: Option<String>,
    depends: Vec<String>,
    provides: Vec<String>,
    replaces: Vec<String>,
}

fn pkg(name_version: &str) -> P {
    let (name, version) = name_version.split_once(' ').expect("name and version");
    P {
        name: name.into(),
        version: version.into(),
        ..P::default()
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

impl P {
    fn needs(mut self, deps: &[&str]) -> P {
        self.depends = strings(deps);
        self
    }
    fn gives(mut self, provides: &[&str]) -> P {
        self.provides = strings(provides);
        self
    }
    fn replaces(mut self, names: &[&str]) -> P {
        self.replaces = strings(names);
        self
    }
    fn base(mut self, base: &str) -> P {
        self.base = Some(base.into());
        self
    }
    fn view(&self) -> Pkg<'_> {
        Pkg {
            name: &self.name,
            version: &self.version,
            base: self.base.as_deref(),
            depends: &self.depends,
            provides: &self.provides,
            replaces: &self.replaces,
            groups: &[],
        }
    }
}

struct World {
    installed: Vec<P>,
    repos: Vec<(&'static str, Vec<P>)>,
    ignored: Vec<&'static str>,
}

fn world(installed: Vec<P>, core: Vec<P>) -> World {
    World {
        installed,
        repos: vec![("core", core)],
        ignored: Vec::new(),
    }
}

impl World {
    fn outlook(&self, targets: &[&str], removed: &[&str]) -> Outlook {
        let ignored = |p: &Pkg| self.ignored.contains(&p.name);
        let machine = Machine {
            installed: self.installed.iter().map(P::view).collect(),
            repos: self
                .repos
                .iter()
                .map(|(name, packages)| Repo::new(name, packages.iter().map(P::view)))
                .collect(),
            ignored: &ignored,
        };
        machine.outlook(&strings(targets), &strings(removed))
    }
    fn broken(&self) -> Vec<(String, Vec<String>)> {
        broken(&self.outlook(&[], &[]))
    }
}

fn broken(outlook: &Outlook) -> Vec<(String, Vec<String>)> {
    outlook
        .broken
        .iter()
        .map(|b| {
            (
                b.name.clone(),
                b.needs.iter().map(|n| n.dep.clone()).collect(),
            )
        })
        .collect()
}

fn one(name: &str, deps: &[&str]) -> Vec<(String, Vec<String>)> {
    vec![(name.to_string(), strings(deps))]
}

/// The failure of 31 December 2026, in small: a library moves on, its
/// repository users move with it and the package from the AUR does not.
fn jxl() -> World {
    world(
        vec![
            pkg("libjxl 0.12.0-1").gives(&["libjxl.so=0.12-64", "libjxl_threads.so=0.12-64"]),
            pkg("viewer 1-1").needs(&["libjxl.so=0.12-64"]),
            pkg("python-dlib 20.0.1-2")
                .needs(&["libjxl.so=0.12-64", "libjxl_threads.so=0.12-64", "python"])
                .base("python-dlib"),
            pkg("face 1-1").needs(&["python-dlib"]),
            pkg("howdy 1-1").needs(&["face", "python"]),
            pkg("python 3.14-1"),
        ],
        vec![
            pkg("libjxl 0.13.0-1").gives(&["libjxl.so=0.13-64", "libjxl_threads.so=0.13-64"]),
            pkg("viewer 1-2").needs(&["libjxl.so=0.13-64"]),
            pkg("python 3.14-1"),
        ],
    )
}

#[test]
fn a_library_that_moves_on_breaks_only_what_was_left_behind() {
    let outlook = jxl().outlook(&[], &[]);
    assert_eq!(
        broken(&outlook),
        one(
            "python-dlib",
            &["libjxl.so=0.12-64", "libjxl_threads.so=0.12-64"]
        )
    );
    let dlib = &outlook.broken[0];
    assert_eq!(dlib.origin, Origin::Foreign);
    assert_eq!(dlib.version, "20.0.1-2");
    assert!(dlib.needs.iter().all(|n| n.cause == "libjxl"));
    assert_eq!(dlib.used_by, ["face", "howdy"], "also through another one");
    assert_eq!(
        outlook.assumptions(),
        ["libjxl.so=0.12-64", "libjxl_threads.so=0.12-64"]
    );
}

#[test]
fn an_update_that_breaks_nothing_says_nothing() {
    let mut w = jxl();
    w.installed.retain(|p| p.name != "python-dlib");
    assert!(w.broken().is_empty());
    assert!(world(vec![], vec![]).broken().is_empty());
}

#[test]
fn a_dependency_that_is_already_broken_is_not_this_update_s_doing() {
    // pacman ignores it too, so it must not stop the update.
    let w = world(
        vec![pkg("a 1-1").needs(&["libgone.so=1-64"]), pkg("b 1-1")],
        vec![pkg("b 2-1")],
    );
    assert!(w.broken().is_empty());
}

#[test]
fn a_second_package_that_still_provides_it_keeps_it_whole() {
    let mut w = jxl();
    w.installed
        .push(pkg("libjxl0.12 0.12-1").gives(&["libjxl.so=0.12-64", "libjxl_threads.so=0.12-64"]));
    assert!(w.broken().is_empty());
}

#[test]
fn versions_compare_as_pacman_compares_them() {
    let after = |dep: &str| {
        !world(
            vec![pkg("lib 1:1.5-1"), pkg("app 1-1").needs(&[dep])],
            vec![pkg("lib 1:2.0-1")],
        )
        .broken()
        .is_empty()
    };
    assert!(!after("lib"));
    assert!(!after("lib>=1.0"));
    assert!(!after("lib>1:1"));
    assert!(after("lib<1:2"));
    assert!(after("lib<=1:1.9"));
    assert!(after("lib=1:1.5"));
    assert!(after("lib=1:1.5-1"));
    assert!(!after("lib=3"), "was never satisfied");
}

#[test]
fn an_assumption_is_a_name_and_a_version_whatever_the_dependency_says() {
    let assumed = |dep: &str, lib: P, new: P| {
        world(vec![lib, pkg("app 1-1").needs(&[dep])], vec![new])
            .outlook(&[], &[])
            .assumptions()
    };
    assert_eq!(
        assumed("lib<2", pkg("lib 1.5-1"), pkg("lib 2-1")),
        ["lib=1.5-1"]
    );
    assert_eq!(
        assumed(
            "thing<2",
            pkg("lib 9-1").gives(&["thing=1.5"]),
            pkg("lib 10-1").gives(&["thing=2"])
        ),
        ["thing=1.5"]
    );
    // An unversioned provision that goes away: any version stands for it.
    assert_eq!(
        assumed("thing", pkg("lib 9-1").gives(&["thing"]), pkg("lib 10-1")),
        ["thing=9-1"]
    );
    assert_eq!(
        assumed(
            "lib:libx.so.1",
            pkg("x 1-1").gives(&["lib:libx.so.1"]),
            pkg("x 2-1").gives(&["lib:libx.so.2"])
        ),
        ["lib:libx.so.1=1-1"]
    );
}

#[test]
fn a_replacement_takes_the_old_name_away_unless_it_provides_it() {
    let w = |new: P| {
        world(
            vec![pkg("old 1-1"), pkg("app 1-1").needs(&["old"])],
            vec![new],
        )
        .outlook(&[], &[])
    };
    let gone = w(pkg("new 1-1").replaces(&["old"]));
    assert_eq!(broken(&gone), one("app", &["old"]));
    assert_eq!(gone.broken[0].needs[0].cause, "old");
    assert!(
        w(pkg("new 1-1").replaces(&["old"]).gives(&["old"]))
            .broken
            .is_empty()
    );
    // `old<1` does not match the installed 1-1, so nothing is replaced.
    assert!(w(pkg("new 1-1").replaces(&["old<1"])).broken.is_empty());
}

#[test]
fn a_replacer_in_an_earlier_repository_wins_and_a_literal_there_stops_the_search() {
    let mut w = world(
        vec![pkg("old 1-1"), pkg("app 1-1").needs(&["old"])],
        vec![pkg("old 1-1")],
    );
    w.repos
        .push(("extra", vec![pkg("new 1-1").replaces(&["old"])]));
    assert!(w.broken().is_empty(), "core has old itself and comes first");
    w.repos.reverse();
    assert_eq!(w.broken(), one("app", &["old"]));
}

#[test]
fn the_first_repository_that_has_a_name_decides_its_version() {
    let mut w = jxl();
    // The same library, already at the installed version, in a repository
    // that comes first: pacman does not look further.
    w.repos.insert(
        0,
        (
            "mine",
            vec![pkg("libjxl 0.12.0-1").gives(&["libjxl.so=0.12-64", "libjxl_threads.so=0.12-64"])],
        ),
    );
    // The new viewer needs the new library, so pacman fetches that from the
    // second repository after all.
    assert_eq!(w.broken()[0].0, "python-dlib");
    w.repos[1].1.retain(|p| p.name != "viewer");
    assert!(w.broken().is_empty());
}

#[test]
fn what_pacman_conf_holds_back_stays_and_is_named_as_held() {
    let mut w = jxl();
    w.ignored = vec!["libjxl"];
    assert!(w.broken().is_empty(), "the library itself is held back");

    let mut w = jxl();
    w.ignored = vec!["viewer"];
    let outlook = w.outlook(&[], &[]);
    let viewer = outlook.broken.iter().find(|b| b.name == "viewer").unwrap();
    assert_eq!(viewer.origin, Origin::Held);
}

#[test]
fn a_repository_package_that_was_not_rebuilt_is_the_repository_s() {
    let mut w = jxl();
    w.repos[0].1.retain(|p| p.name != "viewer");
    w.repos.push((
        "extra",
        vec![pkg("viewer 1-1").needs(&["libjxl.so=0.12-64"])],
    ));
    let outlook = w.outlook(&[], &[]);
    let viewer = outlook.broken.iter().find(|b| b.name == "viewer").unwrap();
    assert_eq!(
        viewer.origin,
        Origin::Repository {
            repo: "extra".into()
        }
    );
    // Installed newer than any repository has it: not the repository's.
    w.installed
        .iter_mut()
        .find(|p| p.name == "viewer")
        .unwrap()
        .version = "5-1".into();
    let outlook = w.outlook(&[], &[]);
    let viewer = outlook.broken.iter().find(|b| b.name == "viewer").unwrap();
    assert_eq!(viewer.origin, Origin::Newer);
}

#[test]
fn a_package_the_update_pulls_in_counts() {
    // The new libfoo needs a compatibility package that still has the old
    // soname, so pacman installs it and nothing breaks.
    let w = world(
        vec![
            pkg("libfoo 1-1").gives(&["libfoo.so=1-64"]),
            pkg("app 1-1").needs(&["libfoo.so=1-64"]),
        ],
        vec![
            pkg("libfoo 2-1")
                .gives(&["libfoo.so=2-64"])
                .needs(&["libfoo-compat"]),
            pkg("libfoo-compat 1-1").gives(&["libfoo.so=1-64"]),
        ],
    );
    assert!(w.broken().is_empty());
}

#[test]
fn a_package_asked_for_by_name_comes_along() {
    // An install can break something the update alone would not.
    let w = world(
        vec![
            pkg("java 17-1").gives(&["runtime=17"]),
            pkg("app 1-1").needs(&["runtime=17"]),
        ],
        vec![
            pkg("java 17-1").gives(&["runtime=17"]),
            pkg("new-java 21-1"),
        ],
    );
    assert!(w.broken().is_empty());
    assert!(w.outlook(&["new-java"], &[]).broken.is_empty());
    let mut held = jxl();
    held.ignored = vec!["libjxl"];
    assert_eq!(
        broken(&held.outlook(&["libjxl"], &[]))[0].0,
        "python-dlib",
        "asked for by name, a held package is updated"
    );
}

#[test]
fn a_package_removed_earlier_in_the_plan_is_not_in_the_way() {
    let w = jxl();
    assert!(w.outlook(&[], &["python-dlib"]).broken.is_empty());
}

#[test]
fn an_assumption_that_would_let_an_arriving_package_in_without_its_need_is_caught() {
    let mut w = jxl();
    assert_eq!(w.outlook(&[], &[]).masked(), None);
    // A new package that needs the old soname as well, which nothing has.
    w.repos[0]
        .1
        .push(pkg("viewer 1-3").needs(&["libjxl.so=0.13-64", "tool"]));
    w.repos[0].1.retain(|p| p.version != "1-2");
    w.repos[0]
        .1
        .push(pkg("tool 1-1").needs(&["libjxl.so=0.12-64"]));
    assert_eq!(
        w.outlook(&[], &[]).masked(),
        Some(("tool".to_string(), "libjxl.so=0.12-64".to_string()))
    );
}

#[test]
fn a_recipe_that_asks_for_the_old_version_is_out_of_reach() {
    let outlook = jxl().outlook(&[], &[]);
    let none = Supply::default();
    let first = |deps: &[&str]| outlook.out_of_reach(&strings(deps), &none);
    assert_eq!(first(&["libjxl.so", "python", "cuda"]), None);
    assert_eq!(first(&["libjxl.so=0.13-64", "libjxl>=0.13"]), None);
    assert_eq!(first(&["libjxl<0.13"]).as_deref(), Some("libjxl<0.13"));
    assert_eq!(
        first(&["libjxl.so=0.12-64"]).as_deref(),
        Some("libjxl.so=0.12-64")
    );
    // Something built in the same change provides that name.
    let mut built = Supply::default();
    built.add("libjxl", None);
    assert_eq!(
        outlook.out_of_reach(&strings(&["libjxl<0.13"]), &built),
        None
    );
}

#[test]
fn a_package_tied_to_the_exact_version_of_a_rebuilt_one_is_named() {
    let app = pkg("app 1-1").base("app");
    let data = pkg("app-data 1-1").base("app").needs(&["app=1-1"]);
    let plugin = pkg("plugin 1-1").needs(&["app=1"]);
    let loose = pkg("loose 1-1").needs(&["app>=1"]);
    let installed: Vec<Pkg> = [&app, &data, &plugin, &loose].map(P::view).to_vec();
    let rebuilt = |version: &str| {
        vec![
            ("app".to_string(), "app".to_string(), version.to_string()),
            (
                "app-data".to_string(),
                "app".to_string(),
                version.to_string(),
            ),
        ]
    };
    assert_eq!(tied(&installed, &rebuilt("1-1")), None);
    assert_eq!(
        tied(&installed, &rebuilt("2-1")),
        Some(("plugin".to_string(), "app=1".to_string())),
        "app-data comes from the same base and is installed with it"
    );
}

#[test]
fn a_package_whose_libraries_moved_on_is_known_afterwards() {
    let mut have = Supply::default();
    have.add("libjxl.so", Some("0.13-64"));
    have.add("python", Some("3.14-1"));
    let moved = |p: P| moved_on(&p.view(), &have);
    assert_eq!(
        moved(pkg("a 1-1").needs(&["libjxl.so=0.12-64", "python"])),
        ["libjxl.so=0.12-64"]
    );
    assert!(moved(pkg("a 1-1").needs(&["libjxl.so=0.13-64"])).is_empty());
    assert!(
        moved(pkg("a 1-1").needs(&["never-installed"])).is_empty(),
        "missing altogether is not something a rebuild mends"
    );
    assert_eq!(
        moved(pkg("a 1-1").needs(&["lib:libx.so.1"])),
        ["lib:libx.so.1"],
        "the newer way to write a soname carries the version in the name"
    );
}

#[test]
fn dependencies_read_as_libalpm_reads_them() {
    let name = |s: &'static str| Dep::parse(s).name;
    assert_eq!(name("libalpm.so>=14"), "libalpm.so");
    assert_eq!(name("foo=1.0"), "foo");
    assert_eq!(name("foo<=1.0"), "foo");
    assert_eq!(name("gtk3"), "gtk3");
    assert_eq!(name("gtk3: for the window"), "gtk3");
    assert_eq!(name("lib:libfoo.so.1"), "lib:libfoo.so.1");
}

fn lack(package: &str, libraries: &[&str]) -> Lacking {
    Lacking {
        package: package.into(),
        libraries: libraries.iter().map(|l| l.to_string()).collect(),
    }
}

#[test]
fn packages_without_their_library_are_named_with_the_way_out() {
    assert_eq!(lacking_sentence(&[]), None);
    assert_eq!(
        lacking_sentence(&[lack("ir-emitter", &["libcv.so.500"])]).unwrap(),
        "ir-emitter was built against libcv.so.500, which is no longer on this system, and may \
         not start until it is built again. If the AUR has it, it is listed under Updates, where \
         Update builds it again."
    );
    let many = lacking_sentence(&[
        lack("a", &["l1.so.1", "l2.so.1"]),
        lack("b", &["l1.so.1", "l3.so.1", "l4.so.1"]),
    ])
    .unwrap();
    assert_eq!(
        many,
        "a and b were built against l1.so.1, l2.so.1, l3.so.1 and 1 more, which are no longer on \
         this system, and may not start until they are built again. If the AUR has them, they are \
         listed under Updates, where Update builds them again."
    );
}
