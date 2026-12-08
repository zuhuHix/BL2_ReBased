## 2026-12-08: Wire real Borderlands 2 Scaleform `UI_HUD.HUD` into `ow-host --play` (U4-PLAY-BL2-HUD-WIRING)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `U4-PLAY-BL2-HUD-WIRING` (Track U Wave 2 on `origin/main` `e3d9b8918`,
building directly on U1 `ow_assets::swf_movie` and U2 `ow_host::ui` virtual assets + `ow_host::hud_movie::Bl2HudDriver`).

### Scope

Replaces the homemade 5x7 pixel-font overlay HUD in zero-flag windowed `ow-host --map <MAP> --play` with Borderlands 2's
real Scaleform `UI_HUD.HUD` Flash movie extracted and converted directly from the player's installed `.upk` packages and
composited natively over the 3D scene via embedded Ruffle 0.7.1 + `wgpu` (`UiCompositor`). Keeps `--ui-swf FILE`
(custom SWF override), adds `--no-ui` (explicit fallback to `overlay.rs`), and leaves `--walk` and `--slice-gate`
(headless and `--windowed`) untouched.

Owned files touched:
- `crates/ow-host/src/args.rs` (`--no-ui` flag on `Command::Play`, mutual exclusion with `--ui-swf`, CLI tests)
- `crates/ow-host/src/sim.rs` (`LoadoutHudView` extended with `weapon_family`, `ammo_reserve`, `crosshair_bloom`, and
  `phaselock` while staying `Send`)
- `crates/ow-host/src/hud_movie.rs` (`Bl2HudState::from_play_snapshots`, Level 8 Maya play fallback constants and
  `fallback_ammo_reserve`, `Bl2HudDriver::sync_after_advance`, `HUD_3D_SETTLE_SECONDS = 1.5`, `HUD_PREWARM_FRAMES = 55`)
- `crates/ow-host/src/hud_movie/tests.rs` (unit tests for `from_play_snapshots` fallback vs live `GameplayWorld`
  priority and `sync_after_advance` settle behavior; updated GPU smoke test frame count to `HUD_PREWARM_FRAMES`)
- `crates/ow-host/src/play/ui_layer.rs` (`WindowedUiLayer::with_bl2_hud`, `with_bl2_hud_movie`, `has_bl2_hud`,
  `is_bl2_hud_ready`, `bl2_hud_driver`, `encode_with_bl2_hud`, `load_with_virtual_assets` + `ExactFit` + 55-frame
  attach pre-warm)
- `crates/ow-host/src/overlay.rs` (`rects_first_person_gated` suppressing fallback crosshair/bars/bitmap panel when
  BL2's real HUD is active, plus unit test)
- `crates/ow-host/src/play.rs` (`PlayWorld` firing `crosshair_bloom` kick/decay/slot-reset, `build_loadout_hud` fields,
  `PlayDrawer::encode` and `PlayDrawer::shoot` driving `Bl2HudState::from_play_snapshots` and gating `overlay.rs`)
- `crates/ow-host/src/play/sync_tests.rs` (loadout/bloom/Phaselock/overlay-gate assertions + new U4 test)
- `crates/ow-host/src/main.rs` (zero-flag windowed `--play` auto-loading via `ow_assets::swf_movie::convert_hud_bundle`
  with `Localization/INT` discovery, graceful fallback to `overlay.rs`, and `--no-ui` / `--ui-swf` routing)
- `docs/decisions/2026-12/2026-12-08-NNN-play-bl2-scaleform-hud-wiring.md` (this record)

No edits were made to `crates/ow-world/`, `crates/ow-host/src/world.rs`, `crates/ow-host/src/world/*`, `Cargo.toml`,
`Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`, `crates/ow-package/`, `src/`, or
`.github/assets/BL2_ReEngine-logo-512.png`.

### What changed

- **Zero-flag native HUD auto-load (`main.rs` + `play/ui_layer.rs`):**
  - Windowed `--play` (without `--no-ui` and without `--ui-swf`) locates `<install>/WillowGame/Localization/INT` alongside
    `CookedPCConsole` when present, calls `ow_assets::swf_movie::convert_hud_bundle(&install.cooked, loc_dir.as_deref())`
    (~235–260 ms in release on installed Sanctuary), logs a single diagnostic line, and passes `bundle` into
    `WindowedUiLayer::with_bl2_hud(bundle)` -> `RuffleMoviePlayer::load_with_virtual_assets` with `UiScaleMode::ExactFit`.
  - If an install lacks `UI_HUD` or conversion fails, `ow-host` logs the reason and falls back cleanly to `overlay.rs`.
  - `--ui-swf FILE` continues loading caller-provided SWF movies without `Bl2HudDriver`; `--no-ui` explicitly disables
    Ruffle UI in windowed `--play` and renders `overlay.rs`.
- **Pre-warm & 3D cluster-turn settle fix (`hud_movie.rs` + `play/ui_layer.rs`):**
  - Visual inspection of live Sanctuary captures and `p1.character.getBounds()` measurements showed `UI_HUD.HUD` plays
    a ~1.3 s boot-in animation (`"INITIALIZING..."` text plus a white cross flare on `p1.character` whose local bounds
    span `~1040 px` at frame 0 and `~585 px` at `t = 1.0 s` before settling to `73.25 px` by `1.5 s`). Applying
    `apply_hud_3d_turn` while the flare was active shifted `p1.character._x` to `-154.75` instead of `-114.0`, clipping
    the Siren icon off the left edge.
  - Raised `HUD_3D_SETTLE_SECONDS` to `1.5` and added a 55-frame (`~1.83 s` at 30 fps) pre-warm loop in
    `WindowedUiLayer::attach` (CPU timeline step only, no GPU draw) with initial Level 8 Maya state so `"INITIALIZING..."`,
    the white cross flare, `AA-Siren.swf` loading, and `apply_hud_3d_turn` all complete on settled bounds before Frame 1.
- **Per-frame live HUD state & fallback overlay suppression (`play.rs` + `hud_movie.rs` + `overlay.rs`):**
  - `PlayWorld` tracks firing `crosshair_bloom` (kicked per weapon family on fire, decayed at `2.8 / s`, reset on slot
    switch) and publishes `weapon_family`, `ammo_reserve`, `crosshair_bloom`, and `phaselock` (`PhaselockHudState`) on
    `LoadoutHudView`.
  - `Bl2HudState::from_play_snapshots` prefers live `GameplayWorld` `HudSnapshot` values (`health`, `max_health`,
    `shield`, `max_shield`, `ammo_total`, `down_phase`, `phaselock`, `target_prompt`, `mission_status`) whenever live,
    and supplies clean Level 8 Maya stand-in defaults (`health = 220 / 220`, `shield = 180 / 180`, `grenades = 3 / 3`,
    `level = 8`, `xp = 0.35`, and `fallback_ammo_reserve` per weapon family so `<mag> / <reserve>` renders as e.g.
    `29 / 210` instead of bare `29`) when `GameplayWorld` is unavailable.
  - `WindowedUiLayer::encode_with_bl2_hud` advances the movie once per frame (skipping legacy `ow_hud.*` variable pushes
    for the BL2 HUD handle) and calls `Bl2HudDriver::sync_after_advance`.
  - `PlayDrawer::encode` and `PlayDrawer::shoot` gate `overlay::rects_first_person_gated` with
    `show_fallback_hud = !bl2_hud_ready`, completely removing the homemade 5x7 bitmap box, legacy status bars, and
    duplicate 2D crosshair whenever BL2's real HUD is active.

### Verification and status

- **Confirmed live in the running game (prior captures in `docs/verification/HUD_PARITY.md` and
  `docs/verification/ACTION_SKILL_HUD.md`, 2026-10-22):** Maya `p1.character` frame `6`, `AA-Siren.swf` icon target,
  Phaselock emblem/bar and cooldown frame formulas, rounded health/shield integer texts, U+00A0 no-break-space ammo and
  grenade ratios, zero-padded 2-digit level text, Pistol (`3/9/3`) and Shotgun (`7/17/5`) frames, and `1280x720`
  `exactFit` / `16_9` layout.
- **UNVERIFIED (host approximations / stand-ins; no `bl-sdk` real-game session was run on this lane):**
  - Level 8 Maya fallback vitals/progression (`220` health, `180` shield, `3 / 3` grenades, `LV 08`, `35%` XP) and
    `fallback_ammo_reserve` per weapon family when `GameplayWorld` is absent.
  - Firing `crosshair_bloom` kick/decay tuning and non-Pistol/Shotgun weapon HUD frames.
  - 55-frame attach pre-warm (`HUD_PREWARM_FRAMES`) and 2D affine 3D cluster-turn stand-in (`HUD_3D_SCALE = 1.095`).
- **Automated builds & tests (Windows, Rust `1.96.0`, Temurin JDK `21.0.13+9`, base `origin/main` `e3d9b8918`):**
  - `cargo build --workspace --locked -j 8`: exited 0 (`0 warnings`).
  - `cargo build --release -p ow-host --locked -j 8`: exited 0 (`0 warnings`).
  - `cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,500 passed / 0 failed / 68 ignored` across 48 suites
    (`0 warnings`).
  - `cargo test -p ow-host --locked -j 8 -- --ignored ui::tests hud_movie::tests anim::gpu vfx::tests bsp_draw::tests terrain_draw::tests render::tests`: `17 passed / 0 failed` (`0` `wgpu` validation errors).
  - `python tests/crate_edges_test.py`: `20/20 OK`.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD` and
    `python tools/decisions_index.py --root . --check --baseline origin/main --at HEAD`: verified post-commit.
- **Visual validation (installed BL2 `Sanctuary`, release `ow-host.exe`, `1280x720`, NVIDIA GeForce RTX 5070 Ti Vulkan,
  ~60 FPS median `16.15-16.40 ms`, 0 skipped frames, temporary PNGs inspected and deleted outside git):**
  - Pistol Slot 1 idle (Phaselock READY): verified unclipped green Siren icon above cyan shield (`180`) and red health
    (`220`) bars bottom-left, `LV 08` + 35% XP bar bottom-center, `3 / 3` grenades + `29 / 210` Pistol bar & icon
    bottom-right, real BL2 pistol crosshair center, zero `"INITIALIZING..."` or flare artifacts, and zero legacy bitmap box.
  - Phaselock ACTIVE (`F`): verified gold flames Siren icon (frame `2`), bright magenta/cyan Siren eye emblem draining
    above XP bar (`p1.activeAbility` frame `3`), glowing purple Phaselock orb in Sanctuary, and Maya's raised hand.
  - Shotgun Slot 4 firing (`slot 4` + `fire`): verified circular BL2 shotgun crosshair widened with bloom, shotgun shell
    icon, ammo dropped to `4 / 80`, and 8-pellet bullet tracers + impact sparks.
  - `--no-ui` fallback: verified Ruffle UI disabled and legacy `overlay.rs` panel rendered cleanly.
- **Runtime / gameplay validation (installed BL2 under `tools/ue_lock.ps1`):**
  - `ow-host --game <BL2> --walk`: exited 0 (`PASS`, `fell through: false, stuck: false`, `3562.2 uu`, `1050` ticks,
    digest `fd6551c9598c8ec7`).
  - `ow-host --slice-gate --game <BL2>` (headless): exited 0, `14/14 ok (notyet 0, error 0)`, `X = 14.000/14 = 100.0%`.
  - Real-game `bl-sdk` session: not run.

### Sensitive files touched

None (`Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `rust-toolchain.toml`,
`crates/ow-container/`, `crates/ow-package/`, and `src/` were not modified).
