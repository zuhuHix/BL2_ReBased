# `AIComponent.ClearState`, `WillowAIComponent.ClearState`, and `WillowPawn.IsSplitScreen` (2026-12-05)

AI-assisted (Antigravity). Analyst lane `ANALYST-AI-CLEAR-STATE`, decision
`docs/decisions/2026-12/2026-12-05-40-native-ai-clear-state.md`. Clean-room analyst only: no runtime code is edited
here; separate implementer lanes code these contracts from this note alone.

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

**Scope.** This note closes the two remaining vertical-slice native gaps on links 3/5 and link 14:
1. **`GearboxFramework.AIComponent.ClearState()`** and **`WillowGame.WillowAIComponent.ClearState()`** (closing both
   `NotRead` stops in `crates/ow-combat/src/l3_death_tail.rs` lines 681 and 703, extending
   [NATIVE_AI_AWARENESS.md](NATIVE_AI_AWARENESS.md) "Leaders, forced target, formations" and "Holds, OnHold, ClearState,
   InitAI").
2. **`WillowGame.WillowPawn.IsSplitScreen()`** (the separate `WillowPawn` native noted as unread in
   [NATIVE_IS_SPLIT_SCREEN.md](NATIVE_IS_SPLIT_SCREEN.md) section 1, needed by link 14).

---

## 1. `AIComponent.ClearState()` and `WillowAIComponent.ClearState()`

**Status:** UNVERIFIED in game.

### 1.1 Subclass census

Across the nine cooked packages, there are **5** classes in the `GearboxFramework.AIComponent` hierarchy:
- `GearboxFramework.AIComponent` (base native implementation);
- `WillowGame.WillowAIComponent` (overrides `ClearState`, calling base first);
- `WillowGame.WillowAIBlackboardComponent` (inherits `WillowAIComponent.ClearState`);
- `WillowGame.WillowAIDenComponent` (inherits `WillowAIComponent.ClearState`);
- `WillowGame.WillowAIEncounterComponent` (script-only subclass of `WillowAIDenComponent`, inheriting
  `WillowAIComponent.ClearState`).

No other subclass overrides `ClearState`. Both `AIComponent.ClearState()` and `WillowAIComponent.ClearState()` share
one native script entry thunk that dispatches through the component's virtual `ClearState`.

### 1.2 Base `GearboxFramework.AIComponent.ClearState()` — behavioural summary

**Crucial negative finding:** `AIComponent.ClearState()` does **not** read or modify `CurrentTarget`, `Targets`,
`ScriptedTarget`, `TargetingDef`, `Holds`, `TargetHolds`, `MovementHolds`, `DemigodHolds`, `GodHolds`, `DialogHolds`,
`HeadLookHolds`, `PhaseLockHolds`, or `MyWillowMind`. Having a non-null `CurrentTarget` or a non-empty `Targets` list
(for example after `NotifyAttackedBy`) does not change what `ClearState()` does.

The base native performs two ordered phases:

1. **Active-state teardown:** First, the component attempts to clear its active AI-tree state. This phase is an exact
   no-op unless **all four** preconditions hold simultaneously:
   - `AIComponent.AI` (`IAIInterface`) is bound (both object and interface set);
   - `AIComponent.CurrentState` (the active `AITreeData` node) is non-null;
   - `CurrentState.Action` (its `ActionSequence`) is non-null; and
   - `AIComponent.AIDef` (`AIDefinition`) is non-null.

   Whenever any of those four preconditions is absent (including `CurrentState == None`, which holds whenever no AI-tree
   action is running, such as when `InitAI` never ran), active-state teardown does nothing. When all four hold, the
   component clears `AIComponent.CurrentState` to `None`, records/notifies exit for the previous state, and — only when
   `Owner` exists and is neither pending deletion (`bDeleteMe` / `bPendingDelete`) nor pending kill (`RF_PendingKill`) —
   clears any running state on the previous `ActionSequence` and stops it, forces a reset of the root tree node in
   `AIDef`, and cancels/releases the root node's AI resource (using deferred rather than immediate release).

2. **AI-definition resource release and pool return (only when `AIComponent.AIDef` is non-null):**
   - **Resource release across `AIDef.NodeList`:** For every `AITreeData` entry in `AIDef.NodeList` that carries a
     non-null `Resource` (`AIResource`), the component cancels any pending resource request for that node and then
     immediately releases any held resource for that node (skipping timed resource-reset behaviour). Both resource
     operations do nothing when `AI` is unbound, forward to the parent AI component when `AI` has a parent AI, and
     otherwise remove the node from the matching entry in `ResourceData`. Nodes with a null `Resource` are untouched.
   - **Returning `AIDef` to `TheAIFactory` and clearing `AIComponent.AIDef`:** After resource release, the component
     returns `AIComponent.AIDef` to `TheAIFactory` (the same global factory noted in
     [NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md](NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md) section 2.2) and finally
     clears `AIComponent.AIDef` to `None`. Returning a definition to the factory marks any matching entry in the
     factory's definition pool inactive, schedules the definition for pooled reuse when a world exists, and resets the
     per-node runtime fields across `AIDef.NodeList`: each node's `AI` interface link is cleared to `None`, any
     non-null `Action` is returned to the factory's action pool and cleared to `None`, and `NextTimedRun` and
     `NextTimedFail` are zeroed.

### 1.3 `WillowGame.WillowAIComponent.ClearState()` — shutdown-state gate and leader cleanup

`WillowAIComponent.ClearState()` runs base `AIComponent.ClearState()` (section 1.2) first, then gates leader cleanup
behind a shutdown-state check:

- **Shutdown-state gate (`l3_death_tail.rs:703`, UNVERIFIED inference):** Leader cleanup runs only when both an
  object-destruction flag on the component (inferred by fit to be `RF_BeginDestroyed`, **UNVERIFIED**) and the engine's
  garbage-collection / serialization re-entrancy guard (inferred from `StaticFindObject`, `StaticFindObjectFast`, and
  `CollectGarbage` checks, **UNVERIFIED**) are clear. Both flag identities are **UNVERIFIED** inferences from
  executable inspection. On the supported live UnrealScript call path (such as `WillowMind.Died()` calling
  `AIComponent.ClearState()`), neither destruction nor GC/serialization is active, so live script calls are expected to
  pass the gate and run the leader checks below; this assumption does **not** extend unconditionally to engine teardown
  or garbage-collection paths.
- **Target-leader and formation-leader checks (inside the gate):** Both checks resolve the topmost parent
  `WillowAIComponent` and compare the root component's leader link against **`this.AI`** (`AIComponent.AI`, such as the
  owning `WillowMind` — **not** `this`, the `AIComponent` object itself):
  - First, the component reads the root `TargetLeader`. If that `IAIInterface` link matches `this.AI`, it clears the
    root `TargetLeader` to `None` (pruning any dead existing leader first).
  - Second, the component reads the root `FormationLeader`, which first prunes a stored `FormationLeader` to `None` if
    its actor no longer exists. If the resulting `FormationLeader` matches `this.AI`, **executable inspection
    (UNVERIFIED in the running game)** shows the native clearing the root `TargetLeader` to `None` a second time rather
    than clearing `FormationLeader` (an apparent copy-paste quirk in the executable). Consequently, `FormationLeader`
    itself is only cleared during this step when its actor no longer exists.

### 1.4 Cross-checked reflected properties (cooked `GearboxFramework.upk` and `WillowGame.upk`)

Every property below is confirmed from the cooked packages via `tools/ghidra/class_layout.py`:

| Class / struct | Property | Kind |
|---|---|---|
| `GearboxFramework.AIComponent` | `AI` | `InterfaceProperty` (`IAIInterface`) |
| `GearboxFramework.AIComponent` | `bInitialized` | `BoolProperty` |
| `GearboxFramework.AIComponent` | `AIDef` | `ObjectProperty` (`AIDefinition`) |
| `GearboxFramework.AIComponent` | `CurrentState` | `StructProperty` (`Object.Pointer`) |
| `GearboxFramework.AIComponent` | `ResourceData` | `ArrayProperty` of `StructProperty` (`AIComponent.AIResourceData`) |
| `GearboxFramework.AIDefinition` | `NodeList` | `ArrayProperty` of `StructProperty` (`AIComponent.AITreeData`) |
| `GearboxFramework.AIComponent.AITreeData` | `AI` | `InterfaceProperty` (`IAIInterface`) |
| `GearboxFramework.AIComponent.AITreeData` | `Resource` | `ObjectProperty` (`AIResource`) |
| `GearboxFramework.AIComponent.AITreeData` | `NextTimedRun` | `FloatProperty` |
| `GearboxFramework.AIComponent.AITreeData` | `NextTimedFail` | `FloatProperty` |
| `GearboxFramework.AIComponent.AITreeData` | `Action` | `ObjectProperty` (`ActionSequence`) |
| `WillowGame.WillowAIComponent` | `TargetLeader` | `InterfaceProperty` (`IAIInterface`) |
| `WillowGame.WillowAIComponent` | `FormationLeader` | `InterfaceProperty` (`IAIInterface`) |

### 1.5 `ParityMode::Off` contract (`crates/ow-combat/src/l3_death_tail.rs`)

Replace both `NotRead` stops at lines 681 and 703 with the following **total, load-free, write-free-before-refusal**
preflight and write plan (Reference keeps the stub policy).

**Atomicity rule (complete all refusal checks before any write):** Evaluate every refusal condition across Steps 1, 2,
and 3 **before performing any mutation** on the component, `AIDef`, or root leader component. If any preflight check
refuses, return `NotYet` with zero writes.

1. **Remove the `CurrentTarget` and `Targets` refusals completely:** `ClearState` never reads or modifies
   `CurrentTarget`, `Targets`, `ScriptedTarget`, `TargetingDef`, `MyWillowMind`, or any `Holds` list.
2. **Step 1 preflight (`CurrentState`):**
   - Read `CurrentState`, `AI`, and `AIDef`.
   - If `CurrentState` is non-null/non-zero **and** `AI` is bound **and** `AIDef` is non-null: refuse with
     `NotYet { NotPorted }` ("AIComponent.ClearState: active CurrentState ActionSequence teardown requires the AI tree
     runtime layer").
   - Otherwise (including `CurrentState == None` — always true when `InitAI` has not started an action): Step 1 is a
     no-op.
3. **Step 2 preflight (`AIDef` — total across all residency, ownership, and field states):**
   - If `AIDef == None`: no-op.
   - If `AIDef != None`, handle both residency states explicitly:
     - **Resident `AIDef`:** inspect `AIDef.NodeList` (if `NodeList` cannot be read on a resident `AIDef`, refuse with
       `NotYet { NotRead }`):
       - **Resource release check:** if `AI` is bound and any node has a non-null `Resource`, check whether
         `ResourceData` is non-empty or a parent AI component exists; if either holds, refuse with
         `NotYet { NotPorted }` ("AIComponent.ClearState: active AIResource release"). When `ResourceData` is empty and
         no parent AI component exists, removing from an empty resource list is a no-op.
       - **`Action` pool-return check:** if any node has a non-null `Action`, **explicitly refuse** with
         `NotYet { NotPorted }` ("AIComponent.ClearState: non-null AITreeData.Action requires TheAIFactory action pool
         return"), because `TheAIFactory` action pooling is not ported in Off.
       - **`AIDef.Reset()` ownership and field check:** check whether every node in `NodeList` already has default
         runtime fields (`AI == None`, `Action == None`, `NextTimedRun == 0.0`, `NextTimedFail == 0.0`):
         - If all nodes are already default, `AIDef.Reset()` performs zero effective field changes — plan no `NodeList`
           writes (protecting any shared cooked definition) and plan clearing `AIComponent.AIDef = None`.
         - If any node has non-default `AI`, `NextTimedRun`, or `NextTimedFail` (with `Action == None` already checked
           above): require **positive evidence** that `AIDef` is a private per-component runtime instance (for example,
           a per-component runtime clone/outer-owned instance rather than a shared package archetype/template or default
           object). Only with positive evidence of private ownership may the write phase reset `AI = None`,
           `NextTimedRun = 0.0`, and `NextTimedFail = 0.0` on those nodes and clear `AIComponent.AIDef = None`.
         - On any resident shared definition, package archetype/template, or definition without positive evidence of
           private ownership that carries non-default node fields: **explicitly refuse** with `NotYet { NotPorted }`
           ("AIComponent.ClearState: resident shared or unverified-ownership AIDef has non-default NodeList fields").
     - **Unloaded `AIDef` handle (load-free guard — total over `CurrentState`, `bInitialized`, `ResourceData`, and parent AI):**
       - If `CurrentState` is non-null/non-zero (for example, when `AI` is unbound so Step 1 did not refuse):
         **explicitly refuse** with `NotYet { NotRead }` ("AIComponent.ClearState: unloaded AIDef with non-null
         CurrentState") and zero writes.
       - If `ResourceData` is non-empty: **explicitly refuse** with `NotYet { NotRead }` ("AIComponent.ClearState:
         unloaded AIDef with non-empty ResourceData") and zero writes.
       - If `bInitialized == true` (or a parent AI component exists with an unloaded `AIDef`): **explicitly refuse** with
         `NotYet { NotRead }` (load-free guard) and zero writes.
       - Otherwise (`bInitialized == false`, `CurrentState == None`, `ResourceData` is empty, and no parent AI component
         exists): plan clearing `AIComponent.AIDef = None` without loading the package definition.
4. **Step 3 preflight (`WillowAIComponent` leader cleanup — closes line 703):**
   - Applies to `WillowGame.WillowAIComponent` and its subclasses (`WillowAIBlackboardComponent`, `WillowAIDenComponent`,
     `WillowAIEncounterComponent`).
   - Shutdown-state gate: assumed clear in `ParityMode::Off` **only for the supported live UnrealScript call path**
     (both underlying flags are `UNVERIFIED` inferences; if Off is ever called during engine destruction or GC, that
     gate must be evaluated explicitly rather than assumed).
   - Parent traversal preflight: check whether `Owner` / component parent linkage reaches a parent `WillowAIComponent`
     using load-free, read-only checks. If parent traversal is required and not yet wired (or an intermediate/root
     component is unloaded/unreadable), refuse with `NotYet { NotRead }` here during preflight so that zero Step 2
     writes occur before refusal; otherwise resolve the resident root `WillowAIComponent`.
   - Leader-read and actor-liveness preflight (read-only, load-free, non-pruning): on the resolved root
     `WillowAIComponent`, read `root.TargetLeader` and `root.FormationLeader` directly without loading any object and
     without pruning either link yet.
     - If either leader field cannot be read (for example, an unloaded/short-slot root component or unreadable
       `TargetLeader`/`FormationLeader` property), refuse with `NotYet { NotRead }` with zero writes.
     - If `root.FormationLeader` is non-null, inspect its referenced actor's liveness (`bDeleteMe` / `bPendingDelete`)
       using read-only, load-free reads; if the leader reference or its actor liveness cannot be resolved without
       loading, refuse with `NotYet { NotRead }` with zero writes.
     - Compute the planned leader writes solely from those preflighted values:
       - `clear_target_on_target_match`: `this.AI.is_some()` and `root.TargetLeader == this.AI`.
       - `prune_formation_leader`: `root.FormationLeader` is non-null and its actor is dead/destroyed (`bDeleteMe` or
         `bPendingDelete`).
       - `effective_formation_leader`: `None` if `prune_formation_leader` is true, else `root.FormationLeader`.
       - `clear_target_on_formation_match`: `this.AI.is_some()` and `effective_formation_leader == this.AI`.
5. **Write phase (runs only after Steps 1–3 preflights all succeed):**
   - Execute any planned Step 2 writes: reset non-default `AI`/`NextTimedRun`/`NextTimedFail` fields on a proven-private
     resident `AIDef` (if planned) and clear `AIComponent.AIDef = None`.
   - For `WillowAIComponent` and its subclasses, apply the preflighted Step 3 writes in order:
     - If `clear_target_on_target_match` is true, write `root.TargetLeader = None`.
     - If `prune_formation_leader` is true, write `root.FormationLeader = None` (matching `GetFormationLeader()`'s
       dead-leader prune).
     - If `clear_target_on_formation_match` is true, write `root.TargetLeader = None` (matching the executable
       inspection result — **UNVERIFIED in the running game** — rather than clearing `root.FormationLeader`).

### 1.6 Addendum (2026-12-05, decision `2026-12-05-52`): `TheAIFactory` return/reset semantics, `Ice_Dynamic.upk` `AIDef_PrimalBeast*` census, and spawn-time `AIComponent.AIDef` ownership

**Status:** UNVERIFIED in game (static Ghidra 12.1.4 read-only inspection of `Borderlands2.exe`, UnrealScript
disassembly of `WillowGame.upk` / `GearboxFramework.upk`, and cooked package dumps of `Ice_Dynamic.upk`).

#### 1.6.1 Cooked `Ice_Dynamic.upk` `AIDef_PrimalBeastAdult` and `AIDef_PrimalBeastBaby`

Inspecting the cooked `WillowGame.WillowAIDefinition` exports in `Ice_Dynamic.upk` with `ow-package --object-dump`
establishes why binding a shared cooked `AIDefinition` asset onto `AIComponent.AIDef` trips section 1.5's non-null
`Action` guard:

| Cooked asset (`Ice_Dynamic.upk`) | `NodeList` entries | Non-null `Action` templates | Non-null `Resource` entries | Non-default `AI` / `NextTimedRun` / `NextTimedFail` |
|---|---|---|---|---|
| `GD_PrimalBeastAdult.Character.AIDef_PrimalBeastAdult` | 14 | 10 (cooked `ActionSequence` sub-exports) | 3 (2 `AIResource_Leap`, 1 `AIResource_Throw`) | 0 / 0 / 0 |
| `GD_PrimalBeastBaby.Character.AIDef_PrimalBeastBaby` | 7 | 5 (cooked `ActionSequence` sub-exports) | 0 | 0 / 0 / 0 |

Those `NodeList[*].Action` references are **shared cooked package archetype templates**, never per-AI runtime instances.

#### 1.6.2 Native `AIFactoryBase` pooling, `AIDefinition.Reset`, `ActionSequence.Reset`, and `InitAI`

Executable inspection of `GearboxFramework.AIFactoryBase` (`AIDefinitionRecords`, `ActionSequences`,
`TimeStampedRecordLifetime`), `AIDefinition.Reset`, `ActionSequence.Reset`, and `AIComponent.InitAI` establishes four
behavioural rules (**UNVERIFIED** in game):

- **Pool lookup and cloning (`AIFactoryBase.GetAIDef` and `AIFactoryBase.GetActionSequence`):** Given a cooked
  `Template`, both getters scan their pool array (`AIDefinitionRecords` or `ActionSequences`) backwards from the last
  entry. If a pooled entry's object archetype equals `Template`, it pops that entry from the pool and returns it; while
  scanning, any non-matching entry whose `TimeStamp` is strictly less than current world time is removed. On a pool
  miss, the factory constructs a fresh runtime clone of `Template`'s class outered to the factory's outer with
  `Template` as its archetype. `GetActionSequence` additionally writes `TheAIFactory` on the returned action.
- **Per-AI cloning in `AIComponent.InitAI`:** `InitAI` never stores the shared cooked template on `AIComponent.AIDef`.
  It fetches the template from `AI.GetAIDefinition()`, acquires a **private per-AI `AIDefinition` clone** through
  `TheAIFactory.GetAIDef(templateDef)` into `AIComponent.AIDef`, and for every node in `templateDef.NodeList` carrying
  a non-null `Action`, acquires a **private per-AI `ActionSequence` clone** through
  `TheAIFactory.GetActionSequence(templateAction)` and writes that clone in place into
  `AIComponent.AIDef.NodeList[i].Action`, leaving the cooked package archetype completely untouched.
- **Unconditional `AIFactoryBase.ReturnAIDef` and `AIDefinition.Reset`:** `ReturnAIDef` does **not** skip resetting
  an `AIDefinition` that is absent from `AIDefinitionRecords`. It scans `AIDefinitionRecords` and clears `InUse` to `0`
  on any matching record; whether or not a record matched, whenever a world exists it unconditionally appends a new
  inactive timestamped record (`TimeStamp = CurrentTime + TimeStampedRecordLifetime`, `TheObj = AIDef`, `InUse = 0`),
  then **unconditionally invokes `AIDefinition.Reset()`**, and zeroes the caller's reference (`AIComponent.AIDef =
  None`). `AIDefinition.Reset()` unconditionally walks every entry of `NodeList`: it clears `node.AI` to `None`, hands
  every non-null `node.Action` to `AIFactoryBase.ReturnActionSequence` (which zeroes `node.Action` to `None`), and
  zeroes `NextTimedRun` and `NextTimedFail`. *(Unresolved edge case — **UNVERIFIED** in game: because `ReturnAIDef`
  and `ReturnActionSequence` leave any pre-existing matching pool record in place while appending another inactive
  record, returning an object that already has a record in `AIDefinitionRecords` or `ActionSequences` could leave
  duplicate entries so a second `GetAIDef`/`GetActionSequence` pop could hand out the same object while it is still
  owned; the Off contract below treats duplicate-return of an already-pooled object as an explicit write-free
  `NotPorted` boundary until resolved before implementing pooled cloning.)*
- **Unconditional `AIFactoryBase.ReturnActionSequence` and `ActionSequence.Reset`:** `ReturnActionSequence` mirrors
  `ReturnAIDef` over `ActionSequences`: it clears `InUse` to `0` on any matching record, unconditionally appends a
  timestamped inactive record whenever a world exists, **unconditionally invokes `ActionSequence.Reset()`**, and zeroes
  the caller's reference (`node.Action = None`). `ActionSequence.Reset()` dispatches script event
  `ActionSequence.ScriptCleanUp()` (empty body on `GearboxFramework.ActionSequence`; the sole override across
  `GearboxFramework.upk` and `WillowGame.upk`, `WillowGame.Action_Patrol.ScriptCleanUp`, only invokes
  `Super.ScriptCleanUp()`, also an empty no-op), recursively returns any non-null `ParentSequence` and `ChildSequence`
  to `TheAIFactory.ActionSequences` (zeroing both pointers), invokes `ActionSequence.EndLatentAction()` (zeroing
  `StateFrame.LatentAction` and `LatentFloat`), clears `bInitialized`, `bDoWorkFinished`, and `bInAtomicSection`, and
  clears `AttachedRule`, `MyRuleEngine`, and `TheAIFactory` to `None`.

#### 1.6.3 Spawn-time `AIComponent.AIDef` state in the real engine

Both `Default__AIComponent` (`GearboxFramework.upk`) and `Default__WillowAIComponent` (`WillowGame.upk`) leave
`AIDef == None` and `bInitialized == false`. Disassembling `WillowMind.Possess`, `GearboxMind.Possess`,
`WillowMind.InitializeCharacterClass`, `WillowMind.ApplyCharacterClassDefaults`, and `WillowAIPawn.PostSpawn` confirms
that **none of them writes `AIComponent.AIDef`**. On a newly spawned `WillowAIPawn`, the shared cooked `AIDefinition`
asset resides solely on `AIClassDefinition.AIDef` (consulted by `WillowAIPawn.InitializeBehaviorProviders` and
`WillowAIPawn.PostSpawn` for `AIClass.AIDef.OnSpawned`), while **`AIComponent.AIDef` remains `None` until
`AIComponent.InitAI()` runs** on the first unthrottled AI tick and binds a private runtime clone from `TheAIFactory`.

Because `ReturnAIDef` and `AIDefinition.Reset` unconditionally clear every `NodeList[i].Action` to `None` and push the
object into `TheAIFactory`'s reuse pool, placing a shared cooked package `AIDefinition` onto `AIComponent.AIDef` would
corrupt the shared cooked asset on the first `ClearState()` call.

#### 1.6.4 `ParityMode::Off` contract (`adopt`, `ResetAI`, and `ClearState`)

- **Spawn / `adopt` invariant (`crates/ow-combat/src/hit.rs`):** `adopt` must **not** bind the shared cooked
  `AIClass.AIDef` package asset onto `AIComponent.AIDef`. Preloading `AIClass.AIDef` for residency (needed by
  `InitializeBehaviorProviders`, `PostSpawn`, and `hit.rs`'s `AIClass.AIDef` check) is safe only while
  `AIComponent.AIDef` remains `None` (matching `Default__WillowAIComponent` and `WillowMind.Possess` prior to
  `InitAI`). Under `AIComponent.AIDef == None`, `WillowGameInfo.ResetAI` (`crates/ow-combat/src/reset_ai.rs`) already
  heals health/shields/status and skips `AIDef.OnReset` cleanly, and `AIComponent.ClearState` takes its exact no-op
  Step 2 path with zero `NotPorted` refusals. Any harness or future `InitAI` implementation that populates
  `AIComponent.AIDef` must bind a **private per-AI runtime clone** (with per-AI cloned actions), never the shared
  cooked package asset.
- **`AIComponent.ClearState` guard on shared vs private `AIDef` (`crates/ow-combat/src/l3_death_tail.rs`, follow-up
  work in PR `#906` — `origin/main` still returns `NotRead` for every non-null `AIDef` without inspecting
  `NodeList`):**
  - In follow-up work (PR `#906` and future pooled-cloning lanes), keep the strict write-free `NotPorted` refusal for
    any shared cooked package `AIDefinition` (or unverified-ownership definition) carrying non-null `NodeList[*].Action`
    or non-default node fields, protecting shared cooked archetypes from destructive reset.
  - On a **proven-private per-component runtime `AIDef` clone** whose `NodeList` carries non-null `Action` entries, keep
    `NotPorted` until `TheAIFactory` pooling is wired in Off. Before implementing pooled cloning, resolve or preserve
    the **duplicate-return ownership boundary** (`UNVERIFIED` in game): if a returned `AIDef` or `ActionSequence`
    already has a record in `AIDefinitionRecords` / `ActionSequences`, refuse write-free with typed `NotPorted` rather
    than appending a duplicate pool record that a later `GetAIDef`/`GetActionSequence` pop could hand out while still
    owned. Once `TheAIFactory` pooling is wired, preflight write-free and load-free (checking residency only on
    dereferenced objects) across `AIDef.NodeList`, every non-null `node.Action` and recursively its `ParentSequence` /
    `ChildSequence` (with a cycle guard), `TheAIFactory` (`AIDefinitionRecords`, `ActionSequences`,
    `TimeStampedRecordLifetime`), and any `ScriptCleanUp` override before the first write; then commit resource release,
    `ReturnAIDef`, `AIDefinition.Reset`, `ReturnActionSequence`, `ActionSequence.Reset` (dispatching `ScriptCleanUp()`,
    returning `ParentSequence` and `ChildSequence`, calling `EndLatentAction()`, clearing
    `bInitialized`/`bDoWorkFinished`/`bInAtomicSection`, `AttachedRule`, `MyRuleEngine`, and `TheAIFactory`, and zeroing
    `node.Action`), and `AIComponent.AIDef = None`. If a non-stock `ScriptCleanUp` override refuses after an earlier
    write has committed, surface the refusal with `after_partial_writes`.

---

## 2. `WillowGame.WillowPawn.IsSplitScreen()`

**Status:** UNVERIFIED in game.

### 2.1 Subclass census and native behaviour

`native function bool IsSplitScreen()` is declared on `WillowGame.WillowPawn` (zero parameters, returns `bool`).

Across all **5** `WillowPawn` subclasses in the nine cooked packages:
- `WillowGame.WillowPawn`
- `WillowGame.WillowPlayerPawn`
- `WillowGame.WillowAIPawn`
- `WillowGame.WillowAICranePawn`
- `WillowGame.DeployableTurretActor`

all 5 share **one single native virtual implementation**. That implementation does not read `this` at all; it performs
the **exact same single check** as `Engine.IsSplitScreen()` ([NATIVE_IS_SPLIT_SCREEN.md](NATIVE_IS_SPLIT_SCREEN.md)):
it returns `true` when the global engine object's `GamePlayers` array has more than one entry (`GamePlayers.len() > 1`),
and `false` otherwise. It writes nothing, calls nothing, and loads nothing.

### 2.2 `ParityMode::Off` contract

Bind `WillowPawn.IsSplitScreen()` (exact signature `WillowPawn.IsSplitScreen()`) in `ParityMode::Off` to return
**`false`** (matching `Engine.IsSplitScreen()` in [NATIVE_IS_SPLIT_SCREEN.md](NATIVE_IS_SPLIT_SCREEN.md) section 3:
the port has a single local player, zero preflight, zero writes, zero loads). Reference keeps the stub policy.

---

## 3. Synthetic test plan (for the implementers)

All tests use synthetic packages and objects only (no game-derived data).

1. **`AIComponent.ClearState` / `WillowAIComponent.ClearState`:**
   - Non-null `CurrentTarget` and non-empty `Targets` with `CurrentState == None` and `AIDef == None`: returns `None`
     with zero refusals and leaves `CurrentTarget` and `Targets` untouched.
   - `CurrentState == None` with non-null `AIDef` (uninitialized `NodeList`, all `AI`/`Action` null and timers zero,
     empty `ResourceData`): clears `AIComponent.AIDef = None` with zero refusal and leaves `AIDef.NodeList` untouched.
   - `CurrentState == None` with non-null resident `AIDef` whose `NodeList` has non-default `AI`/timers (with
     `Action == None` and empty `ResourceData`): on a proven-private `AIDef` instance, resets `AI = None`,
     `NextTimedRun = 0.0`, `NextTimedFail = 0.0`, and clears `AIComponent.AIDef = None`; on a resident shared or
     unverified-ownership `AIDef`, refuses with `NotPorted` and performs zero writes.
   - `CurrentState == None` with non-null resident `AIDef` whose `NodeList` has a non-null `Action`: refuses with
     `NotPorted` (unported `TheAIFactory` action pool return) with zero writes.
   - `CurrentState == None` with unloaded `AIDef` handle, `bInitialized == false`, empty `ResourceData`, and no parent
     AI component: clears `AIComponent.AIDef = None` without loading; refuses with `NotRead` (and zero writes) when
     `ResourceData` is non-empty, `bInitialized == true`, or a parent AI component exists.
   - Unbound `AI` with non-null `CurrentState` and unloaded `AIDef` handle (even with `bInitialized == false`, empty
     `ResourceData`, and no parent AI component): Step 1 passes, and Step 2 explicitly refuses with `NotRead` and zero
     writes.
   - Non-null `CurrentState` with bound `AI` and non-null `AIDef`: refuses with `NotPorted` before any write.
   - **Step 3 leader-read preflight atomicity (standalone regression):** on a `WillowAIComponent` fixture where Steps 1
     and 2 pass — including a proven-private resident `AIDef` carrying non-default `NodeList` fields (`AI`,
     `NextTimedRun`, `NextTimedFail`, with `Action == None` and empty `ResourceData`) that Step 2 would otherwise reset
     and clear — force a required root leader read to fail (an unreadable/unloaded root `TargetLeader` or
     `FormationLeader` field, an unloaded `FormationLeader` whose actor liveness cannot be resolved without loading, or
     unwired parent `WillowAIComponent` traversal), and assert `NotRead` with **zero writes** to `AIComponent.AIDef`,
     `AIComponent.AI`, `AIDef.NodeList`, `TargetLeader`, or `FormationLeader`.
   - `WillowAIComponent` with `TargetLeader == this.AI`: clears `TargetLeader = None` (shutdown-state gate assumed clear
     on the supported live script call path, `UNVERIFIED` inference).
   - `WillowAIComponent` with `FormationLeader == this.AI` and `TargetLeader == other`: clears `TargetLeader = None`
     and leaves `FormationLeader` unchanged (from executable inspection, UNVERIFIED in the running game); when
     `FormationLeader`'s actor has `bDeleteMe = true`, `FormationLeader` is cleared to `None`.
   - **Spawn-time `AIDef` ownership and `TheAIFactory` return/reset (`2026-12-05-52`):**
     - Newly adopted `WillowAIPawn` whose `AIClass.AIDef` is resident and carries cooked `NodeList[*].Action` templates
       keeps `AIComponent.AIDef == None`, allowing both `WillowGameInfo.ResetAI` (heals, skips `AIDef.OnReset`) and
       `WillowAIComponent.ClearState` (no-op Step 2) to succeed cleanly without mutating the cooked `AIClass.AIDef`.
     - Shared cooked archetype `AIDef` bound onto `AIComponent.AIDef` with non-null `NodeList[*].Action` refuses
       write-free `NotPorted` leaving all cooked `Action` entries intact.
     - Once `TheAIFactory` pooling is wired in Off: returning a proven-private runtime `AIDef` clone with cloned
       `Action` entries (and optional `ParentSequence`/`ChildSequence`) runs `ScriptCleanUp()`, returns actions to
       `ActionSequences` (zeroing `node.Action`, `ParentSequence`, `ChildSequence`, `AttachedRule`, `MyRuleEngine`,
       `TheAIFactory`, latent state, and low three flags), zeroes `node.AI`/`NextTimedRun`/`NextTimedFail`, appends
       the inactive timestamped `AIDefinitionRecords` entry, and clears `AIComponent.AIDef = None`; a non-stock
       `ScriptCleanUp` refusal after earlier writes carries `after_partial_writes`.
2. **`WillowPawn.IsSplitScreen()`:**
   - Calling `IsSplitScreen()` on a `WillowPawn`, `WillowPlayerPawn`, or `WillowAIPawn` in `ParityMode::Off` returns
     `Value::Bool(false)` with zero writes and zero loads; Reference keeps the stub policy.

---

## 4. Live checks that would confirm the rules (`bl-sdk`, none run)

No real-game session was granted or run. The rules above stay **UNVERIFIED** until confirmed live:

1. Hook `WillowAIComponent.ClearState` (pre and post) when a baby skag or bullymong dies: confirm `AIComponent.AIDef`
   is `None` immediately after `WillowMind.Possess` before the first AI tick, becomes a non-archetype runtime clone
   (distinct from `AIClass.AIDef`) after `InitAI`, transitions to `None` on `ClearState` while `AIClass.AIDef.NodeList`
   keeps its cooked `Action` entries intact, and leaves `CurrentTarget` / `Targets` unchanged by `ClearState` itself.
2. On a `WillowAIComponent` whose `TargetLeader` equals its own `AI` (`WillowMind`), call `ClearState()` and confirm
   `TargetLeader` clears to `None`; repeat with `FormationLeader == AI` and a distinct `TargetLeader` to confirm the
   `SetTargetLeader` copy-paste quirk in-game.
3. In single-player, call `WillowPlayerPawn.IsSplitScreen()` and confirm it returns `false` (and `true` with a second
   local player in split-screen).
