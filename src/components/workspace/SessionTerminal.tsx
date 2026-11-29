import {
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type ReactNode,
} from "react";
import { EmbeddedTerminal } from "./EmbeddedTerminal";
import { TerminalActivity } from "./TerminalActivity";
import { TerminalFlipContainer } from "./TerminalFlipContainer";
import { AgentIcon } from "../AgentIcon";
import {
  ActivityIcon,
  CloseIcon,
  MaximizeIcon,
  MoreIcon,
  SparkIcon,
  TerminalIcon,
  TrashIcon,
} from "../Icons";
import { PaneButton } from "./WorkspacePane";
import {
  ELAPSED_CLOCK_MS,
  SESSION_STATUS_LABELS,
  elapsedLabel,
  outcomeSummary,
  sessionPhase,
} from "../../workspace/session";
import { usePageVisibility } from "../../workspace/usePageVisibility";
import { activitySummaryProviderId } from "../../workspace/activitySummary";
import { useRuntimeActivitySummary } from "../../workspace/useRuntimeActivitySummary";
import { useTerminalActivity } from "../../workspace/useTerminalActivity";
import {
  ONBOARDING_CHOICES_CHANGED,
  readChoices,
} from "../../workspace/onboarding";
import {
  errorMessage,
  setTerminalActivitySummary,
  submitRuntimeSessionSkill,
} from "../../lib/api";
import type { RuntimeSessionsApi } from "../../workspace/useRuntimeSessions";
import type {
  RuntimeDetection,
  RuntimeSessionRecord,
  StackTaskRecord,
} from "../../types";

type SessionTerminalProps = {
  session: RuntimeSessionRecord;
  runtime: RuntimeSessionsApi;
  runtimes: RuntimeDetection[] | null;
  /** The stack task this session runs, when it runs one. */
  task?: StackTaskRecord | null;
  /** The pane this session belongs to, so Stop targets only this one. */
  terminalKey: string;
  /** Accessible name for the emulator, e.g. "Claude Code terminal for alpha". */
  label: string;
  /**
   * Everything the pane header used to spell out — name, role, runtime, state
   * — as the status chip's tooltip. The bar itself stays one word wide so the
   * terminal gets the height.
   */
  identity?: string;
  /** The pane's own name — what the header bar reads. */
  name?: string;
  maximized: boolean;
  onToggleMaximize: () => void;
  /** The saved Code workspace can move this pane by its top bar. */
  movable?: boolean;
  /** Removes the saved workspace pane after the app confirms the action. */
  onDelete?: () => void;
  /** Opens the evidence surface for this pane's task. Absent without a task. */
  onReview?: () => void;
  /** Offered once the process has ended. Null when starting another is refused. */
  onStartNew: (() => void) | null;
  startDisabled: boolean;
  startHint: string | null;
};

const TERMINAL_INPUT_ESCAPE =
  /\u001b(?:\][^\u0007]*(?:\u0007|\u001b\\)|\[[0-?]*[ -/]*[@-~]|.)/g;

type SessionBarActionsProps = {
  /** True while the activity face is showing, which flips the first control. */
  activityOpen: boolean;
  onToggleActivity: () => void;
  /** The pane's own name — what the menu is titled. */
  name: string;
  /** Name, role, runtime and state. The menu's meta line, never the label. */
  identity: string | undefined;
  statusLabel: string;
  elapsed: string | null;
  /** What it is working on, so the ⋯ itself can say it on hover. */
  workingTitle: string | null;
  /** The same line as an editable node, shown inside the menu. */
  working: ReactNode;
  maximized: boolean;
  onToggleMaximize: () => void;
  /** A skill can be sent only to a live agent — a plain shell has none. */
  skillAvailable: boolean;
  onUseSkill: () => void;
  task: StackTaskRecord | null;
  onReview: (() => void) | undefined;
  /** Present only while a task prompt has not been sent yet. */
  sendPrompt: (() => void) | null;
  onDelete: (() => void) | undefined;
  onStop: () => void;
  /** Offered once the process has ended, in place of the stop control. */
  startNew: (() => void) | null;
  startDisabled: boolean;
  startHint: string | null;
  finished: boolean;
};

/**
 * What acts on one terminal, at the end of its bar.
 *
 * The bar keeps the controls that make the pane feel like a small window:
 * overflow, maximize, and the action that ends the run. Skill sending and
 * task details stay behind the ⋯ so the chrome remains quiet at small sizes.
 *
 * Both faces render this, so the two bars can never disagree about what a
 * control does.
 */
function SessionBarActions({
  activityOpen,
  onToggleActivity,
  name,
  identity,
  statusLabel,
  elapsed,
  workingTitle,
  working,
  maximized,
  onToggleMaximize,
  skillAvailable,
  onUseSkill,
  task,
  onReview,
  sendPrompt,
  onDelete,
  onStop,
  startNew,
  startDisabled,
  startHint,
  finished,
}: SessionBarActionsProps) {
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLSpanElement | null>(null);
  const first = useRef<HTMLButtonElement | null>(null);
  const menuId = useId();

  const close = useCallback(() => setOpen(false), []);

  // Click-away and Escape, the way every other popover in the shell closes.
  useEffect(() => {
    if (!open) return;
    const onDown = (event: Event) => {
      if (!anchor.current?.contains(event.target as Node)) close();
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") close();
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open, close]);

  // Opening with the keyboard has to land somewhere, and the first row is the
  // read on the pane most of the time.
  useEffect(() => {
    if (open) first.current?.focus();
  }, [open]);

  // One row: a glyph, its label, and the keys where a key does it.
  const row = (
    label: string,
    glyph: ReactNode,
    onClick: () => void,
    hint: string | null = null,
    isFirst = false,
  ) => (
    <button
      type="button"
      className="term-more__row"
      ref={isFirst ? first : undefined}
      onClick={() => {
        close();
        onClick();
      }}
    >
      <span className="term-more__glyph" aria-hidden="true">
        {glyph}
      </span>
      <span className="term-more__label">{label}</span>
      {hint !== null ? <span className="term-more__hint">{hint}</span> : null}
    </button>
  );

  return (
    <div className="term-bar__actions">
      {activityOpen ? (
        <button
          type="button"
          className="pane-btn pane-btn--icon"
          aria-label="Back to the terminal"
          title="Back to the terminal"
          onClick={(event) => {
            // Do not leave focus inside the face that is about to become
            // aria-hidden.
            event.currentTarget.blur();
            onToggleActivity();
          }}
        >
          <TerminalIcon size={14} />
        </button>
      ) : null}

      <span className="term-more" ref={anchor}>
        <button
          type="button"
          className="pane-btn pane-btn--icon"
          aria-label="More terminal actions"
          aria-haspopup="dialog"
          aria-expanded={open}
          aria-controls={open ? menuId : undefined}
          // The pane's live activity is the one thing the bar no longer
          // spells out, so it is the overflow's own tooltip: the pointer
          // already has to come here for anything else.
          title={
            workingTitle === null
              ? "More terminal actions"
              : `${workingTitle} — more terminal actions`
          }
          onClick={() => setOpen((current) => !current)}
        >
          <MoreIcon size={15} />
        </button>

        {/* A dialog rather than an ARIA menu, matching the shell's other
            popovers: the rows are ordinary buttons that Tab reaches. */}
        {open ? (
          <div
            className="term-more__menu"
            id={menuId}
            role="dialog"
            aria-label={`${name} — terminal actions`}
          >
            <div className="term-more__head">
              <span className="term-more__name">{name}</span>
              {identity === undefined ? null : (
                <span className="term-more__meta">{identity}</span>
              )}
              <span className="term-more__state">
                {statusLabel}
                {elapsed === null ? "" : ` · ${elapsed}`}
              </span>
            </div>

            {working}

            {row(
              activityOpen ? "Back to the terminal" : "See live activity",
              activityOpen ? <TerminalIcon size={13} /> : <ActivityIcon size={13} />,
              onToggleActivity,
              null,
              true,
            )}

            {skillAvailable
              ? row("Send a skill…", <SparkIcon size={13} />, onUseSkill)
              : null}

            {row(
              maximized ? "Restore the workspace" : "Maximize the terminal",
              <MaximizeIcon size={13} open={maximized} />,
              onToggleMaximize,
              "⇧⌘↩",
            )}

            {task !== null && onReview !== undefined
              ? row("Review this task", <ActivityIcon size={13} />, onReview)
              : null}

            {sendPrompt === null
              ? null
              : row("Send the task prompt", <SparkIcon size={13} />, sendPrompt)}
          </div>
        ) : null}
      </span>

      <button
        type="button"
        className="pane-btn pane-btn--icon term-maximize"
        aria-label={maximized ? "Restore terminal" : "Maximize terminal"}
        title={maximized ? "Restore terminal" : "Maximize terminal"}
        aria-pressed={maximized}
        onClick={onToggleMaximize}
      >
        <MaximizeIcon size={14} open={maximized} />
      </button>

      {onDelete === undefined ? null : (
        <button
          type="button"
          className="pane-btn pane-btn--icon"
          data-danger="true"
          aria-label="Remove terminal from workspace"
          title="Remove terminal from workspace"
          onClick={onDelete}
        >
          <TrashIcon size={14} />
        </button>
      )}

      {/* What ends the run, kept apart from everything that inspects it. */}
      <span className="term-bar__rule" aria-hidden="true" />

      {finished ? (
        <PaneButton
          label="Start new session"
          emphasis
          disabled={startNew === null || startDisabled}
          hint={startHint}
          onClick={() => startNew?.()}
        />
      ) : (
        <button
          type="button"
          className="pane-btn pane-btn--icon term-stop"
          aria-label="Stop session"
          title="Stop session"
          onClick={onStop}
        >
          <CloseIcon size={14} />
        </button>
      )}
    </div>
  );
}

/**
 * The one running-session view.
 *
 * Both the Builder pane and a workspace terminal pane render this, so there is
 * a single terminal implementation, a single stop confirmation and a single
 * place where a finished session is described — never as success.
 */
export function SessionTerminal({
  session,
  runtime,
  runtimes,
  task = null,
  terminalKey,
  label,
  identity,
  name,
  maximized,
  onToggleMaximize,
  movable = false,
  onDelete,
  onReview,
  onStartNew,
  startDisabled,
  startHint,
}: SessionTerminalProps) {
  const [now, setNow] = useState(() => Date.now());
  const pageVisible = usePageVisibility();
  // Offered once per session. The prompt is typed only when asked: the CLI's
  // own trust question comes first, and that answer is the user's to give.
  const [promptSent, setPromptSent] = useState(false);
  const [submittedPrompt, setSubmittedPrompt] = useState<string | null>(() =>
    runtime.lastSubmittedPrompt(session.id),
  );
  const [skillComposerOpen, setSkillComposerOpen] = useState(false);
  const [skillDraft, setSkillDraft] = useState("");
  const [skillError, setSkillError] = useState<string | null>(null);
  const [skillSending, setSkillSending] = useState(false);
  const [configuredDefaultId, setConfiguredDefaultId] = useState<string | null>(
    () => readChoices().defaultAgentId,
  );
  const inputBuffer = useRef("");
  const summarySaveInFlight = useRef(false);
  const summaryInitialValue = useRef("");
  const summaryEditCancelled = useRef(false);
  const [summaryEditing, setSummaryEditing] = useState(false);
  const [summaryDraft, setSummaryDraft] = useState("");
  const [summarySaving, setSummarySaving] = useState(false);
  const [summaryError, setSummaryError] = useState<string | null>(null);
  useEffect(() => {
    setPromptSent(false);
    const prompt = runtime.lastSubmittedPrompt(session.id);
    setSubmittedPrompt(prompt);
    inputBuffer.current = "";
    setSkillComposerOpen(false);
    setSkillDraft("");
    setSkillError(null);
    setSummaryEditing(false);
    setSummaryDraft("");
    setSummarySaving(false);
    setSummaryError(null);
    summaryInitialValue.current = "";
    summaryEditCancelled.current = false;
  }, [runtime.lastSubmittedPrompt, session.id]);
  useEffect(() => {
    const refreshDefault = () => setConfiguredDefaultId(readChoices().defaultAgentId);
    window.addEventListener(ONBOARDING_CHOICES_CHANGED, refreshDefault);
    return () => window.removeEventListener(ONBOARDING_CHOICES_CHANGED, refreshDefault);
  }, []);
  // A started session gets its first focus request here. Maximizing or
  // restoring it requests focus again after the layout control takes focus,
  // so the PTY remains ready for the next keystroke.
  const focusRequest = useMemo(() => Date.now(), [maximized, session.id]);
  const phase = sessionPhase(session);
  const elapsed = elapsedLabel(session, now);
  // The agent's own mark in the bar. Detection is the only thing that knows an
  // `iconKey`; a raw runtime id is the fallback, and `AgentIcon` resolves ids
  // like "claude-code" to the same glyph.
  const runtimeIconKey =
    runtimes?.find((detection) => detection.runtimeId === session.runtimeId)
      ?.iconKey ?? session.runtimeId;
  // A skill is an instruction for a coding agent. A plain shell has none.
  const skillAvailable =
    phase === "running" && session.runtimeId !== "terminal";

  // A ticking clock only while something is actually running.
  useEffect(() => {
    if (phase !== "running" || !pageVisible) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), ELAPSED_CLOCK_MS);
    return () => clearInterval(timer);
  }, [pageVisible, phase]);

  const summaryProviderId = activitySummaryProviderId(
    runtimes,
    configuredDefaultId,
    session.runtimeId,
  );
  const [activityOpen, setActivityOpen] = useState(false);
  // This stream is subscribed even while the terminal face is visible. The
  // top bar therefore receives file/command changes from this exact session in
  // real time instead of waiting until the user opens See Activity.
  const terminalActivity = useTerminalActivity(session.id);
  const activitySummary = useRuntimeActivitySummary({
    sessionId: session.id,
    prompt: submittedPrompt,
    providerId: summaryProviderId,
    enabled: session.status === "running" && submittedPrompt !== null,
  });
  const workingTitle =
    session.status === "running"
      ? terminalActivity?.currentTask ??
        (submittedPrompt !== null ? activitySummary ?? "Working…" : "Waiting for activity…")
      : null;

  useEffect(() => {
    setActivityOpen(false);
  }, [session.id]);

  const toggleActivity = () => setActivityOpen((open) => !open);

  // Opening the skill composer, and closing it again from the same control: a
  // skill is typed into one field, so the field and its trigger belong to each
  // other rather than being two states of the bar.
  const toggleSkillComposer = () => {
    setSkillError(null);
    setSkillComposerOpen((open) => !open);
  };

  const beginSummaryEdit = () => {
    if (workingTitle === null || summarySaving) return;
    setSummaryDraft(workingTitle);
    summaryInitialValue.current = workingTitle.trim();
    summaryEditCancelled.current = false;
    setSummaryError(null);
    setSummaryEditing(true);
  };

  const saveSummaryEdit = async () => {
    if (summaryEditCancelled.current) {
      summaryEditCancelled.current = false;
      return;
    }
    if (summarySaveInFlight.current) return;
    const value = summaryDraft.trim();
    if (value === summaryInitialValue.current) {
      setSummaryEditing(false);
      return;
    }
    summarySaveInFlight.current = true;
    setSummarySaving(true);
    setSummaryError(null);
    try {
      await setTerminalActivitySummary(session.id, value.length === 0 ? null : value);
      setSummaryEditing(false);
    } catch (cause: unknown) {
      setSummaryError(errorMessage(cause));
    } finally {
      summarySaveInFlight.current = false;
      setSummarySaving(false);
    }
  };

  const handleTerminalInput = (sessionId: string, data: string) => {
    runtime.sendInput(sessionId, data);
    // Trust prompts and other startup confirmations are not work summaries.
    if (session.status !== "running") {
      inputBuffer.current = "";
      return;
    }

    let buffer = inputBuffer.current;
    const completedPrompts: string[] = [];
    for (const character of data.replace(TERMINAL_INPUT_ESCAPE, "")) {
      if (character === "\r" || character === "\n") {
        if (buffer.trim().length > 0) {
          completedPrompts.push(buffer.trim());
        }
        buffer = "";
      } else if (character === "\u007f" || character === "\b") {
        buffer = buffer.slice(0, -1);
      } else if (character === "\u0015" || character === "\u0003") {
        buffer = "";
      } else if (character >= " " || character === "\t") {
        buffer += character;
      }
    }
    inputBuffer.current = buffer;
    if (completedPrompts.length > 0) {
      const latest = completedPrompts[completedPrompts.length - 1];
      setSubmittedPrompt(latest);
      runtime.rememberSubmittedPrompt(sessionId, latest);
    }
  };

  const handleStop = () => {
    if (
      !window.confirm(
        `Stop the ${session.runtimeName} session?\n\nThe process is asked to exit first and forced only if it does not. Other terminals keep running.`,
      )
    ) {
      return;
    }
    // Only this pane's session: every other terminal is untouched.
    void runtime.stop(terminalKey);
  };

  // The private activity summary, with its own editor still attached. It was
  // the bar's title; the bar now reads as a window head, so the line travels
  // into the menu as the pane's own note about what it is doing.
  const workingNode =
    workingTitle === null ? null : (
      <span
        className="term-more__working"
        data-editing={summaryEditing}
        data-error={summaryError !== null}
        title={
          summaryError ??
          (summaryEditing
            ? "Press Enter to save. Clear the line to resume automatic summaries."
            : `${workingTitle} — double-click to edit`)
        }
        aria-label={workingTitle}
        tabIndex={0}
        onKeyDown={(event) => {
          if (!summaryEditing && (event.key === "Enter" || event.key === "F2")) {
            event.preventDefault();
            beginSummaryEdit();
          }
        }}
        onDoubleClick={beginSummaryEdit}
      >
        {summaryEditing ? (
          <input
            className="term-working__editor"
            value={summaryDraft}
            maxLength={120}
            autoFocus
            disabled={summarySaving}
            aria-label="Custom terminal activity summary"
            aria-invalid={summaryError !== null}
            onFocus={(event) => event.currentTarget.select()}
            onChange={(event) => setSummaryDraft(event.target.value)}
            onBlur={() => void saveSummaryEdit()}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                void saveSummaryEdit();
              } else if (event.key === "Escape") {
                event.preventDefault();
                summaryEditCancelled.current = true;
                setSummaryError(null);
                setSummaryEditing(false);
              }
            }}
          />
        ) : (
          <span className="term-more__working-text">{workingTitle}</span>
        )}
      </span>
    );

  // The one way into the skill composer. The overflow row is the compact
  // access point, so the top bar can reserve its second control for maximize.
  const sendPrompt = () => {
    if (task === null) return;
    runtime.submitPrompt(session.id, task.prompt);
    setSubmittedPrompt(task.prompt);
    setPromptSent(true);
  };

  const submitSkill = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const rawInput = skillDraft.trim();
    if (rawInput.length === 0 || skillSending) return;
    setSkillError(null);
    setSkillSending(true);
    void submitRuntimeSessionSkill(
      session.id,
      rawInput,
    )
      .then((invocation) => {
        runtime.rememberSubmittedPrompt(session.id, invocation.displayText);
        setSubmittedPrompt(invocation.displayText);
        setSkillDraft("");
        setSkillComposerOpen(false);
      })
      .catch((cause: unknown) => setSkillError(errorMessage(cause)))
      .finally(() => setSkillSending(false));
  };

  return (
    <TerminalFlipContainer
      flipped={activityOpen}
      front={
        <>
      {/* The pane's own window head: whether anything is alive in it, which
          agent it runs, and what acts on it. No title — the terminal's first
          line already says what this pane is. */}
      <div className="term-bar term-bar--session" data-phase={phase}>
        {movable ? (
          <button type="button" className="tpane__drag-grip" aria-label={`Move ${name ?? "terminal"}; drag its header onto another pane to swap their places, or use arrow keys to swap`} title="Drag this header onto another pane to swap their places">
            <span aria-hidden="true">⠿</span>
          </button>
        ) : null}
        <span
          className="term-brand"
          data-phase={phase}
          title={
            identity === undefined
              ? `${session.runtimeName} · ${elapsedLabel(session, now) ?? "—"}`
              : `${identity} · ${elapsedLabel(session, now) ?? "—"}`
          }
        >
          <span className="term-bar__lamp" aria-hidden="true" />
          <span className="term-bar__mark" aria-hidden="true">
            <AgentIcon iconKey={runtimeIconKey} size={14} colored />
          </span>
        </span>

        {task !== null ? (
          <span
            className="term-task"
            data-verdict={
              task.status === "passed"
                ? "pass"
                : task.status === "failed"
                  ? "fail"
                  : task.status === "gated"
                    ? "work"
                    : undefined
            }
            title={`${task.branch} — the task's own branch${
              task.status === "passed"
                ? " · gate passed"
                : task.status === "failed"
                  ? " · gate failed"
                  : task.status === "gated"
                    ? " · gate running"
                    : ""
            }`}
          >
            ⎇ task{task.port !== null ? ` · :${task.port}` : ""}
          </span>
        ) : null}

        <span className="term-bar__spacer" />

        <SessionBarActions
          activityOpen={activityOpen}
          onToggleActivity={toggleActivity}
          name={name ?? "FlagForge AI"}
          identity={identity}
          statusLabel={SESSION_STATUS_LABELS[session.status]}
          elapsed={elapsed}
          workingTitle={workingTitle}
          working={workingNode}
          maximized={maximized}
          onToggleMaximize={onToggleMaximize}
          skillAvailable={skillAvailable}
          onUseSkill={toggleSkillComposer}
          task={task}
          onReview={onReview}
          sendPrompt={
            task !== null && phase === "running" && !promptSent ? sendPrompt : null
          }
          onDelete={onDelete}
          onStop={handleStop}
          startNew={onStartNew}
          startDisabled={startDisabled}
          startHint={startHint}
          finished={phase === "finished"}
        />
      </div>

      {skillComposerOpen && phase === "running" ? (
        <form className="term-skill" onSubmit={submitSkill}>
          <label className="term-skill__label" htmlFor={`skill-${session.id}`}>
            Skill command
          </label>
          <input
            id={`skill-${session.id}`}
            className="term-skill__input"
            value={skillDraft}
            onChange={(event) => setSkillDraft(event.target.value)}
            placeholder="/review --since yesterday"
            autoFocus
            disabled={skillSending}
          />
          <button
            type="submit"
            className="pane-btn pane-btn--accent"
            disabled={skillSending || skillDraft.trim().length === 0}
          >
            {skillSending ? "Sending…" : "Send"}
          </button>
          <button
            type="button"
            className="pane-btn"
            disabled={skillSending}
            onClick={() => {
              setSkillComposerOpen(false);
              setSkillError(null);
            }}
          >
            Cancel
          </button>
          {skillError !== null ? (
            <span className="term-skill__error" role="alert">
              {skillError}
            </span>
          ) : null}
        </form>
      ) : null}

      {/* Mounted for the whole session: collapsing or switching tabs hides the
          terminal but never tears down the process or its scrollback. */}
      {/* Keyed by session id: a restarted pane gets a fresh emulator rather
          than one still subscribed to the session it replaced. */}
      <div className="terminal-host">
        <EmbeddedTerminal
          key={session.id}
          sessionId={session.id}
          subscribeOutput={runtime.subscribeOutput}
          onInput={handleTerminalInput}
          onResize={runtime.resize}
          // Kept for a finished session too. Reading what the agent printed
          // is the whole reason the terminal stays after the process exits,
          // and releasing on unmount meant maximizing any other pane emptied
          // it permanently. The detached-emulator cap is what bounds this.
          retain
          label={label}
          focusRequest={focusRequest}
        />
      </div>

      {phase === "finished" ? (
        <p className="term-outcome" role="status">
          {outcomeSummary(session)}
        </p>
      ) : null}

        </>
      }
      back={
        <>
          <div className="term-bar term-bar--activity" data-phase={phase}>
            {movable ? (
              <button type="button" className="tpane__drag-grip" aria-label={`Move ${name ?? "terminal"}; drag its header onto another pane to swap their places, or use arrow keys to swap`} title="Drag this header onto another pane to swap their places">
                <span aria-hidden="true">⠿</span>
              </button>
            ) : null}
            <span
              className="term-brand"
              title={
                identity === undefined
                  ? `${session.runtimeName} · ${elapsedLabel(session, now) ?? "—"}`
                  : `${identity} · ${elapsedLabel(session, now) ?? "—"}`
              }
            >
              <span className="term-bar__lamp" aria-hidden="true" />
              <span className="term-bar__mark" aria-hidden="true">
                <AgentIcon iconKey={runtimeIconKey} size={14} colored />
              </span>
            </span>
            <span className="term-bar__spacer" />
            <SessionBarActions
              activityOpen={activityOpen}
              onToggleActivity={toggleActivity}
              name={name ?? "FlagForge AI"}
              identity={identity}
              statusLabel={SESSION_STATUS_LABELS[session.status]}
              elapsed={elapsed}
              workingTitle={workingTitle}
              working={workingNode}
              maximized={maximized}
              onToggleMaximize={onToggleMaximize}
              skillAvailable={skillAvailable}
              onUseSkill={toggleSkillComposer}
              task={task}
              onReview={onReview}
              sendPrompt={
                task !== null && phase === "running" && !promptSent
                  ? sendPrompt
                  : null
              }
              onDelete={onDelete}
              onStop={handleStop}
              startNew={onStartNew}
              startDisabled={startDisabled}
              startHint={startHint}
              finished={phase === "finished"}
            />
          </div>
          <TerminalActivity
            activity={terminalActivity}
            summary={workingTitle}
            sessionStatus={session.status}
            now={now}
          />
        </>
      }
    />
  );
}
