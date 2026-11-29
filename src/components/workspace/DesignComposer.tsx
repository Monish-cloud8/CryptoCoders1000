import { useEffect, useRef, useState } from "react";
import { AttachIcon, CloseIcon, SendIcon } from "../Icons";
import { designPrompt } from "../../workspace/browser";
import type { DesignSelection } from "../../types";

type DesignComposerProps = {
  selection: DesignSelection;
  /** Panes a request can go to. Empty means there is nothing running yet. */
  targets: ReadonlyArray<{ id: string; label: string }>;
  onAttach: () => Promise<string | null>;
  onCancel: () => void;
  onSend: (targetId: string, prompt: string) => void;
};

/**
 * What you say about the element you just picked, and who you say it to.
 *
 * The captured markup is shown rather than hidden: this sends a real prompt to
 * a real agent working in your checkout, so what is about to be said should be
 * visible before it is said.
 */
export function DesignComposer({
  selection,
  targets,
  onAttach,
  onCancel,
  onSend,
}: DesignComposerProps) {
  const [instruction, setInstruction] = useState("");
  const [attachment, setAttachment] = useState<string | null>(null);
  const [target, setTarget] = useState(targets[0]?.id ?? "");
  const [attaching, setAttaching] = useState(false);
  const box = useRef<HTMLTextAreaElement>(null);

  useEffect(() => box.current?.focus(), []);

  useEffect(() => {
    if (targets.length > 0 && !targets.some((entry) => entry.id === target)) {
      setTarget(targets[0].id);
    }
  }, [targets, target]);

  const ready = instruction.trim().length > 0 && target.length > 0;

  const send = () => {
    if (!ready) return;
    onSend(
      target,
      designPrompt({
        selector: selection.selector,
        snippet: selection.snippet,
        text: selection.text,
        url: selection.url,
        instruction,
        attachment,
      }),
    );
    // Cleared on send, not on the next selection. Picking stays on after a
    // pick, so resetting there meant any later click on the page wiped a
    // typed paragraph and orphaned a file already copied into
    // .proofstack/attachments.
    setInstruction("");
    setAttachment(null);
  };

  return (
    <div
      className="dcomp"
      role="dialog"
      aria-label="Send this element to an agent"
    >
      <div className="dcomp__head">
        <code className="dcomp__selector" title={selection.selector}>
          {selection.selector}
        </code>
        <button
          type="button"
          className="dcomp__close"
          aria-label="Dismiss"
          onClick={onCancel}
        >
          <CloseIcon size={12} />
        </button>
      </div>

      <pre className="dcomp__snippet">{selection.snippet}</pre>

      <textarea
        ref={box}
        className="dcomp__input"
        rows={3}
        value={instruction}
        placeholder="What should change about this element?"
        aria-label="What should change"
        onChange={(event) => setInstruction(event.target.value)}
        onKeyDown={(event) => {
          if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
            event.preventDefault();
            send();
          }
          if (event.key === "Escape") onCancel();
        }}
      />

      {attachment !== null ? (
        <p className="dcomp__attached">
          {attachment}
          <button
            type="button"
            className="dcomp__unattach"
            onClick={() => setAttachment(null)}
          >
            Remove
          </button>
        </p>
      ) : null}

      <div className="dcomp__foot">
        <button
          type="button"
          className="dcomp__btn"
          disabled={attaching}
          title="Copy a file into the project and reference it"
          onClick={() => {
            setAttaching(true);
            void onAttach()
              .then((path) => {
                if (path !== null) setAttachment(path);
              })
              .finally(() => setAttaching(false));
          }}
        >
          <AttachIcon size={13} />
          {attaching ? "Copying…" : "Attach"}
        </button>

        <select
          className="dcomp__target"
          aria-label="Send to"
          value={target}
          disabled={targets.length === 0}
          onChange={(event) => setTarget(event.target.value)}
        >
          {targets.length === 0 ? (
            <option value="">No running terminal</option>
          ) : (
            targets.map((entry) => (
              <option key={entry.id} value={entry.id}>
                {entry.label}
              </option>
            ))
          )}
        </select>

        <button
          type="button"
          className="dcomp__send"
          disabled={!ready}
          title={
            targets.length === 0
              ? "Start a terminal to send this to an agent."
              : "Send to the selected terminal (⌘↵)"
          }
          onClick={send}
        >
          <SendIcon size={13} />
          Send
        </button>
      </div>
    </div>
  );
}
