// The Automations page's pure decisions: status vocabulary, schedule
// presets and descriptions, templates, and filters. No Tauri calls here —
// `useAutomations` owns the wire, this module owns what things mean, and the
// split is what makes these testable under `node --test`.

import type {
  AutomationRecord,
  AutomationRunRecord,
  AutomationRunStatus,
  AutomationSchedule,
} from "../types";

/** A status as the page shows it: one word, one tone. */
export interface StatusPresentation {
  label: string;
  /** Maps to the app's state tones: `run` | `ok` | `warn` | `bad` | `mute`. */
  tone: "run" | "ok" | "warn" | "bad" | "mute";
}

export function runStatusPresentation(
  status: AutomationRunStatus,
): StatusPresentation {
  switch (status) {
    case "preparing":
      return { label: "Preparing", tone: "run" };
    case "running":
      return { label: "Running", tone: "run" };
    case "verifying":
      return { label: "Verifying", tone: "run" };
    case "awaitingApproval":
      return { label: "Needs approval", tone: "warn" };
    case "passed":
      return { label: "Passed", tone: "ok" };
    case "approved":
      return { label: "Approved", tone: "ok" };
    case "failed":
      return { label: "Failed", tone: "bad" };
    case "cancelled":
      return { label: "Cancelled", tone: "mute" };
    case "discarded":
      return { label: "Discarded", tone: "mute" };
    case "skipped":
      return { label: "Skipped", tone: "mute" };
  }
}

export function isRunLive(status: AutomationRunStatus): boolean {
  return (
    status === "preparing" || status === "running" || status === "verifying"
  );
}

/* --- schedules --- */

export interface SchedulePreset {
  id: string;
  label: string;
  /** `null` is manual-only. */
  schedule: AutomationSchedule | null;
}

const WEEKDAYS = [1, 2, 3, 4, 5];

export const SCHEDULE_PRESETS: SchedulePreset[] = [
  { id: "manual", label: "Manual only", schedule: null },
  {
    id: "hourly",
    label: "Every hour",
    schedule: { days: [], hour: 0, minute: 0, intervalMinutes: 60 },
  },
  {
    id: "daily-9",
    label: "Every day at 9:00 AM",
    schedule: { days: [], hour: 9, minute: 0, intervalMinutes: null },
  },
  {
    id: "daily-23",
    label: "Every day at 11:00 PM",
    schedule: { days: [], hour: 23, minute: 0, intervalMinutes: null },
  },
  {
    id: "weekdays-9",
    label: "Weekdays at 9:00 AM",
    schedule: { days: WEEKDAYS, hour: 9, minute: 0, intervalMinutes: null },
  },
  {
    id: "weekdays-23",
    label: "Weekdays at 11:00 PM",
    schedule: { days: WEEKDAYS, hour: 23, minute: 0, intervalMinutes: null },
  },
  {
    id: "monday-9",
    label: "Mondays at 9:00 AM",
    schedule: { days: [1], hour: 9, minute: 0, intervalMinutes: null },
  },
];

/** The preset a stored schedule corresponds to, for reopening the editor. */
export function presetIdFor(schedule: AutomationSchedule | null): string {
  const matches = (candidate: AutomationSchedule | null): boolean => {
    if (candidate === null || schedule === null) return candidate === schedule;
    return (
      candidate.hour === schedule.hour &&
      candidate.minute === schedule.minute &&
      candidate.intervalMinutes === schedule.intervalMinutes &&
      candidate.days.length === schedule.days.length &&
      candidate.days.every((day, index) => schedule.days[index] === day)
    );
  };
  return (
    SCHEDULE_PRESETS.find((preset) => matches(preset.schedule))?.id ?? "custom"
  );
}

const DAY_NAMES = [
  "Sunday",
  "Monday",
  "Tuesday",
  "Wednesday",
  "Thursday",
  "Friday",
  "Saturday",
];

function clock(hour: number, minute: number): string {
  const meridiem = hour < 12 ? "AM" : "PM";
  const twelve = hour % 12 === 0 ? 12 : hour % 12;
  return `${twelve}:${String(minute).padStart(2, "0")} ${meridiem}`;
}

/** One human line for any schedule, including ones no preset produced. */
export function describeSchedule(schedule: AutomationSchedule | null): string {
  if (schedule === null) return "Manual only";
  if (schedule.intervalMinutes !== null) {
    if (schedule.intervalMinutes === 60) return "Every hour";
    if (schedule.intervalMinutes % 60 === 0) {
      return `Every ${schedule.intervalMinutes / 60} hours`;
    }
    return `Every ${schedule.intervalMinutes} minutes`;
  }
  const time = clock(schedule.hour, schedule.minute);
  if (schedule.days.length === 0) return `Every day at ${time}`;
  const sorted = [...schedule.days].sort((a, b) => a - b);
  if (sorted.length === 5 && sorted.every((day, index) => day === index + 1)) {
    return `Weekdays at ${time}`;
  }
  const names = sorted.map((day) => DAY_NAMES[day] ?? `Day ${day}`);
  if (names.length === 1) return `${names[0]}s at ${time}`;
  return `${names.join(", ")} at ${time}`;
}

/* --- templates --- */

export interface AutomationTemplate {
  id: string;
  /** The eyebrow: a category, uppercase in the rail. */
  category: string;
  title: string;
  description: string;
  prompt: string;
  precheck: string | null;
  scheduleId: string;
}

export const AUTOMATION_TEMPLATES: AutomationTemplate[] = [
  {
    id: "repo-audit",
    category: "Repo health",
    title: "Weekday repo audit",
    description: "Check dependencies, failing tests, and risky open changes each weekday.",
    prompt:
      "Audit this repository: run the test suite, look for failing or flaky tests, outdated or vulnerable dependencies, and risky uncommitted or recently merged changes. Report what you find with file references. Fix only what you can verify.",
    precheck: null,
    scheduleId: "weekdays-9",
  },
  {
    id: "release-readiness",
    category: "Release prep",
    title: "Release readiness",
    description: "Prepare a weekly release risk summary from the current project state.",
    prompt:
      "Review the changes since the last release tag. Summarise what shipped, call out anything risky or untested, and list what must be verified before a release. Do not change any files.",
    precheck: null,
    scheduleId: "monday-9",
  },
  {
    id: "change-review",
    category: "Recurring review",
    title: "Daily change review",
    description: "Scan recent work and call out correctness, UX, and test coverage risks.",
    prompt:
      "Review all changes from the last day. Identify regressions, broken behavior, missing tests, and UX problems. Fix confirmed issues and make the project's verification pass.",
    precheck: null,
    scheduleId: "daily-23",
  },
  {
    id: "queue-check",
    category: "Maintenance",
    title: "Hourly queue check",
    description: "Look for stuck work, stale generated files, and failed local validation.",
    prompt:
      "Check the working tree for stale generated files, leftover temporary artifacts, and failing local validation. Report what you find; fix only what the project's own checks can verify.",
    precheck: "git status --porcelain",
    scheduleId: "hourly",
  },
];

/* --- filters over runs --- */

export function runsFor(
  runs: AutomationRunRecord[],
  automationId: string,
): AutomationRunRecord[] {
  return runs.filter((run) => run.automationId === automationId);
}

export function liveRunFor(
  runs: AutomationRunRecord[],
  automationId: string,
): AutomationRunRecord | null {
  return (
    runs.find(
      (run) => run.automationId === automationId && isRunLive(run.status),
    ) ?? null
  );
}

/** Newest-first merge of one changed run into the list. */
export function mergeRun(
  runs: AutomationRunRecord[],
  incoming: AutomationRunRecord,
): AutomationRunRecord[] {
  const index = runs.findIndex((run) => run.id === incoming.id);
  if (index === -1) {
    return [incoming, ...runs];
  }
  const next = [...runs];
  next[index] = incoming;
  return next;
}

export function mergeAutomation(
  automations: AutomationRecord[],
  incoming: AutomationRecord,
): AutomationRecord[] {
  const index = automations.findIndex((entry) => entry.id === incoming.id);
  if (index === -1) return [...automations, incoming];
  const next = [...automations];
  next[index] = incoming;
  return next;
}
