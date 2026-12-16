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
import type { PackageRef, PlanState, PlanStatus, StartupEntry, StartupReport } from "../../types";

/** What a read did: a fresh report is on the page, the read failed, or a newer read answers instead. */
export type LoadOutcome = "applied" | "failed" | "superseded";

interface StartupState {
  report: StartupReport | null;
  /** Whether `report` holds the system's own entries as well. */
  withSystem: boolean;
  loading: boolean;
  /** What the last read failed with; the previous list stays beside it. */
  error: string | null;
  query: string;
  /**
   * Entries switched from this page and not yet read back, with the position
   * asked for. The switch shows that position, disabled, until the list has
   * been read again; never the value read before the switch.
   */
  pending: Record<string, boolean>;
  load: () => Promise<LoadOutcome>;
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
  pending: {},

  load: async () => {
    asked += 1;
    const mine = asked;
    const withSystem = showSystemSetting();
    set({ loading: true });
    try {
      const report = await api.startup(withSystem);
      // A later read answers for the page; an earlier one arriving late does not.
      if (mine !== asked) return "superseded";
      set({ report, withSystem, error: null });
      return "applied";
    } catch (e) {
      if (mine !== asked) return "superseded";
      set({ error: message(e) });
      return "failed";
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
  setPending([entry.id], on);
  void startOps([{ op: "startup", entry: entry.id, on }], `${on ? "Switching on" : "Switching off"} ${entry.name}`, null, { confirm: false }).then((id) => {
    // Refused before it started (the entry changed since the list was read): the list is read again.
    if (id === null) void settle([entry.id]);
  });
}

function setPending(ids: string[], on: boolean | null): void {
  const next = { ...useStartup.getState().pending };
  for (const id of ids) {
    if (on === null) delete next[id];
    else next[id] = on;
  }
  useStartup.setState({ pending: next });
}

/** Read the list again, then let the switches show what was read. */
async function settle(ids: string[]): Promise<LoadOutcome> {
  const outcome = await useStartup.getState().load();
  setPending(ids, null);
  return outcome;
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
  const outcome = await settle([...wanted.keys()]);
  if (outcome === "failed") {
    toast("The list could not be read again. Press Refresh to try, and it will show what the switch did.", "caution");
    return;
  }
  // A newer read answers for the page; comparing would be against a list that is not the fresh one.
  if (outcome === "superseded") return;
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
// Only a change of a plan's state is acted on; every event appended to a plan also notifies.
const lastState = new Map<string, PlanState>();
useActivity.subscribe((state) => {
  for (const status of Object.values(state.plans)) {
    const id = status.plan.id;
    if (lastState.get(id) === status.state) continue;
    lastState.set(id, status.state);
    if (status.state !== "failed" && status.state !== "cancelled") continue;
    const asked = askedOf(status);
    if (asked.size > 0) void settle([...asked.keys()]);
  }
});
