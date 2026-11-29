/**
 * Which of the two themes the app is wearing, and which one the user asked for.
 *
 * Those are two different questions now. Dark and light are the themes; the
 * *preference* can also be "system", which means "whichever the OS is wearing
 * right now" and can therefore change without anybody touching the app.
 *
 * Dark is still the default and the one the product is designed in — this is a
 * tool people sit inside for eight hours next to a terminal. Light exists
 * because some people work in daylight, and because a token that only has a
 * value in one theme is not a token.
 *
 * The resolved choice is written to <html data-theme> rather than to a React
 * context so that the stylesheet is the only thing that has to know: every
 * surface, border and state colour is already a variable, so nothing
 * re-renders.
 */

/** What is actually painted. Only ever one of two things. */
export type Theme = "dark" | "light";

/** What the user picked. "system" resolves to one of the two above. */
export type ThemePreference = Theme | "system";

const KEY = "proofstack.theme";

/** The OS-level query, or null where matchMedia does not exist. */
function systemQuery(): MediaQueryList | null {
  if (typeof window === "undefined" || !window.matchMedia) return null;
  return window.matchMedia("(prefers-color-scheme: light)");
}

/**
 * The theme the OS is wearing.
 *
 * Dark when the OS cannot be asked, matching the app's own default rather than
 * the web's — a tool that opens white on a machine that has told us nothing is
 * a tool that flashes.
 */
export function systemTheme(): Theme {
  return systemQuery()?.matches === true ? "light" : "dark";
}

/** What the user picked, which may be "system". */
export function readPreference(): ThemePreference {
  try {
    const stored = localStorage.getItem(KEY);
    if (stored === "light" || stored === "dark" || stored === "system") {
      return stored;
    }
  } catch {
    // Private mode, or storage disabled. The default is still a valid answer.
  }
  return "dark";
}

/** Resolves a preference to the theme that will actually be painted. */
export function resolveTheme(preference: ThemePreference): Theme {
  return preference === "system" ? systemTheme() : preference;
}

/**
 * The theme on screen right now.
 *
 * Kept as the module's original name and shape — it still returns exactly one
 * of "dark" or "light" — so the two callers that only ever wanted to know what
 * to paint (Monaco, xterm) did not have to learn about preferences.
 */
export function readTheme(): Theme {
  return resolveTheme(readPreference());
}

/** Paints a theme without touching the stored preference. */
function paint(theme: Theme): void {
  const root = document.documentElement;

  // Every surface, border and text colour has a 120ms transition on it, which
  // is right when one thing changes and wrong when all of them do at once: the
  // whole app crossfades through mid-grey and looks broken for an eighth of a
  // second. Suppress transitions for the frame the swap lands on.
  root.dataset.themeSwitching = "";
  root.dataset.theme = theme;
  requestAnimationFrame(() => {
    requestAnimationFrame(() => delete root.dataset.themeSwitching);
  });

  // Two surfaces paint to a canvas and cannot read a CSS variable, so they
  // cannot follow a theme by cascade: Monaco and xterm. They listen for this
  // and re-read the tokens themselves. Fired after the swap, so the values
  // they read are the new ones.
  window.dispatchEvent(new CustomEvent("proofstack:themechange"));
}

/**
 * Applies a preference: paints the theme it resolves to, and remembers it.
 *
 * Accepts "system" as well as the two themes, so the picker can hand this
 * whatever the user clicked without resolving it first.
 */
export function applyTheme(preference: ThemePreference): void {
  paint(resolveTheme(preference));

  try {
    localStorage.setItem(KEY, preference);
  } catch {
    // Not being able to remember the choice does not stop us making it.
  }
}

/**
 * Keeps the app in step with the OS while the preference is "system".
 *
 * Without this, picking System painted the right theme once and then never
 * moved again — the OS switching at sunset left the app wearing the morning's
 * theme until the next launch. Returns an unsubscribe.
 */
export function watchSystemTheme(): () => void {
  const query = systemQuery();
  if (query === null) return () => {};
  const onChange = () => {
    // Re-read rather than close over it: the preference can change under us,
    // and only "system" should follow the OS.
    if (readPreference() === "system") paint(systemTheme());
  };
  query.addEventListener("change", onChange);
  return () => query.removeEventListener("change", onChange);
}
