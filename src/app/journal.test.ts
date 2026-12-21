import { test } from "node:test";
import assert from "node:assert/strict";
import { rowsAfterReload, sameItems, textAfterReload, dateLabel, monthGrid, orderTags, shiftMonth, sleepWindowOf, tagsPresent, toggleTag, countsText, weekdayName, applyPatch, emptyDay, firstLine, isWritten, itemsAcross, moveItem, PatchQueue, ratings, stepDate, tidyList, writtenDays } from "./journal.ts";

const day = (date: string, over: Partial<ReturnType<typeof emptyDay>> = {}) => ({ ...emptyDay(date), ...over });

test("stepDate never goes past today", () => {
  assert.equal(stepDate("2026-12-20", 1, "2026-12-21"), "2026-12-21");
  assert.equal(stepDate("2026-12-21", 1, "2026-12-21"), null);
  assert.equal(stepDate("2026-12-01", -1, "2026-12-21"), "2026-11-30");
});

test("isWritten is false for an empty day", () => {
  assert.equal(isWritten(emptyDay("2026-12-21")), false);
  assert.equal(isWritten(day("2026-12-21", { rating: 3 })), true);
  assert.equal(isWritten(day("2026-12-21", { learned: "x" })), true);
});

test("applyPatch replaces only the given fields", () => {
  const d = applyPatch(day("2026-12-21", { rating: 2, learned: "a" }), { learned: "b" });
  assert.equal(d.rating, 2);
  assert.equal(d.learned, "b");
});

test("tidyList trims and drops empty items", () => {
  assert.deepEqual(tidyList(["  a ", "", "  "]), ["a"]);
});

test("moveItem moves within bounds", () => {
  assert.deepEqual(moveItem(["a", "b", "c"], 1, -1), ["b", "a", "c"]);
  assert.deepEqual(moveItem(["a", "b"], 0, -1), ["a", "b"]);
  assert.deepEqual(moveItem(["a", "b"], 1, 1), ["a", "b"]);
});

test("firstLine takes the first non-empty line", () => {
  assert.equal(firstLine("\n  一行目\n二行目"), "一行目");
  assert.equal(firstLine(""), "");
});

test("writtenDays lists written days newest first and filters by tag", () => {
  const ds = [day("2026-12-19", { tags: ["疲れた"] }), emptyDay("2026-12-20"), day("2026-12-21", { rating: 4 })];
  assert.deepEqual(writtenDays(ds, null).map((d) => d.date), ["2026-12-21", "2026-12-19"]);
  assert.deepEqual(writtenDays(ds, "疲れた").map((d) => d.date), ["2026-12-19"]);
});

test("itemsAcross lists consult and concerns newest first", () => {
  const ds = [day("2026-12-19", { concerns: ["古い"] }), day("2026-12-21", { consult: ["相談"], concerns: ["新しい"], tags: ["疲れた"] })];
  const all = itemsAcross(ds, null);
  assert.deepEqual(all.concerns.map((x) => x.text), ["新しい", "古い"]);
  assert.deepEqual(all.consult, [{ text: "相談", date: "2026-12-21" }]);
  assert.deepEqual(itemsAcross(ds, "疲れた").concerns.map((x) => x.text), ["新しい"]);
});

test("ratings maps written dates to their rating", () => {
  assert.deepEqual(ratings([day("2026-12-21", { rating: 4 }), day("2026-12-20", { learned: "x" })]), { "2026-12-21": 4 });
});

test("take returns the oldest date's patch and clears it", () => {
  const q = new PatchQueue();
  q.add("2026-12-20", { learned: "a" });
  q.add("2026-12-21", { rating: 1 });
  q.add("2026-12-20", { rating: 3 });
  q.add("2026-12-20", { learned: "ab" });
  assert.deepEqual(q.take(), { date: "2026-12-20", patch: { learned: "ab", rating: 3 } });
  q.done("2026-12-20");
  assert.deepEqual(q.take(), { date: "2026-12-21", patch: { rating: 1 } });
  q.done("2026-12-21");
  assert.equal(q.take(), null);
});

test("a failed save keeps the patch under its own date", () => {
  const q = new PatchQueue();
  q.add("2026-12-20", { learned: "a" });
  q.take();
  q.fail("2026-12-20");
  assert.deepEqual(q.peek("2026-12-21"), {});
  assert.deepEqual(q.take(), { date: "2026-12-20", patch: { learned: "a" } });
});

test("a failed save does not overwrite newer edits", () => {
  const q = new PatchQueue();
  q.add("d", { learned: "a", rating: 2 });
  q.take();
  q.add("d", { learned: "ab" });
  q.fail("d");
  assert.deepEqual(q.take(), { date: "d", patch: { learned: "ab", rating: 2 } });
});

test("peek does not include another date's patch", () => {
  const q = new PatchQueue();
  q.add("2026-12-20", { learned: "a" });
  assert.deepEqual(q.peek("2026-12-21"), {});
  assert.deepEqual(q.peek("2026-12-20"), { learned: "a" });
});

test("peek includes the in-flight patch until it is acknowledged", () => {
  const q = new PatchQueue();
  q.add("d", { learned: "a" });
  q.take();
  assert.deepEqual(q.peek("d"), { learned: "a" });
  q.done("d");
  assert.deepEqual(q.peek("d"), {});
});

test("later edits to a field override the in-flight value", () => {
  const q = new PatchQueue();
  q.add("d", { learned: "a", rating: 2 });
  q.take();
  q.add("d", { learned: "ab" });
  assert.deepEqual(q.peek("d"), { learned: "ab", rating: 2 });
});

test("dateLabel and weekdayName", () => {
  assert.equal(dateLabel("2026-12-21"), "12月21日 (月)");
  assert.equal(weekdayName("2026-12-18"), "金曜日");
});

test("tags keep the list order and unknown tags go last", () => {
  assert.deepEqual(orderTags(["会議が多い", "ほか", "集中できた"]), ["集中できた", "会議が多い", "ほか"]);
  assert.deepEqual(toggleTag(["ほか", "疲れた"], "集中できた"), ["集中できた", "疲れた", "ほか"]);
  assert.deepEqual(toggleTag(["集中できた", "ほか"], "ほか"), ["集中できた"]);
  assert.deepEqual(tagsPresent([day("2026-12-01", { tags: ["疲れた"] }), day("2026-12-02", { tags: ["集中できた", "疲れた"] })]), ["集中できた", "疲れた"]);
});

test("monthGrid starts on Sunday", () => {
  const g = monthGrid("2026-12"); // 2026-12-01 is a Tuesday
  assert.equal(g.length, 2 + 31);
  assert.deepEqual(g.slice(0, 3), [null, null, "2026-12-01"]);
  assert.equal(g[g.length - 1], "2026-12-31");
  assert.equal(monthGrid("2027-08")[0], "2027-08-01"); // a Sunday
});

test("shiftMonth crosses years", () => {
  assert.equal(shiftMonth("2026-12", 1), "2027-01");
  assert.equal(shiftMonth("2026-01", -1), "2025-12");
});

test("countsText leaves out zero parts", () => {
  assert.equal(countsText(day("d", { notes: ["a", "b"], consult: ["c"], concerns: ["d"] })), "作業メモ 2・相談 1・懸念 1");
  assert.equal(countsText(day("d", { concerns: ["d", "e"] })), "懸念 2");
  assert.equal(countsText(day("d")), "");
});

test("sleepWindowOf reads the window from midnight, bed may be negative", () => {
  const h = { date: "2026-12-21", readAt: "", device: "x", sleep: { inBed: 0, asleep: 400, core: 0, deep: 0, rem: 0, awake: 0, start: "2026-12-20T23:35:00", end: "2026-12-21T07:15:00" } };
  assert.deepEqual(sleepWindowOf(h), { bed: -25, wake: 435 });
  assert.equal(sleepWindowOf({ ...h, sleep: { ...h.sleep, start: undefined } }), null);
});

test("rowsAfterReload keeps typed rows and replaces them only when the items really changed", () => {
  assert.deepEqual(rowsAfterReload(["a ", "b"], ["a", "b"]), ["a ", "b"]); // typed text equals the reloaded items
  assert.deepEqual(rowsAfterReload(["a", ""], ["a"]), ["a", ""]); // a new empty row survives
  assert.deepEqual(rowsAfterReload(["", "a"], ["a"]), ["", "a"]);
  assert.deepEqual(rowsAfterReload(["a"], ["a", "c"]), ["a", "c"]); // another device changed them
  assert.deepEqual(rowsAfterReload(["a", ""], []), []);
});

test("textAfterReload keeps typed spaces and line breaks the server trimmed", () => {
  assert.equal(textAfterReload("a\n", "a"), "a\n"); // a trailing Enter survives the save
  assert.equal(textAfterReload("  a b ", "a b"), "  a b ");
  assert.equal(textAfterReload("\n", ""), "\n");
  assert.equal(textAfterReload("a\n", "a\nb"), "a\nb"); // another device changed it
  assert.equal(textAfterReload("a", ""), "");
});

test("sameItems: an added empty row is no change to save", () => {
  assert.equal(sameItems(tidyList([""]), []), true); // 「+ 追加」 on an empty list
  assert.equal(sameItems(tidyList(["a", ""]), ["a"]), true);
  assert.equal(sameItems(["a"], ["a", "b"]), false);
  assert.equal(sameItems(["b", "a"], ["a", "b"]), false);
});
