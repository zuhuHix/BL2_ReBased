# Native: WillowGlobals / PopulationMaster and MeshComponent / MaterialInstance gaps (2026-12-05)

AI-assisted (Antigravity). Lane ANALYST-INVENTORY-GLOBALS-AND-MATERIAL-INSTANCES-GAPS, analyst only (clean room,
`docs/LANE_BRIEF.md`; decision `2026-12-05-83`). Raw analysis output stays under ignored
`local/analysis/globals_mat_gaps/`. This note is in our own words: no decompiler output, pseudo-code, addresses,
offsets, vtable indices, or listing structure.

No bl-sdk live session was granted, so **every native behavior rule below is UNVERIFIED in the running game** until
confirmed by live checks. Another lane implements this note from the behavior specification here alone.

## 1. Scope and Closure Summary

This note addresses the **13** recorded `NotRead` stops across two inventory native modules:

- **`crates/ow-inventory/src/globals.rs`** (7 `NotRead` sites):
  - 3 sites closed with full native behavior rules (`WillowGlobals.GetGlobalsDefinition` first-load path for null and
    non-`GlobalsDefinition` values including `ChallengeList` numbering; `PopulationMaster.RemoveSpawnedActor` and
    `WillowPopulationMaster.RemoveSpawnedActor`).
  - 4 sites reclassified as host class-load / residency boundaries (`NotPorted`, not `NotRead`).
- **`crates/ow-inventory/src/equip/material_instances.rs`** (6 `NotRead` sites):
  - 3 sites closed with complete exhaustive native dispatch tables (`MeshComponent.GetMaterial` across all 20
    `MeshComponent` subclasses in the cooked packages; `MaterialInstance.SetParent` and
    `MaterialInstance.SetVectorParameterValue` across all 3 `MaterialInstance` classes).
  - 3 sites reclassified as host residency / class-load / stand-in boundaries (`NotPorted`, not `NotRead`).

### Sources used

1. Prior verification records: `docs/verification/NATIVE_WILLOW_GLOBALS.md` (decision `2026-11-19-85`) and
   `docs/verification/NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md` (decision `2026-11-25-75`).
2. Installed cooked packages (`Core`, `Engine`, `GameFramework`, `GearboxFramework`, `WillowGame`, `GFxUI`, `IpDrv`,
   `OnlineSubsystemSteamworks`, `AkAudio`), via `tools/ghidra/class_layout.py` and class/enum/function inspection.
3. Local read-only inspection of `Borderlands2.exe` through `tools/ghidra/run.ps1` under the machine lock.

---

## 2. `crates/ow-inventory/src/globals.rs` (7 `NotRead` sites)

### 2.1 Site-by-site inventory

| # | Current site | Condition | Disposition |
|---|---|---|---|
| G1 | `class_named` (line 127) | Declared class has no built layout in the host class table | Reclassify to `NotPorted` (host class-load / stand-in boundary; native classes are always built before script runs) |
| G2 | `ready_class` (line 142) | Class layout undefined or bytecode unloaded in a read-only host path | Reclassify to `NotPorted` (host read-only class-load boundary) |
| G3 | `globals_definition_resident` (line 357) | `WillowGame.GlobalsDefinition` is present in the package set but cold (not yet loaded in the class table) | Reclassify to `NotPorted` (host read-only class-load boundary) |
| G4 | `definition_of_class` -> `first_load` (line 396) | `TheGlobalsDefinition` is non-null but is not an instance of `GlobalsDefinition` (or a subclass) | Implement native first-load rule (section 2.2); on-demand `LoadObject` failure due to unloaded host package is `NotPorted` |
| G5 | `held_definition` -> `first_load` (line 403) | `TheGlobalsDefinition` is null (`None`) | Implement native first-load rule (section 2.2); on-demand `LoadObject` failure due to unloaded host package is `NotPorted` |
| G6 | `lazy_definition` (line 418, via `rarity_bands` line 241 and `held_definition` line 410) | `TheGlobalsDefinition` holds an object handle that the host definition store has not materialized | Reclassify to `NotPorted` (host lazy-load / residency boundary) |
| G7 | `register` (line 477) | `GearboxFramework.PopulationMaster.RemoveSpawnedActor` and `WillowGame.WillowPopulationMaster.RemoveSpawnedActor` | Implement native behavior rule (section 2.3); unported opportunity/Kismet/encounter hooks remain `NotPorted` |

### 2.2 `WillowGlobals.GetGlobalsDefinition()` first-load and `ChallengeList` numbering (closes G4, G5)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

`NATIVE_WILLOW_GLOBALS.md` section 4 previously recorded that `GetGlobalsDefinition` loads the configured
`GlobalsDefinition` on first call and numbers challenges, without documenting the exact numbering rules.

- **Inputs:** receiver `WillowGlobals` (`TheGlobalsDefinition`, `DefaultGlobalsDefinitionName`), the loaded
  `GlobalsDefinition` object (if any), and its `ChallengeList.PlayerChallenges` array (each entry's `ChallengeType`,
  `DlcExpansion`, and short object name).
- **Observable results:**
  - **Cached hit:** if `TheGlobalsDefinition` is already an instance of `WillowGame.GlobalsDefinition` (or a subclass),
    returns `TheGlobalsDefinition` unchanged with zero writes.
  - **First-load / type mismatch (closes both G5 and G4 identically):** if `TheGlobalsDefinition` is null **or** points
    to an object that is not a `GlobalsDefinition`, resolves `DefaultGlobalsDefinitionName` via `LoadObject` for class
    `GlobalsDefinition` (yielding null if the name is empty or loading fails), stores the result into
    `TheGlobalsDefinition` (overwriting any non-`GlobalsDefinition` reference without error), and returns that updated
    reference.
  - **Challenge numbering (when the loaded `TheGlobalsDefinition` and its `ChallengeList` are both non-null):**
    - Starting from `group_idx = 0` (`ECT_LevelObject`, enum value `1`) and `one_off_idx = 0` (`ECT_DesignerTriggered`,
      enum value `2`), `ChallengeList.PlayerChallenges` entries are numbered in index order from `0` until the end of
      the array or until `group_idx` exceeds `127`:
    - Null entries and entries with any other `ChallengeType` (including `ECT_Stat`, enum value `0`) are skipped with no
      writes and no counter increments.
    - For `ECT_LevelObject` (`1`):
      - Index `20` is never assigned (when `group_idx == 20`, it advances to `21`).
      - An entry whose `DlcExpansion` is null **and** whose short object name matches `"Fyrestone_FindChest"`
        case-insensitively is skipped (neither writes `LevelChallengeObjectGroupIdx` nor increments `group_idx`).
      - All other `ECT_LevelObject` entries receive `LevelChallengeObjectGroupIdx = group_idx` (unsigned 8-bit byte),
        and `group_idx` increments by `1`.
      - As soon as the incremented `group_idx` exceeds `127`, numbering stops immediately (no later entries of any
        `ChallengeType` in `PlayerChallenges` are visited or written).
    - For `ECT_DesignerTriggered` (`2`): receives `LevelChallengeOneOffIdx = one_off_idx` (32-bit signed integer), and
      `one_off_idx` increments by `1`.
- **Side effects and observable ordering constraints:**
  - `TheGlobalsDefinition` is updated before `ChallengeList` numbering runs; if `TheGlobalsDefinition` or
    `ChallengeList` is null, no challenge properties are written.
  - Because `ChallengeList.PlayerChallenges` is processed in ascending index order and terminates immediately once
    `group_idx > 127`, the cutoff affects all subsequent entries in the array, including any trailing
    `ECT_DesignerTriggered` entries.

**Host implementation guidance:**

- When `DefaultGlobalsDefinitionName` is empty, the first-load path writes null to `TheGlobalsDefinition` and returns
  null with no package load required.
- When `DefaultGlobalsDefinitionName` names a resident or loadable `GlobalsDefinition`, the host performs the load,
  stores `TheGlobalsDefinition`, and applies the `ChallengeList.PlayerChallenges` numbering contract above.
- If the host cannot load an unloaded `GlobalsDefinition` by string path (or encounters an unloaded `ChallengeList` /
  `ChallengeDefinition` handle in a non-loading store), it stops with `NotPorted` (not `NotRead`).

### 2.3 `PopulationMaster.RemoveSpawnedActor` and `WillowPopulationMaster.RemoveSpawnedActor` (closes G7)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

**Signature:**
`native final function RemoveSpawnedActor(Actor TheActor, optional bool bKeepBody, optional bool bActorDied)` declared
on `GearboxFramework.PopulationMaster`.

**Complete class hierarchy:** Across all 9 script packages, `PopulationMaster` has **exactly 2** classes:
- `GearboxFramework.PopulationMaster` (base implementation),
- `WillowGame.WillowPopulationMaster` (only override).

#### Base `GearboxFramework.PopulationMaster.RemoveSpawnedActor(TheActor, bKeepBody, bActorDied)`

- **Inputs:** receiver `PopulationMaster` (`OpportunityList`, `ActiveActorCost`), target `TheActor` (may be null),
  `bKeepBody` (`bool`), and `bActorDied` (`bool`).
- **Observable results:**
  - Every `PopulationOpportunityTracker` in `OpportunityList` (index `0 .. OpportunityList.len() - 1`) is checked;
    matching in one tracker does **not** stop scanning later trackers.
  - Within each tracker, only the **first** `SpawnedPopulationActor` entry in `tracker.SpawnedActors` (from index `0`)
    whose `SpawnedActor == TheActor` matches (note: null `TheActor` matches a null `SpawnedActor` entry).
  - If `TheActor` matches no entry in any tracker, the call is a write-free no-op.
  - **First-time death/removal accounting (only when the matched `entry.bIsDead` is false):**
    - Subtracts `entry.SpawnCost` from `this.ActiveActorCost`.
    - When `bActorDied` is true and `tracker.LoadedOpportunity` is non-null, dispatches script event
      `OnActorDeath(TheActor)` on `LoadedOpportunity.Aspect` (if non-null) and on each non-null element of
      `LoadedOpportunity.Aspects` in index order (shared identically by all 8 `PopulationOpportunity` subclasses:
      `PopulationOpportunity`, `PopulationOpportunityArea`, `PopulationOpportunityCloner`,
      `PopulationOpportunityCombat`, `PopulationOpportunityPoint`, `PopulationOpportunityDen`,
      `PopulationOpportunityDen_Dynamic`, and `WillowPopulationOpportunityPoint`).
    - When `tracker.OpportunityOutermostName` is non-`None`, runs the opportunity removal notification (shared unchanged
      by `PopulationMaster` and `WillowPopulationMaster`):
      - If both `TheActor` and `tracker.LoadedOpportunity` are non-null, dispatches the subclass-specific loaded
        opportunity removal hook (section 2.3.1).
      - Otherwise (either `TheActor` or `tracker.LoadedOpportunity` is null), appends a `RemovedPopulationActor` entry
        to `tracker.ActorsRemovedWhileUnloaded` with `bReuseActor = entry.Reuse`, `CreationFlags = entry.CreationFlags`,
        and `FactoryPath` set to the `NameBasedObjectPath` of `entry.SpawnFactory`.
  - **Entry disposition (applies even if `entry.bIsDead` was already true):**
    - If `bKeepBody` is false: marks `entry.bShouldRemove = true` for deferred compaction.
    - If `bKeepBody` is true: sets `entry.bIsDead = true` and leaves the entry in `SpawnedActors` (so a subsequent
      cleanup call with `bKeepBody == false` skips cost accounting and notifications and only marks `bShouldRemove`).
- **Side effects and observable ordering constraints:**
  - For each matched tracker with `entry.bIsDead == false`, `ActiveActorCost` is decremented before `OnActorDeath`,
    which runs before the loaded-opportunity removal hook (or `ActorsRemovedWhileUnloaded` append), and entry
    disposition (`bShouldRemove` / `bIsDead`) is written after notifications.
  - Removal of `bShouldRemove` entries from `SpawnedActors` is **deferred until the outermost `RemoveSpawnedActor` call
    exits** (tracked via re-entrancy depth so nested re-entrant calls triggered by `OnActorDeath` / opportunity hooks do
    not shift array indices mid-iteration); on outermost exit, every tracker's `SpawnedActors` is compacted in place
    preserving relative order of surviving entries.

#### 2.3.1 Loaded-opportunity removal hooks across all 8 `PopulationOpportunity` subclasses

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

When `tracker.LoadedOpportunity` and `TheActor` are both non-null, one of 6 native subclass contracts applies across the
8 `PopulationOpportunity` classes; every subclass ends by running the base `PopulationOpportunity` tail:

- **Base `PopulationOpportunity` tail:** If `Aspect != None` or `Aspects` is non-empty and the opportunity has zero
  alive actors left, evaluates whether any actors remain to spawn/stay alive and dispatches script event
  `AllActorsRemoved(bool)` on `Aspect` (if non-null) and on each non-null element of `Aspects` in order.
- **`PopulationOpportunityPoint` and `WillowPopulationOpportunityPoint`:** Notifies `SequenceActionLink` (if non-null)
  of actor removal, clears `bActiveSpawn` to false, and if `entry.Reuse` is true clears `bHasSpawned` to false; then
  runs the base tail.
- **`PopulationOpportunityCloner`:** Checks whether active count was at or above `MaxActiveActors` (when not blocked),
  decrements `NumActiveActors`, decrements `NumTotalActors` when `entry.Reuse` is true, notifies `SequenceActionLink`
  (if non-null), triggers an immediate clone spawn if both `RespawnDelay` and `RespawnDelayAfterDeath` are zero or
  starts the `CloneTimer` timer using `RespawnDelayAfterDeath` when positive (clearing `bReadyToSpawn`); then runs the
  base tail.
- **`PopulationOpportunityArea`:** Unpacks the spawn-option index (bits 8..15) and sub-index (bits 0..7) from
  `entry.CreationFlags`, decrements the corresponding `SpawnData` active count (and total count when `entry.Reuse` is
  true), notifies `SequenceActionLink` (if non-null), updates the option's next respawn time from
  `WorldInfo.TimeSeconds` when dropping from cap with a positive delay; then runs the base tail.
- **`PopulationOpportunityCombat`:** Decrements its active member count (and total count when `entry.Reuse` is true),
  notifies `ParentEncounter` (if non-null), notifies `SequenceActionLink` (if non-null), removes `TheActor` from
  `SpawnedMembers` if `TheActor` is a `GearboxPawn`, dispatches `TriggerKismetSingleDeathEvent` (or
  `TriggerKismetDeathEvent` when exhausted with zero active members remaining); then runs the base tail.
- **`PopulationOpportunityDen` and `PopulationOpportunityDen_Dynamic`:** When `entry.CreationFlags == -1`, decrements
  the auxiliary member count (only if `TheActor` is a `WillowPawn`); otherwise returns early if the active count is
  already less than 1, else decrements the active count (and total count when `entry.Reuse` is true). Removes
  `TheActor` from `SpawnedDenMembers`, notifies `ParentEncounter` (if non-null and actor qualifies), notifies
  `SequenceActionLink` (if non-null), dispatches `TriggerKismetDeathEvent` when exhausted with zero remaining members;
  then runs the base tail.

#### Override `WillowGame.WillowPopulationMaster.RemoveSpawnedActor(TheActor, bKeepBody, bActorDied)`

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

- **Inputs:** receiver `WillowPopulationMaster` (`VehicleSpawnStationSlots[0..2]`), `WorldInfo.GRI` (if a
  `WillowGameReplicationInfo`), and `(TheActor, bKeepBody, bActorDied)`.
- **Observable results:**
  - Searches `VehicleSpawnStationSlots[0..2]` in slot order, and each slot's `PooledVehicles` linearly from index `0`,
    stopping at the **first** matching `SpawnedVehicle == TheActor` across both slots.
  - On that first match at `matched_idx`:
    - Removes the matched entry from `slot.PooledVehicles` preserving order.
    - Updates `slot.PooledVehicleIndex`: sets to `-1` if `PooledVehicleIndex == matched_idx`, decrements by `1` if
      `matched_idx < PooledVehicleIndex`, or leaves it unchanged otherwise.
    - On authority (`WorldInfo.GRI` is a non-null `WillowGameReplicationInfo` with `Role == ROLE_Authority`, enum value
      `3`): recomputes each slot `i` in `0..2`'s active vehicle (`slot.PooledVehicles[idx].SpawnedVehicle` when
      `0 <= slot.PooledVehicleIndex < slot.PooledVehicles.len()`, else null), writes any changed slot to
      `GRI.PlayerSpawnedVehicles[i]`, and sets `GRI.bNetDirty` to `true` if either slot changed or `false` if neither
      changed.
  - Regardless of whether a pooled vehicle matched, delegates to base
    `PopulationMaster.RemoveSpawnedActor(TheActor, bKeepBody, bActorDied)`.
- **Side effects and observable ordering constraints:**
  - Vehicle pool removal and `GRI.PlayerSpawnedVehicles` / `bNetDirty` sync complete **before** base
    `PopulationMaster.RemoveSpawnedActor` runs (so any `OnActorDeath` / opportunity callbacks observe the updated vehicle
    pool and GRI state).

**Host implementation guidance:**

- **Fast-path no-op:** When `TheActor` does not appear in any `OpportunityList[i].SpawnedActors` entry (and, on
  `WillowPopulationMaster`, does not appear in either `VehicleSpawnStationSlots[0..2].PooledVehicles`), the native is
  an exact write-free no-op.
- When `TheActor` matches an entry, the host implements the reflected array/field updates (`PooledVehicles`,
  `PooledVehicleIndex`, `GRI.PlayerSpawnedVehicles`, `ActiveActorCost`, `bIsDead`, `bShouldRemove`, deferred
  compaction, and `ActorsRemovedWhileUnloaded` when `LoadedOpportunity == None`). Any unported live-opportunity
  callback (`OnActorDeath`, `AllActorsRemoved`, `SequenceActionLink`, `ParentEncounter`, `CloneTimer`, Kismet death
  events) stops with `NotPorted` rather than `NotRead`.

---

## 3. `crates/ow-inventory/src/equip/material_instances.rs` (6 `NotRead` sites)

### 3.1 Site-by-site inventory

| # | Current site | Condition | Disposition |
|---|---|---|---|
| M1 | `resident` (line 115) | Object handle unloaded, failed, or short-slot in host object store | Reclassify to `NotPorted` (host residency boundary) |
| M2 | `get_material` (line 183) | `MeshComponent.GetMaterial(int)` on classes outside `SkeletalMeshComponent` / `GearboxSkeletalMeshComponent` | Implement complete dispatch table for all 20 `MeshComponent` subclasses (section 3.2); native `StaticMesh` LOD / `ApexAsset` fallback stays `NotPorted` when asset data is unavailable |
| M3 | `plan_set_parent` (line 237) | `MaterialInstance.SetParent(MaterialInterface)` outside `MaterialInstanceConstant` | Implement complete dispatch table for all 3 `MaterialInstance` classes (section 3.3) |
| M4 | `plan_set_vector` (line 330) | `MaterialInstance.SetVectorParameterValue(name, LinearColor)` outside `MaterialInstanceConstant` | Implement complete dispatch table for all 3 `MaterialInstance` classes (section 3.4) |
| M5 | `plan_instanced` (line 411) | `Engine.MaterialInstanceConstant` class not ready or class default object not built | Reclassify to `NotPorted` (host class-load / default-build boundary) |
| M6 | `plan_instanced` (line 417) | `Engine.MaterialInstanceConstant` first native class mismatch (synthetic/stand-in class) | Reclassify to `NotPorted` (host stand-in boundary; all 3 native `MaterialInstance` classes are now read) |

### 3.2 `MeshComponent.GetMaterial(int ElementIndex)` across all 20 subclasses (closes M2)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

- **Inputs:** receiver `MeshComponent` (one of the **20** classes under `Engine.MeshComponent` across all 9 cooked
  script packages), its `Materials` override array, class-specific mesh/asset reference (`SkeletalMesh`, `StaticMesh`,
  or `Asset`), and `ElementIndex` (`int`).
- **Observable results by nearest native family (4 families covering all 20 classes):**
  - **`SkeletalMeshComponent` family (8 classes):** `Engine.SkeletalMeshComponent`,
    `GearboxFramework.GearboxSkeletalMeshComponent`, `WillowGame.CustomSkeletalMeshComponent`,
    `WillowGame.GearLikenessMeshComponent`, `WillowGame.WillowPreviewComponent`, `WillowGame.PerchPreviewComponent`,
    `WillowGame.PhysicsJumpPreviewComponent`, `WillowGame.WillowPopulationPointPreviewComponent`.
    - Matches the existing `NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md` section 4.1 contract: returns
      `Materials[ElementIndex]` when in bounds and non-null, else `SkeletalMesh.Materials[ElementIndex]` when
      `SkeletalMesh` is non-null and in bounds, else null. Extending the family check in `material_instances.rs` to
      check inheritance from `Engine.SkeletalMeshComponent` covers all 8 classes (and any script subclass).
  - **`StaticMeshComponent` family (7 classes):** `Engine.StaticMeshComponent`, `Engine.BlockingMeshComponent`,
    `Engine.CoverMeshComponent`, `Engine.InstancedStaticMeshComponent`, `Engine.InteractiveFoliageComponent`,
    `Engine.SplineMeshComponent`, `GearboxFramework.GearboxStaticMeshComponent`.
    - Resolves at LOD `0`: returns `Materials[ElementIndex]` when `0 <= ElementIndex < Materials.len()` and non-null;
      otherwise, if `StaticMesh` is non-null and has LOD `0`, returns the `Material` reference of the first entry in
      LOD `0`'s `Elements` list whose `MaterialIndex == ElementIndex`; otherwise returns null.
    - **Host guidance:** non-null `Materials[ElementIndex]` overrides and `StaticMesh == None` resolve purely from
      reflected properties; falling back to serialized `StaticMesh` LOD `0` `Elements` is a mesh-asset decoding
      boundary (`NotPorted` if the host has not loaded native `StaticMesh` LOD element materials, or implemented
      directly when exposed).
  - **`ApexComponentBase` family (4 classes):** `Engine.ApexComponentBase`, `Engine.ApexDynamicComponent`,
    `Engine.ApexStaticComponent`, `Engine.ApexStaticDestructibleComponent`.
    - For `0 <= ElementIndex < Materials.len()`, returns `Materials[ElementIndex]` when non-null; otherwise returns null
      if `Asset` (`ApexAsset`) is null, or delegates to `Asset`'s material lookup for `ElementIndex`. Negative
      `ElementIndex` values trigger a native array bounds assertion rather than returning null.
    - **Host guidance:** non-null in-bounds `Materials` entries and `Asset == None` resolve directly from reflected
      properties; negative `ElementIndex` (native assertion) or fallback into a non-null `ApexAsset` stops with
      `NotPorted`.
  - **Base `Engine.MeshComponent` (1 class):**
    - For `0 <= ElementIndex < Materials.len()`, returns `Materials[ElementIndex]` if non-null else null; for
      `ElementIndex >= Materials.len()`, returns null. Negative `ElementIndex` triggers a native array bounds assertion.
    - **Host guidance:** resolves directly from reflected `Materials` for all non-negative indices; negative indices
      stop with `NotPorted` (native bounds-assertion trap).
- **Side effects and observable ordering constraints:** read-only query; produces no reflected property mutations.

### 3.3 `MaterialInstance.SetParent(MaterialInterface NewParent)` across all 3 classes (closes M3)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

- **Inputs:** receiver `MaterialInstance` (one of the **3** classes across all 9 cooked script packages) and `NewParent`
  (`MaterialInterface`, may be null).
- **Observable results by nearest native class:**
  - **`Engine.MaterialInstance` (base class):** unconditionally writes `this.Parent = NewParent` (no equality check, no
    render-resource refresh).
  - **`Engine.MaterialInstanceConstant`:** matches `NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md` section 4.2 — when
    `this.Parent != NewParent`, writes `this.Parent = NewParent` and refreshes render-side resources (no other reflected
    properties change).
  - **`Engine.MaterialInstanceTimeVarying`:** when `this.Parent != NewParent`, writes `this.Parent = NewParent` and
    refreshes render-side parent and parameter-over-time resources (no other reflected properties change).
- **Side effects and observable ordering constraints:** all three native classes leave the exact same reflected property
  state (`this.Parent == NewParent`, no-op when already equal on `MaterialInstanceConstant` and
  `MaterialInstanceTimeVarying`, direct write on base `MaterialInstance`). Any script subclass inherits its nearest
  native ancestor's behavior.

### 3.4 `MaterialInstance.SetVectorParameterValue(name ParameterName, LinearColor Value)` across all 3 classes (closes M4)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

- **Inputs:** receiver `MaterialInstance` (one of the **3** classes across all 9 cooked script packages),
  `ParameterName` (`name`), and `Value` (`LinearColor` with float components `R, G, B, A`).
- **Observable results by nearest native class:**
  - **`Engine.MaterialInstance` (base class):** exact write-free no-op (zero reads, zero writes).
  - **`Engine.MaterialInstanceConstant`:** matches `NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md` section 4.3 — linear scan
    of `VectorParameterValues` (`VectorParameterValue` structs) by exact `ParameterName`, updating `ParameterValue` when
    any component differs or appending a new entry with zero `ExpressionGUID`.
  - **`Engine.MaterialInstanceTimeVarying`:** scans `VectorParameterValues` (array of `VectorParameterValueOverTime`
    structs, inheriting `ParameterValueOverTime`) from index `0` for the **first** entry whose
    `ParameterName == ParameterName` (exact name match):
    - **Existing entry:** compares all four float components (`R, G, B, A`) against `Value` using IEEE float inequality
      (`!=`). Only when at least one component differs does it write `entry.ParameterValue = Value` and queue the
      render-side vector parameter update.
    - **No matching entry:** appends a new `VectorParameterValueOverTime` entry initialized to `ExpressionGUID` = zero
      GUID (`A = 0, B = 0, C = 0, D = 0`), `StartTime = -1.0`, `ParameterName = ParameterName`, `bLoop = false`,
      `bAutoActivate = true`, `CycleTime = 1.0`, `bNormalizeTime = false`, `OffsetTime = 0.0`, `bOffsetFromEnd = false`,
      `ParameterValue = Value`, and `ParameterValueCurve` = empty `InterpCurveVector` (`Points` empty,
      `InterpMethod = 0`), and queues the render-side vector parameter update.
- **Side effects and observable ordering constraints:** render-side parameter updates are non-reflected render-thread
  side effects and are skipped on existing entries when all four float components already compare equal; newly appended
  entries always queue the render-side update.

---

## 4. Existing Unit Tests Touching Reclassified `NotRead` Sites

An implementer lane updating `globals.rs` and `material_instances.rs` should expect to update these existing unit-test
assertions that currently assert `NotRead`:

- **`crates/ow-inventory/src/globals_tests.rs`:**
  - Lines 246–254: `GetGlobalsDefinition` with null and non-`GlobalsDefinition` `TheGlobalsDefinition` (now exercises
    the first-load path and `ChallengeList` numbering, or `NotPorted` when the configured definition cannot be loaded).
  - Line 281: `PopulationMaster.RemoveSpawnedActor` (now exercises the implemented no-op / removal rules).
  - Lines 438–474: read-only / unloaded class-table and lazy-definition checks (reclassified to `NotPorted`).
- **`crates/ow-inventory/src/equip/material_instances_tests.rs`:**
  - Lines 335–340: helper asserting `NotRead` for unloaded objects, non-`SkeletalMeshComponent` `GetMaterial`,
    non-`MaterialInstanceConstant` `SetParent`/`SetVectorParameterValue`, and unready `MaterialInstanceConstant` class
    (now either implemented for the read native subclasses or reclassified to `NotPorted` for host boundaries).

---

## 5. Verification Plan (for a future live bl-sdk session)

All rules in sections 2 and 3 are currently **UNVERIFIED** in the running game. When a live bl-sdk session is granted:

1. **Challenge-list numbering:** Inspect `TheGlobalsDefinition.ChallengeList.PlayerChallenges` in the live game and
   confirm `LevelChallengeObjectGroupIdx` skips 20, skips `"Fyrestone_FindChest"` (when `DlcExpansion == None`), and
   `LevelChallengeOneOffIdx` counts `ECT_DesignerTriggered` entries from 0.
2. **`PopulationMaster.RemoveSpawnedActor`:** Call on an untracked actor (verify no-op) and observe `ActiveActorCost`,
   `OpportunityList[i].SpawnedActors`, `bIsDead`, `bShouldRemove`, and `WillowPopulationMaster.VehicleSpawnStationSlots`
   when a tracked pawn or pooled vehicle is removed with `bKeepBody` false vs true.
3. **`MeshComponent.GetMaterial`:** Call on a `StaticMeshComponent` (with and without a `Materials` override), a
   `MeshComponent`, and a `CustomSkeletalMeshComponent` / `GearLikenessMeshComponent`.
4. **`MaterialInstanceTimeVarying`:** Construct a transient `MaterialInstanceTimeVarying`, call `SetParent` and
   `SetVectorParameterValue`, and inspect `Parent` and `VectorParameterValues[0]` (`StartTime == -1.0`,
   `bAutoActivate == true`, `CycleTime == 1.0`, `ParameterValue`).
