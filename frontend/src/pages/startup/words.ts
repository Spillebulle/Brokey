// The words the Startup page draws for an entry's kind and time, and the
// program's file name when nothing owns it.

import type { StartupEntry, StartupKind, StartupWhen } from "../../types";

const KIND: Record<StartupKind, string> = {
  run_key: "Run key",
  run_once: "Run once",
  startup_folder: "Startup folder",
  store_app: "Store app",
  task: "Task",
  service: "Service",
  cmd_auto_run: "Command Processor",
  policy_script: "Policy script",
  winlogon: "Winlogon",
  power_shell_profile: "PowerShell profile",
  autostart: "Autostart",
  kde_script: "KDE script",
  user_unit: "User service",
  system_unit: "System service",
  timer: "Timer",
  shell_file: "Shell file",
  cron_reboot: "cron @reboot",
  rc_local: "rc.local",
};

export function kindWord(kind: StartupKind): string {
  return KIND[kind];
}

/** The panels, in the order the page draws them. */
export const WHEN_ORDER: StartupWhen[] = ["sign_in", "boot", "shell_start"];

export function whenTitle(when: StartupWhen): string {
  switch (when) {
    case "sign_in":
      return "When you sign in";
    case "boot":
      return "When the machine starts";
    case "shell_start":
      return "When a shell starts";
  }
}

function basename(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

/** The program a command starts, as written: a quoted path, or everything up to the first space. */
function program(command: string): string {
  const text = command.trim();
  if (text.startsWith('"')) {
    const end = text.indexOf('"', 1);
    return end > 0 ? text.slice(1, end) : text.slice(1);
  }
  // An unquoted Windows path with spaces (C:\Program Files\X\x.exe /min) ends at its extension, as Windows reads it.
  const ending = /^.*?\.(exe|com|bat|cmd|ps1|vbs|js|lnk)(?=\s|$)/i.exec(text);
  if (ending) return ending[0];
  const space = text.indexOf(" ");
  return space > 0 ? text.slice(0, space) : text;
}

/** The file name a row shows when nothing owns the entry: the script for an interpreter, else the program. */
export function programName(entry: StartupEntry): string {
  return basename(entry.script ?? program(entry.command));
}

/** Whether the filter names this entry: its name, owner, publisher, command or kind. */
export function matches(entry: StartupEntry, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  return [entry.name, entry.owner?.name ?? "", entry.publisher ?? "", entry.command, kindWord(entry.kind)].some((s) => s.toLowerCase().includes(q));
}
