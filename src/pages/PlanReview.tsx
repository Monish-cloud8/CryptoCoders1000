import { Badge } from "../components/Badge";
import { Button } from "../components/Button";
import {
  ClassificationCard,
  ModelDecisionCard,
} from "../components/DecisionCards";
import { AgentActivityCard } from "../components/AgentActivity";
import { ArrowLeftIcon } from "../components/Icons";
import { InfoCard } from "../components/InfoCard";
import {
  TIER_LABELS,
  type AgentEventRecord,
  type AgentRunRecord,
  type PlanResult,
} from "../types";

type PlanReviewProps = {
  result: PlanResult;
  /** The run that produced this plan, when it is still in memory. */
  run: AgentRunRecord | null;
  events: AgentEventRecord[];
  onEditRequest: () => void;
  onBackToProject: () => void;
};

export function PlanReview({
  result,
  run,
  events,
  onEditRequest,
  onBackToProject,
}: PlanReviewProps) {
  const { plan, classification, decision, context, taskRequest } = result;

  return (
    <section className="page">
      <div className="page__nav">
        <Button
          variant="ghost"
          icon={<ArrowLeftIcon size={16} />}
          onClick={onBackToProject}
        >
          Back to project
        </Button>
        <Button variant="ghost" onClick={onEditRequest}>
          Edit request
        </Button>
      </div>

      <header className="page__header">
        <h1 className="page__title">Plan for {context.projectName}</h1>
        <p className="page__path">{context.projectPath}</p>
        <div className="badges">
          <Badge tone="accent">
            {TIER_LABELS[plan.selectedModelTier]} tier
          </Badge>
          <Badge>Generated {new Date(plan.generatedAt).toLocaleString()}</Badge>
          {plan.isMock ? <Badge tone="warning">Mock plan</Badge> : null}
        </div>
      </header>

      <ul className="notices">
        {plan.notices.map((notice) => (
          <li key={notice}>{notice}</li>
        ))}
      </ul>

      <section className="section">
        <h2 className="section__title">Your request</h2>
        <blockquote className="quote">{taskRequest.prompt}</blockquote>
      </section>

      <section className="section">
        <h2 className="section__title">Planner activity</h2>
        {run ? (
          <AgentActivityCard
            run={run}
            events={events}
            isMockProvider={run.providerId === "mock"}
          />
        ) : (
          <p className="muted">
            Activity history unavailable for this older plan.
          </p>
        )}
      </section>

      <div className="card-grid">
        <ClassificationCard classification={classification} />
        <ModelDecisionCard decision={decision} />
      </div>

      <section className="section">
        <h2 className="section__title">Summary</h2>
        <p className="prose">{plan.summary}</p>
      </section>

      <section className="section">
        <h2 className="section__title">Assumptions</h2>
        <ul className="bullets">
          {plan.assumptions.map((assumption) => (
            <li key={assumption}>{assumption}</li>
          ))}
        </ul>
      </section>

      <section className="section">
        <h2 className="section__title">Likely affected areas</h2>
        <ul className="areas">
          {plan.likelyAffectedAreas.map((area) => (
            <li key={area.path} className="areas__item">
              <code>{area.path}</code>
              <span className="areas__reason">{area.reason}</span>
            </li>
          ))}
        </ul>
      </section>

      <section className="section">
        <h2 className="section__title">Implementation steps</h2>
        <ol className="steps">
          {plan.implementationSteps.map((step) => (
            <li key={step.order} className="steps__item">
              <span className="steps__number">{step.order}</span>
              <div className="steps__body">
                <p className="steps__title">
                  {step.title}
                  <span className="steps__area">{step.area}</span>
                </p>
                <p className="steps__detail">{step.detail}</p>
              </div>
            </li>
          ))}
        </ol>
      </section>

      <section className="section">
        <h2 className="section__title">Acceptance criteria</h2>
        <ul className="checklist">
          {plan.acceptanceCriteria.map((criterion) => (
            <li key={criterion.id} className="checklist__item">
              <span className="checklist__box" aria-hidden="true" />
              <div>
                <p className="checklist__statement">
                  <span className="checklist__id">{criterion.id}</span>
                  {criterion.statement}
                </p>
                <p className="checklist__verify">
                  How to verify: {criterion.howToVerify}
                </p>
              </div>
            </li>
          ))}
        </ul>
      </section>

      <section className="section">
        <h2 className="section__title">Risks</h2>
        <div className="stack">
          {plan.risks.map((risk) => (
            <InfoCard
              key={risk.id}
              title={risk.id}
              headline={
                <Badge tone={risk.severity === "high" ? "warning" : "neutral"}>
                  {risk.severity} severity
                </Badge>
              }
            >
              <p className="prose">{risk.description}</p>
              <p className="muted">Mitigation: {risk.mitigation}</p>
            </InfoCard>
          ))}
        </div>
      </section>

      <section className="section">
        <h2 className="section__title">Verification strategy</h2>
        <ul className="bullets">
          {plan.verificationStrategy.map((step) => (
            <li key={step}>{step}</li>
          ))}
        </ul>
      </section>

      <section className="section">
        <h2 className="section__title">Changed files</h2>
        {plan.changedFiles.length === 0 ? (
          <p className="notice-strong">{plan.notices.join(" ")}</p>
        ) : (
          <ul className="bullets">
            {plan.changedFiles.map((file) => (
              <li key={file}>{file}</li>
            ))}
          </ul>
        )}
      </section>

      <div className="page__nav">
        <Button onClick={onEditRequest}>Edit request</Button>
        <Button variant="ghost" onClick={onBackToProject}>
          Back to project
        </Button>
      </div>
    </section>
  );
}
