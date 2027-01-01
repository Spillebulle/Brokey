# Windows support: design

Dated 2026-09-19. What Brokey on Windows is, which sources it reads, how it
elevates, what changes in `brokey-core`, and what was rejected.

This is the first of two specs. It covers the platform port: sources,
privilege, metadata, the page, packaging. The deep uninstall (leftover files,
registry residue, force delete, undo) is a second spec written after this one
lands, because it needs the Add/Remove Programs source and the elevated helper
that this spec puts in place. Where a decision here exists to make that second
spec possible, it says so.

`docs/architecture.md` is still the design for the whole application. This
spec extends it and supersedes its "Targets" row. Nothing in it re-litigates a
rule that holds on both platforms.

## What it is for

The same sentence as the Linux side, on a different machine: one search across
every place a Windows machine gets software, one install flow, one updates
page, and an application that keeps itself up to date through the same
machinery. A Windows machine gets software from winget, the Microsoft Store,
Chocolatey, Scoop, GitHub releases, and from installers downloaded and run by
hand, which is the largest category and the one no package manager records.

The reference machine is Windows 11 Pro 26H1, build 28120.2738, x86-64. Unlike the Linux
development machine it can open the window, because Tauri on Windows is
WebView2 and needs no `webkit2gtk-4.1`. The page can be developed against the
real backend for the first time rather than against `mock.ts`.

## Decisions

| | |
|---|---|
| Shape | One workspace, one library. `sources/windows/` beside `sources/linux/`, selected by `#[cfg]`. No second repository, no fork |
| Targets | Linux x86-64 and ARM64, **and Windows x86-64 and ARM64**. Supersedes the "Targets" row of `docs/architecture.md` |
| Sources | winget, Add/Remove Programs, Chocolatey, Scoop, Microsoft Store and MSIX, GitHub releases, Windows optional features |
| Privilege | The window never elevates. `brokey-helper.exe` is elevated per plan through `ShellExecuteEx` with `runas`, and the Plan and its Events travel over two named pipes, one per direction, because that call cannot redirect standard streams |
| Scope preference | Per-user wherever a source offers it, so the common install raises no prompt at all. Elevation only when the package forces it, and the confirm dialog says which package did |
| Package databases | Read directly, in pure Rust, as on Linux: winget's pre-indexed SQLite index, Chocolatey's `.nuspec` files, Scoop's bucket JSON, the uninstall registry. No shelling out to a tool to ask it what it knows |
| Metadata | No AppStream on Windows. A ladder ending in a Flathub AppStream lookup matched by name, carrying `confidence < 1` and labelled in the interface |
| Bundler | MSI through the Tauri bundler, then a winget manifest, a Scoop manifest and a Chocolatey package |
| Licence, hue, id | Unchanged: GPL-3.0-or-later, hue 300, `io.github.spillebulle.brokey` |

## The shape

### What splits and what does not

`brokey-core` stays one library. Three groups:

**Untouched, platform neutral.** `model.rs`, `group.rs`, `transaction/plan.rs`,
`updates.rs`, `http.rs`, `appstream/`. That these need no change is the
measure of whether the original boundaries were drawn correctly. If any of
them acquires a `#[cfg]`, the boundary was wrong and the fix belongs there
rather than in a conditional.

**Split by platform.** `system.rs`, `launch.rs`, `transaction/runner.rs`,
`transaction/allow.rs`, `selfupdate/install.rs`, and `vercmp.rs`, which becomes
`version/` with a comparator per family.

**New.** `sources/windows/`: `winget.rs`, `arp.rs`, `choco.rs`, `scoop.rs`,
`msix.rs`, `features.rs`. The nine existing sources move to `sources/linux/`,
which is a file move and a `mod` list, not a rewrite.

### SourceKind keeps every variant on both platforms

Only `sources::all()` is `#[cfg]`-selected. The enum itself carries Pacman,
Aur, Flatpak, Snap, Apt, Dnf, Github, Fwupd, Chwd, Winget, Arp, Choco, Scoop,
Msix and Features on every build.

This is deliberate and is the one place a conditional would have been cheaper.
If the enum shrank per platform, the serde words and `frontend/src/types.ts`
would differ per build, and `crates/brokey/tests/contract.rs` could only ever
check the half it was compiled for. That is the exact failure that shipped a
self-update button in 0.1.0 that never appeared: two sides spelling a tag
differently, each testing its own. `contract.rs` checks every variant on
either platform in one run.

### SystemInfo gains a platform field

`SystemInfo` keeps its shape so `types.ts` stays stable, and gains one field:

```rust
pub enum Platform { Linux, Windows }
```

On Windows it is filled from `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion`:
`distro_id` is `"windows"`, `distro_like` is empty, and `pretty_name` is the
edition, the display version and the build, as in
`Windows 11 Pro 26H1 (build 28120.2738)`. The page needs the field because the
nav swaps one item and the status bar names the machine differently; it must
not infer the platform from which sources happen to be present.

**`ProductName` in that key is not to be trusted and is never read.** On the
reference machine, which is Windows 11, it says `Windows 10 Pro`. Microsoft
never updated it, and a great deal of software reports the wrong operating
system because of it. The version is decided from `CurrentBuild`, where 22000
and above is Windows 11, and the name is composed from `EditionID`,
`DisplayVersion` and `CurrentBuild` with `UBR`. This has a fixture and a test,
because it is the kind of thing that looks like a one-line registry read and
is wrong on every machine.

### The sources

Each answers `status()` with a reason when it cannot work, as on Linux. None
of them runs anything: `plan()` returns steps and the Runner executes them.

**winget.** The primary source. Search reads the pre-indexed database that
Microsoft publishes at `https://cdn.winget.microsoft.com/cache`, which Brokey
fetches and caches itself rather than relying on winget having refreshed its
own copy. `source.msix` is 20.5 MB and `source2.msix` is 3.6 MB; both are
plain zip archives wrapping a SQLite `index.db`. Brokey reads `source2.msix`.
Opening both settled what the smaller one is: not a delta but a complete index
in a newer schema, carrying the same 14,896 packages in an 8.4 MB database
where the older one needs 42 MB. `metadata` in each names its own
`majorVersion`, 2 against 1, and that is what the reader checks before
trusting a schema.

Its `packages` table is flat: `id`, `name`, `moniker`, `latest_version` and an
optional ARP version range, one row per package. Side tables map a package's
rowid to its product codes, upgrade codes, normalised names, normalised
publishers and tags. `productcodes2` is the exact join to Add/Remove Programs
that the grouping section below leans on, and it has two properties worth
writing down because neither is guessable: the codes are stored lower-case,
and not all of them are GUIDs. `7-zip` and `notepad++` sit there beside
`{23170f69-40c1-2701-1604-000001000000}`, because the column holds whatever
the uninstall key is named. So the join folds case on both sides and must
never assume a GUID.

Reading the index rather than parsing `winget search` output is the same
decision as reading the pacman sync tarball rather than parsing `pacman -Ss`,
for the same reasons: it is faster, it is not a human-readable format that can
be reformatted under us, and it works when the tool is missing. That last
point matters: it makes winget `searchable` on a machine that does not have
it, which is the rule Flatpak and Snap already follow.

Install, remove and update are `winget.exe` steps, with `--scope user` where
the manifest permits it, and `--silent --accept-package-agreements
--accept-source-agreements` throughout.

**Add/Remove Programs.** The three uninstall keys, `HKLM`, `HKLM\WOW6432Node`
and `HKCU`. This source answers `installed()` and `plan(Remove)` only: the
registry records what is on the machine and has no notion of a newer version,
so it never searches and never reports an update. It exists because most
Windows software belongs to no package manager, and because the second spec
operates entirely on what it returns.

Its filter is load-bearing rather than cosmetic. On the reference machine, of
343 keys, 317 carry a `DisplayName` and 160 of those are `SystemComponent=1`:
runtimes and redistributables that Settings itself hides. The source drops
`SystemComponent`, entries with a `ParentKeyName`, and `ReleaseType` values of
`Security Update`, `Update` and `Hotfix`, leaving roughly 157 applications.
Like `group.rs`, this is a pure function of a set of registry values, so it is
tested against an exported hive checked into fixtures, and a heuristic added
to it means a fixture where it fires and one where it must not.

**Chocolatey.** Installed state from `C:\ProgramData\chocolatey\lib\<id>\<id>.nuspec`,
which is XML and parses with the `quick-xml` already in the workspace. Search
against the community OData feed. Install, remove and update are `choco` steps.

**Scoop.** Buckets are JSON manifests on disk under `~/scoop/buckets`;
installed applications are directories under `~/scoop/apps` with a
`manifest.json` and a `current` junction. Never elevates, ever. When scoop is
absent, search fetches the bucket JSON from GitHub directly.

**Microsoft Store and MSIX.** Installed applications from the Appx state,
removal through the Appx API, and installation through winget's `msstore`
source, so the source depends on winget being present. The only Windows source
carrying real icons and screenshots, which the metadata ladder below leans on.
Built as `sources/windows/msix.rs`; "The Store and MSIX source, as built"
below records what reading the real Appx state changed.

**GitHub releases.** The existing source. Its asset selection learns Windows:
prefer `.msi`, then `-setup.exe` or `-installer.exe`, then a bare `.exe`, then
a `.zip` treated as portable and unpacked into the user's local application
directory. Architecture matching gains `x64`, `amd64`, `arm64` and `win`.

*Built 2026-11-23; what was settled in building it.* The source moved from
`sources/linux/github.rs` to `sources/github/`, which is not under either
platform: `mod.rs` holds the API, the cache, the install record and the
version order of updates, and `linux.rs` and `windows.rs` each hold one
platform's asset choice and steps. Both halves are pure and compiled on
both platforms, and the source picks between them by `SystemInfo::platform`
rather than by `#[cfg]`, so each platform's choice and plans are tested on
the other. `sources::linux::github` stays as a re-export.

- **Choice.** A build that runs natively, or whose name does not say,
  comes before one that would run through emulation (32-bit on x64; x64,
  then 32-bit, on ARM64), and then the kind decides: `.msi`, an `.exe`
  whose name says setup or installer, a bare `.exe`, a `.zip`. A zip has to
  carry `win`, `windows`, `win32` or `win64` as a word of its name, because
  `KeePassXC-2.8.0-x64.zip` says nothing about which system it is for, and
  `darwin` contains `win`. Fixtures: KeePassXC (MSI), Heroic (installer),
  neovim (zip), yt-dlp (bare program), all real release JSON.
- **A bare `.exe` is the application, not an installer.** The spec listed
  it after the installers without saying which it was. On GitHub it is
  almost always a single-file program (yt-dlp, electron-builder's
  `portable` target), so it is copied, never run, into the same per-user
  folder a zip is unpacked into: `%LOCALAPPDATA%\Programs\Brokey\<owner>\<repo>`.
  That folder is written into the install record (`path`) once the install
  worked, because nothing else on the machine knows where it is.
- **No GitHub step goes to the helper.** An elevated `msiexec /i` on a
  file in the user's own cache would install whatever an unprivileged
  process put there after the checksum was taken, which is the hole the
  closed list's "program this process cannot replace" rule exists to
  close. So `msiexec /i <file> /passive /norestart` runs as the user, and a
  per-machine package gets its consent prompt from Windows Installer
  itself, naming the package. `/passive` and not `/qn`, because an
  unelevated `/qn` cannot show that prompt and fails. 3010 is reported as
  done with a restart owed.
- **An installer is run interactively.** The silent switch depends on what
  built it (NSIS, Inno Setup, WiX, Squirrel), and the file name does not
  say, so no switch is guessed. It is started through `Start-Process`,
  which goes through the shell and so honours a manifest that asks for
  Administrator; started directly, such an installer fails with "the
  requested operation requires elevation".
- **Unpacking is `tar.exe`** from the system directory, which refuses a
  member whose path climbs out with `..` and strips a drive letter, both
  measured on the reference machine. An update unpacks over the folder so a
  portable application's settings beside it survive.
- **Removal.** An MSI is removed with the package it was installed from,
  kept in `<cache>\downloads\<owner>\<repo>` for that, 1605 counting as
  already removed; a portable application is its folder. What a
  publisher's installer put on the machine is left to its Add/Remove
  Programs entry, and the sentence says so.
- **Checksums.** Every download whose asset carries GitHub's `sha256`
  digest is checked with `Get-FileHash` before anything else touches it,
  and deleted if it does not match. An asset uploaded before GitHub
  computed digests (June 2025) has none, and is installed unchecked, as on
  Linux.

**Windows optional features.** Hyper-V, WSL, the OpenSSH client, .NET
Framework 3.5, Windows Sandbox: software already on the machine that is
switched on rather than downloaded. Enabling and disabling are steps through
the helper. It takes the nav slot the Drivers page occupies on Linux, because
`chwd` and `fwupd` have no meaning here and Windows Update manages drivers
itself.

*As built, listing is not DISM.* This spec planned a read-only
`DISM /Online /Get-Features` query, the shape `fwupd.rs` has for `fwupdmgr`.
Measured on the reference machine, DISM refuses every `/Online` query from a
process that is not elevated (error 740), and the window never is, so the
plan could not work without elevating to read, which the closed list exists
to prevent. `sources/windows/features.rs` asks WMI's `Win32_OptionalFeature`
class through COM instead: documented, answered for a standard user, the same
names DISM uses plus a caption a person can read, and no tool output to parse
at all. The registry under `Component Based Servicing\Notifications\
OptionalFeatures` was the other candidate and was rejected: undocumented, no
captions, and 114 features where WMI listed 126. The OpenSSH client and server
are capabilities, not features, which WMI does not list and DISM again only
answers elevated; their state is read from the servicing stack's package
records (`CurrentState` under `Component Based Servicing\Packages`), and only
those two capabilities are offered. The fixture is WMI's answer on the
reference machine, captured as JSON.

Changing one is `dism.exe` from the system directory with
`/English /Online /Enable-Feature /FeatureName:<id> /All /NoRestart` (or
`/Disable-Feature`, `/Add-Capability`, `/Remove-Capability`). The closed list
admits exactly that `dism.exe` and rebuilds the command from its id, as it does
for winget and Chocolatey, and an id that could be read as an option builds
nothing. `/NoRestart` always: DISM then exits 3010 when the change needs a
restart, the helper reports that step as a success carrying a sentence, and the
runner says it again at the end of the plan. A 3010 from any other source is
still a failure. The page draws the well-known features first (WSL, Virtual
Machine Platform, Hyper-V, Windows Sandbox, Windows Hypervisor Platform, .NET
Framework 3.5, OpenSSH client and server), then every other feature with a
filter; search finds only the well-known ones, and the Installed page lists
none of them.

### Grouping has a stronger key on Windows than on Linux

`group.rs` does not change. What changes is the quality of what it is given.

On Linux the join key is the AppStream component id where both sides have one,
and a normalised name match with a confidence score where they do not. On
Windows there is a genuinely strong key: winget manifests carry
`AppsAndFeaturesEntries`, holding the MSI `ProductCode`, the `UpgradeCode` and
the ARP `DisplayName`. This is how `winget list` reports an available upgrade
for software installed outside winget, and it is exact rather than heuristic.
204 of the reference machine's 317 keys are ProductCode-shaped GUIDs.

So the Windows ladder is: ProductCode or UpgradeCode, then `DisplayName` plus
`Publisher` normalised, then name similarity. Only the last rung produces
`confidence < 1`, so Windows results are less speculatively grouped than Linux
ones, not more. The rule that grouping never lies is unchanged: an edition
joined by name still says "matched by name" in `text-dim`, and can still be
split from the detail page.

### Metadata and icons

Windows has no AppStream and nothing equivalent. winget manifests carry a
name, publisher, description, tags and a homepage, and an `Icons` field that
exists in the schema and is almost never filled in. Chocolatey's `.nuspec` has
an `iconUrl` that is often a dead link. Scoop manifests have a description and
nothing more. Only the Store catalogue carries real artwork.

Installed applications are the exception and need no help: the `DisplayIcon`
value in an uninstall key points at an `.exe` or `.ico`, optionally with a
resource index, and a genuine icon is extracted from it. The Installed page
therefore looks correct with no network at all.

Search results use a ladder, first match wins:

1. The Store catalogue, for anything it knows.
2. winget's `Icons`, then Chocolatey's `iconUrl`.
3. The extracted icon, when the application is already installed.
4. A Flathub AppStream lookup for the same application, matched by name.
5. The `control` block with the first letter, as specified in §7.

Rung 4 is the one that needs a rule. Firefox, GIMP, VLC and Blender are the
same software on both platforms, and Brokey already has the AppStream parser
and the Flathub client, so the artwork is free. It is also a guess. An icon
obtained that way carries the same `confidence < 1` that a name-matched
edition carries, and the detail page says "artwork matched by name" in
`text-dim` beside it. Never presented as certain.

**Screenshots are not taken from rung 4 in v1.** An icon matched to the wrong
application is a small wrongness; a screenshot gallery of the wrong
application is a large one. Screenshots come from the Store catalogue or from
nowhere until the match confidence has been measured against real data.

### Privilege

The window never elevates. That invariant is unchanged and is the reason the
rest of this section is as involved as it is.

`brokey-helper.exe` is a separate executable, as on Linux, reading one JSON
Plan, validating it against a closed list, running it, and streaming one JSON
Event per line. What changes is only how it is started and how it is spoken to.

Elevation on Windows is `ShellExecuteEx` with the `runas` verb. That call
**cannot redirect standard streams**, and `CreateProcess`, which can, cannot
elevate. So before elevating, the unelevated side creates two named pipes
whose DACL admits the current user and the Administrators group and nobody
else, passes the base name they are both derived from as a command-line
argument, and waits for the helper to connect to both. The Plan goes down one
and Events come back up the other. From `runner.rs`'s point of view the
contract is unchanged: it holds a writer and a line reader, and `CANCEL_LINE`
still stops the helper between steps.

One pipe per direction rather than one duplex pipe, because a Windows handle
created without `FILE_FLAG_OVERLAPPED` is synchronous and the I/O manager
serialises every operation on such a file object, `try_clone` included: the
runner reads Events from the moment the helper starts, so on one pipe the
write of the Plan would queue behind a read that cannot finish until the Plan
has arrived, and both sides would wait for ever. This is what Linux already
has in `pkexec`'s stdin and stdout.

The running-state copy is still Linux-worded and has to change with this
section. `FlowDialog.tsx` already says Administrator on Windows, because a
Remove opens it with a real plan preview before anything runs. `ActivityPanel.tsx`
and `Shell.tsx` still say "Waiting for your password" and "Enter your password
in the system dialog", and are unreachable there only because no plan can run
on Windows yet: `commands.rs` refuses one, `transaction::runner` is
`#[cfg(unix)]`, and the helper exits on Windows. The moment this section is
built those three sentences become reachable and wrong, so they change with it.

`allow.rs` gains a second closed list, cfg-selected, with the same test that
the helper refuses anything not on it.

There is no equivalent of polkit's `auth_admin_keep`, so an elevation cannot
be held across processes. The Linux rule, one helper run per maximal stretch
of consecutive root steps, is kept as written, and each stretch costs one UAC
prompt. Two consequences, both handled by machinery that already exists: the
confirm dialog says how many times permission will be asked when a plan has
more than one stretch, and `Event::AuthRequired` is emitted before each, so
the window can say what it is waiting for while the secure desktop is up
rather than appearing to have hung.

Per-user first is what keeps that count at zero in the common case. Scoop
never elevates, winget takes `--scope user` where the manifest allows it, and
Chocolatey can install to a user directory for some packages. A plan that must
elevate names the package that forced it.

### Setting a manager up from inside Brokey

Every Windows source that can be absent implements `Source::setup`, and the
planner expands `Op::Setup` through it with no new machinery, exactly as it
does for Flatpak and snapd today. An absent manager is `searchable`, so its
results sit beside everything else, and installing one of them sets the tool
up first in the same plan, with the confirm dialog saying so in one sentence.

| Source | Searchable without its tool | Setup | Elevates |
|---|---|---|---|
| winget | Yes, Brokey reads the CDN index itself | The App Installer `.msixbundle` and its dependency bundle, through `Add-AppxPackage` | No, per-user |
| Chocolatey | Yes, the community OData feed | `chocolatey.nupkg`, extracted to `C:\ProgramData\chocolatey`, then its bundled install script | Yes |
| Scoop | Yes, bucket JSON from GitHub | The pinned installer script, into `~/scoop` | No, per-user |
| Store and MSIX | Yes, the Store catalogue | Nothing of its own: `Op::Setup { winget }` first | No |
| Add/Remove Programs, Features | Always present | None | |

Two things follow. **Store's setup chains through winget's**: its `setup().ops`
carries `Op::Setup { Winget }` and its own steps come after, which is
structurally what Snap already does when it installs snapd through the
distribution's source before enabling its socket. The planner handles it
unchanged, because plan steps already keep the order of the operations that
produced them. And **only Chocolatey's bootstrap needs Administrator**, which
is what makes per-user-first worth having.

The part that is not a straight port is trust. On Linux, setting Flatpak up is
`pacman -S flatpak`, and the distribution's signature check is the
verification; Brokey gets it for free. The documented install for both
Chocolatey and Scoop is a script piped from a URL into a shell, elevated in
Chocolatey's case, which is the thing a closed list exists to prevent. So this
spec adds one invariant, stated in full below: nothing downloaded is run
before it is verified.

It is enforceable for all three. Microsoft publishes a 64-byte `.txt` beside
`Microsoft.DesktopAppInstaller_8wekyb3d8bbwe.msixbundle` in each `winget-cli`
release, and it is the bundle's SHA-256. Chocolatey's `choco.exe`, once the
`.nupkg` is extracted, is Authenticode-signed by Chocolatey Software, Inc.
Scoop's installer is pinned to a specific commit of `ScoopInstaller/Install`
rather than fetched through the redirecting `get.scoop.sh`. The helper's
closed list then allows a script at a path inside a directory Brokey controls
and only Administrators can write, which is a smaller grant than the four
command spellings the Linux list already carries.

### Launching an installed application

The Linux invariant is that `Source::launcher` finds the desktop entry in the
package's own file list and never parses `Exec`. Its Windows counterpart is
that Brokey launches the shortcut the installer created and never guesses the
binary.

`launcher` resolves, in order: a `.lnk` under the machine or user Start Menu
whose target lies inside the application's install directory; for an MSIX
package, `shell:AppsFolder\<AUMID>`; for Scoop, the shim in `~/scoop/shims`.
`DisplayIcon` is used for the icon and never as the launch target, because it
frequently points at an uninstaller or a resource-only file. Nothing found
means no button, as on Linux.

As built (`sources/windows/shortcut.rs`, `launch.rs`):

- **The `.lnk` is read by Brokey**, from the documented Shell Link format,
  not through `IShellLinkW`: no COM apartment, and the reader is a pure
  function tested against shortcuts copied off the reference machine (their
  tracker blocks zeroed) and against links built field by field. The target
  comes from the link information, Unicode copy first, or from the
  environment variable block expanded against the environment; a shortcut
  to a shell folder, a URL or an MSI advertised shortcut names no file and
  is skipped. The arguments are read too.
- **The uninstaller's own shortcut is never the answer.** It lies inside the
  install directory by construction. A shortcut is the uninstaller when it
  starts the uninstall entry's program with the same arguments (Squirrel
  applications start through `Update.exe --processStart`, beside the
  uninstall's `Update.exe --uninstall`), or when its program is named like
  one (`unins000.exe`, `uninst.exe`, `tesseract-uninstall.exe`; not
  `IObitUninstaller.exe`). Only a shortcut to an `.exe` counts, so a ReadMe
  or a help file is never opened.
- **A directory too wide to name an application is refused**: a drive root,
  anything under the Windows directory, and the folders applications go
  *under* (`Program Files`, `ProgramData`, a profile, `AppData\Local`,
  `AppData\Local\Programs`). An uninstaller in a folder of its own named
  `uninstall` (Zoom's) looks one level up. An `msiexec` uninstaller still
  supplies no directory, so an MSI entry is found through `InstallLocation`.
- **Several fit**: the shortcut named like the application first, then the
  one nearest the top of the Start Menu, then by path.
- **winget** opens the shortcut of the uninstall entry it was joined to,
  through the same `match_entry`, from the catalogue already on disk.
  **Chocolatey** looks in the package's own `lib\<id>` and in the install
  directory of each key in Chocolatey's `.registry` snapshot for that
  version, which names exactly the uninstall keys the package's installer
  added. **Scoop** takes a shortcut into `apps\<name>` first and otherwise
  the shim of the first `bin` whose `.shim` names a windowed program; a
  console tool's shim would flash a terminal, so a command-line tool has no
  button, as on Linux. **MSIX** answers `Launch::AppsFolder` built through
  `launch::apps_folder`, which refuses anything not shaped like
  `PackageFamilyName!AppId`.
- **Starting it** hands the `.lnk`, the shim or `shell:AppsFolder\<AUMID>`
  to `explorer.exe` from the Windows directory the kernel reports.
  Explorer passes it to the running shell, which starts it at the user's
  own level even when Brokey was started elevated (the MSI's Start Brokey
  tickbox from an administrator console); `ShellExecuteW` would carry the
  elevation along. Explorer's exit code says nothing, so a shortcut that
  has gone is caught before it is handed over.
- The Start Menu, and winget's join, are read at most once every five
  seconds, because the page asks about every installed application in one
  burst.

The install directory is not read from `InstallLocation`. **221 of the
reference machine's 317 entries leave it empty**, including every NSIS-built
application on the box, so it is derived from the directory of the
uninstaller named in `UninstallString`, and `InstallLocation` is used only to
confirm it. The second spec depends on this being right, and this is where it
is established and tested.

### Removal, and the number that shapes it

`plan(Remove)` for an Add/Remove Programs entry takes the first of three
routes that applies: `QuietUninstallString` where there is one;
`msiexec /x {ProductCode} /qn` where the key is named by an MSI ProductCode;
and otherwise `UninstallString`, which opens the publisher's own uninstaller.

The two silent routes have to be counted together, and they overlap much less
than either suggests alone. 64 of the reference machine's 317 entries carry a
`QuietUninstallString` and 204 are named by an MSI ProductCode GUID; 23 are
both, so between them the two routes cover 64 + 204 - 23 = **245, leaving 72
that cannot be removed silently**. Roughly a quarter of the machine needs a
window the user clicks through, not most of it.

The arithmetic is spelt out because the `QuietUninstallString` count invites
the wrong subtraction. 253 entries lack a quiet string, and it is tempting to
read the 23 as the overlap with that figure rather than with its complement,
which would give 87 silent instead of 245. The 23 are the entries that have a
quiet string *and* a ProductCode.

That is better news than the `QuietUninstallString` count alone implies, and
it is why the route is a ladder rather than a single value. 72 entries is
still enough that the interface has to tell the truth about them: the confirm
dialog says the publisher's own uninstaller will open, and the activity panel
shows a step waiting on a window rather than a progress rail. This needs no
new event type, because `Event::Progress` with `fraction: None` and a sentence
is exactly the honest progress case §7.18 already specifies.

Those 72 are also the strongest argument for the second spec. An uninstaller
Brokey cannot drive is an uninstaller whose thoroughness Brokey cannot vouch
for, which is the gap a leftover scan exists to close.

### Self-update

`selfupdate::install::detect` stays a pure function of a probe and gains
Windows arms: installed by winget, by Scoop, by Chocolatey, as an MSI with a
ProductCode in the uninstall keys, or as a portable executable beside a
writable directory. Each maps to one remedy, and `selfupdate/tests` asserts
the impossible sentences never appear, as it does for the Linux arms.

(Changed on 2027-01-01.) A copy installed by the MSI updates itself: Brokey
downloads the setup executable of the new version, compares it with the size
and the SHA-256 GitHub reports, closes, and that setup executable installs the
MSI inside it and starts the new Brokey. `CLAUDE.md` says how starting it is
held narrow, and the screens are `STYLE-GUIDE.md` §18.5's.

### Packaging

Two assets per architecture, the same pair Muster and Umber publish, built by
the same machinery and for the same reasons.

**`brokey-<version>-<arch>.msi`**, from a hand-written
`packaging/windows/brokey.wxs` built by WiX 5 directly rather than by Tauri's
bundler. The bundler's default MSI carries no branding and its WiX 3 template
is not the one the siblings use; `wix build` with `WixToolset.UI.wixext` is,
and it takes the installer's banner and dialog artwork, its licence page and
its exit-dialog "Start Brokey" checkbox from files this repository owns. The
artwork is generated from the palette by `tools/make-art.py`, the way the
icons already are, so a change to `--accent-h` in `tokens.css` and a rerun of
the script cannot disagree with the application they install.

**`brokey-setup-<version>-<arch>.exe`**, the application binary with that MSI
concatenated onto it and a footer giving the payload's length. On a
double-click the binary sees that it carries a payload and shows Brokey's own
window rather than Windows Installer's, running `msiexec` silently underneath.
This is `update::payload` and `make-setup` in both siblings, and the format is
ported rather than reinvented.

That window is the one place Brokey cannot follow the siblings directly. Both
of them draw it with the toolkit the application already uses; Brokey's window
is a WebView, and an installer that needs WebView2 in order to paint depends
on the machine already having a component it may be there to deliver. So the
setup executable draws a small Win32 window of its own, in the palette's
colours, with a hairline, one primary button and an empty progress track while
`msiexec` runs. Umber set this precedent for the same reason: its installer
runs before wgpu exists and its splash has to paint without a GPU.

MSI rather than NSIS, for a reason this spec turned up: an MSI gets a
ProductCode in the uninstall keys, so Brokey lands among the 245 applications
on the reference machine that can be removed silently and cleanly rather than
among the 72 that cannot. Shipping a store that leaves behind the kind of mess
its second feature exists to clean up would be indefensible.

Both assets are published. The setup executable is how a person installs
Brokey; the MSI stays available for a silent or scripted install, and is what
a winget manifest submitted to `microsoft/winget-pkgs`, a Scoop manifest and a
Chocolatey package would each point at. That is the Windows mirror of what the
sibling `Packages` repository does for apt and rpm, and it means Brokey is
distributed by the managers it brokers.

### The page

Small changes, which is the point of having drawn the boundaries properly.
Nav swaps Drivers for Features. The status bar names the Windows edition and
build rather than the distribution. Source badges gain "winget", "Chocolatey",
"Scoop", "Store", "Features" and "Installed", still neutral, still never a
colour per source. The confirm dialog gains the two sentences described above,
about how many times permission is needed and about an uninstaller that opens
its own window. No new component, no new token, no new page.

## Rules this settles

- **The window never elevates**, on either platform. On Windows a privileged
  step is an entry in the helper's Windows closed list with a test, and
  `ShellExecuteEx` with `runas` is called in exactly one place, the same place
  `pkexec` is called on Linux.
- **Nothing Brokey downloaded is run before it is verified.** A bootstrap is a
  file Brokey fetched, whose SHA-256 or Authenticode signature it checked,
  executed from a directory only Administrators can write. Never a script
  piped from a URL into a shell. This is the Windows counterpart of the
  signature check a distribution's package manager performs for free.
- **Per-user before elevated.** Where a source can install for this user
  alone, it does, and a plan that must elevate names the package that forced
  it and says how many times permission will be asked.
- **A source still never runs anything.** The WMI feature query and the
  OData and catalogue queries are read-only questions, the shape `fwupd.rs`
  already uses. Everything that changes the machine is a Step.
- **`SourceKind` is whole on both platforms**, so the page's types are checked
  against every variant in one run.
- **The install directory is derived from the uninstaller's path**, never
  taken on faith from `InstallLocation`.
- **Removal tells the truth about what it can and cannot do silently.**
- **Artwork matched across platforms is marked as matched**, with the same
  confidence rule and the same `text-dim` label that a name-matched edition
  carries. Screenshots are never matched that way in v1.
- Everything else in `CLAUDE.md` holds unchanged: honest progress, a source
  that says why it cannot work, grouping as a pure function, British spelling
  and sentence case, no accent background for selection, no raw hex.

## Testing

The fixture discipline survives intact and gets easier, because every Windows
source reads a file format rather than a tool's output. Into
`crates/brokey-core/tests/fixtures/windows/`: a small winget `index.db`, a
Chocolatey `lib` tree of `.nuspec` files, a Scoop bucket and `apps` directory,
an exported uninstall hive, and DISM feature output. Every parser stays a pure
function tested against them, and `cargo test --workspace` still needs no
network and no Administrator.

Three additions beyond ports of existing tests:

- The helper refuses a bootstrap script at a path outside its cache directory,
  and refuses a Plan whose steps are not on the Windows closed list.
- `contract.rs` checks both platforms' `SourceKind` words against `types.ts`.
- The ARP filter has a fixture where each heuristic fires and one where it
  must not, as `group.rs` requires of its own.

CI gains a `windows-latest` job running the same three commands. Live tests
stay `#[ignore]` and named `live_*`.

## Metadata and icons, measured

**Added 2026-09-20, after the installer shipped.** The section above was
written from documentation. Everything below was measured on a real Windows 11
machine with 159 Add/Remove Programs applications and 85 Appx packages, and it
supersedes the ladder above where the two disagree.

### Why no icon appears today, which is two faults and not one

`arp.rs` already reads `DisplayIcon` and already returns a `Picture::File`.
Nothing renders. Both reasons had to be found before either mattered.

The first is the asset protocol scope in `crates/brokey/tauri.conf.json`. It
lists ten globs, nine of them Linux paths and the tenth `$CACHE/**`. A picture
at `C:\Program Files\...` is outside every one of them, so the protocol
refuses the request before any decoding is attempted. This is not a bug to fix
by widening the scope: a scope covering `C:\Program Files\**` would let the
page read any file it could name under it. `$CACHE/**` is already in the list,
and that is where extracted icons belong.

The second is that most of those paths are not pictures. Of 112 entries
carrying a `DisplayIcon`, 83 point at an `.exe` and 4 at a `.dll`; 25 point at
an `.ico`. A WebView renders the `.ico` and can do nothing with the other 87.

A third fault sits in the parser. 52 of the 112 values carry a resource index,
and `icon()` discards it, on a comment saying the page asks the shell for the
picture. Nothing asks the shell for anything. Both forms occur on the
reference machine: `OneDrive.App.exe",1` is the second icon group in order,
and `OneDriveSetup.exe,-101` is resource id 101. Dropping the index gives the
wrong icon for nearly half the entries that have one.

### Extraction is byte-shuffling, and therefore testable on Linux

An icon lives in a PE as one `RT_GROUP_ICON` resource naming several `RT_ICON`
resources. An `.ico` file on disk is the same directory in a slightly wider
form. Turning one into the other copies the image bytes untouched and rewrites
a 14-byte directory entry into a 16-byte one. No image is decoded, no image is
encoded, and no Windows API is called: the resource directory is walked from
the file's own bytes.

That settles the platform question the same way `arp`'s filter did. The
extractor is a pure function from a byte slice and an index to an `.ico` byte
vector, so it is tested against checked-in fixtures on both platforms, and CI
compiles and runs it on Linux.

Verified against four real binaries before this was written: a 64-bit PE with
a positive index, a 32-bit PE, a negative resource id, and a group mixing
PNG-compressed 256×256 frames with 32-bit DIB frames. All four produced files
that load as images.

**Brokey therefore writes an `.ico`, not a PNG.** WebView2 renders `.ico`, the
reassembly needs no decoder, and the workspace gains no image dependency.

### The Store catalogue is never searched by name

The ladder above puts the Store catalogue first for anything it knows, matched
by name, with the detail page saying "artwork matched by name". Fifteen real
application names were put to the Store's `manifestSearch` endpoint to measure
that. Six matched nothing. Three matched a **different application**: Git
returned GitHub Copilot App, Vortex returned Vortex Torrent Downloader, and
Steam returned SteamGridDB for Xbox.

A ladder rung that is wrong one time in five, silently, and draws the wrong
publisher's logo beside the right application's name, is worse than an empty
control block. The confidence marking the spec offers does not save it: a user
reading "Steam" beside SteamGridDB's artwork has been told something false in
the largest type on the page.

**So rung 1 and rung 4 are both struck.** The Store catalogue is consulted
only through an exact key, and artwork is never matched by name. The rules
that replace them:

1. The application's own icon, extracted from `DisplayIcon`. Exact, local,
   needs no network, and covers the Installed page on its own.
2. For an Appx package, the `<Logo>` its own manifest names. Exact and local.
3. For a package winget knows, the icon its manifest names, when it names one.
4. The Store catalogue, only where an exact key reaches it: a
   `PackageFamilyName`, from the Appx state or from the index's `pfns2`.
5. The `control` block with the first letter.

Flathub is not consulted for Windows artwork at all. The AppStream parser and
the Flathub client stay where they are, serving Linux.

### Where a description comes from

The catalogue carries none. `source2.msix` was opened and its eleven tables
counted: `packages` holds id, name, moniker, latest version, an ARP version
range and a hash, and the side tables hold commands, normalised names,
normalised publishers, product codes, upgrade codes, tags and package family
names. There is no description column and no icon column anywhere in it.

Descriptions come from two places, both exact:

- **An Appx package describes itself.** Its manifest gives `<Logo>` and a
  `Description`, both usually as an `ms-resource:` indirection, which
  `SHLoadIndirectString` resolves against the package's own resource index.
  This is local, localised, and needs no network. Verified: Microsoft.Paint
  resolves to "Paint" and to its full store description.
- **A winget package is described in its manifest.** Not in the index, but in
  `winget-pkgs` on GitHub, at a path derivable from the id and the version the
  index already holds. It gives `ShortDescription`, `License`, `LicenseUrl`,
  `PublisherUrl`, `PackageUrl`, `Tags` and `ReleaseNotesUrl`. Verified against
  `GIMP.GIMP` 3.2.4.

  One fetch per manifest, so it is a detail-page lookup and never a search-page
  one. A search result carries what the index holds, and opening it fills the
  rest in.

  There is no REST alternative: `api.winget.microsoft.com`, which several
  guides name, does not resolve. It was checked against a real resolver and
  returns NXDOMAIN.

- **An Add/Remove Programs entry describes nothing.** The registry has no
  description field. It reaches one only by the exact join the grouping
  section already specifies, `productcodes2` and `upgradecodes2`, and then
  through the winget manifest above.

### What the Appx source must filter

85 Appx packages remain after dropping frameworks and the non-removable ones,
and they are not 85 applications. PowerToys alone contributes four context
menu handlers. The source needs a filter of the same kind `arp` has, tested
the same way against a checked-in fixture, and for the same reason: what
Settings shows a user is a much smaller list than what the API returns.

### The Store and MSIX source, as built

**Added 2026-11-23**, with `sources/windows/msix.rs`. Measured on the
reference machine, which by then had 176 Appx packages registered for its
user.

**The Appx state is read from the Windows Runtime, not the registry.**
`HKCU\...\AppModel\Repository\Packages` looks like the list and is not: it
held 1004 keys against 176 registered packages, because it keeps every
package any user of the machine ever had. `PackageManager.FindPackagesByUserSecurityId`
with an empty id lists exactly the calling user's packages and needs no
elevation, and it resolves each package's `ms-resource:` display name,
description and logo itself, so `SHLoadIndirectString` is never called. Each
package's `AppxManifest.xml` is then read for its `<Application>` elements.
The result is a `RawPackage`, and everything after `read()` is a pure
function of it, tested against `tests/fixtures/windows/msix/packages.json`,
exported from the reference machine and cut down to one package per rule.

Resolving a display name is not free: the first `DisplayName` read loads the
package's resource index, and doing it for all 176 took eleven seconds. So
names, publishers and descriptions are resolved only for packages the filter
below keeps, and the logo is the manifest's `<Logo>` with its scale variant
picked from the directory listing rather than `Package.Logo`, which resolves
the same index. Reading the whole state then takes well under a second.

**The filter, and the number it lands on.** Of the 176, dropping frameworks,
resource packages, bundles and what Windows signed leaves the 85 the section
above counted. Stubs stay: Sticky Notes, Clock, Maps and To Do are stub
packages on this machine and every one is in the Start menu. The rule that does the rest is the Start menu's own:
a package is an application when at least one of its applications is listed,
that is, does not declare `AppListEntry="none"`. That leaves **38**. What it
removes is exactly the noise the section above names: PowerToys' context menu
handlers, the codec extensions, the Windows App Runtime's main and singleton
packages, winget's own source packages, Xbox overlays, and the identity
packages that give a Win32 program a package identity (VS Code Insiders,
Edge, WSL, Office's helpers), whose program is listed by Add/Remove Programs
already. `Microsoft.Windows.Photos` falls out too, correctly: on this machine
the Photos in Start is `Microsoft.OneDrive.Photos`, which stays.

`NonRemovable`, which `Get-AppxPackage` reports, is not in the public API: it
is a flag in the state repository, which an unelevated process cannot open,
and in an undocumented registry cache. 49 of the machine's 51 non-removable
packages are signed by Windows and fall to the signature rule. The other two
are Store-signed, `Microsoft.DesktopAppInstaller` (which is winget) and
`Microsoft.SecHealthUI`, and they are named in `PART_OF_WINDOWS`, with a
fixture entry each.

**Search is the Store's own `manifestSearch`.** The rule above that the
Store is never searched by name is about artwork for *another* source's
application, and it holds: nothing in `msix.rs` attaches a Store listing to
anything but the Store product it came from. A Store search row is a Store
product, identified by its product id, and is shown as one. Two things about
the endpoint had to be found. Without a `Market` filter it answers nothing
for names it carries (`spotify` gives no rows without one and Spotify with
one), so the market and language come from `HKCU\Control Panel\International`,
as the Store app's do. And its `PackageFamilyNames` field holds a path or a
display string for a Win32 product (`zoom.us.Zoom Video Meetings`), so a
family is only taken when it has a family's shape.

**Icons and screenshots, all by exact key.** A page of search results gets
its icons from one batched display catalogue request by product id. The
display catalogue carries MSIX products only, so a Win32 product (`XP...`)
draws its first letter in search and gets its artwork on the detail page,
from `storeedgefd`'s `products/<id>`, which serves both kinds. An installed
package's detail page reaches its listing by package family name, through the
display catalogue's `lookup`, which is rung 4 of the ladder above. Its own
logo, copied from the package into `$CACHE/icons`, is rung 2 and is kept over
the Store's.

**One id per application.** A package's id is its package family name,
installed or not, which `docs/brokey-handoff.md` fixes as the contract:
`msix:<family>` is the `PackageRef`. The installed list, a search and a plan
therefore name one application the same way, `group.rs` joins the Store row
to the installed row without a heuristic, and the launcher builds
`shell:AppsFolder\<family>!<app>` from the same string
(`Msix::app_user_model_ids`). `family_from_full_name` reduces a full name to
it. The one exception is a Win32 product sold through the Store (`XP...`),
which has no package family at all and is named by its Store product id.
Installing by family asks the display catalogue's `lookup` for the product id
winget needs, at plan time; it is a read-only question, as the spec's rules
allow.

**Installing and removing never elevate.** Install is `winget install --exact
--id <product> --source msstore` with winget's usual silent flags, run in the
user's session: a Store application belongs to the user who installed it, and
an elevated winget would install it for whoever answered the prompt. Removal
is `Remove-AppxPackage -Package '<full name>'`, the full name checked to
contain only the characters a full name has before it goes into the literal.
Neither step reaches the helper, so neither is on its closed list.

**The setup chain is drawn by the page.** `Msix::setup` carries
`Op::Setup { Winget }` and no steps of its own, as the table says. The source
itself stays available without winget, because listing and removing need
only the Appx state, so the page asks winget's status when an install from
the Store needs a tool (`toolOf` in `pages/app/editions.ts`) and puts winget's
setup first.

## Rejected

- **A Windows service.** One consent at setup and no UAC afterwards, which is
  what Steam and Chrome do. It is the daemon `docs/architecture.md` rejected
  on Linux, for reasons that apply more strongly here: a permanently running
  SYSTEM service whose second feature is deleting files and registry keys on
  request is a much larger thing to secure than a process that lives for one
  plan and exits.
- **Relaunching the window elevated.** Far less code, and common on Windows.
  It would put a webview with network access and a browser engine inside an
  Administrator token.
- **Shelling out to `winget search` and parsing the table.** The same mistake
  as parsing `pacman -Ss`, with the same answer: the index is a file, read it.
- **Windows Update, in any form,** including a read-only count on the Updates
  page. Windows updates itself, and a store that lists updates it cannot apply
  invites a button that cannot exist.
- **Driver management.** `chwd` and `fwupd` have no Windows counterpart worth
  building; Windows Update does this and does it adequately.
- **pip, npm, cargo, .NET tool and PowerShell Gallery**, which UniGetUI
  supports. Brokey is an application store and deliberately does not list pip
  or npm packages on Linux. Adding them on Windows alone would make the two
  platforms mean different things by "installed".
- **Ninite, Npackd and PortableApps.com.** Ninite has no API, only a web form
  that builds a bundle. Npackd is effectively dormant. PortableApps.com has no
  clean public catalogue and its software leaves no installed record to find.
- **Scanning the disk for unmanaged applications.** A folder in Downloads with
  an executable and no uninstall entry is real, and closing that gap is
  tempting because the Linux README admits the same one. It is a heuristic
  with expensive false positives, and it belongs with the second spec if
  anywhere, where the machinery for judging what a directory belongs to
  already exists.

## Open

**Left by the winget source plan, 2026-09-19.** Recorded here because the
plan's own workspace is scratch and these outlive it.

- **Setup does not install the dependency bundle, and the spec asks it to.**
  The table under "Setting a manager up from inside Brokey" says the App
  Installer `.msixbundle` **and its dependency bundle**. `bootstrap()` finds
  only the bundle, so `Add-AppxPackage` fails with `0x80073CF3` on a machine
  missing `Microsoft.VCLibs.140.00.UWPDesktop` or `Microsoft.UI.Xaml`, which
  is exactly the machine class that has no winget to begin with: Server,
  Sandbox, stripped images. Closing it means a second download, at the time
  of writing 97 MB, unpacking `DesktopAppInstaller_Dependencies.zip` and
  choosing the right architecture's packages. This is the one requirement of
  this spec the winget plan did not meet.
  **Closed, 2026-11-23.** `bootstrap_steps` downloads the bundle and
  `DesktopAppInstaller_Dependencies.zip`, checks both against the `.txt`
  hashes published beside them in one step that can stop the plan, then
  unpacks the archive and hands the machine's own folder (`x64`, `arm64` or
  `x86`, from `IsWow64Process2` so an emulated x64 Brokey on ARM64 takes the
  ARM64 frameworks) to `Add-AppxPackage -DependencyPath`. Through the
  bundle's install rather than one `Add-AppxPackage` per framework first,
  because adding an older framework on its own is refused when a newer one
  is installed, where a satisfied dependency is simply skipped. At v1.29.380
  the archive holds VCLibs, the UWP desktop VCLibs and the Windows App
  Runtime 1.8, not `Microsoft.UI.Xaml`, so the folder is taken whole rather
  than by package name.

- **The two Windows sources disagree about elevation.** `winget`'s
  `operation_step` marks every operation `needs_root: true`, because
  `--disable-interactivity` forbids winget from prompting and a machine-scope
  package cannot otherwise install. `arp`'s `removal_step` answers per hive
  and does not elevate for an `HKCU` entry. So removing the same per-user
  application by the two routes prompts for Administrator on one and not the
  other. The privilege plan is where this is settled, because the answer
  depends on how elevation is actually performed. Narrowed on 2026-11-23: a
  winget install whose manifest permits user scope no longer elevates (see
  the `--scope user` entry below), but an update or a removal through winget
  still does.

- **A per-user install performed under elevation lands in the wrong profile.**
  If UAC is satisfied by a different account than the signed-in user, a winget
  install that resolves to user scope installs into the administrator's
  profile. A property of the elevation mechanism, not of what `plan()`
  returns, and so also the privilege plan's to answer. Narrowed on
  2026-11-23 for installs: one Brokey chooses user scope for runs unelevated
  in the user's own session, so it lands in the right profile. An install
  that falls back to the elevated route, and every update, still can.

- **Brokey has no equivalent of winget's name normaliser.** Closed
  2026-11-23. `winget/normalise.rs` ports `NameNormalization.cpp` from
  `winget-cli` (its `Initial` normaliser, the only one it has), leaving out
  only the patterns for Roblox, Bomgar and SAP package names. Against the
  live catalogue's 16,496 package names it reproduces the stored
  `norm_names2` value for all but one, a Tamil name whose combining marks
  Rust and ICU classify differently; the old fold agreed for 15,334. The
  catalogue also stores names with the architecture appended, `python(X64)`
  and `python(X86)` and no other suffix, and the lookup accepts both. On the
  development machine the registry entries joined to a winget package went
  from 81 to 93 and the updates found from 53 to 58; every new join was
  checked by hand. A name that folds to a version family (`python`) is still
  refused as ambiguous.

- **Whether a winget version family should collapse on the page.** Searching
  `python` shows fifteen rows, because `group.rs` never joins two packages
  from one source by name: the source listing both is the authority. That is
  the same answer the AUR gets for `firefox-git` and `firefox-nightly`. But
  winget's index carries a real family signal rather than a heuristic, so
  Windows could collapse them in a way Linux cannot. A product decision,
  not a correctness one. The recommendation recorded on 2026-11-23 is not to
  collapse them into one row's editions, because Python 3.12 and 3.14 install
  side by side and an edition picker reads as "the same thing from somewhere
  else"; if anything, a search row could fold the older members of a family
  under the newest behind a "15 versions" disclosure, keyed on the shared
  `norm_names2` and `norm_publishers2` values, which is what the catalogue
  itself treats as the family.

- **The Installed page listed an application twice when its Add/Remove
  Programs name carried its version.** Closed 2026-11-23. winget's
  `Advanced IP Scanner` and the registry's `Advanced IP Scanner 2.5.1` share
  no name key, so `group.rs` kept them apart. An installed winget package now
  carries the `Registry key` fact of the entry it was matched to, the entry
  carries the same fact, and `group.rs` joins two packages from different
  sources that name the same key, as exactly as an AppStream id and recorded
  as `MatchedBy::Registry`. The development machine's Installed page went from
  224 rows to 178. Chocolatey and Scoop could carry the same fact when they
  learn which entry their packages left.

- **`--scope user` is not chosen per package.** Closed 2026-11-23. An
  install reads the package's installer manifest through the same cache as
  the detail page's locale manifest, and when every architecture it lists
  has a `Scope: user` installer, its own or the manifest's default, it plans
  `winget install --scope user` without elevating. Every architecture rather
  than this machine's, because winget chooses which installer runs. A failed
  fetch or a machine-only manifest keeps the elevated install. Updates and
  removals do not choose a scope: winget finds what is installed.

- **`refresh_index()` is left at its default for winget.** Closed
  2026-11-23. It downloads the catalogue whatever its age, as pacman's
  refreshes its databases, and a download that fails or is not a catalogue
  leaves the cached copy answering.

- **`NO_BOOTSTRAP` is unreachable.** `Source::setup` returns `Option<Setup>`
  and `None` cannot carry a reason, so `transaction/plan.rs` renders
  "winget cannot be set up on this system by Brokey." for both "already
  installed" and "Microsoft could not be reached". The second is wrong: it
  can be, just not now. Closing it means widening the `Source` trait.
  **Closed, 2026-11-23.** `Source::try_setup` returns `Result<Setup>`, and the
  planner asks it. Its default answers `setup()` or the old sentence, so no
  other source changed; winget overrides it and answers `setup()` from it.
  winget says "already installed" when it is, and `NO_BOOTSTRAP` followed by
  what the network said when the release could not be fetched.

- **A registry value of the wrong type reads as absent.** `windows-registry`'s
  `get_u32` rejects a `REG_SZ`, so an installer that writes `SystemComponent`
  or `WindowsInstaller` as the string `"1"` rather than a DWORD gives `None`.
  A string `SystemComponent` then lets a runtime through the filter and be
  listed as an application; a string `WindowsInstaller` demotes a real MSI to
  the interactive route, which still removes it but opens a window. Neither
  appeared anywhere in the 343 keys on the reference machine, so this is
  recorded rather than coded around: if a machine turns one up, the fix is to
  fall back to reading the value as text and parsing it, with a fixture entry
  for each.
  **Closed, 2026-11-23**, ahead of a machine turning one up. `SystemComponent`,
  `WindowsInstaller` and `EstimatedSize` are read as a `REG_DWORD`, then a
  `REG_QWORD`, then `REG_SZ` text in decimal or `0x` hexadecimal. The fixture
  spells a string value as a JSON string and reads it through the same
  parser, with an entry for a text `SystemComponent` and one for a text
  `WindowsInstaller`.

**Left by the Store and MSIX source, 2026-11-23.**

- **Store updates are not listed.** The Store updates what it installed on
  its own schedule. The display catalogue's SKU lists every package version
  of a product, so the newest is knowable exactly, but only one product at a
  time from a family name, which is 38 requests for the Updates page on the
  reference machine. Until that cost is weighed, `updates()` is empty rather
  than a list that might be wrong, and `Op::Update` plans nothing.
- **A Win32 product from the Store may need Administrator.** winget's
  `msstore` source runs the publisher's own installer for an `XP...` product,
  and the install step is never elevated. A machine-scope installer then
  fails under `--disable-interactivity`. Choosing per product needs the
  `Installer` block of its product page, which says only the URL and the
  hash, not the scope.
- **winget's `pfns2` table does not reach the Store yet.** Rung 4 of the
  ladder names it: a winget package whose index row carries a family name
  could take that family's Store artwork exactly. The winget source does not
  read `pfns2`, so a winget search row draws its first letter.
- **The page has no Windows mock.** `mock.ts` is a CachyOS machine, so the
  Store is exercised against the real backend in the window and through the
  text mode, not in a browser.

- `rusqlite` with `bundled` links a statically compiled SQLite. The objection
  recorded in `docs/architecture.md` was to libalpm and libapt, which tie one
  binary to one distribution's library version; a statically bundled SQLite is
  the opposite, adding no runtime dependency and being identical everywhere.
  This spec allows it, and notes that a pure-Rust reader of the read-only
  subset of the format would also do.
- Code signing. An unsigned MSI meets SmartScreen, and a certificate costs
  money each year. Until there is one, the README says plainly what the
  warning is and why it appears.
- Whether Chocolatey's per-user install path is worth supporting, or whether
  Chocolatey should simply be the source that always elevates.
- ARM64. The workspace should build for it and no machine exists to test it
  on, so it is marked untested in the sources list the way apt and dnf are.
- **The Windows edition ranking, and what counts as Brokey itself.** Adding
  the six Windows variants to `SourceKind` forced three exhaustive matches
  closed in `group.rs` and `updates.rs`. They were filled with placeholders,
  in enum order, and are inert while only one Windows source exists. Two of
  them are probably wrong and must be settled before a second Windows source
  lands: `Arp` currently ranks ahead of Chocolatey and Scoop, though an
  Add/Remove entry is provenance-unknown and should likely lose to a real
  package manager's edition; and `is_self_package` returns `false` for `Arp`,
  which breaks the moment Brokey ships as an MSI, because its own uninstall
  entry is exactly how it will appear. Settling either means a grouping
  fixture, per the invariant that a heuristic arrives with a fixture where it
  fires and one where it must not.
  **Closed, 2026-11-23.** `edition_rank` puts winget, Chocolatey and Scoop
  ahead of Add/Remove Programs, which is last of all, with fixtures in
  `tests/group.rs` for an application in all four and for one only the
  registry knows; `metadata_rank` is unchanged, since the registry's icon is
  the installed executable's own. `is_self_package` stays `false` for every
  Windows source, now on purpose and pinned by a test: Add/Remove Programs
  never lists an update, its id is a ProductCode WiX makes afresh each
  build, and Brokey is published to none of the managers. Brokey recognises
  its own entry by `DisplayName` and `Publisher` on a key the Windows
  Installer owns (`arp::is_self`, with a test that reads `brokey.wxs`), and
  `selfupdate::install::detect` answers `Installation::Msi` for that entry
  together with `Program Files\Brokey\brokey.exe`. Its remedy is a sentence
  naming the release's `brokey-setup-<v>-<arch>.exe`. Running that installer
  from the Updates page would need a helper entry for a downloaded MSI, and
  is left for the privilege plan.
- How the second spec hooks in. The candidates are an install-time snapshot
  taken before a plan runs, a path and registry ownership index built from
  every source's installed list, and an undo journal written by the helper.
  This spec deliberately does not choose; it only guarantees that the
  Add/Remove Programs source exposes the derived install directory and the
  uninstall key path, which all three would need.
  Closed, 2026-11-24: `docs/superpowers/specs/2026-11-24-leftover-cleanup-design.md`
  chose none of the three as such. Hints are taken from the entry just before
  the uninstaller runs, the ownership index is built from every other
  installed entry at scan time, and the undo journal is the holding area,
  where what is cleared is moved and can be restored.
- **An unquoted uninstall string with spaces ran the wrong program.**
  Closed, 2026-11-23: `arp::read_command_line` reads it as `CreateProcess`
  does, the shortest prefix ending at a space that names a file (with `.exe`
  added where there is no extension), then the first `.exe` that ends a
  word when nothing is on the disk. The disk check is injected, so it is
  fixture-tested; `shortcut::uninstaller` now calls it, so removal, the
  install directory and Open read the string the same way. Reading it
  correctly surfaced the next thing: on the reference machine Steam's folder
  grants `BUILTIN\Users` full control, so the helper refuses to start
  `uninstall.exe` as Administrator, correctly, and removing Steam from
  Add/Remove Programs stops with that sentence. Steam is a machine-wide
  entry, so there is no unelevated route either. Whether such an entry
  should be offered as interactive and unelevated, or drawn as not
  removable here with the reason, belongs with the privilege plan.

## Evidence

The measurements in this document were taken on the reference machine on
2026-09-19 and are what several decisions rest on, so they are recorded rather
than described.

| | |
|---|---|
| Uninstall keys across `HKLM`, `HKLM\WOW6432Node` and `HKCU` | 343 |
| Of those, carrying a `DisplayName` | 317 |
| `SystemComponent = 1`, hidden by Settings itself | 160 |
| With no `InstallLocation` | 221 |
| With no `QuietUninstallString` | 253 |
| With a `QuietUninstallString` | 64 |
| Keys named by an MSI ProductCode GUID | 204 |
| With both a quiet string and a ProductCode | 23 |
| Removable silently (a quiet string or an MSI ProductCode) | 245 |
| Removable only by a window the user clicks through | 72 |
| `ProductName` in `CurrentVersion`, on a Windows 11 machine | `Windows 10 Pro` |
| `https://cdn.winget.microsoft.com/cache/source.msix` | 20,544,365 bytes |
| `https://cdn.winget.microsoft.com/cache/source2.msix` | 3,615,306 bytes |
| `Public/index.db` in `source2.msix` | 8,409,088 bytes, schema 2.0 |
| `Public/index.db` in `source.msix` | 42,270,720 bytes, schema 1.7 |
| Packages in either index | 14,896 |
| Applications here joined to a winget package by product code | 68 of 157 |
| Joined by normalised name after that | 17 |
| Left unmatched | 72 |
| `chocolatey.nupkg` from the community feed | 5,713,666 bytes |
| App Installer bundle, `winget-cli` v1.29.290 | 216,783,252 bytes, with a published SHA-256 |

Chocolatey was already installed on the machine; Scoop was not.
