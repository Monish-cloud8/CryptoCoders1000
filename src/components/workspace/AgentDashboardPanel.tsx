import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  listRuntimeSessions,
  onRuntimeExit,
  onRuntimeStatus,
} from "../../lib/api";
import { AgentIcon } from "../AgentIcon";
import {
  agentDashboardPrompt,
  agentDashboardPromptRevision,
  subscribeAgentDashboardPrompts,
  type AgentDashboardPrompt,
} from "../../workspace/agentDashboardPrompts";
import { activitySummaryProviderId } from "../../workspace/activitySummary";
import {
  ONBOARDING_CHOICES_CHANGED,
  readChoices,
} from "../../workspace/onboarding";
import { requestRuntimeActivitySummary } from "../../workspace/runtimeActivitySummary";
import type {
  ProjectRecord,
  RuntimeDetection,
  RuntimeSessionRecord,
  WorkspaceConfiguration,
} from "../../types";
import "./AgentDashboardPanel.css";

type DashboardGroup = "status" | "project";
type DashboardFilter = "all" | "needs" | "working" | "idle";
type AgentState = "needs" | "working" | "idle";

type DashboardAgent = {
  session: RuntimeSessionRecord;
  prompt: AgentDashboardPrompt | null;
  projectName: string;
  workspaceName: string;
  terminalName: string;
  title: string;
  doing: string;
  state: AgentState;
};

type AgentDashboardPanelProps = {
  projects: ProjectRecord[];
  configurations: WorkspaceConfiguration[];
  runtimes: RuntimeDetection[] | null;
  visible: boolean;
  onOpenSession: (session: RuntimeSessionRecord) => void | Promise<void>;
};

const OUTPUT_QUIET_MS = 8_000;
const PROMPT_RESPONSE_TIMEOUT_MS = 5 * 60_000;

function sessionIsLive(session: RuntimeSessionRecord): boolean {
  return (
    session.status === "preparing" ||
    session.status === "waitingForConfirmation" ||
    session.status === "starting" ||
    session.status === "running" ||
    session.status === "stopping"
  );
}

function dashboardSession(session: RuntimeSessionRecord): boolean {
  return (
    sessionIsLive(session) &&
    session.workspaceConfigurationId !== null &&
    session.terminalConfigurationId !== null &&
    session.transport !== "pipes"
  );
}

function withPeriod(text: string): string {
  const trimmed = text.trim();
  if (trimmed.length === 0 || /[.!?…]$/.test(trimmed)) return trimmed;
  return `${trimmed}.`;
}

function stateFor(
  session: RuntimeSessionRecord,
  prompt: AgentDashboardPrompt | null,
  now: number,
): AgentState {
  if (session.status === "waitingForConfirmation") return "needs";
  if (session.status !== "running" || prompt === null) return "idle";
  if (prompt.settledAt !== null) return "idle";

  // A live CLI process, its command line, and filesystem activity do not mean
  // the agent has work. A submitted prompt arms the turn; output after that
  // prompt keeps it Working until the terminal has gone quiet.
  if (prompt.lastOutputAt !== null && prompt.lastOutputAt >= prompt.submittedAt) {
    return now - prompt.lastOutputAt < OUTPUT_QUIET_MS ? "working" : "idle";
  }
  return now - prompt.submittedAt < PROMPT_RESPONSE_TIMEOUT_MS
    ? "working"
    : "idle";
}

function stateLabel(state: AgentState): string {
  if (state === "needs") return "Needs you";
  return state === "working" ? "Working" : "Idle";
}

function taskSentence(
  session: RuntimeSessionRecord,
  prompt: AgentDashboardPrompt | null,
  state: AgentState,
): string {
  if (state === "needs") return "Waiting for your confirmation to continue.";
  if (session.status === "preparing" || session.status === "starting") {
    return "Starting this agent session; waiting for your first task.";
  }
  if (session.status === "stopping") return "This agent session is stopping.";
  if (state === "working" && prompt !== null) return withPeriod(prompt.taskLabel);
  if (prompt !== null && prompt.settledAt !== null) {
    return "Conversation interrupted. Waiting for the next task.";
  }
  return prompt === null
    ? "Waiting for the first task."
    : "Waiting for the next task.";
}

function AgentCard({
  agent,
  iconKey,
  onClick,
}: {
  agent: DashboardAgent;
  iconKey: string;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      className="agent-dashboard__card"
      data-state={agent.state}
      onClick={onClick}
      aria-label={`Focus ${agent.title} in ${agent.projectName}`}
      title={`Show ${agent.terminalName} in ${agent.workspaceName}`}
    >
      <span className="agent-dashboard__card-icon" aria-hidden="true">
        <AgentIcon iconKey={iconKey} size={19} colored />
        <span className="agent-dashboard__presence" data-state={agent.state} />
      </span>
      <span className="agent-dashboard__card-main">
        <span className="agent-dashboard__card-title">{agent.title}</span>
        <span className="agent-dashboard__card-meta">
          {agent.session.runtimeName} <span aria-hidden="true">·</span> {agent.projectName}
        </span>
        <span className="agent-dashboard__card-doing">{agent.doing}</span>
      </span>
      <span className="agent-dashboard__state" data-state={agent.state}>
        <span className="agent-dashboard__state-dot" data-state={agent.state} />
        {stateLabel(agent.state)}
      </span>
    </button>
  );
}

export function AgentDashboardPanel({
  projects,
  configurations,
  runtimes,
  visible,
  onOpenSession,
}: AgentDashboardPanelProps) {
  const [sessions, setSessions] = useState<RuntimeSessionRecord[]>([]);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [group, setGroup] = useState<DashboardGroup>("status");
  const [filter, setFilter] = useState<DashboardFilter>("all");
  const [now, setNow] = useState(() => Date.now());
  const [promptRevision, setPromptRevision] = useState(() => agentDashboardPromptRevision());
  const [configuredDefaultId, setConfiguredDefaultId] = useState(
    () => readChoices().defaultAgentId,
  );
  const refreshSessions = useRef<() => void>(() => {});

  useEffect(
    () =>
      subscribeAgentDashboardPrompts(() =>
        setPromptRevision(agentDashboardPromptRevision()),
      ),
    [],
  );

  useEffect(() => {
    const refreshDefault = () =>
      setConfiguredDefaultId(readChoices().defaultAgentId);
    window.addEventListener(ONBOARDING_CHOICES_CHANGED, refreshDefault);
    return () =>
      window.removeEventListener(ONBOARDING_CHOICES_CHANGED, refreshDefault);
  }, []);

  useEffect(() => {
    if (!visible) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1_000);
    return () => window.clearInterval(timer);
  }, [visible]);

  useEffect(() => {
    let disposed = false;
    let loadingList = false;
    const unlisteners: Array<() => void> = [];

    const refresh = async () => {
      if (loadingList) return;
      loadingList = true;
      try {
        const records = await listRuntimeSessions();
        if (disposed) return;
        const visibleRecords = records.filter(dashboardSession);
        setSessions(visibleRecords);
        setLoadError(null);
        setLoading(false);
      } catch {
        if (!disposed) {
          setLoadError("Agent status could not be loaded.");
          setLoading(false);
        }
      } finally {
        loadingList = false;
      }
    };

    refreshSessions.current = () => void refresh();

    const register = async () => {
      const registrations = await Promise.all([
        onRuntimeStatus(() => refreshSessions.current()),
        onRuntimeExit(() => refreshSessions.current()),
      ].map((registration) => registration.catch(() => null)));
      for (const unlisten of registrations) {
        if (unlisten === null) continue;
        if (disposed) unlisten();
        else unlisteners.push(unlisten);
      }
      if (!disposed) await refresh();
    };

    void register();
    const refreshTimer = window.setInterval(() => { if (!document.hidden) void refresh(); }, 4_000);
    return () => {
      disposed = true;
      refreshSessions.current = () => {};
      window.clearInterval(refreshTimer);
      for (const unlisten of unlisteners) unlisten();
    };
  }, []);

  const projectsById = useMemo(
    () => new Map(projects.map((project) => [project.id, project])),
    [projects],
  );
  const configurationsById = useMemo(
    () => new Map(configurations.map((configuration) => [configuration.id, configuration])),
    [configurations],
  );
  const runtimeIcons = useMemo(
    () => new Map((runtimes ?? []).map((runtime) => [runtime.runtimeId, runtime.iconKey])),
    [runtimes],
  );

  const agents = useMemo<DashboardAgent[]>(() => {
    return sessions
      .map((session) => {
        const prompt = agentDashboardPrompt(session.id);
        const state = stateFor(
          session,
          prompt,
          now,
        );
        const configuration = session.workspaceConfigurationId
          ? configurationsById.get(session.workspaceConfigurationId)
          : undefined;
        const terminal = configuration?.terminals.find(
          (entry) => entry.id === session.terminalConfigurationId,
        );
        const project = projectsById.get(session.projectId);
        const projectName = project?.name ?? configuration?.name ?? "Workspace";
        const workspaceName = configuration?.name ?? projectName;
        const terminalName = terminal?.displayName ?? session.runtimeName;
        const liveTitle =
          state === "working" && prompt !== null
            ? (prompt.taskTitle || prompt.taskLabel).trim()
            : "";
        const title = liveTitle.length > 0 ? liveTitle : terminalName || session.runtimeName;
        return {
          session,
          prompt,
          projectName,
          workspaceName,
          terminalName,
          title,
          doing: taskSentence(session, prompt, state),
          state,
        };
      })
      .sort((left, right) => {
        const stateRank = (state: AgentState) =>
          state === "needs" ? 0 : state === "working" ? 1 : 2;
        return (
          stateRank(left.state) - stateRank(right.state) ||
          (right.session.startedAt ?? 0) - (left.session.startedAt ?? 0)
        );
      });
  }, [configurationsById, now, promptRevision, projectsById, sessions]);

  useEffect(() => {
    if (!visible) return;
    for (const agent of agents) {
      const source = agent.prompt?.sourcePrompt?.trim() ?? "";
      if (agent.state !== "working" || source.length === 0) continue;
      const providerId = activitySummaryProviderId(
        runtimes,
        configuredDefaultId,
        agent.session.runtimeId,
      );
      if (providerId === null) continue;
      void requestRuntimeActivitySummary(agent.session.id, source, providerId);
    }
  }, [agents, configuredDefaultId, runtimes, visible]);

  const counts = useMemo(
    () => ({
      total: agents.length,
      needs: agents.filter((agent) => agent.state === "needs").length,
      working: agents.filter((agent) => agent.state === "working").length,
      idle: agents.filter((agent) => agent.state === "idle").length,
    }),
    [agents],
  );
  const filteredAgents = useMemo(
    () =>
      filter === "all"
        ? agents
        : agents.filter((agent) => agent.state === filter),
    [agents, filter],
  );
  const projectsWithAgents = useMemo(
    () => new Set(agents.map((agent) => agent.session.projectId)).size,
    [agents],
  );
  const barTotal = Math.max(counts.total, 1);

  const openSession = useCallback(
    (session: RuntimeSessionRecord) => void onOpenSession(session),
    [onOpenSession],
  );

  const renderCard = (agent: DashboardAgent) => (
    <AgentCard
      key={agent.session.id}
      agent={agent}
      iconKey={runtimeIcons.get(agent.session.runtimeId) ?? agent.session.runtimeId}
      onClick={() => openSession(agent.session)}
    />
  );

  return (
    <div className="agent-dashboard">
      <header className="agent-dashboard__head">
        <div className="agent-dashboard__headline">
          <strong className="agent-dashboard__total">{counts.total}</strong>
          <div className="agent-dashboard__head-copy">
            <h1>agents</h1>
            <p>
              {counts.working} working <span aria-hidden="true">·</span> {counts.idle} idle
              {counts.needs > 0 ? (
                <> <span aria-hidden="true">·</span> {counts.needs} need you</>
              ) : null}
            </p>
          </div>
        </div>
        <div
          className="agent-dashboard__group-switch"
          role="tablist"
          aria-label="Group agents by"
        >
          {(["status", "project"] as const).map((entry) => (
            <button
              key={entry}
              type="button"
              role="tab"
              aria-selected={group === entry}
              onClick={() => setGroup(entry)}
            >
              {entry === "status" ? "Status" : "Project"}
            </button>
          ))}
        </div>
      </header>

      <div
        className="agent-dashboard__mix"
        role="img"
        aria-label={`${counts.working} working, ${counts.needs} needing attention, ${counts.idle} idle`}
      >
        <span
          className="agent-dashboard__mix-working"
          style={{ width: `${(counts.working / barTotal) * 100}%` }}
        />
        <span
          className="agent-dashboard__mix-needs"
          style={{ width: `${(counts.needs / barTotal) * 100}%` }}
        />
        <span
          className="agent-dashboard__mix-idle"
          style={{ width: `${(counts.idle / barTotal) * 100}%` }}
        />
      </div>

      <div className="agent-dashboard__toolbar">
        <div className="agent-dashboard__filters" role="group" aria-label="Filter agents">
          {([
            ["all", "All", counts.total],
            ["needs", "Needs you", counts.needs],
            ["working", "Working", counts.working],
            ["idle", "Idle", counts.idle],
          ] as const).map(([key, label, count]) => (
            <button
              key={key}
              type="button"
              className="agent-dashboard__filter"
              data-active={filter === key}
              onClick={() => setFilter(key)}
            >
              {key !== "all" ? (
                <span className="agent-dashboard__filter-dot" data-state={key} />
              ) : null}
              {label} <span className="agent-dashboard__filter-count">{count}</span>
            </button>
          ))}
        </div>
        <span className="agent-dashboard__scope">
          {projectsWithAgents} {projectsWithAgents === 1 ? "project" : "projects"}
        </span>
      </div>

      {loadError !== null ? (
        <div className="agent-dashboard__notice" role="status">
          {loadError}
          <button type="button" onClick={() => refreshSessions.current()}>
            Retry
          </button>
        </div>
      ) : null}

      <div className="agent-dashboard__content">
        {loading ? (
          <div className="agent-dashboard__empty">
            <span className="agent-dashboard__empty-mark" aria-hidden="true">···</span>
            <h2>Finding your agents</h2>
            <p>Checking live sessions across your workspaces.</p>
          </div>
        ) : filteredAgents.length === 0 ? (
          <div className="agent-dashboard__empty">
            <span className="agent-dashboard__empty-mark" aria-hidden="true">▦</span>
            <h2>{agents.length === 0 ? "No agents running" : "No agents in this view"}</h2>
            <p>
              {agents.length === 0
                ? "Start an agent in a workspace to see its task and live activity here."
                : "Choose another filter to see the rest of your agents."}
            </p>
          </div>
        ) : group === "status" ? (
          <div className="agent-dashboard__sections">
            {([
              ["needs", "Needs you"],
              ["working", "Working"],
              ["idle", "Idle"],
            ] as const).map(([state, label]) => {
              const section = filteredAgents.filter((agent) => agent.state === state);
              if (section.length === 0) return null;
              return (
                <section className="agent-dashboard__section" key={state}>
                  <h2 className="agent-dashboard__section-title" data-state={state}>
                    <span className="agent-dashboard__section-dot" />
                    {label} <span>{section.length}</span>
                  </h2>
                  <div className="agent-dashboard__grid">{section.map(renderCard)}</div>
                </section>
              );
            })}
          </div>
        ) : (
          <div className="agent-dashboard__sections">
            {Array.from(
              filteredAgents.reduce((groups, agent) => {
                const current = groups.get(agent.session.projectId) ?? [];
                current.push(agent);
                groups.set(agent.session.projectId, current);
                return groups;
              }, new Map<string, DashboardAgent[]>()),
            )
              .sort((left, right) => left[1][0].projectName.localeCompare(right[1][0].projectName))
              .map(([projectId, section]) => (
                <section className="agent-dashboard__section" key={projectId}>
                  <h2 className="agent-dashboard__section-title agent-dashboard__section-title--project">
                    {section[0].projectName} <span>{section.length}</span>
                  </h2>
                  <div className="agent-dashboard__grid">{section.map(renderCard)}</div>
                </section>
              ))}
          </div>
        )}
      </div>
    </div>
  );
}
