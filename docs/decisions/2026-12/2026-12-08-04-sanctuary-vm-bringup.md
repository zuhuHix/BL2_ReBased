## 2026-12-08: Unblock Sanctuary `GameplayWorld` VM bring-up in `ParityMode::Off` (U3-SANCTUARY-VM-BRINGUP)

AI-assisted (Antigravity / Gemini 4 Neon).

### Context

Running `ow-host --game <install> --map Sanctuary --play` previously failed during `build_installed(..., "Sanctuary_P", ParityMode::Off)` with:

```text
world: bring-up stopped (... unbound native PlayerController.SetViewTarget(object,viewtargettransitionparams) ...); continuing windowed --play on scene collision + loadout runtime
```

Because `build_installed` failed before `GameplayWorld` could be constructed, Sanctuary play runs fell back to scene collision and standalone weapon loadout without a live VM world (`WillowPlayerController`, Maya `WillowPlayerPawn`, `HealthPool`, `ExpLevel`, and Sanctuary's 11 placed NPC pawns).

Reproducing against the installed game uncovered the full sequence of blockers preventing Sanctuary bring-up and Maya spawn in `ParityMode::Off`:

1. **Unbound `PlayerController.SetViewTarget` (and companion view-target natives):** `PlayerController.PostBeginPlay` / `Login` / `Possess` call `Engine.PlayerController.SetViewTarget`, `WillowGame.WillowPlayerController.SetViewTarget`, `Engine.PlayerController.GetViewTarget`, and `Engine.Camera.SetViewTarget`. `PlayerController.RealViewTarget` has declared type `Engine.PlayerReplicationInfo` (not `Actor`), so viewing self clears `RealViewTarget` to `None` while viewing another actor carries its live `PlayerReplicationInfo`.
2. **Server game-class selection during offline map load:** `register_offline_engine` creates an `Engine` object with `Client == None`, so `spawn_game_info` takes the server branch; `bring_up_map_for_play` previously passed `default_server_game: None`, causing Sanctuary to fall back to `Engine.GameInfo` (`PlayerController_0`, no pawn) instead of `WillowGame.WillowCoopGameInfo` (`WillowPlayerController_0`). In addition, `Engine.GameInfo.SetGameType` returns `Default.Class`, which reads the unpopulated `Core.Object.Class` slot on a CDO as `None`.
3. **Standalone login, HUD, pawn-spawn, and telemetry natives in `WillowCoopGameInfo` / `WillowPlayerController` / `WillowPlayerPawn`:** login, `PostLogin`, `RestartPlayer`, `Possess`, `ClientSetHUD`, and `SwitchPlayerClass` reach stock UE3 / Gearbox standalone natives (`GetNextPlayerID`, `IsInSeamlessTravel`, `IsConsoleBuild`, `IsMenuLevel`, `NotifyMatchStarted`, `GetGameSequence`, `HasClientLoadedCurrentWorld`, `GetPlayerNetworkAddress`, `IsPrimaryPlayer`, `IsSplitscreenPlayer`, `SetNetSpeed`, `ResetTimeMargin`, `ClientUpdateLevelStreamingStatus`, `ClientFlushLevelStreaming`, `SetAnchor`, `ClearPathStep`, `SetDesiredRotation`, `SetTickIsDisabled`, `IsUsingVehicleEx`, `UniqueNetIdToString`, `SetCanTargetCheat`, `GearboxEngineGlobals.GetTargetableList`, `WorldSoundManager.StaticSetState`, `Actor.TouchingActors`, Gearbox/Willow UI & loading-movie queries, `WillowPauseTicker`, `WillowGameInfo.{Set,Should}RestartPlayerAfterLogin`, `MissionTracker.{IsDataValid,ValidateData}`, and offline telemetry no-ops), plus four script functions with known undecodable bytecode or CDO-class gaps (`UpdateBestNextHosts`, `InnerSetOnlineStatus`, `SetGameType`, `WillowGFxUIManager.PlayMovie`).
4. **Maya streaming preload and rotated `PlayerStart` spawn in `ow-host`:**
   - Without preloading `GD_Siren.Character.CharClass_Siren` and `GD_Siren_Streaming.Pawn_Siren`, `WillowPlayerController` invokes async streaming (`LoadPlayerPawnDataAsync`), which is not ported.
   - `WillowCoopPlayerStart_0` in Sanctuary has a non-zero yaw (`8192`), so spawning Maya's hard-attached `PawnInteractionProxy` at Maya's exact `Location` and `Rotation` hit `SetBase`'s `HARD_ATTACH` guard (which previously required `Base.Rotation == (0, 0, 0)`).
   - `SetPhysics`'s no-level base search checked `resident(vm, part)?` before filtering `PrimitiveComponent`s, tripping over unloaded `LightComponent` CDO subobjects (`DominantDirectionalLightComponent0`).
   - `Actor.spawn_from` / `after_insertion` base search did not yet honor `NoLevelBaseSearch` + `holds_no_geometry()`.
5. **Tick-1 physics on Maya in Sanctuary:**
   - `Pawn.GroundSpeed` in BL2 is declared as `PropKind::FloatAttribute` rather than plain `PropKind::Float`, causing `physics::opt_float` to fail on tick 1.
   - Local player walking/floor collision in `ow-host` is owned by the H4 `Mover` (pushed into `Location`/`Rotation`/`Velocity` each step), so running headless `Pawn.physWalking` on the local player pawn with `Base == None` halted tick 1 on `FindFloor`.

No real-game `bl-sdk` session was run. No dependency, `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `src/`, `crates/ow-container/`, or `crates/ow-package/` file was changed. **Every behavioral rule implemented here remains `UNVERIFIED` in the running game.**

### Decision

1. **View-target natives (`crates/ow-world/src/world/view_target.rs`, `crates/ow-world/src/world.rs`):**
   - Bound in `ParityMode::Off` inside `ow_world::world::Pack::register` (keep-existing per package-qualified key): `Engine.PlayerController.SetViewTarget`, `WillowGame.WillowPlayerController.SetViewTarget`, `Engine.PlayerController.GetViewTarget`, and `Engine.Camera.SetViewTarget`.
   - Write-free and load-free preflight validates receiver residency, `Engine.PlayerController` / `Engine.Camera` derivation, scalar object declarations, and `Engine.Actor` derivation of non-`None` targets; `None` or destroyed (`destroyed` / `bDeleteMe`) targets fall back to `self` (`PCOwner` for `Camera`). Updates `ViewTarget`, `RealViewTarget` (`Engine.PlayerReplicationInfo`), and `PlayerCamera.ViewTarget.{Target, PRI}`.
   - `ParityMode::Reference` leaves all four keys unbound and direct calls refuse write-free with `NotYet::not_ported`.

2. **Standalone login and player-spawn natives (`crates/ow-world/src/world/player_login.rs`, `crates/ow-world/src/world.rs`, `crates/ow-world/src/world/mapload/bringup.rs`):**
   - Exposed `ow_world::world::player_login::register(vm)` (Off-only, keep-existing, strict `Reference` no-op) and invoked it from `ow-host/src/world.rs::register_host_off_packs` **after** `World::new` so verified bindings in `ow-combat`, `ow-mission`, `ow-skills`, `ow-inventory`, and `ow-cli` (e.g., `PlayerController.IsPrimaryPlayer`, `WorldInfo.IsMenuLevel`, `Pawn.SetAnchor`, `Controller.IsUsingVehicleEx`) are never shadowed or duplicated.
   - Uses deterministic `ow_core::num::{tan_f64, atan_f64}` for `WillowPlayerController.ToVFOV` (N3 compliance).
   - Updated `is_local_player` in `crates/ow-world/src/world.rs` so a live `Engine.LocalPlayer` on `PlayerController.Player` returns `!is_destroyed(this)` during `PostLogin` before `Actors::add_local_player` runs, while keeping `NotYet::not_ported` for non-`LocalPlayer` objects.
   - Added `bring_up_map_for_play_with` in `crates/ow-world/src/world/mapload/bringup.rs` accepting full `GameInfoOptions` (including `default_server_game`) while preserving `bring_up_map_for_play`.

3. **Opt-in spawn/physics adjustments in `ow-world` (strictly `ParityMode::Off`):**
   - `crates/ow-world/src/actors.rs`: in `spawn_from` and `after_insertion` (Off only), skip the post-`PostBeginPlay` base-search collision refusal when both `NoLevelBaseSearch` and `CollisionService::holds_no_geometry()` are active.
   - `crates/ow-world/src/world/set_physics.rs`: check `trace_filter::part_class` (`Engine.PrimitiveComponent` vs non-primitive) before calling `resident(vm, part)?` in `search_base` so non-primitive components (lights, audio) are ignored without reading slots.
   - `crates/ow-world/src/world/set_base.rs`: added opt-in Off-only `AllowCoincidentTurnedHardAttach` (`enable_coincident_turned_hard_attach`, refused write-free in `Reference`) allowing a hard-attached actor whose `Location` (finite) and `Rotation` equal a turned, unit-scaled, zero-pivot base (`M_base^-1 * M_base = I`) to commit `RelativeLocation = (0, 0, 0)` and `RelativeRotation = (0, 0, 0)`. Default `SetBase` without this opt-in retains existing `HARD_ATTACH` refusals unchanged.
   - `crates/ow-world/src/world/physics.rs`: accepted `PropKind::Float | PropKind::FloatAttribute` in `opt_float` (matching `levelup.rs`) so Gearbox's `FloatAttribute`-typed `Pawn.GroundSpeed` reads cleanly.

4. **Host bring-up, Maya preload, and mover-owned player walking (`crates/ow-host/src/world.rs`, `crates/ow-host/src/world/maya_preload.rs`):**
   - Added `HostSpawnCollision` (`holds_no_geometry() == true`, indexing placed actor component pivot bounds), `HostEmptyMissionConditions` (default `NotStarted` / not-complete `MissionConditionAnswers` when no mission bridge is attached), CDO preloads for login `new` allocations, and host Off-only presentation/mission-tracker bindings (`WillowGFxUIManager.GetPlayingMovie`, `GFxMovieDefinition.SpawnPlayerMovie`, `Trigger.TriggerDetachSprites`, `WillowPlayerPawn.GetAwesomeLevel`, `WillowPlayerController.ReloadDefaultSaveGame`, `GearboxPlayerController.GenerateNewSessionGuid`, `WillowLeviathanService.NewPlaySession`, `MissionTracker.{IsDataValid, ValidateData}`).
   - Added `maya_preload.rs` (Off-only) installing package-native `SkeletonSource` (`ow_assets::skeletal_lods`) and `ProfileSource` (`ow_assets::aim_profiles`), preloading Maya (`CharClass_Siren`, `Pawn_Siren`, body composition, anim sets, body-class defs, `AnimTree_Player`, `Skel_SirenBody` + sockets, interface tables for attachment component classes, and placed actors' primitive components + physics volumes), and invoking `ServerPlayerSelectClass("GD_Siren.Character.CharClass_Siren")`.
   - Updated `build_installed` (Off branch only; `Reference` branch untouched) to pass `installed_default_server_game(root)` and run `maya_preload::select_maya_for_play`.
   - In `run_physics_step_with_matinee` (Off only), skipped headless `Pawn.physWalking` for a live local player's possessed pawn when `Base == None` and `NoLevelBaseSearch` is active, since `ow-host`'s H4 `Mover` owns local-player ground/floor movement.

### Verification

- **Automated unit & workspace checks (synthetic fixtures, no installed game):**
  - `cargo build --workspace --locked -j 8`: 0 warnings, exit 0.
  - `cargo test --workspace --locked -j 8 --no-fail-fast -q`: 5,489 passed, 0 failed, 67 ignored across 48 test suites (including new `view_target`, `player_login`, `set_base` coincident turned hard-attach, `register_host_off_packs`, and `mover_driven_player_pawn` tests in both `Off` and `Reference`).
  - `python tests/crate_edges_test.py`: 20/20 passed, exit 0.
- **Installed-game host runs (`C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2`, `ow-host` release binary):**
  - `cargo test --release -p ow-host --lib world::tests::sanctuary_gameplay_world_brings_up_live_maya -- --ignored --nocapture`: PASS (`WillowPlayerController_0`, `WillowPlayerPawn_0`, `HealthPool = 90.4 / 90.4`, `ShieldPool = None`, `ExpLevel = 1`, `ResourcePoolManager` present, `12` live pawns = Maya + 11 Sanctuary NPCs).
  - `ow-host --game <install> --map Sanctuary --play-script local/scratch/sanctuary_wait.txt`: exit 0, zero `PlayerController.SetViewTarget` fallback stop, `GameplayWorld` live (`2099` actors across 10 levels, `0` refused, `WillowPlayerController_0` + `WillowPlayerPawn_0` at `655.63 -6348.89 2800.00 yaw 8192`, `12` live pawns). Tick 1 of `world.tick` now advances past all 2,099 actors' physics and stops at the previously documented unread Matinee `Actor.Attached` `NotRead` (`NATIVE_KISMET_MATINEE.md`); a separate pre-existing downstream diagnostic in unowned `DownController::observe` (`WillowPlayerPawn.NumSuccessiveInjuries is not declared as an int or byte`) was also observed.
  - `ow-host --game <install> --walk`: `PASS (fell through: false, stuck: false); travelled 3562.2 uu ... ticks 1050, digest fd6551c9598c8ec7`, exit 0.
  - `ow-host --slice-gate --game <install>` (headless): `links ok 14/14 (notyet 0, error 0)`, `step share X = 14.000/14 = 100.0%`, exit 0.
- **Real-game parity:** `UNVERIFIED` (no `bl-sdk` real-game session was run).

### Consequences

- `ow-host --map Sanctuary --play` brings up `GameplayWorld` in `ParityMode::Off` with live Maya (`WillowPlayerController_0`, `WillowPlayerPawn_0`, `HealthPool 90.4/90.4`, `ExpLevel 1`) and Sanctuary's 11 placed NPC pawns, unblocking downstream UI/HUD/gameplay work on Sanctuary.
- `ParityMode::Reference` remains strictly untouched and all 14 headless `--slice-gate` links and `--walk` remain green and deterministic.
- Follow-on work (outside this lane's owned files): `DownController::observe` reading `WillowPlayerPawn.NumSuccessiveInjuries` as `FloatAttribute`/`IntAttribute` (in `crates/ow-host/src/play/`), and Matinee `Actor.Attached` refresh (`NATIVE_KISMET_MATINEE.md`).
