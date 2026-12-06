# `ow-world` `pawn_meshes`, `online`, and `mission_numbers` remaining `NotRead` stops (2026-12-05)

AI-assisted (Antigravity). Lane `ANALYST-WORLD-PAWN-MESHES-ONLINE-MISSION-NUMBERS-GAPS` (decision
`docs/decisions/2026-12/2026-12-05-97-world-pawn-meshes-online-mission-numbers-gaps-analysis.md`). Clean-room analyst
note (docs only, zero production code edits): **a separate implementer lane codes from this note alone.**

**Sources:**
- **bl-sdk live reads:** none (no live session was granted).
- **The port** on `origin/main` (`67c36a1af`): `crates/ow-world/src/world/pawn_meshes.rs` (and `pawn_meshes_tests.rs`),
  `crates/ow-world/src/world/online.rs` (and `online_tests.rs`), and `crates/ow-world/src/world/mission_numbers.rs`
  (and `mission_numbers_tests.rs`), together with prior verification notes
  [NATIVE_INIT_PAWN_MESHES.md](NATIVE_INIT_PAWN_MESHES.md),
  [NATIVE_LOGIN_STATUS.md](NATIVE_LOGIN_STATUS.md),
  [NATIVE_PLAYTHROUGH_QUERY.md](NATIVE_PLAYTHROUGH_QUERY.md),
  [NATIVE_MISSION_NUMBERS.md](NATIVE_MISSION_NUMBERS.md), and
  [NATIVE_MISSION_TEXT_LIST.md](NATIVE_MISSION_TEXT_LIST.md).
- **Cooked package censuses & layouts:** full export and subclass scans across all nine script packages (`Core`,
  `Engine`, `GameFramework`, `GearboxFramework`, `WillowGame`, `GFxUI`, `IpDrv`, `OnlineSubsystemSteamworks`,
  `AkAudio`) for `Engine.GameInfo` (and all `ChangeName` exports), `Engine.OnlineSubsystem` (and all `GetLoginStatus`
  exports), `WillowGame.WillowPlayerController`, `WillowGame.WillowGameReplicationInfo`,
  `WillowGame.WillowPendingLevelPlayerController`, `WillowGame.BodyClassDefinition`, and `Engine.SkeletalMeshComponent`
  (`RootMotionMode` through `RootMotionRotationMode`).
- **Native executable:** Ghidra 12.1.4 headless, read-only, under `tools/ue_lock.ps1`, inspecting
  `WillowPawn.InitializePawnMeshes`, `WillowPlayerPawn.InitializePawnMeshes`, `WillowPlayerInput.SetupInputDevices`,
  `OnlineSubsystemSteamworks.Init`, `OnlineSubsystemSteamworks.GetLoginStatus`, `GameEngine.GetOnlineSubsystem`,
  `WillowPlayerController.GetActiveMissionNumber`, `MissionTracker.GetAllMissions`, `WillowGFxMovie3D.FocusOn` (and its
  offset/clamp helpers), and confirming `WillowPendingLevelPlayerController` has no native C++ class. Raw outputs stay
  under ignored `local/analysis/`.

This note is written in our own words: no decompiler output, pseudo-code, addresses, byte offsets, storage widths,
vtable indices, or listing structure are reproduced here. **Every binary-derived rule below is UNVERIFIED in the
running game.** Section 6 gives the bl-sdk live confirmation checks.

---

## 1. Inventory of all 15 remaining `NotRead` paths

All remaining `NotRead` stops across `crates/ow-world/src/world/pawn_meshes.rs` (5),
`crates/ow-world/src/world/online.rs` (5), and `crates/ow-world/src/world/mission_numbers.rs` (5) are closed below
(0 `NotRead` stops left in any of the three files once implemented):

| ID | File & lines | Existing stop | Finding (UNVERIFIED in game) | Implementer action |
|---|---|---|---|---|
| PM1 | `crates/ow-world/src/world/pawn_meshes.rs:138` | `NO_HELPER` (`NotRead`) | `Engine.InstanceDataHelper` is always compiled into `Engine` in the real game; missing class-table entry is purely a host state | Reclassify from `NotRead` to `NotPorted` |
| PM2a | `crates/ow-world/src/world/pawn_meshes.rs:151` (unloaded `BodyClass`) | `lazy_body_class` (`NotRead`) | `WillowPawn.InitializePawnMeshes` performs zero lazy object loads | Reclassify unloaded handle from `NotRead` to `NotPorted` (host residency boundary) |
| PM2b | `crates/ow-world/src/world/pawn_meshes.rs:151` (failed `BodyClass`) | `lazy_body_class` (`NotRead`) | Failed definition load is a host store error, not unread native logic | Reclassify failed handle from `NotRead` to `NotPorted` (or `BadData`) |
| PM3a | `crates/ow-world/src/world/pawn_meshes.rs:197` (`BodyClass.UseRootMotion`) | `ROOT_MOTION` (`NotRead`) | **Confirmed by cooked `SkeletalMeshComponent` property order:** writes `Pawn.Mesh.RootMotionMode = 3` (`RMM_Accel`) right after `InitializeBodyComposition` | Preflight `Pawn.Mesh` non-None, resident, and declaring byte `RootMotionMode`; write `3` after build |
| PM3b | `crates/ow-world/src/world/pawn_meshes.rs:197` (`BodyClass.UseRootRotation`) | `ROOT_MOTION` (`NotRead`) | **Confirmed by cooked `SkeletalMeshComponent` property order:** writes `Pawn.Mesh.RootMotionRotationMode = 1` (`RMRM_RotateActor`) right after `InitializeBodyComposition` | Preflight `Pawn.Mesh` non-None, resident, and declaring byte `RootMotionRotationMode`; write `1` after build |
| ON1 | `crates/ow-world/src/world/online.rs:197` (`server_change_name`) | unread `GameInfo.ChangeName` subclass override (`NotRead`) | **Cooked census:** `Engine.GameInfo.ChangeName` is the ONLY `ChangeName` export in all 9 packages (0 of 4 subclasses override it) | Remove `NotRead` gate; dispatch any resolved `ChangeName` through the VM (or refuse unknown synthetic override as `NotPorted`) |
| ON2 | `crates/ow-world/src/world/online.rs:212`, `L218` (`UNREAD`) | `WillowPlayerInput.SetupInputDevices()` (`NotRead`) | **Decoded:** clears and rebuilds `WillowPlayerInput`'s native key-action, dual-axis, and axis binding tables/maps from `WillowGlobals` and character-class `InputDeviceDefinition` lists; zero writes outside input-binding tables | Reclassify from `NotRead` to `NotPorted` / `LayerAbsent` (input-device binding layer) |
| ON3 | `crates/ow-world/src/world/online.rs:314` (`subsystem`) | uninitialized `OnlineSubsystem.PlayerInterface` (`NotRead`) | **Decoded (`OnlineSubsystemSteamworks.Init`):** binds `PlayerInterface` to `this` (`OnlineSubsystemSteamworks`) during Steamworks SDK initialization; `GetOnlineSubsystem` only reads `GameEngine.OnlineSubsystem` on the engine singleton | Reclassify missing host `OnlineSetUp.interfaces` from `NotRead` to `NotPorted` / `LayerAbsent` |
| ON4 | `crates/ow-world/src/world/online.rs:330` (`subsystem`) | non-Steamworks `PlayerInterface` class (`NotRead`) | **Cooked census:** `OnlineSubsystemSteamworks` is the SOLE concrete `OnlineSubsystem` / `OnlinePlayerInterface` in PC Borderlands 2 (3 `OnlineSubsystem` classes total: 2 abstract + Steamworks) | Reclassify non-Steamworks `PlayerInterface` from `NotRead` to `NotPorted` (unsupported platform/synthetic class) |
| ON5 | `crates/ow-world/src/world/online.rs:384` (`steamworks_login_status`) | unfilled Steamworks login state (`NotRead`) | `GetLoginStatus` rule is already read (`L391-405`); `LoggedInPlayerNum` / `LoggedInStatus` are initialized by external Steamworks SDK inside `OnlineSubsystemSteamworks.Init` | Reclassify missing host `OnlineSetUp.login_state` from `NotRead` to `NotPorted` / `LayerAbsent` |
| MN1 | `crates/ow-world/src/world/mission_numbers.rs:182` (`current_playthrough`) | `CONTROLLER_OVERRIDE` (`NotRead`) | **Cooked + binary census:** `WillowPlayerController` has only 1 subclass (`WillowPendingLevelPlayerController`), which is pure UnrealScript with no native class override for `GetCurrentPlaythrough` | Replace exact-class check with `is_child_of(..., WillowPlayerController)` (`Script` error for non-`WillowPlayerController`) |
| MN2 | `crates/ow-world/src/world/mission_numbers.rs:198` (`current_playthrough`) | `GRI_OVERRIDE` (`NotRead`) | **Cooked census:** `WillowGame.WillowGameReplicationInfo` has **0** strict subclasses in all 9 packages | Remove strict-subclass `NotRead` at `L197-199`; read `CurrentPlaythrough` on any `WillowGameReplicationInfo` |
| MN3 | `crates/ow-world/src/world/mission_numbers.rs:391` (`from_tracker`) | `NONE_ENTRY` (`NotRead`) | **Decoded:** `GetActiveMissionNumber` dereferences each `GetAllMissions` element unchecked (null-pointer crash in C++); `GetAllMissions` copies `MissionList[i].MissionDef` | Reclassify `None` entry from `NotRead` to `Script` / bad data error |
| MN4a | `crates/ow-world/src/world/mission_numbers.rs:561` (`y_bound`, negative bound) | `FOCUS_BOUND` (`NotRead`) | **Decoded (`WillowGFxMovie3D` clamp helper):** exact IEEE 754 `if y < -bound { -bound } else if y < bound { y } else { bound }`; for `y == 0.0` and `bound < 0.0`, writes `-bound > 0.0` | Implement exact native clamp branch order (removing `NotRead`) |
| MN4b | `crates/ow-world/src/world/mission_numbers.rs:561` (`y_bound`, NaN bound) | `FOCUS_BOUND` (`NotRead`) | **Decoded (`WillowGFxMovie3D` clamp helper):** both `<` tests are false for `NaN`, so native falls through and writes `bound` (`NaN`) | Implement exact native clamp (or refuse non-finite stage as `Script`/`NotPorted` if finite vectors are enforced; never `NotRead`) |

---

## 2. `crates/ow-world/src/world/pawn_meshes.rs` (PM1–PM3b)

All rules in this section are **UNVERIFIED in the running game (high confidence from direct executable inspection and
cooked `Engine.upk` property-chain verification).**

### 2.1 Host class-table and residency boundaries (PM1, PM2a, PM2b)
- `WillowPawn.InitializePawnMeshes` and `WillowPlayerPawn.InitializePawnMeshes` share the exact same implementation.
- **PM1 (`pawn_meshes.rs:138`, `NO_HELPER`):** the native retrieves the class default object of
  `Engine.InstanceDataHelper` and checks that it is an instance of `InstanceDataHelper`. In the real game that class is
  always compiled into `Engine`; its absence from the host class table is a host state (`NotPorted`, not `NotRead`).
- **PM2a & PM2b (`pawn_meshes.rs:151`, `lazy_body_class`):** the native reads `Pawn.BodyClass` directly as a resident
  object reference with zero lazy object or package loads. Refusing an unloaded or failed `BodyClass` handle so the call
  stays load-free is purely a host residency / store boundary (`NotPorted` for unloaded; `NotPorted` or `BadData` for
  failed).

### 2.2 Exact root-motion field writes on `Pawn.Mesh` (PM3a, PM3b, `pawn_meshes.rs:197`)
- [NATIVE_INIT_PAWN_MESHES.md](NATIVE_INIT_PAWN_MESHES.md) section 2 step 4 previously left `RootMotionMode` and
  `RootMotionRotationMode` labeled "named by fit only" because `class_layout.py` stopped on a `MapProperty` in
  `SkeletalMeshComponent`.
- Direct inspection of `Engine.SkeletalMeshComponent`'s cooked property chain in `Engine.upk` (`RootMotionMode`,
  `PreviousRMM`, `PendingRMM`, `OldPendingRMM`, `bRMMOneFrameDelay`, `RootMotionRotationMode`) confirms that the two
  byte writes on `Pawn.Mesh` in `WillowPawn.InitializePawnMeshes` target those two reflected properties:
  - **PM3a (`BodyClass.UseRootMotion == true`):** writes `Pawn.Mesh.RootMotionMode = 3` (`ERootMotionMode.RMM_Accel`).
  - **PM3b (`BodyClass.UseRootRotation == true`):** writes `Pawn.Mesh.RootMotionRotationMode = 1`
    (`ERootMotionRotationMode.RMRM_RotateActor`).
- **Null-mesh behavior and Off preflight:** native code dereferences `Pawn.Mesh` without a null check when either flag is
  set (only reached when `BodyComposition.Attachments` is non-empty and at least one of `UseRootMotion` or
  `UseRootRotation` is true). Before `body_composition` commits its first write:
  - if either flag is true, preflight that `Pawn.Mesh` is declared and non-None (else script error), resident (else
    `NotPorted`), and declares byte property `RootMotionMode` (when `UseRootMotion`) and/or `RootMotionRotationMode`
    (when `UseRootRotation`) (else script error);
  - after `body_composition` finishes, write `Mesh.RootMotionMode = 3` and/or `Mesh.RootMotionRotationMode = 1` in
    that order, eliminating `ROOT_MOTION` `NotRead` completely.

---

## 3. `crates/ow-world/src/world/online.rs` (ON1–ON5)

All rules in this section are **UNVERIFIED in the running game (high confidence from cooked package censuses and direct
executable inspection).**

### 3.1 `GameInfo.ChangeName` subclass census (ON1, `online.rs:197`)
- Full export scan across all nine script packages finds **five** classes in the `Engine.GameInfo` hierarchy:
  `Engine.GameInfo`, `GameFramework.PlayerCollectorGame`, `GearboxFramework.GearboxGameInfo`,
  `WillowGame.WillowGameInfo`, and `WillowGame.WillowCoopGameInfo`.
- Across all nine packages, **`Engine.GameInfo.ChangeName` is the ONLY export named `ChangeName`**. Zero subclasses
  override it.
- In `online.rs:197`, remove the `NotRead` override gate: dispatch the resolved `ChangeName` function through the VM as
  installed script (matching UnrealScript virtual dispatch; if a synthetic test subclass overrides `ChangeName` with an
  unmodeled body, treat any policy refusal as `NotPorted`, never `NotRead`).

### 3.2 `WillowPlayerInput.SetupInputDevices()` behavioral contract (ON2, `online.rs:212`, `L218`)
- **Inputs:** receiver `WillowPlayerInput` (and its `Outer` when it is a `WillowPlayerController`), `WillowGlobals`
  default `InputDeviceDefinition` lists, character-class `InputDeviceDefinition` lists (when present on the outer
  `WillowPlayerController`), and the controller's local user custom keybinds (when its local user index is non-negative).
- **Observable results & side effects:**
  - Clears and rebuilds `WillowPlayerInput`'s internal native binding tables and name-keyed lookup maps (action
    bindings, dual-axis pairs, axis bindings, and cached binding maps) from global defaults plus character-class device
    definitions, substituting any custom keybinds for a non-negative local user index.
  - Writes **zero** gameplay state outside `WillowPlayerInput`'s internal input-binding tables, and
    `WillowPlayerController.SetupInputDevices` skips the call completely when `PlayerInput` is `None` or not a
    `WillowPlayerInput`.
- **Implementer action:** reclassify `WillowPlayerInput.SetupInputDevices()` (`online.rs:212`, `L218`) from `NotRead` to
  **`NotPorted` / `LayerAbsent`** (input-device binding layer).

### 3.3 `OnlineSubsystemSteamworks` initialization and sole concrete class census (ON3–ON5)
- **ON4 (`online.rs:330`):** full class census across all nine script packages finds **three** `Engine.OnlineSubsystem`
  classes total: `Engine.OnlineSubsystem` (abstract base), `IpDrv.OnlineSubsystemCommonImpl` (abstract common base), and
  `OnlineSubsystemSteamworks.OnlineSubsystemSteamworks` (**sole** concrete `OnlineSubsystem` and **sole**
  `OnlinePlayerInterface` implementation in PC Borderlands 2; `GearboxFramework.SparkInterfaceImpl.GetLoginStatus` is
  the SHiFT Spark service, not `OnlineSubsystem.PlayerInterface`). Any non-Steamworks `PlayerInterface` is therefore an
  unsupported platform / synthetic class -> reclassify from `NotRead` to **`NotPorted`**.
- **ON3 (`online.rs:314`) and ON5 (`online.rs:384`) behavioral contract:**
  - **Inputs:** receiver `OnlineSubsystemSteamworks` (for `Init`), engine singleton (for `GameEngine.GetOnlineSubsystem`).
  - **Observable results & side effects:**
    - `OnlineSubsystemSteamworks.Init()` resets `LoggedInPlayerNum = -1` and `LoggedInStatus = 0` (`LS_NotLoggedIn`),
      runs Steamworks SDK initialization to populate `LoggedInPlayerNum` and `LoggedInStatus` from Steam user state, and
      dispatches the subsystem's interface-setter script events (`SetPlayerInterface(this)`,
      `SetPlayerInterfaceEx(this)`, `SetSystemInterface(this)`, `SetGameInterface(...)`, etc.) so
      `OnlineSubsystem.PlayerInterface` points to `this` (`OnlineSubsystemSteamworks`).
    - `GameEngine.GetOnlineSubsystem()` returns `GameEngine.OnlineSubsystem` when the engine singleton is a `GameEngine`
      (else `None`) with zero side effects.
  - **Implementer action:** both `OnlineSetUp.interfaces` (`L314`) and `OnlineSetUp.login_state` (`L384`) guard external
    Steamworks SDK initialization state, not unread native logic -> reclassify both from `NotRead` to **`NotPorted` /
    `LayerAbsent`**.

---

## 4. `crates/ow-world/src/world/mission_numbers.rs` (MN1–MN4b)

All rules in this section are **UNVERIFIED in the running game (high confidence from cooked package censuses and direct
executable inspection).**

### 4.1 `WillowPlayerController` and `WillowGameReplicationInfo` subclass censuses (MN1, MN2)
- **MN1 (`mission_numbers.rs:182`, `CONTROLLER_OVERRIDE`):**
  - Across all nine script packages, `WillowGame.WillowPlayerController` has **only one** strict subclass:
    `WillowGame.WillowPendingLevelPlayerController`.
  - `WillowPendingLevelPlayerController` has **no** native class or override in `Borderlands2.exe` (pure UnrealScript
    subclass declaring only `PostBeginPlay`, `Destroyed`, `GenericPlayerInitialization`, `GetPlayerStandIn`,
    `ClearPlayerStandIn`, `GetLoginStatus`, and `HandleSignInChange`—no `GetCurrentPlaythrough`).
  - Therefore every `WillowPlayerController` subclass in the game inherits `WillowPlayerController`'s exact native
    `GetCurrentPlaythrough` virtual. Replace the exact-class check at `mission_numbers.rs:181` with
    `is_child_of(class, WillowPlayerController)` (returning a script error if called on a non-`WillowPlayerController`,
    removing `CONTROLLER_OVERRIDE` `NotRead`).
- **MN2 (`mission_numbers.rs:198`, `GRI_OVERRIDE`):**
  - Across all nine script packages, `WillowGame.WillowGameReplicationInfo` has **zero** strict subclasses.
  - Remove the strict-subclass `NotRead` at `mission_numbers.rs:197-199` so any `WillowGameReplicationInfo` reads
    `CurrentPlaythrough` directly.

### 4.2 `None` entry in `MissionTracker.GetAllMissions` (MN3, `mission_numbers.rs:391`)
- Direct inspection of `WillowPlayerController.GetActiveMissionNumber` confirms the loop over `GetAllMissions` calls
  `MissionTracker.GetMissionStatus(entry)` and immediately dereferences `entry` **unchecked** to read `bPlotCritical`
  and `DlcExpansion` (no null check: a `None` element would dereference null in native C++).
- `MissionTracker.GetAllMissions` simply copies `MissionList[i].MissionDef` for each record in `MissionList`; in a
  valid tracker every entry is a non-null `MissionDefinition`.
- Therefore a `None` entry in `GetAllMissions` is malformed data, not unread native logic -> reclassify `L391` from
  `NotRead` to a **`Script` / bad-data error** (matching every other malformed field in `mission_numbers.rs`).

### 4.3 `WillowGFxMovie3D.FocusOn` Y-offset clamp behavioral contract (MN4a, MN4b, `mission_numbers.rs:561`)
- **Inputs:** receiver `WillowGFxMovie3D`, target `Thing` (`GFxObject` or `None`), and single-precision movie stage
  parameters (`stage_height`, `stage_scale`).
- **Observable results:**
  - `FocusObject` is updated to `Thing`, `FocusOffset.X` and `FocusOffset.Z` end at `0.0`, and `FocusOffset.Y` is
    clamped using `bound = (stage_height - stage_scale * stage_height) * 0.5` (`f32`) with exact IEEE 754 branch order:
    - if `y < -bound` -> **`-bound`**;
    - else if `y < bound` -> **`y`**;
    - else -> **`bound`**.
  - For `FocusOn(None)` (where `y == 0.0`):
    - **Non-negative bound (`bound >= 0.0`, including `FocusStage.NO_PLAYER` `(0.0, 0.0)`):** writes **`0.0`**.
    - **Negative bound (`MN4a`, `bound < 0.0`, e.g. `scale > 1.0`):** `0.0 < -bound` holds -> writes **`-bound`** (a
      positive float).
    - **NaN bound (`MN4b`, `bound.is_nan()`):** both `<` comparisons evaluate false (IEEE 754 unordered) -> falls through
      to `else` and writes **`bound` (`NaN`)**.
- **Side effects and observable ordering constraints:** `FocusOn(Thing)` runs the chain step on `Thing` and writes
  `FocusObject = Thing` before recomputing `FocusOffset` (zeroing `FocusOffset`, centering `X`/`Y` when `FocusObject !=
  None`, resetting `X = 0.0` and `Z = 0.0`, and applying the Y clamp).
- **Implementer action:** replace `y_bound`'s `NotRead` (`L561`) with the exact native clamp function
  `clamp_focus_y(y, stage)` (or if the host forbids storing `NaN` in `FocusOffset`, refuse `NaN` as `Script` /
  `NotPorted`, never `NotRead`).

---

## 5. Unit-test impact for the implementer lane

1. **`crates/ow-world/src/world/pawn_meshes_tests.rs` (and `body_composition_tests.rs`):**
   - `no_helper_class_is_not_read` (`L127`, `L136`, `L334`) and `lazy_body_class` (`L311`): update expected missing
     kind from `NotRead` to `NotPorted` (zero writes and zero loads preserved).
   - Root-motion tests (`pawn_meshes_tests.rs:359` and `body_composition_tests.rs`): update to verify that
     `UseRootMotion` writes `Pawn.Mesh.RootMotionMode = 3` and `UseRootRotation` writes
     `Pawn.Mesh.RootMotionRotationMode = 1` after the body-composition build, and that a missing/None `Mesh` refuses
     before the build's first write.
2. **`crates/ow-world/src/world/online_tests.rs`:**
   - `L213` (uninitialized `PlayerInterface`), `L244` (unfilled Steamworks login state), `L311`/`L459`
     (`WillowPlayerInput.SetupInputDevices`), and `L412` (non-Steamworks `PlayerInterface`): update expected missing
     kind from `NotRead` to `NotPorted` (or `LayerAbsent`).
   - `L437` (`ServerChangeName` on `ToyGameInfo`): update to verify that a `ChangeName` override runs through the VM as
     installed script (or asserts `NotPorted` if a policy guard is kept).
3. **`crates/ow-world/src/world/mission_numbers_tests.rs`:**
   - `L474`/`L482` (`CONTROLLER_OVERRIDE`) and `L596` (`GRI_OVERRIDE`): update to verify that subclasses of
     `WillowPlayerController` and `WillowGameReplicationInfo` read `CurrentPlaythrough` cleanly (and non-`WillowPlayerController`
     returns a script error).
   - `L516`/`L529`/`L641` (`NONE_ENTRY`): update to assert a `Script` bad-data error (preserving partial-writes behavior
     where applicable).
   - `L759`/`L762`/`L820` (`FOCUS_BOUND`): update to verify the exact IEEE 754 clamp results (`-bound` for negative
     bound, `NaN`—or `Script`/`NotPorted` if non-finite vectors are rejected—for NaN bound).

---

## 6. Live bl-sdk confirmation checks (not yet run)

1. **`InitializePawnMeshes` root motion:** spawn a pawn whose `BodyClass` sets `UseRootMotion` and/or `UseRootRotation`
   and inspect `Pawn.Mesh.RootMotionMode` (expect `3`, `RMM_Accel`) and `Pawn.Mesh.RootMotionRotationMode` (expect `1`,
   `RMRM_RotateActor`) immediately after `InitializePawnMeshes()`.
2. **`WillowPlayerInput.SetupInputDevices`:** call `SetupInputDevices()` on a live `WillowPlayerInput` and verify no
   gameplay state on `WillowPlayerController` or `WillowPawn` changes.
3. **`OnlineSubsystemSteamworks` `PlayerInterface`:** read `GameEngine.GetOnlineSubsystem().PlayerInterface` on a live
   PC client and confirm it references the `OnlineSubsystemSteamworks` instance itself.
4. **`WillowGFxMovie3D.FocusOn(None)`:** call `FocusOn(None)` on an active `QuestAcceptGFxMovie` and verify
   `FocusObject == None` and `FocusOffset == (0, 0, 0)`.
