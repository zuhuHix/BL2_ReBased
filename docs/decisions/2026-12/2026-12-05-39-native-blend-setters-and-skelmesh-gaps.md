## 2026-12-05: Close behavioural NotRead gaps in blend setters and SetSkeletalMesh reattach

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-BLEND-SETTERS-AND-SKELMESH-GAPS`, branch
`docs/native-blend-setters-and-skelmesh-gaps`); no runtime code is edited here, and a separate clean-room lane
implements these contracts from
[NATIVE_BLEND_SETTERS_AND_SKELMESH_GAPS.md](../../verification/NATIVE_BLEND_SETTERS_AND_SKELMESH_GAPS.md). Every rule
is **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Record clean-room behavioural contracts for a follow-up implementation lane to close every remaining behavioural
`NotRead` stop in `crates/ow-world/src/world/blend_setters.rs` (6 of 8 sites; 2 `FIND_NOT_LOADED` loader guards stay
unchanged) and `crates/ow-world/src/world/skeletal_mesh.rs` (1 of 8 sites, `ATTACHED` row 9; 7 residency and LOD-entry
schema guards stay unchanged; runtime refusals remain on `main` awaiting implementation):

1. **`AnimNode.FindAllAnimNodes` (`NO_TICK_LIST` fallback):** when `SkelComponent == None`, `AnimTickArray` is empty,
   or `SkelComponent.Animations != receiver`, traverse the graph in pre-order depth-first order with first-visit
   deduplication (`GetNodes`, 2 implementations across all 59 `AnimNode` subclasses: leaf `AnimNode` and recursive
   `AnimNodeBlendBase`), appending matching `NodeName` entries without clearing `OutNodes` and keeping load-free
   `FIND_NOT_LOADED` guards.
2. **`AnimNodeBlend.SetBlendTarget` (`unread_body`, `NOT_RENDERED_FLAG`, `NOT_RENDERED_COMPONENT`):**
   - Complete 9-class census (3 native bodies: base on 4 classes, additive/per-bone setting `Children[0].Weight = 1.0`
     after base on 4 classes, and `WillowAnimNode_Simple` switching between additive and base on `bAdditive`), plus all
     6 script-declared `SetBlendTarget(float,float)` registration keys.
   - Confirm the engine-wide not-rendered flag is `GIsEditor` (`false` in the shipping game, matching
     `NATIVE_PARTICLE_ACTIVATION.md`), closing `NOT_RENDERED_FLAG`.
   - `SetBlendTarget` does not null-check `SkelComponent` when `bSkipBlendWhenNotRendered` is true (Off rejects `None`
     with `VmError::Script` and keeps `NOT_RENDERED_COMPONENT` only as the unloaded-handle loader guard).
3. **`AnimNodeBlendList.SetActiveChild` (`SET_ACTIVE_CHILD`):**
   - Complete 20-class census (1 shared native body), including `ChildIndex` clamping, becoming-relevant and not-rendered
     shortcuts (with an explicit `SkelComponent != None` check, unlike `SetBlendTarget`), `(1 - w) * BlendTime` scaling,
     negative-`BlendTime` non-snap semantics, `TargetWeight` / `Children[i].Weight` writes, and `bPlayActiveChild`
     calling `AnimNodeSequence.ReplayAnim()` -> `PlayAnim(bLooping, Rate, 0.0)` (1 shared implementation across all 5
     `AnimNodeSequence` subclasses, including cached-atom clearing, optional `SetForceRefPose(false)`, optional
     `Owner.OnAnimPlay`, and `LayerAbsent` if a non-looping `CameraAnim` is set).
4. **`SkeletalMeshComponent.SetSkeletalMesh` (`ATTACHED`, row 9):**
   - The scoped reattach guard (`FComponentReattachContext`) tests `ActorComponent.Scene` before detaching or
     re-attaching. When `Scene` is zero/null (the port's empty-scene state), it is an exact no-op even when `bAttached`
     is true.
   - When `Scene` is non-zero (and `bAttached` is true or the old `SkeletalMesh` is `None`), refuse write-free with
     `LayerAbsent("the render scene")` rather than `NotRead`.

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python tools/decisions_index.py --check`, `python -I -S tools/leak_gate.py`, and `git diff --check`.
- All native rules remain **UNVERIFIED** until confirmed in the running game via `bl-sdk`.
