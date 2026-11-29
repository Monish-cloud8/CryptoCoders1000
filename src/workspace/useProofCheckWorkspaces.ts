// State arrives from `proofcheck_workspaces_state` on mount and stays current
// through three event streams — workspace updates, workspace removals, and scan
// updates — the same fetch-once-then-events rule automations and the URL runs
// follow. Every scan lives in Rust; closing this page stops nothing.

import { useCallback, useEffect, useState } from "react";
import {
  cancelProofCheckScan,
  createProofCheckWorkspace,
  deleteProofCheckWorkspace,
  errorMessage,
  onProofCheckScanUpdate,
  onProofCheckWorkspaceRemoved,
  onProofCheckWorkspaceUpdate,
  proofcheckWorkspacesState,
  refreshProofCheckWorkspace,
  setProofCheckTriage,
  startProofCheckScan,
} from "../lib/api";
import type {
  ProjectScan,
  ProofCheckWorkspace,
  ScanRuntimeTarget,
  ScanMode,
  ScanTriage,
} from "../types";
import { mergeScan, mergeWorkspace } from "./proofcheck2";

export interface ProofCheckWorkspacesApi {
  /** `null` until the first load answers; `[]` is genuinely none. */
  workspaces: ProofCheckWorkspace[] | null;
  error: string | null;
  clearError: () => void;
  refresh: () => Promise<void>;
  create: (
    name: string,
    directory: string,
  ) => Promise<ProofCheckWorkspace | null>;
  remove: (id: string) => Promise<boolean>;
  refreshWorkspace: (id: string) => Promise<ProofCheckWorkspace | null>;
  startScan: (
    workspaceId: string,
    mode: ScanMode,
    allowProjectCommands?: boolean,
    runtimeTarget?: ScanRuntimeTarget | null,
  ) => Promise<ProjectScan | null>;
  cancelScan: (scanId: string) => Promise<boolean>;
  triage: (
    workspaceId: string,
    scanId: string,
    findingId: string,
    triage: ScanTriage,
  ) => Promise<ProjectScan | null>;
}

export function useProofCheckWorkspaces(): ProofCheckWorkspacesApi {
  const [workspaces, setWorkspaces] = useState<ProofCheckWorkspace[] | null>(
    null,
  );
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      const state = await proofcheckWorkspacesState();
      setWorkspaces((current) =>
        current === null
          ? state.workspaces
          : state.workspaces.reduce(mergeWorkspace, current)
      );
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
      onProofCheckWorkspaceUpdate((incoming) => {
        setWorkspaces((current) =>
          current === null ? [incoming] : mergeWorkspace(current, incoming),
        );
      }),
    );
    adopt(
      onProofCheckWorkspaceRemoved((id) => {
        setWorkspaces((current) =>
          current === null ? current : current.filter((ws) => ws.id !== id),
        );
      }),
    );
    adopt(
      onProofCheckScanUpdate(({ workspaceId, scan }) => {
        setWorkspaces((current) =>
          current === null ? current : mergeScan(current, workspaceId, scan),
        );
      }),
    );
    return () => {
      disposed = true;
      for (const stop of stops) stop();
    };
  }, []);

  const guard = useCallback(
    async <T,>(work: () => Promise<T>): Promise<T | null> => {
      try {
        return await work();
      } catch (cause: unknown) {
        setError(errorMessage(cause));
        return null;
      }
    },
    [],
  );

  const create = useCallback(
    (name: string, directory: string) =>
      guard(async () => {
        const ws = await createProofCheckWorkspace(name, directory);
        setWorkspaces((current) =>
          current === null ? [ws] : mergeWorkspace(current, ws),
        );
        return ws;
      }),
    [guard],
  );

  const remove = useCallback(
    async (id: string) => {
      const removed = await guard(async () => {
        await deleteProofCheckWorkspace(id);
        return true;
      });
      if (removed === true) {
        setWorkspaces((current) =>
          current === null ? current : current.filter((ws) => ws.id !== id),
        );
        return true;
      }
      return false;
    },
    [guard],
  );

  const refreshWorkspace = useCallback(
    (id: string) =>
      guard(async () => {
        const ws = await refreshProofCheckWorkspace(id);
        setWorkspaces((current) =>
          current === null ? [ws] : mergeWorkspace(current, ws),
        );
        return ws;
      }),
    [guard],
  );

  const startScan = useCallback(
    (
      workspaceId: string,
      mode: ScanMode,
      allowProjectCommands = false,
      runtimeTarget: ScanRuntimeTarget | null = null,
    ) =>
      guard(async () => {
        const scan = await startProofCheckScan(
          workspaceId,
          mode,
          allowProjectCommands,
          runtimeTarget,
        );
        setWorkspaces((current) =>
          current === null ? current : mergeScan(current, workspaceId, scan),
        );
        return scan;
      }),
    [guard],
  );

  const cancelScan = useCallback(
    async (scanId: string) => {
      const accepted = await guard(() => cancelProofCheckScan(scanId));
      return accepted !== null;
    },
    [guard],
  );

  const triage = useCallback(
    (
      workspaceId: string,
      scanId: string,
      findingId: string,
      value: ScanTriage,
    ) =>
      guard(async () => {
        const scan = await setProofCheckTriage(
          workspaceId,
          scanId,
          findingId,
          value,
        );
        setWorkspaces((current) =>
          current === null ? current : mergeScan(current, workspaceId, scan),
        );
        return scan;
      }),
    [guard],
  );

  return {
    workspaces,
    error,
    clearError: () => setError(null),
    refresh,
    create,
    remove,
    refreshWorkspace,
    startScan,
    cancelScan,
    triage,
  };
}
