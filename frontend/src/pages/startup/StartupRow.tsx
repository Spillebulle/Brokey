// One startup entry as a row, and the switch every place draws for an entry
// (the row, the detail's hero, an application page's facts).

import type { KeyboardEvent, MouseEvent } from "react";
import { AppIcon, Badge, SourceBadge, Toggle } from "../../components";
import type { StartupEntry } from "../../types";
import { useBusy } from "../system/busy";
import { openOwner } from "./owner";
import { switchEntry } from "./store";
import { kindWord, programName } from "./words";

const BUSY = "It is being switched. The activity panel shows its progress.";

/**
 * The entry's switch. It shows what was read; while a plan switches it, the
 * position asked for, disabled, until the list is read again. A locked entry's
 * reason is on the wrapper as well, because a disabled button shows no
 * tooltip in every engine.
 */
export function EntrySwitch({ entry, label }: { entry: StartupEntry; label?: string }) {
  const busy = useBusy().entries.has(entry.id);
  const name = label ?? `Start ${entry.name} by itself`;
  if (entry.locked) {
    return (
      <span className="su-switch" title={entry.locked}>
        <Toggle label={name} on={entry.on} onChange={() => undefined} disabled disabledReason={entry.locked} />
      </span>
    );
  }
  if (busy) {
    return (
      <span className="su-switch" title={BUSY}>
        <Toggle label={name} on={!entry.on} onChange={() => undefined} disabled disabledReason={BUSY} />
      </span>
    );
  }
  return (
    <span className="su-switch" title={entry.on ? `On. Switch it off and it will not start next time.` : `Off. Switch it on and it will start next time.`}>
      <Toggle label={name} on={entry.on} onChange={(on) => switchEntry(entry, on)} />
    </span>
  );
}

/** The owner as a link to its application page, with its source badge; with no owner, the program's file name in dim. */
export function OwnerLine({ entry, always }: { entry: StartupEntry; always?: boolean }) {
  const owner = entry.owner;
  if (!owner) {
    const file = programName(entry);
    // A script's row is already named after its file; the detail says it all the same.
    return file === entry.name && !always ? null : <span className="su-program">{file}</span>;
  }
  const open = (e: MouseEvent) => {
    e.stopPropagation();
    void openOwner(owner);
  };
  return (
    <span className="su-owner">
      <button type="button" className="su-owner-link" title={`Open ${owner.name}'s page.`} onClick={open} onKeyDown={(e) => e.stopPropagation()}>
        {owner.name}
      </button>
      <SourceBadge source={owner.package.source} installed />
    </span>
  );
}

export function StartupRow({ entry, onOpen }: { entry: StartupEntry; onOpen: (entry: StartupEntry) => void }) {
  const open = () => onOpen(entry);
  const onKey = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.target !== e.currentTarget) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      open();
    }
  };
  const stop = (e: MouseEvent) => e.stopPropagation();
  return (
    <div className={entry.on ? "su-row clickable" : "su-row clickable off"} role="button" tabIndex={0} onClick={open} onKeyDown={onKey}>
      <AppIcon picture={entry.icon} name={entry.name} size="row" />
      <div className="su-row-text">
        <div className="su-row-name">
          <span className="su-row-label">{entry.name}</span>
          <OwnerLine entry={entry} />
          <span className="bk-row-badges">
            <Badge>{kindWord(entry.kind)}</Badge>
            {entry.scope === "machine" ? <Badge title="It starts for everybody who signs in to this machine.">All users</Badge> : null}
          </span>
        </div>
        <div className="su-row-command" title={entry.command}>
          {entry.command}
        </div>
      </div>
      <div className="su-row-action" onClick={stop} onKeyDown={(e) => e.stopPropagation()}>
        <EntrySwitch entry={entry} />
      </div>
    </div>
  );
}
