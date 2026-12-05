# Native notes: ResourcePool, ResourcePoolManager, and combat pool gaps

AI-assisted (Antigravity).

Own-words behavioural notes closing every remaining behavioural `NotRead` stop in `crates/ow-combat/src/hit/pools.rs`
(14 `NotRead` sites) and `crates/ow-world/src/pools.rs` (8 `NotRead` sites), from static native analysis of
`Borderlands2.exe` and cooked package inspection of all 9 installed packages (`Core.upk`, `Engine.upk`,
`GameFramework.upk`, `GFxUI.upk`, `IpDrv.upk`, `OnlineSubsystemSteamworks.upk`, `Startup.upk`, `WillowGame.upk`,
`Sanctuary_P.upk`).

**Verification status:** every rule in this document is **`UNVERIFIED` in game** until confirmed with a live `bl-sdk`
session (section 6).

---

## 0. Complete 22-site `NotRead` disposition map

### 0.1 `crates/ow-combat/src/hit/pools.rs` (14 sites)

| Line | Current `NotRead` site | Disposition | Section / replacement rule |
|---:|---|---|---|
| 83 | `reset_idle_timer`: unknown `ResourcePool` subclass | **CLOSED** | §1.1: Complete 5-class `ResourcePool` census; 4 classes are empty no-ops, only `WillowGame.ShieldResourcePool` overrides the post-stamp hook. |
| 134 | `SHIELD_NOT_LOADED`: unloaded/failed/short object in shield hook | **KEEP** | VM loader/residency guard (not unread native behaviour). |
| 201 | `SHIELD_NO_DEFINITION`: `ShieldResourcePool` with `ShieldDef == None` | **CLOSED** | §1.2: Native dereferences `ShieldDef` without a null check (fatal crash); treat as `VmError::Script` (invalid data), not `NotRead`. |
| 514 | `ApplyCharacterClassStartingValues`: duplicate resource in plan (`CreatePool` reinitialise flag unknown) | **CLOSED** | §2.3: Every `CreatePool` call in `Controller` and `WillowPlayerController` `ApplyCharacterClassStartingValues` passes `bReinitializeExistingPool = false`; duplicate returns an invalid `ResourcePoolReference` without modifying the existing pool. |
| 524 | `ApplyCharacterClassStartingValues`: pool class lacks `InitializeAuthoritative` | **CLOSED** | §2.4: Align preflight with `ow-world/src/pools.rs` (`create_pool_at_index`): `InitializeAuthoritative` is only invoked on an authoritative manager, and a synthetic pool class missing that event is a `VmError::Script` schema error rather than unread native behaviour. |
| 561 | `ApplyCharacterClassStartingValues`: non-authoritative manager or no manager and none spawned (`NATIVE_CLASS_STARTING_VALUES.md` open question 3) | **CLOSED** | §2.5: No refusal; `CreatePool` returns an invalid `ResourcePoolReference` when the manager is absent/non-authoritative, which is stored into any named reference field whose definition is set while leaving `ResourcePoolManager` unchanged; `WillowPlayerController`'s own tail is gated by `Role == ROLE_Authority`. |
| 767 | `GetExpLevel` on a `WillowPawn` that is not a `WillowAIPawn` | **CLOSED** | §4.1: Complete 5-class `WillowPawn` census; `WillowPlayerPawn` reads `WillowPlayerReplicationInfo.ExpLevel` (falling back to `DrivenVehicle.PlayerReplicationInfo`, or `0` if neither is a `WillowPlayerReplicationInfo`); all three AI/turret classes read `ExpLevel`. |
| 825 | `IsStaggered` S1: unloaded receiver handle | **KEEP** | VM loader/residency guard. |
| 834 | `IsStaggered` S1: slotless stand-in receiver | **KEEP** | VM loader/residency guard. |
| 844 | `IsStaggered` S2: subclasses of `WillowPawn` / `WillowAIPawn` (used at lines 857 and 880) | **CLOSED** | §4.2: Complete 5-class `WillowPawn` census; `WillowPawn` and `WillowPlayerPawn` both return `false`; `WillowAIPawn`, `WillowAICranePawn`, and `DeployableTurretActor` all return `StaggerState.bIsStaggered`. |
| 928 | `DropCombatPerch` D1: unloaded receiver handle | **KEEP** | VM loader/residency guard. |
| 932 | `DropCombatPerch` D1: slotless stand-in receiver | **KEEP** | VM loader/residency guard. |
| 942 | `DropCombatPerch` D2: native descendants of `WillowAIPawn` | **CLOSED** | §4.3: Complete 3-class `WillowAIPawn` census (`WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor`); all three share one implementation. |
| 969 | `DropCombatPerch` D3 (`PERCH_DROP`): active drop when `Role == ROLE_Authority && PerchProjectile != None && bPerchAttached` | **CLOSED** | §4.3: Full native drop sequence read (spawn `PerchProjectile.ProjectileClass`, clear `PerchState.AttachmentName`, detach perch and clear `bPerchAttached`, initialise and launch projectile, reposition to `'CombatPerch'` instance data if present, clear `PerchProjectile`). Projectile init boundary maps to `NotYet { LayerAbsent("projectile initialization") }` until projectile natives are ported. |

### 0.2 `crates/ow-world/src/pools.rs` (8 sites)

| Line | Current `NotRead` site | Disposition | Section / replacement rule |
|---:|---|---|---|
| 627 | `current_hook_refusal`: `ResourcePool.SetCurrentValue` "current value changed" hook on subclasses outside `KNOWN_HOOK_CLASSES` | **CLOSED** | §1.1: `SetCurrentValue` and `ResetIdleTimer` invoke the **exact same virtual hook** across all 5 `ResourcePool` subclasses. Four classes (`ResourcePool`, `HealthResourcePool`, `AmmoResourcePool`, `ExperienceResourcePool`) are empty no-ops; **`ShieldResourcePool` runs the shield-primed hook on `SetCurrentValue` as well** (correcting `KNOWN_HOOK_CLASSES` in `ow-world/src/pools.rs`). |
| 1306 | `query_pool`: `Resource.ResourceContextResolver` is not `ControllerAttributeContextResolver` | **CLOSED** | §3.2: `ResourcePoolAttributeContextResolver` and `WeaponResourcePoolAttributeContextResolver` dispatch `Resource.ResourceContextResolver.ResolveContext` generically across all attribute context resolvers. |
| 1318 | `query_pool`: resolved owner is not a `Controller` (or lacks `ResourcePoolManager`) | **CLOSED** | §3.1–3.2: Complete `IResourcePoolProvider` census across all 9 packages (3 native trees: `Controller`, `GameReplicationInfo`, `WillowVehicleBase`/`WillowVehicle`). Any non-provider owner returns `None` (no refusal); `WillowVehicleBase` / `WillowWeaponPawn` returns `None`; `Controller`, `GameReplicationInfo`, and `WillowVehicle` resolve through their `ResourcePoolManager` (with `Controller` vehicle fallback). |
| 1458 | `RESET_IDLE_TIMER`: `ResetIdleTimerOff` service handler not installed | **KEEP** | Internal VM service-wiring guard (not unread native behaviour). |
| 1492 | `ResourcePoolManager.CreatePoolAtIndex` called with `Mgr == None` | **CLOSED** | §2.1: When `PoolDef != None`, invokes `CreateResourcePoolManagerIfNecessary(Mgr, ActorOwner)`, writes back `out Mgr`, and calls `InternalCreatePoolAtIndex` if a manager now exists; when `PoolDef == None`, returns `None` without spawning a manager. |
| 1525 | `ResourcePoolManager.DeletePool(Mgr, PoolRef)` when `Mgr != PoolRef.PoolManager` | **CLOSED** | §2.2: Resolves `PoolRef` via `PoolRef.PoolManager` to obtain `Resource = pool.Definition.Resource`, then looks up `Resource` in `Mgr`'s resource-to-slot map and deletes that slot from `Mgr` (leaving `PoolRef.PoolManager` untouched). |
| 1656 | `VEHICLE_POOL_LOOKUP`: `Controller.GetResourcePoolForResourceDefinition` when `Controller.Pawn` is set (`bCreate == false` or miss path) | **CLOSED** | §3.3: Complete `Controller` lookup order read; falls back to `Pawn.GetResourcePoolForResourceDefinition(Resource, bCreate = false)` only when `Pawn` is an `Engine.Vehicle` implementing `IResourcePoolProvider` (`WillowVehicle` reads its `ResourcePoolManager` without creating; `WillowVehicleBase` / `WillowWeaponPawn` returns invalid; plain `Vehicle` / `SVehicle` is skipped). |
| 1700 | `VEHICLE_POOL_LOOKUP`: second check site in `Controller.GetResourcePoolForResourceDefinition` | **CLOSED** | §3.3: Same rule as line 1656. |

**Summary:** 17 of 22 `NotRead` sites are **CLOSED** by native analysis (leaving only 5 loader/residency/service-wiring
guards: `hit/pools.rs` lines 134, 825, 834, 928, 932 and `ow-world/src/pools.rs` line 1458 — 6 total guard lines, 16
distinct behavioural sites; note line 844 is a shared constant referenced at lines 857 and 880, and lines 1656 and 1700
share `VEHICLE_POOL_LOOKUP`).

---

## 1. `ResourcePool` post-stamp hook (`ResetIdleTimer` and `SetCurrentValue`)

### 1.1 Complete 5-class `ResourcePool` census and shared virtual hook (`UNVERIFIED` in game)

Across all 9 cooked packages, `Engine.ResourcePool` has exactly 5 classes (base plus 4 subclasses):

1. `Engine.ResourcePool`
2. `Engine.HealthResourcePool`
3. `WillowGame.AmmoResourcePool`
4. `WillowGame.ExperienceResourcePool`
5. `WillowGame.ShieldResourcePool`

Both `ResourcePool.ResetIdleTimer` and `ResourcePool.SetCurrentValue` (after `SetCurrentValue` clamps and stores the
new `CurrentValue`) invoke the **exact same virtual post-stamp hook** on `self` (there is no separate
"current-value-changed" virtual distinct from the idle-reset hook):

- **`Engine.ResourcePool`**, **`Engine.HealthResourcePool`**, **`WillowGame.AmmoResourcePool`**, and
  **`WillowGame.ExperienceResourcePool`** (and any script-only subclass of these four): all share the same empty no-op
  hook implementation.
- **`WillowGame.ShieldResourcePool`** (and any script-only subclass of it): overrides this hook to run the
  shield-primed update (already documented in `NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md` and implemented for
  `ResetIdleTimer` in `crates/ow-combat/src/hit/pools.rs`).

**Important correction for `crates/ow-world/src/pools.rs`:**
- `ow-world/src/pools.rs` previously placed `WillowGame.ShieldResourcePool` in `KNOWN_HOOK_CLASSES` as an empty no-op
  for `SetCurrentValue`, while refusing `AmmoResourcePool` and `ExperienceResourcePool` with `NotRead`.
- Native behaviour is the reverse:
  - `AmmoResourcePool` and `ExperienceResourcePool` are **empty no-ops** on both `ResetIdleTimer` and `SetCurrentValue`.
  - `ShieldResourcePool` **must run the shield-primed hook** on **both** `ResetIdleTimer` and `SetCurrentValue`!
- **ParityMode::Off contract:**
  - `ResetIdleTimer` and `SetCurrentValue` share one post-stamp hook dispatch:
    - For `ResourcePool`, `HealthResourcePool`, `AmmoResourcePool`, and `ExperienceResourcePool` (or script-only
      descendants): no-op.
    - For `ShieldResourcePool` (or script-only descendants): invoke the `ResetIdleTimerOff` / shield-primed hook
      handler (via the existing `ResetIdleTimerOff` service seam in `ow-world`, keeping the `RESET_IDLE_TIMER`
      service-wiring guard at `ow-world/src/pools.rs:1458` when `ow-combat` has not registered the handler).
    - Because `SetCurrentValue` invokes this hook after writing `CurrentValue`, any shield-primed side effects (such
      as clearing `bPrimed` or dispatching `OnShieldDepleted`) occur under the same rules already established for
      `ResetIdleTimer`.

### 1.2 `ShieldResourcePool` hook with `ShieldDef == None` (`SHIELD_NO_DEFINITION`, `UNVERIFIED` in game)

In the `ShieldResourcePool` post-stamp hook:
- When `AssociatedShield` is non-null, native reads `AssociatedShield.ShieldDef` and immediately dereferences it to
  inspect `ShieldPrimeMechanism` **with no null guard**.
- A `Shield` instance with `ShieldDef == None` would crash in native code.
- **ParityMode::Off contract:** replace `NotRead` (`SHIELD_NO_DEFINITION` at `hit/pools.rs:201`) with
  `VmError::Script` (malformed shield object missing `ShieldDef`). The loader/residency guard `SHIELD_NOT_LOADED` at
  line 134 stays unchanged.

---

## 2. `ResourcePoolManager` and `ApplyCharacterClassStartingValues` gaps

### 2.1 `ResourcePoolManager.CreatePoolAtIndex(out Mgr, ActorOwner, PoolDef, Index, GUID)` with `Mgr == None` (`UNVERIFIED` in game)

Native execution order for `CreatePoolAtIndex`:
1. If `PoolDef == None`: return `None` immediately (do **not** spawn a manager and do **not** modify `out Mgr`).
2. Otherwise, call `CreateResourcePoolManagerIfNecessary(out Mgr, ActorOwner)` (`ensure_manager`), writing any newly
   spawned `ResourcePoolManager` back into the `out Mgr` parameter.
3. If `Mgr` is still `None` after `ensure_manager` (for example, `ActorOwner` is null or non-authoritative, or no
   world exists): return `None`.
4. Otherwise, call `Mgr.InternalCreatePoolAtIndex(PoolDef, Index, GUID)` and return its result.

- **ParityMode::Off contract:** lift the `NotRead` at `ow-world/src/pools.rs:1492` by running `ensure_manager` when
  `PoolDef.is_some()` and writing the resulting `Mgr` back to the `out` parameter before delegating to
  `create_pool_at_index`.

### 2.2 `ResourcePoolManager.DeletePool(Mgr, PoolRef)` when `Mgr != PoolRef.PoolManager` (`UNVERIFIED` in game)

Native execution order for `DeletePool(Mgr, PoolRef)`:
1. Gate: require `Mgr != None` and `Mgr.Role == ROLE_Authority`. Otherwise no-op.
2. Resolve `PoolRef` through **`PoolRef.PoolManager`** (not `Mgr`):
   - Require `PoolRef.PoolManager != None`, `PoolRef.PoolIndexInManager < 16`, the slot in `PoolRef.PoolManager` holds a
     non-null `ResourcePool`, and that pool's `PoolGUID` matches `PoolRef.PoolGUID`.
   - Require `pool.Definition != None` and `pool.Definition.Resource != None`.
   - Otherwise no-op.
3. Read `Resource = pool.Definition.Resource`.
4. Look up `Resource` in **`Mgr`'s** resource-to-slot map.
   - If `Mgr` has a slot mapped to `Resource`, call `Mgr.DeletePoolAtIndex(slot)`.
   - If `Mgr` does not hold a pool for `Resource`, no-op.
   - `PoolRef.PoolManager` itself is never mutated when `PoolRef.PoolManager != Mgr`.

- **ParityMode::Off contract:** lift the `NotRead` at `ow-world/src/pools.rs:1525`. Resolve `PoolRef` against
  `PoolRef.PoolManager`, extract `Resource = pool.Definition.Resource`, and if `Mgr` has a pool mapped to `Resource`,
  delete that slot from `Mgr` via `delete_pool_at_index`.

### 2.3 `ApplyCharacterClassStartingValues` duplicate resource (`bReinitializeExistingPool`, `UNVERIFIED` in game)

In both `Controller.ApplyCharacterClassStartingValues` and `WillowPlayerController.ApplyCharacterClassStartingValues`:
- Every single call to `ResourcePoolManager.CreatePool` passes **`bReinitializeExistingPool = false`** (this covers
  all 6 call sites: the `StartingValues.ResourcePools` loop, `AccuracyPoolDefinition`,
  `OffHandAccuracyPoolDefinition`, `ExperiencePoolDefinition`, `SkillCooldownPoolDefinition`, and
  `MeleeSkillCooldownPoolDefinition`).
- In `ResourcePoolManager.CreatePool(out Mgr, ActorOwner, PoolDef, bReinitializeExistingPool)`:
  - When an existing slot in `Mgr` already holds a pool whose `Definition` equals `PoolDef` or whose
    `Definition.Resource` equals `PoolDef.Resource`, and `bReinitializeExistingPool == false`, `CreatePool` leaves the
    existing pool untouched and returns an **invalid `ResourcePoolReference`** (`PoolManager = None`,
    `PoolIndexInManager = 255`, `PoolGUID = 255`, `Data = None`).
- Therefore, when two definitions in `ApplyCharacterClassStartingValues` name the same `Resource`:
  - The first definition creates and registers the pool normally.
  - The second definition's `CreatePool(..., false)` leaves the existing pool untouched and returns an invalid
    `ResourcePoolReference`.
  - If the second definition is in `StartingValues.ResourcePools`, that invalid reference is discarded.
  - If the second definition is one of the five named fields (`AccuracyPoolDefinition`,
    `OffHandAccuracyPoolDefinition`, `ExperiencePoolDefinition`, `SkillCooldownPoolDefinition`,
    `MeleeSkillCooldownPoolDefinition`), that invalid reference is stored into the corresponding reference field
    (`AccuracyPool`, `OffHandAccuracyPool`, `ExpPool`, `SkillCooldownPool`, `MeleeSkillCooldownPool`).

- **ParityMode::Off contract:** remove the duplicate-resource `NotRead` at `hit/pools.rs:514` and execute each
  `CreatePool(..., false)` step in order, storing any invalid reference returned for duplicate named definitions.

### 2.4 `ApplyCharacterClassStartingValues` missing `InitializeAuthoritative` (`UNVERIFIED` in game)

- Every stock `ResourcePool` subclass inherits `event InitializeAuthoritative(ResourcePoolDefinition, Actor)` from
  `Engine.ResourcePool`.
- `InternalCreatePoolAtIndex` only invokes `InitializeAuthoritative` when `Mgr.Role == ROLE_Authority`; on a
  non-authoritative manager it only writes `pool.Definition = PoolDef`.
- When `Mgr.Role == ROLE_Authority`, `ow-world/src/pools.rs` (`create_pool_at_index`) looks up `InitializeAuthoritative`
  via `find_script` and returns `VmError::Script` if a synthetic class omits it.
- **ParityMode::Off contract:** replace the `NotRead` at `hit/pools.rs:524` with the same `VmError::Script` check
  (only when creation will actually run on an authoritative manager, matching `ow-world/src/pools.rs`), while keeping
  the `NotPorted` guard if a synthetic class declares `InitializeAuthoritative` as an unbound native.

### 2.5 `ApplyCharacterClassStartingValues` non-authoritative or unspawned manager (open question 3 of `NATIVE_CLASS_STARTING_VALUES.md`, `UNVERIFIED` in game)

Native execution of `ApplyCharacterClassStartingValues` has **no** upfront refusal when `ResourcePoolManager` is
non-authoritative or cannot be spawned:

1. **`Controller.ApplyCharacterClassStartingValues(StartingValues)`** runs unconditionally (it does **not** gate on
   `Controller.Role == ROLE_Authority`):
   - Calls `ResourcePoolManager.Reset(this.ResourcePoolManager)` (no-op if `Mgr == None` or `Mgr.Role != ROLE_Authority`).
   - If `StartingValues != None`:
     - Loops over `StartingValues.ResourcePools` and calls `CreatePool(out this.ResourcePoolManager, this, def, false)`.
       When `Mgr` cannot be spawned or `Mgr.Role != ROLE_Authority`, each call returns an invalid reference and leaves
       `Mgr` unchanged.
     - If `StartingValues.AccuracyPoolDefinition != None`: assigns
       `this.AccuracyPool = CreatePool(out this.ResourcePoolManager, this, AccuracyPoolDefinition, false)` (storing an
       invalid reference when creation fails; leaving `AccuracyPool` untouched when `AccuracyPoolDefinition == None`).
     - If `StartingValues.OffHandAccuracyPoolDefinition != None`: assigns
       `this.OffHandAccuracyPool = CreatePool(out this.ResourcePoolManager, this, OffHandAccuracyPoolDefinition, false)`.
2. **`WillowPlayerController.ApplyCharacterClassStartingValues(StartingValues)`**:
   - First calls `Controller.ApplyCharacterClassStartingValues(StartingValues)` (above).
   - Then checks **`this.Role == ROLE_Authority`**:
     - If **not** authoritative: returns immediately (does **not** touch `ExpPool`, `SkillCooldownPool`, or
       `MeleeSkillCooldownPool`, and does **not** fire the trailing skill-cooldown update event).
     - If authoritative:
       - When `this.PlayerClass != None`, for each non-null definition among `ExperiencePoolDefinition`,
         `SkillCooldownPoolDefinition`, and `MeleeSkillCooldownPoolDefinition`, calls
         `CreatePool(out this.ResourcePoolManager, this, def, false)` and stores the returned reference (valid or
         invalid, e.g., if `this.ResourcePoolManager` is an already-existing non-authoritative manager or spawning
         failed because no world exists) into `ExpPool`, `SkillCooldownPool`, or `MeleeSkillCooldownPool` respectively.
       - Fires the trailing script event (`UpdateSkillCooldownPool` / player-controller cooldown refresh documented in
         `NATIVE_CLASS_STARTING_VALUES.md`).

- **ParityMode::Off contract:** remove `check_creation`'s `NotRead` at `hit/pools.rs:561` and follow the exact
  authority and write-through rules above (retaining preflight validation of field types and loaded definitions).

---

## 3. `IResourcePoolProvider`, vehicle pool fallback, and `ResourcePoolAttributeContextResolver`

### 3.1 Complete `IResourcePoolProvider` census across all 9 packages (`UNVERIFIED` in game)

Across all 9 cooked packages, exactly **3 native class trees** implement `Engine.IResourcePoolProvider`:

1. **`Engine.Controller`** (and all subclasses, including `PlayerController`, `WillowPlayerController`, `AIController`,
   `GearboxMind`, `WillowMind`):
   - Implements `GetResourcePoolForResourceDefinition(Resource, bCreate)` as detailed in §3.3 (controller's
     `ResourcePoolManager`, then driven vehicle fallback with `bCreate = false`, then creation on controller's manager
     when `bCreate == true`).
2. **`Engine.GameReplicationInfo`** (and all subclasses, including `WillowGameReplicationInfo`):
   - If `Resource == None`: returns an invalid `ResourcePoolReference`.
   - If `this.ResourcePoolManager == None && !bCreate`: returns an invalid reference without spawning a manager.
   - Otherwise, calls `ensure_manager(out this.ResourcePoolManager, this)` and looks up `Resource` in
     `this.ResourcePoolManager`. If a valid pool is found, returns it.
   - Otherwise, if `bCreate == true`, creates the pool via
     `CreatePool(out this.ResourcePoolManager, this, Resource.DefaultResourcePoolDefinition, false)` and returns the
     result.
3. **`WillowGame.WillowVehicleBase`** (and subclasses):
   - **`WillowGame.WillowVehicleBase`** and **`WillowGame.WillowWeaponPawn`** (its non-`WillowVehicle` subclass):
     always return an **invalid `ResourcePoolReference`** (do not own a `ResourcePoolManager`).
   - **`WillowGame.WillowVehicle`** (and all 5 subclasses: `WillowVehicle_ChopperVehicle`,
     `WillowVehicle_FlyingVehicle`, `WillowVehicle_Tank`, `WillowVehicle_Turret`, `WillowVehicle_WheeledVehicle`):
     - If `Resource == None`: returns an invalid reference.
     - If `this.ResourcePoolManager == None && !bCreate`: returns an invalid reference without spawning a manager.
     - Otherwise, ensures `this.ResourcePoolManager` (with `this` as `ActorOwner`) and looks up `Resource`. If valid,
       returns it.
     - Otherwise, if `bCreate == true`, creates the pool via
       `CreatePool(out this.ResourcePoolManager, this, Resource.DefaultResourcePoolDefinition, false)` and returns it.

Plain `Engine.Vehicle` and `Engine.SVehicle` do **not** implement `IResourcePoolProvider`.

### 3.2 `ResourcePoolAttributeContextResolver` and `WeaponResourcePoolAttributeContextResolver` (`query_pool`, `UNVERIFIED` in game)

Native execution of `ResourcePoolAttributeContextResolver.ResolveContext(ContextObject)` (and its subclass
`WeaponResourcePoolAttributeContextResolver`):

1. Select `Resource`:
   - On `ResourcePoolAttributeContextResolver`: `Resource = this.ResourceDefinition`.
   - On `WeaponResourcePoolAttributeContextResolver`: cast `ContextObject` to `WillowGame.WillowWeapon`; if the cast
     succeeds and the weapon's off-hand flag (`bIsOffHand`) is set, select `Resource = this.OffHandResourceDefinition`;
     otherwise select `Resource = this.ResourceDefinition`.
   - If `Resource == None`: return `None`.
2. Resolve owner via `Resource.ResourceContextResolver`:
   - Read `OwnerResolver = Resource.ResourceContextResolver`. If `OwnerResolver == None`: return `None`.
   - Call `Owner = OwnerResolver.ResolveContext(ContextObject)` generically across **any** `AttributeContextResolver`
     subclass (not restricted to `ControllerAttributeContextResolver`).
   - If `Owner == None`: return `None`.
3. Cast `Owner` to `Engine.IResourcePoolProvider`:
   - If `Owner` does **not** implement `IResourcePoolProvider` (i.e., is outside the 3 class trees in §3.1): return
     **`None`** (not an error, not a refusal).
4. Call `PoolRef = Owner.GetResourcePoolForResourceDefinition(Resource, bCreate = true)` and return the resolved
   `ResourcePool` object (`PoolRef.Data`) if `PoolRef.PoolManager != None`, else `None`.

- **ParityMode::Off contract for `crates/ow-world/src/pools.rs` (`query_pool`, lines 1306 and 1318):**
  - Lift both `NotRead` refusals:
    1. Dispatch `Resource.ResourceContextResolver` through the attribute context-resolver machinery (`ow-attr`) rather
       than refusing non-`ControllerAttributeContextResolver` resolvers (and support
       `WeaponResourcePoolAttributeContextResolver`'s `OffHandResourceDefinition` selection when called through that
       resolver).
    2. For `Owner`:
       - If `Owner` is not an `IResourcePoolProvider` (not a `Controller`, `GameReplicationInfo`, or
         `WillowVehicleBase` subclass), return `Ok(None)`.
       - If `Owner` is a `WillowVehicleBase` that is not a `WillowVehicle` (e.g. `WillowWeaponPawn`), return
         `Ok(None)`.
       - If `Owner` is a `Controller`, `GameReplicationInfo`, or `WillowVehicle`, read its `ResourcePoolManager` (plus
         `Controller`'s driven-`WillowVehicle` fallback from §3.3) and return the matching `ResourcePool` if present.
    3. **Read-only query boundary note:** `EngineQuery::ResourcePool` in `ow-attr` / `ow-world` runs on an immutable
       `&ObjectSpace` / `&RefCell<PoolMaps>` without mutating the heap or spawning managers, whereas native
       `ResolveContext` passes `bCreate = true` (lazily spawning a `ResourcePoolManager` and creating the default pool
       if missing and authoritative). When an existing pool is already present on the provider's manager (the normal
       case after `ApplyCharacterClassStartingValues` / pawn init), the read-only lookup returns the exact same pool.
       If the provider has authority and lacks the pool while `Resource.DefaultResourcePoolDefinition != None`, a
       strict Off read-only query should either lazily create through a mutable seam when available or explicitly
       document/guard the missing-pool creation boundary rather than mislabelling it `NotRead`.

### 3.3 `Controller.GetResourcePoolForResourceDefinition(Resource, bCreate)` vehicle fallback (`VEHICLE_POOL_LOOKUP`, `UNVERIFIED` in game)

Native execution order of `Controller.GetResourcePoolForResourceDefinition(Resource, bCreate)`:

1. Initialize result `PoolRef` to invalid (`PoolManager = None`, `PoolIndexInManager = 255`, `PoolGUID = 255`,
   `Data = None`).
2. If `Resource == None`: return invalid.
3. If `this.ResourcePoolManager == None && !bCreate`: return invalid immediately (note: does **not** check the driven
   vehicle when the controller has no `ResourcePoolManager` and `bCreate == false`).
4. Call `ensure_manager(out this.ResourcePoolManager, this)`.
5. If `this.ResourcePoolManager != None`: look up `Resource` in `this.ResourcePoolManager`. If the resulting `PoolRef`
   resolves to a live slot matching `PoolGUID`, return it immediately.
6. **Vehicle fallback:** if `this.Pawn != None`:
   - Check whether `this.Pawn` is an `Engine.Vehicle` (or subclass) **and** implements `Engine.IResourcePoolProvider`.
   - If both hold (i.e., `this.Pawn` is a `WillowVehicleBase` subclass):
     - Call `Pawn.GetResourcePoolForResourceDefinition(Resource, bCreate = false)`:
       - For `WillowVehicle` (and its 5 subclasses): looks up `Resource` in `Pawn.ResourcePoolManager` without
         spawning a manager or creating a new pool.
       - For `WillowVehicleBase` / `WillowWeaponPawn`: returns invalid.
     - If the returned `PoolRef` resolves to a live slot matching `PoolGUID`, return it immediately.
   - If `this.Pawn` is not an `Engine.Vehicle` (e.g. a normal `WillowPlayerPawn` or `WillowAIPawn`) or does not
     implement `IResourcePoolProvider` (e.g. plain `Engine.Vehicle` / `Engine.SVehicle`), skip this step.
7. **Creation fallback:** if `bCreate == true`:
   - Call `CreatePool(out this.ResourcePoolManager, this, Resource.DefaultResourcePoolDefinition, false)` and return
     its result.
8. Otherwise return invalid.

- **ParityMode::Off contract:** remove `VEHICLE_POOL_LOOKUP` `NotRead` at `ow-world/src/pools.rs` lines 1656 and 1700.
  Implement step 6 directly: when `Controller.Pawn` is a `WillowVehicle` subclass, look up `Resource` in
  `Pawn.ResourcePoolManager` with `bCreate = false`; for any other pawn class (including `WillowPlayerPawn`,
  `WillowAIPawn`, `WillowVehicleBase`, `WillowWeaponPawn`, `Vehicle`, `SVehicle`), the vehicle fallback yields no pool
  and falls through to step 7 (`bCreate`) or returns invalid.

---

## 4. `WillowPawn` pool and combat helpers in `crates/ow-combat/src/hit/pools.rs`

### 4.1 `WillowPawn.GetExpLevel()` — complete 5-class census (`UNVERIFIED` in game)

Across all 9 cooked packages, `WillowGame.WillowPawn` has exactly 5 classes (base plus 4 subclasses):

1. **`WillowGame.WillowPawn`**: abstract pure virtual (`IBalancedActor::GetExpLevel`). A direct bare `WillowPawn`
   instance cannot execute this in native (treat as `VmError::Script` if ever invoked on a bare abstract `WillowPawn`).
2. **`WillowGame.WillowPlayerPawn`** (and script-only subclasses):
   - Reads `PRI = this.PlayerReplicationInfo` cast to `WillowGame.WillowPlayerReplicationInfo`.
   - If `PRI == None` and `this.DrivenVehicle != None`: reads `PRI = this.DrivenVehicle.PlayerReplicationInfo` cast to
     `WillowGame.WillowPlayerReplicationInfo`.
   - If `PRI != None`: returns `PRI.ExpLevel` (`IntProperty`).
   - Otherwise: returns **`0`**.
3. **`WillowGame.WillowAIPawn`**, **`WillowGame.WillowAICranePawn`**, **`WillowGame.DeployableTurretActor`** (and
   script-only subclasses):
   - All three share the same implementation returning `this.ExpLevel` (`IntProperty`).

- **ParityMode::Off contract:**
  - Lift the `NotRead` at `hit/pools.rs:767`.
  - Also bind `WillowGame.WillowPlayerPawn.GetExpLevel` (same shared exec as `WillowPawn.GetExpLevel` and
    `WillowAIPawn.GetExpLevel`).
  - Dispatch by receiver class across the complete 5-class census above.

### 4.2 `WillowPawn.IsStaggered()` — complete 5-class census (`UNVERIFIED` in game)

Across all 5 `WillowPawn` classes in the 9 cooked packages:

1. **`WillowGame.WillowPawn`** and **`WillowGame.WillowPlayerPawn`** (and script-only subclasses):
   - Both share the same implementation returning **`false`**.
2. **`WillowGame.WillowAIPawn`**, **`WillowGame.WillowAICranePawn`**, and **`WillowGame.DeployableTurretActor`** (and
   script-only subclasses):
   - All three share the same implementation returning **`this.StaggerState.bIsStaggered`** (`BoolProperty`).

- **ParityMode::Off contract:** remove `S2` (`NotRead` at `hit/pools.rs:844`, referenced at lines 857 and 880). Any
  `WillowAIPawn` subclass returns `StaggerState.bIsStaggered`; any other `WillowPawn` subclass (including
  `WillowPlayerPawn`) returns `false`. Loader/residency guards `S1` (lines 825 and 834) remain unchanged.

### 4.3 `WillowAIPawn.DropCombatPerch()` — complete 3-class census and full drop body (`UNVERIFIED` in game)

Across all 9 cooked packages, `WillowGame.WillowAIPawn` has exactly 3 classes (`WillowAIPawn`, `WillowAICranePawn`,
`DeployableTurretActor`). All three share **one single implementation** of `DropCombatPerch()`.

Full native execution order of `DropCombatPerch()`:

1. **Entry guard:** require `this.Role == ROLE_Authority && this.PerchProjectile != None && this.bPerchAttached`. If
   any condition is false, return immediately (no-op).
2. **Spawn projectile:** spawn an actor of class `this.PerchProjectile.ProjectileClass` at `(this.Location,
   this.Rotation)` (all other spawn options null/false). If spawning fails (`proj == None`), return immediately (all
   perch fields remain untouched).
3. **Clear attachment name & detach perch:**
   - Clear `this.PerchState.AttachmentName = None`.
   - Run the pawn's `UpdatePerchAttachment` helper:
     - Computes `want_attached = (PerchState.AttachmentName != None)` (here `false`).
     - If `want_attached == bPerchAttached` or `this.Mesh == None`, returns early without changing `bPerchAttached`.
     - Otherwise (since `want_attached == false` and `bPerchAttached == true` and `Mesh != None`), removes the
       `'CombatPerch'` entry from the pawn's instance data (detaching the attached perch actor/component) and sets
       `this.bPerchAttached = false`.
4. **Initialise and launch projectile:**
   - Read `exp_level = this.GetExpLevel()` (`this.ExpLevel` on all 3 AI pawn classes).
   - Call `proj.InitFromDefinition(this.PerchProjectile, exp_level)`.
   - Compute the pawn's forward unit vector from `this.Rotation` (`(cos(Yaw)*cos(Pitch), sin(Yaw)*cos(Pitch),
     sin(Pitch))`), scale by `100.0`, and call `proj.Init(launch_velocity)`.
5. **Reposition projectile to `'CombatPerch'` instance data (if present):**
   - Query the pawn's instance data for identifier `'CombatPerch'`.
   - If an entry is found:
     - If the entry holds an actor, read that actor's `Location` and `Rotation`; otherwise if it holds a primitive
       component, read that component's world location and rotation.
     - Move and rotate `proj` to that location and rotation.
6. **Clear `PerchProjectile`:** set `this.PerchProjectile = None`.

- **ParityMode::Off contract:**
  - Lift `D2` (`NotRead` at `hit/pools.rs:942`) — all 3 `WillowAIPawn` classes share this exact body.
  - Replace `D3` (`PERCH_DROP` `NotRead` at `hit/pools.rs:969`):
    - If `WillowProjectile.InitFromDefinition` / `WillowProjectile.Init` are not yet ported in the host, refuse the
      active-drop branch cleanly with **`NotYet { LayerAbsent("projectile initialization") }`** (or `NotPorted`) before
      mutating pawn state, rather than `NotRead` — the native behaviour of `DropCombatPerch` itself is now completely
      read.
    - Once projectile initialisation natives are available, execute steps 2–6 directly.
  - Loader/residency guards `D1` (lines 928 and 932) remain unchanged.

---

## 5. Synthetic test plan (for the follow-up implementation lane)

1. **`ResourcePool` post-stamp hook (`ResetIdleTimer` and `SetCurrentValue`):**
   - `AmmoResourcePool` and `ExperienceResourcePool`: both `ResetIdleTimer` and `SetCurrentValue` succeed as no-ops
     with zero `NotRead` refusals.
   - `ShieldResourcePool`: `SetCurrentValue` invokes the shield-primed hook (same behaviour as `ResetIdleTimer`),
     updating primed state / firing `OnShieldDepleted` when depleted.
   - `ShieldResourcePool` with `AssociatedShield != None` and `ShieldDef == None`: returns `VmError::Script` (not
     `NotRead`).
2. **`ResourcePoolManager` and `ApplyCharacterClassStartingValues`:**
   - `CreatePoolAtIndex(Mgr = None, Owner = auth, PoolDef = valid, 0, 1)`: spawns a `ResourcePoolManager`, writes it
     back to `out Mgr`, and creates the pool at slot 0.
   - `CreatePoolAtIndex(Mgr = None, Owner = auth, PoolDef = None, 0, 1)`: returns `None` and leaves `Mgr == None`.
   - `DeletePool(MgrA, PoolRef_from_MgrB)`: deletes the pool matching `PoolRef`'s `Resource` from `MgrA` while leaving
     `MgrB` untouched; no-op if `MgrA` has no pool for that `Resource`.
   - `ApplyCharacterClassStartingValues` with duplicate `Resource` in `StartingValues.ResourcePools` and a named field
     (e.g. `AccuracyPoolDefinition`): keeps the first pool untouched and stores an invalid `ResourcePoolReference` into
     `AccuracyPool`.
   - `ApplyCharacterClassStartingValues` on a non-authoritative `WillowPlayerController` (with `AccuracyPoolDefinition`
     and `ExperiencePoolDefinition` set): stores an invalid reference into `AccuracyPool`, does not spawn a manager,
     and skips `ExpPool` / `SkillCooldownPool` / `MeleeSkillCooldownPool` and the trailing event.
   - `ApplyCharacterClassStartingValues` on an authoritative `WillowPlayerController` with a pre-existing
     non-authoritative `ResourcePoolManager`: stores invalid references into all set named fields (`AccuracyPool`,
     `ExpPool`, etc.) and still fires the trailing event without refusing.
3. **`IResourcePoolProvider`, vehicle fallback, and `query_pool`:**
   - `Controller.GetResourcePoolForResourceDefinition(Res, bCreate = false)` when `Controller` has a
     `ResourcePoolManager` missing `Res` and `Controller.Pawn` is a `WillowVehicle` whose `ResourcePoolManager` holds
     `Res`: returns the vehicle's pool reference.
   - Same call when `Controller.Pawn` is a `WillowWeaponPawn`, `WillowPlayerPawn`, or plain `Vehicle`: returns invalid
     (or creates on `Controller.ResourcePoolManager` when `bCreate = true`).
   - Same call when `Controller.ResourcePoolManager == None` and `bCreate == false`, even if `Pawn` is a
     `WillowVehicle` holding `Res`: returns invalid immediately without inspecting the vehicle.
   - `query_pool` with a non-`ControllerAttributeContextResolver` resolving to a `GameReplicationInfo` or
     `WillowVehicle` with a pool: returns that pool.
   - `query_pool` resolving to a non-`IResourcePoolProvider` actor (e.g. a `WillowPawn` or `WillowWeapon`) or a
     `WillowWeaponPawn`: returns `Ok(None)` (no `NotRead`).
4. **`WillowPawn` helpers:**
   - `WillowPlayerPawn.GetExpLevel()`: returns `PlayerReplicationInfo.ExpLevel`; when `PlayerReplicationInfo == None`
     and `DrivenVehicle.PlayerReplicationInfo` is a `WillowPlayerReplicationInfo`, returns its `ExpLevel`; when both
     are null, returns `0`.
   - `WillowAICranePawn.GetExpLevel()` and `DeployableTurretActor.GetExpLevel()`: return `ExpLevel`.
   - `WillowPlayerPawn.IsStaggered()`: returns `false`; `WillowAICranePawn.IsStaggered()` and
     `DeployableTurretActor.IsStaggered()`: return `StaggerState.bIsStaggered`.
   - `WillowAICranePawn.DropCombatPerch()` and `DeployableTurretActor.DropCombatPerch()` with guard false: no-op;
     with guard true: hits the projectile-initialisation `LayerAbsent` boundary cleanly (not `NotRead`).

---

## 6. `bl-sdk` live-check plan (to promote rules from `UNVERIFIED`)

1. **`ShieldResourcePool.SetCurrentValue` vs `ResetIdleTimer`:** on Maya with an equipped shield in Sanctuary, call
   `SetCurrentValue` to drop shield to `0` and confirm `bPrimed` transitions identically to `ResetIdleTimer`.
2. **`AmmoResourcePool` / `ExperienceResourcePool` hooks:** call `SetCurrentValue` and `ResetIdleTimer` on Maya's
   pistol ammo pool and XP pool and confirm no side effects beyond `CurrentValue` / idle timestamp updates.
3. **`DeletePool(MgrA, PoolRef_from_MgrB)`:** verify cross-manager `DeletePool` removes the matching `Resource` from
   `MgrA` without touching `MgrB`.
4. **`Controller.GetResourcePoolForResourceDefinition` while driving a `WillowVehicle`:** board a Runner in Three
   Horns Divide and query a vehicle-owned resource (e.g. boost pool) via the player controller with `bCreate = false`
   and confirm it returns the vehicle's pool; repeat on foot and confirm invalid.
5. **`WillowPlayerPawn.GetExpLevel()` and `IsStaggered()`:** inspect `GetExpLevel()` on foot and while driving a
   vehicle (checking `WillowPlayerReplicationInfo.ExpLevel`), and confirm `IsStaggered()` returns `false` on Maya.
6. **`WillowAIPawn.DropCombatPerch()`:** observe a perch-attached enemy (e.g. Nomad / Buzzard / perched bandit) when
   Phaselocked and confirm `PerchState.AttachmentName`, `bPerchAttached`, and `PerchProjectile` clear and the spawned
   projectile is positioned at the perch location.
