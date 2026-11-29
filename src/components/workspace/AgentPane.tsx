import { useState, type ReactNode } from "react";
import { BeakerIcon, EyeIcon, HammerIcon, RouteIcon } from "../Icons";
import { ROLE_LABELS } from "../../types";
import {
  PaneButton,
  PaneEmptyState,
  PaneFact,
  PaneFacts,
  WorkspacePane,
  type PaneTone,
} from "./WorkspacePane";
import type { AgentPaneModel, AgentPaneStatus } from "../../workspace/panes";
import type { AgentRole } from "../../types";

/** How many events show before "Expand activity". */
const COLLAPSED_EVENTS = 6;

const ROLE_ICONS: Record<AgentRole, ReactNode> = {
  planner: <RouteIcon size={13} />,
  builder: <HammerIcon size={13} />,
  tester: <BeakerIcon size={13} />,
  reviewer: <EyeIcon size={13} />,
};

const STATUS_TONES: Record<AgentPaneStatus, PaneTone> = {
  notStarted: "idle",
  waiting: "idle",
  queued: "idle",
  running: "active",
  completed: "good",
  failed: "bad",
  cancelled: "warn",
  ended: "idle",
  historyUnavailable: "warn",
};

function orNotSelected(value: string | null): string {
  return value ?? "Not selected";
}

function formatDuration(ms: number | null): string | null {
  if (ms === null) return null;
  return ms < 1_000 ? `${ms} ms` : `${(ms / 1_000).toFixed(1)} s`;
}

type AgentPaneProps = {
  model: AgentPaneModel;
  collapsed: boolean;
  focused: boolean;
  onToggleCollapse: () => void;
  onFocus: () => void;
  /** Fired with the action id from the model. Unknown ids are ignored. */
  onAction: (actionId: string) => void;
};

/**
 * One agent, rendered entirely from `AgentPaneModel`. Nothing planner-specific
 * lives here: a builder, tester or reviewer session fills the same fields when
 * those runtimes arrive.
 */
export function AgentPane({
  model,
  collapsed,
  focused,
  onToggleCollapse,
  onFocus,
  onAction,
}: AgentPaneProps) {
  const [expanded, setExpanded] = useState(false);

  const duration = formatDuration(model.durationMs);
  const visibleEvents = expanded
    ? model.events
    : model.events.slice(-COLLAPSED_EVENTS);

  return (
    <WorkspacePane
      paneId={model.paneId}
      title={model.title}
      icon={ROLE_ICONS[model.role]}
      statusLabel={model.statusLabel}
      tone={STATUS_TONES[model.status]}
      collapsed={collapsed}
      focused={focused}
      onToggleCollapse={onToggleCollapse}
      onFocus={onFocus}
      meta={
        <>
          {model.modelId ? (
            <span
              className="pane-tag"
              title={`${model.providerId} · ${model.modelId}`}
            >
              {model.modelId}
            </span>
          ) : null}
          {duration ? <span className="pane-tag">{duration}</span> : null}
        </>
      }
      actions={model.actions.map((action) => (
        <PaneButton
          key={action.id}
          label={action.label}
          disabled={action.disabled}
          hint={action.hint}
          onClick={() => onAction(action.id)}
        />
      ))}
    >
      <p className="pane-note">{model.message}</p>

      <PaneFacts>
        <PaneFact label="Role" value={ROLE_LABELS[model.role]} />
        <PaneFact label="Runtime" value={orNotSelected(model.runtimeId)} mono />
        <PaneFact
          label="Provider"
          value={orNotSelected(model.providerId)}
          mono
        />
        <PaneFact label="Model" value={orNotSelected(model.modelId)} mono />
        <PaneFact
          label="Tier"
          value={model.tier === null ? "Not selected" : model.tier}
        />
        <PaneFact
          label="Started"
          value={
            model.startedAt === null
              ? "Not started"
              : new Date(model.startedAt).toLocaleString()
          }
        />
        <PaneFact label="Duration" value={duration ?? "No run recorded"} />
        <PaneFact
          label="Estimated cost"
          value={
            model.estimatedCostUsd === null
              ? "No run recorded"
              : model.estimatedCostUsd === 0
                ? "$0.00 — no external model was called"
                : `$${model.estimatedCostUsd.toFixed(4)}`
          }
        />
        <PaneFact label="Events" value={model.events.length} />
        {model.runtimeSummary ? (
          <PaneFact label="Detected runtimes" value={model.runtimeSummary} />
        ) : null}
        {model.workingDirectory ? (
          <PaneFact
            label="Working directory"
            value={model.workingDirectory}
            mono
          />
        ) : null}
      </PaneFacts>

      {model.errorSummary ? (
        <p className="pane-alert" role="alert">
          {model.errorSummary}
        </p>
      ) : null}

      <div className="pane-section">
        <p className="pane-section__title">Activity</p>
        {model.events.length === 0 ? (
          <PaneEmptyState
            title="No activity recorded"
            description="Nothing has been logged for this agent. This pane only ever shows stored events."
          />
        ) : (
          <>
            <ol className="event-log">
              {visibleEvents.map((event) => (
                <li key={event.id} className="event-log__row">
                  <span className="event-log__seq">{event.sequence}</span>
                  <span className="event-log__type">{event.eventType}</span>
                  <span className="event-log__message">{event.message}</span>
                  <span className="event-log__time">
                    {new Date(event.createdAt).toLocaleTimeString()}
                  </span>
                </li>
              ))}
            </ol>
            {model.events.length > COLLAPSED_EVENTS ? (
              <PaneButton
                label={
                  expanded
                    ? "Collapse activity"
                    : `Expand activity (${model.events.length})`
                }
                onClick={() => setExpanded((current) => !current)}
              />
            ) : null}
          </>
        )}
      </div>

      {model.filesChanged.length > 0 ? (
        <div className="pane-section">
          <p className="pane-section__title">Files changed</p>
          <ul className="pane-list pane-list--mono">
            {model.filesChanged.map((file) => (
              <li key={file}>{file}</li>
            ))}
          </ul>
        </div>
      ) : null}

      {model.permissionRequests.length > 0 ? (
        <div className="pane-section">
          <p className="pane-section__title">Permission requests</p>
          <ul className="pane-list">
            {model.permissionRequests.map((request) => (
              <li key={request}>{request}</li>
            ))}
          </ul>
        </div>
      ) : null}

      {model.evidence.length > 0 ? (
        <div className="pane-section">
          <p className="pane-section__title">Evidence</p>
          <ul className="pane-list">
            {model.evidence.map((item) => (
              <li key={item}>{item}</li>
            ))}
          </ul>
        </div>
      ) : null}
    </WorkspacePane>
  );
}
