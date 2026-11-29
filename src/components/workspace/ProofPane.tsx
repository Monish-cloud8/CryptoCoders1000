import { ShieldCheckIcon } from "../Icons";
import { WorkspacePane } from "./WorkspacePane";
import type { ProofSummary } from "../../workspace/proof";

type ProofPaneProps = {
  summary: ProofSummary;
  collapsed: boolean;
  focused: boolean;
  onToggleCollapse: () => void;
  onFocus: () => void;
};

/**
 * What FlagForge AI can actually stand behind. Every line here is backed by a
 * stored record or says plainly that it is not available — the pane has no way
 * to report verification, because nothing verifies anything yet.
 */
export function ProofPane({
  summary,
  collapsed,
  focused,
  onToggleCollapse,
  onFocus,
}: ProofPaneProps) {
  return (
    <WorkspacePane
      paneId="proof"
      title="Proof Status"
      icon={<ShieldCheckIcon size={13} />}
      statusLabel={summary.readiness}
      tone="warn"
      collapsed={collapsed}
      focused={focused}
      onToggleCollapse={onToggleCollapse}
      onFocus={onFocus}
      meta={<span className="pane-tag">{summary.headline}</span>}
    >
      <p className="proof-statement">{summary.statement}</p>

      {summary.sections.map((section) => (
        <div key={section.id} className="proof-section">
          <div className="proof-section__head">
            <p className="proof-section__title">{section.title}</p>
            <span
              className={`proof-section__status proof-section__status--${section.status}`}
            >
              {section.statusLabel}
            </span>
          </div>
          <p className="proof-section__summary">{section.summary}</p>
          {section.items.length > 0 ? (
            <ul className="proof-list">
              {section.items.map((item) => (
                <li key={item.label} className="proof-list__item">
                  <span
                    className={
                      item.recorded
                        ? "proof-list__mark proof-list__mark--recorded"
                        : "proof-list__mark"
                    }
                    aria-hidden="true"
                  />
                  <span className="proof-list__label">{item.label}</span>
                  <span className="proof-list__detail">{item.detail}</span>
                </li>
              ))}
            </ul>
          ) : null}
        </div>
      ))}
    </WorkspacePane>
  );
}
