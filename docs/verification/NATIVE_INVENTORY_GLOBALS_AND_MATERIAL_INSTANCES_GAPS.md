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
`GlobalsDefinition` on first call and numbers challenges, without documenting the exact numbering rules. Binary
inspection closes the full behavior:

1. **Cast check:** `GetGlobalsDefinition` checks whether `this.TheGlobalsDefinition` is an instance of
   `WillowGame.GlobalsDefinition` (or any subclass).
   - If it is, the function returns `this.TheGlobalsDefinition` immediately with zero writes.
   - If `this.TheGlobalsDefinition` is null **or** points to an object that is not a `GlobalsDefinition` (closing both
     G5 and G4 identically), execution enters the first-load branch.
2. **Load and store:**
   - The native loads the `GlobalsDefinition` object named by `this.DefaultGlobalsDefinitionName` (a string property on
     `WillowGlobals`) via `LoadObject` for class `GlobalsDefinition`.
   - It writes the result (a `GlobalsDefinition` object reference, or null if the name is empty or loading fails) into
     `this.TheGlobalsDefinition`.
   - Note that a non-`GlobalsDefinition` object already stored in `TheGlobalsDefinition` is overwritten by this load,
     not preserved and not treated as an error.
3. **Challenge-list numbering (when `this.TheGlobalsDefinition` is non-null):**
   - The native reads `this.TheGlobalsDefinition.ChallengeList` (a `PlayerChallengeListDefinition` object reference).
   - If `ChallengeList` is null, numbering returns immediately with no further writes.
   - Otherwise, it initializes two zero-based integer counters:
     - `group_idx = 0` (for `ECT_LevelObject` challenges),
     - `one_off_idx = 0` (for `ECT_DesignerTriggered` challenges).
   - It iterates `ChallengeList.PlayerChallenges` in order from index 0:
     - **Null entry:** skip.
     - **`ChallengeType == ECT_LevelObject` (enum value 1):**
       1. If `group_idx == 20`, advance `group_idx` to `21` (index 20 is skipped).
       2. Check the hard-coded exception: if the challenge's `DlcExpansion` is null **and** the challenge object's own
          short object name matches `"Fyrestone_FindChest"` case-insensitively, skip numbering this entry (do not write
          `LevelChallengeObjectGroupIdx` and do not increment `group_idx`).
       3. Otherwise, write `LevelChallengeObjectGroupIdx = group_idx` (as an unsigned 8-bit byte) on the challenge
          object, then increment `group_idx` by 1.
       4. If the incremented `group_idx` is strictly greater than `127`, terminate the numbering loop immediately and
          return (any remaining entries in `PlayerChallenges` are not visited).
     - **`ChallengeType == ECT_DesignerTriggered` (enum value 2):**
       - Write `LevelChallengeOneOffIdx = one_off_idx` (as a 32-bit signed integer) on the challenge object, then
         increment `one_off_idx` by 1.
     - **Any other `ChallengeType` (including `ECT_Stat`, enum value 0):** skip without writing or incrementing either
       counter.
4. **Return value:** returns the updated `this.TheGlobalsDefinition` (or null if the load yielded null).

**Host implementation guidance:**

- When `DefaultGlobalsDefinitionName` is empty, the first-load path writes null to `TheGlobalsDefinition` and returns
  null with no package load required.
- When `DefaultGlobalsDefinitionName` names a resident or loadable `GlobalsDefinition`, the host performs the load,
  stores `TheGlobalsDefinition`, and runs the exact `ChallengeList.PlayerChallenges` numbering above.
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

1. **Re-entrancy tracking:** Increments a re-entrancy depth counter on entry (`is_outermost = (depth == 1)`). A
   companion deferred-compaction flag tracks whether any entry was marked for removal during this call tree.
2. **Outer scan over `OpportunityList`:** Iterates every `PopulationOpportunityTracker` entry `opp_idx` in
   `this.OpportunityList` from index 0 to `OpportunityList.len() - 1`:
   - Scans `tracker.SpawnedActors` (array of `SpawnedPopulationActor` structs) linearly from index 0 for the **first**
     entry whose `SpawnedActor == TheActor`.
     - If no entry in this tracker matches, advances to the next tracker.
     - Note: the comparison does not guard against `TheActor == None`; if `TheActor` is null and a `SpawnedActors`
       entry holds a null `SpawnedActor`, that entry matches.
   - **On match at `spawn_idx`:**
     - **First-time death/removal accounting (only when `entry.bIsDead` is false):**
       1. Decrements `this.ActiveActorCost` by `entry.SpawnCost`.
       2. If `bActorDied` is true **and** `tracker.LoadedOpportunity` is non-null: notifies `LoadedOpportunity` of the
          actor's death. All 8 `PopulationOpportunity` subclasses in the cooked packages (`PopulationOpportunity`,
          `PopulationOpportunityArea`, `PopulationOpportunityCloner`, `PopulationOpportunityCombat`,
          `PopulationOpportunityPoint`, `PopulationOpportunityDen`, `PopulationOpportunityDen_Dynamic`, and
          `WillowPopulationOpportunityPoint`) share the exact same death notification:
          - If `LoadedOpportunity.Aspect` is non-null, dispatches script event `OnActorDeath(TheActor)` on it.
          - For each non-null element of `LoadedOpportunity.Aspects` in index order, dispatches script event
            `OnActorDeath(TheActor)` on it.
       3. Runs the internal opportunity removal notification (shared unchanged by `PopulationMaster` and
          `WillowPopulationMaster`) with `(opp_idx, TheActor, entry.CreationFlags, entry.Reuse, entry.SpawnFactory)`:
          - Guards on `tracker.OpportunityOutermostName` being non-null (a `None` name skips this entire step).
          - If `TheActor` is non-null **and** `tracker.LoadedOpportunity` is non-null: dispatches the subclass-specific
            opportunity actor-removed handler (section 2.3.1 below) and returns.
          - Otherwise (either `TheActor` is null or `tracker.LoadedOpportunity` is null): appends a new
            `RemovedPopulationActor` entry to `tracker.ActorsRemovedWhileUnloaded` with `bReuseActor = entry.Reuse`,
            `CreationFlags = entry.CreationFlags`, and `FactoryPath` populated as the `NameBasedObjectPath` of
            `entry.SpawnFactory`.
     - **Entry disposition (runs even if `entry.bIsDead` was already true):**
       - If `bKeepBody` is **false**: sets `entry.bShouldRemove = true` and sets the deferred-compaction flag.
       - If `bKeepBody` is **true**: sets `entry.bIsDead = true` (retaining the entry in `SpawnedActors` so a later
         cleanup call with `bKeepBody == false` skips cost accounting and notifications and only marks
         `bShouldRemove = true`).
   - Continues to the next tracker in `OpportunityList` (it does **not** break out of `OpportunityList` after matching
     in one tracker).
3. **Outermost deferred compaction:** When `is_outermost` is true **and** the deferred-compaction flag is set:
   - Walks every tracker in `OpportunityList` in order and removes in place (preserving remaining order) every
     `SpawnedActors` entry whose `bShouldRemove` flag is true.
   - Clears the deferred-compaction flag.
4. **Exit:** Decrements the re-entrancy depth counter.

#### 2.3.1 Loaded-opportunity removal hooks across all 8 `PopulationOpportunity` subclasses

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

When `tracker.LoadedOpportunity` and `TheActor` are both non-null, step 2.3 dispatches one of 6 native overrides across
the 8 `PopulationOpportunity` classes; every override ends by calling the base `PopulationOpportunity` tail:

- **Base `PopulationOpportunity` tail:** If `Aspect != None` or `Aspects` is non-empty, checks whether the opportunity
  has zero alive actors left; if so, evaluates whether any actors remain to spawn/stay alive and dispatches script
  event `AllActorsRemoved(bool)` on `Aspect` (if non-null) and on each non-null element of `Aspects` in order.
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

Before delegating to base `PopulationMaster.RemoveSpawnedActor(TheActor, bKeepBody, bActorDied)`:

1. Iterates the 2-element fixed array `this.VehicleSpawnStationSlots[0..2]`:
   - Scans `slot.PooledVehicles` (array of `VehicleSpawnStationPooledVehicle`) linearly from index 0 for the first
     entry whose `SpawnedVehicle == TheActor`.
   - On the **first match** across both slots (stops scanning both loops immediately after this match):
     1. Removes the matched entry at `matched_idx` from `slot.PooledVehicles` (preserving order).
     2. Adjusts `slot.PooledVehicleIndex`:
        - If `slot.PooledVehicleIndex == matched_idx`: sets `slot.PooledVehicleIndex = -1`.
        - Else if `matched_idx < slot.PooledVehicleIndex`: decrements `slot.PooledVehicleIndex` by 1.
        - Otherwise leaves `slot.PooledVehicleIndex` unchanged.
     3. Syncs `WillowGameReplicationInfo.PlayerSpawnedVehicles[0..2]` on authority:
        - Resolves the current world's `WorldInfo.GRI` cast to `WillowGameReplicationInfo`; if non-null and
          `Role == ROLE_Authority` (enum value 3):
          - For each slot `i` in `0..2`, computes the slot's current vehicle (`slot.PooledVehicles[idx].SpawnedVehicle`
            when `0 <= slot.PooledVehicleIndex < slot.PooledVehicles.len()`, else null).
          - If `GRI.PlayerSpawnedVehicles[i]` differs, writes the new vehicle reference and records that a change
            occurred.
          - Sets `GRI.bNetDirty` to true if either slot changed, or false if neither slot changed.
2. Always calls base `PopulationMaster.RemoveSpawnedActor(TheActor, bKeepBody, bActorDied)`.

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

Across all 9 cooked script packages, `Engine.MeshComponent` has **exactly 20** classes (itself plus 19 subclasses).
Every class dispatches to one of **four** native `GetMaterial` implementations based on its nearest native ancestor:

1. **`SkeletalMeshComponent` family (8 classes — identical to already-implemented `Engine.SkeletalMeshComponent.GetMaterial`):**
   - `Engine.SkeletalMeshComponent`
   - `GearboxFramework.GearboxSkeletalMeshComponent`
   - `WillowGame.CustomSkeletalMeshComponent`
   - `WillowGame.GearLikenessMeshComponent`
   - `WillowGame.WillowPreviewComponent`
   - `WillowGame.PerchPreviewComponent`
   - `WillowGame.PhysicsJumpPreviewComponent`
   - `WillowGame.WillowPopulationPointPreviewComponent`
   - **Rule:** Already documented in `NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md` section 4.1 (`Materials[ElementIndex]` if
     in bounds and non-null, else `SkeletalMesh.Materials[ElementIndex]` if `SkeletalMesh` is non-null and in bounds,
     else null). Extending the existing family check in `material_instances.rs` to check inheritance from
     `Engine.SkeletalMeshComponent` covers all 8 classes (and any script subclass of them) automatically.

2. **`StaticMeshComponent` family (7 classes — `Engine.StaticMeshComponent.GetMaterial`):**
   - `Engine.StaticMeshComponent`
   - `Engine.BlockingMeshComponent`
   - `Engine.CoverMeshComponent`
   - `Engine.InstancedStaticMeshComponent`
   - `Engine.InteractiveFoliageComponent`
   - `Engine.SplineMeshComponent`
   - `GearboxFramework.GearboxStaticMeshComponent`
   - **Rule:** Calls `GetMaterial(ElementIndex, 0)` (LOD index 0):
     1. If `0 <= ElementIndex < this.Materials.len()` and `this.Materials[ElementIndex]` is non-null: returns
        `this.Materials[ElementIndex]`.
     2. Otherwise, if `this.StaticMesh` is non-null and `this.StaticMesh` has at least one LOD model (LOD 0 exists):
        iterates the native LOD 0 element list (`LODModels[0].Elements`) in order and returns the `Material` object
        reference of the first element whose `MaterialIndex == ElementIndex`.
     3. Otherwise returns null.
   - **Host guidance:** Step 1 (non-null override in `this.Materials`) and the `this.StaticMesh == None` case resolve
     purely from reflected properties. When `this.Materials[ElementIndex]` is absent/null and `this.StaticMesh` is
     non-null, reading the native serialized `StaticMesh` LOD 0 `Elements` material table is a mesh-asset decoding
     boundary (`NotPorted` if the host has not loaded native `StaticMesh` LOD element materials, or implemented
     directly if the host exposes LOD 0 `MaterialIndex -> Material` lookup).

3. **`ApexComponentBase` family (4 classes — `Engine.ApexComponentBase.GetMaterial`):**
   - `Engine.ApexComponentBase`
   - `Engine.ApexDynamicComponent`
   - `Engine.ApexStaticComponent`
   - `Engine.ApexStaticDestructibleComponent`
   - **Rule:**
     1. Checks `ElementIndex < this.Materials.len()` (signed comparison without a lower-bound check; in the binary a
        negative `ElementIndex` triggers an array bounds assertion rather than falling through). For
        `0 <= ElementIndex < this.Materials.len()`, if `this.Materials[ElementIndex]` is non-null, returns
        `this.Materials[ElementIndex]`.
     2. Otherwise, if `this.Asset` (an `ApexAsset` object reference) is null, returns null.
     3. Otherwise delegates to the native `ApexAsset` material lookup for `ElementIndex`.
   - **Host guidance:** Step 1 (for `0 <= ElementIndex < Materials.len()` with non-null entry) and step 2 (`Asset ==
     None` -> null) resolve directly from reflected properties. A negative `ElementIndex` on `ApexComponentBase`
     (binary assertion) or a fallback into a non-null `ApexAsset` stops with `NotPorted`.

4. **Base `Engine.MeshComponent` (1 class — `Engine.MeshComponent.GetMaterial`):**
   - **Rule:**
     - Checks `ElementIndex < this.Materials.len()` (signed comparison without a lower-bound check; in the binary a
       negative `ElementIndex` triggers an array bounds assertion).
     - For `0 <= ElementIndex < this.Materials.len()`, returns `this.Materials[ElementIndex]` if non-null, else null.
     - For `ElementIndex >= this.Materials.len()`, returns null.
   - **Host guidance:** Resolves directly from reflected `Materials` for all non-negative indices (negative indices
     stop with `NotPorted` as a native bounds-assertion trap, or mirror the binary trap policy).

### 3.3 `MaterialInstance.SetParent(MaterialInterface NewParent)` across all 3 classes (closes M3)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

Across all 9 cooked script packages, `Engine.MaterialInstance` has **exactly 3** classes:

1. **`Engine.MaterialInstance` (base class):**
   - Unconditionally writes `this.Parent = NewParent`. Does not compare against the old value and does not invoke
     `InitResources`.
2. **`Engine.MaterialInstanceConstant`:**
   - Already documented in `NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md` section 4.2: when `this.Parent != NewParent`,
     writes `this.Parent = NewParent` and refreshes render-side resources (no other reflected properties change).
3. **`Engine.MaterialInstanceTimeVarying`:**
   - Performs an internal game-thread / render-resource guard, then when `this.Parent != NewParent`, writes
     `this.Parent = NewParent` and calls `InitResources` (which refreshes render-side parent and parameter-over-time
     resources with no reflected UnrealScript property changes).

**Host guidance:** All three native classes produce the exact same reflected property state (`this.Parent = NewParent`,
no-op when equal on `MaterialInstanceConstant` and `MaterialInstanceTimeVarying`, direct write on base
`MaterialInstance`). Any script subclass of one of these three inherits its nearest native ancestor's behavior.

### 3.4 `MaterialInstance.SetVectorParameterValue(name ParameterName, LinearColor Value)` across all 3 classes (closes M4)

Status: **UNVERIFIED** in the running game (high confidence from binary inspection).

Across all 9 cooked script packages, the 3 `MaterialInstance` classes behave as follows:

1. **`Engine.MaterialInstance` (base class):**
   - **Exact no-op** (empty virtual function; performs zero reads and zero writes).
2. **`Engine.MaterialInstanceConstant`:**
   - Already documented in `NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md` section 4.3: linear scan of `VectorParameterValues`
     (`VectorParameterValue` structs) by exact `ParameterName`, updating `ParameterValue` when any component differs or
     appending a new entry with zero `ExpressionGUID`.
3. **`Engine.MaterialInstanceTimeVarying`:**
   - Performs the internal game-thread guard, then scans `this.VectorParameterValues` (array of
     `VectorParameterValueOverTime` structs, inheriting `ParameterValueOverTime`) linearly from index 0 for the **first**
     entry whose `ParameterName == ParameterName` (exact name comparison).
   - **If no entry matches:** appends a new `VectorParameterValueOverTime` struct initialized to:
     - `ExpressionGUID` = zero GUID (`A = 0, B = 0, C = 0, D = 0`)
     - `StartTime = -1.0`
     - `ParameterName = ParameterName`
     - `bLoop = false`
     - `bAutoActivate = true`
     - `CycleTime = 1.0`
     - `bNormalizeTime = false`
     - `OffsetTime = 0.0`
     - `bOffsetFromEnd = false`
     - `ParameterValue = Value` (the native seeds `B` with `Value.B - 1.0` so the immediately following inequality
       check always triggers, then writes exact `(R, G, B, A)` and refreshes the render-side resource)
     - `ParameterValueCurve` = empty `InterpCurveVector` (`Points` empty, `InterpMethod = 0`)
   - **If an entry matches:** compares all four float components (`R`, `G`, `B`, `A`) of `entry.ParameterValue` against
     `Value` with IEEE float inequality (`!=`). Only when at least one component differs does it write
     `entry.ParameterValue = Value` and queue the render-side vector parameter update (a non-reflected render-thread
     side effect).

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
