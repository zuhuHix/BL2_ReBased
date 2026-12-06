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
| ST1a | `crates/ow-combat/src/stance.rs:102` (via `resident` at `L177`: player & AI handle residency across `L214`, `L269`, `L289`, `L303`, `L351`, `L353`, `L396`, `L411`, `L417`, `L430`, `L567`, `L624`, `L625`, `L627`) | `NOT_LOADED` (`NotRead`) | Real game never performs package/asset loads during stance reads; every non-null handle is already resident in memory (distinct from Hook 4's on-demand `ClientNavigationHandle` creation on `NM_Client`) | Reclassify from `NotRead` to `LayerAbsent("ow-defs")` (host residency boundary) |
| ST1b | `crates/ow-combat/src/stance.rs:393` (calls `not_loaded` at `L102` when pawn archetype is absent and class default object is missing from heap) | `NOT_LOADED` (`NotRead`) | Real game reads `bCanCrouch` directly from the pawn's archetype or class default object, both resident | Reclassify from `NotRead` to `LayerAbsent("ow-defs")` (host CDO/residency boundary) |
| ST2 | `crates/ow-combat/src/stance.rs:402` | `ROTATION` (`NotRead`) | **Decoded:** sets `Pawn.DesiredRotation = Pawn.Rotation` (all three components) and invokes `Controller.SetRotation(Pawn.Rotation)` (`Actor.SetRotation`, preserving its deletion/static/immovable rejection, equal-rotation early success before attachment/collision checks, and collision/attachment sweep rules) | Delegate to / match landed `Actor.SetRotation` (`crates/ow-combat/src/bleed_natives.rs:1799-1852`); preserve its guards, early-success path, and existing write-free refusals (`LayerAbsent("spatial collision")` once collision refusals are reclassified) |
| ST3 | `crates/ow-combat/src/stance.rs:462` | `CRATE_OWNED` (`NotRead`) | Real game has a single `BehaviorKernel`; crate ownership is purely a host cross-crate boundary | Reclassify from `NotRead` to `LayerAbsent("ow-behavior")` |
| ST4a | `crates/ow-combat/src/stance.rs:629` (AI Hook 1 & Hook 2 inside `WillowAIPawn.SetStance` post-base) | `AI_STANCE_POST_BASE_HOOKS` (`NotRead`) | **Decoded (Hooks 1–2):** (1) movement-dodge timer `"DoMovementDodge"` from `CurrentStance.bAllowMovementDodges` + parent-walked `BodyClass.MovementDodgeTime` (exact no-op when disabled or invalid range; timer scheduling `LayerAbsent("actor timers")` only when armed); (2) when `MyWillowMind` is non-None, sets `MyWillowMind.FacingPolicy = 1` (`SetFacingPolicy(1, None, (0,0,0))`, exact no-op when `MyWillowMind` is None) | Implement full base `WillowPawn.SetStance` plus Hooks 1–2 no-op and `FacingPolicy` write; `LayerAbsent("actor timers")` only when Hook 1 actually arms `"DoMovementDodge"` |
| ST4b | `crates/ow-combat/src/stance.rs:629` (AI Hook 3 & Hook 4 inside `WillowAIPawn.SetStance` post-base) | `AI_STANCE_POST_BASE_HOOKS` (`NotRead`) | **Decoded (Hooks 3–4):** (3) when `SMComponent` is non-None and its active special move definition `IsA(SpecialMove_Turn)`, calls `SMComponent.StopAny()` (already bound as a presentation no-op in `crates/ow-combat/src/death.rs:75-86`, with real special-move teardown absent; exact no-op when `SMComponent` is None or no `SpecialMove_Turn` is active); (4) resolves `GetNavigationHandle()` (creating `ClientNavigationHandle` on demand on `NM_Client`, reading `Controller.NavigationHandle` otherwise) and refreshes cached navmesh anchor/obstacle state (exact no-op when handle is None) | Implement exact no-op paths for Hooks 3–4; `LayerAbsent("special moves")` when an active `SpecialMove_Turn` requires real teardown and `LayerAbsent("navmesh")` when `NM_Client` handle creation or non-None navmesh refresh is required |
| DT1 | `crates/ow-combat/src/death/toss.rs:415` (via `resident` at `L106`) | unloaded `WillowPlayerPawn.Controller` (`NotRead`) | `WillowPlayerPawn` `GetWorldBodyRotation` performs zero package/asset loads | Reclassify `resident` at `L106` from `NotRead` to `LayerAbsent("ow-defs")` |
| DT2 | `crates/ow-combat/src/death/toss.rs:432` (via `resident` at `L106`) | unloaded `WillowAIPawn` receiver in `GetClosestTossTarget` (`NotRead`) | `WillowAIPawn.GetClosestTossTarget` performs zero package/asset loads | Reclassify from `NotRead` to `LayerAbsent("ow-defs")` |
| DT3 | `crates/ow-combat/src/death/toss.rs:466` (via `resident` at `L106`) | unloaded non-None entry in `ItemTossTargetActors` (`NotRead`) | `WillowAIPawn.GetClosestTossTarget` reads resident actor locations directly with zero package/asset loads | Reclassify from `NotRead` to `LayerAbsent("ow-defs")` |
| DT4 | `crates/ow-combat/src/death/toss.rs:557` (via `resident` at `L106`) | unloaded `WorldInfo` (`NotRead`) | `WillowAIPawn.GetItemTossVelocity` reads `WorldInfo.WorldGravityZ` directly with zero package/asset loads | Reclassify from `NotRead` to `LayerAbsent("ow-defs")` |
| DT5 | `crates/ow-combat/src/death/toss.rs:568` (via `resident` at `L106`) | unloaded `WillowPawn` receiver (`NotRead`) | `WillowPawn.GetItemTossVelocity` performs zero package/asset loads | Reclassify from `NotRead` to `LayerAbsent("ow-defs")` |
| DT6 | `crates/ow-combat/src/death/toss.rs:597` (via `resident` at `L106`) | unloaded `WillowAIPawn` receiver (`NotRead`) | `WillowAIPawn.GetItemTossVelocity` performs zero package/asset loads | Reclassify from `NotRead` to `LayerAbsent("ow-defs")` |

---

## 2. `crates/ow-combat/src/stance.rs` (ST1a–ST4b)

### 2.1 Residency and cross-crate boundaries (ST1a, ST1b, ST3)

All rules in this subsection are **UNVERIFIED in the running game.**

1. **ST1a (`NOT_LOADED` via `resident` at `stance.rs:102`, `L177`) and ST1b (missing class default object at `stance.rs:393`):**
   - Neither `WillowPawn.SetStance`, `WillowPlayerPawn.SetDefaultStance`, `WillowAIPawn.SetDefaultStance`, nor
     `WillowAIPawn.SetStance` performs any package load or on-demand asset load. In the running game, the receiver pawn,
     its `BodyClass` parent chain, stance definitions, archetype / class default object, `Controller`, `Mesh`,
     `AimOffset`, `LeftHandIK` control chain, `MyWillowMind`, and `SMComponent` are ordinary live object pointers in
     memory. (Hook 4's on-demand creation of a runtime `WillowClientNavigationHandle` on `NM_Client` is separate from
     package loading and is covered in section 2.3.)
   - Refusing an unloaded, failed, or short-slot handle—or a missing class default object when the pawn has no
     archetype—is strictly a lower-layer residency boundary (`Missing::LayerAbsent("ow-defs")` per
     `crates/ow-core/src/notyet.rs:12-18`), not unread native logic and not an unported C++/Python rule. Reclassify
     `not_loaded` (`stance.rs:102`) from `NotRead` to `LayerAbsent("ow-defs")` while keeping the exact preflight order
     and write-free guarantee.
2. **ST3 (`CRATE_OWNED` at `stance.rs:462`):**
   - The real game has one `BehaviorKernel` instance and fires `OnExitStance` / `OnEnterStance` through it directly.
     The distinction between an inline consumer and a consumer owned by another Rust crate exists only in the host's
     module layout (not an existing C++/Python rule awaiting a port).
   - Reclassify `CRATE_OWNED` (`stance.rs:462`) from `NotRead` to `LayerAbsent("ow-behavior")` (zero writes before
     refusal).

### 2.2 `WillowPawn.SetStance` aim-disable rotation branch (ST2, `stance.rs:402`)

**UNVERIFIED in the running game (high confidence from executable inspection).**

- **Inputs:** the receiver pawn's `Rotation`, `DesiredRotation`, and `Controller` (`bDeleteMe`, `bStatic`, `bMovable`,
  `bAlwaysEncroachCheck`, `bCollideActors`, `bCollideAsEncroacher`, `Physics`, `Attached`, and `Rotation`), the world's
  begun-play state read via the `Actors` service (`ow_world::actors::Actors::begun_play()`, matching
  `crates/ow-combat/src/bleed_natives.rs:484-492`, defaulting to `false` when no `Actors` service is installed),
  the `HeadlessNoGeometryTeleport` / collision-model state (`bleed_natives.rs:474-482`), and the aim-eligibility
  predicate from [NATIVE_MAYA9_AND_AFTER.md](NATIVE_MAYA9_AND_AFTER.md) section 3.1 (`Physics != PHYS_Ladder`,
  `AimOffset != None`, and either `Stance == None` or `Stance.bCanUseAimOffsets == true`) evaluated before and after the
  stance switch.
- **Observable results:** when `Pawn.Controller` is non-None and aim eligibility transitions from `true` before the
  stance change to `false` after it, the pawn's `DesiredRotation` matches all three components (`Pitch`, `Yaw`, `Roll`)
  of `Pawn.Rotation`, and the controller is rotated to `Pawn.Rotation` via `Actor.SetRotation` (preserving every landed
  `Actor.SetRotation` outcome in `crates/ow-combat/src/bleed_natives.rs:1799-1852`):
  - **Deletion / static / immovable rejection:** if `Controller.bDeleteMe` is `true`, or
    `Controller.bStatic || !Controller.bMovable` after `Actors::begun_play()` is `true`, `Controller.SetRotation`
    returns `false` and leaves `Controller.Rotation` unchanged (even when `bCollideActors == false` and `Attached` is
    empty), while `Pawn.DesiredRotation` still matches `Pawn.Rotation`.
  - **Equal-rotation early success:** if all three components of `Controller.Rotation` already equal `Pawn.Rotation`
    and `!Controller.bAlwaysEncroachCheck`, `Controller.SetRotation` returns `true` **before** attachment, encroacher,
    or collision checks (zero controller writes and no refusal, even if `Attached` is non-empty or `bCollideActors` is
    `true`).
  - **Non-colliding, unattached rotation update:** otherwise, when `Controller` is unattached (`Attached` empty), not
    an encroacher (does not combine `bCollideActors == true` with `bCollideAsEncroacher == true` or `Physics` set to
    `PHYS_RigidBody` or `PHYS_Interpolating`), and non-colliding (`bCollideActors == false`), `Controller.Rotation`
    updates to `Pawn.Rotation` (all three components).
  - **Colliding, unattached, non-encroaching controller under headless no-geometry service:** when `Attached` is empty,
    the controller is not an encroacher, `bCollideActors == true`, and the `HeadlessNoGeometryTeleport` service is
    active with no collision geometry (`bleed_natives.rs:474-482`, `:1838-1840`), `Controller.SetRotation` succeeds,
    logs `SET_ROTATION_HEADLESS_LINE`, and updates `Controller.Rotation` to `Pawn.Rotation` (all three components).
  - **Attached, encroacher, or unsupported colliding controller:** when `Attached` is non-empty, the controller is an
    encroacher, or `bCollideActors == true` without an active headless no-geometry teleport service (or when collision
    geometry is present), preserves `Actor.SetRotation`'s existing write-free refusal (`bleed_natives.rs:1827-1844`).
  - If the stance transition does not disable aim eligibility or `Controller` is `None`, neither `Pawn.DesiredRotation`
    nor `Controller.Rotation` changes.
- **Side effects and observable ordering constraints:** the rotation synchronization happens after `bCanCrouch` is
  recomputed during `WillowPawn.SetStance`, copying `Pawn.DesiredRotation` before invoking
  `Controller.SetRotation(Pawn.Rotation)` so any transform/rotation callback observes the updated `DesiredRotation`.
- **Host boundary and Off preflight (checked before the first write only when `Controller != None` and aim eligibility
  transitions from `true` to `false`):**
  - `Controller` must be resident (else `LayerAbsent("ow-defs")`);
  - `Pawn.Rotation`, `Pawn.DesiredRotation`, and `Controller.Rotation` must be declared rotator properties, and
    `Controller`'s `Actor.SetRotation` guard fields (`bDeleteMe`, `bStatic`, `bMovable`, `bAlwaysEncroachCheck`,
    `bCollideActors`, `bCollideAsEncroacher`, `Physics`, `Attached`) must match their declared types (else script error;
    decode-skipped properties still refuse with `NotRead`); begun-play status is read from the `Actors` service
    (`ow_world::actors::Actors::begun_play()`, `bleed_natives.rs:484-492`);
  - evaluate the `Actor.SetRotation` guard order faithfully in preflight (or share `bleed_natives.rs`'s preflight
    helper):
    1. deletion/static/immovable rejection (`bDeleteMe`, or `(bStatic || !bMovable)` when `Actors::begun_play()` is
       true) -> plan `Pawn.DesiredRotation = Pawn.Rotation` only (no controller write, no refusal);
    2. equal rotation with `!bAlwaysEncroachCheck` -> plan `Pawn.DesiredRotation = Pawn.Rotation` only (early success
       before attachment/encroacher/collision checks, no controller write, no refusal);
    3. non-empty `Attached` or encroacher -> preserve `Actor.SetRotation`'s write-free refusal before any stance write
       (reclassified to `LayerAbsent("spatial collision")` once `Actor.SetRotation`'s spatial-collision stops are
       reclassified);
    4. `bCollideActors == true`: if the headless no-geometry service is active (`bleed_natives.rs:474-482`), plan
       `Pawn.DesiredRotation = Pawn.Rotation`, `Controller.Rotation = Pawn.Rotation`, and the
       `SET_ROTATION_HEADLESS_LINE` log; otherwise preserve `Actor.SetRotation`'s write-free collision refusal before
       any stance write;
    5. otherwise (`bCollideActors == false`, unattached, non-encroacher) -> plan both
       `Pawn.DesiredRotation = Pawn.Rotation` and `Controller.Rotation = Pawn.Rotation` (or commit via the shared
       `Actor.SetRotation` path).

### 2.3 `WillowAIPawn.SetStance` and its four post-base AI hooks (ST4a & ST4b, `stance.rs:629`)

**UNVERIFIED in the running game (high confidence for behavioral contracts, fields, and constants; medium-high
confidence for the single navmesh refresh helper in Hook 4 whose internal navmesh state is non-reflected).**

All three AI pawn classes (`WillowAIPawn`, `WillowAICranePawn`, and `DeployableTurretActor`) share one
`WillowAIPawn.SetStance(NewStance)` behavioral contract.

- **Inputs:** receiver AI pawn (`CurrentStance`, `BodyClass`, `Mesh`, `Role`, `OverrideStance`, `MyWillowMind`,
  `SMComponent`, `Controller`, `ClientNavigationHandle`), requested `NewStance`, `WorldInfo.NetMode`, and the
  `BodyClassDefinition` parent chain (`AnimationParentBody`, `bDodgeUseParent`, `MovementDodgeTime`).
- **Observable results:**
  - During `WillowAIPawn.SetDefaultStance`, missing `BodyClass` exits early in stance-source resolution
    (`crates/ow-combat/src/stance.rs:584-587`) before `SetStance` is reached.
  - Inside base `WillowPawn.SetStance`, the call returns `false` with zero AI post-base side effects whenever
    `Mesh == None`, `NewStance == None`, `Role != ROLE_Authority`, `NewStance == CurrentStance`, or
    `OverrideStance != None` while `NewStance` is one of the five standard stances (`stance.rs:370-373`, `:617-620`; a
    different override stance not among the five standard stances can still proceed).
  - When base `WillowPawn.SetStance` succeeds (`true`), `WillowAIPawn.SetStance` returns `true` after applying the four
    post-base AI contracts below.
- **Side effects and observable ordering constraints:** the base `WillowPawn.SetStance` mutations (including section 2.2
  when applicable, and `OnExitStance`/`OnEnterStance` behavior events) commit first, followed by the four AI post-base
  behaviors in order: movement-dodge timer arming (Hook 1), mind facing-policy reset (Hook 2), active turn special-move
  interruption (Hook 3), and navigation-handle refresh (Hook 4).

#### Hook 1 — Movement-dodge timer arming (`MovementDodgeTime`)
- **Inputs:** `Pawn.CurrentStance.bAllowMovementDodges`, `Pawn.BodyClass`, the cycle-guarded `AnimationParentBody`
  chain while `bDodgeUseParent` is `true` (stopping at the first definition with `bDodgeUseParent == false` or
  `AnimationParentBody == None`), and that resolved definition's `MovementDodgeTime` (`AIComponent.AIRange` with float
  fields `Min` and `Max`).
- **Observable results:** exact write-free, RNG-free no-op whenever `CurrentStance == None`,
  `CurrentStance.bAllowMovementDodges == false`, `BodyClass == None`, or the resolved range fails
  `Min > 0.0 && Max > 0.0 && Min <= Max` (including default `(0.0, 0.0)` or inverted bounds).
- **Side effects and observable ordering constraints:** when enabled with a valid positive range, draws one 15-bit
  C-runtime `rand()` value from the shared RNG stream, computes
  `delay = Min + (Max - Min) * (rand() * (1.0 / 32767.0))` in single precision, and schedules a non-looping Actor timer
  named `DoMovementDodge` for `delay` seconds (`Actor.SetTimer(delay, false, 'DoMovementDodge')`).
- **Host boundary:** because no Actor timer layer is built/wired for `ow-combat`'s stance path yet (not an existing
  C++/Python rule awaiting a port), refuse with `LayerAbsent("actor timers")` (per `crates/ow-core/src/notyet.rs:17-18`,
  never `NotRead`) only when the enable check and positive range check both pass; all disabled or zero/invalid range
  cases execute as a clean no-op with zero writes and zero RNG draws.

#### Hook 2 — Mind facing policy reset (`MyWillowMind.FacingPolicy`)
- **Inputs:** `Pawn.MyWillowMind`.
- **Observable results:** exact no-op when `MyWillowMind == None`. When non-None, `MyWillowMind.FacingPolicy` becomes
  `1` (`EFacingPolicy` byte value `1`, move-direction policy) while `FacingActor` and `FacingVector` remain unchanged
  (corresponding to `GearboxMind.SetFacingPolicy(1, None, (0, 0, 0))`, which only updates target actor/vector fields
  for target-bearing policies).
- **Side effects and observable ordering constraints:** single reflected byte write `MyWillowMind.FacingPolicy = 1`
  (preflight requires `MyWillowMind` resident—else `LayerAbsent("ow-defs")`—and `FacingPolicy` declared—else script
  error).

#### Hook 3 — Interrupt active turn special move (`SpecialMove_Turn`)
- **Inputs:** `Pawn.SMComponent` (`GearboxPawn.SMComponent`, a `SpecialMoveComponent`) and its active special-move
  definition (`SMComponent.CurrentSMData.SpecialMoveDef` / active move state).
- **Observable results:** exact no-op whenever `SMComponent == None`, no special move is actively playing, or the
  active definition does not inherit from `WillowGame.SpecialMove_Turn`.
- **Side effects and observable ordering constraints:** when a `SpecialMove_Turn` is actively playing, terminates it via
  `SMComponent.StopAny()`.
- **Host boundary:** `GearboxFramework.SpecialMoveComponent.StopAny` is **already bound** in
  `crates/ow-combat/src/death.rs:75-86` (`PRESENTATION_NO_OPS`) as a presentation no-op (it does not tear down
  `CurrentSMData` or special-move runtime state). Until a real special-move runtime teardown layer exists in the host,
  refuse with `LayerAbsent("special moves")` (never `NotRead` and not `NotPorted`, since no C++/Python teardown rule
  exists to port) only when `SMComponent` is non-None and an active `SpecialMove_Turn` is playing; all idle or non-turn
  states complete cleanly with zero writes.

#### Hook 4 — Navigation handle anchor/obstacle refresh (`GetNavigationHandle`)
- **Inputs:** `WorldInfo.NetMode`, `Pawn.ClientNavigationHandle`, `Pawn.Controller`, and
  `Controller.NavigationHandle` (`WillowNavigationHandle`).
- **Observable results:** on `NM_Client` (`NetMode == 3`), resolves (creating on demand if absent)
  `Pawn.ClientNavigationHandle`; on Standalone/Server (`NetMode != 3`), resolves `Controller.NavigationHandle` when
  `Controller != None`, else `None`. When the resolved handle is `None`, Hook 4 is an exact no-op.
- **Side effects and observable ordering constraints:** when a non-None navigation handle is present, refreshes its
  non-reflected navmesh anchor/obstacle caches from the pawn's updated stance/collision state without modifying any
  reflected UnrealScript properties on the pawn or controller.
- **Host boundary:** standalone AI pawns with `Controller == None` or `Controller.NavigationHandle == None` complete as
  a clean no-op. Because no navmesh refresh / client navigation-handle creation layer exists in `ow-combat`/`ow-world`
  (and no C++/Python implementation backs it), classify `NetMode == 3` (client on-demand handle creation/refresh) and
  non-None `Controller.NavigationHandle` navmesh refresh explicitly as `LayerAbsent("navmesh")` (per
  `crates/ow-core/src/notyet.rs:17-18`, never `NotRead` and not `NotPorted`).

#### Implementer summary for `WillowAIPawn.SetDefaultStance` (preflight vs `OnExitStance`/`OnEnterStance` events)
With ST1–ST4 resolved, `WillowAIPawn.SetDefaultStance` no longer stops at `AI_STANCE_POST_BASE_HOOKS` when a
`WillowAIPawn` has a non-None `Mesh` and changes stance. In landed `apply()` (`crates/ow-combat/src/stance.rs:519-547`),
`OverrideStance` (only when `plan.is_override`) is written first, then `OnExitStance` fires **before** the `bNetDirty`
and `CurrentStance` writes, and `OnEnterStance` fires **after** `bNetDirty` and `CurrentStance` are written. Because
either event can mutate pawn/component fields or return an error, the implementer must separate pre-commit planning
from post-event execution cleanly:

- **Phase 1 — Write-free preflight before the first write (pre-commit snapshot):**
  - Run the full base `WillowPawn.SetStance` plan (including ST2 `Actor.SetRotation` preflight if aim eligibility drops
    from `true` to `false`, and `route()` checks for `OnExitStance` / `OnEnterStance`).
  - Preflight Hooks 1–4 against the pre-commit state (using the target `NewStance` as the post-base `CurrentStance`):
    check residency and declared types of the `BodyClass` dodge-parent chain, `MyWillowMind`, `SMComponent`,
    `Controller`, `Controller.NavigationHandle`, and `WorldInfo.NetMode`, and refuse **write-free** (`LayerAbsent`) if
    the pre-commit state already triggers an absent subsystem (Hook 1 timer arming, Hook 3 active `SpecialMove_Turn`
    teardown, or Hook 4 `NM_Client`/non-None navmesh handle refresh).
- **Phase 2 — Commit and post-event handling (`stance.rs:519-547`):**
  - When both `plan.exit` and `plan.enter` are `None` (no `OnExitStance`/`OnEnterStance` behavior runs), the pre-commit
    hook inputs cannot change during base `apply()`, so base writes and Hook 2's `MyWillowMind.FacingPolicy = 1` commit
    deterministically with zero post-write refusals.
  - When `OnExitStance` or `OnEnterStance` **does** fire during base `apply()`, `apply()` attaches
    `after_partial_writes()` **only** to `VmError::NotYet` and **only** when its write/RNG/load counters (`marks(vm)`)
    changed (`stance.rs:544`): an `OnExitStance` `NotYet` refusal on a non-override stance change before any write, RNG
    draw, or load does **not** carry `after_partial_writes()`, whereas an `OnEnterStance` `NotYet` refusal (or an
    `OnExitStance` refusal after `OverrideStance` or an event side effect) **does**.
  - After base `apply()` succeeds (so `bNetDirty` and `CurrentStance` have committed), re-read the potentially
    event-mutated hook inputs (`CurrentStance`, `BodyClass`, `MyWillowMind`, `SMComponent`, `Controller`,
    `NavigationHandle`) before executing Hooks 1–4; if event-driven state changes newly trigger a `VmError::NotYet`
    refusal (residency or absent layer) in Hooks 1–4, wrap it with `after_partial_writes()` (since `marks(vm)` has
    already moved), never presenting a post-event `NotYet` refusal as write-free.
  - This leaves **zero `NotRead` stops** in `crates/ow-combat/src/stance.rs` (outside decode-skip property checks, if
    added).

---

## 3. `crates/ow-combat/src/death/toss.rs` (DT1–DT6)

All rules in this section are **UNVERIFIED in the running game (high confidence from executable inspection).**

Binary verification of all three loot-toss natives—`WillowPawn.GetItemTossVelocity`,
`WillowAIPawn.GetItemTossVelocity`, and `WillowAIPawn.GetClosestTossTarget`—along with `IWorldBody.GetWorldBodyRotation`
on `Actor` and `WillowPlayerPawn` confirms:

1. **Zero package or on-demand asset loads across all three routines:** none of the three natives (nor
   `GetWorldBodyRotation`) ever triggers a package load, path-based object lookup, or on-demand asset load. Every
   object pointer dereferenced (`WillowPlayerPawn.Controller`, `WillowAIPawn` receiver, non-None
   `ItemTossTargetActors` entries, `WorldInfo`, and `WillowPawn` receiver) is read directly as a live in-memory object.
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
     helper from `NotRead` to `LayerAbsent("ow-defs")` closes all six `NotRead` stops in `death/toss.rs` cleanly while
     preserving the exact preflight order and write-free / RNG-free refusal guarantee.

---

## 4. Unit-test impact for the implementer lane

1. **`crates/ow-combat/src/stance_tests.rs`:**
   - Existing tests asserting `NotRead` on `NOT_LOADED` (`L702`, `L773`, `L783`) update to assert
     `LayerAbsent("ow-defs")`, and `CRATE_OWNED` (`L289`) updates to assert `LayerAbsent("ow-behavior")` (zero writes
     preserved).
   - Existing test asserting `NotRead` on `ROTATION` (`L469`) updates to verify the new ST2 behavior and all landed
     `Actor.SetRotation` outcomes (`crates/ow-combat/src/bleed_natives.rs:1799-1852`, `:474-492`):
     - non-colliding, unattached, movable (or pre-`Actors::begun_play()`) live controller:
       `Pawn.DesiredRotation == Pawn.Rotation` and `Controller.Rotation == Pawn.Rotation`;
     - colliding, unattached, non-encroaching controller with the headless no-geometry teleport service active and no
       collision geometry: succeeds, logs `SET_ROTATION_HEADLESS_LINE`, and updates both `Pawn.DesiredRotation` and
       `Controller.Rotation`;
     - equal-rotation early success (`Controller.Rotation == Pawn.Rotation && !bAlwaysEncroachCheck`): succeeds with
       zero controller writes even if `Attached` is non-empty or `bCollideActors == true`;
     - deletion / static / immovable rejection (`bDeleteMe`, or `(bStatic || !bMovable)` when `Actors::begun_play()`
       is true): updates `Pawn.DesiredRotation = Pawn.Rotation` and leaves `Controller.Rotation` unchanged without
       refusal;
     - attached, encroacher, or colliding controller without an active headless no-geometry service (or with collision
       geometry present) whose rotation differs (or `bAlwaysEncroachCheck`): preserves write-free refusal with zero
       writes (and unloaded controller refuses `LayerAbsent("ow-defs")` with zero writes).
   - Existing tests asserting `NotRead` on `AI_STANCE_POST_BASE_HOOKS` (`L391`, `L662`) update to verify full AI stance
     transition on a non-None `Mesh`:
     - base `WillowPawn.SetStance` writes commit (`CurrentStance`, `bNetDirty`, `bCanCrouch`, `AimOffset`, `LeftHandIK`);
     - Hook 2 writes `MyWillowMind.FacingPolicy = 1` when `MyWillowMind != None` and no-ops when `None`;
     - Hook 1 no-ops (0 RNG draws) when `bAllowMovementDodges == false` or `MovementDodgeTime` is zero/invalid, and
       refuses `LayerAbsent("actor timers")` (0 writes) when a valid positive `MovementDodgeTime` would arm
       `DoMovementDodge`;
     - Hook 3 no-ops when `SMComponent == None` or no `SpecialMove_Turn` is active, and refuses
       `LayerAbsent("special moves")` (0 writes) when an active `SpecialMove_Turn` is present;
     - Hook 4 no-ops when standalone `Controller == None` or `Controller.NavigationHandle == None`, and refuses
       `LayerAbsent("navmesh")` (0 writes) when a non-None navigation handle or client net-mode handle requires refresh;
     - post-event mutation case: if `OnExitStance`/`OnEnterStance` mutates hook inputs so a post-base hook refuses after
       base writes committed, assert `after_partial_writes` is present.
   - Note: `stance_tests.rs:535` (`FLAG_ENTRY`) and `L578` (`PLAYTHROUGH_TABLE`) come from `crate::maya9`, outside
     `stance.rs`, and remain untouched by this task.
2. **`crates/ow-combat/src/death/toss.rs` (inline unit tests):**
   - Existing tests asserting `NotRead` on unloaded `Controller` (`L889`), unloaded target actor (`L964`), and unloaded
     `WorldInfo` (`L973`) update to assert `LayerAbsent("ow-defs")` while keeping the zero-write, zero-load,
     zero-name-intern, and zero-RNG-draw assertions intact.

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
