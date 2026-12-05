## 2026-12-05: Close component-attach, skeletal, particle, and tree-lookup NotRead gaps in Off

AI-assisted (Antigravity). Lane `IMPL-COMPONENT-ATTACH-SKELETAL-AND-TREE-GAPS`, clean-room implementation from PR `#992` (`docs/verification/NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md`). `ParityMode::Off` only; `ParityMode::Reference` is unchanged and `0` new `native_shadows()` are introduced. Every binary-derived rule stays **UNVERIFIED** in the running game until confirmed via `bl-sdk`.

### Why

Ten modules across `ow-world` and `ow-inventory` held 44 literal `NotYet::not_read` stops for branches whose native behavior had since been analyzed in `NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` (PR `#992`): either real reflected native logic (`HideBoneByName`, `AttachComponent` detach-before-attach, `StopAudio` `LoopingAkPlayingInfo`, `SetTemplate(None)`, `ActivateSystem` with `Template == None`, `SpawnPickupParticles` removal and `RARITY_Rainbow`, `InitializePickupForRBPhysics` without a `PhysicsAsset`, `FindAnimNode` `GetNodes` gather, `FindSkelControl` direct walk) or already-understood non-gameplay / preload / harness layer boundaries misclassified as `NotRead`.

### What changed (`ParityMode::Off` only)

- **`crates/ow-defs/src/store.rs`** (read-only query helpers):
  - Added `DefStore::find_loaded(&self, w: &ObjectSpace, path: &ObjectPath) -> Option<ObjRef>` and `DefStore::has_unloaded_path(&self, w: &ObjectSpace, path: &ObjectPath) -> bool` so callers can inspect DLC assets (such as `GD_AnemonePackageDef.ItemSetDef_Anemone`) without triggering any package or object load.
- **`crates/ow-world` (11 `NotRead` sites closed across 4 files):**
  - `crates/ow-world/src/world/tree_lookup.rs` (4 sites): implemented iterative cycle-guarded pre-order `GetNodes` walk (`MAX_ANIM_NODES = 4096`) over `Children[*].Anim` for `FindAnimNode` when `AnimTickArray` is empty or `AnimTickArray[0] != Animations`, and direct `SkelControlLists` / `NextControl` walk for `FindSkelControl` with no artificial `Outer` or copy-membership filter (`GATHER` and `FOREIGN` `NotRead` stops removed).
  - `crates/ow-world/src/world/component_setters.rs` (4 sites): reclassified `REATTACH_OWNER_NOT_LOADED` to `NotYet::layer_absent(..., DEFS_LAYER)` and `REATTACH_OWNER` / `REATTACH_SCENE` to `NotYet::layer_absent(..., SCENE_RENDER_LAYER)`.
  - `crates/ow-world/src/world/bone_transform.rs` (2 sites): reclassified unloaded receiver to `NotYet::layer_absent(..., DEFS_LAYER)` and `FORCE_ATTACHED` to `NotYet::layer_absent(..., BONE_RENDER_LAYER)`.
  - `crates/ow-world/src/world/collision_setters.rs` (1 site): reclassified `OWNER_STEP` to `NotYet::layer_absent(..., SPATIAL_LAYER)`.
- **`crates/ow-inventory` (33 `NotRead` sites closed across 6 files):**
  - `crates/ow-inventory/src/attach_mesh.rs` (3 sites):
    - Implemented `SkeletalMeshComponent.HideBoneByName(BoneName, PhysBodyOption)` via `ow_world::world::skeletal::reference_skeleton`: no-op on `None`, missing mesh, or bone miss; write-free physics preflight (`PhysBodyOption != 0 && PhysicsAssetInstance != None` -> `LayerAbsent(PHYSICS_LAYER)`); reflected `BoneVisibilityStates` resize/rebuild (`2` explicitly hidden, `0` hidden-by-parent when `parent != 0 && states[parent] != 1`, else `1` visible); optional `SpaceBases[idx].Scale = 0.0` update when populated.
    - Replaced `Actor.AttachComponent` `ATTACH_DETACH` refusal with prior-owner detach cleanup (validates prior owner residency -> `LayerAbsent(DEFS_LAYER)`, removes all occurrences of `component` from prior `Owner.Components`, clears `bAttached = false`, and handles same-owner reattach cleanly before running the empty-scene attach writes).
    - Reclassified unloaded component in `plan_owner_no_see` to `NotYet::layer_absent(..., DEFS_LAYER)`.
  - `crates/ow-inventory/src/attach_mesh/particle_activation.rs` (13 sites):
    - Replaced `LOOPING_UNREAD` with the native `StopAudio` predicate (`AkPlayingId != 0 && SourceComponent.is_some()`).
    - Implemented `ParticleSystemComponent.SetTemplate(None)` (`Setup::set_template_none`): clears `Template = None`, `bAcceptsLights = false`, `WarmupTime = 0.0`, resets particles/audio when `!IsTemplate()`, and skips activate/init/reattach.
    - Implemented `ParticleSystemComponent.ActivateSystem` with `Template == None` (`Setup::activate_with_opt`): skips template-only delay/audio reads, clears `AccumTickTime` when attached, and handles `force_lowest` and automatic LOD at level `0`.
    - Reclassified `PHYSX` (`PHYSX_LAYER`), `FLAGS` (`HARNESS_LAYER`), `REATTACH_OWNER`/`REATTACH_SCENE`/`C2`/`D` (`SCENE_RENDER_LAYER`), and residency guards (`DEFS_LAYER`) to `NotYet::layer_absent`.
  - `crates/ow-inventory/src/attach_mesh/pickup_particles.rs` (5 sites):
    - Replaced `PARTICLES_REMOVAL` (`PickupParticles == None`) with `Plan::Remove` (`DestroyPickupParticles`: detaches `PickupParticleComponent` from `pickup.Components`, clears `bAttached`, `Owner`, `PickupParticleComponent`, and forgets it from `SceneLayer`).
    - Replaced `RARITY_Rainbow` (`A`) `NotRead` with read-only `GD_AnemonePackageDef.ItemSetDef_Anemone` lookup: uses `RainbowRarityLocatorStickOverride` when preloaded and non-null, falls back to `this.PickupParticles` when override is null or the DLC package is absent, and refuses `LayerAbsent(DEFS_LAYER)` when the DLC package is present on disk but not preloaded.
    - Reclassified `UNLOADED_DEFINITION` and `B` (`DEFS_LAYER`), and `G` (`HARNESS_LAYER`), to `NotYet::layer_absent`.
  - `crates/ow-inventory/src/attach_mesh/pickup_rb.rs` (4 sites):
    - Replaced `NO_ASSET` with the at-rest `InitializeRBPhysics` path (`AT_REST_NO_ASSET` logged, skips `PhysicsWeight`/`PhysicsAsset`/`bHasPhysicsAssetInstance`, and executes all remaining pickup rigid-body writes).
    - Reclassified `REATTACH_OWNER`/`REATTACH_SCENE` (`SCENE_RENDER_LAYER`) and `UNLOADED_DEFINITION` (`DEFS_LAYER`) to `NotYet::layer_absent`.
  - `crates/ow-inventory/src/attach_mesh/psc_color.rs` (1 site): reclassified `NOT_LOADED` to `NotYet::layer_absent(..., DEFS_LAYER)`.
  - `crates/ow-inventory/src/equip/particle_effect.rs` (6 sites): reclassified `COLLECTION_NOT_LOADED`, `EVALUATOR_NOT_LOADED`, `EVALUATOR_CHILDREN_NOT_PROVEN`, and `EVALUATOR_CODE_NOT_LOADED` to `NotYet::layer_absent(..., DEFS_LAYER)`.

### Verification

- Synthetic unit tests only (`cargo test --workspace --no-fail-fast`, `cargo build --workspace` with 0 warnings, `python tests/crate_edges_test.py`, `python tools/decisions_index.py --check --baseline origin/main`, `python -I -S tools/leak_gate.py --range origin/main..HEAD`).
- Added targeted synthetic tests covering `HideBoneByName` visibility rebuild / `SpaceBases` scale zeroing / physics preflight, `AttachComponent` detach-before-attach, `StopAudio` `SourceComponent` + `AkPlayingId` matrix, `SetTemplate(None)`, `ActivateSystem` with `Template == None`, `DestroyPickupParticles`, `RARITY_Rainbow` DLC present/unloaded/override/fallback, `InitializePickupForRBPhysics` at-rest without `PhysicsAsset`, and `FindAnimNode` / `FindSkelControl` direct and cycle-guarded `GetNodes` walks.
- All rules remain **UNVERIFIED** in the running game until confirmed via `bl-sdk`.
