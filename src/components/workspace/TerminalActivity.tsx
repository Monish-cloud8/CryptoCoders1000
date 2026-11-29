import { useEffect, useId, useState } from "react";
import { terminalActivityFile } from "../../lib/api";
import type {
  RuntimeSessionStatus,
  TerminalActivityFile,
  TerminalActivityFilePreview,
  TerminalActivitySnapshot,
} from "../../types";
import {
  activityAgeLabel,
  activityDoingLabel,
  currentActivityFile,
  isActiveFile,
} from "../../workspace/terminalActivity";

type TerminalActivityProps = {
  activity: TerminalActivitySnapshot | null;
  summary: string | null;
  sessionStatus: RuntimeSessionStatus;
  now?: number;
};

const OPERATION_LABELS: Record<TerminalActivityFile["operation"], string> = {
  edit: "EDIT",
  create: "CREATE",
  delete: "DELETE",
  rename: "RENAME",
};

const OPERATION_HELP: Record<TerminalActivityFile["operation"], string> = {
  edit: "The contents of this file changed",
  create: "A new file was created",
  delete: "This file was deleted",
  rename: "This file was renamed",
};

type ActivityStatusDisplay = {
  label: "Starting" | "Working" | "Stopping" | "Idle" | "Needs attention";
  tone: "starting" | "working" | "stopping" | "idle" | "attention";
};

function activityStatus(
  activity: TerminalActivitySnapshot | null,
  sessionStatus: RuntimeSessionStatus,
): ActivityStatusDisplay {
  // Prefer the session lifecycle for terminal states so a late activity
  // snapshot can never leave a finished terminal looking active.
  if (sessionStatus === "failed" || activity?.status === "failed") {
    return { label: "Needs attention", tone: "attention" };
  }
  if (
    sessionStatus === "stopped" ||
    sessionStatus === "completed" ||
    activity?.status === "stopped" ||
    activity?.status === "completed"
  ) {
    return { label: "Idle", tone: "idle" };
  }
  if (sessionStatus === "stopping" || activity?.status === "stopping") {
    return { label: "Stopping", tone: "stopping" };
  }
  if (
    sessionStatus === "preparing" ||
    sessionStatus === "waitingForConfirmation" ||
    sessionStatus === "starting" ||
    activity?.status === "starting"
  ) {
    return { label: "Starting", tone: "starting" };
  }
  return { label: "Working", tone: "working" };
}

function fileState(file: TerminalActivityFile, now: number): string {
  if (isActiveFile(file, now)) {
    if (file.operation === "create") return "Just created";
    if (file.operation === "rename") return "Just renamed";
    return "Just changed";
  }
  if (file.operation === "delete" && now - file.timestamp <= 5_000) {
    return "Deleted now";
  }
  return activityAgeLabel(file.timestamp, now);
}

function idleDoingLabel(sessionStatus: RuntimeSessionStatus): string {
  switch (sessionStatus) {
    case "preparing":
    case "waitingForConfirmation":
    case "starting":
      return "Starting this terminal";
    case "running":
      return "Working on the current task";
    case "stopping":
      return "Finishing up";
    default:
      return "No active task";
  }
}

export function TerminalActivity({
  activity,
  summary,
  sessionStatus,
  now: nowOverride,
}: TerminalActivityProps) {
  const activityId = useId().replace(/:/g, "");
  const [clock, setClock] = useState(() => Date.now());
  useEffect(() => {
    if (nowOverride !== undefined) return;
    setClock(Date.now());
    const timer = setInterval(() => { if (!document.hidden) setClock(Date.now()); }, 1_000);
    return () => clearInterval(timer);
  }, [nowOverride]);
  const now = nowOverride ?? clock;
  const file = currentActivityFile(activity, now);
  const files = activity?.files ?? [];
  const status = activityStatus(activity, sessionStatus);
  const live = sessionStatus === "running" || sessionStatus === "starting";
  const doing = activityDoingLabel(
    activity,
    live,
    summary,
    idleDoingLabel(sessionStatus),
  );
  const command = activity?.currentCommand;
  const commandRunning = live && activity?.currentCommandStatus === "running";
  const [previewOpen, setPreviewOpen] = useState(false);
  const [preview, setPreview] = useState<TerminalActivityFilePreview | null>(null);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const previewSessionId = activity?.sessionId ?? null;
  const previewPath = file?.path ?? null;
  const previewOperation = file?.operation ?? null;
  const previewTimestamp = file?.timestamp ?? null;

  useEffect(() => {
    if (
      !previewOpen ||
      previewSessionId === null ||
      previewPath === null ||
      previewOperation === "delete"
    ) {
      setPreview(null);
      setPreviewLoading(false);
      setPreviewError(null);
      return;
    }

    let alive = true;
    setPreview(null);
    setPreviewError(null);
    const timer = setTimeout(() => {
      setPreviewLoading(true);
      void terminalActivityFile(previewSessionId, previewPath)
        .then((next) => {
          if (!alive) return;
          if (next === null) {
            setPreviewError("This file is no longer available on disk.");
          } else {
            setPreview(next);
          }
        })
        .catch(() => {
          if (alive) setPreviewError("The current file could not be loaded.");
        })
        .finally(() => {
          if (alive) setPreviewLoading(false);
        });
    }, 180);

    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [previewOpen, previewOperation, previewPath, previewSessionId, previewTimestamp]);

  return (
    <div className="term-activity" aria-label="Live terminal activity">
      <div className="term-activity__scroll">
        <div className="term-activity__intro">
          <p className="term-activity__eyebrow">LIVE ACTIVITY</p>
          <span className="term-activity__status" data-status={status.tone}>
            <span className="term-activity__status-dot" aria-hidden="true" />
            {status.label}
          </span>
        </div>
        <p className="term-activity__subcopy">
          A plain-language view of this terminal&apos;s work. It updates automatically.
        </p>

        {activity === null ? (
          <p className="term-activity__notice" role="status">
            Waiting for this terminal&apos;s activity stream.
          </p>
        ) : null}

        {activity?.attributionNotice !== null && activity?.attributionNotice !== undefined ? (
          <p className="term-activity__notice" role="status">
            {activity.attributionNotice}
          </p>
        ) : null}

        <section
          className="term-activity__section"
          aria-labelledby={`${activityId}-doing`}
        >
          <p className="term-activity__label" id={`${activityId}-doing`}>
            Currently Doing
          </p>
          <p className="term-activity__section-help">
            What this terminal is working on.
          </p>
          <p className="term-activity__doing">{doing}</p>
        </section>

        <section
          className="term-activity__section"
          aria-labelledby={`${activityId}-active-file`}
        >
          <p className="term-activity__label" id={`${activityId}-active-file`}>
            File Being Edited
          </p>
          <p className="term-activity__section-help">
            The file this terminal changed most recently in its starting folder.
            Other apps can also change these files; reads and unsaved edits are not tracked.
          </p>
          {file !== null ? (
            <>
              <div className="term-activity__active-file">
                <span
                  className="term-activity__active-mark"
                  data-active={isActiveFile(file, now)}
                  aria-hidden="true"
                >
                ●
                </span>
                <span className="term-activity__path" title={file.path}>
                  {file.path}
                </span>
                <span className="term-activity__active-state">{fileState(file, now)}</span>
              </div>
              <details
                className="term-activity__preview"
                open={previewOpen}
                onToggle={(event) => setPreviewOpen(event.currentTarget.open)}
              >
                <summary>
                  {previewOpen ? "Hide file preview" : "See what is in this file"}
                </summary>
                {file.operation === "delete" ? (
                  <p className="term-activity__preview-empty">
                    This file was deleted, so there is no current content to show.
                  </p>
                ) : previewLoading ? (
                  <p className="term-activity__preview-empty">Loading the latest file contents…</p>
                ) : previewError !== null ? (
                  <p className="term-activity__preview-error">{previewError}</p>
                ) : preview !== null ? (
                  <>
                    <p className="term-activity__preview-note">
                      Current contents on disk{preview.truncated ? " (preview shortened)" : ""}.
                    </p>
                    <pre className="term-activity__preview-code">
                      {preview.content.length > 0 ? preview.content : "(empty file)"}
                    </pre>
                  </>
                ) : (
                  <p className="term-activity__preview-empty">
                    Open this preview to see the latest contents.
                  </p>
                )}
              </details>
            </>
          ) : (
            <p className="term-activity__empty">
              No attributable file changes observed.
            </p>
          )}
        </section>

        <section
          className="term-activity__section"
          aria-labelledby={`${activityId}-files`}
        >
          <p className="term-activity__label" id={`${activityId}-files`}>
            File Activity
          </p>
          <p className="term-activity__section-help">
            Recent changes, newest first.
          </p>
          {files.length > 0 ? (
            <div className="term-activity__files">
              {files.map((entry) => (
                <div className="term-activity__file" key={`${entry.operation}:${entry.path}`}>
                  <span
                    className="term-activity__operation"
                    data-operation={entry.operation}
                    title={OPERATION_HELP[entry.operation]}
                  >
                    {OPERATION_LABELS[entry.operation]}
                  </span>
                  <span
                    className="term-activity__path"
                    title={
                      entry.previousPath === null
                        ? entry.path
                        : `${entry.previousPath} → ${entry.path}`
                    }
                  >
                    {entry.path}
                  </span>
                  <time
                    className="term-activity__time"
                    dateTime={new Date(entry.timestamp).toISOString()}
                  >
                    {fileState(entry, now)}
                  </time>
                </div>
              ))}
            </div>
          ) : (
            <p className="term-activity__empty">No attributable file changes observed.</p>
          )}
        </section>

        <section
          className="term-activity__section"
          aria-labelledby={`${activityId}-command`}
        >
          <p className="term-activity__label" id={`${activityId}-command`}>
            Current Command
          </p>
          <p className="term-activity__section-help">
            What this terminal is running now, or ran most recently.
          </p>
          {command !== null && command !== undefined ? (
            <div className="term-activity__command" data-running={commandRunning}>
              <span className="term-activity__command-state">
                {commandRunning ? "Running now" : "Last observed"}
              </span>
              <code>{command}</code>
            </div>
          ) : (
            <p className="term-activity__empty">
              No command detected yet.
            </p>
          )}
        </section>

        <section
          className="term-activity__section"
          aria-labelledby={`${activityId}-git`}
        >
          <p className="term-activity__label" id={`${activityId}-git`}>
            Git Changes
          </p>
          <p className="term-activity__section-help">
            Changes currently visible in this terminal&apos;s working folder.
          </p>
          {activity?.git !== null && activity?.git !== undefined ? (
            <div className="term-activity__git">
              <strong>{activity.git.filesChanged} files changed</strong>
              <span className="term-activity__git-total">
                {activity.git.additions + activity.git.deletions} lines total
              </span>
              <span className="term-activity__git-add">+{activity.git.additions}</span>
              <span className="term-activity__git-delete">-{activity.git.deletions}</span>
            </div>
          ) : (
            <p className="term-activity__empty">No Git repository detected in this folder.</p>
          )}
        </section>

      </div>
    </div>
  );
}
