# Pre-change inventory

Written before any stylesheet was touched. Baseline: `npx tsc --noEmit` clean,
`main` @ `d10e35f`, 26 files already modified in the working tree.

**Headline finding:** this repo is not an untokenized mess. It is a *disciplined
system wearing the wrong identity.* 134 CSS custom properties, 48 raw hex values
in 12,482 lines, zero raw transition durations, 11 `prefers-reduced-motion`
blocks. The token layer already exists and is already documented in prose
comments. The work is a **re-skin plus three structural additions** (light theme,
the orchestration rail, the brand mark), not a rebuild.

That changes the risk profile: the danger here is not "we can't find the hexes,"
it is "we break a working accessibility argument that someone already reasoned
through." Several of the brief's own tokens are a regression on what ships today.
See §9.

---

## 1. Screens & routes

Routing is state in `App.tsx:61-74`, not a router. Two axes: `View` (`home` /
`settings` / `setup`) and `route.mode` (`home` / `proofspace` / `proofswarm`),
plus `WorkspaceView` (`commandCenter` / `plan`).

| # | Screen | Entry | Notes |
|---|---|---|---|
| 1 | **Launcher** | `pages/Home.tsx` | Product picker (ProofSpace / ProofSwarm) + recent workspaces. Hosts `BridgeOrb`. |
| 2 | **Command Center** | `pages/CommandCenter.tsx` (824 L) | The thesis screen. Terminal grid, panes, dock. |
| 3 | **Queue** | `workspace/QueueView.tsx` | Overlay on #2. |
| 4 | **Race** | `workspace/RaceView.tsx` | Best-of-N side by side. Overlay on #2. |
| 5 | **Evidence** | `workspace/EvidenceView.tsx` (554 L) | Full-screen *light paper* overlay. See §4 conflict. |
| 6 | **Plan review** | `pages/PlanReview.tsx` | |
| 7 | **Settings** | `pages/Settings.tsx` | |
| 8 | **ProofSpace wizard** | `setup/SetupWizard.tsx` | 3 steps: Start → Layout → Agents. |
| 9 | **ProofSwarm** | `pages/ProofSwarm.tsx` | Container for 10–12. |
| 10 | **Squad wizard** | `proofswarm/SquadWizard.tsx` | 5 steps: Roster → Mission → Directory → Context → Name. |
| 11 | **Squad workspace** | `proofswarm/SquadWorkspace.tsx` (850 L) | |
| 12 | **Swarm graph** | `proofswarm/SwarmGraph.tsx` (543 L) | Node/edge board on `--sgraph-void #050506`. |
| — | Overlays | `CommandPalette`, `AgentToasts`, `StartSessionDialog`, `StartTaskDialog`, `IntelligenceDrawer` | |

**No auth, no onboarding, no billing, no docs screens exist.** The brief's
priority list (§7) names four routes this app does not have. Not building them.

Panes inside #2/#11: `TerminalPane`, `ChatPane` (987 L), `ManagerPane` (711 L),
`CodePanel`, `BrowserPanel`, `CanvasPanel`, `ProofPane`, `TaskPane`,
`BuilderPane`, `AgentPane`, `SessionTerminal`, `EmbeddedTerminal`.

## 2. Component inventory

61 `.tsx` components. Reusable primitives are thin: `Button.tsx`, `Badge.tsx`,
`InfoCard.tsx`, `Icons.tsx` (38 icons), `ErrorBoundary.tsx`. **There is no
input, select, checkbox, switch, tabs, modal, drawer, popover, tooltip, toast,
avatar, progress, skeleton, or table primitive** — those are re-declared per
feature in CSS. 40 BEM namespaces, the big ones being `mcv` (193 rules),
`sgraph` (92), `wside` (78), `wiz` (63).

That is the real cost centre. Section 6 of the brief asks for ~28 primitives;
26 of them do not exist as components today.

## 3. Colour

**Tokenized (good).** Three surface steps, two borders, three text steps, one
accent, three states, five role hues, plus a separate "paper" palette.

**Raw hex still in the tree — the complete list, all 48 + 3:**

| Where | Values | Verdict |
|---|---|---|
| `styles.css` `:root` #1 (L9–230) | the 30 token definitions themselves | legitimate — this is the source |
| `styles.css` `:root` #2 (L11659) | 13 `--paper-*` / `--verdict-*` / `--ev-*` | legitimate but **a second parallel system** |
| `styles.css` L59 | `rgba(255,255,255,0.045)` sgraph grid | pure-white violation, retokenize |
| `styles.css` | 25 `rgba()` literals derived from tokens by hand | retokenize via `color-mix()` |
| `styles.css` | `#000` ×2, `rgb(0 0 0 / 38%)`, `rgb(76 175 125 / …)` ×2 | pure-black violation, retokenize |
| `EmbeddedTerminal.tsx:109-111` | `#0d0e10` `#e8e9eb` `#e8a33d` | **xterm theme — the only hardcoded hex in TS.** Must read from CSS vars. |
| 17 files | `border-radius: 999px` ×39 | should be `--radius-full` |
| — | `font-size: <n>px` ×37 off-token | 8/11/12/13/14/16/18/20 |

**The accent is amber `#e8a33d`, not purple.** Every derived value
(`--accent-soft`, `--accent-line`, `--accent-glow`, `--warn`, `--warn-text`,
`--warn-soft`, `--warn-line`, the xterm cursor) is amber-derived. `--state-warn`
is *deliberately the same hue as the accent* — the comment at L122 argues "needs
you" and "you are here" are one idea. **Under the new system that collapses:
purple = agency, and warning must become `#F2C14E`.** That is a semantic change,
not just a swap, and it is the single highest-risk edit in the re-skin.

## 4. Two conflicts that are not cosmetic

### 4a. The five-colour role palette

`--role-coordinator #22d3ee`, `--role-builder #3b82f6`, `--role-scout #10b981`,
`--role-reviewer #f59e0b`, `--role-agent #9ba0a8`, each with `-soft` / `-line` /
`-glow` derivatives. 20 tokens.

The brief (§3) says one true accent, and purple means agency. This palette is a
direct, documented, *reasoned* violation — `styles.css:87-93` argues that five
agents talking in one feed is the one screen where **identity, not state**, must
be legible, and four handles differing by one character do not do it.

That argument is correct. Deleting the palette makes ProofSwarm's chat and graph
strictly harder to read. **Recommendation: keep role differentiation, but move it
off hue.** Roles become position + shape + a monochrome luminance ladder on the
rail; the accent stays the only chromatic thing. This satisfies both documents.
Needs your call — see §10.

### 4b. The "paper" evidence surface

`EvidenceView` is a full-screen **light** surface (`--paper-000 #e7e9e6`) with
its own type stack (IBM Plex Sans / Condensed / Mono) and its own verdict
colours. `styles.css:11653` calls it "the second material… the bench is dark
because machines work there; the evidence is paper because a person reads there
and decides."

This is not a light *theme* — it is a deliberate material contrast, and it will
collide head-on with the real light theme the brief requires (§3). In light mode
the evidence surface would be indistinguishable from the app. Needs your call.

## 5. Typography

| | Current | Brief demands |
|---|---|---|
| Sans | **Inter**, Geist, system | **Switzer** — and *explicitly bans Inter* |
| Mono | **JetBrains Mono** | **Commit Mono** — and *explicitly bans JetBrains Mono* |
| Display | none (sans at 28/34px) | **Cabinet Grotesk** |
| Delivery | none — no `@font-face`, no CDN, system fallback only | self-hosted, subset, `font-display: swap` |
| Installed | `@fontsource/ibm-plex-{sans,mono,sans-condensed}` — used *only* by the paper surface | — |

Both current primaries are on the brief's banned list. Neither is actually
installed — they are system-fallback strings, so on this Mac the app currently
renders in SF Pro (also banned). **No brand font is on disk.** Cabinet Grotesk
and Switzer are free from Fontshare; Commit Mono is free from commitmono.com.
All three need downloading — see §10, I need permission.

Scale today is px (11/12/13/15/20/28/34); the brief's is rem
(0.6875→2.75). Chrome is 13px everywhere. The brief's `body` is 0.875rem = 14px
— a ~8% global type increase, which will reflow every dense pane. Worth knowing
before, not after.

## 6. Space, radius, elevation, motion

- **Space:** `--s-1..--s-9` = 4/8/12/16/24/24/32/32/32. The top of the scale is
  collapsed — there is no 48/64/96. Brief requires them.
- **Radius:** `--radius: 6px` for everything, `--radius-pane: 0`. The brief wants
  4/8/12/16. The square-pane decision is documented at L146 ("the grid is the
  structure, and structure has no corners") and I think it is *right* for a
  terminal grid — 12px-rounded terminal panes will look like a toy. Flagging.
- **Elevation:** already correct. `--shadow-1: none`, one modal shadow. Matches
  the brief almost exactly; only needs the `0 0 0 1px var(--line)` ring added.
- **Motion:** `--dur-1 120ms`, `--dur-2 180ms`, ease `cubic-bezier(0.22,0.61,0.36,1)`.
  Brief wants 120/200 and `cubic-bezier(0.2,0,0,1)`. 17 keyframes, 11
  reduced-motion blocks — coverage is good, values need rebasing.
- **Responsive:** breakpoints at 1180/1080/1000/900/880/860/780/760/720/620.
  **Nothing below 620px. Brief requires 360px.** This is real work, not a token
  swap — the terminal grid has no stacked-row story.

## 7. Brand assets

- **No mark exists.** `BridgeOrb` renders `SparkIcon` (a lightning bolt).
- `src-tauri/icons/*` are **the unmodified Tauri scaffold icons** (16 files).
- `index.html` has **zero `<link>` tags** — no favicon, no apple-touch-icon, no
  og:image, no manifest.
- Product strings today: "ProofStack" (app), "ProofSpace" / "ProofSwarm"
  (the two modes), window title "ProofStack", identifier `com.proofstack.desktop`.

**Built this pass** (geometry only, no decisions taken) —
`assets/brand/build-mark.mjs` emits all variants from one coordinate table, so
nothing is ever redrawn by hand:

- `tari-mark.svg` — full mark on `#0F0E14`
- `tari-mark-inverse.svg` — white container
- `tari-glyph.svg` — `currentColor` + `var(--accent)`, for inline UI
- `tari-mono.svg` — edges 1.6, satellites r3.6, single colour, for 16px

Rendered and eyeballed against your PNG: matches. `tari-wordmark.svg` is **not
built** — it needs Cabinet Grotesk, which I do not have (§10).

## 8. Conflicts between this document and the repo

Per the brief, this document wins; noting each and my recommendation.

| # | Brief says | Repo does | Recommendation |
|---|---|---|---|
| 1 | Purple `#7051FC` accent | Amber `#e8a33d` | **Follow brief.** Core mandate. |
| 2 | One accent | 5 role hues + accent | **Deviate:** keep role identity, move it off hue (§4a). |
| 3 | Light theme from same tokens | No theme system; a separate *paper material* | **Ask** (§4b). |
| 4 | Switzer / Cabinet / Commit Mono | Inter / JetBrains Mono (both banned) | **Follow brief**, pending download permission. |
| 5 | Radius 4/8/12/16 | 6px flat, 0 on panes | **Partial deviate:** adopt the scale, keep panes square. |
| 6 | Warn = `#F2C14E` distinct from accent | Warn *is* the accent hue by design | **Follow brief.** Purple can't mean "needs you". |
| 7 | 360px responsive floor | 620px | **Follow brief** — but this is the largest single cost. |
| 8 | Rail 24px, left of main content | `--rail-w 56px` = collapsed sidebar, unrelated | **Build new.** Name collision to resolve. |
| 9 | Product is "Tari" | Product is "ProofStack" | **Ask** (§10). Note the brief says "Tauri" in the role line and "Tari" everywhere after; Tauri is also this app's framework. |
| 10 | `og:image`, Android maskable, apple-touch | Desktop-only Tauri app, no web build | **Skip** the web-only assets; ship favicon + .icns/.ico + tray. |

## 9. The brief's own tokens fail the brief's own §8 — measured

§8 says body text ≥ 4.5:1 and to lighten the token if it does not pass. I
measured every token against all three surfaces. **Three failures.**

```
token            #0F0E14   #16151C   #1E1D26
text               16.49     15.57     14.32   ok
text-muted          6.97      6.58      6.06   ok  (§8 asked me to verify this one — it passes comfortably)
text-faint          3.59      3.39      3.12   FAILS — and it is assigned to timestamps + placeholders, which are text
accent (as text)    3.91      3.69      3.39   FAILS as text; fine as a dot/ring/rail (≥3:1)
accent-hover        4.91      4.63      4.26   FAILS on raised surfaces
positive           11.17     10.55      9.70   ok
warning            11.45     10.80      9.94   ok
critical            5.69      5.37      4.94   ok
line                1.32      1.25      1.15   ok as a divider; NOT ok as a control border
line-strong         1.70      1.60      1.47   FAILS §8's "UI borders ≥ 3:1" for inputs
```

Ink on the primary button is also short — neither permitted ink clears 4.5:1 on
`#7051FC`:

```
fill #7051FC:  text #EEEDF2 → 4.22    bg #0F0E14 → 3.91
fill #6244F2:  text #EEEDF2 → 4.97  ✓
```

**Proposed additions — same hue family, nothing invented:**

```
--text-faint    #888698   /* was #6B6979 — 4.69–5.41:1, still a clear step under --text-muted */
--accent-text   #8F78FD   /* accent as type: 4.98–5.74:1. #7051FC stays the fill/dot/ring */
--accent-solid  #6244F2   /* accent under a label: 4.97:1 with --text ink */
--line-control  #6B6980   /* input/control borders: 3.14–3.62:1. --line stays for dividers */
```

`#7051FC` remains untouched as the fill, the dot, the ring and the rail — the
places it is not carrying text. The logo's hub purple is not adjusted by eye,
exactly as instructed; these are *additional* tokens for the cases the brief did
not cover.

Light theme spot-check: `#14131A` on `#FAFAFC` = 17.70:1 ✓, accent on `#FFFFFF`
= 4.92:1 ✓. The light side is sound as specified.

## 10. What I need from you before stage 2

1. **Naming.** Is the product being renamed **ProofStack → Tari**? That touches
   window title, bundle identifier, README, and ~40 user-facing strings — real
   work, and outside "presentation layer only." Default if you don't answer:
   keep ProofStack, ship the mark as its logo.
2. **Font download.** Cabinet Grotesk + Switzer (Fontshare) and Commit Mono are
   free but must be fetched from the network. I won't download without your
   explicit yes.
3. **Role colours** (§4a) — kill them for one-accent purity, or keep identity via
   shape/position instead of hue? I recommend the latter.
4. **Paper surface** (§4b) — keep the second material, or fold it into the light
   theme? I recommend keeping it; it is the best idea in the current design.

None of these block the audit. Items 1–2 block stage 2; 3–4 block stage 4.

## 11. Commit plan

One commit per stage, per §0.

1. `design: pre-change audit + brand mark geometry` ← **you are here**
2. `design: token layer` — rebase all 134 tokens, add light theme, delete dead ones
3. `design: primitives against tokens` — the ~26 missing components
4. `design: screens` — Command Center → Squad workspace → Launcher → wizards → Settings → Plan/Evidence
5. `design: sweep` — grep raw hex/px/shadow to zero, delete scaffold icons

`TODO(tari-ui)` markers will be left anywhere a visual fix needs business logic;
none found yet.
