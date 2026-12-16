# Startup: what starts with the machine, and a switch for each

Dated 2026-12-16. A new page, Startup, that lists everything that starts by
itself when the machine boots or the user signs in, says what each one
belongs to, and lets it be switched off and on again.

## Why

From the owner: on Windows "it's hard to tell what starts on startup, some
things show up in Task Manager, but not all". They want to be able to see
everything that starts, and to enable or disable each entry easily. Windows
comes first, and the Linux desktops should be covered as well.

Task Manager's Startup tab shows three of the places a program can start
from: the Run keys, the Startup folders and the Store's startup tasks. It
does not show scheduled tasks that run at sign-in or boot (where most
updaters live), services set to start automatically, or RunOnce. Those are
the ones people miss.

## Goals

- One list of every startup entry Brokey can read, from every place listed
  under "What is read" below, on Windows and on Linux.
- By default the list shows what the user or their applications added.
  What Windows or the distribution adds is hidden behind a clearly labelled
  switch: "Show Windows' own" on Windows, "Show the system's own" on Linux.
  This was the owner's choice (approach B below), and they asked for "a
  clear switch to show or hide".
- Each entry says what it belongs to where Brokey can tell: the application
  name and its source badge ("Steam", winget), with a link to that
  application's page. Task Manager cannot do this.
- Each entry the user is allowed to change has a switch. Switching off is
  always reversible, and nothing is deleted.
- Entries the user owns switch at once, with no confirm dialog. An entry
  that needs Administrator or root is switched through the helper, and the
  system's own prompt is the confirmation.
- A text mode command, `brokey startup`, which lists the same entries.

## Non-goals

- Deleting entries. Brokey switches them off and on, and that is all.
- The deeper places Autoruns reads, such as AppInit DLLs, Active Setup,
  shell extensions, drivers and browser add-ons. A later version may add
  them, read-only. Scripts are **in** scope; see "Scripts".
- Measuring startup cost, the way Task Manager's "Startup impact" column
  does.
- Stopping an application from switching itself back on. If it does, the
  next read shows it on again, and that is the honest answer.

## Anti-goals

These would make the page a failure even if every switch worked.

- **One click that stops the machine from booting or signing in.** For that
  reason the system's own entries cannot be switched (see "What can be
  switched").
- **A state that is not true.** A switch shows what was read back after the
  change, not what was asked for.
- **A list that silently leaves something out.** Whatever could not be read
  is counted, and the page says so in one sentence: "14 scheduled tasks
  could not be read without Administrator."

## Approaches considered

- **A. Everything, like Autoruns.** Every entry from every place, all of
  them switchable. This is complete, but the user's 15 entries sit among
  around 300 of Windows' own, and one click can disable the Windows Update
  service. Rejected.
- **B. Yours by default, the system's own behind a switch, read-only.
  Chosen by the owner.** This answers "what is starting that I did not ask
  for?", including the tasks and services Task Manager hides, without a way
  to break the system.
- **C. Task Manager plus sign-in tasks.** Only what runs when the user signs
  in, and no services. Simpler, but an updater's service is often exactly
  what the user is looking for. Rejected.

## What is read

Everything is read directly, in pure Rust, as the rest of Brokey reads its
sources. No tool is started to read anything. The window is not elevated, so
whatever an ordinary user cannot read is counted rather than skipped.

### Windows

| Kind | Where | On or off |
|---|---|---|
| Run key | `HKCU` and `HKLM` `Software\Microsoft\Windows\CurrentVersion\Run`, and `HKLM\Software\WOW6432Node\...\Run` | `...\Explorer\StartupApproved\Run` (and `Run32` for the 32-bit key) in the same hive. The first byte is `02` for on and `03` for off, and a missing value means on. This is what Task Manager reads and writes |
| Startup folder | `shell:startup` and `shell:common startup`, each `.lnk` read with `sources/windows/shortcut.rs` | `StartupApproved\StartupFolder` in `HKCU` or `HKLM`, read the same way |
| RunOnce | `HKCU` and `HKLM` `...\RunOnce` | Shown, never switchable: it runs once and removes itself |
| Store app | The `windows.startupTask` extension in an installed package's manifest, through the same PackageManager reading `msix.rs` already does | The task's `State` (a DWORD) under `HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData\<family>\<task id>`: 0 and 1 are off, 2 is on, 3 and 4 are off and on by policy and locked. A task with no `State` yet takes the manifest's `Enabled`. The key and the values 0, 1 and 2 were read on the reference machine (see "To verify" below) |
| Scheduled task (also refused by the helper under `\Microsoft\Windows\`) | Tasks with a logon or boot trigger, read through the Task Scheduler's COM interface (`ITaskService`). `cleanup/view/windows.rs` reads `System32\Tasks` directly, but an ordinary user cannot read most of that folder, which COM does not need | The task's `Enabled` |
| Service | `HKLM\SYSTEM\CurrentControlSet\Services` where `Start` is 2 (automatic, with `DelayedAutostart` noted), and the type is a service rather than a driver. The reading in `cleanup/view/windows.rs` is the starting point | Automatic is on, Manual is off |

### Linux

These are the same on every distribution. Where they differ, the
difference is between desktops.

| Kind | Where | On or off |
|---|---|---|
| Autostart entry | `~/.config/autostart/*.desktop`, then each `$XDG_CONFIG_DIRS/autostart` (`/etc/xdg/autostart`). A file in the user's folder overrides one of the same name in a system folder, as the XDG specification says. An entry whose `OnlyShowIn` or `NotShowIn` rules it out for `$XDG_CURRENT_DESKTOP` is not listed, because it does not start here | `Hidden=true` or `X-GNOME-Autostart-enabled=false` is off |
| KDE autostart script | `~/.config/autostart-scripts`, and `~/.config/plasma-workspace/env` (`plasma-workspace/shutdown` is not read: it runs at logout, not at start) | See "Scripts" below |
| User service | `default.target.wants` and `graphical-session.target.wants` under `~/.config/systemd/user` (the user's own) and `/etc/systemd/user` (enabled for every user) | A link in a `.wants` directory is on. A unit masked in `~/.config/systemd/user` is off |
| System service | `multi-user.target.wants` and `graphical.target.wants` under `/etc/systemd/system` | A link is on |

Brokey's call, from the review:
- **An entry that is switched off stays on the list.**
  - A Windows service is listed when `Start` is 2, or when Brokey's own
    record says it switched that service off.
  - A unit is listed when its `[Install] WantedBy` names one of the targets
    above, whether or not the link exists, and "on" means the link exists.
  - On Linux an off unit is listed only if it is masked or Brokey switched
    it off, which Brokey records in `$XDG_STATE_HOME/brokey/startup-off`
    (`~/.local/state/brokey/startup-off` when that is unset or relative).
    Without that, every unit that is installed but not enabled would appear.
  - A masked unit is shown as off and locked, with the sentence
    "Something else masked this unit. Brokey does not unmask it."
  - Brokey's switch disables a unit. It never masks one.
- **Timers are read.** A `.timer` in `timers.target.wants` is a kind of its
  own, "Timer", classified and switched like services, because that is
  where Linux updaters usually live.
- **Not read:** sockets, `bluetooth.target.wants` and the
  `display-manager.service` alias are counted in the "could not be read"
  sentence as "not read in this version".

`Exec=` and `ExecStart=` are read only to show the command and to find the
owner. They are never used to start anything.

### Scripts

The owner asked for "scripts and such set up in autorun" as well.

**Every entry whose program is a script interpreter is shown as the
script.** This covers `cmd /c`, `powershell -File` or `-Command`,
`wscript`, `cscript`, `mshta`, `sh` and `bash`. The row names the script
file, not `powershell.exe`, and the detail shows the full command line and
the script's first 40 lines as text. Nothing in it is ever run or
interpreted, and an inline `-Command` is shown as it is written.

The Startup folder is read for every file, not only `.lnk`. A `.bat`,
`.cmd`, `.ps1`, `.vbs` or `.js` placed there is an entry, switched through
`StartupApproved\StartupFolder` like a shortcut.

Places added for scripts. These are shown and can never be switched,
because switching them would mean editing a file or value the user or an
administrator wrote by hand. Each one's detail offers "Open the file" or
"Copy the key" instead.

| Platform | Kind | Where |
|---|---|---|
| Windows | Command Processor AutoRun | `HKCU` and `HKLM` `Software\Microsoft\Command Processor`, value `AutoRun`. It runs every time `cmd` starts, not only at sign-in, and the row says so |
| Windows | Sign-in and start-up scripts (Group Policy) | `%SystemRoot%\System32\GroupPolicy\{User,Machine}\Scripts\scripts.ini` and `psscripts.ini`, and `HKCU`/`HKLM` `Software\Microsoft\Windows\CurrentVersion\Group Policy\Scripts` |
| Windows | Winlogon | `HKLM\Software\Microsoft\Windows NT\CurrentVersion\Winlogon`, values `Userinit` and `Shell`. Shown only when they differ from Windows' defaults (`userinit.exe,` and `explorer.exe`), and then as yours |
| Windows | PowerShell profile | the four profile paths for Windows PowerShell and PowerShell 7, when the file exists. It runs when PowerShell starts |
| Linux | Sign-in shell files | `~/.profile`, `~/.bash_profile`, `~/.zprofile`, `~/.xprofile`, `~/.xinitrc`, `~/.xsession`, `~/.config/fish/conf.d/*`, and the files in `/etc/profile.d` that no package owns. Shown when the file exists, with the lines that start a program |
| Linux | `cron @reboot` | the user's crontab (`/var/spool/cron/<user>`, which is readable only by root on most systems, so it is counted if it cannot be read), and `/etc/crontab` and `/etc/cron.d/*` lines with `@reboot` |
| Linux | `rc.local` | `/etc/rc.local` when it exists and is executable |

KDE autostart scripts are switchable after all, on Plasma 6. It turns each
script into a `.desktop` file in `~/.config/autostart` with
`X-KDE-AutostartScript=true`, so `Hidden=true` switches it like any
autostart entry. On Plasma 5 they stay read-only.

## Yours or the system's own

This is a pure function of the entry and what Brokey knows about the
machine, with a fixture where each rule fires and one where it must not, as
`group.rs` is tested.

- **Windows' own** is decided first by who can write the registration
  (the controller's ruling, 2026-12-16). An entry can be Windows' own only
  if writing its registration needs Administrator. Anything the user can
  register can point at a Microsoft-signed program in System32 with
  arguments of its choosing, and an entry judged Windows' own is hidden
  and locked, which is where such a thing would want to be.
  - **Never Windows' own**, whatever it runs: `HKCU` `Run`, `RunOnce`,
    Command Processor `AutoRun` and policy scripts, the user's Startup
    folder, PowerShell profiles in Documents, every Store app's startup
    task (registered per user), tasks the user owns, and every task
    outside `\Microsoft\Windows\`.
  - **May be Windows' own:** `HKLM` entries, the common Startup folder,
    services, `HKLM` Winlogon, machine policy scripts and tasks under
    `\Microsoft\Windows\`. Each of these is Windows' own only when every
    program it runs lies inside the Windows folder (as
    `GetSystemWindowsDirectoryW` reports it, never the environment), outside
    the parts a standard user can write to and outside
    `System32\DriverStore`, and is verified as signed by Microsoft. A host
    (an interpreter, `rundll32`, `regsvr32`, `msiexec`, `conhost`, `explorer`
    with arguments) must also be told to run only such files. A task under
    `\Microsoft\Windows\` that starts no program passes on its
    registration alone.
  - **Microsoft Defender's folders count as the Windows folder** (final
    review I1, 2026-12-16): `ProgramData\Microsoft\Windows Defender\Platform`,
    `Program Files\Windows Defender` and `Program Files\Windows Defender
    Advanced Threat Protection`, with ProgramData and Program Files from the
    known-folder API, never the environment. Defender's platform updates
    move `WinDefend`, `MDCoreSvc` and `WdNisSvc` there. Only Administrator
    can write these folders, a file there must still be verified as signed by
    Microsoft, and the registration gate above still applies, so a user's
    `Run` value pointing there stays the user's.
  - Malware with Administrator rights is out of scope: it can hide from
    anything.

  Brokey's call: vendor services such as NVIDIA's, Intel's and Realtek's,
  which live in `DriverStore`, and unsigned or third-party files in
  System32 count as **yours**. So do Microsoft's applications that are not
  part of Windows, such as OneDrive, Edge's updater, Office and Teams,
  because they are exactly what the owner wants to see. The helper asks the
  same function, so the page and the closed list always agree.
- **The system's own on Linux:**
  - system services and globally enabled user services that the
    distribution's presets enable (`/usr/lib/systemd/system-preset` and
    `user-preset`)
  - `/etc/xdg/autostart` entries that belong to the desktop itself, marked
    by `X-GNOME-AutoRestart`, `X-KDE-autostart-phase` or an `OnlyShowIn`
    naming the desktop
  - everything else enabled is yours.

  This is Brokey's call and is less certain than the Windows rule. It is
  tested against fixtures from CachyOS with KDE and GNOME first.

## What can be switched

Each entry carries either "switchable" or one sentence saying why not. The
page draws the switch disabled, with that sentence in its tooltip, as it
does for an unavailable source.

| Entry | As whom | How |
|---|---|---|
| Run key and Startup folder, `HKCU` | the user | Write the `StartupApproved` value as Task Manager does: `02` or `03` followed by the 8-byte time it was switched off (zero when on), so that Task Manager and Brokey always agree |
| Run key and Startup folder, `HKLM` | Administrator, through the helper | The same, in `HKLM` |
| Store app | | Not yet (final review I3, 2026-12-16): locked with "Switch this in Windows Settings, under Apps, then Startup." until writing `State` has been checked by hand (see above). Still read and shown with its state; the planner and the helper both refuse it through `locked`. The writer (`set_store_task`) is kept for when it is checked |
| Scheduled task | the user if it is the user's own, otherwise Administrator through the helper | Set `Enabled` through COM |
| Service | Administrator, through the helper | Automatic or delayed automatic becomes Manual, never Disabled, so anything that depends on it can still start it. Turning it back on restores what it was, and the earlier `Start` and `DelayedAutostart` values are kept by Brokey for that. A service whose `LaunchProtected` value is set (an antimalware service) is locked whoever owns it, with "Windows protects this service, so it cannot be switched.", since the service manager refuses to change it |
| Autostart entry | the user | The user's own file: set `Hidden` in place. A system file: write a copy into `~/.config/autostart` with `Hidden=true`. Turning it back on removes `Hidden` again, and removes the copy if Brokey wrote it and nothing else in it has changed |
| User service, the user's own | the user | `systemctl --user disable` or `enable`, as a user-session step |
| System service or timer, yours | root, through the helper | `systemctl disable` or `enable`, under the rule below |
| The system's own, RunOnce, KDE scripts, globally enabled user services | | Never. Each says why in one sentence |

### Which Linux system services can be switched

The owner chose this rule on 2026-12-16 (option C of three). A system
service or timer is switchable only when **the user installed it
themselves**: the package that owns the unit file was installed explicitly
and not pulled in as a dependency.

| Package manager | Where that is recorded |
|---|---|
| pacman | no `%REASON%` in `local/*/desc` |
| apt | `Auto-Installed: 0`, or absent, in `/var/lib/apt/extended_states` |
| dnf | reason `user`; untested, like the rest of dnf |

The other two options were rejected:
- **Read-only for every system service** was safer, but gave less control
  than the owner wanted.
- **A deny-list alone** would break the machine whenever something was
  missing from the list.

Brokey's call on top of the owner's rule: installers such as archinstall
and CachyOS's mark NetworkManager and the display manager as explicitly
installed. So a short fixed list is **always** refused, whoever installed
it. Its reason is "Switching this off could leave you without a network,
a login screen or sound." The list:
- network: `NetworkManager`, `systemd-networkd`, `iwd`, `wpa_supplicant`,
  `connman`
- display managers: anything aliased as `display-manager.service`, `sddm`,
  `gdm`, `lightdm`, `ly`
- `dbus*`, `polkit`, `systemd-*`
- audio: `pipewire*`, `wireplumber`
- `bluetooth`
- `cachyos-*`, and the distribution's own tuning services.

A unit with no known owner is locked, with the sentence "Brokey cannot
tell who installed this, so it leaves it alone."

A unit its package ships already linked, in a `.wants` folder under
`/usr/lib/systemd/system` (final review I2, 2026-12-16), is shown as on and
locked with "Its package switches it on itself, so it cannot be switched off
here." `systemctl disable` removes only links under `/etc`, so it could not
work, and the read-back would blame something else. It is locked even when
an `/etc` link sits beside it, since that link's removal would leave the
package's own in place. The helper checks
`systemctl` steps again itself: the same function, the same list and the
same reading of the package database, so a plan that reached it by
another way is still refused. A test shows that it refuses every unit on
the list and every unit owned by a dependency.

## How a switch runs

The invariants still hold. A switch is a Plan, so it is logged and shows in
the activity panel, and nothing elevates outside `transaction/elevate/`.

- **A new `Op::Startup { entry: String, on: bool }`.** As with
  `ClearLeftovers`, the page sends the entry's opaque id, never a path or a
  key. The planner reads the entry again by that id and builds the step from
  what it reads, so whatever the page sends can only name an entry that
  exists.
- **Windows steps are Brokey's own internal steps.** They are a new
  `brokey:startup` in the style of `cleanup/internal.rs`, with a JSON
  payload of the kind, the hive or location and the name. The helper's
  closed list admits it only for:
  - the `StartupApproved` keys
  - a task's `Enabled` bit
  - a service's `Start` value moving between automatic and manual, for a
    service that is not Windows' own.

  As in cleanup, the rule is checked twice: once by the closed list, and
  again immediately before the step acts. A test shows that the helper
  refuses every other key, value and service.
- **Linux steps are commands.** `systemctl --user` runs as a user-session
  step. `systemctl enable` and `disable` for system services are new entries
  in the helper's closed list, with a test. Autostart files are written by a
  user-only internal step.
- **No confirm dialog.** A startup switch is reversible, so it does not go
  through the confirm step that installs use. This is Brokey's call, made
  because the owner said "easily". If the switch needs elevation, the UAC or
  polkit prompt still appears.
- **After the plan, the entry is read again** and the switch shows what was
  read back. If that differs from what was asked, a toast says so.

## The page

- **The sidebar.** A "Startup" row with the Lucide `Power` icon goes in the
  machine group, above Drivers on Linux and Features on Windows, on both
  platforms.
- **The toolbar.** A search field, and the switch "Show Windows' own" (on
  Linux, "Show the system's own"), which is off by default and remembered
  in settings.
- **The groups.** Entries are grouped by when they start, as Panels: "When
  you sign in" (Run, Startup folder, Store, sign-in tasks, autostart, user
  services) and "When the machine starts" (services, boot tasks, system
  services).
- **A row** carries:
  - the application's icon from the app-icon ladder, or the letter block
  - the entry's name
  - the owner's name and source badge, as a link to the application's page;
    with no owner, the program's file name in `text-dim`
  - a neutral badge for the kind ("Run key", "Task", "Service", ...), and
    "All users" when the scope is the machine
  - the command, as a second line in `text-dim`
  - the `Toggle` at the end.
- **Clicking a row** opens the entry's detail, in the same shape as the
  application page so it looks the same. The owner asked for "as much info
  as possible like with the apps screens".
  - **A hero:** the icon at `--app-icon-hero`, the name, the publisher, the
    owner as a link to the application's page (the same page Installed
    opens), and the switch as the one primary control.
  - **Key and value facts,** each shown only when Brokey can read it:
    - when it starts: sign-in or boot, the delay for a delayed service or a
      task's delay, and for a task its triggers in words
    - where it is registered: the key and value, the shortcut, the task
      path or the unit file, with a button to open the folder (`startup_reveal`, by the entry's id,
      the second process started outside the Runner; see CLAUDE.md) or copy the
      key
    - the program's full path and its arguments
    - the publisher and the signature: signed by whom, or "Not signed"
    - the file's version and description, from its version resource
      (`sources/windows/pe.rs`)
    - the file's size and date
    - for a service: its display name, description, account and
      dependants
    - for a task: its author, the account it runs as, and the last run
      time and result
    - for an autostart entry or unit: `Comment=`, `Description=`, and the
      package that owns the file
    - whether it is running now.
  - **The owner's application,** in the same row the app pages use, so the
    user can go from "what is this?" straight to updating or removing it.
- **The app page and the Installed page link back.** An installed
  application that has startup entries shows "Starts with Windows" (on
  Linux, "Starts when you sign in") with its switches in its facts, and a
  link to the Startup page filtered to it. The Installed row shows the
  same as a small neutral badge.
- **Icons, in this order:** the owner application's icon (AppStream, Store
  logo, or ARP `DisplayIcon` through `icon.rs`); then the program's own
  icon, read from the `.exe` with `icon.rs`; then the `.desktop` file's
  `Icon=` through the AppStream icon resolution; then the letter block.
  Never a gap.
- **A row of the system's own** is drawn the same way, with the switch
  disabled and the reason in its tooltip.
- **At the foot of a group,** a sentence for what could not be read.
- **Copy rules** apply: "Starts when you sign in", "Switched off. It will
  not start next time", and an error names what went wrong and what to do.

## Owners

- **Windows:** the program's path is matched against each installed
  package's install folder. ARP's `InstallLocation`, the folder derived from
  the uninstaller, and `Source::own_folders` are what the leftover scan
  already uses. A Store app's owner is its own package.
- **Linux:** the `.desktop` or unit file is looked up in the package file
  lists the sources already read (pacman's `local/*/files`, dpkg's
  `info/*.list`, the rpm database). For a file in the user's own folders,
  the `Exec` program's path is looked up instead.
- **Unknown** stays unknown. It is never a guess drawn as certain, the same
  rule as grouping.

## Data the page receives

```
StartupReport { available, note: Option<String>, entries: Vec<StartupEntry>,
                unreadable: Vec<String> /* one sentence each */ }
StartupEntry  { id, name, command, kind, when: SignIn | Boot,
                scope: User | Machine, on: bool, system: bool,
                locked: Option<String> /* why it cannot be switched */,
                owner: Option<{ package: PackageRef, name }>, icon: Option<Picture>,
                publisher: Option<String> }
StartupDetail { entry: StartupEntry, facts: Vec<{ label, value, copy: bool }>,
                location: { text, open: Option<PathBuf> }, running: Option<bool> }
                // read on demand by a startup_detail(id) command, so the list stays fast
```

These are mirrored in `frontend/src/types.ts`, with samples in
`crates/brokey/tests/contract.rs`, and the mock has a list for `npm run dev`
and the screenshots.

## Where it lives

- `crates/brokey-core/src/startup/`, holding:
  - `mod.rs`: the model, classification and switch planning, all pure
  - `windows.rs` and `linux.rs`: reading, behind `#[cfg]`
  - a fixture view for tests, in the style of `cleanup::view::FixtureView`.
- `brokey:startup` sits beside the cleanup's internal steps.
- Its closed-list rule goes in `transaction/allow.rs`.

## Left to the builder

- Whether to extend `cleanup::view::SystemView` or give startup its own
  read-only view trait. Either is fine as long as it is fixture-testable and
  has no method that writes.
- The exact sentences, within the copy rules.
- How the earlier service start values are stored, as long as a restart of
  Brokey does not lose them.
- Icon resolution, reusing `sources/windows/icon.rs` and AppStream.

## To verify on a real machine first

- That the Store startup task `State` value and its meanings are as above.
  **Read on the reference machine, 2026-12-16, unelevated:** the key exists
  as written for all 12 packages with a startup task, each with a `State`
  DWORD. Seen: 0 (seven tasks, among them ones never switched on), 1
  (four, each with a `LastDisabledTime` in Unix seconds beside it), 2 (one,
  Intel's, which Task Manager shows as on). This agrees with the Windows
  Runtime's `StartupTaskState` (0 Disabled, 1 DisabledByUser, 2 Enabled,
  3 DisabledByPolicy, 4 EnabledByPolicy); 3 and 4 were not seen. There is
  also a `UserEnabledStartupOnce` DWORD. Still to do by hand: switch one in
  Settings > Apps > Startup and read the value again, and see whether
  writing 2 over 1 (the user's own off) is honoured.
- That Task Manager shows a change Brokey makes to `StartupApproved`, and
  Brokey shows one Task Manager makes. **Read so far:** Task Manager's
  values are 12 bytes as described; besides `02` and `03`, `HKLM`'s
  `SecurityHealth` holds `07`, which is why an odd first byte is read as off
  and an even one as on. `StartupApproved` keeps values for entries whose
  `Run` value has gone; they are not entries. Still to do by hand: switch
  an entry in Task Manager and read it again.
- How many logon and boot tasks COM lists for an ordinary user compared
  with an administrator. **Unelevated:** COM lists 219 tasks, 44 of them
  with an enabled logon or boot trigger, the same as `Get-ScheduledTask`
  unelevated. The elevated count is still to compare.
