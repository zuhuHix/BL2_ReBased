# Native AI holds, action-sequence lifecycle, scripted movement, and pool/perch closures (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon), analyst lane ANALYST-AI-HOLDS-AND-SCRIPTED-MOVEMENT (decision
`docs/decisions/2026-12/2026-12-04-35-record-ai-holds-and-scripted-movement.md`). Docs only: a separate lane
implements these rules in Rust from this note alone (clean room).

**Sources:**
- local read-only Ghidra 12.1.4 readings of `Borderlands2.exe` under the machine lock (`tools/ue_lock.ps1`,
  `tools/ghidra/run.ps1 -ReadOnly`, and class-registration constructor checks under ignored
  `local/analysis/ai_holds/`);
- installed script bytecode via `research/script_disasm.py` (`WillowActionSequencePawn.Init`,
  `WillowPawn.SetLookAtTarget`, `WillowAIPawn.OnNewPrimaryUser`);
- cooked package class hierarchies and field names via `tools/ghidra/class_layout.py` (using a map property sizing
  fit for `WillowMind`, as in `NATIVE_AI_MOVEMENT.md`).

No bl-sdk session was granted and no live game run was performed. Raw analysis output stays under ignored
`local/analysis/ai_holds/`. Every rule below is written in our own words with no decompiler output, reconstructed
code, addresses, layout details, or listing structure. **Every rule here is UNVERIFIED in the running game.** Any field
identified through a shifted class layout or map-property size fit is marked **UNVERIFIED (fitted)**.

## Summary of closed gaps

| Area | Native / rule | Earlier `NotRead` | Confidence | Status |
|---|---|---|---|---|
| `ow-ai` `actions.rs` | `WillowAIComponent.Hold` / `Release` / `OnHold` and `WillowAIPawn.GetParent` | `WILLOW_BASE_KIND`, `NATIVE_AI_HOLDS.md` | high | UNVERIFIED |
| `ow-ai` `actions.rs` | `AIComponent` / `WillowAIComponent` / `WillowAIDenComponent` `InitAI`, `GearboxMind` / `WillowMind` `InitSequence` | `AIDef` binding, `bInitialized`, `AI` / `MyWillow*`, per-AI copies | high | UNVERIFIED |
| `ow-ai` `actions.rs` | `AIComponent` `StopState` default-state call and atomic clear | `Stop` rest-state refusal (`NATIVE_AI_AWARENESS.md`) | high | UNVERIFIED |
| `ow-ai` `actions.rs` | Periodic state update "locked" guard | `bInAtomicSection` "running" flag (`NATIVE_AI_ACTION_SEQUENCE.md`) | high | UNVERIFIED |
| `ow-ai` `actions.rs` | `ActionSequence.IsActionReadyToFinish` across all native subclasses | `WillowActionSequencePawn` override + state-frame field correction | high | UNVERIFIED |
| `ow-ai` `actions.rs` | `AIComponent.ActivateEvent` running-action first delivery and per-AI list | `NATIVE_SLICE_OFF_STOPS.md` open items | high | UNVERIFIED |
| `ow-ai` `movement.rs` | `WaitForPawnToTurn` pawn direction (`WillowPawn.GetAimDirection`) | `NATIVE_AI_MOVEMENT.md` open question 3 | high | UNVERIFIED |
| `ow-ai` `movement.rs` | `WaitForPawnToStop` missing-pawn guard | `movement.rs` missing `MyGearboxPawn` guard | high | UNVERIFIED |
| `ow-ai` `movement.rs` | Tree-action state step vs rule-engine step and `ParentSequence` notice | `NATIVE_AI_MOVEMENT.md` open questions 1 and 7 | high | UNVERIFIED |
| `ow-ai` `movement.rs` | `WillowMind.IsInScriptedMovement` `FollowActor` clearing rule | `NATIVE_AI_MOVEMENT.md` open question 5 | high | UNVERIFIED |
| `ow-ai` `movement.rs` | `WillowMind.GetPopOpDen`, `ShouldLookAtPlayer`, `CheckForPerch` | `NATIVE_AI_MOVEMENT.md` open questions 4 and 6, `GetPopOpDen` lookup | high | UNVERIFIED |
| `ow-combat` `pools.rs` | `ApplyCharacterClassStartingValues` duplicate resource & non-authority manager | `NATIVE_CLASS_STARTING_VALUES.md` duplicate & open question 3 | high | UNVERIFIED |
| `ow-combat` `pools.rs` | `WillowAIPawn.DropCombatPerch` D2 descendants & D3 body | `NATIVE_DROP_COMBAT_PERCH.md` D2 and D3 | high | UNVERIFIED |
| `ow-combat` `pools.rs` | `WillowPawn.IsStaggered` / `WillowAIPawn.IsStaggered` S2 descendants | `NATIVE_IS_STAGGERED.md` S2 (`WillowPlayerPawn`, crane, turret) | high | UNVERIFIED |

---

## 1. AI holds and action-sequence lifecycle (`crates/ow-ai/src/awareness/actions.rs`)

### 1.1 `WillowAIComponent.Hold`, `Release`, and `OnHold`

In the cooked packages, `WillowAIComponent` re-declares native `Hold(HoldName, Tag)`, `Release(HoldName, Tag)`, and
`OnHold()`, and its native subclasses `WillowAIDenComponent` and `WillowAIBlackboardComponent` inherit the exact same
implementations (`WillowAIEncounterComponent` is script-only).

- **`WillowAIComponent.OnHold()`:**
  1. Casts the component's `Owner` to `WillowMind`.
  2. When that mind exists, its `MyWillowPawn` (**UNVERIFIED (fitted)**) exists, and that pawn's `Actor.bHardAttach`
     flag is set:
     - asks the pawn for its parent via `WillowAIPawn.GetParent()` (below) and casts the result to `WillowAIPawn`;
     - when that parent AI pawn exists, its `MyWillowMind` (**UNVERIFIED (fitted)**) exists, and that mind's
       `AIComponent` (**UNVERIFIED (fitted)**) exists: calls `OnHold()` virtually on the parent's `AIComponent`
       (so hard-attached hierarchies chain recursively);
     - if the parent's `OnHold()` returns true, returns **true** immediately.
  3. Otherwise falls back to the base `AIComponent.OnHold()` rule: returns true iff `Holds` is non-empty.

- **`WillowAIPawn.GetParent()` and `WillowPawn.GetParent()`** (used by `WillowAIComponent.OnHold` above):
  1. On `WillowAIPawn`: if `SpawnParent` (**UNVERIFIED (fitted)**) is set, returns `SpawnParent`.
  2. Otherwise, if `BodyClass` is set, `BodyClass.bOnlyDisplayParentInfoWhileAttached` is set, `Base` is set, and
     `Base` is a `WillowPawn`, returns `Base`.
  3. Otherwise falls back to `WillowPawn.GetParent()`: if `DrivenVehicle` is set and both of the vehicle's live-driver
     presence checks pass (vehicle active and driver controller valid), returns `DrivenVehicle`; else returns `Owner`
     cast to `WillowPawn` (or `None`).

- **`WillowAIComponent.Hold(HoldName, Tag)`:**
  1. Runs the base `AIComponent.Hold(HoldName, Tag)` rule first (no-op if `Tag` is `None` or the `(HoldName, Tag)` pair
     is already in `Holds`; otherwise appends `(HoldName, Tag)` to `Holds`).
  2. Calls `OnHold()` virtually on this component.
  3. If `OnHold()` is **true**, casts `Owner` to `WillowMind`; if that mind and its `MyWillowPawn` (**UNVERIFIED
     (fitted)**) both exist, raises the script event `SetLookAtTarget(None, (0, 0, 0))` on `MyWillowPawn`.
  4. Note: step 2 runs even when step 1 made no change (for example, `Tag == None` or a duplicate hold while already
     on hold, or while held through a hard-attached parent).

- **`WillowAIComponent.Release(HoldName, Tag)`:**
  1. Runs the base `AIComponent.Release(HoldName, Tag)` rule first (no-op if `Tag` is `None` or the pair is absent;
     otherwise removes the matching entry from `Holds`).
  2. Calls `OnHold()` virtually on this component.
  3. If `OnHold()` is **false**, casts `Owner` to `WillowMind`; if that mind and its `MyWillowPawn` (**UNVERIFIED
     (fitted)**) both exist, reads the component's current target via `GetTarget()` (`CurrentTarget`) and raises the
     script event `SetLookAtTarget(CurrentTarget, (0, 0, 0))` on `MyWillowPawn`.
  4. `WillowPawn.SetLookAtTarget` is pure two-line UnrealScript (`LookAtTarget = NewTarget; LookAtOffset = NewOffset`)
     with no native presentation calls, so Off can invoke it directly through the VM without a presentation no-op.

### 1.2 AI initialization (`InitAI`, `InitSequence`), per-AI `AIDef` cloning, and `Tick` order

- **Who calls `InitAI` and what `AIComponent.Tick(DeltaTime)` does:**
  1. On `WillowAIComponent`, `Tick(DeltaTime)` first checks whether the component is currently throttled
     (`IsAIThrottled`); if not throttled, stamps `LastTickTime` (**UNVERIFIED (fitted)**) to current world time,
     runs base `AIComponent.Tick(DeltaTime)`, then runs combat-zone and throttle bookkeeping.
  2. Base `AIComponent.Tick(DeltaTime)`:
     - ensures `AI` is bound: if `AI` is unset and `Owner` is set, queries `Owner` for `IAIInterface` and stores both
       object and interface into `AI`;
     - returns immediately if `AI` is unset or `AI.CanTickAI()` is false;
     - if `AIComponent.bInitialized` is clear, calls `InitAI()` virtually;
     - checks `OnHold()` virtually:
       - **if on hold:** if `CurrentState` is set, stops the running state with **`bFailed = true`** (correction to
         `actions.rs`, which previously passed `false`) and returns;
       - **if not on hold:**
         1. runs target update (`bForce = false`);
         2. runs the running action's per-tick update (`UpdateState(DeltaTime)`, section 2.3): raises script event
            `Update()` on `CurrentState.Action`, then if `CurrentState` and `CurrentState.Action` are still set, steps
            `CurrentState.Action`'s state code with raw `DeltaTime`;
         3. runs the periodic state update (`bForce = false`).

- **`WillowAIComponent.InitAI()` and `WillowAIDenComponent.InitAI()`:**
  - `WillowAIComponent.InitAI()` requires `AI` bound, `Owner` set, `Owner.WorldInfo` set, and `WorldInfo.Game` to be
    a `WillowGameInfo`. If any is missing, it returns early **without** calling base `AIComponent.InitAI()` (leaving
    `bInitialized` false and `AIDef` unset).
  - Otherwise it asks `WillowGameInfo.GetAIBlackboard(AI.GetAllegiance())` for the shared allegiance blackboard (stored
    in `MyBlackboard`), stores `Owner` cast to `WillowMind` in `MyWillowMind`, and calls base `AIComponent.InitAI()`.
  - `WillowAIDenComponent.InitAI()` runs `WillowAIComponent.InitAI()`, then if `Owner` is a
    `PopulationOpportunityDen`, binds its den-group reference (`WillowAIDenComponent.ParentDenAI`) to itself or to an
    already-initialized entry in `SharedThreatDens`.

- **Base `AIComponent.InitAI()` (owned action initialization and per-AI `AIDef` cloning):**
  1. Sets `AIComponent.bInitialized = true`.
  2. Requires `AI` bound and `templateDef = AI.GetAIDefinition()` non-None; otherwise returns.
  3. Obtains a **per-AI copy** of `templateDef` from the global `AIFactory` (recycling a pooled copy with matching
     archetype or constructing a fresh copy from `templateDef`) and stores that clone in `AIComponent.AIDef`.
  4. Copies `templateDef.TargetingDef` into `AIComponent.TargetingDef`.
  5. Walks every node `i` of `AIComponent.AIDef.NodeList` in index order:
     - writes `node.AI = component.AI`;
     - when `templateDef.NodeList[i].Action` is non-None:
       1. acquires a per-AI `ActionSequence` instance from `AIFactory` (recycled from the pool or constructed from the
          archetype) and stores it **in place** in `AIComponent.AIDef.NodeList[i].Action`;
       2. sets `action.TheAIFactory` to the factory;
       3. sets **`action.bInitialized = true`**;
       4. initializes the action's script state frame (`Object.InitExecution()`);
       5. sets **`action.AI = component.AI`**;
       6. calls **`AI.InitSequence(action)`** (below);
       7. raises the script event **`action.Init()`** (no arguments).
     - resets per-node tree fields on `AIComponent.AIDef.NodeList[i]`:
       `ActiveChild = -1`, `NextActiveChild = -1`, `LastRandomChild = -1`, `NextSequentialChild = 0`.
  6. Runs one forced periodic state update (`bForce = true`) immediately at the end of `InitAI()`.

- **`GearboxMind.InitSequence(ActionSequence)` and `WillowMind.InitSequence(ActionSequence)`:**
  - `GearboxMind.InitSequence(seq)`: if `seq` is an `ActionSequencePawn`, sets `seq.MyGearboxMind = mind` and
    `seq.MyGearboxPawn = GearboxPawn(mind.Pawn)`.
  - `WillowMind.InitSequence(seq)`: calls `GearboxMind.InitSequence(seq)` first; then if `seq` is a
    `WillowActionSequencePawn`:
    - picks the pawn as the driven vehicle's `Driver` when `mind.IsUsingVehicleEx(false, out vehicle)` is true,
      otherwise `mind.Pawn`;
    - sets `seq.MyWillowMind = mind`, `seq.MyWillowPawn = WillowAIPawn(pawn)`, and
      `seq.WillowAI = WillowAIComponent(mind.AIComponent)`.
  - `WillowActionSequencePawn.Init()` (pure UnrealScript, run in step 5.7 right after `InitSequence`): calls
    `ActionSequence.Init()` and sets `MyNavHandle = WillowNavigationHandle(MyWillowMind.NavigationHandle)`.
  - `ParentSequence` and `ChildSequence` are **not** written by `InitAI` or `InitSequence` (they remain `None` on tree
    actions). `bDoWorkFinished` is cleared when a state starts (`StartState`) and set when `ActionSequence.Finish` runs.

- **Consequences for `StartAtomic`, `StopAtomic`, `IsAtomic`, and `IsRunning`:**
  - Because `InitAI` sets `action.bInitialized = true` and `action.AI = component.AI` on every created tree action, and
    `StartState` sets `component.CurrentState` to the running node while `StopState` clears `CurrentState` before
    raising `Stop`:
    - `StartAtomic` / `StopAtomic` / `IsAtomic` follow `NATIVE_AI_ACTION_SEQUENCE.md` unconditionally (on an action
      whose `bInitialized` is clear, `StartAtomic`/`StopAtomic` are no-ops and `IsAtomic` returns false; no `NotRead`
      is needed once the brain initializes `bInitialized = true`);
    - `IsRunning` returns true iff `action.AI` is set, that AI's `AIComponent` has a non-None `CurrentState`, and
      `CurrentState.Action == action` (false during `Stop` because `StopState` clears `CurrentState` before calling
      `Stop`; true during `Start` because `StartState` sets `CurrentState` before calling `Start`).

### 1.3 `StopState`: atomic clear and default-state transition

When `AIComponent` stops a running node (requires `AI` bound, `CurrentState` set with non-None `Action`, and `AIDef`
set):
1. Saves the running node locally and clears `AIComponent.CurrentState = None`.
2. Raises script event `Stop()` on the saved node's `Action`.
3. Only if the component's `Owner` is set and is neither `bDeleteMe` nor pending kill:
   - if `Action.bInitialized` is set, clears **`Action.bInAtomicSection = false`** (same effect as `StopAtomic()`);
   - calls **`Action.GotoState('Auto', bForceEvents = false, bKeepStack = false)`**: transitions the action to its
     class's `auto` state (the first state marked with the `auto` state flag) or to no state (`None`) if the class has
     no `auto` state, running standard `EndState` / `BeginState` only when changing state;
   - walks the tree completion path (writing `TimedReset`, `LoopCount`, `LastRandomChild`, `NextSequentialChild`,
     `ActiveChild = -1`) and releases the root node's `Resource`.

### 1.4 Periodic state update "locked" guard

In `AIComponent`'s periodic state update (when `CurrentState` is set and `CurrentState.Action` is non-None):
- The guard that leaves the running action untouched and returns early checks **both `bInitialized` and
  `bInAtomicSection`** on `CurrentState.Action` — identical to `ActionSequence.IsAtomic()`.
- There is **no separate "running" flag** on `ActionSequence`. Earlier `NATIVE_AI_AWARENESS.md` wording ("both its
  running and its non-interruptible flag") was reading `bInitialized` as "running" and `bInAtomicSection` as
  "non-interruptible".
- Therefore, in the tree's `locked` check: an action is locked iff **`bInitialized && bInAtomicSection`** is true.

### 1.5 `ActionSequence.IsActionReadyToFinish` across all native subclasses (and field correction)

- All 13 native `ActionSequence` classes in the executable (`ActionSequence`, `ActionSequencePawn`,
  `Action_PawnMovementBase`, `WillowActionSequencePawn`, `Action_Burrow`, `Action_GenericAttack`, `Action_AnimAttack`,
  `Action_BasicAttack`, `Action_CoverAttack`, `Action_CombatPoint`, `Action_LeapAtTarget`, `Action_ShootTarget`,
  `Action_SwoopAttack`) share the **exact same** `IsActionReadyToFinish` body — **none** overrides it.
- **Correction to `NATIVE_AI_ACTION_SEQUENCE.md`:** `IsActionReadyToFinish` does **not** check the pending latent
  action slot. It checks whether **`StateFrame.Code` is null** (no remaining state bytecode executing — which is false
  both while state code is actively stepping and while paused at a latent wait, and true once state code has run out
  or been cleared). The native dereferences `StateFrame` without a null check (Off should refuse a missing state frame
  with a script error or `NotRead` rather than inventing an answer).
- When `StateFrame.Code` is null and `ParentSequence` is non-None, it recursively returns
  `ParentSequence.IsActionReadyToFinish()`; otherwise it returns `StateFrame.Code == null`.

### 1.6 `AIComponent.ActivateEvent(EventName)`

1. Returns false immediately unless `AI` is bound and `AIDef` is set.
2. Because `InitAI` populates `AIComponent.AIDef` with a per-AI `AIDefinition` copy whose `NodeList[i].Action` holds
   the per-AI `ActionSequence` objects (section 1.2), `ActivateEvent` operates directly on `AIComponent.AIDef.NodeList`
   (no ambiguity between shared archetypes and per-AI copies).
3. If `CurrentState` is set and `CurrentState.Action` is non-None, the running-action first delivery **only** raises
   the script event `ActivateEvent(EventName)` on `CurrentState.Action` (no extra native side effects).
4. Then walks `AIDef.NodeList` in index order: for every node other than `CurrentState` whose `Action` is non-None,
   raises the script event `ActivateEvent(EventName)` on that `Action`.
5. Always returns **false**.

---

## 2. Scripted movement, latent waits, and mind queries (`crates/ow-ai/src/awareness/movement.rs`)

### 2.1 `WaitForPawnToTurn`: pawn direction query (`WillowPawn.GetAimDirection`) and poll with a live pawn

- Both `WillowActionSequencePawn.WaitForPawnToTurn()` (starter) and its latent poll (poll 1011) ask `MyWillowPawn`
  for a direction vector via **`WillowPawn.GetAimDirection()`** (the same virtual behind `GearboxPawn.GetAimDirection`).
- **`WillowPawn.GetAimDirection()`** (shared unchanged by `WillowAIPawn`, `WillowAICranePawn`, and
  `DeployableTurretActor`):
  - **When `AimOffset` (`WillowAnimNodeAimOffset`) is set:** asks `AimOffset` for its world aim rotator:
    - clamps `Aim.X` and `Aim.Y` to `[-1.0, 1.0]`;
    - scales aim yaw delta as `int(YawRange * 182.04445 * Aim.X)` and aim pitch delta as
      `int((Aim.Y >= 0 ? PitchRangeUp : PitchRangeDown) * 182.04445 * Aim.Y)`;
    - if the owning skeletal mesh's actor is missing, returns zero rotator;
    - when `bArbitraryOrientation` is clear: adds the aim yaw delta to the actor's `Rotation.Yaw` (wrapped to signed
      half-turn) with pitch equal to the aim pitch delta and roll 0;
    - when `bArbitraryOrientation` is set: combines the aim delta rotation with the actor's `Rotation` (or the
      `PivotOverrideSocket` rotation when `bUseLikeHeadLookAt` is also set and the socket query succeeds) via rotation
      matrix/quaternion composition;
    - converts the resulting rotator `(Pitch, Yaw)` into a unit direction vector
      `(cos(Pitch) * cos(Yaw), cos(Pitch) * sin(Yaw), sin(Pitch))`.
  - **When `AimOffset` is `None`:** reads the pawn's world `Actor.Rotation` (`IWorldBody.GetRotation`) and converts
    `(Pitch, Yaw)` to the forward unit vector `(cos(Pitch) * cos(Yaw), cos(Pitch) * sin(Yaw), sin(Pitch))`.
- **`WillowPlayerPawn.GetAimDirection()`** (for completeness): when `Controller` is set, converts `Controller.Rotation`
  to a unit forward vector; otherwise falls back to `WillowPawn.GetAimDirection()`.
- **Starter and poll end rule with a live pawn:**
  - Starter records poll 1011; when `MyWillowPawn` is set, calls `GetAimDirection()` and stores its yaw
    (`atan2(y, x)` scaled by `65535 / (2 * pi)`, rounded to nearest integer) in `LastYawCheck`.
  - Poll ends immediately when `MyWillowPawn` is `None`, `MyWillowMind` is `None`, or
    `MyWillowMind.FacingPolicy == FACE_NoChange`.
  - Otherwise computes target yaw from `MyWillowPawn.GetAimDirection()` again and applies the existing poll rule
    (`error = wrap(DesiredRotation.Yaw - targetYaw)`, `previous = wrap(DesiredRotation.Yaw - LastYawCheck)` in the
    signed half-turn range -32768..32767): continues (and writes `LastYawCheck = targetYaw`) iff `|error| > 255` and
    (`(error > 0) == (previous > 0)` or `|previous| > 16383` or `|error| > 16383`); otherwise ends the wait.

### 2.2 `WaitForPawnToStop` missing-pawn behavior

- Confirmed: the poll (poll 1009) reads `MyGearboxPawn.Velocity` and `MyGearboxPawn.Acceleration` without a null check
  on `MyGearboxPawn`. Refusing a `None` `MyGearboxPawn` in Off with a script error or `NotRead` (never silently
  treating it as stopped) matches the native's precondition.

### 2.3 Action-sequence state step: tree actions vs rule-engine sequences and `ParentSequence`

The executable has **two distinct state-step entry points** on `ActionSequence`:

1. **Tree-action state step** (called directly by `AIComponent.Tick` through `UpdateState(DeltaTime)`):
   - **Order against `Update` (closes `NATIVE_AI_MOVEMENT.md` open question 1):**
     1. Raises script event `Update()` on `CurrentState.Action` (no arguments).
     2. Re-checks `CurrentState` and `CurrentState.Action` (in case `Update()` called `Finish` or stopped the action).
     3. Calls the tree-action state step on `CurrentState.Action` with the tick's raw **`DeltaTime`** (no
        load-balancing and no `StoredDeltaTime`).
   - **Body:** runs only when `bInitialized` is set, `bDoWorkFinished` is clear, `StateFrame` is non-None, and
     `StateFrame.Code` is non-None. Polls any pending latent action with `DeltaTime`; if no latent action remains,
     executes state bytecode while `bInitialized && !bDoWorkFinished && Code != None && LatentAction == 0`, stopping
     after the 5th state change in one step (4 changes allowed).
   - **No `ParentSequence` notification:** this entry point **never** notifies `ParentSequence` when `Code` reaches
     null, and `InitAI` never sets `ParentSequence` on tree actions.

2. **Rule-engine state step** (called by `RuleEngine` with load-balanced `StoredDeltaTime`, where `ExecuteSequence` /
   `RunSubSequence` live):
   - Polls any pending latent action with `DeltaTime`, executes bytecode while `bInitialized` stays set (with a
     1,000,000-statement guard and 5th-state-change break).
   - **When `StateFrame.Code` reaches null and `ParentSequence` is set:** calls `ParentSequence`'s child-finished
     routine (`bAbortParent = false`), which:
     1. if `parent.ChildSequence` is set: clears `child.ParentSequence = None`, runs the child's stop cleanup
        (clears `child.ChildSequence = None`, applies `FlagValuesToSetOnEnd` through `MyRuleEngine`, raises script
        event `StopSequence()`, calls `EndLatentAction()`, and repeats up any remaining `ParentSequence` link),
        returns the child to `TheAIFactory`, and clears `parent.ChildSequence = None`;
     2. restores `parent.AttachedRule`'s current sequence pointer (`GearboxFramework.Rule.MyActionSequence`) to
        `parent`;
     3. calls `parent.EndLatentAction()` (clearing `LatentAction = 0` and `LatentFloat = 0`, which ends the parent's
        `ExecuteSequence` poll 1001 wait).
   - Note on `WillowActionSequencePawn.EndLatentAction`: its table entry is a direct jump thunk to `ActionSequence`'s
     exact `EndLatentAction` body (clears `LatentAction = 0` and `LatentFloat = 0`; confirms `NATIVE_AI_MOVEMENT.md`).

### 2.4 `WillowMind.IsInScriptedMovement()` and `FollowActor` clearing

1. When `FollowActor` (**UNVERIFIED (fitted)**) is non-None:
   - tests whether `FollowActor` is a `Pawn` (via `Actor.GetAPawn()`, which returns `None` on non-`Pawn` actors and
     returns `self` on `Pawn` and all subclasses);
   - if it is a `Pawn`, calls `Pawn.IsDead()` (inherited unchanged by `WillowPawn`, `WillowAIPawn`, and
     `WillowPlayerPawn`), which returns true iff **`bDeleteMe || bIsDead`**;
   - if true, **clears `FollowActor = None`**.
   - Note: a non-`Pawn` `FollowActor` is **not** cleared by this check, even if its `bDeleteMe` is set.
2. Returns **true** iff any of `ScriptedMoveTarget` (**UNVERIFIED (fitted)**) is non-None, `ScriptedFocus`
   (**UNVERIFIED (fitted)**) is non-None, `bScriptedHoldPosition` (**UNVERIFIED (fitted)**) is set, or `FollowActor`
   (after step 1) is non-None; otherwise returns **false**.

### 2.5 `WillowMind.GetPopOpDen()`, `ShouldLookAtPlayer()`, and `CheckForPerch()`

- **`WillowMind.GetPopOpDen()`:**
  1. Obtains `GearboxGlobals` (engine singleton) and reads `GearboxGlobals.ThePopulationMaster`. If either is `None`,
     returns `None`.
  2. Reads `PopulationOpportunityIndex` (**UNVERIFIED (fitted)**) on the mind. If
     `0 <= index < ThePopulationMaster.OpportunityList.Num()`, takes
     `ThePopulationMaster.OpportunityList[index].LoadedOpportunity`; else `None`.
  3. Returns that object cast to `PopulationOpportunityDen` (or `None` if it is not a `PopulationOpportunityDen`).

- **`WillowMind.ShouldLookAtPlayer()`:**
  1. Returns **false** if `MyWillowPawn` (**UNVERIFIED (fitted)**) is `None`, `AIClass` (**UNVERIFIED (fitted)**) is
     `None`, or no world exists (`GWorld == None`).
  2. Evaluates the mind's `LookAtPlayer` (`Object.Flag`, **UNVERIFIED (fitted)**):
     - when `Value != 0` and `Duration > 0.0001`: if `now < RaisedTime` or `now - RaisedTime > Duration`, lowers the
       flag (`Value = 0`, `Raised = 0`, `Lowered = 1`, `LoweredTime = now`, `RaisedTime = 0.0`, `Duration = 0.0`);
     - if `Value != 0` after the check, returns **true**.
  3. Calls `MyWillowPawn.GetPrimaryUser()`:
     - walks `PawnsUsingMe` (**UNVERIFIED (fitted)**) from index 0, removing any `None` or pending-kill entries; when
       any entry is removed, also empties `MissionsAcceptedByPrimaryUser` (**UNVERIFIED (fitted)**);
     - if at least one entry was removed and a live front entry remains, raises the script event
       `OnNewPrimaryUser()` on `MyWillowPawn` (which calls `ClearMissionsAcceptedByPrimaryUser()` and
       `StartLingerTimer()`);
     - returns the first live entry of `PawnsUsingMe` (or `None`). If non-None, `ShouldLookAtPlayer()` returns
       **true**.
  4. Otherwise returns **true** iff `AIClass.bWatchPlayerWhenUsed` is set, `LastUsedTime > 0.0` (**UNVERIFIED
     (fitted)**), and `now - LastUsedTime < AIClass.WatchPlayerTime`; else **false**.

- **`WillowMind.CheckForPerch(bool bCombat, bool bClosest)`:**
  - Closes all unnamed checks from `NATIVE_AI_MOVEMENT.md` open question 6:
    1. **Den perch refresh:** gated by `PopulationOpportunityDen.bFoundPerches`. When clear, sets
       `bFoundPerches = true` and performs a sphere/radius actor query around the den's `Location` with radius
       `max(PatrolRadius, ThreatRadius)`, appending every `Perch` actor found into `Den.Perches`. When
       `bFoundPerches` is already set, does nothing.
    2. **Perch check 1 (must be false):** `Perch.IsOnCooldown()` — true iff a world exists and
       `now < Perch.CooldownTime`.
    3. **Body-tag check (must be true):** searches `Perch.PerchDef.AnimMap` (`PerchDefinition.PerchAnimData`) for an
       entry whose `Key` (`ObjectProperty`) equals `MyWillowPawn.BodyClass.BodyTag` (returns false if `BodyTag` is
       `None` or not found).
    4. **Perch check 2 (must be true):** `Perch.TargetVolumes` check — returns true immediately if
       `Perch.TargetVolumes` is empty; otherwise reads `target = mind.GetTarget()` (`AIComponent.CurrentTarget`, or
       `None` if no `AIComponent`), and returns true iff `target` is non-None and appears in `Volume.Touching` of at
       least one `Volume` in `Perch.TargetVolumes`.
    5. **Perch check 3 (must be true):** `PerchDef.CanUseExpression` — returns true immediately if `CanUseExpression`
       is `None` or `mind` is `None`; otherwise returns `CanUseExpression.Evaluate(mind)`.

---

## 3. Resource pools and combat perch closures (`crates/ow-combat/src/hit/pools.rs`)

### 3.1 `ApplyCharacterClassStartingValues`: duplicate resources and non-authoritative managers

- **Exact `bReinitializeExistingPool` flag at every call site:**
  - All three `ResourcePoolManager.CreatePool` calls in `Controller.ApplyCharacterClassStartingValues`
    (`ResourcePools[i]`, `AccuracyPoolDefinition`, `OffHandAccuracyPoolDefinition`) and all three in
    `WillowPlayerController.ApplyCharacterClassStartingValues` (`ExperiencePoolDefinition`,
    `SkillCooldownPoolDefinition`, `MeleeSkillCooldownPoolDefinition`) pass **`bReinitializeExistingPool = false`**.
- **Duplicate resource behavior (base and override together):**
  - `CreatePool` scans all 16 slots in order and matches any used slot whose `pool.Definition == PoolDefinition` or
    whose `pool.Definition != None && pool.Definition.Resource == PoolDefinition.Resource`.
  - Because `bReinitializeExistingPool` is **false**, on any match `CreatePool` leaves the existing pool untouched,
    does not call `Reinitialize`, does not allocate a slot, does not advance `NextPoolGUID`, and returns the **invalid
    `ResourcePoolReference`** (`PoolManager = None`, `PoolIndexInManager = 255`, `PoolGUID = 255`, `Data = None`).
  - For a duplicate inside `ResourcePools[i]`, the return value is discarded (the duplicate is silently skipped).
  - For a duplicate in `AccuracyPoolDefinition`, `OffHandAccuracyPoolDefinition`, `ExperiencePoolDefinition`,
    `SkillCooldownPoolDefinition`, or `MeleeSkillCooldownPoolDefinition` (matching either a base `ResourcePools` entry
    or an earlier accuracy/player pool), the caller unconditionally writes the returned **invalid
    `ResourcePoolReference`** into the corresponding controller field (`AccuracyPool`, `OffHandAccuracyPool`,
    `ExpPool`, `SkillCooldownPool`, `MeleeSkillCooldownPool`).
- **Non-authoritative or unspawned manager (closes `NATIVE_CLASS_STARTING_VALUES.md` open question 3):**
  - `CreatePool` calls `CreateResourcePoolManagerIfNecessary(Mgr, ActorOwner)`, which spawns a `ResourcePoolManager`
    only when `Mgr == None`, `ActorOwner != None`, `ActorOwner.Role == ROLE_Authority` (3), and a world exists.
  - If `Mgr` is still `None` or `Mgr.Role != ROLE_Authority` (3), `CreatePool` changes nothing and returns the
    **invalid `ResourcePoolReference`**.
  - The caller discards that invalid reference for `ResourcePools[i]` and writes that invalid reference into
    `AccuracyPool`, `OffHandAccuracyPool`, `ExpPool`, `SkillCooldownPool`, or `MeleeSkillCooldownPool` whenever the
    corresponding definition field is non-None (while leaving fields whose definition is `None` untouched).
- **Full-table (16-slot) behavior:** when all 16 slots are occupied and no slot matches the resource, `CreatePool`
  queues an on-screen 5-second debug warning naming owner and definition (presentation/debug only) and returns the
  invalid `ResourcePoolReference`.

### 3.2 `WillowAIPawn.DropCombatPerch` D2 and `IsStaggered` S2: native descendants

- In the cooked packages, `WillowAIPawn` has exactly two native descendants: `WillowAICranePawn` and
  `DeployableTurretActor`. `WillowPawn` additionally has `WillowPlayerPawn`.
- **`DropCombatPerch` (closes D2):** `WillowAICranePawn` and `DeployableTurretActor` **both inherit
  `WillowAIPawn.DropCombatPerch` unchanged** — neither overrides it. Every subclass of `WillowAIPawn` uses
  `WillowAIPawn`'s exact rule.
- **`IsStaggered` (bonus, closes S2):**
  - `WillowAICranePawn` and `DeployableTurretActor` **both inherit `WillowAIPawn.IsStaggered` unchanged**
    (`StaggerState.bIsStaggered`, **UNVERIFIED (fitted)**);
  - `WillowPlayerPawn` **inherits `WillowPawn.IsStaggered` unchanged** (returns **false** with no writes or loads).
  - Thus every native subclass of `WillowPawn` is now read (`WillowPawn` and `WillowPlayerPawn` answer false;
    `WillowAIPawn` and all its descendants read `StaggerState.bIsStaggered`).

### 3.3 `WillowAIPawn.DropCombatPerch` D3 body (when guard holds)

When the guard passes (`Role == ROLE_Authority` (3), `PerchProjectile` (**UNVERIFIED (fitted)**) is non-None, and
`bPerchAttached` (**UNVERIFIED (fitted)**) is true), in order:
1. **Spawn:** spawns an actor of class `PerchProjectile.ProjectileClass` (**UNVERIFIED (fitted)**) at the pawn's
   `Location` and `Rotation` (with null name/template/owner/instigator and default collision flags).
   - If the spawn fails (`None`), returns immediately without modifying `PerchState`, `bPerchAttached`, or
     `PerchProjectile`.
2. **Clear attachment name:** clears `PerchState.AttachmentName` (**UNVERIFIED (fitted)**) to `None`.
3. **`UpdatePerchState(false)`:**
   - derives desired attached flag `desired = (PerchState.AttachmentName != None)` (false here);
   - if `desired == bPerchAttached`, returns immediately;
   - if `Mesh == None`, returns immediately (**leaving `bPerchAttached` unchanged**);
   - because `desired` is false: detaches the `"CombatPerch"` visual attachment through the pawn's `IInstanceData`
     interface (presentation) and clears **`bPerchAttached = false`**.
4. **`WillowProjectile.InitializeProjectile(PerchProjectile, ExpLevel)`:**
   - reads the pawn's level via `IBalancedActor.GetExpLevel()` (`WillowAIPawn.ExpLevel`, **UNVERIFIED (fitted)**) and
     passes `(PerchProjectile, ExpLevel)` to the spawned projectile's initializer;
   - the initializer stores `Definition = PerchProjectile`, clamps `ExpLevel = max(ExpLevel, 1)` (cooked
     `WillowGame.WillowProjectile.ExpLevel`: `IntProperty`; `WillowProjectile` has no `GameStage` UProperty), copies
     scale/motion fields, computes speed/damage/fuse/radius attributes, sets collision/physics/lifespan/behavior
     consumer/allegiance, and invokes visual/FX hooks (`SpawnFlightEffects`, and `ApplyOverchargedEffect` if flagged).
5. **`WillowProjectile.Init(Velocity)`:**
   - computes launch velocity as `100.0 * forward(pawn.Rotation)`, where `forward(Pitch, Yaw)` is the unit vector
     `(cos(Pitch) * cos(Yaw), cos(Pitch) * sin(Yaw), sin(Pitch))`;
   - for `PHYS_RigidBody` projectiles with a `CollisionComponent`: normalizes velocity, applies rigid-body impulse
     scaled by the projectile's impulse magnitude, and records `InitialRBImpulse = velocity`;
   - otherwise: writes `Velocity = velocity`, sets actor `Rotation` to face `velocity` (pitch and yaw from `atan2`,
     roll 0), and sets `Acceleration` along normalized `velocity` scaled by the projectile's acceleration magnitude.
6. **`MatchCombatPerch(spawnedProjectile)`:**
   - calls `IInstanceData.GetInstanceData('CombatPerch', out list)` on the pawn;
   - if an entry exists with an attached actor or component, copies that attachment's world location and rotation onto
     the spawned projectile via `SetLocation` and `SetRotation` (no-op if no `"CombatPerch"` attachment exists).
7. **Clear projectile definition:** sets `PerchProjectile = None`.

---

## 4. Hub rulings (approved 2026-12-04, extending `2026-12-04-05`)

All rulings below are approved for **`ParityMode::Off` only**, gated by an explicit headless setting and logged as
harness inputs, leaving `ParityMode::Reference` unchanged and every rule `UNVERIFIED` in game:

- **R1 (`WillowAIPawn.DropCombatPerch` D3 visual/FX hooks):** headless presentation no-ops for:
  1. `UpdatePerchState(false)`'s `"CombatPerch"` `IInstanceData` mesh-attachment detach (while keeping the `Mesh !=
     None` gate and writing `bPerchAttached = false`, `PerchState.AttachmentName = None`, and `PerchProjectile = None`);
  2. `MatchCombatPerch`'s `GetInstanceData('CombatPerch')` snap when no visual perch attachment is resident (leaving
     the spawned projectile at the pawn's `Location` and `Rotation`);
  3. `WillowProjectile.InitializeProjectile`'s pure visual/audio/FX steps (`SpawnFlightEffects`,
     `ApplyOverchargedEffect`, mesh/light/audio component creation) if D3 is wired before a full projectile-visual
     layer exists (while keeping projectile gameplay state or gating unported projectile physics behind typed
     `NotPorted` / `LayerAbsent`).
- **R2 (`ResourcePoolManager.CreatePool` 16-slot overflow debug message):** headless no-op for the 5-second
  on-screen debug message `"%s: Too many ResourcePools! No room for %s"` when all 16 slots are full, returning the
  invalid `ResourcePoolReference` with no state changes.
- **No ruling needed for `WillowAIComponent.Hold`/`Release` `SetLookAtTarget`:** `WillowPawn.SetLookAtTarget` is pure
  UnrealScript (`LookAtTarget = NewTarget; LookAtOffset = NewOffset`), so Off should dispatch it through the VM rather
  than stubbing it out.

---

## 5. Proposed Off preflight contracts (for separate implementers)

Every rule below is **UNVERIFIED** in game. Preflight checks are write-free, load-free, and RNG-free; `Reference`
behavior is unchanged; any refusal after a write carries the `"stopped after partial writes: "` prefix.

1. **`WillowAIComponent.Hold` / `Release` / `OnHold`:**
   - Receiver must be a resident `WillowAIComponent` (or subclass) declaring `Holds`, `Owner`, and `CurrentTarget`;
     otherwise `VmError::Script` (or `NotRead` if unresident).
   - For `OnHold`: follow `Owner` (`WillowMind`), `MyWillowPawn`, `bHardAttach`, `GetParent()` (`WillowAIPawn`),
     `MyWillowMind`, and `AIComponent.OnHold()` with a cycle bound (e.g., max depth 32, returning `VmError::Script` on
     cycle); if any visited `WillowMind`, `WillowAIPawn`, or parent `AIComponent` is unresident, refuse before reading;
     otherwise fall back to `!Holds.is_empty()`.
   - For `Hold` / `Release`: validate `Holds` element struct (`HoldName`, `Tag`) and `SetLookAtTarget` lookup on
     `MyWillowPawn` (when `Owner` is a `WillowMind` with a `MyWillowPawn`) before mutating `Holds`; mutate `Holds`,
     re-evaluate `OnHold()`, and invoke `SetLookAtTarget` through the VM on the matching polarity.
2. **Owned action initialization (`InitAI` / `InitSequence`), `StopState`, `locked`, `IsActionReadyToFinish`,
   `ActivateEvent`:**
   - `InitAI`: preflight `AI`, `Owner`, `WorldInfo`, `WorldInfo.Game` (`WillowGameInfo` for `WillowAIComponent`),
     `AIDef` template, and required fields on `ActionSequence` / `ActionSequencePawn` / `WillowActionSequencePawn`
     before cloning `AIDef` and action objects; clone `AIDef` into `AIComponent.AIDef` and store per-AI action copies
     in `AIDef.NodeList[i].Action`; set `bInitialized = true`, `AI`, `MyGearboxMind`/`MyGearboxPawn`,
     `MyWillowMind`/`MyWillowPawn`/`WillowAI`, then invoke `Init()`.
   - `StopState`: clear `CurrentState` before `Stop()`; if `Owner` is live (`!bDeleteMe && !pending_kill`), clear
     `bInAtomicSection` when `bInitialized`, run `GotoState('Auto', false, false)` through the VM state machine, run
     tree completion, and release root resource.
   - `locked`: true iff `bInitialized && bInAtomicSection` (no `NotRead` when `bInAtomicSection` is true).
   - `IsActionReadyToFinish`: drop the `WillowActionSequencePawn` `NotRead` refusal; check `StateFrame.Code == None`
     (refuse missing `StateFrame` rather than guessing) and walk `ParentSequence` with the existing cycle/depth guard.
   - `ActivateEvent`: operate on `AIComponent.AIDef.NodeList` directly (per-AI copies); deliver
     `ActivateEvent(EventName)` to `CurrentState.Action` first when set, then all other non-None `NodeList[i].Action`
     entries in index order; always return false.
3. **`WaitForPawnToTurn`, tree-action `step_action`, `IsInScriptedMovement`, `GetPopOpDen`, `ShouldLookAtPlayer`,
   `CheckForPerch`:**
   - `WaitForPawnToTurn`: when `MyWillowPawn` is set, compute `GetAimDirection()` from `AimOffset` (or `Actor.Rotation`
     when `AimOffset == None`, refusing `bArbitraryOrientation && bUseLikeHeadLookAt` with `NotYet` (`LayerAbsent`)
     naming skeletal socket transforms if no skeleton is loaded); run `turn_wait_continues` on poll.
   - `step_action` for tree actions: use the tree-action step (`bInitialized && !bDoWorkFinished`, raw `DeltaTime`,
     5th-state-change break, **no** `ParentSequence` notice), invoked from `tick_brain` immediately after `Update()`.
     For rule-engine child sequences (`ParentSequence != None` under the rule-engine step), run the child-finished
     cleanup and end the parent's poll 1001 wait.
   - `IsInScriptedMovement`: check `FollowActor` declared as object; if set and `is_a(FollowActor, Engine.Pawn)` and
     resident (`bDeleteMe || bIsDead`), clear `FollowActor = None`; refuse unresident `Pawn` before writing; then
     return `ScriptedMoveTarget != None || ScriptedFocus != None || bScriptedHoldPosition || FollowActor != None`.
   - `GetPopOpDen`: read `GearboxGlobals.ThePopulationMaster.OpportunityList[PopulationOpportunityIndex]
     .LoadedOpportunity` and cast to `PopulationOpportunityDen` (`None` when globals/master missing, index out of
     bounds, or wrong class).
   - `ShouldLookAtPlayer`: check `MyWillowPawn`, `AIClass`, world; update/read `LookAtPlayer` (`Object.Flag`); run
     `GetPrimaryUser` pruning on `PawnsUsingMe` (raising `OnNewPrimaryUser` if pruned with a live front user); else
     check `AIClass.bWatchPlayerWhenUsed && LastUsedTime > 0 && now - LastUsedTime < AIClass.WatchPlayerTime`.
   - `CheckForPerch`: check `bFoundPerches` (if clear and no spatial actor index exists, `NotYet` (`LayerAbsent`)
     naming world actor spatial query; if already true, use `Den.Perches` directly), then apply `IsOnCooldown`,
     `PerchDef.AnimMap` `Key` (`BodyClass.BodyTag`) match, `TargetVolumes` `Touching` match, and
     `CanUseExpression.Evaluate(mind)`.
4. **`ApplyCharacterClassStartingValues` duplicates / non-authority, `DropCombatPerch` D2/D3, and `IsStaggered` S2:**
   - `ApplyCharacterClassStartingValues`: remove the duplicate-resource `NotRead` and non-authority-manager `NotRead`;
     pass `bReinitializeExistingPool = false` on all six calls; on duplicate or non-authority/unspawned manager,
     leave existing pools unchanged and write the invalid `ResourcePoolReference` to stored reference fields whose
     definition is set.
   - `DropCombatPerch`: remove the D2 refusal for `WillowAICranePawn` and `DeployableTurretActor` (they share
     `WillowAIPawn`'s body); keep D1 unresident refusal and guard checks; when the guard holds (D3), execute spawn,
     `PerchState.AttachmentName = None`, `UpdatePerchState(false)` (under approved R1, still checking `Mesh !=
     None`), projectile init/launch (or typed `LayerAbsent` / `NotPorted` if projectile spawning/physics is absent),
     `MatchCombatPerch`, and `PerchProjectile = None`.
   - `IsStaggered`: remove S2 for `WillowPlayerPawn` (returns false) and for `WillowAICranePawn` and
     `DeployableTurretActor` (take `WillowAIPawn`'s `StaggerState.bIsStaggered` rule).

---

## 6. Synthetic test oracle checklist (invented values only)

1. **`WillowAIComponent.OnHold` / `Hold` / `Release`:**
   - Empty `Holds`, `bHardAttach = false`: `OnHold()` false.
   - `Hold('Test', tag)` appends pair, `OnHold()` true, `SetLookAtTarget(None, (0,0,0))` runs on `MyWillowPawn`.
   - `Release('Test', tag)` removes pair, `OnHold()` false, `SetLookAtTarget(CurrentTarget, (0,0,0))` runs.
   - Hard-attached child (`bHardAttach = true`, `SpawnParent` set to a held parent AI pawn): child `OnHold()` true
     even with empty child `Holds`; releasing parent clears child `OnHold()`.
   - `BodyClass.bOnlyDisplayParentInfoWhileAttached` + `Base` fallback and `Owner` fallback in `GetParent()`.
   - Cycle in `SpawnParent` refuses cleanly at depth bound without infinite recursion.
2. **Action initialization, `StopState`, `locked`, `IsActionReadyToFinish`, `ActivateEvent`:**
   - `InitAI` clones `AIDef` into `AIComponent.AIDef`, populates per-AI `NodeList[i].Action`, sets `bInitialized`,
     `AI`, `MyGearboxMind`, `MyGearboxPawn`, `MyWillowMind`, `MyWillowPawn`, `WillowAI`, and runs `Init()`.
   - `WillowAIComponent.InitAI` with missing `WillowGameInfo` leaves `bInitialized` false and `AIDef` unset.
   - `StopState` clears `CurrentState` before `Stop()`, clears `bInAtomicSection`, and transitions the action via
     `GotoState('Auto')` to its `auto` state (or `None` when no `auto` state exists).
   - Periodic update `locked` returns false when `bInAtomicSection` is false or `bInitialized` is false, and true iff
     both are true.
   - `IsActionReadyToFinish` on `WillowActionSequencePawn` and `Action_AnimAttack`: false while `StateFrame.Code` is
     non-null (even with no latent action), true when `StateFrame.Code` is null and `ParentSequence` is `None` or
     ready.
   - `ActivateEvent` delivers to `CurrentState.Action` first, then remaining per-AI `NodeList[i].Action` entries in
     index order, and returns false.
   - `AIComponent.Tick` while on hold calls `StopState(bFailed = true)`.
3. **Movement & mind queries:**
   - `WaitForPawnToTurn` with live `MyWillowPawn` (`AimOffset == None`): uses `Actor.Rotation` forward vector, records
     `LastYawCheck`, and ends once `DesiredRotation.Yaw` is within 255 units or crosses zero within 16383 units.
   - `WaitForPawnToTurn` with `AimOffset` set (`bArbitraryOrientation == false`): adds clamped `Aim.X * YawRange` to
     actor yaw.
   - Tree-action state step runs after `Update()`, uses raw `DeltaTime`, stops on `bDoWorkFinished == true`, and does
     not notify `ParentSequence`.
   - Rule-engine child completion clears `ChildSequence.ParentSequence`, runs `StopSequence()`, clears parent's
     `ChildSequence`, and ends parent's poll 1001 wait.
   - `IsInScriptedMovement`: `FollowActor` as dead `Pawn` (`bIsDead` or `bDeleteMe`) clears `FollowActor` to `None`
     and returns false when no other scripted fields are set; live `Pawn` keeps `FollowActor` and returns true;
     non-`Pawn` `FollowActor` with `bDeleteMe` is not cleared and returns true.
   - `GetPopOpDen`: valid den index returns den; out-of-range or non-den opportunity returns `None`.
   - `ShouldLookAtPlayer`: expired `LookAtPlayer` flag lowers itself; live `PawnsUsingMe` returns true after pruning
     leading null/pending-kill entries and raising `OnNewPrimaryUser`; fallback checks `bWatchPlayerWhenUsed` and
     `WatchPlayerTime`.
   - `CheckForPerch`: filters by `!IsOnCooldown`, `AnimMap` `Key` (`BodyClass.BodyTag`), `TargetVolumes` `Touching`
     (empty passes), and `CanUseExpression`.
4. **Pools & perch drop:**
   - `ApplyCharacterClassStartingValues` with duplicate resource in `ResourcePools` vs `AccuracyPoolDefinition` vs
     `ExperiencePoolDefinition`: keeps the first pool intact, does not increment `NextPoolGUID`, and writes the
     invalid `ResourcePoolReference` into the duplicate stored reference field.
   - `ApplyCharacterClassStartingValues` on a non-authoritative manager: deletes nothing, creates nothing, writes the
     invalid `ResourcePoolReference` to stored fields whose definition is set, and leaves fields with `None`
     definition untouched.
   - `DropCombatPerch` on `WillowAICranePawn` and `DeployableTurretActor`: takes `WillowAIPawn`'s guard (no D2
     refusal); guard failing returns with no writes; guard holding spawns projectile at `Location`/`Rotation`, clears
     `PerchState.AttachmentName`, clears `bPerchAttached` (only when `Mesh != None`), launches at 100 uu/s along
     facing, and clears `PerchProjectile`.
   - `IsStaggered` on `WillowPlayerPawn` returns false; on `WillowAICranePawn` and `DeployableTurretActor` reads
     `StaggerState.bIsStaggered`.
   - `ParityMode::Reference` remains unchanged for every native above.

---

## 7. Live `bl-sdk` confirmation checklist (none run; no session granted)

1. Hook `WillowAIComponent.Hold` / `Release` / `OnHold` on a hard-attached AI (e.g., turret or mounted enemy) and a
   standalone Sanctuary/Three Horns AI; verify `Holds`, parent delegation when `bHardAttach` is true, and
   `LookAtTarget` updates via `SetLookAtTarget`.
2. Inspect `AIComponent.AIDef` and `AIComponent.AIDef.NodeList[i].Action` on two live bullymongs of the same
   archetype; confirm each has a distinct per-AI `AIDef` and action instances with `bInitialized == true`, `AI`,
   `MyWillowMind`, `MyWillowPawn`, `WillowAI`, and `MyNavHandle` populated.
3. During an `Action_AnimAttack` swing, confirm `bInitialized && bInAtomicSection` blocks periodic state switches,
   and confirm `StopState` clears `bInAtomicSection` and resets state via `GotoState('Auto')`.
4. Call `IsActionReadyToFinish()` on a `WillowActionSequencePawn` both mid-state (expect false) and after state code
   finishes (expect true).
5. On a live AI in `WaitForPawnToTurn`, compare `LastYawCheck` against
   `atan2(GetAimDirection().Y, GetAimDirection().X)`.
6. Set `WillowMind.FollowActor` to a live pawn, a dead pawn (`bIsDead`), and a non-pawn actor, and read
   `IsInScriptedMovement()` and `FollowActor` before and after.
7. Call `ApplyCharacterClassStartingValues` with a test class repeating one resource in `ResourcePools` and
   `AccuracyPoolDefinition`, and read `AccuracyPool` (expect invalid reference) and `ResourcePools` slots.
8. Trigger `DropCombatPerch()` on a perched bullymong holding a rock (expect projectile spawned at 100 uu/s along
   facing, `PerchProjectile == None`, `bPerchAttached == false`, `PerchState.AttachmentName == None`) and verify
   `IsStaggered()` on Maya (`WillowPlayerPawn`, expect false) and on a turret (`DeployableTurretActor`).

---

## 8. Open items and corrections to earlier notes

- **Corrections recorded in earlier notes:**
  - `NATIVE_AI_ACTION_SEQUENCE.md`: `IsActionReadyToFinish` tests `StateFrame.Code == None` (not pending latent action
    zero), and none of the 13 native `ActionSequence` subclasses override it; the periodic state update's locked check
    is `bInitialized && bInAtomicSection` (there is no separate "running" flag).
  - `NATIVE_AI_AWARENESS.md`: `AIComponent.Tick` while on hold calls `StopState(bFailed = true)`; `StopState` clears
    `bInAtomicSection` (when `bInitialized`) and calls `GotoState('Auto', false, false)`.
  - `NATIVE_AI_MOVEMENT.md`: `AIComponent.Tick` calls `Update()` first, then the tree-action state step with raw
    `DeltaTime` (no `StoredDeltaTime`, no `ParentSequence` notice); `GetPopOpDen` reads
    `GearboxGlobals.ThePopulationMaster` rather than `WorldInfo`.
- **Remaining open items:**
  - `FollowPath`'s navigation-mesh "active path" check and `WillowActionSequencePawn`'s path-ended routine (still a
    navigation-mesh `LayerAbsent` boundary, not a `NotRead` blocker for Sanctuary combat without navmesh).
  - `WillowPawn.GetParent()`'s two inner vehicle-driver validity virtuals on `DrivenVehicle` (not needed for on-foot
    Sanctuary combat; read only to their call edge).
  - `WillowProjectile.InitializeProjectile`'s full attribute/component sub-helpers (read at contract level for D3;
    projectile-specific damage/physics layers stay separate).
  - All fitted fields marked **UNVERIFIED (fitted)** and every native rule remain **UNVERIFIED** in the running game.
