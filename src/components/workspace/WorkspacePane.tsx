import type { ReactNode } from "react";
import { ChevronIcon } from "../Icons";

export type PaneTone = "idle" | "active" | "good" | "warn" | "bad";

type WorkspacePaneProps = {
  /** Stable id: layout records and `aria-controls` both key off it. */
  paneId: string;
  title: string;
  icon: ReactNode;
  /** Always spelled out, so status is never carried by colour alone. */
  statusLabel: string;
  tone: PaneTone;
  /** Compact metadata shown in the header, e.g. a model badge or elapsed time. */
  meta?: ReactNode;
  actions?: ReactNode;
  collapsed: boolean;
  focused: boolean;
  /** Full-bleed body: no padding, no gap, no scrolling of its own. For content
      that owns its whole area, like a terminal. */
  flush?: boolean;
  onToggleCollapse: () => void;
  onFocus: () => void;
  children: ReactNode;
};

/**
 * One pane of the command centre: a header that always tells the truth about
 * status, and a scrolling body. Panes know nothing about the grid holding them.
 */
export function WorkspacePane({
  paneId,
  title,
  icon,
  statusLabel,
  tone,
  meta,
  actions,
  collapsed,
  focused,
  flush = false,
  onToggleCollapse,
  onFocus,
  children,
}: WorkspacePaneProps) {
  const bodyId = `${paneId}-body`;
  const titleId = `${paneId}-title`;

  return (
    <section
      className="pane"
      aria-labelledby={titleId}
      data-collapsed={collapsed}
      data-focused={focused}
      onFocusCapture={onFocus}
    >
      <header className="pane__head">
        <button
          type="button"
          className="pane__collapse"
          aria-expanded={!collapsed}
          aria-controls={bodyId}
          aria-label={`${collapsed ? "Expand" : "Collapse"} ${title}`}
          onClick={onToggleCollapse}
        >
          <ChevronIcon size={13} open={!collapsed} />
        </button>

        <span className="pane__icon" aria-hidden="true">
          {icon}
        </span>
        <h2 className="pane__title" id={titleId}>
          {title}
        </h2>

        <span className={`pane__status pane__status--${tone}`}>
          <span className="pane__dot" aria-hidden="true" />
          {statusLabel}
        </span>

        {meta ? <div className="pane__meta">{meta}</div> : null}
        {actions ? <div className="pane__actions">{actions}</div> : null}
      </header>

      <div
        className={flush ? "pane__body pane__body--flush" : "pane__body"}
        id={bodyId}
        hidden={collapsed}
      >
        {children}
      </div>
    </section>
  );
}

/** Compact empty state for inside a pane. Says what is missing and why. */
export function PaneEmptyState({
  title,
  description,
}: {
  title: string;
  description: string;
}) {
  return (
    <div className="pane-empty">
      <p className="pane-empty__title">{title}</p>
      <p className="pane-empty__text">{description}</p>
    </div>
  );
}

/** One label/value row. `mono` is for paths, ids and model names. */
export function PaneFact({
  label,
  value,
  mono = false,
}: {
  label: string;
  value: ReactNode;
  mono?: boolean;
}) {
  return (
    <div className="pane-fact">
      <dt className="pane-fact__label">{label}</dt>
      <dd
        className={
          mono ? "pane-fact__value pane-fact__value--mono" : "pane-fact__value"
        }
      >
        {value}
      </dd>
    </div>
  );
}

export function PaneFacts({ children }: { children: ReactNode }) {
  return <dl className="pane-facts">{children}</dl>;
}

/** A small pane-header or pane-body button. */
export function PaneButton({
  label,
  onClick,
  disabled = false,
  hint = null,
  emphasis = false,
}: {
  label: string;
  onClick?: () => void;
  disabled?: boolean;
  hint?: string | null;
  emphasis?: boolean;
}) {
  return (
    <button
      type="button"
      className={emphasis ? "pane-btn pane-btn--accent" : "pane-btn"}
      onClick={onClick}
      disabled={disabled}
      title={hint ?? undefined}
    >
      {label}
    </button>
  );
}
