import type { SyncState } from "../components/SyncStatus";

export type { SyncState };

export type Priority = 1 | 2 | 3 | 4;
export interface Task { no: number; project: string; category: string | null; title: string; assignee: string; priority: Priority; progress: number; start?: string; due?: string; dueTime?: string; days?: number; note?: string; parentNo?: number; labels: string[]; rrule?: string; /** 表示用 (要約、読めなければ RRULE 文字列)。保存されない。 */ rruleLabel?: string; reminders: string[]; order: number; createdAt: string; completedAt?: string; /** 重さ 1〜5。 */ weight?: number; /** 見積もり (分) 1〜1440。 */ estimateMinutes?: number; }
export interface Project { name: string; color: string; order: number; favorite: boolean; inbox: boolean; archived?: boolean; }
export interface Label { name: string; color: string; order: number; }
export interface Section { project: string; name: string; order: number; collapsed?: boolean; }
export interface SyncInfo { state: SyncState; lastSyncedAt?: string; target: "google" | "nas" | "none"; account?: string; }
/** One comment of a task (spec ① §3). `at` is RFC 3339 with offset; `edited` after an edit. */
export interface Comment { id: string; at: string; author: string; text: string; edited: boolean; files: AttachmentInfo[]; }
/** One attachment (spec attachments §3). `hash` + `ext` name the blob in `_attachments/`; `w`/`h` for images only. */
export interface AttachmentInfo { hash: string; ext: string; name: string; type: string; size: number; w?: number; h?: number; }
/** Project documents (spec 2026-11-28); mirrors the Rust structs. */
export type DocSummary = { id: string; project: string; title: string; section: string | null; updated: string; author: string; files: number };
export type Doc = { id: string; project: string; title: string; section: string | null; created: string; updated: string; author: string; files: AttachmentInfo[]; body: string };
/** `section: null` moves the document to the whole project; a missing key leaves it. */
export type DocEdit = { title?: string; section?: string | null; body?: string; files?: AttachmentInfo[] };
/** `recreated`: the document was archived or deleted elsewhere; the edit was saved as a new document (`copy`). */
export type Saved = ({ kind: "written" } & Doc) | { kind: "conflict"; doc: Doc; copy: Doc } | { kind: "recreated"; copy: Doc };
/** A file of the description; `id` is what `detachFromNote` takes. */
export interface NoteFile { id: string; at: string; author: string; file: AttachmentInfo; }
/** Settings, spec §8: blobs on this device. */
export interface AttachmentUsage { count: number; bytes: number; }

// ---- Rust command DTOs (src-tauri: commands/mod.rs, store/project_store.rs, domain/*) ----

export interface ProjectSummary { name: string; color: string; order: number; favorite: boolean; inbox: boolean; /** アーカイブ済み: サイドバーの「アーカイブ済み」に入り、横断ビューには出ない。 */ archived?: boolean; taskCount: number; loadError?: string; }
/** A row whose cell types are broken in the xlsx (reported, never rewritten). */
export interface InvalidRow { row: number; no?: number; column: string; value: string; message: string; }
export interface ProjectView { project: Project; sections: Section[]; tasks: Task[]; invalidRows: InvalidRow[]; /** 操作についての通知 (例: 繰り返しが読めず通常の完了になった)。 */ warnings?: string[]; }

export interface TaskInput { title: string; section?: string | null; priority?: Priority | null; due?: string | null; dueTime?: string | null; note?: string | null; labels?: string[]; parentNo?: number | null; rrule?: string | null; reminders?: string[]; weight?: number | null; estimateMinutes?: number | null; }
/** Where add_task puts the new task: right before / after a sibling (spec ② §5). */
export type Position = { before: number } | { after: number };

/** Where move_task_within puts a task (spec ③ §8). */
export interface Placement { section: string | null; parent: number | null; before: number | null }
/** undefined = unchanged, null = clear the value (Rust `Option<Option<T>>`). */
export interface TaskPatch {
  title?: string;
  category?: string | null;
  assignee?: string;
  priority?: Priority;
  progress?: number;
  start?: string | null;
  due?: string | null;
  dueTime?: string | null;
  note?: string | null;
  parentNo?: number | null;
  labels?: string[];
  rrule?: string | null;
  reminders?: string[];
  order?: number;
  weight?: number | null;
  estimateMinutes?: number | null;
}

export type TokenKind = "date" | "time" | "priority" | "project" | "label" | "recurrence" | "weight" | "estimate";
/** Offsets are char (code point) indices into the original text, not UTF-16 units. */
export interface Span { start: number; end: number; kind: TokenKind; }
/** Rust serializes the absent Options as null (no skip_serializing_if); dueTime is "HH:MM". */
export interface QuickAddResult { title: string; due: string | null; dueTime: string | null; rrule: string | null; priority: Priority | null; weight: number | null; estimateMinutes: number | null; project: string | null; labels: string[]; spans: Span[]; }
/** `no`: the number of the task just added (in `view.project`). */
/** Where in the default project a quick add lands (the syntax has no section). */
export interface QuickAddPlace { section?: string | null; parentNo?: number; }
export interface QuickAddOutcome { parsed: QuickAddResult; view: ProjectView; no: number; }
export interface MoveOutcome { from: ProjectView; to: ProjectView; /** 移した先でのタスクの No. */ no: number; }
/** `parse_recurrence`: rrule and label are both null when the text is not a recurrence. */
export interface RecurrenceDto { rrule: string | null; label: string | null; }
/** `summarize_recurrence`: label is the RRULE itself when it has no short form; valid = the rule computes without error (a finished COUNT/UNTIL rule is valid; only an unreadable one is not). */
export interface RecurrenceLabelDto { label: string; valid: boolean; }

/**
 * A fired reminder (`reminder-fired` / `pending_reminders`). `at` is when it fired (local "YYYY-MM-DDTHH:MM"; the snooze time
 * for a snoozed one). `code` is the reminder code ("-0m", "-1d", "2026-10-20T09:00", …).
 * Contract: every item of `reminder-fired` also waits in the pending list. The UI calls `api.pendingReminders()` on mount and on
 * every `reminder-fired` event and shows what it returns; the call drains the list, so each reminder is shown once.
 */
export interface ReminderItem {
  project: string;
  no: number;
  title: string;
  code: string;
  at: string;
  due: string | null;
  dueTime: string | null;
}
export interface PendingRemindersDto { items: ReminderItem[]; }
/** OS notification permission. Desktop always reports "granted"; whether banners show is up to the OS settings. */
export type NotificationPermission = "granted" | "denied" | "prompt";

export type AppErrorKind = "not_found" | "invalid" | "io" | "locked" | "corrupt" | "unsaved";
export interface AppError { kind: AppErrorKind; message: string; }

/** `save-status` event payload. `project` is a project name or "_common". */
export type SaveState = "saving" | "saved" | "error";
export interface SaveStatus { project: string; state: SaveState; message?: string; }

/** `watchError`: watching the data folder could not start (the reason). Shown once by the main screen. */
/** 起動時に開く画面 (この端末の設定)。 */
export type StartView = "today" | "inbox";
export interface AppStateDto { dataDir: string | null; projects: ProjectSummary[]; inbox: string; warning?: string; watchError?: string; trayError?: string; startView: StartView; }
/** `parse_due_text`: 日付欄の文字の解釈。`due` は繰り返しのときその最初の日。 */
export interface DueTextDto { due: string | null; time: string | null; rrule: string | null; label: string; }
export interface SettingsDto {
  displayName: string;
  weekStart: "mon" | "sun";
  /** リマインダーコード (例 "-0m")。null = なし。 */
  defaultReminder: string | null;
  /** 時刻なしのタスクを通知する時刻 "HH:MM"。 */
  notifyTime: string;
  keepInTray: boolean;
  notifications: boolean;
  dataDir?: string;
}

// ---- Phase 2 ----
export interface TodayViewDto { overdue: Task[]; today: Task[]; }
export interface DayGroup { date: string; tasks: Task[]; }
export interface UpcomingDto { days: DayGroup[]; }
export interface LabelViewDto { label: Label; tasks: Task[]; }
export interface LabelsDto { labels: Label[]; counts: Record<string, number>; }
export interface LabelRenamed { label: Label; changedProjects: string[]; }
export interface ChangedProjects { changedProjects: string[]; }
export type Matched = "title" | "note" | "label";
export interface SearchHit { task: Task; matched: Matched; }
export interface SearchDto { hits: SearchHit[]; }
export interface CountsDto { today: number; labels: Record<string, number>; }
/** `sync`: re-read after the sync downloaded the file (updated quietly, no flash). */
export type ChangeReason = "bulk" | "external" | "move" | "sync";

/** `projects-changed` payload. `commonReloaded`: the common workbook was re-read from its file in this batch. */
export interface ProjectsChanged {
  commonReloaded: boolean;
}

// ---- Phase 4: sync (src-tauri: commands/sync.rs, sync/engine.rs, sync/tailnet.rs) ----

/** 同期先。端末ごとの設定 (settings.json)。 */
export type SyncBackend = "none" | "nas" | "gdrive";
export interface SyncSettingsDto {
  backend: SyncBackend;
  /** 入力された NAS のフォルダ (`http://nas:5005/powertodo/`)。資格情報は含まない。 */
  nasUrl?: string;
  nasUser?: string;
  /** パスワードが OS のキーチェーン (または今回の起動中のメモリ) にある。値は返さない。 */
  nasPasswordSet: boolean;
  /** false のとき、パスワードはキーチェーンに保存できず再起動まで有効: 「パスワードを保存できません (再起動するまで有効)」。`nasPasswordSet` と合わせて判断する。 */
  passwordPersistent: boolean;
  googleEmail?: string;
  /** Google のリフレッシュトークンが保存されている (同期先が Google Drive のときだけ調べる)。 */
  googleLoggedIn: boolean;
  /** false のとき、ログイン情報はキーチェーンに保存できず再起動まで有効: 「ログイン情報を保存できません (再起動するまで有効)」。`googleLoggedIn` と合わせて判断する。 */
  googleTokenPersistent: boolean;
  /** このビルドに Google の OAuth クライアントが入っている。 */
  googleAvailable: boolean;
}
/** `sync-status` event / `sync_status` / `sync_now`. `lastSynced` is local time "YYYY-MM-DDTHH:MM:SS". */
export interface SyncStatusDto {
  state: SyncState;
  lastSynced?: string;
  /** 例外の文言 (offline / error)。日本語でそのまま表示してよい。 */
  message?: string;
  /** 前回の同期で次回に回したファイル数 (未保存・保留・失敗・名前の重なりなど)。 */
  pending: number;
  /** 空に見えた側。同期は止まり、`syncRecover` で選ぶまで再開しない。 */
  suspect?: "local" | "remote";
  /** 同期先が認証を断った (Google なら、ログインが切れた)。このときだけ「ログインし直す」で直る。設定が変わる (ログインし直す、「確かめる」) と消える。 */
  authRejected?: true;
  /** アプリの更新を準備している。新しい同期は始まらず、更新が終わる (失敗する) まで待つ。 */
  paused?: true;
}
/** `sync-conflict` event: both sides changed `file`; the loser was saved as `conflictFile` (locally and on the target). */
export interface SyncConflict { file: string; conflictFile: string; }
/** `mirrorRemote`: このフォルダを同期先と同じにする。`mirrorLocal`: 同期先をこのフォルダと同じにする。 */
export type SyncRecoverMode = "mirrorRemote" | "mirrorLocal";
export type SyncRecoverOutcome = "done" | "suspect" | "offline" | "failed" | "interrupted" | "notRun";
export interface SyncRecoverDto { outcome: SyncRecoverOutcome; uploaded: number; downloaded: number; archived: number; failed: number; }

/** `done`: ログインした。`cancelled`: 「キャンセル」を押した。`denied`: Google の画面で許可しなかった。後ろの二つは失敗ではない。 */
export type GoogleLoginOutcome = "done" | "cancelled" | "denied";
export interface GoogleLoginDto { outcome: GoogleLoginOutcome; }
/** Google Calendar import (spec 2026-11-27): read-only. */
export interface CalendarInfo { id: string; name: string; color?: string; primary: boolean; }
export interface CalendarLink { account: string; calendarId: string; color: string; name: string; }
/** One day of an event: a multi-day event is one per day. */
export interface CalEvent { id: string; title: string; date: string; startTime?: string; endTime?: string; allDay: boolean; location?: string; /** The last day (inclusive) when the event ends on a later day than `date`. */ endDate?: string; /** The notes, as plain text. */ description?: string; /** The event's page in Google Calendar. */ link?: string; /** The video meeting. */ meet?: string; }
/** An event with the calendar it comes from (its color and name). */
export interface PlacedEvent extends CalEvent { color: string; calendar: string; }
export interface ProjectEvents { events: PlacedEvent[]; needsLogin: boolean; error?: string; }
export interface NotificationCheckDto { supported: boolean; permission: "granted" | "denied" | "prompt"; scheduled: number; titles: string[]; error?: string; }
export interface CalendarLoginDto { outcome: GoogleLoginOutcome; email?: string; }
/** `revoked`: false のとき Google 側の取り消しはできなかった (この PC では、ログアウトは済んでいる)。`keychainFailed`: キーチェーンからトークンを消せなかった (Google 側で取り消し済みなので使えない)。 */
export interface GoogleLogoutDto { revoked: boolean; keychainFailed: boolean; }

/**
 * Tailscale (サイドカー) の状態。`tailnet-status` event / `tailnet_status`.
 * `needs_login` の `loginUrl` はブラウザで開く (tauri-plugin-opener)。`starting` が 30 秒を超えたら「再試行」「状態を消す」を出す。
 */
export type TailnetStateName = "stopped" | "needs_login" | "needs_approval" | "starting" | "running" | "failed";
export interface TailnetStatus {
  state: TailnetStateName;
  name?: string;
  ip?: string;
  loginUrl?: string;
  error?: string;
  /** `starting` に入ってからの秒数。 */
  startedSecs?: number;
}


// ---- アプリの更新 (src-tauri/src/commands/update.rs) ----
/** `dev`: デバッグビルド (確認しない)。`manual`: AppImage 以外の Linux (deb / rpm)。release ページから入れ直す。 */
export type UpdateSupport = "supported" | "dev" | "manual";
/** `update_status`. */
/** ログイン時に起動 (`autostart_status` / `set_autostart`)。`supported` は iPhone と開発中のビルドで false。 */
export interface AutostartDto { supported: boolean; enabled: boolean; }
export interface UpdateStatusDto { currentVersion: string; support: UpdateSupport; autoCheck: boolean; }
/** `update_check`. `available: false` のときほかの項目は無い。`date` は RFC 3339。`notes` は release の本文 (Markdown のまま)。 */
export interface UpdateCheckDto { available: boolean; version?: string; notes?: string; date?: string; }
/** `update-progress` event。`received` / `total` は `downloading` のバイト数 (`total` が無いことがある)。 */
export type UpdatePhase = "waitingSync" | "downloading" | "installing";
export interface UpdateProgress { phase: UpdatePhase; received?: number; total?: number; }

/** `platform_info`: the OS the app runs on. `mobile` is true on iOS / Android (the page switches to the phone screens). */
export interface PlatformInfo { os: "macos" | "windows" | "linux" | "ios" | "android"; mobile: boolean; }

/** Productivity settings shared by all devices (common workbook). `daysOff`: 1 = Monday .. 7 = Sunday. */
export type ProductivitySettings = { karma: boolean; dailyGoal: number; weeklyGoal: number; celebrate: boolean; daysOff: number[]; vacation: boolean };
/** `bestFrom` / `bestTo` are days for the daily streak and week start dates for the weekly one. */
export type Streak = { current: number; best: number; bestFrom: string | null; bestTo: string | null };
/** One day or week: `start` is the day or the week's first day; `byProject` is [project, count]. */
export type Bar = { start: string; total: number; byProject: [string, number][] };
export type KarmaItemKind = "task" | "dayGoal" | "weekGoal" | "penalty" | "floor";
/** The parts of a completion's points. */
export type KarmaParts = { base: number; weight: number; onTime: number; estimate: number };
/** One line of a day's breakdown. `title`: tasks only. `parts`: null for a task on a day off (0 points) and for other kinds. */
export type KarmaItem = { kind: KarmaItemKind; points: number; title: string | null; parts: KarmaParts | null };
/** A day whose points changed; `items` add up to `change`. */
export type KarmaUpdate = { date: string; points: number; change: number; items: KarmaItem[] };
/** `trend`: end-of-day points of the last 7 days, oldest first. `updates`: newest first. */
export type Karma = { points: number; level: number; levelName: string; nextName: string | null; toNext: number | null; trend: [string, number][]; updates: KarmaUpdate[] };
/** `productivity_summary`. `karma` is null while karma is off. `last7` / `last4` are newest first. */
export type ProductivitySummary = { since: string | null; totalDone: number; today: number; week: number; dailyStreak: Streak; weeklyStreak: Streak; last7: Bar[]; last4: Bar[]; karma: Karma | null };

export type HealthStatus = "unavailable" | "shouldRequest" | "unnecessary";
export type HealthQuantity = { unit: string; sum?: number; avg?: number; min?: number; max?: number };
export type HealthSleep = { inBed: number; asleep: number; core: number; deep: number; rem: number; awake: number; start?: string; end?: string };
/** One day of `_metrics/health.<device>.jsonl` (spec 生産性 §1.2). Minutes for sleep; `q` keyed by HealthKit identifier. */
export type HealthDay = {
  date: string;
  readAt: string;
  device: string;
  q?: Record<string, HealthQuantity>;
  c?: Record<string, { count: number; minutes?: number }>;
  sleep?: HealthSleep;
  workouts?: Record<string, { count: number; minutes: number }>;
  mind?: { count: number; valence: number };
};

/** Daily report fields (spec 日報 §1.1). */
export interface JournalDay { date: string; rating: number | null; tags: string[]; notes: string[]; consult: string[]; concerns: string[]; learned: string; tomorrowNote: string; }
export type JournalField = "rating" | "tags" | "notes" | "consult" | "concerns" | "learned" | "tomorrowNote";
export type JournalPatch = Partial<Pick<JournalDay, JournalField>>;
export interface JournalDoneItem { title: string | null; project: string | null; at: string; }
export interface JournalAuto { done: JournalDoneItem[]; points: number | null; tomorrow: Task[]; }
