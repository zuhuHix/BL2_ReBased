## 2026-12-07: Play mode Maya 4-slot rolled weapon loadout, gestalt part extraction, weapon feel, and Phaselock state (G3-PLAY-LOADOUT-AND-ROLL)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `G3-PLAY-LOADOUT-AND-ROLL` (Track G Wave 1 on `origin/main`
`4c01ba16a85396e04ca17f6aea9d86b515357463`).

### Scope

Adds `crates/ow-host/src/loadout.rs` (and synthetic unit tests in `crates/ow-host/src/loadout/tests.rs`, wired into
`crates/ow-host/src/lib.rs` with a single `pub mod loadout;` line) so Wave 2 (`G4`) can give Maya a live,
4-weapon rolled Borderlands 2 loadout in `ow-host --play` from the player's own installed `.upk` packages using the
existing `ow-items`, `ow-balance`, `ow-defs`, `ow-inventory`, `ow-world`, and `ow-host::weapon` crates.

Owned files only: `crates/ow-host/src/loadout.rs`, `crates/ow-host/src/loadout/tests.rs`, `crates/ow-host/src/lib.rs`
(+1 line after `pub mod bsp_draw;`), and this decision file. No edits were made to `Cargo.toml`, `Cargo.lock`,
`THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`, `crates/ow-package/`, `src/`, or any other crate.

### What changed

- **Starter 4-slot rolled weapon loadout (`roll_starter_loadout`, `roll_starter_loadout_with_report`,
  `LoadoutConfig`, `WeaponFamily`):**
  - Scans `Startup.upk` when present (fast base-game weapon balance path) or all `.upk` files directly in a cooked
    test folder, builds a `Registry` and `RollData`, and rolls up to 4 real weapons across distinct families
    (`Pistol`, `Smg`, `AssaultRifle`, `Shotgun`, with fallback to `SniperRifle` / `Launcher`) using deterministic
    `u64` seed mixing into per-slot `CrtRand` seeds (`ow_items::roll::roll` in `ParityMode::Reference` for offline
    name-part selection without a pre-instantiated world weapon).
  - Supports a single `--weapon FILE` (`WeaponSpec`) override in slot 0, filling remaining slots from distinct
    weapon families.
  - Evaluates each rolled weapon via `crate::weapon::evaluate` (full `ow_world::World` + `instantiate_stats`
    evaluation) with automatic fallback to `ow_items::stats::weapon_attributes` when a partial/synthetic package
    directory lacks full `WillowGame.upk` reflection, and degrades gracefully without inventing game data when
    packages or balances are unavailable.
  - Populates `LoadoutSlot` with `display_name`, `manufacturer`, `weapon_type`, `rarity_name`, `rarity_color`
    (**UNVERIFIED** host display palette), `level`, `stats` (`WeaponStats`), `gestalt_def_path`, `gestalt_fragments`,
    `skin_material_path`, live per-slot `gun: crate::weapon::Gun`, and optional `balance_path` / `weapon_type_path`.
- **Gestalt part and skin material extraction (`GestaltParts`, `extract_gestalt_parts_from_data`,
  `extract_gestalt_parts_from_package`):**
  - Reads `WeaponTypeDefinition.GestaltMesh` for `gestalt_def_path`.
  - Walks the 9 weapon part slots in `ow_inventory::equip::natives::WEAPON_ALL_PARTS` order (skipping `_None`
    placeholder parts), honouring `bIsGestaltMode` (class default `true` when untagged in cooked tag streams,
    **UNVERIFIED**), `GestaltModeSkeletalMeshName` (when `bIsGestaltMode == true`), `NongestaltSkeletalMesh` short
    name (when `bIsGestaltMode == false`, matching `ow_inventory::gestalt`), and
    `AdditionalGestaltModeSkeletalMeshNames` (both static-array and list forms, deduplicated while preserving walk
    order, filtering out `"None"`).
  - Reads `MaterialPartDefinition`'s `GestaltModeMaterial` first, falling back to `Material`, into
    `skin_material_path`.
- **Loadout controller (`PlayLoadout`):**
  - Holds `slots: Vec<LoadoutSlot>` and `active: usize`, supporting `select_slot(index)` (out-of-range clamped to
    the last valid slot), 1-based `select_key(1..=4)`, wrap-around `cycle(delta)` (mouse wheel / `Q`),
    `active_slot()`, `active_slot_mut()`, `hud_summary()`, and `hud_summary_with_phaselock(...)`.
  - Switching slots cleanly aborts any in-progress reload on the outgoing slot (`Gun::abort_reload`) while
    preserving every slot's magazine count; re-selecting the already active slot is a no-op and does not interrupt
    reload.
- **First-person weapon feel (`WeaponFeel`):**
  - Deterministic critically-damped springs (`ow_core::num::exp_f64` closed-form decay, unconditionally stable for
    any finite `dt >= 0`) driving `kick_fire(weapon_type)` (family-scaled kickback + pitch kick + alternating micro
    roll/yaw), `kick_equip()` (weapon-raise dip on slot switch), grounded walk bob (`bob_offset`, attenuated when
    aiming and decaying to zero when stopped or airborne via `ow_core::num::{sin_f64, cos_f64}`), and
    `reload_offset(reload_progress)`.
  - `local_offset() -> ([f32; 3], [f32; 3])` returns position offset in uu and `(pitch, yaw, roll)` radians with
    strict finite-float clamping.
- **Host-side Phaselock play controller (`PhaselockPlayState`, `PhaselockTargetCandidate`,
  `PhaselockCastResult`):**
  - Tracks Maya's `F` Action Skill with labelled host stand-in tuning (`duration = 5.0 s`, `cooldown = 13.0 s`,
    `range = 2500.0 uu`, `PHASELOCK_LIFT_HEIGHT_UU = 95.0 uu`, `PHASELOCK_LOCK_CONE_COS = 0.965`; all **UNVERIFIED**).
  - `try_cast(eye, forward, world_hit_point, targets)` locks onto the best alive unoccluded target in the crosshair
    cone (or ray-radius hit), or suspends a free glowing orb at the aimed world hit point (pulled slightly off the
    surface and lifted) / max range when no enemy is in crosshair so Phaselock can be tested anywhere in Sanctuary.
  - Tracks `active_remaining`, `cooldown_remaining`, `orb_position`, and `locked_target_index`, refuses casts while
    active or on cooldown, supports early `cancel()`, and maps cleanly to `PhaselockHudState` and `hud_label()`.
- **Synthetic unit tests (`crates/ow-host/src/loadout/tests.rs`):**
  - Added 10 synthetic unit tests (invented objects, names, stats, and `PackageBuilder` packages only; zero game
    data) covering slot switching, clamping, wrap-around cycling, reload abort and per-slot magazine preservation,
    HUD summaries, rarity/family helpers, gestalt fragment and skin material extraction (`Package` and `RollData`
    paths, `bIsGestaltMode` true/false/untagged, `AdditionalGestaltModeSkeletalMeshNames`, `_None` skip,
    `GestaltModeMaterial` vs `Material` fallback), end-to-end synthetic `roll_starter_loadout` with `--weapon`
    slot-0 override, `WeaponFeel` determinism/convergence/finite clamping, and `PhaselockPlayState` target lock,
    wall occlusion, free-orb fallback, duration/cooldown transitions, refusal, and cancel.

### Verification and status

- Automated builds and tests (Windows, Rust `1.96.0`, base `origin/main` `4c01ba16a85396e04ca17f6aea9d86b515357463`):
  - `cargo build --workspace --locked -j 8`: exited 0 (`0 warnings`).
  - `cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,456 passed / 0 failed / 63 ignored` across 48 test
    binaries (`ow-host`: `327 passed / 0 failed / 27 ignored`, including `10 passed / 0 failed` in `loadout::tests`).
  - `python tests/crate_edges_test.py`: `20/20 OK`.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: checked after commit (`0 error(s), 0 warning(s)`).
  - `python tools/decisions_index.py --root . --check --baseline origin/main --at HEAD`: checked after commit (only
    literal `NNN` warning expected until hub numbering).
- Visual validation: not run (heavy windowed / installed-game runs are owned by Runner R).
- Runtime / real-game validation: not run (no real-game `bl-sdk` session granted). Every host gameplay rule added
  here — starter 4-family loadout selection and seed mixing, offline `ParityMode::Reference` roll with `evaluate`
  fallback, `bIsGestaltMode` untagged default `true`, rarity RGB display palette, `WeaponFeel` spring tuning and
  walk-bob / reload curves, and `PhaselockPlayState` timings, cone, range, lift height, and free-orb fallback — is a
  host stand-in and remains **UNVERIFIED** in the running game.

### Sensitive files touched

None (`THIRD_PARTY.md`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `LICENSE`, `ROADMAP.md`,
`crates/ow-container/`, `crates/ow-package/`, and `src/` were not modified).
