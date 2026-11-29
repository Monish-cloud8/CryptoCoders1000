import { useEffect, useRef, useState } from "react";
import { CheckIcon, CloseIcon, FolderIcon, PlusIcon, ShieldCheckIcon } from "../Icons";
import { errorMessage, pickProjectFolder } from "../../lib/api";
import type { ProjectRecord, ProofCheckWorkspace } from "../../types";
import type { ProofCheckWorkspacesApi } from "../../workspace/useProofCheckWorkspaces";
import "../setup/WorkspaceSetup.css";

interface ProofCheckSetupProps {
  projects: ProjectRecord[];
  api: ProofCheckWorkspacesApi;
  onCancel: () => void;
  onCreated: (workspace: ProofCheckWorkspace) => void;
}

function folderName(path: string): string {
  return path.split(/[/\\]/).filter(Boolean).pop() ?? path;
}

export function ProofCheckSetup({ projects, api, onCancel, onCreated }: ProofCheckSetupProps) {
  const [name, setName] = useState("");
  const [directory, setDirectory] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const [picking, setPicking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const pending = useRef(false);
  const busy = creating || picking;
  const ready = name.trim().length > 0 && directory !== null && !busy;

  const choose = async () => {
    if (pending.current) return;
    pending.current = true;
    setPicking(true);
    setError(null);
    try {
      const picked = await pickProjectFolder();
      if (picked !== null) {
        setDirectory(picked);
        setName((current) => current.trim() ? current : folderName(picked));
      }
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      pending.current = false;
      setPicking(false);
    }
  };

  const create = async () => {
    if (!ready || directory === null || pending.current) return;
    pending.current = true;
    setCreating(true);
    setError(null);
    api.clearError();
    try {
      const workspace = await api.create(name.trim(), directory);
      if (workspace !== null) onCreated(workspace);
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      pending.current = false;
      setCreating(false);
    }
  };

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.defaultPrevented && !pending.current) onCancel();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onCancel]);

  return (
    <section className="workspace-setup workspace-setup--check" aria-labelledby="check-setup-title">
      <header className="workspace-setup__header">
        <span className="workspace-setup__mark" aria-hidden="true"><ShieldCheckIcon size={20} /></span>
        <div className="workspace-setup__heading">
          <h1 id="check-setup-title">New Check workspace</h1>
          <p>A project, its checks, and every scan in one place.</p>
        </div>
        <button type="button" className="workspace-setup__close" aria-label="Cancel workspace setup" disabled={busy} onClick={onCancel}>
          <CloseIcon size={16} />
        </button>
      </header>

      <form onSubmit={(event) => { event.preventDefault(); void create(); }} aria-busy={creating}>
        <fieldset className="workspace-setup__fields" disabled={busy}>
          <div className="workspace-setup__field">
            <label htmlFor="check-project-folder">Project folder</label>
            <button id="check-project-folder" type="button" className="workspace-setup__folder" onClick={() => void choose()} autoFocus>
              <FolderIcon size={19} />
              <span className="workspace-setup__folder-copy">
                <strong>{directory === null ? "Choose a project folder" : folderName(directory)}</strong>
                <span title={directory ?? undefined}>{directory ?? "Select the project you want to check"}</span>
              </span>
              <span className="workspace-setup__folder-action">{picking ? "Opening…" : directory === null ? "Browse…" : "Change"}</span>
            </button>
            {projects.length > 0 ? (
              <div className="workspace-setup__recent">
                <span className="workspace-setup__caption">Recent projects</span>
                <div className="workspace-setup__project-list" role="group" aria-label="Recent projects">
                  {projects.slice(0, 4).map((project) => (
                    <button key={project.id} type="button" title={project.canonicalPath} aria-pressed={directory === project.canonicalPath}
                      onClick={() => { setDirectory(project.canonicalPath); setName(project.name); setError(null); }}>
                      <FolderIcon size={13} /><span>{project.name}</span>
                      {directory === project.canonicalPath ? <CheckIcon size={12} /> : null}
                    </button>
                  ))}
                </div>
              </div>
            ) : null}
          </div>

          <div className="workspace-setup__field">
            <label htmlFor="check-workspace-name">Workspace name</label>
            <input id="check-workspace-name" className="workspace-setup__input" type="text" placeholder="e.g. Website checks" value={name}
              onChange={(event) => setName(event.target.value)} required aria-describedby="check-name-hint" />
            <p id="check-name-hint" className="workspace-setup__hint">Starts with your folder’s name. Make it your own.</p>
          </div>
        </fieldset>

        {error !== null ? <p className="workspace-setup__error" role="alert">{error}</p> : null}

        <div className="workspace-setup__note">
          <ShieldCheckIcon size={16} />
          <p><strong>Choose how to scan next.</strong> Review source and dependencies, or enable the project’s build and tests when you run a scan.</p>
        </div>

        <footer className="workspace-setup__footer">
          <span className="workspace-setup__hint">Creating a workspace won’t start a scan.</span>
          <div className="workspace-setup__actions">
            <button type="button" className="workspace-setup__button" disabled={busy} onClick={onCancel}>Cancel</button>
            <button type="submit" className="workspace-setup__button workspace-setup__button--primary" disabled={!ready}>
              <PlusIcon size={14} />{creating ? "Creating…" : "Create workspace"}
            </button>
          </div>
        </footer>
      </form>
    </section>
  );
}
