import assert from "node:assert/strict";
import { test } from "node:test";
import {
  checkpointTitle,
  diffHeadline,
  formatDuration,
  patchRows,
  relativeAge,
  runDurations,
} from "./evidence.ts";

const PATCH = [
  "diff --git a/src/app.ts b/src/app.ts",
  "index 111..222 100644",
  "--- a/src/app.ts",
  "+++ b/src/app.ts",
  "@@ -3,3 +3,4 @@ context header",
  " unchanged",
  "-old line",
  "+new line",
  "+another",
  " tail",
  "@@ -40,2 +41,2 @@",
  " deep",
  "-x",
  "+y",
  "\\ No newline at end of file",
  "",
].join("\n");

test("rows carry line numbers, gaps mark the collapsed regions", () => {
  const rows = patchRows(PATCH);
  // Two lines before the first hunk, then the distance to the second.
  assert.deepEqual(rows[0], { kind: "gap", lines: 2 });
  const gaps = rows.filter((row) => row.kind === "gap");
  assert.equal(gaps.length, 2);
  assert.deepEqual(gaps[1], { kind: "gap", lines: 34 });

  const del = rows.find((row) => row.kind === "del");
  assert.deepEqual(del, { kind: "del", oldLine: 4, newLine: null, text: "old line" });
  const adds = rows.filter((row) => row.kind === "add");
  assert.equal(adds.length, 3);
  assert.deepEqual(adds[0], { kind: "add", oldLine: null, newLine: 4, text: "new line" });
  // Context after the two additions resumes both counters.
  const tail = rows.find((row) => row.kind === "context" && row.text === "tail");
  assert.deepEqual(tail, { kind: "context", oldLine: 5, newLine: 6, text: "tail" });
  assert.ok(rows.some((row) => row.kind === "note"));
});

test("an empty patch renders nothing", () => {
  assert.deepEqual(patchRows(""), []);
});

test("the headline counts read the same everywhere", () => {
  assert.equal(diffHeadline(1, 3, 0), "1 file · +3 −0");
  assert.equal(diffHeadline(4, 120, 41), "4 files · +120 −41");
});

test("ages, durations and titles read plainly", () => {
  const now = 1_000_000_000 * 1000;
  assert.equal(relativeAge(now, 1_000_000_000 - 2), "just now");
  assert.equal(relativeAge(now, 1_000_000_000 - 42), "42s ago");
  assert.equal(relativeAge(now, 1_000_000_000 - 300), "5m ago");
  assert.equal(formatDuration(12), "12s");
  assert.equal(formatDuration(252), "4m 12s");
  assert.equal(formatDuration(7500), "2h 05m");
  // Newest first: the newest runs until now, older ones until their successor.
  const durations = runDurations(
    [{ at: 1_000_000_000 - 60 }, { at: 1_000_000_000 - 300 }],
    now,
  );
  assert.deepEqual(durations, [60, 240]);
  assert.equal(checkpointTitle("Checkpoint — fix the bug"), "fix the bug");
  assert.equal(checkpointTitle("agent: wire up b"), "agent: wire up b");
});
