/**
 * The saved terminal grids.
 *
 * Every call goes to Rust, which owns validation, id generation and the atomic
 * write. Nothing here launches anything: creating or opening a configuration
 * only ever moves a record.
 */

import { useCallback, useEffect, useRef, useState } from "react";
import { withOpenedWorkspace } from "./activity.ts";
import {
  addWorkspaceTerminal,
  confirmWorkspaceRemoval,
  createWorkspaceConfiguration,
  deleteWorkspaceConfiguration,
  deleteWorkspaceTerminal,
  errorMessage,
  listWorkspaceConfigurations,
  openWorkspaceConfiguration,
  renameWorkspaceConfiguration,
  setTerminalWorkingDir,
} from "../lib/api";
import type {
  OpenedWorkspace,
  WorkspaceConfiguration,
  WorkspaceDraftInput,
} from "../types";

/**
 * What adding a pane produced. The failure travels with the result rather than
 * through the shared `error`, because that one is the launcher's banner and a
 * pane is added from a menu that is its own place to say what went wrong.
 */
export type AddTerminalOutcome =
  | { configuration: WorkspaceConfiguration; error: null }
  | { configuration: null; error: string };

export type DeleteTerminalOutcome =
  | { configuration: WorkspaceConfiguration; error: null }
  | { configuration: null; error: string };

export interface WorkspaceConfigurationsApi {
  configurations: WorkspaceConfiguration[];
  /** True until the first saved-workspace list has answered. */
  loading: boolean;
  busy: boolean;
  error: string | null;
  create: (
    path: string,
    draft: WorkspaceDraftInput,
  ) => Promise<WorkspaceConfiguration | null>;
  rename: (id: string, name: string) => Promise<boolean>;
  /**
   * Adds one pane to a saved grid. `null` leaves it unassigned.
   *
   * Returns the whole configuration rather than the pane, because the grid it
   * grew into changed with it — the caller has to render the new geometry, not
   * just one more pane in the old one.
   */
  addTerminal: (
    id: string,
    runtimeId: string | null,
  ) => Promise<AddTerminalOutcome>;
  /** True while a pane is being added, so the menu cannot fire twice. */
  addingTerminal: boolean;
  /** Removes one pane; Rust cleans up any live session it owns in the background. */
  deleteTerminal: (
    id: string,
    terminalConfigurationId: string,
  ) => Promise<DeleteTerminalOutcome>;
  /**
   * Points one pane at its own starting folder. `null` returns it to the
   * project root. Applies to the pane's next session; one already running
   * keeps the folder it was spawned in.
   */
  setTerminalDir: (
    id: string,
    terminalConfigurationId: string,
    workingDir: string | null,
  ) => Promise<{ configuration: WorkspaceConfiguration | null; error: string | null }>;
  /**
   * Asks first. ProofSpace deletes its grid; ProofSwarm also deletes the run
   * records and managed artifacts it owns. Shared project/source records stay.
   * Any live session is stopped, so the count is named in the confirmation.
   */
  remove: (
    configuration: WorkspaceConfiguration,
    liveSessions?: number,
  ) => Promise<boolean>;
  open: (id: string) => Promise<OpenedWorkspace | null>;
  /**
   * Re-reads the saved grids from Rust.
   *
   * The Manager creates terminals when a plan is approved, so the list the
   * screen is holding is stale the moment that happens. Without this the new
   * panes exist in the workspace file and not in the Terminals tab, which is
   * the same as not existing.
   */
  refresh: () => Promise<WorkspaceConfiguration[]>;
  clearError: () => void;
}

export function useWorkspaceConfigurations(): WorkspaceConfigurationsApi {
  const [configurations, setConfigurations] = useState<WorkspaceConfiguration[]>(
    [],
  );
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let disposed = false;
    listWorkspaceConfigurations()
      .then((next) => {
        if (disposed) return;
        setConfigurations(next);
        setLoading(false);
      })
      .catch((cause: unknown) => {
        if (disposed) return;
        setError(errorMessage(cause));
        setLoading(false);
      });
    return () => {
      disposed = true;
    };
  }, []);

  /** Updates a record in place. Opening a workspace must not reshuffle the
   *  sidebar under the pointer — see `withOpenedWorkspace`. */
  const upsert = useCallback((configuration: WorkspaceConfiguration) => {
    setConfigurations((current) => withOpenedWorkspace(current, configuration));
  }, []);

  // A ref, not `busy`: the disabled button only protects once React has
  // re-rendered between clicks, so three clicks in one task created three
  // workspaces. This closes before the first await, whatever React is doing.
  const creating = useRef(false);
  const create = useCallback(
    async (path: string, draft: WorkspaceDraftInput) => {
      if (creating.current) return null;
      creating.current = true;
      setBusy(true);
      setError(null);
      try {
        const created = await createWorkspaceConfiguration(path, draft);
        upsert(created);
        return created;
      } catch (cause: unknown) {
        setError(errorMessage(cause));
        return null;
      } finally {
        creating.current = false;
        setBusy(false);
      }
    },
    [upsert],
  );

  const rename = useCallback(
    async (id: string, name: string) => {
      setError(null);
      try {
        upsert(await renameWorkspaceConfiguration(id, name));
        return true;
      } catch (cause: unknown) {
        setError(errorMessage(cause));
        return false;
      }
    },
    [upsert],
  );

  // The same ref guard `create` uses: a second click before React re-renders
  // would otherwise add a second pane nobody asked for.
  const [addingTerminal, setAddingTerminal] = useState(false);
  const adding = useRef(false);
  const addTerminal = useCallback(
    async (id: string, runtimeId: string | null): Promise<AddTerminalOutcome> => {
      if (adding.current) {
        return { configuration: null, error: "A pane is already being added." };
      }
      adding.current = true;
      setAddingTerminal(true);
      try {
        const grown = await addWorkspaceTerminal(id, runtimeId);
        upsert(grown);
        return { configuration: grown, error: null };
      } catch (cause: unknown) {
        return { configuration: null, error: errorMessage(cause) };
      } finally {
        adding.current = false;
        setAddingTerminal(false);
      }
    },
    [upsert],
  );

  const setTerminalDir = useCallback(
    async (
      id: string,
      terminalConfigurationId: string,
      workingDir: string | null,
    ) => {
      try {
        const configuration = await setTerminalWorkingDir(
          id,
          terminalConfigurationId,
          workingDir,
        );
        upsert(configuration);
        return { configuration, error: null };
      } catch (cause: unknown) {
        return { configuration: null, error: errorMessage(cause) };
      }
    },
    [upsert],
  );

  const deleting = useRef(false);
  const deleteTerminal = useCallback(
    async (
      id: string,
      terminalConfigurationId: string,
    ): Promise<DeleteTerminalOutcome> => {
      if (deleting.current) {
        return {
          configuration: null,
          error: "A terminal is already being deleted.",
        };
      }
      deleting.current = true;
      setError(null);
      try {
        const configuration = await deleteWorkspaceTerminal(
          id,
          terminalConfigurationId,
        );
        upsert(configuration);
        return { configuration, error: null };
      } catch (cause: unknown) {
        const message = errorMessage(cause);
        setError(message);
        return { configuration: null, error: message };
      } finally {
        deleting.current = false;
      }
    },
    [upsert],
  );

  const remove = useCallback(
    async (
      configuration: WorkspaceConfiguration,
      liveSessions = 0,
    ) => {
      if (!(
        await confirmWorkspaceRemoval(
          configuration.name,
          liveSessions,
          configuration.productMode,
        )
      )) {
        return false;
      }
      setError(null);
      try {
        setConfigurations(await deleteWorkspaceConfiguration(configuration.id));
        return true;
      } catch (cause: unknown) {
        setError(errorMessage(cause));
        return false;
      }
    },
    [],
  );

  const open = useCallback(
    async (id: string) => {
      setError(null);
      try {
        const opened = await openWorkspaceConfiguration(id);
        upsert(opened.configuration);
        return opened;
      } catch (cause: unknown) {
        setError(errorMessage(cause));
        return null;
      }
    },
    [upsert],
  );

  const refresh = useCallback(async () => {
    try {
      const latest = await listWorkspaceConfigurations();
      setConfigurations(latest);
      return latest;
    } catch (cause: unknown) {
      setError(errorMessage(cause));
      return [];
    }
  }, []);

  return {
    configurations,
    loading,
    busy,
    error,
    create,
    rename,
    addTerminal,
    addingTerminal,
    deleteTerminal,
    setTerminalDir,
    remove,
    open,
    refresh,
    clearError: useCallback(() => setError(null), []),
  };
}
