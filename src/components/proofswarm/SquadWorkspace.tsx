import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { EmbeddedTerminal } from "../workspace/EmbeddedTerminal";
import { ChatIcon, GraphIcon, MaximizeIcon, StopIcon, TerminalIcon } from "../Icons";
import { AgentAvatar } from "../AgentAvatar";
import { ChatFeed } from "./ChatFeed";
import { SquadWorkspaceComposer } from "./SquadWorkspaceComposer";
import {
  acknowledgeSwarmMessage,
  advanceSwarm,
  errorMessage,
  getSwarmDashboard,
  getSwarmMessageContent,
  getSwarmMessageHistory,
  restartSquadAgent,
  resumeSwarmAgent,
  sendSwarmMessage,
} from "../../lib/api";
import {
  currentPaneSession,
  isSessionLive,
} from "../../workspace/session";
import {
  attentionKind,
  shouldAdvanceSwarm,
  type AgentAttentionKind,
} from "../../workspace/swarm";
import { usePageVisibility } from "../../workspace/usePageVisibility";
import { useTerminalCommandStatuses } from "../../workspace/useTerminalActivity";
import { QUIET_MS } from "../../workspace/notifications";
import {
  projectFolderName,
  swarmWorldActivityStatus,
  swarmWorldHasRecentOutput,
} from "../../workspace/swarmWorld";
import {
  ALL_AGENTS,
  EVERY_AGENT,
  FEED_WINDOW,
  agentGlyph,
  agentHandle,
  chatFeed,
  feedWindow,
  filterFeed,
  mergeMessagePages,
  readableStatus,
  resolveTarget,
  swarmConnection,
  traceChatHop,
} from "../../workspace/squadChat";
import type { ChatFilterOption } from "./ChatFeed";
import type { RuntimeSessionsApi } from "../../workspace/useRuntimeSessions";
import type {
  ProjectRecord,
  SwarmAgentRecord,
  AgentMessage,
  SwarmDashboard,
  WorkspaceConfiguration,
} from "../../types";

const SwarmWorld = lazy(() =>
  import("./SwarmWorld").then((module) => ({ default: module.SwarmWorld })),
);

/** The 3D world, the durable conversation, and the live terminal panes. */
type Tab = "world" | "chat" | "terminals";

/** The dashboard is re-read on this cadence, which is also what dispatches. */
const POLL_MS = 2_000;
/** Keep the operational loop alive without repainting a hidden window often. */
const HIDDEN_POLL_MS = 5_000;

/**
 * How many older messages the client keeps once history has been opened.
 *
 * Enough to read back through a long exchange, bounded so the merge and filter
 * that run on every poll stay proportional to what is on screen rather than to
 * the whole conversation.
 */
const RETAINED_HISTORY = 1_000;

/**
 * Squad header sigil — header-only, intentionally not the shared SwarmIcon.
 *
 * The shared mark is an org-chart (coordinator box over two branch boxes)
 * reused across Home, ProofCheck, the graph and the wizard, so it stays
 * untouched. This header gets its own orbit mark instead: a coordinator hub
 * with two agents on a tilted orbit ring — a swarm circling its lead — drawn
 * with filled nodes so it reads at 20px on a saturated tile. Nothing else
 * imports this.
 */
function SquadSigil({ size = 20 }: { size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <ellipse cx="12" cy="12" rx="8.6" ry="3.7" transform="rotate(-24 12 12)" opacity={0.85} />
      <circle cx="12" cy="12" r="2.6" fill="currentColor" stroke="none" />
      <circle cx="19.9" cy="8.5" r="1.7" fill="currentColor" stroke="none" />
      <circle cx="4.1" cy="15.5" r="1.1" fill="currentColor" stroke="none" />
    </svg>
  );
}

type SquadWorkspaceProps = {
  project: ProjectRecord;
  configuration: WorkspaceConfiguration;
  runtime: RuntimeSessionsApi;
  /** Opens a project-relative path in the built-in editor. */
  onOpenFile: (path: string) => void;
  /** Leaves ProofSwarm for whatever was on screen before it. */
  onExit: () => void;
  onDashboard?: (dashboard: SwarmDashboard) => void;
  /** Terminal requested by a global notification, consumed after focus lands. */
  focusTerminalId?: string | null;
  onFocusConsumed?: () => void;
  /** Emits only new actionable status transitions after the initial snapshot. */
  onAgentAttention?: (agent: SwarmAgentRecord, kind: AgentAttentionKind) => void;
  /**
   * Reports whether this view is running its own advance loop, so the shell's
   * heartbeat can leave this swarm alone — and pick it up again the moment
   * this view stops, rather than the moment the route changes.
   */
  onAdvancingChange?: (workspaceId: string | null) => void;
};

/**
 * One pane, named by the handle its agent answers to.
 *
 * The handle is the identity used in the preamble, in the chat feed and in the
 * target selector, so the pane carries the same one: a person reading
 * "coordinator-1 → scout-1" has to be able to find scout-1 without translating.
 */
function TerminalCard({
  agent,
  agents,
  project,
  runtime,
  dashboard,
  focused,
  focusRequestVersion,
  expanded,
  onToggleExpand,
  onRestart,
  onFocused,
}: {
  agent: SwarmAgentRecord;
  agents: SwarmAgentRecord[];
  project: ProjectRecord;
  runtime: RuntimeSessionsApi;
  dashboard: SwarmDashboard;
  /** Arrived here by clicking this agent in the graph. */
  focused: boolean;
  /** Changes for every request, including repeated requests for this pane. */
  focusRequestVersion: number;
  expanded: boolean;
  onToggleExpand: () => void;
  onRestart: () => void;
  onFocused?: () => void;
}) {
  const handle = agentHandle(agents, agent.id);
  const [hasFocus, setHasFocus] = useState(false);
  const box = useRef<HTMLElement>(null);
  const onFocusedRef = useRef(onFocused);
  const tracked = runtime.byTerminal[agent.terminalConfigurationId] ?? null;
  // A successful restart returns the new dashboard before the global runtime
  // hook adopts its status event. Prefer that exact new id over a stale ended
  // record still keyed to the same pane.
  const session = currentPaneSession(
    agent.runtimeSessionId,
    tracked,
    dashboard.sessions,
  );
  const live = session !== null && isSessionLive(session.status);
  const restartable = ["exited", "failed", "stopped", "wedged"].includes(agent.status);

  useEffect(() => {
    onFocusedRef.current = onFocused;
  }, [onFocused]);

  // Sixteen panes do not fit on one screen, so arriving from the graph has to
  // bring the pane you clicked with you.
  //
  // Focusing the wrapper is not enough: `role="application"` is xterm's host
  // element, and typing only reaches the process once xterm's own hidden
  // textarea has focus. The nonce below is what asks it for that, so the
  // request survives arriving at a pane that is already selected.
  useEffect(() => {
    if (!focused) return;
    box.current?.scrollIntoView({ block: "nearest" });
    if (session === null) box.current?.focus();
    onFocusedRef.current?.();
  }, [focused, focusRequestVersion, session?.id, session === null]);

  return (
    <article
      className="squad-pane"
      data-status={agent.status}
      data-focused={hasFocus}
      data-expanded={expanded}
      ref={box}
      tabIndex={-1}
      onFocus={() => setHasFocus(true)}
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget)) setHasFocus(false);
      }}
    >
      <header className="squad-pane__head">
        <span className="squad-pane__icon" aria-hidden="true">
          <AgentAvatar identity={handle} size={24} />
        </span>
        <div className="squad-pane__title-wrap">
          <strong className="squad-pane__name">{handle}</strong>
        </div>
        <button
          type="button"
          className="squad-pane__expand-btn"
          aria-label={expanded ? `Restore ${handle} terminal` : `Expand ${handle} terminal`}
          aria-pressed={expanded}
          title={expanded ? "Restore terminal grid" : "Expand terminal"}
          onClick={onToggleExpand}
        >
          <MaximizeIcon size={15} open={expanded} />
        </button>
      </header>
      <div className="squad-pane__body">
        {session !== null ? (
          <EmbeddedTerminal
            sessionId={session.id}
            subscribeOutput={runtime.subscribeOutput}
            onInput={runtime.sendInput}
            onResize={runtime.resize}
            retain
            label={`${handle} terminal for ${project.name}`}
            focusRequest={focused ? focusRequestVersion : 0}
          />
        ) : (
          <div className="squad-pane__gone">
            <p>No terminal output is available. The board this agent wrote is still on disk.</p>
          </div>
        )}
      </div>
      {live || restartable ? (
        <footer className="squad-pane__foot">
          {live ? (
            <button
              type="button"
              className="squad-pane__stop-btn"
              onClick={() => void runtime.stopSession(session.id)}
            >
              <StopIcon size={12} />
              Stop {handle}
            </button>
          ) : null}
          {restartable ? (
            <button
              type="button"
              className="squad-pane__restart-btn"
              onClick={onRestart}
            >
              Restart {handle}
            </button>
          ) : null}
        </footer>
      ) : null}
    </article>
  );
}

/**
 * The squad at work: the graph, the conversation, the panes, one composer.
 *
 * Which of the three is on screen is the only thing the tabs change. Every
 * other piece of state — the draft, the target, how far back the feed has been
 * opened, which agent the chat is narrowed to — lives here, so switching views
 * costs nothing and switching back finds it as it was left. The composer is
 * outside the tabs for the same reason: watching a builder's terminal and
 * telling the coordinator what to do next are the same activity.
 */
export function SquadWorkspace({
  project,
  configuration,
  runtime,
  onOpenFile,
  onExit,
  onDashboard,
  focusTerminalId = null,
  onFocusConsumed,
  onAgentAttention,
  onAdvancingChange,
}: SquadWorkspaceProps) {
  const pageVisible = usePageVisibility();
  const [dashboard, setDashboard] = useState<SwarmDashboard | null>(null);
  const [tab, setTab] = useState<Tab>("world");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  /** Reset after every send: urgency is per message, never a mode. */
  const [urgent, setUrgent] = useState(false);
  /** Delivery follows the active Group or DM conversation in the sidebar. */
  const [target, setTarget] = useState(ALL_AGENTS);
  const [limit, setLimit] = useState(FEED_WINDOW);
  const [olderMessages, setOlderMessages] = useState<AgentMessage[]>([]);
  const [historyLoading, setHistoryLoading] = useState(false);
  const [fullBodies, setFullBodies] = useState<Record<string, string>>({});
  const [loadingBodies, setLoadingBodies] = useState<string[]>([]);
  const [chatFilter, setChatFilter] = useState(EVERY_AGENT);
  const [terminalFocusRequest, setTerminalFocusRequest] = useState<{
    agentId: string;
    version: number;
  } | null>(null);
  const [expandedTerminalId, setExpandedTerminalId] = useState<string | null>(null);
  const [chatFocusRequest, setChatFocusRequest] = useState(0);
  const [loadAttempt, setLoadAttempt] = useState(0);
  /** Consecutive failed advances, so a reconnecting feed can say so. */
  const [reconnecting, setReconnecting] = useState(0);
  /**
   * Whether an advance pass has reconciled the stored agents against the
   * processes that actually exist.
   *
   * The first dashboard read is the file, and the file says whatever was true
   * when the app closed. After a restart it claims five working agents over
   * five panes the OS destroyed, and the composer would happily queue messages
   * to them. Nothing is treated as reachable until one advance has said so.
   */
  const [reconciled, setReconciled] = useState(false);
  /** Whether an advance pass is still in flight. See the poll effect below. */
  const advancing = useRef(false);
  const onAdvancingChangeRef = useRef(onAdvancingChange);
  onAdvancingChangeRef.current = onAdvancingChange;
  const chatPanel = useRef<HTMLDivElement>(null);
  /** So an arrow key moves focus with the selection, not just the selection. */
  const tabButtons = useRef<Partial<Record<Tab, HTMLButtonElement | null>>>({});
  const [navThumb, setNavThumb] = useState<{ left: number; width: number } | null>(null);
  const activeProjectName = useMemo(
    () => projectFolderName(dashboard?.run?.cwd || project.canonicalPath, project.name),
    [dashboard?.run?.cwd, project.canonicalPath, project.name],
  );

  useLayoutEffect(() => {
    const button = tabButtons.current[tab];
    if (!button) return;
    setNavThumb({
      left: button.offsetLeft,
      width: button.offsetWidth,
    });
  }, [tab, dashboard?.messages.length, dashboard?.agents.length]);

  useEffect(() => {
    const measure = () => {
      const button = tabButtons.current[tab];
      if (button) {
        setNavThumb({
          left: button.offsetLeft,
          width: button.offsetWidth,
        });
      }
    };
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  }, [tab]);
  const handledChatFocusRequest = useRef(0);
  const pollFailures = useRef(0);
  const previousAgentKinds = useRef<{
    configurationId: string;
    kinds: Map<string, AgentAttentionKind | null>;
  } | null>(null);

  const openTerminal = useCallback((agentId: string) => {
    setTerminalFocusRequest((current) => ({
      agentId,
      version: (current?.version ?? 0) + 1,
    }));
    setTab("terminals");
  }, []);

  const showTerminalFromWorld = useCallback((agentId: string) => {
    setTerminalFocusRequest((current) => ({
      agentId,
      version: (current?.version ?? 0) + 1,
    }));
    // World's Show Terminal is intentionally stronger than the ordinary
    // terminal-navigation affordance: after the camera pushes into that
    // station's monitor, the exact matching pane owns the whole terminal stage.
    setExpandedTerminalId(agentId);
    setTab("terminals");
  }, []);

  const openChat = useCallback((handle: string) => {
    setChatFilter(handle);
    const agent = dashboard?.agents.find(
      (entry) => agentHandle(dashboard.agents, entry.id) === handle,
    );
    setTarget(agent?.id ?? ALL_AGENTS);
    setChatFocusRequest((current) => current + 1);
    setTab("chat");
  }, [dashboard]);

  useEffect(() => {
    if (dashboard !== null) onDashboard?.(dashboard);
  }, [dashboard, onDashboard]);

  /**
   * Keeps the conversation contiguous while the live window rolls.
   *
   * The dashboard carries the newest 150 messages and nothing else, and
   * "Show earlier" pages *backwards from the oldest message on screen*. So once
   * history has been opened, every message that rolls out of the live window
   * falls between what the operator is reading and what is live — and no
   * backwards page can ever reach it again. That is a hole in the middle of the
   * conversation with no way to notice it. Holding what rolled off closes it.
   *
   * Only once history is open: until then the window and the paging are
   * contiguous by construction and nothing needs retaining.
   */
  const historyOpen = useRef(false);
  historyOpen.current = olderMessages.length > 0;
  const previousLive = useRef<AgentMessage[]>([]);
  useEffect(() => {
    const live = dashboard?.messages ?? [];
    const previous = previousLive.current;
    previousLive.current = live;
    if (!historyOpen.current || previous.length === 0) return;
    const stillLive = new Set(live.map((message) => message.id));
    const rolledOff = previous.filter((message) => !stillLive.has(message.id));
    if (rolledOff.length === 0) return;
    // Bounded like the live window: an open history that grows without limit
    // is re-merged and re-filtered on every poll.
    setOlderMessages((current) =>
      mergeMessagePages(current, rolledOff).slice(-RETAINED_HISTORY),
    );
  }, [dashboard]);

  /**
   * Runs one command and takes the dashboard it returns as the new truth.
   *
   * Reports whether it worked, because a send that failed must leave the draft
   * where the operator typed it — clearing the composer on a rejected message
   * loses text nobody can get back.
   */
  const replace = async (action: () => Promise<SwarmDashboard>): Promise<boolean> => {
    setBusy(true);
    setError(null);
    try {
      setDashboard(await action());
      return true;
    } catch (cause: unknown) {
      setError(errorMessage(cause));
      return false;
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    let active = true;
    setDashboard(null);
    setOlderMessages([]);
    setFullBodies({});
    setLoadingBodies([]);
    setLimit(FEED_WINDOW);
    setChatFilter(EVERY_AGENT);
    setTarget(ALL_AGENTS);
    setExpandedTerminalId(null);
    setError(null);
    setReconnecting(0);
    setReconciled(false);
    pollFailures.current = 0;
    previousAgentKinds.current = null;
    previousLive.current = [];
    void getSwarmDashboard(configuration.id)
      .then((value) => {
        if (!active) return;
        setDashboard(value);
        // A run that will never advance again has nothing left to reconcile
        // against: its records are already the final word.
        if (!shouldAdvanceSwarm(value)) setReconciled(true);
      })
      .catch((cause: unknown) => {
        if (active) setError(errorMessage(cause));
      });
    return () => { active = false; };
  }, [configuration.id, loadAttempt]);

  // Advancing is what dispatches preambles and delivers queued messages, so
  // this poll is the swarm's heartbeat rather than a refresh.
  //
  // One pass is not bounded by the interval: typing a briefing into five panes
  // spends seconds inside the paste settle delays alone, which is several times
  // POLL_MS. Left unguarded the ticks overlap, and because a pass reads the
  // stored workspace, mutates its own copy and writes it back, an overlapping
  // pair delivers the same message into a live pane twice and then loses one of
  // the two records of having done it. So a tick that arrives while a pass is
  // still running is dropped rather than queued — the next scheduled pass is
  // enough, because there is nothing a skipped tick would have done that it
  // will not do.
  useEffect(() => {
    if (dashboard === null || !shouldAdvanceSwarm(dashboard)) return;
    let cancelled = false;
    let timer = 0;
    const pollDelay = pageVisible ? POLL_MS : HIDDEN_POLL_MS;
    function schedule(delay: number) {
      timer = window.setTimeout(tick, delay);
    }
    function tick() {
      if (cancelled) return;
      if (advancing.current) {
        schedule(pollDelay);
        return;
      }
      advancing.current = true;
      void advanceSwarm(configuration.id)
        .then((next) => {
          if (cancelled) return;
          if (next === null) {
            // The native pass already confirmed there is nothing new to
            // display. Keep the existing dashboard object and skip every
            // derived feed/graph calculation that a state replacement caused.
            setReconciled(true);
            schedule(pollDelay);
            return;
          }
          pollFailures.current = 0;
          setError(null);
          setReconnecting(0);
          setDashboard(next);
          setReconciled(true);
          traceChatHop("dashboard-received", {
            messages: next.messages.length,
            total: next.messageCount,
            agents: next.agents.length,
          });
          schedule(pollDelay);
        })
        .catch((cause: unknown) => {
          if (cancelled) return;
          const failures = pollFailures.current + 1;
          pollFailures.current = failures;
          setError(errorMessage(cause));
          setReconnecting(failures);
          traceChatHop("dashboard-failed", { failures, reason: errorMessage(cause) });
          // Backs off, never stops. Giving up after four failures is what left
          // a squad that hit one bad minute silently frozen for the rest of the
          // run behind a button nobody knew to press — and the agents kept
          // working and kept writing messages into it the whole time. Every
          // poll returns the run's whole live tail and the merge is by id, so
          // whatever was said during the outage arrives with the poll that
          // reconnects; nothing has to be replayed.
          schedule(Math.min(pollDelay * 2 ** Math.min(failures, 5), 30_000));
        })
        .finally(() => {
          advancing.current = false;
        });
    }
    // The first pass runs immediately. Waiting a full interval for it is what
    // left a reopened swarm rendering its stored agents as connected for a
    // second and a half, with a composer that would accept messages for panes
    // the operating system had already destroyed.
    schedule(reconciled ? pollDelay : 0);
    // This loop is now the owner, so the shell's heartbeat stands down. It is
    // claimed here rather than on the route so there is never a window — a
    // restore, a retry card — in which neither is advancing.
    onAdvancingChangeRef.current?.(configuration.id);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      onAdvancingChangeRef.current?.(null);
    };
    // `reconciled` is read for the first delay only; re-running on it would
    // restart the interval mid-flight.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [configuration.id, dashboard?.run?.id, dashboard?.run?.status, pageVisible]);

  const agents = useMemo(() => dashboard?.agents ?? [], [dashboard]);
  const worldSessionIds = useMemo(() => {
    if (tab !== "world" || !pageVisible || !reconciled || dashboard === null) return [];
    return agents.flatMap((agent) => {
      const tracked = runtime.byTerminal[agent.terminalConfigurationId] ?? null;
      const session = currentPaneSession(
        agent.runtimeSessionId,
        tracked,
        dashboard.sessions,
      );
      return session === null ? [] : [session.id];
    });
  }, [agents, dashboard, reconciled, runtime.byTerminal, tab, pageVisible]);
  const worldActivity = useTerminalCommandStatuses(worldSessionIds);
  const [worldActivityEpoch, setWorldActivityEpoch] = useState(0);
  useEffect(() => {
    if (tab !== "world" || !pageVisible || !reconciled || dashboard === null) return;
    const now = Date.now();
    let nextExpiryMs = Number.POSITIVE_INFINITY;
    for (const agent of agents) {
      if (agent.promptDispatchedAt === null || agent.lastActivityAt < agent.promptDispatchedAt) continue;
      const remaining = agent.lastActivityAt + QUIET_MS - now;
      if (remaining > 0) nextExpiryMs = Math.min(nextExpiryMs, remaining);
    }
    if (!Number.isFinite(nextExpiryMs)) return;
    // Re-evaluate exactly when the freshest PTY burst becomes quiet. This avoids
    // a stale WORKING badge without introducing a permanent one-second UI tick.
    const timer = window.setTimeout(
      () => setWorldActivityEpoch((current) => current + 1),
      Math.max(20, nextExpiryMs + 20),
    );
    return () => window.clearTimeout(timer);
  }, [agents, dashboard, pageVisible, reconciled, tab, worldActivityEpoch]);
  const worldAgents = useMemo(() => {
    if (!reconciled || dashboard === null) return agents;
    const now = Date.now();
    return agents.map((agent) => {
      const tracked = runtime.byTerminal[agent.terminalConfigurationId] ?? null;
      const session = currentPaneSession(
        agent.runtimeSessionId,
        tracked,
        dashboard.sessions,
      );
      const status = swarmWorldActivityStatus(
        agent.status,
        session?.status ?? null,
        agent.runtimeSessionId !== null,
        session === null ? null : worldActivity[session.id] ?? null,
        swarmWorldHasRecentOutput(agent.promptDispatchedAt, agent.lastActivityAt, now),
      );
      return status === agent.status ? agent : { ...agent, status };
    });
  }, [agents, dashboard, reconciled, runtime.byTerminal, worldActivity, worldActivityEpoch]);
  const selectChat = useCallback((handle: string) => {
    setChatFilter(handle);
    const agent = agents.find((entry) => agentHandle(agents, entry.id) === handle);
    setTarget(agent?.id ?? ALL_AGENTS);
  }, [agents]);
  const pagedMessages = useMemo(
    () => mergeMessagePages(olderMessages, dashboard?.messages ?? []),
    [olderMessages, dashboard],
  );
  const messages = useMemo(
    () => pagedMessages.map((message) => fullBodies[message.id] === undefined
      ? message
      : { ...message, content: fullBodies[message.id], contentTruncated: false }),
    [pagedMessages, fullBodies],
  );
  const feed = useMemo(() => chatFeed(messages, agents), [messages, agents]);
  const shown = useMemo(() => filterFeed(feed, chatFilter), [feed, chatFilter]);
  const visible = useMemo(() => feedWindow(shown, limit), [shown, limit]);
  const unloadedMessages = Math.max(0, (dashboard?.messageCount ?? messages.length) - messages.length);
  const connection = useMemo(
    () => swarmConnection(agents, reconciled),
    [agents, reconciled],
  );
  // No pane is reachable until an advance pass has confirmed it still exists,
  // so the composer reports a reach of zero rather than accepting a message
  // for a process the operating system destroyed while the app was closed.
  const recipients = useMemo(
    () => (reconciled ? resolveTarget(agents, target) : []),
    [agents, target, reconciled],
  );
  const filters = useMemo<ChatFilterOption[]>(
    () =>
      // The same mark the feed draws, so a builder's chip and a builder's
      // messages can never end up marked as different roles.
      agents.map((agent) => ({
        handle: agentHandle(agents, agent.id),
        glyph: agentGlyph(agent),
        status: agent.status,
      })),
    [agents],
  );

  useEffect(() => {
    if (dashboard === null) return;
    const current = new Map<string, AgentAttentionKind | null>();
    for (const agent of dashboard.agents) current.set(agent.id, attentionKind(agent));
    const previous = previousAgentKinds.current;
    previousAgentKinds.current = { configurationId: configuration.id, kinds: current };
    if (previous === null || previous.configurationId !== configuration.id) return;
    for (const agent of dashboard.agents) {
      const kind = current.get(agent.id) ?? null;
      if (kind !== null && previous.kinds.get(agent.id) !== kind) {
        onAgentAttention?.(agent, kind);
      }
    }
  }, [configuration.id, dashboard, onAgentAttention]);

  useEffect(() => {
    if (focusTerminalId === null || dashboard === null) return;
    const agent = dashboard.agents.find(
      (entry) => entry.terminalConfigurationId === focusTerminalId,
    );
    if (agent === undefined) {
      onFocusConsumed?.();
      return;
    }
    openTerminal(agent.id);
  }, [dashboard, focusTerminalId, onFocusConsumed, openTerminal]);

  useEffect(() => {
    if (
      tab !== "chat"
      || chatFocusRequest === 0
      || handledChatFocusRequest.current === chatFocusRequest
    ) {
      return;
    }
    handledChatFocusRequest.current = chatFocusRequest;
    const activeFilter = chatPanel.current?.querySelector<HTMLElement>(
      ".squad-chat__conversation[data-active='true']",
    );
    (activeFilter ?? chatPanel.current)?.focus();
  }, [chatFocusRequest, tab]);

  if (dashboard === null) {
    if (error !== null) {
      return (
        <div className="squad-loading" role="alert">
          <p>{error}</p>
          <button type="button" onClick={() => setLoadAttempt((current) => current + 1)}>
            Retry loading squad
          </button>
        </div>
      );
    }
    return (
      <div className="squad-loading" role="status">
        <span className="squad-loading__pulse" aria-hidden="true" />
        Loading squad state…
      </div>
    );
  }
  if (dashboard.run === null) {
    return (
      <div className="squad-loading" role="status">
        No squad is running in this workspace yet.
      </div>
    );
  }

  const send = () => {
    const content = draft.trim();
    if (content.length === 0 || recipients.length === 0) return;
    void replace(() => sendSwarmMessage(configuration.id, recipients, content, urgent))
      .then((sent) => {
        if (!sent) return;
        setDraft("");
        setUrgent(false);
      });
  };

  const sendWorldMessage = (agentId: string, content: string): Promise<boolean> => {
    const trimmed = content.trim();
    if (trimmed.length === 0 || !reconciled) return Promise.resolve(false);
    const recipient = resolveTarget(agents, agentId);
    if (recipient.length !== 1) return Promise.resolve(false);
    return replace(() => sendSwarmMessage(configuration.id, recipient, trimmed, false));
  };

  const showEarlier = () => {
    if (visible.hidden > 0) {
      setLimit((current) => current + FEED_WINDOW);
      return;
    }
    const oldest = messages[0];
    if (oldest === undefined || unloadedMessages === 0 || historyLoading) return;
    setHistoryLoading(true);
    void getSwarmMessageHistory(configuration.id, oldest.id)
      .then((page) => {
        setOlderMessages((current) => mergeMessagePages(page, current));
        setLimit((current) => current + FEED_WINDOW);
      })
      .catch((cause: unknown) => setError(errorMessage(cause)))
      .finally(() => setHistoryLoading(false));
  };

  const loadFullMessage = (messageId: string) => {
    if (loadingBodies.includes(messageId)) return;
    setLoadingBodies((current) => [...current, messageId]);
    void getSwarmMessageContent(configuration.id, messageId)
      .then((content) => setFullBodies((current) => ({ ...current, [messageId]: content })))
      .catch((cause: unknown) => setError(errorMessage(cause)))
      .finally(() => setLoadingBodies((current) => current.filter((id) => id !== messageId)));
  };

  const TABS: ReadonlyArray<{
    id: Tab;
    label: string;
    icon: ReactNode;
    count: number | null;
  }> = [
    { id: "world", label: "World", icon: <GraphIcon size={13} />, count: null },
    { id: "chat", label: "Chat", icon: <ChatIcon size={13} />, count: feed.length },
    {
      id: "terminals",
      label: "Terminals",
      icon: <TerminalIcon size={13} />,
      count: agents.length,
    },
  ];

  return (
    <section className="squad" aria-label={`Squad workspace for ${project.name}`}>
      <header className="squad__bar">
        <div className="squad__identity-wrap">
          <button
            type="button"
            className="squad__identity"
            onClick={onExit}
            title="Leave ProofSwarm"
          >
            <span className="squad__brand-glyph" data-state={connection.state} aria-hidden="true">
              <SquadSigil size={20} />
              <span className="squad__brand-live" />
            </span>
            <div className="squad__title-meta">
              <div className="squad__title-row">
                <strong className="squad__name">{configuration.name}</strong>
              </div>
            </div>
          </button>
        </div>

        {/* Segmented Pill Navigation */}
        <nav
          className="squad__nav-pill"
          data-active-tab={tab}
          role="tablist"
          aria-label="Squad views"
          onKeyDown={(event) => {
            const index = TABS.findIndex((entry) => entry.id === tab);
            const next =
              event.key === "ArrowRight" ? (index + 1) % TABS.length
              : event.key === "ArrowLeft" ? (index - 1 + TABS.length) % TABS.length
              : event.key === "Home" ? 0
              : event.key === "End" ? TABS.length - 1
              : null;
            if (next === null) return;
            event.preventDefault();
            setTab(TABS[next].id);
            tabButtons.current[TABS[next].id]?.focus();
          }}
        >
          {navThumb !== null ? (
            <span
              className="squad__nav-thumb"
              aria-hidden="true"
              style={{
                transform: `translateX(${navThumb.left}px)`,
                width: `${navThumb.width}px`,
              }}
            />
          ) : null}
          {TABS.map((entry) => (
            <button
              key={entry.id}
              type="button"
              role="tab"
              id={`squad-tab-${entry.id}`}
              aria-controls={`squad-panel-${entry.id}`}
              aria-selected={tab === entry.id}
              tabIndex={tab === entry.id ? 0 : -1}
              ref={(node) => {
                tabButtons.current[entry.id] = node;
              }}
              data-active={tab === entry.id}
              onClick={() => setTab(entry.id)}
            >
              {entry.icon}
              <span>{entry.label}</span>
              {entry.count !== null && entry.count > 0 ? (
                <span className="squad__nav-count">{entry.count}</span>
              ) : null}
            </button>
          ))}
        </nav>

        <div className="squad__right">
          <span className="squad__run-pill" data-status={dashboard.run.status}>
            <span className="squad__run-dot" aria-hidden="true" />
            <span>{readableStatus(dashboard.run.status)}</span>
          </span>
          <button type="button" className="squad__exit-btn" onClick={onExit}>
            Exit
          </button>
        </div>
      </header>

      {/* A login, trust or permission prompt is a pane sitting still until a
          person walks over to it. It gets the warn tokens — "needs you" — and
          it names the agents, because "an agent needs attention" over five
          terminals is a search. */}
      {connection.blocked.length > 0 ? (
        <div className="squad__attention" role="alert">
          <strong>
            {connection.blocked.length === 1 ? "One agent needs you" : `${connection.blocked.length} agents need you`}
          </strong>
          <ul>
            {connection.blocked.map((agent) => (
              <li key={agent.id}>
                <code>{agentHandle(agents, agent.id)}</code>
                <span>{readableStatus(agent.status)}</span>
                <button type="button" onClick={() => openTerminal(agent.id)}>
                  Open terminal
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void replace(() => resumeSwarmAgent(configuration.id, agent.id))}
                >
                  I handled it
                </button>
              </li>
            ))}
          </ul>
        </div>
      ) : null}

      {error !== null ? (
        <div className="mcv__error squad__error" role="alert">
          <p>{error}</p>
          {/* The loop is still running. Saying so is the difference between a
              feed that is behind and a feed that has stopped — and only one of
              those is worth abandoning the run over. */}
          {reconnecting > 0 ? (
            <p className="squad__error-retrying">
              Reconnecting — attempt {reconnecting}. Anything said meanwhile arrives when it does.
            </p>
          ) : null}
        </div>
      ) : null}

      <div className="squad__stage" data-tab={tab}>
        <div
          className="squad__view"
          role="tabpanel"
          id="squad-panel-world"
          aria-labelledby="squad-tab-world"
          hidden={tab !== "world"}
          // With no agents this panel is one paragraph, and a tabpanel with no
          // focusable descendant is unreachable by keyboard without this.
          tabIndex={agents.length === 0 ? 0 : -1}
        >
          <Suspense
            fallback={(
              <div className="squad-loading" role="status">
                <span className="squad-loading__pulse" aria-hidden="true" />
                Loading Swarm World…
              </div>
            )}
          >
            <SwarmWorld
              agents={worldAgents}
              messages={messages}
              projectName={activeProjectName}
              starting={!reconciled}
              active={tab === "world" && pageVisible}
              reconciled={reconciled}
              sending={busy}
              selectedAgentId={target === ALL_AGENTS ? null : target}
              onSelectChatTarget={selectChat}
              onClearChatTarget={() => selectChat(EVERY_AGENT)}
              onShowTerminal={showTerminalFromWorld}
              onOpenChat={openChat}
              onSendMessage={sendWorldMessage}
            />
          </Suspense>
        </div>
        <div
          className="squad__view"
          role="tabpanel"
          id="squad-panel-chat"
          aria-labelledby="squad-tab-chat"
          hidden={tab !== "chat"}
          ref={chatPanel}
          tabIndex={-1}
        >
          <ChatFeed
            entries={visible.entries}
            visible={tab === "chat"}
            // Only what this filter is hiding. Adding the backend's unfiltered
            // remainder offered to show hundreds of messages that the selected
            // agent had nothing to do with.
            // The backend's history is reachable under a filter too. Excluding
            // it here is what left a filtered feed with no way to page past the
            // loaded window at all — the button simply never appeared.
            hidden={visible.hidden + unloadedMessages}
            hiddenExact={chatFilter === EVERY_AGENT}
            onShowEarlier={showEarlier}
            filters={filters}
            filter={chatFilter}
            onFilter={selectChat}
            projectRoot={project.canonicalPath}
            boardsRoot={dashboard.run.boardsRoot}
            onOpenFile={onOpenFile}
            onLoadFullMessage={loadFullMessage}
            loadingFullMessageIds={loadingBodies}
            onAcknowledge={(id) => void replace(() => acknowledgeSwarmMessage(configuration.id, id))}
            // The same agents the workspace banner names, said again where the
            // operator is actually looking when they wonder why it is quiet.
            stalled={connection.blocked.map((agent) => ({
              id: agent.id,
              handle: agentHandle(agents, agent.id),
              status: agent.status,
            }))}
            onOpenTerminal={openTerminal}
          />
        </div>
        <div
          className="squad__view"
          role="tabpanel"
          id="squad-panel-terminals"
          aria-labelledby="squad-tab-terminals"
          hidden={tab !== "terminals"}
          tabIndex={agents.length === 0 ? 0 : -1}
        >
          <div
            className="squad__panes"
            data-expanded={agents.some((agent) => agent.id === expandedTerminalId)}
          >
            {agents.map((agent) => (
              <TerminalCard
                key={agent.id}
                agent={agent}
                agents={agents}
                project={project}
                runtime={runtime}
                dashboard={dashboard}
                focused={terminalFocusRequest?.agentId === agent.id}
                focusRequestVersion={terminalFocusRequest?.version ?? 0}
                expanded={expandedTerminalId === agent.id}
                onToggleExpand={() => setExpandedTerminalId((current) =>
                  current === agent.id ? null : agent.id,
                )}
                onRestart={() => void replace(() => restartSquadAgent(configuration.id, agent.id))}
                onFocused={
                  focusTerminalId === agent.terminalConfigurationId
                    ? onFocusConsumed
                    : undefined
                }
              />
            ))}
          </div>
        </div>
      </div>

      {tab === "chat" ? (
        <SquadWorkspaceComposer
          recipientLabel={chatFilter === EVERY_AGENT ? "all agents" : chatFilter}
          draft={draft}
          onDraft={setDraft}
          onSend={send}
          sending={busy}
          urgent={urgent}
          onUrgent={setUrgent}
          reach={recipients.length}
          unreachableReason={
            reconciled
              ? undefined
              : "Checking which agents are still running. Messages can be sent once FlagForge AI knows."
          }
        />
      ) : null}
    </section>
  );
}
