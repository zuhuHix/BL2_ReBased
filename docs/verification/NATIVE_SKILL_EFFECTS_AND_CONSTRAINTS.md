# Skill.Refresh context tail, constraint evaluation, lifecycle order, and Maya skill-tree census (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon), analyst lane ANALYST-SKILL-EFFECTS-AND-CONSTRAINTS, decision
`docs/decisions/2026-12/2026-12-04-24-record-skill-effects-and-constraints.md`. Read from the game executable with
Ghidra (`tools/ghidra/run.ps1 -ReadOnly` and local read-only scripts under the machine lock). Script bodies, field
names, and class-count census come from the cooked packages (`tools/ghidra/class_layout.py`,
`research/script_disasm.py`, and read-only export-table class counting on `GD_Siren_Streaming_SF.upk`). Written in our
own words: no decompiler output, pseudo-code, addresses, offsets, listing structure, or game-derived payloads are
reproduced here, and raw output stays under ignored `local/analysis/`. **Every rule is UNVERIFIED in the running game.**
Section 7 gives the bl-sdk checks that would confirm them.

**Clean room.** The lane that wrote this note implements none of it. A fresh implementer codes the rules from this note
alone.

## 1. Summary

This note closes four Phase 4 gaps for Maya's skill trees (Motion, Harmony, Cataclysm) and `#844`'s `Skill.Refresh`:

| Item | Area | Key finding | Confidence | Status |
|---|---|---|---|---|
| 1 | `Skill.Refresh` non-empty `SkillEffects` context-refresh tail (`#844`) | When not deactivated and either forced or past `NextContextUpdateTime` with auto-update enabled, removes active non-simple modifiers (notifications suppressed), resolves the effect instigator, re-gathers contexts per effect (`SkillAttributeContextResolver` shortcut to the skill itself, else `EEffectTarget` gathering and `AttributeToModify.ResolveContext`), recomputes each modifier's value in place via `CalculateModifierValue`, re-adds active non-simple modifiers with notifications enabled, clears the force flag, and advances `NextContextUpdateTime` | high | UNVERIFIED |
| 2 | `Skill.CalculateStateBasedOnConstraints(bool)` and `CompoundExpressionEvaluator` | Starts `Active`; tests each constraint whose activation/active/paused flag matches against `SkillInstigator` (both `Evaluator` and `EvaluatorDefinitions`); failure records `OnFailure` and stops immediately on `Deactivated` (continuing past `Paused` so a later `Deactivated` wins). `CompoundExpressionEvaluator` short-circuits `Or` (0) and `And` (1) | high | UNVERIFIED |
| 3 | `Skill` lifecycle (`Initialize`, `Activate`, `Deactivate`, `Pause`, `Resume`) and `SkillEffectManager` | Exact script and native order: no native stack/instance cap in `ActivateSkill`; `Kill` skills call `RefreshSkillsForInstigator` before `Activate`; `DeactivateSkill` deactivates only the first matching non-Deactivated entry; `Activate`/`Deactivate` behavior-consumer, modifier, `SkillEffects` clearing, vision-mode, and `ClientConsoleCommand` order; `RefreshSkillsForInstigator`/`AffectingInstigator` re-entry guard (fitted bit, `UNVERIFIED`) | high (order), medium (re-entry bit by fit) | UNVERIFIED |
| 4 | Maya skill-tree census (Motion, Harmony, Cataclysm) | Class names and counts only (`GD_Siren_Streaming_SF.upk`): 31 tree skills (1 Action, 24 Passive, 4 Kill, 2 ActionAugment), 50 effect rows, 34 constraints (36 evaluator instances across 5 evaluator classes), 12 resolver classes, and 51 `BehaviorBase` subclasses prioritized by count | high (package census) | UNVERIFIED |

## 2. `Skill.Refresh` non-empty `SkillEffects` context-refresh tail (`#844`)

### 2.1 Full `Skill::Refresh` execution order

`Skill.ForceRefresh()` sets `bForceRefreshModifiersNextTick` to true and invokes `Skill::Refresh`.
`SkillEffectManager`'s per-frame tick, `RefreshSkillsForInstigator`, and `RefreshSkillsAffectingInstigator` invoke the
same `Skill::Refresh` routine. Its exact order is:

1. **Early exits:** returns immediately when `SkillState` is `SKILL_Deactivated` (0) or `Definition` is None.
2. **Constraint evaluation:** reads current world time (`WorldInfo.TimeSeconds`) and determines the constraint-derived
   target state by calling `CalculateStateBasedOnConstraints(false)`.
3. **Timed expiration (when `Definition.DurationType` is not `EDT_Infinite`):**
   - When current world time precedes `StartTime` and `Definition.bDoNotShiftPastCurrentTime` is set, pulls `StartTime`
     back to current world time.
   - Clamps negative `Skill.Duration` to `0.0` and tests whether `StartTime + effective_duration <= current_time`.
   - When expired:
     - If `Definition.ActionSkillArchetype` is non-None: lazily caches `CachedActionSkill` from
       `SkillInstigator.Pawn.MyActionSkill` when unset (field names match package layouts; `UNVERIFIED` in game). If
       `CachedActionSkill` is still None, expiry does **not** force deactivation and proceeds straight to step 4 with
       the constraint-derived target state. Otherwise it fires `OnActionSkillWantsToDeactivate` once (guarded by
       `bWantsToDeactivate`, `UNVERIFIED` in game) and queries `IsDeactivateBlocked()`. While deactivation is blocked,
       expiry likewise does **not** force deactivation and proceeds to step 4 with the **constraint-derived target
       state** (not freezing `SkillState`, so a constraint failing to `Paused` or `Deactivated` still takes effect).
       Once unblocked, it clears `CachedActionSkill` to None and overrides the target state to `SKILL_Deactivated` (0).
       *(This corrects `NATIVE_ACTION_SKILL.md` section 12a on both the missing-actor case and the blocked-state case.)*
     - If `Definition.ActionSkillArchetype` is None: overrides the target state to `SKILL_Deactivated` (0).
4. **State transition dispatch:** whenever the resulting target state differs from `SkillState`, dispatches script
   `Deactivate()` (for 0), `Resume()` (for 1), or `Pause()` (for 2).
5. **Context and modifier refresh tail** (runs only when `SkillState` is not `SKILL_Deactivated` and either
   `bForceRefreshModifiersNextTick` is set, or both `Definition.bAutoUpdateContexts` is set and
   `NextContextUpdateTime` is at or before current world time):
   1. When `SkillState` is `SKILL_Active` (1): removes existing non-simple modifiers with notifications suppressed
      (`AdjustModifiers` mode 2, suppress notify true) so no intermediate attribute notifications fire.
   2. Resolves the effect instigator via `GetEffectInstigator()`: returns `SkillInstigator` when
      `Definition.EffectSourceInstanceDataName` is None; otherwise looks up that named instance-data object on
      `SkillInstigator` and returns it if it is a `Controller`, its `Controller` if it is a `Pawn`, or None otherwise.
   3. Visits every entry in `SkillEffects` in order: refreshes that entry's `Contexts` via
      `UpdateSkillEffectContexts`, recomputes its scalar modifier value via `CalculateModifierValue` using the entry's
      `EffectData`, `Skill.Grade`, and the resolved effect instigator, and overwrites `Modifier.Value` in place on the
      entry's existing `Core.AttributeModifier` object.
   4. When `SkillState` is `SKILL_Active` (1): re-attaches the updated non-simple modifiers onto the refreshed contexts
      with notifications enabled (`AdjustModifiers` mode 1, suppress notify false).
   5. Clears `bForceRefreshModifiersNextTick` and advances `NextContextUpdateTime` to current world time plus
      `Definition.SkillEffectUpdateIterval`.

### 2.2 `UpdateSkillEffectContexts`, `AddSkillEffect`, and `AdjustModifiers`

**`UpdateSkillEffectContexts`** (called by both `AddSkillEffect` and `Skill::Refresh`):

1. Does nothing when either the resolved effect instigator or the entry's `EffectData.AttributeToModify` is None.
2. Gathers source objects for context resolution:
   - **Skill-attribute shortcut:** inspects the first entry of `AttributeToModify.ContextResolverChain`; when its class
     is `WillowGame.SkillAttributeContextResolver`, uses only the `Skill` object itself as the source list and bypasses
     general target gathering. *(Note, 2026-12-04: `SkillAttributeContextResolver` itself is a native C++ override —
     not script-only — that passes non-`Controller` sources such as a `Skill` through unchanged; see
     [NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md](NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md) section 3.1.)*
   - **General target gathering (`GatherEffectTargets`):**
     - Includes the effect instigator (resolved through `TargetInstanceDataName` when set) whenever
       `EffectData.bIncludeSelfAsTarget` is true or `EffectData.EffectTarget` is `TARGET_Self` (1).
     - Gathers the instigator's pets when `EffectData.EffectTarget` is `TARGET_Pets` (5).
     - Includes `Skill.AdditionalSkillTarget` (resolved through `TargetInstanceDataName` when set) whenever it is
       non-None.
     - Under standard `TargetCriteria` (0), scans allied targets for `TARGET_Allies` (2), enemy targets for
       `TARGET_Enemies` (3), or both for `TARGET_All` (4); `TARGET_None` (0) and `TARGET_Self` (1) add no scanned
       targets here. `TargetCriteria` (1) runs a separate ranked target selection.
3. Clears the entry's `Contexts` array and resolves each gathered source through `AttributeToModify.ResolveContext`,
   appending the resulting context objects to `Contexts`.
4. Updates `NextContextUpdateTime` to `WorldInfo.TimeSeconds + Definition.SkillEffectUpdateIterval`.

**`Skill.AddSkillEffect`:** appends a new `AppliedSkillEffect` entry to `SkillEffects` carrying a copy of the supplied
`EffectData`, allocates a new `Core.AttributeModifier` owned by the `Skill` initialized with `EffectData.ModifierType`
and the value returned by `CalculateModifierValue`, stores it in the entry's `Modifier` slot, and calls
`UpdateSkillEffectContexts`. It does not attach the modifier to any attribute (`Skill.Activate` performs the initial
attachment via `AdjustModifiers` mode 0 afterwards).

**`Skill.AdjustModifiers(mode, bSuppressNotify)`:** returns immediately when `Definition` or `SkillInstigator` is None.
Visits every `SkillEffects` entry with a non-None `AttributeToModify` and every non-None context in that entry's
`Contexts`:

- **Mode 0 (`InitialAddModifier`, called only by `Skill.Activate`):** adds the entry's modifier to `AttributeToModify`
  for every attribute, including those with `bIsSimpleAttribute` set.
- **Mode 1 (`AddModifier`, called by `Resume` and `Refresh`):** adds the modifier only when
  `AttributeToModify.bIsSimpleAttribute` is false.
- **Mode 2 (`RemoveModifier`, called by `Deactivate`, `Pause`, and `Refresh`):** removes the modifier only when
  `AttributeToModify.bIsSimpleAttribute` is false.
- Both add and remove walk `AttributeToModify.ValueResolverChain` in order and stop at the first null or failing
  resolver.

## 3. `Skill.CalculateStateBasedOnConstraints(bool)` and constraint evaluators

`Skill.CalculateStateBasedOnConstraints(bool bActivation)` returns an `ESkillState` byte (`0 = Deactivated`,
`1 = Active`, `2 = Paused`):

1. Starts with a candidate state of `SKILL_Active` (1). Returns `SKILL_Active` immediately when `Definition` is None or
   `Definition.SkillConstraints` is empty.
2. Evaluates each entry in `Definition.SkillConstraints` in order:
   - A constraint applies only when at least one phase flag matches the current call: `bApplyConstraintWhileActive`
     while `SkillState` is `SKILL_Active`, `bApplyConstraintOnActivatation` when `bActivation` is true, or
     `bApplyConstraintWhilePaused` while `SkillState` is `SKILL_Paused`.
   - An applicable constraint passes unless either its direct `Evaluator` (when non-None) evaluates to false against
     `SkillInstigator`, or any non-None entry in its `EvaluatorDefinitions` fails (missing `SkillInstigator`, missing
     definition `Evaluator`, or `Evaluator.Evaluate(SkillInstigator)` returning false, stopping on the first failure).
   - On failure, records the constraint's `OnFailure` state as the candidate state. **If `OnFailure` is
     `SKILL_Deactivated` (0), evaluation stops immediately and returns `SKILL_Deactivated`.** If `OnFailure` is
     `SKILL_Paused` (2), evaluation continues through remaining constraints so any later `SKILL_Deactivated` failure
     overrides the earlier `SKILL_Paused`.
3. Returns the final candidate state.

### 3.1 `CompoundExpressionEvaluator.Evaluate(Context)`

Reads `Expression1`, `Expression2`, and `Operator` (`0 = Or`, `1 = And`):

- Evaluates `Expression1` against `Context`, treating a None `Expression1` as true.
- Short-circuits without evaluating `Expression2`: returns false immediately when `Operator` is `And` (1) and the first
  result is false, or returns true immediately when `Operator` is `Or` (0) and the first result is true.
- Otherwise evaluates `Expression2` against `Context` (treating None as true) and returns the logical `Or` (0) or `And`
  (1) of both results.

With `CompoundExpressionEvaluator` read above, this note complements the earlier evaluator notes already on `main`:
`AttributeExpressionEvaluator` (`NATIVE_ATTRIBUTES.md`) and `VehiclePassengerExpressionEvaluator`,
`HealthStateExpressionEvaluator`, and `WeaponActionAvailableExpressionEvaluator` (`NATIVE_PHASELOCK_TARGETING.md`
section 4, where `Pawn.IsAliveAndWell` and multi-flag/in-vehicle edge branches remain unread on `main`).

## 4. `Skill` lifecycle and `SkillEffectManager` details

Exact script and native order read from `WillowGame.upk` bytecode and Ghidra native analysis:

- **`SkillEffectManager.ActivateSkill(Instigator, Definition, AdditionalTarget, Grade, Delegate)`:**
  - When `bAllowSkillActivation` is false, calls native `DeferActivateSkill` to queue a deferred-activation record and
    returns false.
  - Requires non-None `Definition`, non-None `Instigator`, and `Definition.DoesSkillPassMinGradeTest(Grade)`.
  - **No native stack or instance cap:** creates a new instance of `Definition.SkillClass`, calls `Initialize`, appends
    it to `ActiveSkills`, and when `Definition.SkillType` is `SKILL_TYPE_Kill` (3) calls
    `RefreshSkillsForInstigator(Instigator)` **before** invoking `Skill.Activate()`.
- **`SkillEffectManager.DeactivateSkill(Instigator, Definition, bIgnoreInstigator)`:** searches `ActiveSkills` in order,
  calls `Deactivate()` on the **first** non-Deactivated skill matching `Definition` (and `IsSkillForInstigator` unless
  `bIgnoreInstigator` is set), and stops after deactivating that single instance (the manager tick prunes deactivated
  entries later).
- **`Skill.Initialize`:** stores `Definition`, `SkillInstigator`, and `AdditionalSkillTarget`; calls `UpdateGrade`
  (clamping base `Grade` to at least 1 and setting `bForceRefreshModifiersNextTick`); initializes `Duration` base from
  `InitialDuration`, `Range` base from `BaseRange`, and `SkillState` to `SKILL_Deactivated` (0); binds
  `__OnSkillStateChanged__Delegate`; and returns true.
- **`Skill.Activate`:**
  1. Sets `SkillState` from `CalculateStateBasedOnConstraints(true)`; if `SKILL_Deactivated` (0), returns false.
  2. Records `ActivatedTime` from `WorldInfo.TimeSeconds`.
  3. Registers the skill with `BehaviorKernel`: `RegisterBehaviorConsumer(Self)`,
     `IntializeBehaviorProviderForConsumer(ConsumerHandle, Definition.BehaviorProviderDefinition)`, and
     `BeginNondeterministicProviderRegistration(ConsumerHandle)`.
  4. Runs `BuildSkillEffects()`, which calls `AddSkillEffect` with `GetEffectInstigator()` for every entry of
     `Definition.SkillEffectDefinitions`.
  5. When `SkillState` is `SKILL_Active` (1): attaches initial modifiers via `AdjustModifiers` mode 0.
  6. When `Definition.DurationType` is not `EDT_Infinite`: sets `StartTime` from `WorldInfo.TimeSeconds`.
  7. Resolves the instigator's pawn (driver via `IsUsingVehicleEx` when in a vehicle, else `SkillInstigator.Pawn`); if
     `Definition.ActionSkillArchetype` is non-None, calls `WillowPawn.ActionSkillStarted(Definition)`.
  8. Fires `NotifySkillEvent` for event 0 (`SkillActivated`).
  9. For a `WillowPlayerController` instigator, executes each `Definition.SkillActivationActions` entry via
     `ClientConsoleCommand`.
  10. Fires `__OnSkillStateChanged__Delegate(Self, true)`, calls `AddVisionModeForPawns()` if
      `SkillVisionModeCoordinatedEffect` is non-None, and returns true.
- **`Skill.Deactivate`:** does nothing if already `SKILL_Deactivated`; fires `NotifySkillEvent` for event 1
  (`SkillDeactivated`); runs `SkillDeactivationActions` via `ClientConsoleCommand`; removes non-simple modifiers via
  `AdjustModifiers` mode 2; clears every entry's `Modifier` reference to None and empties `SkillEffects`; sets
  `SkillState` to `SKILL_Deactivated` (0); fires `__OnSkillStateChanged__Delegate(Self, false)`; calls
  `ActionSkillEnded()` if `ActionSkillArchetype` is non-None; calls `RemoveVisionModeFromPawns()` if
  `SkillVisionModeCoordinatedEffect` is non-None; and calls `BehaviorKernel.ForceUnregisterBehaviorConsumer`.
- **`Skill.Pause` / `Skill.Resume`:** `Pause` (when `Active`) removes non-simple modifiers (`AdjustModifiers` mode 2),
  transitions to `Paused`, fires `NotifySkillEvent` for event 2 (`SkillPaused`), and sets
  `bForceRefreshModifiersNextTick`. `Resume` (when `Paused`) re-adds non-simple modifiers (`AdjustModifiers` mode 1),
  transitions to `Active`, fires `NotifySkillEvent` for event 3 (`SkillResumed`), and sets
  `bForceRefreshModifiersNextTick`.
- **`RefreshSkillsForInstigator` / `RefreshSkillsAffectingInstigator`:** both guard against re-entry with a native
  re-entry bit on `SkillEffectManager` (fitted, `UNVERIFIED`); the first calls `ForceRefresh` on each active skill
  belonging to `Instigator`; the second additionally checks other active skills' opinion-scanned targets
  (`Allies`/`Enemies`/`All`) and calls `ForceRefresh` whenever `Instigator` appears in any effect's target list.

## 5. Maya skill-tree census (Motion, Harmony, Cataclysm)

Read-only class-name and count census from `GD_Siren_Streaming_SF.upk` (strictly class names and counts; no game-derived
payloads, property values, stats, or strings):

### 5.1 Tree structure, effects, and constraints

- **Skill tree (`SkillTree_Siren`):** 31 player-trainable skills across 4 `SkillTreeBranchDefinition` branches (root
  Action + Motion, Harmony, Cataclysm; 39 total `SkillDefinition` exports in the package including auxiliary/augment
  skills, plus 1 `LiftActionSkill`): `1` Action, `24` Passive, `4` Kill, `2` ActionAugment.
- **50 `SkillEffectData` rows on the 31 tree skills:**
  - `EffectTarget` counts: `31` `TARGET_Self`, `18` `TARGET_None`, `1` `TARGET_Allies`, `0` `TARGET_Enemies`, `0`
    `TARGET_All`, `0` `TARGET_Pets`.
  - `ModifierType` counts: `25` `Scale`, `23` `PostAdd`, `2` `PreAdd`.
- **34 `SkillConstraints` entries on the 31 tree skills:** `27` fail to `SKILL_Paused`, `7` fail to
  `SKILL_Deactivated`. Counting both top-level and nested child evaluators (one constraint uses a
  `CompoundExpressionEvaluator` wrapping two child `AttributeExpressionEvaluator` instances) yields **36 evaluator
  instances across 5 evaluator classes**: `VehiclePassengerExpressionEvaluator` (25), `AttributeExpressionEvaluator`
  (7), `HealthStateExpressionEvaluator` (2), `CompoundExpressionEvaluator` (1), and
  `WeaponActionAvailableExpressionEvaluator` (1).
- **All `ExpressionEvaluator` exports in `GD_Siren_Streaming_SF.upk`** (including behavior conditionals):
  `AttributeExpressionEvaluator` (73), `CompoundExpressionEvaluator` (14), `FlagExpressionEvaluator` (6),
  `SkillExpressionEvaluator` (3), `HealthStateExpressionEvaluator` (2), `PhysicsStateExpressionEvaluator` (1),
  `PostureStateExpressionEvaluator` (1), `VehiclePassengerExpressionEvaluator` (1),
  `WeaponActionAvailableExpressionEvaluator` (1).

### 5.2 Resolvers and `BehaviorBase` classes used under Maya's skill exports

- **Context and value resolvers (12 classes total):** `DesignerAttributeContextResolver` (7),
  `ObjectPropertyAttributeValueResolver` (4), `PlayerControllerAttributeContextResolver` (4),
  `SkillAttributeContextResolver` (3), `WillowMindAttributeContextResolver` (3), `NounAttributeValueResolver` (2),
  `RuleEngineFlagValueResolver` (2), `PawnAttributeContextResolver` (1), `AIComponentAttributeContextResolver` (1),
  `ConstantAttributeValueResolver` (1), `NoContextNeededAttributeContextResolver` (1),
  `ObjectFunctionFlagValueResolver` (1).
- **51 `BehaviorProviderDefinition` exports using 51 distinct `BehaviorBase` subclasses (prioritized by count):**
  - **Core skill/combat gameplay (41 classes):** `Behavior_CauseDamage` (17), `Behavior_DeactivateSkill` (17),
    `Behavior_CompareFloat` (16), `Behavior_ActivateSkill` (10), `Behavior_SimpleMath` (10), `Behavior_Delay` (9),
    `Behavior_Explode` (6), `ProjectileBehavior_Bounce` (5), `Behavior_Conditional` (4), `Behavior_CustomEvent` (3),
    `Behavior_AssignObjectVariable` (3), `Behavior_BoolMath` (3), `Behavior_SpawnProjectile` (3),
    `Behavior_VectorMath` (3), `Behavior_Kill` (2), `Behavior_AIHold` (2), `Behavior_CompareBool` (2),
    `Behavior_Metronome` (2), `Behavior_AttributeEffect` (2), `Behavior_Charm` (2), `Behavior_IsObjectPlayer` (2),
    `Behavior_MeleeAttack` (2), `Behavior_NotifyThoughtLockStatus` (2), `Behavior_SetAIFlag` (2),
    `ProjectileBehavior_Detonate` (2), `ProjectileBehavior_FindHomingTarget` (2), `Behavior_ChangeAllegiance` (1),
    `Behavior_ChangeRemoteBehaviorSequenceState` (1), `Behavior_InterpolateFloatOverTime` (1),
    `Behavior_SpecialMove` (1), `Behavior_AIProvoke` (1), `Behavior_CompareInt` (1), `Behavior_IncrementPlayerStat`
    (1), `Behavior_IntMath` (1), `Behavior_IntSwitchRange` (1), `Behavior_RemoteCustomEvent` (1),
    `Behavior_SelectPhaselockTarget` (1), `ProjectileBehavior_Attach` (1), `ProjectileBehavior_SetHomingTarget` (1),
    `ProjectileBehavior_SetSpeed` (1), `ProjectileBehavior_SetStickyGrenade` (1).
  - **Presentation / VFX / audio / UI (10 classes):** `Behavior_SpawnParticleSystem` (18), `Behavior_PlaySound` (6),
    `Behavior_PostAkEvent` (4), `Behavior_ChangeInstanceDataSwitch` (3), `Behavior_CoordinatedEffect` (3),
    `Behavior_RemoveInstanceData` (3), `Behavior_TriggerDialogEvent` (2), `Behavior_ScreenParticle` (2),
    `Behavior_DebugMessage` (1), `Behavior_ShowGenericReviveMessage` (1).

## 6. Proposed Off contracts and synthetic test cases (UNVERIFIED)

**`ParityMode::Reference` is unchanged** for every item in this note.

1. **`Skill.Refresh` non-empty `SkillEffects` tail (`crates/ow-skills`, unblocks `#844`):**
   - **Write-free preflight first (before removing or mutating any modifier):** validate `Definition`,
     `SkillInstigator`, `EffectSourceInstanceDataName` (refuse `NotRead` if non-None and unsupported), and every
     `SkillEffects` entry's target mode, `TargetCriteria` (refuse `NotRead` on `TARGET_Allies` / `TARGET_Enemies` /
     `TARGET_All` / `TARGET_Pets` or `TargetCriteria != 0` until those scans are ported), `AttributeToModify` resolver
     residency, `Modifier` object writeability, and target context resolution for `TARGET_Self`, `TARGET_None`, and
     `SkillAttributeContextResolver`. Any `NotRead` refusal must abort before `AdjustModifiers` mode 2 so all currently
     attached modifiers remain intact.
   - **Commit (only after preflight passes):**
     - When `SkillState` is `SKILL_Active`, remove non-simple modifiers with notifications suppressed (`AdjustModifiers`
       mode 2, suppress notify true).
     - Update each `SkillEffects` entry's `Contexts` and overwrite its `Modifier.Value` in place via
       `CalculateModifierValue`.
     - When `SkillState` is `SKILL_Active`, re-add non-simple modifiers with notifications enabled (`AdjustModifiers`
       mode 1, suppress notify false).
     - Clear `bForceRefreshModifiersNextTick` and set `NextContextUpdateTime` to current world time plus
       `Definition.SkillEffectUpdateIterval`.
   - **Synthetic tests:** (a) grade upgrade via `UpdateGrade` + `ForceRefresh` removes old modifier (suppressed),
     updates `Modifier.Value` in place, re-adds with notify, and clears `bForceRefreshModifiersNextTick`; (b) paused
     skill refreshes `Contexts` and `Modifier.Value` without calling `AdjustModifiers` mode 2 or mode 1; (c)
     `SkillAttributeContextResolver` binds the `Skill` object itself as context; (d) `bIsSimpleAttribute` true is added
     on mode 0 (`Activate`) and skipped on modes 1 and 2 (`Pause`/`Resume`/`Refresh`); (e) a `NotRead` refusal on a
     second `SkillEffects` entry (e.g. `TARGET_Allies`/`Enemies`/`All`/`Pets` or unsupported
     `EffectSourceInstanceDataName`) fails during preflight and leaves the first entry's attached modifier untouched.
2. **`Skill.CalculateStateBasedOnConstraints` and `CompoundExpressionEvaluator` (Off):**
   - Implement section 3's exact precedence (stopping immediately on `SKILL_Deactivated`, continuing past
     `SKILL_Paused`) and `CompoundExpressionEvaluator` (`0 = Or`, `1 = And` with short-circuit).
   - **Synthetic tests:** (a) constraint 0 fails to `Paused` and constraint 1 fails to `Deactivated` returns
     `Deactivated`; (b) constraint 0 fails to `Deactivated` short-circuits without evaluating constraint 1; (c)
     `bApplyConstraintOnActivatation` applies only when `bActivation` is true; (d) `CompoundExpressionEvaluator`
     short-circuits `And` on false `Expression1` and `Or` on true `Expression1`.
3. **Headless Off presentation calls in `Skill.Activate` / `Deactivate` (settled hub ruling `2026-12-04-24`):**
   - Under settled hub ruling `2026-12-04-24` (`ParityMode::Off` only, `ParityMode::Reference` unchanged, UNVERIFIED in
     game), extend `2026-12-04-05`'s explicit headless Off presentation stand-in to cover `AddVisionModeForPawns` /
     `RemoveVisionModeFromPawns` (when `SkillVisionModeCoordinatedEffect` is non-None) and `ClientConsoleCommand` (when
     `SkillActivationActions` or `SkillDeactivationActions` are non-empty), logging the harness input when enabled and
     keeping typed `NotRead`/`NotPorted` when the headless presentation setting is off. `BehaviorKernel` provider
     registration and `SkillEffects` modifier application remain strict.

## 7. Live bl-sdk confirmation checks (not yet run)

1. **`Skill.Refresh` grade upgrade:** spend a point in a Maya passive skill (e.g. Ward or Accelerate), read
   `SkillEffects[0].Modifier.Value` before and after the next `SkillEffectManager` tick to confirm in-place update and
   `bForceRefreshModifiersNextTick` clearing.
2. **Constraint precedence (`Paused` vs `Deactivated`):** test a skill with both a `Paused` constraint (e.g. Fleet
   shield check) and a `Deactivated` constraint to confirm `Deactivated` overrides an earlier `Paused`.
3. **Kill skill activation order:** trigger a Maya kill skill (e.g. Inertia or Kinetic Reflection) and confirm
   `RefreshSkillsForInstigator` runs before `Skill.Activate`.

## 8. Settled hub rulings and open items

1. **Settled hub ruling (`Skill` presentation hooks in Off, decision `2026-12-04-24`):** approved (`ParityMode::Off`
   only, `ParityMode::Reference` unchanged, UNVERIFIED in game) extending `2026-12-04-05`'s explicit headless Off
   presentation stand-in to `AddVisionModeForPawns` / `RemoveVisionModeFromPawns` (when
   `SkillVisionModeCoordinatedEffect` is non-None) and `ClientConsoleCommand` (when `SkillActivationActions` or
   `SkillDeactivationActions` are non-empty), while keeping `BehaviorKernel` provider registration and `SkillEffects`
   modifier application strict.
2. **Unread items left out of scope:** multi-player ally/enemy range scanning inside `GatherOpinionTargets` (only 1 of
   Maya's 50 effect rows uses `TARGET_Allies`); `TARGET_Pets` scan; and `TargetCriteria` (1) ranked selection.
