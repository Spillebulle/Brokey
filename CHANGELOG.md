# Changelog

Newest first. Each section is the release's notes, published verbatim.

## 0.1.13

- Brokey and its installer no longer need Microsoft's Visual C++ runtime, which a fresh Windows may not have. Before, they could not start there.
- On Windows, Brokey now updates itself. When a newer version is out it shows the release's notes with Update now, Not now and Never ask again. Update now downloads it and compares it with the size and the SHA-256 GitHub reports, then Brokey closes, Windows asks for permission once, and the new version starts by itself. Cancel works until Brokey closes, and then nothing has been installed. This starts with the next update after this one: this version still has to be installed by hand.
- Security: the installer now starts Windows Installer and Explorer by their full paths and takes its libraries only from the Windows folder. Before, a file with the right name lying beside a downloaded setup could be started in their place.
- An update never closes Brokey in the middle of a change. It waits, and says what for.
- If an update fails, the version you had is still there, and the window says what went wrong with Try again and the releases page. Before, a failed installation over an older version could leave the machine without Brokey.
- The installer never restarts Windows by itself. If Windows wants a restart, it says so.
- The installer's window follows the light or dark theme, shows its steps, and works with the keyboard.
- Before Brokey asks GitHub about its own new versions for the first time, it says so and lets you decline. It shows this once, also if you already use Brokey, unless you had switched the check off. The setting is called Check for new versions of Brokey on start-up.

## 0.1.11

- On Arch, a package built from the AUR no longer blocks a system update. When an update replaces a library such a package was built against, Brokey sees it before it starts, updates the system and builds the package again in the same change, and the confirm step says which package, why, and that it does not work until it is built. This covers every install and update that brings the system up to date, not only Update all.
- When a package in the way cannot be built again, because the AUR does not have it, its recipe still asks for the old library, or it is held back in pacman.conf, nothing is started, and the message names the package, what it needs and what you can do. Before, the message was only "could not satisfy dependencies".
- If a build fails after the update, the message says that the system is updated, which package does not work yet and what else uses it. The package stays listed under Updates until it is built.
- After an update, Brokey names AUR packages whose programs ask for a library that is gone although pacman saw nothing wrong, and lists them under Updates, where Update builds them again.

## 0.1.10

- A new Startup page lists everything that starts by itself when you sign in or the machine starts. On Windows that is the Run keys, the Startup folders, Store apps, scheduled tasks, services and logon scripts, some of which Task Manager does not show; on Linux, autostart entries, user and system services and timers, and login scripts.
- Each entry says which installed application it belongs to, with that application's icon and a link to its page, and whether it is running now.
- An entry you may change has a switch. Switching off deletes nothing and on Windows writes the same value Task Manager does, so the two agree. A service is set to start manually rather than disabled, and Brokey remembers how it started, so switching it on restores exactly that.
- What Windows or your distribution starts itself is hidden behind Show Windows' own (Show the system's own on Linux) and stays locked when shown. Store apps are listed with their state and are switched in Windows Settings for now.
- Brokey asks for Administrator, or for your password on Linux, once per window rather than for every change. After the first time it keeps its helper until you close Brokey, and still checks every change against its list of what may run.
- `brokey startup` lists the same entries in a terminal; `brokey startup --all` includes the system's own.

## 0.1.9

- Searching GitHub finds Spillebulle's own applications by name, such as Umber, Muster, Heft and Windup, and lists them first. Before, a search for one of them could miss it among better-known repositories with similar names.

## 0.1.8

- Removing an application on Windows clears what its uninstaller left behind. Brokey notes where the application lives before the uninstaller runs, waits until it has really finished, then lists its leftover folders, registry keys, shortcuts, services, scheduled tasks and firewall rules, each marked Certain, Likely, Possible or Your data. Only Certain and Likely are ticked, and save games and documents never are. Anything another installed application still uses is kept, and the list says so. Folders OneDrive syncs are never offered. A Steam game's leftovers are looked for in its own library folder, found through Steam's library list, and nothing of Steam's or of another game's is ever on its list.
- What you clear is moved to a holding area, not deleted. Settings lists it with Restore and Delete now, and Brokey empties anything older than 30 days by itself. Items from Program Files or the machine's registry ask for Administrator once, together with the rest of the change.
- Clearing asks again who uses what, so anything installed while the list was open keeps what it uses, and the confirm says what is left and why. A firewall rule is cleared by its own id, so another application's rule with the same name stays. A service or scheduled task that Windows could only put back with a password is left where it is.
- When an uninstaller is missing or fails, an Add/Remove Programs entry offers Forced removal, which does not run the uninstaller and clears the same list. For a Windows Installer product it also clears the product's registration, so it can be installed again.
- A Steam game is removed by Steam itself, which shows its own confirmation. An uninstaller in a folder your account can change, such as Steam's own, is started as you, and Windows asks about that program itself instead of Brokey elevating a file that could have been replaced. While an uninstaller is open, the panel waits with It has finished and Stop waiting.
- Another application can open Brokey on one installed application with `brokey --show <source>:<id>`, for example `brokey --show winget:Valve.Steam` or `brokey --show arp:HKLM32\Steam`. Brokey opens that application's page with the edition selected and its Remove button focused, and removes nothing until you press it and confirm. If Brokey is already open, the running window comes forward and goes to the page. If nothing installed matches, Installed opens with a notice naming the reference. A reference Brokey does not understand exits with code 2 and a sentence on standard error, and opens no window. `docs/brokey-handoff.md` is the contract; Heft uses it for Uninstall with Brokey.
- The Windows installer registers `brokey.exe` under App Paths, so `Win+R` finds `brokey` and other applications can find where Brokey is installed.
- The Microsoft Store is a source on Windows. Store and MSIX applications installed for you are listed, opened from their own Start menu entry and removed without asking for Administrator; frameworks, codecs and the parts of Windows that cannot be removed are left out. Search asks the Store itself, results show the Store's own icons, and a detail page has the Store's description, screenshots and rating. Installing goes through winget, which is set up first where it is missing.
- GitHub releases work on Windows. Brokey picks the build for your machine, preferring an `.msi`, then a setup program, then a bare program or a Windows `.zip`, and checks each download against the checksum GitHub publishes. An `.msi` is installed by Windows Installer, which asks for permission itself when the package is for every user; a setup program opens in its own window; a bare program or a `.zip` is placed in your Programs folder under Brokey, for you alone.
- Windows features: on Windows the Drivers page is the Features page, listing Windows Subsystem for Linux, Virtual Machine Platform, Hyper-V, Windows Sandbox, the OpenSSH client and server and every other optional feature, with Turn on and Turn off. When Windows needs a restart to finish, the end of the change says so; Brokey never restarts the machine. `brokey features` lists them in a terminal.
- Open works on Windows. It opens the shortcut an application's installer put in the Start menu, a Store application's own entry, or a Scoop program, and starts it as you even when Brokey itself was started as Administrator. Command-line tools, and applications whose installer made no shortcut into their own folder, have no Open button.
- More of what is installed on Windows is matched to its winget package, because Brokey now normalises names the way winget does: on the reference machine 93 Add/Remove Programs entries are matched where 81 were, and 58 updates found where 53 were. An application whose Add/Remove Programs name carries its version is no longer listed twice.
- A winget package whose manifest offers an installer for one user is installed that way, without asking for Administrator. Pressing refresh downloads winget's catalogue again whatever its age.
- Removing an application from Add/Remove Programs whose uninstaller path has spaces and no quotes, which Steam, Plex, WinRAR and Tesseract write, now names the right program. Before, Brokey cut the path at the first space.
- Setting winget up installs the packages it depends on as well, checked against the checksums Microsoft publishes, so it works on Windows Server, Windows Sandbox and other machines that lack them. When winget cannot be set up, Brokey says whether it is already installed or Microsoft could not be reached.
- Brokey recognises its own Windows installation, so its update notice says to run the new setup executable rather than that it cannot tell how Brokey was installed. A package manager's edition of an application now ranks ahead of its bare Add/Remove Programs entry.
- An Add/Remove Programs entry whose `SystemComponent` or `WindowsInstaller` value is written as text rather than a number is read correctly, so a runtime is no longer listed as an application and an MSI is removed quietly.
- A winget application's detail page shows Remove for an installed edition again; it showed Install once the manifest had loaded.
- `brokey leftovers <source>:<id>` shows, for an application that is still installed, what Brokey would offer to clear after removing it and what it would keep because other applications use it, with how sure it is of each. It changes nothing. Windows only.

## 0.1.7

- The Arch package adds the Spillebulle archive as it installs, so `sudo pacman -Syu` and the Updates page carry Brokey along with everything else on Arch, CachyOS, EndeavourOS and Manjaro. It appends a `[spillebulle]` section to the end of `/etc/pacman.conf`, after your distribution's repositories, writes `/etc/pacman.d/spillebulle` and trusts the archive's key with pacman-key. Removing Brokey leaves them in place for the other applications from the archive; `sudo touch /etc/pacman.d/spillebulle.disabled` before installing keeps the archive off.
- On a machine with the archive, Brokey's own update notice says the new version arrives through pacman. Without it, Brokey still downloads the release's package and installs it with pacman, and that package adds the archive.
- The .deb keeps the archive's key under its own name, `/usr/share/brokey/spillebulle-archive.gpg`, and writes the shared keyring to `/etc/apt/keyrings/spillebulle-archive.gpg`. A source written by an older package from the archive is pointed at the new keyring, so apt keeps working when that package is upgraded or removed.

## 0.1.6

- An install asks for your password once, and only when it needs to. Brokey keeps one helper for the whole change, so an AUR build that takes an hour between installing its dependencies and installing the result no longer asks a second or third time.
- AUR packages are built by Brokey itself rather than by paru or yay, which asked for the password on their own outside Brokey's list of what may run as root. Brokey finds dependencies that are themselves on the AUR and builds them first, imports the keys a package's sources are signed with, installs only the package you asked for from a split package, and installs base-devel and git the first time a build needs them. The AUR helper setting is gone.
- An AUR build brings the system up to date first, as a repository install always has, instead of installing dependencies from package lists that may be weeks old.
- A failed install says why: pacman's database is in use, a mirror could not be reached, two packages conflict and which one to remove, a file is already on disk, the keyring is out of date, a package has left the repositories, the disk is full, or a build failed. Before, nearly every failure read "failed with exit code 1".
- Changes run one at a time. A second install waits for the first, and an install waits while Pamac or a terminal is using pacman, instead of failing at once with "unable to lock database".
- Before an install from the Arch repositories or the AUR, the confirm step says how many pending system updates come with it, and that a restart follows when the kernel or a graphics driver is among them. After a change, Brokey says when a restart is needed and when an update saved a configuration file as .pacnew beside yours.
- The progress bar moves from the first package of a large pacman transaction. It used to stay empty until the tenth.
- A -git package's page says that Brokey cannot tell when it has new commits, and has a Rebuild button that builds the latest.
- When nothing on the desktop can ask for a password, the message says to install a polkit agent on a window manager such as Sway, i3 or Hyprland, where logging out changes nothing.
- One unreadable repository database no longer takes every pacman search and update down with it: that repository is left out, and the source says so. Databases compressed with xz are read.
- Snap on Arch enables snapd's AppArmor service when AppArmor is on, and a classic snap is no longer installed as a strict one when the Snap Store cannot be reached; Brokey says so instead.
- Installing from GitHub releases checks each download against the checksum GitHub publishes, installs fuse2 when an AppImage needs it, can update a Flatpak bundle in place, and a package installed this way is no longer also listed under the AUR.

## 0.1.5

- Windows joins the platforms Brokey installs, updates and removes software on, through winget, Add or remove programs, Chocolatey and Scoop. The window never elevates: it builds the plan and a helper runs the privileged steps, costing one prompt per stretch that needs Administrator.
- There is a Windows installer for the first time: an MSI, and a setup executable that carries it and installs on a double-click. Brokey appears in Add or remove programs and can be removed from there. The `.msi` is published beside the setup executable for anyone deploying Brokey across a fleet.
- winget's catalogue is downloaded and read by Brokey itself, so search works on a machine that has never had winget installed.
- An installed application on Windows shows its own icon, read out of the file its Add or remove programs entry points at and cached as a picture the page can draw, and a winget package's detail page shows the description from its manifest.
- Chocolatey and Scoop join winget and Add or remove programs as Windows sources, so one search covers all four. Both are searched whether or not the tool is on the machine, because Chocolatey's community feed and Scoop's main bucket answer over HTTP. Installing, updating and removing through either needs the tool itself, and the sources list says which one is missing and what that costs.
- Still missing on Windows: a search result has no icon unless the Chocolatey package behind it names one, an entry whose Add or remove programs name carries its version is listed more than once, the Microsoft Store is not there yet, and the installer neither installs nor checks for the Microsoft Edge WebView2 runtime that Brokey's window needs. Windows 11 has that runtime already; on a Windows 10 machine that does not, install the WebView2 Evergreen runtime from Microsoft before installing Brokey. Windows self-update is not in this release either: an installed copy is told to update the way it was installed, which for now means running the next setup executable by hand.

## 0.1.4

- On Debian, Ubuntu and Pop!_OS the Updates page lists what apt will actually install. Before, it listed every newer version in the package lists, including ones apt keeps back because of Pop!_OS's pinned repository, backports or Ubuntu's phased updates, and updating them did nothing.
- Update all on apt also installs the new packages an update needs, as `apt upgrade` does, instead of keeping those updates back.

## 0.1.3

- The .deb installs beside Umber, Muster and any other application from the Spillebulle archive. 0.1.2 and earlier refused, because each package claimed the archive's key as its own file.

## 0.1.2

- The Update Brokey button appears in the notice for a new version. In 0.1.0 and 0.1.1 the notice said what would happen but had nothing to click, so install 0.1.2 by hand once; updates work from the notice after that.
- Settings says how this copy was installed, and says so when GitHub could not be asked instead of claiming Brokey is up to date.
- After Brokey updates itself, a notice says to restart it.

## 0.1.1

- Installed applications are recognised as applications on every Arch machine, from the desktop entry their package installs, with the name, icon and categories their launcher shows. Before, only a machine with the AppStream catalogue installed saw them, and AUR applications never counted.
- The Arch packages now depend on archlinux-appstream-data, so names, icons, descriptions and screenshots appear for repository packages you have not installed yet. The .deb and .rpm recommend the same catalogue.

## 0.1.0

- Search across pacman, the AUR, Flatpak and Snap from one box, with the same application from several sources shown as one row.
- Install, remove and update through one flow, with one password prompt per batch. On Arch every install or update runs the full system upgrade with the package included, because Arch supports nothing less.
- An Updates page that checks every source, lets you update everything or a selection, and says when a selection would be a partial upgrade on Arch.
- Application icons, descriptions and screenshots from AppStream and Flathub.
- The AUR search passes over words the AUR refuses as too common and says so when every word is.
- Flathub and the Snap Store are searched before Flatpak or snapd is installed. Installing from them sets the tool up first, and Settings has a button to set either up on its own.
- The Flatpak installation and AUR helper settings now take effect.
- The confirm step says how many times you may be asked for your password, and marks the steps that ask.
- Open an installed application from Brokey: from the toast when an install finishes, on its page, and on the Installed list.
- After Flatpak or snapd is set up, Brokey says that the launcher lists their applications only after you log out and back in once.
- Drivers through chwd on CachyOS and firmware through fwupd.
- Brokey checks for its own new versions and installs them the way this copy was installed.
