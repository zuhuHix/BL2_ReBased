## 2026-12-15: Perfection Wave — Runtime Day/Night Matinee, Startup Globals, Cascade Particle Extraction & Ch.2/Ch.3 Anchors

AI-assisted (Antigravity / Gemini 4 Neon).

### Context

Following the 2026-12-15 live `Borderlands2.exe` `bl-sdk` observation session on `Glacial_P`
(`docs/decisions/2026-12/2026-12-15-01-glacial-live-bl2-fog-sky-vfx-parity.md`, PRs `#1200` and `#1201`),
several host subsystems still relied on `UNVERIFIED` stand-in tables or static lighting snapshots instead of
decoding the installed game's cooked `.upk` data at runtime:

1. **Pandora Day/Night Matinee & `PostProcessVolume.Priority` (PR `#1203`, PERF-1)**:
   - `*_Light.upk` levels drive sun, sky hemisphere, fog, and sky time-of-day curves via `InterpData` Matinee
     tracks (`InterpTrackColorProp` / `InterpTrackFloatProp` / `InterpTrackFloatMaterialParam`).
   - `PostProcessVolume` selection previously ignored UE3 `Priority`, allowing lower-priority `*_Light` volumes to
     shadow higher-priority persistent volumes (confirmed live on `Glacial_P`).
2. **`Startup.upk` `GlobalsDefinition` (PR `#1202`, PERF-2)**:
   - Loot beam / UI card rarity colors and level-difference combat damage scaling used `UNVERIFIED` stand-in tables
     instead of reading `RarityLevelColors`, `PlayerDamage`, and `AIDamage` from `Startup.upk` at runtime.
3. **Cascade Particle Module Extraction & Beacon Bloom (PR `#1204`, PERF-3)**:
   - Ambient `Engine.Emitter` visuals relied solely on name heuristics instead of decoding `ParticleModule*`
     (`InitialColor`, `ColorOverLife`, `InitialSize`, `Lifetime`, `Spawn`, `InitialVelocity`) from cooked level
     packages.
   - Claptrap's cyan antenna beacon and eye HDR emissives were dimmer than observed in live `Borderlands2.exe`.
4. **Chapter 2/3 Cooked Anchors, HUD `p1.tools` Clipping & Sanctuary HUD Sync (PR `#1205`, PERF-4)**:
   - Chapter 2 (`SouthernShelf_P`) and Chapter 3 (`Ice_P`) landmarks still used spawn-relative fallback offsets.
   - In `UI_HUD/HUD.swf`, `p1.tools` has a downward skew that crossed into `Hud3dWarp`'s right-cluster rect
     `[840, 470, 1280, 720]`, clipping the trailing glyph of `[E] Talk to Claptrap`, and `p1.tools.desc` own String
     properties shadowed the child `EditText` DisplayObject across repeated prompt transitions.
   - `Sanctuary_P` applied Level 8 sandbox weapons while skipping HUD Level/HP synchronization.

## Decision

Keep all game-derived values strictly out of tracked source files (zero hardcoded RGB tables, Matinee keyframes, or
map coordinates) and decode them dynamically from the user's locally installed `.upk` packages at runtime:

- **PERF-1 (`crates/ow-host/src/daynight.rs`, `lighting.rs`, `render.rs`)**:
  - Decode `InterpData` Day/Night Matinee tracks from loaded `*_Light` packages at runtime and sort
    `PostProcessVolume` candidates by UE3 `Priority` (descending) before deterministic tie-breaking.
  - Apply the initial Matinee sample on load for `Glacial_P` (`GLACIAL_INITIAL_CYCLE_FRACTION = 0.36`, matching the
    2026-12-15 live `Borderlands2.exe` twilight capture) and advance presentation-only Day/Night lighting smoothly in
    `PlayDrawer::encode` without mutating `PlayWorld` simulation ticks (`--walk` and `--slice-gate` stay bit-identical).
- **PERF-2 (`crates/ow-host/src/loadout.rs`, `loot.rs`, `play/combat.rs`, `main.rs`)**:
  - Load `GlobalsDefinition` from `Startup.upk` once per process in `main.rs` via `load_cooked_globals_data` and
    `install_cooked_globals` before spawning startup loadout workers.
  - Keep UI/card rarity colors in sRGB `[0..1]` (`rarity_srgb_f32_for_band`) and HDR 3D loot beams in linear RGB
    (`rarity_linear_color_for_band_with`), with thread-local test isolation under `#[cfg(test)]`.
- **PERF-3 (`crates/ow-host/src/ambient_vfx.rs`, `story_actors.rs`)**:
  - Decode cooked Cascade `ParticleModule*` distributions and baked `LookupTable` arrays for placed `Engine.Emitter`
    actors, falling back to `UNVERIFIED` heuristics only when cooked modules are absent.
  - Boost Claptrap's antenna beacon and eye HDR emissives to reproduce the cyan bloom seen in live `Borderlands2.exe`.
- **PERF-4 (`crates/ow-host/src/early_campaign.rs`, `ui.rs`, `hud_movie.rs`, `play.rs`, `play/ui_layer.rs`, `main.rs`)**:
  - Dynamically discover Chapter 2 (`SouthernShelf_P`) and Chapter 3 (`Ice_P`) story anchors from loaded `.upk`
    packages in `main.rs` and wire them into `PlayWorld::with_cooked_chapter2_anchors` / `with_cooked_chapter3_anchors`.
  - Add AVM1 `ActionDelete` (`0x3A`) `RuffleMoviePlayer::delete_variable` so `Bl2HudDriver::sync_state` deletes any
    shadowing own String property `p1.tools["desc"]` before configuring `wordWrap = false` and `autoSize = "left"` on
    the child `EditText`, and tighten `WindowedUiLayer::gameplay_hud_warp()`'s right-cluster rect to
    `[860, 520, 1280, 720]` so skewed `p1.tools` prompts remain unclipped.
  - Synchronize `Sanctuary_P`'s sandbox Level 8 / 213 HP profile into HUD snapshots while keeping bare `PlayWorld::new`
    (`--slice-gate`, `--walk`) untouched.

## Verification & Honest Status

- **Live-confirmed in `Borderlands2.exe` (`2026-12-15` `bl-sdk` session)**:
  - `Glacial_P` `PostProcessVolume_0` (`priority = 1.0`) winning over `Glacial_Light.PostProcessVolume_0` (`priority = 0.0`).
  - `Glacial_P` twilight arctic lighting mood (`GLACIAL_INITIAL_CYCLE_FRACTION = 0.36` fitted to the live capture) and
    radiant cyan Claptrap antenna glow.
- **Verified against local installed packages (read-only)**:
  - `Glacial_Light.upk` (12/12 Day/Night curves), `SouthernShelf_Light.upk`, `Ice_Light.upk`, and `Sanctuary_Light.upk`.
  - `Startup.upk` `GlobalsDefinition` (`18` rarity colors, `19` player damage entries, `16` AI damage entries).
  - Cascade module decoding on `23/23` placed `Glacial_P` emitters and `42/42` `Sanctuary_P` emitters.
  - Local `UI_HUD/HUD.swf` Ruffle `wgpu` verification confirming `[E] Talk to Claptrap` renders unclipped under
    `[860, 520, 1280, 720]`.
- **Remains `UNVERIFIED` in the running game**:
  - Real-time Pandora Day/Night cycle pacing (`DEFAULT_PANDORA_DAY_REAL_SECONDS = 1440 s`) and sky shader tint blend.
  - Runtime behavior of `RarityLevelColors` tier mapping, level-difference combat damage scaling, Cascade runtime
    emission parity, Chapter 2/3 dynamic anchor gameplay sequencing, `p1.tools` dynamic `autoSize`/`wordWrap` sizing,
    and `Sanctuary_P` Level 8 sandbox HUD profile sync.
