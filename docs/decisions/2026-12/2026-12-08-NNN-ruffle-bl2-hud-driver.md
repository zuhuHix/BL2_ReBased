## 2026-12-08: Embedded Ruffle virtual SWF imports and real BL2 `UI_HUD.HUD` driver (U2-RUFFLE-VIRTUAL-IMPORTS-AND-HUD-DRIVER)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `U2-RUFFLE-VIRTUAL-IMPORTS-AND-HUD-DRIVER` (Track U Wave 1 on
`origin/main` `03bf15091`).

### Scope

Upgrades `ow-host::ui::RuffleMoviePlayer` to resolve virtual SWF libraries (`ImportAssets` / `ImportAssets2` and
`loadMovie`, including Scaleform's `/ package/<Package>/<Movie>` convention) without any HTTP server or network
access, extends the injected AVM1 bridge (`__ow_bridge`) with child-key enumeration and bounds queries, and adds
`ow-host::hud_movie` (`Bl2HudState`, `Bl2HudDriver`) to drive Borderlands 2's real `UI_HUD.HUD` Scaleform movie
directly inside embedded Ruffle 0.7.1 over `wgpu`.

Owned files touched:
- `crates/ow-host/src/ui.rs` (`VirtualAssetTable`, URL/Scaleform path normalization, `ImportAssets(2)` and
  `loadMovie` virtual resolution, `NullExecutor` pumping, `UiScaleMode` + `Letterbox::Off`, AVM1 `keys` op,
  `list_keys`, `get_bounds`, `ClipBounds`, additive-safe `UiCompositor::fs_linear_target`)
- `crates/ow-host/src/ui/tests.rs` (unit tests for `VirtualAssetTable`, Scaleform `/ package/` normalization,
  `loadMovie`, `list_keys`, `get_bounds`, and missing/escaping path refusal)
- `crates/ow-host/src/hud_movie.rs` (new: `Bl2HudState`, `Bl2HudDriver`, pure HUD frame/text/weapon/3D-turn helpers)
- `crates/ow-host/src/hud_movie/tests.rs` (new: unit tests for all formulas/escaping/3D projection/diff-skipping +
  `#[ignore]` real `UI_HUD/HUD.swf` 1280x720 `wgpu` smoke test)
- `crates/ow-host/src/lib.rs` (`+1` line: `pub mod hud_movie;`)
- `docs/decisions/2026-12/2026-12-08-NNN-ruffle-bl2-hud-driver.md` (this record)

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-assets/`,
`crates/ow-world/`, `crates/ow-host/src/play.rs`, `crates/ow-host/src/main.rs`, `crates/ow-host/src/overlay.rs`, or
`.github/assets/BL2_ReEngine-logo-512.png`.

### What changed

- **Virtual SWF asset resolution in `crates/ow-host/src/ui.rs`:**
  - Added `VirtualAssetTable` (`Arc<BTreeMap<String, Vec<u8>>>`), `normalize_virtual_asset_key`,
    `movie_virtual_path`, `resolve_virtual_asset_path`, `RuffleMoviePlayer::register_virtual_assets`,
    `clear_virtual_assets`, `virtual_assets`, and `load_with_virtual_assets`, keeping `MoviePlayer::load` 100%
    backwards-compatible.
  - Resolves relative SWF imports (`../SharedWillowComponents/SharedWillowComponents.swf`,
    `../SharedComponents/ConsoleComponents.swf`, `../gfxfontlib.swf`, `gfxfontlib.swf`), root-relative paths, and
    Scaleform's `/ package/<Package>/<Movie>` URLs (raw space and `%20`), rewrites child `GFX`/`CFX` headers to
    `FWS`/`CWS` in memory, and refuses external URL schemes, drive prefixes, and `..` escapes above the virtual root.
  - Note on `ruffle_core 0.7.1` (`aa1deca`): `ruffle_core` does not publicly re-export `url::Url`,
    `url::ParseError`, `async_channel::Receiver`, or `async_channel::Sender` required to name `NavigatorBackend`'s
    trait method signatures without adding direct dependencies to `crates/ow-host/Cargo.toml` (`AGENTS.md` rule 6,
    `tests/crate_edges_test.py`). `RuffleMoviePlayer` therefore resolves and validates every virtual asset through
    in-memory `VirtualAssetTable`, rewrites `ImportAssets(2)` and `loadMovie` URLs in memory to canonical relative
    paths (or a non-escaping sentinel when missing), and backs Ruffle's `NullNavigatorBackend::with_base_path` +
    `NullExecutor` with a scoped per-movie RAII temp staging directory cleaned up automatically on `Drop`. If the
    maintainer later approves exposing `url` and `async-channel` (already in `Cargo.lock`) in `ow-host/Cargo.toml`,
    the internal staging directory can be swapped for a zero-disk `impl NavigatorBackend` with no public API change.
  - Added `PlayerBuilder::with_letterbox(Letterbox::Off)` and `StageScaleMode::ExactFit` default (matching BL2's
    1280x720 Scaleform `exactFit` stage in `docs/verification/ACTION_SKILL_HUD.md`) plus `set_scale_mode`.
  - Extended `__ow_bridge` with `"keys"` (`OP_ENUMERATE2` on target clips) and added `list_keys` and `get_bounds`
    (`ClipBounds`) on `RuffleMoviePlayer`, and pumped `NullExecutor::run()` outside the player mutex across
    `preload`, `run_frame`, `invoke`, and `advance` so virtual `ImportAssets(2)` and `loadMovie` complete
    synchronously in-process.
  - Updated `UiCompositor`'s `fs_linear_target` WGSL shader so additive/super-luminous glow pixels (`tex.rgb > tex.a`
    or `tex.a == 0` with non-zero RGB) are converted to linear and preserved instead of clipped when compositing over
    sRGB targets (`Rgba8UnormSrgb` / `Bgra8UnormSrgb`).
- **Real BL2 HUD driver (`crates/ow-host/src/hud_movie.rs`):**
  - Implemented typed `Bl2HudState` (with `Bl2HudState::from_snapshots` helper for `HudSnapshot`/`LoadoutHudView`)
    and stateful diff-pushing `Bl2HudDriver` driving `_root` / `p1.*` directly on `UI_HUD/HUD.swf` without a browser
    or `harness.swf` wrapper.
  - Boot sequence waits for `_framesloaded >= _totalframes`, jumps `_root` to `"none"` then `"16_9"`, waits for
    `p1._name == "p1"`, hides `p1.bossModule` and unused coop/modal clips that exist under `p1`, sets `p1.character`
    to frame `6` (Maya), loads `UI_HUD_AAIcons/AA-Siren.swf` into `p1.character.cooldown.icon.placeholderTexture`,
    and applies the `hud3d.js` 2D cluster-turn approximation (`HUD_3D_SCALE = 1.095`, `View3DFOV = 70°`) after
    `HUD_3D_SETTLE_SECONDS = 1.0` s so transient boot-in bounds do not displace the action-skill icon.
  - Drives vitals (`p1.health`, `p1.shield`), ammo & crosshairs (`p1.bullets`, `p1.bullets.bullet_c` via `&#160;`
    `htmlText`, `p1.bullets.bullet_icon`, `p1.crosshairs.outer`, `p1.crosshairs.outer.weapon`), grenades
    (`p1.grenades`), XP & level (`p1.xpbar`, `p1.levelClassMod.level`, `p1.levelClassMod.comm`), Maya Phaselock
    (`p1.character.cooldown`, `p1.activeAbility`, `p1.activeAbility.bar`), FFYL & Second Wind (`p1.dying1`,
    `p1.secondwind`), mission tracker (`p1.MissionNotifications.Module1..6`), use prompt (`p1.tools` / `desc`), and
    feedback (`p1.dmg_u/r/d/l`, `p1.levelup`), skipping AVM1 calls when quantized frames and formatted strings are
    unchanged.

### Verification and status

- **Confirmed live in the running game (prior captures in `docs/verification/HUD_PARITY.md` and
  `docs/verification/ACTION_SKILL_HUD.md`, 2026-10-22):** Maya `p1.character` frame `6`, `AA-Siren` icon target,
  Phaselock emblem/bar and cooldown frame formulas, rounded health/shield integer texts, U+00A0 no-break-space ammo
  and grenade ratios, zero-padded 2-digit level text, Pistol (`3/9/3`) and Shotgun (`7/17/5`) frames, and `1280x720`
  `exactFit` / `16_9` layout.
- **UNVERIFIED (host approximations / bench readings; no `bl-sdk` real-game session was run on this lane):**
  non-Pistol/Shotgun weapon HUD frames (`Smg`, `AssaultRifle`, `SniperRifle`, `Launcher`), firing crosshair bloom
  widening (`crosshair_bloom`), the `1.095` 2D affine cluster-turn stand-in (`project_turned_clip`), FFYL / Second
  Wind / mission tracker / use prompt / hit arrow / level-up / unused panel visibility rules, and `RuffleMoviePlayer`
  embedded rendering parity against Scaleform.
- **Automated build & tests (Windows, Rust `1.96.0`, base `origin/main` `03bf15091`):**
  - `cargo build --workspace --locked -j 8`: exited 0 (`0 warnings`).
  - `cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,487 passed / 0 failed / 67 ignored` across 48 test
    suites (`ow-host`: `345 passed / 0 failed / 31 ignored`, including 2 new `ui::tests` virtual-asset/bridge tests
    and 5 new `hud_movie::tests` unit tests).
  - `cargo test -p ow-host --locked -j 8 -- --ignored ui::tests hud_movie::tests`: `2 passed / 0 failed` (`1.44 s`),
    driving real converted `local/ui/run/UI_HUD/HUD.swf` + virtual component/font/icon libraries on `wgpu` at
    `1280x720` with `0` `wgpu` validation errors.
  - `python tests/crate_edges_test.py`: `20/20 OK`.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: verified post-commit.
  - `python tools/decisions_index.py --root . --check --baseline origin/main --at HEAD`: verified post-commit (only
    literal `NNN` placeholder warning expected until hub numbering).
- **Visual validation (offscreen `wgpu` `1280x720`, real `local/ui/run/UI_HUD/HUD.swf` composited via `UiCompositor`):**
  - Inspected composited PNGs for both Maya Level 8 Phaselock Ready (pistol) and Phaselock Active (shotgun) states
    (temporary PNGs written outside git and deleted after inspection): confirmed crisp health/shield/XP/ammo/grenade
    bars, WillowBody typography via imported `gfxfontlib.swf`, no-break-space ammo text, Pistol vs Shotgun crosshairs
    and ammo icons, Mission Tracker (`Plan B` / `Talk to Scooter`), green ready Siren icon switching to gold flames,
    and magenta/cyan draining Siren Phaselock emblem with zero dark alpha fringes.
- **Runtime / gameplay validation:** not run in interactive `--play` window (wiring `Bl2HudDriver` into `play.rs` /
  `main.rs` belongs to lane U3). Real-game `bl-sdk` session: not run.

### Sensitive files touched

None (`Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `rust-toolchain.toml`,
`crates/ow-container/`, `crates/ow-package/`, and `src/` were not modified).
