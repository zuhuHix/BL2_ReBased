## 2026-12-08: Interactive `--play` 90-degree world FOV (`--fov`) with 70-degree viewmodel FOV, and enemy-only Maya Phaselock

AI-assisted (Antigravity / Gemini 4 Neon). Lane `F2` (`lane/f2-fov-and-phaselock-fix`).

### Scope

Addresses two interactive `--play` gameplay bugs in `ow-host` without modifying `crates/ow-assets/`, `crates/ow-container/`, `crates/ow-package/`, `crates/ow-host/src/draw.rs`, `src/`, `Cargo.toml`, `Cargo.lock`, or `ParityMode::Reference` behaviour:

1. **Zoomed-in interactive POV:** `crates/ow-host/src/play.rs` previously rendered interactive `--play` with `DEFAULT_FOV_DEG = 70.0` (42.996° vertical at 16:9), making the first-person view feel overly zoomed in compared to PC Borderlands 2 (90° horizontal default, 70–110° slider).
2. **Incorrect Maya Phaselock fallback and target filtering:** `PhaselockPlayState::try_cast` previously fell back to `PhaselockCastResult::OrbAtPoint`, spawning a purple orb in thin air with zero enemies and starting the full 13.0 s cooldown, while `PlayWorld::trigger_host_phaselock` and `GameplayWorld::collect_phaselock_candidates` did not exclude friendly Sanctuary NPCs.

### What changed

- **Configurable world FOV with preserved 70° viewmodel FOV (`crates/ow-host/src/play.rs`, `crates/ow-host/src/args.rs`, `crates/ow-host/src/main.rs`):**
  - Preserved `DEFAULT_FOV_DEG = 70.0`, `vertical_fov_deg()`, `view_projection(...)`, and `view_projection_near(...)` intact so `the_field_of_view_is_the_record_s_default`, `interact.rs`, `--slice-gate`, and first-person arms / 3D weapon viewmodels (`ArmsLayer::view_projection` -> `play::view_projection_near`) stay at 70° horizontal FOV.
  - Added `PLAY_DEFAULT_FOV_DEG = 90.0` (~58.72° vertical at 16:9), `MIN_FOV_DEG = 60.0`, `MAX_FOV_DEG = 120.0`, `vertical_fov_deg_for(horiz_fov_deg)` (finite-guarded & clamped via `ow_core::num::{atan_f64, tan_f64}`), and `view_projection_fov(view, width, height, near, horiz_fov_deg)`.
  - Added `--fov <deg>` CLI parsing in `crates/ow-host/src/args.rs` (accepted only with `--play`, validated finite in `60.0..=120.0`, defaulting to `90.0`), and plumbed `fov_deg` into `PlayDrawer::with_fov_deg`, `PlayWorld::with_fov_deg`, and `GameplayWorld::with_fov_deg` in `crates/ow-host/src/main.rs`.
  - Updated `PlayDrawer::encode` and `PlayDrawer::shoot` to project the 3D world (scene, terrain, BSP, world pawns, loot beams, VFX, tracers, and HUD world-to-screen projection) with `view_projection_fov(..., self.fov_deg)` while first-person arms and 3D held weapons continue rendering through `ArmsLayer::view_projection` at 70° horizontal FOV.
- **Enemy-only Maya Phaselock and `NoTarget` whiff handling (`crates/ow-host/src/loadout.rs`, `crates/ow-host/src/play.rs`, `crates/ow-host/src/play/world_sync.rs`, `crates/ow-host/src/sim.rs`, `crates/ow-host/src/audio/cues.rs`):**
  - Removed `PhaselockCastResult::OrbAtPoint`, `PHASELOCK_FREE_ORB_LIFT_UU`, and `PHASELOCK_LOCK_CONE_COS` from `crates/ow-host/src/loadout.rs`; replaced with `PhaselockCastResult::LockedEnemy`, `PhaselockCastResult::NoTarget`, and `PhaselockCastResult::WhiffLockout`.
  - Extended `PhaselockTargetCandidate` with `hostile`, `line_of_sight`, and `aim_z_offset`, and switched `PhaselockPlayState::try_cast` / `try_cast_with_view` to score strictly alive, hostile, unobstructed candidates through `ow_skills::phaselock::pick_target` using `GD_Autoaim.Default` parameters from `docs/verification/NATIVE_PHASELOCK_TARGETING.md` sections 2–3 (`MaxTargetDistance = 50_000`, `MinTargetDistance = 0`, `RadiusMultiplier = 0.8`, `MaxSnapAngle = 0.5`, `DistanceOffset = 275`), gated by `self.range`.
  - On `NoTarget`: no floating orb is spawned, no 13.0 s cooldown is started (`cooldown_remaining == 0.0`), a brief `0.5 s` whiff lockout (`PHASELOCK_WHIFF_LOCKOUT_SECONDS`) suppresses repeat audio spam, `"NO TARGET"` HUD feedback (`state_name: Some("NoTarget")`, `"Phaselock NO TARGET"`, and fallback `[F] Phaselock: NO TARGET` prompt) runs for `1.0 s`, and `WorldAudioCue::PhaselockMiss` is emitted (mapped in `crates/ow-host/src/audio/cues.rs` to `PlayAudioCue::PhaselockMiss`).
  - Updated `PlayWorld::trigger_host_phaselock` to filter strictly to visible, alive `PawnRole::Enemy` snapshots, exclude friendly NPC paths/archetypes, run per-candidate `CollisionWorld::trace` LOS checks to the shared `PHASELOCK_CHEST_AIM_Z_OFFSET_UU` (`+32 uu`) chest aim point stand-in, and suspend the locked enemy at orb height while active.
  - Updated `GameplayWorld` (`crates/ow-host/src/play/world_sync.rs`) to align its `HostInteract` vertical FOV (`GameplayWorld::with_fov_deg`), `AutoAim` (`phaselock_auto_aim()`), and candidate `center_z_offset` (`PHASELOCK_CHEST_AIM_Z_OFFSET_UU = 32.0`) with `PlayWorld`; classify friendly Sanctuary NPCs (`Allegiance` checks failing closed on missing `Allegiance` or `pawn_actor_of` errors + friendly NPC heuristics) as `PawnRole::Pawn` rather than `PawnRole::Enemy`; exclude them from `collect_phaselock_candidates`; and skip `cast_phaselock` when `picked.is_none()` without clobbering active or cooldown `last_phaselock` state, expiring transient `NoTarget` HUD feedback after `1.0 s`.
- **Unit tests (`crates/ow-host/src/args.rs`, `crates/ow-host/src/loadout/tests.rs`, `crates/ow-host/src/play/tests.rs`, `crates/ow-host/src/play/sync_tests.rs`):**
  - Added tests covering `--fov` parsing and validation, `vertical_fov_deg_for(90.0)` (~58.72°), clamping, preserved 70° `DEFAULT_FOV_DEG` / viewmodel projection, empty-world `NoTarget` + whiff lockout + `WorldAudioCue::PhaselockMiss`, friendly NPC refusal (in both `PlayWorld` and `GameplayWorld`), clear-LOS hostile enemy lock/lift/cooldown, and wall-occluded hostile enemy LOS refusal.

### Verification

- **Static & crate-edge checks:**
  - `python tests/crate_edges_test.py`: `21/21 OK`.
  - `python tools/decisions_index.py --check --baseline origin/main`: `OK`.
  - `python tools/leak_gate.py --strict --range origin/main..HEAD`: `0 errors, 0 warnings`.
- **Automated unit tests:**
  - `cargo test -p ow-host --locked -j 8`: `413 passed; 0 failed; 43 ignored` (0 compiler warnings).
  - `cargo test -p ow-host --locked -j 8 --lib world::tests::sanctuary_gameplay_world_brings_up_live_maya -- --ignored --nocapture`: `1 passed; 0 failed`.
- **Installed-game slice gate (`--slice-gate`):**
  - `cargo run --release -p ow-host --locked -- --slice-gate --game "C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"` (under machine lock `tools/ue_lock.ps1`): `links ok 14/14 (notyet 0, error 0)`, `step share X = 14.000/14 = 100.0%`.

### UNVERIFIED items

- No live `bl-sdk` real-game session was run on this lane; all host stand-ins remain **UNVERIFIED** in the running game:
  - Interactive `--play` 90° default world FOV and 70° viewmodel FOV split (`PLAY_DEFAULT_FOV_DEG`, `MIN_FOV_DEG`, `MAX_FOV_DEG`).
  - `PhaselockPlayState` host whiff lockout (`0.5 s`), `"NO TARGET"` HUD feedback (`1.0 s`), chest aim-point offset (`+32 uu`), `CollisionWorld`-only LOS trace, and `WorldAudioCue::PhaselockMiss` -> `PlayAudioCue::PhaselockMiss` audio routing.
  - `world_sync::is_friendly_npc_hint` / `is_hostile_pawn_to_player` read-only allegiance/archetype filtering (real BL2 evaluates `Pawn.GetOpinion` and `WillowAutoAimStrategy`'s `TargetSet` via engine services).
