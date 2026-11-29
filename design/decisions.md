# Decisions

What was chosen, what was rejected, and every deviation from the brief.
Companion to [`audit.md`](audit.md) (the before state) and
[`components.md`](components.md) (the state reference).

---

## 1. The starting position

The audit's headline finding shaped everything after it: this repo was already
a disciplined token system — 134 custom properties, 48 raw hexes in 12,482
lines, zero raw transition durations, 11 reduced-motion blocks — wearing the
wrong identity. So this was a **rebase, not a rebuild**. Token *names* were kept
wherever possible and their *values* replaced, which is why ~12,000 lines of
downstream CSS needed no edit to turn purple.

The corollary: the risk was never "we can't find the hexes." It was breaking an
accessibility argument someone had already reasoned through in prose comments.
Two of the brief's own tokens were a regression on what shipped; see §4.

## 2. Colour

`--accent: #7051FC` is the mark's hub purple, unadjusted, exactly as instructed.
Every derivative is computed from it with `color-mix()` rather than a
hand-copied `rgba()`, so there is one place to change.

**Purple means agency.** A running agent, the active selection, the primary
action, focus. It is not a heading colour and not decoration. The audit found
the previous system had `--state-warn` deliberately *equal* to the accent — the
argument being that "needs you" and "you are here" are one idea. Under the new
system that collapses: purple cannot mean both "an agent has agency here" and
"this needs a human." Warn is now `#F2C14E` and the two are separable.

### The accent family, and why it has five members

`#7051FC` is a 3.69:1 colour on `--surface`. That is excellent for a fill, a
dot, a focus ring or a rail node, and illegible as type or as a ground under a
label. The brief did not cover those cases. Rather than shift the brand purple
by eye — explicitly forbidden, and correctly — each job gets the member of the
family that passes:

| Token | Value | Job | Measured |
| --- | --- | --- | --- |
| `--accent` | `#7051FC` | fills, dots, rings, the rail | 3.69:1 — non-text, needs 3:1 |
| `--accent-text` | `#8F78FD` | accent *as type* | 4.98–5.74:1 |
| `--accent-solid` | `#6244F2` | ground under a button label | 4.97:1 with `--accent-ink` |
| `--accent-hover` | `#8368FD` | hover | — |
| `--accent-press` | `#5C3CE8` | press, and accent on paper | 5.26:1 on paper |

**Rejected:** using `--text` on `#7051FC` for the primary button and accepting
4.22:1. It is a 13px label — body text — and 4.22 fails. **Also rejected:** pure
`#FFF` ink, which passes at 4.92 but violates the no-pure-white rule.

`--accent-ink` was inverted from the old system: amber carried near-black ink,
purple carries light. That is one of the few places the hue change forced a
structural change rather than a value swap.

## 3. Agent roles — shape, not hue *(amended per review)*

The audit flagged the five role hues (coordinator cyan, builder blue, scout
green, reviewer amber) as a direct violation of one-accent — but a *reasoned*
one: `styles.css` argued that five agents in one feed need **identity**, not
state, and four handles differing by one character do not provide it. That
argument is correct.

My first proposal was to keep identity and move it to a monochrome luminance
ladder. **That was wrong and was corrected in review:** luminance is an ordered
channel and role is nominal data. A ladder would have implied a rank —
coordinator brighter than scout — that does not exist. Ordered encodings for
nominal data are a hierarchy the data does not have.

**What shipped:** role is encoded by **shape**, taken from the mark's own
geometry, identically on the rail, the graph and the chat feed.

| Role | Shape | Why |
| --- | --- | --- |
| Coordinator | Filled circle | The hub. The one solid shape, and the only role that carries the accent — "the thing that coordinates" is the same idea purple already means. |
| Builder | Square | |
| Scout | Ring | Outline only, heavier stroke |
| Reviewer | Diamond | Box rotated 45°; the icon inside counter-rotates so it is never read at an angle |
| Agent | Small circle | The unclassified satellite |

The existing per-role *icons* (crown, hammer, magnifier, eye) were kept and the
**container shape** now carries the role too. Two nominal channels reinforcing
each other, neither of them a hue — which is what frees every colour in the app
for state.

**A second reason to drop the hues, found in review:** `--role-scout` was
`#10b981` and `--role-reviewer` was `#f59e0b`. Those collided with `--positive`
and `--warning`. A scout could read as "succeeded" and a reviewer as "needs
you", purely from its handle colour. The old palette was not just a
one-accent violation — it was actively ambiguous against the state colours.

A **persistent shape legend** sits on the graph. A shape code has to be
learnable, and a key you have to hover for is a key nobody reads. It lists only
the roles actually on the board, so it stays four items rather than a manual.

**Implementation note:** every consumer already read the *local* aliases
`var(--role)`, `--role-soft`, `--role-line`, `--role-glow`, with
`[data-role="x"]` rules mapping them to a global hue. Pointing those aliases at
neutrals turned all 90 downstream usages monochrome without touching one of
them. 20 tokens deleted, ~4KB of CSS.

## 4. Where the brief failed its own §8, and what shipped instead

§8 requires body text ≥ 4.5:1 and instructs me to lighten a token that fails.
Measured against all three surfaces, three of the brief's tokens do:

```
token           #0F0E14  #16151C  #1E1D26
text-faint         3.59     3.39     3.12   FAILS — assigned to timestamps and placeholders, which are text
accent (as text)   3.91     3.69     3.39   FAILS as type; correct as a dot or ring
line-strong        1.70     1.60     1.47   FAILS §8's own "UI borders ≥ 3:1" for inputs
```

Shipped:

- **`--text-tertiary: #888698`** (5.41 / 5.10 / 4.69) replaces `#6B6979` as the
  third text step. The old value survives as **`--text-tertiary-mark`**, which
  is the right home for it: a dot, a bullet or a lamp is not text and its bar is
  3:1, which `#6B6979` passes at 3.12–3.59. One token became two because it was
  doing two jobs.
- **`--line-control: #6B6980`** (3.14–3.62:1) for input, checkbox and switch
  borders. `--line` stays the hairline divider at 1.25:1 — a divider that merely
  groups content is not a control and is not held to 1.4.11.
- **`--accent-text`**, as above.

The previous system had already solved the identical problem in the opposite
direction — a comment at the old line 37 documents lightening `#5c6068` to
`#8b9099` for exactly this reason. Adopting the brief's `--text-faint`
unexamined would have reintroduced a bug someone had already fixed.

`--text-muted #9C9AAB` — the one §8 explicitly asked me to verify — passes
comfortably at 6.06–6.97:1. No change needed.

## 5. Typography

Cabinet Grotesk (display) / Switzer (UI) / Commit Mono (mono), self-hosted, no
CDN. Cabinet and Switzer ship as **variable** fonts — one 41KB file each covers
every weight, versus nine and twenty static files. Commit Mono comes from
`@fontsource/commit-mono`, matching the pattern already in the repo, which
also means it arrives pre-subset and needed no conversion (its own release
ships only OTF/TTF).

Inter and JetBrains Mono, both explicitly banned, were the previous primaries —
and neither was actually installed, so the app was in fact rendering in SF Pro,
also banned.

**The display/body pairing.** Cabinet Grotesk is a display grotesque with real
character in its terminals and a tight, slightly condensed feel at size — it
does the thing a display face has to do, which is look deliberate at 32px and
44px. Switzer is its sibling in temperament but far more neutral: it is legible
at 11px in a 300px-wide pane, which is where 90% of this app's text lives.
Pairing a grotesque with a grotesque risks looking like one font used badly;
these two are related enough to feel like a family and distinct enough that the
headline is clearly not the body. Cabinet is used **nowhere under 24px** —
below that it stops being an asset.

**Deviations from §2:**

1. **A 12px step was added** (`--t-meta`). The brief's scale jumps 11 → 13. This
   app has 71 rules at 12px, and in a pane 300px wide the gap between an 11px
   eyebrow and a 13px label is real. Closing it would have cost density the tool
   cannot spare.
2. **Chrome sits at `label` (13px), not `body` (14px).** §4 says density is the
   point and specifies a 32px row height; 14px chrome does not fit in one.
   Running prose opts *up* to `body` locally. The brief's scale is implemented
   exactly as written — only the assignment of chrome to a step differs.

**A bug worth recording:** the first token draft set `font-size` on `:root`
using a `rem` value. `rem` resolves against the root, so this is
self-referential — it silently made 1rem = 13px and shrank every token in the
scale by 19% (12px rendered at 9.75px). The root now holds `font-size: 100%`
and the chrome size lives on `<body>`. Caught by measuring the computed scale in
the browser rather than by reading the CSS.

## 6. Paper — a material, not a theme *(amended per review)*

`EvidenceView` is a full-screen light surface with its own palette and IBM Plex
stack. The brief's §3 implied the light theme would replace it. **That was
wrong, and §3 is amended here:** paper is a *material*, and the light theme is a
*theme*. They are different axes, and folding one into the other would delete
the best idea in the existing design — the bench is dark and dense because
machines work there; the evidence is paper because a person reads there and
decides.

Paper is therefore defined as a **relative shift away from whatever bench it
sits on**, in four dimensions at once, so it holds in both themes:

| Dimension | The shift |
| --- | --- |
| **Warmer** | The bench is cool and slightly violet; paper is warm grey. In dark this also reads as much lighter — but against the *light* bench paper is only 1.045:1, so lightness carries nothing and **warmth is what still reads.** This is the whole reason the definition is relative. |
| **Higher contrast** | Body ink is 16.5:1 here against the bench's 15.6:1. You read here, so the floor is higher. |
| **Rules, not fills** | Structure is ruled lines. No tinted panels, no cards. |
| **Narrower measure** | The column caps at 68ch rather than the pane width. |

**IBM Plex is kept on paper as a deliberate exception to §2.** The typeface
change is the loudest of the four signals: a reader should know they have moved
before they have read a word. A material that differs only in background colour
is a panel; one that differs in *type* is a different kind of surface.

**Accent on paper:** verified as instructed, and the answer changed once paper
itself was retuned. Against the *old* cooler paper `#E7E9E6`, `--accent` was
4.03:1 — a clean fail. Against the new warmer `#F7F5F0` it scrapes **4.51:1**,
and then fails on the two steps below it: **4.20:1** on `--paper-100` and
**3.76:1** on `--paper-200`. Since a label can sit on any paper step, the
conclusion is unchanged but the reason is not: `--paper-accent` maps to
`--accent-press #5C3CE8`, which clears every step (5.90 / 5.49 / 4.92).

This was caught by the token test, not by re-reading the CSS — the 4.03 figure
had been carried forward from the pre-retune measurement and was wrong.

**Also caught while re-measuring:** the old `--paper-500 #6d726d` was **4.02:1**
on paper and carried branch names and timestamps. It failed, and it had not been
noticed because paper's contrast was never audited when the bench's was. Now
`#5c594f` at 6.43:1. Every verdict colour was re-measured too; all pass ≥ 4.93.

## 7. The orchestration rail

Built as specified: a 24px node-and-edge run pinned to the left edge of the
Command Center's content area. Each stack task is a 6px node in start order.
Queued is `--text-tertiary-mark`; running is `--accent` with an `--accent-glow`
ring — the only glow in the app; done is `--positive`; failed is `--critical`.
The edge segment above a node draws downward over 600ms when work reaches it.

Two judgement calls the brief did not cover:

- **`gated` counts as running.** A gate is work in progress, and a node that
  goes quiet while the gate runs reads as finished when it is not.
- **`discarded` is off the rail entirely.** It is not history you need every
  time you look left; it is a thing you decided against.

**Name collision resolved:** `--rail-w: 56px` already existed and means the
*collapsed sidebar*. The new tokens are `--orail-w` / `--orail-node`.

## 8. Motion

Every spinner in the app is gone, replaced by the mark's rhythm: satellites
brightening in sequence around the hub on a 1.4s loop. Three call sites — the
loading button, `.chat-spin`, and the Bridge orb, which now renders the actual
`<Mark thinking>` rather than a lightning bolt. A pulsing dot also cannot imply
progress it does not know about, which a rotating arc does.

Durations rebased to 120ms / 200ms with `cubic-bezier(0.2, 0, 0, 1)`; the rail
draw at 600ms and the cold-start mark assembly at 500ms are the only exceptions,
both as specified. All of it is inside `prefers-reduced-motion`.

**Added, not in the brief:** switching themes suppresses transitions for one
frame. Every surface has a 120ms background transition, which is right when one
thing changes and wrong when all of them do — the whole app crossfades through
mid-grey and looks broken for an eighth of a second. Caught by screenshotting
mid-switch.

## 9. Canvas surfaces cannot follow a theme

xterm and Monaco paint to a canvas and cannot read a CSS variable, so both took
their colours as strings. Two consequences:

1. **They were the only hardcoded hexes left in TypeScript.** Both now read the
   token layer. xterm's needed a second helper: several tokens are
   `color-mix()`, which is a colour to CSS and a syntax error to xterm's parser,
   so the value is resolved through a detached element and normalised to `rgb()`.
2. **Monaco's theme was defined once at module load**, which meant the editor
   stayed dark inside a light app. `applyTheme` now dispatches
   `proofstack:themechange`; both surfaces re-read their tokens on it. Without
   this the light theme was 95% done and visibly broken in the one panel people
   spend the most time reading.

## 10. Deviations from the brief, complete list

| # | Brief | Shipped | Why |
| --- | --- | --- | --- |
| 1 | One accent, no role differentiation | Role by shape, no hue | Five agents in one feed need identity. Shape is a nominal channel; hue is spent on state. |
| 2 | `--text-faint #6B6979` | `#888698`, old value kept as `-mark` | Fails §8's own 4.5:1 for text. Passes 3:1 for marks. |
| 3 | Two border tokens | Three (`--line-control` added) | §8 requires 3:1 for control borders; `--line-strong` is 1.60:1. |
| 4 | Accent as a single token | Five-member family | `#7051FC` is 3.69:1 — cannot be type or a ground under a label. Brand purple not adjusted. |
| 5 | Radii 4/8/12/16 | Adopted, **panes stay square** | The terminal grid *is* the structure. A rounded terminal pane reads as a toy. |
| 6 | Type scale 11/13/14/16/22/32/44 | 12px step added | 71 rules need it; density is the point. |
| 7 | Body = 14px chrome | Chrome = 13px (`label`) | §4's own 32px row height does not fit 14px. |
| 8 | Light theme replaces paper | Paper is a material, orthogonal to theme | Amended in §6. |
| 9 | IBM Plex removed | Kept, on paper only | The typeface change *is* the material signal. |
| 10 | `--surface #FFFFFF` in light | `#FDFDFE` | The brief also forbids pure white. Self-contradictory; the ban won. |
| 11 | Product is "Tari" | Stays **ProofStack** | Your call in review. |
| 12 | `og:image`, Android maskable | Skipped | Desktop Tauri app with no web build. Favicon, apple-touch, `.icns` and `.ico` shipped. |
| 13 | Auth / onboarding / billing / docs screens | Not built | Those routes do not exist in this app. |

## 11. What is deliberately still open

- **Responsive to 360px** is not done. The audit measured the existing floor at
  620px; the terminal grid has no stacked-row story and inventing one is a
  layout change, not a presentation change. This is the largest single item left
  and it is called out rather than quietly skipped.
- **`components.md` documents states**, but ~26 of the ~28 primitives in §6 do
  not exist as components — they are re-declared per feature across 40 BEM
  namespaces. Extracting them is a real refactor and was out of scope for a
  presentation-layer pass.
- The only hardcoded colours left in the stylesheet are the two theme-preview
  swatches, which cannot use theme-reactive tokens by definition (both would
  show the same thing), and one `#000` in a `mask-image`, where black means
  "opaque" and the channel that matters is alpha. Both are commented in place.
