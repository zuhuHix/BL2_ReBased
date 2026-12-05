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
  - `crates/ow-combat/src/loot.rs` (`spawn_from_pool_native`, Off only): implements `NATIVE_LOOT.md` steps 1–5 with
    `ContextSource` attribute evaluation (`ow-attr`), world `BalanceState` item stage cap
    (`ow_balance::cap::item_stage_cap`), cycle-guarded pool gate with zero draws on gate failure,
    `GameStageVarianceFormula` adjustment clamped to pool min/max only on the variance path when
    `bSupportsGameStageVariance` is true, honest `NotYet::NotRead` if `bEligibleForUncommonWeightMultiplier` meets
    `Weight_2_Uncommon` (whose PT1/PT2 multipliers are unread), `CrtStream::LootPool` draws, real
    `Engine.WillowInventory` actor spawns (`ow_inventory::spawn::resolve_objects` + `ow_world::actors::spawn`,
    `SourceDefinitionName`, `SetGameStage`, `SetAwesomeLevel`, `InitializeInventory`, `bDropOnDeath`,
    `bShopsHaveInfiniteQuantity`), rollback destroy on failure, and `LootState` call observation.
  - `crates/ow-combat/src/loot.rs` (`observe_off_drop`) & `crates/ow-combat/src/run.rs` (`loot_after`, Off only):
    builds a `LootDrop` from `pawn.GameStageForSpawnedInventory` + drained Off `SpawnBalancedInventoryFromPool` calls
    for `pawn` (checking each spawned actor's `bDeleteMe` and `is_dropped`) so `loot.<key>.*` rows are emitted honestly
    for both 0-drop and >=1-drop kills without overriding `WillowPawn.DropLootOnDeath`.
  - Synthetic unit tests added in `crates/ow-combat/src/loot/tests.rs` covering Off `SpawnBalancedInventoryFromPool`,
    Off `observe_off_drop` (0-drop and >=1-drop kills), and `ParityMode::Reference` unchanged.
- **Verification status:** every Off loot rule remains **UNVERIFIED** in the running game; verified by synthetic unit
  tests, full workspace build/test suite, `tests/crate_edges_test.py`, and `tools/leak_gate.py`.
