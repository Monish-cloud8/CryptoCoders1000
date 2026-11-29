import { Mark } from "./Mark";

export type OrbState = "standby" | "listening" | "thinking";

const LABELS: Record<OrbState, string> = {
  standby: "STANDBY",
  listening: "LISTENING",
  thinking: "ROUTING",
};

/**
 * The status orb: the one element in the app allowed a glow.
 *
 * It is a readout, not a control. The mic and the composer are how you talk to
 * the Manager, so the orb never claims to be tappable — it says which of three
 * things the Manager is doing, loudly enough to read from across the room. That
 * volume is affordable because it only ever appears on an empty screen, before
 * there is a conversation to compete with.
 */
export function ProofOrb({ state }: { state: OrbState }) {
  return (
    <div className="orb" data-state={state}>
      <span className="orb__body" aria-hidden="true">
        <span className="orb__core">
          {/* The mark, thinking. §5: the satellites pulsing in sequence around
              the hub is the app's only loading indicator, so the thing that
              says "FlagForge AI is routing" is the same shape as the thing that
              says "an agent is working". */}
          <Mark size={30} thinking={state === "thinking"} />
        </span>
      </span>
      <p className="orb__label" role="status">
        {LABELS[state]}
        <span className="orb__caret" aria-hidden="true">
          _
        </span>
      </p>
    </div>
  );
}
