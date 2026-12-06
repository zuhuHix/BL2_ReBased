## 2026-12-05: Close remaining 18 NotRead gaps in ow-inventory pickup_take and hud_harness

AI-assisted (Antigravity). Clean-room implementation lane (`IMPL-INVENTORY-PICKUP-TAKE-AND-HUD-HARNESS-GAPS`, branch
`fix/rust-inventory-pickup-take-and-hud-harness-gaps`), coded strictly from
`docs/verification/NATIVE_INVENTORY_PICKUP_TAKE_AND_HUD_HARNESS_GAPS.md` (PR `#973`, decision `2026-12-05-99`; not
merged into this branch). This lane did not open the executable or any analysis output. **Every binary-derived rule is
UNVERIFIED in the running game** until confirmed with a live `bl-sdk` session. `ParityMode::Reference` is unchanged and
0 `native_shadows()` were added.

### Decision

Close all 18 rule-gap `NotRead` stops across `crates/ow-inventory/src/pickup_take.rs` (4 sites; delegated
`VEHICLE_POOL` remains delegated to `ow_world::pools::controller_pool_preflight`) and
`crates/ow-inventory/src/hud_harness.rs` (14 sites), keeping only write-free `NotRead` guards via
`DefStore::is_skipped_or_inherited` when a decoded or inherited archetype/CDO tag was skipped on decode:

1. **`crates/ow-inventory/src/pickup_take.rs` (4 -> 0 literal `NotRead`):**
   - `UpdateAmmoCounts` (`AMMO_NOT_LOADED`): reclassified from `NotRead` to `NotPorted` (host residency boundary; native
     performs zero lazy package loads). Preflight validates scalar (`array_dim == 1`) declarations, residency, current
     slot readability, and `check_write_in` before any lookup or write.
   - `IsDLCRequirementMet` (`OTHER_INVENTORY`, `BALANCE_NOT_LOADED`, `DLC_ITEM_SET`): implements the complete 15-class
     `Engine.WillowInventory` census — base classes (`Engine.WillowInventory`, `Engine.Weapon`, plus synthetic
     `WillowGame.WillowInventory`) return `true` unconditionally; the 4-class `WillowWeapon` and 9-class `WillowItem`
     families share the `DefinitionData.BalanceDefinition.DlcItemSet` rule; unknown synthetic native classes return
     `NotPorted`. Unloaded/failed `BalanceDefinition` or `DlcItemSet` returns `NotPorted` (zero lazy loads). When
     `DlcItemSet` is non-None and resident, scalar `PackageDef` (object) and `LicenseMask` (int) are declare-checked;
     `PackageDef == None` or `LicenseMask == 0` returns `false` immediately, and otherwise returns typed
     `LayerAbsent` (`downloadable content entitlement manager`).
   - Preserves `HeapError::SlotMissing` on non-empty truncated runtime objects, enforces scalar `array_dim == 1`
     declarations across `UpdateAmmoCounts`, `GetSaveRotation`, `IsDLCRequirementMet`, and `GetResourcePoolContext`,
     guards semantic property reads with `DefStore::is_skipped_or_inherited` (write-free `NotYet { NotRead }` on
     skipped direct, nested-struct, or inherited archetype/CDO tags), and tracks `vm.class_code_loads()` via
     `ow_world::pools::Counters` + `after_counted_writes` in `UpdateAmmoCounts`.
2. **`crates/ow-inventory/src/hud_harness.rs` (14 -> 0 literal `NotRead`):**
   - Headless HUD harness setup (`hud_plan` / `harness_hud`): `SECOND_SET_UP` -> `NotPorted` (explicit single-shot
     harness contract); `NO_GAME`, `HUDType == None`, and defined non-`WillowHUD` `HUDType` -> typed `LayerAbsent`
     (`a WillowHUD (headless HUD harness)`); undefined `HUDType` in the class table and unloaded `HUDDefinition` ->
     `NotPorted` (host residency); `GlobalsDefinition.HUDDefinition == None` is allowed directly (`HUDDef = None`,
     matching `WillowHUD.CreateHUDMovie`); `BEGUN_PLAY` -> typed `LayerAbsent`
     (`the Bink/Scaleform HUD presentation layer`). Preflights scalar `array_dim == 1`, object class assignability,
     `check_write_in` on `controller.myHUD`, and recursive struct layout definitions before spawning; `register_pickup`
     calls `vm.check_call` before `vm.call`.
   - Pickup-targeting line check (`line_blocker_for` / `line_walk`): `LINE_GEOMETRY` -> typed `LayerAbsent`
     (`level BSP line check`); `LINE_UNLOADED` (all 4 sites), uncertain stand-in component class, unloaded `Owner`
     chain links, and unmapped synthetic actor classes -> `NotPorted`; NaN endpoints (or NaN direction) skip actor
     traversal (`Ok(None)`); candidate bounds use exact single-precision IEEE 754 slab arithmetic (`slab_culls`:
     negative extents match `abs(extent)`, overflowing limits produce infinities without error so finite axes still
     cull, and NaN bounds never cull and fall through conservatively); `WILLOW_PAWN_ROWS` expanded to all 5
     `WillowPawn` classes (`WillowPawn`, `WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor`,
     `WillowPlayerPawn`); `bPawnsOnly` `Volume` with non-`Pawn` source (`WillowHUD`) is unconditionally `NotTested`;
     `Terrain` runs on the resolved primitive `Owner` only (never `walked` when `Owner` differs) and maps to typed
     `LayerAbsent` (`terrain heightfield collision`); surviving blocking candidates (including unavailable component
     bounds such as `StaticMeshComponent`) map to typed `LayerAbsent` (`collision octree and primitive line test`).
   - Guards semantic property reads in `hud_harness::read` and `line_walk` (including `bDeleteMe` and `trace_filter`
     flags) with `DefStore::is_skipped_or_inherited` (write-free `NotYet { NotRead }`), uses `get_layout` in
     `declared_object_class` so undefined classes never panic, and tracks `vm.class_code_loads()` via
     `ow_world::pools::Counters` + `after_counted_writes` in `harness_hud` and `register_pickup`.

### Verification

- Automated synthetic build and test gates run cleanly on this branch (see commit/PR verification summary).
- Visual validation: not applicable / not run.
- Runtime / gameplay validation: not run; every binary-derived rule remains **UNVERIFIED** in the running game until
  confirmed with `bl-sdk`.
