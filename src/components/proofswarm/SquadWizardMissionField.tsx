import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { VoiceButton } from "../VoiceButton";
import { FileIcon } from "../Icons";
import { errorMessage, searchProjectPaths } from "../../lib/api";
import {
  activeMention,
  applyMention,
  attachedPaths,
  MAX_MISSION_CHARS,
  missionSegments,
  type MentionToken,
} from "../../workspace/squadWizard";

type SquadWizardMissionFieldProps = {
  /** The recorded project the `@`-picker searches. */
  projectId: string;
  mission: string;
  /** Paths the picker resolved, which is what a chip is drawn for. */
  accepted: string[];
  onChange: (mission: string, accepted: string[]) => void;
};

/** As many paths as fit the picker without it becoming a file tree. */
const PICKER_LIMIT = 8;

/**
 * A keystroke is not a search: this is long enough that typing a path does not
 * fire one walk per character, and short enough to feel like the same gesture.
 */
const SEARCH_DELAY_MS = 120;

/**
 * The mission box: a textarea, the `@`-picker over it, and dictation.
 *
 * Chips are drawn on a layer behind the textarea rather than replacing it with
 * a contenteditable, because the textarea is what makes selection, undo, IME
 * and dictation work — a rich editor here would reimplement all four badly.
 * The layer must reproduce the text exactly, which is why `missionSegments`
 * returns every character rather than only the mentions.
 */
export function SquadWizardMissionField({
  projectId,
  mission,
  accepted,
  onChange,
}: SquadWizardMissionFieldProps) {
  const area = useRef<HTMLTextAreaElement | null>(null);
  const ghost = useRef<HTMLDivElement | null>(null);
  const [mention, setMention] = useState<MentionToken | null>(null);
  /** A token the picker stays shut on — dismissed with Escape, or accepted. */
  const [dismissed, setDismissed] = useState<MentionToken | null>(null);
  const [results, setResults] = useState<string[]>([]);
  const [highlight, setHighlight] = useState(0);
  const [searching, setSearching] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);
  const [pendingCaret, setPendingCaret] = useState<number | null>(null);
  /** What the mission held when the microphone opened. */
  const dictationBase = useRef("");

  const query = mention === null ? null : mention.query;

  // A path the picker resolved stays a chip only while the text still says it,
  // so deleting the words is how a chip is removed.
  const setText = (next: string) => {
    const bounded = Array.from(next).slice(0, MAX_MISSION_CHARS).join("");
    onChange(bounded, attachedPaths(bounded, accepted));
  };

  const syncMention = (text: string, caret: number) => {
    const token = activeMention(text, caret);
    if (
      token !== null &&
      dismissed !== null &&
      dismissed.start === token.start &&
      dismissed.query === token.query
    ) {
      setMention(null);
      return;
    }
    setDismissed(null);
    setMention(token);
  };

  useEffect(() => {
    if (query === null) {
      setResults([]);
      setSearchError(null);
      setSearching(false);
      return;
    }
    // Cancelling on the way out is also what stops a slow answer to an old
    // query landing on top of a newer one.
    let cancelled = false;
    setSearching(true);
    const timer = setTimeout(() => {
      searchProjectPaths(projectId, query, PICKER_LIMIT)
        .then((paths) => {
          if (cancelled) return;
          setResults(paths);
          setHighlight(0);
          setSearchError(null);
        })
        .catch((cause: unknown) => {
          if (cancelled) return;
          setResults([]);
          setSearchError(errorMessage(cause));
        })
        .finally(() => {
          if (!cancelled) setSearching(false);
        });
    }, SEARCH_DELAY_MS);

    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [projectId, query]);

  // The caret is placed after the controlled value has been written, because
  // setting it in the same tick would be overwritten by React's own update.
  useLayoutEffect(() => {
    if (pendingCaret === null) return;
    const node = area.current;
    if (node !== null) {
      node.focus();
      node.setSelectionRange(pendingCaret, pendingCaret);
    }
    setPendingCaret(null);
  }, [pendingCaret]);

  const accept = (path: string) => {
    if (mention === null) return;
    const applied = applyMention(mission, mention, path);
    onChange(applied.text, attachedPaths(applied.text, [...accepted, path]));
    setMention(null);
    // Accepting mid-sentence leaves the caret against the path it just wrote,
    // which is a token the picker would otherwise reopen on. The finished
    // mention counts as dismissed until the operator edits it again.
    setDismissed({
      start: mention.start,
      end: mention.start + 1 + path.length,
      query: path,
    });
    setPendingCaret(applied.caret);
  };

  const onKeyDown = (event: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (mention === null) return;
    if (event.key === "Escape") {
      // The wizard closes on Escape from the window, so a picker that only
      // hid itself would also cancel the whole setup.
      event.preventDefault();
      event.stopPropagation();
      setDismissed(mention);
      setMention(null);
      return;
    }
    if (results.length === 0) return;
    if (event.key === "ArrowDown") {
      event.preventDefault();
      setHighlight((current) => (current + 1) % results.length);
      return;
    }
    if (event.key === "ArrowUp") {
      event.preventDefault();
      setHighlight((current) => (current - 1 + results.length) % results.length);
      return;
    }
    if (event.key === "Enter" || event.key === "Tab") {
      event.preventDefault();
      accept(results[highlight]);
    }
  };

  const attached = attachedPaths(mission, accepted);
  const open = mention !== null;

  return (
    <div className="sqmission">
      <div className="sqmission__field">
        {/* Behind the textarea, purely visual, and never announced: the
            textarea is the accessible control and holds the same text. */}
        <div className="sqmission__ghost" ref={ghost} aria-hidden="true">
          {missionSegments(mission, accepted).map((segment, index) =>
            segment.kind === "mention" ? (
              <mark key={index} className="sqmission__chip">
                {segment.value}
              </mark>
            ) : (
              <span key={index}>{segment.value}</span>
            ),
          )}
          {"\n"}
        </div>

        <textarea
          ref={area}
          className="sqmission__input"
          value={mission}
          placeholder="Improve the checkout flow in @src. Handle failed payments and verify the complete purchase journey."
          aria-label="Swarm mission"
          aria-expanded={open}
          aria-controls={open ? "squad-mention-picker" : undefined}
          aria-activedescendant={
            open && results.length > 0
              ? `squad-mention-${highlight}`
              : undefined
          }
          onChange={(event) => {
            setText(event.target.value);
            syncMention(event.target.value, event.target.selectionStart);
          }}
          onKeyDown={onKeyDown}
          onKeyUp={(event) =>
            syncMention(
              event.currentTarget.value,
              event.currentTarget.selectionStart,
            )
          }
          onClick={(event) =>
            syncMention(
              event.currentTarget.value,
              event.currentTarget.selectionStart,
            )
          }
          onBlur={() => setMention(null)}
          onScroll={(event) => {
            if (ghost.current !== null) {
              ghost.current.scrollTop = event.currentTarget.scrollTop;
            }
          }}
        />

        {open ? (
          <div
            className="sqpicker"
            id="squad-mention-picker"
            role="listbox"
            aria-label="Project files and folders"
          >
            {searchError !== null ? (
              <p className="sqpicker__note sqpicker__note--bad">{searchError}</p>
            ) : results.length === 0 ? (
              <p className="sqpicker__note">
                {searching
                  ? "Searching this project…"
                  : mention.query === ""
                    ? "This project has nothing to attach."
                    : `Nothing matches “${mention.query}”.`}
              </p>
            ) : (
              results.map((path, index) => (
                <button
                  key={path}
                  type="button"
                  id={`squad-mention-${index}`}
                  className="sqpicker__option"
                  role="option"
                  aria-selected={index === highlight}
                  data-active={index === highlight}
                  // Down rather than click, and default prevented, so the
                  // textarea never loses focus and the caret stays where the
                  // accepted path is about to go.
                  onMouseDown={(event) => {
                    event.preventDefault();
                    accept(path);
                  }}
                  onMouseEnter={() => setHighlight(index)}
                >
                  <FileIcon size={12} />
                  {path}
                </button>
              ))
            )}
          </div>
        ) : null}
      </div>

      <div className="sqmission__tools">
        <VoiceButton
          onTranscript={(text) => setText(dictationBase.current + text)}
          // The transcript is replaced as the engine corrects itself, so what
          // was already written is remembered here and dictation is appended
          // to it rather than replacing the mission.
          onListening={(listening) => {
            if (!listening) return;
            const existing = mission.replace(/\s+$/, "");
            dictationBase.current = existing === "" ? "" : `${existing} `;
          }}
        />
        <span className="sqmission__hint">
          {open
            ? "↑ ↓ to choose · Enter to attach · Esc to dismiss"
            : "Type @ to attach a file or folder from this project."}
        </span>
        <span className="sqmission__count">
          {attached.length === 0
            ? "No paths"
            : `${attached.length} path${attached.length === 1 ? "" : "s"}`}
          {` · ${Array.from(mission).length.toLocaleString()} / ${MAX_MISSION_CHARS.toLocaleString()} characters`}
        </span>
      </div>
    </div>
  );
}
