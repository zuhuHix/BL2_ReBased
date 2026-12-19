## 2026-12-19: Wave 7 Playtest Fixes (Claptrap, Fog, Doors, HUD, Gun, Loot Beams, Audio) & Perf

AI-assisted (Antigravity / Gemini 4 Neon & Gemini Helium)

## Context

Live playtesting on `main` (`4a6130982`) on Intel Iris Xe (`zuhu-laptop`) identified 13 concrete regressions and performance bottlenecks across the Chapter 1 (`Glacial_P`) experience:

1. Claptrap drifted out of view during Act 1 (`IntroDig`) due to un-rebased horizontal root motion (`+198 uu` behind the waking camera).
2. `Glacial_P` blizzard fog density had been attenuated to `0.65x` and near-range sky/fog transitions masked foreground depth.
3. Every `Engine.InterpActor` door on story maps was `[E]`-openable by the player, allowing players to bypass Claptrap and open/close scripted gates.
4. `p1.init` `"health"` HUD bootup subclips (`Sprite 890` / `Sprite 895`) were suppressed by the lower-icon filter, and slow-iGPU Frame 1 stalls could auto-dismiss `p1.init` before advancing past frame 1.
5. Angel's opening ECHO transmission (`VO_EP1_ANGEL_ECHO`) had no portrait in `UI_HUD_EchoPortraits` (the real game plays a proprietary Bink 2 `KB2j` `.bik` movie, `VO_Ep2_Pt1_01_echo_Angel.bik`, which FFmpeg does not decode) and could be preempted or mis-ordered against `VO_EP1_FOLLOW_GO`.
6. Claptrap's `BlindIdle` ranking selected flailing `idle_blind` (87 deg body swings) over calm blind stances (`idle_blind_var3` / `var2` / `var4`), making him appear to dance after the eye-rip cutscene, and his idle look-at swivel still tracked the player while blind.
7. `Ak_Play_Cin_Claptrap_Eye_Stolen` was played spatially from Claptrap's floor position (`~1,762 uu` from `CameraActor_5`), attenuating the eye-rip cutscene audio by `-20.5 dB`.
8. Sprinting and hipfire applied excessive roll tilt, ADS lacked cooked `EyeSocket` centering passthrough and `Sight_Walk_F` blending, and procedural walk-bob remained active during ADS.
9. World loot beams still rendered a floating diamond orb (`SHAPE_LOOT_GEM`), overly thick cylinders, and off-spec consumable colors (e.g. cash not money-green).
10. `+XP` popups rendered inside dark fallback overlay boxes and duplicated `LEVEL UP!` alongside native `HUD.swf`.
11. Opening containers, breaking Bullymong piles, and leveling up caused synchronous main-thread stalls from Wwise OGG/Vorbis decode, `DefStore::open` world-pickup mesh loading, per-frame `PostProcessPass` viewmodel-depth `wgpu::BindGroup` recreation, redundant stationary container/pickup compute skinning, idle Ruffle HUD rasterization, and per-tick closed-inventory map landmark rebuilds.
12. Map startup serialized `DrawPlan` `.tfc`/LZO texture decoding on the main thread, ran `preload_ui_and_meta` sequentially, rebuilt `CollisionWorld` BVHs multiple times for extra props, and ran `CampaignMissionRunner::hydrate_from_cooked` synchronously on the main thread.

## Decision

Land Wave 7 across six disjoint subsystem lanes (`W7-1` through `W7-6`) plus `W7B` integration without adding any third-party dependency or touching sensitive parser crates (`ow-package`, `ow-container`, `Cargo.toml`, `THIRD_PARTY.md`):

- **Claptrap animations, `Glacial_P` fog, and scripted doors (`story_cast.rs`, `story_actors.rs`, `render.rs`, `terrain_draw.rs`, `anim/gpu.rs`, `doors.rs`, `early_campaign.rs`, `play.rs`)**:
  - Pin horizontal XY root motion in `IntroDig` (keeping `EyeRip`/`EyeRipVictim` un-rebased) and re-rank `BlindIdle` to prefer calm stances (`idle_blind_var3`, `var2`, `var4`) over `idle_blind`; disable blind look-at-player swivel.
  - Restore `Glacial_P` fog density (`raw_density * 0.95`), tighten near-range fog transition, and temper HDR blue overshoot cleanly while keeping `Sanctuary_P` unchanged.
  - Add per-door `DoorInteractionPolicy` (`player_interactive`, `show_locked_prompt`) inside `DoorsState`; exclude decorative `DropshipDoorBottom`/`CorrugatePanel`/non-colliding debris, mark `Chapter1Glacial`/`Chapter2SouthernShelf`/`Chapter3ThreeHornsDivide` doors non-player-interactive (`set_story_doors_non_interactive`, preserving `[LOCKED]` prompts and keeping `SanctuaryHub` doors interactive), bind `DOOR_TAG_GLACIAL_SIDE_DOOR` and `DOOR_TAG_GLACIAL_CREVASSE_CONTAINER`, and prioritize `EarlyCampaignController` interactions/prompts ahead of doors.
- **HUD bootup, Angel ECHO hologram, native `+N XP`, and zero idle Ruffle churn (`hud_movie.rs`, `play/ui_layer.rs`, `overlay.rs`, `play/drawer.rs`, `early_campaign.rs`)**:
  - Preserve `p1.init` `"health"` progress/module subclips (`Sprite 890`/`895`), guard frame-1 auto-dismiss with `bootup_saw_frame_gt_1`, seed frame-0 boot text, and auto-dismiss at `F368`.
  - Render a clean-room cyan/blue holographic Angel portrait (`p1.minimapEcho.echo.__ow_angel_holo` + `0.35 s` entry static pulse) as an **UNVERIFIED** stand-in pending a future Bink 2 (`KB2j`) video decision, and align `VO_EP1_FOLLOW_GO` + `VO_EP1_ANGEL_ECHO` at equal priority `95` so Angel queues strictly FIFO behind Claptrap's follow cue and cannot be preempted by lower-priority barks.
  - Render floating `+N XP` natively inside `HUD.swf` (`_root.__ow_xp_popups`, `$WillowCompact`, no dark pill box) with `p1.xpbar.flash`, gate legacy fallback XP/level-up overlay on `!bl2_hud_ready`, and eliminate idle Ruffle re-rasterization (`HUD_IDLE_REFRESH_INTERVAL_SEC = f32::INFINITY`).
- **Weapon stance, ADS alignment, and loot beams (`anim/arms.rs`, `viewmodel.rs`, `loadout.rs`, `vfx.rs`, `loot.rs`, `play.rs`, `play/drawer.rs`)**:
  - Pivot rotational feel around the camera-space weapon grip, level static hipfire roll (`70%`), tame sprint/sway/kick roll, zero procedural walk-bob in ADS, blend `Sight_Walk_F` while moving in ADS, and wire `ArmsLayer::ads_reference_weapon_in_camera_space` + `viewmodel::compute_eye_socket_camera_pos_uu` into `ads_rig_camera_offset_for_arms`.
  - Remove `SHAPE_LOOT_GEM`, taper loot beams into crisp vertical spires, and update consumable/rarity beam colors, heights, and radii.
- **Zero-stutter audio, GPU post-process/skinning, and parallel startup (`audio.rs`, `audio/cues.rs`, `postprocess.rs`, `loot_meshes.rs`, `play/drawer.rs`, `main.rs`)**:
  - Add bounded non-blocking `ow-audio-decode` worker (enabled in live `PlayAudioBridge::new`, synchronous default in unit tests), move live audio prewarm to background thread, route `Ak_Play_Cin_*` / `Play_Cin_*` and Matinee director SFX as unattenuated 2D cues, and attach async decoded dialog clips without dropping lines.
  - Cache `PostProcessPass` viewmodel-depth bind groups, disable quarter-res bloom on integrated GPUs (`set_integrated_gpu_profile(true)`), skip compute skinning for stationary containers and rigid pickups, prewarm the 11 static world-pickup meshes from already-open packages (`StaticPickupCatalogLoadHandle`), and run an off-thread `ow-world-pickup-decode` worker for live `--play` cache misses.
  - Batch extra collision brushes into a single `CollisionWorld::new`, parallelize `preload_ui_and_meta` + off-thread `CampaignMissionRunner` hydration, pre-decode primary `DrawPlan` GPU textures in parallel across up to 8 CPU threads, and skip closed-inventory tactical map landmark rebuilds.

## Verification Status (`AGENTS.md` Rule 7)

- **Verified in local game data / automated host tests**: cooked `ClaptrapIntro` root-motion drift, `idle_blind_var3` vs `idle_blind` bone swing, `VO_Ep2_Pt1_01_echo_Angel.bik` (`KB2j` Bink 2 header), `UI_HUD/HUD.swf` `p1.init` subclips, `Ak_Play_Cin_Claptrap_Eye_Stolen` event presence, `cargo test --workspace`, `glacial_full_playthrough_e2e` (22/22 invariants), `glacial_opening_parity_real_install`, `weapon_parity_real_install` (3/3), `story_actors` GPU diagnostic, `ctest`, `verify_packages.py`, `crate_edges_test.py`, and `leak_gate.py`.
- **UNVERIFIED (host calibrations / clean-room stand-ins not confirmed live in `Borderlands2.exe`)**: Angel clean-room hologram visual (`__ow_angel_holo`), `Glacial_P` fog/exposure weights, `DoorInteractionPolicy` per-map defaults, ADS `EyeSocket`/feel/roll weights, loot beam taper/colors, iGPU bloom disable profile, and 2D cinematic audio gain routing.
