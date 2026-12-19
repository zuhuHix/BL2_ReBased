## 2026-12-19: Blitz Wave 2 — 3D SAH BVH Collision, AI/Combat/Gunplay Parity, 3D Vehicles, BSP Lightmaps & Spatial Decals, Native UI, 3D Audio & Perf Gate

AI-assisted (Antigravity / Gemini 4 Neon & Gemini Helium)

## Context

Following Blitz Wave 1 (`a1cd4cc9b`), 21 additional disjoint subsystem lanes from the 50-flaw showcase audit completed independently across core movement/collision, AI and gunplay combat feel, visual rendering, native menus/HUD/audio, Sanctuary's firing-range mission, and automated performance benchmarking. This wave merges all 21 lanes cleanly and wires the collision-aware stepping hooks into `PlayWorld`.

## Decision

Land Blitz Wave 2 across 21 disjoint lanes (`WA-8`, `WA-9`, `WB-1`, `WB-2`, `WB-4`, `WB-5`, `WB-10`, `WC-1`, `WC-3`, `WC-4`, `WC-5`, `WC-6`, `WC-8`, `WC-9`, `WD-1`, `WD-2`, `WD-3`, `WD-6`, `WD-8`, `WE-1`, `WE-9`) plus `PlayWorld` collision-stepping glue (`play.rs`, `play/combat.rs`) with zero new crate dependencies and zero edits to `ow-container`, `ow-package`, `Cargo.toml`, or `THIRD_PARTY.md`:

- **Collision acceleration & player/NPC movement (`WE-1`, `WA-9`, `WA-8`)**:
  - Replace `CollisionWorld`'s per-brush `Vec<Plane>` heap layout with a flat plane arena, 3D binned SAH BVH (`[u32; 64]` stack traversal), `resolve_pawn_separation`, and `BlockingVolume` support (`ow-assets/src/movement/collide.rs`, `level.rs`).
  - Add hold/toggle crouch (`Ctrl`/`C`), stair eye smoothing, landing impact speed tracking without fall damage, and steep-slope slide (`ow-assets/src/movement/mover.rs`, `play/input.rs`).
  - Expand Sanctuary's 10-NPC/crowd roster with `0.18 s` pose cross-fade, verified Claptrap `Bone_Wheel_Roll` spin, and matinee contact shadows (`story_actors.rs`).
- **AI, Siren skills, pawn animation, gunplay & loot physics (`WB-1`, `WB-2`, `WB-4`, `WB-5`, `WB-10`)**:
  - Add wall-collision and LOS-gated AI movement (`step_with_collision`, wired in `play/combat.rs`), parabolic boulders, Phaselock freeze/lift, Converge pull, and knockback (`ai.rs`).
  - Add Maya Phaselock boss direct-damage fallback, Converge/Helios/Cloud Kill/Ruin/Sweet Release skill effects, 6×3 elemental/shield-overflow/Slag/crit math, and melee lunge/knockback (`skill_effects.rs`).
  - Add enemy hit-stagger/flinch clip discovery, death collapse clamping, elemental/Slag status aura visuals, and fair elemental proc rolls (`ow-assets/src/story_cast.rs`, `anim/pawns.rs`).
  - Add Hyperion reverse recoil, empty-mag Tediore throw, Vladof spin-up, per-pellet Amp shield split, and ADS/sniper scope sway (`weapon.rs`, `loadout.rs`).
  - Add collision-aware loot fountain arcs (`step_with_collision`, wired in `play.rs`), wall bounce, and level-scaled boss loot tables (`loot.rs`, `play/weapon_profiles.rs`).
- **Vehicles, BSP/terrain rendering, containers, decals, cards, sky & blizzard VFX (`WC-1`, `WC-3`, `WC-4`, `WC-5`, `WC-6`, `WC-8`, `WC-9`)**:
  - Add 3D multi-part vehicle solid descriptors, 3-point hull wall-slide collision (`step_all_with_collision`), 4-wheel slope grounding, chase-cam wall trace (`compute_chase_camera_with_collision`, both wired in `play.rs`), ramming, and turret helpers (`vehicles.rs`).
  - Add BSP baked lightmaps/shadowmaps/vertex AO, BC1/BC3 texture deduplication, and reverse-Z frustum culling with spatial batching (`bsp_draw.rs`, `terrain_draw.rs`).
  - Add mechanical/organic loot container green/red status LEDs (reading cooked emissive masks) and chest cavity polish (`loot_meshes.rs`).
  - Add two-stage decal backing-surface validation/clipping (eliminating unclipped Sanctuary floating quads) and spatial `DrawPlan` opaque batch clustering (`draw.rs`).
  - Refine DXT1 boss titlecard alpha masking (`smoothstep`) and loading screen polish (`titlecard_textures.rs`, `loading_screen.rs`).
  - Extend Pandoran day/night curves with C1 periodic continuity, scrolling clouds, Helios beacon, and Elpis moon fill (`daynight.rs`, `lighting.rs`).
  - Upgrade arctic blizzard snowfall streaks/wind gusts and property-tag `Terrain.DecoLayers` clutter parsing (`ambient_vfx.rs`, `ow-assets/src/terrain.rs`).
- **UI, vendors, audio, Sanctuary mission & perf benchmark gate (`WD-1`, `WD-2`, `WD-3`, `WD-6`, `WD-8`, `WE-9`)**:
  - Add native in-world `Weapon_Card` ground loot popup and rich minimap markers (`hud_movie.rs`).
  - Add interactive Pause/Front-End Options menu with atomic `local/config/options.cfg` persistence (`pause_movie.rs`).
  - Add Vendor `[E]` Compare, `[Del]` Sell All Trash, `[PgUp/Dn]` Sort, and `[F]` 3D Inspect (`vendors.rs`, `vendor_movie.rs`).
  - Add menu/weapon/wood SFX cues, 3D spatial audio attenuation/pan, and dual-slot equal-power combat music crossfade (`audio.rs`, `audio/cues.rs`).
  - Add complete 4-element Marcus "Rock, Paper, Genocide" state machine with strictly non-hostile `TargetDummy` (`sanctuary_slice.rs`).
  - Add synthetic and real-install startup, memory, collision, and 120-frame performance benchmark suite (`tests/perf_benchmark_real_install.rs`).

## Verification Status (`AGENTS.md` Rule 7)

- **Verified against local game data / automated suites**: `ctest`, `tools/verify_packages.py` (9/9 core packages, 3,339/3,339 class bodies exact), `cargo build --workspace`, `cargo test --workspace`, `crate_edges_test.py`, `decisions_index.py --check --baseline origin/main`, `leak_gate.py`, `glacial_full_playthrough_e2e` (22/22 invariants), `perf_benchmark_real_install`, Sanctuary decal clipping (`0` unclipped floating quads), spatial `DrawPlan` diagonal reduction, and Claptrap `Bone_Wheel_Roll` cooked bone binding.
- **UNVERIFIED (host stand-ins / calibrations not confirmed live in `Borderlands2.exe`)**: SAH BVH / `BlockingVolume` / pawn separation heuristics, crouch eye-smoothing and steep-slope slide curves, AI LOS/boulder/knockback/Phaselock response parameters, Maya skill-tree multipliers and elemental/crit stand-in table, pawn hit-stagger/elemental aura visuals, Hyperion/Tediore/Vladof/Amp/sway curves, loot fountain wall-bounce tuning, 3D vehicle hull/chase-cam/ramming feel, BSP vertex AO & frustum chunking heuristics, loot container LED emissive thresholds, decal backing-clipping margins, DXT1 titlecard alpha mask thresholds, Pandoran day/night & Helios/Elpis sky curves, blizzard streak density, in-world `Weapon_Card`/minimap overlays, Pause/Options `options.cfg` schema, vendor compare/trash/sort/inspect UX, 3D spatial audio & combat music crossfade curves, and `RockPaperGenocideState` firing-range mission flow.
