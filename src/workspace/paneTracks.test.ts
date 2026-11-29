import assert from "node:assert/strict";
import { test } from "node:test";
import {
  evenTracks,
  lastPaneColumnSpan,
  normalizeTracks,
  resizePaneTracks,
  seams,
  trackTemplate,
} from "./paneTracks.ts";

test("a grid with no saved sizes is an even split", () => {
  assert.deepEqual(evenTracks(4), [0.25, 0.25, 0.25, 0.25]);
  assert.equal(trackTemplate(evenTracks(2)), "minmax(0, 0.5fr) minmax(0, 0.5fr)");
});

test("the last pane fills a partial final row", () => {
  assert.equal(lastPaneColumnSpan(7, 4), 2);
  assert.equal(lastPaneColumnSpan(5, 4), 4);
  assert.equal(lastPaneColumnSpan(8, 4), 1);
});

test("sizes saved for a differently shaped grid are discarded", () => {
  // The workspace was 3 columns wide when these were stored and is 2 now.
  assert.deepEqual(normalizeTracks([0.5, 0.3, 0.2], 2), [0.5, 0.5]);
});

test("corrupt sizes fall back rather than drawing a broken grid", () => {
  assert.deepEqual(normalizeTracks(null, 2), [0.5, 0.5]);
  assert.deepEqual(normalizeTracks([0.5, "wide"], 2), [0.5, 0.5]);
  assert.deepEqual(normalizeTracks([1.4, -0.4], 2), [0.5, 0.5]);
});

test("dragging a seam moves one axis and keeps it summing to one", () => {
  const moved = resizePaneTracks(
    { columns: [0.5, 0.5], rows: [0.5, 0.5] },
    "columns",
    0,
    0.1,
  );
  assert.deepEqual(moved.columns, [0.6, 0.4]);
  assert.deepEqual(moved.rows, [0.5, 0.5]);
  assert.equal(
    moved.columns.reduce((total, fraction) => total + fraction, 0),
    1,
  );
});

test("a seam cannot be dragged past the minimum track", () => {
  const squeezed = resizePaneTracks(
    { columns: [0.5, 0.5], rows: [0.5, 0.5] },
    "columns",
    0,
    5,
  );
  assert.ok(squeezed.columns[1] >= 0.13, `${squeezed.columns[1]} left`);
});

test("one seam sits between each pair of tracks, at their boundary", () => {
  assert.deepEqual(seams([1]), []);
  assert.deepEqual(seams([0.5, 0.5]), [0.5]);
  assert.deepEqual(seams([0.25, 0.5, 0.25]), [0.25, 0.75]);
});
