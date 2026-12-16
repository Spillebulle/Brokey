// One startup entry, in the shape of the application page so the two read
// alike: a hero with the icon, the name, the publisher, the owner and the
// switch as the one control; then what Brokey could read about it as facts,
// the script's first lines when it is a script, and the owner's own row, from
// which the application can be updated or removed.

import { ChevronLeft, Copy, Power } from "lucide-react";
import { Fragment, useEffect, useState, type ReactNode } from "react";
import * as api from "../../api";
import { AppIcon, AppRow, Badge, Button, EmptyState, ICON, ICON_EMPTY, IconButton, Notice, Skeleton, toast } from "../../components";
import { looksNumeric } from "../../format";
import { useShell } from "../../shell/store";
import type { App, StartupDetail as Detail, StartupEntry } from "../../types";
import { rememberApp } from "../search/store";
import { EntrySwitch, OwnerLine, useStateWords } from "./StartupRow";
import { useStartup } from "./store";
import { kindWord, whenTitle } from "./words";
import "../app/app.css";
import "./startup.css";

interface Fact {
  key: string;
  value: ReactNode;
}

function copy(label: string, value: string) {
  if (!navigator.clipboard) {
    toast("The clipboard cannot be reached from here. Select the text and copy it instead.", "caution");
    return;
  }
  navigator.clipboard.writeText(value).then(
    () => toast(`${label} copied.`, "good"),
    () => toast("The clipboard refused the text. Select it and copy it instead.", "caution"),
  );
}

function CopyButton({ label, value }: { label: string; value: string }) {
  return <IconButton size="sm" label={`Copy the ${label.toLowerCase()}`} icon={<Copy {...ICON} aria-hidden="true" />} onClick={() => copy(label, value)} />;
}

/** A figure, or a path or key that can be copied, is set in the figure face; a sentence is not. */
function FactText({ value, mono }: { value: string; mono?: boolean }) {
  return <span className={mono || looksNumeric(value) ? "su-fact-text mono" : "su-fact-text"}>{value}</span>;
}

function factsOf(detail: Detail, entry: StartupEntry, reveal: () => void): Fact[] {
  const out: Fact[] = [{ key: "Starts", value: whenTitle(entry.when) }];
  for (const f of detail.facts) {
    out.push({
      key: f.label,
      value: (
        <span className="su-fact-value">
          <FactText value={f.value} mono={f.copy} />
          {f.copy ? <CopyButton label={f.label} value={f.value} /> : null}
        </span>
      ),
    });
  }
  out.push({
    key: "Registered in",
    value: (
      <span className="su-fact-value">
        <FactText value={detail.location} mono />
        <CopyButton label="Location" value={detail.location} />
        {detail.open ? (
          <button type="button" className="su-link" title={`Opens ${detail.open}.`} onClick={reveal}>
            Open the folder
          </button>
        ) : null}
      </span>
    ),
  });
  if (detail.running !== null) out.push({ key: "Running now", value: detail.running ? "Yes" : "No" });
  return out;
}

function FactList({ items }: { items: Fact[] }) {
  return (
    <dl className="bk-facts su-facts">
      {items.map((f, i) => (
        <Fragment key={`${f.key}-${i}`}>
          <dt>{f.key}</dt>
          <dd>{f.value}</dd>
        </Fragment>
      ))}
    </dl>
  );
}

function FactSkeleton() {
  return (
    <div className="bk-appdetail-skel" aria-busy="true" aria-label="Loading the details">
      {[34, 52, 28, 46, 40].map((w, i) => (
        <div key={i} className="bk-appdetail-skel-row">
          <Skeleton width="12%" className="bk-skel--text" />
          <Skeleton width={`${w}%`} className="bk-skel--text" />
        </div>
      ))}
    </div>
  );
}

function StateWords({ entry }: { entry: StartupEntry }) {
  return <span className="bk-small">{useStateWords(entry)}</span>;
}

export function StartupDetailPage({ id }: { id?: string }) {
  const back = useShell((s) => s.back);
  const openApp = useShell((s) => s.openApp);
  // The list read again after a switch is the cue to read the detail again.
  const report = useStartup((s) => s.report);
  const listed = report?.entries.find((e) => e.id === id) ?? null;
  const [detail, setDetail] = useState<Detail | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [ownerApp, setOwnerApp] = useState<App | null>(null);

  useEffect(() => {
    if (!id) return;
    let live = true;
    // The skeleton is for the first read; a read after a switch keeps the facts on screen.
    api
      .startup_detail(id)
      .then((d) => {
        if (!live) return;
        setDetail(d);
        setError(null);
      })
      .catch((e: unknown) => {
        if (live) setError(e instanceof Error ? e.message : String(e));
      })
      .finally(() => {
        if (live) setLoading(false);
      });
    return () => {
      live = false;
    };
  }, [id, report]);

  const entry = listed ?? detail?.entry ?? null;
  const ownerKey = entry?.owner ? `${entry.owner.package.source}:${entry.owner.package.id}` : null;

  useEffect(() => {
    const owner = entry?.owner;
    if (!owner) {
      setOwnerApp(null);
      return;
    }
    let live = true;
    api
      .show_resolve(owner.package)
      .then((found) => {
        if (live) setOwnerApp(found?.app ?? null);
      })
      .catch(() => {
        if (live) setOwnerApp(null);
      });
    return () => {
      live = false;
    };
    // The owner's reference is what matters, not the entry object read again.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ownerKey]);

  // Backspace or Escape goes back, as on the application page.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || (e.key !== "Escape" && e.key !== "Backspace")) return;
      if (document.querySelector(".bk-dimmer, .bk-menu")) return;
      const target = e.target as HTMLElement | null;
      if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable)) return;
      e.preventDefault();
      back();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [back]);

  const backButton = (
    <Button kind="ghost" icon={<ChevronLeft {...ICON} aria-hidden="true" />} onClick={back} title="Back to the list. Backspace does the same.">
      Back
    </Button>
  );

  if (!entry) {
    if (loading && !error) {
      return (
        <div className="bk-page">
          <div className="bk-appdetail-skel-row" aria-busy="true" aria-label="Loading">
            <Skeleton width="var(--app-icon-hero)" height="var(--app-icon-hero)" />
            <div className="bk-appdetail-skel bk-grow">
              <Skeleton width="30%" />
              <Skeleton width="52%" className="bk-skel--text" />
            </div>
          </div>
        </div>
      );
    }
    return (
      <EmptyState fill icon={<Power {...ICON_EMPTY} aria-hidden="true" />} action={backButton}>
        {error ?? "This entry is no longer in the list. It may have been removed since the list was read."}
      </EmptyState>
    );
  }

  const reveal = () => {
    api.startup_reveal(entry.id).catch((e: unknown) => toast(e instanceof Error ? e.message : String(e), "error"));
  };
  const openOwnerApp = (app: App) => {
    rememberApp(app);
    openApp(app.key);
  };

  return (
    <div className="bk-appdetail">
      <div className="bk-toolbar">{backButton}</div>
      <div className="bk-appdetail-scroll">
        <div className="bk-detail-head">
          <div className="bk-backdrop bk-backdrop--none" />
          <div className="bk-hero">
            <AppIcon picture={entry.icon} name={entry.name} size="hero" />
            <div className="bk-hero-text">
              <h1 className="bk-hero-title">{entry.name}</h1>
              {entry.publisher ? <div className="bk-hero-sub">{entry.publisher}</div> : null}
              <div className="bk-inline bk-wrap bk-appdetail-cats">
                <Badge>{kindWord(entry.kind)}</Badge>
                {entry.scope === "machine" ? <Badge title="It starts for everybody who signs in to this machine.">All users</Badge> : null}
                {entry.system ? <Badge title="It belongs to the operating system itself.">System</Badge> : null}
              </div>
              <div className="bk-hero-actions">
                <EntrySwitch entry={entry} label={entry.on ? `${entry.name} starts by itself` : `${entry.name} does not start by itself`} />
                <StateWords entry={entry} />
                <span className="su-hero-owner bk-small">
                  {entry.owner ? "Belongs to" : entry.script ? "Script" : "Program"} <OwnerLine entry={entry} always />
                </span>
              </div>
              {entry.locked ? (
                <div className="bk-appdetail-note">
                  <span className="bk-hero-note">{entry.locked}</span>
                </div>
              ) : null}
            </div>
          </div>
        </div>

        <div className="bk-page bk-appdetail-body">
          {error ? <Notice>{error}</Notice> : null}

          <section className="bk-appdetail-section" aria-label="Details">
            <h3 className="bk-section-title">Details</h3>
            {detail ? (
              <FactList
                items={[
                  { key: "Command", value: (
                    <span className="su-fact-value">
                      <span className="su-fact-text mono">{entry.command}</span>
                      <CopyButton label="Command" value={entry.command} />
                    </span>
                  ) },
                  ...factsOf(detail, entry, reveal),
                ]}
              />
            ) : loading ? (
              <FactSkeleton />
            ) : null}
          </section>

          {detail?.preview ? (
            <section className="bk-appdetail-section" aria-label="The script">
              <h3 className="bk-section-title">The script</h3>
              <span className="bk-small bk-dim">Its first lines, shown as text. Nothing in it is run.</span>
              <pre className="bk-appdetail-code">{detail.preview}</pre>
            </section>
          ) : null}

          {ownerApp ? (
            <section className="bk-appdetail-section" aria-label="Belongs to">
              <h3 className="bk-section-title">Belongs to</h3>
              <div className="bk-well">
                <div className="bk-list">
                  <AppRow app={ownerApp} onOpen={openOwnerApp} />
                </div>
              </div>
            </section>
          ) : null}
        </div>
      </div>
    </div>
  );
}
