const CURSOR_LEFT = "\u001b[D";
const CURSOR_RIGHT = "\u001b[C";
const BACKSPACE = "\u007f";

/**
 * Builds the byte sequence that makes a terminal line editor behave like a
 * normal text field when the operator highlights part of the current input and
 * presses Backspace/Delete.
 *
 * xterm selections are visual only — the PTY has no concept of them — so the
 * cursor is first moved to the end of the selected span and then one backspace
 * is sent for each selected terminal cell. The cursor therefore lands at the
 * start of the deleted selection, matching ordinary text-editing behavior.
 */
export function selectedInputDeleteSequence(
  startColumn: number,
  endColumn: number,
  cursorColumn: number,
): string | null {
  if (
    !Number.isInteger(startColumn) ||
    !Number.isInteger(endColumn) ||
    !Number.isInteger(cursorColumn) ||
    startColumn < 0 ||
    endColumn <= startColumn ||
    cursorColumn < 0
  ) {
    return null;
  }

  const move =
    cursorColumn > endColumn
      ? CURSOR_LEFT.repeat(cursorColumn - endColumn)
      : cursorColumn < endColumn
        ? CURSOR_RIGHT.repeat(endColumn - cursorColumn)
        : "";

  return move + BACKSPACE.repeat(endColumn - startColumn);
}
