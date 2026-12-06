# Spawn placement and encroachment check: closing the 16 listed unread stops (2026-12-05)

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

**Why it matters.** On `origin/main`, `crates/ow-world/src/placement.rs` carries 10 listed runtime `NotRead` stops and
`crates/ow-world/src/placement_encroachment.rs` carries 6 listed runtime `NotRead` stops (16 total across both files).
This note settles the underlying engine rule for each of those **16 listed runtime `NotRead` stops**: each either
becomes an implemented behavior or is reclassified to a host boundary (`NotPorted` — unported collision octree,
primitive geometry test, specialized subclass override, residency/stand-in boundary, or unported
component/encroacher/touch side effect).

## Summary of the 16 closed `NotRead` stops

### A. `crates/ow-world/src/placement.rs` (10 of 10 listed stops closed)

| # | Site on `origin/main` | Previous stop | Engine finding (UNVERIFIED in game) | Clean-room Off contract |
|---|---|---|---|---|
| 1 | `cylinder_extent` (line 314) | Unloaded `CollisionComponent` | Engine reads the resident component directly; never lazy-loads | Reclassify as `NotPorted` (host residency boundary) |
| 2 | `extent` (line 343) | `BOUNDING_CYLINDER_OF` outside 6 allowlisted classes | Only 3 `GetBoundingCylinder` bodies exist across all 322 actor class tables: `Engine.NavigationPoint` subtree (21), `Engine.Pawn` subtree (19), and `Engine.Actor` default (282) | **Implement** full `Engine.Actor` class-hierarchy dispatch (section 1); stand-in classes outside `Engine.Actor` reclassify as `NotPorted` |
| 3 | `actor_rule` (line 387) | Slotless stand-in entry in `Components` | Every real component object has all fields resident | Reclassify as `NotPorted` (host stand-in boundary) |
| 4 | `unsupported` (line 471) | `SpawnCollision` service returning unsupported | Game tests loaded level BSP and octree primitives | Reclassify as `NotPorted` (host collision-service capability boundary) |
| 5 | `refusal` (line 491) | `choose_sweep_hit`: `BSP_ACTOR_COMPARATOR` and `TIE_ORDER` | Multi-line sweep check sorts the optional BSP hit and all actor hits together using an unstable sort ordered by ascending `Time`, then `bStartPenetrating` true before false, then equal (`0`) | **Implement** two-key `(fraction, !start_penetrating)` comparator across BSP and actor hits (section 2); any residual equal-key distinct-hit tie reclassifies as `NotPorted` (octree traversal order not ported) |
| 6 | `missing_data` (line 499) | Missing slot on live actor or primitive | Real actors and components always have their fields resident | Reclassify as `NotPorted` (host stand-in boundary) |
| 7 | `actor_walk` (line 645) | Uncertain class chain (engine-native stand-in) | Real classes always have complete super chains | Reclassify as `NotPorted` (host stand-in boundary) |
| 8 | `actor_walk` (line 672) | `INVALID_BOUNDS` (NaN or inverted service bounds) | Engine computes valid component bounds; octree runs plain float comparisons without a separate error | Reclassify as `NotPorted` (host collision-service boundary) |
| 9 | `actor_walk` (line 679) | `Candidate::Unsupported` from `trace_filter` | `Engine.Terrain` and `Engine.LandscapeProxy` test only the terrain trace flag (`8192`); `Engine.Volume`, `Engine.BlockingVolume`, and `Engine.PhysicsVolume` `bPawnsOnly` tests whether the source actor is a `Pawn` (`Engine.Volume` also skips `Projectile` sources when `bBlockProjectiles` is false); octree admission and primitive line tests are unported host layers | **Implement** `Engine.Terrain` trace-flag rule and `bPawnsOnly` source-is-`Pawn` rule (section 3); reclassify octree admission, primitive line test, unloaded `Owner` chain link, and unported specialized `ShouldTrace` subclasses as `NotPorted` |
| 10 | `after_pre_begin_play` (line 838) | `RELOCATION` (`bNoCollisionFail` true and `bCollideActors` true) | **Not relocation:** actor spawn runs an actor touch-overlap scan (`FindTouchingActors`), then checks `bDeleteMe` (returning `None` unless forced) | **Implement** empty/non-overlapping fast path (no-op plus `bDeleteMe` check, section 4); overlapping non-blocking actors needing primitive overlap and `Touch`/`UnTouch` dispatch reclassify as `NotPorted` |

### B. `crates/ow-world/src/placement_encroachment.rs` (6 of 6 listed stops closed)

| # | Site on `origin/main` | Previous stop | Engine finding (UNVERIFIED in game) | Clean-room Off contract |
|---|---|---|---|---|
| 11 | `check` step 3.2 (line 92) | Unloaded component in `Components` | Actor spawn reads resident components; never lazy-loads | Reclassify as `NotPorted` (host residency boundary) |
| 12 | `check` step 3.2 (line 99) | `ATTACH_STEP` colliding component before encroachment check | **Not a collision attach step:** actor spawn runs component conditional begin-play (skipping detached components, calling component begin-play when `bAttached` is true); 143 of 155 component classes (including `PrimitiveComponent`, `CylinderComponent`, `StaticMeshComponent`, `BrushComponent`, `TerrainComponent`) inherit an empty no-op | **Implement** no-op for detached components and all non-overriding component classes (section 5); attached components in the 4 override families (`SkeletalMeshComponent` subtree, `DynamicLightEnvironmentComponent` / `ParticleLightEnvironmentComponent`, `AudioComponent`, `DecalComponent`) reclassify as `NotPorted` |
| 13 | `check` step 3.3 (line 103) | `MOVE_STEP` (`Location` or `Rotation` changed) | Encroachment checking runs the temporary move and component-update block **only when the actor is an encroacher** (`bCollideActors` is true, and either `Physics` is `PHYS_Interpolating` or `PHYS_RigidBody`, or `bCollideAsEncroacher` is true) | **Implement** encroacher gate: non-encroachers skip the move block unconditionally (section 6); encroachers with changed `Location` or `Rotation` reclassify as `NotPorted` |
| 14 | `check` step 3.5 (line 111) | `LEVEL_PART` (`model.box_test` non-clear) | **Encroachment checking never tests level BSP at all** — it queries only the actor collision octree, skipping null-owner primitives (so level BSP model components are excluded) | **Remove** the `LEVEL_PART` BSP check completely from `placement_encroachment.rs` (section 7) |
| 15 | `walk` (line 159) | `PER_CLASS_TEST` when candidate bounds meet region | Full actor encroachment query, overlap test (2 bodies across all 322 actor classes), blocking test (5 bodies across all 322 actor classes), encroacher push, and `EncroachingOn`/`RanInto`/`UnTouchActors`/`BeginTouch`/`EncroachedBy` pipeline read | **Implement** per-actor/component pre-filters and default `Engine.Actor` blocking rules (section 8); candidates that survive bounds and pre-filters and require primitive overlap geometry, script event dispatch (`EncroachingOn`/`RanInto`/`EncroachedBy`/`Touch`), encroacher push, or specialized overrides reclassify as `NotPorted` |
| 16 | `walk` (line 162) | `OVERLAP_QUERY` (`actor_bounds` returns none) | Every attached primitive in the octree has engine-computed bounds | Reclassify as `NotPorted` (host collision-service capability boundary) |

---

## 1. `GetBoundingCylinder` across the entire `Engine.Actor` hierarchy (`placement.rs:343`)

An exhaustive read-only scan of all 322 `Engine.Actor`-derived native class tables in `Borderlands2.exe` confirms the
counts reported in [NATIVE_GET_BOUNDING_CYLINDER.md](NATIVE_GET_BOUNDING_CYLINDER.md) section 2 and maps every
non-default table to its script inheritance subtree:

1. **`Engine.NavigationPoint` and every subclass (21 native class tables):**
   - When `CylinderComponent` is non-null, returns `CylinderComponent.CollisionRadius` and
     `CylinderComponent.CollisionHeight` (for both templates and live instances; no class check on the component).
   - Otherwise delegates to the `Engine.Actor` default below.
2. **`Engine.Pawn` and every subclass (19 native class tables):**
   - When all three hold: (a) `CylinderComponent` is non-null, (b) `CylinderComponent` differs from
     `CollisionComponent`, and (c) the actor is a template (the actor itself or an object on its outer chain carries the
     class-default or archetype flag), returns `CylinderComponent.CollisionRadius` and
     `CylinderComponent.CollisionHeight`.
   - Otherwise delegates to the `Engine.Actor` default below (which therefore applies to every live pawn, and to any
     template pawn whose `CylinderComponent` equals `CollisionComponent` or is null).
3. **Every other `Engine.Actor` subclass (282 native class tables):**
   - Collects the colliding-components bounding box over `Components` in order, unioning the bounds box
     (`Origin ± BoxExtent`) of every non-null, attached `Engine.PrimitiveComponent` with `CollideActors` set and the
     skip flag (`BulletListener`) clear.
   - Returns horizontal half-diagonal `sqrt(half_x^2 + half_y^2)` as radius and `half_z` as half height, or `(0, 0)`
     when the collected box is empty.

No fourth implementation exists anywhere in `Borderlands2.exe`.

**Off contract for `placement.rs:343`:**
- Replace the 6-class exact allowlist (`PAWN_RULE_CLASSES` and `ACTOR_RULE_CLASSES`) with full class-hierarchy
  dispatch:
  - child of `Engine.NavigationPoint` uses the `NavigationPoint` rule;
  - child of `Engine.Pawn` uses the `Pawn` rule (preserving the template check from
    [NATIVE_GET_BOUNDING_CYLINDER.md](NATIVE_GET_BOUNDING_CYLINDER.md) section 2a when called on live actors versus
    templates);
  - any other child of `Engine.Actor` uses the `Actor` default rule.
- An engine-native stand-in class whose super chain does not reach `Engine.Actor` is a host stand-in boundary and
  refuses with `NotPorted`, not `NotRead`.
- Note for the implementer lane: existing unit tests in `crates/ow-world/src/placement_extent_tests.rs` and
  `crates/ow-world/src/placement_pickup_tests.rs` that assert `NotRead` for other `Actor` subclasses or for the
  reclassified host boundaries will need to be updated to match the new contract.

---

## 2. Sweep-hit comparator and tie order in multi-line sweep checks (`placement.rs:491`)

Single-line sweep checks delegate directly to the world multi-line sweep check with the single-result trace flag set,
and return the first hit of the sorted list (or a clear result with `Time = 1.0` and `Actor = None` when empty).

Behavioral contract for multi-line (and single-line) sweep hit selection (`UNVERIFIED` in game):

- **Inputs:** sweep segment `(Start, End)`, box `Extent`, `TraceFlags`, optional `SourceActor`, loaded level BSP models,
  and the actor collision octree.
- **Observable results:**
  - Single-line sweeps return the earliest sorted hit (or a clear result with `Time = 1.0` and `Actor = None` when no
    hits occur).
  - **BSP reach shortening:** when the world trace flag is set and a level BSP hit occurs at earliest fraction `t_bsp`
    and point `HitLocation` (`dist = |HitLocation - Start|`), the BSP hit (`Actor = WorldInfo`, `bStartPenetrating =
    false`) joins the hit list and actor-octree sweeps only search the shortened segment up to
    `scale = min(1.0, ((dist + 5.0) * t_bsp) / (dist + 0.0001))` (scaling returned actor hit `Time` values back by
    `scale`, up to a 64-hit cap, skipped when `scale <= 1e-8` or stop-at-any-hit short-circuits on BSP).
  - **Hit ordering (two-key comparator across BSP and actor hits together):**
    - Primary key: `Time` strictly ascending.
    - Secondary key (equal `Time`): `bStartPenetrating == true` sorts strictly before `bStartPenetrating == false`
      (convex sweeps starting inside a hull set `Time = 0.0`, `bStartPenetrating = true`; BSP and cylinder sweeps keep
      `bStartPenetrating = false`).
    - Equal `(Time, bStartPenetrating)` compares equal (`0`), leaving distinct-hit ties dependent on octree traversal
      order and unstable sort partitioning.
- **Side effects and observable ordering constraints:**
  - Pure spatial read (zero actor mutations); BSP shortening constrains which actor hits can appear in the combined
    result.

**Off contract for `placement.rs:491` and `trace_filter::choose_sweep_hit`:**
- Remove the `NotRead` refusal on `BSP_ACTOR_COMPARATOR`: combine the optional BSP hit (with `start_penetrating = false`)
  and every actor hit within the shortened reach (`t_bsp + 5.0 / length`, capped at `1.0`), and select by ascending
  `(fraction, !start_penetrating)`. Whenever one hit has a strictly smaller `fraction`, or equal `fraction` with
  `start_penetrating = true` versus `false`, it wins deterministically (BSP and actor hits compare identically).
- When two or more hits tie on both `fraction` and `start_penetrating` with different `(location, normal)`: this is no
  longer an unread binary rule; the binary genuinely returns equal (`0`) from its comparator and falls back to octree
  traversal order and unstable sort partitioning. Reclassify any refusal on a distinct-hit tie as `NotPorted` (octree
  insertion/traversal order is not ported), never `NotRead`.

---

## 3. Remaining `trace_filter` rules feeding `placement.rs:679`

Two previously unread trace-filter rules were read directly from `Borderlands2.exe`:

1. **`Engine.Terrain` and `Engine.LandscapeProxy` trace filter:**
   - Both `Engine.Terrain` and `Engine.LandscapeProxy` share a single trace-filter body: it returns true if and only if
     the terrain trace flag (`8192`) is set in `TraceFlags`.
   - It does not read `bWorldGeometry`, `bBlockActors`, `bProjTarget`, or `SourceActor`.
   - Before invoking the per-actor trace filter, the octree walkers still apply the component-level gates
     (`CollideActors`, `Owner.bCollideActors`, `BlockZeroExtent` or `BlockNonZeroExtent`, and `BulletListener` clear
     unless the skip-ignored flag is set).
   - Because spot search point and sweep queries set the terrain trace flag (`8192`), a colliding `Engine.Terrain`
     component passes the trace filter and advances to the octree/heightfield geometry test (which is unported in the
     host and reclassifies as `NotPorted`). A query whose `TraceFlags` do not set `8192` rejects `Engine.Terrain`
     cleanly as not tested.

2. **`bPawnsOnly` volumes with a source actor (`Engine.Volume`, `Engine.BlockingVolume`, `Engine.PhysicsVolume`):**
   - All three volume trace-filter bodies check `bPawnsOnly` identically: when `bPawnsOnly` is true, the volume is
     rejected unless `SourceActor` is non-null **and** `SourceActor` is an `Engine.Pawn`.
   - `Engine.Volume` (exact `Volume` class, distinct from `BlockingVolume` and `PhysicsVolume`) additionally checks
     `bBlockProjectiles` after the world-geometry shortcut: when `bBlockProjectiles` is false and `SourceActor` is an
     `Engine.Projectile`, the volume is rejected.
   - `Engine.PhysicsVolume` accepts the volume immediately (after the `bPawnsOnly` check) whenever the physics-volumes
     trace flag (`32768`) is set, otherwise delegates to `Engine.BlockingVolume`'s trace-filter rule.

3. **Classification of the remaining `trace_filter` stops at `placement.rs:679`:**
   - `OwnerChainLink` (an unloaded actor along the `Owner` walk): host residency boundary, reclassifying as
     **`NotPorted`** (the engine never lazy-loads an owner link during a trace).
   - `OwnerClass` (the remaining specialized native `ShouldTrace` overrides outside `Actor`, `Volume`, `BlockingVolume`,
     `PhysicsVolume`, `Mover`, `Pawn`, and `Terrain`, such as `WillowPawn`, `WillowInteractiveObject`,
     `WillowProjectile`, etc.): unported specialized subclass filter, reclassifying as **`NotPorted`**.
   - `HashAdmission` (whether the component was registered in the spatial octree) and `PrimitiveLineTest` (per-primitive
     line/box geometry intersection): unported spatial collision layer, reclassifying as **`NotPorted`**.

---

## 4. Actor spawn when `bNoCollisionFail` is true and `bCollideActors` is set (`placement.rs:838`)

Earlier notes ([NATIVE_SPAWN_PLACEMENT.md](NATIVE_SPAWN_PLACEMENT.md) section 5 and
[NATIVE_ENCROACHMENT_CHECK.md](NATIVE_ENCROACHMENT_CHECK.md) section 1) called this branch "a separate relocation
step". Reading actor spawn and its callee shows that it is **not relocation**: it is an **actor touch-overlap scan**
(`FindTouchingActors`), followed immediately by a `bDeleteMe` check:

Behavioral contract for the post-`PreBeginPlay` touch-overlap scan when `bNoCollisionFail` and `bCollideActors` are both
true (`UNVERIFIED` in game):

- **Inputs:** the spawned actor (`Location`, `Rotation`, `Touching`, `bDeleteMe`, `GetBoundingCylinder` extent where
  radius and height both `0.0` sets `bZeroExtent`), whether the spawn is forced, and overlapping collision-octree
  actors (queried with pawn/mover/world/volume/other/world-geometry/terrain flags, without blocking-only or
  projectile-target flags).
- **Observable results:**
  - **Eligible non-blocking overlaps:** excluding self, `WorldInfo`, actors whose `Base` chain reaches `actor`, blocking
    pairs (`IsBlockedBy == true`), and components failing `BlockZeroExtent` (when `bZeroExtent`) or
    `BlockNonZeroExtent` (otherwise), each overlapping actor `other` receives symmetric touch registration (`BeginTouch`
    on `actor` and, if `other` remains in `actor.Touching`, on `other`) with `HitLocation` (hit location if non-zero,
    else `actor.Location`) and normalized `HitNormal` (hit normal if non-zero, else `actor.Location - HitLocation`,
    falling back to `(0, 0, 1)`).
  - **Stale touches:** any non-null entry in `actor.Touching` absent from the new overlap set receives a non-forced
    `EndTouch` (`UnTouch` + reciprocal `Touching` removal).
  - **Empty/non-overlapping fast path:** when no eligible actor overlaps and `actor.Touching` is empty, zero writes and
    zero touch callbacks occur.
  - **Destruction outcome:** if `actor.bDeleteMe` is set after the scan (e.g. destroyed inside `Touch`) and the spawn is
    not forced, spawn returns `None`.
- **Side effects and observable ordering constraints:**
  - Runs after `PreBeginPlay` and per-component conditional begin-play, instead of the encroachment check; `BeginTouch`
    callbacks (which may mutate `Touching` or destroy `actor`) precede stale-touch `EndTouch` cleanup, and the
    `bDeleteMe` spawn-abort check runs afterward.

**Off contract for `placement.rs:838`:**
- When no other colliding actor in the world overlaps the spawned actor's bounds (including an empty world or a world
  with no other `bCollideActors` actors) and `actor.Touching` is empty, the touch-overlap scan performs zero writes and
  returns cleanly, then checks `actor.bDeleteMe` (returning `None` if set).
- When `actor.Touching` is non-empty or a resident candidate overlaps the actor's bounds and requires exact primitive
  overlap testing and `BeginTouch` / `EndTouch` script dispatch, refuse with **`NotPorted`** (unported touch-overlap
  dispatch), never `NotRead`.

---

## 5. Per-component step between `PreBeginPlay` and encroachment check (`placement_encroachment.rs:99`)

Reading actor spawn between `PreBeginPlay` and encroachment checking shows that the per-component loop over
`actor.Components` is **not** a collision-attach step (the actor's scene/bounds attachment runs earlier, before
`PreBeginPlay`). Instead, for each non-null entry in `actor.Components`, actor spawn runs component conditional
begin-play:
- When `comp.bAttached` is false: returns immediately (no-op).
- When `comp.bAttached` is true: dispatches component begin-play on that component.

An exhaustive read-only scan of all 155 mapped `Engine.ActorComponent` native class tables in `Borderlands2.exe` shows:
- **143 classes** — including `ActorComponent`, `PrimitiveComponent`, `CylinderComponent`, `StaticMeshComponent`,
  `BrushComponent`, `BlockingMeshComponent`, `TerrainComponent`, `ParticleSystemComponent`, `ArrowComponent`,
  `SpriteComponent`, and nearly all other components — inherit an **empty no-op** component begin-play.
- **Only 4 override families (12 classes total)** do non-empty work in component begin-play:
  1. `SkeletalMeshComponent` and its 7 subclasses (`CustomSkeletalMeshComponent`, `GearLikenessMeshComponent`,
     `GearboxSkeletalMeshComponent`, `PerchPreviewComponent`, `PhysicsJumpPreviewComponent`,
     `WillowPopulationPointPreviewComponent`, `WillowPreviewComponent`): initializes `AnimTree` and updates bones when
     the template is set without an active tree, then recursively runs conditional begin-play on every non-null
     component in `Attachments`.
  2. `DynamicLightEnvironmentComponent` and `ParticleLightEnvironmentComponent`: marks the light environment dirty for
     update if its auto-update flag is set.
  3. `AudioComponent`: checks/updates audio base attachment.
  4. `DecalComponent`: attaches the decal to world receivers if enabled and within detail mode.

**Off contract for `placement_encroachment.rs:92, 99`:**
- Unloaded component in `Components` (line 92): host residency boundary, reclassifying as **`NotPorted`**.
- Detached component (`bAttached` is false) or any component outside the 4 override families above (line 99): **true
  no-op (implement directly, no refusal)**.
- Attached component (`bAttached` is true) belonging to one of the 4 override families above (`SkeletalMeshComponent`
  subtree, `DynamicLightEnvironmentComponent` / `ParticleLightEnvironmentComponent`, `AudioComponent`,
  `DecalComponent`): refuse with **`NotPorted`** (component begin-play side effects not yet ported), never `NotRead`.

---

## 6. The `MOVE_STEP` gate in encroachment checking (`placement_encroachment.rs:103`)

This settles Open Question 3 of [NATIVE_ENCROACHMENT_CHECK.md](NATIVE_ENCROACHMENT_CHECK.md).

The actor encroacher predicate (`IsEncroacher`) is a small pure predicate shared by encroachment checking, blocking
tests, overlap tests, and actor teleport/relocation:
- Returns true if and only if **`bCollideActors` is true** AND at least one of the following holds:
  - `Physics == PHYS_Interpolating` (enum value `7` in `Engine.Actor.EPhysics`);
  - `Physics == PHYS_RigidBody` (enum value `10` in `Engine.Actor.EPhysics`);
  - `bCollideAsEncroacher` is true.

Behavioral contract for the `MOVE_STEP` gate in world encroachment checking for `(Actor, TestLocation, TestRotation,
bTouch)` (`UNVERIFIED` in game):

- **Inputs:** `Actor` (`bCollideActors`, `Physics`, `bCollideAsEncroacher`, `Location`, `Rotation`) and proposed
  `(TestLocation, TestRotation)`.
- **Observable results:**
  - When `Actor.bCollideActors` is false, encroachment checking returns `false` with zero writes.
  - **Non-encroachers (`IsEncroacher == false`):** the move and collision-only `ForceUpdateComponents` block is skipped
    completely even when `(TestLocation, TestRotation)` differs from `(Actor.Location, Actor.Rotation)`. (The octree
    encroachment query still shifts the query box by `TestLocation - Actor.Location` and restores the original
    `(Location, Rotation)` before returning.)
  - **Encroachers (`IsEncroacher == true`):** when `TestLocation` or `TestRotation` differs from the saved original
    transform, updates `Actor.Location`/`Actor.Rotation`, runs collision-only `ForceUpdateComponents`, and captures pre-
    and post-move transforms for rotational push deltas.
- **Side effects and observable ordering constraints:**
  - Original `(OldLocation, OldRotation)` is captured prior to any encroacher move so an `EncroachingOn == true` result
    can restore the prior transform.

**Off contract for `placement_encroachment.rs:103`:**
- Evaluate the encroacher predicate from `bCollideActors`, `Physics` (`PHYS_Interpolating` = 7, `PHYS_RigidBody` = 10),
  and `bCollideAsEncroacher`.
- When the encroacher predicate is false: **skip the move step cleanly (no refusal)** even if `PreBeginPlay` changed
  `Location` or `Rotation` (and use the proposed `(location, rotation)` for the overlap region).
- When the encroacher predicate is true and `Location` or `Rotation` changed: refuse with **`NotPorted`** (encroacher
  component update and transform-matrix push delta not yet ported), never `NotRead`.

---

## 7. Encroachment checking does NOT test level BSP (`placement_encroachment.rs:111`)

This settles Open Question 5 of [NATIVE_ENCROACHMENT_CHECK.md](NATIVE_ENCROACHMENT_CHECK.md).

World encroachment checking never calls level BSP point checks, multi-point checks, or any level BSP model routine.
Its sole spatial query is the collision-octree actor encroachment query (with trace flags combining pawns, movers,
world, volumes, others, and terrain — no world-geometry flag), which walks only the actor collision octree:
- For every primitive in the octree, the query reads `comp.Owner` and skips any primitive with a null `Owner`. Level
  BSP model components have no actor `Owner` and do not reside in the actor octree.
- Level BSP overlap is checked separately during the pre-spawn spot search (through world-geometry encroachment and BSP
  point checks), **not** in encroachment checking.

**Off contract for `placement_encroachment.rs:111`:**
- **Remove the `LEVEL_PART` (`model.box_test(...)`) check completely from `placement_encroachment.rs`.** A level BSP
  solid never triggers encroachment during the post-`PreBeginPlay` encroachment check.

---

## 8. Actor encroachment query, overlap test, blocking test, and the two-pass walk (`placement_encroachment.rs:159`)

This settles Open Questions 1 and 2 of [NATIVE_ENCROACHMENT_CHECK.md](NATIVE_ENCROACHMENT_CHECK.md).

### 8.1 Collision-octree actor encroachment query

For each non-null component `myComp` in `actor.Components`:
- Must be an `Engine.PrimitiveComponent` with `bAttached` true, matching `actor.CollisionComponent` or having
  `AlwaysCheckCollision` true, with `CollideActors` true and its component collision-active check passing.
- Builds the axis-aligned query box from `myComp.Bounds` (`Origin ± BoxExtent`) shifted by
  `TestLocation - OldLocation`, and walks the actor collision octree for overlapping primitives `otherComp`:
  - Skips any `otherComp` whose `Owner` (`other`) is null, whose `other` was already hit in this query, that fails
    `CollideActors` or `other.bCollideActors`, that has `BulletListener` set, whose `other` has a `Base` chain
    reaching `actor`, that fails `other`'s `ShouldTrace` filter for `(otherComp, actor, traceFlags)`, or when
    `actor.Physics == PHYS_Interpolating` and `other.bWorldGeometry` is true.
  - Invokes the actor overlap test (`IsOverlapping`) on `actor` against `(other, otherComp, myComp)`:
    - Exhaustive scan of all 322 `Engine.Actor` native class tables shows **only 2 implementations** in
      `Borderlands2.exe`:
      1. **Default `Engine.Actor` overlap test (318 class tables):** rejects self, `WorldInfo`, two static brushes, two
         encroachers, either actor based on the other, or either lacking `bCollideActors`; tests cylinder-cylinder
         overlap when both primitives are `Engine.CylinderComponent`s (strict squared Z-distance `< (h1 + h2)^2` and
         strict squared XY-distance `< (r1 + r2)^2`), or otherwise runs a point check of the smaller component's
         bounding box against the larger component.
      2. **Travel-station override (4 class tables: `TravelStation` base, `FastTravelStation`, `LevelTravelStation`,
         `ResurrectTravelStation`):** checks an auxiliary trigger-actor array on the station before falling back to the
         default `Engine.Actor` overlap test.

### 8.2 Actor blocking test (`IsBlockedBy`, all 5 implementations across all 322 actor class tables)

An exhaustive scan of all 322 `Engine.Actor` native class tables confirms **only 5 implementations** of the actor
blocking test for `(actor, Other, HitComp)` exist in `Borderlands2.exe`:

1. **Default `Engine.Actor` blocking test (315 of 322 class tables):**
   - Returns `false` when `HitComp` is non-None and `HitComp.BlockActors` is false.
   - Returns `false` when `Other` is `None` or `Other.bIsBlockingMesh` is true.
   - When `Other.bWorldGeometry` is true: returns `actor.bCollideWorld` AND `Other.bBlockActors` (skipping the
     ignore-blocking checks).
   - When `Other.bWorldGeometry` is false:
     - First returns `false` if either `Other`'s ignore-blocking check rejects `actor` or `actor`'s ignore-blocking
       check rejects `Other` (the default `Engine.Actor` ignore-blocking check returns true when the receiver's
       `bIgnoreEncroachers` is true and the target satisfies `IsEncroacher`).
     - If `Other` is a static brush or an encroacher: returns **`actor.bCollideWorld` AND `Other.bBlockActors`**.
     - Otherwise (`Other` is neither world geometry, static brush, nor encroacher): if `actor` is a static brush or an
       encroacher, returns **`Other.bCollideWorld` AND `actor.bBlockActors`**; otherwise returns
       **`Other.bBlockActors` AND `actor.bBlockActors`**.
2. **`WillowGame.WillowPawn` (1 class table):** checks whether `Other` is a `WillowInteractiveObject` with an active
   collision filter against the pawn's allegiance/faction before delegating to the default `Engine.Actor` blocking
   test.
3. **`WillowGame.WillowAIPawn` and 2 subclasses (3 class tables):** checks blocking-mesh team flags against the pawn's
   AI allegiance before delegating to `WillowGame.WillowPawn`'s blocking test.
4. **`WillowGame.WillowPlayerPawn` (1 class table):** checks the blocking-mesh player-blocking flag and an
   ignored-actor reference before delegating to `WillowGame.WillowPawn`'s blocking test.
5. **`WillowGame.WillowProjectile` and `WillowGame.WillowServerSideProjectile` (2 class tables):** checks projectile
   blocking-mesh flags, interactive-object allegiance, projectile-specific mesh/blocking flags, and a post-spawn
   self-ignore window before delegating to the default `Engine.Actor` blocking test.

### 8.3 Encroachment resolution behavioral contract (`UNVERIFIED` in game)

- **Inputs:** the overlapping actor-hit list from section 8.1, `bZeroExtent` (`true` when `GetBoundingCylinder` radius
  and height are both `0.0`), `bTouch`, saved `(OldLocation, OldRotation)`, and each candidate hit `(other, hitComp)`.
- **Observable results:**
  - **Filtered-out hits:** hits with `other == actor`, `other.bWorldGeometry == true`, `actor` in `other`'s `Base`
    chain, or `hitComp` failing `BlockZeroExtent` (when `bZeroExtent`) / `BlockNonZeroExtent` (otherwise) are ignored.
  - **Blocking hits (`IsBlockedBy == true`):**
    - When `actor` is an encroacher, `other` is not an encroacher, and `other.bPushedByEncroachers` is true, the engine
      attempts to push `other` clear (using translation/rotational push delta and pawn step-up if needed); only if
      still overlapping does it proceed to `EncroachingOn`.
    - `actor.EncroachingOn(other)` decides encroachment: returning `true` aborts the check immediately, restores
      `(OldLocation, OldRotation)` with `ForceUpdateComponents`, and returns **`true`** (causing actor spawn to
      destroy `actor` and return `None`); returning `false` dispatches `actor.RanInto(other)` and later notifies
      `other.EncroachedBy(actor)` (for eligible non-`WorldInfo` `other`).
  - **Non-blocking hits (`IsBlockedBy == false`, `other != WorldInfo`):** when `bTouch` is true, symmetric `BeginTouch`
    runs on `actor` and `other` using computed `HitLocation` and normalized `HitNormal`.
  - **Stale touches:** when `bTouch` is true and no hit aborted via `EncroachingOn`, non-overlapping entries in
    `actor.Touching` receive non-forced `EndTouch` (no-op when `actor.Touching` is empty).
  - If no blocking hit caused `EncroachingOn` to return `true`, encroachment checking returns **`false`**.
- **Side effects and observable ordering constraints:**
  - Blocking push / `EncroachingOn` / `RanInto` resolution completes across all hits *before* stale-touch `EndTouch`
    cleanup runs, and stale-touch cleanup completes *before* `BeginTouch` / `EncroachedBy` dispatch runs; an
    `EncroachingOn == true` abort suppresses all subsequent `EndTouch`, `BeginTouch`, and `EncroachedBy` notifications.

**Off contract for `placement_encroachment.rs:159, 162`:**
- When `actor_bounds` returns none (line 162): host collision-service capability boundary, reclassifying as
  **`NotPorted`**.
- When a candidate's bounds meet `region` (line 159):
  - Evaluate the pure read pre-filters first: skip when `other == actor`, `other.bWorldGeometry` (for Pass 1/2),
    `other` is based on `actor` (walking the resident `Base` chain; an unloaded link reclassifies as `NotPorted`),
    `other.bCollideActors` is false, or all candidate primitives fail `CollideActors`, `BulletListener` clear, or
    `BlockZeroExtent` / `BlockNonZeroExtent`.
  - If the candidate still survives and requires exact primitive overlap geometry, `EncroachingOn` / `RanInto` /
    `EncroachedBy` / `BeginTouch` script dispatch, encroacher push, one of the 4 specialized blocking overrides
    (`WillowPawn`, `WillowAIPawn`, `WillowPlayerPawn`, `WillowProjectile`), or the `TravelStation` overlap override:
    refuse with **`NotPorted`**, never `NotRead`.

---

## 9. Live verification checklist (pending `bl-sdk` session)

Every rule in sections 1 through 8 is **UNVERIFIED** in the running game. When a `bl-sdk` session is scheduled, check:
1. `GetBoundingCylinder` on a live `WillowPlayerPawn`, a `NavigationPoint` subclass with a `CylinderComponent`, and a
   non-pawn/non-nav `Actor` with colliding `PrimitiveComponent`s.
2. `Spawn` with `bNoCollisionFail = true` and `bCollideActors = true` overlapping a trigger volume: confirm `Touch`
   fires (and destroying the actor inside `Touch` causes `Spawn` to return `None`).
3. `Spawn` with `bNoCollisionFail = false` where `PreBeginPlay` mutates `Location` on a non-encroacher versus a
   `bCollideAsEncroacher = true` actor: confirm encroachment checking skips the move block for the non-encroacher.
4. `Spawn` with `bNoCollisionFail = false` overlapping a solid actor: confirm `EncroachingOn` decides destruction and
   level BSP alone is checked in the pre-spawn spot search, not the post-`PreBeginPlay` encroachment check.
