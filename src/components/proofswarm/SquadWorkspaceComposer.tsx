import { useEffect, useRef } from "react";
import { SendIcon } from "../Icons";
import { canSend, composerAction } from "../../workspace/conversation";

const MAX_ROWS_HEIGHT = 160;

type SquadWorkspaceComposerProps = {
  /** The active Group channel or direct-message handle owns delivery. */
  recipientLabel: string;
  draft: string;
  onDraft: (value: string) => void;
  onSend: () => void;
  sending: boolean;
  /** Interrupt the recipient instead of queueing behind its current turn. */
  urgent: boolean;
  onUrgent: (value: boolean) => void;
  /** How many agents the current target would actually reach. */
  reach: number;
  /**
   * Why a reach of zero is zero, when it is not because the squad is finished —
   * a reopened swarm has not checked its panes yet, and telling the operator
   * everyone has finished would be a guess presented as a fact.
   */
  unreachableReason?: string;
};

/**
 * Floating Composer for directing the Swarm.
 */
export function SquadWorkspaceComposer({
  recipientLabel,
  draft,
  onDraft,
  onSend,
  sending,
  urgent,
  onUrgent,
  reach,
  unreachableReason,
}: SquadWorkspaceComposerProps) {
  const field = useRef<HTMLTextAreaElement>(null);

  // Grow to fit, then scroll. Measured from the real content rather than from
  // a line count, which a wrapped paste would get wrong.
  useEffect(() => {
    const box = field.current;
    if (box === null) return;
    box.style.height = "auto";
    box.style.height = `${Math.min(box.scrollHeight, MAX_ROWS_HEIGHT)}px`;
  }, [draft]);

  return (
    <div className="squad-composer">
      <div className="squad-composer__box" data-urgent={urgent}>
        {/* Textarea Input */}
        <div className="squad-composer__input-wrap">
          <textarea
            ref={field}
            className="squad-composer__input"
            value={draft}
            rows={1}
            placeholder={`Message ${recipientLabel}… (Shift+Enter for new line)`}
            aria-label={`Message ${recipientLabel}`}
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
              if (action !== "send") return;
              event.preventDefault();
              if (canSend(draft, sending) && reach > 0) onSend();
            }}
          />
        </div>

        {/* Bottom Actions Row */}
        <div className="squad-composer__bottom-row">
          <div className="squad-composer__meta">
            {reach > 0 ? (
              <span className="squad-composer__reach">
                <span className="squad-composer__reach-dot" />
                <span>Reaches {reach} {reach === 1 ? "agent" : "agents"}</span>
              </span>
            ) : (
              <span className="squad-composer__unreachable">
                {unreachableReason ?? "No active agents can take delivery."}
              </span>
            )}
          </div>

          <div className="squad-composer__actions">
            <button
              type="button"
              className="squad-composer__urgent"
              aria-pressed={urgent}
              title="Interrupt the recipient immediately"
              onClick={() => onUrgent(!urgent)}
            >
              <span className="squad-composer__urgent-icon" aria-hidden="true">⚡</span>
              <span>Urgent</span>
            </button>

            <button
              type="button"
              className="squad-composer__send"
              disabled={!canSend(draft, sending) || reach === 0}
              onClick={onSend}
              title="Send message (Enter)"
              aria-label="Send message"
            >
              <SendIcon size={14} />
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
