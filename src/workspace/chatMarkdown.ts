/**
 * The small markdown the chat transcript renders, parsed to a tree.
 *
 * Deliberately not a full markdown engine: assistant prose needs headings,
 * lists, fences, inline code, emphasis and links, and everything else reads
 * fine as a paragraph. The tree is plain data so the renderer stays a mapping
 * and this stays testable with `node --test`.
 */

export type InlineNode =
  | { kind: "text"; text: string }
  | { kind: "code"; text: string }
  | { kind: "strong"; children: InlineNode[] }
  | { kind: "em"; children: InlineNode[] }
  | { kind: "link"; text: string; href: string };

export type BlockNode =
  | { kind: "paragraph"; children: InlineNode[] }
  | { kind: "heading"; level: number; children: InlineNode[] }
  | { kind: "list"; ordered: boolean; items: InlineNode[][] }
  | { kind: "quote"; children: BlockNode[] }
  | { kind: "table"; headers: InlineNode[][]; rows: InlineNode[][][] }
  | { kind: "fence"; language: string; code: string }
  | { kind: "rule" };

const INLINE_PATTERN =
  // Inline code first so nothing inside backticks is re-parsed, then bold,
  // italic, markdown links, and bare URLs.
  /(`+)([\s\S]+?)\1|\*\*([^*]+)\*\*|\*([^*\s][^*]*)\*|\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)|(https?:\/\/[^\s<>()]+[^\s<>().,;:!?'"])/;

export function parseInline(text: string): InlineNode[] {
  const nodes: InlineNode[] = [];
  let rest = text;
  while (rest.length > 0) {
    const match = INLINE_PATTERN.exec(rest);
    if (match === null || match.index === undefined) {
      nodes.push({ kind: "text", text: rest });
      break;
    }
    if (match.index > 0) {
      nodes.push({ kind: "text", text: rest.slice(0, match.index) });
    }
    if (match[2] !== undefined) {
      nodes.push({ kind: "code", text: match[2] });
    } else if (match[3] !== undefined) {
      nodes.push({ kind: "strong", children: parseInline(match[3]) });
    } else if (match[4] !== undefined) {
      nodes.push({ kind: "em", children: parseInline(match[4]) });
    } else if (match[5] !== undefined && match[6] !== undefined) {
      nodes.push({ kind: "link", text: match[5], href: match[6] });
    } else if (match[7] !== undefined) {
      nodes.push({ kind: "link", text: match[7], href: match[7] });
    }
    rest = rest.slice(match.index + match[0].length);
  }
  return nodes;
}

const LIST_ITEM = /^\s{0,3}(?:[-*+]|\d{1,3}[.)])\s+(.*)$/;
const ORDERED_ITEM = /^\s{0,3}\d{1,3}[.)]\s/;
const TABLE_SEPARATOR_CELL = /^:?-{3,}:?$/;

function tableCells(line: string): string[] {
  return line
    .trim()
    .replace(/^\|/, "")
    .replace(/\|$/, "")
    .split("|")
    .map((cell) => cell.trim());
}

function isTableSeparator(line: string): boolean {
  const cells = tableCells(line);
  return cells.length > 1 && cells.every((cell) => TABLE_SEPARATOR_CELL.test(cell));
}

export function parseMarkdown(text: string): BlockNode[] {
  const blocks: BlockNode[] = [];
  const lines = text.split("\n");
  let index = 0;
  let paragraph: string[] = [];

  const flush = () => {
    const joined = paragraph.join("\n").trim();
    paragraph = [];
    if (joined.length > 0) {
      blocks.push({ kind: "paragraph", children: parseInline(joined) });
    }
  };

  while (index < lines.length) {
    const line = lines[index];

    const fence = /^\s{0,3}(```+|~~~+)\s*(\S*)\s*$/.exec(line);
    if (fence !== null) {
      flush();
      const marker = fence[1];
      const language = fence[2].toLowerCase();
      const body: string[] = [];
      index += 1;
      while (index < lines.length && !lines[index].trimStart().startsWith(marker.slice(0, 3))) {
        body.push(lines[index]);
        index += 1;
      }
      index += 1; // the closing fence, or the end
      blocks.push({ kind: "fence", language, code: body.join("\n") });
      continue;
    }

    if (
      line.includes("|") &&
      index + 1 < lines.length &&
      isTableSeparator(lines[index + 1])
    ) {
      flush();
      const headers = tableCells(line).map(parseInline);
      index += 2;
      const rows: InlineNode[][][] = [];
      while (
        index < lines.length &&
        lines[index].includes("|") &&
        lines[index].trim().length > 0
      ) {
        rows.push(tableCells(lines[index]).map(parseInline));
        index += 1;
      }
      blocks.push({ kind: "table", headers, rows });
      continue;
    }

    if (/^\s{0,3}>\s?/.test(line)) {
      flush();
      const quoted: string[] = [];
      while (index < lines.length) {
        const quoteLine = /^\s{0,3}>\s?(.*)$/.exec(lines[index]);
        if (quoteLine === null) break;
        quoted.push(quoteLine[1]);
        index += 1;
      }
      blocks.push({ kind: "quote", children: parseMarkdown(quoted.join("\n")) });
      continue;
    }

    const heading = /^\s{0,3}(#{1,6})\s+(.*)$/.exec(line);
    if (heading !== null) {
      flush();
      blocks.push({
        kind: "heading",
        level: heading[1].length,
        children: parseInline(heading[2].trim()),
      });
      index += 1;
      continue;
    }

    if (/^\s{0,3}(?:-{3,}|\*{3,}|_{3,})\s*$/.test(line)) {
      flush();
      blocks.push({ kind: "rule" });
      index += 1;
      continue;
    }

    const item = LIST_ITEM.exec(line);
    if (item !== null) {
      flush();
      const ordered = ORDERED_ITEM.test(line);
      const items: InlineNode[][] = [];
      while (index < lines.length) {
        const entry = LIST_ITEM.exec(lines[index]);
        if (entry === null) break;
        items.push(parseInline(entry[1]));
        index += 1;
      }
      blocks.push({ kind: "list", ordered, items });
      continue;
    }

    if (line.trim().length === 0) {
      flush();
      index += 1;
      continue;
    }

    paragraph.push(line);
    index += 1;
  }
  flush();
  return blocks;
}

/** Fence tag to a Monaco language id, defaulting to plain text. */
export function fenceLanguage(tag: string): string {
  switch (tag) {
    case "ts":
    case "tsx":
    case "typescript":
      return "typescript";
    case "js":
    case "jsx":
    case "javascript":
      return "javascript";
    case "rs":
    case "rust":
      return "rust";
    case "py":
    case "python":
      return "python";
    case "sh":
    case "bash":
    case "zsh":
    case "shell":
      return "shell";
    case "json":
      return "json";
    case "css":
      return "css";
    case "html":
      return "html";
    case "sql":
      return "sql";
    case "go":
      return "go";
    case "java":
      return "java";
    case "c":
    case "h":
      return "c";
    case "cpp":
    case "cc":
      return "cpp";
    case "yaml":
    case "yml":
      return "yaml";
    case "toml":
    case "ini":
      return "ini";
    case "md":
    case "markdown":
      return "markdown";
    default:
      return "plaintext";
  }
}
