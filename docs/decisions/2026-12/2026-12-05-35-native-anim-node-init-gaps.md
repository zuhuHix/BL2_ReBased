## 2026-12-05: Close the remaining per-node animation initialisation `NotRead` gaps (all 59 `AnimNode` subclasses)

AI-assisted (Antigravity). Clean-room native analysis (`ANALYST-ANIM-NODE-INIT-GAPS`) supplying behavioural contracts
for a follow-up implementation lane to close all behavioural `NotRead` stops in
`crates/ow-world/src/world/anim_node_init.rs` via `docs/verification/NATIVE_ANIM_NODE_INIT_GAPS.md`. No runtime code
changed in this branch (runtime refusals remain on `main` until implemented); implementation belongs to a separate
clean-room lane.

### Context

`docs/verification/NATIVE_ANIM_NODE_INIT.md` documented the eight `InitAnim` implementations reached on Maya's
`AnimTree_Player` (17 classes) and left seven behavioural edges unread (`ON_INIT`, `SEQUENCE_CHANGE`, `CAMERA`,
`ADDITIVE_AUTO_NAME_ISSUING`, `ADDITIVE_LINKUP`, `set_active_child`, `ENTRY_WEIGHTS`), plus every `Engine.AnimNode`
subclass outside Maya's 17-class table (`unknown_class`). Phase 4 NPCs, weapons, vehicles, and special moves introduce
additional `AnimNode` classes and hit these edges during `InitAnimTree`.

### Decision

Adopt the own-words `ParityMode::Off` specification in `docs/verification/NATIVE_ANIM_NODE_INIT_GAPS.md` for all seven
unread behavioural edges and all 59 `Engine.AnimNode` subclasses across the nine cooked code packages:

1. **`ON_INIT`:** confirmed event name `OnInit` (zero arguments) dispatched on the node when `bCallScriptEventOnInit`
   is set, after base `AnimNode` writes.
2. **`SEQUENCE_CHANGE`:** clears cached bone-atom state and runs `AnimMetaData` sequence-end cleanup over the previous
   `AnimSequence.MetaData` (no-op on `Engine.AnimMetaData`; removes matched skeletal controls from
   `MetaDataSkelControlList` on `AnimMetaData_SkelControl` / `AnimMetaData_SkelControlKeyFrame`).
3. **`CAMERA`:** stops `ActiveCameraAnimInstance` (`bFinished` set to `true`, clears `MoveTrack`, `MoveInst`,
   `SourceAnimNode`, clears `ActiveCameraAnimInstance` to `None`, and sets `bAutoReleaseWhenFinished` to `true` on all
   `AnimNodeSequence` classes except `WillowAnimNodeSequence`). Exact when `InterpGroupInst` or its `Group` is `None`;
   refuses write-free with `LayerAbsent` ("Matinee camera-track teardown") when `InterpGroupInst.Group` is non-`None`.
4. **`ADDITIVE_AUTO_NAME_ISSUING` and `ADDITIVE_LINKUP`:** `WillowAnimNodeSequenceAdditiveBlend::SetAnim` runs the
   `"Add_None"` auto-name and `SetAddAnim` path unconditionally (even when `bIsIssuingNotifies` and
   `AnimSeqName != None`); matched additive sequences index `AnimSet.LinkupCache` via `GetMeshLinkupIndex`
   (`BoneToTrackTable`, `BoneUseAnimTranslation`, `ForceUseMeshTranslation`) using the existing `ow-assets` reference
   skeleton reader.
5. **`set_active_child`:** `AnimNodeBlendList::SetActiveChild` (shared by all 20 `AnimNodeBlendList` subclasses,
   including `bPlayActiveChild` -> `ReplayAnim`) and `AnimNodeSlot::SetTargetAnim` (shared by all 4 `AnimNodeSlot` /
   `AnimNodeSpecialMoveBlend` subclasses, including `bCauseActorAnimEnd` -> `OnAnimEnd` on `SkelComponent.Owner`).
6. **`ENTRY_WEIGHTS`:** `AnimNodeSpecialMoveBlend` / `WillowAnimNode_WeaponRecoil` per-entry per-bone weight builder
   over `CustomAnimDef.BlendPerBone`, `BoneBlendDef` (`FeatherBoneBlendDefinition`) or `BoneNames`, `PerBoneWeights`,
   `TransformReqBone`, and `EnsureParentsPresent`.
7. **Complete 59-class census (`unknown_class`):** 46 classes map directly to existing groups A-H and Slot (with
   `WillowAnimNode_AddCameraBone` noted as overriding F's builder virtual for `LocalToCompReqBones` and
   `CachedRefBoneCompSpaceTransform`), and all 13 remaining classes across 12 dedicated `InitAnim` overrides (7 Engine
   overrides covering 8 classes, including `AnimNodeCrossfader` which reduces to B because its extra virtual call is an
   empty no-op in BL2, and 5 WillowGame overrides) are specified in full (`AnimNodeRandom`'s RNG repick path stays
   `NotPorted` until a shared RNG contract exists).

The package/interface loader preconditions (`ADDITIVE_NOT_LOADED` and `NATIVE_SPECIALMOVE_OWNER.md`'s loader guards)
are not unread executable behaviour and remain unchanged.

### Verification status

- **UNVERIFIED in the running game.** Every rule comes from local static analysis of `Borderlands2.exe` and the nine
  cooked code packages; no `bl-sdk` live session was run.
- Fitted field names (`bRecentlyRendered`, `bShouldUseAimAtActor`, `PrevAngle`) are explicitly labelled
  `UNVERIFIED (fitted)` in the verification record.
- Documentation-only change verified with `python tools/decisions_index.py --check`, `python -I -S tools/leak_gate.py`,
  and `git diff --check`.
