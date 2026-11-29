/**
 * The mark, generated from one geometry table.
 *
 * Every variant below is emitted from these numbers. Nothing is redrawn by
 * hand, so the satellite that moves here moves in the favicon too.
 *
 *   node assets/brand/build-mark.mjs
 */
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const OUT = dirname(fileURLToPath(import.meta.url));

// --- source geometry, 64x64 viewBox -----------------------------------------
const CONTAINER = { r: 10.5 };
const HUB = { x: 32.0, y: 32.0, r: 7.15 };
const NODES = [
  { x: 32.0, y: 14.7 }, // top
  { x: 47.9, y: 20.6 }, // upper right
  { x: 43.3, y: 44.5 }, // lower right
  { x: 16.1, y: 49.3 }, // lower left
];

const INK = { black: "#0F0E14", white: "#EEEDF2", accent: "#7051FC" };

/** Edges first, so no stroke is ever visible over a fill. */
const edges = (stroke, width) =>
  NODES.map(
    (n) =>
      `  <line x1="${HUB.x}" y1="${HUB.y}" x2="${n.x}" y2="${n.y}" ` +
      `stroke="${stroke}" stroke-width="${width}" stroke-linecap="round"/>`,
  ).join("\n");

const satellites = (fill, r) =>
  NODES.map(
    (n) => `  <circle cx="${n.x}" cy="${n.y}" r="${r}" fill="${fill}"/>`,
  ).join("\n");

const hub = (fill) =>
  `  <circle cx="${HUB.x}" cy="${HUB.y}" r="${HUB.r}" fill="${fill}"/>`;

const svg = (title, body) =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" ` +
  `width="64" height="64" role="img" aria-label="${title}">\n${body}\n</svg>\n`;

const container = (fill) =>
  `  <rect width="64" height="64" rx="${CONTAINER.r}" fill="${fill}"/>`;

// --- variants ---------------------------------------------------------------
const variants = {
  // The default: full mark on the logo's own near-black.
  "tari-mark.svg": svg(
    "Tari",
    [
      container(INK.black),
      edges(INK.white, 1.1),
      satellites(INK.white, 4),
      hub(INK.accent),
    ].join("\n"),
  ),

  // Light surfaces and print.
  "tari-mark-inverse.svg": svg(
    "Tari",
    [
      container("#FFFFFF"),
      edges(INK.black, 1.1),
      satellites(INK.black, 4),
      hub(INK.accent),
    ].join("\n"),
  ),

  // The version that goes inline in UI: inherits text colour, keeps the hub.
  "tari-glyph.svg": svg(
    "Tari",
    [
      edges("currentColor", 1.1),
      satellites("currentColor", 4),
      hub(`var(--accent, ${INK.accent})`),
    ].join("\n"),
  ),

  // 16px and below: the satellites merge, so thicken the edges and shrink them.
  "tari-mono.svg": svg(
    "Tari",
    [edges("currentColor", 1.6), satellites("currentColor", 3.6), hub("currentColor")].join(
      "\n",
    ),
  ),
};

for (const [name, body] of Object.entries(variants)) {
  writeFileSync(join(OUT, name), body);
  console.log(`wrote ${name}`);
}
