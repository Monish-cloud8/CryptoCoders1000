/**
 * Everything the command centre knows about the selected project: its saved
 * draft, its read-only context, its latest plan and its real planner runs.
 *
 * Lifted out of `App` so no single component owns the whole workspace. The
 * hook stays mounted across project switches, so an unsaved draft survives
 * navigating away and back.
 */

import { useCallback, useEffect, useRef, useState } from "react";
import {
  createTaskPlan,
  errorMessage,
  listAgentEvents,
  listAgentRuns,
  loadTaskState,
  prepareProjectContext,
  saveTaskDraft,
} from "../lib/api";
import type {
  AgentEventRecord,
  AgentRunRecord,
  PlanResult,
  ProjectContext,
  ProjectRecord,
} from "../types";

const DRAFT_SAVE_DELAY_MS = 600;

/** Runs that have not finished. Real statuses only — never an invented count. */
function activeRuns(runs: AgentRunRecord[]): number {
  return runs.filter(
    (run) =>
      run.status === "queued" ||
      run.status === "running" ||
      run.status === "waiting",
  ).length;
}

export interface ProjectWorkspace {
  draft: string;
  draftError: string | null;
  context: ProjectContext | null;
  contextLoading: boolean;
  contextError: string | null;
  planResult: PlanResult | null;
  /** The most recent planner run for this project, or null when none exists. */
  plannerRun: AgentRunRecord | null;
  plannerEvents: AgentEventRecord[];
  activeRunCount: number;
  planning: boolean;
  planError: string | null;
  setDraft: (value: string) => void;
  createPlan: () => Promise<boolean>;
  forgetDraft: (path: string) => void;
}

export function useProjectWorkspace(
  project: ProjectRecord | null,
): ProjectWorkspace {
  const path = project?.canonicalPath ?? null;

  // Keyed by project path so switching projects never loses what was typed,
  // even before the debounced save lands.
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [draftError, setDraftError] = useState<string | null>(null);
  const savedDrafts = useRef<Record<string, string>>({});

  const [context, setContext] = useState<ProjectContext | null>(null);
  const [contextLoading, setContextLoading] = useState(false);
  const [contextError, setContextError] = useState<string | null>(null);

  const [planResult, setPlanResult] = useState<PlanResult | null>(null);
  const [runs, setRuns] = useState<AgentRunRecord[]>([]);
  const [plannerEvents, setPlannerEvents] = useState<AgentEventRecord[]>([]);
  const [planning, setPlanning] = useState(false);
  const [planError, setPlanError] = useState<string | null>(null);

  const draft = path ? (drafts[path] ?? "") : "";
  const plannerRun = runs.find((run) => run.role === "planner") ?? null;

  // Load the saved draft and plan for the selected project, then its context.
  useEffect(() => {
    if (!path) {
      setContext(null);
      setPlanResult(null);
      setRuns([]);
      setPlannerEvents([]);
      return;
    }
    let cancelled = false;

    // Cleared up front, not on arrival: for the moment between two projects the
    // panes must show nothing rather than the previous project's plan and runs.
    setContext(null);
    setPlanResult(null);
    setRuns([]);
    setPlannerEvents([]);
    setContextError(null);
    setDraftError(null);
    setPlanError(null);
    setContextLoading(true);

    loadTaskState(path)
      .then((state) => {
        if (cancelled) return null;
        const saved = state.draft?.prompt ?? "";
        savedDrafts.current[path] = saved;
        setPlanResult(state.latestPlan);
        // An in-memory draft is newer than the stored one — keep it.
        let prompt = saved;
        setDrafts((current) => {
          if (path in current) {
            prompt = current[path];
            return current;
          }
          return { ...current, [path]: saved };
        });
        return prepareProjectContext(path, prompt);
      })
      .then((prepared) => {
        if (!cancelled && prepared) setContext(prepared);
      })
      .catch((cause: unknown) => {
        if (!cancelled) setContextError(errorMessage(cause));
      })
      .finally(() => {
        if (!cancelled) setContextLoading(false);
      });

    return () => {
      cancelled = true;
    };
  }, [path]);

  // Stored run history, so a plan reopened weeks later still shows its real
  // planner activity instead of nothing.
  useEffect(() => {
    if (!path) return;
    let cancelled = false;

    setPlannerEvents([]);
    listAgentRuns(path)
      .then((stored) => {
        if (cancelled) return null;
        setRuns(stored);
        const latest = stored.find((run) => run.role === "planner");
        return latest ? listAgentEvents(latest.id) : null;
      })
      .then((events) => {
        if (!cancelled && events) setPlannerEvents(events);
      })
      .catch(() => {
        // History is supporting detail: the workspace still works without it.
        if (!cancelled) setRuns([]);
      });

    return () => {
      cancelled = true;
    };
  }, [path]);

  // Debounced draft persistence.
  useEffect(() => {
    if (!path) return;
    if (savedDrafts.current[path] === draft) return;

    const timer = setTimeout(() => {
      saveTaskDraft(path, draft)
        .then(() => {
          savedDrafts.current[path] = draft;
          setDraftError(null);
        })
        .catch((cause: unknown) => setDraftError(errorMessage(cause)));
    }, DRAFT_SAVE_DELAY_MS);

    return () => clearTimeout(timer);
  }, [draft, path]);

  const setDraft = useCallback(
    (value: string) => {
      if (!path) return;
      setDrafts((current) => ({ ...current, [path]: value }));
    },
    [path],
  );

  const forgetDraft = useCallback((removed: string) => {
    setDrafts((current) => {
      const next = { ...current };
      delete next[removed];
      return next;
    });
    delete savedDrafts.current[removed];
  }, []);

  /** Resolves true when a plan was produced, so the caller can open it. */
  const createPlan = useCallback(async (): Promise<boolean> => {
    if (!path) return false;
    setPlanning(true);
    setPlanError(null);
    try {
      const outcome = await createTaskPlan(path, draft);
      setRuns((current) => [outcome.run, ...current]);
      setPlannerEvents(outcome.events);

      if (outcome.result === null) {
        // A failed run keeps its history and leaves the previous plan alone.
        setPlanError(outcome.error ?? "Planning failed.");
        return false;
      }

      savedDrafts.current[path] = outcome.result.taskRequest.prompt;
      setPlanResult(outcome.result);
      setContext(outcome.result.context);
      return true;
    } catch (cause: unknown) {
      setPlanError(errorMessage(cause));
      return false;
    } finally {
      setPlanning(false);
    }
  }, [draft, path]);

  return {
    draft,
    draftError,
    context,
    contextLoading,
    contextError,
    planResult,
    plannerRun,
    plannerEvents,
    activeRunCount: activeRuns(runs),
    planning,
    planError,
    setDraft,
    createPlan,
    forgetDraft,
  };
}
