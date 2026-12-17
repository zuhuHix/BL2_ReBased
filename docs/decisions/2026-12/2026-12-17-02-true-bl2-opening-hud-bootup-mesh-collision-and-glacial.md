## 2026-12-17: True BL2 opening parity — HUD root digistruct fix, per-module p1.init bootup, StaticMesh EnableCollision, and Glacial_P intro choreography

AI-assisted (Antigravity / Gemini 4 Neon).

## Context

After landing the initial single-window & early-game parity pass, live playtesting in `Glacial_P` and forensic inspection
of the installed game packages (`UI_HUD/HUD.swf`, `Glacial_P.upk`, `Glacial_Dynamic.upk`, `Glacial_Audio.upk`,
`Audio_Banks.pck`, `English(US)/Audio_Banks.pck`) plus read-only Ghidra inspection of `Borderlands2.exe`
(`WillowHUDGFxMovie::UpdateBootup`, recorded in own words in `docs/verification/NATIVE_HUD_BOOTUP.md`) identified four
root causes that separated `ow-host` from the real game's opening:

1. **Frozen dark-navy white-bordered rectangles around the center crosshair:** `UI_HUD/HUD.swf` `_root` Frame 3 (`"16_9"`)
   places an unnamed sibling clip (`Sprite 935`, depth `664`) beside `p1`. On Frame 2, `Sprite 935` places `Sprite 934`
   holding 15 instances of `Sprite 933` (`Shape 930`: `#081343` fill + 1 px `#FFFFFF` stroke) that scatter around
   `(550..655, 350..450)` and invoke Scaleform's `gfx.motion.Tween` (`_z: 16000, _alpha: 0`). Because `ow-host`'s Ruffle
   runtime does not run Scaleform's proprietary `gfx.motion.Tween` and steps `HUD_PREWARM_FRAMES` synchronously, those
   15 rectangles stayed permanently frozen across the center crosshair.
2. **Truncated single-label HUD bootup:** Previously `HUD_BOOTUP_DURATION_SEC` was clamped to `1.8s` and always played
   only `"health"`, cutting off the real `p1.init` `"health"` sequence (`frames 2..368`, ~12.27 s at 30 fps) and never
   playing `"weapon"` (`frames 370..476`, ~3.55 s) when the player first loots the starter pistol from `Ep1_WeaponLocker`.
3. **Phantom collision on decorative non-colliding `StaticMesh` sections:** `crates/ow-assets/src/mesh.rs` skipped all 12
   bytes after each `FStaticMeshElement.material` field instead of reading word 0 (`EnableCollision: u32`). As a result,
   `append_mesh_per_poly` in `crates/ow-assets/src/movement/level.rs` emitted solid per-poly triangle brushes for
   decorative meshes without `RB_BodySetup` whose `EnableCollision` is `0` (for example `Prop_Papers.Meshes.CrumpledPaper`
   scattered in front of Claptrap's doorway in `Glacial_P`), while real world static geometry (`Igloo_Top`, `Blocking_Cube`)
   has `EnableCollision = 1`.
4. **Placeholder Glacial opening choreography, VO, and soundscape:** `Glacial_P` used generic quest-board VO (`VOCT_Claptrap_*`),
   generic rummage/wave clips instead of the real `Anim_Glacial.Anim_Glacial_Claptrap` intro sequences (`ClaptrapIntro`,
   `Claptrap_Introduction`, `Claptrap_Stage_Sorry`, `Claptrap_Stage_NewMission`), and played Sanctuary's ambient/music
   or silence instead of Glacial's blizzard wind and Act 1 Glacial music.

## Decision

1. **Suppress unnamed `_root` Frame 3 digistruct burst clip & drive per-module `p1.init` (`crates/ow-host/src/hud_movie.rs`, `crates/ow-host/src/early_campaign.rs`):**
   - Immediately after `_root.gotoAndStop("16_9")` in `Bl2HudDriver::try_boot`, enumerate `_root` keys and stop on Frame 1
     + hide (`_visible = false`) any unnamed `_root` sibling (`instance*` other than `p1`) before prewarming frames.
   - Add `HudBootupModule` (`Health`, `Weapon`, `Grenade`, `Skills`, `Shield`, `Objective`) with exact `p1.init` frame
     labels (`"health"`, `"weapon"`, `"grenade"`, `"skills"`, `"shield"`, `"objective"`) and authored 30 fps durations
     (`12.5s`, `3.8s`, `4.0s`, `3.6s`, `3.6s`, `4.0s`).
   - Trigger `HudBootupModule::Health` on fresh `Glacial_P` entry and `HudBootupModule::Weapon` on first starter pistol
     pickup from `Ep1_WeaponLocker`.
2. **Decode `FStaticMeshElement.EnableCollision` & honor it in per-poly collision (`crates/ow-assets/src/mesh.rs`, `crates/ow-assets/src/movement/level.rs`):**
   - Add `enable_collision: bool` (default `true` for synthetic tests) to `MeshSection`, decoded from the first `u32`
     after `material` in `FStaticMeshElement` (reducing the remaining skipped tail from 12 to 8 bytes).
   - In `append_mesh_per_poly`, emit per-poly triangle brushes only for sections with `enable_collision == true` (when
     section metadata is present).
3. **Real `Anim_Glacial_Claptrap` intro sequences with root XY stabilization (`crates/ow-assets/src/story_cast.rs`, `crates/ow-host/src/story_actors.rs`):**
   - Add `StoryAnimRole::IntroDig` (`ClaptrapIntro`) and `StoryAnimRole::IntroSpeech` (`Claptrap_Introduction`,
     `Claptrap_Stage_Sorry`, `Claptrap_Stage_NewMission`) with fallback chains `IntroDig -> Work -> Talk -> Idle` and
     `IntroSpeech -> Wave -> Talk -> Idle`.
   - Add `stabilize_cinematic_root_xy_drift` for `IntroDig | IntroSpeech` clips whose root XY span exceeds `48 uu`,
     pinning horizontal root motion to the bind XY while preserving vertical Z bounce and all upper-body/arm/wheel motion.
4. **Episode 1 Wwise VO, foley, blizzard ambience, and Glacial music (`crates/ow-host/src/audio.rs`, `crates/ow-host/src/audio/cues.rs`, `crates/ow-host/src/play.rs`, `crates/ow-host/src/early_campaign.rs`):**
   - Add `PlayAudioCue::GlacialAmbience` (`Ak_Play_Amb_Map_Glacial_Wind_Blizzard`, `Ak_Play_Amb_Wind_Blizzard_01`,
     `Ak_Play_Amb_Wind_Blizzard_02`, `Ak_Play_Map_Glacial_Wind_Blizzard_Start`), `PlayAudioCue::GlacialMusic`
     (`Ak_Play_Music_Act1_Glacial`), `ZoneMusicTrack::Glacial`, and `"angel"` speaker VO candidate
     (`Ak_Play_VO_Ep2_Pt1_01_echo_Angel`).
   - Wire Episode 1 Wwise VO (`Ak_Play_VO_Ep2_Pt1_*`) and foley (`Ak_Play_Seq_Ep01_Claptrap_Shovel_In/Out`,
     `Ak_Play_Seq_Ep01_Claptrap_Pickup_Echo`, `Ak_Play_Hyperion_WeaponsLocker_open`) across the Windshear Waste opening
     beats.

## Verification Status

- **Observed on installed assets (read-only) & Ghidra read-only analysis:**
  - `UI_HUD/HUD.swf` `_root` Frame 3 `Sprite 935` -> `Sprite 934` -> 15x `Sprite 933` (`Shape 930` `#081343` / `#FFFFFF`)
    and `p1.init` (`Sprite 926`, 918 frames) six labeled module spans (`health`, `weapon`, `grenade`, `skills`, `shield`,
    `objective`).
  - `WillowHUDGFxMovie::UpdateBootup` own-words logic (`docs/verification/NATIVE_HUD_BOOTUP.md`).
  - `Glacial_P.upk` `StaticMesh` `FStaticMeshElement` word 0 (`EnableCollision = 0` on `CrumpledPaper` vs `1` on
    `Igloo_Top` and `Blocking_Cube`).
  - `Glacial_Dynamic.upk` `Anim_Glacial.Anim_Glacial_Claptrap` sequence names/frame counts and FNV1-32 HIRC event presence
    in `English(US)/Audio_Banks.pck` and `Audio_Banks.pck` for all wired Episode 1 VO, foley, blizzard wind, and Act 1
    Glacial music events.
- **Verified by synthetic unit tests and live 1280x720 Vulkan host captures:**
  - Unit tests for `MeshSection.enable_collision` decoding & per-poly filtering, `_root` unnamed sibling suppression &
    per-module `p1.init` playback, `IntroDig`/`IntroSpeech` classification & root XY stabilization, Glacial ambience/music
    routing, and Episode 1 early-campaign state transitions.
  - Multi-keyframe live Vulkan screenshots on `Glacial_P` verifying zero center-screen white-bordered dark boxes, active
    `p1.init` `"health"` bootup, post-bootup clean HUD, and real `ClaptrapIntro` posture.
- **UNVERIFIED (not yet confirmed in a live `Borderlands2.exe` play session):**
  - Exact host durations padding (`12.5s`, `3.8s`, etc.), `48 uu` root XY drift stabilization threshold, exact story-beat
    to Episode 1 VO event pairing, and `EnableCollision` field behavior across all non-Glacial cooked maps.
