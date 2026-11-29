import { useCallback, useEffect, useRef, useState } from "react";
import { PlusIcon, TrashIcon } from "../Icons";
import {
  addNote,
  boardKey,
  defaultView,
  editNote,
  emptyBoard,
  moveNote,
  panBy,
  parseBoard,
  pruneEmpty,
  removeNote,
  toBoard,
  zoomAt,
  type CanvasBoard,
} from "../../workspace/canvas";

type CanvasPanelProps = {
  projectId: string;
};

/** One wheel notch. Small, so trackpad zoom is not violent. */
const ZOOM_STEP = 1.0015;

/**
 * A board to park thinking on while agents work.
 *
 * Alpha, and honestly scoped: pan, zoom, and notes you can drag and type in.
 * It persists per project in the app's own storage, so it is not a scratch pad
 * that vanishes when you switch workspaces — but it is also not pretending to
 * be a diagramming tool.
 */
export function CanvasPanel({ projectId }: CanvasPanelProps) {
  const [board, setBoard] = useState<CanvasBoard>(emptyBoard);
  const [editing, setEditing] = useState<string | null>(null);
  const surface = useRef<HTMLDivElement>(null);
  const drag = useRef<
    { kind: "pan" | "note"; id?: string; x: number; y: number } | null
  >(null);
  const nextId = useRef(0);

  // One board per project. Switching projects loads that project's board
  // rather than carrying notes about one repository into another.
  useEffect(() => {
    try {
      setBoard(parseBoard(window.localStorage.getItem(boardKey(projectId))));
    } catch {
      setBoard(emptyBoard());
    }
  }, [projectId]);

  useEffect(() => {
    try {
      window.localStorage.setItem(boardKey(projectId), JSON.stringify(board));
    } catch {
      // A board that cannot be saved is a lost note, not a lost project.
    }
  }, [projectId, board]);

  /** Pointer position relative to the surface, which is what the maths wants. */
  const local = useCallback((event: { clientX: number; clientY: number }) => {
    const box = surface.current?.getBoundingClientRect();
    if (box === undefined) return { x: 0, y: 0 };
    return { x: event.clientX - box.left, y: event.clientY - box.top };
  }, []);

  const onWheel = useCallback(
    (event: React.WheelEvent) => {
      const at = local(event);
      setBoard((current) => ({
        ...current,
        view: zoomAt(current.view, at.x, at.y, ZOOM_STEP ** -event.deltaY),
      }));
    },
    [local],
  );

  const onPointerDown = useCallback((event: React.PointerEvent) => {
    // Only the background pans; a note handles its own drag.
    if (event.target !== event.currentTarget) return;
    drag.current = { kind: "pan", x: event.clientX, y: event.clientY };
    event.currentTarget.setPointerCapture(event.pointerId);
  }, []);

  const onPointerMove = useCallback((event: React.PointerEvent) => {
    const active = drag.current;
    if (active === null) return;
    const deltaX = event.clientX - active.x;
    const deltaY = event.clientY - active.y;
    drag.current = { ...active, x: event.clientX, y: event.clientY };

    setBoard((current) => {
      if (active.kind === "pan") {
        return { ...current, view: panBy(current.view, deltaX, deltaY) };
      }
      const note = current.notes.find((entry) => entry.id === active.id);
      if (note === undefined) return current;
      return {
        ...current,
        notes: moveNote(
          current.notes,
          note.id,
          note.x + deltaX / current.view.scale,
          note.y + deltaY / current.view.scale,
        ),
      };
    });
  }, []);

  const endDrag = useCallback(() => {
    drag.current = null;
  }, []);

  const addAtCentre = useCallback(() => {
    const box = surface.current?.getBoundingClientRect();
    const id = `note-${(nextId.current += 1)}-${Date.now()}`;
    setBoard((current) => {
      const at = toBoard(
        current.view,
        (box?.width ?? 400) / 2 - 80,
        (box?.height ?? 300) / 2 - 40,
      );
      return {
        ...current,
        notes: addNote(current.notes, { id, x: at.x, y: at.y, text: "" }),
      };
    });
    setEditing(id);
  }, []);

  const { view, notes } = board;

  return (
    <div className="canv">
      <div className="canv__bar">
        <span className="canv__label">Canvas</span>
        <span className="canv__alpha">alpha</span>
        <span className="canv__spacer" />
        <span className="canv__zoom">{Math.round(view.scale * 100)}%</span>
        <button
          type="button"
          className="canv__icon"
          title="Reset the view"
          aria-label="Reset the view"
          onClick={() => setBoard((current) => ({ ...current, view: defaultView() }))}
        >
          1:1
        </button>
        <button
          type="button"
          className="canv__icon"
          title="Add a note"
          aria-label="Add a note"
          onClick={addAtCentre}
        >
          <PlusIcon size={14} />
        </button>
      </div>

      <div
        ref={surface}
        className="canv__surface"
        onWheel={onWheel}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={endDrag}
        onPointerCancel={endDrag}
        onDoubleClick={(event) => {
          if (event.target !== event.currentTarget) return;
          const at = local(event);
          const point = toBoard(view, at.x, at.y);
          const id = `note-${(nextId.current += 1)}-${Date.now()}`;
          setBoard((current) => ({
            ...current,
            notes: addNote(current.notes, {
              id,
              x: point.x,
              y: point.y,
              text: "",
            }),
          }));
          setEditing(id);
        }}
        style={{
          // The dot grid moves and scales with the board, which is what makes
          // panning legible when the board is otherwise empty.
          backgroundSize: `${24 * view.scale}px ${24 * view.scale}px`,
          backgroundPosition: `${-view.panX * view.scale}px ${-view.panY * view.scale}px`,
        }}
      >
        {notes.map((note) => (
          <div
            key={note.id}
            className="canv__note"
            style={{
              transform: `translate(${(note.x - view.panX) * view.scale}px, ${
                (note.y - view.panY) * view.scale
              }px) scale(${view.scale})`,
            }}
            onPointerDown={(event) => {
              if (editing === note.id) return;
              drag.current = {
                kind: "note",
                id: note.id,
                x: event.clientX,
                y: event.clientY,
              };
              event.currentTarget.setPointerCapture(event.pointerId);
            }}
            onPointerMove={onPointerMove}
            onPointerUp={endDrag}
            onDoubleClick={() => setEditing(note.id)}
          >
            {editing === note.id ? (
              <textarea
                className="canv__text"
                autoFocus
                value={note.text}
                aria-label="Note"
                onChange={(event) =>
                  setBoard((current) => ({
                    ...current,
                    notes: editNote(current.notes, note.id, event.target.value),
                  }))
                }
                onBlur={() => {
                  setEditing(null);
                  // A note you opened and never typed in is not a note.
                  setBoard((current) => ({
                    ...current,
                    notes: pruneEmpty(current.notes),
                  }));
                }}
                onKeyDown={(event) => {
                  if (event.key === "Escape") event.currentTarget.blur();
                }}
              />
            ) : (
              <p className="canv__body">{note.text}</p>
            )}
            <button
              type="button"
              className="canv__remove"
              aria-label="Delete this note"
              onClick={() =>
                setBoard((current) => ({
                  ...current,
                  notes: removeNote(current.notes, note.id),
                }))
              }
            >
              <TrashIcon size={11} />
            </button>
          </div>
        ))}

        {notes.length === 0 ? (
          <p className="canv__empty">
            Double-click to add a note. Drag to pan, scroll to zoom.
          </p>
        ) : null}
      </div>
    </div>
  );
}
