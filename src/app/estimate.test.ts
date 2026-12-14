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
  assert.equal(formatEstimate(1440), "24時間");
});
test("choices", () => assert.deepEqual(ESTIMATE_CHOICES, [15, 30, 60, 120, 240]));
