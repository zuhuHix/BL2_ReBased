## 2026-12-05: Clean-room analysis of remaining NotRead stops in ow-world pawn_meshes, online, and mission_numbers

AI-assisted (Antigravity). Lane `ANALYST-WORLD-PAWN-MESHES-ONLINE-MISSION-NUMBERS-GAPS`.

### Context

Three modules in `crates/ow-world/src/world/` on `origin/main` (`67c36a1af`) still carried `NotRead` stops:
- `crates/ow-world/src/world/pawn_meshes.rs` (5 paths across 3 `NotRead` sites: `NO_HELPER`, unloaded/failed
  `BodyClass`, and `UseRootMotion`/`UseRootRotation`);
- `crates/ow-world/src/world/online.rs` (5 `NotRead` sites: `GameInfo.ChangeName` override,
  `WillowPlayerInput.SetupInputDevices`, uninitialized `PlayerInterface`, non-Steamworks `PlayerInterface`, and
  unfilled Steamworks login state);
- `crates/ow-world/src/world/mission_numbers.rs` (5 paths across 4 `NotRead` sites: `CONTROLLER_OVERRIDE`,
  `GRI_OVERRIDE`, `NONE_ENTRY` in `GetAllMissions`, and negative/NaN `FOCUS_BOUND` in `FocusOn`).

### Decision

Record the clean-room analysis closing all 15 remaining `NotRead` stops in
[docs/verification/NATIVE_WORLD_PAWN_MESHES_ONLINE_MISSION_NUMBERS_GAPS.md](../../verification/NATIVE_WORLD_PAWN_MESHES_ONLINE_MISSION_NUMBERS_GAPS.md)
so a separate implementer lane can close every `NotRead` across all three files:

1. **`pawn_meshes.rs` (PM1–PM3b):**
   - Exact cooked `Engine.SkeletalMeshComponent` property order confirms `RootMotionMode` and `RootMotionRotationMode`
     are separated by exactly 8 bytes (`PreviousRMM`, `PendingRMM`, `OldPendingRMM`, `bRMMOneFrameDelay`), matching
     `WillowPawn.InitializePawnMeshes`: write `Mesh.RootMotionMode = 3` (`RMM_Accel`) when `BodyClass.UseRootMotion` and
     `Mesh.RootMotionRotationMode = 1` (`RMRM_RotateActor`) when `BodyClass.UseRootRotation` (preflighting `Mesh`
     non-None and resident before the build's first write).
   - Zero lazy loads occur and `Engine.InstanceDataHelper` is always compiled into `Engine`: reclassify `NO_HELPER`
     (`L138`) and `lazy_body_class` (`L151`) from `NotRead` to `NotPorted`.
2. **`online.rs` (ON1–ON5):**
   - Cooked 9-package census confirms `Engine.GameInfo.ChangeName` is the ONLY `ChangeName` export in the game (zero
     subclass overrides) and `OnlineSubsystemSteamworks` is the SOLE concrete `OnlineSubsystem` /
     `OnlinePlayerInterface` in PC Borderlands 2.
   - `WillowPlayerInput.SetupInputDevices()` is decoded as pure native input-device / keybind table rebuilding with zero
     gameplay writes outside `WillowPlayerInput` (`NotPorted` / `LayerAbsent`).
   - `OnlineSubsystemSteamworks.Init()` initializes Steamworks login state and binds `PlayerInterface` to `this`; both
     `OnlineSetUp.interfaces` (`L314`) and `OnlineSetUp.login_state` (`L384`), plus non-Steamworks `PlayerInterface`
     (`L330`), reclassify from `NotRead` to `NotPorted` / `LayerAbsent`.
3. **`mission_numbers.rs` (MN1–MN4b):**
   - Cooked + binary census confirms `WillowGameReplicationInfo` has zero strict subclasses and `WillowPlayerController`
     has only one subclass (`WillowPendingLevelPlayerController`), a pure UnrealScript class with no C++ vtable and no
     `GetCurrentPlaythrough` override—retiring `CONTROLLER_OVERRIDE` (`L182`) and `GRI_OVERRIDE` (`L198`).
   - `WillowPlayerController.GetActiveMissionNumber` dereferences `GetAllMissions` entries unchecked -> `NONE_ENTRY`
     (`L391`) is malformed data (`Script` error), not `NotRead`.
   - `WillowGFxMovie3D.FocusOn`'s Y-clamp helper uses exact IEEE 754 branch order `if y < -bound { -bound } else if y <
     bound { y } else { bound }` (for `y == 0.0`: writes `-bound` when `bound < 0.0`, and `NaN` when `bound` is `NaN`),
     retiring `FOCUS_BOUND` (`L561`).

### Verification status

- **Verified:** none in the running game (no live bl-sdk session was run).
- **UNVERIFIED:** every binary-derived rule in `NATIVE_WORLD_PAWN_MESHES_ONLINE_MISSION_NUMBERS_GAPS.md`, including
  root-motion writes, `SetupInputDevices`, `OnlineSubsystemSteamworks.Init`, `GetActiveMissionNumber` unchecked loop,
  and `FocusOn` Y-clamp branch order.
- **Docs-only scope:** zero production code edits and zero Rust builds in this analyst lane; `ROADMAP.md`,
  `THIRD_PARTY.md`, and `LICENSE` untouched.
