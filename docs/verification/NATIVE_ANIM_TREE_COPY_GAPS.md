# Animation tree copy and initialisation: recorded `NotRead` gaps (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-ANIM-TREE-COPY-GAPS` (decision `2026-12-05-37`).
Analyst only: a different lane implements this contract (clean room).

**Sources:**
- All nine cooked code packages (`Core.upk`, `Engine.upk`, `GameFramework.upk`, `GearboxFramework.upk`, `GFxUI.upk`,
  `IpDrv.upk`, `OnlineSubsystemSteamworks.upk`, `WillowGame.upk`, `AkAudio.upk`), read locally through
  `research/script_disasm.py` and `tools/ghidra/class_layout.py` to enumerate all 59 `Engine.AnimNode` subclasses,
  all 7 `Engine.MorphNodeBase` subclasses, all 5 `PostInitAnimTree` definitions (confirming zero state-scoped
  overrides), and the `Transient` property flags on `Engine.AnimNode`.
- `Borderlands2.exe`, read locally with the project's Ghidra headless tooling (`tools/ghidra/run.ps1`, read-only
  queries under `tools/ue_lock.ps1`) and local executable interface-table inspection across all 59 `AnimNode` and all
  7 `MorphNodeBase` classes.

There is no `bl-sdk` session and no recorded live evidence on these paths. Raw analysis output stays under ignored
`local/analysis/anim_tree_copy_gaps/`. This record is written strictly in our own words: no decompiler listings,
pseudo-code, addresses, offsets, bit positions, storage widths, or listing structure appear here. **Every rule in this
document is `UNVERIFIED` in the running game.**

**Builds on:**
- `docs/verification/NATIVE_COPY_ANIM_TREE.md` (original copy and initialisation trace on Maya's tree),
- `docs/verification/NATIVE_ANIM_NODE_INIT.md` and `docs/verification/NATIVE_ANIM_NODE_INIT_GAPS.md` (aim-offset
  fix-up and all 59 `AnimNode` per-node initialisations),
- `docs/verification/NATIVE_TREE_INIT_OWNER_EVENT.md` (`PostInitAnimTree` owner event and `FindAnimNode` /
  `FindSkelControl` preflight rules).

## 0. Scope: mapping to `crates/ow-world/src/world/anim_tree_copy.rs`

`crates/ow-world/src/world/anim_tree_copy.rs` carries two categories of `NotYet` stops:

1. **Behavioural `NotRead` stops (contracts for all 9 supplied by this record; runtime refusals remain on `main` until
   implemented):**
   - `fix_up` for `AnimNode` subclasses outside the original 18-class Maya whitelist + 2 aim-offset classes
     (section 1);
   - `fix_up` for `RootMorphNodes` (`MorphNodeBase` gather, copy, link rewiring, and `InitMorphNodes`; section 2);
   - `ROOT_CHILDREN`: copying an `AnimTree` root with more than one child slot, plus the root copy virtual itself
     (section 3);
   - `REBUILD`: `bRebuildAnimTickArray` clearing extra child links on the previously unidentified class (section 4);
   - `PARENTS`: rebuilding `ParentNodes` when `bParentNodeArrayBuilt` is clear or after a rebuild (section 5);
   - `TAG_COLLISION`: template nodes whose `NodeTickTag` equals `component.TickTag + 1`, plus the post-construction
     call on copied objects (section 6);
   - `IN_STATE`: `PostInitAnimTree` lookup when the component's owner is currently in a state (section 7.1);
   - `event_override`: complete census of all `PostInitAnimTree` overrides across all nine cooked code packages
     (section 7.2);
   - `OWN_MESH`: `Engine.Pawn.CacheAnimNodes` native when `PostInitAnimTree` runs on the pawn's own `Mesh`
     (section 7.3).
2. **VM loader and binding preconditions (unchanged by this record):**
   - `EVENT_NOT_LOADED` (an owner class whose code is not loaded during read-only method lookup),
   - `cast_undefined` (a cast target class whose layout is not defined at set-up), and
   - the four `NotPorted` checks verifying that `SkeletalMeshComponent.FindAnimNode` and `FindSkelControl` are bound
     to the port's read-only lookups. These are VM loader/binding preconditions rather than unread game behaviour.

---

## 1. `fix_up`: complete 59-class `AnimNode` link fix-up census (`UNVERIFIED`)

In `Engine.AnimTree.CopyAnimTree`, after duplicating all gathered nodes and rebuilding each copied node's `ParentNodes`, the
engine invokes the link fix-up hook (`PostAnimNodeInstance`) on each copied node (and finally on the copied root
tree itself), passing the template node and the template-to-copy map.

Interface-table inspection across all 59 `Engine.AnimNode` subclasses (58 native C++ classes plus 1 script-only class,
`WillowGame.WillowAnimNode_Audio`) confirms that **only three implementations exist in the entire game**:

1. **Empty no-op (54 classes):** `Engine.AnimNode`, `Engine.AnimNodeBlendBase`, `Engine.AnimNodeSequence`,
   `Engine.AnimNodeSlot`, `GearboxFramework.AnimNodeSpecialMoveBlend`, script-only `WillowGame.WillowAnimNode_Audio`,
   and every other `AnimNode` subclass except the five classes listed in items 2 and 3 below. The method returns
   immediately without reading or writing any field.
2. **Aim-offset fix-up (3 classes):**
   - `Engine.AnimNodeAimOffset`
   - `WillowGame.WillowAnimNodeAimOffset`
   - **`WillowGame.WillowAnimNodeAimOffset_BoundaryTurret`** *(newly identified; shares the exact same virtual method)*

   Behaviour (unchanged from `NATIVE_ANIM_NODE_INIT.md` section 1): when the copy's `Outer` differs from its template
   node's `Outer`, sets `TemplateNode` to the template node (checked cast to `AnimNodeAimOffset`) and empties the
   copy's `Profiles` array.
3. **Animation-tree fix-up (2 classes):** `Engine.AnimTree` and `WillowGame.WillowAnimTree` (invoked on the copied
   root after all child nodes are fixed up):
   - For each entry in `AnimGroups`: clears `SynchMaster` and `NotifyMaster` to `None` and empties `SeqNodes`.
   - When `bRebuildAnimTickArray` is false on the copy: rebuilds the copy's `AnimTickArray` from the template tree's
     `AnimTickArray`, remapping each entry through the node map (which includes the root template -> copied root).
   - When `bRebuildAnimTickArray` is true on the copy: empties the copy's `AnimTickArray`.
   - Copies `bParentNodeArrayBuilt` from the template tree onto the copy.

**ParityMode Off contract:**
- Add `WillowGame.WillowAnimNodeAimOffset_BoundaryTurret` to `AIM_OFFSET_CLASSES` (now 3 classes).
- Remove the `CHECKED` whitelist `NotRead` refusal for all other `Engine.AnimNode` subclasses: every other `AnimNode`
  subclass has an exact no-op link fix-up.
- When `bRebuildAnimTickArray` is set on the copy, empty the copy's cached `AnimTickArray` during step 5 of `copy`
  and copy `bParentNodeArrayBuilt` from the template tree (as read above).

---

## 2. `RootMorphNodes`: complete 7-class `MorphNodeBase` gather, copy, and init (`UNVERIFIED`)

An exhaustive census of all nine cooked code packages found exactly **7** `Engine.MorphNodeBase` classes (all in
`Engine.upk`):
- Leaf pose classes (3): `Engine.MorphNodeBase`, `Engine.MorphNodePose`, `Engine.MorphNodeMultiPose`.
- Weight/branch classes (4): `Engine.MorphNodeWeightBase`, `Engine.MorphNodeWeight`,
  `Engine.MorphNodeWeightByBoneAngle`, `Engine.MorphNodeWeightByBoneRotation`.

Every morph-node virtual involved in `CopyAnimTree` and `InitAnimTree` was read across all 7 classes:

1. **Gather (`Engine.AnimTree.GetMorphNodes` -> `Engine.MorphNodeBase.GetNodes`):**
   - Empties the output list, then iterates `tree.RootMorphNodes` in index order; for each non-`None` root morph node,
     calls its virtual `GetNodes(OutNodes)`:
     - On `MorphNodeBase`, `MorphNodePose`, and `MorphNodeMultiPose`: appends `this` to `OutNodes` only if not already
       present (`AddUniqueItem`).
     - On `MorphNodeWeightBase` and its three subclasses (`MorphNodeWeight`, `MorphNodeWeightByBoneAngle`,
       `MorphNodeWeightByBoneRotation`): appends `this` uniquely, then iterates `NodeConns` (array of
       `Engine.MorphNodeWeightBase.MorphNodeConn`) in order, and for each non-`None` element in `conn.ChildNodes`,
       recursively calls `child.GetNodes(OutNodes)`.
2. **Copy and link rewiring (`CopyMorphNodes` inside `CopyAnimTree`):**
   - Duplicates each gathered template morph node with `Outer` set to the copied root tree (note: `CopyAnimNodes`,
     `CopySkelControls`, and `CopyMorphNodes` all pass the newly created root `AnimTree` as the outer; the port's
     existing outer convention on the component/tree is preserved as noted in `NATIVE_COPY_ANIM_TREE.md`) and records
     `template -> copy` in a morph-node map.
   - Resets each copy's archetype pointer to its class default object (same no-op-on-fields post-construction step as
     section 6).
   - For every copied node that is an `Engine.MorphNodeWeightBase` (or subclass): iterates `NodeConns` and for each
     non-`None` entry in `conn.ChildNodes` that exists in the morph-node map, replaces it with its mapped copy.
   - On the copied root `AnimTree`, iterates `RootMorphNodes` in order: for each non-`None` entry, replaces it with
     its mapped copy from the morph-node map.
   - Note: `PostMorphNodeInstance` (the morph link fix-up virtual) is an empty no-op on all 7 `MorphNodeBase` classes.
3. **Initialisation (`Engine.AnimTree.InitMorphNodes` during `InitAnimTree`, after `InitAnim` and before per-bone control
   arrays):**
   - Gathers all morph nodes on the tree via `GetMorphNodes` and calls `InitMorphNode(SkelComp)` on each non-`None`
     node in gather order:
     - On `MorphNodeBase` and all four `MorphNodeWeightBase` classes: sets `SkelComponent` to `SkelComp`.
     - On `MorphNodePose`: sets `SkelComponent` to `SkelComp` and `Target` to `None`; when `MorphName` is non-`None`
       and `SkelComp` is non-`None`, resolves `Target` via `SkelComp.FindMorphTarget(MorphName)`.
     - On `MorphNodeMultiPose`: sets `SkelComponent` to `SkelComp`; when `SkelComp` is non-`None` and `MorphNames` is
       non-empty, empties `Targets`, resizes `Targets` to `MorphNames.len()`, and sets each element `Targets[i]` to
       `None` when `MorphNames[i]` is `None`, else `SkelComp.FindMorphTarget(MorphNames[i])`.
   - `Engine.SkeletalMeshComponent.FindMorphTarget(MorphTargetName)` returns `None` when `MorphTargetName` is `None`, or looks
     up the name in the component's morph-target map (built from `MorphSets`; `None` when no matching morph target is
     registered).

**ParityMode Off contract:** remove the `RootMorphNodes` `NotRead` refusal. Preflight all gathered morph nodes (keeping
the existing load-free `unloaded` check on every gathered morph node, validating required morph properties, and keeping
load-free checks on any non-empty `MorphSets` entries if `FindMorphTarget` needs to inspect them) before allocating
copies or writing fields, so every refusal remains write-free. Implement morph-node gathering (with cycle-safe unique
insertion, matching `AddUniqueItem`), duplication, `NodeConns[i].ChildNodes[j]` and `RootMorphNodes[i]` remapping, and
`InitMorphNodes` (`SkelComponent` on all 7 classes, plus `Target` / `Targets` resolution via `FindMorphTarget` on
`MorphNodePose` / `MorphNodeMultiPose` using the component's `MorphSets` or returning `None` when `MorphSets` is empty).

---

## 3. `ROOT_CHILDREN`: root duplication and `AnimTree` child remapping (`UNVERIFIED`)

Reading `Engine.AnimTree.CopyAnimTree` and both root-duplication overrides (`Engine.AnimTree` and `WillowGame.WillowAnimTree`)
resolves both `ROOT_CHILDREN` and open question 5 of `NATIVE_COPY_ANIM_TREE.md`:

1. **Root duplication hook:** both `Engine.AnimTree` and `WillowGame.WillowAnimTree` construct the new root tree
   using their own class (`AnimTree` or `WillowAnimTree`), the supplied `Outer`, an empty object name, zero flags, and
   **the template tree itself as the template object**. Every non-transient property of the template tree is therefore
   copied onto the new root (confirming the fit in `NATIVE_COPY_ANIM_TREE.md` section 1.2 step 1).
2. **Root child remapping:** in `CopyAnimTree`, after duplicating all gathered non-root nodes and remapping
   `Children[i].Anim` on every copied non-root `AnimNodeBlendBase`, `CopyAnimTree` explicitly checks **only slot 0** of
   the copied root (`root.Children[0].Anim`): if `root.Children` is non-empty and `root.Children[0].Anim != None`, it
   remaps `root.Children[0].Anim` through the node map. It does **not** loop over `root.Children[1..]` (because UE3
   `AnimTree` roots are authored with a single root pose slot, though `GetNodes` gathers any children present in
   `Children`).

**ParityMode Off contract:** remove the `ROOT_CHILDREN` refusal. Keep `copy`'s existing behaviour: copy all root
properties from the template tree, gather all reachable nodes from `root.Children`, duplicate non-root nodes and remap
all of their `Children[i].Anim`, and remap `root.Children[0].Anim` only (leaving any extra `root.Children[1..]` slots
untouched as copied from the template, matching the executable).

---

## 4. `REBUILD`: `bRebuildAnimTickArray` and `AnimNodeSlot` (`UNVERIFIED`)

Reading `Engine.SkeletalMeshComponent.InitAnimTree` identifies the previously unknown class in `NATIVE_COPY_ANIM_TREE.md`
section 2 step 1: it is **`Engine.AnimNodeSlot`** (matching `Engine.AnimNodeSlot` and all of its subclasses:
`WillowGame.WillowAnimNodeSlot`, `GearboxFramework.AnimNodeSpecialMoveBlend`, and
`WillowGame.WillowAnimNode_WeaponRecoil`).

When `Animations` is an `AnimTree` and `tree.bRebuildAnimTickArray` is true at the start of `InitAnimTree`, the native
performs a fresh depth-first gather from `Animations` via `GetNodesIncludingAllDisabled` (bypassing any cached
`AnimTickArray`), clears every child slot from index `1` onward (`Children[1..].Anim`) to `None` on every gathered
`Engine.AnimNodeSlot` or subclass while leaving slot `0` untouched, clears `tree.bRebuildAnimTickArray` to `false`, and
forces both the parent-node rebuild (section 5) and a fresh `AnimTickArray` build (bypassing cached-tick reuse even if
enabled).

**ParityMode Off contract:** remove the `REBUILD` refusal. During `InitAnimTree` (and reflected in the preflight's
planned graph before `tick_order` / `anim_node_init::plan`, so any refusal stays write-free): when
`bRebuildAnimTickArray` is true on the tree, clear `Children[1..].Anim` to `None` on every `Engine.AnimNodeSlot` (and
subclass) reached from the tree, set `tree.bRebuildAnimTickArray` to `false`, and run the parent-node rebuild
(section 5) followed by a fresh tick-list build. Also remember that during `copy`, `AnimTree`'s fix-up empties the
copy's cached `AnimTickArray` when `bRebuildAnimTickArray` is true (section 1).

---

## 5. `PARENTS`: rebuilding `ParentNodes` (`UNVERIFIED`)

In `Engine.SkeletalMeshComponent.InitAnimTree`, when `tree.bParentNodeArrayBuilt` is false **or** a rebuild ran in section 4
(or when `Animations` is not an `AnimTree`), the engine increments its global search counter, invokes the virtual
`BuildParentNodesArray()` on `Animations`, and sets `tree.bParentNodeArrayBuilt` to `true` when `Animations` is an
`AnimTree`.

Interface-table inspection across all 59 `Engine.AnimNode` subclasses confirms **only two implementations exist**:

- **Non-blend nodes (6 classes:** `Engine.AnimNode`, `Engine.AnimNodeSequence`, `Engine.AnimNodeSequenceBlendBase`,
  `Engine.AnimNodeSequenceBlendByAim`, `WillowGame.WillowAnimNodeSequence`,
  `WillowGame.WillowAnimNodeSequenceAdditiveBlend`): stamps `SearchTag` with the current search counter and empties
  `ParentNodes`.
- **Blend nodes (`Engine.AnimNodeBlendBase` and all 52 native + 1 script-only blend subclasses = 53 classes):** stamps
  `SearchTag` with the current search counter, empties `ParentNodes`, and then traverses `Children` in slot order: for
  each non-`None` child animation node, recursively calls `BuildParentNodesArray()` if that child has not yet been
  stamped with the current search counter, and appends the parent to the child's `ParentNodes` only if not already
  present (`AddUniqueItem`).

Because `SearchTag` is updated before recursing, cycles terminate cleanly and every reachable node's `ParentNodes` is
emptied exactly once before its parents append themselves.

**ParityMode Off contract:** remove the `PARENTS` refusal. Whenever `bParentNodeArrayBuilt` is false or a rebuild ran in
section 4, rebuild `ParentNodes` on every reachable node using the exact depth-first rule above (both in the
preflight's planned view so `tick_order` uses the rebuilt parent lists, and in `initialise` before `build_tick_list`),
and set `tree.bParentNodeArrayBuilt` to `true`.

---

## 6. `TAG_COLLISION` and the post-construction call (`UNVERIFIED`)

Reading object allocation and property initialization, `CopyAnimNodes`, `InitAnimTree`, and
`Engine.AnimNodeBlendBase.BuildAnimTickArray` settles both `TAG_COLLISION` and the two unread helper calls in
`NATIVE_COPY_ANIM_TREE.md`:

1. **How `NodeTickTag` behaves in the executable:**
   - In cooked `Engine.upk`, `AnimNode.NodeTickTag` (along with `NodeInitTag`, `NodeCachedAtomsTag`, `SearchTag`,
     `bRelevant`, `bJustBecameRelevant`, `bDisableCaching`, `CachedBoneAtoms`, `CachedNumDesiredBones`,
     `CachedRootMotionDelta`, `bCachedHasRootMotion`, `CachedCurveKeys`, and `AnimObject.SkelComponent`) carries the
     `Transient` property flag, so cooked template packages always load with `NodeTickTag == 0`.
   - When `CopyAnimNodes` constructs each copy from `TemplateNode` (using its class, the supplied `Outer`, an empty
     name, zero flags, and `TemplateNode` as the template), property initialization copies the raw property block from
     `TemplateNode` directly (without clearing `NodeTickTag` when not constructing an archetype).
   - During `InitAnimTree`, when building `AnimTickArray` fresh, the engine increments `component.TickTag` by 1
     (once — no retry or collision check), sets `root.TickArrayIndex` to `0`, `root.SkelComponent` to `component`, and
     `root.NodeTickTag` to `component.TickTag`, and calls `root.BuildAnimTickArray(component.AnimTickArray)`.
   - `Engine.AnimNodeBlendBase.BuildAnimTickArray` (shared by all 53 blend classes; non-blend classes are no-ops) visits
     `Children` in order and skips any child whose `NodeTickTag` already equals `component.TickTag`. For every other
     non-`None` child, it sets `child.SkelComponent` to `component`, checks whether every entry in `child.ParentNodes`
     has `NodeTickTag == component.TickTag`, and when all parents are tagged appends `child` to `AnimTickArray`, sets
     `child.TickArrayIndex` and `child.NodeTickTag` to `component.TickTag`, and recurses.
   - Therefore, the executable has **no** separate tag-avoidance step: on cooked templates `NodeTickTag` is `0` while
     `component.TickTag + 1 >= 1`, and if any node's `NodeTickTag` already equals `component.TickTag`, the executable
     simply treats it as already tagged (skipped from `AnimTickArray` and treated as ready in `ParentNodes`).
2. **Post-construction call on every copied node, control, and morph node:** immediately after constructing each copy,
   `CopyAnimNodes`, `CopySkelControls`, and `CopyMorphNodes` reset the new instance's archetype reference to its class
   default object (without copying default properties). That call updates only the internal archetype reference
   (preventing the runtime copy from retaining an archetype reference to the template object) and modifies zero reflected
   properties.
3. **Engine-wide duplicating flag:** `CopyAnimTree` and its three `Copy*` helpers set and restore internal engine
   duplication flags around object construction; property initialization does not alter animation-node field values
   under those flags during normal runtime copying.

**ParityMode Off contract:** remove the `TAG_COLLISION` refusal. Update `tick_order` in `anim_tree_copy.rs` to match
`build_tick_list` (and the binary): initialize `listed` with `root` plus any node in `tree` whose `NodeTickTag`
already equals `next_tag` (so pre-tagged nodes are skipped from `order` and satisfy `ParentNodes` readiness, matching
`build_tick_list` identically).

---

## 7. `owner_event`: `PostInitAnimTree` state lookup, complete override census, and `Pawn.CacheAnimNodes` (`UNVERIFIED`)

### 7.1 `IN_STATE`: owner in a state

An exhaustive scan of all nine cooked code packages confirmed that **zero** classes define a state-scoped
`PostInitAnimTree` function inside any state. Under UnrealScript's event lookup rules, dispatching `PostInitAnimTree`
on an actor currently in a state searches the active state chain (finding no state-level override) and falls back to
the class-level `PostInitAnimTree`.

**ParityMode Off contract:** remove the `IN_STATE` refusal whenever the owner's active state chain contains no
state-scoped `PostInitAnimTree` override (check the state chain read-only if loaded; on all cooked BL2 classes none
exists, so method lookup resolves directly to the class-level `PostInitAnimTree`).

### 7.2 `event_override`: complete census of all 5 `PostInitAnimTree` overrides

Across all nine cooked code packages, exactly **five** `PostInitAnimTree` functions exist:

| Function | Exact behaviour (from cooked `Engine.upk` / `WillowGame.upk`) |
|---|---|
| `Engine.Actor.PostInitAnimTree(SkelComp)` | Already read (`NATIVE_TREE_INIT_OWNER_EVENT.md`): empty event body. |
| `Engine.Pawn.PostInitAnimTree(SkelComp)` | Already read: calls `Actor.PostInitAnimTree(SkelComp)`; if `SkelComp == Mesh`, calls virtual `ClearAnimNodes()` (`SlotNodes.Length = 0`) and native `Pawn.CacheAnimNodes()` (section 7.3). |
| `WillowGame.WillowPlayerPawn.PostInitAnimTree(SkelComp)` | Already read: calls `Pawn.PostInitAnimTree(SkelComp)`, then caches `ArmBoneBlend`, `AimOffset` (via `BodyClass.AimOffsetNodeName`), and `LeftHandIK` via `FindAnimNode` / `FindSkelControl`. |
| **`Engine.SkeletalMeshActorMAT.PostInitAnimTree(SkelComp)`** | Calls `Actor.PostInitAnimTree(SkelComp)`, then virtual `ClearAnimNodes()` (`SlotNodes.Length = 0`), then virtual `CacheAnimNodes()`, which iterates `foreach SkeletalMeshComponent.AllAnimNodes(class'AnimNodeSlot', SlotNode)` and appends each matched `AnimNodeSlot` to `SkeletalMeshActorMAT.SlotNodes`. Pure UnrealScript (requires `SkeletalMeshComponent.AllAnimNodes` iterator when executed). |
| **`Engine.SVehicle.PostInitAnimTree(SkelComp)`** | Calls `Pawn.PostInitAnimTree(SkelComp)`; if `SkelComp == Mesh`, loops `i` over `0 .. Wheels.Length`, writing `Wheels[i].WheelControl = SkelControlWheel(Mesh.FindSkelControl(Wheels[i].SkelControlName))`. Pure UnrealScript (uses already-bound `FindSkelControl` plus cast to `Engine.SkelControlWheel`). |

No other class in any of the nine cooked code packages overrides `PostInitAnimTree`.

**ParityMode Off contract:**
- Extend `READ_EVENTS` in `anim_tree_copy.rs` with `Engine.SkeletalMeshActorMAT.PostInitAnimTree` and
  `Engine.SVehicle.PostInitAnimTree` (all checks below run during `anim_tree_copy`'s preflight before any copy or
  initialisation writes occur, keeping every refusal write-free):
  - For `Engine.SVehicle.PostInitAnimTree`: run `Pawn.PostInitAnimTree`'s preflight checks, and when the owner is an
    instance whose `Mesh` equals the component, validate `Wheels` (each `SVehicleWheel` resident with `SkelControlName`
    and `WheelControl`), `SkeletalMeshComponent.FindSkelControl` bound to the port's lookup, and
    `Engine.SkelControlWheel` defined for the cast check.
  - For `Engine.SkeletalMeshActorMAT.PostInitAnimTree`: validate `SkeletalMeshComponent` and `SlotNodes` on the actor,
    and check whether `SkeletalMeshComponent.AllAnimNodes` is bound in Off (refuse `NotPorted` if unbound until the
    iterator is bound).

### 7.3 `OWN_MESH`: `Engine.Pawn.CacheAnimNodes` native

Reading `Engine.Pawn.CacheAnimNodes` settles `OWN_MESH`:

- **Exact behaviour:** iterates `this.Mesh.AnimTickArray` in index order (`0 .. Mesh.AnimTickArray.len()`). For every
  element whose dynamic class is `Engine.AnimNodeSlot` or any subclass (`WillowAnimNodeSlot`,
  `AnimNodeSpecialMoveBlend`, `WillowAnimNode_WeaponRecoil`), appends that node reference to `this.SlotNodes` (note:
  `Pawn.PostInitAnimTree` calls `ClearAnimNodes()`, which sets `SlotNodes.Length = 0`, immediately before calling
  `CacheAnimNodes()`).
- It reads only `Pawn.Mesh`, `Mesh.AnimTickArray`, and each node's class; it writes only `Pawn.SlotNodes`.

**ParityMode Off contract:**
- Bind `Engine.Pawn.CacheAnimNodes` in `ParityMode::Off` to iterate `self.Mesh.AnimTickArray` (when `self.Mesh` is
  non-`None`) and append every element satisfying `is_child_of(class, Engine.AnimNodeSlot)` to `self.SlotNodes`.
- Remove the `OWN_MESH` refusal from `owner_event` in `anim_tree_copy.rs` (replacing it with a `NotPorted` check if
  `Engine.Pawn.CacheAnimNodes` is not bound, and verifying `Pawn.SlotNodes` and `Engine.AnimNodeSlot` are declared /
  defined in the preflight).

---

## 8. Synthetic test plan for the implementer

All tests use invented synthetic classes and objects (no game assets):

1. **`fix_up` (all 59 classes):**
   - Synthetic `WillowGame.WillowAnimNodeAimOffset_BoundaryTurret` receives `TemplateNode = source` and empty
     `Profiles` when outers differ.
   - Synthetic `AnimNode` subclasses outside the old 18-class list (e.g., `WillowAnimNodeBlendSwitch`,
     `WillowAnimNode_Simple`, `AnimNodeCrossfader`) copy cleanly with no `NotRead`.
2. **Morph nodes (`RootMorphNodes`):**
   - Tree with a `MorphNodeWeight` root whose `NodeConns[0].ChildNodes` points to a shared `MorphNodePose` and a
     `MorphNodeMultiPose`: all morph nodes are gathered uniquely, duplicated, `NodeConns[0].ChildNodes` and
     `RootMorphNodes` are remapped to the copies, and `InitMorphNodes` writes `SkelComponent` on every copy and
     resolves `Target` / `Targets` (or `None` when no matching morph target exists).
3. **`ROOT_CHILDREN`:**
   - Root `AnimTree` with 2 child slots copies cleanly, remaps `root.Children[0].Anim`, and leaves `root.Children[1]`
     as copied without refusing.
4. **`REBUILD` (`bRebuildAnimTickArray = true`):**
   - Tree containing an `AnimNodeSlot` (and an `AnimNodeSpecialMoveBlend`) with 3 child slots clears
     `Children[1].Anim` and `Children[2].Anim` to `None`, keeps `Children[0].Anim`, clears `bRebuildAnimTickArray` to
     `false`, rebuilds `ParentNodes`, and builds a fresh `AnimTickArray`.
5. **`PARENTS` (`bParentNodeArrayBuilt = false`):**
   - Tree whose template nodes have empty `ParentNodes` and `bParentNodeArrayBuilt = false` rebuilds `ParentNodes`
     uniquely (including a diamond node with two parents), sets `bParentNodeArrayBuilt = true`, and builds the correct
     topological `AnimTickArray`.
6. **`TAG_COLLISION`:**
   - Synthetic template node whose `NodeTickTag` already equals `component.TickTag + 1` does not refuse; `tick_order`
     and `build_tick_list` both skip it as already tagged and still list its ready children consistently.
7. **`owner_event` (`IN_STATE`, `OWN_MESH`, `SVehicle`, `SkeletalMeshActorMAT`):**
   - Owner in a synthetic state with no state-scoped `PostInitAnimTree` resolves and runs the class-level
     `PostInitAnimTree`.
   - `Pawn.PostInitAnimTree` on `owner.Mesh` runs `ClearAnimNodes` + `CacheAnimNodes`, populating `owner.SlotNodes`
     with every `AnimNodeSlot` / `AnimNodeSpecialMoveBlend` in `Mesh.AnimTickArray` in tick order.
   - `SVehicle.PostInitAnimTree` on `owner.Mesh` binds `Wheels[i].WheelControl` via `FindSkelControl`.

---

## 9. Live checks that would confirm these rules (`bl-sdk`, none run)

No real-game session was granted or run. If a future session is scheduled:
1. On Maya (and an NPC with `AnimNodeSpecialMoveBlend` slots) after spawn, inspect `Pawn.SlotNodes` vs
   `Mesh.AnimTickArray` to confirm `Pawn.CacheAnimNodes` populates `SlotNodes` in tick order.
2. On a spawned vehicle (`SVehicle` / `WillowVehicle`) after spawn, inspect `Wheels[i].WheelControl` to confirm
   `SVehicle.PostInitAnimTree` binds each wheel's `SkelControlWheel`.
3. On a turret using `WillowAnimNodeAimOffset_BoundaryTurret`, inspect `TemplateNode` and `Profiles` after spawn to
   confirm it runs the same aim-offset fix-up as `WillowAnimNodeAimOffset`.
4. On any mesh with `RootMorphNodes` (e.g., facial morph targets), inspect copied `MorphNodePose.Target` and
   `MorphNodeWeightBase.NodeConns` after `InitAnimTree`.
