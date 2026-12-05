# `pawn_interface` and `pawn_interface::read_only` remaining `QueryInterface` gaps (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-PAWN-INTERFACE-GAPS`, decision `2026-12-05-57`. The native rules were read from the game executable with Ghidra (`tools/ghidra/run.ps1 -ReadOnly`, under the machine lock) alongside a whole-executable virtual-table census across all nine cooked script packages, and property names and cooked interface class paths were verified against the installed packages (`ow-package` and `tools/ghidra/class_layout.py`). Everything here is written in our own words: no decompiler output, pseudo-code, addresses, offsets, bit positions, vtable indices, or listing structure is reproduced here, and all raw outputs remain under ignored `local/analysis/`. **Every behavioral rule below is UNVERIFIED in the running game** until confirmed by the live `bl-sdk` session in section 7.

**Clean room.** The lane that wrote this note implements none of it. A fresh implementer codes the rules in `crates/ow-combat/src/pawn_interface.rs` and `crates/ow-combat/src/pawn_interface/read_only.rs` from this note alone (together with the already-documented base rules in [NATIVE_PAWN_AI_INTERFACE.md](NATIVE_PAWN_AI_INTERFACE.md) section 2 and [NATIVE_GEARBOXMIND_QUERYINTERFACE.md](NATIVE_GEARBOXMIND_QUERYINTERFACE.md) section 2).

**What this note closes.** Every remaining `NotRead` stop in `crates/ow-combat/src/pawn_interface.rs` (8 sites) and `crates/ow-combat/src/pawn_interface/read_only.rs` (8 sites) on `origin/main` (`36afe7232`), plus the previously missing read-only form for `ActorComponent` and one previously undiscovered native `Pawn` override (`WillowGame.WillowWeaponPawn`). After these rules and port-boundary reclassifications land, **zero `NotRead` stops remain in either file**; the only remaining `NotYet` refusals are typed `NotPorted` port-architecture guards (unattached AI components while map-placed component attachment is unported, and unloaded definition handles or unresolved interface layouts under load-free dispatch).

## Summary

| Area / class subtree | Native rule (own words) | What it retires in `ow-combat` | Confidence | Status |
|---|---|---|---|---|
| `Engine.ActorComponent` subtree (all 160 classes: 156 native, 4 script-only) | Single shared rule across every subclass: per-component repeat guard, then plain `Object` answer, then `Owner` delegation when `Owner` is set, else none; never inspects `bAttached` | Retires the 4-class `COMPONENT_RULE_CLASSES` allowlist and its `NotRead` refusal; adds a read-only form for `ActorComponent`; reclassifies the Hub's unattached-AI-component guard from `NotRead` to `NotPorted` across the `AIComponent` subtree | high | UNVERIFIED |
| `Engine.Controller` subtree (all 12 classes: 10 native, 2 script-only) | Nine native classes plus script-only `Engine.Admin` share `Controller`'s rule; only `WillowPlayerController` (and script-only `WillowPendingLevelPlayerController`) adds an override. Pawn accessor reads `MyWillowPawn` on `WillowMind` and `WillowPlayerController` (and descendants), and `Pawn` on the other 8 native classes (and descendants) | Retires `Engine.PlayerController`'s `NotRead` rule, `OPEN_ANSWERS`, and `ClassPolicy` (`READ_INTERFACE_ANSWER`, `READ_PAWN_ACCESSOR`, `first_unread_native`) | high | UNVERIFIED |
| `WillowGame.WillowPlayerController` (and `WillowPendingLevelPlayerController`) | Per-controller repeat guard, then `Controller`'s rule (using `MyWillowPawn`); only when that declines and the asked interface is exact `WillowGame.IWeatherBehavior` and `Controller.Pawn` is set, delegates to `Controller.Pawn` directly when it is not an `Engine.Vehicle`, or to `Vehicle.Driver` when `Controller.Pawn` is an `Engine.Vehicle` and has a `Driver` (else none) | Retires `WillowPlayerController`'s `IAIInterface` `NotRead` (`OPEN_ANSWERS`) and covers `IWeatherBehavior` completely | high | UNVERIFIED |
| `WillowGame.WillowAIPawn` (and `WillowAICranePawn`, `DeployableTurretActor`) | Per-pawn repeat guard, then `Pawn`'s rule; only when that declines and the asked interface is exact `WillowGame.IPlayerMaster` and `PlayerMaster` is set, delegates to `PlayerMaster` | Retires `WillowAIPawn`'s `IPlayerMaster` `NotRead` in both ordinary and read-only forms | high | UNVERIFIED |
| `WillowGame.WillowVehicle` (and all 5 subclasses) | Per-vehicle repeat guard; for leaf name `IAnimBehavior` tries `Mesh` first (falling through to `Pawn`'s rule if `Mesh` is absent or declines); else for leaf name `IAIInterface` when `IsAIControlled` is true and `Controller` is set tries `Controller` first (falling through if it declines); then runs `Pawn`'s rule | Retires `WillowVehicle`'s `NotRead` in both ordinary and read-only forms (and corrects the old comment claiming human-controlled vehicles skip `Pawn`'s rule) | high | UNVERIFIED |
| `WillowGame.WillowWeaponPawn` | Per-weapon-pawn repeat guard; when the asked interface is exact `Engine.IBalancedActor` and `MyVehicle` is set, delegates directly to `MyVehicle` and returns its answer (none included, no fallback to `Pawn`'s rule); otherwise runs `Pawn`'s rule | Closes a previously undiscovered native override that was silently inheriting `Pawn`'s rule | high | UNVERIFIED |
| Lazy-load / set-up residency guards (`pawn_interface.rs` and `read_only.rs`) | Native `QueryInterface` operates strictly on in-memory resident pointers and triggers zero writes, loads, or random draws | Reclassifies unloaded definition-handle and undefined/unresolved interface-layout refusals in `ow-combat` from `NotRead` to `NotPorted` | high | UNVERIFIED |

## 1. Whole-executable and cooked-package census

Every class descending from `Engine.ActorComponent`, `Engine.Controller`, and `Engine.Pawn` across the nine installed cooked script packages (`Core`, `Engine`, `GameFramework`, `IpDrv`, `OnlineSubsystemSteamworks`, `AkAudio`, `GearboxFramework`, `WinDrv`, `WillowGame`) was enumerated and its native `QueryInterface` entry checked against the game executable (193 classes total, 100 percent resolved):

- **`Engine.ActorComponent` subtree (160 classes: 156 native, 4 script-only).** All 156 native classes share the single `ActorComponent` implementation. The 4 script-only subclasses (`WillowGame.DebugArrowComponent`, `WillowGame.NxFootForceFieldComponent`, `WillowGame.RotationArrowComponent`, `WillowGame.WillowAIEncounterComponent`) inherit the same native implementation without overriding it. Zero subclasses of `ActorComponent` override `QueryInterface` anywhere in the executable.
- **`Engine.Controller` subtree (12 classes: 10 native, 2 script-only).**
  - `Controller`'s `QueryInterface` implementation is shared by 9 native classes (`Engine.Controller`, `Engine.AIController`, `Engine.PlayerController`, `Engine.DebugCameraController`, `GameFramework.GamePlayerController`, `GearboxFramework.GearboxAIController`, `GearboxFramework.GearboxMind`, `GearboxFramework.GearboxPlayerController`, `WillowGame.WillowMind`) and inherited by script-only `Engine.Admin`.
  - `WillowPlayerController`'s `QueryInterface` implementation is used by native `WillowGame.WillowPlayerController` and inherited by script-only `WillowGame.WillowPendingLevelPlayerController`.
  - The controller's virtual pawn accessor ("its pawn") across all 10 native classes has exactly two implementations: `WillowGame.WillowMind` and `WillowGame.WillowPlayerController` (plus script-only `WillowPendingLevelPlayerController`) read `MyWillowPawn`, while the other 8 native classes (plus script-only `Engine.Admin`) read `Pawn`.
- **`Engine.Pawn` subtree (21 classes: 20 native, 1 script-only).**
  - `Pawn`'s `QueryInterface` implementation is shared by 11 native classes: `Engine.Pawn`, `Engine.MatineePawn`, `Engine.Scout`, `Engine.Vehicle`, `Engine.SVehicle`, `GameFramework.GamePawn`, `GearboxFramework.GearboxPawn`, `WillowGame.WillowPawn`, `WillowGame.WillowPlayerPawn`, `WillowGame.WillowScout`, and `WillowGame.WillowVehicleBase`.
  - `WillowAIPawn`'s `QueryInterface` implementation is shared by 3 native classes: `WillowGame.WillowAIPawn`, `WillowGame.WillowAICranePawn`, and `WillowGame.DeployableTurretActor`.
  - `WillowVehicle`'s `QueryInterface` implementation is shared by 5 native classes (`WillowGame.WillowVehicle`, `WillowGame.WillowVehicle_ChopperVehicle`, `WillowGame.WillowVehicle_FlyingVehicle`, `WillowGame.WillowVehicle_Tank`, `WillowGame.WillowVehicle_WheeledVehicle`) and inherited by script-only `WillowGame.WillowVehicle_Turret`.
  - `WillowWeaponPawn`'s `QueryInterface` implementation is used by 1 native class: `WillowGame.WillowWeaponPawn` (which extends `WillowGame.WillowVehicleBase`).
- **Cooked interface class paths.** All eight interfaces referenced across these rules were verified in the cooked packages: `Engine.IAnimBehavior`, `Engine.IBalancedActor`, `Engine.ISoundBehavior`, `Engine.IWorldBody`, `GearboxFramework.IAIInterface`, `GearboxFramework.IFlagProvider`, `WillowGame.IPlayerMaster`, and `WillowGame.IWeatherBehavior`.

## 2. `Engine.ActorComponent` subtree (all 160 classes, UNVERIFIED)

### 2.1 Native behavior

Every `Engine.ActorComponent` and every subclass runs one rule when asked for an interface class `I`:

1. **Per-component repeat guard.** If this component is already answering a `QueryInterface` call through this rule further up the current chain, return none immediately, regardless of which interface each call asked for. Otherwise mark this component as answering until the rule returns.
2. **Plain `Object` answer.** Ask the component's own class chain for `I` (the declared interfaces in the package tables). If that returns an object, unmark and return it. If it fails or refuses, unmark and propagate the error or refusal unchanged.
3. **Owner delegation.** Read the component's `Owner` property (an object reference to `Engine.Actor` or a subclass).
   - If `Owner` is absent, unmark and return none.
   - If `Owner` is set, delegate `QueryInterface(I)` to `Owner` through the active dispatch, unmark, and return `Owner`'s answer (none included).

The native rule performs zero heap writes, zero package loads, and zero random draws, and it **never** reads `bAttached`.

### 2.2 Off registration, read-only form, and the unattached AI component guard

- **Single registration on `Engine.ActorComponent`.** Register the rule once on `Engine.ActorComponent` with both an ordinary form and a read-only form (`component_read_only`), retiring the 4-class `COMPONENT_RULE_CLASSES` exact-class allowlist and its `NotRead` refusal. Adding the read-only form also closes the existing `NotPorted` gap whenever a read-only chain from `Controller` through `Pawn` to `Mesh` reaches a component.
- **`Owner` schema validation.** Preserve the existing strict validation: `Owner` must be declared on the receiver's class as an object reference targeting `Engine.Actor` or a subclass; an undeclared or mistyped `Owner` is a script error, never treated as absent. Because any subclass of `Engine.ActorComponent` can now reach this rule (including synthetic subclasses in tests), validate `Owner` against the receiver's actual class rather than only a fixed four-class table (checking `Engine.Actor` ancestry purely from the already-loaded class table on the read-only path, with zero loads).
- **Unattached AI component guard (`NotPorted`, not `NotRead`).** As recorded in [NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md](NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md) section 4, `Owner` being absent on a map-placed AI component while `bAttached` is false reflects an unported engine step (component attachment) rather than an unread native rule. Keep that Hub guard in Off, extend it from the old two-class exact list to any receiver whose class derives from `GearboxFramework.AIComponent` (covering `AIComponent`, `WillowAIComponent`, `WillowAIBlackboardComponent`, `WillowAIDenComponent`, and `WillowAIEncounterComponent`), and reclassify the refusal from `NotRead` to **`NotPorted`**. When `Owner` is absent on an AI component whose `bAttached` is true, return none as before; when `bAttached` is undeclared or not a boolean on an AI component reaching that check, return a script error. For non-`AIComponent` subclasses of `Engine.ActorComponent`, `bAttached` is never read and absent `Owner` returns none directly.

## 3. `Engine.Controller` subtree and `WillowPlayerController` (all 12 classes, UNVERIFIED)

### 3.1 Complete `Controller` coverage and pawn accessors

Because all 10 native `Controller` classes and both script-only subclasses have been read:

- `Controller`'s rule ([NATIVE_GEARBOXMIND_QUERYINTERFACE.md](NATIVE_GEARBOXMIND_QUERYINTERFACE.md) section 2) applies to `Engine.Controller`, `Engine.AIController`, `Engine.PlayerController`, `Engine.DebugCameraController`, `Engine.Admin`, `GameFramework.GamePlayerController`, `GearboxFramework.GearboxAIController`, `GearboxFramework.GearboxMind`, `GearboxFramework.GearboxPlayerController`, and `WillowGame.WillowMind`.
- The pawn accessor ("its pawn") reads `MyWillowPawn` on `WillowGame.WillowMind` and `WillowGame.WillowPlayerController` (and their subclasses, including `WillowGame.WillowPendingLevelPlayerController`), and reads `Pawn` on `Engine.Controller` and all other `Controller` subclasses. Structural layout verification of `WillowPlayerController` (including its map property) places `MyWillowPawn` cleanly and matches the class's native registered size to the byte.
- **Retired refusals.** Retire the `Engine.PlayerController` `NotRead` rule, retire `OPEN_ANSWERS`, and retire `ClassPolicy` (`READ_INTERFACE_ANSWER`, `READ_PAWN_ACCESSOR`, `first_unread_native`). Register `Controller`'s rule with `Pawn` on `Engine.Controller`, `Controller`'s rule with `MyWillowPawn` on `WillowGame.WillowMind`, and `WillowPlayerController`'s rule (section 3.2) on `WillowGame.WillowPlayerController`.

### 3.2 `WillowGame.WillowPlayerController` rule

Inherited by `WillowGame.WillowPendingLevelPlayerController` and any other subclass. Asked for an interface class `I`, a `WillowPlayerController` `C` answers as follows:

1. **Per-controller repeat guard.** If `C` is already answering a `QueryInterface` call through `WillowPlayerController`'s rule further up the current chain, return none immediately, regardless of which interface each call asked for. Otherwise mark `C` under `WillowPlayerController`'s own guard tag until the rule returns.
2. **Superclass (`Controller`) step.** Run `Controller`'s rule on `C` using `MyWillowPawn` as "its pawn" (with `Controller`'s own distinct guard tag so step 2 runs normally, while any re-entrant callback from `MyWillowPawn` or `PlayerReplicationInfo` back to `C` for any interface is stopped immediately by step 1's guard). If `Controller`'s rule returns an object, unmark and return that object. If it fails or refuses, unmark and propagate the error or refusal unchanged.
3. **`WillowGame.IWeatherBehavior` fallback.** Only when step 2 returned none AND `I` is exact class `WillowGame.IWeatherBehavior` (not a parent or unrelated class with the same leaf name):
   - Read `Controller.Pawn` on `C` (specifically the base `Pawn` field, **not** `MyWillowPawn`; undeclared or non-object is a script error).
   - If `Controller.Pawn` is absent, unmark and return none.
   - If `Controller.Pawn` is set, check residency first (an unloaded definition handle is `NotPorted`).
   - Test whether `Controller.Pawn` is a vehicle (the native vehicle self-accessor returns the object itself for `Engine.Vehicle` and every subclass including `Engine.SVehicle`, `WillowGame.WillowVehicleBase`, `WillowGame.WillowVehicle`, and `WillowGame.WillowWeaponPawn`, and returns none for non-vehicle pawns such as `Engine.Pawn`, `WillowGame.WillowPlayerPawn`, and `WillowGame.WillowAIPawn`; in Off, test whether `Controller.Pawn`'s class derives from `Engine.Vehicle`, treating an absent `Engine.Vehicle` class in minimal synthetic worlds as non-vehicle).
   - **Non-vehicle pawn:** delegate `QueryInterface(I)` to `Controller.Pawn` through the active dispatch, unmark, and return its answer (none included).
   - **Vehicle pawn:** read `Driver` (declared on `Engine.Vehicle`) on `Controller.Pawn` (undeclared or non-object is a script error). If `Driver` is absent, unmark and return none. If `Driver` is set, delegate `QueryInterface(I)` to `Driver` through the active dispatch, unmark, and return its answer (none included).
4. **Otherwise:** unmark and return none.

For `GearboxFramework.IAIInterface` (and every interface other than `WillowGame.IWeatherBehavior`), `WillowPlayerController` adds no step beyond `Controller`'s rule with `MyWillowPawn`: a `WillowPlayerController` asked for `IAIInterface` checks its own declared interfaces, then asks `MyWillowPawn`, then (only if `MyWillowPawn` was set and declined) asks `PlayerReplicationInfo`.

## 4. `Engine.Pawn` subtree overrides (all 21 classes, UNVERIFIED)

All four `Pawn`-subtree implementations (`Pawn`, `WillowAIPawn`, `WillowVehicle`, `WillowWeaponPawn`) share the same properties: each has its own per-object repeat guard keyed by the receiver alone (independent of interface, distinct from `Pawn`'s own guard tag so subclass fallbacks into `Pawn`'s rule run normally while re-entrant callbacks back to the subclass are stopped), and each performs zero heap writes, zero package loads, and zero random draws.

### 4.1 `WillowGame.WillowAIPawn` (and `WillowAICranePawn`, `DeployableTurretActor`)

1. **Per-pawn repeat guard.** If the pawn is already answering through `WillowAIPawn`'s rule further up the chain (for any interface), return none immediately. Otherwise mark it until return.
2. **Superclass (`Pawn`) step.** Run `Pawn`'s rule on the pawn. If it returns an object, unmark and return that object without reading `PlayerMaster`. If it fails or refuses, unmark and propagate unchanged.
3. **`WillowGame.IPlayerMaster` fallback.** Only when step 2 returned none AND `I` is exact class `WillowGame.IPlayerMaster`:
   - Read `PlayerMaster` on the pawn (confirmed on `WillowGame.WillowAIPawn` as an object reference to `WillowPlayerController`; the field placement agrees with the neighboring `MyWillowMind` property shift in the native layout). An undeclared or non-object `PlayerMaster` is a script error; an unloaded pawn is `NotPorted`.
   - If `PlayerMaster` is absent, unmark and return none.
   - If `PlayerMaster` is set, delegate `QueryInterface(I)` to `PlayerMaster` through the active dispatch, unmark, and return its answer (none included).
4. **Otherwise:** unmark and return none.

Checking the exact `WillowGame.IPlayerMaster` match before reading `PlayerMaster` is observationally identical to checking `PlayerMaster` first on valid `WillowAIPawn` objects and keeps unrelated interface queries (such as `IAIInterface`) from requiring `PlayerMaster` to be present on minimal synthetic classes.

### 4.2 `WillowGame.WillowVehicle` (and all 5 subclasses)

Shared by `WillowGame.WillowVehicle`, `WillowGame.WillowVehicle_ChopperVehicle`, `WillowGame.WillowVehicle_FlyingVehicle`, `WillowGame.WillowVehicle_Tank`, `WillowGame.WillowVehicle_WheeledVehicle`, and script-only `WillowGame.WillowVehicle_Turret`.

1. **Per-vehicle repeat guard.** If the vehicle is already answering through `WillowVehicle`'s rule further up the chain (for any interface), return none immediately. Otherwise mark it until return.
2. **`IAnimBehavior` shortcut.** Compare `I`'s leaf name case-insensitively against `IAnimBehavior` (cooked `Engine.IAnimBehavior`). If it matches:
   - Read `Mesh` on the vehicle (undeclared or non-object is a script error; unloaded vehicle is `NotPorted`).
   - If `Mesh` is set, delegate `QueryInterface(I)` to `Mesh`. If `Mesh` returns an object, unmark and return that object. If `Mesh` fails or refuses, unmark and propagate unchanged. If `Mesh` is absent or returns none, proceed to step 4 (`Pawn`'s rule).
3. **AI-controlled `IAIInterface` shortcut.** Otherwise, compare `I`'s leaf name case-insensitively against `IAIInterface` (cooked `GearboxFramework.IAIInterface`). If it matches:
   - Evaluate the native `Pawn.IsAIControlled` predicate on the vehicle:
     - Determine the effective controller: `Controller` when set; otherwise, when `DrivenVehicle` is set, `DrivenVehicle.Controller` (checking `DrivenVehicle` residency first so an unloaded `DrivenVehicle` is `NotPorted`; undeclared or non-object `Controller` or `DrivenVehicle` is a script error).
     - If the effective controller is absent, `IsAIControlled` is false.
     - If the effective controller is set, check its residency first (unloaded is `NotPorted`), then read its boolean property `bIsHumanPlayer` (declared on `Engine.Controller`; undeclared or non-boolean is a script error). `IsAIControlled` is true when `bIsHumanPlayer` is false, and false when `bIsHumanPlayer` is true.
   - If `IsAIControlled` is true AND the vehicle's own `Controller` is set: delegate `QueryInterface(I)` to `Controller`. If `Controller` returns an object, unmark and return that object. If `Controller` fails or refuses, unmark and propagate unchanged. If `Controller` returns none, proceed to step 4 (`Pawn`'s rule).
   - Note on the degenerate case where `Controller` is absent while `DrivenVehicle.Controller` is a non-human AI controller: the native routine assumes a vehicle being controlled by AI has its own `Controller` populated and dereferences it directly; requiring the vehicle's own `Controller` to be set before running step 3's shortcut and otherwise falling through to step 4 (where `Pawn`'s rule asks `DrivenVehicle.Controller`) avoids any invalid dereference while matching every valid game state.
4. **Superclass (`Pawn`) fallback.** Run `Pawn`'s rule on the vehicle (own class, then `Controller` or `DrivenVehicle.Controller`, then `Mesh`, then none), unmark, and return its answer.

Note that this corrects the earlier comment in `pawn_interface.rs`: a human-controlled `WillowVehicle` (or an unpossessed `WillowVehicle`) does **not** skip `Pawn`'s rule when asked for `IAIInterface`; it only skips step 3's controller-before-own-class shortcut and still runs `Pawn`'s full rule in step 4.

### 4.3 `WillowGame.WillowWeaponPawn`

`WillowGame.WillowWeaponPawn` extends `WillowGame.WillowVehicleBase` (which itself uses `Pawn`'s rule) and is the only class using this override.

1. **Per-weapon-pawn repeat guard.** If the weapon pawn is already answering through `WillowWeaponPawn`'s rule further up the chain (for any interface), return none immediately. Otherwise mark it until return.
2. **`Engine.IBalancedActor` direct delegation.** If `I` is exact class `Engine.IBalancedActor`:
   - Read `MyVehicle` (declared on `WillowGame.WillowWeaponPawn` as an object reference to `WillowGame.WillowVehicle`; undeclared or non-object is a script error; unloaded weapon pawn is `NotPorted`).
   - If `MyVehicle` is set, delegate `QueryInterface(I)` to `MyVehicle`, unmark, and **return `MyVehicle`'s answer directly, none included**. Do **not** fall through to `Pawn`'s rule when `MyVehicle` declines.
   - If `MyVehicle` is absent, proceed to step 3.
3. **Superclass (`Pawn`) fallback.** For any interface other than `Engine.IBalancedActor`, or for `Engine.IBalancedActor` when `MyVehicle` is absent, run `Pawn`'s rule on the weapon pawn, unmark, and return its answer.

## 5. Off implementation boundaries, write-free contract, and `NotPorted` reclassifications

### 5.1 Zero writes and `after_partial_writes`

Every native `QueryInterface` rule in this note is strictly read-only: zero heap property writes, zero object allocations, zero random draws, and zero package loads. Every refusal and error returns before or without mutating any VM or heap state, so partial-write recovery (`after_partial_writes`) never applies to any rule in `pawn_interface.rs` or `pawn_interface/read_only.rs`.

### 5.2 Ordinary vs. read-only dispatch and residency boundaries (`NotPorted`)

- **Registration split.**
  - Register `Engine.Pawn`, `WillowGame.WillowAIPawn`, `WillowGame.WillowVehicle`, `WillowGame.WillowWeaponPawn`, and `Engine.ActorComponent` with both an ordinary rule (using the VM's ordinary plain-interface check and ordinary dispatch, preserving existing callers that do not run `read_only::prepare` before asking) and a paired read-only form (using the VM's read-only plain-interface check and read-only dispatch).
  - Register `Engine.Controller` (`Pawn`), `WillowGame.WillowMind` (`MyWillowPawn`), and `WillowGame.WillowPlayerController` (section 3.2) as read-only rules so both ordinary and read-only dispatch run the same strictly read-only implementation, matching `NATIVE_GEARBOXMIND_QUERYINTERFACE.md` section 5.
  - Under `ParityMode::Reference`, register none of these rules; `Reference` remains completely unchanged.
- **Repeat-guard parity.** On the read-only path, each rule (`ActorComponent`, `Controller`, `WillowPlayerController`, `Pawn`, `WillowAIPawn`, `WillowVehicle`, `WillowWeaponPawn`) pushes its own distinct `(rule_tag, receiver)` mark onto `InterfaceAsking.marks` so re-entrancy on the same receiver for any interface returns none immediately. Note that on `origin/main` the VM's ordinary dispatch guards `(object, interface)` pairs only; cross-interface re-entrancy parity on the ordinary path is shared automatically whenever execution enters one of the read-only-registered controller rules, while direct ordinary-path queries on pawns or components keep the VM's existing `(object, interface)` guard unless `ow-vm` later exposes object-only marks on the ordinary dispatch (out of scope for `ow-combat`).
- **Reclassifying residency refusals from `NotRead` to `NotPorted`.** Native `QueryInterface` operates strictly on in-memory objects and never triggers loads. In `ow-combat`, refusing an unloaded `DefStore` definition handle (in `pawn_interface::field`, `pawn_interface::component_answer`, `read_only::field`, and before delegating to any target object such as `Owner`, `PlayerMaster`, `MyVehicle`, `Controller`, or `Mesh` on the ordinary path so neither path silently loads an unloaded target) or refusing an undefined/unresolved interface class layout at read-only set-up (in `read_only::defined_interface` and `read_only::interface_name`) is a lazy-loading and read-only-dispatch port boundary, **not** an unread native rule. Reclassify those refusals in `pawn_interface.rs` and `read_only.rs` from `NotRead` to `NotPorted` (retaining `DISPATCH_RECORD` where `read_only.rs` already marks read-only-only refusals, and leaving `ow-vm`'s own `interface_read_only.rs` untouched as out of scope).
- **Updated `read_only::prepare` set-up lists.**
  - Add `Engine.ActorComponent`, `Engine.Vehicle`, `Engine.IBalancedActor`, `GearboxFramework.AIComponent`, `WillowGame.IWeatherBehavior`, `WillowGame.WillowPlayerController`, `WillowGame.WillowVehicle`, and `WillowGame.WillowWeaponPawn` to `SETUP_CLASSES` (while keeping `AI_INTERFACE`, `PLAYER_MASTER_INTERFACE`, `IRuleEngineOwner`, `CONTROLLER`, `GearboxMind`, and `WILLOW_MIND`).
  - Add `Owner`, `PlayerMaster`, `MyVehicle`, and `Driver` to `SETUP_FIELDS` (while keeping `Controller`, `Pawn`, `MyWillowPawn`, `MyWillowMind`, `DrivenVehicle`, `Mesh`, and `PlayerReplicationInfo`).

### 5.3 Complete accounting of retired and reclassified `NotRead` sites

- `crates/ow-combat/src/pawn_interface.rs` (8 of 8 `NotRead` sites closed):
  1. `open_answer` (`OPEN_ANSWERS` for `WillowPlayerController` / `IAIInterface`): **retired** (section 3.2).
  2. `willow_ai_pawn_answer` (`IPlayerMaster`): **retired** (section 4.1).
  3. `component_answer` (non-allowlisted `ActorComponent` subclass): **retired** (section 2).
  4. `vehicle_not_yet` (`WillowVehicle`): **retired** (section 4.2).
  5. `field` (unloaded pawn/vehicle handle): **reclassified to `NotPorted`** (section 5.2).
  6. `component_answer` (unloaded component handle): **reclassified to `NotPorted`** (section 5.2).
  7. `component_answer` (unloaded `Owner` handle): **reclassified to `NotPorted`** (section 5.2).
  8. `unowned` (unattached AI component with absent `Owner`): **reclassified to `NotPorted`** and extended to the `AIComponent` subtree (section 2.2).
- `crates/ow-combat/src/pawn_interface/read_only.rs` (8 of 8 `NotRead` sites closed):
  1. `controller_rule_with` (`ClassPolicy` unread native `interface_answer`): **retired** (section 3.1).
  2. `pawn_of` (`ClassPolicy` unread native `pawn_accessor`): **retired** (section 3.1).
  3. `willow_ai_pawn_read_only` (`IPlayerMaster`): **retired** (section 4.1).
  4. `open_read_only` / `player_controller_rule` (`WillowPlayerController` and `Engine.PlayerController`): **retired** (sections 3.1 and 3.2).
  5. `defined_interface` (reserved undefined interface class layout): **reclassified to `NotPorted`** (section 5.2).
  6. `defined_interface` (unresolved interface class id): **reclassified to `NotPorted`** (section 5.2).
  7. `interface_name` (unresolved interface class id): **reclassified to `NotPorted`** (section 5.2).
  8. `field` (unloaded object handle): **reclassified to `NotPorted`** (section 5.2).

## 6. Synthetic test plan for the implementer

All tests use synthetic classes and objects (no game data):

1. **`ActorComponent` full-subtree coverage (ordinary and read-only).**
   - A custom or third-party subclass of `Engine.ActorComponent` (such as a synthetic `PrimitiveComponent` or `StaticMeshComponent` descendant) inherits `ActorComponent`'s rule: answers itself when declaring the interface, delegates to `Owner` when not, returns none when `Owner` is absent, and returns none on a cross-interface re-entrant cycle through `Owner` on the read-only path.
   - A read-only chain from `Controller` through `Pawn` to `Mesh` (a component) succeeds instead of stopping with `NotPorted`.
   - `GearboxFramework.AIComponent`, `WillowGame.WillowAIComponent`, and a synthetic descendant (e.g. `WillowAIBlackboardComponent`) with absent `Owner` and `bAttached` false refuse with **`NotPorted`** (not `NotRead`); with `bAttached` true they return none; with undeclared or non-boolean `bAttached` they return a script error.
   - Missing or non-`Actor` `Owner` declaration on a subclass returns a script error.
2. **`Controller` subtree and `WillowPlayerController`.**
   - `Engine.PlayerController`, `Engine.DebugCameraController`, `GameFramework.GamePlayerController`, `GearboxFramework.GearboxPlayerController`, and script-only `Engine.Admin` all run `Controller`'s rule using `Pawn` (no `NotRead`).
   - `WillowPlayerController` (and a synthetic `WillowPendingLevelPlayerController`) asked for `IAIInterface` uses `Controller`'s rule with `MyWillowPawn` (checks own interfaces, then `MyWillowPawn`, then `PlayerReplicationInfo` only when `MyWillowPawn` was set and declined; does not fall back to `Controller.Pawn`).
   - `WillowPlayerController` asked for `WillowGame.IWeatherBehavior`:
     - when `Controller`'s rule answers (own interface, `MyWillowPawn`, or `PlayerReplicationInfo`), returns that answer without consulting `Controller.Pawn`;
     - when `Controller`'s rule declines and `Controller.Pawn` is absent, returns none;
     - when `Controller`'s rule declines and `Controller.Pawn` is a non-vehicle `Pawn` implementing `IWeatherBehavior`, returns `Controller.Pawn` (even when `MyWillowPawn` is absent or points elsewhere);
     - when `Controller`'s rule declines and `Controller.Pawn` is an `Engine.Vehicle` subclass whose `Driver` implements `IWeatherBehavior`, returns `Driver` (even if the vehicle itself implements `IWeatherBehavior`);
     - when `Controller`'s rule declines and `Controller.Pawn` is an `Engine.Vehicle` subclass with absent `Driver`, returns none;
     - cross-interface cycle (`Controller.Pawn` or `Vehicle.Driver` asks back to the same `WillowPlayerController`) hits `WillowPlayerController`'s repeat guard and returns none without infinite recursion.
   - Unloaded `Controller.Pawn` or `Driver` returns `NotPorted`; missing or mistyped `Pawn` or `Driver` returns a script error.
3. **`WillowAIPawn` (and `WillowAICranePawn`, `DeployableTurretActor`).**
   - Asked for `WillowGame.IPlayerMaster`: if `Pawn`'s rule answers, returns that without reading `PlayerMaster`; if `Pawn`'s rule declines and `PlayerMaster` is set, delegates to `PlayerMaster` and returns its answer (including none when `PlayerMaster` declines); if `PlayerMaster` is absent, returns none.
   - Asked for `IAIInterface` on a synthetic `WillowAIPawn` without `PlayerMaster` declared still succeeds via `Pawn`'s rule (lazy field read).
   - Missing or mistyped `PlayerMaster` when `IPlayerMaster` reaches step 3 returns a script error; unloaded `PlayerMaster` returns `NotPorted`.
   - Subclasses (`WillowAICranePawn`, `DeployableTurretActor`) inherit the same rule.
4. **`WillowVehicle` (and subclasses).**
   - Asked for `Engine.IAnimBehavior` with `Mesh` answering: returns `Mesh`'s answer ahead of `WillowVehicle`'s own class and `Controller`; when `Mesh` declines or is absent, falls through to `Pawn`'s rule (own class, then `Controller`, then `Mesh`).
   - Asked for `GearboxFramework.IAIInterface` when `Controller` has `bIsHumanPlayer` false: asks `Controller` ahead of `WillowVehicle`'s own class; if `Controller` declines, falls through to `Pawn`'s rule (so a `WillowVehicle` declaring `IAIInterface` itself can still answer).
   - Asked for `GearboxFramework.IAIInterface` when `Controller` has `bIsHumanPlayer` true (human-controlled vehicle): skips the shortcut and runs `Pawn`'s full rule (own class first, then `Controller`, then `Mesh`).
   - Asked for `GearboxFramework.IAIInterface` when `Controller` is absent and `DrivenVehicle.Controller` has `bIsHumanPlayer` false: safely falls through to `Pawn`'s rule (which asks `DrivenVehicle.Controller`).
   - Asked for any other interface: runs `Pawn`'s rule directly.
   - Missing or non-boolean `bIsHumanPlayer` on an effective controller during an `IAIInterface` query returns a script error; unloaded controller returns `NotPorted`.
5. **`WillowWeaponPawn`.**
   - Asked for `Engine.IBalancedActor` with `MyVehicle` set and answering: returns `MyVehicle`'s answer ahead of `WillowWeaponPawn`'s own class, `Controller`, and `Mesh`.
   - Asked for `Engine.IBalancedActor` with `MyVehicle` set and **declining**: returns **none** without falling through to `Pawn`'s rule (even if the weapon pawn itself or its `Controller` implements `IBalancedActor`).
   - Asked for `Engine.IBalancedActor` with `MyVehicle` absent: falls through to `Pawn`'s rule.
   - Asked for any other interface (e.g. `IAIInterface`): skips `MyVehicle` and runs `Pawn`'s rule.
   - Missing or mistyped `MyVehicle` on an `IBalancedActor` query returns a script error; unloaded `MyVehicle` returns `NotPorted`.
6. **Residency reclassifications and `ParityMode::Reference`.**
   - Unloaded receiver/field handles and undefined/unresolved interface layouts in `pawn_interface.rs` and `read_only.rs` return `NotPorted` (zero `NotRead` remains in either module).
   - Under `ParityMode::Reference`, `pawn_interface::register` registers no rules and leaves `Reference` behavior unchanged.

## 7. Live `bl-sdk` confirmation checks (not yet run)

Every rule in sections 2 through 4 is **UNVERIFIED in the running game**. A dedicated maintainer-approved `bl-sdk` session can confirm them directly on live actors without modifying saves:

1. **Component inheritance (`ActorComponent`).** On a live `WillowAIPawn` or `WillowPlayerPawn` in Sanctuary, call `QueryInterface` for `IAIInterface` on a `CylinderComponent`, `StaticMeshComponent`, or `AkComponent` owned by the pawn and confirm it delegates to `Owner` identically to `SkeletalMeshComponent`.
2. **`WillowPlayerController` (`IAIInterface` and `IWeatherBehavior`).** On the live `WillowPlayerController` on foot and while driving a Runner (`WillowVehicle_WheeledVehicle`), call `QueryInterface` for `IAIInterface` and `WillowGame.IWeatherBehavior`, verifying that on foot `IWeatherBehavior` resolves through `Controller.Pawn` when `Controller`'s rule declines, and inside a vehicle resolves through `Vehicle.Driver`.
3. **`WillowAIPawn` (`IPlayerMaster`).** Spawn or inspect a player-mastered AI pawn (such as a turret or pet with `PlayerMaster` set to the `WillowPlayerController`), call `QueryInterface(WillowGame.IPlayerMaster)` on the pawn, and confirm it returns the `WillowPlayerController`.
4. **`WillowVehicle` (`IAnimBehavior` and `IAIInterface`).** On both a human-driven and an AI-driven `WillowVehicle`, call `QueryInterface` for `Engine.IAnimBehavior` and `GearboxFramework.IAIInterface`, verifying `Mesh` precedence for `IAnimBehavior` and `Controller` precedence only when `bIsHumanPlayer` is false, with `Pawn`'s rule fallback otherwise.
5. **`WillowWeaponPawn` (`IBalancedActor`).** While seated in a vehicle turret (`WillowWeaponPawn`), call `QueryInterface(Engine.IBalancedActor)` and confirm it delegates to `MyVehicle` (and returns none if `MyVehicle` is queried for an interface it declines, without falling back to the turret's `Controller`).
