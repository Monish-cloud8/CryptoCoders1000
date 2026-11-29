import assert from "node:assert/strict";
import { test } from "node:test";
import { detectionFixture, TERMINAL_ONLY } from "./detectionFixture.ts";
import {
  AGENT_STATE_LABELS,
  agentChatCapable,
  agentProvider,
  agentState,
  byUsefulness,
  claimedCapabilities,
  defaultChoiceAgents,
  draftFrom,
  draftObjection,
  launchCommand,
  launchable,
  needsConfiguration,
  overrideFrom,
  remediation,
  splitList,
  summarize,
  type AgentDraft,
} from "./agents.ts";

const draft = (overrides: Partial<AgentDraft> = {}): AgentDraft => ({
  executablePath: "",
  argumentsText: "",
  environmentText: "",
  displayName: "",
  iconKey: "custom",
  workingDirectory: "",
  ...overrides,
});

/* --- the four states a user sees --------------------------------------- */

test("every readiness maps to one of the four states a user is shown", () => {
  const cases = [
    ["ready", "installed"],
    ["installationRequired", "notInstalled"],
    ["authenticationRequired", "authenticationRequired"],
    ["unverified", "unverified"],
    // Anything FlagForge AI could not settle reads as unverified rather than as
    // a fourth kind of failure nobody has copy for.
    ["checkFailed", "unverified"],
    ["unsupportedVersion", "unverified"],
  ] as const;

  for (const [readiness, expected] of cases) {
    assert.equal(agentState(detectionFixture({ readiness })), expected);
    assert.ok(AGENT_STATE_LABELS[expected].length > 0);
  }
});

/**
 * The rule the whole feature turns on: ten of the twelve agents document no
 * sign-in check, so gating a launch on a *confirmed* sign-in would leave the
 * app able to start two of the agents it lists.
 */
test("an agent whose sign-in could not be confirmed can still be launched", () => {
  assert.equal(launchable(detectionFixture({ readiness: "unverified" })), true);
  assert.equal(launchable(detectionFixture({ readiness: "ready" })), true);
});

test("an agent that is missing or signed out cannot be launched", () => {
  for (const readiness of [
    "installationRequired",
    "authenticationRequired",
  ] as const) {
    assert.equal(launchable(detectionFixture({ readiness })), false);
  }
});

test("Agent Mode only accepts launchable structured MCP runtimes", () => {
  const capable = detectionFixture({
    capabilities: {
      ...TERMINAL_ONLY,
      headless: true,
      structuredOutput: true,
      mcp: true,
    },
  });
  assert.equal(agentChatCapable(capable), true);
  assert.equal(
    agentChatCapable(
      detectionFixture({ capabilities: { ...capable.capabilities, structuredOutput: false } }),
    ),
    false,
  );
  assert.equal(
    agentChatCapable(
      detectionFixture({ capabilities: { ...capable.capabilities, mcp: false } }),
    ),
    false,
  );
});

test("Agent Mode offers only providers with a native chat adapter", () => {
  assert.equal(
    agentProvider(detectionFixture({ capabilities: { ...TERMINAL_ONLY } })),
    false,
  );
  assert.equal(
    agentProvider(
      detectionFixture({
        runtimeId: "codex-cli",
        readiness: "unverified",
        capabilities: {
          ...TERMINAL_ONLY,
          headless: true,
          structuredOutput: true,
          mcp: true,
        },
      }),
    ),
    true,
  );
  assert.equal(
    agentProvider(detectionFixture({ readiness: "installationRequired" })),
    false,
  );
  assert.equal(
    agentProvider(detectionFixture({ kind: "shell" })),
    false,
  );
});

test("an agent with no confirmed executable asks to be configured", () => {
  const unknown = detectionFixture({
    runtimeId: "grok-build",
    readiness: "installationRequired",
    installationStatus: "notInstalled",
    executablePath: null,
  });

  assert.equal(needsConfiguration(unknown), true);
  assert.match(remediation(unknown) ?? "", /no confirmed executable/i);
});

test("a missing but known CLI is told to be installed, not configured", () => {
  const missing = detectionFixture({
    readiness: "installationRequired",
    installationStatus: "notInstalled",
    executablePath: "/usr/local/bin/claude",
  });

  assert.equal(needsConfiguration(missing), false);
  assert.match(remediation(missing) ?? "", /install this cli/i);
});

test("a signed-out agent quotes the CLI's own sign-in command", () => {
  const out = detectionFixture({ readiness: "authenticationRequired" });

  assert.match(remediation(out) ?? "", /claude auth login/);
});

test("an agent with no documented sign-in command is not given a fake one", () => {
  const out = detectionFixture({
    readiness: "authenticationRequired",
    loginCommand: "",
  });

  const advice = remediation(out) ?? "";
  assert.match(advice, /own command/i);
  assert.doesNotMatch(advice, /`/, "an empty command was quoted as if it existed");
});

test("a ready agent has nothing to remediate", () => {
  assert.equal(remediation(detectionFixture()), null);
});

/* --- what is claimed ----------------------------------------------------- */

test("only the capabilities an agent really claims are listed", () => {
  const terminal = detectionFixture({ capabilities: TERMINAL_ONLY });

  assert.deepEqual(claimedCapabilities(terminal), ["Interactive terminal"]);
  assert.ok(claimedCapabilities(detectionFixture()).includes("Structured output"));
});

test("an agent claiming nothing lists nothing rather than a placeholder", () => {
  const nothing = detectionFixture({
    capabilities: { ...TERMINAL_ONLY, interactivePty: false },
  });

  assert.deepEqual(claimedCapabilities(nothing), []);
});

test("the launch command shows the resolved executable and its arguments", () => {
  const shell = detectionFixture({
    executablePath: "/bin/zsh",
    launchArguments: ["-l"],
  });

  assert.equal(launchCommand(shell), "/bin/zsh -l");
  assert.equal(launchCommand(detectionFixture({ executablePath: null })), null);
});

test("agents you can use sort above the ones you cannot", () => {
  const order = [
    detectionFixture({ displayName: "Zed", readiness: "installationRequired" }),
    detectionFixture({ displayName: "Beta", readiness: "authenticationRequired" }),
    detectionFixture({ displayName: "Alpha", readiness: "unverified" }),
  ]
    .sort(byUsefulness)
    .map((entry) => entry.displayName);

  assert.deepEqual(order, ["Alpha", "Beta", "Zed"]);
});

test("the fleet summary counts what can actually be started", () => {
  assert.equal(summarize(null), null);
  const summary = summarize([
    detectionFixture(),
    detectionFixture({ readiness: "unverified" }),
    detectionFixture({ readiness: "installationRequired" }),
  ]);

  assert.equal(summary?.launchable, 2);
  assert.equal(summary?.label, "2 of 3 agents ready");
});

/* --- editing an agent ---------------------------------------------------- */

test("a list is split on newlines and commas, dropping blanks", () => {
  assert.deepEqual(splitList("A,\n  B , \n\n C "), ["A", "B", "C"]);
  assert.deepEqual(splitList("   "), []);
});

test("an unconfigured agent's draft does not pretend the detected path is a choice", () => {
  // Pre-filling the box with what detection found would turn "wherever this
  // is installed" into a pinned path the moment the user pressed Save.
  const found = draftFrom(detectionFixture({ configured: false }));

  assert.equal(found.executablePath, "");

  const chosen = draftFrom(
    detectionFixture({ configured: true, executablePath: "/opt/mine/claude" }),
  );
  assert.equal(chosen.executablePath, "/opt/mine/claude");
});

test("a blank field means unset rather than an empty value", () => {
  const override = overrideFrom("custom-cli", draft());

  assert.equal(override.executablePath, null);
  assert.equal(override.displayName, null);
  assert.deepEqual(override.args, []);
  assert.equal(override.workingDirectory, "projectRoot");
});

test("a working directory becomes the subdirectory Rust validates", () => {
  const override = overrideFrom(
    "custom-cli",
    draft({ workingDirectory: " apps/web " }),
  );

  assert.deepEqual(override.workingDirectory, { subdirectory: "apps/web" });
});

test("the editor objects to a relative executable before Rust has to", () => {
  const objection = draftObjection(
    detectionFixture({ kind: "custom" }),
    draft({ executablePath: "claude" }),
  );

  assert.match(objection ?? "", /absolute path/i);
});

test("a custom agent with no executable is named as incomplete", () => {
  const objection = draftObjection(
    detectionFixture({ kind: "custom" }),
    draft(),
  );

  assert.match(objection ?? "", /needs an executable/i);
});

/**
 * The one mistake worth catching in words rather than a validation code: a
 * user pasting `TOKEN=secret` is trying to give FlagForge AI a value, and the
 * message has to say that it never wants one.
 */
test("pasting a value rather than a name is refused, and says why", () => {
  const objection = draftObjection(
    detectionFixture({ kind: "custom" }),
    draft({
      executablePath: "/bin/echo",
      environmentText: "TOKEN=sk-not-a-real-key",
    }),
  );

  assert.match(objection ?? "", /never stores it/i);
});

test("a malformed variable name is named back to the user", () => {
  const objection = draftObjection(
    detectionFixture({ kind: "custom" }),
    draft({ executablePath: "/bin/echo", environmentText: "my token" }),
  );

  assert.match(objection ?? "", /not a variable name/i);
});

test("only a custom agent forwards variables", () => {
  const objection = draftObjection(
    detectionFixture({ kind: "cli" }),
    draft({ environmentText: "ANTHROPIC_API_KEY" }),
  );

  assert.match(objection ?? "", /only a custom agent/i);
});

test("a working directory cannot be pointed outside the project", () => {
  for (const path of ["/etc", "../secrets", "apps/../../etc"]) {
    const objection = draftObjection(
      detectionFixture({ kind: "custom" }),
      draft({ executablePath: "/bin/echo", workingDirectory: path }),
    );

    assert.match(objection ?? "", /inside the project/i, `\`${path}\` was allowed`);
  }
});

test("a complete custom draft has nothing obvious to object to", () => {
  const objection = draftObjection(
    detectionFixture({ kind: "custom" }),
    draft({
      executablePath: "/usr/local/bin/my-agent",
      argumentsText: "--interactive\n--project .",
      environmentText: "MY_TOKEN, MY_ENDPOINT",
      workingDirectory: "apps/web",
    }),
  );

  assert.equal(objection, null);
});

/** An override carries names. If a value ever reached one, this fails. */
test("an override built from a draft holds no value", () => {
  const override = overrideFrom(
    "custom-cli",
    draft({
      executablePath: "/usr/local/bin/my-agent",
      environmentText: "MY_TOKEN\nMY_ENDPOINT",
    }),
  );

  const serialized = JSON.stringify(override);
  assert.ok(serialized.includes("MY_TOKEN"));
  assert.ok(!serialized.includes("="));
});

/* --- the default-agent picker ------------------------------------------- */

test("a stored default still on the picker after its CLI disappears", () => {
  const runtimes = [
    detectionFixture({ runtimeId: "claude-code", displayName: "Claude Code" }),
    detectionFixture({
      runtimeId: "codex-cli",
      displayName: "Codex",
      installationStatus: "notInstalled",
      readiness: "installationRequired",
    }),
  ];

  const ids = (defaultAgentId: string | null) =>
    defaultChoiceAgents(runtimes, defaultAgentId).map((one) => one.runtimeId);

  // Not installed and not the default: offered further down the screen, not here.
  assert.deepEqual(ids(null), ["claude-code"]);
  // Chosen but missing: still shown, because the app will still reach for it.
  assert.deepEqual(ids("codex-cli"), ["claude-code", "codex-cli"]);
  assert.deepEqual(defaultChoiceAgents(null, "codex-cli"), []);
});

/**
 * The shell is always "installed" — a machine that can run the app has one —
 * so without this filter it would sit in every picker as a permanent first
 * option, and a default agent of Terminal is a promise nothing keeps.
 */
test("the standard terminal is never offered as a default agent", () => {
  const runtimes = [
    detectionFixture({ runtimeId: "claude-code" }),
    detectionFixture({ runtimeId: "terminal", kind: "shell", iconKey: "terminal" }),
  ];

  // Even when the terminal is the stored default — say, from an older build —
  // it stays off the list rather than being offered again.
  const ids = (defaultAgentId: string | null) =>
    defaultChoiceAgents(runtimes, defaultAgentId).map((one) => one.runtimeId);

  assert.deepEqual(ids(null), ["claude-code"]);
  assert.deepEqual(ids("terminal"), ["claude-code"]);
});
