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
| 1 | `tree_ticks.rs:241` (`additive`) | `AUTO_NAME_ISSUING` (`bAutoGenerateAdditiveSeqName` set while `bIsIssuingNotifies` and `AnimSeqName != None`) | **Implement directly (retires `AUTO_NAME_ISSUING`)** — `WillowGame.WillowAnimNodeSequenceAdditiveBlend.SetAnim` formats `"Add_"` + the node's post-base `AnimSeqName`, yielding `"Add_" + kept_name` when the notify guard holds and `"Add_None"` otherwise; additive preflight checks `DefStore::is_skipped_or_inherited` on `SkelComponent` before accepting null (refusing skipped `SkelComponent` write-free with `NotRead`), and the subsequent additive sequence lookup can still hit `LINKUP`, now `NotPorted` (section 2.1) |
| 2 | `tree_ticks.rs:288` (`plan`) | `per_node_step` (tick-list node outside the 28-class `EMPTY_STEP` allowlist or sequence family) | **Implement across all 57 `AnimNode` classes** — 52 are empty no-ops, 3 are the sequence family, and 2 (`AnimNodeSequenceBlendBase`, `AnimNodeSequenceBlendByAim`) run the sequence reset plus clearing each `Anims[i].AnimInfo` (all `Anims` / `AnimInfo` validation and decode-skip checks run in preflight before `InitTag` is written); non-`AnimNode` / stand-in classes reclassify as **`NotPorted`** (section 2.2) |
| 3 | `tree_ticks.rs:297` (`plan`) | `SEQUENCE_CHANGES` (`AnimSeq` non-null when reset runs) | **Implement** when unguarded `old_AnimSeq.MetaData` is not decode-skipped and is empty or holds only base `AnimMetaData` (or `AnimMetaData_SkelControl` with no `SkelComponent` / empty `SkelControlNameList`); active `AnimMetaData_SkelControl` unlink reclassifies as **`NotPorted`**, while decode-skipped `MetaData` / `SkelControlNameList` / `SkelComponent` slots refuse write-free in preflight with **`NotRead`** via `DefStore::is_skipped_or_inherited` (section 2.3) |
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

Behavioral contract for `WillowGame.WillowAnimNodeSequenceAdditiveBlend.SetAnim(NewSeqName)` during `UpdateAnimations`
(where `NewSeqName` is `None`, `UNVERIFIED` in game):

- **Inputs:** the sequence node's `bIsIssuingNotifies`, `bAutoGenerateAdditiveSeqName`, and current `AnimSeqName`, plus
  the requested `NewSeqName` (`None`).
- **Observable results:**
  - **Notify guard inactive (`!bIsIssuingNotifies` or `AnimSeqName == NewSeqName`):** `AnimSeqName` becomes `None`,
    `AnimSeq` clears to `None`, and `AnimLinkupIndex` becomes `-1`. When `bAutoGenerateAdditiveSeqName` is set,
    `AddAnimSeqName` becomes `"Add_None"`.
  - **Notify guard active (`bIsIssuingNotifies` and `AnimSeqName == X != None`):** `AnimSeqName`, `AnimSeq`, and
    `AnimLinkupIndex` remain unchanged. When `bAutoGenerateAdditiveSeqName` is set, `AddAnimSeqName` becomes
    **`"Add_" + X`** (formatted from the node's post-base `AnimSeqName`, not from the `NewSeqName` parameter).
- **Side effects and observable ordering constraints:**
  - The base `AnimNodeSequence.SetAnim` update (or notify-guard early exit) resolves before the additive name is
    formatted, so `AddAnimSeqName` always reflects the node's resulting `AnimSeqName` and is then passed to `SetAddAnim`.
  - In Off preflight, look up `"Add_None"` or `"Add_" + kept_name_text` without interning; intern and write
    `AddAnimSeqName` only during commit.

**Clean-room Off contract (`tree_ticks.rs:241`):**
- Remove the `AUTO_NAME_ISSUING` refusal completely.
- Compute the target additive name text from the post-base `AnimSeqName` (`"Add_None"` when unguarded, `"Add_" +
  kept_name_text` when guarded), preflight without interning, and intern/write `AddAnimSeqName` on commit.
- **Guard the additive lookup's `SkelComponent` read in preflight (`tree_ticks.rs:251`):** the notify guard only
  bypasses `old_AnimSeq` / `MetaData`, whereas the newly reachable guarded auto-name path still reads
  `node.SkelComponent` for the additive lookup (`tree_ticks.rs:251`). Check `DefStore::is_skipped_or_inherited`
  (`crates/ow-defs/src/store.rs:2216`) on `node.SkelComponent` **before** accepting `None` (and on
  `component.SkeletalMesh` / `component.AnimSets` before accepting null/empty when `SkelComponent` is non-null), so a
  decode-skipped `SkelComponent` refuses write-free in preflight with **`NotRead`** instead of letting preflight
  succeed and commit `InitTag` when the real component could hit `LINKUP`.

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
2. **3 of 57 classes — `Engine.AnimNodeSequence` family:** `Engine.AnimNodeSequence`, `WillowGame.WillowAnimNodeSequence`,
   and `WillowGame.WillowAnimNodeSequenceAdditiveBlend`.
   - **Observable results:** the node's original `AnimSeqName` is preserved at the end of the step and
     `CachedNumDesiredBones` becomes `0`. When the notify guard is inactive (`!bIsIssuingNotifies` or
     `AnimSeqName == None`), the active sequence binding is cleared (`AnimSeq = None`, `AnimLinkupIndex = -1`, plus
     pose-cache and `MetaData` unset handling in section 2.3). When the notify guard is active (`bIsIssuingNotifies` and
     `AnimSeqName != None`), `AnimSeq` and `AnimLinkupIndex` remain untouched. On `WillowAnimNodeSequenceAdditiveBlend`,
     the additive update in section 2.1 also runs (after the sequence reset / notify-guard decision and before
     `AnimSeqName` is finalized and `CachedNumDesiredBones` is zeroed).
3. **2 of 57 classes — `Engine.AnimNodeSequenceBlendBase` family:** `Engine.AnimNodeSequenceBlendBase` and
   `Engine.AnimNodeSequenceBlendByAim`.
   - **Observable results:** performs the same observable sequence reset as the `AnimNodeSequence` family above
     (preserving `AnimSeqName`, zeroing `CachedNumDesiredBones`, and clearing `AnimSeq` / `AnimLinkupIndex` unless
     notify-guarded), and then clears the runtime animation binding on every element of `Anims` (an array of
     `AnimBlendInfo` structs): for each `Anims[i]` in index order, `Anims[i].AnimName` is preserved while
     `Anims[i].AnimInfo` is cleared (`AnimSeqName = None`, `AnimSeq = None`, `AnimLinkupIndex = -1`).
   - **Side effects and observable ordering constraints:** the base sequence reset completes before `Anims` elements are
     updated; `Anims` elements are cleared in ascending index order; no package loads or random draws occur.

**Clean-room Off contract (`tree_ticks.rs:288`, preflight before `InitTag` commit):**
- Keep **all** class resolution strictly **load-free** (walk loaded classes in the class table only; never trigger
  class-code loads) and keep **every** new Off-mode validation and refusal inside **`plan` (preflight)** BEFORE
  `commit` writes `component.InitTag` (`crates/ow-world/src/world/tree_ticks.rs:313`):
  - Replace the 28-class `EMPTY_STEP` allowlist with load-free `Engine.AnimNode` hierarchy dispatch:
    - `Engine.AnimNodeSequenceBlendBase` (and subclasses such as `AnimNodeSequenceBlendByAim`): validate both the
      sequence-reset fields and `Anims` in preflight — `Anims` must be declared as an array of structs whose elements
      hold `AnimName` (name) and `AnimInfo` (struct with `AnimSeqName` name, `AnimSeq` object, `AnimLinkupIndex` int),
      dry-run writability passes, and `DefStore::is_skipped_or_inherited` (`crates/ow-defs/src/store.rs:2216`) reports
      no direct, inherited, or nested-field decode skip on `Anims` (else refuse write-free in preflight with `NotRead`
      rather than treating a skipped/tainted `Anims` slot as empty or usable). On commit, run the sequence reset and
      clear each `Anims[i].AnimInfo` (`AnimSeqName = None`, `AnimSeq = None`, `AnimLinkupIndex = -1`) while preserving
      `Anims[i].AnimName`.
    - `WillowGame.WillowAnimNodeSequenceAdditiveBlend` (and script-only subclasses): run the sequence reset plus the
      additive override (preflighted before `InitTag` commit).
    - `Engine.AnimNodeSequence` (and subclasses outside the two above): run the plain sequence reset.
    - Any other `Engine.AnimNode` subclass: empty **no-op** (covering all 52 empty-step classes).
  - If a tick-list entry's class is not an `Engine.AnimNode` subclass (for example, a non-`AnimNode` or stand-in class
    whose super chain does not reach `Engine.AnimNode`), refuse in preflight with **`NotPorted`**, not `NotRead`.

### 2.3 Sequence-change cache clear and `MetaData` pass (`tree_ticks.rs:297`, `SEQUENCE_CHANGES`)

Behavioral contract when `Engine.AnimNodeSequence.SetAnim(None)` runs unguarded on a node whose previous `AnimSeq` is
non-null (`UNVERIFIED` in game):

- **Inputs:** the node (`SkelComponent`), the previous sequence `old_AnimSeq`, and `old_AnimSeq.MetaData`.
- **Observable results (exhaustive 3-class `Engine.AnimMetaData` census in `Borderlands2.exe`):**
  - `CachedNumDesiredBones` becomes `0` and native-only pose/curve caches (`CachedBoneAtoms`, `CachedCurveKeys`) are
    emptied.
  - Each non-null entry in `old_AnimSeq.MetaData` receives its `AnimUnset(node)` notification:
    - **`Engine.AnimMetaData`:** exact no-op.
    - **`Engine.AnimMetaData_SkelControl`** and **`Engine.AnimMetaData_SkelControlKeyFrame`:** exact no-op when
      `node.SkelComponent == None` or `SkelControlNameList` contains no non-`None` name; otherwise detaches this sequence
      node from each named `SkelControlBase` resolved through `SkelComponent.FindSkelControl`.
- **Side effects and observable ordering constraints:**
  - Pose-cache clearing precedes `MetaData` unset notifications; `MetaData` entries are notified in array order.
  - **Retain the notify guard around metadata reads:** when `bIsIssuingNotifies` is set and `AnimSeqName != None`,
    `AnimSeq` does not change and `old_AnimSeq` / `MetaData` are never inspected. (Note: on
    `WillowAnimNodeSequenceAdditiveBlend`, the separate additive lookup in `additive` at `tree_ticks.rs:251` still runs
    under the notify guard and independently checks `DefStore::is_skipped_or_inherited` on `SkelComponent` before
    accepting null; see section 2.1.)
  - **All validation and refusals run in `plan` (preflight) before `commit` writes `InitTag` (`tree_ticks.rs:313`):**
    keep class checks load-free, require `old_AnimSeq` and each non-null `MetaData` entry to be resident (else
    `NotPorted`), and check `DefStore::is_skipped_or_inherited` (`crates/ow-defs/src/store.rs:2216`) on
    `old_AnimSeq.MetaData` (and on `SkelComponent` and `AnimMetaData_SkelControl.SkelControlNameList` when present) so
    a resident sequence or metadata entry with a decode-skipped slot refuses write-free in preflight with **`NotRead`**
    rather than treating a default-empty array as empty. For non-skipped, resident entries, treat empty `MetaData`,
    base `AnimMetaData`, and inactive `AnimMetaData_SkelControl*` entries (no `SkelComponent` or no non-`None` control
    names) as no-ops, and refuse active `SkelControlBase` detach or unknown metadata classes in preflight with
    **`NotPorted`**.

### 2.4 Additive sequence mesh link-up (`tree_ticks.rs:263`, `LINKUP`)

Behavioral contract when `WillowGame.WillowAnimNodeSequenceAdditiveBlend.SetAddAnim` finds a resident matching
`AnimSequence` (`FoundSeq`) via `FindAnimSequence` (`UNVERIFIED` in game):

- **Inputs:** the matched `FoundSeq` (and its owning `AnimSet = FoundSeq.Outer`), `SkelComponent.SkeletalMesh`, and the
  `AnimSet`'s native transient link-up caches (`LinkupCache`, `SkelMesh2LinkupCache`).
- **Observable results:**
  - `node.AddAnimSeq` is set to `FoundSeq` and `node.AddAnimLinkupIndex` is set to the `AnimSet.LinkupCache` entry index
    for `SkeletalMesh` (reusing an existing cached entry keyed by `SkeletalMesh`'s full pathname, or appending a new
    link-up entry mapping each `RefSkeleton` bone to its `AnimSet.TrackBoneNames` index or `-1`, while initializing
    `AnimSet`'s translation-flag arrays from `UseTranslationBoneNames` and `ForceMeshTranslationBoneNames` if unsized).
- **Side effects and observable ordering constraints:**
  - `AnimSet.LinkupCache` and `AnimSet.SkelMesh2LinkupCache` are native-only transient caches not exposed as reflected
    properties on `AnimSet` and depend on the `SkeletalMesh` reference-skeleton asset.
  - Because those native caches are not modelled in the headless VM, matching an additive `AnimSequence` reclassifies
    from `NotRead` to a host native-cache port boundary (`NotPorted`).

### 2.5 Host residency boundaries (`tree_ticks.rs:118, 200, 280` and callers `228, 254, 273`)

`Engine.SkeletalMeshComponent.UpdateAnimations` and `SetAddAnim` operate strictly on resident objects (`Animations`,
`AnimTickArray` entries, `SkelComponent`, `AnimSets`, and `Sequences`) and never trigger lazy package loads. Both
`NOT_LOADED` (`refuse_not_loaded`, line 200) and `TICK_NODE_NOT_LOADED` (line 280) reclassify from `NotRead` to
**`NotPorted`**.

---

## 3. `Engine.AnimNodeAimOffset` required-bones rebuild (`crates/ow-world/src/world/aim_offset.rs`)

### 3.1 Bone and component counts past a byte (`aim_offset.rs:203, 207, 220, 228`, `PAST_A_BYTE`)

Behavioral contract for `Engine.AnimNodeAimOffset` required-bones list rebuilding and parent-bone closure (`UNVERIFIED`
in game):

- **Inputs:** the mesh reference skeleton (`RefSkeleton`, arbitrary 32-bit length with no `<= 256` cap) and the active
  profile's `AimComponents` list (arbitrary length with no `<= 255` cap).
- **Observable results:**
  - `AimCpntIndexLUT` has length `RefSkeleton.Num()`, initialized to the unset sentinel `255`. For every component index
    `i` whose `BoneName` matches bone index `b` in `RefSkeleton`, `AimCpntIndexLUT[b]` (indexed by full untruncated `b`)
    stores `(i & 255)` as a byte (so component `255` aliases sentinel `255`, and `256` wraps to `0`).
  - `RequiredBones` is a byte array containing `(b & 255)` for every matched component bone `b`, sorted in ascending
    unsigned-byte order (`0..=255`), and then closed under parent bones using byte indices: for every non-root byte bone
    index `b` (`0 < b < RefSkeleton.Num()`), its truncated parent byte `(RefSkeleton[b].ParentIndex & 255)` is inserted
    directly ahead of `b` whenever not already present anywhere in `RequiredBones` (and recursively closed before moving
    past `b`).
- **Side effects and observable ordering constraints:**
  - Writes only `AimCpntIndexLUT` and `RequiredBones`; for valid skeletons with `<= 256` bones and `<= 255` components,
    the result matches untruncated indices exactly.
  - On any skeleton accepted by `check_skeleton` (`crates/ow-world/src/world/skeletal.rs:393`, where every non-root
    bone has `parent < i`), the parent pass only inserts parent bytes that are not already present in `RequiredBones`
    (a finite set of at most 256 byte values `0..=255`), so parent closure always terminates and cannot cycle — no
    cycle-based `NotPorted` refusal rule is needed.
  - Retire all four `PAST_A_BYTE` `NotRead` refusals (`aim_offset.rs:203, 207, 220, 228`).

### 3.2 Host residency boundaries (`aim_offset.rs:298, 317, 341`)

`Engine.AnimNodeAimOffset.SetActiveProfileByIndex`, `SetActiveProfileByName`, and required-bones list rebuilding
operate strictly on resident objects and never lazy-load the node, `TemplateNode`, or `SkelComponent`. Reclassify all
three (`NODE_NOT_LOADED` at line 298, `TEMPLATE_NOT_LOADED` at line 317, and `COMPONENT_NOT_LOADED` at line 341) from
`NotRead` to **`NotPorted`**.

---

## 4. Existing unit tests affected

When separate clean-room implementer lanes apply sections 2 and 3, the following existing unit-test assertions expecting
`NotRead` will need to be updated to match the new implemented behaviours and `NotPorted` reclassifications:

- `crates/ow-world/src/world/tree_ticks_tests.rs` (lines 66 and 273–528): `AUTO_NAME_ISSUING` (now retired — implemented
  as `"Add_" + kept_name`, with `LINKUP` still possible as `NotPorted` and decode-skipped `SkelComponent` in additive
  preflight refusing write-free with `NotRead` before accepting null), `SEQUENCE_CHANGES` (now implemented for clean
  empty / base `AnimMetaData`; `NotPorted` for active `AnimMetaData_SkelControl`; `NotRead` for decode-skipped
  `MetaData` / `SkelControlNameList` / `SkelComponent` via `is_skipped_or_inherited`), `per_node_step` (note that
  `ToyUnknownNode` at `tree_ticks_tests.rs:66` inherits `Engine.AnimNode` and therefore becomes a successful no-op
  under full `AnimNode` hierarchy dispatch; add a separate non-`AnimNode` fixture extending `Core.Object` for the
  `NotPorted` test, plus `AnimNodeSequenceBlendBase` / `AnimNodeSequenceBlendByAim` success and decode-skipped `Anims`
  preflight `NotRead` tests asserting zero `InitTag` writes), `LINKUP` (`NotPorted`), `NOT_LOADED` (`NotPorted`), and
  `TICK_NODE_NOT_LOADED` (`NotPorted`).
- `crates/ow-world/src/world/aim_offset_tests.rs` (lines 393–445): updates existing `TEMPLATE_NOT_LOADED` and
  `COMPONENT_NOT_LOADED` assertions from `NotRead` to `NotPorted`, and adds a new synthetic `NODE_NOT_LOADED` test
  asserting `NotPorted` (no `NODE_NOT_LOADED` assertion currently exists in lines 393–445).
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
