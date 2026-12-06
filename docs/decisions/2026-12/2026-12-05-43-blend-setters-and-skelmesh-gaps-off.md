## 2026-12-05: Implement animation blend setters and `SetSkeletalMesh` reattach gaps in `ParityMode::Off`

AI-assisted (Antigravity). Clean-room Rust implementation (`IMPL-BLEND-SETTERS-AND-SKELMESH-GAPS`) of the own-words
specification in `docs/verification/NATIVE_BLEND_SETTERS_AND_SKELMESH_GAPS.md` (PR `#912`, decision `2026-12-05-39`;
merge dependency on PR `#912` for the referenced verification record) closing all behavioural `NotRead` stops in
`crates/ow-world/src/world/blend_setters.rs` and `crates/ow-world/src/world/skeletal_mesh.rs`.

### Context

`crates/ow-world/src/world/blend_setters.rs` previously stopped with `Missing::NotRead` on six behavioural paths
(`FindAllAnimNodes` without a live tick list, `SetBlendTarget` subclasses outside `AnimNodeBlend` /
`WillowAnimNodeFeatherBlend`, `SetBlendTarget` not-rendered check with `SkelComponent == None` or the engine-wide
editor flag, and `AnimNodeBlendList.SetActiveChild`), and `crates/ow-world/src/world/skeletal_mesh.rs` refused any
`bAttached == true` component at row 9 (`ATTACHED`) with `Missing::NotRead`.

### Decision

Implement all six behavioural paths in `ParityMode::Off` only (`ParityMode::Reference` unchanged; zero
`native_shadows()`):

1. **`AnimNode.FindAllAnimNodes` (`NO_TICK_LIST` fallback):** when `SkelComponent` is `None`, `AnimTickArray` is empty,
   or `SkelComponent.Animations != receiver`, traverse pre-order depth-first from the receiver across
   `Engine.AnimNodeBlendBase` `Children[*].Anim` with first-visit deduplication (explicit Off choice: per-call visited
   set without mutating transient `SearchTag`, keeping no-match calls write-free). Loader guards (`FIND_NOT_LOADED`)
   remain unchanged for unloaded `SkelComponent`, tick-list candidates, and traversed child nodes.
2. **`AnimNodeBlend.SetBlendTarget` (9-class census, 6 registration keys, `GIsEditor == false`):** bind all six cooked
   script declarations (`AnimNodeBlend`, `AnimNodeAdditiveBlending`, `AnimNodeBlendPerBone`,
   `WillowAnimNodeFeatherBlend`, `WillowAnimNode_AddCameraBone`, `WillowAnimNode_Simple`) and dispatch across all nine
   `AnimNodeBlend` classes (base 4, additive/per-bone 4, conditional-additive `WillowAnimNode_Simple` via `bAdditive`).
   Check `bSkipBlendWhenNotRendered` before `BlendTime > 0.0` (refusing `SkelComponent == None` with `VmError::Script`
   and keeping `NOT_RENDERED_COMPONENT` for unloaded handles), treat `GIsEditor` as `false`, preserve negative
   `BlendTime` when not-rendered skip does not trigger, and apply the additive tail (`Children[0].Weight = 1.0`) on
   both timed and immediate paths.
3. **`AnimNodeBlendList.SetActiveChild` (20-class census + `ReplayAnim` / `PlayAnim`):** implement the shared body
   across all 20 cooked `AnimNodeBlendList` subclasses (clamping out-of-range `ChildIndex` to `0`, computing
   `eff = (1.0 - w) * BlendTime` for `BlendTime > 0.0` with becoming-relevant and not-rendered skips where
   `SkelComponent == None` does not skip, updating `TargetWeight`, snapping `Children[i].Weight` when `eff == 0.0`,
   preserving negative `BlendTime` without snapping, and running `AnimNodeSequence.ReplayAnim()` on
   `Engine.AnimNodeSequence` subclasses when `bPlayActiveChild` is true, including `CachedNumDesiredBones = Byte(0)`,
   `bForceRefposeWhenNotPlaying` -> `SetForceRefPose(false)` deferred reattach, read-only `Owner.OnAnimPlay`
   preflight + post-write dispatch, and `LayerAbsent("camera animation playback")` for non-looping `CameraAnim`).
4. **`SkeletalMeshComponent.SetSkeletalMesh` row 9 (`ATTACHED`):** validate and read `ActorComponent.Scene`. When
   `Scene` is zero/null, the scoped component reattach guard is a no-op even when `bAttached` is true (leaving
   `bAttached`, `Scene`, and `Owner` intact and `SpaceBases` empty). When `Scene` is non-zero and (`bAttached` is true
   or old `SkeletalMesh` is `None`), refuse with `NotYet { LayerAbsent("the render scene") }`. All seven VM loader and
   `SkelMeshComponentLODInfo` schema guards remain unchanged.
5. **Skipped-decode & ancestry-order guards (`blend_setters.rs`, `skeletal_mesh.rs`):**
   - Guard all property reads in `blend_setters::read_as` and `skeletal_mesh` (`SkeletalMesh`, `bAttached`, `Scene`)
     with `DefStore::is_skipped_or_inherited` -> write-free `NotYet { NotRead }`, and check `AnimNodeSequence` class
     layout/ancestry before child residency in `SetActiveChild`'s `ReplayAnim` path.

### Verification status

- **UNVERIFIED in the running game.** Every rule is coded from `docs/verification/NATIVE_BLEND_SETTERS_AND_SKELMESH_GAPS.md`,
  cross-checked against cooked `Engine.upk`, `GearboxFramework.upk`, and `WillowGame.upk` (confirming notably that
  `AnimNode.CachedNumDesiredBones` is `Core.ByteProperty` and `SkeletalMeshComponent.bForceRefpose` is
  `Core.IntProperty`), and covered by synthetic tests in `crates/ow-world/src/world/blend_setters_tests.rs` and
  `crates/ow-world/src/world/skeletal_mesh_change_tests.rs`. No live `bl-sdk` session was run.
