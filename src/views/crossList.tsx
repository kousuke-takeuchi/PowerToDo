import { createContext, useContext, useEffect, useRef, useState } from "react";
import type { RefObject } from "react";
import { AnimatePresence } from "motion/react";
import { AddTaskRow } from "../components/AddTaskRow";
import { TaskRow, type TaskRowProps } from "../components/TaskRow";
import { Collapse } from "../motion";
import type { Task } from "../types/model";
import { useReportKeys } from "../app/useRowFocus";
import { CommentCounts } from "../app/useComments";
import { AttachmentCounts } from "../app/attachments/env";
import { DragCtx } from "../app/drag/DragContext";
import { RowActions } from "../app/rowActions";
import { ActionRow } from "./ActionRow";
import { SubtaskForm } from "./SubtaskForm";
import { TaskEditor } from "./TaskEditor";
import { blankValue, type EditorValue } from "./taskEditorValue";
import { useDone } from "./useDone";

/** 完了にしたチェックが付いたまま行を残す時間 (ms)。ProjectView と同じ。 */
export const LEAVE_DELAY_MS = 250;

/** 横断ビューの行のキー。番号はプロジェクトごとなので project と組にする。 */
export const taskKey = (t: Task) => `${t.project}/${t.no}`;

/** 完了にしたのにビューから消えない (保存の失敗など) 行を、完了表示のまま残し続けない上限 (ms)。 */
const LEAVE_MAX_MS = 3000;

type Entry = { task: Task; group: string; index: number; elapsed: boolean };

/**
 * 横断ビュー (今日 / 近日 / ラベル) の「完了にした直後の行」。完了にしたタスクは Rust のビューからすぐ消えるので、
 * LEAVE_DELAY_MS のあいだだけ元の位置 (グループ内の index) に完了表示のまま残してから退場させる。
 * 完了の保存と再取得が LEAVE_DELAY_MS より長くかかるときは、`tasks` (いま届いているビューの全行) から消えるまで
 * 完了表示のまま待つ (チェックが一瞬戻らない)。待つのは最長 LEAVE_MAX_MS。
 */
export function useLeaving(tasks: Task[]) {
  const [entries, setEntries] = useState<Map<string, Entry>>(() => new Map());
  const timers = useRef(new Map<string, number[]>());
  useEffect(
    () => () => {
      timers.current.forEach((ids) => ids.forEach((id) => window.clearTimeout(id)));
      timers.current.clear();
    },
    [],
  );

  const drop = (k: string) =>
    setEntries((m) => {
      if (!m.has(k)) return m;
      const n = new Map(m);
      n.delete(k);
      return n;
    });
  const clearTimers = (k: string) => {
    timers.current.get(k)?.forEach((id) => window.clearTimeout(id));
    timers.current.delete(k);
  };

  const begin = (t: Task, group: string, index: number) => {
    const k = taskKey(t);
    clearTimers(k);
    setEntries((m) => new Map(m).set(k, { task: { ...t, progress: 100 }, group, index, elapsed: false }));
    const elapse = window.setTimeout(
      () =>
        setEntries((m) => {
          const e = m.get(k);
          return e && !e.elapsed ? new Map(m).set(k, { ...e, elapsed: true }) : m;
        }),
      LEAVE_DELAY_MS,
    );
    const giveUp = window.setTimeout(() => {
      timers.current.delete(k);
      drop(k);
    }, LEAVE_MAX_MS);
    timers.current.set(k, [elapse, giveUp]);
  };
  const cancel = (t: Task) => {
    const k = taskKey(t);
    clearTimers(k);
    drop(k);
  };
  const isLeaving = (t: Task) => entries.has(taskKey(t));

  // 時間が過ぎた行は、まだ未完了としてビューに残っている間だけ保持する。消えたら (または完了で届いたら) 手放す。
  // 繰り返しのタスクは完了すると未完了のまま次の期限へ進んで戻ってくる。期限が変わっていたら、それも手放す。
  const openByKey = new Map(tasks.filter((t) => t.progress < 100).map((t) => [taskKey(t), t]));
  useEffect(() => {
    const done = [...entries]
      .filter(([k, e]) => {
        if (!e.elapsed) return false;
        const now = openByKey.get(k);
        return !now || now.due !== e.task.due || now.dueTime !== e.task.dueTime;
      })
      .map(([k]) => k);
    if (done.length === 0) return;
    done.forEach(clearTimers);
    setEntries((m) => {
      const n = new Map(m);
      done.forEach((k) => n.delete(k));
      return n;
    });
  });

  /** `list` (そのグループの現在の行) に、すでにビューから消えた退場中の行を元の位置へ戻して返す。 */
  const merge = (group: string, list: Task[]): Task[] => {
    const present = new Set(list.map(taskKey));
    const back = [...entries.entries()]
      .filter(([k, e]) => e.group === group && !e.elapsed && !present.has(k))
      .sort((a, b) => a[1].index - b[1].index);
    if (back.length === 0) return list;
    const out = list.slice();
    for (const [, e] of back) out.splice(Math.min(e.index, out.length), 0, e.task);
    return out;
  };

  return { begin, cancel, isLeaving, merge };
}

/** Project name -> color (a CSS color), for the `#` after the project on cross-view rows. Main provides it. */
export const ProjectColors = createContext<Record<string, string>>({});

export type CrossRowsOptions = {
  /** いまビューに届いている全行 (退場中の行を手放す判断に使う)。 */
  tasks: Task[];
  /** 渡すと実アプリの挙動 (完了は task.progress から決まり、完了直後の行は残してから畳む)。無ければ見た目だけのトグル。 */
  onToggleDone?: (t: Task, done: boolean) => void;
  onOpenTask?: (t: Task) => void;
  /** 行の期限ラベル。無ければ出さない。 */
  date?: (t: Task) => TaskRowProps["date"];
  /** キーボードのフォーカス行 (taskKey)。その行の TaskRow に `focused` を渡す。 */
  focusedKey?: string;
  /** 描画した行のキーを表示順に親へ知らせる (変わったときだけ呼ぶ。ビューが消えるときは [])。 */
  onVisibleKeys?: (keys: string[]) => void;
  /** Which view the rows are dragged from (spec 3). Without it the rows have no drag handle. */
  dragView?: "today" | "upcoming" | "label";
  /** A handle press on a row of `group` while the list cannot be reordered (sorted / grouped): shows the way-back toast. */
  onHandleLocked?: (group: string) => void;
};

/**
 * 今日 / 近日 / ラベル詳細の行 (チェック・退場・開く) を作る。戻り値の `rows(group, list)` が、グループ `group` の
 * `list` を描画する要素にする。`onToggleDone` が無いときは従来どおりの素の TaskRow の並び (ラッパーなし)。
 */
export function useCrossRows({ tasks, onToggleDone, onOpenTask, date, focusedKey, onVisibleKeys, dragView, onHandleLocked }: CrossRowsOptions) {
  const drag = useContext(DragCtx);
  const { isDone: fakeDone, toggle: fakeToggle } = useDone();
  const colors = useContext(ProjectColors);
  const commentCounts = useContext(CommentCounts);
  const attachmentCounts = useContext(AttachmentCounts);
  const leave = useLeaving(tasks);
  // `rows()` を呼んだ順 (= 表示順) に積む。描画ごとに作り直し、コミット後に useReportKeys が読む。
  const shown: string[] = [];
  useReportKeys(() => shown, onVisibleKeys);

  const isDone = (t: Task) => (onToggleDone ? t.progress === 100 || leave.isLeaving(t) : fakeDone(t));
  const toggle = (t: Task, group: string, index: number) => {
    if (!onToggleDone) {
      fakeToggle(t);
      return;
    }
    const next = !isDone(t);
    if (next) leave.begin(t, group, index);
    else leave.cancel(t);
    onToggleDone(t, next);
  };
  const row = (group: string, dups?: ReadonlySet<string>) => (t: Task, index: number) => {
    // A repeated copy (label grouping) shares the task's editors and focus: only the first copy takes part in them.
    const dup = dups?.has(taskKey(t)) ?? false;
    if (!dup) shown.push(taskKey(t));
    const el = (
      <ActionRow
        key={onToggleDone ? taskKey(t) : t.no}
        task={t}
        canInsert={false}
        dup={dup}
        rowProps={{
          title: t.title,
          done: isDone(t),
          priority: t.priority,
          date: date?.(t),
          recurring: onToggleDone && t.rrule ? true : undefined,
          estimateMinutes: t.estimateMinutes,
          project: t.project,
          section: t.category ?? undefined,
          projectColor: colors[t.project],
          commentCount: commentCounts[taskKey(t)],
          attachmentCount: attachmentCounts[taskKey(t)],
          focused: !dup && focusedKey === taskKey(t),
          onClick: onOpenTask ? () => onOpenTask(t) : undefined,
          onToggleDone: () => toggle(t, group, index),
          // The overdue rows only go to the sidebar: as "label" they are no target for the Today order or the Upcoming days.
          onHandlePointerDown:
            drag && dragView
              ? (e) => {
                  onHandleLocked?.(group);
                  drag.start(
                    e,
                    { kind: "task", task: t, view: group === "overdue" ? "label" : dragView, depth: 0, height: 0, subtree: new Set([taskKey(t)]) },
                    <TaskRow title={t.title} done={false} priority={t.priority} hideActions />,
                  );
                }
              : undefined,
          dragging: !dup && drag?.active?.kind === "task" && drag.active.task.no === t.no && drag.active.task.project === t.project,
        }}
      />
    );
    const marked = dragView && !dup ? (
      <div key={onToggleDone ? undefined : t.no} data-row="" data-row-kind="task" data-key={taskKey(t)} data-no={t.no} data-depth="0" data-parent="" data-section="">
        {el}
      </div>
    ) : (
      el
    );
    return onToggleDone ? (
      <Collapse key={taskKey(t)} enterY={-8} duration={0.1}>
        {marked}
      </Collapse>
    ) : (
      marked
    );
  };
  return (group: string, list: Task[], dups?: ReadonlySet<string>) => {
    const items = (onToggleDone ? leave.merge(group, list) : list).map(row(group, dups));
    return onToggleDone ? <AnimatePresence initial={false}>{items}</AnimatePresence> : items;
  };
}

/** `open` の間、`ref` の外での mousedown で `close` を呼ぶ (HeaderActions の MoreMenu と同じ判定)。 */
export function useOutsideClose(ref: RefObject<HTMLElement | null>, open: boolean, close: () => void) {
  const closeRef = useRef(close);
  closeRef.current = close;
  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (e.target instanceof Node && !ref.current?.contains(e.target)) closeRef.current();
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [open, ref]);
}

/**
 * 「タスクを追加」行。`onAdd` があるとクリックでインライン入力 (SubtaskForm、ProjectView と同じ) に変わり、
 * 確定でタイトルを渡す。無いときは見た目だけの行。
 */
export function AddSlot({ label, defaults = {}, onAdd }: { label?: string; defaults?: Partial<EditorValue>; onAdd?: (title: string) => void }) {
  const ctx = useContext(RowActions);
  const [adding, setAdding] = useState(false);
  // Spec ② §3.4: the same editor as the project screen, with this view's first values (Today: today, a label: it).
  if (ctx && adding) {
    return (
      <TaskEditor
        mode="add"
        initial={blankValue(ctx.inbox, null, defaults)}
        projects={ctx.projects}
        inbox={ctx.inbox}
        allLabels={ctx.allLabels}
        parse={ctx.parse}
        today={ctx.today}
        onCancel={() => setAdding(false)}
        onSubmit={(v) => ctx.add(v).then((no) => no !== null)}
      />
    );
  }
  if (onAdd && adding) {
    return (
      <SubtaskForm
        autoFocus
        compact
        placeholder="タスク名"
        submitLabel="タスクを追加"
        onCancel={() => setAdding(false)}
        onSubmit={(title) => {
          setAdding(false);
          onAdd(title.trim());
        }}
      />
    );
  }
  return <AddTaskRow label={label} onClick={ctx || onAdd ? () => setAdding(true) : undefined} />;
}

/** 「表示」のフィルターで隠した件数の 1 行 (ProjectView と同じ)。 */
export function FilterNote({ count }: { count: number }) {
  if (count <= 0) return null;
  return (
    <div style={{ fontFamily: "var(--font-body)", fontSize: 13, lineHeight: "19px", color: "var(--color-text-secondary)", marginBottom: "var(--space-2)" }}>
      {count} 件を隠しています (フィルター)
    </div>
  );
}

/** グループ内の 2 つ目以降のコピー (taskKey) の集合。ラベルでまとめると 1 つのタスクが複数のグループに出る。 */
export function dupKeysOf(g: { key: string; rows: { key: string; task: Task }[] }, first: ReadonlySet<string>): Set<string> {
  return new Set(g.rows.filter((r) => !first.has(r.key)).map((r) => taskKey(r.task)));
}

/** 読み込めなかったプロジェクトがあるとき、横断ビューの上に出す 1 行の注記 (仕様 §7)。 */
export function HiddenNote({ names }: { names?: string[] }) {
  if (!names || names.length === 0) return null;
  return (
    <div style={{ fontSize: 13, color: "var(--color-text-secondary)", padding: "4px 0" }}>
      「{names.join("」「")}」は読み込めていません (サイドバーから開いて確認)
    </div>
  );
}
