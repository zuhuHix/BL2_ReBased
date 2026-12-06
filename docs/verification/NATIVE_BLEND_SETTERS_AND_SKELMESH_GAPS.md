# Animation blend setters and `SkeletalMeshComponent.SetSkeletalMesh` reattach gaps (2026-12-05)

AI-assisted (Antigravity). Analyst lane `ANALYST-BLEND-SETTERS-AND-SKELMESH-GAPS`, decision
`docs/decisions/2026-12/2026-12-05-39-native-blend-setters-and-skelmesh-gaps.md`. Clean-room analyst only: no runtime
code is edited here; a separate implementer lane implements these contracts from this note alone.

**Sources:**
- `Borderlands2.exe`, read locally with the project's Ghidra 12.1.4 tooling (`tools/ghidra/run.ps1 -ReadOnly`, under the
  machine lock `tools/ue_lock.ps1`) and a read-only local class-table census;
- the nine cooked code packages (`Core`, `Engine`, `GameFramework`, `GFxUI`, `AkAudio`, `IpDrv`,
  `OnlineSubsystemSteamworks`, `GearboxFramework`, `WillowGame`), read with `tools/ghidra/class_layout.py` and
  `research/script_disasm.py`.

Raw decompiler and inspection output stays under ignored `local/analysis/`. This document is written in our own words:
no decompiler output, pseudo-code, addresses, offsets, bit positions, storage widths, vtable indices or listing
structure appear here. **Every rule in this document is UNVERIFIED in the running game** (no live `bl-sdk` session was
run).

**Scope.** This note supplies clean-room behavioural contracts for a follow-up implementation lane covering the 7 listed
behavioural `NotRead` stops in two `ow-world` modules (docs-only; runtime refusals remain on `main` until implemented):
- `crates/ow-world/src/world/blend_setters.rs` (8 `NotRead` sites: 6 behavioural sites documented here, 2 VM residency
  guards kept unchanged);
- `crates/ow-world/src/world/skeletal_mesh.rs` (8 `NotRead` sites: 1 behavioural site documented here, 7 VM residency and
  struct-schema guards kept unchanged).

It extends [NATIVE_LINK1_TAIL_SETTERS.md](NATIVE_LINK1_TAIL_SETTERS.md) (sections 2.A, 2.B and 2.C) and
[NATIVE_SKELMESH_MESH_CHANGE.md](NATIVE_SKELMESH_MESH_CHANGE.md) (section 2 steps 5 and 13, section 4 row 9), and
aligns with [NATIVE_PARTICLE_ACTIVATION.md](NATIVE_PARTICLE_ACTIVATION.md) (editor-mode flag),
[NATIVE_ATTACH_MESH_TO_PICKUP.md](NATIVE_ATTACH_MESH_TO_PICKUP.md) (`SetForceRefPose` and deferred reattach), and
[NATIVE_BONE_TRANSFORM_LAYER.md](NATIVE_BONE_TRANSFORM_LAYER.md) (the pose update on reattach).

---

## 0. Complete `NotRead` disposition map

### 0.1 `crates/ow-world/src/world/blend_setters.rs` (8 sites)

| Line | Guard / constant | Kind | Disposition | Section |
|---|---|---|---|---|
| 101 | `NO_TICK_LIST` (`SkelComponent == None`) | Behavioural | **Documented:** fallback to depth-first `GetNodes` traversal | Section 1 |
| 111 | `NO_TICK_LIST` (empty `AnimTickArray` or `Animations != receiver`) | Behavioural | **Documented:** fallback to depth-first `GetNodes` traversal | Section 1 |
| 104 | `FIND_NOT_LOADED` (`SkelComponent` unloaded) | VM loader guard | **Keep unchanged** (a load is a write) | Section 1.3 |
| 117 | `FIND_NOT_LOADED` (candidate node unloaded) | VM loader guard | **Keep unchanged** (a load is a write; apply to traversed child nodes too) | Section 1.3 |
| 217 | `unread_body(&path)` (`SetBlendTarget` subclass dispatch) | Behavioural | **Documented:** full 9-class census (3 native bodies) + all 6 registration keys | Section 2.1 |
| 239 | `NOT_RENDERED_COMPONENT` (`SkelComponent` None or unloaded on not-rendered check) | Mixed | **Documented for None** (native dereferences without null check -> script/receiver error); **keep unchanged** for unloaded handle | Section 2.3 |
| 244 | `NOT_RENDERED_FLAG` (engine-wide flag in not-rendered test) | Behavioural | **Documented:** confirmed editor-mode global flag (`false` in shipping game) | Section 2.2 |
| 293 | `SET_ACTIVE_CHILD` (`AnimNodeBlendList.SetActiveChild`) | Behavioural | **Documented:** full 20-class census (1 shared native body + `ReplayAnim` / `PlayAnim`) | Section 3 |

### 0.2 `crates/ow-world/src/world/skeletal_mesh.rs` (8 sites)

| Line | Guard / constant | Kind | Disposition | Section |
|---|---|---|---|---|
| 175 | receiver load failed | VM loader guard | **Keep unchanged** | Section 4.3 |
| 178 | receiver unloaded handle | VM loader guard | **Keep unchanged** | Section 4.3 |
| 185 | `CUT` (receiver stand-in / cut layout) | VM loader guard | **Keep unchanged** | Section 4.3 |
| 238 | `ATTACHED` (row 9: `bAttached` set) | Behavioural | **Documented:** reattach guard is a no-op when `ActorComponent.Scene` is zero; `LayerAbsent("the render scene")` when `Scene` is non-zero | Section 4 |
| 327 | `LOD_ENTRY` (`SkelMeshComponentLODInfo` struct lookup) | Schema guard | **Keep unchanged** | Section 4.3 |
| 350 | `LOD_ENTRY` (`SkelMeshComponentLODInfo` member shape) | Schema guard | **Keep unchanged** | Section 4.3 |
| 376 | `OLD_UNLOADED` / `NEW_UNLOADED` | VM loader guard | **Keep unchanged** | Section 4.3 |
| 379 | `OLD_CUT` / `NEW_CUT` | VM loader guard | **Keep unchanged** | Section 4.3 |

---

## 1. `AnimNode.FindAllAnimNodes(out array<AnimNode> OutNodes, name InNodeName)` (`NO_TICK_LIST` fallback)

**Status:** UNVERIFIED in game.

### 1.1 Native behaviour

`AnimNode.FindAllAnimNodes` gathers a temporary candidate list of `AnimNode` instances and then appends every candidate
whose `NodeName` equals `InNodeName` to the caller's `OutNodes` array. Existing entries in `OutNodes` are **preserved**
(the output array is not cleared).

The candidate list is built in two ways:
1. **Tick-list fast path** (already implemented in `blend_setters.rs`): when the receiver's `SkelComponent` is non-null,
   `SkelComponent.AnimTickArray` is non-empty, **and** `SkelComponent.Animations` points to the receiver itself, the
   candidate list is a direct copy of `SkelComponent.AnimTickArray`.
2. **Graph-traversal fallback (`NO_TICK_LIST`):** in every other case (`SkelComponent == None`, `AnimTickArray` empty,
   or `SkelComponent.Animations != receiver`), the native increments a global search-tag counter, marks a traversal
   in-progress flag, invokes the receiver's virtual `GetNodes` graph collector, and clears the in-progress flag.

Across all 59 `Engine.AnimNode` subclasses in the nine cooked packages (58 native classes plus 1 script-only subclass,
`WillowGame.WillowAnimNode_Audio`, which inherits from `Engine.AnimNodeBlendBase`), `GetNodes` has only **two**
implementations:
- **`Engine.AnimNode` (leaf nodes, including `AnimNodeSequence` and its 4 subclasses):** if the node's `SearchTag`
  differs from the current global search-tag counter, it stamps `SearchTag` to the current counter and appends itself to
  the candidate list. Otherwise (already visited in this search) it returns immediately.
- **`Engine.AnimNodeBlendBase` (all blend nodes, `AnimTree`, `WillowAnimTree`, and `WillowAnimNode_Audio`):** performs
  the same `SearchTag` check, stamp, and self-append; then iterates `Children` from index `0` to `Children.len() - 1`
  and, for each entry whose `Anim` object reference is non-null, recursively calls `GetNodes` on `Children[i].Anim`.

After gathering candidates, `FindAllAnimNodes` walks the candidate list in order and appends each node whose `NodeName`
equals `InNodeName` to `OutNodes`.

### 1.2 Shared-node DAG order and `SearchTag`

Because `GetNodes` stamps each node on first visit before descending into its children, the fallback produces a
**pre-order depth-first traversal with first-visit deduplication**: a node reachable through multiple parent links
appears only once, at the position of its first visit, and cycles cannot loop infinitely.

`AnimNode.SearchTag` is a transient integer field used solely for deduplication during graph searches. In the game
process, the global counter starts at zero and increments before each search, so every visited node receives a fresh
tag. In `ParityMode::Off`, deduplicating visited `ObjRef`s with a per-call visited set reproduces the exact candidate
order; whether `SearchTag` itself is incremented on each visited node is observable only if script reads `SearchTag`
directly (no script caller reads it; updating a monotonic counter or leaving `SearchTag` untouched should be noted as
an explicit Off choice, with updating `SearchTag` matching the native write if `SearchTag` is declared on the node).

### 1.3 `ParityMode::Off` contract (`blend_setters.rs`)

- **Fast path unchanged:** when `SkelComponent` is resident, `AnimTickArray` is non-empty, and `Animations == receiver`,
  use `AnimTickArray` as today.
- **Fallback path (replaces both `NO_TICK_LIST` `NotRead` stops at lines 101 and 111):**
  - **Load-free preflight before any write to `OutNodes`:** traverse from `receiver` using a visited `ObjRef` set in
    pre-order depth-first order. For every visited node, refuse with `NotRead` (`FIND_NOT_LOADED`, unchanged) when the
    reference is unloaded or failed; validate that `NodeName` is declared as a name property on the node's class (else
    `VmError::Script`); and for any `Engine.AnimNodeBlendBase` (or subclass), read `Children` (requiring an array of
    structs with an object `Anim` member, else `VmError::Script`) and descend into each non-null `Children[i].Anim` in
    array order.
  - Only after preflight succeeds over the entire reachable subgraph, append every collected node whose `NodeName`
    matches `InNodeName` (case-insensitive name equality, preserving `OutNodes`'s existing elements).
- **`FIND_NOT_LOADED` (lines 104 and 117):** kept unchanged as VM residency guards (never trigger an implicit load).

---

## 2. `AnimNodeBlend.SetBlendTarget(float BlendTarget, float BlendTime)`

**Status:** UNVERIFIED in game.

### 2.1 Complete 9-class subclass census and registration keys

In the nine cooked packages, there are **9** classes in the `Engine.AnimNodeBlend` hierarchy (zero script-only
subclasses). Across all 9 classes, the virtual `SetBlendTarget` implementation has only **3** distinct native bodies:

| Group | Classes (9 total) | Native behaviour |
|---|---|---|
| **Base** (4 classes) | `Engine.AnimNodeBlend`, `Engine.AnimNodeCrossfader`, `Engine.AnimNodePlayCustomAnim`, `WillowGame.WillowAnimNode_Condition` | Base blend-target update only (below) |
| **Additive / per-bone** (4 classes) | `Engine.AnimNodeAdditiveBlending`, `Engine.AnimNodeBlendPerBone`, `WillowGame.WillowAnimNodeFeatherBlend`, `WillowGame.WillowAnimNode_AddCameraBone` | Runs the base update, then unconditionally sets `Children[0].Weight = 1.0` |
| **Conditional additive** (1 class) | `WillowGame.WillowAnimNode_Simple` | Reads `bAdditive` (bool on `WillowAnimNode_Simple`): when true, runs the additive body (base + `Children[0].Weight = 1.0`); when false, runs the base body only |

**Script registration gap:** six classes re-declare `native function SetBlendTarget(float BlendTarget, float BlendTime)`
in UnrealScript, all sharing the same single native exec thunk (which unpacks the two floats and calls the virtual
method):
1. `AnimNodeBlend.SetBlendTarget(float,float)`
2. `AnimNodeAdditiveBlending.SetBlendTarget(float,float)`
3. `AnimNodeBlendPerBone.SetBlendTarget(float,float)`
4. `WillowAnimNodeFeatherBlend.SetBlendTarget(float,float)`
5. `WillowAnimNode_AddCameraBone.SetBlendTarget(float,float)`
6. `WillowAnimNode_Simple.SetBlendTarget(float,float)`

`blend_setters.rs` currently registers only `AnimNodeBlend` and `WillowAnimNodeFeatherBlend`; all six keys should bind
to the same handler, which dispatches on the receiver's runtime class across the three groups above.

### 2.2 The engine-wide flag (`NOT_RENDERED_FLAG` -> editor-mode flag)

The engine-wide boolean flag tested in the not-rendered branch of both `AnimNodeBlend.SetBlendTarget` and
`AnimNodeBlendList.SetActiveChild` is confirmed from engine startup initialisation to be the **editor-mode flag** (the
same engine-mode flag documented in [NATIVE_PARTICLE_ACTIVATION.md](NATIVE_PARTICLE_ACTIVATION.md), logical opposite of
the shipping-game mode flag). In the shipping game runtime, the editor-mode flag is always **`false`** (UNVERIFIED in
game; harness constant).

### 2.3 Exact base, additive, and null-component behaviour (`NOT_RENDERED_COMPONENT`)

For a call `SetBlendTarget(BlendTarget, BlendTime)`:

- **Clamping and storing the target:** `BlendTarget` is clamped into `[0.0, 1.0]` (values below `0.0`, as well as
  `NaN`, clamp to `0.0`; values at or above `1.0` clamp to `1.0`), and written to `Child2WeightTarget`.
- **Not-rendered shortcut (`NOT_RENDERED_COMPONENT`):** the shortcut triggers when `bSkipBlendWhenNotRendered` is true,
  `SkelComponent.bRecentlyRendered` is false, and the session is not in editor mode. Notably,
  `AnimNodeBlend.SetBlendTarget` does **not** null-check `SkelComponent` before reading `bRecentlyRendered` when
  `bSkipBlendWhenNotRendered` is true: a null `SkelComponent` with `bSkipBlendWhenNotRendered` true dereferences a null
  pointer in the native.
- **Timed vs. immediate update:**
  - When the not-rendered shortcut does **not** trigger and `BlendTime > 0.0`, the base body writes only
    `BlendTimeToGo = BlendTime`, leaving `Child2Weight` and `Children[0/1].Weight` unchanged.
  - Otherwise (either `BlendTime <= 0.0`, or the not-rendered shortcut triggered), the base body snaps immediately:
    `Child2Weight = target`, `Children[0].Weight = 1.0 - target`, `Children[1].Weight = target` (requiring at least two
    elements in `Children`), and `BlendTimeToGo = effective_blend_time`, where `effective_blend_time` is `0.0` when the
    not-rendered shortcut triggered and `BlendTime` otherwise (so a negative `BlendTime` is stored directly into
    `BlendTimeToGo` when the shortcut did not trigger).
- **Additive tail:** for the 4 additive/per-bone classes, and for `WillowAnimNode_Simple` when `bAdditive` is true,
  `Children[0].Weight` is unconditionally set to `1.0` after the base update on **both** the timed and immediate paths
  (requiring at least one element in `Children`).

### 2.4 `ParityMode::Off` contract (`blend_setters.rs`)

- Register all 6 `SetBlendTarget(float,float)` keys listed in section 2.1.
- Dispatch on runtime class hierarchy across the 9 classes in section 2.1 (an unknown external subclass outside the 9
  may still keep `NotRead` as a defensive fallback).
- Treat the editor-mode flag as `false` (matching `NATIVE_PARTICLE_ACTIVATION.md`), closing `NOT_RENDERED_FLAG` (line 244).
- Evaluate the `bSkipBlendWhenNotRendered` / `SkelComponent` requirement regardless of whether `BlendTime > 0.0`,
  because even when `BlendTime <= 0.0` the native reads `SkelComponent.bRecentlyRendered` to decide whether a negative
  `BlendTime` is forced to `0.0`. When `bSkipBlendWhenNotRendered` is true:
  - A null `SkelComponent` fails with `VmError::Script` ("AnimNodeBlend.SetBlendTarget: bSkipBlendWhenNotRendered
    requires a non-null SkelComponent") rather than inventing a fallback, matching the native's unchecked dereference.
    When `bSkipBlendWhenNotRendered` is false, `SkelComponent` is not read at all.
  - An unloaded or failed `SkelComponent` handle keeps `NotRead` (`NOT_RENDERED_COMPONENT` loader guard).
- Preflight all required properties (`Child2Weight`, `Child2WeightTarget`, `BlendTimeToGo`, `bSkipBlendWhenNotRendered`,
  `Children`, `bAdditive` for `WillowAnimNode_Simple`, and `SkelComponent.bRecentlyRendered` when needed) and child
  array lengths (at least 2 on the immediate path; at least 1 on the additive tail) before performing any write, so
  every refusal or script error is write-free.

---

## 3. `AnimNodeBlendList.SetActiveChild(int ChildIndex, float BlendTime)` (`SET_ACTIVE_CHILD`)

**Status:** UNVERIFIED in game.

### 3.1 Complete 20-class subclass census

In the nine cooked packages, there are **20** classes in the `Engine.AnimNodeBlendList` hierarchy (zero script-only
subclasses):

`Engine.AnimNodeBlendList`, `Engine.AnimNodeBlendByBase`, `Engine.AnimNodeBlendByPhysics`,
`Engine.AnimNodeBlendByPosture`, `Engine.AnimNodeBlendByProperty`, `Engine.AnimNodeBlendBySpeed`,
`Engine.AnimNodeRandom`, `WillowGame.WillowAnimBlendByPosture`, `WillowGame.WillowAnimNodeBlendByAimState`,
`WillowGame.WillowAnimNodeBlendByRotationSpeed`, `WillowGame.WillowAnimNodeBlendByStance`,
`WillowGame.WillowAnimNodeBlendInjured`, `WillowGame.WillowAnimNodeBlendList`,
`WillowGame.WillowAnimNodeBlendSwitch`, `WillowGame.WillowAnimNodeBlendThirdPersonMenu`,
`WillowGame.WillowAnimNodeBlendTurning`, `WillowGame.WillowAnimNode_AimState`,
`WillowGame.WillowAnimNode_Falling`, `WillowGame.WillowAnimNode_MovementTransition`,
`WillowGame.WillowAnimNode_WeaponHold`.

All 20 classes share **one single native `SetActiveChild` implementation** and one script declaration
(`AnimNodeBlendList.SetActiveChild(int,float)`).

### 3.2 Native behaviour

Given `(ChildIndex, BlendTime)`:

- **Index clamping:** an out-of-range `ChildIndex` (negative or at least `Children.len()`) is reset to `0`.
- **Effective blend time (`eff`):**
  - When `BlendTime <= 0.0`, `eff` remains equal to `BlendTime`. Because the weight-snap condition tests `eff == 0.0`,
    `BlendTime == 0.0` snaps child weights immediately, whereas a strictly negative `BlendTime` updates `TargetWeight`
    and writes the negative `BlendTimeToGo` without snapping `Children[i].Weight`.
  - When `BlendTime > 0.0` (strictly positive; requires non-empty `Children`, otherwise the native hits an array-bounds
    assertion when clamping `ActiveChildIndex` into `[0, Children.len() - 1]`):
    - Two shortcut conditions collapse `eff` to `0.0`: either both `bForceChildFullWeightWhenBecomingRelevant` and
      `AnimNode.bJustBecameRelevant` are true, or `bSkipBlendWhenNotRendered` is true with a non-null `SkelComponent`
      whose `bRecentlyRendered` is false while not in editor mode. Unlike `SetBlendTarget`, `SetActiveChild`
      explicitly checks that `SkelComponent` is non-null, so a null `SkelComponent` does **not** trigger the
      not-rendered shortcut.
    - When neither shortcut triggers, let `clamped_active` be `ActiveChildIndex` clamped to `[0, Children.len() - 1]`.
      Let `w` be `Children[clamped_active].Weight` when `Children[clamped_active].Anim` and `Children[ChildIndex].Anim`
      point to the same object (including both null), or `Children[ChildIndex].Weight` otherwise; then
      `eff = (1.0 - w) * BlendTime` (collapsing to `0.0` when `w == 1.0`).
- **Weights and blend state:** for every child index `i` in `0 .. Children.len()` (requiring `TargetWeight.len() >=
  Children.len()`), `TargetWeight[i]` becomes `1.0` for `i == ChildIndex` and `0.0` for all others; when `eff == 0.0`,
  `Children[i].Weight` is snapped to the same `1.0` / `0.0` pattern. Finally, `BlendTimeToGo` is set to `eff` and
  `ActiveChildIndex` is set to `ChildIndex`.
- **Optional child replay (`bPlayActiveChild`):** when `bPlayActiveChild` is true (requiring non-empty `Children`) and
  `Children[ChildIndex].Anim` is a non-null instance of `Engine.AnimNodeSequence` (or any of its 4 subclasses), the
  native invokes `ReplayAnim()` on that child after committing the blend-list state.

### 3.3 `AnimNodeSequence.ReplayAnim()` and `PlayAnim(bLooping, Rate, StartTime)`

Across all **5** `Engine.AnimNodeSequence` subclasses (`Engine.AnimNodeSequence`, `Engine.AnimNodeSequenceBlendBase`,
`Engine.AnimNodeSequenceBlendByAim`, `WillowGame.WillowAnimNodeSequence`,
`WillowGame.WillowAnimNodeSequenceAdditiveBlend`), both `ReplayAnim` and `PlayAnim` have **one** shared native
implementation each:

- `ReplayAnim()` delegates to `PlayAnim(bLooping, Rate, 0.0)` using the sequence node's current `bLooping` and `Rate`.
- `PlayAnim(bLoopingArg, RateArg, StartTime)` applies the following observable effects in order:
  - **Start time and playback fields:** `start` is `AnimSeq.SequenceLength - StartTime` when `RateArg < 0.0` and
    `AnimSeq` is non-null (so `AnimSeq.SequenceLength` for `ReplayAnim`), otherwise `StartTime` (`0.0` for
    `ReplayAnim`). Writes `CurrentTime = start`, `PreviousTime = start`, `bPlaying = true`, `bLooping = bLoopingArg`,
    and `Rate = RateArg`.
  - **Cached pose clearing:** empties `CachedBoneAtoms` and `CachedCurveKeys` and sets `CachedNumDesiredBones = 0`.
  - **Forced reference pose clearing:** when `bForceRefposeWhenNotPlaying` is true and `SkelComponent.bForceRefpose` is
    non-zero, invokes `SkelComponent.SetForceRefPose(false)` (clearing `SkelComponent.bForceRefpose` to `0` and setting
    `SkelComponent.bNeedsReattach = true`, per [NATIVE_ATTACH_MESH_TO_PICKUP.md](NATIVE_ATTACH_MESH_TO_PICKUP.md)
    section 3.1; `SkelComponent` is not null-checked by the native on this path).
  - **Actor play callback:** when `bCauseActorAnimPlay` is true and `SkelComponent.Owner` is non-null, invokes the
    `Engine.Actor.OnAnimPlay(AnimNodeSequence SeqNode)` script event on `SkelComponent.Owner` passing the sequence node
    (`SkelComponent` is not null-checked by the native on this path either).
  - **Camera animation:** when `CameraAnim` is non-null and `bLooping` is false, starts the camera animation
    (camera-anim playback layer, not yet ported).

### 3.4 `ParityMode::Off` contract (`blend_setters.rs`)

- Replace `SET_ACTIVE_CHILD` (line 293) with the full `AnimNodeBlendList.SetActiveChild` implementation covering all 20
  classes in section 3.1.
- **Write-free preflight before any write:**
  - Validate receiver properties (`Children`, `TargetWeight`, `BlendTimeToGo`, `ActiveChildIndex`, `bPlayActiveChild`,
    `bForceChildFullWeightWhenBecomingRelevant`, `bSkipBlendWhenNotRendered`, `bJustBecameRelevant`, `SkelComponent`).
  - Reject empty `Children` with `VmError::Script` when `BlendTime > 0.0` or `bPlayActiveChild` is true (both violate
    array bounds in native). When `Children` is empty, `BlendTime <= 0.0`, and `bPlayActiveChild` is false, clamping
    sets `ChildIndex = 0`, no child entries are updated, `BlendTimeToGo = BlendTime`, and `ActiveChildIndex = 0`.
  - Require `TargetWeight.len() >= Children.len()` (else `VmError::Script`, matching the native's array-bounds check).
  - When `BlendTime > 0.0`, `bSkipBlendWhenNotRendered` is true, the becoming-relevant shortcut does not hold, and
    `SkelComponent` is an unloaded or failed handle, refuse with `NotRead` (load-free guard). When `SkelComponent` is
    null, do **not** refuse — the native skips the not-rendered shortcut. Treat the editor-mode flag as `false`.
  - When `bPlayActiveChild` is true and `Children[ChildIndex].Anim` is non-null:
    - Refuse with `NotRead` (load-free guard) if `child_anim` is unloaded or failed.
    - When `child_anim` is an `AnimNodeSequence` (or subclass), preflight its playback properties (`Rate`, `bPlaying`,
      `bLooping`, `CurrentTime`, `PreviousTime`, `AnimSeq`, `CachedBoneAtoms`, `CachedCurveKeys`,
      `CachedNumDesiredBones`, `bForceRefposeWhenNotPlaying`, `bCauseActorAnimPlay`, `CameraAnim`, `SkelComponent`):
      - Refuse with `NotRead` when `Rate < 0.0` and `AnimSeq` is unloaded or failed.
      - When `bForceRefposeWhenNotPlaying` or `bCauseActorAnimPlay` is true, reject null `child_anim.SkelComponent` with
        `VmError::Script` (matching the native's unchecked dereference), refuse unloaded or failed `SkelComponent` with
        `NotRead`, and preflight `SkelComponent.bForceRefpose` and `SkelComponent.bNeedsReattach` (when
        `bForceRefposeWhenNotPlaying` is true) and `SkelComponent.Owner` residency (refusing with `NotRead` if
        `bCauseActorAnimPlay` is true and `Owner` is non-null and unloaded or failed).
      - Refuse with `LayerAbsent("camera animation playback")` when `CameraAnim` is non-null and `bLooping` is false.
- **Write ordering and re-entrant `OnAnimPlay` (`after_partial_writes`):** commit the blend-list writes, sequence-node
  `ReplayAnim` writes, and optional `SetForceRefPose(false)` writes first, and dispatch `Owner.OnAnimPlay(child_anim)`
  only after all those fields are committed. Because `OnAnimPlay` is a nested script event dispatched post-commit, any
  `NotYet` refusal raised inside `OnAnimPlay` occurs after those state writes are already visible on the heap
  (`after_partial_writes`); every failure or refusal during preflight above remains strictly write-free.

---

## 4. `SkeletalMeshComponent.SetSkeletalMesh` on an attached component (`ATTACHED`, row 9)

**Status:** UNVERIFIED in game.

### 4.1 Native behaviour of the scoped reattach guard (steps 5 and 13)

In [NATIVE_SKELMESH_MESH_CHANGE.md](NATIVE_SKELMESH_MESH_CHANGE.md), step 5 sets up a scoped component reattach guard
around the `SkeletalMesh` swap and step 13 tears it down. Reading both enter and exit behaviour directly settles row 9
(`ATTACHED`, line 238 of `crates/ow-world/src/world/skeletal_mesh.rs`):

- **Activation gate (step 5, before `SkeletalMesh = NewMesh`):** the reattach guard becomes active only when
  `ActorComponent.Scene` is non-zero **and** either `bAttached` is true or the component is invalid (for skeletal
  components, `SkeletalMesh` is `None`). Whenever `ActorComponent.Scene` is zero/null — or whenever `bAttached` is false
  and the component is valid — the guard stays inactive and performs **no** detach, leaves `Owner` and `Scene`
  untouched, and does nothing at step 13.
- **Active teardown (step 5, non-zero `Scene`):** remembers the component, detaches it with reattach pending when
  `bAttached` is true, saves `Owner` and clears `Component.Owner = None`, and saves `Scene` and clears
  `Component.Scene = 0`.
- **Active restore (step 13, after `SkeletalMesh = NewMesh` and the bone/tree/transform updates):** when active, checks
  component validity (detaching again with reattach pending if valid and still attached), restores saved
  `Component.Scene` and `Component.Owner`, calls `Attach()` when valid (for `SkeletalMeshComponent`, creating
  render/physics state and running `UpdateSkelPose` to rebuild `SpaceBases`, per
  [NATIVE_BONE_TRANSFORM_LAYER.md](NATIVE_BONE_TRANSFORM_LAYER.md) and
  [NATIVE_SKELMESH_MESH_CHANGE.md](NATIVE_SKELMESH_MESH_CHANGE.md)), and fires the engine's component-reattached
  notification for `PrimitiveComponent`.

### 4.2 `ParityMode::Off` contract for row 9 (`skeletal_mesh.rs:238`)

Under the port's empty-scene model ([NATIVE_ATTACH_MESH_TO_PICKUP.md](NATIVE_ATTACH_MESH_TO_PICKUP.md),
[NATIVE_SPAWN_COMPONENT_ATTACH.md](NATIVE_SPAWN_COMPONENT_ATTACH.md),
[NATIVE_PARTICLE_ACTIVATION.md](NATIVE_PARTICLE_ACTIVATION.md)), `ActorComponent.Scene` is always zero/null.

Therefore, replace row 9's unconditional `bAttached` `NotRead` (`ATTACHED`) with the exact `Scene`-gated rule (checked
during preflight before any write in `SetSkeletalMesh`):
- Read `ActorComponent.Scene` (already declared as a pointer struct field on `Engine.ActorComponent`; validate its
  declaration as other component natives do).
- **When `Scene` is zero/null:** the scoped reattach context is a native no-op even when `bAttached` is true. Row 9
  passes with **no refusal**, `SetSkeletalMesh` proceeds through the remaining rows normally, and `bAttached`, `Scene`,
  and `Owner` are left unchanged (and `SpaceBases` stays empty after the swap because `Attach()` does not run).
- **When `Scene` is non-zero** and either `bAttached` is true or the old `SkeletalMesh` is `None` (where a skeletal
  component fails validity): the reattach context would detach from and re-attach to the render scene (including
  `Attach()`'s pose rebuild into `SpaceBases`). Refuse write-free with `LayerAbsent("the render scene")` (closing the
  `NotRead` stop cleanly into the existing render-scene layer boundary).

### 4.3 Unchanged loader and schema guards in `skeletal_mesh.rs` (7 sites)

The remaining 7 `NotRead` sites in `crates/ow-world/src/world/skeletal_mesh.rs` are **not** unread native behaviour —
they are VM residency and package-schema guards and stay unchanged:
- Receiver residency (lines 175, 178, 185): refuses failed, unloaded, or cut/stand-in receiver objects so a setter never
  triggers an implicit package load or writes past a truncated layout.
- Old/new mesh residency (lines 376, 379): refuses unloaded, failed, or cut/stand-in `SkeletalMesh` handles.
- `SkelMeshComponentLODInfo` schema shape (lines 327, 350): refuses if a synthetic or unexpected package omits or
  alters the five expected members of `SkelMeshComponentLODInfo`.

---

## 5. Synthetic test plan (for the implementer)

All tests use synthetic packages and objects only (no game-derived data).

1. **`AnimNode.FindAllAnimNodes` (`NO_TICK_LIST` fallback):**
   - `SkelComponent == None` on a blend tree with nested `AnimNodeBlendBase` children, a shared DAG node reached via two
     parents, and a cycle back to an ancestor: returns each matching `NodeName` exactly once in pre-order depth-first
     order, preserving any pre-existing entries in `OutNodes`, with no infinite loop.
   - Empty `AnimTickArray` and `SkelComponent.Animations != receiver` both take the same fallback traversal.
   - An unloaded child node along the fallback graph refuses with `FIND_NOT_LOADED` before mutating `OutNodes`.
2. **`AnimNodeBlend.SetBlendTarget`:**
   - Base class (`AnimNodeBlend`, `AnimNodeCrossfader`, `AnimNodePlayCustomAnim`, `WillowAnimNode_Condition`): timed
     (`BlendTime > 0`, not-rendered skip off) writes only `Child2WeightTarget` and `BlendTimeToGo`; immediate
     (`BlendTime <= 0`) clamps target to `[0, 1]`, writes `Child2Weight`, `Children[0].Weight = 1 - target`,
     `Children[1].Weight = target`, `BlendTimeToGo = BlendTime` (including negative `BlendTime`).
   - Additive/per-bone classes (`AnimNodeAdditiveBlending`, `AnimNodeBlendPerBone`, `WillowAnimNodeFeatherBlend`,
     `WillowAnimNode_AddCameraBone`): sets `Children[0].Weight = 1.0` after base on both timed and immediate paths.
   - `WillowAnimNode_Simple`: `bAdditive == true` sets `Children[0].Weight = 1.0`; `bAdditive == false` behaves as base.
   - `bSkipBlendWhenNotRendered == true` with resident `SkelComponent` (`bRecentlyRendered == false`): forces immediate
     snap and `BlendTimeToGo = 0.0` (with editor mode `false`, no `NOT_RENDERED_FLAG` refusal); with
     `bRecentlyRendered == true` and `BlendTime > 0`: stays timed.
   - `bSkipBlendWhenNotRendered == true` with `SkelComponent == None`: `VmError::Script` (no partial writes); with
     unloaded `SkelComponent`: `NOT_RENDERED_COMPONENT` (`NotRead`).
   - All 6 script-declared `SetBlendTarget` keys dispatch properly.
3. **`AnimNodeBlendList.SetActiveChild`:**
   - Out-of-range `ChildIndex` (`-1`, `>= Children.len()`) clamps to `0`.
   - Timed blend (`BlendTime > 0`, skip flags false): `eff = (1.0 - w) * BlendTime` using `Children[ActiveChildIndex].Weight`
     when `Children[ActiveChildIndex].Anim == Children[ChildIndex].Anim`, else `Children[ChildIndex].Weight`; updates
     `TargetWeight` without snapping `Children[i].Weight` unless `eff == 0.0`.
   - Skip conditions: `bForceChildFullWeightWhenBecomingRelevant` and `bJustBecameRelevant` both true forces `eff = 0.0`
     and snaps weights; `bSkipBlendWhenNotRendered` true with non-null `SkelComponent` and `bRecentlyRendered` false
     forces `eff = 0.0` and snaps weights; `bSkipBlendWhenNotRendered` true with null `SkelComponent` does **not** skip
     and keeps a timed blend.
   - `BlendTime == 0.0` snaps `Children[i].Weight`; `BlendTime < 0.0` updates `TargetWeight` and writes negative
     `BlendTimeToGo` without snapping `Children[i].Weight`.
   - `bPlayActiveChild == true` on an `AnimNodeSequence` child (including subclass e.g. `WillowAnimNodeSequence`): resets
     `CurrentTime` and `PreviousTime` (`0.0` for `Rate >= 0`, `AnimSeq.SequenceLength` for `Rate < 0` with `AnimSeq`),
     sets `bPlaying = true`, clears `CachedBoneAtoms`/`CachedCurveKeys`/`CachedNumDesiredBones`, clears
     `SkelComponent.bForceRefpose` plus sets `bNeedsReattach` when `bForceRefposeWhenNotPlaying` is set, dispatches
     `Owner.OnAnimPlay` when `bCauseActorAnimPlay` is set (refusing write-free if `Owner` is non-null and unloaded),
     and refuses write-free with `LayerAbsent` when `CameraAnim` is non-null and `bLooping` is false.
4. **`SkeletalMeshComponent.SetSkeletalMesh` (`ATTACHED`):**
   - `bAttached == true` with `Scene == 0` (empty scene): succeeds through the mesh swap with no `ATTACHED` refusal,
     leaving `bAttached == true`, `Scene == 0`, `Owner` unchanged, and `SpaceBases` empty.
   - `bAttached == true` with non-zero `Scene`: refuses with `LayerAbsent("the render scene")` before any write.
   - `bAttached == false` with old `SkeletalMesh == None` and non-zero `Scene`: refuses with
     `LayerAbsent("the render scene")` before any write.

---

## 6. Live checks that would confirm the rules (`bl-sdk`, none run)

No real-game session was granted or run. The rules above stay **UNVERIFIED** until confirmed live:

1. Call `FindAllAnimNodes` on an `AnimNodeBlendBase` sub-node (not `SkelComponent.Animations`) and on a detached node
   (`SkelComponent == None`): confirm matching nodes are appended in pre-order depth-first order with shared nodes
   deduplicated.
2. Call `SetBlendTarget(0.5, 0.25)` on `AnimNodeBlendPerBone`, `AnimNodeAdditiveBlending`, and `WillowAnimNode_Simple`
   (both `bAdditive` values) while rendered vs. not rendered (`bSkipBlendWhenNotRendered` true): confirm `Children[0].Weight`
   is forced to `1.0` on additive/per-bone nodes and `BlendTimeToGo` collapses to `0.0` when not recently rendered.
3. Call `SetActiveChild` on a `WillowAnimNodeBlendList` with `bPlayActiveChild = true` and a sequence child: confirm
   `TargetWeight`, `ActiveChildIndex`, `BlendTimeToGo = (1 - w) * BlendTime`, and the child sequence's `CurrentTime` /
   `bPlaying` reset.
4. Call `SetSkeletalMesh` on an attached `SkeletalMeshComponent` in-game (`bAttached == true`, real scene): confirm
   `SpaceBases` is rebuilt to the new mesh's bone count after reattach, whereas on an unattached component (`Scene == 0`)
   `SpaceBases` remains empty.
