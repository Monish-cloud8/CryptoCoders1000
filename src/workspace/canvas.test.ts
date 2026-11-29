import assert from "node:assert/strict";
import { test } from "node:test";
import {
  MAX_SCALE,
  MIN_SCALE,
  addNote,
  clampScale,
  defaultView,
  editNote,
  emptyBoard,
  moveNote,
  panBy,
  parseBoard,
  pruneEmpty,
  removeNote,
  toBoard,
  zoomAt,
} from "./canvas.ts";

test("zooming keeps the point under the pointer where it was", () => {
  const view = { panX: 100, panY: 50, scale: 1 };
  const before = toBoard(view, 300, 200);

  const zoomed = zoomAt(view, 300, 200, 1.5);
  const after = toBoard(zoomed, 300, 200);

  assert.equal(zoomed.scale, 1.5);
  // The board point under the cursor is unchanged, which is what makes
  // zooming feel anchored rather than sliding away.
  assert.ok(Math.abs(after.x - before.x) < 1e-9);
  assert.ok(Math.abs(after.y - before.y) < 1e-9);
});

test("zoom stops at its limits instead of running away", () => {
  assert.equal(clampScale(1000), MAX_SCALE);
  assert.equal(clampScale(0.001), MIN_SCALE);
  assert.equal(clampScale(Number.NaN), 1);

  const zoomedOut = zoomAt({ panX: 0, panY: 0, scale: MIN_SCALE }, 10, 10, 0.5);
  // Already at the limit: nothing moves at all, including the pan.
  assert.deepEqual(zoomedOut, { panX: 0, panY: 0, scale: MIN_SCALE });
});

test("panning moves the board by screen distance, scaled", () => {
  const panned = panBy({ panX: 0, panY: 0, scale: 2 }, 100, 50);
  // Dragging 100 screen pixels at 2× covers 50 board units.
  assert.equal(panned.panX, -50);
  assert.equal(panned.panY, -25);
});

test("notes are added, moved, edited and removed as plain values", () => {
  let notes = addNote([], { id: "a", x: 10, y: 20, text: "first" });
  notes = addNote(notes, { id: "b", x: 0, y: 0, text: "second" });

  notes = moveNote(notes, "a", 99, 98);
  assert.deepEqual(notes[0], { id: "a", x: 99, y: 98, text: "first" });
  assert.deepEqual(notes[1], { id: "b", x: 0, y: 0, text: "second" });

  notes = editNote(notes, "b", "changed");
  assert.equal(notes[1].text, "changed");

  assert.deepEqual(removeNote(notes, "a").map((note) => note.id), ["b"]);
});

test("a note you never typed into does not stay on the board", () => {
  const notes = [
    { id: "a", x: 0, y: 0, text: "kept" },
    { id: "b", x: 0, y: 0, text: "   " },
    { id: "c", x: 0, y: 0, text: "" },
  ];
  assert.deepEqual(pruneEmpty(notes).map((note) => note.id), ["a"]);
});

test("a board survives a round trip and corrupt data does not break it", () => {
  const board = {
    notes: [{ id: "a", x: 5, y: 6, text: "note" }],
    view: { panX: 12, panY: 13, scale: 1.25 },
  };
  assert.deepEqual(parseBoard(JSON.stringify(board)), board);

  for (const bad of [null, undefined, "", "   ", "{not json", "[]", "42"]) {
    assert.deepEqual(parseBoard(bad), emptyBoard(), String(bad));
  }

  // Entries that are not notes are dropped rather than rendered as holes.
  const mixed = parseBoard(
    JSON.stringify({
      notes: [{ id: "a", x: 1, y: 2, text: "ok" }, { id: "b" }, null, 7],
      view: { panX: "nope", scale: 99 },
    }),
  );
  assert.deepEqual(mixed.notes.map((note) => note.id), ["a"]);
  assert.equal(mixed.view.panX, 0);
  assert.equal(mixed.view.scale, MAX_SCALE);
});

test("the default view is the origin at one to one", () => {
  assert.deepEqual(defaultView(), { panX: 0, panY: 0, scale: 1 });
});
