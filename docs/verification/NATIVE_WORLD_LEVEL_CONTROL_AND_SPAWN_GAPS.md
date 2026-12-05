# World level-control, trace, animation lookup, and spawn-balance gaps (2026-12-05)

AI-assisted (Antigravity). Lane `ANALYST-WORLD-LEVEL-CONTROL-AND-SPAWN-GAPS` (decision `2026-12-05-109`), docs-only
clean-room analyst lane: **a separate implementer lane edits Rust code.** Raw Ghidra and script outputs stay under
ignored `local/analysis/world_lvl_ctrl_spawn/`. This note is in our own words: zero addresses, hex offsets, class-table
indices, decompiler/disassembler listings, or game-derived payloads. **Every binary-derived rule here is UNVERIFIED in
the running game.** Section 8 gives the live bl-sdk confirmation plan.

## 0. Scope and summary matrix (on `origin/main` `67c36a1af`)

This note audits and closes all 14 literal `NotYet.not_read(...)` stops remaining across six `crates/ow-world` source
files on `origin/main` (`67c36a1af`):

| # | Site (`67c36a1af`) | Current `NotRead` stop | Native finding (all binary-derived rules `UNVERIFIED` in game) | Recommended Off replacement | Confidence |
|---|---|---|---|---|---|
| 1 | `crates/ow-world/src/spawn_balance.rs:62` | `NotYet.not_read` (no match or >1 match scanning `AIPawnArchetype` package) | Real game never scans a package by `AIPawnArchetype`: `PopulationFactoryBalancedAIPawn.SetupBalancedPopulationActor` passes its explicit `PawnBalanceDefinition` directly to `Pawn.InitializeBalanceDefinitionState(PawnBalanceDefinition, -1)`. Passing `None` clears `BalanceDefinition`, sets `GradeIndex = -1` and `bGradeCustomizationsApplied = false`, and `ApplyBalanceDefinitionCustomizations` skips grade customization without error (section 1). | Reclassify to `NotYet.layer_absent` (`"population factory"`) or `NotYet.not_ported` (harness-only selection input boundary, not an unread native rule). | high (script disassembly) |
| 2 | `crates/ow-world/src/spawn_balance.rs:68` | `NotYet.not_read(NOT_LOADED)` (unloaded balance handle) | `Pawn.InitializeBalanceDefinitionState` and `ApplyBalanceDefinitionCustomizations` are pure UnrealScript with zero native lazy package loads (section 1). | Reclassify to `NotYet.layer_absent` / `NotYet.not_ported` (host residency boundary). | high (script disassembly) |
| 3 | `crates/ow-world/src/touch_trace.rs:60` | `NotYet.not_read(ZERO_LENGTH)` (`start_loc == end_loc`) | Native `DroppedPickup.TouchPickupTrace` calls the world's single-line and multi-line checks with zero extent and never rejects `Start == End`. First, the level BSP fast zero-extent check walks the BSP tree with identical endpoint plane distances (`0.001` tolerance) to a leaf: a point inside solid BSP hits immediately (`Time = 0`, `Location = Start`, `Actor = WorldInfo`, answering `false` and skipping the actor octree); a point in open BSP space is clear (`Time = 1`). Second, if BSP is clear, the actor collision octree checks whether `Start` lies inside the octree root box (handling zero delta axes without dividing by zero), visits overlapping nodes, tests candidate primitive bounds against `Start`, applies `Owner`-chain exclusion and per-class trace filters, and invokes each surviving primitive's line test with `Start == End` (section 2.1). | Remove `NotRead` on `ZERO_LENGTH`: evaluate `Start == End` through the same level point-classification (solid BSP -> `false`, open -> continue) and actor walk (zero-size box at `Start`). Downstream unread primitive line tests keep their existing refusals; if the collision service lacks zero-length point-in-solid support, return `NotYet.layer_absent` / `NotYet.not_ported`. | high (native decompile) |
| 4 | `crates/ow-world/src/touch_trace.rs:65` | `NotYet.not_read(LEVEL_PART)` (`Sweep.Unsupported`) | Native level collision iterates each level's `Model` and runs its BSP fast zero-extent check over a solid-space CSG tree (`0.001` plane tolerance, not a one-sided triangle mesh test). Starting inside solid BSP hits immediately at `Time = 0` (`TouchPickupTrace` does not set the ignore-initial-solid flag); crossing from open space into solid hits the boundary plane and pulls back by `0.5 / segment_length` clamped to `[0, 1]`, flipping the normal if needed to face toward `Start`. Any hit names `WorldInfo`, stops early under first-hit flag `512`, and returns `false` (section 2.2). | Reclassify `Sweep.Unsupported` from `NotRead` to `NotYet.layer_absent` (level BSP collision in the collision service) or `NotYet.not_ported`. | high (native decompile) |
| 5 | `crates/ow-world/src/world/all_controllers.rs:49` | `NotYet.not_read(NOT_LOADED)` (unloaded `WorldInfo` or `Controller` handle) | Native `WorldInfo.AllControllers` reads resident `WorldInfo.ControllerList` and `Controller.NextController` links directly with zero lazy package loads (section 3.1). | Reclassify to `NotYet.layer_absent` / `NotYet.not_ported` (host residency boundary). | high (native decompile) |
| 6 | `crates/ow-world/src/world/all_controllers.rs:90` | `NotYet.not_read(CHANGED)` (`ControllerList` or `NextController` changed during loop) | Native `WorldInfo.AllControllers` reads `ControllerList` once on entry and, in both the unfiltered (`None` / `Engine.Controller`) and subclass-filtered loops, advances its cursor `Next = Current.NextController` **before** executing the loop body. Unlinking or destroying `Current` during the body is tolerated; splicing or unlinking strictly after `Current` is observed live on subsequent iterations; prepending a new head to `WorldInfo.ControllerList` is never visited (section 3.2). | Reclassify from `NotRead` to `NotYet.not_ported` (VM live-cursor iterator stepping; `ow-vm` currently snapshots a vector). Once live-cursor iteration lands, implement the pre-body `Next = Current.NextController` rule directly. | high (native decompile) |
| 7 | `crates/ow-world/src/world/anim_node_lookup.rs:193` | `NotYet.not_read(NO_TICK_LIST)` (`!plan.initialise`) | Native `AnimNode.FindAnimNode` falls back when the component's `AnimNodes` tick list is empty (or belongs to another tree) by bumping a global search tag, invoking virtual `GetNodes` on the root, and linearly scanning the collected list for the first `NodeName` match (including matching `None` literally). Across all 58 `AnimNode`-family class tables, only two `GetNodes` bodies exist: `AnimNode` (leaf: check/mark search tag, append self) and `AnimNodeBlendBase` (shared by `AnimTree` and all blend subclasses: check/mark search tag, append self, then recurse in array order on each non-null `Children` entry's `Anim`). In `WillowPawn.PostInitBodyComposition`, `SlotNodes` scans only the component's `AnimNodes` tick list (empty when uninitialised) (section 4.1). | Remove `NotRead` on `!plan.initialise`: run `find_node` over the pre-order depth-first traversal of `Children[*].Anim` (deduplicated by a visit set), keep `find_control` over `SkelControlLists` unchanged, and leave `out.slots` empty. | high (native decompile + 58-table audit) |
| 8 | `crates/ow-world/src/world/anim_node_lookup.rs:200` | `NotYet.not_read(failed_body_class(...))` (failed definition-store handle for `BodyClass`) | Native `WillowPawn.PostInitBodyComposition` and `GetAimOffsetNodeName` perform zero lazy package loads; a failed store handle is strictly a host store/residency failure (section 4.2). | Reclassify to `NotYet.layer_absent` / `NotYet.not_ported` (or `VmError.Script` for a broken store handle). | high (native decompile) |
| 9 | `crates/ow-world/src/world/anim_node_lookup.rs:211` | `NotYet.not_read(NO_BODY_CLASS)` (`body.is_none()`) | Native `WillowPawn.PostInitBodyComposition` never stops or errors when `BodyClass == None`: `ArmBoneBlend` (`"ArmBoneBlend"`), `LeftHandIK` (`"LeftHandGrip"`), `bUsingFootIK` (`"WillowFootIK"`), and `SlotNodes` run unconditionally; `HeadLookAt` explicitly stores `None` without calling `FindSkelControl`; `AimOffset` calls virtual `GetAimOffsetNodeName` (one implementation across `WillowPawn` subclasses), which returns `CurrentStance.AimOffsetName` if `CurrentStance != None` and its `AimOffsetName != None`, else `BodyClass.AimOffsetNodeName` if `BodyClass != None`, else `None`, and passes that name to `FindAnimNode` (section 4.3). | Remove `NotRead` on `body.is_none()`: run `ArmBoneBlend`, `LeftHandIK`, `bUsingFootIK`, and `SlotNodes` normally; set `HeadLookAt = None`; resolve the `AimOffset` name from `CurrentStance.AimOffsetName` (when non-`None`) else `BodyClass.AimOffsetNodeName` (when `BodyClass` present) else `None`, then run `kept(find_node(..., aim), "WillowAnimNodeAimOffset")`. | high (native decompile + `WillowGame.upk` check) |
| 10 | `crates/ow-world/src/world/control_arrays.rs:167` | `NotYet.not_read(TOO_MANY_LISTS)` (`lists.len() > 255`) | Native `SkeletalMeshComponent.InitSkelControls` loops over `SkelControlLists` with an unbounded integer index `i` and truncates `(u8)i` directly into `SkelControlIndex[bone]` and `PostPhysSkelControlIndex[bone]` with no bounds check or assertion against `255`. Index `255` writes `255` (colliding with the `NO_LIST = 255` sentinel so a later list for the same bone overwrites it); index `256` wraps to `0`, etc. (section 5.1). | Remove `NotRead` at `L167`: either match native `(i as u8)` truncation (with sentinel collision at `255`) or enforce an explicit `VmError.Script` / `NotYet.not_ported` host guard if >255 lists are rejected. | high (native decompile) |
| 11 | `crates/ow-world/src/world/control_arrays.rs:179` | `NotYet.not_read(TOO_MANY_LISTS)` (`u8.try_from(i)` inside `build`) | Same native finding as `L167`: `InitSkelControls` truncates `i` directly to a byte with no `> 255` check (section 5.1). | Remove `NotRead` at `L179` in lockstep with `L167`. | high (native decompile) |
| 12 | `crates/ow-world/src/world/control_arrays.rs:206` | `NotYet.not_read(TAG_COLLISION)` (saved `ControlTickTag` equals new `tag`) | Two facts close this completely: (1) `Engine.upk` property flags show `SkelControlBase.ControlTickTag` (plus `AnimNode.NodeTickTag`, `NodeInitTag`, and `SkeletalMeshComponent.TickTag`, `InitTag`, `bAnimTreeInitialised`) is `CPF_Transient`, so cooked templates do not persist runtime tags and fresh copies start at `0`; (2) inside `InitSkelControls`, when a control's `ControlTickTag` already equals `Component.TickTag`, native does not error — it simply skips updating `ControlTickTag` and skips appending the control to `SkelControlTickArray`, then still checks `bPostPhysicsController` (updating `PostPhysSkelControlIndex[bone]` and breaking out of that bone's chain if true) and otherwise advances to `NextControl` (section 5.2). | Remove `NotRead` on `TAG_COLLISION`: fall through to the existing `if now != tag` branch (skipping duplicate append while still checking `bPostPhysicsController` and advancing `NextControl`), and keep transient `ControlTickTag = 0` on fresh tree copies. | high (native decompile + `Engine.upk` `PropertyFlags` audit) |
| 13 | `crates/ow-world/src/world/physx_level.rs:129` | `NotYet.not_read(NOT_LOADED)` (unloaded or failed component handle) | Native `SkeletalMeshComponent.SetHasPhysicsAssetInstance` reads resident component fields directly with zero lazy package loads (section 6.1). | Reclassify to `NotYet.layer_absent` / `NotYet.not_ported` (host residency boundary). | high (native decompile) |
| 14 | `crates/ow-world/src/world/physx_level.rs:138` | `NotYet.not_read(TEAR_DOWN)` (`bHasPhysicsAssetInstance` `true -> false`) | Native `SkeletalMeshComponent.SetHasPhysicsAssetInstance(false)` when `bHasPhysicsAssetInstance` is currently `true` calls virtual `TermArticulated(NULL)` (same body across all four `SkeletalMeshComponent` class tables) and then clears `bHasPhysicsAssetInstance = false` (leaving `bSkelCompFixed` untouched). `TermArticulated(NULL)` tests `PhysicsAssetInstance != None`: if `None`, it is a no-op; if non-`None`, it calls `PhysicsAssetInstance.TermInstance(NULL)` to tear down every PhysX constraint in `Constraints` and every PhysX rigid body in `Bodies` via `RB_BodyInstance.TermBody(NULL)`, clears the array slots, and nulls `PhysicsAssetInstance = None` (section 6.2). | Remove `NotRead` on `TEAR_DOWN`: inspect declared property `SkeletalMeshComponent.PhysicsAssetInstance`. If `None`, clear `bHasPhysicsAssetInstance = false` directly; if non-`None`, return `NotYet.layer_absent(TEAR_DOWN, RIGID_LAYER, RECORD)` (the same rigid-body physics layer already named at `L136`). | high (native decompile + `Engine.upk` check + 4-table audit) |

## 1. Spawn balance selection and residency (`crates/ow-world/src/spawn_balance.rs`)

**Evidence.** Script disassembly (`research/script_disasm.py`) of `WillowGame.upk`
`PopulationFactoryBalancedAIPawn.SetupBalancedPopulationActor` and `Engine.upk` `Pawn.InitializeBalanceDefinitionState`
and `Pawn.ApplyBalanceDefinitionCustomizations`. Cross-references
[NATIVE_SET_DEFAULT_PHYSICS_AND_SPAWN_BALANCE.md](NATIVE_SET_DEFAULT_PHYSICS_AND_SPAWN_BALANCE.md). **UNVERIFIED in
the running game.**

### 1.1 Harness balance-scan refusal (`spawn_balance.rs:62`)

In the running game, spawning a balanced AI pawn never scans a package's exports to guess a `PawnBalanceDefinition`
from `AIPawnArchetype`:
1. `PopulationFactoryBalancedAIPawn.SetupBalancedPopulationActor` receives its explicit `PawnBalanceDefinition` (from
   the population factory's weighted spawn-option list) and passes it directly into
   `Pawn.InitializeBalanceDefinitionState(PawnBalanceDefinition, -1)`.
2. Inside `Pawn.InitializeBalanceDefinitionState(InBalanceDefinition, InGradeIndex)`:
   - It assigns `BalanceDefinitionState.BalanceDefinition = InBalanceDefinition`,
     `BalanceDefinitionState.GradeIndex = InGradeIndex`, and `BalanceDefinitionState.bGradeCustomizationsApplied = false`.
   - If `InBalanceDefinition` is `None`, the call completes cleanly with `BalanceDefinition = None` and `GradeIndex = -1`.
   - Inside `Pawn.ApplyBalanceDefinitionCustomizations`, when `BalanceDefinitionState.BalanceDefinition` is `None`,
     `ApplyGradeCustomizations` is skipped with no error.

Therefore the "0 matches or >1 matches in the `AIPawnArchetype` package" failure in `spawn_balance.rs:62` is not an
unread native rule — it is a missing population-factory input boundary in the test harness. Reclassify `L62` from
`NotYet.not_read` to `NotYet.layer_absent` (`"population factory"`) or `NotYet.not_ported`.

### 1.2 Unloaded balance handle (`spawn_balance.rs:68`)

`Pawn.InitializeBalanceDefinitionState` and `Pawn.ApplyBalanceDefinitionCustomizations` are pure UnrealScript and do
not perform native lazy package loads. A handle that the host definition store has not loaded is a host residency gap,
not an unread native rule. Reclassify `L68` from `NotYet.not_read` to `NotYet.layer_absent` / `NotYet.not_ported`.

## 2. Pickup touch trace: zero-length segments and level BSP (`crates/ow-world/src/touch_trace.rs`)

**Evidence.** Local read-only Ghidra 12.1.4 inspection of `Borderlands2.exe` covering `DroppedPickup.TouchPickupTrace`
(both script wrapper and virtual body), the world single-line and multi-line checks, the world BSP line check, the
level `Model` line check and fast zero-extent BSP traversal, and the collision octree's zero-extent line traversal.
Cross-references [NATIVE_TOUCH_PICKUP_TRACE.md](NATIVE_TOUCH_PICKUP_TRACE.md). **UNVERIFIED in the running game.**

### 2.1 Zero-length segment (`touch_trace.rs:60`)

`DroppedPickup.TouchPickupTrace` delegates directly to the world's single-line check and multi-line check with zero
extent, source actor equal to the pickup, and trace flags `134226566` (plus single-result bit `1024` added by the
single-line wrapper). Neither routine checks for or rejects `Start == End`:

1. **Level BSP pass first (bit `4`).** For each level's `Model`, the fast zero-extent BSP traversal computes the signed
   plane distance `d0` at `Start` and `d1` at `End`. When `Start == End`, `d0 == d1` at every splitting plane:
   - If `d0 > -0.001` (front side): descends the front child, marking the ray as having reached outside space unless
     the node's surface flags keep it solid.
   - Else if `d0 < 0.001` (back side): descends the back child, updating outside status to solid unless the surface is
     non-blocking.
   - Note that the two branches overlap on `[-0.001, 0.001]` (the front test runs first with strict `> -0.001`, so the
     exact-plane split division `d0 / (d1 - d0)` is only reachable when `d0` and `d1` straddle the plane; with
     `d0 == d1`, `d0 > -0.001` holds whenever `d0 >= 0` and `d0 < 0.001` holds whenever `d0 < 0`, so every finite
     zero-length segment walks straight to a leaf without dividing by zero).
   - At a leaf: if the leaf is outside (open air), traversal returns clear; if the leaf is solid, traversal records a
     hit at `Start` with the parent splitting plane's normal and returns hit.
   - On a BSP hit in `Model`'s line check, `Delta = End - Start` is `(0, 0, 0)`, so the projection divides `0 / 0 = NaN`
     and the pullback clamp (`if 0.0 <= t { min(t, 1.0) } else { 0.0 }`) clamps `NaN` to `Time = 0.0`, setting
     `Location = Start` and `Actor = WorldInfo`.
   - Back in the world's multi-line check, the adjusted ray fraction becomes `0.0`, which fails the `> 1e-8` gate before
     the collision octree, so the actor pass is skipped and `TouchPickupTrace` returns `false`.
2. **Actor collision octree pass (if BSP is clear).** With `Time = 1.0 > 1e-8`, the multi-line check calls the
   collision octree's line check. In its zero-extent branch:
   - Zero delta axes are guarded explicitly rather than causing an invalid octree rejection: for each axis with
     `delta <= 0`, the octree checks whether `Start` lies within the root box's min/max bounds along that axis and sets
     the entry/exit parameters to `-FLT_MAX` / `+FLT_MAX` (or `+FLT_MAX` / `+FLT_MAX` if outside) while marking the
     parallel-axis mask.
   - If `Start` lies inside the octree root box, the octree traverses every node containing `Start`, performs the
     candidate primitive AABB overlap test against `Start`, applies the `Owner`-chain exclusion (both directions) and
     the owner's per-class trace filter, and invokes each surviving primitive's `LineCheck` with `Start == End`.

**Off replacement (`touch_trace.rs:60`).** Remove the `NotRead` early return on `start_loc == end_loc`. Run the level
check as point-in-solid classification (solid -> `Ok(false)`, open -> continue) and run the actor walk over the
degenerate box `[start_loc, start_loc]` (zero extent). Any candidate reaching an unread downstream primitive line test
keeps its existing refusal; if the collision service does not support point-in-solid queries for zero-length segments,
return `NotYet.layer_absent` / `NotYet.not_ported`, not `NotRead`.

### 2.2 Level BSP line check and `Sweep.Unsupported` (`touch_trace.rs:65`)

This reading also settles the open question in [NATIVE_TOUCH_PICKUP_TRACE.md](NATIVE_TOUCH_PICKUP_TRACE.md) section 2
("Whether the level's own line test is one-sided was not read"):
- The level's BSP test is a **solid-space CSG BSP classification**, not a single-sided triangle-mesh intersection.
- `TouchPickupTrace` passes flags `134226566` (bit `4096` clear, so the BSP check's ignore-initial-solid flag is clear).
- Consequently, a segment that starts inside solid BSP hits immediately at `Time = 0` regardless of travel direction; a
  segment starting in open air and crossing into solid BSP hits the splitting plane where it enters solid space, pulls
  back along the segment by `0.5 / segment_length` (clamped to `[0, 1]`), and flips the reported normal if its dot
  product with `Start - End` is negative so the hit normal always faces toward `Start`.
- The multi-line check iterates all loaded levels in the world, keeps the earliest hit (`Time`), tags it with
  `WorldInfo`, and under `TouchPickupTrace`'s first-hit flag (`512`) returns immediately without walking actors, so
  `TouchPickupTrace` returns `false`.

**Off replacement (`touch_trace.rs:65`).** Because the native level-part rule is now read, `Sweep.Unsupported` from the
host collision service is no longer `NotRead` — reclassify it to `NotYet.layer_absent` (level BSP collision in the
collision service) or `NotYet.not_ported`.

## 3. `WorldInfo.AllControllers` residency and live mutation (`crates/ow-world/src/world/all_controllers.rs`)

**Evidence.** Local read-only Ghidra 12.1.4 inspection of `WorldInfo.AllControllers` in `Borderlands2.exe`.
Cross-references [NATIVE_LINK6_AFTER_TAKE.md](NATIVE_LINK6_AFTER_TAKE.md). **UNVERIFIED in the running game.**

### 3.1 Unloaded handles (`all_controllers.rs:49`)

`WorldInfo.AllControllers` walks the resident `WorldInfo.ControllerList` pointer and each controller's resident
`NextController` pointer directly, performing zero lazy package loads. Reclassify `L49` from `NotYet.not_read` to
`NotYet.layer_absent` / `NotYet.not_ported` (host residency boundary).

### 3.2 Exact live mutation semantics during iteration (`all_controllers.rs:90`)

In `Borderlands2.exe`, `WorldInfo.AllControllers` does **not** snapshot the controller list into an array; it holds a
single live `Controller` cursor initialized once on entry from `WorldInfo.ControllerList`:
1. **Unfiltered path (`BaseClass` is `None` or `Engine.Controller`):** On each step, while `Cursor != None`, the native
   writes `OutController = Cursor`, advances **`Cursor = Cursor.NextController` BEFORE executing the loop body**, and
   then runs the loop body.
2. **Subclass-filtered path (`BaseClass` is a strict subclass of `Engine.Controller`):** On each step, the native scans
   forward until it finds a `Cursor` that `IsA(BaseClass)`, writes `OutController = Cursor`, advances
   **`Cursor = Cursor.NextController` BEFORE executing the loop body**, and then runs the loop body.
3. **Consequences for every mutation pattern:**
   - **Destroying or unlinking `Current` inside the loop body:** Safe and tolerated; because `Cursor` was already
     advanced to `Current.NextController` before the body ran, iteration continues seamlessly with the successor.
   - **Splicing or unlinking nodes strictly after `Current` (mutating `Next.NextController`, or unlinking `Next`):**
     Observed live on subsequent iterations because `Cursor` walks the live `NextController` pointers. (If `Current`
     unlinks `Next` itself, `Cursor` still holds `Next`, so `Next` is still visited once before following its updated
     `NextController`.)
   - **Prepending a new head to `WorldInfo.ControllerList` during the loop:** Never visited by the active loop, because
     `WorldInfo.ControllerList` is read only once upon entering the iterator.

**Off replacement (`all_controllers.rs:90`).** The native rule is now completely read; `all_controllers.rs` only stops
on list changes because `ow-vm` currently snapshots iterator outputs into a `Vec` instead of stepping a live cursor.
Reclassify `L90` from `NotYet.not_read` to `NotYet.not_ported` (VM live-cursor iterator stepping), and once live-cursor
iteration is ported, implement the pre-body `Cursor = Current.NextController` advance directly.

## 4. Pawn animation-node lookups (`crates/ow-world/src/world/anim_node_lookup.rs`)

**Evidence.** Local read-only Ghidra 12.1.4 inspection of `AnimNode.FindAnimNode`, `AnimNode.GetNodes` and
`AnimNode.GetNodesInternal` across all 58 `AnimNode`-family class tables, `SkeletalMeshComponent.InitAnimTree`,
`WillowPawn.PostInitBodyComposition`, `WillowPawn.GetAimOffsetNodeName`, and the `SlotNodes` rebuild helper, plus
`WillowGame.upk` property inspection (`StanceTypeDefinition.AimOffsetName`, `WillowPawn.CurrentStance`,
`BodyClassDefinition.AimOffsetNodeName`). Cross-references [NATIVE_ANIM_NODE_LOOKUP.md](NATIVE_ANIM_NODE_LOOKUP.md).
**UNVERIFIED in the running game.**

### 4.1 Fallback lookup when the tick list is uninitialised (`anim_node_lookup.rs:193`)

When `AnimNode.FindAnimNode(NodeName)` runs on a tree root whose component tick list (`AnimNodes`) is empty or does not
belong to this tree (which is the native state corresponding to `!plan.initialise`):
1. The native increments a global node-search tag, sets a global gather flag, invokes virtual `GetNodes(&OutNodes)` on
   the root node, and clears the gather flag.
2. Auditing all 58 `AnimNode`-family class tables in `Borderlands2.exe` finds **only two** distinct `GetNodes`
   implementations:
   - **`AnimNode` (leaf nodes):** If the node's search tag differs from the global search tag, stamps the tag and
     appends `self` to `OutNodes`.
   - **`AnimNodeBlendBase` (shared by `AnimTree` and every blend/tree subclass):** If the node's search tag differs from
     the global search tag, stamps the tag, appends `self` to `OutNodes`, and then loops over `Children` in array order
     (`0..Children.len()`), calling `Children[i].Anim.GetNodes(&OutNodes)` on each non-null child.
3. `FindAnimNode` then linearly scans `OutNodes` and returns the first node whose `NodeName` matches (exact name and
   number; `None` is not special and matches the first unnamed node).
4. In `WillowPawn.PostInitBodyComposition`, the `SlotNodes` rebuild empties `Pawn.SlotNodes` and scans **only**
   `Mesh.AnimNodes` (never calling `GetNodes`), so when `!plan.initialise` leaves `AnimNodes` empty, `Pawn.SlotNodes`
   is empty.
5. In passing, the same 58-table audit also found only two `GetNodesInternal` bodies (`AnimNode` no-op,
   `AnimNodeBlendBase` pre-order `Children` recursion gated by all-parents-tagged and `NodeTickTag != Component.TickTag`),
   confirming the tick-list builder's traversal structure.

**Off replacement (`anim_node_lookup.rs:193`).** Remove `NotRead` on `!plan.initialise`: traverse the tree from the root
in pre-order depth-first order over `Children[*].Anim` with a visited set for `find_node`, run `find_control` over
`SkelControlLists` unchanged, and leave `out.slots` empty.

### 4.2 Failed `BodyClass` handle (`anim_node_lookup.rs:200`)

Neither `WillowPawn.PostInitBodyComposition` nor `WillowPawn.GetAimOffsetNodeName` performs lazy package loads. A failed
definition-store handle is a host store/residency failure, not an unread native rule. Reclassify `L200` from
`NotYet.not_read` to `NotYet.layer_absent` / `NotYet.not_ported` (or `VmError.Script` for a broken store handle).

### 4.3 `BodyClass == None` in `WillowPawn.PostInitBodyComposition` (`anim_node_lookup.rs:211`)

Direct inspection of `WillowPawn.PostInitBodyComposition` and `WillowPawn.GetAimOffsetNodeName` (only one
implementation across `WillowPawn` subclasses) settles `BodyClass == None` completely:
1. **`ArmBoneBlend`**, **`LeftHandIK`**, **`bUsingFootIK`**, and **`SlotNodes`** do not read `BodyClass` at all and run
   unconditionally whenever the new `Mesh` component is non-null.
2. **`HeadLookAt`** explicitly branches on `BodyClass == None`: if `BodyClass` is `None`, it stores `HeadLookAt = None`
   without calling `FindSkelControl`; otherwise it calls `FindSkelControl(BodyClass.HeadLookAtName)` and casts to
   `WillowSkelControl_LookAtActor`.
3. **`AimOffset`** calls virtual `WillowPawn.GetAimOffsetNodeName()` and passes the returned `FName` to
   `Mesh.FindAnimNode(...)`, casting the result to `WillowAnimNodeAimOffset`. `GetAimOffsetNodeName()` checks:
   - First, if `Pawn.CurrentStance != None` and `CurrentStance.AimOffsetName != None`, return
     `CurrentStance.AimOffsetName`.
   - Else if `Pawn.BodyClass != None`, return `BodyClass.AimOffsetNodeName`.
   - Else return `None` (`NameId.NONE`).
   - Because `FindAnimNode(None)` does not short-circuit, a `None` name searches for the first node whose `NodeName` is
     `None` and keeps it only if it is a `WillowAnimNodeAimOffset` (typically yielding `None`, since the unnamed root
     `AnimTree` fails the cast).

**Off replacement (`anim_node_lookup.rs:211`).** Remove `NotRead` on `body.is_none()`: execute `ArmBoneBlend`,
`LeftHandIK`, `bUsingFootIK`, and `SlotNodes` normally; set `out.head_look_at = None`; compute `aim` via
`CurrentStance.AimOffsetName` (if non-`None`) else `BodyClass.AimOffsetNodeName` (if `BodyClass` is `Some`) else
`NameId.NONE`, and run `kept(vm, find_node(vm, ticks, aim)?, "WillowAnimNodeAimOffset")?`.

## 5. Skeletal control arrays (`crates/ow-world/src/world/control_arrays.rs`)

**Evidence.** Local read-only Ghidra 12.1.4 inspection of `SkeletalMeshComponent.InitSkelControls`, `InitAnimTree`,
`AddSkelControl`, and `RemoveSkelControl`, plus `Engine.upk` `PropertyFlags` inspection for `SkelControlBase`,
`AnimNode`, and `SkeletalMeshComponent`. Cross-references [NATIVE_COPY_COMPONENT_PASS.md](NATIVE_COPY_COMPONENT_PASS.md).
**UNVERIFIED in the running game.**

### 5.1 More than 255 control lists (`control_arrays.rs:167` and `control_arrays.rs:179`)

In `SkeletalMeshComponent.InitSkelControls`:
- The outer loop iterates `i` from `0` to `SkelControlLists.len() - 1` using a signed 32-bit integer with **no**
  `> 255` check or assertion.
- When a bone slot currently holds `255` (`NO_LIST`), the builder stores `(u8)i` directly into `SkelControlIndex[bone]`
  (truncating `i` to its low 8 bits), and when a post-physics controller is encountered, stores `(u8)i` directly into
  `PostPhysSkelControlIndex[bone]`.
- Exact overflow consequences:
  - Index `255` writes `255` into `SkelControlIndex[bone]`, which equals `NO_LIST`, so any later list targeting the same
    bone sees `NO_LIST` and overwrites that bone's entry (while index `255`'s chain still ran and appended its controls
    to `SkelControlTickArray`).
  - Index `256` wraps to `0`, index `257` wraps to `1`, etc.
  - Later runtime lookups (`AddSkelControl` / `RemoveSkelControl`) read `SkelControlIndex[bone]` as an unsigned byte and
    index `SkelControlLists[byte]`, asserting `byte < SkelControlLists.len()`.

**Off replacement (`control_arrays.rs:167, 179`).** Both `NotRead` stops are closed. Either mirror native byte
truncation (`i as u8`, including the `NO_LIST` collision at `255`), or — if the host deliberately rejects malformed
>255-list trees — replace the `NotRead` with `VmError.Script` / `NotYet.not_ported`.

### 5.2 `ControlTickTag` collision (`control_arrays.rs:206`)

Two independent facts close `TAG_COLLISION`:
1. **`CPF_Transient` in `Engine.upk`.** Checking property flags in `Engine.upk` confirms that
   `SkelControlBase.ControlTickTag` carries `CPF_Transient` (as do `AnimNode.NodeTickTag`, `AnimNode.NodeInitTag`, and
   `SkeletalMeshComponent.TickTag`, `InitTag`, `bAnimTreeInitialised`). Cooked package templates therefore never persist
   runtime tick tags, and freshly duplicated controls begin with `ControlTickTag = 0` (while `InitAnimTree` increments
   `Component.TickTag` once for the node tick pass and `InitSkelControls` increments it a second time, giving
   `tag = old_tick_tag + 2`).
2. **Native behaviour when a tag already equals `Component.TickTag`.** Inside `InitSkelControls`, for every control in a
   bone's `NextControl` chain:
   - If `Control.ControlTickTag != Component.TickTag`, native sets `Control.ControlTickTag = Component.TickTag` and
     appends `Control` to `SkelControlTickArray`.
   - If `Control.ControlTickTag == Component.TickTag` already (whether from a shared control appearing in two chains or
     from a pre-populated synthetic tag), native **does not error or abort**: it simply skips modifying `ControlTickTag`
     and skips appending `Control` to `SkelControlTickArray` (avoiding duplicate tick entries).
   - Either way, native then checks `Control.bPostPhysicsController`: if true, it allocates (if empty, zero-filled with
     `255`) and writes `PostPhysSkelControlIndex[bone] = (u8)i` and breaks out of that bone's chain; otherwise it
     advances to `Control.NextControl`.

**Off replacement (`control_arrays.rs:206`).** Remove the `TAG_COLLISION` `NotRead` check completely: let `now == tag`
fall directly into the existing `if now != tag { ... }` guard so duplicate appends are skipped while
`bPostPhysicsController` and `NextControl` continue exactly as in native.

## 6. `SkeletalMeshComponent.SetHasPhysicsAssetInstance` (`crates/ow-world/src/world/physx_level.rs`)

**Evidence.** Local read-only Ghidra 12.1.4 inspection of `SkeletalMeshComponent.SetHasPhysicsAssetInstance`,
`TermArticulated` across all four `SkeletalMeshComponent` class tables, `PhysicsAssetInstance.TermInstance`, and
`RB_BodyInstance.TermBody`, plus `Engine.upk` property verification (`SkeletalMeshComponent.PhysicsAssetInstance`).
Cross-references [NATIVE_GETPHYSXLEVEL_AND_AFTER.md](NATIVE_GETPHYSXLEVEL_AND_AFTER.md). **UNVERIFIED in the running
game.**

### 6.1 Unloaded or failed component handle (`physx_level.rs:129`)

`SkeletalMeshComponent.SetHasPhysicsAssetInstance` reads and mutates resident component state only, with zero lazy
package loads. Reclassify `L129` from `NotYet.not_read` to `NotYet.layer_absent` / `NotYet.not_ported` (host residency
boundary).

### 6.2 Tear-down branch (`bHasPhysicsAssetInstance` `true -> false`, `physx_level.rs:138`)

When `SetHasPhysicsAssetInstance(bHasInstance = false)` is called on a component whose `bHasPhysicsAssetInstance` is
currently `true`:
1. Native invokes virtual `TermArticulated(NULL)` (all four `SkeletalMeshComponent` class tables install the same body)
   and then unconditionally clears `bHasPhysicsAssetInstance = false` (leaving `bSkelCompFixed` unchanged, and not
   calling `UpdateSkelPose`).
2. Inside `TermArticulated(Scene = NULL)`:
   - If `this.PhysicsAssetInstance == None`, it returns immediately with **zero side effects**.
   - If `this.PhysicsAssetInstance != None`, it calls `PhysicsAssetInstance.TermInstance(NULL)`, and if that returns
     true (non-zero), sets `this.PhysicsAssetInstance = None`.
3. Inside `PhysicsAssetInstance.TermInstance(Scene = NULL)`:
   - Iterates `Constraints`, destroying each PhysX constraint/joint in its physics scene (or queueing deferred release
     outside the editor) and clearing each slot to `None`.
   - Iterates `Bodies`, calling `RB_BodyInstance.TermBody(NULL)` on each body, freeing the wrapper, and clearing each
     slot to `None`.
   - Returns true whenever any constraint/body was torn down or `bInitBodies` is clear.

**Off replacement (`physx_level.rs:138`).** `SkeletalMeshComponent.PhysicsAssetInstance` is a declared `ObjectProperty`
on `Engine.SkeletalMeshComponent`. Remove `NotRead` on `TEAR_DOWN`:
- Read `PhysicsAssetInstance` on the component.
- If `PhysicsAssetInstance == None`, `TermArticulated(NULL)` is a native no-op: clear `bHasPhysicsAssetInstance = false`
  directly and return `Value.None` (no rigid-body layer needed).
- If `PhysicsAssetInstance != None`, tearing down live PhysX bodies and constraints belongs to the rigid-body physics
  layer: return `NotYet.layer_absent(TEAR_DOWN, RIGID_LAYER, RECORD)` (the same layer already returned at `L136` when
  `want == true`).

## 7. Non-goals and clean-room boundaries

- No Rust files, `ROADMAP.md`, `THIRD_PARTY.md`, or `LICENSE` were modified by this analyst lane.
- Downstream unread points already outside these 14 sites (such as per-primitive `LineCheck` bodies once collision-hash
  admission is established in `touch_trace.rs`, or the rigid-body physics scene itself in `physx_level.rs`) remain
  tracked under their own records.

## 8. Live bl-sdk confirmation plan (not yet run; no session granted)

When a live bl-sdk session is authorized (backups first, read-only hooks, restore saves/config byte-identical after):
1. **`spawn_balance`:** Hook `PopulationFactoryBalancedAIPawn.SetupBalancedPopulationActor` and
   `Pawn.InitializeBalanceDefinitionState` on an AI spawn; confirm `PawnBalanceDefinition` is passed directly and that a
   `None` balance clears `BalanceDefinitionState` without error.
2. **`touch_trace`:** Hook `DroppedPickup.TouchPickupTrace` and log `(StartLoc, EndLoc, result)` for (a) identical
   endpoints `StartLoc == EndLoc` in open air vs inside solid BSP geometry, and (b) a segment starting inside solid BSP
   exiting into open air (confirming solid-space hit at `Time = 0`).
3. **`all_controllers`:** Run a script probe iterating `WorldInfo.AllControllers` while destroying/unlinking the current
   controller vs splicing after it vs spawning a new controller (head prepend), confirming live pre-body cursor advance.
4. **`anim_node_lookup`:** On a `WillowPawn` with `BodyClass == None` (or a `CurrentStance` with `AimOffsetName` set),
   trigger `PostInitBodyComposition` and verify `ArmBoneBlend`, `LeftHandIK`, `bUsingFootIK`, `SlotNodes`, `HeadLookAt`
   (`None`), and `AimOffset` (resolved via `CurrentStance.AimOffsetName` then `BodyClass.AimOffsetNodeName` then `None`);
   call `FindAnimNode` on an uninitialised `AnimTree` and confirm pre-order `Children` DFS order.
5. **`control_arrays`:** Call `InitSkelControls` on a synthetic tree sharing one `SkelControlBase` across two bone lists
   and verify it appears once in `SkelControlTickArray` without error while `PostPhysSkelControlIndex` is still populated.
6. **`physx_level`:** Call `SetHasPhysicsAssetInstance(false)` on a `SkeletalMeshComponent` with
   `bHasPhysicsAssetInstance = true` both with `PhysicsAssetInstance == None` (confirming only the flag clears) and
   with an active ragdoll `PhysicsAssetInstance` (confirming `PhysicsAssetInstance` becomes `None` and rigid bodies tear
   down).
