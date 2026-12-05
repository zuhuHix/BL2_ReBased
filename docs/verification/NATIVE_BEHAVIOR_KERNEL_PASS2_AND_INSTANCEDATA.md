# Behavior kernel pass 2, `IInstanceData`, `RunBehaviors` callers, and pawn providers (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon). Lane ANALYST-BEHAVIOR-KERNEL-PASS2-AND-INSTANCEDATA (decision
`2026-12-04-48`), analyst half of the clean room: **another lane implements this
note.** Docs only: zero production code edits; `ParityMode::Reference` unchanged. Raw output stays under ignored
`local/analysis/behpass2/`. Written in our own words: no decompiler output, pseudo-code, addresses, byte offsets,
struct widths, alignments, vtable indices, cross-reference counts, or listing structure. **Every rule here is
UNVERIFIED in the running game.**

**Why.** Three modules in `crates/ow-behavior/src/kernel/` still hold `NotRead` stops for unread native rules
left open by earlier notes (`NATIVE_BEHAVIOR_KERNEL_PASS2.md`, `NATIVE_RUN_BEHAVIORS.md`, `NATIVE_BEHAVIOR_CONTEXT.md`,
and `NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md`):

1. `crates/ow-behavior/src/kernel/natives/pass2.rs` (14 `not_read` sites: condition subclasses, per-instance
   objectives, waypoint hooks, `WorldInfo == None`, re-entrant running-provider state, plus load/schema guards);
2. `crates/ow-behavior/src/kernel/run.rs` (`NextExecutionDelayTime` in `BehaviorBase.RunBehaviors`,
   `Engine.IInstanceData` entry kinds and dispatch for `StaticGetBehaviorContext` / `StaticGetAllBehaviorContexts` /
   `GetFirstInstanceDataObject`, `StaticGetAllBehaviorContexts` non-empty `Contexts` out-array, `GearboxAnimDefinition`
   `OnStart` / `OnServerStart`, and `SpecialMoveComponent.CanPlayBehaviorData` `PlayLocal`);
3. `crates/ow-behavior/src/kernel/natives/pawn_providers.rs` (`WillowAIPawn.InitializeBehaviorProviders`,
   `ReplicatedBehaviorConsumerState.bNeedToApplyThisState`, repeat provider registration, and confirmation of two
   previously fitted checks: `DefaultHitRegion` list membership and
   `StanceTypeDefinition.GetBehaviorProviderDefinition`).

In addition to settling every open native rule above, this analysis uncovered **three specification corrections** to
earlier notes and current `ow-behavior` code:

- **Correction 1 (`StaticGetAllBehaviorContexts` parameter order):** in `Engine.upk`, `BehaviorBase.ApplyBehavior`
  bytecode, and native argument decoding, `out array<Object> Contexts` is **parameter index 1** (immediately after
  `DebugCaller`), **not** parameter index 6 (the end of the list, as `NATIVE_BEHAVIOR_CONTEXT.md` and `run.rs` wrote).
- **Correction 2 (`CanPlayBehaviorData` `PlayLocal` controller test):** native `CanPlayBehaviorData` calls the direct
  C++ virtual `Controller.IsLocalPlayerController()` (false on every non-`PlayerController` such as `WillowMind`, and
  true on `PlayerController` only when `Player` is an `Engine.LocalPlayer`), **not** `IsLocalController()` and **not**
  an UnrealScript dispatch (`NATIVE_RUN_BEHAVIORS.md` and `run.rs` assumed `IsLocalController()`).
- **Correction 3 (`GearboxAnimDefinition.OnStart` / `OnServerStart` second step):** the step after behavior event
  activation does **not** advance due kernel threads (`NATIVE_RUN_BEHAVIORS.md` open question 3); it notifies the
  consumer actor's Kismet `Actor.GeneratedEvents` list (a no-op on base `SequenceEvent`, activating only matching
  `WillowSeqEvent_CustomEvent` entries).

## 1. Evidence

- **bl-sdk live reads:** none. No real-game session was granted.
- **Cooked-package census and script disassembly** (`research/script_disasm.py`, `tools/ghidra/class_layout.py` over
  all nine script packages: `Core`, `Engine`, `GameFramework`, `GearboxFramework`, `WillowGame`, `GFxUI`, `IpDrv`,
  `OnlineSubsystemSteamworks`, `AkAudio`):
  - exhaustive subclass census of `GearboxFramework.BehaviorSequenceCustomEnableCondition`;
  - exact enum values of `Engine.IInstanceData.EInstanceDataType`, `Engine.IInstanceData.EReplicationType`,
    `Engine.BehaviorBase.EBehaviorContext`, and `BehaviorSequenceEnableByMultipleConditions.EMultiConditionOperator`;
  - exact package membership and parameter order of `BehaviorBase.StaticGetAllBehaviorContexts`,
    `BehaviorBase.StaticGetBehaviorContext`, `Engine.InstanceDataHelper.GetFirstInstanceDataObject`,
    `Engine.InstanceDataHelper.GetAllInstanceDataObjects`, `GearboxFramework.GearboxAnimDefinition.OnStart` /
    `OnServerStart`, and `GearboxFramework.SpecialMoveComponent.CanPlayBehaviorData` / `RunBehaviors`;
  - script disassembly of `Engine.BehaviorBase.ApplyBehavior`, `WillowGame.IMissionObjective` implementers
    (`WillowInteractiveObject.GetObjectiveBit`, `WillowUsableItem.GetObjectiveBit`), and `Engine.IInstanceData`
    script overrides (`Controller`, `WillowPawn`, `WillowPlayerPawn`, `WillowAIPawn`, `WillowWeapon`, `ActionSkill`,
    `WillowVendingMachine`, `WillowInteractiveObject`, `WillowMind`, `WillowPlayerController`);
  - implementer census of `GearboxFramework.SpecialMoveInterface` (`GearboxPawn`, `WillowInteractiveObject`,
    `WillowPopulationPoint`, `WillowVehicle`).
- **Native analysis:** Ghidra 12.1.4 headless, read-only, under `tools/ue_lock.ps1`. Read:
  - `BehaviorKernel.IntializeBehaviorProviderForConsumer`, its duplicate-provider guard, pass-1/pass-2 registration,
    shared enable/disable routines, event activation and `Actor.GeneratedEvents` notification step, and
    `ProcessReplicatedBehaviorConsumerState` with its inner apply step and replicated-state snapshot helper;
  - every lifecycle virtual of `BehaviorSequenceCustomEnableCondition`, `BehaviorSequenceEnableByMultipleConditions`,
    and `BehaviorSequenceEnableByMission`, plus `MissionTracker.IsObjectiveBitSet` and the waypoint creation helper;
  - `BehaviorBase.RunBehaviors` and its per-behavior `ApplyBehavior` invoker;
  - `BehaviorBase.StaticGetAllBehaviorContexts`, `StaticGetBehaviorContext`, `InstanceDataHelper`
    `GetFirstInstanceDataObject` / `GetAllInstanceDataObjects` / `GetInstanceDataState`, and `IInstanceData` /
    `IMissionObjective` interface thunks;
  - `GearboxAnimDefinition.OnStart` / `OnServerStart`, `SequenceEvent` and `WillowSeqEvent_CustomEvent` behavior-event
    hooks;
  - `SpecialMoveComponent.CanPlayBehaviorData` / `RunBehaviors`, `Actor` pawn-getter virtuals on `WillowPawn`,
    `WillowAIPawn`, `WillowVehicle`, and `WillowInteractiveObject`, and `Controller` `IsLocalPlayerController` /
    `IsLocalController` virtuals on `WillowPlayerController` and `WillowMind`;
  - `WillowPawn.InitializeBehaviorProviders`, `WillowAIPawn.InitializeBehaviorProviders` (and both native
    `WillowAIPawn` subclasses plus `WillowPlayerPawn`), `DefaultHitRegion` list-membership search, and
    `StanceTypeDefinition.GetBehaviorProviderDefinition`.

## 2. Behavior kernel pass 2 (`pass2.rs`)

### 2.1 Exhaustive census of `BehaviorSequenceCustomEnableCondition` subclasses

Across all nine cooked script packages, the entire `BehaviorSequenceCustomEnableCondition` class hierarchy consists of
**three classes total**:

1. `GearboxFramework.BehaviorSequenceCustomEnableCondition` (abstract-in-practice base class declaring
   `LinkedBehaviorSequences` and `BehaviorKernelInstanceTagForTransientState`);
2. `WillowGame.BehaviorSequenceEnableByMission` (mission and objective condition);
3. `GearboxFramework.BehaviorSequenceEnableByMultipleConditions` (combinator holding `EnableConditions`, an array of
   `BehaviorSequenceCustomEnableCondition`, and `Operator`, a byte enum `EMultiConditionOperator` with values
   `0 = EMCL_OR`, `1 = EMCL_AND`, `2 = EMCL_MAX`).

No other subclass exists in the shipped game packages.

### 2.2 Base class `BehaviorSequenceCustomEnableCondition` lifecycle (UNVERIFIED)

Pass 2 of `IntializeBehaviorProviderForConsumer` calls two virtuals on each sequence's `CustomEnableCondition`:
**Link**, and if Link returns true, **AfterLink**. The kernel's shared sequence enable and disable routines call three
additional hooks on the sequence's own `CustomEnableCondition`: **BeforeEnable** (returns true to veto enabling a
currently disabled sequence), **BeforeDisable** (returns true to veto disabling a currently enabled sequence), and
**AlreadyEnabled** (called when enable is requested for an already enabled sequence). A further virtual **Evaluate**
returns whether a linked record currently satisfies the condition, and **Unlink** removes a linked record.

On base `BehaviorSequenceCustomEnableCondition`:

- **Link(handle, record):** fails (returns false) if `record` is null. Otherwise, if
  `BehaviorKernelInstanceTagForTransientState` differs from the running kernel's transient instance tag, clears
  `LinkedBehaviorSequences` and updates the tag. If `(handle, record)` is already present in `LinkedBehaviorSequences`,
  returns true without duplicating; otherwise appends `(handle, record)` and returns true.
- **AfterLink:** no-op.
- **Unlink:** removes `(handle, record)` from `LinkedBehaviorSequences`.
- **Evaluate, BeforeEnable, BeforeDisable:** return false (not satisfied / no veto).
- **AlreadyEnabled:** no-op.

### 2.3 `BehaviorSequenceEnableByMultipleConditions` (UNVERIFIED)

This class wraps a list of child conditions (`EnableConditions`) under `EMCL_OR` (0) or `EMCL_AND` (1). It does **not**
store records in its own `LinkedBehaviorSequences`; each child manages its own links and observer registrations, while
the wrapper intercepts transitions through the sequence's `BeforeEnable` and `BeforeDisable` hooks:

- **Link(handle, record):** iterates `EnableConditions` in index order, calling `Link(handle, record)` on every
  non-None child (ignoring each child's return value). Always returns **true** so the kernel proceeds to `AfterLink`.
- **AfterLink(handle, record):** iterates `EnableConditions` in index order; for each non-None child whose own
  `LinkedBehaviorSequences` contains `(handle, record)` (meaning that child's `Link` succeeded), calls that child's
  `AfterLink(handle, record)`.
- **Unlink(handle, record):** iterates `EnableConditions` in index order; for each non-None child whose own
  `LinkedBehaviorSequences` contains `(handle, record)`, calls that child's `Unlink(handle, record)`.
- **Evaluate(handle, record):** unconditionally returns **false**. (As a consequence, nesting a
  `BehaviorSequenceEnableByMultipleConditions` inside another would always evaluate that child as false: an outer
  `EMCL_AND` would veto enable and an outer `EMCL_OR` would not veto disable.)
- **BeforeEnable(handle, record) (true vetoes):**
  1. When `Operator == EMCL_AND`: walks `EnableConditions` in order; for each non-None child whose
     `LinkedBehaviorSequences` contains `(handle, record)`, calls that child's `Evaluate(handle, record)`. If **any**
     linked child returns false, immediately returns **true (veto)** without calling any child's `BeforeEnable`.
  2. When `Operator == EMCL_OR`, or after all linked children evaluated true under `EMCL_AND`: walks `EnableConditions`
     in order; for each non-None child linked to `(handle, record)`, calls that child's `BeforeEnable(handle, record)`
     (ignoring its return value). Always returns **false (allow)**.
- **BeforeDisable(handle, record) (true vetoes):**
  1. When `Operator == EMCL_OR`: walks `EnableConditions` in order; for each non-None child whose
     `LinkedBehaviorSequences` contains `(handle, record)`, calls that child's `Evaluate(handle, record)`. If **any**
     linked child returns true, immediately returns **true (veto)** without calling any child's `BeforeDisable`.
  2. When `Operator == EMCL_AND`, or after all linked children evaluated false under `EMCL_OR`: walks
     `EnableConditions` in order; for each non-None child linked to `(handle, record)`, calls that child's
     `BeforeDisable(handle, record)` (ignoring its return value). Always returns **false (allow)**.
- **AlreadyEnabled:** no-op.

**Interaction with child reactions:** during `AfterLink` (and on later mission notifications), each linked child
`BehaviorSequenceEnableByMission` evaluates its own verdict and asks the kernel to enable or disable the sequence
record. Because the kernel invokes `BeforeEnable` / `BeforeDisable` on the **sequence's** top-level
`CustomEnableCondition` (the `MultipleConditions` wrapper), `EMCL_AND` blocks enabling until every linked child
evaluates true and allows any false child to disable; `EMCL_OR` allows any true child to enable and blocks disabling
while any linked child still evaluates true.

### 2.4 Per-instance objectives (`LinkedObjective.bRememberItemsWithinObjective`, UNVERIFIED)

This settles `NATIVE_BEHAVIOR_KERNEL_PASS2.md` open question 3 ("the per-instance objective key") and `pass2.rs:299`:

- **Consumer interface:** `WillowGame.IMissionObjective`, which declares one UnrealScript function:
  `int GetObjectiveBit()`. Across all nine cooked script packages, only two classes implement `IMissionObjective`:
  `WillowGame.WillowInteractiveObject` and `WillowGame.WillowUsableItem`. Both implement `GetObjectiveBit()` as a
  single return of their `int ObjectiveBit` field.
- **Tracker bit check (`MissionTracker.IsObjectiveBitSet(MissionObjectiveDefinition Objective, int Bit)`):**
  - Returns false when `Objective == None`, when the mission record for `Objective.Outer` is absent from the tracker,
    when that mission's status is `NotStarted` or `Failed`, or when `Objective` has no valid index in the mission's
    objective list.
  - When the mission's status is `Active`, `RequiredObjectivesComplete`, `ReadyToTurnIn`, or `Complete`, returns
    whether `(ObjectiveProgress[idx] & Bit) != 0` (bitwise AND of the stored 32-bit progress word and `Bit`).
- **Verdict with per-instance bit (`BehaviorSequenceEnableByMission`):**
  - When `bIsObjectiveSpecific` is true and `LinkedObjective != None`:
    - The objective classifies as **Complete** if `IsMissionObjectiveComplete(LinkedObjective)` is true **or**
      (`Bit != 0` and `IsObjectiveBitSet(LinkedObjective, Bit)` is true).
    - Otherwise, it classifies as **Active** if `IsMissionObjectiveActive(LinkedObjective)` is true, else
      **NotStarted**.
    - That classification is tested against `ObjectiveStatesToLinkTo`, followed by `ObjectiveSetRestrictions` as
      already recorded in `NATIVE_BEHAVIOR_KERNEL_PASS2.md` section 2.4.
- **Reaction loop (`MissionReaction*`):**
  - When `LinkedObjective != None` and `LinkedObjective.bRememberItemsWithinObjective` is true, the reaction walks
    `LinkedBehaviorSequences` one entry at a time. For each entry, it resolves the consumer object from the behavior
    kernel, queries `WillowGame.IMissionObjective`, invokes `GetObjectiveBit()` (through script event dispatch on the
    object), evaluates the verdict with that `Bit`, and asks the kernel to enable (true) or disable (false) that
    record.
  - If the behavior kernel is absent, the consumer object cannot be resolved, or the consumer does **not** implement
    `IMissionObjective`, that entry is **skipped** (neither enabled nor disabled).
- **`Evaluate(handle, record)` on `BehaviorSequenceEnableByMission` (called by `MultipleConditions`):**
  - Resolves `MissionTracker` from the world's `WorldInfo.GRI` (None if missing, which yields false).
  - If `bIsObjectiveSpecific`, `LinkedObjective != None`, and `LinkedObjective.bRememberItemsWithinObjective` are all
    true: resolves the consumer from the kernel, queries `IMissionObjective`, and invokes `GetObjectiveBit()`. If any
    step fails (no kernel, unresolvable consumer, or no `IMissionObjective`), returns **false** immediately.
  - Otherwise evaluates the shared mission/objective verdict (passing `Bit = 0` when not per-instance) and returns it.

### 2.5 Waypoint hooks (`bCreateWaypoint`, UNVERIFIED) and Approved Hub Ruling R1

This settles `NATIVE_BEHAVIOR_KERNEL_PASS2.md` open question 3 ("the waypoint hooks' own work") and `pass2.rs:340`.
All three hooks on `BehaviorSequenceEnableByMission` run only on non-client net modes (`NetMode != NM_Client`) when
`bCreateWaypoint` is true, and **never veto** sequence activation or deactivation:

- **Shared waypoint creation (`CreateWaypoint(Actor)`):**
  1. If the actor is an `Engine.Pawn` (`GetAPawn() != None`) and either `Actor.bDeleteMe` or `Pawn.bIsDead` is set,
     returns immediately without creating a waypoint.
  2. Constructs a `WillowGame.MissionObjectiveWaypointComponent`, sets its `WaypointInfo.ObjectiveDef` to
     `LinkedObjective`, copies `ObjectiveSetRestrictions` onto it, attaches it to the actor (`AttachComponent`), and
     registers it with the world's `MissionTracker` under `LinkedMission`.
- **BeforeEnable(handle, record):** walks `LinkedBehaviorSequences` for every entry matching `handle`; for each entry
  whose sequence record is currently disabled, if `LinkedObjective != None` and the consumer resolves to an
  `Engine.Actor`, calls `CreateWaypoint(actor)`. Returns false (never vetoes).
- **BeforeDisable(handle, record):** walks `LinkedBehaviorSequences` for every entry matching `handle`; for each entry
  whose sequence record is currently enabled, if `LinkedObjective != None` and the consumer resolves to an
  `Engine.Actor`, scans `Actor.Components` for the first `WillowGame.MissionObjectiveWaypointComponent` whose
  `WaypointInfo.ObjectiveDef == LinkedObjective` and destroys/detaches it. Returns false (never vetoes).
- **AlreadyEnabled(handle):** if `LinkedObjective != None` and the consumer resolves to an `Engine.Actor`, scans
  `Actor.Components` for an existing `MissionObjectiveWaypointComponent` matching `LinkedObjective`; if none is
  present, calls `CreateWaypoint(actor)`.

**Hub Ruling R1 (approved 2026-12-04, decision `2026-12-04-48`; extends `2026-12-04-05`, `ParityMode::Off` only,
`Reference` unchanged, UNVERIFIED):** `MissionObjectiveWaypointComponent` is a HUD/compass presentation marker, and
none of the three `bCreateWaypoint` hooks can ever veto sequence enable/disable or change mission/objective state.
In headless `ParityMode::Off`, skipping `MissionObjectiveWaypointComponent` creation, registration, and destruction
in `BeforeEnable` / `BeforeDisable` / `AlreadyEnabled` is approved when presentation stand-ins are enabled, logging
each skipped waypoint hook as a presentation stand-in under `2026-12-04-05` (and returning `LayerAbsent` when
presentation stand-ins are disabled). This unblocks sequences with `bCreateWaypoint == true` (such as the Fire target
dummy's `FireDamage`, `AmpDamage`, and `Slagged` sequences) without constructing HUD waypoint components.

### 2.6 `WorldInfo == None`, running providers, and complete `pass2.rs` disposition

- **`WorldInfo == None` (`pass2.rs:276`):** in the native binary, `BehaviorSequenceEnableByMission`'s `Link` reads the
  net mode from the global world's persistent level (`GWorld`'s level `WorldInfo.NetMode`), and `AfterLink` fetches
  `WorldInfo` from `GWorld`'s `GetWorldInfo()` (not from `consumer.WorldInfo`). When `GWorld` or its `WorldInfo` is
  null, `AfterLink` does nothing (no tracker -> condition is linked, never registered, sequence remains as pass 1 left
  it). In the port, if `consumer.WorldInfo` is `None`, the implementer should check a VM/world-level `WorldInfo` if
  available; if no `WorldInfo` exists at all, treat as "no tracker" (after confirming non-client or keeping `NotRead`
  only if net mode is genuinely unknowable without a `WorldInfo`).
- **Running / lent-out provider (`pass2.rs:360`):** in the native engine, sequence state records live directly on the
  consumer's process list and are never lent out while a behavior runs. Re-entrant pass-2 registration or condition
  re-evaluation reads and updates each sequence record's enabled bit in place (a running thread whose sequence becomes
  disabled finishes its current behavior and ends at the next behavior boundary, `NATIVE_BEHAVIOR_POPULATION.md` G1).
  Therefore `pass2.rs:360` is a **port borrow-structure artifact** from temporarily moving a `Provider` out of
  `Process.providers` while running. Storing per-sequence activation flags on `Process` (outside the borrowed execution
  view) removes this `NotRead` completely.

| `pass2.rs` site | Native / port cause | Disposition after this note |
|---|---|---|
| `:296`, `:317`, `:396`, `:437`, `:580` | Unloaded condition / tracker / objective / mission | **Keep** (port write-free preflight boundary: a store load is a write) |
| `:241`, `:259` | `Role` missing enum or `ROLE_Authority` | **Keep** (port schema guard; no hardcoded constants) |
| `:276` | `consumer.WorldInfo == None` | **Settled (§2.6):** use world-level `WorldInfo` if present; if absent, `AfterLink` is a no-op (keep `NotRead` only if net mode cannot be read without a `WorldInfo`) |
| `:360` | Linked record whose provider is lent out / running | **Settled (§2.6):** port borrow artifact; keep sequence activation bits readable/writable on `Process` during execution |
| `:399` (`other_condition`) | Non-`BehaviorSequenceEnableByMission` condition class | **Settled (§2.1–2.3):** implement base `BehaviorSequenceCustomEnableCondition` and `BehaviorSequenceEnableByMultipleConditions`; keep `NotRead` only for unexpected synthetic/unrecognized subclasses |
| `:299` (`PER_INSTANCE`) | `LinkedObjective.bRememberItemsWithinObjective` | **Settled (§2.4):** implement `IMissionObjective.GetObjectiveBit()` + `IsObjectiveBitSet` per-record verdict |
| `:340` (`WAYPOINT`) | `bCreateWaypoint` state transition | **Settled (§2.5):** pure HUD waypoint hook, never vetoes; close via **Approved Hub Ruling R1 (`2026-12-04-48`)** (presentation stand-in under `2026-12-04-05`) |

## 3. Out-of-kernel runner, `Engine.IInstanceData`, anim events, and `CanPlayBehaviorData` (`run.rs`)

### 3.1 `BehaviorBase.RunBehaviors` and `NextExecutionDelayTime` (UNVERIFIED)

This closes `NATIVE_RUN_BEHAVIORS.md` open question 1 and removes `run.rs:358` and `run.rs:407`:

- `BehaviorBase.RunBehaviors` allocates one stack-local `BehaviorKernelInfo` with every field zeroed except
  `bIsInitialRunOfThisBehavior = true`.
- On each loop iteration, it copies `EventData` and invokes the non-None behavior's UnrealScript `ApplyBehavior` event
  with `(SelfObject, out KernelInfo, Instigator, OtherParticipant, EventDataCopy)`. The `out` copy-back writes any
  changes made by `ApplyBehavior` (including `NextExecutionDelayTime`) back into the stack-local `BehaviorKernelInfo`,
  so later behaviors in the same list observe them.
- **After the loop ends, `BehaviorBase.RunBehaviors` returns immediately and discards the stack-local
  `BehaviorKernelInfo`.** `NextExecutionDelayTime` is **never read, stored, or acted upon** by `RunBehaviors`. No
  timer, wait, or kernel thread is scheduled.
- Consequence for `run.rs`: remove both the preflight requirement that `BehaviorKernelInfo` declare
  `NextExecutionDelayTime` solely to detect waits (`:358`) and the post-dispatch refusal when
  `NextExecutionDelayTime != 0.0` (`:407`).

### 3.2 `Engine.IInstanceData` and `Engine.InstanceDataHelper` (UNVERIFIED)

This closes `NATIVE_RUN_BEHAVIORS.md` open question 2, `NATIVE_BEHAVIOR_CONTEXT.md` "Not read yet", and `run.rs:535` /
`run.rs:596`:

- **Exact packages:** both `IInstanceData` and `InstanceDataHelper` live in **`Engine`** (`Engine.IInstanceData`,
  `Engine.InstanceDataHelper`), not `GearboxFramework`.
- **Entry enum (`Engine.IInstanceData.EInstanceDataType`):**
  `0 = IDT_Bool`, `1 = IDT_Int`, `2 = IDT_Float`, `3 = IDT_Vector`, `4 = IDT_Object`, `5 = IDT_ActorComponent`,
  `6 = IDT_Actor`, `7 = IDT_ActorTemplate`, `8 = IDT_String`, `9 = IDT_Switch`, `10 = IDT_PickupTemplate`,
  `11 = IDT_CustomHead`, `12 = IDT_CustomSkin`, `13 = IDT_MAX`.
- **The three object-bearing entry kinds and their fields in `Engine.IInstanceData.InstanceDataUnion`:**
  - `IDT_Object` (4): reads `InstanceDataUnion.Object` (`Object`);
  - `IDT_Actor` (6): reads `InstanceDataUnion.Object` (`Object`);
  - `IDT_ActorComponent` (5): reads `InstanceDataUnion.ComponentData.Component` (`ActorComponent`).
  - All other `EInstanceDataType` values (0–3 and 7–12) are non-object-bearing and ignored by object extraction.
- **How native code queries `Engine.IInstanceData`:**
  - The native first queries the object for `Engine.IInstanceData`. If the object does not implement
    `Engine.IInstanceData`, the query yields no entries.
  - Otherwise, the C++ interface thunk invokes the UnrealScript method
    **`bool GetInstanceData(name DataName, out array<InstanceDataUnion> InstanceData)`** on the object via normal
    script event dispatch (`ProcessEvent`), passing an empty local `InstanceData` array.
  - In cooked packages, `GetInstanceData` is implemented in UnrealScript across `Engine.Controller`, `WillowPawn`,
    `WillowPlayerPawn`, `WillowAIPawn`, `WillowWeapon`, `ActionSkill`, `DeathtrapActionSkill`, `ScorpioActionSkill`,
    `WillowInteractiveObject`, `WillowVendingMachine`, `WillowMind`, `WillowPlayerController`, `WillowItem`,
    `WillowProjectile`, `WillowVehicle`, `WillowPopulationPoint`, `BehaviorVolume`, `Perch`, and `TravelStation`.
    These script overrides synthesize entries for well-known names (such as `BodyMesh`, `FirstPersonMesh`, `Weapon`,
    `Controller`, `ActionSkill`, `ActionSkillTarget`, `PlayerMaster`, `ObjectMesh`) and fall back to
    `Engine.InstanceDataHelper.GetInstanceDataState`.
- **`Engine.InstanceDataHelper.GetInstanceDataState`:** parameters `(InstanceDataSet State, name DataName, out
  array<InstanceDataUnion> InstanceData)`:
  - Walks `State.Data` (`array<InstanceDataUnion>`) in index order.
  - For every entry whose `Name` equals `DataName` (exact name and numeric suffix match), **appends** a copy of that
    `InstanceDataUnion` to `InstanceData` (**without clearing `InstanceData` first**).
  - Returns **true** if at least one entry matched, else **false**.
- **Exact extraction rules for all three callers (note the subtle differences!):**
  1. **`BehaviorBase.StaticGetAllBehaviorContexts`** (shared by `StaticGetBehaviorContext`, `GetBehaviorContext`, and
     `GetBehaviorContextInterface`):
     - When `InstancedDataContextName` is non-None and the base object implements `Engine.IInstanceData`: calls
       `GetInstanceData(InstancedDataContextName, localEntries)`.
     - **Only when `GetInstanceData` returns true** and `localEntries` is non-empty: scans **every** entry in
       `localEntries` in order. For each entry with `Type` in `IDT_Object` or `IDT_Actor`, appends `entry.Object`; for
       `IDT_ActorComponent`, appends `entry.ComponentData.Component`. **Appends even when the extracted object
       reference is `None`**, and marks the return value **true** once any object-bearing entry is seen. Non-object
       entry types are skipped.
     - `StaticGetBehaviorContext` (and `GetBehaviorContext`) invokes `StaticGetAllBehaviorContexts` with an empty local
       array and returns `localContexts[0]` when it returned true and `localContexts` is non-empty, else `None`.
  2. **`Engine.InstanceDataHelper.GetFirstInstanceDataObject`** `(Object ContextObj, name DataName, optional Object
     DefaultValue)`:
     - Returns `DefaultValue` if `DataName == None`, `ContextObj == None`, or `ContextObj` does not implement
       `Engine.IInstanceData`.
     - Otherwise calls `GetInstanceData(DataName, localEntries)`.
     - **Only when `GetInstanceData` returns true** and `localEntries` is non-empty: inspects **index 0 only**
       (`localEntries[0]`) — it does **not** scan later entries!
       - If `localEntries[0].Type` is `IDT_Object` or `IDT_Actor`: returns `localEntries[0].Object` (even if `None`,
         replacing `DefaultValue`).
       - If `localEntries[0].Type` is `IDT_ActorComponent`: returns `localEntries[0].ComponentData.Component` (even if
         `None`, replacing `DefaultValue`).
       - Otherwise (index 0 has a non-object type): returns `DefaultValue`.
  3. **`Engine.InstanceDataHelper.GetAllInstanceDataObjects`** `(Object ContextObj, name DataName, out array<Object>
     InstanceDataObjects)` (companion native):
     - Returns false if `DataName == None`, `ContextObj == None`, or `ContextObj` does not implement
       `Engine.IInstanceData`.
     - Otherwise calls `GetInstanceData(DataName, localEntries)` (ignoring its boolean return value), scans every entry
       in `localEntries` in order, extracts `Object` (`IDT_Object` / `IDT_Actor`) or `ComponentData.Component`
       (`IDT_ActorComponent`), **skips `None` references**, appends non-None objects to `InstanceDataObjects`
       (without clearing it first), and returns true iff at least one non-None object was appended.

### 3.3 `StaticGetAllBehaviorContexts`: append semantics and parameter-order correction (UNVERIFIED)

This settles `run.rs:565` and corrects a bug in `NATIVE_BEHAVIOR_CONTEXT.md` and `run.rs`:

- **Does not clear `Contexts`:** neither the exec thunk nor the worker clears the caller's `out array<Object> Contexts`
  array before resolving. Both the plain path (`InstancedDataContextName == None`) and the named `IInstanceData` path
  **append** every produced object onto whatever `Contexts` already contains.
- **Parameter-order correction (critical):** `NATIVE_BEHAVIOR_CONTEXT.md` (summary table) mistakenly listed
  `out array<Object> Contexts` last, and `run.rs:560` copied that (`Contexts` at index 6, `ContextData` at index 1).
  In `Engine.upk`, in `BehaviorBase.ApplyBehavior` bytecode, and in `execStaticGetAllBehaviorContexts`, the actual
  declaration order is:

  `StaticGetAllBehaviorContexts(Object DebugCaller, out array<Object> Contexts, BehaviorContextData ContextData,`
  `Object SelfObject, Object MyInstigatorObject, Object OtherEventParticipantObject,`
  `optional BehaviorParameters EventData)`

  That is: **0 = `DebugCaller`, 1 = `Contexts` (out), 2 = `ContextData`, 3 = `SelfObject`, 4 = `MyInstigatorObject`,
  5 = `OtherEventParticipantObject`, 6 = `EventData`**. The implementer must fix `run.rs`'s parameter indices to match
  the cooked declaration.

### 3.4 `GearboxAnimDefinition.OnStart` and `OnServerStart` (UNVERIFIED)

This closes and corrects `NATIVE_RUN_BEHAVIORS.md` open question 3 and removes `run.rs:146`:

- **Exact package:** `GearboxFramework.GearboxAnimDefinition` (not `Engine`).
- **Exact behavior of `OnStart` and `OnServerStart`** (each taking `BehaviorConsumerHandle ConsumerHandle`): queries
  the anim definition's `BehaviorProviderDefinition` through its `IBehaviorProvider` getter and returns immediately
  when the behavior kernel is absent, the provider is `None`, or `ConsumerHandle` does not name a live consumer
  process. Otherwise it first activates the behavior event named `OnStart` (or `OnServerStart`) with link id `-1`, no
  instigator, no other participant, and empty event data on that consumer **for that provider only** (the exact same
  kernel event-activation path used by `AIClassDefinition.OnSpawned`, `ActionSkill.OnTimerEvent`, and
  `BehaviorKernel.ActivateBehaviorEventFromScript`). It then resolves the consumer as an `Engine.Actor` and, when
  `Actor.GeneratedEvents` (`array<SequenceEvent>`) is non-empty, walks each non-`None` `SequenceEvent` in index order
  and invokes its C++ behavior-event virtual with `(actor, eventName, linkId = -1)` (an empty no-op on base
  `Engine.SequenceEvent` and non-overriding subclasses such as `SeqEvent_PopulatedActor`, and activating Kismet via
  `CheckActivate(actor, None, false, ...)` on `WillowGame.WillowSeqEvent_CustomEvent` when `EventName == eventName`).
  This step does **not** advance due behavior-kernel threads (correcting `NATIVE_RUN_BEHAVIORS.md`).

### 3.5 `SpecialMoveComponent.CanPlayBehaviorData` `PlayLocal` (UNVERIFIED)

This closes `run.rs:690`, `:704`, `:721` and corrects `NATIVE_RUN_BEHAVIORS.md` section 4:

- **Owner actor (`SMI`):** `CanPlayBehaviorData` checks that `SMI` is non-None and calls `SMI`'s C++ `GetActor()`
  method to obtain the owning `Engine.Actor` (on `WillowInteractiveObject` and the other `SpecialMoveInterface`
  implementers — `GearboxPawn`, `WillowPopulationPoint`, `WillowVehicle` — `GetActor()` returns the implementing actor
  itself).
- **`PlayServer` / `PlayClient`:** reads `owner.WorldInfo.NetMode`; `PlayServer` matches `NetMode != NM_Client`, and
  `PlayClient` matches `NetMode == NM_Client`.
- **`PlayLocal` — owner-to-pawn step (closes `:690`):** calls the C++ virtual `Actor.GetAPawn()` on the owner actor:
  - On every `Engine.Pawn` subclass (including `GearboxPawn`, `WillowPawn`, `WillowAIPawn`, `WillowPlayerPawn`, and
    `WillowVehicle`, since `Vehicle` extends `Pawn`), `GetAPawn()` returns `this`.
  - On every non-`Engine.Pawn` actor (including `WillowInteractiveObject` and `WillowPopulationPoint`), `GetAPawn()`
    returns `None`, so `PlayLocal` evaluates to **false**.
- **`PlayLocal` — controller check (closes `:704`, `:721`; corrects `NATIVE_RUN_BEHAVIORS.md` and `run.rs`):**
  - If the pawn is non-None and `Pawn.Controller` is non-None, native `CanPlayBehaviorData` calls the direct C++
    virtual **`Controller.IsLocalPlayerController()`** — **not** `IsLocalController()`, and **not** through
    UnrealScript `ProcessEvent`!
  - On `Engine.Controller` and non-`PlayerController` subclasses (including `WillowMind`), `IsLocalPlayerController()`
    unconditionally returns **false**. (In contrast, `IsLocalController()` returns true for AI controllers on authority
    or standalone worlds!)
  - On `Engine.PlayerController` (including `WillowPlayerController`), `IsLocalPlayerController()` returns **true iff
    `Player != None` and `Player` is an `Engine.LocalPlayer`** (pure read-only check, zero side effects).
- `CanPlayBehaviorData` returns true iff `PlayServer` is true while not on a client, or `PlayClient` is true on a
  client, or `PlayLocal` is true while `local_player` is true.
- Side check on `SpecialMoveComponent.RunBehaviors(SMBehaviors)`: the native loop re-reads `SMBehaviors.Length` on
  each iteration (though the passed-in array parameter is a value copy from the caller unless mutated via alias), calls
  `CanPlayBehaviorData` per entry, and passes `SMI.GetActor()` as `SelfObject` with None/empty remaining arguments to
  `BehaviorBase.RunBehaviors`.

### 3.6 Complete `run.rs` `not_read` disposition

| `run.rs` site | Native / port cause | Disposition after this note |
|---|---|---|
| `:146` (`GearboxAnimDefinition.OnStart` / `OnServerStart`) | Unread second kernel step | **Settled (§3.4):** bind on `GearboxFramework.GearboxAnimDefinition` only; run kernel event activation, then check `Actor.GeneratedEvents` (no-op when empty or no `WillowSeqEvent_CustomEvent`; `LayerAbsent` Kismet if matching `WillowSeqEvent_CustomEvent` present) |
| `:249` | `ApplyBehavior` code not loaded (read-only preflight) | **Keep** (port write-free preflight boundary) |
| `:358`, `:407` (`NextExecutionDelayTime`) | Unread wait handling in `RunBehaviors` | **Removed (§3.1):** `NextExecutionDelayTime` is discarded after the loop and never schedules a wait |
| `:535`, `:596` (`IInstanceData` entry layout) | Unread `IInstanceData` dispatch and entry kinds | **Settled (§3.2):** bind `Engine.InstanceDataHelper.GetFirstInstanceDataObject` (drop `GearboxFramework` alias) and `GetInstanceDataState`; dispatch script `GetInstanceData` and extract `IDT_Object`/`IDT_Actor` (`Object`) and `IDT_ActorComponent` (`ComponentData.Component`) |
| `:565` (`StaticGetAllBehaviorContexts` non-empty `Contexts`) | Whether `Contexts` is cleared + parameter index bug | **Settled (§3.3):** append without clearing, and **fix parameter order** (`Contexts` is index 1, `ContextData` is 2, objects are 3..5, `EventData` is 6) |
| `:641`, `:649` (`NetMode` enum) | Missing enum / `NM_Client` | **Keep** (port schema guard) |
| `:690`, `:704`, `:721` (`CanPlayBehaviorData` `PlayLocal`) | Non-pawn owner + `IsLocalController` dispatch | **Removed (§3.5):** non-`Engine.Pawn` owner gives false; controller test is direct read-only `IsLocalPlayerController()` (`PlayerController` with `Player` of class `Engine.LocalPlayer`, false on `WillowMind` / other controllers) |

## 4. Pawn behavior providers, AI pawn override, repeat registration, and replicated state (`pawn_providers.rs`)

### 4.1 `WillowAIPawn.InitializeBehaviorProviders` (UNVERIFIED)

This settles `pawn_providers.rs:284` (`AI_PAWN`) and refines `NATIVE_BEHAVIOR_POPULATION.md` section F:

- `WillowPawn.InitializeBehaviorProviders` and `WillowAIPawn.InitializeBehaviorProviders` share the same exec thunk,
  which dispatches through the pawn's C++ virtual.
- `WillowPlayerPawn` inherits `WillowPawn`'s virtual unchanged; both native subclasses of `WillowAIPawn` inherit
  `WillowAIPawn`'s virtual unchanged.
- **`WillowAIPawn`'s exact body:** First checks the authority-without-controller gate: when `Actor.Role ==
  ROLE_Authority` and `Pawn.Controller` is `None`, it returns immediately without doing anything (not even registering
  the consumer or setting `ConsumerHandle`). Otherwise (`Role != ROLE_Authority` or `Controller` non-`None`), it calls
  `WillowPawn.InitializeBehaviorProviders()` (which registers the consumer, registers the `BodyClass` /
  `InstanceDataState` providers, and applies `ReplicatedBehaviorConsumerState` if `bNeedToApplyThisState` is set —
  only when `ConsumerHandle.PID == -1`). Then, unconditionally (even if `ConsumerHandle.PID` was already non-`-1`
  beforehand), whenever `WillowAIPawn.AIClass` is non-`None`, it hands `AIClass.BehaviorProviderDefinition` (declared
  on `WillowCharacterClassDefinition`) and — if `AIClass.AIDef` is non-`None` —
  `AIClass.AIDef.BehaviorProviderDefinition` (declared on `GearboxFramework.AIDefinition`) to
  `IntializeBehaviorProviderForConsumer(ConsumerHandle, ...)`.

### 4.2 Duplicate provider registration and deferred branch in `IntializeBehaviorProviderForConsumer` (UNVERIFIED)

This settles `NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md` open question 2 ("the provider step's second branch" and "a
definition handed over twice") and removes the `provider_twice` refusal in `pawn_providers.rs:324`:

- Inside `IntializeBehaviorProviderForConsumer(ConsumerHandle, ProviderDef)`, after checking that the kernel exists,
  `ProviderDef != None`, `ProviderDef.BehaviorSequences` is non-empty, and the consumer process is live, the kernel
  checks whether **`ProviderDef` is already registered on this consumer process**:
  - **Not yet registered:** creates the sequence state records, runs pass 1 (`bEnabledOnSpawn`), and runs pass 2
    (`CustomEnableCondition`).
  - **Already registered on this consumer:** does **not** duplicate the provider and does **not** error. If the
    consumer process has pending deferred registrations (its deferred count is non-zero), it removes one deferred
    registration entry for `(ConsumerHandle, ProviderDef)` and decrements the count; otherwise it is a **silent
    no-op**.
- **Consequences:**
  - `WillowPawn.InitializeBehaviorProviders` handing `DefaultHitRegion.BehaviorProviderDefinition` in step (a) and
    again in step (b) (`HitRegionList`) is harmlessly idempotent: the second call is a no-op!
  - Calling `WillowAIPawn.InitializeBehaviorProviders` when `ConsumerHandle.PID` is already valid (or if `AIClass`
    and `BodyClass` share a provider definition) is likewise idempotent.

### 4.3 `ReplicatedBehaviorConsumerState` apply step (UNVERIFIED)

This settles `NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md` open question 2 ("the replicated-state apply step") and
`pawn_providers.rs:337` (`APPLY_REPLICATED`):

- **Deterministic replication bit index assignment:** when a consumer process is created (`RegisterBehaviorConsumer`),
  it starts in deterministic-registration mode with next replication bit index `0`. While in deterministic mode (until
  `BehaviorKernel.BeginNondeterministicProviderRegistration` clears the flag), each sequence record created by
  `IntializeBehaviorProviderForConsumer` receives the next bit index `0..31` (saturating at `32`, meaning "not
  replicated"); once non-deterministic mode begins, every newly created sequence record receives `32` (not replicated).
- **Entry (`BehaviorKernel.ProcessReplicatedBehaviorConsumerState(ConsumerHandle, State)`):**
  - Returns **true** (keep `bNeedToApplyThisState` set) if the behavior kernel is absent, `ConsumerHandle.PID == -1`,
    or the consumer process is not live.
  - Otherwise runs the inner apply step below and returns **false** (clears `bNeedToApplyThisState` when called from
    `WillowPawn.InitializeBehaviorProviders` step 3).
- **Inner apply step (reads `ReplicatedBehaviorConsumerState`: `bIsProcessSuspended`, `BehaviorSequenceEnabledFlags`):**
  1. **Sequence enable bitmask:** walks every sequence record of the consumer process in registration order. For each
     record with replication bit index `< 32`, computes `desired` as whether bit `bit_index` of
     `BehaviorSequenceEnabledFlags` is set (`((BehaviorSequenceEnabledFlags >> bit_index) & 1) != 0`).
     If `desired` differs from the record's current enabled bit:
     - when currently disabled (`desired == true`), calls the kernel's shared **enable** routine (same as pass 1 /
       `ChangeBehaviorSequenceActivationStatus` Enable: runs `BeforeEnable` veto hook, mutex disable, sets enabled bit,
       updates replicated snapshot, fires `OnBehaviorSequenceEnabled`);
     - when currently enabled (`desired == false`), calls the kernel's shared **disable** routine (same as
       `ChangeBehaviorSequenceActivationStatus` Disable: runs `BeforeDisable` veto hook, fires
       `OnBehaviorSequenceDisabled`, clears enabled bit, updates replicated snapshot).
     Records with bit index `>= 32` are untouched.
  2. **Process suspension:**
     - If `bIsProcessSuspended` is false and the process is currently suspended: transitions process state to running
       and calls the replicated-state snapshot helper.
     - If `bIsProcessSuspended` is true and the process is currently running: transitions process state to suspended
       and calls the replicated-state snapshot helper.
- **Replicated-state snapshot helper:** on non-client net modes (`NetMode != NM_Client`), fetches the consumer's
  `ReplicatedBehaviorConsumerState` through `IBehaviorConsumer`, writes the process's current 32-bit enabled-sequence
  mask into `BehaviorSequenceEnabledFlags` and `(state == suspended)` into `bIsProcessSuspended`, and marks the
  consumer actor net-dirty (no-op on `NM_Client` or when no world exists).

### 4.4 Confirmation of previously fitted items in `pawn_providers.rs` (UNVERIFIED)

Both items previously noted as fitted in `NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md` and `pawn_providers.rs:20-24` are
now directly confirmed from native code:

1. **`DefaultHitRegion` membership in `HitRegionList` (step 2.1a):** confirmed exact. The native calls a linear
   pointer-equality search over `BodyClass.HitRegionList` for `BodyClass.DefaultHitRegion` before handing over
   `DefaultHitRegion.BehaviorProviderDefinition`.
2. **`ScrapedStances` interface getter (step 2.1c):** confirmed exact. `StanceTypeDefinition`'s
   `IBehaviorProvider.GetBehaviorProviderDefinition()` returns its own `BehaviorProviderDefinition` field directly.

### 4.5 Complete `pawn_providers.rs` `not_read` disposition

| `pawn_providers.rs` site | Native / port cause | Disposition after this note |
|---|---|---|
| `:104` (`RECEIVER_NOT_LOADED`, `NOT_LOADED`) | Unloaded receiver or referenced definition | **Keep** (port write-free preflight boundary: a store load is a write) |
| `:284` (`AI_PAWN`) | `WillowAIPawn.InitializeBehaviorProviders` | **Settled (§4.1):** implement `Role == ROLE_Authority` and `Controller == None` gate, `WillowPawn` part, then `AIClass` and `AIClass.AIDef` providers |
| `:324` (`provider_twice`) | Repeat provider on one consumer | **Removed (§4.2):** repeat registration on one consumer is idempotent (no-op when no deferred registration is pending) |
| `:337` (`APPLY_REPLICATED`) | `ReplicatedBehaviorConsumerState.bNeedToApplyThisState` | **Settled (§4.3):** implement deterministic bit-index tracking (`0..31` until `BeginNondeterministicProviderRegistration`, else `32`) and `ProcessReplicatedBehaviorConsumerState` apply step |

## 5. Strict `ParityMode::Off` implementer contracts

Every rule below applies to `ParityMode::Off` only (`ParityMode::Reference` unchanged). All rules remain `UNVERIFIED`
in the running game until live checks confirm them. All preflight checks are write-free and load-free, checking
residency only on dereferenced objects (never pre-loading unreachable branches); any refusal raised after an earlier
provider registration, sequence toggle, or script callback (`GetObjectiveBit`, `GetInstanceData`,
`OnBehaviorSequenceEnabled`/`Disabled`, `ApplyBehavior`) has already mutated state must carry `after_partial_writes`.

### 5.1 Pass 2 (`ow-behavior` `kernel::natives::pass2` + `ow-mission` `MissionConditions`)

1. **Condition hierarchy admission:**
   - Accept `GearboxFramework.BehaviorSequenceCustomEnableCondition` (base),
     `WillowGame.BehaviorSequenceEnableByMission`, and
     `GearboxFramework.BehaviorSequenceEnableByMultipleConditions` (checking `EnableConditions` array and `Operator`
     enum with `EMCL_OR` / `EMCL_AND` resolved by enum name, never hardcoded constants).
   - Keep `NotRead` only for any unrecognized condition subclass, and keep load-free preflight `NotRead` for any
     unloaded condition, child condition, tracker, mission, or objective.
   - Check `BeforeEnable` / `BeforeDisable` / `AlreadyEnabled` hooks on the **sequence's** top-level
     `CustomEnableCondition` inside the shared enable/disable kernel routines (so `MultipleConditions` vetoes work on
     initial pass 2, later mission notifications, script `ChangeBehaviorSequenceActivationStatus`, and replicated
     apply).
2. **Per-instance objectives (`bRememberItemsWithinObjective`):**
   - Extend the `MissionConditions` service trait with a read-only `objective_bit_set(vm, objective, bit) -> bool`
     query matching `MissionTracker.IsObjectiveBitSet` (§2.4).
   - In write-free preflight, if a consumer does not implement `WillowGame.IMissionObjective`, no script call is needed
     (reaction skips the record; `Evaluate` returns false). When a consumer implements `IMissionObjective`, dispatch
     `GetObjectiveBit()` (or for write-free preflight, validate that `GetObjectiveBit` is loaded and on the read-only
     stock `WillowInteractiveObject` / `WillowUsableItem` body returning `ObjectiveBit`, or execute during commit with
     `after_partial_writes` marking on refusal).
3. **Waypoints (`bCreateWaypoint`, approved Hub Ruling R1, decision `2026-12-04-48`):**
   - When `bCreateWaypoint` is true and presentation stand-ins are enabled in headless `Off`, skip
     `MissionObjectiveWaypointComponent` creation, registration, and destruction, and log each skipped hook as a
     presentation stand-in (`2026-12-04-05`). When presentation stand-ins are disabled, return `LayerAbsent` ("HUD
     waypoint components").
4. **Re-entrant running provider (`linked_states`) and `WorldInfo == None`:**
   - Keep per-sequence activation flags on `Process` outside the lent-out execution handle so `linked_states` and
     enable/disable never fail because a provider is running.
   - For `consumer.WorldInfo == None`, fall back to a world-level `WorldInfo` if the VM provides one; if none exists,
     link without registering (no tracker) when net mode is known non-client.

### 5.2 Out-of-kernel runner, `IInstanceData`, anim events, and `CanPlayBehaviorData` (`ow-behavior` `kernel::run`)

1. **`BehaviorBase.RunBehaviors`:** remove the `NextExecutionDelayTime` preflight check (`:358`) and post-dispatch
   refusal (`:407`). Keep the shared `BehaviorKernelInfo` copy-back across elements of the list and discard it on
   return.
2. **`StaticGetAllBehaviorContexts` parameter-order fix + append semantics:**
   - Fix parameter indices to **0 = `DebugCaller`, 1 = `Contexts` (out), 2 = `ContextData`, 3 = `SelfObject`,
     4 = `MyInstigatorObject`, 5 = `OtherEventParticipantObject`, 6 = `EventData`**.
   - Append resolved objects to the existing `Contexts` array instead of refusing non-empty `Contexts`.
3. **`Engine.IInstanceData` and `Engine.InstanceDataHelper`:**
   - Bind `Engine.InstanceDataHelper.GetFirstInstanceDataObject` (remove the non-existent `GearboxFramework` alias),
     `Engine.InstanceDataHelper.GetAllInstanceDataObjects`, and `Engine.InstanceDataHelper.GetInstanceDataState`.
   - Resolve `IDT_Object`, `IDT_ActorComponent`, and `IDT_Actor` by name from `Engine.IInstanceData.EInstanceDataType`
     (no hardcoded constants).
   - On a non-None `InstancedDataContextName` / `DataName` where the base/context object implements
     `Engine.IInstanceData`, call the object's `GetInstanceData(DataName, out InstanceData)` via `vm.call` (with an
     empty local `InstanceData` array, applying partial-writes marking if a script call fails after writes).
   - Apply the exact extraction semantics of §3.2:
     - `StaticGetAllBehaviorContexts` / `StaticGetBehaviorContext`: only when `GetInstanceData` returns true, scan all
       entries, append `Object` (`IDT_Object` / `IDT_Actor`) or `ComponentData.Component` (`IDT_ActorComponent`),
       including `None` references;
     - `GetFirstInstanceDataObject`: only when `GetInstanceData` returns true and `entries` is non-empty, inspect
       **entry 0 only** and return `Object` / `ComponentData.Component` (even if `None`), else `DefaultValue`;
     - `GetAllInstanceDataObjects`: ignore `GetInstanceData`'s bool return, scan all entries, skip `None` references,
       append non-None objects to the out array without clearing, and return whether any non-None object was appended.
4. **`GearboxFramework.GearboxAnimDefinition.OnStart` / `OnServerStart`:**
   - Bind only under `GearboxFramework.GearboxAnimDefinition.OnStart` and
     `GearboxFramework.GearboxAnimDefinition.OnServerStart` (drop the non-existent `Engine` aliases).
   - Preflight: check receiver's `BehaviorProviderDefinition`, kernel presence, live consumer process, and consumer's
     `Actor.GeneratedEvents` (if non-empty and any non-None entry is a `WillowSeqEvent_CustomEvent` whose `EventName`
     matches `OnStart` / `OnServerStart`, return `LayerAbsent` for Kismet sequence-event activation; if any entry is an
     unread custom `SequenceEvent` subclass not known to inherit base `SequenceEvent`'s no-op, return `NotRead`).
   - Commit: activate `OnStart` / `OnServerStart` (link id `-1`, no payload) on the definition's
     `BehaviorProviderDefinition` for that consumer.
5. **`SpecialMoveComponent.CanPlayBehaviorData` `PlayLocal`:**
   - Replace the `is_pawn` refusal and `IsLocalController` VM-call path with the direct read-only native check (§3.5):
     - owner not an `Engine.Pawn` subclass -> `PlayLocal` is `false`;
     - owner `Pawn.Controller` is `None` or not an `Engine.PlayerController` subclass -> `PlayLocal` is `false`;
     - `PlayerController.Player` is non-None and an `Engine.LocalPlayer` subclass -> `PlayLocal` is `true`, else
       `false`.
   - Keep `READ_ONLY_QUERIES` removed from `CanPlayBehaviorData` (no `vm.call` is performed).

### 5.3 Pawn behavior providers (`ow-behavior` `kernel::natives::pawn_providers` + `kernel::natives`)

1. **`WillowAIPawn.InitializeBehaviorProviders`:**
   - Remove the `AI_PAWN` refusal. When the receiver is a `WillowAIPawn` (or subclass):
     - Preflight `Role` (enum-resolved `ROLE_Authority`) and `Controller` on the pawn; if `Role == ROLE_Authority` and
       `Controller == None`, return with zero writes.
     - Otherwise preflight the `WillowPawn` part (only if `ConsumerHandle.PID == -1`) **plus** `AIClass`
       (`BehaviorProviderDefinition`) and `AIClass.AIDef` (`BehaviorProviderDefinition`), respecting resident checks
       and pass-2 preflight for all non-empty providers.
     - Commit: run the `WillowPawn` part (when `ConsumerHandle.PID == -1`), then register
       `AIClass.BehaviorProviderDefinition` and `AIClass.AIDef.BehaviorProviderDefinition` in order (skipping None,
       empty `BehaviorSequences`, or already-registered definitions).
2. **Idempotent repeat provider registration:**
   - Remove `provider_twice` refusal in `pawn_providers.rs` and `IntializeBehaviorProviderForConsumer`. When a
     `BehaviorProviderDefinition` is already registered on the consumer process, consume one pending deferred
     registration if present; otherwise succeed as a no-op.
3. **`ReplicatedBehaviorConsumerState` (`bNeedToApplyThisState`):**
   - Track deterministic registration mode (initially true on new processes, cleared by
     `BeginNondeterministicProviderRegistration`) and a per-sequence replication bit index (`0..31` while deterministic,
     `32` once saturated or non-deterministic) plus process suspension state (`Running` / `Suspended`).
   - Implement `ProcessReplicatedBehaviorConsumerState` (§4.3) and invoke it at step 3 of
     `WillowPawn.InitializeBehaviorProviders` whenever `bNeedToApplyThisState` is true and `ConsumerHandle.PID != -1`,
     writing the return value (`false` when applied, `true` otherwise) back to `bNeedToApplyThisState`.
   - On non-client net modes, mirror updated `BehaviorSequenceEnabledFlags` and `bIsProcessSuspended` back onto the
     consumer's `ReplicatedBehaviorConsumerState` when transitions occur (no-op on `NM_Client`).

## 6. Synthetic test oracle checklist

1. **`BehaviorSequenceEnableByMultipleConditions` (`EMCL_AND` and `EMCL_OR`):**
   - `EMCL_AND` with two mission children: true + false keeps sequence disabled (`BeforeEnable` vetoes); flipping the
     second child true enables the sequence and fires `OnBehaviorSequenceEnabled`; flipping either child false disables
     the sequence and fires `OnBehaviorSequenceDisabled`.
   - `EMCL_OR` with two mission children: true + false enables the sequence; flipping the true child false while the
     other is true keeps the sequence enabled (`BeforeDisable` vetoes); flipping both false disables it.
   - `EMCL_AND` with a nested `MultipleConditions` child: nested child's `Evaluate` returns false, vetoing enable.
2. **Per-instance objective (`bRememberItemsWithinObjective`):**
   - Two `WillowInteractiveObject` consumers with `ObjectiveBit = 1` and `ObjectiveBit = 2` on one shared condition
     (`ObjectiveStatesToLinkTo` = Active only): with tracker progress bitmask `1`, consumer 1 classifies Complete
     (disabled) while consumer 2 classifies Active (enabled).
   - A consumer not implementing `IMissionObjective`: reaction skips it without error; `MultipleConditions` `Evaluate`
     returns false.
   - Mission status `Failed` or `NotStarted` with bit set in progress: `IsObjectiveBitSet` returns false.
3. **Waypoint condition (`bCreateWaypoint`):**
   - Under Hub Ruling R1 (presentation stand-ins enabled): enabling and disabling a `bCreateWaypoint` sequence succeeds,
     toggles sequence activation, fires enabled/disabled events, and logs the skipped waypoint hook.
   - With presentation stand-ins disabled: returns `LayerAbsent`.
4. **Re-entrant running provider:** triggering pass 2 or a mission status change while a provider on the same consumer
   is executing updates the sequence's enabled bit cleanly without a borrow/`NotRead` failure.
5. **`BehaviorBase.RunBehaviors` with `NextExecutionDelayTime`:**
   - First behavior writes `NextExecutionDelayTime = 2.5`; second behavior in the same list reads `2.5` from
     `KernelInfo`; `RunBehaviors` succeeds and schedules no wait.
6. **`StaticGetAllBehaviorContexts` parameter order & append:**
   - Calling with cooked order `(DebugCaller, out Contexts, ContextData, Self, Instigator, Other, EventData)` where
     `Contexts` starts with `[PreExisting]` appends the resolved context(s) to yield `[PreExisting, Resolved]` and
     returns true.
7. **`Engine.IInstanceData` extraction differences:**
   - `GetInstanceData` returning `[IDT_Int, IDT_Object(A), IDT_ActorComponent(CompB), IDT_Actor(None)]`:
     - `StaticGetAllBehaviorContexts` appends `[A, CompB, None]` and returns true;
     - `StaticGetBehaviorContext` returns `A`;
     - `GetFirstInstanceDataObject(..., Default)` inspects entry 0 (`IDT_Int`) only and returns `Default`;
     - `GetAllInstanceDataObjects` appends `[A, CompB]` (skipping `None`) and returns true.
   - `GetInstanceData` returning `[IDT_Object(None)]`: `GetFirstInstanceDataObject(..., Default)` returns `None`
     (overwriting `Default`), while `GetAllInstanceDataObjects` appends nothing and returns false.
   - `InstanceDataHelper.GetInstanceDataState` appends matching entries by exact `FName` without clearing the out array.
8. **`GearboxAnimDefinition.OnStart` / `OnServerStart`:**
   - Consumer with empty `GeneratedEvents`: fires `OnStart` / `OnServerStart` on the anim definition's provider only.
   - Consumer with a `WillowSeqEvent_CustomEvent` whose `EventName` matches `OnStart`: refuses with `LayerAbsent`
     (Kismet) before mutating state; non-matching `EventName` is a no-op.
9. **`SpecialMoveComponent.CanPlayBehaviorData` `PlayLocal`:**
   - Non-`Engine.Pawn` owner (`WillowInteractiveObject`): `PlayLocal` is false (no `NotRead`).
   - `WillowAIPawn` owned by `WillowMind`: `PlayLocal` is false even on standalone authority!
   - `WillowPlayerPawn` owned by `WillowPlayerController` with `Player` of class `Engine.LocalPlayer`: `PlayLocal` is
     true; with `Player == None` or a non-`LocalPlayer` (`NetConnection`): `PlayLocal` is false.
10. **`WillowAIPawn.InitializeBehaviorProviders` and repeat provider registration:**
    - `WillowAIPawn` with `Role == ROLE_Authority` and `Controller == None`: no-op (`ConsumerHandle.PID` stays `-1`).
    - `WillowAIPawn` with `Controller != None`: registers `BodyClass` providers, then `AIClass` provider, then
      `AIClass.AIDef` provider in order.
    - Calling a second time (or `DefaultHitRegion` present in `HitRegionList`): idempotent, no `provider_twice` error.
11. **`ReplicatedBehaviorConsumerState` (`bNeedToApplyThisState`):**
    - Two deterministic sequences (bits 0 and 1) and one post-`BeginNondeterministicProviderRegistration` sequence:
      applying `BehaviorSequenceEnabledFlags = 2` (bit 1 set, bit 0 clear) disables bit 0, enables bit 1, leaves the
      non-deterministic sequence untouched, transitions `bIsProcessSuspended` when set, and clears
      `bNeedToApplyThisState` to false.
12. **Partial-write discipline:** a refusal raised inside `ProcessReplicatedBehaviorConsumerState` or
    `WillowAIPawn.InitializeBehaviorProviders` after an earlier sequence toggle or provider registration has already
    mutated kernel/heap state carries `after_partial_writes`.

## 7. Live checks that would confirm these rules (`bl-sdk`, the RTSE way; none run, no session granted)

1. **Multi-condition sequence:** locate a `BehaviorSequenceEnableByMultipleConditions` sequence in a loaded map,
   observe `IsBehaviorSequenceEnabled` across child mission transitions for both `EMCL_AND` and `EMCL_OR`.
2. **Per-instance objective:** accept a mission with a `bRememberItemsWithinObjective` objective (e.g. a multi-pickup
   or multi-switch mission), inspect `ObjectiveBit` on two `WillowInteractiveObject` instances, trigger one, and confirm
   `IsObjectiveBitSet` flips only that instance's conditioned sequence.
3. **`StaticGetAllBehaviorContexts` non-empty array:** invoke `BehaviorBase.StaticGetAllBehaviorContexts` with a
   pre-populated `Contexts` array and confirm the existing element is preserved and the new context is appended at
   parameter index 1.
4. **`GetFirstInstanceDataObject` vs `StaticGetBehaviorContext`:** query a `WillowPawn` with `DataName = BodyMesh`
   (`IDT_ActorComponent`) and `DataName = Weapon` (`IDT_Actor`), confirming both return `Mesh` and `Weapon`; test a
   custom `InstanceDataState` entry with `IDT_Int` at index 0 and `IDT_Object` at index 1 to confirm
   `GetFirstInstanceDataObject` returns `DefaultValue`.
5. **`CanPlayBehaviorData` `PlayLocal` on AI vs player:** call `CanPlayBehaviorData` with `PlayLocal = true` only on
   a `WillowAIPawn`'s `SpecialMoveComponent` (expect false) and on the local player's `WillowPlayerPawn` (expect true).
6. **`WillowAIPawn.InitializeBehaviorProviders`:** inspect `ConsumerHandle.PID` on an AI pawn before and after
   `WillowMind.Possess`, confirming `BodyClass`, `AIClass`, and `AIClass.AIDef` providers are registered in that order.
7. **`GearboxAnimDefinition.OnStart`:** hook a special move with a `BehaviorProviderDefinition` and confirm `OnStart`
   fires the provider's `OnStart` event and triggers any matching `WillowSeqEvent_CustomEvent` on
   `Actor.GeneratedEvents`.
