# Installing Brokey

The [README](../README.md) has the download table and one command per system. This page is the detail around them.

## Updates through the Spillebulle archive

The `.deb`, the `.rpm` and the Arch package add the
[Spillebulle archive](https://spillebulle.github.io/packages/) as they install,
so `apt upgrade`, `sudo pacman -Syu` on Arch and CachyOS, or your usual system
update carries Brokey along with everything else. On Arch the package appends a
`[spillebulle]` section to `/etc/pacman.conf` and trusts the archive's key;
removing Brokey leaves both for the other applications from the archive. The
archive's page says how to add it by hand, and how to keep it off.

Brokey also checks for its own new versions when it starts and shows a notice
with the release notes. You can turn that off in **Settings**.

## Linux

You need WebKitGTK 4.1 and polkit, which every desktop distribution ships and
the packages pull in. Installing asks for your password through the same prompt
your desktop uses for everything else, and the confirm step says beforehand how
many times it will ask.

A Flatpak of Brokey itself is not published: a sandboxed store cannot reach the
helper that installs packages.

## Windows

The setup executable is Brokey with an MSI carried inside it: double-click it,
allow the change when Windows asks, and it installs Brokey for everyone on the
machine and puts it in the Start menu. It does not start Brokey for you; the
window says when the install is done and you open Brokey from the Start menu.
The `.msi` it carries is published beside it on the release page, for anyone
deploying Brokey across a fleet with the tools that expect one.

You also need the Microsoft Edge WebView2 runtime, because Brokey's window is a
WebView. Windows 11 has it already. Windows 10 may not, and the installer
neither installs it nor checks for it, so on a Windows 10 machine without it
Brokey installs and then will not start: creating the window fails before it is
ever shown, so nothing appears. Install the WebView2 Evergreen runtime from
Microsoft first if you are not sure.

If something goes wrong after installing, see [troubleshooting](troubleshooting.md).
