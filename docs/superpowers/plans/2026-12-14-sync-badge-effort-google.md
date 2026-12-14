# Manual sync, iPhone badge, weight and estimate, shared Google calendar login: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:**
- The sidebar sync status can be clicked at any time, and ⌘R / Ctrl-R also start it. Either one reconnects Tailscale first when it is down.
- The iPhone app icon shows the number of open tasks that are due today or overdue. The count stays right across midnight even while the app is closed.
- Tasks get a weight (1-5) and an estimate (minutes). Both are stored in new xlsx columns S and T and can be edited in the task detail, quick add and the MCP server.
- A Google Calendar login made on the iPhone also works on Mac and Windows.

**Architecture:**
- The choice of click action, the sync key and the estimate text are pure `.ts` files tested with `node --test`.
- Weight and estimate are new `Task` fields. They flow through the xlsx book, the three-way merge, `TaskPatch`, `TaskInput`, quick add and the MCP service.
- The badge count reuses `views::today_count`. iOS gets two new plugin calls: `setBadge` and `scheduleBadges`. These are called from the scheduler's regular look (`tick`).
- The shared login is kept as `設定` rows of the common workbook. Old versions already keep and merge unknown `設定` rows, so no new sync folder is needed (see "Deviation from the spec" below).

**Tech Stack:** Rust (powertodo-core, Tauri 2 app, powertodo-mcp), Swift (iOS plugin, UserNotifications), React 19 + TypeScript, `node --test`, Storybook 10.

**Spec:** `docs/superpowers/specs/2026-12-14-sync-badge-effort-google-design.md` (approved 2026-12-14, with the badge answer "today and overdue").

## Deviation from the spec (to confirm with the owner before Task 8)

1. **Where the shared token lives.**
   - The spec says `_accounts/google.json`, a new synced folder.
   - A new folder needs:
     - list, upload and download methods in three backends (WebDAV, Google Drive, the test memory backend);
     - a new pass in `core/src/sync/engine.rs` (6,400 lines), like `_docs`.
   - The common workbook's `設定` sheet already syncs, merges per key (`merge_pairs`) and is kept by old versions (unknown rows are written back).
   - The plan therefore stores one `設定` row per account:
     - key: `Googleカレンダー:<email>`;
     - value: a JSON text (see Task 8).
   - The exposure is the same as with the JSON file: anyone who can read the data folder can read the token.
   - The difference: the token is visible when the workbook is opened in Excel.
2. **Which tokens are shared.**
   - The desktop OAuth client has a secret.
     - `build.rs` keeps that secret out of the iOS binary on purpose ("must not reach the iOS binary").
     - Without the secret, the iPhone cannot refresh a token that a desktop issued.
   - So:
     - A token issued on the iPhone (iOS client, no secret) is used by every device. Desktops refresh it with the iOS client id, which is embedded in desktop builds too (it is not a secret).
     - A token issued on a desktop is used by the other desktops only. The iPhone ignores such tokens and keeps showing 「ログインが必要です」 for that account.
   - This covers the owner's case: log in on the iPhone, then use the calendar on Mac and Windows.
   - The spec's alternative, putting the desktop secret into the iOS build, is not taken.

## Global Constraints

- Dependencies: no new crates or npm packages. Any version that has to change must be at least 2 weeks old (`npm install --before=2026-11-30`).
- User-facing text is Japanese. Identifiers, comments and commit messages are English Conventional Commits. No `Co-Authored-By` or other AI attribution trailer.
- xlsx columns:
  - S 「重さ」: integer 1-5.
  - T 「見積もり(分)」: integer 1-1440. 1440 minutes = 24 h, the same cap as Todoist.
  - An empty cell means "not set".
  - A cell outside the range is read as "not set" and written back unchanged until the field is set from the app.
- Headers 1-18 keep their positions. Old versions see S and T as unknown columns and keep them.
- Badge: counts open tasks with `due <= day` in non-archived projects. This is `views::today_count`, which also counts subtasks. Device setting `iconBadge`, default on, stored in `settings.json`.
- Sync key:
  - macOS: ⌘R. Ctrl-R also works.
  - Windows and Linux: Ctrl-R.
  - F5, ⌘R, Ctrl-R, ⌘⇧R and Ctrl-Shift-R never reload the WebView.
  - The sync key works while typing.
- Secrets: never commit `google-oauth.json`, `google-oauth-ios.plist` or tokens. Tests use fake tokens only. No real user data in tests or docs.
- Docs change in the same commit as the behavior: `docs/03-desktop.md`, `docs/04-iphone.md`, `docs/05-sync.md`.

## Review Focus

1. **Sync clicked while a sync runs, or while paused for an update.** Nothing new starts. The status keeps saying 「同期中…」 or the paused text. Pinned in Task 1 (`syncAction` returns `"none"`).
2. **An old-version device writes a workbook that has S and T.** The values survive as unknown columns. The new version reads them back as weight and estimate. Pinned in Task 3 (`old_layout_columns_are_read_back`).
3. **The sync key pressed inside the quick add text box.** It syncs, does not reload, and does not type an "r". Pinned in Task 1 (`isSyncKey` with a typing target) and Task 2 (the listener runs before the typing check).
4. **The badge across midnight with the app closed.** The 0:00 notification sets the next day's count, and it has no title, body or sound. Pinned in Task 7 (`badge_plan` counts for each midnight). Checked by hand (H.4).
5. **A shared token that Google rejects** (revoked on another device). The calendar shows 「ログインが必要です」 rather than an error loop, and the shared row is left for the device that owns the login. Pinned in Task 8 (`rejected_shared_token_is_not_retried`).

## File Structure

| File | Responsibility |
|---|---|
| `src/app/syncAction.ts` (new) | What a click on the sync status does: `"reconnect" \| "sync" \| "settings" \| "none"`. |
| `src/app/keys.ts` | `isSyncKey(e)`, `isReloadKey(e)`. |
| `src/app/shortcuts.ts` | The sync and reload keys, handled before the typing check. |
| `src/app/useSync.ts` | `syncOrReconnect()`: `tailnetRetry` then `syncNow`. |
| `src/components/SyncStatus.tsx` | Always clickable when given `onClick`. `title` hover text. Busy text. |
| `src/app/Main.tsx`, `src/app/MobileMain.tsx` | Wire `syncAction`. |
| `src-tauri/core/src/domain/model.rs` | `Task.weight`, `Task.estimate_minutes`, `Task.kept_cells`. The same in `TaskPatch` and `TaskInput`. |
| `src-tauri/core/src/store/project_book.rs` | Columns S and T. |
| `src-tauri/core/src/sync/merge.rs` | Merge the two fields. |
| `src-tauri/core/src/store/project_store.rs` | Apply the patch and the input. |
| `src-tauri/core/src/domain/quick_add.rs`, `src-tauri/core/src/store/quick_add.rs` | `w1`-`w5`, `for 30m`, `~30m`. |
| `src/app/estimate.ts` (new) | Parse and format estimates. |
| `src/views/TaskDialog.tsx`, `src/views/mobile/MobileTaskDetail.tsx` | The two rows. |
| `src/components/TaskRow.tsx` (or the current row component) | The estimate next to the due date. |
| `src-tauri/mcp/src/service.rs`, `src-tauri/mcp/src/tools.rs` | `weight` and `estimate_minutes` in `update_task`. |
| `src-tauri/core/src/domain/views.rs` | `badge_plan`. |
| `src-tauri/core/src/store/paths.rs` | `AppSettings.icon_badge`. |
| `src-tauri/plugins/ios/...` | `setBadge`, `scheduleBadges`. |
| `src-tauri/src/scheduler/badge.rs` (new) | Calls the plugin from `tick` on iOS. |
| `src-tauri/core/src/store/common_book.rs` | Typed access to the `Googleカレンダー:` rows. |
| `src-tauri/build.rs` | Embed the iOS client id in desktop builds too. |
| `src-tauri/src/commands/calendar.rs` | Write, read, fall back to and remove the shared token. |

---

### Task 0: Workspace

- [ ] **Step 1:** Work in `~/Documents/PowerToDo-wt-health`. Rename the branch:

```bash
git branch -m docs/tasks-sync-health-spec feat/sync-badge-effort-google
```

- [ ] **Step 2:** Prepare the tests:
  - Put an empty sidecar so Rust tests build: `touch src-tauri/binaries/powertodo-tailnet-$(rustc -vV | sed -n 's/host: //p')`.
  - Run `npm install`.
  - Run `npm run test:web` and `cd src-tauri && cargo test --workspace`. Both must pass before any change. Record the counts.

### Task 1: Pure sync action and sync key

**Files:**
- Create: `src/app/syncAction.ts`, `src/app/syncAction.test.ts`
- Modify: `src/app/keys.ts`, `src/app/keys.test.ts`

**Interfaces:**
- Produces: `syncAction(input: SyncActionInput): SyncAction`, `isSyncKey(e): boolean`, `isReloadKey(e): boolean`.

- [ ] **Step 1: Write the failing tests** (`src/app/syncAction.test.ts`):

```ts
import { test } from "node:test";
import assert from "node:assert/strict";
import { syncAction } from "./syncAction.ts";

const base = { state: "synced" as const, backend: "nas" as const, tailnet: "running" as const };

test("synced or error: sync", () => {
  assert.equal(syncAction(base), "sync");
  assert.equal(syncAction({ ...base, state: "error" }), "sync");
  assert.equal(syncAction({ ...base, state: "offline", backend: "gdrive", tailnet: null }), "sync");
});
test("NAS with Tailscale not running: reconnect first", () => {
  assert.equal(syncAction({ ...base, state: "offline", tailnet: "failed" }), "reconnect");
  assert.equal(syncAction({ ...base, tailnet: "stopped" }), "reconnect");
});
test("Tailscale still starting or waiting for login: no retry, just sync", () => {
  assert.equal(syncAction({ ...base, tailnet: "starting" }), "sync");
  assert.equal(syncAction({ ...base, tailnet: "needs_login" }), "settings");
});
test("off opens the settings", () => {
  assert.equal(syncAction({ ...base, state: "off", backend: "none", tailnet: null }), "settings");
});
test("suspect or auth rejected opens the settings", () => {
  assert.equal(syncAction({ ...base, state: "error", suspect: "remote" }), "settings");
  assert.equal(syncAction({ ...base, state: "error", authRejected: true }), "settings");
});
test("running or paused: nothing", () => {
  assert.equal(syncAction({ ...base, state: "syncing" }), "none");
  assert.equal(syncAction({ ...base, paused: true }), "none");
  assert.equal(syncAction({ ...base, busy: true }), "none");
});
```

Add to `src/app/keys.test.ts`:

```ts
const k = (key: string, m: Partial<{ metaKey: boolean; ctrlKey: boolean; shiftKey: boolean; altKey: boolean }> = {}) =>
  ({ key, metaKey: false, ctrlKey: false, shiftKey: false, altKey: false, ...m });

test("isSyncKey: Cmd-R and Ctrl-R only, either case", () => {
  assert.equal(isSyncKey(k("r", { metaKey: true })), true);
  assert.equal(isSyncKey(k("R", { ctrlKey: true })), true);
  assert.equal(isSyncKey(k("r")), false);
  assert.equal(isSyncKey(k("r", { metaKey: true, shiftKey: true })), false);
  assert.equal(isSyncKey(k("r", { metaKey: true, altKey: true })), false);
});
test("isReloadKey: F5, Cmd/Ctrl-R, Cmd/Ctrl-Shift-R", () => {
  assert.equal(isReloadKey(k("F5")), true);
  assert.equal(isReloadKey(k("r", { metaKey: true })), true);
  assert.equal(isReloadKey(k("R", { ctrlKey: true, shiftKey: true })), true);
  assert.equal(isReloadKey(k("r")), false);
});
```

- [ ] **Step 2:** Run `npm run test:web`. Expected: FAIL (module and exports missing).

- [ ] **Step 3: Implement** `src/app/syncAction.ts`:

```ts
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
```

Add to `src/app/keys.ts`:

```ts
type ModKey = { key: string; metaKey: boolean; ctrlKey: boolean; shiftKey: boolean; altKey: boolean };

/** ⌘R / Ctrl-R: sync now (spec 2026-12-14 §1). */
export function isSyncKey(e: ModKey): boolean {
  return (e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "r";
}

/** Keys that would reload the WebView and lose unsaved edits. */
export function isReloadKey(e: ModKey): boolean {
  if (e.key === "F5") return true;
  return (e.metaKey || e.ctrlKey) && !e.altKey && e.key.toLowerCase() === "r";
}
```

- [ ] **Step 4:** Run `npm run test:web`. Expected: PASS.
- [ ] **Step 5: Commit**: `git commit -m "feat(sync): pure click action and sync key"`

### Task 2: Clickable sync status, ⌘R / Ctrl-R, iPhone drawer

**Files:**
- Modify: `src/components/SyncStatus.tsx`, `src/app/useSync.ts`, `src/app/shortcuts.ts`, `src/app/Main.tsx`, `src/app/MobileMain.tsx`
- Modify: `src/components/SyncStatus.stories.tsx`, if present. Otherwise add a story there with the hover text.
- Modify: `docs/03-desktop.md`, `docs/04-iphone.md`, `docs/05-sync.md`

**Interfaces:**
- Consumes: `syncAction`, `isSyncKey`, `isReloadKey` (Task 1).
- Produces:
  - `useSync().syncOrReconnect(): Promise<void>`;
  - `ShortcutHandlers.sync?: () => void`.

- [ ] **Step 1: `useSync.ts`.**
  - Add `syncOrReconnect`. It awaits `api.tailnetRetry()`, then waits until `tailnet` is `running` (at most 20 s, read through `api.tailnetStatus()` every 1 s). Then it calls `syncNow(true)`.
  - If the wait times out, call `onNotice("Tailscale に接続できませんでした", "error")` and return.
  - Expose `busy` for the click. The hook already has a `busy` state for `run`. Reuse it if it covers `syncNow`; otherwise add `clicking: boolean`.
- [ ] **Step 2: `SyncStatus.tsx`.**
  - Add a prop `hint?: string` and use it as the `title` of the button.
  - When `state === "syncing"`, show 「同期中…」 as today and ignore clicks.
  - Keep `pausedText` blocking clicks.
- [ ] **Step 3: `Main.tsx`.**
  - Replace `syncClickable` with `const action = syncAction({ state: syncState, backend: sync.settings?.backend ?? "none", tailnet: sync.tailnet?.state ?? null, suspect: syncStatus?.suspect, authRejected: syncStatus?.authRejected, paused: syncStatus?.paused, busy: sync.busy })`.
  - `onSyncClick` runs:
    - `"sync"`: `sync.syncNow(true)`;
    - `"reconnect"`: `sync.syncOrReconnect()`;
    - `"settings"`: open the settings on the 同期 pane;
    - `"none"`: nothing.
  - Pass `hint={isMac ? "今すぐ同期 (⌘R)" : "今すぐ同期 (Ctrl+R)"}`. Use the existing platform check: grep `isMac` in `src/app`.
  - `syncErrorText(syncStatus, syncClickable)` still needs a boolean. Pass `action === "sync" || action === "reconnect"`.
- [ ] **Step 4: `shortcuts.ts`.** At the very top of `onKey`, before the ⌘K branch, add:

```ts
if (isReloadKey(e) && !isImeKey(e)) {
  e.preventDefault();
  if (isSyncKey(e) && !e.repeat) h.sync?.();
  return;
}
```

  Pass `sync` from `useRowShortcuts` (add it to its props). In `Main.tsx`, pass the same handler as `onSyncClick`.
  This runs even when `enabled` is false (a dialog is open): it only blocks reloads and starts a sync, which is safe.
- [ ] **Step 5: `MobileMain.tsx`.**
  - Replace `headerSync` and the drawer's `onSync` body with the same `syncAction` switch:
    - `"settings"` pushes `{ kind: "settings" }`;
    - `"reconnect"` calls `sync.syncOrReconnect()`.
  - The drawer still closes first.
- [ ] **Step 6: Docs.**
  - `docs/05-sync.md` line 17: change 「「今すぐ同期」を押したとき」 to 「左下の同期の表示を押したとき、⌘R (Windows は Ctrl+R) を押したとき。Tailscale が切れていれば、つなぎ直してから同期する」.
  - `docs/03-desktop.md`: add the key to the shortcut table, if it has one (grep `⌘K`).
  - `docs/04-iphone.md` line 94: mention that the button reconnects Tailscale.
- [ ] **Step 7: Verify.**
  - Run `npx tsc --noEmit`, `npm run test:web` and `npm run test:docs`. Expected: all pass.
  - Run `npm run build-storybook && npm run check:stories`. Expected: pass.
- [ ] **Step 8: Commit**: `git commit -m "feat(sync): sync status always clickable, Cmd/Ctrl-R syncs and never reloads"`

### Task 3: Weight and estimate in the model, xlsx and merge

**Files:**
- Modify: `src-tauri/core/src/domain/model.rs`, `src-tauri/core/src/store/project_book.rs`, `src-tauri/core/src/sync/merge.rs`, `src-tauri/core/src/store/project_store.rs`
- Modify: every `Task { ... }` literal (11 sites: `grep -rn "completed_at:" --include=*.rs src-tauri | grep -v target`)
- Modify: `src/types/model.ts`

**Interfaces:**
- Produces:
  - `Task.weight: Option<u8>` (JSON `weight`, omitted when None);
  - `Task.estimate_minutes: Option<u32>` (JSON `estimateMinutes`);
  - `Task.kept_cells: BTreeMap<String, String>` (`#[serde(skip)]`);
  - `TaskPatch.weight: Option<Option<u8>>`, `TaskPatch.estimate_minutes: Option<Option<u32>>` (nullable like `start`);
  - `TaskInput.weight: Option<u8>`, `TaskInput.estimate_minutes: Option<u32>`;
  - TS: `Task.weight?: number`, `Task.estimateMinutes?: number`, the same two on `TaskPatch` as `number | null`, and on `TaskInput`.

- [ ] **Step 1: Write failing tests** in `project_book.rs`'s test module. Use the module's existing helpers that write a workbook from rows and read it back; name them after checking the module.

```rust
#[test]
fn weight_and_estimate_round_trip() {
    let mut t = sample_task(1);
    t.weight = Some(3);
    t.estimate_minutes = Some(90);
    let back = round_trip(vec![t]);
    assert_eq!(back.tasks[0].weight, Some(3));
    assert_eq!(back.tasks[0].estimate_minutes, Some(90));
}

#[test]
fn headers_keep_old_positions_and_add_s_and_t() {
    assert_eq!(HEADERS[17], "完了日時");
    assert_eq!(HEADERS[18], "重さ");
    assert_eq!(HEADERS[19], "見積もり(分)");
}

#[test]
fn out_of_range_cells_read_as_unset_and_are_written_back() {
    // S = 6, T = "半日": the row stays readable, the fields are None, the cells come back as they were.
    let book = read_rows(&[row_with(&[(18, Cell::Number(6.0)), (19, Cell::Text("半日"))])]);
    assert!(book.invalid_rows.is_empty());
    let t = &book.tasks[0];
    assert_eq!((t.weight, t.estimate_minutes), (None, None));
    let again = round_trip(book.tasks.clone());
    assert_eq!(raw_cell(&again, 0, 18), "6");
    assert_eq!(raw_cell(&again, 0, 19), "半日");
}

#[test]
fn old_layout_columns_are_read_back() {
    // An old version wrote S and T as unknown columns after its 18 headers, in the same places.
    let mut headers: Vec<&str> = HEADERS[..18].to_vec();
    headers.extend(["重さ", "見積もり(分)"]);
    let book = read_headers_and_row(&headers, &[(18, Cell::Number(2.0)), (19, Cell::Number(30.0))]);
    assert_eq!(book.tasks[0].weight, Some(2));
    assert_eq!(book.tasks[0].estimate_minutes, Some(30));
    assert!(book.unknown_columns.is_empty());
}
```

  Add to `merge.rs` tests: one side changes `weight` and the other changes `estimate_minutes`. Both changes survive.
  Add to `project_store.rs` tests:
  - `update_task` with `weight: Some(Some(5))` stores it;
  - `Some(None)` clears it and drops `kept_cells["重さ"]`;
  - `add_task` with `TaskInput { weight: Some(2), estimate_minutes: Some(15), .. }` stores both.

- [ ] **Step 2:** Run `cd src-tauri && cargo test -p powertodo-core`. Expected: FAIL (compile errors on the new fields).

- [ ] **Step 3: Implement.**
  - `HEADERS: [&str; 20]`: append `"重さ"` and `"見積もり(分)"`. Add `const C_WEIGHT: usize = 18; const C_ESTIMATE: usize = 19;`. Change `let mut cols: [Option<u32>; 18]` to `[Option<u32>; HEADERS.len()]`.
  - Parse in `parse_row`:

```rust
let mut kept_cells = BTreeMap::new();
let weight = match cells::integer(cell(C_WEIGHT)) {
    Ok(Some(n)) if (1..=5).contains(&n) => Some(n as u8),
    Ok(None) => None,
    _ => {
        kept_cells.insert(HEADERS[C_WEIGHT].to_string(), raw_text(C_WEIGHT));
        None
    }
};
let estimate_minutes = match cells::integer(cell(C_ESTIMATE)) {
    Ok(Some(n)) if (1..=1440).contains(&n) => Some(n as u32),
    Ok(None) => None,
    _ => {
        kept_cells.insert(HEADERS[C_ESTIMATE].to_string(), raw_text(C_ESTIMATE));
        None
    }
};
```

  - Write, after `C_COMPLETED`:

```rust
match t.weight {
    Some(w) => ws.write_number(row, C_WEIGHT as u16, w)?,
    None => if let Some(v) = t.kept_cells.get(HEADERS[C_WEIGHT]) { write_extra(ws, row, C_WEIGHT as u16, v)?; },
}
match t.estimate_minutes {
    Some(m) => ws.write_number(row, C_ESTIMATE as u16, m)?,
    None => if let Some(v) = t.kept_cells.get(HEADERS[C_ESTIMATE]) { write_extra(ws, row, C_ESTIMATE as u16, v)?; },
}
```

    `write_number` returns `&mut Worksheet`. Add `;` and adjust the match arms to `{ ...; }`.
  - `merge_task`:
    - `weight: pick(&b.weight, &l.weight, &r.weight, newer)`;
    - the same for `estimate_minutes`;
    - `kept_cells: merge_extra(&b.kept_cells, &l.kept_cells, &r.kept_cells, newer)`.
  - `project_store.rs` patch apply:

```rust
if let Some(v) = patch.weight {
    t.weight = v.filter(|w| (1..=5).contains(w));
    t.kept_cells.remove("重さ");
}
if let Some(v) = patch.estimate_minutes {
    t.estimate_minutes = v.filter(|m| (1..=1440).contains(m));
    t.kept_cells.remove("見積もり(分)");
}
```

    Copy `input.weight` and `input.estimate_minutes` the same way where `TaskInput` builds the `Task`.
  - `TaskPatch` fields: `#[serde(default, deserialize_with = "deserialize_nullable", skip_serializing_if = "Option::is_none")]`, like `parent_no`.
  - Every other `Task { .. }` literal: add `weight: None, estimate_minutes: None, kept_cells: BTreeMap::new(),`. Every `TaskInput { .. }` literal (18 sites): add `weight: None, estimate_minutes: None,`. Exceptions: `core/src/store/quick_add.rs`, which Task 4 fills, and any literal that already uses `..Default::default()`.
  - Update the module doc table in `project_book.rs` if it lists the columns.
  - Update `src/types/model.ts` as in Interfaces.
- [ ] **Step 4:** Run `cargo test --workspace` and `npx tsc --noEmit`. Expected: PASS.
- [ ] **Step 5: Commit**: `git commit -m "feat(core): task weight and estimate in xlsx columns S and T"`

### Task 4: Quick add `w1`-`w5`, `for 30m`, `~30m`

**Files:**
- Modify: `src-tauri/core/src/domain/quick_add.rs`, `src-tauri/core/src/store/quick_add.rs`, `src/types/model.ts`
- Modify: the quick add token highlighting: `src/views/QuickAddDialog.tsx` (`QuickAddToken.kind`) and the place that maps `Span.kind` to a colour (grep `"recurrence"` under `src/`).

**Interfaces:**
- Produces:
  - `TokenKind::Weight` and `TokenKind::Estimate` (JSON `"weight"`, `"estimate"`);
  - `QuickAddResult.weight: Option<u8>`, `QuickAddResult.estimate_minutes: Option<u32>`;
  - `pub fn parse_duration(s: &str) -> Option<u32>` in `domain/quick_add.rs`.

- [ ] **Step 1: Failing tests** (`domain/quick_add.rs` tests, using the module's `run` and `sp`):

```rust
#[test]
fn weight_word() {
    let r = run("資料 w3");
    assert_eq!((r.title.as_str(), r.weight), ("資料", Some(3)));
    assert_eq!(r.spans, vec![sp(3, 5, TokenKind::Weight)]);
    assert_eq!(run("W5 x").weight, Some(5));
    assert_eq!(run("w6 x").weight, None);
    assert_eq!(run("w0 x").title, "w0 x");
}

#[test]
fn estimate_words() {
    assert_eq!(run("x ~30m").estimate_minutes, Some(30));
    assert_eq!(run("x ~1h30m").estimate_minutes, Some(90));
    assert_eq!(run("x for 1h15m").estimate_minutes, Some(75));
    let r = run("x for 10m");
    assert_eq!(r.title, "x");
    assert_eq!(r.spans, vec![sp(2, 9, TokenKind::Estimate)]);
    // "for" without a duration stays in the title
    assert_eq!(run("for you").title, "for you");
    // over 24 h is not an estimate
    assert_eq!(run("x ~25h").estimate_minutes, None);
}

#[test]
fn parse_duration_forms() {
    assert_eq!(parse_duration("90"), None); // bare numbers need a unit in quick add
    assert_eq!(parse_duration("90m"), Some(90));
    assert_eq!(parse_duration("2h"), Some(120));
    assert_eq!(parse_duration("1h5m"), Some(65));
    assert_eq!(parse_duration("0m"), None);
    assert_eq!(parse_duration("1440m"), Some(1440));
    assert_eq!(parse_duration("1441m"), None);
}
```

  In `store/quick_add.rs` tests: `quick_add("x w2 ~15m")` adds a task with `weight == Some(2)` and `estimate_minutes == Some(15)`.

- [ ] **Step 2:** Run `cargo test -p powertodo-core quick_add`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - `parse_duration`: accepts `<h>h`, `<m>m`, `<h>h<m>m`, ASCII digits only, case-insensitive. Rejects 0 and values over 1440.
  - In `parse`, add these branches before the priority branch:
    - a token `w1`-`w5` (case-insensitive) sets `weight`;
    - a token starting with `~` whose rest passes `parse_duration` sets `estimate_minutes`;
    - the token `for` (case-insensitive) followed by a token that passes `parse_duration` uses both tokens: the span runs from `for` to the end of the duration, and `i += 2`.
  - A later word wins, as with priority.
  - `store/quick_add.rs`: set `weight: parsed.weight, estimate_minutes: parsed.estimate_minutes` in `TaskInput`.
  - TS: add `"weight" | "estimate"` to `TokenKind` and to `QuickAddToken.kind`. Give them the highlight colour that `priority` uses.
- [ ] **Step 4:** Run `cargo test --workspace`, `npm run test:web` and `npx tsc --noEmit`. Expected: PASS.
- [ ] **Step 5: Docs.** In `docs/03-desktop.md`, find the quick add table (grep `p1`) and add the rows `w1`〜`w5` (重さ), `~30m` / `for 1h30m` (見積もり).
- [ ] **Step 6: Commit**: `git commit -m "feat(quick-add): weight w1-w5 and estimate ~30m / for 1h30m"`

### Task 5: Weight and estimate in the task detail and the list row

**Files:**
- Create: `src/app/estimate.ts`, `src/app/estimate.test.ts`
- Modify: `src/views/TaskDialog.tsx`, `src/views/mobile/MobileTaskDetail.tsx`, the task row component (grep `rruleLabel` under `src/components` and `src/views` to find where the due chip is drawn), and their stories.
- Modify: `docs/03-desktop.md`, `docs/04-iphone.md`, and the screenshots (`npm run capture:docs`) for the task detail.

**Interfaces:**
- Consumes: `Task.weight`, `Task.estimateMinutes`, `TaskPatch.weight`, `TaskPatch.estimateMinutes` (Task 3).
- Produces:
  - `parseEstimate(text: string): number | null`;
  - `formatEstimate(min: number): string`;
  - `ESTIMATE_CHOICES: number[]`, value `[15, 30, 60, 120, 240]`.

- [ ] **Step 1: Failing tests** (`src/app/estimate.test.ts`):

```ts
import { test } from "node:test";
import assert from "node:assert/strict";
import { parseEstimate, formatEstimate, ESTIMATE_CHOICES } from "./estimate.ts";

test("parseEstimate", () => {
  assert.equal(parseEstimate("90"), 90);
  assert.equal(parseEstimate("1h30m"), 90);
  assert.equal(parseEstimate("1.5h"), 90);
  assert.equal(parseEstimate("２時間"), 120);
  assert.equal(parseEstimate("45分"), 45);
  assert.equal(parseEstimate("1時間15分"), 75);
  assert.equal(parseEstimate(""), null);
  assert.equal(parseEstimate("0"), null);
  assert.equal(parseEstimate("1441"), null);
  assert.equal(parseEstimate("abc"), null);
});
test("formatEstimate", () => {
  assert.equal(formatEstimate(30), "30分");
  assert.equal(formatEstimate(60), "1時間");
  assert.equal(formatEstimate(90), "1時間30分");
  assert.equal(formatEstimate(240), "4時間");
});
test("choices", () => assert.deepEqual(ESTIMATE_CHOICES, [15, 30, 60, 120, 240]));
```

- [ ] **Step 2:** Run `npm run test:web`. Expected: FAIL.
- [ ] **Step 3: Implement** `estimate.ts`.
  - Normalize full-width digits with `text.normalize("NFKC")`.
  - Accept these forms, each rounded to whole minutes and kept within 1-1440:
    - a bare number (minutes);
    - `<n>h`, `<n>m`, `<n>h<n>m`;
    - decimal hours (`1.5h`);
    - `<n>時間`, `<n>分`, `<n>時間<n>分`.
- [ ] **Step 4: Desktop `TaskDialog.tsx`.**
  - Add two `PropRow`s after 「優先度」:
    - 「重さ」 (icon `Weight` from lucide-react; if that icon is absent in the installed version, use `Dumbbell`). Value `task.weight ? \`${task.weight}\` : "なし"`.
    - 「見積もり」 (icon `Timer`). Value `formatEstimate(task.estimateMinutes)` or 「なし」.
  - Each opens a popover, following the `"priority"` popover pattern. Extend the `Popover` union through `initialPopover`.
    - 重さ: five `PopRow`s 1-5 plus 「なし」. A click on the selected value clears it, as the spec says.
    - 見積もり: `ESTIMATE_CHOICES` as rows, 「なし」, and a text input. Enter parses the input with `parseEstimate`; an unreadable value shows 「時間を読めません」 under the input.
  - Each change calls `onChange?.({ weight: v | null })` or `onChange?.({ estimateMinutes: v | null })`.
- [ ] **Step 5: iPhone `MobileTaskDetail.tsx`.**
  - Add `"weight" | "estimate"` to `DetailSheet` and to `sheetName` (「重さ」, 「見積もり」).
  - Show a `Field` row when the value is set, and a `Chip` in 「項目を足す」 when it is not, like 優先度.
  - The sheets have the same choices as the desktop.
- [ ] **Step 6: List row.** Next to the due chip, show `formatEstimate(task.estimateMinutes)` in the muted small style the row already uses for the recurrence text. Weight is not shown in the row.
- [ ] **Step 7: Stories.**
  - Add a story with a task that has `weight: 3, estimateMinutes: 90` to the TaskDialog and MobileTaskDetail stories.
  - Add `initialPopover: "weight"` and `initialSheet: "estimate"` variants.
  - Run `npm run build-storybook && npm run check:stories`.
- [ ] **Step 8: Docs.**
  - Add the rows to the task detail sections of `docs/03-desktop.md` and `docs/04-iphone.md`.
  - Run `npm run capture:docs` and commit the changed `docs/images/screen-*.png`.
- [ ] **Step 9:** Run `npx tsc --noEmit`, `npm run test:web` and `npm run test:docs`. Expected: PASS.
- [ ] **Step 10: Commit**: `git commit -m "feat(ui): weight and estimate rows in the task detail, estimate in the list row"`

### Task 6: MCP server

**Files:** `src-tauri/mcp/src/service.rs`, `src-tauri/mcp/src/tools.rs`, `deploy/` docs if they list the tools (grep `update_task` under `docs/` and `deploy/`).

- [ ] **Step 1: Failing tests** in `service.rs` tests:
  - `update_task` with `weight: Some(4)` and `estimate_minutes: Some(45)` stores both, and `get_task` returns `"weight": 4, "estimateMinutes": 45`.
  - `clear: ["weight", "estimate_minutes"]` clears them.
  - `weight: Some(9)` is refused with 「weight は 1〜5 です」.
  - `estimate_minutes: Some(0)` is refused with 「estimate_minutes は 1〜1440 です」.
- [ ] **Step 2:** Run `cargo test -p powertodo-mcp`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - Add `weight: Option<u8>` and `estimate_minutes: Option<u32>` to `TaskChanges` and `UpdateTaskParams`, with schemars descriptions 「重さ (1〜5)」 and 「見積もり (分、1〜1440)」.
  - Add `"weight"` and `"estimate_minutes"` to `CLEARABLE` and to the `clears` table. Update the error text that lists them.
  - Map them to `TaskPatch`.
  - Extend the `update_task` tool description with the two names. Extend the `add_task` description with 「w1〜w5 (重さ)、~30m または for 30m (見積もり)」.
- [ ] **Step 4:** Run `cargo test --workspace`. Expected: PASS.
- [ ] **Step 5: Commit**: `git commit -m "feat(mcp): weight and estimate in update_task and the task output"`

### Task 7: iPhone badge

**Files:**
- Modify: `src-tauri/core/src/domain/views.rs` (`badge_plan`), `src-tauri/core/src/store/paths.rs` (`icon_badge`)
- Modify: `src-tauri/plugins/ios/ios/Sources/PowerToDoIosPlugin.swift`, `src-tauri/plugins/ios/src/mobile.rs`, `src-tauri/plugins/ios/src/stub.rs`
- Create: `src-tauri/src/scheduler/badge.rs`
- Modify: `src-tauri/src/scheduler/mod.rs` (call from `tick`), `src-tauri/src/commands/mod.rs` and `src-tauri/src/lib.rs` (commands `icon_badge`, `set_icon_badge`), `src/api/client.ts`, `src/views/mobile/MobileSettings.tsx` and its story, `docs/04-iphone.md`

**Interfaces:**
- Produces:
  - `pub fn badge_plan(tasks: &[Task], today: NaiveDate, days: u32) -> Vec<(NaiveDate, u32)>`. Entry 0 is today's count; entries 1..days are the counts at each following midnight.
  - `AppSettings.icon_badge: bool`. Serde default `true`; left out of the file while `true`.
  - Plugin, Rust side:
    - `set_badge(&self, count: u32) -> Result<()>`;
    - `schedule_badges(&self, items: &[BadgeAt]) -> Result<()>`, where `BadgeAt { id: String, timestamp: i64, count: u32 }`.
  - Swift: `setBadge` and `scheduleBadges`.
  - Commands: `icon_badge() -> bool`, `set_icon_badge(on: bool)`.

- [ ] **Step 1: Failing test** (`views.rs` tests):

```rust
#[test]
fn badge_plan_counts_each_midnight() {
    let t = d("2026-12-14");
    let tasks = vec![
        task_due(1, "2026-12-13"),          // overdue
        task_due(2, "2026-12-14"),          // today
        task_due(3, "2026-12-15"),          // tomorrow
        done(task_due(4, "2026-12-14")),    // done: never counted
        subtask_due(5, 2, "2026-12-16"),    // subtask counts
    ];
    assert_eq!(
        badge_plan(&tasks, t, 3),
        vec![(d("2026-12-14"), 2), (d("2026-12-15"), 3), (d("2026-12-16"), 4)]
    );
}
```

  Build `task_due`, `done` and `subtask_due` from the module's existing test helpers. `subtask_due` sets `parent_no`.
  In `paths.rs`:
  - a settings file without `iconBadge` reads `icon_badge == true`;
  - `false` is written and read back;
  - `true` is left out of the JSON.
- [ ] **Step 2:** Run `cargo test -p powertodo-core badge`. Expected: FAIL.
- [ ] **Step 3: Implement** `badge_plan`:

```rust
pub fn badge_plan(tasks: &[Task], today: NaiveDate, days: u32) -> Vec<(NaiveDate, u32)> {
    (0..days)
        .filter_map(|i| today.checked_add_days(Days::new(i as u64)))
        .map(|day| (day, today_count(tasks, day)))
        .collect()
}
```

  Add the `AppSettings` field. Keep the file's pattern for skip-when-default:

```rust
#[serde(default = "yes", skip_serializing_if = "is_true")]
pub icon_badge: bool,
```

  Add `fn yes() -> bool { true }` and `fn is_true(b: &bool) -> bool { *b }` if they are absent. Make `Default` set `true`.
- [ ] **Step 4: Swift.** Add `import UserNotifications` and two calls:

```swift
struct BadgeArgs: Decodable { let count: Int }
struct BadgeAt: Decodable { let id: String; let timestamp: Double; let count: Int }
struct BadgesArgs: Decodable { let items: [BadgeAt] }

/// Sets the number on the app icon (0 hides it).
@objc func setBadge(_ invoke: Invoke) throws {
  let args = try invoke.parseArgs(BadgeArgs.self)
  UNUserNotificationCenter.current().setBadgeCount(args.count) { error in
    if let error { invoke.reject(error.localizedDescription) } else { invoke.resolve() }
  }
}

/// Replaces the badge-only notifications (ids starting with "badge-") with `items`: each sets the
/// icon number at its time, with no title, body or sound.
@objc func scheduleBadges(_ invoke: Invoke) throws {
  let args = try invoke.parseArgs(BadgesArgs.self)
  let center = UNUserNotificationCenter.current()
  center.getPendingNotificationRequests { pending in
    center.removePendingNotificationRequests(withIdentifiers: pending.map(\.identifier).filter { $0.hasPrefix("badge-") })
    for item in args.items {
      let content = UNMutableNotificationContent()
      content.badge = NSNumber(value: item.count)
      let date = Date(timeIntervalSince1970: item.timestamp)
      let parts = Calendar.current.dateComponents([.year, .month, .day, .hour, .minute, .second], from: date)
      let trigger = UNCalendarNotificationTrigger(dateMatching: parts, repeats: false)
      center.add(UNNotificationRequest(identifier: item.id, content: content, trigger: trigger))
    }
    invoke.resolve()
  }
}
```

  `setBadgeCount` needs iOS 17. Check the deployment target in `src-tauri/gen/apple/project.yml`. If it is below 17, wrap the call in `if #available(iOS 17, *)` and fall back to `UIApplication.shared.applicationIconBadgeNumber = args.count` on the main queue.
  Add the Rust side in `mobile.rs` with the `previewFile` pattern. In `stub.rs`, both calls return `Err(Error::Unsupported)`.
- [ ] **Step 5: `scheduler/badge.rs`** (iOS only, `#[cfg(target_os = "ios")]`):
  - `pub fn update(app, tasks, now, on: bool)`:
    - If `!on`: `set_badge(0)` and `schedule_badges(&[])`.
    - Otherwise:
      - `let plan = badge_plan(tasks, now.date(), 8)`;
      - call `set_badge(plan[0].1)`;
      - schedule `plan[1..]` at `local_timestamp(day.and_hms(0, 0, 0))` with ids `badge-YYYY-MM-DD`.
  - Keep the last plan in a `static LAST: Mutex<Option<Vec<(NaiveDate, u32)>>>` and skip both calls when the plan has not changed.
  - Call it at the end of `tick`, next to `reschedule(app)`, with the tasks `tick` already copied and `state.lock_settings().icon_badge`.
  - The 30 s look, resume, suspend and data changes all go through `tick`. If a data change (save or sync) does not trigger `tick`, also call `badge::update` from the place that emits `data-changed` on iOS. Grep `emit("data-changed"` to find it.
- [ ] **Step 6: Permission and settings.**
  - `set_icon_badge(true)` asks for notification permission when it is `Prompt`, as `reschedule_with` does.
  - In `MobileSettings.tsx`, add a switch row 「アイコンのバッジ」 with the note 「今日と期限切れのタスクの数を、アプリのアイコンに出します」, under the notification rows.
  - On a desktop build the command returns `false` and the UI does not show the row (the row is iOS only).
  - Update the MobileSettings story and `docs/04-iphone.md`.
- [ ] **Step 7:** Run `cargo test --workspace`, `npm run test:web` and `npx tsc --noEmit`. Then build for the iPhone with `scripts/ios-build.sh device`. Expected: the build passes.
- [ ] **Step 8: Commit**: `git commit -m "feat(ios): app icon badge with today and overdue count, updated at midnight"`

### Task 8: Shared Google Calendar login

**Before starting:** the owner confirms "Deviation from the spec" 1 and 2.

**Step 0 (hand, with the owner): check that a token from the iOS client refreshes off the iPhone.**
1. In a desktop browser, open
   `https://accounts.google.com/o/oauth2/v2/auth?client_id=<iOS client id>&redirect_uri=com.googleusercontent.apps.<prefix>:/oauthredirect&response_type=code&scope=https://www.googleapis.com/auth/calendar.readonly&access_type=offline&prompt=consent&code_challenge=<S256 challenge>&code_challenge_method=S256`.
   - The client id comes from `google-oauth-ios.plist` in the main checkout. It is not a secret.
   - Build the challenge from a verifier made with `openssl rand -base64 48 | tr -d '=+/'`.
2. After consent, the browser fails to open the custom scheme. Copy `code` from the address bar or from the devtools network log.
3. Exchange the code with `curl -s https://oauth2.googleapis.com/token -d client_id=<id> -d code=<code> -d code_verifier=<verifier> -d grant_type=authorization_code -d redirect_uri=<same>`. Then refresh with `-d grant_type=refresh_token -d refresh_token=<token> -d client_id=<id>`.
4. Expected: the refresh returns an `access_token`.
   - If it fails, stop Task 8 and report to the owner. The fallback is per-device login, which is today's behavior.
   - Revoke the test token afterwards: `curl -d token=<token> https://oauth2.googleapis.com/revoke`.
   - Do not save the token or the code anywhere.

**Files:**
- Modify: `src-tauri/build.rs`, `src-tauri/src/sync/oauth.rs`, `src-tauri/core/src/store/common_book.rs`, `src-tauri/src/commands/calendar.rs`, `docs/05-sync.md` (or the calendar section of `docs/03-desktop.md`), `docs/internal/` notes about secrets if they say the iOS id is iOS-only.

**Interfaces:**
- Produces:
  - In `common_book`:

```rust
pub struct SharedCalendarLogin {
    pub client: String,    // "ios" | "desktop"
    pub token: String,
    pub scope: String,
    pub saved_at: String,  // RFC 3339
}
impl CommonBook {
    pub fn shared_calendar_logins(&self) -> Vec<(String, SharedCalendarLogin)>; // (email, login)
    pub fn set_shared_calendar_login(&mut self, email: &str, login: &SharedCalendarLogin);
    pub fn remove_shared_calendar_login(&mut self, email: &str);
}
```

    Stored in the unknown `設定` pairs as key `Googleカレンダー:<email>` and value `serde_json::to_string(&login)`. Fields serialize in camelCase.
  - `oauth::GoogleOAuth::for_client(kind: &str) -> Option<Result<GoogleOAuth, OAuthError>>`:
    - `"ios"`: `public_client(ios_client_id()?)`;
    - `"desktop"`: `client()` on desktop, `None` on iOS.
  - `oauth::ISSUING_CLIENT: &str`: `"ios"` on iOS, `"desktop"` elsewhere.

- [ ] **Step 1: Failing tests.**
  - `common_book.rs`:
    - set, read back after a write and read of the workbook, remove;
    - a malformed value under the key is skipped and kept;
    - other unknown pairs are untouched.
  - `merge.rs`: two devices add two different accounts at the same time. Both rows survive.
  - `calendar.rs` tests (use the existing `MemoryStore` and mock OAuth endpoints that the file's tests already use):
    - `login_writes_keychain_and_shared_row`;
    - `token_source_falls_back_to_shared_row_and_copies_to_keychain`;
    - `ios_ignores_desktop_issued_rows`: test the pure helper `usable_on_this_device(kind) -> bool`;
    - `logout_removes_shared_row`;
    - `rejected_shared_token_is_not_retried`: an `invalid_grant` on refresh marks the account 「ログインが必要です」 for this run and leaves the row alone.
  - `calendar_accounts` lists the accounts of shared rows usable on this device, in addition to `calendar.json`.
- [ ] **Step 2:** Run `cargo test --workspace calendar common_book`. Expected: FAIL.
- [ ] **Step 3: `build.rs`.**
  - Make `embed_google_ios_oauth` run for every target. It only emits `POWERTODO_GOOGLE_IOS_CLIENT_ID`, which has no secret.
  - Leave `embed_google_oauth` (the desktop id and secret) iOS-excluded.
  - Update both doc comments.
- [ ] **Step 4: `calendar.rs`.**
  - After a successful login, also write the shared row:
    - `client: ISSUING_CLIENT`;
    - `scope` from the token response;
    - `saved_at: now`.
    - Use `mutate` (the store's write path) so the common workbook is saved and synced.
  - In `token_source`, when the keychain has no token:
    - read the shared row for the account;
    - skip it unless `usable_on_this_device(&row.client)`;
    - build the OAuth client with `GoogleOAuth::for_client(&row.client)` and `with_scope(CALENDAR_SCOPE)`;
    - copy the token into the keychain.
  - In `calendar_logout`, also call `remove_shared_calendar_login`.
  - When a refresh is rejected (`OAuthError` for `invalid_grant`; check the enum's variant name), drop the cached source. Do not delete the shared row, because the issuing device may log in again and overwrite it.
- [ ] **Step 5: Docs.** In the calendar section, add:
  - 「iPhone でログインすると、Mac と Windows でもそのまま使えます (トークンは共通の xlsx の「設定」に入ります)」.
  - The risk text from spec §4.3: anyone who can read the data folder can read the calendar.
  - How to stop it: remove PowerToDo in the Google account's third-party access, or log out in the app.
  - That a desktop login is shared only with other desktops.
- [ ] **Step 6:** Run `cargo test --workspace` and `npm run test:docs`. Expected: PASS.
- [ ] **Step 7: Commit**: `git commit -m "feat(calendar): share the Google Calendar login through the common workbook"`

### Task 9: Whole-branch checks and hand checks

- [ ] **Step 1:** Run, and record each result:
  - `npm run test:web`;
  - `npx tsc --noEmit`;
  - `npm run test:docs`;
  - `cd src-tauri && cargo test --workspace`;
  - `cargo clippy --workspace -- -D warnings`;
  - `npm run build-storybook && npm run check:stories`.
- [ ] **Step 2:** Add the hand checks to `docs/internal/` (the file the repo uses for hand checks; grep `手で確かめる`):
  - **H.1** Desktop: click the sync status while synced. It syncs.
  - **H.2** Desktop: ⌘R in the list and inside the quick add box. It syncs and does not reload.
  - **H.3** Stop Tailscale, then click the sync status. It reconnects and syncs.
  - **H.4** iPhone: the badge shows today plus overdue. Close the app before midnight. After 0:00 the number changes with no banner or sound.
  - **H.5** Desktop and iPhone: set weight and estimate. Open the xlsx in Excel and see S and T.
  - **H.6** Quick add `資料 w3 for 1h30m`.
  - **H.7** Log in to Google Calendar on the iPhone. On the Mac, the calendar events appear without a login.
  - **H.8** Log out on the Mac. The iPhone shows 「ログインが必要です」 after its next refresh.
- [ ] **Step 3:** Open a fresh reviewer (most capable model) on the whole branch diff against `origin/main`. Fix the findings, one commit per fix.
