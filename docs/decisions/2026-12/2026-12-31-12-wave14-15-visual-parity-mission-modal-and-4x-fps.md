## 2026-12-31: Wave 14-15 Visual Parity, Mission Turn-In Modal, Boss Bar Gating, and 4x FPS / iGPU Fast-Mode Optimization

AI-assisted (Antigravity / Gemini 4 Neon).

### Context

Live gameplay testing on `zuhu-laptop` (13th Gen Intel Core i5-1345U 15W SoC, Intel Iris Xe 80-EU iGPU on ANV Vulkan, `1920x1200@60Hz`) and visual comparison against real Borderlands 2 `ORACLE-LIVE-3` / `ORACLE-LIVE-2` captures surfaced five concrete gaps:

1. **Main menu & gameplay sluggishness on integrated GPUs**: Menumap p95 hit `42.8 ms` (`max 110.2 ms`) because `HostUserOptions::default()` (`ssao_enabled: true`, `bloom_enabled: true`, `shadow_quality: High`) unconditionally overwrote `PostProcessPass::set_integrated_gpu_profile(true)`, while full `2048x2048` directional shadows re-rendered every frame, `AutoVsync` quantized any frame over `16.67 ms` down to `30 FPS`, `fs_main` hoisted 25 texture fetches per fragment, HUD marker/boss-bar sync invalidated `hud_cache` every frame, and `HUD_WARP_COMPOSITOR_SHADER` ran an `O(N^2)` loop.
2. **Missing padlocked steel door under the Sanctuary Hostel sign (`ref_05`)**: `WillowPopulationOpportunityPoint_8` -> `InteractiveObj_CrazyEarl_BlackMarket.SkeletalMeshComponent_195` (`prop_doors.Meshes.Skel_DoorSlider` at local translation `(-85.5, 0, 0)`) was omitted because `ShopKind::BlackMarket` assumed static geometry provided the door.
3. **`Glacial_P` (`ref_01`) dim left glacier face and lifted blue shadows**: `sm3_runtime.rs` bound `TimeOfDayLightColor` to `lightmap_tint` with `w = 1.0` instead of normalized directional sun RGB + peak brightness, starving `Mat_Glacier` / `Mat_GlacierLightEmissive`, while `RAW_SKYLIGHT_IRRADIANCE_SCALE = 0.55` lifted shadowed wreckage (`ComShipRib`) and reduced shadow contrast across `ref_01..04`.
4. **Loading-screen 3D weapon framing**: `anim_time_sec` pre-ticked during async weapon preparation, spawning pistols viewed from behind the grip, small inside an isotropic bounding sphere, and dead-center instead of broadside 3/4 in the open center-left pocket.
5. **Mission Complete (`UI_Mission.MissionInterface`) blank/stuck modal and premature Knuckle Dragger boss bar**:
   - `Bl2MissionTurnInDriver` omitted `tweenEnd(true)` on `missions` and `reward`, allowing `gfx.motion.Tween.tweenFrom` (`_alpha: 0`, `_xscale: 2`, `_yscale: 2`) to freeze invisible and self-poison on re-entry into Frame 2 (`"intro"`).
   - `PlayDrawer::encode_mission_turn_in_modal` loaded `UI_Mission.MissionInterface` into `WindowedUiLayer::player` without registering its `MovieHandle` in `WindowedUiLayer`'s modal-exclusion list, causing `encode_with_bl2_ui` to keep compositing `MISSION COMPLETE!` over live gameplay forever after dismissal.
   - `PlayWorld::sync_and_step_boss_health_bars` emitted bars for every alive boss anywhere on the map without EyeRip cutscene suppression, distance (`<= 2800 uu`), or LOS/damage checks, showing `LV 1 KNUCKLE DRAGGER` indoors inside Claptrap's Place.

### Decision

- **iGPU Fast Mode & Rendering/UI 4x FPS**:
  - Added `HostUserOptions::for_device_type(device_type)` (preserving `Default` bit-identically) and `graphics_options_overridden` gating in `PlayDrawer` so untouched defaults do not clobber `IntegratedGpu` fast mode while explicit Options toggles still apply.
  - Preferred `wgpu::PresentMode::Mailbox` when `vsync == true` and supported (`gpu.rs`).
  - Reduced iGPU directional shadow map size to `1024x1024`, skipped static Pass-0 shadow redraws when `shadow_vp` is unchanged and no dynamic casters exist, added terrain shadow frustum culling and per-chunk active-layer masks + light sphere culling, and added `StoryActorLayer` bounding-sphere frustum culling.
  - Split `fs_sky` and `fs_opaque_basic` out of monolithic `fs_main` (with `max(..., 1e-6)` `pow()` guards), pre-compiled `CompiledSm3ParamPlan` constant packing with visible-only uniform updates and bound-pointer dedup, gated Pass-5 `SceneColorCopy` on visible scene-copy batches, coalesced contiguous blended draws, and reused `LoadedRerezMaya` skinning palette buffers.
  - Added dirty/clear tracking and quantized updates for HUD world markers and boss bars, routed motion updates through the 30 Hz `HudCadence` without unconditional `hud_cache.invalidate()`, merged `encode_front_end` / `encode_pause` into single scissored passes, removed the `O(N^2)` loop in `HUD_WARP_COMPOSITOR_SHADER` via a precomputed 4-bit sibling mask, capped `recommended_ui_render_size` at `1x` native for `is_integrated_gpu || viewport_h >= 1080`, added dirty/settle caching to `LoadCharacterMovieStage`, and reduced crepuscular light shafts from 16 to 10 golden-ratio jittered taps with early-out.
- **Visual Parity (`ref_01`, `ref_05`, Loading Screen)**:
  - Added `SanctuarySkeletalPropKind::BlackMarketDoor` in `sanctuary_pillar.rs`, dynamically extracting Crazy Earl's padlocked `Skel_DoorSlider` placement, mesh, materials, and collision brushes from `Sanctuary_Dynamic.upk`.
  - Packed `TimeOfDayLightColor` from normalized directional sun RGB + peak brightness in `sm3_runtime.rs`, and calibrated `RAW_SKYLIGHT_IRRADIANCE_SCALE` from `0.55` to `0.35` in `render/types.rs`.
  - Anchored loading-screen 3D weapon rotation to weapon-local `anim_origin_sec`, bounded broadside 3/4 sway (`112 deg +/- 26 deg`), framed against exact projected AABB extents, and shifted placement into the center-left hero pocket.
- **Mission Turn-In Modal & Boss Bar Gating**:
  - Added `Bl2MissionTurnInDriver::finish_clip_tween` (`tweenEnd(true)` + full opacity/scale/authored-position restore), `missions.reward_weap.gotoAndStop`, `ToggleCreditsSpinner`, credit-spinner settle ticks, BL2 6-degree `Menu3dTilt` compositing, `angel_vog_pass` suppression, and `.take()` guard before `ui.player().is_some()`.
  - Registered `mission_turn_in_movie` on `WindowedUiLayer` so `encode_with_bl2_ui` never composites a dismissed modal over live gameplay.
  - Gated `PlayWorld::sync_and_step_boss_health_bars` on EyeRip cutscene suppression, `BOSS_ENEMY_MAX_DIST_UU` (`2800 uu`), and LOS / recent-damage / damaged state.

### Verification Status

- **Observed / Confirmed from cooked packages or prior real-game captures**:
  - `WillowPopulationOpportunityPoint_8` -> `InteractiveObj_CrazyEarl_BlackMarket.SkeletalMeshComponent_195` (`Skel_DoorSlider`, `Translation = (-85.5, 0, 0)`) verified directly in `Sanctuary_Dynamic.upk` and visually matched against `ref_05_final.png`.
  - `UI_Mission.MissionInterface` Frame 2/6/14 `tweenFrom` bytecode and authored `missions`/`reward` positions verified directly from extracted SWF tags; rendered Page 1 (`ow_mission_turnin_review.png`) and Page 2 (`ow_mission_turnin_reward.png`) verified via headless wgpu Ruffle capture against `ORACLE-LIVE-2` `ref_mission_turnin.png` / `ref_mission_turnin_reward.png`. Known Ruffle 0.7.1 limitation remains: 2-hop nested `ImportAssets2` inside `SharedWillowMission.swf` (`value clip`, `inventory - cell`, `item card`) are not resolved by Ruffle 0.7.1 without symbol inlining.
- **UNVERIFIED (host calibrations / performance tuning)**:
  - `RAW_SKYLIGHT_IRRADIANCE_SCALE = 0.35`, iGPU fast-mode defaults (`1024x1024` shadow map, `1x` native UI at `>= 1080p`, 10-tap light shafts), loading-screen 3D weapon sway/framing constants, and boss-bar LOS/distance gating are host-side calibrations verified on `ow-host` suites (`ORACLE-LIVE-3`, `loading_screen_parity_e2e`, `sm3_wgsl_real_install`, `wave_mid_e2e`) and live `zuhu-laptop` profiling rather than fresh real-game hooks.
