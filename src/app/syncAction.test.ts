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
