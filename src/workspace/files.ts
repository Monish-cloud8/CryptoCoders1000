/**
 * Editor state that has nothing to do with React or Monaco.
 *
 * Which buffers are open, which one is showing, what is unsaved and what a
 * path is called are all decided here as plain values, so the rules can be
 * tested without mounting an editor — and so the component below is left with
 * only the job of drawing them.
 *
 * Paths are project-relative and forward-slashed, matching the only shape Rust
 * accepts. Nothing here builds an absolute path or reaches the filesystem.
 */

import type { DirectoryEntry, FileContent, FileEntryKind } from "../types";

/** Extension to Monaco language id. Anything unlisted opens as plain text. */
const LANGUAGES: Record<string, string> = {
  ts: "typescript",
  tsx: "typescript",
  mts: "typescript",
  cts: "typescript",
  js: "javascript",
  jsx: "javascript",
  mjs: "javascript",
  cjs: "javascript",
  rs: "rust",
  py: "python",
  go: "go",
  rb: "ruby",
  java: "java",
  kt: "kotlin",
  swift: "swift",
  c: "c",
  h: "c",
  cc: "cpp",
  cpp: "cpp",
  hpp: "cpp",
  cs: "csharp",
  php: "php",
  sh: "shell",
  bash: "shell",
  zsh: "shell",
  fish: "shell",
  sql: "sql",
  html: "html",
  htm: "html",
  css: "css",
  scss: "scss",
  less: "less",
  json: "json",
  jsonc: "json",
  yaml: "yaml",
  yml: "yaml",
  toml: "ini",
  ini: "ini",
  cfg: "ini",
  md: "markdown",
  markdown: "markdown",
  xml: "xml",
  svg: "xml",
  graphql: "graphql",
  gql: "graphql",
  dockerfile: "dockerfile",
  lua: "lua",
  r: "r",
  dart: "dart",
  vue: "html",
  svelte: "html",
};

/** Files with no extension whose name alone identifies the language. */
const NAMED_LANGUAGES: Record<string, string> = {
  dockerfile: "dockerfile",
  makefile: "shell",
  gemfile: "ruby",
  rakefile: "ruby",
  procfile: "shell",
  ".gitignore": "plaintext",
  ".env": "shell",
};

export function fileName(path: string): string {
  const parts = path.split("/").filter((part) => part.length > 0);
  return parts[parts.length - 1] ?? "";
}

/** "" for anything at the project root, which is what Rust expects for it. */
export function parentPath(path: string): string {
  const parts = path.split("/").filter((part) => part.length > 0);
  return parts.slice(0, -1).join("/");
}

export function joinPath(directory: string, name: string): string {
  const base = directory.replace(/\/+$/, "");
  return base.length === 0 ? name : `${base}/${name}`;
}

export function editorLanguage(path: string): string {
  const name = fileName(path).toLowerCase();
  const named = NAMED_LANGUAGES[name];
  if (named !== undefined) return named;

  // A dotfile like `.eslintrc` has no extension in the sense that matters: the
  // part after the leading dot is the whole name, not a suffix.
  const dot = name.lastIndexOf(".");
  if (dot <= 0) return "plaintext";
  return LANGUAGES[name.slice(dot + 1)] ?? "plaintext";
}

/**
 * One open buffer.
 *
 * `saved` is what the file held when it was read or last written; `text` is
 * what is in the editor now. Dirty is the comparison of the two rather than a
 * flag somebody has to remember to clear, so undoing back to the original
 * correctly stops reporting the buffer as unsaved.
 */
export interface EditorTab {
  path: string;
  saved: string;
  text: string;
  /** From the last read or write. Sent back on save as the clobber guard. */
  modifiedAt: number | null;
  revision: string;
}

export interface EditorState {
  tabs: EditorTab[];
  /** Null only when nothing is open. */
  activePath: string | null;
}

export function emptyEditor(): EditorState {
  return { tabs: [], activePath: null };
}

export function isDirty(tab: EditorTab): boolean {
  return tab.text !== tab.saved;
}

export function dirtyPaths(state: EditorState): string[] {
  return state.tabs.filter(isDirty).map((tab) => tab.path);
}

export function activeTab(state: EditorState): EditorTab | null {
  if (state.activePath === null) return null;
  return state.tabs.find((tab) => tab.path === state.activePath) ?? null;
}

/** Rust's wording when the save guard refuses a write over an agent's edit. */
export function isStaleFileError(message: string): boolean {
  return message.includes("changed on disk since you opened it");
}

/**
 * Takes on what is now on disk, unsaved edits and all.
 *
 * `openFile` deliberately refuses to overwrite a dirty buffer, which is right
 * for reopening but leaves no way out once a save has been refused for being
 * stale. This is that way out, and it is only ever reached from an explicit
 * Reload the user asked for.
 */
export function reloadFile(state: EditorState, file: FileContent): EditorState {
  if (!state.tabs.some((tab) => tab.path === file.path)) return state;
  return {
    tabs: state.tabs.map((tab) =>
      tab.path === file.path
        ? {
            path: tab.path,
            saved: file.text,
            text: file.text,
            modifiedAt: file.modifiedAt,
            revision: file.revision,
          }
        : tab,
    ),
    activePath: file.path,
  };
}

/**
 * Opens a file, or focuses it when it is already open.
 *
 * Reopening never discards unsaved work: an existing tab keeps its edits and is
 * simply brought to the front. Only a tab with nothing unsaved takes on the
 * newly read content, which is what makes reopening a file an agent just
 * rewrote show the new version.
 */
export function openFile(state: EditorState, file: FileContent): EditorState {
  const existing = state.tabs.find((tab) => tab.path === file.path);
  if (existing === undefined) {
    return {
      tabs: [
        ...state.tabs,
        {
          path: file.path,
          saved: file.text,
          text: file.text,
          modifiedAt: file.modifiedAt,
          revision: file.revision,
        },
      ],
      activePath: file.path,
    };
  }

  return {
    tabs: state.tabs.map((tab) =>
      tab.path === file.path && !isDirty(tab)
        ? {
            path: tab.path,
            saved: file.text,
            text: file.text,
            modifiedAt: file.modifiedAt,
            revision: file.revision,
          }
        : tab,
    ),
    activePath: file.path,
  };
}

export function focusTab(state: EditorState, path: string): EditorState {
  if (!state.tabs.some((tab) => tab.path === path)) return state;
  return { ...state, activePath: path };
}

export function editTab(
  state: EditorState,
  path: string,
  text: string,
): EditorState {
  return {
    ...state,
    tabs: state.tabs.map((tab) => (tab.path === path ? { ...tab, text } : tab)),
  };
}

/** Records a successful save, so the buffer stops reading as dirty. */
export function markSaved(state: EditorState, file: FileContent): EditorState {
  return {
    ...state,
    tabs: state.tabs.map((tab) =>
      tab.path === file.path
        ? { ...tab, saved: file.text, modifiedAt: file.modifiedAt, revision: file.revision }
        : tab,
    ),
  };
}

/**
 * Closes a tab and hands focus to its neighbour.
 *
 * Focus moves to the tab on the left, or the new first tab, so closing several
 * in a row never leaves the editor blank while tabs are still open.
 */
export function closeTab(state: EditorState, path: string): EditorState {
  const index = state.tabs.findIndex((tab) => tab.path === path);
  if (index === -1) return state;

  const tabs = state.tabs.filter((tab) => tab.path !== path);
  if (state.activePath !== path) return { ...state, tabs };
  if (tabs.length === 0) return { tabs, activePath: null };

  const neighbour = tabs[Math.max(0, index - 1)];
  return { tabs, activePath: neighbour?.path ?? null };
}

/**
 * Forgets a file that is gone from disk.
 *
 * Used after a delete or rename: the buffer no longer describes anything, and
 * keeping it open would offer to save a file back into existence.
 */
export function forgetPath(state: EditorState, path: string): EditorState {
  const closed = closeTab(state, path);
  return {
    ...closed,
    tabs: closed.tabs.filter((tab) => tab.path !== path),
  };
}

/**
 * Which folders the tree shows expanded, given one that was just toggled.
 *
 * Collapsing a folder also collapses everything under it, so reopening a large
 * folder does not restore a tree that was expanded twenty levels deep.
 */
export function toggleExpanded(
  expanded: ReadonlySet<string>,
  path: string,
): Set<string> {
  const next = new Set(expanded);
  if (!next.delete(path)) {
    next.add(path);
    return next;
  }
  for (const entry of expanded) {
    if (entry.startsWith(`${path}/`)) next.delete(entry);
  }
  return next;
}

/** One visible line of the tree, already indented and ordered. */
export interface TreeRow {
  path: string;
  name: string;
  kind: FileEntryKind;
  depth: number;
  /** Meaningful for folders only. */
  expanded: boolean;
}

/**
 * Turns the folders that have been loaded so far into the rows to draw.
 *
 * The tree loads a level at a time, so an expanded folder whose listing has
 * not arrived yet simply contributes no children — it is drawn expanded and
 * empty rather than the whole tree waiting for it. Ordering is whatever Rust
 * returned, which is already folders-first and case-insensitive by name.
 */
export function flattenTree(
  listings: ReadonlyMap<string, readonly DirectoryEntry[]>,
  expanded: ReadonlySet<string>,
): TreeRow[] {
  const rows: TreeRow[] = [];

  const walk = (directory: string, depth: number): void => {
    for (const entry of listings.get(directory) ?? []) {
      const isOpen = entry.kind === "directory" && expanded.has(entry.path);
      rows.push({
        path: entry.path,
        name: entry.name,
        kind: entry.kind,
        depth,
        expanded: isOpen,
      });
      if (isOpen) walk(entry.path, depth + 1);
    }
  };

  walk("", 0);
  return rows;
}

/** Every folder that has to be open for `path` to be visible in the tree. */
export function ancestorsOf(path: string): string[] {
  const parts = path.split("/").filter((part) => part.length > 0);
  const ancestors: string[] = [];
  for (let index = 1; index < parts.length; index += 1) {
    ancestors.push(parts.slice(0, index).join("/"));
  }
  return ancestors;
}
