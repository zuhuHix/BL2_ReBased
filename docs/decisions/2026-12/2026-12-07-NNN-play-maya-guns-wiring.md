## 2026-12-07: Playable Maya native arms, 4-slot 3D Gestalt weapons, shooting, Phaselock, VFX, and HUD in `ow-host --play` (G4-PLAY-MAYA-GUNS-WIRING)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `G4-PLAY-MAYA-GUNS-WIRING` (Track G Wave 2 on `origin/main`
`3fd0b7c33b3d962c5651d8735f4f76f7a387ead6`).

### Scope

Wires all three landed Track G Wave 1 modules — `G1` (`ow_assets::skeletal_lods` + `ow_assets::gestalt_mesh`), `G2`
(`ow_host::anim::gpu::SkinnedMesh` textured/shared-depth/bone-attachment + `ow_host::vfx`), and `G3`
(`ow_host::loadout`) — directly into `ow-host --play` so launching `ow-host --game <install> --map Sanctuary --play`
with zero `--arms` or `--weapon` flags automatically equips Maya with her natively decoded textured first-person
arms, a 4-slot rolled Borderlands 2 weapon loadout rendered as real 3D Gestalt meshes, live firing/switching/reloading,
Phaselock (`F`), glowing 3D VFX, and a compact first-person HUD.

Owned files touched in `crates/ow-host/` and `docs/decisions/` only:
- `crates/ow-host/src/viewmodel.rs` and `crates/ow-host/src/viewmodel/tests.rs` (new)
- `crates/ow-host/src/weapon.rs` (`WeaponEvaluator` shared `DefStore`/`World` startup perf optimization; `Gun::sync_ammo_in_clip`)
- `crates/ow-host/src/loadout.rs` (reuse one `WeaponEvaluator` across all 4 starter slots)
- `crates/ow-host/src/material.rs` (`MaterialLibrary::resolve_skinned_material` and `SkinnedMaterialResolved` with strict `Common_Textures.Stub.*` exclusion and safe emissive zeroing)
- `crates/ow-host/src/anim/tree/data.rs` (`TreeDef::empty`)
- `crates/ow-host/src/anim/arms.rs` (procedural native pose mode, per-section textures via `attach_with_queue`, `WeaponFeel` camera-space offset, `depth_texture_view`, and `weapon_attachment`)
- `crates/ow-host/src/sim.rs` (`PlayActions` slot switching, `ShotVfxEvent`, `LoadoutHudView`, `Snapshot` viewmodel/VFX/HUD fields)
- `crates/ow-host/src/play/script.rs` (backwards-compatible `slot <1-4>` and `fire` directives)
- `crates/ow-host/src/play/world_sync.rs` (`GameplayStepRequest::swap_gun`, `GameplayStepReply::pellet_impacts` and `reload_progress`)
- `crates/ow-host/src/overlay.rs` (`rects_first_person` omitting the legacy grey placeholder gun box when 3D viewmodels are drawn, 5x7 bitmap pixel font, alpha-blended compact bottom-right loadout/ammo/Phaselock HUD)
- `crates/ow-host/src/play.rs` (`ActionBridge` + `InputCollector` `1`–`4` keys and mouse wheel, `PlayWorld::with_loadout` with multi-pellet `step_combat`, `WeaponFeel`, and `PhaselockPlayState`, `PlayDrawer` wiring `LoadoutVisuals`, `VfxRenderer`, and shared first-person depth)
- `crates/ow-host/src/play/sync_tests.rs` (synthetic G4 integration test)
- `crates/ow-host/src/lib.rs` (`pub mod viewmodel;`)
- `crates/ow-host/src/slice_gate/windowed.rs` (default new `Snapshot` fields)
- `crates/ow-host/src/main.rs` (zero-flag starter loadout roll, native Maya arms decode, 3D Gestalt weapon assembly, graceful windowed fallback when `Sanctuary_P` VM world bring-up stops on an unbound native)
- `docs/decisions/2026-12/2026-12-07-NNN-play-maya-guns-wiring.md` (this record)

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`,
`crates/ow-package/`, `src/`, or `.github/assets/BL2_ReEngine-logo-512.png`.

### What changed

- **Native Maya first-person arms (`viewmodel::load_native_maya_arms`, `anim::arms::Arms::from_native_procedural`):**
  - Decodes `Char_Siren.Hands_Siren` (`SkeletalMesh`, filtered by class so `Phat_Hands_Siren` is excluded) directly
    from installed `GD_Siren_Streaming_SF.upk` via `ow_assets::skeletal_lods::lod0_to_skeletal_mesh`, and resolves its
    diffuse and normal textures (`Char_Siren.Mati_Siren_Hands` -> `SirenHands_Dif`, `SirenHands_Nrm`), excluding
    `Common_Textures.Stub.*` and keeping emissive zeroed unless an actual non-stub emissive texture exists.
  - Because `ow-assets` does not yet have a native `AnimSequence` decoder (only UModel `.psa`), zero-flag native mode
    drives Maya's arms with a clean-room 2-bone analytical IK procedural pose (`evaluate_procedural_arms_pose`,
    **UNVERIFIED**) with per-weapon-family two-handed stances, subtle breathing, fire kick, reload motion, and a Siren
    left-hand Phaselock cast gesture. Passing `--arms DIR` continues to load UModel `.psk`/`.psa` clips via
    `AnimTree_PlayerHands` and now also attaches Maya's resolved textures.
- **4-slot rolled loadout & 3D Gestalt weapon assembly (`viewmodel::load_loadout_visuals`, `WeaponEvaluator`):**
  - `WeaponEvaluator` opens one shared `DefStore`/`World`/`AttributeSystem` across all 4 starter weapon evaluations in
    `roll_starter_loadout_with_report` (cutting startup roll overhead vs opening 4 separate stores).
  - For every slot, `assemble_slot_visual` invokes `ow_assets::gestalt_mesh::assemble_gestalt_weapon`, automatically
    handling cross-package `GestaltMeshError::ExternalSkeletalMesh` via `DefStore::find` + cached
    `lod0_to_skeletal_mesh` + `filter_gestalt_mesh`.
  - Material slot 0 (and any `"None"` slot on the shared Gestalt mesh) is overridden with `slot.skin_material_path`.
    `Master_Gun` materials are CPU-baked in clean room (`bake_master_gun_diffuse`, **UNVERIFIED**, applying
    `tools/weapon_paint_model.py`'s `p_Masks` stacked highlight/shadow + RGB zone mask, `p_DColor` + zone
    `Midtone`/`Hilight`/`Shadow` blends, `p_Diffuse` detail channel, and `0.45` diffuse scaling with a hue-preserving
    shoulder) and uploaded via `SkinnedMesh::new_textured`.
- **Rigid bone attachment, shared first-person depth, & weapon feel:**
  - `ArmsLayer::encode` applies `WeaponFeel::local_offset()` in camera space and retains its posed skeleton and
    placement so `ArmsLayer::weapon_attachment()` queries `bone_world_affine` on `R_Weapon_Bone` (`Weapon`/`R_Hand`
    fallback).
  - `weapon_bone_local_alignment` applies a proper `+90°` yaw rotation (`det = +1`) mapping Borderlands 2's `-Y`
    weapon barrel axis onto `+X` forward.
  - `PlayDrawer` draws Maya's arms with `SkinnedMesh::draw` (clearing + storing first-person reverse-Z depth) and then
    draws the active 3D Gestalt weapon with `SkinnedMesh::draw_into_depth` using `arms.depth_texture_view()`, so the
    weapon occludes cleanly against Maya's hands without clipping into Sanctuary world geometry.
- **Live switching, shooting, reloading, Phaselock, 3D VFX, & compact HUD:**
  - `1`–`4` keys, mouse scroll wheel (`WindowEvent::MouseWheel`), and extended `--play-script` (`slot <1-4>`, `fire`)
    switch slots, abort in-progress reloads while preserving per-slot magazine ammo, and trigger `WeaponFeel::kick_equip`.
  - Firing (`LMB` / scripted `fire`) runs multi-pellet `Gun::step_combat` (respecting fire interval, clip size,
    pellets, and spread), triggers `ArmsAction::Fire` + `WeaponFeel::kick_fire`, resolves world muzzle position via
    `socket_world_affine` on the assembled weapon's `"Muzzle"` socket (with clean forward fallback), and spawns
    muzzle flash, per-pellet tracers, and surface-normal impact sparks in `VfxState` / `VfxRenderer` inside the main
    scene reverse-Z pass.
  - `F` / scripted `phaselock` runs `PhaselockPlayState::try_cast`, triggers Maya's `ArmsAction::PhaselockCast`, and
    renders a glowing pulsing purple `PhaselockOrb` in 3D world space.
  - `overlay::rects_first_person` removes the legacy grey placeholder gun rectangle whenever 3D viewmodels are drawn
    and renders a subtle center crosshair plus a compact alpha-blended bottom-right HUD bar with rarity accent stripe,
    weapon title/manufacturer/type, clip counter, and Phaselock status.
  - In windowed `--play` mode, if `Sanctuary_P` VM world bring-up stops on an unbound native (currently
    `PlayerController.SetViewTarget`), `main.rs` logs the diagnostic clearly and continues on the scene collision +
    4-slot loadout runtime (**UNVERIFIED** fallback) rather than exiting before opening the window.

### Verification and status

All new host visual, pose, attachment, paint-bake, weapon-feel, Phaselock, HUD, and fallback approximations remain
**UNVERIFIED** in the running game (no `bl-sdk` real-game session was run on this lane).

- **Automated build & unit/GPU tests (Windows, Rust `1.96.0`, base `origin/main` `3fd0b7c33b3d962c5651d8735f4f76f7a387ead6`):**
  - `cargo build --workspace --locked -j 8`: exited 0 (`0 warnings`).
  - `cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,480 passed / 0 failed / 66 ignored` across 48 test
    suites (`ow-host`: `338 passed / 0 failed / 30 ignored`, including `4/4` new `viewmodel::tests` and
    `g4_loadout_switching_firing_phaselock_and_script_directives`).
  - `cargo test -p ow-host --locked -j 8 -- --ignored anim::gpu vfx::tests bsp_draw::tests terrain_draw::tests ui::tests render::tests`:
    `16 passed / 0 failed` (`1.99 s`).
  - `python tests/crate_edges_test.py`: `20/20 OK`.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: verified post-commit (`0 error(s), 0 warning(s)`).
  - `python tools/decisions_index.py --root . --check --baseline origin/main --at HEAD`: verified post-commit (only
    literal `NNN` warning expected until hub numbering).
- **Visual validation (installed Borderlands 2, Vulkan RTX 5070 Ti, `1280x720`, zero `--arms` / `--weapon` flags):**
  - Captured and visually inspected Sanctuary screenshots across all 4 rolled weapons, live firing VFX, and Phaselock
    cast (`median 16.66 ms` frame time, `499 textures, 0 failed`):
    - Maya native arms (`GD_Siren_Streaming_SF.upk:Char_Siren.Hands_Siren`): `47 bones, 2,204 verts, 3,692 tris, 1 mat (1 diffuse, 1 normal)`.
    - 4/4 rolled starter weapons assembled (`seed 0x534952454e01`, level 8):
      1. `Vladof Resolute Dart` (Pistol, Epic): `3,729 verts, 2,940 tris, 2 sections, 2 mats (2 diffuse, 0 normal), muzzle=true`.
      2. `Dahl Smooth SMG` (SMG, Common): `2,604 verts, 2,044 tris, 1 section, 1 mat (1 diffuse, 0 normal), muzzle=true`.
      3. `Jakobs Filled Scarab` (Assault Rifle, Common): `3,430 verts, 2,856 tris, 1 section, 1 mat (1 diffuse, 0 normal), muzzle=true`.
      4. `Tediore Top-notch Octo` (Shotgun, Rare): `2,504 verts, 2,360 tris, 1 section, 1 mat (1 diffuse, 0 normal), muzzle=true`.
    - Confirmed visually: Maya's tattooed Siren arms and hands render cleanly without blowout, all 4 weapons sit
      forward in her right hand with left-hand support, single-shot and 8-pellet shotgun fire spawn muzzle flashes,
      tracers, and impact sparks from the barrel onto crosshair targets, `F` lifts Maya's open Siren left palm and
      suspends the glowing pulsing purple Phaselock orb, and the bottom-right HUD is crisp with no grey placeholder box.
- **Runtime / gameplay validation (installed Borderlands 2, release `ow-host.exe`):**
  - `ow-host --game <install> --walk`: PASS (exit 0).
  - `ow-host --slice-gate --game <install>` (headless): PASS (`links ok 14/14`, `notyet 0`, `error 0`,
    `step share X = 14.000/14 = 100.0%`, `host ui: 1 movie(s), 14 headless frame(s) stepped, 14 HUD sync update(s)`).
  - Real-game `bl-sdk` parity check: not run.

### Sensitive files touched

None (`Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `rust-toolchain.toml`,
`crates/ow-container/`, `crates/ow-package/`, and `src/` were not modified).
