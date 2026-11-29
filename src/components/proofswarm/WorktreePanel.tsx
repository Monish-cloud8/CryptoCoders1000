import { useCallback, useEffect, useState } from "react";
import {
  acknowledgeSwarmDirtyCheckout,
  archiveSwarmOrphan,
  cleanupSwarmWorktree,
  errorMessage,
  getSwarmWorkspaceState,
  prepareSwarmWorkspaces,
  deleteSwarmOrphan,
} from "../../lib/api";
import type { SwarmWorkspaceState } from "../../types";

export function WorktreePanel({ workspaceId, onReady }: { workspaceId: string; onReady?: (ready: boolean) => void }) {
  const [state, setState] = useState<SwarmWorkspaceState | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [acknowledged, setAcknowledged] = useState(false);

  const refresh = useCallback(async () => {
    try {
      setState(await getSwarmWorkspaceState(workspaceId));
    } catch {
      setState(null);
    }
  }, [workspaceId]);

  useEffect(() => {
    void refresh();
    const timer = window.setInterval(() => { if (!document.hidden) void refresh(); }, 2_000);
    return () => window.clearInterval(timer);
  }, [refresh]);

  useEffect(() => {
    onReady?.(state?.preview?.alreadyPrepared ?? false);
  }, [onReady, state?.preview?.alreadyPrepared]);

  const act = async (action: () => Promise<SwarmWorkspaceState>) => {
    setBusy(true);
    setError(null);
    try {
      setState(await action());
    } catch (cause: unknown) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  };

  if (state?.preview === null || state === null) return null;
  const preview = state.preview;
  const dirtyBlocked =
    preview.requiresDirtyAcknowledgement && !acknowledged;

  return (
    <section className="swarm-worktrees" aria-labelledby="swarm-worktrees-title">
      <div className="swarm-section-head">
        <div>
          <span className="swarm-section-head__step">Workspace isolation</span>
          <h2 id="swarm-worktrees-title">Prepare agent workspaces</h2>
          <p>Each writable assignment gets its own branch and app-managed Git worktree.</p>
        </div>
        <span className="swarm-status-chip">
          {preview.alreadyPrepared ? "Prepared" : `${preview.writableTaskIds.length} isolated`}
        </span>
      </div>

      {preview.dirtyFiles.length > 0 ? (
        <div className="swarm-dirty" role="status">
          <strong>Primary checkout has local changes</strong>
          <p>ProofSwarm will not commit, stash, reset, or discard them. Commit yourself, stash yourself, or proceed from HEAD <code>{preview.baseCommit.slice(0, 10)}</code>.</p>
          <ul>{preview.dirtyFiles.map((file) => <li key={file}>{file}</li>)}</ul>
          <label>
            <input
              type="checkbox"
              checked={acknowledged}
              onChange={(event) => setAcknowledged(event.currentTarget.checked)}
            />
            Proceed from this exact HEAD; leave my checkout untouched
          </label>
          <button
            type="button"
            className="swarm-secondary"
            disabled={!acknowledged || busy}
            onClick={() => void act(() => acknowledgeSwarmDirtyCheckout(
              workspaceId,
              preview.proposalId,
              preview.proposalVersion,
              preview.baseCommit,
            ))}
          >
            Record acknowledgement
          </button>
        </div>
      ) : null}

      {error !== null ? <p className="mcv__error" role="alert">{error}</p> : null}

      <div className="swarm-worktree-grid">
        {state.worktrees.map((record) => (
          <article className="swarm-worktree-card" key={record.id} data-state={record.state}>
            <header><strong>{record.taskId}</strong><span>{record.state}</span></header>
            <dl>
              <div><dt>Branch</dt><dd>{record.branch}</dd></div>
              <div><dt>Base</dt><dd>{record.baseCommit.slice(0, 12)}</dd></div>
              <div><dt>Head</dt><dd>{record.headCommit.slice(0, 12)}</dd></div>
              <div><dt>Path</dt><dd title={record.path}>{record.path}</dd></div>
            </dl>
            {record.state === "active" ? (
              <button
                type="button"
                className="swarm-secondary"
                disabled={busy}
                onClick={() => {
                  const confirmed = window.confirm("Remove this clean worktree? If its commits are unmerged, ProofSwarm preserves the branch. Dirty files are never discarded.");
                  if (confirmed) void act(() => cleanupSwarmWorktree(workspaceId, record.id, true));
                }}
              >Clean up</button>
            ) : null}
          </article>
        ))}
      </div>

      {preview.readOnlyTaskIds.length > 0 ? (
        <p className="swarm-readonly">Read-only assignments: {preview.readOnlyTaskIds.join(", ")}. They receive no writable worktree.</p>
      ) : null}

      {state.orphans.length > 0 ? (
        <div className="swarm-orphans">
          <h3>Recovered workspaces</h3>
          {state.orphans.map((orphan) => (
            <div key={orphan.path}>
              <span>{orphan.branch ?? "Detached"}</span><code>{orphan.path}</code>
              <span className="swarm-orphan-actions">
                <button type="button" onClick={() => void act(() => archiveSwarmOrphan(workspaceId, orphan.path))}>Archive</button>
                <button type="button" onClick={() => void act(() => deleteSwarmOrphan(workspaceId, orphan.path, window.confirm("Remove this clean worktree? Unmerged branches are preserved and dirty files are never discarded.")))}>Delete…</button>
              </span>
            </div>
          ))}
        </div>
      ) : null}

      {!preview.alreadyPrepared ? (
        <button
          type="button"
          className="mcv__primary swarm-prepare"
          disabled={busy || dirtyBlocked}
          onClick={() => void act(() => prepareSwarmWorkspaces(workspaceId, preview.proposalId, preview.proposalVersion))}
        >
          {busy ? "Preparing…" : "Prepare workspaces"}
        </button>
      ) : null}
    </section>
  );
}
