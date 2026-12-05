## 2026-12-05: Native rules addressing the 19 recorded NotRead stops in phaselock_target.rs and actor_trace.rs

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-PHASELOCK-TARGET-AND-ACTOR-TRACE-GAPS`, branch
`docs/native-phaselock-target-and-actor-trace-gaps`); no runtime code is edited here, and separate clean-room lanes
implement these contracts from
[NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md](../../verification/NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md).
Every native rule is **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Record clean-room native rules and host-boundary classifications addressing the **19** recorded runtime `NotRead` stops
across `crates/ow-combat/src/phaselock_target.rs` (**10 of 10**) and
`crates/ow-world/src/world/actor_trace.rs` (**9 of 9**):

1. **`crates/ow-combat/src/phaselock_target.rs` (10 of 10):**
   - **`DRIVEN_VEHICLE_AUTO_AIM` (`phaselock_target.rs:320`):** both `Engine.Pawn.IsAutoAimTarget` and
     `WillowGame.WillowAIPawn.IsAutoAimTarget` check `bAutoAimTarget` (and `!bHidden` on `WillowAIPawn`) **before**
     checking `DrivenVehicle`. Across all 9 `Vehicle` subclasses in the binary, non-AI pawns invoke the
     `IsAttachedRiderSeat` check (`false` on 8 vehicle classes; checks `SeatIndexReceived` +
     `MyVehicle.VehicleDef.Seats[MySeatIndex]` on `WillowWeaponPawn`), while `WillowAIPawn` invokes the
     `DisplayHealthBarForPassenger` check (`false` on `Vehicle`/`SVehicle`/`WillowVehicleBase`; checks
     `Driver != None` + `Seats[0]` on `WillowVehicle` subclasses; matches `MyVehicle.Seats[i].SeatPawn == self` on
     `WillowWeaponPawn`). Implement directly; unresident/stand-in vehicle objects -> `NotPorted`.
   - **`LOS_SOCKET_LOOKUP` (`phaselock_target.rs:455`):** `WillowGame.WillowPawn.GetTargetableLocation` queries
     `Mesh.GetSocketWorldLocationAndRotation("SnapZoom", ...)`. When `Mesh.SkeletalMesh == None`, that call immediately
     returns false and falls back to `Actor.Location + (0, 0, BaseEyeHeight)`. Implement the `SkeletalMesh == None`
     fallback directly; when `SkeletalMesh != None`, refuse with `NotPorted` (skeletal-mesh socket & bone-transform
     layer absent).
   - **`UNSUPPORTED_TARGET_CLASS` (`phaselock_target.rs:316, 337, 397, 426, 449` — 5 sites):** exhaustive scan of all
     47 `ITargetable` interface tables confirms exactly three actor families implement `ITargetable`: `Engine.Pawn`
     (including `Vehicle`/`WillowVehicleBase`/`WillowVehicle`/`WillowWeaponPawn`), `WillowProjectile` (2 classes), and
     `WillowInteractiveObject` (13 classes). Implement `WillowProjectile`, `WillowInteractiveObject`, and `WillowVehicle`
     rules (with unported socket/visibility/sphere-merge details -> `NotPorted`); reclassify classes outside those
     three families to `NotPorted`.
   - **`UNSUPPORTED_ALIVE_CLASS` (`phaselock_target.rs:258`), `CLOAK_MISSING_FIELD` (`phaselock_target.rs:271`), and
     `CLOAK_PARENT_CYCLE` (`phaselock_target.rs:354`):** `IsAliveAndWell` exists only on `Engine.Pawn`, real classes
     always carry cloak fields, and `WillowGame.BodyClassDefinition.GetCloakBody` has no cycle guard in the binary
     (unbounded loop). Reclassify all three to `NotPorted`.
2. **`crates/ow-world/src/world/actor_trace.rs` (9 of 9):**
   - **T3 trace source lookup (`actor_trace.rs:269`):** exhaustive scan of all 322 `Engine.Actor` classes shows the
     receiver controller-lookup hook substitutes `Pawn` when non-null on the 10 `Engine.Controller` classes and traces
     as the receiver itself on all 312 other `Engine.Actor` classes. Implement across the entire `Engine.Actor`
     hierarchy (stand-in outside `Actor` or unresident `Controller.Pawn` -> `NotPorted`).
   - **T2 options (`actor_trace.rs:127`):** read all 12 mapped `ExtraTraceFlags` bits (all other bits ignored),
     `BulletListenerSource` (pure no-op when `bTraceBulletListeners == false` and bit `131072` clear; dispatches
     bullet-listener script events when active), and `HitInfo` (sets the material trace flag, populates miss fields with
     `Item = -1`, `LevelIndex = -1`, `Material = None`, `HitComponent = None`, `BoneName = None`, and `PhysMaterial`
     falling back to the engine's `DefaultPhysMaterial`). Implement ignored bits, inactive `BulletListenerSource`
     no-op, supported flag bits, and `HitInfo` miss fill (or `NotPorted` for unported `DefaultPhysMaterial`, active
     bullet listeners, or unported trace-flag collision layers).
   - **T6 level hit (`actor_trace.rs:334`):** BSP hit sets the hit actor to `WorldInfo` and shortens the actor trace by
     `scale = min(1.0, ((dist + 5.0) * t_bsp) / (dist + 0.0001))` (shared with PR `#946`). Return `WorldInfo` when all
     actors on the shortened segment are clear; missing `WorldInfo` or competing actor geometry -> `NotPorted`.
   - **T7 terrain & source filters (`actor_trace.rs:424`):** implement `Engine.Terrain.ShouldTrace` bit `8192` and
     `Volume.bPawnsOnly` source-is-`Pawn` (cross-linked with PR `#946`) plus bidirectional `Owner`-chain exclusion
     (`NATIVE_FLOOR_TRACE_FLAGS.md`); primitive geometry sweep / octree admission / unported subclass overrides ->
     `NotPorted`.
   - **Host boundaries (`actor_trace.rs:138, 294, 333, 383, 416` — 5 sites):** `resident`, `BAD_QUERY`, `LEVEL_SWEEP`,
     `STAND_IN_PART`, and `BAD_BOUNDS` reclassify from `NotRead` to `NotPorted`.

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python tools/decisions_index.py --check --baseline origin/main --at HEAD`,
  `python -I -S tools/leak_gate.py --range origin/main..HEAD`, and `git diff --check origin/main...HEAD`.
- All native rules remain **UNVERIFIED** until confirmed in the running game via `bl-sdk`.
