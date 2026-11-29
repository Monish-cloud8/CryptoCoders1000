import { useRef, useState } from "react";
import { AlertIcon } from "../../Icons";
import {
  canSkip,
  canSubmitAnswer,
  emptyDraft,
  optionKeyMove,
  toggleOption,
  type QuestionDraft,
} from "../../../workspace/conversation";
import type { ClarificationQuestion } from "../../../types";

type ClarificationCardProps = {
  question: ClarificationQuestion;
  busy: boolean;
  onSubmit: (selected: string[], custom: string | null) => void;
  onSkip: () => void;
};

/**
 * A question asked inside the conversation, answered inside the conversation.
 *
 * FlagForge AI's own take on inline structured questions: graphite cards in the
 * timeline rather than a modal over it, because the point is that the user does
 * not lose the thread of what they asked for.
 *
 * A blocking question has no Skip. That is not a UI nicety — it is the reason
 * "delete everything" cannot become a running agent.
 */
export function ClarificationCard({
  question,
  busy,
  onSubmit,
  onSkip,
}: ClarificationCardProps) {
  const [draft, setDraft] = useState<QuestionDraft>(emptyDraft);
  const [focused, setFocused] = useState(0);
  const options = useRef<Array<HTMLButtonElement | null>>([]);

  const answered = question.answeredAt !== null;
  const multiple = question.type === "multipleChoice";

  return (
    <section
      className="mcv__question-card"
      data-blocking={question.blocking}
      data-answered={answered}
      aria-label={question.question}
    >
      <header className="mcv__question-head">
        <span className="mcv__label">
          {question.blocking ? "Needs an answer" : "Optional"}
        </span>
        <h3 className="mcv__question-title">{question.question}</h3>
        {question.description.length > 0 ? (
          <p className="mcv__quiet">{question.description}</p>
        ) : null}
      </header>

      {question.options.length > 0 ? (
        <ul
          className="mcv__options"
          role={multiple ? "group" : "radiogroup"}
          onKeyDown={(event) => {
            const next = optionKeyMove(
              event.key,
              focused,
              question.options.length,
            );
            if (next === null) return;
            event.preventDefault();
            setFocused(next);
            options.current[next]?.focus();
          }}
        >
          {question.options.map((option, index) => {
            const chosen = draft.selected.includes(option.id);
            return (
              <li key={option.id}>
                <button
                  ref={(element) => {
                    options.current[index] = element;
                  }}
                  type="button"
                  className="mcv__option"
                  role={multiple ? "checkbox" : "radio"}
                  aria-checked={chosen}
                  disabled={answered || busy}
                  tabIndex={index === focused ? 0 : -1}
                  onFocus={() => setFocused(index)}
                  onClick={() =>
                    setDraft((current) => toggleOption(question, current, option.id))
                  }
                >
                  <span className="mcv__option-mark" aria-hidden="true" />
                  <span className="mcv__option-body">
                    <span className="mcv__option-label">{option.label}</span>
                    {option.description.length > 0 ? (
                      <span className="mcv__option-note">{option.description}</span>
                    ) : null}
                  </span>
                </button>
              </li>
            );
          })}
        </ul>
      ) : null}

      {question.allowCustomAnswer && !answered ? (
        <label className="mcv__custom">
          <span className="mcv__label">
            {question.options.length > 0 ? "Or say it in your own words" : "Your answer"}
          </span>
          <textarea
            rows={question.options.length > 0 ? 2 : 3}
            value={draft.custom}
            disabled={busy}
            placeholder={
              question.options.length > 0
                ? "Something else…"
                : "What should be different once this is done?"
            }
            onChange={(event) =>
              setDraft((current) => ({
                ...current,
                custom: event.currentTarget.value,
              }))
            }
          />
        </label>
      ) : null}

      {answered ? (
        <p className="mcv__quiet">Answered.</p>
      ) : (
        <div className="mcv__question-actions">
          <button
            type="button"
            className="mcv__primary"
            disabled={busy || !canSubmitAnswer(question, draft)}
            onClick={() =>
              onSubmit(
                draft.selected,
                draft.custom.trim().length > 0 ? draft.custom.trim() : null,
              )
            }
          >
            Submit answer
          </button>
          {canSkip(question) ? (
            <button
              type="button"
              className="mcv__secondary"
              disabled={busy}
              onClick={onSkip}
            >
              Skip
            </button>
          ) : (
            <span className="mcv__question-note">
              <AlertIcon size={12} />
              Nothing starts until this is answered.
            </span>
          )}
        </div>
      )}
    </section>
  );
}
