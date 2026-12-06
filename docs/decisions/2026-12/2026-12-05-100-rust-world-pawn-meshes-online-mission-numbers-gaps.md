## 2026-12-05: Close all 15 remaining `NotRead` gaps in `ow-world` `pawn_meshes`, `online`, and `mission_numbers` (Off)

AI-assisted (Antigravity). Lane `IMPL-WORLD-PAWN-MESHES-ONLINE-MISSION-NUMBERS-GAPS`, clean-room implementation from
`docs/verification/NATIVE_WORLD_PAWN_MESHES_ONLINE_MISSION_NUMBERS_GAPS.md` (PR `#970`, decision
`2026-12-05-97`) alone. No executable, `local/analysis/`, Ghidra, or REA output was read. No new dependency and no
loosened bounds check. **Merge dependency:** docs PR `#970` (`2026-12-05-97`).

- **Why:** Close all 15/15 remaining rule-gap `NotRead` stops across `crates/ow-world/src/world/pawn_meshes.rs` (5),
  `crates/ow-world/src/world/online.rs` (5), and `crates/ow-world/src/world/mission_numbers.rs` (5) in `ParityMode::Off`,
  keeping only write-free `NotRead` guards via `DefStore::is_skipped_or_inherited` on skipped-on-decode tainted tags,
  while leaving `ParityMode::Reference` unchanged and adding zero `native_shadows()`.
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged; every binary-derived rule is UNVERIFIED
  in the running game):**
  - `crates/ow-world/src/world/pawn_meshes.rs` & `crates/ow-world/src/world/body_composition.rs` (5/5 -> 0 `NotRead`):
    - Reclassified `NO_HELPER` (missing `Engine.InstanceDataHelper` in host class table) and unloaded/failed `BodyClass`
      handles (`lazy_body_class`) from `NotRead` to `NotPorted` (host class-table / residency boundaries; the native
      performs zero lazy loads).
    - Replaced `ROOT_MOTION` `NotRead` with exact post-build writes `Pawn.Mesh.RootMotionMode = 3` (`RMM_ACCEL`) when
      `BodyClass.UseRootMotion` is true and `Pawn.Mesh.RootMotionRotationMode = 1` (`RMRM_ROTATE_ACTOR`) when
      `BodyClass.UseRootRotation` is true, preflighting `Pawn.Mesh` (or the `ClassId` of a newly planned `Mesh`
      component via `body_composition::build_with_mesh_check`) as declared scalar object, non-None, resident (`NotPorted`
      if unloaded/failed/short-slot), and declaring scalar byte `RootMotionMode` / `RootMotionRotationMode` with dry-run
      `check_write_in` before any write.
    - Enforced scalar (`array_dim == 1`) + `PropKind` checks on `BodyClass`, `BodyComposition`, `Attachments`,
      `InstanceDataState`, `ReplicatedInstanceDataState`, `UseRootMotion`, `UseRootRotation`, `Mesh`, `RootMotionMode`,
      and `RootMotionRotationMode`.
  - `crates/ow-world/src/world/online.rs` (5/5 -> 0 `NotRead`):
    - `PlayerController.ServerChangeName`: removed the `GameInfo.ChangeName` subclass-override `NotRead` gate (0
      overrides exist across all nine cooked script packages) and dispatched the resolved `ChangeName` method through
      the VM as installed script.
    - Reclassified `WillowPlayerInput.SetupInputDevices` (`UNPORTED`), `OnlineSetUp.interfaces` /
      `OnlineSetUp.login_state` (`OnlineSubsystemSteamworks.Init`), and non-Steamworks `PlayerInterface` subclasses
      (`OnlineSubsystemSteamworks` is the sole concrete `OnlineSubsystem` in PC Borderlands 2) from `NotRead` to
      `NotPorted`.
    - Enforced residency checks (`NotPorted`, including undefined class stubs), scalar (`array_dim == 1`) + `PropKind`
      checks and `DefStore::is_skipped_or_inherited` guards across `OnlineSubsystem`, `PlayerInterface`,
      `LoggedInPlayerNum`, `LoggedInStatus`, `InputContextSelector`, `PlayerInput`, `WorldInfo`, and `Game`;
      `SetupInputDevices` and `ServerChangeName` preflight already-loaded methods via `find_loaded_method` (+
      `is_bound_unaudited` / `check_call`) before any cold `find_method`, and track `vm.class_code_loads()` via
      `Counters::read` + `after_counted_writes`.
  - `crates/ow-world/src/world/mission_numbers.rs` (5/5 -> 0 `NotRead`):
    - `WillowPlayerController.GetCurrentPlaythrough`: replaced exact-class check (`CONTROLLER_OVERRIDE`) with
      `is_child_of(..., WillowPlayerController)` (`WillowPendingLevelPlayerController` is pure UnrealScript with no
      native override; non-`WillowPlayerController` returns `VmError::Script`) and removed the `WillowGameReplicationInfo`
      strict-subclass `NotRead` (`GRI_OVERRIDE`; 0 strict subclasses exist across all nine cooked script packages).
    - `WillowPlayerController.GetActiveMissionNumber` (`from_tracker`): reclassified `None` entries in
      `MissionTracker.GetAllMissions` (`NONE_ENTRY`) from `NotRead` to `VmError::Script` bad data (native dereferences
      each entry unchecked).
    - `WillowGFxMovie3D.FocusOn`: replaced `y_bound`'s `FOCUS_BOUND` `NotRead` with exact IEEE 754 `clamp_focus_y(y,
      stage)` (`if y < -bound { -bound } else if y < bound { y } else { bound }`), handling negative bounds (`-bound >
      0.0`) and `NaN` bounds (`NaN`), with recursive `struct_layout` validation before `struct_defaults`, scalar
      (`array_dim == 1`) + `PropKind` checks, and `check_write_in` preflight before writes.
    - Guarded semantic property reads in `pawn_meshes.rs` and `mission_numbers.rs` with `DefStore::is_skipped_or_inherited`
      (write-free `NotYet { NotRead }`), refused undefined class stubs as non-resident (`NotPorted`), and tracked
      `vm.class_code_loads()` in `mission_numbers::Cx`.
    - Updated existing tests and added focused synthetic regression tests in `pawn_meshes_tests.rs`,
    `body_composition_tests.rs`, `online_tests.rs`, `mission_numbers_tests.rs`, and `crates/ow-mission/src/bridge/tests.rs`.
- **Verification status:** Every binary-derived rule remains **UNVERIFIED** in the running game (confirmed only by
  synthetic Rust unit tests and static workspace gates; no live `bl-sdk` session was run).
