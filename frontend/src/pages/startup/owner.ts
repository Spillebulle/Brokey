// An entry's owner is a package reference; its page is the installed
// application that holds it, found the way `brokey --show` finds one.

import * as api from "../../api";
import { toast } from "../../components/toastStore";
import { useShell } from "../../shell/store";
import type { StartupOwner } from "../../types";
import { rememberApp } from "../search/store";

/** Open the owner's application page, the same page Installed opens. */
export async function openOwner(owner: StartupOwner): Promise<void> {
  try {
    const found = await api.show_resolve(owner.package);
    if (!found) {
      toast(`${owner.name} is no longer installed, so it has no page. The entry stays until it is switched off or removed.`, "caution");
      return;
    }
    rememberApp(found.app);
    useShell.getState().openApp(found.app.key);
  } catch (e) {
    toast(e instanceof Error ? e.message : String(e), "error");
  }
}
