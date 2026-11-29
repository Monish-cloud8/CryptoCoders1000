import { strict as assert } from "node:assert";
import { readFileSync } from "node:fs";
import { test } from "node:test";

/**
 * The design system, enforced.
 *
 * §8 of the brief sets a contrast floor and §9 says to prove there are no
 * leftover raw values. A claim in a document rots; this fails the build.
 *
 * Everything here is read out of styles.css, so there is no second copy of the
 * palette to drift from the first.
 */

const CSS = readFileSync(new URL("../styles.css", import.meta.url), "utf8");

/** The literal value of a token, following one level of aliasing. */
function token(name: string, theme: "dark" | "light" = "dark"): string {
  // The light theme redeclares a subset; prefer its value when asked for it.
  const scope =
    theme === "light"
      ? (CSS.split('[data-theme="light"]')[1] ?? "").split("\n}")[0]
      : CSS;
  const direct = new RegExp(`^\\s*${name}:\\s*(#[0-9a-fA-F]{6})`, "m").exec(scope);
  if (direct !== null) return direct[1].toLowerCase();
  if (theme === "light") return token(name, "dark");
  const alias = new RegExp(`^\\s*${name}:\\s*var\\((--[\\w-]+)\\)`, "m").exec(CSS);
  assert.ok(alias !== null, `${name} is not defined as a hex or a var() alias`);
  return token(alias[1], theme);
}

const channel = (c: number) => {
  const s = c / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
};

function luminance(hex: string): number {
  const n = Number.parseInt(hex.slice(1), 16);
  return (
    0.2126 * channel((n >> 16) & 255) +
    0.7152 * channel((n >> 8) & 255) +
    0.0722 * channel(n & 255)
  );
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

/** Every surface a token might be drawn on. The floor applies to the worst. */
const SURFACES = ["--bg-app", "--bg-surface", "--bg-raised"] as const;

function worst(fg: string, theme: "dark" | "light"): number {
  return Math.min(
    ...SURFACES.map((bg) => contrast(token(fg, theme), token(bg, theme))),
  );
}

for (const theme of ["dark", "light"] as const) {
  test(`${theme}: text tokens clear AA on every surface`, () => {
    // 4.5:1. These are all used as body copy somewhere.
    for (const name of [
      "--text-primary",
      "--text-secondary",
      "--text-tertiary",
      "--accent-text",
      "--state-run",
      "--state-warn",
      "--state-error",
    ]) {
      const ratio = worst(name, theme);
      assert.ok(
        ratio >= 4.5,
        `${name} is ${ratio.toFixed(2)}:1 at worst, needs 4.5:1 as text`,
      );
    }
  });

  test(`${theme}: non-text marks and control borders clear 3:1`, () => {
    // 1.4.11 — a shape or a control edge that carries meaning.
    for (const name of ["--text-tertiary-mark", "--accent", "--line-control"]) {
      const ratio = worst(name, theme);
      assert.ok(
        ratio >= 3,
        `${name} is ${ratio.toFixed(2)}:1 at worst, needs 3:1 as a mark`,
      );
    }
  });

  test(`${theme}: a primary button's label is legible on its own fill`, () => {
    const ratio = contrast(token("--accent-ink", theme), token("--accent-solid", theme));
    assert.ok(
      ratio >= 4.5,
      `--accent-ink on --accent-solid is ${ratio.toFixed(2)}:1, needs 4.5:1`,
    );
  });
}

test("paper's accent is legible on every paper step", () => {
  // Asserted on --paper-accent itself rather than on the bench token it used
  // to alias. Paper borrowed --accent-press while the bench accent was purple;
  // the bench accent is grey now, and a grey borrowed onto cream is a smudge
  // rather than emphasis — it measured 4.24:1, under the floor. Paper states
  // its own value, so this tests the token that is actually drawn.
  //
  // Every paper step, because a label can sit on any of them.
  for (const ground of ["--paper-000", "--paper-100", "--paper-200"]) {
    const ratio = contrast(token("--paper-accent"), token(ground));
    assert.ok(
      ratio >= 4.5,
      `--paper-accent is ${ratio.toFixed(2)}:1 on ${ground}, needs 4.5:1`,
    );
  }
});

test("paper never borrows the bench's accent", () => {
  // The failure above was a *coupling* bug, not a colour bug: paper's emphasis
  // silently changed meaning when the bench's accent did. Aliasing it back
  // would reintroduce exactly that, so the coupling itself is what is banned.
  const paperBlock = CSS.split("--paper-000")[1] ?? "";
  const alias = /--paper-accent:\s*var\(/.exec(paperBlock);
  assert.equal(
    alias,
    null,
    "--paper-accent must be stated, not aliased to a bench token",
  );
});

test("paper's own ink and metadata clear AA", () => {
  const paper = token("--paper-000");
  for (const name of ["--paper-900", "--paper-500", "--verdict-pass", "--verdict-fail", "--verdict-work"]) {
    const ratio = contrast(token(name), paper);
    assert.ok(ratio >= 4.5, `${name} is ${ratio.toFixed(2)}:1 on paper, needs 4.5:1`);
  }
});

test("no raw values survive outside the token blocks", () => {
  // A literal has exactly one legitimate home now: a `--token:` declaration.
  //
  // This used to carry a list of five blessed hex values for the theme-preview
  // swatches, which cannot use a theme-reactive token — --bg-app is whichever
  // theme is live, so both previews would show the same thing. Those values are
  // tokens themselves now (--preview-dark-*, --preview-light-*), declared once
  // and deliberately not theme-reactive, so the exception is gone and this rule
  // is absolute. A blessed-values list is a rule that erodes; this one cannot.
  const body = CSS.replace(/\/\*[\s\S]*?\*\//g, "")
    .split("\n")
    .map((line, index) => ({ line, index }))
    .filter(({ line }) => !/^\s*--[\w-]+:/.test(line))
    .filter(({ line }) => !/mask-image/.test(line));

  const strayHex = body.filter(({ line }) => /#[0-9a-fA-F]{3,8}\b/.test(line));
  const px = body.filter(({ line }) => /font-size:\s*\d+px/.test(line));
  const pill = body.filter(({ line }) => /border-radius:\s*(999px|50%)/.test(line));

  assert.equal(strayHex.length, 0, `raw hex left: ${strayHex.map((h) => h.line.trim()).join(" | ")}`);
  assert.equal(px.length, 0, `raw px font-size left: ${px.map((p) => p.line.trim()).join(" | ")}`);
  assert.equal(pill.length, 0, `raw pill radius left: ${pill.map((p) => p.line.trim()).join(" | ")}`);
});

test("every full-height route clips, so the shell never scrolls past a footer", () => {
  // A route that is `height: 100%` with its own inner scroller has already put
  // its footer at the bottom of the viewport. Without `overflow: hidden` its
  // overflow spills into `.app__main`, which scrolls it — and the window
  // scrolls down past its own Continue button into dead space.
  // Comments out, then every rule split into "selectors { declarations }".
  const declared = new Set<string>();
  for (const rule of CSS.replace(/\/\*[\s\S]*?\*\//g, "").split("}")) {
    const [selectors, body] = rule.split("{");
    if (body === undefined || !/overflow:\s*hidden/.test(body)) continue;
    for (const one of selectors.split(",")) declared.add(one.trim());
  }

  for (const route of [
    ".wiz",
    ".wmain",
    ".swarm-setup",
    ".swarm-workspace",
    ".squad-shell",
    ".squad",
  ]) {
    assert.ok(
      declared.has(route),
      `${route} is a full-height route and must declare overflow: hidden`,
    );
  }
});

/** How far a colour is from grey: the spread across its three channels. */
function saturation(hex: string): number {
  const n = Number.parseInt(hex.slice(1), 16);
  const channels = [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  return Math.max(...channels) - Math.min(...channels);
}

for (const theme of ["dark", "light"] as const) {
  test(`${theme}: the default accent is grey`, () => {
    // The discipline of the redesign, enforced where it is cheapest to enforce.
    // Every surface in the app asks for var(--accent); the family resolving
    // monochrome is what makes restraint the default rather than a rule someone
    // has to remember. A saturated value here would turn the whole app purple
    // again in one line, which is exactly how the last theme happened.
    //
    // 16/255 of spread is the slight cool cast the greys carry, not a hue.
    for (const name of ["--accent", "--accent-hover", "--accent-press"]) {
      const value = token(name, theme);
      assert.ok(
        saturation(value) <= 16,
        `${name} is ${value}, which is not grey — the accent family must be monochrome outside the scoped surfaces`,
      );
    }
  });
}

test("violet stays reserved to named brand and data surfaces", () => {
  // Purple survives as a scoped override rather than as the theme. It is
  // allowed to reach exactly these roots: the status orb, the push-to-talk
  // control, first run, the account gate, the paywall, and token activity — the surfaces
  // where the violet check or CTA is what the choice you just made looks
  // like — and the two elements that hold the brand mark itself, whose hub
  // *is* this purple. Anything else asking for it is the bug this rule
  // exists to catch. The brand entries are exact elements, not blocks:
  // `.home__tile` does not admit the rest of `.home__*`.
  const ALLOWED = new Set([
    ".orb",
    ".mic",
    ".onboard",
    ".gate",
    ".paywall",
    // The account page: the tier word is the choice the session already made.
    ".profile",
    ".home__tile",
    ".wside__brand",
    ".wside__nav-items",
    ".skills",
    ".updates",
    // Token activity is the dashboard's one data colour and is intentionally
    // scoped so the rest of the shell remains monochrome.
    ".token-activity",
    // The titlebar's own mark: the one mark in the shell that reads in colour
    // rather than monochrome, so the logo is visible as the brand, not as ink.
    ".tbar__mark",
    // The account row's tier label. The reference shell sets the plan name in
    // the brand purple under the account name, and a tier is a claim about the
    // product, not a state — so it rides with the brand rather than with the
    // status colours.
    ".wside__user-tier",
    // The product switcher's thumb: the shell's one statement of which product
    // is current, stated in the brand purple rather than in inverted white.
    ".prodsw",
  ]);
  const ALLOWED_SELECTORS = new Set([
    ".term-bar .term-activity-toggle",
    ".squad-pane__activity-toggle",
    ".swarm-terminal-card__activity-toggle",
    ".term-bar .term-activity-toggle:hover",
    ".squad-pane__activity-toggle:hover",
    ".swarm-terminal-card__activity-toggle:hover",
    ".squad-pane__activity-toggle[aria-pressed=\"true\"]",
    ".swarm-terminal-card__activity-toggle[aria-pressed=\"true\"]",
  ]);

  const offenders: string[] = [];
  for (const rule of CSS.replace(/\/\*[\s\S]*?\*\//g, "").split("}")) {
    const [selectors, body] = rule.split("{");
    if (body === undefined || !/var\(--violet/.test(body)) continue;
    for (const one of selectors.split(",")) {
      const selector = one.trim();
      // The scope block sets the family; scoped descendants may use it too.
      const root = /^(\.[\w-]+)/.exec(selector)?.[1] ?? selector;
      const base = /^(\.\w+?)(?:__|--)/.exec(root)?.[1] ?? root;
      if (!ALLOWED_SELECTORS.has(selector) && !ALLOWED.has(root) && !ALLOWED.has(base)) offenders.push(selector);
    }
  }

  assert.deepEqual(
    offenders,
    [],
    `violet is used outside the scoped surfaces: ${offenders.join(" | ")}`,
  );
});

test("the focus ring is not the accent", () => {
  // §Phase 5: the ring is --text-secondary at 2px offset, not a purple halo.
  // Inside the scoped surfaces --focus-ring is re-pointed at violet, which is
  // correct and is why this asserts on the token rather than on the value.
  const root = CSS.split(":root")[1]?.split("\n}")[0] ?? "";
  const declared = /--focus-ring:\s*var\((--[\w-]+)\)/.exec(root);
  assert.equal(
    declared?.[1],
    "--text-secondary",
    "the default focus ring must be the text colour, not the accent",
  );
  assert.ok(
    !/0 0 0 4px var\(--accent\)/.test(CSS),
    "a focus ring still names --accent directly instead of --focus-ring",
  );
});

test("the banned typefaces are gone", () => {
  for (const face of ["Inter", "JetBrains Mono", "Space Grotesk", "SF Pro", "Roboto"]) {
    assert.ok(
      !CSS.includes(face),
      `${face} is on the brief's banned list and is still in styles.css`,
    );
  }
});
