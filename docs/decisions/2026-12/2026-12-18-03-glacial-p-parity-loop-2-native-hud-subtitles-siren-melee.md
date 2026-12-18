## 2026-12-18: Glacial_P parity loop 2 — native HUD.swf subtitles, Siren melee/sprint hands, Bullymong rock throws, and grounded boss snapping

AI-assisted (Antigravity / Gemini 4 Neon).

## Context

Live 1280x720 Vulkan visual captures and real-install audits of `Glacial_P` and `GD_Siren_Streaming_SF.upk` after Loop 1
(`4dd7e407a`) identified four high-impact parity gaps:

1. **Blocky 5x7 pixel subtitles:** Dialogue subtitles were rendered using `overlay::rects_dialog_subtitle` inside a dark
   bordered rectangle, whereas Borderlands 2 renders clean anti-aliased sans-serif subtitles with a soft drop shadow.
   `UI_HUD/HUD.swf` already loads `$WillowBody` from `gfxfontlib.swf` and keeps the center band (`x = 440..840` on the
   1280x720 stage) outside `Hud3dWarp`'s left/right perspective warp panels.
2. **Missing native Siren melee and unarmed sprint clips:** `GD_Siren_Streaming_SF.upk` ships `Anim_Siren.Siren_1st`'s
   `Melee` clip (21 frames, 0.70 s) and `Anim_1st_Person.1st_Person_Unarmed`'s `Sprint` / `Run_F` / `Walk_F` clips, but
   `NativeHandsClips` only bound `unarmed_idle` (whose hands sit below the 70-degree FOV frustum when standing still).
3. **Bullymong / Knuckle Dragger mid-range rock throws:** `EarlyCampaignController` only ran close-range melee attacks
   for Bullymongs and Knuckle Dragger, omitting their mid-range boulder throw (`Ak_Play_Mon_BMong_Vox_Throw`,
   `Ak_Play_Mon_BMong_Rock_Impact`, both confirmed in `Glacial_Dynamic.upk`).
4. **Floating boss/den grounding and cluttered boss-intro HUD:** `PlayWorld::snap_story_actor_feet_z` only probed 140 uu
   downward, which missed the ice-basin floor beneath perched `PopulationOpportunityDen` actors in `Glacial_P`, causing
   Knuckle Dragger and his Bullymong Monglets to hover in mid-air during the freeze-frame boss intro. Normal HUD overlays
   (`+XP`, subtitles, discovery banner, bootup bar) also remained visible behind the boss-intro splash.

## Decision

1. **Native `$WillowBody` Flash subtitles (`hud_movie.rs`, `play/drawer.rs`):**
   - Added `Bl2HudState::dialog_subtitle` and `Bl2HudDriver::sync_dialog_subtitle`, lazily creating bottom-anchored
     `__ow_sub_shadow` (depth 19000, `#000000`, `_alpha = 88`) and `__ow_sub_fg` (depth 19001, `#FFE88A` bold speaker +
     `#FFFFFF` line using `&#160;` after `:`) strictly inside the unwarped `x = 440..840` band with diff-caching.
   - Suppressed the 5x7 `overlay::rects_dialog_subtitle` box whenever `HUD.swf` is active while keeping `subtitle_top_y`
     reserved so `+XP` popups still clear the subtitle strip cleanly; headless / no-HUD runs keep the overlay fallback.
2. **Cooked `Siren_1st.Melee` & `1st_Person_Unarmed` sprint hands (`anim/arms.rs`, `viewmodel.rs`, `sim.rs`, `play.rs`, `play/drawer.rs`, `audio/cues.rs`):**
   - Added `ArmsAction::Melee`, `NativeHandsClips::{melee, unarmed_sprint}`, and `Snapshot::player_sprinting`.
   - Bound `"Melee"` from `Anim_Siren.Siren_1st` and `"Sprint"` / `"Run_F"` / `"Walk_F"` from `1st_Person_Unarmed`.
   - Allowed `ArmsAction::Melee` while unarmed and armed, and cross-faded unarmed hands into `unarmed_sprint` when
     sprinting (`sprint_blend > 0.25`).
3. **Bullymong / Knuckle Dragger mid-range rock throws (`early_campaign.rs`):**
   - Added `ranged_cooldown_sec` on `ManagedStoryActor` so aggroed Bullymongs and Knuckle Dragger launch mid-range
     `StoryAttackKind::RangedBallistic` attacks at `340..1450 uu`, emitting `Ak_Play_Mon_BMong_Vox_Throw` and
     `Ak_Play_Mon_BMong_Rock_Impact`.
4. **Load-time 600 uu den grounding, uncluttered boss-intro HUD, and Glacial capture script helpers (`play.rs`, `play/drawer.rs`, `play/script.rs`):**
   - Added `PlayWorld::snap_perched_den_to_floor` (`[-600, +110]` uu) applied at load time in
     `with_cooked_chapter1_anchors` so perched `PopulationOpportunityDen` anchors (Knuckle Dragger and Frostbite
     Crevasse Bullymong dens) land directly on the snow floor while leaving `snap_story_actor_feet_z`'s per-frame
     `[-140, +90]` uu seam/void invariant untouched.
   - Suppressed gameplay overlay clutter (subtitles, world discovery, ECHO caller, bootup, `+XP`, hitmarker, directional
     damage) while `boss_intro_card` is active.
   - Added `face_power_switch`, `face_smashable_pile`, and `face_knuckle_dragger` script helpers for automated visual
     verification across the full `Glacial_P` route.

## Verification Status

- **Verified against local installed packages:** `Glacial_P` / `Glacial_Dynamic` door bindings, `GD_Siren_Streaming_SF.upk`
  `Siren_1st.Melee` & `1st_Person_Unarmed.Sprint` binding, `Ak_Play_Mon_BMong_Vox_Throw` / `Ak_Play_Mon_BMong_Rock_Impact`
  event names, and live 1280x720 Vulkan visual captures confirming crisp `$WillowBody` subtitles, Maya's tattooed Siren
  melee hand, grounded Knuckle Dragger + Monglets on the ice floor, and clean cinematic boss-intro framing.
- **UNVERIFIED (host stand-ins):** Subtitle stage coordinates/font size vs UE3 `UCanvas::DrawSubtitles`, unarmed sprint
  cross-fade timing, Bullymong rock-throw damage/cooldown cadence, and 600 uu ground-snap probe limits.
