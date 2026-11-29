import { useEffect, useMemo, useState } from "react";
import { EmbeddedTerminal } from "../workspace/EmbeddedTerminal";
import { TerminalActivity } from "../workspace/TerminalActivity";
import { TerminalFlipContainer } from "../workspace/TerminalFlipContainer";
import {
  abandonSwarmIntegration,
  acknowledgeSwarmMessage,
  advanceSwarm,
  approveSwarmMerge,
  cancelSwarmTask,
  confirmSwarmCriterion,
  continueSwarmIntegration,
  errorMessage,
  exportSwarmProof,
  getSwarmDashboard,
  launchSwarm,
  prepareSwarmIntegration,
  retrySwarmTask,
  resumeSwarmAgent,
  rollbackSwarmMerge,
  sendSwarmMessage,
} from "../../lib/api";
import { agentCanReceive, agentLabel, displayRole } from "../../workspace/swarm";
import { ELAPSED_CLOCK_MS } from "../../workspace/session";
import { usePageVisibility } from "../../workspace/usePageVisibility";
import { useTerminalActivity } from "../../workspace/useTerminalActivity";
import type { RuntimeSessionsApi } from "../../workspace/useRuntimeSessions";
import type {
  ProjectRecord,
  RuntimeSessionRecord,
  SwarmAgentRecord,
  SwarmDashboard,
  WorkspaceConfiguration,
} from "../../types";

type Tab = "topology" | "terminals" | "messages" | "verification" | "integration";

const TAB_LABELS: Record<Tab, string> = {
  topology: "Run",
  terminals: "Terminals",
  messages: "Messages",
  verification: "Verification",
  integration: "Proof",
};

function AgentNode({
  agent,
  selected,
  onSelect,
}: {
  agent: SwarmAgentRecord;
  selected: boolean;
  onSelect: () => void;
}) {
  return (
    <button
      type="button"
      className="swarm-node"
      data-status={agent.status}
      data-selected={selected}
      onClick={onSelect}
    >
      <span className="swarm-node__orb" aria-hidden="true">{displayRole(agent.role).slice(0, 1)}</span>
      <strong>{displayRole(agent.role)}</strong>
      <span>{agent.status.replace(/_/g, " ")}</span>
      <small>{agent.runtimeId}{agent.modelId ? ` · ${agent.modelId}` : ""}</small>
    </button>
  );
}

function SwarmTerminalCard({
  agent,
  session,
  project,
  runtime,
  taskTitle,
}: {
  agent: SwarmAgentRecord;
  session: RuntimeSessionRecord | null;
  project: ProjectRecord;
  runtime: RuntimeSessionsApi;
  taskTitle: string | null;
}) {
  const [now, setNow] = useState(() => Date.now());
  const pageVisible = usePageVisibility();
  const [activityOpen, setActivityOpen] = useState(false);
  const terminalActivity = useTerminalActivity(session?.id ?? null);
  const live = session !== null && !["stopped", "completed", "failed"].includes(session.status);

  useEffect(() => {
    setActivityOpen(false);
  }, [session?.id]);

  useEffect(() => {
    if (!live || !pageVisible) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), ELAPSED_CLOCK_MS);
    return () => clearInterval(timer);
  }, [live, pageVisible]);

  return (
    <article className="swarm-terminal-card">
      <header>
        <strong>{displayRole(agent.role)}</strong>
        <span>{agent.runtimeId} · {agent.status.replace(/_/g, " ")}</span>
        {session !== null ? (
          <button
            type="button"
            className="swarm-terminal-card__activity-toggle"
            aria-label={activityOpen ? "Return to terminal" : "See live activity for this terminal"}
            aria-pressed={activityOpen}
            onClick={() => setActivityOpen((open) => !open)}
          >
            {activityOpen ? "Terminal" : "See Activity"}
          </button>
        ) : null}
      </header>
      <div className="swarm-terminal-card__body">
        {session !== null ? (
          <TerminalFlipContainer
            flipped={activityOpen}
            front={
              <EmbeddedTerminal
                sessionId={session.id}
                subscribeOutput={runtime.subscribeOutput}
                onInput={runtime.sendInput}
                onResize={runtime.resize}
                retain={["preparing", "waitingForConfirmation", "starting", "running", "stopping"].includes(session.status)}
                label={`${displayRole(agent.role)} terminal for ${project.name}`}
              />
            }
            back={
              <TerminalActivity
                activity={terminalActivity}
                summary={taskTitle}
                sessionStatus={session.status}
                now={now}
              />
            }
          />
        ) : (
          <p>No live session. The worktree is preserved.</p>
        )}
      </div>
    </article>
  );
}

export function SwarmRunView({
  project,
  configuration,
  runtime,
  onHome,
  onDashboard,
}: {
  project: ProjectRecord;
  configuration: WorkspaceConfiguration;
  runtime: RuntimeSessionsApi;
  onHome: () => void;
  onDashboard?: (dashboard: SwarmDashboard) => void;
}) {
  const [dashboard, setDashboard] = useState<SwarmDashboard | null>(null);
  const [tab, setTab] = useState<Tab>("topology");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [selectedAgent, setSelectedAgent] = useState<string | null>(null);
  const [recipient, setRecipient] = useState("all");
  const [message, setMessage] = useState("");
  const [messageQuery, setMessageQuery] = useState("");

  useEffect(() => {
    if (dashboard !== null) onDashboard?.(dashboard);
  }, [dashboard, onDashboard]);

  const replace = async (action: () => Promise<SwarmDashboard>) => {
    setBusy(true);
    setError(null);
    try {
      setDashboard(await action());
    } catch (cause: unknown) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    let active = true;
    void getSwarmDashboard(configuration.id).then((value) => {
      if (active) setDashboard(value);
    });
    return () => { active = false; };
  }, [configuration.id]);

  useEffect(() => {
    if (dashboard?.run === null || dashboard === null) return;
    if (["closed", "cancelled"].includes(dashboard.run.status)) return;
    const timer = window.setInterval(() => {
      void advanceSwarm(configuration.id)
        .then((next) => {
          if (next !== null) setDashboard(next);
        })
        .catch((cause: unknown) => setError(errorMessage(cause)));
    }, 1_500);
    return () => window.clearInterval(timer);
  }, [configuration.id, dashboard?.run?.id, dashboard?.run?.status]);

  const selected = dashboard?.agents.find((agent) => agent.id === selectedAgent) ?? null;
  const positions = useMemo(() => {
    const count = dashboard?.agents.length ?? 0;
    return Array.from({ length: count }, (_, index) => {
      const angle = -Math.PI / 2 + (Math.PI * 2 * index) / Math.max(count, 1);
      return { x: 50 + Math.cos(angle) * 34, y: 50 + Math.sin(angle) * 35 };
    });
  }, [dashboard?.agents.length]);
  const visibleMessages = useMemo(() => {
    const query = messageQuery.trim().toLowerCase();
    if (!query || dashboard === null) return dashboard?.messages ?? [];
    return dashboard.messages.filter((entry) => [
      entry.subject,
      entry.content,
      entry.messageType,
      entry.senderAgentId ?? "coordinator",
      ...entry.recipientAgentIds,
    ].some((value) => value.toLowerCase().includes(query)));
  }, [dashboard, messageQuery]);

  if (dashboard === null) return <div className="swarm-run-loading">Loading swarm state…</div>;

  if (dashboard.run === null) {
    const proposal = dashboard.proposal;
    const prepared = proposal !== null && dashboard.worktrees.some((record) => record.proposalId === proposal.id && record.state === "active");
    return proposal?.status === "approved" ? (
      <section className="swarm-launch-card">
        <span className="swarm-section-head__step">Launch readiness</span>
        <h2>Your isolated roster is ready</h2>
        <p>Every worker will run in a visible terminal. Writable agents use their prepared branches; permission, trust, and login prompts always stop automation.</p>
        {error !== null ? <p className="mcv__error" role="alert">{error}</p> : null}
        <button
          type="button"
          className="mcv__primary"
          disabled={!prepared || busy}
          onClick={() => void replace(() => launchSwarm(configuration.id, proposal.id, proposal.version))}
        >
          {busy ? "Launching…" : "Launch visible swarm"}
        </button>
        {!prepared ? <small>Prepare the writable workspaces first.</small> : null}
      </section>
    ) : null;
  }

  return (
    <section className="swarm-run" aria-label={`ProofSwarm run for ${project.name}`}>
      <header className="swarm-run__bar">
        <button type="button" className="swarm-run__identity" onClick={onHome}>
          <span className="swarm-live-dot" />
          <span><strong>{configuration.name}</strong><small>{dashboard.agents.filter((agent) => ["working", "ready", "launching"].includes(agent.status)).length} live</small></span>
        </button>
        <nav aria-label="Swarm views">
          {(Object.keys(TAB_LABELS) as Tab[]).map((entry) => (
            <button key={entry} type="button" data-active={tab === entry} onClick={() => setTab(entry)}>
              {TAB_LABELS[entry]}
              {entry === "messages" && dashboard.messages.length > 0 ? <span>{dashboard.messages.length}</span> : null}
            </button>
          ))}
        </nav>
        <div className="swarm-run__state"><strong>{dashboard.run.status.replace(/_/g, " ")}</strong><button type="button" onClick={onHome}>Home</button></div>
      </header>

      {error !== null ? <p className="mcv__error swarm-run__error" role="alert">{error}</p> : null}

      {tab === "topology" ? (
        <div className="swarm-topology">
          <svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
            {positions.map((position, index) => (
              <line key={dashboard.agents[index]?.id} x1="50" y1="50" x2={position.x} y2={position.y} />
            ))}
          </svg>
          <div className="swarm-commander-node"><span>◆</span><strong>Commander</strong><small>{dashboard.run.status.replace(/_/g, " ")}</small></div>
          {dashboard.agents.map((agent, index) => (
            <div className="swarm-node-position" key={agent.id} style={{ left: `${positions[index].x}%`, top: `${positions[index].y}%` }}>
              <AgentNode agent={agent} selected={selected?.id === agent.id} onSelect={() => setSelectedAgent(agent.id)} />
            </div>
          ))}
          {selected !== null ? (
            <aside className="swarm-agent-inspector">
              <button type="button" onClick={() => setSelectedAgent(null)}>×</button>
              <span>{displayRole(selected.role)}</span>
              <h3>{dashboard.tasks.find((task) => task.id === selected.taskId)?.title}</h3>
              <p>{selected.status.replace(/_/g, " ")} · prompt v{selected.promptVersion}</p>
              <code>{selected.branch ?? "Read-only project view"}</code>
              <div>
                <button type="button" onClick={() => setTab("terminals")}>Open terminal</button>
                <button type="button" onClick={() => { setRecipient(selected.id); setTab("messages"); }}>Message</button>
                {["needs_login", "needs_trust", "needs_permission"].includes(selected.status) ? (
                  <button type="button" onClick={() => void replace(() => resumeSwarmAgent(configuration.id, selected.id))}>I handled it</button>
                ) : null}
              </div>
            </aside>
          ) : null}
        </div>
      ) : null}

      {tab === "terminals" ? (
        <div className="swarm-terminal-grid">
          {dashboard.agents.map((agent) => {
            const session = runtime.byTerminal[agent.terminalConfigurationId]
              ?? dashboard.sessions.find((entry) => entry.id === agent.runtimeSessionId)
              ?? null;
            const taskTitle = dashboard.tasks.find((task) => task.id === agent.taskId)?.title ?? null;
            return (
              <SwarmTerminalCard
                key={agent.id}
                agent={agent}
                session={session}
                project={project}
                runtime={runtime}
                taskTitle={taskTitle}
              />
            );
          })}
        </div>
      ) : null}

      {tab === "messages" ? (
        <div className="swarm-messages">
          <div className="swarm-message-list">
            <label className="swarm-message-filter">Filter the full timeline<input value={messageQuery} onChange={(event) => setMessageQuery(event.currentTarget.value)} placeholder="agent, type, subject, content…" /></label>
            {visibleMessages.length === 0 ? <p>No matching agent messages yet.</p> : visibleMessages.map((entry) => {
              // A null sender is ProofSwarm itself, not the Coordinator agent:
              // "Coordination paused" is the app speaking, and reading it as
              // something the coordinator said is the wrong story entirely.
              const sender = entry.userOrigin
                ? "You"
                : entry.senderAgentId === null
                  ? "ProofSwarm"
                  : agentLabel(dashboard.agents, entry.senderAgentId);
              const recipients = entry.recipientAgentIds
                .map((id) => agentLabel(dashboard.agents, id))
                .join(", ");
              return (
                <article key={entry.id} data-priority={entry.priority}>
                  <header><strong>{sender} → {recipients}</strong><span>{entry.messageType.replace(/_/g, " ")} · {entry.deliveryState}</span></header>
                  <h3>{entry.subject}</h3><p>{entry.content}</p>
                  <details><summary>Structured record</summary><pre>{JSON.stringify(entry, null, 2)}</pre></details>
                  {entry.priority === "high" && entry.acknowledgedAt === null ? <button type="button" className="swarm-secondary" onClick={() => void replace(() => acknowledgeSwarmMessage(configuration.id, entry.id))}>Acknowledge</button> : null}
                </article>
              );
            })}
          </div>
          <form className="swarm-message-compose" onSubmit={(event) => {
            event.preventDefault();
            // A finished agent has no pane left to type into, so "All agents"
            // means every agent that can still receive.
            const ids = recipient === "all"
              ? dashboard.agents.filter(agentCanReceive).map((agent) => agent.id)
              : [recipient];
            if (message.trim()) void replace(() => sendSwarmMessage(configuration.id, ids, message.trim())).then(() => setMessage(""));
          }}>
            <select value={recipient} onChange={(event) => setRecipient(event.currentTarget.value)} aria-label="Message recipient">
              <option value="all">All agents</option>
              {dashboard.agents.map((agent) => <option key={agent.id} value={agent.id}>{agentLabel(dashboard.agents, agent.id)}</option>)}
            </select>
            <textarea value={message} onChange={(event) => setMessage(event.currentTarget.value)} placeholder="Direct the swarm…" />
            <button type="submit" disabled={busy || !message.trim()}>Send</button>
          </form>
        </div>
      ) : null}

      {tab === "verification" ? (
        <div className="swarm-verification-grid">
          {dashboard.tasks.map((task) => {
            const criteria = dashboard.verificationCriteria.filter((criterion) => criterion.taskId === task.id && criterion.required);
            return (
              <article key={task.id} className="swarm-verification-task">
                <header><div><strong>{task.title}</strong><span>{task.status.replace(/_/g, " ")}</span></div><small>prompt v{task.promptVersion}</small></header>
                {criteria.length === 0 ? <p>Waiting for a completion claim. Agent output alone cannot complete this task.</p> : criteria.map((criterion) => (
                  <div className="swarm-criterion" key={criterion.id} data-status={criterion.status}>
                    <strong>{criterion.criterionType}</strong><span>{criterion.status.replace(/_/g, " ")}</span>
                    <p>{criterion.description}</p><small>{criterion.summary}</small>
                    {["requires_user_confirmation", "unavailable"].includes(criterion.status) ? (
                      <div><button type="button" onClick={() => void replace(() => confirmSwarmCriterion(configuration.id, criterion.id, true, null))}>Confirm</button><button type="button" onClick={() => void replace(() => confirmSwarmCriterion(configuration.id, criterion.id, false, null))}>Reject</button></div>
                    ) : null}
                  </div>
                ))}
                {criteria.some((criterion) => ["failed", "blocked", "unavailable"].includes(criterion.status)) ? (
                  <button type="button" className="swarm-secondary" onClick={() => void replace(() => retrySwarmTask(configuration.id, task.id))}>Request bounded correction</button>
                ) : null}
                {!['verified', 'cancelled'].includes(task.status) ? <button type="button" className="swarm-link-danger" onClick={() => void replace(() => cancelSwarmTask(configuration.id, task.id))}>Cancel task</button> : null}
              </article>
            );
          })}
        </div>
      ) : null}

      {tab === "integration" ? (
        <div className="swarm-integration">
          <span className="swarm-section-head__step">Gated integration</span>
          <h2>Verified branches only</h2>
          <p>The target branch changes only after you inspect and explicitly approve the integrated result.</p>
          {dashboard.merge === null ? (
            <button type="button" className="mcv__primary" disabled={dashboard.run.status !== "verified" || busy} onClick={() => void replace(() => prepareSwarmIntegration(configuration.id))}>Prepare integration</button>
          ) : (
            <div className="swarm-merge-card" data-status={dashboard.merge.status}>
              <strong>{dashboard.merge.status.replace(/_/g, " ")}</strong>
              <code>{dashboard.merge.integrationBranch}</code>
              <p>{dashboard.merge.conflictSummary ?? `${dashboard.merge.mergedTaskIds.length}/${dashboard.merge.orderedTaskIds.length} tasks integrated.`}</p>
              {dashboard.merge.verificationSummary.length > 0 ? (
                <ul>{dashboard.merge.verificationSummary.map((summary) => <li key={summary}>{summary}</li>)}</ul>
              ) : null}
              {dashboard.merge.integratedDiff ? (
                <details className="swarm-integrated-diff"><summary>Inspect integrated diff</summary><pre>{dashboard.merge.integratedDiff}</pre></details>
              ) : null}
              {['blocked_on_conflict', 'blocked_on_post_merge_failure'].includes(dashboard.merge.status) ? <button type="button" className="swarm-secondary" onClick={() => void replace(() => continueSwarmIntegration(configuration.id))}>Continue after committed resolution</button> : null}
              {dashboard.merge.status === "blocked_on_approval" ? <button type="button" className="mcv__primary" onClick={() => void replace(() => approveSwarmMerge(configuration.id))}>Approve final merge</button> : null}
              {dashboard.merge.status === "merged" ? <button type="button" className="swarm-secondary" onClick={() => void replace(() => rollbackSwarmMerge(configuration.id))}>Create rollback commit</button> : null}
              {!['merged', 'rolled_back', 'abandoned'].includes(dashboard.merge.status) ? <button type="button" className="swarm-link-danger" onClick={() => void replace(() => abandonSwarmIntegration(configuration.id))}>Abandon integration</button> : null}
            </div>
          )}
          {dashboard.merge !== null && ['merged', 'rolled_back', 'abandoned'].includes(dashboard.merge.status) ? (
            <button type="button" className="mcv__primary" disabled={busy} onClick={() => void replace(() => exportSwarmProof(configuration.id))}>Export proof package</button>
          ) : null}
          {dashboard.proofPackage !== null ? <div className="swarm-proof-link"><strong>Proof package ready</strong><code>{dashboard.proofPackage.folder}</code><p>{dashboard.proofPackage.redactionLog.join(" ") || "Final redaction pass found no secret-shaped text."}</p></div> : null}
        </div>
      ) : null}
    </section>
  );
}
