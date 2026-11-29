import { useState } from "react";
import { CloseIcon, FileIcon, GlobeIcon, PlusIcon } from "../Icons";
import {
  MAX_CONTEXT_ITEMS,
  addContextItem,
  removeContextItem,
  type SquadWizardDraft,
} from "../../workspace/squadWizard";

type SquadWizardContextProps = {
  draft: SquadWizardDraft;
  onDraftChange: (
    change: (current: SquadWizardDraft) => SquadWizardDraft,
  ) => void;
};

/**
 * Whatever else the squad should have in hand.
 *
 * Supporting context is a list because it is one: a textarea of
 * newline-separated entries cannot say which line was a link, and cannot let
 * one be removed without re-editing the others. An entry is a path inside the
 * project or a link, and nothing here reads a file or opens a connection — what
 * is attached is handed to the agents as text for their own tools.
 *
 * The heading and the count live on the disclosure in the wizard, so this is
 * only the body it opens onto.
 */
export function SquadWizardContext({
  draft,
  onDraftChange,
}: SquadWizardContextProps) {
  const [entry, setEntry] = useState("");
  const [contextError, setContextError] = useState<string | null>(null);

  const add = () => {
    const result = addContextItem(draft.contextItems, entry);
    if (result.error !== null) {
      setContextError(result.error);
      return;
    }
    setContextError(null);
    setEntry("");
    onDraftChange((current) => ({ ...current, contextItems: result.items }));
  };

  return (
    <div className="sqcontext__body">
      <div className="sqcontext__add">
        <input
          className="sqcontext__input"
          type="text"
          value={entry}
          placeholder="docs/brand.md, or https://github.com/acme/brand"
          aria-label="Path or link to attach"
          aria-invalid={contextError !== null}
          onChange={(event) => {
            setEntry(event.target.value);
            if (contextError !== null) setContextError(null);
          }}
          // Enter adds the entry: there is one field and one thing it does.
          onKeyDown={(event) => {
            if (event.key !== "Enter") return;
            event.preventDefault();
            add();
          }}
        />
        <button
          type="button"
          className="sqcontext__attach"
          disabled={entry.trim() === ""}
          onClick={add}
        >
          <PlusIcon size={12} />
          Attach
        </button>
      </div>

      {contextError !== null ? (
        <p className="wnote wnote--bad" role="alert">
          {contextError}
        </p>
      ) : null}

      {draft.contextItems.length === 0 ? (
        <p className="swarm-block__hint">
          Project paths are read from this folder; links are handed to the
          agents to fetch themselves.
        </p>
      ) : (
        <ul className="sqcontext">
          {draft.contextItems.map((item, index) => (
            <li key={`${item.kind}:${item.value}`} className="sqcontext__item">
              <span className="sqcontext__kind" aria-hidden="true">
                {item.kind === "url" ? (
                  <GlobeIcon size={12} />
                ) : (
                  <FileIcon size={12} />
                )}
              </span>
              <span className="sqcontext__value" title={item.value}>
                {item.value}
              </span>
              <span className="visually-hidden">
                {item.kind === "url" ? "Link" : "Project path"}
              </span>
              <button
                type="button"
                className="sqcontext__remove"
                aria-label={`Remove ${item.value}`}
                onClick={() =>
                  onDraftChange((current) => ({
                    ...current,
                    contextItems: removeContextItem(current.contextItems, index),
                  }))
                }
              >
                <CloseIcon size={12} />
              </button>
            </li>
          ))}
        </ul>
      )}

      {/* Said out loud because it is the difference between a link that works
          and one that quietly does nothing. */}
      <p className="swarm-block__hint">
        {draft.contextItems.length} of {MAX_CONTEXT_ITEMS} attached ·
        project-relative paths or full links
      </p>
    </div>
  );
}
