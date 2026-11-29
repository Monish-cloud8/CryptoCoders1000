import assert from "node:assert/strict";
import { test } from "node:test";
import {
  fenceLanguage,
  parseInline,
  parseMarkdown,
} from "./chatMarkdown.ts";

test("paragraphs, headings, lists, rules and fences split correctly", () => {
  const blocks = parseMarkdown(
    [
      "## New default pipeline",
      "",
      "Body text here.",
      "",
      "- first",
      "- second",
      "",
      "1. one",
      "2. two",
      "",
      "---",
      "",
      "```rust",
      "fn main() {}",
      "```",
    ].join("\n"),
  );
  assert.deepEqual(
    blocks.map((block) => block.kind),
    ["heading", "paragraph", "list", "list", "rule", "fence"],
  );
  const heading = blocks[0];
  assert.ok(heading.kind === "heading" && heading.level === 2);
  const bullets = blocks[2];
  assert.ok(bullets.kind === "list" && !bullets.ordered && bullets.items.length === 2);
  const ordered = blocks[3];
  assert.ok(ordered.kind === "list" && ordered.ordered);
  const fence = blocks[5];
  assert.ok(fence.kind === "fence");
  assert.equal(fence.language, "rust");
  assert.equal(fence.code, "fn main() {}");
});

test("an unclosed fence swallows to the end rather than leaking markup", () => {
  const blocks = parseMarkdown("```\nlet x = 1;");
  assert.equal(blocks.length, 1);
  assert.ok(blocks[0].kind === "fence" && blocks[0].code === "let x = 1;");
});

test("inline code, bold, links and bare URLs parse; code wins over emphasis", () => {
  const nodes = parseInline(
    "Use `OpenAiWhisperEngine::with_base_url` and **Groq cloud** via [docs](https://example.com/a) or https://example.com/b.",
  );
  const kinds = nodes.map((node) => node.kind);
  assert.deepEqual(kinds, ["text", "code", "text", "strong", "text", "link", "text", "link", "text"]);
  const code = nodes[1];
  assert.ok(code.kind === "code" && code.text.includes("with_base_url"));
  const bare = nodes[7];
  assert.ok(bare.kind === "link" && bare.href === "https://example.com/b");
});

test("asterisks inside code stay literal", () => {
  const nodes = parseInline("`a * b * c` stays");
  assert.equal(nodes[0].kind, "code");
});

test("fence tags map to monaco ids with a plaintext fallback", () => {
  assert.equal(fenceLanguage("tsx"), "typescript");
  assert.equal(fenceLanguage("rs"), "rust");
  assert.equal(fenceLanguage("weird"), "plaintext");
});

test("structured answers keep tables and quoted guidance as blocks", () => {
  const blocks = parseMarkdown(
    [
      "| Signal | Meaning |",
      "| --- | --- |",
      "| green | ready |",
      "",
      "> Start with the smallest safe change.",
    ].join("\n"),
  );
  assert.deepEqual(blocks.map((block) => block.kind), ["table", "quote"]);
  assert.ok(blocks[0].kind === "table" && blocks[0].rows.length === 1);
  assert.ok(blocks[1].kind === "quote" && blocks[1].children[0]?.kind === "paragraph");
});
