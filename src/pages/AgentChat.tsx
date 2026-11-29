import {
  type CSSProperties,
  Fragment,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  AlertIcon,
  AttachIcon,
  ArrowUpIcon,
  ChatIcon,
  CheckIcon,
  ChevronIcon,
  CloseIcon,
  CompassIcon,
  HammerIcon,
  PlugIcon,
  PlusIcon,
  RefreshIcon,
  SlashIcon,
  SlidersIcon,
  SparkIcon,
  StopIcon,
  TerminalIcon,
} from "../components/Icons";
import { convertFileSrc } from "@tauri-apps/api/core";
import { getCurrentWebview, type DragDropEvent } from "@tauri-apps/api/webview";
import {
  voiceSupported,
  webSpeechVoice,
  type VoiceSession,
} from "../workspace/voice";
import { AgentIcon } from "../components/AgentIcon";
import { AgentAvatar } from "../components/AgentAvatar";
import { ModelEffortPicker } from "../components/workspace/ModelEffortPicker";
import { AgentMediaGallery } from "../components/workspace/AgentMedia";
import { StreamingText } from "../components/agent/StreamingText";
import {
  effortOptionsForModel,
  modelOptionsForProvider,
  PermissionCard,
  STRUCTURED_RUNTIME,
  UserBubble,
  type EffortOption,
  type ModelOption,
} from "../components/workspace/ChatPane";
import {
  agentToolStatuses,
  agentConversationHistory,
  agentPluginIds,
  agentChatStop,
  agentChatTurn,
  availableAgentTools,
  computerUseStatus,
  computerUseStopSession,
  errorMessage,
  listInstalledSkills,
  listOpencodeModels,
  pickAttachment,
  pluginState,
  resolveSkillInvocation,
  type OpencodeModel,
} from "../lib/api";
import {
  pluginContextPrompt,
  providerAvailability,
  toolsByProvider,
  toolCountLabel,
  type ProviderAvailability,
} from "../workspace/agentTools";
import {
  COMPUTER_USE_AGENT_ALLOW_LABEL,
  COMPUTER_USE_COMPOSER_HINT,
  agentAllowsComputerUse,
  computerUseActive,
  computerUseContextPrompt,
} from "../workspace/computerUse";
import {
  chatAfterSend,
  chatsForAgent,
  composeFirstMessage,
  conversationIdForChatKey,
  loadDefaults,
  newChatId,
  saveDefaults,
  transcriptFromCanonicalHistory,
  type AgentChat,
  type AgentDefaults,
  type AgentRecord,
} from "../workspace/agentChats";
import { agentTerminalKey } from "../workspace/activity";
import {
  interruptLine,
  setModelLine,
} from "../workspace/chatEvents";
import { respondToPermission, sendChatMessage, useChatTranscript } from "../workspace/chatStore";
import {
  agentTurnActive,
  beginAgentTurn,
  failAgentTurn,
  hydrateAgentTurn,
  useAgentTurnTranscript,
} from "../workspace/agentChat";
import { canSend, composerAction } from "../workspace/conversation";
import { relativeTime } from "../workspace/agentChats";
import { browserStore } from "../workspace/viewMode";
import { agentProvider } from "../workspace/agents";
import { agentMediaByEvent } from "../workspace/chatMedia";
import { isTauriDesktop } from "../workspace/updater";
import {
  isSessionLive,
} from "../workspace/session";
import type { RuntimeSessionsApi } from "../workspace/useRuntimeSessions";
import type {
  AgentTool,
  ComputerUseStatus,
  InstalledSkill,
  PluginsView,
  RuntimeDetection,
} from "../types";
import {
  insertSkillCommand,
  skillSuggestions,
  skillTurnMetadata,
} from "../workspace/skills";
import { AgentSetup, type AgentSetupDraft } from "../components/agent/AgentSetup";
import { ThinkingState } from "../components/agent/ThinkingState";
import { useAgentModelOptions } from "../workspace/useAgentModelOptions";

/**
 * The Agent surface: the agents you have created, each with its own chats.
 *
 * An agent is a saved way of working — a name, a CLI, default model and
 * effort — made once in the setup flow and kept in the app sidebar. Opening
 * one shows its workspace: the chats it holds in an inner rail, the
 * conversation beside them. Nothing here holds a credential; the provider
 * comes from the detector's list.
 *
 * The plugins connected on the Plugins page reach these same CLIs through one
 * MCP config at launch, so "use the higgsfield plugin…" is an ordinary message,
 * and the composer's plug menu only makes that discoverable.
 */

type AgentSection = "chats" | "memory" | "skills" | "settings";

export type { AgentSection };

const SECTION_LABELS: Readonly<Record<AgentSection, string>> = {
  chats: "Chats",
  memory: "Memory",
  skills: "Skills",
  settings: "Settings",
};

/** Composer drafts survive chat switches, the way the panes' drafts do. */
const drafts = new Map<string, string>();

function mayBeSkillInvocation(text: string): boolean {
  const trimmed = text.trimStart();
  return trimmed.startsWith("/") && !trimmed.startsWith("//");
}

const IMAGE_EXTENSIONS = new Set([
  "avif",
  "bmp",
  "gif",
  "heic",
  "jpeg",
  "jpg",
  "png",
  "svg",
  "tif",
  "tiff",
  "webp",
]);

function isImagePath(path: string): boolean {
  const cleanPath = path.split(/[?#]/, 1)[0] ?? path;
  const extension = cleanPath.slice(cleanPath.lastIndexOf(".") + 1).toLowerCase();
  return IMAGE_EXTENSIONS.has(extension);
}

function attachmentPromptLine(path: string): string {
  return `Attached image: \`${path.split("`").join("")}\``;
}

type AgentAttachment = {
  id: string;
  name: string;
  path: string;
  previewUrl: string;
};

function attachmentName(path: string): string {
  return path.split(/[\\/]/).pop() || "Attached image";
}

export interface AgentChatProps {
  runtimes: RuntimeDetection[] | null;
  runtimesLoading: boolean;
  onRefreshRuntimes: () => void;
  /** The Agent surface's own session owner. Lives above this page so its
   * sessions survive switching products and coming back. */
  runtime: RuntimeSessionsApi;
  /** The agent this workspace is for. Null only while none exists. */
  agent: AgentRecord | null;
  /** The selected project supplies project-scoped skills to this global chat. */
  projectPath?: string | null;
  /** True while the setup flow owns the page. */
  composing: boolean;
  onComposingChange: (composing: boolean) => void;
  onSetupCreate: (draft: AgentSetupDraft) => void;
  onAgentChange: (patch: Partial<AgentRecord>) => void;
  /**
   * Every chat of every agent, owned above this page: the sidebar's roster
   * and this page's rails read one list. Persisting writes the store as
   * well as the owner's state.
   */
  chats: AgentChat[];
  onChatsChange: (next: AgentChat[]) => void;
  /** Deletes one chat, with its confirmation, at the app level. */
  onDeleteChat: (chat: AgentChat) => void;
  /** The chat whose conversation is open; null is the new-chat composer. */
  activeChatId: string | null;
  onActiveChatChange: (id: string | null) => void;
  /** Which section fills the page — Chat, Memory, Skills or Settings. */
  section: AgentSection;
  onSectionChange: (section: AgentSection) => void;
  /** A Skills-page action can seed the current Agent Chat composer. */
  pendingSkillCommand?: string | null;
  onPendingSkillConsumed?: () => void;
}

/* --- the chat tabs --- */

function ChatTab({
  chat,
  live,
  current,
  onSelect,
  onDelete,
}: {
  chat: AgentChat;
  live: boolean;
  current: boolean;
  onSelect: () => void;
  onDelete: () => void;
}) {
  const tab = useRef<HTMLDivElement>(null);
  // A new chat lands at the strip's end; keep the current tab in view.
  useEffect(() => {
    if (current) {
      tab.current?.scrollIntoView({ block: "nearest", inline: "nearest" });
    }
  }, [current]);
  const detail =
    `${relativeTime(chat.updatedAt)} · ${chat.messageCount} ` +
    (chat.messageCount === 1 ? "message" : "messages");

  return (
    <div ref={tab} className="agentpg-tab" data-current={current}>
      <button
        type="button"
        role="tab"
        aria-selected={current}
        className="agentpg-tab__open"
        title={`${chat.title} · ${detail}`}
        onClick={onSelect}
      >
        <span className="agentpg-tab__lamp" data-live={live} aria-hidden="true" />
        <span className="agentpg-tab__title">{chat.title}</span>
      </button>
      <button
        type="button"
        className="agentpg-tab__close"
        title={`Close “${chat.title}”`}
        aria-label={`Close ${chat.title}`}
        onClick={(event) => {
          event.stopPropagation();
          onDelete();
        }}
      >
        <CloseIcon size={12} />
      </button>
    </div>
  );
}

/* --- the voice dictation pill --- */

function VoiceWaveformPill({
  draft,
  onDraft,
  disabled = false,
}: {
  draft: string;
  onDraft: (text: string) => void;
  disabled?: boolean;
}) {
  const [supported] = useState(voiceSupported);
  const [listening, setListening] = useState(false);
  const session = useRef<VoiceSession | null>(null);

  useEffect(
    () => () => {
      session.current?.cancel();
    },
    [],
  );

  const start = useCallback(() => {
    if (listening || disabled) return;
    const voice = webSpeechVoice();
    if (voice === null) return;
    setListening(true);
    const prefix = draft.trim();

    session.current = voice.start({
      onText: (transcribedText: string) => {
        const text = transcribedText.trim();
        if (text.length === 0) return;
        const full = prefix.length > 0 ? `${prefix} ${text}` : text;
        onDraft(full);
      },
      onError: (_message: string, _code: string | undefined) => {
        setListening(false);
        session.current = null;
      },
      onEnd: () => {
        setListening(false);
        session.current = null;
      },
    });
  }, [listening, disabled, draft, onDraft]);

  const stop = useCallback(() => {
    session.current?.stop();
    session.current = null;
    setListening(false);
  }, []);

  const toggle = () => {
    if (listening) {
      stop();
    } else {
      start();
    }
  };

  return (
    <button
      type="button"
      className={`chat-voice-pill ${listening ? "chat-voice-pill--active" : ""}`}
      onClick={toggle}
      title={
        !supported
          ? "Voice dictation is not supported in this browser"
          : listening
            ? "Stop dictation"
            : "Dictate message"
      }
      aria-label={listening ? "Stop dictation" : "Dictate message"}
      aria-pressed={listening}
      disabled={disabled}
    >
      <span className="chat-voice-pill__wave" aria-hidden="true">
        <span className="chat-voice-pill__bar bar-1" />
        <span className="chat-voice-pill__bar bar-2" />
        <span className="chat-voice-pill__bar bar-3" />
        <span className="chat-voice-pill__bar bar-4" />
        <span className="chat-voice-pill__bar bar-5" />
      </span>
    </button>
  );
}

/* --- the composer --- */

type AgentComposerProps = {
  chatKey: string;
  variant: "hero" | "docked";
  placeholder: string;
  working: boolean;
  disabledReason: string | null;
  /** Whether this adapter supports FlagForge AI's build/plan controls. */
  structured?: boolean;
  providerId: string;
  providerName: string;
  modelId: string;
  onModel: (modelId: string) => void;
  /**
   * A provider's own model list, when it reports one (OpenCode reads its
   * configured models live). Present overrides the built-in catalog options.
   */
  customModelOptions?: ReadonlyArray<ModelOption>;
  effortOptions: ReadonlyArray<EffortOption>;
  effort: string;
  onEffort: (effort: string) => void;
  autoAcceptEdits: boolean;
  onAutoAcceptEdits: (autoAccept: boolean) => void;
  mode: "build" | "plan";
  onMode: (mode: "build" | "plan") => void;
  /** The registry's per-provider standing for this agent. */
  availability: ProviderAvailability[];
  /** The real tools discovered for this agent, grouped per provider. */
  agentTools: AgentTool[];
  /** Logical skills shown as autocomplete while the first slash token is typed. */
  skills: InstalledSkill[];
  draft: string;
  onDraft: (draft: string) => void;
  onSend: (text: string) => void;
  onInterrupt: (() => void) | null;
  onHeightChange?: (height: number) => void;
  hint?: string | null;
};

function AgentComposer({
  chatKey,
  variant,
  placeholder,
  working,
  disabledReason,
  providerId,
  providerName,
  modelId,
  onModel,
  customModelOptions,
  effortOptions,
  effort,
  onEffort,
  autoAcceptEdits,
  onAutoAcceptEdits,
  mode,
  onMode,
  availability,
  agentTools,
  skills,
  draft,
  onDraft,
  onSend,
  onInterrupt,
  onHeightChange,
  hint = null,
}: AgentComposerProps) {
  const field = useRef<HTMLTextAreaElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const dragDepth = useRef(0);
  const lastDrop = useRef<{ key: string; at: number } | null>(null);
  const attachmentSequence = useRef(0);
  const [dragging, setDragging] = useState(false);
  const [attachments, setAttachments] = useState<AgentAttachment[]>([]);
  const [attachmentError, setAttachmentError] = useState<string | null>(null);
  const suggestions = useMemo(
    () => skillSuggestions(draft, providerId, 8, skills),
    [draft, providerId, skills],
  );

  const appendDroppedPaths = useCallback(
    (paths: ReadonlyArray<string>) => {
      const images = paths.filter(isImagePath);
      if (images.length === 0) {
        setDragging(false);
        setAttachmentError("Only image files can be attached here.");
        return;
      }
      const key = images.join("\u0000");
      const now = Date.now();
      if (lastDrop.current?.key === key && now - lastDrop.current.at < 250) {
        setDragging(false);
        return;
      }
      lastDrop.current = { key, at: now };
      setAttachments((current) => {
        const existingPaths = new Set(current.map((attachment) => attachment.path));
        const next = images
          .filter((path) => !existingPaths.has(path))
          .map((path) => {
            attachmentSequence.current += 1;
            return {
              id: `${path}-${attachmentSequence.current}`,
              name: attachmentName(path),
              path,
              previewUrl: isTauriDesktop() ? convertFileSrc(path) : path,
            };
          });
        return next.length > 0 ? [...current, ...next] : current;
      });
      setAttachmentError(null);
      setDragging(false);
      field.current?.focus();
    },
    [],
  );

  const attachFromPicker = useCallback(async () => {
    setAttachmentError(null);
    const source = await pickAttachment().catch(() => null);
    if (source !== null) appendDroppedPaths([source]);
  }, [appendDroppedPaths]);

  // Tauri owns OS file drops at the webview boundary. Listen there so a
  // screenshot starts highlighting the composer as soon as it enters the app,
  // before the pointer reaches the textarea.
  useEffect(() => {
    let released = false;
    let stopNativeDrop: (() => void) | undefined;

    const onNativeDrop = (event: { payload: DragDropEvent }) => {
      if (event.payload.type === "enter") {
        setDragging(event.payload.paths.some(isImagePath));
      } else if (event.payload.type === "leave") {
        setDragging(false);
      } else if (event.payload.type === "drop") {
        appendDroppedPaths(event.payload.paths);
      }
    };

    if (isTauriDesktop()) {
      void getCurrentWebview()
        .onDragDropEvent(onNativeDrop)
        .then((unlisten) => {
          if (released) unlisten();
          else stopNativeDrop = unlisten;
        })
        .catch(() => {
          // Browser previews use the DOM fallback below.
        });
    }

    const fileTransfer = (event: DragEvent) => {
      const transfer = event.dataTransfer;
      return transfer !== null && transfer.types.includes("Files")
        ? transfer
        : null;
    };
    const onDragEnter = (event: DragEvent) => {
      if (fileTransfer(event) === null) return;
      event.preventDefault();
      dragDepth.current += 1;
      setDragging(true);
    };
    const onDragLeave = (event: DragEvent) => {
      if (fileTransfer(event) === null) return;
      event.preventDefault();
      dragDepth.current = Math.max(0, dragDepth.current - 1);
      if (dragDepth.current === 0) setDragging(false);
    };
    const onDragOver = (event: DragEvent) => {
      const transfer = fileTransfer(event);
      if (transfer === null) return;
      event.preventDefault();
      transfer.dropEffect = "copy";
    };
    const onDrop = (event: DragEvent) => {
      if (fileTransfer(event) === null) return;
      event.preventDefault();
      event.stopPropagation();
      dragDepth.current = 0;
      const paths = Array.from(event.dataTransfer?.files ?? [])
        .map((file) => (file as File & { path?: string }).path)
        .filter((path): path is string => path !== undefined && path.length > 0);
      if (paths.length > 0) {
        appendDroppedPaths(paths);
      } else {
        setDragging(false);
        setAttachmentError(
          "This browser did not expose the image path. Use the FlagForge AI desktop app to attach it.",
        );
      }
    };

    document.addEventListener("dragenter", onDragEnter, true);
    document.addEventListener("dragleave", onDragLeave, true);
    document.addEventListener("dragover", onDragOver, true);
    document.addEventListener("drop", onDrop, true);
    return () => {
      released = true;
      stopNativeDrop?.();
      document.removeEventListener("dragenter", onDragEnter, true);
      document.removeEventListener("dragleave", onDragLeave, true);
      document.removeEventListener("dragover", onDragOver, true);
      document.removeEventListener("drop", onDrop, true);
    };
  }, [appendDroppedPaths]);

  // A picker that stays open after the user clicks elsewhere reads as a stuck
  // UI: any pointer-down outside an open picker closes it, and opening one
  // picker closes whatever was open beside it.
  useEffect(() => {
    const onPointerDown = (event: PointerEvent) => {
      const box = root.current;
      if (box === null) return;
      const target = event.target instanceof Node ? event.target : null;
      const open = box.querySelectorAll<HTMLDetailsElement>(
        "details.chat-pick[open]",
      );
      for (const details of Array.from(open)) {
        if (target !== null && details.contains(target)) continue;
        details.removeAttribute("open");
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, []);
  const modelOptions = modelOptionsForProvider(providerId, customModelOptions);

  useEffect(() => {
    const box = field.current;
    if (box === null) return;
    box.style.height = "auto";
    box.style.height = `${Math.min(box.scrollHeight, 200)}px`;
  }, [draft]);

  useEffect(() => {
    if (onHeightChange === undefined) return;
    const box = root.current;
    if (box === null) return;

    const reportHeight = () => {
      onHeightChange(Math.ceil(box.getBoundingClientRect().height));
    };
    reportHeight();

    if (typeof ResizeObserver === "undefined") {
      window.addEventListener("resize", reportHeight);
      return () => window.removeEventListener("resize", reportHeight);
    }

    const observer = new ResizeObserver(reportHeight);
    observer.observe(box);
    return () => observer.disconnect();
  }, [onHeightChange]);

  const ready = disabledReason === null;
  const sendable = ready && (canSend(draft, false) || attachments.length > 0);
  const submit = () => {
    const text = [
      draft.trim(),
      ...attachments.map((attachment) => attachmentPromptLine(attachment.path)),
    ]
      .filter((part) => part.length > 0)
      .join("\n\n");
    if (!ready || text.length === 0) return;
    onSend(text);
    onDraft("");
    setAttachments([]);
  };

  // The providers this agent can act through, per the registry — connected
  // providers only, each marked with whether it is actually available to this
  // runtime and how many real tools it offers. An expired provider stays
  // visible with its reason, so a person knows why it cannot be mentioned.
  const toolsGrouped = toolsByProvider(agentTools);
  const providerRows = availability.map((standing) => ({
    ...standing,
    toolCount: toolsGrouped.get(standing.providerId)?.length ?? 0,
  }));

  const closePick = (element: HTMLElement) =>
    element.closest("details")?.removeAttribute("open");

  const currentModelOption = modelOptions.find((option) => option.id === modelId);
  // The pill names the model doing the work — the chosen model, or the
  // provider's own default when the chat follows the CLI's choice. The
  // panel still offers "Default" as the CLI's choice, the way Codex does.
  const modelDisplayName =
    currentModelOption === undefined || currentModelOption.id === ""
      ? providerId === "codex-cli"
        ? "Codex default"
        : providerId === "claude-code"
          ? "Claude default"
          : "Default"
      : currentModelOption.label;

  return (
    <div
      className="chat-composer"
      data-variant={variant}
      data-dragging={dragging}
      ref={root}
    >
      {dragging ? (
        <div className="chat-composer__dropzone" role="status" aria-live="polite">
          <AttachIcon size={18} />
          <span>Drop files to attach</span>
        </div>
      ) : null}
      {suggestions.length > 0 ? (
        <div className="chat-composer__skill-suggestions" role="listbox" aria-label="Skill suggestions">
          {suggestions.map((skill) => (
            <button
              key={skill.id}
              type="button"
              role="option"
              className="chat-composer__skill-suggestion"
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => {
                onDraft(insertSkillCommand(draft, skill));
                field.current?.focus();
              }}
            >
              <span>{skill.slashCommand}</span>
              <small>{skill.name}</small>
            </button>
          ))}
        </div>
      ) : null}
      {attachments.length > 0 ? (
        <div className="chat-composer__attachments" aria-label="Attached images">
          {attachments.map((attachment) => (
            <div className="chat-composer__attachment" key={attachment.id}>
              <img
                className="chat-composer__attachment-image"
                src={attachment.previewUrl}
                alt={attachment.name}
                draggable={false}
              />
              <span className="chat-composer__attachment-name" title={attachment.name}>
                {attachment.name}
              </span>
              <button
                type="button"
                className="chat-composer__attachment-remove"
                aria-label={`Remove ${attachment.name}`}
                title="Remove attachment"
                onClick={() =>
                  setAttachments((current) =>
                    current.filter((item) => item.id !== attachment.id),
                  )
                }
              >
                <CloseIcon size={13} />
              </button>
            </div>
          ))}
        </div>
      ) : null}
      <textarea
        ref={field}
        className="chat-composer__input"
        rows={variant === "hero" ? 2 : 1}
        value={draft}
        placeholder={placeholder}
        aria-label={placeholder}
        onChange={(event) => onDraft(event.currentTarget.value)}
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
        <ModelEffortPicker
          providerId={providerId}
          modelId={modelId}
          modelOptions={modelOptions}
          onModel={onModel}
          effort={effort}
          effortOptions={effortOptions}
          onEffort={onEffort}
          modelLabel={modelDisplayName}
          modelName={modelDisplayName}
          staticTitle={`${providerName} uses its configured model`}
          placement={variant === "hero" ? "down" : "up"}
        />

        <details className="chat-pick">
          <summary
            className="chat-pick__face chat-pick__face--auto-accept"
            title={
              autoAcceptEdits
                ? "Auto-accept edits: automatically applies file edits"
                : "Ask for approval: asks before applying edits"
            }
          >
            <SlashIcon size={13} />
            <span className="chat-pick__label">
              {autoAcceptEdits ? "Auto-accept edits" : "Ask for approval"}
            </span>
            <ChevronIcon size={12} />
          </summary>
          <div className="chat-pick__list">
            <button
              type="button"
              data-selected={autoAcceptEdits}
              onClick={(click) => {
                onAutoAcceptEdits(true);
                closePick(click.currentTarget);
              }}
            >
              <CheckIcon
                size={13}
                style={{ opacity: autoAcceptEdits ? 1 : 0 }}
              />
              <span>Auto-accept edits</span>
              <span className="chat-pick__meta">
                Apply code edits automatically
              </span>
            </button>
            <button
              type="button"
              data-selected={!autoAcceptEdits}
              onClick={(click) => {
                onAutoAcceptEdits(false);
                closePick(click.currentTarget);
              }}
            >
              <CheckIcon
                size={13}
                style={{ opacity: !autoAcceptEdits ? 1 : 0 }}
              />
              <span>Ask for approval</span>
              <span className="chat-pick__meta">
                Require confirmation for changes
              </span>
            </button>
          </div>
        </details>

        <details className="chat-pick">
          <summary
            className="chat-pick__face chat-pick__face--mode"
            title={
              mode === "build"
                ? "Build mode: implements changes directly"
                : "Plan mode: creates plans and analyzes before modifying"
            }
          >
            {mode === "build" ? (
              <HammerIcon size={15} />
            ) : (
              <CompassIcon size={15} />
            )}
            <span className="chat-pick__label">
              {mode === "build" ? "Build" : "Plan"}
            </span>
            <ChevronIcon size={12} />
          </summary>
          <div className="chat-pick__list">
            <button
              type="button"
              data-selected={mode === "build"}
              onClick={(click) => {
                onMode("build");
                closePick(click.currentTarget);
              }}
            >
              <HammerIcon size={14} />
              <span>Build</span>
              <span className="chat-pick__meta">
                Execute code changes and build solutions
              </span>
            </button>
            <button
              type="button"
              data-selected={mode === "plan"}
              onClick={(click) => {
                onMode("plan");
                closePick(click.currentTarget);
              }}
            >
              <CompassIcon size={14} />
              <span>Plan</span>
              <span className="chat-pick__meta">
                Research and outline steps before building
              </span>
            </button>
          </div>
        </details>

        {providerRows.length > 0 ? (
          <details className="chat-pick">
            <summary
              className="chat-pick__face"
              title="Mention a connected plugin — the agent acts through it"
            >
              <PlugIcon size={13} />
              <span>Plugins</span>
              <ChevronIcon size={12} />
            </summary>
            <div className="chat-pick__list">
              {providerRows.map((row) =>
                row.available ? (
                  <button
                    key={row.providerId}
                    type="button"
                    title={
                      row.toolCount > 0
                        ? `${row.displayName} — ${toolCountLabel(row.toolCount)}`
                        : row.displayName
                    }
                    onClick={(click) => {
                      onDraft(
                        `${draft}@${row.providerId} `.replace(/\s+@/, " @"),
                      );
                      closePick(click.currentTarget);
                      field.current?.focus();
                    }}
                  >
                    <PlugIcon size={11} />
                    {row.displayName}
                    {row.toolCount > 0 ? (
                      <span className="chat-pick__meta">
                        {toolCountLabel(row.toolCount)}
                      </span>
                    ) : null}
                  </button>
                ) : (
                  <button
                    key={row.providerId}
                    type="button"
                    disabled
                    title={row.reason ?? `${row.displayName} is unavailable.`}
                  >
                    <PlugIcon size={11} />
                    {row.displayName}
                    <span className="chat-pick__meta">unavailable</span>
                  </button>
                ),
              )}
            </div>
          </details>
        ) : null}

        <span className="chat-composer__spacer" />

        <div className="chat-composer__actions">
          <button
            type="button"
            className="chat-attach"
            title="Attach an image"
            aria-label="Attach an image"
            disabled={!ready}
            onClick={() => void attachFromPicker()}
          >
            <AttachIcon size={15} />
          </button>
          <VoiceWaveformPill draft={draft} onDraft={onDraft} disabled={!ready} />

          {working && onInterrupt !== null ? (
            <button
              type="button"
              className="chat-stop"
              title="Interrupt the response"
              aria-label="Interrupt the response"
              onClick={onInterrupt}
            >
              <StopIcon size={14} />
            </button>
          ) : null}
          <button
            type="button"
            className="chat-send"
            disabled={!sendable}
            title={disabledReason ?? `Send (Enter) · ${chatKey}`}
            aria-label="Send"
            onClick={submit}
          >
            <ArrowUpIcon size={15} />
          </button>
        </div>
      </div>
      {attachmentError !== null ? (
        <p className="chat-composer__attachment-error" role="alert">
          {attachmentError}
        </p>
      ) : null}
      {hint ? (
        <p className="chat-composer__meta" role="status">
          {hint}
        </p>
      ) : null}
    </div>
  );
}

/* --- memory --- */

function MemorySection({
  agentName,
  memory,
  onSave,
}: {
  agentName: string;
  memory: string;
  onSave: (memory: string) => void;
}) {
  const [draft, setDraft] = useState(memory);
  const [saved, setSaved] = useState(false);
  // Another section's render must not clobber an unsaved edit.
  useEffect(() => setDraft(memory), [memory]);

  const dirty = draft !== memory;
  const commit = () => {
    if (!dirty) return;
    onSave(draft);
    setSaved(true);
    window.setTimeout(() => setSaved(false), 1500);
  };
  const lineCount = draft.trim().length === 0 ? 0 : draft.trim().split("\n").length;

  return (
    <div className="agentpg-pane agentpg-pane--memory">
      <header className="agentpg-pane__head">
        <div>
          <span className="agentpg-pane__kicker">
            <SparkIcon size={13} />
            {agentName}
          </span>
          <h2>Memory</h2>
          <p>
            Give {agentName} preferences and context to carry into every new
            conversation. Existing chats keep the memory they started with.
          </p>
        </div>
        <span
          className="agentpg-save-state"
          data-state={saved ? "saved" : dirty ? "dirty" : "idle"}
          aria-live="polite"
        >
          {saved ? "Saved" : dirty ? "Unsaved changes" : "Up to date"}
        </span>
      </header>

      <section className="agentpg-memory-card" aria-labelledby="agent-memory-label">
        <div className="agentpg-memory-card__head">
          <label id="agent-memory-label" htmlFor="agent-memory">
            Standing instructions
          </label>
          <span>{draft.length.toLocaleString()} characters</span>
        </div>
        <textarea
          id="agent-memory"
          className="agentpg-memory"
          value={draft}
          rows={12}
          placeholder={"Add one instruction per line…\n\nPrefer pnpm for JavaScript projects.\nNever edit generated migration files.\nKeep explanations concise and practical."}
          onChange={(event) => {
            setDraft(event.currentTarget.value);
            setSaved(false);
          }}
          onKeyDown={(event) => {
            if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
              event.preventDefault();
              commit();
            }
            if (event.key === "Escape" && dirty) {
              event.preventDefault();
              setDraft(memory);
            }
          }}
        />
        <footer className="agentpg-pane__foot">
          <span className="agentpg-pane__hint">
            {lineCount === 0
              ? "No memory yet — new chats use the agent's role brief only."
              : `${lineCount} ${lineCount === 1 ? "instruction" : "instructions"} · press ⌘↵ to save`}
          </span>
          <div className="agentpg-pane__actions">
            <button
              type="button"
              className="agentpg-save agentpg-save--quiet"
              onClick={() => setDraft(memory)}
              disabled={!dirty}
            >
              Revert
            </button>
            <button
              type="button"
              className="agentpg-save agentpg-save--primary"
              onClick={commit}
              disabled={!dirty}
            >
              {saved ? <CheckIcon size={13} /> : null}
              {saved ? "Saved" : "Save memory"}
            </button>
          </div>
        </footer>
      </section>

      <div className="agentpg-context-note">
        <SparkIcon size={14} />
        <p>
          Memory belongs only to <strong>{agentName}</strong>. It is added when a
          conversation begins and never changes an existing chat retroactively.
        </p>
      </div>
    </div>
  );
}

/* --- skills --- */

function SkillsSection({
  skills,
  loading,
  error,
  onRefresh,
  onInsert,
}: {
  skills: InstalledSkill[];
  loading: boolean;
  error: string | null;
  onRefresh: () => void;
  onInsert: (command: string) => void;
}) {
  return (
    <div className="agentpg-pane">
      <header className="agentpg-pane__head">
        <div>
          <h2>Skills</h2>
          <p>
            Everything installed across your CLIs. Inserting one drops its slash
            command into the current chat's composer.
          </p>
        </div>
        <button
          type="button"
          className="agentpg-save"
          onClick={onRefresh}
          disabled={loading}
        >
          <RefreshIcon size={13} />
          Refresh
        </button>
      </header>
      {error !== null ? (
        <p className="agentpg-pane__error" role="alert">
          <AlertIcon size={14} />
          {error}
        </p>
      ) : loading ? (
        <p className="agentpg-pane__hint">Scanning local skill folders…</p>
      ) : skills.length === 0 ? (
        <p className="agentpg-pane__hint">
          No installed skills found. Install a SKILL.md in a supported CLI
          skills folder and refresh.
        </p>
      ) : (
        <div className="agentpg-skills">
          {skills.map((skill) => (
            <button
              key={skill.id}
              type="button"
              className="agentpg-skill"
              title={`Insert ${skill.slashCommand} into the current chat`}
              onClick={() => onInsert(skill.slashCommand)}
            >
              <span className="agentpg-skill__name">{skill.name}</span>
              <span className="agentpg-skill__desc">{skill.description}</span>
            <span className="agentpg-skill__meta">
              {skill.slashCommand} · {skill.availability.filter((entry) => entry.usable).length} targets
            </span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

/* --- settings --- */

type AgentSettingsDraft = Pick<
  AgentRecord,
  "name" | "providerId" | "modelId" | "effort" | "brief"
>;

function settingsDraftFrom(agent: AgentRecord): AgentSettingsDraft {
  return {
    name: agent.name,
    providerId: agent.providerId,
    modelId: agent.modelId,
    effort: agent.effort,
    brief: agent.brief ?? "",
  };
}

function SettingsSection({
  providers,
  agent,
  onAgentChange,
  runtimesLoading,
  onRefreshRuntimes,
  computerUse,
}: {
  providers: RuntimeDetection[];
  agent: AgentRecord;
  onAgentChange: (patch: Partial<AgentRecord>) => void;
  runtimesLoading: boolean;
  onRefreshRuntimes: () => void;
  computerUse: ComputerUseStatus | null;
}) {
  const [draft, setDraft] = useState<AgentSettingsDraft>(() =>
    settingsDraftFrom(agent),
  );
  const [saved, setSaved] = useState(false);

  useEffect(() => {
    setDraft(settingsDraftFrom(agent));
    setSaved(false);
  }, [agent.id]);

  const { modelOptions: settingsLiveModels } = useAgentModelOptions(draft.providerId);

  // OpenCode reports its own configured models; read them when it is the
  // agent's provider so the default-model picker offers them.
  const [settingsOpencodeModels, setSettingsOpencodeModels] = useState<
    ReadonlyArray<{ id: string; label: string }> | null
  >(null);
  useEffect(() => {
    if (draft.providerId !== "opencode") {
      setSettingsOpencodeModels(null);
      return;
    }
    let stale = false;
    listOpencodeModels()
      .then((models) => {
        if (!stale) {
          setSettingsOpencodeModels(
            models.map((model) => ({ id: model.id, label: model.id })),
          );
        }
      })
      .catch(() => {
        if (!stale) setSettingsOpencodeModels([]);
      });
    return () => {
      stale = true;
    };
  }, [draft.providerId]);

  const customModelOptions =
    draft.providerId === "opencode"
      ? settingsOpencodeModels ?? []
      : settingsLiveModels;
  const modelOptions = modelOptionsForProvider(
    draft.providerId,
    customModelOptions,
  );
  const effortOptions = effortOptionsForModel(
    draft.providerId,
    draft.modelId,
    customModelOptions,
  );
  const modelSelectable = modelOptions.length > 0;
  const providerLabel =
    providers.find((entry) => entry.runtimeId === draft.providerId)?.displayName ??
    draft.providerId;
  const modelLabel =
    modelOptions.find((option) => option.id === draft.modelId)?.label ??
    (draft.modelId.length > 0 ? draft.modelId : "Provider default");
  const effortLabel =
    effortOptions.find((option) => option.id === draft.effort)?.label ??
    (draft.effort.length > 0 ? draft.effort : "Provider default");
  const dirty =
    draft.name !== agent.name ||
    draft.providerId !== agent.providerId ||
    draft.modelId !== agent.modelId ||
    draft.effort !== agent.effort ||
    (draft.brief ?? "") !== (agent.brief ?? "");
  const nameValid = draft.name.trim().length > 0;
  const reset = () => {
    setDraft(settingsDraftFrom(agent));
    setSaved(false);
  };
  const commit = () => {
    if (!dirty || !nameValid) return;
    const patch: Partial<AgentRecord> = {
      name: draft.name.trim(),
      modelId: draft.modelId,
      effort: draft.effort,
      brief: (draft.brief ?? "").trim(),
    };
    if (draft.providerId !== agent.providerId) {
      patch.providerId = draft.providerId;
    }
    onAgentChange(patch);
    setDraft((current) => ({
      ...current,
      name: current.name.trim(),
      brief: (current.brief ?? "").trim(),
    }));
    setSaved(true);
    window.setTimeout(() => setSaved(false), 1500);
  };

  return (
    <div
      className="agentpg-pane agentpg-pane--settings"
      onKeyDown={(event) => {
        if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
          event.preventDefault();
          commit();
        }
      }}
    >
      <header className="agentpg-pane__head">
        <div>
          <span className="agentpg-pane__kicker">{agent.name}</span>
          <h2>Agent settings</h2>
          <p>
            Shape this agent's identity and defaults. Changes apply to new
            conversations; existing chats keep the setup they started with.
          </p>
        </div>
        <div className="agentpg-pane__head-actions">
          <span
            className="agentpg-save-state"
            data-state={saved ? "saved" : dirty ? "dirty" : "idle"}
            aria-live="polite"
          >
            {saved ? "Changes saved" : dirty ? "Unsaved changes" : "Up to date"}
          </span>
        </div>
      </header>

      <dl className="agentpg-defaults" aria-label="New conversation defaults">
        <div>
          <dt>Provider</dt>
          <dd>{providerLabel}</dd>
        </div>
        <div>
          <dt>Model</dt>
          <dd>{modelLabel}</dd>
        </div>
        <div>
          <dt>Reasoning</dt>
          <dd>{effortLabel}</dd>
        </div>
      </dl>

      <section className="agentpg-set" aria-labelledby="agent-identity-title">
        <div className="agentpg-set__intro">
          <h3 id="agent-identity-title">Identity</h3>
          <p className="agentpg-set__note">
            The name shown in your sidebar and the role this agent keeps in mind.
          </p>
        </div>
        <div className="agentpg-fields">
          <label className="agentpg-field">
            <span>Agent name</span>
            <input
              type="text"
              value={draft.name}
              maxLength={80}
              autoComplete="off"
              aria-invalid={!nameValid}
              onChange={(event) => {
                const name = event.currentTarget.value;
                setDraft((current) => ({ ...current, name }));
                setSaved(false);
              }}
            />
            {!nameValid ? <small role="alert">Enter a name for this agent.</small> : null}
          </label>
          <label className="agentpg-field">
            <span>Role brief</span>
            <textarea
              rows={5}
              value={draft.brief ?? ""}
              maxLength={1000}
              placeholder="Describe the job, standards, and voice this agent should keep…"
              onChange={(event) => {
                const brief = event.currentTarget.value;
                setDraft((current) => ({ ...current, brief }));
                setSaved(false);
              }}
            />
            <span className="agentpg-field__meta">
              <small>Use Memory for preferences and context that evolve over time.</small>
              <small>{(draft.brief ?? "").length.toLocaleString()} / 1,000</small>
            </span>
          </label>
        </div>
      </section>

      <section className="agentpg-set" aria-labelledby="agent-provider-title">
        <div className="agentpg-set__title-row">
          <div className="agentpg-set__intro">
            <h3 id="agent-provider-title">Provider</h3>
            <p className="agentpg-set__note">
              Runs through the CLI's own sign-in. FlagForge AI never stores provider credentials.
            </p>
          </div>
          <button
            type="button"
            className="agentpg-save agentpg-save--quiet"
            onClick={onRefreshRuntimes}
            disabled={runtimesLoading}
          >
            <RefreshIcon size={13} />
            {runtimesLoading ? "Refreshing…" : "Refresh"}
          </button>
        </div>
        {providers.length === 0 ? (
          <p className="agentpg-pane__hint agentpg-set__empty" role="status">
            No chat-capable provider is available. Install or sign in to a supported CLI, then refresh.
          </p>
        ) : (
          <div className="agentpg-providers" role="radiogroup" aria-label="Agent provider">
            {providers.map((entry) => (
              <button
                key={entry.runtimeId}
                type="button"
                role="radio"
                aria-checked={draft.providerId === entry.runtimeId}
                className="agentpg-provider"
                data-selected={draft.providerId === entry.runtimeId}
                onClick={() => {
                  setDraft((current) => ({
                    ...current,
                    providerId: entry.runtimeId,
                    modelId: "",
                    effort: "",
                  }));
                  setSaved(false);
                }}
              >
                <span className="agentpg-provider__icon">
                  <AgentIcon iconKey={entry.iconKey} size={17} colored />
                </span>
                <span className="agentpg-provider__body">
                  <span className="agentpg-provider__name">{entry.displayName}</span>
                  <span
                    className="agentpg-provider__status"
                    data-ready={entry.readiness === "ready"}
                  >
                    {entry.readiness === "ready"
                      ? `Ready${entry.version ? ` · v${entry.version}` : ""} · ${entry.authenticationMethodSummary ?? "CLI sign-in"}`
                      : entry.readiness.replace(/([A-Z])/g, " $1").trim().toLowerCase()}
                  </span>
                </span>
                <span className="agentpg-provider__check" aria-hidden="true">
                  {draft.providerId === entry.runtimeId ? <CheckIcon size={14} /> : null}
                </span>
              </button>
            ))}
          </div>
        )}
      </section>

      <section className="agentpg-set" aria-labelledby="agent-defaults-title">
        <div className="agentpg-set__intro">
          <h3 id="agent-defaults-title">Conversation defaults</h3>
          <p className="agentpg-set__note">
            The model and reasoning effort selected when this agent starts a new chat.
          </p>
        </div>
        {modelSelectable ? (
          <div className="agentpg-set__row">
            <ModelEffortPicker
              variant="rows"
              placement="down"
              providerId={draft.providerId}
              modelId={draft.modelId}
              modelOptions={modelOptions}
              onModel={(modelId) => {
                const nextEfforts = effortOptionsForModel(
                  draft.providerId,
                  modelId,
                  customModelOptions,
                );
                setDraft((current) => ({
                  ...current,
                  modelId,
                  effort: nextEfforts.some((option) => option.id === current.effort)
                    ? current.effort
                    : "",
                }));
                setSaved(false);
              }}
              effort={draft.effort}
              effortOptions={effortOptions}
              onEffort={(effort) => {
                setDraft((current) => ({ ...current, effort }));
                setSaved(false);
              }}
              modelLabel={modelLabel}
            />
          </div>
        ) : draft.providerId === "opencode" ? (
          <p className="agentpg-pane__hint agentpg-set__empty">
            {settingsOpencodeModels === null
              ? "Reading the models OpenCode has configured…"
              : "OpenCode reported no models. It will use its own configured default."}
          </p>
        ) : (
          <p className="agentpg-pane__hint agentpg-set__empty">
            This provider uses its configured default model for native chat.
          </p>
        )}
      </section>

      <section className="agentpg-set" aria-labelledby="agent-computer-use-title">
        <div className="agentpg-set__intro">
          <h3 id="agent-computer-use-title">Computer use</h3>
          <p className="agentpg-set__note">
            {computerUse?.enabled
              ? "This agent may operate the Mac when computer use is ready."
              : "Turn on Computer Use in Settings before this agent can operate the Mac."}
          </p>
        </div>
        <label className="agentpg-check">
          <input
            type="checkbox"
            checked={agent.computerUse !== false}
            disabled={computerUse?.enabled !== true}
            onChange={(event) =>
              onAgentChange({ computerUse: event.currentTarget.checked })
            }
          />
          <span>{COMPUTER_USE_AGENT_ALLOW_LABEL}</span>
        </label>
      </section>

      <footer className="agentpg-settings-foot">
        <span>
          {dirty ? "Changes apply to new conversations." : "All agent settings are saved locally."}
        </span>
        <div className="agentpg-settings-foot__actions">
          <button
            type="button"
            className="agentpg-save agentpg-save--quiet"
            onClick={reset}
            disabled={!dirty}
          >
            Revert
          </button>
          <button
            type="button"
            className="agentpg-save agentpg-save--primary"
            onClick={commit}
            disabled={!dirty || !nameValid}
            title="Save changes (⌘↵)"
          >
            {saved ? <CheckIcon size={13} /> : null}
            {saved ? "Saved" : "Save changes"}
          </button>
        </div>
      </footer>
    </div>
  );
}

/* --- the page --- */

export function AgentChat({
  runtimes,
  runtimesLoading,
  onRefreshRuntimes,
  runtime,
  agent,
  projectPath = null,
  composing,
  onComposingChange,
  onSetupCreate,
  onAgentChange,
  chats,
  onChatsChange,
  onDeleteChat,
  activeChatId,
  onActiveChatChange,
  section,
  onSectionChange,
  pendingSkillCommand = null,
  onPendingSkillConsumed,
}: AgentChatProps) {
  const store = browserStore();
  const memory = agent?.memory ?? "";
  const activeId = activeChatId;
  const [defaults, setDefaults] = useState<AgentDefaults>(() =>
    loadDefaults(store),
  );
  const [plugins, setPlugins] = useState<PluginsView | null>(null);
  /** The registry's per-provider standing for this agent, and the real tools
   * each one offers once discovered. Both are metadata — never a credential. */
  const [availability, setAvailability] = useState<ProviderAvailability[]>([]);
  /** The native launch planner's exact MCP servers for this runtime. */
  const [injectedPluginIds, setInjectedPluginIds] = useState<string[] | null>(null);
  const [agentTools, setAgentTools] = useState<AgentTool[]>([]);
  const [, setToolsLoading] = useState(false);
  const [, setToolsError] = useState<string | null>(null);
  const [skills, setSkills] = useState<InstalledSkill[]>([]);
  const [skillsLoading, setSkillsLoading] = useState(true);
  const [skillsError, setSkillsError] = useState<string | null>(null);
  const [skillError, setSkillError] = useState<string | null>(null);
  const [, bumpDraft] = useState(0);
  const [mode, setMode] = useState<"build" | "plan">("build");
  const [autoAcceptEdits, setAutoAcceptEdits] = useState(true);
  const [computerUse, setComputerUse] = useState<ComputerUseStatus | null>(null);

  /** The chats this agent keeps, newest first: the inner rail's list. */
  const agentChats = useMemo(
    () => (agent === null ? [] : chatsForAgent(chats, agent.id)),
    [agent, chats],
  );

  // Agent Mode is always FlagForge AI's chat UI. Providers appear only after a
  // native structured adapter exists; terminal-only CLIs stay in Terminal.
  const providers = useMemo(() => {
    const detected = runtimes ?? [];
    return detected.filter(agentProvider);
  }, [runtimes]);

  const activeChat = chats.find((chat) => chat.id === activeId) ?? null;

  // The agent's own choice leads; the saved defaults only fill the gap when
  // no agent is on screen. A chat keeps whatever it was started with.
  const providerId = useMemo(() => {
    if (agent !== null) return agent.providerId;
    if (activeChat !== null) return activeChat.providerId;
    const wanted = defaults.providerId;
    if (wanted !== null && wanted !== undefined && providers.some((entry) => entry.runtimeId === wanted)) {
      return wanted;
    }
    const preferred =
      providers.find((entry) => entry.runtimeId === STRUCTURED_RUNTIME) ??
      providers[0];
    return preferred?.runtimeId ?? STRUCTURED_RUNTIME;
  }, [activeChat, agent, defaults.providerId, providers]);

  const provider = providers.find((entry) => entry.runtimeId === providerId);
  const { modelOptions: liveAgentModels } = useAgentModelOptions(providerId);
  // All providers offered here have structured chat. Claude holds one pipe
  // session; Codex and OpenCode run one documented headless process per turn.
  const turnMode = providerId === "codex-cli" || providerId === "opencode";
  const surfaceKey = agentTerminalKey(activeChat?.id ?? "draft", true);
  const session = turnMode ? null : runtime.byTerminal[surfaceKey] ?? null;
  const live = session !== null && isSessionLive(session.status);
  const structuredSession = session !== null && session.transport === "pipes";
  const starting = !turnMode && runtime.starting[surfaceKey] === true;
  const startError = turnMode ? null : runtime.errors[surfaceKey] ?? null;

  const savedTranscript = useMemo(
    () =>
      activeChat?.transcript === undefined
        ? undefined
        : { ...activeChat.transcript, working: false },
    [activeChat?.transcript],
  );
  const transcript = useChatTranscript(
    session?.id ?? null,
    runtime.subscribeOutput,
    savedTranscript,
  );

  /* --- persistence helpers --- */

  const persistChats = onChatsChange;
  const patchChat = useCallback(
    (id: string, change: (chat: AgentChat) => AgentChat) => {
      onChatsChange(chats.map((chat) => (chat.id === id ? change(chat) : chat)));
    },
    [chats, onChatsChange],
  );

  const selectChat = onActiveChatChange;
  const newChat = useCallback(() => selectChat(null), [selectChat]);

  const applyDefaults = useCallback(
    (next: AgentDefaults) => {
      setDefaults(next);
      saveDefaults(store, next);
    },
    [store],
  );

  const applyMemory = useCallback(
    (next: string) => {
      onAgentChange({ memory: next });
    },
    [onAgentChange],
  );

  /* --- headless per-turn providers --- */

  const opencodeMode = providerId === "opencode";
  const turnTranscript = useAgentTurnTranscript(
    turnMode && activeChat !== null ? activeChat.chatKey : null,
    providerId,
    activeChat?.transcript === undefined
      ? undefined
      : {
          ...activeChat.transcript,
          working: false,
          sessionId: activeChat.sessionId,
          error: null,
        },
  );

  // Rust owns the durable user/assistant history. Reconcile it whenever a
  // canonical conversation is selected so work created or continued on mobile
  // appears here without duplicating its identity. Matching local tool cards
  // are retained as presentation detail.
  useEffect(() => {
    if (activeChat === null || !activeChat.id.startsWith("acv_")) return;
    let cancelled = false;
    void agentConversationHistory(activeChat.id)
      .then((history) => {
        if (cancelled) return;
        const projected = transcriptFromCanonicalHistory(
          history,
          activeChat.modelId || null,
          activeChat.transcript,
        );
        if (activeChat.providerId === "codex-cli" || activeChat.providerId === "opencode") {
          hydrateAgentTurn(activeChat.chatKey, activeChat.providerId, {
            ...projected,
            sessionId: history.providerSessionId,
            error: history.lastError,
          });
        }
        patchChat(activeChat.id, (current) => ({
          ...current,
          sessionId: history.providerSessionId,
          transcript: projected,
        }));
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [activeChat?.id]);

  useEffect(() => {
    if (activeChat === null) return;
    const next = turnMode ? turnTranscript : transcript;
    if ((!turnMode && session === null) || activeChat.transcript === next) return;
    patchChat(activeChat.id, (current) =>
      current.transcript === next ? current : { ...current, transcript: next },
    );
  }, [activeChat, patchChat, session, transcript, turnMode, turnTranscript]);
  const [opencodeModels, setOpencodeModels] = useState<OpencodeModel[] | null>(null);
  useEffect(() => {
    if (!opencodeMode) return;
    let stale = false;
    listOpencodeModels()
      .then((models) => {
        if (!stale) setOpencodeModels(models);
      })
      .catch(() => {
        if (!stale) setOpencodeModels([]);
      });
    return () => {
      stale = true;
    };
  }, [opencodeMode]);

  // The picker's options, in the shape the composer reads. The full
  // `provider/model` id is the label, because that string — not the bare
  // model name — is what OpenCode's launch flag takes.
  const opencodeModelOptions = useMemo(
    () =>
      (opencodeModels ?? []).map((model) => ({
        id: model.id,
        label: model.id,
      })),
    [opencodeModels],
  );
  const customProviderModelOptions = opencodeMode
    ? opencodeModelOptions
    : liveAgentModels;

  // Codex and OpenCode both report a continuation id in their JSON stream.
  useEffect(() => {
    if (!turnMode || activeChat === null) return;
    const reported = turnTranscript.sessionId;
    if (reported === null || activeChat.sessionId === reported) return;
    patchChat(activeChat.id, (current) => ({ ...current, sessionId: reported }));
  }, [turnMode, activeChat, turnTranscript.sessionId, patchChat]);

  /* --- plugins and skills, loaded once --- */

  const refreshPlugins = useCallback(() => {
    pluginState()
      .then(setPlugins)
      .catch(() => undefined);
  }, []);
  useEffect(refreshPlugins, [refreshPlugins]);

  const refreshComputerUse = useCallback(() => {
    computerUseStatus()
      .then(setComputerUse)
      .catch(() => undefined);
  }, []);
  useEffect(refreshComputerUse, [refreshComputerUse]);
  useEffect(() => {
    const onFocus = () => {
      if (document.visibilityState === "visible") refreshComputerUse();
    };
    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onFocus);
    const timer = window.setInterval(() => { if (!document.hidden) refreshComputerUse(); }, 4000);
    return () => {
      window.removeEventListener("focus", onFocus);
      document.removeEventListener("visibilitychange", onFocus);
      window.clearInterval(timer);
    };
  }, [refreshComputerUse]);
  useEffect(() => {
    const refresh = () => {
      if (document.visibilityState === "visible") refreshPlugins();
    };
    window.addEventListener("focus", refresh);
    document.addEventListener("visibilitychange", refresh);
    return () => {
      window.removeEventListener("focus", refresh);
      document.removeEventListener("visibilitychange", refresh);
    };
  }, [refreshPlugins]);

  // Ask the same native launch planner that starts the provider process which
  // plugin servers actually made it into this runtime's MCP configuration.
  useEffect(() => {
    let stale = false;
    setInjectedPluginIds(null);
    agentPluginIds(providerId)
      .then((ids) => {
        if (!stale) setInjectedPluginIds(ids);
      })
      .catch(() => {
        if (!stale) setInjectedPluginIds([]);
      });
    return () => {
      stale = true;
    };
  }, [plugins, providerId]);

  const refreshSkills = useCallback(() => {
    setSkillsLoading(true);
    setSkillsError(null);
    listInstalledSkills(projectPath)
      .then(setSkills)
      .catch((cause: unknown) => setSkillsError(errorMessage(cause)))
      .finally(() => setSkillsLoading(false));
  }, [projectPath]);
  useEffect(() => {
    // The catalog powers composer autocomplete as well as the Skills section,
    // so load it when Agent Chat mounts instead of requiring a detour through
    // the secondary section first.
    refreshSkills();
  }, [refreshSkills]);

  /* --- the tool registry, derived from real connection state --- */

  // The registry's per-provider standing for this agent. Refreshed whenever
  // the plugin machine or the chosen runtime changes, so a disconnect or a
  // reassignment is reflected without a manual reload.
  useEffect(() => {
    if (plugins === null) return;
    let stale = false;
    agentToolStatuses(providerId)
      .then((statuses) => {
        if (!stale) setAvailability(providerAvailability(plugins, statuses));
      })
      .catch(() => {
        if (!stale) setAvailability(providerAvailability(plugins, []));
      });
    return () => {
      stale = true;
    };
  }, [plugins, providerId]);

  // Discovers the real tools this agent may call. Network calls, so it runs
  // when the machine or runtime changes and can be re-run by hand.
  const refreshTools = useCallback(() => {
    setToolsLoading(true);
    setToolsError(null);
    availableAgentTools(providerId)
      .then(setAgentTools)
      .catch((cause: unknown) => {
        setAgentTools([]);
        setToolsError(errorMessage(cause));
      })
      .finally(() => setToolsLoading(false));
  }, [providerId]);
  useEffect(() => {
    if (plugins === null) return;
    refreshTools();
  }, [plugins, refreshTools]);

  /* --- sending --- */

  const draftKey = activeChat?.id ?? "draft";
  const draft = drafts.get(draftKey) ?? "";
  const setDraft = useCallback(
    (value: string) => {
      drafts.set(draftKey, value);
      bumpDraft((current) => current + 1);
    },
    [draftKey],
  );

  useEffect(() => {
    if (pendingSkillCommand === null || pendingSkillCommand.trim().length === 0) {
      return;
    }
    drafts.set(draftKey, `${pendingSkillCommand.trim()} `);
    bumpDraft((current) => current + 1);
    onPendingSkillConsumed?.();
  }, [draftKey, onPendingSkillConsumed, pendingSkillCommand]);

  const send = useCallback(
    async (rawText: string) => {
      const text = rawText.trim();
      if (!canSend(text, false)) return;

      setSkillError(null);
      let resolution: Awaited<ReturnType<typeof resolveSkillInvocation>>;
      if (mayBeSkillInvocation(text)) {
        try {
          resolution = await resolveSkillInvocation(
            providerId,
            text,
            projectPath,
            // Agent Chat sessions intentionally run in an app-private cwd, so
            // a project-local skill cannot be handed back as a native command
            // that the provider will never discover in that session.
            true,
          );
        } catch (cause: unknown) {
          setSkillError(errorMessage(cause));
          drafts.set(draftKey, rawText);
          bumpDraft((current) => current + 1);
          return;
        }
      } else {
        // Ordinary prose must not wait for skill discovery or runtime
        // detection. Those are optional command metadata, not a prerequisite
        // for sending a chat message.
        resolution = {
          status: "notSkill",
          displayText: text,
          providerText: text,
        };
      }
      if (resolution.status === "ambiguous" || resolution.status === "invalid") {
        setSkillError(resolution.message);
        drafts.set(draftKey, rawText);
        bumpDraft((current) => current + 1);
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

      // Refresh immediately before launch as well as on focus, but never make
      // the send wait for optional plugin/keychain work. The native launch
      // planner is authoritative for the actual MCP configuration; this
      // refresh only keeps the next prompt's explanatory context current.
      void Promise.all([
        pluginState().catch(() => null),
        agentPluginIds(providerId).catch(() => null),
      ]).then(([, refreshedIds]) => {
        if (refreshedIds !== null) setInjectedPluginIds(refreshedIds);
      });
      const pluginContext = pluginContextPrompt(
        plugins,
        injectedPluginIds,
      );
      const computerContext =
        agent?.computerUse === false
          ? ""
          : computerUseContextPrompt(computerUse);
      const experimentSkill = agent?.personaId === "flagsmith"
        ? skills.find((item) => item.slashCommand === "/flagsmith-experiment")
            ?.installations.find((installation) => installation.providerId === "proofstack")
        : undefined;
      const experimentContext = experimentSkill
        ? `For a Flagsmith experiment request, read SKILL.md in the bundled skill directory ${JSON.stringify(experimentSkill.sourcePath)} and run its scripts with the selected project as the working directory.`
        : "";
      const extraContext = [pluginContext, computerContext, experimentContext]
        .filter((part) => part.length > 0)
        .join("\n\n");
      const chat = chats.find((entry) => entry.id === activeId) ?? null;
      const chatKey = chat?.chatKey ?? newChatId();
      const conversationId = chat?.id ?? conversationIdForChatKey(chatKey);
      const key = agentTerminalKey(conversationId, true);
      const existing = runtime.byTerminal[key] ?? null;
      const existingLive = existing !== null && isSessionLive(existing.status);

      // The turn is recorded before the process exists: a slow start must not
      // lose the words that caused it. A new chat is stamped with the agent
      // it was started under, so it lands in that agent's rail.
      const sameProvider = chat?.providerId === providerId;
      // The saved defaults belong to the provider they were saved under; a
      // Claude model must not leak into an OpenCode launch or vice versa.
      const defaultsMatch = defaults.providerId === providerId;
      const fallbackModel = defaultsMatch ? defaults.modelId : "";
      const fallbackEffort = defaultsMatch ? defaults.effort : "";
      const chatModel = sameProvider ? chat?.modelId ?? agent?.modelId ?? fallbackModel : agent?.modelId ?? fallbackModel;
      const configuredEffort = sameProvider ? chat?.effort ?? agent?.effort ?? fallbackEffort : agent?.effort ?? fallbackEffort;
      const chatEffort =
        effortOptionsForModel(
          providerId,
          chatModel,
          customProviderModelOptions,
        ).length > 0
          ? configuredEffort
          : "";
      const updated = chatAfterSend(
        chat,
        chatKey,
        providerId,
        chatModel,
        chatEffort,
        displayText,
        Date.now(),
        agent?.id ?? "",
      );
      persistChats(
        [updated, ...chats.filter((entry) => entry.id !== updated.id)],
      );
      selectChat(updated.id);
      drafts.delete(draftKey);

      // Codex and OpenCode are one headless process per turn. Their JSONL is
      // parsed into this native transcript and their session id resumes the
      // next process; no provider TUI is ever mounted.
      if (turnMode) {
        beginAgentTurn(chatKey, providerId, displayText, {
          autoAccept: autoAcceptEdits,
          mode,
          effort: chatEffort,
          model: chatModel,
          skill,
        });
        const body = composeFirstMessage(
          [agent?.brief, memory].filter((value): value is string => Boolean(value)).join("\n"),
          providerText,
          extraContext,
        );
        agentChatTurn(
          chatKey,
          providerId,
          chatModel.length > 0 ? chatModel : null,
          chatEffort.length > 0 ? chatEffort : null,
          sameProvider ? updated.sessionId : null,
          body,
          agent?.id ?? null,
          displayText,
          skill ?? null,
          agentAllowsComputerUse(agent),
        ).catch((cause: unknown) => failAgentTurn(chatKey, errorMessage(cause)));
        return;
      }

      if (existing !== null && existingLive) {
        const providerMessage = extraContext.length > 0
          ? `${extraContext}\n\n${providerText}`
          : providerText;
        sendChatMessage(runtime, existing.id, providerMessage, updated.transcript, {
          autoAccept: autoAcceptEdits,
          mode,
          effort: chatEffort,
          model: chatModel,
          displayText,
          skill,
        });
        return;
      }

      // A fresh conversation carries the standing instructions once, clearly
      // marked, above the user's own words.
      const body = composeFirstMessage(
        [agent?.brief, memory].filter((value): value is string => Boolean(value)).join("\n"),
        providerText,
        extraContext,
      );
      const view = mode === "plan"
          ? ("chat-plan" as const)
          : ("chat-build" as const);
      const record = await runtime.start(
        key,
        providerId,
        80,
        24,
        null,
        view,
        chatModel.length > 0
          ? chatModel
          : null,
        chatEffort.length > 0 ? chatEffort : null,
        agentAllowsComputerUse(agent),
      );
      if (record === null) {
        // The start failed; the error shows why. The words go back into the
        // draft rather than vanishing.
        drafts.set(updated.id, text);
        bumpDraft((current) => current + 1);
        return;
      }
      patchChat(updated.id, (current) => ({ ...current, sessionId: record.id }));
      sendChatMessage(runtime, record.id, body, updated.transcript, {
        autoAccept: autoAcceptEdits,
        mode,
        effort: chatEffort,
        model: chatModel,
        displayText,
        skill,
      });
    },
    [
      activeId,
      agent,
      autoAcceptEdits,
      chats,
      defaults.effort,
      defaults.modelId,
      injectedPluginIds,
      memory,
      mode,
      customProviderModelOptions,
      plugins,
      computerUse,
      patchChat,
      persistChats,
      providerId,
      projectPath,
      resolveSkillInvocation,
      runtime,
      selectChat,
      skills,
      turnMode,
      draftKey,
    ],
  );

  const interrupt = useCallback(() => {
    if (session === null) return;
    runtime.sendInput(session.id, interruptLine());
    void computerUseStopSession().catch(() => undefined);
  }, [runtime, session]);

  const stopTurn = useCallback(() => {
    if (activeChat === null) return;
    void agentChatStop(activeChat.chatKey).catch(() => undefined);
    void computerUseStopSession().catch(() => undefined);
  }, [activeChat]);

  const changeModel = useCallback(
    (value: string) => {
      const effortPatch =
        effortOptionsForModel(
          providerId,
          value,
          customProviderModelOptions,
        ).length > 0
          ? {}
          : { effort: "" };
      if (activeChat === null) {
        if (agent !== null) onAgentChange({ modelId: value, ...effortPatch });
        else applyDefaults({ ...defaults, modelId: value, ...effortPatch });
        return;
      }
      patchChat(activeChat.id, (current) => ({
        ...current,
        modelId: value,
        ...effortPatch,
        // Canonical reconciliation may still be in flight after a chat is
        // created. Mark the local preference change so an older canonical
        // model cannot immediately replace the user's selection.
        updatedAt: Date.now(),
      }));
      // A live structured session takes the switch immediately, the way the
      // workspace panes do; otherwise it applies to the next session.
      if (structuredSession && live && session !== null && value.length > 0) {
        runtime.sendInput(session.id, setModelLine(value));
      }
    },
    [activeChat, agent, applyDefaults, customProviderModelOptions, defaults, live, onAgentChange, patchChat, providerId, runtime, session, structuredSession],
  );

  const changeEffort = useCallback(
    (value: string) => {
      if (activeChat === null) {
        if (agent !== null) onAgentChange({ effort: value });
        else applyDefaults({ ...defaults, effort: value });
        return;
      }
      patchChat(activeChat.id, (current) => ({
        ...current,
        effort: value,
        updatedAt: Date.now(),
      }));
    },
    [activeChat, agent, applyDefaults, defaults, onAgentChange, patchChat],
  );

  const insertIntoDraft = useCallback(
    (text: string) => {
      drafts.set(draftKey, `${draft}${draft.endsWith(" ") || draft === "" ? "" : " "}${text} `);
      bumpDraft((current) => current + 1);
      onSectionChange("chats");
    },
    [draft, draftKey, onSectionChange],
  );

  /* --- transcript chrome --- */

  // Headless turns and Claude's resident stream both produce the same event
  // shapes, so the page renders one transcript component for every provider.
  const activeTranscript: typeof transcript = turnMode ? turnTranscript : transcript;
  const generatedMedia = useMemo(
    () => agentMediaByEvent(activeTranscript.events),
    [activeTranscript.events],
  );
  const workingNow = turnMode
    ? turnTranscript.working
    : transcript.working && live;
  const scroller = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);
  const [showJump, setShowJump] = useState(false);
  const [composerClearance, setComposerClearance] = useState(144);

  const onComposerHeightChange = useCallback((height: number) => {
    setComposerClearance((current) => {
      const next = Math.ceil(height) + 28;
      return current === next ? current : next;
    });
  }, []);

  useEffect(() => {
    const box = scroller.current;
    if (box === null || !pinned.current) return;
    box.scrollTop = box.scrollHeight;
  }, [activeTranscript, composerClearance]);
  const onScroll = () => {
    const box = scroller.current;
    if (box === null) return;
    const atBottom = box.scrollHeight - box.scrollTop - box.clientHeight < 48;
    pinned.current = atBottom;
    setShowJump(!atBottom);
  };

  const providerLabel =
    session?.runtimeName ?? provider?.displayName ?? "Claude Code";

  const computerUseOn = computerUseActive(computerUse, agent);
  const composerHint = computerUseOn ? COMPUTER_USE_COMPOSER_HINT : null;

  const composerDisabledReason = turnMode
    ? turnTranscript.working
      ? "Working…"
      : provider === undefined
        ? "No coding agent is detected. Install or sign in to one from Settings."
        : null
    : session !== null && live
      ? null
      : provider === undefined
        ? "No coding agent is detected. Install or sign in to one from Settings."
        : null;

  const showEmpty =
    activeChat === null ||
    (!activeTranscript.working && activeTranscript.events.length === 0);
  const staleHistory =
    activeChat !== null &&
    activeChat.messageCount > 0 &&
    !activeTranscript.working &&
    activeTranscript.events.length === 0;

  const workingCount = agentChats.filter((chat) => {
    if (chat.providerId === "codex-cli" || chat.providerId === "opencode") {
      return agentTurnActive(chat.chatKey);
    }
    const record = runtime.byTerminal[agentTerminalKey(chat.id, true)];
    return record !== undefined && isSessionLive(record.status);
  }).length;

  const defaultsMatchProvider = defaults.providerId === providerId;
  const effectiveModel =
    (activeChat?.providerId === providerId ? activeChat.modelId : "") ||
    agent?.modelId ||
    (defaultsMatchProvider ? defaults.modelId : "");
  const effortOptions = effortOptionsForModel(
    providerId,
    effectiveModel,
    customProviderModelOptions,
  );
  const providerControls = providerId === STRUCTURED_RUNTIME;
  const effectiveEffort = effortOptions.length > 0
    ? (activeChat?.providerId === providerId ? activeChat.effort : "") ||
      agent?.effort ||
      (defaultsMatchProvider ? defaults.effort : "")
    : "";

  // The setup flow owns the page while it is open — the same contract as the
  // ProofCheck setup, reached from the sidebar's plus or its empty state.
  if (composing) {
    return (
      <AgentSetup
        runtimes={runtimes}
        onCancel={() => onComposingChange(false)}
        onCreate={(draft) => onSetupCreate(draft)}
      />
    );
  }

  // No agents exist yet: the sidebar says so, and the page offers the same
  // one action rather than an empty shell. First run is a brief, not a void:
  // what an agent is, the one button that makes one, and the three things it
  // saves you — set as a list the eye can scan rather than a paragraph.
  if (agent === null) {
    return (
      <div className="agentpg">
        <div className="agentpg__void">
          <section className="agentvoid" aria-labelledby="agentvoid-title">
            <span className="agentvoid__mark">
              <SparkIcon size={20} />
            </span>
            <p className="agentvoid__eyebrow">First run</p>
            <h1 className="agentvoid__title" id="agentvoid-title">
              No agents yet
            </h1>
            <p className="agentvoid__text">
              An agent is a saved way of working: one coding CLI, your model
              and effort defaults, and every chat it keeps.
            </p>
            <button
              type="button"
              className="agentvoid__cta"
              onClick={() => onComposingChange(true)}
            >
              <PlusIcon size={14} />
              Create Agent
            </button>
            <ul className="agentvoid__facts">
              <li>
                <TerminalIcon size={14} />
                <span>
                  <strong>One CLI.</strong> Point it at a coding CLI you
                  already have installed.
                </span>
              </li>
              <li>
                <SlidersIcon size={14} />
                <span>
                  <strong>Your defaults.</strong> Model and effort are chosen
                  once, not in every chat.
                </span>
              </li>
              <li>
                <ChatIcon size={14} />
                <span>
                  <strong>Every chat.</strong> Conversations stay filed under
                  the agent that keeps them.
                </span>
              </li>
            </ul>
          </section>
        </div>
      </div>
    );
  }

  return (
    <div className="agentpg">
      <header className="agentpg__head">
        <div className="agentpg__id">
          <span className="agentpg__mark agentpg__mark--portrait" aria-hidden="true">
            <AgentAvatar identity={agent.id} personaId={agent.personaId} size={36} />
          </span>
          <div>
            <h1>{agent.name}</h1>
            <p>Powered by {providerLabel}{projectPath ? ` · ${projectPath.split(/[\\/]/).filter(Boolean).pop()}` : ""}</p>
          </div>
        </div>
        <div className="agentpg__actions">
          <span className="agentpg__working" data-live={workingCount > 0}>
            <span aria-hidden="true" />
            {workingCount} working
          </span>
          <nav className="agentpg__tabs" aria-label="Agent sections">
            {(Object.keys(SECTION_LABELS) as AgentSection[]).map((key) => (
              <button
                key={key}
                type="button"
                data-current={section === key}
                onClick={() => onSectionChange(key)}
              >
                {SECTION_LABELS[key]}
              </button>
            ))}
          </nav>
        </div>
      </header>

      {section === "chats" ? (
        <div className="agentpg__chats">
          <div
            className="agentpg__tabstrip"
            role="tablist"
            aria-label={`Chats with ${agent.name}`}
          >
            {activeChat === null ? (
              <span className="agentpg-tab" data-current={true}>
                <span className="agentpg-tab__open agentpg-tab__open--ghost" title="Unsent new chat">
                  <span className="agentpg-tab__title">New chat</span>
                </span>
              </span>
            ) : null}
            {agentChats.map((chat) => {
              const chatKey = agentTerminalKey(chat.id, true);
              const record = runtime.byTerminal[chatKey];
              return (
                <ChatTab
                  key={chat.id}
                  chat={chat}
                  live={
                    chat.providerId === "codex-cli" || chat.providerId === "opencode"
                      ? agentTurnActive(chat.chatKey)
                      : record !== undefined && isSessionLive(record.status)
                  }
                  current={chat.id === activeId}
                  onSelect={() => selectChat(chat.id)}
                  onDelete={() => onDeleteChat(chat)}
                />
              );
            })}
            <button
              type="button"
              className="agentpg__tabnew"
              title="New chat"
              aria-label="New chat"
              onClick={newChat}
            >
              <PlusIcon size={13} />
            </button>
          </div>

          <section
            className="agentpg__convo"
            style={{ "--agent-composer-clearance": `${composerClearance}px` } as CSSProperties}
          >
            {showEmpty ? (
              <div className="chat-empty">
                <div className="chat-empty__inner">
                  <h2 className="chat-empty__title">
                    {activeChat === null
                      ? "What should we build?"
                      : activeChat.title}
                  </h2>
                  {staleHistory ? (
                    <p className="chat-notice">
                      This chat's earlier conversation is from a previous app
                      session. Send a message to continue with a fresh one.
                    </p>
                  ) : null}
                  <AgentComposer
                    chatKey={activeChat === null ? "new chat" : activeChat.id}
                    variant="hero"
                    placeholder="Ask anything…"
                    working={false}
                    disabledReason={
                      starting ? "Starting…" : composerDisabledReason
                    }
                    structured={providerControls}
                    providerId={providerId}
                    providerName={provider?.displayName ?? "Agent"}
                    modelId={effectiveModel}
                    onModel={changeModel}
                    customModelOptions={
                      customProviderModelOptions
                    }
                    effortOptions={effortOptions}
                    effort={effectiveEffort}
                    onEffort={changeEffort}
                    autoAcceptEdits={autoAcceptEdits}
                    onAutoAcceptEdits={setAutoAcceptEdits}
                    mode={mode}
                    onMode={setMode}
                    availability={availability}
                    agentTools={agentTools}
                    skills={skills}
                    draft={draft}
                    onDraft={setDraft}
                    onSend={(text) => void send(text)}
                    onInterrupt={null}
                    hint={composerHint}
                  />
                  {startError !== null ? (
                    <p className="chat-error" role="alert">
                      {startError}
                    </p>
                  ) : null}
                  {skillError !== null ? (
                    <p className="chat-error" role="alert">
                      {skillError}
                    </p>
                  ) : null}
                </div>
              </div>
            ) : (
              <>
                <div className="chat-scroll" ref={scroller} onScroll={onScroll}>
                  {activeTranscript.events.map((event, index) => {
                    switch (event.kind) {
                      case "user": {
                        const nextUser = activeTranscript.events.findIndex(
                          (next, nextIndex) => nextIndex > index && next.kind === "user",
                        );
                        const turnEvents = activeTranscript.events.slice(index + 1, nextUser < 0 ? undefined : nextUser);
                        return (
                          <Fragment key={`${activeChat?.id ?? "new"}:${event.id}`}>
                            <UserBubble event={event} />
                            <ThinkingState events={turnEvents} working={workingNow && nextUser < 0} />
                          </Fragment>
                        );
                      }
                      case "assistant": {
                        const latestResponse = !activeTranscript.events.slice(index + 1).some(
                          (next) => next.kind === "assistant" || next.kind === "user",
                        );
                        const previousUser = [...activeTranscript.events.slice(0, index)].reverse().find(
                          (previous) => previous.kind === "user",
                        );
                        const canContinue = latestResponse && !workingNow && !starting && composerDisabledReason === null;
                        return (
                          <div
                            key={`${activeChat?.id ?? "new"}:${event.id}`}
                            className="chat-assistant"
                            data-streaming={event.streaming && workingNow}
                          >
                            <div className="agent-message-identity">
                              <AgentAvatar identity={agent.id} personaId={agent.personaId} size={32} />
                              <span className="agent-message-identity__text">
                                <span className="agent-message-identity__topline">
                                  <strong className="agent-message-identity__name">{agent.name}</strong>
                                  <span className="agent-message-identity__badge">Agent</span>
                                </span>
                                <span className="agent-message-identity__meta">{providerLabel}</span>
                              </span>
                            </div>
                            <div className="chat-assistant__bubble">
                              <StreamingText
                                text={event.text}
                                streaming={event.streaming && workingNow}
                                responseKey={`${activeChat?.id ?? "new"}:${event.id}`}
                                onRetry={canContinue && previousUser ? () => void send(previousUser.text) : undefined}
                                followUps={canContinue ? ["Explain this in more detail", "What should I do next?"] : []}
                                onFollowUp={(prompt) => {
                                  setDraft(prompt);
                                  scroller.current?.parentElement?.querySelector<HTMLTextAreaElement>("textarea")?.focus();
                                }}
                              />
                              <AgentMediaGallery media={generatedMedia.get(event.id) ?? []} />
                            </div>
                          </div>
                        );
                      }
                      case "tools":
                        return (
                          <AgentMediaGallery key={event.id} media={generatedMedia.get(event.id) ?? []} />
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
                        // A malformed protocol line remains visible instead of
                        // failing silently, but terminal chrome never enters it.
                        return (
                          <pre key={event.id} className="chat-raw">
                            {event.text}
                          </pre>
                        );
                    }
                  })}
                </div>

                {startError !== null ? (
                  <p className="chat-error agentpg-starterror" role="alert">
                    {startError}
                  </p>
                ) : null}
                {skillError !== null ? (
                  <p className="chat-error agentpg-starterror" role="alert">
                    {skillError}
                  </p>
                ) : null}

                {showJump ? (
                  <button
                    type="button"
                    className="chat-jump"
                    onClick={() => {
                      const box = scroller.current;
                      if (box === null) return;
                      pinned.current = true;
                      setShowJump(false);
                      box.scrollTop = box.scrollHeight;
                    }}
                  >
                    Jump to latest
                  </button>
                ) : null}

                <AgentComposer
                  chatKey={activeChat?.id ?? ""}
                  variant="docked"
                  placeholder={
                    workingNow
                      ? "Working — send when it's done, or stop it."
                      : "Describe the next change…"
                  }
                  working={workingNow}
                  disabledReason={starting ? "Starting…" : composerDisabledReason}
                  structured={providerControls}
                  providerId={providerId}
                  providerName={provider?.displayName ?? "Agent"}
                  modelId={effectiveModel}
                  onModel={changeModel}
                  customModelOptions={
                    customProviderModelOptions
                  }
                  effortOptions={effortOptions}
                  effort={effectiveEffort}
                  onEffort={changeEffort}
                  autoAcceptEdits={autoAcceptEdits}
                  onAutoAcceptEdits={setAutoAcceptEdits}
                  mode={mode}
                  onMode={setMode}
                  availability={availability}
                  agentTools={agentTools}
                  skills={skills}
                  draft={draft}
                  onDraft={setDraft}
                  onSend={(text) => void send(text)}
                  onInterrupt={
                    turnMode
                      ? turnTranscript.working
                        ? stopTurn
                        : null
                      : structuredSession
                        ? interrupt
                        : null
                  }
                  onHeightChange={onComposerHeightChange}
                  hint={composerHint}
                />
              </>
            )}
          </section>
        </div>
      ) : section === "memory" ? (
        <MemorySection
          agentName={agent?.name ?? "This agent"}
          memory={memory}
          onSave={applyMemory}
        />
      ) : section === "skills" ? (
        <SkillsSection
          skills={skills}
          loading={skillsLoading}
          error={skillsError}
          onRefresh={refreshSkills}
          onInsert={insertIntoDraft}
        />
      ) : (
        <SettingsSection
          providers={providers}
          agent={agent!}
          onAgentChange={(patch) => {
            onAgentChange(patch);
            if (patch.providerId !== undefined) selectChat(null);
          }}
          runtimesLoading={runtimesLoading}
          onRefreshRuntimes={onRefreshRuntimes}
          computerUse={computerUse}
        />
      )}
    </div>
  );
}
