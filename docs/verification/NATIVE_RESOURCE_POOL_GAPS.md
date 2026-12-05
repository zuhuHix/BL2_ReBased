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
| 969 | `DropCombatPerch` D3 (`PERCH_DROP`): active drop when authority with `PerchProjectile` and `bPerchAttached` set | **CLOSED** | §4.3: Full native drop sequence read (spawn `PerchProjectile.ProjectileClass`, clear `PerchState.AttachmentName`, detach perch and clear `bPerchAttached`, initialise and launch projectile, reposition to `'CombatPerch'` instance data if present, clear `PerchProjectile`). Projectile init boundary maps to typed `LayerAbsent` ("projectile initialization") until projectile natives are ported. |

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

**Summary:** 16 of 22 `NotRead` sites are **CLOSED** by native analysis, leaving 6 loader/residency/service-wiring
guards (5 in `hit/pools.rs` at lines 134, 825, 834, 928, and 932, plus 1 in `ow-world/src/pools.rs` at line 1458; note
line 844 is a shared constant referenced at lines 857 and 880, and lines 1656 and 1700 share `VEHICLE_POOL_LOOKUP`).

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
      `ResetIdleTimer`; any error raised by the hook after `CurrentValue` has been written carries
      `after_partial_writes`.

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

- **Observable native behavior:** When `PoolDef` is absent, returns `None` immediately without spawning a manager or
  modifying `out Mgr`. Otherwise ensures a manager exists via `CreateResourcePoolManagerIfNecessary(out Mgr, ActorOwner)`
  (writing any newly spawned `ResourcePoolManager` back into `out Mgr`); if `Mgr` is still absent afterward (e.g., null
  or non-authoritative `ActorOwner`, or no world), returns `None`; otherwise delegates to
  `Mgr.InternalCreatePoolAtIndex(PoolDef, Index, GUID)` and returns its result.
- **ParityMode::Off contract:** Lift the `NotRead` at `ow-world/src/pools.rs:1492` by preflighting the `out Mgr` slot
  and running `ensure_manager` whenever `PoolDef` is non-`None`, writing back `out Mgr` before delegating to
  `create_pool_at_index` (marking any subsequent failure `after_partial_writes` once a manager was spawned or written).

### 2.2 `ResourcePoolManager.DeletePool(Mgr, PoolRef)` when `Mgr != PoolRef.PoolManager` (`UNVERIFIED` in game)

- **Observable native behavior:** Does nothing unless `Mgr` is present with `Role` equal to `ROLE_Authority`. Resolves
  `PoolRef` against **`PoolRef.PoolManager`** (not `Mgr`), requiring `PoolRef.PoolManager` to be present,
  `PoolRef.PoolIndexInManager < 16`, a non-null `ResourcePool` at that slot whose `PoolGUID` matches `PoolRef.PoolGUID`,
  and non-null `pool.Definition` and `pool.Definition.Resource` (otherwise no-op). Looks up that `Resource` in
  **`Mgr`'s** resource-to-slot map and, if mapped, calls `Mgr.DeletePoolAtIndex(slot)`. `PoolRef.PoolManager` itself is
  never mutated when it differs from `Mgr`.
- **ParityMode::Off contract:** Lift the `NotRead` at `ow-world/src/pools.rs:1525`. Preflight residency of `Mgr`,
  `PoolRef.PoolManager`, the referenced pool, and its `Definition`, extract `Resource`, and when `Mgr` holds a slot for
  `Resource`, delete that slot from `Mgr` via `delete_pool_at_index` (write-free on every no-op or refusal).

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

- **`Controller.ApplyCharacterClassStartingValues(StartingValues)`** runs regardless of `Controller.Role`: it resets
  `this.ResourcePoolManager` (no-op when absent or non-authoritative), then—whenever `StartingValues` is present—calls
  `CreatePool(out this.ResourcePoolManager, this, def, false)` for each entry in `StartingValues.ResourcePools` and
  for each non-null named definition (`AccuracyPoolDefinition` -> `this.AccuracyPool`,
  `OffHandAccuracyPoolDefinition` -> `this.OffHandAccuracyPool`). Whenever the manager cannot be spawned or lacks
  authority, each `CreatePool` call leaves `ResourcePoolManager` unchanged and returns an invalid reference, which is
  stored into any set named field (while unset named fields remain untouched).
- **`WillowPlayerController.ApplyCharacterClassStartingValues(StartingValues)`** runs the `Controller` base logic
  first and then gates its player-controller tail on `this.Role == ROLE_Authority`. Without authority, it returns
  immediately without touching `ExpPool`, `SkillCooldownPool`, `MeleeSkillCooldownPool`, or firing the trailing
  cooldown-update event. With authority, whenever `PlayerClass` is present it invokes `CreatePool(..., false)` for each
  non-null definition among `ExperiencePoolDefinition`, `SkillCooldownPoolDefinition`, and
  `MeleeSkillCooldownPoolDefinition`, storing the returned reference (valid or invalid) into the matching field, and
  then fires the trailing `UpdateSkillCooldownPool` event.
- **ParityMode::Off contract:** remove `check_creation`'s `NotRead` at `hit/pools.rs:561` and follow the exact
  authority and write-through rules above (retaining write-free preflight validation of field types and loaded
  definitions before any mutation, and marking any mid-sequence failure `after_partial_writes`).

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
   - Returns an invalid `ResourcePoolReference` when `Resource` is `None`, or when `this.ResourcePoolManager` is `None`
     and `bCreate` is false (without spawning a manager). Otherwise ensures `this.ResourcePoolManager` via
     `ensure_manager`, returns the existing pool for `Resource` if valid, and when absent and `bCreate` is true creates
     the pool via `CreatePool(out this.ResourcePoolManager, this, Resource.DefaultResourcePoolDefinition, false)`.
3. **`WillowGame.WillowVehicleBase`** (and subclasses):
   - **`WillowGame.WillowVehicleBase`** and **`WillowGame.WillowWeaponPawn`** (its non-`WillowVehicle` subclass):
     always return an **invalid `ResourcePoolReference`** (do not own a `ResourcePoolManager`).
   - **`WillowGame.WillowVehicle`** (and all 5 subclasses: `WillowVehicle_ChopperVehicle`,
     `WillowVehicle_FlyingVehicle`, `WillowVehicle_Tank`, `WillowVehicle_Turret`, `WillowVehicle_WheeledVehicle`):
     follows the same rule as `GameReplicationInfo` using `this.ResourcePoolManager` with `this` as `ActorOwner`.

Plain `Engine.Vehicle` and `Engine.SVehicle` do **not** implement `IResourcePoolProvider`.

### 3.2 `ResourcePoolAttributeContextResolver` and `WeaponResourcePoolAttributeContextResolver` (`query_pool`, `UNVERIFIED` in game)

- **Observable native behavior:** `ResourcePoolAttributeContextResolver.ResolveContext(ContextObject)` selects
  `this.ResourceDefinition` (while its subclass `WeaponResourcePoolAttributeContextResolver` selects
  `this.OffHandResourceDefinition` when `ContextObject` is a `WillowGame.WillowWeapon` with `bIsOffHand` set, and
  `this.ResourceDefinition` otherwise). When the selected `Resource` and `Resource.ResourceContextResolver` are both
  present, it dispatches `Resource.ResourceContextResolver.ResolveContext(ContextObject)` generically across any
  `AttributeContextResolver` subclass. If the resolved `Owner` is absent or does not implement `IResourcePoolProvider`
  (outside the three class trees in §3.1), it returns `None` cleanly. Otherwise it invokes
  `Owner.GetResourcePoolForResourceDefinition(Resource, bCreate = true)` and returns the resulting `ResourcePool`
  (`PoolRef.Data`) whenever `PoolRef.PoolManager` is present, else `None`.
- **ParityMode::Off contract for `crates/ow-world/src/pools.rs` (`query_pool`, lines 1306 and 1318):**
  - Lift both `NotRead` refusals:
    - Dispatch `Resource.ResourceContextResolver` through the attribute context-resolver machinery (`ow-attr`) rather
      than refusing non-`ControllerAttributeContextResolver` resolvers (and support
      `WeaponResourcePoolAttributeContextResolver`'s `OffHandResourceDefinition` selection when called through that
      resolver).
    - Return `None` cleanly whenever `Owner` is not an `IResourcePoolProvider` or is a non-`WillowVehicle`
      `WillowVehicleBase` (such as `WillowWeaponPawn`); for `Controller`, `GameReplicationInfo`, and `WillowVehicle`,
      read `ResourcePoolManager` (plus `Controller`'s driven-`WillowVehicle` fallback from §3.3) and return the matching
      `ResourcePool` if present.
    - **Read-only query boundary note:** `EngineQuery::ResourcePool` in `ow-attr` / `ow-world` runs on an immutable
      `&ObjectSpace` / `&RefCell<PoolMaps>` without mutating the heap or spawning managers, whereas native
      `ResolveContext` passes `bCreate = true`. When an existing pool is already present on the provider's manager (the
      normal case after `ApplyCharacterClassStartingValues` / pawn init), the read-only lookup returns the exact same
      pool; if a provider with authority lacks the pool while `Resource.DefaultResourcePoolDefinition` is non-`None`,
      guard that creation boundary explicitly rather than mislabelling it `NotRead`.

### 3.3 `Controller.GetResourcePoolForResourceDefinition(Resource, bCreate)` vehicle fallback (`VEHICLE_POOL_LOOKUP`, `UNVERIFIED` in game)

- **Observable native behavior:** Returns an invalid `ResourcePoolReference` (`PoolManager = None`,
  `PoolIndexInManager = 255`, `PoolGUID = 255`, `Data = None`) immediately whenever `Resource` is `None`, or whenever
  `this.ResourcePoolManager` is `None` and `bCreate` is false (note: it does **not** check the driven vehicle when the
  controller has no manager and `bCreate` is false). Otherwise it ensures `this.ResourcePoolManager` via `ensure_manager`
  and returns any live pool matching `Resource` on the controller's own manager. On a miss, if `this.Pawn` is both an
  `Engine.Vehicle` subclass and an `Engine.IResourcePoolProvider` (i.e. a `WillowVehicleBase` subclass), it queries
  `Pawn.GetResourcePoolForResourceDefinition(Resource, bCreate = false)` — returning any live pool on a
  `WillowVehicle`'s manager without spawning or creating, while `WillowVehicleBase` / `WillowWeaponPawn` returns invalid
  and non-provider / non-vehicle pawns (`WillowPlayerPawn`, `WillowAIPawn`, `Vehicle`, `SVehicle`) are skipped. If still
  unresolved and `bCreate` is true, it creates the pool on `this.ResourcePoolManager` via
  `CreatePool(out this.ResourcePoolManager, this, Resource.DefaultResourcePoolDefinition, false)` and returns the
  result; otherwise it returns invalid.
- **ParityMode::Off contract:** Remove `VEHICLE_POOL_LOOKUP` `NotRead` at `ow-world/src/pools.rs` lines 1656 and 1700.
  Implement the driven-`WillowVehicle` lookup (`bCreate = false`) on a controller-manager miss when `Pawn` is a
  `WillowVehicle` subclass, falling through to `bCreate` or invalid for all other pawn classes (marking any error after
  manager/pool creation `after_partial_writes`).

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

- **Observable native behavior:** Performs no writes unless `Role` equals `ROLE_Authority`, `PerchProjectile` is
  non-`None`, and `bPerchAttached` is true. When those preconditions hold, native spawns an actor of
  `PerchProjectile.ProjectileClass` at `(this.Location, this.Rotation)` (returning with all perch fields untouched if
  spawning fails); clears `PerchState.AttachmentName` to `None` and updates perch attachment (when `Mesh` is non-`None`
  and `bPerchAttached` is true, detaching `'CombatPerch'` from the pawn's instance data and clearing `bPerchAttached` to
  `false`); initializes the spawned projectile via `InitFromDefinition(PerchProjectile, ExpLevel)` and launches it via
  `Init` with velocity `100.0` along the pawn's forward unit vector `(cos(Yaw)*cos(Pitch), sin(Yaw)*cos(Pitch),
  sin(Pitch))`; repositions and rotates the projectile to match the `'CombatPerch'` instance-data actor or primitive
  component if present; and finally clears `PerchProjectile` to `None`.
- **ParityMode::Off contract:**
  - Lift `D2` (`NotRead` at `hit/pools.rs:942`) — all 3 `WillowAIPawn` classes share this body.
  - Replace `D3` (`PERCH_DROP` `NotRead` at `hit/pools.rs:969`): while `WillowProjectile.InitFromDefinition` and
    `WillowProjectile.Init` are not yet ported in the host, refuse the active-drop branch cleanly write-free with typed
    `LayerAbsent` ("projectile initialization") rather than `NotRead`. Once projectile initialization natives are
    available, execute the drop sequence above (marking any post-spawn failure `after_partial_writes`).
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
     `WillowWeaponPawn`: returns `None` (no `NotRead`).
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
