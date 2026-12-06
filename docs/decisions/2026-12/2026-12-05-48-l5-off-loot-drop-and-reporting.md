## 2026-12-05: Off-mode `ItemPool.SpawnBalancedInventoryFromPool` and honest `loot_after` reporting for L5

AI-assisted (Antigravity). Lane `IMPL-L5-OFF-LOOT-DROP-AND-REPORTING` (`fix/rust-l5-off-loot-drop-and-reporting`),
closing `ItemPool.SpawnBalancedInventoryFromPool` and honest `loot.*` row observation in `ParityMode::Off` strictly
from `docs/verification/NATIVE_LOOT.md` and `docs/verification/NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md`. No executable,
`local/analysis/`, Ghidra, or REA output was read. No new dependency (`ow-combat` already depends on `ow-balance`,
`ow-inventory`, `ow-world`, `ow-attr`), zero `native_shadows()`, and `ParityMode::Reference` is unchanged.

- **Why:** After vertical-slice link 3 (`kill_enemy`) went green, link 5 (`loot_drop_on_kill`) unblocked and reported
  `"no stop, but no evidence: the combat report has no loot.* row"`:
  1. In `ParityMode::Off`, `WillowPawn.DropLootOnDeath` runs as installed script (no override), so `LootState.drops`
     (written only by the Reference-only `drop_loot` override) stayed empty and `run.rs:loot_after` emitted no `loot.*`
     rows even when `DropLootOnDeath` completed cleanly (e.g. 0 pools rolling under `world_seed = 0`).
  2. Whenever any pool rolled `FRand() <= PoolProbability`, `ItemPool.SpawnBalancedInventoryFromPool` returned
     `NotYet::not_ported` in `ParityMode::Off` (decision `2026-11-16-41`).
- **Cooked UPK verification (`WillowGame.upk`, `Engine.upk`, `Startup.upk`):**
  - `Default__ItemPoolDefinition` (`WillowGame.upk`): `BalancedItems`, `Quantity`, `MinGameStageRequirement`,
    `MaxGameStageRequirement`, `bAutoReadyItems = true`, `bSupportsGameStageVariance = true`,
    `bEligibleForUncommonWeightMultiplier = false`, `bShopsHaveInfiniteQuantity = false`.
  - `Default__InventoryBalanceDefinition` (`WillowGame.upk`): `BaseDefinition`, `bInterpolateExpLevel = true`,
    `InventoryDefinition`, `Manufacturers`.
  - `Default__WeaponTypeDefinition` / `Default__ItemDefinition` (`WillowGame.upk`): `InventoryClass`,
    `bShopsHaveInfiniteQuantity = false`.
  - `Default__WillowInventory` (`Engine.upk`): `SourceDefinitionName`, `SourceResponsibleName`, `bDropOnDeath = false`,
    `bShopsHaveInfiniteQuantity = false`, `GameStage = 0`, `AwesomeLevel = 0`.
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged; every rule UNVERIFIED in game):**
  - `crates/ow-combat/src/loot.rs` (`spawn_from_pool_native`, Off only; original `ParityMode::Reference` body preserved
    verbatim): implements `NATIVE_LOOT.md` steps 1–5 with `ow_world::pools::Counters` + `after_counted_writes`,
    `ContextSource` attribute evaluation (`ow-attr`), world `BalanceState` item stage cap
    (`ow_balance::cap::item_stage_cap`, preserving `BalanceError::NotYet` as typed `VmError::NotYet`), the 10,000-pick
    quantity bound checked before entering the loop, single evaluation of root stage bounds reused for both gate
    admission and variance clamping, cycle-guarded pool gate with zero draws on gate failure, candidate target
    classification and `bEligibleForUncommonWeightMultiplier` / `Weight_2_Uncommon` check before evaluating
    `Probability`, `GameStageVarianceFormula` adjustment clamped to pool min/max only on the variance path when
    `bSupportsGameStageVariance` is true, `CrtStream::LootPool` draws with `total * rand / 32_767.0` single-precision
    order, real `Engine.WillowInventory` actor spawns (`ow_inventory::spawn::resolve_objects` +
    `ow_world::actors::spawn`, `SourceDefinitionName`, `SetGameStage`, `SetAwesomeLevel`, `InitializeInventory`,
    `bDropOnDeath`, `bShopsHaveInfiniteQuantity`), actual initialized item level (without the Reference 63 cap), full
    rollback destroy on spawn-after-insertion / initialization / multi-pick / `set_out` failure (preserving typed
    `NotYet` if cleanup also fails), and `LootState` borrow pre-check before `set_out`.
  - `crates/ow-combat/src/loot.rs` (`ammo_drops_multiplier_native`, Off only): binds
    `BalanceModifierDefinition.GetAmmoDropsPerPlayerMultiplier` for `DropLootOnDeath`'s `AmmoDrops_PerPlayer` branch
    (`1.0` for playthroughs 1–2, typed `NotRead` from playthrough 3, `LayerAbsent` without `BalanceState`, load-free
    and write-free; `ParityMode::Reference` unchanged).
  - `crates/ow-combat/src/loot.rs` (`drop_loot_off_wrap`, `observe_off_drop`, `loot_json`) & `crates/ow-combat/src/run.rs`
    (`loot_after`, Off only): wraps installed `WillowPawn.DropLootOnDeath` via `vm.wrap_script` (never overriding
    script execution) so `observe_off_drop` records exclusively completed `DropLootOnDeath` invocations on `pawn`,
    counts dropped items strictly from live (`!bDeleteMe`) `WillowGame.WillowPickup` actors whose `Inventory` points to
    each spawned item, and emits `null` for unobserved `chance`/`roll` in Off JSON (Reference JSON unchanged).
  - Synthetic unit tests added in `crates/ow-combat/src/loot/tests.rs` covering Off `SpawnBalancedInventoryFromPool`,
    `GetAmmoDropsPerPlayerMultiplier`, `DropLootOnDeath`-scoped `observe_off_drop` with real `WillowPickup` actors,
    rollback on post-insertion spawn / multi-pick / late out-write failure, `Counters` `after_partial_writes`,
    single-precision draw boundary, stage-bound single evaluation & candidate pre-classification, 10,000-pick quantity
    bound, UVHM incomplete-pack `NotRead` & level > 63, and `ParityMode::Reference` unchanged.
- **Verification status:** every Off loot rule remains **UNVERIFIED** in the running game; verified by synthetic unit
  tests, full workspace build/test suite, `tests/crate_edges_test.py`, and `tools/leak_gate.py`.
