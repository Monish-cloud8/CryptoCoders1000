import { useState } from "react";
import { HammerIcon } from "../Icons";
import { SessionTerminal } from "./SessionTerminal";
import { StartSessionDialog } from "./StartSessionDialog";
import {
  PaneButton,
  PaneEmptyState,
  WorkspacePane,
  type PaneTone,
} from "./WorkspacePane";
import { builderPaneModel } from "../../workspace/panes";
import {
  SESSION_LIMITATIONS,
  SESSION_STATUS_LABELS,
  selectableRuntimes,
  sessionPhase,
  startAvailability,
} from "../../workspace/session";
import { builderTerminalKey } from "../../workspace/activity";
import type { RuntimeSessionsApi } from "../../workspace/useRuntimeSessions";
import type { ProjectRecord, RuntimeDetection } from "../../types";

const TONES: Record<string, PaneTone> = {
  running: "active",
  stopping: "warn",
  starting: "active",
  stopped: "idle",
  completed: "idle",
  failed: "bad",
};

type BuilderPaneProps = {
  project: ProjectRecord;
  runtimes: RuntimeDetection[] | null;
  runtime: RuntimeSessionsApi;
  collapsed: boolean;
  focused: boolean;
  maximized: boolean;
  onToggleMaximize: () => void;
  onToggleCollapse: () => void;
  onFocus: () => void;
};

/**
 * The Builder agent, and the one pane that can host a real CLI.
 *
 * With no session it is an ordinary pane. With one, it becomes terminal-first:
 * a compact toolbar and then nothing but terminal, so the CLI gets the whole
 * pane instead of whatever a metadata table leaves over.
 *
 * A running process is still never treated as progress.
 */
export function BuilderPane({
  project,
  runtimes,
  runtime,
  collapsed,
  focused,
  maximized,
  onToggleMaximize,
  onToggleCollapse,
  onFocus,
}: BuilderPaneProps) {
  const [dialogOpen, setDialogOpen] = useState(false);
  // Scoped to this project, so opening another one never shows its session.
  const paneKey = builderTerminalKey(project.id);
  const session = runtime.byTerminal[paneKey] ?? null;
  const starting = runtime.starting[paneKey] === true;
  const phase = sessionPhase(session);
  const hasTerminal = session !== null && phase !== "inactive";

  const ready = selectableRuntimes(runtimes);
  const availability = startAvailability({
    projectAccessible: project.folderAccessible,
    runtimes,
    session,
    applicationLiveCount: runtime.capacity?.live,
    applicationMaximum: runtime.capacity?.maximum,
  });

  const idle = builderPaneModel(runtimes);
  const statusLabel =
    session === null ? "Not started" : SESSION_STATUS_LABELS[session.status];

  return (
    <WorkspacePane
      paneId="builder"
      title="Builder Agent"
      icon={<HammerIcon size={13} />}
      statusLabel={statusLabel}
      tone={session === null ? "idle" : (TONES[session.status] ?? "idle")}
      collapsed={collapsed}
      focused={focused}
      flush={hasTerminal}
      onToggleCollapse={onToggleCollapse}
      onFocus={onFocus}
      actions={
        hasTerminal ? null : (
          <PaneButton
            label={phase === "finished" ? "Start new session" : "Start session"}
            emphasis
            disabled={!availability.enabled || starting}
            hint={availability.reason}
            onClick={() => setDialogOpen(true)}
          />
        )
      }
    >
      {hasTerminal && session !== null ? (
        <SessionTerminal
          session={session}
          runtime={runtime}
          runtimes={runtimes}
          terminalKey={paneKey}
          label={`${session.runtimeName} terminal for ${project.name}`}
          maximized={maximized}
          onToggleMaximize={onToggleMaximize}
          onStartNew={() => setDialogOpen(true)}
          startDisabled={!availability.enabled || starting}
          startHint={availability.reason}
        />
      ) : (
        <>
          {runtime.errors[paneKey] ? (
            <p className="pane-alert" role="alert">
              {runtime.errors[paneKey]}
            </p>
          ) : null}

          <p className="pane-note">{idle.message}</p>

          {ready.length > 0 ? (
            <div className="pane-section">
              <p className="pane-section__title">Ready to launch</p>
              <ul className="pane-list">
                {ready.map((entry) => (
                  <li key={entry.runtimeId}>
                    {entry.displayName}
                    {entry.version ? ` ${entry.version}` : ""}
                  </li>
                ))}
              </ul>
              <p className="pane-hint">
                No runtime is selected. Start a session to choose one.
              </p>
            </div>
          ) : (
            <PaneEmptyState
              title="No runtime is ready"
              description={
                availability.reason ??
                "Install a coding-agent CLI, or set its command in Settings."
              }
            />
          )}

          <div className="pane-section">
            <p className="pane-section__title">
              What this milestone does not do
            </p>
            <ul className="pane-list">
              {SESSION_LIMITATIONS.map((limitation) => (
                <li key={limitation}>{limitation}</li>
              ))}
            </ul>
          </div>
        </>
      )}

      <StartSessionDialog
        open={dialogOpen}
        project={project}
        runtimes={ready}
        starting={starting}
        disabledReason={!availability.enabled ? availability.reason : null}
        onCancel={() => setDialogOpen(false)}
        onConfirm={(runtimeId) => {
          setDialogOpen(false);
          // The terminal reports its real size as soon as it mounts; this is
          // only the size the PTY is opened with.
          void runtime.start(paneKey, runtimeId, 80, 24);
        }}
      />
    </WorkspacePane>
  );
}
