## 2026-12-05: Close player_pawn_tail and pawn_data NotRead stops in ParityMode::Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane `IMPL-PLAYER-PAWN-TAIL-AND-PAWN-DATA-GAPS` (clean room: implemented
solely from tracked own-words verification notes and cooked package export declarations via `ow-package` without
reading the executable, `local/analysis/`, Ghidra, or REA output).
Specification: `docs/verification/NATIVE_PLAYER_PAWN_TAIL_AND_PAWN_DATA_GAPS.md` (PR `#919`,
`docs/native-player-pawn-tail-and-pawn-data-gaps`, decision `2026-12-05-46`; merge dependency on PR `#919`).
Status: **UNVERIFIED** in the running game. `ParityMode::Reference` is unchanged.

## Context

Eleven runtime `NotYet::NotRead` stops remained across `crates/ow-world/src/world/player_pawn_tail.rs` (5 runtime
sites) and `crates/ow-world/src/world/pawn_data.rs` (6 runtime sites). PR `#919` closed or reclassified every
behavioural stop (9 of 11 sites), keeping only the 2 VM loader/residency guards (`NOT_LOADED`) in `player_pawn_tail.rs`.

## Decision

1. **`WillowPawn.InitializeRBPhysics` (`crates/ow-world/src/world/player_pawn_tail.rs`, `ParityMode::Off` only):**
   - Replaced the 11-class allowlist + `UNREAD_CLASS` (`NotRead`) with the complete 6-bucket dispatch across all 160
     `Engine.ActorComponent` classes by `first_native(vm, class)`:
     - **Bucket 1 (137 classes):** all non-primitive `ActorComponent`s, all 4 `ApexComponentBase` subclasses,
       `InstancedStaticMeshComponent`, and all 68 shape-less `PrimitiveComponent`s -> exact no-op (`Ok(())`, zero
       writes). An undefined class stub along the chain refuses write-free with `NotRead` (`NOT_LOADED`); a defined
       non-`Engine.ActorComponent` class is a `VmError::Script` data error.
   - Wired `DefStore::is_skipped_or_inherited` (walking runtime `archetype` hops) on every branch-driving/semantic
     property read in `player_pawn_tail.rs` (including `Engine.PhysXLevel`) and `pawn_data.rs`
     (`ThePlayerPawnDataManager`) so decoded property skips refuse write-free with typed `NotRead` instead of falling
     back to defaults.
     - **Bucket 2 (`SET_UP_SKELETAL`, 8 classes):** expanded from 4 to all 8 `SkeletalMeshComponent` subclasses
       (adding `WillowPreviewComponent`, `PerchPreviewComponent`, `PhysicsJumpPreviewComponent`,
       `WillowPopulationPointPreviewComponent`).
     - **Bucket 3 (`SET_UP_STATIC_MESH`, 6 non-instanced `StaticMeshComponent` subclasses):** no-op when
       `StaticMesh == None`, `BodyInstance != None`, `bDisableAllRigidBody`, or `!BlockRigidBody` (OR-ed with
       `BlockRigidBodyPhysX` when `EngineObject`'s `PhysXLevel > 0`; `0` assumed when no `EngineObject` service is
       registered); else `NotYet::layer_absent(RIGID_BODY, RIGID_LAYER, RECORD_GAPS)`.
     - **Bucket 4 (`SET_UP_FORCE_FIELD`, 6 `NxForceFieldComponent` subclasses):** no-op when `ForceField` pointer is
       non-zero; else `NotYet::layer_absent(RIGID_BODY, RIGID_LAYER, RECORD_GAPS)`.
     - **Bucket 5 (`SET_UP_BRUSH`, `Engine.BrushComponent`):** no-op when (`Brush == None`, `BrushPhysDesc` zero, and
       `CachedPhysBrushData.CachedConvexElements` empty), or `BodyInstance != None`, or `bDisableAllRigidBody`; else
       `NotYet::layer_absent(RIGID_BODY, RIGID_LAYER, RECORD_GAPS)`.
     - **Bucket 6 (`SET_UP_HEIGHTFIELD`, `TerrainComponent` and `LandscapeHeightfieldCollisionComponent`):** no-op when
       `!BlockRigidBody`, `BodyInstance != None`, or `bDisableAllRigidBody`; else
       `NotYet::layer_absent(RIGID_BODY, RIGID_LAYER, RECORD_GAPS)`.
   - Removed the `CLOTH` `NotRead` refusal: when `ClothSim` is zero and `SkeletalMesh` is resident, the cloth-metal
     helper is an exact no-op (emptying `ClothMeshIndexData` is the complete script-visible effect). Kept the 2
     `NOT_LOADED` residency guards (`check_entry` and `require_resident`).
   - Reclassified `UNRECORDED_ATTACHMENT` (back-linked `Attachments` entry missing from `actors::attached_to`) from
     `NotRead` to `NotYet::layer_absent(UNRECORDED_ATTACHMENT, BOUNDS_LAYER, RECORD_GAPS)`.
   - **Cooked UPK cross-check catches (`ow-package` on `Engine.upk`):**
     - `PrimitiveComponent.BlockRigidBody` (`Core.BoolProperty`, export idx 2116) has **no leading `b`** (the spec
       wrote `bBlockRigidBody`, which only exists on `Terrain` / `ActorFactoryDynamicSM`). Code reads `BlockRigidBody`
       on Buckets 3 and 6.
     - `BrushComponent.CachedPhysBrushData` (export idx 6335) is a `Core.StructProperty` of
       `BrushComponent.KCachedConvexData_Mirror` (idx 6341) containing `CachedConvexElements: Core.ArrayProperty` of
       `IntProperty` (idx 6340), not a top-level `ArrayProperty`. Code validates and inspects
       `CachedPhysBrushData.CachedConvexElements`.
2. **`WillowGlobals.GetPlayerPawnDataManager`, `set_up`, and `WillowPlayerPawnDataManager.FindAlreadyLoadedObject`
   (`crates/ow-world/src/world/pawn_data.rs`, `ParityMode::Off` only):**
   - `set_up(vm, globals)`: removed `NotRead` on an existing live manager; selects the first live non-pending-kill
     `WillowPlayerPawnDataManager` (`vm.space.live(class)` skips CDOs and destroyed/pending-kill objects), else
     instantiates from class defaults.
   - `get_manager`: removed `NotRead` on `None`; returns `Ok(Value::Object(this.ThePlayerPawnDataManager))` directly
     (plain field read, no lazy creation).
   - `find_loaded` / `lookup`:
     - Normalizes optional `Class'InnerPath'` single quotes (stripping outside first and last `'`) and replaces `:`
       with `.` (and compares `path_name(vm, o).replace(':', ".")` so subobject `:` paths match dotted or colon
       queries).
     - Empty normalized path `""` (or empty leaf after trailing `.`) returns `Ok(None)`.
     - Single-segment normalized path (no `.`) matches only a live top-level object with `Outer == None` and matching
       `Name` case-insensitively (never a sub-object nested inside a package), else `Ok(None)`.
     - Dotted normalized path skips outerless runtime objects when the first segment is not `"Transient"`
       (case-insensitive); refuses with `NotYet::layer_absent(..., TRANSIENT_NAMING_LAYER, RECORD_GAPS)` only when an
       explicit `"Transient.*"` query meets an outerless name match.
     - Reclassified unloaded installed-package hits from `NotRead` to
       `NotYet::layer_absent(..., ON_DEMAND_LOADING_LAYER, RECORD_GAPS)`.
3. **Synthetic tests:**
   - Updated and expanded `crates/ow-world/src/world/player_pawn_tail_tests.rs` (all 6 `InitializeRBPhysics` buckets,
     `WillowPreviewComponent`, `bClothMetal == true` no-op, cooked `BlockRigidBody` / `BlockRigidBodyPhysX` +
     `PhysXLevel`, `NxForceFieldRadialComponent`, cooked `KCachedConvexData_Mirror` on `BrushComponent`,
     `TerrainComponent` / `LandscapeHeightfieldCollisionComponent`, and `UNRECORDED_ATTACHMENT` `LayerAbsent`).
   - Updated and expanded `crates/ow-world/src/world/tests.rs` (`GetPlayerPawnDataManager` `None` without lazy
     creation, `set_up` live reuse and destroyed skip, `FindAlreadyLoadedObject` `""`, nested partial miss, top-level
     single-segment hit, `Class'...'` / `:` / subobject normalization, non-`Transient` outerless skip, `Transient.*`
     `LayerAbsent`, unloaded package `LayerAbsent`, and `ParityMode::Reference` unchanged).

## Verification

- **Automated tests (synthetic fixtures only; `UNVERIFIED` in the running game):**
  - `python tests/crate_edges_test.py`: 19/19 OK.
  - `cargo build --workspace -j 8`: succeeded with 0 warnings.
  - `cargo test -p ow-world -j 8 --no-fail-fast`: 856 passed, 0 failed, 7 ignored (0 warnings).
  - `cargo test --workspace -j 8 --no-fail-fast`: 4,298 passed, 0 failed, 59 ignored.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: 0 errors, 0 warnings.
  - `git diff --check origin/main..HEAD`: clean; 0 CR bytes in all 5 committed files.
- **Visual validation:** not applicable (headless physics preflight and object-lookup natives).
- **Runtime / real-game validation:** not run; every rule stays `UNVERIFIED` in the running game pending the live
  `bl-sdk` checks in `NATIVE_PLAYER_PAWN_TAIL_AND_PAWN_DATA_GAPS.md` section 6.

## Open items

- Live `bl-sdk` confirmation of all 4 items in `NATIVE_PLAYER_PAWN_TAIL_AND_PAWN_DATA_GAPS.md` section 6.
