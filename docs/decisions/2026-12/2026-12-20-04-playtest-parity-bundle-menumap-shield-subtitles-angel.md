## 2026-12-20: Playtest Parity Bundle — Menumap Daylight, Shield Gating, Audio-Synced Subtitles, Moving Angel, Grounded Bullymongs, Swarm Fixes & Journey Gate

AI-assisted (Antigravity / Gemini 4 Neon & Gemini Helium)

## Context

Live playtesting of Wave 8 (`7d698657f`) on `zuhuPC` exposed concrete gameplay, UI, and visual regressions that synthetic unit tests had missed:
1. `Menumap` home screen rendered severely dark (`median_luma = 26.8/255`) due to `front_end_menu_backdrop()` darkening + unaligned `podium_maya` exposure + low indirect bounce.
2. Starting a new game / continuing from `Menumap` leaked a shield and sandbox items into `Glacial_P`, and `Glacial_P` crates could still roll shields early before Hammerlock's shield quest.
3. Subtitles used a hardcoded `4.0 s` timer detached from Wwise clip durations and rendered inside an oversized bordered 5×7 box.
4. Angel VoG stayed frozen (`set_movies_root` was never wired in `play.rs`/`drawer.rs`, and UHD Bink 2 fallback displayed only 1 static frame of `Tex_StaticAngelMonitor`'s 6-frame atlas).
5. Bullymongs floated/flew on sloped terrain and threw invisible rocks without animation-driven release timing.
6. Claptrap snapped on turns, clipped wide scripted doors, spammed servo noises, lockers dipped into the floor on open, `MissionInterface` auto-vivified `_root.reward = {}`, and `+XP` popups / HUD bootup had timing mismatches.

## Decision

Land 6 disjoint workstreams rebased cleanly onto `origin/main` (`24cb1996e`) with zero new Cargo dependencies (`Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `src/`, `crates/ow-container/`, and `crates/ow-package/` untouched):

1. **Permanent Anti-Regression Workflow Rules (`docs/LANE_BRIEF.md`)**:
   - Codify real-data-first asset usage, zero silent `let _ =` asset discards, live call-site integration proof on `Menumap -> NEW GAME -> Glacial_P -> SAVE -> CONTINUE`, data-driven asset timing & collision grounding, RenderDoc primary graphics debugging, and mandatory visual/journey proof before handoff.
2. **Playtest Regression Fixes & Permanent Journey Gate (`FIX-PLAYTEST-1`: `inventory.rs`, `play.rs`, `play/drawer.rs`, `play/menus.rs`, `main.rs`, `audio/cues.rs`, `overlay.rs`, `angel_vog.rs`, `daynight.rs`, `tests/real_player_journey_e2e.rs`)**:
   - Eliminate `Menumap` sandbox inventory/shield leak (`empty_front_end`, `clear_for_new_game`, `host_shield = 0.0` when unequipped, never overwrite `slot_1.owsv` on `Menumap` exit).
   - Sync subtitle lifetimes to decoded Wwise clip durations (`PlayAudioBridge::active_dialog_clip_duration_sec` + reading-rate fallback) and render compact boxless black-outlined subtitles.
   - Wire `AngelVogState::set_movies_root` live for Bink 1 installs and unpack/animate all 6 frames of `Tex_StaticAngelMonitor` for UHD Bink 2 installs.
   - Restore `Menumap` daylight brightness (`MENUMAP_INITIAL_CYCLE_FRACTION = 0.65`, live 3D HDR `podium_maya` exposure alignment, lifted ground bounce, no artificial backdrop dimming).
   - Add permanent `tests/real_player_journey_e2e.rs` verifying `Menumap` brightness, `NEW GAME -> SAVE -> CONTINUE` zero-shield/empty inventory, subtitle sync/height, and 2-timestamp Angel motion.
3. **Grounded Bullymongs, Animation-Driven Attacks & Live Ballistic Thrown Rocks (`Worker: Combat, AI & Animation` + live wiring: `ai.rs`, `anim/pawns.rs`, `projectiles.rs`, `play/combat.rs`, `play/drawer.rs`, `tests/bullymong_grounded_combat_e2e.rs`)**:
   - Enforce collision-swept floor grounding every tick and gravity/apex-bounded leap arcs (zero floating/flying).
   - Wire `WorldEnemyInstance::recommended_anim_clip()` live into `PlayWorld::sync_world_encounters_snapshots_and_registry` (`PawnPoseState::from_enemy_clip`) so live Bullymong/enemy pawns drive cooked `PrimalBeast` `AnimSequence` wind-up -> release -> follow-through.
   - Wire ballistic `EnemyProjectileShot` throws live into `PlayWorld::projectile_world().spawn_from_enemy_shot(...)` with gravity, `CollisionWorld` wall/floor stop, impact shatter, and live `render_projectile_visual_frame` boulder/frost-dust VFX trails (plus standalone `generate_faceted_boulder_mesh` primitive verified in `bullymong_grounded_combat_e2e.rs`).
4. **Swarm Fixes (`claptrap-doors`, `containers-loot`, `weapon-hud-fx`, independently verified)**:
   - `doors.rs`, `early_campaign.rs`, `story_actors.rs`: smooth Claptrap yaw (`slew_yaw_rad` + corner look-ahead + visual smoothing), tighter wait-for-player pacing, `DoggyDoor` `KismetScripted` + full AABB door clearance (zero clipping wide doors), KD holding `ClaptrapEye`, `1.6 s` servo cooldown.
   - `loot.rs`, `loot_meshes.rs`, `vendors.rs`: bind-pose-transformed procedural hinge axes (`Skel_StorageLocker` zero floor dip across `71/71` `Glacial_P` containers), Lv 1–2 `Glacial_P` shield drop gating (`MIN_SHIELD_DROP_GAME_STAGE = 3`), cabinet pickup readiness, explicit error diagnostics.
   - `hud_movie.rs`, `missions_movie.rs`, `vfx.rs`, `viewmodel.rs`, `anim/arms.rs`: exact Frame-6 pure-white `+XP` pop-in, `p1.init` ECHO HUD bootup stall recovery, `hide_clip_if_exists` fixing `_root.reward = {}` shadowing on `UI_Mission.MissionInterface`, 9 guarded WGSL `pow()` bases + brighter weapon tracers/muzzle flashes, and non-stacking reload/ADS framing lift.

## Verified vs `UNVERIFIED`

- **Verified by automated tests, real-install E2Es, and visually inspected GPU PNGs**:
  - `real_player_journey_e2e`: `Menumap` `median_luma = 72.67` (`p90 = 178.61`, up from `26.8`), `NEW GAME -> Glacial_P -> SAVE -> CONTINUE` confirmed `0` weapons / `0` gear / `0` backpack / `host_shield = 0.0`, Angel 6-frame motion `26,022` changed pixels (`mean_channel_diff = 14.46`) across `t=0.40s` vs `t=1.10s`.
  - `bullymong_grounded_combat_e2e`: zero flying Bullymongs across sloped Glacial terrain, animation-driven overhead throw + visible 3D ice boulder projectile visually verified (`01_bullymong_grounded.png`, `02_bullymong_throw_projectile.png`).
  - Swarm real-install checks: `71/71` `Glacial_P` containers grounded (`min_z >= -0.05`), `UI_Mission.MissionInterface` Ruffle turn-in cycle verified, `p1.init` + `p1.xp` WGPU pixel check verified (`white_px = 1251, yellow_px = 0`).
- **`UNVERIFIED` in the running game (`Borderlands2.exe`)**:
  - Host lighting bounce/exposure constants for `Menumap`, subtitle tail padding & compact 5×7 scaling, Angel 6-frame flipbook speaking cadence, Bullymong leap/throw release fractions & faceted rock geometry, Claptrap yaw/servo cooldown constants, and Lv 1–2 loot substitution weights remain `UNVERIFIED` until checked against live `Borderlands2.exe`.
