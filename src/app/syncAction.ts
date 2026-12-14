import type { SyncBackend, SyncState, TailnetStateName } from "../types/model";

export type SyncAction = "reconnect" | "sync" | "settings" | "none";
export type SyncActionInput = {
  state: SyncState;
  backend: SyncBackend;
  /** null when Tailscale is not used or not known yet. */
  tailnet: TailnetStateName | null;
  suspect?: "local" | "remote";
  authRejected?: true;
  paused?: true;
  /** A click is already being handled. */
  busy?: boolean;
};

/** What a click on the sync status (or ⌘R / Ctrl-R) does (spec 2026-12-14 §1). */
export function syncAction(i: SyncActionInput): SyncAction {
  if (i.busy || i.paused || i.state === "syncing") return "none";
  if (i.state === "off" || i.backend === "none") return "settings";
  if (i.suspect || i.authRejected) return "settings";
  if (i.backend === "nas" && i.tailnet) {
    if (i.tailnet === "needs_login" || i.tailnet === "needs_approval") return "settings";
    if (i.tailnet === "stopped" || i.tailnet === "failed") return "reconnect";
  }
  return "sync";
}
