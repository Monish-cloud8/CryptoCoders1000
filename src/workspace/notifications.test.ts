import assert from "node:assert/strict";
import { test } from "node:test";
import {
  QUIET_MS,
  addNotice,
  appNotice,
  dismissNotice,
  emptyTiming,
  markAllRead,
  markAnnounced,
  noticeText,
  paneActivity,
  recordAutomatedPrompt,
  recordOutput,
  recordPrompt,
  expireNotices,
  shouldAnnounceWaiting,
  shouldChimeForNotice,
  shouldAnnounce,
  shouldNotifyTerminalTransition,
  unreadCount,
} from "./notifications.ts";
import type { FinishedNotice } from "./notifications.ts";

function notice(id: string, elsewhere = false): FinishedNotice {
  return {
    id,
    terminalId: `t-${id}`,
    paneName: "Claude Code",
    workspaceId: "w1",
    workspaceName: "checkout rewrite",
    elsewhere,
    at: 0,
  };
}

test("a pane is working while output is arriving and settled once it stops", () => {
  let timing = recordOutput(emptyTiming(), 1_000);
  assert.equal(paneActivity(timing, 1_000), "working");

  timing = recordOutput(timing, 4_000);
  assert.equal(paneActivity(timing, 5_000), "working");
  assert.equal(paneActivity(timing, 4_000 + QUIET_MS), "settled");

  assert.equal(paneActivity(emptyTiming(), 0), "idle");
});

test("going quiet after work the user asked for is announced exactly once", () => {
  let timing = recordPrompt(emptyTiming(), 0);
  timing = recordOutput(timing, 100);
  timing = recordOutput(timing, 3_000);

  assert.equal(shouldAnnounce(timing, 3_000 + QUIET_MS - 1), false);
  assert.equal(shouldAnnounce(timing, 3_000 + QUIET_MS), true);

  timing = markAnnounced(timing);
  assert.equal(shouldAnnounce(timing, 3_000 + QUIET_MS), false);
});

test("a CLI painting its banner at startup is never announced", () => {
  // The bug this gate exists for: six panes launching used to chime six
  // times. A banner is seconds of output followed by an empty composer, which
  // is indistinguishable from finished work — except that nobody asked.
  let timing = recordOutput(emptyTiming(), 0);
  timing = recordOutput(timing, 4_000);
  assert.equal(shouldAnnounce(timing, 4_000 + QUIET_MS), false);

  // Still silent an hour later, however much it redraws.
  timing = recordOutput(timing, 3_600_000);
  timing = recordOutput(timing, 3_604_000);
  assert.equal(shouldAnnounce(timing, 3_604_000 + QUIET_MS), false);

  // Nothing at all is likewise nothing to announce.
  assert.equal(shouldAnnounce(emptyTiming(), 100_000), false);
});

test("a backend-injected swarm mission arms once without arming ordinary startup", () => {
  const start = 1_000;
  assert.equal(recordAutomatedPrompt(emptyTiming(), null).awaiting, null);

  let timing = recordAutomatedPrompt(emptyTiming(), start);
  assert.equal(timing.awaiting, start);
  timing = recordOutput(timing, start + 100);
  timing = recordOutput(timing, start + 2_000);
  assert.equal(shouldAnnounce(timing, start + 2_000 + QUIET_MS), true);

  const rearmed = recordAutomatedPrompt(timing, start);
  assert.equal(rearmed.submittedAt, start, "the same mission armed twice");
});

test("a ProofSwarm startup banner cannot arm before Rust dispatched the mission", () => {
  let timing = recordOutput(emptyTiming(), 1_000);
  timing = recordOutput(timing, 3_000);
  timing = recordAutomatedPrompt(timing, null);
  assert.equal(shouldAnnounce(timing, 3_000 + QUIET_MS), false);

  timing = recordAutomatedPrompt(timing, 4_000);
  assert.equal(
    shouldAnnounce(timing, 4_000 + QUIET_MS),
    false,
    "output entirely before the confirmed dispatch answered the mission",
  );
});

test("a terminal that printed one line and sat there is not an agent finishing", () => {
  // Enter on an empty composer: the CLI echoes and redraws, but that burst is
  // too short to be work.
  let timing = recordPrompt(emptyTiming(), 0);
  timing = recordOutput(timing, 10);
  assert.equal(shouldAnnounce(timing, QUIET_MS + 1), false);
});

test("output that arrived before the prompt does not answer it", () => {
  // The banner settles, then the user submits. The old burst must not be read
  // as the reply to a prompt it predates.
  let timing = recordOutput(emptyTiming(), 0);
  timing = recordOutput(timing, 4_000);
  timing = recordPrompt(timing, 20_000);
  assert.equal(shouldAnnounce(timing, 20_000 + QUIET_MS), false);
});

test("a second prompt arms the pane again", () => {
  let timing = recordPrompt(emptyTiming(), 0);
  timing = recordOutput(timing, 100);
  timing = recordOutput(timing, 3_000);
  timing = markAnnounced(timing);

  // The same submission re-applied by a later sweep changes nothing.
  timing = recordPrompt(timing, 0);
  assert.equal(shouldAnnounce(timing, 3_000 + QUIET_MS), false);

  timing = recordPrompt(timing, 60_000);
  timing = recordOutput(timing, 60_100);
  assert.equal(timing.startedAt, 60_100);

  timing = recordOutput(timing, 63_000);
  assert.equal(shouldAnnounce(timing, 63_000 + QUIET_MS), true);
});

test("the toast says where, and says waiting rather than done", () => {
  assert.equal(noticeText(notice("a")), "Claude Code is waiting");
  assert.equal(
    noticeText(notice("a", true)),
    "Claude Code is waiting in checkout rewrite",
  );
  // Never claims success: a quiet terminal is not proof of anything.
  assert.ok(!noticeText(notice("a")).toLowerCase().includes("done"));
  assert.ok(!noticeText(notice("a")).toLowerCase().includes("finished"));
});

test("completion, failure, and attention notices say what changed", () => {
  assert.equal(
    noticeText({ ...notice("done"), kind: "completed" }),
    "Claude Code completed its run",
  );
  assert.equal(
    noticeText({ ...notice("failed", true), kind: "failed" }),
    "Claude Code needs recovery in checkout rewrite",
  );
  assert.equal(
    noticeText({ ...notice("attention"), kind: "attention" }),
    "Claude Code needs your attention",
  );
});

test("app errors keep their exact message in the bell and stay until dismissed", () => {
  const appError = appNotice("Stop this Agent's active turn before deleting it.");
  assert.equal(noticeText(appError), "Stop this Agent's active turn before deleting it.");
  assert.equal(appError.persistent, true);
  assert.deepEqual(expireNotices([appError], appError.at + 1), [appError]);
});

test("a stop the operator asked for, and a stalled swarm, each say what they are", () => {
  // Not a failure: the operator pressed Stop. Reporting it as "needs recovery"
  // told them something had gone wrong when nothing had.
  const stopped = noticeText({ ...notice("s"), kind: "stopped" });
  assert.equal(stopped, "Claude Code was stopped");
  for (const word of ["recovery", "failed", "error"]) {
    assert.ok(!stopped.toLowerCase().includes(word), stopped);
  }

  // Not about one pane: nothing in the swarm is being advanced at all.
  const stalled = noticeText({ ...notice("w", true), kind: "stalled" });
  assert.match(stalled, /not responding/);
  assert.match(stalled, /not being updated/);

  // Every kind says something different.
  const kinds = ["waiting", "completed", "ended", "stopped", "failed", "attention", "stalled"] as const;
  const texts = kinds.map((kind) => noticeText({ ...notice("x"), kind }));
  assert.equal(new Set(texts).size, kinds.length, texts.join(" | "));
});

test("a process that merely exited is never announced as a completed run", () => {
  // Exiting zero is an exit. Only FlagForge AI's own verification may say the
  // work succeeded, and a green "completed its run" over an agent that gave up
  // silently is the one claim a notification must never make.
  const ended = noticeText({ ...notice("gone"), kind: "ended" });
  assert.equal(ended, "Claude Code stopped running — check what it left");
  for (const word of ["completed", "done", "finished", "success"]) {
    assert.ok(!ended.toLowerCase().includes(word), `"${word}" claimed by: ${ended}`);
  }
  assert.notEqual(ended, noticeText({ ...notice("gone"), kind: "completed" }));
});

test("notices stack newest first, deduplicate, and keep a five-agent burst", () => {
  let notices = addNotice([], notice("a"));
  notices = addNotice(notices, notice("b"));
  notices = addNotice(notices, notice("c"));
  notices = addNotice(notices, notice("d"));
  notices = addNotice(notices, notice("e"));

  assert.deepEqual(
    notices.map((entry) => entry.id),
    ["e", "d", "c", "b", "a"],
  );

  // The same pane reporting again moves to the top rather than appearing twice.
  notices = addNotice(notices, notice("b"));
  assert.deepEqual(
    notices.map((entry) => entry.id),
    ["b", "e", "d", "c", "a"],
  );

  // Runtime and swarm status can observe the same transition independently.
  // One terminal/kind is still one visible event even when their ids differ.
  notices = addNotice(notices, {
    ...notice("swarm-b"),
    terminalId: "t-b",
    kind: "completed",
  });
  notices = addNotice(notices, {
    ...notice("runtime-b"),
    terminalId: "t-b",
    kind: "completed",
  });
  assert.equal(
    notices.filter(
      (entry) => entry.terminalId === "t-b" && entry.kind === "completed",
    ).length,
    1,
  );

  assert.deepEqual(
    dismissNotice(notices, "d").map((entry) => entry.id),
    ["runtime-b", "b", "e", "c", "a"],
  );
});

test("a freshly adopted final session notifies, but historical state does not replay", () => {
  const mountedAt = 10_000;
  assert.equal(
    shouldNotifyTerminalTransition(undefined, "failed", 10_100, mountedAt),
    true,
  );
  assert.equal(
    shouldNotifyTerminalTransition(undefined, "completed", 1_000, mountedAt),
    false,
  );
  assert.equal(
    shouldNotifyTerminalTransition("running", "completed", 10_100, mountedAt),
    true,
  );
  assert.equal(
    shouldNotifyTerminalTransition("completed", "completed", 10_100, mountedAt),
    false,
  );
});

test("runtime and dashboard copies of one notice chime only once", () => {
  assert.equal(shouldChimeForNotice(undefined, 1_000), true);
  assert.equal(shouldChimeForNotice(1_000, 2_500), false);
  assert.equal(shouldChimeForNotice(1_000, 1_000 + QUIET_MS), true);
});

test("a pane the dashboard already explained is not announced again as waiting", () => {
  const blocked: FinishedNotice = { ...notice("swarm:a"), kind: "attention" };
  assert.equal(shouldAnnounceWaiting([blocked], blocked.terminalId), false);
  // Another pane in the same swarm is unaffected.
  assert.equal(shouldAnnounceWaiting([blocked], "t-other"), true);
  // A previous waiting notice does not suppress the next one; only a
  // specific reading of the halt does.
  assert.equal(shouldAnnounceWaiting([notice("x")], "t-x"), true);
  assert.equal(shouldAnnounceWaiting([], "t-x"), true);
});

test("expiry leaves the list alone when nothing has expired", () => {
  const notices = [{ ...notice("a"), at: 5_000 }, { ...notice("b"), at: 9_000 }];
  // Same reference, so the effect watching this list does not re-arm itself.
  assert.equal(expireNotices(notices, 1_000), notices);
  assert.deepEqual(
    expireNotices(notices, 6_000).map((entry) => entry.id),
    ["b"],
  );
  assert.deepEqual(expireNotices(notices, 20_000), []);
});

test("notices are born unread, and reading them clears the count", () => {
  let notices = addNotice([], notice("a"));
  notices = addNotice(notices, notice("b"));
  assert.equal(unreadCount(notices), 2);

  // A notice the operator has already seen does not count.
  notices = addNotice(notices, { ...notice("c"), read: true });
  assert.equal(unreadCount(notices), 2);

  const read = markAllRead(notices);
  assert.equal(unreadCount(read), 0);
  assert.ok(read.every((entry) => entry.read === true));

  // Nothing unread means the same array back, so a list watcher does not
  // re-render for no change.
  assert.equal(markAllRead(read), read);
  assert.equal(unreadCount([]), 0);
});
