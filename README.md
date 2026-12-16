<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/images/banner-paper.png">
    <img src="docs/images/banner.png" alt="Brokey" width="800">
  </picture>
</p>

<p align="center">One store for every way a machine gets software: <b>one search, one install, every source</b>.</p>

![The Brokey window: a search for "steam" with the pacman, AUR and Flatpak editions grouped as one row, the sidebar and the status bar](docs/images/window.png)

## Download

**Brokey 0.1.10** · [All files and checksums](https://github.com/Spillebulle/Brokey/releases/latest)

| System | x86-64 | ARM64 |
|---|---|---|
| Windows 11, Windows 10 | [Installer](https://github.com/Spillebulle/Brokey/releases/download/v0.1.10/brokey-setup-0.1.10-x64.exe) | [Installer](https://github.com/Spillebulle/Brokey/releases/download/v0.1.10/brokey-setup-0.1.10-arm64.exe) |
| Debian, Ubuntu, Mint | [`.deb`](https://github.com/Spillebulle/Brokey/releases/download/v0.1.10/brokey_0.1.10_amd64.deb) | [`.deb`](https://github.com/Spillebulle/Brokey/releases/download/v0.1.10/brokey_0.1.10_arm64.deb) |
| Fedora, openSUSE | [`.rpm`](https://github.com/Spillebulle/Brokey/releases/download/v0.1.10/brokey-0.1.10-1.x86_64.rpm) | [`.rpm`](https://github.com/Spillebulle/Brokey/releases/download/v0.1.10/brokey-0.1.10-1.aarch64.rpm) |
| Arch, CachyOS | [`.pkg.tar.zst`](https://github.com/Spillebulle/Brokey/releases/download/v0.1.10/brokey-bin-0.1.10-1-x86_64.pkg.tar.zst) | |
| Any other Linux | [AppImage](https://github.com/Spillebulle/Brokey/releases/download/v0.1.10/Brokey-0.1.10-x86_64.AppImage) | [AppImage](https://github.com/Spillebulle/Brokey/releases/download/v0.1.10/Brokey-0.1.10-aarch64.AppImage) |

## Install

| System | After downloading |
|---|---|
| Ubuntu, Debian, Mint | `sudo apt install ./brokey_0.1.10_amd64.deb` |
| Fedora, openSUSE | `sudo dnf install ./brokey-0.1.10-1.x86_64.rpm` |
| Arch, CachyOS | `sudo pacman -U ./brokey-bin-0.1.10-1-x86_64.pkg.tar.zst` |
| Any other Linux | `chmod +x Brokey-0.1.10-x86_64.AppImage`, then open it |
| Windows | Open the installer |

The packages keep Brokey up to date through your system's updates by adding the
[Spillebulle archive](https://github.com/Spillebulle/packages). Linux needs WebKitGTK 4.1 and polkit, Windows the
WebView2 runtime (Windows 10 may lack it); the details are in [`docs/install.md`](docs/install.md), and building from
source in [`docs/building.md`](docs/building.md).

## Search

<img src="docs/images/search.png" alt="Search results for gimp: one row for GIMP with its pacman, AUR and Flatpak editions, and the source, kind and sort controls" align="right" width="300">

One box searches pacman, the AUR, Flatpak, Snap, apt, dnf, winget, Chocolatey, Scoop, the Microsoft Store and GitHub
releases at once. The same application from several sources is one row with several editions, and Flathub and the
Snap Store are searched even before Flatpak or snapd is installed.

<br clear="right">

## Details

<img src="docs/images/detail.png" alt="The Steam detail page: a screenshot as backdrop, the icon and name, the edition picker, the facts column and the description" align="right" width="300">

Icons, descriptions and screenshots come from AppStream, Flathub and the stores. The facts column shows the version,
size, licence and last update of the edition in hand, and the dropdown picks which edition to install.

<br clear="right">

## Installing

<img src="docs/images/confirm.png" alt="The install dialog: one package from pacman and one built from the AUR, each step marked with whether it asks for your password" align="right" width="300">

Every install runs through one confirm step and one activity panel, with a progress rail when the total is known and the full log a click
away. Everything that needs root or Administrator goes through one small helper with a closed list of commands, so
the window never runs elevated.

<br clear="right">

## Updates

<img src="docs/images/updates.png" alt="The Updates page: Brokey's own update first, then applications and packages with tick boxes, versions, sizes and the Update all button" align="right" width="300">

Every source is checked without root, and the list updates whole or by selection. On Arch a selection draws a notice,
because partial upgrades are not supported there. Brokey's own update sits at the top and installs the way this copy
was installed.

<br clear="right">

## Installed

<img src="docs/images/installed.png" alt="The Installed page: applications from pacman and the AUR with their versions, Open and Remove buttons" align="right" width="300">

Everything installed, from every source, with Open and Remove on each row. Other applications can send the user
straight to one with `brokey --show <source>:<id>`, as described in [`docs/brokey-handoff.md`](docs/brokey-handoff.md).

<br clear="right">

## Startup

Everything that starts by itself when the machine boots or you sign in, in one list: Run keys, Startup folders, Store
startup tasks, scheduled tasks and services on Windows, and autostart entries, user and system services and timers on
Linux. Each row says which installed application it belongs to, so a Steam entry links to Steam, and says whether it is
running now. Every entry you are allowed to change has a switch. Switching off is always reversible and deletes nothing:
Brokey writes the same value Task Manager does, sets a task's enabled bit, or moves a service from automatic to manual
and remembers what it was. What Windows or the distribution starts is hidden behind Show Windows' own (Show the
system's own on Linux), and stays locked when shown. `brokey startup` lists the same entries in a terminal.

## Drivers and firmware

<img src="docs/images/drivers.png" alt="The Drivers and firmware page: each graphics device with the chwd profiles on offer, and a firmware table from fwupd" align="right" width="300">

On CachyOS each device lists the profiles chwd offers, and firmware updates come from fwupd on every distribution. On
Windows the page lists optional features instead, such as Windows Subsystem for Linux, Hyper-V and the OpenSSH server.

<br clear="right">

## Leftovers

On Windows, removing an application goes on to find what its uninstaller left behind, and moves what you choose to a
holding area for 30 days. More in [`docs/windows.md`](docs/windows.md).

| Marked | Ticked |
|---|---|
| Certain | Yes |
| Likely | Yes |
| Possible | No |
| Your data, such as save games | Never |

## Controls

| Key | Does |
|---|---|
| `Ctrl` `F` or `/` | Focus the search box |
| `Escape` | Clear the search, close a menu or a dialog |
| `Enter` | Open the selected row |
| `Backspace` | Back to the results from a detail page |
| `Ctrl` `,` | Settings |

## Credits

| What | By | Licence |
|---|---|---|
| [Archivo](https://github.com/Omnibus-Type/Archivo), the typeface | Omnibus-Type | SIL Open Font License 1.1 |
| [Lucide](https://lucide.dev), the icons | Lucide Contributors | ISC |

## Licence

GNU General Public License v3.0 or later. See [LICENSE](LICENSE).
