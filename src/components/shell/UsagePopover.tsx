import { useState } from "react";
import { AgentIcon } from "../AgentIcon";
import { ChevronIcon, RefreshIcon } from "../Icons";
import {
  meterTone,
  meterWidth,
  type UsageProvider,
  type UsageReading,
} from "../../workspace/usage";

/** The two densities the panel can be drawn at. */
type UsageTab = "detailed" | "compact";

type UsagePopoverProps = {
  providers: UsageProvider[];
  readings: UsageReading[];
  /** True until the first runtime detection finishes. */
  pending?: boolean;
  onRefresh: () => void;
  /** Jumps to Settings, where the agents themselves are managed. */
  onManageAgents: () => void;
};

/**
 * The usage panel over the status bar's bottom-left cluster.
 *
 * The bar answers "how much is left" in one line; this is the same numbers
 * with room to breathe — every window per provider, when each resets, and how
 * stale the reading is behind a row's chevron. It never fetches on its own:
 * the readings are the status bar's, so the two can never disagree.
 */
export function UsagePopover({
  providers,
  readings,
  pending = false,
  onRefresh,
  onManageAgents,
}: UsagePopoverProps) {
  const [tab, setTab] = useState<UsageTab>("detailed");
  /** The one row whose full detail is open, if any. */
  const [expanded, setExpanded] = useState<string | null>(null);

  return (
    <div className="upop" role="dialog" aria-label="Provider usage">
      <header className="upop__head">
        <h2 className="upop__title">Usage</h2>
        <span className="upop__scope">detected</span>
        <button
          type="button"
          className="upop__refresh"
          onClick={onRefresh}
          title="Re-read provider usage"
          aria-label="Re-read provider usage"
        >
          <RefreshIcon size={12} />
        </button>
      </header>

      {providers.length === 0 ? (
        <p className="upop__empty">
          {pending
            ? "Checking which coding-agent CLIs are installed…"
            : "No coding-agent CLI was detected. Install one, then refresh detection in Settings."}
        </p>
      ) : (
        <>
          <div className="upop__tabs" role="tablist" aria-label="Detail level">
        <button
          type="button"
          role="tab"
          className="upop__tab"
          aria-selected={tab === "detailed"}
          data-active={tab === "detailed"}
          onClick={() => setTab("detailed")}
        >
          Detailed
        </button>
        <button
          type="button"
          role="tab"
          className="upop__tab"
          aria-selected={tab === "compact"}
          data-active={tab === "compact"}
          onClick={() => setTab("compact")}
        >
          Compact
        </button>
      </div>

          <ul className="upop__list">
        {providers.map((provider) => {
          const reading = readings.find((r) => r.providerId === provider.id);
          const windows = reading?.windows ?? [];
          const open = expanded === provider.id;
          return (
            <li key={provider.id}>
              <button
                type="button"
                className="upop__row-btn"
                onClick={() => setExpanded(open ? null : provider.id)}
                aria-expanded={open}
              >
                <span className="upop__row-glyph" aria-hidden="true">
                  <AgentIcon iconKey={provider.iconKey} size={14} colored />
                </span>
                <span className="upop__row-main">
                  <span className="upop__row-title-line">
                    <span className="upop__row-name">{provider.label}</span>
                    <span className="upop__row-sub">
                      {windows.length === 0
                        ? (reading?.hint ?? "No usage data yet")
                        : reading?.resetsIn
                          ? `Resets in ${reading.resetsIn}`
                          : null}
                    </span>
                  </span>
                  {windows.length > 0 ? (
                    tab === "detailed" ? (
                      <span className="upop__row-meters">
                        {windows.map((window) => (
                          <span className="upop__meter" key={window.key}>
                            <span className="upop__meter-label">
                              {window.label}
                            </span>
                            <span className="upop__meter-bar" aria-hidden="true">
                              <span
                                className="upop__meter-fill"
                                data-tone={meterTone(window.percentUsed)}
                                style={{
                                  width: `${meterWidth(window.percentUsed)}%`,
                                }}
                              />
                            </span>
                            <span
                              className="upop__meter-pct"
                              data-tone={meterTone(window.percentUsed)}
                            >
                              {window.percentUsed.toFixed(0)}%
                            </span>
                          </span>
                        ))}
                      </span>
                    ) : (
                      <span className="upop__row-compact">
                        {windows
                          .map(
                            (window) =>
                              `${window.label} ${window.percentUsed.toFixed(0)}%`,
                          )
                          .join(" · ")}
                      </span>
                    )
                  ) : null}
                </span>
                <span className="upop__chevron" aria-hidden="true">
                  <ChevronIcon size={12} open={open} />
                </span>
              </button>

              {open ? (
                <div className="upop__detail">
                  {windows.map((window) => (
                    <div className="upop__detail-row" key={window.key}>
                      <span className="upop__detail-label">{window.label}</span>
                      <span>{window.percentUsed.toFixed(0)}% used</span>
                      <span>
                        {window.resetsIn
                          ? `resets in ${window.resetsIn}`
                          : "no reset stated"}
                      </span>
                    </div>
                  ))}
                  <p className="upop__detail-note">
                    {windows.length === 0
                      ? (reading?.unavailable ?? "No usage data yet.")
                      : reading?.capturedAgo
                        ? `Read ${reading.capturedAgo}.`
                        : "Read under a minute ago."}
                  </p>
                </div>
              ) : null}
            </li>
          );
        })}
          </ul>
        </>
      )}

      <button type="button" className="upop__link" onClick={onManageAgents}>
        <span>Manage Agents…</span>
        <span className="upop__chevron" aria-hidden="true">
          <ChevronIcon size={12} />
        </span>
      </button>
    </div>
  );
}
