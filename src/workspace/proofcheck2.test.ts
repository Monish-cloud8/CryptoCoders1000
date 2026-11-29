import assert from "node:assert/strict";
import { test } from "node:test";
import {
  SCAN_MODES,
  compareScans,
  completionStatusPresentation,
  codingAgentFixPrompt,
  findingAccuracyNote,
  findingCounts,
  findingDisplayTitle,
  findingNeedsReview,
  findingPlainEnglish,
  findingStatusLabel,
  fixHandoffProjectId,
  isScanLive,
  mergeScan,
  mergeWorkspace,
  previousCompleted,
  reportableLaunchScore,
  reportSummary,
  scanStatusPresentation,
  scanVerdictPresentation,
  securityFindings,
  severityCounts,
  swarmMission,
  verdictPresentation,
} from "./proofcheck2.ts";
import type {
  ProjectRecord,
  ProjectScan,
  ProofCheckWorkspace,
  ScanCategory,
  ScanFinding,
  ScanFindingStatus,
  ScanSeverity,
  ScanStatus,
  ScanTriage,
} from "../types.ts";

function finding(
  overrides: Partial<ScanFinding> & {
    code: string;
    severity: ScanSeverity;
    category: ScanCategory;
    status: ScanFindingStatus;
  },
): ScanFinding {
  return {
    id: overrides.code,
    code: overrides.code,
    category: overrides.category,
    title: `finding ${overrides.code}`,
    description: "desc",
    severity: overrides.severity,
    severitySource: "estimated",
    confidence: 90,
    status: overrides.status,
    triage: overrides.triage ?? "open",
    file: overrides.file ?? `src/${overrides.code}.ts`,
    startLine: 10,
    endLine: null,
    cweId: null,
    owaspCategory: null,
    cveIds: [],
    knownExploited: false,
    scannerSource: null,
    affectedComponent: null,
    fixedVersion: null,
    dependencyScope: null,
    advisorySource: null,
    recommendation: "fix it",
    detectedBy: "test",
    verification: null,
    evidence: [{ kind: "source", source: "src", detail: "x", at: 1 }],
    createdAt: 1,
    ...overrides,
  };
}

function scan(overrides: Partial<ProjectScan> & { id: string }): ProjectScan {
  return {
    id: overrides.id,
    workspaceId: "ws_1",
    number: 1,
    mode: "full",
    status: (overrides.status ?? "complete") as ScanStatus,
    completionStatus: "completeWithLimitations",
    profile: {
      type: "web-app",
      frameworks: [],
      languages: [],
      packageManagers: [],
      hasBackend: false,
      hasFrontend: true,
      hasDatabase: false,
      hasApi: false,
      hasAuthentication: false,
      hasAi: false,
      hasContainers: false,
      hasInfrastructure: false,
      hasMobile: false,
      isGitRepo: true,
      isEmpty: false,
      manifests: [],
      evidence: [],
      discovery: {
        entriesInspected: 0,
        hitEntryLimit: false,
        ignoredPaths: [],
        skippedPaths: [],
        errors: [],
        malformedManifests: [],
      },
    },
    startedAt: 100,
    finishedAt: 200,
    stages: [],
    timeline: [],
    findings: [],
    commandChecks: [],
    coverage: [],
    breakdown: null,
    summary: null,
    finalReview: null,
    agentRuntime: null,
    runtimeTarget: null,
    runtimeCandidates: [],
    checksSkipped: [],
    toolsUnavailable: [],
    filesAnalyzed: 0,
    dependenciesChecked: 0,
    routesTested: 0,
    analysisSymbols: 0,
    analysisEdges: 0,
    repoDirtyBefore: false,
    repoModified: false,
    failureReason: null,
    investigation: null,
    ...overrides,
  };
}

function workspace(scans: ProjectScan[]): ProofCheckWorkspace {
  return {
    id: "ws_1",
    name: "App",
    projectDir: "/tmp/app",
    profile: scan({ id: "x" }).profile,
    createdAt: 1,
    lastScanAt: null,
    folderAccessible: true,
    scans,
  };
}

test("mode cards: full is recommended, quick is not a security audit", () => {
  const full = SCAN_MODES.find((m) => m.id === "full");
  assert.ok(full?.recommended);
  const quick = SCAN_MODES.find((m) => m.id === "quick");
  assert.equal(quick?.recommended, false);
  assert.match(quick?.description ?? "", /not a security audit/i);
});

test("scan status presentation follows verdict when complete", () => {
  const blocked = scan({
    id: "s",
    status: "complete",
    breakdown: {
      categories: [],
      launchScore: 20,
      securityScore: 10,
      coveragePct: 50,
      coveragePenalty: 12,
      verdict: "blockedByCritical",
    },
  });
  assert.equal(scanStatusPresentation(blocked).tone, "bad");
  assert.equal(verdictPresentation("readyToLaunch").tone, "ok");
  assert.equal(verdictPresentation("readyToLaunch").label, "NO BLOCKING ISSUES FOUND");
});

test("completion status exposes incomplete coverage instead of a clean claim", () => {
  const scanRecord = scan({ id: "partial", completionStatus: "partial" });
  assert.equal(completionStatusPresentation(scanRecord).label, "CHECK PARTIAL");
  assert.equal(
    completionStatusPresentation(scan({ id: "limited", completionStatus: "completeWithLimitations" })).label,
    "CHECK COMPLETE WITH LIMITATIONS",
  );
});

test("finished Quick Check is shown as finished even without launch-readiness checks", () => {
  const quick = scan({
    id: "quick",
    mode: "quick",
    status: "complete",
    completionStatus: "completeWithLimitations",
    breakdown: {
      categories: [],
      launchScore: 68,
      securityScore: null,
      coveragePct: 16,
      coveragePenalty: 24,
      verdict: "inconclusive",
    },
  });
  assert.equal(completionStatusPresentation(quick).label, "CHECK COMPLETE WITH LIMITATIONS");
  assert.equal(scanVerdictPresentation(quick).label, "QUICK CHECK FINISHED · LIMITED SCOPE");
  assert.equal(scanStatusPresentation(quick).label, "QUICK CHECK FINISHED · LIMITED SCOPE");
  assert.equal(reportableLaunchScore(quick), null);

  const deep = scan({ ...quick, id: "deep", mode: "full" });
  assert.equal(scanVerdictPresentation(deep).label, "READINESS INCONCLUSIVE");
});

test("saved Quick scans with completed stages and limited sampling are displayed as finished", () => {
  const old = scan({
    id: "old-quick", mode: "quick", completionStatus: "partial", status: "complete",
    coverage: [{ label: "Static source checks", discovered: 5000, inspected: 800 }],
    stages: [{ id: "discovery", label: "Discovery", state: "complete", activity: "Complete", findings: 0 }],
    summary: "Found 7 high issues. Launch score unavailable because the check was incomplete.",
  });
  assert.equal(completionStatusPresentation(old).label, "CHECK COMPLETE WITH LIMITATIONS");
  assert.match(reportSummary(old) ?? "", /Quick Check covers a limited scope/);
  assert.equal(completionStatusPresentation({ ...old, stages: [{ ...old.stages[0], state: "failed" }] }).label, "CHECK PARTIAL");
});

test("incomplete saved scans do not present provisional launch scores", () => {
  const breakdown = {
    categories: [],
    launchScore: 100,
    securityScore: null,
    coveragePct: 75,
    coveragePenalty: 0,
    verdict: "inconclusive" as const,
  };
  const oldScan = scan({
    id: "old",
    breakdown,
    summary: "No critical issues found. Launch score 100/100.",
  });
  assert.equal(reportableLaunchScore(oldScan), null);
  assert.equal(reportSummary(oldScan), "No critical issues found.");
  assert.equal(
    reportableLaunchScore(
      scan({
        id: "complete",
        completionStatus: "complete",
        breakdown: { ...breakdown, verdict: "readyToLaunch" },
      }),
    ),
    100,
  );
});

test("live scans are detected", () => {
  assert.ok(isScanLive(scan({ id: "s", status: "running" })));
  assert.ok(!isScanLive(scan({ id: "s", status: "complete" })));
});

test("findingCounts respects status and triage", () => {
  assert.ok(
    findingCounts(
      finding({ code: "a", severity: "high", category: "backend", status: "confirmed" }),
    ),
  );
  // Unconfirmed does not count.
  assert.ok(
    !findingCounts(
      finding({ code: "b", severity: "critical", category: "backend", status: "unconfirmed" }),
    ),
  );
  // Likely evidence remains visible for review and contributes a reduced risk
  // weight instead of disappearing from the score.
  const likely = finding({
    code: "likely",
    severity: "critical",
    category: "staticSecurity",
    status: "likely",
  });
  assert.ok(findingCounts(likely));
  assert.ok(findingNeedsReview(likely));
  // Triaged false positive does not count.
  assert.ok(
    !findingCounts(
      finding({
        code: "c",
        severity: "critical",
        category: "secret",
        status: "confirmed",
        triage: "falsePositive" as ScanTriage,
      }),
    ),
  );
});

test("severityCounts only counts scoring findings", () => {
  const counts = severityCounts([
    finding({ code: "a", severity: "critical", category: "backend", status: "confirmed" }),
    finding({ code: "b", severity: "high", category: "api", status: "likely" }),
    finding({ code: "c", severity: "high", category: "api", status: "unconfirmed" }),
  ]);
  assert.equal(counts.critical, 1);
  assert.equal(counts.high, 1);
});

test("securityFindings splits security categories, including dependency", () => {
  const findings = [
    finding({ code: "x", severity: "high", category: "dependency", status: "confirmed" }),
    finding({ code: "y", severity: "high", category: "runtime", status: "confirmed" }),
  ];
  const security = securityFindings(findings);
  assert.equal(security.length, 1);
  assert.equal(security[0].category, "dependency");
});

test("mergeScan inserts newest-first and replaces by id", () => {
  let workspaces = [workspace([])];
  workspaces = mergeScan(workspaces, "ws_1", scan({ id: "s1", startedAt: 10 }));
  workspaces = mergeScan(workspaces, "ws_1", scan({ id: "s2", startedAt: 20 }));
  assert.equal(workspaces[0].scans[0].id, "s2");
  workspaces = mergeScan(
    workspaces,
    "ws_1",
    scan({ id: "s1", startedAt: 10, filesAnalyzed: 5 }),
  );
  assert.equal(workspaces[0].scans.length, 2);
  assert.equal(workspaces[0].scans.find((s) => s.id === "s1")?.filesAnalyzed, 5);
});

test("mergeWorkspace replaces by id else prepends", () => {
  const a = workspace([]);
  const b = { ...workspace([]), id: "ws_2" };
  let list = mergeWorkspace([a], b);
  assert.equal(list.length, 2);
  assert.equal(list[0].id, "ws_2");
  list = mergeWorkspace(list, { ...a, name: "Renamed" });
  assert.equal(list.find((w) => w.id === "ws_1")?.name, "Renamed");
});

test("stale queued events and workspace snapshots cannot reopen finished scans", () => {
  const queued = scan({ id: "race", status: "queued", finishedAt: null, number: 3 });
  const finished = scan({
    id: "race", status: "complete", finishedAt: 250, number: 3,
    completionStatus: "completeWithLimitations",
  });
  let list = [workspace([queued])];
  list = mergeScan(list, "ws_1", finished);
  list = mergeScan(list, "ws_1", queued);
  assert.equal(list[0].scans[0].status, "complete");
  assert.equal(list[0].scans[0].completionStatus, "completeWithLimitations");
  list = mergeWorkspace(list, workspace([queued]));
  assert.equal(list[0].scans[0].status, "complete");
  list = mergeWorkspace(list, workspace([]));
  assert.equal(list[0].scans[0].status, "complete");
});

test("previousCompleted ignores current and live scans", () => {
  const ws = workspace([
    scan({ id: "old", status: "complete", startedAt: 10 }),
    scan({ id: "live", status: "running", startedAt: 20 }),
    scan({ id: "cur", status: "complete", startedAt: 30 }),
  ]);
  assert.equal(previousCompleted(ws, ws.scans[2]).id, "old");
});

test("compareScans finds fixed, new, regressions", () => {
  const previous = scan({
    id: "prev",
    startedAt: 10,
    completionStatus: "complete",
    breakdown: { categories: [], launchScore: 70, securityScore: 60, coveragePct: 90, coveragePenalty: 4, verdict: "notReady" },
    findings: [
      finding({ code: "a", severity: "high", category: "api", status: "confirmed" }),
      finding({ code: "shared", severity: "high", category: "api", status: "confirmed" }),
    ],
  });
  const current = scan({
    id: "cur",
    startedAt: 20,
    findings: [
      finding({ code: "shared", severity: "high", category: "api", status: "confirmed" }),
      finding({ code: "new", severity: "high", category: "api", status: "confirmed" }),
    ],
  });
  const cmp = compareScans(previous, current);
  assert.ok(cmp);
  assert.equal(cmp.previousScore, 70);
  assert.equal(cmp.fixed.length, 1);
  assert.equal(cmp.fixed[0].code, "a");
  assert.equal(cmp.newIssues.length, 1);
  assert.equal(cmp.newIssues[0].code, "new");
  assert.equal(cmp.regressions.length, 1);
});

test("compareScans does not treat a same-code finding on a different line as the same issue", () => {
  const previous = scan({
    id: "prev-lines",
    findings: [
      finding({
        code: "unsafe-call",
        severity: "high",
        category: "staticSecurity",
        status: "confirmed",
        file: "src/app.ts",
        startLine: 10,
      }),
    ],
  });
  const current = scan({
    id: "cur-lines",
    findings: [
      finding({
        code: "unsafe-call",
        severity: "high",
        category: "staticSecurity",
        status: "confirmed",
        file: "src/app.ts",
        startLine: 40,
      }),
    ],
  });
  const cmp = compareScans(previous, current);
  assert.ok(cmp);
  assert.equal(cmp.regressions.length, 0);
  assert.equal(cmp.fixed.length, 1);
  assert.equal(cmp.newIssues.length, 1);
});

test("fixHandoffProjectId matches project by canonical path", () => {
  const ws = workspace([]);
  const project: ProjectRecord = {
    id: "prj_1",
    canonicalPath: "/tmp/app",
    name: "App",
    createdAt: 1,
    lastOpenedAt: 1,
    languages: [],
    frameworks: [],
    isGitRepository: true,
    lastDetectionAt: 1,
    detectionWarnings: [],
    folderAccessible: true,
  };
  assert.equal(fixHandoffProjectId(ws, [project]), "prj_1");
  assert.equal(fixHandoffProjectId(ws, []), null);
});

test("swarmMission carries evidence and stays bounded", () => {
  const s = scan({
    id: "s",
    findings: [
      finding({ code: "sqli", severity: "high", category: "backend", status: "confirmed" }),
    ],
  });
  const mission = swarmMission(s, s.findings);
  assert.match(mission, /sqli/);
  assert.match(mission, /Evidence/);
  assert.match(mission, /redacted evidence/i);
  assert.ok(mission.length <= 4000);
});

test("coding-agent handoff explains heuristic findings without copying evidence", () => {
  const f = finding({
    code: "source:ssrf",
    severity: "high",
    category: "staticSecurity",
    status: "likely",
    file: "src/server.ts",
    startLine: 42,
    description: "A request may use user input.",
    recommendation: "Allowlist hosts.",
    evidence: [
      {
        kind: "source",
        source: "src/server.ts:42",
        detail: "redacted secret should never enter the prompt",
        at: 1,
      },
    ],
  });
  assert.match(findingPlainEnglish(f), /server-side request/);
  assert.match(findingAccuracyNote(f) ?? "", /review lead/i);
  const prompt = codingAgentFixPrompt(f);
  assert.match(prompt, /src\/server\.ts:42/);
  assert.match(prompt, /review-first|false positive/i);
  assert.doesNotMatch(prompt, /90%/);
  assert.doesNotMatch(prompt, /redacted secret should never enter/);
});

test("secret remediation prompts omit scanner descriptions and evidence", () => {
  const f = finding({
    code: "source:sensitive-assignment",
    severity: "high",
    category: "secret",
    status: "likely",
    file: ".env.local",
    startLine: 9,
    description: "scanner captured sensitive credential material",
    recommendation: "Use runtime secrets.",
    evidence: [
      {
        kind: "source",
        source: ".env.local:9",
        detail: "sensitive value must stay out of the prompt",
        at: 1,
      },
    ],
  });
  const prompt = codingAgentFixPrompt(f);
  assert.match(prompt, /matched value is intentionally omitted/i);
  assert.doesNotMatch(prompt, /captured sensitive credential material/);
  assert.doesNotMatch(prompt, /sensitive value must stay out of the prompt/);
});

test("finding labels translate scanner jargon into reviewable language", () => {
  const secret = finding({
    code: "source:sensitive-assignment",
    severity: "high",
    category: "secret",
    status: "likely",
    title: "Potential hard-coded secret appears in project files",
  });
  assert.equal(findingDisplayTitle(secret), "Possible credential in project files");
  assert.equal(findingStatusLabel("likely"), "Needs review");
  assert.match(findingPlainEnglish(secret), /credential-like value/);

  const query = finding({
    code: "source:sql-injection-local-flow",
    severity: "high",
    category: "staticSecurity",
    status: "likely",
  });
  assert.equal(findingDisplayTitle(query), "Possible unsafe database query");
  assert.match(findingPlainEnglish(query), /database query/);

  const command = finding({
    code: "taint:command-injection",
    severity: "high",
    category: "staticSecurity",
    status: "needsReview",
  });
  assert.equal(findingDisplayTitle(command), "Possible shell command injection");
  assert.match(findingPlainEnglish(command), /not proof of an exploit/);
});
