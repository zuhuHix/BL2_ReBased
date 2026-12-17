## 2026-12-17: Single-window transitions, Glacial HUD bootup, doorway collision, sequential objectives, and Claptrap early-game parity

AI-assisted (Antigravity / Gemini 4 Neon).

## Context

Live playtesting of `ow-host --play --front-end` on Linux (`zuhu-laptop`) identified five parity gaps in the opening flow from the front-end (`Menumap`) into Windshear Waste (`Glacial_P`):

1. **Multi-window map transitions:** Interactive map transitions exited the active `winit` event loop and spawned a brand-new OS window per map (sometimes leaving the front-end window behind on a different size/position).
2. **Center-screen HUD bootup artifacts and missing HUD modules:** On `Glacial_P`, `UI_HUD/HUD.swf` `p1.init` Frame 2 hides nine HUD modules (`health`, `shield`, `bullets`, `xpbar`, `levelClassMod`, `triggeredSkills`, `character`, `grenades`, `minimapEcho.minimap`) and later enters a center-screen digistruct glitch-box cluster at Frame 78. Stopping `p1.init` at `3.5s` left glitch boxes visible mid-frame and never restored the hidden modules' `_visible` flags.
3. **Invisible collision snag before Claptrap's Place doorway:** Walking through the open `Glacial_P` doorway could stall both at a sloped terrain triangle seam outside the doorway arch (where `Brush::from_triangle` tilted edge bevel planes downward with `m.z < 0`, snagging upward `step_up` sweeps at `fraction = 0`) and on a thin folded carpet lip inside the threshold (where a short horizontal `step_up` advance from rest hit a narrow non-walkable bevel edge and rejected the step).
4. **All mission objectives listed at once instead of sequentially:** `EarlyCampaignController::build_mission_tracker` emitted every future objective of an active mission simultaneously, and active objective blips were not mirrored onto the `[M]` Tactical Map tab (`StatusMenuTabState`).
5. **Claptrap opening animations and audible voice-over:** `StoryAnimRole` had no `Work` (rummaging/digging) or `Wave` role, so Claptrap stood static in `Idle` instead of rummaging in the snow (`perch_rummagebody_loop`), waving (`Wave_var1`), speaking audibly with Wwise VO (`Ak_Play_VOCT_Claptrap_*`), and emitting spatialized snow-rummaging foley (`Ak_Play_Fol_Claptrap_Rummaging` / `Ak_Play_Seq_Ep01_Claptrap_Shovel_In`).

## Decision

1. **Single persistent window (`crates/ow-host/src/app.rs`, `crates/ow-host/src/main.rs`):**
   - Route all interactive windowed `--play` runs through `app::run_play_persistent`, keeping one `winit` `EventLoop`, `Window`, and `Gpu` across every map transition (`Menumap <-> Glacial_P <-> SouthernShelf_P <-> Ice_P <-> Sanctuary_P`), dropping the old session cleanly before loading the next map on a background worker thread, and preserving window size/position/maximized/fullscreen state.
   - Add `F11` and `Alt+Enter` borderless fullscreen toggling (`Fullscreen::Borderless(None)`).
   - Keep scripted, `--screenshot`, and headless runs on the existing deterministic `play_single_map` path.

2. **HUD bootup duration and post-bootup restoration (`crates/ow-host/src/hud_movie.rs`, `crates/ow-host/src/early_campaign.rs`):**
   - Shorten `HUD_BOOTUP_DURATION_SEC` from `3.5s` to `1.8s` so `p1.init` plays the `"BOOT SEQUENCE INITIATED"` banner (frames `2..54`) and finishes before Frame 78's center-screen glitch-box sprites.
   - Add `restore_hud_modules_after_bootup` when `p1.init` finishes, unconditionally restoring `_visible` on all nine HUD modules hidden by Frame 2 in accordance with current live weapon/shield/grenade/minimap state while keeping diff-skip caches coherent (zero steady-state AVM1 churn).

3. **Sloped terrain seam and thin carpet-lip step-up (`crates/ow-assets/src/movement/collide.rs`, `crates/ow-assets/src/movement/mover.rs`):**
   - In `Brush::from_triangle`, orient the three edge planes of non-vertical triangles (`|n.z| > 0.1`) vertically (`cross(edge, +Z)`) instead of tilted perpendicular to `n`, eliminating downward-facing razor overhangs at sloped terrain seams while keeping triangle collision bounds intact.
   - In `move_along_floor`, detect repeated zero-progress walkable-ramp hits and fall through to `step_up` instead of exhausting `MAX_MOVE_PARTS`.
   - In `step_up`, when a tiny horizontal advance from rest (`|across| < 8 uu`) hits a narrow non-walkable bevel lip, run a bounded `STEP_BEVEL_PROBE_UU = 8.0` probe past the bevel and accept the step only when a verified walkable floor lands immediately beyond it; steep ramps, walls, tall steps, and ledges remain strictly refused.

4. **Sequential single-objective HUD tracker & Tactical Map landmarks (`crates/ow-host/src/early_campaign.rs`, `crates/ow-host/src/inventory_movie/status_tabs.rs`, `crates/ow-host/src/play/drawer.rs`):**
   - Emit only the single active objective line per active mission in `build_mission_tracker`.
   - Add revision-guarded `StatusMenuTabState::set_map_landmarks` and mirror active `MinimapBlipKind::MissionObjective` blips from `Snapshot::minimap` into the `[M]` Tactical Map tab (quantized to `0.1 uu` for zero idle churn).

5. **Claptrap early-game animations & spatialized VO/foley (`crates/ow-assets/src/story_cast.rs`, `crates/ow-host/src/story_actors.rs`, `crates/ow-host/src/early_campaign.rs`, `crates/ow-host/src/sim.rs`, `crates/ow-host/src/play.rs`, `crates/ow-host/src/play/drawer.rs`):**
   - Add `StoryAnimRole::Work` (scoring `perch_rummagebody_loop`, `stuck_in_snow_loop`, `pokefire_loop`, `idle_typing_loop`) and `StoryAnimRole::Wave` (scoring `Wave_var1`, `Wave_var2`, `Claptrap_Clap`, `Idle_Attention_var1`), with clean `Work`/`Wave -> Talk -> Idle` fallbacks in `select_story_clip`.
   - Drive Claptrap's Windshear Waste opening progression: `Work` (rummaging in the snow) + periodic 3D-spatialized `Ak_Play_Fol_Claptrap_Rummaging` / `Ak_Play_Seq_Ep01_Claptrap_Shovel_In` foley -> `Wave` + in-person Wwise VO (`Ak_Play_VOCT_Claptrap_Quest_New`) on approach -> `Move` + follow VO (`Ak_Play_VOCT_Claptrap_Quest_During`) -> `Wave`/`Talk` + cycling Wwise VO on `[E]` talk.

## Verification Status

- **Observed on installed game assets (read-only):** `UI_HUD/HUD.swf` `p1.init` Frame 2 module-hide list and Frame 78 sprite timing; `Glacial_Dynamic.upk` Claptrap `AnimSet` sequence names (`perch_rummagebody_loop`, `Wave_var1`, `Talk_Loop`, `move_F_var1`, `Blizzard_Move_F`); `Audio_Banks.pck` and `English(US)/Audio_Banks.pck` Wwise event resolution (`Ak_Play_VOCT_Claptrap_*`, `Ak_Play_Fol_Claptrap_Rummaging`, `Ak_Play_Seq_Ep01_Claptrap_Shovel_In`); real `Glacial_P` doorway walkthrough across terrain seam and carpet threshold.
- **Verified by synthetic tests & live Vulkan host runs:** Persistent window session loader & fullscreen toggle helpers, `p1.init` post-bootup 9-module restoration, sloped terrain seam & thin carpet bevel step-up regression tests, sequential 1-objective tracker & Tactical Map landmark forwarding, `StoryAnimRole::{Work, Wave}` classification/fallback and Claptrap rummage -> wave -> move -> talk state machine, and live 1280x720 Vulkan `Glacial_P` screenshots.
- **UNVERIFIED (host stand-in tuning, not yet confirmed against a live `Borderlands2.exe` session):** Exact `HUD_BOOTUP_DURATION_SEC` (`1.8s`), `STEP_BEVEL_PROBE_UU` (`8.0 uu`), Claptrap wave/follow proximity radii (`235 uu` / `185 uu`), rummaging foley cadence (`2.8s`), and Wwise VO event-to-story-beat pairing.
