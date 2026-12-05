## 2026-12-05: Native analysis of player_pawn_tail and pawn_data gaps

AI-assisted (Antigravity).

### Context

Two world-layer native modules carried 11 listed runtime `NotRead` sites across
`crates/ow-world/src/world/player_pawn_tail.rs` (14 listed `NotRead`/`not_read` mentions, 5 runtime sites) and
`crates/ow-world/src/world/pawn_data.rs` (11 listed `NotRead`/`not_read` mentions, 6 runtime sites):
`WillowGame.WillowPawn.InitializeRBPhysics` component rigid-body dispatch outside its 11-class allowlist, skeletal
cloth set-up (`CLOTH_BOOL`), unrecorded attachments, `WillowGame.WillowGlobals.GetPlayerPawnDataManager` and its
globals set-up (`NATIVE_PAWN_DATA.md` open questions 1 and 2), and
`WillowGame.WillowPlayerPawnDataManager.FindAlreadyLoadedObject` on empty paths, partial paths without `.` (open
question 3), unloaded installed-package paths (`LoadPlayerPawnData` family), and outerless runtime objects.

### Decision

Record clean-room native behavioural specifications for the listed behavioural `NotRead` gaps in
`docs/verification/NATIVE_PLAYER_PAWN_TAIL_AND_PAWN_DATA_GAPS.md`, leaving only the 2 VM loader/residency guards
(`player_pawn_tail.rs` lines 163 and 199) as `NotRead` and reclassifying port-layer boundaries to `LayerAbsent`:

1. **Complete 160-class `ActorComponent` rigid-body census (`InitializeRBPhysics`):** across all 9 cooked packages, 137
   classes are exact no-ops (all 64 non-primitive `ActorComponent`s, all 4 `ApexComponentBase` subclasses,
   `InstancedStaticMeshComponent`, and all 68 shape-less `PrimitiveComponent` subclasses whose `GetRB_BodySetup` returns
   `None`), 8 `SkeletalMeshComponent` subclasses share one skeletal rule, and 15 primitive classes (`StaticMeshComponent`
   6, `NxForceFieldComponent` 6, `BrushComponent` 1 using `BlockRigidBody` and
   `CachedPhysBrushData.CachedConvexElements` inside `KCachedConvexData_Mirror`, `TerrainComponent` 1,
   `LandscapeHeightfieldCollisionComponent` 1) either return early as no-ops under their read guards (`BlockRigidBody`
   without leading `b` in cooked `Engine.upk`) or create a PhysX rigid body / heightfield / force field (`LayerAbsent`).
2. **Skeletal cloth step (`CLOTH`) and `Attachments` check:** `CLOTH_BOOL` is confirmed to be
   `SkeletalMesh.bClothMetal` (followed by `ClothMetalImpulseThreshold`, `ClothMetalPenetrationDepth`, and
   `ClothMetalMaxDeformationDistance`), and its helper immediately requires `ClothSim` to be non-`None`; because
   component rigid-body initialization calls it only when `ClothSim` is `None` without creating `ClothSim`, the cloth
   step is an exact no-op in `InitializeRBPhysics`. Native `Attachments` recursion checks only that `Component` is
   non-`None` and `Component.bAttached` is true, so an unrecorded back-linked attachment maps to `LayerAbsent`
   (`BOUNDS_LAYER`), not `NotRead`.
3. **`WillowGlobals.GetPlayerPawnDataManager` and `set_up` (open questions 1 and 2):** world initialization constructs
   `WillowGlobals` and immediately invokes its initialization hook before any actor or controller script runs; that
   hook picks the first live non-CDO, non-archetype, non-pending-kill (`RF_PendingKill` clear)
   `WillowPlayerPawnDataManager`, or else constructs an unnamed one in the `Transient` package and adds it to the root
   set (`RF_RootSet`). `GetPlayerPawnDataManager()` itself is a plain field read returning `None` when unset.
4. **`FindAlreadyLoadedObject` and `LoadPlayerPawnData` family (open question 3 + empty/unloaded/outerless paths):**
   `FindAlreadyLoadedObject` runs an in-memory object lookup (`Core.Object`, `InOuter = None`, `ExactClass = false`)
   and never loads (the `LoadPlayerPawnData` / `LoadPlayerPawnDataAsync` / `LoadDataPackage` family handles on-demand
   `_SF` package loading). Empty `""` returns `None`; single-segment paths without `.` (after optional `Class'...'`
   unquoting and `:`-to-`.` normalization) match only top-level objects with `Outer == None` (never sub-objects inside
   packages); non-`Transient` dotted paths can never match outerless/transient runtime objects; unloaded
   installed-package hits map to `LayerAbsent("on-demand package loading")` (or `None` under pure in-memory lookup
   semantics), not `NotRead`.

### Verification

- Documentation-only analysis lane: no production code was modified, so no test or gate counts moved.
- Every rule recorded in `docs/verification/NATIVE_PLAYER_PAWN_TAIL_AND_PAWN_DATA_GAPS.md` is **`UNVERIFIED` in game**
  until checked against the running game via `bl-sdk` (section 6 of that note).
- Verified clean-room compliance with `python -I -S tools/leak_gate.py --range origin/main..HEAD` and
  `git diff --check origin/main..HEAD`.
