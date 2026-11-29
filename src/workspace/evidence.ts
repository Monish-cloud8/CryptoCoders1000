/** Rows the evidence surface renders for one file's unified patch. */
export type DiffRow =
  | { kind: "context" | "add" | "del"; oldLine: number | null; newLine: number | null; text: string }
  | { kind: "gap"; lines: number }
  | { kind: "note"; text: string };

/**
 * Turns one file's unified patch into renderable rows. Hunks arrive with the
 * unchanged regions already collapsed; the gap rows make that collapse
 * legible instead of silent.
 */
export function patchRows(patch: string): DiffRow[] {
  const rows: DiffRow[] = [];
  let oldLine = 0;
  let newLine = 0;
  let previousHunkEnd: number | null = null;
  let inHunk = false;

  for (const line of patch.split("\n")) {
    const hunk = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/.exec(line);
    if (hunk !== null) {
      const oldStart = Number(hunk[1]);
      oldLine = oldStart;
      newLine = Number(hunk[3]);
      const gap =
        previousHunkEnd === null ? oldStart - 1 : oldStart - previousHunkEnd;
      if (gap > 0) rows.push({ kind: "gap", lines: gap });
      previousHunkEnd = oldStart + Number(hunk[2] ?? "1");
      inHunk = true;
      continue;
    }
    if (!inHunk) continue; // File headers: the surface renders its own.
    if (line.startsWith("+")) {
      rows.push({ kind: "add", oldLine: null, newLine, text: line.slice(1) });
      newLine += 1;
    } else if (line.startsWith("-")) {
      rows.push({ kind: "del", oldLine, newLine: null, text: line.slice(1) });
      oldLine += 1;
    } else if (line.startsWith(" ")) {
      rows.push({ kind: "context", oldLine, newLine, text: line.slice(1) });
      oldLine += 1;
      newLine += 1;
    } else if (line.startsWith("\\")) {
      rows.push({ kind: "note", text: "No newline at end of file" });
    }
    // Anything else (a trailing empty split artifact) is nothing to render.
  }
  return rows;
}

/** "3 files · +120 −41", built once so every surface words it identically. */
export function diffHeadline(
  files: number,
  additions: number,
  deletions: number,
): string {
  const noun = files === 1 ? "file" : "files";
  return `${files} ${noun} · +${additions} −${deletions}`;
}

/** "just now", "42s ago", "5m ago", "2h ago", "3d ago". */
export function relativeAge(nowMs: number, atSeconds: number): string {
  const seconds = Math.max(0, Math.floor(nowMs / 1000) - atSeconds);
  if (seconds < 5) return "just now";
  if (seconds < 60) return `${seconds}s ago`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m ago`;
  if (seconds < 86400) return `${Math.floor(seconds / 3600)}h ago`;
  return `${Math.floor(seconds / 86400)}d ago`;
}

/** "12s", "4m 12s", "2h 05m". */
export function formatDuration(seconds: number): string {
  if (seconds < 60) return `${seconds}s`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m ${String(seconds % 60).padStart(2, "0")}s`;
  return `${Math.floor(seconds / 3600)}h ${String(Math.floor((seconds % 3600) / 60)).padStart(2, "0")}m`;
}

/**
 * How long the run that started at each checkpoint lasted, keyed by index of
 * a newest-first list: the gap to the next newer checkpoint, and for the
 * newest, the gap to now.
 */
export function runDurations(
  checkpoints: ReadonlyArray<{ at: number }>,
  nowMs: number,
): number[] {
  return checkpoints.map((checkpoint, index) =>
    Math.max(
      0,
      (index === 0
        ? Math.floor(nowMs / 1000)
        : checkpoints[index - 1].at) - checkpoint.at,
    ),
  );
}

/** The label without the stamp, for reading. */
export function checkpointTitle(subject: string): string {
  return subject.startsWith("Checkpoint — ")
    ? subject.slice("Checkpoint — ".length)
    : subject;
}
