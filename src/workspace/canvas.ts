/**
 * A pan-and-zoom board of notes, as plain values.
 *
 * The canvas is small on purpose — it is a place to park what you are thinking
 * while agents work, not a diagramming tool. What it does have to get right is
 * the arithmetic: zooming towards the pointer, and turning a screen position
 * into a board position, are the two things that feel wrong immediately if
 * they are even slightly off, so they are here and tested rather than inlined
 * into a mousemove handler.
 */

export interface CanvasNote {
  id: string;
  /** Board coordinates, not screen ones. */
  x: number;
  y: number;
  text: string;
}

export interface CanvasView {
  /** Board coordinate currently at the viewport's top-left. */
  panX: number;
  panY: number;
  scale: number;
}

export const MIN_SCALE = 0.25;
export const MAX_SCALE = 3;

export function defaultView(): CanvasView {
  return { panX: 0, panY: 0, scale: 1 };
}

export function clampScale(scale: number): number {
  if (!Number.isFinite(scale)) return 1;
  return Math.min(MAX_SCALE, Math.max(MIN_SCALE, scale));
}

/** Screen position (relative to the viewport) to board position. */
export function toBoard(
  view: CanvasView,
  screenX: number,
  screenY: number,
): { x: number; y: number } {
  return {
    x: view.panX + screenX / view.scale,
    y: view.panY + screenY / view.scale,
  };
}

/**
 * Zooms while keeping the board point under the pointer under the pointer.
 *
 * Without this the board slides away from the cursor as you zoom, which is the
 * single most obvious way a canvas can feel broken.
 */
export function zoomAt(
  view: CanvasView,
  screenX: number,
  screenY: number,
  factor: number,
): CanvasView {
  const scale = clampScale(view.scale * factor);
  // Nothing moves if the scale was already at a limit.
  if (scale === view.scale) return view;

  const anchor = toBoard(view, screenX, screenY);
  return {
    scale,
    panX: anchor.x - screenX / scale,
    panY: anchor.y - screenY / scale,
  };
}

/** Dragging the background moves the board under it. */
export function panBy(
  view: CanvasView,
  deltaX: number,
  deltaY: number,
): CanvasView {
  return {
    ...view,
    panX: view.panX - deltaX / view.scale,
    panY: view.panY - deltaY / view.scale,
  };
}

export function addNote(
  notes: readonly CanvasNote[],
  note: CanvasNote,
): CanvasNote[] {
  return [...notes, note];
}

export function moveNote(
  notes: readonly CanvasNote[],
  id: string,
  x: number,
  y: number,
): CanvasNote[] {
  return notes.map((note) => (note.id === id ? { ...note, x, y } : note));
}

export function editNote(
  notes: readonly CanvasNote[],
  id: string,
  text: string,
): CanvasNote[] {
  return notes.map((note) => (note.id === id ? { ...note, text } : note));
}

/** An empty note is a note you decided against, so it leaves on blur. */
export function pruneEmpty(notes: readonly CanvasNote[]): CanvasNote[] {
  return notes.filter((note) => note.text.trim().length > 0);
}

export function removeNote(
  notes: readonly CanvasNote[],
  id: string,
): CanvasNote[] {
  return notes.filter((note) => note.id !== id);
}

const STORAGE_PREFIX = "proofstack.canvas.";

export interface CanvasBoard {
  notes: CanvasNote[];
  view: CanvasView;
}

export function emptyBoard(): CanvasBoard {
  return { notes: [], view: defaultView() };
}

/** Corrupt or foreign data yields an empty board rather than an exception. */
export function parseBoard(raw: string | null | undefined): CanvasBoard {
  if (typeof raw !== "string" || raw.trim() === "") return emptyBoard();
  try {
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null) return emptyBoard();
    const record = parsed as Record<string, unknown>;

    const notes = Array.isArray(record.notes)
      ? record.notes.filter(isNote).slice(0, 500)
      : [];
    const view =
      typeof record.view === "object" && record.view !== null
        ? (record.view as Record<string, unknown>)
        : {};

    return {
      notes,
      view: {
        panX: typeof view.panX === "number" && Number.isFinite(view.panX) ? view.panX : 0,
        panY: typeof view.panY === "number" && Number.isFinite(view.panY) ? view.panY : 0,
        scale: clampScale(typeof view.scale === "number" ? view.scale : 1),
      },
    };
  } catch {
    return emptyBoard();
  }
}

function isNote(value: unknown): value is CanvasNote {
  if (typeof value !== "object" || value === null) return false;
  const record = value as Record<string, unknown>;
  return (
    typeof record.id === "string" &&
    typeof record.text === "string" &&
    typeof record.x === "number" &&
    Number.isFinite(record.x) &&
    typeof record.y === "number" &&
    Number.isFinite(record.y)
  );
}

/** One board per project, so notes stay with the work they are about. */
export function boardKey(projectId: string): string {
  return `${STORAGE_PREFIX}${projectId}`;
}
