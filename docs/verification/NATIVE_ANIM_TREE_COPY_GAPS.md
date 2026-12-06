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
`local/analysis/anim_tree_copy_gaps/`. This record is written strictly in our own words: no raw listings,
pseudo-code, addresses, offsets, bit positions, storage widths, or listing structure appear here. **Every rule in this
document is `UNVERIFIED` in the running game.**

**Builds on:**
- `docs/verification/NATIVE_COPY_ANIM_TREE.md` (original copy and initialisation trace on Maya's tree),
- `docs/verification/NATIVE_ANIM_NODE_INIT.md` (aim-offset fix-up and per-node initialisations),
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

- **Inputs:** a duplicated `AnimNode` instance, its corresponding template node, and the template-to-copy map built
  during `Engine.AnimTree.CopyAnimTree` (across all 59 `Engine.AnimNode` subclasses: 58 native classes plus 1
  script-only class `WillowGame.WillowAnimNode_Audio`).
- **Observable results by class family (only three implementations exist across all 59 classes):**
  - **Empty no-op (54 classes):** `Engine.AnimNode`, `Engine.AnimNodeBlendBase`, `Engine.AnimNodeSequence`,
    `Engine.AnimNodeSlot`, `GearboxFramework.AnimNodeSpecialMoveBlend`, script-only `WillowGame.WillowAnimNode_Audio`,
    and every other `AnimNode` subclass except the five classes below — zero reads, zero writes.
  - **Aim-offset fix-up (3 classes):** `Engine.AnimNodeAimOffset`, `WillowGame.WillowAnimNodeAimOffset`, and
    **`WillowGame.WillowAnimNodeAimOffset_BoundaryTurret`** *(newly identified; shares the identical behavior)*.
    Unchanged from `NATIVE_ANIM_NODE_INIT.md` section 1: when the copy's `Outer` differs from its template node's
    `Outer`, sets `TemplateNode` to the template node (checked cast to `AnimNodeAimOffset`) and empties the copy's
    `Profiles` array.
  - **Animation-tree fix-up (2 classes):** `Engine.AnimTree` and `WillowGame.WillowAnimTree`:
    - For each entry in `AnimGroups`: clears `SynchMaster` and `NotifyMaster` to `None` and empties `SeqNodes`.
    - When `bRebuildAnimTickArray` is false on the copy: rebuilds the copy's `AnimTickArray` from the template tree's
      `AnimTickArray`, remapping each entry through the node map (including root template -> copied root).
    - When `bRebuildAnimTickArray` is true on the copy: empties the copy's `AnimTickArray`.
    - Copies `bParentNodeArrayBuilt` from the template tree onto the copy.
- **Side effects and observable ordering constraints:** `PostAnimNodeInstance` runs after all gathered nodes are
  duplicated and their `ParentNodes` rebuilt, running on child copies first and on the copied root tree last.

**ParityMode Off contract:**
- Add `WillowGame.WillowAnimNodeAimOffset_BoundaryTurret` to `AIM_OFFSET_CLASSES` (now 3 classes).
- Remove the `CHECKED` whitelist `NotRead` refusal for all other `Engine.AnimNode` subclasses: every other `AnimNode`
  subclass has an exact no-op link fix-up.
- When `bRebuildAnimTickArray` is set on the copy, empty the copy's cached `AnimTickArray` during step 5 of `copy`
  and copy `bParentNodeArrayBuilt` from the template tree (as documented above).

---

## 2. `RootMorphNodes`: complete 7-class `MorphNodeBase` gather, copy, and init (`UNVERIFIED`)

An exhaustive census of all nine cooked code packages found exactly **7** `Engine.MorphNodeBase` classes (all in
`Engine.upk`):
- Leaf pose classes (3): `Engine.MorphNodeBase`, `Engine.MorphNodePose`, `Engine.MorphNodeMultiPose`.
- Weight/branch classes (4): `Engine.MorphNodeWeightBase`, `Engine.MorphNodeWeight`,
  `Engine.MorphNodeWeightByBoneAngle`, `Engine.MorphNodeWeightByBoneRotation`.

- **Inputs:** template `AnimTree.RootMorphNodes`, each morph node's `NodeConns[*].ChildNodes` (on
  `MorphNodeWeightBase` subclasses), `MorphName` / `MorphNames` (on `MorphNodePose` / `MorphNodeMultiPose`), and the
  owning `SkeletalMeshComponent` (`MorphSets`).
- **Observable results:**
  - **Gather (`AnimTree.GetMorphNodes` / `MorphNodeBase.GetNodes`):** starts from an empty list and visits
    `tree.RootMorphNodes` in index order. Each leaf class (`MorphNodeBase`, `MorphNodePose`, `MorphNodeMultiPose`)
    appends itself only if not already present (cycle-safe unique insertion); each `MorphNodeWeightBase` subclass
    appends itself uniquely and then visits every non-`None` element of `NodeConns[*].ChildNodes` in index order.
  - **Copy and link rewiring (`CopyMorphNodes`):** duplicates every gathered template morph node with `Outer` set to the
    copied root tree (preserving the port's existing outer convention from `NATIVE_COPY_ANIM_TREE.md`), resets each
    copy's archetype pointer to its class default object (zero reflected property writes), remaps every non-`None`
    `NodeConns[*].ChildNodes[*]` on copied `MorphNodeWeightBase` nodes and every non-`None` `RootMorphNodes[*]` on the
    copied root tree through the template-to-copy map. `PostMorphNodeInstance` is an empty no-op on all 7 classes.
  - **Initialisation (`AnimTree.InitMorphNodes`):** gathers morph nodes in `GetMorphNodes` order and initializes each
    non-`None` node with `SkelComp`:
    - `MorphNodeBase` and all four `MorphNodeWeightBase` classes: sets `SkelComponent = SkelComp`.
    - `MorphNodePose`: sets `SkelComponent = SkelComp` and `Target = None`, then resolves `Target` via
      `SkelComp.FindMorphTarget(MorphName)` when both `MorphName` and `SkelComp` are non-`None`.
    - `MorphNodeMultiPose`: sets `SkelComponent = SkelComp`; when `SkelComp` is non-`None` and `MorphNames` is
      non-empty, replaces `Targets` with a list of length `MorphNames.len()` where `Targets[i]` is `None` when
      `MorphNames[i]` is `None`, else `SkelComp.FindMorphTarget(MorphNames[i])`.
    - `SkeletalMeshComponent.FindMorphTarget(MorphTargetName)` returns `None` when `MorphTargetName` is `None`, else
      looks up the name in the component's morph-target map built from `MorphSets` (`None` if absent).
- **Side effects and observable ordering constraints:** `InitMorphNodes` runs during `InitAnimTree` after `InitAnim` and
  before per-bone skeletal control array setup; unique-insertion gather guarantees cycles terminate and shared morph
  nodes are duplicated once and shared across all remapped child references.

**ParityMode Off contract:** remove the `RootMorphNodes` `NotRead` refusal. Preflight all gathered morph nodes (keeping
the existing load-free `unloaded` check on every gathered morph node, validating required morph properties, and keeping
load-free checks on any non-empty `MorphSets` entries if `FindMorphTarget` needs to inspect them) before allocating
copies or writing fields, so every refusal remains write-free. Implement morph-node gathering (with cycle-safe unique
insertion), duplication, `NodeConns[i].ChildNodes[j]` and `RootMorphNodes[i]` remapping, and `InitMorphNodes`
(`SkelComponent` on all 7 classes, plus `Target` / `Targets` resolution via `FindMorphTarget` on `MorphNodePose` /
`MorphNodeMultiPose` using the component's `MorphSets` or returning `None` when `MorphSets` is empty).

---

## 3. `ROOT_CHILDREN`: root duplication and `AnimTree` child remapping (`UNVERIFIED`)

Resolves both `ROOT_CHILDREN` and open question 5 of `NATIVE_COPY_ANIM_TREE.md` across both root classes
(`Engine.AnimTree` and `WillowGame.WillowAnimTree`):

- **Inputs:** template `AnimTree` / `WillowAnimTree`, target `Outer`, and `root.Children`.
- **Observable results:**
  - **Root duplication:** both `Engine.AnimTree` and `WillowGame.WillowAnimTree` construct the copied root using their
    own class, the supplied `Outer`, an empty object name, zero flags, and **the template tree itself as the template
    object**, copying all non-transient properties onto the new root (confirming the fit in `NATIVE_COPY_ANIM_TREE.md`
    section 1.2).
  - **Root child remapping:** while `GetNodes` gathers any children reachable from `root.Children` and all copied
    non-root `AnimNodeBlendBase` nodes remap every `Children[i].Anim`, `CopyAnimTree` remaps **only slot 0** of the
    copied root (`root.Children[0].Anim` when `root.Children` is non-empty and non-`None`); any extra `root.Children[1..]`
    slots remain as copied from the template.
- **Side effects and observable ordering constraints:** non-root nodes are duplicated and mapped before `root.Children[0].Anim`
  is remapped through the node map.

**ParityMode Off contract:** remove the `ROOT_CHILDREN` refusal. Keep `copy`'s existing behaviour: copy all root
properties from the template tree, gather all reachable nodes from `root.Children`, duplicate non-root nodes and remap
all of their `Children[i].Anim`, and remap `root.Children[0].Anim` only (leaving any extra `root.Children[1..]` slots
untouched as copied from the template, matching the executable).

---

## 4. `REBUILD`: `bRebuildAnimTickArray` and `AnimNodeSlot` (`UNVERIFIED`)

Identifies the previously unknown class in `NATIVE_COPY_ANIM_TREE.md` section 2 step 1 as **`Engine.AnimNodeSlot`**
(covering `Engine.AnimNodeSlot` and all subclasses: `WillowGame.WillowAnimNodeSlot`,
`GearboxFramework.AnimNodeSpecialMoveBlend`, and `WillowGame.WillowAnimNode_WeaponRecoil`).

- **Inputs:** `SkeletalMeshComponent.Animations` (an `AnimTree`) with `tree.bRebuildAnimTickArray == true`.
- **Observable results:**
  - Gathers all reachable nodes from `Animations` via a fresh depth-first gather (`GetNodesIncludingAllDisabled`,
    bypassing any cached `AnimTickArray`).
  - On every gathered `Engine.AnimNodeSlot` (or subclass), clears every child slot from index `1` onward
    (`Children[1..].Anim = None`) while leaving slot `0` untouched.
  - Clears `tree.bRebuildAnimTickArray = false`.
  - Forces both a `ParentNodes` rebuild (section 5) and a fresh `AnimTickArray` build (bypassing cached-tick reuse).
- **Side effects and observable ordering constraints:** slot clearing runs at the start of `InitAnimTree` before
  `ParentNodes` and `AnimTickArray` are rebuilt, so cleared slots are excluded from the resulting parent and tick lists.

**ParityMode Off contract:** remove the `REBUILD` refusal. During `InitAnimTree` (and reflected in the preflight's
planned graph before `tick_order` / `anim_node_init::plan`, so any refusal stays write-free): when
`bRebuildAnimTickArray` is true on the tree, clear `Children[1..].Anim` to `None` on every `Engine.AnimNodeSlot` (and
subclass) reached from the tree, set `tree.bRebuildAnimTickArray` to `false`, and run the parent-node rebuild
(section 5) followed by a fresh tick-list build. Also remember that during `copy`, `AnimTree`'s fix-up empties the
copy's cached `AnimTickArray` when `bRebuildAnimTickArray` is true (section 1).

---

## 5. `PARENTS`: rebuilding `ParentNodes` (`UNVERIFIED`)

- **Inputs:** `SkeletalMeshComponent.Animations` (when `tree.bParentNodeArrayBuilt` is false, a section-4 rebuild ran,
  or `Animations` is not an `AnimTree`) and all reachable `AnimNode` children across all 59 `Engine.AnimNode` classes.
- **Observable results (only two `BuildParentNodesArray` implementations exist across all 59 classes):**
  - **Non-blend nodes (6 classes:** `Engine.AnimNode`, `Engine.AnimNodeSequence`, `Engine.AnimNodeSequenceBlendBase`,
    `Engine.AnimNodeSequenceBlendByAim`, `WillowGame.WillowAnimNodeSequence`,
    `WillowGame.WillowAnimNodeSequenceAdditiveBlend`): stamps `SearchTag` with the current search counter and empties
    `ParentNodes`.
  - **Blend nodes (`Engine.AnimNodeBlendBase` and all 52 native + 1 script-only blend subclasses = 53 classes):** stamps
    `SearchTag` with the current search counter, empties `ParentNodes`, and traverses `Children` in slot order: for each
    non-`None` child animation node, recurses into `BuildParentNodesArray()` if that child does not yet hold the current
    search counter, and appends the parent to the child's `ParentNodes` only if not already present.
  - When `Animations` is an `AnimTree`, sets `tree.bParentNodeArrayBuilt = true`.
- **Side effects and observable ordering constraints:** stamping `SearchTag` before recursing guarantees cycles terminate
  and each reachable node's `ParentNodes` is emptied once before any parent appends itself; parent rebuild runs before
  `AnimTickArray` construction.

**ParityMode Off contract:** remove the `PARENTS` refusal. Whenever `bParentNodeArrayBuilt` is false or a rebuild ran in
section 4, rebuild `ParentNodes` on every reachable node using the depth-first rule above (both in the preflight's
planned view so `tick_order` uses the rebuilt parent lists, and in `initialise` before `build_tick_list`), and set
`tree.bParentNodeArrayBuilt` to `true`.

---

## 6. `TAG_COLLISION` and the post-construction call (`UNVERIFIED`)

Settles both `TAG_COLLISION` and the two unread helper calls in `NATIVE_COPY_ANIM_TREE.md`:

- **Inputs:** template `AnimNode`s (whose `NodeTickTag` and related runtime tags carry the `Transient` property flag in
  cooked `Engine.upk`, loading as `0`), `SkeletalMeshComponent.TickTag`, and `ParentNodes` / `Children` links.
- **Observable results:**
  - **`NodeTickTag` during copy and tick-list build:** copying a template node preserves `TemplateNode`'s copied fields
    without resetting `NodeTickTag`. When `InitAnimTree` builds `AnimTickArray` fresh, it increments `component.TickTag`
    once (no retry or collision check), stamps the root (`TickArrayIndex = 0`, `SkelComponent = component`,
    `NodeTickTag = component.TickTag`), and runs `BuildAnimTickArray` (no-op on non-blend nodes; on all 53 blend classes,
    skips any child whose `NodeTickTag == component.TickTag`, and for every other non-`None` child sets
    `SkelComponent = component`, checks whether all `child.ParentNodes` have `NodeTickTag == component.TickTag`, and if
    so appends `child` to `AnimTickArray`, stamps `TickArrayIndex` and `NodeTickTag = component.TickTag`, and recurses).
    A pre-tagged node whose `NodeTickTag` already equals `component.TickTag` is therefore silently treated as already
    tagged (omitted from `AnimTickArray` and treated as satisfied in `ParentNodes`), never an error.
  - **Post-construction archetype reset:** immediately after duplicating each node, control, or morph node, the copy's
    internal archetype reference is reset to its class default object without copying default properties (zero reflected
    property writes).
  - **Engine-wide duplicating flag:** internal duplication flags set and restored around `CopyAnimTree` construction do
    not alter animation-node field values during normal runtime copying.
- **Side effects and observable ordering constraints:** `component.TickTag` increments once per fresh tick-list build;
  child nodes are visited in ascending `Children` slot order and appended only once all their `ParentNodes` carry the
  new tag.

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

- **Inputs:** receiver `Pawn` (`Pawn.Mesh` and `Mesh.AnimTickArray`) and dynamic classes of each tick-array node.
- **Observable results:** appends every element in `this.Mesh.AnimTickArray` (in ascending index order
  `0 .. Mesh.AnimTickArray.len()`) whose dynamic class is `Engine.AnimNodeSlot` or any subclass (`WillowAnimNodeSlot`,
  `AnimNodeSpecialMoveBlend`, `WillowAnimNode_WeaponRecoil`) to `this.SlotNodes`.
- **Side effects and observable ordering constraints:** reads only `Pawn.Mesh`, `Mesh.AnimTickArray`, and node classes,
  and writes only `Pawn.SlotNodes`; `Pawn.PostInitAnimTree` invokes `ClearAnimNodes()` (`SlotNodes.Length = 0`)
  immediately prior to `CacheAnimNodes()`.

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
