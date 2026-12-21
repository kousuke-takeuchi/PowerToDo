import { test } from "node:test";
import assert from "node:assert/strict";
import { applyPatch, emptyDay, firstLine, isWritten, itemsAcross, moveItem, PatchQueue, ratings, stepDate, tidyList, writtenDays } from "./journal.ts";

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
