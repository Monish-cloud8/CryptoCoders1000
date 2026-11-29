/**
 * The command palette's matching and ranking.
 *
 * Kept as plain values so the thing that decides what "wk" should find can be
 * tested directly. The ranking rules exist because a palette that returns the
 * right answer third is a palette people stop using: a prefix beats a word
 * boundary, which beats a scattered subsequence, and ties go to whatever the
 * caller listed first.
 */

export type PaletteGroup = "workspace" | "pane" | "action" | "preset";

export interface PaletteCommand {
  id: string;
  title: string;
  /** Shown to the right — a workspace name, a runtime, a shortcut. */
  detail: string | null;
  group: PaletteGroup;
  /** Extra words that should match without being displayed. */
  keywords?: string[];
  run: () => void;
}

export const GROUP_LABELS: Record<PaletteGroup, string> = {
  workspace: "Workspaces",
  pane: "Panes",
  preset: "Presets",
  action: "Actions",
};

/** Ordering of the sections themselves, best-guess-first. */
const GROUP_ORDER: ReadonlyArray<PaletteGroup> = [
  "workspace",
  "pane",
  "preset",
  "action",
];

interface Scored {
  command: PaletteCommand;
  score: number;
  order: number;
}

/**
 * How well `query` matches `text`, or null for no match.
 *
 * Higher is better. The three tiers are deliberate and far apart, so a scatter
 * match can never outrank a prefix no matter how short the string.
 */
export function matchScore(text: string, query: string): number | null {
  if (query.length === 0) return 0;
  const haystack = text.toLowerCase();
  const needle = query.toLowerCase();

  if (haystack.startsWith(needle)) return 1_000 - haystack.length;

  const at = haystack.indexOf(needle);
  if (at !== -1) {
    // A match at a word boundary reads as intentional; mid-word is weaker.
    const boundary = at === 0 || /[\s\-_/.]/.test(haystack[at - 1] ?? "");
    return (boundary ? 700 : 400) - at - haystack.length / 100;
  }

  // Every character in order, anywhere. Cheapest match, and scored by how
  // tightly packed the hits are so "wsp" prefers "workspace" to "was pruned".
  let index = 0;
  let first = -1;
  let last = -1;
  for (let cursor = 0; cursor < haystack.length; cursor += 1) {
    if (haystack[cursor] !== needle[index]) continue;
    if (first === -1) first = cursor;
    last = cursor;
    index += 1;
    if (index === needle.length) break;
  }
  if (index < needle.length) return null;

  const spread = last - first + 1;
  return 200 - spread;
}

/** The best score across a command's title, detail and hidden keywords. */
function scoreCommand(command: PaletteCommand, query: string): number | null {
  const candidates = [
    command.title,
    command.detail ?? "",
    ...(command.keywords ?? []),
  ];

  let best: number | null = null;
  for (const [index, candidate] of candidates.entries()) {
    const score = matchScore(candidate, query);
    if (score === null) continue;
    // The title is what is being read, so a match there outranks the same
    // match in a subtitle or a hidden keyword.
    const adjusted = index === 0 ? score : score - 50;
    if (best === null || adjusted > best) best = adjusted;
  }
  return best;
}

/**
 * Commands matching `query`, best first, capped.
 *
 * An empty query is not "no results" — it is the palette's front page, so it
 * returns everything in the order the caller gave, which is already grouped
 * most-useful-first.
 */
export function filterCommands(
  commands: readonly PaletteCommand[],
  query: string,
  limit = 40,
): PaletteCommand[] {
  const trimmed = query.trim();
  if (trimmed.length === 0) return [...commands].slice(0, limit);

  const scored: Scored[] = [];
  for (const [order, command] of commands.entries()) {
    const score = scoreCommand(command, trimmed);
    if (score === null) continue;
    scored.push({ command, score, order });
  }

  scored.sort((left, right) =>
    right.score === left.score
      ? left.order - right.order
      : right.score - left.score,
  );
  return scored.slice(0, limit).map((entry) => entry.command);
}

/** Section headings for a result list, in a stable order. */
export function groupCommands(
  commands: readonly PaletteCommand[],
): Array<{ group: PaletteGroup; commands: PaletteCommand[] }> {
  const sections: Array<{ group: PaletteGroup; commands: PaletteCommand[] }> =
    [];
  for (const group of GROUP_ORDER) {
    const members = commands.filter((command) => command.group === group);
    if (members.length > 0) sections.push({ group, commands: members });
  }
  return sections;
}

/** Wraps at both ends, so ↓ from the last row returns to the first. */
export function moveSelection(
  count: number,
  current: number,
  delta: number,
): number {
  if (count === 0) return 0;
  return (current + delta + count) % count;
}
