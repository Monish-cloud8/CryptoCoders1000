# Swarm World Blender assets

These models are original ProofStack assets authored locally in Blender for the
desktop Swarm World. They do not include third-party meshes, textures, HDRIs,
fonts, or downloaded materials.

Authoring baseline: Blender 5.1.2. Runtime exports are glTF 2.0 binary (`.glb`)
with embedded materials and animation data; no external textures or decoder
downloads are required.

- `blender/archive/swarm-world-blockout-20261005-145854.blend` preserves the
  original combined blockout before the v2 rebuild.
- `blender/source/swarm_player.blend` is the standalone third-person player source: crown, plain black T-shirt, dark pants, white shoes.
- `blender/source/swarm_agent.blend` is the standalone no-crown worker-agent source using the same character family and rig.
- `blender/source/swarm_character_preview.blend` is the dedicated studio comparison scene for the player and worker assets.
- `blender/source/swarm_office.blend` is the standalone office/environment source.
- `blender/source/swarm_station.blend` is the reusable chair/monitor/keyboard module.
- `blender/source/swarm_shared_table.blend` is the scalable circular collaboration table.
- `blender/source/swarm_preview.blend` is the assembled review scene used for the
  final Blender-camera render.
- `build_v2_assets.py` deterministically rebuilds the v2 sources/exports. The older
  `build_assets.py` and `swarm-world.blend` are retained as the prior implementation.
- Runtime files are emitted to `public/models/swarm-world/` so Vite/Tauri ships
  them with the existing same-origin frontend assets. The app never downloads
  a remote model at runtime.

The player and agent use the same low-poly 17-bone armature and export
`StandingIdle`, `SeatedIdle`, `Typing`, `StandUp`, `TurnToUser`, and `Walk`
actions. The player GLB owns the crown and keeps its authored plain black shirt.
Worker agents use the no-crown GLB and only receive subtle black/dark-navy and
hair-tone variation at runtime. Coordinator identity remains truthful UI/ring
information rather than changing the worker body into a different character.

Copyright: ProofStack project authors. No external asset license is required.
