## 2026-12-05: Clean-room native analysis closing all 16 NotRead stops in placement and placement_encroachment

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-PLACEMENT-AND-ENCROACHMENT-GAPS`, branch
`docs/native-placement-and-encroachment-gaps`); no runtime code is edited here, and separate clean-room lanes implement
these contracts from
[NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md](../../verification/NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md). Every rule
is **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Record clean-room native rules closing all 16 remaining runtime `NotRead` stops across
`crates/ow-world/src/placement.rs` (10 stops) and `crates/ow-world/src/placement_encroachment.rs` (6 stops):

1. **`GetBoundingCylinder` across the entire `Actor` hierarchy (`placement.rs:343`):**
   - Exhaustive read-only scan of all 322 `Actor`-derived native class tables in `Borderlands2.exe` confirms only 3
     implementations exist: `NavigationPoint` subtree (21 tables), `Pawn` subtree (19 tables), and `Actor` default
     (282 tables). Replace the 6-class allowlist with full class-hierarchy dispatch; stand-in classes outside `Actor`
     reclassify as `NotPorted`.
2. **Sweep-hit comparator in `MultiLineCheck` (`placement.rs:491`):**
   - `MultiLineCheck` sorts `[BSP?, actor hits...]` together via C runtime `qsort` using a two-key comparator:
     ascending `Time`, then `bStartPenetrating` true before false, then `0` (equal). Implement the `(fraction,
     !start_penetrating)` comparator across BSP and actor hits; reclassify any residual distinct-hit tie refusal as
     `NotPorted` (octree traversal order not ported).
3. **`trace_filter` rules feeding `placement.rs:679`:**
   - `ATerrain::ShouldTrace` (`Engine.Terrain` and `Engine.LandscapeProxy`) checks only the terrain trace flag (`8192`).
   - `Volume`, `BlockingVolume`, and `PhysicsVolume` check `bPawnsOnly` by testing whether `SourceActor` is a `Pawn`
     (`Volume` also rejects `Projectile` sources when `bBlockProjectiles` is false).
   - Reclassify unloaded `Owner` chain links, unported specialized `ShouldTrace` overrides, octree admission, and
     primitive line tests as `NotPorted`.
4. **`bNoCollisionFail && bCollideActors` post-`PreBeginPlay` step (`placement.rs:838`):**
   - Not a relocation step: `SpawnActor` calls `AActor::FindTouchingActors()` and then returns `None` if `bDeleteMe`
     is set (unless forced). Implement the no-overlap / empty-`Touching` fast path + `bDeleteMe` check; reclassify
     overlapping non-blocking actors needing primitive overlap + `Touch`/`UnTouch` dispatch as `NotPorted`.
5. **Per-component step before `CheckEncroachment` (`placement_encroachment.rs:99`):**
   - Not a collision-attach step: `SpawnActor` calls `UActorComponent::ConditionalBeginPlay()` (`if bAttached ->
     BeginPlay()`). Across 155 mapped `ActorComponent` classes, 143 (including `PrimitiveComponent`,
     `CylinderComponent`, `StaticMeshComponent`, `BrushComponent`, `TerrainComponent`) inherit an empty no-op; only
     4 override families (`SkeletalMeshComponent` subtree, `DynamicLightEnvironmentComponent` /
     `ParticleLightEnvironmentComponent`, `AudioComponent`, `DecalComponent`) have work and reclassify as `NotPorted`
     when attached.
6. **`MOVE_STEP` gate in `CheckEncroachment` (`placement_encroachment.rs:103`):**
   - Runs only when `IsEncroacher()` is true (`bCollideActors` and (`Physics == PHYS_Interpolating` [7],
     `Physics == PHYS_RigidBody` [10], or `bCollideAsEncroacher`)). Non-encroachers skip the move block
     unconditionally; encroachers with changed `Location`/`Rotation` reclassify as `NotPorted`.
7. **`LEVEL_PART` removed from `CheckEncroachment` (`placement_encroachment.rs:111`):**
   - `CheckEncroachment` never tests level BSP (`UModel`) at all — it queries only the actor collision octree
     (`ActorEncroachmentCheck`), which skips null-owner primitives. Remove the `LEVEL_PART` BSP check from
     `placement_encroachment.rs`.
8. **Per-class encroachment & overlap pipeline (`placement_encroachment.rs:159`) and host boundaries:**
   - Full `ActorEncroachmentCheck`, `IsOverlapping` (2 bodies across all 322 actor classes), `IsBlockedBy` (5 bodies
     across all 322 actor classes), encroacher push, `EncroachingOn`/`RanInto`/`UnTouchActors`/`BeginTouch`/
     `EncroachedBy` pipeline documented. Evaluate pure read pre-filters and default `AActor::IsBlockedBy`; reclassify
     surviving overlaps requiring primitive geometry, script dispatch, encroacher push, or specialized overrides as
     `NotPorted`.
   - Reclassify all remaining host residency, stand-in, and collision-service capability boundaries (`placement.rs` lines
     314, 387, 471, 499, 645, 672; `placement_encroachment.rs` lines 92, 162) from `NotRead` to `NotPorted`.

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python tools/decisions_index.py --check --baseline origin/main --at HEAD`,
  `python -I -S tools/leak_gate.py --range origin/main..HEAD`, and `git diff --check origin/main...HEAD`.
- All native rules remain **UNVERIFIED** until confirmed in the running game via `bl-sdk`.
