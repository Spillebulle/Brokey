// What the Startup page knows, kept for the session: the last report, the
// filter, and whether the system's own entries are asked for. The Installed
// and application pages read the same report to say what starts with an
// application, so it is asked for once and shared.
//
// A switch is a plan started with no confirm step. When a plan that switched
// entries ends well, the list is read again and the page draws what was read,
// never what was asked; where the two differ a toast says so.

import { create } from "zustand";
import { startOps } from "../../activity/flow";
import { onPlanDone, useActivity } from "../../activity/store";
import * as api from "../../api";
import { toast } from "../../components/toastStore";
import { useShell } from "../../shell/store";
import type { PackageRef, PlanStatus, StartupEntry, StartupReport } from "../../types";

interface StartupState {
  report: StartupReport | null;
  /** Whether `report` holds the system's own entries as well. */
  withSystem: boolean;
  loading: boolean;
  /** What the last read failed with; the previous list stays beside it. */
  error: string | null;
  query: string;
  load: () => Promise<void>;
  /** Read once if nothing has been read yet: for the pages that only link here. */
  ensure: () => void;
  setQuery: (query: string) => void;
}

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** The setting, off until the settings say otherwise. */
export function showSystemSetting(): boolean {
  return useShell.getState().settings?.show_system_startup ?? false;
}

let asked = 0;

export const useStartup = create<StartupState>((set, get) => ({
  report: null,
  withSystem: false,
  loading: false,
  error: null,
  query: "",

  load: async () => {
    asked += 1;
    const mine = asked;
    const withSystem = showSystemSetting();
    set({ loading: true });
    try {
      const report = await api.startup(withSystem);
      // A later read answers for the page; an earlier one arriving late does not.
      if (mine !== asked) return;
      set({ report, withSystem, error: null });
    } catch (e) {
      if (mine !== asked) return;
      set({ error: message(e) });
    } finally {
      if (mine === asked) set({ loading: false });
    }
  },

  ensure: () => {
    const { report, loading } = get();
    if (!report && !loading) void get().load();
  },

  setQuery: (query) => set({ query }),
}));

/** Windows ids fold case, as the sources themselves compare them. */
function sameRef(a: PackageRef, b: PackageRef): boolean {
  if (a.source !== b.source) return false;
  const folds = a.source === "arp" || a.source === "winget" || a.source === "choco" || a.source === "scoop" || a.source === "msix";
  return folds ? a.id.toLowerCase() === b.id.toLowerCase() : a.id === b.id;
}

/** The entries an installed package owns, from the report already read. */
export function entriesFor(report: StartupReport | null, ref: PackageRef): StartupEntry[] {
  if (!report) return [];
  return report.entries.filter((e) => e.owner !== null && sameRef(e.owner.package, ref));
}

/** "Starts with Windows" or, on Linux, "Starts when you sign in": the badge and the fact's name. */
export function startsLabel(windows: boolean): string {
  return windows ? "Starts with Windows" : "Starts when you sign in";
}

/** Switch an entry on or off at once: a plan with no confirm step, tracked in the activity panel. */
export function switchEntry(entry: StartupEntry, on: boolean): void {
  void startOps([{ op: "startup", entry: entry.id, on }], `${on ? "Switching on" : "Switching off"} ${entry.name}`, null, { confirm: false }).then((id) => {
    // Refused before it started (the entry changed since the list was read): the list is read again.
    if (id === null) void useStartup.getState().load();
  });
}

/** What a finished plan asked for: entry id to on or off. */
function askedOf(status: PlanStatus): Map<string, boolean> {
  const out = new Map<string, boolean>();
  for (const op of status.plan.ops) if (op.op === "startup") out.set(op.entry, op.on);
  return out;
}

/** Read the list again after a switch, and say so where what was read is not what was asked. */
async function readBack(status: PlanStatus): Promise<void> {
  const wanted = askedOf(status);
  if (wanted.size === 0) return;
  const before = useStartup.getState().report;
  await useStartup.getState().load();
  const after = useStartup.getState().report;
  if (!after) return;
  for (const [id, on] of wanted) {
    const now = after.entries.find((e) => e.id === id);
    const name = now?.name ?? before?.entries.find((e) => e.id === id)?.name ?? "The entry";
    if (!now) {
      toast(`${name} is no longer in the list. Something removed it while it was being switched.`, "caution");
    } else if (now.on !== on) {
      toast(`${name} is still ${now.on ? "on" : "off"}. Something switched it back, so the list shows what was read.`, "caution");
    }
  }
}

onPlanDone((status) => void readBack(status));

// A switch that failed or was cancelled changed nothing, or not all it meant to: read what is true now.
const ended = new Set<string>();
useActivity.subscribe((state) => {
  for (const status of Object.values(state.plans)) {
    if ((status.state !== "failed" && status.state !== "cancelled") || ended.has(status.plan.id)) continue;
    ended.add(status.plan.id);
    if (askedOf(status).size > 0) void useStartup.getState().load();
  }
});
