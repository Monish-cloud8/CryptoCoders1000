import assert from "node:assert/strict";
import { test } from "node:test";
import type { InstalledSkill } from "../types.ts";
import { insertSkillCommand, skillSuggestions } from "./skills.ts";

function skill(overrides: Partial<InstalledSkill> = {}): InstalledSkill {
  return {
    id: "skill-review-abc123",
    name: "Review",
    description: "Review the current change.",
    slashCommand: "/review",
    aliases: ["/review"],
    contentDigest: "a".repeat(64),
    sourcePath: "/projects/alpha/.agents/skills/review/SKILL.md",
    sourceKind: "project",
    installations: [],
    conflicts: [],
    availability: [
      {
        providerId: "claude-code",
        providerName: "Claude Code",
        status: "native",
        delivery: "native",
        usable: true,
        nativePath: "/projects/alpha/.claude/skills",
        supportsArguments: true,
        reload: "automatic",
        documentationUrl: "https://example.test/skills",
        checkedAt: "1",
        reason: "ready",
      },
    ],
    ...overrides,
  };
}

test("skill suggestions only match the first slash token", () => {
  const review = skill();
  assert.deepEqual(skillSuggestions("/rev", "claude-code", 8, [review]), [review]);
  assert.deepEqual(
    skillSuggestions("Please use /review", "claude-code", 8, [review]),
    [],
  );
  assert.deepEqual(skillSuggestions("//review", "claude-code", 8, [review]), []);
});

test("conflicted skills are not offered as autocomplete", () => {
  const conflicted = skill({
    conflicts: [
      {
        skillId: "skill-review-other",
        name: "Other Review",
        slashCommand: "/review",
        contentDigest: "b".repeat(64),
        sourcePaths: ["/other/SKILL.md"],
      },
    ],
    availability: [
      {
        ...skill().availability[0],
        status: "conflict",
        usable: false,
        delivery: "unavailable",
      },
    ],
  });
  assert.deepEqual(skillSuggestions("/rev", "claude-code", 8, [conflicted]), []);
});

test("inserting a skill keeps leading whitespace and leaves room for arguments", () => {
  assert.equal(insertSkillCommand("  ", skill()), "  /review ");
});
