//! A made-up machine: packages in a local database, and their files under a
//! root, with ELF programs written here byte by byte.

use super::*;
use crate::Source;
use crate::sources::linux::{aur, pacman};
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

/// A 64-bit little-endian ELF file that needs `libraries`: a header, one
/// segment that maps the file, and a dynamic section with its strings.
fn elf(libraries: &[&str]) -> Vec<u8> {
    const BASE: u64 = 0x40_0000;
    let mut strings = vec![0u8];
    let mut entries: Vec<(u64, u64)> = Vec::new();
    for library in libraries {
        entries.push((1, strings.len() as u64));
        strings.extend(library.as_bytes());
        strings.push(0);
    }
    let dynamic_at = 64 + 2 * 56u64;
    let dynamic_len = (entries.len() as u64 + 3) * 16;
    let strings_at = dynamic_at + dynamic_len;
    entries.push((5, BASE + strings_at));
    entries.push((10, strings.len() as u64));
    entries.push((0, 0));
    let total = strings_at + strings.len() as u64;

    let mut out = vec![0x7f, b'E', b'L', b'F', 2, 1, 1];
    out.resize(16, 0);
    out.extend(3u16.to_le_bytes());
    out.extend(62u16.to_le_bytes());
    out.extend(1u32.to_le_bytes());
    out.extend(0u64.to_le_bytes());
    out.extend(64u64.to_le_bytes());
    out.extend(0u64.to_le_bytes());
    out.extend(0u32.to_le_bytes());
    for half in [64u16, 56, 2, 0, 0, 0] {
        out.extend(half.to_le_bytes());
    }
    for (kind, at, len) in [(1u32, 0u64, total), (2, dynamic_at, dynamic_len)] {
        out.extend(kind.to_le_bytes());
        out.extend(4u32.to_le_bytes());
        for value in [at, BASE + at, BASE + at, len, len, 8] {
            out.extend(value.to_le_bytes());
        }
    }
    for (tag, value) in entries {
        out.extend(tag.to_le_bytes());
        out.extend(value.to_le_bytes());
    }
    out.extend(strings);
    out
}

struct Machine {
    dir: tempfile::TempDir,
}

impl Machine {
    fn new() -> Machine {
        Machine {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn local(&self) -> std::path::PathBuf {
        self.root().join("var/lib/pacman/local")
    }

    /// A package built at `built` and installed at `installed`, with files.
    fn package(&self, name: &str, built: i64, installed: i64, files: &[(&str, Vec<u8>)]) -> &Self {
        let at = self.local().join(format!("{name}-1-1"));
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(
            at.join("desc"),
            format!(
                "%NAME%\n{name}\n\n%VERSION%\n1-1\n\n%BUILDDATE%\n{built}\n\n%INSTALLDATE%\n{installed}\n\n"
            ),
        )
        .unwrap();
        let mut list = String::from("%FILES%\nusr/\n");
        for (path, content) in files {
            let to = self.root().join(path);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(&to, content).unwrap();
            std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o755)).unwrap();
            list.push_str(&format!("{path}\n"));
        }
        std::fs::write(at.join("files"), list).unwrap();
        self
    }

    fn lacking(&self, foreign: &[&str]) -> Vec<(String, Vec<String>)> {
        let db = super::super::alpmdb::LocalDb::load(&self.local()).unwrap();
        let foreign: Vec<&Desc> = foreign.iter().map(|n| db.get(n).unwrap()).collect();
        super::lacking(self.root(), &self.local(), &foreign)
            .into_iter()
            .map(|l| (l.package, l.libraries))
            .collect()
    }
}

const HIGHGUI: &str = "libopencv_highgui.so.500";

/// opencv went from 5.0 to 5.1 at 200.
fn opencv(machine: &Machine) {
    machine.package(
        "opencv",
        150,
        200,
        &[
            ("usr/lib/libopencv_highgui.so", elf(&[])),
            ("usr/lib/libopencv_highgui.so.501", elf(&["libc.so.6"])),
            ("usr/lib/libc.so.6", elf(&[])),
        ],
    );
}

fn emitter(built: i64, extra: &[(&str, Vec<u8>)]) -> Machine {
    let machine = Machine::new();
    opencv(&machine);
    let mut files = vec![("usr/bin/ir-emitter", elf(&["libc.so.6", HIGHGUI]))];
    files.extend(extra.iter().cloned());
    machine.package("ir-emitter", built, built, &files);
    machine
}

#[test]
fn a_program_whose_library_moved_on_is_found() {
    assert_eq!(
        emitter(100, &[]).lacking(&["ir-emitter"]),
        [("ir-emitter".to_string(), vec![HIGHGUI.to_string()])]
    );
}

#[test]
fn a_library_is_named_once_however_many_files_ask_for_it() {
    let machine = emitter(100, &[("usr/lib/ir/plugin.so", elf(&[HIGHGUI]))]);
    assert_eq!(machine.lacking(&["ir-emitter"])[0].1, [HIGHGUI]);
}

#[test]
fn an_application_that_brings_its_own_library_is_fine() {
    let own = format!("opt/plex/lib/{HIGHGUI}");
    let machine = emitter(100, &[(own.as_str(), elf(&[]))]);
    assert!(machine.lacking(&["ir-emitter"]).is_empty());
}

#[test]
fn an_application_packed_with_libraries_of_its_own_is_left_out() {
    // plex-desktop: its Qt plug-in asks for a libtiff nobody has, and the
    // package brings Qt itself, so it was not built against this system.
    let machine = emitter(100, &[("opt/plex/lib/libc.so.6", elf(&[]))]);
    assert!(machine.lacking(&["ir-emitter"]).is_empty());
}

#[test]
fn a_library_another_package_keeps_elsewhere_is_fine() {
    let machine = emitter(100, &[]);
    let kept = format!("usr/lib/opencv5.0/{HIGHGUI}");
    machine.package("opencv5.0", 100, 100, &[(kept.as_str(), elf(&[]))]);
    assert!(machine.lacking(&["ir-emitter"]).is_empty());
}

#[test]
fn a_package_built_after_the_library_moved_is_not_built_again() {
    // It asks for the old one still, so another build changes nothing.
    assert!(emitter(300, &[]).lacking(&["ir-emitter"]).is_empty());
}

#[test]
fn a_library_that_was_never_there_is_not_one_that_moved_on() {
    let machine = Machine::new();
    opencv(&machine);
    machine.package(
        "app",
        100,
        100,
        &[("usr/lib/app/oracle.so", elf(&["libclntsh.so.19"]))],
    );
    assert!(machine.lacking(&["app"]).is_empty());
}

#[test]
fn a_package_that_repacks_a_finished_program_is_left_out() {
    let machine = Machine::new();
    opencv(&machine);
    let files = [("usr/bin/tool", elf(&[HIGHGUI]))];
    machine.package("tool-bin", 100, 100, &files);
    assert!(machine.lacking(&["tool-bin"]).is_empty());
}

#[test]
fn files_that_are_not_what_they_seem_are_passed_over() {
    let whole = elf(&[HIGHGUI]);
    let mut endless = whole.clone();
    // A dynamic section that claims to be larger than the file.
    endless[64 + 56 + 32..64 + 56 + 40].copy_from_slice(&u64::MAX.to_le_bytes());
    let mut wild = whole.clone();
    // Program headers far outside it.
    wild[32..40].copy_from_slice(&u64::MAX.to_le_bytes());
    let machine = Machine::new();
    opencv(&machine);
    machine.package(
        "odd",
        100,
        100,
        &[
            ("usr/bin/script", b"#!/bin/sh\n".to_vec()),
            ("usr/bin/empty", Vec::new()),
            ("usr/bin/cut", whole[..100].to_vec()),
            ("usr/bin/wild", wild),
            ("usr/bin/endless", endless),
            ("usr/lib/debug/usr/bin/odd.debug", whole.clone()),
        ],
    );
    std::fs::remove_file(machine.root().join("usr/bin/empty")).unwrap();
    assert!(machine.lacking(&["odd"]).is_empty());
}

#[test]
fn updates_lists_it_until_it_is_built_again() {
    let machine = emitter(100, &[]);
    let root = machine.root();
    std::fs::write(root.join("pacman.conf"), "[options]\n").unwrap();
    let catalogue = Arc::new(crate::appstream::Catalogue::default());
    let aur = aur::Aur::new(
        &crate::system::from_os_release("ID=arch\n"),
        Arc::new(crate::http::Client::new(root.join("http"))),
        catalogue.clone(),
    )
    .with_paths(aur::Paths {
        pacman_conf: root.join("pacman.conf"),
        local_db: machine.local(),
        sync_dir: root.join("sync"),
        cache: root.join("aur"),
        root: root.to_path_buf(),
    })
    .with_rpc(|_: &str| {
        Ok(serde_json::json!({"type": "multiinfo", "results": [{
            "Name": "ir-emitter", "PackageBase": "ir-emitter", "Version": "1-1",
            "Depends": ["opencv"],
        }]})
        .to_string())
    });
    let updates = aur.updates().unwrap();
    assert_eq!(updates.len(), 1, "{updates:?}");
    assert_eq!(updates[0].to, "1-1");
    let why = updates[0].summary.as_deref().unwrap();
    assert!(
        why.contains(&format!("built again: it needs {HIGHGUI}")),
        "{why}"
    );

    // The same answer for the end of a system update.
    let here = pacman::Pacman::with_paths(
        pacman::Paths {
            conf: root.join("pacman.conf"),
            sync_dir: root.join("sync"),
            local_dir: machine.local(),
            cache_dir: root.join("cache"),
            pacman: None,
        },
        catalogue,
    )
    .with_root(root.to_path_buf());
    let names: Vec<String> = here.unlinked().into_iter().map(|l| l.package).collect();
    assert_eq!(names, ["ir-emitter"]);
}

/// What this machine's own packages lack. Prints it; changes nothing.
#[test]
#[ignore = "reads the packages installed on this machine"]
fn live_this_machine() {
    let started = std::time::Instant::now();
    let paths = pacman::Paths::system();
    let found = pacman::Pacman::with_paths(paths, Arc::default()).unlinked();
    println!("{found:#?}\nin {:?}", started.elapsed());
}
