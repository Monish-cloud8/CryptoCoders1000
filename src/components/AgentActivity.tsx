import { Badge } from "./Badge";
import { InfoCard } from "./InfoCard";
import {
  ROLE_LABELS,
  TIER_LABELS,
  type AgentEventRecord,
  type AgentRunRecord,
  type RunStatus,
} from "../types";

const STATUS_TONE: Record<RunStatus, "neutral" | "accent" | "warning"> = {
  queued: "neutral",
  running: "accent",
  waiting: "neutral",
  completed: "accent",
  failed: "warning",
  cancelled: "warning",
  ended: "neutral",
};

export function AgentStatusBadge({ status }: { status: RunStatus }) {
  return <Badge tone={STATUS_TONE[status]}>{status}</Badge>;
}

export function ModelBadge({
  providerId,
  modelId,
  tier,
}: {
  providerId: string;
  modelId: string;
  tier: AgentRunRecord["selectedModelTier"];
}) {
  return (
    <>
      {tier === null ? null : <Badge tone="accent">{TIER_LABELS[tier]}</Badge>}
      <Badge>
        {providerId} · {modelId}
      </Badge>
    </>
  );
}

export function CostSummary({ usd }: { usd: number }) {
  return (
    <Badge tone={usd === 0 ? "neutral" : "warning"}>
      {usd === 0 ? "No API cost" : `$${usd.toFixed(4)}`}
    </Badge>
  );
}

/** Collapsible, append-only run log. Operational summaries only. */
export function AgentEventTimeline({ events }: { events: AgentEventRecord[] }) {
  if (events.length === 0) {
    return <p className="muted">No events were recorded for this run.</p>;
  }

  return (
    <details className="preview">
      <summary className="preview__summary">
        Show event timeline ({events.length})
      </summary>
      <ol className="timeline">
        {events.map((event) => (
          <li key={event.id} className="timeline__item">
            <span className="timeline__sequence">{event.sequence}</span>
            <span className="timeline__message">{event.message}</span>
            <span className="timeline__time">
              {new Date(event.createdAt).toLocaleTimeString()}
            </span>
          </li>
        ))}
      </ol>
    </details>
  );
}

type AgentActivityCardProps = {
  run: AgentRunRecord;
  events: AgentEventRecord[];
  /** True when the provider is the local deterministic one. */
  isMockProvider: boolean;
};

/**
 * One agent's activity. Deliberately self-contained so a later milestone can
 * mount several of these side by side as resizable panes.
 */
export function AgentActivityCard({
  run,
  events,
  isMockProvider,
}: AgentActivityCardProps) {
  return (
    <InfoCard
      title={`${ROLE_LABELS[run.role]} activity`}
      headline={<AgentStatusBadge status={run.status} />}
    >
      <div className="badges">
        <ModelBadge
          providerId={run.providerId}
          modelId={run.modelId}
          tier={run.selectedModelTier}
        />
        <CostSummary usd={run.estimatedCostUsd} />
      </div>

      <dl className="facts facts--flush">
        <div className="facts__row">
          <dt>Started</dt>
          <dd>{new Date(run.startedAt).toLocaleString()}</dd>
        </div>
        <div className="facts__row">
          <dt>Duration</dt>
          <dd>
            {run.durationMs === null ? "Still running" : `${run.durationMs} ms`}
          </dd>
        </div>
        <div className="facts__row">
          <dt>Events</dt>
          <dd>{events.length}</dd>
        </div>
      </dl>

      {run.errorSummary ? (
        <p className="alert" role="alert">
          {run.errorSummary}
        </p>
      ) : null}

      {isMockProvider ? (
        <p className="muted">
          Mock provider: this run was produced locally by deterministic rules.
          No external AI model was called and nothing was sent over the network.
        </p>
      ) : null}

      <AgentEventTimeline events={events} />
    </InfoCard>
  );
}
