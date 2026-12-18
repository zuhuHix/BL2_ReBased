## 2026-12-18: Glacial_P parity loop 1 — accurate objective checkmarks, subtitle/XP clearance, smashable Bullymong piles, per-container/Bullymong Wwise audio, and Frostbite Crevasse dens

AI-assisted (Antigravity / Gemini 4 Neon).

## Context

Visual inspection of our live 1280x720 Vulkan captures from PR #1213 (`202de0eec`) and an audit of `Glacial_P.upk` /
`Glacial_Dynamic.upk` identified four concrete parity gaps on the first map:

1. **Inverted `ObjectiveComplete` mission fanfare detail text:** `EarlyCampaignController` passed the *next* incomplete
   objective as `detail_text` to `MissionFanfareKind::ObjectiveComplete`, causing `HUD.swf`'s `p1.MissionNotifications`
   to render a gold checkmark (`[✓]`) beside the upcoming incomplete objective rather than the just-completed one.
2. **XP popup vs subtitle overlap & dropped back-to-back subtitles:** `rects_xp_and_level_up` placed `+XP` pills at the
   same bottom-center band (`y ~ 0.875 * h`) as `rects_dialog_subtitle`, causing `+50 XP` to overlap Claptrap's subtitle
   text. In addition, `PlayWorld` only mirrored `story_dialog_requests.first()`, dropping the second line whenever two
   dialogue lines queued on the same tick.
3. **Missing melee/gunfire pile smashing, native `"smash"` icon, and per-container / Bullymong Wwise audio:**
   `UI_HUD/HUD.swf` includes a dedicated `"smash"` icon (frame 3 on `p1.tools`), and `Glacial_P.upk` /
   `Glacial_Dynamic.upk` ship per-container open events (`Ak_Play_Obj_BullyMong_Pile_Open`, `Ak_Play_HyperionChest_Open`,
   `Ak_Play_Cardboard_Open`, `Ak_Play_Hatch_Open`, `Ak_Play_Hyperion_AmmoLocker_open`, `Ak_Play_Hyperion_Misc_Locker_Open`,
   `Ak_Play_Hyperion_SmallAmmo_Open`, `Ak_Play_Locker_Open`, `Ak_Play_Metal_Crate_Open`, `Ak_Play_Toilet_Open`,
   `Ak_Play_obj_Chest_Ammo_Open`, `Ak_Play_Chest_Open_01`), power-switch / blast-door events
   (`Ak_Play_Obj_Button_Success`, `Ak_Play_Obj_Door_Open_Metal_Big`), and Bullymong combat audio
   (`Ak_Play_Mon_BMong_Vox_Roar`, `Ak_Play_Mon_BMong_Vox_Melee`, `Ak_Play_Mon_BMong_Ground_Pound`,
   `Ak_Play_Mon_BMong_Vox_Pain`, `Ak_Play_Mon_BMong_Vox_Death`). Previously all WD2 containers played a single generic
   chest cue, and Bullymong piles could not be smashed by melee or gunfire.
4. **Sparsely populated Frostbite Crevasse approach:** `discover_cooked_chapter1_anchors` only captured Knuckle Dragger's
   den, omitting the other cooked `PopDef_PrimalBeast*` `PopulationOpportunityDen` actors placed along Frostbite Crevasse
   in `Glacial_Dynamic.upk`.

## Decision

1. **Accurate `ObjectiveComplete` fanfares, subtitle queue, XP clearance, and `"smash"` icon (`early_campaign.rs`, `hud_movie.rs`, `overlay.rs`, `play.rs`, `play/drawer.rs`):**
   - Pass the *just-completed* objective label into every `MissionFanfareKind::ObjectiveComplete` fanfare so `p1.MissionNotifications`
     checks off completed objectives cleanly before displaying the next unchecked objective.
   - Add `rects_xp_and_level_up_above` / `OverlayRenderer::push_xp_and_level_up_above` so `+XP` popups automatically lift
     above an active bottom-center subtitle strip without altering `rects_xp_and_level_up` when no subtitle is active.
   - Add a bounded FIFO `dialog_subtitle_queue` on `PlayWorld` with reading-speed scaled durations so multi-line story
     dialogues play sequentially without dropping follow-up lines.
   - Map `"SMASH"` prompts onto `p1.tools` frame 3 (`"smash"`).
2. **Melee & gunfire smashable Bullymong piles + per-container Wwise audio (`interact.rs`, `audio/cues.rs`, `play.rs`, `play/drawer.rs`):**
   - Add `LootContainerMeshHint::is_smashable()`, `LootContainerMeshHint::open_wwise_event()`,
     `LootContainerMeshHint::is_container_open_wwise_event()`, `LootContainerRegistry::nearest_closed_smashable_in_sphere()`,
     and `LootContainerRegistry::nearest_closed_smashable_on_segment()`.
   - Trigger smash opening from both forward melee strikes (`[V]`) and map-independent weapon shot rays (`[eye, end_point]`),
     emit each container's exact 3D-spatialized Wwise open/smash `AkEvent` via `pending_world_sfx_events` ->
     `Snapshot::story_world_sfx_events`, and suppress duplicate generic `ChestOpen` cues when the spatial event plays.
3. **Frostbite Crevasse Bullymong dens, enemy drops & switch/combat Wwise SFX (`early_campaign.rs`, `play.rs`):**
   - Extend `CookedChapter1Anchors` with a `Copy`-preserving fixed array `bullymong_dens` (up to `MAX_CHAPTER1_BULLYMONG_DENS = 6`)
     discovered from non-KnuckleDragger `PopDef_PrimalBeast*` `PopulationOpportunityDen` actors, spawning up to 4 cooked
     `BullymongMonglet` actors along Frostbite Crevasse (dropping ammo/cash/health on kill).
   - Emit `Ak_Play_Obj_Button_Success` + `Ak_Play_Obj_Door_Open_Metal_Big` on the power breaker switch and Bullymong
     roar/melee/ground-pound/pain/death Wwise SFX during Chapter 1 encounters.

## Verification status

- **Verified:** Synthetic unit tests across `early_campaign`, `overlay`, `hud_movie`, `interact`, `play`, and
  `crate_edges_test.py` (21/21); local real-install `Glacial_P` playthrough test (`>= 3` cooked Frostbite Crevasse dens,
  66 loot containers, 2 swinging cabinet doors, full Chapter 1 chain); live 1280x720 Vulkan screenshot visual audit
  confirming zero `+50 XP` vs subtitle overlap and accurate `[✓]` checkmarks on completed objectives.
- **UNVERIFIED in live `Borderlands2.exe`:** Exact live-game smash hitbox radii (`70` / `125` uu), reading-speed
  subtitle duration heuristic, non-boss enemy drop table ratios, and Wwise attenuation radii (`1500..4000` uu).
