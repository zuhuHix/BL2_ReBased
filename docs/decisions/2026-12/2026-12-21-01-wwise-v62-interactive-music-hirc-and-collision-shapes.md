## 2026-12-21: Wave G1-2 — Wwise v62 Interactive Music HIRC (`0x0A`–`0x0D`), Collision Core & Kismet Opening Unblock

AI-assisted (Antigravity / Gemini 4 Neon)

## Context

Five root causes blocked authentic zone music, dynamic collision, surface footsteps, spatial ambient emitters, and the `Glacial_Dynamic.upk` `ClaptrapIntro` opening sequence:

1. **Silent interactive music (`P0-D2`):** `crates/ow-assets/src/wwise.rs` parsed only HIRC `0x02`–`0x09` and dropped `CAkMusicSegment` (`0x0A`), `CAkMusicTrack` (`0x0B`), `CAkMusicSwitchCntr` (`0x0C`), and `CAkMusicRanSeqCntr` (`0x0D`), causing `Ak_Play_Music_Act1_Glacial` and every BL2 zone interactive music event to resolve zero sources.
2. **Stalled `ClaptrapIntro` opening & camera fade (`P0-A1`):** `crates/ow-host/src/world/kismet_runtime.rs` left `Engine.SeqAct_StreamInTextures`, `Engine.SeqCond_IsPIE`, and `Engine.SeqAct_DisplayTrainingMessage` unhandled, halting `Glacial_Dynamic.ClaptrapIntro` before `TriggerDialog_1`, `SeqAct_CameraFade_2`, and `SeqAct_Interp_1`; `exec_camera_fade` did not decode `FadeAlpha` (`Vector2D`) or preserve seeded white fade color on fade-out.
3. **Collision shape refusals, dynamic volumes & moving brushes (`P0-D8` + `P1-D16`):** `RB_BodySetup` refused `SphereElems`/`SphylElems` bodies, `movement/level.rs` dropped refused bodies without per-polygon fallback, `DynamicBlockingVolume` actors were dropped instead of indexed for Kismet toggling, and `LevelCollision` lacked per-source rigid transforms for moving doors/Matinee actors.
4. **Missing floor surface attribution (`P1-D12`):** `Mover` did not record the grounded floor `Brush::source` tag for per-surface footstep/decal classification.
5. **Missing 3D ambient sound extraction (`P1-D14`):** `Scene` lacked an extractor for `AkAudio.AkAmbientSound` placements from `*_Audio` sublevels.

## Decision

Implement all five fixes cleanly and map-agnostically with zero new third-party dependencies and zero edits to `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `THIRD_PARTY.md`, `LICENSE`, `crates/ow-container/`, `crates/ow-package/`, or `src/`:

1. **Wwise Bank v62 Interactive Music HIRC (`crates/ow-assets/src/wwise.rs`):**
   - Add strict, bounds-checked, exact-end-of-body v62 parsers `parse_music_segment_v62` (`0x0A`), `parse_music_track_v62` (`0x0B`), `parse_music_switch_container_v62` (`0x0C`), and `parse_music_ran_seq_container_v62` (`0x0D`), including variable-length `StateChunk` state groups in `NodeBaseParams`, `StreamType != 1` offset/size fields and conditional `numSubTrack` (`numPlaylistItem > 0`) in `MusicTrack`, 23-byte `AkMeterInfo` + 24-byte stingers, 79-byte v62 `AkMusicTransitionRule`, and 26-byte `AkMusicRanSeqPlaylistItem`.
   - Walk `MusicSwitchCntr` -> `MusicRanSeqCntr` -> `MusicSegment` -> `MusicTrack` inside `WwiseBank::collect_leaf_sounds` with existing cycle/depth guards and switch/state selection (`Music_States` `0x64c58dfb`, `Music_Combat` `0xeb239e75`, default exploration state `0xc2f9e7e1`).
2. **Collision Core & Floor Source (`crates/ow-assets/src/collision.rs`, `movement/level.rs`, `movement/mover.rs`):**
   - Preserve H4's `read_body_setup` refusal contract while adding `read_body_setup_all_shapes` and `decode_aggregate_all_shapes` supporting `SphereElems` and `SphylElems` (strict `rigid_rows` + positive radius checks, conservative convex polyhedral hulls) and `transform_brush` (exact inverse-transpose plane transformation + AABB/bevel recomputation).
   - In `movement/level.rs` (`per_poly_fallback` / `full_play`), decode all 4 shapes, fall back to `append_mesh_per_poly` when `BodyState::Refused` still occurs, ingest `DynamicBlockingVolume` / `WillowDynamicBlockingVolume` actors tagged in `LevelCollision::dynamic_blocking_volume_sources` (honoring initial enabled/blocking flags), and add per-source rigid transforms (`set_source_transform`, `clear_source_transform`, `trace`, `with_applied_source_transforms`).
   - In `movement/mover.rs`, expose `Mover::ground_source` (`Option<u32>`) updated on every grounded floor contact (`fall_move`, `find_floor`, `step_up`) and cleared when airborne.
3. **`AkAmbientSound` Extraction & Kismet Opening Unblock (`crates/ow-assets/src/scene.rs`, `crates/ow-host/src/world/kismet_runtime.rs`, `crates/ow-host/src/world.rs`):**
   - Add bounded `Scene::extract_ambient_sound_placements` (`MAX_AMBIENT_SOUND_PLACEMENTS = 4096`) decoding `Location`/`ActorPose`, `PlayEvent`/`StopEvent`, `Radius` (actor, `DrawSphereComponent`, `AkComponent`, `CylinderComponent`, or `AkEvent.MaxAttenuationRadius`), and `bAutoPlay`.
   - Handle `Engine.SeqAct_StreamInTextures`, `Engine.SeqCond_IsPIE`, `Engine.SeqAct_DisplayTrainingMessage`, and `Engine.SeqAct_ChangeCollision` / `SeqAct_Toggle` (`DynamicBlockingVolume`) in `KismetRuntime`; fix `exec_camera_fade` to honor non-zero `FadeAlpha` (`Vector2D`) while falling back to `prev_fade.alpha` -> `FadeOpacity` and inheriting seeded fade color on fade-out; expose `fire_touch_event`, `fire_untouch_event`, `fire_used_event`, `toggle_dynamic_blocking_volume`, and `apply_kismet_collision_toggles` in `ow_host::world`.

## Verified vs `UNVERIFIED`

- **Verified by structural oracles on installed BL2 packages & automated tests:**
  - Wwise bank v62 interactive music parsers match **691 / 691** objects across all 34 installed base + DLC `*Audio_Banks*.pck` archives with 0 failures and exact end-of-body agreement (`205/205` `0x0A`, `199/199` `0x0B`, `78/78` `0x0C`, `209/209` `0x0D`; base `Audio_Banks.pck`: `79` `0x0A`, `76` `0x0B`, `33` `0x0C`, `83` `0x0D`), and `Ak_Play_Music_Act1_Glacial` resolves valid stereo 48 kHz `.wem` streams in `Audio_Streaming.pck` for both default exploration (`0x0c6155b3`, 3,632,204 bytes) and `Music_Combat` (`0x1f0f5569`, 2,680,502 bytes).
  - `Glacial_Audio.upk` `Scene::extract_ambient_sound_placements` extracts 12/12 `AkAmbientSound` emitters with resolved `PlayEvent` and finite positive `Radius` (2,500–8,000 uu).
  - `Glacial_P` / `Glacial_Dynamic.upk` `ClaptrapIntro` advances naturally past `SeqAct_StreamInTextures_0` without manual op kicking and emits `SeqAct_CameraFade_2` (`1.0 -> 0.0` over `5.0 s`, white `[1.0, 1.0, 1.0]`), `GearboxSeqAct_TriggerDialog_1` (`Ak_Play_VO_Ep2_Pt1_01a_live_Claptrap`, `short_id = 20727977` after its cooked `9.0 s` `ActivateDelay`), and `SeqAct_Interp_1` Matinee activations (`0` unhandled classes, `0` errors).
- **`UNVERIFIED` against the running `Borderlands2.exe`:**
  - Exact interactive music transition/stinger/random-playlist selection rules and the name string of default exploration state ID `0xc2f9e7e1`.
  - Capsule Z-axis convention (`axes[2]`, `length` between hemisphere centers; decision `2026-10-21-02`), polyhedral sphere/capsule collision approximation, per-source rigid-transform sweep behavior, `DynamicBlockingVolume` Kismet toggling, `Mover::ground_source` surface mapping, `AkAmbientSound` `bAutoPlay` default, and live Kismet/camera-fade/training-message semantics.
