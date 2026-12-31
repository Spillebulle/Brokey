//! Joining the rebuild of what a system update leaves behind to the plan
//! that carries the update.
//!
//! It runs on the finished list of steps, so it covers every plan with a
//! `pacman -Syu` in it whichever source wrote the step: an install from the
//! repositories, an AUR build, fuse2 for an AppImage, setting Flatpak up.
//! See `docs/superpowers/specs/2026-12-31-aur-blocks-update-design.md`.

use crate::model::*;
use crate::transaction::allow;
use crate::upgrade::{Broken, Origin, Outlook, listed};
use crate::{Error, Result, Store};

/// Said after every reason there is no plan.
const UNCHANGED: &str = "Nothing was changed.";

/// How many users of a package a sentence names before it counts the rest.
const NAMED_USERS: usize = 4;

fn is_upgrade(step: &Step) -> bool {
    step.command.program == "pacman" && step.command.args.first().is_some_and(|verb| verb == "-Syu")
}

fn names(step: &Step) -> Vec<String> {
    step.command
        .args
        .iter()
        .skip(1)
        .filter(|a| !a.starts_with('-'))
        .cloned()
        .collect()
}

/// `steps` with whatever their first system update breaks built again
/// straight after it, and what that is. An update that breaks nothing
/// leaves them as they are. An update that breaks something Brokey cannot
/// rebuild is an error that says which package, why, and what to do.
///
/// Only the first update is looked at: once it is in, a later `-Syu` in the
/// same plan has nothing pending left to break anything with.
pub fn mend(store: &Store, mut steps: Vec<Step>) -> Result<(Vec<Step>, Vec<Rebuild>)> {
    let Some(at) = steps.iter().position(is_upgrade) else {
        return Ok((steps, Vec::new()));
    };
    let removed: Vec<String> = steps[..at]
        .iter()
        .filter(|s| {
            s.command.program == "pacman" && s.command.args.first().is_some_and(|v| v == "-Rs")
        })
        .flat_map(names)
        .collect();
    let outlook = store
        .source(SourceKind::Pacman)
        .and_then(|s| s.upgrade_outlook(&names(&steps[at]), &removed))
        .unwrap_or_default();
    if outlook.broken.is_empty() {
        return Ok((steps, Vec::new()));
    }
    if let Some(why) = not_ours_to_mend(&outlook) {
        return Err(refusal(why));
    }
    let aur = store.source(SourceKind::Aur).ok_or_else(|| {
        refusal(
            outlook
                .broken
                .iter()
                .map(|b| said(b, &Origin::Foreign))
                .collect(),
        )
    })?;
    let rest = steps.split_off(at + 1);
    let rebuilding = aur.rebuild(&outlook, rest)?;

    let args = &mut steps[at].command.args;
    let first_name = |args: &[String]| {
        args.iter()
            .position(|a| !a.starts_with('-'))
            .unwrap_or(args.len())
    };
    let tools: Vec<String> = rebuilding
        .tools
        .into_iter()
        .filter(|t| !args.contains(t))
        .collect();
    if !tools.is_empty() {
        if !args.iter().any(|a| a == "--needed") {
            args.insert(first_name(args), "--needed".to_string());
        }
        args.extend(tools);
    }
    let options = outlook
        .assumptions()
        .into_iter()
        .map(|a| format!("{}{a}", allow::ASSUME_INSTALLED));
    let here = first_name(args);
    args.splice(here..here, options);
    steps.extend(rebuilding.steps);
    let rebuilds = outlook
        .broken
        .into_iter()
        .map(|b| Rebuild {
            name: b.name,
            needs: b.needs.into_iter().map(|n| n.dep).collect(),
            used_by: b.used_by,
        })
        .collect();
    Ok((steps, rebuilds))
}

fn said(broken: &Broken, origin: &Origin) -> String {
    let mut causes: Vec<&str> = broken.needs.iter().map(|n| n.cause.as_str()).collect();
    causes.dedup();
    format!(
        "{} {}",
        broken.sentence(),
        origin.advice(&broken.name, &causes)
    )
}

/// Why this outlook has no plan, before the AUR is even asked: a package
/// that is not a foreign one, or a dependency that cannot be taken for
/// granted because something else needs it too.
fn not_ours_to_mend(outlook: &Outlook) -> Option<Vec<String>> {
    let theirs: Vec<String> = outlook
        .broken
        .iter()
        .filter(|b| b.origin != Origin::Foreign)
        .map(|b| said(b, &b.origin))
        .collect();
    if !theirs.is_empty() {
        return Some(theirs);
    }
    let (package, dep) = outlook.masked()?;
    let mut why: Vec<String> = outlook.broken.iter().map(Broken::sentence).collect();
    why.push(format!(
        "{package}, which comes with the update, needs {dep} as well, so the repositories are out \
         of step with each other. That usually clears within a day or two, so try again later."
    ));
    Some(why)
}

/// The error for an update that cannot go in now.
pub fn refusal(why: Vec<String>) -> Error {
    Error::new(format!(
        "The system update cannot be installed now. {} {UNCHANGED}",
        why.join(" ")
    ))
}

/// What the confirm step says about a plan that rebuilds something.
pub fn rebuild_notice(plan: &Plan) -> Option<String> {
    if plan.rebuilds.is_empty() {
        return None;
    }
    let left = Left::new(plan.rebuilds.iter().collect());
    let mut needs: Vec<&str> = Vec::new();
    for need in plan.rebuilds.iter().flat_map(|r| &r.needs) {
        if !needs.contains(&need.as_str()) {
            needs.push(need);
        }
    }
    Some(format!(
        "{} {} built from the AUR and {} libraries this update replaces ({}). The system is \
         updated first, then {} built again from the AUR and installed, which can take several \
         minutes for a large package. Until then {} not work{}.",
        left.names,
        left.pick("was", "were"),
        left.pick("needs", "need"),
        listed(&needs),
        left.pick("it is", "they are"),
        left.pick("it does", "they do"),
        left.users,
    ))
}

/// What a plan that stopped after its system update left behind, or `None`
/// when the update never went in or everything is built. `done` says which
/// steps finished.
pub fn left_behind(plan: &Plan, done: &[bool]) -> Option<String> {
    let finished = || {
        plan.steps
            .iter()
            .zip(done)
            .filter(|(_, done)| **done)
            .map(|(step, _)| step)
    };
    if plan.rebuilds.is_empty() || !finished().any(is_upgrade) {
        return None;
    }
    let installed: Vec<&str> = finished()
        .filter(|s| s.command.program == "pacman")
        .flat_map(|s| &s.command.args)
        .filter_map(|a| allow::parse_built_selector(a))
        .map(|(_, name)| name)
        .collect();
    let left: Vec<&Rebuild> = plan
        .rebuilds
        .iter()
        .filter(|r| !installed.contains(&r.name.as_str()))
        .collect();
    if left.is_empty() {
        return None;
    }
    let left = Left::new(left);
    Some(format!(
        "The system itself is updated. {} {} not built again, and {} not work until {}{}. {} \
         listed under Updates, where Update tries the build again.",
        left.names,
        left.pick("was", "were"),
        left.pick("does", "do"),
        left.pick("it is", "they are"),
        left.users,
        left.pick("It is", "They are"),
    ))
}

/// The packages a sentence is about, as words.
struct Left {
    many: bool,
    names: String,
    /// ", and neither does howdy, which uses it", or nothing.
    users: String,
}

impl Left {
    fn new(packages: Vec<&Rebuild>) -> Left {
        let names: Vec<&str> = packages.iter().map(|r| r.name.as_str()).collect();
        let mut used: Vec<&str> = Vec::new();
        for user in packages.iter().flat_map(|r| &r.used_by) {
            if !used.contains(&user.as_str()) && !names.contains(&user.as_str()) {
                used.push(user);
            }
        }
        let many = names.len() > 1;
        let it = if many { "them" } else { "it" };
        let more = used.len().saturating_sub(NAMED_USERS);
        let users = match used.len() {
            0 => String::new(),
            1 => format!(", and neither does {}, which uses {it}", used[0]),
            _ => {
                let rest = format!("{more} more");
                used.truncate(NAMED_USERS);
                if more > 0 {
                    used.push(&rest);
                }
                format!(", and neither do {}, which use {it}", listed(&used))
            }
        };
        Left {
            many,
            names: listed(&names),
            users,
        }
    }

    fn pick(&self, one: &'static str, many: &'static str) -> &'static str {
        if self.many { many } else { one }
    }
}

#[cfg(test)]
mod tests;
