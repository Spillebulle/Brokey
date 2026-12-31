//! Packages built on this machine whose programs ask for a library that a
//! system update has taken away.
//!
//! `upgrade.rs` reads what a package *says* it needs. One that names only
//! `opencv` says nothing about `libopencv_highgui.so.500`, so pacman lets
//! the update in and the program no longer starts. What a program really
//! needs is written in the program itself, and that is read here: the
//! `NEEDED` entries of its ELF header, with nothing run (`ldd` may start
//! the program it is asked about).
//!
//! A library counts as gone only when all of this holds, so that a package
//! is never named for something a rebuild does not mend:
//!
//! - It is in neither `/usr/lib` nor `/usr/lib32`, and no installed package
//!   has a file of that name anywhere. Applications that bring their own
//!   libraries, such as plex-desktop, are fine by that.
//! - Another version of it is in `/usr/lib` or `/usr/lib32`, so it has moved
//!   on rather than never been there.
//! - That other version was installed after the package was built.
//!
//! Two kinds of package are left out, because building them again packs the
//! same files: a `-bin` package, and one that brings its own copy of a
//! library the system has too. plex-desktop is the second kind: it carries
//! Qt, and a plug-in of that Qt asks for a libtiff nobody has had for years.

use super::alpmdb::Desc;
use crate::upgrade::Lacking;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Where the loader looks for a library without being told.
const LIBRARY_DIRS: [&str; 2] = ["usr/lib", "usr/lib32"];

/// Where a package keeps programs and libraries. The rest of its files
/// (icons, documentation) are not opened.
const PROGRAM_DIRS: [&str; 4] = ["usr/bin/", "usr/lib/", "usr/local/", "opt/"];

/// Which of `foreign`, the packages built on this machine, ask for a
/// library that has moved on. `root` is `/` outside the tests, and
/// `local_dir` pacman's local database.
pub fn lacking(root: &Path, local_dir: &Path, foreign: &[&Desc]) -> Vec<Lacking> {
    // What each package asks for that the loader does not find.
    let mut asked: Vec<(&Desc, BTreeSet<String>)> = Vec::new();
    for desc in foreign {
        if desc.name().ends_with("-bin") {
            continue;
        }
        let files = files_of(local_dir, desc);
        if files.iter().any(|f| is_own_copy(root, f)) {
            continue;
        }
        let mut missing = BTreeSet::new();
        for file in files.iter().filter(|f| may_be_a_program(f)) {
            for library in needed(&root.join(file)).unwrap_or_default() {
                if !in_library_dirs(root, &library) {
                    missing.insert(library);
                }
            }
        }
        if !missing.is_empty() {
            asked.push((desc, missing));
        }
    }
    if asked.is_empty() {
        return Vec::new();
    }

    // Who has a file of that name, and who has another version of it: one
    // pass over every package's file list, and only when there is a doubt.
    let wanted: HashSet<&str> = asked
        .iter()
        .flat_map(|(_, libraries)| libraries)
        .map(String::as_str)
        .collect();
    let mut kept: HashSet<String> = HashSet::new();
    let mut moved: BTreeMap<&str, i64> = BTreeMap::new();
    for entry in std::fs::read_dir(local_dir).into_iter().flatten().flatten() {
        let Ok(text) = std::fs::read_to_string(entry.path().join("files")) else {
            continue;
        };
        let mut here: BTreeSet<&str> = BTreeSet::new();
        for file in text.lines() {
            let Some((dir, name)) = file.rsplit_once('/') else {
                continue;
            };
            if !name.contains(".so") {
                continue;
            }
            if wanted.contains(name) {
                kept.insert(name.to_string());
            } else if LIBRARY_DIRS.contains(&dir) {
                here.extend(wanted.iter().filter(|w| family(w) == family(name)));
            }
        }
        if here.is_empty() {
            continue;
        }
        let installed = std::fs::read_to_string(entry.path().join("desc"))
            .ok()
            .and_then(|desc| Desc::parse(&desc).i64("INSTALLDATE"))
            .unwrap_or_default();
        for library in here {
            let at = moved.entry(library).or_default();
            *at = installed.max(*at);
        }
    }

    asked
        .iter()
        .filter_map(|(desc, libraries)| {
            let built = desc.i64("BUILDDATE")?;
            let gone: Vec<String> = libraries
                .iter()
                .filter(|l| !kept.contains(*l))
                .filter(|l| moved.get(l.as_str()).is_some_and(|at| *at > built))
                .cloned()
                .collect();
            (!gone.is_empty()).then(|| Lacking {
                package: desc.name().to_string(),
                libraries: gone,
            })
        })
        .collect()
}

/// `libopencv_highgui.so.500` and `libopencv_highgui.so` are versions of
/// one library.
fn family(library: &str) -> &str {
    library.split_once(".so").map_or(library, |(stem, _)| stem)
}

fn files_of(local_dir: &Path, desc: &Desc) -> Vec<String> {
    let dir = local_dir.join(format!("{}-{}", desc.name(), desc.version()));
    std::fs::read_to_string(dir.join("files"))
        .map(|text| Desc::parse(&text).all("FILES").to_vec())
        .unwrap_or_default()
}

fn may_be_a_program(file: &str) -> bool {
    !file.ends_with('/')
        && !file.starts_with("usr/lib/debug/")
        && PROGRAM_DIRS.iter().any(|dir| file.starts_with(dir))
}

/// Whether `file` is a library kept in a folder of the package's own while
/// the system has one of the same name.
fn is_own_copy(root: &Path, file: &str) -> bool {
    file.rsplit_once('/').is_some_and(|(dir, name)| {
        name.contains(".so")
            && !LIBRARY_DIRS.contains(&dir)
            && !file.starts_with("usr/lib/debug/")
            && in_library_dirs(root, name)
    })
}

fn in_library_dirs(root: &Path, library: &str) -> bool {
    // A name with a slash in it is a path of its own, which is not judged.
    library.contains('/')
        || LIBRARY_DIRS
            .iter()
            .any(|dir| root.join(dir).join(library).exists())
}

/// More than any program's dynamic section or string table is: a file that
/// claims more is not one to read.
const MOST: u64 = 16 << 20;

/// The libraries a 64-bit ELF file names as `NEEDED`, or `None` when it is
/// no such file or does not hold together.
fn needed(path: &Path) -> Option<Vec<String>> {
    let is_library = path.file_name()?.to_string_lossy().contains(".so");
    let about = std::fs::symlink_metadata(path).ok()?;
    if !about.is_file() || (!is_library && about.permissions().mode() & 0o111 == 0) {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let header = read_at(&mut file, 0, 64)?;
    // 64-bit, little-endian: x86-64 and ARM64.
    if header[..6] != [0x7f, b'E', b'L', b'F', 2, 1] {
        return None;
    }
    let (entry, count) = (u16_at(&header, 54)?, u16_at(&header, 56)?);
    if entry != 56 {
        return None;
    }
    let table = read_at(
        &mut file,
        u64_at(&header, 32)?,
        u64::from(entry) * u64::from(count),
    )?;
    // (type, offset, address, size in the file)
    let segments: Vec<(u32, u64, u64, u64)> = table
        .as_chunks::<56>()
        .0
        .iter()
        .filter_map(|s| Some((u32_at(s, 0)?, u64_at(s, 8)?, u64_at(s, 16)?, u64_at(s, 32)?)))
        .collect();
    let &(_, at, _, size) = segments.iter().find(|s| s.0 == PT_DYNAMIC)?;
    let dynamic = read_at(&mut file, at, size)?;
    let entries: Vec<(u64, u64)> = dynamic
        .as_chunks::<16>()
        .0
        .iter()
        .filter_map(|e| Some((u64_at(e, 0)?, u64_at(e, 8)?)))
        .take_while(|(tag, _)| *tag != DT_NULL)
        .collect();
    let value = |tag: u64| entries.iter().find(|e| e.0 == tag).map(|e| e.1);
    let address = value(DT_STRTAB)?;
    let &(_, offset, start, _) = segments
        .iter()
        .find(|s| s.0 == PT_LOAD && address >= s.2 && address - s.2 < s.3)?;
    let strings = read_at(
        &mut file,
        offset.checked_add(address - start)?,
        value(DT_STRSZ)?,
    )?;
    Some(
        entries
            .iter()
            .filter(|(tag, _)| *tag == DT_NEEDED)
            .filter_map(|(_, at)| {
                let from = strings.get(usize::try_from(*at).ok()?..)?;
                let name = from.split(|b| *b == 0).next()?;
                Some(std::str::from_utf8(name).ok()?.to_string())
            })
            .filter(|name| !name.is_empty())
            .collect(),
    )
}

const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const DT_NULL: u64 = 0;
const DT_NEEDED: u64 = 1;
const DT_STRTAB: u64 = 5;
const DT_STRSZ: u64 = 10;

fn read_at(file: &mut std::fs::File, at: u64, len: u64) -> Option<Vec<u8>> {
    if len > MOST {
        return None;
    }
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut out = vec![0; usize::try_from(len).ok()?];
    file.read_exact(&mut out).ok()?;
    Some(out)
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

#[cfg(test)]
mod tests;
