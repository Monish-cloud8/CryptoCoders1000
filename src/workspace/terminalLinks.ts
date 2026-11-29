/**
 * Finding the things in terminal output that are worth clicking.
 *
 * Agents print paths and URLs constantly — a file they edited, a dev server
 * they started — and every one of those is a place you were about to go
 * anyway. This decides what counts as one, from a single line of text and
 * nothing else, so the rules can be tested without a terminal.
 *
 * The bar for "this is a path" is deliberately high. A false positive turns
 * ordinary prose into a link that opens the wrong thing, which is worse than
 * missing one: `Cargo.toml` is a path, `e.g.` is not.
 */

export interface TerminalLink {
  /** Index of the first character, within the line. */
  start: number;
  /** Index one past the last character. */
  end: number;
  /** The path exactly as it was printed. */
  path: string;
  /** From a `file:12` or `file:12:5` suffix, when there was one. */
  line: number | null;
  column: number | null;
}

/**
 * Extensions worth opening. Kept explicit rather than "any short suffix",
 * because `v1.2` and `example.com` are not files.
 */
const EXTENSIONS = new Set([
  "ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs",
  "rs", "py", "go", "rb", "java", "kt", "swift", "c", "h", "cc", "cpp", "hpp",
  "cs", "php", "sh", "bash", "zsh", "fish", "sql", "html", "htm", "css",
  "scss", "less", "json", "jsonc", "yaml", "yml", "toml", "ini", "cfg",
  "md", "markdown", "xml", "svg", "graphql", "gql", "lua", "r", "dart",
  "vue", "svelte", "lock", "txt", "log", "env", "gitignore",
]);

/**
 * A path-shaped run of characters, optionally followed by `:line:col`.
 *
 * Quotes, brackets and the usual sentence punctuation are excluded from the
 * run so `(see src/App.tsx)` and `"src/App.tsx",` both yield the path alone.
 */
const CANDIDATE = /[^\s'"`()[\]{}<>,;]+/g;

/** Trailing punctuation that belongs to the sentence, not to the path. */
const TRAILING = /[.,;:!?]+$/;

function extensionOf(path: string): string | null {
  const name = path.slice(path.lastIndexOf("/") + 1);
  const dot = name.lastIndexOf(".");
  // `.gitignore` is a name, not an extension — hence `<= 0` rather than `< 0`.
  if (dot <= 0) return null;
  return name.slice(dot + 1).toLowerCase();
}

/**
 * Splits a `path:12:5` suffix off, without mistaking a Windows drive letter or
 * a URL's port for a line number.
 */
function splitPosition(raw: string): {
  path: string;
  line: number | null;
  column: number | null;
} {
  const match = /^(.*?):(\d+)(?::(\d+))?$/.exec(raw);
  if (match === null) return { path: raw, line: null, column: null };
  return {
    path: match[1],
    line: Number(match[2]),
    column: match[3] === undefined ? null : Number(match[3]),
  };
}

/**
 * Every file path in one line of terminal output.
 *
 * A match must contain a `/` or be a bare filename with a known extension, and
 * must not be a URL — those are handled by the web-links addon and opening
 * `https://example.com/a.json` in an editor would be nonsense.
 */
export function findFileLinks(line: string): TerminalLink[] {
  const links: TerminalLink[] = [];
  CANDIDATE.lastIndex = 0;

  for (const match of line.matchAll(CANDIDATE)) {
    const raw = match[0];
    const index = match.index ?? 0;
    if (raw.length < 3 || raw.length > 512) continue;

    // A URL is somebody else's job.
    if (/^[a-z][a-z0-9+.-]*:\/\//i.test(raw)) continue;

    const trimmed = raw.replace(TRAILING, "");
    if (trimmed.length === 0) continue;

    const { path, line: at, column } = splitPosition(trimmed);
    if (path.length === 0) continue;
    // A run of digits and dots is a version, not a file.
    if (/^[\d.]+$/.test(path)) continue;

    const extension = extensionOf(path);
    if (extension === null || !EXTENSIONS.has(extension)) continue;

    // `my docs/read me.md` is one path with a space in it, and the tail of it
    // is a perfectly good bare filename — which used to become a link to a
    // different, plausible-looking file at the project root. Not detecting a
    // path with a space in it is defensible; linking the wrong file is not.
    if (!path.includes("/")) {
      const before = line.slice(0, index).trimEnd();
      const previous = before.slice(before.lastIndexOf(" ") + 1);
      if (previous.includes("/")) continue;
    }

    links.push({
      start: index,
      end: index + trimmed.length,
      path,
      line: at,
      column,
    });
  }

  return links;
}

/**
 * Turns a printed path into one the editor can open, or null when it points
 * outside the project.
 *
 * The editor is jailed to the project, so an absolute path elsewhere on the
 * machine is not something to open — it is something to leave as plain text.
 * `..` is refused here rather than normalized, because a path that has to
 * climb out to be understood is not inside the project.
 */
export function projectRelativePath(
  printed: string,
  projectRoot: string,
): string | null {
  const root = projectRoot.replace(/\/+$/, "");
  let candidate = printed;

  if (candidate.startsWith("~/")) return null;
  if (candidate.startsWith("./")) candidate = candidate.slice(2);

  if (candidate.startsWith("/")) {
    if (candidate === root) return "";
    if (!candidate.startsWith(`${root}/`)) return null;
    candidate = candidate.slice(root.length + 1);
  }

  if (candidate.length === 0) return null;
  const parts = candidate.split("/");
  if (parts.some((part) => part === ".." || part === "")) return null;
  return parts.join("/");
}
