import { useEffect } from "react";
import { CheckIcon, PlusIcon, ShieldCheckIcon } from "../Icons";

interface ProofCheckZeroStateProps {
  onCreateWorkspace: () => void;
}

export function ProofCheckZeroState({
  onCreateWorkspace,
}: ProofCheckZeroStateProps) {
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (
        event.target instanceof HTMLInputElement ||
        event.target instanceof HTMLTextAreaElement ||
        event.target instanceof HTMLSelectElement
      ) {
        return;
      }
      if ((event.metaKey || event.ctrlKey) && (event.key === "n" || event.key === "N")) {
        event.preventDefault();
        onCreateWorkspace();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onCreateWorkspace]);

  return (
    <div className="pcheck-zero">
      <div className="pcheck-zero__card">
        <div className="pcheck-zero__icon" aria-hidden="true">
          <ShieldCheckIcon size={24} />
        </div>

        <div className="pcheck-zero__tag">
          <span className="pcheck-zero__tag-dot" aria-hidden="true" />
          <span>Launch Verification</span>
        </div>

        <h1 className="pcheck-zero__title">No workspaces yet</h1>

        <p className="pcheck-zero__description">
          ProofCheck scans a project directory for launch-readiness and security
          issues, then shows the evidence before you release.
        </p>

        <button
          type="button"
          className="pcheck-zero__btn"
          onClick={onCreateWorkspace}
          autoFocus
        >
          <PlusIcon size={14} />
          <span>Create workspace</span>
        </button>

        <div className="pcheck-zero__assurances">
          <span className="pcheck-zero__assurance">
            <CheckIcon size={12} className="pcheck-zero__assurance-icon" />
            Source review
          </span>
          <span className="pcheck-zero__assurance-sep" aria-hidden="true">•</span>
          <span className="pcheck-zero__assurance">
            <CheckIcon size={12} className="pcheck-zero__assurance-icon" />
            Scan history
          </span>
          <span className="pcheck-zero__assurance-sep" aria-hidden="true">•</span>
          <span className="pcheck-zero__assurance">
            <CheckIcon size={12} className="pcheck-zero__assurance-icon" />
            Your projects
          </span>
        </div>
      </div>
    </div>
  );
}
