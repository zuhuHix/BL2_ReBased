# Native analysis: attribute context resolution, weapon hold lookup, proxy natives, and primitive scale gaps (2026-12-05)

AI-assisted (Antigravity). Analyst lane `ANALYST-ATTR-BALANCED-AND-WORLD-MISC-GAPS` (decision `2026-12-05-107`). Clean
room: docs only, no production code edited.

**Sources:**
- Local read-only Ghidra 12.1.4 headless decompilation, machine-instruction inspection, and full native vtable scans
  of `Borderlands2.exe` (all 2,355 `Object` / `Actor` native vtables, all 322 `Actor` native vtables, and all 79
  `PrimitiveComponent` native vtables). Raw output stays under ignored `local/analysis/attr_balanced_world_misc/`.
- Cooked-package class, property-layout, interface-table, and UnrealScript bytecode censuses across the 9 installed
  code packages (`Core`, `Engine`, `GameFramework`, `GearboxFramework`, `WillowGame`, `GFxUI`, `IpDrv`,
  `OnlineSubsystemSteamworks`, `AkAudio`) via `tools/ghidra/class_layout.py` and `research/script_disasm.py`.
- No bl-sdk live session was granted. **Every binary-derived rule below is UNVERIFIED in the running game.**

## Scope and `NotRead` closure summary (`origin/main` `67c36a1af`)

Documents clean-room contracts (docs only; runtime refusals remain until implemented) for all **14 literal runtime `NotRead` sites** (18 call sites) plus 3 fitted/open verification items across five
modules:

| File (`origin/main` `67c36a1af`) | Literal `NotRead` sites | Resolution summary (all **UNVERIFIED** in game) |
|---|---|---|
| `crates/ow-attr/src/resolve_native.rs` | `L78` (R1), `L108` (R2) | Zero lazy package loads in `AttributeDefinitionBase.ResolveContext`; reclassify both unloaded-handle refusals to `NotPorted` / `LayerAbsent` (host residency boundary). Bonus: `AttributeDefinitionMultiContext` inherits `ContextResolverChain` unchanged. |
| `crates/ow-attr/src/context_resolvers/balanced.rs` | `L89`, `L105` | `BalancedActorAttributeContextResolver.GetAttributeContext` calls virtual `Object.QueryInterface` for `Engine.IBalancedActor` (returning the implementing object, which may be a delegated target) with zero package loads. 9-package census finds exactly 9 direct `IBalancedActor` implementers, 2 `IPlayerBehavior`, 1 `IPlayerMaster`, and zero native-only stand-in implementers; reclassify `L89` to `LayerAbsent` / `NotPorted` (missing store package) and return `false` (or store-boundary `LayerAbsent`) at `L105`. |
| `crates/ow-world/src/world/weapon_hold.rs` | `L68` (called at `L97` [from `L163`, `L178`] and `L146` [for `body` and recursive `parent` from `L175`]) | Zero lazy package loads in both `GetWeaponHoldDef` and `GetFirstPersonWeaponHoldDef`; reclassify `L68` to `NotPorted` / `LayerAbsent` (host residency boundary). Bonus: machine instructions prove the recursive call passes `WeaponActionParentClass` as receiver (no longer by fit). |
| `crates/ow-world/src/world/proxy_natives.rs` | `L114` (at `L160`, `L165`, `L230`), `L175`, `L184`, `L228`, `L253` | `L114` and `L175`: zero lazy loads (`CollisionChanged` has only 3 cooked exports: `Actor`, `Volume`, `PhysicsVolume`) -> `NotPorted` / `LayerAbsent`. `L184`: `SetCollisionSize` step 2 is `Actor.FindTouchingActors` (full overlap, `BeginTouch`, `EndTouch` rule decoded). `L228`: full 322-actor vtable audit finds only 2 `SetHardAttach` bodies (`Actor` for 303 non-`Pawn` actors; `Pawn` for 19 `Pawn` classes, also preserving `Floor`). `L253`: **correction** — both internal `SetBase` calls pass `bNotifyActor = false`, so `BaseChange` never fires during `SetHardAttach` (and neither `SetHardAttach` nor `SetBase` checks `this.bDeleteMe`). |
| `crates/ow-world/src/world/primitive_scale.rs` | `L87`, `L119`, `L122`, `L126` | `L87` and `L122`: zero lazy loads -> `NotPorted` / `LayerAbsent`. Exact `Owner` object-flag mask decoded (`RF_PendingKill`, `RF_ClassDefaultObject`, `RF_ArchetypeObject`). `L119`: full 79-primitive audit finds 6 `UpdateTransform` bodies (render/bounds/octree/PhysX/decal/attachment work) -> `NotPorted` / `LayerAbsent`. `L126`: full 322-actor audit of `ForceUpdateComponents(false)` (already governed alongside `HeadlessPresentation`) -> `NotPorted` / `LayerAbsent`. Bonus: 16-byte layout shift explained by 16-byte alignment of `_LocalToWorld` and `CachedParentToWorld`. |

---

## 1. `crates/ow-attr/src/resolve_native.rs` (`L78`, `L108`)

Extends [NATIVE_RESOLVE_CONTEXT.md](NATIVE_RESOLVE_CONTEXT.md) (**UNVERIFIED** in the running game).

### 1.1 Zero lazy package loads (`L78` R1, `L108` R2)

Re-reading `AttributeDefinitionBase.ResolveContext` and its inner chain walk confirms that the native reads the
resident `ContextResolverChain` array pointer directly from the definition instance and invokes each non-`None`
resolver's `GetAttributeContext` virtual directly on its resident pointer. Neither the exec thunk nor the walk calls
any package loader (`LoadObject`, `StaticLoadObject`, or `Preload`): in UE3, object references inside a loaded
definition are already resident when the definition is deserialized.

- **Port action (`L78`, `L108`):** Both unloaded-handle stops are host residency boundaries, not unread native
  behaviour. Reclassify `L78` (R1, unloaded definition) and `L108` (R2, unloaded resolver entry) from `NotYet.not_read`
  to `NotYet.layer_absent` or `NotYet.not_ported` (referencing host definition/resolver residency), while keeping the
  load-free preflight order unchanged.

### 1.2 `AttributeDefinitionMultiContext` inheritance check

The 9-package layout census confirms all 7 classes in the `Engine.AttributeDefinitionBase` tree
(`AttributeDefinitionBase`, `AttributeDefinition`, `AttributeDefinitionMultiContext`, `NestedAttributeDefinition`,
`DesignerAttributeDefinition`, `InventoryAttributeDefinition`, `ResourcePoolAttributeDefinition`).
`AttributeDefinitionMultiContext` extends `AttributeDefinitionBase` directly, adds only `MultiContextResolver`, and
inherits `ContextResolverChain` unchanged, closing the open inheritance caveat in
[NATIVE_RESOLVE_CONTEXT.md](NATIVE_RESOLVE_CONTEXT.md) section 5 item 14 (**UNVERIFIED** in game).

---

## 2. `crates/ow-attr/src/context_resolvers/balanced.rs` (`L89`, `L105`)

Extends [NATIVE_ATTRIBUTES.md](NATIVE_ATTRIBUTES.md) section 5 (**UNVERIFIED** in the running game).

### 2.1 Exact native rule of `BalancedActorAttributeContextResolver.GetAttributeContext`

In `Borderlands2.exe`, `BalancedActorAttributeContextResolver.GetAttributeContext` does not perform a raw single-object
`InterfaceCast` returning `source` unconditionally. Instead, it calls the shared `Engine.IBalancedActor` interface
query helper:

1. If `ContextSource` is `None`, returns `None`.
2. Obtains the resident static class object for `Engine.IBalancedActor` (initialized once by `StaticClass`; performs
   zero package loads at runtime).
3. Invokes the Gearbox virtual `Object.QueryInterface(Engine.IBalancedActor)` on `ContextSource`, receiving a pair
   `(ObjectPtr, InterfacePtr)`.
4. If either `ObjectPtr` or `InterfacePtr` is null, returns `None`; otherwise returns **`ObjectPtr`** (the resolved
   implementing object).

Because it dispatches through virtual `Object.QueryInterface`, an object that does not implement `Engine.IBalancedActor`
directly can still resolve to a delegated implementer. A complete scan of all **2,355** native `Object` / `Actor`
vtables in `Borderlands2.exe` finds **15** distinct `QueryInterface` bodies:
- `Object.QueryInterface` (1,883 classes) and `Actor.QueryInterface` (258 classes): plain `GetInterfaceAddress` on
  `this` (under a per-class re-entrancy guard).
- `ActorComponent.QueryInterface` (149 classes): plain check on `this`, then delegates to `Owner.QueryInterface`
  ([NATIVE_PAWN_AI_INTERFACE.md](NATIVE_PAWN_AI_INTERFACE.md) section 6,
  [NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md](NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md)).
- `Controller.QueryInterface` (9 classes): checks `IWorldBody` / `ISoundBehavior` on `Pawn` first, else own interfaces,
  then `Pawn`, then `PlayerReplicationInfo` ([NATIVE_GEARBOXMIND_QUERYINTERFACE.md](NATIVE_GEARBOXMIND_QUERYINTERFACE.md)).
- `Pawn.QueryInterface` (10 classes): own interfaces, then `Controller` (or `DrivenVehicle.Controller` when `Controller`
  is `None`), then `Mesh` ([NATIVE_PAWN_AI_INTERFACE.md](NATIVE_PAWN_AI_INTERFACE.md) section 2).
- One `Pawn` subclass override checks specifically for `Engine.IBalancedActor` and delegates through an owned object
  reference before falling back to `Pawn.QueryInterface`; the remaining 9 specialized overrides (1 to 15 classes each,
  such as emitter/inventory/weapon/vehicle/skill/AI-component delegators) each try `this` first and forward through
  one owning or attached object pointer under the same re-entrancy guard.

Implementers of `balanced.rs` should note that for direct implementers (e.g., `WillowPawn`, `WillowWeapon`,
`WillowInteractiveObject`), returning `source` matches `QueryInterface`; for non-implementer sources whose class
overrides `QueryInterface` (such as a `Controller` or `ActorComponent`), full parity requires delegating through the
host's `QueryInterface` dispatch rather than testing `source` alone.

### 2.2 Interface lookup mechanics and 9-package census (`L89`, `L105`)

Reading `Object.GetInterfaceAddress` and `Class.ImplementsInterface` confirms:
- Both require the queried interface `Class` pointer to be non-null, to have the `CLASS_Interface` flag set, and not to
  be `Core.Interface` itself.
- Both walk `this.Class` along its `SuperStruct` chain and inspect each class's `Interfaces` table, checking whether
  any entry's interface class (or one of its `SuperStruct` ancestors) equals the queried interface class. Neither
  function loads any package at runtime.
- A complete census of all 3,339 classes across all 9 cooked code packages finds **150** interface classes and:
  - **9 direct `Engine.IBalancedActor` implementers** (matching the 9 native `GetBalancedActorTypeIdentifier`
    registrations 1-to-1): `Engine.WillowInventory`, `WillowGame.BehaviorVolume`, `WillowGame.MissionDefinition`,
    `WillowGame.WillowInteractiveObject`, `WillowGame.WillowPawn`, `WillowGame.WillowProjectile`,
    `WillowGame.WillowUIInteraction`, `WillowGame.WillowVehicle`, `WillowGame.WorldDiscoveryArea`.
  - **2 direct `WillowGame.IPlayerBehavior` implementers** (for `player.rs` sharing `implements_interface`):
    `WillowGame.MissionTracker`, `WillowGame.WillowPlayerController`.
  - **1 direct `WillowGame.IPlayerMaster` implementer**: `WillowGame.WillowPlayerController`.
- Every class that implements an UnrealScript interface declares `implements(...)` in UnrealScript and therefore has a
  `Class` export (with its `Interfaces` table and `VfTable_` properties) in one of the 9 code packages. **Zero**
  native-only stand-in classes (classes without a `Class` export in the 9 code packages) implement
  `Engine.IBalancedActor`, `WillowGame.IPlayerBehavior`, or `WillowGame.IPlayerMaster`.

- **Port action (`L89`):** When `store.indexed_package_count() > 0` yet `find_class` returns `PackageNotFound` for the
  package holding the queried interface, the cause is a store/fixture missing a required code package, not an unread
  native rule. Reclassify `L89` from `NotYet.not_read` to `NotYet.layer_absent` (missing code package in `ow-defs`).
- **Port action (`L105`):** When the 9 code packages are indexed, a genuine native-only stand-in class (not exported by
  any code package) implements no UnrealScript interface and answers `false`. If a partial synthetic store creates a
  stand-in only because a code package was omitted from the store, classify that missing-package condition as
  `NotYet.layer_absent` (`ow-defs`), not `NotYet.not_read`.

---

## 3. `crates/ow-world/src/world/weapon_hold.rs` (`L68`)

Extends [NATIVE_GET_WEAPON_HOLD_DEF.md](NATIVE_GET_WEAPON_HOLD_DEF.md) (**UNVERIFIED** in the running game).

### 3.1 Zero lazy package loads (`L68`, called at `L97` / `L146` / `L163` / `L178`)

Decompilation of both `BodyClassDefinition.GetWeaponHoldDef` and `BodyClassDefinition.GetFirstPersonWeaponHoldDef`
confirms that both natives (on `WillowGame.BodyClassDefinition`, which has 0 subclasses across all 9 code packages)
only read `WeaponHoldDefs` / `FirstPersonWeaponHoldDefs`, `DefaultWeaponHoldDef` /
`DefaultFirstPersonWeaponHoldDef`, `WeaponActionParentClass`, and each hold's `HoldName` and `EnvironmentTag` directly
from resident pointers. Neither routine performs any package loading (`LoadObject`, `StaticLoadObject`, or `Preload`).

- **Port action (`L68`):** Reclassify `resident`'s refusal at `L68` (covering receiver body classes, recursive parent
  body classes, scanned hold definitions, and re-read parent answers) from `NotYet.not_read` to `NotYet.layer_absent`
  or `NotYet.not_ported` (host asset-residency boundary).

### 3.2 Parent recursion receiver verified from machine instructions

Direct inspection of the x86 instructions immediately preceding the recursive calls in both `GetWeaponHoldDef` and
`GetFirstPersonWeaponHoldDef` confirms that the `this` register is loaded directly from `WeaponActionParentClass`
before testing it for null and invoking the recursive lookup. This settles open question 1 of
[NATIVE_GET_WEAPON_HOLD_DEF.md](NATIVE_GET_WEAPON_HOLD_DEF.md) (no longer by fit; still **UNVERIFIED** in game).

---

## 4. `crates/ow-world/src/world/proxy_natives.rs` (`L114`, `L175`, `L184`, `L228`, `L253`)

Extends and corrects [NATIVE_PAWN_INTERACTION_PROXY.md](NATIVE_PAWN_INTERACTION_PROXY.md) (**UNVERIFIED** in the
running game).

### 4.1 Residency and `CollisionChanged` script census (`L114`, `L175`)

- **`L114` (`resident`, called at `L160`, `L165`, `L230`):** Neither `Actor.SetCollisionSize` (including
  `CylinderComponent.SetCylinderSize` and `Actor.FindTouchingActors`) nor `Actor.SetHardAttach` performs any lazy
  package loads. Reclassify `L114` from `NotYet.not_read` to `NotYet.layer_absent` / `NotYet.not_ported` (host
  residency boundary).
- **`L175` (`EVENT_NOT_LOADED`):** `Actor.SetCollisionSize` dispatches `CollisionChanged` through the resident
  function-lookup and `ProcessEvent` mechanism with zero package loads. Across all 9 cooked code packages, only **3**
  classes export `CollisionChanged`:
  1. `Engine.Actor.CollisionChanged` — empty (`Return`).
  2. `Engine.Volume.CollisionChanged` — `CollisionComponent.SetBlockRigidBody(bCollideActors && bBlockActors)`.
  3. `Engine.PhysicsVolume.CollisionChanged` — empty (`Return`).
  Reclassify `L175` from `NotYet.not_read` to `NotYet.layer_absent` / `NotYet.not_ported` (host script-code loading
  boundary).

### 4.2 `Actor.SetCollisionSize` touch update: `Actor.FindTouchingActors` (`L184`)

Step 2 of `Actor.SetCollisionSize` invokes **`Actor.FindTouchingActors`** (the same routine called by
`UWorld.FarMoveActor` / `Actor.SetLocation` and `PrimitiveComponent.SetActorCollision`), decoded in full:

1. **Zero-extent flag:** calls `this.GetBoundingCylinder(Radius, Height)`. Sets `bZeroExtent = (Radius == 0.0 &&
   Height == 0.0)`.
2. **Actor overlap query:** if the world's collision hash is absent, the hit list is empty. Otherwise calls
   `Hash.ActorOverlapCheck(this, Location, Rotation, AllCollidingFlags)`:
   - Temporarily writes `(Location, Rotation)` onto `this` (no-op delta here since `SetCollisionSize` queries at the
     actor's current pose), calls `CollisionComponent.ShouldCollide()` if present, then iterates `this.Components`
     selecting every attached `PrimitiveComponent` with `CollideActors` set that is either `CollisionComponent` or has
     `AlwaysCheckCollision` set and passes `ShouldCollide()`.
   - For each qualifying component, queries the world collision octree against its world-space AABB. For each candidate
     primitive `OtherComp` (owned by `Other`) in the octree whose AABB overlaps, that passes `ShouldCollide()`, has
     `BulletListener` clear, is not based on `this`, passes `Other.ShouldTrace(OtherComp, this, TraceFlags)`, and is not
     a rigid-body actor hitting a `bWorldGeometry` actor, calls `this.IsOverlapping(Other, Hit, OtherComp, MyComp)`:
     - Rejects two pawns, `WorldInfo`, self, an actor/base relationship in either direction, or either actor having
       `bCollideActors` clear.
     - For two `CylinderComponent`s (the standard actor-cylinder case), tests exact cylinder overlap:
       `(dz * dz) < (h1 + h2) * (h1 + h2)` and `(dx * dx + dy * dy) < (r1 + r2) * (r1 + r2)`.
     - For non-cylinder pairs or brushes/volumes/blocking volumes, runs `PointCheck` of the smaller AABB (half-extent
       and center) against the larger component (or volume/encroacher overlap helper).
   - Restores `(Location, Rotation)` and returns the linked list of collision hit records.
3. **Begin touches:** for each hit `(Other, OtherComp, MyComp, HitLoc, HitNormal)` in the list:
   - Skips `Other == this`, any `Other` whose `Base` chain reaches `this`, `Other == WorldInfo`, and any pair where
     `this.IsBlockedBy(Other, OtherComp)` returns true.
     - Standard `Actor.IsBlockedBy(Other, OtherComp)` (315 of 322 native `Actor` classes): returns `false` if
       `OtherComp != None && !OtherComp.BlockActors`, if `Other == None`, if `Other.bIsBlockingMesh` is set, or if
       either `Other.IgnoreBlockingBy(this)` or `this.IgnoreBlockingBy(Other)` is true; otherwise returns
       `this.bCollideWorld && Other.bBlockActors` when `Other` is `bWorldGeometry` / pawn / encroacher,
       `Other.bCollideWorld && this.bBlockActors` when `this` is pawn / encroacher, or
       `Other.bBlockActors && this.bBlockActors` otherwise. Four game-specific overrides (7 native `Actor` classes,
       covering player/AI pawns and projectiles) add blocking-mesh team/filter and `bIsWillowInteractiveObject`
       collision checks before falling back to `Actor.IsBlockedBy`.
   - If `OtherComp != None`: skips unless `OtherComp.BlockZeroExtent` is set (when `bZeroExtent` is true) or
     `OtherComp.BlockNonZeroExtent` is set (when `bZeroExtent` is false).
   - Computes `HitLocation` (`HitLoc` if non-zero, else `this.Location`) and `HitNormal` (`HitNormal` if non-zero, else
     `this.Location - HitLocation`, normalized when length squared exceeds `1e-8`, or `(0, 0, 1)` when zero).
   - Records `Other` in a local overlapping-actors set.
   - Calls `this.BeginTouch(Other, OtherComp, HitLocation, HitNormal)`: if `Other` is already in `this.Touching`,
     returns `true` immediately; otherwise notifies Kismet `SeqEvent_Touch` handlers in gameplay, appends `Other` to
     `this.Touching`, dispatches script event `Touch(Other, OtherComp, HitLocation, HitNormal)` when enabled by the
     state probe mask, and returns whether `Other` remains in `this.Touching`. If `true`, calls
     `Other.BeginTouch(this, MyComp or this.CollisionComponent, HitLocation, HitNormal)`.
4. **End touches:** iterates `this.Touching`; for every non-`None` entry not present in the overlapping-actors set,
   calls `this.EndTouch(Entry, false)`, which dispatches `UnTouch(Entry)` on `this`, removes `Entry` from
   `this.Touching`, notifies Kismet `SeqEvent_Touch` handlers in gameplay, and (if `this` is in `Entry.Touching`)
   dispatches `UnTouch(this)` on `Entry` and removes `this` from `Entry.Touching`.

- **Port action (`L184`):** The overlap rule is now fully read. When the collision service has no overlapping actors
  (e.g., an empty actor hash / `NoLevel`) and `this.Touching` is empty, `FindTouchingActors` produces zero writes and
  zero events. Any unimplemented actor-octree query against a populated collision service reclassifies from
  `NotYet.not_read` to `NotYet.not_ported` / `NotYet.layer_absent` (actor-overlap collision hash).

### 4.3 Complete 322-actor `SetHardAttach` audit (`L228`) and `bNotifyActor = false` correction (`L253`)

A complete vtable scan of all **322** native `Actor` subclasses in `Borderlands2.exe` reveals ONLY **2**
implementations of `SetHardAttach` in the entire game:

1. **`Actor.SetHardAttach(bNewHardAttach)`** (303 native `Actor` classes — every non-`Pawn` `Actor` subclass):
   - If `bNewHardAttach == bHardAttach`: returns immediately (no write, no call).
   - If `Base == None`: writes `bHardAttach = bNewHardAttach` and returns.
   - If `Base != None`: saves `OldBase = Base`, `OldSkel = BaseSkelComponent`, `OldBone = BaseBoneName`; calls
     `SetBase(None, (0, 0, 1), bNotifyActor = false, None, NAME_None)`; writes `bHardAttach = bNewHardAttach`; then
     calls `SetBase(OldBase, (0, 0, 1), bNotifyActor = false, OldSkel, OldBone)`.
2. **`Pawn.SetHardAttach(bNewHardAttach)`** (19 native `Pawn` classes — `Pawn`, `Scout`, `Vehicle`, `SVehicle`,
   `GamePawn`, `WillowPawn`, `WillowPlayerPawn`, `WillowAIPawn`, `WillowScout`, `WillowVehicle`, and related subclasses):
   - Identical to `Actor.SetHardAttach`, except when `Base != None` it also saves `Pawn.Floor` before the first
     `SetBase(None, ...)` call and passes the saved `Floor` instead of `(0, 0, 1)` to the second
     `SetBase(OldBase, SavedFloor, bNotifyActor = false, OldSkel, OldBone)`.

**Correction to [NATIVE_PAWN_INTERACTION_PROXY.md](NATIVE_PAWN_INTERACTION_PROXY.md) section 4 (`L253`):**
- Machine-instruction inspection of both `Actor.SetHardAttach` and `Pawn.SetHardAttach` together with `Actor.SetBase`
  proves that **both internal `SetBase` calls pass `bNotifyActor = false`**, and `Actor.SetBase` dispatches
  `BaseChange()` **only when `bNotifyActor` is true**. Therefore **`BaseChange()` never fires during `SetHardAttach`**
  (in particular, `InteractionProxy.BaseChange` does not run and does not destroy a based proxy when `SetHardAttach`
  toggles `bHardAttach`).
- Note that `Detach(this)` on the old base and `Attach(this)` on the new base are *not* gated on `bNotifyActor`, so
  they still run. Even if an old base's `Detach(this)` callback were to destroy `this` (setting `bDeleteMe = true`),
  neither `Actor.SetHardAttach`, `Pawn.SetHardAttach`, nor `Actor.SetBase` checks `this.bDeleteMe` — the native
  unconditionally writes `bHardAttach` and runs the second `SetBase` (`Actor.SetBase` checks `NewBase.bDeleteMe` only
  when `this` is `bStatic` or `!bMovable`).

- **Port action (`L228`, `L253`):**
  - Remove the 4-class `HARD_ATTACH_CLASSES` guard at `L228`: bind `Actor.SetHardAttach` for every non-`Pawn` `Actor`
    and `Pawn.SetHardAttach` (also preserving `Floor`) for every `Pawn` subclass (note `Actor.SetBase` ignores
    `NewFloor`, so `Floor` matters only for `Pawn` overrides of `SetBase` that read `NewFloor`).
  - Update `SetHardAttach`'s internal `SetBase` helper calls to pass `bNotifyActor = false` (suppressing `BaseChange`),
    and remove the `DESTROYED` `NotRead` stop at `L253`.

---

## 5. `crates/ow-world/src/world/primitive_scale.rs` (`L87`, `L119`, `L122`, `L126`)

Extends [NATIVE_PRIMITIVE_SETSCALE.md](NATIVE_PRIMITIVE_SETSCALE.md) (**UNVERIFIED** in the running game).

### 5.1 Zero lazy package loads (`L87`, `L122`) and exact `Owner` `ObjectFlags` test

- **`L87` (`unloaded(vm, component)`) and `L122` (`UNLOADED_OWNER`):** Neither `PrimitiveComponent.SetScale` nor
  `ActorComponent.BeginDeferredUpdateTransform` performs any package loads. Reclassify both stops from
  `NotYet.not_read` to `NotYet.layer_absent` / `NotYet.not_ported` (host residency boundary).
- **Exact `Owner` object-flag check (closing [NATIVE_PRIMITIVE_SETSCALE.md](NATIVE_PRIMITIVE_SETSCALE.md) section 4):**
  Verified directly against `Borderlands2.exe`'s own `ObjectFlags` name table, `BeginDeferredUpdateTransform` (and
  similarly `BeginDeferredReattach`) invokes `Owner.ForceUpdateComponents(false)` iff:
  `(Owner.bStatic || Owner.bTickIsDisabled) && !Owner.bDeleteMe && !Owner.HasAnyFlags(RF_PendingKill |
  RF_ClassDefaultObject | RF_ArchetypeObject)`
  where `RF_ClassDefaultObject` is bit 9 (`512`), `RF_ArchetypeObject` is bit 10 (`1024`), and `RF_PendingKill` is bit
  61 (matching [NATIVE_IS_TEMPLATE_FLAGS.md](NATIVE_IS_TEMPLATE_FLAGS.md)).
- **Layout-shift explanation (closing section 4):** The 16-byte shift between `class_layout.py` and `Borderlands2.exe`
  for `PrimitiveComponent.Scale` (and `CylinderComponent.CollisionHeight` / `CollisionRadius`) is caused by 16-byte
  SIMD alignment of the two `Matrix` fields on `PrimitiveComponent` (`_LocalToWorld` adds 8 bytes of alignment padding,
  and `CachedParentToWorld` adds another 8 bytes before `Translation` / `Rotation` / `Scale` / `Scale3D`).

### 5.2 Ownerless attached component: `UpdateTransform` across all 79 primitives (`L119`)

When `Owner == None && bAttached`, `BeginDeferredUpdateTransform` sets `bNeedsUpdateTransform = true` and tail-calls
virtual `UpdateTransform()` directly (it does **not** clear `bNeedsUpdateTransform`). A complete vtable scan of all
**79** native `PrimitiveComponent` subclasses in `Borderlands2.exe` finds **6** distinct implementations:

1. **`PrimitiveComponent.UpdateTransform`** (61 classes: `PrimitiveComponent`, `MeshComponent`, `CylinderComponent`,
   `SphereComponent`, `ArrowComponent`, `StaticMeshComponent`, and other standard primitives):
   - Calls `ActorComponent.UpdateTransform()` (empty no-op), `UpdateBounds()` (recomputes `Bounds`), and
     `UpdateRBTransform()` (PhysX rigid-body transform).
   - If `CollideActors && (Owner == None || Owner.bCollideActors) && Scene.GetCollisionHash() != None`, updates the
     component in the collision octree (removing it if outside world bounds `+-262144` units).
   - If visible (respecting `HiddenGame`, `Owner.IsHidden()`, detail mode, or `bCastHiddenShadow`), calls
     `Scene.UpdatePrimitiveTransform(this)` to update the render proxy.
   - Tail-calls `UpdateDecals()`.
2. **`SkeletalMeshComponent.UpdateTransform`** (6 classes: `SkeletalMeshComponent`, `GearboxSkeletalMeshComponent`,
   `CustomSkeletalMeshComponent`, `GearLikenessMeshComponent`, `WillowPreviewComponent`, `PerchPreviewComponent`):
   - Updates visibility-recency flag (`WorldInfo.TimeSeconds - 1.0 < LastRenderTime`), updates parent anim component
     transform and cloth/physics state if active, calls `PrimitiveComponent.UpdateTransform()`, calls
     `BeginDeferredUpdateTransform()` on each non-`None` entry in `Attachments`, updates bone-attached actors in
     `Owner.Attached` whose `BaseSkelComponent == this` (skipped when `Owner == None`), and updates dynamic render
     skinning/LOD data.
3. **`ParticleSystemComponent.UpdateTransform`** (1 class): runs only when active (`bIsActive`); if
   `bSkipUpdateDynamicDataDuringTick`, calls `UpdateBounds()`, `UpdateRBTransform()`, and `UpdateDecals()`; otherwise
   calls `PrimitiveComponent.UpdateTransform()` and enqueues render dynamic-data update.
4. **`DecalComponent.UpdateTransform`** (1 class): calls `PrimitiveComponent.UpdateTransform()`, then updates or
   re-projects decal geometry.
5. **`NxForceFieldComponent.UpdateTransform`** (5 classes): calls `PrimitiveComponent.UpdateTransform()`, then updates
   the PhysX force-field pose when active.
6. **`ApexComponentBase.UpdateTransform`** (5 classes): thunk directly to `PrimitiveComponent.UpdateTransform()`.

- **Port action (`L119`):** All 6 `UpdateTransform` bodies are read (zero `NotRead` remains). None fires any script
  event or loads any package when `Owner == None`; the work is bounds, render-scene, collision-octree, PhysX, decal,
  and attachment transform propagation. Reclassify `L119` from `NotYet.not_read` to `NotYet.not_ported` /
  `NotYet.layer_absent` (render/physics/bounds transform update, or allowed as a headless-presentation no-op when
  `Attachments` is empty and `HeadlessPresentation` is enabled, consistent with `ForceUpdateComponents`).

### 5.3 Owned static / non-ticking actor: `ForceUpdateComponents(false)` across all 322 actors (`L126`)

When `Owner != None` passes the static/tick/delete/object-flag predicate above, `BeginDeferredUpdateTransform` calls
`Owner.ForceUpdateComponents(false)` (`bCollisionUpdate = false`). A complete vtable scan of all **322** native
`Actor` subclasses finds **23** distinct implementations:

- **`Actor.ForceUpdateComponents(false)`** (263 native `Actor` classes): builds `ActorToWorld` from the actor's
  location, rotation, `DrawScale`, `DrawScale3D`, and `PrePivot` (plus optional root-motion delta), then for every
  non-`None` component in `Owner.Components` invokes `ActorComponent.UpdateComponent(WorldScene, Owner, ActorToWorld,
  RootMotionDelta, false)`:
  - Sets transient in-update flag (cleared on exit).
  - If already `bAttached`: if `bNeedsReattach` is set, detaches, clears `Scene` and `Owner`, and falls through to
    `ConditionalAttach`; else if `bNeedsUpdateTransform` is set, runs `ConditionalUpdateTransform` (which clears
    `bNeedsUpdateTransform`, calls `SetParentToWorld`, applies root motion, and calls `UpdateTransform()`).
  - If not `bAttached`: runs `ConditionalAttach` (clears `bNeedsReattach` and `bNeedsUpdateTransform`, assigns `Scene`
    and `Owner`, calls `SetParentToWorld`, attaches if `ShouldAttach()`).
  - Runs the post-update hook when `bCollisionUpdate == false`.
- **22 specialized overrides** (59 classes: `NavigationPoint` subtree, `Terrain`, `StaticMeshCollectionActor`,
  `BlockingMeshCollectionActor`, `WorldSoundManager`, `AkAmbientSound`, `SplineLoftActor`, `AmbientSound`, vehicles,
  and level-volume actors): either fast-path/skip on cached timestamp or wrap `Actor.ForceUpdateComponents` with
  class-specific render/audio/navigation-preview updates. None fires script events or loads packages.

- **Port action (`L126`):** `ForceUpdateComponents(false)` is already read and governed for headless runs in
  [NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md](NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md) section 5.15 and
  [NATIVE_L14_BLEED_OUT_RESPAWN.md](NATIVE_L14_BLEED_OUT_RESPAWN.md). Implementers should:
  1. Skip `ForceUpdateComponents` (allowing `Scale` and `bNeedsUpdateTransform = true` to commit) when `Owner` carries
     `RF_PendingKill`, `RF_ClassDefaultObject`, or `RF_ArchetypeObject`, or when `Owner.Components` has no non-`None`
     entries on a class inheriting `Actor.ForceUpdateComponents`.
  2. Otherwise reclassify `L126` from `NotYet.not_read` to `NotYet.not_ported` / `NotYet.layer_absent` (matching
     `Actor.SetHidden`'s `ForceUpdateComponents` refusal, or clearing `bNeedsUpdateTransform` under
     `HeadlessPresentation`).

---

## Live checks that would confirm these rules (bl-sdk, the RTSE way; none run, no session granted)

1. Call `BalancedActorAttributeContextResolver.GetAttributeContext` on a `WillowPlayerController` (not itself an
   `IBalancedActor`) possessing Maya's `WillowPlayerPawn`: expect Maya's pawn returned via `Controller.QueryInterface`.
2. Call `PawnInteractionProxy.SetHardAttach(false)` while based on Maya: expect `bHardAttach` to flip to `false`,
   `Base` to remain Maya, and `InteractionProxy.BaseChange` **not** to destroy the proxy (`bDeleteMe` stays `false`).
3. Call `SetCollisionSize` on a `PawnInteractionProxy` overlapping another player pawn: expect `Touching` to gain the
   overlapping pawn and `Touch` to fire on both actors; shrink radius below separation and expect `UnTouch` and removal
   from `Touching`.
4. Call `PrimitiveComponent.SetScale` on an attached component of a `bStatic` or `bTickIsDisabled` actor vs a CDO
   (`RF_ClassDefaultObject`): expect `bNeedsUpdateTransform` cleared after `ForceUpdateComponents(false)` on the live
   actor and left `true` on the CDO.
