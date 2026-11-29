// State arrives from `automations_state` on mount and stays current through
// the `automation-update` / `automation-run-update` event streams — the same
// fetch-once-then-events rule the stack tasks follow. The scheduler and every
// run live in Rust; closing this page stops nothing.

import { useCallback, useEffect, useState } from "react";
import {
  approveAutomationRun,
  automationsState,
  cancelAutomationRun,
  createAutomation,
  deleteAutomation,
  discardAutomationRun,
  errorMessage,
  onAutomationRemoved,
  onAutomationRunUpdate,
  onAutomationUpdate,
  runAutomationNow,
  setAutomationEnabled,
  updateAutomation,
} from "../lib/api";
import type {
  AutomationDraftInput,
  AutomationRecord,
  AutomationRunRecord,
  AutomationStats,
} from "../types";
import { mergeAutomation, mergeRun } from "./automations";

export interface AutomationsApi {
  /** `null` until the first load answers; `[]` is genuinely none. */
  automations: AutomationRecord[] | null;
  /** Newest first. */
  runs: AutomationRunRecord[];
  stats: Record<string, AutomationStats>;
  error: string | null;
  clearError: () => void;
  refresh: () => Promise<void>;
  create: (draft: AutomationDraftInput) => Promise<AutomationRecord | null>;
  update: (
    id: string,
    draft: AutomationDraftInput,
  ) => Promise<AutomationRecord | null>;
  setEnabled: (id: string, enabled: boolean) => Promise<void>;
  remove: (id: string) => Promise<boolean>;
  runNow: (id: string) => Promise<AutomationRunRecord | null>;
  cancelRun: (runId: string) => Promise<void>;
  approveRun: (runId: string) => Promise<void>;
  discardRun: (runId: string) => Promise<void>;
}

export function useAutomations(): AutomationsApi {
  const [automations, setAutomations] = useState<AutomationRecord[] | null>(
    null,
  );
  const [runs, setRuns] = useState<AutomationRunRecord[]>([]);
  const [stats, setStats] = useState<Record<string, AutomationStats>>({});
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      const state = await automationsState();
      setAutomations(state.automations);
      setRuns(state.runs);
      setStats(state.stats);
    } catch (cause: unknown) {
      setError(errorMessage(cause));
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  useEffect(() => {
    let disposed = false;
    const stops: Array<() => void> = [];
    const adopt = (subscription: Promise<() => void>) => {
      void subscription.then((stop) => {
        if (disposed) stop();
        else stops.push(stop);
      });
    };
    adopt(
      onAutomationUpdate((record) =>
        setAutomations((current) =>
          current === null ? current : mergeAutomation(current, record),
        ),
      ),
    );
    adopt(
      onAutomationRunUpdate((run) => {
        setRuns((current) => mergeRun(current, run));
        // A run reaching a terminal state changes the rolled-up stats and the
        // automation's own next-run stamp; one cheap re-read keeps both true.
        if (run.finishedAt !== null) void refresh();
      }),
    );
    adopt(
      onAutomationRemoved((id) => {
        setAutomations((current) =>
          current === null
            ? current
            : current.filter((entry) => entry.id !== id),
        );
        setRuns((current) => current.filter((run) => run.automationId !== id));
      }),
    );
    return () => {
      disposed = true;
      for (const stop of stops) stop();
    };
  }, [refresh]);

  const guard = useCallback(async <T,>(work: () => Promise<T>): Promise<
    T | null
  > => {
    try {
      return await work();
    } catch (cause: unknown) {
      setError(errorMessage(cause));
      return null;
    }
  }, []);

  const create = useCallback(
    (draft: AutomationDraftInput) =>
      guard(async () => {
        const record = await createAutomation(draft);
        setAutomations((current) =>
          current === null ? [record] : mergeAutomation(current, record),
        );
        return record;
      }),
    [guard],
  );

  const update = useCallback(
    (id: string, draft: AutomationDraftInput) =>
      guard(async () => {
        const record = await updateAutomation(id, draft);
        setAutomations((current) =>
          current === null ? [record] : mergeAutomation(current, record),
        );
        return record;
      }),
    [guard],
  );

  const setEnabled = useCallback(
    async (id: string, enabled: boolean) => {
      await guard(() => setAutomationEnabled(id, enabled));
    },
    [guard],
  );

  const remove = useCallback(
    async (id: string) => {
      const removed = await guard(async () => {
        await deleteAutomation(id);
        return true;
      });
      if (removed === true) {
        setAutomations((current) =>
          current === null
            ? current
            : current.filter((entry) => entry.id !== id),
        );
        setRuns((current) => current.filter((run) => run.automationId !== id));
        return true;
      }
      return false;
    },
    [guard],
  );

  const runNow = useCallback(
    (id: string) =>
      guard(async () => {
        const run = await runAutomationNow(id);
        setRuns((current) => mergeRun(current, run));
        return run;
      }),
    [guard],
  );

  const cancelRun = useCallback(
    async (runId: string) => {
      await guard(() => cancelAutomationRun(runId));
    },
    [guard],
  );

  const approveRun = useCallback(
    async (runId: string) => {
      await guard(() => approveAutomationRun(runId));
    },
    [guard],
  );

  const discardRun = useCallback(
    async (runId: string) => {
      await guard(() => discardAutomationRun(runId));
    },
    [guard],
  );

  return {
    automations,
    runs,
    stats,
    error,
    clearError: () => setError(null),
    refresh,
    create,
    update,
    setEnabled,
    remove,
    runNow,
    cancelRun,
    approveRun,
    discardRun,
  };
}
