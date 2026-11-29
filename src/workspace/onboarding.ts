/**
 * First run: the three questions worth asking before anyone sees the app.
 *
 * Each one is a decision the app would otherwise guess at, and each is
 * reversible from Settings afterwards — which is what earns them a place in
 * front of the product. Nothing here creates a workspace, starts a CLI, or
 * touches a folder; onboarding sets preferences and then gets out of the way.
 *
 * The whole thing is skippable from every step. A first run that cannot be
 * escaped is a first run people close the app on.
 */

import type { ThemePreference } from "./theme";

export type OnboardingStep = "agent" | "theme" | "notifications";

/** Order, and therefore the "n of 3" the header shows. */
export const ONBOARDING_STEPS: ReadonlyArray<OnboardingStep> = [
  "agent",
  "theme",
  "notifications",
];

export interface OnboardingChoices {
  /** Runtime id of the agent to reach for by default. Null until picked. */
  defaultAgentId: string | null;
  theme: ThemePreference;
  /** Whether a pane going quiet plays a sound. */
  sound: boolean;
}

/*
 * The permission question asked on the first step is deliberately *not* here.
 * It decides what a launch really passes, so it is stored in the workspace and
 * read in Rust — see `api.setAutoPermissions`. Keeping it in this file would
 * mean the renderer holding an answer the launch path also holds, and the two
 * disagreeing the first time one of them failed to save.
 */

const DONE_KEY = "proofstack.onboarded";
const CHOICES_KEY = "proofstack.onboarding";
export const ONBOARDING_CHOICES_CHANGED = "proofstack:onboarding-choices-changed";

export function defaultChoices(): OnboardingChoices {
  return {
    defaultAgentId: null,
    theme: "dark",
    sound: true,
  };
}

/** Which step follows this one, or null when this was the last. */
export function nextStep(step: OnboardingStep): OnboardingStep | null {
  const index = ONBOARDING_STEPS.indexOf(step);
  return ONBOARDING_STEPS[index + 1] ?? null;
}

/** Which step precedes this one, or null when this was the first. */
export function previousStep(step: OnboardingStep): OnboardingStep | null {
  const index = ONBOARDING_STEPS.indexOf(step);
  return index <= 0 ? null : (ONBOARDING_STEPS[index - 1] ?? null);
}

/** 1-based, for the "2 of 3" the header shows. */
export function stepNumber(step: OnboardingStep): number {
  return ONBOARDING_STEPS.indexOf(step) + 1;
}

export function parseChoices(raw: string | null | undefined): OnboardingChoices {
  const fallback = defaultChoices();
  if (typeof raw !== "string" || raw.trim() === "") return fallback;
  try {
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null) return fallback;
    const record = parsed as Record<string, unknown>;
    return {
      defaultAgentId:
        typeof record.defaultAgentId === "string" && record.defaultAgentId !== ""
          ? record.defaultAgentId
          : fallback.defaultAgentId,
      theme:
        record.theme === "light" ||
        record.theme === "dark" ||
        record.theme === "system"
          ? record.theme
          : fallback.theme,
      sound: typeof record.sound === "boolean" ? record.sound : fallback.sound,
    };
  } catch {
    return fallback;
  }
}

export function readChoices(): OnboardingChoices {
  try {
    return parseChoices(window.localStorage.getItem(CHOICES_KEY));
  } catch {
    return defaultChoices();
  }
}

export function writeChoices(choices: OnboardingChoices): void {
  try {
    window.localStorage.setItem(CHOICES_KEY, JSON.stringify(choices));
  } catch {
    // A preference that cannot be saved is not worth failing a first run over.
  }
  try {
    window.dispatchEvent(new Event(ONBOARDING_CHOICES_CHANGED));
  } catch {
    // Non-browser callers may still use the storage helpers in isolation.
  }
}

/**
 * Whether onboarding has already been seen.
 *
 * Errs towards *not* showing it: if storage cannot be read at all, we would
 * rather a returning user skip a wizard they have already done than have it
 * reappear on every launch.
 */
export function hasOnboarded(): boolean {
  try {
    return window.localStorage.getItem(DONE_KEY) === "true";
  } catch {
    return true;
  }
}

export function markOnboarded(): void {
  try {
    window.localStorage.setItem(DONE_KEY, "true");
  } catch {
    // Same bargain as above, in the other direction: a first run that cannot
    // record itself is still a first run the user got through.
  }
}

/** For a "show me that again" action in Settings. */
export function resetOnboarding(): void {
  try {
    window.localStorage.removeItem(DONE_KEY);
  } catch {
    // Nothing to undo if it was never written.
  }
}
