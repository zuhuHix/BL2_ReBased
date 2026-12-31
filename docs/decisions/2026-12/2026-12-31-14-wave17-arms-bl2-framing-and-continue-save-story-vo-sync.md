## 2026-12-31: Wave 17 Maya First-Person Arms BL2 Framing & Unified Continue Save/Story/Kismet/Checkpoint/Spatial-VO Sync

AI-assisted (Antigravity / Gemini 4 Neon).

### Context

Live playtesting of Wave 16 (`020c7a26e`) on `zuhu-laptop` surfaced two deeper architectural defects:

1. **Maya left shoulder (`L_Upperarm`) intruding into the bottom-left viewport & oversized sideways Dahl pistol during reload**:
   - `PlayWorld::step_live_gun_feel_and_viewmodel` (`crates/ow-host/src/play/combat.rs`) unconditionally layered Wave 14 procedural `WeaponDrawState`, `evaluate_sprint_tilt_pose`, and `evaluate_reload_cadence_pose` (including `pos = [-1.20, -2.05, -6.45]`, `pitch = -0.32 rad`, `yaw = -0.14 rad`, and unclamped `roll = +0.40 rad`) into `Snapshot::weapon_feel_offset` even when `native_arms_active()` was true.
   - `RELOAD_FRAMING_LIFT` (`+2.0 uu` fwd, `+4.8 uu` up) shifted `Hands_Siren` `+172 px` upward during reload, while per-frame `rigid_inverse(pose.model[Camera])` and `R_Weapon_Bone`-pivoted rotation (`~44 uu` ahead of `L_Upperarm`) levered Maya's blue left deltoid cap to `y = 406.22 px` (`314 px` above the bottom edge on `1280x720`).
   - `draw_world.rs` also narrowed foreground FOV by `0.78x` in ADS (contradicting `local/realgame/oracle_v1/weapon_ads_rig.json` constant `GetFOVAngleForeground = 45.0 deg`), and `viewmodel_projection_matrix_hfov` hardcoded a `9/16` aspect ratio (zooming weapons ~10% wider on `16:10` displays).
2. **`Continue` save-reload split-brain desync & phantom non-spatial Claptrap VO across all four first-hour maps (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`)**:
   - `prepare_windowed_play_map` (`crates/ow-host/src/main.rs`) never called `FastTravelStationsState::resolve_arrival_spawn(...)` on `Continue`, and walking past Fast Travel / `ResurrectCheckpoint` stations never updated `last_travel_station` / `campaign.last_spawn_tag`, spawning progressed `Glacial_P` (`BLINDSIDED: Follow Claptrap`) saves outside at `WillowCoopPlayerStart_1` while Claptrap was placed ~7,000 uu away inside Claptrap's Place.
   - `ow-world-bringup` (`build_installed_gameplay`) never received the loaded save, booting `WorldMissionBridge` and `KismetRuntime` fresh at `t = 0` so `SeqEvent_LevelStartup` and snowfield `SeqEvent_Touch` streamed brand-new-game Kismet/Matinee VO and door/population commands into the continued session.
   - `import_host_save()` ran before lazy `early_campaign` initialization, skipping `sanitize_active_campaign_for_reload()`; `emitted_one_shot_vo_events` only pre-populated one intro line; and `DialogLineRequest` had no speaker/position/distance fields so `VoiceOverBus` played every `!is_echo` in-person line at 100% 2D stereo center volume with subtitles regardless of distance or speaker presence.

### Decision

- **Maya arms & viewmodel framing (BL2-truth alignment)**:
  - Gated Wave 14 procedural `draw`/`sprint_tilt`/`reload_cadence` pose offsets off in `crates/ow-host/src/play/combat.rs` when `weapon_feel.native_arms_active()` is true (keeping Wave 14 state ticking for telemetry).
  - Zeroed `RELOAD_FRAMING_LIFT` on native arms, anchored weapon-equipped native `Hands_Siren` to static `rigid_inverse(bind_model[Camera]) + PlayerViewOffset` (eliminating per-frame animated `Camera`-bone counter-rotation while matching `sprint_viewmodel_truth.json` to `<= 0.02 uu`), disabled hipfire `R_Weapon_Bone`-pivoted straightening, moved non-ADS clamped `feel_rot` pivot to camera origin, fixed aspect-accurate `viewmodel_projection_matrix_hfov`, and removed the `0.78x` ADS foreground FOV shrink (`crates/ow-host/src/anim/arms.rs`, `play/drawer/draw_world.rs`, `viewmodel.rs`).
- **Unified `Continue` save/story/Kismet/checkpoint/spatial-VO synchronization**:
  - Added live Fast Travel / `ResurrectCheckpoint` proximity tracking (`play/world_impl_a.rs`, `play/simulation.rs`), upgraded progressed `Glacial_P` saves to `GlacialIgloo` (`play/menus.rs`, `early_campaign/`), and resolved progressed `Continue` spawns via `FastTravelStationsState::resolve_arrival_spawn(...)` with primary-station fallback (`main.rs`), syncing the exact resolved spawn into `GameplayWorld`.
  - Wired `build_installed_gameplay_with_hydration` (`main.rs` -> `play/world_sync.rs`) to hydrate `WorldMissionBridge` (`world/mission_bridge.rs`) and `KismetRuntime::set_mid_chapter_reload` (`world/kismet_runtime.rs`) before tick 1, suppressing fresh-entry `LevelStartup` cinematic/dialog/fade/input replays on mid-chapter reload while preserving active-mission observers and triggers.
  - Invoked `sanitize_active_campaign_for_reload()` inside `rebuild_early_campaign_for_current_map()`, monotonically pre-populated `emitted_one_shot_vo_events` across Chapters 1-4, replaced the 3-line Act 1 filter with general 4-map stage-aware Kismet/Matinee dialog, door, and defeated-boss guards (`early_campaign/controller.rs`, `play/world_impl_b.rs`), and waited for player proximity (`<= 1200 uu`) before starting Blind Claptrap's `ToDoggyDoor` exit route.
  - Extended `DialogLineRequest` / `VoiceOverBus` / `AudioMixer` (`audio.rs`, `play/drawer/impl_drawer.rs`) with `speaker_actor_id`, `source_position_uu`, and `max_audible_distance_uu` (`2_200 uu` default for `!is_echo`): absent or out-of-range in-person speakers suppress both audio and subtitles, audible `!is_echo` lines spatialize in 3D via `compute_spatial_3d`, and `is_echo: true` stays 2D full-gain radio.

### Verification Status

- **Observed / Confirmed against installed packages & recorded real-game captures**:
  - Real-install `Hands_Siren` 7-clip skinned-vertex sweep (`real_install_hands_siren_shoulder_vertices_stay_offscreen_across_all_clips`) verified `Reload_Dahl` worst `L_Upperarm` vertex moved from `406.22 px` (`314 px` on-screen) to `753.86 px` (`100%` off-screen across all 69 frames), with `Idle`/`Sprint`/`Draw`/`Phase_Lock_Lift` `L_Upperarm` 100% off-screen and all 6 weapon families keeping ADS sights `< 0.3 px` from screen center.
  - Station spawn behavior aligns with `docs/verification/NATIVE_SAVE_LOAD.md` (`LastVisitedTeleporter` / `InitializeWorldMissionState`).
- **UNVERIFIED (host calibrations / engine runtime heuristics)**:
  - Wave 14 native-arms gating, camera-origin non-ADS feel clamps, mid-chapter `KismetRuntime` `LevelStartup` gating, `2_200 uu` default in-person VO cutoff / `250 uu` inner radius, and `1_200 uu` Blind Claptrap resume proximity wait are host-side calibrations verified via unit/E2E suites rather than fresh live `Borderlands2.exe` hooks.
