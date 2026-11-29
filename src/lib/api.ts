import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { confirm, open } from "@tauri-apps/plugin-dialog";
import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import type {
  AgentEventRecord,
  AgentGatewayView,
  AgentOverride,
  AgentMessage,
  AutoPermissionsView,
  BillingCycle,
  DesignSelection,
  DirectoryListing,
  FileContent,
  FileEntryKind,
  ViewBounds,
  AgentRunRecord,
  CredentialStatus,
  ModelCatalog,
  OpenedWorkspace,
  PlanningOutcome,
  ProjectContext,
  ProjectRecord,
  ProjectTaskState,
  ProviderAccountsView,
  RuntimeDetection,
  InstalledSkill,
  SkillInstallResult,
  SkillInstallProvider,
  ResolvedSkillInvocation,
  SkillResolution,
  SkillTurnMetadata,
  SkillReconciliationPlan,
  SkillReconciliationResult,
  RuntimeExitEvent,
  RuntimeOutputEvent,
  RuntimeOutputReplay,
  ResourceReport,
  RuntimeSessionRecord,
  RuntimeStatusEvent,
  TerminalActivitySnapshot,
  TerminalActivityFilePreview,
  RemoteAccessSnapshot,
  RemotePairingOfferV2,
  RemotePairingCredential,
  DirectDeviceRevokeResult,
  ComputerUseStatus,
  SessionCapacity,
  StackDiff,
  StackGateResult,
  StackHistory,
  StackQueueRun,
  StackState,
  StackTaskRecord,
  TaskRequest,
  UsageSample,
  UsageUpdate,
  TokenActivitySnapshot,
  WorkspaceConfiguration,
  WorkspaceDraftInput,
  WorkspaceStartSummary,
  BudgetPreference,
  ManagerConstraints,
  ManagerProposal,
  ManagerRequest,
  ManagerState,
  ManagerTaskEdit,
  ManagerTaskGraph,
  PromptDispatchRecord,
  WorkspaceCapacity,
  ManagerBrainOptions,
  ManagerBrainRequestInput,
  ManagerBrainView,
  ManagerIntelligence,
  ManagerModelPreference,
  UserAnswer,
  ConversationView,
  ConversationSettingsInput,
  ManagerConversation,
  SwarmWorkspaceState,
  SwarmDashboard,
  SquadLaunchSpec,
  AutomationDraftInput,
  AutomationProof,
  AutomationRecord,
  AutomationRunRecord,
  AutomationsState,
  ProofCheckRunRecord,
  ProofCheckSpecInput,
  ProofCheckState,
  ProofCheckWorkspace,
  ProjectScan,
  ScanMode,
  ScanTriage,
  ScanUpdate,
  CustomPluginInput,
  PluginsView,
  DatabaseCredentialsInput,
  SessionView,
  AuthorizationRequestView,
  OAuthConfigView,
  OAuthFlowStatus,
  AgentTool,
  ToolCallOutcome,
  ProviderToolStatus,
  SimulatorWorkspace,
  SimulatorDevice,
  SimulatorRuntime,
  SimulatorSlimStatus,
  SimulatorDoctorReport,
  SimulatorResources,
  SimulatorMeasurement,
  SimulatorDisplayStatus,
  SimulatorPermissionStatus,
  SimulatorProjectConfig,
} from "../types";

interface OpenedProject {
  project: ProjectRecord;
  projects: ProjectRecord[];
}

/** Tauri rejects commands with a plain string message. */
export function errorMessage(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  if (error !== null && typeof error === "object" && "message" in error) {
    const message = (error as { message: unknown }).message;
    if (typeof message === "string" && message.trim() !== "") return message;
  }
  return "Something went wrong while reading that folder.";
}

/**
 * Native single-folder picker. Resolves to null when the user cancels.
 */
export async function pickProjectFolder(): Promise<string | null> {
  const selected = await open({
    directory: true,
    multiple: false,
    title: "Open a project folder",
  });
  return typeof selected === "string" ? selected : null;
}

/**
 * Native folder picker pointed at a specific place. Used to choose the
 * working folder one terminal starts in; Rust checks afterwards that the
 * answer is inside the workspace's own project.
 */
export async function pickWorkingFolder(
  defaultPath: string,
): Promise<string | null> {
  const selected = await open({
    directory: true,
    multiple: false,
    title: "Choose the folder this terminal works in",
    defaultPath,
  });
  return typeof selected === "string" ? selected : null;
}

export function confirmRemoval(name: string): Promise<boolean> {
  return confirm(
    `Remove “${name}” from FlagForge AI?\n\nThis only clears it from your recent projects. The folder on your computer is not changed or deleted.`,
    { title: "Remove project", kind: "warning", okLabel: "Remove" },
  );
}

/** Deleting a file is `fs::remove_file`, not a trash move: there is no undo. */
export function confirmFileDeletion(path: string): Promise<boolean> {
  return confirm(
    `Delete “${path}” from this project?\n\nIt is removed from the folder on your computer, not moved to the Trash, and this cannot be undone.`,
    { title: "Delete file", kind: "warning", okLabel: "Delete" },
  );
}

/**
 * Shows a project folder in the OS file manager. This is the only filesystem
 * action the UI can trigger: no shell, no reads, and only a canonical path that
 * Rust already validated when the project was opened.
 */
export function revealProjectFolder(path: string): Promise<void> {
  return revealItemInDir(path);
}

export function listProjects(): Promise<ProjectRecord[]> {
  return invoke<ProjectRecord[]>("list_projects");
}

/** Warnings raised while migrating legacy storage, if any. */
export function workspaceWarnings(): Promise<string[]> {
  return invoke<string[]>("workspace_warnings");
}

/** Inspects the folder and records it as most recently opened. */
export function openProject(path: string): Promise<OpenedProject> {
  return invoke<OpenedProject>("open_project", { path });
}

/** Removes the entry from FlagForge AI only — never touches the folder. */
export function forgetProject(path: string): Promise<ProjectRecord[]> {
  return invoke<ProjectRecord[]>("forget_project", { path });
}

/** Read-only project intelligence. The prompt only steers file relevance. */
export function prepareProjectContext(
  path: string,
  prompt: string,
): Promise<ProjectContext> {
  return invoke<ProjectContext>("prepare_project_context", { path, prompt });
}

/** The saved draft and most recent plan for one project. */
export function loadTaskState(path: string): Promise<ProjectTaskState> {
  return invoke<ProjectTaskState>("load_task_state", { path });
}

export function saveTaskDraft(
  path: string,
  prompt: string,
): Promise<TaskRequest> {
  return invoke<TaskRequest>("save_task_draft", { path, prompt });
}

/** One planning attempt, recorded as a planner agent run. */
export function createTaskPlan(
  path: string,
  prompt: string,
): Promise<PlanningOutcome> {
  return invoke<PlanningOutcome>("create_task_plan", { path, prompt });
}

export function listAgentRuns(path: string): Promise<AgentRunRecord[]> {
  return invoke<AgentRunRecord[]>("list_agent_runs", { path });
}

export function listAgentEvents(runId: string): Promise<AgentEventRecord[]> {
  return invoke<AgentEventRecord[]>("list_agent_events", { runId });
}

export function modelCatalog(): Promise<ModelCatalog> {
  return invoke<ModelCatalog>("model_catalog");
}

/**
 * Which coding-agent CLIs are installed and signed in. Takes no arguments: what
 * Rust runs is fixed, and no agent session is started by asking.
 */
export function detectRuntimes(): Promise<RuntimeDetection[]> {
  return invoke<RuntimeDetection[]>("detect_runtimes");
}

export function listInstalledSkills(
  projectPath: string | null = null,
): Promise<InstalledSkill[]> {
  return invoke<InstalledSkill[]>("list_installed_skills", { projectPath });
}

export function installSkillFromGitHub(
  url: string,
  preferredRuntimeId: string | null,
): Promise<SkillInstallResult> {
  return invoke<SkillInstallResult>("install_skill_from_github", {
    url,
    preferredRuntimeId,
  });
}

export function listSkillInstallProviders(): Promise<SkillInstallProvider[]> {
  return invoke<SkillInstallProvider[]>("list_skill_install_providers");
}

/** Resolves a FlagForge AI skill command without starting or modifying a session. */
export function resolveSkillInvocation(
  providerId: string,
  rawInput: string,
  projectPath: string | null = null,
  forcePromptExpansion = false,
): Promise<SkillResolution> {
  return invoke<SkillResolution>("resolve_skill_invocation", {
    providerId,
    projectPath,
    rawInput,
    forcePromptExpansion,
  });
}

export function skillReconciliationPlan(
  skillId: string,
  projectPath: string | null = null,
  providerIds: string[] | null = null,
): Promise<SkillReconciliationPlan> {
  return invoke<SkillReconciliationPlan>("skill_reconciliation_plan", {
    skillId,
    projectPath,
    providerIds,
  });
}

export function applySkillReconciliation(
  skillId: string,
  projectPath: string | null = null,
  providerIds: string[] | null = null,
): Promise<SkillReconciliationResult> {
  return invoke<SkillReconciliationResult>("apply_skill_reconciliation", {
    skillId,
    projectPath,
    providerIds,
  });
}

/**
 * Stores what the user changed about one agent and returns fresh detection, so
 * the screen shows the machine as it is *after* the change rather than as it
 * was before.
 *
 * `environmentNames` are names only. FlagForge AI reads their values from the
 * user's own shell when the agent starts, and never stores, logs or displays
 * one. Rust validates everything here before a byte of it is written.
 */
export function configureAgent(
  configuration: AgentOverride,
): Promise<RuntimeDetection[]> {
  return invoke<RuntimeDetection[]>("configure_agent", { configuration });
}

/* --- auto permissions ---
 *
 * A yes/no, never a flag. Which argument each CLI gets for its auto mode is
 * fixed in Rust from the agent manifest; the renderer cannot name one, and the
 * flags that remove an agent's approvals entirely are unreachable from here. */

export function autoPermissions(): Promise<AutoPermissionsView> {
  return invoke<AutoPermissionsView>("auto_permissions");
}

/**
 * Sets whether every pane opens in its agent's own Auto mode.
 *
 * Takes effect on the next launch. A pane already running keeps whatever mode
 * it started in, because its permission mode was fixed at spawn.
 */
export function setAutoPermissions(
  enabled: boolean,
): Promise<AutoPermissionsView> {
  return invoke<AutoPermissionsView>("set_auto_permissions", { enabled });
}

/* --- provider accounts ---
 *
 * Nothing here carries a credential: an account is a directory name, and the
 * CLI does its own login inside it. */

export function providerAccounts(): Promise<ProviderAccountsView> {
  return invoke<ProviderAccountsView>("provider_accounts");
}

/** Saved profiles changed; usage must be read from the newly active account. */
export function onProviderAccountsChanged(handler: () => void): Promise<UnlistenFn> {
  return listen("provider-accounts-changed", handler);
}

export function addProviderAccount(
  agentId: string,
  label: string,
): Promise<ProviderAccountsView> {
  return invoke<ProviderAccountsView>("add_provider_account", { agentId, label });
}

/** Runs the provider CLI's own browser sign-in inside one isolated profile. */
export function loginProviderAccount(
  accountId: string,
): Promise<ProviderAccountsView> {
  return invoke<ProviderAccountsView>("login_provider_account", { accountId });
}

export function cancelProviderAccountLogin(accountId: string): Promise<void> {
  return invoke<void>("cancel_provider_account_login", { accountId });
}

export function activateProviderAccount(
  accountId: string,
): Promise<ProviderAccountsView> {
  return invoke<ProviderAccountsView>("activate_provider_account", { accountId });
}

/** Back to whatever login the CLI uses by itself. */
export function useSystemDefaultAccount(
  agentId: string,
): Promise<ProviderAccountsView> {
  return invoke<ProviderAccountsView>("use_system_default_account", { agentId });
}

export function removeProviderAccount(
  accountId: string,
): Promise<ProviderAccountsView> {
  return invoke<ProviderAccountsView>("remove_provider_account", { accountId });
}

/** Drops one agent's stored configuration, back to its manifest defaults. */
export function resetAgent(agentId: string): Promise<RuntimeDetection[]> {
  return invoke<RuntimeDetection[]>("reset_agent", { agentId });
}

/**
 * Opens an official documentation page in the default browser. Only ever called
 * with a URL that came from Rust's own runtime table.
 */
export function openDocumentation(url: string): Promise<void> {
  return openUrl(url);
}

/** Credential status only — a stored key is never returned. */
export function providerSettings(): Promise<CredentialStatus[]> {
  return invoke<CredentialStatus[]>("provider_settings");
}

export function saveProviderCredential(
  providerId: string,
  secret: string,
): Promise<CredentialStatus> {
  return invoke<CredentialStatus>("save_provider_credential", {
    providerId,
    secret,
  });
}

export function removeProviderCredential(
  providerId: string,
): Promise<CredentialStatus> {
  return invoke<CredentialStatus>("remove_provider_credential", { providerId });
}

const DEFAULT_REMOTE_RELAY_URL =
  "wss://proofstack-remote-relay.proofstack-remote-relay.workers.dev";

export function remoteAccessStatus(): Promise<RemoteAccessSnapshot> {
  return invoke<RemoteAccessSnapshot>("remote_access_status");
}

export function enableRemoteAccess(relayUrl?: string): Promise<RemoteAccessSnapshot> {
  return invoke<RemoteAccessSnapshot>("remote_access_enable", {
    relayUrl: relayUrl ?? DEFAULT_REMOTE_RELAY_URL,
  });
}

export function disableRemoteAccess(): Promise<RemoteAccessSnapshot> {
  return invoke<RemoteAccessSnapshot>("remote_access_disable");
}

export function createRemotePairing(): Promise<RemotePairingCredential> {
  return invoke<RemotePairingCredential>("remote_access_create_pairing");
}

export function createRemotePairingV2(
  clientName?: string,
  desktopName?: string,
): Promise<RemotePairingOfferV2> {
  return invoke<RemotePairingOfferV2>("remote_access_create_pairing_v2", {
    clientName: clientName ?? null,
    desktopName: desktopName ?? null,
  });
}

export function revokeRemotePairedDevice(
  deviceId: string,
): Promise<DirectDeviceRevokeResult> {
  return invoke<DirectDeviceRevokeResult>("remote_access_revoke_direct_device", {
    deviceId,
  });
}

/* --- computer use: host-owned Accessibility / Screen Recording daemon --- */

export function computerUseStatus(): Promise<ComputerUseStatus> {
  return invoke<ComputerUseStatus>("computer_use_status");
}

export function computerUseSetEnabled(
  enabled: boolean,
): Promise<ComputerUseStatus> {
  return invoke<ComputerUseStatus>("computer_use_set_enabled", { enabled });
}

export function computerUseSetAllowRemote(
  allow: boolean,
): Promise<ComputerUseStatus> {
  return invoke<ComputerUseStatus>("computer_use_set_allow_remote", { allow });
}

export function computerUseRequestPermissions(): Promise<ComputerUseStatus> {
  return invoke<ComputerUseStatus>("computer_use_request_permissions");
}

export function computerUseOpenSettings(
  kind: "accessibility" | "screenRecording",
): Promise<void> {
  return invoke<void>("computer_use_open_settings", { kind });
}

export function computerUseStopSession(): Promise<void> {
  return invoke<void>("computer_use_stop_session");
}

/* --- iOS Simulator (macOS / CoreSimulator, never a shell from the UI) --- */

export function simulatorWorkspace(): Promise<SimulatorWorkspace> {
  return invoke<SimulatorWorkspace>("simulator_workspace");
}

export function simulatorList(): Promise<SimulatorDevice[]> {
  return invoke<SimulatorDevice[]>("simulator_list");
}

export function simulatorEnsureDevice(): Promise<SimulatorDevice> {
  return invoke<SimulatorDevice>("simulator_ensure_device");
}

export function simulatorRuntimes(): Promise<SimulatorRuntime[]> {
  return invoke<SimulatorRuntime[]>("simulator_runtimes");
}

export function simulatorBoot(udid: string): Promise<SimulatorDevice> {
  return invoke<SimulatorDevice>("simulator_boot", { udid });
}

export function simulatorShutdown(udid: string): Promise<SimulatorDevice> {
  return invoke<SimulatorDevice>("simulator_shutdown", { udid });
}

export function simulatorCreate(
  name: string,
  deviceType: string,
  runtime: string,
): Promise<SimulatorDevice> {
  return invoke<SimulatorDevice>("simulator_create", { name, deviceType, runtime });
}

export function simulatorClone(udid: string, name: string): Promise<SimulatorDevice> {
  return invoke<SimulatorDevice>("simulator_clone", { udid, name });
}

export function simulatorDelete(udid: string, confirm: boolean): Promise<void> {
  return invoke<void>("simulator_delete", { udid, confirm });
}

export function simulatorInstallApp(udid: string, appPath: string): Promise<void> {
  return invoke<void>("simulator_install_app", { udid, appPath });
}

export function simulatorLaunchApp(udid: string, bundleId: string): Promise<string> {
  return invoke<string>("simulator_launch_app", { udid, bundleId });
}

export function simulatorTerminateApp(udid: string, bundleId: string): Promise<void> {
  return invoke<void>("simulator_terminate_app", { udid, bundleId });
}

export function simulatorSlimStatus(
  udid: string,
  profile?: string,
): Promise<SimulatorSlimStatus> {
  return invoke<SimulatorSlimStatus>("simulator_slim_status", { udid, profile });
}

export function simulatorSlimEnable(request: {
  udid: string;
  profile: string;
  keepFeatures?: string[];
  exceptCategories?: string[];
  keepLabels?: string[];
  noReboot?: boolean;
}): Promise<SimulatorSlimStatus> {
  return invoke<SimulatorSlimStatus>("simulator_slim_enable", { request });
}

export function simulatorSlimDisable(udid: string): Promise<SimulatorSlimStatus> {
  return invoke<SimulatorSlimStatus>("simulator_slim_disable", { udid });
}

export function simulatorSlimVerify(request: {
  udid: string;
  profile: string;
  keepFeatures?: string[];
}): Promise<{ udid: string; ok: boolean; missing: string[]; extra: string[]; retried: boolean }> {
  return invoke("simulator_slim_verify", { request });
}

export function simulatorSlimDoctor(
  udid: string,
  requires: string[],
  profile?: string,
): Promise<SimulatorDoctorReport> {
  return invoke<SimulatorDoctorReport>("simulator_slim_doctor", {
    udid,
    requires,
    profile,
  });
}

export function simulatorResources(udid: string): Promise<SimulatorResources> {
  return invoke<SimulatorResources>("simulator_resources", { udid });
}

export function simulatorRecordBaseline(udid: string): Promise<SimulatorMeasurement> {
  return invoke<SimulatorMeasurement>("simulator_record_baseline", { udid });
}

export function simulatorLogs(udid: string): Promise<string> {
  return invoke<string>("simulator_logs", { udid });
}

export function simulatorTakeScreenshot(udid: string): Promise<string> {
  return invoke<string>("simulator_take_screenshot", { udid });
}

export function simulatorSnapshot(
  udid: string,
  maxEdge?: number,
): Promise<{
  udid: string;
  mimeType: string;
  imageBase64: string;
  width: number;
  height: number;
}> {
  return invoke("simulator_snapshot", { udid, maxEdge });
}

export function simulatorDisplayStart(
  udid: string,
  maxEdge?: number,
): Promise<SimulatorDisplayStatus> {
  return invoke<SimulatorDisplayStatus>("simulator_display_start", { udid, maxEdge });
}

export function simulatorDisplayStop(): Promise<SimulatorDisplayStatus> {
  return invoke<SimulatorDisplayStatus>("simulator_display_stop");
}

export function simulatorDisplaySetPolicy(
  policy: SimulatorDisplayStatus["policy"],
): Promise<SimulatorDisplayStatus> {
  return invoke<SimulatorDisplayStatus>("simulator_display_set_policy", { policy });
}

export function simulatorInput(request: {
  udid: string;
  input:
    | { kind: "tap"; x: number; y: number }
    | {
        kind: "drag";
        fromX: number;
        fromY: number;
        toX: number;
        toY: number;
        durationMs: number;
      }
    | { kind: "scroll"; dx: number; dy: number }
    | { kind: "text"; value: string }
    | { kind: "key"; key: string }
    | { kind: "home" }
    | { kind: "lock" }
    | { kind: "rotate"; orientation: string };
  viewWidth?: number;
  viewHeight?: number;
  captureWidth?: number;
  captureHeight?: number;
}): Promise<{ ok: boolean }> {
  return invoke<{ ok: boolean }>("simulator_input", { request });
}

export function simulatorPermissions(): Promise<SimulatorPermissionStatus> {
  return invoke<SimulatorPermissionStatus>("simulator_permissions");
}

export function simulatorRequestPermissions(): Promise<SimulatorPermissionStatus> {
  return invoke<SimulatorPermissionStatus>("simulator_request_permissions");
}

export function simulatorOpenPrivacySettings(
  kind: "screenRecording" | "accessibility",
): Promise<void> {
  return invoke<void>("simulator_open_privacy_settings", { kind });
}

export function simulatorLoadConfig(projectPath: string): Promise<SimulatorProjectConfig> {
  return invoke<SimulatorProjectConfig>("simulator_load_config", { projectPath });
}

export function simulatorSaveConfig(
  projectPath: string,
  config: SimulatorProjectConfig,
): Promise<void> {
  return invoke<void>("simulator_save_config", { projectPath, config });
}

/* --- plugins: third-party services agents act through ---
 *
 * Connecting stores the secret in the OS keychain and nothing else; the view
 * that comes back is the machine as it is after the change. */

export function pluginState(): Promise<PluginsView> {
  return invoke<PluginsView>("plugin_state");
}

export function connectPlugin(
  pluginId: string,
  secret: string | null,
  endpoint: string | null = null,
  oauthClient: { clientId: string; clientSecret: string } | null = null,
): Promise<PluginsView> {
  return invoke<PluginsView>("connect_plugin", {
    pluginId,
    secret,
    endpoint,
    clientId: oauthClient?.clientId ?? null,
    clientSecret: oauthClient?.clientSecret ?? null,
    database: null,
  });
}

/** Connects a database plugin from structured fields. Rust assembles and
 * stores the connection string; it never travels anywhere else. */
export function connectPluginDatabase(
  pluginId: string,
  credentials: DatabaseCredentialsInput,
): Promise<PluginsView> {
  return invoke<PluginsView>("connect_plugin", {
    pluginId,
    secret: null,
    endpoint: null,
    clientId: null,
    clientSecret: null,
    database: credentials,
  });
}

export function disconnectPlugin(pluginId: string): Promise<PluginsView> {
  return invoke<PluginsView>("disconnect_plugin", { pluginId });
}

/** Checks one live connection against its real endpoint. Resolves with the
 * updated view when the provider answers; rejects with the provider's reason
 * when it refuses or cannot be reached. */
export function verifyPluginConnection(pluginId: string): Promise<PluginsView> {
  return invoke<PluginsView>("verify_plugin_connection", { pluginId });
}

export function setPluginAgents(
  pluginId: string,
  agentIds: string[],
): Promise<PluginsView> {
  return invoke<PluginsView>("set_plugin_agents", { pluginId, agentIds });
}

export function connectCustomPlugin(
  input: CustomPluginInput,
): Promise<PluginsView> {
  const remote = input.transport.kind === "remote" ? input.transport : null;
  const stdio = input.transport.kind === "stdio" ? input.transport : null;
  return invoke<PluginsView>("connect_custom_plugin", {
    displayName: input.displayName,
    summary: input.summary,
    transportKind: input.transport.kind,
    endpoint: remote?.url ?? null,
    command: stdio?.command ?? null,
    headerName: input.headerName,
    secret: input.secret,
  });
}

/* --- ProofStack-owned provider OAuth ---
 *
 * The authorization-code/PKCE loop runs entirely in Rust: one loopback
 * listener catches the provider's redirect, exchanges the code, and stores
 * both tokens in the OS keychain. Nothing here carries a token — the renderer
 * only ever sees which step the flow is on. */

/** Whether this environment has the provider's OAuth client configured, and
 * the scopes a connect would ask for. Drives "Sign in with …" versus a
 * manual-credential path. */
export function providerOAuthConfig(
  providerId: string,
): Promise<OAuthConfigView> {
  return invoke<OAuthConfigView>("provider_oauth_config", { providerId });
}

/** Starts one authorization. Rust also opens the provider page natively. */
export function startProviderOAuth(
  providerId: string,
): Promise<AuthorizationRequestView> {
  return invoke<AuthorizationRequestView>("start_provider_oauth", { providerId });
}

/** Reopens the browser page for the provider's currently pending sign-in. */
export function reopenProviderOAuth(providerId: string): Promise<void> {
  return invoke<void>("reopen_provider_oauth", { providerId });
}

/** Polls the flow's state: pending, completed, failed, or null when none. */
export function providerOAuthStatus(
  providerId: string,
): Promise<OAuthFlowStatus | null> {
  return invoke<OAuthFlowStatus | null>("provider_oauth_status", { providerId });
}

/** Abandons a pending authorization. Nothing was stored. */
export function cancelProviderOAuth(providerId: string): Promise<void> {
  return invoke<void>("cancel_provider_oauth", { providerId });
}

/** Exchanges the stored refresh token for a fresh access token. */
export function refreshProviderConnection(
  providerId: string,
): Promise<OAuthFlowStatus> {
  return invoke<OAuthFlowStatus>("refresh_provider_connection", { providerId });
}

/* --- the central tool registry ---
 *
 * Availability is derived from real connection state at call time; discovery
 * and execution both speak the provider's MCP server. A disconnected, expired
 * or unauthorized provider contributes nothing, and a failure is always a
 * failure — never a fabricated success. */

/** Every connected provider's standing for one runtime. */
export function agentToolStatuses(
  runtimeId: string,
): Promise<ProviderToolStatus[]> {
  return invoke<ProviderToolStatus[]>("agent_tool_statuses", { runtimeId });
}

/** The plugin ids that were actually prepared for this runtime's MCP launch.
 * This is narrower and more authoritative than a connection record alone. */
export function agentPluginIds(runtimeId: string): Promise<string[]> {
  return invoke<string[]>("agent_plugin_ids", { runtimeId });
}

/** The real tool lists of every provider this runtime may use. Network calls;
 * may take a few seconds. */
export function availableAgentTools(runtimeId: string): Promise<AgentTool[]> {
  return invoke<AgentTool[]>("available_agent_tools", { runtimeId });
}

/** Executes one real tool call through the provider's MCP server. */
export function executeAgentTool(
  runtimeId: string,
  providerId: string,
  toolName: string,
  args: Record<string, unknown>,
): Promise<ToolCallOutcome> {
  return invoke<ToolCallOutcome>("execute_agent_tool", {
    runtimeId,
    providerId,
    toolName,
    arguments: args,
  });
}

/* --- third-party gateway overrides ---
 *
 * One opt-in points a built-in CLI (Claude Code) at an Anthropic-compatible
 * gateway such as AgentRouter instead of its own login. The base URL and model
 * are stored in the workspace; the key goes to the OS keychain under the
 * credential id this view carries, through `saveProviderCredential`. */

export function agentGateways(): Promise<AgentGatewayView[]> {
  return invoke<AgentGatewayView[]>("agent_gateways");
}

/**
 * Stores where one agent's CLI points. Saving the key is a separate act —
 * `saveProviderCredential(view.credentialId, key)` — so changing one does not
 * re-save the other.
 */
export function configureAgentGateway(
  agentId: string,
  baseUrl: string,
  model: string | null,
): Promise<AgentGatewayView[]> {
  return invoke<AgentGatewayView[]>("configure_agent_gateway", {
    agentId,
    baseUrl,
    model,
  });
}

/** Removes the override and the key it pointed at. */
export function removeAgentGateway(
  agentId: string,
): Promise<AgentGatewayView[]> {
  return invoke<AgentGatewayView[]>("remove_agent_gateway", { agentId });
}

/* --- saved workspace configurations ---
 *
 * Saving a grid starts nothing: no CLI is run, no PTY is opened, and the chosen
 * folder is validated but never written to.
 */

export function listWorkspaceConfigurations(): Promise<WorkspaceConfiguration[]> {
  return invoke<WorkspaceConfiguration[]>("list_workspace_configurations");
}

export function createWorkspaceConfiguration(
  path: string,
  draft: WorkspaceDraftInput,
): Promise<WorkspaceConfiguration> {
  return invoke<WorkspaceConfiguration>("create_workspace_configuration", {
    path,
    draft,
  });
}

/**
 * Adds one pane to a saved grid, optionally with an agent already chosen.
 *
 * `null` is an unassigned pane — the same thing the wizard saves for a pane
 * left empty. Nothing is started: the pane arrives with a Start button.
 */
export function addWorkspaceTerminal(
  id: string,
  runtimeId: string | null,
): Promise<WorkspaceConfiguration> {
  return invoke<WorkspaceConfiguration>("add_workspace_terminal", {
    id,
    runtimeId,
  });
}

/** Removes one saved terminal from its workspace and cleans up live sessions. */
export function deleteWorkspaceTerminal(
  id: string,
  terminalConfigurationId: string,
): Promise<WorkspaceConfiguration> {
  return invoke<WorkspaceConfiguration>("delete_workspace_terminal", {
    id,
    terminalConfigurationId,
  });
}

/**
 * Points one saved terminal at its own starting folder.
 *
 * `workingDir` is an absolute path returned by the folder picker, or null to
 * return the terminal to the project root. Rust validates that the folder
 * exists and is inside the workspace's project, and the change applies to the
 * terminal's next session — a running one keeps the folder it started in.
 */
export function setTerminalWorkingDir(
  id: string,
  terminalConfigurationId: string,
  workingDir: string | null,
): Promise<WorkspaceConfiguration> {
  return invoke<WorkspaceConfiguration>("set_terminal_working_dir", {
    id,
    terminalConfigurationId,
    workingDir,
  });
}

export function renameWorkspaceConfiguration(
  id: string,
  name: string,
): Promise<WorkspaceConfiguration> {
  return invoke<WorkspaceConfiguration>("rename_workspace_configuration", {
    id,
    name,
  });
}

/** Deletes one saved workspace and the state it owns. Shared project records remain. */
export function deleteWorkspaceConfiguration(
  id: string,
): Promise<WorkspaceConfiguration[]> {
  return invoke<WorkspaceConfiguration[]>("delete_workspace_configuration", {
    id,
  });
}

export function openWorkspaceConfiguration(
  id: string,
): Promise<OpenedWorkspace> {
  return invoke<OpenedWorkspace>("open_workspace_configuration", { id });
}

/** Creates a new independent ProofSwarm workspace for a recorded project. */
export function openProofSwarmWorkspace(
  projectId: string,
): Promise<OpenedWorkspace> {
  return invoke<OpenedWorkspace>("open_proofswarm_workspace", { projectId });
}

export function confirmWorkspaceRemoval(
  name: string,
  liveSessions = 0,
  productMode: WorkspaceConfiguration["productMode"] = "proofspace",
): Promise<boolean> {
  // A workspace can be left with sessions running, so deleting one may be the
  // moment those processes end. Say so before it happens, never after.
  const running =
    liveSessions === 0
      ? ""
      : `\n\n${liveSessions} terminal session${
          liveSessions === 1 ? "" : "s"
        } running in this workspace will be stopped.`;
  const effect = productMode === "proofswarm"
    ? "This removes this swarm's saved run, conversation, terminal history, and app-managed board/worktree artifacts. Your project and source files remain."
    : "This removes the saved terminal layout from FlagForge AI. The project folder on your computer is not changed or deleted.";
  return confirm(
    `Delete the “${name}” workspace?\n\n${effect}${running}`,
    { title: "Delete workspace", kind: "warning", okLabel: "Delete" },
  );
}

/* --- runtime sessions ---
 *
 * The renderer sends two ids and a terminal size. It cannot name an executable,
 * an argument, a shell or a working directory: Rust resolves all of those from
 * the runtime detector and the stored workspace.
 */

export function startRuntimeSession(
  projectId: string,
  runtimeId: string,
  columns: number,
  rows: number,
  /** Ownership only. Rust never resolves a program from these. */
  workspaceConfigurationId: string | null = null,
  terminalConfigurationId: string | null = null,
  /**
   * Names a view, never a flag: Rust maps "chat-build" / "chat-plan" to the
   * fixed streaming-JSON argument table and refuses anything else.
   */
  sessionView: "terminal" | "chat-build" | "chat-plan" = "terminal",
  /** A catalog model alias and a documented effort level. Checked in Rust. */
  chatModel: string | null = null,
  chatEffort: string | null = null,
): Promise<RuntimeSessionRecord> {
  return invoke<RuntimeSessionRecord>("start_runtime_session", {
    projectId,
    runtimeId,
    columns,
    rows,
    workspaceConfigurationId,
    terminalConfigurationId,
    sessionView,
    chatModel,
    chatEffort,
  });
}

export function startAgentSession(
  terminalConfigurationId: string,
  runtimeId: string,
  planMode: boolean,
  terminal: boolean,
  columns: number,
  rows: number,
  chatModel: string | null = null,
  chatEffort: string | null = null,
  computerUseEnabled: boolean | null = null,
): Promise<RuntimeSessionRecord> {
  return invoke<RuntimeSessionRecord>("start_agent_session", {
    terminalConfigurationId,
    runtimeId,
    planMode,
    terminal,
    columns,
    rows,
    chatModel,
    chatEffort,
    computerUseEnabled,
  });
}

/** One model OpenCode itself reports: the user's configured providers. */
export interface OpencodeModel {
  /** The full `provider/model` id the launch flag takes. */
  id: string;
  provider: string;
  name: string;
}

/** A model reported by the installed CLI or the public provider catalog. */
export interface AgentModelOption {
  id: string;
  label: string;
  effortLevels: string[];
}

/** Current model names for one supported provider; no credentials are sent. */
export function listAgentModels(providerId: string): Promise<AgentModelOption[]> {
  return invoke<AgentModelOption[]>("list_agent_models", { providerId });
}

/** The models OpenCode reports for this machine, from its own configuration. */
export function listOpencodeModels(): Promise<OpencodeModel[]> {
  return invoke<OpencodeModel[]>("list_opencode_models");
}

/** Runs one headless provider turn; JSONL streams through Agent chat events. */
export function agentChatTurn(
  chatKey: string,
  providerId: string,
  model: string | null,
  effort: string | null,
  sessionId: string | null,
  message: string,
  agentId: string | null = null,
  displayText: string | null = null,
  skill: SkillTurnMetadata | null = null,
  computerUse: boolean | null = null,
): Promise<void> {
  return invoke<void>("agent_chat_turn", {
    chatKey,
    providerId,
    model,
    effort,
    sessionId,
    message,
    agentId,
    displayText,
    skillMetadata: skill,
    computerUse,
  });
}

/** Stops the headless provider turn running under a chat key. */
export function agentChatStop(chatKey: string): Promise<void> {
  return invoke<void>("agent_chat_stop", { chatKey });
}

export interface CanonicalAgentConversationSummary {
  id: string;
  chatKey: string;
  agentId: string | null;
  providerId: string;
  modelId: string | null;
  effort: string | null;
  providerSessionId: string | null;
  status: "idle" | "running" | "completed" | "failed" | "cancelled";
  title: string;
  messageCount: number;
  createdAt: number;
  updatedAt: number;
}

export interface CanonicalAgentConversationHistory {
  id: string;
  providerSessionId: string | null;
  status: string;
  lastError: string | null;
  historyTruncated: boolean;
  messages: Array<{
    id: string;
    role: "user" | "assistant" | "system";
    content: string;
    createdAt: number;
  }>;
}

export function listAgentConversations(): Promise<CanonicalAgentConversationSummary[]> {
  return invoke<CanonicalAgentConversationSummary[]>("list_agent_conversations");
}

export function agentConversationHistory(
  conversationId: string,
): Promise<CanonicalAgentConversationHistory> {
  return invoke<CanonicalAgentConversationHistory>("agent_conversation_history", {
    conversationId,
  });
}

export function deleteAgentConversation(conversationId: string): Promise<boolean> {
  return invoke<boolean>("delete_agent_conversation", { conversationId });
}

export function deleteAgentConversationsForAgent(agentId: string): Promise<number> {
  return invoke<number>("delete_agent_conversations_for_agent", { agentId });
}

/**
 * Mirrors the renderer-owned Agent roster into Rust's persisted workspace
 * authority. Remote clients can then read the same agents without receiving
 * localStorage access, credentials, or plugin secrets.
 */
export function syncAgentProfiles(
  profiles: Array<{
    id: string;
    name: string;
    personaId?: string;
    providerId: string;
    modelId: string;
    effort: string;
    brief?: string;
    computerUse?: boolean;
    createdAt: number;
    updatedAt: number;
  }>,
): Promise<void> {
  return invoke<void>("sync_agent_profiles", {
    profiles: profiles.map((profile) => ({
      ...profile,
      modelId: profile.modelId || null,
      effort: profile.effort || null,
      brief: profile.brief || null,
      computerUse: profile.computerUse ?? true,
    })),
  });
}

/** Gets a private, short activity label for one submitted terminal prompt. */
export function summarizeRuntimeActivity(
  sessionId: string,
  providerId: string,
  prompt: string,
): Promise<string | null> {
  return invoke<string | null>("summarize_runtime_activity", {
    sessionId,
    providerId,
    prompt,
  });
}

/**
 * Starts every assigned pane of a saved workspace that is not already running.
 * Reached only from an explicit confirmation — never on app launch.
 */
export function startWorkspaceSessions(
  workspaceConfigurationId: string,
  columns: number,
  rows: number,
): Promise<WorkspaceStartSummary> {
  return invoke<WorkspaceStartSummary>("start_workspace_sessions", {
    workspaceConfigurationId,
    columns,
    rows,
  });
}

/** Stops every live session of one workspace on one shared grace period. */
export function stopWorkspaceSessions(
  workspaceConfigurationId: string,
): Promise<string[]> {
  return invoke<string[]>("stop_workspace_sessions", {
    workspaceConfigurationId,
  });
}

/** What is really running in a workspace, asked rather than assumed. */
export function workspaceSessions(
  workspaceConfigurationId: string,
): Promise<RuntimeSessionRecord[]> {
  return invoke<RuntimeSessionRecord[]>("workspace_sessions", {
    workspaceConfigurationId,
  });
}

/** Every live session in the app, whatever workspace owns it. Kill All. */
export function stopAllSessions(): Promise<string[]> {
  return invoke<string[]>("stop_all_sessions");
}

/** CPU and memory per session, for the status bar's resources cluster. */
export function sessionResources(): Promise<ResourceReport> {
  return invoke<ResourceReport>("session_resources");
}

/**
 * One provider's newest quota reading, for the status bar's usage cluster.
 *
 * Null is an ordinary answer: most CLIs keep their limits in memory and write
 * nothing to disk. The meter shows the reason rather than a made-up number.
 */
export function providerUsage(providerId: string): Promise<UsageSample | null> {
  return invoke<UsageSample | null>("provider_usage", { providerId });
}

/** Reads token totals from the installed CLIs' own local session histories. */
export function tokenActivity(): Promise<TokenActivitySnapshot> {
  return invoke<TokenActivitySnapshot>("token_activity");
}

/**
 * Each new quota reading, the moment its provider writes one down.
 *
 * What makes the usage cluster live rather than polled. Every window listens,
 * because every window draws the same three meters.
 */
export function onUsageUpdate(
  handler: (update: UsageUpdate) => void,
): Promise<UnlistenFn> {
  return listen<UsageUpdate>("usage-update", (event) => handler(event.payload));
}

export function sessionCapacity(): Promise<SessionCapacity> {
  return invoke<SessionCapacity>("session_capacity");
}

export function confirmStartAll(
  count: number,
  detail: string,
): Promise<boolean> {
  return confirm(detail, {
    title: `Start ${count} terminal sessions?`,
    kind: "warning",
    okLabel: `Start ${count} sessions`,
  });
}

export function confirmStopAll(count: number): Promise<boolean> {
  return confirm(
    `Stop ${count} running terminal session${count === 1 ? "" : "s"}?\n\nEach one is asked to exit first and forced only if it does not. Processes FlagForge AI did not start are never touched.`,
    { title: "Stop all sessions", kind: "warning", okLabel: "Stop all" },
  );
}

/** Keystrokes for one explicit session. Never logged and never stored. */
export function writeRuntimeSessionInput(
  sessionId: string,
  data: string,
): Promise<void> {
  return invoke<void>("write_runtime_session_input", { sessionId, data });
}

/**
 * A whole prompt, pasted and then submitted once.
 *
 * Not the same thing as typing it: a TUI composer reads every newline in a
 * raw write as another Enter, so a multi-line prompt written that way is
 * submitted a line at a time. Rust brackets it as a paste and sends the
 * Enter on its own.
 */
export function submitRuntimeSessionPrompt(
  sessionId: string,
  prompt: string,
  displayText: string | null = null,
  skill: SkillTurnMetadata | null = null,
): Promise<void> {
  return invoke<void>("submit_runtime_session_prompt", {
    sessionId,
    prompt,
    displayText,
    skillMetadata: skill,
  });
}

/** Resolves and delivers one skill action to exactly one live terminal. */
export function submitRuntimeSessionSkill(
  sessionId: string,
  rawInput: string,
): Promise<ResolvedSkillInvocation> {
  return invoke<ResolvedSkillInvocation>("submit_runtime_session_skill", {
    sessionId,
    rawInput,
  });
}

export function resizeRuntimeSession(
  sessionId: string,
  columns: number,
  rows: number,
): Promise<void> {
  return invoke<void>("resize_runtime_session", { sessionId, columns, rows });
}

/**
 * Stops what a session is doing without ending it — the Ctrl-C a user would
 * press. What interrupting means is the CLI's own decision.
 */
export function interruptRuntimeSession(sessionId: string): Promise<void> {
  return invoke<void>("interrupt_runtime_session", { sessionId });
}

export function stopRuntimeSession(sessionId: string): Promise<void> {
  return invoke<void>("stop_runtime_session", { sessionId });
}

/** One session, as Rust knows it. Used to adopt a session started elsewhere. */
export function getRuntimeSession(
  sessionId: string,
): Promise<RuntimeSessionRecord | null> {
  return invoke<RuntimeSessionRecord | null>("get_runtime_session", {
    sessionId,
  });
}

export function runtimeSessionOutput(
  sessionId: string,
  fromSequence?: number,
): Promise<RuntimeOutputReplay | null> {
  return invoke<RuntimeOutputReplay | null>("runtime_session_output", {
    sessionId,
    fromSequence: fromSequence ?? null,
  });
}

export function listRuntimeSessions(): Promise<RuntimeSessionRecord[]> {
  return invoke<RuntimeSessionRecord[]>("list_runtime_sessions");
}

/* Every payload carries its own session id, so a listener can drop anything
 * that is not its own rather than rendering another session's output. */

export function onRuntimeOutput(
  handler: (event: RuntimeOutputEvent) => void,
): Promise<UnlistenFn> {
  return listen<RuntimeOutputEvent>("runtime-session-output", (event) =>
    handler(event.payload),
  );
}

export function onRuntimeStatus(
  handler: (event: RuntimeStatusEvent) => void,
): Promise<UnlistenFn> {
  return listen<RuntimeStatusEvent>("runtime-session-status", (event) =>
    handler(event.payload),
  );
}

export function onRuntimeExit(
  handler: (event: RuntimeExitEvent) => void,
): Promise<UnlistenFn> {
  return listen<RuntimeExitEvent>("runtime-session-exited", (event) =>
    handler(event.payload),
  );
}

/** Gets the retained activity for one exact runtime session. */
export function terminalActivity(
  sessionId: string,
): Promise<TerminalActivitySnapshot | null> {
  return invoke<TerminalActivitySnapshot | null>("terminal_activity", {
    sessionId,
  });
}

/** Overrides one terminal's automatic live header line. Empty resumes auto mode. */
export function setTerminalActivitySummary(
  sessionId: string,
  summary: string | null,
): Promise<TerminalActivitySnapshot> {
  return invoke<TerminalActivitySnapshot>("set_terminal_activity_summary", {
    sessionId,
    summary,
  });
}

/** Reads a bounded preview of one file this exact terminal recently changed. */
export function terminalActivityFile(
  sessionId: string,
  path: string,
): Promise<TerminalActivityFilePreview | null> {
  return invoke<TerminalActivityFilePreview | null>("terminal_activity_file", {
    sessionId,
    path,
  });
}

/** Activity updates are broadcast by Rust but always carry their session id. */
export function onTerminalActivity(
  handler: (event: TerminalActivitySnapshot) => void,
): Promise<UnlistenFn> {
  return listen<TerminalActivitySnapshot>("terminal-activity-changed", (event) =>
    handler(event.payload),
  );
}

/* --- stack tasks ---
 *
 * The renderer names ids and a prompt. The worktree path, branch, base commit
 * and port are all derived and validated in Rust; nothing here can point a
 * checkout anywhere.
 */

export function stackState(projectId: string): Promise<StackState> {
  return invoke<StackState>("stack_state", { projectId });
}

export function startStackTask(input: {
  projectId: string;
  workspaceConfigurationId: string;
  terminalConfigurationId: string;
  runtimeId: string;
  prompt: string;
  columns: number;
  rows: number;
}): Promise<StackTaskRecord> {
  return invoke<StackTaskRecord>("start_stack_task", { ...input });
}

/** Read-only. The agent's index, tree and refs are untouched. */
export function stackDiff(taskId: string): Promise<StackDiff> {
  return invoke<StackDiff>("stack_diff", { taskId });
}

export function stackHistory(taskId: string): Promise<StackHistory> {
  return invoke<StackHistory>("stack_history", { taskId });
}

export function checkpointStackTask(
  taskId: string,
  label: string,
): Promise<StackHistory> {
  return invoke<StackHistory>("checkpoint_stack_task", { taskId, label });
}

/** The state being left is checkpointed first; a rewind can be rewound. */
export function rewindStackTask(
  taskId: string,
  commit: string,
): Promise<StackHistory> {
  return invoke<StackHistory>("rewind_stack_task", { taskId, commit });
}

export function acceptStackTask(
  taskId: string,
  acceptOverride = false,
): Promise<StackTaskRecord> {
  return invoke<StackTaskRecord>("accept_stack_task", {
    taskId,
    acceptOverride,
  });
}

/** Long-running: resolves when the last check does. Stream via the event. */
export function runStackGate(taskId: string): Promise<StackGateResult> {
  return invoke<StackGateResult>("run_stack_gate", { taskId });
}

/** One prompt, several panes, one candidate per pane. Prepared in parallel. */
export function startStackRace(input: {
  projectId: string;
  workspaceConfigurationId: string;
  candidates: Array<{ terminalConfigurationId: string; runtimeId: string }>;
  prompt: string;
  columns: number;
  rows: number;
}): Promise<StackTaskRecord[]> {
  return invoke<StackTaskRecord[]>("start_stack_race", { ...input });
}

/**
 * Merges several attempts in order, re-verifying each against what the ones
 * before it landed. Long-running; stream progress via the event.
 */
export function runStackQueue(taskIds: string[]): Promise<StackQueueRun> {
  return invoke<StackQueueRun>("run_stack_queue", { taskIds });
}

export function onStackQueueUpdate(
  handler: (run: StackQueueRun) => void,
): Promise<UnlistenFn> {
  return listen<StackQueueRun>("stack-queue-update", (event) =>
    handler(event.payload),
  );
}

/** The winner lands under gate rules; every other candidate is discarded. */
export function finishStackRace(
  raceId: string,
  winnerTaskId: string,
  acceptOverride = false,
): Promise<StackTaskRecord[]> {
  return invoke<StackTaskRecord[]>("finish_stack_race", {
    raceId,
    winnerTaskId,
    acceptOverride,
  });
}

export function onStackGateUpdate(
  handler: (result: StackGateResult) => void,
): Promise<UnlistenFn> {
  return listen<StackGateResult>("stack-gate-update", (event) =>
    handler(event.payload),
  );
}

export function discardStackTask(taskId: string): Promise<StackTaskRecord> {
  return invoke<StackTaskRecord>("discard_stack_task", { taskId });
}

export function restoreStackTask(taskId: string): Promise<StackTaskRecord> {
  return invoke<StackTaskRecord>("restore_stack_task", { taskId });
}

export function cleanupStackOrphans(projectId: string): Promise<StackState> {
  return invoke<StackState>("cleanup_stack_orphans", { projectId });
}

export function onStackTaskUpdate(
  handler: (record: StackTaskRecord) => void,
): Promise<UnlistenFn> {
  return listen<StackTaskRecord>("stack-task-update", (event) =>
    handler(event.payload),
  );
}

/* --- manager ---
 *
 * The renderer names a workspace, a plan or an assignment. It never names an
 * executable, a flag, a session or — at dispatch — a piece of prompt text:
 * Rust reads all of those from what was saved and approved.
 */

export function managerCapacity(
  workspaceConfigurationId: string,
): Promise<WorkspaceCapacity> {
  return invoke<WorkspaceCapacity>("manager_capacity", {
    workspaceConfigurationId,
  });
}

export function buildManagerPlan(
  workspaceConfigurationId: string,
  userRequest: string,
  constraints: ManagerConstraints,
  maximumAgents: number | null,
  budgetPreference: BudgetPreference,
): Promise<ManagerProposal> {
  return invoke<ManagerProposal>("build_manager_plan", {
    workspaceConfigurationId,
    userRequest,
    constraints,
    maximumAgents,
    budgetPreference,
  });
}

export function updateManagerTask(
  requestId: string,
  taskId: string,
  edit: ManagerTaskEdit,
): Promise<ManagerTaskGraph> {
  return invoke<ManagerTaskGraph>("update_manager_task", {
    requestId,
    taskId,
    edit,
  });
}

export function removeManagerTask(
  requestId: string,
  taskId: string,
): Promise<ManagerTaskGraph> {
  return invoke<ManagerTaskGraph>("remove_manager_task", { requestId, taskId });
}

export function approveManagerPlan(
  requestId: string,
  sharedFolderAcknowledged: boolean,
): Promise<ManagerRequest> {
  return invoke<ManagerRequest>("approve_manager_plan", {
    requestId,
    sharedFolderAcknowledged,
  });
}

export function cancelManagerRequest(requestId: string): Promise<void> {
  return invoke<void>("cancel_manager_request", { requestId });
}

/** Starts one approved assignment's session, and only that one. */
export function launchManagerAgent(
  requestId: string,
  taskId: string,
): Promise<RuntimeSessionRecord> {
  return invoke<RuntimeSessionRecord>("launch_manager_agent", {
    requestId,
    taskId,
  });
}

/**
 * Sends one assignment's saved prompt to its own session. The text is read in
 * Rust from the approved record — it is deliberately not a parameter.
 */
export function dispatchManagerPrompt(
  requestId: string,
  taskId: string,
  userConfirmedReady: boolean,
): Promise<PromptDispatchRecord> {
  return invoke<PromptDispatchRecord>("dispatch_manager_prompt", {
    requestId,
    taskId,
    userConfirmedReady,
  });
}

export function managerState(
  workspaceConfigurationId: string,
): Promise<ManagerState> {
  return invoke<ManagerState>("manager_state", { workspaceConfigurationId });
}

export function confirmLaunchTeam(
  agents: number,
  runtimes: string,
): Promise<boolean> {
  return confirm(
    `Start ${agents} agent session${agents === 1 ? "" : "s"}?\n\n${runtimes}\n\nEach session uses your own Claude or ChatGPT account limits. Every permission prompt these CLIs show stays yours to answer — FlagForge AI never answers one for you.`,
    { title: "Approve and launch team", kind: "warning", okLabel: "Launch" },
  );
}

/* --- CLI Manager Brain ---
 *
 * The renderer picks a runtime id and a tier from fixed lists. It never
 * supplies a flag, a path, or the planning prompt: Rust builds all three.
 */

export function managerBrainOptions(
  workspaceConfigurationId: string,
  userRequest: string,
  intelligence: ManagerIntelligence,
  modelPreference: ManagerModelPreference,
): Promise<ManagerBrainOptions> {
  return invoke<ManagerBrainOptions>("manager_brain_options", {
    workspaceConfigurationId,
    userRequest,
    intelligence,
    modelPreference,
  });
}

/**
 * Builds FlagForge AI's own plan and, unless the user asked for that alone,
 * starts one CLI session to propose a better one. Returns the deterministic
 * plan immediately — the CLI's answer arrives through `managerBrainState`.
 */
export function startManagerBrain(
  workspaceConfigurationId: string,
  request: ManagerBrainRequestInput,
): Promise<ManagerProposal> {
  return invoke<ManagerProposal>("start_manager_brain", {
    workspaceConfigurationId,
    request,
  });
}

export function managerBrainState(
  requestId: string,
): Promise<ManagerBrainView> {
  return invoke<ManagerBrainView>("manager_brain_state", { requestId });
}

export function answerManagerQuestions(
  requestId: string,
  answers: UserAnswer[],
): Promise<void> {
  return invoke<void>("answer_manager_questions", { requestId, answers });
}

export function retryManagerBrain(
  requestId: string,
  runtimeId: string | null,
): Promise<void> {
  return invoke<void>("retry_manager_brain", { requestId, runtimeId });
}

export function useDeterministicPlan(requestId: string): Promise<void> {
  return invoke<void>("use_deterministic_plan", { requestId });
}

export function cancelManagerBrain(requestId: string): Promise<void> {
  return invoke<void>("cancel_manager_brain", { requestId });
}

/* --- the conversational Manager ---
 *
 * The renderer sends a workspace id and the words the user typed. It never
 * sends a prompt, a flag, a model id or a session id: Rust decides what the
 * message means, what to plan, what to launch and what to send, using exactly
 * the dispatcher and the approval gates that were already there.
 */

/**
 * Reads the conversation and, inside a plan the user already approved, lets
 * Rust push the dispatcher along: start what can start, send what can be sent.
 * Nothing before approval is touched by this.
 */
export function managerConversation(
  workspaceConfigurationId: string,
): Promise<ConversationView> {
  return invoke<ConversationView>("manager_conversation", {
    workspaceConfigurationId,
  });
}

/** One message from the user. Rust decides whether it plans, revises or corrects. */
export function sendManagerMessage(
  workspaceConfigurationId: string,
  text: string,
): Promise<ConversationView> {
  return invoke<ConversationView>("send_manager_message", {
    workspaceConfigurationId,
    text,
  });
}

/** Approves the plan and starts only the assignments with nothing to wait for. */
export function approveManagerProposal(
  workspaceConfigurationId: string,
  sharedFolderAcknowledged: boolean,
): Promise<ConversationView> {
  return invoke<ConversationView>("approve_manager_proposal", {
    workspaceConfigurationId,
    sharedFolderAcknowledged,
  });
}

/** Persists approval of an exact ProofSwarm snapshot and starts nothing. */
export function approveSwarmProposal(
  workspaceConfigurationId: string,
  requestId: string,
  proposalVersion: number,
): Promise<ConversationView> {
  return invoke<ConversationView>("approve_swarm_proposal", {
    workspaceConfigurationId,
    requestId,
    proposalVersion,
  });
}

export function getSwarmWorkspaceState(
  workspaceConfigurationId: string,
): Promise<SwarmWorkspaceState> {
  return invoke<SwarmWorkspaceState>("swarm_workspace_state", {
    workspaceConfigurationId,
  });
}

export function acknowledgeSwarmDirtyCheckout(
  workspaceConfigurationId: string,
  proposalId: string,
  proposalVersion: number,
  baseCommit: string,
): Promise<SwarmWorkspaceState> {
  return invoke<SwarmWorkspaceState>("acknowledge_swarm_dirty_checkout", {
    workspaceConfigurationId,
    proposalId,
    proposalVersion,
    baseCommit,
  });
}

export function prepareSwarmWorkspaces(
  workspaceConfigurationId: string,
  proposalId: string,
  proposalVersion: number,
): Promise<SwarmWorkspaceState> {
  return invoke<SwarmWorkspaceState>("prepare_swarm_workspaces", {
    workspaceConfigurationId,
    proposalId,
    proposalVersion,
  });
}

export function cleanupSwarmWorktree(
  workspaceConfigurationId: string,
  worktreeId: string,
  confirmUnmerged: boolean,
): Promise<SwarmWorkspaceState> {
  return invoke<SwarmWorkspaceState>("cleanup_swarm_worktree", {
    workspaceConfigurationId,
    worktreeId,
    confirmUnmerged,
  });
}

export function archiveSwarmOrphan(
  workspaceConfigurationId: string,
  orphanPath: string,
): Promise<SwarmWorkspaceState> {
  return invoke<SwarmWorkspaceState>("archive_swarm_orphan", { workspaceConfigurationId, orphanPath });
}

export function deleteSwarmOrphan(
  workspaceConfigurationId: string,
  orphanPath: string,
  confirmUnmerged: boolean,
): Promise<SwarmWorkspaceState> {
  return invoke<SwarmWorkspaceState>("delete_swarm_orphan", { workspaceConfigurationId, orphanPath, confirmUnmerged });
}

export function getSwarmDashboard(workspaceConfigurationId: string): Promise<SwarmDashboard> {
  return invoke<SwarmDashboard>("swarm_dashboard", { workspaceConfigurationId });
}

export function getSwarmMessageHistory(
  workspaceConfigurationId: string,
  beforeMessageId: string,
  limit = 300,
): Promise<AgentMessage[]> {
  return invoke<AgentMessage[]>("swarm_message_history", {
    workspaceConfigurationId,
    beforeMessageId,
    limit,
  });
}

export function getSwarmMessageContent(
  workspaceConfigurationId: string,
  messageId: string,
): Promise<string> {
  return invoke<string>("swarm_message_content", { workspaceConfigurationId, messageId });
}

export function launchSwarm(
  workspaceConfigurationId: string,
  proposalId: string,
  proposalVersion: number,
): Promise<SwarmDashboard> {
  return invoke<SwarmDashboard>("launch_swarm", {
    workspaceConfigurationId,
    proposalId,
    proposalVersion,
  });
}

/**
 * Starts a direct squad: five agents, five PTYs, one directory.
 *
 * Unlike `launchSwarm` this consults no proposal and prepares no worktree —
 * the operator approved this run by launching it, and the whole squad shares
 * the chosen checkout so it can see its own work.
 */
export function launchSquad(
  workspaceConfigurationId: string,
  spec: SquadLaunchSpec,
): Promise<SwarmDashboard> {
  return invoke<SwarmDashboard>("launch_squad", { workspaceConfigurationId, spec });
}

/**
 * Advances a swarm. Idle passes return null so the renderer does not receive a
 * full dashboard when there is nothing new to paint.
 */
export function advanceSwarm(
  workspaceConfigurationId: string,
): Promise<SwarmDashboard | null> {
  return invoke<SwarmDashboard | null>("advance_swarm", { workspaceConfigurationId });
}

/** Brings one agent's pane back up in place, keeping its handle and board. */
export function restartSquadAgent(
  workspaceConfigurationId: string,
  agentId: string,
): Promise<SwarmDashboard> {
  return invoke<SwarmDashboard>("restart_squad_agent", { workspaceConfigurationId, agentId });
}

/**
 * Bounded fuzzy path search for the mission box's `@`-picker.
 *
 * Returns project-relative forward-slashed paths. The walk skips the usual
 * generated directories and stops early, so an `@` in a large repository stays
 * a keystroke rather than a scan.
 */
export function searchProjectPaths(
  projectId: string,
  query: string,
  limit: number,
): Promise<string[]> {
  return invoke<string[]>("search_project_paths", { projectId, query, limit });
}

export function sendSwarmMessage(
  workspaceConfigurationId: string,
  recipientAgentIds: string[],
  content: string,
  /** Interrupt the recipient rather than waiting for its current turn to end. */
  urgent = false,
): Promise<SwarmDashboard> {
  return invoke<SwarmDashboard>("send_swarm_message", {
    workspaceConfigurationId,
    recipientAgentIds,
    content,
    urgent,
  });
}

export function acknowledgeSwarmMessage(
  workspaceConfigurationId: string,
  messageId: string,
): Promise<SwarmDashboard> {
  return invoke<SwarmDashboard>("acknowledge_swarm_message", { workspaceConfigurationId, messageId });
}

export function confirmSwarmCriterion(
  workspaceConfigurationId: string,
  criterionId: string,
  confirmed: boolean,
  note: string | null,
): Promise<SwarmDashboard> {
  return invoke<SwarmDashboard>("confirm_swarm_criterion", {
    workspaceConfigurationId,
    criterionId,
    confirmed,
    note,
  });
}

export function retrySwarmTask(workspaceConfigurationId: string, taskId: string): Promise<SwarmDashboard> {
  return invoke<SwarmDashboard>("retry_swarm_task", { workspaceConfigurationId, taskId });
}

export function cancelSwarmTask(workspaceConfigurationId: string, taskId: string): Promise<SwarmDashboard> {
  return invoke<SwarmDashboard>("cancel_swarm_task", { workspaceConfigurationId, taskId });
}

export function resumeSwarmAgent(workspaceConfigurationId: string, agentId: string): Promise<SwarmDashboard> {
  return invoke<SwarmDashboard>("resume_swarm_agent", { workspaceConfigurationId, agentId });
}

export function prepareSwarmIntegration(workspaceConfigurationId: string): Promise<SwarmDashboard> {
  return invoke<SwarmDashboard>("prepare_swarm_integration", { workspaceConfigurationId });
}

export function continueSwarmIntegration(workspaceConfigurationId: string): Promise<SwarmDashboard> {
  return invoke<SwarmDashboard>("continue_swarm_integration", { workspaceConfigurationId });
}

export function approveSwarmMerge(workspaceConfigurationId: string): Promise<SwarmDashboard> {
  return invoke<SwarmDashboard>("approve_swarm_merge", { workspaceConfigurationId });
}

export function rollbackSwarmMerge(workspaceConfigurationId: string): Promise<SwarmDashboard> {
  return invoke<SwarmDashboard>("rollback_swarm_merge", { workspaceConfigurationId });
}

export function abandonSwarmIntegration(workspaceConfigurationId: string): Promise<SwarmDashboard> {
  return invoke<SwarmDashboard>("abandon_swarm_integration", { workspaceConfigurationId });
}

export function exportSwarmProof(workspaceConfigurationId: string): Promise<SwarmDashboard> {
  return invoke<SwarmDashboard>("export_swarm_proof", { workspaceConfigurationId });
}

/** Stores the advanced settings. Starts nothing and sends nothing. */
export function updateConversationSettings(
  workspaceConfigurationId: string,
  settings: ConversationSettingsInput,
): Promise<ManagerConversation> {
  return invoke<ManagerConversation>("update_conversation_settings", {
    workspaceConfigurationId,
    settings,
  });
}

/**
 * Answers one question the Manager asked, and re-plans with it.
 *
 * The renderer names a question id and option ids. Rust checks that the
 * question is one it asked, that it belongs to this conversation's live
 * request, and that every option was actually offered — an answer is what
 * unlocks a destructive plan, so none of that is taken on trust.
 */
export function answerClarification(
  workspaceConfigurationId: string,
  questionId: string,
  selectedOptionIds: string[],
  customAnswer: string | null,
): Promise<ConversationView> {
  return invoke<ConversationView>("answer_clarification", {
    workspaceConfigurationId,
    questionId,
    selectedOptionIds,
    customAnswer,
  });
}

/**
 * Allocates a terminal, launches the CLI, waits for readiness, writes the
 * approved prompt and submits it — all in Rust.
 *
 * The renderer names a request and an assignment. It cannot supply the prompt,
 * the session, the terminal, or a key sequence: every one of those is resolved
 * from records Rust wrote itself, which is what keeps this from being a
 * "type anything into any terminal" primitive.
 */
export function executeManagerAssignment(
  requestId: string,
  taskId: string,
): Promise<PromptDispatchRecord> {
  return invoke<PromptDispatchRecord>("execute_manager_assignment", {
    requestId,
    taskId,
  });
}

/** Stops the Manager. Never claims a running agent's work was undone. */
export function stopManagerConversation(
  workspaceConfigurationId: string,
): Promise<ConversationView> {
  return invoke<ConversationView>("stop_manager_conversation", {
    workspaceConfigurationId,
  });
}

/**
 * One person's judgement on one manual acceptance criterion.
 *
 * The criterion id is one FlagForge AI put on the screen; Rust re-checks that it
 * belongs to this workspace's own live request and is genuinely waiting on a
 * person before it accepts an answer. One call settles one criterion.
 */
export function confirmVerificationCriterion(
  workspaceConfigurationId: string,
  criterionId: string,
  confirmed: boolean,
  note: string | null,
): Promise<ConversationView> {
  return invoke<ConversationView>("confirm_verification_criterion", {
    workspaceConfigurationId,
    criterionId,
    confirmed,
    note,
  });
}

// --- Built-in editor -------------------------------------------------------

/** One level of the project tree. `path` is project-relative; "" is the root. */
export function listProjectDirectory(
  projectId: string,
  path: string,
): Promise<DirectoryListing> {
  return invoke<DirectoryListing>("list_project_directory", { projectId, path });
}

export function readProjectFile(
  projectId: string,
  path: string,
): Promise<FileContent> {
  return invoke<FileContent>("read_project_file", { projectId, path });
}

/**
 * Saves a buffer, passing back the timestamp it was opened with.
 *
 * Agents write into the same checkout the editor is showing, so Rust refuses
 * the write when the file moved on underneath it rather than letting a stale
 * buffer erase an agent's work.
 */
export function writeProjectFile(
  projectId: string,
  path: string,
  text: string,
  expectedModifiedAt: number | null,
  expectedRevision: string,
): Promise<FileContent> {
  return invoke<FileContent>("write_project_file", {
    projectId,
    path,
    text,
    expectedModifiedAt,
    expectedRevision,
  });
}

export function createProjectEntry(
  projectId: string,
  path: string,
  kind: FileEntryKind,
): Promise<string> {
  return invoke<string>("create_project_entry", { projectId, path, kind });
}

export function renameProjectEntry(
  projectId: string,
  from: string,
  to: string,
): Promise<string> {
  return invoke<string>("rename_project_entry", { projectId, from, to });
}

/** Removes one file, or one folder that is already empty. Never recursive. */
export function deleteProjectEntry(
  projectId: string,
  path: string,
): Promise<void> {
  return invoke<void>("delete_project_entry", { projectId, path });
}

// --- Built-in browser ------------------------------------------------------

/** Opens or navigates the page, and puts it where the panel is. */
export function openBrowserView(url: string, bounds: ViewBounds, tabId?: string, navigate = true): Promise<void> {
  return invoke<void>("open_browser_view", { url, bounds, tabId, navigate });
}

/**
 * Moves the page to match the panel.
 *
 * A child webview floats above the HTML instead of flowing with it, so the
 * panel's rectangle has to be pushed down on every resize — this is what keeps
 * the page glued to its frame.
 */
export function moveBrowserView(bounds: ViewBounds): Promise<void> {
  return invoke<void>("move_browser_view", { bounds });
}

/** Takes the page off screen without losing it. */
export function hideBrowserView(): Promise<void> {
  return invoke<void>("hide_browser_view");
}

export function closeBrowserView(tabId?: string): Promise<void> {
  return invoke<void>("close_browser_view", { tabId });
}

export function browserHistory(
  action: "back" | "forward" | "reload",
): Promise<void> {
  return invoke<void>("browser_history", { action });
}

/** Turns the element picker on or off inside the page. */
export function setDesignPicker(enabled: boolean): Promise<void> {
  return invoke<void>("set_design_picker", { enabled });
}

/**
 * Asks the page whether an element was picked since the last ask.
 *
 * Polled, because the page has no way to call FlagForge AI — which is the point:
 * a site you browse gets no callable surface into the app.
 */
export function takeDesignSelection(): Promise<DesignSelection | null> {
  return invoke<DesignSelection | null>("take_design_selection");
}

/** Copies a file the user picked into the project's attachments folder. */
export function attachProjectFile(
  projectId: string,
  source: string,
): Promise<string> {
  return invoke<string>("attach_project_file", { projectId, source });
}

/** The native file picker, for attaching a file to a design request. */
export async function pickAttachment(): Promise<string | null> {
  return invoke<string | null>("pick_attachment");
}

/* --- automations ---
 *
 * The renderer names automations and runs by id and supplies drafts; every
 * schedule computation, worktree, process and verification command lives in
 * Rust. Nothing here can name an executable, a flag or a path.
 */

export function automationsState(): Promise<AutomationsState> {
  return invoke<AutomationsState>("automations_state");
}

export function createAutomation(
  draft: AutomationDraftInput,
): Promise<AutomationRecord> {
  return invoke<AutomationRecord>("create_automation", { draft });
}

export function updateAutomation(
  id: string,
  draft: AutomationDraftInput,
): Promise<AutomationRecord> {
  return invoke<AutomationRecord>("update_automation", { id, draft });
}

export function setAutomationEnabled(
  id: string,
  enabled: boolean,
): Promise<AutomationRecord> {
  return invoke<AutomationRecord>("set_automation_enabled", { id, enabled });
}

export function deleteAutomation(id: string): Promise<void> {
  return invoke<void>("delete_automation", { id });
}

export function runAutomationNow(id: string): Promise<AutomationRunRecord> {
  return invoke<AutomationRunRecord>("run_automation_now", { id });
}

export function cancelAutomationRun(runId: string): Promise<void> {
  return invoke<void>("cancel_automation_run", { runId });
}

export function automationRunDiff(runId: string): Promise<StackDiff> {
  return invoke<StackDiff>("automation_run_diff", { runId });
}

export function automationRunProof(runId: string): Promise<AutomationProof> {
  return invoke<AutomationProof>("automation_run_proof", { runId });
}

export function approveAutomationRun(
  runId: string,
): Promise<AutomationRunRecord> {
  return invoke<AutomationRunRecord>("approve_automation_run", { runId });
}

export function discardAutomationRun(
  runId: string,
): Promise<AutomationRunRecord> {
  return invoke<AutomationRunRecord>("discard_automation_run", { runId });
}

export function onAutomationUpdate(
  handler: (record: AutomationRecord) => void,
): Promise<UnlistenFn> {
  return listen<AutomationRecord>("automation-update", (event) =>
    handler(event.payload),
  );
}

export function onAutomationRunUpdate(
  handler: (run: AutomationRunRecord) => void,
): Promise<UnlistenFn> {
  return listen<AutomationRunRecord>("automation-run-update", (event) =>
    handler(event.payload),
  );
}

export function onAutomationRemoved(
  handler: (id: string) => void,
): Promise<UnlistenFn> {
  return listen<string>("automation-removed", (event) =>
    handler(event.payload),
  );
}

/** The OS-native confirmation for deleting an automation. */
export function confirmAutomationRemoval(name: string): Promise<boolean> {
  return confirm(
    `Delete “${name}”? Its run history goes with it. Worktrees already awaiting approval are kept until you resolve them.`,
    { title: "Delete routine", kind: "warning", okLabel: "Delete" },
  );
}

/* --- proofcheck ---
 *
 * The renderer supplies a spec and names runs by id; the webview, every
 * navigation, every measurement and the scoring all live in Rust. Credentials
 * in a spec exist for that run only and are never stored.
 */

export function proofcheckState(): Promise<ProofCheckState> {
  return invoke<ProofCheckState>("proofcheck_state");
}

export function startProofCheck(
  spec: ProofCheckSpecInput,
): Promise<ProofCheckRunRecord> {
  return invoke<ProofCheckRunRecord>("start_proofcheck", { spec });
}

/** Re-runs a finished run's stored configuration, unauthenticated —
 * credentials were never stored, so a re-run cannot replay them. */
export function rerunProofCheck(id: string): Promise<ProofCheckRunRecord> {
  return invoke<ProofCheckRunRecord>("rerun_proofcheck", { id });
}

export function cancelProofCheckRun(id: string): Promise<ProofCheckRunRecord> {
  return invoke<ProofCheckRunRecord>("cancel_proofcheck_run", { id });
}

export function deleteProofCheckRun(id: string): Promise<void> {
  return invoke<void>("delete_proofcheck_run", { id });
}

export function onProofCheckRunUpdate(
  handler: (run: ProofCheckRunRecord) => void,
): Promise<UnlistenFn> {
  return listen<ProofCheckRunRecord>("proofcheck-run-update", (event) =>
    handler(event.payload),
  );
}

export function onProofCheckRunRemoved(
  handler: (id: string) => void,
): Promise<UnlistenFn> {
  return listen<string>("proofcheck-run-removed", (event) =>
    handler(event.payload),
  );
}

/** The OS-native confirmation for deleting a ProofCheck run. */
export function confirmProofCheckRemoval(label: string): Promise<boolean> {
  return confirm(
    `Delete ${label}? Its findings and evidence go with it.`,
    { title: "Delete ProofCheck run", kind: "warning", okLabel: "Delete" },
  );
}

/* --- proofcheck 2.0: project-directory scanning ---
 *
 * A workspace remembers a project directory and its scan history. The renderer
 * picks the directory once (native picker), names workspaces and scans by id,
 * and reads state; discovery, the scanners, the agents and the scoring all run
 * in Rust. Nothing here names an executable, a flag or a path the backend does
 * not re-validate. */

export interface ProofCheckWorkspacesState {
  workspaces: ProofCheckWorkspace[];
}

export function proofcheckWorkspacesState(): Promise<ProofCheckWorkspacesState> {
  return invoke<ProofCheckWorkspacesState>("proofcheck_workspaces_state");
}

export function createProofCheckWorkspace(
  name: string,
  directory: string,
): Promise<ProofCheckWorkspace> {
  return invoke<ProofCheckWorkspace>("create_proofcheck_workspace", {
    name,
    directory,
  });
}

export function refreshProofCheckWorkspace(
  id: string,
): Promise<ProofCheckWorkspace> {
  return invoke<ProofCheckWorkspace>("refresh_proofcheck_workspace", { id });
}

export function deleteProofCheckWorkspace(id: string): Promise<void> {
  return invoke<void>("delete_proofcheck_workspace", { id });
}

export function startProofCheckScan(
  workspaceId: string,
  mode: ScanMode,
  allowProjectCommands = false,
  runtimeTarget: { scheme: string; host: string; port: number } | null = null,
): Promise<ProjectScan> {
  return invoke<ProjectScan>("start_proofcheck_scan", {
    workspaceId,
    mode,
    allowProjectCommands,
    runtimeTarget,
  });
}

export function cancelProofCheckScan(scanId: string): Promise<void> {
  return invoke<void>("cancel_proofcheck_scan", { scanId });
}

export function setProofCheckTriage(
  workspaceId: string,
  scanId: string,
  findingId: string,
  triage: ScanTriage,
): Promise<ProjectScan> {
  return invoke<ProjectScan>("set_proofcheck_triage", {
    workspaceId,
    scanId,
    findingId,
    triage,
  });
}

export function onProofCheckWorkspaceUpdate(
  handler: (workspace: ProofCheckWorkspace) => void,
): Promise<UnlistenFn> {
  return listen<ProofCheckWorkspace>("proofcheck-workspace-update", (event) =>
    handler(event.payload),
  );
}

export function onProofCheckWorkspaceRemoved(
  handler: (id: string) => void,
): Promise<UnlistenFn> {
  return listen<string>("proofcheck-workspace-removed", (event) =>
    handler(event.payload),
  );
}

export function onProofCheckScanUpdate(
  handler: (update: ScanUpdate) => void,
): Promise<UnlistenFn> {
  return listen<ScanUpdate>("proofcheck-scan-update", (event) =>
    handler(event.payload),
  );
}

/** The OS-native confirmation for deleting a ProofCheck workspace. */
export function confirmProofCheckWorkspaceRemoval(
  label: string,
): Promise<boolean> {
  return confirm(
    `Delete ${label}? Its scan history goes with it. The project directory is not touched.`,
    { title: "Delete ProofCheck workspace", kind: "warning", okLabel: "Delete" },
  );
}

/* --- Account session and billing -------------------------------------------
   Signing in happens on the website, not here: Rust opens the browser, the
   site hands a session back over a one-time localhost callback, and Rust
   validates and stores it.
   The renderer only ever sees the redacted view. */

export function authSession(): Promise<SessionView> {
  return invoke<SessionView>("auth_session");
}

/** Trades an email and a password for a session, stored on the Rust side. */
export function authSignIn(email: string, password: string): Promise<SessionView> {
  return invoke<SessionView>("auth_sign_in", { email, password });
}

export function authOpenCheckout(cycle: BillingCycle): Promise<void> {
  return invoke<void>("auth_open_checkout", { cycle });
}

/** The site's sign-in page, with a one-time browser-session handoff. */
export function authOpenSignIn(): Promise<void> {
  return invoke<void>("auth_open_sign_in");
}

/** The site's create-account page, with a one-time browser-session handoff. */
export function authOpenSignUp(): Promise<void> {
  return invoke<void>("auth_open_sign_up");
}

/** The site's password-reset page, in the default browser. */
export function authOpenReset(): Promise<void> {
  return invoke<void>("auth_open_reset");
}

export function authRefresh(): Promise<SessionView> {
  return invoke<SessionView>("auth_refresh");
}

export function authSignOut(): Promise<SessionView> {
  return invoke<SessionView>("auth_sign_out");
}

/** Emitted after the stored session changes, from sign-in, refresh or sign-out. */
export function onSessionChanged(
  handler: (session: SessionView) => void,
): Promise<UnlistenFn> {
  return listen<SessionView>("auth-changed", (event) => handler(event.payload));
}
