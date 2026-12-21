import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { PanelLeftOpen } from "lucide-react";
import { Button } from "../components/Button";
import { ProjectColors } from "../views/crossList";
import { Toast } from "../components/Toast";
import { completedOf, nextNotice, noticeText, undoOf } from "./completionToast";
import type { Notice, ToastState } from "./completionToast";
import { RowActions, type RowActionsApi } from "./rowActions";
import { DragProvider, type DropResult } from "./drag/DragContext";
import { rowStateAfter } from "./rowState";
import { DeleteTaskDialog } from "../views/DeleteTaskDialog";
import { countDescendants } from "../views/deleteMessage";
import { moveOf, toInput, toPatch } from "../views/taskEditorValue";
import { dateLabel } from "../mock/data";
import { AnimatePresence, motion } from "motion/react";
import { api, errorMessage, isAppError } from "../api/client";
import { confirmDiscard } from "../api/dialogs";
import { onActivityChanged, onNotificationError, onOpenQuickAdd, onOpenTask, onProjectChanged, onProjectsChanged, onWatchFailed, onWindowShown } from "../api/events";
import type { AppStateDto, Task, TaskPatch } from "../types/model";
import { useMotionTiming } from "../motion";
import { AppShell } from "../views/AppShell";
import { ProjectView } from "../views/ProjectView";
import { CalendarPane } from "../views/CalendarPane";
import { GanttPane } from "../views/GanttPane";
import { DocsPane } from "../views/DocsPane";
import { QuickAddDialog } from "../views/QuickAddDialog";
import { SearchDialog } from "../views/SearchDialog";
import { Productivity } from "../views/Productivity";
import { JournalScreen } from "./JournalScreen";
import { SettingsDialog } from "../views/SettingsDialog";
import type { SettingsPane } from "../views/SettingsDialog";
import { CalendarDialogHost } from "../views/CalendarDialogHost";
import { CalendarEventDialog } from "../views/CalendarEventDialog";
import { OpenCalendarEventContext } from "./CalendarEventContext";
import { UpdateDialog } from "../views/UpdateDialog";
import type { ExpandApi } from "../views/ProjectView";
import { LabelDetailView } from "../views/LabelDetailView";
import { LabelsView } from "../views/LabelsView";
import { Sidebar } from "../views/Sidebar";
import type { SidebarProps } from "../views/Sidebar";
import { TaskDialog } from "../views/TaskDialog";
import { afterRemoval, dialogTarget, neighbors, parseKey } from "./dialogNav";
import { CommentCounts, useCommentCounts, useDialogComments } from "./useComments";
import { AttachmentCounts, AttachmentEnvContext } from "./attachments/env";
import { useAttachmentCounts, useAttachmentEnv, useNoteFiles } from "./useAttachments";
import { useRefuseStrayFileDrops } from "./useFileDrop";
import { TodayView } from "../views/TodayView";
import { UpcomingView } from "../views/UpcomingView";
import { useNowTime, useShellWidth, useToday } from "./hooks";
import { useCalendarEvents, useCalendarEventsBetween } from "./useCalendarEvents";
import { monthOf, monthRange, projectEvents } from "./calendarTab";
import { eventRange } from "./ganttTab";
import { useCalendarAccounts } from "./useCalendarAccounts";
import { calendarProblems, eventDays, eventsOn, type ShownEvent } from "./calendarEvents";
import { Banners } from "./Banners";
import { usePlatform } from "./platform";
import { setEscFallback, useEscLayer } from "./layers";
import { useCrossViews } from "./useCrossViews";
import { heldFileName, useExternalChanges, useExternalReadFailures } from "./useExternalChanges";
import { useProject } from "./useProject";
import { useRowFocus } from "./useRowFocus";
import { PALETTE, useProjectActions } from "./useProjectActions";
import { useQuickAdd } from "./useQuickAdd";
import { ViewOptionsCtx, useViewOptionsStore } from "./view/ViewOptionsContext";
import { sanitize, viewKey } from "./view/viewOptions";
import { useSummaries } from "./useSummaries";
import { useReminders } from "./useReminders";
import { useRowShortcuts } from "./useRowShortcuts";
import { useSearchDialog } from "./useSearchDialog";
import { useProductivity } from "./useProductivity";
import { useSaveErrors } from "./useSaveStatus";
import { syncAction } from "./syncAction";
import { formatSynced, syncErrorText, syncPausedText, targetName } from "./syncText";
import { useSync } from "./useSync";
import type { SyncConflicts } from "./useSyncConflicts";
import { initialNav } from "./startView";
import { useSettingsPanes } from "./useSettingsPanes";
import { useUpdates } from "./useUpdates";
import type { UpdateOffer } from "./useUpdates";

type Nav = SidebarProps["active"];
type Flash = { text: string; tone: "error" | "info" };

/** 新しいラベルの色 (既定、仕様 §3.3)。ラベルの「色」メニューの先頭にも出し、既定に戻せるようにする。 */
const DEFAULT_LABEL_COLOR = "var(--color-text-muted)";
const LABEL_PALETTE = [DEFAULT_LABEL_COLOR, ...PALETTE];

/** 通常画面: AppShell + Sidebar + プロジェクト画面 + クイック追加 + タスク詳細 + 保存失敗の帯。 */
export function Main({ app, syncConflicts }: { app: AppStateDto; syncConflicts: SyncConflicts }) {
  const today = useToday();
  useNowTime(); // re-render each minute so today's passed times turn red
  // Google Calendar events of the projects that have a calendar (spec 2026-11-27): display only.
  const cal = useCalendarEvents(today);
  const width = useShellWidth();
  const viewStore = useViewOptionsStore();
  const { errors: saveErrors, clear: clearSaveErrors } = useSaveErrors();

  const [nav, setNav] = useState<Nav>(() => initialNav(app.startView));
  // The task open in the task dialog (spec ① §2): over whatever view is shown.
  const [dialog, setDialog] = useState<{ project: string; no: number } | null>(null);
  // 通知 / 帯から開いたタスク: プロジェクトが読み込まれたら、そのタスクがあるか一度だけ確かめる
  const [drawer, setDrawer] = useState(false);
  // Wide layout: the sidebar was closed with its button (it slides away; the top bar's button brings it back).
  const [sidebarClosed, setSidebarClosed] = useState(false);
  const [flash, setFlash] = useState<Flash | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  // The pane the settings dialog opens on: 「同期」 when opened from the sync status, otherwise 「アカウント」.
  const [settingsPane, setSettingsPane] = useState<SettingsPane>("account");
  // 同期 (Phase 4): サイドバーの状態、競合 / 食い違い / エラーの帯、設定の「同期」ペイン
  const sync = useSync({ active: settingsOpen, onNotice: (text, tone) => setFlash({ text, tone }) });
  const calAccounts = useCalendarAccounts(settingsOpen, () => void cal.refresh(true));
  // The project whose 「Google カレンダー」 dialog is open.
  const [calendarFor, setCalendarFor] = useState<string | null>(null);
  // The Google Calendar event whose detail is open.
  const [calendarEvent, setCalendarEvent] = useState<ShownEvent | null>(null);
  const syncStatus = sync.status;
  const syncState = syncStatus?.state ?? "off";
  // 片方が空に見えて止まっているあいだ (帯で戻す方向を選ぶ) と、認証が断られたあいだ (ログインし直すか「確かめる」まで
  // 同期しない) は、「今すぐ同期」しても動かない
  const syncAct = syncAction({
    state: syncState,
    // 設定を読む前 (同期が動いているとき) は、同期先は有るものとして扱う
    backend: sync.settings?.backend ?? (syncState === "off" ? "none" : "gdrive"),
    tailnet: sync.tailnet?.state ?? null,
    suspect: syncStatus?.suspect,
    authRejected: syncStatus?.authRejected,
    paused: syncStatus?.paused,
    busy: !!sync.busy,
  });
  const syncError = syncErrorText(syncStatus, syncAct === "sync" || syncAct === "reconnect");
  const onSyncClick = () => {
    if (syncAct === "sync") void sync.syncNow(true);
    else if (syncAct === "reconnect") void sync.syncOrReconnect();
    else if (syncAct === "settings") {
      setSettingsPane("sync");
      setSettingsOpen(true);
    }
  };
  const syncPaused = syncPausedText(syncStatus);
  // 同期のエラーの帯は閉じられる。エラーが続く間は同じ文言を出し直さず、直って別のエラーが起きたらまた出す。
  const [dismissedSyncError, setDismissedSyncError] = useState<string | null>(null);
  useEffect(() => {
    if (syncState !== "error") setDismissedSyncError(null);
  }, [syncState]);
  const syncErrorMessage =
    syncState === "error" && !syncStatus?.suspect && syncStatus?.message && syncStatus.message !== dismissedSyncError ? syncStatus.message : null;
  // キーボードのフォーカス行: 画面に出ている行のキー (表示順) は各ビューが知らせる。ナビゲーションで外れる。
  const [visibleKeys, setVisibleKeys] = useState<string[]>([]);
  const reportKeys = useCallback(
    (keys: string[]) => setVisibleKeys((prev) => (prev.length === keys.length && prev.every((k, i) => k === keys[i]) ? prev : keys)),
    [],
  );
  const focus = useRowFocus(visibleKeys);
  const clearFocus = focus.clear;
  const expandApi = useRef<ExpandApi | null>(null);
  const addSectionApi = useRef<(() => void) | null>(null);
  const { searchOpen, setSearchOpen, search, searchSel, setSearchSel } = useSearchDialog();

  // プロジェクト一覧・「今日」の件数・表示名 (モバイルと共有: useSummaries)
  const { summaries, allSummaries, displayName, setDisplayName, refreshSummaries: refreshCounts, loadDisplayName, counts } = useSummaries(app, today);
  // 生産性 (D-19): every change the app reloads on may have recorded a completion, so the summary is read again with the counts.
  const [productivityOpen, setProductivityOpen] = useState(false);
  const showErrorRef = useRef<(e: unknown) => void>(() => undefined);
  const goalNote = useRef<(kind: "day" | "week") => void>(() => undefined);
  const productivity = useProductivity((kind) => goalNote.current(kind), (e) => showErrorRef.current(e));
  const refreshProductivity = productivity.refresh;
  useEffect(() => {
    if (productivityOpen) void refreshProductivity();
  }, [productivityOpen, refreshProductivity]);
  useEffect(() => onActivityChanged(() => void refreshProductivity()), [refreshProductivity]); // another device's log or settings arrived
  const refreshSummaries = useCallback(() => {
    void refreshProductivity();
    return refreshCounts();
  }, [refreshCounts, refreshProductivity]);

  // 受信トレイ / プロジェクトの画面だけがタスク詳細・要修正の帯を持つ。今日 / 近日 / ラベル詳細 / フィルターとラベルは
  // 横断ビュー (useProject は受信トレイを読み続ける)。
  const projectScreen = nav.kind === "inbox" || nav.kind === "project";
  const current = nav.kind === "project" && nav.name ? nav.name : app.inbox;
  const currentSummary = allSummaries.find((s) => s.name === current);
  const archived = nav.kind === "project" && !!currentSummary?.archived;
  const platform = usePlatform();
  const syncHint = platform.os === "macos" ? "今すぐ同期 (⌘R)" : "今すぐ同期 (Ctrl+R)";
  // 操作の通知 (例: 読めない繰り返しがあったので通常の完了にした) は、エラーと同じフラッシュで出す。
  const showWarnings = useCallback((w: string[]) => setFlash({ text: w.join(" / "), tone: "error" }), []);
  const p = useProject(current, { onMutated: refreshSummaries, onWarnings: showWarnings });
  const view = p.view;
  const { reduced, t } = useMotionTiming();

  const showError = useCallback((e: unknown) => setFlash({ text: errorMessage(e), tone: "error" }), []);
  showErrorRef.current = showError;
  const ext = useExternalChanges(showError);
  const readFailures = useExternalReadFailures();

  // Excel など外での変更の取り込み / ファイル構成の変化 / 監視の失敗 (バックエンドのイベント)。
  useEffect(
    () =>
      onProjectChanged((name, reason) => {
        if (reason === "external") setFlash({ text: `「${name}」の Excel での変更を取り込みました`, tone: "info" });
      }),
    [],
  );
  useEffect(
    () =>
      onProjectsChanged(() => {
        void refreshSummaries();
        loadDisplayName();
      }),
    [refreshSummaries, loadDisplayName],
  );
  // 監視の失敗は app_state / set_data_dir の中で起きる (この画面がイベントを聞く前) ので、起動時は DTO の watchError で出す。
  // あとからの失敗 (データフォルダの変更) はイベントで受ける。
  const watchFailed = useCallback(
    (m: string) => setFlash({ text: `ファイルの変更監視を開始できません (${m})。Excel で直した内容は再読み込みで取り込めます`, tone: "error" }),
    [],
  );
  useEffect(() => {
    if (app.watchError) watchFailed(app.watchError);
  }, [app.watchError, watchFailed]);
  useEffect(() => onWatchFailed(watchFailed), [watchFailed]);
  const navigate = useCallback(
    (target: Nav) => {
      setNav(target);
      setDialog(null);
      setDrawer(false);
      clearFocus();
    },
    [clearFocus],
  );
  const failed = summaries.filter((s) => s.loadError).map((s) => s.name);

  const { todayData, upcomingData, lastUpcoming, setUpFrom, setUpDays, labelData, labelsData, cross, refreshAll, labelName } = useCrossViews({
    nav,
    today,
    inbox: app.inbox,
    showError,
    showWarnings,
    refreshSummaries,
  });
  /** Opens the task dialog over the current view (spec ① §2.5). A project that is gone opens nothing. */
  const openTaskAt = (project: string, no: number) => {
    // 消えたプロジェクト (通知を受けてから削除 / 改名した) は何も開かない
    if (project !== app.inbox && !summaries.some((s) => s.name === project)) {
      setFlash({ text: "タスクが見つかりません", tone: "error" });
      return;
    }
    setDialog({ project, no });
    focus.set(`${project}/${no}`);
  };
  const openCross = (t: Task) => openTaskAt(t.project, t.no);
  const { qa, openQuickAdd, closeQuickAdd, setText, submit: submitQuickAdd, tokens, qaProject } = useQuickAdd({ p, current: archived ? app.inbox : current, setFlash });
  // アプリの更新: 起動 5 秒後の確認、更新ダイアログ、設定の「アップデート」ペイン
  // クイック追加 / 検索が開いているあいだ、自動で見つかった更新は出さずに待つ (入力を奪わない)
  const updates = useUpdates({ hold: qa.open || searchOpen });
  // 閉じるアニメーションのあいだも文言を保つため、最後に見つかった版を覚えておく
  const shownOffer = useRef<UpdateOffer | null>(null);
  if (updates.offer) shownOffer.current = updates.offer;

  // リマインダーの帯と、通知 / トレイ由来のイベント (open-task / open-quick-add / window-shown)。
  const reminders = useReminders({
    onError: showError,
    onInfo: (text) => setFlash({ text, tone: "info" }),
    // 開いているプロジェクトのタスクはその画面の処理で (すぐ画面に反映し、行のチェックと同時押しを防ぐ)
    complete: (project, no) => (projectScreen && project === current ? p.completeTask(no, true) : cross.setDone(project, no, true)),
    openTask: (project, no) => openTaskAt(project, no),
  });
  // イベントの購読は 1 回だけにして、呼ぶ先は毎描画の最新を参照する
  const wired = useRef({ updateOpen: !!updates.offer, openTaskAt, openQuickAdd, refreshAll, fetchPending: reminders.fetchPending, removeTask: reminders.removeTask });
  wired.current = { updateOpen: !!updates.offer, openTaskAt, openQuickAdd, refreshAll, fetchPending: reminders.fetchPending, removeTask: reminders.removeTask };
  useEffect(() => {
    const offs = [
      onOpenTask((project, no) => {
        wired.current.removeTask(project, no); // 通知から開いたタスクの帯は要らない
        wired.current.openTaskAt(project, no);
      }),
      // 更新ダイアログが開いているあいだは開かない (トレイから押されても、後ろの画面は操作できない)
      onOpenQuickAdd(() => !wired.current.updateOpen && wired.current.openQuickAdd()),
      // 通知のボタン (完了) が失敗した (保留中のプロジェクトなど)。Rust 側がウィンドウを出してから送る
      onNotificationError((text) => setFlash({ text, tone: "error" })),
      // 隠れている間に変わった分 (Excel での編集、発火したリマインダー) を取り直す
      onWindowShown(() => {
        wired.current.refreshAll();
        void wired.current.fetchPending();
      }),
    ];
    return () => offs.forEach((off) => off());
  }, []);

  // 情報メッセージは数秒で消す (エラーは閉じるまで残す)。
  useEffect(() => {
    if (flash?.tone !== "info") return;
    const id = window.setTimeout(() => setFlash(null), 4000);
    return () => window.clearTimeout(id);
  }, [flash]);

  // Bottom-left notice (spec ④ §5, ② §6): completions in a row share one toast and 「元に戻す」 undoes each of them;
  // any other notice replaces it and carries its own action.
  const [notice, setNotice] = useState<Notice | null>(null);
  // Project documents (spec 2026-11-28), calendar (spec 2026-11-29) and gantt (spec 2026-11-30): the pane under the header and its section.
  // Keyed by project, so switching project goes back to リスト.
  const [pane, setPane] = useState<{ mode: "docs" | "calendar" | "gantt"; project: string; section: string | null } | null>(null);
  // An archived project is read-only: neither documents nor the calendar is offered (the switch is hidden too).
  const paneOpen = pane !== null && pane.project === current && !archived ? pane : null;
  const noteId = useRef(0);
  const noteAction = useRef<(() => void) | null>(null);
  const completed = useCallback((t: Task) => setNotice((s) => nextNotice(s, { done: completedOf(t) })), []);
  const note = (text: string, action: string, run: () => void) => {
    noteAction.current = run;
    setNotice((s) => nextNotice(s, { text, action, id: ++noteId.current }));
  };
  goalNote.current = (kind) => note(kind === "day" ? "1日のゴールを達成しました" : "1週間のゴールを達成しました", "閉じる", () => undefined);
  // Spec ⑤ §5: a sorted or grouped project cannot be reordered; the toast offers the way back.
  const projectViewKey = viewKey("project", current);
  const projectViewOptions = sanitize("project", viewStore.get(projectViewKey));
  const projectBoard = projectViewOptions.layout === "board";
  // The board has no groups, so only a sort locks it.
  const projectSorted = projectViewOptions.sort !== "manual" || (projectViewOptions.group !== "none" && !projectBoard);
  const reorderLocked = (restore: () => void) => note("手動の並び (グループなし) に戻すと並べ替えられます", "戻す", restore);
  const restoreProjectView = () =>
    viewStore.set(projectViewKey, { ...projectViewOptions, sort: "manual", dir: "asc", group: "none" });
  // The Today order moves only while Today is manual and ungrouped (spec ⑤ §5).
  const todayViewOptions = sanitize("today", viewStore.get(viewKey("today")));
  const todaySorted = todayViewOptions.sort !== "manual" || todayViewOptions.group !== "none";
  const restoreTodayView = () => viewStore.set(viewKey("today"), { ...todayViewOptions, sort: "manual", dir: "asc", group: "none" });
  // ---- 行の操作 (spec ②): the inline editor, the row menu and date picker, the delete confirmation ----
  const [editing, setEditing] = useState<string | null>(null);
  const [inserting, setInserting] = useState<RowActionsApi["inserting"]>(null);
  const [rowOverlay, setRowOverlay] = useState<string | null>(null);
  const [deleting, setDeleting] = useState<{ task: Task; subtasks: number } | null>(null);
  const [focusComment, setFocusComment] = useState(false);
  /** Completes / reopens `t` through the project screen or the cross actions, then adds a completion to the toast. */
  const crossToggle = (t: Task, done: boolean) =>
    cross.toggleDone(t, done).then((ok) => {
      if (ok && done) completed(t);
      return ok;
    });
  const undoToast = async (state: ToastState) => {
    setNotice(null);
    for (const e of state.entries) {
      const u = undoOf(e);
      const onScreen = projectScreen && e.project === current;
      await (onScreen ? p.completeTask(u.no, false, true) : cross.setDone(u.project, u.no, false, true));
      if (u.kind === "restore") {
        await (onScreen ? p.updateTask(u.no, u.patch) : api.updateTask(u.project, u.no, u.patch).catch(showError));
      }
    }
    refreshAll();
  };

  /** Saves a drag / key move, then reloads what is on screen (a failure is shown and the screen re-read). */
  const afterMove = (p2: Promise<unknown>) =>
    void p2.then(
      () => {
        refreshAll();
        if (projectScreen) void p.refresh();
        void refreshSummaries();
      },
      (e) => {
        showError(e);
        if (projectScreen) void p.refresh();
      },
    );

  // The row whose drop on the open project is being saved: drawn faded (as while lifted) until the save answers.
  const [movingKey, setMovingKey] = useState<string | null>(null);
  /**
   * A move within the open project (spec ③ §2.4): `call` goes through the project's queue, which shows the returned
   * view at once; the other views follow. A failure is shown and the screen re-read, as in `afterMove`.
   */
  const screenMove = (call: Promise<void>, key?: string) => {
    if (key) setMovingKey(key);
    void call
      .then(
        () => {
          refreshAll();
          void refreshSummaries();
        },
        (e) => {
          showError(e);
          void p.refresh();
        },
      )
      .finally(() => key && setMovingKey((k) => (k === key ? null : k)));
  };

  const { openAny } = useRowShortcuts({
    sync: onSyncClick,
    afterMove,
    screenMove,
    todayList: () => todayData.data?.today ?? [],
    navKind: nav.kind,
    focus,
    visibleKeys,
    focusedTaskPool: () =>
      nav.kind === "today"
        ? [...(todayData.data?.overdue ?? []), ...(todayData.data?.today ?? [])]
        : nav.kind === "upcoming"
          ? (lastUpcoming.current?.days.flatMap((d) => d.tasks) ?? [])
          : nav.kind === "label"
            ? (labelData.data?.tasks ?? [])
            : projectScreen && view && view.project.name === current
              ? view.tasks
              : [],
    p,
    cross,
    current,
    projectScreen,
    today,
    openCross,
    expandApi,
    // Row keys act on the focused row, which the modal task dialog hides: off while it is open.
    enabled: !qa.open && !searchOpen && !settingsOpen && !productivityOpen && !updates.offer && !dialog && !editing && !inserting && !rowOverlay && !deleting,
    navigate,
    openQuickAdd,
    openSearch: () => setSearchOpen(true),
    addSection: projectScreen && !archived ? () => addSectionApi.current?.() : undefined,
    onCompleted: completed,
    requestDelete: (t) => requestDelete(t),
    edit: setEditing,
    projectSorted,
    projectBoard,
    todaySorted,
    restoreToday: restoreTodayView,
    onReorderLocked: (restore) => reorderLocked(restore ?? restoreProjectView),
  });
  // Esc: 開いているレイヤーが無ければ行フォーカスを外す (layers.ts)
  useEffect(() => {
    setEscFallback(clearFocus);
    return () => setEscFallback(null);
  }, [clearFocus]);
  // A file dropped outside the attachment zones must not open in the webview (spec 添付 §5).
  useRefuseStrayFileDrops();

  // 狭い幅のドロワー: Esc で閉じる (Esc レイヤー。上に開いたものがあればそちらが先に閉じる)。幅が戻ったら閉じる。
  useEffect(() => {
    if (drawer && width !== 960) setDrawer(false);
  }, [drawer, width]);
  useEscLayer(drawer && width === 960, () => setDrawer(false));

  const { createProject, saveProject, setFavorite, setArchived, openFile, revealFile, deleteProject, deleteLabel, renameLabel } = useProjectActions({
    current,
    summaries: allSummaries,
    refreshSummaries,
    navigate,
    showError,
    ext,
    labelsData,
    views: viewStore,
  });

  // データフォルダが変わった: 開いていたプロジェクトは新しいフォルダに無いかもしれないので、受信トレイに戻して読み直す。
  // 古いフォルダの保存失敗 / 通知の帯はもう当てはまらないので消す。
  const dataDirChanged = () => {
    clearSaveErrors();
    readFailures.clear();
    reminders.clear(); // 古いフォルダのタスクへの帯 (受信トレイは新しいフォルダにもある) で別のタスクを触らない
    setFlash(null);
    // set_data_dir の中で出た watch-failed のフラッシュは上で消えるので、状態を聞き直して出す
    void api
      .watchStatus()
      .then((m) => m && watchFailed(m))
      .catch(() => undefined);
    p.clearNotice();
    navigate({ kind: "inbox" });
    if (current === app.inbox) void p.reload().catch(() => undefined); // 名前が変わらないと useProject は読み直さない
    void refreshSummaries();
    loadDisplayName();
    viewStore.reload(); // set_data_dir sends no projects-changed: read the new folder's 表示 rows
  };

  const reveal = () => void api.revealDataDir().catch(showError);

  const settingsPanes = useSettingsPanes(settingsOpen, {
    onDataDirChanged: dataDirChanged,
    onDisplayNameChanged: (name) => setDisplayName(name || undefined),
  });
  const [calMonth, setCalMonth] = useState(() => monthOf(today));
  const calRange = monthRange(calMonth, settingsPanes.datetime.weekStart);
  const monthCal = useCalendarEventsBetween(calRange.from, calRange.to, paneOpen?.mode === "calendar");
  // The gantt reports the range it draws; its events are fetched for that range (plus a margin).
  const [ganttRangeState, setGanttRangeState] = useState<{ from: string; to: string } | null>(null);
  const ganttEv = eventRange(ganttRangeState ?? { from: today, to: today }, today);
  const ganttOpen = paneOpen?.mode === "gantt";
  useEffect(() => {
    if (!ganttOpen) setGanttRangeState(null); // reopening (or another project) starts from the pane's own range
  }, [ganttOpen, current]);
  const ganttCal = useCalendarEventsBetween(ganttEv.from, ganttEv.to, ganttOpen && ganttRangeState !== null);
  const ganttEvents = useMemo(() => projectEvents(ganttCal.events, current), [ganttCal.events, current]);

  // 読み込みに失敗したプロジェクトは未保存の変更を持たないので、確認なしで再試行する。
  const retryLoad = () =>
    void p
      .reload()
      .catch(() => undefined)
      .finally(() => void ext.refresh());

  // 「再読み込み」(FixBanner): 未保存の変更があると reload_project は `unsaved` で断る。確認できたら破棄して読み直す。
  // window.confirm は dialog プラグインが非同期版に置き換えるので使わない (src/api/dialogs.ts)。
  // reload_project は保留も解くので、終わったら保留の一覧を取り直す。
  const reloadProject = async () => {
    try {
      await p.reload();
    } catch (e) {
      if (!isAppError(e) || e.kind !== "unsaved") return;
      const ok = await confirmDiscard("未保存の変更を破棄して読み直しますか？", "再読み込み").catch(() => false);
      if (ok) await p.reload(true).catch(() => undefined);
    } finally {
      void ext.refresh();
    }
  };

  const sidebar = (
    <Sidebar
      onClose={() => (width === 960 ? setDrawer(false) : setSidebarClosed(true))}
      active={nav}
      counts={counts}
      projects={allSummaries}
      syncState={syncState}
      lastSyncedAt={formatSynced(syncStatus?.lastSynced)}
      syncDetail={syncStatus?.message}
      syncOffText="同期オフ"
      syncErrorText={syncError}
      syncPausedText={syncPaused}
      onSyncClick={onSyncClick}
      syncHint={syncHint}
      displayName={displayName}
      onNavigate={navigate}
      onAddTask={() => {
        setDrawer(false);
        openQuickAdd();
      }}
      onSearch={() => {
        setDrawer(false);
        setSearchOpen(true);
      }}
      onProductivity={() => {
        setDrawer(false);
        setProductivityOpen(true);
      }}
      onJournal={() => navigate({ kind: "journal" })}
      onCreateProject={(name) => void createProject(name)}
      onOpenSettings={() => {
        setDrawer(false);
        setSettingsPane("account");
        setSettingsOpen(true);
      }}
    />
  );

  const qaColor = summaries.find((s) => s.name === qaProject)?.color;
  // Comment counts of the projects whose rows are on screen (spec ① §3.3).
  const shownProjects = useMemo(() => visibleKeys.map((k) => parseKey(k).project), [visibleKeys]);
  const commentCounts = useCommentCounts(shownProjects);
  const attachmentCounts = useAttachmentCounts(shownProjects);
  // A missing picture reads 同期中 while a sync runs or has not reported yet, 見つかりません once it is idle (spec 添付 §9).
  const attachmentEnv = useAttachmentEnv(!sync.status || sync.status.state === "syncing", showError);
  const projectColors = useMemo(() => Object.fromEntries(summaries.map((s) => [s.name, s.color])), [summaries]);

  // ---- タスクの詳細ダイアログ (spec ① §2) ----
  // The task comes from the open project's useProject on its own screen, else from a second one (enabled on demand).
  const target = dialogTarget(dialog, current, projectScreen);
  const other = useProject(target === "other" && dialog ? dialog.project : current, {
    enabled: target === "other",
    onMutated: refreshSummaries,
    onWarnings: showWarnings,
  });
  const src = target === "current" ? p : other;
  const dlgView = target === "none" ? null : src.view;
  const dlgTask = dialog && dlgView && dlgView.project.name === dialog.project ? dlgView.tasks.find((t) => t.no === dialog.no) : undefined;
  const dlgParent = dlgTask?.parentNo !== undefined ? dlgView?.tasks.find((t) => t.no === dlgTask.parentNo) : undefined;
  const dlgSubKeys = dlgTask && dlgView ? dlgView.tasks.filter((t) => t.parentNo === dlgTask.no).map((t) => `${t.project}/${t.no}`).join("\n") : "";
  const dlgKey = dialog ? `${dialog.project}/${dialog.no}` : null;
  const dlgComments = useDialogComments(dialog, showError);
  const dlgNote = useNoteFiles(dialog, showError, note);
  const { prev, next } = dlgKey ? neighbors(visibleKeys, dlgKey) : {};
  /** Shows the task with row key `k` in the dialog (and focuses its row), or closes the dialog. */
  const goDialog = (k?: string | null) => {
    if (!k) {
      setDialog(null);
      return;
    }
    setDialog(parseKey(k));
    focus.set(k);
  };
  /** Rows that leave with the dialog's task (its subtasks, deleted or moved with it). */
  const leavingWith = (no: number): Set<string> => {
    const out = new Set<string>();
    if (!dlgView || !dialog) return out;
    const walk = (parent: number) => {
      for (const t of dlgView.tasks) {
        if (t.parentNo === parent) {
          out.add(`${dialog.project}/${t.no}`);
          walk(t.no);
        }
      }
    };
    walk(no);
    return out;
  };
  /** After a change through the second source, the open views (Today, the project screen) catch up. */
  const afterOther = () => {
    if (target === "other") {
      refreshAll();
      if (projectScreen) void p.refresh();
    }
  };
  // The task vanished (deleted elsewhere, gone after a sync) or its project failed to load: close, never show another task.
  useEffect(() => {
    if (!dialog || target === "none") return;
    if (src.error) {
      setDialog(null);
      return;
    }
    if (dlgView && dlgView.project.name === dialog.project && !dlgView.tasks.some((t) => t.no === dialog.no)) setDialog(null);
  }, [dialog, target, dlgView, src.error]);
  const [allLabels, setAllLabels] = useState<string[]>([]);
  const dialogOpen = dialog !== null;
  // Also on start: the inline editors (spec ②) pick labels too.
  useEffect(() => {
    void api
      .labels()
      .then((d) => setAllLabels(d.labels.map((l) => l.name)))
      .catch(() => undefined);
  }, [dialogOpen]);
  /** A change of task `t`: through the open project when it is on screen, else through the API, then the rest catch up. */
  const onScreen = (project: string) => projectScreen && project === current;
  /**
   * The dialog's own rows (its subtasks) act through the row actions too. When the dialog reads its project through the
   * second source, a change made through the API leaves that view stale (no event comes back), so it is re-read.
   */
  const followDialog = (project: string) => {
    if (target === "other" && dialog?.project === project) void other.refresh();
  };
  const afterChange = (project: string) => {
    refreshAll();
    if (!onScreen(project) && projectScreen) void p.refresh();
    followDialog(project);
  };
  const patchTask = (t: Task, patch: TaskPatch): Promise<boolean> =>
    onScreen(t.project)
      ? p.updateTask(t.no, patch).then((ok) => (ok && refreshAll(), ok))
      : api.updateTask(t.project, t.no, patch).then(
          () => (afterChange(t.project), true),
          (e) => (showError(e), false),
        );
  const pickerProjects = useMemo(
    () => summaries.map((s) => ({ name: s.name, sections: view && s.name === view.project.name ? view.sections.map((x) => x.name) : [] })),
    [summaries, view],
  );
  const rowActions: RowActionsApi = {
    today,
    inbox: app.inbox,
    projects: pickerProjects,
    allLabels,
    parse: api.parseQuickAdd,
    editing,
    setEditing,
    inserting,
    setInserting,
    overlay: rowOverlay,
    setOverlay: setRowOverlay,
    save: async (t, before, after) => {
      const patch = toPatch(before, after);
      if (Object.keys(patch).length > 0 && !(await patchTask(t, patch))) return false;
      const mv = moveOf(before, after);
      if (mv) {
        try {
          await api.moveTask(t.project, t.no, mv.project, mv.section);
        } catch (e) {
          showError(e);
          return false;
        }
        refreshAll();
        if (projectScreen) void p.refresh();
        followDialog(t.project);
        void refreshSummaries();
      }
      focus.set(`${t.project}/${t.no}`);
      return true;
    },
    add: async (v, opts) => {
      try {
        const out = await api.addTask(v.project, toInput(v, opts?.parentNo), opts?.position);
        const no = Math.max(...out.tasks.map((x) => x.no));
        if (onScreen(v.project)) void p.refresh();
        followDialog(v.project);
        refreshAll();
        void refreshSummaries();
        const added = out.tasks.find((x) => x.no === no);
        note(`タスクが ${v.project} に追加されました`, "開く", () => added && openCross(added));
        return no;
      } catch (e) {
        showError(e);
        return null;
      }
    },
    setDue: (t, due) => {
      const before: TaskPatch = { due: t.due ?? null, dueTime: t.dueTime ?? null };
      void patchTask(t, { due: due ?? null, dueTime: due ? (t.dueTime ?? null) : null }).then((ok) => {
        if (!ok) return;
        const label = due ? (dateLabel(due, today)?.label ?? due) : null;
        note(label ? `日付を ${label} に更新しました` : "日付を削除しました", "元に戻す", () => void patchTask(t, before));
      });
    },
    setPriority: (t, pr) => void patchTask(t, { priority: pr }),
    setReminders: (t, r) => void patchTask(t, { reminders: r }),
    move: (t, project, section) =>
      void api.moveTask(t.project, t.no, project, section).then(() => {
        refreshAll();
        if (projectScreen) void p.refresh();
        followDialog(t.project);
        void refreshSummaries();
      }, showError),
    duplicate: (t) =>
      void api.duplicateTask(t.project, t.no).then(([, copy]) => {
        if (onScreen(t.project)) void p.refresh();
        afterChange(t.project);
        void refreshSummaries();
        note("タスクを複製しました", "元に戻す", () =>
          void api.deleteTask(t.project, copy).then(() => {
            if (onScreen(t.project)) void p.refresh();
            afterChange(t.project);
            void refreshSummaries();
          }, showError),
        );
      }, showError),
    requestDelete: (t) => requestDelete(t),
    openComments: (t) => {
      setFocusComment(true);
      openCross(t);
    },
  };
  /** Saves a drop from the drag engine (spec ③). */
  const onDrop = (r: DropResult) => {
    switch (r.kind) {
      case "place":
        if (projectScreen && r.source.task.project === current)
          return screenMove(p.moveWithin(r.source.task.no, r.placement), `${r.source.task.project}/${r.source.task.no}`);
        return afterMove(api.moveTaskWithin(r.source.task.project, r.source.task.no, r.placement));
      case "sections":
        if (projectScreen && r.project === current) return screenMove(p.reorderSections(r.names));
        return afterMove(api.reorderSections(r.project, r.names));
      case "projects":
        return afterMove(api.reorderProjects(r.names));
      case "project":
        return afterMove(
          api.moveTask(r.source.task.project, r.source.task.no, r.project, null).then((out) => {
            note(`タスクを ${r.project} に移しました`, "開く", () => openTaskAt(r.project, out.no));
          }),
        );
      case "day":
        return rowActions.setDue(r.source.task, r.date);
      case "today": {
        const list = (todayData.data?.today ?? []).filter((x) => !(x.project === r.source.task.project && x.no === r.source.task.no));
        const at = r.beforeKey ? list.findIndex((x) => `${x.project}/${x.no}` === r.beforeKey) : list.length;
        list.splice(at < 0 ? list.length : at, 0, r.source.task);
        return afterMove(api.setTodayOrder(today, list.map((x) => [x.project, x.no])));
      }
    }
  };
  useEffect(() => {
    if (!dialog) setFocusComment(false);
  }, [dialog]);
  // Rows that left the screen (another view, deleted, hidden, gone after a sync) let go of their editor and menu.
  // Only on a change of the rows: a just-added task's row arrives after the editor already moved under it.
  useEffect(() => {
    // The dialog's subtask rows are on screen too (editor, menu) even when the list has them folded.
    const next = rowStateAfter([...visibleKeys, ...dlgSubKeys.split("\n").filter(Boolean)], { editing, inserting, overlay: rowOverlay });
    if (next.editing !== editing) setEditing(next.editing);
    if (next.inserting !== inserting) setInserting(next.inserting);
    if (next.overlay !== rowOverlay) setRowOverlay(next.overlay);
  }, [visibleKeys, dlgSubKeys]); // eslint-disable-line react-hooks/exhaustive-deps
  /**
   * Spec ② §4.3: the confirmation names the subtasks that go too. Counted from the view that holds the task's
   * project (the open project, the dialog's), else read for it (Today and the other cross views list no subtasks).
   */
  const requestDelete = (t: Task) => {
    const tasks = onScreen(t.project) && view ? view.tasks : dlgView && dlgView.project.name === t.project ? dlgView.tasks : null;
    if (tasks) {
      setDeleting({ task: t, subtasks: countDescendants(tasks, t.no) });
      return;
    }
    void api.getProject(t.project).then(
      (v) => setDeleting({ task: t, subtasks: countDescendants(v.tasks, t.no) }),
      () => setDeleting({ task: t, subtasks: 0 }),
    );
  };
  /** Spec ② §4.3: after the confirmation. The dialog's own task goes on to the next one (spec ① §2.5). */
  const confirmDelete = (t: Task) => {
    setDeleting(null);
    const isDialogTask = dialog?.project === t.project && dialog.no === t.no && dlgKey !== null;
    // A subtask opened from its parent's dialog goes back to the parent; otherwise the next task in the list.
    const after = isDialogTask ? (dlgParent ? `${t.project}/${dlgParent.no}` : afterRemoval(visibleKeys, dlgKey, leavingWith(t.no))) : null;
    const done = onScreen(t.project) ? p.deleteTask(t.no) : cross.remove(t);
    void done.then((ok) => {
      if (!ok) return;
      if (isDialogTask) {
        afterOther();
        goDialog(after);
      }
      if (onScreen(t.project)) refreshAll();
      // A subtask deleted from its parent's dialog row leaves that dialog's list.
      followDialog(t.project);
    });
  };

  // While j / k moves to a task of another project, its source loads; keep the last dialog on screen meanwhile
  // (spec ① §2.5: no motion between tasks), instead of unmounting it for a frame.
  const lastDialogEl = useRef<React.ReactNode>(null);
  const freshDialogEl =
    dialog && dlgView && dlgTask && dlgKey ? (
      <motion.div
        key="task-dialog"
        initial={{ opacity: 0 }}
        animate={{ opacity: 1, transition: t(0.1) }}
        exit={{ opacity: 0, transition: t(0.08) }}
        style={{ position: "absolute", inset: 0 }}
      >
        <TaskDialog
          key={dlgKey}
          task={dlgTask}
          subtasks={dlgView.tasks.filter((x) => x.parentNo === dlgTask.no).sort((a, b) => a.order - b.order)}
          project={dlgView.project}
          section={dlgTask.category ?? undefined}
          today={today}
          layout={width === 960 ? "narrow" : "wide"}
          onClose={() => setDialog(null)}
          onOpenProject={() => navigate(dialog.project === app.inbox ? { kind: "inbox" } : { kind: "project", name: dialog.project })}
          onOpenSubtask={(no) => goDialog(`${dialog.project}/${no}`)}
          parent={dlgParent ? { title: dlgParent.title, onOpen: () => goDialog(`${dialog.project}/${dlgParent.no}`) } : undefined}
          onPrev={prev ? () => goDialog(prev) : undefined}
          onNext={next ? () => goDialog(next) : undefined}
          onChange={(patch) =>
            src.updateTask(dlgTask.no, patch).then((ok) => {
              if (ok) afterOther();
              return ok;
            })
          }
          onToggleDone={(done) => {
            const t = dlgTask;
            // Spec ① §2.5: completing closes the dialog (an opened subtask goes back to its parent).
            void src.completeTask(t.no, done).then((ok) => {
              if (!ok) return;
              afterOther();
              if (done) {
                completed(t);
                goDialog(dlgParent ? `${t.project}/${dlgParent.no}` : null);
              }
            });
          }}
          onDelete={() => requestDelete(dlgTask)}
          onParseRecurrence={api.parseRecurrence}
          onAddSubtask={(title) => void src.addSubtask(dlgTask.no, title).then(afterOther)}
          onToggleSubtask={(no, done) => void src.completeTask(no, done).then(afterOther)}
          projects={summaries.map((s) => ({ name: s.name, sections: s.name === dlgView.project.name ? dlgView.sections.map((x) => x.name) : [] }))}
          onMove={(toProject, toSection) => {
            // Spec ② §6: the task stays open after a move; another project gives it a new No., so follow it there.
            const leaves = toProject !== dialog.project;
            void api
              .moveTask(dialog.project, dialog.no, toProject, toSection)
              .then(async (out) => {
                refreshAll();
                const onScreen = p.refresh();
                if (target === "other") void other.refresh();
                if (!leaves) return;
                // Moved into the project on screen: wait for its new view, or the dialog would look for the new No.
                // in the old one and close.
                if (projectScreen && toProject === current) await onScreen;
                goDialog(`${toProject}/${out.no}`);
              })
              .catch(showError);
          }}
          allLabels={allLabels}
          comments={dlgComments.comments}
          commentsFailed={dlgComments.failed}
          me={displayName}
          focusCommentInput={focusComment}
          onAddComment={dlgComments.add}
          onEditComment={dlgComments.edit}
          onDeleteComment={dlgComments.remove}
          onAttachComment={dlgNote.store}
          noteFiles={dlgNote.files}
          onAttachNote={dlgNote.attach}
          onDetachNote={(id) => void dlgNote.detach(id)}
        />
      </motion.div>
    ) : null;
  const dialogLoading = dialog !== null && !dlgTask && target !== "none" && src.loading && !src.error;
  const dialogEl = freshDialogEl ?? (dialogLoading ? lastDialogEl.current : null);
  lastDialogEl.current = dialog ? dialogEl : null;

  // ---- 本文 ----
  let body: React.ReactNode;
  const loading = <div style={{ padding: "var(--space-6) 0", color: "var(--color-text-secondary)", fontSize: 14 }}>読み込み中…</div>;
  const failure = (message: string) => (
    <div role="alert" style={{ padding: "var(--space-6) 0", color: "var(--color-danger)", fontSize: 14 }}>
      {message}
    </div>
  );
  if (nav.kind === "labels") {
    const d = labelsData.data;
    body = labelsData.error ? (
      failure(labelsData.error)
    ) : !d ? (
      loading
    ) : (
      <LabelsView
        labels={d.labels}
        filters={[]}
        counts={d.counts}
        palette={LABEL_PALETTE}
        onOpenLabel={(name) => navigate({ kind: "label", name })}
        onAddLabel={(name) =>
          void api
            .addLabel(name, DEFAULT_LABEL_COLOR)
            .then(labelsData.refresh)
            .catch(showError)
        }
        onRenameLabel={(name, newName) => void renameLabel(name, newName)}
        onChangeColor={(name, color) => void api.updateLabel(name, color).then(labelsData.refresh).catch(showError)}
        onDeleteLabel={(name) => void deleteLabel(name)}
        onAddFilter={() => setFlash({ text: "フィルターは Phase 5 で実装します", tone: "info" })}
      />
    );
  } else if (nav.kind === "today") {
    const d = todayData.data;
    body = todayData.error ? (
      failure(todayData.error)
    ) : !d ? (
      loading
    ) : (
      <TodayView
        tasks={[...d.overdue, ...d.today]}
        today={today}
        hideOverdue={d.overdue.length === 0}
        onToggleDone={crossToggle}
        onOpenTask={openCross}
        focusedKey={focus.focusedKey ?? undefined}
        onVisibleKeys={reportKeys}
        onAddTask={(title) => void cross.addToInbox({ title, due: today })}
        onReschedule={(due) => void api.rescheduleOverdue(today, due).catch(showError).finally(refreshAll)}
        hiddenProjects={failed}
        weekStart={settingsPanes.datetime.weekStart}
        labelOrder={allLabels}
        projectOrder={summaries.map((s) => s.name)}
        onReorderLocked={reorderLocked}
        calendarEvents={eventsOn(cal.events, today)}
      />
    );
  } else if (nav.kind === "upcoming") {
    const d = lastUpcoming.current;
    body = upcomingData.error ? (
      failure(upcomingData.error)
    ) : !d ? (
      loading
    ) : (
      <UpcomingView
        tasks={[]}
        today={today}
        days={d.days}
        onExtend={() => setUpDays((n) => Math.min(91, n + 7))}
        onJumpTo={(from) => {
          setUpFrom(from);
          setUpDays(7);
        }}
        onToggleDone={crossToggle}
        onOpenTask={openCross}
        focusedKey={focus.focusedKey ?? undefined}
        onVisibleKeys={reportKeys}
        onAddTask={(date, title) => void cross.addToInbox({ title, due: date })}
        calendarEventsOn={(ymd) => eventsOn(cal.events, ymd)}
        hiddenProjects={failed}
        weekStart={settingsPanes.datetime.weekStart}
        labelOrder={allLabels}
        projectOrder={summaries.map((s) => s.name)}
      />
    );
  } else if (nav.kind === "label") {
    const d = labelData.data;
    body = labelData.error ? (
      failure(labelData.error)
    ) : !d || !labelName ? (
      loading
    ) : (
      <LabelDetailView
        label={d.label.name}
        tasks={d.tasks}
        today={today}
        onToggleDone={crossToggle}
        onOpenTask={openCross}
        focusedKey={focus.focusedKey ?? undefined}
        onVisibleKeys={reportKeys}
        onAddTask={(title) => void cross.addToInbox({ title, labels: [labelName] })}
        hiddenProjects={failed}
        weekStart={settingsPanes.datetime.weekStart}
        labelOrder={allLabels}
        projectOrder={summaries.map((s) => s.name)}
      />
    );
  } else if (nav.kind === "journal") {
    body = <JournalScreen today={today} onError={showError} />;
  } else if (p.error) {
    body = (
      <ProjectView
        project={current}
        tasks={[]}
        sections={[]}
        state="error"
        errorDetail={p.error}
        onRetryLoad={retryLoad}
        onRevealFile={reveal}
      />
    );
  } else if (!view) {
    body = loading;
  } else {
    body = (
      <>
      <ProjectView
        // Restoring from the archive remounts it, so it reports its rows again for the row keys.
        key={archived ? `${current}\u0000archived` : current}
        project={current}
        tasks={view.tasks}
        sections={view.sections}
        today={today}
        invalidRows={view.invalidRows}
        focusedKey={focus.focusedKey ?? undefined}
        movingKey={movingKey ?? undefined}
        onVisibleKeys={archived ? undefined : reportKeys}
        onExpandApi={(api) => (expandApi.current = api)}
        onOpenTask={(t) => openAny(t)}
        onToggleDone={(t, done) => void p.completeTask(t.no, done).then((ok) => ok && done && completed(t))}
        onAddTask={(section, title) => void p.addTask({ title, section })}
        onAddSubtask={(parent, title) => void p.addSubtask(parent.no, title)}
        onAddSection={(name) => void p.addSection(name)}
        onRenameSection={(from, to) => void p.renameSection(from, to)}
        projectMenu={{
          inbox: current === app.inbox,
          archived,
          favorite: currentSummary?.favorite ?? false,
          color: currentSummary?.color ?? DEFAULT_LABEL_COLOR,
          palette: LABEL_PALETTE,
          os: platform.os,
          onSave: (name, color) => void saveProject(name, color),
          onToggleFavorite: () => void setFavorite(!currentSummary?.favorite),
          onArchive: () => void setArchived(true),
          onRestore: () => void setArchived(false),
          onDelete: () => void deleteProject(),
          onOpenFile: openFile,
          onRevealFile: revealFile,
          onCalendar: () => setCalendarFor(current),
        }}
        calendarEvents={eventDays(cal.events, current).slice(0, 14).flatMap((day) => eventsOn(cal.events, day, current))}
        calendarNote={calendarProblems(cal.events).find((x) => x.project === current)?.text}
        readOnly={archived}
        mode={paneOpen?.mode ?? "list"}
        onMode={
          archived
            ? undefined
            : (m) => {
                if (m === "calendar") setCalMonth(monthOf(today));
                setPane(m === "list" ? null : { mode: m, project: current, section: null });
              }
        }
        onOpenSectionDocs={archived ? undefined : (section) => setPane({ mode: "docs", project: current, section })}
        onOpenSectionGantt={archived ? undefined : (section) => setPane({ mode: "gantt", project: current, section })}
        onOpenSectionCalendar={
          archived
            ? undefined
            : (section) => {
                setCalMonth(monthOf(today));
                setPane({ mode: "calendar", project: current, section });
              }
        }
        onAddSectionApi={(open) => (addSectionApi.current = open)}
        weekStart={settingsPanes.datetime.weekStart}
        labelOrder={allLabels}
        projectOrder={summaries.map((s) => s.name)}
        onReorderLocked={reorderLocked}
      />
      {paneOpen?.mode === "docs" && (
        <DocsPane
          key={current}
          project={current}
          section={paneOpen.section}
          onSection={(section) => setPane({ mode: "docs", project: current, section })}
          sections={view.sections.map((x) => x.name)}
          onNotice={(text) => note(text, "閉じる", () => undefined)}
        />
      )}
      {paneOpen?.mode === "calendar" && view && (
        <CalendarPane
          key={current}
          project={current}
          section={paneOpen.section}
          onSection={(section) => setPane({ mode: "calendar", project: current, section })}
          tasks={view.tasks}
          events={projectEvents(monthCal.events, current)}
          eventsNote={calendarProblems(monthCal.events).find((x) => x.project === current)?.text}
          month={calMonth}
          onMonth={setCalMonth}
          today={today}
          weekStart={settingsPanes.datetime.weekStart}
          onOpenTask={(no) => openTaskAt(current, no)}
          onToggleDone={(t, done) => void p.completeTask(t.no, done).then((ok) => ok && done && completed(t))}
          onPatch={(t, patch) => void patchTask(t, patch)}
        />
      )}
      {paneOpen?.mode === "gantt" && view && (
        <GanttPane
          key={current}
          project={current}
          section={paneOpen.section}
          onSection={(section) => setPane({ mode: "gantt", project: current, section })}
          tasks={view.tasks}
          sections={view.sections}
          events={ganttEvents}
          eventsNote={calendarProblems(ganttCal.events).find((x) => x.project === current)?.text}
          today={today}
          onOpenTask={(no) => openTaskAt(current, no)}
          onToggleDone={(t, done) => void p.completeTask(t.no, done).then((ok) => ok && done && completed(t))}
          onPatch={patchTask}
          onRange={setGanttRangeState}
        />
      )}
      </>
    );
  }

  const invalidCount = projectScreen && !p.error && view ? view.invalidRows.length : 0;
  const banner = (
    <Banners
      reminders={{
        items: reminders.items,
        today,
        notifyTime: reminders.notifyTime,
        onDone: (item) => void reminders.done(item),
        onSnooze: (item, until) => void reminders.snooze(item, until),
        onOpen: reminders.open,
        onDismiss: reminders.dismiss,
        onDismissAll: reminders.clear,
      }}
      saveErrors={saveErrors}
      // retry_save の失敗は save-status イベントで保存失敗の帯に出るので、catch は握りつぶすだけ (二重表示しない)
      onRetrySave={(project) => void api.retrySave(project).catch(() => undefined)}
      readFailures={readFailures}
      held={ext.held}
      heldFileName={heldFileName}
      onResolve={(project, choice) => void ext.resolve(project, choice)}
      invalidCount={invalidCount}
      onReveal={reveal}
      onReload={() => void reloadProject()}
      // While the dialog shows a task of another project, that project's command errors are the ones to show.
      notice={target === "other" ? (other.notice ?? p.notice) : p.notice}
      onClearNotice={() => {
        p.clearNotice();
        other.clearNotice();
      }}
      flash={flash}
      onClearFlash={() => setFlash(null)}
      sync={{
        suspect: syncStatus?.suspect
          ? {
              side: syncStatus.suspect,
              target: targetName(sync.settings?.backend),
              busy: sync.busy === "recover",
              error: sync.recoverError,
              onRecover: (mode) => void sync.recover(mode),
            }
          : undefined,
        errorMessage: syncErrorMessage,
        onDismissError: () => setDismissedSyncError(syncStatus?.message ?? null),
        conflicts: syncConflicts.conflicts,
        onOpenConflict: reveal,
        onDismissConflict: syncConflicts.dismissConflict,
      }}
    />
  );

  const overlay = (
    <>
      {/* 狭い幅のドロワー: scrim は 150ms でフェード、サイドバーは左から 250ms でスライド */}
      <AnimatePresence initial={false}>
        {width === 960 && drawer && (
          <motion.div
            key="drawer"
            role="presentation"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            transition={t(0.15)}
            onClick={(e) => {
              if (e.target === e.currentTarget) setDrawer(false);
            }}
            style={{ width: "100%", height: "100%", display: "flex", background: "var(--color-scrim)", pointerEvents: "auto" }}
          >
            <motion.div
              initial={{ x: reduced ? 0 : "-100%" }}
              animate={{ x: 0 }}
              exit={{ x: reduced ? 0 : "-100%" }}
              transition={t(0.2)}
              style={{ flex: "0 0 280px", width: 280, height: "100%" }}
            >
              {sidebar}
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>
      <AnimatePresence>
        {notice && (
          <Toast
            key={notice.kind === "note" ? `note-${notice.id}` : "done"}
            text={noticeText(notice)}
            actionLabel={notice.kind === "done" ? "元に戻す" : notice.action}
            onAction={() => {
              if (notice.kind === "done") {
                void undoToast(notice.state);
                return;
              }
              setNotice(null);
              noteAction.current?.();
            }}
            onClose={() => setNotice(null)}
          />
        )}
      </AnimatePresence>
      <AnimatePresence>{dialogEl}</AnimatePresence>
      {deleting && (
        <DeleteTaskDialog
          title={deleting.task.title}
          subtasks={deleting.subtasks}
          onCancel={() => setDeleting(null)}
          onConfirm={() => confirmDelete(deleting.task)}
        />
      )}
      <QuickAddDialog
        open={qa.open}
        tokens={tokens}
        project={qaProject}
        projectColor={qaColor}
        text={qa.text}
        onChangeText={setText}
        onSubmit={(text) => void submitQuickAdd(text)}
        busy={qa.busy}
        error={qa.error}
        onClose={closeQuickAdd}
      />
      <SearchDialog
        open={searchOpen}
        query={search.query}
        onChangeQuery={(q) => {
          search.setQuery(q);
          setSearchSel(0);
        }}
        includeDone={search.includeDone}
        onToggleIncludeDone={() => {
          search.toggleIncludeDone();
          setSearchSel(0);
        }}
        hits={search.hits}
        selected={searchSel}
        onSelect={setSearchSel}
        onOpen={(h) => {
          setSearchOpen(false);
          openCross(h.task);
        }}
        onToggleDone={(h, done) => void crossToggle(h.task, done).then(() => search.refresh())}
        onClose={() => setSearchOpen(false)}
        today={today}
        busy={search.busy}
      />
      <Productivity
        open={productivityOpen}
        summary={productivity.summary}
        settings={productivity.settings}
        projectColors={Object.fromEntries(allSummaries.map((x) => [x.name, x.color]))}
        today={today}
        onChangeSettings={(next) => void productivity.save(next)}
        onClose={() => setProductivityOpen(false)}
      />
      {calendarEvent && <CalendarEventDialog event={calendarEvent} today={today} onClose={() => setCalendarEvent(null)} />}
      {calendarFor !== null && <CalendarDialogHost project={calendarFor} current={cal.links[calendarFor] ?? []} onChanged={() => { void cal.refresh(true); void monthCal.refresh(true); void ganttCal.refresh(true); }} onClose={() => setCalendarFor(null)} />}
      {/* 閉じるアニメーションのため常にマウントし open で出し入れする (閉じたときの初期化は SettingsDialog 側) */}
      <SettingsDialog
        open={settingsOpen}
        syncPane={sync.pane}
        initialPane={settingsPane}
        onClose={() => setSettingsOpen(false)}
        dataPane={settingsPanes.data}
        generalPane={settingsPanes.general}
        accountPane={settingsPanes.account}
        notificationsPane={{ ...settingsPanes.notifications, trayError: app.trayError }}
        datetimePane={settingsPanes.datetime}
        calendarPane={{ accounts: calAccounts.accounts, busy: calAccounts.busy, waiting: calAccounts.waiting, error: calAccounts.error, onAdd: () => void calAccounts.add(), onCancel: calAccounts.cancel, onLogout: (e) => void calAccounts.logout(e) }}
        updatesPane={{
          status: updates.status,
          checking: updates.checking,
          upToDate: updates.upToDate,
          error: updates.error,
          onToggleAutoCheck: (v) => void updates.setAutoCheck(v),
          onCheck: () => void updates.check(true),
          onOpenReleasePage: () => void updates.openReleasePage(),
        }}
      />
      {/* 設定の上に重ねる (後に置くので Esc も先にこちらへ届く) */}
      {shownOffer.current && updates.status && (
        <UpdateDialog
          open={!!updates.offer}
          currentVersion={updates.status.currentVersion}
          version={shownOffer.current.version}
          notes={shownOffer.current.notes}
          installing={updates.installing}
          progress={updates.progress}
          error={updates.installError}
          onInstall={() => void updates.install()}
          onClose={updates.later}
        />
      )}
    </>
  );

  return (
    <ViewOptionsCtx.Provider value={viewStore}>
      <OpenCalendarEventContext.Provider value={setCalendarEvent}>
    <ProjectColors.Provider value={projectColors}>
    <CommentCounts.Provider value={commentCounts}>
    <AttachmentCounts.Provider value={attachmentCounts}>
    <AttachmentEnvContext.Provider value={attachmentEnv}>
    <RowActions.Provider value={rowActions}>
    <DragProvider onDrop={onDrop}>
    <AppShell
      width={width}
      // The board uses the whole pane (its columns scroll sideways); the list keeps the 800 column.
      fullWidth={nav.kind === "journal" || ((nav.kind === "inbox" || nav.kind === "project") && (projectBoard || paneOpen?.mode === "gantt") && !p.error && !!view)}
      fill
      syncState={syncState}
      sidebar={sidebar}
      rail={{
        lastSyncedAt: formatSynced(syncStatus?.lastSynced),
        syncDetail: syncStatus?.message,
        syncOffText: "同期オフ",
        syncErrorText: syncError,
        syncPausedText: syncPaused,
        onSyncClick,
        syncHint,
        onExpand: () => setDrawer(true),
        onAddTask: openQuickAdd,
        onNavigate: (t) => {
          if (t === "search") setSearchOpen(true);
          else navigate({ kind: t });
        },
      }}
      banner={banner}
      overlay={overlay}
      sidebarHidden={sidebarClosed}
      topBarLeft={
        width === 960 || sidebarClosed ? (
          <Button
            variant="icon"
            icon={PanelLeftOpen}
            ariaLabel="サイドバーを開く"
            onClick={() => (width === 960 ? setDrawer(true) : setSidebarClosed(false))}
          />
        ) : undefined
      }
    >
      {body}
    </AppShell>
    </DragProvider>
    </RowActions.Provider>
    </AttachmentEnvContext.Provider>
    </AttachmentCounts.Provider>
    </CommentCounts.Provider>
    </ProjectColors.Provider>
      </OpenCalendarEventContext.Provider>
    </ViewOptionsCtx.Provider>
  );
}
