// What ProofCheck's records mean: status vocabulary, verdict and severity
// presentation, finding filters, run comparison, and the intent detector the
// prompt surfaces use. `useProofCheck` owns the wire, this module owns what
// things mean, and the split is what makes these testable under `node --test`.

import type {
  ProofCheckAgentState,
  ProofCheckCategory,
  ProofCheckConfidence,
  ProofCheckFinding,
  ProofCheckFindingStatus,
  ProofCheckPreset,
  ProofCheckRunRecord,
  ProofCheckSeverity,
  ProofCheckTesterRole,
  ProofCheckVerdict,
} from "../types";

export interface StatusPresentation {
  label: string;
  tone: "run" | "ok" | "warn" | "bad" | "mute";
}

export function runStatusPresentation(
  run: ProofCheckRunRecord,
): StatusPresentation {
  switch (run.status) {
    case "preparing":
      return { label: "Preparing", tone: "run" };
    case "discovering":
      return { label: "Discovering pages", tone: "run" };
    case "testing":
      return { label: "Testing", tone: "run" };
    case "reviewing":
      return { label: "Reviewing", tone: "run" };
    case "complete":
      return run.verdict === null
        ? { label: "Complete", tone: "mute" }
        : verdictPresentation(run.verdict);
    case "failed":
      return { label: "Failed", tone: "bad" };
    case "cancelled":
      return { label: "Cancelled", tone: "mute" };
  }
}

export function isRunLive(run: ProofCheckRunRecord): boolean {
  return (
    run.status === "preparing" ||
    run.status === "discovering" ||
    run.status === "testing" ||
    run.status === "reviewing"
  );
}

export function verdictPresentation(
  verdict: ProofCheckVerdict,
): StatusPresentation {
  switch (verdict) {
    case "readyToShip":
      return { label: "READY TO SHIP", tone: "ok" };
    case "readyWithWarnings":
      return { label: "READY WITH WARNINGS", tone: "warn" };
    case "notReady":
      return { label: "NOT READY", tone: "bad" };
    case "inconclusive":
      return { label: "INCONCLUSIVE", tone: "mute" };
  }
}

export function severityPresentation(
  severity: ProofCheckSeverity,
): StatusPresentation {
  switch (severity) {
    case "critical":
      return { label: "Critical", tone: "bad" };
    case "major":
      return { label: "Major", tone: "warn" };
    case "minor":
      return { label: "Minor", tone: "mute" };
    case "suggestion":
      return { label: "Suggestion", tone: "mute" };
  }
}

export function agentStateLabel(state: ProofCheckAgentState): string {
  switch (state) {
    case "waiting":
      return "Waiting";
    case "running":
      return "Running";
    case "complete":
      return "Complete";
    case "failed":
      return "Failed";
    case "skipped":
      return "Skipped";
  }
}

export function categoryLabel(category: ProofCheckCategory): string {
  switch (category) {
    case "functionality":
      return "Functionality";
    case "reliability":
      return "Reliability";
    case "uiUx":
      return "UI / UX";
    case "responsive":
      return "Responsive";
    case "accessibility":
      return "Accessibility";
    case "performance":
      return "Performance";
  }
}

export function roleLabel(role: ProofCheckTesterRole): string {
  switch (role) {
    case "functional":
      return "Functional Tester";
    case "visual":
      return "Visual Tester";
    case "responsive":
      return "Responsive Tester";
    case "accessibility":
      return "Accessibility Tester";
    case "reliability":
      return "Reliability Tester";
    case "technical":
      return "Technical Tester";
    case "performance":
      return "Performance Tester";
    case "reviewer":
      return "Launch Reviewer";
  }
}

export function confidenceLabel(confidence: ProofCheckConfidence): string {
  switch (confidence) {
    case "high":
      return "High";
    case "medium":
      return "Medium";
    case "low":
      return "Low";
  }
}

/** The preset cards. Pages and minutes mirror the Rust ceilings exactly —
 * the test asserts these numbers so the two cannot drift apart silently. */
export interface PresetOption {
  id: ProofCheckPreset;
  title: string;
  description: string;
  pages: number;
  minutes: number;
}

export const PROOFCHECK_PRESETS: ReadonlyArray<PresetOption> = [
  {
    id: "quick",
    title: "Quick Check",
    description: "Fast smoke test of critical functionality.",
    pages: 5,
    minutes: 2,
  },
  {
    id: "standard",
    title: "Standard Check",
    description:
      "Functionality, UX, responsive design, accessibility, reliability, console errors, and major edge cases.",
    pages: 15,
    minutes: 6,
  },
  {
    id: "launchAudit",
    title: "Launch Audit",
    description:
      "The most thorough mode, for the moment before a production deploy.",
    pages: 40,
    minutes: 15,
  },
];

/* --- run lists --- */

/** Replaces by id, else newest-first prepend — the automations merge rule. */
export function mergeRun(
  runs: ProofCheckRunRecord[],
  incoming: ProofCheckRunRecord,
): ProofCheckRunRecord[] {
  const index = runs.findIndex((run) => run.id === incoming.id);
  if (index === -1) return [incoming, ...runs];
  const next = runs.slice();
  next[index] = incoming;
  return next;
}

export function liveRun(
  runs: ProofCheckRunRecord[],
): ProofCheckRunRecord | null {
  return runs.find(isRunLive) ?? null;
}

/** The most recent finished run of the same origin, started before this one.
 * Runs of different targets are never compared. */
export function previousRun(
  runs: ProofCheckRunRecord[],
  current: ProofCheckRunRecord,
): ProofCheckRunRecord | null {
  return (
    runs
      .filter(
        (run) =>
          run.id !== current.id &&
          run.targetOrigin === current.targetOrigin &&
          run.startedAt < current.startedAt &&
          run.status === "complete",
      )
      .sort((a, b) => b.startedAt - a.startedAt)[0] ?? null
  );
}

/* --- findings --- */

export interface SeverityCounts {
  critical: number;
  major: number;
  minor: number;
  suggestions: number;
  needsReview: number;
}

/** Confirmed findings by severity; suspicions counted separately. */
export function severityCounts(findings: ProofCheckFinding[]): SeverityCounts {
  const counts: SeverityCounts = {
    critical: 0,
    major: 0,
    minor: 0,
    suggestions: 0,
    needsReview: 0,
  };
  for (const finding of findings) {
    if (finding.status === "needsReview") {
      counts.needsReview += 1;
      continue;
    }
    if (finding.severity === "critical") counts.critical += 1;
    else if (finding.severity === "major") counts.major += 1;
    else if (finding.severity === "minor") counts.minor += 1;
    else counts.suggestions += 1;
  }
  return counts;
}

export interface FindingFilter {
  severity: ProofCheckSeverity | null;
  category: ProofCheckCategory | null;
  page: string | null;
  agent: ProofCheckTesterRole | null;
  status: ProofCheckFindingStatus | null;
}

export const OPEN_FILTER: FindingFilter = {
  severity: null,
  category: null,
  page: null,
  agent: null,
  status: null,
};

export function filterFindings(
  findings: ProofCheckFinding[],
  filter: FindingFilter,
): ProofCheckFinding[] {
  return findings.filter(
    (finding) =>
      (filter.severity === null || finding.severity === filter.severity) &&
      (filter.category === null || finding.category === filter.category) &&
      (filter.page === null ||
        finding.pagesAffected.includes(filter.page) ||
        finding.page === filter.page) &&
      (filter.agent === null || finding.detectedBy === filter.agent) &&
      (filter.status === null || finding.status === filter.status),
  );
}

/* --- run comparison --- */

/** Cross-run issue movement, keyed by each finding's stable check code.
 * "Fixed" here means exactly one thing: the same check ran again on the same
 * target and no longer produced the finding. */
export interface RunComparison {
  fixed: ProofCheckFinding[];
  stillFailing: ProofCheckFinding[];
  newIssues: ProofCheckFinding[];
  previousScore: number | null;
}

function findingKey(finding: ProofCheckFinding): string {
  return `${finding.code}|${finding.category}`;
}

export function compareRuns(
  previous: ProofCheckRunRecord | null,
  current: ProofCheckRunRecord,
): RunComparison | null {
  if (previous === null) return null;
  if (previous.targetOrigin !== current.targetOrigin) return null;
  if (previous.id === current.id) return null;
  const confirmed = (run: ProofCheckRunRecord) =>
    run.findings.filter((finding) => finding.status === "confirmed");
  const currentKeys = new Set(confirmed(current).map(findingKey));
  const previousKeys = new Set(confirmed(previous).map(findingKey));
  return {
    fixed: confirmed(previous).filter(
      (finding) => !currentKeys.has(findingKey(finding)),
    ),
    stillFailing: confirmed(current).filter((finding) =>
      previousKeys.has(findingKey(finding)),
    ),
    newIssues: confirmed(current).filter(
      (finding) => !previousKeys.has(findingKey(finding)),
    ),
    previousScore: previous.score,
  };
}

/* --- the ProofSwarm handoff --- */

/** The structured mission a "Fix with ProofSwarm" handoff carries. Built from
 * stored findings only — evidence excerpts ride along, nothing is invented. */
export function swarmMission(
  run: ProofCheckRunRecord,
  findings: ProofCheckFinding[],
): string {
  const lines: string[] = [
    `Fix the following ${findings.length === 1 ? "issue" : `${findings.length} issues`} found by ProofCheck run #${run.number} against ${run.targetUrl}.`,
    "Every issue below was captured from the live product with evidence.",
    "",
  ];
  for (const finding of findings) {
    lines.push(`${finding.id} [${finding.severity}] ${finding.title}`);
    lines.push(`  Page: ${finding.page}`);
    lines.push(`  Expected: ${finding.expected}`);
    lines.push(`  Actual: ${finding.actual}`);
    if (finding.reproduction.length > 0) {
      lines.push(`  Reproduce: ${finding.reproduction.join(" → ")}`);
    }
    const excerpt = finding.evidence[0];
    if (excerpt !== undefined) {
      lines.push(
        `  Evidence (${excerpt.kind}): ${excerpt.detail.slice(0, 300)}`,
      );
    }
    if (finding.suggestedFix !== null) {
      lines.push(`  Suggested direction: ${finding.suggestedFix}`);
    }
    lines.push("");
  }
  lines.push(
    "After fixing, the operator will re-run ProofCheck; an issue counts as resolved only when its check passes.",
  );
  // The wizard enforces its own mission ceiling; stay under it.
  return lines.join("\n").slice(0, 4000);
}

/* --- intent detection --- */

/** A prompt that reads as "test my product" rather than a coding task.
 * Deliberately keyword-shaped, like `conversation.rs`: it runs locally, costs
 * nothing, and only decides which door to offer — never acts on its own. */
export interface ProofCheckIntent {
  /** A target the prompt itself named, if any. */
  url: string | null;
}

const URL_PATTERN =
  /(https?:\/\/[^\s"')]+|\blocalhost:\d{2,5}(?:\/[^\s"')]*)?|\b127\.0\.0\.1:\d{2,5}(?:\/[^\s"')]*)?)/i;

export function proofCheckIntent(text: string): ProofCheckIntent | null {
  const lowered = text.toLowerCase();
  const url = URL_PATTERN.exec(text)?.[1] ?? null;

  // "write tests", "fix the test", "add unit tests" are coding tasks, not
  // product audits — unless the message carries an unambiguous signal too.
  const authoringTests =
    /\b(write|writing|add|adding|create|creating|fix|fixing|update|updating|generate|run)\b[^.]{0,16}\b(unit |integration |e2e )?tests?\b/.test(
      lowered,
    );

  const explicit =
    lowered.includes("proofcheck") ||
    /\b(launch|production)[- ]?(audit|readiness)\b/.test(lowered) ||
    /\bready\s+(for|to)\s+(production|launch|ship)\b/.test(lowered) ||
    /\b(production|launch)[- ]?ready\b/.test(lowered) ||
    /\bis\s+(it|this)\s+ready\b/.test(lowered) ||
    /\bcan\s+(i|we)\s+(launch|ship)\b/.test(lowered);
  if (explicit) return { url };

  const testVerb =
    /\b(test|check|audit|qa)\b[^.]{0,32}\b(website|web ?app|site|app|product|page|ui|localhost|url)\b/.test(
      lowered,
    ) ||
    /\bqa\s+(this|my)\s+project\b/.test(lowered) ||
    /\b(find|check\s+for|hunt)\b[^.]{0,20}\bbugs?\b/.test(lowered);
  if (testVerb && !authoringTests) return { url };

  // A bare "check localhost:3000" names a target and asks for a check.
  if (url !== null && /\b(test|check|audit|qa)\b/.test(lowered) && !authoringTests) {
    return { url };
  }
  return null;
}
