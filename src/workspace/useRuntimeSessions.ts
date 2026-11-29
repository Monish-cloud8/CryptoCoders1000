/**
 * Every runtime session FlagForge AI has open, keyed by the pane that owns it.
 *
 * There is no "active session" here. A pane looks its session up by its own
 * terminal id, and every event is matched against the session id it names
 * before it reaches anyone — so output cannot land in the wrong terminal, and a
 * pane that restarted ignores whatever its previous session is still emitting.
 *
 * Terminal bytes never enter React state: they are handed to whichever xterm
 * subscribed to that exact session id. Rust retains only bounded replay so a
 * terminal mounted after launch can reconstruct its recent scrollback.
 */

import { useCallback, useEffect, useRef, useState } from "react";
import {
  errorMessage,
  getRuntimeSession,
  listRuntimeSessions,
  onRuntimeExit,
  onRuntimeOutput,
  onRuntimeStatus,
  resizeRuntimeSession,
  runtimeSessionOutput,
  sessionCapacity,
  startRuntimeSession,
  startAgentSession,
  startWorkspaceSessions,
  stopRuntimeSession,
  stopWorkspaceSessions,
  submitRuntimeSessionPrompt,
  workspaceSessions,
  writeRuntimeSessionInput,
} from "../lib/api";
import {
  basePaneKey,
  builderTerminalKey,
  chatTerminalKey,
  isBuilderTerminalKey,
} from "./activity.ts";
import { createInputBatcher } from "./inputBatcher.ts";
import { createRuntimeOutputSubscription, type RuntimeOutputSubscription } from "./runtimeOutputSubscription.ts";
import {
  recordAgentDashboardOutput,
  rememberAgentDashboardPrompt,
} from "./agentDashboardPrompts.ts";
import {
  adoptionSupersedes,
  isSessionLive,
  patchOwnedSession,
} from "./session.ts";
import { noteChatSessionEnded } from "./chatStore.ts";
import type {
  ProjectRecord,
  RuntimeSessionRecord,
  SessionCapacity,
  SkillTurnMetadata,
  WorkspaceStartSummary,
} from "../types";

export type OutputSubscriber = (data: string) => void;

export interface RuntimeSessionsApi {
  /** The most recent session for each pane, live or finished. */
  byTerminal: Record<string, RuntimeSessionRecord>;
  starting: Record<string, boolean>;
  errors: Record<string, string | null>;
  /** Panes with a process alive right now. Counted, never guessed. */
  liveTerminalIds: string[];
  /** Application-wide live count and hard ceiling, queried from Rust. */
  capacity: SessionCapacity | null;
  busy: boolean;
  start: (
    terminalId: string,
    runtimeId: string,
    columns: number,
    rows: number,
    workspaceConfigurationId?: string | null,
    sessionView?: "terminal" | "chat-build" | "chat-plan",
    chatModel?: string | null,
    chatEffort?: string | null,
    computerUseEnabled?: boolean | null,
  ) => Promise<RuntimeSessionRecord | null>;
  stop: (terminalId: string) => Promise<void>;
  /** Stops one exact session, for callers that know which one they show. */
  stopSession: (sessionId: string) => Promise<void>;
  startWorkspace: (
    workspaceConfigurationId: string,
    columns: number,
    rows: number,
    terminalIds?: ReadonlyArray<string>,
  ) => Promise<WorkspaceStartSummary | null>;
  stopWorkspace: (workspaceConfigurationId: string) => Promise<void>;
  /** Replaces what is known with what Rust says is really running. */
  refreshWorkspace: (workspaceConfigurationId: string) => Promise<void>;
  /** Reconciles every saved workspace's pane with the native session list. */
  refreshAllWorkspaces: () => Promise<void>;
  /** Adopts a session started by another app-level workflow into this view. */
  adopt: (sessionId: string) => Promise<void>;
  sendInput: (sessionId: string, data: string) => void;
  /** A whole prompt, pasted and submitted once. Counts as a submission. */
  submitPrompt: (
    sessionId: string,
    prompt: string,
    displayText?: string,
    skill?: SkillTurnMetadata,
  ) => void;
  /** Awaits the native prompt write so handoffs can confirm delivery. */
  submitPromptAndWait: (
    sessionId: string,
    prompt: string,
    displayText?: string,
    skill?: SkillTurnMetadata,
  ) => Promise<void>;
  /** Records a prompt submitted through a terminal's normal line editor. */
  rememberSubmittedPrompt: (sessionId: string, prompt: string) => void;
  /** The latest prompt submitted to this session, or null if it has none. */
  lastSubmittedPrompt: (sessionId: string) => string | null;
  /**
   * When the user last submitted something to this session, or null if they
   * never have. What tells "the agent answered you" apart from "a CLI painted
   * its banner and is sitting at an empty composer".
   */
  lastSubmittedAt: (sessionId: string) => number | null;
  resize: (sessionId: string, columns: number, rows: number) => void;
  subscribeOutput: (
    sessionId: string,
    subscriber: OutputSubscriber,
  ) => () => void;
  clearError: (terminalId: string) => void;
}

function terminalKey(record: RuntimeSessionRecord): string {
  // A saved workspace's pane owns its session by terminal id, which is unique
  // per workspace. The plain Builder pane has none, so it is keyed by project —
  // otherwise two projects would share one entry. A chat companion lives under
  // the pane's derived chat key, so both surfaces coexist.
  const base =
    record.terminalConfigurationId ?? builderTerminalKey(record.projectId);
  return record.transport === "pipes" ? chatTerminalKey(base) : base;
}

export function useRuntimeSessions(
  project: ProjectRecord | null,
): RuntimeSessionsApi {
  const [byTerminal, setByTerminal] = useState<
    Record<string, RuntimeSessionRecord>
  >({});
  const [starting, setStarting] = useState<Record<string, boolean>>({});
  const [errors, setErrors] = useState<Record<string, string | null>>({});
  const [busy, setBusy] = useState(false);
  const [capacity, setCapacity] = useState<SessionCapacity | null>(null);
  const sessionRecords = useRef(byTerminal);
  sessionRecords.current = byTerminal;

  // Subscribers keyed by session id, so delivery is a lookup rather than a
  // broadcast. A pane can only ever receive the stream it asked for.
  const subscribers = useRef(new Map<string, Set<RuntimeOutputSubscription>>());
  // Session id to pane, so a status or exit event updates the right entry
  // without searching React state from inside a listener.
  const owners = useRef(new Map<string, string>());

  const remember = useCallback((record: RuntimeSessionRecord) => {
    owners.current.set(record.id, terminalKey(record));
    setByTerminal((current) => {
      const key = terminalKey(record);
      // Several adoptions for one session can be in flight, and their replies
      // are not ordered. Writing them blindly let a stale "Running" land after
      // the record had already ended, so the pane showed a process that was
      // gone — unrestartable, and with its completion never announced.
      if (!adoptionSupersedes(current[key], record)) return current;
      return { ...current, [key]: record };
    });
  }, []);

  /**
   * Takes on a session started somewhere else in the app.
   *
   * Rust is asked what that session really is rather than the event being
   * trusted to describe it, so a pane only ever adopts a record FlagForge AI
   * itself produced.
   */
  const adopt = useCallback(
    async (sessionId: string) => {
      const record = await getRuntimeSession(sessionId).catch(() => null);
      if (record === null || record.terminalConfigurationId === null) return;
      remember(record);
    },
    [remember],
  );

  /** Applies a change to one session, and only if that session is still the
   *  one its pane holds — a late event from a replaced session is dropped. */
  const patchSession = useCallback(
    (
      sessionId: string,
      change: (record: RuntimeSessionRecord) => RuntimeSessionRecord,
    ) => {
      setByTerminal((current) =>
        patchOwnedSession(current, owners.current, sessionId, change),
      );
    },
    [],
  );

  const refreshCapacity = useCallback(async () => {
    const current = await sessionCapacity().catch(() => null);
    if (current !== null) setCapacity(current);
  }, []);

  useEffect(() => {
    void refreshCapacity();
  }, [refreshCapacity]);

  // Registered once. Re-rendering never adds another listener, and the three
  // are torn down together.
  useEffect(() => {
    let disposed = false;
    const unlisteners: Array<() => void> = [];

    const register = async () => {
      const output = await onRuntimeOutput((event) => {
        recordAgentDashboardOutput(event.sessionId, event.data);
        const targets = subscribers.current.get(event.sessionId);
        if (targets === undefined) return;
        for (const target of targets) {
          target.accept(event);
        }
      });
      const status = await onRuntimeStatus((event) => {
        // A session this hook did not start is still this pane's session.
        //
        // The Manager launches worker sessions through its own command, so
        // nothing here had ever heard of them: `owners` was empty for that id,
        // every status event was dropped, and the pane sat showing "Start
        // session" while a real Codex process ran against the project in it.
        // The event names the pane it belongs to, so adopting it is enough —
        // and it fixes every other launcher too, not only the Manager.
        if (
          event.terminalConfigurationId !== null &&
          !owners.current.has(event.sessionId)
        ) {
          void adopt(event.sessionId);
          void refreshCapacity();
          return;
        }
        patchSession(event.sessionId, (record) => ({
          ...record,
          status: event.status,
        }));
        void refreshCapacity();
      });
      const exit = await onRuntimeExit((event) => {
        let chatTransport = false;
        patchSession(event.sessionId, (record) => {
          chatTransport = record.transport === "pipes";
          return {
            ...record,
            exitCode: event.exitCode,
            terminationReason: event.terminationReason,
            completedAt: event.timestamp,
            // A stop that already landed keeps its own wording. Otherwise a
            // pane still marked running is derived from the exit code rather
            // than left claiming a dead agent is working — Rust always emits a
            // status first today, so this is the fallback for if it ever does
            // not, and a false "running" is the one lie this app must not tell.
            status:
              record.status === "stopping"
                ? "stopped"
                : isSessionLive(record.status)
                  ? event.exitCode === 0
                    ? "completed"
                    : "failed"
                  : record.status,
          };
        });
        // A chat session that dies mid-turn must say so in the transcript; the
        // terminal view has its own last lines, but the chat view has nothing.
        if (chatTransport) {
          noteChatSessionEnded(event.sessionId, event.exitCode, event.terminationReason);
        }
        void refreshCapacity();
      });

      if (disposed) {
        output();
        status();
        exit();
        return;
      }
      unlisteners.push(output, status, exit);
    };

    void register();
    return () => {
      disposed = true;
      for (const unlisten of unlisteners) unlisten();
    };
  }, [patchSession, adopt, refreshCapacity]);

  const start = useCallback(
    async (
      terminalId: string,
      runtimeId: string,
      columns: number,
      rows: number,
      workspaceConfigurationId: string | null = null,
      sessionView: "terminal" | "chat-build" | "chat-plan" = "terminal",
      chatModel: string | null = null,
      chatEffort: string | null = null,
      computerUseEnabled: boolean | null = null,
  ): Promise<RuntimeSessionRecord | null> => {
      const agentSession = project === null;
      setStarting((current) => ({ ...current, [terminalId]: true }));
      setErrors((current) => ({ ...current, [terminalId]: null }));
      try {
        // A chat surface tracks its own starting/error state under the chat
        // key, but Rust only ever hears the real pane id.
        const paneId = basePaneKey(terminalId);
        const record = agentSession
          ? await startAgentSession(
              paneId,
              runtimeId,
              sessionView === "chat-plan",
              sessionView === "terminal",
              columns,
              rows,
              chatModel,
              chatEffort,
              computerUseEnabled,
            )
          : await startRuntimeSession(
              project!.id,
              runtimeId,
              columns,
              rows,
              workspaceConfigurationId,
              isBuilderTerminalKey(paneId) ? null : paneId,
              sessionView,
              chatModel,
              chatEffort,
            );
        remember(record);
        await refreshCapacity();
        return record;
      } catch (cause: unknown) {
        // One pane's failure is its own: no other pane is touched.
        setErrors((current) => ({
          ...current,
          [terminalId]: errorMessage(cause),
        }));
        return null;
      } finally {
        setStarting((current) => ({ ...current, [terminalId]: false }));
      }
    },
    [project, remember, refreshCapacity],
  );

  /**
   * Stops one exact session.
   *
   * Callers that know which session they are showing use this rather than
   * `stop`: the pane-keyed map can lag a restart, and stopping by pane then
   * signalled the session that had already ended while the new one ran on,
   * with nothing reporting that the button had done nothing.
   */
  const stopSession = useCallback(
    async (sessionId: string) => {
      const terminalId = owners.current.get(sessionId);
      patchSession(sessionId, (current) => ({ ...current, status: "stopping" }));
      try {
        await stopRuntimeSession(sessionId);
        await refreshCapacity();
      } catch (cause: unknown) {
        if (terminalId !== undefined) {
          setErrors((current) => ({
            ...current,
            [terminalId]: errorMessage(cause),
          }));
        }
      }
    },
    [patchSession, refreshCapacity],
  );

  const stop = useCallback(
    async (terminalId: string) => {
      const record = byTerminal[terminalId];
      if (record === undefined) return;
      await stopSession(record.id);
    },
    [byTerminal, stopSession],
  );

  const refreshWorkspace = useCallback(
    async (workspaceConfigurationId: string) => {
      try {
        const records = await workspaceSessions(workspaceConfigurationId);
        const refreshed = new Map<string, RuntimeSessionRecord>();
        for (const record of records) {
          const key = terminalKey(record);
          owners.current.set(record.id, key);
          refreshed.set(key, record);
        }
        setByTerminal((current) => {
          const next = { ...current };
          for (const [key, record] of Object.entries(next)) {
            if (
              record.workspaceConfigurationId === workspaceConfigurationId &&
              !refreshed.has(key)
            ) {
              delete next[key];
            }
          }
          for (const [key, record] of refreshed) next[key] = record;
          return next;
        });
        await refreshCapacity();
      } catch {
        // Not knowing what is running is not worth breaking the workspace over.
      }
    },
    [refreshCapacity],
  );

  const refreshAllWorkspaces = useCallback(async () => {
    try {
      // The sidebar remains mounted while workspaces change. Reconcile all
      // panes in one native call so a running workspace is visible before it
      // is opened and its own per-workspace refresh runs.
      const records = await listRuntimeSessions();
      const newest = new Map<string, RuntimeSessionRecord>();
      for (const record of records) {
        if (
          record.workspaceConfigurationId === null ||
          record.terminalConfigurationId === null
        ) continue;
        const key = terminalKey(record);
        if (adoptionSupersedes(newest.get(key), record)) newest.set(key, record);
      }
      for (const record of newest.values()) {
        owners.current.set(record.id, terminalKey(record));
      }
      setByTerminal((current) => {
        let next: typeof current | null = null;
        for (const [key, record] of newest) {
          if (!adoptionSupersedes(current[key], record)) continue;
          if (next === null) next = { ...current };
          next[key] = record;
        }
        return next ?? current;
      });
    } catch {
      // The current pane state remains usable if a snapshot is unavailable.
    }
  }, []);

  const startWorkspace = useCallback(
    async (
      workspaceConfigurationId: string,
      columns: number,
      rows: number,
      terminalIds: ReadonlyArray<string> = [],
    ): Promise<WorkspaceStartSummary | null> => {
      setBusy(true);
      setStarting((current) => {
        const next = { ...current };
        for (const terminalId of terminalIds) next[terminalId] = true;
        return next;
      });
      try {
        const summary = await startWorkspaceSessions(
          workspaceConfigurationId,
          columns,
          rows,
        );
        // Per-pane failures are surfaced on the pane that failed, and the panes
        // that started stay running.
        setErrors((current) => {
          const next = { ...current };
          for (const outcome of summary.outcomes) {
            next[outcome.terminalConfigurationId] = outcome.error;
          }
          return next;
        });
        await refreshWorkspace(workspaceConfigurationId);
        setStarting((current) => {
          const next = { ...current };
          for (const terminalId of terminalIds) next[terminalId] = false;
          return next;
        });
        return summary;
      } catch {
        setStarting((current) => {
          const next = { ...current };
          for (const terminalId of terminalIds) next[terminalId] = false;
          return next;
        });
        return null;
      } finally {
        setBusy(false);
      }
    },
    [refreshWorkspace],
  );

  const stopWorkspace = useCallback(
    async (workspaceConfigurationId: string) => {
      setBusy(true);
      try {
        await stopWorkspaceSessions(workspaceConfigurationId);
      } catch {
        // The status events tell the panes what actually happened.
      } finally {
        setBusy(false);
        await refreshWorkspace(workspaceConfigurationId);
      }
    },
    [refreshWorkspace],
  );

  // When the user last submitted to each session. Every path that can put
  // something in front of an agent goes through this hook, so this is the one
  // place that has to notice — and the notifier reads it rather than guessing
  // from output, which cannot tell a banner from an answer.
  const submittedAt = useRef(new Map<string, number>());
  const submittedPrompts = useRef(new Map<string, string>());

  // A refused write is the one place a message can vanish without a trace, so
  // the refusal is surfaced on the surface that sent it instead of swallowed.
  const surfaceWriteError = useCallback((sessionId: string, cause: unknown) => {
    const terminalId = owners.current.get(sessionId) ?? sessionId;
    setErrors((current) => ({
      ...current,
      [terminalId]: errorMessage(cause),
    }));
  }, []);

  const inputBatcher = useRef<ReturnType<typeof createInputBatcher> | null>(null);
  if (inputBatcher.current === null) {
    inputBatcher.current = createInputBatcher(
      writeRuntimeSessionInput,
      surfaceWriteError,
    );
  }
  useEffect(() => {
    return () => {
      inputBatcher.current?.dispose();
    };
  }, []);

  const rememberSubmittedPrompt = useCallback(
    (sessionId: string, prompt: string) => {
      submittedPrompts.current.set(sessionId, prompt);
      rememberAgentDashboardPrompt(sessionId, prompt);
    },
    [],
  );

  const sendInput = useCallback((sessionId: string, data: string) => {
    // Enter is submit in every CLI FlagForge AI runs; the rest is typing.
    if (data.includes("\r") || data.includes("\n")) {
      submittedAt.current.set(sessionId, Date.now());
    }
    inputBatcher.current?.enqueue(sessionId, data);
  }, []);

  const submitPromptAndWait = useCallback(
    async (
      sessionId: string,
      prompt: string,
      displayText?: string,
      skill?: SkillTurnMetadata,
    ) => {
      submittedAt.current.set(sessionId, Date.now());
      rememberSubmittedPrompt(sessionId, displayText ?? prompt);
      await submitRuntimeSessionPrompt(
        sessionId,
        prompt,
        displayText ?? null,
        skill ?? null,
      );
    },
    [rememberSubmittedPrompt],
  );

  const submitPrompt = useCallback(
    (
      sessionId: string,
      prompt: string,
      displayText?: string,
      skill?: SkillTurnMetadata,
    ) => {
      void submitPromptAndWait(sessionId, prompt, displayText, skill).catch(
        (cause: unknown) => {
          surfaceWriteError(sessionId, cause);
        },
      );
    },
    [submitPromptAndWait, surfaceWriteError],
  );

  const lastSubmittedPrompt = useCallback(
    (sessionId: string) => submittedPrompts.current.get(sessionId) ?? null,
    [],
  );

  const lastSubmittedAt = useCallback(
    (sessionId: string) => submittedAt.current.get(sessionId) ?? null,
    [],
  );

  const resize = useCallback(
    (sessionId: string, columns: number, rows: number) => {
      void resizeRuntimeSession(sessionId, columns, rows).catch(() => undefined);
    },
    [],
  );

  const subscribeOutput = useCallback(
    (sessionId: string, subscriber: OutputSubscriber) => {
      const target = createRuntimeOutputSubscription(
        subscriber,
        (fromSequence) => runtimeSessionOutput(sessionId, fromSequence),
        () => {
          const key = owners.current.get(sessionId);
          const record = key === undefined ? undefined : sessionRecords.current[key];
          return record === undefined || (record.id === sessionId && isSessionLive(record.status));
        },
      );
      const existing = subscribers.current.get(sessionId) ?? new Set();
      existing.add(target);
      subscribers.current.set(sessionId, existing);
      return () => {
        target.dispose();
        const set = subscribers.current.get(sessionId);
        if (set === undefined) return;
        set.delete(target);
        if (set.size === 0) subscribers.current.delete(sessionId);
      };
    },
    [],
  );

  const liveTerminalIds = Object.entries(byTerminal)
    .filter(([, record]) => isSessionLive(record.status))
    .map(([terminalId]) => terminalId);

  return {
    byTerminal,
    starting,
    errors,
    liveTerminalIds,
    capacity,
    busy,
    start,
    stop,
    stopSession,
    startWorkspace,
    stopWorkspace,
    refreshWorkspace,
    refreshAllWorkspaces,
    adopt,
    sendInput,
    submitPrompt,
    submitPromptAndWait,
    rememberSubmittedPrompt,
    lastSubmittedPrompt,
    lastSubmittedAt,
    resize,
    subscribeOutput,
    clearError: useCallback(
      (terminalId: string) =>
        setErrors((current) => ({ ...current, [terminalId]: null })),
      [],
    ),
  };
}
