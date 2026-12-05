# Stance and death loot-toss remaining `NotRead` stops (2026-12-05)

AI-assisted (Antigravity). Lane `ANALYST-STANCE-AND-DEATH-TOSS-GAPS` (decision
`docs/decisions/2026-12/2026-12-05-90-stance-and-death-toss-gaps-analysis.md`). Clean-room analyst note (docs only,
zero production code edits): **a separate implementer lane codes from this note alone.**

**Sources:**
- **bl-sdk live reads:** none (no live session was granted).
- **The port** on `origin/main` (`221bff25f`): `crates/ow-combat/src/stance.rs` (and `crates/ow-combat/src/stance_tests.rs`)
  and `crates/ow-combat/src/death/toss.rs`, together with prior verification notes
  [NATIVE_MAYA9_AND_AFTER.md](NATIVE_MAYA9_AND_AFTER.md) (section 3.1),
  [NATIVE_STAGE15_ARM_AND_TECH_DEATH.md](NATIVE_STAGE15_ARM_AND_TECH_DEATH.md) (section 5), and
  [NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md](NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md) (section 2).
- **Cooked package layouts:** `tools/ghidra/class_layout.py` on `WillowGame.upk`, `GearboxFramework.upk`, and `Engine.upk`
  for `StanceTypeDefinition`, `BodyClassDefinition`, `WillowPawn`, `WillowAIPawn`, `WillowAICranePawn`,
  `DeployableTurretActor`, `GearboxPawn`, `SpecialMoveComponent`, `GearboxMind`, `WillowMind`,
  `WillowNavigationHandle`, and `WillowClientNavigationHandle`.
- **Native executable:** Ghidra 12.1.4 headless, read-only, under `tools/ue_lock.ps1`. Raw analysis outputs stay under
  ignored `local/analysis/`.

This note is written in our own words: no decompiler output, pseudo-code, addresses, byte offsets, storage widths,
vtable indices, or listing structure are reproduced here. **Every binary-derived rule below is UNVERIFIED in the
running game.** Section 5 gives the bl-sdk live confirmation checks.

---

## 1. Inventory of the 12 listed `NotRead` paths

This docs-only record analyzes the 12 listed `NotRead` stops in `crates/ow-combat/src/stance.rs` and
`crates/ow-combat/src/death/toss.rs` (runtime `NotRead` refusals remain present on `main` until an implementer lane
lands):

| ID | File & lines | Existing stop | Finding (UNVERIFIED in game) | Implementer action |
|---|---|---|---|---|
| ST1a | `crates/ow-combat/src/stance.rs:102` (via `resident` at `L177`: player & AI handle residency across `L214`, `L269`, `L289`, `L303`, `L351`, `L353`, `L396`, `L411`, `L417`, `L430`, `L567`, `L624`, `L625`, `L627`) | `NOT_LOADED` (`NotRead`) | Real game never lazily loads objects during stance reads; every non-null handle is already resident in memory | Reclassify from `NotRead` to `NotPorted` (host residency boundary) |
| ST1b | `crates/ow-combat/src/stance.rs:393` (calls `not_loaded` at `L102` when pawn archetype is absent and class default object is missing from heap) | `NOT_LOADED` (`NotRead`) | Real game reads `bCanCrouch` directly from the pawn's archetype or class default object, both resident | Reclassify from `NotRead` to `NotPorted` (host CDO/residency boundary) |
| ST2 | `crates/ow-combat/src/stance.rs:402` | `ROTATION` (`NotRead`) | **Decoded:** sets `Pawn.DesiredRotation = Pawn.Rotation` (all three components) and calls `Controller.SetRotation(Pawn.Rotation)` (`Actor.SetRotation` / `MoveActor` path) | Implement directly for non-colliding unattached controllers; reclassify colliding or attached controller sweep to `NotPorted` |
| ST3 | `crates/ow-combat/src/stance.rs:462` | `CRATE_OWNED` (`NotRead`) | Real game has a single `BehaviorKernel`; crate ownership is purely a host cross-crate boundary | Reclassify from `NotRead` to `NotPorted` |
| ST4a | `crates/ow-combat/src/stance.rs:629` (AI Hook 1 & Hook 2 inside `WillowAIPawn.SetStance` post-base) | `AI_STANCE_POST_BASE_HOOKS` (`NotRead`) | **Decoded (Hooks 1–2):** (1) movement-dodge timer `"DoMovementDodge"` from `CurrentStance.bAllowMovementDodges` + parent-walked `BodyClass.MovementDodgeTime` (exact no-op when disabled or invalid range; timer scheduling `NotPorted` only when armed); (2) when `MyWillowMind` is non-None, sets `MyWillowMind.FacingPolicy = 1` (`SetFacingPolicy(1, None, (0,0,0))`, exact no-op when `MyWillowMind` is None) | Implement full base `WillowPawn.SetStance` plus Hooks 1–2 no-op and `FacingPolicy` write; `NotPorted` only when Hook 1 actually arms `"DoMovementDodge"` |
| ST4b | `crates/ow-combat/src/stance.rs:629` (AI Hook 3 & Hook 4 inside `WillowAIPawn.SetStance` post-base) | `AI_STANCE_POST_BASE_HOOKS` (`NotRead`) | **Decoded (Hooks 3–4):** (3) when `SMComponent` is non-None and its active special move definition `IsA(SpecialMove_Turn)`, calls `SMComponent.StopAny()` (exact no-op when `SMComponent` is None or no `SpecialMove_Turn` is active); (4) resolves `GetNavigationHandle()` (`ClientNavigationHandle` on client, `Controller`'s navigation handle otherwise) and refreshes cached navmesh anchor/obstacle state (exact no-op when handle is None) | Implement exact no-op paths for Hooks 3–4; `NotPorted` only when an active `SpecialMove_Turn` needs `StopAny()` or a non-None navigation handle needs navmesh refresh |
| DT1 | `crates/ow-combat/src/death/toss.rs:415` (via `resident` at `L106`) | unloaded `WillowPlayerPawn.Controller` (`NotRead`) | `WillowPlayerPawn` `GetWorldBodyRotation` performs zero lazy object loads | Reclassify `resident` at `L106` from `NotRead` to `NotPorted` |
| DT2 | `crates/ow-combat/src/death/toss.rs:432` (via `resident` at `L106`) | unloaded `WillowAIPawn` receiver in `GetClosestTossTarget` (`NotRead`) | `WillowAIPawn.GetClosestTossTarget` performs zero lazy object loads | Reclassify from `NotRead` to `NotPorted` |
| DT3 | `crates/ow-combat/src/death/toss.rs:466` (via `resident` at `L106`) | unloaded non-None entry in `ItemTossTargetActors` (`NotRead`) | `WillowAIPawn.GetClosestTossTarget` reads resident actor locations directly with zero lazy loads | Reclassify from `NotRead` to `NotPorted` |
| DT4 | `crates/ow-combat/src/death/toss.rs:557` (via `resident` at `L106`) | unloaded `WorldInfo` (`NotRead`) | `WillowAIPawn.GetItemTossVelocity` reads `WorldInfo.WorldGravityZ` directly with zero lazy loads | Reclassify from `NotRead` to `NotPorted` |
| DT5 | `crates/ow-combat/src/death/toss.rs:568` (via `resident` at `L106`) | unloaded `WillowPawn` receiver (`NotRead`) | `WillowPawn.GetItemTossVelocity` performs zero lazy object loads | Reclassify from `NotRead` to `NotPorted` |
| DT6 | `crates/ow-combat/src/death/toss.rs:597` (via `resident` at `L106`) | unloaded `WillowAIPawn` receiver (`NotRead`) | `WillowAIPawn.GetItemTossVelocity` performs zero lazy object loads | Reclassify from `NotRead` to `NotPorted` |

---

## 2. `crates/ow-combat/src/stance.rs` (ST1a–ST4b)

### 2.1 Residency and cross-crate boundaries (ST1a, ST1b, ST3)

All rules in this subsection are **UNVERIFIED in the running game.**

1. **ST1a (`NOT_LOADED` via `resident` at `stance.rs:102`, `L177`) and ST1b (missing class default object at `stance.rs:393`):**
   - Neither `WillowPawn.SetStance`, `WillowPlayerPawn.SetDefaultStance`, `WillowAIPawn.SetDefaultStance`, nor
     `WillowAIPawn.SetStance` performs any lazy object load or package lookup. In the running game, the receiver pawn,
     its `BodyClass` parent chain, stance definitions, archetype / class default object, `Controller`, `Mesh`,
     `AimOffset`, `LeftHandIK` control chain, `MyWillowMind`, and `SMComponent` are ordinary live object pointers in
     memory.
   - Refusing an unloaded, failed, or short-slot handle—or a missing class default object when the pawn has no
     archetype—is strictly a host residency boundary, not unread native logic. Reclassify `not_loaded` (`stance.rs:102`)
     from `NotRead` to `NotPorted` while keeping the exact preflight order and write-free guarantee.
2. **ST3 (`CRATE_OWNED` at `stance.rs:462`):**
   - The real game has one `BehaviorKernel` instance and fires `OnExitStance` / `OnEnterStance` through it directly.
     The distinction between an inline consumer and a consumer owned by another Rust crate exists only in the host's
     module layout.
   - Reclassify `CRATE_OWNED` (`stance.rs:462`) from `NotRead` to `NotPorted` (zero writes before refusal).

### 2.2 `WillowPawn.SetStance` aim-disable rotation branch (ST2, `stance.rs:402`)

**UNVERIFIED in the running game (high confidence from executable inspection).**

In `WillowPawn.SetStance`, immediately after recomputing `bCanCrouch` (step 8 of
[NATIVE_MAYA9_AND_AFTER.md](NATIVE_MAYA9_AND_AFTER.md) section 3.1), the routine checks the aim-test transition
condition already documented in [NATIVE_MAYA9_AND_AFTER.md](NATIVE_MAYA9_AND_AFTER.md) section 3.1 (step 9):

- Condition: `Pawn.Controller` is non-None **and** the aim test (`Physics != PHYS_Ladder && AimOffset != None && (Stance == None || Stance.bCanUseAimOffsets)`) passed before (`before == true`) and fails after (`after == false`).
- When this condition holds, the native executes exactly two steps in order:
  1. Copies all three rotator components of the pawn's current `Rotation` into the pawn's `DesiredRotation`
     (`Pawn.DesiredRotation = Pawn.Rotation`: `Pitch`, `Yaw`, `Roll`).
  2. Calls **`Pawn.Controller.SetRotation(Pawn.Rotation)`**—the exact same `Actor.SetRotation` routine bound for script
     calls (`MoveActor` with zero translation delta and `NewRotation = Pawn.Rotation`).
- **Behavior on `Controller`:**
  - `Controller` defaults to non-colliding (`bCollideActors` false) and typically has no attached child actors requiring
    a collision sweep. When `Controller` is non-colliding and unattached, `Actor.SetRotation(NewRotation)` simply
    assigns `Controller.Rotation = Pawn.Rotation` (all three components `Pitch`, `Yaw`, `Roll`), updates transform/dirty
    bookkeeping (`bNetDirty` / component transform update when rotation actually changes), and returns `true`.
  - If the host does not yet wire general `MoveActor` collision or attachment sweeps on a colliding or attachment-bearing
    `Controller`, refuse that narrow case as `NotPorted` (never `NotRead`) during preflight before the first write.
- **Off preflight additions for ST2** (checked only when `Controller != None && before && !after` for the `aim_test`
  transition, before the first write):
  - `Controller` must be resident (else `NotPorted`);
  - `Pawn.Rotation`, `Pawn.DesiredRotation`, and `Controller.Rotation` must be declared rotator properties (else script
    error);
  - if `Controller.bCollideActors` is true or `Controller.Attached` is non-empty and general `MoveActor` is not yet
    wired into `stance.rs`, refuse `NotPorted` before any write.

### 2.3 `WillowAIPawn.SetStance` and its four post-base AI hooks (ST4a & ST4b, `stance.rs:629`)

**UNVERIFIED in the running game (high confidence for control flow, fields, and constants; medium-high confidence for
the single navmesh refresh helper in Hook 4 whose internal navmesh state is non-reflected).**

All three AI pawn classes (`WillowAIPawn`, `WillowAICranePawn`, and `DeployableTurretActor`) share the exact same
`WillowAIPawn.SetStance(NewStance)` override.

**Entry sequence:**
1. Calls `GetStance()` (reads `CurrentStance`; return value is unused).
2. Calls the base `WillowPawn.SetStance(NewStance)` (all steps in
   [NATIVE_MAYA9_AND_AFTER.md](NATIVE_MAYA9_AND_AFTER.md) section 3.1 plus ST2 above).
3. If base `WillowPawn.SetStance` returns `false` (for example, `BodyClass == None`, `Mesh == None`, `NewStance == None`,
   `Role != ROLE_Authority`, `OverrideStance != None`, or `NewStance == CurrentStance`), `WillowAIPawn.SetStance`
   immediately returns `false` with zero further work.
4. When base `WillowPawn.SetStance` returns `true`, `WillowAIPawn.SetStance` runs **four post-base hooks in strict
   order**, then returns `true`:

#### Hook 1 — Movement-dodge timer arming (`CanMovementDodge` + `MovementDodgeTime`)
1. Checks both `Pawn.CurrentStance != None && Pawn.CurrentStance.bAllowMovementDodges == true` **and**
   `Pawn.BodyClass != None`. If either fails, Hook 1 is an **exact write-free, RNG-free no-op**.
2. Walks `BodyClass` upward along `BodyClassDefinition.AnimationParentBody` while
   `BodyClassDefinition.bDodgeUseParent` is `true` and `AnimationParentBody` is non-None (stopping at the first class
   with `bDodgeUseParent == false` or `AnimationParentBody == None`; guard against cycles identically to the stance
   parent walk).
3. Reads `BodyClassDefinition.MovementDodgeTime` (an `AIComponent.AIRange` struct containing two floats, `Min` and
   `Max`).
4. Checks `Min > 0.0 && Max > 0.0 && Min <= Max`. If this check fails (for example, default `(0.0, 0.0)` or inverted
   bounds), Hook 1 is an **exact write-free, RNG-free no-op**.
5. Otherwise, draws one 15-bit C-runtime `rand()` value from the shared RNG stream, computes
   `delay = Min + (Max - Min) * (rand() * (1.0 / 32767.0))` in single precision, and schedules a non-looping Actor timer
   named `DoMovementDodge` for `delay` seconds (`Actor.SetTimer(delay, false, 'DoMovementDodge')`).
   - **Host boundary:** if Actor timer scheduling is not yet wired into `ow-combat`'s stance path, preflight refuses
     with `NotPorted` (never `NotRead`) **only** when step 1 passes and step 4's range check is valid (`Min > 0.0 &&
     Max > 0.0 && Min <= Max`). Whenever `bAllowMovementDodges` is false, `BodyClass` is None, or `MovementDodgeTime` is
     inactive/zero, Hook 1 executes as a complete no-op with zero writes and zero RNG draws.

#### Hook 2 — Mind facing policy reset (`MyWillowMind.SetFacingPolicy`)
1. Checks `Pawn.MyWillowMind != None`. If `None`, Hook 2 is an **exact no-op**.
2. When non-None, calls `MyWillowMind.SetFacingPolicy(1, None, (0, 0, 0))` (defined on `GearboxMind`).
3. Inside `GearboxMind.SetFacingPolicy(NewPolicy, NewTarget, NewLocation)`:
   - Always writes **`MyWillowMind.FacingPolicy = NewPolicy`** (`EFacingPolicy` byte value `1`, `FP_MoveDirection` /
     policy 1).
   - Only overwrites `FacingActor` / `FacingVector` for policy values that take a target actor or target location; for
     policy `1` with `None` and `(0, 0, 0)`, **no other reflected field is modified**.
   - Therefore Hook 2 is a single reflected byte write: `MyWillowMind.FacingPolicy = 1` (requiring `MyWillowMind` to be
     resident—else `NotPorted`—and to declare `FacingPolicy`—else script error).

#### Hook 3 — Interrupt active turn special move (`SMComponent.IsPlayingClass(SpecialMove_Turn)` -> `StopAny`)
1. Checks `Pawn.SMComponent != None` (`GearboxPawn.SMComponent`, a `SpecialMoveComponent`). If `None`, Hook 3 is an
   **exact no-op**.
2. Inspects the active special move definition in `SMComponent.CurrentSMData` (`SpecialMoveData.SpecialMoveDef` or
   active move state). Tests whether a special move is currently active **and** its `SpecialMoveDefinition` is an
   instance of `WillowGame.SpecialMove_Turn` (`IsA(SpecialMove_Turn)`).
3. If no special move is playing or the active definition is not a `SpecialMove_Turn`, Hook 3 is an **exact no-op**.
4. If a `SpecialMove_Turn` is actively playing, calls `SMComponent.StopAny()` to terminate it.
   - **Host boundary:** until `SpecialMoveComponent.StopAny()` is wired in the host, preflight refuses with `NotPorted`
     (never `NotRead`) **only** when `SMComponent` is non-None and an active `SpecialMove_Turn` is playing. All idle or
     non-turn special-move states complete cleanly with zero writes.

#### Hook 4 — Navigation handle anchor/obstacle refresh (`GetNavigationHandle`)
1. Resolves the pawn's navigation handle (`WillowPawn.GetNavigationHandle`):
   - On `NM_Client` (`WorldInfo.NetMode == 3`): lazily creates `Pawn.ClientNavigationHandle` if `None` and returns it.
   - On Standalone / Server (`NetMode != 3`, which includes Off's standalone world): reads `Pawn.Controller`; if
     `Controller` is `None`, returns `None`; otherwise returns `Controller.NavigationHandle` (`WillowNavigationHandle`).
2. If the returned handle is `None`, Hook 4 is an **exact no-op**.
3. If a non-None navigation handle is returned, calls its internal navmesh anchor/obstacle refresh helper (updates
   non-reflected navmesh subsystem obstacle/anchor caches from the pawn's current stance/collision state; writes no
   reflected UnrealScript properties on the pawn or controller).
   - **Host boundary:** when `GetNavigationHandle()` resolves to `None` (including any standalone AI pawn with
     `Controller == None` or `Controller.NavigationHandle == None`), Hook 4 is a complete no-op. If `NetMode == 3`
     (client) or `Controller.NavigationHandle != None` requires navmesh-subsystem refresh not yet wired into `ow-combat`,
     preflight refuses with `NotPorted` (never `NotRead`).

#### Implementer summary for `WillowAIPawn.SetDefaultStance`
With ST1–ST4 resolved, `WillowAIPawn.SetDefaultStance` no longer stops at `AI_STANCE_POST_BASE_HOOKS` when a
`WillowAIPawn` has a non-None `Mesh` and changes stance:
- It runs the full base `WillowPawn.SetStance` plan (including ST2 rotation if the aim test drops from true to false);
- It preflights Hooks 1–4 before the first write (checking residency of `BodyClass` dodge-parent chain, `MyWillowMind`,
  `SMComponent`, `Controller`, and `Controller.NavigationHandle`, and checking whether any unwired `NotPorted`
  subsystem—timer arming in Hook 1, active `SpecialMove_Turn` teardown in Hook 3, or non-None navmesh handle refresh in
  Hook 4—would fire);
- When all preflight checks pass, it commits the base stance writes and Hook 2's `MyWillowMind.FacingPolicy = 1` write
  in order, leaving **zero `NotRead` stops** in `crates/ow-combat/src/stance.rs`.

---

## 3. `crates/ow-combat/src/death/toss.rs` (DT1–DT6)

All rules in this section are **UNVERIFIED in the running game (high confidence from executable inspection).**

Binary verification of all three loot-toss natives—`WillowPawn.GetItemTossVelocity`,
`WillowAIPawn.GetItemTossVelocity`, and `WillowAIPawn.GetClosestTossTarget`—along with `IWorldBody.GetWorldBodyRotation`
on `Actor` and `WillowPlayerPawn` confirms:

1. **Zero lazy object loads across all three routines:** none of the three natives (nor `GetWorldBodyRotation`) ever
   triggers a package load, `FindObject`, or `LoadObject`. Every object pointer dereferenced (`WillowPlayerPawn.Controller`,
   `WillowAIPawn` receiver, non-None `ItemTossTargetActors` entries, `WorldInfo`, and `WillowPawn` receiver) is read
   directly as a live in-memory object.
2. **Layout confirmation (`ItemTossSpeed`):** `ItemTossSpeed` sits immediately before `ItemTossTargetActors` on
   `WillowAIPawn` in `WillowGame.upk`, confirming the scalar float layout match recorded in
   [NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md](NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md) section 2.2 (still `UNVERIFIED` in
   the running game).
3. **All six `resident()` stops (DT1–DT6) are host residency boundaries:**
   - `toss.rs:415` (`WillowPlayerPawn.Controller` in `world_body_forward`);
   - `toss.rs:432` (`WillowAIPawn` receiver in `closest_toss_target`);
   - `toss.rs:466` (each non-None entry of `ItemTossTargetActors` in `closest_toss_target`);
   - `toss.rs:557` (`WorldInfo` in `world_gravity_z`);
   - `toss.rs:568` (`WillowPawn` receiver in `pawn_toss_preflight_and_compute`);
   - `toss.rs:597` (`WillowAIPawn` receiver in `ai_pawn_toss_native`).
   - All six flow through the single helper `resident` at `crates/ow-combat/src/death/toss.rs:106`. Reclassifying that
     helper from `NotRead` to `NotPorted` closes all six `NotRead` stops in `death/toss.rs` cleanly while preserving the
     exact preflight order and write-free / RNG-free refusal guarantee.

---

## 4. Unit-test impact for the implementer lane

1. **`crates/ow-combat/src/stance_tests.rs`:**
   - Existing tests asserting `NotRead` on `NOT_LOADED` (`L702`, `L773`, `L783`) and `CRATE_OWNED` (`L289`) update to
     assert `NotPorted` (zero writes preserved).
   - Existing test asserting `NotRead` on `ROTATION` (`L469`) updates to verify the new ST2 behavior:
     `Pawn.DesiredRotation == Pawn.Rotation` and `Controller.Rotation == Pawn.Rotation` on a non-colliding unattached
     controller (plus a new test verifying `NotPorted` with zero writes on an unloaded or colliding/attached controller).
   - Existing tests asserting `NotRead` on `AI_STANCE_POST_BASE_HOOKS` (`L391`, `L662`) update to verify full AI stance
     transition on a non-None `Mesh`:
     - base `WillowPawn.SetStance` writes commit (`CurrentStance`, `bNetDirty`, `bCanCrouch`, `AimOffset`, `LeftHandIK`);
     - Hook 2 writes `MyWillowMind.FacingPolicy = 1` when `MyWillowMind != None` and no-ops when `None`;
     - Hook 1 no-ops (0 RNG draws) when `bAllowMovementDodges == false` or `MovementDodgeTime` is zero/invalid, and
       refuses `NotPorted` (0 writes) when a valid positive `MovementDodgeTime` would arm `DoMovementDodge`;
     - Hook 3 no-ops when `SMComponent == None` or no `SpecialMove_Turn` is active, and refuses `NotPorted` (0 writes)
       when an active `SpecialMove_Turn` is present;
     - Hook 4 no-ops when standalone `Controller == None` or `Controller.NavigationHandle == None`, and refuses
       `NotPorted` (0 writes) when a non-None navigation handle or client net-mode handle requires refresh.
   - Note: `stance_tests.rs:535` (`FLAG_ENTRY`) and `L578` (`PLAYTHROUGH_TABLE`) come from `crate::maya9`, outside
     `stance.rs`, and remain untouched by this task.
2. **`crates/ow-combat/src/death/toss.rs` (inline unit tests):**
   - Existing tests asserting `NotRead` on unloaded `Controller` (`L889`), unloaded target actor (`L964`), and unloaded
     `WorldInfo` (`L973`) update to assert `NotPorted` while keeping the zero-write, zero-load, zero-name-intern, and
     zero-RNG-draw assertions intact.

---

## 5. Live bl-sdk confirmation checks (not yet run)

1. **`WillowPawn.SetStance` rotation branch (ST2):** on a live player pawn whose current stance allows aim offsets
   (`aim_test == true`), switch to a stance with `bCanUseAimOffsets == false` while facing a non-zero yaw/pitch and
   verify `Pawn.DesiredRotation` and `Controller.Rotation` both match `Pawn.Rotation` immediately after `SetStance`
   returns `true`.
2. **`WillowAIPawn.SetStance` Hook 1 (dodge timer):** on a live Bandit / AI pawn whose `BodyClass` has positive
   `MovementDodgeTime`, call `SetStance` with a stance having `bAllowMovementDodges == true` vs `false` and verify
   `IsTimerActive('DoMovementDodge')` becomes true only in the allowed case with remaining time inside `[Min, Max]`.
3. **`WillowAIPawn.SetStance` Hook 2 (`FacingPolicy`):** set `MyWillowMind.FacingPolicy` to a non-1 value (e.g., `2`) on
   a live AI pawn, trigger a stance change, and verify `MyWillowMind.FacingPolicy` resets to `1` while `FacingActor` and
   `FacingVector` stay unchanged.
4. **`WillowAIPawn.SetStance` Hook 3 (`SpecialMove_Turn`):** trigger a turn special move on a live AI pawn, force a
   stance change, and verify `SMComponent.IsPlayingClass(SpecialMove_Turn)` becomes `false`.
5. **Loot toss residency & `ItemTossSpeed` (DT1–DT6):** on a live AI pawn with populated `ItemTossTargetActors` and
   known `ItemTossSpeed`, verify `GetItemTossVelocity(false)` matches the ballistic formula with zero RNG consumption
   and that `ItemTossSpeed` controls flight time `dist / ItemTossSpeed`.
