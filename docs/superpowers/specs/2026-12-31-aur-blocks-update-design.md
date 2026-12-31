# An AUR package never blocks a system update

31 December 2026. Owner's request: "Fix it and make sure it never happens again".

## The failure

A package built from the AUR is linked against the libraries of the day it was built. When a library's
soname changes, the repositories rebuild their own packages and nobody rebuilds that one. pacman then
refuses the whole update:

    :: installing libfoo (2-1) breaks dependency 'libfoo.so=1-64' required by bar

Brokey said only "could not satisfy dependencies", and had no way out: rebuilding `bar` starts with
`pacman -Syu`, which fails for the same reason. So did every install from the repositories.

## What happens now

Every plan that carries `pacman -Syu` is checked while it is planned. The databases Brokey already reads
say which installed packages the upgrade would break.

- **Nothing breaks:** the plan is what it always was.
- **Everything that breaks can be built again from the AUR:** one change. The system is updated with
  `--assume-installed` for exactly the broken dependencies, the broken packages are rebuilt and installed
  straight after it, and then the rest of the plan runs. The confirm step says so before it starts.
- **Something that breaks cannot be rebuilt:** there is no plan. The sentence names the package, what it
  needs and what the choices are. Nothing is changed.

## Parts

| Part | Where | What |
|---|---|---|
| Prediction | `upgrade.rs`, pure, built on both platforms | `outlook()`: installed packages, repositories, what is ignored, what is asked for; answers what breaks |
| Facts | `Source::upgrade_outlook`, `sources/linux/pacman.rs` | hands the databases to `outlook()` |
| Rebuild | `Source::rebuild`, `sources/linux/aur.rs` | the build steps, their order, the reasons it cannot be done |
| Joining | `transaction/plan/rebuild.rs` | runs after batching, on any plan with `-Syu`, whichever source wrote the step |
| Permission | `transaction/allow.rs` | `--assume-installed=name=version`, with `-Syu` only |
| Unseen | `sources/linux/linked.rs` | after an update: programs whose library has moved on without pacman knowing |
| Words | `transaction/diagnose.rs`, `runner.rs` | pacman's own refusal; what a half-finished change left behind |

A source still never runs anything, and the helper's list stays closed.

## Decisions

**The prediction follows libalpm.** `sysupgrade` (replacers first, then the first repository that has the
name), `resolvedeps` (new dependencies are pulled in: by name first, then a provider that is already
installed, then the first provider) and the reverse half of `checkdeps`. A dependency counts as broken
only if it is satisfied now, because pacman ignores one that is already broken. A wrong "it breaks" would
stop an update pacman would have done, so the rules are pacman's and not an approximation.

**It is made from fresh lists.** `pacman -Syu` downloads the lists first, so a prediction from last week's
says little. The pacman source refreshes its own copy (no root) if it has not done so in ten minutes, with
five seconds to do it in. Offline, the lists on disk answer.

**It is joined in the planner, not in each source.** The step comes from the pacman source, the AUR source,
the GitHub source (fuse2) and the setups of Flatpak and snapd. One place after batching covers them all and
the next one too.

**The rebuild comes directly after the update,** before the rest of the plan: anything built later may need
the package. If the plan builds the same base anyway (its AUR update was ticked too), it is built once, in
front.

**`--assume-installed` carries only what a rebuilt package needs.** It holds for the whole transaction. If
a package that arrives with the update needs something the assumption would also cover, pacman would let it
in without it, so then there is no plan. `pacman -U` gets no such option: a rebuilt package that would
break another one is refused by pacman, and by Brokey beforehand when the AUR's record shows it.

**The value is always `name=version`.** For `foo=1` it is the dependency itself. For `foo<2` or a bare
`foo` it is the name with the version installed now, which is what satisfied it.

**What is rebuilt:** the broken package, and other *installed* members of the same package base, because
they are often tied to each other by exact version. Never a member that is not installed. pacman keeps the
install reason when a package is replaced, so none is passed.

**Order:** a package is built after every other package of the change that it needs, also when the need goes
through an installed package that is not being rebuilt (howdy needs face_recognition, which needs dlib).

**The same version is fine.** makepkg writes the new soname into the package, and `pacman -U` installs the
same version again.

**A recipe that has not caught up.** If the AUR's own record asks for a version the updated system will not
have, building it cannot work, and that is said before anything starts. A recipe that merely fails to
compile is only known afterwards; see below.

**makepkg gets `--cleanbuild`,** so a second attempt does not reuse objects from a failed one.

**When a rebuild fails after the update:** the message says the system is updated, which package was not
rebuilt, what uses it and does not work until it is, and that it is listed under Updates. The Updates page
lists an AUR package whose libraries have moved on under it even at the same version, so the way to try
again is there after a restart as well.

**The lists changed in between:** pacman stops before changing anything. Its message is read, and since
`-Syu` had by then fetched the new lists, starting the change again plans the rebuild. The sentence says so.

**Who is to blame** is asked of the databases when it is needed: a package a repository carries is the
repository's to rebuild (wait), one held by `IgnorePkg` is the user's own setting, and the rest were built
from the AUR or by hand.

**`Plan` has a new field, `rebuilds`:** name, what it needed and who uses it. The runner needs it for the
sentence after a failure and the confirm step for the one before. The alternative, guessing it from the
arguments of the steps, would break quietly.

## A library pacman does not know about

Added the same evening, from the same machine. linux-enable-ir-emitter names only `opencv` as a dependency,
so opencv 5.0 to 5.1 blocked nothing, and afterwards the program did not start: `libopencv_highgui.so.500`
was gone. Nothing in pacman's databases says so; the program itself does.

`sources/linux/linked.rs` reads the `NEEDED` entries of the programs of every package built on this machine,
without running anything. When a system update has finished, the packages it finds are named in the closing
message, and the Updates page lists them ("Has to be built again: it needs ..."), where Update builds them
again.

**Brokey checks by itself** and does not read the lines of CachyOS' rebuild-detector hook. The hook is not on
every Arch machine, the Updates page has to know after a restart as well, and the hook uses `ldd`, which also
names applications that bring their own libraries (plex-desktop).

**A library counts as gone only if** it is in neither `/usr/lib` nor `/usr/lib32`, no installed package has a
file of that name anywhere, another version of it is in those folders, and that version was installed after
the package was built. The third clears a plug-in for something never installed, the fourth a package that
would come out of another build just the same.

**Left out** are packages that were packed and not built here, since building them again changes nothing:
`-bin` packages, and any that brings its own copy of a library the system has too. The second rule is what
clears plex-desktop. It carries its own Qt, and one plug-in of that Qt asks for a `libtiff.so.5` that neither
it nor the system has, so looking for the library among its own files was not enough. On the machine this
comes from, 14 packages are not from a repository, and the check names linux-enable-ir-emitter alone.

**It comes afterwards, not before.** The new library's soname is not in the package lists, so the plan cannot
foresee it.

## Not done

- Two rebuilt packages where the second is tied to the *old* soname of the first, and the first gets a new
  soname from its own update. pacman refuses the first one's install, the message names both, and the
  system is updated by then. It cannot be known beforehand and needs a wider option than is wanted.
- `Usage =` lines in `pacman.conf` are not read.
- chwd installs drivers with its own call to pacman, which does not pass through a plan step of ours.
