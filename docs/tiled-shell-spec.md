# Tiled shell — component spec

Structural patterns extracted from a BridgeMind screenshot and translated onto
ProofStack's existing shell. Pattern only: no colour value, icon shape, spacing
number or radius from the reference survives into this document.

Every token named here was read out of `src/styles.css` `:root` on 2026-08-20.
Nothing in this spec introduces a token; if a rule below needs a value that has
no token, that is a gap to raise, not a literal to inline — `tokens.test.ts`
fails the build on a stray hex, a raw `px` font-size, or a raw pill radius.

---

## 0. What already exists

Three of the four requested patterns are already built. This spec is mostly a
description of the current contract plus a short list of real additions, which
is the useful form: a spec that redescribes shipped components as if they were
new invites a second implementation beside the first.

| Screenshot pattern | ProofStack component | State |
| --- | --- | --- |
| Collapsible sidebar, nested tree | `WorkspaceSidebar.tsx`, `.wside__tree-row` / `.wside__children` | **Exists.** Two levels, persisted expand set, 56px rail |
| Tiled multi-pane area | `TerminalGrid.tsx` + `.tgrid`; `WorkspaceGrid.tsx` + `.wgrid` | **Exists, two of them.** See §2 |
| Per-pane header bar | `.term-bar` (SessionTerminal); `.pane__head` (WorkspacePane) | **Exists, two of them.** See §3 |
| Pane footer status/mode | `.term-foot` (`SessionTerminal.tsx:348`) | **Exists.** Lamp + status + elapsed, `<kbd>` hints right |
| Top-level mode switcher | `Titlebar.tsx` terminal/chat pair | **Partial.** Two states, not three. See §5 |
| Per-pane close control | — | **Absent, and blocked.** See §2.4 |

The type stack, confirmed rather than assumed: `--display` Cabinet Grotesk
(falling back to Switzer), `--sans` Switzer, `--mono` Commit Mono. Chrome sits
at `--t-label` (13px) per `body`, not at `--t-body`.

---

## 1. Sidebar tree

### 1.1 Data structure

The tree is two levels and both are real records. This matters more than it
sounds: the reference's tree mixes workspace, project and session into one
spine, and inventing a middle level here would mean inventing a record to hold
it.

```
WorkspaceConfiguration          // level 1 — the node
  .id: string                   // expand key, selection key
  .name: string
  .productMode: "proofspace" | "proofswarm"
  .terminals: TerminalConfiguration[]   // level 2 — the leaves
       .id                      // the session key: sessions[terminal.id]
       .displayName
       .runtimeId: string | null
       .workingDir: string | null        // null means the project root
```

A leaf is the smallest thing in the app that owns a session, which is why it is
the leaf. There is no third level to add: a pane's *output* is not a record.

Two side inputs the rows read but do not own:

- `activity: Record<string, WorkspaceActivity>` — per workspace, counted from
  real sessions, including workspaces not on screen.
- `sessions: Record<string, RuntimeSessionRecord>` — per pane, so a leaf reports
  its own liveness instead of inheriting its parent's.

### 1.2 Collapse and expand

Two independent axes. Conflating them is the most likely error here.

**Rail collapse** (whole sidebar). `data-collapsed` on `.wside`; width goes
`--sidebar-w` (260px) → `--sidebar-rail-w` (56px), transitioned on
`grid-template-columns` at `--motion-normal` `--ease-standard`. In the rail the
chevron column, the search field, the nav list and every child row are removed
outright — not hidden with opacity. A 56px rail has no room for a tree, and a
tree you cannot read is not a tree.

**Node expand** (per workspace). Owned by `WorkspaceSidebar`, stored as a
`Set<string>` of ids in `localStorage` under
`proofstack.sidebar.tree-expanded`. Four behaviours, all currently shipped and
all worth keeping:

1. A node with zero panes renders `.wside__chevron-placeholder` instead of a
   button — the column stays, so names still align, but there is no control for
   something with nothing under it.
2. The chevron is a **separate control** from the row. Expanding must never
   navigate; that is the single most important interaction rule in this
   component.
3. The workspace named by the route is expanded for you, once, on route change.
   Collapsing it again sticks until the next route change.
4. A search match auto-expands for the duration of the query and is left alone
   afterwards. A result whose matching child is hidden is a result you cannot
   act on.

### 1.3 Active state

Selection reads off the record (`configuration.id === currentId`), never off
which list rendered the row.

| Element | Rest | Hover | Selected |
| --- | --- | --- | --- |
| `.wside__workspace-btn` | `--text-secondary` | `+ --bg-raised` | `--bg-raised`, `--text-primary`, `aria-current="page"` |
| `.wside__child-btn` | `--text-secondary` | `--text-primary` on `--bg-raised` | `--bg-raised`, `--text-primary` |
| Chevron | `--text-dim` | `--text-primary` on `--surface-hover` | unchanged |

Rows: `--radius-sm`, `min-height: 26px` for a child, child text at `--t-12`,
metadata at `--t-11` in `--text-tertiary`. A child's own folder sits at the row's
far edge in `--mono` — it is a path, so it is set like one.

Three signals, three channels, no overlap:

- **Liveness** is `.wside__pulse` with `data-state="running"` → `--state-run`.
  Never a coloured row, never a coloured name.
- **Count** is `.wside__count` — a `--radius-full` chip, `--bg-raised`,
  `--text-tertiary`, `--t-11`. It is the glanceable reading of the number the
  summary line spells out, not a second fact.
- **Role** gets no hue at all. `--role` resolves `--text-secondary` by design;
  role is nominal data and a luminance ramp would imply an order that is not
  there. Use the glyph (`AgentIcon`, `FolderIcon`, `SwarmIcon` at 11px).

Nothing in the tree uses `--accent`, and it should stay that way. The accent is
grey (§4), so an accent-tinted selected row would read as a slightly different
grey — worse than the surface step it replaced.

### 1.4 Additions this spec proposes

Only one, and it is a subtraction. `WorkspaceSidebar.tsx:498–513` renders four
nav items — Dashboard, Routines, Plugins, Skills — with **no `onClick`**, plus a
hardcoded badge reading `14`, and `:634` adds a user block whose comment reads
"like Bridgemindapps ULTRA". Those are the reference's pixels, already carried
over in an earlier pass, and they contradict ProofStack's own stated rule:
*"a button with nothing behind it is worse than no button"*
(`Titlebar.tsx:32–34`), which is why `AddPaneMenu` and the view cluster hide
themselves when they have nothing to act on. The fabricated `14` is the worse
half — it is a number the app does not know.

Either wire them or delete them. This spec does not build on them.

---

## 2. Pane container

### 2.1 The two grids, and which one this is

`.tgrid` (TerminalGrid) is the tiled grid the screenshot's pattern maps to:
N panes from a saved workspace, shape owned by the record, sizes owned by the
operator. `.wgrid` (WorkspaceGrid) is the Command Centre's fixed 3×2 of *named*
panes (`task planner proof / builder tester reviewer`) — a dashboard, not a
tiling surface. **Do not merge them.** They differ on the axis that matters:
`.wgrid`'s cells are a fixed vocabulary, `.tgrid`'s are a list.

Everything below is `.tgrid` unless stated.

### 2.2 Layout grid

CSS Grid, `gap: 6px`, `padding: 4px`, `minmax(0, Nfr)` tracks. The `minmax(0,…)`
is load-bearing — a bare `fr` lets terminal content decide track width, which is
the bug it was introduced to fix. Panes are auto-placed; nothing is positioned
absolutely.

Each pane is a rounded card (`--radius-pane`, 8px) on `--bg-surface` with a
`--border-subtle` hairline, floating on `--bg-app` showing through the gap. Panes
carry `container-type: inline-size` so a pane's own chrome responds to the
pane's width, not the window's — a dense grid is narrow at any window size.

### 2.3 Max pane count

Not a UI choice. `MAX_TERMINALS = 16` in `src/workspace/setup.ts:25`, mirroring
`workspaces::MAX_TERMINALS` in Rust, which refuses anything past it.

`LAYOUT_CHOICES` ships 1 (1×1), 2 (1×2), 4 (2×2), 6 (2×3), 8 (2×4), 16 (4×4).
Ten and twelve are deliberately absent — they fit neither the pane minimum on a
1440-wide window nor an existing PTY arrangement. The refusal at
`setup.ts:1071` is already written in the app's voice and should be reused
rather than reworded.

### 2.4 Resize and close

**Resize.** Seams are an absolutely-positioned overlay (`.tgrid__seams`,
`z-index: 3`, `pointer-events: none` with `auto` on each handle), not gutter
tracks. Two reasons, both real: a gutter track widens the one-pixel seam into a
drawn rule, and an explicitly-placed handle steals a cell from an auto-placed
pane. Handles are 9px with a −4px margin so the hit target straddles the
hairline. `PaneResizeHandle` is shared with `.wgrid` — one pointer-drag
implementation, `role="separator"`, `tabIndex={0}`, arrow keys at 2% per press.
Fractions persist per workspace id under `proofstack.workspace.pane-tracks`, so
a 2-pane grid and a 16-pane grid do not fight over one set of numbers.

**Maximize.** `data-maximized` on `.tgrid` collapses the template to `1fr/1fr`
and renders only the maximized pane. Seams are removed while maximized. ⇧⌘↩.
Sessions are *not* torn down — the emulator stays mounted for the whole session,
so maximizing one pane must never empty another.

**Close: blocked, and this is a real gap.** `add_workspace_terminal` is
registered in `src-tauri/src/lib.rs:15117`; there is no remove counterpart
anywhere in the command list. So the screenshot's per-pane `×` has no backend.
A close control cannot be specified as a UI change:

- Removing a pane from a saved workspace is a Rust mutation that has to decide
  what happens to a live session, a `StackTask` on a worktree, and the stored
  track fractions whose length is validated against the pane count
  (`normalizeTracks` falls back to an even split when the count changes — so
  closing a pane silently discards every other pane's width).
- Until that exists, the pane's collapse/maximize controls are the honest set.

Do not ship a `×` that only hides a pane. A close button that leaves the session
running and the record intact is the worst of both — the pane is gone from view
and still consuming one of 16 concurrency slots.

---

## 3. Pane header

### 3.1 Which header

`.term-bar` is the session pane's header and the one the screenshot maps to.
`.pane__head` is `WorkspacePane`'s and belongs to the Command Centre's named
panes. Both are 30px. Keep both; they head different things.

### 3.2 What goes where

`.term-bar`: flex row, `min-height: 30px`, `padding: 0 var(--s-1) 0 var(--s-3)`,
`gap: var(--s-2)`, `--bg-surface`, `--t-meta` (12px), bottom hairline `--line`,
`border-radius: var(--radius-pane) var(--radius-pane) 0 0`. It wraps rather than
clips (`flex-wrap: wrap`) — a clipped toolbar hides Stop.

Left to right:

1. **Lamp + name** — `.term-brand`, `data-phase`. The lamp goes `--state-run`
   when running or starting, `--state-error` on failure, else
   `--text-tertiary-mark`. This never fades and never truncates.
2. **Context chip** — `.term-dir__chip`: `FolderIcon` at 11px plus
   `directoryName(...)`, `data-custom` when the pane has its own folder. This is
   the breadcrumb slot. It is a **button**: clicking it changes the folder the
   pane's *next* session starts in, and the tooltip says exactly that.
3. **Task chip** — `.term-task`, `data-verdict` in pass/fail/work. Only with a
   task.
4. `.term-bar__spacer` — `flex: 1`.
5. **Details** — a `<details>` disclosure holding runtime, version, executable
   path, working directory, terminal dimensions, branch, port, prompt. Anything
   that is reference rather than action lives here; it does not get a second row
   of chrome.
6. **Icon actions** — `.pane-btn--icon`, glyphs at 13px: view flip (⇧⌘T),
   maximize (⇧⌘↩).
7. **Text actions** — `PaneButton`: Review, Send prompt (`emphasis`), then Stop
   session or Start new session.

### 3.3 Typography and icon rules, as they actually are

- Header text `--t-meta` (12px); title in `.pane__head` is `--t-11`, weight 500.
- Header glyphs 13px; titlebar glyphs 16px; tree glyphs 11px.
- `--mono` for paths, ids, model names, ports, branches, and anything tabular.
  `font-variant-numeric: tabular-nums` is already global for `[class*="mono"]`
  and `[data-numeric]`, so a live value cannot change its own row's width.
- Actions fade: `.pane-btn` and `.term-details` sit at `opacity: 0` and rise to
  `1` on `.tpane:hover`, `:focus-within`, or `.term-bar:focus-within`. The name
  and the lamp never fade. **This is an opacity transition, not `display`** —
  the controls stay in the tab order at rest, which is what makes the pattern
  accessible rather than merely tidy.

### 3.4 Status: header vs footer

Both, and they say different things.

- **Header** carries identity and actions. `--t-meta`.
- **Footer** (`.term-foot`, 22px, `--bg-surface`, `--text-tertiary`, `--t-11`)
  carries state: lamp + `SESSION_STATUS_LABELS[status]` + elapsed on the left,
  `<kbd>` hints on the right. This is the screenshot's footer mode indicator,
  already built.

Status is never carried by colour alone anywhere in either bar — the label is
always spelled out. `WorkspacePane`'s `statusLabel` prop is typed as required
for this reason.

---

## 4. Violet, and the Proof Agent

This is where the brief and the codebase disagree, so here is the actual state
before the recommendation.

### 4.1 The accent is grey

The brief describes purple as "the accent, reserved to Proof Agent surfaces."
The codebase is one step stricter: **the whole accent family resolves
monochrome at `:root`** — `--accent: #8a8a95`, hover `#a0a0ab`, press `#74747f`
— and violet survives only as raw `--violet-*` tokens that five roots re-point
the family onto. `tokens.test.ts:198` fails the build if `--accent` becomes
saturated in either theme.

The distinction is load-bearing. Violet is not "an accent with a narrow scope";
there is no purple accent to reserve. Grey is what ~216 call sites resolve to,
which is why restraint holds for code written later instead of decaying.

### 4.2 The Proof Agent does not exist

`2a1587e refactor: remove the Proof Agent`. `.pagent` has zero occurrences in
`src/`. The violet allowlist in `tokens.test.ts:223` is:

```
.orb   .mic   .onboard   .home__tile   .wside__brand
```

— the status orb, push-to-talk, first run, and the two elements that hold the
five-node mark itself (violet hub, four `currentColor` satellites). No pane
class is on that list, and the test fails the build on any addition.

`ProofPane.tsx` still exists but is **not** the Proof Agent: it is "Proof
Status", a read-only evidence-readiness pane in the Command Centre at
`tone="warn"`, using `ShieldCheckIcon` and no violet at all.

So deliverable #4 as written asks how to distinguish a surface that was deleted,
using a colour no pane is permitted to use.

### 4.3 The frame is already spoken for

Even setting the guard aside, the obvious implementation — a violet pane border
— collides with an existing signal. `.tpane:focus-within` sets
`border-color: var(--accent)` plus `box-shadow: 0 0 0 1px var(--accent)`, and
the CSS comment calls it *"the one accented outline in the app, and only ever
one pane has it."* A permanently violet frame on one pane would make "this is a
special pane" and "your keystrokes go here" the same signal — and keystroke
destination is the one thing in a 16-terminal grid that must never be ambiguous.

### 4.4 Recommendation

**No pane gets violet.** Within the tiled layout, pane identity uses the
nominal channel ProofStack already established for exactly this: the glyph.
`AgentIcon` per runtime in the header, `data-assigned="false"` → dashed border
for an unassigned pane, `--state-*` on the lamp for what it is doing. Hue stays
reserved for state, shape carries identity, and the one accented frame keeps
meaning focus.

**If a Proof-Agent-class surface returns**, admit it deliberately, in this order:

1. Add its root to `ALLOWED` in `tokens.test.ts:223` — one line, in a commit
   whose message says why. The guard is the design decision; editing it is how
   the decision gets made, and silently working around it is the failure mode
   the guard exists to catch.
2. Re-point the accent family over that root only, matching the existing block
   at `styles.css:446` — `--accent`, `--accent-hover`, `--accent-press`,
   `--accent-hi`, `--accent-text`, `--accent-solid`, `--accent-ink`,
   `--accent-line`, `--focus-ring`. Never name `--violet` at a call site.
3. Spend it on **the header glyph and the footer's mode word only** — not the
   frame, not the fill, not the whole header. Two small violet marks on one pane
   out of sixteen is legible; a violet card competes with the focus ring and
   with the lamp.
4. Measure both. `--violet-text` (`#9f8bfd`) is the violet-as-type token and the
   only one that clears 4.5:1 on the near-black surfaces; `--violet` itself is a
   mark colour. Add the pair to the `tokens.test.ts` contrast loop rather than
   trusting this sentence.

---

## 5. Conflicts register

Ordered by how much they change the work.

1. **Per-pane close has no backend** (§2.4). `add_workspace_terminal` exists;
   no remove command does. Blocks the screenshot's `×` outright. Needs a Rust
   decision about live sessions, worktree tasks, and track fractions before any
   UI. **Not specified here.**

2. **Purple is not available to panes** (§4). Deleted agent, build-failing
   allowlist, and a frame already used for focus. Recommendation: don't. If it
   returns, four numbered steps above, starting with an explicit guard edit.

3. **The mode switcher is two states, not three.** The reference has
   Agent / Code / Chat. ProofStack has a terminal/chat pair in `Titlebar.tsx`
   driven by `viewMix` (with a genuinely good "mixed" state: converts all to
   chat first, then all back), and *separately* a Dock with code/browser/canvas
   tabs (⌘J) that sits beside the terminals rather than replacing them. Folding
   Code up to the top level would either orphan browser and canvas or promote
   one Dock tab above its siblings for no reason. **Recommendation:** leave the
   pair alone. `.segmented` / `.segmented__option` already exists as a real
   segmented-control primitive if a three-state switcher is ever justified by a
   third thing that actually exists — but note that a segmented control in the
   titlebar would need `-webkit-app-region: no-drag`, as `.tbar__group` does.

4. **Dead nav items already copied from the reference** (§1.4). Four
   `onClick`-less buttons and a fabricated `14`. Pre-existing, violates the
   app's own rule about controls with nothing behind them. Wire or delete.

5. **`var(--divider)` is undefined.** `WorkspaceGrid.tsx:152–153` interleaves
   `var(--divider)` into `grid-template-columns` and `grid-template-rows`, and
   the token does not exist anywhere in `src/`. An invalid track value makes the
   whole template declaration invalid, so `.wgrid` is very likely falling back
   to its CSS `display: grid` with no explicit tracks — i.e. the Command
   Centre's stored column/row fractions may not be applied at all. Worth a
   ten-minute check before anyone edits that grid; it is a bug, not a style
   question.

6. **Two smaller inconsistencies**, both cheap:
   - `styles.css:5–6` still opens with *"One accent, everywhere, and it is the
     hub purple from the mark. Purple means agency"* — flatly contradicted by
     the `:root` accent block 100 lines below and by the test suite. It is the
     first thing a reader sees and it teaches the wrong rule.
   - `--s-5` and `--s-6` are both `24px`, while the scale's own comment lists
     nine values for ten tokens. Harmless today, but two names for one value is
     how a scale starts drifting.
