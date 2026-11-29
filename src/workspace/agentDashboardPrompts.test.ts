import assert from "node:assert/strict";
import { test } from "node:test";
import {
  agentDashboardPrompt,
  agentDashboardPromptNeedsProviderSummary,
  agentDashboardTaskCopy,
  applyAgentDashboardSummary,
  rememberAgentDashboardPrompt,
} from "./agentDashboardPrompts.ts";

test("a security-check prompt becomes a short working title", () => {
  const copy = agentDashboardTaskCopy(
    "Do a security check on this tab on this dashboard",
  );
  assert.equal(copy.title, "Doing a security check");
  assert.match(copy.label, /^Doing a security check/);
});

test("conversational wrapping is stripped before the title is built", () => {
  const copy = agentDashboardTaskCopy(
    "Hey, can you please fix the login bug in auth.ts?",
  );
  assert.equal(copy.title, "Fixing the login bug");
});

test("review and look prompts gerundize", () => {
  assert.equal(agentDashboardTaskCopy("Review this PR").title, "Reviewing this PR");
  assert.equal(
    agentDashboardTaskCopy("Look at the auth flow").title,
    "Looking at the auth flow",
  );
});

test("a buried noun-phrase action still becomes the title", () => {
  assert.equal(
    agentDashboardTaskCopy(
      "this dashboard needs a security check of the billing page",
    ).title,
    "Doing a security check",
  );
});

test("questions become an investigating title", () => {
  assert.equal(
    agentDashboardTaskCopy("What is causing the timeout on checkout?").title,
    "Investigating the timeout in checkout",
  );
});

test("unknown tasks still get a short working title from the prompt", () => {
  const copy = agentDashboardTaskCopy("Tweak spacing on the settings card");
  assert.equal(copy.title, "Tweaking spacing in settings");
});

test("a long run-on prompt keeps a complete task title", () => {
  const copy = agentDashboardTaskCopy(
    "can you please fix the problem where in the agent part of my app it doesnt show pictures that are generated with codex directly in the chat so please fix this",
  );
  assert.equal(copy.title, "Fixing Codex pictures in chat");
  assert.doesNotMatch(copy.title, /\b(problem|where|doesnt|please)\b/i);
  assert.doesNotMatch(copy.title, / (in|of|where|the|a)$/i);
  assert.match(copy.label, /Codex pictures/i);
});

test("another long prompt still names the actual work", () => {
  const copy = agentDashboardTaskCopy(
    "Hey can you please implement a dark mode toggle in the settings page because users have been asking for it for months and also make sure it persists across reloads thanks",
  );
  assert.equal(copy.title, "Implementing a dark mode toggle");
});

test("titles never trail off on a connector", () => {
  const prompts = [
    "fix the bug where the sidebar does not collapse on mobile so please fix this",
    "can you look at why generated images from Codex are missing in Agent chat",
    "please add error handling for the supabase auth callback when the session is missing",
  ];
  for (const prompt of prompts) {
    const title = agentDashboardTaskCopy(prompt).title;
    assert.ok(title.length > 0, prompt);
    assert.doesNotMatch(
      title,
      / (where|in|of|the|a|an|that|which|and|or|to|for|from|with|on|at)$/i,
      title,
    );
  }
});

test("remembered prompts store the short title for the dashboard card", () => {
  rememberAgentDashboardPrompt(
    "session-title",
    "Do a security check on this tab on this dashboard",
  );
  const stored = agentDashboardPrompt("session-title");
  assert.equal(stored?.taskTitle, "Doing a security check");
  assert.ok((stored?.taskLabel.length ?? 0) >= stored!.taskTitle.length);
  assert.equal(
    stored?.sourcePrompt,
    "Do a security check on this tab on this dashboard",
  );
});

test("a start-the-server prompt keeps the actual work in the title", () => {
  const copy = agentDashboardTaskCopy(
    "can you please start the localhost server for the website - @proofstack-web",
  );
  assert.equal(copy.title, "Starting the localhost server");
  assert.doesNotMatch(copy.title, /^Working\b/i);
});

test("slash commands keep a real title instead of Working usage", () => {
  assert.equal(agentDashboardTaskCopy("/usage").title, "Checking usage");
  assert.equal(agentDashboardTaskCopy("/clear").title, "Clearing the session");
  assert.equal(agentDashboardTaskCopy("/help").title, "Showing help");
  assert.equal(agentDashboardTaskCopy("/compact").title, "Compacting context");
  assert.doesNotMatch(agentDashboardTaskCopy("/usage").title, /^Working\b/i);
  assert.doesNotMatch(agentDashboardTaskCopy("/clear").title, /^Working\b/i);
});

test("a skill slash command with a task still names the work", () => {
  assert.equal(
    agentDashboardTaskCopy("/review the auth flow").title,
    "Reviewing the auth flow",
  );
  assert.equal(agentDashboardPromptNeedsProviderSummary("/usage"), false);
  assert.equal(agentDashboardPromptNeedsProviderSummary("/clear"), false);
  assert.equal(
    agentDashboardPromptNeedsProviderSummary("/review the auth flow"),
    true,
  );
});

test("a coding-CLI activity label replaces the local fallback title", () => {
  rememberAgentDashboardPrompt(
    "session-ai-title",
    "can you please start the localhost server for the website - @proofstack-web",
  );
  applyAgentDashboardSummary(
    "session-ai-title",
    "Starting the website localhost server",
  );
  const stored = agentDashboardPrompt("session-ai-title");
  assert.equal(stored?.taskTitle, "Starting the website localhost server");
  assert.equal(stored?.taskLabel, "Starting the website localhost server");
});
