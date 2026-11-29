import { useEffect, useMemo, useState } from "react";
import { AgentIcon } from "../AgentIcon";
import type { TokenActivityProvider, TokenActivitySnapshot } from "../../types";
import {
  calendarActivity,
  dateKey,
  nativeTokenUsageRecords,
  tokensByDate,
  tokensByProvider,
  totalTokens,
  type TokenActivityRange,
} from "../../workspace/tokenActivity";

type TokenActivityProps = {
  snapshot: TokenActivitySnapshot | null;
  loading: boolean;
  error: string | null;
  onRefresh: () => void;
};

const RANGE_LABELS: Record<TokenActivityRange, string> = {
  daily: "Today",
  weekly: "7 days",
  cumulative: "All time",
};

const numberFormat = new Intl.NumberFormat("en-US");
const compactFormat = new Intl.NumberFormat("en-US", {
  notation: "compact",
  maximumFractionDigits: 1,
});

const REFRESH_HINT_DISMISSED_KEY = "proofstack:dashboard-refresh-hint-dismissed";
const REFRESH_HINT_DELAY_MS = 2_200;

function formatTokens(tokens: number): string {
  return numberFormat.format(tokens);
}

function formatCompactTokens(tokens: number): string {
  return compactFormat.format(tokens);
}

function formatDay(timestamp: number, options: Intl.DateTimeFormatOptions): string {
  return new Intl.DateTimeFormat("en-US", options).format(timestamp);
}

function rangeCopy(range: TokenActivityRange): string {
  if (range === "daily") return "tokens used today";
  if (range === "weekly") return "tokens used in the last 7 days";
  return "tokens recorded from local CLI histories";
}

function providerTotalRows(
  providers: TokenActivityProvider[],
  providerTotals: Array<{ providerId: string; tokens: number }>,
): Array<TokenActivityProvider & { tokens: number }> {
  const totals = new Map(providerTotals.map((entry) => [entry.providerId, entry.tokens]));
  return providers
    .map((provider) => ({ ...provider, tokens: totals.get(provider.providerId) ?? 0 }))
    .sort((left, right) => right.tokens - left.tokens || left.displayName.localeCompare(right.displayName));
}

type TrendDay = {
  timestamp: number;
  key: string;
  tokens: number;
};

function trendDays(byDate: Map<string, number>, now: number, count: number): TrendDay[] {
  const end = new Date(now);
  end.setHours(0, 0, 0, 0);
  return Array.from({ length: count }, (_, index) => {
    const date = new Date(end);
    date.setDate(end.getDate() - (count - 1 - index));
    const timestamp = date.getTime();
    const key = dateKey(timestamp);
    return { timestamp, key, tokens: byDate.get(key) ?? 0 };
  });
}

function chartPath(days: TrendDay[], maximum: number): { area: string; line: string } {
  const width = 1000;
  const height = 220;
  const baseline = height - 12;
  const points = days.map((day, index) => {
    const x = days.length === 1 ? width / 2 : (index / (days.length - 1)) * width;
    const y = baseline - (day.tokens / maximum) * (baseline - 16);
    return [x, y] as const;
  });
  const line = points.map(([x, y]) => `${x.toFixed(2)},${y.toFixed(2)}`).join(" ");
  const area = `M ${points[0]?.[0] ?? 0} ${baseline} L ${points
    .map(([x, y]) => `${x.toFixed(2)} ${y.toFixed(2)}`)
    .join(" L ")} L ${points[points.length - 1]?.[0] ?? width} ${baseline} Z`;
  return { area, line };
}

function shortDayLabel(timestamp: number): string {
  return formatDay(timestamp, { month: "short", day: "numeric" });
}

function SkeletonBlock({ className = "" }: { className?: string }) {
  return (
    <span
      className={["token-activity__skeleton-block", className].filter(Boolean).join(" ")}
      aria-hidden="true"
    />
  );
}

function TokenActivitySkeleton() {
  return (
    <div className="token-activity__skeleton" aria-busy="true" aria-live="polite">
      <span className="visually-hidden" role="status">
        Reading provider histories…
      </span>

      <div className="token-activity__hero token-activity__hero--skeleton">
        <div className="token-activity__skeleton-total">
          <SkeletonBlock className="token-activity__skeleton-label" />
          <SkeletonBlock className="token-activity__skeleton-number" />
          <SkeletonBlock className="token-activity__skeleton-copy" />
        </div>
        <div className="token-activity__metrics token-activity__metrics--skeleton">
          {["one", "two", "three"].map((item) => (
            <div key={item}>
              <SkeletonBlock className="token-activity__skeleton-label" />
              <SkeletonBlock className="token-activity__skeleton-metric" />
            </div>
          ))}
        </div>
      </div>

      <div className="token-activity__layout">
        <div className="token-activity__chart-panel token-activity__chart-panel--skeleton">
          <div className="token-activity__skeleton-heading">
            <div>
              <SkeletonBlock className="token-activity__skeleton-heading-title" />
              <SkeletonBlock className="token-activity__skeleton-heading-copy" />
            </div>
            <SkeletonBlock className="token-activity__skeleton-period" />
          </div>
          <div className="token-activity__skeleton-chart" aria-hidden="true">
            {[32, 48, 38, 62, 50, 74, 58, 84, 68, 46, 70, 56, 91, 72, 64, 78, 53, 66].map(
              (height, index) => <span key={index} style={{ height: `${height}%` }} />,
            )}
          </div>
          <div className="token-activity__skeleton-chart-labels">
            <SkeletonBlock />
            <SkeletonBlock />
            <SkeletonBlock />
            <SkeletonBlock />
          </div>
        </div>

        <aside className="token-activity__providers token-activity__providers--skeleton" aria-hidden="true">
          <div className="token-activity__skeleton-heading">
            <SkeletonBlock className="token-activity__skeleton-heading-title" />
            <SkeletonBlock className="token-activity__skeleton-period" />
          </div>
          <div className="token-activity__skeleton-provider-list">
            {["one", "two", "three", "four"].map((item) => (
              <div key={item}>
                <div className="token-activity__skeleton-provider-heading">
                  <SkeletonBlock className="token-activity__skeleton-provider-name" />
                  <SkeletonBlock className="token-activity__skeleton-provider-total" />
                </div>
                <SkeletonBlock className="token-activity__skeleton-provider-bar" />
              </div>
            ))}
          </div>
        </aside>
      </div>

      <section className="token-activity__calendar-panel token-activity__calendar-panel--skeleton" aria-hidden="true">
        <div className="token-activity__skeleton-heading">
          <div>
            <SkeletonBlock className="token-activity__skeleton-heading-title" />
            <SkeletonBlock className="token-activity__skeleton-heading-copy" />
          </div>
          <SkeletonBlock className="token-activity__skeleton-period" />
        </div>
        <div className="token-activity__skeleton-calendar">
          {Array.from({ length: 84 }, (_, index) => <span key={index} />)}
        </div>
      </section>
    </div>
  );
}

export function TokenActivity({
  snapshot,
  loading,
  error,
  onRefresh,
}: TokenActivityProps) {
  const [range, setRange] = useState<TokenActivityRange>("daily");
  const [now, setNow] = useState(() => Date.now());
  const [showRefreshHint, setShowRefreshHint] = useState(false);

  useEffect(() => {
    try {
      if (window.localStorage.getItem(REFRESH_HINT_DISMISSED_KEY) === "true") return;
    } catch {
      // Storage can be unavailable in a locked-down webview; the hint still
      // works for this visit in that case.
    }

    const timer = window.setTimeout(() => setShowRefreshHint(true), REFRESH_HINT_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, []);

  const dismissRefreshHint = () => setShowRefreshHint(false);
  const dismissRefreshHintForever = () => {
    try {
      window.localStorage.setItem(REFRESH_HINT_DISMISSED_KEY, "true");
    } catch {
      // Dismissing for this visit is still useful if persistent storage fails.
    }
    setShowRefreshHint(false);
  };

  useEffect(() => {
    if (snapshot !== null) setNow(Date.now());
  }, [snapshot?.scannedAt]);

  const records = useMemo(
    () => (snapshot === null ? [] : nativeTokenUsageRecords(snapshot)),
    [snapshot],
  );
  const byDate = useMemo(() => tokensByDate(records), [records]);
  const total = totalTokens(records, range, now);
  const weeklyTotal = totalTokens(records, "weekly", now);
  const cumulativeTotal = totalTokens(records, "cumulative", now);
  const providerTotals = tokensByProvider(records, range, now);
  const providers = useMemo(
    () => providerTotalRows(snapshot?.providers ?? [], providerTotals),
    [providerTotals, snapshot?.providers],
  );
  const visibleProviders = providers.slice(0, 5);
  const maximumProviderTokens = Math.max(1, ...visibleProviders.map((provider) => provider.tokens));
  const days = useMemo(() => trendDays(byDate, now, 30), [byDate, now]);
  const maximumDayTokens = Math.max(1, ...days.map((day) => day.tokens));
  const chart = useMemo(
    () => chartPath(days, maximumDayTokens),
    [days, maximumDayTokens],
  );
  const calendarDays = useMemo(() => calendarActivity(byDate, now), [byDate, now]);
  const calendarColumns = Math.max(1, ...calendarDays.map((day) => day.week + 1));
  const calendarTotal = calendarDays.reduce((sum, day) => sum + day.tokens, 0);
  const monthLabels = useMemo(() => {
    const labels: Array<{ key: string; label: string; week: number }> = [];
    let previousMonth = -1;
    for (const day of calendarDays) {
      const date = new Date(day.timestamp);
      if (date.getMonth() === previousMonth) continue;
      previousMonth = date.getMonth();
      labels.push({
        key: `${date.getFullYear()}-${date.getMonth()}`,
        label: formatDay(day.timestamp, { month: "short" }),
        week: day.week,
      });
    }
    return labels;
  }, [calendarDays]);
  const peak = days.reduce((best, day) => (day.tokens > best.tokens ? day : best), days[0] ?? { timestamp: now, key: dateKey(now), tokens: 0 });
  const scanLabel = snapshot === null
    ? "Waiting for local history scan"
    : `Scanned ${formatDay(snapshot.scannedAt, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" })}`;

  return (
    <section className="token-activity" aria-labelledby="token-activity-title">
      <header className="token-activity__head">
        <div>
          <p className="token-activity__eyebrow">Desktop dashboard / usage</p>
          <h1 id="token-activity-title" className="token-activity__title">
            Token activity
          </h1>
          <p className="token-activity__lede">
            One view of the token usage recorded by supported CLIs on this machine.
          </p>
        </div>
        <div className="token-activity__refresh-wrap">
          <button
            className="token-activity__refresh"
            type="button"
            onClick={onRefresh}
            disabled={loading}
          >
            {loading ? (snapshot === null ? "Scanning…" : "Refreshing…") : "Refresh data"}
          </button>
          {showRefreshHint ? (
            <div className="token-activity__refresh-hint" role="status" aria-live="polite">
              <div className="token-activity__refresh-hint-copy">
                <strong>Data doesn’t seem correct?</strong>
                <span>Please refresh data to read the latest local history.</span>
              </div>
              <div className="token-activity__refresh-hint-actions">
                <button type="button" className="token-activity__refresh-hint-dismiss" onClick={dismissRefreshHintForever}>
                  Don’t show again
                </button>
                <button type="button" className="token-activity__refresh-hint-confirm" onClick={dismissRefreshHint}>
                  Got it!
                </button>
              </div>
            </div>
          ) : null}
        </div>
      </header>

      <div className="token-activity__tabs" role="tablist" aria-label="Token activity range">
        {(Object.keys(RANGE_LABELS) as TokenActivityRange[]).map((item) => (
          <button
            key={item}
            type="button"
            role="tab"
            aria-selected={range === item}
            data-current={range === item}
            onClick={() => setRange(item)}
          >
            {RANGE_LABELS[item]}
          </button>
        ))}
      </div>

      {error !== null ? (
        <p className="token-activity__error" role="alert">
          {error}
        </p>
      ) : null}

      {snapshot === null && loading ? (
        <TokenActivitySkeleton />
      ) : (
        <>
          <div className="token-activity__hero">
            <div className="token-activity__hero-total">
              <p className="token-activity__summary-label">{RANGE_LABELS[range]}</p>
              <p className="token-activity__total">{formatTokens(total)}</p>
              <p className="token-activity__summary-copy">{rangeCopy(range)}</p>
            </div>
            <div className="token-activity__metrics" aria-label="Token usage summary">
              <div>
                <span>Last 7 days</span>
                <strong>{formatCompactTokens(weeklyTotal)}</strong>
              </div>
              <div>
                <span>All time</span>
                <strong>{formatCompactTokens(cumulativeTotal)}</strong>
              </div>
              <div>
                <span>Peak day</span>
                <strong>{formatCompactTokens(peak.tokens)}</strong>
              </div>
            </div>
          </div>

          <div className="token-activity__layout">
            <div className="token-activity__chart-panel">
              <div className="token-activity__chart-head">
                <div>
                  <p>All-platform usage</p>
                  <span>Daily totals across installed CLI providers</span>
                </div>
                <span className="token-activity__chart-period">Last 30 days</span>
              </div>
              <div className="token-activity__chart-wrap">
                <div className="token-activity__chart-y" aria-hidden="true">
                  <span>{formatCompactTokens(maximumDayTokens)}</span>
                  <span>{formatCompactTokens(Math.round(maximumDayTokens / 2))}</span>
                  <span>0</span>
                </div>
                <svg
                  className="token-activity__trend"
                  viewBox="0 0 1000 220"
                  preserveAspectRatio="none"
                  role="img"
                  aria-label="Daily token usage across all installed CLI providers for the last 30 days"
                >
                  <defs>
                    <linearGradient id="token-activity-fill" x1="0" y1="0" x2="0" y2="1">
                      <stop offset="0%" stopColor="var(--activity-high)" stopOpacity="0.36" />
                      <stop offset="100%" stopColor="var(--activity-high)" stopOpacity="0" />
                    </linearGradient>
                  </defs>
                  {[16, 118, 208].map((y) => (
                    <line
                      key={y}
                      x1="0"
                      x2="1000"
                      y1={y}
                      y2={y}
                      className="token-activity__grid-line"
                    />
                  ))}
                  <path d={chart.area} className="token-activity__trend-area" />
                  <polyline points={chart.line} className="token-activity__trend-line" />
                  {days.map((day, index) => {
                    const x = days.length === 1 ? 500 : (index / (days.length - 1)) * 1000;
                    const y = 208 - (day.tokens / maximumDayTokens) * 192;
                    return (
                      <circle
                        key={day.key}
                        cx={x}
                        cy={y}
                        r="4"
                        className="token-activity__trend-point"
                      >
                        <title>{`${shortDayLabel(day.timestamp)} · ${formatTokens(day.tokens)} tokens`}</title>
                      </circle>
                    );
                  })}
                </svg>
              </div>
              <div className="token-activity__chart-x" aria-hidden="true">
                {[0, 7, 14, 21, 29].map((index) => (
                  <span key={days[index]?.key ?? index}>{days[index] === undefined ? "" : shortDayLabel(days[index].timestamp)}</span>
                ))}
              </div>
              <p className="token-activity__chart-note">
                Highest day: {formatDay(peak.timestamp, { month: "short", day: "numeric" })} · {formatTokens(peak.tokens)} tokens
              </p>
            </div>

            <aside className="token-activity__providers" aria-label="Top used CLIs">
              <div className="token-activity__section-head">
                <span>Top used CLIs</span>
                <span>{RANGE_LABELS[range]}</span>
              </div>
              {visibleProviders.length === 0 ? (
                <p className="token-activity__empty">
                  No installed CLI providers were detected.
                </p>
              ) : (
                <div className="token-activity__provider-list">
                  {visibleProviders.map((provider) => (
                    <div className="token-activity__provider" key={provider.providerId}>
                      <div className="token-activity__provider-heading">
                        <span className="token-activity__provider-name">
                          <AgentIcon iconKey={provider.iconKey || provider.providerId} size={16} colored />
                          {provider.displayName}
                        </span>
                        <strong>{formatTokens(provider.tokens)}</strong>
                      </div>
                      <div className="token-activity__provider-bar" aria-hidden="true">
                        <span style={{ width: `${(provider.tokens / maximumProviderTokens) * 100}%` }} />
                      </div>
                      {provider.tokens === 0 ? (
                        <span className="token-activity__provider-note">
                          {provider.note ?? "No usage in this range"}
                        </span>
                      ) : null}
                    </div>
                  ))}
                </div>
              )}
            </aside>
          </div>

          <section className="token-activity__calendar-panel" aria-labelledby="token-calendar-title">
            <div className="token-activity__calendar-head">
              <div>
                <h2 id="token-calendar-title">Activity history</h2>
                <p>{formatTokens(calendarTotal)} tokens recorded over the past 365 days</p>
              </div>
              <span>Past year</span>
            </div>

            <div className="token-activity__calendar-shell">
              <div className="token-activity__weekdays" aria-hidden="true">
                <span>Mon</span>
                <span>Wed</span>
                <span>Fri</span>
              </div>
              <div className="token-activity__calendar-scroll">
                <div
                  className="token-activity__months"
                  style={{ gridTemplateColumns: `repeat(${calendarColumns}, var(--activity-cell))` }}
                  aria-hidden="true"
                >
                  {monthLabels.map((month) => (
                    <span key={month.key} style={{ gridColumnStart: month.week + 1 }}>
                      {month.label}
                    </span>
                  ))}
                </div>
                <div
                  className="token-activity__calendar"
                  style={{ gridTemplateColumns: `repeat(${calendarColumns}, var(--activity-cell))` }}
                  role="grid"
                  aria-label="Daily token activity for the past 365 days"
                >
                  {calendarDays.map((day) => {
                    const date = formatDay(day.timestamp, {
                      month: "short",
                      day: "numeric",
                      year: "numeric",
                    });
                    const detail = `${formatTokens(day.tokens)} tokens on ${date}`;
                    return (
                      <button
                        className="token-activity__calendar-day"
                        key={day.key}
                        type="button"
                        role="gridcell"
                        data-level={day.level}
                        data-tooltip={detail}
                        title={detail}
                        aria-label={detail}
                        tabIndex={day.tokens > 0 ? 0 : -1}
                        style={{ gridColumnStart: day.week + 1, gridRowStart: day.weekday + 1 }}
                      />
                    );
                  })}
                </div>
              </div>
            </div>

            <div className="token-activity__calendar-footer">
              <span>Each square is one local calendar day. Focus an active day for its exact total.</span>
              <div className="token-activity__legend" aria-label="Token activity intensity from none to most">
                <span>None</span>
                {[0, 1, 2, 3, 4].map((level) => (
                  <i key={level} data-level={level} aria-hidden="true" />
                ))}
                <span>Most</span>
              </div>
            </div>
          </section>
        </>
      )}

      <footer className="token-activity__footer">
        <span className="token-activity__status-dot" data-refreshing={loading} aria-hidden="true" />
        <span>{scanLabel}</span>
        {snapshot !== null && loading ? <span>Updating after manual refresh…</span> : null}
        <span>Local provider histories only · no estimates</span>
      </footer>
    </section>
  );
}
