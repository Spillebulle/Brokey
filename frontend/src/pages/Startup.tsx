// Startup: everything that starts by itself when the machine starts or the
// user signs in, grouped by when, each with what it belongs to and a switch.
// By default the list is what the user and their applications added; the
// toolbar's switch, remembered in settings, adds Windows' own (the system's
// own on Linux), drawn the same way with the switch locked. A switch starts
// a plan with no confirm step; the list is read again after it, and the row
// shows what was read (pages/startup/store.ts).

import { Clock, LogIn, Power, RefreshCw, Terminal } from "lucide-react";
import { useEffect, useMemo, type ReactNode } from "react";
import { Button, Count, EmptyState, ICON, ICON_EMPTY, ICON_LG, Notice, Panel, SearchField, Skeleton, SkeletonAppRows, Toggle } from "../components";
import { plural } from "../format";
import { selectIsWindows, useShell } from "../shell/store";
import type { StartupEntry, StartupWhen } from "../types";
import { off } from "./lists/shared";
import { StartupRow } from "./startup/StartupRow";
import { useStartup } from "./startup/store";
import { matches, WHEN_ORDER, whenTitle } from "./startup/words";
import "./lists/lists.css";
import "./startup/startup.css";

const WHEN_ICON: Record<StartupWhen, ReactNode> = {
  sign_in: <LogIn {...ICON_LG} aria-hidden="true" />,
  boot: <Power {...ICON_LG} aria-hidden="true" />,
  shell_start: <Terminal {...ICON_LG} aria-hidden="true" />,
};

function byName(a: StartupEntry, b: StartupEntry): number {
  return a.name.localeCompare(b.name);
}

/** "14 entries, 9 of them on. Windows' own are hidden." */
function HeadLine({ entries, withSystem, windows, loading }: { entries: StartupEntry[] | null; withSystem: boolean; windows: boolean; loading: boolean }) {
  if (!entries) return loading ? <Skeleton width="40%" /> : null;
  const on = entries.filter((e) => e.on).length;
  const own = windows ? "Windows' own" : "The system's own";
  return (
    <>
      <Count value={entries.length} /> {entries.length === 1 ? "entry" : "entries"}, <Count value={on} /> of them on.{" "}
      {withSystem ? `${own} are listed too, and cannot be switched.` : `${own} are hidden.`}
      {loading ? " Reading the list again…" : ""}
    </>
  );
}

export function StartupPage() {
  const windows = useShell(selectIsWindows);
  const settings = useShell((s) => s.settings);
  const saveSettings = useShell((s) => s.saveSettings);
  const openEntry = useShell((s) => s.openStartupEntry);
  const report = useStartup((s) => s.report);
  const withSystem = useStartup((s) => s.withSystem);
  const loading = useStartup((s) => s.loading);
  const error = useStartup((s) => s.error);
  const query = useStartup((s) => s.query);
  const { load, setQuery } = useStartup.getState();
  const showSystem = settings?.show_system_startup ?? false;
  const settingsLoaded = settings !== null;

  // Read on every visit, once the setting is known; coming back shows the last list at once meanwhile.
  useEffect(() => {
    if (settingsLoaded) void load();
  }, [load, settingsLoaded, showSystem]);

  const setShowSystem = (on: boolean) => {
    // The setting is saved, and the effect above reads the list again with it.
    void saveSettings({ show_system_startup: on }).catch(() => undefined);
  };

  const shown = useMemo(() => (report?.entries ?? []).filter((e) => matches(e, query)), [report, query]);
  const groups = useMemo(
    () =>
      WHEN_ORDER.map((when) => ({ when, entries: shown.filter((e) => e.when === when).sort(byName) })).filter(
        // "When a shell starts" only when it has entries; the other two always, so an empty one says so.
        (g) => g.entries.length > 0 || (g.when !== "shell_start" && query.trim() === ""),
      ),
    [shown, query],
  );

  const showLabel = windows ? "Show Windows' own" : "Show the system's own";
  const showNote = windows
    ? "Lists what Windows itself starts as well. Those cannot be switched off here."
    : "Lists what the distribution and the desktop start as well. Those cannot be switched off here.";

  let body: ReactNode;
  if (!report) {
    body = loading ? (
      <div className="bk-well">
        <SkeletonAppRows count={8} />
      </div>
    ) : null;
  } else if (!report.available) {
    body = (
      <EmptyState fill icon={<Power {...ICON_EMPTY} aria-hidden="true" />}>
        {report.note ?? "Brokey cannot read what starts on this machine."}
      </EmptyState>
    );
  } else if (report.entries.length === 0) {
    body = (
      <EmptyState fill icon={<Power {...ICON_EMPTY} aria-hidden="true" />}>
        Nothing starts by itself that Brokey can read.
      </EmptyState>
    );
  } else if (shown.length === 0) {
    body = (
      <EmptyState fill icon={<Power {...ICON_EMPTY} aria-hidden="true" />} action={<Button onClick={() => setQuery("")}>Clear filter</Button>}>
        No entry matches {query.trim()}.
      </EmptyState>
    );
  } else {
    body = groups.map((g) => (
      <Panel key={g.when} title={whenTitle(g.when)} icon={WHEN_ICON[g.when]} count={g.entries.length}>
        {g.entries.length === 0 ? (
          <EmptyState icon={<Clock {...ICON_EMPTY} aria-hidden="true" />}>Nothing listed starts at this point.</EmptyState>
        ) : (
          <div className="su-rows">
            {g.entries.map((entry) => (
              <StartupRow key={entry.id} entry={entry} onOpen={(e) => openEntry(e.id)} />
            ))}
          </div>
        )}
      </Panel>
    ));
  }

  return (
    <div className="bl-page">
      <div className="bk-toolbar bl-toolbar">
        <SearchField label="Filter startup entries" value={query} onChange={setQuery} placeholder="Filter by name, owner or command" width="calc(var(--s6) * 8)" />
        <span className="su-toolbar-switch" title={showNote}>
          <span>{showLabel}</span>
          <Toggle label={showLabel} on={showSystem} onChange={setShowSystem} />
        </span>
        <div className="bk-toolbar-end">
          {report ? (
            <span className="bk-small bk-dim">
              <Count value={shown.length} /> shown
            </span>
          ) : null}
          <Button kind="outline" icon={<RefreshCw {...ICON} aria-hidden="true" />} title="Read the list again." onClick={() => void load()} {...off(loading, "The list is being read now.")}>
            Refresh
          </Button>
        </div>
      </div>
      <div className="bk-page bl-body">
        <div className="bk-page-head">
          <h1 className="bk-page-title">Startup</h1>
          <div className="bk-page-sub">
            <HeadLine entries={report?.entries ?? null} withSystem={withSystem} windows={windows} loading={loading} />
          </div>
        </div>
        {error ? (
          <Notice
            actions={
              <Button kind="ghost" onClick={() => void load()}>
                Try again
              </Button>
            }
          >
            {error}
          </Notice>
        ) : null}
        {body}
        {report && report.unreadable.length > 0 ? (
          <ul className="su-unreadable" aria-label={plural(report.unreadable.length, "thing that could not be read", "things that could not be read")}>
            {report.unreadable.map((sentence) => (
              <li key={sentence}>{sentence}</li>
            ))}
          </ul>
        ) : null}
      </div>
    </div>
  );
}
