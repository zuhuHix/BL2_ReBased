## 2026-12-05: Native rules closing the 15 listed NotRead stops in tree_ticks.rs and aim_offset.rs

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-TREE-TICKS-AND-AIM-OFFSET-GAPS`, branch
`docs/native-tree-ticks-and-aim-offset-gaps`); no runtime code is edited here, and separate clean-room lanes implement
these contracts from
[NATIVE_TREE_TICKS_AND_AIM_OFFSET_GAPS.md](../../verification/NATIVE_TREE_TICKS_AND_AIM_OFFSET_GAPS.md). Every native
rule is **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Record clean-room native rules and host-boundary classifications closing the **15** listed `NotRead` stops across
`crates/ow-world/src/world/tree_ticks.rs` (**8 of 8 listed closed**) and `crates/ow-world/src/world/aim_offset.rs`
(**7 of 7 listed closed**):

1. **`crates/ow-world/src/world/tree_ticks.rs` (8 listed `NotRead` sites closed):**
   - **`AUTO_NAME_ISSUING` (`tree_ticks.rs:241`):** `WillowGame.WillowAnimNodeSequenceAdditiveBlend.SetAnim` invokes
     the parent `SetAnim` first and then formats `"Add_"` + the node's current `AnimSeqName` (NOT the `NewSeqName`
     argument). When `bIsIssuingNotifies` is set and `AnimSeqName` is a non-`None` name `X`, the parent `SetAnim(None)`
     returns early leaving `AnimSeqName == X`, so the built additive name is `"Add_" + X` (otherwise `"Add_None"`).
     Implement directly (zero refusal).
   - **`per_node_step` (`tree_ticks.rs:288`):** exhaustive scan of all 57 native `AnimNode` / `AnimTree` classes in
     `Borderlands2.exe` confirms exactly three bodies for the per-node `UpdateAnimations` hook: 52 classes share the
     empty no-op stub, 3 classes are the sequence family (`AnimNodeSequence`, `WillowAnimNodeSequence`,
     `WillowAnimNodeSequenceAdditiveBlend`), and 2 classes (`AnimNodeSequenceBlendBase`,
     `AnimNodeSequenceBlendByAim`) run the sequence reset plus clearing each `Anims[i].AnimInfo` (`AnimSeqName = None`,
     `AnimSeq = None`, `AnimLinkupIndex = -1`) while preserving `Anims[i].AnimName`. Implement full `AnimNode`
     hierarchy dispatch; non-`AnimNode` / stand-in classes reclassify as `NotPorted`.
   - **`SEQUENCE_CHANGES` (`tree_ticks.rs:297`):** when old `AnimSeq` is non-null, `SetAnim(None)` clears native pose
     caches (`CachedNumDesiredBones = 0`) and calls `AnimUnset` on each non-null entry of `old_AnimSeq.MetaData`.
     Exhaustive scan of all `Engine.AnimMetaData` classes finds only 3 classes: base `AnimMetaData` (no-op) and
     `AnimMetaData_SkelControl` / `AnimMetaData_SkelControlKeyFrame` (shared body: looks up each non-`None` name in
     `SkelControlNameList` on `SkelComponent` and detaches the sequence node). Implement empty / base-`AnimMetaData` /
     no-`SkelComponent` / empty-list cases directly; active `AnimMetaData_SkelControl` detach reclassifies as
     `NotPorted`.
   - **`LINKUP` (`tree_ticks.rs:263`):** full `Engine.AnimSet` mesh link-up index lookup and link-up table builder read
     (caches mesh pathname as an interned name, resolves or appends an entry in native-only `AnimSet.LinkupCache` /
     `SkelMesh2LinkupCache`, maps `RefSkeleton` bones to `TrackBoneNames`, writes `AddAnimSeq` and
     `AddAnimLinkupIndex`). Reclassify to `NotPorted` (native-only transient link-up cache boundary).
   - **`NOT_LOADED` (`tree_ticks.rs:200`, callers `228, 254, 273`) and `TICK_NODE_NOT_LOADED` (`tree_ticks.rs:280`):**
     `UpdateAnimations` never lazy-loads. Reclassify to `NotPorted` (host residency boundaries).
2. **`crates/ow-world/src/world/aim_offset.rs` (7 listed `NotRead` sites closed):**
   - **`PAST_A_BYTE` (`aim_offset.rs:203, 207, 220, 228` — 4 sites):** `Engine.AnimNodeAimOffset` required-bones
     rebuilding and parent-bone insertion perform no `> 256` bone or `> 255` component check: `AimCpntIndexLUT` has
     length `RefSkeleton.Num()`, bone and component indices truncate to low 8 bits (`mod 256`) on store, and
     parent-bone insertion operates on byte indices (truncating `ParentIndex` to low 8 bits). Implement directly
     (adding only a `NotPorted` cycle-safety guard if truncated parent indices ever cycle on a synthetic `> 256`-bone
     skeleton).
   - **`NODE_NOT_LOADED` (`aim_offset.rs:298`), `TEMPLATE_NOT_LOADED` (`aim_offset.rs:317`), and `COMPONENT_NOT_LOADED`
     (`aim_offset.rs:341`) — 3 sites:** `SetActiveProfileByName`, `SetActiveProfileByIndex`, and required-bones
     rebuilding operate strictly on resident objects. Reclassify all three to `NotPorted`.

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python tools/decisions_index.py --check --baseline origin/main --at HEAD`,
  `python -I -S tools/leak_gate.py --range origin/main..HEAD`, and `git diff --check origin/main...HEAD`.
- All native rules remain **UNVERIFIED** until confirmed in the running game via `bl-sdk`.
