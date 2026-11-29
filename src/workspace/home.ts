/** Product choices shown on `/`. Keep this list to the primary destinations. */

/** The tagline, in the app's own words — a short form of PROOF_STATEMENT. */
export const HOME_HEADLINE = "Prove the work.";
export const HOME_LEDE = "Choose how you want to work.";
export const PROOF_STATEMENT =
  "Agents do not claim work is complete. They provide proof.";

export type ProductModeId = "proofspace" | "proofswarm" | "proofcheck";

export interface ProductMode {
  id: ProductModeId;
  /** The product name, as it appears on the row. */
  title: string;
  /**
   * The subline under the name on the launcher. One line, one job: say what
   * this mode does in the user's terms. `note` carries the longer detail.
   */
  description: string;
  note: string;
}

export const PRODUCT_MODES: ReadonlyArray<ProductMode> = [
  {
    id: "proofspace",
    title: "Code",
    description: "Launch and manage independent coding-agent terminals.",
    note: "The existing multi-terminal workspace.",
  },
  {
    id: "proofswarm",
    title: "ProofSwarm",
    description: "Plan, launch, and verify a coordinated agent team.",
    note: "Visible agent terminals, topology, messages, review gates, and proof.",
  },
  {
    id: "proofcheck",
    title: "ProofCheck",
    description: "Find release-blocking issues before you ship.",
    note: "A real browser, specialised testers, deterministic scoring, a launch verdict.",
  },
];
