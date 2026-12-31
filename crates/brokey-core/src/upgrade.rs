//! What a whole-system upgrade on Arch would break, worked out before it
//! runs.
//!
//! A package built from the AUR is linked against the libraries of the day
//! it was built. When a library's soname moves on, the repositories rebuild
//! their own packages and nobody rebuilds that one, and pacman then refuses
//! the whole upgrade: "installing libfoo (2-1) breaks dependency
//! 'libfoo.so=1-64' required by bar". [`Machine::outlook`] answers the same
//! question from the databases Brokey already reads, so the planner can
//! update the system and rebuild `bar` in one change, or say why it cannot.
//!
//! The rules are libalpm's own and not an approximation of them, because a
//! wrong "it breaks" would stop an upgrade pacman would have done:
//! `alpm_sync_sysupgrade` for what is upgraded and replaced, `resolvedeps`
//! for what is pulled in, and the reverse half of `alpm_checkdeps` for what
//! breaks. Pure, and built on both platforms, so it is tested on both.
//!
//! See `docs/superpowers/specs/2026-12-31-aur-blocks-update-design.md`.

use crate::vercmp::vercmp;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// What a dependency asks of the version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Want<'a> {
    Any,
    Less(&'a str),
    AtMost(&'a str),
    Exactly(&'a str),
    AtLeast(&'a str),
    More(&'a str),
}

/// A dependency or a provision as pacman writes it: `libfoo.so=1-64`,
/// `python>=3.12`, `gtk3`, `gtk3: for the window`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dep<'a> {
    pub name: &'a str,
    want: Want<'a>,
}

impl<'a> Dep<'a> {
    /// `alpm_dep_from_string`: a description after ": " is cut off, then the
    /// first `<`, else the first `>`, else the first `=` divides name and
    /// version. A bare colon is part of the name (`lib:libfoo.so.1`).
    pub fn parse(text: &'a str) -> Dep<'a> {
        let text = text.split(": ").next().unwrap_or(text).trim();
        let cut = |at: usize, skip: usize| (&text[..at], &text[at + skip..]);
        for (mark, or_equal, strict) in [
            (
                '<',
                Want::AtMost as fn(&'a str) -> Want<'a>,
                Want::Less as fn(&'a str) -> Want<'a>,
            ),
            ('>', Want::AtLeast, Want::More),
        ] {
            if let Some(at) = text.find(mark) {
                let equal = text[at + 1..].starts_with('=');
                let (name, version) = cut(at, if equal { 2 } else { 1 });
                let want = if equal { or_equal } else { strict };
                return Dep {
                    name,
                    want: want(version),
                };
            }
        }
        match text.find('=') {
            Some(at) => {
                let (name, version) = cut(at, 1);
                Dep {
                    name,
                    want: Want::Exactly(version),
                }
            }
            None => Dep {
                name: text,
                want: Want::Any,
            },
        }
    }

    pub fn is_versioned(&self) -> bool {
        self.want != Want::Any
    }

    /// Whether something of this name at `version` satisfies it. `None` is
    /// a provision that states no version, which only satisfies a
    /// dependency that asks for none.
    fn accepts(&self, version: Option<&str>) -> bool {
        let Some(have) = version else {
            return self.want == Want::Any;
        };
        match self.want {
            Want::Any => true,
            Want::Less(v) => vercmp(have, v) == Ordering::Less,
            Want::AtMost(v) => vercmp(have, v) != Ordering::Greater,
            Want::Exactly(v) => vercmp(have, v) == Ordering::Equal,
            Want::AtLeast(v) => vercmp(have, v) != Ordering::Less,
            Want::More(v) => vercmp(have, v) == Ordering::Greater,
        }
    }

    /// The version it states outright: only `name=version` states one.
    fn stated(&self) -> Option<&'a str> {
        match self.want {
            Want::Exactly(v) => Some(v),
            _ => None,
        }
    }
}

/// One package, borrowed from whichever database it was read from.
#[derive(Clone, Copy, Debug)]
pub struct Pkg<'a> {
    pub name: &'a str,
    pub version: &'a str,
    pub base: Option<&'a str>,
    pub depends: &'a [String],
    pub provides: &'a [String],
    pub replaces: &'a [String],
    pub groups: &'a [String],
}

impl<'a> Pkg<'a> {
    /// Every name it satisfies, with the version it states for it: its own
    /// name first, then its provisions.
    fn offers(&self) -> impl Iterator<Item = (&'a str, Option<&'a str>)> + use<'a> {
        std::iter::once((self.name, Some(self.version))).chain(self.provides.iter().map(|p| {
            let p = Dep::parse(p);
            (p.name, p.stated())
        }))
    }

    pub fn satisfies(&self, dep: &Dep) -> bool {
        self.offers()
            .any(|(name, version)| name == dep.name && dep.accepts(version))
    }

    /// The version that satisfies `dep`, or the package's own where the
    /// provision states none.
    fn version_for(&self, dep: &Dep) -> &'a str {
        self.offers()
            .filter(|(name, version)| *name == dep.name && dep.accepts(*version))
            .find_map(|(_, version)| version)
            .unwrap_or(self.version)
    }
}

/// The names a set of packages satisfies, with the versions they state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Supply(HashMap<String, Vec<Option<String>>>);

impl Supply {
    pub fn of<'a>(packages: impl IntoIterator<Item = Pkg<'a>>) -> Supply {
        let mut supply = Supply::default();
        for package in packages {
            for (name, version) in package.offers() {
                supply.add(name, version);
            }
        }
        supply
    }

    pub fn add(&mut self, name: &str, version: Option<&str>) {
        self.0
            .entry(name.to_string())
            .or_default()
            .push(version.map(str::to_string));
    }

    /// Whether anything goes by the name, at any version.
    pub fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    pub fn satisfies(&self, dep: &Dep) -> bool {
        self.0
            .get(dep.name)
            .is_some_and(|versions| versions.iter().any(|v| dep.accepts(v.as_deref())))
    }
}

/// One repository, by package name.
#[derive(Clone, Debug)]
pub struct Repo<'a> {
    pub name: &'a str,
    packages: BTreeMap<&'a str, Pkg<'a>>,
}

impl<'a> Repo<'a> {
    pub fn new(name: &'a str, packages: impl IntoIterator<Item = Pkg<'a>>) -> Repo<'a> {
        Repo {
            name,
            packages: packages.into_iter().map(|p| (p.name, p)).collect(),
        }
    }
}

/// What the prediction is made from.
pub struct Machine<'a> {
    pub installed: Vec<Pkg<'a>>,
    /// In `pacman.conf` order.
    pub repos: Vec<Repo<'a>>,
    /// Whether `IgnorePkg` or `IgnoreGroup` holds a package back.
    pub ignored: &'a dyn Fn(&Pkg) -> bool,
}

/// Where a package that is left behind comes from, which decides who can
/// rebuild it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// No repository has it: built from the AUR or by hand.
    Foreign,
    /// A repository has it and has not rebuilt it.
    Repository { repo: String },
    /// `pacman.conf` holds back the version that would fit.
    Held,
    /// Installed at a newer version than any repository has.
    Newer,
}

/// One dependency an update takes away.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Need {
    /// As the package states it: `libfoo.so=1-64`, `foo<2`.
    pub dep: String,
    /// The installed package that satisfied it.
    pub cause: String,
    /// `name=version`, what satisfied it: see [`Outlook::assumptions`].
    pub assume: String,
}

/// An installed package an update would break.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Broken {
    pub name: String,
    pub version: String,
    pub needs: Vec<Need>,
    pub origin: Origin,
    /// Installed packages that need this one, directly or through another.
    pub used_by: Vec<String>,
}

impl Broken {
    /// "bar needs libfoo.so=1-64, which the update of libfoo takes away."
    pub fn sentence(&self) -> String {
        let deps: Vec<&str> = self.needs.iter().map(|n| n.dep.as_str()).collect();
        let mut causes: Vec<&str> = self.needs.iter().map(|n| n.cause.as_str()).collect();
        causes.dedup();
        broken_sentence(&self.name, &deps, &causes)
    }
}

/// The sentence for one package left behind, for the planner's refusal and
/// for pacman's own alike.
pub fn broken_sentence(name: &str, deps: &[&str], causes: &[&str]) -> String {
    format!(
        "{name} needs {}, which the update of {} takes away.",
        listed(deps),
        listed(causes)
    )
}

impl Origin {
    /// What to do about a package Brokey cannot rebuild, given where it
    /// comes from. `causes` are the packages whose update breaks it.
    pub fn advice(&self, name: &str, causes: &[&str]) -> String {
        match self {
            Origin::Repository { repo } => format!(
                "{name} comes from the {repo} repository, which has not rebuilt it yet. The \
                 repositories are out of step with each other, which usually clears within a day \
                 or two, so try again later."
            ),
            Origin::Held => format!(
                "/etc/pacman.conf holds {name} back with IgnorePkg or IgnoreGroup. Take it out of \
                 that line, or hold {} back as well, and try again.",
                listed(causes)
            ),
            Origin::Newer => format!(
                "The installed {name} is newer than the one in the repositories, so it was built \
                 by hand or comes from a repository that is no longer used, and Brokey cannot \
                 rebuild it. Remove {name}, update, and then install it again."
            ),
            Origin::Foreign => format!(
                "{name} is not on the AUR, so it was built by hand or installed from a file, and \
                 Brokey cannot rebuild it. Remove {name}, update, and then build or install it \
                 again, or wait with the update until there is a version of {name} for the new {}.",
                listed(causes)
            ),
        }
    }
}

/// The answer to "what would this upgrade break?".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outlook {
    /// By name.
    pub broken: Vec<Broken>,
    /// What the machine satisfies once the upgrade is in.
    pub after: Supply,
    /// What the repositories offer.
    pub repos: Supply,
    /// Dependencies of packages that arrive with the upgrade which nothing
    /// installed satisfies: each pulls another package in, or cannot be met.
    pub arriving: Vec<(String, String)>,
}

impl Outlook {
    /// What pacman is told to take for granted so that the upgrade goes
    /// through, `name=version` each: exactly what the broken packages lose.
    pub fn assumptions(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for need in self.broken.iter().flat_map(|b| &b.needs) {
            if !out.contains(&need.assume) {
                out.push(need.assume.clone());
            }
        }
        out
    }

    /// An assumption holds for the whole transaction. This is the package
    /// that arrives with the upgrade, and its dependency, that pacman would
    /// then let in without what it needs; `None` when there is none.
    pub fn masked(&self) -> Option<(String, String)> {
        let assumed = self.assumptions();
        let assumed: Vec<Dep> = assumed.iter().map(|a| Dep::parse(a)).collect();
        self.arriving
            .iter()
            .find(|(_, dep)| {
                let dep = Dep::parse(dep);
                assumed
                    .iter()
                    .any(|a| a.name == dep.name && dep.accepts(a.stated()))
            })
            .cloned()
    }

    /// The first of a recipe's dependencies that the upgraded system cannot
    /// satisfy, so that building it could not work: a version of something
    /// that will be there at another version only. A name nothing here has
    /// is left to whoever resolves the build, and so is one that `built`,
    /// the packages built in the same change, provides.
    pub fn out_of_reach(&self, deps: &[String], built: &Supply) -> Option<String> {
        deps.iter()
            .find(|text| {
                let dep = Dep::parse(text);
                let known = self.after.has(dep.name) || self.repos.has(dep.name);
                dep.is_versioned()
                    && known
                    && !built.has(dep.name)
                    && !self.after.satisfies(&dep)
                    && !self.repos.satisfies(&dep)
            })
            .cloned()
    }
}

/// An installed package that needs the exact version a rebuilt package has
/// now, and that dependency, when the rebuild brings another version.
/// `rebuilt` is name, base and new version. Members of one base are
/// installed together, so they may be tied to each other.
pub fn tied(installed: &[Pkg], rebuilt: &[(String, String, String)]) -> Option<(String, String)> {
    let base_of = |name: &str| rebuilt.iter().find(|r| r.0 == name).map(|r| r.1.as_str());
    for (name, base, version) in rebuilt {
        let Some(now) = installed.iter().find(|p| p.name == name) else {
            continue;
        };
        for other in installed {
            if other.name == name || base_of(other.name) == Some(base) {
                continue;
            }
            let bound = other.depends.iter().find(|text| {
                let dep = Dep::parse(text);
                dep.name == name
                    && dep.accepts(Some(now.version))
                    && !dep.accepts(Some(version.as_str()))
            });
            if let Some(dep) = bound {
                return Some((other.name.to_string(), dep.clone()));
            }
        }
    }
    None
}

/// The dependencies of an installed package that were met when it was built
/// and are not any more, because what it was built against is here at
/// another version. `have` is what the installed packages satisfy. A
/// dependency that is missing altogether is not listed: building the
/// package again is not what mends that.
pub fn moved_on(package: &Pkg, have: &Supply) -> Vec<String> {
    package
        .depends
        .iter()
        .filter(|text| {
            let dep = Dep::parse(text);
            let soname = dep.name.starts_with("lib:") || dep.name.starts_with("lib32:");
            !have.satisfies(&dep) && (soname || dep.is_versioned() && have.has(dep.name))
        })
        .cloned()
        .collect()
}

impl<'a> Machine<'a> {
    /// The first repository with a package of this name, and the package.
    fn literal(&self, name: &str) -> Option<(&Repo<'a>, Pkg<'a>)> {
        self.repos
            .iter()
            .find_map(|r| r.packages.get(name).map(|p| (r, *p)))
    }

    /// Where an installed package comes from.
    pub fn origin(&self, package: &Pkg) -> Origin {
        let Some((repo, theirs)) = self.literal(package.name) else {
            return Origin::Foreign;
        };
        match vercmp(theirs.version, package.version) {
            Ordering::Greater if (self.ignored)(package) || (self.ignored)(&theirs) => Origin::Held,
            Ordering::Less => Origin::Newer,
            _ => Origin::Repository {
                repo: repo.name.to_string(),
            },
        }
    }

    /// `alpm_sync_sysupgrade`: for every installed package, repository by
    /// repository, the packages that replace it, else the package of its
    /// name when that is newer. The first repository with either decides.
    fn upgrades(&self, removed: &HashSet<&str>) -> (BTreeMap<&'a str, Pkg<'a>>, BTreeSet<&'a str>) {
        let mut replacers: HashMap<&str, Vec<(usize, Pkg<'a>, Dep<'a>)>> = HashMap::new();
        for (at, repo) in self.repos.iter().enumerate() {
            for package in repo.packages.values() {
                for text in package.replaces {
                    let old = Dep::parse(text);
                    if old.name != package.name {
                        replacers
                            .entry(old.name)
                            .or_default()
                            .push((at, *package, old));
                    }
                }
            }
        }
        let mut incoming = BTreeMap::new();
        let mut replaced = BTreeSet::new();
        for local in &self.installed {
            if removed.contains(local.name) {
                continue;
            }
            for (at, repo) in self.repos.iter().enumerate() {
                let by: Vec<Pkg> = replacers
                    .get(local.name)
                    .into_iter()
                    .flatten()
                    .filter(|(r, p, old)| {
                        *r == at
                            && old.accepts(Some(local.version))
                            && !(self.ignored)(p)
                            && !(self.ignored)(local)
                    })
                    .map(|(_, p, _)| *p)
                    .collect();
                if !by.is_empty() {
                    incoming.extend(by.into_iter().map(|p| (p.name, p)));
                    replaced.insert(local.name);
                    break;
                }
                if let Some(theirs) = repo.packages.get(local.name) {
                    if vercmp(theirs.version, local.version) == Ordering::Greater
                        && !(self.ignored)(theirs)
                        && !(self.ignored)(local)
                    {
                        incoming.insert(theirs.name, *theirs);
                    }
                    break;
                }
            }
        }
        (incoming, replaced)
    }

    /// `resolvedep`: the package of that name, else a provider that is
    /// already installed, else the first provider there is.
    fn provider(&self, dep: &Dep) -> Option<Pkg<'a>> {
        let fits = |p: &&Pkg<'a>| p.satisfies(dep) && !(self.ignored)(p);
        if let Some(p) = self
            .repos
            .iter()
            .filter_map(|r| r.packages.get(dep.name))
            .find(fits)
        {
            return Some(*p);
        }
        let mut providers = self
            .repos
            .iter()
            .flat_map(|r| r.packages.values())
            .filter(fits)
            .peekable();
        let first = providers.peek().map(|p| **p);
        providers
            .find(|p| self.installed.iter().any(|l| l.name == p.name))
            .copied()
            .or(first)
    }

    /// What `pacman -Syu` with `targets` would break, once the packages in
    /// `removed` are gone.
    pub fn outlook(&self, targets: &[String], removed: &[String]) -> Outlook {
        let removed: HashSet<&str> = removed.iter().map(String::as_str).collect();
        let (mut incoming, replaced) = self.upgrades(&removed);
        for target in targets {
            if let Some((_, p)) = self.literal(target) {
                let current = self
                    .installed
                    .iter()
                    .any(|l| l.name == p.name && l.version == p.version);
                if !current {
                    incoming.insert(p.name, p);
                }
            }
        }
        let stays = |incoming: &BTreeMap<&str, Pkg<'a>>| -> Vec<Pkg<'a>> {
            self.installed
                .iter()
                .filter(|l| {
                    !incoming.contains_key(l.name)
                        && !replaced.contains(l.name)
                        && !removed.contains(l.name)
                })
                .copied()
                .collect()
        };
        // Pull in what arrives needs, until nothing new is added. A package
        // that is pulled in may take the place of an installed one, so each
        // round starts from what would then be there.
        let mut arriving: Vec<(String, String)> = Vec::new();
        let mut asked: HashSet<(&str, &str)> = HashSet::new();
        loop {
            let have = Supply::of(
                stays(&incoming)
                    .into_iter()
                    .chain(incoming.values().copied()),
            );
            let mut pulled: Vec<Pkg<'a>> = Vec::new();
            for package in incoming.values() {
                for text in package.depends {
                    let dep = Dep::parse(text);
                    if have.satisfies(&dep) || !asked.insert((package.name, text.as_str())) {
                        continue;
                    }
                    arriving.push((package.name.to_string(), text.clone()));
                    if !pulled.iter().any(|p| p.satisfies(&dep))
                        && let Some(p) = self.provider(&dep)
                    {
                        pulled.push(p);
                    }
                }
            }
            if pulled.is_empty() {
                break;
            }
            incoming.extend(pulled.into_iter().map(|p| (p.name, p)));
        }

        // `alpm_checkdeps`, the reverse half: a package that stays, a
        // dependency something that changes satisfied, and nothing that
        // satisfies it afterwards.
        let staying = stays(&incoming);
        let after = Supply::of(staying.iter().copied().chain(incoming.values().copied()));
        let before = Supply::of(
            self.installed
                .iter()
                .filter(|l| !removed.contains(l.name))
                .copied(),
        );
        let changing: Vec<&Pkg> = self
            .installed
            .iter()
            .filter(|l| incoming.contains_key(l.name) || replaced.contains(l.name))
            .collect();
        let mut broken: Vec<Broken> = Vec::new();
        for package in &staying {
            let mut needs = Vec::new();
            for text in package.depends {
                let dep = Dep::parse(text);
                if after.satisfies(&dep) || !before.satisfies(&dep) {
                    continue;
                }
                let Some(cause) = changing.iter().find(|p| p.satisfies(&dep)) else {
                    continue;
                };
                let version = dep.stated().unwrap_or_else(|| cause.version_for(&dep));
                needs.push(Need {
                    dep: text.clone(),
                    cause: cause.name.to_string(),
                    assume: format!("{}={version}", dep.name),
                });
            }
            if !needs.is_empty() {
                broken.push(Broken {
                    name: package.name.to_string(),
                    version: package.version.to_string(),
                    needs,
                    origin: self.origin(package),
                    used_by: self.users_of(package.name),
                });
            }
        }
        broken.sort_by(|a, b| a.name.cmp(&b.name));
        // Only a change that has something to rebuild asks what the
        // repositories offer, and that is every package they have.
        let repos = if broken.is_empty() {
            Supply::default()
        } else {
            Supply::of(self.repos.iter().flat_map(|r| r.packages.values()).copied())
        };
        Outlook {
            broken,
            after,
            repos,
            arriving,
        }
    }

    /// The installed packages that need `name`, directly or through another
    /// package, by name.
    fn users_of(&self, name: &str) -> Vec<String> {
        let mut found: BTreeSet<&str> = BTreeSet::new();
        let mut left = vec![name];
        while let Some(next) = left.pop() {
            let Some(package) = self.installed.iter().find(|p| p.name == next) else {
                continue;
            };
            for other in &self.installed {
                if other.name != name
                    && !found.contains(other.name)
                    && other
                        .depends
                        .iter()
                        .any(|d| package.satisfies(&Dep::parse(d)))
                {
                    found.insert(other.name);
                    left.push(other.name);
                }
            }
        }
        found.into_iter().map(str::to_string).collect()
    }
}

/// An installed package built on this machine whose programs ask for
/// libraries that an update has taken away. `sources::linux::linked` finds
/// them; pacman does not know, because the package does not say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lacking {
    pub package: String,
    pub libraries: Vec<String>,
}

/// How many packages or libraries a sentence names before it counts.
const NAMED: usize = 3;

/// What the end of a change says about packages an update left without a
/// library, or `None` when there are none.
pub fn lacking_sentence(lacking: &[Lacking]) -> Option<String> {
    if lacking.is_empty() {
        return None;
    }
    let packages: Vec<&str> = lacking.iter().map(|l| l.package.as_str()).collect();
    let mut libraries: Vec<&str> = Vec::new();
    for library in lacking.iter().flat_map(|l| &l.libraries) {
        if !libraries.contains(&library.as_str()) {
            libraries.push(library);
        }
    }
    let pick = |one: &'static str, many: &'static str, n: usize| if n == 1 { one } else { many };
    let packages_are = |one, many| pick(one, many, packages.len());
    let (it, it_is) = (
        packages_are("it", "them"),
        packages_are("it is", "they are"),
    );
    Some(format!(
        "{} {} built against {}, which {} no longer on this system, and may not start until \
         {it_is} built again. If the AUR has {it}, {it_is} listed under Updates, where Update \
         builds {it} again.",
        listed_up_to(&packages, NAMED),
        packages_are("was", "were"),
        listed_up_to(&libraries, NAMED),
        pick("is", "are", libraries.len()),
    ))
}

/// [`listed`], with what comes after the first `most` counted.
pub fn listed_up_to(items: &[&str], most: usize) -> String {
    let more = items.len().saturating_sub(most);
    if more == 0 {
        return listed(items);
    }
    let rest = format!("{more} more");
    let mut few = items[..most].to_vec();
    few.push(&rest);
    listed(&few)
}

/// "a", "a and b", "a, b and c".
pub fn listed(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => one.to_string(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

#[cfg(test)]
mod tests;
