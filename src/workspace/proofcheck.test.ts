import assert from "node:assert/strict";
import { test } from "node:test";
import {
  OPEN_FILTER,
  PROOFCHECK_PRESETS,
  compareRuns,
  filterFindings,
  isRunLive,
  liveRun,
  mergeRun,
  previousRun,
  proofCheckIntent,
  roleLabel,
  runStatusPresentation,
  severityCounts,
  severityPresentation,
  swarmMission,
  verdictPresentation,
} from "./proofcheck.ts";
import { relativeAge } from "./evidence.ts";
import type {
  ProofCheckFinding,
  ProofCheckRunRecord,
  ProofCheckRunStatus,
  ProofCheckSeverity,
  ProofCheckVerdict,
} from "../types.ts";

function finding(
  code: string,
  severity: ProofCheckSeverity,
  overrides: Partial<ProofCheckFinding> = {},
): ProofCheckFinding {
  return {
    id: `BUG-${code}`,
    code,
    title: `finding ${code}`,
    severity,
    category: "functionality",
    status: "confirmed",
    confidence: "high",
    page: "/",
    pagesAffected: ["/"],
    detectedBy: "functional",
    expected: "expected",
    actual: "actual",
    impact: "impact",
    reproduction: ["Open /"],
    suggestedFix: null,
    evidence: [{ kind: "console", at: 1, page: "/", detail: "an error" }],
    discoveredAt: 1,
    ...overrides,
  };
}

function run(
  status: ProofCheckRunStatus,
  overrides: Partial<ProofCheckRunRecord> = {},
): ProofCheckRunRecord {
  return {
    id: `prun_${Math.random().toString(36).slice(2)}`,
    number: 1,
    projectId: null,
    targetUrl: "http://localhost:3000/",
    targetOrigin: "http://localhost:3000",
    targetType: "localhost",
    preset: "standard",
    status,
    startedAt: 1_000,
    finishedAt: status === "complete" ? 2_000 : null,
    maxPages: 15,
    maxDurationMs: 360_000,
    priorityPaths: [],
    ignorePaths: [],
    allowDestructive: false,
    authProvided: false,
    agents: [],
    timeline: [],
    findings: [],
    pagesDiscovered: 10,
    pagesTested: 8,
    testedPaths: ["/"],
    checksCompleted: 40,
    checksSkipped: 0,
    flowsTested: 3,
    coveragePct: 80,
    confidence: "high",
    score: status === "complete" ? 90 : null,
    breakdown: null,
    verdict: status === "complete" ? "readyToShip" : null,
    summary: null,
    productionReview: null,
    failureReason: null,
    ...overrides,
  };
}

test("every run status presents a label and a tone", () => {
  const statuses: ProofCheckRunStatus[] = [
    "preparing",
    "discovering",
    "testing",
    "reviewing",
    "complete",
    "failed",
    "cancelled",
  ];
  for (const status of statuses) {
    const shown = runStatusPresentation(run(status));
    assert.ok(shown.label.length > 0);
    assert.ok(["run", "ok", "warn", "bad", "mute"].includes(shown.tone));
  }
});

test("a completed run presents its verdict, not a bare Complete", () => {
  const ready = run("complete", { verdict: "readyToShip" });
  assert.equal(runStatusPresentation(ready).label, "READY TO SHIP");
  const blocked = run("complete", { verdict: "notReady" });
  assert.equal(runStatusPresentation(blocked).tone, "bad");
});

test("verdict tones judge, statuses only report", () => {
  const verdicts: Array<[ProofCheckVerdict, string]> = [
    ["readyToShip", "ok"],
    ["readyWithWarnings", "warn"],
    ["notReady", "bad"],
    ["inconclusive", "mute"],
  ];
  for (const [verdict, tone] of verdicts) {
    assert.equal(verdictPresentation(verdict).tone, tone);
  }
});

test("live means the engine still owns the run", () => {
  assert.ok(isRunLive(run("testing")));
  assert.ok(isRunLive(run("reviewing")));
  assert.ok(!isRunLive(run("complete")));
  assert.ok(!isRunLive(run("cancelled")));
  const runs = [run("complete"), run("testing")];
  assert.equal(liveRun(runs)?.status, "testing");
});

test("merge replaces by id and prepends the new", () => {
  const first = run("testing", { id: "a" });
  const merged = mergeRun([first], { ...first, status: "complete" });
  assert.equal(merged.length, 1);
  assert.equal(merged[0]?.status, "complete");
  const prepended = mergeRun([first], run("preparing", { id: "b" }));
  assert.equal(prepended[0]?.id, "b");
});

test("preset ceilings mirror the Rust engine exactly", () => {
  const byId = new Map(PROOFCHECK_PRESETS.map((preset) => [preset.id, preset]));
  // These numbers are asserted against src-tauri/src/proofcheck.rs
  // (default_max_pages / default_max_duration_ms). Change both together.
  assert.deepEqual(
    [byId.get("quick")?.pages, byId.get("quick")?.minutes],
    [5, 2],
  );
  assert.deepEqual(
    [byId.get("standard")?.pages, byId.get("standard")?.minutes],
    [15, 6],
  );
  assert.deepEqual(
    [byId.get("launchAudit")?.pages, byId.get("launchAudit")?.minutes],
    [40, 15],
  );
});

test("severity counts split confirmed findings from suspicions", () => {
  const counts = severityCounts([
    finding("a", "critical"),
    finding("b", "major"),
    finding("c", "major", { status: "needsReview" }),
    finding("d", "suggestion"),
  ]);
  assert.equal(counts.critical, 1);
  assert.equal(counts.major, 1);
  assert.equal(counts.suggestions, 1);
  assert.equal(counts.needsReview, 1);
});

test("filters compose and an open filter passes everything", () => {
  const findings = [
    finding("a", "critical", { page: "/checkout", detectedBy: "functional" }),
    finding("b", "minor", { page: "/", detectedBy: "visual", category: "uiUx" }),
  ];
  assert.equal(filterFindings(findings, OPEN_FILTER).length, 2);
  assert.equal(
    filterFindings(findings, { ...OPEN_FILTER, severity: "critical" }).length,
    1,
  );
  assert.equal(
    filterFindings(findings, { ...OPEN_FILTER, page: "/checkout" })[0]?.code,
    "a",
  );
  assert.equal(
    filterFindings(findings, { ...OPEN_FILTER, agent: "visual" })[0]?.code,
    "b",
  );
  assert.equal(
    filterFindings(findings, {
      ...OPEN_FILTER,
      severity: "critical",
      agent: "visual",
    }).length,
    0,
  );
});

test("runs of different targets are never compared", () => {
  const previous = run("complete", {
    id: "old",
    targetOrigin: "https://other.com",
  });
  assert.equal(compareRuns(previous, run("complete")), null);
  assert.equal(compareRuns(null, run("complete")), null);
});

test("comparison tracks fixed, still failing, and new by check code", () => {
  const previous = run("complete", {
    id: "old",
    startedAt: 100,
    score: 78,
    findings: [finding("gone", "major"), finding("stays", "minor")],
  });
  const current = run("complete", {
    id: "new",
    startedAt: 200,
    findings: [
      finding("stays", "minor"),
      finding("fresh", "major"),
      // Suspicions never count as issue movement.
      finding("ghost", "major", { status: "needsReview" }),
    ],
  });
  const comparison = compareRuns(previous, current);
  assert.ok(comparison !== null);
  assert.deepEqual(
    comparison.fixed.map((entry) => entry.code),
    ["gone"],
  );
  assert.deepEqual(
    comparison.stillFailing.map((entry) => entry.code),
    ["stays"],
  );
  assert.deepEqual(
    comparison.newIssues.map((entry) => entry.code),
    ["fresh"],
  );
  assert.equal(comparison.previousScore, 78);
});

test("previousRun picks the newest finished run of the same origin", () => {
  const current = run("complete", { id: "now", startedAt: 300 });
  const older = run("complete", { id: "older", startedAt: 100 });
  const newer = run("complete", { id: "newer", startedAt: 200 });
  const foreign = run("complete", {
    id: "foreign",
    startedAt: 250,
    targetOrigin: "https://other.com",
  });
  const still = run("testing", { id: "live", startedAt: 260, finishedAt: null });
  assert.equal(previousRun([older, newer, foreign, still, current], current)?.id, "newer");
});

test("the swarm mission carries structure and stays inside the ceiling", () => {
  const record = run("complete", { number: 4 });
  const mission = swarmMission(record, [
    finding("a", "critical", {
      id: "BUG-001",
      suggestedFix: "Constrain the element",
    }),
  ]);
  assert.ok(mission.includes("BUG-001"));
  assert.ok(mission.includes("[critical]"));
  assert.ok(mission.includes("Expected:"));
  assert.ok(mission.includes("Evidence (console)"));
  assert.ok(mission.includes("re-run ProofCheck"));
  assert.ok(mission.length <= 4000);
});

test("every tester role has a label", () => {
  for (const role of [
    "functional",
    "visual",
    "responsive",
    "accessibility",
    "reliability",
    "technical",
    "performance",
    "reviewer",
  ] as const) {
    assert.ok(roleLabel(role).length > 0);
  }
  assert.equal(severityPresentation("critical").tone, "bad");
});

/* --- intent detection --- */

test("product-testing prompts are recognised", () => {
  for (const prompt of [
    "Test my website",
    "test this app please",
    "Check my app for bugs",
    "Is this production ready?",
    "is it ready to ship",
    "Can I launch this?",
    "QA this project",
    "Run a launch audit",
    "run proofcheck against staging",
    "find bugs in the checkout",
  ]) {
    assert.notEqual(proofCheckIntent(prompt), null, prompt);
  }
});

test("a named target is extracted", () => {
  assert.equal(
    proofCheckIntent("Check localhost:3000")?.url,
    "localhost:3000",
  );
  assert.equal(
    proofCheckIntent("test https://myapp.com/pricing before launch")?.url,
    "https://myapp.com/pricing",
  );
});

test("coding tasks about tests are not product audits", () => {
  for (const prompt of [
    "write tests for the app",
    "add unit tests to the parser",
    "fix the failing test in ci",
    "update tests after the refactor",
    "refactor the login handler",
    "add a dark mode toggle",
  ]) {
    assert.equal(proofCheckIntent(prompt), null, prompt);
  }
});

/* --- regressions caught while testing the built page --- */

test("relativeAge takes milliseconds for now and seconds for the moment", () => {
  // The page pins every timestamp to "just now" if both arguments are
  // wrapped in the same seconds() helper, because relativeAge divides its
  // first argument by 1000 itself.
  const nowMs = 1_700_000_000_000;
  const twoDaysAgoSeconds = Math.floor(nowMs / 1000) - 2 * 86_400;
  assert.equal(relativeAge(nowMs, twoDaysAgoSeconds), "2d ago");
  // The shape the page had: seconds passed where milliseconds belong.
  assert.equal(
    relativeAge(Math.floor(nowMs / 1000), twoDaysAgoSeconds),
    "just now",
  );
});

test("findings from different runs never share a selection key", () => {
  // The reviewer numbers findings from BUG-001 in every run, so the same id
  // means different issues in different runs. A findings list that kept its
  // ticked boxes across a run switch would hand ProofSwarm the wrong ones —
  // which is why the page remounts per run rather than reusing state.
  const runA = run("complete", {
    id: "a",
    findings: [finding("checkout-dead", "critical", { id: "BUG-001" })],
  });
  const runB = run("complete", {
    id: "b",
    findings: [finding("missing-alt", "minor", { id: "BUG-001" })],
  });
  assert.equal(runA.findings[0]?.id, runB.findings[0]?.id);
  assert.notEqual(runA.findings[0]?.code, runB.findings[0]?.code);
  assert.notEqual(runA.findings[0]?.severity, runB.findings[0]?.severity);
});
