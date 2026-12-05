# Native: Gestalt Mesh and Actor Take Gaps (2026-12-05)

AI-assisted (Antigravity). Lane `ANALYST-GESTALT-AND-ACTOR-TAKE-GAPS`, analyst only (clean room, `docs/LANE_BRIEF.md`;
decision `2026-12-05-89`). Raw analysis output stays under ignored `local/analysis/gestalt_take_gaps/`. This note is in
our own words: no decompiler output, pseudo-code, addresses, offsets, vtable indices, or listing structure.

No bl-sdk live session was granted, so **every native behavior rule below is UNVERIFIED in the running game** until
confirmed by live checks. Another lane implements this note from the behavior specification here alone.

## 1. Scope and Closure Summary

This note closes all remaining `NotRead` stops across two native modules (14 stops total: 8 in `gestalt.rs` and 6 in
`actor_take.rs`):

- **`crates/ow-inventory/src/gestalt.rs`** (8 `NotRead` paths):
  - All 8 paths (unloaded `WeaponTypeDefinition`, unloaded `GestaltMesh`, unloaded weapon part, slotless `STAND_IN`
    definition, unloaded `BuildCompositeMesh` component, unloaded `InitGestaltMeshDataFromOther` receiver, unloaded
    `ComponentToCopyFrom`, and `NOT_DECODED` delegated to `gestalt_data::held_whole`) are confirmed pure host
    residency / stand-in / decode boundaries and reclassify from `NotRead` to `NotPorted`.
  - Binary confirmation also closes two prior open questions in `gestalt.rs`: `WillowWeapon.BuildCompositeMesh`
    performs zero lazy `LoadObject` calls, and `SkeletalMeshComponent.InitGestaltMeshDataFromOther` is an exact no-op
    on self-copy (`this == ComponentToCopyFrom`).
- **`crates/ow-world/src/world/actor_take.rs`** (6 `NotRead` paths: 5 direct calls + 1 `reattach_check` delegation):
  - 3 direct sites closed with complete native behavior rules: `Controller.IsUsingVehicle` across all 21 `Pawn`
    subclasses (`PAWN_ANSWER`) and across `Pawn.DrivenVehicle` (`VEHICLE_ANSWER`) — both reduce to testing inheritance
    from `Engine.Vehicle`; and `Actor.SetOwner` (`REFRESH_CHANGED`) — the owner-visibility refresh runs live on the
    post-`LostChild`/`GainedChild` `AllComponents` state, never from a pre-event snapshot, with `bNeedsReattach`
    confirmed directly (no longer by fit).
  - 3 remaining paths (`ComponentList` live-index mutation under a snapshot iterator API, unloaded `Pawn` in
    `IsUsingVehicle`, and `SetOwner`'s `BeginDeferredReattach` unported `bStatic`/`bTickIsDisabled` recursive owner
    update or global deferred-reattach queue) reclassify cleanly from `NotRead` to `NotPorted`.

### Sources used

1. Prior verification records: `docs/verification/NATIVE_BUILD_COMPOSITE_MESH.md` (decision `2026-11-19-200`),
   `docs/verification/NATIVE_INIT_GESTALT_MESH_DATA.md` (decision `2026-11-19-204`), and
   `docs/verification/NATIVE_UPDATE_AMMO_COUNTS_AND_TAKE.md` (decision `2026-11-26-43`).
2. Installed cooked packages (`Core`, `Engine`, `GameFramework`, `GearboxFramework`, `WillowGame`, `GFxUI`, `IpDrv`,
   `OnlineSubsystemSteamworks`, `AkAudio`), via `tools/ghidra/class_layout.py` and class hierarchy inspection.
3. Local read-only inspection of `Borderlands2.exe` through `tools/ghidra/run.ps1` under the machine lock.

---

## 2. `crates/ow-inventory/src/gestalt.rs` (8 `NotRead` paths)

### 2.1 Site-by-site inventory

`gestalt.rs` contains two `NotRead` helper returns (`resident_definition` line 176 for `STAND_IN`, and `resident` line
184 called across six operand/role paths) plus the `NOT_DECODED` constant (line 95) exercised via `gestalt_data::held_whole`
(lines 328 and 353):

| # | Current site | Constant / role | Disposition |
|---|---|---|---|
| GM1 | `composite_plan` (line 243 via `resident_definition` and `resident` line 184) | `NOT_LOADED`: `D.WeaponTypeDefinition` is an unloaded handle | Reclassify to `NotPorted` (host definition residency boundary; native performs no lazy load) |
| GM2 | `composite_plan` (line 246 via `resident_definition` and `resident` line 184) | `NOT_LOADED`: `WeaponTypeDefinition.GestaltMesh` is an unloaded handle | Reclassify to `NotPorted` (host definition residency boundary; native performs no lazy load) |
| GM3 | `composite_plan` (line 257 via `resident_definition` and `resident` line 184) | `NOT_LOADED`: a walked part in `WEAPON_ALL_PARTS` is an unloaded handle | Reclassify to `NotPorted` (host definition residency boundary; native performs no lazy load) |
| GM4 | `resident_definition` (line 176) | `STAND_IN`: `WeaponTypeDefinition`, `GestaltMesh`, or a walked weapon part is a slotless stand-in with no properties | Reclassify to `NotPorted` (host stand-in / missing-package boundary) |
| GM5 | `plan_build` (line 299 via `resident` line 184) | `COMPONENT_NOT_LOADED`: `BuildCompositeMesh` `SkeletalMeshComponent` argument is an unloaded handle | Reclassify to `NotPorted` (host component residency boundary) |
| GM6 | `receiver` (line 373 via `operand` line 337 and `resident` line 184) | `RECEIVER_NOT_LOADED`: `InitGestaltMeshDataFromOther` receiver component is an unloaded handle | Reclassify to `NotPorted` (host component residency boundary) |
| GM7 | `plan_init` (line 324 via `operand` line 337 and `resident` line 184) | `ARGUMENT_NOT_LOADED`: `InitGestaltMeshDataFromOther` `ComponentToCopyFrom` argument is an unloaded handle | Reclassify to `NotPorted` (host component residency boundary) |
| GM8 | `NOT_DECODED` constant (line 95, exercised via `plan_init` line 328 / `held_whole` line 353 and `gestalt_data::held_whole`) | Undecoded `GestaltData` definition slots (alongside `gestalt_data.rs`'s `BUILD_NOT_DECODED`, `STAND_IN`, `INIT_STAND_IN`, `ARRAYS_NOT_DECODED`) | Reclassify to `NotPorted` (host on-demand decode / stand-in boundary; native expects decoded in-memory objects) |

### 2.2 Binary confirmation of `BuildCompositeMesh` and `InitGestaltMeshDataFromOther`

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

1. **`WillowWeapon.BuildCompositeMesh(SkeletalMeshComponent, WeaponDefinitionData)`:**
   - Reads `D.WeaponTypeDefinition`, its `GestaltMesh`, that definition's `GestaltSkeletalMesh`, and each non-null part
     slot directly from in-memory object pointers. It performs **zero** `LoadObject` calls and zero lazy package loads.
   - On the gestalt path, it collects the part names, applies the gestalt definition to the component's `GestaltData`,
     and returns `GestaltMesh.GestaltSkeletalMesh`.
   - On the non-gestalt path, it collects each non-null `NongestaltSkeletalMesh` (when `bIsGestaltMode` is false),
     returning null for zero meshes, that mesh for one, or invoking the skeletal-mesh merge routine for two or more
     (already classified as `LayerAbsent` in `gestalt.rs:306`).
   - Therefore, none of GM1–GM5 represents an unread native code path: in the real engine, every referenced definition
     and component is already loaded in memory when `BuildCompositeMesh` runs. Refusing an unloaded handle or slotless
     stand-in in a write-free host preflight is strictly a host residency / stand-in boundary (`NotPorted`).

2. **`SkeletalMeshComponent.InitGestaltMeshDataFromOther(SkeletalMeshComponent ComponentToCopyFrom)`:**
   - Reads `ComponentToCopyFrom` and performs a member-wise assignment of `ComponentToCopyFrom.GestaltData` into
     `this.GestaltData` (4 dynamic arrays, 2 object pointers, and the reference-pose bounds). It performs zero
     `LoadObject` calls and zero lazy decoding.
   - **Self-copy confirmation (resolves `gestalt.rs:43-44`):** Each dynamic-array copy helper guards against
     self-assignment (same source and destination) on entry and returns immediately when copying an array onto itself,
     while the object references and bounds overwrite themselves with identical values. Thus
     `this == ComponentToCopyFrom` is a **confirmed exact no-op** (zero observable state change), matching
     `gestalt.rs:325-327`.
   - Therefore, GM6–GM8 (`RECEIVER_NOT_LOADED`, `ARGUMENT_NOT_LOADED`, and `NOT_DECODED` / stand-in checks delegated
     to `gestalt_data`) are strictly host residency / decode boundaries (`NotPorted`).

---

## 3. `crates/ow-world/src/world/actor_take.rs` (6 `NotRead` paths)

### 3.1 Site-by-site inventory

| # | Current site | Condition | Disposition |
|---|---|---|---|
| AT1 | `component_list` (line 105, `COMPONENTS_CHANGED`) | Loop body mutates `this.Components` during `Actor.ComponentList` iteration | Native live-index behavior is fully read (section 3.2); refusing mutation under `ow-vm`'s snapshot `IteratorResult` API reclassifies from `NotRead` to `NotPorted` (or implement directly once `ow-vm` supports live step-iterators) |
| AT2 | `is_using_vehicle` (line 124, `NOT_LOADED`) | `Controller.Pawn` is an unloaded or failed handle | Reclassify to `NotPorted` (host residency boundary) |
| AT3 | `is_using_vehicle` (line 130, `PAWN_ANSWER`) | `Controller.Pawn`'s first native class is not in `ON_FOOT` (`WillowPlayerPawn`, `WillowPawn`, `GearboxPawn`) | Implement directly (section 3.3): across all 21 `Pawn` subclasses, `GetAVehicle()` returns non-null if and only if `Pawn` is an `Engine.Vehicle` subclass |
| AT4 | `is_using_vehicle` (line 134, `VEHICLE_ANSWER`) | `bCheckDrivenVehicle` is true and `Pawn.DrivenVehicle` is non-null | Implement directly (section 3.3): calls the exact same `GetAVehicle()` virtual on `Pawn.DrivenVehicle`, returning true if and only if `DrivenVehicle` is an `Engine.Vehicle` subclass |
| AT5 | `set_owner_native` (line 179, `REFRESH_CHANGED`) | `LostChild` or `GainedChild` changed the set of components in `refresh_plan` | Implement directly (section 3.4): `Engine.Actor.SetOwner` never pre-plans the refresh before `LostChild`/`GainedChild`; it iterates `AllComponents` live **after** both script events return |
| AT6 | `refresh_plan` (line 157 via `component_setters::reattach_check`) | Deferred reattach check inside `Actor.SetOwner`'s owner-visibility refresh (`REATTACH_OWNER_NOT_LOADED`, `REATTACH_OWNER`, `REATTACH_SCENE`) | Exact inline `BeginDeferredReattach` behavior confirmed (section 3.4): `bNeedsReattach = true` is proven (no longer by fit); `Owner == None` enqueues onto the global deferred-reattach list without reading `Scene`; `Owner` with `bStatic`/`bTickIsDisabled` runs `Owner.UpdateComponentsInternal(false)` (`NotPorted` where unported) |

### 3.2 `Actor.ComponentList(class BaseClass, out ActorComponent)` live-index iteration (closes AT1)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

`Engine.Actor.ComponentList` is an UnrealScript native iterator that executes directly against `this.Components` with a
live 0-based integer cursor `i = 0`:

1. If `BaseClass` is null (`None`), no iterations run.
2. Before each loop body execution:
   - Clears the output variable (`Component = None`).
   - While `i < this.Components.len()` (re-reading the live array length and live element buffer on every step):
     - Reads `entry = this.Components[i]` and increments `i += 1`.
     - If `entry` is non-null and `entry` is an instance of `BaseClass` (`IsA(BaseClass)` via the class super chain):
       assigns `Component = entry` and breaks out of the search to execute the loop body once.
   - If the search reaches the end of `this.Components` without finding a match (`Component == None`), the iterator
     exits the loop.
3. After the loop body finishes one iteration, execution returns to step 2 with the **already-incremented** cursor `i`
   and re-checks `i < this.Components.len()` live:
   - Appending an element to `Components` during the body makes it reachable when `i` reaches its index.
   - Removing an element at or before `i - 1` shifts subsequent entries left, causing the element that shifted into
     `i - 1` to be skipped on the next step (standard UnrealScript live-index semantics).
   - Shrinking `Components` so `this.Components.len() <= i` terminates the loop cleanly on the next check.

**Host implementation guidance:**

- Because `ow-vm`'s current `IteratorResult` API accepts a pre-collected list of values rather than a stateful per-step
  callback, detecting a `Components` mutation after a loop body and refusing is a **host VM iterator-API limitation
  (`NotPorted`)**, not unread native behavior (`NotRead`). Once `ow-vm` supports stateful step-iterators, `ComponentList`
  can implement the exact live cursor rule above with zero refusal.

### 3.3 `Controller.IsUsingVehicle(bool bCheckDrivenVehicle)` across all 21 `Pawn` subclasses (closes AT2, AT3, AT4)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

`Engine.Controller.IsUsingVehicle(bool bCheckDrivenVehicle)` executes the following exact logic:

1. If `this.Pawn` is null (`None`): return `false`.
2. Queries the vehicle-cast virtual (`Engine.Pawn.GetAVehicle`) on `this.Pawn`:
   - If the returned vehicle reference is non-null: return `true`.
3. Otherwise, if `bCheckDrivenVehicle` is true **and** `this.Pawn.DrivenVehicle` is non-null:
   - Queries the exact same `Engine.Pawn.GetAVehicle` virtual on `this.Pawn.DrivenVehicle`:
   - If the returned vehicle reference is non-null: return `true`.
4. Otherwise: return `false`.

**Exhaustive census of all 21 `Pawn` subclasses across all 9 cooked script packages:**

Every single native `Pawn` class in `Borderlands2.exe` (19 native dispatch tables covering all 20 native `Pawn` classes,
plus 1 script-only subclass `WillowVehicle_Turret` inheriting `WillowVehicle`) uses one of **only two** behaviors for
`GetAVehicle()`:

- **Returns null (`false`) — all 11 non-`Vehicle` `Pawn` subclasses:**
  `Engine.Pawn`, `Engine.MatineePawn`, `Engine.Scout`, `GameFramework.GamePawn`, `GearboxFramework.GearboxPawn`,
  `WillowGame.WillowPawn`, `WillowGame.WillowAIPawn`, `WillowGame.WillowAICranePawn`,
  `WillowGame.DeployableTurretActor`, `WillowGame.WillowPlayerPawn`, `WillowGame.WillowScout`.
- **Returns `this` (`true`) — all 10 `Engine.Vehicle` subclasses:**
  `Engine.Vehicle`, `Engine.SVehicle`, `WillowGame.WillowVehicleBase`, `WillowGame.WillowWeaponPawn`,
  `WillowGame.WillowVehicle`, `WillowGame.WillowVehicle_ChopperVehicle`, `WillowGame.WillowVehicle_FlyingVehicle`,
  `WillowGame.WillowVehicle_Tank`, `WillowGame.WillowVehicle_Turret`, `WillowGame.WillowVehicle_WheeledVehicle`.

There are **zero** exceptions and **zero** custom `GetAVehicle()` overrides anywhere in the executable.

**Host implementation guidance:**

- Replace the 3-class `ON_FOOT` allowlist with a direct `Engine.Vehicle` inheritance check (`is_a(class, Engine.Vehicle)`):
  1. If `this.Pawn` is null: return `false`.
  2. Check `this.Pawn` is resident (an unloaded/failed `Pawn` handle reclassifies from `NotRead` to `NotPorted` —
     AT2; note that if `Pawn` is an `Engine.Vehicle`, `DrivenVehicle` does not even need to be read!).
  3. If `is_a(pawn_class, Engine.Vehicle)`: return `true` (closes AT3 for all 21 `Pawn` classes and any script
     subclass!).
  4. Validate `DrivenVehicle` is declared as an object on `Pawn` (else script error). If `bCheckDrivenVehicle` is
     true and `Pawn.DrivenVehicle` is non-null: return `is_a(driven_vehicle_class, Engine.Vehicle)` (closes AT4;
     checking the object's class chain in the heap requires no property-slot load on `DrivenVehicle`).
  5. Otherwise return `false`.

### 3.4 `Actor.SetOwner(Actor NewOwner)` post-event owner-visibility refresh (closes AT5, AT6)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

`Engine.Actor.SetOwner(Actor NewOwner)` executes in this exact order:

1. **Guards:** If `this.Owner == NewOwner`, or `this.bDeleteMe` is true, or `this` is pending kill: return immediately
   (no-op).
2. **Cycle guard:** If `NewOwner` is non-null and `NewOwner.IsOwnedBy(this)` is true: return immediately (no-op).
3. **`LostChild`:** If `OldOwner` is non-null, dispatches `OldOwner.LostChild(this)`. If `this.Owner != OldOwner`
   after the script event returns, stop and return immediately.
4. **Assignment and `GainedChild`:** Writes `this.Owner = NewOwner`. If `NewOwner` is non-null, dispatches
   `NewOwner.GainedChild(this)`. If `this.Owner != NewOwner` after the script event returns, stop and return
   immediately.
5. **Post-event owner-visibility refresh (runs live on post-event state):**
   - Iterates `this.AllComponents` live from index 0 to `this.AllComponents.len() - 1` (there is **no** pre-event
     snapshot and **no** comparison against pre-event state!).
   - For each non-null entry `comp` whose class is `Engine.PrimitiveComponent` (or a subclass):
     - If `this.bOnlyOwnerSee` is true **or** `comp.bOnlyOwnerSee` is true **or** `comp.bOwnerNoSee` is true:
       - Executes `BeginDeferredReattach()` inline on `comp`:
         1. Sets **`comp.bNeedsReattach = true`** (confirmed directly from the `ActorComponent` bool word — no longer
            "by fit").
         2. If `comp.Owner` is null: enqueues `comp` onto the world's global deferred-reattach list (does **not** read
            `comp.Scene`).
         3. Else if `comp.Owner` has `bStatic` or `bTickIsDisabled` set, and `!comp.Owner.bDeleteMe`, and `comp.Owner`
            is not pending kill, and `comp.Owner` is neither a class default object nor an archetype: immediately
            invokes `comp.Owner.UpdateComponentsInternal(false)`.
6. **Dirty flag:** Sets `this.bNetDirty = true` on `this`.

**Host implementation guidance:**

- **Closing AT5 (`REFRESH_CHANGED`):** Remove the equality comparison (`refresh_plan(c.vm, actor)? != refresh`) after
  `LostChild`/`GainedChild`. Instead, build the post-event `post_refresh = refresh_plan(c.vm, actor)?` directly on the
  state left by `LostChild`/`GainedChild`, write `bNeedsReattach = true` on every component in `post_refresh`, and
  write `bNetDirty = true` on `actor`! (Keeping the pre-write schema/preflight check before `set_owner_completed` is
  still fine for clean pre-write error reporting, as long as a post-event change to `AllComponents` or visibility flags
  is applied rather than refused.)
- **Closing AT6 (`reattach_check` delegation):**
  - Inside `Actor.SetOwner`'s inline `BeginDeferredReattach`, `comp.Scene` is never inspected when `comp.Owner == None`
    (the game only enqueues `comp` onto the global deferred-reattach list; refusing an unported global deferred-reattach
    queue for `comp.Owner == None` is `NotPorted`, not `NotRead`).
  - When `comp.Owner` is non-null: an unloaded/short-slot owner is a host residency boundary (`NotPorted`), and a live
    `bStatic`/`bTickIsDisabled` owner triggering immediate `UpdateComponentsInternal(false)` is `NotPorted` until
    wired (matching `NATIVE_COMPONENT_ATTACH_AND_HIT_REGION_CAP_GAPS.md` section 2.2).

---

## 4. Existing Unit Tests Touching Reclassified `NotRead` Sites

An implementer lane updating `gestalt.rs` and `actor_take.rs` should expect to update these existing unit-test
assertions that currently assert `NotRead`:

- **`crates/ow-inventory/src/gestalt_tests.rs`:**
  - Lines 376, 469–567, 658–775: unloaded type/gestalt/part/component handles, `STAND_IN`, `INIT_STAND_IN`, and
    `NOT_DECODED` (all reclassify from `NotRead` to `NotPorted`).
- **`crates/ow-world/src/world/actor_take_tests.rs`:**
  - Line 189 / line 216 (`COMPONENTS_CHANGED`): reclassifies from `NotRead` to `NotPorted` (until `ow-vm` supports
    stateful step-iterators).
  - Line 249 (`IsUsingVehicle`): `NOT_LOADED` reclassifies to `NotPorted`; `PAWN_ANSWER` and `VEHICLE_ANSWER` now
    return `true` for `Engine.Vehicle` subclasses and `false` for non-`Vehicle` `Pawn` subclasses (including
    `WillowAIPawn`, `Pawn`, `Scout`, etc., and `DrivenVehicle` checks).
  - Line 328 (`SetOwner`): `REFRESH_CHANGED` now succeeds by applying the post-event `refresh_plan` directly instead of
    refusing when `LostChild`/`GainedChild` modifies `AllComponents` or owner-visibility flags.

---

## 5. Verification Plan (for a future live bl-sdk session)

All rules in sections 2 and 3 are currently **UNVERIFIED** in the running game. When a live bl-sdk session is granted:

1. **`InitGestaltMeshDataFromOther` self-copy:** Call `FirstPersonMesh.InitGestaltMeshDataFromOther(FirstPersonMesh)`
   on an equipped weapon and confirm `GestaltData.PartMeshNames` is unchanged.
2. **`Controller.IsUsingVehicle`:** Call `IsUsingVehicle(false)` and `IsUsingVehicle(true)` on Maya on foot, on Maya
   while driving a Runner (`WillowVehicle_WheeledVehicle`, checking both `Pawn` and `DrivenVehicle`), and on an enemy
   `WillowMind` whose `Pawn` is a `WillowAIPawn`.
3. **`Actor.SetOwner`:** Call `SetOwner` on an actor whose `GainedChild` hook adds a `PrimitiveComponent` with
   `bOnlyOwnerSee = true` into `AllComponents` and confirm `bNeedsReattach` is set on the newly added component and
   `bNetDirty` is set on the actor.
4. **`Actor.ComponentList`:** Run a `ComponentList` loop whose body appends or removes a component in `Components` and
   confirm live index progression.
