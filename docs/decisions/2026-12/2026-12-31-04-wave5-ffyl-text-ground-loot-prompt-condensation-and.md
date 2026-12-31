## 2026-12-31: Wave 5 UI & world parity (FFYL prompt text, ground-loot prompt condensation, Sanctuary Mission Log)

AI-assisted (Antigravity / Gemini 4 Neon).

### Context

A live 1280×720 GPU audit of all 10 Sanctuary UI modal/FFYL states (`Fast Travel`, `Pause`, `Ammo Vendor`,
`Weapons Vendor`, `Mission Log`, `Map`, `Inventory`, `Skills`, `Badass Rank`, `FFYL`) against
`local/realgame/full_parity_ref/02..11_real_*.png`, plus live world walkthrough captures of `Sanctuary_P`
Plaza, `SouthernShelf_P` (Liar's Berg approach), and `Ice_P` (Three Horns Divide), confirmed near-parity on
Fast Travel, Pause, Vendors, Map, Inventory, Skills, Badass Rank, and world scenes, while surfacing three
concrete UI defects.

### Changes

1. **FFYL bleedout bar subtitle (`crates/ow-host/src/hud_movie/driver_core.rs`):**
   - When `state.injured_tip` was `None`, `p1.dying1.suicide` retained the authoring placeholder
     `"Get a Kill to Revive!"` from `UI_HUD/HUD.swf` instead of the game's localized uppercase string
     `GET A KILL TO REVIVE` (`WillowGame.int` `InjuredTooltipString1`, confirmed in
     `local/realgame/full_parity_ref/11_real_ffyl.png`).
   - Updated `Bl2HudDriver::sync_state` to write `desired_down.tip.as_deref().unwrap_or("GET A KILL TO REVIVE")`
     to `p1.dying1.suicide` whenever `down_phase` is `Downed` or `BleedingOut`.

2. **Ground-loot `p1.tools` prompt condensation when comparison card is visible (`crates/ow-host/src/hud_movie/driver_core.rs`):**
   - Aiming at a weapon inside an opened Hyperion chest emitted a 60+ character string
     (`[E] PICK UP [LEGENDARY] ... | HOLD [E] EQUIP`) into `p1.tools.desc`, extending across the right side of
     the HUD and overlapping the compact right-hand ground-loot comparison card (`p1.outerequip`), which
     already displays the item's full name, rarity, manufacturer, and stats.
   - When `self.desired_ground_loot_card` is visible and `state.use_prompt` is a `"pickup"` or `"guns"` prompt
     without an active `"%"` hold-progress readout, `Bl2HudDriver::sync_state` now condenses `p1.tools.desc` to
     the card's concise `action_prompt` (falling back to `"[E] PICK UP"` / `"[E] EQUIP"`), keeping the prompt
     cleanly separated from the comparison card (`UNVERIFIED` host layout condensation).

3. **Sanctuary hub Mission Log fallback while Marcus's side mission is `NotStarted` (`crates/ow-host/src/play/simulation.rs`, `crates/ow-host/src/play/world_impl_a.rs`):**
   - On `Sanctuary_P`, `SanctuaryFireMissionState` starts in `NotStarted`, causing `PlayWorld` to emit an empty
     `MissionLogTabView` (`"No Current Missions"`) even though Fast Travel and Pause already advertised the
     available Sanctuary mission.
   - When `sanctuary_mission.stage() == NotStarted` and `early_campaign` is active on a Sanctuary hub map,
     `PlayWorld` now routes through `build_generic_mission_log_view` to populate the Sanctuary Mission Log with
     the available Sanctuary mission title, `"Talk to Marcus"` objective, level, rewards, and any completed
     opening missions from `early_campaign` save state (preserving `SanctuaryFireMissionState::to_mission_log_view`
     and headless unit tests without `early_campaign` unchanged; `UNVERIFIED` host mission-log fallback).

### Verification

- **Synthetic unit tests (automated):**
  - Strengthened `bl2_hud_state_defaults_and_ffyl_second_wind_sync_handle_present_and_missing_clips` (`p1.dying1.suicide.text == "GET A KILL TO REVIVE"`).
  - Strengthened `sync_ground_loot_card_drives_outerequip_stat_rows_arrows_and_hides_cleanly` (verbose pickup prompt condensed cleanly to `"[E] PICK UP"` with zero diff-skip regression).
  - Added `wave5_sanctuary_hub_mission_log_populates_available_fire_mission_when_not_started`.
- **Live GPU 1280×720 visual re-verification (real install, host run — not live-game parity):**
  - `06_status_missions_end.png`: `MY MISSIONS (Region)` displays `Sanctuary` -> `Rock, Paper, Genocide: Fire Weapons!`, `[ ] Talk to Marcus`, `17 XP`, and `Level 8` XP bar.
  - `08_sanctuary_chest_loot_end.png`: `[E] PICK UP | HOLD [E] EQUIP` sits cleanly clear of the right-hand `DAHL` item card alongside the vertical Legendary loot beam.
  - `11_ffyl_end.png`: `FIGHT FOR YOUR LIFE!` red bleedout bar displays uppercase `GET A KILL TO REVIVE` matching `11_real_ffyl.png`.
- **Unverified items:** host ground-loot `p1.tools` condensation rule and Sanctuary hub pre-accept Mission Log fallback remain `UNVERIFIED` against live-game internal state transitions.
