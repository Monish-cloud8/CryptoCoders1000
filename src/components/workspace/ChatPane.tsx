import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { AuthorizedMedia } from "./AuthorizedMedia";
import {
  CheckIcon,
  ChevronIcon,
  FolderIcon,
  LightningIcon,
  SendIcon,
  SlidersIcon,
  StopIcon,
  TerminalIcon,
  TrashIcon,
} from "../Icons";
import { ChatMarkdown } from "./ChatMarkdown";
import { AgentMediaGallery } from "./AgentMedia";
import { PaneButton } from "./WorkspacePane";
import type { ChatMediaReference } from "../../workspace/chatMedia";
import {
  interruptLine,
  setModelLine,
  toolGroupStats,
  toolGroupSummary,
  type SessionEvent,
  type ToolCall,
} from "../../workspace/chatEvents";
import {
  respondToPermission,
  sendChatMessage,
  useChatTranscript,
} from "../../workspace/chatStore";
import { usageSummary } from "../../workspace/chatEvents";
import { canSend, composerAction } from "../../workspace/conversation";
import { chatTerminalKey } from "../../workspace/activity";
import {
  ELAPSED_CLOCK_MS,
  SESSION_STATUS_LABELS,
  directoryName,
  elapsedLabel,
  isSessionLive,
  outcomeSummary,
  sessionPhase,
} from "../../workspace/session";
import { resolveSkillInvocation } from "../../lib/api";
import { usePageVisibility } from "../../workspace/usePageVisibility";
import { skillTurnMetadata } from "../../workspace/skills";
import type { RuntimeSessionsApi } from "../../workspace/useRuntimeSessions";
import type {
  ProjectRecord,
  RuntimeDetection,
  SkillTurnMetadata,
  SkillResolution,
  TerminalConfiguration,
} from "../../types";
import {
  EFFORT_OPTIONS,
  MODEL_OPTIONS,
  STRUCTURED_RUNTIME,
} from "../../workspace/modelCatalog";
import { ModelEffortPicker } from "./ModelEffortPicker";

/**
 * Composer drafts and per-pane choices survive a view toggle by living outside
 * the component: flipping to terminal and back must not eat a half-typed
 * message, the selected agent, or the Build/Plan stance.
 */
const drafts = new Map<string, string>();
const chosenRuntimes = new Map<string, string>();
const chosenModes = new Map<string, "build" | "plan">();
const chosenModels = new Map<string, string>();
const chosenEfforts = new Map<string, string>();

/**
 * The catalog lives in the workspace layer so the Agent surface and the
 * workspace panes share one source of truth; this module re-exports it for the
 * panes that already reach for these names here.
 */
export {
  CODEX_MODEL_OPTIONS,
  EFFORT_OPTIONS,
  MODEL_OPTIONS,
  STRUCTURED_RUNTIME,
  effortOptionsForModel,
  iconKeyForModelOrProvider,
  modelOptionsForProvider,
  type EffortOption,
  type ModelOption,
} from "../../workspace/modelCatalog";

/** How long a TUI gets to reach its composer before the first paste. */
export const TUI_SETTLE_MS = 1_500;

const SUGGESTIONS: ReadonlyArray<{ label: string; seed: string }> = [
  {
    label: "Find a high-impact win",
    seed: "Look through this repo and propose the single highest-impact improvement we could ship today. Explain why it matters, then implement it.",
  },
  {
    label: "Fix a stubborn bug",
    seed: "Here is a bug I keep hitting:\n\n",
  },
  {
    label: "Plan the next slice",
    seed: "Plan the next thin vertical slice for this project. List the files you would touch and the order you would ship them in.",
  },
];

type ChatPaneProps = {
  terminal: TerminalConfiguration;
  project: ProjectRecord;
  runtimes: RuntimeDetection[] | null;
  runtime: RuntimeSessionsApi;
  workspaceConfigurationId: string;
  /** Flips this pane back to the terminal view. */
  onSwitchView: () => void;
  maximized: boolean;
  onToggleMaximize: () => void;
  /** Removes the saved workspace pane after the app confirms the action. */
  onDelete?: () => void;
  /**
   * The pane's folder controls, shared with the terminal view so flipping
   * views changes nothing about where this pane starts its next session.
   * Absent where a pane cannot own a folder of its own.
   */
  onPickDir?: () => void;
  onResetDir?: () => void;
  dirError?: string | null;
};

/* --- transcript pieces ---
 *
 * Exported for the Agent surface, which renders the same session events from
 * chats that live outside any workspace grid. */

function userMessagePresentation(text: string): {
  text: string;
  attachments: string[];
} {
  const attachments: string[] = [];
  const visibleLines = text.split(/\r?\n/).filter((line) => {
    const match = /^Attached image: `([^`]+)`$/.exec(line.trim());
    if (match === null) return true;
    attachments.push(match[1]);
    return false;
  });
  return {
    text: visibleLines.join("\n").trim(),
    attachments,
  };
}

function imageFileName(path: string): string {
  return path.split(/[\\/]/).pop() || "Attached image";
}

export function UserBubble({
  event,
}: {
  event: Extract<SessionEvent, { kind: "user" }>;
}) {
  const presentation = userMessagePresentation(event.text);
  const long =
    presentation.text.split("\n").length > 8 || presentation.text.length > 700;
  const [expanded, setExpanded] = useState(false);
  return (
    <div className="chat-user">
      {presentation.attachments.length > 0 ? (
        <div className="chat-user__attachments" aria-label="Attached images">
          {presentation.attachments.map((path) => (
            <div className="chat-user__attachment" key={path}>
              <AuthorizedMedia
                className="chat-user__attachment-image"
                source={path}
                name={imageFileName(path)}
              />
              <span className="chat-user__attachment-name" title={imageFileName(path)}>
                {imageFileName(path)}
              </span>
            </div>
          ))}
        </div>
      ) : null}
      <div className="chat-user__bubble" data-clamped={long && !expanded}>
        {event.slashCommands.length > 0 ? (
          <span className="chat-user__cmds">
            {event.slashCommands.map((command, index) => (
              <span key={index} className="chat-user__cmd">
                {command}
              </span>
            ))}
          </span>
        ) : null}
        {presentation.text.length > 0 ? (
          <div className="chat-user__text">{presentation.text}</div>
        ) : null}
        {long ? (
          <button
            type="button"
            className="chat-user__more"
            onClick={() => setExpanded((current) => !current)}
          >
            {expanded ? "Show less" : "Show more"}
          </button>
        ) : null}
      </div>
    </div>
  );
}

function ToolCallDetail({ call }: { call: ToolCall }) {
  return (
    <div className="chat-tools__call" data-errored={call.errored}>
      <div className="chat-tools__call-head">
        <span className="chat-tools__call-label">{call.label}</span>
        {call.added > 0 || call.removed > 0 ? (
          <span className="chat-tools__stats">
            <span className="chat-tools__added">+{call.added}</span>{" "}
            <span className="chat-tools__removed">-{call.removed}</span>
          </span>
        ) : null}
        {!call.done ? <span className="chat-spin" aria-hidden="true" /> : null}
      </div>
      {call.category === "edit" ? (
        <pre className="chat-tools__body">{call.input}</pre>
      ) : null}
      {call.result !== null && call.result.length > 0 ? (
        <pre className="chat-tools__body">{call.result}</pre>
      ) : null}
    </div>
  );
}

function AgentToolCallDetail({ call, working }: { call: ToolCall; working: boolean }) {
  const busy = working && !call.done;
  return (
    <article className="chat-tools__call chat-tools__call--agent" data-errored={call.errored}>
      <div className="chat-tools__call-head">
        <LightningIcon size={12} />
        <span className="chat-tools__call-label">{call.name || call.label}</span>
        <span
          className="chat-tools__call-state"
          data-busy={busy}
          data-error={call.errored}
          aria-label={call.errored ? "Tool call failed" : busy ? "Tool call in progress" : "Tool call complete"}
        >
          {busy ? <span className="chat-spin" aria-hidden="true" /> : <CheckIcon size={13} />}
        </span>
      </div>
      {call.result !== null && call.result.length > 0 ? (
        <p className="chat-tools__result">{call.result}</p>
      ) : busy ? (
        <p className="chat-tools__result chat-tools__result--working">Working…</p>
      ) : null}
    </article>
  );
}

export function ToolRow({
  event,
  working,
}: {
  event: Extract<SessionEvent, { kind: "tools" }>;
  working: boolean;
}) {
  // Expansion is per-row and deliberately not persisted anywhere.
  const [open, setOpen] = useState(false);
  const busy = working && event.calls.some((call) => !call.done);
  const stats = toolGroupStats(event.calls);
  const summary = toolGroupSummary(event.calls).replace(/\s\+\d+ -\d+$/, "");
  return (
    <div className="chat-tools" data-open={open}>
      <button
        type="button"
        className="chat-tools__row"
        aria-expanded={open}
        onClick={() => setOpen((current) => !current)}
      >
        {busy ? <span className="chat-spin" aria-hidden="true" /> : null}
        <span className="chat-tools__summary">{summary}</span>
        {stats.added > 0 || stats.removed > 0 ? (
          <span className="chat-tools__stats">
            <span className="chat-tools__added">+{stats.added}</span>{" "}
            <span className="chat-tools__removed">-{stats.removed}</span>
          </span>
        ) : null}
        <span className="chat-tools__chevron">
          <ChevronIcon size={11} open={open} />
        </span>
      </button>
      {open ? (
        <div className="chat-tools__detail">
          {event.calls.map((call, index) => (
            <ToolCallDetail key={index} call={call} />
          ))}
        </div>
      ) : null}
    </div>
  );
}

/** The Agent surface keeps the current tool legible while older calls fold away. */
export function AgentToolRow({
  event,
  working,
  media = [],
}: {
  event: Extract<SessionEvent, { kind: "tools" }>;
  working: boolean;
  media?: ReadonlyArray<ChatMediaReference>;
}) {
  const [open, setOpen] = useState(false);
  const count = event.calls.length;
  const label = `+${count} previous tool call${count === 1 ? "" : "s"}`;

  return (
    <section className="chat-tools chat-tools--agent" data-open={open}>
      <AgentMediaGallery media={media} />
      <button
        type="button"
        className="chat-tools__row"
        aria-expanded={open}
        onClick={() => setOpen((current) => !current)}
      >
        <span className="chat-tools__chevron">
          <ChevronIcon size={12} open={open} />
        </span>
        <span className="chat-tools__summary">{label}</span>
      </button>
      {open ? (
        <div className="chat-tools__detail" aria-live="polite">
          {event.calls.map((call, index) => (
            <AgentToolCallDetail key={call.id || index} call={call} working={working} />
          ))}
        </div>
      ) : null}
    </section>
  );
}

export function PermissionCard({
  event,
  onDecide,
}: {
  event: Extract<SessionEvent, { kind: "permission" }>;
  onDecide: (allow: boolean) => void;
}) {
  if (event.decided !== null) {
    return (
      <p className="chat-permission__done">
        {event.decided === "allow" ? "Allowed" : "Denied"} {event.toolName}:{" "}
        <span className="chat-permission__label">{event.label}</span>
      </p>
    );
  }
  return (
    <div className="chat-permission" role="group" aria-label="Permission request">
      <p className="chat-permission__title">
        {event.toolName === "Bash" ? "Run this command?" : `Use ${event.toolName}?`}
      </p>
      <pre className="chat-permission__input">{event.label}</pre>
      <div className="chat-permission__actions">
        <button
          type="button"
          className="chat-permission__allow"
          onClick={() => onDecide(true)}
        >
          Allow
        </button>
        <button
          type="button"
          className="chat-permission__deny"
          onClick={() => onDecide(false)}
        >
          Deny
        </button>
      </div>
    </div>
  );
}

/* --- the composer, centered and docked --- */

type ComposerProps = {
  variant: "hero" | "docked";
  terminalId: string;
  placeholder: string;
  meta: string;
  working: boolean;
  disabledReason: string | null;
  runtimeOptions: RuntimeDetection[];
  runtimeId: string;
  onRuntime: (runtimeId: string) => void;
  modelId: string;
  onModel: (modelId: string) => void;
  /** What a model change does right now, for the picker's tooltip. */
  modelHint: string;
  effort: string;
  onEffort: (effort: string) => void;
  effortHint: string;
  mode: "build" | "plan";
  onMode: (mode: "build" | "plan") => void;
  onSend: (text: string) => void;
  onInterrupt: (() => void) | null;
};

function Composer({
  variant,
  terminalId,
  placeholder,
  meta,
  working,
  disabledReason,
  runtimeOptions,
  runtimeId,
  onRuntime,
  modelId,
  onModel,
  modelHint,
  effort,
  onEffort,
  effortHint,
  mode,
  onMode,
  onSend,
  onInterrupt,
}: ComposerProps) {
  const [draft, setDraftState] = useState(() => drafts.get(terminalId) ?? "");
  const field = useRef<HTMLTextAreaElement>(null);
  const setDraft = useCallback(
    (value: string) => {
      drafts.set(terminalId, value);
      setDraftState(value);
    },
    [terminalId],
  );
  // Suggestion chips write the shared draft; pick the change up when it is
  // not what this composer last rendered.
  const stored = drafts.get(terminalId) ?? "";
  if (stored !== draft) setDraftState(stored);

  useEffect(() => {
    const box = field.current;
    if (box === null) return;
    box.style.height = "auto";
    box.style.height = `${Math.min(box.scrollHeight, 180)}px`;
  }, [draft]);

  const ready = disabledReason === null;
  const sendable = ready && canSend(draft, false);
  const submit = () => {
    if (!sendable) return;
    const text = draft.trim();
    setDraft("");
    onSend(text);
  };

  const selected =
    runtimeOptions.find((entry) => entry.runtimeId === runtimeId) ?? null;

  return (
    <div className="chat-composer" data-variant={variant}>
      <textarea
        ref={field}
        className="chat-composer__input"
        rows={variant === "hero" ? 2 : 1}
        value={draft}
        placeholder={placeholder}
        aria-label={placeholder}
        onChange={(event) => setDraft(event.currentTarget.value)}
        onKeyDown={(event) => {
          const action = composerAction({
            key: event.key,
            shiftKey: event.shiftKey,
            altKey: event.altKey,
            ctrlKey: event.ctrlKey,
            metaKey: event.metaKey,
            isComposing: event.nativeEvent.isComposing,
          });
          if (action !== "send") return;
          event.preventDefault();
          submit();
        }}
      />
      <div className="chat-composer__foot">
        {variant === "hero" ? (
          <>
            <details className="chat-pick">
              <summary className="chat-pick__face">
                <span
                  className="chat-pick__dot"
                  data-ready={selected?.readiness === "ready"}
                  aria-hidden="true"
                />
                {selected?.displayName ?? "Choose an agent"}
                <ChevronIcon size={10} />
              </summary>
              <div className="chat-pick__list">
                {runtimeOptions.map((entry) => (
                  <button
                    key={entry.runtimeId}
                    type="button"
                    data-selected={entry.runtimeId === runtimeId}
                    onClick={(click) => {
                      onRuntime(entry.runtimeId);
                      click.currentTarget.closest("details")?.removeAttribute("open");
                    }}
                  >
                    <span
                      className="chat-pick__dot"
                      data-ready={entry.readiness === "ready"}
                      aria-hidden="true"
                    />
                    {entry.displayName}
                    {entry.runtimeId !== STRUCTURED_RUNTIME ? (
                      <small>plain output</small>
                    ) : null}
                  </button>
                ))}
              </div>
            </details>
            <details className="chat-pick">
              <summary
                className="chat-pick__face"
                title="FlagForge AI never weakens the CLI's permission prompts: edits always ask."
              >
                <SlidersIcon size={11} />
                Ask to edit
                <ChevronIcon size={10} />
              </summary>
              <div className="chat-pick__list">
                <button type="button" data-selected="true">
                  Ask to edit
                </button>
                <button
                  type="button"
                  disabled
                  title="Refused by FlagForge AI: nothing may weaken a permission prompt."
                >
                  Auto edits <small>not offered</small>
                </button>
              </div>
            </details>
          </>
        ) : (
          <span className="chat-composer__meta">{meta}</span>
        )}

        {runtimeId === STRUCTURED_RUNTIME ? (
          <ModelEffortPicker
            providerId={runtimeId}
            modelId={modelId}
            modelOptions={MODEL_OPTIONS}
            onModel={onModel}
            effort={effort}
            effortOptions={EFFORT_OPTIONS}
            onEffort={onEffort}
            modelLabel={
              MODEL_OPTIONS.find((option) => option.id === modelId)?.label ??
              "Default model"
            }
            modelTitle={modelHint}
            effortTitle={effortHint}
            placement={variant === "hero" ? "down" : "up"}
          />
        ) : null}

        <div
          className="chat-mode"
          role="radiogroup"
          aria-label="Build or plan"
        >
          <button
            type="button"
            role="radio"
            aria-checked={mode === "build"}
            data-active={mode === "build"}
            onClick={() => onMode("build")}
          >
            Build
          </button>
          <button
            type="button"
            role="radio"
            aria-checked={mode === "plan"}
            data-active={mode === "plan"}
            onClick={() => onMode("plan")}
          >
            Plan
          </button>
        </div>

        <span className="chat-composer__spacer" />

        {working && onInterrupt !== null ? (
          <button
            type="button"
            className="chat-stop"
            title="Interrupt the response"
            aria-label="Interrupt the response"
            onClick={onInterrupt}
          >
            <StopIcon size={12} />
          </button>
        ) : null}
        <button
          type="button"
          className="chat-send"
          disabled={!sendable}
          title={disabledReason ?? "Send (Enter)"}
          aria-label="Send"
          onClick={submit}
        >
          <SendIcon size={13} />
        </button>
      </div>
    </div>
  );
}

/* --- the pane --- */

/**
 * The chat view of one pane. A renderer and an input adapter over the same
 * session objects the terminal view reads: nothing here starts, owns or stops
 * a process the terminal view could not, and flipping views never touches the
 * session.
 */
export function ChatPane({
  terminal,
  project,
  runtimes,
  runtime,
  workspaceConfigurationId,
  onSwitchView,
  maximized,
  onToggleMaximize,
  onDelete,
  onPickDir,
  onResetDir,
  dirError = null,
}: ChatPaneProps) {
  const ready = (runtimes ?? []).filter((entry) => entry.readiness === "ready");
  const [runtimeId, setRuntimeIdState] = useState(
    () =>
      chosenRuntimes.get(terminal.id) ??
      terminal.runtimeId ??
      ready.find((entry) => entry.runtimeId === STRUCTURED_RUNTIME)?.runtimeId ??
      ready[0]?.runtimeId ??
      STRUCTURED_RUNTIME,
  );
  const setRuntimeId = (value: string) => {
    chosenRuntimes.set(terminal.id, value);
    setRuntimeIdState(value);
  };

  /**
   * Which surface this view drives. A structured agent gets the pane's chat
   * companion — its own process under the pane's chat key, beside whatever
   * terminal session the pane holds. An agent with no structured stream
   * drives the pane's terminal session directly, degraded.
   */
  const structured = runtimeId === STRUCTURED_RUNTIME;
  const surfaceKey = structured ? chatTerminalKey(terminal.id) : terminal.id;
  const session = runtime.byTerminal[surfaceKey] ?? null;
  /** The pane's terminal-surface session, for the "runs beside it" note. */
  const terminalSurface = runtime.byTerminal[terminal.id] ?? null;
  const live = session !== null && isSessionLive(session.status);
  const phase = sessionPhase(session);
  const error = runtime.errors[surfaceKey] ?? null;
  const starting = runtime.starting[surfaceKey] === true;

  const structuredSession = session !== null && session.transport === "pipes";

  const transcript = useChatTranscript(
    session?.id ?? null,
    runtime.subscribeOutput,
  );
  const [mode, setModeState] = useState<"build" | "plan">(
    () => chosenModes.get(terminal.id) ?? "build",
  );
  const setMode = (value: "build" | "plan") => {
    chosenModes.set(terminal.id, value);
    setModeState(value);
  };
  const [model, setModelState] = useState(
    () => chosenModels.get(terminal.id) ?? "",
  );
  const [effort, setEffortState] = useState(
    () => chosenEfforts.get(terminal.id) ?? "",
  );
  // Bumped when something outside the composer writes the shared draft, so
  // the composer re-reads it.
  const [, bumpDraft] = useState(0);

  /** A first message for a TUI session, held until the CLI can take a paste. */
  const pendingPrompt = useRef<{
    sessionId: string;
    text: string;
    displayText: string;
    skill?: SkillTurnMetadata;
  } | null>(null);
  useEffect(() => {
    const pending = pendingPrompt.current;
    if (pending === null || session === null) return;
    if (session.id !== pending.sessionId || session.status !== "running") return;
    pendingPrompt.current = null;
    const timer = setTimeout(
      () => {
        runtime.submitPrompt(
          pending.sessionId,
          pending.text,
          pending.displayText,
          pending.skill,
        );
      },
      TUI_SETTLE_MS,
    );
    return () => clearTimeout(timer);
  }, [session, runtime]);

  const [skillError, setSkillError] = useState<string | null>(null);

  const send = useCallback(
    (text: string) => {
      void (async () => {
        setSkillError(null);
        let resolution: SkillResolution;
        try {
          resolution = await resolveSkillInvocation(
            runtimeId,
            text,
            project.canonicalPath,
          );
        } catch (cause) {
          setSkillError(String(cause));
          return;
        }
        if (resolution.status === "ambiguous" || resolution.status === "invalid") {
          setSkillError(resolution.message);
          return;
        }
        const displayText =
          resolution.status === "resolved"
            ? resolution.invocation.displayText
            : resolution.displayText;
        const providerText =
          resolution.status === "resolved"
            ? resolution.invocation.providerText
            : resolution.providerText;
        const skill =
          resolution.status === "resolved"
            ? skillTurnMetadata(resolution.invocation)
            : undefined;

        if (session !== null && live) {
          if (structuredSession) {
            sendChatMessage(runtime, session.id, providerText, undefined, {
              displayText,
              skill,
            });
          } else {
            runtime.submitPrompt(session.id, providerText, displayText, skill);
          }
          return;
        }
        // No live session on this surface: the send starts one — the pane's
        // chat companion for a structured agent, its terminal otherwise — and
        // the message follows as the first turn. The pane's other surface is
        // never touched.
        const view = structured
          ? mode === "plan"
            ? ("chat-plan" as const)
            : ("chat-build" as const)
          : ("terminal" as const);
        const record = await runtime.start(
          surfaceKey,
          runtimeId,
          80,
          24,
          workspaceConfigurationId,
          view,
          structured && model.length > 0 ? model : null,
          structured && effort.length > 0 ? effort : null,
        );
        if (record === null) {
          // The start failed; the error state shows why. The text goes back
          // into the draft rather than vanishing.
          drafts.set(terminal.id, displayText);
          return;
        }
        if (structured) {
          sendChatMessage(runtime, record.id, providerText, undefined, {
            displayText,
            skill,
          });
        } else {
          pendingPrompt.current = {
            sessionId: record.id,
            text: providerText,
            displayText,
            skill,
          };
        }
      })();
    },
    [
      session,
      live,
      structuredSession,
      structured,
      surfaceKey,
      runtime,
      runtimeId,
      mode,
      model,
      effort,
      terminal.id,
      workspaceConfigurationId,
      project.canonicalPath,
      resolveSkillInvocation,
    ],
  );

  const interrupt = useCallback(() => {
    if (session === null) return;
    runtime.sendInput(session.id, interruptLine());
  }, [runtime, session]);

  // A live structured session takes the switch immediately, the way the
  // desktop app does; otherwise the choice applies to the next session.
  const liveStructured = session !== null && live && structuredSession;
  const setModel = (value: string) => {
    chosenModels.set(terminal.id, value);
    setModelState(value);
    if (liveStructured && value.length > 0 && session !== null) {
      runtime.sendInput(session.id, setModelLine(value));
    }
  };
  const setEffort = (value: string) => {
    chosenEfforts.set(terminal.id, value);
    setEffortState(value);
  };
  const modelHint = liveStructured
    ? "Switch the model for this conversation"
    : "The model for the next session";
  const effortHint = liveStructured
    ? "Effort applies when the next session starts"
    : "The effort level for the next session";

  /** Working means this session, alive, mid-turn — never a dead one. */
  const workingNow = transcript.working && live;

  // A ticking clock for the status line's elapsed time. Only while this pane
  // has a session; `elapsedLabel` reads a finished session's own end time.
  const [now, setNow] = useState(() => Date.now());
  const pageVisible = usePageVisibility();
  useEffect(() => {
    if (session === null || !pageVisible) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), ELAPSED_CLOCK_MS);
    return () => clearInterval(timer);
  }, [pageVisible, session?.id]);

  /**
   * The tool call the last turn got to, summarized to its one-line form —
   * "Searched 4 files, Read 1 skill". A user or assistant turn ends the
   * search: the summary describes the current turn, not the whole session.
   */
  const lastToolSummary = useMemo(() => {
    for (let index = transcript.events.length - 1; index >= 0; index -= 1) {
      const event = transcript.events[index];
      if (event?.kind === "tools") {
        return toolGroupSummary(event.calls).replace(/\s\+\d+ -\d+$/, "");
      }
      if (event?.kind === "user" || event?.kind === "assistant") break;
    }
    return null;
  }, [transcript.events]);

  /* --- scrolling --- */
  const scroller = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);
  const [showJump, setShowJump] = useState(false);
  useEffect(() => {
    const box = scroller.current;
    if (box === null || !pinned.current) return;
    box.scrollTop = box.scrollHeight;
  }, [transcript]);
  const onScroll = () => {
    const box = scroller.current;
    if (box === null) return;
    const atBottom =
      box.scrollHeight - box.scrollTop - box.clientHeight < 48;
    pinned.current = atBottom;
    setShowJump(!atBottom);
  };
  const jumpToLatest = () => {
    const box = scroller.current;
    if (box === null) return;
    pinned.current = true;
    setShowJump(false);
    box.scrollTop = box.scrollHeight;
  };

  const runtimeLabel =
    session?.runtimeName ??
    ready.find((entry) => entry.runtimeId === runtimeId)?.displayName ??
    "Claude Code";

  // Rust re-checks capacity, readiness and the project path on every start;
  // the composer only blocks on what it can see for itself.
  const composerDisabledReason =
    session !== null && live
      ? null
      : ready.length === 0
        ? "No coding-agent CLI is ready. Install or sign in to one from Settings."
        : null;

  const showEmpty = session === null || (!live && transcript.events.length === 0);

  const degraded =
    session !== null && !structuredSession && !transcript.structured;

  const meta = [
    project.name,
    runtimeLabel,
    MODEL_OPTIONS.find((option) => option.id === model)?.label,
    effort.length > 0 ? `${effort} effort` : null,
    mode === "plan" ? "Plan" : "Ask to edit",
  ]
    .filter((part): part is string => typeof part === "string" && part !== "Default model")
    .join(" · ");

  return (
    <div className="chat-pane" data-maximized={maximized}>
      <div className="term-bar" data-phase={phase}>
        <span className="term-brand" data-phase={phase} title={meta}>
          <span className="term-brand__lamp" aria-hidden="true" />
          FlagForge AI
        </span>
        {/* The pane's starting folder, shared with the terminal view: flipping
            views changes nothing about where a session starts. */}
        {onPickDir !== undefined ? (
          <span
            className="term-dir"
            data-custom={terminal.workingDir !== null}
          >
            <button
              type="button"
              className="term-dir__chip"
              title={`${terminal.workingDir ?? project.canonicalPath} — click to change the folder this terminal starts in`}
              aria-label={`Change the folder this terminal starts in: ${terminal.workingDir ?? project.canonicalPath}`}
              onClick={onPickDir}
            >
              <FolderIcon size={11} />
              {directoryName(terminal.workingDir ?? project.canonicalPath)}
            </button>
            {terminal.workingDir !== null && onResetDir !== undefined ? (
              <button
                type="button"
                className="term-dir__reset"
                title="Next session starts in the project folder"
                onClick={onResetDir}
              >
                reset
              </button>
            ) : null}
          </span>
        ) : null}
        <span className="term-bar__spacer" />
        <div className="term-bar__actions">
          <button
            type="button"
            className="pane-btn pane-btn--icon"
            aria-label="Switch to terminal view"
            title="Switch to terminal view (⌘⇧T)"
            onClick={onSwitchView}
          >
            <TerminalIcon size={13} />
          </button>
          <button
            type="button"
            className="pane-btn pane-btn--icon"
            aria-pressed={maximized}
            aria-label={maximized ? "Restore the workspace" : "Maximize this pane"}
            title={maximized ? "Restore the workspace (⌘⇧↩)" : "Maximize this pane (⌘⇧↩)"}
            onClick={onToggleMaximize}
          >
            <ChevronIcon size={12} open={maximized} />
          </button>
          {onDelete !== undefined ? (
            <button
              type="button"
              className="pane-btn pane-btn--icon"
              data-danger="true"
              aria-label="Remove terminal from workspace"
              title="Remove terminal from workspace"
              onClick={onDelete}
            >
              <TrashIcon size={13} />
            </button>
          ) : null}
          {live ? (
            <PaneButton
              label="Stop session"
              onClick={() => {
                if (
                  window.confirm(
                    `Stop the ${runtimeLabel} chat session?\n\nThe process is asked to exit first and forced only if it does not. The pane's terminal and every other pane keep running.`,
                  )
                ) {
                  void runtime.stop(surfaceKey);
                }
              }}
            />
          ) : null}
        </div>
      </div>

      {dirError !== null ? (
        <p className="term-dir-error" role="alert">
          {dirError}
        </p>
      ) : null}

      {showEmpty ? (
        <div className="chat-empty">
        <div className="chat-empty__inner">
          <pre className="chat-empty__ascii" aria-hidden="true">{`+----------------+
| READY TO BUILD |
+----------------+`}</pre>
          <h2 className="chat-empty__title">
              What should we ship in {project.name}?
            </h2>
            <p className="chat-empty__repo">
              <FolderIcon size={12} />
              {project.name}
            </p>

            <Composer
              variant="hero"
              terminalId={terminal.id}
              placeholder="Describe what you want to ship..."
              meta={meta}
              working={false}
              disabledReason={starting ? "Starting…" : composerDisabledReason}
              runtimeOptions={ready.length > 0 ? ready : (runtimes ?? [])}
              runtimeId={runtimeId}
              onRuntime={setRuntimeId}
              modelId={model}
              onModel={setModel}
              modelHint={modelHint}
              effort={effort}
              onEffort={setEffort}
              effortHint={effortHint}
              mode={mode}
              onMode={setMode}
              onSend={send}
              onInterrupt={null}
            />

            {error !== null ? (
              <p className="chat-error" role="alert">
                {error}
              </p>
            ) : null}
            {skillError !== null ? (
              <p className="chat-error" role="alert">
                {skillError}
              </p>
            ) : null}

            {structured &&
            terminalSurface !== null &&
            isSessionLive(terminalSurface.status) ? (
              <p className="chat-notice">
                This pane's terminal session keeps running — chat starts its
                own conversation beside it.
              </p>
            ) : null}

            <div className="chat-suggest">
              {SUGGESTIONS.map((suggestion) => (
                <button
                  key={suggestion.label}
                  type="button"
                  onClick={() => {
                    drafts.set(terminal.id, suggestion.seed);
                    bumpDraft((current) => current + 1);
                  }}
                >
                  {suggestion.label}
                </button>
              ))}
            </div>
          </div>
        </div>
      ) : (
        <>
          <div className="chat-scroll" ref={scroller} onScroll={onScroll}>
            {degraded ? (
              <p className="chat-notice">
                Structured output is unavailable for this agent — showing plain
                output.
              </p>
            ) : null}
            {structuredSession && !transcript.ready && live ? (
              <p className="chat-notice" data-waiting="true">
                Starting {runtimeLabel}…
              </p>
            ) : null}

            {transcript.events.map((event) => {
              switch (event.kind) {
                case "user":
                  return <UserBubble key={event.id} event={event} />;
                case "assistant":
                  return (
                    <div
                      key={event.id}
                      className="chat-assistant"
                      data-streaming={event.streaming && workingNow}
                    >
                      <ChatMarkdown text={event.text} />
                    </div>
                  );
                case "tools":
                  return (
                    <ToolRow
                      key={event.id}
                      event={event}
                      working={workingNow}
                    />
                  );
                case "permission":
                  return (
                    <PermissionCard
                      key={event.id}
                      event={event}
                      onDecide={(allow) => {
                        if (session !== null) {
                          respondToPermission(
                            runtime,
                            session.id,
                            event.requestId,
                            allow,
                          );
                        }
                      }}
                    />
                  );
                case "error":
                  return (
                    <p key={event.id} className="chat-error" role="alert">
                      {event.text}
                    </p>
                  );
                case "raw":
                  return (
                    <pre key={event.id} className="chat-raw">
                      {event.text}
                    </pre>
                  );
              }
            })}

            {workingNow &&
            transcript.events.every(
              (event) => event.kind !== "assistant" || !event.streaming,
            ) ? (
              <p className="chat-notice" data-waiting="true">
                Working…
              </p>
            ) : null}

            {/* What the last turn cost, but only what the CLI actually
                reported. A field it did not send is left out rather than
                shown as zero. */}
            {transcript.usage !== null ? (
              <p className="chat-usage" role="status">
                {usageSummary(transcript.usage)}
              </p>
            ) : null}

            {session !== null && phase === "finished" ? (
              <p className="term-outcome" role="status">
                {outcomeSummary(session)}
              </p>
            ) : null}
          </div>

          {showJump ? (
            <button type="button" className="chat-jump" onClick={jumpToLatest}>
              Jump to latest
            </button>
          ) : null}

          {skillError !== null ? (
            <p className="chat-error" role="alert">
              {skillError}
            </p>
          ) : null}

          {/* One thin, muted strip above the composer: what the pane's last
              turn did, for how long, and the keys that move you around it.
              It is reference chrome, not progress — the transcript rows
              already carry the details, this is the glanceable one line. */}
          <footer className="chat-status" data-working={workingNow}>
            <span className="chat-status__line" role="status">
              <span
                className="chat-status__lamp"
                data-live={live}
                aria-hidden="true"
              />
              {lastToolSummary ??
                (session !== null && !live
                  ? SESSION_STATUS_LABELS[session.status]
                  : starting
                    ? "Starting…"
                    : "Idle")}
              {session !== null ? (
                <>
                  {" · "}
                  {elapsedLabel(session, now) ?? "0s"}
                </>
              ) : null}
            </span>
            <span className="chat-status__hints" aria-hidden="true">
              <span className="chat-status__hint">
                <kbd>Enter</kbd> send
              </span>
              <span className="chat-status__hint">
                <kbd>⇧⌘T</kbd> terminal
              </span>
              <span className="chat-status__hint">
                <kbd>⇧⌘↩</kbd> maximize
              </span>
            </span>
          </footer>

          <Composer
            variant="docked"
            terminalId={terminal.id}
            placeholder="Describe the next change..."
            meta={meta}
            working={workingNow}
            disabledReason={starting ? "Starting…" : composerDisabledReason}
            runtimeOptions={ready}
            runtimeId={runtimeId}
            onRuntime={setRuntimeId}
            modelId={model}
            onModel={setModel}
            modelHint={modelHint}
            effort={effort}
            onEffort={setEffort}
            effortHint={effortHint}
            mode={mode}
            onMode={setMode}
            onSend={send}
            onInterrupt={structuredSession ? interrupt : null}
          />
        </>
      )}
    </div>
  );
}
