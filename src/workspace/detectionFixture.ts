/**
 * One `RuntimeDetection` shape for every test that needs one.
 *
 * Four suites each carried their own copy, so adding a field to the detection
 * contract meant editing four fixtures that were already identical. Here it is
 * once, with the capability set defaulting to what a plain terminal agent
 * claims — the honest floor — so a test that wants more has to say so.
 */

import type { RuntimeCapability, RuntimeDetection } from "../types.ts";

export const TERMINAL_ONLY: RuntimeCapability = {
  interactivePty: true,
  headless: false,
  structuredOutput: false,
  sessionResume: false,
  modelSelection: false,
  mcp: false,
  approvalHandling: false,
  usageReporting: false,
};

/** The structured capability floor used by native-chat provider fixtures. */
export const FULL_CAPABILITIES: RuntimeCapability = {
  ...TERMINAL_ONLY,
  headless: true,
  structuredOutput: true,
  sessionResume: true,
  modelSelection: true,
  approvalHandling: true,
  usageReporting: true,
};

export function detectionFixture(
  overrides: Partial<RuntimeDetection> = {},
): RuntimeDetection {
  return {
    runtimeId: "claude-code",
    displayName: "Claude Code",
    iconKey: "claude",
    kind: "cli",
    installationStatus: "installed",
    authenticationStatus: "authenticated",
    readiness: "ready",
    executablePath: "/usr/local/bin/claude",
    version: "2.1.220",
    authenticationMethodSummary: "Claude subscription",
    authenticationMethod: "cliManaged",
    capabilities: FULL_CAPABILITIES,
    outputFormats: ["terminal", "streamJson"],
    confidence: "documented",
    discovered: false,
    launchArguments: [],
    configured: false,
    forwardedEnvironmentNames: [],
    warnings: [],
    note: null,
    checkedAt: "1785520000000",
    loginCommand: "claude auth login",
    documentationUrl: "https://docs.claude.com/en/docs/claude-code/quickstart",
    ...overrides,
  };
}
