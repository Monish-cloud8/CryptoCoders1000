import test from "node:test";
import assert from "node:assert/strict";
import type { TerminalActivitySnapshot } from "../types.ts";
import {
  activityAgeLabel,
  activityDoingLabel,
  activityForSession,
  activityBelongsToSession,
  currentActivityFile,
  isActiveFile,
  latestActivityFile,
} from "./terminalActivity.ts";

const snapshot = (sessionId: string): TerminalActivitySnapshot => ({
  terminalId: sessionId,
  sessionId,
  projectId: "project-1",
  workspaceConfigurationId: "workspace-1",
  agentId: "codex-cli",
  workspacePath: "/workspace",
  currentTask: null,
  currentCommand: null,
  currentCommandStatus: null,
  activeFile: "src/one.ts",
  files: [
    {
      path: "src/one.ts",
      previousPath: null,
      operation: "edit",
      timestamp: 10_000,
    },
  ],
  git: null,
  status: "working",
  attribution: "reliable",
  attributionNotice: null,
  updatedAt: 10_000,
  revision: 2,
});

test("activity timing stays compact and never reports a future file as active", () => {
  assert.equal(activityAgeLabel(10_000, 10_000), "now");
  assert.equal(activityAgeLabel(6_000, 10_000), "4s ago");
  assert.equal(activityAgeLabel(10_000, 20_000), "10s ago");
  assert.equal(isActiveFile(snapshot("session-1").files[0], 14_999), true);
  assert.equal(isActiveFile(snapshot("session-1").files[0], 15_001), false);
  assert.equal(isActiveFile(snapshot("session-1").files[0], 9_999), false);
});

test("activity snapshots belong to exactly one session", () => {
  const first = snapshot("session-1");
  assert.equal(activityBelongsToSession(first, "session-1"), true);
  assert.equal(activityBelongsToSession(first, "session-2"), false);
  assert.equal(latestActivityFile(first)?.path, "src/one.ts");
  assert.equal(latestActivityFile(null), null);
});

test("switching or clearing a session hides the previous snapshot before effects run", () => {
  const previous = snapshot("old-session");
  assert.equal(activityForSession(previous, "new-session"), null);
  assert.equal(activityForSession(previous, null), null);
  assert.equal(activityForSession(null, "new-session"), null);
  assert.equal(activityForSession(previous, "old-session"), previous);
});

test("the current file prefers a live edit, then the session's active path", () => {
  const current = snapshot("session-1");
  assert.equal(currentActivityFile(current, 14_000)?.path, "src/one.ts");
  const older = snapshot("session-1");
  older.files[0].timestamp = 1_000;
  older.activeFile = "src/one.ts";
  assert.equal(currentActivityFile(older, 20_000)?.path, "src/one.ts");
  assert.equal(currentActivityFile(null, 20_000), null);
});

test("currently doing prefers the live command over a generic header summary", () => {
  const live = snapshot("session-1");
  live.currentTask = "Running cargo test";
  live.currentCommand = "cargo test";
  live.currentCommandStatus = "running";
  assert.equal(
    activityDoingLabel(live, true, "Working…", "Working on the current task"),
    "Running cargo test",
  );

  const commandOnly = snapshot("session-1");
  commandOnly.currentCommand = "uv run pytest";
  commandOnly.currentCommandStatus = "running";
  assert.equal(
    activityDoingLabel(commandOnly, true, "Waiting for activity…", "Working on the current task"),
    "Running uv run pytest",
  );

  assert.equal(
    activityDoingLabel(snapshot("session-1"), false, "Working…", "No active task"),
    "No active task",
  );
});
