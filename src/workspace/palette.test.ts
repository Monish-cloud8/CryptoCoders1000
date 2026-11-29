import assert from "node:assert/strict";
import { test } from "node:test";
import {
  filterCommands,
  groupCommands,
  matchScore,
  moveSelection,
  type PaletteCommand,
} from "./palette.ts";

function command(
  id: string,
  title: string,
  group: PaletteCommand["group"] = "action",
  detail: string | null = null,
  keywords?: string[],
): PaletteCommand {
  return { id, title, detail, group, keywords, run: () => undefined };
}

test("a prefix always beats a word-boundary match, which beats a scatter", () => {
  const prefix = matchScore("checkout rewrite", "check")!;
  const boundary = matchScore("the checkout job", "check")!;
  const scatter = matchScore("cache heap peck", "check")!;

  assert.ok(prefix > boundary, `${prefix} should beat ${boundary}`);
  assert.ok(boundary > scatter, `${boundary} should beat ${scatter}`);
  assert.equal(matchScore("nothing here", "zzz"), null);
});

test("a shorter title wins when both are prefixes", () => {
  const short = matchScore("plan", "pl")!;
  const long = matchScore("planning the whole quarter", "pl")!;
  assert.ok(short > long);
});

test("a tightly packed scatter beats a scattered one", () => {
  const tight = matchScore("workspace", "wsp")!;
  const loose = matchScore("was slowly pruned", "wsp")!;
  assert.ok(tight > loose, `${tight} should beat ${loose}`);
});

test("an empty query is the front page, not an empty result", () => {
  const commands = [command("a", "Alpha"), command("b", "Beta")];
  assert.deepEqual(
    filterCommands(commands, "  ").map((entry) => entry.id),
    ["a", "b"],
  );
});

test("matching searches the detail and hidden keywords too", () => {
  const commands = [
    command("a", "Open workspace", "workspace", "checkout rewrite"),
    command("b", "Settings", "action", null, ["preferences", "sound"]),
  ];

  assert.deepEqual(
    filterCommands(commands, "checkout").map((entry) => entry.id),
    ["a"],
  );
  assert.deepEqual(
    filterCommands(commands, "sound").map((entry) => entry.id),
    ["b"],
  );
});

test("a title match outranks the same match in a subtitle", () => {
  const commands = [
    command("subtitle", "Something else", "action", "deploy"),
    command("title", "Deploy", "action", "something else"),
  ];
  assert.equal(filterCommands(commands, "deploy")[0].id, "title");
});

test("ties keep the order the caller gave", () => {
  const commands = [
    command("first", "Same name"),
    command("second", "Same name"),
  ];
  assert.deepEqual(
    filterCommands(commands, "same").map((entry) => entry.id),
    ["first", "second"],
  );
});

test("results are capped so the list stays navigable", () => {
  const commands = Array.from({ length: 100 }, (_, index) =>
    command(`c${index}`, `Command ${index}`),
  );
  assert.equal(filterCommands(commands, "command", 10).length, 10);
  assert.equal(filterCommands(commands, "", 10).length, 10);
});

test("sections appear in a stable order and empty ones are left out", () => {
  const sections = groupCommands([
    command("a", "An action", "action"),
    command("w", "A workspace", "workspace"),
    command("p", "A pane", "pane"),
  ]);

  assert.deepEqual(
    sections.map((section) => section.group),
    ["workspace", "pane", "action"],
  );
});

test("arrow keys wrap at both ends", () => {
  assert.equal(moveSelection(3, 0, 1), 1);
  assert.equal(moveSelection(3, 2, 1), 0);
  assert.equal(moveSelection(3, 0, -1), 2);
  // An empty list has nowhere to move to.
  assert.equal(moveSelection(0, 0, 1), 0);
});
