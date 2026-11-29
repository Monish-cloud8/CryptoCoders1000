# Component states

Every interactive element defines six states. This is the reference for what
each one looks like and which token carries it.

Companion to [`audit.md`](audit.md) and [`decisions.md`](decisions.md).

> **Scope note.** The brief's §6 lists ~28 primitives. This app has 5 as
> components (`Button`, `Badge`, `InfoCard`, `RuntimeCard`, `Icons`) and
> re-declares the rest per feature across 40 BEM namespaces. What follows
> documents the states as they now behave; extracting them into shared
> primitives is a refactor, not a re-skin, and is listed as open work in
> `decisions.md` §11.

---

## The focus contract

One rule, everywhere, never removed and never a browser default:

```css
box-shadow: 0 0 0 2px var(--bg), 0 0 0 4px var(--accent);
```

Two rings. The inner one is the canvas colour so the halo separates from
whatever surface the control sits on; the outer one is the accent. Inside a
panel (`.wside`, `.pane`, `.sgraph`) the inner ring switches to `--surface`, or
the halo reads as a hole punched through the panel.

Purple is the focus colour for the same reason it is the running-agent colour:
**purple means agency, and focus is where your agency is.**

## Buttons

`min-height: 34px` · `--radius` (8px) · `--t-label` · weight 500. A variant
changes what a button *means*, never how big it is, so a row of mixed variants
still lines up.

| Variant | Rest | Hover | Active | Focus | Selected | Disabled |
| --- | --- | --- | --- | --- | --- | --- |
| **Primary** | `--accent-solid` fill, `--accent-ink` | `--accent-hover` | `--accent-press` | focus contract | — | `opacity: .45`, `not-allowed` |
| **Secondary** | `--surface-2`, `--line-control` border | `--surface-active` | `translateY(1px)` | focus contract | `--accent-quiet` + `--accent-line` | as above |
| **Ghost** | transparent, `--border`, `--text-muted` | `--surface-hover`, `--text` | `translateY(1px)` | focus contract | as above | as above |
| **Destructive** | **text only** — `--bad`, no fill, no border | `--error-soft` tint | `translateY(1px)` | focus contract | — | as above |

**One primary per view.** It is the only filled purple thing on screen, which
is what makes it findable without being loud.

**Why primary is `--accent-solid` and not `--accent`:** a label sits on top of
it. `#7051FC` carries `--text` at 4.22:1, which fails; `#6244F2` carries it at
4.97:1. The brand purple is not adjusted — it is still `--accent` on every dot,
ring and rail node, where nothing sits on top of it.

**Destructive is text, not a red box.** A tinted panel makes deleting look like
a state the app is already in. The word plus the colour is the warning; the
confirm step is what actually protects you.

**Loading** (`data-loading="true"`): a 6px dot pulsing on the mark's 1.4s
rhythm. The label stays put so the button cannot change width mid-click.

## Status and state

Semantic colour appears only as **a small dot, a thin left rule, or text** —
never as a filled banner background.

| State | Token | Where it may appear |
| --- | --- | --- |
| Running | `--accent` | rail node (+ `--accent-glow` ring), pane dot |
| Succeeded | `--positive` `#4ADE9B` | dot, text, rail node |
| Needs a human | `--warning` `#F2C14E` | dot, text |
| Failed | `--critical` `#F2555A` | dot, text, 2px left rule, rail node |
| Idle | `--text-tertiary-mark` | dot |

All four clear AA as type on all three surfaces, so a dot and its label are the
same colour and can never drift apart. That deleted three tokens
(`--ok-text`, `--warn-text`, `--bad-text` are now aliases).

**Alerts** are a 2px `--bad` left rule, `--text` body, `--bad` icon, no fill. A
filled banner makes every error look like the same emergency, which is how
people learn to stop reading them.

## The orchestration rail

The signature element. 24px wide, `--line` spine, one 6px node per stack task
in start order.

| Node state | Fill | Ring | From task status |
| --- | --- | --- | --- |
| Queued | `--text-tertiary-mark` | — | `preparing`, `idle` |
| Running | `--accent` | `0 0 0 4px --accent-glow` | `running`, `gated` |
| Finished | `--positive` | — | `passed`, `merged` |
| Failed | `--critical` | — | `failed` |
| — | — | — | `discarded` → **not shown** |

- **Hover:** `scale: 1.3` on the dot. The hit area is padded to 24px; what you
  see stays 6px.
- **Current:** a 3px `currentColor` ring over a 2px `--bg` ring, so the ring
  matches whatever the node is rather than introducing a fifth colour.
- **Hand-off:** the edge segment above a node draws downward over
  `--dur-rail` (600ms) when work reaches it.
- **Reduced motion:** nodes appear in final state, edges drawn, no animation.

## Agent role glyphs

Role is nominal, so it gets a nominal channel. Never a hue — every colour in
this app is spoken for by state — and never luminance, which would imply a rank
that does not exist.

| Role | Shape | Container |
| --- | --- | --- |
| Coordinator | Filled circle (the hub) | `--accent-line` border, `--accent-quiet` fill, `--accent-text` icon |
| Builder | Square | `--radius-xs` |
| Scout | Ring | `border-width: 2px`, no fill |
| Reviewer | Diamond | rotated 45°, icon counter-rotated |
| Agent | Small circle | default |
| Operator (you) | Circle | `--line-control` border, `--text` |

Identical on the rail, the graph and the chat feed, so the vocabulary is
learned once. A **persistent legend** sits on the graph listing only the roles
on that board.

## Inputs

`--radius-xs` (4px) · `--line-control` border (3.14–3.62:1, meets 1.4.11) ·
`--t-label`.

| State | Treatment |
| --- | --- |
| Rest | `--line-control` border, `--surface` |
| Hover | `--border-strong` |
| Focus | `--accent` border + `0 0 0 3px --accent-glow` |
| Invalid | `--critical` border, message below in `--critical` |
| Disabled | `opacity: .45`, `not-allowed`, placeholder `--text-tertiary` |

Placeholders are `--text-tertiary` (5.10:1), not `--text-tertiary-mark` — a
placeholder is text.

## Surfaces and elevation

Elevation is a surface step plus a 1px border. **No drop shadows** except one:

```css
--shadow-2: 0 0 0 1px var(--line), 0 16px 40px -12px <70% black>;
```

Modals and popovers only. Nothing else in the app has a shadow; `--shadow-1` is
literally `none`.

| Level | Token | Used for |
| --- | --- | --- |
| Canvas | `--bg-app` | the app, terminal backgrounds |
| Panel | `--bg-surface` | sidebar, cards, panes |
| Raised | `--bg-raised` | menus, modals, popovers, hover rows |
| Active | `--surface-active` | pressed / held rows |

## Tables and rows

Sticky head in `--t-micro` uppercase, tracked. Row hover `--surface-hover`.
Selected row `--accent-quiet` with a 2px `--accent` left rule. 32px row height.
Every numeric column is `font-variant-numeric: tabular-nums` so live values
cannot change the width of their own row.

## The paper material

A different material, not a theme. See `decisions.md` §6.

| | Bench | Paper |
| --- | --- | --- |
| Ground | `--bg-surface`, cool | `--paper-000 #F7F5F0`, warm |
| Body | `--text` 15.6:1 | `--paper-900` 16.5:1 |
| Type | Switzer / Commit Mono | **IBM Plex** — the loudest material signal |
| Structure | borders and fills | ruled lines only |
| Measure | pane width | 68ch |
| Accent | `--accent` | `--paper-accent` = `--accent-press` (5.90:1; `--accent` fails at 4.03) |

Verdicts on paper: pass `#2F6B4F` (5.78:1), fail `#A02F24` (6.59:1), in-progress
`#8A6410` (4.93:1).

## Motion

| Token | Value | For |
| --- | --- | --- |
| `--dur-1` | 120ms | hover, press |
| `--dur-2` | 200ms | panels, popovers |
| `--dur-rail` | 600ms | one rail edge drawing |
| `--dur-mark` | 500ms | the mark assembling, cold start only |
| `--dur-pulse` | 1.4s | the thinking loop |
| `--ease` | `cubic-bezier(0.2, 0, 0, 1)` | all of it |

**There are no spinners.** The mark's satellites brightening in sequence around
the hub is the only loading indicator, at all three call sites.

Everything is wrapped in `prefers-reduced-motion: reduce`, under which nodes
appear in final state and nothing draws or pulses. Nothing in this app is the
only carrier of its own meaning: a running node has a label, a failed one has a
word.
