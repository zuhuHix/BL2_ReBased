## 2026-12-31: Wave 9 — Tactical Map yellow player arrow, Fast Travel selected/current pin aggregation & clean footer, Lv 8 Sanctuary mission scaling, and HUD moneyRemoval cleanup

AI-assisted (Antigravity / Gemini 4 Neon).

### Why

Side-by-side live GPU audits comparing `ow-host --play` in `Sanctuary_P` against real BL2 references (`02_real_fast_travel_menu.png`, `06_real_status_missions.png`, `07_real_status_map.png`) found four visual/UI fidelity gaps:

1. **Status Map player arrow rendered solid black (`#081115`) instead of bright yellow (`#FFCC00`):** `Bl2MapDriver::sync_landmarks` calls `map.addLandmark` (`duplicateMovieClip`) inside `sync_after_advance` after `player.advance()`. Direct Frame-1 shapes (`Shape 420` black outline) rendered immediately while nested child `MovieClip` sprites (`Sprite 480` `tintme_NO`, carrying the yellow `#FFCC00` `Shape 421` fill) had not yet entered Frame 1 before event-driven idle caching froze the texture.
2. **Fast Travel Pandora map pin for `Sanctuary` stayed plain cyan and the footer prepended a host debug banner:** Multiple installed destinations (`Sanctuary_P` and `SanctuaryAir_P`) resolve to the same `teleport.maps.Sanctuary` blob, so the later non-selected alias overwrote `selected`/`is_current` back to `"Up"` and cleared `markAsCurrentLocation`. Additionally, `currentLocationAndWaypoint` (`Sprite 10`) uses child clips (`currentLocation` / `currentWaypoint`) rather than frame labels, and the footer prepended `"CURRENT LOCATION (Self-travel disabled) | "` instead of the clean live BL2 `[Enter] Travel  [Escape] Close  [Q] Sort` bar.
3. **Sanctuary Mission Log showed `LEVEL: 1 / DIFFICULTY: TRIVIAL` for `"Rock, Paper, Genocide: Fire Weapons!"`:** The `NotStarted` mission entry used its raw level `1` instead of scaling to Maya's Sanctuary campaign level (`8`), whereas live BL2 (`06_real_status_missions.png`) displays green `LEVEL: 8` / `DIFFICULTY: NORMAL`.
4. **HUD `moneyRemoval` red starburst clip could linger after the respawn fee popup closed:** `sync_cash_delta` hid the cash-delta text on close without explicitly hiding `p1.moneyRemoval._visible`.

### What changed

- `crates/ow-host/src/map_movie.rs`: In `sync_landmarks`, capture whether `upsert_landmark` inserted or re-layered the player/non-player landmark and bump `settle_frames_remaining = settle_frames_remaining.max(2)` so nested Ruffle child sprites (`tintme_NO`) execute Frame 1 before idle caching freezes the map texture. Added synthetic test `inserting_or_relayering_player_landmark_bumps_settle_frames_for_nested_sprites`.
- `crates/ow-host/src/fast_travel_movie.rs`:
  - Aggregate desired `CachedPinState` per resolved map blob in a `BTreeMap` (`selected |=`, `is_current |=`, `is_waypoint |=`, `disabled &=`) so duplicate aliases (`Sanctuary_P` + `SanctuaryAir_P`) never clobber the active/current pin, hide unlisted `BASE_PANDORA_MAP_BLOBS`, and drive `currentLocationAndWaypoint.currentLocation._visible` / `currentWaypoint._visible` directly.
  - Keep the clean live BL2 `[Enter] Travel  [Escape] Close  [Q] Sort` footer when highlighting `CurrentLocation`.
  - Added synthetic test `duplicate_map_blob_aliases_aggregate_selected_and_current_without_clobber` and assertions in `real_install_fast_travel_movie_boots_and_syncs_headless`.
- `crates/ow-host/src/play/world_impl_a.rs`: Scale `mission_level = m.mission_level().max(self.player_level.max(1))` when building Status Missions entries (`UNVERIFIED` general playthrough scaling rule; confirmed against `06_real_status_missions.png` for Sanctuary Lv 8).
- `crates/ow-host/src/hud_movie/driver_sync.rs` & `crates/ow-host/src/hud_movie/sl2_down_hud_tests.rs`: Explicitly set `p1.moneyRemoval._visible = false` when `cash_closing` fires, and assert it in `show_training_text_and_cash_delta_drive_native_clips_and_expire_cleanly`.

### Verification status

- **Confirmed visually against real BL2 captures (`local/realgame/full_parity_ref/`):**
  - Tactical Map player arrow (`#FFCC00` yellow fill + black outline) matches `07_real_status_map.png`.
  - Status Missions `LEVEL: 8` / `DIFFICULTY: NORMAL` matches `06_real_status_missions.png`.
  - Fast Travel selected gold beacon + blue player-diamond icon on `Sanctuary` and clean `[Enter] Travel  [Escape] Close  [Q] Sort` footer match `02_real_fast_travel_menu.png`.
- **UNVERIFIED:** General playthrough/TVHM mission-level scaling formula across all 82 maps beyond the Sanctuary Lv 8 reference, and exact `moneyRemoval` outro tween timing on the real game.
