# Phaselock targeting and `Engine.Actor.Trace`: recorded unread stops (2026-12-05)

AI-assisted (Antigravity). Analyst-only clean-room documentation lane (`ANALYST-PHASELOCK-TARGET-AND-ACTOR-TRACE-GAPS`,
branch `docs/native-phaselock-target-and-actor-trace-gaps`, decision `2026-12-05-78`). No runtime code is edited here;
separate clean-room implementer lanes apply these contracts to `crates/ow-combat/src/phaselock_target.rs` and
`crates/ow-world/src/world/actor_trace.rs`. Every native rule below is drawn from local executable inspection and
cooked package metadata and is **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

**Sources:**
- local read-only Ghidra analysis and class-table scans of `Borderlands2.exe` (under the machine lock; raw output stays
  under ignored `local/analysis/phaselock_trace_gaps/`);
- cooked package layouts via `tools/ghidra/class_layout.py` for script property names (`WillowVehicle`,
  `WillowWeaponPawn`, `VehicleClassDefinition`, `WillowVehicleSeatDefinition`, `WillowProjectile`,
  `WillowInteractiveObject`, `InteractiveObjectDefinition`);
- prior clean-room verification records: [NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md](NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md),
  [NATIVE_ACTOR_TRACE.md](NATIVE_ACTOR_TRACE.md), [NATIVE_FLOOR_TRACE_FLAGS.md](NATIVE_FLOOR_TRACE_FLAGS.md), and
  `NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md` (PR `#946`, decision `2026-12-05-73`).

---

## 1. Inventory of the 19 recorded runtime `NotRead` stops

### 1.1 `crates/ow-combat/src/phaselock_target.rs` (10 of 10)

| # | Site in `phaselock_target.rs` | Previous stop | Disposition in Off mode |
|---|---|---|---|
| 1 | `phaselock_target.rs:258` (`is_alive_and_well`) | `UNSUPPORTED_ALIVE_CLASS` | **`NotPorted`** — `Pawn.IsAliveAndWell` is declared exclusively on `Engine.Pawn`; non-`Pawn` / stand-in receiver is a host class-chain boundary (section 2.1) |
| 2 | `phaselock_target.rs:271` (`cloak_prop`) | `CLOAK_MISSING_FIELD` | **`NotPorted`** — real `WillowAIPawn` and `BodyClassDefinition` always declare cloak fields; missing fields occur only on incomplete synthetic/stand-in schemas (section 2.4) |
| 3 | `phaselock_target.rs:316` (`is_auto_aim_target`) | `UNSUPPORTED_TARGET_CLASS` | **Implement** `WillowProjectile` and `WillowInteractiveObject` (plus `Vehicle` family); classes outside the three `ITargetable` families -> **`NotPorted`** (section 2.2) |
| 4 | `phaselock_target.rs:320` (`is_auto_aim_target`) | `DRIVEN_VEHICLE_AUTO_AIM` | **Implement directly** — check `bHidden`/`bAutoAimTarget` BEFORE `DrivenVehicle`, then run the exact `Vehicle` virtuals across all 9 vehicle classes (section 2.3) |
| 5 | `phaselock_target.rs:337` (`is_targetable`) | `UNSUPPORTED_TARGET_CLASS` | **Implement** `WillowProjectile`, `WillowInteractiveObject`, `WillowVehicleBase`, and `WillowVehicle`; classes outside those families -> **`NotPorted`** (section 2.2) |
| 6 | `phaselock_target.rs:354` (`is_targetable`) | `CLOAK_PARENT_CYCLE` | **`NotPorted`** — `WillowGame.BodyClassDefinition.GetCloakBody` has no cycle guard in the binary (unbounded loop); refusing cyclic data is a host safety boundary (section 2.4) |
| 7 | `phaselock_target.rs:397` (`auto_aim_center`) | `UNSUPPORTED_TARGET_CLASS` | **Implement** `WillowProjectile` and `WillowInteractiveObject` (unported socket bone lookup -> `NotPorted`); classes outside those families -> **`NotPorted`** (section 2.2) |
| 8 | `phaselock_target.rs:426` (`auto_aim_radius`) | `UNSUPPORTED_TARGET_CLASS` | **Implement** `WillowProjectile` and `WillowInteractiveObject` (or `NotPorted` if multi-component sphere merge is staged); classes outside those families -> **`NotPorted`** (section 2.2) |
| 9 | `phaselock_target.rs:449` (`los_aim_point`) | `UNSUPPORTED_TARGET_CLASS` | **Implement** `WillowProjectile`, `WillowInteractiveObject`, and `WillowVehicle` fallback; classes outside those families -> **`NotPorted`** (section 2.2) |
| 10 | `phaselock_target.rs:455` (`los_aim_point`) | `LOS_SOCKET_LOOKUP` | **Implement** `Mesh.SkeletalMesh == None` fallback directly (`Actor.Location + (0, 0, BaseEyeHeight)`); socket `"SnapZoom"` bone lookup when `Mesh.SkeletalMesh != None` -> **`NotPorted`** (section 2.5) |

### 1.2 `crates/ow-world/src/world/actor_trace.rs` (9 of 9)

| # | Site in `actor_trace.rs` | Previous stop | Disposition in Off mode |
|---|---|---|---|
| 1 | `actor_trace.rs:127` (`option_refusal`, called from lines `254, 257, 260, 263`) | T2 unread options (`HitInfo`, `bTraceBulletListeners`, `BulletListenerSource`, `ExtraTraceFlags`) | **Implement** ignored extra bits, inactive `BulletListenerSource` no-op, exact `ExtraTraceFlags` flag mapping, and `HitInfo` miss layout; unported `DefaultPhysMaterial` / bullet-listener dispatch / unported trace-flag geometry -> **`NotPorted`** (section 3.1) |
| 2 | `actor_trace.rs:138` (`resident`, called from lines `213, 354, 394, 396`) | T1 unloaded actor/component or slotless stand-in | **`NotPorted`** — host residency / stand-in boundary (section 3.5) |
| 3 | `actor_trace.rs:269` (`preflight`) | T3 unread trace source virtual outside `WillowAIPawn` or on `NATIVE_DESCENDANTS` | **Implement across all 322 `Engine.Actor` classes** — the controller-lookup hook substitutes `Pawn` when non-null on `Engine.Controller` classes, and every other `Engine.Actor` traces as itself; non-`Actor` stand-in -> **`NotPorted`** (section 3.2) |
| 4 | `actor_trace.rs:294` (`preflight`) | `BAD_QUERY` (non-finite endpoint/extent or negative extent) | **`NotPorted`** — binary has no NaN/infinity/negative-extent check; refusing degenerate queries is a host safety boundary (section 3.5) |
| 5 | `actor_trace.rs:333` (`answer`) | `LEVEL_SWEEP` (unsupported level sweep) | **`NotPorted`** — host collision-service capability boundary (section 3.5) |
| 6 | `actor_trace.rs:334` (`answer`) | `LEVEL_HIT` (actor returned for a BSP hit) | **Implement** `WorldInfo` return + `HitLocation`/`HitNormal` write when all actors on shortened segment are provably clear; missing `WorldInfo` or competing actor hit requiring primitive sweep -> **`NotPorted`** (section 3.3) |
| 7 | `actor_trace.rs:383` (`answer`) | `STAND_IN_PART` (uncertain stand-in component class) | **`NotPorted`** — host stand-in class-chain boundary (section 3.5) |
| 8 | `actor_trace.rs:416` (`answer`) | `BAD_BOUNDS` (primitive bounds not finite and ordered) | **`NotPorted`** — host collision-service soundness boundary (section 3.5) |
| 9 | `actor_trace.rs:424` (`answer`) | T7 `TERRAIN_HANDLING` or `SOURCE_FILTERS` | **Implement** `Terrain` trace-bit (`8192`), bidirectional `Owner`-chain exclusion, `Volume.bPawnsOnly` source-is-`Pawn`, and read `Actor`/`Pawn` filters where they prove a miss; exact primitive geometry sweep / octree admission / unported subclass overrides -> **`NotPorted`** (section 3.4) |

---

## 2. Phaselock targeting (`crates/ow-combat/src/phaselock_target.rs`)

### 2.1 `Pawn.IsAliveAndWell` (`phaselock_target.rs:258`, `UNSUPPORTED_ALIVE_CLASS`)

`Engine.Pawn.IsAliveAndWell` is declared exclusively on `Engine.Pawn` and inherited unchanged across `GearboxPawn`,
`WillowPawn`, `WillowPlayerPawn`, and `WillowAIPawn` (as recorded in
[NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md](NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md) section 3.1). No class
outside `Engine.Pawn` implements it. Encountering a receiver whose class chain does not reach `Engine.Pawn` is a
host stand-in or caller boundary, so `phaselock_target.rs:258` reclassifies from `NotRead` to **`NotPorted`**.

### 2.2 Exhaustive census of all `ITargetable` classes (`phaselock_target.rs:316, 337, 397, 426, 449`)

An exhaustive scan of every `ITargetable` interface table in `Borderlands2.exe` (all 47 interface tables sharing the
`ITargetable` LOS-aim-point forwarding entry) shows that **every `ITargetable` actor in the game belongs to one of
three families** (`UNVERIFIED` in game):

1. **`Engine.Pawn` subtree** (including `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`, `WillowAIPawn`,
   `WillowAICranePawn`, `DeployableTurretActor`, and the `Vehicle` subtree):
   - **`Vehicle` / `SVehicle`** (non-Willow vehicles): inherit `Pawn`'s `ITargetable` bodies (`IsAutoAimTarget` checks
     `bAutoAimTarget` and `DrivenVehicle`; `IsTargetable` checks `!bDeleteMe && !bIsDead` with injured fallback;
     `AutoAimCenter` / `AutoAimRadius` use `Mesh.Bounds` or `Actor.Location` / `0.0`; `LosAimPoint` returns
     `Actor.Location + (0, 0, BaseEyeHeight)`).
   - **`WillowVehicleBase` / `WillowWeaponPawn`:** override `IsTargetable(bIgnoreCloak)` to return `Driver != None`,
     inheriting the remaining four queries from `Pawn`.
   - **`WillowVehicle`** (and its four native subclasses: `WillowVehicle_ChopperVehicle`,
     `WillowVehicle_FlyingVehicle`, `WillowVehicle_Tank`, `WillowVehicle_WheeledVehicle`):
     - `IsAutoAimTarget`: first runs a vehicle visibility/accessibility check (checking stealth/occupancy flags and
       driver state; if it returns true, returns `false`), then delegates to `Engine.Pawn.IsAutoAimTarget`.
     - `IsTargetable(bIgnoreCloak)`: iterates `Seats`; for each entry whose `SeatPawn` is non-null, checks
       `Driver != None` if `SeatPawn == self`, otherwise recursively calls `SeatPawn.IsTargetable(bIgnoreCloak)`,
       returning `true` on the first seat that returns true (else `false`).
     - `AutoAimCenter` and `AutoAimRadius`: inherited from `Pawn` (`Mesh.Bounds.Origin` / `Mesh.Bounds.SphereRadius`,
       or `Actor.Location` / `0.0`).
     - `LosAimPoint` (delegating to `GetTargetableLocation`): if `Mesh != None` and `VehicleDef != None`, attempts
       `Mesh.GetSocketWorldLocationAndRotation(VehicleDef.TargetableSocket, ...)`; if that succeeds, returns the
       socket world location, otherwise falls back to `Pawn` (`Actor.Location + (0, 0, BaseEyeHeight)`).
2. **`WillowGame.WillowProjectile`** (including `WillowServerSideProjectile` — 2 classes, outside `Pawn`):
   - `IsAutoAimTarget`: returns `bAutoAimTarget`.
   - `IsTargetable(bIgnoreCloak)`: unconditionally returns **`true`**.
   - `AutoAimCenter`, `GetTargetableLocation`, and `LosAimPoint`: all return **`Actor.Location`**.
   - `AutoAimRadius`: returns `MyMeshClone.Bounds.SphereRadius` when `MyMeshClone != None`, else **`0.0`**.
3. **`WillowGame.WillowInteractiveObject`** (and its 12 native subclasses — 13 classes, outside `Pawn`):
   - `IsAutoAimTarget`: unconditionally returns **`true`**.
   - `IsTargetable(bIgnoreCloak)`: unconditionally returns **`true`**.
   - `AutoAimCenter`, `GetTargetableLocation`, and `LosAimPoint`:
     - If its interactive-object definition is null, returns `Actor.Location`.
     - Otherwise tries resolving `Definition.TargetableSocket` on its mesh; on miss, if `Definition.TargetableOffset`
       is zero, returns `Actor.Location`, else rotates `Definition.TargetableOffset` by `Actor.Rotation` and adds
       `Actor.Location`.
   - `AutoAimRadius`: combines `ObjectMesh.Bounds` (when non-null) with the `Bounds` of every `PrimitiveComponent`
     entry in its attached-mesh array into an enclosing bounding sphere and returns its radius (or `0.0` when none).

On every `ITargetable` class in the binary, the LOS aim point virtual delegates straight to `GetTargetableLocation`.

**Clean-room Off contract (`phaselock_target.rs:316, 337, 397, 426, 449`):**
- Implement `WillowProjectile`, `WillowInteractiveObject` (with unported socket bone evaluation or staged
  multi-component sphere merging returning `NotPorted`), and the `Vehicle` / `WillowVehicleBase` / `WillowVehicle`
  rules (with unported `WillowVehicle` visibility flags or socket bone evaluation returning `NotPorted`).
- For any object outside those three `ITargetable` families (including an engine-native stand-in class whose super
  chain does not reach `Pawn`, `WillowProjectile`, or `WillowInteractiveObject`), refuse with **`NotPorted`**, not
  `NotRead`.

### 2.3 `DrivenVehicle` auto-aim check (`phaselock_target.rs:320`, `DRIVEN_VEHICLE_AUTO_AIM`)

Inspection of both `Engine.Pawn.IsAutoAimTarget` and `WillowGame.WillowAIPawn.IsAutoAimTarget`, plus an exhaustive scan
of all 9 `Vehicle`-derived classes in `Borderlands2.exe`, settles both the evaluation order and every vehicle override
(`UNVERIFIED` in game):

1. **Evaluation order (correcting review r1 of `#842`):**
   - **`WillowGame.WillowAIPawn.IsAutoAimTarget`** (`WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor`):
     checks `bHidden` and `bAutoAimTarget` **first**. If `bHidden` is true or `bAutoAimTarget` is false, it returns
     **`false` immediately without reading `DrivenVehicle`**. Only when `bHidden` is false, `bAutoAimTarget` is true,
     and `DrivenVehicle` is non-null does it invoke `DrivenVehicle`'s AI-passenger auto-aim check.
   - **`Engine.Pawn.IsAutoAimTarget`** (`Pawn`, `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`, `Vehicle`,
     `WillowVehicleBase`): checks `bAutoAimTarget` **first**. If `bAutoAimTarget` is false, it returns **`false`
     immediately without reading `DrivenVehicle`**. Only when `bAutoAimTarget` is true and `DrivenVehicle` is non-null
     does it invoke `DrivenVehicle`'s attached-rider check.
2. **The two `Vehicle` overrides (all 9 vehicle classes scanned):**
   - **Check A — called by `Engine.Pawn.IsAutoAimTarget` (attached-rider check):**
     - On **`WillowWeaponPawn`** (the sole non-trivial override): returns `true` iff `SeatIndexReceived` is true,
       `MyVehicle != None`, `MyVehicle.VehicleDef != None`, `0 <= MySeatIndex < MyVehicle.VehicleDef.Seats.Length`,
       `MyVehicle.VehicleDef.Seats[MySeatIndex].SeatDefinition != None`, and
       `SeatDefinition.IsAttachedRiderSeat` is true; otherwise returns `false`.
     - On **all other 8 vehicle classes** (`Vehicle`, `SVehicle`, `WillowVehicleBase`, `WillowVehicle`, and the four
       `WillowVehicle` subclasses): always returns **`false`**.
   - **Check B — called by `WillowGame.WillowAIPawn.IsAutoAimTarget` (AI passenger health-bar / auto-aim check):**
     - On **`Vehicle`**, **`SVehicle`**, and **`WillowVehicleBase`**: always returns **`false`**.
     - On **`WillowVehicle`** (and its four subclasses): returns `true` iff `Driver != None`, `VehicleDef != None`,
       `VehicleDef.Seats.Length > 0`, `VehicleDef.Seats[0].SeatDefinition != None`, and
       `SeatDefinition.DisplayHealthBarForPassenger` is true; otherwise returns `false`.
     - On **`WillowWeaponPawn`**: returns `true` iff `Driver != None`, `MyVehicle != None`,
       `MyVehicle.VehicleDef != None`, an index `i` exists in `MyVehicle.Seats` where
       `MyVehicle.Seats[i].SeatPawn == self` with `i < MyVehicle.VehicleDef.Seats.Length`,
       `MyVehicle.VehicleDef.Seats[i].SeatDefinition != None`, and
       `SeatDefinition.DisplayHealthBarForPassenger` is true; otherwise returns `false`.

**Clean-room Off contract (`phaselock_target.rs:320`):**
- Reorder the checks so `bHidden` (on `WillowAIPawn`) and `bAutoAimTarget` (on all pawns) short-circuit to `false`
  before `DrivenVehicle` is consulted.
- When `DrivenVehicle` is non-null, implement Check A (for non-AI pawns) and Check B (for `WillowAIPawn` and its
  subclasses) directly from the reflected fields above.
- If `DrivenVehicle`, `MyVehicle`, `VehicleDef`, or `SeatDefinition` is unresident or a stand-in missing its class
  chain, refuse with **`NotPorted`**, not `NotRead`.

### 2.4 Cloak missing fields and parent-body cycles (`phaselock_target.rs:271, 354`)

1. **`CLOAK_MISSING_FIELD` (`phaselock_target.rs:271`):** in `Borderlands2.exe`, `WillowAIPawn` always declares
   `bCloaked` and `BodyClass`, and `BodyClassDefinition` always declares `bCloakUseParentData`, `AnimationParentBody`,
   and `CloakStyle`. Missing fields arise only on incomplete synthetic fixtures or host stand-in schemas. Reclassify
   from `NotRead` to **`NotPorted`**.
2. **`CLOAK_PARENT_CYCLE` (`phaselock_target.rs:354`):** `WillowGame.BodyClassDefinition.GetCloakBody` walks
   `AnimationParentBody` repeatedly while `bCloakUseParentData` is true and `AnimationParentBody` is non-null, with
   **no cycle detection** and no depth cap in the executable (cyclic data would hang the game). Keeping the visited
   set / 256-step bound is a host safety boundary against corrupt cyclic data; reclassify from `NotRead` to
   **`NotPorted`**.

### 2.5 `WillowPawn` LOS aim point socket lookup (`phaselock_target.rs:455`, `LOS_SOCKET_LOOKUP`)

Inspection of `WillowGame.WillowPawn.GetTargetableLocation`, its cached socket name, and
`Engine.SkeletalMeshComponent.GetSocketWorldLocationAndRotation` settles this stop completely (`UNVERIFIED` in game):

1. When both `Mesh` and `BodyClass` are non-null on a `WillowPawn` (including `WillowPlayerPawn` and `WillowAIPawn`),
   `WillowGame.WillowPawn.GetTargetableLocation` queries `Mesh.GetSocketWorldLocationAndRotation` with the cached
   socket name **`"SnapZoom"`** (transform space `0`, world space).
2. Inside `Engine.SkeletalMeshComponent.GetSocketWorldLocationAndRotation`:
   - Resolves any socket alias for `"SnapZoom"`.
   - **Checks `Mesh.SkeletalMesh != None` first.** When `Mesh.SkeletalMesh` is null, it writes zero outputs and
     **immediately returns `false`**.
   - When `Mesh.SkeletalMesh` is non-null, searches the `SkeletalMesh` asset's socket list, finds the socket's bone
     index, reads the live world-space bone transform matrix from the component's evaluated skeleton transforms and
     component world transform, applies the socket's relative location and rotation, writes the world position, and
     returns `true`.
3. Whenever `GetSocketWorldLocationAndRotation` returns `false` (including when `Mesh.SkeletalMesh == None`, or when
   the mesh defines no `"SnapZoom"` socket, or when its bone is absent), `WillowGame.WillowPawn.GetTargetableLocation`
   **falls back to `Engine.Pawn.GetTargetableLocation`, returning `Actor.Location + (0, 0, BaseEyeHeight)`**.

**Clean-room Off contract (`phaselock_target.rs:455`):**
- When both `Mesh` and `BodyClass` are non-null, inspect `Mesh.SkeletalMesh`:
  - If `Mesh.SkeletalMesh` is `None`: **fall back directly to `Actor.Location + (0, 0, BaseEyeHeight)`** (zero
    refusal! This unblocks headless pawns with attached stand-in meshes whose `SkeletalMesh` is `None`).
  - If `Mesh.SkeletalMesh` is non-null: refuse with **`NotPorted`** (the skeletal-mesh socket table and evaluated
    world-space bone transform layer for `"SnapZoom"` is an unported host layer, not an unread native rule).

---

## 3. `Engine.Actor.Trace` (`crates/ow-world/src/world/actor_trace.rs`)

### 3.1 T2 options: `HitInfo`, `bTraceBulletListeners`, `BulletListenerSource`, and `ExtraTraceFlags` (`actor_trace.rs:127`)

Full inspection of `Engine.Actor.Trace`, the world single-line trace pass, the hit physical-material lookup, and the
post-trace bullet-listener notification pass settles every T2 option (`UNVERIFIED` in game):

1. **`ExtraTraceFlags` bit mapping:**
   - Base flags when `bTraceActors` is false: `MOVERS | LEVEL_BSP | WORLD_GEOMETRY | TERRAIN` (`8326`).
   - Base flags when `bTraceActors` is true: `PAWNS | MOVERS | LEVEL_BSP | VOLUMES | OTHER_ACTORS | PROJ_TARGETS | WORLD_GEOMETRY | TERRAIN` (`8383`), except when `ExtraTraceFlags` bit `8` is set, which replaces `PROJ_TARGETS` (`32`) with `BLOCKING_ONLY` (`64`), giving `8415`.
   - Additional `ExtraTraceFlags` bits mapped into the world trace flag word:
     - bit `1` -> sets `TRACE_ComplexCollision` (`131072`);
     - bit `2` -> sets `TRACE_PhysicsVolumes` (`32768`);
     - bit `4` -> clears `MOVERS` (`2`) if set;
     - bit `8192` -> sets `67108864` (used by `WillowPawn` to skip non-`BulletListener` `CylinderComponent`s,
       [NATIVE_FLOOR_TRACE_FLAGS.md](NATIVE_FLOOR_TRACE_FLAGS.md) section 3);
     - bit `16384` -> sets `33554432`;
     - bit `32768` -> sets `536870912`;
     - bit `65536` -> sets `268435456`;
     - bit `131072` -> sets `1073741824` (the `BulletListener` trace bit) **and** activates post-trace bullet-listener
       notification;
     - bit `262144` -> sets `8388608`;
     - bit `524288` -> sets `4194304`;
     - bit `1048576` -> sets `16777216`.
   - **Every other bit in `ExtraTraceFlags` (not in the 12 bits above) is completely ignored by `Engine.Actor.Trace`.**
2. **`bTraceBulletListeners` and `BulletListenerSource`:**
   - `Engine.Actor.Trace` passes an empty local bullet-listener hit list into the world single-line trace pass.
   - Post-trace bullet-listener notification runs **only when `bTraceBulletListeners` is true or `ExtraTraceFlags` bit
     `131072` is set**.
   - **When both are clear, `BulletListenerSource` is never read and has zero effect (pure no-op).**
   - When either is set, the notification pass iterates the collected bullet-listener hits whose hit fraction is
     `<= Hit.Time` (or all entries when `Hit.Time == 1.0`) and dispatches the listener's script notification event
     passing `BulletListenerSource` (if non-null) or the hit record's own source actor.
3. **`HitInfo` (`TraceHitInfo` out parameter):**
   - Supplying `HitInfo` adds `TRACE_Material` (`2048`) to the world flag word (requesting surface material resolution
     on a hit; it does not change which BSP polygons or actors are hit).
   - After the world trace, whenever `HitInfo` was supplied, `Engine.Actor.Trace` populates all six fields
     unconditionally:
     - `PhysMaterial`: resolved by the hit physical-material lookup. On a miss (`Hit.Component == None`,
       `Hit.PhysMaterial == None`, `Hit.Material == None`), this falls back to the engine's **`DefaultPhysMaterial`**!
     - `Material`: the base material of `Hit.Material` when non-null, else `None` (`None` on a miss);
     - `Item`: `Hit.Item` (`-1` on a miss);
     - `LevelIndex`: `Hit.LevelIndex` (`-1` on a miss);
     - `BoneName`: `Hit.BoneName` (`None` on a miss);
     - `HitComponent`: `Hit.Component` (`None` on a miss).

**Clean-room Off contract (`actor_trace.rs:127`):**
- Ignore unmapped `ExtraTraceFlags` bits rather than refusing.
- Treat `BulletListenerSource` as a no-op when `bTraceBulletListeners` is false and `ExtraTraceFlags` bit `131072` is
  clear.
- Implement `ExtraTraceFlags` bit `4` (clear `MOVERS`) and bit `8` directly; for other mapped `ExtraTraceFlags` bits
  whose collision-layer effects are not yet ported (e.g. `TRACE_ComplexCollision`, `TRACE_PhysicsVolumes`, or bullet
  listener collection/notification when `bTraceBulletListeners` or bit `131072` is set), refuse with **`NotPorted`**
  rather than `NotRead`.
- For `HitInfo`: on a miss, either write the exact miss values (`Material = None`, `Item = -1`, `LevelIndex = -1`,
  `BoneName = None`, `HitComponent = None`, and `PhysMaterial` set to the engine's `DefaultPhysMaterial` when
  available) or refuse with **`NotPorted`** when the engine's `DefaultPhysMaterial` / `HitInfo` material resolution is
  absent from the host.

### 3.2 T3: Trace source lookup across all 322 `Engine.Actor` classes (`actor_trace.rs:269`)

`Engine.Actor.Trace` invokes a controller-lookup hook on the receiver actor; if that lookup returns a non-null
controller whose `Pawn` field is non-null, `Trace` substitutes that `Pawn` as the trace source passed into the world
single-line trace pass.

An **exhaustive scan of all 322 `Engine.Actor`-derived classes** in `Borderlands2.exe` confirms (`UNVERIFIED` in game):

- **312 of 322 `Engine.Actor` classes** (including `Actor`, `Pawn`, `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`,
  `WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor`, `WillowVehicle`, `WillowInteractiveObject`,
  `WillowProjectile`, and every other non-`Controller` actor): return null from the controller-lookup hook, so the
  trace source is the **receiver itself**.
- **10 of 322 `Engine.Actor` classes** (`Engine.Controller` and all 9 of its native subclasses, including
  `PlayerController`, `AIController`, `WillowPlayerController`, `GearboxMind`, and `WillowMind`): return themselves
  from the controller-lookup hook, so the trace source is **`Pawn` when `Pawn != None`, else the receiver itself**.

**Clean-room Off contract (`actor_trace.rs:269`):**
- Remove the narrow `WillowAIPawn` / `NATIVE_DESCENDANTS` allowlist completely.
- For any receiver whose class chain reaches `Engine.Actor`:
  - If the receiver is an `Engine.Controller` subclass, read its `Pawn` field: if non-null (and resident), use that
    `Pawn` as the trace source; if null, use the receiver itself.
  - Otherwise, use the receiver itself as the trace source.
- If the receiver is an engine-native stand-in class whose super chain does not reach `Engine.Actor` (or if
  `Controller.Pawn` is unresident), refuse with **`NotPorted`** rather than `NotRead`.

### 3.3 T6: Level BSP hit identity and shortening (`actor_trace.rs:334`, `LEVEL_HIT`)

As recorded in `NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md` (PR `#946`, section 2) and re-verified directly through
`Engine.Actor.Trace` and the world single-line / multi-line trace passes (`UNVERIFIED` in game):

1. When the level BSP line check hits at fraction `t_bsp` and point `HitLocation`, the world multi-line trace pass sets
   **`Hit.Actor = WorldInfo`** (the world's `Engine.WorldInfo` singleton), records `HitLocation` and `HitNormal`,
   computes `scale = min(1.0, ((|HitLocation - Start| + 5.0) * t_bsp) / (|HitLocation - Start| + 0.0001))`, and
   shortens the actor-octree trace endpoint to `Start + (End - Start) * scale`.
2. Any actor hits collected along the shortened segment have their `Time` multiplied by `scale` and are sorted
   together with the BSP hit using the two-key `(Time ascending, bStartPenetrating true before false)` comparator.
3. The world single-line trace pass returns the earliest hit, and `Engine.Actor.Trace` writes its `Location` and
   `Normal` to the out parameters and returns `Hit.Actor` (`WorldInfo` when the BSP hit wins).

**Clean-room Off contract (`actor_trace.rs:334`):**
- On a level BSP hit from `SpawnCollision`:
  - Shorten the swept box for the actor walk using the exact `scale` formula above.
  - If the actor walk proves every candidate clear of the shortened segment and `WorldInfo` is resident in the host,
    write `HitLocation` and `HitNormal` from the BSP hit and return **`WorldInfo`** (and populate `HitInfo` if
    supplied, or `NotPorted` if `HitInfo` material resolution is absent).
  - If `WorldInfo` is absent in the host, or if a candidate actor meets the shortened segment (requiring primitive
    geometry intersection to decide whether it beats the BSP hit), refuse with **`NotPorted`**, not `NotRead`.

### 3.4 T7: Terrain handling and source-aware owner filters (`actor_trace.rs:424`, `TERRAIN_HANDLING`, `SOURCE_FILTERS`)

Combining `NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md` (PR `#946`, section 3) and
[NATIVE_FLOOR_TRACE_FLAGS.md](NATIVE_FLOOR_TRACE_FLAGS.md) (sections 3 and 4), all native filtering rules are now
read (`UNVERIFIED` in game):

1. **`TERRAIN_HANDLING`:** `Engine.Terrain.ShouldTrace` tests **only** the terrain trace bit (`8192`). When bit `8192`
   is clear, a terrain primitive is skipped (miss); when bit `8192` is set and the swept box meets its bounds, testing
   the terrain heightfield itself is an unported collision-geometry layer (**`NotPorted`**).
2. **`SOURCE_FILTERS`:**
   - **Bidirectional `Owner`-chain exclusion** ([NATIVE_FLOOR_TRACE_FLAGS.md](NATIVE_FLOOR_TRACE_FLAGS.md) section 4):
     skip any candidate primitive whose owner equals the trace source actor, lies on the source actor's `Owner` chain,
     or has the source actor on its own `Owner` chain.
   - **`Volume` / `BlockingVolume` / `PhysicsVolume` `bPawnsOnly`** (PR `#946` section 3): when `bPawnsOnly` is set,
     the volume is tested only when the trace source actor is an `Engine.Pawn` subclass (and `Volume` skips
     `Projectile` sources when `bBlockProjectiles` is clear).
   - **Per-class `ShouldTrace` and `IsBlockedBy`** ([NATIVE_FLOOR_TRACE_FLAGS.md](NATIVE_FLOOR_TRACE_FLAGS.md)
     section 3): `Actor`, `Pawn`, and `WillowPawn` filter rules (including `bIgnoreAllTraces`, `bWorldGeometry`,
     `BlockActors`, `bBlockActors`, `BlockZeroExtent` / `BlockNonZeroExtent`, and `WillowPawn`'s `MeshComponent` /
     `CylinderComponent` bit checks) can be evaluated to prove additional misses.
   - **Remaining boundary:** once a primitive passes the read filters and its bounds meet the swept box, deciding
     whether the segment actually intersects the primitive's geometry (cylinder, static mesh, skeletal mesh, terrain
     heightfield, or octree admission / unported exotic subclass `ShouldTrace` or `IsBlockedBy` overrides) is a
     **host collision-geometry / unported-override boundary (`NotPorted`)**, not `NotRead`.

### 3.5 Host residency, stand-in, and collision-service boundaries (`actor_trace.rs:138, 294, 333, 383, 416`)

Matching `NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md` (PR `#946`):

1. **`resident` (`actor_trace.rs:138`, T1):** the binary operates strictly on resident `Engine.Actor` and
   `Engine.PrimitiveComponent` objects and never lazy-loads from disk -> **`NotPorted`**.
2. **`BAD_QUERY` (`actor_trace.rs:294`):** neither `Engine.Actor.Trace` nor the world line-check passes check for NaN,
   infinity, or negative extents; refusing degenerate queries is a host safety boundary -> **`NotPorted`**.
3. **`LEVEL_SWEEP` (`actor_trace.rs:333`):** `SpawnCollision` returning unsupported is a host collision-service
   capability boundary -> **`NotPorted`**.
4. **`STAND_IN_PART` (`actor_trace.rs:383`):** real component classes always have complete super chains ->
   **`NotPorted`**.
5. **`BAD_BOUNDS` (`actor_trace.rs:416`):** engine octree bounds are engine-computed and tested with raw float
   comparisons; refusing unsound service bounds is a host collision-service boundary -> **`NotPorted`**.

---

## 4. Existing unit tests affected

When separate clean-room implementer lanes apply sections 2 and 3, the following existing test files contain
`NotRead` assertions that will need to be updated to match the implemented behaviours and `NotPorted` reclassifications:

- `crates/ow-combat/src/phaselock_target_tests.rs` (lines 193–488): `UNSUPPORTED_ALIVE_CLASS`,
  `DRIVEN_VEHICLE_AUTO_AIM` (including the corrected `bHidden`/`bAutoAimTarget`-before-`DrivenVehicle` precedence),
  `CLOAK_PARENT_CYCLE`, `CLOAK_MISSING_FIELD`, `LOS_SOCKET_LOOKUP` (including the new `SkeletalMesh == None` fallback),
  plus new positive tests for `WillowProjectile`, `WillowInteractiveObject`, `WillowVehicle` / `WillowWeaponPawn`, and
  `Mesh.SkeletalMesh == None`.
- `crates/ow-world/src/world/actor_trace_tests.rs` (lines 352–920): `LEVEL_HIT`, `LEVEL_SWEEP`, `SOURCE_FILTERS`,
  `TERRAIN_HANDLING`, T1 residency, T2 options, T3 trace source virtual (`Controller` -> `Pawn`, all other `Actor`s ->
  `this`), `BAD_QUERY`, `BAD_BOUNDS`, and `STAND_IN_PART`.

## 5. Live checks that would confirm these rules (`bl-sdk`, none run — no session granted)

1. Put an AI pawn inside a `WillowVehicle` passenger seat vs a `WillowWeaponPawn` turret seat and query
   `ITargetable.IsAutoAimTarget()` with `bHidden` toggled and `DisplayHealthBarForPassenger` / `IsAttachedRiderSeat`
   inspected: confirm `bHidden`/`bAutoAimTarget` short-circuit before `DrivenVehicle` and match both seat flags.
2. Call `GetTargetableLocation()` on a live `WillowPawn` with a mesh defining `"SnapZoom"` vs one without
   `"SnapZoom"` (or with `SkeletalMesh == None`): confirm `"SnapZoom"` world position vs `Location + (0, 0, BaseEyeHeight)`.
3. Call `Trace(...)` on a `WillowPlayerController` possessing a pawn vs an unpossessed controller vs a
   `DeployableTurretActor`: confirm the possessed controller ignores its pawn's collision while the other two trace as
   themselves, and confirm a BSP floor hit returns `WorldInfo`.
4. Call `Trace(...)` with a `TraceHitInfo` out variable into empty air: confirm `Item == -1`, `LevelIndex == -1`,
   `Material == None`, `HitComponent == None`, `BoneName == None`, and `PhysMaterial` equals the engine's
   `DefaultPhysMaterial`.
