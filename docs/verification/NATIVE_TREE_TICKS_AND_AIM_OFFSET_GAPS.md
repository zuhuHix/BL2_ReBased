# Animation tree `UpdateAnimations` and `AnimNodeAimOffset` rebuild: closing the 15 listed unread stops (2026-12-05)

AI-assisted (Antigravity). Analyst-only clean-room documentation lane (`ANALYST-TREE-TICKS-AND-AIM-OFFSET-GAPS`, branch
`docs/native-tree-ticks-and-aim-offset-gaps`, decision `2026-12-05-81`). No runtime code is edited here; separate
clean-room implementer lanes apply these contracts to `crates/ow-world/src/world/tree_ticks.rs` and
`crates/ow-world/src/world/aim_offset.rs`. Every native rule below is drawn from local executable inspection and cooked
package metadata and is **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

**Sources:**
- local read-only Ghidra analysis and exhaustive class-table scans of `Borderlands2.exe` (under the machine lock; raw
  output stays under ignored `local/analysis/tree_aim_gaps/`);
- cooked package layouts via `tools/ghidra/class_layout.py` for `AnimNodeSequenceBlendBase`, `AnimBlendInfo`, and
  `AnimMetaData_SkelControl`;
- prior clean-room verification records: [NATIVE_UPDATEANIMATIONS_TREE_TICKS.md](NATIVE_UPDATEANIMATIONS_TREE_TICKS.md),
  [NATIVE_AIMOFFSET_SET_PROFILE.md](NATIVE_AIMOFFSET_SET_PROFILE.md), and
  [NATIVE_AIMOFFSET_REBUILD.md](NATIVE_AIMOFFSET_REBUILD.md).

---

## 1. Inventory of the 15 listed `NotRead` stops

### 1.1 `crates/ow-world/src/world/tree_ticks.rs` (8 listed `NotRead` sites closed)

`tree_ticks.rs` carries 6 runtime refusal call sites plus the shared `not_read` helper (`tree_ticks.rs:118`) and its
`require` / `lookup` residency callers (`tree_ticks.rs:228, 254, 273`):

| # | Site in `tree_ticks.rs` | Previous stop | Disposition in Off mode |
|---|---|---|---|
| 1 | `tree_ticks.rs:241` (`additive`) | `AUTO_NAME_ISSUING` (`bAutoGenerateAdditiveSeqName` set while `bIsIssuingNotifies` and `AnimSeqName != None`) | **Implement directly** — `WillowGame.WillowAnimNodeSequenceAdditiveBlend.SetAnim` formats `"Add_"` + the node's current `AnimSeqName` (after the parent `SetAnim`), yielding `"Add_" + kept_name` when the notify guard holds and `"Add_None"` otherwise (section 2.1) |
| 2 | `tree_ticks.rs:288` (`plan`) | `per_node_step` (tick-list node outside the 28-class `EMPTY_STEP` allowlist or sequence family) | **Implement across all 57 `AnimNode` classes** — 52 are empty no-ops, 3 are the sequence family, and 2 (`AnimNodeSequenceBlendBase`, `AnimNodeSequenceBlendByAim`) run the sequence reset plus clearing each `Anims[i].AnimInfo`; non-`AnimNode` / stand-in classes reclassify as **`NotPorted`** (section 2.2) |
| 3 | `tree_ticks.rs:297` (`plan`) | `SEQUENCE_CHANGES` (`AnimSeq` non-null when reset runs) | **Implement** when `old_AnimSeq.MetaData` is empty or holds only base `AnimMetaData` (or `AnimMetaData_SkelControl` with no `SkelComponent` / empty `SkelControlNameList`); active `AnimMetaData_SkelControl` unlink reclassifies as **`NotPorted`** (section 2.3) |
| 4 | `tree_ticks.rs:263` (`additive`) | `LINKUP` (additive sequence lookup found a matching `AnimSequence`) | **Full algorithm read** (animation-set mesh link-up lookup and table builder); native-only `LinkupCache` / `SkelMesh2LinkupCache` boundary reclassifies as **`NotPorted`** (section 2.4) |
| 5–8 | `tree_ticks.rs:118, 200, 280` (and residency callers `228, 254, 273`) | `NOT_LOADED` (`refuse_not_loaded`) and `TICK_NODE_NOT_LOADED` | **`NotPorted`** — `UpdateAnimations` operates strictly on resident objects and never lazy-loads (section 2.5) |

### 1.2 `crates/ow-world/src/world/aim_offset.rs` (7 listed `NotRead` sites closed)

| # | Site in `aim_offset.rs` | Previous stop | Disposition in Off mode |
|---|---|---|---|
| 1–4 | `aim_offset.rs:203, 207, 220, 228` (`rebuild_lists`) | `PAST_A_BYTE` (`skeleton.len() > 256`, `bones.len() > 255`, byte casts) | **Implement directly** — binary has no count limit; `AimCpntIndexLUT` has length `RefSkeleton.Num()`, bone and component indices truncate to low 8 bits (`mod 256`) on store, and parent-bone insertion operates on byte indices (section 3.1) |
| 5 | `aim_offset.rs:298` (`plan`) | `NODE_NOT_LOADED` | **`NotPorted`** — host residency boundary (section 3.2) |
| 6 | `aim_offset.rs:317` (`plan`) | `TEMPLATE_NOT_LOADED` | **`NotPorted`** — host residency boundary (section 3.2) |
| 7 | `aim_offset.rs:341` (`plan`) | `COMPONENT_NOT_LOADED` | **`NotPorted`** — host residency boundary (section 3.2) |

---

## 2. `UpdateAnimations` per-node step (`crates/ow-world/src/world/tree_ticks.rs`)

### 2.1 Additive auto-name while issuing notifies (`tree_ticks.rs:241`, `AUTO_NAME_ISSUING`)

Inspection of `WillowGame.WillowAnimNodeSequenceAdditiveBlend.SetAnim(NewSeqName)` settles the exact name source when
`bAutoGenerateAdditiveSeqName` is true (`UNVERIFIED` in game):

1. It first calls the parent `Engine.AnimNodeSequence.SetAnim(NewSeqName)` (during `UpdateAnimations`, `NewSeqName` is
   `None`).
   - If `bIsIssuingNotifies` is false **or** the node's `AnimSeqName` already equals `NewSeqName`, the base call writes
     `AnimSeqName = NewSeqName` (`None`), clears `AnimSeq = None`, and sets `AnimLinkupIndex = -1`.
   - If `bIsIssuingNotifies` is true **and** the node's `AnimSeqName` differs from `NewSeqName` (the notify guard
     holds), the base call returns early without modifying `AnimSeqName`, `AnimSeq`, or `AnimLinkupIndex`.
2. Immediately afterward, if `bAutoGenerateAdditiveSeqName` is set, the override converts the node's current
   **`AnimSeqName`** (NOT the `NewSeqName` parameter) to text, prepends `"Add_"`, interns the resulting name, writes it
   to `AddAnimSeqName`, and calls `SetAddAnim(AddAnimSeqName)`.
3. Therefore, during `UpdateAnimations` (which invokes `SetAnim(None)`):
   - When the notify guard does **not** hold: the node's `AnimSeqName` has just been set to `None`, so the built name
     is `"Add_None"`.
   - When the notify guard **does** hold (`bIsIssuingNotifies == true` and `AnimSeqName` is a non-`None` name `X`):
     the node's `AnimSeqName` still holds `X`, so the built name is **`"Add_" + X`**.

**Clean-room Off contract (`tree_ticks.rs:241`):**
- Remove the `AUTO_NAME_ISSUING` refusal completely.
- When `bAutoGenerateAdditiveSeqName` is set: build the target additive name text as `"Add_None"` when the notify guard
  does not hold, or `"Add_" + kept_name_text` when the notify guard holds.
- Look up that exact text in preflight (without interning), and intern and write it to `AddAnimSeqName` during commit.

### 2.2 Exhaustive scan of all 57 `Engine.AnimNode` classes (`tree_ticks.rs:288`, `per_node_step`)

An exhaustive scan of all **57** native `AnimNode` and `AnimTree` classes registered in `Borderlands2.exe` for the
per-node hook invoked by `Engine.SkeletalMeshComponent.UpdateAnimations` yields **exactly three distinct bodies across
the entire engine** (`UNVERIFIED` in game):

1. **52 of 57 classes — empty no-op stub:** every `AnimNode` and `AnimTree` class outside `AnimNodeSequence` (including
   `AnimNode`, `AnimNodeBlendBase`, `AnimTree`, `WillowAnimTree`, `AnimNodeAimOffset`, `WillowAnimNodeAimOffset`,
   `WillowAnimNodeAimOffset_BoundaryTurret`, `AnimNodeBlend*`, `WillowAnimNodeBlend*`, `AnimNodeSlot`,
   `WillowAnimNodeSlot`, `AnimNodePlayCustomAnim`, `AnimNodeCrossfader`, `AnimNodeMirror`, `AnimNodeRandom`,
   `AnimNodeScalePlayRate`, `AnimNodeScaleRateBySpeed`, `AnimNodeSynch`, `AnimNode_MultiBlendPerBone`,
   `AnimNodeSpecialMoveBlend`, `WillowAnimNodeFeatherBlend`, `WillowStaggerAnimNodeBlend`, and every
   `WillowAnimNode_*` subclass).
2. **3 of 57 classes — `Engine.AnimNodeSequence` body:** `Engine.AnimNodeSequence`, `WillowGame.WillowAnimNodeSequence`,
   and `WillowGame.WillowAnimNodeSequenceAdditiveBlend`. Saves `AnimSeqName`, calls virtual `SetAnim(None)`, restores
   `AnimSeqName`, and writes `CachedNumDesiredBones = 0`.
3. **2 of 57 classes — `Engine.AnimNodeSequenceBlendBase` body:** `Engine.AnimNodeSequenceBlendBase` and
   `Engine.AnimNodeSequenceBlendByAim`. Runs the exact same sequence reset (saves `AnimSeqName`, calls virtual
   `SetAnim(None)`, restores `AnimSeqName`, sets `CachedNumDesiredBones = 0`), then iterates `Anims` (an array of
   `AnimBlendInfo` structs): for each element `Anims[i]`, saves `Anims[i].AnimName`, clears `Anims[i].AnimInfo`
   (`AnimSeqName = None`, `AnimSeq = None`, `AnimLinkupIndex = -1`), and restores `Anims[i].AnimName`.

**Clean-room Off contract (`tree_ticks.rs:288`):**
- Replace the 28-class `EMPTY_STEP` allowlist with full `Engine.AnimNode` hierarchy dispatch:
  - `Engine.AnimNodeSequenceBlendBase` (and subclasses such as `AnimNodeSequenceBlendByAim`): run the sequence reset
    plus clearing each `Anims[i].AnimInfo` (`AnimSeqName = None`, `AnimSeq = None`, `AnimLinkupIndex = -1`) while
    preserving `Anims[i].AnimName`.
  - `WillowGame.WillowAnimNodeSequenceAdditiveBlend` (and script-only subclasses): run the sequence reset plus the
    additive override.
  - `Engine.AnimNodeSequence` (and subclasses outside the two above): run the plain sequence reset.
  - Any other `Engine.AnimNode` subclass: empty **no-op** (covering all 52 empty-step classes).
- If a tick-list entry's class is not an `Engine.AnimNode` subclass (for example, an engine-native stand-in class whose
  super chain does not reach `Engine.AnimNode`), refuse with **`NotPorted`**, not `NotRead`.

### 2.3 Sequence-change cache clear and `MetaData` pass (`tree_ticks.rs:297`, `SEQUENCE_CHANGES`)

When `Engine.AnimNodeSequence.SetAnim(None)` runs (notify guard does not hold) and the node's previous `AnimSeq` was
non-null (`old_AnimSeq != None`), `SetAnim` performs two steps (`UNVERIFIED` in game):

1. **Clear pose caches:** empties the node's native-only `CachedBoneAtoms` and `CachedCurveKeys` buffers and writes
   `CachedNumDesiredBones = 0` (which `UpdateAnimations` also writes at the end of the node step).
2. **Walk `old_AnimSeq.MetaData`:** iterates `old_AnimSeq.MetaData` and calls the metadata `AnimUnset(node)` hook on
   each non-null entry. An exhaustive scan of all `Engine.AnimMetaData` classes registered in `Borderlands2.exe` finds
   **only three classes**:
   - **`Engine.AnimMetaData`:** empty **no-op**.
   - **`Engine.AnimMetaData_SkelControl`** and **`Engine.AnimMetaData_SkelControlKeyFrame`:** share one body. When
     `node.SkelComponent != None`, iterates `SkelControlNameList`; for each non-`None` name, calls
     `SkelComponent.FindSkelControl(name)` and, if a control is found, removes this sequence node from that skel
     control's active sequence list. When `node.SkelComponent == None` or `SkelControlNameList` has no non-`None`
     entries, it is a **no-op**.

**Clean-room Off contract (`tree_ticks.rs:297`):**
- When `old_AnimSeq` is non-null and the reset runs:
  - Require `old_AnimSeq` to be resident (else **`NotPorted`**).
  - Read `old_AnimSeq.MetaData`. For each non-null entry:
    - Require the entry to be resident (else **`NotPorted`**).
    - If its class is `Engine.AnimMetaData` (base class): **no-op**.
    - If its class is `Engine.AnimMetaData_SkelControl` or `Engine.AnimMetaData_SkelControlKeyFrame`: if
      `node.SkelComponent == None` or `SkelControlNameList` contains no non-`None` name, **no-op**; otherwise refuse
      with **`NotPorted`** (native `SkelControlBase` lookup/detach is not yet ported).
    - Any other / stand-in metadata class: **`NotPorted`**.
  - When all metadata entries are no-ops (including an empty `MetaData` array), proceed with the sequence reset
    without refusal. (The native-only `CachedBoneAtoms` and `CachedCurveKeys` buffers do not exist as reflected slots
    in the headless VM; `CachedNumDesiredBones` is written to `0`.)

### 2.4 Additive sequence mesh link-up (`tree_ticks.rs:263`, `LINKUP`)

Full inspection of `WillowGame.WillowAnimNodeSequenceAdditiveBlend.SetAddAnim`, `Engine.AnimSet` mesh link-up index
lookup, and mesh link-up table construction settles the mesh link-up step (`UNVERIFIED` in game):

1. When `FindAnimSequence` matches a resident `AnimSequence` (`FoundSeq`):
   - Writes `node.AddAnimSeq = FoundSeq`.
   - Fetches `AnimSet = FoundSeq.Outer`.
   - Resolves the mesh link-up index for `SkelComponent.SkeletalMesh` on `AnimSet`:
     - Ensures the mesh's full pathname is cached as an interned name on `SkeletalMesh`.
     - Looks up that name in `AnimSet`'s native-only `SkelMesh2LinkupCache` map (from mesh name to index).
     - On cache hit: returns the stored index into `AnimSet.LinkupCache`.
     - On cache miss: appends a new mesh link-up entry at `idx = AnimSet.LinkupCache.Length`, records
       `MeshPathName` mapping to `idx` in `SkelMesh2LinkupCache`, and builds the link-up entry for
       `(SkeletalMesh, AnimSet)`, which:
       - builds `BoneToTrackTable` (one int per `RefSkeleton` bone, giving its matching track index in
         `AnimSet.TrackBoneNames`, or `-1` if absent);
       - when `AnimSet`'s cached translation-flag byte arrays do not yet match `TrackBoneNames.Length`, populates them
         from `AnimSet.UseTranslationBoneNames` and `AnimSet.ForceMeshTranslationBoneNames`;
       - validates duplicate track mappings and returns `idx`.
   - Writes `node.AddAnimLinkupIndex = idx`.
   - When an internal tracking global is non-zero, sets a tracking bit on `FoundSeq`.

**Clean-room Off contract (`tree_ticks.rs:263`):**
- Because `AnimSet.LinkupCache` and `AnimSet.SkelMesh2LinkupCache` are native-only transient caches not modelled as
  reflected properties on `AnimSet` (and require the `SkeletalMesh` reference-skeleton asset), refusing when an
  additive sequence lookup finds a match is a **host native-cache port boundary (`NotPorted`)**, not `NotRead`. (If a
  future implementer adds a host link-up cache service, the exact algorithm above can populate `AddAnimSeq` and
  `AddAnimLinkupIndex` directly.)

### 2.5 Host residency boundaries (`tree_ticks.rs:118, 200, 280` and callers `228, 254, 273`)

`Engine.SkeletalMeshComponent.UpdateAnimations` and `SetAddAnim` operate strictly on resident objects (`Animations`,
`AnimTickArray` entries, `SkelComponent`, `AnimSets`, and `Sequences`) and never trigger lazy package loads. Both
`NOT_LOADED` (`refuse_not_loaded`, line 200) and `TICK_NODE_NOT_LOADED` (line 280) reclassify from `NotRead` to
**`NotPorted`**.

---

## 3. `Engine.AnimNodeAimOffset` required-bones rebuild (`crates/ow-world/src/world/aim_offset.rs`)

### 3.1 Bone and component counts past a byte (`aim_offset.rs:203, 207, 220, 228`, `PAST_A_BYTE`)

Inspection of `Engine.AnimNodeAimOffset` required-bones list rebuilding and parent-bone insertion settles all four
`PAST_A_BYTE` sites completely (`UNVERIFIED` in game):

1. **No count limit exists in the executable** for either `RefSkeleton.Num() > 256` or `AimComponents.Num() > 255`.
2. `AimCpntIndexLUT` is allocated to the full 32-bit `RefSkeleton.Num()` byte count (even when greater than 256) and
   filled with `255`.
3. For each component index `i` in `0 .. AimComponents.Num()`:
   - Looks up `BoneName` in `RefSkeleton`, yielding full 32-bit bone index `b` (or `-1` if absent, skipping the
     component).
   - Appends **`(b & 255)`** (the low 8 bits of `b`, wrapping modulo 256) to `RequiredBones`.
   - Writes **`(i & 255)`** (the low 8 bits of `i`, wrapping modulo 256; note `i == 255` writes `255` which aliases the
     unset sentinel, and `i == 256` wraps to `0`) into `AimCpntIndexLUT[b]` using the full untruncated `b` as the
     table index.
4. Sorts `RequiredBones` in ascending unsigned-byte order (`0..=255`).
5. Runs parent-bone insertion over `RequiredBones` as a byte array:
   - At cursor `k`, reads `b = RequiredBones[k]` (an unsigned byte `0..=255`).
   - When `b == 0` or `b >= RefSkeleton.Num()`, advances `k += 1`.
   - Otherwise reads `parent_byte = (RefSkeleton[b].ParentIndex & 255)` (low 8 bits of the parent bone index).
   - When `parent_byte` is not already present anywhere in `RequiredBones`, inserts `parent_byte` at `k` and
     re-evaluates index `k`; otherwise advances `k += 1`.

**Clean-room Off contract (`aim_offset.rs:203, 207, 220, 228`):**
- Remove all four `PAST_A_BYTE` `NotRead` refusals and implement the exact byte-truncating native rule above:
  - Allocate `AimCpntIndexLUT` with `skeleton.len()` entries initialized to `255`.
  - On match at full bone index `b` for component `i`: push `(b & 255) as u8` to `RequiredBones` and set
    `AimCpntIndexLUT[b] = (i & 255) as u8`.
  - Sort `RequiredBones` ascending and run `with_parents` on byte indices (skipping `b == 0` or `b >= skeleton.len()`
    and truncating parent indices to low 8 bits; for all valid skeletons with `<= 256` bones and `<= 255` components,
    behaviour is identical to before).
  - If a pathological synthetic skeleton with `> 256` bones had a truncated parent index forming a cycle in
    `with_parents` (the native loop has no cycle guard), stop with a host safety refusal (`NotPorted`), not `NotRead`.

### 3.2 Host residency boundaries (`aim_offset.rs:298, 317, 341`)

`Engine.AnimNodeAimOffset.SetActiveProfileByIndex`, `SetActiveProfileByName`, and required-bones list rebuilding
operate strictly on resident objects and never lazy-load the node, `TemplateNode`, or `SkelComponent`. Reclassify all
three (`NODE_NOT_LOADED` at line 298, `TEMPLATE_NOT_LOADED` at line 317, and `COMPONENT_NOT_LOADED` at line 341) from
`NotRead` to **`NotPorted`**.

---

## 4. Existing unit tests affected

When separate clean-room implementer lanes apply sections 2 and 3, the following existing unit-test assertions expecting
`NotRead` will need to be updated to match the new implemented behaviours and `NotPorted` reclassifications:

- `crates/ow-world/src/world/tree_ticks_tests.rs` (lines 273–528): `AUTO_NAME_ISSUING` (now implemented as
  `"Add_" + kept_name`), `SEQUENCE_CHANGES` (now implemented for empty / base `AnimMetaData`; `NotPorted` for active
  `AnimMetaData_SkelControl`), `per_node_step` (now implemented across all 57 `AnimNode` classes including
  `AnimNodeSequenceBlendBase` / `AnimNodeSequenceBlendByAim`; `NotPorted` for non-`AnimNode` / stand-in classes),
  `LINKUP` (`NotPorted`), `NOT_LOADED` (`NotPorted`), and `TICK_NODE_NOT_LOADED` (`NotPorted`).
- `crates/ow-world/src/world/aim_offset_tests.rs` (lines 393–443): `NODE_NOT_LOADED`, `TEMPLATE_NOT_LOADED`, and
  `COMPONENT_NOT_LOADED` (`NotPorted`).
- `crates/ow-world/src/world/aim_offset_rebuild_tests.rs` (lines 246–286): `PAST_A_BYTE` (now implemented via exact
  low-8-bit truncation for `> 256` bones and `> 255` components).

## 5. Live checks that would confirm these rules (`bl-sdk`, none run — no session granted)

1. Trigger `UpdateAnimations()` on a `SkeletalMeshComponent` whose `WillowAnimNodeSequenceAdditiveBlend` has
   `bAutoGenerateAdditiveSeqName = true`, `bIsIssuingNotifies = true`, and a non-`None` `AnimSeqName` (e.g. `Idle`):
   confirm `AddAnimSeqName` becomes `Add_Idle` (not `Add_None`) while `AnimSeq` and `AnimLinkupIndex` remain unchanged.
2. Trigger `UpdateAnimations()` on a tree containing an `AnimNodeSequenceBlendByAim`: confirm each `Anims[i].AnimName`
   is preserved while `Anims[i].AnimInfo.AnimSeq` is cleared to `None` and `AnimLinkupIndex` becomes `-1`.
3. Trigger `UpdateAnimations()` on a sequence node holding a live `AnimSeq` with empty `MetaData`: confirm `AnimSeq`
   clears to `None`, `AnimLinkupIndex` becomes `-1`, and `AnimSeqName` is preserved.
4. On an `AnimNodeAimOffset` profile rebuild, inspect `RequiredBones` and `AimCpntIndexLUT` after switching profiles:
   confirm length equals `RefSkeleton.Num()`, unmatched bones hold `255`, and parent bones precede their children.
