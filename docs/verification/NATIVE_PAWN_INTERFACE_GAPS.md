# `pawn_interface` and `pawn_interface::read_only` remaining `QueryInterface` gaps (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-PAWN-INTERFACE-GAPS`, decision `2026-12-05-57`. The native rules were read from the game executable with Ghidra (`tools/ghidra/run.ps1 -ReadOnly`, under the machine lock) alongside a whole-executable class-hierarchy census across all nine cooked script packages, and property names and cooked interface class paths were verified against the installed packages (`ow-package` and `tools/ghidra/class_layout.py`). Everything here is written in our own words as behavioral contracts: no decompiler output, pseudo-code, addresses, offsets, bit positions, vtable indices, or listing structure is reproduced here, and all raw outputs remain under ignored `local/analysis/`. **Every behavioral rule below is UNVERIFIED in the running game** until confirmed by the live `bl-sdk` session in section 7.

**Clean room.** The lane that wrote this note implements none of it. A fresh implementer codes the rules in `crates/ow-combat/src/pawn_interface.rs` and `crates/ow-combat/src/pawn_interface/read_only.rs` from this note alone (together with the already-documented base rules in [NATIVE_PAWN_AI_INTERFACE.md](NATIVE_PAWN_AI_INTERFACE.md) section 2 and [NATIVE_GEARBOXMIND_QUERYINTERFACE.md](NATIVE_GEARBOXMIND_QUERYINTERFACE.md) section 2).

**What this note covers.** All 16 listed `NotRead` stops across `crates/ow-combat/src/pawn_interface.rs` (8 sites) and `crates/ow-combat/src/pawn_interface/read_only.rs` (8 sites) on `origin/main` (`36afe7232`), plus the previously missing read-only form for `ActorComponent` and one previously undiscovered native `Pawn` override (`WillowGame.WillowWeaponPawn`). This branch is docs-only: runtime `NotRead` refusals remain on `main` until an implementer PR lands. Once implemented, zero `NotRead` stops remain in either file; the only remaining `NotYet` refusals are typed `NotPorted` port-architecture guards (unattached AI components while map-placed component attachment is unported, and unloaded definition handles or unresolved interface layouts under load-free dispatch).

## Summary

| Area / class subtree | Behavioral rule (own words) | What it retires in `ow-combat` | Confidence | Status |
|---|---|---|---|---|
| `Engine.ActorComponent` subtree (all 160 classes: 156 native, 4 script-only) | Single shared rule across every subclass: per-component repeat guard, then plain `Object` answer, then `Owner` delegation when `Owner` is set, else none; never inspects `bAttached` | Retires the 4-class `COMPONENT_RULE_CLASSES` allowlist and its `NotRead` refusal; adds a read-only form for `ActorComponent`; reclassifies the Hub's unattached-AI-component guard from `NotRead` to `NotPorted` across the `AIComponent` subtree | high | UNVERIFIED |
| `Engine.Controller` subtree (all 12 classes: 10 native, 2 script-only) | Nine native classes plus script-only `Engine.Admin` share `Controller`'s rule; only `WillowPlayerController` (and script-only `WillowPendingLevelPlayerController`) adds an override. Pawn accessor reads `MyWillowPawn` on `WillowMind` and `WillowPlayerController` (and descendants), and `Pawn` on the other 8 native classes (and descendants) | Retires `Engine.PlayerController`'s `NotRead` rule, `OPEN_ANSWERS`, and `ClassPolicy` (`READ_INTERFACE_ANSWER`, `READ_PAWN_ACCESSOR`, `first_unread_native`) | high | UNVERIFIED |
| `WillowGame.WillowPlayerController` (and `WillowPendingLevelPlayerController`) | Per-controller repeat guard, then `Controller`'s rule (using `MyWillowPawn`); only when that declines and the asked interface is exact `WillowGame.IWeatherBehavior` and `Controller.Pawn` is set, delegates to `Controller.Pawn` directly when it is not an `Engine.Vehicle`, or to `Vehicle.Driver` when `Controller.Pawn` is an `Engine.Vehicle` and has a `Driver` (else none) | Retires `WillowPlayerController`'s `IAIInterface` `NotRead` (`OPEN_ANSWERS`) and covers `IWeatherBehavior` completely | high | UNVERIFIED |
| `WillowGame.WillowAIPawn` (and `WillowAICranePawn`, `DeployableTurretActor`) | Per-pawn repeat guard, then `Pawn`'s rule; only when that declines and the asked interface is exact `WillowGame.IPlayerMaster` and `PlayerMaster` is set, delegates to `PlayerMaster` | Retires `WillowAIPawn`'s `IPlayerMaster` `NotRead` in both ordinary and read-only forms | high | UNVERIFIED |
| `WillowGame.WillowVehicle` (and all 5 subclasses) | Per-vehicle repeat guard; for leaf name `IAnimBehavior` tries `Mesh` first (falling through to `Pawn`'s rule if `Mesh` is absent or declines); else for leaf name `IAIInterface` when `IsAIControlled` is true and `Controller` is set tries `Controller` first (falling through if it declines); then runs `Pawn`'s rule | Retires `WillowVehicle`'s `NotRead` in both ordinary and read-only forms (and corrects the old comment claiming human-controlled vehicles skip `Pawn`'s rule) | high | UNVERIFIED |
| `WillowGame.WillowWeaponPawn` | Per-weapon-pawn repeat guard; when the asked interface is exact `Engine.IBalancedActor` and `MyVehicle` is set, delegates directly to `MyVehicle` and returns its answer (none included, no fallback to `Pawn`'s rule); otherwise runs `Pawn`'s rule | Closes a previously undiscovered native override that was silently inheriting `Pawn`'s rule | high | UNVERIFIED |
| Lazy-load / set-up residency guards (`pawn_interface.rs` and `read_only.rs`) | Native `QueryInterface` operates strictly on in-memory resident objects and triggers zero writes, loads, or random draws | Reclassifies unloaded definition-handle and undefined/unresolved interface-layout refusals in `ow-combat` from `NotRead` to `NotPorted` | high | UNVERIFIED |

## 1. Whole-executable and cooked-package census

Every class descending from `Engine.ActorComponent`, `Engine.Controller`, and `Engine.Pawn` across the nine installed cooked script packages (`Core`, `Engine`, `GameFramework`, `IpDrv`, `OnlineSubsystemSteamworks`, `AkAudio`, `GearboxFramework`, `WinDrv`, `WillowGame`) was enumerated and its native `QueryInterface` behavior checked against the game executable (193 classes total, 100 percent resolved):

- **`Engine.ActorComponent` subtree (160 classes: 156 native, 4 script-only).** All 156 native classes share the single `ActorComponent` implementation. The 4 script-only subclasses (`WillowGame.DebugArrowComponent`, `WillowGame.NxFootForceFieldComponent`, `WillowGame.RotationArrowComponent`, `WillowGame.WillowAIEncounterComponent`) inherit the same native implementation without overriding it. Zero subclasses of `ActorComponent` override `QueryInterface` anywhere in the executable.
- **`Engine.Controller` subtree (12 classes: 10 native, 2 script-only).**
  - `Controller`'s `QueryInterface` implementation is shared by 9 native classes (`Engine.Controller`, `Engine.AIController`, `Engine.PlayerController`, `Engine.DebugCameraController`, `GameFramework.GamePlayerController`, `GearboxFramework.GearboxAIController`, `GearboxFramework.GearboxMind`, `GearboxFramework.GearboxPlayerController`, `WillowGame.WillowMind`) and inherited by script-only `Engine.Admin`.
  - `WillowPlayerController`'s `QueryInterface` implementation is used by native `WillowGame.WillowPlayerController` and inherited by script-only `WillowGame.WillowPendingLevelPlayerController`.
  - The controller's pawn accessor ("its pawn") across all 10 native classes has exactly two implementations: `WillowGame.WillowMind` and `WillowGame.WillowPlayerController` (plus script-only `WillowPendingLevelPlayerController`) read `MyWillowPawn`, while the other 8 native classes (plus script-only `Engine.Admin`) read `Pawn`.
- **`Engine.Pawn` subtree (21 classes: 20 native, 1 script-only).**
  - `Pawn`'s `QueryInterface` implementation is shared by 11 native classes: `Engine.Pawn`, `Engine.MatineePawn`, `Engine.Scout`, `Engine.Vehicle`, `Engine.SVehicle`, `GameFramework.GamePawn`, `GearboxFramework.GearboxPawn`, `WillowGame.WillowPawn`, `WillowGame.WillowPlayerPawn`, `WillowGame.WillowScout`, and `WillowGame.WillowVehicleBase`.
  - `WillowAIPawn`'s `QueryInterface` implementation is shared by 3 native classes: `WillowGame.WillowAIPawn`, `WillowGame.WillowAICranePawn`, and `WillowGame.DeployableTurretActor`.
  - `WillowVehicle`'s `QueryInterface` implementation is shared by 5 native classes (`WillowGame.WillowVehicle`, `WillowGame.WillowVehicle_ChopperVehicle`, `WillowGame.WillowVehicle_FlyingVehicle`, `WillowGame.WillowVehicle_Tank`, `WillowGame.WillowVehicle_WheeledVehicle`) and inherited by script-only `WillowGame.WillowVehicle_Turret`.
  - `WillowWeaponPawn`'s `QueryInterface` implementation is used by 1 native class: `WillowGame.WillowWeaponPawn` (which extends `WillowGame.WillowVehicleBase`).
- **Cooked interface class paths.** All eight interfaces referenced across these rules were verified in the cooked packages: `Engine.IAnimBehavior`, `Engine.IBalancedActor`, `Engine.ISoundBehavior`, `Engine.IWorldBody`, `GearboxFramework.IAIInterface`, `GearboxFramework.IFlagProvider`, `WillowGame.IPlayerMaster`, and `WillowGame.IWeatherBehavior`.

## 2. `Engine.ActorComponent` subtree (all 160 classes, UNVERIFIED)

### 2.1 Behavioral contract

Every `Engine.ActorComponent` and every subclass obeys one contract when asked for an interface class `I`:

- **Inputs:** receiver component (`Owner` object reference to `Engine.Actor` or subclass), requested interface class `I`, and active re-entrancy guard set.
- **Observable results:**
  - **Re-entrancy guard:** if the component is already answering a `QueryInterface` call through `ActorComponent`'s rule higher on the current call chain, returns `None` immediately (regardless of which interface each call requested).
  - **Own plain answer:** if the component's own class chain declares `I`, returns the component itself (without consulting `Owner`).
  - **Owner delegation:** if the component's own class chain declines `I`, delegates `QueryInterface(I)` to `Owner` when `Owner` is non-null (returning `Owner`'s answer verbatim, `None` included), or returns `None` when `Owner` is absent.
- **Side effects and observable ordering constraints:**
  - Strictly read-only (zero heap writes, zero package loads, zero random draws); the per-component guard mark is always cleared on return or error.
  - Native `ActorComponent.QueryInterface` never reads `bAttached`.

### 2.2 Off registration, read-only form, and the unattached AI component guard

- **Single registration on `Engine.ActorComponent`.** Register the rule once on `Engine.ActorComponent` with both an ordinary form and a read-only form (`component_read_only`), retiring the 4-class `COMPONENT_RULE_CLASSES` exact-class allowlist and its `NotRead` refusal. Adding the read-only form also closes the existing `NotPorted` gap whenever a read-only chain from `Controller` through `Pawn` to `Mesh` reaches a component.
- **`Owner` schema validation.** Preserve the existing strict validation: `Owner` must be declared on the receiver's class as an object reference targeting `Engine.Actor` or a subclass; an undeclared or mistyped `Owner` is a script error, never treated as absent. Validate `Owner` against the receiver's actual class rather than a fixed four-class table (checking `Engine.Actor` ancestry purely from the already-loaded class table on the read-only path, with zero loads).
- **Unattached AI component guard (`NotPorted`, not `NotRead`).** As recorded in [NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md](NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md) section 4, `Owner` being absent on a map-placed AI component while `bAttached` is false reflects an unported engine step (component attachment) rather than an unread native rule. Keep that Hub guard in Off, extend it from the old two-class exact list to any receiver whose class derives from `GearboxFramework.AIComponent` (covering `AIComponent`, `WillowAIComponent`, `WillowAIBlackboardComponent`, `WillowAIDenComponent`, and `WillowAIEncounterComponent`), and reclassify the refusal from `NotRead` to **`NotPorted`**. When `Owner` is absent on an AI component whose `bAttached` is true, return none as before; when `bAttached` is undeclared or not a boolean on an AI component reaching that check, return a script error. For non-`AIComponent` subclasses of `Engine.ActorComponent`, `bAttached` is never read and absent `Owner` returns none directly.

## 3. `Engine.Controller` subtree and `WillowPlayerController` (all 12 classes, UNVERIFIED)

### 3.1 Complete `Controller` coverage and pawn accessors

Because all 10 native `Controller` classes and both script-only subclasses have been read:

- `Controller`'s rule ([NATIVE_GEARBOXMIND_QUERYINTERFACE.md](NATIVE_GEARBOXMIND_QUERYINTERFACE.md) section 2) applies to `Engine.Controller`, `Engine.AIController`, `Engine.PlayerController`, `Engine.DebugCameraController`, `Engine.Admin`, `GameFramework.GamePlayerController`, `GearboxFramework.GearboxAIController`, `GearboxFramework.GearboxMind`, `GearboxFramework.GearboxPlayerController`, and `WillowGame.WillowMind`.
- The pawn accessor ("its pawn") reads `MyWillowPawn` on `WillowGame.WillowMind` and `WillowGame.WillowPlayerController` (and their subclasses, including `WillowGame.WillowPendingLevelPlayerController`), and reads `Pawn` on `Engine.Controller` and all other `Controller` subclasses. Structural layout verification of `WillowPlayerController` (including its map property) places `MyWillowPawn` cleanly and matches the class's native registered size to the byte.
- **Retired refusals.** Retire the `Engine.PlayerController` `NotRead` rule, retire `OPEN_ANSWERS`, and retire `ClassPolicy` (`READ_INTERFACE_ANSWER`, `READ_PAWN_ACCESSOR`, `first_unread_native`). Register `Controller`'s rule with `Pawn` on `Engine.Controller`, `Controller`'s rule with `MyWillowPawn` on `WillowGame.WillowMind`, and `WillowPlayerController`'s rule (section 3.2) on `WillowGame.WillowPlayerController`.

### 3.2 `WillowGame.WillowPlayerController` behavioral contract

Inherited by `WillowGame.WillowPendingLevelPlayerController` and any other subclass:

- **Inputs:** receiver `WillowPlayerController` `C` (`MyWillowPawn`, `PlayerReplicationInfo`, base `Controller.Pawn`, and when `Controller.Pawn` derives from `Engine.Vehicle`, `Vehicle.Driver`), requested interface class `I`, and active re-entrancy guard set.
- **Observable results:**
  - **Re-entrancy guard:** if `C` is already answering through `WillowPlayerController`'s rule higher on the current call chain (for any interface), returns `None` immediately.
  - **Superclass (`Controller`) contract:** runs `Controller`'s rule on `C` using `MyWillowPawn` as "its pawn" (own declared interfaces -> `MyWillowPawn` -> `PlayerReplicationInfo` only when `MyWillowPawn` was set and declined). If that produces an object, returns it immediately without inspecting `Controller.Pawn`.
  - **`WillowGame.IWeatherBehavior` fallback:** only when `Controller`'s rule returns `None` AND `I` is the **exact** class `WillowGame.IWeatherBehavior`:
    - Reads base `Controller.Pawn` (specifically `Pawn`, **not** `MyWillowPawn`). If absent, returns `None`.
    - When `Controller.Pawn` does **not** derive from `Engine.Vehicle` (treating an absent `Engine.Vehicle` class in minimal synthetic worlds as non-vehicle): delegates `QueryInterface(I)` to `Controller.Pawn` and returns its answer (`None` included).
    - When `Controller.Pawn` derives from `Engine.Vehicle` (including `SVehicle`, `WillowVehicleBase`, `WillowVehicle`, `WillowWeaponPawn`): reads `Vehicle.Driver`, returning `None` if absent or delegating `QueryInterface(I)` to `Driver` if set.
  - **Every other interface (including `GearboxFramework.IAIInterface`):** adds no step beyond `Controller`'s rule with `MyWillowPawn`.
- **Side effects and observable ordering constraints:**
  - Read-only; `WillowPlayerController`'s guard tag is distinct from `Controller`'s guard tag so the superclass step executes normally while any re-entrant callback back to `C` for any interface is stopped immediately.
  - Unloaded `Controller.Pawn` or `Driver` refuses with `NotPorted`; undeclared or non-object `Pawn` or `Driver` fails with `VmError::Script`.

## 4. `Engine.Pawn` subtree overrides (all 21 classes, UNVERIFIED)

All four `Pawn`-subtree implementations (`Pawn`, `WillowAIPawn`, `WillowVehicle`, `WillowWeaponPawn`) share the same invariants: each has its own per-object repeat guard keyed by the receiver alone (independent of interface, distinct from `Pawn`'s guard tag so subclass fallbacks into `Pawn`'s rule run normally while re-entrant callbacks back to the subclass are stopped), and each performs zero heap writes, zero package loads, and zero random draws.

### 4.1 `WillowGame.WillowAIPawn` (and `WillowAICranePawn`, `DeployableTurretActor`)

- **Inputs:** receiver pawn (`PlayerMaster`, plus `Pawn`'s fields), requested interface class `I`, and active re-entrancy guard set.
- **Observable results:**
  - **Re-entrancy guard:** returns `None` if already answering through `WillowAIPawn`'s rule higher on the call chain.
  - **Superclass (`Pawn`) contract first:** runs `Pawn`'s rule; if it returns an object, returns that object without reading `PlayerMaster`.
  - **`WillowGame.IPlayerMaster` fallback:** only when `Pawn`'s rule returns `None` AND `I` is exact class `WillowGame.IPlayerMaster`, reads `PlayerMaster` and delegates `QueryInterface(I)` to `PlayerMaster` when non-null (returning `None` if absent or declining).
- **Side effects and observable ordering constraints:**
  - Read-only; checking exact `WillowGame.IPlayerMaster` before reading `PlayerMaster` keeps unrelated interface queries (such as `IAIInterface`) from requiring `PlayerMaster` on minimal synthetic classes. Undeclared or non-object `PlayerMaster` when reached is a script error; unloaded pawn or `PlayerMaster` is `NotPorted`.

### 4.2 `WillowGame.WillowVehicle` (and all 5 subclasses)

Shared by `WillowGame.WillowVehicle`, `WillowGame.WillowVehicle_ChopperVehicle`, `WillowGame.WillowVehicle_FlyingVehicle`, `WillowGame.WillowVehicle_Tank`, `WillowGame.WillowVehicle_WheeledVehicle`, and script-only `WillowGame.WillowVehicle_Turret`:

- **Inputs:** receiver vehicle (`Mesh`, `Controller`, `DrivenVehicle`, effective controller's `bIsHumanPlayer`), requested interface class `I`, and active re-entrancy guard set.
- **Observable results:**
  - **Re-entrancy guard:** returns `None` if already answering through `WillowVehicle`'s rule higher on the call chain.
  - **`IAnimBehavior` shortcut:** when `I`'s leaf name matches `IAnimBehavior` case-insensitively (cooked `Engine.IAnimBehavior`), tries `Mesh.QueryInterface(I)` first (when `Mesh` is set); if `Mesh` returns an object, returns it immediately ahead of `WillowVehicle`'s own class and `Controller`. If `Mesh` is absent or declines, falls through to `Pawn`'s rule.
  - **AI-controlled `IAIInterface` shortcut:** when `I`'s leaf name matches `IAIInterface` case-insensitively (cooked `GearboxFramework.IAIInterface`), evaluates `Pawn.IsAIControlled`:
    - Effective controller is `Controller` if set, else `DrivenVehicle.Controller` if `DrivenVehicle` is set, else absent.
    - `IsAIControlled` is `true` iff the effective controller is present and its `Engine.Controller.bIsHumanPlayer` boolean is `false`.
    - When `IsAIControlled` is `true` AND the vehicle's own `Controller` is set, tries `Controller.QueryInterface(I)` ahead of `WillowVehicle`'s own class; if `Controller` declines, falls through to `Pawn`'s rule. (When `Controller` is absent while `DrivenVehicle.Controller` is non-human, falling through directly to `Pawn`'s rule asks `DrivenVehicle.Controller` safely without a null dereference.)
  - **Superclass (`Pawn`) fallback:** for all other cases — including human-controlled (`bIsHumanPlayer == true`) or unpossessed vehicles asked for `IAIInterface` (correcting the earlier comment in `pawn_interface.rs`) — runs `Pawn`'s full rule (own class -> `Controller` or `DrivenVehicle.Controller` -> `Mesh` -> `None`).
- **Side effects and observable ordering constraints:**
  - Read-only; unloaded receiver, `DrivenVehicle`, or effective controller refuses with `NotPorted`; undeclared or mistyped `Mesh`, `Controller`, `DrivenVehicle`, or `bIsHumanPlayer` fails with `VmError::Script`.

### 4.3 `WillowGame.WillowWeaponPawn`

`WillowGame.WillowWeaponPawn` extends `WillowGame.WillowVehicleBase` (which uses `Pawn`'s rule) and is the sole class using this override:

- **Inputs:** receiver weapon pawn (`MyVehicle`, plus `Pawn`'s fields), requested interface class `I`, and active re-entrancy guard set.
- **Observable results:**
  - **Re-entrancy guard:** returns `None` if already answering through `WillowWeaponPawn`'s rule higher on the call chain.
  - **`Engine.IBalancedActor` direct delegation:** when `I` is exact class `Engine.IBalancedActor` AND `MyVehicle` is non-null, delegates `QueryInterface(I)` to `MyVehicle` and returns `MyVehicle`'s answer **verbatim (`None` included, with NO fallback to `Pawn`'s rule)**.
  - **Superclass (`Pawn`) fallback:** for any interface other than exact `Engine.IBalancedActor`, or for `Engine.IBalancedActor` when `MyVehicle` is absent, runs `Pawn`'s rule.
- **Side effects and observable ordering constraints:**
  - Read-only; unloaded weapon pawn or `MyVehicle` refuses with `NotPorted`; undeclared or non-object `MyVehicle` when reached fails with `VmError::Script`.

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

### 5.3 Complete accounting of all 16 listed `NotRead` sites

- `crates/ow-combat/src/pawn_interface.rs` (8 of 8):
  1. `open_answer` (`OPEN_ANSWERS` for `WillowPlayerController` / `IAIInterface`): **retired** (section 3.2).
  2. `willow_ai_pawn_answer` (`IPlayerMaster`): **retired** (section 4.1).
  3. `component_answer` (non-allowlisted `ActorComponent` subclass): **retired** (section 2).
  4. `vehicle_not_yet` (`WillowVehicle`): **retired** (section 4.2).
  5. `field` (unloaded pawn/vehicle handle): **reclassified to `NotPorted`** (section 5.2).
  6. `component_answer` (unloaded component handle): **reclassified to `NotPorted`** (section 5.2).
  7. `component_answer` (unloaded `Owner` handle): **reclassified to `NotPorted`** (section 5.2).
  8. `unowned` (unattached AI component with absent `Owner`): **reclassified to `NotPorted`** and extended to the `AIComponent` subtree (section 2.2).
- `crates/ow-combat/src/pawn_interface/read_only.rs` (8 of 8):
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
   - Missing or mistyped `PlayerMaster` when `IPlayerMaster` reaches `PlayerMaster` delegation returns a script error; unloaded `PlayerMaster` returns `NotPorted`.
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
   - Unloaded receiver/field handles and undefined/unresolved interface layouts in `pawn_interface.rs` and `read_only.rs` return `NotPorted`.
   - Under `ParityMode::Reference`, `pawn_interface::register` registers no rules and leaves `Reference` behavior unchanged.

## 7. Live `bl-sdk` confirmation checks (not yet run)

Every rule in sections 2 through 4 is **UNVERIFIED in the running game**. A dedicated maintainer-approved `bl-sdk` session can confirm them directly on live actors without modifying saves:

1. **Component inheritance (`ActorComponent`).** On a live `WillowAIPawn` or `WillowPlayerPawn` in Sanctuary, call `QueryInterface` for `IAIInterface` on a `CylinderComponent`, `StaticMeshComponent`, or `AkComponent` owned by the pawn and confirm it delegates to `Owner` identically to `SkeletalMeshComponent`.
2. **`WillowPlayerController` (`IAIInterface` and `IWeatherBehavior`).** On the live `WillowPlayerController` on foot and while driving a Runner (`WillowVehicle_WheeledVehicle`), call `QueryInterface` for `IAIInterface` and `WillowGame.IWeatherBehavior`, verifying that on foot `IWeatherBehavior` resolves through `Controller.Pawn` when `Controller`'s rule declines, and inside a vehicle resolves through `Vehicle.Driver`.
3. **`WillowAIPawn` (`IPlayerMaster`).** Spawn or inspect a player-mastered AI pawn (such as a turret or pet with `PlayerMaster` set to the `WillowPlayerController`), call `QueryInterface(WillowGame.IPlayerMaster)` on the pawn, and confirm it returns the `WillowPlayerController`.
4. **`WillowVehicle` (`IAnimBehavior` and `IAIInterface`).** On both a human-driven and an AI-driven `WillowVehicle`, call `QueryInterface` for `Engine.IAnimBehavior` and `GearboxFramework.IAIInterface`, verifying `Mesh` precedence for `IAnimBehavior` and `Controller` precedence only when `bIsHumanPlayer` is false, with `Pawn`'s rule fallback otherwise.
5. **`WillowWeaponPawn` (`IBalancedActor`).** While seated in a vehicle turret (`WillowWeaponPawn`), call `QueryInterface(Engine.IBalancedActor)` and confirm it delegates to `MyVehicle` (and returns none if `MyVehicle` is queried for an interface it declines, without falling back to the turret's `Controller`).
