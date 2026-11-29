import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AlertIcon, PanelIcon, PlusIcon, SparkIcon } from "../Icons";
import { ProofOrb } from "../ProofOrb";
import {
  answerClarification,
  answerManagerQuestions,
  approveManagerProposal,
  approveSwarmProposal,
  cancelManagerBrain,
  confirmLaunchTeam,
  confirmVerificationCriterion,
  dispatchManagerPrompt,
  errorMessage,
  executeManagerAssignment,
  launchManagerAgent,
  managerConversation,
  pickProjectFolder,
  sendManagerMessage,
  stopManagerConversation,
  stopRuntimeSession,
  updateConversationSettings,
  useDeterministicPlan,
} from "../../lib/api";
import {
  EMPTY_BODY,
  EMPTY_HEADING,
  STARTER_CHIPS,
  activeConstraints,
  activityRows,
  awaitingApproval,
  clarificationBlocker,
  conversationHeadline,
  openQuestions,
  workingLine,
  managerModelLine,
  managerSource,
  plannerLabel,
  proposalCard,
  scrollBehavior,
  settingsSummary,
  shouldPoll,
  timeline,
  type ActivityRow,
} from "../../workspace/conversation";
import { approvalBlockers } from "../../workspace/manager";
import { proofCheckIntent } from "../../workspace/proofcheck";
import { MessageBubble } from "./manager/MessageBubble";
import { TeamProposalCard } from "./manager/TeamProposalCard";
import { AgentActivityPanel } from "./manager/AgentActivityPanel";
import { ClarificationCard } from "./manager/ClarificationCard";
import { AdvancedSettings } from "./manager/AdvancedSettings";
import { ManagerComposer } from "./manager/ManagerComposer";
import type {
  ConversationSettingsInput,
  ConversationView,
  ProjectRecord,
  RuntimeDetection,
  WorkspaceConfiguration,
} from "../../types";

/** How often the screen asks Rust what changed while something is in flight. */
const POLL_MS = 2_000;

/** Consecutive failures before polling stops. A backend that has gone is not
    coming back on the next tick, and asking it forever tells the user nothing
    the error banner has not already said. */
const MAX_POLL_FAILURES = 3;

type ManagerPaneProps = {
  project: ProjectRecord;
  configuration: WorkspaceConfiguration;
  runtimes: RuntimeDetection[] | null;
  /** Opens the Terminals tab on one pane, so a running agent can be watched. */
  onOpenTerminal: (terminalConfigurationId: string) => void;
  /**
   * Approving a plan creates the panes it needs. This is how they reach the
   * Terminals tab — without it they exist in the workspace file and nowhere
   * the user can see, and creating them does not switch tabs either.
   */
  onWorkspaceChanged: () => void;
  /** ProofSwarm approval stops before separate workspace preparation and launch. */
  planningOnly?: boolean;
  onViewChange?: (view: ConversationView) => void;
  /**
   * Opens ProofCheck when a draft reads as "test my product" rather than a
   * coding task. Optional: surfaces without the route wired show no offer.
   */
  onOpenProofCheck?: () => void;
};

/**
 * The FlagForge AI Manager: a conversation, not a form.
 *
 * The user describes what they want in their own words. FlagForge AI works out
 * the smallest useful team, writes each assignment, shows the plan inline, and
 * — once a person has approved it — starts the sessions and delivers every
 * prompt itself. Nobody copies a prompt out of here and pastes it anywhere.
 *
 * Everything this screen refuses to do lives in `workspace/conversation.ts` and
 * is tested there: one active Manager source, no invented progress, no model
 * described as launched that was only recommended, and no session called
 * complete because its process exited.
 */
export function ManagerPane({
  project,
  configuration,
  runtimes,
  onOpenTerminal,
  onWorkspaceChanged,
  planningOnly = false,
  onViewChange,
  onOpenProofCheck,
}: ManagerPaneProps) {
  const [view, setView] = useState<ConversationView | null>(null);
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [acknowledged, setAcknowledged] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [activityOpen, setActivityOpen] = useState(false);
  /** Whether the composer's mic is open, which the orb shows. */
  const [listening, setListening] = useState(false);
  const [answers, setAnswers] = useState<Record<string, string>>({});
  const [tick, setTick] = useState(0);
  const [pollFailures, setPollFailures] = useState(0);
  const timelineEnd = useRef<HTMLDivElement>(null);
  const lastMessageId = useRef<string | null>(null);

  useEffect(() => {
    if (view !== null) onViewChange?.(view);
  }, [onViewChange, view]);

  const refresh = useCallback(async () => {
    try {
      setView(await managerConversation(configuration.id));
      setPollFailures(0);
    } catch (cause: unknown) {
      setError(errorMessage(cause));
      setPollFailures((current) => current + 1);
    }
  }, [configuration.id]);

  // A conversation belongs to one workspace. Switching workspaces switches
  // conversation; nothing is ever carried across.
  useEffect(() => {
    setView(null);
    setDraft("");
    setAcknowledged(false);
    setError(null);
    setSettingsOpen(false);
    void refresh();
  }, [configuration.id, refresh]);

  // Poll only while something is genuinely in flight. Quiet is never read as
  // finished — `shouldPoll` asks what is running, not whether output stopped.
  const polling =
    view !== null && shouldPoll(view) && pollFailures < MAX_POLL_FAILURES;
  useEffect(() => {
    if (!polling) return;
    const timer = setInterval(() => { if (!document.hidden) void refresh(); }, POLL_MS);
    return () => clearInterval(timer);
  }, [polling, refresh]);

  // A fresh conversation starts with a clean slate, including this.
  useEffect(() => setPollFailures(0), [configuration.id]);

  // Names the stage the Manager is on. Never a percentage: FlagForge AI knows
  // which stage it reached and does not know how far through a model is.
  useEffect(() => {
    if (!view?.working) return;
    const timer = setInterval(() => { if (!document.hidden) setTick((current) => current + 1); }, 2_400);
    return () => clearInterval(timer);
  }, [view?.working]);

  // Follow the conversation only when a new message actually arrived, so a
  // background poll never yanks the view while someone is reading.
  useEffect(() => {
    const list = view?.messages ?? [];
    const newest = list.length === 0 ? null : list[list.length - 1].id;
    if (newest === null || newest === lastMessageId.current) return;
    lastMessageId.current = newest;
    timelineEnd.current?.scrollIntoView({
      behavior: scrollBehavior(
        window.matchMedia("(prefers-reduced-motion: reduce)").matches,
      ),
      block: "end",
    });
  }, [view?.messages]);

  const runtimeName = useCallback(
    (runtimeId: string) =>
      (runtimes ?? []).find((entry) => entry.runtimeId === runtimeId)
        ?.displayName ?? runtimeId,
    [runtimes],
  );

  const terminalName = useCallback(
    (terminalId: string | null) =>
      configuration.terminals.find((entry) => entry.id === terminalId)
        ?.displayName ?? "No terminal",
    [configuration.terminals],
  );

  const settings: ConversationSettingsInput | null = useMemo(() => {
    if (view === null) return null;
    return {
      intelligence: view.conversation.selectedManagerRuntime,
      modelPreference: view.conversation.selectedManagerModelPreference,
      qualityPreference: view.conversation.selectedQualityPreference,
      maximumAgents: view.conversation.maximumAgents,
      autonomyMode: view.conversation.autonomyMode,
      protectedPaths: view.conversation.activeConstraints
        .filter((entry) => entry.startsWith("Do not change "))
        .map((entry) => entry.slice("Do not change ".length).replace(/\.$/, "")),
    };
  }, [view]);

  const handleSend = useCallback(
    async (text?: string) => {
      const payload = (text ?? draft).trim();
      if (payload.length === 0) return;
      setBusy(true);
      setError(null);
      setDraft("");
      try {
        setView(await sendManagerMessage(configuration.id, payload));
      } catch (cause: unknown) {
        setError(errorMessage(cause));
        setDraft(payload);
      } finally {
        setBusy(false);
      }
    },
    [configuration.id, draft],
  );

  const handleApprove = useCallback(async () => {
    const card = view === null ? null : proposalCard(view, runtimeName, terminalName);
    if (card === null) return;
    if (planningOnly) {
      const proposal = view?.swarmProposal ?? null;
      if (proposal === null) return;
      setBusy(true);
      setError(null);
      try {
        setView(
          await approveSwarmProposal(
            configuration.id,
            proposal.managerRequestId,
            proposal.version,
          ),
        );
      } catch (cause: unknown) {
        setError(errorMessage(cause));
      } finally {
        setBusy(false);
      }
      return;
    }
    const runtimeLine = card.agents
      .map((agent) => agent.runtimeLabel)
      .filter((label, index, all) => all.indexOf(label) === index)
      .join(", ");
    const starting = card.agents.filter((agent) => agent.dependsOn.length === 0).length;
    if (!(await confirmLaunchTeam(starting, runtimeLine))) return;

    setBusy(true);
    setError(null);
    try {
      setView(await approveManagerProposal(configuration.id, acknowledged));
      // The plan may have created panes. They belong in the Terminals tab now,
      // not after the next reload — and the user stays on this tab.
      onWorkspaceChanged();
    } catch (cause: unknown) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }, [
    view,
    configuration.id,
    acknowledged,
    runtimeName,
    terminalName,
    onWorkspaceChanged,
    planningOnly,
  ]);

  const handleStop = useCallback(async () => {
    setBusy(true);
    setError(null);
    try {
      const brainRequest = view?.brain?.session?.managerRequestId ?? null;
      if (brainRequest !== null) await cancelManagerBrain(brainRequest).catch(() => undefined);
      setView(await stopManagerConversation(configuration.id));
    } catch (cause: unknown) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }, [configuration.id, view?.brain?.session?.managerRequestId]);

  const handleSettings = useCallback(
    async (next: ConversationSettingsInput) => {
      setError(null);
      try {
        await updateConversationSettings(configuration.id, next);
        await refresh();
      } catch (cause: unknown) {
        setError(errorMessage(cause));
      }
    },
    [configuration.id, refresh],
  );

  const handleAnswer = useCallback(async () => {
    const requestId = view?.brain?.session?.managerRequestId ?? null;
    if (requestId === null || view?.brain == null) return;
    setError(null);
    try {
      await answerManagerQuestions(
        requestId,
        view.brain.questions
          .filter((question) => (answers[question] ?? "").trim().length > 0)
          .map((question) => ({
            question,
            answer: answers[question],
            answeredAt: Date.now(),
          })),
      );
      setAnswers({});
      await refresh();
    } catch (cause: unknown) {
      setError(errorMessage(cause));
    }
  }, [view?.brain, answers, refresh]);

  const handleStopSession = useCallback(
    async (row: ActivityRow) => {
      setError(null);
      try {
        if (row.taskId === null) {
          const requestId = view?.brain?.session?.managerRequestId ?? null;
          if (requestId !== null) await cancelManagerBrain(requestId);
        } else {
          const session = view?.state.dispatches.find(
            (entry) => entry.managerTaskId === row.taskId,
          )?.runtimeSessionId;
          if (session != null) await stopRuntimeSession(session);
        }
        await refresh();
      } catch (cause: unknown) {
        setError(errorMessage(cause));
      }
    },
    [view?.brain, view?.state.dispatches, refresh],
  );

  /* --- render --- */

  if (view === null) {
    return (
      <div className="mcv">
        <p className="mcv__quiet mcv__loading">Opening the Manager…</p>
      </div>
    );
  }

  const messages = timeline(view.messages);
  const source = managerSource(view, runtimeName);
  const card = proposalCard(view, runtimeName, terminalName);
  const rows = activityRows(view, runtimeName, view.managerModel, terminalName);
  const constraints = activeConstraints(view);
  const clarificationStop = clarificationBlocker(view);
  const blockers = [
    ...(clarificationStop === null ? [] : [clarificationStop]),
    ...(view.state.graph === null
      ? []
        : approvalBlockers(view.state.graph, planningOnly || acknowledged)),
  ];
  const pending = openQuestions(view);
  const questions = view.brain?.questions ?? [];
  const questionsOpen =
    view.brain?.session?.status === "needsUserInput" && questions.length > 0;

  return (
    <div className="mcv" data-activity={activityOpen}>
      <div className="mcv__main">
        <header className="mcv__head">
          <div className="mcv__head-identity">
            <SparkIcon size={14} />
            <h2 className="mcv__head-title">
              {planningOnly ? "Commander · " : ""}{conversationHeadline(view)}
            </h2>
          </div>
          <span className="mcv__spacer" />
          {/* One active Manager source, described once, with no second line
              contradicting it — including no model chip when the thing planning
              is FlagForge AI's own planner and there is no model. */}
          <span className="mcv__chip" title={source.usageNote}>
            {source.label}
          </span>
          {source.usesCli ? (
            <span className="mcv__chip mcv__chip--quiet">
              {managerModelLine(view.managerModel)}
            </span>
          ) : null}
          {!planningOnly ? <button
            type="button"
            className="mcv__icon-btn"
            aria-pressed={activityOpen}
            aria-label="Agent activity"
            title="Agent activity"
            onClick={() => setActivityOpen((open) => !open)}
          >
            <PanelIcon size={14} />
          </button> : null}
          {messages.length > 0 ? (
            <button
              type="button"
              className="mcv__icon-btn"
              aria-label="Start a new request"
              title="Start a new request"
              onClick={() => void handleStop()}
            >
              <PlusIcon size={14} />
            </button>
          ) : null}
        </header>

        {constraints.length > 0 ? (
          <div className="mcv__constraints">
            <span className="mcv__label">Still applying</span>
            {constraints.map((constraint) => (
              <span key={constraint} className="mcv__chip mcv__chip--quiet">
                {constraint}
              </span>
            ))}
          </div>
        ) : null}

        {error !== null ? (
          <p className="mcv__error" role="alert">
            {error}
          </p>
        ) : null}

        {source.attention !== null ? (
          <p className="mcv__warn" role="status">
            <AlertIcon size={12} />
            {source.attention}
          </p>
        ) : null}

        <div className="mcv__timeline">
          {messages.length === 0 ? (
            <div className="mcv__empty">
              <ProofOrb
                state={
                  busy || view.working
                    ? "thinking"
                    : listening
                      ? "listening"
                      : "standby"
                }
              />
              <h3 className="mcv__empty-title">
                {planningOnly ? "What should Commander plan?" : EMPTY_HEADING}
              </h3>
              <p className="mcv__empty-body">
                {planningOnly
                  ? "Describe the outcome. Commander will refine it, ask only blocking questions, and propose the smallest useful team. No worker executes in this milestone."
                  : EMPTY_BODY}
              </p>
              <div className="mcv__chips">
                {STARTER_CHIPS.map((chip) => (
                  <button
                    key={chip.label}
                    type="button"
                    className="mcv__starter"
                    onClick={() => setDraft(chip.seed)}
                  >
                    {chip.label}
                  </button>
                ))}
              </div>
              <p className="mcv__quiet mcv__empty-note">{source.usageNote}</p>
            </div>
          ) : (
            messages.map((message) => (
              <MessageBubble
                key={message.id}
                message={message}
                managerLabel={planningOnly ? "Commander" : "FlagForge AI Manager"}
              >
                {/* The plan renders inside the turn that announced it. */}
                {/* The card belongs to the turn that proposed it. An older
                    proposal message must not re-render the live plan. */}
                {message.messageType === "proposal" &&
                card !== null &&
                message.requestId === card.requestId &&
                awaitingApproval(view) ? (
                  <TeamProposalCard
                    card={card}
                    acknowledged={acknowledged}
                    busy={busy}
                    blockers={blockers}
                    onAcknowledge={setAcknowledged}
                    onApprove={() => void handleApprove()}
                    onEditPlan={() =>
                      setDraft("Change the plan: ")
                    }
                    onFewerAgents={() => void handleSend("Use fewer agents.")}
                    onChangeRuntime={() =>
                      setDraft("Use Codex for this instead. ")
                    }
                    onAsk={() => setDraft("A question about the plan: ")}
                    onCancel={() => void handleStop()}
                    planningOnly={planningOnly}
                  />
                ) : null}
              </MessageBubble>
            ))
          )}

          {pending.map((question) => (
            <ClarificationCard
              key={question.id}
              question={question}
              busy={busy}
              onSubmit={(selected, custom) => {
                setBusy(true);
                setError(null);
                answerClarification(configuration.id, question.id, selected, custom)
                  .then(setView)
                  .catch((cause: unknown) => setError(errorMessage(cause)))
                  .finally(() => setBusy(false));
              }}
              onSkip={() => void handleSend(`Skip: ${question.question}`)}
            />
          ))}

          {questionsOpen ? (
            <section className="mcv__questions">
              <p className="mcv__label">The Manager needs to know</p>
              {questions.map((question) => (
                <label key={question} className="mcv__question">
                  <span>{question}</span>
                  <textarea
                    rows={2}
                    value={answers[question] ?? ""}
                    onChange={(event) =>
                      setAnswers((current) => ({
                        ...current,
                        [question]: event.currentTarget.value,
                      }))
                    }
                  />
                </label>
              ))}
              <div className="mcv__question-actions">
                <button
                  type="button"
                  className="mcv__primary"
                  onClick={() => void handleAnswer()}
                >
                  Answer and plan again
                </button>
                <button
                  type="button"
                  className="mcv__secondary"
                  onClick={() => {
                    const requestId = view.brain?.session?.managerRequestId ?? null;
                    if (requestId === null) return;
                    void useDeterministicPlan(requestId).then(() => void refresh());
                  }}
                >
                  Proceed with stated assumptions
                </button>
              </div>
            </section>
          ) : null}

          {view.working ? (
            <p className="mcv__thinking" role="status">
              <span className="mcv__pulse" aria-hidden="true" />
              {workingLine(view, tick)}…
            </p>
          ) : null}

          <div ref={timelineEnd} />
        </div>

        {onOpenProofCheck !== undefined &&
        proofCheckIntent(draft) !== null ? (
          // Deliberately an offer, never a reroute: the Manager still takes
          // the message as written if the user just presses send.
          <p className="mcv__offer" role="status">
            This reads like a product test.
            <button type="button" onClick={onOpenProofCheck}>
              Run ProofCheck instead
            </button>
          </p>
        ) : null}

        {settings !== null ? (
          <ManagerComposer
            draft={draft}
            working={busy || view.working}
            summary={settingsSummary(
              view.conversation,
              plannerLabel(source, view.managerModel),
            )}
            projectName={project.name}
            onDraft={setDraft}
            onSend={() => void handleSend()}
            onStop={() => void handleStop()}
            onOpenSettings={() => setSettingsOpen(true)}
            onAttach={() => {
              // A path, never a file's contents: FlagForge AI decides for itself
              // what it may read from a project.
              void pickProjectFolder().then((path) => {
                if (path !== null) setDraft((current) => `${current}${path} `);
              });
            }}
            onListening={setListening}
          />
        ) : null}
      </div>

      {activityOpen && !planningOnly ? (
        <AgentActivityPanel
          rows={rows}
          drawer={false}
          onClose={() => setActivityOpen(false)}
          onOpenTerminal={onOpenTerminal}
          onConfirmCriterion={(criterionId, confirmed, note) => {
            setBusy(true);
            setError(null);
            confirmVerificationCriterion(
              configuration.id,
              criterionId,
              confirmed,
              note,
            )
              .then(setView)
              .catch((cause: unknown) => setError(errorMessage(cause)))
              .finally(() => setBusy(false));
          }}
          onStop={(row) => void handleStopSession(row)}
          onRetry={(row) => {
            const requestId = view.state.request?.id;
            if (requestId === undefined || row.taskId === null) return;
            setBusy(true);
            setError(null);
            executeManagerAssignment(requestId, row.taskId)
              .then(() => void refresh())
              .catch((cause: unknown) => setError(errorMessage(cause)))
              .finally(() => setBusy(false));
          }}
        />
      ) : null}

      {settingsOpen && settings !== null ? (
        <>
          <button
            type="button"
            className="mcv__scrim"
            aria-label="Close settings"
            onClick={() => setSettingsOpen(false)}
          />
          <AdvancedSettings
            settings={settings}
            managerModel={view.managerModel}
            runtimes={runtimes}
            onChange={(next) => void handleSettings(next)}
            onClose={() => setSettingsOpen(false)}
          />
        </>
      ) : null}

      {/* Manual mode: FlagForge AI sends nothing on its own, so every step an
          approved plan would otherwise take by itself gets a button here. */}
      {!planningOnly &&
      view.conversation.autonomyMode === "manual" &&
      view.state.request !== null &&
      view.state.graph !== null ? (
        <div className="mcv__manual">
          {view.state.graph.tasks.map((task) => {
            const status = view.state.dispatchStatus[task.id];
            const requestId = view.state.request?.id;
            if (requestId === undefined) return null;
            const run = (action: Promise<unknown>) =>
              void action
                .then(() => void refresh())
                .catch((cause: unknown) => setError(errorMessage(cause)));

            // Its prerequisite finished but nothing started its session.
            if (
              status === "waitingForTerminal" &&
              task.status !== "waitingForDependency"
            ) {
              return (
                <button
                  key={task.id}
                  type="button"
                  className="mcv__secondary mcv__secondary--tiny"
                  onClick={() => run(launchManagerAgent(requestId, task.id))}
                >
                  Start “{task.title}”
                </button>
              );
            }
            if (status !== "readyToDispatch") return null;
            return (
              <button
                key={task.id}
                type="button"
                className="mcv__primary mcv__primary--small"
                onClick={() => run(dispatchManagerPrompt(requestId, task.id, false))}
              >
                Send “{task.title}”
              </button>
            );
          })}
        </div>
      ) : null}
    </div>
  );
}
