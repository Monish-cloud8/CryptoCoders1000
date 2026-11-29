import assert from "node:assert/strict";
import { test } from "node:test";
import {
  ancestorsOf,
  activeTab,
  closeTab,
  dirtyPaths,
  editTab,
  editorLanguage,
  emptyEditor,
  fileName,
  flattenTree,
  forgetPath,
  isDirty,
  isStaleFileError,
  joinPath,
  markSaved,
  openFile,
  parentPath,
  reloadFile,
  toggleExpanded,
} from "./files.ts";
import type { FileContent } from "../types";

function content(path: string, text: string, modifiedAt = 1_000): FileContent {
  return { path, text, bytes: text.length, modifiedAt, revision: `revision-${text}` };
}

test("a path is split without ever becoming absolute", () => {
  assert.equal(fileName("src/workspace/files.ts"), "files.ts");
  assert.equal(fileName("README.md"), "README.md");
  assert.equal(parentPath("src/workspace/files.ts"), "src/workspace");
  assert.equal(parentPath("README.md"), "");
  assert.equal(joinPath("", "README.md"), "README.md");
  assert.equal(joinPath("src", "main.rs"), "src/main.rs");
  assert.equal(joinPath("src/", "main.rs"), "src/main.rs");
});

test("the editor language comes from the name, not a guess", () => {
  assert.equal(editorLanguage("src/App.tsx"), "typescript");
  assert.equal(editorLanguage("src-tauri/src/lib.rs"), "rust");
  assert.equal(editorLanguage("Cargo.toml"), "ini");
  assert.equal(editorLanguage("Dockerfile"), "dockerfile");
  assert.equal(editorLanguage("makefile"), "shell");
  // A dotfile is a name, not an extension.
  assert.equal(editorLanguage(".gitignore"), "plaintext");
  assert.equal(editorLanguage("mystery.qqq"), "plaintext");
  assert.equal(editorLanguage("no-extension"), "plaintext");
});

test("opening a file twice focuses it instead of duplicating a tab", () => {
  let state = openFile(emptyEditor(), content("a.ts", "one"));
  state = openFile(state, content("b.ts", "two"));
  state = openFile(state, content("a.ts", "one"));

  assert.equal(state.tabs.length, 2);
  assert.equal(state.activePath, "a.ts");
});

test("reopening never discards unsaved work, but does refresh a clean tab", () => {
  let state = openFile(emptyEditor(), content("a.ts", "original"));
  state = editTab(state, "a.ts", "my edit");
  state = openFile(state, content("a.ts", "an agent rewrote this"));

  // The edit survives: reopening a dirty buffer must not silently drop it.
  assert.equal(activeTab(state)?.text, "my edit");

  let clean = openFile(emptyEditor(), content("b.ts", "original"));
  clean = openFile(clean, content("b.ts", "an agent rewrote this", 2_000));
  assert.equal(activeTab(clean)?.text, "an agent rewrote this");
  assert.equal(activeTab(clean)?.modifiedAt, 2_000);
});

test("a refused save can be escaped by reloading rather than closing the tab", () => {
  let state = openFile(emptyEditor(), content("a.ts", "original", 1_000));
  state = editTab(state, "a.ts", "my edit");

  // What Rust says when an agent changed the file underneath the buffer.
  const refusal =
    "That file changed on disk since you opened it. Reopen it to see the new version before saving.";
  assert.equal(isStaleFileError(refusal), true);
  assert.equal(isStaleFileError("FlagForge AI does not have permission to write that file."), false);

  // Reopening deliberately keeps the edit, which is why it is no way out.
  const reopened = openFile(state, content("a.ts", "the agent's version", 2_000));
  assert.equal(activeTab(reopened)?.text, "my edit");

  // Reload takes the new version, and the tab is clean and current again.
  const reloaded = reloadFile(state, content("a.ts", "the agent's version", 2_000));
  const tab = activeTab(reloaded);
  assert.equal(tab?.text, "the agent's version");
  assert.equal(isDirty(tab!), false);
  assert.equal(tab?.modifiedAt, 2_000);
  assert.deepEqual(dirtyPaths(reloaded), []);

  // A file that is not open is not opened by a reload.
  assert.deepEqual(reloadFile(emptyEditor(), content("a.ts", "x")), emptyEditor());
});

test("dirty is the comparison, so undoing back to the original clears it", () => {
  let state = openFile(emptyEditor(), content("a.ts", "original"));
  assert.deepEqual(dirtyPaths(state), []);

  state = editTab(state, "a.ts", "changed");
  assert.deepEqual(dirtyPaths(state), ["a.ts"]);

  state = editTab(state, "a.ts", "original");
  assert.deepEqual(dirtyPaths(state), []);
});

test("saving records the new baseline and the new timestamp", () => {
  let state = openFile(emptyEditor(), content("a.ts", "original", 1_000));
  state = editTab(state, "a.ts", "changed");
  state = markSaved(state, content("a.ts", "changed", 2_000));

  const tab = activeTab(state);
  assert.equal(isDirty(tab!), false);
  assert.equal(tab?.modifiedAt, 2_000);
});

test("closing a tab hands focus to a neighbour rather than nothing", () => {
  let state = openFile(emptyEditor(), content("a.ts", ""));
  state = openFile(state, content("b.ts", ""));
  state = openFile(state, content("c.ts", ""));

  state = closeTab(state, "c.ts");
  assert.equal(state.activePath, "b.ts");

  // Closing a tab that is not showing leaves focus where it is.
  state = closeTab(state, "a.ts");
  assert.equal(state.activePath, "b.ts");

  state = closeTab(state, "b.ts");
  assert.equal(state.activePath, null);
  assert.deepEqual(state.tabs, []);
});

test("a deleted file is forgotten instead of offered for saving", () => {
  let state = openFile(emptyEditor(), content("gone.ts", "text"));
  state = editTab(state, "gone.ts", "unsaved work");
  state = forgetPath(state, "gone.ts");

  assert.deepEqual(state.tabs, []);
  assert.equal(state.activePath, null);
});

test("collapsing a folder collapses everything inside it", () => {
  const expanded = new Set(["src", "src/workspace", "src/workspace/deep", "docs"]);

  const collapsed = toggleExpanded(expanded, "src");
  assert.deepEqual([...collapsed].sort(), ["docs"]);

  const reopened = toggleExpanded(collapsed, "src");
  assert.deepEqual([...reopened].sort(), ["docs", "src"]);
});

test("the tree only descends into folders that are open and loaded", () => {
  const listings = new Map([
    [
      "",
      [
        { name: "src", path: "src", kind: "directory" as const, size: null },
        { name: "README.md", path: "README.md", kind: "file" as const, size: 5 },
      ],
    ],
    [
      "src",
      [
        {
          name: "workspace",
          path: "src/workspace",
          kind: "directory" as const,
          size: null,
        },
        { name: "App.tsx", path: "src/App.tsx", kind: "file" as const, size: 9 },
      ],
    ],
  ]);

  assert.deepEqual(
    flattenTree(listings, new Set()).map((row) => [row.path, row.depth]),
    [
      ["src", 0],
      ["README.md", 0],
    ],
  );

  assert.deepEqual(
    flattenTree(listings, new Set(["src"])).map((row) => [row.path, row.depth]),
    [
      ["src", 0],
      ["src/workspace", 1],
      ["src/App.tsx", 1],
      ["README.md", 0],
    ],
  );

  // Expanded but not yet loaded: drawn open and empty, never blocking the rest.
  const pending = flattenTree(listings, new Set(["src", "src/workspace"]));
  assert.equal(pending.find((row) => row.path === "src/workspace")?.expanded, true);
  assert.equal(pending.length, 4);
});

test("revealing a file names every folder that has to be open", () => {
  assert.deepEqual(ancestorsOf("src/workspace/files.ts"), [
    "src",
    "src/workspace",
  ]);
  assert.deepEqual(ancestorsOf("README.md"), []);
});
