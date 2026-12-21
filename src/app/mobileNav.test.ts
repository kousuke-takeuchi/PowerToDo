import { test } from "node:test";
import assert from "node:assert/strict";
import { INITIAL_NAV, crossNavOf, projectOf, reduceNav, screenOf } from "./mobileNav.ts";

const go = (...actions: Parameters<typeof reduceNav>[1][]) => actions.reduce(reduceNav, INITIAL_NAV);

test("starts_on_the_inbox", () => {
  assert.deepEqual(screenOf(INITIAL_NAV), { kind: "inbox" });
  assert.equal(projectOf(INITIAL_NAV, "受信トレイ"), "受信トレイ");
});

test("push_and_back", () => {
  const s = go({ type: "tab", tab: "browse" }, { type: "push", screen: { kind: "labels" } }, { type: "push", screen: { kind: "label", name: "急ぎ" } });
  assert.deepEqual(screenOf(s), { kind: "label", name: "急ぎ" });
  assert.deepEqual(crossNavOf(s), { kind: "label", name: "急ぎ" });
  assert.deepEqual(screenOf(reduceNav(s, { type: "back" })), { kind: "labels" });
  assert.deepEqual(screenOf(go({ type: "tab", tab: "browse" }, { type: "back" })), { kind: "browse" });
});

test("tab_retap_pops_browse_to_root", () => {
  const s = go({ type: "push", screen: { kind: "project", name: "仕事" } }, { type: "tab", tab: "browse" });
  assert.deepEqual(screenOf(s), { kind: "browse" });
});

test("other_tabs_keep_the_browse_stack", () => {
  const s = go({ type: "push", screen: { kind: "project", name: "仕事" } }, { type: "tab", tab: "today" });
  assert.deepEqual(screenOf(s), { kind: "today" });
  assert.equal(projectOf(s, "受信トレイ"), "受信トレイ");
  const back = reduceNav(s, { type: "tab", tab: "browse" });
  assert.deepEqual(screenOf(back), { kind: "project", name: "仕事" });
  assert.equal(projectOf(back, "受信トレイ"), "仕事");
});

test("renamed_and_removed_follow_the_project", () => {
  const s = go({ type: "push", screen: { kind: "project", name: "仕事" } });
  assert.deepEqual(screenOf(reduceNav(s, { type: "renamed", from: "仕事", to: "業務" })), { kind: "project", name: "業務" });
  assert.deepEqual(screenOf(reduceNav(s, { type: "removed", project: "仕事" })), { kind: "browse" });
  assert.deepEqual(reduceNav(s, { type: "removed", project: "買い物" }), s);
});

test("cross_nav_of_each_tab", () => {
  assert.deepEqual(crossNavOf(go({ type: "tab", tab: "today" })), { kind: "today" });
  assert.deepEqual(crossNavOf(go({ type: "tab", tab: "upcoming" })), { kind: "upcoming" });
  assert.deepEqual(crossNavOf(go({ type: "push", screen: { kind: "search" } })), { kind: "inbox" });
  assert.deepEqual(crossNavOf(go({ type: "push", screen: { kind: "labels" } })), { kind: "labels" });
});

test("drawer_open_replaces_the_browse_stack", () => {
  // The drawer (spec 2026-11-22 §4) opens a screen fresh: back goes to 閲覧, not to what was open before.
  const s = go({ type: "push", screen: { kind: "labels" } }, { type: "tab", tab: "today" }, { type: "open", screen: { kind: "project", name: "仕事" } });
  assert.deepEqual(screenOf(s), { kind: "project", name: "仕事" });
  assert.deepEqual(screenOf(reduceNav(s, { type: "back" })), { kind: "browse" });
});

test("a renamed project renames its document screens", () => {
  const s = go({ type: "push", screen: { kind: "project", name: "仕事" } }, { type: "push", screen: { kind: "docs", project: "仕事", section: null } }, { type: "push", screen: { kind: "doc", project: "仕事", id: "1792929845000-3f2a00000000009c" } });
  const r = reduceNav(s, { type: "renamed", from: "仕事", to: "業務" });
  assert.deepEqual(r.browse.map((x) => ("project" in x ? x.project : "name" in x ? x.name : x.kind)), ["業務", "業務", "業務"]);
});

test("a removed project drops its document screens", () => {
  const s = go({ type: "push", screen: { kind: "project", name: "仕事" } }, { type: "push", screen: { kind: "docs", project: "仕事", section: "在庫アプリ" } });
  assert.deepEqual(reduceNav(s, { type: "removed", project: "仕事" }).browse, []);
});

test("document screens of another project stay when a project is removed", () => {
  const s = go({ type: "push", screen: { kind: "project", name: "私事" } }, { type: "push", screen: { kind: "docs", project: "私事", section: null } });
  assert.equal(reduceNav(s, { type: "removed", project: "仕事" }).browse.length, 2);
});

test("the documents screens keep their project as the current one", () => {
  const s = go({ type: "push", screen: { kind: "project", name: "仕事" } }, { type: "push", screen: { kind: "docs", project: "仕事", section: null } });
  assert.equal(projectOf(s, "受信トレイ"), "仕事");
});

test("the calendar screen belongs to its project: rename follows it, removal pops it, projectOf reads it", () => {
  const s = go({ type: "push", screen: { kind: "project", name: "仕事" } }, { type: "push", screen: { kind: "calendar", project: "仕事", section: "設計" } });
  assert.deepEqual(screenOf(s), { kind: "calendar", project: "仕事", section: "設計" });
  assert.equal(projectOf(s, "受信トレイ"), "仕事");
  assert.deepEqual(screenOf(reduceNav(s, { type: "renamed", from: "仕事", to: "業務" })), { kind: "calendar", project: "業務", section: "設計" });
  assert.deepEqual(reduceNav(s, { type: "removed", project: "仕事" }).browse, []);
});

test("the gantt screen belongs to its project: rename follows it, removal pops it, projectOf reads it", () => {
  const s = go({ type: "push", screen: { kind: "project", name: "仕事" } }, { type: "push", screen: { kind: "gantt", project: "仕事", section: "設計" } });
  assert.deepEqual(screenOf(s), { kind: "gantt", project: "仕事", section: "設計" });
  assert.equal(projectOf(s, "受信トレイ"), "仕事");
  assert.deepEqual(screenOf(reduceNav(s, { type: "renamed", from: "仕事", to: "業務" })), { kind: "gantt", project: "業務", section: "設計" });
  assert.deepEqual(reduceNav(s, { type: "removed", project: "仕事" }).browse, []);
});

test("the journal screen is pushed on the browse stack and popped by back", () => {
  let s = reduceNav(INITIAL_NAV, { type: "open", screen: { kind: "journal" } });
  assert.deepEqual(screenOf(s), { kind: "journal" });
  s = reduceNav(s, { type: "back" });
  assert.deepEqual(screenOf(s), { kind: "browse" });
});
