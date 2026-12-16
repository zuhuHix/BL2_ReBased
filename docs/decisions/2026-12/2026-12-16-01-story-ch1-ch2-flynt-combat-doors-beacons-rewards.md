## 2026-12-16: Opening Story Chapters 1 & 2 (Windshear Waste through Captain Flynt) Live Combat, Door Binding, 3D Beacons & Progression Rewards

AI-assisted (Antigravity / Gemini 4 Neon).

## Context

`EarlyCampaignController` (`crates/ow-host/src/early_campaign.rs`) already orchestrated the state machine, cooked anchor discovery (`discover_cooked_chapter1_anchors`, `discover_cooked_chapter2_anchors`), boss intro cards, and `StoryActorLayer` rendering for Chapter 1 (`Glacial_P` / Windshear Waste) and Chapter 2 (`SouthernShelf_P` / Southern Shelf through Boom & Bewm + Captain Flynt). However, an end-to-end playtest audit of real installed `Glacial_P` and `SouthernShelf_P` exposed five concrete gaps blocking a full playable story run through Captain Flynt:

1. **Passive hostile story actors**: Bullymongs, Knuckle Dragger, Bandits, Boom, Bewm, and Captain Flynt turned in yaw and played animations without moving toward the player or dealing damage; Big Bertha (`big_bertha_turret`) never emitted player-damaging cannon volleys.
2. **Untagged scene doors**: `DoorsState::from_scene` leaves `story_tag: None` on discovered map doors (`7` on `Glacial_P`, `3` on `SouthernShelf_P`), so `unlock_by_tag` / `set_open_by_tag` / `disable_barrier_by_fuse_box` matched zero real doors.
3. **Missing 3D objective beacons & Chapter 2 minimap waypoints**: Active story pickups (`Pistol Cabinet`, `Claptrap's Eye`), switches, the Liar's Berg electric fence fuse box, Big Bertha, and unlocked travel portals had no 3D visual pillars, and `active_objective_waypoint()` skipped Sir Hammerlock, the fuse box, and forward-only `Ice_P` portal selection.
4. **Missing progression rewards & fanfare audio**: Killing story enemies/bosses granted zero XP and dropped no ground loot; turning in *Cleaning Up the Berg* to Sir Hammerlock granted zero XP, zero cash, and no starter shield; mission fanfares fired no audio cue.
5. **Southern Shelf Liar's Berg wave placement**: When `CookedChapter2Anchors::hammerlock` moved Sir Hammerlock to his cooked Liar's Berg location, the `liars_berg_wave` Bullymongs and Claptrap remained at spawn-relative offsets outside the arrival tunnel.

## Decision

- **Hostile locomotion, combat & Big Bertha (`crates/ow-host/src/early_campaign.rs`, `crates/ow-host/src/play.rs`)**:
  - Added `StoryAttackKind` (`Melee`, `RangedBallistic`, `ExplosiveCannon`, `IncendiaryFlame`) and `StoryHostileAttack` on `EarlyCampaignFrameOutput::hostile_attacks`.
  - Added archetype-tuned hostile chase locomotion with home-anchor leashing and attack cooldowns (Bullymongs/Knuckle Dragger/Psychos charge into melee; Marauders/Boom/Bewm engage at range; Captain Flynt advances with incendiary bursts and close-range slams; Big Bertha uses a 360-degree swivel arc and fires `ExplosiveCannon` volleys while Boom & Bewm are active, then shuts down when both bosses fall). All hostile motion and attacks freeze while a boss intro card holds (`freeze_frame_alpha > 0.5`).
  - Wired `PlayWorld::apply_early_campaign_hostile_attacks` into `host_down.apply_incoming_damage`, shield recharge delay, `on_player_shield_damaged`, directional damage arcs, FFYL transition, and audio cues.
- **Automatic scene door binding (`crates/ow-host/src/doors.rs`, `crates/ow-host/src/early_campaign.rs`)**:
  - Added `DoorsState::bind_nearest_story_door` (idempotent, finite-guarded, preserving pre-tagged doors) and called it in `EarlyCampaignController::emit_map_entry_events` to bind the nearest discovered real doors to `glacial_gate`, `windshear_exit_gate`, `liars_berg_barrier` (`PoweredBarrier`), and `boom_bewm_gate`.
- **3D objective beacons & full Chapter 2/3 minimap waypoints (`crates/ow-host/src/early_campaign.rs`, `crates/ow-host/src/play.rs`)**:
  - Updated `EarlyCampaignController::active_objective_waypoint` so Chapter 2 and Chapter 3 accurately track every beat (Bullymongs -> Hammerlock turn-in -> Hammerlock accept -> Fuse Box -> Boom & Bewm -> Captain Flynt -> forward `Ice_P` portal, never a backward `Glacial_P` portal).
  - Added `EarlyCampaignController::world_objective_beacons` returning `LootBeamVisual` pillars appended to `PlayWorld`'s live `loot_beams`.
- **Rewards, Hammerlock starter shield & Liar's Berg anchoring (`crates/ow-host/src/early_campaign.rs`, `crates/ow-host/src/play.rs`)**:
  - Added `xp_reward` + `loot_drop_positions` to `EarlyCampaignDamageOutcome` and `xp_reward` + `cash_reward` + `grant_starter_shield` to `EarlyCampaignInteractOutcome`; wired `PlayWorld::ensure_liars_berg_starter_shield_equipped`, XP awards, boss ground loot drops, and mission fanfare audio cues.
  - Anchored `liars_berg_wave` Bullymongs and Claptrap near `CookedChapter2Anchors::hammerlock` on `SouthernShelf_P`, and moved Claptrap toward the `Ice_P` ship portal once Captain Flynt falls.

## Verification Status

- **Verified from local cooked packages**: `Glacial_P` resolves all 4 Chapter 1 cooked anchors (`claptrap_hub`, `pistol_cabinet`, `power_switch`, `knuckle_dragger`), `7` interactive doors, and `1` travel portal; `SouthernShelf_P` resolves all 4 Chapter 2 cooked anchors (`hammerlock`, `boom_bewm`, `captain_flynt`, `liars_berg_switch`), `3` interactive doors, and `3` travel portals.
- **`UNVERIFIED` host stand-ins**: All hostile chase speeds, leash radii, attack cooldowns, damage numbers, Big Bertha cannon damage/arc, XP/cash reward tables, starter shield stats, 3D objective beacon colors/heights, and nearest-door binding radii are clean-room `UNVERIFIED` host stand-ins not measured in the running `Borderlands2.exe`.
- **No parsing format changes, no invented binary offsets, and no new dependencies.**
