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
`docs/verification/NATIVE_RESOURCE_POOL_GAPS.md`, leaving only the 6 VM loader/residency and internal service-wiring
guards (`SHIELD_NOT_LOADED`, `IsStaggered` S1, `DropCombatPerch` D1, and `RESET_IDLE_TIMER` service wiring) unchanged:

1. **Shared `ResourcePool` post-stamp hook across all 5 subclasses:** `ResetIdleTimer` and `SetCurrentValue` call the
   same virtual hook. `ResourcePool`, `HealthResourcePool`, `AmmoResourcePool`, and `ExperienceResourcePool` share an
   empty no-op; `ShieldResourcePool` runs the shield-primed hook on **both** `ResetIdleTimer` and `SetCurrentValue`
   (correcting `ow-world/src/pools.rs`'s `KNOWN_HOOK_CLASSES` assumption that `ShieldResourcePool` was empty on
   `SetCurrentValue`). `ShieldResourcePool` with `ShieldDef == None` dereferences `ShieldDef` unchecked in native and
   maps to `VmError::Script`.
2. **`ResourcePoolManager` and `ApplyCharacterClassStartingValues`:** `CreatePoolAtIndex` spawns a manager via
   `ensure_manager` when `Mgr` is `None` and `PoolDef` is non-`None` (writing back `out Mgr`); `DeletePool(Mgr, PoolRef)`
   resolves `PoolRef` through `PoolRef.PoolManager` to read `Resource` and deletes that `Resource`'s slot from `Mgr`;
   all 6 `CreatePool` calls in `ApplyCharacterClassStartingValues` pass `bReinitializeExistingPool = false` (returning
   an invalid reference on duplicate resources without altering the existing pool) and never refuse on non-authoritative
   or unspawned managers (`WillowPlayerController`'s tail is gated by `Role == ROLE_Authority`); missing
   `InitializeAuthoritative` on an authoritative manager maps to `VmError::Script` matching `ow-world/src/pools.rs`.
3. **`IResourcePoolProvider`, vehicle fallback, and `query_pool`:** across all 9 cooked packages, only `Controller`,
   `GameReplicationInfo`, and `WillowVehicleBase` (`WillowVehicle` owns a manager; `WillowVehicleBase` /
   `WillowWeaponPawn` return invalid) implement `IResourcePoolProvider`. `ResourcePoolAttributeContextResolver` and
   `WeaponResourcePoolAttributeContextResolver` dispatch `Resource.ResourceContextResolver` generically and return
   `None` for non-providers. `Controller.GetResourcePoolForResourceDefinition` falls back to
   `Pawn.GetResourcePoolForResourceDefinition(Resource, bCreate = false)` only when `Pawn` is an `Engine.Vehicle`
   implementing `IResourcePoolProvider` (and only when `Controller.ResourcePoolManager` is non-`None` or `bCreate` is
   true).
4. **`WillowPawn` helpers (`GetExpLevel`, `IsStaggered`, `DropCombatPerch`):** complete 5-class `WillowPawn` census
   (`WillowPlayerPawn.GetExpLevel` reads `WillowPlayerReplicationInfo.ExpLevel` with `DrivenVehicle` fallback or `0`;
   all 3 AI/turret classes read `ExpLevel`; `WillowPawn`/`WillowPlayerPawn.IsStaggered` return `false` while all 3
   AI/turret classes return `StaggerState.bIsStaggered`; all 3 `WillowAIPawn` classes share one `DropCombatPerch` body
   whose active-drop projectile initialisation maps to typed `LayerAbsent` ("projectile initialization") until
   projectile natives are ported).

### Verification

- Documentation-only analysis lane: no production code was modified, so no test or gate counts moved.
- Every rule recorded in `docs/verification/NATIVE_RESOURCE_POOL_GAPS.md` is **`UNVERIFIED` in game** until checked
  against the running game via `bl-sdk` (section 6 of that note).
- Verified clean-room compliance with `python -I -S tools/leak_gate.py --range origin/main..HEAD` and
  `git diff --check origin/main..HEAD`.
