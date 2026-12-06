# Phaselock targeting and `Engine.Actor.Trace`: recorded unread stops (2026-12-05)

AI-assisted (Antigravity). Analyst-only clean-room documentation lane (`ANALYST-PHASELOCK-TARGET-AND-ACTOR-TRACE-GAPS`,
branch `docs/native-phaselock-target-and-actor-trace-gaps`, decision `2026-12-05-78`). No runtime code is edited here;
separate clean-room implementer lanes apply these behavioral contracts to `crates/ow-combat/src/phaselock_target.rs`
and `crates/ow-world/src/world/actor_trace.rs`. Everything here is written in our own words with no decompiler output,
pseudo-code, addresses, offsets, vtable indices, or listing structure. Every native rule below is drawn from local
executable inspection and cooked package metadata and is **UNVERIFIED** in the running game (no live `bl-sdk` session
was run).

**Sources:**
- local read-only Ghidra analysis and class-table scans of `Borderlands2.exe` (under the machine lock; raw output stays
  under ignored `local/analysis/phaselock_trace_gaps/`);
- cooked package layouts via `tools/ghidra/class_layout.py` for script property names (`WillowVehicle`,
  `WillowWeaponPawn`, `VehicleClassDefinition`, `WillowVehicleSeatDefinition`, `WillowProjectile`,
  `WillowInteractiveObject`, `InteractiveObjectDefinition`);
- prior landed clean-room verification records:
  [NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md](NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md),
  [NATIVE_ACTOR_TRACE.md](NATIVE_ACTOR_TRACE.md), and [NATIVE_FLOOR_TRACE_FLAGS.md](NATIVE_FLOOR_TRACE_FLAGS.md).

---

## 1. Inventory of the 19 recorded runtime `NotRead` stops

### 1.1 `crates/ow-combat/src/phaselock_target.rs` (10 of 10)

| # | Site in `phaselock_target.rs` | Previous stop | Disposition in Off mode |
|---|---|---|---|
| 1 | `phaselock_target.rs:258` (`is_alive_and_well`) | `UNSUPPORTED_ALIVE_CLASS` | **`NotPorted`** — `Pawn.IsAliveAndWell` is declared exclusively on `Engine.Pawn`; non-`Pawn` / stand-in receiver is a host class-chain boundary (section 2.1) |
| 2 | `phaselock_target.rs:271` (`cloak_prop`) | `CLOAK_MISSING_FIELD` | **`NotPorted`** — real `WillowAIPawn` and `BodyClassDefinition` always declare cloak fields; missing fields occur only on incomplete synthetic/stand-in schemas (section 2.4) |
| 3 | `phaselock_target.rs:316` (`is_auto_aim_target`) | `UNSUPPORTED_TARGET_CLASS` | **Implement** `WillowProjectile` and `WillowInteractiveObject` (plus `Vehicle` family); classes outside the three `ITargetable` families -> **`NotPorted`** (section 2.2) |
| 4 | `phaselock_target.rs:320` (`is_auto_aim_target`) | `DRIVEN_VEHICLE_AUTO_AIM` | **Implement directly** — check `bHidden`/`bAutoAimTarget` BEFORE `DrivenVehicle`, then run the exact `Vehicle` rules across all 9 vehicle classes (section 2.3) |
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
| 3 | `actor_trace.rs:269` (`preflight`) | T3 unread trace source rule outside `WillowAIPawn` or on `NATIVE_DESCENDANTS` | **Implement across all 322 `Engine.Actor` classes** — the controller-lookup hook substitutes `Pawn` when non-null on `Engine.Controller` classes, and every other `Engine.Actor` traces as itself; non-`Actor` stand-in -> **`NotPorted`** (section 3.2) |
| 4 | `actor_trace.rs:294` (`preflight`) | `BAD_QUERY` (non-finite endpoint/extent or negative extent) | **`NotPorted`** — binary has no NaN/infinity/negative-extent check; refusing degenerate queries is a host safety boundary (section 3.5) |
| 5 | `actor_trace.rs:333` (`answer`) | `LEVEL_SWEEP` (unsupported level sweep) | **`NotPorted`** — host collision-service capability boundary (section 3.5) |
| 6 | `actor_trace.rs:334` (`answer`) | `LEVEL_HIT` (actor returned for a BSP hit) | **Implement** `WorldInfo` return + `HitLocation`/`HitNormal` write when all actors on shortened segment are provably clear; missing `WorldInfo` or competing actor hit requiring primitive sweep -> **`NotPorted`** (section 3.3) |
| 7 | `actor_trace.rs:383` (`answer`) | `STAND_IN_PART` (uncertain stand-in component class) | **`NotPorted`** — host stand-in class-chain boundary (section 3.5) |
| 8 | `actor_trace.rs:416` (`answer`) | `BAD_BOUNDS` (primitive bounds not finite and ordered) | **`NotPorted`** — host collision-service soundness boundary (section 3.5) |
| 9 | `actor_trace.rs:424` (`answer`) | T7 `TERRAIN_HANDLING` or `SOURCE_FILTERS` | **Implement** `Terrain` trace-bit (`8192`), bidirectional `Owner`-chain exclusion, `Volume.bPawnsOnly` source-is-`Pawn`, and read `Actor`/`Pawn` filters where they prove a miss; exact primitive geometry sweep / octree admission / unported subclass overrides -> **`NotPorted`** (section 3.4) |

---

## 2. Phaselock targeting (`crates/ow-combat/src/phaselock_target.rs`)

### 2.1 `Pawn.IsAliveAndWell` (`phaselock_target.rs:258`, `UNSUPPORTED_ALIVE_CLASS`, UNVERIFIED)

- **Inputs:** receiver actor.
- **Observable results:** `Engine.Pawn.IsAliveAndWell` is declared exclusively on `Engine.Pawn` and inherited unchanged
  across `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`, and `WillowAIPawn` (as recorded in
  [NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md](NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md) section 3.1). No class
  outside `Engine.Pawn` implements it.
- **Side effects and Off boundary:** none; encountering a receiver whose class chain does not reach `Engine.Pawn` is a
  host stand-in or caller boundary, so `phaselock_target.rs:258` reclassifies from `NotRead` to **`NotPorted`**.

### 2.2 Exhaustive census of all `ITargetable` classes (`phaselock_target.rs:316, 337, 397, 426, 449`, UNVERIFIED)

An exhaustive scan of every `ITargetable` interface table in `Borderlands2.exe` (all 47 interface tables sharing the
`ITargetable` LOS-aim-point forwarding contract) shows that **every `ITargetable` actor in the game belongs to one of
three families**, and on every `ITargetable` class the LOS aim point delegates straight to `GetTargetableLocation`.

- **Inputs:** receiver implementing `ITargetable` and query parameters (`bIgnoreCloak` for `IsTargetable`).
- **Observable results by actor family:**
  - **`Engine.Pawn` subtree** (`Pawn`, `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`, `WillowAIPawn`,
    `WillowAICranePawn`, `DeployableTurretActor`, and the `Vehicle` subtree):
    - **`Vehicle` / `SVehicle` (non-Willow vehicles):** inherit `Pawn`'s `ITargetable` contracts (`IsAutoAimTarget`
      checks `bAutoAimTarget` and `DrivenVehicle`; `IsTargetable` checks `!bDeleteMe && !bIsDead` with injured fallback;
      `AutoAimCenter` / `AutoAimRadius` use `Mesh.Bounds` or `Actor.Location` / `0.0`; `LosAimPoint` returns
      `Actor.Location + (0, 0, BaseEyeHeight)`).
    - **`WillowVehicleBase` / `WillowWeaponPawn`:** `IsTargetable(bIgnoreCloak)` returns `Driver != None`; the
      remaining four queries follow `Pawn`.
    - **`WillowVehicle`** (and its four native subclasses: `WillowVehicle_ChopperVehicle`,
      `WillowVehicle_FlyingVehicle`, `WillowVehicle_Tank`, `WillowVehicle_WheeledVehicle`):
      - `IsAutoAimTarget`: returns `false` if a vehicle stealth/occupancy visibility gate fires; otherwise matches
        `Engine.Pawn.IsAutoAimTarget`.
      - `IsTargetable(bIgnoreCloak)`: returns `true` iff any `Seats` entry has a non-null `SeatPawn` that satisfies
        `Driver != None` (when `SeatPawn == self`) or `SeatPawn.IsTargetable(bIgnoreCloak)` (otherwise); else `false`.
      - `AutoAimCenter` and `AutoAimRadius`: match `Pawn` (`Mesh.Bounds.Origin` / `Mesh.Bounds.SphereRadius`, or
        `Actor.Location` / `0.0`).
      - `LosAimPoint` / `GetTargetableLocation`: when `Mesh != None` and `VehicleDef != None`, resolves
        `VehicleDef.TargetableSocket` in world space on `Mesh`; on failure or missing mesh/def, falls back to
        `Actor.Location + (0, 0, BaseEyeHeight)`.
  - **`WillowGame.WillowProjectile`** (including `WillowServerSideProjectile` — 2 classes, outside `Pawn`):
    - `IsAutoAimTarget`: returns `bAutoAimTarget`.
    - `IsTargetable(bIgnoreCloak)`: unconditionally returns **`true`**.
    - `AutoAimCenter`, `GetTargetableLocation`, and `LosAimPoint`: all return **`Actor.Location`**.
    - `AutoAimRadius`: returns `MyMeshClone.Bounds.SphereRadius` when `MyMeshClone != None`, else **`0.0`**.
  - **`WillowGame.WillowInteractiveObject`** (and its 12 native subclasses — 13 classes, outside `Pawn`):
    - `IsAutoAimTarget`: unconditionally returns **`true`**.
    - `IsTargetable(bIgnoreCloak)`: unconditionally returns **`true`**.
    - `AutoAimCenter`, `GetTargetableLocation`, and `LosAimPoint`: when its interactive-object definition is null,
      returns `Actor.Location`; otherwise resolves `Definition.TargetableSocket` on its mesh, falling back on miss to
      `Actor.Location` (if `Definition.TargetableOffset` is zero) or `Actor.Location + Rotate(Actor.Rotation,
      Definition.TargetableOffset)`.
    - `AutoAimRadius`: returns the enclosing bounding-sphere radius combining `ObjectMesh.Bounds` (when non-null) and
      the `Bounds` of every `PrimitiveComponent` entry in its attached-mesh array (or `0.0` when none).
- **Side effects and Off contract (`phaselock_target.rs:316, 337, 397, 426, 449`):**
  - Read-only queries (zero state mutations).
  - Implement `WillowProjectile`, `WillowInteractiveObject` (unported socket bone evaluation or staged multi-component
    sphere merging -> `NotPorted`), and the `Vehicle` / `WillowVehicleBase` / `WillowVehicle` rules (unported
    `WillowVehicle` visibility flags or socket bone evaluation -> `NotPorted`).
  - Refuse any object outside those three `ITargetable` families (including stand-in classes whose super chain does not
    reach `Pawn`, `WillowProjectile`, or `WillowInteractiveObject`) with **`NotPorted`**, not `NotRead`.

### 2.3 `DrivenVehicle` auto-aim check (`phaselock_target.rs:320`, `DRIVEN_VEHICLE_AUTO_AIM`, UNVERIFIED)

Exhaustive inspection of `Engine.Pawn.IsAutoAimTarget`, `WillowGame.WillowAIPawn.IsAutoAimTarget`, and all 9
`Vehicle`-derived classes establishes both short-circuit precedence and every vehicle override:

- **Inputs:** receiver pawn (`bAutoAimTarget`, `bHidden` on `WillowAIPawn` family, `DrivenVehicle`), and when
  `DrivenVehicle` is non-null: `DrivenVehicle`'s class, `Driver`, `VehicleDef`, `MyVehicle`, `MySeatIndex`,
  `SeatIndexReceived`, `Seats`, and `SeatDefinition` (`IsAttachedRiderSeat`, `DisplayHealthBarForPassenger`).
- **Observable results:**
  - **Short-circuit precedence (correcting review r1 of `#842`):**
    - On `WillowAIPawn`, `WillowAICranePawn`, and `DeployableTurretActor`: returns `false` whenever `bHidden` is true
      OR `bAutoAimTarget` is false, without inspecting `DrivenVehicle`.
    - On `Pawn`, `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`, `Vehicle`, and `WillowVehicleBase`: returns `false`
      whenever `bAutoAimTarget` is false, without inspecting `DrivenVehicle`.
  - **When `DrivenVehicle` is non-null after the pawn flags pass:**
    - **Non-AI pawns (attached-rider check across all 9 vehicle classes):**
      - `WillowWeaponPawn`: returns `true` iff `SeatIndexReceived` is true, `MyVehicle != None`,
        `MyVehicle.VehicleDef != None`, `0 <= MySeatIndex < MyVehicle.VehicleDef.Seats.Length`,
        `MyVehicle.VehicleDef.Seats[MySeatIndex].SeatDefinition != None`, and `SeatDefinition.IsAttachedRiderSeat` is
        true; else `false`.
      - All other 8 vehicle classes (`Vehicle`, `SVehicle`, `WillowVehicleBase`, `WillowVehicle`, and the four
        `WillowVehicle` subclasses): always returns **`false`**.
    - **`WillowAIPawn` family (AI passenger health-bar / auto-aim check across all 9 vehicle classes):**
      - `Vehicle`, `SVehicle`, and `WillowVehicleBase`: always returns **`false`**.
      - `WillowVehicle` (and its four subclasses): returns `true` iff `Driver != None`, `VehicleDef != None`,
        `VehicleDef.Seats.Length > 0`, `VehicleDef.Seats[0].SeatDefinition != None`, and
        `SeatDefinition.DisplayHealthBarForPassenger` is true; else `false`.
      - `WillowWeaponPawn`: returns `true` iff `Driver != None`, `MyVehicle != None`, `MyVehicle.VehicleDef != None`,
        some index `i` in `MyVehicle.Seats` satisfies `MyVehicle.Seats[i].SeatPawn == self` with
        `i < MyVehicle.VehicleDef.Seats.Length`, `MyVehicle.VehicleDef.Seats[i].SeatDefinition != None`, and
        `SeatDefinition.DisplayHealthBarForPassenger` is true; else `false`.
- **Side effects and observable ordering constraints (`phaselock_target.rs:320`):**
  - Read-only; `bHidden` (on `WillowAIPawn`) and `bAutoAimTarget` (on all pawns) must be evaluated before reading
    `DrivenVehicle`, so a hidden or non-auto-aim pawn returns `false` even if `DrivenVehicle` is unresident or invalid.
  - If `DrivenVehicle`, `MyVehicle`, `VehicleDef`, or `SeatDefinition` is unresident or a stand-in missing its class
    chain when reached, refuse with **`NotPorted`**, not `NotRead`.

### 2.4 Cloak missing fields and parent-body cycles (`phaselock_target.rs:271, 354`, UNVERIFIED)

- **`CLOAK_MISSING_FIELD` (`phaselock_target.rs:271`):** real `WillowAIPawn` classes always declare `bCloaked` and
  `BodyClass`, and `BodyClassDefinition` always declares `bCloakUseParentData`, `AnimationParentBody`, and `CloakStyle`.
  Missing fields occur only on incomplete synthetic fixtures or host stand-in schemas -> reclassify from `NotRead` to
  **`NotPorted`**.
- **`CLOAK_PARENT_CYCLE` (`phaselock_target.rs:354`):** `WillowGame.BodyClassDefinition.GetCloakBody` follows
  `AnimationParentBody` while `bCloakUseParentData` is true and `AnimationParentBody` is non-null with **no cycle
  detection** and no depth cap in the executable (cyclic data would hang the game). Keeping a visited set / 256-step
  bound is a host safety boundary -> reclassify from `NotRead` to **`NotPorted`**.

### 2.5 `WillowPawn` LOS aim point socket lookup (`phaselock_target.rs:455`, `LOS_SOCKET_LOOKUP`, UNVERIFIED)

- **Inputs:** `WillowPawn` (including `WillowPlayerPawn` and `WillowAIPawn`) with `Mesh`, `Mesh.SkeletalMesh`,
  `BodyClass`, `Actor.Location`, `BaseEyeHeight`, and the cached socket name **`"SnapZoom"`**.
- **Observable results:**
  - When both `Mesh` and `BodyClass` are non-null, `WillowGame.WillowPawn.GetTargetableLocation` queries
    `Mesh.GetSocketWorldLocationAndRotation("SnapZoom", ...)` in world space (transform space `0`).
  - Whenever `Mesh.SkeletalMesh == None`, `GetSocketWorldLocationAndRotation` immediately returns `false` with zero
    output writes.
  - Whenever `GetSocketWorldLocationAndRotation` returns `true` (a matching `"SnapZoom"` socket or socket alias exists
    on `Mesh.SkeletalMesh` and its bone transform resolves), returns that world-space socket position.
  - Whenever `Mesh` or `BodyClass` is null, or `GetSocketWorldLocationAndRotation` returns `false` (including
    `Mesh.SkeletalMesh == None`, no `"SnapZoom"` socket, or absent bone), falls back to
    **`Actor.Location + (0, 0, BaseEyeHeight)`**.
- **Side effects and Off contract (`phaselock_target.rs:455`):**
  - Read-only.
  - When both `Mesh` and `BodyClass` are non-null: if `Mesh.SkeletalMesh == None`, fall back directly to
    `Actor.Location + (0, 0, BaseEyeHeight)` with zero refusal; if `Mesh.SkeletalMesh != None`, refuse with
    **`NotPorted`** (skeletal-mesh socket table and evaluated world-space bone transform layer not ported).

---

## 3. `Engine.Actor.Trace` (`crates/ow-world/src/world/actor_trace.rs`)

### 3.1 T2 options: `HitInfo`, `bTraceBulletListeners`, `BulletListenerSource`, and `ExtraTraceFlags` (`actor_trace.rs:127`, UNVERIFIED)

- **Inputs:** `bTraceActors`, `ExtraTraceFlags`, `bTraceBulletListeners`, `BulletListenerSource`, and optional
  `TraceHitInfo` out parameter (`HitInfo`).
- **Observable results:**
  - **World trace flag mapping from `bTraceActors` and `ExtraTraceFlags`:**
    - Base flags when `bTraceActors` is false: `MOVERS | LEVEL_BSP | WORLD_GEOMETRY | TERRAIN` (`8326`).
    - Base flags when `bTraceActors` is true:
      `PAWNS | MOVERS | LEVEL_BSP | VOLUMES | OTHER_ACTORS | PROJ_TARGETS | WORLD_GEOMETRY | TERRAIN` (`8383`), except
      when `ExtraTraceFlags` bit `8` is set, which replaces `PROJ_TARGETS` (`32`) with `BLOCKING_ONLY` (`64`), giving
      `8415`.
    - Additional `ExtraTraceFlags` bits mapped into the world trace flag word (all other bits are **completely ignored**):
      - bit `1` -> sets `TRACE_ComplexCollision` (`131072`);
      - bit `2` -> sets `TRACE_PhysicsVolumes` (`32768`);
      - bit `4` -> clears `MOVERS` (`2`) if set;
      - bit `8192` -> sets `67108864` (used by `WillowPawn` to skip non-`BulletListener` `CylinderComponent`s,
        [NATIVE_FLOOR_TRACE_FLAGS.md](NATIVE_FLOOR_TRACE_FLAGS.md) section 3);
      - bit `16384` -> sets `33554432`;
      - bit `32768` -> sets `536870912`;
      - bit `65536` -> sets `268435456`;
      - bit `131072` -> sets `1073741824` (the `BulletListener` trace bit) and enables post-trace bullet-listener
        notification;
      - bit `262144` -> sets `8388608`;
      - bit `524288` -> sets `4194304`;
      - bit `1048576` -> sets `16777216`.
  - **`bTraceBulletListeners` and `BulletListenerSource`:**
    - When `bTraceBulletListeners` is false AND `ExtraTraceFlags` bit `131072` is clear, `BulletListenerSource` is never
      read and has zero effect (exact no-op).
    - When either is set, collected bullet-listener hits with fraction `<= Hit.Time` (or all hits when `Hit.Time == 1.0`)
      dispatch their script notification event passing `BulletListenerSource` (if non-null) or the hit record's own
      source actor.
  - **`HitInfo` (`TraceHitInfo` out parameter):**
    - Supplying `HitInfo` adds `TRACE_Material` (`2048`) to the world flag word (surface material lookup only; does not
      alter which BSP polygons or actors are hit).
    - On return, whenever `HitInfo` was supplied, all six fields are unconditionally written:
      - `PhysMaterial`: resolved hit physical material, falling back on a miss (`Component`, `PhysMaterial`, and
        `Material` all `None`) to the engine's **`DefaultPhysMaterial`**;
      - `Material`: base material of `Hit.Material` when non-null, else `None` (`None` on a miss);
      - `Item`: `Hit.Item` (`-1` on a miss);
      - `LevelIndex`: `Hit.LevelIndex` (`-1` on a miss);
      - `BoneName`: `Hit.BoneName` (`None` on a miss);
      - `HitComponent`: `Hit.Component` (`None` on a miss).
- **Side effects and Off contract (`actor_trace.rs:127`):**
  - Ignore unmapped `ExtraTraceFlags` bits and treat `BulletListenerSource` as a no-op when `bTraceBulletListeners` is
    false and bit `131072` is clear.
  - Implement `ExtraTraceFlags` bit `4` (clear `MOVERS`) and bit `8` directly; for other mapped `ExtraTraceFlags` bits
    or active bullet-listener dispatch (`bTraceBulletListeners` or bit `131072`) whose collision/listener layers are not
    ported, refuse with **`NotPorted`**, not `NotRead`.
  - For `HitInfo`: on a miss, write the exact miss values when `DefaultPhysMaterial` is available, or refuse with
    **`NotPorted`** when `DefaultPhysMaterial` / `HitInfo` material resolution is absent from the host.

### 3.2 T3: Trace source lookup across all 322 `Engine.Actor` classes (`actor_trace.rs:269`, UNVERIFIED)

- **Inputs:** receiver actor (and its `Pawn` field when it is an `Engine.Controller` subclass).
- **Observable results (exhaustive 322-class `Engine.Actor` census):**
  - **10 of 322 `Engine.Actor` classes** (`Engine.Controller` and all 9 of its native subclasses, including
    `PlayerController`, `AIController`, `WillowPlayerController`, `GearboxMind`, and `WillowMind`): the trace source
    actor is **`Pawn` when `Pawn != None`, else the receiver itself**.
  - **312 of 322 `Engine.Actor` classes** (every non-`Controller` actor, including `Actor`, `Pawn`, `GearboxPawn`,
    `WillowPawn`, `WillowPlayerPawn`, `WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor`, `WillowVehicle`,
    `WillowInteractiveObject`, and `WillowProjectile`): the trace source actor is the **receiver itself**.
- **Side effects and Off contract (`actor_trace.rs:269`):**
  - Remove the narrow `WillowAIPawn` / `NATIVE_DESCENDANTS` allowlist completely.
  - For any receiver whose class chain reaches `Engine.Actor`, apply the `Controller.Pawn`-else-receiver rule; refuse
    non-`Actor` stand-ins or an unresident `Controller.Pawn` with **`NotPorted`**, not `NotRead`.

### 3.3 T6: Level BSP hit identity and shortening (`actor_trace.rs:334`, `LEVEL_HIT`, UNVERIFIED)

- **Inputs:** trace segment `(Start, End)`, level BSP hit (`t_bsp`, `HitLocation`, `HitNormal`), candidate actor hits,
  and the world's `Engine.WorldInfo` singleton.
- **Observable results:**
  - A level BSP hit records `Hit.Actor = WorldInfo`, `HitLocation`, and `HitNormal`, and shortens the actor-octree
    trace endpoint to `Start + (End - Start) * scale`, where
    `scale = min(1.0, ((|HitLocation - Start| + 5.0) * t_bsp) / (|HitLocation - Start| + 0.0001))`.
  - Actor hits collected along the shortened segment scale their `Time` by `scale` and sort against the BSP hit by
    `(Time ascending, bStartPenetrating true before false)`.
  - The earliest hit wins; when the BSP hit wins, `Engine.Actor.Trace` writes `HitLocation` and `HitNormal` to its out
    parameters and returns **`WorldInfo`**.
- **Side effects and Off contract (`actor_trace.rs:334`):**
  - On a level BSP hit from `SpawnCollision`, shorten the actor sweep using the exact `scale` formula above.
  - If every candidate actor is provably clear of the shortened segment and `WorldInfo` is resident, write
    `HitLocation` and `HitNormal` and return **`WorldInfo`** (handling `HitInfo` per section 3.1).
  - If `WorldInfo` is absent in the host, or a candidate actor meets the shortened segment (requiring primitive
    geometry intersection to decide whether it beats the BSP hit), refuse with **`NotPorted`**, not `NotRead`.

### 3.4 T7: Terrain handling and source-aware owner filters (`actor_trace.rs:424`, `TERRAIN_HANDLING`, `SOURCE_FILTERS`, UNVERIFIED)

- **Inputs:** resolved trace source actor, trace flag word, and candidate primitives (`Terrain`, `Volume` /
  `BlockingVolume` / `PhysicsVolume`, `Actor` / `Pawn` / `WillowPawn` components).
- **Observable results:**
  - **`Terrain` (`TERRAIN_HANDLING`):** `Engine.Terrain.ShouldTrace` tests **only** the terrain trace bit (`8192`).
    When bit `8192` is clear, terrain primitives are skipped (miss); when bit `8192` is set and the swept box meets a
    terrain primitive's bounds, testing the terrain heightfield itself is an unported collision-geometry layer
    (**`NotPorted`**).
  - **Source-aware filters (`SOURCE_FILTERS`):**
    - **Bidirectional `Owner`-chain exclusion** ([NATIVE_FLOOR_TRACE_FLAGS.md](NATIVE_FLOOR_TRACE_FLAGS.md) section 4):
      any primitive whose owner equals the trace source actor, lies on the source actor's `Owner` chain, or has the
      source actor on its own `Owner` chain is skipped.
    - **`Volume` / `BlockingVolume` / `PhysicsVolume` `bPawnsOnly`:** when `bPawnsOnly` is set, the volume is tested
      only when the trace source actor is an `Engine.Pawn` subclass (and `Volume` skips `Projectile` sources when
      `bBlockProjectiles` is clear).
    - **Per-class `ShouldTrace` and `IsBlockedBy`** ([NATIVE_FLOOR_TRACE_FLAGS.md](NATIVE_FLOOR_TRACE_FLAGS.md)
      section 3): `Actor`, `Pawn`, and `WillowPawn` filter rules (`bIgnoreAllTraces`, `bWorldGeometry`, `BlockActors`,
      `bBlockActors`, `BlockZeroExtent` / `BlockNonZeroExtent`, and `WillowPawn`'s `MeshComponent` /
      `CylinderComponent` bit checks) prove additional misses.
- **Side effects and Off boundary (`actor_trace.rs:424`):**
  - Read-only filtering. Once a primitive passes the read filters and its bounds meet the swept box, primitive geometry
    intersection (cylinder, static mesh, skeletal mesh, terrain heightfield, octree admission, or unported exotic
    subclass `ShouldTrace` / `IsBlockedBy` overrides) is a **`NotPorted`** collision-geometry boundary, not `NotRead`.

### 3.5 Host residency, stand-in, and collision-service boundaries (`actor_trace.rs:138, 294, 333, 383, 416`, UNVERIFIED)

- **`resident` (`actor_trace.rs:138`, T1):** the executable operates strictly on resident `Engine.Actor` and
  `Engine.PrimitiveComponent` objects and never lazy-loads from disk -> **`NotPorted`**.
- **`BAD_QUERY` (`actor_trace.rs:294`):** neither `Engine.Actor.Trace` nor the world line-check passes check for NaN,
  infinity, or negative extents; refusing degenerate queries is a host safety boundary -> **`NotPorted`**.
- **`LEVEL_SWEEP` (`actor_trace.rs:333`):** `SpawnCollision` returning unsupported is a host collision-service
  capability boundary -> **`NotPorted`**.
- **`STAND_IN_PART` (`actor_trace.rs:383`):** real component classes always have complete super chains ->
  **`NotPorted`**.
- **`BAD_BOUNDS` (`actor_trace.rs:416`):** engine octree bounds are engine-computed and tested with raw float
  comparisons; refusing unsound service bounds is a host collision-service boundary -> **`NotPorted`**.

---

## 4. Existing unit tests affected

When separate clean-room implementer lanes apply sections 2 and 3, the following existing test files contain
`NotRead` assertions that will need to be updated to match the implemented behaviors and `NotPorted` reclassifications:

- `crates/ow-combat/src/phaselock_target_tests.rs` (lines 193–488): `UNSUPPORTED_ALIVE_CLASS`,
  `DRIVEN_VEHICLE_AUTO_AIM` (including the corrected `bHidden`/`bAutoAimTarget`-before-`DrivenVehicle` precedence),
  `CLOAK_PARENT_CYCLE`, `CLOAK_MISSING_FIELD`, `LOS_SOCKET_LOOKUP` (including the `SkeletalMesh == None` fallback),
  plus new positive tests for `WillowProjectile`, `WillowInteractiveObject`, `WillowVehicle` / `WillowWeaponPawn`, and
  `Mesh.SkeletalMesh == None`.
- `crates/ow-world/src/world/actor_trace_tests.rs` (lines 352–920): `LEVEL_HIT`, `LEVEL_SWEEP`, `SOURCE_FILTERS`,
  `TERRAIN_HANDLING`, T1 residency, T2 options, T3 trace source rule (`Controller` -> `Pawn`, all other `Actor`s ->
  the receiver itself), `BAD_QUERY`, `BAD_BOUNDS`, and `STAND_IN_PART`.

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
