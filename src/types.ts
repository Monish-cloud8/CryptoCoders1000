/**
 * Mirrors of the Rust structs. Every one of these is produced in Rust and only
 * read here — the renderer has no filesystem access of its own.
 */

/** What inspecting a folder tells us about it. Produced in Rust, never in the UI. */
export interface ProjectDetectionResult {
  isGitRepo: boolean;
  languages: string[];
  framework: string | null;
  isEmpty: boolean;
}

/** The single source of truth for a project. Lives in the workspace. */
export interface ProjectRecord {
  id: string;
  canonicalPath: string;
  name: string;
  createdAt: number;
  lastOpenedAt: number;
  languages: string[];
  frameworks: string[];
  isGitRepository: boolean;
  lastDetectionAt: number;
  detectionWarnings: string[];
  folderAccessible: boolean;
}

export type TaskStatus = "draft" | "planned";

/** One request typed into the task field, saved per project. */
export interface TaskRequest {
  id: string;
  projectPath: string;
  prompt: string;
  createdAt: number;
  updatedAt: number;
  status: TaskStatus;
}

/** One node of the depth- and count-limited project tree. */
export interface FileTreeEntry {
  /** Always relative to the project root. */
  path: string;
  name: string;
  isDirectory: boolean;
  depth: number;
}

/** A file the deterministic selector picked, with an optional bounded excerpt. */
export interface RelevantFile {
  relativePath: string;
  reasons: string[];
  relevanceScore: number;
  language: string | null;
  sizeBytes: number;
  /** Line-numbered excerpt, or null when the file was not opened. */
  contentPreview: string | null;
  contentTruncated: boolean;
  /** 1-based inclusive range of the excerpt; 0 when there is none. */
  startLine: number;
  endLine: number;
  warnings: string[];
}

export interface ChangedFile {
  path: string;
  status: "conflicted" | "staged" | "modified" | "deleted" | "untracked";
}

/** Repository status read through libgit2 — never a shell. */
export interface GitContext {
  isRepository: boolean;
  currentBranch: string | null;
  headCommitShort: string | null;
  hasUncommittedChanges: boolean;
  stagedFileCount: number;
  modifiedFileCount: number;
  untrackedFileCount: number;
  conflictedFileCount: number;
  changedFilesPreview: ChangedFile[];
  repositoryWarnings: string[];
}

/** Every bound the Rust context pipeline obeys. */
export interface ContextLimits {
  maxReadBytes: number;
  maxWalkDepth: number;
  maxTreeDepth: number;
  maxTreeEntries: number;
  maxScannedEntries: number;
  maxCandidateFiles: number;
  maxRelevantFiles: number;
  maxFilesWithContent: number;
  maxExcerptChars: number;
  maxTotalContextChars: number;
  excerptContextLines: number;
  maxLineChars: number;
  maxDeclarationsPerFile: number;
  maxChangedFilesPreview: number;
  largeProjectEntries: number;
}

/** Everything FlagForge AI learned about a project without changing it. */
export interface ProjectContext {
  projectPath: string;
  projectName: string;
  languages: string[];
  frameworks: string[];
  git: GitContext;
  importantFiles: string[];
  limitedFileTree: FileTreeEntry[];
  treeTruncated: boolean;
  likelyBuildCommands: string[];
  likelyTestCommands: string[];
  relevantFiles: RelevantFile[];
  contextWarnings: string[];
  totalEntriesScanned: number;
  isLargeProject: boolean;
  relevanceConfidenceLow: boolean;
  /** Source excerpts used, measured in characters. */
  totalContextChars: number;
  contextLimitReached: boolean;
  limits: ContextLimits;
}

export type TaskComplexity = "low" | "medium" | "high";

export type ModelTier = "economy" | "balanced" | "advanced";

export interface TaskClassification {
  complexity: TaskComplexity;
  /** 0 to 1. */
  confidence: number;
  reasons: string[];
  estimatedAffectedFiles: number;
  sensitiveAreas: string[];
  touchesSensitiveArea: boolean;
}

export interface ModelDecision {
  selectedTier: ModelTier;
  selectedProviderId: string;
  selectedModelId: string;
  complexity: TaskComplexity;
  reasons: string[];
  confidence: number;
  /** Characters of file excerpt actually included in the context. */
  sourceExcerptCharacters: number;
  /** Estimated complete planning context, including non-excerpt inputs. */
  estimatedCompleteContextCharacters: number;
  /** The tier to escalate to when an upgrade condition is met. */
  fallbackTier: ModelTier;
  fallbackProviderId: string | null;
  fallbackModelId: string | null;
  upgradeConditions: string[];
}

/** A file the plan expects to change, with the evidence that put it there. */
export interface AffectedArea {
  path: string;
  reason: string;
}

export interface ImplementationStep {
  order: number;
  title: string;
  detail: string;
  area: string;
}

export interface AcceptanceCriterion {
  id: string;
  statement: string;
  howToVerify: string;
}

export interface PlanRisk {
  id: string;
  description: string;
  severity: "low" | "medium" | "high";
  mitigation: string;
}

export interface TaskPlan {
  id: string;
  taskRequestId: string;
  summary: string;
  assumptions: string[];
  likelyAffectedAreas: AffectedArea[];
  implementationSteps: ImplementationStep[];
  acceptanceCriteria: AcceptanceCriterion[];
  risks: PlanRisk[];
  verificationStrategy: string[];
  selectedModelTier: ModelTier;
  generatedAt: number;
  /** Always empty in this milestone — planning never edits the project. */
  changedFiles: string[];
  notices: string[];
  isMock: boolean;
}

/** One complete planning run. */
export interface PlanResult {
  taskRequest: TaskRequest;
  context: ProjectContext;
  classification: TaskClassification;
  decision: ModelDecision;
  plan: TaskPlan;
}

/** What FlagForge AI remembers about a project between sessions. */
export interface ProjectTaskState {
  draft: TaskRequest | null;
  latestPlan: PlanResult | null;
}

export const MIN_PROMPT_CHARS = 5;
export const MAX_PROMPT_CHARS = 4000;

export const TIER_LABELS: Record<ModelTier, string> = {
  economy: "Economy",
  balanced: "Balanced",
  advanced: "Advanced",
};

export const COMPLEXITY_LABELS: Record<TaskComplexity, string> = {
  low: "Low complexity",
  medium: "Medium complexity",
  high: "High complexity",
};

/* --- providers, models and credentials --- */

export type CostClass = "none" | "low" | "medium" | "high";
export type SpeedClass = "instant" | "fast" | "standard" | "deliberate";
export type DeprecationStatus = "current" | "deprecated" | "retired";

export interface ModelEntry {
  providerId: string;
  /** Stable id, never a label. */
  modelId: string;
  displayName: string;
  tier: ModelTier;
  enabled: boolean;
  supportsPlanning: boolean;
  supportsToolUse: boolean;
  supportsVision: boolean;
  maximumContextTokens: number;
  relativeCostClass: CostClass;
  speedClass: SpeedClass;
  deprecationStatus: DeprecationStatus;
}

export interface ProviderEntry {
  providerId: string;
  displayName: string;
  enabled: boolean;
  availableForPlanning: boolean;
  requiresCredentials: boolean;
  summary: string;
}

export interface ModelCatalog {
  providers: ProviderEntry[];
  models: ModelEntry[];
}

/** Everything the renderer is ever told about a credential. Never the key. */
export interface CredentialStatus {
  providerId: string;
  configured: boolean;
  enabled: boolean;
  validationStatus: string;
  providerAvailability: string;
  lastFourCharacters: string | null;
  errorSummary: string | null;
}

export type RemoteDiagnosticCode =
  | "listener_started"
  | "listener_stopped"
  | "connection_opened"
  | "server_busy"
  | "handshake_started"
  | "protocol_incompatible"
  | "pre_auth_timeout"
  | "authentication_rejected"
  | "authenticated"
  | "frame_rejected"
  | "replay_rejected"
  | "heartbeat_timeout"
  | "device_revoked"
  | "connection_closed";

export interface RemoteDiagnosticEvent {
  timestampMs: number;
  code: RemoteDiagnosticCode;
  deviceId: string | null;
  remoteAddr: string | null;
  detail: string | null;
}

export interface RemotePairedDevice {
  deviceId: string;
  name: string;
  platform: string | null;
  scopes: string[];
  createdAtMs: number;
  pairingExpiresAtMs: number | null;
  activatedAtMs: number | null;
  lastSeenAtMs: number | null;
  lastTransport: string | null;
  revokedAtMs: number | null;
}

/** Safe renderer-facing state for both local and relay Remote Access paths. */
export interface RemoteAccessSnapshot {
  enabled: boolean;
  configured: boolean;
  deviceId: string | null;
  relayUrl: string | null;
  /** Legacy aggregate reachability field retained for older consumers. */
  online: boolean;
  relayOnline: boolean;
  directPort: number;
  /** A listener is bound, even when no usable LAN address is currently advertised. */
  directListenerReady: boolean;
  /** At least one usable Direct candidate is available for a new secure pairing. */
  directPairingAvailable: boolean;
  /** Relay is configured with the trusted V2 origin and currently online. */
  relayPairingAvailable: boolean;
  /** True when at least one secure transport can create a V2 pairing offer. */
  pairingAvailable: boolean;
  pairingModes: Array<"direct" | "relay">;
  localReady: boolean;
  localEndpoints: string[];
  identityPublicKey: string | null;
  identityFingerprint: string | null;
  protocolVersion: number;
  channelVersion: number;
  connectedDeviceIds: string[];
  connectedCount: number;
  diagnostics: RemoteDiagnosticEvent[];
  pairedDevices: RemotePairedDevice[];
  relayError: string | null;
  directError: string | null;
  lastError: string | null;
}

export type RemoteAccessStatus = RemoteAccessSnapshot;

/** Host-owned iOS Simulator standing. Produced in Rust; the renderer never shells out. */
export interface SimulatorPermissionStatus {
  screenRecording: boolean;
  accessibility: boolean;
  xcode: boolean;
  iosRuntime: boolean;
  macos: boolean;
}

export interface SimulatorDevice {
  udid: string;
  name: string;
  state: string;
  isAvailable: boolean;
  runtimeId: string;
  osVersion: string;
  dataPath: string | null;
}

export interface SimulatorRuntime {
  identifier: string;
  name: string;
  version: string;
  isAvailable: boolean;
  persistentOverrides: boolean;
}

export interface SimulatorCategory {
  id: string;
  name: string;
  description: string;
  downside: string;
  approxMemoryMb: number;
  labels: string[];
}

export interface SimulatorFeature {
  id: string;
  name: string;
  labels: string[];
}

export interface SimulatorSlimStatus {
  udid: string;
  booted: boolean;
  persistent: boolean;
  managedDisabled: number;
  managedTotal: number;
  profile: string;
  missing: string[];
  extra: string[];
  verified: boolean;
}

export interface SimulatorDoctorReport {
  udid: string;
  ok: boolean;
  profile: string;
  features: Array<{
    id: string;
    name: string;
    ok: boolean;
    disabled: string[];
  }>;
}

export interface SimulatorMeasurement {
  processes: number;
  bytes: number;
  cpuPercent: number;
  diskBytes: number | null;
}

export interface SimulatorResources {
  measurement: SimulatorMeasurement;
  comparison: {
    before: SimulatorMeasurement | null;
    after: SimulatorMeasurement;
    savedBytes: number | null;
    cpuImproved: boolean | null;
  };
  capturedAtMs: number;
}

export interface SimulatorDisplayStatus {
  udid: string | null;
  running: boolean;
  policy: "hidden" | "minimized" | "unfocused" | "idle" | "interactive";
  fps: number;
  windowId: number | null;
  width: number;
  height: number;
  path: string;
  screenRecording: boolean;
}

export interface SimulatorWorkspace {
  available: boolean;
  reason: string | null;
  permissions: SimulatorPermissionStatus;
  devices: SimulatorDevice[];
  runtimes: SimulatorRuntime[];
  deviceTypes: Array<{ identifier: string; name: string }>;
  categories: SimulatorCategory[];
  features: SimulatorFeature[];
  pool: Array<{
    udid: string;
    name: string;
    runtime: string;
    profile: string;
    agentId: string | null;
    watched: boolean;
  }>;
  display: SimulatorDisplayStatus;
}

export interface SimulatorProjectConfig {
  profile: string;
  requires: string[];
  device: string | null;
  runtime: string | null;
  keepFeatures: string[];
}

/** Host-owned computer use standing. Grants and driver state are never invented. */
export interface ComputerUseStatus {
  enabled: boolean;
  allowRemoteComputerUse: boolean;
  accessibility: boolean;
  screenRecording: boolean;
  driverPath: string | null;
  daemonRunning: boolean;
  ready: boolean;
  reason: string | null;
}

/** The existing relay response, retained only long enough to build the QR. */
export interface RemotePairingCredential {
  credential: string;
  expiresAt: number;
}

export interface RemotePairingOfferV2 {
  type: "proofstack.remote.pair";
  version: 2;
  desktopId: string;
  desktopName: string | null;
  secureDeviceId: string;
  secureCredential: string;
  directCandidates: string[];
  relay: {
    enabled: boolean;
    endpoint: string | null;
    pairingCredential: string | null;
  };
  serverPublicKey: string;
  serverFingerprint: string | null;
  protocolVersion: number;
  minCompatibleVersion: number;
  secureChannelVersion: number;
  expiresAt: number;
}

export interface DirectDeviceRevokeResult {
  revoked: boolean;
  terminatedConnections: number;
  terminatedRelayClients: number;
  relayError: string | null;
}

/** Exact version-2 payload consumed by FlagForge AI Mobile's QR scanner. */
export interface RemotePairingQrPayload {
  type: "proofstack.remote.pair";
  version: 2;
  desktopId: string;
  desktopName?: string;
  secureDeviceId: string;
  secureCredential: string;
  directCandidates: string[];
  relay: {
    enabled: boolean;
    endpoint: string;
    pairingCredential?: string;
  };
  serverPublicKey: string;
  serverFingerprint?: string;
  protocolVersion: number;
  minCompatibleVersion: number;
  secureChannelVersion: number;
  expiresAt: number;
}

/* --- agent runs --- */

export type AgentRole = "planner" | "builder" | "tester" | "reviewer";

export type RunStatus =
  | "queued"
  | "running"
  | "waiting"
  /** Verified success. A terminal session exiting is never enough for this. */
  | "completed"
  | "failed"
  | "cancelled"
  /** Finished with nothing verifying what it achieved. */
  | "ended";

export interface AgentRunRecord {
  id: string;
  projectId: string;
  taskId: string;
  role: AgentRole;
  status: RunStatus;
  /** Null when FlagForge AI routed no model — a CLI session picks its own. */
  selectedModelTier: ModelTier | null;
  providerId: string;
  modelId: string;
  startedAt: number;
  completedAt: number | null;
  durationMs: number | null;
  estimatedCostUsd: number;
  parentRunId: string | null;
  errorSummary: string | null;
}

export interface AgentEventRecord {
  id: string;
  projectId: string;
  taskId: string;
  agentRunId: string;
  sequence: number;
  eventType: string;
  message: string;
  createdAt: number;
  metadata: Record<string, unknown>;
}

/** One planning attempt: the plan when it worked, the run either way. */
export interface PlanningOutcome {
  result: PlanResult | null;
  run: AgentRunRecord;
  events: AgentEventRecord[];
  error: string | null;
}

export const ROLE_LABELS: Record<AgentRole, string> = {
  planner: "Planner",
  builder: "Builder",
  tester: "Tester",
  reviewer: "Reviewer",
};

/* --- coding-agent CLI runtimes --- */

/** How an agent's process is obtained. */
export type RuntimeKind = "cli" | "custom" | "shell";

export type RuntimeInstallationStatus =
  "installed" | "notInstalled" | "invalid" | "unknown";

export type RuntimeAuthenticationStatus =
  | "authenticated"
  | "notAuthenticated"
  | "unsupported"
  | "unknown"
  | "checkFailed";

export type RuntimeReadiness =
  | "ready"
  | "installationRequired"
  | "authenticationRequired"
  /** Runnable, but its sign-in state could not be confirmed. Launchable. */
  | "unverified"
  | "unsupportedVersion"
  | "checkFailed";

/**
 * What FlagForge AI will actually do with an agent.
 *
 * Every flag is a promise this app keeps in code, not a feature list copied
 * from a vendor page: a flag is false when FlagForge AI does not exercise it,
 * even where the CLI supports it.
 */
export interface RuntimeCapability {
  interactivePty: boolean;
  headless: boolean;
  structuredOutput: boolean;
  sessionResume: boolean;
  modelSelection: boolean;
  mcp: boolean;
  approvalHandling: boolean;
  usageReporting: boolean;
}

/** Where an agent's credentials live. FlagForge AI performs none of these. */
export type AuthenticationMethod =
  | "cliManaged"
  | "environment"
  | "notApplicable"
  | "unknown";

export type AgentOutputFormat = "terminal" | "streamJson";

/** Whether FlagForge AI could confirm how an agent is invoked. */
export type InvocationConfidence = "documented" | "unverified";

/**
 * Produced entirely in Rust from the agent manifest, plus the CLI's own
 * `--version` and — only where the vendor documents one — its own sign-in
 * status command. No credential file is read and no raw CLI output reaches
 * here: `authenticationMethodSummary` is one of a fixed set of labels.
 */
export interface RuntimeDetection {
  runtimeId: string;
  displayName: string;
  /** Maps to a glyph in `AgentIcon`. Never a URL or a path. */
  iconKey: string;
  kind: RuntimeKind;
  installationStatus: RuntimeInstallationStatus;
  authenticationStatus: RuntimeAuthenticationStatus;
  readiness: RuntimeReadiness;
  executablePath: string | null;
  version: string | null;
  authenticationMethodSummary: string | null;
  authenticationMethod: AuthenticationMethod;
  capabilities: RuntimeCapability;
  outputFormats: AgentOutputFormat[];
  confidence: InvocationConfidence;
  /**
   * True when this entry came from the machine scan rather than the agent
   * manifest: an executable found on this machine that FlagForge AI claims
   * nothing about beyond that it exists and runs. Such a CLI is launchable but
   * never a default, and surfaces only where the operator explicitly picks one.
   */
  discovered: boolean;
  /** Exactly what a launch would pass, so the screen shows the real command. */
  launchArguments: string[];
  /** True once the user has stored an executable or arguments for this agent. */
  configured: boolean;
  /** Variable names forwarded from the user's shell. Names only, never values. */
  forwardedEnvironmentNames: string[];
  warnings: string[];
  /** Why an agent is unverified, in the user's words. */
  note: string | null;
  /** Milliseconds since the Unix epoch, as a string. */
  checkedAt: string;
  /** The official sign-in command. FlagForge AI shows it; it never runs it. */
  loginCommand: string;
  documentationUrl: string;
}

export interface InstalledSkill {
  id: string;
  name: string;
  description: string;
  slashCommand: string;
  aliases: string[];
  contentDigest: string;
  sourcePath: string;
  sourceKind: SkillSourceKind;
  installations: SkillInstallation[];
  conflicts: SkillConflict[];
  availability: SkillAvailability[];
}

export type SkillSourceKind = "project" | "user" | "provider" | "discovered";
export type SkillDelivery = "native" | "promptExpansion" | "unavailable";
export type SkillAvailabilityStatus =
  | "native"
  | "adapted"
  | "conflict"
  | "unavailable";

/** Safe, non-secret provenance attached to a user turn that used a skill. */
export interface SkillTurnMetadata {
  skillId: string;
  contentDigest: string;
  delivery: SkillDelivery;
  providerId: string;
}

export interface SkillInstallation {
  providerId: string;
  providerName: string;
  rootPath: string;
  sourcePath: string;
  sourceKind: SkillSourceKind;
  /** Lower values are more specific when choosing canonical provenance. */
  priority: number;
}

export interface SkillConflict {
  skillId: string;
  name: string;
  slashCommand: string;
  contentDigest: string;
  sourcePaths: string[];
}

export interface SkillAvailability {
  providerId: string;
  providerName: string;
  status: SkillAvailabilityStatus;
  delivery: SkillDelivery;
  usable: boolean;
  nativePath: string | null;
  supportsArguments: boolean;
  reload: string;
  documentationUrl: string;
  checkedAt: string;
  reason: string;
}

export interface SkillInstallProvider {
  providerId: string;
  providerName: string;
}

export interface SkillInstallTarget {
  providerId: string;
  providerName: string;
  installPath: string;
  action: string;
}

export interface SkillInstallResult {
  name: string;
  skillId: string;
  targets: SkillInstallTarget[];
  warnings: string[];
}

export interface SkillCandidate {
  skillId: string;
  name: string;
  slashCommand: string;
  contentDigest: string;
}

export interface ResolvedSkillInvocation {
  displayText: string;
  providerText: string;
  skillId: string;
  contentDigest: string;
  providerId: string;
  slashCommand: string;
  arguments: string;
  delivery: SkillDelivery;
  warnings: string[];
}

export type SkillResolution =
  | { status: "notSkill"; displayText: string; providerText: string }
  | { status: "resolved"; invocation: ResolvedSkillInvocation }
  | {
      status: "ambiguous";
      displayText: string;
      message: string;
      candidates: SkillCandidate[];
    }
  | { status: "invalid"; displayText: string; message: string };

export interface SkillReconciliationTarget {
  providerId: string;
  providerName: string;
  destination: string;
  action: string;
  delivery: SkillDelivery;
  reload: string;
  reason: string;
}

export interface SkillReconciliationPlan {
  skillId: string;
  skillName: string;
  contentDigest: string;
  targets: SkillReconciliationTarget[];
  warnings: string[];
}

export interface SkillReconciliationResult {
  plan: SkillReconciliationPlan;
  applied: boolean;
  warnings: string[];
}

/** The project directory, or a folder inside it. Never anywhere else. */
export type WorkingDirectoryMode =
  | "projectRoot"
  | { subdirectory: string };

/**
 * What the user changed about one agent. Holds no secret:
 * `environmentNames` is exactly that — names, read from the user's own shell
 * at spawn time and never stored or shown as values.
 */
export interface AgentOverride {
  agentId: string;
  executablePath: string | null;
  args: string[];
  environmentNames: string[];
  displayName: string | null;
  iconKey: string | null;
  workingDirectory: WorkingDirectoryMode;
}

/**
 * One agent's third-party gateway state, for the settings screen.
 *
 * The base URL and model are stored in the workspace; the key never is — it
 * lives in the OS keychain under `credentialId`, and `key` only describes it
 * (configured / last four characters), exactly like any provider credential.
 */
export interface AgentGatewayView {
  agentId: string;
  displayName: string;
  configured: boolean;
  baseUrl: string;
  model: string | null;
  credentialId: string;
  key: CredentialStatus;
}

/* --- runtime sessions --- */

export type RuntimeSessionStatus =
  | "preparing"
  | "waitingForConfirmation"
  | "starting"
  | "running"
  | "stopping"
  | "stopped"
  /** The process ended by itself with a success code. Says nothing about work. */
  | "completed"
  | "failed";

/** Produced in Rust. Carries no credential and no terminal output. */
export interface RuntimeSessionRecord {
  id: string;
  projectId: string;
  taskId: string | null;
  agentRole: AgentRole;
  runtimeId: string;
  runtimeName: string;
  runtimeVersion: string | null;
  executablePath: string;
  /** Null for Agent Mode until the user explicitly selects a workspace. */
  workingDirectory: string | null;
  status: RuntimeSessionStatus;
  startedAt: number | null;
  completedAt: number | null;
  exitCode: number | null;
  terminationReason: string | null;
  terminalColumns: number;
  terminalRows: number;
  parentSessionId: string | null;
  agentRunId: string | null;
  /** Null for a session started outside a saved workspace. */
  workspaceConfigurationId: string | null;
  /** The pane that owns this session. A pane finds its session through this. */
  terminalConfigurationId: string | null;
  /**
   * How the process is wired: "pty" is a terminal, "pipes" a chat companion.
   * A pane may hold one of each — two surfaces of one unit. Absent on records
   * from older sessions, which are all terminals.
   */
  transport?: "pty" | "pipes";
}

/* --- stack tasks: one prompt, one worktree, one branch --- */

export type StackTaskStatus =
  | "preparing"
  | "running"
  | "idle"
  | "gated"
  | "passed"
  | "failed"
  | "merged"
  | "discarded";

/** Produced in Rust. The worktree path and branch are derived there, never here. */
export interface StackTaskRecord {
  id: string;
  projectId: string;
  workspaceConfigurationId: string;
  terminalConfigurationId: string;
  prompt: string;
  runtimeId: string;
  worktreePath: string;
  branch: string;
  baseCommit: string;
  port: number | null;
  status: StackTaskStatus;
  createdAt: number;
  /** How long copy + link + setup took. Shown because slow prepare is a bug. */
  preparedMs: number | null;
  setupSummary: string | null;
  setupEvidence: string | null;
  /** The commit that preserved the content when the attempt was discarded. */
  snapshotCommit: string | null;
  /** The default branch's head after this attempt was accepted. */
  mergeCommit: string | null;
  /** The last gate run — a verdict about `gate.commit`, not about now. */
  gate: StackGateResult | null;
  /** Set when a failing or missing gate was accepted anyway. */
  gateOverride: string | null;
  /** Set when this attempt is one candidate of a best-of-N race. */
  raceId: string | null;
  sessionId: string | null;
}

export interface StackGateCheck {
  name: string;
  command: string;
  status: "running" | "passed" | "failed" | "refused";
  /** One human line: "`pnpm test` failed with exit code 1." */
  summary: string;
  durationMs: number;
  /** Scrubbed tail. The full log lives at `outputPath`, never truncated. */
  outputTail: string;
  outputPath: string;
}

export interface StackGateResult {
  taskId: string;
  /** The exact commit this verdict is about. */
  commit: string;
  startedAt: number;
  finishedMs: number | null;
  passed: boolean;
  checks: StackGateCheck[];
}

export interface StackDiffFile {
  path: string;
  status: "added" | "modified" | "deleted" | "changed";
  additions: number;
  deletions: number;
  binary: boolean;
  /** Unified patch, headers included. Empty for binaries. */
  patch: string;
  truncated: boolean;
}

export interface StackCheckpoint {
  commit: string;
  /** A checkpoint label, an agent's own commit message, or the base marker. */
  subject: string;
  /** Unix seconds. */
  at: number;
  isHead: boolean;
}

/** Newest first, ending at the base. Derived from the branch, never stored. */
export interface StackHistory {
  checkpoints: StackCheckpoint[];
  /** True when the worktree holds changes no checkpoint has yet. */
  dirty: boolean;
}

/** The attempt's whole truth: commits plus uncommitted plus untracked. */
export interface StackDiff {
  taskId: string;
  baseCommit: string;
  files: StackDiffFile[];
  additions: number;
  deletions: number;
  truncated: boolean;
}

export interface StackQueueItem {
  taskId: string;
  state:
    | "waiting"
    | "rebasing"
    | "verifying"
    | "merging"
    | "merged"
    | "blocked"
    | "skipped";
  detail: string;
  mergeCommit: string | null;
}

export interface StackQueueRun {
  items: StackQueueItem[];
  /** True once something stopped the queue; everything after it is skipped. */
  halted: boolean;
  finished: boolean;
}

export interface StackState {
  tasks: StackTaskRecord[];
  orphanWorktrees: string[];
  orphanBranches: string[];
  warnings: string[];
  /** Configured gate check names, in run order. Empty means no gate. */
  gateNames: string[];
}

/**
 * Carried on every runtime event. A pane matches all three before rendering
 * anything, so output can never reach the wrong terminal and a restarted pane
 * ignores whatever its previous session is still emitting.
 */
export interface SessionOwner {
  sessionId: string;
  projectId: string;
  workspaceConfigurationId: string | null;
  terminalConfigurationId: string | null;
}

export interface RuntimeOutputEvent extends SessionOwner {
  sequence: number;
  data: string;
}

export interface RuntimeOutputReplay {
  data: string;
  truncated: boolean;
  /** Sequence immediately after the newest chunk represented by `data`. */
  nextSequence: number;
}

export interface RuntimeStatusEvent extends SessionOwner {
  status: RuntimeSessionStatus;
  timestamp: number;
  summary: string;
}

export interface RuntimeExitEvent extends SessionOwner {
  exitCode: number | null;
  terminationReason: string;
  timestamp: number;
}

export type TerminalActivityOperation = "edit" | "create" | "delete" | "rename";

export type TerminalActivityCommandStatus = "running" | "lastObserved";

export type TerminalActivityStatus =
  | "starting"
  | "working"
  | "stopping"
  | "stopped"
  | "completed"
  | "failed";

export type TerminalActivityAttribution =
  | "reliable"
  | "ambiguous"
  | "unavailable";

export interface TerminalActivityFile {
  path: string;
  previousPath: string | null;
  operation: TerminalActivityOperation;
  timestamp: number;
}

export interface TerminalActivityFilePreview {
  path: string;
  content: string;
  truncated: boolean;
}

export interface GitActivitySummary {
  filesChanged: number;
  additions: number;
  deletions: number;
}

/** Normalized, session-owned state emitted by the Rust activity manager. */
export interface TerminalActivitySnapshot {
  terminalId: string;
  sessionId: string;
  projectId: string;
  workspaceConfigurationId: string | null;
  agentId: string | null;
  workspacePath: string | null;
  currentTask: string | null;
  currentCommand: string | null;
  currentCommandStatus: TerminalActivityCommandStatus | null;
  activeFile: string | null;
  files: TerminalActivityFile[];
  git: GitActivitySummary | null;
  status: TerminalActivityStatus;
  attribution: TerminalActivityAttribution;
  attributionNotice: string | null;
  updatedAt: number;
  revision: number;
}

/** One pane's result from a workspace-wide start. */
export interface TerminalStartOutcome {
  terminalConfigurationId: string;
  sessionId: string | null;
  started: boolean;
  /** Redacted in Rust before it reaches here. */
  error: string | null;
}

export interface WorkspaceStartSummary {
  workspaceConfigurationId: string;
  requested: number;
  started: number;
  failed: number;
  /** Panes with no runtime. Never launched, never counted as failed. */
  skippedUnassigned: number;
  outcomes: TerminalStartOutcome[];
}

export interface SessionCapacity {
  live: number;
  maximum: number;
}

/* --- saved workspace configurations ---
 *
 * A saved terminal grid and the runtime assigned to each pane. Produced in Rust
 * and only read here. It describes what *could* be launched: there is no process
 * id, no PTY handle, no transcript and no credential in this shape, and
 * `autoStart` is forced to false by Rust in this milestone.
 */

export interface WorkspaceLayoutConfiguration {
  presetId: string;
  rows: number;
  columns: number;
  terminalCount: number;
  custom: boolean;
  /** Pane fractions, or empty for an even split. */
  paneSizes: number[];
}

export interface TerminalConfiguration {
  id: string;
  paneId: string;
  position: number;
  /** Null for an unassigned pane. */
  runtimeId: string | null;
  role: string | null;
  displayName: string;
  /** Always false: nothing starts by itself. */
  autoStart: boolean;
  /**
   * The folder this pane starts in. Null means the project root, which is
   * where every pane starts until the user points one somewhere else. Applies
   * to the pane's *next* session: one already running keeps the folder it was
   * spawned in.
   */
  workingDir: string | null;
  createdAt: number;
}

export type StartupMode = "manual" | "sequential" | "parallel";

/** `gitWorktree` exists in the schema but Rust refuses to save it yet. */
export type IsolationMode = "sharedProjectFolder" | "gitWorktree";

export interface WorkspaceConcurrencyPolicy {
  maximumConcurrentSessions: number;
  /**
   * Whether Create-and-start was chosen. Never acted on at app launch — a
   * reopened workspace always waits for a click.
   */
  autoStartAssignedTerminals: boolean;
  startupMode: StartupMode;
  startupDelayMs: number;
  stopAllOnWorkspaceClose: boolean;
  isolationMode: IsolationMode;
}

export interface WorkspaceConfiguration {
  id: string;
  projectId: string;
  name: string;
  createdAt: number;
  updatedAt: number;
  lastOpenedAt: number;
  productMode: "proofspace" | "proofswarm";
  layout: WorkspaceLayoutConfiguration;
  terminals: TerminalConfiguration[];
  setupVersion: number;
  concurrency: WorkspaceConcurrencyPolicy;
}

/** What the wizard sends. Rust mints every id and forces `autoStart` false. */
export interface WorkspaceDraftInput {
  name: string;
  layout: WorkspaceLayoutConfiguration;
  terminals: Array<{
    runtimeId: string | null;
    role: string | null;
    /**
     * Absolute path the picker returned, or null for the project root. Rust
     * re-validates that it is an existing folder inside this workspace's
     * project before saving anything.
     */
    workingDir: string | null;
  }>;
  concurrency: WorkspaceConcurrencyPolicy;
}

export interface OpenedWorkspace {
  configuration: WorkspaceConfiguration;
  project: ProjectRecord;
}

export const CAPABILITY_LABELS: Record<keyof RuntimeCapability, string> = {
  interactivePty: "Interactive terminal",
  headless: "Headless runs",
  structuredOutput: "Structured output",
  sessionResume: "Session resume",
  modelSelection: "Model selection",
  mcp: "MCP",
  approvalHandling: "Approvals",
  usageReporting: "Usage reporting",
};

/** What each capability actually promises, for the row's title attribute. */
export const CAPABILITY_HINTS: Record<keyof RuntimeCapability, string> = {
  interactivePty: "Runs in a FlagForge AI terminal pane.",
  headless: "Has a documented non-interactive mode FlagForge AI drives.",
  structuredOutput: "Emits a stream FlagForge AI renders as a chat transcript.",
  sessionResume: "FlagForge AI can resume one of its earlier sessions.",
  modelSelection: "FlagForge AI can name a model on the command line.",
  mcp: "FlagForge AI configures MCP servers for it.",
  approvalHandling: "FlagForge AI renders and answers its approval prompts.",
  usageReporting: "FlagForge AI reads token or cost usage back out of it.",
};

export const AUTHENTICATION_METHOD_LABELS: Record<
  AuthenticationMethod,
  string
> = {
  cliManaged: "The CLI's own sign-in",
  environment: "Environment variables you name",
  notApplicable: "None needed",
  unknown: "Not confirmed",
};

/* --- manager --- */

export type ManagerRequestStatus =
  | "draft"
  | "analyzing"
  | "proposed"
  | "approved"
  | "dispatching"
  | "running"
  | "partiallyCompleted"
  | "blocked"
  | "completed"
  | "cancelled"
  | "failed";

export type BudgetPreference = "economical" | "balanced" | "thorough";

export type ManagerRole =
  | "coordinator"
  | "planner"
  | "researcher"
  | "scout"
  | "frontendBuilder"
  | "backendBuilder"
  | "generalBuilder"
  | "tester"
  | "reviewer"
  | "securityReviewer"
  | "integrationAgent";

export type ManagerTaskStatus =
  | "waitingForDependency"
  | "ready"
  | "dispatched"
  | "running"
  | "blocked"
  | "failed"
  /** The session ended. Never a claim that the work is done. */
  | "ended"
  | "completed"
  | "cancelled";

export type PromptDispatchStatus =
  | "waitingForDependency"
  | "waitingForTerminal"
  | "startingSession"
  /** The CLI is asking the user something. Nothing may be typed into it. */
  | "waitingForUser"
  | "readyToDispatch"
  | "dispatched"
  | "failed"
  | "cancelled";

export type ReasoningLevel = "low" | "medium" | "high";

export interface ManagerConstraints {
  protectedPaths: string[];
  preferredRuntimeIds: string[];
  requireIndependentReview: boolean | null;
  requireTests: boolean | null;
}

export interface ManagerRequest {
  id: string;
  workspaceConfigurationId: string;
  projectId: string;
  userRequest: string;
  createdAt: number;
  updatedAt: number;
  status: ManagerRequestStatus;
  constraints: ManagerConstraints;
  maximumAgents: number | null;
  userBudgetPreference: BudgetPreference;
  sharedFolderAcknowledged: boolean;
  approvedAt: number | null;
}

export interface RejectedAgent {
  role: ManagerRole;
  reason: string;
}

export interface TeamSizeDecision {
  recommendedAgentCount: number;
  minimumUsefulAgents: number;
  maximumUsefulAgents: number;
  availableTerminalCount: number;
  reasons: string[];
  rejectedExtraAgents: RejectedAgent[];
  confidence: number;
  parallelizableWorkstreams: number;
  sequentialWorkstreams: number;
}

export interface RuntimeRoutingDecision {
  selectedRuntimeId: string;
  selectedRuntimeReason: string;
  fallbackRuntimeId: string | null;
  confidence: number;
  runtimeCapabilitiesUsed: string[];
}

/**
 * What FlagForge AI recommends, kept separate from what it could actually put on
 * the command line. `confirmedModelId` is null until a launch really used one.
 */
export interface AgentModelDecision {
  runtimeId: string;
  recommendedModelId: string | null;
  selectedModelTier: ModelTier;
  selectedReasoningLevel: ReasoningLevel | null;
  fallbackModelId: string | null;
  reasons: string[];
  confidence: number;
  estimatedContextSize: number;
  upgradeConditions: string[];
  source: string;
  confirmedModelId: string | null;
  confirmedReasoningLevel: ReasoningLevel | null;
  launchNotes: string[];
}

export interface PromptQualityResult {
  isSpecific: boolean;
  hasClearObjective: boolean;
  hasBoundedScope: boolean;
  hasAcceptanceCriteria: boolean;
  hasVerificationInstructions: boolean;
  hasExpectedDeliverable: boolean;
  avoidsConflictingInstructions: boolean;
  avoidsUnnecessaryContext: boolean;
  objectiveIsRefined: boolean;
  objectiveAddsUsefulSpecificity: boolean;
  contextMatchesTaskType: boolean;
  selectedFilesAreRelevant: boolean;
  buildFilesIncludedOnlyWhenNeeded: boolean;
  ambiguitiesResolved: boolean;
  destructiveRiskHandled: boolean;
  criteriaAreTaskSpecific: boolean;
  verificationIsTaskSpecific: boolean;
  /** The one this milestone exists for: the request is not the objective. */
  rawRequestNotUsedAsEntireObjective: boolean;
  warnings: string[];
  score: number;
}

export interface ManagerTask {
  id: string;
  managerRequestId: string;
  title: string;
  objective: string;
  role: ManagerRole;
  status: ManagerTaskStatus;
  priority: number;
  dependencies: string[];
  canRunInParallel: boolean;
  estimatedComplexity: TaskComplexity;
  estimatedFiles: number;
  relevantFiles: string[];
  allowedScope: string[];
  prohibitedScope: string[];
  acceptanceCriteria: string[];
  expectedDeliverables: string[];
  proofRequirements: string[];
  assignedTerminalConfigurationId: string | null;
  routing: RuntimeRoutingDecision;
  model: AgentModelDecision;
  generatedPrompt: string;
  promptVersion: number;
  promptQuality: PromptQualityResult;
}

export interface CriterionAssignment {
  acceptanceCriterionId: string;
  managerTaskId: string;
  responsibleAgentRole: ManagerRole;
  requiredEvidenceTypes: string[];
  verificationAgentTaskId: string | null;
}

export interface ManagerTaskGraph {
  managerRequestId: string;
  tasks: ManagerTask[];
  criterionAssignments: CriterionAssignment[];
  requiresSharedFolderAcknowledgement: boolean;
  sharedFolderNotes: string[];
}

export interface ManagerProposal {
  request: ManagerRequest;
  classification: TaskClassification;
  refinement: PromptRefinementResult;
  team: TeamSizeDecision;
  graph: ManagerTaskGraph;
  risks: string[];
}

/**
 * How far the prompt itself got. `submissionSent` and `submissionConfirmed` are
 * different facts: FlagForge AI always knows it wrote the bytes, and only
 * sometimes has evidence the CLI took them.
 */
export type SubmitStatus =
  | "notStarted"
  | "waitingForTerminal"
  | "waitingForCli"
  | "writingPrompt"
  | "promptWritten"
  | "submitting"
  | "submissionSent"
  | "submissionConfirmed"
  | "failed"
  | "cancelled";

export interface PromptDispatchRecord {
  id: string;
  managerRequestId: string;
  managerTaskId: string;
  terminalConfigurationId: string;
  runtimeSessionId: string | null;
  promptVersion: number;
  status: PromptDispatchStatus;
  createdAt: number;
  dispatchedAt: number | null;
  failureSummary: string | null;
  submitStatus: SubmitStatus;
  allocatedAt: number | null;
  launchedAt: number | null;
  readyAt: number | null;
  promptWrittenAt: number | null;
  submittedAt: number | null;
  failureCode: string | null;
  /** True when the terminal was made for this assignment rather than reused. */
  terminalCreated: boolean;
}

export type AllocationType =
  | "reusedExisting"
  | "createdNew"
  | "waitingForCapacity"
  | "blocked"
  | "failed";

export interface TerminalAllocationDecision {
  assignmentId: string;
  requestedRuntime: string;
  selectedTerminalConfigurationId: string | null;
  allocationType: AllocationType;
  reuseReason: string | null;
  creationReason: string | null;
  previousTerminalState: string | null;
  requiresNewTerminal: boolean;
  warnings: string[];
  displayName: string;
}

/** What approving would really do to the workspace. Never hidden. */
export interface AllocationPlan {
  decisions: TerminalAllocationDecision[];
  reused: number;
  created: number;
  blocked: number;
  leftAlone: number;
  byRuntime: Array<[string, number]>;
  /** Set when the plan does not fit. Nothing partial is started. */
  capacityProblem: string | null;
}

/** Operational only. Nothing here holds reasoning or terminal output. */
export interface ManagerEventRecord {
  id: string;
  managerRequestId: string;
  managerTaskId: string | null;
  eventType: string;
  message: string;
  createdAt: number;
  metadata: Record<string, string>;
}

export interface WorkspaceCapacity {
  availableTerminals: number;
  totalTerminals: number;
  maximumConcurrent: number;
  readyRuntimeIds: string[];
}

/* --- what an agent claimed, and what was actually checked --- */

/**
 * How much of the agent's closing report FlagForge AI could read. Never a
 * statement about whether the work succeeded — that is what verification is
 * for, and these two must not be confused.
 */
export type ReportStatus = "notProvided" | "malformed" | "claimed";

/** One agent's own account of what it did. A claim, never a result. */
export interface AgentCompletionReport {
  id: string;
  managerRequestId: string;
  assignmentId: string;
  promptVersion: number;
  summary: string;
  filesChanged: string[];
  commandsRun: string[];
  checksReported: string[];
  unresolvedProblems: string[];
  claimedEvidence: string[];
  runInstructionsSuggested: string[];
  status: ReportStatus;
  outputTruncated: boolean;
  createdAt: number;
}

export type VerificationType =
  | "buildCommand"
  | "testCommand"
  | "typecheck"
  | "lint"
  | "diffInspection"
  | "restartPersistence"
  | "securityReview"
  | "manualCheck"
  | "userConfirmation";

export type VerificationStatus =
  | "pending"
  | "running"
  | "passed"
  | "failed"
  | "blocked"
  | "requiresUserCheck"
  | "notAvailable";

/** Who decided a check's outcome. A person's confirmation is real evidence. */
export type VerificationSource = "proofStack" | "user";

/** What FlagForge AI ran, and what it said. The only route to "completed". */
export interface VerificationResult {
  id: string;
  managerRequestId: string;
  assignmentId: string;
  criterionId: string;
  verificationType: VerificationType;
  command: string;
  status: VerificationStatus;
  summary: string;
  evidenceReference: string;
  source: VerificationSource;
  /** What the person said when they confirmed or rejected it. */
  note: string | null;
  startedAt: number;
  finishedAt: number | null;
}

export type CompletionVerdict =
  | "notStarted"
  | "verificationRunning"
  | "completed"
  | "verificationFailed"
  | "awaitingUserConfirmation"
  | "unverified";

export interface ManagerState {
  request: ManagerRequest | null;
  graph: ManagerTaskGraph | null;
  dispatches: PromptDispatchRecord[];
  events: ManagerEventRecord[];
  capacity: WorkspaceCapacity;
  dispatchStatus: Record<string, PromptDispatchStatus>;
  /** Per task id, why its prompt cannot be sent yet. */
  blockedReasons: Record<string, string>;
  /** What each agent claimed, per assignment id. Never treated as proof. */
  reports: Record<string, AgentCompletionReport>;
  /** What was really checked, per assignment id. */
  verifications: Record<string, VerificationResult[]>;
}

/** What the approval screen lets the user change on one assignment. */
export interface ManagerTaskEdit {
  prompt?: string;
  runtimeId?: string;
  modelTier?: ModelTier;
  reasoningLevel?: ReasoningLevel;
  terminalConfigurationId?: string;
}

/* --- CLI Manager Brain --- */

export type ManagerIntelligence =
  | "automatic"
  | "claudeCode"
  | "codexCli"
  /** FlagForge AI's own planner. Always available, never uses an allowance. */
  | "deterministicOnly";

export type ManagerModelPreference =
  | "automatic"
  | "economy"
  | "balanced"
  | "advanced";

export type ManagerBrainSessionStatus =
  | "planned"
  | "starting"
  | "authenticationRequired"
  | "waitingForCli"
  | "ready"
  | "analyzing"
  | "awaitingProposal"
  | "proposalReceived"
  | "invalidProposal"
  | "needsUserInput"
  | "usageLimitReached"
  | "failed"
  | "ended"
  | "cancelled";

export type BrainFailureCode =
  | "runtimeNotReady"
  | "launchRefused"
  | "authenticationRequired"
  | "usageLimit"
  | "noProposalProduced"
  | "proposalTooLarge"
  | "proposalNotJson"
  | "proposalRejected"
  | "processExited"
  | "contextTooLarge"
  | "managerModifiedProject"
  | "cancelled";

/** How the Manager's answer comes back on this runtime. */
export type ProposalTransport = "outputFile" | "capturedStdout";

export interface GitBaseline {
  isRepository: boolean;
  head: string | null;
  dirty: boolean;
  changedPaths: string[];
}

export interface ManagerBrainSession {
  id: string;
  managerRequestId: string;
  workspaceConfigurationId: string;
  projectId: string;
  runtimeId: string;
  runtimeSessionId: string | null;
  /** Always null: the Manager does not occupy one of the workspace's panes. */
  terminalConfigurationId: string | null;
  status: ManagerBrainSessionStatus;
  transport: ProposalTransport;
  requestedModelRecommendation: string | null;
  requestedModelTier: ModelTier;
  requestedReasoningLevel: ReasoningLevel | null;
  /** What Rust really put on the command line. Null means the CLI chose. */
  confirmedLaunchModel: string | null;
  attempt: number;
  questionRound: number;
  startedAt: number;
  readyAt: number | null;
  proposalReceivedAt: number | null;
  endedAt: number | null;
  failureCode: BrainFailureCode | null;
  failureSummary: string | null;
  gitBaseline: GitBaseline | null;
  launchNotes: string[];
}

export interface BrainRuntimeChoice {
  /** Null means FlagForge AI's own planner. */
  runtimeId: string | null;
  reason: string;
  alternativeRuntimeId: string | null;
  authenticationMayBeRequired: boolean;
}

export interface ManagerBrainOptions {
  choice: BrainRuntimeChoice;
  capacity: WorkspaceCapacity;
  recommendedTier: ModelTier;
  tierReasons: string[];
  recommendedModelId: string | null;
  usageNotice: string;
  apiKeyNotice: string;
}

export interface CliProposalValidationResult {
  valid: boolean;
  schemaValid: boolean;
  requestMatches: boolean;
  withinCapacity: boolean;
  teamSizeValid: boolean;
  rolesValid: boolean;
  runtimesValid: boolean;
  modelsValid: boolean;
  dependenciesValid: boolean;
  noCycles: boolean;
  scopesValid: boolean;
  promptQualityValid: boolean;
  acceptanceCriteriaValid: boolean;
  noUnsafeInstructions: boolean;
  noPermissionBypass: boolean;
  noArbitraryCommands: boolean;
  warnings: string[];
  errors: string[];
  repairs: string[];
  fallbackRequired: boolean;
}

export interface ManagerProposalComparison {
  deterministicAgentCount: number;
  cliAgentCount: number;
  majorDifferences: string[];
  missingSafetyRoles: string[];
  unnecessaryRoles: string[];
  scopeDisagreements: string[];
  dependencyDisagreements: string[];
  runtimeDisagreements: string[];
  modelTierDisagreements: string[];
  riskDisagreements: string[];
  reconciliationActions: string[];
}

export interface CliManagerProposal {
  schemaVersion: number;
  requestId: string;
  proposalId: string;
  summary: string;
  complexity: string | null;
  riskLevel: string | null;
  confidence: number;
  recommendedAgentCount: number;
  minimumUsefulAgents: number;
  maximumUsefulAgents: number;
  unusedTerminalCount: number;
  teamSizeReasons: string[];
  rejectedExtraAgentReasons: string[];
  assumptions: string[];
  uncertainties: string[];
  userQuestions: string[];
  sharedFolderRisk: string;
  requiresSharedFolderAcknowledgement: boolean;
  overallAcceptanceCriteria: string[];
  overallVerificationPlan: string[];
}

/** One stored attempt. A regeneration appends rather than overwriting. */
export interface CliManagerProposalVersion {
  managerRequestId: string;
  version: number;
  brainSessionId: string;
  runtimeId: string;
  proposal: CliManagerProposal;
  validation: CliProposalValidationResult;
  comparison: ManagerProposalComparison;
  createdAt: number;
}

/** Operational only. Nothing here holds reasoning or terminal output. */
export interface ManagerBrainEvent {
  id: string;
  managerRequestId: string;
  brainSessionId: string | null;
  eventType: string;
  message: string;
  createdAt: number;
}

export interface ManagerBrainView {
  session: ManagerBrainSession | null;
  versions: CliManagerProposalVersion[];
  events: ManagerBrainEvent[];
  graph: ManagerTaskGraph | null;
  questions: string[];
  canRetry: boolean;
  canFallBack: boolean;
}

export interface UserAnswer {
  question: string;
  answer: string;
  answeredAt: number;
}

export interface ManagerBrainRequestInput {
  userRequest: string;
  constraints: ManagerConstraints;
  maximumAgents: number | null;
  budgetPreference: BudgetPreference;
  intelligence: ManagerIntelligence;
  modelPreference: ManagerModelPreference;
}

/* --- the conversational Manager --- */

/**
 * How much may happen without asking again. Approval of the initial plan is
 * required in every mode; these only govern what follows it.
 */
export type AutonomyMode = "manual" | "guided" | "autonomousWithinScope";

export type ConversationStatus =
  | "idle"
  | "planning"
  | "awaitingApproval"
  | "approved"
  | "running"
  /** Blocked on something only a person can do. */
  | "needsUser"
  | "cancelled";

export type MessageAuthor = "user" | "manager" | "system";

export type ConversationMessageType =
  | "userRequest"
  | "userFollowUp"
  | "errorReport"
  | "clarificationQuestion"
  | "clarificationAnswer"
  | "managerSummary"
  | "proposal"
  | "proposalRevision"
  | "executionUpdate"
  | "warning"
  | "failure"
  | "finalReport";

/** What is remembered from turns older than the replay window. */
export interface ConversationMemory {
  currentGoal: string;
  activeConstraints: string[];
  previousAttempts: string[];
  rejectedApproaches: string[];
  activeAssignments: string[];
  unresolvedErrors: string[];
  latestVerifiedState: string;
  expectedNextStep: string;
}

export interface ManagerConversation {
  id: string;
  workspaceConfigurationId: string;
  projectId: string;
  activeRequestId: string | null;
  status: ConversationStatus;
  createdAt: number;
  updatedAt: number;
  summary: ConversationMemory;
  currentGoal: string;
  activeConstraints: string[];
  selectedManagerRuntime: ManagerIntelligence;
  selectedManagerModelPreference: ManagerModelPreference;
  selectedQualityPreference: BudgetPreference;
  maximumAgents: number | null;
  autonomyMode: AutonomyMode;
}

/**
 * One message. `content` is exactly what was shown on screen — there is no
 * field here that could carry reasoning, a transcript or terminal output.
 */
export interface ManagerConversationMessage {
  id: string;
  conversationId: string;
  requestId: string | null;
  author: MessageAuthor;
  messageType: ConversationMessageType;
  content: string;
  createdAt: number;
  relatedAssignmentIds: string[];
  relatedEventIds: string[];
  proposalVersion: number | null;
}

/**
 * How the Manager's model is described. `confirmedModelId` is always null:
 * neither CLI reports the model an alias resolved to, and inventing one is
 * exactly what this type exists to prevent.
 */
export interface ModelConfirmation {
  recommendedLabel: string;
  requestedModelId: string | null;
  confirmedModelId: string | null;
  note: string;
}

export interface ConversationView {
  conversation: ManagerConversation;
  /** The replay window only. Older turns live in `conversation.summary`. */
  messages: ManagerConversationMessage[];
  brain: ManagerBrainView | null;
  state: ManagerState;
  options: ManagerBrainOptions;
  managerModel: ModelConfirmation;
  /** Questions asked about the live request, answered or not. */
  clarifications: ClarificationQuestion[];
  /** What approving would do to the workspace: reuse, create, or refuse. */
  allocation: AllocationPlan | null;
  /** Exact ProofSwarm snapshot currently being reviewed or prepared. */
  swarmProposal?: SwarmProposalRecord | null;
  /** True only while a Manager session is genuinely still working. */
  working: boolean;
}

export type SwarmProposalStatus = "proposed" | "approved" | "cancelled";

/** Immutable review snapshot. Approval never launches work by itself. */
export interface SwarmProposalRecord {
  id: string;
  workspaceConfigurationId: string;
  managerRequestId: string;
  version: number;
  status: SwarmProposalStatus;
  request: ManagerRequest;
  graph: ManagerTaskGraph;
  createdAt: number;
  approvedAt: number | null;
}

/* --- prompt refinement and clarification --- */

export type RequestType =
  | "visualStyling"
  | "uiBehavior"
  | "bugFix"
  | "runtimeError"
  | "buildError"
  | "behaviorChange"
  | "featureAddition"
  | "featureRedesign"
  | "architectureChange"
  | "dataMigration"
  | "destructiveRewrite"
  | "testing"
  | "review"
  | "performance"
  | "security"
  | "unclear";

export type QuestionType =
  | "singleChoice"
  | "multipleChoice"
  | "yesNo"
  | "freeText";

export interface QuestionOption {
  id: string;
  label: string;
  description: string;
}

/**
 * One question the Manager needs answered. A blocking question stops approval
 * outright — that is the whole safety property for destructive requests.
 */
export interface ClarificationQuestion {
  id: string;
  conversationId: string;
  requestId: string;
  question: string;
  description: string;
  type: QuestionType;
  options: QuestionOption[];
  allowCustomAnswer: boolean;
  blocking: boolean;
  createdAt: number;
  answeredAt: number | null;
  selectedOptionIds: string[];
  customAnswer: string | null;
}

export interface RelevantFileSelectionResult {
  selectedFiles: string[];
  likelyFiles: string[];
  excludedFiles: string[];
  searchTerms: string[];
  selectionReasons: string[];
  confidence: number;
  missingContext: string[];
  requiresAgentDiscovery: boolean;
}

export interface DestructiveChangeAssessment {
  destructiveLanguageDetected: boolean;
  likelyUserIntent: string;
  affectedAreas: string[];
  preservationCandidates: string[];
  explicitConfirmationRequired: boolean;
  safeAlternative: string;
  questions: string[];
}

/**
 * What FlagForge AI made of the request. `rawUserRequest` is kept beside the
 * refined objective and never overwritten by it.
 */
export interface PromptRefinementResult {
  rawUserRequest: string;
  requestType: RequestType;
  interpretedIntent: string;
  refinedObjective: string;
  inferredRequirements: string[];
  assumptions: string[];
  ambiguities: string[];
  destructiveRisk: DestructiveChangeAssessment;
  clarificationRequired: boolean;
  clarificationQuestions: ClarificationQuestion[];
  suggestedAcceptanceCriteria: string[];
  suggestedVerification: string[];
  confirmedRequirements: string[];
  files: RelevantFileSelectionResult;
  confidence: number;
}

export interface ConversationSettingsInput {
  intelligence: ManagerIntelligence;
  modelPreference: ManagerModelPreference;
  qualityPreference: BudgetPreference;
  maximumAgents: number | null;
  autonomyMode: AutonomyMode;
  protectedPaths: string[];
}

export type WorktreeState = "active" | "preserved" | "removed";

export interface WorktreeRecord {
  id: string;
  workspaceConfigurationId: string;
  proposalId: string;
  proposalVersion: number;
  taskId: string;
  path: string;
  branch: string;
  baseCommit: string;
  headCommit: string;
  state: WorktreeState;
  createdAt: number;
}

export interface WorktreePreparationPreview {
  proposalId: string;
  proposalVersion: number;
  baseCommit: string;
  dirtyFiles: string[];
  requiresDirtyAcknowledgement: boolean;
  writableTaskIds: string[];
  readOnlyTaskIds: string[];
  alreadyPrepared: boolean;
}

export interface OrphanWorktree {
  path: string;
  branch: string | null;
  headCommit: string | null;
}

export interface SwarmWorkspaceState {
  preview: WorktreePreparationPreview | null;
  worktrees: WorktreeRecord[];
  orphans: OrphanWorktree[];
}

export type SwarmRunStatus =
  | "prepared" | "launching" | "running" | "awaiting_verification"
  | "verified" | "integrating" | "awaiting_merge_approval" | "closed"
  | "blocked" | "cancelled";
export type SwarmPermissionMode = "auto" | "ask";
export type SwarmTaskStatus =
  | "pending" | "ready" | "assigned" | "in_progress" | "awaiting_verification"
  | "verified" | "failed" | "blocked" | "cancelled";
export type SwarmAgentStatus =
  | "queued" | "launching" | "needs_login" | "needs_trust" | "needs_permission"
  | "ready" | "working" | "awaiting_verification" | "verified" | "exited"
  | "wedged" | "failed" | "stopped";

export interface SwarmRunRecord {
  id: string;
  workspaceConfigurationId: string;
  projectId: string;
  /** Empty for a direct squad run, which is approved by launching it. */
  proposalId: string;
  proposalVersion: number;
  managerRequestId: string;
  originalRequest: string;
  name: string;
  status: SwarmRunStatus;
  /** Provider permission mode selected for this run. */
  permissionMode?: SwarmPermissionMode;
  targetBranch: string;
  baseCommit: string;
  approvedPromptVersions: Record<string, number>;
  /** The one directory every agent in this run was spawned in. */
  cwd: string;
  /** `<cwd>/.proofstack/swarm/<slug>/boards`. */
  boardsRoot: string;
  /** The operator's mission text, verbatim, as the agents received it. */
  mission: string;
  contextItems: SwarmContextItem[];
  createdAt: number;
  updatedAt: number;
  closedAt: number | null;
}

/**
 * Something the operator attached to the mission.
 *
 * A `url` is handed to the agents as text for them to fetch with their own
 * tools. FlagForge AI's binary makes no network call of its own.
 */
export interface SwarmContextItem {
  kind: "path" | "url";
  value: string;
}

/** The five fixed roles of the shipped Squad preset. */
export type SquadRole = "coordinator" | "builder" | "scout" | "reviewer";

export interface SquadMemberSpec {
  role: SquadRole;
  /** A runtime id from the catalog, e.g. `claude-code`. */
  runtimeId: string;
  /** Optional model id reported by the selected CLI; null keeps its default. */
  modelId: string | null;
}

export interface SquadLaunchSpec {
  name: string;
  /** Absolute, and validated against a recorded project in Rust. */
  cwd: string;
  mission: string;
  /** Defaults to Auto for older callers; each provider applies its own flag. */
  permissionMode?: SwarmPermissionMode;
  contextItems: SwarmContextItem[];
  /** Ordered; handles are assigned by occurrence within each role. */
  members: SquadMemberSpec[];
}

export interface SwarmTaskRecord {
  id: string;
  swarmId: string;
  managerTaskId: string;
  title: string;
  role: ManagerRole;
  dependencies: string[];
  status: SwarmTaskStatus;
  promptVersion: number;
  retryCount: number;
  worktreeId: string | null;
  verifiedCommit: string | null;
  statusHistory: Array<{ from: SwarmTaskStatus; to: SwarmTaskStatus; cause: string; createdAt: number }>;
  updatedAt: number;
}

export interface SwarmAgentRecord {
  id: string;
  swarmId: string;
  taskId: string;
  role: ManagerRole;
  /**
   * `coordinator-1`. The agent's identity everywhere a person or another agent
   * names it: preambles, chat labels, the target selector, and the
   * `recipientAgentIds` agents write. Internal ids never appear in any of them.
   */
  handle: string;
  /** Absolute path to this agent's own board directory. */
  boardDir: string;
  runtimeId: string;
  modelId: string | null;
  terminalConfigurationId: string;
  runtimeSessionId: string | null;
  worktreeId: string | null;
  branch: string | null;
  promptVersion: number;
  promptHash: string;
  promptDispatchedAt: number | null;
  status: SwarmAgentStatus;
  /** Current operator-wait interval, persisted across app relaunches. */
  blockedSince: number | null;
  /** Completed operator-wait intervals excluded from active elapsed time. */
  accumulatedBlockedMs: number;
  lastActivityAt: number;
  outputCursor: number;
  pinned: boolean;
}

export type AgentMessageType =
  | "assignment" | "status_update" | "dependency_ready" | "dependency_blocked"
  | "context_request" | "context_response" | "handoff" | "review_finding"
  | "correction_request" | "verification_result" | "clarification_needed"
  | "coordinator_directive" | "shutdown_request";

export interface AgentMessage {
  id: string;
  swarmId: string;
  senderAgentId: string | null;
  userOrigin: boolean;
  recipientAgentIds: string[];
  messageType: AgentMessageType;
  subject: string;
  content: string;
  /** Dashboard/history preview; full content is available on explicit request. */
  contentTruncated?: boolean;
  relatedTaskIds: string[];
  relatedCriterionIds: string[];
  priority: "low" | "normal" | "high";
  createdAt: number;
  acknowledgedAt: number | null;
  version: number;
  contentHash: string;
  hopCount: number;
  deliveryState: string;
  /** The recipients that have already had this typed into their pane. */
  deliveredRecipientIds: string[];
}

export interface SwarmCompletionReport {
  id: string;
  swarmId: string;
  assignmentId: string;
  sessionId: string;
  promptVersion: number;
  summary: string;
  filesChanged: string[];
  commandsRun: string[];
  checks: string[];
  unresolvedProblems: string[];
  claimedEvidence: string[];
  handoffNotes: string[];
  runInstructionsSuggested: string[];
  status: "complete" | "partial" | "failed" | "blocked";
  receivedAt: number;
}

export interface SwarmVerificationCriterion {
  id: string;
  swarmId: string;
  taskId: string;
  criterionType: string;
  command: string | null;
  description: string;
  required: boolean;
  status: "pending" | "running" | "passed" | "failed" | "blocked" | "requires_user_confirmation" | "unavailable";
  runNumber: number;
  commit: string | null;
  summary: string;
  output: string;
  createdAt: number;
  finishedAt: number | null;
}

export interface SwarmMergeRecord {
  id: string;
  swarmId: string;
  integrationWorktreeId: string;
  integrationBranch: string;
  orderedTaskIds: string[];
  mergedTaskIds: string[];
  preTargetCommit: string;
  integratedCommit: string | null;
  postTargetCommit: string | null;
  integratedDiff: string;
  verificationSummary: string[];
  status: "preparing" | "blocked_on_conflict" | "blocked_on_post_merge_failure" | "blocked_on_deverified_branch" | "blocked_on_approval" | "merged" | "rolled_back" | "abandoned";
  conflictSummary: string | null;
  createdAt: number;
  approvedAt: number | null;
}

export interface ProofPackageRecord {
  id: string;
  swarmId: string;
  folder: string;
  summaryFile: string;
  dataFile: string;
  redactionLog: string[];
  createdAt: number;
}

export interface SwarmDashboard {
  run: SwarmRunRecord | null;
  proposal: SwarmProposalRecord | null;
  tasks: SwarmTaskRecord[];
  agents: SwarmAgentRecord[];
  messages: AgentMessage[];
  messageCount: number;
  completionReports: SwarmCompletionReport[];
  verificationCriteria: SwarmVerificationCriterion[];
  merge: SwarmMergeRecord | null;
  proofPackage: ProofPackageRecord | null;
  worktrees: WorktreeRecord[];
  sessions: RuntimeSessionRecord[];
}

// --- Built-in editor -------------------------------------------------------
// Paths crossing this boundary are always project-relative and forward-slashed.
// Rust rebuilds every one of them against the recorded project root, so an
// absolute path here would be refused rather than honoured.

export type FileEntryKind = "file" | "directory";

export interface DirectoryEntry {
  name: string;
  path: string;
  kind: FileEntryKind;
  /** Null for folders. */
  size: number | null;
}

export interface DirectoryListing {
  /** Empty string is the project root. */
  path: string;
  entries: DirectoryEntry[];
  /** True when the folder held more entries than one listing returns. */
  truncated: boolean;
}

export interface FileContent {
  path: string;
  text: string;
  bytes: number;
  /** Sent back on save so a file an agent rewrote is not clobbered. */
  modifiedAt: number | null;
  revision: string;
}

// --- Built-in browser ------------------------------------------------------

/** Where the child webview sits, in CSS pixels relative to the window. */
export interface ViewBounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

/**
 * An element picked in the built-in browser.
 *
 * Every field is text a web page chose. Rust bounds and strips it; nothing
 * here is a path, a command, or anything FlagForge AI resolves.
 */
export interface DesignSelection {
  selector: string;
  snippet: string;
  text: string;
  url: string;
}

/* --- status bar resources ---
 *
 * Mirrors `resources.rs`. CPU is already a share of the whole machine — the
 * Rust side divides by core count — so 100 means "the entire box", never
 * "one core of ten". */

export interface SessionResourceSample {
  sessionId: string;
  /** Share of the whole machine, 0–100. */
  cpuPercent: number;
  /** Resident set size in bytes, summed over the session's process subtree. */
  memoryBytes: number;
}

export interface ResourceReport {
  /** Only sessions that still own a running process. Never a dead pid at 0. */
  sessions: SessionResourceSample[];
  totalCpuPercent: number;
  totalMemoryBytes: number;
}

/** One provider's quota report, as the provider itself recorded it.
 *
 * Mirrors `usage.rs`. Every field is copied from the CLI's own files — nothing
 * here is estimated — so a provider that writes no quota yields null, not 0. */
export interface UsageSample {
  /** Every window the provider reported, session-length window first. */
  windows: UsageWindow[];
  /** ISO-8601 instant the provider wrote this reading. */
  capturedAt: string | null;
}

/**
 * One provider's new reading, pushed as that provider records it.
 *
 * Both sources are written by ordinary work — Claude Code's status line every
 * turn, Codex's rollout every request — so the quota moves while someone is
 * looking at it. This is how the bar hears about it in the moment rather than
 * on the next poll.
 */
export interface UsageUpdate {
  providerId: string;
  /** Null when the source stopped yielding a reading. Never a stand-in zero. */
  sample: UsageSample | null;
}

/** One quota window inside a provider's report. */
export interface UsageWindow {
  /** The provider's own name for it, e.g. "five_hour", "primary". */
  key: string;
  /** 0–100. */
  percentUsed: number;
  /** Unix seconds at which the window resets. */
  resetsAt: number | null;
  /** Length of the window the percentage covers, in minutes. */
  windowMinutes: number | null;
}

/** A token total read from one provider's local session history. */
export interface TokenActivityRecord {
  providerId: string;
  tokens: number;
  /** Unix epoch milliseconds for the provider's recorded turn/event. */
  timestamp: number;
}

/** A CLI detected on this machine and its local history coverage. */
export interface TokenActivityProvider {
  providerId: string;
  displayName: string;
  iconKey: string;
  dataAvailable: boolean;
  note: string | null;
}

/** Snapshot returned by the native local-history scanner. */
export interface TokenActivitySnapshot {
  scannedAt: number;
  records: TokenActivityRecord[];
  providers: TokenActivityProvider[];
}

/* --- provider accounts ---
 *
 * Several sign-ins per CLI. An account is a *directory* FlagForge AI creates and
 * names — never a credential it holds. See `accounts.rs`. */

export interface ProviderAccount {
  id: string;
  /** The agent manifest id, e.g. "claude-code". */
  agentId: string;
  label: string;
  /** At most one per agent. Enforced in Rust, not here. */
  active: boolean;
  createdAt: number;
}

export interface ProviderAccountsView {
  accounts: ProviderAccount[];
  /**
   * Agent ids whose CLI documents a variable that relocates its config folder.
   * Anything absent cannot switch accounts, and the screen says so rather than
   * offering a button that would create a folder nothing reads.
   */
  switchable: string[];
}

/**
 * Whether panes open in their agent's Auto mode, and which agents can honour
 * that. Each CLI owns the exact safeguards of its Auto preset.
 */
export interface AutoPermissionsView {
  enabled: boolean;
  /**
   * Agent ids whose vendor documents an auto mode. Anything absent opens the
   * way it always did, and the screen says so rather than implying the setting
   * reaches every installed agent.
   */
  supportedAgentIds: string[];
  /** Provider Auto modes available as an explicit choice for a swarm run. */
  swarmSupportedAgentIds: string[];
}

/* --- plugins: third-party services agents act through --- */

/** How a user proves who they are to a service. Each vendor uses the method
 * its own documentation prescribes — never one generic shape for all. */
export type PluginAuthKind =
  /** Hosted MCP endpoint; the CLI's MCP OAuth signs in on first use. */
  | "oauth"
  /** Hosted OAuth that first needs the user's own client ID and secret. */
  | "oauthClient"
  /** One pasted token sent as a remote header. */
  | "apiKeyHeader"
  /** One pasted value handed to a local stdio server via its environment. */
  | "envKey"
  /** A database connection assembled from structured fields. */
  | "databaseCredentials"
  /** Public service — no account, nothing stored. */
  | "none";

/** Where a connection stands, as far as FlagForge AI can verify locally. */
export type ConnectionStatus =
  | "connected"
  | "expired"
  | "reauthorizationRequired"
  | "error";

/** How the connect card behaves, decided by Rust from the definition. */
export type PluginConnectFlow =
  /** Sign-in happens on the provider's page via the agent CLI's MCP OAuth. */
  | "authorize"
  /** Provider-specific setup collects an OAuth client ID + secret first. */
  | "oauthClient"
  /** One provider-named secret, created at `keyUrl`, stored in the keychain. */
  | "pasteKey"
  /** A database form: host, port, name, user, password, TLS mode. */
  | "database"
  /** Nothing to authenticate — the connector simply enables. */
  | "enable"
  /** No hosted endpoint exists yet: URL plus credential, advanced path. */
  | "configurable";

/** How an agent reaches the service. */
export type PluginTransport =
  | { kind: "remote"; url: string }
  | { kind: "stdio"; command: string[] };

/** One catalogued service, or one the user defined themselves. */
export interface PluginEntry {
  id: string;
  displayName: string;
  /** One line, shown under the name. Never marketing copy. */
  summary: string;
  /** `developer`, `marketing`, `data`, or `custom`. */
  category: string;
  authKind: PluginAuthKind;
  transport: PluginTransport | null;
  /** Header carrying the credential for a remote server, when relevant. */
  headerName: string | null;
  /** True when the connect screen asks for the endpoint instead of assuming. */
  endpointConfigurable: boolean;
  documentationUrl: string;
  /** What a pasted secret is called for this provider ("FAL key"), if any. */
  keyLabel: string | null;
  /** Where the user creates that key. Shown as the setup link. */
  keyUrl: string | null;
  /** What connecting really grants — only what the tools actually touch. */
  permissions: string[];
  /** Numbered setup steps for the advanced paths, verbatim from the audit. */
  setupSteps: string[];
  flow: PluginConnectFlow;
}

/** One connected plugin. Never carries a secret — only that one exists. */
export interface PluginConnection {
  pluginId: string;
  connectedAt: number;
  authKind: PluginAuthKind;
  status: ConnectionStatus;
  /** Which provider account this is, when known. Never a secret. */
  accountLabel: string | null;
  /** Only ever the last four characters, when a secret is stored. */
  lastFourCharacters: string | null;
  /** When the OAuth grant expires (epoch seconds), if it expires at all. */
  tokenExpiresAt: number | null;
}

/** The whole Plugins screen in one read. */
export interface PluginsView {
  /** False when secure storage is unavailable; connecting with a secret is off. */
  storeAvailable: boolean;
  entries: PluginEntry[];
  connections: PluginConnection[];
  /** Agent ids per connected plugin id. Absent means every capable agent. */
  enabledAgents: Record<string, string[]>;
}

/** What connecting sends. The secret goes straight to the OS keychain. */
export interface PluginConnectInput {
  pluginId: string;
  secret: string | null;
}

/** Structured database credentials for the dedicated PostgreSQL form.
 * Assembled into one connection string in Rust; never logged or returned. */
export interface DatabaseCredentialsInput {
  host: string;
  port: number;
  database: string;
  username: string;
  password: string;
  /** libpq sslmode: `disable`, `prefer`, or `require`. */
  sslMode: "disable" | "prefer" | "require";
}

/** What adding a custom server sends. */
export interface CustomPluginInput {
  displayName: string;
  summary: string;
  transport: PluginTransport;
  headerName: string | null;
  secret: string | null;
}

/* --- ProofStack-owned provider OAuth and the tool registry --- */

/** Where one provider's OAuth flow stands. Carries no token — only that one
 * was stored and when it stops working. */
export type OAuthFlowStatus =
  | {
      kind: "pending";
      providerId: string;
      authorizationUrl: string;
      /** Epoch seconds after which the pending request is stale. */
      expiresAt: number;
    }
  | {
      kind: "completed";
      providerId: string;
      accountLabel: string | null;
      /** Epoch seconds; absent when the provider grants non-expiring tokens. */
      expiresAt: number | null;
      scopes: string[];
    }
  | { kind: "failed"; providerId: string; error: string };

/** A started authorization: the URL to open and when the request goes stale.
 * The state and PKCE verifier never leave the native layer. */
export interface AuthorizationRequestView {
  providerId: string;
  authorizationUrl: string;
  /** Epoch seconds after which the pending request is stale. */
  expiresAt: number;
}

/** Whether one provider has ProofStack-owned OAuth configured here, and the
 * metadata to offer it. No client secret — only that one exists. */
export interface OAuthConfigView {
  providerId: string;
  configured: boolean;
  authorizationEndpoint: string | null;
  redirectUri: string | null;
  scopes: string[];
  pkce: "required" | "supported" | "disabled";
  tokenEndpointAuth: "clientSecretBasic" | "clientSecretPost" | "none";
  /** Present when `configured` is false; safe to show. */
  configurationError: string | null;
}

/** One tool an agent may call right now, discovered from the live provider.
 * Metadata only — never a credential. */
export interface AgentTool {
  providerId: string;
  serverName: string;
  toolName: string;
  description: string;
  inputSchema: unknown;
}

/** The outcome of one real tool execution. A failure is always a failure:
 * `requiresReconnect` marks the cases where retrying cannot help. */
export type ToolCallOutcome =
  | {
      kind: "completed";
      providerId: string;
      toolName: string;
      content: string;
      structuredContent?: unknown;
    }
  | {
      kind: "failed";
      providerId: string;
      toolName: string;
      error: string;
      requiresReconnect: boolean;
    };

/** One provider's standing for one agent, derived from real connection state
 * at call time. Disconnected and expired providers are never available. */
export interface ProviderToolStatus {
  providerId: string;
  available: boolean;
  reason: string | null;
}

/* --- automations --- */

/** When an automation runs on its own. Days use 0 = Sunday … 6 = Saturday and
 * an empty list means every day. `intervalMinutes` replaces the time-of-day
 * entirely when set. */
export interface AutomationSchedule {
  days: number[];
  hour: number;
  minute: number;
  intervalMinutes: number | null;
}

export type AutomationSessionMode = "fresh" | "reuse";

export interface AutomationPermissions {
  modifyFiles: boolean;
  runGateCommands: boolean;
}

export interface AutomationRecord {
  id: string;
  projectId: string;
  name: string;
  prompt: string;
  runtimeId: string;
  /** Exact skill selected for a leading skill command, when pinned. */
  skillId: string | null;
  skillDigest: string | null;
  /** A command run in the project root first; non-zero exit skips the run. */
  precheck: string | null;
  precheckTimeoutMs: number;
  /** `null` is manual-only. */
  schedule: AutomationSchedule | null;
  /** How stale a missed scheduled run may be and still fire on startup. */
  graceMs: number;
  sessionMode: AutomationSessionMode;
  maxRetries: number;
  maxRuntimeMs: number;
  maxChangedFiles: number | null;
  permissions: AutomationPermissions;
  enabled: boolean;
  createdAt: number;
  updatedAt: number;
  lastRunAt: number | null;
  nextRunAt: number | null;
}

/** What the renderer may say about an automation. Ids and derived scheduling
 * state are Rust's to assign. */
export interface AutomationDraftInput {
  name: string;
  projectId: string;
  prompt: string;
  runtimeId: string;
  skillId: string | null;
  skillDigest: string | null;
  precheck: string | null;
  precheckTimeoutMs: number | null;
  schedule: AutomationSchedule | null;
  graceMs: number | null;
  sessionMode: AutomationSessionMode | null;
  maxRetries: number | null;
  maxRuntimeMs: number | null;
  maxChangedFiles: number | null;
}

export type AutomationRunStatus =
  | "preparing"
  | "skipped"
  | "running"
  | "verifying"
  | "awaitingApproval"
  | "passed"
  | "failed"
  | "cancelled"
  | "approved"
  | "discarded";

export interface AutomationTimelineEvent {
  at: number;
  /** A fixed vocabulary: started, precheck, worktree, agent, verification,
   * retry, limit, approval, finished. */
  kind: string;
  message: string;
  detail: string | null;
}

export interface AutomationRunRecord {
  id: string;
  automationId: string;
  projectId: string;
  /** `manual` or `schedule`. */
  trigger: string;
  status: AutomationRunStatus;
  /** 1-based; `maxAttempts` is retries + 1, frozen at start. */
  attempt: number;
  maxAttempts: number;
  startedAt: number;
  finishedAt: number | null;
  worktreePath: string;
  branch: string;
  baseCommit: string;
  sessionId: string | null;
  /** The last gate verdict; full logs live at each check's `outputPath`. */
  gate: StackGateResult | null;
  filesChanged: number | null;
  failureReason: string | null;
  /** The scrubbed tail of the agent's report. A claim, never proof. */
  agentSummary: string | null;
  costUsd: number | null;
  snapshotCommit: string | null;
  mergeCommit: string | null;
  timeline: AutomationTimelineEvent[];
}

/** Rolled up from real run history — never estimated. */
export interface AutomationStats {
  totalRuns: number;
  passedRuns: number;
  failedRuns: number;
  averageDurationMs: number | null;
  lastSuccessAt: number | null;
  lastFailureAt: number | null;
}

export interface AutomationsState {
  automations: AutomationRecord[];
  /** Newest first. */
  runs: AutomationRunRecord[];
  stats: Record<string, AutomationStats>;
}

export interface AutomationProofCheck {
  name: string;
  command: string;
  status: string;
  summary: string;
  durationMs: number;
  outputTail: string;
  /** The full untruncated log on disk. */
  evidencePath: string;
}

export interface AutomationProofFile {
  path: string;
  additions: number;
  deletions: number;
}

/** The structured record of what actually happened in one run. Every field is
 * copied from captured state — nothing is synthesised for presentation. */
export interface AutomationProof {
  runId: string;
  automationName: string;
  status: AutomationRunStatus;
  verdict: string;
  attempts: number;
  maxAttempts: number;
  durationMs: number | null;
  startedAt: number;
  trigger: string;
  checks: AutomationProofCheck[];
  files: AutomationProofFile[];
  filesChanged: number;
  agentSummary: string | null;
  costUsd: number | null;
  baseCommit: string;
  branch: string;
  timeline: AutomationTimelineEvent[];
}

/* --- proofcheck --- */

/** How deep a ProofCheck run goes. Ceilings, not promises — coverage is
 * reported from what actually ran. */
export type ProofCheckPreset = "quick" | "standard" | "launchAudit";

export type ProofCheckTargetType = "url" | "localhost" | "project";

export type ProofCheckRunStatus =
  | "preparing"
  | "discovering"
  | "testing"
  | "reviewing"
  | "complete"
  | "failed"
  | "cancelled";

export type ProofCheckSeverity = "critical" | "major" | "minor" | "suggestion";

/** Confirmed findings carry captured evidence; a suspicion the checks could
 * not confirm is `needsReview` and never moves the score. */
export type ProofCheckFindingStatus = "confirmed" | "needsReview";

export type ProofCheckCategory =
  | "functionality"
  | "reliability"
  | "uiUx"
  | "responsive"
  | "accessibility"
  | "performance";

export type ProofCheckTesterRole =
  | "functional"
  | "visual"
  | "responsive"
  | "accessibility"
  | "reliability"
  | "technical"
  | "performance"
  | "reviewer";

export type ProofCheckAgentState =
  | "waiting"
  | "running"
  | "complete"
  | "failed"
  | "skipped";

export type ProofCheckVerdict =
  | "readyToShip"
  | "readyWithWarnings"
  | "notReady"
  | "inconclusive";

export type ProofCheckConfidence = "low" | "medium" | "high";

/** What the renderer may ask for. Ids, numbering and everything derived are
 * Rust's to assign. Credentials ride here for the run only — they are handed
 * to the engine's memory and never stored on any record. */
export interface ProofCheckSpecInput {
  targetUrl: string;
  projectId: string | null;
  preset: ProofCheckPreset;
  maxPages: number | null;
  maxDurationMs: number | null;
  priorityPaths: string[];
  ignorePaths: string[];
  allowDestructive: boolean;
  username: string | null;
  password: string | null;
}

export interface ProofCheckAgent {
  role: ProofCheckTesterRole;
  state: ProofCheckAgentState;
  /** One concise operational line, never model prose. */
  activity: string;
  findings: number;
  checksCompleted: number;
}

/** One captured record backing a finding: `console` | `network` | `http` |
 * `dom` | `interaction` | `measurement`. Bounded and redacted at capture. */
export interface ProofCheckEvidence {
  kind: string;
  at: number;
  page: string;
  detail: string;
}

export interface ProofCheckFinding {
  /** Assigned by the reviewer: BUG-001, BUG-002, … */
  id: string;
  /** The stable check that produced this — the dedup and cross-run match key. */
  code: string;
  title: string;
  severity: ProofCheckSeverity;
  category: ProofCheckCategory;
  status: ProofCheckFindingStatus;
  confidence: ProofCheckConfidence;
  page: string;
  pagesAffected: string[];
  detectedBy: ProofCheckTesterRole;
  expected: string;
  actual: string;
  impact: string;
  reproduction: string[];
  /** Present only when the evidence supports a concrete direction. */
  suggestedFix: string | null;
  evidence: ProofCheckEvidence[];
  discoveredAt: number;
}

/** One penalty applied to one category — "Why this score?" shows these rows. */
export interface ProofCheckPenaltyEntry {
  findingId: string;
  category: ProofCheckCategory;
  severity: ProofCheckSeverity;
  base: number;
  breadth: number;
  penalty: number;
}

export interface ProofCheckCategoryScore {
  category: ProofCheckCategory;
  /** `null` when the category was not evaluated — never counted as 100. */
  score: number | null;
  weightPct: number;
}

export interface ProofCheckScoreBreakdown {
  start: number;
  penalties: ProofCheckPenaltyEntry[];
  categories: ProofCheckCategoryScore[];
  overall: number;
}

export interface ProofCheckProductionReview {
  verdict: ProofCheckVerdict;
  reason: string;
  works: string[];
  failed: string[];
  biggestRisk: string | null;
  beforeShipping: string[];
  confidence: ProofCheckConfidence;
}

export interface ProofCheckTimelineEvent {
  at: number;
  /** A fixed vocabulary: started, target, discovery, agent, viewport, auth,
   * finding, limit, review, finished. */
  kind: string;
  message: string;
  detail: string | null;
}

export interface ProofCheckRunRecord {
  id: string;
  /** Per-origin sequence — "ProofCheck #14". */
  number: number;
  projectId: string | null;
  targetUrl: string;
  /** The crawl boundary; nothing outside it is fetched. */
  targetOrigin: string;
  targetType: ProofCheckTargetType;
  preset: ProofCheckPreset;
  status: ProofCheckRunStatus;
  startedAt: number;
  finishedAt: number | null;
  maxPages: number;
  maxDurationMs: number;
  priorityPaths: string[];
  ignorePaths: string[];
  allowDestructive: boolean;
  /** Whether credentials were supplied. The credentials are never stored. */
  authProvided: boolean;
  /** The entry point demanded a sign-in the run never got past, so the
   * verdict is Inconclusive rather than a claim about a login screen. */
  authBlocked: boolean;
  agents: ProofCheckAgent[];
  timeline: ProofCheckTimelineEvent[];
  findings: ProofCheckFinding[];
  pagesDiscovered: number;
  pagesTested: number;
  testedPaths: string[];
  checksCompleted: number;
  checksSkipped: number;
  /** Multi-step interaction sequences actually driven. */
  flowsTested: number;
  coveragePct: number | null;
  confidence: ProofCheckConfidence | null;
  score: number | null;
  breakdown: ProofCheckScoreBreakdown | null;
  verdict: ProofCheckVerdict | null;
  summary: string | null;
  productionReview: ProofCheckProductionReview | null;
  failureReason: string | null;
}

export interface ProofCheckState {
  /** Newest first. */
  runs: ProofCheckRunRecord[];
}

/* --- ProofCheck 2.0: project-directory scanning ---
 *
 * A separate model from the URL-run records above. These mirror the Rust
 * `proofcheck::{discovery,scan,workspace}` shapes exactly; the field names are
 * the wire contract. Distinct type names avoid colliding with the URL-run
 * types, whose severity, verdict and category vocabularies differ. */

export type ScanProjectType =
  | "web-app"
  | "api-service"
  | "desktop-app"
  | "mobile-app"
  | "library"
  | "cli"
  | "unknown";

export interface ScanDiscoveryIssue {
  path: string;
  reason: string;
}

export interface ScanDiscoveryReport {
  entriesInspected: number;
  hitEntryLimit: boolean;
  ignoredPaths: string[];
  skippedPaths: ScanDiscoveryIssue[];
  errors: ScanDiscoveryIssue[];
  malformedManifests: string[];
}

export interface ScanProjectProfile {
  type: ScanProjectType;
  frameworks: string[];
  languages: string[];
  packageManagers: string[];
  hasBackend: boolean;
  hasFrontend: boolean;
  hasDatabase: boolean;
  hasApi: boolean;
  hasAuthentication: boolean;
  hasAi: boolean;
  hasContainers: boolean;
  hasInfrastructure: boolean;
  hasMobile: boolean;
  isGitRepo: boolean;
  isEmpty: boolean;
  manifests: string[];
  evidence: string[];
  discovery: ScanDiscoveryReport;
}

export type ScanMode = "quick" | "standard" | "full";

export type ScanStatus =
  | "queued"
  | "discovering"
  | "running"
  | "investigating"
  | "verifying"
  | "reviewing"
  | "complete"
  | "failed"
  | "cancelled";

export type ScanCompletionStatus =
  | "complete"
  | "completeWithLimitations"
  | "partial"
  | "failed";

export type ScanSeverity =
  | "critical"
  | "high"
  | "medium"
  | "low"
  | "info"
  | "unknown";

export type ScanFindingStatus =
  | "detected"
  | "verifying"
  | "confirmed"
  | "highConfidence"
  | "likely"
  | "needsReview"
  | "informational"
  | "unconfirmed"
  | "falsePositive";

export type ScanTriage = "open" | "falsePositive" | "acceptedRisk" | "fixed";

export type ScanCategory =
  | "build"
  | "tests"
  | "runtime"
  | "frontend"
  | "backend"
  | "api"
  | "database"
  | "configuration"
  | "dependency"
  | "deployment"
  | "secret"
  | "authentication"
  | "authorization"
  | "staticSecurity"
  | "infrastructure"
  | "supplyChain"
  | "aiSecurity";

export type ScanScoreCategory =
  | "buildHealth"
  | "automatedTests"
  | "runtimeStability"
  | "coreFunctionality"
  | "security"
  | "configuration"
  | "maintainability";

export type ScanSeveritySource = "external" | "estimated";

export type ScanStageState =
  | "waiting"
  | "running"
  | "complete"
  | "failed"
  | "skipped";

export type LaunchVerdict =
  | "inconclusive"
  | "readyToLaunch"
  | "readyWithWarnings"
  | "notReady"
  | "blockedByCritical";

export interface ScanEvidence {
  kind: string;
  source: string;
  detail: string;
  at: number;
}

export type ScanCommandCheckStatus =
  | "passed"
  | "failed"
  | "notRun"
  | "notApplicable"
  | "blocked"
  | "toolUnavailable"
  | "commandFailed"
  | "invalidOutput"
  | "timedOut"
  | "cancelled";

export interface ScanCommandCheck {
  label: string;
  kind: string;
  program: string;
  args: string[];
  status: ScanCommandCheckStatus;
  exitCode: number | null;
  signal: number | null;
  durationMs: number;
  stdoutTail: string;
  stderrTail: string;
}

export interface ScanVerification {
  decided: ScanFindingStatus;
  rationale: string;
  by: string;
  at: number;
}

export interface ScanFinding {
  id: string;
  code: string;
  category: ScanCategory;
  title: string;
  description: string;
  severity: ScanSeverity;
  severitySource: ScanSeveritySource;
  confidence: number;
  status: ScanFindingStatus;
  triage: ScanTriage;
  file: string | null;
  startLine: number | null;
  endLine: number | null;
  cweId: string | null;
  owaspCategory: string | null;
  cveIds: string[];
  knownExploited: boolean;
  scannerSource: string | null;
  affectedComponent: string | null;
  fixedVersion: string | null;
  dependencyScope: "direct" | "transitive" | "unknown" | null;
  advisorySource: string | null;
  recommendation: string;
  detectedBy: string;
  verification: ScanVerification | null;
  evidence: ScanEvidence[];
  createdAt: number;
}

export interface ScanStage {
  id: string;
  label: string;
  state: ScanStageState;
  activity: string;
  findings: number;
}

export interface ScanTimelineEvent {
  at: number;
  kind: string;
  message: string;
}

export interface ScanCoverageRow {
  label: string;
  discovered: number;
  inspected: number;
}

export interface ScanCategoryScore {
  category: ScanScoreCategory;
  score: number | null;
  weightPct: number;
}

export interface ScanBreakdown {
  categories: ScanCategoryScore[];
  launchScore: number;
  /** `null` when this scan did not run a security stage. */
  securityScore: number | null;
  coveragePct: number | null;
  coveragePenalty: number;
  verdict: LaunchVerdict;
}

export interface ScanRuntimeTarget {
  scheme: string;
  host: string;
  port: number;
}

export interface ScanRuntimeTargetCandidate {
  command: string;
  source: string;
  reason: string;
  suggestedPort: number | null;
}

export interface ScanComparison {
  previousScore: number | null;
  fixed: string[];
  newIssues: string[];
  regressions: string[];
}

/** Which agent CLI this scan's agent stages ran under. */
export interface ScanAgentRuntime {
  id: string;
  displayName: string;
  /** True when this was not the preferred default (Claude Code). */
  fallback: boolean;
  /** True when the CLI's own status command confirmed a sign-in. */
  signedInConfirmed: boolean;
}

/* --- the autonomous investigation (ProofCheck's adversarial engine) --- */

export type InvestigationPhase =
  | "initializing"
  | "discovering"
  | "hypothesizing"
  | "investigating"
  | "validating"
  | "reviewing"
  | "complete";

export type InvestigationStopReason =
  | "budgetExhausted"
  | "coverageTargetMet"
  | "noNewHypotheses"
  | "lowValueRemaining"
  | "cancelled";

export type SurfaceKind =
  | "application"
  | "frontend"
  | "backend"
  | "api"
  | "authentication"
  | "authorization"
  | "database"
  | "filesystem"
  | "uploads"
  | "externalServices"
  | "aiLlm"
  | "backgroundWorkers"
  | "queues"
  | "webSockets"
  | "cli"
  | "configuration"
  | "buildDeployment"
  | "infrastructure"
  | "userRoles"
  | "dataFlows"
  | "trustBoundaries"
  | "inputSurfaces"
  | "sensitiveOperations"
  | "runtimeBehavior";

export type SurfaceStatus =
  | "discovered"
  | "investigated"
  | "deeplyInvestigated"
  | "runtimeValidated"
  | "unresolved";

export type HypothesisStatus =
  | "proposed"
  | "investigating"
  | "confirmed"
  | "rejected"
  | "unresolved";

export type InvestigationOutcome = "completed" | "failed" | "timedOut";

export interface AttackSurfaceNode {
  id: string;
  kind: SurfaceKind;
  label: string;
  evidence: string[];
  confidence: number;
  status: SurfaceStatus;
  related: string[];
  createdAt: number;
}

export interface AttackSurfaceModel {
  nodes: AttackSurfaceNode[];
  edges: Array<[string, string]>;
}

export interface SurfaceCoverage {
  discovered: number;
  investigated: number;
  deeplyInvestigated: number;
  runtimeValidated: number;
  unresolved: number;
}

export interface InvestigationObservation {
  id: string;
  summary: string;
  source: string;
  surfaceId: string | null;
  at: number;
}

export interface InvestigationHypothesis {
  id: string;
  statement: string;
  surfaceId: string;
  fromObservations: string[];
  priority: number;
  potentialSeverity: ScanSeverity;
  status: HypothesisStatus;
  resolution: string | null;
  createdAt: number;
}

export interface InvestigationRecord {
  id: string;
  hypothesisId: string;
  surfaceId: string;
  agent: string;
  prompt: string;
  observations: InvestigationObservation[];
  /** Evidence-backed findings produced by this investigation, still subject
   * to the scan's independent verification lifecycle. */
  findings: ScanFinding[];
  outcome: InvestigationOutcome;
  failure: string | null;
  at: number;
  durationMs: number;
}

export interface InvestigationBranch {
  id: string;
  parentHypothesisId: string;
  surfaceId: string;
  description: string;
  at: number;
  yieldedFindings: boolean;
}

export interface InvestigationBudget {
  maxInvestigations: number;
  maxDurationMs: number;
  maxDepth: number;
}

export interface InvestigationCounts {
  surfacesDiscovered: number;
  surfacesInvestigated: number;
  surfacesDeep: number;
  surfacesRuntimeValidated: number;
  surfacesUnresolved: number;
  hypothesesTotal: number;
  hypothesesConfirmed: number;
  hypothesesRejected: number;
  hypothesesUnresolved: number;
  investigationsRun: number;
  branches: number;
}

export interface ToolCallRecord {
  tool: string;
  argument: string;
  allowed: boolean;
  ok: boolean;
  detail: string;
  at: number;
}

export interface InvestigationState {
  phase: InvestigationPhase;
  budget: InvestigationBudget;
  startedAt: number;
  surface: AttackSurfaceModel;
  observations: InvestigationObservation[];
  hypotheses: InvestigationHypothesis[];
  investigations: InvestigationRecord[];
  branches: InvestigationBranch[];
  investigationsRun: number;
  stopReason: InvestigationStopReason | null;
  coverageTargetPct: number;
  audit: { calls: ToolCallRecord[] };
}

export interface ProjectScan {
  id: string;
  workspaceId: string;
  number: number;
  mode: ScanMode;
  status: ScanStatus;
  completionStatus: ScanCompletionStatus;
  profile: ScanProjectProfile;
  startedAt: number;
  finishedAt: number | null;
  stages: ScanStage[];
  timeline: ScanTimelineEvent[];
  findings: ScanFinding[];
  commandChecks: ScanCommandCheck[];
  coverage: ScanCoverageRow[];
  breakdown: ScanBreakdown | null;
  summary: string | null;
  finalReview: string | null;
  /** The agent CLI the agent stages ran under, or null when none could. */
  agentRuntime: ScanAgentRuntime | null;
  /** Set only when the user explicitly authorized local runtime testing. */
  runtimeTarget: ScanRuntimeTarget | null;
  runtimeCandidates: ScanRuntimeTargetCandidate[];
  checksSkipped: string[];
  toolsUnavailable: string[];
  filesAnalyzed: number;
  dependenciesChecked: number;
  routesTested: number;
  analysisSymbols: number;
  analysisEdges: number;
  repoDirtyBefore: boolean;
  repoModified: boolean;
  failureReason: string | null;
  /** The autonomous investigation record, present on Standard/Full scans. */
  investigation: InvestigationState | null;
}

export interface ProofCheckWorkspace {
  id: string;
  name: string;
  projectDir: string;
  profile: ScanProjectProfile;
  createdAt: number;
  lastScanAt: number | null;
  folderAccessible: boolean;
  scans: ProjectScan[];
}

/** The event payload for a scan update: which workspace, and the scan. */
export interface ScanUpdate {
  workspaceId: string;
  scan: ProjectScan;
}

/* --- Account session and billing ------------------------------------------ */

/** The plan vocabulary the app understands. Everything the site calls
 * anything other than Pro reads as free — an unknown plan never unlocks. */
export type Plan = "free" | "pro";

export type BillingCycle = "monthly" | "annual";

/**
 * The signed-in account, as the app may see it. The session token itself
 * never crosses into the renderer — Rust holds it and answers for it.
 */
export interface SessionView {
  signedIn: boolean;
  email: string | null;
  name: string | null;
  plan: Plan;
  /** The active subscription cadence, when the backend can verify one. */
  interval: BillingCycle | null;
}

/** The event Rust emits after the stored session changes. */
export type SessionChangedEvent = SessionView;
