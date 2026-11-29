import assert from "node:assert/strict";
import { test } from "node:test";
import {
  activeBrowserTab,
  closeBrowserTab,
  designPrompt,
  emptyBrowser,
  normalizeAddress,
  openTab,
  setTabUrl,
  tabLabel,
} from "./browser.ts";

test("an address bar completes a host and refuses anything not on the web", () => {
  assert.equal(normalizeAddress("localhost:5173"), "http://localhost:5173/");
  assert.equal(normalizeAddress(" example.com "), "https://example.com/");
  assert.equal(
    normalizeAddress("https://example.com/a?b=c"),
    "https://example.com/a?b=c",
  );

  for (const refused of [
    "",
    "   ",
    "file:///etc/passwd",
    "javascript:alert(1)",
    "data:text/html,x",
    "tauri://localhost",
    "two words",
  ]) {
    assert.equal(normalizeAddress(refused), null, `${refused} should be refused`);
  }
});

test("a tab is labelled by its page, or by where it points until then", () => {
  assert.equal(
    tabLabel({ id: "1", url: "http://localhost:5173/pricing", title: "" }),
    "localhost:5173/pricing",
  );
  assert.equal(
    tabLabel({ id: "1", url: "http://localhost:5173/", title: "" }),
    "localhost:5173",
  );
  assert.equal(
    tabLabel({ id: "1", url: "http://localhost:5173/", title: "Pricing" }),
    "Pricing",
  );
});

test("closing a tab hands focus to a neighbour", () => {
  let state = openTab(emptyBrowser(), "a", "http://localhost/1");
  state = openTab(state, "b", "http://localhost/2");
  state = openTab(state, "c", "http://localhost/3");
  assert.equal(state.activeId, "c");

  state = closeBrowserTab(state, "c");
  assert.equal(state.activeId, "b");

  // Closing a background tab leaves the shown one alone.
  state = closeBrowserTab(state, "a");
  assert.equal(state.activeId, "b");

  state = closeBrowserTab(state, "b");
  assert.equal(state.activeId, null);
  assert.deepEqual(state.tabs, []);
});

test("navigating changes only the tab that navigated", () => {
  let state = openTab(emptyBrowser(), "a", "http://localhost/1");
  state = openTab(state, "b", "http://localhost/2");
  state = setTabUrl(state, "a", "http://localhost/moved");

  assert.equal(state.tabs[0].url, "http://localhost/moved");
  assert.equal(state.tabs[1].url, "http://localhost/2");
  assert.equal(activeBrowserTab(state)?.id, "b");
});

test("a design request reads as a briefing, with the ask first", () => {
  const prompt = designPrompt({
    selector: "#hero > button.cta",
    snippet: '<button class="cta">Buy now</button>',
    text: "Buy now",
    url: "http://localhost:5173/pricing",
    instruction: "Make this button use the secondary style.",
    attachment: ".proofstack/attachments/reference.png",
  });

  const lines = prompt.split("\n");
  assert.equal(lines[0], "Make this button use the secondary style.");
  assert.ok(prompt.includes("- selector: #hero > button.cta"));
  assert.ok(prompt.includes("- page: http://localhost:5173/pricing"));
  assert.ok(
    prompt.includes("- attached file: .proofstack/attachments/reference.png"),
  );
  // Fenced, so a markdown-rendering CLI shows the markup instead of parsing it.
  assert.ok(prompt.includes("```html\n<button class=\"cta\">Buy now</button>\n```"));
  assert.ok(prompt.endsWith("\n"));
});

test("a design request leaves out what it does not have", () => {
  const prompt = designPrompt({
    selector: "main",
    snippet: "<main></main>",
    text: "   ",
    url: "http://localhost:5173/",
    instruction: "Add a footer.",
    attachment: null,
  });

  assert.ok(!prompt.includes("attached file"));
  assert.ok(!prompt.includes("visible text"));
});

test("a rambling element label cannot reshape the briefing", () => {
  const prompt = designPrompt({
    selector: "p",
    snippet: "<p>x</p>",
    text: `line one\nline two\n${"long ".repeat(60)}`,
    url: "http://localhost/",
    instruction: "Tighten this.",
    attachment: null,
  });

  const label = prompt
    .split("\n")
    .find((line) => line.startsWith("- visible text:"));
  assert.ok(label !== undefined);
  assert.ok(!label.includes("\n"));
  assert.ok(label.length <= "- visible text: ".length + 120);
});
