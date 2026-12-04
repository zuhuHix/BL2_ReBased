# Kill XP, level-up trigger, Maya unread context resolvers, and evaluator gaps (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon), analyst lane ANALYST-KILL-XP-AND-MAYA-RESOLVERS, decision
`docs/decisions/2026-12/2026-12-04-NNN-record-kill-xp-and-maya-resolvers.md`. Read from the game executable with Ghidra
(read-only headless scripts under `tools/ue_lock.ps1`) and from the installed packages (`WillowGame.upk`,
`GearboxFramework.upk`, `Engine.upk`) with `research/script_disasm.py` and `tools/ghidra/class_layout.py`. Written in
our own words: no decompiler output, pseudo-code, addresses, byte offsets, byte displacements, listing structure, or
game-derived payloads are reproduced here, and raw outputs stay under ignored `local/analysis/`. **Every rule is
UNVERIFIED in the running game.** Section 6 gives the bl-sdk checks that would confirm them.

**Clean room.** The lane that wrote this note implements none of it. A fresh implementer codes the rules from this note
alone.

## 1. Summary

| Item | Native / class | Key finding | Confidence | Status |
|---|---|---|---|---|
| 1a | `WillowExperiencePipeline.CalculateExperiencePointsForKill` | Evaluates `GlobalsDefinition.BaseEnemyExperienceFormula` against `KilledPawn`; returns `0.0` for unoccupied `WillowVehicle` kills; multiplies by `VehicleVSCharacterExpModifier` when killer is in a vehicle and victim is not; then multiplies by `KillerWPC.ExpScaleForCriticalHitKills` (when `bCriticalHit`), first `IsChildOf` `DamageSource` match in `DamageTypeExpModifiers`, and first exact `TypeDefinition` match in `DamageTypeExpModifiers` | high | UNVERIFIED |
| 1b | `WillowExperiencePipeline.AwardCombatExperienceToParty` | Indexes `GlobalsDefinition.ExpAwardWeights` by `EffectiveNumPlayers - 1` (`killer_share = (KillerExpBonus + ExpWeight) * TotalExpPoints`, `party_share = ExpWeight * TotalExpPoints`); per `GRI.PRIArray` `WillowPlayerController`, applies `ExpScaleByLevelDifference` via `IBalancedActor.GetGameStage()`, applies `BalanceModifierDefinition` combat multiplier (playthrough >= 2 or over-50 attenuation in PT0/PT1), truncates toward zero to 32-bit signed `int`, and calls `WPC.ExpEarn(awarded, EXPERIENCE_Combat, true)` | high | UNVERIFIED |
| 1c | `WillowPlayerController.ExpEarn`, `ExperienceResourcePool`, `GetExpPointsRequiredForLevel`, `GetMaxExpLevel`, `ExpLevelUp` | `ExpEarn` adds `Exp * type_scale * ExpAllPointsScale` to `ExperienceResourcePool.CurrentValue` clamped to `[0.0, cap]` (`cap = GetExpPointsRequiredForLevel(GetMaxExpLevel())`). On pool tick (`UpdatePool`), `ApplyExpPointsToExpLevel(false)` loops `while (float)PRI.ExpPointsNextLevelAt <= CurrentValue` (stopping at `ExpPointsNextLevelAt < 1` or `ExpLevel >= GetMaxExpLevel()`), calling script `ExpLevelUp` (increments `ExpLevel`, awards `GeneralSkillPointsPerLevelUp` and `SpecialistSkillPointsPerLevelUp`, calls `SetSecondWindReason(2)` and `OnExpLevelChange`) | high (pool and level loop), medium (two `WPC` guard fields by fit) | UNVERIFIED |
| 2a | `SkillAttributeContextResolver.GetAttributeContext` | Native C++ virtual (NOT script-only): `None` returns `None`; non-`Controller` (or null `WorldInfo`) returns `Source` unchanged; `Controller` looks up `SkillEffectManager.GetActiveSkillForInstigator(Controller, AssociatedSkill)` (or `ByName` from `AssociatedSkillPathName` when `AssociatedSkill == None`), matching `Skill.Definition.ObjectName` regardless of `SkillState` | high | UNVERIFIED |
| 2b | `WillowMindAttributeContextResolver.GetAttributeContext` | Native C++ virtual: `WillowMind` returns itself; ANY `Pawn` casts `Pawn.Controller` to `WillowMind` (differs from C++ oracle's `WillowAIPawn.MyWillowMind`); any other `Actor` recurses on `Actor.Owner`; else `None` | high | UNVERIFIED |
| 2c | `StatusEffectChanceModifierResolver.GetAttributeContext` | Native C++ virtual: `None` returns `None`; `WillowGame.StatusEffectsComponent` returns itself; else queries `IStatusEffectTarget` and calls `GetStatusEffectsComponent()`; else `None` | high | UNVERIFIED |
| 2d | `CurrentProficiencySkillAttributeContextResolver.GetAttributeContext` | Native C++ virtual: `None` returns `None`; non-`WillowPlayerController` (or null `WorldInfo` or `PlayerSkillTree`) returns `Source` unchanged; else scans `PlayerSkillTree.Skills` for first `SKILL_TYPE_Proficiency` (4) entry with grade > 0 and calls `SkillEffectManager.GetActiveSkillForInstigator` | high | UNVERIFIED |
| 2e | Scripted Maya resolvers (`Designer*`, `AIComponent*`) | Disassembled script bodies confirm `DesignerAttributeContextResolver` (`ByName`), `AIComponentAttributeContextResolver` (`IAIInterface.GetAIComponent`), completing all 12 Maya resolver classes | high (script) | UNVERIFIED |
| 3 | Maya evaluator gaps (`WeaponActionAvailable`, `HealthState`, `VehiclePassenger`, `PostureState`, `SkillExpression`) | Resolves every `NotRead` gap in `crates/ow-skills/src/action_skill.rs` and adds `PostureStateExpressionEvaluator` and `SkillExpressionEvaluator` (exact multi-flag OR, non-controller false, in-vehicle `WillowVehicle` driver vs `IsAttachedRiderSeat()` seat check, posture flags, and `ESS_Running`/`ESS_NotRunning` non-deactivated check) | high | UNVERIFIED |

## 2. Kill XP, party distribution, and level-up (`NATIVE_DAMAGE_DEATH.md` open item)

### 2.1 Script entry: `WillowGameInfo.Killed` and `AwardCombatExperience`

From `WillowGame.upk` bytecode:

1. `WillowGameInfo.Killed(Killer, KilledPlayer, KilledPawn, DamageType, Pipeline)` resolves `KillerWPC`:
   - Casts `Killer` to `WillowPlayerController`.
   - If that is None and `Killer.Pawn` casts to `WillowAIPawn`, checks `KillerAI.PlayerMaster`, else
     `KillerAI.ThoughtlockMaster`.
2. When `KillerWPC != None` (or `KillerAI.AIClass.bAwardKillsToAllPlayers` is true) and
   `!KilledPawn.IsHumanControlled()`:
   - Reads `bCrit = KilledAI.bWasLastDamageACriticalHit` if `KilledPawn` casts to `WillowAIPawn` (else false).
   - When `KillerWPC != None`, calls
     `xp = WillowExperiencePipeline.CalculateExperiencePointsForKill(KillerWPC, KilledPawn, bCrit, DamageType,
     Actor.GetPipelineDamageType(Pipeline))` and then `AwardCombatExperience(KillerWPC, KilledPawn, xp)`.
3. `WillowGameInfo.AwardCombatExperience(KillerWPC, KilledActor, TotalExpPoints)`:
   - If `KilledActor` casts to `WillowAIPawn`: checks `bAwardedExperienceForKill`; if true, returns immediately
     (one-shot guard preventing duplicate XP from the same enemy). Otherwise sets `bAwardedExperienceForKill = true`.
   - Calls `WillowExperiencePipeline.AwardCombatExperienceToParty(TotalExpPoints, KillerWPC, KilledActor)`.

### 2.2 `WillowExperiencePipeline.CalculateExperiencePointsForKill`

Signature: `native static final function float CalculateExperiencePointsForKill(WillowPlayerController KillerWPC,
Pawn KilledPawn, bool bCriticalHit, class<DamageType> DamageSource, DamageTypeDefinition DamageTypeDef)`.

1. **Globals lookup:** fetches `GlobalsDefinition` from `WillowGlobals`.
2. **Base XP (`base_xp`):** initializes `base_xp = 0.0`. If `GlobalsDefinition != None`, evaluates
   `GlobalsDefinition.BaseEnemyExperienceFormula` (`AttributeInitializationData`) against context `KilledPawn`
   (override context None) into single-precision `base_xp`.
3. **Vehicle adjustment (`step_b_xp`):** initializes `step_b_xp = base_xp`. When `KillerWPC != None`,
   `KilledPawn != None`, and `GlobalsDefinition != None`:
   - Queries `killer_in_vehicle = KillerWPC.IsInVehicle(bCheckBase = false)` (checks `KillerWPC.Pawn != None` and
     `KillerWPC.Pawn.GetVehicle() != None`).
   - Queries `killed_is_vehicle = (KilledPawn.GetVehicle() != None)`.
   - **Victim is a vehicle (`killed_is_vehicle == true`):** casts `KilledPawn` to `WillowVehicle`. If that succeeds and
     no seat in `WillowVehicle.Seats` has a non-None seat pawn with a non-None `Controller` (an unoccupied vehicle),
     returns **`0.0` immediately** (skipping step 4). Otherwise vehicle multiplier stays `1.0`.
   - **Killer is in a vehicle and victim is not (`killer_in_vehicle` and not `killed_is_vehicle`):** evaluates
     `mult = GlobalsDefinition.VehicleVSCharacterExpModifier` (`AttributeInitializationData`) against context
     `KilledPawn` and sets `step_b_xp = mult * base_xp`.
   - **Neither is in a vehicle:** multiplier stays `1.0`.
4. **Critical-hit and damage-type multipliers:** initializes `crit_mult = 1.0`, `source_mult = 1.0`, `type_mult = 1.0`.
   - If `KillerWPC != None` and `bCriticalHit`: sets `crit_mult = KillerWPC.ExpScaleForCriticalHitKills`.
   - If `GlobalsDefinition != None`:
     - If `DamageSource != None`: scans `GlobalsDefinition.DamageTypeExpModifiers` in index order (`0..Length`); for
       the first entry where `DamageSource` is equal to or a subclass of `entry.DamageSource` (`IsChildOf`, walking
       `SuperStruct`), sets `source_mult = entry.Multiplier` and breaks.
     - If `DamageTypeDef != None`: scans `GlobalsDefinition.DamageTypeExpModifiers` in index order (`0..Length`); for
       the first entry where `entry.TypeDefinition == DamageTypeDef` (exact object pointer equality), sets
       `type_mult = entry.Multiplier` and breaks.
5. Returns `(float)(crit_mult * step_b_xp * source_mult * type_mult)` (wide-precision product narrowed to `f32`).

### 2.3 `WillowExperiencePipeline.AwardCombatExperienceToParty`

Signature: `native static final function AwardCombatExperienceToParty(float TotalExpPoints,
WillowPlayerController KillerWPC, Actor KilledActor)`.

1. Fetches `WorldInfo.GRI` (`GameReplicationInfo`) and `GlobalsDefinition`. If `WorldInfo` or `GRI` is None, returns.
2. **Party split weights (`killer_share`, `party_share`):**
   - Reads `num_players = WorldInfo.Game.EffectiveNumPlayers` (or `1` if `WorldInfo.Game == None`), and computes
     zero-based `idx = num_players - 1`.
   - Defaults `weight = 1.0`, `killer_bonus = 0.0`.
   - If `GlobalsDefinition != None` and `0 <= idx < GlobalsDefinition.ExpAwardWeights.Length`, reads
     `weight = ExpAwardWeights[idx].ExpWeight` and `killer_bonus = ExpAwardWeights[idx].KillerExpBonus`.
   - Sets `killer_share = (killer_bonus + weight) * TotalExpPoints` and `party_share = weight * TotalExpPoints`.
3. **Per-player loop:** iterates `PRI` in `GRI.PRIArray` (`0..Length`). For each non-None `PRI` whose `PRI.Owner` casts
   to `WillowPlayerController` (`WPC`):
   - Picks `share = (WPC == KillerWPC) ? killer_share : party_share`.
   - **Level-difference multiplier (`GlobalsDefinition.ExpScaleByLevelDifference`):** queries `IBalancedActor` on both
     `WPC` and `KilledActor`. If both implement `IBalancedActor` and `GlobalsDefinition != None`:
     - Reads `player_stage = WPC.GetGameStage()` and `enemy_stage = KilledActor.GetGameStage()`, and computes
       `diff = abs(player_stage - enemy_stage)`.
     - If `diff > 0`: clamps `diff = min(diff, ExpScaleByLevelDifference.Length)` and indexes `i = diff - 1`:
       - When `player_stage < enemy_stage` (higher-level enemy):
         `share = ExpScaleByLevelDifference[i].HigherLevelEnemyExpScale * share`.
       - When `player_stage > enemy_stage` (lower-level enemy):
         `share = ExpScaleByLevelDifference[i].LowerLevelEnemyExpScale * share`.
     - If `diff == 0` or either side lacks `IBalancedActor`, `share` is unchanged.
   - **Playthrough and over-level combat XP multiplier (`BalanceModifierDefinition`):**
     - Reads `player_level = WPC.PlayerReplicationInfo.ExpLevel` (0 if `PlayerReplicationInfo` is not a
       `WillowPlayerReplicationInfo`) and current playthrough index `pt` from `WillowGameReplicationInfo` (default 0).
     - If `pt > 1` (Playthrough 3 / UVHM): loads `BalanceModifierDefinition` for `pt` and scans `BalanceModifiers`
       **backward from the last element to index 0** for the first entry with `MinEffectiveLevel <= player_level`,
       returning `entry.XPGainedFromCombatMultiplier` (or `1.0` if no entry matches).
     - Else (`pt == 0` or `pt == 1`, Normal / TVHM): if `player_level >= 50` (base level cap `50`), reads
       `BalanceModifierDefinition` at index `2` and returns
       `ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[pt]` (or `1.0` if missing); when `player_level < 50`,
       returns `1.0`.
   - **Integer truncation:** computes `awarded = (float)(int)(playthrough_mult * share)` (truncating toward zero to a
     signed 32-bit integer before passing as a float).
   - **Award:** calls `WPC.ExpEarn(awarded, EXPERIENCE_Combat (1), bShowFeedback = true)`.
   - **Telemetry:** if `KilledActor` implements `IBalancedActor`, records a Leviathan XP-source telemetry event
     (non-gameplay).

### 2.4 `WillowPlayerController.ExpEarn`, `GetExpPointsRequiredForLevel`, `GetMaxExpLevel`, and level-up

1. **`WillowPlayerController.ExpEarn(int Exp, EExperienceType ExpType, bool bShowFeedback)` (native):**
   - Resolves `WPC.ExpPool` (`ResourcePoolReference`) and casts the resolved pool to `ExperienceResourcePool`. If
     missing, returns without action.
   - Inside `ExperienceResourcePool::EarnExp(Exp, bShowFeedback, ExpType)`:
     - Selects `type_scale`: `ExpCombatPointsScale` when `ExpType == EXPERIENCE_Combat (1)`, `ExpMissionPointsScale`
       when `ExpType == EXPERIENCE_Mission (2)`, else `1.0` (`EXPERIENCE_Generic (0)` or other).
     - Computes `cap`: if the pool's `Owner` casts to `WillowPlayerController`, `cap =
       (float)WPC.GetExpPointsRequiredForLevel(WPC.GetMaxExpLevel())`; else `INT_MAX` (`2147483647`).
     - Only when `CurrentValue < cap`:
       - Computes `new_val = (float)Exp * type_scale * ExpAllPointsScale + CurrentValue`.
       - Clamps `new_val` to `[0.0, cap]`.
       - If `new_val > CurrentValue`: records Leviathan XP telemetry with `(int)(new_val - CurrentValue)`, stores
         `CurrentValue = new_val`, and updates `LastModifiedTime`.
   - If `WPC` is a local player controller, calls the HUD/LCD XP bar display update helper.
2. **`WillowPlayerController.GetExpPointsRequiredForLevel(int Level)` (native):**
   - Requires `WillowGlobals` and `GlobalsDefinition` (else returns `0`).
   - Writes `(float)Level` into global formula parameter slot 0 and evaluates
     `GlobalsDefinition.ExpPointsRequiredForLevel` against `WorldInfo`, truncating to `int` (`raw`).
   - Evaluates (and caches) the Level-1 baseline `base_level1 = (int)Evaluate(1.0)`.
   - If `base_level1 > 0`, returns `max(0, raw - base_level1)` (so Level 1 requires `0` XP); else returns `raw`.
3. **`WillowPlayerController.GetMaxExpLevel()` (native):**
   - Starts at `50` (base cap). Adds the level-cap increment of each owned DLC expansion that grants a cap increase,
     then clamps the result to `[50, MaximumPossiblePlayerLevelCap]`.
4. **`WillowPlayerController.GetExpPoints()` (native):**
   - Computes `cap = GetExpPointsRequiredForLevel(GetMaxExpLevel())`.
   - If `ExpPointsLoadedFromSavedGame > cap`, returns `ExpPointsLoadedFromSavedGame`; else returns
     `min(cap, (int)ExpPool.CurrentValue)` (0 if `ExpPool` is unresolved).
5. **Level-up trigger (`ExperienceResourcePool::UpdatePool` and `ApplyExpPointsToExpLevel(bool bCheated)`):**
   - `ExperienceResourcePool` overrides `ResourcePool::UpdatePool(DeltaTime)`: runs base `ResourcePool::UpdatePool` and
     then immediately calls `ApplyExpPointsToExpLevel(false)`.
   - `ApplyExpPointsToExpLevel(bool bCheated)` (native, script-callable):
     - Requires `Definition != None`, `Owner` casts to `WillowPlayerController` (`WPC`), `WPC.PlayerReplicationInfo`
       casts to `WillowPlayerReplicationInfo` (`PRI`), and `WPC.PlayerClass != None` (fitted guard on `WPC`,
       `UNVERIFIED`).
     - Initializes `did_level_up = false`.
     - If `(float)PRI.ExpPointsNextLevelAt <= CurrentValue`:
       - Loops while `(float)PRI.ExpPointsNextLevelAt <= CurrentValue`:
         - Breaks if `PRI.ExpPointsNextLevelAt < 1` or `PRI.ExpLevel >= WPC.GetMaxExpLevel()`.
         - Invokes script `WPC.ExpLevelUp(bCheated)`.
         - If a suppress-level-up-count flag bit on `WPC` (fitted, `UNVERIFIED`) is clear, sets `did_level_up = true`.
       - After the loop, if `did_level_up`: increments `PRI.LevelUpCount += 1`, triggers HUD/replication level-up
         notification, refreshes `MaxValue`, and returns.
     - Otherwise clears the suppress-level-up-count flag bit and refreshes `MaxValue`.
6. **Level-up script (`WillowPlayerController.ExpLevelUp` and `OnExpLevelChange`, `WillowGame.upk`):**
   - `ExpLevelUp(bool bCheated)`: if `PRI.ExpLevel < GetMaxExpLevel()`:
     - Increments `PRI.ExpLevel += 1`.
     - Evaluates `GlobalsDefinition.GeneralSkillPointsPerLevelUp` against `Self`, truncates to `int` (`g`), adds
       `PRI.GeneralSkillPoints += g`, and calls `WillowLeviathanService.RecordPointsEarnedEventForPlayer`.
     - Evaluates `GlobalsDefinition.SpecialistSkillPointsPerLevelUp` against `Self`, truncates to `int`, and adds to
       `PRI.SpecialistSkillPoints`.
     - Calls `FireSkillPointsChangedDelegates(PRI.GeneralSkillPoints)`.
     - If `GeneralSkillPoints` crossed from `0` to `> 0`, increments `PlayerClass.GotFirstSkillPointStatID` and
       `STAT_PLAYER_FIRST_SKILL_POINT`.
     - Calls `BroadcastLocalizedMessage(ExperienceFeedbackMessage, PRI.ExpLevel, PRI)`.
     - If `MyWillowPawn != None`, calls `MyWillowPawn.SetSecondWindReason(2)` (level-up Second Wind).
     - Calls `OnExpLevelChange(bFeedback = true, bNaturalLevelup = !bCheated)` and increments
       `STAT_PLAYER_FIRST_LEVEL_UP`.
   - `OnExpLevelChange(bool bFeedback, bool bNaturalLevelup)`:
     - Sets `PRI.ExpPointsNextLevelAt = GetExpPointsRequiredForLevel(PRI.ExpLevel + 1)`.
     - Calls `RecalculateAttributeInitializedState()`.
     - Queries `Pawn` for `IBodyPawn` and fetches `pawn = GetAWillowPawn()`; when non-None:
       - Calls `pawn.SetGameStage(PRI.ExpLevel)`.
       - Sets `pawn.IntrinsicArmor` base value to `EvaluateInitializationData(PlayerClass.BaseArmor, Self)`.
       - If `bFeedback` and `WorldInfo.TimeSeconds - LastLevelUpTime > 1.0`: sets `LastLevelUpTime =
         WorldInfo.TimeSeconds`, runs `PlayerClass.OnLevelUp` behaviors on `(pawn, pawn.Instigator)`, and if
         `bNaturalLevelup`, runs `PlayerClass.OnLevelUpNaturally` behaviors on `(pawn, pawn.Instigator)`.
     - If `bFeedback`, calls `ClientOnExpLevelChange(PRI.ExpLevel)`.
     - Calls `SetNeedsUpdateOnlineGameSettings()`.

## 3. Maya's unread `AttributeContextResolver` classes

Across Maya's 31 tree skills (and the unread slots in `crates/ow-attr/src/context_resolvers/`), all native and scripted
resolvers are now read. Every native `AttributeContextResolver` shares the same `execGetAttributeContext` virtual thunk
calling its C++ `ResolveContext(Attribute, Source)` override; classes without a C++ override inherit the base virtual,
which dispatches the script `GetAttributeContext(Attribute, Source)` event.

### 3.1 `WillowGame.SkillAttributeContextResolver` (native C++ override, NOT script-only)

Corrects `NATIVE_ATTRIBUTES.md` section 5 (which labeled it script-only) and resolves `crates/ow-attr`'s `NotRead`:

1. If `Source == None`: returns `None`.
2. Casts `Source` to `Engine.Controller` and fetches `WorldInfo`.
3. **Non-`Controller` passthrough:** if `Source` is NOT a `Controller` (e.g. a `Skill` object passed directly by
   `Skill.UpdateSkillEffectContexts`) or `WorldInfo == None`, returns **`Source` unchanged**.
4. Casts `WorldInfo.Game` to `WillowGameInfo` and calls `GetSkillManager()` (spawning the `SkillEffectManager` on
   authority if absent). If either is None, returns `None`.
5. Looks up the active skill for `Controller` on `SkillEffectManager`:
   - If `AssociatedSkill != None`: calls `SkillEffectManager.GetActiveSkillForInstigator(Controller, AssociatedSkill)`,
     which reads `AssociatedSkill.ObjectName` and delegates to `GetActiveSkillForInstigatorByName`.
   - Else (`AssociatedSkill == None`): extracts the `FName` from `AssociatedSkillPathName` and calls
     `SkillEffectManager.GetActiveSkillForInstigatorByName(Controller, Name)`.
   - `GetActiveSkillForInstigatorByName` scans `SkillEffectManager.ActiveSkills` from index `0` to `Length - 1` and
     returns the **first** non-None `Skill` whose `Definition != None`, `SkillInstigator == Controller`, and
     `Definition.ObjectName == Name` (note: it does **not** filter by `SkillState`, so both Active and Paused skills
     are returned). Returns `None` if no entry matches.

### 3.2 `WillowGame.WillowMindAttributeContextResolver` (native C++ override)

Replaces the C++ oracle's unread assumption (`WillowAIPawn.MyWillowMind`) with the exact native body:

1. If `Source` casts to `WillowGame.WillowMind`: returns `Source`.
2. Else if `Source` casts to `Engine.Pawn`: casts `Pawn.Controller` to `WillowGame.WillowMind` and returns it (or `None`
   if `Pawn.Controller` is None or not a `WillowMind`).
3. Else if `Source` casts to `Engine.Actor`: recurses by calling `ResolveContext(Attribute, Actor.Owner)`.
4. Else (including `Source == None`): returns `None`.

### 3.3 `WillowGame.StatusEffectChanceModifierResolver` (native C++ override)

Resolves `NATIVE_ATTRIBUTES.md` section 5 ("not read in detail") and `crates/ow-attr`'s `NotRead`:

1. If `Source == None`: returns `None`.
2. If `Source` casts to `WillowGame.StatusEffectsComponent`: returns `Source`.
3. Else queries `Source` for `WillowGame.IStatusEffectTarget`. If implemented, calls
   `IStatusEffectTarget.GetStatusEffectsComponent()` and returns its result.
4. Else: returns `None`.

### 3.4 `WillowGame.CurrentProficiencySkillAttributeContextResolver` (native C++ override)

Resolves `crates/ow-attr`'s `UNREAD` slot:

1. If `Source == None`: returns `None`.
2. Casts `Source` to `WillowPlayerController` (`WPC`) and fetches `WorldInfo`.
3. If `WPC == None`, `WorldInfo == None`, or `WPC.PlayerSkillTree == None`: returns **`Source` unchanged**.
4. Casts `WorldInfo.Game` to `WillowGameInfo` and fetches `SkillEffectManager`. If either is None, returns `None`.
5. Iterates `WPC.PlayerSkillTree.Skills` from index `0` to `Length - 1`:
   - For each entry whose `Definition.SkillType == SKILL_TYPE_Proficiency (4)`, queries `PlayerSkillTree` for that
     skill's current grade; if found and `grade > 0`, returns
     `SkillEffectManager.GetActiveSkillForInstigator(WPC, entry.Definition)`.
6. If no proficiency skill with grade > 0 is found, returns `None`.

### 3.5 Scripted Maya context resolvers (confirmed from package bytecode)

- **`WillowGame.DesignerAttributeContextResolver.GetAttributeContext` (script):** queries `Source` for
  `IDesignerAttributeProvider`; if absent and `Source` is an `Actor` with non-None `Owner`, queries `Actor.Owner` for
  `IDesignerAttributeProvider`. Casts `Attribute` to `DesignerAttributeDefinition`; when both provider and definition
  are non-None, returns `provider.GetInstancedDesignerAttribute(def)`. Else returns `None`.
- **`WillowGame.DesignerAttributeContextResolverByName.GetAttributeContext` (script):** same provider lookup (source,
  else `Actor.Owner`); checks `provider.HasDesignerAttribute(def.ValueName)` first, and if true returns
  `provider.GetInstancedDesignerAttribute(None, def.ValueName)`. Else returns `None`.
- **`GearboxFramework.AIComponentAttributeContextResolver.GetAttributeContext` (script):** queries `Source` for
  `IAIInterface`; if implemented returns `ai.GetAIComponent()`, else returns `None`.

## 4. Maya `ExpressionEvaluator` gaps resolved

All five `SkillConstraints` evaluator classes and the unread Maya behavior evaluators share the same `execEvaluate`
virtual thunk calling each class's C++ `Evaluate(Object Context)` virtual. Every remaining `NotRead` gap in
`crates/ow-skills/src/action_skill.rs` is now resolved:

### 4.1 `WillowGame.WeaponActionAvailableExpressionEvaluator.Evaluate(Context)`

1. Casts `Context` to `WillowPlayerController` (`WPC`).
2. **If `Context == None` or not a `WillowPlayerController`: returns `false`** (resolves `action_skill.rs` `NotRead`).
3. Otherwise invokes script `WPC.CanPerformWeaponAction(0)` (passing byte `0`) and returns its boolean result.

### 4.2 `WillowGame.HealthStateExpressionEvaluator.Evaluate(Context)`

Fields: `bHealthy`, `bInjured`, `bDead` (three bool flags).

1. Casts `Context` to `WillowPlayerController` (`WPC`). If `WPC == None` or `WPC.Pawn == None`: returns `false`.
2. Evaluates the three flags as a **short-circuiting OR** in this exact order (resolves `action_skill.rs` `NotRead` for
   zero or multiple flags):
   - If `bHealthy` and `WPC.Pawn.IsAliveAndWell()` is true: returns `true`.
   - If `bInjured` and `WPC.Pawn.IsInjured()` is true: returns `true`.
   - If `bDead` and `WPC.Pawn.IsDead()` is true: returns `true`.
3. Otherwise (including when all three flags are false): returns `false`.

### 4.3 `WillowGame.VehiclePassengerExpressionEvaluator.Evaluate(Context)`

Fields: `bNotInVehicle`, `bDriver`, `bPassenger`, `bAttachedRider` (four bool flags).

1. Casts `Context` to `WillowPlayerController` (`WPC`). If `WPC == None` or `WPC.Pawn == None`: returns `false`.
2. Calls `WPC.IsInVehicle(bCheckBase = true, out vehicle)`:
   - Checks `vehicle = WPC.Pawn.GetVehicle()`; if non-None, returns `true`.
   - Else if `WPC.Pawn.DrivenVehicle != None` (the base/vehicle reference checked when `bCheckBase == true`), checks
     `vehicle = DrivenVehicle.GetVehicle()` and returns `vehicle != None`.
   - Else sets `vehicle = None` and returns `false`.
3. **Not in a vehicle (`in_vehicle == false`):** returns `bNotInVehicle`.
4. **In a vehicle (`in_vehicle == true`):** resolves `action_skill.rs` `NotRead` for the in-vehicle branch:
   - If `vehicle == None`: returns `false`.
   - Calls `is_attached = vehicle.IsAttachedRiderSeat()` (native virtual on `Vehicle`; `WillowVehicle` and
     `WillowVehicleBase` return `false`, while attached-rider seat pawns return `true`).
   - If `bDriver` and `vehicle` casts to `WillowGame.WillowVehicle`: returns `true`.
   - Else if `(bAttachedRider and is_attached)` or `(bPassenger and not is_attached)`: returns `true`.
   - Else: returns `false`.

### 4.4 `WillowGame.PostureStateExpressionEvaluator.Evaluate(Context)`

Fields: `bStanding`, `bCrouched`, `bInjured`, `bSprinting` (four bool flags).

1. Resolves a `WillowPawn` (`pawn`) from `Context`:
   - If `Context` casts to `WillowPawn`: `pawn = Context`.
   - Else if `Context` casts to `Engine.Controller`: casts `Controller.Pawn` to `WillowPawn`.
   - Else if `Context` casts to `WillowWeapon`: casts `Weapon.Instigator` to `WillowPawn`.
   - Else: `pawn = None`.
2. If `pawn == None`: returns `false`.
3. Evaluates the four flags as an **OR** over `Engine.Pawn` state fields:
   - `(bStanding and not pawn.bIsCrouched and not pawn.bIsInjured)` (note: `bIsSprinting` does not negate `bStanding`);
   - OR `(bCrouched and pawn.bIsCrouched)`;
   - OR `(bInjured and pawn.bIsInjured)`;
   - OR `(bSprinting and pawn.bIsSprinting != 0)`.
4. Returns `true` if any enabled branch holds, else `false` (all four flags false returns `false`).

### 4.5 `WillowGame.SkillExpressionEvaluator.Evaluate(Context)`

Fields: `Skill` (`SkillDefinition`), `SkillState` (`ESkillRunState`: `0 = ESS_Running`, `1 = ESS_NotRunning`).

1. Resolves `Controller` (`ctrl`): casts `Context` to `Engine.Controller`; if None, casts `Context` to `Engine.Pawn`
   and reads `Pawn.Controller`.
2. Fetches `WorldInfo.Game` cast to `WillowGameInfo`. If `ctrl == None` or `WillowGameInfo == None`, returns `false`.
3. Fetches `SkillEffectManager` (`GetSkillManager()`) and checks `is_running = SkillEffectManager.IsSkillActive(ctrl,
   Skill)`:
   - Scans `SkillEffectManager.ActiveSkills` from index `0` to `Length - 1`; returns `true` if any non-None `Skill` has
     `Skill.Definition == evaluator.Skill`, `Skill.SkillInstigator == ctrl`, and `Skill.SkillState != SKILL_Deactivated`
     (so both `SKILL_Active` and `SKILL_Paused` count as running).
4. If `evaluator.SkillState == ESS_Running (0)`: returns `is_running`.
5. Else (`ESS_NotRunning (1)` or any non-zero byte): returns `!is_running`.

## 5. Proposed Off contracts and synthetic test cases (UNVERIFIED)

**`ParityMode::Reference` is unchanged** for all items.

1. **Kill XP and level-up (`crates/ow-combat` / `crates/ow-world`, Off):**
   - Implement `WillowExperiencePipeline.CalculateExperiencePointsForKill`, `AwardCombatExperienceToParty`,
     `WillowPlayerController.ExpEarn`, `GetExpPointsRequiredForLevel`, `GetMaxExpLevel`, `GetExpPoints`, and
     `ExperienceResourcePool::ApplyExpPointsToExpLevel` per section 2.
   - Base playthrough (`pt` 0 or 1, `player_level < 50`): `GetMaxExpLevel()` = `50` (when no level-cap DLC expansions
     are installed) and playthrough combat multiplier = `1.0`. If `pt >= 2` or `player_level >= 50` and
     `BalanceModifierDefinition` is absent, refuse `NotRead`.
   - **Synthetic tests:** (a) on-foot kill with `BaseEnemyExperienceFormula`, `ExpAwardWeights[0]`, and
     `ExpScaleByLevelDifference` higher/lower/equal level; (b) unoccupied `WillowVehicle` returns `0.0` XP; (c) player
     in vehicle killing on-foot enemy applies `VehicleVSCharacterExpModifier`; (d) crit kill multiplies by
     `ExpScaleForCriticalHitKills`, and `DamageTypeExpModifiers` matches `DamageSource` (`IsChildOf`) and
     `TypeDefinition` (pointer equality) independently; (e) `AwardCombatExperienceToParty` truncates `(playthrough_mult
     * share)` toward zero to `i32`, and `AwardCombatExperience` guards duplicate kills via `bAwardedExperienceForKill`;
     (f) `ExpEarn` clamps `CurrentValue` to `[0.0, cap]` and `ApplyExpPointsToExpLevel` loops multi-level jumps,
     calling `ExpLevelUp` (awarding skill points and `SetSecondWindReason(2)`) and updating `ExpPointsNextLevelAt`.
2. **Context resolvers (`crates/ow-attr/src/context_resolvers/`, Off):**
   - **`SkillAttributeContextResolver`:** implement section 3.1 (non-`Controller` passthrough; `Controller` lookup via
     `SkillEffectManager` by `AssociatedSkill` or `AssociatedSkillPathName`, matching `ObjectName` regardless of
     `SkillState`).
   - **`WillowMindAttributeContextResolver`:** update Off to section 3.2 (`WillowMind` returns itself, `Pawn` casts
     `Pawn.Controller` to `WillowMind`, other `Actor` recurses on `Actor.Owner`). Keep `Reference` unchanged.
   - **`StatusEffectChanceModifierResolver`:** implement section 3.3 (`StatusEffectsComponent` returns itself, else
     `IStatusEffectTarget.GetStatusEffectsComponent()`).
   - **`CurrentProficiencySkillAttributeContextResolver`:** implement section 3.4 (non-`WPC` passthrough, else first
     `SKILL_TYPE_Proficiency` grade > 0 skill from `PlayerSkillTree` via `SkillEffectManager`).
   - **Synthetic tests:** one test per branch above, including `None`, passthrough on `Skill` / non-`WPC`, `Actor.Owner`
     recursion on `WillowMindAttributeContextResolver`, and `IStatusEffectTarget` dispatch.
3. **Evaluators (`crates/ow-skills/src/action_skill.rs` and `skills.rs`, Off):**
   - Lift every `NotRead` in `WeaponActionAvailableExpressionEvaluator` (`None`/non-`WPC` returns `false`),
     `HealthStateExpressionEvaluator` (short-circuiting OR across `bHealthy`/`bInjured`/`bDead`, zero flags returns
     `false`), and `VehiclePassengerExpressionEvaluator` (in-vehicle `WillowVehicle` driver vs `IsAttachedRiderSeat()`
     check); add `PostureStateExpressionEvaluator` (section 4.4) and `SkillExpressionEvaluator` (section 4.5).
   - **Synthetic tests:** multi-flag and zero-flag `HealthState`, non-`WPC` `WeaponActionAvailable`, driver vs passenger
     vs attached-rider `VehiclePassenger`, all 4 `PostureState` flags (including standing + sprinting = true), and
     `SkillExpressionEvaluator` with `Active`, `Paused`, and `Deactivated` skills under both `ESS_Running` and
     `ESS_NotRunning`.

## 6. Live bl-sdk confirmation checks (not yet run)

1. **Kill XP:** kill a level-matched and a +/-2-level enemy with and without a crit; read `ExpPool.CurrentValue` before
   and after to verify `BaseEnemyExperienceFormula`, `ExpScaleByLevelDifference`, `ExpScaleForCriticalHitKills`, and
   integer truncation.
2. **Level-up loop:** award enough XP via `ExpEarn` to cross two levels in one call and confirm
   `ApplyExpPointsToExpLevel` increments `ExpLevel` twice, awards both levels' `GeneralSkillPoints`, and updates
   `ExpPointsNextLevelAt`.
3. **Context resolvers:** inspect `SkillAttributeContextResolver` on Maya's `WillowPlayerController` vs a `Skill`
   object, and `StatusEffectChanceModifierResolver` on a `WillowPawn` (`IStatusEffectTarget`).
4. **Evaluators:** evaluate `HealthStateExpressionEvaluator` with both `bHealthy` and `bInjured` true on an injured
   Maya, and `PostureStateExpressionEvaluator` while standing, crouched, injured, and sprinting.

## 7. Open items and hub questions

1. **Hub question (headless Off telemetry / HUD / online-settings hooks in XP and level-up):**
   `AwardCombatExperienceToParty`, `ExperienceResourcePool::EarnExp`, `ExpEarn`, `ExpLevelUp`, and `OnExpLevelChange`
   invoke Leviathan telemetry (`RecordPointsEarnedEventForPlayer` and native XP events), HUD/LCD presentation hooks
   (`UpdateLcdExp`, `BroadcastLocalizedMessage`, `ClientOnExpLevelChange`), and `SetNeedsUpdateOnlineGameSettings`.
   Recommend extending `2026-12-04-05`'s explicit headless Off presentation stand-in (`Reference` unchanged, UNVERIFIED)
   to cover these non-gameplay telemetry/presentation/online-settings calls during XP award and level-up, while keeping
   XP arithmetic, truncation, `ExpPool.CurrentValue`, `ExpLevel`, `ExpPointsNextLevelAt`, `GeneralSkillPoints`,
   `SpecialistSkillPoints`, `SetSecondWindReason(2)`, `SetGameStage`, and `OnLevelUp`/`OnLevelUpNaturally` behaviors
   strict.
2. **Unread items left out of scope:** DLC level-cap expansion ownership predicate inside `GetMaxExpLevel` (base cap
   `50` suffices for the Phase 4 vertical slice) and `ExperienceResourcePool`'s HUD replication notification helper
   after `PRI.LevelUpCount += 1`.
