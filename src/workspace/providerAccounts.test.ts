import assert from "node:assert/strict";
import { test } from "node:test";
import { addedProviderAccount } from "./providerAccounts.ts";
import type { ProviderAccount } from "../types.ts";

const account = (id: string, agentId: string): ProviderAccount => ({
  id,
  agentId,
  label: id,
  active: false,
  createdAt: 1,
});

test("the add flow finds only the new profile for the requested CLI", () => {
  const accounts = [
    account("old", "codex-cli"),
    account("claude-new", "claude-code"),
    account("codex-new", "codex-cli"),
  ];
  assert.equal(
    addedProviderAccount(["old"], accounts, "codex-cli")?.id,
    "codex-new",
  );
  assert.equal(addedProviderAccount(accounts.map(({ id }) => id), accounts, "codex-cli"), null);
});
