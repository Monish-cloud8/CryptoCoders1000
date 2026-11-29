// State arrives from `proofcheck_state` on mount and stays current through
// the `proofcheck-run-update` event stream — the same fetch-once-then-events
// rule automations follow. The webview and every run live in Rust; closing
// this page stops nothing.

import { useCallback, useEffect, useState } from "react";
import {
  cancelProofCheckRun,
  deleteProofCheckRun,
  errorMessage,
  onProofCheckRunRemoved,
  onProofCheckRunUpdate,
  proofcheckState,
  rerunProofCheck,
  startProofCheck,
} from "../lib/api";
import type { ProofCheckRunRecord, ProofCheckSpecInput } from "../types";
import { mergeRun } from "./proofcheck";

export interface ProofCheckApi {
  /** `null` until the first load answers; `[]` is genuinely none. */
  runs: ProofCheckRunRecord[] | null;
  error: string | null;
  clearError: () => void;
  refresh: () => Promise<void>;
  start: (spec: ProofCheckSpecInput) => Promise<ProofCheckRunRecord | null>;
  rerun: (id: string) => Promise<ProofCheckRunRecord | null>;
  cancel: (id: string) => Promise<void>;
  remove: (id: string) => Promise<boolean>;
}

export function useProofCheck(): ProofCheckApi {
  const [runs, setRuns] = useState<ProofCheckRunRecord[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      const state = await proofcheckState();
      setRuns(state.runs);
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
      onProofCheckRunUpdate((run) => {
        setRuns((current) =>
          current === null ? [run] : mergeRun(current, run),
        );
      }),
    );
    adopt(
      onProofCheckRunRemoved((id) => {
        setRuns((current) =>
          current === null ? current : current.filter((run) => run.id !== id),
        );
      }),
    );
    return () => {
      disposed = true;
      for (const stop of stops) stop();
    };
  }, []);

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

  const start = useCallback(
    (spec: ProofCheckSpecInput) =>
      guard(async () => {
        const run = await startProofCheck(spec);
        setRuns((current) =>
          current === null ? [run] : mergeRun(current, run),
        );
        return run;
      }),
    [guard],
  );

  const rerun = useCallback(
    (id: string) =>
      guard(async () => {
        const run = await rerunProofCheck(id);
        setRuns((current) =>
          current === null ? [run] : mergeRun(current, run),
        );
        return run;
      }),
    [guard],
  );

  const cancel = useCallback(
    async (id: string) => {
      await guard(() => cancelProofCheckRun(id));
    },
    [guard],
  );

  const remove = useCallback(
    async (id: string) => {
      const removed = await guard(async () => {
        await deleteProofCheckRun(id);
        return true;
      });
      if (removed === true) {
        setRuns((current) =>
          current === null ? current : current.filter((run) => run.id !== id),
        );
        return true;
      }
      return false;
    },
    [guard],
  );

  return {
    runs,
    error,
    clearError: () => setError(null),
    refresh,
    start,
    rerun,
    cancel,
    remove,
  };
}
