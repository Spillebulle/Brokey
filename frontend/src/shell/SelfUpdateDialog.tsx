// How Brokey updates itself: the screens of STYLE-GUIDE §18.5, in its order
// and with its words, which are the same in every app of the house. What a
// copy does depends on who owns its files:
//
//   - installed by the Windows package: Update now downloads the setup
//     program, and the application sends every screen after that;
//   - a copy Brokey can replace through a plan (a package file through the
//     package manager, an AppImage): Update now starts that plan, and the
//     activity panel shows it like any other;
//   - any other: the offer says what to do, and has no Update now.
//
// The dialog comes up by itself after the start-up check, and from Updates
// and Settings. It never comes up over a question that is already open.

import { Download } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { trackPlan, useFlow } from "../activity/flow";
import { markSelfUpdate } from "../activity/launch";
import { isLive, useActivity } from "../activity/store";
import * as api from "../api";
import { Button } from "../components/Button";
import { Dialog } from "../components/Dialog";
import { ICON } from "../components/icons";
import { Progress } from "../components/Progress";
import { toast } from "../components/toastStore";
import { off } from "../pages/lists/shared";
import type { SelfUpdate, SelfUpdateScreen } from "../types";
import { noteBlocks } from "./releaseNotes";
import { useShell } from "./store";

export const RELEASES_URL = "https://github.com/Spillebulle/Brokey/releases";

/** The same sentence `state::CHANGE_RUNNING` refuses with. */
const CHANGE_RUNNING = "Brokey is making a change on this machine, and updating closes Brokey. The update can go on when the change has finished.";

const UNDER_WAY = "The update is under way, so this stays open.";

const MARK = <Download {...ICON} aria-hidden="true" />;

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** An answer that failed is said; the screen itself arrives as an event. */
function tell(answer: Promise<void>): void {
  answer.catch((e) => toast(message(e), "error"));
}

function useChangeRunning(): boolean {
  return useActivity((s) => s.order.some((id) => s.plans[id] !== undefined && isLive(s.plans[id].state)));
}

// ── The notice before the first check ───────────────────────────────────────

/**
 * Says that Brokey checks for new versions, once, before the first request
 * leaves. Everything else the window does at its start goes on behind it. It
 * is not shown to somebody who had switched the check off already.
 */
export function SelfUpdateTold() {
  const settings = useShell((s) => s.settings);
  const save = useShell((s) => s.saveSettings);
  const asking = useFlow((s) => s.open);
  const open = settings !== null && settings.self_update_check && !settings.self_update_told && !asking;
  const answer = (check: boolean) => {
    save({ self_update_check: check, self_update_told: true }).catch((e) => toast(message(e), "error"));
  };
  return (
    <Dialog
      open={open}
      size="update"
      title="Brokey checks for new versions"
      closeMark={false}
      onClose={() => {}}
      actions={
        <>
          <Button onClick={() => answer(false)}>Don't check</Button>
          <Button kind="primary" onClick={() => answer(true)}>
            Check for updates
          </Button>
        </>
      }
    >
      <div className="bk-update">
        <p>
          When Brokey starts, it asks GitHub which release is newest and tells you if there is one. The request carries nothing about you or your work. No document, no identifier, not even a count of how often you
          run it.
        </p>
        <p>You can change this at any time in Settings, Updates.</p>
      </div>
    </Dialog>
  );
}

// ── The update ──────────────────────────────────────────────────────────────

export function SelfUpdateDialog() {
  const update = useShell((s) => s.selfUpdate);
  const wanted = useShell((s) => s.updateDialog);
  const close = useShell((s) => s.closeSelfUpdate);
  const asking = useFlow((s) => s.open);
  const [screen, setScreen] = useState<SelfUpdateScreen>({ phase: "offer" });
  // The screen is asked for when the dialog opens, since an update that was left at its countdown is still there.
  const [known, setKnown] = useState(false);

  useEffect(
    () =>
      api.onSelfUpdateScreen((next) => {
        setScreen(next);
        setKnown(true);
      }),
    [],
  );
  useEffect(() => {
    if (!wanted) return;
    let alive = true;
    api
      .self_update_screen()
      .then((now) => alive && setScreen(now))
      .catch(() => {})
      .finally(() => alive && setKnown(true));
    return () => {
      alive = false;
    };
  }, [wanted]);

  if (!update?.latest?.newer || !wanted || !known || asking) return null;
  const version = update.latest.version;
  switch (screen.phase) {
    case "offer":
      return <Offer update={update} version={version} notes={update.latest.notes} close={close} />;
    case "working":
      return <Working version={version} screen={screen} />;
    case "done":
      return <Done screen={screen} close={close} />;
    case "stopped":
      return (
        <Ended title="The update was stopped" close={close}>
          <p>Nothing was downloaded to disk and nothing was changed. This copy of Brokey is exactly as it was.</p>
        </Ended>
      );
    case "failed":
      return (
        <Ended title="The update did not finish" close={close} releases>
          <p>{screen.message}</p>
        </Ended>
      );
  }
}

/** Screen 1. */
function Offer({ update, version, notes, close }: { update: SelfUpdate; version: string; notes: string; close: () => void }) {
  const go = useShell((s) => s.go);
  const save = useShell((s) => s.saveSettings);
  const running = useChangeRunning();
  const [starting, setStarting] = useState(false);
  const { remedy } = update;
  const here = remedy?.kind === "run_setup";
  const plan = remedy?.kind === "install_asset" || remedy?.kind === "replace_file";

  const begin = async () => {
    setStarting(true);
    try {
      if (here) {
        await api.self_update_begin();
        return;
      }
      const status = await api.self_update_apply();
      markSelfUpdate(status.plan.id);
      trackPlan(status);
      close();
    } catch (e) {
      toast(message(e), "error");
    } finally {
      setStarting(false);
    }
  };
  const never = () => {
    save({ self_update_check: false, self_update_told: true })
      .then(close)
      .catch((e) => toast(message(e), "error"));
  };

  let primary: ReactNode;
  if (here || plan) {
    const why = running && here ? CHANGE_RUNNING : starting ? "The update is starting." : null;
    primary = (
      <Button kind="primary" onClick={() => void begin()} {...off(why !== null, why ?? "")}>
        Update now
      </Button>
    );
  } else if (remedy?.kind === "updates_page") {
    primary = (
      <Button
        kind="primary"
        onClick={() => {
          close();
          go("updates");
        }}
      >
        Show updates
      </Button>
    );
  } else {
    primary = <Releases primary />;
  }

  return (
    <Dialog
      open
      size="update"
      mark={MARK}
      title={`Brokey ${version} is available`}
      closeMark={false}
      onClose={close}
      note="Never ask again switches the start-up check off."
      actions={
        <>
          <Button onClick={never}>Never ask again</Button>
          <Button onClick={close}>Not now</Button>
          {primary}
        </>
      }
    >
      <div className="bk-update">
        <div className="bk-update-offer">
          <dl className="bk-update-facts">
            <dt>Installed</dt>
            <dd>{update.current}</dd>
            <dt>Available</dt>
            <dd>{version}</dd>
          </dl>
          <Notes text={notes} />
        </div>
        {remedy && !here ? <p>{remedy.sentence}</p> : null}
        {running && here ? <p>{CHANGE_RUNNING}</p> : null}
        {here ? (
          <p className="bk-update-small">
            Brokey does not sign its releases. The download is fetched over HTTPS from an address GitHub's API gave, and checked against the size and the SHA-256 GitHub reports. That is not the same as a signature.
          </p>
        ) : null}
      </div>
    </Dialog>
  );
}

function Notes({ text }: { text: string }) {
  const blocks = noteBlocks(text);
  return (
    // Focusable, so that the keyboard can scroll it.
    <div className="bk-update-notes" tabIndex={0} role="region" aria-label="Release notes">
      <h3>Release notes</h3>
      {blocks.length === 0 ? <p>This release was published without notes. The releases page has what there is.</p> : null}
      {blocks.map((b, i) =>
        b.kind === "list" ? (
          <ul key={i}>
            {b.items.map((item, j) => (
              <li key={j}>{item}</li>
            ))}
          </ul>
        ) : b.kind === "heading" ? (
          <h4 key={i}>{b.text}</h4>
        ) : (
          <p key={i}>{b.text}</p>
        ),
      )}
    </div>
  );
}

/** Screen 2. Cancel is there only while stopping costs nothing, and gone rather than greyed out after that. */
function Working({ version, screen }: { version: string; screen: Extract<SelfUpdateScreen, { phase: "working" }> }) {
  return (
    <Dialog
      open
      size="update"
      mark={MARK}
      title={`Installing Brokey ${version}`}
      closeMark={false}
      onClose={() => {}}
      busy={UNDER_WAY}
      actions={screen.can_stop ? <Button onClick={() => tell(api.self_update_stop())}>Cancel</Button> : undefined}
    >
      <div className="bk-update">
        <Progress bare fraction={screen.progress} message={screen.line} />
        <p className="bk-update-line">{screen.line}</p>
      </div>
    </Dialog>
  );
}

/** Screen 3: the countdown, and what is left of it after Cancel. */
function Done({ screen, close }: { screen: Extract<SelfUpdateScreen, { phase: "done" }>; close: () => void }) {
  const running = useChangeRunning();
  const [closing, setClosing] = useState(false);
  const counting = screen.seconds !== null;
  const stay = () => tell(api.self_update_stay());

  const leave = async () => {
    setClosing(true);
    try {
      await api.self_update_close();
    } catch (e) {
      // Setup that would not start has a screen of its own by now, and a change that began a moment ago has not.
      const now = await api.self_update_screen().catch(() => null);
      if (now?.phase !== "failed") toast(message(e), "error");
    } finally {
      setClosing(false);
    }
  };
  const why = running ? CHANGE_RUNNING : closing ? "Brokey is closing." : null;
  const closeBrokey = (
    <Button kind={counting ? "primary" : "secondary"} onClick={() => void leave()} {...off(why !== null, why ?? "")}>
      Close Brokey now
    </Button>
  );

  return (
    <Dialog
      open
      size="update"
      mark={MARK}
      title="The Windows installer is ready"
      closeMark={false}
      // Escape on the countdown is its Cancel, and the sentence that follows says what that leaves.
      onClose={counting ? stay : close}
      actions={
        counting ? (
          <>
            <Button onClick={stay}>Cancel</Button>
            {closeBrokey}
          </>
        ) : (
          <>
            {closeBrokey}
            <Button kind="primary" onClick={close}>
              Close
            </Button>
          </>
        )
      }
    >
      <div className="bk-update">
        {counting ? (
          <>
            <p className="bk-update-count">
              Brokey will close in {screen.seconds} {screen.seconds === 1 ? "second" : "seconds"}. Windows will ask for permission, and the new version starts by itself when it is installed.
            </p>
            <Progress bare fraction={screen.left} message="Time left before Brokey closes" />
          </>
        ) : (
          <p>The update is downloaded but not installed. Close Brokey with the button below to install it, and the new version starts by itself.</p>
        )}
        {running ? <p>{CHANGE_RUNNING}</p> : null}
      </div>
    </Dialog>
  );
}

/**
 * Screen 4. Try again goes back to the offer and starts nothing by itself. After a failure it asks GitHub first: the
 * answer is kept for six hours, and a file that was replaced since would fail against it every time.
 */
function Ended({ title, close, releases, children }: { title: string; close: () => void; releases?: boolean; children: ReactNode }) {
  const askAgain = useShell((s) => s.askAgainForSelfUpdate);
  const [asking, setAsking] = useState(false);
  const again = async () => {
    setAsking(true);
    if (releases) await askAgain();
    tell(api.self_update_again());
  };
  const leave = () => {
    close();
    // The next time the dialog opens it begins with the offer.
    tell(api.self_update_again());
  };
  return (
    <Dialog
      open
      size="update"
      mark={MARK}
      title={title}
      closeMark={false}
      onClose={leave}
      actions={
        <>
          {releases ? <Releases /> : null}
          <Button onClick={() => void again()} {...off(asking, "Asking GitHub which release is newest.")}>
            Try again
          </Button>
          <Button kind="primary" onClick={leave}>
            Close
          </Button>
        </>
      }
    >
      <div className="bk-update">{children}</div>
    </Dialog>
  );
}

function Releases({ primary }: { primary?: boolean }) {
  return (
    <Button kind={primary ? "primary" : "secondary"} onClick={() => void api.openUrl(RELEASES_URL)}>
      Open the releases page
    </Button>
  );
}
