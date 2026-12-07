## 2026-12-07: Host down-state and station respawn facade (H-DOWN)

AI-assisted (Antigravity / Gemini 4 Neon).

### Context

The headless `ParityMode::Off` slice gate reaches 14/14 links including Links 13 (`go_down`) and 14
(`bleed_out_respawn`), while `ow-host --play` still had no host-side facade to observe the player pawn's Fight For Your
Life (FFYL) injured state, gate camera/crawl/input during down and bleed-out phases, handle Second Wind recovery, or
resolve and hand off New-U travel-station respawns back to the host mover (`docs/rust-port/SLICE_RUN_PLAN.md`, section
4, H-DOWN).

### Decision

Add the host down-state and respawn facade in `crates/ow-host/src/down.rs` (exported via `pub mod down;` right after
`pub mod draw;` in `crates/ow-host/src/lib.rs`, with synthetic unit tests in `crates/ow-host/src/down/tests.rs`):

1. **Host down-state observation and FFYL gating (Link 13, `HostDownState`, `DownPhase`, `DownConfig`,
   `DownConstraints`):**
   - `DownController::observe` inspects a resident `Engine.Pawn` on `ow_world::World` strictly read-only and load-free
     in `ParityMode::Off`, reading `bIsInjured`, `bDeleteMe`, `bIsDead`, optional `InjuredState`, `InjuredDeadState`,
     `SecondWindReason`, `TotalBleedoutTime`, `flInjuredTargetedTime`, `NumSuccessiveInjuries`,
     `bInjuredDeadCameraActive`, `PlayerReplicationInfo.RevivePct`, `HealthPool`, and optional `ShieldPool` /
     `ResourcePoolManager` `ShieldResourcePool` slots.
   - `DownConstraints` gates `PlayInput`, `MoveInput`, `MovementParams`, and `ViewPose` per phase (`Alive`, `Downed`,
     `BleedingOut`, `Respawning`):
     - During `DownPhase::Downed` (HOST STAND-IN, UNVERIFIED in game: native FFYL camera offset, crawl speed, and pitch
       limits are unread): lowers eye height from `STANDING_EYE_HEIGHT` (`70.0` uu) to `FFYL_EYE_HEIGHT` (`28.0` uu),
       scales movement speed by `FFYL_CRAWL_SPEED_SCALE` (`0.25`), clamps camera pitch to
       `FFYL_CAMERA_PITCH_MIN..=FFYL_CAMERA_PITCH_MAX` (`-12000..=12000`), disables jump and sprint, and keeps firing
       enabled for Second Wind kills.
     - During `DownPhase::BleedingOut` and `DownPhase::Respawning`, disables move, look, jump, sprint, and fire input,
       and marks `pawn_hidden` during the holding-cell and pre-re-rez window.
   - On Second Wind (`bIsInjured` clearing before death-camera completion), `DownController::step` emits
     `DownEvent::SecondWindRecovered` and restores `DownPhase::Alive` with standing eye height, full speed, jump, and
     sprint.
2. **Bleed-out lifecycle, New-U station resolution, and mover handoff (Link 14, `resolve_respawn_station`,
   `ResolvedRespawnStation`, `RespawnHandoff`, `DownController::complete_station_respawn`, `DownController::step`):**
   - `resolve_respawn_station` runs strictly read-only and load-free in `ParityMode::Off`, following the selection order
     recorded in `crates/ow-mission/src/stations.rs` and `docs/verification/COMBAT_DOWN_RESPAWN.md`:
     1. `WorldInfo.GRI.ActiveRespawnCheckpointTeleportActor` (`WillowGameReplicationInfo`,
        `StationSelectionSource::ActiveCheckpoint`);
     2. else the first travel station in `world.actors()` order with `bIsCurrentlyActive` or `bShouldBeActive`
        (`StationSelectionSource::ActiveStation`);
     3. else the nearest capable station (`ResurrectTravelStation`, or `FastTravelStation` with resident
        `TravelDefinition` / `StationDefinition` having `bInitiallyActive == true`,
        `StationSelectionSource::NearestCapableStation`);
     4. else refuses write-free with typed `NotYet::NotRead` (`NO_STATION_REFUSAL`, rule R3; no-station fallback is
        unread per `SLICE_RUN_PLAN.md` question 16).
   - Exit-point selection walks `TeleporterDestination.ExitPoints` round-robin from `ExitPointsCounter`, skipping
     `bVehicleExitPoint == true` on pass 1 and falling back on pass 2 (`EMPTY_EXIT_POINTS_REFUSAL` /
     `MISSING_TELEPORT_DEST_REFUSAL` stay typed `NotYet::NotRead`). Unread `Actor.CollidingActors` overlap checks are
     omitted as a labelled host stand-in (UNVERIFIED).
   - `DownController::complete_station_respawn` dry-runs every pawn, station, and resource-pool write (including
     `ow_world::pools::current_hook_refusal_for` and `Definition`/`Resource` residency) before committing station
     `Location`, `Rotation`, `ExitPointsCounter`, cleared injured/dead flags, and restored health/shield pools via
     `ow_world::pools::set_current`, returning a `Send` `RespawnHandoff` with `apply_to_mover` and `view_pose`.
   - `DownController::step` stages lifecycle state mutations on a local copy and commits them to `self` only on success,
     drives loaded UnrealScript `injured` state callbacks (`SwitchToSidearm`, `Tick`, `InjuredDeathAnimDone`,
     `CalcInjuredDeadCamera`), inspects due `ShowRespawnDialog` timers before `ow_world::timers::update_pass` so a
     timer-driven fee callback is recorded once and never double-fired by the fallback, advances the post-respawn
     holding-cell / input-return wait (`RESPAWN_HOLD_DURATION = 3.0`, `RESPAWN_REVEAL_DELAY = 1.5`,
     `RESPAWN_INPUT_RETURN_DELAY = 6.8`), and runs the post-respawn `ShowRespawnDialog` fallback at
     `RESPAWN_DIALOG_DELAY = 11.8` (which falls 2.0 s after input return, matching `COMBAT_DOWN_RESPAWN.md`, UNVERIFIED
     as native rules).
   - `DownConstraints::view_pose` and `RespawnHandoff::view_pose` validate `pitch_min <= pitch_max` and finite `f32`
     eye coordinates without panicking or producing `f32::INFINITY`.
3. **Strict preflight, partial-writes tagging, and `ParityMode::Reference` invariance:**
   - Every VM-facing entry point (`observe`, `resolve_respawn_station`, `complete_station_respawn`, `step`) refuses
     `ParityMode::Reference` write-free and load-free with `NotYet::NotRead` (no C++ host down layer exists in `src/`).
   - Every VM property read enforces residency (`!is_unloaded`, `!is_failed`, full slot count, defined layout),
     decode-skip taint (`DefStore::is_skipped_or_inherited`, including `ResourcePoolManager.ResourcePools`),
     `array_dim == 1`, exact `PropKind`, and finite floats before any write. Any `NotYet` raised after an actual heap
     write, RNG draw, def load, class code load, or timer table write is tagged `"stopped after partial writes: "` via
     `ow_world::pools::after_counted_writes` / `after_partial_writes`.

### Verification Status

- **UNVERIFIED in the running game:** Every host stand-in constant and gameplay rule in `crates/ow-host/src/down.rs`
  (FFYL eye height `28.0` uu, crawl speed scale `0.25`, FFYL pitch clamp, omitted `Actor.CollidingActors` overlap
  check, live-observed callback/respawn wait timings, and station respawn commit handoff) stays **UNVERIFIED** in a
  live bl-sdk session. (Only the previously recorded live observations cited in `docs/verification/COMBAT_DOWN_RESPAWN.md`
  were confirmed in earlier sessions.)
- **Automated tests (synthetic fixtures only, AGENTS.md rule 9):** 15 unit tests in `crates/ow-host/src/down/tests.rs`
  covering config validation, `Alive -> Downed` camera/crawl/input gating with firing preserved, Second Wind recovery,
  `Downed -> BleedingOut -> RespawnHandoff` at a New-U station transform with mover/camera reset and input unlock,
  3-tier station selection priority (`WorldInfo.GRI.ActiveRespawnCheckpointTeleportActor`, `bIsCurrentlyActive`,
  nearest capable) and round-robin exit rotation, write-free missing-station / empty-exit / missing-dest /
  unloaded-definition / unloaded-GRI / missing-shield-hook refusals with `DownController` state rollback on step
  failure, load-free cold-code preflight and `"stopped after partial writes: "` tagging on synthetic `injured.Tick`
  bytecode, strict scalar/finite validation, `ShowRespawnDialog` fallback at `11.8` s and one-shot `Timers` single-fire
  without double charge, `view_pose` inverted-pitch and `f32`-overflow guards, and `ParityMode::Reference` write-free
  invariance.
- **Visual and runtime validation:** not run (no window, renderer, installed `--slice-gate`, `--walk`, or `--play` run
  by this feature lane). No new dependency, `THIRD_PARTY.md`, or `LICENSE` change.
