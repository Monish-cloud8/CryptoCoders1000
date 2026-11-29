import { useCallback, useEffect, useId, useRef, useState } from "react";
import { AgentIcon } from "../AgentIcon";
import { PlusIcon } from "../Icons";
import { addPaneChoices } from "../../workspace/setup";
import type { RuntimeDetection } from "../../types";

export interface AddPaneApi {
  /** What detection found. Null until the first pass finishes. */
  runtimes: RuntimeDetection[] | null;
  /** Why another pane cannot be added, or null when one can. */
  refusal: string | null;
  /** True while Rust is saving the pane. */
  busy: boolean;
  /** The last failure, so the menu says what went wrong where it happened. */
  error: string | null;
  /** The selected coding agent. Resolves once the grid has grown. */
  onAdd: (runtimeId: string | null) => Promise<boolean>;
}

/**
 * Add one terminal to the workspace already on screen.
 *
 * A dropdown rather than a dialog on purpose: adding a pane is a one-question
 * decision — which agent — and a modal over the grid would hide the six
 * terminals the answer depends on. It sits beside the view cluster because
 * that is where the rest of "what is in this window" lives.
 *
 * Selecting an agent saves the pane and the open-workspace flow starts it
 * immediately, so the new grid cell is ready without another click.
 */
export function AddPaneMenu({ runtimes, refusal, busy, error, onAdd }: AddPaneApi) {
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLDivElement | null>(null);
  const first = useRef<HTMLButtonElement | null>(null);
  const menuId = useId();
  const headingId = `${menuId}-heading`;

  const close = useCallback(() => setOpen(false), []);

  // Click-away and Escape, the way every other popover in the shell closes.
  useEffect(() => {
    if (!open) return;
    const onDown = (event: MouseEvent) => {
      if (!anchor.current?.contains(event.target as Node)) close();
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") close();
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open, close]);

  // Opening with the keyboard has to land somewhere, and the first agent is
  // the answer most of the time.
  useEffect(() => {
    if (open) first.current?.focus();
  }, [open]);

  const choices = addPaneChoices(runtimes);
  const full = refusal !== null;

  return (
    <div className="addpane" ref={anchor}>
      <button
        type="button"
        className="tbar__btn"
        onClick={() => setOpen((current) => !current)}
        disabled={busy}
        aria-expanded={open}
        aria-haspopup="dialog"
        aria-controls={open ? menuId : undefined}
        // The refusal is the tooltip rather than a disabled button, so the
        // reason is readable instead of merely implied by a dead control.
        title={refusal ?? "Add a terminal to this workspace"}
        aria-label="Add a terminal"
      >
        <PlusIcon size={16} />
      </button>

      {/* A dialog rather than an ARIA menu, matching the other popovers in the
          shell: the rows are ordinary buttons that Tab reaches, and a
          role="menu" that does not answer to arrow keys is a worse promise
          than no promise. */}
      {open ? (
        <div
          className="addpane__menu"
          id={menuId}
          role="dialog"
          aria-labelledby={headingId}
        >
          <p className="addpane__question" id={headingId}>
            With what coding agent do you want this terminal to be?
          </p>

          {full ? (
            <p className="addpane__note" role="status">
              {refusal}
            </p>
          ) : choices.length === 0 ? (
            <p className="addpane__note" role="status">
              No coding agent on this machine can be launched right now.
            </p>
          ) : null}

          {full || choices.length === 0 ? null : (
            <ul className="addpane__list">
              {choices.map((choice, index) => (
                <li key={choice.runtimeId}>
                  <button
                    type="button"
                    className="addpane__row"
                    ref={index === 0 ? first : undefined}
                    disabled={busy}
                    onClick={() => {
                      void onAdd(choice.runtimeId).then((added) => {
                        // A failure keeps the menu open with its reason under
                        // the question, rather than closing over the error.
                        if (added) close();
                      });
                    }}
                  >
                    <span className="addpane__glyph" aria-hidden="true">
                      <AgentIcon iconKey={choice.iconKey} size={14} colored />
                    </span>
                    <span className="addpane__label">{choice.label}</span>
                    {choice.note === null ? null : (
                      <span className="addpane__hint">{choice.note}</span>
                    )}
                  </button>
                </li>
              ))}
            </ul>
          )}

          {error === null ? null : (
            <p className="addpane__error" role="alert">
              {error}
            </p>
          )}
        </div>
      ) : null}
    </div>
  );
}
