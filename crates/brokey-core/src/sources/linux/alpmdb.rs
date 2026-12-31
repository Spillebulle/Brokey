//! pacman's databases, read directly.
//!
//! The local database is a directory per installed package under
//! `/var/lib/pacman/local/<name>-<version>/` holding a `desc` file. A sync
//! database (`/var/lib/pacman/sync/<repo>.db`) is a tar archive, gzip, zstd
//! or xz compressed, of the same `<name>-<version>/desc` layout. `desc` is a
//! sequence of `%KEY%` lines each followed by its values, blank-line
//! separated. That is the whole format, and reading it here rather than
//! through libalpm is what lets one binary run on every distribution.

use crate::upgrade::Pkg;
use crate::{Error, Result};
use std::collections::HashMap;
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};

/// One `desc` file, keys as written (`NAME`, `VERSION`, `DESC`, …).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Desc {
    pub fields: HashMap<String, Vec<String>>,
}

impl Desc {
    pub fn parse(text: &str) -> Desc {
        let mut fields: HashMap<String, Vec<String>> = HashMap::new();
        let mut key: Option<String> = None;
        for line in text.lines() {
            if line.len() >= 2 && line.starts_with('%') && line.ends_with('%') {
                key = Some(line[1..line.len() - 1].to_string());
                fields.entry(key.clone().unwrap()).or_default();
            } else if line.is_empty() {
                continue;
            } else if let Some(k) = &key {
                fields.get_mut(k).unwrap().push(line.to_string());
            }
        }
        Desc { fields }
    }

    pub fn first(&self, key: &str) -> Option<&str> {
        self.fields
            .get(key)
            .and_then(|v| v.first())
            .map(String::as_str)
    }

    pub fn all(&self, key: &str) -> &[String] {
        self.fields.get(key).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn u64(&self, key: &str) -> Option<u64> {
        self.first(key).and_then(|s| s.parse().ok())
    }

    pub fn i64(&self, key: &str) -> Option<i64> {
        self.first(key).and_then(|s| s.parse().ok())
    }

    pub fn name(&self) -> &str {
        self.first("NAME").unwrap_or("")
    }

    pub fn version(&self) -> &str {
        self.first("VERSION").unwrap_or("")
    }

    /// What the upgrade prediction reads of it.
    pub fn pkg(&self) -> Pkg<'_> {
        Pkg {
            name: self.name(),
            version: self.version(),
            base: self.first("BASE"),
            depends: self.all("DEPENDS"),
            provides: self.all("PROVIDES"),
            replaces: self.all("REPLACES"),
            groups: self.all("GROUPS"),
        }
    }
}

/// The installed packages, keyed by name.
#[derive(Clone, Debug, Default)]
pub struct LocalDb {
    pub packages: HashMap<String, Desc>,
}

impl LocalDb {
    pub const DEFAULT_PATH: &str = "/var/lib/pacman/local";

    pub fn load(dir: &Path) -> Result<LocalDb> {
        let mut packages = HashMap::new();
        let entries = std::fs::read_dir(dir)
            .map_err(|e| Error::new(format!("could not read {}: {e}", dir.display())))?;
        for entry in entries.flatten() {
            let path = entry.path().join("desc");
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let desc = Desc::parse(&text);
            if !desc.name().is_empty() {
                packages.insert(desc.name().to_string(), desc);
            }
        }
        Ok(LocalDb { packages })
    }

    pub fn get(&self, name: &str) -> Option<&Desc> {
        self.packages.get(name)
    }
}

/// The files pacman recorded for one installed package, as written in its
/// `files` entry (`usr/bin/steam`, no leading slash). The directory is found
/// by the name in `desc`, not by splitting the directory name, because a
/// package name may itself contain hyphens and digits (`lib32-gcc-libs`).
/// `None` when the package is not installed.
pub fn local_files(local_dir: &Path, name: &str) -> Option<Vec<String>> {
    let prefix = format!("{name}-");
    let entries = std::fs::read_dir(local_dir).ok()?;
    for entry in entries.flatten() {
        let dir_name = entry.file_name();
        if !dir_name.to_string_lossy().starts_with(&prefix) {
            continue;
        }
        let dir = entry.path();
        let Ok(desc) = std::fs::read_to_string(dir.join("desc")) else {
            continue;
        };
        if Desc::parse(&desc).name() != name {
            continue;
        }
        let text = std::fs::read_to_string(dir.join("files")).unwrap_or_default();
        return Some(Desc::parse(&text).all("FILES").to_vec());
    }
    None
}

/// The `desc` of one installed package, found as [`local_files`] finds it.
pub fn local_desc(local_dir: &Path, name: &str) -> Option<Desc> {
    let prefix = format!("{name}-");
    std::fs::read_dir(local_dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
        .find_map(|e| {
            let desc = Desc::parse(&std::fs::read_to_string(e.path().join("desc")).ok()?);
            (desc.name() == name).then_some(desc)
        })
}

/// Whether pacman records the installed package `name` as installed
/// explicitly: its `desc` has no `%REASON%`, or a reason of 0. A reason of 1
/// is a dependency. `None` when the package is not installed.
pub fn installed_explicitly(local_dir: &Path, name: &str) -> Option<bool> {
    let desc = local_desc(local_dir, name)?;
    Some(desc.first("REASON").is_none_or(|r| r.trim() == "0"))
}

/// Which installed package lists each of `paths` (logical, `/usr/bin/x`) in
/// its `files`, read in one pass over the local database that stops once
/// every path is found.
pub fn owners(local_dir: &Path, paths: &[PathBuf]) -> Vec<(PathBuf, String)> {
    let mut wanted: HashMap<String, &PathBuf> = paths
        .iter()
        .filter_map(|p| {
            let text = p.to_string_lossy().replace('\\', "/");
            let relative = text.strip_prefix('/')?.to_string();
            (!relative.is_empty()).then_some((relative, p))
        })
        .collect();
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(local_dir) else {
        return out;
    };
    for entry in entries.flatten() {
        if wanted.is_empty() {
            break;
        }
        let Ok(files) = std::fs::read_to_string(entry.path().join("files")) else {
            continue;
        };
        let found: Vec<String> = Desc::parse(&files)
            .all("FILES")
            .iter()
            .filter(|f| wanted.contains_key(f.as_str()))
            .cloned()
            .collect();
        if found.is_empty() {
            continue;
        }
        let Ok(desc) = std::fs::read_to_string(entry.path().join("desc")) else {
            continue;
        };
        let name = Desc::parse(&desc).name().to_string();
        if name.is_empty() {
            continue;
        }
        for file in found {
            if let Some(path) = wanted.remove(&file) {
                out.push((path.clone(), name.clone()));
            }
        }
    }
    out
}

/// One repository's sync database.
#[derive(Clone, Debug, Default)]
pub struct SyncDb {
    pub repo: String,
    pub packages: HashMap<String, Desc>,
}

impl SyncDb {
    /// Read `<repo>.db`, whichever compression it uses.
    pub fn load(repo: &str, path: &Path) -> Result<SyncDb> {
        let bytes = std::fs::read(path)
            .map_err(|e| Error::new(format!("could not read {}: {e}", path.display())))?;
        Self::from_bytes(repo, &bytes)
    }

    pub fn from_bytes(repo: &str, bytes: &[u8]) -> Result<SyncDb> {
        let plain = decompress(bytes)?;
        let mut archive = tar::Archive::new(plain.as_slice());
        let mut packages = HashMap::new();
        let entries = archive
            .entries()
            .map_err(|e| Error::new(format!("{repo}.db is not a tar archive: {e}")))?;
        for entry in entries {
            let mut entry = entry.map_err(|e| Error::new(format!("{repo}.db: {e}")))?;
            let path = entry.path().map(|p| p.to_path_buf()).unwrap_or_default();
            if path.file_name().and_then(|f| f.to_str()) != Some("desc") {
                continue;
            }
            let mut text = String::new();
            entry
                .read_to_string(&mut text)
                .map_err(|e| Error::new(format!("{repo}.db: {e}")))?;
            let desc = Desc::parse(&text);
            if !desc.name().is_empty() {
                packages.insert(desc.name().to_string(), desc);
            }
        }
        Ok(SyncDb {
            repo: repo.to_string(),
            packages,
        })
    }

    pub fn get(&self, name: &str) -> Option<&Desc> {
        self.packages.get(name)
    }
}

/// How a database or a package file is compressed, judged by its first
/// bytes. `repo-add` writes gzip unless told otherwise, Arch's own
/// repositories are zstd, and xz is what `makepkg` wrote before zstd and
/// what fpm (electron-builder's `.pacman`) still writes. bzip2 is
/// recognised so that it can be named in the error rather than read as a
/// tar and reported as garbage; nothing current writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compression {
    Gzip,
    Zstd,
    Xz,
    Bzip2,
    /// Anything else, read as an uncompressed tar.
    None,
}

impl Compression {
    pub fn of(bytes: &[u8]) -> Compression {
        if bytes.starts_with(&[0x1f, 0x8b]) {
            Compression::Gzip
        } else if bytes.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
            Compression::Zstd
        } else if bytes.starts_with(&[0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00]) {
            Compression::Xz
        } else if bytes.starts_with(b"BZh") {
            Compression::Bzip2
        } else {
            Compression::None
        }
    }
}

/// The whole of a compressed database, uncompressed.
fn decompress(bytes: &[u8]) -> Result<Vec<u8>> {
    decompress_prefix(bytes, usize::MAX)
}

/// The first `limit` bytes of what `reader` holds once uncompressed, or all
/// of it when it is shorter. A sync database is read whole; a package file
/// is read only as far as its metadata, which `makepkg` and fpm both put at
/// the front, so a 150 MB package is not inflated into memory to learn its
/// name.
pub fn decompress_prefix(mut reader: impl BufRead, limit: usize) -> Result<Vec<u8>> {
    let magic = reader
        .fill_buf()
        .map_err(|e| Error::new(format!("could not read the file: {e}")))?;
    let mut out = Vec::new();
    // `take` wants a u64; usize::MAX is the "everything" a whole database asks for.
    let cap = u64::try_from(limit).unwrap_or(u64::MAX);
    match Compression::of(magic) {
        Compression::Gzip => {
            flate2::bufread::GzDecoder::new(reader)
                .take(cap)
                .read_to_end(&mut out)
                .map_err(|e| Error::new(format!("gzip: {e}")))?;
        }
        Compression::Zstd => {
            ruzstd::decoding::StreamingDecoder::new(reader)
                .map_err(|e| Error::new(format!("zstd: {e}")))?
                .take(cap)
                .read_to_end(&mut out)
                .map_err(|e| Error::new(format!("zstd: {e}")))?;
        }
        Compression::Xz => {
            // lzma-rs decodes into a writer rather than offering a reader,
            // so the cap is a writer that refuses more once it is full.
            // Stopping it that way is an error to lzma-rs and success here.
            let mut capped = Capped {
                out: &mut out,
                limit,
            };
            if let Err(e) = lzma_rs::xz_decompress(&mut reader, &mut capped)
                && out.len() < limit
            {
                return Err(Error::new(format!("xz: {e}")));
            }
        }
        Compression::Bzip2 => {
            return Err(Error::new(
                "it is compressed with bzip2, which Brokey does not read".to_string(),
            ));
        }
        Compression::None => {
            reader
                .take(cap)
                .read_to_end(&mut out)
                .map_err(|e| Error::new(format!("could not read the file: {e}")))?;
        }
    }
    Ok(out)
}

/// A writer that keeps at most `limit` bytes and then says it is full.
struct Capped<'a> {
    out: &'a mut Vec<u8>,
    limit: usize,
}

impl std::io::Write for Capped<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let room = self.limit.saturating_sub(self.out.len());
        if room == 0 {
            return Err(std::io::Error::other("the prefix is full"));
        }
        let n = room.min(buf.len());
        self.out.extend_from_slice(&buf[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// How much of a package file is uncompressed to find its `.PKGINFO`.
/// `makepkg` writes `.BUILDINFO`, `.MTREE` and `.PKGINFO` before any of the
/// package's own files, and fpm writes `.PKGINFO` first; a few kilobytes
/// each, so a megabyte is generous.
const PKGINFO_WINDOW: usize = 1024 * 1024;

/// The `pkgname` a package file's `.PKGINFO` declares: what pacman records
/// it under once installed, which the file name does not reliably say
/// (`Heroic-2.22.1-linux-x64.pacman` installs as `heroic`). `None` when the
/// file cannot be read, is not a package, or names something that is not a
/// package name.
pub fn package_file_name(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let prefix = decompress_prefix(std::io::BufReader::new(file), PKGINFO_WINDOW).ok()?;
    pkginfo_name(&prefix)
}

/// [`package_file_name`] over the uncompressed front of a package, which
/// may stop part-way through an entry: the entries are read until one
/// cannot be, and `.PKGINFO` is normally among the first.
pub fn pkginfo_name(tar_prefix: &[u8]) -> Option<String> {
    let mut archive = tar::Archive::new(tar_prefix);
    for entry in archive.entries().ok()? {
        let Ok(mut entry) = entry else {
            return None;
        };
        // At the top of the archive, written with or without a leading `./`.
        let is_pkginfo = entry
            .path()
            .ok()
            .is_some_and(|p| p.strip_prefix(".").unwrap_or(&p) == Path::new(".PKGINFO"));
        if !is_pkginfo {
            continue;
        }
        let mut text = String::new();
        entry.read_to_string(&mut text).ok()?;
        return text.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            let value = value.trim();
            (key.trim() == "pkgname" && is_package_name(value)).then(|| value.to_string())
        });
    }
    None
}

/// The repositories `pacman.conf` names, in order, with their database
/// paths. A file pulled in with `Include =` may define repositories of its
/// own (pacman.conf(5) allows it, and a `[chaotic-aur]` kept in
/// `/etc/pacman.d/` is a common shape), so each included file is scanned
/// for `[name]` headers in place, one level deep: an `Include` inside an
/// included file is not followed, as pacman does not follow it either.
/// `include` answers an `Include =` path (which may be a glob) with the
/// text of every file it names; [`read_includes`] is the real reader and
/// the tests hand it strings.
pub fn repos(
    conf: &str,
    sync_dir: &Path,
    include: &dyn Fn(&str) -> Vec<String>,
) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let mut push = |name: &str| {
        let name = name.trim();
        if name != "options" {
            out.push((name.to_string(), sync_dir.join(format!("{name}.db"))));
        }
    };
    for line in conf.lines() {
        let line = line.trim();
        if let Some(name) = section_header(line) {
            push(name);
        } else if let Some(path) = include_path(line) {
            for text in include(path) {
                for inner in text.lines() {
                    if let Some(name) = section_header(inner.trim()) {
                        push(name);
                    }
                }
            }
        }
    }
    out
}

/// `[name]` on a line of its own, with the name.
fn section_header(line: &str) -> Option<&str> {
    line.strip_prefix('[').and_then(|l| l.strip_suffix(']'))
}

/// The path of an `Include = path` line.
fn include_path(line: &str) -> Option<&str> {
    let (key, value) = line.split_once('=')?;
    (key.trim() == "Include").then(|| value.trim())
}

/// Read the files an `Include =` names. A glob (`/etc/pacman.d/*.conf`) is
/// matched on the file name within its directory, in name order, as
/// pacman's `glob()` does.
pub fn read_includes(pattern: &str) -> Vec<String> {
    let path = Path::new(pattern);
    if !pattern.contains(['*', '?', '[']) {
        return std::fs::read_to_string(path).into_iter().collect();
    }
    let (Some(dir), Some(file)) = (path.parent(), path.file_name().and_then(|f| f.to_str())) else {
        return Vec::new();
    };
    let Some(re) = glob_regex(file) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|f| f.to_str())
                .is_some_and(|f| re.is_match(f))
        })
        .collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .collect()
}

/// A shell glob as pacman.conf uses it (`*` and `?`; anything else is
/// itself) as an anchored regular expression, so `nvidia*` in `IgnorePkg`
/// matches what pacman would skip. `None` only if the pattern cannot be
/// compiled, which no pattern made of escaped text and `.*` is.
pub fn glob_regex(pattern: &str) -> Option<regex::Regex> {
    let mut expression = String::from("^");
    for ch in pattern.chars() {
        match ch {
            '*' => expression.push_str(".*"),
            '?' => expression.push('.'),
            other => expression.push_str(&regex::escape(other.encode_utf8(&mut [0; 4]))),
        }
    }
    expression.push('$');
    regex::Regex::new(&expression).ok()
}

/// Whether the name matches the glob, exactly or by pattern.
pub fn glob_matches(pattern: &str, name: &str) -> bool {
    if !pattern.contains(['*', '?']) {
        return pattern == name;
    }
    glob_regex(pattern).is_some_and(|re| re.is_match(name))
}

/// pacman's rule for a package name: lower-case letters, digits and
/// `@ . _ + -`, not starting with a hyphen or a dot. Both the pacman and the
/// AUR source check a plan's name against it, so nothing shaped like an
/// option ever reaches an argv.
pub fn is_package_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '.'])
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "@._+-".contains(c))
}

#[cfg(test)]
mod tests {
    #[test]
    fn owners_and_reasons_come_from_the_local_database() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path();
        let package = |dir: &str, desc: &str, files: &str| {
            std::fs::create_dir_all(local.join(dir)).unwrap();
            std::fs::write(local.join(dir).join("desc"), desc).unwrap();
            std::fs::write(local.join(dir).join("files"), files).unwrap();
        };
        package(
            "docker-1:27.0-1",
            "%NAME%\ndocker\n\n%VERSION%\n1:27.0-1\n",
            "%FILES%\nusr/\nusr/lib/systemd/system/docker.service\nusr/bin/docker\n",
        );
        package(
            "containerd-2.0-1",
            "%NAME%\ncontainerd\n\n%VERSION%\n2.0-1\n\n%REASON%\n1\n",
            "%FILES%\nusr/lib/systemd/system/containerd.service\n\n%BACKUP%\netc/x\tabc\n",
        );
        let p = |s: &str| std::path::PathBuf::from(s);
        let mut owned = super::owners(
            local,
            &[
                p("/usr/lib/systemd/system/docker.service"),
                p("/usr/lib/systemd/system/containerd.service"),
                p("/etc/x"),
                p("/usr/bin/nothing"),
            ],
        );
        owned.sort();
        assert_eq!(
            owned,
            [
                (
                    p("/usr/lib/systemd/system/containerd.service"),
                    "containerd".to_string()
                ),
                (
                    p("/usr/lib/systemd/system/docker.service"),
                    "docker".to_string()
                ),
            ]
        );
        assert_eq!(super::installed_explicitly(local, "docker"), Some(true));
        assert_eq!(
            super::installed_explicitly(local, "containerd"),
            Some(false)
        );
        assert_eq!(super::installed_explicitly(local, "docker-compose"), None);
    }

    use super::*;

    const STEAM: &str = "%FILENAME%\nsteam-1.0.0.87-3-x86_64.pkg.tar.zst\n\n%NAME%\nsteam\n\n%BASE%\nsteam\n\n%VERSION%\n1.0.0.87-3\n\n%DESC%\nValve's digital software delivery system\n\n%CSIZE%\n20371240\n\n%ISIZE%\n20475439\n\n%URL%\nhttps://steampowered.com/\n\n%LICENSE%\nLicenseRef-steam-subscriber-agreement\n\n%ARCH%\nx86_64\n\n%BUILDDATE%\n1785004799\n\n%DEPENDS%\nbash\ncoreutils\n";

    #[test]
    fn a_desc_file_reads_back() {
        let d = Desc::parse(STEAM);
        assert_eq!(d.name(), "steam");
        assert_eq!(d.version(), "1.0.0.87-3");
        assert_eq!(d.u64("CSIZE"), Some(20_371_240));
        assert_eq!(d.all("DEPENDS"), ["bash", "coreutils"]);
        assert_eq!(d.first("MISSING"), None);
        assert!(d.all("MISSING").is_empty());
    }

    #[test]
    fn repos_come_out_in_pacman_conf_order() {
        let conf = "[options]\nHoldPkg = pacman\n\n[cachyos-v3]\nInclude = /etc/pacman.d/x\n[core]\nInclude = /etc/pacman.d/mirrorlist\n#[testing]\n[extra]\nInclude = /etc/pacman.d/mirrorlist\n";
        let none = |_: &str| Vec::new();
        let r = repos(conf, Path::new("/var/lib/pacman/sync"), &none);
        let names: Vec<&str> = r.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["cachyos-v3", "core", "extra"]);
        assert_eq!(r[1].1, PathBuf::from("/var/lib/pacman/sync/core.db"));
    }

    #[test]
    fn an_included_file_may_define_repositories_in_place() {
        let conf = "[options]\nInclude = /etc/pacman.d/options.conf\n\n[core]\nInclude = /etc/pacman.d/mirrorlist\nInclude = /etc/pacman.d/*.conf\n[extra]\nInclude = /etc/pacman.d/mirrorlist\n";
        let include = |path: &str| {
            match path {
            "/etc/pacman.d/mirrorlist" => vec!["Server = https://m.example/$repo/os/$arch\n".to_string()],
            "/etc/pacman.d/*.conf" => vec![
                "# A local repository kept in its own file.\n[custom]\nSigLevel = Optional TrustAll\nServer = file:///home/custompkgs\n#[commented-out]\nInclude = /etc/pacman.d/nested.conf\n".to_string(),
            ],
            "/etc/pacman.d/options.conf" => vec!["Color\nParallelDownloads = 5\n".to_string()],
            _ => panic!("{path} is read but the include is one level deep"),
        }
        };
        let r = repos(conf, Path::new("/var/lib/pacman/sync"), &include);
        let names: Vec<&str> = r.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["core", "custom", "extra"]);
        assert_eq!(r[1].1, PathBuf::from("/var/lib/pacman/sync/custom.db"));
    }

    #[test]
    fn globs_match_the_way_pacman_conf_means_them() {
        assert!(glob_matches("nvidia*", "nvidia-utils"));
        assert!(glob_matches("nvidia*", "nvidia"));
        assert!(!glob_matches("nvidia*", "lib32-nvidia-utils"));
        assert!(glob_matches("*nvidia*", "lib32-nvidia-utils"));
        assert!(glob_matches("linux-cachyos", "linux-cachyos"));
        assert!(!glob_matches("linux-cachyos", "linux-cachyos-headers"));
        assert!(glob_matches("python-pyqt?", "python-pyqt6"));
        assert!(!glob_matches("python-pyqt?", "python-pyqt66"));
        assert!(
            glob_matches("a.b+c", "a.b+c"),
            "regex characters are literal"
        );
        assert!(!glob_matches("a.b", "axb"));
        assert_eq!(glob_regex("nvidia*").unwrap().as_str(), "^nvidia.*$");
    }

    #[test]
    fn package_names_that_look_like_options_are_refused() {
        assert!(is_package_name("steam"));
        assert!(is_package_name("lib32-gcc-libs"));
        assert!(is_package_name("python-pyqt6.sip"));
        assert!(is_package_name("nvidia-open-dkms+"));
        assert!(!is_package_name("-Rs"));
        assert!(!is_package_name("--sudo=/tmp/x"));
        assert!(!is_package_name("Steam"));
        assert!(!is_package_name("a b"));
        assert!(!is_package_name(""));
        assert!(!is_package_name("--noconfirm"));
    }

    #[test]
    fn a_plain_tar_is_a_database_too() {
        let mut builder = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(STEAM.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, "steam-1.0.0.87-3/desc", STEAM.as_bytes())
            .unwrap();
        let bytes = builder.into_inner().unwrap();
        let db = SyncDb::from_bytes("multilib", &bytes).unwrap();
        assert_eq!(db.get("steam").unwrap().version(), "1.0.0.87-3");
    }

    /// A tar of `(path, text)` entries, as a database or a package is.
    fn tar_of(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (path, text) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(text.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, path, text.as_bytes())
                .unwrap();
        }
        builder.into_inner().unwrap()
    }

    fn xz(bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        lzma_rs::xz_compress(&mut &bytes[..], &mut out).unwrap();
        out
    }

    #[test]
    fn compressions_are_told_by_their_magic_bytes() {
        assert_eq!(Compression::of(&[0x1f, 0x8b, 8]), Compression::Gzip);
        assert_eq!(
            Compression::of(&[0x28, 0xb5, 0x2f, 0xfd, 0]),
            Compression::Zstd
        );
        assert_eq!(
            Compression::of(&[0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00, 0]),
            Compression::Xz
        );
        assert_eq!(Compression::of(b"BZh91AY&SY"), Compression::Bzip2);
        assert_eq!(Compression::of(b"steam-1.0/desc"), Compression::None);
        assert_eq!(Compression::of(&[]), Compression::None);
        // Five of the six xz bytes are not xz.
        assert_eq!(
            Compression::of(&[0xfd, 0x37, 0x7a, 0x58, 0x5a]),
            Compression::None
        );
    }

    #[test]
    fn an_xz_database_reads_and_a_bzip2_one_is_named() {
        let bytes = xz(&tar_of(&[("steam-1.0.0.87-3/desc", STEAM)]));
        assert_eq!(Compression::of(&bytes), Compression::Xz);
        let db = SyncDb::from_bytes("multilib", &bytes).unwrap();
        assert_eq!(db.get("steam").unwrap().version(), "1.0.0.87-3");

        let e = SyncDb::from_bytes("old", b"BZh91AY&SY not really").unwrap_err();
        assert!(e.message.contains("bzip2"), "{}", e.message);

        let zstd = ruzstd::encoding::compress_to_vec(
            &tar_of(&[("steam-1.0.0.87-3/desc", STEAM)])[..],
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        let db = SyncDb::from_bytes("multilib", &zstd).unwrap();
        assert_eq!(db.get("steam").unwrap().version(), "1.0.0.87-3");
    }

    #[test]
    fn a_broken_database_is_an_error_not_a_panic() {
        // Gzip cut off half-way, as an interrupted download leaves it.
        let mut gz = Vec::new();
        {
            use std::io::Write;
            let mut encoder = flate2::write::GzEncoder::new(&mut gz, flate2::Compression::fast());
            encoder
                .write_all(&tar_of(&[("steam-1.0.0.87-3/desc", STEAM)]))
                .unwrap();
            encoder.finish().unwrap();
        }
        gz.truncate(gz.len() / 2);
        assert!(SyncDb::from_bytes("core", &gz).is_err());
        let mut cut = xz(&tar_of(&[("steam-1.0.0.87-3/desc", STEAM)]));
        cut.truncate(cut.len() / 2);
        assert!(SyncDb::from_bytes("core", &cut).is_err());
    }

    const PKGINFO: &str = "# Generated by makepkg 7.0.0\npkgname = heroic\npkgbase = heroic\npkgver = 2.22.1-1\narch = x86_64\n";

    #[test]
    fn a_package_s_name_comes_from_its_pkginfo_not_its_file_name() {
        // makepkg's order: .BUILDINFO and .MTREE may come before .PKGINFO.
        let package = tar_of(&[
            (".BUILDINFO", "format = 2\npkgname = not-this\n"),
            (".PKGINFO", PKGINFO),
            ("usr/bin/heroic", "#!/bin/sh\n"),
        ]);
        assert_eq!(pkginfo_name(&package).as_deref(), Some("heroic"));
        let dir = tempfile::tempdir().unwrap();
        for (file, bytes) in [
            ("Heroic-2.22.1-linux-x64.pacman", xz(&package)),
            (
                "heroic-2.22.1-1-x86_64.pkg.tar.zst",
                ruzstd::encoding::compress_to_vec(
                    &package[..],
                    ruzstd::encoding::CompressionLevel::Fastest,
                ),
            ),
        ] {
            let path = dir.path().join(file);
            std::fs::write(&path, bytes).unwrap();
            assert_eq!(
                package_file_name(&path).as_deref(),
                Some("heroic"),
                "{file}"
            );
        }
        assert_eq!(package_file_name(&dir.path().join("missing")), None);
    }

    #[test]
    fn a_prefix_cut_after_the_pkginfo_still_names_the_package() {
        let big = "x".repeat(64 * 1024);
        let package = tar_of(&[(".PKGINFO", PKGINFO), ("usr/lib/big", &big)]);
        let prefix = decompress_prefix(&xz(&package)[..], 4096).unwrap();
        assert_eq!(prefix.len(), 4096);
        assert_eq!(pkginfo_name(&prefix).as_deref(), Some("heroic"));

        // A name that is not one pacman accepts is not trusted.
        let odd = tar_of(&[(".PKGINFO", "pkgname = --Rs\n")]);
        assert_eq!(pkginfo_name(&odd), None);
        let none = tar_of(&[("usr/bin/x", "")]);
        assert_eq!(pkginfo_name(&none), None);
        let dotted = tar_of(&[("./.PKGINFO", PKGINFO)]);
        assert_eq!(pkginfo_name(&dotted).as_deref(), Some("heroic"));
    }

    #[test]
    #[ignore = "reads this machine's pacman databases"]
    fn live_this_machine_s_databases_read() {
        let local = LocalDb::load(Path::new(LocalDb::DEFAULT_PATH)).unwrap();
        assert!(local.packages.len() > 10);
        let conf = std::fs::read_to_string("/etc/pacman.conf").unwrap();
        for (repo, path) in repos(&conf, Path::new("/var/lib/pacman/sync"), &read_includes) {
            if path.exists() {
                let db = SyncDb::load(&repo, &path).unwrap();
                assert!(!db.packages.is_empty(), "{repo} is empty");
            }
        }
    }
    #[test]
    fn a_package_s_files_are_found_by_its_recorded_name() {
        let dir = tempfile::tempdir().unwrap();
        let write = |sub: &str, file: &str, text: &str| {
            std::fs::create_dir_all(dir.path().join(sub)).unwrap();
            std::fs::write(dir.path().join(sub).join(file), text).unwrap();
        };
        write(
            "notepadqq-2.0.0-1",
            "desc",
            "%NAME%\nnotepadqq\n\n%VERSION%\n2.0.0-1\n",
        );
        write(
            "notepadqq-2.0.0-1",
            "files",
            "%FILES%\nusr/\nusr/bin/notepadqq\nusr/share/applications/notepadqq.desktop\n\n%BACKUP%\n",
        );
        write(
            "notepadqq-plugins-1.0-1",
            "desc",
            "%NAME%\nnotepadqq-plugins\n",
        );
        write(
            "notepadqq-plugins-1.0-1",
            "files",
            "%FILES%\nusr/lib/x.so\n",
        );
        let files = local_files(dir.path(), "notepadqq").unwrap();
        assert_eq!(
            files,
            [
                "usr/",
                "usr/bin/notepadqq",
                "usr/share/applications/notepadqq.desktop"
            ]
        );
        assert_eq!(
            local_files(dir.path(), "notepadqq-plugins").unwrap(),
            ["usr/lib/x.so"]
        );
        assert_eq!(local_files(dir.path(), "steam"), None);
    }
}
