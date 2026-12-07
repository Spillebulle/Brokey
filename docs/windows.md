# Brokey on Windows

Two parts of Brokey exist only on Windows: clearing what an uninstaller leaves behind, and the Features page.

## Leftovers after a removal

On Windows, removing an application does not stop at its uninstaller. Brokey
notes where the application lives before the uninstaller runs, waits until it
has really finished, and then looks for what it left behind: its folder, its
folders in AppData and ProgramData, its registry keys, Start menu shortcuts
that now point at nothing, and services, scheduled tasks and firewall rules
that run something from its folder. The list says how sure Brokey is of each
item, **Certain**, **Likely**, **Possible** or **Your data**, and ticks only
the first two. Save games and documents are offered but never ticked.

Anything another installed application still uses is kept, and the list says
how many items were kept and why. Folders OneDrive syncs are never offered.
What you choose is moved to a holding area rather than deleted: Settings lists
it, puts it back with **Restore**, deletes it with **Delete now**, and Brokey
empties anything older than 30 days by itself. Items from Program Files or the
machine's registry need Administrator to move, restore or delete.

When an uninstaller is missing or fails, an Add/Remove Programs entry's page
offers **Forced removal**, which does not run the uninstaller and clears the
same list, including a Windows Installer product's own registration so it can
be installed again. A Steam game is removed by Steam itself, which asks you to
confirm.

`brokey leftovers <source>:<id>` shows, for an application that is still
installed, what would be offered and what would be kept, and changes nothing.

## Windows features

On Windows, Windows Update looks after drivers and firmware, so the Drivers
slot is the Features page instead. It lists every optional feature Windows
reports, with Windows Subsystem for Linux, Virtual Machine Platform, Hyper-V,
Windows Sandbox, Windows Hypervisor Platform, .NET Framework 3.5 and the
OpenSSH client and server first, and those are found by search as well.
Turning one on or off asks to allow it as Administrator. When Windows needs a
restart to finish the change, the end of the transaction says so; Brokey never
restarts the machine. `brokey features` lists them in a terminal.
