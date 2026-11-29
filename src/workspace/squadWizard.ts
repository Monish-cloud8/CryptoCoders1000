/**
 * The squad launch wizard: the roster it starts, the mission it hands over, and
 * everything that has to be true before the button may spawn five PTYs.
 *
 * Pure and dependency-free (types only) so it can be unit tested with
 * `node --test`. Nothing here starts, or can start, a process: it produces a
 * [`SquadLaunchSpec`] and the list of reasons that spec is not ready to be
 * sent. Launching is one call in one component, against a validated draft.
 */

import type {
  ProjectRecord,
  RuntimeDetection,
  SquadLaunchSpec,
  SquadMemberSpec,
  SquadRole,
  SwarmContextItem,
  SwarmPermissionMode,
} from "../types";
// Explicit extension: the unit tests run this module on Node's own runner,
// which resolves relative imports exactly as written.
import { MAX_TERMINALS } from "./setup.ts";
import { READINESS_LABELS } from "./runtimes.ts";
import { launchable } from "./agents.ts";

/* --- the roster --- */

export interface SquadRoleShape {
  role: SquadRole;
  count: number;
}

export interface SquadPreset {
  id: string;
  name: string;
  /** What this size is for, in the operator's terms. */
  detail: string;
  /** Ordered: handles are assigned by occurrence, so this is the roster order. */
  shape: ReadonlyArray<SquadRoleShape>;
}

/**
 * The one squad that ships.
 *
 * The roster is data rather than five hard-coded rows, so a different size is a
 * new entry here and nothing else. It is deliberately not a free number: Rust
 * validates the Squad shape at launch and refuses more agents than
 * `MAX_TERMINALS`, so a larger roster is a change on both sides rather than a
 * count typed into the UI.
 */
export const SQUAD_PRESET: SquadPreset = {
  id: "squad",
  name: "Squad",
  detail: "One coordinator, two builders, a scout and a reviewer.",
  shape: [
    { role: "coordinator", count: 1 },
    { role: "builder", count: 2 },
    { role: "scout", count: 1 },
    { role: "reviewer", count: 1 },
  ],
};

/**
 * The larger rosters, same rule: data, not code.
 *
 * The ratio holds as they grow — one coordinator however big it gets, because
 * two agents splitting the same mission is two plans, and builders outnumber
 * everyone because building is the work. There is no 20: every agent is one
 * PTY and Rust refuses more than `MAX_TERMINALS`, so 16 is the ceiling and 15
 * is the last honest step below it.
 */
export const TEAM_PRESET: SquadPreset = {
  id: "team",
  name: "Team",
  detail: "Five builders, with two scouts and two reviewers behind them.",
  shape: [
    { role: "coordinator", count: 1 },
    { role: "builder", count: 5 },
    { role: "scout", count: 2 },
    { role: "reviewer", count: 2 },
  ],
};

export const PLATOON_PRESET: SquadPreset = {
  id: "platoon",
  name: "Platoon",
  detail: "Everything FlagForge AI can run at once, bar one terminal.",
  shape: [
    { role: "coordinator", count: 1 },
    { role: "builder", count: 8 },
    { role: "scout", count: 3 },
    { role: "reviewer", count: 3 },
  ],
};

export const SQUAD_PRESETS: ReadonlyArray<SquadPreset> = [
  SQUAD_PRESET,
  TEAM_PRESET,
  PLATOON_PRESET,
];

/** `1 coordinator · 2 builders · 1 scout · 1 reviewer`, under the size tiles. */
export function presetComposition(preset: SquadPreset): string {
  return preset.shape
    .map(({ role, count }) =>
      `${count} ${count === 1 ? role : `${role}s`}`,
    )
    .join(" · ");
}


export const SQUAD_ROLE_LABELS: Record<SquadRole, string> = {
  coordinator: "Coordinator",
  builder: "Builder",
  scout: "Scout",
  reviewer: "Reviewer",
};

/** What each role is told to do, so the roster screen is not five bare nouns. */
export const SQUAD_ROLE_DUTIES: Record<SquadRole, string> = {
  coordinator: "Splits the mission into tasks and assigns them by handle.",
  builder: "Carries out an assigned task and reports what it changed, and where.",
  scout: "Researches, writes findings to its board, and flags anything plan-changing.",
  reviewer: "Reads the builders' output back against the mission.",
};

export function presetById(id: string): SquadPreset {
  return SQUAD_PRESETS.find((preset) => preset.id === id) ?? SQUAD_PRESET;
}

export function presetSize(preset: SquadPreset): number {
  return preset.shape.reduce((total, entry) => total + entry.count, 0);
}

export interface SquadSlot {
  role: SquadRole;
  /** `builder-2`: the identity a person or another agent uses to name it. */
  handle: string;
}

/**
 * The roster a preset describes, in launch order.
 *
 * Handles are `<role>-<1-based occurrence>` and are assigned here rather than
 * in Rust so that what the wizard shows and what the agents are called are the
 * same string. Rust assigns them the same way from the same ordered members.
 */
export function rosterFor(preset: SquadPreset): SquadSlot[] {
  return preset.shape.flatMap(({ role, count }) =>
    Array.from({ length: count }, (_unused, index) => ({
      role,
      handle: `${role}-${index + 1}`,
    })),
  );
}

/* --- which CLI runs which role --- */

/**
 * The CLI each role gets when several are ready, best first.
 *
 * A preference, never a requirement: whatever is actually ready wins, because a
 * default that names an unavailable CLI is a wizard that cannot be finished.
 */
export const ROLE_RUNTIME_PREFERENCE: Record<SquadRole, ReadonlyArray<string>> = {
  coordinator: ["claude-code", "codex-cli"],
  builder: ["codex-cli", "claude-code"],
  scout: ["codex-cli", "claude-code"],
  reviewer: ["claude-code", "codex-cli"],
};

/**
 * Every runtime a role may be given: the launchable ones — ready, or installed
 * with an unconfirmable sign-in (see `launchable` in `agents.ts`). The narrow
 * `ready` reading would leave every CLI without a status command unassignable,
 * which is all but two of them.
 */
export function launchableRuntimeIds(
  runtimes: RuntimeDetection[] | null,
): string[] {
  return (runtimes ?? [])
    .filter(launchable)
    .map((runtime) => runtime.runtimeId);
}

/**
 * The ids a *default* may be drawn from: launchable known agents only.
 *
 * A discovered CLI — one the machine scan found but no manifest claims — is a
 * thing an operator picks on purpose for one agent, never a thing the wizard
 * silently assigns to five. So defaults are chosen from the agents FlagForge AI
 * actually knows, and a discovered CLI stays opt-in.
 */
export function defaultRuntimeCandidates(
  runtimes: RuntimeDetection[] | null,
): string[] {
  return (runtimes ?? [])
    .filter((runtime) => launchable(runtime) && !runtime.discovered)
    .map((runtime) => runtime.runtimeId);
}

/**
 * The CLI to pre-select for one role. Empty string when nothing is launchable —
 * no role is ever silently given a CLI that cannot start.
 *
 * The operator's configured default agent wins when it is launchable: the swarm
 * honours the same preference the rest of the app does, rather than always
 * reaching for the role's built-in preference. After that comes the role
 * preference, then whatever known agent is ready.
 */
export function defaultRuntimeFor(
  role: SquadRole,
  runtimes: RuntimeDetection[] | null,
  configuredDefaultId: string | null = null,
): string {
  const ready = defaultRuntimeCandidates(runtimes);
  if (configuredDefaultId !== null && ready.includes(configuredDefaultId)) {
    return configuredDefaultId;
  }
  const preferred = ROLE_RUNTIME_PREFERENCE[role].find((id) =>
    ready.includes(id),
  );
  return preferred ?? ready[0] ?? "";
}

export interface SquadMemberDraft {
  role: SquadRole;
  handle: string;
  /** Empty until a CLI is chosen. Never a runtime the detector does not know. */
  runtimeId: string;
  /** Empty means the selected CLI's own configured default. */
  modelId: string | null;
}

export function membersFor(
  preset: SquadPreset,
  runtimes: RuntimeDetection[] | null,
  configuredDefaultId: string | null = null,
): SquadMemberDraft[] {
  return rosterFor(preset).map((slot) => ({
    ...slot,
    runtimeId: defaultRuntimeFor(slot.role, runtimes, configuredDefaultId),
    modelId: null,
  }));
}

export interface RuntimeChoice {
  runtimeId: string;
  displayName: string;
  /** `Codex CLI — Sign-in required` when it cannot be chosen, the name alone otherwise. */
  label: string;
  /** The short state line beside the name in the per-agent picker. */
  note: string;
  ready: boolean;
  /** True for an executable the machine scan found that no manifest claims. */
  discovered: boolean;
}

/**
 * Every detected CLI, launchable or not.
 *
 * The unlaunchable ones stay in the list and say why: dropping them would leave an
 * installed CLI looking like one FlagForge AI never found, and offering them
 * silently would produce a squad that dies on spawn. Launchable is wider than
 * signed-in — a CLI whose sign-in FlagForge AI cannot confirm still starts, and
 * says so itself (`note`), rather than being locked out of the roster.
 */
export function runtimeChoices(
  runtimes: RuntimeDetection[] | null,
): RuntimeChoice[] {
  return (runtimes ?? []).map((runtime) => ({
    runtimeId: runtime.runtimeId,
    displayName: runtime.displayName,
    label: launchable(runtime)
      ? runtime.displayName
      : `${runtime.displayName} — ${READINESS_LABELS[runtime.readiness]}`,
    note:
      runtime.readiness === "ready"
        ? "Ready"
        : READINESS_LABELS[runtime.readiness],
    ready: launchable(runtime),
    discovered: runtime.discovered,
  }));
}

/**
 * Why one member's chosen CLI cannot launch, spelled out, or null when it can.
 *
 * One function so the row's warning line and the reason Launch refuses are the
 * same sentence rather than two wordings of the same fact.
 */
export function memberRuntimeProblem(
  member: SquadMemberDraft,
  runtimes: RuntimeDetection[] | null,
): string | null {
  if (member.runtimeId === "") {
    return runtimes === null
      ? "Still checking which coding-agent CLIs are ready."
      : `Choose a CLI for ${member.handle}.`;
  }
  if (runtimes === null) {
    return "Still checking which coding-agent CLIs are ready.";
  }
  const detected = runtimes.find(
    (runtime) => runtime.runtimeId === member.runtimeId,
  );
  if (detected === undefined) {
    return `${member.runtimeId} is no longer detected on this machine. Choose another CLI for ${member.handle}.`;
  }
  if (!launchable(detected)) {
    return `${detected.displayName} is not ready to launch. Fix it in Settings, or choose another CLI for ${member.handle}.`;
  }
  return null;
}

/** `3 Claude Code · 2 Codex CLI`, for the summary before launching. */
export function memberSummary(
  members: ReadonlyArray<SquadMemberDraft>,
  runtimes: RuntimeDetection[] | null,
): string {
  const counts = new Map<string, number>();
  for (const member of members) {
    if (member.runtimeId === "") continue;
    counts.set(member.runtimeId, (counts.get(member.runtimeId) ?? 0) + 1);
  }
  const parts = [...counts.entries()].map(([runtimeId, count]) => {
    const detected = (runtimes ?? []).find(
      (runtime) => runtime.runtimeId === runtimeId,
    );
    return `${count} ${detected?.displayName ?? runtimeId}`;
  });
  const unchosen = members.filter((member) => member.runtimeId === "").length;
  if (unchosen > 0) parts.push(`${unchosen} without a CLI`);
  return parts.length === 0 ? "No CLI chosen yet" : parts.join(" · ");
}

/* --- `@` mentions in the mission --- */

/** What a mention token may contain after the `@`. A path, in other words. */
const MENTION_CHARACTER = /[A-Za-z0-9._\-/]/;

/**
 * Whether an `@` at this offset starts a mention rather than sitting inside a
 * word. This is the whole of what keeps `bob@example.com` out of the picker.
 */
function startsMention(text: string, at: number): boolean {
  if (at === 0) return true;
  const before = text[at - 1];
  return /\s/.test(before) || "([{\"'".includes(before);
}

export interface MentionToken {
  /** Offset of the `@`. */
  start: number;
  /** Offset just past the token, so `[start, end)` is what accepting replaces. */
  end: number;
  /** What has been typed after the `@`. Empty for a `@` on its own. */
  query: string;
}

/**
 * The mention the caret is standing in, or null.
 *
 * A bare `@` with the caret against it is a mention with an empty query — that
 * is what opens the picker on the first keystroke. A `@` with a space after it
 * is not: the caret has left the token, and the operator meant the character.
 */
export function activeMention(text: string, caret: number): MentionToken | null {
  const position = Math.max(0, Math.min(caret, text.length));
  let start = position;
  while (start > 0 && MENTION_CHARACTER.test(text[start - 1])) start -= 1;
  if (start === 0 || text[start - 1] !== "@") return null;

  const at = start - 1;
  if (!startsMention(text, at)) return null;

  let end = position;
  while (end < text.length && MENTION_CHARACTER.test(text[end])) end += 1;
  return { start: at, end, query: text.slice(start, end) };
}

/**
 * Puts an accepted path into the mission, with the caret past it.
 *
 * The path is written into the text itself rather than held beside it as a
 * reference, because the mission is handed to the agents verbatim — a mention
 * that only existed in wizard state would reach them as the half-typed prefix.
 */
export function applyMention(
  text: string,
  token: MentionToken,
  path: string,
): { text: string; caret: number } {
  const rest = text.slice(token.end);
  // One trailing space unless the next character already separates the token,
  // including at the end of the mission: without it the next word typed joins
  // the path and the mention stops being one.
  const separator = /^\s/.test(rest) ? "" : " ";
  // A path with a space in it is quoted, or the space ends the token and the
  // mention silently becomes its first word.
  const rendered = /\s/.test(path) ? `"${path}"` : path;
  const inserted = `@${rendered}${separator}`;
  return {
    text: `${text.slice(0, token.start)}${inserted}${rest}`,
    caret: token.start + inserted.length,
  };
}

/**
 * Punctuation that ends the sentence rather than the path.
 *
 * `.` and `-` are inside paths often enough to belong to the token, so the
 * scanner takes them — and then `@src/cart.js.` at the end of an ordinary
 * sentence tokenised as `src/cart.js.`, which matches nothing that was ever
 * attached, so launch was refused over a path the operator never typed. A path
 * does not end in either character; a directory mention does end in `/`, which
 * is why that one is left alone.
 */
function trimSentencePunctuation(token: string): string {
  let end = token.length;
  while (end > 0 && (token[end - 1] === "." || token[end - 1] === "-")) end -= 1;
  return token.slice(0, end);
}

/** Every `@token` in the text, without the `@`, in the order they appear. */
export function mentionTokens(text: string): string[] {
  const tokens: string[] = [];
  for (let index = 0; index < text.length; index += 1) {
    if (text[index] !== "@" || !startsMention(text, index)) continue;
    // A quoted mention is how a path containing a space stays one token.
    // Unquoted, `@My Folder/brief.md` tokenised as `My` and the chip vanished
    // while the agents were handed half a path.
    if (text[index + 1] === '"') {
      const close = text.indexOf('"', index + 2);
      if (close > index + 2) {
        tokens.push(text.slice(index + 2, close));
        index = close;
        continue;
      }
    }
    let end = index + 1;
    while (end < text.length && MENTION_CHARACTER.test(text[end])) end += 1;
    // A bare `@` is a character the operator typed, not an empty mention.
    if (end > index + 1) {
      const token = trimSentencePunctuation(text.slice(index + 1, end));
      if (token !== "") tokens.push(token);
    }
    index = end - 1;
  }
  return tokens;
}

/**
 * The accepted paths still present in the mission.
 *
 * Editing the text away is how a chip is removed, so the accepted list is
 * filtered by what the text still says rather than trusted on its own.
 */
export function attachedPaths(
  text: string,
  accepted: ReadonlyArray<string>,
): string[] {
  const tokens = new Set(mentionTokens(text));
  return accepted.filter((path) => tokens.has(path));
}

export interface MissionSegment {
  kind: "text" | "mention";
  value: string;
}

/**
 * The mission split into plain text and resolved mentions, for the layer drawn
 * behind the textarea.
 *
 * Only a path the picker resolved becomes a chip. A hand-typed `@src/thing`
 * stays plain text, because a chip is a claim that the path exists and nothing
 * has checked that one.
 */
export function missionSegments(
  text: string,
  accepted: ReadonlyArray<string>,
): MissionSegment[] {
  const resolved = new Set(accepted);
  const segments: MissionSegment[] = [];
  let plain = "";

  for (let index = 0; index < text.length; index += 1) {
    if (text[index] === "@" && startsMention(text, index)) {
      const quoted = text[index + 1] === '"';
      let end = index + 1;
      let token = "";
      if (quoted) {
        const close = text.indexOf('"', index + 2);
        if (close > index + 2) {
          token = text.slice(index + 2, close);
          end = close + 1;
        }
      } else {
        while (end < text.length && MENTION_CHARACTER.test(text[end])) end += 1;
        token = text.slice(index + 1, end);
      }
      if (resolved.has(token)) {
        if (plain !== "") segments.push({ kind: "text", value: plain });
        plain = "";
        segments.push({ kind: "mention", value: text.slice(index, end) });
        index = end - 1;
        continue;
      }
    }
    plain += text[index];
  }

  if (plain !== "") segments.push({ kind: "text", value: plain });
  return segments;
}

/* --- supporting context --- */

/** Enough for a brief; past this the preamble stops being readable. */
/** Mirrors Rust's bounded preamble validation. */
export const MAX_CONTEXT_ITEMS = 40;
export const MAX_SWARM_NAME_CHARS = 72;
export const MAX_MISSION_CHARS = 4_000;

export type ContextItemOutcome =
  | { ok: true; item: SwarmContextItem }
  | { ok: false; reason: string };

const URL_SCHEME = /^[a-z][a-z0-9+.-]*:\/\//i;
/** `git@github.com:owner/repo.git` — a remote, not a folder called `git`. */
const SCP_REMOTE = /^[^\s/@]+@[^\s/@]+:/;
/** `github.com/acme/repo` — a web remote with its scheme omitted. */
const SCHEMELESS_REMOTE = /^(?:[a-z0-9-]+\.)+[a-z]{2,}(?::\d+)?(?:\/|$)/i;
const ABSOLUTE_PATH = /^(\/|~|[A-Za-z]:[\\/])/;

/**
 * What one typed entry is: a path in the project, or a link.
 *
 * A link is kept exactly as typed and handed to the agents as text for their
 * own tools to fetch — FlagForge AI's binary makes no network call, so anything
 * it "resolved" here would be a claim it cannot back.
 */
export function classifyContextItem(value: string): ContextItemOutcome {
  const trimmed = value.trim();
  if (trimmed === "") {
    return {
      ok: false,
      reason: "Add a path inside the project, or a link for the agents to open.",
    };
  }
  if (
    URL_SCHEME.test(trimmed) ||
    /^www\./i.test(trimmed) ||
    SCP_REMOTE.test(trimmed) ||
    SCHEMELESS_REMOTE.test(trimmed)
  ) {
    return { ok: true, item: { kind: "url", value: trimmed } };
  }
  if (ABSOLUTE_PATH.test(trimmed)) {
    return {
      ok: false,
      reason: "Give a path inside the project, not an absolute one.",
    };
  }

  const path = trimmed
    .replace(/\\/g, "/")
    .replace(/^\.\//, "")
    .replace(/\/{2,}/g, "/")
    .replace(/\/+$/, "");
  if (path.split("/").includes("..")) {
    return { ok: false, reason: "That path leaves the project folder." };
  }
  if (path === "") {
    return {
      ok: false,
      reason: "Add a path inside the project, or a link for the agents to open.",
    };
  }
  return { ok: true, item: { kind: "path", value: path } };
}

export function addContextItem(
  items: ReadonlyArray<SwarmContextItem>,
  value: string,
): { items: SwarmContextItem[]; error: string | null } {
  const outcome = classifyContextItem(value);
  if (!outcome.ok) return { items: [...items], error: outcome.reason };
  if (items.length >= MAX_CONTEXT_ITEMS) {
    return {
      items: [...items],
      error: `That is as much supporting context as one mission carries (${MAX_CONTEXT_ITEMS}).`,
    };
  }
  const duplicate = items.some(
    (item) =>
      item.kind === outcome.item.kind && item.value === outcome.item.value,
  );
  if (duplicate) {
    return { items: [...items], error: "That is already in the list." };
  }
  return { items: [...items, outcome.item], error: null };
}

export function removeContextItem(
  items: ReadonlyArray<SwarmContextItem>,
  position: number,
): SwarmContextItem[] {
  return items.filter((_unused, index) => index !== position);
}

/* --- the draft --- */

/**
 * One question per screen, in the order they have to be answered.
 *
 * The folder, the supporting context and the name were one "launch" screen
 * that asked three unrelated questions at once and put the button that spawns
 * five PTYs beside the first field on it. Split, each screen is one decision
 * and the button lives alone on the last.
 */
export type SquadStep =
  | "roster"
  | "mission"
  | "directory"
  | "context"
  | "name";

export const SQUAD_STEPS: ReadonlyArray<SquadStep> = [
  "roster",
  "mission",
  "directory",
  "context",
  "name",
];

export const SQUAD_STEP_LABELS: Record<SquadStep, string> = {
  roster: "Roster",
  mission: "Mission",
  directory: "Directory",
  context: "Context",
  name: "Name",
};

export const SQUAD_STEP_TITLES: Record<SquadStep, string> = {
  roster: "Build your roster",
  mission: "Write the mission",
  directory: "Choose the working folder",
  context: "Add supporting context",
  name: "Name your swarm",
};

export const SQUAD_STEP_LEDES: Record<SquadStep, string> = {
  roster: "Roles are fixed by the preset. Give every agent the CLI it should run.",
  mission: "One brief, shared verbatim with every agent. The coordinator splits it into tasks.",
  directory: "The whole squad works here — every agent starts in this folder, in its own terminal.",
  context: "Attach paths or links for the squad to read alongside the mission.",
  name: "A short name to find this run by in the sidebar and on its boards.",
};

/**
 * Wizard state, deliberately separate from a [`SquadLaunchSpec`]: a
 * half-finished draft is never something that can be launched.
 */
export interface SquadWizardDraft {
  step: SquadStep;
  presetId: string;
  members: SquadMemberDraft[];
  mission: string;
  /** Paths the `@`-picker resolved. Chips are drawn for these and no others. */
  acceptedMentions: string[];
  contextItems: SwarmContextItem[];
  /** Provider permission choice for this run. */
  permissionMode?: SwarmPermissionMode;
  /** The recorded project the squad works in — absolute path plus its id. */
  cwd: string;
  projectId: string;
  name: string;
}

export function emptyDraft(
  project: ProjectRecord | null,
  runtimes: RuntimeDetection[] | null,
  configuredDefaultId: string | null = null,
): SquadWizardDraft {
  return {
    step: "roster",
    presetId: SQUAD_PRESET.id,
    members: membersFor(SQUAD_PRESET, runtimes, configuredDefaultId),
    mission: "",
    acceptedMentions: [],
    contextItems: [],
    permissionMode: "auto",
    cwd: project?.canonicalPath ?? "",
    projectId: project?.id ?? "",
    name: project === null ? "" : project.name,
  };
}

/**
 * Fills in the CLIs once detection finishes.
 *
 * The wizard opens before detection returns, so the roster would otherwise sit
 * on "Choose a CLI" for every role even when both are installed. A member the
 * operator already chose is never overwritten.
 */
export function withDetectedRuntimes(
  draft: SquadWizardDraft,
  runtimes: RuntimeDetection[] | null,
  configuredDefaultId: string | null = null,
): SquadWizardDraft {
  if (runtimes === null) return draft;
  if (draft.members.every((member) => member.runtimeId !== "")) return draft;
  return {
    ...draft,
    members: draft.members.map((member) =>
      member.runtimeId === ""
        ? {
            ...member,
            runtimeId: defaultRuntimeFor(member.role, runtimes, configuredDefaultId),
          }
        : member,
    ),
  };
}

/**
 * Applies a squad size. The roster is rebuilt from the preset's shape, which
 * is what makes a second preset a data change rather than new wiring.
 */
export function withPreset(
  draft: SquadWizardDraft,
  preset: SquadPreset,
  runtimes: RuntimeDetection[] | null,
  configuredDefaultId: string | null = null,
): SquadWizardDraft {
  if (preset.id === draft.presetId) return draft;
  return {
    ...draft,
    presetId: preset.id,
    members: membersFor(preset, runtimes, configuredDefaultId),
  };
}

/** Gives every role the same CLI, which is what most squads want. */
export function setEveryRuntime(
  draft: SquadWizardDraft,
  runtimeId: string,
): SquadWizardDraft {
  return {
    ...draft,
    members: draft.members.map((member) => ({
      ...member,
      runtimeId,
      modelId: member.runtimeId === runtimeId ? member.modelId : null,
    })),
  };
}

/** The selected model shared by the roster, or `undefined` when it differs. */
export function uniformModel(
  members: ReadonlyArray<SquadMemberDraft>,
): string | null | undefined {
  const first = members[0];
  if (first === undefined) return null;
  const modelId = first.modelId;
  return members.every((member) => member.modelId === modelId)
    ? modelId
    : undefined;
}

/** Gives every member the same optional model choice. */
export function setEveryModel(
  draft: SquadWizardDraft,
  modelId: string | null,
): SquadWizardDraft {
  return {
    ...draft,
    members: draft.members.map((member) => ({ ...member, modelId })),
  };
}

/**
 * The CLI the whole roster is on, or null if they are not all on one.
 *
 * Null is the answer for an empty roster too: nothing is not agreement, and a
 * chip highlighted for a squad with no members would be claiming a choice
 * nobody made.
 */
export function uniformRuntime(
  members: ReadonlyArray<SquadMemberDraft>,
): string | null {
  const first = members[0]?.runtimeId;
  if (first === undefined || first === "") return null;
  return members.every((member) => member.runtimeId === first) ? first : null;
}

export function setMemberRuntime(
  draft: SquadWizardDraft,
  handle: string,
  runtimeId: string,
): SquadWizardDraft {
  return {
    ...draft,
    members: draft.members.map((member) =>
      member.handle === handle
        ? {
            ...member,
            runtimeId,
            modelId: member.runtimeId === runtimeId ? member.modelId : null,
          }
        : member,
    ),
  };
}

/** Sets one member's model without affecting the rest of the roster. */
export function setMemberModel(
  draft: SquadWizardDraft,
  handle: string,
  modelId: string | null,
): SquadWizardDraft {
  return {
    ...draft,
    members: draft.members.map((member) =>
      member.handle === handle ? { ...member, modelId } : member,
    ),
  };
}

/**
 * Records the folder the squad will run in.
 *
 * The chips are dropped with the folder, and so are the attached paths: a path
 * that resolved in another project is not a path here, and every one of them is
 * read out to five agents as somewhere in the working directory. Links survive,
 * because a link belongs to no project. The mission text is left exactly as
 * typed — nothing the operator wrote in prose is thrown away by changing folder.
 */
export function withDirectory(
  draft: SquadWizardDraft,
  project: ProjectRecord,
  previousProjectName?: string,
): SquadWizardDraft {
  const untouched =
    draft.name.trim() === "" ||
    (previousProjectName !== undefined && draft.name === previousProjectName);
  const sameProject = draft.projectId === project.id;

  return {
    ...draft,
    cwd: project.canonicalPath,
    projectId: project.id,
    acceptedMentions: sameProject ? draft.acceptedMentions : [],
    contextItems: sameProject
      ? draft.contextItems
      : draft.contextItems.filter((item) => item.kind !== "path"),
    name: untouched ? project.name : draft.name,
  };
}

export function withStep(
  draft: SquadWizardDraft,
  step: SquadStep,
): SquadWizardDraft {
  return { ...draft, step };
}

export function stepAfter(step: SquadStep): SquadStep | null {
  return SQUAD_STEPS[SQUAD_STEPS.indexOf(step) + 1] ?? null;
}

export function stepBefore(step: SquadStep): SquadStep | null {
  const index = SQUAD_STEPS.indexOf(step);
  return index <= 0 ? null : SQUAD_STEPS[index - 1];
}

/* --- validation --- */

export interface SquadIssue {
  step: SquadStep;
  message: string;
}

export interface SquadContext {
  /** Null while detection is still running. */
  runtimes: RuntimeDetection[] | null;
  /**
   * How many of FlagForge AI's sessions are already running, and the ceiling.
   * Null while it is still being read. A squad is five processes at once, and
   * this was the one start control in the app with no capacity gate — Launch
   * stayed fully enabled and the refusal arrived from Rust after the fact.
   */
  capacity?: { live: number; maximum: number } | null;
  /**
   * The project this ProofSwarm workspace is saved against. A squad runs
   * inside it, so a folder outside it is refused here rather than at launch.
   */
  workspaceProject?: ProjectRecord | null;
}

/**
 * Whether `folder` is `root` or lies within it.
 *
 * Compared on path segments, not on text: a plain `startsWith` makes
 * `/repo-old` look like it is inside `/repo`, and a squad started in the wrong
 * checkout is the whole reason this check exists.
 */
export function isWithinProject(folder: string, root: string): boolean {
  const parts = (value: string) => value.replace(/\/+$/, "").split("/");
  const rootParts = parts(root);
  const folderParts = parts(folder);
  return (
    folderParts.length >= rootParts.length &&
    rootParts.every((segment, index) => folderParts[index] === segment)
  );
}

/**
 * Everything that stands between this draft and five running agents, collected
 * in one place so the Continue button and the Launch button agree on why.
 */
export function squadIssues(
  draft: SquadWizardDraft,
  { runtimes, workspaceProject, capacity }: SquadContext,
): SquadIssue[] {
  const issues: SquadIssue[] = [];
  const preset = presetById(draft.presetId);
  const expected = rosterFor(preset);

  if (
    draft.members.length !== expected.length ||
    draft.members.some((member, index) => member.handle !== expected[index].handle)
  ) {
    issues.push({
      step: "roster",
      message: `A ${preset.name} is exactly ${expected.length} agents: ${expected
        .map((slot) => slot.handle)
        .join(", ")}.`,
    });
  }

  // Every agent is one PTY, and Rust refuses to open more than MAX_TERMINALS.
  if (draft.members.length > MAX_TERMINALS) {
    issues.push({
      step: "roster",
      message: `A squad of ${draft.members.length} needs ${draft.members.length} terminals, and FlagForge AI runs at most ${MAX_TERMINALS} at once.`,
    });
  } else if (capacity != null) {
    const free = Math.max(0, capacity.maximum - capacity.live);
    if (draft.members.length > free) {
      issues.push({
        // The last step, where Launch is. Tagged to the roster it blocked the
        // whole wizard from screen one — the operator could not even reach the
        // mission box, and nothing inside the wizard frees a terminal.
        step: "name",
        message:
          free === 0
            ? `All ${capacity.maximum} of FlagForge AI's terminals are in use. Stop some before starting a squad.`
            : `A squad of ${draft.members.length} needs ${draft.members.length} terminals and only ${free} ${free === 1 ? "is" : "are"} free. Stop some before starting it.`,
      });
    }
  }

  for (const member of draft.members) {
    const problem = memberRuntimeProblem(member, runtimes);
    if (problem !== null) issues.push({ step: "roster", message: problem });
  }

  const mission = draft.mission.trim();
  if (mission === "") {
    issues.push({
      step: "mission",
      message: "Write the mission the squad is being started for.",
    });
  } else if (Array.from(mission).length > MAX_MISSION_CHARS) {
    issues.push({
      step: "mission",
      message: `The mission is longer than ${MAX_MISSION_CHARS.toLocaleString()} characters. Shorten it before launching.`,
    });
  } else {
    const accepted = new Set(attachedPaths(mission, draft.acceptedMentions));
    const unresolved = mentionTokens(mission).find((path) => !accepted.has(path));
    if (unresolved !== undefined) {
      issues.push({
        step: "mission",
        message: `@${unresolved} is not attached to the selected project. Pick it again or remove it.`,
      });
    } else {
      // An attachment supplies context, not an instruction. Remove every
      // resolved mention and punctuation before asking whether any words remain.
      const instruction = mission
        .replace(/@(?:"[^"]+"|[A-Za-z0-9._\-/]+)/g, " ")
        .replace(/[^\p{L}\p{N}]+/gu, "");
      if (instruction === "") {
        issues.push({
          step: "mission",
          message: "Tell the squad what to do as well as attaching a path.",
        });
      }
    }
  }

  if (draft.cwd === "" || draft.projectId === "") {
    issues.push({
      step: "directory",
      message: "Choose the folder every agent will work in.",
    });
  } else if (
    workspaceProject != null &&
    !isWithinProject(draft.cwd, workspaceProject.canonicalPath)
  ) {
    // This ProofSwarm is saved against one project. Launching elsewhere would
    // run the agents in a folder the sidebar and the editor never show.
    issues.push({
      step: "directory",
      message: `This ProofSwarm belongs to ${workspaceProject.name}. Choose that folder or one inside it, or open ProofSwarm on the other project.`,
    });
  }
  if (draft.name.trim() === "") {
    issues.push({
      step: "name",
      message: "Name this swarm so you can find it again.",
    });
  } else if (Array.from(draft.name.trim()).length > MAX_SWARM_NAME_CHARS) {
    issues.push({
      step: "name",
      message: `Keep the swarm name to ${MAX_SWARM_NAME_CHARS} characters or fewer.`,
    });
  }

  return issues;
}

/** Issues that block leaving `step`. A later step never blocks an earlier one. */
export function issuesForStep(
  issues: ReadonlyArray<SquadIssue>,
  step: SquadStep,
): SquadIssue[] {
  const limit = SQUAD_STEPS.indexOf(step);
  return issues.filter((issue) => SQUAD_STEPS.indexOf(issue.step) <= limit);
}

export function canLeaveStep(
  draft: SquadWizardDraft,
  context: SquadContext,
): boolean {
  return issuesForStep(squadIssues(draft, context), draft.step).length === 0;
}

/** The one sentence a refused Launch says, or null when it will go through. */
export function launchBlocker(
  draft: SquadWizardDraft,
  context: SquadContext,
): string | null {
  return squadIssues(draft, context)[0]?.message ?? null;
}

/* --- what gets launched --- */

export function toMemberSpecs(
  members: ReadonlyArray<SquadMemberDraft>,
): SquadMemberSpec[] {
  return members.map((member) => ({
    role: member.role,
    runtimeId: member.runtimeId,
    modelId: member.modelId,
  }));
}

/**
 * The payload Rust validates and launches.
 *
 * The handles are left out on purpose: Rust assigns them from the ordered
 * members by role occurrence, exactly as [`rosterFor`] does, so there is one
 * rule for what an agent is called rather than two that can drift.
 */
export function toLaunchSpec(draft: SquadWizardDraft): SquadLaunchSpec {
  return {
    name: draft.name.trim(),
    cwd: draft.cwd,
    // Verbatim but for the edges: the agents are given what was written, and
    // any `@path` in it is already a real project path the picker resolved.
    mission: draft.mission.trim(),
    contextItems: draft.contextItems,
    permissionMode: draft.permissionMode ?? "auto",
    members: toMemberSpecs(draft.members),
  };
}
