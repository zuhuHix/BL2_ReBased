## 2026-12-05: Close all 16 behavioural NotRead gaps in resource pools and pawn pool helpers (ParityMode::Off)

AI-assisted (Antigravity).

**Merge dependency:** Implements the published specification in PR `#917` (`docs/native-resource-pool-gaps`, decision `2026-12-05-44`, `docs/verification/NATIVE_RESOURCE_POOL_GAPS.md`).

### Decision

Implement all 16 behavioural `NotRead` stops documented in `docs/verification/NATIVE_RESOURCE_POOL_GAPS.md` across `crates/ow-world/src/pools.rs` (7 stops) and `crates/ow-combat/src/hit/pools.rs` (9 stops) in `ParityMode::Off` only, keeping `ParityMode::Reference` unchanged and using zero `native_shadows()`.

1. **ResourcePool virtual hooks & shield definition guard (`§1.1`–`§1.2`, 4 stops closed):**
   - Complete 5-class `ResourcePool` census (`Engine.ResourcePool`, `Engine.HealthResourcePool`, `WillowGame.AmmoResourcePool`, `WillowGame.ExperienceResourcePool`, `WillowGame.ShieldResourcePool`): only `ShieldResourcePool` overrides the shared post-stamp hook invoked by both `ResetIdleTimer` and `SetCurrentValue`; the other 4 classes (and script-only descendants) are empty no-ops.
   - `ow-world`'s `SetCurrentValue` invokes `ResetIdleTimerOff` on `ShieldResourcePool` after writing `CurrentValue` and `PoolIdleDelayStartTime`; `current_hook_refusal` checks `ResetIdleTimerOff` service wiring and runs `ShieldHookPreflightOff` before any write.
   - Missing `WillowShield.ShieldDef` (`SHIELD_NO_DEFINITION`) is now a structural `VmError::Script` rather than `NotRead`.
2. **Manager creation/deletion & `ApplyCharacterClassStartingValues` (`§2.1`–`§2.4`, 5 stops closed):**
   - `ResourcePoolManager.CreatePoolAtIndex` returns `None` immediately without spawning or writing `out Mgr` when `PoolDef == None`, otherwise calls `ensure_manager`, writes back `out Mgr`, and delegates to `create_pool_at_index`.
   - `ResourcePoolManager.DeletePool(Mgr, PoolRef)` requires `Mgr != None` and `Mgr.Role == ROLE_Authority`, resolves `PoolRef` through `PoolRef.PoolManager` to read `pool.Definition.Resource`, and deletes that resource's slot from `Mgr` without mutating `PoolRef.PoolManager`.
   - `Controller.ApplyCharacterClassStartingValues` and `WillowPlayerController.ApplyCharacterClassStartingValues` call `CreatePool(..., bReinitializeExistingPool = false)` so duplicate resources return `PoolRef::INVALID` without modifying existing pools; non-authoritative or unspawned managers leave `ResourcePoolManager` untouched, store `PoolRef::INVALID` into set named fields, skip the `WillowPlayerController` tail when the controller is non-authoritative, and still invoke `OnPlayerClassChange` on an authoritative `WillowPlayerController`; a missing `InitializeAuthoritative` on a planned pool class when creation will run is `VmError::Script`.
3. **Context resolvers, `IResourcePoolProvider`, & vehicle lookup (`§3.1`–`§3.3`, 3 stops closed):**
   - `query_pool` resolves `Resource.ResourceContextResolver` generically (`ControllerAttributeContextResolver`, `GameReplicationInfoAttributeContextResolver`, `VehicleAttributeContextResolver`, `OwnerAttributeContextResolver`, and any registered `ow-attr` context resolver) and checks all three `IResourcePoolProvider` trees (`Controller` with driven-`WillowVehicle` fallback, `GameReplicationInfo`, `WillowVehicle`); `WillowVehicleBase`, `WillowWeaponPawn`, and non-providers return `Ok(None)`.
   - `Controller.GetResourcePoolForResourceDefinition` returns `PoolRef::INVALID` immediately when `ResourcePoolManager == None && !bCreatePoolIfOneDoesntExist`; otherwise checks the controller's manager, then checks `Pawn.ResourcePoolManager` (`bCreate = false`) only when `Pawn` is a `WillowVehicle` subclass, then creates on the controller when `bCreate` is true.
4. **`GetExpLevel`, `IsStaggered`, & `DropCombatPerch` (`§4.1`–`§4.3`, 4 stops closed):**
   - `GetExpLevel` is bound on both `WillowGame.WillowAIPawn.GetExpLevel` and `WillowGame.WillowPlayerPawn.GetExpLevel`: `WillowPlayerPawn` reads `PlayerReplicationInfo.ExpLevel` falling back to `DrivenVehicle.PlayerReplicationInfo.ExpLevel` or `0`; `WillowAIPawn`, `WillowAICranePawn`, and `DeployableTurretActor` read `ExpLevel`; bare abstract `WillowPawn` returns `VmError::Script`.
   - `IsStaggered` retires S2: `WillowAIPawn` and all descendants read `StaggerState.bIsStaggered`; all other `WillowPawn` subclasses (including `WillowPlayerPawn`) return `false`.
   - `DropCombatPerch` retires D2 (all `WillowAIPawn` descendants share the single body) and reclassifies the active perch-projectile spawn (D3) to `NotYet::layer_absent(PERCH_DROP, "projectile initialization", "NATIVE_RESOURCE_POOL_GAPS.md")`.

### Retained guards

- `crates/ow-world/src/pools.rs`: `RESET_IDLE_TIMER` service-wiring guard when `ResetIdleTimerOff` is not installed.
- `crates/ow-combat/src/hit/pools.rs`: 5 VM loader/residency guards (`SHIELD_NOT_LOADED`, `IsStaggered` S1 unloaded + stand-in, `DropCombatPerch` D1 unloaded + stand-in).

### Verification

- **Cooked UPK cross-check:** Verified all 22 referenced classes, reflected properties, and native functions against installed `Engine.upk`, `GearboxFramework.upk`, and `WillowGame.upk` via `ow-package --exports`.
- **Automated unit tests:** Synthetic fixtures covering all 4 sections (`ow-attr`, `ow-world`, and `ow-combat` suites, full workspace build and tests, `tests/crate_edges_test.py`).
- **Real-game parity:** Every rule implemented here remains **UNVERIFIED** in the running game.

### Pre-Sol alignment with finalized `#917` r2 (`d5daa767a`)

- `delete_pool_at_index` and `ResourcePoolManager.DeletePool` (Off): track `PoolMaps` removal explicitly (outside VM heap write counters) so a `ShutDown` refusal before any heap write still carries `after_partial_writes`; check `PoolRef.PoolIndexInManager >= 16` before requiring `PoolRef.PoolManager` residency; preflight destination pool/definition/resource residency, `ResourcePools[i]` writeability, and read-only `ShutDown` lookup (`find_loaded_method` + `is_bound_unaudited`) before removing the map entry.
- Shared shield preflight (`ShieldHookPreflightOff` / `shield_plan`): preserve clean no-op early exits (checking class before residency on provider/pawn/equipped shield), evaluate prospective clamped `CurrentValue` for `SetCurrentValue` and `shield_stage` vs stored `CurrentValue` for `ResetIdleTimer`, and preflight `bPrimed` writeability plus read-only `ShieldPrimedStateChanged` lookup when `bPrimed` changes.
- Outer `ow-attr` pool resolvers (`ResourcePoolAttributeContextResolver` and `WeaponResourcePoolAttributeContextResolver`) and `query_pool` (Off): outer resolvers load cooked resolver, selected `Resource`, and `Resource.ResourceContextResolver` definitions via `ensure_loaded` during normal attribute evaluation (honoring `ow_attr::eval::load_free` scopes to refuse unloaded handles write-free with `NotRead`, and tracking `DefStore::load_transitions` so any `NotYet` after a load carries `after_partial_writes`, while resident inputs keep `LayerAbsent` unmarked and write-free); `query_pool` itself remains strictly load-free (including `ow_attr::eval::load_free` around generic resolver dispatch), returns `Ok(None)` for full 16-slot managers / non-authority / absent world / `DefaultResourcePoolDefinition == None`, refuses `NotRead` for unloaded `DefaultResourcePoolDefinition`, and refuses `LayerAbsent` strictly when mutable manager/pool creation must be entered.
- `WillowPawn.IsStaggered`: keep class validation and unloaded-handle checks for all receivers while narrowing the slotless-receiver guard strictly to the `WillowAIPawn` branch (`WillowPawn` and `WillowPlayerPawn` slotless stand-ins return `false` cleanly).
