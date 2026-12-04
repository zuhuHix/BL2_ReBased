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
| 1 | `Skill.Refresh` non-empty `SkillEffects` context-refresh tail (`#844`) | Exact loop: when `SkillState != Deactivated` and (`bForceRefreshModifiersNextTick` or (`bAutoUpdateContexts` and `NextContextUpdateTime <= now`)), removes active non-simple modifiers (`AdjustModifiers(2, true)`), resolves `effect_instigator`, re-gathers `Contexts` per entry (`SkillAttributeContextResolver` shortcut to `[Self]`, else `EEffectTarget` gathering, then `AttributeToModify.ResolveContext`), recomputes `Modifier.Value` in place via `CalculateModifierValue`, re-adds active non-simple modifiers (`AdjustModifiers(1, false)`), clears force flag, updates `NextContextUpdateTime` | high | UNVERIFIED |
| 2 | `Skill.CalculateStateBasedOnConstraints(bool)` and `CompoundExpressionEvaluator` | Starts `Active`; checks each constraint whose activation/active/paused flag matches; evaluates `Evaluator` and every `EvaluatorDefinitions` entry against `SkillInstigator`; failure sets `result = OnFailure` and breaks immediately on `Deactivated` (continuing on `Paused` so a later `Deactivated` wins). All 5 Maya constraint evaluator classes are now read (`CompoundExpressionEvaluator` short-circuits `Or = 0`, `And = 1`) | high | UNVERIFIED |
| 3 | `Skill` lifecycle (`Initialize`, `Activate`, `Deactivate`, `Pause`, `Resume`) and `SkillEffectManager` | Exact script + native order: no native stack/instance cap in `ActivateSkill`; `Kill` skills call `RefreshSkillsForInstigator` before `Activate`; `DeactivateSkill` deactivates only the first matching non-Deactivated entry; `Activate`/`Deactivate` behavior-consumer, `AdjustModifiers(0/2)`, `SkillEffects` clearing, vision-mode, and `ClientConsoleCommand` order; `RefreshSkillsForInstigator`/`AffectingInstigator` re-entry guard | high | UNVERIFIED |
| 4 | Maya skill-tree census (Motion, Harmony, Cataclysm) | Class names and counts only (`GD_Siren_Streaming_SF.upk`): 31 tree skills (1 Action, 24 Passive, 4 Kill, 2 ActionAugment), 50 effect rows (31 `TARGET_Self`, 18 `TARGET_None`, 1 `TARGET_Allies`, 0 `Enemies`/`All`/`Pets`), 34 constraints over 5 evaluator classes, 12 resolver classes, and prioritized `BehaviorBase` counts | high (package census) | UNVERIFIED |

## 2. `Skill.Refresh` non-empty `SkillEffects` context-refresh tail (`#844`)

### 2.1 Full `Skill::Refresh` execution order

`Skill.ForceRefresh()` sets `bForceRefreshModifiersNextTick = true` and invokes `Skill::Refresh`. `SkillEffectManager`'s
per-frame tick, `RefreshSkillsForInstigator`, and `RefreshSkillsAffectingInstigator` invoke the same `Skill::Refresh`
routine. Its exact order is:

1. **Early exits:** returns immediately when `SkillState == SKILL_Deactivated` (0) or `Definition == None`.
2. **Constraint evaluation:** reads `now = WorldInfo.TimeSeconds` and computes
   `new_state = CalculateStateBasedOnConstraints(false)`.
3. **Timed expiration (`Definition.DurationType != EDT_Infinite`):**
   - If `now < StartTime` and `Definition.bDoNotShiftPastCurrentTime` is set, pulls `StartTime = now`.
   - Computes `eff_duration = max(Skill.Duration, 0.0)`.
   - If `StartTime + eff_duration <= now`:
     - When `Definition.ActionSkillArchetype != None`: lazily caches `CachedActionSkill =
       SkillInstigator.Pawn.MyActionSkill` if unset; if `CachedActionSkill` is still None, keeps `new_state`; otherwise
       fires the action skill's deactivation-request event once (guarded by `bWantsToDeactivate`), checks whether
       deactivation is blocked (`IsDeactivateBlocked`), keeps `new_state` while blocked, and clears
       `CachedActionSkill = None` and sets `new_state = SKILL_Deactivated` (0) once unblocked (matching
       `NATIVE_ACTION_SKILL.md`).
     - When `Definition.ActionSkillArchetype == None`: sets `new_state = SKILL_Deactivated` (0).
4. **State transition dispatch:** if `new_state != SkillState`, dispatches script `Deactivate()` (for 0), `Resume()`
   (for 1), or `Pause()` (for 2).
5. **Context and modifier refresh tail** (runs only when `SkillState != SKILL_Deactivated` AND either
   `bForceRefreshModifiersNextTick` is true OR (`Definition.bAutoUpdateContexts` is true AND
   `NextContextUpdateTime <= now`)):
   1. If `SkillState == SKILL_Active` (1): calls `AdjustModifiers(2 RemoveModifier, bSuppressNotify = true)` so old
      non-simple modifiers are removed cleanly without firing intermediate notifications.
   2. Resolves `effect_instigator = GetEffectInstigator()`:
      - If `Definition.EffectSourceInstanceDataName == None`: returns `SkillInstigator`.
      - Otherwise looks up the named instance-data object on `SkillInstigator`; if it casts to `Controller`, returns it;
        else if it casts to `Pawn`, returns `Pawn.Controller`; else returns `None`.
   3. **Per-effect loop** for `i = 0` to `SkillEffects.Length - 1` (`entry = SkillEffects[i]`):
      - Calls `UpdateSkillEffectContexts(effect_instigator, entry)` (section 2.2).
      - Computes `new_val = CalculateModifierValue(entry.EffectData, Skill.Grade, effect_instigator)`.
      - Writes `entry.Modifier.Value = new_val` directly onto the existing `Core.AttributeModifier` object.
   4. If `SkillState == SKILL_Active` (1): calls `AdjustModifiers(1 AddModifier, bSuppressNotify = false)` to attach the
      updated modifiers onto the freshly gathered contexts and emit attribute-change notifications.
   5. Clears `bForceRefreshModifiersNextTick = false` and sets
      `NextContextUpdateTime = now + Definition.SkillEffectUpdateIterval`.

### 2.2 `UpdateSkillEffectContexts`, `AddSkillEffect`, and `AdjustModifiers`

**`UpdateSkillEffectContexts(effect_instigator, entry)`** (called by both `AddSkillEffect` and `Skill::Refresh`):

1. Returns immediately when `effect_instigator == None` or `entry.EffectData.AttributeToModify == None`.
2. Builds a temporary `sources` list:
   - **Skill-attribute shortcut:** inspects the class of `AttributeToModify.ContextResolverChain[0]`. When it is
     `WillowGame.SkillAttributeContextResolver`, sets `sources = [this Skill]` and skips target gathering.
   - **General target gathering (`GatherEffectTargets`):**
     - If `EffectData.bIncludeSelfAsTarget` is true OR `EffectData.EffectTarget == TARGET_Self` (1): adds
       `effect_instigator` (resolving `TargetInstanceDataName` when set).
     - If `EffectData.EffectTarget == TARGET_Pets` (5): gathers instigator's pets.
     - If `Skill.AdditionalSkillTarget != None`: adds `AdditionalSkillTarget` (resolving `TargetInstanceDataName` when
       set).
     - Switches on `EffectData.TargetCriteria`: for standard criteria (0), when `EffectTarget` is `TARGET_Allies` (2)
       scans allied targets, when `TARGET_Enemies` (3) scans enemy targets, and when `TARGET_All` (4) scans both allies
       and enemies (for `TARGET_None` (0) and `TARGET_Self` (1), this step does nothing). Criteria 1 runs a separate
       ranked target scan.
3. Empties `entry.Contexts` (`Length = 0`), then for each `src` in `sources` invokes
   `AttributeToModify.ResolveContext(src, out entry.Contexts)` (appending resolved context objects).
4. Updates `NextContextUpdateTime = WorldInfo.TimeSeconds + Definition.SkillEffectUpdateIterval`.

**`Skill.AddSkillEffect(effect_instigator, effect_data)`:** appends a zeroed `AppliedSkillEffect` entry to
`SkillEffects`, copies `effect_data` into `entry.EffectData`, constructs a new `Core.AttributeModifier` owned by the
`Skill` with `Type = effect_data.ModifierType` and `Value = CalculateModifierValue(effect_data, Skill.Grade,
effect_instigator)`, stores `entry.Modifier`, and calls `UpdateSkillEffectContexts(effect_instigator, entry)`. It does
not attach the modifier to any attribute (`Skill.Activate` calls `AdjustModifiers(0)` afterwards).

**`Skill.AdjustModifiers(mode, bSuppressNotify)`:** exits if `Definition == None` or `SkillInstigator == None`. Loops
each `entry` in `SkillEffects` with non-None `AttributeToModify`, and each non-None `ctx` in `entry.Contexts`:

- **Mode 0 (`InitialAddModifier`, called only by `Skill.Activate`):** calls `AttributeToModify.AddModifier(ctx,
  entry.Modifier, bSuppressNotify)` for **every** attribute (including `bIsSimpleAttribute == true`).
- **Mode 1 (`AddModifier`, called by `Resume` and `Refresh`):** calls `AddModifier` **only** when
  `AttributeToModify.bIsSimpleAttribute` is false.
- **Mode 2 (`RemoveModifier`, called by `Deactivate`, `Pause`, and `Refresh`):** calls
  `AttributeToModify.RemoveModifier(ctx, entry.Modifier, bSuppressNotify)` **only** when
  `AttributeToModify.bIsSimpleAttribute` is false.
- Both `AddModifier` and `RemoveModifier` iterate `AttributeToModify.ValueResolverChain` in order and stop at the first
  null or failing resolver.

## 3. `Skill.CalculateStateBasedOnConstraints(bool)` and constraint evaluators

`Skill.CalculateStateBasedOnConstraints(bool bActivation)` returns an `ESkillState` byte (`0 = Deactivated`,
`1 = Active`, `2 = Paused`):

1. Initializes `result = SKILL_Active` (1). If `Definition == None` or `Definition.SkillConstraints` is empty, returns
   `SKILL_Active` (1).
2. Iterates `c` in `Definition.SkillConstraints` from index `0` to `Length - 1`:
   - Constraint `c` is tested iff at least one condition holds:
     - `c.bApplyConstraintWhileActive` is true AND `SkillState == SKILL_Active` (1); OR
     - `c.bApplyConstraintOnActivatation` is true AND `bActivation` is true; OR
     - `c.bApplyConstraintWhilePaused` is true AND `SkillState == SKILL_Paused` (2).
   - Evaluates `passed = true`:
     - If `c.Evaluator != None`: `passed = c.Evaluator.Evaluate(SkillInstigator)`.
     - If `passed` is still true, iterates `def` in `c.EvaluatorDefinitions`: for each non-None `def`, if
       `SkillInstigator == None` or `def.Evaluator == None` sets `passed = false`, else sets
       `passed = def.Evaluator.Evaluate(SkillInstigator)`, breaking immediately on the first `false`.
   - If `passed` is false: assigns `result = c.OnFailure`. **If `result == SKILL_Deactivated` (0), breaks out of the
     constraint loop immediately.** If `result == SKILL_Paused` (2), continues checking subsequent constraints so a
     later `SKILL_Deactivated` failure still overrides `SKILL_Paused`.
3. Returns `result`.

### 3.1 `CompoundExpressionEvaluator.Evaluate(Context)`

Reads `Expression1`, `Expression2`, and `Operator` (`0 = Or`, `1 = And`):

- Evaluates `e1 = (Expression1 == None) ? true : Expression1.Evaluate(Context)`.
- Short-circuits immediately: returns `false` if `Operator == 1` (`And`) and `!e1`; returns `true` if `Operator == 0`
  (`Or`) and `e1`.
- Otherwise evaluates `e2 = (Expression2 == None) ? true : Expression2.Evaluate(Context)` and returns `e1 or e2`
  (`Operator == 0`) or `e1 and e2` (`Operator == 1`).

All five `ExpressionEvaluator` classes used in Maya's `SkillConstraints` are now read:
`VehiclePassengerExpressionEvaluator`, `HealthStateExpressionEvaluator`, `WeaponActionAvailableExpressionEvaluator`
(`NATIVE_PHASELOCK_TARGETING.md` section 4 + `Pawn.IsAliveAndWell` in `NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md`),
`AttributeExpressionEvaluator` (`NATIVE_ATTRIBUTES.md`), and `CompoundExpressionEvaluator` (above).

## 4. `Skill` lifecycle and `SkillEffectManager` details

Exact script + native order verified from `WillowGame.upk` bytecode and Ghidra:

- **`SkillEffectManager.ActivateSkill(Instigator, Definition, AdditionalTarget, Grade, Delegate)`:**
  - If `!bAllowSkillActivation`: calls native `DeferActivateSkill(...)` (appends a 7-word deferred-activation entry)
    and returns `false`.
  - Requires `Definition != None`, `Instigator != None`, and `Definition.DoesSkillPassMinGradeTest(Grade)`.
  - **No native stack/instance cap:** constructs `new(Self) Definition.SkillClass`, calls `Initialize(...)`, appends to
    `ActiveSkills`, and when `Definition.SkillType == SKILL_TYPE_Kill` (3) calls
    `RefreshSkillsForInstigator(Instigator)` **before** invoking `Skill.Activate()`.
- **`SkillEffectManager.DeactivateSkill(Instigator, Definition, bIgnoreInstigator)`:** scans `ActiveSkills` linearly,
  calls `Deactivate()` on the **first** non-Deactivated skill matching `Definition` (and `IsSkillForInstigator` unless
  `bIgnoreInstigator`), and stops after deactivating that single instance (manager tick prunes `Deactivated` entries).
- **`Skill.Initialize`:** stores `Definition`, `SkillInstigator`, `AdditionalSkillTarget`; calls `UpdateGrade(InGrade)`
  (sets `Grade` base = `max(InGrade, 1)` and `bForceRefreshModifiersNextTick = true`); sets `Duration` base =
  `InitialDuration`, `Range` base = `BaseRange`, `SkillState = SKILL_Deactivated` (0); binds
  `__OnSkillStateChanged__Delegate`; returns `true`.
- **`Skill.Activate`:**
  1. `SkillState = CalculateStateBasedOnConstraints(true)`; if `SKILL_Deactivated` (0), returns `false`.
  2. `ActivatedTime = WorldInfo.TimeSeconds`.
  3. Behavior kernel registration: `RegisterBehaviorConsumer(Self)`,
     `IntializeBehaviorProviderForConsumer(ConsumerHandle, Definition.BehaviorProviderDefinition)`,
     `BeginNondeterministicProviderRegistration(ConsumerHandle)`.
  4. `BuildSkillEffects()` (calls `AddSkillEffect(GetEffectInstigator(), EffectData)` for every
     `Definition.SkillEffectDefinitions` entry).
  5. If `SkillState == SKILL_Active` (1): calls `AdjustModifiers(0 InitialAddModifier)`.
  6. If `Definition.DurationType != EDT_Infinite`: sets `StartTime = WorldInfo.TimeSeconds`.
  7. Resolves instigator pawn (`IsUsingVehicleEx` driver if in vehicle, else `SkillInstigator.Pawn`); if
     `Definition.ActionSkillArchetype != None`, calls `WillowPawn.ActionSkillStarted(Definition)`.
  8. Calls `NotifySkillEvent(0 SkillActivated, SkillInstigator)`.
  9. For a `WillowPlayerController` instigator, executes each `Definition.SkillActivationActions`
     `ClientConsoleCommand`.
  10. Fires `__OnSkillStateChanged__Delegate(Self, true)`, calls `AddVisionModeForPawns()` if
      `SkillVisionModeCoordinatedEffect != None`, and returns `true`.
- **`Skill.Deactivate`:** guarded by `SkillState != SKILL_Deactivated`; fires `NotifySkillEvent(1 SkillDeactivated,
  SkillInstigator)`; runs `SkillDeactivationActions` `ClientConsoleCommand`s; calls `AdjustModifiers(2 RemoveModifier)`;
  clears every `SkillEffects[i].Modifier = None` and `SkillEffects.Length = 0`; sets `SkillState = SKILL_Deactivated`
  (0); fires `__OnSkillStateChanged__Delegate(Self, false)`; calls `ActionSkillEnded()` if `ActionSkillArchetype !=
  None`; calls `RemoveVisionModeFromPawns()` if `SkillVisionModeCoordinatedEffect != None`; calls
  `BehaviorKernel.ForceUnregisterBehaviorConsumer(ConsumerHandle)`.
- **`Skill.Pause` / `Skill.Resume`:** `Pause` (when `Active`) calls `AdjustModifiers(2)`, sets `Paused`, fires
  `NotifySkillEvent(2 SkillPaused)`, sets `bForceRefreshModifiersNextTick = true`. `Resume` (when `Paused`) calls
  `AdjustModifiers(1)`, sets `Active`, fires `NotifySkillEvent(3 SkillResumed)`, sets
  `bForceRefreshModifiersNextTick = true`.
- **`RefreshSkillsForInstigator` / `RefreshSkillsAffectingInstigator`:** both use a re-entry guard bit on
  `SkillEffectManager`; the first calls `ForceRefresh` on each active skill with `SkillInstigator == Instigator`; the
  second also checks other active skills' opinion-scanned targets (`Allies`/`Enemies`/`All`) and calls `ForceRefresh`
  when `Instigator` appears in any effect's target list.

## 5. Maya skill-tree census (Motion, Harmony, Cataclysm)

Read-only class-name and count census from `GD_Siren_Streaming_SF.upk` (no game-derived payloads, stats, or strings):

### 5.1 Tree structure, effects, and constraints

- **Skill tree (`SkillTree_Siren`):** 31 player-trainable skills across 4 `SkillTreeBranchDefinition` branches (root
  Action + Motion, Harmony, Cataclysm; 39 total `SkillDefinition` exports in the package including auxiliary/augment
  skills, plus 1 `LiftActionSkill`): `1 Action`, `24 Passive`, `4 Kill`, `2 ActionAugment`.
- **50 `SkillEffectData` rows on the 31 tree skills:**
  - `EffectTarget`: `31 TARGET_Self`, `18 TARGET_None` (data-carrier rows read by behaviors), `1 TARGET_Allies`
    (includes `bIncludeSelfAsTarget = true`), `0 TARGET_Enemies`, `0 TARGET_All`, `0 TARGET_Pets`.
  - `ModifierType`: `25 Scale`, `23 PostAdd`, `2 PreAdd`.
- **34 `SkillConstraints` entries on the 31 tree skills:** `27` fail to `SKILL_Paused`, `7` fail to
  `SKILL_Deactivated`, using **only 5 evaluator classes**: `VehiclePassengerExpressionEvaluator` (25),
  `AttributeExpressionEvaluator` (7: 1 `LessThan`, 2 `GreaterThan`, 4 `EqualTo`), `HealthStateExpressionEvaluator` (2),
  `CompoundExpressionEvaluator` (1 `And`), and `WeaponActionAvailableExpressionEvaluator` (1).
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
- **51 `BehaviorProviderDefinition` exports using 48 `BehaviorBase` subclasses (prioritized by count):**
  - **Core skill/combat gameplay (highest priority):** `Behavior_CauseDamage` (17), `Behavior_DeactivateSkill` (17),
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
  - **Presentation / VFX / audio / UI:** `Behavior_SpawnParticleSystem` (18), `Behavior_PlaySound` (6),
    `Behavior_PostAkEvent` (4), `Behavior_ChangeInstanceDataSwitch` (3), `Behavior_CoordinatedEffect` (3),
    `Behavior_RemoveInstanceData` (3), `Behavior_TriggerDialogEvent` (2), `Behavior_ScreenParticle` (2),
    `Behavior_DebugMessage` (1), `Behavior_ShowGenericReviveMessage` (1).

## 6. Proposed Off contracts and synthetic test cases (UNVERIFIED)

**`ParityMode::Reference` is unchanged** for every item in this note.

1. **`Skill.Refresh` non-empty `SkillEffects` tail (`crates/ow-skills`, unblocks `#844`):**
   - Implement section 2.1 step 5 for `TARGET_Self` (31 of Maya's 32 non-None effects), `TARGET_None` (18 data-carrier
     rows, no-op when `AttributeToModify == None`), and `SkillAttributeContextResolver` (`[this Skill]`):
     - If `SkillState == SKILL_Active`, remove non-simple modifiers (`AdjustModifiers(2, true)`).
     - Resolve `effect_instigator` via `GetEffectInstigator()` (refuse `NotRead` if `EffectSourceInstanceDataName` is
       non-None and unsupported).
     - For each `SkillEffects[i]`: re-gather `Contexts` (refuse `NotRead` on `TARGET_Allies` / `TARGET_Enemies` /
       `TARGET_All` / `TARGET_Pets` until ally/enemy range scanning is wired, except `TARGET_Allies` with
       `bIncludeSelfAsTarget` if a single-player ally scan is added separately), recompute `Modifier.Value` via
       `CalculateModifierValue`, and write it in place.
     - If `SkillState == SKILL_Active`, re-add non-simple modifiers (`AdjustModifiers(1, false)`).
     - Clear `bForceRefreshModifiersNextTick = false` and set `NextContextUpdateTime = now +
       Definition.SkillEffectUpdateIterval`.
   - **Synthetic tests:** (a) grade upgrade via `UpdateGrade` + `ForceRefresh` removes old modifier (suppressed),
     updates `Modifier.Value` in place, re-adds with notify, and clears `bForceRefreshModifiersNextTick`; (b) paused
     skill refreshes `Contexts` and `Modifier.Value` without calling `AdjustModifiers(2)` or `AdjustModifiers(1)`; (c)
     `SkillAttributeContextResolver` binds `Contexts = [this Skill]`; (d) `bIsSimpleAttribute == true` is added on
     Mode 0 (`Activate`) and skipped on Mode 1/2 (`Pause`/`Resume`/`Refresh`); (e) `TARGET_Allies`/`Enemies`/`All`/
     `Pets` refuses `NotRead` until ally/enemy scans are ported.
2. **`Skill.CalculateStateBasedOnConstraints` and `CompoundExpressionEvaluator` (Off):**
   - Implement section 3's exact loop (breaking on `SKILL_Deactivated`, continuing past `SKILL_Paused`) and
     `CompoundExpressionEvaluator` (`0 = Or`, `1 = And` with short-circuit).
   - **Synthetic tests:** (a) constraint 0 fails to `Paused` and constraint 1 fails to `Deactivated` returns
     `Deactivated`; (b) constraint 0 fails to `Deactivated` short-circuits without evaluating constraint 1; (c)
     `bApplyConstraintOnActivatation` applies only when `bActivation == true`; (d) `CompoundExpressionEvaluator`
     short-circuits `And` on false `Expression1` and `Or` on true `Expression1`.
3. **Headless Off presentation calls in `Skill.Activate` / `Deactivate`:**
   - `SkillActivationActions` / `SkillDeactivationActions` (`ClientConsoleCommand`) and `AddVisionModeForPawns` /
     `RemoveVisionModeFromPawns` are pure client presentation hooks (recommend hub ruling under `2026-12-04-05` if
     non-empty on any Maya skill).

## 7. Live bl-sdk confirmation checks (not yet run)

1. **`Skill.Refresh` grade upgrade:** spend a point in a Maya passive skill (e.g. Ward or Accelerate), read
   `SkillEffects[0].Modifier.Value` before and after the next `SkillEffectManager` tick to confirm in-place update and
   `bForceRefreshModifiersNextTick` clearing.
2. **Constraint precedence (`Paused` vs `Deactivated`):** test a skill with both a `Paused` constraint (e.g. Fleet
   shield check) and a `Deactivated` constraint to confirm `Deactivated` overrides an earlier `Paused`.
3. **Kill skill activation order:** trigger a Maya kill skill (e.g. Inertia or Kinetic Reflection) and confirm
   `RefreshSkillsForInstigator` runs before `Skill.Activate`.

## 8. Open items and hub questions

1. **Hub question (`Skill` presentation hooks in Off):** `Skill.Activate` / `Deactivate` invoke
   `AddVisionModeForPawns` / `RemoveVisionModeFromPawns` (when `SkillVisionModeCoordinatedEffect != None`) and
   `ClientConsoleCommand` (when `SkillActivationActions` / `SkillDeactivationActions` are non-empty). Recommend
   extending `2026-12-04-05`'s explicit headless Off presentation stand-in (`Reference` unchanged, UNVERIFIED) to cover
   these presentation hooks when non-empty, while keeping `BehaviorKernel` provider registration and
   `SkillEffects` modifier application strict.
2. **Unread items left out of scope:** multi-player ally/enemy range scanning inside `GatherOpinionTargets` (only 1 of
   Maya's 50 effect rows uses `TARGET_Allies`, and it also sets `bIncludeSelfAsTarget = true`); `TARGET_Pets` scan;
   and `TargetCriteria == 1` ranked selection.
