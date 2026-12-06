## 2026-12-05: Close all 7 remaining NotRead stops in ow-inventory globals.rs (Off)

AI-assisted (Antigravity)

- **Date:** 2026-12-05
- **Lane:** `IMPL-INVENTORY-GLOBALS-GAPS`
- **Status:** Adopted (`ParityMode::Off` only; **UNVERIFIED** in the running game)
- **Clean-room source:** `docs/verification/NATIVE_INVENTORY_GLOBALS_AND_MATERIAL_INSTANCES_GAPS.md` section 2 (PR #956, decision `2026-12-05-83`). No decompiler/disassembler output or `local/analysis/` files were opened.

## Decision

Close all 7 remaining runtime `NotRead` stops in `crates/ow-inventory/src/globals.rs` in `ParityMode::Off` while leaving `ParityMode::Reference` unchanged and leaving `crates/ow-inventory/src/equip/material_instances.rs` untouched (owned by a parallel lane):

1. **Host class-load, residency, and skipped-decode boundaries (G1, G2, G3, G6):**
   - Reclassify `class_named`, `ready_class`, `globals_definition_resident`, and `lazy_definition` (strengthening residency to `is_unloaded || is_failed || undefined class stub || short/slotless`) from `NotRead` to `NotYet { NotPorted }`.
   - Guard semantic and branch-driving property reads in Off (`TheGlobalsDefinition`, `DefaultGlobalsDefinitionName`, `ChallengeList`, `PlayerChallenges`, `ChallengeType`, `DlcExpansion`, `RarityLevelColors`, `PickupList`, `ThePopulationMaster`, `VehicleSpawnStationSlots`, `GRI`, `Role`, `PlayerSpawnedVehicles`, `ActiveActorCost`, `OpportunityList`, `Aspect`, `Aspects`) with `DefStore::is_skipped_or_inherited`, refusing with typed `NotYet { NotRead }` (and marking any `NotYet` after loads/writes in `GetGlobalsDefinition` with `after_partial_writes()`).
   - Guard undefined class stubs on `TheGlobalsDefinition` and `WorldInfo.GRI` before `is_child_of` checks so unloaded stub classes refuse with `NotYet { NotPorted }`.
2. **`WillowGlobals.GetGlobalsDefinition()` first-load and `ChallengeList` numbering (G4, G5, §2.2):**
   - Keeps the zero-write fast path when `TheGlobalsDefinition` already holds a resident `WillowGame.GlobalsDefinition` (or subclass).
   - When `TheGlobalsDefinition` is `None` or not a `GlobalsDefinition`, reads scalar string `DefaultGlobalsDefinitionName`, loads the configured `GlobalsDefinition` via `DefStore::find` / `ensure_loaded` (returning `None` for empty name or absent export in a present package; refusing with `NotYet { NotPorted }` when the package or an object handle is unavailable/unloaded, with `after_partial_writes` if loads ran), stores `TheGlobalsDefinition`, and runs exact `ChallengeList.PlayerChallenges` numbering after write-free preflight:
     - `ECT_LevelObject` (`1`): skips index `20` (advancing to `21`), skips base-game `"Fyrestone_FindChest"` (`DlcExpansion == None`), writes `LevelChallengeObjectGroupIdx` (scalar byte), increments `group_idx`, and terminates the loop immediately when incremented `group_idx > 127`.
     - `ECT_DesignerTriggered` (`2`): writes `LevelChallengeOneOffIdx` (scalar int) from `0` and increments.
     - `ECT_Stat` (`0`), other types, and `None` entries are skipped unchanged.
   - Read-only preflight helpers (`globals_definition_of`, `globals_definition_loaded`, `globals_definition_resident`, `globals_definition`) remain read-only and return `NotYet { NotPorted }` on uninitialized `TheGlobalsDefinition`.
3. **`PopulationMaster.RemoveSpawnedActor` and `WillowPopulationMaster.RemoveSpawnedActor` (G7, §2.3):**
   - Exact write-free no-op when `TheActor` does not match any `OpportunityList[i].SpawnedActors` entry (or, on `WillowPopulationMaster`, `VehicleSpawnStationSlots[0..2].PooledVehicles`).
   - On `WillowPopulationMaster`, removes the first matching `PooledVehicles` entry across `VehicleSpawnStationSlots[0..2]`, adjusts `PooledVehicleIndex` (`== -> -1`, `< -> idx - 1`, `> -> unchanged`), and syncs `WorldInfo.GRI.PlayerSpawnedVehicles[0..2]` + `bNetDirty` when `GRI` is a resident `WillowGameReplicationInfo` with `Role == ROLE_Authority` (`3`).
   - On base `PopulationMaster`, decrements `ActiveActorCost` by `SpawnCost` on first removal (`!bIsDead`), records `RemovedPopulationActor` (with `bReuseActor`, `CreationFlags`, and `FactoryPath.PathComponentNames`) into `ActorsRemovedWhileUnloaded` when `OpportunityOutermostName` is non-None and either `TheActor` or `LoadedOpportunity` is null, updates `bIsDead` (`bKeepBody == true`) or `bShouldRemove` (`bKeepBody == false`), and compacts `bShouldRemove` entries in place at outermost call exit.
   - Unported live-opportunity callbacks (`OnActorDeath` aspects, loaded `PopulationOpportunity` subclass hooks) and unresident objects refuse write-free with `NotYet { NotPorted }`.

## Verification

- **Verified:** Synthetic Rust unit tests across the workspace (`cargo build --workspace`, `cargo test --workspace`), crate-edge policy (`tests/crate_edges_test.py`), decision-index check (`tools/decisions_index.py`), and `tools/leak_gate.py`.
- **UNVERIFIED:** All rules above remain **UNVERIFIED** in the running Borderlands 2 game until confirmed via a `bl-sdk` session.
