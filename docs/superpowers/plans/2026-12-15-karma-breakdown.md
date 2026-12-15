# Karma Breakdown Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Under each day of 「前回の更新」 on the karma level page, a tap opens the list of what changed the points that day (each completed task with its points and parts, the goal bonuses, the penalty, and the amount kept by the floor at 0).

**Architecture:** `karma::summarize` (pure Rust, `src-tauri/core/src/domain/karma.rs`) builds each day's change from a list of items, so the items always add up to the change. `Karma.updates` turns from `(date, points, change)` tuples into `Update` structs that carry those items. The shared web part `LevelsPane` (`src/views/productivityParts.tsx`) makes each update row a toggle that opens the items below it. Desktop (D-19) and iPhone (M-21) both use `LevelsPane`, so one change covers both.

**Tech Stack:** Rust (chrono, serde), React + TypeScript, lucide-react icons, `node --test` for pure web helpers, Storybook.

**Spec:** `docs/superpowers/specs/2026-12-14-productivity-health-design.md` section 3.1 (「点の内訳の一覧 (何で何点入ったか)」). Approved designs: `design/opendesign/screens/D-19b.html`, `design/opendesign/screens/M-21b.html`, and the D-19b / M-21b paragraph in `design/storyboard.md` (section 「D-19 / M-19〜M-21 生産性」).

## Global Constraints

- Point rule (unchanged): a completion earns 1 + weight (unset = 1) + 1 when on time + one per 30 minutes of estimate (at most 4). Day goal bonus 5, week goal bonus 20 (on the last day of a finished week), penalty 30, total never below 0.
- Days off: completions earn 0, no day bonus, no penalty. The week bonus still lands on a day off. Vacation days: completions and day bonus count, no penalty.
- Wording, verbatim from the approved design: task line = task name, under it 「基本 1・重さ 2・期限どおり 1・見積もり 2」 (parts that are 0 are left out, separator 「・」). Other lines: 「1日のゴール達成」, 「1週間のゴール達成」, 「期限切れの減点」, 「0 で止まった分」. A task on a day off shows 「+0」 and under it 「休みの日」.
- Item points show a sign always: 「+6」, 「+0」, 「-30」 (ASCII minus, like the existing rows). Negative item points are red (`var(--color-danger)`); others use `var(--color-text-primary)`.
- Order inside a day: tasks and penalties by time, then 「1日のゴール達成」, then 「1週間のゴール達成」, then 「0 で止まった分」 last.
- The items of a day always add up to that day's change.
- The row shows a chevron on the right: down when closed, up when open (lucide `ChevronDown` / `ChevronUp`, size 16, colour `var(--color-text-muted)`). Tap again closes. Several days may be open at once.
- No change to the completion log format (`_activity/*.jsonl`).
- Mock and test data are invented: no real user data or personal names.
- Commits: no `Co-Authored-By` or any AI attribution trailer.
- Docs are Japanese and are updated in the same task as the code (docs/03-desktop.md, docs/04-iphone.md, docs/internal/hand-checks.md).

## Review Focus

- A day where the floor at 0 stopped the drop (penalty larger than the points held): the items must still add up to the shown change, via the 「0 で止まった分」 line. Pinned by Task 1 test `breakdown_penalty_and_floor_add_up_to_the_change`.
- A completion on a day off: listed with 0 points and 「休みの日」, not hidden, not counted. Pinned by Task 1 test `breakdown_day_off_task_is_zero_and_the_week_bonus_is_listed` and Task 2 test `partsLine says 休みの日 for a day-off task`.
- An undone completion (`undo` line): must not appear in the items. Pinned by Task 1 test `breakdown_leaves_out_an_undone_completion`.
- A penalty on a day off or during vacation: not applied, so not listed. Pinned by Task 1 test `breakdown_penalty_and_floor_add_up_to_the_change` (the Saturday penalty).
- A task whose `title` is missing in the log (old lines): the row must not be blank. Task 2 `itemLabel` falls back to 「タスク」; pinned by Task 2 test `itemLabel names each kind`.

---

### Task 1: Items in `karma::summarize`

**Files:**
- Modify: `src-tauri/core/src/domain/karma.rs` (types near line 26-66, `summarize` near line 268-395, tests module)

**Interfaces:**
- Consumes: `Entry` (`crate::store::activity`), `Op`, `ProductivitySettings` (unchanged).
- Produces (serde camelCase, sent to the web as part of `Summary`):
  - `pub enum ItemKind { Task, DayGoal, WeekGoal, Penalty, Floor }` serialized as `"task" | "dayGoal" | "weekGoal" | "penalty" | "floor"`.
  - `pub struct Parts { pub base: i64, pub weight: i64, pub on_time: i64, pub estimate: i64 }` (JSON `onTime`), with `fn total(&self) -> i64`.
  - `pub fn parts_for(e: &Entry) -> Parts`; `points_for(e)` stays and returns `parts_for(e).total()`.
  - `pub struct Item { pub kind: ItemKind, pub points: i64, pub title: Option<String>, pub parts: Option<Parts> }`. `title` is set for tasks only. `parts` is `Some` for a task on a working day, `None` for a task on a day off and for every other kind.
  - `pub struct Update { pub date: NaiveDate, pub points: i64, pub change: i64, pub items: Vec<Item> }`.
  - `Karma.updates: Vec<Update>` (was `Vec<(NaiveDate, i64, i64)>`), still newest first, last 14 days with a change.

- [ ] **Step 1: Write the failing tests**

In the `tests` module of `karma.rs`, add these helpers after `no_goals()`:

```rust
    /// The updates as (date, points, change), for tests that do not look at the items.
    fn short(k: &Karma) -> Vec<(NaiveDate, i64, i64)> {
        k.updates.iter().map(|u| (u.date, u.points, u.change)).collect()
    }

    fn task(points: i64, parts: Option<(i64, i64, i64, i64)>) -> Item {
        Item {
            kind: ItemKind::Task,
            points,
            title: Some("t".into()),
            parts: parts.map(|(base, weight, on_time, estimate)| Parts {
                base,
                weight,
                on_time,
                estimate,
            }),
        }
    }

    fn line(kind: ItemKind, points: i64) -> Item {
        Item {
            kind,
            points,
            title: None,
            parts: None,
        }
    }

    fn sums_match(k: &Karma) {
        for u in &k.updates {
            let sum: i64 = u.items.iter().map(|i| i.points).sum();
            assert_eq!(sum, u.change, "items of {} add up to the change", u.date);
        }
    }
```

Then add the tests:

```rust
    #[test]
    fn breakdown_lists_the_day_in_time_order() {
        // Tue 12-01: 15:00 weight 3, due that day, 60 min -> 1 + 3 + 1 + 2 = 7; 09:00 plain -> 2.
        let late = done("2026-12-01T15:00", "仕事", Some(3), Some(60), Some("2026-12-01"));
        let early = plain("2026-12-01T09:00");
        let k = summarize(&[late, early], &no_goals(), "mon", day("2026-12-01"))
            .karma
            .unwrap();
        assert_eq!(short(&k), vec![(day("2026-12-01"), 9, 9)]);
        assert_eq!(
            k.updates[0].items,
            vec![task(2, Some((1, 1, 0, 0))), task(7, Some((1, 3, 1, 2)))]
        );
    }

    #[test]
    fn breakdown_day_off_task_is_zero_and_the_week_bonus_is_listed() {
        // Mon 12-07 .. Fri 12-11 one completion each, and one on Sun 12-13 (a day off).
        // Daily goal 1, weekly goal 5.
        let mut e: Vec<Entry> = (7..=11)
            .map(|d| plain(&format!("2026-12-{d:02}T10:00")))
            .collect();
        e.push(plain("2026-12-13T10:00"));
        let st = ProductivitySettings {
            daily_goal: 1,
            weekly_goal: 5,
            ..s()
        };
        let k = summarize(&e, &st, "mon", day("2026-12-14")).karma.unwrap();
        sums_match(&k);
        let sun = &k.updates[0];
        assert_eq!((sun.date, sun.change), (day("2026-12-13"), 20));
        assert_eq!(
            sun.items,
            vec![task(0, None), line(ItemKind::WeekGoal, 20)]
        );
        let fri = &k.updates[1];
        assert_eq!((fri.date, fri.change), (day("2026-12-11"), 7));
        assert_eq!(
            fri.items,
            vec![task(2, Some((1, 1, 0, 0))), line(ItemKind::DayGoal, 5)]
        );
    }

    #[test]
    fn breakdown_penalty_and_floor_add_up_to_the_change() {
        // Tue 12-01: 5 completions = 10. Fri 12-04 penalty: 10 - 30 stops at 0 (change -10).
        // Sat 12-05 penalty: a day off, not applied, so no update that day.
        let mut e: Vec<Entry> = (0..5).map(|_| plain("2026-12-01T10:00")).collect();
        e.push(Entry::penalty(at("2026-12-04T09:00"), "dev"));
        e.push(Entry::penalty(at("2026-12-05T09:00"), "dev"));
        let k = summarize(&e, &no_goals(), "mon", day("2026-12-14"))
            .karma
            .unwrap();
        sums_match(&k);
        assert_eq!(
            short(&k),
            vec![(day("2026-12-04"), 0, -10), (day("2026-12-01"), 10, 10)]
        );
        assert_eq!(
            k.updates[0].items,
            vec![line(ItemKind::Penalty, -30), line(ItemKind::Floor, 20)]
        );
        assert_eq!(k.updates[1].items.len(), 5);
    }

    #[test]
    fn breakdown_leaves_out_an_undone_completion() {
        let a = plain("2026-12-01T09:00");
        let b = plain("2026-12-01T10:00");
        let u = undo_of(&b, "u1");
        let k = summarize(&[a, b, u], &no_goals(), "mon", day("2026-12-01"))
            .karma
            .unwrap();
        assert_eq!(k.updates[0].items, vec![task(2, Some((1, 1, 0, 0)))]);
    }

    #[test]
    fn parts_serialize_in_camel_case() {
        let json = serde_json::to_value(task(3, Some((1, 1, 1, 0)))).unwrap();
        assert_eq!(json["kind"], "task");
        assert_eq!(json["parts"]["onTime"], 1);
        assert_eq!(serde_json::to_value(ItemKind::DayGoal).unwrap(), "dayGoal");
    }
```

Change the existing assertions that compare `updates` with tuples:
- In `penalties_skip_days_off_and_vacation_and_never_go_below_zero`, replace the two `assert_eq!(k.updates[..], (...))` lines with:

```rust
        assert_eq!(short(&k)[0], (day("2026-12-04"), 10, -30));
        assert_eq!(short(&k)[1], (day("2026-12-01"), 40, 40));
        sums_match(&k);
```

- In `bonuses_are_given_once_per_met_day_and_week`, replace `assert_eq!(k.updates, vec![...])` with `assert_eq!(short(&k), vec![...])` (same tuples), and add `sums_match(&k);` after it.

`undo_of` already exists in the tests module (near line 536). `serde_json` is already a dependency of `powertodo-core`.

The docs images (`npm run capture:docs`) show only the 1日 pages, so they do not change.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test --manifest-path src-tauri/Cargo.toml -p powertodo-core domain::karma`
Expected: compile errors (`Item`, `ItemKind`, `Parts` not found; `u.date` on a tuple).

- [ ] **Step 3: Implement**

Replace `points_for` (near line 26) with:

```rust
/// The parts of a completion's points: 1, weight (unset = 1), 1 when on time, one per 30
/// minutes of estimate (at most 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Parts {
    pub base: i64,
    pub weight: i64,
    pub on_time: i64,
    pub estimate: i64,
}

impl Parts {
    pub fn total(&self) -> i64 {
        self.base + self.weight + self.on_time + self.estimate
    }
}

pub fn parts_for(e: &Entry) -> Parts {
    Parts {
        base: 1,
        weight: i64::from(e.weight.unwrap_or(1)),
        on_time: i64::from(e.on_time.unwrap_or(false)),
        estimate: i64::from((e.estimate.unwrap_or(0) / 30).min(4)),
    }
}

pub fn points_for(e: &Entry) -> i64 {
    parts_for(e).total()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemKind {
    Task,
    DayGoal,
    WeekGoal,
    Penalty,
    /// What the floor at 0 kept: the change minus the sum of the other items.
    Floor,
}

/// One line of a day's breakdown. `title` is for tasks only. `parts` is `Some` for a task on
/// a working day, `None` for a task on a day off (0 points) and for every other kind.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub kind: ItemKind,
    pub points: i64,
    pub title: Option<String>,
    pub parts: Option<Parts>,
}

impl Item {
    fn line(kind: ItemKind, points: i64) -> Self {
        Item {
            kind,
            points,
            title: None,
            parts: None,
        }
    }
}

/// A day whose points changed: points at the end of the day, the change, and its items
/// (they add up to `change`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    pub date: NaiveDate,
    pub points: i64,
    pub change: i64,
    pub items: Vec<Item>,
}
```

In `Karma`, change the field and its doc comment:

```rust
    /// Newest first, last 14 days with a change.
    pub updates: Vec<Update>,
```

In `summarize`:
- Delete `base_points` and `penalties` and their loops (they are only used by the karma block). Keep `counts` and `projects`.
- Replace the start of the `let karma = s.karma.then(|| { ... })` block, from `let mut delta = vec![0i64; n];` through the end of the week-bonus loop, with:

```rust
        // Each day's items; the day's change before the floor is their sum.
        let mut timed: Vec<Vec<(chrono::NaiveDateTime, Item)>> = vec![Vec::new(); n];
        for e in &done {
            if let Some(i) = index(e.at.date()) {
                let (points, parts) = if off[i] {
                    (0, None)
                } else {
                    let p = parts_for(e);
                    (p.total(), Some(p))
                };
                timed[i].push((
                    e.at,
                    Item {
                        kind: ItemKind::Task,
                        points,
                        title: e.title.clone(),
                        parts,
                    },
                ));
            }
        }
        for e in entries.iter().filter(|e| e.op == Op::Penalty) {
            if let Some(i) = index(e.at.date()) {
                if !off[i] && !vacation[i] {
                    timed[i].push((e.at, Item::line(ItemKind::Penalty, -PENALTY)));
                }
            }
        }
        let mut items: Vec<Vec<Item>> = timed
            .into_iter()
            .map(|mut day| {
                day.sort_by_key(|(at, _)| *at); // stable: same minute keeps log order
                day.into_iter().map(|(_, item)| item).collect()
            })
            .collect();
        for i in 0..n {
            if !off[i] && s.daily_goal > 0 && counts[i] >= s.daily_goal {
                items[i].push(Item::line(ItemKind::DayGoal, DAY_BONUS));
            }
        }
        // The week bonus lands on the last day of a finished week that met its goal.
        for (ws, count, _) in &weeks {
            let last = *ws + Duration::days(6);
            if s.weekly_goal > 0 && *count >= s.weekly_goal && last <= today {
                if let Some(i) = index(last) {
                    items[i].push(Item::line(ItemKind::WeekGoal, WEEK_BONUS));
                }
            }
        }
        let delta: Vec<i64> = items
            .iter()
            .map(|day| day.iter().map(|i| i.points).sum())
            .collect();
```

- Replace the `let updates = ...` expression with:

```rust
        let updates = (0..14)
            .filter_map(|k| {
                let d = today - Duration::days(k);
                let i = index(d)?;
                let before = if i > 0 { totals[i - 1] } else { 0 };
                let change = totals[i] - before;
                if change == 0 {
                    return None;
                }
                let mut day = items[i].clone();
                if change != delta[i] {
                    day.push(Item::line(ItemKind::Floor, change - delta[i]));
                }
                Some(Update {
                    date: d,
                    points: totals[i],
                    change,
                    items: day,
                })
            })
            .collect();
```

Add `NaiveDateTime` to the `chrono` import at the top instead of the `chrono::NaiveDateTime` path if clippy prefers it; either compiles.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --manifest-path src-tauri/Cargo.toml -p powertodo-core domain::karma`
Expected: all karma tests PASS (the 5 new ones and the existing ones).

Then: `cargo test --manifest-path src-tauri/Cargo.toml --workspace 2>&1 | grep -E '^test result|FAILED|panicked'`
Expected: every crate passes except the known flaky `store::watcher::tests::batches_are_delivered_after_quiet_period` (pre-existing, not touched here). `cargo clippy --manifest-path src-tauri/Cargo.toml -p powertodo-core -- -D warnings` clean.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/core/src/domain/karma.rs
git commit -m "feat(karma): per-day items behind each update (tasks, bonuses, penalty, floor)"
```

---

### Task 2: Open the breakdown under each day (desktop and iPhone)

**Files:**
- Modify: `src/types/model.ts:236-237` (Karma type)
- Modify: `src/app/productivity.ts` (new helpers after `signed`)
- Modify: `src/app/productivity.test.ts`
- Modify: `src/mock/productivity.ts` (karma `trend` and `updates`)
- Modify: `src/views/productivityParts.tsx` (`LevelsPane`)
- Modify: `src/views/Productivity.tsx` (prop `initialOpenDays`)
- Modify: `src/views/mobile/MobileProductivity.tsx` (prop `initialOpenDays`)
- Modify: `src/views/Productivity.stories.tsx`, `src/views/mobile/MobileProductivity.stories.tsx`
- Modify: `docs/03-desktop.md` (line ~249), `docs/04-iphone.md` (line ~107), `docs/internal/hand-checks.md` (生産性とカルマ table)

**Interfaces:**
- Consumes (JSON from Task 1): `updates: { date: string; points: number; change: number; items: { kind: "task" | "dayGoal" | "weekGoal" | "penalty" | "floor"; points: number; title: string | null; parts: { base: number; weight: number; onTime: number; estimate: number } | null }[] }[]`.
- Produces: `itemLabel(it: KarmaItem): string`, `partsLine(it: KarmaItem): string | null`, `itemPoints(n: number): string` in `src/app/productivity.ts`; `LevelsPane` prop `initialOpenDays?: string[]`; `Productivity` and `MobileProductivity` prop `initialOpenDays?: string[]` (stories only).

- [ ] **Step 1: Types**

In `src/types/model.ts`, replace the `Karma` doc comment and type with:

```ts
export type KarmaItemKind = "task" | "dayGoal" | "weekGoal" | "penalty" | "floor";
/** The parts of a completion's points. */
export type KarmaParts = { base: number; weight: number; onTime: number; estimate: number };
/** One line of a day's breakdown. `title`: tasks only. `parts`: null for a task on a day off (0 points) and for other kinds. */
export type KarmaItem = { kind: KarmaItemKind; points: number; title: string | null; parts: KarmaParts | null };
/** A day whose points changed; `items` add up to `change`. */
export type KarmaUpdate = { date: string; points: number; change: number; items: KarmaItem[] };
/** `trend`: end-of-day points of the last 7 days, oldest first. `updates`: newest first. */
export type Karma = { points: number; level: number; levelName: string; nextName: string | null; toNext: number | null; trend: [string, number][]; updates: KarmaUpdate[] };
```

- [ ] **Step 2: Write the failing helper tests**

In `src/app/productivity.test.ts`, add `itemLabel, itemPoints, partsLine` to the import from `./productivity.ts` and `KarmaItem` to the type import, then add:

```ts
const taskItem = (parts: KarmaItem["parts"], points: number, title: string | null = "議事録をまとめる"): KarmaItem => ({ kind: "task", points, title, parts });

test("itemLabel names each kind", () => {
  assert.equal(itemLabel(taskItem({ base: 1, weight: 2, onTime: 1, estimate: 2 }, 6)), "議事録をまとめる");
  assert.equal(itemLabel(taskItem(null, 0, null)), "タスク");
  assert.equal(itemLabel({ kind: "dayGoal", points: 5, title: null, parts: null }), "1日のゴール達成");
  assert.equal(itemLabel({ kind: "weekGoal", points: 20, title: null, parts: null }), "1週間のゴール達成");
  assert.equal(itemLabel({ kind: "penalty", points: -30, title: null, parts: null }), "期限切れの減点");
  assert.equal(itemLabel({ kind: "floor", points: 20, title: null, parts: null }), "0 で止まった分");
});

test("partsLine lists the non-zero parts", () => {
  assert.equal(partsLine(taskItem({ base: 1, weight: 2, onTime: 1, estimate: 2 }, 6)), "基本 1・重さ 2・期限どおり 1・見積もり 2");
  assert.equal(partsLine(taskItem({ base: 1, weight: 1, onTime: 0, estimate: 0 }, 2)), "基本 1・重さ 1");
  assert.equal(partsLine({ kind: "dayGoal", points: 5, title: null, parts: null }), null);
});

test("partsLine says 休みの日 for a day-off task", () => {
  assert.equal(partsLine(taskItem(null, 0)), "休みの日");
});

test("itemPoints always shows the sign", () => {
  assert.equal(itemPoints(6), "+6");
  assert.equal(itemPoints(0), "+0");
  assert.equal(itemPoints(-30), "-30");
});
```

Run: `npm run -s test:web`
Expected: FAIL (`itemLabel` is not exported).

- [ ] **Step 3: Helpers**

In `src/app/productivity.ts`, add `KarmaItem` to the type import from `../types/model` and add after `signed`:

```ts
/** The left text of a breakdown line. A task without a name in the log shows 「タスク」. */
export function itemLabel(it: KarmaItem): string {
  switch (it.kind) {
    case "task":
      return it.title || "タスク";
    case "dayGoal":
      return "1日のゴール達成";
    case "weekGoal":
      return "1週間のゴール達成";
    case "penalty":
      return "期限切れの減点";
    case "floor":
      return "0 で止まった分";
  }
}

/** The small line under a task: 「基本 1・重さ 2・期限どおり 1・見積もり 2」 (0 parts left out), 「休みの日」 on a day off; null for other kinds. */
export function partsLine(it: KarmaItem): string | null {
  if (it.kind !== "task") return null;
  if (!it.parts) return "休みの日";
  const p = it.parts;
  const parts: [string, number][] = [["基本", p.base], ["重さ", p.weight], ["期限どおり", p.onTime], ["見積もり", p.estimate]];
  return parts.filter(([, n]) => n > 0).map(([label, n]) => `${label} ${n}`).join("・");
}

/** 「+6」 / 「+0」 / 「-30」 for the breakdown lines (always signed). */
export function itemPoints(n: number): string {
  return n >= 0 ? `+${n}` : String(n);
}
```

Run: `npm run -s test:web`
Expected: PASS.

- [ ] **Step 4: Mock data**

In `src/mock/productivity.ts`, replace the karma `trend` and `updates` (invented data; each day's items add up to its change, and the points chain matches the trend; 2026-12-14 is a Monday, days off are Saturday and Sunday):

```ts
    trend: [["2026-12-08", 762], ["2026-12-09", 741], ["2026-12-10", 760], ["2026-12-11", 781], ["2026-12-12", 781], ["2026-12-13", 801], ["2026-12-14", 812]],
    updates: [
      { date: "2026-12-14", points: 812, change: 11, items: [
        { kind: "task", points: 6, title: "議事録をまとめる", parts: { base: 1, weight: 2, onTime: 1, estimate: 2 } },
        { kind: "task", points: 3, title: "請求書を送る", parts: { base: 1, weight: 1, onTime: 1, estimate: 0 } },
        { kind: "task", points: 2, title: "牛乳を買う", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
      ] },
      { date: "2026-12-13", points: 801, change: 20, items: [
        { kind: "task", points: 0, title: "ゴミを出す", parts: null },
        { kind: "weekGoal", points: 20, title: null, parts: null },
      ] },
      { date: "2026-12-11", points: 781, change: 21, items: [
        { kind: "task", points: 4, title: "見積書を作る", parts: { base: 1, weight: 1, onTime: 1, estimate: 1 } },
        { kind: "task", points: 3, title: "会議の準備", parts: { base: 1, weight: 1, onTime: 1, estimate: 0 } },
        { kind: "task", points: 3, title: "資料を印刷する", parts: { base: 1, weight: 1, onTime: 1, estimate: 0 } },
        { kind: "task", points: 2, title: "洗濯", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "task", points: 4, title: "本を読む", parts: { base: 1, weight: 1, onTime: 0, estimate: 2 } },
        { kind: "dayGoal", points: 5, title: null, parts: null },
      ] },
      { date: "2026-12-10", points: 760, change: 19, items: [
        { kind: "task", points: 2, title: "メールに返信", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "task", points: 2, title: "日報を書く", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "task", points: 2, title: "経費を入力する", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "task", points: 2, title: "電話をかける", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "task", points: 2, title: "ゴミを出す", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "task", points: 2, title: "パンを買う", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "task", points: 2, title: "本を読む", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "dayGoal", points: 5, title: null, parts: null },
      ] },
      { date: "2026-12-09", points: 741, change: -21, items: [
        { kind: "task", points: 2, title: "日報を書く", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "task", points: 2, title: "洗濯", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
        { kind: "penalty", points: -30, title: null, parts: null },
        { kind: "task", points: 3, title: "請求書を送る", parts: { base: 1, weight: 1, onTime: 1, estimate: 0 } },
        { kind: "task", points: 2, title: "牛乳を買う", parts: { base: 1, weight: 1, onTime: 0, estimate: 0 } },
      ] },
    ],
```

- [ ] **Step 5: `LevelsPane`**

In `src/views/productivityParts.tsx`:
- Change the lucide import to `import { ChevronDown, ChevronRight, ChevronUp, Medal, Trophy } from "lucide-react";`.
- Add `itemLabel, itemPoints, partsLine` to the import from `../app/productivity`.
- Change the signature and add state:

```tsx
/** `gutter`: the side margin of the rows (the iPhone sheet has its own padding). `initialOpenDays`: stories, days whose breakdown starts open. */
export function LevelsPane({ karma, today, gutter = 16, initialOpenDays = [] }: { karma: Karma; today: string; gutter?: number; initialOpenDays?: string[] }) {
  const [open, setOpen] = useState<Set<string>>(() => new Set(initialOpenDays));
  const toggle = (date: string) =>
    setOpen((was) => {
      const next = new Set(was);
      if (next.has(date)) next.delete(date);
      else next.add(date);
      return next;
    });
```

- Replace the `karma.updates.map(...)` block (the rows under 「前回の更新」) with:

```tsx
      {karma.updates.map((u) => {
        const isOpen = open.has(u.date);
        return (
          <div key={u.date}>
            <button
              type="button"
              aria-expanded={isOpen}
              onClick={() => toggle(u.date)}
              style={{ display: "flex", alignItems: "center", width: `calc(100% - ${2 * gutter}px)`, margin: `0 ${gutter}px`, padding: "8px 0", border: 0, borderBottom: isOpen ? "none" : "1px solid var(--color-border)", background: "none", fontFamily: "var(--font-body)", color: "inherit", textAlign: "left", cursor: "pointer" }}
            >
              <div>
                <div style={{ fontSize: 18, lineHeight: "26px", fontWeight: 700 }}>{u.points}</div>
                <div style={{ fontSize: 12, lineHeight: "17px", color: "var(--color-text-secondary)" }}>{agoLabel(u.date, today)}</div>
              </div>
              <div style={{ marginLeft: "auto", fontSize: 14, fontWeight: 600, color: u.change < 0 ? "var(--color-danger)" : "var(--color-success)" }}>{signed(u.change)}</div>
              <span style={{ marginLeft: 8, display: "grid", placeItems: "center", color: "var(--color-text-muted)" }}>{isOpen ? <ChevronUp size={16} /> : <ChevronDown size={16} />}</span>
            </button>
            {isOpen && (
              <div style={{ margin: `0 ${gutter}px`, padding: "2px 0 8px 14px", borderBottom: "1px solid var(--color-border)" }}>
                {u.items.map((it, j) => {
                  const sub = partsLine(it);
                  return (
                    <div key={j} style={{ display: "flex", alignItems: "flex-start", padding: "6px 0" }}>
                      <div>
                        <div style={{ fontSize: 14, lineHeight: "20px" }}>{itemLabel(it)}</div>
                        {sub && <div style={{ fontSize: 12, lineHeight: "17px", color: "var(--color-text-secondary)" }}>{sub}</div>}
                      </div>
                      <div style={{ marginLeft: "auto", paddingLeft: 12, fontSize: 14, lineHeight: "20px", fontWeight: 600, color: it.points < 0 ? "var(--color-danger)" : "var(--color-text-primary)" }}>{itemPoints(it.points)}</div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        );
      })}
```

`useState` is already imported in this file.

- [ ] **Step 6: Pass `initialOpenDays` through**

`src/views/Productivity.tsx`: add to `ProductivityProps` after `initialTab?`:

```ts
  /** Stories: days of 「前回の更新」 whose breakdown starts open. */
  initialOpenDays?: string[];
```

Destructure it (`initialOpenDays`) in `Productivity(...)` and change the levels body to `<LevelsPane karma={karma} today={today} initialOpenDays={initialOpenDays} />`.

`src/views/mobile/MobileProductivity.tsx`: add the same prop and doc comment to `MobileProductivityProps` after `initialRules?`, destructure it, and change the levels body to `<LevelsPane karma={karma} today={today} gutter={0} initialOpenDays={initialOpenDays} />`.

- [ ] **Step 7: Stories**

`src/views/Productivity.stories.tsx`, after `Levels`:

```tsx
export const LevelsBreakdown: Story = { name: "カルマ レベル (内訳)", args: { initialPane: "levels", initialOpenDays: ["2026-12-13"] } };
```

`src/views/mobile/MobileProductivity.stories.tsx`, after `Levels`:

```tsx
export const LevelsBreakdown: Story = { name: "M-21b カルマ レベル (内訳)", render: () => <MobileProductivity {...base} initialPane="levels" initialOpenDays={["2026-12-14"]} /> };
```

- [ ] **Step 8: Docs**

`docs/03-desktop.md`, replace the line 「- 「カルマ レベル」は、8 段階のレベルと点の範囲、「現在のレベル」、「前回の更新」(日ごとの点の増減) を出す。」 with:

```markdown
- 「カルマ レベル」は、8 段階のレベルと点の範囲、「現在のレベル」、「前回の更新」(日ごとの点の増減) を出す。
- 「前回の更新」の日の行を押すと、その下に内訳が開く。もう一度押すと閉じる。内訳は、その日に完了したタスク (名前と点。下に「基本 1・重さ 2・期限どおり 1・見積もり 2」のような点の内わけ、0 の項目は書かない)、「1日のゴール達成」、「1週間のゴール達成」、「期限切れの減点」を時刻の順に並べる。休みの日に完了したタスクは「+0」で、下に「休みの日」と出る。点が 0 より下がらずに止まった日は、最後に「0 で止まった分」が出る。内訳の合計は、右の増減と同じになる。
```

`docs/04-iphone.md`, after the line about 「›」 and 「ⓘ」 (line ~107), add:

```markdown
- 「カルマ レベル」の「前回の更新」で日の行を押すと、その日の内訳が開く (中身は[デスクトップ](03-desktop.md)の「カルマ レベル」と同じ)。
```

`docs/internal/hand-checks.md`, add after the P.11 row:

```markdown
| P.12 | Mac と iPhone | カルマ レベル → 「前回の更新」の今日の行を押し、もう一度押す | 今日完了したタスクが名前と点で並び、内訳の合計が右の増減と同じ。もう一度押すと閉じる |
```

- [ ] **Step 9: Verify**

Run:
```bash
npm run -s test:web
npx tsc --noEmit -p .
npm run -s test:docs
npm run -s build-storybook >/dev/null 2>&1 && npm run -s check:stories
```
Expected: tests PASS, tsc clean, docs PASS, check:stories ends with `missing: none` (the two new stories are not under `Screens/`, so they do not change that count).

Open the two new stories in Storybook (`npm run storybook`) and compare with `design/opendesign/screens/D-19b.html` and `M-21b.html`: row chevrons, indented items, small grey parts line, red negative points.

- [ ] **Step 10: Commit**

```bash
git add src/types/model.ts src/app/productivity.ts src/app/productivity.test.ts src/mock/productivity.ts src/views/productivityParts.tsx src/views/Productivity.tsx src/views/mobile/MobileProductivity.tsx src/views/Productivity.stories.tsx src/views/mobile/MobileProductivity.stories.tsx docs/03-desktop.md docs/04-iphone.md docs/internal/hand-checks.md
git commit -m "feat(productivity): open the karma breakdown under each day of 前回の更新"
```
