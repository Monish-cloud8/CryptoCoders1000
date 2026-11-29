import { CloseIcon } from "../../Icons";
import {
  AUTONOMY_HINTS,
  AUTONOMY_LABELS,
  INTELLIGENCE_ORDER,
  QUALITY_LABELS,
} from "../../../workspace/conversation";
import { INTELLIGENCE_LABELS, MODEL_PREFERENCE_LABELS } from "../../../workspace/brain";
import type {
  AutonomyMode,
  BudgetPreference,
  ConversationSettingsInput,
  ManagerIntelligence,
  ManagerModelPreference,
  ModelConfirmation,
  RuntimeDetection,
} from "../../../types";

const AUTONOMY_ORDER: ReadonlyArray<AutonomyMode> = [
  "manual",
  "guided",
  "autonomousWithinScope",
];

const MODEL_ORDER: ReadonlyArray<ManagerModelPreference> = [
  "automatic",
  "economy",
  "balanced",
  "advanced",
];

type AdvancedSettingsProps = {
  settings: ConversationSettingsInput;
  managerModel: ModelConfirmation;
  runtimes: RuntimeDetection[] | null;
  onChange: (settings: ConversationSettingsInput) => void;
  onClose: () => void;
};

/**
 * Everything the ordinary request does not need.
 *
 * Kept out of the conversation on purpose: a person describing a bug should not
 * have to walk past a runtime picker to do it. Nothing in here starts anything;
 * it is stored and applied to the next message.
 */
export function AdvancedSettings({
  settings,
  managerModel,
  runtimes,
  onChange,
  onClose,
}: AdvancedSettingsProps) {
  const set = (patch: Partial<ConversationSettingsInput>) =>
    onChange({ ...settings, ...patch });

  return (
    <div className="mcv__settings" role="dialog" aria-label="Manager settings">
      <header className="mcv__settings-head">
        <h2 className="mcv__settings-title">Manager settings</h2>
        <span className="mcv__spacer" />
        <button
          type="button"
          className="mcv__icon-btn"
          aria-label="Close settings"
          onClick={onClose}
        >
          <CloseIcon size={13} />
        </button>
      </header>

      <div className="mcv__settings-body">
        <fieldset className="mcv__field">
          <legend>Autonomy</legend>
          <div className="mcv__segmented">
            {AUTONOMY_ORDER.map((mode) => (
              <button
                key={mode}
                type="button"
                className="mcv__segment"
                aria-pressed={settings.autonomyMode === mode}
                onClick={() => set({ autonomyMode: mode })}
              >
                {AUTONOMY_LABELS[mode]}
              </button>
            ))}
          </div>
          <p className="mcv__quiet">{AUTONOMY_HINTS[settings.autonomyMode]}</p>
        </fieldset>

        <label className="mcv__field">
          <span className="mcv__field-label">Most agents</span>
          <select
            value={settings.maximumAgents ?? ""}
            onChange={(event) =>
              set({
                maximumAgents:
                  event.currentTarget.value === ""
                    ? null
                    : Number(event.currentTarget.value),
              })
            }
          >
            <option value="">Let the Manager choose</option>
            {[1, 2, 3, 4, 6, 8].map((count) => (
              <option key={count} value={count}>
                {count}
              </option>
            ))}
          </select>
        </label>

        <label className="mcv__field">
          <span className="mcv__field-label">Speed versus quality</span>
          <select
            value={settings.qualityPreference}
            onChange={(event) =>
              set({
                qualityPreference: event.currentTarget.value as BudgetPreference,
              })
            }
          >
            {(["economical", "balanced", "thorough"] as const).map((choice) => (
              <option key={choice} value={choice}>
                {QUALITY_LABELS[choice]}
              </option>
            ))}
          </select>
        </label>

        <label className="mcv__field">
          <span className="mcv__field-label">Manager runtime</span>
          <select
            value={settings.intelligence}
            onChange={(event) =>
              set({
                intelligence: event.currentTarget.value as ManagerIntelligence,
              })
            }
          >
            {INTELLIGENCE_ORDER.map((choice) => (
              <option key={choice} value={choice}>
                {INTELLIGENCE_LABELS[choice]}
              </option>
            ))}
          </select>
        </label>

        <label className="mcv__field">
          <span className="mcv__field-label">Manager model</span>
          <select
            value={settings.modelPreference}
            disabled={settings.intelligence === "deterministicOnly"}
            onChange={(event) =>
              set({
                modelPreference: event.currentTarget
                  .value as ManagerModelPreference,
              })
            }
          >
            {MODEL_ORDER.map((choice) => (
              <option key={choice} value={choice}>
                {MODEL_PREFERENCE_LABELS[choice]}
              </option>
            ))}
          </select>
          {/* Named by the Rust catalog, and honest about what is confirmed. */}
          <span className="mcv__quiet">{managerModel.note}</span>
        </label>

        <label className="mcv__field mcv__field--wide">
          <span className="mcv__field-label">
            Never change these paths (one per line)
          </span>
          <textarea
            rows={3}
            value={settings.protectedPaths.join("\n")}
            placeholder="src-tauri/src/session.rs"
            onChange={(event) =>
              set({
                protectedPaths: event.currentTarget.value
                  .split("\n")
                  .map((line) => line.trim())
                  .filter((line) => line.length > 0),
              })
            }
          />
          <span className="mcv__quiet">
            Copied into every assignment's DO NOT CHANGE section.
          </span>
        </label>

        <div className="mcv__field mcv__field--wide">
          <span className="mcv__field-label">CLI readiness</span>
          <ul className="mcv__runtimes">
            {(runtimes ?? []).map((entry) => (
              <li key={entry.runtimeId}>
                <span className="mcv__dot" data-ready={entry.readiness} />
                {entry.displayName}
                {entry.version !== null ? ` ${entry.version}` : ""} —{" "}
                {entry.readiness === "ready"
                  ? "ready"
                  : entry.readiness === "authenticationRequired"
                    ? "requires attention"
                    : "not available"}
              </li>
            ))}
            {(runtimes ?? []).length === 0 ? (
              <li className="mcv__quiet">No CLI detected on this machine.</li>
            ) : null}
          </ul>
        </div>
      </div>
    </div>
  );
}
