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
| 10 | `crates/ow-world/src/world/control_arrays.rs:167` | `NotYet.not_read(TOO_MANY_LISTS)` (`lists.len() > 255`) | Native `SkeletalMeshComponent.InitSkelControls` stores the low 8 bits of list index `i` directly into `SkelControlIndex[bone]` and `PostPhysSkelControlIndex[bone]` with no bounds check or assertion against `255`. Index `255` writes `255` (colliding with the `NO_LIST = 255` sentinel so a later list for the same bone overwrites it); index `256` wraps to `0`, etc. (section 5.1). | Remove `NotRead` at `L167`: either match native 8-bit truncation (`i as u8`, with sentinel collision at `255`) or enforce an explicit `VmError.Script` / `NotYet.not_ported` host guard if >255 lists are rejected. | high (native analysis) |
| 11 | `crates/ow-world/src/world/control_arrays.rs:179` | `NotYet.not_read(TOO_MANY_LISTS)` (`u8.try_from(i)` inside `build`) | Same native finding as `L167`: `InitSkelControls` truncates `i` directly to a byte with no `> 255` check (section 5.1). | Remove `NotRead` at `L179` in lockstep with `L167`. | high (native decompile) |
| 12 | `crates/ow-world/src/world/control_arrays.rs:206` | `NotYet.not_read(TAG_COLLISION)` (saved `ControlTickTag` equals new `tag`) | Two facts close this completely: (1) `Engine.upk` property flags show `SkelControlBase.ControlTickTag` (plus `AnimNode.NodeTickTag`, `NodeInitTag`, and `SkeletalMeshComponent.TickTag`, `InitTag`, `bAnimTreeInitialised`) is `CPF_Transient`, so cooked templates do not persist runtime tags and fresh copies start at `0`; (2) inside `InitSkelControls`, when a control's `ControlTickTag` already equals `Component.TickTag`, native does not error — it simply skips updating `ControlTickTag` and skips appending the control to `SkelControlTickArray`, then still checks `bPostPhysicsController` (updating `PostPhysSkelControlIndex[bone]` and breaking out of that bone's chain if true) and otherwise advances to `NextControl` (section 5.2). | Remove `NotRead` on `TAG_COLLISION`: fall through to the existing `if now != tag` branch (skipping duplicate append while still checking `bPostPhysicsController` and advancing `NextControl`), and keep transient `ControlTickTag = 0` on fresh tree copies. | high (native decompile + `Engine.upk` `PropertyFlags` audit) |
| 13 | `crates/ow-world/src/world/physx_level.rs:129` | `NotYet.not_read(NOT_LOADED)` (unloaded or failed component handle) | Native `SkeletalMeshComponent.SetHasPhysicsAssetInstance` reads resident component fields directly with zero lazy package loads (section 6.1). | Reclassify to `NotYet.layer_absent` / `NotYet.not_ported` (host residency boundary). | high (native decompile) |
| 14 | `crates/ow-world/src/world/physx_level.rs:138` | `NotYet.not_read(TEAR_DOWN)` (`bHasPhysicsAssetInstance` `true -> false`) | Native `SkeletalMeshComponent.SetHasPhysicsAssetInstance(false)` when `bHasPhysicsAssetInstance` is currently `true` calls virtual `TermArticulated` with no scene (same body across all four `SkeletalMeshComponent` class tables) and then clears `bHasPhysicsAssetInstance = false` (leaving `bSkelCompFixed` untouched). `TermArticulated` tests `PhysicsAssetInstance != None`: if `None`, it is a no-op; if non-`None`, it tears down every PhysX constraint in `Constraints` and every PhysX rigid body in `Bodies`, clears the array slots, and nulls `PhysicsAssetInstance = None` (section 6.2). | Remove `NotRead` on `TEAR_DOWN`: inspect declared property `SkeletalMeshComponent.PhysicsAssetInstance`. If `None`, clear `bHasPhysicsAssetInstance = false` directly; if non-`None`, return `NotYet.layer_absent(TEAR_DOWN, RIGID_LAYER, RECORD)` (the same rigid-body physics layer already named at `L136`). | high (native analysis + `Engine.upk` check + 4-table audit) |

## 1. Spawn balance selection and residency (`crates/ow-world/src/spawn_balance.rs`)

**Evidence.** Script disassembly (`research/script_disasm.py`) of `WillowGame.upk`
`PopulationFactoryBalancedAIPawn.SetupBalancedPopulationActor` and `Engine.upk` `Pawn.InitializeBalanceDefinitionState`
and `Pawn.ApplyBalanceDefinitionCustomizations`. Cross-references
[NATIVE_SET_DEFAULT_PHYSICS_AND_SPAWN_BALANCE.md](NATIVE_SET_DEFAULT_PHYSICS_AND_SPAWN_BALANCE.md). **UNVERIFIED in
the running game.**

### 1.1 Harness balance-scan refusal (`spawn_balance.rs:62`)

- **Inputs:** a `PopulationFactoryBalancedAIPawn` weighted spawn-option entry (`PawnBalanceDefinition`, may be `None`)
  and a spawned `Pawn`.
- **Observable results:**
  - The game never scans a package's exports to guess a `PawnBalanceDefinition` from `AIPawnArchetype`:
    `PopulationFactoryBalancedAIPawn.SetupBalancedPopulationActor` passes its explicit `PawnBalanceDefinition` directly
    to `Pawn.InitializeBalanceDefinitionState(PawnBalanceDefinition, -1)`.
  - `Pawn.InitializeBalanceDefinitionState(InBalanceDefinition, InGradeIndex)` sets
    `BalanceDefinitionState.BalanceDefinition = InBalanceDefinition`, `BalanceDefinitionState.GradeIndex = InGradeIndex`,
    and `BalanceDefinitionState.bGradeCustomizationsApplied = false`.
  - When `InBalanceDefinition` is `None`, initialization succeeds with `BalanceDefinition = None` and `GradeIndex = -1`,
    and `Pawn.ApplyBalanceDefinitionCustomizations` skips `ApplyGradeCustomizations` cleanly without error.
- **Side effects and observable ordering constraints:** `BalanceDefinitionState` fields are assigned before
  `ApplyBalanceDefinitionCustomizations` inspects them.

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

- **Inputs:** source `DroppedPickup`, degenerate endpoints `Start == End`, zero extent, and `TouchPickupTrace` trace
  flags `134226566` (plus single-result bit `1024` from the single-line wrapper).
- **Observable results:**
  - Neither `DroppedPickup.TouchPickupTrace` nor the world line-check routines reject `Start == End`.
  - **Level BSP classification (world-geometry flag bit `4`):** classifies `Start` against each loaded level's CSG BSP
    `Model` (`0.001` plane tolerance, with points on the splitting plane classified on the front side):
    - If `Start` classifies inside **solid BSP space**, the level check hits immediately at `Time = 0.0`,
      `Location = Start`, `Actor = WorldInfo` (with the enclosing splitting plane's normal), and `TouchPickupTrace`
      returns `false`.
    - If `Start` classifies in **open BSP space**, the level check reports clear (`Time = 1.0`).
  - **Actor collision octree (only when level BSP is clear):** handles zero-delta axes without divide-by-zero rejection,
    testing whether `Start` falls inside the octree root bounds and overlapping nodes; for each candidate primitive
    whose bounding box contains `Start`, applies bidirectional `Owner`-chain exclusion and the owner's per-class trace
    filter, then invokes the surviving primitive's line test with `Start == End`.
- **Side effects and observable ordering constraints:**
  - Read-only collision query.
  - The level BSP pass runs before the actor octree; a solid-BSP hit at `Time = 0.0` short-circuits the actor octree
    entirely (since the remaining trace fraction `0.0` does not exceed the `1e-8` actor-pass threshold).

**Off replacement (`touch_trace.rs:60`).** Remove the `NotRead` early return on `start_loc == end_loc`. Run the level
check as point-in-solid classification (solid -> `Ok(false)`, open -> continue) and run the actor walk over the
degenerate box `[start_loc, start_loc]` (zero extent). Any candidate reaching an unread downstream primitive line test
keeps its existing refusal; if the collision service does not support point-in-solid queries for zero-length segments,
return `NotYet.layer_absent` / `NotYet.not_ported`, not `NotRead`.

### 2.2 Level BSP line check and `Sweep.Unsupported` (`touch_trace.rs:65`)

This settles the open question in [NATIVE_TOUCH_PICKUP_TRACE.md](NATIVE_TOUCH_PICKUP_TRACE.md) section 2
("Whether the level's own line test is one-sided was not read"):

- **Inputs:** segment `(Start, End)`, loaded levels' CSG BSP `Model`s, and `TouchPickupTrace` trace flags `134226566`
  (first-hit flag bit `512` set; ignore-initial-solid flag bit `4096` clear).
- **Observable results:**
  - The level check is a **solid-space CSG BSP classification**, not a single-sided triangle-mesh intersection.
  - A segment starting inside solid BSP space hits immediately at `Time = 0.0` regardless of travel direction (because
    bit `4096` is clear).
  - A segment starting in open air and entering solid BSP space hits the entry splitting plane (`0.001` plane
    tolerance), pulls back along the segment by `0.5 / segment_length` (clamped to `[0, 1]`), and orients the reported
    hit normal to face toward `Start` (flipping it whenever its dot product with `Start - End` is negative).
  - Across all loaded levels, the earliest hit (`Time`) is retained, tagged with `WorldInfo`, and under first-hit flag
    `512` returns `false` from `TouchPickupTrace` without walking actors.
- **Side effects and observable ordering constraints:** read-only query; level BSP precedes the actor pass and early-outs
  on any hit under flag `512`.

**Off replacement (`touch_trace.rs:65`).** Because the native level-part rule is now documented, `Sweep.Unsupported` from the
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

- **Inputs:** `WorldInfo.ControllerList` head link, each `Controller`'s live `NextController` link, optional `BaseClass`
  filter, and an output `OutController` variable bound for each loop body execution.
- **Observable results:**
  - `WorldInfo.AllControllers` does **not** snapshot the controller list; it maintains a single live `Cursor` initialized
    once on iterator entry from `WorldInfo.ControllerList`.
  - **Unfiltered (`BaseClass` is `None` or `Engine.Controller`):** yields each non-null `Cursor` along the live
    `NextController` chain until `None`.
  - **Subclass-filtered (`BaseClass` is a strict subclass of `Engine.Controller`):** skips non-matching controllers until
    `Cursor.IsA(BaseClass)` holds, yields that `Cursor`, and continues along the live `NextController` chain until
    `None`.
  - **Observable mutation outcomes:**
    - **Destroying or unlinking `Current` during the loop body:** tolerated safely; iteration continues with what was
      `Current.NextController` immediately prior to entering the body.
    - **Splicing or unlinking nodes strictly after `Current`:** observed live on subsequent iterations because `Cursor`
      follows live `NextController` links. (If the body unlinks the saved successor `Next` itself, `Next` is still
      visited once because `Cursor` already points to it, and iteration then follows `Next`'s updated `NextController`.)
    - **Prepending a new head to `WorldInfo.ControllerList` during the loop:** never visited by the active loop, because
      `WorldInfo.ControllerList` is read only once on iterator entry.
- **Side effects and observable ordering constraints:**
  - In both the unfiltered and subclass-filtered paths, `OutController = Current` and
    `Cursor = Current.NextController` are recorded **before** executing the loop body for `Current`.

**Off replacement (`all_controllers.rs:90`).** The native contract is documented; `all_controllers.rs` only stops on
list changes because `ow-vm` currently snapshots iterator outputs into a `Vec` instead of stepping a live cursor.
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

- **Inputs:** root `AnimNode` / `AnimTree` whose component tick list (`Mesh.AnimNodes`) is empty or belongs to another
  tree (`!plan.initialise`), requested `NodeName`, and the tree's `Children[*].Anim` links.
- **Observable results:**
  - Across all 58 `AnimNode`-family class tables, `GetNodes` has **only two** distinct behaviors:
    - **`AnimNode` (leaf nodes):** visits `self` once (deduplicated per search).
    - **`AnimNodeBlendBase` (shared by `AnimTree` and every blend/tree subclass):** visits `self` once (deduplicated per
      search), then visits each non-null `Children[i].Anim` in ascending index order (`0..Children.len()`).
  - `AnimNode.FindAnimNode(NodeName)` gathers nodes in that pre-order depth-first sequence (with cycle/shared-node
    deduplication) and returns the first node whose `NodeName` matches exactly (name and number; `None` is matched
    literally against the first unnamed node).
  - In `WillowPawn.PostInitBodyComposition`, `Pawn.SlotNodes` is rebuilt by scanning **only** `Mesh.AnimNodes` (never
    falling back to `GetNodes`), so when `!plan.initialise` leaves `Mesh.AnimNodes` empty, `Pawn.SlotNodes` is empty.
  - Across the same 58 class tables, `GetNodesInternal` likewise has only two behaviors (`AnimNode` no-op,
    `AnimNodeBlendBase` pre-order `Children` recursion gated by all-parents-tagged and `NodeTickTag != Component.TickTag`),
    confirming the tick-list builder's traversal order.
- **Side effects and observable ordering constraints:**
  - Each fallback search stamps a fresh search tag on visited nodes to prevent cycles or duplicate visits; traversal
    order is strictly pre-order (`self` before `Children[0]`, `Children[1]`, ...), which determines which node wins if
    multiple nodes share the same `NodeName`.

**Off replacement (`anim_node_lookup.rs:193`).** Remove `NotRead` on `!plan.initialise`: traverse the tree from the root
in pre-order depth-first order over `Children[*].Anim` with a visited set for `find_node`, run `find_control` over
`SkelControlLists` unchanged, and leave `out.slots` empty.

### 4.2 Failed `BodyClass` handle (`anim_node_lookup.rs:200`)

Neither `WillowPawn.PostInitBodyComposition` nor `WillowPawn.GetAimOffsetNodeName` performs lazy package loads. A failed
definition-store handle is a host store/residency failure, not an unread native rule. Reclassify `L200` from
`NotYet.not_read` to `NotYet.layer_absent` / `NotYet.not_ported` (or `VmError.Script` for a broken store handle).

### 4.3 `BodyClass == None` in `WillowPawn.PostInitBodyComposition` (`anim_node_lookup.rs:211`)

- **Inputs:** receiver `WillowPawn` (with non-null `Mesh`, `CurrentStance`, and `BodyClass == None`) and the mesh's
  animation tree / skeletal control lists.
- **Observable results:**
  - `ArmBoneBlend` (`"ArmBoneBlend"`), `LeftHandIK` (`"LeftHandGrip"`), `bUsingFootIK` (`"WillowFootIK"`), and
    `SlotNodes` do not depend on `BodyClass` and populate unconditionally whenever `Mesh` is non-null.
  - `HeadLookAt` is explicitly set to `None` without calling `FindSkelControl` when `BodyClass == None` (when
    `BodyClass != None`, it calls `FindSkelControl(BodyClass.HeadLookAtName)` and casts to
    `WillowSkelControl_LookAtActor`).
  - `AimOffset` resolves its lookup name via `WillowPawn.GetAimOffsetNodeName()` (one implementation across all
    `WillowPawn` subclasses): returns `CurrentStance.AimOffsetName` when `CurrentStance != None` and
    `CurrentStance.AimOffsetName != None`, else `BodyClass.AimOffsetNodeName` when `BodyClass != None`, else `None`
    (`NameId.NONE`). That `name` is passed to `Mesh.FindAnimNode(...)` and cast to `WillowAnimNodeAimOffset`. Because
    `FindAnimNode(None)` does not short-circuit, a `None` name matches the first unnamed node and yields `None` unless
    that node is a `WillowAnimNodeAimOffset`.
- **Side effects and observable ordering constraints:** `PostInitBodyComposition` updates `ArmBoneBlend`, `LeftHandIK`,
  `bUsingFootIK`, `SlotNodes`, `HeadLookAt`, and `AimOffset` directly on the pawn with no error on `BodyClass == None`.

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

- **Inputs:** `SkeletalMeshComponent.SkelControlLists` array of arbitrary length `N` (including `N > 255`) and per-bone
  index arrays `SkelControlIndex` and `PostPhysSkelControlIndex` (unsigned 8-bit entries, sentinel `NO_LIST = 255`).
- **Observable results:**
  - `SkeletalMeshComponent.InitSkelControls` applies **no** `> 255` bounds check or assertion: each list index `i` is
    truncated to its low 8 bits (`i mod 256`) when stored into `SkelControlIndex[bone]` (when the slot currently holds
    `255`) and into `PostPhysSkelControlIndex[bone]` (when a post-physics controller is encountered).
  - At index `255`, storing `255` collides with `NO_LIST`, so any later list targeting the same bone sees `NO_LIST` and
    overwrites `SkelControlIndex[bone]` (even though list `255`'s chain still appended its controls to
    `SkelControlTickArray`). Indices `256, 257, ...` wrap to `0, 1, ...`.
  - Subsequent lookups (`AddSkelControl` / `RemoveSkelControl`) read the stored unsigned byte and index
    `SkelControlLists[byte]`, asserting `byte < SkelControlLists.len()`.
- **Side effects and observable ordering constraints:** lists are processed in ascending index order (`0 .. N - 1`), so
  the first non-colliding list targeting a bone wins `SkelControlIndex[bone]` unless an index-`255` write leaves the
  `NO_LIST` sentinel exposed to a later list.

**Off replacement (`control_arrays.rs:167, 179`).** Both `NotRead` stops are closed. Either mirror native byte
truncation (`i as u8`, including the `NO_LIST` collision at `255`), or — if the host deliberately rejects malformed
>255-list trees — replace the `NotRead` with `VmError.Script` / `NotYet.not_ported`.

### 5.2 `ControlTickTag` collision (`control_arrays.rs:206`)

- **Inputs:** `SkeletalMeshComponent.TickTag`, each `SkelControlBase`'s `ControlTickTag`, `bPostPhysicsController`, and
  `NextControl` chain across `SkelControlLists`.
- **Observable results:**
  - In `Engine.upk`, `SkelControlBase.ControlTickTag` (along with `AnimNode.NodeTickTag`, `AnimNode.NodeInitTag`, and
    `SkeletalMeshComponent.TickTag`, `InitTag`, `bAnimTreeInitialised`) carries the transient property flag
    (`CPF_Transient`), so cooked templates never persist runtime tags and fresh tree copies start at `0` (while
    `InitAnimTree` increments `Component.TickTag` once for the node tick pass and `InitSkelControls` increments it a
    second time, giving `tag = old_tick_tag + 2`).
  - When a control in a bone's `NextControl` chain already has `ControlTickTag == Component.TickTag` (whether shared
    across two bone lists or pre-populated synthetically), `InitSkelControls` **does not error**: it skips stamping
    `ControlTickTag` and skips appending a duplicate entry to `SkelControlTickArray`.
  - Regardless of whether the control's tag already matched, `bPostPhysicsController` is still evaluated: if true,
    `PostPhysSkelControlIndex` is allocated (filled with `255` if empty), `PostPhysSkelControlIndex[bone]` is set to the
    low 8 bits of `i`, and traversal of that bone's chain stops; otherwise traversal advances to `Control.NextControl`.
- **Side effects and observable ordering constraints:** each unique control appears at most once in
  `SkelControlTickArray` (at its first encounter in ascending list / chain order), while `PostPhysSkelControlIndex[bone]`
  still records the first post-physics controller reached along each bone's chain even if that control was already tagged
  by an earlier bone's chain.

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

- **Inputs:** receiver `SkeletalMeshComponent` with `bHasPhysicsAssetInstance == true`, its declared
  `PhysicsAssetInstance` property (`None` or an active instance holding `Constraints`, `Bodies`, and `bInitBodies`), and
  argument `bHasInstance = false`.
- **Observable results:**
  - Across all four `SkeletalMeshComponent` class tables, `TermArticulated` (invoked with no scene override) shares one
    implementation:
    - When `this.PhysicsAssetInstance == None`: `TermArticulated` is a pure no-op with zero side effects, and
      `SetHasPhysicsAssetInstance(false)` clears `bHasPhysicsAssetInstance = false` (leaving `bSkelCompFixed` unchanged
      and without calling `UpdateSkelPose`).
    - When `this.PhysicsAssetInstance != None`: tears down all PhysX constraints in `Constraints` (destroying or queueing
      deferred release outside the editor and clearing each slot to `None`) and all PhysX rigid bodies in `Bodies`
      (terminating each body, freeing its wrapper, and clearing each slot to `None`); whenever any constraint/body was
      torn down or `bInitBodies` is clear, sets `this.PhysicsAssetInstance = None`; then clears
      `bHasPhysicsAssetInstance = false`.
- **Side effects and observable ordering constraints:** articulated physics teardown completes before
  `bHasPhysicsAssetInstance` is cleared to `false`; constraints are released before rigid bodies; `bSkelCompFixed` is
  never modified and `UpdateSkelPose` is not invoked.

**Off replacement (`physx_level.rs:138`).** `SkeletalMeshComponent.PhysicsAssetInstance` is a declared `ObjectProperty`
on `Engine.SkeletalMeshComponent`. Remove `NotRead` on `TEAR_DOWN`:
- Read `PhysicsAssetInstance` on the component.
- If `PhysicsAssetInstance == None`, `TermArticulated` is a native no-op: clear `bHasPhysicsAssetInstance = false`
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
