import { listen } from "@tauri-apps/api/event";
import type { ChangeReason, ProjectsChanged, ReminderItem, SaveStatus, SyncConflict, SyncStatusDto, TailnetStatus, UpdateProgress } from "../types/model";

/**
 * `listen` is async; the returned function unsubscribes even if it is called before the
 * subscription finished (the late UnlistenFn is invoked as soon as it arrives).
 * `onReady` runs once the subscription is in place (not after an early unsubscribe): an event
 * sent before that is lost, so a caller that must not miss one re-reads its state there.
 */
function subscribe<T>(event: string, cb: (payload: T) => void, onReady?: () => void): () => void {
  let cancelled = false;
  let unlisten: (() => void) | undefined;
  listen<T>(event, (e) => cb(e.payload))
    .then((fn) => {
      if (cancelled) fn();
      else {
        unlisten = fn;
        onReady?.();
      }
    })
    .catch((err) => console.error(`listen(${event}) failed`, err));
  return () => {
    cancelled = true;
    unlisten?.();
    unlisten = undefined;
  };
}

export function onSaveStatus(cb: (s: SaveStatus) => void): () => void {
  return subscribe<SaveStatus>("save-status", cb);
}

/** `project-changed` carries `{ name, reason }`. */
export function onProjectChanged(cb: (name: string, reason: ChangeReason) => void): () => void {
  return subscribe<{ name: string; reason: ChangeReason }>("project-changed", (p) => cb(p.name, p.reason));
}

/**
 * `projects-changed` (project list or labels changed as a whole, e.g. a label rename that touched several projects).
 * `commonReloaded` is true only when the common workbook was re-read from its file in that batch.
 */
export function onProjectsChanged(cb: (p: ProjectsChanged) => void): () => void {
  return subscribe<ProjectsChanged>("projects-changed", (p) => cb({ commonReloaded: p?.commonReloaded === true }));
}

/** `external-change`: a file changed on disk while the project had unsaved edits (it is now held). `project` may be "_common". */
export function onExternalChange(cb: (project: string) => void): () => void {
  return subscribe<{ project: string }>("external-change", (p) => cb(p.project));
}

/**
 * `external-read-failed`: `project` ("_common" included) changed on disk but could not be read (Excel mid-save, a broken file).
 * The in-memory book is kept; the next change event reads it again.
 */
export function onExternalReadFailed(cb: (project: string, message: string) => void): () => void {
  return subscribe<{ project: string; message: string }>("external-read-failed", (p) => cb(p.project, p.message));
}

/** `exit-blocked`: the app was asked to quit while these projects ("_common" included) are held. */
export function onExitBlocked(cb: (projects: string[]) => void): () => void {
  return subscribe<string[]>("exit-blocked", cb);
}

/** `watch-failed`: the data-folder watcher could not start (the payload is the reason). */
export function onWatchFailed(cb: (message: string) => void): () => void {
  return subscribe<string>("watch-failed", cb);
}

/**
 * `reminder-fired`: reminders that fired now (and, at start-up, the ones missed while the app was not running). Sent even when notifications are off.
 * `onReady`: the subscription is in place (see `subscribe`).
 */
export function onReminderFired(cb: (items: ReminderItem[]) => void, onReady?: () => void): () => void {
  return subscribe<{ items: ReminderItem[] }>("reminder-fired", (p) => cb(p.items), onReady);
}

/** `notification-error`: a notification's button could not do its work (e.g. 完了 on a held project); the window was shown to say so. */
export function onNotificationError(cb: (message: string) => void): () => void {
  return subscribe<{ message: string }>("notification-error", (p) => cb(p.message));
}

/** `open-task`: a reminder notification was clicked; open that task's details. */
export function onOpenTask(cb: (project: string, no: number) => void): () => void {
  return subscribe<{ project: string; no: number }>("open-task", (p) => cb(p.project, p.no));
}

/** `window-shown`: the hidden window came back (notification, tray, Dock); refresh what may have changed. */
export function onWindowShown(cb: () => void): () => void {
  return subscribe<Record<string, never>>("window-shown", () => cb());
}

/** `open-quick-add`: the tray's 「タスクを追加…」; open the quick-add bar. */
export function onOpenQuickAdd(cb: () => void): () => void {
  return subscribe<Record<string, never>>("open-quick-add", () => cb());
}

/**
 * `sync-status`: the state of the sync (also sent for `off`). The same shape as the `sync_status` command.
 * `onReady`: the subscription is in place; re-read `sync_status` there so an event sent before it is not lost.
 */
export function onSyncStatus(cb: (s: SyncStatusDto) => void, onReady?: () => void): () => void {
  return subscribe<SyncStatusDto>("sync-status", cb, onReady);
}

/** `tailnet-status`: the Tailscale sidecar's state changed (login URL, approval, running, failed, ...). */
export function onTailnetStatus(cb: (s: TailnetStatus) => void, onReady?: () => void): () => void {
  return subscribe<TailnetStatus>("tailnet-status", cb, onReady);
}

/** `sync-conflict`: both sides changed a file; a conflict copy was saved. */
export function onSyncConflict(cb: (c: SyncConflict) => void): () => void {
  return subscribe<SyncConflict>("sync-conflict", cb);
}

/**
 * `update-progress`: where `update_install` is (`waitingSync` -> `downloading` (with bytes) -> `installing`).
 * `onReady`: the subscription is in place; call `update_install` only after it, or `waitingSync` is lost.
 */
export function onUpdateProgress(cb: (p: UpdateProgress) => void, onReady?: () => void): () => void {
  return subscribe<UpdateProgress>("update-progress", cb, onReady);
}

/** `comments-changed`: comment files (`<project>.<No>.jsonl`) written here or by a sync. */
export function onCommentsChanged(cb: (files: string[]) => void): () => void {
  return subscribe<{ files: string[] }>("comments-changed", (p) => cb(p.files));
}

/** `activity-changed`: activity log files (`<device>.jsonl`) a sync wrote here; the productivity numbers read again. */
export function onActivityChanged(cb: (files: string[]) => void): () => void {
  return subscribe<{ files: string[] }>("activity-changed", (p) => cb(p.files));
}

/** `metrics-changed`: health and screen time summary files (`health.<device>.jsonl`) a sync wrote here; the analysis reads again. */
export function onMetricsChanged(cb: (files: string[]) => void): () => void {
  return subscribe<{ files: string[] }>("metrics-changed", (p) => cb(p.files));
}

/** `journal-changed`: daily report files (`<device>.jsonl`) written here or by a sync. */
export function onJournalChanged(cb: (files: string[]) => void): () => void {
  return subscribe<{ files: string[] }>("journal-changed", (p) => cb(p.files));
}

/** `docs-changed`: document files (`<project>.<id>.md`) written here or by a sync. */
export function onDocsChanged(cb: (files: string[]) => void): () => void {
  return subscribe<{ files: string[] }>("docs-changed", (p) => cb(p.files));
}

/** `attachments-changed`: blob file names (`<sha256>.<ext>`) a sync wrote here; frames waiting for them can read again. */
export function onAttachmentsChanged(cb: (files: string[]) => void): () => void {
  return subscribe<{ files: string[] }>("attachments-changed", (p) => cb(p.files));
}
