# Animation blend setters and `SkeletalMeshComponent.SetSkeletalMesh` reattach gaps (2026-12-05)

AI-assisted (Antigravity). Analyst lane `ANALYST-BLEND-SETTERS-AND-SKELMESH-GAPS`, placeholder decision
`docs/decisions/2026-12/2026-12-05-NNN-native-blend-setters-and-skelmesh-gaps.md`. Clean-room analyst only: no runtime
code is edited here; a separate implementer lane implements these contracts from this note alone.

**Sources:**
- `Borderlands2.exe`, read locally with the project's Ghidra 12.1.4 tooling (`tools/ghidra/run.ps1 -ReadOnly`, under the
  machine lock `tools/ue_lock.ps1`) and a read-only local PE vtable census;
- the nine cooked code packages (`Core`, `Engine`, `GameFramework`, `GFxUI`, `AkAudio`, `IpDrv`,
  `OnlineSubsystemSteamworks`, `GearboxFramework`, `WillowGame`), read with `tools/ghidra/class_layout.py` and
  `research/script_disasm.py`.

Raw decompiler and inspection output stays under ignored `local/analysis/`. This document is written in our own words:
no decompiler output, pseudo-code, addresses, offsets, bit positions, storage widths, vtable indices or listing
structure appear here. **Every rule in this document is UNVERIFIED in the running game** (no live `bl-sdk` session was
run).

**Scope.** This note closes every remaining behavioural `NotRead` stop in two `ow-world` modules:
- `crates/ow-world/src/world/blend_setters.rs` (8 `NotRead` sites: 6 behavioural sites closed here, 2 VM residency
  guards kept unchanged);
- `crates/ow-world/src/world/skeletal_mesh.rs` (8 `NotRead` sites: 1 behavioural site closed here, 7 VM residency and
  struct-schema guards kept unchanged).

It extends [NATIVE_LINK1_TAIL_SETTERS.md](NATIVE_LINK1_TAIL_SETTERS.md) (sections 2.A, 2.B and 2.C) and
[NATIVE_SKELMESH_MESH_CHANGE.md](NATIVE_SKELMESH_MESH_CHANGE.md) (section 2 steps 5 and 13, section 4 row 9), and
aligns with [NATIVE_PARTICLE_ACTIVATION.md](NATIVE_PARTICLE_ACTIVATION.md) (`GIsEditor`),
[NATIVE_ATTACH_MESH_TO_PICKUP.md](NATIVE_ATTACH_MESH_TO_PICKUP.md) (`SetForceRefPose` and deferred reattach), and
[NATIVE_BONE_TRANSFORM_LAYER.md](NATIVE_BONE_TRANSFORM_LAYER.md) (the pose update on reattach).

---

## 0. Complete `NotRead` disposition map

### 0.1 `crates/ow-world/src/world/blend_setters.rs` (8 sites)

| Line | Guard / constant | Kind | Disposition | Section |
|---|---|---|---|---|
| 101 | `NO_TICK_LIST` (`SkelComponent == None`) | Behavioural | **Closed:** fallback to depth-first `GetNodes` traversal | Section 1 |
| 111 | `NO_TICK_LIST` (empty `AnimTickArray` or `Animations != receiver`) | Behavioural | **Closed:** fallback to depth-first `GetNodes` traversal | Section 1 |
| 104 | `FIND_NOT_LOADED` (`SkelComponent` unloaded) | VM loader guard | **Keep unchanged** (a load is a write) | Section 1.3 |
| 117 | `FIND_NOT_LOADED` (candidate node unloaded) | VM loader guard | **Keep unchanged** (a load is a write; apply to traversed child nodes too) | Section 1.3 |
| 217 | `unread_body(&path)` (`SetBlendTarget` subclass dispatch) | Behavioural | **Closed:** full 9-class census (3 native bodies) + all 6 registration keys | Section 2.1 |
| 239 | `NOT_RENDERED_COMPONENT` (`SkelComponent` None or unloaded on not-rendered check) | Mixed | **Closed for None** (native dereferences without null check -> script/receiver error); **keep unchanged** for unloaded handle | Section 2.3 |
| 244 | `NOT_RENDERED_FLAG` (engine-wide flag in not-rendered test) | Behavioural | **Closed:** confirmed `GIsEditor` (`false` in shipping game) | Section 2.2 |
| 293 | `SET_ACTIVE_CHILD` (`AnimNodeBlendList.SetActiveChild`) | Behavioural | **Closed:** full 20-class census (1 shared native body + `ReplayAnim` / `PlayAnim`) | Section 3 |

### 0.2 `crates/ow-world/src/world/skeletal_mesh.rs` (8 sites)

| Line | Guard / constant | Kind | Disposition | Section |
|---|---|---|---|---|
| 175 | receiver load failed | VM loader guard | **Keep unchanged** | Section 4.3 |
| 178 | receiver unloaded handle | VM loader guard | **Keep unchanged** | Section 4.3 |
| 185 | `CUT` (receiver stand-in / cut layout) | VM loader guard | **Keep unchanged** | Section 4.3 |
| 238 | `ATTACHED` (row 9: `bAttached` set) | Behavioural | **Closed:** reattach guard is a no-op when `ActorComponent.Scene` is zero; `LayerAbsent("the render scene")` when `Scene` is non-zero | Section 4 |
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
    pre-order depth-first order. For every visited node:
    - If the reference is unloaded or failed, refuse with `NotYet { NotRead }` (`FIND_NOT_LOADED`, unchanged).
    - Validate that `NodeName` is declared as a name property on the node's class (else `VmError::Script`).
    - If the node is an `Engine.AnimNodeBlendBase` (or subclass), read `Children` (must be an array of structs with an
      object `Anim` member, else `VmError::Script`) and recurse into each non-null `Children[i].Anim` in array order.
  - Only after preflight succeeds over the entire reachable subgraph, append every collected node whose `NodeName`
    matches `InNodeName` (case-insensitive `FName` equality, preserving `OutNodes`'s existing elements).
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

### 2.2 The engine-wide flag (`NOT_RENDERED_FLAG` -> `GIsEditor`)

The engine-wide boolean flag tested in the not-rendered branch of both `AnimNodeBlend.SetBlendTarget` and
`AnimNodeBlendList.SetActiveChild` is confirmed from engine startup initialisation to be **`GIsEditor`** (the same
engine-mode flag documented in [NATIVE_PARTICLE_ACTIVATION.md](NATIVE_PARTICLE_ACTIVATION.md), where `GIsGame =
!GIsEditor`). In the shipping game runtime, `GIsEditor` is always **`false`** (UNVERIFIED in game; harness constant).

### 2.3 Exact base, additive, and null-component behaviour (`NOT_RENDERED_COMPONENT`)

For a call `SetBlendTarget(BlendTarget, BlendTime)`:

1. **Clamp target:** clamp `BlendTarget` to `[0.0, 1.0]` (values `< 0.0` become `0.0`; values `>= 1.0` become `1.0`).
   Note: if `BlendTarget` is `NaN`, the native's `0.0 <= target` comparison is false and the else branch clamps it to
   `0.0`.
2. **Store target:** write `Child2WeightTarget = target`.
3. **Timed vs. immediate decision:**
   - Check the not-rendered skip condition: `bSkipBlendWhenNotRendered` is true **and** `SkelComponent.bRecentlyRendered`
     is false **and** `!GIsEditor`.
   - **Important native nuance (`NOT_RENDERED_COMPONENT`):** `AnimNodeBlend::SetBlendTarget` does **not** check whether
     `SkelComponent` is null before reading `bRecentlyRendered` when `bSkipBlendWhenNotRendered` is true (a null
     `SkelComponent` with `bSkipBlendWhenNotRendered == true` dereferences a null pointer in the native).
   - **Timed path:** when the not-rendered skip does **not** trigger (i.e. `bSkipBlendWhenNotRendered` is false, or
     `SkelComponent.bRecentlyRendered` is true, or `GIsEditor` is true) **and** `BlendTime > 0.0`:
     - Write `BlendTimeToGo = BlendTime` and finish the base body (leaving `Child2Weight` and `Children[0/1].Weight`
       untouched).
   - **Immediate path:** otherwise (either `BlendTime <= 0.0`, or the not-rendered skip triggered):
     - If the not-rendered skip triggered, override `effective_blend_time = 0.0`; otherwise keep
       `effective_blend_time = BlendTime` (note: a negative `BlendTime` is stored directly into `BlendTimeToGo` on the
       base immediate path when the not-rendered skip did not trigger).
     - Write `Child2Weight = target`.
     - Write `Children[0].Weight = 1.0 - target` and `Children[1].Weight = target` (requires `Children.len() >= 2`).
     - Write `BlendTimeToGo = effective_blend_time`.
4. **Additive tail (for the 4 additive/per-bone classes, and `WillowAnimNode_Simple` when `bAdditive` is true):**
   - Runs **after** step 3 on **both** the timed and immediate paths: writes `Children[0].Weight = 1.0` (requires
     `Children.len() >= 1`).

### 2.4 `ParityMode::Off` contract (`blend_setters.rs`)

- Register all 6 `SetBlendTarget(float,float)` keys listed in section 2.1.
- Dispatch on runtime class hierarchy across the 9 classes in section 2.1 (an unknown external subclass outside the 9
  may still keep `NotRead` as a defensive fallback).
- Treat `GIsEditor` as `false` (matching `NATIVE_PARTICLE_ACTIVATION.md`), closing `NOT_RENDERED_FLAG` (line 244).
- When `bSkipBlendWhenNotRendered` is true (note: check `bSkipBlendWhenNotRendered` **before** `BlendTime > 0.0`,
  because even when `BlendTime <= 0.0` the native reads `SkelComponent.bRecentlyRendered` to decide whether a negative
  `BlendTime` gets forced to `0.0`!):
  - If `SkelComponent` is `None`: fail with `VmError::Script` ("AnimNodeBlend.SetBlendTarget: bSkipBlendWhenNotRendered
    requires a non-null SkelComponent") rather than silently inventing a fallback, since the native unconditionally
    dereferences `SkelComponent`. (When `bSkipBlendWhenNotRendered` is false, `SkelComponent` is not read at all.)
  - If `SkelComponent` is an unloaded/failed handle: keep `NotYet { NotRead }` (`NOT_RENDERED_COMPONENT` loader guard).
- Preflight all required properties (`Child2Weight`, `Child2WeightTarget`, `BlendTimeToGo`, `bSkipBlendWhenNotRendered`,
  `Children`, `bAdditive` for `WillowAnimNode_Simple`, and `SkelComponent.bRecentlyRendered` when needed) and child
  array lengths (`>= 2` on immediate path; `>= 1` on additive tail) before performing any write.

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

1. **Clamp `ChildIndex`:** if `ChildIndex < 0` or `ChildIndex >= Children.len()`, reset `ChildIndex = 0`.
2. **Compute effective blend time (`eff`):** start with `eff = BlendTime`.
   - **Only when `BlendTime > 0.0`** (strictly positive):
     1. Clamp `ActiveChildIndex` into `[0, Children.len() - 1]` (written back to `ActiveChildIndex`, though overwritten
        again in step 4; note that if `Children` is empty while `BlendTime > 0.0`, the native computes `-1` and fails an
        array-bounds assertion when reading `Children` below).
     2. Check two skip conditions (if **either** holds, `eff` becomes `0.0`):
        - **Becoming relevant:** `bForceChildFullWeightWhenBecomingRelevant` is true **and** `bJustBecameRelevant`
          (on `AnimNode`) is true.
        - **Not rendered:** `bSkipBlendWhenNotRendered` is true **and** `SkelComponent != None` **and**
          `!SkelComponent.bRecentlyRendered` **and** `!GIsEditor`.
          - **Contrast with `SetBlendTarget`:** `SetActiveChild` explicitly checks `SkelComponent != None`! When
            `SkelComponent` is `None`, the not-rendered skip does **not** trigger.
     3. If neither skip condition triggered:
        - Compare `Children[clamped_ActiveChildIndex].Anim` with `Children[ChildIndex].Anim`.
        - If both point to the same object (including both `None`), let `w = Children[clamped_ActiveChildIndex].Weight`;
          otherwise let `w = Children[ChildIndex].Weight`.
        - Set `eff = (1.0 - w) * BlendTime`. (If `w == 1.0`, `eff` becomes `0.0`.)
   - **When `BlendTime <= 0.0`:** the positive block is skipped, so `eff` stays equal to `BlendTime`. Note the exact
     consequence for negative `BlendTime`: step 3 below tests `eff == 0.0`, so `BlendTime == 0.0` snaps child weights
     immediately, whereas a strictly negative `BlendTime` updates `TargetWeight` and writes the negative `BlendTimeToGo`
     without snapping `Children[i].Weight`.
3. **Update `TargetWeight` and (when `eff == 0.0`) `Children[i].Weight`:**
   - For each `i` in `0 .. Children.len()` (requires `TargetWeight.len() >= Children.len()`, matching the native's
     unchecked index into `TargetWeight` which `InitAnim` sizes to `Children.len()`):
     - Write `TargetWeight[i] = 1.0` if `i == ChildIndex`, else `0.0`.
     - If `eff == 0.0`: write `Children[i].Weight = 1.0` if `i == ChildIndex`, else `0.0`.
4. **Commit blend state:**
   - Write `BlendTimeToGo = eff`.
   - Write `ActiveChildIndex = ChildIndex`.
5. **Optional child replay (`bPlayActiveChild`):**
   - If `bPlayActiveChild` is false, return.
   - Otherwise, read `child_anim = Children[ChildIndex].Anim` (requires non-empty `Children`).
   - If `child_anim != None` and `child_anim` is an instance of `Engine.AnimNodeSequence` (or any of its 4 subclasses),
     call `child_anim.ReplayAnim()`.

### 3.3 `AnimNodeSequence.ReplayAnim()` and `PlayAnim(bLooping, Rate, StartTime)`

Across all **5** `Engine.AnimNodeSequence` subclasses (`Engine.AnimNodeSequence`, `Engine.AnimNodeSequenceBlendBase`,
`Engine.AnimNodeSequenceBlendByAim`, `WillowGame.WillowAnimNodeSequence`,
`WillowGame.WillowAnimNodeSequenceAdditiveBlend`), both `ReplayAnim` and `PlayAnim` have **one** shared native
implementation each:

- `ReplayAnim()` calls `PlayAnim(bLooping, Rate, 0.0)` with the sequence node's current `bLooping` and `Rate`.
- `PlayAnim(bLoopingArg, RateArg, StartTime)` performs, in order:
  1. **Start time:** if `RateArg < 0.0` and `AnimSeq != None`, set `start = AnimSeq.SequenceLength - StartTime` (for
     `ReplayAnim`, `AnimSeq.SequenceLength`); otherwise `start = StartTime` (for `ReplayAnim`, `0.0`).
  2. **Playback fields:** write `CurrentTime = start`, `PreviousTime = start`, `bPlaying = true`,
     `bLooping = bLoopingArg`, `Rate = RateArg`.
  3. **Clear cached pose data (`ClearCachedAtoms`):** empty `CachedBoneAtoms`, empty `CachedCurveKeys`, and write
     `CachedNumDesiredBones = 0`.
  4. **Clear forced reference pose:** if `bForceRefposeWhenNotPlaying` is true and `SkelComponent.bForceRefpose != 0`,
     call `SkelComponent.SetForceRefPose(false)` (sets `SkelComponent.bForceRefpose = 0` and triggers deferred
     reattach -> sets `SkelComponent.bNeedsReattach = true`, per
     [NATIVE_ATTACH_MESH_TO_PICKUP.md](NATIVE_ATTACH_MESH_TO_PICKUP.md) section 3.1; note `SkelComponent` is not
     null-checked by the native on this branch).
  5. **Actor play callback:** if `bCauseActorAnimPlay` is true and `SkelComponent.Owner != None`, invoke the
     `Engine.Actor.OnAnimPlay(AnimNodeSequence SeqNode)` script event on `SkelComponent.Owner` passing the sequence node
     (note `SkelComponent` is not null-checked by the native on this branch either).
  6. **Camera animation:** if `CameraAnim != None` and `bLooping` is false, start the camera animation (camera-anim
     playback layer, not yet ported).

### 3.4 `ParityMode::Off` contract (`blend_setters.rs`)

- Replace `SET_ACTIVE_CHILD` (line 293) with the full `AnimNodeBlendList.SetActiveChild` implementation covering all 20
  classes in section 3.1.
- **Preflight before any write:**
  - Validate receiver properties (`Children`, `TargetWeight`, `BlendTimeToGo`, `ActiveChildIndex`, `bPlayActiveChild`,
    `bForceChildFullWeightWhenBecomingRelevant`, `bSkipBlendWhenNotRendered`, `bJustBecameRelevant`, `SkelComponent`).
  - Reject empty `Children` with `VmError::Script` when `BlendTime > 0.0` or `bPlayActiveChild` is true (both violate
    array bounds in native). When `Children` is empty, `BlendTime <= 0.0`, and `bPlayActiveChild` is false, the native
    clamps `ChildIndex = 0`, skips the loop, writes `BlendTimeToGo = BlendTime` and `ActiveChildIndex = 0`, and returns.
  - Require `TargetWeight.len() >= Children.len()` (else `VmError::Script`, matching the native's array-bounds check).
  - If `BlendTime > 0.0`, `bSkipBlendWhenNotRendered` is true, !(becoming-relevant skip), and `SkelComponent` is an
    unloaded/failed handle: keep `NotYet { NotRead }` (load-free guard). When `SkelComponent` is `None`, do **not**
    refuse — the native explicitly skips the not-rendered shortcut. Treat `GIsEditor` as `false`.
  - If `bPlayActiveChild` is true and `Children[ChildIndex].Anim` is non-null:
    - If `child_anim` is unloaded/failed: `NotYet { NotRead }` (load-free guard).
    - If `child_anim` is an `AnimNodeSequence` (or subclass): preflight its playback properties (`Rate`, `bPlaying`,
      `bLooping`, `CurrentTime`, `PreviousTime`, `AnimSeq`, `CachedBoneAtoms`, `CachedCurveKeys`,
      `CachedNumDesiredBones`, `bForceRefposeWhenNotPlaying`, `bCauseActorAnimPlay`, `CameraAnim`, `SkelComponent`):
      - If `Rate < 0.0` and `AnimSeq` is an unloaded/failed handle: `NotYet { NotRead }`.
      - If `bForceRefposeWhenNotPlaying` or `bCauseActorAnimPlay` is true and `child_anim.SkelComponent` is `None`:
        `VmError::Script` (native dereferences `SkelComponent` without null check); if unloaded/failed:
        `NotYet { NotRead }`.
      - If `CameraAnim != None` and `!bLooping`: refuse with `NotYet { LayerAbsent("camera animation playback") }`.
- **Commit writes** in the exact native order (steps 3, 4, then step 5's `ReplayAnim` writes, optional
  `SetForceRefPose(false)`, and optional `Owner.OnAnimPlay(child_anim)` dispatch after all blend-list and sequence-node
  fields are committed).

---

## 4. `SkeletalMeshComponent.SetSkeletalMesh` on an attached component (`ATTACHED`, row 9)

**Status:** UNVERIFIED in game.

### 4.1 Native behaviour of the scoped reattach guard (steps 5 and 13)

In [NATIVE_SKELMESH_MESH_CHANGE.md](NATIVE_SKELMESH_MESH_CHANGE.md), step 5 constructs a scoped component reattach
context (`FComponentReattachContext`) around the `SkeletalMesh` swap and step 13 destroys it. Reading both constructor
and destructor directly settles row 9 (`ATTACHED`, line 238 of `crates/ow-world/src/world/skeletal_mesh.rs`):

1. **Constructor (step 5, before `SkeletalMesh = NewMesh`):**
   - Checks `bAttached` on the `ActorComponent`.
   - If `bAttached` is **false**: calls the component's virtual `IsValidComponent()`. If `IsValidComponent()` returns
     true (valid component that is simply not attached), the context stays inactive (`Component = None`) and does
     nothing.
   - Next (reached when `bAttached` is **true**, OR when `bAttached` is false and `IsValidComponent()` returned false):
     checks **`ActorComponent.Scene`**.
     - **If `ActorComponent.Scene` is zero/null:** the context stays inactive (`Component = None`) and **does nothing**!
       No `Detach` is called, `Owner` is not cleared, `Scene` is not touched, and the destructor will also do nothing.
     - **If `ActorComponent.Scene` is non-zero:** the context records `Component`, calls `Detach(bWillReattach = true)`
       when `bAttached` is true, saves `Owner` and clears `Component.Owner = None`, and saves `Scene` and clears
       `Component.Scene = 0`.
2. **Destructor (step 13, after `SkeletalMesh = NewMesh` and the bone/tree/transform updates):**
   - If the context is inactive (`Component == None`, which includes every `Scene == 0` call): **does nothing**.
   - If active (`Scene` was non-zero at step 5):
     - Calls `IsValidComponent()`. If valid and `bAttached` is still true, calls `Detach(bWillReattach = true)` again.
     - Restores `Component.Scene` and `Component.Owner` to the saved values.
     - If `IsValidComponent()` returned true, calls `Attach()` (for `SkeletalMeshComponent`, creating render/physics
       state and running `UpdateSkelPose` to rebuild `SpaceBases`, as documented in
       [NATIVE_BONE_TRANSFORM_LAYER.md](NATIVE_BONE_TRANSFORM_LAYER.md) and
       [NATIVE_SKELMESH_MESH_CHANGE.md](NATIVE_SKELMESH_MESH_CHANGE.md)).
     - If the component is a `PrimitiveComponent`, fires the engine's component-reattached callback notification.

### 4.2 `ParityMode::Off` contract for row 9 (`skeletal_mesh.rs:238`)

Under the port's empty-scene model ([NATIVE_ATTACH_MESH_TO_PICKUP.md](NATIVE_ATTACH_MESH_TO_PICKUP.md),
[NATIVE_SPAWN_COMPONENT_ATTACH.md](NATIVE_SPAWN_COMPONENT_ATTACH.md),
[NATIVE_PARTICLE_ACTIVATION.md](NATIVE_PARTICLE_ACTIVATION.md)), `ActorComponent.Scene` is always zero/null.

Therefore, replace row 9's unconditional `bAttached` `NotRead` (`ATTACHED`) with the exact `Scene`-gated rule:
- Read `ActorComponent.Scene` (already declared as a pointer struct field on `Engine.ActorComponent`; validate its
  declaration as other component natives do).
- **When `Scene` is zero/null:** the scoped reattach context is a native no-op even when `bAttached` is true. Row 9
  passes with **no refusal**, `SetSkeletalMesh` proceeds through the remaining rows normally, and `bAttached`, `Scene`,
  and `Owner` are left unchanged (and `SpaceBases` stays empty after the swap because `Attach()` does not run).
- **When `Scene` is non-zero** and (`bAttached` is true or old `SkeletalMesh` is `None`, where a skeletal component's
  `IsValidComponent()` is false): the reattach context would detach from and re-attach to the render scene (including
  `Attach()`'s pose rebuild into `SpaceBases`). Refuse with **`NotYet { LayerAbsent("the render scene") }`** (closing
  the `NotRead` stop cleanly into the existing render-scene layer boundary).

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
     snap and `BlendTimeToGo = 0.0` (with `GIsEditor == false`, no `NOT_RENDERED_FLAG` refusal); with
     `bRecentlyRendered == true` and `BlendTime > 0`: stays timed.
   - `bSkipBlendWhenNotRendered == true` with `SkelComponent == None`: `VmError::Script` (no partial writes); with
     unloaded `SkelComponent`: `NOT_RENDERED_COMPONENT` (`NotRead`).
   - All 6 script-declared `SetBlendTarget` keys dispatch properly.
3. **`AnimNodeBlendList.SetActiveChild`:**
   - Out-of-range `ChildIndex` (`-1`, `>= Children.len()`) clamps to `0`.
   - Timed blend (`BlendTime > 0`, skip flags false): `eff = (1.0 - w) * BlendTime` using `Children[ActiveChildIndex].Weight`
     when `Children[ActiveChildIndex].Anim == Children[ChildIndex].Anim`, else `Children[ChildIndex].Weight`; updates
     `TargetWeight` without snapping `Children[i].Weight` unless `eff == 0.0`.
   - Skip conditions: `bForceChildFullWeightWhenBecomingRelevant && bJustBecameRelevant` forces `eff = 0.0` and snaps
     weights; `bSkipBlendWhenNotRendered && SkelComponent != None && !bRecentlyRendered` forces `eff = 0.0` and snaps
     weights; `bSkipBlendWhenNotRendered && SkelComponent == None` does **not** skip and keeps timed blend!
   - `BlendTime == 0.0` snaps `Children[i].Weight`; `BlendTime < 0.0` updates `TargetWeight` and writes negative
     `BlendTimeToGo` without snapping `Children[i].Weight`.
   - `bPlayActiveChild == true` on an `AnimNodeSequence` child (including subclass e.g. `WillowAnimNodeSequence`): resets
     `CurrentTime` and `PreviousTime` (`0.0` for `Rate >= 0`, `AnimSeq.SequenceLength` for `Rate < 0` with `AnimSeq`),
     sets `bPlaying = true`, clears `CachedBoneAtoms`/`CachedCurveKeys`/`CachedNumDesiredBones`, clears
     `SkelComponent.bForceRefpose` + sets `bNeedsReattach` when `bForceRefposeWhenNotPlaying` is set, dispatches
     `Owner.OnAnimPlay` when `bCauseActorAnimPlay` is set, and refuses with `LayerAbsent` when `CameraAnim != None &&
     !bLooping`.
4. **`SkeletalMeshComponent.SetSkeletalMesh` (`ATTACHED`):**
   - `bAttached == true` with `Scene == 0` (empty scene): succeeds through the mesh swap with no `ATTACHED` refusal,
     leaving `bAttached == true`, `Scene == 0`, `Owner` unchanged, and `SpaceBases` empty.
   - `bAttached == true` with non-zero `Scene`: refuses with `NotYet { LayerAbsent("the render scene") }` before any
     write.
   - `bAttached == false` with old `SkeletalMesh == None` and non-zero `Scene`: refuses with
     `NotYet { LayerAbsent("the render scene") }` before any write.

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
