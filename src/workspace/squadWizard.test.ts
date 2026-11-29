import assert from "node:assert/strict";
import { test } from "node:test";
import { detectionFixture } from "./detectionFixture.ts";
import type { ProjectRecord, RuntimeDetection } from "../types";
import { MAX_TERMINALS } from "./setup.ts";
import {
  MAX_CONTEXT_ITEMS,
  MAX_MISSION_CHARS,
  MAX_SWARM_NAME_CHARS,
  PLATOON_PRESET,
  SQUAD_PRESET,
  SQUAD_PRESETS,
  SQUAD_STEPS,
  SQUAD_STEP_LABELS,
  activeMention,
  addContextItem,
  applyMention,
  attachedPaths,
  canLeaveStep,
  classifyContextItem,
  defaultRuntimeFor,
  emptyDraft,
  launchBlocker,
  memberRuntimeProblem,
  memberSummary,
  membersFor,
  mentionTokens,
  missionSegments,
  presetComposition,
  presetSize,
  removeContextItem,
  rosterFor,
  runtimeChoices,
  setEveryRuntime,
  setMemberRuntime,
  squadIssues,
  stepAfter,
  stepBefore,
  toLaunchSpec,
  uniformRuntime,
  withDetectedRuntimes,
  withDirectory,
  withStep,
  type SquadWizardDraft,
} from "./squadWizard.ts";

/* --- fixtures --- */

const runtime = detectionFixture;

const CLAUDE = runtime();
const CODEX = runtime({
  runtimeId: "codex-cli",
  displayName: "Codex CLI",
  iconKey: "codex",
  version: "0.55.0",
  executablePath: "/usr/local/bin/codex",
});
const BOTH = [CLAUDE, CODEX];

function project(overrides: Partial<ProjectRecord> = {}): ProjectRecord {
  return {
    id: "prj_1",
    canonicalPath: "/projects/proofstack",
    name: "proofstack",
    createdAt: 1_000,
    lastOpenedAt: 2_000,
    languages: ["TypeScript", "Rust"],
    frameworks: ["Tauri"],
    isGitRepository: true,
    lastDetectionAt: 2_000,
    detectionWarnings: [],
    folderAccessible: true,
    ...overrides,
  };
}

/** A draft that would launch, so each test can spoil exactly one thing. */
function launchable(): SquadWizardDraft {
  return {
    ...emptyDraft(project(), BOTH),
    mission: "Ship the release notes.",
    name: "marketing video",
  };
}

/* --- the roster --- */

test("a Squad is five agents with the handles the agents are addressed by", () => {
  assert.equal(presetSize(SQUAD_PRESET), 5);
  assert.deepEqual(
    rosterFor(SQUAD_PRESET).map((slot) => slot.handle),
    ["coordinator-1", "builder-1", "builder-2", "scout-1", "reviewer-1"],
  );
  assert.deepEqual(
    rosterFor(SQUAD_PRESET).map((slot) => slot.role),
    ["coordinator", "builder", "builder", "scout", "reviewer"],
  );
  // A different roster is a data change, not new code: the shape is read.
  // What must hold of every one of them is that Rust will open that many.
  assert.ok(SQUAD_PRESETS.length >= 1);
  for (const preset of SQUAD_PRESETS) {
    assert.ok(
      presetSize(preset) <= MAX_TERMINALS,
      `${preset.name} is ${presetSize(preset)} agents, past the ${MAX_TERMINALS} Rust will open`,
    );
    assert.equal(rosterFor(preset).length, presetSize(preset));
  }
  // Ids are what `presetById` and the saved draft key off.
  assert.equal(new Set(SQUAD_PRESETS.map((p) => p.id)).size, SQUAD_PRESETS.length);
});

test("the composition line names the shape, singular and plural", () => {
  assert.equal(
    presetComposition(SQUAD_PRESET),
    "1 coordinator · 2 builders · 1 scout · 1 reviewer",
  );
  assert.equal(
    presetComposition(PLATOON_PRESET),
    "1 coordinator · 8 builders · 3 scouts · 3 reviewers",
  );
});

test("each role is pre-set to its own CLI when both are ready", () => {
  const members = membersFor(SQUAD_PRESET, BOTH);
  assert.deepEqual(
    members.map((member) => `${member.handle}=${member.runtimeId}`),
    [
      "coordinator-1=claude-code",
      "builder-1=codex-cli",
      "builder-2=codex-cli",
      "scout-1=codex-cli",
      "reviewer-1=claude-code",
    ],
  );
});

test("a preferred CLI that is not ready falls back to one that is", () => {
  const codexOnly = [
    runtime({ readiness: "authenticationRequired" }),
    CODEX,
  ];
  // Coordinator and Reviewer prefer Claude Code, which is not signed in here.
  assert.equal(defaultRuntimeFor("coordinator", codexOnly), "codex-cli");
  assert.equal(defaultRuntimeFor("reviewer", codexOnly), "codex-cli");
  assert.equal(defaultRuntimeFor("builder", codexOnly), "codex-cli");

  const claudeOnly = [CLAUDE, runtime({ ...CODEX, readiness: "installationRequired" })];
  assert.equal(defaultRuntimeFor("builder", claudeOnly), "claude-code");
  assert.equal(defaultRuntimeFor("scout", claudeOnly), "claude-code");
});

test("nothing ready means no role is given a CLI it cannot start", () => {
  const none = [runtime({ readiness: "installationRequired" })];
  assert.equal(defaultRuntimeFor("coordinator", none), "");
  assert.equal(defaultRuntimeFor("builder", null), "");

  const members = membersFor(SQUAD_PRESET, none);
  assert.ok(members.every((member) => member.runtimeId === ""));
  assert.equal(
    memberRuntimeProblem(members[0], none),
    "Choose a CLI for coordinator-1.",
  );
  // Detection still running is not the same fact as "nothing is installed".
  assert.equal(
    memberRuntimeProblem(members[0], null),
    "Still checking which coding-agent CLIs are ready.",
  );
});

test("the operator's configured default agent wins over the role preference", () => {
  // Both CLIs ready: a coordinator would normally be Claude Code, but the
  // operator configured Codex CLI as their agent, so that is what it gets.
  assert.equal(defaultRuntimeFor("coordinator", BOTH, "codex-cli"), "codex-cli");
  assert.equal(defaultRuntimeFor("builder", BOTH, "claude-code"), "claude-code");

  // A configured agent that is not launchable is ignored, not forced: the role
  // falls back to whatever ready CLI is left.
  const codexOnly = [runtime({ readiness: "authenticationRequired" }), CODEX];
  assert.equal(
    defaultRuntimeFor("coordinator", codexOnly, "claude-code"),
    "codex-cli",
  );

  // The whole roster honours the configured default, not just one role.
  const members = membersFor(SQUAD_PRESET, BOTH, "codex-cli");
  assert.ok(members.every((member) => member.runtimeId === "codex-cli"));
});

test("a discovered CLI is offered but never assigned as a default", () => {
  const discovered = runtime({
    runtimeId: "cli-ccr",
    displayName: "Claude Code Router",
    iconKey: "custom",
    version: null,
    executablePath: "/usr/local/bin/ccr",
    readiness: "unverified",
    authenticationStatus: "unsupported",
    discovered: true,
  });

  // Only a discovered CLI on the machine: defaults stay empty rather than
  // silently assigning five agents to a CLI FlagForge AI does not know.
  assert.equal(defaultRuntimeFor("coordinator", [discovered]), "");
  // Even named as the configured default, a discovered CLI is not forced.
  assert.equal(defaultRuntimeFor("builder", [discovered], "cli-ccr"), "");

  // Alongside a known agent, the known agent wins the default.
  assert.equal(
    defaultRuntimeFor("coordinator", [CLAUDE, discovered]),
    "claude-code",
  );

  // But the operator may still pick one: it is launchable, so choosing it for
  // a member raises no problem, and the choice list marks it as discovered.
  const choices = runtimeChoices([CLAUDE, discovered]);
  assert.deepEqual(
    choices.map((choice) => choice.discovered),
    [false, true],
  );
  const picked = setMemberRuntime(launchable(), "builder-1", "cli-ccr");
  const builder = picked.members.find((m) => m.handle === "builder-1");
  assert.notEqual(builder, undefined);
  assert.equal(memberRuntimeProblem(builder!, [CLAUDE, discovered]), null);
});

test("an unready CLI stays in the dropdown and says why it cannot be chosen", () => {
  const choices = runtimeChoices([
    CLAUDE,
    runtime({ ...CODEX, readiness: "authenticationRequired" }),
  ]);
  assert.deepEqual(choices.map((choice) => choice.ready), [true, false]);
  assert.equal(choices[0].label, "Claude Code");
  assert.equal(choices[1].label, "Codex CLI — Sign-in required");
});

test("a CLI whose sign-in cannot be confirmed is still choosable", () => {
  // OpenCode — like most of the fleet — documents no sign-in status command,
  // so detection reports it unverified: installed and runnable, sign-in
  // unconfirmed. It launches (its own first screen asks for what it needs),
  // so the roster offers it instead of locking the squad to the two CLIs
  // that carry a probe.
  const opencode = runtime({
    runtimeId: "opencode",
    displayName: "OpenCode",
    iconKey: "opencode",
    version: "1.18.23",
    executablePath: "/Users/x/.opencode/bin/opencode",
    readiness: "unverified",
    authenticationStatus: "unsupported",
  });

  const choices = runtimeChoices([CLAUDE, opencode]);
  assert.deepEqual(choices.map((choice) => choice.ready), [true, true]);
  assert.equal(choices[0].note, "Ready");
  assert.equal(choices[1].label, "OpenCode");
  assert.equal(choices[1].note, "Sign-in not confirmed");

  // The only launchable CLI wins every role, whatever the preference says.
  assert.equal(defaultRuntimeFor("coordinator", [opencode]), "opencode");

  // And a roster running on it has nothing to fix.
  const draft = launchable();
  const onOpenCode = draft.members.reduce(
    (current, member) => setMemberRuntime(current, member.handle, "opencode"),
    draft,
  );
  assert.equal(
    memberRuntimeProblem(onOpenCode.members[0], [CLAUDE, opencode]),
    null,
  );
  assert.equal(
    launchBlocker(onOpenCode, { runtimes: [CLAUDE, opencode] }),
    null,
  );
});

test("a CLI chosen and then broken blocks launch by name", () => {
  const draft = setMemberRuntime(launchable(), "builder-1", "codex-cli");
  const broken = [CLAUDE, runtime({ ...CODEX, readiness: "authenticationRequired" })];
  assert.equal(
    launchBlocker(draft, { runtimes: broken }),
    "Codex CLI is not ready to launch. Fix it in Settings, or choose another CLI for builder-1.",
  );
  // A runtime the detector no longer reports at all is a different sentence.
  assert.equal(
    launchBlocker(setMemberRuntime(launchable(), "scout-1", "gemini"), {
      runtimes: BOTH,
    }),
    "gemini is no longer detected on this machine. Choose another CLI for scout-1.",
  );
});

test("detection arriving late fills the empty roles and leaves a choice alone", () => {
  const draft = emptyDraft(project(), null);
  assert.ok(draft.members.every((member) => member.runtimeId === ""));

  const chosen = setMemberRuntime(draft, "builder-1", "claude-code");
  const filled = withDetectedRuntimes(chosen, BOTH);
  assert.equal(
    filled.members.find((member) => member.handle === "builder-1")?.runtimeId,
    "claude-code",
  );
  assert.equal(
    filled.members.find((member) => member.handle === "builder-2")?.runtimeId,
    "codex-cli",
  );
  // Nothing is decided while detection is still running.
  assert.deepEqual(withDetectedRuntimes(chosen, null), chosen);
});

test("the roster summary counts CLIs and admits the roles without one", () => {
  assert.equal(
    memberSummary(membersFor(SQUAD_PRESET, BOTH), BOTH),
    "2 Claude Code · 3 Codex CLI",
  );
  assert.equal(
    memberSummary(membersFor(SQUAD_PRESET, null), BOTH),
    "5 without a CLI",
  );
});

/* --- `@` mentions --- */

test("the mention under the caret is a token, not the address in front of it", () => {
  assert.deepEqual(activeMention("look at @src/li", 15), {
    start: 8,
    end: 15,
    query: "src/li",
  });
  // A bare `@` is how the picker opens, so it is a mention with no query yet.
  assert.deepEqual(activeMention("look at @", 9), { start: 8, end: 9, query: "" });
  // An email address is not a path, and its `@` is inside a word.
  assert.equal(activeMention("mail bob@example.com", 20), null);
  // The caret has left the `@`: the operator meant the character.
  assert.equal(activeMention("meet @ noon", 11), null);
  assert.equal(activeMention("no mention here", 15), null);
  // Standing inside an already-typed mention re-opens the picker on that token.
  assert.deepEqual(activeMention("@src/lib/api.ts done", 5), {
    start: 0,
    end: 15,
    query: "src/lib/api.ts",
  });
});

test("a picked path containing a space stays one mention", () => {
  // Unquoted, the space ended the token: `@My Folder/brief.md` tokenised as
  // `My`, the chip vanished, and the agents were handed half a path with the
  // rest of it sitting in the mission as prose.
  const text = "start from @My";
  const token = activeMention(text, text.length);
  assert.ok(token !== null);
  const applied = applyMention(text, token, "My Folder/brief.md");
  assert.equal(applied.text, 'start from @"My Folder/brief.md" ');
  assert.deepEqual(mentionTokens(applied.text), ["My Folder/brief.md"]);
  assert.deepEqual(attachedPaths(applied.text, ["My Folder/brief.md"]), ["My Folder/brief.md"]);
  assert.deepEqual(
    missionSegments(applied.text, ["My Folder/brief.md"]).filter(
      (segment) => segment.kind === "mention",
    ),
    [{ kind: "mention", value: '@"My Folder/brief.md"' }],
  );

  // A path without a space is left unquoted, so ordinary missions read the
  // way they always did.
  const plain = applyMention("see @src/li", activeMention("see @src/li", 11)!, "src/lib/api.ts");
  assert.equal(plain.text, "see @src/lib/api.ts ");

  // An unclosed quote is not a mention waiting to happen; it is a quote.
  assert.deepEqual(mentionTokens('look at @"unfinished'), []);
});

test("accepting a mention writes the real path into the mission text", () => {
  const text = "look at @src/li";
  const token = activeMention(text, text.length);
  assert.ok(token !== null);
  const applied = applyMention(text, token, "src/lib/api.ts");
  assert.equal(applied.text, "look at @src/lib/api.ts ");
  assert.equal(applied.caret, applied.text.length);

  // Replacing mid-sentence swaps the whole token and adds no second space.
  const middle = "check @src then ship";
  const inner = activeMention(middle, 10);
  assert.ok(inner !== null);
  assert.equal(
    applyMention(middle, inner, "src/workspace").text,
    "check @src/workspace then ship",
  );
});

test("a chip is only drawn for a path the picker resolved", () => {
  const text = "read @src/lib/api.ts and @made/up.ts, mail bob@example.com @ noon";
  assert.deepEqual(mentionTokens(text), ["src/lib/api.ts", "made/up.ts"]);
  assert.deepEqual(attachedPaths(text, ["src/lib/api.ts", "gone.ts"]), [
    "src/lib/api.ts",
  ]);

  const segments = missionSegments(text, ["src/lib/api.ts"]);
  assert.deepEqual(
    segments.filter((segment) => segment.kind === "mention"),
    [{ kind: "mention", value: "@src/lib/api.ts" }],
  );
  // The layer behind the textarea must reproduce the text exactly, or the
  // chips drift out of line with the characters they are drawn over.
  assert.equal(segments.map((segment) => segment.value).join(""), text);
});

/* --- supporting context --- */

test("a link is kept as typed and a path is normalised", () => {
  assert.deepEqual(classifyContextItem("https://github.com/acme/brand"), {
    ok: true,
    item: { kind: "url", value: "https://github.com/acme/brand" },
  });
  assert.deepEqual(classifyContextItem("  www.example.com/spec  "), {
    ok: true,
    item: { kind: "url", value: "www.example.com/spec" },
  });
  assert.deepEqual(classifyContextItem("git@github.com:acme/brand.git"), {
    ok: true,
    item: { kind: "url", value: "git@github.com:acme/brand.git" },
  });
  assert.deepEqual(classifyContextItem("github.com/acme/brand"), {
    ok: true,
    item: { kind: "url", value: "github.com/acme/brand" },
  });
  assert.deepEqual(classifyContextItem("./docs//spec.md"), {
    ok: true,
    item: { kind: "path", value: "docs/spec.md" },
  });
  assert.deepEqual(classifyContextItem("docs\\brand\\"), {
    ok: true,
    item: { kind: "path", value: "docs/brand" },
  });
});

test("a path that leaves the project is refused with the reason", () => {
  assert.deepEqual(classifyContextItem("/etc/passwd"), {
    ok: false,
    reason: "Give a path inside the project, not an absolute one.",
  });
  assert.deepEqual(classifyContextItem("~/secrets"), {
    ok: false,
    reason: "Give a path inside the project, not an absolute one.",
  });
  assert.deepEqual(classifyContextItem("../../etc/passwd"), {
    ok: false,
    reason: "That path leaves the project folder.",
  });
  assert.equal(classifyContextItem("   ").ok, false);
});

test("supporting context is a list, added and removed one entry at a time", () => {
  const first = addContextItem([], "docs/spec.md");
  assert.equal(first.error, null);
  const second = addContextItem(first.items, "https://example.com/brief");
  assert.deepEqual(second.items.map((item) => item.kind), ["path", "url"]);

  const repeat = addContextItem(second.items, "./docs/spec.md");
  assert.equal(repeat.error, "That is already in the list.");
  assert.equal(repeat.items.length, 2);

  assert.deepEqual(removeContextItem(second.items, 0), [
    { kind: "url", value: "https://example.com/brief" },
  ]);

  const full = Array.from({ length: MAX_CONTEXT_ITEMS }, (_unused, index) => ({
    kind: "path" as const,
    value: `docs/${index}.md`,
  }));
  assert.match(
    addContextItem(full, "docs/one-more.md").error ?? "",
    new RegExp(String(MAX_CONTEXT_ITEMS)),
  );
});

/* --- what blocks Launch --- */

test("Launch says exactly what is missing, nearest step first", () => {
  const draft = emptyDraft(project(), BOTH);
  const bare = { ...draft, name: "" };
  assert.equal(
    launchBlocker(bare, { runtimes: BOTH }),
    "Write the mission the squad is being started for.",
  );
  const withMission = { ...bare, mission: "Ship the release notes." };
  assert.equal(
    launchBlocker(withMission, { runtimes: BOTH }),
    "Name this swarm so you can find it again.",
  );
  const named = { ...withMission, name: "marketing video" };
  assert.equal(launchBlocker(named, { runtimes: BOTH }), null);

  // A missing folder is the directory step's problem, not a silent default.
  assert.equal(
    launchBlocker({ ...named, cwd: "", projectId: "" }, { runtimes: BOTH }),
    "Choose the folder every agent will work in.",
  );
  // A CLI that cannot start beats a mission that has not been written: the
  // roster step comes first, and its issue is the one shown there.
  assert.match(
    launchBlocker({ ...bare, members: bare.members.map((member) => ({ ...member, runtimeId: "" })) }, { runtimes: BOTH }) ?? "",
    /^Choose a CLI for coordinator-1\.$/,
  );
});

test("a squad may only be launched inside the project this ProofSwarm belongs to", () => {
  const owner = project();
  const draft = launchable();
  assert.equal(launchBlocker(draft, { runtimes: BOTH, workspaceProject: owner }), null);

  // A subfolder of the same project is still this project's squad.
  assert.equal(
    launchBlocker(
      { ...draft, cwd: "/projects/proofstack/src-tauri" },
      { runtimes: BOTH, workspaceProject: owner },
    ),
    null,
  );

  // The folder picker records any picked folder as its own project, so a
  // sibling checkout used to rebind the draft while the saved workspace, the
  // sidebar and the editor all still pointed at this one.
  assert.match(
    launchBlocker(
      { ...draft, cwd: "/projects/other", projectId: "prj_2" },
      { runtimes: BOTH, workspaceProject: owner },
    ) ?? "",
    /belongs to proofstack/,
  );

  // A prefix match on the raw text is not containment.
  assert.match(
    launchBlocker(
      { ...draft, cwd: "/projects/proofstack-old", projectId: "prj_3" },
      { runtimes: BOTH, workspaceProject: owner },
    ) ?? "",
    /belongs to proofstack/,
  );
});

test("missions need instructions, resolved mentions, and matching length limits", () => {
  const base = launchable();
  assert.equal(
    launchBlocker({ ...base, mission: "@src/lib/api.ts", acceptedMentions: ["src/lib/api.ts"] }, { runtimes: BOTH }),
    "Tell the squad what to do as well as attaching a path.",
  );
  assert.match(
    launchBlocker({ ...base, mission: "Update @src/lib/api.ts", acceptedMentions: [] }, { runtimes: BOTH }) ?? "",
    /not attached/,
  );
  assert.match(
    launchBlocker({ ...base, mission: "x".repeat(MAX_MISSION_CHARS + 1) }, { runtimes: BOTH }) ?? "",
    /4,000/,
  );
  assert.match(
    launchBlocker({ ...base, name: "n".repeat(MAX_SWARM_NAME_CHARS + 1) }, { runtimes: BOTH }) ?? "",
    /72/,
  );
});

test("a later step never blocks leaving an earlier one", () => {
  const draft = emptyDraft(project(), BOTH);
  // No mission and no name yet, but the roster itself is complete.
  assert.equal(canLeaveStep(draft, { runtimes: BOTH }), true);
  assert.equal(
    canLeaveStep(withStep(draft, "mission"), { runtimes: BOTH }),
    false,
  );
  assert.equal(
    squadIssues(draft, { runtimes: BOTH }).every((issue) => issue.step !== "roster"),
    true,
  );
});

test("one chip sets every role's CLI, and a mixed roster highlights none", () => {
  const draft = emptyDraft(project(), BOTH);
  const all = setEveryRuntime(draft, "codex-cli");
  assert.deepEqual(
    [...new Set(all.members.map((member) => member.runtimeId))],
    ["codex-cli"],
  );
  assert.equal(uniformRuntime(all.members), "codex-cli");

  // Changing one role back is exactly the case the row must stop claiming.
  const mixed = setMemberRuntime(all, "builder-1", "claude-code");
  assert.equal(uniformRuntime(mixed.members), null);

  // A roster nobody has chosen for is not agreement on the empty string.
  assert.equal(uniformRuntime([]), null);
  assert.equal(
    uniformRuntime(draft.members.map((member) => ({ ...member, runtimeId: "" }))),
    null,
  );
});

test("every issue is tagged to the screen that asks about it", () => {
  // The whole risk of splitting one "launch" screen into three: an issue left
  // tagged to a step that no longer exists never blocks anything, and Launch
  // silently sends an invalid spec. A tag outside the list is that bug.
  const empty = { ...emptyDraft(project(), BOTH), name: "", cwd: "", projectId: "" };
  const tags = squadIssues(empty, { runtimes: BOTH }).map((issue) => issue.step);
  assert.ok(tags.length > 0, "an empty draft raised nothing to fix");
  for (const tag of tags) {
    assert.ok(SQUAD_STEPS.includes(tag), `${tag} is not a step the wizard has`);
    assert.ok(SQUAD_STEP_LABELS[tag] !== undefined);
  }

  // The folder is asked for on the directory screen: it may not block the
  // mission screen before it, and it must block its own.
  const noFolder = { ...launchable(), cwd: "", projectId: "" };
  assert.equal(canLeaveStep(withStep(noFolder, "mission"), { runtimes: BOTH }), true);
  assert.equal(canLeaveStep(withStep(noFolder, "directory"), { runtimes: BOTH }), false);

  // The name is the last question, so an unnamed draft clears every screen
  // before it and is stopped only where the Launch button lives.
  const unnamed = { ...launchable(), name: "" };
  assert.equal(canLeaveStep(withStep(unnamed, "context"), { runtimes: BOTH }), true);
  assert.equal(canLeaveStep(withStep(unnamed, "name"), { runtimes: BOTH }), false);

  // Context is optional, so its screen never blocks on its own.
  assert.equal(
    canLeaveStep(withStep(launchable(), "context"), { runtimes: BOTH }),
    true,
  );
});

/* --- moving between steps --- */

test("going back and forward again changes the step and nothing else", () => {
  const start = launchable();
  const withContext = {
    ...start,
    contextItems: addContextItem([], "docs/spec.md").items,
    acceptedMentions: ["src/lib/api.ts"],
    mission: "Rewrite @src/lib/api.ts",
  };

  assert.deepEqual(
    SQUAD_STEPS,
    ["roster", "mission", "directory", "context", "name"],
    "the wizard no longer asks one question per screen",
  );
  assert.equal(stepAfter("roster"), "mission");
  assert.equal(stepAfter("directory"), "context");
  assert.equal(stepAfter("name"), null);
  assert.equal(stepBefore("roster"), null);
  assert.equal(stepBefore("name"), "context");

  const forward = withStep(withStep(withContext, "mission"), "name");
  const back = withStep(forward, "mission");
  const again = withStep(back, "name");

  assert.equal(again.step, "name");
  assert.deepEqual(
    { ...again, step: "roster" },
    { ...withContext, step: "roster" },
  );
});

test("changing folder keeps the mission and drops chips from the old project", () => {
  // The name is still the one the wizard suggested from the first project.
  const start = {
    ...emptyDraft(project(), BOTH),
    mission: "Rewrite @src/lib/api.ts",
    acceptedMentions: ["src/lib/api.ts"],
  };
  const elsewhere = project({
    id: "prj_2",
    canonicalPath: "/projects/brand",
    name: "brand",
  });

  const moved = withDirectory(start, elsewhere, "proofstack");
  assert.equal(moved.cwd, "/projects/brand");
  assert.equal(moved.projectId, "prj_2");
  assert.equal(moved.mission, "Rewrite @src/lib/api.ts");
  // A path resolved in another checkout is not a resolved path here.
  assert.deepEqual(moved.acceptedMentions, []);
  // The name was the old project's, so it follows; a typed name would not.
  assert.equal(moved.name, "brand");
  assert.equal(withDirectory({ ...start, name: "marketing video" }, elsewhere, "proofstack").name, "marketing video");
  // Re-picking the same folder keeps the chips.
  assert.deepEqual(withDirectory(start, project(), "proofstack").acceptedMentions, [
    "src/lib/api.ts",
  ]);
});

test("changing folder drops the attached paths from the old project but keeps the links", () => {
  // A supporting-context path is handed to five agents as "a path in the
  // working directory". After the folder changes it names a file in a checkout
  // none of them can see, so carrying it over briefs the whole squad with
  // something untrue. A link is not a path in any project and is kept.
  const start = {
    ...emptyDraft(project(), BOTH),
    contextItems: [
      ...addContextItem([], "docs/brief.md").items,
      ...addContextItem([], "https://example.com/spec").items,
    ],
  };
  const elsewhere = project({ id: "prj_2", canonicalPath: "/projects/brand", name: "brand" });

  assert.deepEqual(withDirectory(start, elsewhere, "proofstack").contextItems, [
    { kind: "url", value: "https://example.com/spec" },
  ]);
  // Re-picking the same folder changes nothing: the paths still resolve.
  assert.deepEqual(
    withDirectory(start, project(), "proofstack").contextItems,
    start.contextItems,
  );
});

/* --- the payload --- */

test("the launch spec carries what was typed and nothing the wizard invented", () => {
  const draft = {
    ...launchable(),
    name: "  marketing video  ",
    mission: "  Cut the launch film.  ",
    contextItems: addContextItem([], "https://example.com/brief").items,
  };
  assert.deepEqual(toLaunchSpec(draft), {
    name: "marketing video",
    cwd: "/projects/proofstack",
    mission: "Cut the launch film.",
    contextItems: [{ kind: "url", value: "https://example.com/brief" }],
    permissionMode: "auto",
    members: [
      { role: "coordinator", runtimeId: "claude-code", modelId: null },
      { role: "builder", runtimeId: "codex-cli", modelId: null },
      { role: "builder", runtimeId: "codex-cli", modelId: null },
      { role: "scout", runtimeId: "codex-cli", modelId: null },
      { role: "reviewer", runtimeId: "claude-code", modelId: null },
    ],
  });
});

test("a mention at the end of a sentence is the path, not the path plus the full stop", () => {
  // The launch refusal this gate exists for: the operator wrote an ordinary
  // sentence, and the wizard refused to continue over `@src/cart.js.` — a path
  // with a stray dot that nothing could ever have been attached as.
  assert.deepEqual(
    mentionTokens("Review @src/cart.js. Report what is wrong."),
    ["src/cart.js"],
  );
  assert.deepEqual(mentionTokens("see @docs/notes.md..."), ["docs/notes.md"]);
  assert.deepEqual(mentionTokens("check @src/main.rs-"), ["src/main.rs"]);
  assert.deepEqual(
    attachedPaths("Review @src/cart.js. Now.", ["src/cart.js"]),
    ["src/cart.js"],
  );
  // A directory mention still ends in a slash, and a dot inside a name stays.
  assert.deepEqual(mentionTokens("in @assets/raw/ now"), ["assets/raw/"]);
  assert.deepEqual(mentionTokens("open @src/cart.js now"), ["src/cart.js"]);
  // Nothing but punctuation after the `@` is not a mention at all.
  assert.deepEqual(mentionTokens("priced at @... each"), []);
});
