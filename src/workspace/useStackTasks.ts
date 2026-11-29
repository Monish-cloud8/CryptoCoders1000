import { useCallback, useEffect, useRef, useState } from "react";
import {
  acceptStackTask,
  cleanupStackOrphans,
  discardStackTask,
  finishStackRace,
  onStackTaskUpdate,
  restoreStackTask,
  stackState,
  startStackRace,
  startStackTask,
} from "../lib/api";
import { UNDO_WINDOW_MS } from "./stackTasks";
import type { StackTaskRecord } from "../types";

export { activeTaskForTerminal, UNDO_WINDOW_MS } from "./stackTasks";

function errorMessage(cause: unknown): string {
  return typeof cause === "string"
    ? cause
    : cause instanceof Error
      ? cause.message
      : "Something went wrong.";
}

export interface StackTasksApi {
  tasks: StackTaskRecord[];
  orphanWorktrees: string[];
  orphanBranches: string[];
  warnings: string[];
  /** Configured gate check names, in run order. Empty means no gate. */
  gateNames: string[];
  /** Keyed by pane id while `start` is in flight for it. */
  starting: Record<string, boolean>;
  /** Keyed by pane id; the last start error for that pane. */
  errors: Record<string, string | null>;
  /** The most recent discard, offered for undo for ten seconds. */
  undo: { task: StackTaskRecord; at: number } | null;
  refresh: () => Promise<void>;
  start: (input: {
    workspaceConfigurationId: string;
    terminalConfigurationId: string;
    runtimeId: string;
    prompt: string;
  }) => Promise<StackTaskRecord | null>;
  discard: (taskId: string) => Promise<void>;
  restore: (taskId: string) => Promise<void>;
  /** Lands the attempt on the default branch. Throws with a plain reason. */
  accept: (taskId: string, acceptOverride?: boolean) => Promise<StackTaskRecord>;
  /** One prompt across several panes. Returns the started candidates. */
  startRace: (input: {
    workspaceConfigurationId: string;
    candidates: Array<{ terminalConfigurationId: string; runtimeId: string }>;
    prompt: string;
  }) => Promise<StackTaskRecord[] | null>;
  /** The winner lands under gate rules; the rest are discarded. */
  finishRace: (
    raceId: string,
    winnerTaskId: string,
    acceptOverride?: boolean,
  ) => Promise<StackTaskRecord[]>;
  cleanupOrphans: () => Promise<void>;
}

/**
 * The stack tasks of one project. One instance per open workspace view: state
 * arrives from `stack_state` on mount and stays current through the
 * `stack-task-update` event stream, so a prepare that takes minutes keeps the
 * pane honest the whole way.
 */
export function useStackTasks(projectId: string | null): StackTasksApi {
  const [tasks, setTasks] = useState<StackTaskRecord[]>([]);
  const [orphanWorktrees, setOrphanWorktrees] = useState<string[]>([]);
  const [orphanBranches, setOrphanBranches] = useState<string[]>([]);
  const [warnings, setWarnings] = useState<string[]>([]);
  const [gateNames, setGateNames] = useState<string[]>([]);
  const [starting, setStarting] = useState<Record<string, boolean>>({});
  const [errors, setErrors] = useState<Record<string, string | null>>({});
  const [undo, setUndo] = useState<{ task: StackTaskRecord; at: number } | null>(
    null,
  );
  // Events for other projects are dropped, not merged.
  const projectRef = useRef(projectId);
  projectRef.current = projectId;

  const merge = useCallback((record: StackTaskRecord) => {
    if (record.projectId !== projectRef.current) return;
    setTasks((current) => {
      const index = current.findIndex((task) => task.id === record.id);
      if (index === -1) return [...current, record];
      const next = current.slice();
      next[index] = record;
      return next;
    });
  }, []);

  const refresh = useCallback(async () => {
    if (projectRef.current === null) return;
    try {
      const state = await stackState(projectRef.current);
      setTasks(state.tasks);
      setOrphanWorktrees(state.orphanWorktrees);
      setOrphanBranches(state.orphanBranches);
      setWarnings(state.warnings);
      setGateNames(state.gateNames);
    } catch {
      // A project that vanished mid-call keeps its last known state.
    }
  }, []);

  useEffect(() => {
    setTasks([]);
    setOrphanWorktrees([]);
    setOrphanBranches([]);
    setWarnings([]);
    setUndo(null);
    if (projectId !== null) void refresh();
  }, [projectId, refresh]);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void onStackTaskUpdate((record) => merge(record)).then((stop) => {
      if (disposed) stop();
      else unlisten = stop;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [merge]);

  // The undo offer expires by itself.
  useEffect(() => {
    if (undo === null) return;
    const timer = setTimeout(
      () => setUndo((current) => (current?.task.id === undo.task.id ? null : current)),
      UNDO_WINDOW_MS,
    );
    return () => clearTimeout(timer);
  }, [undo]);

  const start = useCallback<StackTasksApi["start"]>(
    async (input) => {
      const project = projectRef.current;
      if (project === null) return null;
      const paneId = input.terminalConfigurationId;
      setStarting((current) => ({ ...current, [paneId]: true }));
      setErrors((current) => ({ ...current, [paneId]: null }));
      try {
        // The terminal reports its real size as soon as it mounts.
        const record = await startStackTask({
          projectId: project,
          columns: 80,
          rows: 24,
          ...input,
        });
        merge(record);
        return record;
      } catch (cause: unknown) {
        setErrors((current) => ({ ...current, [paneId]: errorMessage(cause) }));
        // The failed record carries the evidence; show it if Rust saved one.
        void refresh();
        return null;
      } finally {
        setStarting((current) => ({ ...current, [paneId]: false }));
      }
    },
    [merge, refresh],
  );

  const discard = useCallback(
    async (taskId: string) => {
      const record = await discardStackTask(taskId);
      merge(record);
      setUndo({ task: record, at: Date.now() });
    },
    [merge],
  );

  const restore = useCallback(
    async (taskId: string) => {
      setUndo((current) => (current?.task.id === taskId ? null : current));
      const record = await restoreStackTask(taskId);
      merge(record);
    },
    [merge],
  );

  const accept = useCallback(
    async (taskId: string, acceptOverride = false) => {
      const record = await acceptStackTask(taskId, acceptOverride);
      merge(record);
      return record;
    },
    [merge],
  );

  const startRace = useCallback<StackTasksApi["startRace"]>(
    async (input) => {
      const project = projectRef.current;
      if (project === null) return null;
      // Per-pane starting flags, so each pane shows its own preparing state.
      const paneIds = input.candidates.map(
        (candidate) => candidate.terminalConfigurationId,
      );
      setStarting((current) => ({
        ...current,
        ...Object.fromEntries(paneIds.map((id) => [id, true])),
      }));
      try {
        const records = await startStackRace({
          projectId: project,
          columns: 80,
          rows: 24,
          ...input,
        });
        for (const record of records) merge(record);
        // Failed candidates are persisted but not returned; re-read them.
        void refresh();
        return records;
      } catch (cause: unknown) {
        const message = errorMessage(cause);
        setErrors((current) => ({
          ...current,
          ...Object.fromEntries(paneIds.map((id) => [id, message])),
        }));
        void refresh();
        return null;
      } finally {
        setStarting((current) => ({
          ...current,
          ...Object.fromEntries(paneIds.map((id) => [id, false])),
        }));
      }
    },
    [merge, refresh],
  );

  const finishRace = useCallback(
    async (raceId: string, winnerTaskId: string, acceptOverride = false) => {
      const records = await finishStackRace(raceId, winnerTaskId, acceptOverride);
      for (const record of records) merge(record);
      return records;
    },
    [merge],
  );

  const cleanupOrphans = useCallback(async () => {
    const project = projectRef.current;
    if (project === null) return;
    const state = await cleanupStackOrphans(project);
    setOrphanWorktrees(state.orphanWorktrees);
    setOrphanBranches(state.orphanBranches);
    setWarnings(state.warnings);
  }, []);

  return {
    tasks,
    orphanWorktrees,
    orphanBranches,
    warnings,
    gateNames,
    starting,
    errors,
    undo,
    refresh,
    start,
    discard,
    restore,
    accept,
    startRace,
    finishRace,
    cleanupOrphans,
  };
}
