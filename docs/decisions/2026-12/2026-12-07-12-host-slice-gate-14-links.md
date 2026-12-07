## 2026-12-07: Host 14-link vertical-slice gate driver (ow-host --slice-gate)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `SLICE-GATE-HOST` (Option 1: `ow-host --play` vertical slice, Step 7
final lane on `origin/main` `47504e86d`).

### Scope

Adds `ow-host --slice-gate [--cooked <dir> | --game <dir>] [--windowed [--size WxH] [--no-vsync]] [--past-errors]
[--ui-swf <path>...]` in `crates/ow-host/` and extends `tools/check_slice_run_off.py` so `ow-host` executes all 14
vertical-slice links (`docs/verification/SLICE_GATE.md`, `docs/rust-port/SLICE_RUN_PLAN.md` Step 7) in
`ParityMode::Off` across both headless scripted and windowed GPU (`winit` + `wgpu`) modes, emits strictly 14 JSON
rows on stdout with driver `"host-play"`, writes human-readable per-link summaries and UI/GPU telemetry on stderr,
and exits `0` when all 14 links pass under `strict` grading (`2` when 0 errors and at least one `notyet`, `1`
otherwise).

Owned files only: `crates/ow-host/src/args.rs`, `crates/ow-host/src/lib.rs`, `crates/ow-host/src/main.rs`,
`crates/ow-host/src/interact.rs`, `crates/ow-host/src/interact/tests.rs`,
`crates/ow-host/src/slice_gate/mod.rs`, `crates/ow-host/src/slice_gate/worlds.rs`,
`crates/ow-host/src/slice_gate/drivers.rs`, `crates/ow-host/src/slice_gate/windowed.rs`,
`crates/ow-host/src/slice_gate/tests.rs`, `tools/check_slice_run_off.py`, `tests/check_slice_run_off_test.py`, and
this decision file. No edits were made to `docs/verification/GATES.md`, `Cargo.toml`, `Cargo.lock`,
`THIRD_PARTY.md`, `LICENSE`, `crates/ow-container/`, `crates/ow-package/`, `crates/ow-cli/`, or `src/`.

### Maintainer-approved port-fixture scope (2026-12-07)

Until save files (D9) and Sanctuary population scripts land, `ow-host --slice-gate` reuses the headless slice gate's
labelled port-fixture fight-area spawn (`FIGHT_AREA`), fixed starting weapon loadout (`EQUIP_WEAPON`), and clean Off
world setups (`ow_combat::run`, `ow_mission::slice`, `ow_inventory`, `ow_assets::movement`) without relying on
`Sanctuary_P` `bring_up_map_for_play` completing without stops. Every port fixture and harness input is recorded
transparently in each row's `harness` array and `scope` string (`PORT FIXTURE`, `harness input: ...`, `UNVERIFIED`,
AGENTS.md rule 7).

### What changed

- `crates/ow-host/src/args.rs` and `crates/ow-host/src/main.rs`:
  - Added `Command::SliceGate { game, cooked, windowed, past_errors, ui_swfs, vsync, size }` with strict flag
    validation (`--cooked` and `--game` mutually exclusive; `--size` and `--no-vsync` require `--windowed`;
    mutually exclusive with `--play`, `--walk`, `--window`, `--frames`, `--map`).
  - Dispatched `Command::SliceGate` in `main.rs`, reading `ow_core::parity::init_parity_mode()` only in `main.rs`
    (rule R3) and calling `ow_host::slice_gate::run(&config, mode)`.
- `crates/ow-host/src/slice_gate/mod.rs`:
  - Implemented `Config`, `Grading`, `Outcome`, `Stop`, `Evidence`, `LINKS` (exact 14 link names in
    `tools/check_slice_gate.py` order), `Row::json()`, `grade_rows`, `evident`, `exit_code`, `step_counts`,
    `step_share`, `step_report`, `synthetic_hud_swf` (minimal in-memory AVM1 `FWS` v9 SWF with zero game bytes),
    `resolve_ui_movies`, `discover_cooked` / `validate_cooked_dir` (auto-discovering `CookedPCConsole` via
    `find_install` when `--cooked` is omitted), and write-free `ParityMode::Reference` refusal (`check_parity_mode`).
  - Kept stdout strictly to the 14 JSON rows; all human summaries, UI movie counts, and windowed GPU render stats
    go to stderr.
- `crates/ow-host/src/slice_gate/worlds.rs`:
  - Built library-crate Off world setups (`build_combat_run`, `place_fight_area_dummy`, `equip_world`,
    `pickup_world`, `make_pickup_fixture`, `phaselock_world`, `phaselock_actors`, `open_fire_slice`,
    `run_fire_step`) over `ow-combat`, `ow-inventory`, `ow-skills`, `ow-mission`, `ow-world`, `ow-ai`, and
    `ow-assets` without adding any external crate or depending on `ow-cli`.
- `crates/ow-host/src/slice_gate/drivers.rs`:
  - Wired all 14 links through `ow-host`'s playable host modules in `ParityMode::Off`:
    - Link 1 (`spawn_maya`): spawns Maya via Off combat world bridge, initializes `HudSnapshot` + `HeadlessUiHost`
      (Ruffle movie), verifies `ow_hud.down_phase == "Alive"`.
    - Link 2 (`reach_fight_area`): runs H4 `SANCTUARY_SCRIPT` through both `sanctuary::scripted_walk` and
      `PlayWorld` (`play::run_headless`, matching `PathDigest`), verifies `!fell_through && !stuck`, places the
      labelled port-fixture dummy in `FIGHT_AREA`, and emits Maya + dummy `WorldPawnSnapshot`s.
    - Link 3 (`kill_enemy`): runs `Gun::step_combat` ray-vs-pawn hit + `ArmsAction::Fire` + lethal `hit` (`kill.`
      row) and syncs `PawnPoseState::Dead`.
    - Link 4 (`enemy_attacks_maya`): registers the adult enemy in `HostAiRuntime` (over Sanctuary's `CollisionWorld`
      and `NavMap`), queries H4 LOS exposure, runs enemy melee swing (`ratio.` row), and syncs updated health/shield
      to Ruffle HUD.
    - Link 5 (`loot_drop_on_kill`): checks Link 3's `loot.` rows and spawns a `PawnRole::LootMarker` via
      `PawnLayer::sync_snapshots` (`loot_marker_pawn`).
    - Links 6 & 7 (`pick_up_gun`, `pick_up_aimed_not_nearest`): configures `HostInteract` hover dimensions and range
      from cooked `GD_Globals` (`HoverWidthPickup`, `ItemHoverProjectionHeight`) and `HUDDef` (`PickupRange`),
      applies read-only `PickupFlagOffset` in `HostInteract::select_aimed_pickup` (matching
      `ow_inventory::pickup_targeting::particle_offset`), and drives `HostInteract::touch_pickup`,
      `HostInteract::select_aimed_pickup` + `HostInteract::aim_pickup` (aimed gun beats closer off-axis decoy), and
      `HostInteract::take_pickup` (`PickupSomething`), verifying weapon acquired and decoy untouched.
    - Link 8 (`equip_gun`): drives `init`, `bases`, `equip`, `unequip`, exercises `resolve_equipped_weapon` / `Gun`
      firing block into `HudSnapshot` + Ruffle HUD (recording any `resolve_equipped_weapon` deferral transparently
      without inventing hardcoded stats), and verifies external modifier add/remove with 0 error lines.
    - Link 9 (`phaselock_enemy`): drives `HostInteract::cast_phaselock` (`PhaselockCastRequest::lift`) +
      `ArmsAction::PhaselockCast`, verifying `LiftedPawn == target`, `CurrentState == EPLS_Intro`, and Ruffle
      `ow_hud.phaselock_active == true`.
    - Links 10-12 (`mission_accept`, `mission_objective`, `mission_turn_in`): drives `FireMissionSlice` through
      Active (1), ReadyToTurnIn (2), and Complete (3), verifying Ruffle `ow_hud.mission_status` readback at each
      transition.
    - Link 13 (`go_down`): runs enemy swings (`down.total.` row), verifies `DownConstraints::for_phase(Downed)`
      (eye `28.0`, crawl `0.25`, fire enabled, jump/sprint disabled) and Ruffle `ow_hud.down_phase == "Downed"`.
    - Link 14 (`bleed_out_respawn`): preloads `ICoordinatedEffectTargetProxy`, runs `bleed:50`
      (`down.respawn_health.` row), exercises `RespawnHandoff::apply_to_mover` + `lift_out_of_solid`, and verifies
      `DownPhase::Alive` + Ruffle `ow_hud.down_phase == "Alive"`.
- `crates/ow-host/src/slice_gate/windowed.rs`:
  - Added `SliceGateSimulation` (`impl Simulation`) and `run_windowed`, loading Sanctuary once on the main thread,
    mounting `PlayDrawer` with `PawnLayer` and `WindowedUiLayer` (`RuffleMoviePlayer::new_wgpu` + `UiCompositor`),
    running all 14 links on a deep-stack (`ow_vm::interp::STACK_SIZE`) VM worker thread streaming
    `HostFrameUpdate`s, and setting `snapshot.finished = true` so the window presents the final frame and exits
    cleanly without hanging.
- `tools/check_slice_run_off.py` and `tests/check_slice_run_off_test.py`:
  - Added `"host-play"` (`HOST_DRIVER`) to accepted drivers while preserving every existing strict check for headless
    drivers and enforcing exact `ARRIVAL_STEPS` on Link 2, exact `CAST_STEPS` on Link 9, and list-of-strings
    validation on `harness`.
- `crates/ow-host/src/slice_gate/tests.rs` and `crates/ow-host/src/interact/tests.rs`:
  - Added 14 synthetic unit tests in `slice_gate::tests` covering all 14 link names/steps, JSON row formatting,
    `grade_rows` (`strict`, `past-errors`, `blocked_by`, `after_errors_in`, missing evidence, `NotYet` exit code `2`),
    `ParityMode::Reference` write-free refusal, CLI flag parsing and mutual exclusions, synthetic cooked-dir
    discovery, headless Ruffle `synthetic_hud_swf` variable round-trips, `SliceGateSimulation` frame streaming /
    close / disconnect handling, and `DownConstraints` / `RespawnHandoff` / `PawnLayer` `LootMarker` checks, plus 1
    synthetic Link 7 regression test in `interact::tests` covering `BaseEyeHeight = 75.0`, `GlobalsDefinition` hover
    dimensions, and `PickupFlagOffset`.

### Verification and status

- Automated builds and tests (Windows `pc-hummer`, base `origin/main` `47504e86d`):
  - `$env:CARGO_PROFILE_DEV_DEBUG='0'; cargo build --workspace --locked -j 8`: exited 0 (0 warnings).
  - `$env:CARGO_PROFILE_DEV_DEBUG='0'; cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,416 passed / 0 failed / 60 ignored` across 48 test binaries (`ow-host`: `303 passed / 0 failed / 24 ignored`, including 14 new `slice_gate::tests` and 1 new `interact::tests` Link 7 regression test).
  - `python tests/crate_edges_test.py`: `20/20 OK`.
  - `python -m unittest discover -s tests -p "*slice*test*.py"`: `284/284 OK` (including new `test_host_play_passes_14_of_14_and_enforces_strict_steps`).
- Visual validation: not run on this feature lane (heavy installed headless and `--windowed` GPU `ow-host --slice-gate`
  verification is owned by Runner R).
- Runtime / real-game validation: not run (no real-game `bl-sdk` session granted). Every host rule, HUD variable
  mapping, synthetic HUD SWF stand-in, and port fixture (`FIGHT_AREA`, `EQUIP_WEAPON`, Off combat/pickup/equip/phaselock/mission
  setups) remains **UNVERIFIED** in the running game.

### Sensitive files touched

None (`THIRD_PARTY.md`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `LICENSE`, `crates/ow-container/`,
`crates/ow-package/`, and `src/` were not modified).
