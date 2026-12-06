## 2026-12-05: Implement the remaining animation tree copy and initialisation gaps in `ParityMode::Off`

AI-assisted (Antigravity). Clean-room Rust implementation (`IMPL-ANIM-TREE-COPY-GAPS`) of the own-words specification
in `docs/verification/NATIVE_ANIM_TREE_COPY_GAPS.md` (PR `#910`, decision `2026-12-05-37`; merge dependency on PR
`#910` for the referenced verification record) closing all nine behavioural `NotRead` stops in
`crates/ow-world/src/world/anim_tree_copy.rs`.

### Context

`crates/ow-world/src/world/anim_tree_copy.rs` previously covered Maya's `AnimTree_Player` fresh-copy path while
refusing nine general animation-tree copy, tick-list, and owner-event paths with `Missing::NotRead`: non-whitelist
`fix_up` classes, morph nodes (`RootMorphNodes`), multi-child roots (`ROOT_CHILDREN`), `bRebuildAnimTickArray`
(`REBUILD`), `!bParentNodeArrayBuilt` (`PARENTS`), `NodeTickTag` collisions (`TAG_COLLISION`), owners in a state
(`IN_STATE`), `PostInitAnimTree` overrides outside `Actor`/`Pawn`/`WillowPlayerPawn`, and `Pawn.CacheAnimNodes` on a
pawn's own mesh (`OWN_MESH`).

### Decision

Implement all nine `ParityMode::Off` paths in `crates/ow-world/src/world/anim_tree_copy.rs` and bind
`Engine.Pawn.CacheAnimNodes()` in `crates/ow-world/src/world.rs` (outside `ParityMode::Reference` only, preserving
existing bindings and adding zero `native_shadows()`):

1. **`fix_up` (all 59 `AnimNode` classes):** retire the 18-class whitelist `NotRead` refusal; add
   `WillowGame.WillowAnimNodeAimOffset_BoundaryTurret` alongside `Engine.AnimNodeAimOffset` and
   `WillowGame.WillowAnimNodeAimOffset` for aim-offset link remapping; empty copied `AnimTickArray` when
   `bRebuildAnimTickArray` is true and copy `bParentNodeArrayBuilt` from the template.
2. **Morph nodes (`RootMorphNodes`, all 7 `MorphNodeBase` classes):** gather morph nodes uniquely in depth-first order
   across `NodeConns[*].ChildNodes` on `Engine.MorphNodeWeightBase` subclasses (with resident/unloaded checks),
   duplicate and remap `ChildNodes` and `RootMorphNodes`, and run `InitMorphNodes` after `InitAnim` and before
   `control_arrays::write_arrays` (setting `SkelComponent` on all 7 classes and resolving `MorphTarget` references by
   object name across `SkeletalMeshComponent.MorphSets[*].Targets` for `Engine.MorphNodePose` and
   `Engine.MorphNodeMultiPose`).
3. **`ROOT_CHILDREN`:** drop the extra-slot refusal on `AnimTree` roots; remap only `Children[0].Anim` through the
   copy map while keeping extra slots as copied and modelling copied vs. external targets identically in preflight and
   `build_tick_list`.
4. **`REBUILD` (`bRebuildAnimTickArray`):** clear `Children[1..].Anim = None` on all gathered `Engine.AnimNodeSlot`
   subclasses, clear `bRebuildAnimTickArray = false`, strip dropped slot sub-steps in preflight, and force parent
   rebuild and a fresh tick-list build.
5. **`PARENTS` (`!bParentNodeArrayBuilt`):** rebuild `ParentNodes` on every copied node in preflight and runtime
   whenever `bRebuildAnimTickArray || !bParentNodeArrayBuilt` (clearing `ParentNodes`, recursing depth-first across
   `Children[*].Anim` on blend nodes, appending unique parents), then set `bParentNodeArrayBuilt = true`.
6. **`TAG_COLLISION`:** drop the `NotRead` refusal; pre-populate the preflight tick-list set with any copied node
   whose `NodeTickTag` already matches `TickTag + 1` so preflight and `build_tick_list` agree identically.
7. **`IN_STATE`:** resolve `PostInitAnimTree` read-only via `ow_vm::states::find_loaded_event` and
   `Vm::find_loaded_method(class, "PostInitAnimTree", state)`, falling back to the class-level method when the state
   has no override and still refusing unread overrides with `event_override`.
8. **`event_override` (`SVehicle` and `SkeletalMeshActorMAT`):** accept all five cooked `PostInitAnimTree` overrides
   (`Actor`, `Pawn`, `WillowPlayerPawn`, `SkeletalMeshActorMAT`, `SVehicle`), preflighting `Wheels`,
   `FindSkelControl`, and `SkelControlWheel` for `SVehicle` and `SkeletalMeshComponent`/`SlotNodes`/`AllAnimNodes`
   iterator binding (`Missing::NotPorted` when unbound) for `SkeletalMeshActorMAT`.
9. **`OWN_MESH` (`Engine.Pawn.CacheAnimNodes`):** register `Engine.Pawn.CacheAnimNodes()` in `ParityMode::Off` only
   (keeping any existing binding), appending every `Engine.AnimNodeSlot` subclass in `Pawn.Mesh.AnimTickArray` to
   `Pawn.SlotNodes`, and preflight `CacheAnimNodes` binding, `SlotNodes`, and `Engine.AnimNodeSlot` class definition
   when `instance && mesh == Some(component)`.

VM loader and binding preconditions (`EVENT_NOT_LOADED`, `cast_undefined`, `event_override`, and `NotPorted`
checks) remain in place, `anim_tree_copy::read` refuses direct or inherited skipped decode properties
(`DefStore::is_skipped_or_inherited`) write-free with `NotYet { NotRead }`, and `CacheAnimNodes` uses
`Vm::is_child_checked`. `ParityMode::Reference` is unchanged.

### Verification status

- **UNVERIFIED in the running game.** All nine paths are implemented from `docs/verification/NATIVE_ANIM_TREE_COPY_GAPS.md`,
  cross-checked for class/property/function names and types against cooked `Engine.upk`, `GearboxFramework.upk`, and
  `WillowGame.upk`, and covered by synthetic unit tests in `crates/ow-world/src/world/anim_tree_copy_tests.rs`. No live
  `bl-sdk` session was run.
