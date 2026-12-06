## 2026-12-05: Per-node animation initialisation gaps and full 59-class census in `ParityMode::Off`

AI-assisted (Antigravity). Clean-room implementation closing every behavioural `NotRead` stop in `crates/ow-world/src/world/anim_node_init.rs` across all 59 `Engine.AnimNode` subclasses for `ParityMode::Off`, coded strictly from `docs/verification/NATIVE_ANIM_NODE_INIT_GAPS.md` (docs PR `#908`, decision `2026-12-05-35`, merge dependency for this PR). `ParityMode::Reference` is unchanged. Every rule remains **UNVERIFIED** in the running game.

### What changed

- **7 behavioural edges retired (`ParityMode::Off`):**
  - `ON_INIT`: dispatches zero-arg `OnInit` via `actors::send_event` right after base `AnimNode` writes (before B and subclass steps) whenever `bCallScriptEventOnInit` is true.
  - `SEQUENCE_CHANGE`: clears `CachedBoneAtoms` (when declared) and iterates `oldAnimSeq.MetaData`, removing matching skeletal controls named in `AnimMetaData_SkelControl` / `AnimMetaData_SkelControlKeyFrame`'s `SkelControlNameList` from `MetaDataSkelControlList`.
  - `CAMERA`: stops `ActiveCameraAnimInstance` (`bFinished = true`, `MoveTrack`/`MoveInst`/`SourceAnimNode = None`, `ActiveCameraAnimInstance = None`), setting `bAutoReleaseWhenFinished = true` on base `AnimNodeSequence` subclasses and leaving it untouched on `WillowGame.WillowAnimNodeSequence`.
  - `ADDITIVE_AUTO_NAME_ISSUING` and `ADDITIVE_LINKUP`: runs `"Add_None"` + `SetAddAnim` unconditionally after base `SetAnim`, and on a matched `AnimSequence` builds/caches `AnimSet.LinkupCache` (`BoneToTrackTable`), `BoneUseAnimTranslation`, and `ForceUseMeshTranslation` (handling cooked `ByteProperty` and `BoolProperty` element kinds), storing the link-up index into `AddAnimLinkupIndex`.
  - `set_active_child`: implements `AnimNodeBlendList.SetActiveChild` (clamping index, computing effective blend time, updating `TargetWeight`/`Children[*].Weight`/`BlendTimeToGo`/`ActiveChildIndex`, calling `ReplayAnim`/`PlayAnim` when `bPlayActiveChild` is true) and `AnimNodeSlot.SetTargetAnim` (updating weights, clearing `bIsPlayingCustomAnim` for slot 0, rebalancing `Children[0].Weight`, clearing `bCauseActorAnimEnd` and firing `OnAnimEnd(child, 0.0, 0.0)` on `Owner`).
  - `ENTRY_WEIGHTS`: implements `AnimNodeSpecialMoveBlend` / `WillowAnimNode_WeaponRecoil` per-entry per-bone weight builds (`BlendPerBone = false` empties `PerBoneWeights`/`TransformReqBone`; `BlendPerBone = true` resolves `BoneBlendDef.BoneBlends` or `BoneNames` against the reference skeleton, writes clamped weights and `EnsureParentsPresent` `TransformReqBone` when `!bForceLocalSpaceBlend`).
  - Loader preconditions (`ADDITIVE_NOT_LOADED` and `OWNER_RECORD` interface loader guards) remain unchanged.
- **Complete 59-class `Engine.AnimNode` census:**
  - Expands `kind_of` to all 59 cooked `Engine.AnimNode` subclasses (46 across A-H/Slot including `WillowAnimNode_AddCameraBone`'s inverse reference-pose `BoneAtom` builder override, plus 13 across 12 dedicated overrides: `AnimNodeSequenceBlendBase`/`AnimNodeSequenceBlendByAim`, `AnimNodeBlendByProperty`, `AnimNodeBlendMultiBone` with `SourceRequiredBones` on the node, `AnimNodeCrossfader` reducing to B, `AnimNodeRandom` early-return vs `NotYet::NotPorted` on RNG repick, `AnimNodeSynch`, `AnimNode_MultiBlendPerBone`, `WillowAnimNodeBlendByAimState`, `WillowAnimNodeBlendSwitch`, `WillowAnimNodeBlendTurning`, `WillowAnimNode_Simple`, and `WillowStaggerAnimNodeBlend`).

- **Hardening (decode-skip, ancestry, and partial-write tracking):**
  - Wired `DefStore::is_skipped_or_inherited` (+ 64-hop runtime `archetype` chain) -> write-free `NotYet::not_read` into `anim_node_init::read`, upgraded `is_a` / `owner_implements_simple_anim_player` to `Vm::is_child_checked` (refusing undefined class stubs), checked `AnimMetaData_SkelControl` ancestry before residency, added finite validation on `BranchInfo.PerBoneWeightIncrease`, and switched `write_head`/`write_tail` to `pools::after_counted_writes` (tracking `class_code_loads`).

### Verification

- Cooked UPK cross-check against `Engine.upk`, `GearboxFramework.upk`, `WillowGame.upk`, and `Core.upk` via `ow-package --exports` (all 59 `Engine.AnimNode` classes verified; confirmed `AnimNodeBlendMultiBone.SourceRequiredBones` on node, `AnimSet.BoneUseAnimTranslation`/`ForceUseMeshTranslation` element `ByteProperty`, `AnimNodeSpecialMoveBlend.bForceLocalSpaceBlend` on node, `WillowAnimNode_AddCameraBone.CachedRefBoneCompSpaceTransform` as `Core.Object.BoneAtom`).
- Synthetic unit tests in `crates/ow-world/src/world/anim_tree_copy_tests.rs` (including direct, cooked-archetype-inherited, and runtime-archetype-inherited decode-skip, ancestry-before-residency, and undefined-stub regressions; `ParityMode::Reference` unchanged).
- All rules remain **UNVERIFIED** in the running game (no real-game session run).
