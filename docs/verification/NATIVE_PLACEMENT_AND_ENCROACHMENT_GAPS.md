# Spawn placement and encroachment check: closing the remaining unread stops (2026-12-05)

AI-assisted (Antigravity). Analyst-only lane (`ANALYST-PLACEMENT-AND-ENCROACHMENT-GAPS`, clean room,
`docs/LANE_BRIEF.md`; decision `2026-12-05-73`). This lane edits no runtime code; fresh implementer lanes code the
`ParityMode::Off` updates from this note alone.

**Sources:**
- the installed game executable (`Borderlands2.exe`), read locally with the project's Ghidra tooling (`tools/ghidra/run.ps1`,
  read-only queries under the machine lock) and a local read-only class-table scan;
- the installed cooked packages (`Engine.upk` and the other eight code packages) through `tools/ghidra/class_layout.py`
  and `research/native_count.py`, for script property names, `Actor.EPhysics` enum values, script event declarations,
  and the class inheritance graph;
- the earlier clean-room notes [NATIVE_SPAWN_PLACEMENT.md](NATIVE_SPAWN_PLACEMENT.md),
  [NATIVE_SPAWN_EXTENT.md](NATIVE_SPAWN_EXTENT.md), [NATIVE_GET_BOUNDING_CYLINDER.md](NATIVE_GET_BOUNDING_CYLINDER.md),
  and [NATIVE_ENCROACHMENT_CHECK.md](NATIVE_ENCROACHMENT_CHECK.md).

Raw output stays under ignored `local/analysis/placement_gaps/`. This note is written in our own words: no decompiler
output, pseudo-code, addresses, offsets, bit numbers, vtable indices, or listing structure. No `bl-sdk` live session
was run. **Every rule below is UNVERIFIED in the running game** until confirmed live via `bl-sdk`.

**Why it matters.** On `origin/main`, `crates/ow-world/src/placement.rs` carries 10 runtime `NotRead` stops and
`crates/ow-world/src/placement_encroachment.rs` carries 6 runtime `NotRead` stops (16 total across both files). This
note settles every underlying engine rule so that **all 16 runtime `NotRead` stops** are closed: each either becomes
an implemented behavior or is reclassified to a host boundary (`NotPorted` — unported collision octree, primitive
geometry test, specialized subclass override, residency/stand-in boundary, or unported component/encroacher/touch
side effect).

## Summary of all 16 closed `NotRead` stops

### A. `crates/ow-world/src/placement.rs` (10 of 10 closed)

| # | Site on `origin/main` | Previous stop | Engine finding (UNVERIFIED in game) | Clean-room Off contract |
|---|---|---|---|---|
| 1 | `cylinder_extent` (line 314) | Unloaded `CollisionComponent` | Engine reads resident pointer directly; never lazy-loads | Reclassify as `NotPorted` (host residency boundary) |
| 2 | `extent` (line 343) | `BOUNDING_CYLINDER_OF` outside 6 allowlisted classes | Only 3 `GetBoundingCylinder` bodies exist across all 322 actor class tables: `NavigationPoint` subtree (21), `Pawn` subtree (19), and `Actor` default (282) | **Implement** full `Actor` class-hierarchy dispatch (section 1); stand-in classes outside `Actor` -> `NotPorted` |
| 3 | `actor_rule` (line 387) | Slotless stand-in entry in `Components` | Every real component object has all fields resident | Reclassify as `NotPorted` (host stand-in boundary) |
| 4 | `unsupported` (line 471) | `SpawnCollision` service returning unsupported | Game tests loaded level BSP and octree primitives | Reclassify as `NotPorted` (host collision-service capability boundary) |
| 5 | `refusal` (line 491) | `choose_sweep_hit`: `BSP_ACTOR_COMPARATOR` and `TIE_ORDER` | `MultiLineCheck` sorts `[BSP?, actor hits...]` with C runtime `qsort` by ascending `Time`, then `bStartPenetrating` true before false, then equal (`0`) | **Implement** two-key `(fraction, !start_penetrating)` comparator across BSP and actor hits (section 2); any residual equal-key distinct-hit tie -> `NotPorted` (octree traversal order not ported) |
| 6 | `missing_data` (line 499) | Missing slot on live actor or primitive | Real C++ actors and components always have their fields | Reclassify as `NotPorted` (host stand-in boundary) |
| 7 | `actor_walk` (line 645) | Uncertain class chain (engine-native stand-in) | Real classes always have complete super chains | Reclassify as `NotPorted` (host stand-in boundary) |
| 8 | `actor_walk` (line 672) | `INVALID_BOUNDS` (NaN or inverted service bounds) | Engine computes valid `BoxSphereBounds`; octree runs plain float comparisons without a separate error | Reclassify as `NotPorted` (host collision-service boundary) |
| 9 | `actor_walk` (line 679) | `Candidate::Unsupported` from `trace_filter` | `Terrain`/`LandscapeProxy` tests only the terrain trace bit (`8192`); `Volume`/`BlockingVolume`/`PhysicsVolume` `bPawnsOnly` tests whether source is a `Pawn` (`Volume` also skips `Projectile` when `bBlockProjectiles` is false); octree admission and primitive line tests are unported host layers | **Implement** `Terrain` trace-bit rule and `bPawnsOnly` source-is-`Pawn` rule (section 3); reclassify octree admission, primitive line test, unloaded `Owner` chain link, and unported specialized `ShouldTrace` subclasses as `NotPorted` |
| 10 | `after_pre_begin_play` (line 838) | `RELOCATION` (`bNoCollisionFail` true and `bCollideActors` true) | **Not relocation:** `SpawnActor` calls `AActor::FindTouchingActors()`, then checks `bDeleteMe` (returning `None` unless forced) | **Implement** empty/non-overlapping fast path (no-op + `bDeleteMe` check, section 4); overlapping non-blocking actors needing primitive overlap + `Touch`/`UnTouch` dispatch -> `NotPorted` |

### B. `crates/ow-world/src/placement_encroachment.rs` (6 of 6 closed)

| # | Site on `origin/main` | Previous stop | Engine finding (UNVERIFIED in game) | Clean-room Off contract |
|---|---|---|---|---|
| 11 | `check` step 3.2 (line 92) | Unloaded component in `Components` | `SpawnActor` reads resident components; never lazy-loads | Reclassify as `NotPorted` (host residency boundary) |
| 12 | `check` step 3.2 (line 99) | `ATTACH_STEP` colliding component before encroachment check | **Not a collision attach step:** `SpawnActor` runs `UActorComponent::ConditionalBeginPlay()` (`if bAttached -> BeginPlay()`); 143 of 155 component classes (including `PrimitiveComponent`, `CylinderComponent`, `StaticMeshComponent`, `BrushComponent`, `TerrainComponent`) inherit an empty no-op | **Implement** no-op for detached components and all non-overriding component classes (section 5); attached components in the 4 override families (`SkeletalMeshComponent`, `DynamicLightEnvironmentComponent` / `ParticleLightEnvironmentComponent`, `AudioComponent`, `DecalComponent`) -> `NotPorted` |
| 13 | `check` step 3.3 (line 103) | `MOVE_STEP` (`Location` or `Rotation` changed) | `CheckEncroachment` runs the temporary move + `ForceUpdateComponents` block **only when `IsEncroacher()` is true** (`bCollideActors` and (`Physics` is `PHYS_Interpolating` or `PHYS_RigidBody`, or `bCollideAsEncroacher`)) | **Implement** encroacher gate: non-encroachers skip the move block unconditionally (section 6); encroachers with changed `Location`/`Rotation` -> `NotPorted` |
| 14 | `check` step 3.5 (line 111) | `LEVEL_PART` (`model.box_test` non-clear) | **`CheckEncroachment` never tests level BSP at all** — it queries only the actor collision octree (`ActorEncroachmentCheck`), skipping null-owner primitives (so level `ModelComponent`s are excluded) | **Remove** the `LEVEL_PART` BSP check completely from `placement_encroachment.rs` (section 7) |
| 15 | `walk` (line 159) | `PER_CLASS_TEST` when candidate bounds meet region | Full `ActorEncroachmentCheck` + `IsOverlapping` (2 bodies across all 322 actor classes) + `IsBlockedBy` (5 bodies across all 322 actor classes) + encroacher push + `EncroachingOn`/`RanInto`/`UnTouchActors`/`BeginTouch`/`EncroachedBy` pipeline read | **Implement** per-actor/component pre-filters and default `AActor::IsBlockedBy` rules (section 8); candidates that survive bounds + pre-filters and require primitive `IsOverlapping` geometry, script event dispatch (`EncroachingOn`/`RanInto`/`EncroachedBy`/`Touch`), encroacher push, or specialized overrides -> `NotPorted` |
| 16 | `walk` (line 162) | `OVERLAP_QUERY` (`actor_bounds` returns none) | Every attached primitive in the octree has engine-computed `Bounds` | Reclassify as `NotPorted` (host collision-service capability boundary) |

---

## 1. `GetBoundingCylinder` across the entire `Actor` hierarchy (`placement.rs:343`)

An exhaustive read-only scan of all 322 `Actor`-derived native class tables in `Borderlands2.exe` confirms the counts
reported in [NATIVE_GET_BOUNDING_CYLINDER.md](NATIVE_GET_BOUNDING_CYLINDER.md) section 2 and maps every non-default
table to its script inheritance subtree:

1. **`Engine.NavigationPoint` and every subclass (21 native class tables):**
   - If `CylinderComponent` is non-null, returns `CylinderComponent.CollisionRadius` and
     `CylinderComponent.CollisionHeight` (for both templates and live instances; no class check on the component).
   - Otherwise delegates to the `Actor` default below.
2. **`Engine.Pawn` and every subclass (19 native class tables):**
   - If all three hold: (a) `CylinderComponent` is non-null, (b) `CylinderComponent` differs from `CollisionComponent`,
     and (c) the actor is a template (the actor itself or an object on its outer chain carries the class-default or
     archetype flag), returns `CylinderComponent.CollisionRadius` and `CylinderComponent.CollisionHeight`.
   - Otherwise delegates to the `Actor` default below (which therefore applies to every live pawn, and to any template
     pawn whose `CylinderComponent` equals `CollisionComponent` or is null).
3. **Every other `Engine.Actor` subclass (282 native class tables):**
   - Calls `GetComponentsBoundingBox(colliding_only = true)` over `Components` in order, collecting the `Bounds` box
     (`Origin ± BoxExtent`) of every non-null, attached `PrimitiveComponent` with `CollideActors` set and the skip flag
     (`BulletListener`) clear.
   - Returns horizontal half-diagonal `sqrt(half_x^2 + half_y^2)` as radius and `half_z` as half height, or `(0, 0)`
     when the collected box is empty.

No fourth implementation exists anywhere in `Borderlands2.exe`.

**Off contract for `placement.rs:343`:**
- Replace the 6-class exact allowlist (`PAWN_RULE_CLASSES` and `ACTOR_RULE_CLASSES`) with full class-hierarchy
  dispatch:
  - child of `Engine.NavigationPoint` -> `NavigationPoint` rule;
  - child of `Engine.Pawn` -> `Pawn` rule (remembering the template check from `NATIVE_GET_BOUNDING_CYLINDER.md`
    section 2a when called on live actors vs templates);
  - any other child of `Engine.Actor` -> `Actor` default rule.
- An engine-native stand-in class whose super chain does not reach `Engine.Actor` is a host stand-in boundary and
  refuses with `NotPorted`, not `NotRead`.
- Note for the implementer lane: existing unit tests in `crates/ow-world/src/placement_extent_tests.rs` and
  `crates/ow-world/src/placement_pickup_tests.rs` that assert `NotRead` for other `Actor` subclasses or for the
  reclassified host boundaries will need to be updated to match the new contract.

---

## 2. Sweep-hit comparator and tie order in `MultiLineCheck` (`placement.rs:491`)

`UWorld::SingleLineCheck` delegates directly to `UWorld::MultiLineCheck` with the single-result trace bit set, and
returns the first hit of the sorted list (or clear with `Time = 1.0` and `Actor = None` when empty).

Inside `UWorld::MultiLineCheck(Start, End, Extent, TraceFlags, SourceActor)`:
1. **Level BSP pass (when the world trace bit is set):** tests each loaded level's `UModel` via `UModel::LineCheck`,
   keeping the earliest hit (`Time < best.Time`). If a BSP hit is found at `t_bsp` and world point `HitLocation`:
   - Records it as slot 0 of a local 64-entry hit array, with `Actor = WorldInfo`.
   - Computes `dist = |HitLocation - Start|` and `scale = min(1.0, ((dist + 5.0) * t_bsp) / (dist + 0.0001))`.
   - Shortens the actor-trace endpoint to `Start + (End - Start) * scale`.
2. **Actor octree pass (when `scale > 1e-8`, the stop-at-any-hit bit did not short-circuit on a BSP hit, actor trace
   bits are set, and the collision octree is present):**
   - Runs `FCollisionOctree::ActorLineCheck` over the shortened segment.
   - Multiplies each returned actor hit's `Time` by `scale` and appends it to the local hit array, stopping once 64
     total hits are collected.
3. **Sorting (`CompareHits` via C runtime `qsort`):**
   - Sorts all collected hits (both the optional BSP hit and every actor hit together) with a two-key comparator:
     1. **Primary key:** `Time` strictly ascending (`a.Time < b.Time` returns `-1`; `a.Time > b.Time` returns `+1`).
     2. **Secondary key (when `a.Time == b.Time`):** `bStartPenetrating` true sorts strictly **before**
        `bStartPenetrating` false (`a.bStartPenetrating && !b.bStartPenetrating` returns `-1`;
        `!a.bStartPenetrating && b.bStartPenetrating` returns `+1`).
     3. **Tie:** when both `Time` and `bStartPenetrating` are equal, the comparator returns `0`.
   - For reference, `bStartPenetrating` is initialized to false on every `FCheckResult` and set to true when a convex
     sweep begins already penetrating a hull (`Time = 0.0`, `bStartPenetrating = true`). Level BSP sweeps and cylinder
     line checks leave `bStartPenetrating` false.
   - Because `MultiLineCheck` uses the C runtime's `qsort` (not a guaranteed-stable sort across arbitrary counts), exact
     ties on `(Time, bStartPenetrating)` with distinct locations or normals depend on octree traversal order and `qsort`
     partitioning (for two hits `[bsp, actor]`, MSVC `qsort` runs insertion sort and keeps BSP first).

**Off contract for `placement.rs:491` and `trace_filter::choose_sweep_hit`:**
- Remove the `NotRead` refusal on `BSP_ACTOR_COMPARATOR`: combine the optional BSP hit (with `start_penetrating = false`)
  and every actor hit within the shortened reach (`t_bsp + 5.0 / length`, capped at `1.0`), and select by ascending
  `(fraction, !start_penetrating)`. Whenever one hit has a strictly smaller `fraction`, or equal `fraction` with
  `start_penetrating = true` vs `false`, it wins deterministically (BSP and actor hits compare identically).
- When two or more hits tie on both `fraction` and `start_penetrating` with different `(location, normal)`: this is no
  longer an unread binary rule; the binary genuinely returns `0` from its comparator and falls back to octree traversal
  order + `qsort`. Reclassify any refusal on a distinct-hit tie as `NotPorted` (octree insertion/traversal order is not
  ported), never `NotRead`.

---

## 3. Remaining `trace_filter` rules feeding `placement.rs:679`

Two previously unread trace-filter rules were read directly from `Borderlands2.exe`:

1. **`Terrain` and `LandscapeProxy` (`ATerrain::ShouldTrace`):**
   - Both `Engine.Terrain` and `Engine.LandscapeProxy` share a single one-line `ShouldTrace` body: it returns true if
     and only if the terrain trace flag (bit 13, value `8192`) is set in `TraceFlags`.
   - It does not read `bWorldGeometry`, `bBlockActors`, `bProjTarget`, or `SourceActor`.
   - Before calling `ShouldTrace`, the octree walkers still apply the component-level gates (`CollideActors`,
     `Owner.bCollideActors`, `BlockZeroExtent` / `BlockNonZeroExtent`, and `!BulletListener` unless the skip-ignored
     bit is set).
   - Because `FindSpot`'s point and sweep queries set the terrain trace bit (`8192`), a colliding `Terrain` component
     passes `ShouldTrace` and advances to the octree/heightfield geometry test (which is unported in the host ->
     `NotPorted`). A query whose `TraceFlags` do not set `8192` rejects `Terrain` cleanly as not tested.

2. **`bPawnsOnly` volumes with a source actor (`AVolume::ShouldTrace`, `ABlockingVolume::ShouldTrace`,
   `APhysicsVolume::ShouldTrace`):**
   - All three volume `ShouldTrace` bodies check `bPawnsOnly` identically: when `bPawnsOnly` is true, the volume is
     rejected unless `SourceActor` is non-null **and** `SourceActor` is a `Pawn` (`GetAPawn()` non-null).
   - `AVolume::ShouldTrace` (exact `Volume` class, distinct from `BlockingVolume` and `PhysicsVolume`) additionally
     checks `bBlockProjectiles` after the world-geometry shortcut: when `bBlockProjectiles` is false and `SourceActor`
     is a `Projectile`, the volume is rejected.
   - `APhysicsVolume::ShouldTrace` accepts the volume immediately (after the `bPawnsOnly` check) whenever the
     physics-volumes trace flag (`32768`) is set, otherwise delegates to `ABlockingVolume::ShouldTrace`.

3. **Classification of all remaining `trace_filter` stops at `placement.rs:679`:**
   - `OwnerChainLink` (an unloaded actor along the `Owner` walk): host residency boundary -> **`NotPorted`** (the
     engine never lazy-loads an owner link during a trace).
   - `OwnerClass` (the remaining specialized C++ `ShouldTrace` overrides outside `Actor` / `Volume` / `BlockingVolume`
     / `PhysicsVolume` / `Mover` / `Pawn` / `Terrain`, such as `WillowPawn`, `WillowInteractiveObject`, `WillowProjectile`,
     etc.): unported specialized subclass filter -> **`NotPorted`**.
   - `HashAdmission` (whether the component was registered in the spatial octree) and `PrimitiveLineTest` (per-primitive
     line/box geometry intersection): unported spatial collision layer -> **`NotPorted`**.

---

## 4. `SpawnActor` when `bNoCollisionFail` is true and `bCollideActors` is set (`placement.rs:838`)

Earlier notes (`NATIVE_SPAWN_PLACEMENT.md` section 5 and `NATIVE_ENCROACHMENT_CHECK.md` section 1) called this branch
"a separate relocation step". Reading `UWorld::SpawnActor` and its callee shows that it is **not relocation**: it is
**`AActor::FindTouchingActors()`**, followed immediately by a `bDeleteMe` check:

1. **Gate in `SpawnActor`:** when `bNoCollisionFail` is true and the spawned actor's `bCollideActors` is true (after
   `PreBeginPlay` and the per-component `ConditionalBeginPlay` loop), `SpawnActor` calls `AActor::FindTouchingActors()`
   instead of `UWorld::CheckEncroachment()`.
2. **What `FindTouchingActors()` does:**
   - Calls `GetBoundingCylinder` on the actor and sets `bZeroExtent = (radius == 0.0 && height == 0.0)`.
   - If the world's collision octree exists, calls `FCollisionOctree::ActorEncroachmentCheck` at the actor's current
     `Location` and `Rotation` with trace flags combining pawns, movers, world, volumes, others, world-geometry, and
     terrain (no `BLOCKING_ONLY` or `PROJ_TARGETS` bit).
   - Loops through every overlapping hit:
     - skips self (`other == actor`);
     - skips any `other` whose `Base` chain reaches `actor`;
     - skips `WorldInfo`;
     - skips any `other` for which `actor.IsBlockedBy(other, hitComp)` returns true (blocking pairs do not touch here);
     - if `hitComp` is non-null, skips unless `hitComp.BlockZeroExtent` (when `bZeroExtent`) or
       `hitComp.BlockNonZeroExtent` (when non-zero extent) is set;
     - computes `HitLocation` (the hit's location if non-zero, else `actor.Location`) and normalized `HitNormal` (the
       hit's normal if non-zero, else `actor.Location - HitLocation`, falling back to `(0, 0, 1)` when zero);
     - records `other` in a local `NewTouching` set and calls `actor.BeginTouch(other, hitComp, HitLocation, HitNormal)`
       (appending to `actor.Touching`, notifying Kismet `GeneratedEvents`, and dispatching script `event Touch`; if
       `other` remains in `actor.Touching`, calls `other.BeginTouch(actor, sourceComp_or_CollisionComponent, HitLocation,
       HitNormal)` symmetrically).
   - After the overlap loop, walks `actor.Touching` and calls `actor.EndTouch(old, false)` for every non-null entry not
     present in `NewTouching` (dispatching `UnTouch` and removing from both `Touching` arrays).
3. **Post-call destruction check in `SpawnActor`:** if `actor.bDeleteMe` is set (for instance, because a `Touch`
   script handler destroyed the actor) and the spawn is not forced, `SpawnActor` returns `None`.

**Off contract for `placement.rs:838`:**
- When no other colliding actor in the world overlaps the spawned actor's bounds (including an empty world or a world
  with no other `bCollideActors` actors) and `actor.Touching` is empty, `FindTouchingActors()` performs zero writes and
  returns cleanly, then checks `actor.bDeleteMe` (returning `None` if set).
- When `actor.Touching` is non-empty or a resident candidate overlaps the actor's bounds and requires exact primitive
  overlap testing and `BeginTouch` / `EndTouch` script dispatch, refuse with **`NotPorted`** (unported touch-overlap
  dispatch), never `NotRead`.

---

## 5. Per-component step between `PreBeginPlay` and `CheckEncroachment` (`placement_encroachment.rs:99`)

Reading `UWorld::SpawnActor` between `PreBeginPlay` and `CheckEncroachment` shows that the per-component loop over
`actor.Components` is **not** a collision-attach step (the actor's scene/bounds attachment runs earlier, before
`PreBeginPlay`). Instead, for each non-null entry in `actor.Components`, `SpawnActor` calls
`UActorComponent::ConditionalBeginPlay()`:
- If `comp.bAttached` is false: returns immediately (no-op).
- If `comp.bAttached` is true: dispatches the virtual `UActorComponent::BeginPlay()`.

An exhaustive read-only scan of all 155 mapped `ActorComponent` native class tables in `Borderlands2.exe` shows:
- **143 classes** — including `ActorComponent`, `PrimitiveComponent`, `CylinderComponent`, `StaticMeshComponent`,
  `BrushComponent`, `BlockingMeshComponent`, `TerrainComponent`, `ParticleSystemComponent`, `ArrowComponent`,
  `SpriteComponent`, and nearly all other components — inherit an **empty no-op** `BeginPlay()`.
- **Only 4 override families (12 classes total)** do non-empty work in `BeginPlay()`:
  1. `SkeletalMeshComponent` and its 7 subclasses (`CustomSkeletalMeshComponent`, `GearLikenessMeshComponent`,
     `GearboxSkeletalMeshComponent`, `PerchPreviewComponent`, `PhysicsJumpPreviewComponent`,
     `WillowPopulationPointPreviewComponent`, `WillowPreviewComponent`): initializes `AnimTree` / updates bones when
     the template is set without an active tree, then recursively calls `ConditionalBeginPlay()` on every non-null
     component in `Attachments`.
  2. `DynamicLightEnvironmentComponent` and `ParticleLightEnvironmentComponent`: marks the light environment dirty for
     update if its auto-update flag is set.
  3. `AudioComponent`: checks/updates audio base attachment.
  4. `DecalComponent`: attaches the decal to world receivers if enabled and within detail mode.

**Off contract for `placement_encroachment.rs:92, 99`:**
- Unloaded component in `Components` (line 92): host residency boundary -> **`NotPorted`**.
- Detached component (`bAttached == false`) or any component outside the 4 override families above (line 99): **true
  no-op (implement directly, no refusal)**!
- Attached component (`bAttached == true`) belonging to one of the 4 override families above (`SkeletalMeshComponent`
  subtree, `DynamicLightEnvironmentComponent` / `ParticleLightEnvironmentComponent`, `AudioComponent`,
  `DecalComponent`): refuse with **`NotPorted`** (component `BeginPlay` side effects not yet ported), never `NotRead`.

---

## 6. The `MOVE_STEP` gate in `CheckEncroachment` (`placement_encroachment.rs:103`)

This settles Open Question 3 of [NATIVE_ENCROACHMENT_CHECK.md](NATIVE_ENCROACHMENT_CHECK.md).

`AActor::IsEncroacher()` is a small pure predicate shared by `CheckEncroachment`, `IsBlockedBy`, `IsOverlapping`, and
`FarMoveActor`:
- Returns true if and only if **`bCollideActors` is true** AND at least one of the following holds:
  - `Physics == PHYS_Interpolating` (enum value `7` in `Engine.Actor.EPhysics`);
  - `Physics == PHYS_RigidBody` (enum value `10` in `Engine.Actor.EPhysics`);
  - `bCollideAsEncroacher` is true.

Inside `UWorld::CheckEncroachment(Actor, TestLocation, TestRotation, bTouch)`:
1. If `!Actor.bCollideActors`, returns `false` immediately.
2. Saves `OldLocation = Actor.Location` and `OldRotation = Actor.Rotation`.
3. **Move block (`MOVE_STEP`):** runs **only when `Actor.IsEncroacher()` is true**:
   - Captures the actor's pre-move local-to-world transform.
   - If `Actor.Location != TestLocation || Actor.Rotation != TestRotation`, writes `TestLocation` and `TestRotation` to
     `Actor` and calls `Actor.ForceUpdateComponents(..., true)`.
   - Captures the actor's post-move world-to-local transform (used to compute rotational push deltas for pushed actors).
4. **For every non-encroacher actor** (`Physics` not `PHYS_Interpolating`/`PHYS_RigidBody` and
   `bCollideAsEncroacher == false`, which covers `PHYS_None`, `PHYS_Walking`, `PHYS_Falling`, `PHYS_Flying`,
   `PHYS_Projectile`, etc.): **the move block is skipped completely**, even when `TestLocation != Actor.Location` or
   `TestRotation != Actor.Rotation`. (Inside `ActorEncroachmentCheck`, the octree query still shifts the actor's
   component bounding box by `TestLocation - Actor.Location`, temporarily writes `(TestLocation, TestRotation)` for
   the query, and unconditionally restores the original `(Location, Rotation)` before returning.)

**Off contract for `placement_encroachment.rs:103`:**
- Evaluate `IsEncroacher()` from `bCollideActors`, `Physics` (`PHYS_Interpolating` = 7, `PHYS_RigidBody` = 10), and
  `bCollideAsEncroacher`.
- When `IsEncroacher()` is false: **skip the move step cleanly (no refusal)** even if `PreBeginPlay` changed `Location`
  or `Rotation` (and use the proposed `(location, rotation)` for the overlap region).
- When `IsEncroacher()` is true and `Location != location || Rotation != rotation`: refuse with **`NotPorted`**
  (encroacher `ForceUpdateComponents` + transform-matrix push delta not yet ported), never `NotRead`.

---

## 7. `CheckEncroachment` does NOT test level BSP (`placement_encroachment.rs:111`)

This settles Open Question 5 of [NATIVE_ENCROACHMENT_CHECK.md](NATIVE_ENCROACHMENT_CHECK.md).

`UWorld::CheckEncroachment` never calls `UWorld::BSPPointCheck`, `UWorld::MultiPointCheck`, or any `UModel` routine.
Its sole spatial query is `FCollisionOctree::ActorEncroachmentCheck` (with trace flags combining pawns, movers, world,
volumes, others, and terrain — no world-geometry flag), which walks only the actor collision octree:
- For every primitive in the octree, `ActorEncroachmentCheck` reads `comp.Owner` and skips any primitive with a null
  `Owner`. Level BSP `ModelComponent`s have no actor `Owner` and do not reside in the actor octree.
- Level BSP overlap is checked separately during the pre-spawn `FindSpot` -> `EncroachingWorldGeometry` ->
  `MultiPointCheck` -> `BSPPointCheck` pass, **not** in `CheckEncroachment`.

**Off contract for `placement_encroachment.rs:111`:**
- **Remove the `LEVEL_PART` (`model.box_test(...)`) check completely from `placement_encroachment.rs`.** A level BSP
  solid never triggers encroachment in `CheckEncroachment`.

---

## 8. `ActorEncroachmentCheck`, `IsOverlapping`, `IsBlockedBy`, and the two-pass encroachment walk (`placement_encroachment.rs:159`)

This settles Open Questions 1 and 2 of [NATIVE_ENCROACHMENT_CHECK.md](NATIVE_ENCROACHMENT_CHECK.md).

### 8.1 Octree overlap query (`FCollisionOctree::ActorEncroachmentCheck`)

For each non-null component `myComp` in `actor.Components`:
- Must pass `myComp.IsPrimitiveComponent`, `myComp.bAttached`, (`myComp == actor.CollisionComponent ||
  myComp.AlwaysCheckCollision`), `myComp.CollideActors`, and `myComp.ShouldCollide()`.
- Builds the axis-aligned query box from `myComp.Bounds` (`Origin ± BoxExtent`) shifted by
  `TestLocation - OldLocation`, and walks the actor collision octree for overlapping primitives `otherComp`:
  - Skips if `otherComp.Owner` is null (`other`), or if `other` was already hit in this query, or if `otherComp` fails
    `CollideActors` / `other.bCollideActors`, or if `otherComp.BulletListener` is set, or if `other` is based on `actor`
    (`other`'s `Base` chain reaches `actor`), or if `!other.ShouldTrace(otherComp, actor, traceFlags)`, or if
    `actor.Physics == PHYS_Interpolating && other.bWorldGeometry`.
  - Calls virtual **`actor.IsOverlapping(other, &hit, otherComp, myComp, 0)`**:
    - Exhaustive scan of all 322 `Actor` native class tables shows **only 2 implementations** in `Borderlands2.exe`:
      1. **Default `AActor::IsOverlapping` (318 class tables):** rejects self, `WorldInfo`, two static brushes, two
         encroachers, either actor based on the other, or either lacking `bCollideActors`; tests cylinder-cylinder
         overlap when both primitives are `CylinderComponent`s (strict squared Z-distance < `(h1 + h2)^2` and strict
         squared XY-distance < `(r1 + r2)^2`), or otherwise runs `PointCheck` of the smaller component's bounding box
         against the larger component.
      2. **Travel-station override (4 class tables: `TravelStation` base, `FastTravelStation`, `LevelTravelStation`,
         `ResurrectTravelStation`):** checks an auxiliary trigger-actor array on the station before falling back to
         default `AActor::IsOverlapping`.

### 8.2 `AActor::IsBlockedBy` (all 5 implementations across all 322 actor class tables)

An exhaustive scan of all 322 `Actor` native class tables confirms **only 5 implementations** of `IsBlockedBy(Other,
HitComp)` exist in `Borderlands2.exe`:

1. **Default `AActor::IsBlockedBy` (315 of 322 class tables):**
   - Returns `false` if `HitComp != None && !HitComp.BlockActors`.
   - Returns `false` if `Other == None` or `Other.bIsBlockingMesh` is true.
   - If `!Other.bWorldGeometry`:
     - Returns `false` if `Other.IgnoreBlockingBy(this)` or `this.IgnoreBlockingBy(Other)` returns true (default
       `AActor::IgnoreBlockingBy(Target)` returns `this.bIgnoreEncroachers && Target.IsEncroacher()`).
     - If `!Other.IsStaticBrush() && !Other.IsEncroacher()`:
       - If `!this.IsStaticBrush() && !this.IsEncroacher()`: returns **`Other.bBlockActors && this.bBlockActors`**.
       - Else (`this` is static brush or encroacher): returns **`Other.bCollideWorld && this.bBlockActors`**.
   - Else (`Other` is `bWorldGeometry`, static brush, or encroacher):
     - Returns **`this.bCollideWorld && Other.bBlockActors`**.
2. **`WillowPawn` (1 class table):** checks whether `Other` is a `WillowInteractiveObject` with an active collision
   filter against the pawn's allegiance/faction before delegating to default `AActor::IsBlockedBy`.
3. **`WillowAIPawn` and 2 subclasses (3 class tables):** checks blocking-mesh team flags against the pawn's AI
   allegiance before delegating to `WillowPawn::IsBlockedBy`.
4. **`WillowPlayerPawn` (1 class table):** checks blocking-mesh player-blocking flag and an ignored-actor pointer before
   delegating to `WillowPawn::IsBlockedBy`.
5. **`WillowProjectile` and `WillowServerSideProjectile` (2 class tables):** checks projectile blocking-mesh flags,
   interactive-object allegiance, projectile-specific mesh/blocking flags, and post-spawn self-ignore window before
   delegating to default `AActor::IsBlockedBy`.

### 8.3 Two-pass walk inside `UWorld::CheckEncroachment`

After `ActorEncroachmentCheck` returns the list of overlapping hits (and `bZeroExtent = (radius == 0.0 && height ==
0.0)` from `GetBoundingCylinder`):

1. **Pass 1 (blocking, encroacher push, `EncroachingOn`, `RanInto`):**
   - For each hit `(other, hitComp)`:
     - Skips if `other == actor`, or `other.bWorldGeometry` is true, or `actor` is in `other`'s `Base` chain.
     - If `hitComp != None`, skips unless `hitComp.BlockZeroExtent` (when `bZeroExtent`) or
       `hitComp.BlockNonZeroExtent` (when non-zero extent) is set.
     - Calls `actor.IsBlockedBy(other, hitComp)`. If false, continues to next hit.
     - If blocked:
       - If `actor.IsEncroacher() && !other.IsEncroacher() && other.bPushedByEncroachers`: attempts to push `other`
         out of the way (with translation + rotational sweep delta, temporary `bBlockActors` clear, pawn step-up retry
         if still overlapping, move-back if cleared); if still overlapping, proceeds to `EncroachingOn`.
       - Calls script event **`actor.EncroachingOn(other)`**: if it returns `true`, restores `OldLocation` and
         `OldRotation`, calls `ForceUpdateComponents`, and returns **`true` (encroached -> `SpawnActor` destroys
         `actor` and returns `None`)**.
       - If `EncroachingOn` returns `false`, dispatches script event `actor.RanInto(other)`.
2. **Middle step (when `bTouch` is true):**
   - Calls `UnTouchActors`: walks `actor.Touching` and calls `actor.EndTouch(t, false)` for every entry no longer
     overlapping `actor`. (No-op when `actor.Touching` is empty.)
3. **Pass 2 (`BeginTouch` and `EncroachedBy`):**
   - For each hit `(other, hitComp)` (same filters as Pass 1, plus skips `other == WorldInfo`):
     - If `!actor.IsBlockedBy(other, hitComp)`: when `bTouch` is true, computes `HitLocation` and normalized
       `HitNormal` and calls **`BeginTouch`** symmetrically on `actor` and `other`.
     - If `actor.IsBlockedBy(other, hitComp)`: dispatches script event **`other.EncroachedBy(actor)`** (unless `other`
       is ineligible).
4. Returns **`false`** (not encroached).

**Off contract for `placement_encroachment.rs:159, 162`:**
- When `actor_bounds` returns none (line 162): host collision-service capability boundary -> **`NotPorted`**.
- When a candidate's bounds meet `region` (line 159):
  - Evaluate the pure read pre-filters first: skip if `other == actor`, `other.bWorldGeometry` (when checking Pass 1/2),
    `other` is based on `actor` (walking resident `Base` chain; unloaded link -> `NotPorted`), `!other.bCollideActors`,
    or all candidate primitives fail `CollideActors` / `!BulletListener` / (`BlockZeroExtent` vs `BlockNonZeroExtent`).
  - If the candidate still survives and requires exact primitive `IsOverlapping` geometry, `EncroachingOn` / `RanInto` /
    `EncroachedBy` / `BeginTouch` script dispatch, encroacher push, or one of the 4 specialized `IsBlockedBy` overrides
    (`WillowPawn` / `WillowAIPawn` / `WillowPlayerPawn` / `WillowProjectile`) or the `TravelStation` `IsOverlapping`
    override: refuse with **`NotPorted`**, never `NotRead`.

---

## 9. Live verification checklist (pending `bl-sdk` session)

Every rule in sections 1 through 8 is **UNVERIFIED** in the running game. When a `bl-sdk` session is scheduled, check:
1. `GetBoundingCylinder` on a live `WillowPlayerPawn`, a `NavigationPoint` subclass with a `CylinderComponent`, and a
   non-pawn/non-nav `Actor` with colliding `PrimitiveComponent`s.
2. `Spawn` with `bNoCollisionFail = true` and `bCollideActors = true` overlapping a trigger volume: confirm `Touch` fires
   (and destroying the actor inside `Touch` causes `Spawn` to return `None`).
3. `Spawn` with `bNoCollisionFail = false` where `PreBeginPlay` mutates `Location` on a non-encroacher vs a
   `bCollideAsEncroacher = true` actor: confirm `CheckEncroachment` skips the move block for the non-encroacher.
4. `Spawn` with `bNoCollisionFail = false` overlapping a solid actor: confirm `EncroachingOn` decides destruction and
   level BSP alone is checked in `FindSpot`, not `CheckEncroachment`.
