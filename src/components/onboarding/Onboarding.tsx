import { useEffect, useState } from "react";
import { AgentIcon } from "../AgentIcon";
import {
  AlertIcon,
  CheckIcon,
  MonitorIcon,
  MoonIcon,
  SlidersIcon,
  SoundIcon,
  SunIcon,
} from "../Icons";
import { Mark } from "../Mark";
import {
  ONBOARDING_STEPS,
  nextStep,
  previousStep,
  readChoices,
  stepNumber,
  writeChoices,
  markOnboarded,
  type OnboardingChoices,
  type OnboardingStep,
} from "../../workspace/onboarding";
import { applyTheme, systemTheme, type ThemePreference } from "../../workspace/theme";
import { autoPermissions, setAutoPermissions } from "../../lib/api";
import {
  playChime,
  readNotificationSettings,
  writeNotificationSettings,
} from "../../workspace/chime";
import type { RuntimeDetection } from "../../types";

type OnboardingProps = {
  runtimes: RuntimeDetection[] | null;
  /** Called once, when the user is through — by finishing or by skipping. */
  onDone: () => void;
};

const THEMES: ReadonlyArray<{
  id: ThemePreference;
  label: string;
  hint: string;
}> = [
  { id: "system", label: "System", hint: "Match OS" },
  { id: "dark", label: "Dark", hint: "Easy on the eyes" },
  { id: "light", label: "Light", hint: "Bright & crisp" },
];

/** A miniature of the app, for the theme cards. Pure decoration. */
function ThemePreview({ theme }: { theme: "dark" | "light" }) {
  return (
    <span className="onb-theme__preview" data-preview={theme} aria-hidden="true">
      <span className="onb-theme__preview-side">
        <i />
        <i />
        <i />
      </span>
      <span className="onb-theme__preview-mid">
        <i />
        <i />
      </span>
      <span className="onb-theme__preview-main" />
    </span>
  );
}

/**
 * First run, in three steps: which agent, which theme, and whether to be told
 * when something finishes.
 *
 * It is a separate surface from `SetupWizard` on purpose. That wizard builds a
 * *workspace* — a folder, a terminal count, an agent per pane — and it runs
 * every time you make one. This runs once and sets preferences that apply
 * before any workspace exists. Folding them together would mean answering
 * "which theme do you like" on every new workspace forever.
 *
 * Violet appears here, against the plan's monochrome rule for the shell, and
 * deliberately: the checked card is the one thing on screen that is *the
 * choice the user just made*, and this is a surface the shell's density
 * argument does not apply to. The scope is opted into by `.onboard` in
 * styles.css and reaches nothing else.
 */
export function Onboarding({ runtimes, onDone }: OnboardingProps) {
  const [step, setStep] = useState<OnboardingStep>("agent");
  const [choices, setChoices] = useState<OnboardingChoices>(readChoices);
  const [showAll, setShowAll] = useState(false);
  const [tested, setTested] = useState(false);
  // The permission answer lives in the workspace rather than in `choices`,
  // because the launch path reads it in Rust. Held here only so the card shows
  // what was chosen while the wizard is open.
  const [autoPermitted, setAutoPermitted] = useState(true);
  const [autoAgents, setAutoAgents] = useState<string[]>([]);

  useEffect(() => {
    let live = true;
    autoPermissions()
      .then((view) => {
        if (!live) return;
        setAutoPermitted(view.enabled);
        setAutoAgents(view.supportedAgentIds);
      })
      .catch(() => {
        // Unreadable means unanswered, which is the safe reading of it.
      });
    return () => {
      live = false;
    };
  }, []);

  const chooseAuto = (enabled: boolean) => {
    // Optimistic, then corrected: the card is a radio and must respond to the
    // click, but the stored answer is whatever Rust confirms.
    setAutoPermitted(enabled);
    setAutoPermissions(enabled)
      .then((view) => setAutoPermitted(view.enabled))
      .catch(() => setAutoPermitted(false));
  };

  const update = (change: Partial<OnboardingChoices>) => {
    setChoices((current) => {
      const next = { ...current, ...change };
      writeChoices(next);
      return next;
    });
  };

  const finish = () => {
    markOnboarded();
    onDone();
  };

  const advance = () => {
    const following = nextStep(step);
    if (following === null) finish();
    else setStep(following);
  };

  // ⌘↵ advances, which is what the footer chip advertises.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey) || event.key !== "Enter") return;
      event.preventDefault();
      advance();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  });

  // The shell is a surface, not an agent: it plans nothing, so it is never
  // offered as the default.
  const agentCandidates = (runtimes ?? []).filter(
    (runtime) => runtime.kind !== "shell",
  );
  const detected = agentCandidates.filter(
    (runtime) => runtime.installationStatus === "installed",
  );
  const undetected = agentCandidates.filter(
    (runtime) => runtime.installationStatus !== "installed",
  );
  const agentCards = showAll ? [...detected, ...undetected] : detected;

  const back = previousStep(step);

  return (
    <div className="onboard">
      <div className="onboard__sheet">
        <header className="onboard__brand">
          <Mark size={26} label="FlagForge AI" />
          <span>FlagForge AI</span>
        </header>

        <div className="onboard__progress">
          {ONBOARDING_STEPS.map((entry) => (
            <span
              key={entry}
              className="onboard__tick"
              data-state={
                entry === step
                  ? "current"
                  : stepNumber(entry) < stepNumber(step)
                    ? "done"
                    : "todo"
              }
            />
          ))}
          <span className="onboard__count">
            {stepNumber(step)} of {ONBOARDING_STEPS.length}
          </span>
        </div>

        <div className="onboard__body">
          {step === "agent" ? (
            <>
              <p className="onboard__eyebrow">Welcome to FlagForge AI</p>
              <h1 className="onboard__title">Pick your default agent</h1>
              <p className="onboard__lede">
                FlagForge AI works with every CLI agent. Choose the one you’ll
                reach for most. Switch any time.
              </p>

              <p className="onboard__group">
                <span className="onboard__group-dot" aria-hidden="true" />
                Detected on your system
                <span className="onboard__group-count">{detected.length}</span>
              </p>

              {agentCards.length === 0 ? (
                <p className="onboard__none">
                  No agent CLIs were found yet. You can pick one later in
                  Settings — nothing here needs one installed.
                </p>
              ) : (
                <ul className="onb-agents">
                  {agentCards.map((runtime) => {
                    const selected = choices.defaultAgentId === runtime.runtimeId;
                    const installed =
                      runtime.installationStatus === "installed";
                    return (
                      <li key={runtime.runtimeId}>
                        <button
                          type="button"
                          className="onb-agent"
                          data-selected={selected}
                          data-installed={installed}
                          aria-pressed={selected}
                          onClick={() =>
                            update({ defaultAgentId: runtime.runtimeId })
                          }
                        >
                          <span className="onb-agent__icon" aria-hidden="true">
                            <AgentIcon iconKey={runtime.iconKey} size={18} colored />
                          </span>
                          <span className="onb-agent__text">
                            <span className="onb-agent__name">
                              {runtime.displayName}
                            </span>
                            <span className="onb-agent__cmd">
                              {runtime.executablePath?.split("/").pop() ??
                                runtime.runtimeId}
                            </span>
                          </span>
                          {selected ? (
                            <span className="onb-agent__check" aria-hidden="true">
                              <CheckIcon size={12} />
                            </span>
                          ) : null}
                        </button>
                      </li>
                    );
                  })}
                </ul>
              )}

              {!showAll && undetected.length > 0 ? (
                <button
                  type="button"
                  className="onboard__more"
                  onClick={() => setShowAll(true)}
                >
                  Show {undetected.length} more agent
                  {undetected.length === 1 ? "" : "s"} →
                </button>
              ) : null}

              {/* The permission question, asked once. Open six panes and the
                  alternative is turning auto on six times, every time — which
                  is the thing this screen exists to not make you do. Stated as
                  a choice with both consequences visible, because a warning
                  behind an info glyph is a warning nobody reads. */}
              <fieldset className="onb-permissions">
                <legend className="onb-permissions__legend">
                  How should new panes start?
                </legend>
                <div className="onb-permissions__options">
                  <button
                    type="button"
                    role="radio"
                    aria-checked={autoPermitted}
                    className="onb-permission"
                    data-selected={autoPermitted}
                    onClick={() => chooseAuto(true)}
                  >
                    <span className="onb-permission__name">
                      Auto
                      {autoPermitted ? <CheckIcon size={12} /> : null}
                    </span>
                    <span className="onb-permission__note">
                      Every pane opens fully autonomous. The agent accepts
                      edits and tool use without asking for permission.
                    </span>
                  </button>
                  <button
                    type="button"
                    role="radio"
                    aria-checked={!autoPermitted}
                    className="onb-permission"
                    data-selected={!autoPermitted}
                    onClick={() => chooseAuto(false)}
                  >
                    <span className="onb-permission__name">
                      Ask
                      {!autoPermitted ? <CheckIcon size={12} /> : null}
                    </span>
                    <span className="onb-permission__note">
                      Leave every prompt where the agent put it. You approve
                      each edit in each pane.
                    </span>
                  </button>
                </div>
                <p className="onb-permissions__reach">
                  {autoAgents.length > 0
                    ? `Auto uses the full-autonomy control documented by ${autoAgents.length} CLIs. Changeable in Settings → Agents.`
                    : "Auto uses each CLI's own full-autonomy control. Changeable in Settings → Agents."}
                </p>
              </fieldset>
            </>
          ) : null}

          {step === "theme" ? (
            <>
              <h1 className="onboard__title">Make it feel like home</h1>
              <p className="onboard__lede">
                Pick the look you want to stare at for hours.
              </p>

              <ul className="onb-themes">
                {THEMES.map((option) => {
                  const selected = choices.theme === option.id;
                  return (
                    <li key={option.id}>
                      <button
                        type="button"
                        className="onb-theme"
                        data-selected={selected}
                        aria-pressed={selected}
                        onClick={() => {
                          update({ theme: option.id });
                          // Applied on click rather than on Continue: the whole
                          // point of the step is seeing it.
                          applyTheme(option.id);
                        }}
                      >
                        <ThemePreview
                          theme={
                            option.id === "system"
                              ? systemTheme()
                              : (option.id as "dark" | "light")
                          }
                        />
                        <span className="onb-theme__row">
                          <span className="onb-theme__name">
                            {option.id === "system" ? (
                              <MonitorIcon size={14} />
                            ) : option.id === "dark" ? (
                              <MoonIcon size={14} />
                            ) : (
                              <SunIcon size={14} />
                            )}
                            {option.label}
                          </span>
                          <span className="onb-theme__hint">{option.hint}</span>
                        </span>
                        {selected ? (
                          <span className="onb-theme__check" aria-hidden="true">
                            <CheckIcon size={12} />
                          </span>
                        ) : null}
                      </button>
                    </li>
                  );
                })}
              </ul>

              <p className="onboard__note">
                <SlidersIcon size={14} />
                More appearance options, including the accent and both themes’
                tokens, in <strong>Settings → Appearance</strong>
              </p>
            </>
          ) : null}

          {step === "notifications" ? (
            <>
              <h1 className="onboard__title">Set up notifications</h1>
              <p className="onboard__lede">
                FlagForge AI tells you when an agent finishes or needs a person.
              </p>

              {typeof Notification !== "undefined" &&
              Notification.permission === "denied" ? (
                <div className="onb-warn" role="alert">
                  <AlertIcon size={15} />
                  <span className="onb-warn__text">
                    <strong>
                      Your system is not delivering FlagForge AI notifications
                    </strong>
                    Turn on Allow notifications for FlagForge AI in System
                    Settings.
                  </span>
                </div>
              ) : null}

              <p className="onboard__section">Choose a sound</p>
              <p className="onboard__lede onboard__lede--tight">
                Pick the alert FlagForge AI plays after a desktop notification is
                delivered.
              </p>

              <label className="onb-sound">
                <span className="onb-sound__label">
                  <SoundIcon size={14} />
                  Notification sound
                </span>
                <span className="onb-sound__controls">
                  <select
                    className="onb-sound__select"
                    value={choices.sound ? "chime" : "silent"}
                    onChange={(event) => {
                      const on = event.target.value === "chime";
                      update({ sound: on });
                      writeNotificationSettings({
                        ...readNotificationSettings(),
                        sound: on,
                      });
                    }}
                  >
                    <option value="chime">System default</option>
                    <option value="silent">Silent</option>
                  </select>
                  <button
                    type="button"
                    className="onb-sound__test"
                    onClick={() => {
                      playChime({
                        ...readNotificationSettings(),
                        sound: true,
                      });
                      setTested(true);
                    }}
                  >
                    Send test notification
                  </button>
                </span>
              </label>
              {tested ? (
                <p className="onboard__tested" role="status">
                  Played. If you heard nothing, check your system volume.
                </p>
              ) : null}
            </>
          ) : null}
        </div>

        <footer className="onboard__foot">
          {/* Escapable from every step. A first run that traps people is a
              first run they quit the app out of. */}
          <button type="button" className="onboard__skip" onClick={finish}>
            Skip to project setup
          </button>
          <span className="onboard__foot-spacer" />
          {back !== null ? (
            <button
              type="button"
              className="onboard__back"
              onClick={() => setStep(back)}
            >
              ‹ Back
            </button>
          ) : null}
          <button type="button" className="onboard__next" onClick={advance}>
            {nextStep(step) === null ? "Add your first project" : "Continue"}
            <kbd>⌘↵</kbd>
          </button>
        </footer>
      </div>
    </div>
  );
}
