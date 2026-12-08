## 2026-12-08: Wire native AnimSequence arms, live GPU Master_Gun + normal maps, and live ExpLevel into zero-flag `--play` (P4-PLAY-POLISH-WIRING)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `P4-PLAY-POLISH-WIRING` (Track P Wave 2 on `origin/main` `4c1ffc1e6`, branch `feature/play-polish-wiring`).

### Scope

Wires all three Track P Wave 1 upgrades (`P1` continuous Sanctuary `GameplayWorld` ticking, `P2` pure-Rust native `.upk` `AnimSequence` decoder + 3D procedural Phaselock vortex, `P3` live GPU `Master_Gun` WGSL shader + per-vertex tangent normal maps + comic cel ink outlines) cleanly into default zero-flag `ow-host --map Sanctuary --play`.

Strictly owned files touched:
- `crates/ow-host/src/anim/arms.rs`
- `crates/ow-host/src/viewmodel.rs`, `crates/ow-host/src/viewmodel/tests.rs`
- `crates/ow-host/src/play.rs`, `crates/ow-host/src/play/world_sync.rs`, `crates/ow-host/src/play/sync_tests.rs`
- `crates/ow-host/src/sim.rs`
- `crates/ow-host/src/hud_movie.rs`, `crates/ow-host/src/hud_movie/tests.rs`
- `docs/decisions/2026-12/2026-12-08-NNN-play-polish-wiring.md` (this record; literal `NNN` preserved for hub numbering)

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `rust-toolchain.toml`, `src/`, `crates/ow-container/`, `crates/ow-package/`, `crates/ow-assets/`, `crates/ow-skills/`, or `crates/ow-host/src/main.rs`.

### What changed

1. **Native `.upk` `AnimSequence` clips wired into Maya's first-person arms (`crates/ow-host/src/anim/arms.rs`, `crates/ow-host/src/viewmodel.rs`, `crates/ow-host/src/play.rs`):**
   - Added `ArmsAction::Equip`, `NativeFireClip` (`Full` / `Additive`), `NativeWeaponClips`, `NativeHandsClips`, `Arms::from_native_clips`, `Arms::has_native_clips`, and `ArmsLayer::{is_procedural, has_native_clips}`.
   - `load_native_maya_arms` now decodes all 9 Maya first-person hands `AnimSet`s directly from `GD_Siren_Streaming_SF.upk` via `ow_assets::anim_seq::load_siren_hands_anim_sets` (`9` sets, `232` sequences, `Phase_Lock_Lift=true`) and binds per-weapon-family clips onto `Char_Siren.Hands_Siren` via `AnimSet::bind`:
     - Looping `Idle` per family (`Pistol`, `SMG`, `AssaultRifle`, `Shotgun`, `SniperRifle`, `Launcher`, with smooth 0.14 s cross-fade on slot switches and `1st_Person_Unarmed.Idle` fallback).
     - One-shot `Equip` (`Draw`, fallback `PickUp_Equip`) triggered when switching slots `1`–`4` or scrolling in `PlayWorld`.
     - One-shot `Fire`: full-pose `Fire` where present (`Shotgun`, `SniperRifle`), and real additive `ADD_Fire_Recoil` overlaid onto the active `Idle` pose via `apply_additive_locals` (matching `anim::tree::eval`'s additive delta rule) for `Pistol`, `SMG`, `AssaultRifle`, and `Launcher`.
     - One-shot `Reload` per weapon family (`Reload_Vladof` / `Reload_Dahl` / `Reload_Jakobs` / `Reload_Tediore`, etc.).
     - Full-pose Siren `Phase_Lock_Lift` (26 frames @ 30 fps from `Anim_Siren.Siren_1st`, matching `AnimTree_PlayerHands`'s `WeaponAction` special-move blend).
   - Retained procedural 2-bone analytical IK strictly as fallback when no native `.upk` clips are loaded (e.g. synthetic tests).
   - Added `native_weapon_bone_alignment()` (`[0, 0, 0]` offset, `+90°` yaw mapping BL2's `-Y` barrel forward onto `R_Weapon_Bone`'s `+X`) used when `ArmsLayer::has_native_clips()` is true, because natively decoded `R_Weapon_Bone` poses already sit at BL2's exact weapon mount origin in `Camera` bone space.
   - Logs startup confirmation: `arms: native AnimSequence clips loaded (9 sets, 232 sequences, Phase_Lock_Lift=true)`.

2. **Live GPU `Master_Gun` shading + tangent-space normal maps wired into `viewmodel.rs` (`crates/ow-host/src/viewmodel.rs`):**
   - Removed the downscaled 512px CPU paint bake (`bake_master_gun_diffuse`) and replaced `WeaponVisualSlot::materials` with `Vec<SkinnedMaterialSpec>` uploaded via `SkinnedMesh::new_with_specs`.
   - `build_skinned_material_spec` / `compose_skinned_material_spec` now pass full `MasterGunGpuParams` (setting per-family `detail_channel`: R=0 for AR/Launcher, G=1 for Shotgun/SMG, B=2 for Pistol/Sniper), full-res `p_Diffuse` detail atlas, `p_Masks` stacked light/zone map, `p_Pattern` camo texture, and `p_NormalScopesEmissive` / `resolved.normal_texture` tangent-space normal maps directly to the live WGSL shader, plus `resolved.normal_texture` for Maya's `Hands_Siren` arms.
   - All 4 starter rolled weapons now resolve `100%` of diffuse and normal map slots (`Vladof Pistol 2/2`, `Dahl SMG 1/1`, `Jakobs AR 1/1`, `Tediore Shotgun 1/1`).

3. **Live Maya VM `ExpLevel` (`LV 01`) & Off-mode `PlayerSkillTree` natives wired into HUD and `GameplayWorld` (`crates/ow-host/src/sim.rs`, `crates/ow-host/src/play/world_sync.rs`, `crates/ow-host/src/hud_movie.rs`):**
   - Added `pub exp_level: Option<i32>` (default `None`) to `HudSnapshot`.
   - Added read-only `read_player_exp_level` in `GameplayWorld::build_hud_snapshot` (`ParityMode::Off` only), reading `WillowPlayerReplicationInfo.ExpLevel` across `Int`/`IntAttribute`/`Byte`/`ByteAttribute`/`Float`/`FloatAttribute` with finite/range checks.
   - Updated `Bl2HudState::from_play_snapshots` and `Bl2HudState::from_snapshots` to stream `hud.exp_level` clamped `>= 1` into `Bl2HudState::level`, falling back to `PLAY_FALLBACK_LEVEL` (`8`) only when `exp_level` is `None`.
   - Registered `ow_skills::tree::Pack` keep-existing inside `GameplayWorld::new`'s `register_gameplay_presentation_natives` (`ParityMode::Off` only), binding `PlayerSkillTree.GetSkillState` (and sibling Off-mode skill-tree query natives) cleanly without touching `crates/ow-skills/`. This eliminated the prior `[phaselock_cast]` stop on Sanctuary (`stops 0` during live Phaselock cast).

### Verification and status

All visual, animation-blending, additive-recoil, bone-alignment, `Master_Gun` GPU shading, normal-map, comic-ink, and HUD-mapping rules remain **UNVERIFIED** in the running game (no real-game `bl-sdk` session was run on this lane; `AGENTS.md` rule 7).

- **Automated builds & tests (Windows, Temurin JDK 21, `$env:CARGO_PROFILE_DEV_DEBUG = '0'`, `--locked -j 8`):**
  - `cargo build --workspace --locked -j 8`: exited 0 (`0 warnings`).
  - `cargo build --release -p ow-host --locked -j 8`: exited 0 (`0 warnings`).
  - `cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,531 passed; 0 failed; 72 ignored` across `48` suites (including new synthetic unit tests in `viewmodel::tests`, `hud_movie::tests`, and `play::sync_tests`).
  - `cargo test -p ow-host --locked -j 8 --lib -- --ignored --test-threads=1 anim::gpu vfx::tests hud_movie::tests render::tests`: `16 passed; 0 failed` (`0` `wgpu` validation errors).
  - `python tests/crate_edges_test.py`: `20/20 OK`.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD` and `python tools/decisions_index.py --root . --check --baseline origin/main --at HEAD`: verified after commit.
- **Installed-game runtime checks (release `ow-host.exe`, `C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2`):**
  - `--walk`: `PASS (fell through: false, stuck: false); travelled 3562.2 uu ... ticks 1050, digest fd6551c9598c8ec7`.
  - Headless `--slice-gate`: `links ok 14/14 (notyet 0, error 0)`, `step share X = 14.000/14 = 100.0%`.
  - Headless Sanctuary `--play-script` (`wait 0.4`, `phaselock 0.5`, `slot 4 0.5`, `fire 0.15`, `slot 2 0.5`, `fire 0.15`): `132 ticks asked, 132 completed, TimeSeconds 2.199999, 12 pawns, play world halted: no, phaselocks 1, stops 0`.
- **Visual validation (release `ow-host.exe --map Sanctuary --play --size 1280x720`, NVIDIA GeForce RTX 5070 Ti Vulkan, inspected via `read_file`; temporary scripts/PNGs removed before commit):**
  - **Pistol + Phaselock cast:** confirmed native `9` sets / `232` sequences (`procedural_pose=false`), normal-mapped `Vladof Resolute Dart` (`2/2` diffuse, `2/2` normal), full-pose Maya `Phase_Lock_Lift` tattooed left Siren hand lifted in foreground, glowing 3D Phaselock vortex with counter-rotating rings, comic ink outlines, live `90` health, live `LV 01`, gold flame Siren emblem, `0` stops.
  - **Shotgun switch + fire:** confirmed real native Shotgun two-handed grip (`Tediore Top-notch Octo`, `1/1` diffuse, `1/1` normal), live GPU `Master_Gun` turquoise/copper paint + normal bevels + ink outlines, circular Shotgun crosshair, `4 / 80` ammo, live `LV 01` + `90` health, `0` stops.
  - **SMG switch + fire:** confirmed real native SMG hands pose (`Dahl Smooth SMG`, `1/1` diffuse, `1/1` normal), live GPU `Master_Gun` digital desert camo `p_Pattern` tiling + normal maps + ink outlines, `26 / 360` ammo, live `LV 01` + `90` health, `0` stops.
- **Real-game parity:** not run (`UNVERIFIED` in the running game).

### Sensitive files touched

None (`Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `rust-toolchain.toml`, `crates/ow-container/`, `crates/ow-package/`, and `src/` were untouched).
