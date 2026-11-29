import type {
  InstalledSkill,
  ResolvedSkillInvocation,
  SkillTurnMetadata,
} from "../types";

/**
 * UI-only suggestions. Rust remains the source of truth for parsing and
 * delivery; this helper only narrows the already-discovered catalog while a
 * person is typing the first token of a prompt.
 */
export function skillSuggestions(
  draft: string,
  providerId: string,
  limit = 8,
  skills: ReadonlyArray<InstalledSkill> = [],
): InstalledSkill[] {
  const leading = draft.match(/^\s*/)?.[0] ?? "";
  const typed = draft.slice(leading.length);
  if (!typed.startsWith("/") || typed.includes("\n") || /\s/.test(typed)) {
    return [];
  }
  const needle = typed.toLowerCase();
  return skills
    .filter((skill) =>
      skill.availability.some(
        (entry) =>
          entry.providerId === providerId &&
          entry.usable &&
          entry.status !== "conflict" &&
          skill.aliases.some((alias) => alias.toLowerCase().startsWith(needle)),
      ),
    )
    .sort((left, right) => left.slashCommand.localeCompare(right.slashCommand))
    .slice(0, Math.max(0, limit));
}

export function insertSkillCommand(draft: string, skill: InstalledSkill): string {
  const leading = draft.match(/^\s*/)?.[0] ?? "";
  return `${leading}${skill.slashCommand} `;
}

/** Keep only non-secret provenance when a resolved skill enters a transcript. */
export function skillTurnMetadata(
  invocation: ResolvedSkillInvocation,
): SkillTurnMetadata {
  return {
    skillId: invocation.skillId,
    contentDigest: invocation.contentDigest,
    delivery: invocation.delivery,
    providerId: invocation.providerId,
  };
}
