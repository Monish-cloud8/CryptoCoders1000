import { useEffect, useMemo, useRef, useState } from "react";
import { SearchIcon } from "./Icons";
import {
  GROUP_LABELS,
  filterCommands,
  groupCommands,
  moveSelection,
  type PaletteCommand,
} from "../workspace/palette";

type CommandPaletteProps = {
  open: boolean;
  commands: readonly PaletteCommand[];
  onClose: () => void;
};

/**
 * ⌘K — go anywhere, do the few things worth a shortcut.
 *
 * Everything it offers is something already reachable by clicking; this exists
 * so a workspace with twelve panes across four workspaces is navigable by
 * typing rather than by hunting.
 */
export function CommandPalette({ open, commands, onClose }: CommandPaletteProps) {
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);

  const results = useMemo(
    () => filterCommands(commands, query),
    [commands, query],
  );
  const sections = useMemo(() => groupCommands(results), [results]);
  /** Flat order, so arrow keys cross section headings without noticing them. */
  const flat = useMemo(
    () => sections.flatMap((section) => section.commands),
    [sections],
  );

  // Opening is always a fresh start: a palette that remembers last time's
  // query makes you clear it before you can type.
  useEffect(() => {
    if (!open) return;
    setQuery("");
    setSelected(0);
    input.current?.focus();
  }, [open]);

  useEffect(() => setSelected(0), [query]);

  // Keeps the highlighted row on screen when arrowing past the fold.
  useEffect(() => {
    list.current
      ?.querySelector('[data-selected="true"]')
      ?.scrollIntoView({ block: "nearest" });
  }, [selected]);

  if (!open) return null;

  const run = (command: PaletteCommand | undefined) => {
    if (command === undefined) return;
    onClose();
    command.run();
  };

  return (
    <div
      className="pal"
      role="dialog"
      aria-modal="true"
      aria-label="Command palette"
      // Bound to the dialog rather than the input, so Escape and the arrows
      // keep working once focus has moved onto a row.
      onKeyDown={(event) => {
        if (event.key === "Tab") {
          // aria-modal says the rest of the page is inert, so Tab must not
          // walk out into it. The rows are listbox options driven by the
          // arrows, which leaves the input as the only tab stop.
          event.preventDefault();
          input.current?.focus();
          return;
        }
        if (event.key === "Escape") {
          event.preventDefault();
          onClose();
        }
        if (event.key === "ArrowDown") {
          event.preventDefault();
          setSelected((current) => moveSelection(flat.length, current, 1));
        }
        if (event.key === "ArrowUp") {
          event.preventDefault();
          setSelected((current) => moveSelection(flat.length, current, -1));
        }
        if (event.key === "Enter") {
          event.preventDefault();
          run(flat[selected]);
        }
      }}
      onPointerDown={(event) => {
        // Clicking the backdrop dismisses; clicking the panel must not.
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div className="pal__panel">
        <div className="pal__search">
          <SearchIcon size={14} />
          <input
            ref={input}
            className="pal__input"
            value={query}
            placeholder="Go to a workspace, a pane, or an action…"
            aria-label="Search commands"
            aria-controls="pal-results"
            aria-activedescendant={
              flat[selected] === undefined ? undefined : `pal-option-${selected}`
            }
            spellCheck={false}
            onChange={(event) => setQuery(event.target.value)}
          />
        </div>

        <div className="pal__results" id="pal-results" ref={list} role="listbox">
          {flat.length === 0 ? (
            <p className="pal__empty">Nothing matches that.</p>
          ) : (
            sections.map((section) => (
              <div key={section.group} className="pal__section">
                <p className="pal__heading">{GROUP_LABELS[section.group]}</p>
                {section.commands.map((command) => {
                  const index = flat.indexOf(command);
                  return (
                    <button
                      key={command.id}
                      id={`pal-option-${index}`}
                      type="button"
                      role="option"
                      tabIndex={-1}
                      aria-selected={index === selected}
                      data-selected={index === selected}
                      className="pal__row"
                      onPointerEnter={() => setSelected(index)}
                      onClick={() => run(command)}
                    >
                      <span className="pal__title">{command.title}</span>
                      {command.detail !== null ? (
                        <span className="pal__detail">{command.detail}</span>
                      ) : null}
                    </button>
                  );
                })}
              </div>
            ))
          )}
        </div>

        <p className="pal__hint">
          <kbd>↑</kbd>
          <kbd>↓</kbd> to move · <kbd>↵</kbd> to run · <kbd>esc</kbd> to close
        </p>
      </div>
    </div>
  );
}
