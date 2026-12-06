# Native rules for remaining `Actor.SetPhysics`, `FindBase`, and `SetBase` gaps (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-SET-PHYSICS-GAPS` (decision `2026-12-05-27`). Supplies clean-room
behavioural contracts for a follow-up implementation lane to close the remaining unread native gaps (`NotRead`) in
`crates/ow-world/src/world/set_physics.rs` (and the `Pawn` / `WillowAIPawn` `SetBase` overrides blocking `BASE_CLEAR`
and `BASE_SETTER`) across the entire `Engine.Actor` class hierarchy (runtime refusals remain on `main` until
implemented).

**How it was read.** No `bl-sdk` session was granted and no live evidence was recorded for this pass. Native behaviour
was read from the installed `Borderlands2.exe` with Ghidra 12.1.4 in read-only mode under the machine run lock
(`tools/ghidra/run.ps1 -ReadOnly`, `tools/ue_lock.ps1`), paired with a full 410-class `Engine.Actor` hierarchy census
across all nine cooked code packages (`Core.upk`, `Engine.upk`, `GameFramework.upk`, `GearboxFramework.upk`,
`GFxUI.upk`, `IpDrv.upk`, `OnlineSubsystemSteamworks.upk`, `WillowGame.upk`, `AkAudio.upk`) via
`research/script_disasm.py` and `tools/ghidra/class_layout.py`. Written in our own words as observable behaviour only:
no decompiler listings, executable addresses, struct byte offsets, storage widths, vtable indices, or call skeletons are
reproduced here. **Every rule here is UNVERIFIED in the running game** until the live checks in section 8 confirm it.

**Clean room.** This lane writes documentation only and touches no runtime code. A fresh implementation lane implements
from this note alone.

## Scope summary

| Area | Natives / overrides covered | `NotRead` gaps addressed | Confidence | Status |
|---|---|---|---|---|
| 1 | Complete 410-class `Engine.Actor` census for `SetPhysics` (all 7 distinct native implementations) | `layers()` (`Actor.SetPhysics: the physics change of <class>`) for every `Actor` subclass in the game | high | UNVERIFIED |
| 2 | `WillowAIPawn` `PHYS_NavMeshWalking` check (`WillowMind.WillowNav`) and `PHYS_RigidBody` client event (`WillowAIPawn.Stagger(None)`) | `NAV_MESH`, `RIGID_EVENT` | high | UNVERIFIED |
| 3 | Complete 410-class `Engine.Actor` census for `SetBase` (all 4 distinct native implementations) and native call sites from `SetPhysics` / `FindBase` | `BASE_CLEAR`, `BASE_SETTER` (and `set_base.rs` pawn/vehicle/actor class coverage) | high | UNVERIFIED |
| 4 | Complete 410-class `Engine.Actor` census for `FindBase` (all 4) and `FindFloor` (all 2), plus cylinder-extent fallback | `BASE_EXTENT` (delegates to `Engine.Actor.GetBoundingCylinder`), `NavigationPoint` / `DynamicPylon` / `DeployableTurretActor` / `WillowVehicle` base-search rules | high | UNVERIFIED |
| 5 | `Engine.CylinderComponent` swept-box line test, swept-box non-finite/negative behaviour, and remaining geometry/filter boundaries | `BASE_CANDIDATE`, `BASE_SWEPT_BOX`, `BASE_TRACE_FLAGS`, `BASE_OWNER_LINK` | high | UNVERIFIED |
| Hub rulings required | None — pure native rules cover all non-geometry paths; existing `NoLevelBaseSearch` and `RIGID_BODY` (`LayerAbsent`) boundaries stand | — | — | — |

---

## 1. Complete `Engine.Actor` class coverage for `SetPhysics` (all 410 subclasses)

Across all nine cooked code packages, `Engine.Actor` has **410** classes in its hierarchy (**339** native classes and
**71** script-only subclasses). Every script-only subclass inherits its nearest native ancestor's `SetPhysics` body.
Across all 339 native `Actor` classes, there are exactly **7** distinct native `SetPhysics` implementations:

1. **`Engine.Actor` (318 native classes + script subclasses):** the base `Actor` layer documented in
   `NATIVE_ACTOR_SET_PHYSICS.md`. Covers `DroppedPickup`, `WillowPickup`, `Inventory`, `Weapon`, `WillowInventory`,
   `WillowWeapon`, `WillowItem`, `Controller`, `PlayerController`, `WillowPlayerController`, `HUD`, `WillowHUD`,
   `Projectile`, `WillowProjectile`, `WillowInteractiveObject`, `KActor`, `InterpActor`, `Volume`, `NavigationPoint`,
   `TargetPoint`, `DynamicPylon`, `Info`, and all other non-pawn, non-destructible actors.
   - Note that `Engine.Actor.SetPhysics` delegates base search to the actor's `FindBase` hook (section 4) and base
     clearing/assignment to the actor's `SetBase` hook (section 3).
2. **`Engine.Pawn` (7 native classes + script subclasses):** `Engine.Pawn`, `Engine.Vehicle`, `Engine.Scout`,
   `WillowGame.WillowScout`, `Engine.MatineePawn`, `GameFramework.GamePawn`, and `GearboxFramework.GearboxPawn`. Sets
   `Pawn.bForceFloorCheck = true` when transitioning into `PHYS_Walking (1)` from any other mode, then runs the `Actor`
   layer.
3. **`Engine.SVehicle` (8 native classes + script-only `WillowGame.WillowVehicle_Turret`):** `Engine.SVehicle`,
   `WillowGame.WillowVehicleBase`, `WillowGame.WillowVehicle`, `WillowGame.WillowWeaponPawn`,
   `WillowGame.WillowVehicle_ChopperVehicle`, `WillowGame.WillowVehicle_FlyingVehicle`,
   `WillowGame.WillowVehicle_Tank`, and `WillowGame.WillowVehicle_WheeledVehicle`.
   - **Mode filter before forwarding:** forwards to `Engine.Pawn.SetPhysics` **only** when the requested mode is
     `PHYS_RigidBody (10)`, `PHYS_None (0)`, `PHYS_Interpolating (7)`, **or** (`SVehicle.bAllowPhysFlying` is `true`
     and the requested mode is `PHYS_Flying (4)`).
   - For every other requested mode (such as `PHYS_Walking`, `PHYS_Falling`, `PHYS_Custom`), `SVehicle` ignores the
     request completely and returns with no writes and no events.
4. **`WillowGame.WillowPawn` (2 native classes + script subclasses):** `WillowGame.WillowPawn` and
   `WillowGame.WillowPlayerPawn`. Evaluates the four notify conditions (`bNotifyStopFalling`, `bNotifyBeginFalling`,
   `bNotifyBeginWalking`, `bNotifyStopWalking`) before forwarding to `Pawn`, then dispatches `StoppedFalling()`,
   `BeganFalling(old)`, `BeganWalking(old)`, and `StoppedWalking()` in that order after `Pawn` returns (already ported
   in `set_physics.rs`).
5. **`WillowGame.WillowAIPawn` (1 native class + script subclasses):** runs the AI nav-mesh / rigid-body / `bHardAttach`
   layer (section 2), then forwards to `WillowPawn` unless blocked by `bHardAttach`.
6. **`WillowGame.DeployableTurretActor` (1 native class + script subclasses):** unconditionally replaces the requested
   physics mode with **`PHYS_Custom (14)`** and forwards directly to `WillowGame.WillowAIPawn.SetPhysics` with mode
   `14`.
7. **`Engine.ApexDestructibleActor` and `WillowGame.WillowAICranePawn` (2 native classes + script subclasses):**
   **exact no-op.** Calling `SetPhysics` does nothing — no mode write, no base change, no events.

---

## 2. `WillowAIPawn` unread branches: `NAV_MESH` and `RIGID_EVENT`

In `WillowGame.WillowAIPawn`'s `SetPhysics` layer, before the `bHardAttach` gate and before the same-mode gate:

### 2.1 `NAV_MESH`: `PHYS_NavMeshWalking` (mode `12`)

- **Inputs:** receiver `WillowAIPawn` (`Physics`, `MyWillowMind`), `WillowMind.WillowNav` (`WillowNavigationHandle`,
  subclass of `GearboxFramework.GearboxNavigationHandle` and `Engine.NavigationHandle`) carrying `FixMode`,
  `LastValidAnchor`, `Anchor` (`GBXNavMesh.GBXNavMeshPolyRef` pairing `NavMesh` and `PolyIdx`),
  `CachedPathParams.SearchExtent`, `ActiveSpecialNavMeshMove`, and `Outer` (resolving to `Controller.Pawn` if `Outer`
  is a `Controller`, or the pawn itself if `Outer` is a `Pawn`, and its `Base.Physics`).
- **Observable results:**
  - **Absent mind or nav handle:** when `MyWillowMind == None` or `WillowMind.WillowNav == None`, all nav-mesh work is
    skipped and the requested mode remains `PHYS_NavMeshWalking (12)`.
  - **Anchor refresh on entry (`Physics != PHYS_NavMeshWalking (12)`):**
    - When `WillowNavigationHandle.FixMode == PathFix_Failed (4)`, the anchor-update query is a no-op; otherwise the
      world's `GBXNavMesh` geometry is queried to update `Anchor`, `LastValidAnchor`, `LastAnchorPosition`, and
      `LastAnchorDelta`.
    - Afterwards, if `Anchor` is valid (`Anchor.NavMesh != None` and `0 <= Anchor.PolyIdx < Anchor.NavMesh`'s polygon
      count), `LastValidAnchor` takes `Anchor`; otherwise `LastValidAnchor` retains its prior saved value.
  - **Fallback downgrade to `PHYS_Walking (1)`:**
    - When `CachedPathParams.SearchExtent == (0, 0, 0)`, the downgrade check is skipped and the mode remains
      `PHYS_NavMeshWalking (12)`.
    - When `CachedPathParams.SearchExtent` is non-zero, the requested mode is downgraded to **`PHYS_Walking (1)`** if
      and only if any of the following holds:
      - the handle's `Outer` actor has `Base != None` with `Base.Physics == PHYS_Interpolating (7)`;
      - `GearboxNavigationHandle.ActiveSpecialNavMeshMove == GBXNAVSPECIALMOVE_ForceMoveToDestination (2)`
        (`IGBXNavMeshSpecialMove.GBXNavMeshSpecialMoveType`); or
      - `GearboxNavigationHandle.Anchor` is invalid (`Anchor.NavMesh == None`, `Anchor.PolyIdx < 0`, or
        `Anchor.PolyIdx` out of range of `Anchor.NavMesh`'s polygon table).
- **Side effects and observable ordering constraints:**
  - Anchor refresh and downgrade run before the `bHardAttach` and same-mode gates; a downgraded mode (`PHYS_Walking (1)`)
    subsequently passes through `bHardAttach`, the same-mode comparison (against `1`), `Pawn.bForceFloorCheck`, and
    `Actor`'s base search like any `PHYS_Walking` call.

### 2.2 `RIGID_EVENT`: `PHYS_RigidBody` (mode `10`) below authority

- **Inputs:** receiver `WillowAIPawn` (`bTearOff`, `Role`), requested mode `PHYS_RigidBody (10)`.
- **Observable results:** when `Actor.bTearOff` is `false` and `Actor.Role != ROLE_Authority (3)`, dispatches script
  event **`WillowAIPawn.Stagger(None)`** (`StaggerInstigator = None`).
- **Side effects and observable ordering constraints:** fires **before** both the `bHardAttach` gate and the same-mode
  gate, so `Stagger(None)` still dispatches even when `bHardAttach` is set or `Physics` is already
  `PHYS_RigidBody (10)`.

---

## 3. Complete `Engine.Actor` class coverage for `SetBase` (`BASE_CLEAR` and `BASE_SETTER`)

### 3.1 Exact native calls from `SetPhysics` and `FindBase`

Confirmed directly from `Engine.Actor.SetPhysics` and `Engine.Actor.FindBase`:

- **`BASE_CLEAR` (in `Engine.Actor.SetPhysics`):** when transitioning into a mode outside
  `{PHYS_None (0), PHYS_Walking (1), PHYS_Rotating (5), PHYS_Spider (8)}` that is not `PHYS_Interpolating (7)`, and
  `Actor.Base != None`, `Engine.Actor.SetPhysics` invokes the actor's `SetBase` with `NewBase = None`,
  `NewFloor = (0, 0, 1)`, `bNotifyActor = true`, `SkelComp = None`, `AttachName = None`.
- **`BASE_SETTER` (in `Engine.Actor.FindBase`):** after `FindFloor(8.0, outActor, outNormal)` returns, if
  `outActor != Base`, `Engine.Actor.FindBase` invokes the actor's `SetBase` with `NewBase = outActor`,
  `NewFloor = outNormal`, `bNotifyActor = true`, `SkelComp = None`, `AttachName = None`. When the floor trace finds
  nothing, `outActor` is `None` and `outNormal` is `(0, 0, 0)` (from the zero-initialized hit result), so clearing an
  existing `Base` via `FindBase` calls `SetBase(None, (0, 0, 0), true, None, None)`.

### 3.2 All 4 `SetBase` native implementations across all 410 `Engine.Actor` subclasses

Across all 339 native `Actor` classes (and all 71 script-only subclasses), there are only **4** distinct native
`SetBase` implementations, reducing to **3** distinct behaviours:

1. **`Engine.Actor` (314 native classes, plus 5 identical forwarding overrides — `Engine.FoliageFactory`,
   `Engine.InteractiveFoliageActor`, `GearboxFramework.WireTerminal`, `GearboxFramework.WiringActor`,
   `WillowGame.WillowWaterSMActor` — for 319 native classes total):** the base `Engine.Actor.SetBase` rule already
   documented in `NATIVE_ACTOR_SETBASE.md` and implemented in `crates/ow-world/src/world/set_base.rs`.
2. **`Engine.Pawn` (17 native classes + script subclasses):** covers `Engine.Pawn`, `Engine.Vehicle`, `Engine.SVehicle`,
   `Engine.Scout`, `WillowGame.WillowScout`, `Engine.MatineePawn`, `GameFramework.GamePawn`,
   `GearboxFramework.GearboxPawn`, `WillowGame.WillowPawn`, `WillowGame.WillowPlayerPawn`,
   `WillowGame.WillowVehicleBase`, `WillowGame.WillowVehicle`, `WillowGame.WillowWeaponPawn`, and all
   `WillowGame.WillowVehicle_*` classes.
   - Writes **`Pawn.Floor = NewFloor`** (`Object.Vector`), then runs `Engine.Actor.SetBase` unchanged. (Note that
     `Pawn.Floor` is written even when `Engine.Actor.SetBase` subsequently returns early because `NewBase == Base` or
     the base-cycle/static checks exit early.)
3. **`WillowGame.WillowAIPawn` (3 native classes + script subclasses):** covers `WillowGame.WillowAIPawn`,
   `WillowGame.WillowAICranePawn`, and `WillowGame.DeployableTurretActor`.
   - Saves the current `Pawn.Floor` before calling `Engine.Pawn.SetBase` (which overwrites `Pawn.Floor` with `NewFloor`
     and runs `Engine.Actor.SetBase`).
   - Afterwards, if `WillowAIPawn.AIClass != None` (`AIClassDefinition`) and `AIClass.bIsCrawler` is `true` and the
     saved previous `Pawn.Floor` was non-zero (at least one component `!= 0.0`), restores `Pawn.Floor` back to that
     saved previous vector.

---

## 4. `FindBase`, `FindFloor`, and `BASE_EXTENT` across all 410 `Actor` subclasses

### 4.1 All 4 `FindBase` native implementations

1. **`Engine.Actor` (316 native classes — includes all `Pawn`, `WillowPawn`, `WillowPlayerPawn`, `WillowAIPawn`,
   `Vehicle`, `SVehicle`, `WillowVehicle*`, `DroppedPickup`, `WillowPickup`, etc.):** calls `FindFloor(8.0, outActor,
   outNormal)`; if `outActor != Base`, calls `SetBase(outActor, outNormal, true, None, None)`.
2. **`Engine.NavigationPoint` and `Engine.TargetPoint` (21 native classes):** checks `WorldInfo.bBegunPlay`.
   - **During gameplay (`WorldInfo.bBegunPlay == true`):** exact **no-op** (does nothing).
   - **Before play begins (`WorldInfo.bBegunPlay == false`):** editor/world-initialization snapping — if the navpoint
     is eligible to snap, traces downward by `4.0 * CylinderComponent.CollisionHeight` using a `"Human"` scout extent
     clamped to the navpoint's `CollisionRadius`, moves the navpoint onto a walkable floor (`Normal.Z > WalkableFloorZ`),
     and calls `SetBase`.
3. **`Engine.DynamicPylon` (1 native class):** checks `WorldInfo.bBegunPlay`.
   - **During gameplay (`WorldInfo.bBegunPlay == true`):** exact **no-op**.
   - **Before play begins (`WorldInfo.bBegunPlay == false`):** clears `Base` by calling `SetBase(None, (0, 0, 0), true,
     None, None)`.
4. **`WillowGame.DeployableTurretActor` (1 native class):** sweeps `8.0` units along the **negative local Z-axis** of
   `Pawn.Mesh`'s world transform (its world-space up vector; defaults to `(0, 0, 1)` when `Pawn.Mesh == None`, yielding
   `(0, 0, -8)`), starting from `Location` (plus `CollisionComponent.Translation` when `CollisionComponent != None`),
   with extent from the actor's cylinder-extent lookup and trace flags `8415`, and calls `SetBase` if the hit actor
   differs from `Base`. (Note: because `WillowGame.DeployableTurretActor.SetPhysics` always forces `PHYS_Custom (14)`,
   `SetPhysics` never invokes `WillowGame.DeployableTurretActor.FindBase`; only direct `FindBase()` calls reach it.)

### 4.2 Both `FindFloor` native implementations and `BASE_EXTENT`

1. **`Engine.Actor` (334 native classes — all `Actor` classes except `WillowVehicle` and its subclasses):**
   - **Trace start:** `Location + CollisionComponent.Translation` when `CollisionComponent != None`; `Location` alone
     when `CollisionComponent == None`.
   - **Trace end:** `Start - (0, 0, Distance)` (`Distance = 8.0` from `FindBase`).
   - **Trace extent (cylinder-extent lookup, resolving `BASE_EXTENT`):**
     - If `CollisionComponent != None` and `CollisionComponent` is a `CylinderComponent` (or subclass): returns
       `(CollisionRadius, CollisionRadius, CollisionHeight)`.
     - Otherwise (whether `CollisionComponent` is `None` or a non-cylinder `PrimitiveComponent`): calls the actor's
       **`GetBoundingCylinder(out radius, out height)`** (already documented in `NATIVE_GET_BOUNDING_CYLINDER.md` and
       `NATIVE_IS_TEMPLATE_FLAGS.md`, and ported in `crates/ow-world/src/world/bounding_cylinder.rs`) and returns
       **`(radius, radius, height)`**.
   - **Trace call:** world single-line trace pass with flags `8415` (`0` extra options, trace source set to the actor
     itself), returning `(Hit.Actor, Hit.Normal)`.
2. **`WillowGame.WillowVehicle` (5 native classes + script-only `WillowVehicle_Turret`):**
   - Checks `Pawn.Mesh` (`SkeletalMeshComponent`): if non-`None` and it has an active native rigid-body physics asset
     instance whose computed world bounding box has at least one half-extent axis `>= 0.0001`, sweeps from `Location`
     (no `CollisionComponent.Translation` offset) down by `Distance` (`8.0`) with that rigid-body box's `(halfX, halfY,
     halfZ)` extent and flags `8415`.
   - Otherwise (including any headless world with no rigid-body physics asset instance), falls back directly to
     `Engine.Actor.FindFloor` above.

---

## 5. Floor trace candidate geometry (`Engine.CylinderComponent` swept-box line test), `BASE_SWEPT_BOX`, and remaining boundaries

### 5.1 `Engine.CylinderComponent` swept-box line test (swept-box vs cylinder)

- **Inputs:** candidate `CylinderComponent` (`Owner`, world-origin center `C`, `CollisionRadius`, `CollisionHeight`),
  segment `(Start, End)`, swept half-extent `Extent = (Ex, Ey, Ez)`, and `TraceFlags`.
- **Observable results:**
  - **No owner:** when `Owner == None`, returns **no hit**.
  - **Minkowski-expanded cylinder & AABB gate:** with `Rx = Ex + CollisionRadius`, `Ry = Ey + CollisionRadius`,
    `H = Ez + CollisionHeight`, the segment `[Start, End]` must overlap `[C - (Rx, Ry, H), C + (Rx, Ry, H)]` on every
    axis (touching passes). Under IEEE-754 comparisons, any `NaN` in `Start`, `End`, `Extent`, `C`, `CollisionRadius`,
    or `CollisionHeight` (or inverted bounds from negative `Rx`/`Ry`/`H`) fails this gate and returns **no hit**.
  - **Vertical slab & horizontal cylinder intersection (using `R = Rx = Ex + CollisionRadius`):**
    - Starting from interval `[t0 = 0.0, t1 = 1.0]` and default normal `(0, 0, 1)`, clipping against top plane
      `Z = C.z + H` (normal `(0, 0, 1)` on entry from above) and bottom plane `Z = C.z - H` (normal `(0, 0, -1)` on
      entry from below) narrows `[t0, t1]`; `t0 >= t1` returns **no hit**.
    - With `dx = End.x - Start.x`, `dy = End.y - Start.y`, `ox = Start.x - C.x`, `oy = Start.y - C.y`,
      `a = dx^2 + dy^2`, `b = 2 * (dx * ox + dy * oy)`, `c = ox^2 + oy^2 - R^2`, and `disc = b^2 - 4 * a * c`:
      - **Start strictly inside** (`c < 1.0` and `C.z - H < Start.z < C.z + H`): hits at `Time = 0`,
        `Location = Start`, horizontal outward unit normal `(Start - C)` (`Z = 0`) iff `dx * ox + dy * oy < -0.1`;
        otherwise returns **no hit** (so a purely vertical floor sweep `dx = dy = 0` starting strictly inside another
        cylinder always returns **no hit**).
      - **Otherwise:** `disc < 0.0` returns **no hit**. When `a >= 1e-8`, the quadratic roots
        `(-b ± sqrt(disc)) / (2a)` narrow `[t0, t1]` (updating the normal to the horizontal outward unit vector at entry
        if the side root advances `t0`), returning **no hit** if `t0 >= t1`. When `a < 1e-8` (including a purely
        vertical floor sweep), `c > 0.0` returns **no hit**; otherwise the vertical-slab `t0` and normal stand.
  - **Hit output:** because floor-trace flags `8415` do not set the accurate-trace bit, `Hit.Time = clamp(t0 - 0.001,
    0.0, 1.0)`, `Hit.Location = Start + (End - Start) * Hit.Time`, `Hit.Actor = Owner`, and `Hit.Component` is the
    tested cylinder component.
- **Side effects:** purely read-only geometry query (zero state mutations).

### 5.2 Remaining `set_physics.rs` floor-trace boundaries (what stays `NotRead` / `LayerAbsent`)

- **`BASE_TRACE_FLAGS`:** the floor-trace flag word (`8415`, plus `1024` inside the world single-line trace pass) is
  completely decoded (`NATIVE_FLOOR_TRACE_FLAGS.md` section 2). The refusal only remains when a map-backed collision
  service holds level geometry (because the BSP-vs-actor hit comparator and BSP box sweep are not yet ported in
  `set_physics.rs`) or when `NoLevelBaseSearch` is disabled.
- **`BASE_OWNER_LINK`:** port residency guard — keeping `NotRead` when an `Owner`-chain link is unloaded preserves the
  load-free preflight contract.
- **`BASE_SWEPT_BOX`:** in `NoLevelBaseSearch`, keeping the finite/non-negative guard on swept boxes and bounds remains
  a conservative safety boundary (section 5.1 documents exact IEEE-754 behaviour if an implementer lifts it).
- **`BASE_CANDIDATE`:** for candidate primitives under `NoLevelBaseSearch` whose owner filter (`NATIVE_FLOOR_TRACE_FLAGS.md`
  section 3) rejects them — or for `CylinderComponent` candidates that the swept-box line test (section 5.1) reports as
  clear — no floor hit occurs. Non-cylinder candidate primitives (`StaticMeshComponent`, `SkeletalMeshComponent`,
  `BrushComponent`, `TerrainComponent`) require unported mesh/collision geometry (`LayerAbsent`), and the three unread
  owner filter subcases (`Volume.bPawnsOnly`, Willow interactive-object/blocking-mesh unnamed bits) keep `NotRead` if
  reached.

---

## 6. `ParityMode::Off` contract (for implementers)

All preflight checks remain strictly load-free and write-free; `ParityMode::Reference` is unchanged.

1. **`layers()` class dispatch (all 410 `Actor` classes):** classify by walking to the first native class:
   - `WillowGame.DeployableTurretActor` -> force `mode = PHYS_Custom (14)`, then `WillowAIPawn` layers.
   - `WillowGame.WillowAIPawn` -> `WillowAIPawn` + `WillowPawn` + `Pawn` + `Actor`.
   - `WillowGame.WillowPawn`, `WillowGame.WillowPlayerPawn` -> `WillowPawn` + `Pawn` + `Actor`.
   - `Engine.SVehicle` and its subclasses (`WillowVehicleBase`, `WillowVehicle`, `WillowWeaponPawn`, `WillowVehicle_*`)
     -> `SVehicle` mode gate (`PHYS_RigidBody`, `PHYS_None`, `PHYS_Interpolating`, or `PHYS_Flying` when
     `bAllowPhysFlying` is true; else early no-op), then `Pawn` + `Actor`.
   - `Engine.Pawn`, `Engine.Vehicle`, `Engine.Scout`, `WillowGame.WillowScout`, `Engine.MatineePawn`,
     `GameFramework.GamePawn`, `GearboxFramework.GearboxPawn` -> `Pawn` + `Actor`.
   - `Engine.ApexDestructibleActor`, `WillowGame.WillowAICranePawn` -> early no-op (nothing read or written).
   - Any other native class whose resident class chain reaches `Engine.Actor` -> `Actor` layer only (keeping `NotRead`
     only if the class chain is incomplete/stand-in or does not reach `Engine.Actor`).
2. **`WillowAIPawn` `NAV_MESH` and `RIGID_EVENT`:**
   - For `mode == PHYS_NavMeshWalking (12)`: read `MyWillowMind` (require residency if non-`None`) and `WillowNav`
     (require residency if non-`None`). If either is `None`, continue with `mode = 12`. If both are non-`None`:
     - When `old != 12` and `WillowNav.FixMode != PathFix_Failed (4)`, refuse write-free with `LayerAbsent` (nav-mesh
       geometry absent in headless world) before any write.
     - Otherwise (either `old == 12` or `FixMode == PathFix_Failed`), read `CachedPathParams.SearchExtent`: if zero,
       continue with `mode = 12`; if non-zero, test `ActiveSpecialNavMeshMove == 2`, `Outer`/pawn `Base.Physics == 7`
       (requiring `Outer`/pawn and its non-`None` `Base` to be resident, refusing load-free `NotRead` if unloaded), and
       whether `Anchor.NavMesh` is `None` or `Anchor.PolyIdx < 0` (refusing write-free with `LayerAbsent` only when
       `Anchor.NavMesh` is non-`None` and `Anchor.PolyIdx >= 0`, which needs `GBXNavMesh`'s native polygon count);
       downgrade `mode` to `PHYS_Walking (1)` if incompatible or anchor invalid.
   - For `mode == PHYS_RigidBody (10)` with `bTearOff` false and `Role != ROLE_Authority`: preflight
     `WillowAIPawn.Stagger` (1 scalar `Object` parameter, loaded code) before any write, and dispatch `Stagger(None)`
     at commit BEFORE the `bHardAttach` / same-mode exits (marking any subsequent failure after `Stagger(None)` has
     mutated state `after_partial_writes`).
3. **`BASE_CLEAR` and `BASE_SETTER` via `set_base.rs`:**
   - Extend `set_base.rs` to cover all 410 `Actor` classes using section 3.2:
     - `Engine.Actor` (and every non-`Pawn` `Actor` subclass): existing `Engine.Actor.SetBase` body.
     - `Engine.Pawn` and non-`WillowAIPawn` `Pawn` subclasses: write `Pawn.Floor = NewFloor`, then `Engine.Actor.SetBase`.
     - `WillowGame.WillowAIPawn` (and `WillowAICranePawn`, `DeployableTurretActor`): preflight `AIClass` residency when
       non-`None`, save `Pawn.Floor`, run `Engine.Pawn.SetBase`, and restore `Pawn.Floor` when `AIClass` is non-`None`
       with `AIClass.bIsCrawler` true and saved `Floor != (0, 0, 0)`.
   - In `set_physics.rs`:
     - On `BASE_CLEAR` (non-base-search mode other than `PHYS_Interpolating` with `Base != None`): preflight and commit
       `SetBase(None, (0, 0, 1), None, None)` via `set_base.rs` right after writing `Physics` (matching native order;
       marking any post-write failure inside `Detach`/`BaseChange` `after_partial_writes`).
     - On `BASE_SETTER` (base-search mode when `FindBase` yields `outActor != Base`, including `outActor == None` under
       `NoLevelBaseSearch` with `Base != None`): preflight and commit `SetBase(outActor, outNormal, None, None)` via
       `set_base.rs` right after writing `Physics` (marking any post-write failure inside `Detach`/`Attach`/`BaseChange`
       `after_partial_writes`).
     - On `NavigationPoint` / `TargetPoint` / `DynamicPylon` with `WorldInfo.bBegunPlay == true`: `FindBase` is an
       exact no-op (skips floor trace and base setter completely).
4. **`BASE_EXTENT`:** in `swept_box()`, if `CollisionComponent == None`, use `Location` as trace start and call
   `bounding_cylinder::answer(vm, actor)` for `(radius, half_height)`; if `CollisionComponent` is a non-cylinder
   `PrimitiveComponent`, use `Location + CollisionComponent.Translation` as trace start and call
   `bounding_cylinder::answer(vm, actor)` for `(radius, half_height)`.
5. **`BASE_CANDIDATE` (cylinder test under `NoLevelBaseSearch`):** for a `CylinderComponent` candidate whose owner
   filter is known (`NATIVE_FLOOR_TRACE_FLAGS.md` section 3), evaluate the `Engine.CylinderComponent` swept-box line
   test (section 5.1) to either dismiss misses (for example, starting strictly inside the expanded cylinder, or
   horizontal distance strictly beyond `Ex + CollisionRadius`) or produce the nearest hit `(Hit.Actor, Hit.Normal)` for
   `SetBase`. Non-cylinder candidates refuse write-free with `LayerAbsent` (mesh/collision geometry), and unread
   Willow/Volume filter subcases keep `NotRead`.

---

## 7. Synthetic test oracle checklist (for implementers)

Use synthetic fixtures only (`AGENTS.md` rule 9):

1. **Class dispatch:**
   - `WillowPickup` / `WillowWeapon` / `WillowProjectile` / `WillowPlayerController` take the `Actor` layer cleanly
     (writing `Physics`, zeroing `Velocity`/`Acceleration` on `PHYS_None`/`PHYS_Rotating`, notifying `PhysicsVolume`).
   - `SVehicle` / `WillowVehicle` ignores `PHYS_Walking` and `PHYS_Custom` (no writes, no events); accepts `PHYS_None`,
     `PHYS_Interpolating`, `PHYS_RigidBody`, and accepts `PHYS_Flying` iff `bAllowPhysFlying == true`.
   - `DeployableTurretActor` asked for `PHYS_Falling` writes `PHYS_Custom (14)` instead.
   - `ApexDestructibleActor` and `WillowAICranePawn` ignore all `SetPhysics` calls (no writes, no events).
2. **`WillowAIPawn` `NAV_MESH` and `RIGID_EVENT`:**
   - `PHYS_NavMeshWalking` with `MyWillowMind == None` or `WillowNav == None` writes `Physics = 12` cleanly; with
     `old != 12` and `FixMode != PathFix_Failed (4)` refuses write-free with `LayerAbsent` (leaving `Physics` untouched).
   - `PHYS_NavMeshWalking` with `FixMode == PathFix_Failed (4)`, non-zero `SearchExtent`, and `Anchor.NavMesh == None`
     downgrades to `PHYS_Walking (1)` (and sets `bForceFloorCheck`).
   - `PHYS_RigidBody` with `bTearOff == false` and `Role != ROLE_Authority` dispatches `Stagger(None)` even when
     `bHardAttach == true` or `Physics == 10`.
3. **`SetBase` (`BASE_CLEAR` and `BASE_SETTER`) across `Pawn` and `WillowAIPawn`:**
   - `Pawn` transitioning from `PHYS_Walking` (with `Base` set) to `PHYS_Falling` clears `Base` to `None`, updates
     `Pawn.Floor` to `(0, 0, 1)`, removes itself from old base's `Attached`, and fires `Detach`/`BaseChange`.
   - `WillowAIPawn` with `AIClass.bIsCrawler == true` and non-zero `Floor` preserves its previous `Floor` across
     `SetBase`, while a non-crawler `WillowAIPawn` updates `Floor`; unloaded `AIClass` refuses write-free with `NotRead`.
   - `NavigationPoint` / `DynamicPylon` with `WorldInfo.bBegunPlay == true` skips `FindBase` completely on
     `SetPhysics(PHYS_None)`.
4. **`BASE_EXTENT` and `Engine.CylinderComponent` swept-box line test:**
   - Actor with `CollisionComponent == None` uses `Location` and `GetBoundingCylinder` for its floor-trace swept box.
   - Purely vertical floor sweep starting strictly inside another cylinder returns no hit; starting above it within
     horizontal distance `<= R_src + R_cand` hits with normal `(0, 0, 1)`; horizontal distance `> R_src + R_cand` misses.

---

## 8. Live `bl-sdk` confirmation checklist (RTSE way)

No live session was run for this note. To promote these rules from `UNVERIFIED` to verified in a future `bl-sdk` session:

1. Call `SetPhysics(PHYS_Walking)` on a Catch-a-Ride `WillowVehicle_WheeledVehicle` and confirm `Physics` remains
   unchanged (ignored by `SVehicle`), while `SetPhysics(PHYS_None)` takes effect.
2. Call `SetPhysics(PHYS_Falling)` on a live `WillowPlayerPawn` standing on a floor (`Base != None`) and confirm
   `Base` becomes `None` and `Floor` becomes `(0, 0, 1)`.
3. Spawn a `DeployableTurretActor` (Axton's Sabre Turret) and confirm `SetPhysics(PHYS_Falling)` leaves `Physics ==
   PHYS_Custom (14)`.
4. Hook `WillowAIPawn.Stagger` on a client-role AI pawn (`Role != ROLE_Authority`, `bTearOff == false`) when
   `SetPhysics(PHYS_RigidBody)` runs, confirming `Stagger(None)` fires.
