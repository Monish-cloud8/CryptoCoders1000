# Swarm World resource reductions

Verified locally on October 5, 2026.

World previously rendered continuously at the display refresh rate. Routine
agent-record replacements also rebuilt character models and mixers, and
SkeletonUtils created a separate skeleton for every body-part mesh. Those
costs multiplied with the number of agents.

## Changes

- `src/components/proofswarm/SwarmWorld.tsx`: retain avatars across record
  updates, share untinted materials, clean up private materials, textures and
  animation mixers, reuse camera vectors, and load models only when needed.
  Use a 1x drawing buffer, 512px shadows and the low-power GPU preference.
  Scope graphics-error listeners to each mounted canvas, preventing ordinary
  tab switches from triggering graphics-recovery remounts.
- `src/workspace/swarmWorldRenderLoop.ts`: a single cancellable timer renders
  typing at up to 15 FPS and movement/camera transitions at up to 30 FPS.
  Idle scenes stop scheduling frames after settling. Sleeping time cannot
  teleport a player or jump an animation on resume.
- `src/workspace/swarmWorldAssets.ts`: share one cloned skeleton per source
  skin within each character. Characters retain independent bones; geometry
  and original materials stay shared. Release only clone-owned resources.
- `src/workspace/useTerminalActivity.ts`, `src/workspace/swarmWorld.ts` and
  `src/components/proofswarm/SquadWorkspace.tsx`: World retains only command
  status rather than full activity timelines. Unchanged command events do
  not repaint the squad; hidden World panels unsubscribe from this stream.
  Operational swarm polling and terminal output delivery continue.
- The two new `swarmWorldAssets.test.ts` and `swarmWorldRenderLoop.test.ts`
  files verify the real authored GLBs, resource ownership and timer behavior.

## Browser evidence

An isolated Chrome fixture rendered the real World component and authored
models, without sending messages or launching/stopping agents. Each record
refresh measurement replaced all agent objects 15 times over approximately
three seconds. Renderer calls and Three.js texture counts were instrumented.

| State | Render calls in 3 seconds | Avatar object clones | Live GPU textures |
| --- | ---: | ---: | ---: |
| 5 idle agents with record refreshes | 0 | 0 | 14 |
| 5 working agents with record refreshes | 43 | 0 | 14 |
| 15 working agents with record refreshes | 40 | 0 | 34 |
| World hidden | 0 | 0 | Canvas unmounted |
| 15 working agents after reopening and movement/zoom | 42 | 0 | 34 |

Before sharing skeletons, the five-agent fixture used 213 live GPU textures;
afterward it used 14. This is a texture-count reduction, not a measurement of
total application RAM. The rendered 15-agent scene retained its characters,
typing poses, labels and shadows. Movement and wheel handlers were exercised.
Rapid hide/show cycles recovered one canvas without a graphics-error fallback
after the listener-lifetime fix. Temporary fixture files were removed.

## Validation and limits

- TypeScript and the production frontend build pass.
- 45 focused World, authored-asset and terminal-scheduler tests pass.
- Full frontend suite: 839 of 840 pass. The unrelated existing stylesheet
  token test rejects raw font sizes in `src/styles.css` chat changes; that
  stylesheet was not edited for this work.
- `git diff --check` passes.
- React development warnings from Drei's Html root cleanup were observed
  during canvas unmounts. Reopened scenes rendered successfully.

The running development app serves these frontend sources through Vite.
No native rebuild or app restart was performed. Other dirty work and running
sessions were preserved. Native CPU/RSS samples were not comparable because
the app's visible route changed during sampling; no total CPU or RAM savings
percentage is claimed. Provider processes still consume their own resources.
