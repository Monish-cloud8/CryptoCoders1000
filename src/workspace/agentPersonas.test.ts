import assert from "node:assert/strict";
import { test } from "node:test";
import { AGENT_PERSONAS, agentPortraitIndex, agentPersona } from "./agentPersonas.ts";
import { loadAgents, saveAgents, type AgentRecord } from "./agentChats.ts";

test("each chosen character keeps its portrait after save, restore, and rename", () => {
  const values = new Map<string, string>();
  const store = { getItem: (key: string) => values.get(key) ?? null, setItem: (key: string, value: string) => { values.set(key, value); }, removeItem: (key: string) => { values.delete(key); } };
  const agents: AgentRecord[] = AGENT_PERSONAS.map((p, i) => ({ id: `agent-${i}`, name: "Same name", personaId: p.id, providerId: "codex-cli", modelId: "", effort: "", createdAt: i, updatedAt: i }));
  saveAgents(store, agents);
  const restored = loadAgents(store).map((agent) => ({ ...agent, name: "Renamed 智能 " + "a".repeat(60) }));
  saveAgents(store, restored);
  assert.deepEqual(loadAgents(store).map((a) => agentPortraitIndex(a.id, a.personaId)), [0, 1, 2, 3, 4]);
  assert.equal(new Set(agents.map((a) => a.id)).size, 5);
});

test("missing and corrupt persona data use stable local portraits", () => {
  assert.equal(agentPersona("remote-url"), undefined);
  assert.equal(agentPortraitIndex("legacy", "invalid"), agentPortraitIndex("legacy"));
  for (const id of [null, "", "duplicate", "Unicode 智能", "a".repeat(1000)]) {
    assert.equal(agentPortraitIndex(id), agentPortraitIndex(id));
    assert.ok(agentPortraitIndex(id) >= 0 && agentPortraitIndex(id) < 6);
  }
});
