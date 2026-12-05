## 2026-12-05: Native contracts for recorded animation tree copy and initialisation `NotRead` gaps

AI-assisted (Antigravity). Clean-room native analysis (`ANALYST-ANIM-TREE-COPY-GAPS`) supplying behavioural contracts
for a follow-up implementation lane to address the nine recorded behavioural `NotRead` stops in
`crates/ow-world/src/world/anim_tree_copy.rs` via `docs/verification/NATIVE_ANIM_TREE_COPY_GAPS.md`. No runtime code
changed in this branch (runtime refusals remain on `main` until implemented); implementation belongs to a separate
clean-room lane.

### Context

`docs/verification/NATIVE_COPY_ANIM_TREE.md` and `docs/verification/NATIVE_TREE_INIT_OWNER_EVENT.md` covered the
fresh-copy and owner-event path needed for Maya's `AnimTree_Player`, leaving nine behavioural `NotRead` stops in
`crates/ow-world/src/world/anim_tree_copy.rs`: link fix-ups outside Maya's 18-class whitelist, morph nodes
(`RootMorphNodes`), multi-child roots (`ROOT_CHILDREN`), `bRebuildAnimTickArray` (`REBUILD`), unset
`bParentNodeArrayBuilt` (`PARENTS`), `NodeTickTag` collision (`TAG_COLLISION`), owners in a state (`IN_STATE`),
`PostInitAnimTree` overrides outside `Actor`/`Pawn`/`WillowPlayerPawn`, and `Pawn.CacheAnimNodes` (`OWN_MESH`).

### Decision

Adopt the own-words `ParityMode::Off` specification in `docs/verification/NATIVE_ANIM_TREE_COPY_GAPS.md` for a
follow-up implementation lane to address the nine recorded behavioural `NotRead` stops:

1. **`fix_up` (all 59 `AnimNode` classes):** only three `PostAnimNodeInstance` implementations exist in
   `Borderlands2.exe`: empty no-op (54 classes), the aim-offset fix-up (3 classes: `Engine.AnimNodeAimOffset`,
   `WillowGame.WillowAnimNodeAimOffset`, and `WillowGame.WillowAnimNodeAimOffset_BoundaryTurret`), and the `AnimTree`
   fix-up (2 classes: `Engine.AnimTree`, `WillowGame.WillowAnimTree`, clearing `AnimGroups` runtime lists, remapping
   or emptying `AnimTickArray` based on `bRebuildAnimTickArray`, and copying `bParentNodeArrayBuilt`).
2. **Morph nodes (`RootMorphNodes`, all 7 `MorphNodeBase` classes):** gather uniquely via `GetNodes` (recursing
   `NodeConns[i].ChildNodes[j]` on `MorphNodeWeightBase` and subclasses), duplicate and rewire `ChildNodes` and
   `RootMorphNodes` (`PostMorphNodeInstance` is an empty no-op on all 7 classes), and run `InitMorphNodes`
   (`SkelComponent` on all 7, plus `FindMorphTarget` on `MorphNodePose` and `MorphNodeMultiPose`).
3. **`ROOT_CHILDREN`:** `AnimTree` and `WillowAnimTree` construct the root copy from `this` as template, and
   `CopyAnimTree` remaps only `root.Children[0].Anim` through the node map.
4. **`REBUILD` (`bRebuildAnimTickArray`):** clears `Children[1..].Anim` to `None` on every gathered `Engine.AnimNodeSlot`
   (or subclass), clears `bRebuildAnimTickArray` to `false`, and forces parent-node rebuild and a fresh tick-list build.
5. **`PARENTS` (unset `bParentNodeArrayBuilt`):** only two `BuildParentNodesArray` implementations exist across all 59
   classes (empty `ParentNodes` on 6 non-blend classes; empty `ParentNodes` + depth-first child recursion + unique
   parent append on all 53 blend classes), then sets `bParentNodeArrayBuilt` to `true`.
6. **`TAG_COLLISION` and post-construction call:** `AnimNode.NodeTickTag` is `Transient` (so cooked templates load as
   `0`); `CopyAnimNodes` copies `TemplateNode` without clearing it (and resets `ObjectArchetype` to the class default
   object with zero field writes), and `InitAnimTree` increments `TickTag` once and runs `BuildAnimTickArray` directly,
   skipping any node whose `NodeTickTag` already equals `TickTag`.
7. **`IN_STATE`, `event_override`, and `OWN_MESH`:** zero state-scoped `PostInitAnimTree` overrides exist across all
   nine cooked packages; only five class-level `PostInitAnimTree` functions exist in total (adding
   `Engine.SkeletalMeshActorMAT` and `Engine.SVehicle`); and `Engine.Pawn.CacheAnimNodes` appends every
   `Engine.AnimNodeSlot` (or subclass) in `Pawn.Mesh.AnimTickArray` to `Pawn.SlotNodes`.

VM loader and binding preconditions (`EVENT_NOT_LOADED`, `cast_undefined`, and `NotPorted` lookup checks) remain
unchanged. Zero Hub rulings are needed.

### Verification status

- **UNVERIFIED in the running game.** Every rule comes from local static analysis of `Borderlands2.exe` and the nine
  cooked code packages; no `bl-sdk` live session was run.
- Documentation-only change verified with `python tools/decisions_index.py --check`, `python -I -S tools/leak_gate.py`,
  and `git diff --check`.
