import type { StackTaskRecord, StackTaskStatus } from "../../types";

/**
 * The orchestration rail.
 *
 * The one device every screen shares, taken straight from the mark: a thin
 * node-and-edge run pinned to the left edge of the content. Each task in the
 * stack is a node on it, in the order they were started.
 *
 * It answers the question the app exists to answer — what is running right
 * now — without you reading a word, and it answers it in the same geometry as
 * the logo, so the brand and the information are the same object. This is the
 * one place boldness is spent; everything around it stays hairlines and flat
 * surfaces.
 *
 * It is decoration only if the list is empty, in which case it renders as a
 * bare line and costs 24px.
 */

/** Four states, because a rail with eight states is a chart. */
type RailState = "queued" | "running" | "done" | "failed";

/**
 * The task statuses collapsed onto the rail's four.
 *
 * `gated` counts as running: a gate is work in progress, and a node that goes
 * quiet while the gate runs reads as finished when it is not.
 */
function railState(status: StackTaskStatus): RailState | null {
  switch (status) {
    case "preparing":
    case "idle":
      return "queued";
    case "running":
    case "gated":
      return "running";
    case "passed":
    case "merged":
      return "done";
    case "failed":
      return "failed";
    case "discarded":
      // Deliberately off the rail. A discarded task is not history you need
      // to see every time you look left; it is a thing you decided against.
      return null;
  }
}

const STATE_WORD: Record<RailState, string> = {
  queued: "queued",
  running: "running",
  done: "finished",
  failed: "failed",
};

export function OrchestrationRail({
  tasks,
  currentTaskId = null,
  onSelect,
}: {
  tasks: ReadonlyArray<StackTaskRecord>;
  currentTaskId?: string | null;
  onSelect?: (taskId: string) => void;
}) {
  const nodes = tasks
    .map((task) => ({ task, state: railState(task.status) }))
    .filter((entry): entry is { task: StackTaskRecord; state: RailState } =>
      entry.state !== null,
    );

  // Nothing to draw, so nothing is drawn. The rail used to render its fixed
  // width regardless and mark itself `aria-hidden`, which is an admission that
  // it had nothing to say — in a workspace of plain terminals that was a strip
  // of dead space beside every pane, for the whole life of the workspace.
  if (nodes.length === 0) return null;

  return (
    <div className="orail">
      {/* The rail is a picture of state that is already reported in words
          elsewhere, so it is a list to a screen reader and nothing more
          exotic. The live region belongs to the task list, not to this. */}
      <ol className="orail__nodes" aria-label="Tasks in this workspace">
        {nodes.map(({ task, state }, index) => (
          <li key={task.id} className="orail__item">
            {/* The edge above this node draws downward when work reaches it —
                the same geometry as the logo's edges, now load-bearing. */}
            {index > 0 ? (
              <span
                className="orail__edge"
                data-drawn={state !== "queued"}
                aria-hidden="true"
              />
            ) : null}

            <button
              type="button"
              className="orail__node"
              data-state={state}
              data-current={task.id === currentTaskId}
              aria-current={task.id === currentTaskId ? "true" : undefined}
              // The prompt is the only human name a task has.
              aria-label={`${task.prompt} — ${STATE_WORD[state]}`}
              onClick={onSelect === undefined ? undefined : () => onSelect(task.id)}
              disabled={onSelect === undefined}
            />
          </li>
        ))}
      </ol>
    </div>
  );
}
