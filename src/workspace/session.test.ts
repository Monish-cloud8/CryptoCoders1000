import assert from "node:assert/strict";
import { test } from "node:test";
import { detectionFixture } from "./detectionFixture.ts";
import type { RuntimeDetection, RuntimeSessionRecord } from "../types";
import { deriveProof } from "./proof.ts";
import {
  adoptionSupersedes,
  inputMessages,
  MAX_INPUT_CHARS,
  SESSION_LIMITATIONS,
  workingDirectoryName,
  elapsedLabel,
  currentPaneSession,
  isSessionLive,
  outcomeSummary,
  ownsEvent,
  patchOwnedSession,
  selectableRuntimes,
  sessionPhase,
  shellEscapePath,
  startAvailability,
  unseenRuntimeOutput,
} from "./session.ts";

const runtime = detectionFixture;

function session(
  overrides: Partial<RuntimeSessionRecord> = {},
): RuntimeSessionRecord {
  return {
    id: "ses_1",
    projectId: "prj_1",
    taskId: null,
    agentRole: "builder",
    runtimeId: "claude-code",
    runtimeName: "Claude Code",
    runtimeVersion: "2.1.220",
    executablePath: "/usr/local/bin/claude",
    workingDirectory: "/projects/alpha",
    status: "running",
    startedAt: 1_000,
    completedAt: null,
    exitCode: null,
    terminationReason: null,
    terminalColumns: 80,
    terminalRows: 24,
    parentSessionId: null,
    agentRunId: "run_1",
    ...overrides,
  };
}

test("starting is refused until a runtime is actually ready", () => {
  const notReady = startAvailability({
    projectAccessible: true,
    runtimes: [runtime({ readiness: "authenticationRequired" })],
    session: null,
  });

  assert.equal(notReady.enabled, false);
  assert.match(notReady.reason ?? "", /No coding-agent CLI is ready/);
});

test("starting is refused before detection has finished", () => {
  const pending = startAvailability({
    projectAccessible: true,
    runtimes: null,
    session: null,
  });

  assert.equal(pending.enabled, false);
  assert.match(pending.reason ?? "", /Still checking/);
});

test("starting is refused when the project folder is unreachable", () => {
  const unreachable = startAvailability({
    projectAccessible: false,
    runtimes: [runtime()],
    session: null,
  });

  assert.equal(unreachable.enabled, false);
  assert.match(unreachable.reason ?? "", /cannot be reached/);
});

test("only one session may run at a time", () => {
  for (const status of [
    "starting",
    "running",
    "stopping",
    "preparing",
  ] as const) {
    const busy = startAvailability({
      projectAccessible: true,
      runtimes: [runtime()],
      session: session({ status }),
    });

    assert.equal(busy.enabled, false, status);
    assert.match(busy.reason ?? "", /already running/);
  }
});

test("the application limit disables the Builder before Rust refuses it", () => {
  const availability = startAvailability({
    projectAccessible: true,
    runtimes: [runtime()],
    session: null,
    applicationLiveCount: 16,
    applicationMaximum: 16,
  });

  assert.equal(availability.enabled, false);
  assert.match(availability.reason ?? "", /16 sessions/);
});

test("a finished session frees the slot again", () => {
  for (const status of ["stopped", "completed", "failed"] as const) {
    const free = startAvailability({
      projectAccessible: true,
      runtimes: [runtime()],
      session: session({ status }),
    });

    assert.equal(free.enabled, true, status);
    assert.equal(free.reason, null);
  }
});

test("only ready runtimes can be selected", () => {
  const options = selectableRuntimes([
    runtime(),
    runtime({ runtimeId: "codex-cli", readiness: "authenticationRequired" }),
    runtime({ runtimeId: "other", readiness: "installationRequired" }),
    runtime({ runtimeId: "third", readiness: "checkFailed" }),
  ]);

  assert.deepEqual(
    options.map((option) => option.runtimeId),
    ["claude-code"],
  );
  assert.deepEqual(selectableRuntimes(null), []);
});

test("the pane moves between inactive, starting, running and finished", () => {
  assert.equal(sessionPhase(null), "inactive");
  assert.equal(sessionPhase(session({ status: "starting" })), "starting");
  assert.equal(sessionPhase(session({ status: "running" })), "running");
  assert.equal(sessionPhase(session({ status: "stopping" })), "running");
  assert.equal(sessionPhase(session({ status: "stopped" })), "finished");
  assert.equal(sessionPhase(session({ status: "completed" })), "finished");
  assert.equal(sessionPhase(session({ status: "failed" })), "finished");
});

test("a live session is only one that has not finished", () => {
  assert.equal(isSessionLive("running"), true);
  assert.equal(isSessionLive("stopping"), true);
  assert.equal(isSessionLive("stopped"), false);
  assert.equal(isSessionLive("completed"), false);
  assert.equal(isSessionLive("failed"), false);
});

test("events from another session are ignored", () => {
  assert.equal(ownsEvent("ses_1", { sessionId: "ses_1" }), true);
  assert.equal(ownsEvent("ses_1", { sessionId: "ses_2" }), false);
  // A stale event arriving after the pane cleared its session.
  assert.equal(ownsEvent(null, { sessionId: "ses_1" }), false);
});

test("a process exiting is never described as success", () => {
  const exited = outcomeSummary(
    session({ status: "completed", exitCode: 0, completedAt: 5_000 }),
  );
  const stopped = outcomeSummary(
    session({ status: "stopped", exitCode: 0, completedAt: 5_000 }),
  );

  // Each outcome carries its own denial rather than leaving success implied.
  assert.match(exited, /not proof the work is done/);
  assert.match(stopped, /Nothing has been verified/);
  for (const summary of [exited, stopped]) {
    assert.doesNotMatch(summary, /succeeded|successful|ready to ship/i);
    // "verified" may only ever appear inside a negation.
    assert.doesNotMatch(summary, /(?<!Nothing has been )verified/i);
  }
});

test("a finished session creates no proof", () => {
  // The proof view reads planning records only; a terminal session is not one.
  const summary = deriveProof({
    result: null,
    plannerRun: null,
    plannerEventCount: 0,
  });

  assert.equal(summary.readyToShip, false);
  assert.equal(summary.verified, false);
  for (const id of ["build", "test", "review"]) {
    assert.equal(
      summary.sections.find((entry) => entry.id === id)?.status,
      "notAvailable",
      id,
    );
  }
});

test("elapsed time stops when the session does", () => {
  assert.equal(elapsedLabel(session({ startedAt: 0 }), 45_000), "45s");
  assert.equal(elapsedLabel(session({ startedAt: 0 }), 125_000), "2m 5s");
  // A finished session reports its own span, not a growing one.
  assert.equal(
    elapsedLabel(session({ startedAt: 0, completedAt: 10_000 }), 999_000),
    "10s",
  );
  assert.equal(elapsedLabel(session({ startedAt: null }), 1), null);
});

test("the running view names the folder, never the whole path", () => {
  assert.equal(
    workingDirectoryName(session({ workingDirectory: "/projects/alpha" })),
    "alpha",
  );
  assert.equal(
    workingDirectoryName(session({ workingDirectory: "/projects/alpha/" })),
    "alpha",
  );
  // A root or oddly shaped path still yields something printable.
  assert.equal(workingDirectoryName(session({ workingDirectory: "/" })), "/");
  assert.equal(
    workingDirectoryName(session({ workingDirectory: "alpha" })),
    "alpha",
  );
});

test("the milestone's limits are stated, not implied", () => {
  const text = SESSION_LIMITATIONS.join(" ");

  assert.match(text, /One terminal session at a time/);
  assert.match(text, /not resumed/i);
  assert.match(text, /never saved/i);
  assert.match(text, /No proof is created/i);
});

/* --- routing between several live sessions --- */

test("an event only reaches the pane that still owns that session", () => {
  const alpha = session({ id: "ses_a", terminalConfigurationId: "trm_1" });
  const beta = session({ id: "ses_b", terminalConfigurationId: "trm_2" });
  const byTerminal = { trm_1: alpha, trm_2: beta };
  const owners = new Map([
    ["ses_a", "trm_1"],
    ["ses_b", "trm_2"],
  ]);
  const stop = (record: RuntimeSessionRecord): RuntimeSessionRecord => ({
    ...record,
    status: "stopped",
  });

  // Stopping one pane's session leaves the other pane exactly as it was.
  const afterA = patchOwnedSession(byTerminal, owners, "ses_a", stop);
  assert.equal(afterA.trm_1.status, "stopped");
  assert.equal(afterA.trm_2.status, "running", "an event crossed to another pane");

  // A session no pane holds changes nothing at all.
  assert.equal(patchOwnedSession(byTerminal, owners, "ses_ghost", stop), byTerminal);
});

test("a restarted pane rejects events from the session it replaced", () => {
  const restarted = session({ id: "ses_new", terminalConfigurationId: "trm_1" });
  const byTerminal = { trm_1: restarted };
  // The old session still points at this pane: its events must not land.
  const owners = new Map([
    ["ses_old", "trm_1"],
    ["ses_new", "trm_1"],
  ]);

  const unchanged = patchOwnedSession(byTerminal, owners, "ses_old", (record) => ({
    ...record,
    status: "failed",
  }));
  assert.equal(unchanged, byTerminal, "a replaced session overwrote the new one");
  assert.equal(unchanged.trm_1.id, "ses_new");
  assert.equal(unchanged.trm_1.status, "running");

  // The current session still updates normally.
  const applied = patchOwnedSession(byTerminal, owners, "ses_new", (record) => ({
    ...record,
    status: "stopped",
  }));
  assert.equal(applied.trm_1.status, "stopped");
});

test("a fresh dashboard session wins over a stale pane-keyed record", () => {
  const stale = session({ id: "ses_old", status: "completed" });
  const restarted = session({ id: "ses_new", status: "running" });

  assert.equal(currentPaneSession("ses_new", stale, [restarted])?.id, "ses_new");
  assert.equal(currentPaneSession("ses_new", stale, []), null);
  assert.equal(currentPaneSession("ses_old", stale, [])?.id, "ses_old");
});

test("replay reconciliation orders queued output and drops snapshot duplicates", () => {
  const event = (sequence: number, data: string) => ({
    sessionId: "ses_1",
    workspaceConfigurationId: "wsc_1",
    terminalConfigurationId: "trm_1",
    sequence,
    data,
  });
  const unseen = unseenRuntimeOutput(
    [event(4, "e"), event(2, "c"), event(3, "d"), event(3, "duplicate")],
    3,
  );

  assert.deepEqual(unseen.map((entry) => entry.data), ["d", "e"]);
});

/* --- a session started somewhere else in the app --- */

test("a pane ignores an event for a session that is not its own", () => {
  // Unchanged: a late event from a replaced session must still be dropped.
  const owners = new Map([["ses_old", "trm_0"]]);
  const byTerminal = { trm_0: session({ id: "ses_new" }) };
  assert.equal(
    patchOwnedSession(byTerminal, owners, "ses_old", (record) => ({
      ...record,
      status: "stopped",
    })),
    byTerminal,
  );
});

test("an unknown session id patches nothing, so it must be adopted instead", () => {
  // This is the bug the Terminals tab had: the Manager starts worker sessions
  // through its own command, so `owners` never held their ids, every status
  // event was dropped, and the pane showed "Start session" while a real CLI
  // ran inside it. Patching cannot fix that — the pane has to take the session
  // on, which is why `useRuntimeSessions` asks Rust for it.
  const byTerminal = { trm_0: session({ id: "ses_mine" }) };
  assert.equal(
    patchOwnedSession(byTerminal, new Map(), "ses_from_manager", (record) => record),
    byTerminal,
  );
});

test("a slow adoption reply can never resurrect a session that has ended", () => {
  const record = (
    id: string,
    status: RuntimeSessionRecord["status"],
    completedAt: number | null = null,
  ) => ({ id, status, completedAt }) as RuntimeSessionRecord;

  const ended = record("ses_1", "completed", 2_000);
  const running = record("ses_1", "running");

  // Adoption asks Rust about a session it saw an event for, and several of
  // those replies can be in flight at once with no ordering between them. A
  // late "running" landing after the record had ended left the pane showing a
  // process that was gone: unrestartable, and its completion never announced.
  assert.equal(adoptionSupersedes(ended, running), false);
  assert.equal(adoptionSupersedes(running, ended), true);

  // A different session is always newer than whatever the pane held.
  assert.equal(adoptionSupersedes(ended, record("ses_2", "running")), true);
  // And nothing is always replaced.
  assert.equal(adoptionSupersedes(undefined, running), true);
  // Between two terminal records the later completion wins.
  assert.equal(adoptionSupersedes(ended, record("ses_1", "failed", 3_000)), true);
  assert.equal(adoptionSupersedes(ended, record("ses_1", "failed", 1_000)), false);
});

test("typing is one message and a pasted prompt is split without losing a byte", () => {
  // The common case, and the one that must not grow a code path: a keystroke,
  // a control sequence and an ordinary line each go as they arrived.
  for (const typed of ["a", "\r", "[A", "a normal line of typing\n"]) {
    assert.deepEqual(inputMessages(typed), [typed]);
  }

  // 1,500 lines on the clipboard — the case that used to vanish in silence.
  const paste = Array.from(
    { length: 1_500 },
    (_unused, line) => `line ${line} of a pasted prompt\n`,
  ).join("");
  const pieces = inputMessages(paste);
  assert.ok(pieces.length > 1, "a prompt that long is more than one message");
  assert.ok(pieces.every((piece) => piece.length <= MAX_INPUT_CHARS));
  // Order and content together: the terminal rebuilds the paste by joining
  // the writes, so anything but an exact concatenation is a corrupted prompt.
  assert.equal(pieces.join(""), paste);
});

test("a paste is never cut between the halves of one character", () => {
  // Every emoji is two units of a JavaScript string, so a split at the limit
  // lands mid-character — the half sent alone is not text anyone copied.
  const paste = "\u{1f642}".repeat(MAX_INPUT_CHARS);
  const pieces = inputMessages(paste);

  assert.equal(pieces.join(""), paste);
  for (const piece of pieces) {
    assert.ok(piece.length <= MAX_INPUT_CHARS);
    assert.equal(
      piece,
      // A lone surrogate does not survive a round trip through UTF-8; a piece
      // that changes here is a piece that would reach the agent as garbage.
      Buffer.from(piece, "utf8").toString("utf8"),
    );
  }
});

test("a dropped path is escaped for the terminal command line", () => {
  assert.equal(
    shellEscapePath("/Users/me/Desktop/Screen Shot 1 (final).png"),
    "/Users/me/Desktop/Screen\\ Shot\\ 1\\ \\(final\\).png",
  );
  assert.equal(
    shellEscapePath("/tmp/$draft's [preview].png"),
    "/tmp/\\$draft\\'s\\ \\[preview\\].png",
  );
});
