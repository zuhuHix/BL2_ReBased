# 2026-12-05-83: Clean-room analysis of remaining `NotRead` stops in `ow-inventory` globals and material_instances

AI-assisted (Antigravity). Lane `ANALYST-INVENTORY-GLOBALS-AND-MATERIAL-INSTANCES-GAPS` (docs only, clean room,
`docs/LANE_BRIEF.md`).

## Context

`crates/ow-inventory/src/globals.rs` (7 `NotRead` sites) and `crates/ow-inventory/src/equip/material_instances.rs`
(6 `NotRead` sites) together hold 13 remaining `NotRead` stops from earlier partial bindings
(`docs/verification/NATIVE_WILLOW_GLOBALS.md`, decision `2026-11-19-85`;
`docs/verification/NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md`, decision `2026-11-25-75`). This decision records the
clean-room binary and package analysis that closes all 13 `NotRead` stops so a follow-up implementer lane can replace
every remaining `NotRead` in both files with either the exact native rule or a `NotPorted` host-boundary error.

## Decision

Record the complete behavior specifications and host-boundary reclassifications in
`docs/verification/NATIVE_INVENTORY_GLOBALS_AND_MATERIAL_INSTANCES_GAPS.md` (with cross-pointers in
`docs/verification/NATIVE_WILLOW_GLOBALS.md`, `docs/verification/NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md`,
`docs/verification/NATIVE_INDEX.md`, and `docs/verification/GATES.md`):

1. **`crates/ow-inventory/src/globals.rs` (7 of 7 `NotRead` sites closed):**
   - **`WillowGlobals.GetGlobalsDefinition` first-load path (2 sites: null and non-`GlobalsDefinition`):**
     Overwrites `TheGlobalsDefinition` by loading `DefaultGlobalsDefinitionName` via `LoadObject`, then numbers
     `ChallengeList.PlayerChallenges`: `ECT_LevelObject` entries write `LevelChallengeObjectGroupIdx` starting at 0,
     skipping index 20 (20 -> 21), skipping any entry with `DlcExpansion == None` and short object name
     `"Fyrestone_FindChest"` (case-insensitive), and stopping the entire loop once the counter exceeds 127;
     `ECT_DesignerTriggered` entries write `LevelChallengeOneOffIdx` starting at 0.
   - **`PopulationMaster.RemoveSpawnedActor` and `WillowPopulationMaster.RemoveSpawnedActor` (1 site covering both
     classes in the hierarchy):** Base class tracks re-entrancy depth, scans every `OpportunityList` tracker for the
     first matching `SpawnedActors` entry, deducts `SpawnCost` from `ActiveActorCost`, dispatches `OnActorDeath` to
     `LoadedOpportunity.Aspect`/`Aspects` when `bActorDied` is true, invokes the opportunity removal hook (or records
     a `RemovedPopulationActor` entry in `ActorsRemovedWhileUnloaded` when `LoadedOpportunity` or `TheActor` is null),
     marks `bIsDead` when `bKeepBody` is true or `bShouldRemove` when false, and compacts marked entries when the
     outermost call exits. `WillowPopulationMaster` first removes the first matching `SpawnedVehicle` across
     `VehicleSpawnStationSlots[0..2].PooledVehicles`, adjusts `PooledVehicleIndex`, syncs authority
     `WillowGameReplicationInfo.PlayerSpawnedVehicles[0..2]` and `bNetDirty`, then delegates to base
     `PopulationMaster`. Untracked actors are an exact write-free no-op.
   - **Host class-load / residency boundaries (4 sites: `class_named`, `ready_class`, `globals_definition_resident`,
     `lazy_definition`):** Reclassified from `NotRead` to `NotPorted`.
2. **`crates/ow-inventory/src/equip/material_instances.rs` (6 of 6 `NotRead` sites closed):**
   - **`MeshComponent.GetMaterial(int)` (1 site):** Exhaustive 4-family dispatch across all 20 `MeshComponent`
     subclasses in the cooked packages: all 8 `SkeletalMeshComponent` subclasses share the existing
     `SkeletalMeshComponent` rule; all 7 `StaticMeshComponent` subclasses check `Materials[ElementIndex]` then fall
     back to `StaticMesh` LOD 0 `Elements` by `MaterialIndex`; all 4 `ApexComponentBase` subclasses check
     `Materials[ElementIndex]` then delegate to `Asset` (`ApexAsset`); base `MeshComponent` checks
     `Materials[ElementIndex]` only. (On `MeshComponent` and `ApexComponentBase`, negative indices hit a native array
     bounds assertion.)
   - **`MaterialInstance.SetParent` and `SetVectorParameterValue` (2 sites):** Exhaustive dispatch across all 3
     `MaterialInstance` classes: base `MaterialInstance` sets `Parent` unconditionally and makes
     `SetVectorParameterValue` a no-op; `MaterialInstanceConstant` keeps its existing rules;
     `MaterialInstanceTimeVarying` sets `Parent` on change with render-resource refresh, and upserts
     `VectorParameterValues` (`VectorParameterValueOverTime` entries with `StartTime = -1.0`, `bAutoActivate = true`,
     `CycleTime = 1.0`, zero `ExpressionGUID`, and empty `ParameterValueCurve`).
   - **Host residency / class-load / stand-in boundaries (3 sites: `resident`, `plan_instanced` class-not-ready,
     `plan_instanced` first-native-class mismatch):** Reclassified from `NotRead` to `NotPorted`.

## Verification status

- **UNVERIFIED in the running game:** Every native behavior rule above is derived from local package and binary
  inspection; no bl-sdk live session was run.
- **Clean-room and docs-only:** No production code was edited; raw analysis output remains under ignored
  `local/analysis/globals_mat_gaps/`.
