# Per-node animation initialisation: closing the remaining `NotRead` gaps (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-ANIM-NODE-INIT-GAPS` (decision `2026-12-05-NNN`, number pending).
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
`local/analysis/anim_init_gaps/`. This record is written strictly in our own words: no decompiler listings, pseudo-code,
addresses, offsets, bit positions, storage widths, or listing structure appear here. **Every rule in this document is
`UNVERIFIED` in the running game.**

**Builds on:**
- `docs/verification/NATIVE_ANIM_NODE_INIT.md` (initialisation implementations A through H and `AnimNodeSlot`),
- `docs/verification/NATIVE_PER_BONE_WEIGHTS.md` (per-bone weight builders and the `EnsureParentsPresent` pass),
- `docs/verification/NATIVE_UPDATEANIMATIONS_TREE_TICKS.md` section 3 (additive sequence override during initialisation),
- `docs/verification/NATIVE_SPECIALMOVE_OWNER.md` (`AnimNodeSpecialMoveBlend` owner interface check).

## 0. Scope: mapping to `crates/ow-world/src/world/anim_node_init.rs`

`crates/ow-world/src/world/anim_node_init.rs` carries two distinct categories of `NotRead` stops:

1. **Per-node initialisation behavioural stops (all closed by this record):**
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

In `Engine.AnimNode`'s base initialisation (implementation A, executed first by every subclass), after clearing
`bRelevant` and `bJustBecameRelevant`, copying `NodeTickTag`, and zeroing `NodeTotalWeight`, the engine tests
`bCallScriptEventOnInit`.

- **Confirmed event name:** the engine event-name registration table confirms the event name is **`OnInit`** (zero
  parameters), dispatched through standard script event invocation on the `AnimNode` instance itself.
- **Cooked script census:** across all nine cooked code packages, only two classes define `OnInit`:
  - `Engine.AnimNode.OnInit` — empty event body (returns immediately);
  - `WillowGame.WillowAnimNodeSequence.OnInit` — invokes `Super.OnInit()`, and if `bAutoStart` is true, invokes
    `PlayAnim(bLooping, Rate)`.
- **Order relative to subclass steps:** `AnimNode`'s base initialisation dispatches `OnInit` before the subclass runs
  its own post-base steps (for example, on `WillowAnimNodeSequence`, `OnInit` runs during base initialisation before
  `AnimNodeSequence` calls `SetAnim(None)` and resets `CachedNumDesiredBones`).
- **ParityMode Off contract:** remove the `ON_INIT` refusal. When `bCallScriptEventOnInit` is true on a node, after
  applying the base writes (`bRelevant`, `bJustBecameRelevant`, `NodeTickTag`, `NodeTotalWeight`), dispatch the
  zero-argument script event `OnInit` on that node in the VM. Because `OnInit` runs UnrealScript, if the port executes
  tree initialisation in a preflight-then-write split, any node with `bCallScriptEventOnInit` set runs its `OnInit`
  event at the write point right after the base writes (before the node's subclass writes and before subsequent nodes).

---

## 2. `SEQUENCE_CHANGE`: `AnimNodeSequence` post-change cleanup (`UNVERIFIED`)

During `AnimNodeSequence` initialisation (implementation D), the node saves `AnimSeqName`, invokes `SetAnim(None)`,
clears `CachedNumDesiredBones` to zero, and restores `AnimSeqName`. When `bIsIssuingNotifies` is true and
`AnimSeqName` is not `None`, base `SetAnim` returns immediately without modifying `AnimSeqName`, `AnimSeq`, or
`AnimLinkupIndex`. Otherwise, base `SetAnim(None)` records the previous `AnimSeq`, sets `AnimSeqName` to `None`,
`AnimSeq` to `None`, and `AnimLinkupIndex` to `-1`, and skips the sequence lookup because the requested name is `None`.

When the previous `AnimSeq` differs from the new `AnimSeq` (which during `SetAnim(None)` occurs precisely when the
previous `AnimSeq` was non-`None`), `SetAnim` performs two post-change steps in order:

1. **Clear cached animation pose data:** empties the node's cached bone-atom arrays (`CachedBoneAtoms` and the native
   pose-cache buffer, neither of which drives gameplay logic) and sets `CachedNumDesiredBones` to `0` (already written
   unconditionally by `InitAnim` step 3).
2. **Notify the old sequence's `MetaData` objects:** iterates `oldAnimSeq.MetaData` (array of `Engine.AnimMetaData`)
   in index order. For each non-`None` entry, it calls the metadata object's sequence-end cleanup virtual, passing this
   `AnimNodeSequence`:
   - On `Engine.AnimMetaData`: exact no-op.
   - On `Engine.AnimMetaData_SkelControl` and `Engine.AnimMetaData_SkelControlKeyFrame` (the only two non-base
     `AnimMetaData` subclasses in the nine cooked packages): if the node's `SkelComponent` is non-`None`, iterates
     `SkelControlNameList`; for each non-`None` name, looks up the skeletal control on `SkelComponent` by name
     (matching `FindSkelControl` semantics) and removes any matching reference from the node's
     `MetaDataSkelControlList`.
3. **No sequence-start metadata pass:** because the new `AnimSeq` is `None`, the follow-up pass that would register
   metadata for a newly bound sequence does not run.

**ParityMode Off contract:** remove the `SEQUENCE_CHANGE` refusal. When `old_anim_seq` is non-`None` and the reset
runs:
- clear `CachedBoneAtoms` (if represented on the reflected object) and `CachedNumDesiredBones` (already set to `0`);
- inspect `old_anim_seq.MetaData`:
  - if empty, or if all non-`None` entries are exact `Engine.AnimMetaData`, no further writes occur (exact match);
  - for each `Engine.AnimMetaData_SkelControl` or `Engine.AnimMetaData_SkelControlKeyFrame` entry, when `SkelComponent`
    is non-`None`, look up each non-`None` name in `SkelControlNameList` via the component's skeletal-control lookup and
    remove matching objects from `node.MetaDataSkelControlList`.

---

## 3. `CAMERA`: stopping `ActiveCameraAnimInstance` (`UNVERIFIED`)

At the end of `AnimNodeSequence` initialisation (implementation D), if `ActiveCameraAnimInstance` is non-`None`, the
node invokes its virtual camera-stop helper (`StopCameraAnim`). Two implementations exist across the `AnimNodeSequence`
hierarchy:

1. **Base implementation** (used by `Engine.AnimNodeSequence`, `WillowGame.WillowAnimNodeSequenceAdditiveBlend`,
   `Engine.AnimNodeSequenceBlendBase`, and `Engine.AnimNodeSequenceBlendByAim`):
   - Calls immediate stop on `ActiveCameraAnimInstance` (`CameraAnimInst.Stop(true)`):
     - Because immediate stop is requested, the blend-out path is skipped.
     - If `InterpGroupInst` is non-`None` and its `Group` is non-`None`, terminates that Matinee interpolation group
       instance (restoring presentation/camera track bindings).
     - Sets `ActiveCameraAnimInstance.bFinished` to `true`.
     - Clears `ActiveCameraAnimInstance.MoveTrack`, `MoveInst`, and `SourceAnimNode` to `None`.
   - Sets `ActiveCameraAnimInstance.bAutoReleaseWhenFinished` to `true`.
   - Sets `node.ActiveCameraAnimInstance` to `None`.
2. **`WillowGame.WillowAnimNodeSequence` override:**
   - Calls the same immediate stop on `ActiveCameraAnimInstance` (`bFinished` := `true`, clears `MoveTrack`,
     `MoveInst`, and `SourceAnimNode` to `None`, and terminates `InterpGroupInst` if its `Group` is non-`None`).
   - Does **not** set `bAutoReleaseWhenFinished`.
   - Sets `node.ActiveCameraAnimInstance` to `None`.

**ParityMode Off contract:** remove the `CAMERA` refusal. When `ActiveCameraAnimInstance` is non-`None`:
- write `bFinished := true`, `MoveTrack := None`, `MoveInst := None`, and `SourceAnimNode := None` on the
  `CameraAnimInst`;
- for classes using the base implementation (all `AnimNodeSequence` subclasses other than exact
  `WillowGame.WillowAnimNodeSequence`), also write `bAutoReleaseWhenFinished := true`;
- write `node.ActiveCameraAnimInstance := None`.
- **Matinee `InterpGroupInst` presentation boundary:** when `InterpGroupInst` is `None` or `InterpGroupInst.Group` is
  `None`, the reflected writes above are an exact match with zero omitted work. When `InterpGroupInst` has a non-`None`
  `Group`, Matinee camera-track termination is pure camera/Matinee presentation teardown; in headless `ParityMode::Off`
  without a Matinee presentation subsystem, skipping `InterpGroupInst` teardown produces no gameplay divergence (or an
  implementer may guard non-`None` `InterpGroupInst.Group` with `LayerAbsent` if strict Matinee parity is desired).

---

## 4. `ADDITIVE_AUTO_NAME_ISSUING` and `ADDITIVE_LINKUP`: `WillowAnimNodeSequenceAdditiveBlend` (`UNVERIFIED`)

### 4.1 `ADDITIVE_AUTO_NAME_ISSUING` is not a special case

`WillowAnimNodeSequenceAdditiveBlend` overrides `SetAnim(InName)` as follows:
1. Calls base `AnimNodeSequence::SetAnim(InName)` (which skips resetting `AnimSeqName`, `AnimSeq`, and
   `AnimLinkupIndex` when `bIsIssuingNotifies` is true and `AnimSeqName` is not `None`).
2. **Unconditionally** (regardless of `bIsIssuingNotifies` and regardless of `AnimSeqName`):
   - If `bAutoGenerateAdditiveSeqName` is true, builds the name `"Add_" + InName` (during `InitAnim`, `InName` is
     `None`, so the generated name is `"Add_None"`) and interns it into `AddAnimSeqName`.
   - Invokes `SetAddAnim(AddAnimSeqName)`.

Therefore, `bAutoGenerateAdditiveSeqName` being true while `bIsIssuingNotifies` is true and `AnimSeqName` is non-`None`
does **not** take any separate or unread branch; it simply leaves `AnimSeqName`/`AnimSeq`/`AnimLinkupIndex` untouched
(from base `SetAnim`) and runs the normal `"Add_None"` + `SetAddAnim` path.

### 4.2 `ADDITIVE_LINKUP`: `SetAddAnim` and `AnimSet.GetMeshLinkupIndex`

`WillowAnimNodeSequenceAdditiveBlend::SetAddAnim(NewAddName)` executes:
1. Writes `AddAnimSeqName := NewAddName`, `AddAnimSeq := None`, `AddAnimLinkupIndex := -1`.
2. If `NewAddName != None`, `SkelComponent != None`, `SkelComponent.SkeletalMesh != None`, and `SkelComponent.AnimSets`
   is non-empty: searches `SkelComponent.AnimSets` for a sequence named `NewAddName` (respecting
   `bReverseAnimSeqSearchOrder`, identical to `FindAnimSequence`) and writes the result to `AddAnimSeq`.
3. If a matching `AnimSequence` was found:
   - Obtains its owning `AnimSet` (the sequence's outer `AnimSet`).
   - Calls `AnimSet.GetMeshLinkupIndex(SkelComponent.SkeletalMesh)`:
     1. Determines the mesh key name: uses the `SkeletalMesh`'s cached full path name (computing and caching the mesh's
        full path name if not yet cached).
     2. Looks up that key in `AnimSet.SkelMesh2LinkupCache`. On a hit, returns the cached integer index into
        `AnimSet.LinkupCache`.
     3. On a miss: appends a new `AnimSetMeshLinkup` element to `AnimSet.LinkupCache`, records `meshKey -> newIndex`
        in `AnimSet.SkelMesh2LinkupCache`, and builds the link-up:
        - Sizes `LinkupCache[newIndex].BoneToTrackTable` to the reference skeleton's bone count and sets entry `b` to
          the index of reference bone `b`'s name in `AnimSet.TrackBoneNames`, or `-1` if absent.
        - If `AnimSet.BoneUseAnimTranslation.len() != AnimSet.TrackBoneNames.len()`, resizes both
          `BoneUseAnimTranslation` and `ForceUseMeshTranslation` to `TrackBoneNames.len()` and marks each track `t`
          true iff `TrackBoneNames[t]` appears in `UseTranslationBoneNames` or `ForceMeshTranslationBoneNames`,
          respectively.
     4. Returns `newIndex`.
   - Writes the returned index to `AddAnimLinkupIndex`.
   - If the engine's animation-usage tracking global is enabled (normally off outside profiling builds) and
     `AddAnimSeq.bHasBeenUsed` is false, sets `AddAnimSeq.bHasBeenUsed := true`.

**ParityMode Off contract:**
- Remove `ADDITIVE_AUTO_NAME_ISSUING`: run the `"Add_None"` auto-name and `SetAddAnim` path unconditionally after base
  `SetAnim`.
- Remove `ADDITIVE_LINKUP`: when `SetAddAnim` matches an `AnimSequence` in an `AnimSet`, compute `GetMeshLinkupIndex`
  using the already-available `ow-assets` reference skeleton reader (updating `AnimSet.LinkupCache`,
  `BoneToTrackTable`, `BoneUseAnimTranslation`, `ForceUseMeshTranslation`, and the mesh-to-index cache) and store the
  resulting index in `AddAnimLinkupIndex`. In normal non-profiling gameplay, `bHasBeenUsed` is left unchanged.
- Keep `ADDITIVE_NOT_LOADED` as the package-loading precondition when a referenced `AnimSet` or `AnimSequence` export
  is not loaded.

---

## 5. `set_active_child`: `AnimNodeBlendList` and `AnimNodeSlot` / `AnimNodeSpecialMoveBlend` (`UNVERIFIED`)

Interface-table inspection across all 59 `AnimNode` subclasses confirmed:
- All 20 `Engine.AnimNodeBlendList` subclasses inherit the exact same `AnimNodeBlendList::SetActiveChild`
  implementation.
- All 4 `Engine.AnimNodeSlot` / `GearboxFramework.AnimNodeSpecialMoveBlend` subclasses inherit the exact same
  `AnimNodeSlot::SetTargetAnim` implementation.

### 5.1 `AnimNodeBlendList::SetActiveChild(ChildIndex, BlendTime)`

Called during `AnimNodeBlendList` initialisation (implementation C) with `(ActiveChildIndex, 0.0)` when the sum of
non-additive child weights is at most `1e-5`, and also called by `WillowAnimNodeBlendByAimState`,
`WillowAnimNodeBlendSwitch`, and `AnimNodeRandom` (potentially with non-zero `BlendTime`):

1. **Clamp child index:** if `ChildIndex < 0` or `ChildIndex >= Children.len()`, set `ChildIndex := 0`.
2. **Compute effective blend time `eff`:**
   - If `BlendTime <= 0.0`: `eff := BlendTime` (for `InitAnim`'s `0.0`, `eff := 0.0`).
   - If `BlendTime > 0.0`:
     - Clamp `ActiveChildIndex` into `[0, Children.len() - 1]` (or `0` when empty).
     - If (`bForceChildFullWeightWhenBecomingRelevant` and `bJustBecameRelevant`) or (`bSkipBlendWhenNotRendered` and
       `SkelComponent != None` and `!SkelComponent.bRecentlyRendered`, `UNVERIFIED (fitted)`): `eff := 0.0`.
     - Otherwise, select reference weight `w`: `Children[ActiveChildIndex].Weight` if
       `Children[ActiveChildIndex].Anim == Children[ChildIndex].Anim`, else `Children[ChildIndex].Weight`; set
       `eff := (1.0 - w) * BlendTime`.
3. **Update weights:** for each index `i` in `0..Children.len()`:
   - Set `TargetWeight[i] := 1.0` if `i == ChildIndex`, else `0.0`.
   - If `eff == 0.0`, also set `Children[i].Weight := 1.0` if `i == ChildIndex`, else `0.0`.
4. **Record state:** set `BlendTimeToGo := eff` and `ActiveChildIndex := ChildIndex`.
5. **Optional replay:** if `bPlayActiveChild` is true, `Children[ChildIndex].Anim` is non-`None`, and that child is an
   `Engine.AnimNodeSequence` (or subclass), invoke `ReplayAnim()` on it, which calls `PlayAnim(bLooping, Rate, 0.0)`
   with the sequence's own `bLooping` and `Rate`.

### 5.2 `AnimNodeSlot::SetTargetAnim(ChildIndex, BlendTime)`

Called during `AnimNodeSlot` / `AnimNodeSpecialMoveBlend` initialisation when the sum of non-additive child weights is
at most `1e-5`, passing `(TargetChildIndex, 0.0)`:

1. **Clamp child index:** if `ChildIndex < 0` or `ChildIndex >= Children.len()`, set `ChildIndex := 0`.
2. **Compute effective blend time `eff`:**
   - If `bSkipBlendWhenNotRendered` is true and `SkelComponent.bRecentlyRendered` is false (`UNVERIFIED (fitted)`):
     `eff := 0.0`.
   - Otherwise:
     - If `TargetChildIndex == -1` or `TargetChildIndex >= Children.len()`:
       `scale := 1.0 - Children[ChildIndex].Weight`.
     - Else:
       `scale := max(1.0 - Children[ChildIndex].Weight, Children[TargetChildIndex].Weight)`.
     - `eff := scale * BlendTime`; if `eff < 1e-5`, set `eff := 0.0`.
   - During `InitAnim` (`BlendTime == 0.0`), `eff` is always `0.0`.
3. **Update weights and notify ended custom sequences:** for each index `i` in `0..Children.len()`:
   - **If `i == ChildIndex`:**
     - `TargetWeight[i] := 1.0`.
     - If `eff == 0.0` or `Children[i].Weight == TargetWeight[i]`:
       - `Children[i].Weight := 1.0`.
       - If `ChildIndex == 0`: clear `bIsPlayingCustomAnim := false` and remove this slot from the component's native
         active-slot tracking array (native-only, not script-reflected).
   - **If `i != ChildIndex`:**
     - `TargetWeight[i] := 0.0`.
     - If `eff == 0.0` or `Children[i].Weight == TargetWeight[i]`:
       - Only when `Children[i].Weight > 1e-5` or `i == TargetChildIndex`:
         - `Children[i].Weight := 0.0`.
         - If `Children[i].Anim` is an `Engine.AnimNodeSequence` (or subclass):
           - Remove that child from the component's native active-custom-sequence tracking array (native-only).
           - If `child.bCauseActorAnimEnd` is true: clear `child.bCauseActorAnimEnd := false` and dispatch the script
             event **`OnAnimEnd(child, 0.0, 0.0)`** (event name confirmed from the engine event-name registration
             table) on `SkelComponent.Owner`.
           - If `i != 0` and `child` is a pooled dynamic animation node (not in the component's preserved-node list):
             detach `child` from any parent `AnimNodeBlendBase` slot that references it (clearing `Anim := None`,
             `bIsAdditive := false`, `bMirrorSkeleton := false`) and return it to the pool. Static tree children are
             not in the dynamic pool, so this pooling step is a no-op for statically constructed trees.
4. **Rebalance source weight:** recompute `Children[0].Weight := 1.0 - clamp(sum_{j >= 1, !Children[j].bIsAdditive}
   Children[j].Weight, 0.0, 1.0)`.
5. **Record state:** set `TargetChildIndex := ChildIndex` and `BlendTimeToGo := eff`.

**ParityMode Off contract:** remove both `set_active_child` refusals in `anim_node_init.rs` and apply sections 5.1 and
5.2 directly. Note that `bPlayActiveChild` (section 5.1 step 5) and `bCauseActorAnimEnd` -> `OnAnimEnd` (section 5.2
step 3) can invoke `PlayAnim` or script event handlers; run them in order after the weight writes.

---

## 6. `ENTRY_WEIGHTS`: `AnimNodeSpecialMoveBlend` per-bone entry weight build (`UNVERIFIED`)

Shared by both `GearboxFramework.AnimNodeSpecialMoveBlend` and `WillowGame.WillowAnimNode_WeaponRecoil`. During
initialisation (implementation H step 8), for every child index `i >= 1` whose `AnimParameters[i].CustomAnimDef` is
non-`None`, the node calls its per-entry per-bone weight builder with `i`:

1. **Preconditions:** runs only when `SkelComponent != None`, `SkelComponent.SkeletalMesh != None`, and
   `0 <= i < AnimParameters.len()`. Otherwise returns without writing.
2. **Per-bone enable test:** checks whether `AnimParameters[i].CustomAnimDef` is non-`None` and
   `CustomAnimDef.BlendPerBone` is true.
   - **If false:** empties `AnimParameters[i].PerBoneWeights` and `AnimParameters[i].TransformReqBone`, then returns.
3. **If true (mesh reference skeleton bone count `n`):**
   - Empties `PerBoneWeights` and `TransformReqBone`, then resizes `PerBoneWeights` to `n` entries initialized to `0.0`.
   - Resolves the bone-target list from `CustomAnimDef`:
     - If `CustomAnimDef.BoneBlendDef` (`GearboxFramework.FeatherBoneBlendDefinition`) is non-`None`: looks up each
       `BoneBlends[k].StartBoneName` in `SkelComponent.SkeletalMesh`'s reference skeleton, with target weight
       `clamp(BoneBlends[k].BlendWeight, 0.0, 1.0)`.
     - Else (`BoneBlendDef == None`): looks up each name in `CustomAnimDef.BoneNames` in the reference skeleton, with
       target weight `1.0`.
   - For each bone index `b` from `0` to `n - 1` in ascending order:
     - If `b` matches an entry in the resolved bone-target list (first matching entry wins), set `PerBoneWeights[b]` to
       that entry's target weight (`1.0` when `BoneBlendDef == None`, or clamped `BlendWeight` when `BoneBlendDef !=
       None`).
     - Otherwise, if `b > 0`, inherit the parent's weight: `PerBoneWeights[b] := PerBoneWeights[parent(b)]`. (Root
       bone `0` remains `0.0` when unmatched.)
     - If `bForceLocalSpaceBlend` is false: append `b` (as a byte) to `TransformReqBone` when
       `PerBoneWeights[b] != PerBoneWeights[parent(b)]` (exact comparison) **or** when `PerBoneWeights[b] > 0.0` and
       `PerBoneWeights[parent(b)] <= 0.99999`.
   - If `bForceLocalSpaceBlend` is false: run the standard `EnsureParentsPresent` pass (`NATIVE_PER_BONE_WEIGHTS.md`
     section 4) on `TransformReqBone`, inserting each missing ancestor bone before its child.

**ParityMode Off contract:** remove the `ENTRY_WEIGHTS` refusal and implement steps 1-3 using the existing `ow-assets`
reference skeleton reader and `EnsureParentsPresent` helper already used by `AnimNodeBlendPerBone` and
`WillowAnimNodeFeatherBlend`.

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
weight/cache builder -> set `Children[0].Weight := 1.0`), **but overrides the builder virtual**:
- It does **not** have or touch `Child2PerBoneWeight`.
- When `SkelComponent != None` and `SkelComponent.SkeletalMesh != None`:
  1. Empties `LocalToCompReqBones`.
  2. Looks up `BoneName` in `SkelComponent.SkeletalMesh`'s reference skeleton.
  3. If found: appends that bone index (as a byte) to `LocalToCompReqBones`, runs `EnsureParentsPresent` on
     `LocalToCompReqBones`, composes the reference-pose bone transforms along `LocalToCompReqBones` from root to
     `BoneName`, and stores the inverse component-space transform into `CachedRefBoneCompSpaceTransform`.
- **ParityMode Off contract:** treat `WillowAnimNode_AddCameraBone` as its own variant of F (never write
  `Child2PerBoneWeight`): run B, rebuild `LocalToCompReqBones` (`[boneIdx]` + `EnsureParentsPresent`) and
  `CachedRefBoneCompSpaceTransform` (inverse composed reference-skeleton `BoneAtom` along `LocalToCompReqBones`, or
  leave unchanged if `BoneName` is not found or mesh is `None`), then write `Children[0].Weight := 1.0`.

### 7.3 The 12 dedicated `InitAnim` overrides (7 Engine + 5 WillowGame)

Every remaining `AnimNode` subclass has a dedicated `InitAnim` override, all read in full (`UNVERIFIED` in game):

1. **`Engine.AnimNodeSequenceBlendBase` and `Engine.AnimNodeSequenceBlendByAim` (2 classes, shared override):**
   - Runs implementation D (`AnimNodeSequence` init).
   - For each entry in `Anims` (`AnimBlendInfo`): saves `AnimName`, clears the entry's `AnimInfo` (`AnimSeqName :=
     None`, `AnimSeq := None`, `AnimLinkupIndex := -1`), and restores `AnimName`.
   - Sums `Anims[i].Weight` over all entries; if the sum is at most `1e-5` (and `Anims` is non-empty), sets
     `Anims[0].Weight := 1.0`.

2. **`Engine.AnimNodeBlendByProperty`:**
   - Runs implementation C (`AnimNodeBlendList` init).
   - Resolves candidate owner `actor := SkelComponent.Owner` (or `actor.Base` if `bUseOwnersBase` is true and
     `actor != None`).
   - If `actor != None`: checks whether `actor`'s class declares a property named `PropertyName`. If not, and `actor`
     is an `Engine.Pawn` with a non-`None` `Weapon`, substitutes `actor := pawn.Weapon`.
   - If `CachedOwner != actor`: sets `bForceUpdate := true` and `CachedOwner := actor`.

3. **`Engine.AnimNodeBlendMultiBone`:**
   - Runs implementation B (`AnimNodeBlendBase` init).
   - For each entry `i` in `BlendTargetList` (`ChildBoneBlendInfo`): if `InitTargetStartBone != None`, invokes
     `SetTargetStartBone(i, InitTargetStartBone, InitPerBoneIncrease)`:
     - Only runs when `SkelComponent != None` and (`OldStartBone != startBone` or `OldBoneIncrease != increase` or
       `TargetRequiredBones` is empty or `SourceRequiredBones` is empty).
     - Copies `startBone` to `OldStartBone` and `InitTargetStartBone`, and `increase` to `OldBoneIncrease` and
       `InitPerBoneIncrease`.
     - Looks up `startBone` in `SkelComponent.SkeletalMesh`'s reference skeleton; if found (bone count `n`), empties
       `TargetRequiredBones`, `TargetPerBoneWeight`, and `SourceRequiredBones`, resizes `TargetPerBoneWeight` to `n`
       zeroes, sets `TargetPerBoneWeight[startIdx] := increase`, walks `b` from `0` to `n - 1` setting
       `TargetPerBoneWeight[b] := min(TargetPerBoneWeight[parent(b)] + increase, 1.0)` whenever `b != startIdx` and
       `TargetPerBoneWeight[parent(b)] != 0.0` (else `0.0`), and appends `b` (as byte) to `TargetRequiredBones` when
       weight `> 1e-5`, or to `SourceRequiredBones` when weight `<= 1e-5` (and `<= 0.99999`).

4. **`Engine.AnimNodeCrossfader`:**
   - Runs implementation B (`AnimNodeBlendBase` init).
   - Evaluates `GetActiveChild()` (requires exactly 2 children with non-`None` `Anim`; returns `Children[0].Anim` when
     `Child2Weight < 0.5`, else `Children[1].Anim`, cast to `AnimNodeSequence`).
   - When that child is non-`None` and its `AnimSeqName` is `None`, calls a virtual on `this` with
     `DefaultAnimSeqName`; in `Borderlands2.exe`, that virtual slot on `AnimNodeCrossfader` is an empty no-op return.
   - **Net effect:** identical to implementation B.

5. **`Engine.AnimNodeRandom`:**
   - Runs implementation C (`AnimNodeBlendList` init).
   - Resizes `RandomInfo` to match `Children.len()` (truncating extra entries or appending default-initialized
     entries).
   - Checks whether the node already has an active playing or still-frame child: if `ActiveChildIndex` is in range,
     `Children[ActiveChildIndex].Anim != None`, `PlayingSeqNode != None`, `PlayingSeqNode` is reachable under
     `Children[ActiveChildIndex].Anim`, and either `PlayingSeqNode.bPlaying` is true or
     `RandomInfo[ActiveChildIndex].bStillFrame` is true, returns immediately without repicking.
   - Otherwise calls `PickNextAnimNode(0.0, 0.0)`:
     - Uses `PendingChildIndex` if it is in range of both `Children` and `RandomInfo` and
       `Children[PendingChildIndex].Anim != None`; otherwise picks a weighted random child index from `RandomInfo`
       (RNG draw).
     - Clears `bPickedPendingChildIndex := false`, calls `SetActiveChild(pickedIndex, 0.0)` if
       `ActiveChildIndex != pickedIndex`, locates the first `AnimNodeSequence` under `Children[ActiveChildIndex].Anim`
       into `PlayingSeqNode`, starts or stops it according to `SynchGroupName` / `bStillFrame` / random `PlayRateRange`
       (RNG draw), and draws the next `PendingChildIndex` (RNG draw).
   - **ParityMode Off contract:** run C, resize `RandomInfo` to `Children.len()`, and apply the early-return check
     above; if repicking is needed, refuse with `NotPorted` ("AnimNodeRandom: random child and play-rate draw during
     initialisation") so determinism is preserved until a shared RNG stream contract exists.

6. **`Engine.AnimNodeSynch`:**
   - Runs implementation B (`AnimNodeBlendBase` init).
   - Rebuilds synchronization groups when `Children` is non-empty and `Children[0].Anim != None`:
     - Collects all `AnimNodeSequence` descendants under `Children[0].Anim`.
     - For each `Groups[g]` (`SynchGroup`): empties `SeqNodes`; if `GroupName != None`, appends every collected
       sequence whose `SynchGroupName == GroupName`; clears `MasterNode := None`; then selects the sequence in
       `SeqNodes` with the highest `NodeTotalWeight` (breaking ties by last seen, skipping sequences with
       `bForceAlwaysSlave` set, starting from weight `0.0`) as `MasterNode` (or keeps `None` if none qualify).

7. **`Engine.AnimNode_MultiBlendPerBone`:**
   - Runs implementation B (`AnimNodeBlendBase` init).
   - If `PawnOwner != SkelComponent.Owner`: sets `PawnOwner` to `SkelComponent.Owner` if it is an `Engine.Pawn` (or
     subclass), else `None`.
   - If `MaskList.len() + 1 != Children.len()`: empties `MaskList` and appends `Children.len() - 1` default
     `PerBoneMaskInfo` entries when `Children.len() > 1`.
   - For each mask `m` in `0..MaskList.len()`: empties `PerBoneWeights` and `TransformReqBone`; when
     `SkelComponent != None` and `SkelComponent.SkeletalMesh != None`, builds `PerBoneWeights` (length `n`) from
     `BranchList` (`BoneName`, `PerBoneWeightIncrease`), propagating additive clamped weights `[0.0, 1.0]` along
     ancestors, and populates `TransformReqBone` with `EnsureParentsPresent` when `RotationBlendType` is the mesh-space
     mode (enum value `1`).
   - Updates `WeightRuleList` on each mask: for each `WeightRule`, resolves `FirstNode.NodeName` and
     `SecondNode.NodeName` via `SkelComponent.FindAnimNode` into `CachedNode` (clearing to `None` when `NodeName ==
     None` or not found, and storing into `CachedSlotNode` when the found node is an `AnimNodeSlot` or subclass).

8. **`WillowGame.WillowAnimNodeBlendByAimState`:**
   - Casts `SkelComponent.Owner` (when `SkelComponent != None`) to `WillowGame.WillowPawn`.
   - Runs implementation C (`AnimNodeBlendList` init).
   - If the owner is a `WillowPawn`: reads `aim := pawn.bShouldUseAimAtActor` (`UNVERIFIED (fitted)`), calls
     `SetActiveChild(aim ? 1 : 0, BlendTime)`, and writes `bCurrentAimAtTarget := aim`.
   - Otherwise: calls `SetActiveChild(0, BlendTime)` and writes `bCurrentAimAtTarget := false`.

9. **`WillowGame.WillowAnimNodeBlendSwitch`:**
   - Runs implementation C (`AnimNodeBlendList` init).
   - If `DefaultSwitch != None`: searches `ChildSwitches` for the first element equal to `DefaultSwitch`.
   - If found at index `idx` (`idx != -1`): writes `CurrentSwitch := DefaultSwitch` and calls
     `SetActiveChild(idx, BlendTime)`.
   - If `DefaultSwitch == None` or not found in `ChildSwitches`: makes no further writes.

10. **`WillowGame.WillowAnimNodeBlendTurning`:**
    - Runs implementation C (`AnimNodeBlendList` init).
    - If `SkelComponent != None` and `SkelComponent.Owner != None`: writes `PrevAngle := Owner.Rotation.Yaw`
      (`UNVERIFIED (fitted)`).

11. **`WillowGame.WillowAnimNode_Simple`:**
    - If `bAdditive` is true: runs implementation G (`AnimNodeAdditiveBlending` init); else runs implementation B
      (`AnimNodeBlendBase` init).
    - Calls `SetBlendTarget(0.0, 0.0)`: writes `Child2WeightTarget := 0.0`, `Child2Weight := 0.0`,
      `Children[0].Weight := 1.0`, `Children[1].Weight := 0.0`, `BlendTimeToGo := 0.0` (and keeps
      `Children[0].Weight := 1.0` in additive mode).
    - Clears `SeqNode := None`, then walks from `this` along the last child slot (`Children[last].Anim`) while the last
      child is an `AnimNodeBlendBase` and `SeqNode` is still `None`, setting `SeqNode` if the last child is an
      `AnimNodeSequence`. If `SeqNode` is found, sets that parent's last `AnimBlendChild` flags:
      `bMirrorSkeleton := bMirror` and `bIsAdditive := bAdditive`.
    - Clears `CachedAnimPlayer := None`; if `SkelComponent != None` and `SkelComponent.Owner != None` implements
      `WillowGame.ISimpleAnimPlayer`, stores that owner interface in `CachedAnimPlayer`.

12. **`WillowGame.WillowStaggerAnimNodeBlend`:**
    - Runs implementation B (`AnimNodeBlendBase` init).
    - Copies `Children[1].bMirrorSkeleton := bMirrorStaggerDef` and `Children[2].bMirrorSkeleton := bMirrorStaggerAlt`
      (requiring at least 3 children in `Children`).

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
   `ActiveCameraAnimInstance = None`; only base `AnimNodeSequence` sets `bAutoReleaseWhenFinished = true`.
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
     `TransformReqBone` with parents present (when `!bForceLocalSpaceBlend`);
   - with `BlendPerBone = true` and `BoneBlendDef`, clamps `BlendWeight` to `[0.0, 1.0]` and includes feather-region
     bones in `TransformReqBone`.
7. **All 59 classes:** dispatch table lookup accepts every one of the 59 classes; dedicated tests verify
   `WillowAnimNode_AddCameraBone` (`LocalToCompReqBones` + inverse transform), `AnimNodeSequenceBlendBase`,
   `AnimNodeBlendByProperty` (owner vs `Weapon` fallback), `AnimNodeBlendMultiBone`, `AnimNodeCrossfader` (no-op extra
   step), `AnimNodeRandom` (early-return when playing vs `NotPorted` on RNG repick), `AnimNodeSynch`,
   `AnimNode_MultiBlendPerBone`, `WillowAnimNodeBlendByAimState`, `WillowAnimNodeBlendSwitch` (`DefaultSwitch` hit and
   miss), `WillowAnimNodeBlendTurning`, `WillowAnimNode_Simple`, and `WillowStaggerAnimNodeBlend`.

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
