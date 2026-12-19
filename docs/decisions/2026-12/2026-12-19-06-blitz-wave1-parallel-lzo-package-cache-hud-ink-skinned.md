## 2026-12-19: Blitz Wave 1 — Parallel LZO1X, In-Flight Package Cache, 30 Hz HUD, Reverse-Z Ink, Skinned Dynamic Lights, Animated Weapons, Ch1/Ch2 Story Fixes, Full .sav Persistence, Grenade Archetypes & Surface VFX

AI-assisted (Antigravity / Gemini 4 Neon & Gemini Helium)

## Context

Following Wave 7 (`e521c5600`), a codebase-wide audit identified 50 concrete showcase, parity, and performance flaws across the vertical slice (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`). Blitz Wave 1 addresses the highest-impact 10 disjoint subsystem lanes simultaneously:

1. **Serial LZO1X decompression (`ow-container/src/chunks.rs`)**: Compressed UPK chunks and 128 KiB LZO1X sub-blocks decoded serially on one core.
2. **Repeated `Package::load` decoding (`ow-package/src/package.rs`)**: `Startup.upk` and active map `.upk`s were read and decompressed 10–15 times across startup loaders without cross-caller caching or concurrent in-flight coalescing.
3. **Unthrottled HUD rasterization on camera pan (`play/ui_layer.rs`, `overlay.rs`)**: `DiscreteHudKey` embedded raw 1 px `world_waypoint` coordinates and heap-allocated `String` clones, forcing full Ruffle rasterization on mouse movement and per-call `Vec<Rect>` churn in `OverlayRenderer`.
4. **Heavy reverse-Z comic-ink divisions & missing dual-fog dissolve (`ink.rs`, `postprocess.rs`, `render.rs`)**: `fs_resolve` ran per-neighbor `near_plane / d_i` divisions without an iGPU 4-tap path and ignored secondary height fog and far-horizon linear fog when dissolving distant outlines.
5. **Unlit skinned meshes under dynamic point/spot lights (`anim/gpu.rs`, `play/drawer.rs`)**: Skinned actors, containers, and pickups lacked `render.rs`'s `LightBuffer` uniform binding, ignoring campfires, lamps, muzzle flashes, and Phaselock glow.
6. **Frozen held weapon bones & clipped reload hand (`viewmodel.rs`, `anim/arms.rs`, `play/drawer.rs`)**: Held 3D Gestalt weapons stayed at `bind_palette` instead of evaluating cooked `WeaponFireAnimations` / `WeaponReloadAnimations`, and Maya's left mag-swap hand dipped low during reload.
7. **Chapter 2 progression softlock & Chapter 1 exit gating (`early_campaign.rs`, `doors.rs`)**: Destroying Liar's Berg's fuse box did not unlock/open the powered barrier (or restore it on reload); Liar's Berg spawned Bullymongs instead of Bandits and skipped Hammerlock's eye-repair beat; Captain Flynt's elevator lever was unwired; and Chapter 1's barge exit/portal unlocked early on Knuckle Dragger's defeat instead of eye turn-in.
8. **Empty weapon/gear persistence in `OWSV` saves (`ow-save/src/model.rs`, `play/menus.rs`)**: `export_host_save` / `import_host_save` did not persist equipped/backpack weapons, gear, Favorite/Trash marks, Black Market SDUs, or Badass Rank details.
9. **Incomplete grenade mod archetypes & anatomical crit tracing (`projectiles.rs`, `play.rs`)**: Equipped Bouncing Betty, Singularity, Transfusion, and Elemental Nova grenade mods lacked full archetype signals and active 3D visual descriptors; projectile crit detection lacked anatomical `crit_spheres`.
10. **Generic impact sparks (`vfx.rs`, `vfx/tests.rs`, `play/drawer.rs`)**: Bullet/rocket impacts lacked surface-specific blood splatter, snow/ice puffs, shield hex ripples, persistent surface decals (bullet holes, scorch rings, blood splats, ice cracks), and Torgue rocket smoke trails.

## Decision

Land Blitz Wave 1 across 10 disjoint lanes (`WA-1`, `WA-2`, `WA-3`, `WA-4`, `WA-5`, `WA-6`, `WA-7`, `WA-10`, `WB-3`, `WB-8`) plus central integration glue (`render.rs`, `play/drawer.rs`, `play.rs`) with zero new crate dependencies:

- **Sensitive core crates (`crates/ow-container/src/chunks.rs`, `crates/ow-package/src/package.rs`)**:
  - Parallelize multi-chunk/multi-block LZO1X decompression using `std::thread::scope` after completing all header/bounds/size validation upfront, pre-allocating a single output buffer and preserving exact ascending-index error determinism (`WA-1`). Zero bounds or validation checks were loosened (`AGENTS.md` rule 5).
  - Add a thread-safe cross-caller `Weak` + bounded recent-pin `Package::load` cache with `Condvar` in-flight deduplication and panic-safe RAII cleanup, keyed by normalized path, file length, and mtime (`WA-2`). Uses `BTreeMap` (zero `HashMap`/`HashSet`), preserves all reader bounds checks, and keeps all existing `Package::load` signatures intact.
- **HUD cadence, comic ink & skinned dynamic lighting (`play/ui_layer.rs`, `overlay.rs`, `ink.rs`, `postprocess.rs`, `anim/gpu.rs`, `render.rs`, `play/drawer.rs`)**:
  - Replace heap `String` fields in `DiscreteHudKey` with deterministic length-delimited FNV-1a `u64` hashes (`Copy`), decouple continuous `world_waypoint` coordinates from discrete invalidation (30 Hz pan cap, 0 Hz stationary idle cache), and push `OverlayRenderer` rects directly into the shared buffer (`WA-3`).
  - Use direct reverse-Z depth ratios with flat-surface fast reject, add an iGPU 4-tap cardinal ink path (`set_integrated_gpu_profile(true)`), and fold primary + secondary height fog and far-horizon linear fog into outline dissolve (`WA-4`, wired in `render.rs`).
  - Bind `LightBuffer` (`@group(0) @binding(1)`) in `SkinnedSharedPipelines` / `SkinnedMesh` (`WA-5`) and upload `merge_frame_dynamic_lights` once per frame to `story_actors.shared_pipelines()` in `play/drawer.rs`.
- **Weapon bone animation & reload framing (`viewmodel.rs`, `anim/arms.rs`, `play/drawer.rs`)**:
  - Decode and bind cooked `WeaponTypeDefinition` fire/reload/idle/equip `AnimSequence`s across all 6 weapon families (with `UNVERIFIED` procedural fallback only when no cooked clip exists), sync `LoadoutVisuals::sync_action_animation` with `ArmsLayer::active_action_anim_state`, and apply a smooth sinusoidal reload framing lift (`WA-6`).
- **Chapter 1 & 2 story progression (`early_campaign.rs`, `doors.rs`)**:
  - Auto-open `DOOR_TAG_LIARS_BERG_BARRIER` on fuse-box destruction and save/map reload; spawn raiding Bandits + blinded Claptrap repaired by Sir Hammerlock in Liar's Berg; discover vertical elevator `InterpActor`s and wire `INTERACTABLE_FLYNT_ELEVATOR_LEVER`; gate `windshear_exit_gate` and Chapter 1's `SouthernShelf_P` portal strictly on `FLAG_CLAPTRAP_EYE_RETURNED` / `FLAG_GLACIAL_EXIT_UNLOCKED` with organic Blind Claptrap routing (`WA-7`).
- **Full `.sav` persistence, grenade archetypes & surface combat VFX (`ow-save/src/model.rs`, `play/menus.rs`, `projectiles.rs`, `vfx.rs`, `play.rs`, `play/drawer.rs`)**:
  - Extend `OWSV` with an optional backwards-compatible trailing `OWHD` v1 section persisting equipped/backpack weapons, gear, marks, SDUs, and Badass Rank (`WA-10`).
  - Complete `BouncingBetty`, `Singularity`, `Transfusion`, and `ElementalNova` grenade archetype signals, 3D active grenade visual descriptors, and anatomical `PawnCritTarget` crit-spheres (`WB-3`, wired into `play.rs`).
  - Add surface-aware impact VFX (`Flesh`, `Snow`, `Ice`, `Shield`, `Armor`, `Metal`, `Stone`, `Wood`), a 64-slot persistent surface decal ring (`BulletHole`, `ScorchRing`, `BloodSplat`, `IceCrack`), and Torgue rocket smoke puffs (`WB-8`, wired into `play/drawer.rs`).

## Verification Status (`AGENTS.md` Rule 7)

- **Verified against local game data / automated suites**: `ow-container` + `ow-package` byte-identical output and `tools/verify_packages.py` (9/9 core packages, 3,339/3,339 class bodies exact), `ctest`, `cargo build --workspace`, `cargo test --workspace`, `crate_edges_test.py`, `decisions_index.py --check --baseline origin/main`, `leak_gate.py`, cooked 6-family weapon `AnimSequence` binding (`real_install_binds_cooked_weapon_anim_sequences_for_all_six_families_and_frames_reload_hand`), headless `wgpu` skinned lighting / postprocess / ink / VFX offscreen renders, and `glacial_full_playthrough_e2e` (22/22 invariants).
- **UNVERIFIED (host stand-ins / calibrations not confirmed live in `Borderlands2.exe`)**: HUD 30 Hz waypoint cadence thresholds, 4-tap iGPU comic-ink & dual-fog dissolve weights, skinned dynamic light shading weights, reload hand framing lift & procedural fallback, Chapter 1/2 story flags & elevator discovery heuristics, `OWHD` host save extension layout, grenade archetype timings/pulses/crit spheres, and surface impact VFX / 64-slot decal lifetimes and sizes.
