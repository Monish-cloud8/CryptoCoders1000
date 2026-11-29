import { SquadWizardMissionField } from "./SquadWizardMissionField";
import type { SquadWizardDraft } from "../../workspace/squadWizard";

type SquadWizardMissionProps = {
  draft: SquadWizardDraft;
  onDraftChange: (
    change: (current: SquadWizardDraft) => SquadWizardDraft,
  ) => void;
};

/**
 * Screen B: the mission, and nothing else on the page.
 *
 * The mission is what the coordinator decomposes and what every agent is handed
 * verbatim, so it is given the room of a page rather than a chat line — and it
 * is asked for on its own, because a second field beside it is a second thing to
 * think about while writing the one that matters.
 */
export function SquadWizardMission({
  draft,
  onDraftChange,
}: SquadWizardMissionProps) {
  return (
    <section className="wstep" aria-labelledby="squad-mission">
      <h2 className="wstep__title visually-hidden" id="squad-mission">
        Mission
      </h2>
      <SquadWizardMissionField
        projectId={draft.projectId}
        mission={draft.mission}
        accepted={draft.acceptedMentions}
        onChange={(mission, acceptedMentions) =>
          onDraftChange((current) => ({
            ...current,
            mission,
            acceptedMentions,
          }))
        }
      />
    </section>
  );
}
