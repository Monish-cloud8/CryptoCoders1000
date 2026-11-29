/**
 * Proof status: FlagForge AI's differentiator, derived only from what is stored.
 *
 * Agents do not claim work is complete — they provide proof. So every section
 * here is either backed by a real record or says plainly that it is not
 * available. Nothing is ever reported as verified.
 *
 * Pure and dependency-free (types only) so it can be unit tested with
 * `node --test`.
 */

import type { AgentRunRecord, PlanResult } from "../types";

export const PROOF_STATEMENT =
  "Agents do not claim work is complete. They provide proof.";

export type ProofSectionStatus = "recorded" | "notAvailable";

export interface ProofItem {
  label: string;
  detail: string;
  /** True only when a stored record backs this line. */
  recorded: boolean;
}

export interface ProofSection {
  id: "planning" | "build" | "test" | "visual" | "review";
  title: string;
  status: ProofSectionStatus;
  statusLabel: string;
  summary: string;
  items: ProofItem[];
}

export interface ProofSummary {
  /** What FlagForge AI can actually stand behind right now. */
  headline: string;
  /** Shipping readiness, in words rather than a colour. */
  readiness: string;
  /**
   * Typed as `false`: making this true has to be a deliberate code change with
   * evidence behind it, not something a rendering tweak can flip.
   */
  readyToShip: false;
  verified: false;
  sections: ProofSection[];
  statement: string;
}

const NOT_AVAILABLE = "Not available yet.";

function unavailable(
  id: ProofSection["id"],
  title: string,
  summary: string,
): ProofSection {
  return {
    id,
    title,
    status: "notAvailable",
    statusLabel: NOT_AVAILABLE,
    summary,
    items: [],
  };
}

function percent(value: number): string {
  return `${Math.round(value * 100)}%`;
}

function planningSection(
  result: PlanResult | null,
  plannerRun: AgentRunRecord | null,
  plannerEventCount: number,
): ProofSection {
  if (result === null) {
    return unavailable(
      "planning",
      "Planning proof",
      "No plan has been generated for this project yet.",
    );
  }

  const { context, classification, decision, plan } = result;
  const items: ProofItem[] = [
    {
      label: "Context prepared",
      detail: `${context.totalEntriesScanned.toLocaleString()} entries scanned · ${context.totalContextChars.toLocaleString()} characters of source excerpts`,
      recorded: true,
    },
    {
      label: "Task classified",
      detail: `${classification.complexity} complexity at ${percent(classification.confidence)} confidence`,
      recorded: true,
    },
    {
      label: "Model selected",
      detail: `${decision.selectedProviderId} · ${decision.selectedModelId} (${decision.selectedTier})`,
      recorded: true,
    },
    {
      label: "Plan generated",
      detail: `${plan.implementationSteps.length} steps · ${plan.acceptanceCriteria.length} acceptance criteria · ${plan.risks.length} risks`,
      recorded: true,
    },
    {
      label: "Planner run recorded",
      detail:
        plannerRun === null
          ? "No run history was stored for this plan."
          : `${plannerEventCount} ordered events${plannerRun.durationMs === null ? "" : ` over ${plannerRun.durationMs} ms`}`,
      recorded: plannerRun !== null,
    },
    {
      label: "Files modified",
      detail:
        plan.changedFiles.length === 0
          ? "None. Planning is read-only and never edits your project."
          : `${plan.changedFiles.length} files recorded on the plan.`,
      recorded: true,
    },
    {
      label: "Commands executed",
      detail: "None. FlagForge AI has not run any project commands.",
      recorded: true,
    },
  ];

  return {
    id: "planning",
    title: "Planning proof",
    status: "recorded",
    statusLabel: "Recorded",
    summary: "Evidence below comes from stored planning records.",
    items,
  };
}

export interface ProofInput {
  result: PlanResult | null;
  plannerRun: AgentRunRecord | null;
  plannerEventCount: number;
}

/**
 * Builds the proof view. Build, test, visual and review proof are unavailable
 * by construction in this milestone: no agent produces them, so nothing can
 * report them.
 */
export function deriveProof({
  result,
  plannerRun,
  plannerEventCount,
}: ProofInput): ProofSummary {
  const planning = planningSection(result, plannerRun, plannerEventCount);
  const planned = planning.status === "recorded";

  return {
    headline: planned ? "Planning only" : "No proof recorded yet",
    readiness: planned ? "Not ready to ship" : "Awaiting planning",
    readyToShip: false,
    verified: false,
    statement: PROOF_STATEMENT,
    sections: [
      planning,
      unavailable(
        "build",
        "Build proof",
        "No builder has run, so no code changes or build output exist to show.",
      ),
      unavailable(
        "test",
        "Test proof",
        "No tests have been executed and no results have been recorded.",
      ),
      unavailable(
        "visual",
        "Visual proof",
        "No screenshots or visual checks have been captured.",
      ),
      unavailable(
        "review",
        "Review proof",
        "No review has run, so nothing has been approved or rejected.",
      ),
    ],
  };
}
