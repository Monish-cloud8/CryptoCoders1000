import { strict as assert } from "node:assert";
import { test } from "node:test";
import {
  CODEX_MODEL_OPTIONS,
  EFFORT_OPTIONS,
  GROK_MODEL_OPTIONS,
  KIMI_MODEL_OPTIONS,
  MODEL_OPTIONS,
  effortOptionsForModel,
  iconKeyForModelOrProvider,
  isCurrentProviderModel,
  modelOptionsFromLiveCatalog,
  modelOptionsForProvider,
} from "./modelCatalog.ts";

test("each structured runtime gets its own catalog", () => {
  assert.deepEqual(modelOptionsForProvider("codex-cli"), CODEX_MODEL_OPTIONS);
  assert.deepEqual(modelOptionsForProvider("claude-code"), MODEL_OPTIONS);
  assert.deepEqual(modelOptionsForProvider("grok-build"), GROK_MODEL_OPTIONS);
  assert.deepEqual(modelOptionsForProvider("kimi-cli"), KIMI_MODEL_OPTIONS);
  assert.deepEqual(CODEX_MODEL_OPTIONS[0].id, "");
  assert.ok(
    CODEX_MODEL_OPTIONS.some((option) => option.label === "GPT-6.1 Sol"),
    "the Codex list must offer GPT-6.1 Sol",
  );
  assert.ok(
    CODEX_MODEL_OPTIONS.some((option) => option.label === "GPT-5.6 Luna"),
    "the Codex list must offer GPT-5.6 Luna",
  );
  assert.ok(CODEX_MODEL_OPTIONS.every((option) => option.id !== "gpt-5.4"));
  assert.ok(CODEX_MODEL_OPTIONS.every((option) => option.id !== "gpt-5.3-codex-spark"));
});

test("a provider reports its own models, and only its own", () => {
  // A runtime with no model list of its own must not be handed another's.
  assert.deepEqual(modelOptionsForProvider("cursor"), []);
  // OpenCode's live list supersedes everything the catalog knows.
  const reported = [{ id: "local-model", label: "local-model" }];
  assert.deepEqual(modelOptionsForProvider("opencode", reported), reported);
});

test("live catalogs add current models while preserving provider defaults", () => {
  const codex = modelOptionsFromLiveCatalog("codex-cli", [
    { id: "gpt-6.1-sol", label: "GPT-6.1 Sol", effortLevels: [] },
    { id: "gpt-6-astra", label: "GPT-6 Astra", effortLevels: [] },
    { id: "gpt-6-sol", label: "GPT-6 Sol", effortLevels: [] },
    { id: "gpt-6-luna", label: "GPT-6 Luna", effortLevels: [] },
    { id: "gpt-5.6-sol", label: "GPT-5.6 Sol", effortLevels: [] },
    { id: "gpt-5.6-terra", label: "GPT-5.6 Terra", effortLevels: [] },
    { id: "gpt-5.6-luna", label: "GPT-5.6 Luna", effortLevels: [] },
    { id: "chatgpt-image-latest", label: "chatgpt-image-latest", effortLevels: [] },
    { id: "gpt-daybreak-blue-latest", label: "Daybreak Blue", effortLevels: [] },
    { id: "gpt-4.1", label: "GPT-4.1", effortLevels: [] },
    { id: "gpt-4o", label: "GPT-4o", effortLevels: [] },
    { id: "gpt-5.4", label: "GPT-5.4", effortLevels: [] },
  ]);
  assert.deepEqual(codex.map(({ id }) => id), [
    "",
    "gpt-6.1-sol",
    "gpt-6-astra",
    "gpt-6-sol",
    "gpt-6-luna",
    "gpt-5.6-sol",
    "gpt-5.6-terra",
    "gpt-5.6-luna",
  ]);
  assert.ok(codex.slice(1).every((option) => option.effortOptions === EFFORT_OPTIONS));

  const claude = modelOptionsFromLiveCatalog("claude-code", [
    { id: "claude-opus-5-5", label: "Claude Opus 5.5", effortLevels: [] },
    { id: "claude-haiku-4-5", label: "Claude Haiku 4.5", effortLevels: [] },
  ]);
  assert.ok(claude.some((option) => option.id === "claude-opus-5-5"));
  assert.ok(claude.every((option) => option.id !== "claude-haiku-4-5"));

  const grok = modelOptionsFromLiveCatalog("grok-build", [
    { id: "grok-4.7", label: "Grok 4.7", effortLevels: [] },
    { id: "grok-imagine-image", label: "Grok Imagine Image", effortLevels: [] },
  ]);
  assert.ok(grok.some((option) => option.id === "grok-4.7"));
  assert.ok(grok.every((option) => option.id !== "grok-imagine-image"));

  const kimi = modelOptionsFromLiveCatalog("kimi-cli", [
    { id: "kimi-k3", label: "Kimi K3", effortLevels: [] },
    { id: "kimi-k2.6", label: "Kimi K2.6", effortLevels: [] },
  ]);
  assert.ok(kimi.some((option) => option.id === "kimi-k3"));
  assert.ok(kimi.every((option) => option.id !== "kimi-k2.6"));
});

test("retired API models are not selectable for coding CLIs", () => {
  assert.equal(isCurrentProviderModel("codex-cli", "gpt-6.1-sol"), true);
  assert.equal(isCurrentProviderModel("codex-cli", "chatgpt-image-latest"), false);
  assert.equal(isCurrentProviderModel("codex-cli", "gpt-4.1"), false);
  assert.equal(isCurrentProviderModel("codex-cli", "gpt-4o"), false);
  assert.equal(isCurrentProviderModel("codex-cli", "gpt-daybreak-blue-latest"), false);
  assert.equal(isCurrentProviderModel("claude-code", "sonnet"), true);
  assert.equal(isCurrentProviderModel("grok-build", "grok-4.6"), true);
  assert.equal(isCurrentProviderModel("kimi-cli", "kimi-k3"), true);
});

test("efforts follow the chosen model", () => {
  assert.deepEqual(effortOptionsForModel("claude-code", "sonnet"), EFFORT_OPTIONS);
  assert.deepEqual(
    effortOptionsForModel("codex-cli", "gpt-5.6-luna"),
    EFFORT_OPTIONS,
  );
  // A model nobody named has no ladder to offer, rather than a borrowed one.
  assert.deepEqual(effortOptionsForModel("codex-cli", "not-a-model"), []);
});

test("a model names its vendor, and its provider is the fallback", () => {
  assert.equal(iconKeyForModelOrProvider("codex-cli", "gpt-5.6-luna"), "codex");
  assert.equal(iconKeyForModelOrProvider("claude-code", "sonnet"), "claude");
  // No model id: the provider's own mark, not a guess.
  assert.equal(iconKeyForModelOrProvider("codex-cli"), "codex");
  assert.equal(iconKeyForModelOrProvider("gemini-cli"), "gemini");
});
