# Per-node animation initialisation: closing the remaining `NotRead` gaps (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-ANIM-NODE-INIT-GAPS` (decision `2026-12-05-35`).
Analyst only: a different lane implements this contract (clean room).

**Sources:**
- All nine cooked code packages (`Core.upk`, `Engine.upk`, `GameFramework.upk`, `GearboxFramework.upk`, `GFxUI.upk`,
  `IpDrv.upk`, `OnlineSubsystemSteamworks.upk`, `WillowGame.upk`, `AkAudio.upk`), read locally through
  `research/script_disasm.py` and `tools/ghidra/class_layout.py` to enumerate all 59 `Engine.AnimNode` subclasses,
  all three `Engine.AnimMetaData` classes, every `OnInit` script event, and all reflected property and struct names.
- `Borderlands2.exe`, read locally with the project's Ghidra headless tooling (`tools/ghidra/run.ps1`, read-only
  queries under `tools/ue_lock.ps1`) and local executable interface-table inspection across all 59 `AnimNode`
  subclasses.

There is no `bl-sdk` session and no recorded live evidence on these paths. Raw analysis output stays under ignored
`local/analysis/anim_init_gaps/`. This record is written strictly in our own words: no raw listings, pseudo-code,
addresses, offsets, bit positions, storage widths, or listing structure appear here. **Every rule in this document is
`UNVERIFIED` in the running game.**

**Builds on:**
- `docs/verification/NATIVE_ANIM_NODE_INIT.md` (initialisation implementations A through H and `AnimNodeSlot`),
- `docs/verification/NATIVE_PER_BONE_WEIGHTS.md` (per-bone weight builders and the `EnsureParentsPresent` pass),
- `docs/verification/NATIVE_UPDATEANIMATIONS_TREE_TICKS.md` section 3 (additive sequence override during initialisation),
- `docs/verification/NATIVE_SPECIALMOVE_OWNER.md` (`AnimNodeSpecialMoveBlend` owner interface check).

## 0. Scope: mapping to `crates/ow-world/src/world/anim_node_init.rs`

`crates/ow-world/src/world/anim_node_init.rs` carries two distinct categories of `NotRead` stops:

1. **Per-node initialisation behavioural stops (contracts for all supplied by this record; runtime refusals remain on
   `main` until implemented):**
   - `ON_INIT`: `AnimNode` `bCallScriptEventOnInit` script event dispatch (section 1);
   - `SEQUENCE_CHANGE`: `AnimNodeSequence` post-change cleanup when `SetAnim(None)` clears a previously non-`None`
     `AnimSeq` (section 2);
   - `CAMERA`: `AnimNodeSequence` stopping an active `ActiveCameraAnimInstance` (section 3);
   - `ADDITIVE_AUTO_NAME_ISSUING` and `ADDITIVE_LINKUP`: `WillowAnimNodeSequenceAdditiveBlend` auto-name path while
     issuing notifies and `AnimSet` mesh link-up indexing on a matched additive sequence (section 4);
   - `set_active_child`: `AnimNodeBlendList` and `AnimNodeSlot` / `AnimNodeSpecialMoveBlend` fallback when non-additive
     child weights sum to at most `1e-5` (section 5);
   - `ENTRY_WEIGHTS`: `AnimNodeSpecialMoveBlend` per-bone weight build for `AnimParameters` entries past index 0 that
     reference a `CustomAnimDef` (section 6);
   - `unknown_class`: complete census of all 59 `Engine.AnimNode` subclasses across the nine cooked code packages,
     covering every class outside the original 17-class Maya table (section 7).
2. **Package/object-loading preconditions (unchanged by this record):**
   - `ADDITIVE_NOT_LOADED` (`AnimSet` or `AnimSequence` export not loaded in memory during additive lookup), and
   - the `OWNER_RECORD` (`NATIVE_SPECIALMOVE_OWNER.md`) class/interface loader guards (`OWNER_INTERFACE_NOT_LOADED`,
     `OWNER_INTERFACE_NO_KEY`, `owner_not_decoded`, `owner_target_missing`, `owner_not_resolved`, and the test-only
     `REFUSED_FOR_TESTS`). These are VM loader state boundaries rather than unread executable behaviour and remain
     loader preconditions.

---

## 1. `ON_INIT`: `bCallScriptEventOnInit` script event (`UNVERIFIED`)

- **Inputs:** receiver `AnimNode` (`bCallScriptEventOnInit`) and its class/state `OnInit` script event definition.
- **Observable results:**
  - When `bCallScriptEventOnInit` is true, base `Engine.AnimNode` initialisation (implementation A) dispatches the
    zero-argument script event **`OnInit`** on the node itself.
  - Across all nine cooked code packages, only two classes define `OnInit`: `Engine.AnimNode.OnInit` (empty body) and
    `WillowGame.WillowAnimNodeSequence.OnInit` (calls `Super.OnInit()`, and if `bAutoStart` is true invokes
    `PlayAnim(bLooping, Rate)`).
- **Side effects and observable ordering constraints:** `OnInit` executes **after** base `AnimNode` writes (`bRelevant`,
  `bJustBecameRelevant`, `NodeTickTag`, `NodeTotalWeight`) and **before** the subclass's own post-base initialisation
  steps (e.g., before `AnimNodeSequence` calls `SetAnim(None)` and resets `CachedNumDesiredBones`).
- **ParityMode Off contract:** remove the `ON_INIT` refusal. During preflight (before any write), verify read-only
  `OnInit` method lookup on the node's class/state (refusing load-free if the class code is unloaded or `OnInit` is an
  unbound native). When `bCallScriptEventOnInit` is true on a node, after applying the base writes (`bRelevant`,
  `bJustBecameRelevant`, `NodeTickTag`, `NodeTotalWeight`), dispatch the zero-argument script event `OnInit` on that
  node in the VM (before the node's subclass writes and before subsequent nodes). Because `OnInit` executes after the
  base writes are committed, any refusal or error raised inside `OnInit` itself must carry `after_partial_writes`.

---

## 2. `SEQUENCE_CHANGE`: `AnimNodeSequence` post-change cleanup (`UNVERIFIED`)

- **Inputs:** receiver `AnimNodeSequence` (`AnimSeqName`, `AnimSeq`, `AnimLinkupIndex`, `bIsIssuingNotifies`,
  `CachedBoneAtoms`, `CachedNumDesiredBones`, `SkelComponent`, `MetaDataSkelControlList`) and `oldAnimSeq.MetaData`
  (`Array<AnimMetaData>`).
- **Observable results:**
  - During `AnimNodeSequence` initialisation (implementation D), `AnimSeqName` is saved, `SetAnim(None)` runs,
    `CachedNumDesiredBones` is cleared to `0`, and `AnimSeqName` is restored.
  - When `bIsIssuingNotifies` is true and `AnimSeqName` is non-`None`, base `SetAnim` returns immediately leaving
    `AnimSeqName`, `AnimSeq`, and `AnimLinkupIndex` untouched.
  - Otherwise, `SetAnim(None)` sets `AnimSeqName = None`, `AnimSeq = None`, and `AnimLinkupIndex = -1`. When the
    previous `AnimSeq` was non-`None`, it additionally clears cached pose arrays (`CachedBoneAtoms`,
    `CachedNumDesiredBones = 0`) and invokes sequence-end cleanup on each non-`None` entry of `oldAnimSeq.MetaData` in
    index order:
    - `Engine.AnimMetaData`: exact no-op.
    - `Engine.AnimMetaData_SkelControl` and `Engine.AnimMetaData_SkelControlKeyFrame` (the only two non-base
      `AnimMetaData` subclasses across all nine cooked packages): when `SkelComponent` is non-`None`, looks up each
      non-`None` name in `SkelControlNameList` on `SkelComponent` (matching `FindSkelControl` semantics) and removes any
      matching reference from `node.MetaDataSkelControlList`.
  - No sequence-start metadata pass runs because the new `AnimSeq` is `None`.
- **Side effects and observable ordering constraints:** `AnimSeq` and `AnimLinkupIndex` are cleared and cached pose data
  emptied before `oldAnimSeq.MetaData` cleanup runs in ascending array order.

**ParityMode Off contract:** remove the `SEQUENCE_CHANGE` refusal. When `old_anim_seq` is non-`None` and the reset
runs:
- preflight residency of `old_anim_seq` and each non-`None` entry in `old_anim_seq.MetaData` (plus `SkelComponent` when
  any `AnimMetaData_SkelControl` or `AnimMetaData_SkelControlKeyFrame` entry is present), refusing write-free with
  `NotRead` if any inspected object is unloaded;
- clear `CachedBoneAtoms` (if represented on the reflected object) and `CachedNumDesiredBones` (already set to `0`);
- inspect `old_anim_seq.MetaData`:
  - if empty, or if all non-`None` entries are exact `Engine.AnimMetaData`, no further writes occur (exact match);
  - for each `Engine.AnimMetaData_SkelControl` or `Engine.AnimMetaData_SkelControlKeyFrame` entry, when `SkelComponent`
    is non-`None`, look up each non-`None` name in `SkelControlNameList` via the component's skeletal-control lookup and
    remove matching objects from `node.MetaDataSkelControlList`.

---

## 3. `CAMERA`: stopping `ActiveCameraAnimInstance` (`UNVERIFIED`)

- **Inputs:** receiver `AnimNodeSequence` (or subclass) with non-`None` `ActiveCameraAnimInstance` (and its
  `InterpGroupInst`, `InterpGroupInst.Group`, `bFinished`, `MoveTrack`, `MoveInst`, `SourceAnimNode`,
  `bAutoReleaseWhenFinished`).
- **Observable results by class:**
  - **Base implementation** (`Engine.AnimNodeSequence`, `WillowGame.WillowAnimNodeSequenceAdditiveBlend`,
    `Engine.AnimNodeSequenceBlendBase`, `Engine.AnimNodeSequenceBlendByAim`): immediately stops
    `ActiveCameraAnimInstance` (skipping blend-out, terminating `InterpGroupInst` when both `InterpGroupInst` and
    `InterpGroupInst.Group` are non-`None`, setting `bFinished = true`, clearing `MoveTrack`, `MoveInst`, and
    `SourceAnimNode` to `None`), sets `ActiveCameraAnimInstance.bAutoReleaseWhenFinished = true`, and clears
    `node.ActiveCameraAnimInstance = None`.
  - **`WillowGame.WillowAnimNodeSequence` override:** performs the identical immediate stop and clears
    `node.ActiveCameraAnimInstance = None`, but does **not** set `bAutoReleaseWhenFinished`.
- **Side effects and observable ordering constraints:** runs at the end of `AnimNodeSequence` initialisation (implementation
  D) only when `ActiveCameraAnimInstance` is non-`None`.

**ParityMode Off contract:** remove the `CAMERA` refusal. When `ActiveCameraAnimInstance` is non-`None`:
- preflight residency of `ActiveCameraAnimInstance` (and `InterpGroupInst` when non-`None`) and writeability of all
  target fields before performing any write;
- when `InterpGroupInst` is non-`None` and `InterpGroupInst.Group` is non-`None`, refuse write-free with typed
  `LayerAbsent` (`"Matinee camera-track teardown"`) until a Matinee presentation subsystem or explicit headless ruling
  exists;
- when `InterpGroupInst` is `None` or `InterpGroupInst.Group` is `None` (exact match with zero omitted work), set
  `bFinished` to `true`, clear `MoveTrack`, `MoveInst`, and `SourceAnimNode` to `None` on `ActiveCameraAnimInstance`,
  set `bAutoReleaseWhenFinished` to `true` on all `AnimNodeSequence` classes other than exact
  `WillowGame.WillowAnimNodeSequence`, and clear `node.ActiveCameraAnimInstance` to `None`.

---

## 4. `ADDITIVE_AUTO_NAME_ISSUING` and `ADDITIVE_LINKUP`: `WillowAnimNodeSequenceAdditiveBlend` (`UNVERIFIED`)

### 4.1 `ADDITIVE_AUTO_NAME_ISSUING` is not a special case

- **Inputs:** receiver `WillowAnimNodeSequenceAdditiveBlend` (`bAutoGenerateAdditiveSeqName`, `bIsIssuingNotifies`,
  `AnimSeqName`) and requested `InName` (`None` during `InitAnim`).
- **Observable results:** `WillowAnimNodeSequenceAdditiveBlend.SetAnim(InName)` delegates to base
  `AnimNodeSequence.SetAnim` (leaving `AnimSeqName`, `AnimSeq`, and `AnimLinkupIndex` untouched when `bIsIssuingNotifies`
  is true and `AnimSeqName` is non-`None`) and then **unconditionally** — regardless of `bIsIssuingNotifies` or
  `AnimSeqName` — sets `AddAnimSeqName = "Add_" + InName` (`"Add_None"` during `InitAnim`) and invokes
  `SetAddAnim(AddAnimSeqName)` whenever `bAutoGenerateAdditiveSeqName` is true.
- **Side effects and observable ordering constraints:** base `SetAnim` runs before the unconditional additive auto-name
  and `SetAddAnim` step.

### 4.2 `ADDITIVE_LINKUP`: `SetAddAnim` and `AnimSet.GetMeshLinkupIndex`

- **Inputs:** receiver `WillowAnimNodeSequenceAdditiveBlend`, `NewAddName`, `SkelComponent` (`SkeletalMesh`, `AnimSets`,
  `bReverseAnimSeqSearchOrder`), and the owning `AnimSet` (`LinkupCache`, `SkelMesh2LinkupCache`, `TrackBoneNames`,
  `UseTranslationBoneNames`, `ForceMeshTranslationBoneNames`).
- **Observable results:**
  - `WillowAnimNodeSequenceAdditiveBlend.SetAddAnim(NewAddName)` sets `AddAnimSeqName = NewAddName`, `AddAnimSeq = None`,
    and `AddAnimLinkupIndex = -1`.
  - When `NewAddName`, `SkelComponent`, and `SkelComponent.SkeletalMesh` are all non-`None` and `SkelComponent.AnimSets`
    is non-empty, searches `AnimSets` for `NewAddName` (respecting `bReverseAnimSeqSearchOrder`, matching
    `FindAnimSequence`) and stores any matched `AnimSequence` in `AddAnimSeq`.
  - On a match, resolves `AddAnimLinkupIndex` via `AnimSet.GetMeshLinkupIndex(SkelComponent.SkeletalMesh)` on the
    sequence's owning `AnimSet`:
    - Keys `AnimSet.SkelMesh2LinkupCache` by `SkeletalMesh`'s full path name (cached on the mesh), returning the cached
      index into `AnimSet.LinkupCache` on hit.
    - On miss, appends a new `AnimSetMeshLinkup` entry to `AnimSet.LinkupCache`, records `meshKey -> newIndex` in
      `AnimSet.SkelMesh2LinkupCache`, sizes `BoneToTrackTable` to the reference skeleton's bone count (mapping each
      reference bone `b` to its index in `AnimSet.TrackBoneNames`, or `-1` if absent), and — whenever
      `BoneUseAnimTranslation.len() != TrackBoneNames.len()` — resizes both `BoneUseAnimTranslation` and
      `ForceUseMeshTranslation` to `TrackBoneNames.len()`, marking each track `t` true iff `TrackBoneNames[t]` appears
      in `UseTranslationBoneNames` or `ForceMeshTranslationBoneNames`, respectively.
  - Stores the returned index into `AddAnimLinkupIndex` (in profiling builds with global animation-usage tracking
    enabled, also sets `AddAnimSeq.bHasBeenUsed = true`; unchanged in normal gameplay).
- **Side effects and observable ordering constraints:** `AddAnimSeqName`/`AddAnimSeq`/`AddAnimLinkupIndex` reset before
  sequence lookup, and `AnimSet.LinkupCache` / `SkelMesh2LinkupCache` are updated on cache miss before
  `AddAnimLinkupIndex` is written.

**ParityMode Off contract:**
- Remove `ADDITIVE_AUTO_NAME_ISSUING`: run the `"Add_None"` auto-name and `SetAddAnim` path unconditionally after base
  `SetAnim`.
- Remove `ADDITIVE_LINKUP`: preflight residency of `SkelComponent`, `SkelComponent.SkeletalMesh`, and searched
  `AnimSets`/`AnimSequence` entries (keeping `ADDITIVE_NOT_LOADED` write-free whenever any referenced `AnimSet` or
  `AnimSequence` export is unloaded) before mutating `AddAnimSeqName`, `AddAnimSeq`, `AddAnimLinkupIndex`, or
  `AnimSet.LinkupCache`. When `SetAddAnim` matches an `AnimSequence`, compute `GetMeshLinkupIndex` using the
  already-available `ow-assets` reference skeleton reader (updating `AnimSet.LinkupCache`, `BoneToTrackTable`,
  `BoneUseAnimTranslation`, `ForceUseMeshTranslation`, and the mesh-to-index cache) and store the resulting index in
  `AddAnimLinkupIndex`. In normal non-profiling gameplay, `bHasBeenUsed` is left unchanged.

---

## 5. `set_active_child`: `AnimNodeBlendList` and `AnimNodeSlot` / `AnimNodeSpecialMoveBlend` (`UNVERIFIED`)

Interface-table inspection across all 59 `AnimNode` subclasses confirmed:
- All 20 `Engine.AnimNodeBlendList` subclasses inherit the exact same `AnimNodeBlendList.SetActiveChild`
  implementation.
- All 4 `Engine.AnimNodeSlot` / `GearboxFramework.AnimNodeSpecialMoveBlend` subclasses inherit the exact same
  `AnimNodeSlot.SetTargetAnim` implementation.

### 5.1 `AnimNodeBlendList.SetActiveChild(ChildIndex, BlendTime)`

Called during `AnimNodeBlendList` initialisation (implementation C) with `(ActiveChildIndex, 0.0)` when the sum of
non-additive child weights is at most `1e-5`, and also called by `WillowAnimNodeBlendByAimState`,
`WillowAnimNodeBlendSwitch`, and `AnimNodeRandom` (potentially with non-zero `BlendTime`):

- **Inputs:** receiver `AnimNodeBlendList` (`Children`, `TargetWeight`, `ActiveChildIndex`, `BlendTimeToGo`,
  `bForceChildFullWeightWhenBecomingRelevant`, `bJustBecameRelevant`, `bSkipBlendWhenNotRendered`, `bPlayActiveChild`,
  `SkelComponent`), `ChildIndex`, and `BlendTime`.
- **Observable results:**
  - **Index clamping:** an out-of-range `ChildIndex` (negative or `>= Children.len()`) resets to `0`.
  - **Effective blend time (`eff`):** equals `BlendTime` when `BlendTime <= 0.0` (`0.0` during `InitAnim`). When
    `BlendTime > 0.0`, clamps `ActiveChildIndex` into `[0, Children.len() - 1]` (or `0` when empty); collapses `eff` to
    `0.0` whenever either (`bForceChildFullWeightWhenBecomingRelevant` and `bJustBecameRelevant` are both true) or
    (`bSkipBlendWhenNotRendered` is true with non-`None` `SkelComponent` whose `bRecentlyRendered` is false
    (`UNVERIFIED (fitted)`) in non-editor game mode). Otherwise `eff = (1.0 - w) * BlendTime`, where `w` is
    `Children[clamped_ActiveChildIndex].Weight` if `Children[clamped_ActiveChildIndex].Anim == Children[ChildIndex].Anim`
    else `Children[ChildIndex].Weight`.
  - **Weight and state updates:** sets `TargetWeight[i] = 1.0` for `i == ChildIndex` and `0.0` otherwise (snapping
    `Children[i].Weight` to the same pattern when `eff == 0.0`), sets `BlendTimeToGo = eff`, and sets
    `ActiveChildIndex = ChildIndex`.
  - **Optional replay:** when `bPlayActiveChild` is true and `Children[ChildIndex].Anim` is a non-`None`
    `Engine.AnimNodeSequence` (or subclass), invokes `ReplayAnim()` on that child (`PlayAnim(bLooping, Rate, 0.0)` with
    its current `bLooping` and `Rate`).
- **Side effects and observable ordering constraints:** `TargetWeight`, `Children[*].Weight`, `BlendTimeToGo`, and
  `ActiveChildIndex` are updated before optional `ReplayAnim()` executes.

### 5.2 `AnimNodeSlot.SetTargetAnim(ChildIndex, BlendTime)`

Called during `AnimNodeSlot` / `AnimNodeSpecialMoveBlend` initialisation when the sum of non-additive child weights is
at most `1e-5`, passing `(TargetChildIndex, 0.0)`:

- **Inputs:** receiver `AnimNodeSlot` (`Children`, `TargetWeight`, `TargetChildIndex`, `BlendTimeToGo`,
  `bIsPlayingCustomAnim`, `bSkipBlendWhenNotRendered`, `SkelComponent`), `ChildIndex`, and `BlendTime`.
- **Observable results:**
  - **Index clamping:** an out-of-range `ChildIndex` (negative or `>= Children.len()`) resets to `0`.
  - **Effective blend time (`eff`):** collapses to `0.0` when `bSkipBlendWhenNotRendered` is true with
    `SkelComponent.bRecentlyRendered` false (`UNVERIFIED (fitted)`) in non-editor game mode; otherwise
    `eff = scale * BlendTime` (clamped to `0.0` whenever `eff < 1e-5`), where `scale` is
    `1.0 - Children[ChildIndex].Weight` if `TargetChildIndex` is `-1` or `>= Children.len()`, else
    `max(1.0 - Children[ChildIndex].Weight, Children[TargetChildIndex].Weight)`. During `InitAnim` (`BlendTime == 0.0`),
    `eff` is always `0.0`.
  - **Target slot (`i == ChildIndex`):** sets `TargetWeight[i] = 1.0`; when `eff == 0.0` or `Children[i].Weight` already
    equals `1.0`, sets `Children[i].Weight = 1.0` (and when `ChildIndex == 0`, clears `bIsPlayingCustomAnim = false` and
    removes the slot from the component's active-slot tracking array).
  - **Non-target slots (`i != ChildIndex`):** sets `TargetWeight[i] = 0.0`; when (`eff == 0.0` or weight already equals
    `0.0`) and (`Children[i].Weight > 1e-5` or `i == TargetChildIndex`), clears `Children[i].Weight = 0.0`; if that child
    is an `Engine.AnimNodeSequence` (or subclass), removes it from the component's active-custom-sequence tracking array,
    clears `child.bCauseActorAnimEnd = false` and dispatches script event **`OnAnimEnd(child, 0.0, 0.0)`** on
    `SkelComponent.Owner` when `child.bCauseActorAnimEnd` was true, and for non-zero indices referencing a pooled dynamic
    node (absent on statically constructed trees) detaches it (`Anim = None`, `bIsAdditive = false`,
    `bMirrorSkeleton = false`) back to the pool.
  - **Source rebalance and commit:** recomputes
    `Children[0].Weight = 1.0 - clamp(sum_{j >= 1, non-additive} Children[j].Weight, 0.0, 1.0)`, sets
    `TargetChildIndex = ChildIndex`, and sets `BlendTimeToGo = eff`.
- **Side effects and observable ordering constraints:** `bCauseActorAnimEnd` is cleared before `OnAnimEnd(child, 0.0, 0.0)`
  fires; source weight rebalance and `TargetChildIndex`/`BlendTimeToGo` commit run after iterating all child slots.

**ParityMode Off contract:** remove both `set_active_child` refusals in `anim_node_init.rs` and apply sections 5.1 and
5.2 directly. Preflight child/owner residency and method lookup for `bPlayActiveChild` (`ReplayAnim`) and
`bCauseActorAnimEnd` (`OnAnimEnd`) before writing weights, so every residency or schema refusal stays write-free;
execute `ReplayAnim` or `OnAnimEnd` in order after the weight writes are committed, marking any refusal or error raised
inside those nested callbacks `after_partial_writes`.

---

## 6. `ENTRY_WEIGHTS`: `AnimNodeSpecialMoveBlend` per-bone entry weight build (`UNVERIFIED`)

Shared by both `GearboxFramework.AnimNodeSpecialMoveBlend` and `WillowGame.WillowAnimNode_WeaponRecoil`:

- **Inputs:** receiver `AnimNodeSpecialMoveBlend`, child index `i >= 1` within `AnimParameters` with non-`None`
  `AnimParameters[i].CustomAnimDef` (`BlendPerBone`, `BoneBlendDef`, `BoneNames`), `bForceLocalSpaceBlend`, and
  `SkelComponent.SkeletalMesh` reference skeleton (bone count `n`).
- **Observable results:**
  - **Invalid guard:** if `SkelComponent`, `SkelComponent.SkeletalMesh`, or index `i` within `AnimParameters` is
    missing/out of range, returns with zero writes.
  - **Per-bone disabled (`CustomAnimDef == None` or `CustomAnimDef.BlendPerBone == false`):** empties
    `AnimParameters[i].PerBoneWeights` and `AnimParameters[i].TransformReqBone`.
  - **Per-bone enabled:** empties `PerBoneWeights` and `TransformReqBone`, sizes `PerBoneWeights` to `n` zeroes, builds
    a target-weight map over reference-skeleton bone indices from `CustomAnimDef.BoneBlendDef.BoneBlends` (`StartBoneName`
    with `clamp(BlendWeight, 0.0, 1.0)`) when `BoneBlendDef` (`GearboxFramework.FeatherBoneBlendDefinition`) is
    non-`None`, or from `CustomAnimDef.BoneNames` with weight `1.0` otherwise. Across reference bones `b` in ascending
    order `0..n`, matched bones take their target weight (first match wins) and unmatched non-root bones (`b > 0`)
    inherit `PerBoneWeights[parent(b)]` (root `0` stays `0.0`). When `bForceLocalSpaceBlend` is false, appends each bone
    `b` (as a byte) whose weight differs from `PerBoneWeights[parent(b)]` or whose weight is strictly positive while
    `PerBoneWeights[parent(b)] <= 0.99999` to `TransformReqBone`, then runs `EnsureParentsPresent`
    (`NATIVE_PER_BONE_WEIGHTS.md` section 4) to insert missing ancestors before their children.
- **Side effects and observable ordering constraints:** runs during implementation H for every `i >= 1` with non-`None`
  `CustomAnimDef`; ascending bone order guarantees each child reads its parent's already-propagated weight.

**ParityMode Off contract:** remove the `ENTRY_WEIGHTS` refusal and implement this rule using the existing `ow-assets`
reference skeleton reader and `EnsureParentsPresent` helper already used by `AnimNodeBlendPerBone` and
`WillowAnimNodeFeatherBlend` (preflighting `CustomAnimDef` and `BoneBlendDef` residency before mutating arrays).

---

## 7. `unknown_class`: complete 59-class `Engine.AnimNode` census (`UNVERIFIED`)

An exhaustive census of all nine cooked code packages found exactly **59** `Engine.AnimNode` classes (including
`Engine.AnimNode` itself): 58 native C++ classes plus 1 script-only class (`WillowGame.WillowAnimNode_Audio`).

### 7.1 Classes reusing existing implementations A through H and Slot (46 of 59 classes)

| Implementation | Count | Exact classes |
|---|---:|---|
| **A (`AnimNode`)** | 1 | `Engine.AnimNode` |
| **B (`AnimNodeBlendBase`)** | 17 | `Engine.AnimNodeAimOffset`, `Engine.AnimNodeBlend`, `Engine.AnimNodeBlendBase`, `Engine.AnimNodeBlendDirectional`, `Engine.AnimNodeMirror`, `Engine.AnimNodePlayCustomAnim`, `Engine.AnimNodeScalePlayRate`, `Engine.AnimNodeScaleRateBySpeed`, `WillowGame.WillowAnimNodeAimOffset`, `WillowGame.WillowAnimNodeAimOffset_BoundaryTurret`, `WillowGame.WillowAnimNodeBlendDirectional`, `WillowGame.WillowAnimNodeBlendVehicleDirectional`, `WillowGame.WillowAnimNodeBlendWheeledPawn`, `WillowGame.WillowAnimNode_Audio` *(script-only, super `AnimNodeBlendBase`)*, `WillowGame.WillowAnimNode_ClimbLadder`, `WillowGame.WillowAnimNode_Condition`, `WillowGame.WillowAnimNode_Prism` |
| **C (`AnimNodeBlendList`)** | 15 | `Engine.AnimNodeBlendByBase`, `Engine.AnimNodeBlendByPhysics`, `Engine.AnimNodeBlendByPosture`, `Engine.AnimNodeBlendBySpeed`, `Engine.AnimNodeBlendList`, `WillowGame.WillowAnimBlendByPosture`, `WillowGame.WillowAnimNodeBlendByRotationSpeed`, `WillowGame.WillowAnimNodeBlendByStance`, `WillowGame.WillowAnimNodeBlendInjured`, `WillowGame.WillowAnimNodeBlendList`, `WillowGame.WillowAnimNodeBlendThirdPersonMenu`, `WillowGame.WillowAnimNode_AimState`, `WillowGame.WillowAnimNode_Falling`, `WillowGame.WillowAnimNode_MovementTransition`, `WillowGame.WillowAnimNode_WeaponHold` |
| **D (`AnimNodeSequence`)** | 3 | `Engine.AnimNodeSequence`, `WillowGame.WillowAnimNodeSequence` *(uses its own `StopCameraAnim` in section 3)*, `WillowGame.WillowAnimNodeSequenceAdditiveBlend` *(uses its own `SetAnim`/`SetAddAnim` in section 4)* |
| **E (`AnimTree`)** | 2 | `Engine.AnimTree`, `WillowGame.WillowAnimTree` |
| **F (`AnimNodeBlendPerBone`)** | 3 | `Engine.AnimNodeBlendPerBone`, `WillowGame.WillowAnimNodeFeatherBlend`, `WillowGame.WillowAnimNode_AddCameraBone` *(shares F's `InitAnim` wrapper, **but overrides the builder virtual** — see section 7.2)* |
| **G (`AnimNodeAdditiveBlending`)** | 1 | `Engine.AnimNodeAdditiveBlending` |
| **Slot (`AnimNodeSlot`)** | 2 | `Engine.AnimNodeSlot`, `WillowGame.WillowAnimNodeSlot` |
| **H (`AnimNodeSpecialMoveBlend`)** | 2 | `GearboxFramework.AnimNodeSpecialMoveBlend`, `WillowGame.WillowAnimNode_WeaponRecoil` |

*(Disjoint partition: 46 classes in section 7.1 + 13 classes across 12 dedicated overrides in section 7.3 = 59 total
`Engine.AnimNode` classes across all nine cooked code packages. Inside section 7.3, `Engine.AnimNodeCrossfader` reduces
to implementation B at runtime because its extra virtual call is an empty no-op in BL2.)*

### 7.2 Important subclass builder override inside Group F: `WillowGame.WillowAnimNode_AddCameraBone`

`WillowGame.WillowAnimNode_AddCameraBone` inherits `AnimNodeBlendPerBone`'s `InitAnim` wrapper (run B -> call virtual
weight/cache builder -> set `Children[0].Weight` to `1.0`), **but overrides the builder virtual**:
- It does **not** have or touch `Child2PerBoneWeight`.
- When `SkelComponent` and `SkelComponent.SkeletalMesh` are both non-`None`, it empties `LocalToCompReqBones` and
  looks up `BoneName` in `SkelComponent.SkeletalMesh`'s reference skeleton; if found, it appends that bone index (as a
  byte) to `LocalToCompReqBones`, runs `EnsureParentsPresent` on `LocalToCompReqBones`, composes the reference-pose
  bone transforms along `LocalToCompReqBones` from root to `BoneName`, and stores the inverse component-space transform
  into `CachedRefBoneCompSpaceTransform`.
- **ParityMode Off contract:** treat `WillowAnimNode_AddCameraBone` as its own variant of F (never write
  `Child2PerBoneWeight`): run B, rebuild `LocalToCompReqBones` (`[boneIdx]` + `EnsureParentsPresent`) and
  `CachedRefBoneCompSpaceTransform` (inverse composed reference-skeleton `BoneAtom` along `LocalToCompReqBones`, or
  leave unchanged if `BoneName` is not found or mesh is `None`), then set `Children[0].Weight` to `1.0`.

### 7.3 The 12 dedicated `InitAnim` overrides (7 Engine + 5 WillowGame)

Every remaining `AnimNode` subclass has a dedicated `InitAnim` override, all read in full (`UNVERIFIED` in game):

1. **`Engine.AnimNodeSequenceBlendBase` and `Engine.AnimNodeSequenceBlendByAim` (2 classes, shared override):**
   - Runs implementation D (`AnimNodeSequence` init).
   - For each entry in `Anims` (`AnimBlendInfo`): saves `AnimName`, clears the entry's `AnimInfo` (`AnimSeqName` to
     `None`, `AnimSeq` to `None`, `AnimLinkupIndex` to `-1`), and restores `AnimName`.
   - Sums `Anims[i].Weight` over all entries; when the sum is at most `1e-5` and `Anims` is non-empty, sets
     `Anims[0].Weight` to `1.0`.

2. **`Engine.AnimNodeBlendByProperty`:**
   - Runs implementation C (`AnimNodeBlendList` init).
   - Resolves candidate owner from `SkelComponent.Owner` (substituting `Owner.Base` when `bUseOwnersBase` is true and
     `Owner` is non-`None`). When the candidate is non-`None`, does not declare a property named `PropertyName`, and is
     an `Engine.Pawn` with a non-`None` `Weapon`, substitutes `Pawn.Weapon`.
   - Whenever the resolved candidate differs from `CachedOwner`, sets `bForceUpdate` to `true` and updates
     `CachedOwner` to the candidate.

3. **`Engine.AnimNodeBlendMultiBone`:**
   - Runs implementation B (`AnimNodeBlendBase` init).
   - For each entry `i` in `BlendTargetList` (`ChildBoneBlendInfo`) with non-`None` `InitTargetStartBone`, invokes
     `SetTargetStartBone(i, InitTargetStartBone, InitPerBoneIncrease)`: when `SkelComponent` is non-`None` and any of
     `OldStartBone != startBone`, `OldBoneIncrease != increase`, empty `TargetRequiredBones`, or empty
     `SourceRequiredBones` holds, it copies `startBone` and `increase` into both `Old*` and `Init*` fields, looks up
     `startBone` in `SkelComponent.SkeletalMesh`'s reference skeleton (bone count `n`), empties `TargetRequiredBones`,
     `TargetPerBoneWeight`, and `SourceRequiredBones`, resizes `TargetPerBoneWeight` to `n` zeroes with `increase` at
     `startIdx`, propagates `min(TargetPerBoneWeight[parent(b)] + increase, 1.0)` along descendants where the parent
     weight is non-zero, and appends each bone `b` (as byte) to `TargetRequiredBones` when its weight exceeds `1e-5`,
     or to `SourceRequiredBones` when its weight is at most `1e-5` (and at most `0.99999`).

4. **`Engine.AnimNodeCrossfader`:**
   - Runs implementation B (`AnimNodeBlendBase` init).
   - Evaluates `GetActiveChild()` (requiring two non-`None` child nodes, selecting `Children[0].Anim` when
     `Child2Weight < 0.5` and `Children[1].Anim` otherwise, cast to `AnimNodeSequence`) and invokes a virtual on `this`
     when that child's `AnimSeqName` is `None`; in `Borderlands2.exe`, that virtual slot on `AnimNodeCrossfader` is an
     empty no-op return.
   - **Net effect:** identical to implementation B.

5. **`Engine.AnimNodeRandom`:**
   - Runs implementation C (`AnimNodeBlendList` init) and resizes `RandomInfo` to match `Children.len()` (truncating
     extra entries or appending default-initialized entries).
   - Returns immediately without repicking when `ActiveChildIndex` is in range, `Children[ActiveChildIndex].Anim` and
     `PlayingSeqNode` are non-`None`, `PlayingSeqNode` is reachable under `Children[ActiveChildIndex].Anim`, and either
     `PlayingSeqNode.bPlaying` or `RandomInfo[ActiveChildIndex].bStillFrame` is true.
   - Otherwise calls `PickNextAnimNode(0.0, 0.0)`, which uses an in-range `PendingChildIndex` (with non-`None` child)
     or draws a weighted random child index from `RandomInfo`, clears `bPickedPendingChildIndex` to `false`, calls
     `SetActiveChild(pickedIndex, 0.0)` when `ActiveChildIndex` changes, finds the first `AnimNodeSequence` into
     `PlayingSeqNode`, starts or stops it using `SynchGroupName` / `bStillFrame` / a random `PlayRateRange` draw, and
     draws the next `PendingChildIndex`.
   - **ParityMode Off contract:** determine during **preflight (before resizing `RandomInfo` or committing C's writes)**
     whether the early-return condition holds; if repicking is needed, refuse write-free with `NotPorted`
     ("AnimNodeRandom: random child and play-rate draw during initialisation") so determinism and write-free refusal
     are preserved until a shared RNG stream contract exists. Otherwise run C and resize `RandomInfo` to
     `Children.len()`.

6. **`Engine.AnimNodeSynch`:**
   - Runs implementation B (`AnimNodeBlendBase` init).
   - When `Children` is non-empty and `Children[0].Anim` is non-`None`, collects all `AnimNodeSequence` descendants
     under `Children[0].Anim`; for each `Groups[g]` (`SynchGroup`), empties `SeqNodes`, appends every collected
     sequence whose `SynchGroupName` matches a non-`None` `GroupName`, clears `MasterNode` to `None`, and chooses the
     sequence in `SeqNodes` with the highest `NodeTotalWeight` (breaking ties by last seen, skipping sequences with
     `bForceAlwaysSlave` set, starting from weight `0.0`) as `MasterNode`.

7. **`Engine.AnimNode_MultiBlendPerBone`:**
   - Runs implementation B (`AnimNodeBlendBase` init).
   - Whenever `PawnOwner` differs from `SkelComponent.Owner`, sets `PawnOwner` to `SkelComponent.Owner` if it is an
     `Engine.Pawn` (or subclass), else `None`.
   - Whenever `MaskList.len() + 1` differs from `Children.len()`, empties `MaskList` and appends `Children.len() - 1`
     default `PerBoneMaskInfo` entries when `Children.len() > 1`.
   - For each mask in `MaskList`: empties `PerBoneWeights` and `TransformReqBone`; when `SkelComponent` and
     `SkelComponent.SkeletalMesh` are non-`None`, builds `PerBoneWeights` (length `n`) from `BranchList` (`BoneName`,
     `PerBoneWeightIncrease`), propagating additive clamped weights `[0.0, 1.0]` along ancestors, and populates
     `TransformReqBone` with `EnsureParentsPresent` when `RotationBlendType` is the mesh-space mode (enum value `1`).
   - Updates `WeightRuleList` on each mask by resolving `FirstNode.NodeName` and `SecondNode.NodeName` via
     `SkelComponent.FindAnimNode` into `CachedNode` (clearing to `None` when absent, and storing into `CachedSlotNode`
     when the found node is an `AnimNodeSlot` or subclass).

8. **`WillowGame.WillowAnimNodeBlendByAimState`:**
   - Casts `SkelComponent.Owner` (when `SkelComponent` is non-`None`) to `WillowGame.WillowPawn`, then runs
     implementation C (`AnimNodeBlendList` init).
   - When the owner is a `WillowPawn`, reads `pawn.bShouldUseAimAtActor` (`UNVERIFIED (fitted)`), calls
     `SetActiveChild` with child index `1` when true or `0` when false (passing `BlendTime`), and stores that boolean
     in `bCurrentAimAtTarget`; otherwise calls `SetActiveChild(0, BlendTime)` and sets `bCurrentAimAtTarget` to `false`.

9. **`WillowGame.WillowAnimNodeBlendSwitch`:**
   - Runs implementation C (`AnimNodeBlendList` init).
   - When `DefaultSwitch` is non-`None` and matches a first index `idx` in `ChildSwitches`, sets `CurrentSwitch` to
     `DefaultSwitch` and invokes `SetActiveChild(idx, BlendTime)`; otherwise makes no further writes.

10. **`WillowGame.WillowAnimNodeBlendTurning`:**
    - Runs implementation C (`AnimNodeBlendList` init).
    - When `SkelComponent` and `SkelComponent.Owner` are non-`None`, stores `Owner.Rotation.Yaw` in `PrevAngle`
      (`UNVERIFIED (fitted)`).

11. **`WillowGame.WillowAnimNode_Simple`:**
    - Runs implementation G (`AnimNodeAdditiveBlending` init) when `bAdditive` is true, else implementation B
      (`AnimNodeBlendBase` init).
    - Calls `SetBlendTarget(0.0, 0.0)`, setting `Child2WeightTarget` and `Child2Weight` to `0.0`, `Children[0].Weight`
      to `1.0`, `Children[1].Weight` to `0.0`, and `BlendTimeToGo` to `0.0` (preserving `Children[0].Weight = 1.0` in
      additive mode).
    - Clears `SeqNode` to `None`, then walks from `this` along the last child slot (`Children[last].Anim`) through
      nested `AnimNodeBlendBase` nodes until an `AnimNodeSequence` is reached into `SeqNode`; if found, copies
      `bMirror` into that parent's last `AnimBlendChild.bMirrorSkeleton` and `bAdditive` into its `bIsAdditive`.
    - Clears `CachedAnimPlayer` to `None`, storing `SkelComponent.Owner` when it implements
      `WillowGame.ISimpleAnimPlayer`.

12. **`WillowGame.WillowStaggerAnimNodeBlend`:**
    - Runs implementation B (`AnimNodeBlendBase` init).
    - Copies `bMirrorStaggerDef` into `Children[1].bMirrorSkeleton` and `bMirrorStaggerAlt` into
      `Children[2].bMirrorSkeleton` (requiring at least 3 children in `Children`).

---

## 8. Synthetic test plan for the implementer

Every rule above can be tested with synthetic fixtures (no game assets required):

1. **`ON_INIT`:** node with `bCallScriptEventOnInit = true` dispatches `OnInit` after base writes; a synthetic
   `WillowAnimNodeSequence` with `bAutoStart = true` triggers its `PlayAnim` path, while a node with
   `bCallScriptEventOnInit = false` does not dispatch.
2. **`SEQUENCE_CHANGE`:** `AnimNodeSequence` with pre-populated `AnimSeq` whose `MetaData` is empty clears `AnimSeq`
   and `AnimLinkupIndex` cleanly; with an `AnimMetaData_SkelControl` entry naming a control in `SkelComponent`, that
   control is removed from `MetaDataSkelControlList`.
3. **`CAMERA`:** `AnimNodeSequence` vs `WillowAnimNodeSequence` with a non-`None` `ActiveCameraAnimInstance` (with
   `InterpGroupInst == None`): both set `bFinished = true`, clear `MoveTrack`/`MoveInst`/`SourceAnimNode` and
   `ActiveCameraAnimInstance = None`; only base `AnimNodeSequence` sets `bAutoReleaseWhenFinished = true`. With a
   non-`None` `InterpGroupInst.Group`, refuses write-free with `LayerAbsent` ("Matinee camera-track teardown").
4. **Additive blend:** `WillowAnimNodeSequenceAdditiveBlend` with `bAutoGenerateAdditiveSeqName = true`,
   `bIsIssuingNotifies = true`, and non-`None` `AnimSeqName` preserves `AnimSeqName`/`AnimSeq`/`AnimLinkupIndex` while
   writing `AddAnimSeqName = Add_None` and running `SetAddAnim`; a matched additive sequence populates
   `AnimSet.LinkupCache`, `BoneToTrackTable`, `BoneUseAnimTranslation`, `ForceUseMeshTranslation`, and writes
   `AddAnimLinkupIndex = 0` (and reuses index `0` on a second call with the same mesh).
5. **`set_active_child`:**
   - `AnimNodeBlendList` with zeroed child weights runs `SetActiveChild(ActiveChildIndex, 0.0)`, setting
     `TargetWeight`, `Children[i].Weight`, `BlendTimeToGo = 0.0`, and calling `ReplayAnim` iff `bPlayActiveChild` is
     true and the active child is an `AnimNodeSequence`.
   - `AnimNodeSlot` / `AnimNodeSpecialMoveBlend` with zeroed child weights runs `SetTargetAnim(TargetChildIndex, 0.0)`,
     clearing `bIsPlayingCustomAnim` when `TargetChildIndex == 0`, rebalancing `Children[0].Weight`, and firing
     `OnAnimEnd(child, 0.0, 0.0)` on `Owner` when an ended child sequence had `bCauseActorAnimEnd = true`.
6. **`ENTRY_WEIGHTS`:** `AnimNodeSpecialMoveBlend` with `AnimParameters[1].CustomAnimDef` set:
   - with `BlendPerBone = false`, empties `PerBoneWeights` and `TransformReqBone`;
   - with `BlendPerBone = true` and `BoneNames`, sets branch + descendant weights to `1.0`, populates
     `TransformReqBone` with parents present (when `bForceLocalSpaceBlend` is false);
   - with `BlendPerBone = true` and `BoneBlendDef`, clamps `BlendWeight` to `[0.0, 1.0]` and includes feather-region
     bones in `TransformReqBone`.
7. **All 59 classes:** dispatch table lookup accepts every one of the 59 classes; dedicated tests verify
   `WillowAnimNode_AddCameraBone` (`LocalToCompReqBones` + inverse transform), `AnimNodeSequenceBlendBase`,
   `AnimNodeBlendByProperty` (owner vs `Weapon` fallback), `AnimNodeBlendMultiBone`, `AnimNodeCrossfader` (no-op extra
   step), `AnimNodeRandom` (early-return when playing vs write-free `NotPorted` without resizing `RandomInfo` on RNG
   repick), `AnimNodeSynch`, `AnimNode_MultiBlendPerBone`, `WillowAnimNodeBlendByAimState`, `WillowAnimNodeBlendSwitch`
   (`DefaultSwitch` hit and miss), `WillowAnimNodeBlendTurning`, `WillowAnimNode_Simple`, and
   `WillowStaggerAnimNodeBlend`; plus `after_partial_writes` when `OnInit` or `OnAnimEnd` refuses after committed
   writes.

---

## 9. Live checks that would confirm these rules (`bl-sdk`, none run)

No real-game session was granted or run. If a future session is scheduled:
1. Inspect `WillowAnimNodeSequence` with `bCallScriptEventOnInit = true` and `bAutoStart = true` on spawn to confirm
   `OnInit` fires during tree init.
2. Inspect `WillowAnimNodeSequenceAdditiveBlend` on a character with an `"Add_None"` or matched additive sequence to
   confirm `AddAnimLinkupIndex` matches `AnimSet.LinkupCache`.
3. Trigger `SetAnim(None)` on an `AnimNodeSequence` holding an `AnimSequence` with `AnimMetaData_SkelControl` to
   confirm removal from `MetaDataSkelControlList`.
4. Inspect `WillowAnimNodeBlendSwitch`, `WillowAnimNodeBlendByAimState`, `WillowAnimNodeBlendTurning`,
   `WillowAnimNode_Simple`, and `WillowStaggerAnimNodeBlend` immediately after `InitAnimTree` on NPCs/vehicles that
   use them in cooked packages to confirm initial `CurrentSwitch`, `bCurrentAimAtTarget`, `PrevAngle`, `SeqNode`,
   `CachedAnimPlayer`, and mirrored child flags.
