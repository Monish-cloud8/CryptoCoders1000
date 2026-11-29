import { Badge } from "./Badge";
import { InfoCard } from "./InfoCard";
import {
  COMPLEXITY_LABELS,
  TIER_LABELS,
  type ModelDecision,
  type TaskClassification,
} from "../types";

function percent(value: number): string {
  return `${Math.round(value * 100)}%`;
}

export function ClassificationCard({
  classification,
}: {
  classification: TaskClassification;
}) {
  return (
    <InfoCard
      title="Task classification"
      headline={
        <Badge
          tone={classification.complexity === "high" ? "warning" : "accent"}
        >
          {COMPLEXITY_LABELS[classification.complexity]}
        </Badge>
      }
    >
      <dl className="facts facts--flush">
        <div className="facts__row">
          <dt>Confidence</dt>
          <dd>{percent(classification.confidence)}</dd>
        </div>
        <div className="facts__row">
          <dt>Estimated files</dt>
          <dd>{classification.estimatedAffectedFiles}</dd>
        </div>
        <div className="facts__row">
          <dt>Sensitive areas</dt>
          <dd>
            {classification.touchesSensitiveArea
              ? classification.sensitiveAreas.join(", ")
              : "None detected"}
          </dd>
        </div>
      </dl>
      <p className="card__label">Why</p>
      <ul className="bullets">
        {classification.reasons.map((reason) => (
          <li key={reason}>{reason}</li>
        ))}
      </ul>
    </InfoCard>
  );
}

export function ModelDecisionCard({ decision }: { decision: ModelDecision }) {
  return (
    <InfoCard
      title="Model decision"
      headline={
        <Badge
          tone={decision.selectedTier === "advanced" ? "warning" : "accent"}
        >
          Selected tier: {TIER_LABELS[decision.selectedTier]}
        </Badge>
      }
    >
      <p className="card__label">Why</p>
      <ul className="bullets">
        {decision.reasons.map((reason) => (
          <li key={reason}>{reason}</li>
        ))}
      </ul>

      <p className="card__label">Upgrade conditions</p>
      <ul className="bullets">
        {decision.upgradeConditions.map((condition) => (
          <li key={condition}>{condition}</li>
        ))}
      </ul>

      <dl className="facts facts--flush">
        <div className="facts__row">
          <dt>Selected model</dt>
          <dd>
            {decision.selectedProviderId} · {decision.selectedModelId}
          </dd>
        </div>
        <div className="facts__row">
          <dt>Fallback</dt>
          <dd>
            {TIER_LABELS[decision.fallbackTier]}
            {decision.fallbackModelId ? ` · ${decision.fallbackModelId}` : ""}
          </dd>
        </div>
        <div className="facts__row">
          <dt>Source excerpts</dt>
          <dd>
            {decision.sourceExcerptCharacters.toLocaleString()} characters
          </dd>
        </div>
        <div className="facts__row">
          <dt>Estimated complete planning context</dt>
          <dd>
            {decision.estimatedCompleteContextCharacters.toLocaleString()}{" "}
            characters
          </dd>
        </div>
        <div className="facts__row">
          <dt>Confidence</dt>
          <dd>{percent(decision.confidence)}</dd>
        </div>
      </dl>
    </InfoCard>
  );
}
