import assert from "node:assert/strict";
import { test } from "node:test";
import { findFileLinks, projectRelativePath } from "./terminalLinks.ts";

test("a printed path is found, with its position when it has one", () => {
  const line = "  Edited src/workspace/files.ts:42:7 successfully";
  const [link] = findFileLinks(line);

  assert.equal(link.path, "src/workspace/files.ts");
  assert.equal(link.line, 42);
  assert.equal(link.column, 7);
  assert.equal(line.slice(link.start, link.end), "src/workspace/files.ts:42:7");
});

test("several paths on one line are all found", () => {
  const links = findFileLinks("moved src/a.ts -> src-tauri/src/lib.rs");
  assert.deepEqual(
    links.map((link) => link.path),
    ["src/a.ts", "src-tauri/src/lib.rs"],
  );
});

test("punctuation around a path is not part of it", () => {
  for (const [line, expected] of [
    ['see "src/App.tsx", then stop', "src/App.tsx"],
    ["(src/App.tsx)", "src/App.tsx"],
    ["updated src/App.tsx.", "src/App.tsx"],
    ["[src/App.tsx]", "src/App.tsx"],
    ["`src/App.tsx`", "src/App.tsx"],
  ] as const) {
    const [link] = findFileLinks(line);
    assert.equal(link?.path, expected, line);
  }
});

test("things that merely look path-shaped are left as text", () => {
  for (const line of [
    "installed version 1.2.3",
    "see e.g. the docs",
    "https://example.com/thing.json is a URL",
    "http://localhost:3000/index.html served",
    "a mystery.qqq file",
    "ok.",
    "ratio 3.14",
  ]) {
    assert.deepEqual(findFileLinks(line), [], line);
  }
});

test("a bare filename with a known extension still counts", () => {
  assert.equal(findFileLinks("wrote Cargo.toml").at(0)?.path, "Cargo.toml");
  assert.equal(findFileLinks("see README.md").at(0)?.path, "README.md");
  // A dotfile is a name, not an extension, so it is not matched by suffix.
  assert.deepEqual(findFileLinks("check .gitignore"), []);
});

test("a line number without a column is read as just a line", () => {
  const [link] = findFileLinks("src/lib.rs:9250");
  assert.equal(link.path, "src/lib.rs");
  assert.equal(link.line, 9250);
  assert.equal(link.column, null);
});

test("an absolute path inside the project becomes a relative one", () => {
  const root = "/Users/dev/proofstack";
  assert.equal(
    projectRelativePath("/Users/dev/proofstack/src/App.tsx", root),
    "src/App.tsx",
  );
  assert.equal(projectRelativePath("./src/App.tsx", root), "src/App.tsx");
  assert.equal(projectRelativePath("src/App.tsx", root), "src/App.tsx");
  // A trailing slash on the root must not change the answer.
  assert.equal(
    projectRelativePath("/Users/dev/proofstack/src/App.tsx", `${root}/`),
    "src/App.tsx",
  );
});

test("a path outside the project is not something the editor offers to open", () => {
  const root = "/Users/dev/proofstack";
  for (const outside of [
    "/etc/passwd",
    "/Users/dev/other/src/App.tsx",
    // A sibling whose name merely starts with the root's.
    "/Users/dev/proofstack-old/src/App.tsx",
    "~/notes.md",
    "../escape.ts",
    "src/../../escape.ts",
  ]) {
    assert.equal(projectRelativePath(outside, root), null, outside);
  }
});

test("the tail of a path with a space in it is not linked as another file", () => {
  // `me.md` is a good bare filename, and linking it would open a different
  // file at the project root that the line never mentioned.
  assert.deepEqual(findFileLinks("open my docs/read me.md"), []);
  assert.deepEqual(findFileLinks('wrote "my docs/read me.md"'), []);

  // A bare filename with nothing path-shaped before it still counts.
  assert.deepEqual(
    findFileLinks("see Cargo.toml").map((link) => link.path),
    ["Cargo.toml"],
  );
  assert.deepEqual(
    findFileLinks("edited src/App.tsx and README.md").map((link) => link.path),
    ["src/App.tsx", "README.md"],
  );
});
