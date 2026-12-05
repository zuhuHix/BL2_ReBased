## 2026-12-05: Clean-room native analysis closing the 16 listed NotRead stops in placement and placement_encroachment

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-PLACEMENT-AND-ENCROACHMENT-GAPS`, branch
`docs/native-placement-and-encroachment-gaps`); no runtime code is edited here, and separate clean-room lanes implement
these contracts from
[NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md](../../verification/NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md). Every rule
is **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Record clean-room native rules closing the 16 listed runtime `NotRead` stops across
`crates/ow-world/src/placement.rs` (10 stops) and `crates/ow-world/src/placement_encroachment.rs` (6 stops):

1. **`GetBoundingCylinder` across the entire `Engine.Actor` hierarchy (`placement.rs:343`):**
   - Exhaustive read-only scan of all 322 `Engine.Actor`-derived native class tables in `Borderlands2.exe` confirms
     only 3 implementations exist: `Engine.NavigationPoint` subtree (21 tables), `Engine.Pawn` subtree (19 tables), and
     `Engine.Actor` default (282 tables). Replace the 6-class allowlist with full class-hierarchy dispatch; stand-in
     classes outside `Engine.Actor` reclassify as `NotPorted`.
2. **Sweep-hit comparator in multi-line sweep checks (`placement.rs:491`):**
   - Multi-line sweep checks sort the optional BSP hit and all actor hits together with an unstable sort using a
     two-key comparator: ascending `Time`, then `bStartPenetrating` true before false, then equal (`0`). Implement the
     `(fraction, !start_penetrating)` comparator across BSP and actor hits; reclassify any residual distinct-hit tie
     refusal as `NotPorted` (octree traversal order not ported).
3. **`trace_filter` rules feeding `placement.rs:679`:**
   - `Engine.Terrain` and `Engine.LandscapeProxy` trace filtering checks only the terrain trace flag (`8192`).
   - `Engine.Volume`, `Engine.BlockingVolume`, and `Engine.PhysicsVolume` check `bPawnsOnly` by testing whether
     `SourceActor` is an `Engine.Pawn` (`Engine.Volume` also rejects `Engine.Projectile` sources when
     `bBlockProjectiles` is false).
   - Reclassify unloaded `Owner` chain links, unported specialized `ShouldTrace` overrides, octree admission, and
     primitive line tests as `NotPorted`.
4. **`bNoCollisionFail` and `bCollideActors` post-`PreBeginPlay` step (`placement.rs:838`):**
   - Not a relocation step: actor spawn runs a touch-overlap scan (`FindTouchingActors`) and then returns `None` if
     `bDeleteMe` is set (unless forced). Implement the no-overlap / empty-`Touching` fast path plus `bDeleteMe` check;
     reclassify overlapping non-blocking actors needing primitive overlap and `Touch`/`UnTouch` dispatch as
     `NotPorted`.
5. **Per-component step before encroachment check (`placement_encroachment.rs:99`):**
   - Not a collision-attach step: actor spawn runs component conditional begin-play (skipping detached components,
     calling component begin-play when `bAttached` is true). Across 155 mapped `Engine.ActorComponent` classes, 143
     (including `PrimitiveComponent`, `CylinderComponent`, `StaticMeshComponent`, `BrushComponent`, `TerrainComponent`)
     inherit an empty no-op; only 4 override families (`SkeletalMeshComponent` subtree,
     `DynamicLightEnvironmentComponent` / `ParticleLightEnvironmentComponent`, `AudioComponent`, `DecalComponent`) have
     work and reclassify as `NotPorted` when attached.
6. **`MOVE_STEP` gate in encroachment checking (`placement_encroachment.rs:103`):**
   - Runs only when the actor encroacher predicate holds (`bCollideActors` is true and either `Physics` is
     `PHYS_Interpolating` [7] or `PHYS_RigidBody` [10], or `bCollideAsEncroacher` is true). Non-encroachers skip the
     move block unconditionally; encroachers with changed `Location` or `Rotation` reclassify as `NotPorted`.
7. **`LEVEL_PART` removed from encroachment checking (`placement_encroachment.rs:111`):**
   - Encroachment checking never tests level BSP at all — it queries only the actor collision octree, which skips
     null-owner primitives. Remove the `LEVEL_PART` BSP check from `placement_encroachment.rs`.
8. **Per-class encroachment & overlap pipeline (`placement_encroachment.rs:159`) and host boundaries:**
   - Full actor encroachment query, overlap test (2 bodies across all 322 actor classes), blocking test (5 bodies
     across all 322 actor classes), encroacher push, and `EncroachingOn`/`RanInto`/`UnTouchActors`/`BeginTouch`/
     `EncroachedBy` pipeline documented. Evaluate pure read pre-filters and default `Engine.Actor` blocking rules;
     reclassify surviving overlaps requiring primitive geometry, script dispatch, encroacher push, or specialized
     overrides as `NotPorted`.
   - Reclassify the listed host residency, stand-in, and collision-service capability boundaries (`placement.rs` lines
     314, 387, 471, 499, 645, 672; `placement_encroachment.rs` lines 92, 162) from `NotRead` to `NotPorted`.

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python tools/decisions_index.py --check --baseline origin/main --at HEAD`,
  `python -I -S tools/leak_gate.py --range origin/main..HEAD`, and `git diff --check origin/main...HEAD`.
- All native rules remain **UNVERIFIED** until confirmed in the running game via `bl-sdk`.
