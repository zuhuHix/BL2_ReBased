# `AIComponent.ClearState`, `WillowAIComponent.ClearState`, and `WillowPawn.IsSplitScreen` (2026-12-05)

AI-assisted (Antigravity). Analyst lane `ANALYST-AI-CLEAR-STATE`, placeholder decision
`docs/decisions/2026-12/2026-12-05-NNN-native-ai-clear-state.md`. Clean-room analyst only: no runtime code is edited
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

### 1.2 Base `GearboxFramework.AIComponent.ClearState()` — exact order of operations

**Crucial negative finding:** `AIComponent.ClearState()` does **not** read or modify `CurrentTarget`, `Targets`,
`ScriptedTarget`, `TargetingDef`, `Holds`, `TargetHolds`, `MovementHolds`, `DemigodHolds`, `GodHolds`, `DialogHolds`,
`HeadLookHolds`, `PhaseLockHolds`, or `MyWillowMind`. Having a non-null `CurrentTarget` or a non-empty `Targets` list
(for example after `NotifyAttackedBy`) does not change what `ClearState()` does.

The base native performs exactly two steps in order:

1. **Step 1 — Clear active state (`ClearCurrentState(bForce = true)`):**
   - Entry guard: runs **only** when **all four** hold:
     1. `AIComponent.AI` (`IAIInterface` interface property) has both object and interface pointer set;
     2. `AIComponent.CurrentState` (pointer to an active `AITreeData` node) is non-null;
     3. `CurrentState.Action` (an `ActionSequence` object) is non-null;
     4. `AIComponent.AIDef` (`AIDefinition` object) is non-null.
   - **When any of the four is absent (including `CurrentState == None`, which holds whenever no AI tree action is
     running, such as when `InitAI` did not run): Step 1 is an exact no-op.**
   - When all four hold:
     1. Clears `AIComponent.CurrentState = None`.
     2. Logs/notifies state exit on the previous `CurrentState`.
     3. Checks `Owner != None` and that `Owner` is neither pending-delete (`bDeleteMe` / `bPendingDelete`) nor flagged
        `RF_PendingKill`. Only when `Owner` is still alive:
        - Clears an active sub-flag on `CurrentState.Action` (if its running bit is set) and stops/aborts the
          `ActionSequence`;
        - Resets the root node `AIDef.NodeList[0]` with `bForce = true`;
        - Releases the root node's resource (`ReleaseResource(NodeList[0], NodeList[0].Resource, bCancel = true,
          bImmediate = false)`).

2. **Step 2 — Release AI-tree resources and return `AIDef` to `TheAIFactory` (only when `AIComponent.AIDef != None`):**
   - **2a. Node resource release loop:** iterates `i = 0 .. AIDef.NodeList.len() - 1` (each entry is an
     `AIComponent.AITreeData` struct):
     - If `NodeList[i].Resource` (an `AIResource` object) is **null**, nothing happens for this node.
     - If `NodeList[i].Resource` is **non-null**:
       1. Calls `UnrequestResource(NodeList[i], Resource, bCancel = false)`: returns immediately if `AI` is unbound;
          if `AI.GetParentAI()` returns a parent AI component, forwards to the parent; otherwise looks up `Resource` in
          `ResourceData` and removes this node from its pending requests.
       2. Calls `ReleaseResource(NodeList[i], Resource, bCancel = false, bImmediate = true)`: returns immediately if
          `AI` is unbound; if `AI.GetParentAI()` returns a parent AI component, forwards to the parent; otherwise looks
          up `Resource` in `ResourceData` and immediately releases this node from its holders (because `bImmediate` is
          true, the timed resource-reset branch is skipped).
   - **2b. Return `AIDef` to `TheAIFactory` and clear `AIComponent.AIDef`:**
     - Fetches `GetGearboxEngineGlobals().TheAIFactory` (the same global factory documented in
       [NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md](NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md) section 2.2) and
       releases `AIComponent.AIDef` into its `AIDef` pool:
       1. Scans the factory's `AIDef` pool array for an entry matching `AIDef`; if found, marks that entry inactive.
       2. If the world exists, schedules the object for pooled reuse on the factory's pool list.
       3. Invokes `AIDef.Reset()`: iterates `i = 0 .. AIDef.NodeList.len() - 1` and for each `AITreeData` node:
          - Clears `NodeList[i].AI` (`IAIInterface`) to `None`;
          - If `NodeList[i].Action` (`ActionSequence`) is non-null, returns it to `TheAIFactory`'s action pool and
            clears `NodeList[i].Action = None`;
          - Sets `NodeList[i].NextTimedRun = 0.0` and `NodeList[i].NextTimedFail = 0.0`.
       4. **Writes `AIComponent.AIDef = None`.**

### 1.3 `WillowGame.WillowAIComponent.ClearState()` — shutdown-state gate and leader cleanup

`WillowAIComponent.ClearState()` performs, in order:

1. **Calls base `AIComponent.ClearState()`** (section 1.2).
2. **Shutdown-state gate (`l3_death_tail.rs:703`):** the leader cleanup runs **only** when **both** of the following
   are false:
   - The component carries a low-word `UObject` destroy flag (`RF_BeginDestroyed`, by fit — set only when `UObject`
     begins C++ destruction, never set on a live script-callable component); **and**
   - The engine's garbage-collection / object-serialization re-entrancy guard global (confirmed from `StaticFindObject`,
     `StaticFindObjectFast`, and `CollectGarbage` checks) is set (always `false` during normal script execution).
   - **Consequence for script calls:** on every live UnrealScript call (including `WillowMind.Died()` ->
     `AIComponent.ClearState()`), **both shutdown flags are false**, so the gate always passes and the leader check
     below always runs.
3. **Leader self-clear checks (inside the gate):**
   - **Target leader check:** calls `GetTargetLeader()` (which climbs to the topmost parent `WillowAIComponent` via
     `GetParentComponent()` and reads `TargetLeader` as an `IAIInterface` pair). Compares that `IAIInterface` pair
     against **`this.AI`** (`AIComponent.AI`, e.g., the owning `WillowMind` — **not** `this`, the `AIComponent`!).
     - If `GetTargetLeader() == this.AI`: calls `SetTargetLeader(None, false)` (which climbs to the root
       `WillowAIComponent`, drops a dead existing leader if any, and clears `TargetLeader = None` because the new leader
       is `None`).
   - **Formation leader check:** calls `GetFormationLeader()` (which climbs to the topmost parent `WillowAIComponent`,
     drops a stored `FormationLeader` whose actor no longer exists by clearing `FormationLeader = None`, and returns
     `FormationLeader` as an `IAIInterface` pair). Compares that `IAIInterface` pair against **`this.AI`**.
     - **Verified native quirk:** in `Borderlands2.exe`, when `GetFormationLeader() == this.AI`, the native calls
       **`SetTargetLeader(None, false)` a second time** rather than `SetFormationLeader(None, false)` (likely a
       copy-paste in the original C++). `FormationLeader` itself is therefore only cleared here if
       `GetFormationLeader()` found that its stored leader's actor no longer existed.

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

Replace both `NotRead` stops at lines 681 and 703 with the following load-free preflight and write plan (Reference
keeps the stub policy):

1. **Remove the `CurrentTarget` and `Targets` refusals completely:** `ClearState` never reads or modifies
   `CurrentTarget`, `Targets`, `ScriptedTarget`, `TargetingDef`, or any `Holds` list.
2. **Step 1 (`CurrentState`):**
   - Read `CurrentState`, `AI`, and `AIDef`.
   - If `CurrentState` is non-null/non-zero **and** `AI` is bound **and** `AIDef` is non-null: refuse with
     `NotYet { NotPorted }` ("AIComponent.ClearState: active CurrentState ActionSequence teardown requires the AI tree
     runtime layer").
   - Otherwise (including `CurrentState == None` — always true when `InitAI` has not started an action): Step 1 is a
     no-op.
3. **Step 2 (`AIDef`):**
   - If `AIDef == None`: no-op.
   - If `AIDef != None`:
     - **Resident `AIDef`:** inspect `AIDef.NodeList` (if declared):
       - If `AI` is bound and any `NodeList[i].Resource != None` and `ResourceData` is non-empty (or a parent AI
         component exists): refuse with `NotYet { NotPorted }` ("AIComponent.ClearState: active AIResource release").
         When `ResourceData` is empty and no parent AI component exists, removing from an empty resource list is a
         no-op!
       - For `AIDef.Reset()`: if every `NodeList[i]` already has `AI == None`, `Action == None`, `NextTimedRun == 0.0`,
         and `NextTimedFail == 0.0` (e.g., an uninitialized or shared cooked `AIDefinition` where `InitAI` never ran),
         `AIDef.Reset()` performs zero effective changes — skip mutating `AIDef.NodeList` (protecting any shared
         cooked template) and simply write **`AIComponent.AIDef = None`**!
       - If any `NodeList[i]` has runtime state (`AI != None`, `Action != None`, `NextTimedRun != 0.0`, or
         `NextTimedFail != 0.0`) on a per-component instance (not a shared template), reset those four fields on each
         node (`AI = None`, `Action = None`, `NextTimedRun = 0.0`, `NextTimedFail = 0.0`) and write
         `AIComponent.AIDef = None`.
     - **Unloaded `AIDef` handle (load-free guard):**
       - If `bInitialized == false` and `CurrentState == None` and `ResourceData` is empty (a harness-assigned cooked
         `AIDefinition` handle whose AI tree was never instantiated by `InitAI`, so no runtime `NodeList` state or
         resource holds can exist): write **`AIComponent.AIDef = None`** without loading the package definition.
       - If `bInitialized == true` with an unloaded `AIDef` handle: keep `NotYet { NotRead }` (load-free guard).
4. **Step 3 (`WillowAIComponent` leader cleanup — closes line 703):**
   - Applies to `WillowGame.WillowAIComponent` and its subclasses (`WillowAIBlackboardComponent`, `WillowAIDenComponent`,
     `WillowAIEncounterComponent`).
   - Shutdown-state gate: always passes for live script calls in `ParityMode::Off` (neither `RF_BeginDestroyed` nor
     garbage collection / serialization is active during script execution).
   - If `GetParentComponent()` would yield a parent `WillowAIComponent` (only possible when `Owner` is linked into a
     den/encounter parent AI hierarchy — check `Owner`/parent if present; if a parent Willow AI component is present,
     climb to the root, or refuse with `NotYet { NotRead }` if parent traversal is not yet wired):
   - Compare root `TargetLeader` against `this.AI` (both as `Option<ObjRef>`): if `this.AI.is_some()` and
     `root.TargetLeader == this.AI`, write `root.TargetLeader = None`.
   - Check root `FormationLeader`: if set and its actor is dead/destroyed (`bDeleteMe` or `bPendingDelete`), clear
     `root.FormationLeader = None` (matching `GetFormationLeader()`'s dead-leader prune). If `this.AI.is_some()` and
     the resulting `root.FormationLeader == this.AI`, follow the native executable's exact call: clear
     `root.TargetLeader = None` (not `root.FormationLeader`).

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
   - `CurrentState == None` with non-null `AIDef` whose `NodeList` has active `AI`/`Action`/timers (and empty
     `ResourceData`): resets `NodeList[i].AI = None`, `Action = None`, `NextTimedRun = 0.0`, `NextTimedFail = 0.0`, and
     clears `AIComponent.AIDef = None`.
   - `CurrentState == None` with unloaded `AIDef` handle and `bInitialized == false`: clears `AIComponent.AIDef = None`
     without loading; with `bInitialized == true`: refuses with `NotRead`.
   - Non-null `CurrentState` with bound `AI` and non-null `AIDef`: refuses with `NotPorted` before any write.
   - `WillowAIComponent` with `TargetLeader == this.AI`: clears `TargetLeader = None` (shutdown-state gate passes on
     live script calls).
   - `WillowAIComponent` with `FormationLeader == this.AI` and `TargetLeader == other`: clears `TargetLeader = None`
     and leaves `FormationLeader` unchanged (reproducing the verified native quirk); when `FormationLeader`'s actor has
     `bDeleteMe = true`, `FormationLeader` is cleared to `None`.
2. **`WillowPawn.IsSplitScreen()`:**
   - Calling `IsSplitScreen()` on a `WillowPawn`, `WillowPlayerPawn`, or `WillowAIPawn` in `ParityMode::Off` returns
     `Value::Bool(false)` with zero writes and zero loads; Reference keeps the stub policy.

---

## 4. Live checks that would confirm the rules (`bl-sdk`, none run)

No real-game session was granted or run. The rules above stay **UNVERIFIED** until confirmed live:

1. Hook `WillowAIComponent.ClearState` (pre and post) when a baby skag dies: confirm `AIDef` transitions from non-null
   to `None`, `CurrentState` becomes `None`, and `CurrentTarget` / `Targets` are unchanged by `ClearState` itself.
2. On a `WillowAIComponent` whose `TargetLeader` equals its own `AI` (`WillowMind`), call `ClearState()` and confirm
   `TargetLeader` clears to `None`; repeat with `FormationLeader == AI` and a distinct `TargetLeader` to confirm the
   `SetTargetLeader` copy-paste quirk in-game.
3. In single-player, call `WillowPlayerPawn.IsSplitScreen()` and confirm it returns `false` (and `true` with a second
   local player in split-screen).
