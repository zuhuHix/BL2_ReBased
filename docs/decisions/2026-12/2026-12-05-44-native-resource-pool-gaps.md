## 2026-12-05: Native analysis of ResourcePool, ResourcePoolManager, and combat pool gaps

AI-assisted (Antigravity).

### Context

Two pool-handling modules carried 22 remaining `NotRead` stops across `crates/ow-combat/src/hit/pools.rs` (14 sites)
and `crates/ow-world/src/pools.rs` (8 sites): `ResourcePool` post-stamp hooks for `ResetIdleTimer` and
`SetCurrentValue`, `ShieldResourcePool` missing `ShieldDef`, `ApplyCharacterClassStartingValues` duplicate resources
and non-authoritative/unspawned managers (`NATIVE_CLASS_STARTING_VALUES.md` open question 3),
`ResourcePoolManager.CreatePoolAtIndex` with `Mgr == None`, cross-manager `DeletePool`,
`Controller.GetResourcePoolForResourceDefinition` vehicle fallback (`VEHICLE_POOL_LOOKUP`),
`ResourcePoolAttributeContextResolver` / `WeaponResourcePoolAttributeContextResolver` dispatch and non-provider owners,
and `WillowPawn` helpers (`GetExpLevel`, `IsStaggered`, `DropCombatPerch`).

### Decision

Record clean-room native behavioural specifications for all 16 behavioural `NotRead` gaps in
`docs/verification/NATIVE_RESOURCE_POOL_GAPS.md`, leaving 6 VM loader/residency and internal service-wiring guards
(`SHIELD_NOT_LOADED`, `IsStaggered` S1 — with the slotless-receiver guard narrowed to the AI branch per §4.2,
`DropCombatPerch` D1, and `RESET_IDLE_TIMER` service wiring):

1. **Shared `ResourcePool` post-stamp hook across all 5 subclasses:** `ResetIdleTimer` and `SetCurrentValue` call the
   same virtual post-stamp hook (leaving timestamp writes to each caller). `ResourcePool`, `HealthResourcePool`,
   `AmmoResourcePool`, and `ExperienceResourcePool` share an empty no-op; `ShieldResourcePool` runs the shield-primed
   hook (`bPrimed` update and `ShieldPrimedStateChanged` when `bPrimed` changes; damage pipeline owns
   `OnShieldDepleted`) on **both** `ResetIdleTimer` and `SetCurrentValue` (correcting `ow-world/src/pools.rs`'s
   `KNOWN_HOOK_CLASSES` assumption that `ShieldResourcePool` was empty on `SetCurrentValue`). `ShieldResourcePool` with
   `ShieldDef == None` dereferences `ShieldDef` unchecked in native and maps to `VmError::Script`.
2. **`ResourcePoolManager` and `ApplyCharacterClassStartingValues`:** `CreatePoolAtIndex` spawns a manager via
   `ensure_manager` when `Mgr` is `None` and `PoolDef` is non-`None` (writing back `out Mgr`); `DeletePool(Mgr, PoolRef)`
   checks residency lazily, resolves `PoolRef` through `PoolRef.PoolManager` to read `Resource`, preflights destination
   checks, and deletes that `Resource`'s slot from `Mgr` via `delete_pool_at_index` (tracking the `PoolMaps` removal
   explicitly inside `delete_pool_at_index` so any refusal in `ShutDown`, even before a heap write, carries
   `after_partial_writes`); all 6 `CreatePool` calls in `ApplyCharacterClassStartingValues` pass
   `bReinitializeExistingPool = false` (returning an invalid reference on duplicate resources without altering the
   existing pool) and never refuse on non-authoritative or unspawned managers (`WillowPlayerController`'s tail is gated
   by `Role == ROLE_Authority`, firing `OnPlayerClassChange` with or without `PlayerClass`); missing
   `InitializeAuthoritative` on an authoritative manager maps to `VmError::Script` matching `ow-world/src/pools.rs`.
3. **`IResourcePoolProvider`, vehicle fallback, and `query_pool`:** across all 9 cooked packages, only `Controller`,
   `GameReplicationInfo`, and `WillowVehicleBase` (`WillowVehicle` owns a manager; `WillowVehicleBase` /
   `WillowWeaponPawn` return invalid) implement `IResourcePoolProvider`. `ResourcePoolAttributeContextResolver`
   (`Resource`) and `WeaponResourcePoolAttributeContextResolver` (`PrimaryHandResource` / `OffHandResource` via
   `Engine.Weapon.bOffHand`) handle selection in the outer `ow-attr` resolvers, pass `EngineQuery::ResourcePool {
   resource }` with `source` separately, and load cooked resolver, selected `Resource`, and
   `Resource.ResourceContextResolver` definitions via `ensure_loaded` outside `ow_attr::eval::load_free` (marking any
   `NotYet` after a load `after_partial_writes`, and refusing write-free `NotRead` inside `load_free`). Inside
   `query_pool` (strictly load-free, no `&mut Vm`), read-only owner-resolver paths (`Controller`, `GameReplicationInfo`,
   `Vehicle`, `Owner`, plus registered read-only Rust resolvers under `load_free`) run without script execution while
   script/RNG/mutable resolver paths refuse write-free (`LayerAbsent` / `NotPorted`); `query_pool` returns `None` for
   non-providers, non-creating misses, and full 16-slot managers (explicitly suppressing mutable `CreatePool`'s
   `"Too many ResourcePools"` debug log), refuses `NotRead` on unloaded `DefaultResourcePoolDefinition` handles, and
   refuses write-free with `LayerAbsent` when entering a mutable manager or pool creation boundary.
   `Controller.GetResourcePoolForResourceDefinition` falls back to
   `Pawn.GetResourcePoolForResourceDefinition(Resource, bCreate = false)` only on a controller miss when `Pawn` is an
   `Engine.Vehicle` implementing `IResourcePoolProvider` (skipping `Pawn` whenever `Controller.ResourcePoolManager` is
   `None` with `bCreate` false or controller lookup already succeeds; `controller_pool_preflight(vm, controller,
   resource)` keeps its 3-argument signature scoped to creation-capable callers and skips `Pawn` when `Resource == None`
   or controller lookup succeeds).
4. **`WillowPawn` helpers (`GetExpLevel`, `IsStaggered`, `DropCombatPerch`):** complete 5-class `WillowPawn` census
   (`WillowPlayerPawn.GetExpLevel` reads `WillowPlayerReplicationInfo.ExpLevel` with `DrivenVehicle` fallback or `0`;
   all 3 AI/turret classes read `ExpLevel`; `WillowPawn`/`WillowPlayerPawn.IsStaggered` return `false` without
   requiring `StaggerState` slots while all 3 AI/turret classes require slotful receivers and return
   `StaggerState.bIsStaggered`; all 3 `WillowAIPawn` classes share one `DropCombatPerch` body whose active-drop
   projectile initialisation maps to typed `LayerAbsent` ("projectile initialization") until projectile natives are
   ported).

### Verification

- Documentation-only analysis lane: no production code was modified, so no test or gate counts moved.
- Every rule recorded in `docs/verification/NATIVE_RESOURCE_POOL_GAPS.md` is **`UNVERIFIED` in game** until checked
  against the running game via `bl-sdk` (section 6 of that note).
- Verified clean-room compliance with `python tools/decisions_index.py --check`, `python -I -S tools/leak_gate.py`, and
  `git diff --check`.
