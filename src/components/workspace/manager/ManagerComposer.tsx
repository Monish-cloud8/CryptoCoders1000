import { useEffect, useRef } from "react";
import { VoiceButton } from "../../VoiceButton";
import { AttachIcon, FolderIcon, SendIcon, SlidersIcon, StopIcon } from "../../Icons";
import {
  COMPOSER_PLACEHOLDER,
  canSend,
  composerAction,
} from "../../../workspace/conversation";

type ManagerComposerProps = {
  draft: string;
  working: boolean;
  /** The compact line: model · autonomy · agent ceiling. */
  summary: string;
  projectName: string;
  onDraft: (text: string) => void;
  onSend: () => void;
  onStop: () => void;
  onOpenSettings: () => void;
  onAttach: () => void;
  /** Passed straight to the mic, for the orb above the empty timeline. */
  onListening?: (listening: boolean) => void;
};

const MAX_ROWS_HEIGHT = 220;

/**
 * The one thing on the screen the user always needs.
 *
 * Enter sends and Shift+Enter breaks the line, because a description of a bug
 * is usually one sentence and a pasted log is usually forty. It grows with the
 * text up to a ceiling and then scrolls, so a long paste never pushes the
 * conversation off the screen.
 */
export function ManagerComposer({
  draft,
  working,
  summary,
  projectName,
  onDraft,
  onSend,
  onStop,
  onOpenSettings,
  onAttach,
  onListening,
}: ManagerComposerProps) {
  const input = useRef<HTMLTextAreaElement>(null);

  // Grow to fit, then scroll. Measured from the real content rather than from
  // a line count, which a wrapped paste would get wrong.
  useEffect(() => {
    const field = input.current;
    if (field === null) return;
    field.style.height = "auto";
    field.style.height = `${Math.min(field.scrollHeight, MAX_ROWS_HEIGHT)}px`;
  }, [draft]);

  return (
    <div className="mcv__composer">
      <div className="mcv__composer-box">
        <textarea
          ref={input}
          className="mcv__input"
          value={draft}
          rows={1}
          placeholder={COMPOSER_PLACEHOLDER}
          aria-label="Message the FlagForge AI Manager"
          onChange={(event) => onDraft(event.currentTarget.value)}
          onKeyDown={(event) => {
            const action = composerAction({
              key: event.key,
              shiftKey: event.shiftKey,
              altKey: event.altKey,
              ctrlKey: event.ctrlKey,
              metaKey: event.metaKey,
              isComposing: event.nativeEvent.isComposing,
            });
            if (action === "send") {
              event.preventDefault();
              if (canSend(draft, working)) onSend();
            }
          }}
        />

        <div className="mcv__composer-bar">
          <button
            type="button"
            className="mcv__icon-btn"
            title="Attach a file's path to this message"
            aria-label="Attach a file"
            onClick={onAttach}
          >
            <AttachIcon size={14} />
          </button>
          {/* Dictation writes into the same draft the keyboard does, so the
              transcript can be corrected before it is sent. */}
          <VoiceButton onTranscript={onDraft} onListening={onListening} />
          <span className="mcv__chip mcv__chip--quiet" title="The project every assignment runs in">
            <FolderIcon size={11} />
            {projectName}
          </span>

          <span className="mcv__spacer" />

          <button
            type="button"
            className="mcv__chip mcv__chip--button"
            onClick={onOpenSettings}
            title="Manager model, autonomy, agent limit and protected paths"
          >
            <SlidersIcon size={11} />
            {summary}
          </button>

          {working ? (
            <button
              type="button"
              className="mcv__send mcv__send--stop"
              onClick={onStop}
            >
              <StopIcon size={14} />
              Stop
            </button>
          ) : (
            <button
              type="button"
              className="mcv__send"
              disabled={!canSend(draft, working)}
              onClick={onSend}
            >
              <SendIcon size={14} />
              Send
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
