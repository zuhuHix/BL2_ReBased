# Kill XP, level-up trigger, Maya unread context resolvers, and evaluator gaps (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon), analyst lane ANALYST-KILL-XP-AND-MAYA-RESOLVERS, decision
`docs/decisions/2026-12/2026-12-04-26-record-kill-xp-and-maya-resolvers.md`. Read from the game executable with Ghidra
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
| 1b | `WillowExperiencePipeline.AwardCombatExperienceToParty` | Delta over `NATIVE_COMBAT_GROUNDWORK.md` §5.2 & `COMBAT_KILL_XP.md`: indexes `ExpAwardWeights` by `EffectiveNumPlayers - 1`; scales by `ExpScaleByLevelDifference` via `IBalancedActor.GetExpLevel()` (matching Groundwork / 7 live kills); resolves `PlayThroughBasedBalanceModifiers` (populated at `PlaythroughToBalance - 1`, plain float multipliers for `pt > 1` or over-50 in PT0/PT1); truncates toward zero to 32-bit signed `int` and calls `WPC.ExpEarn(awarded, EES_XPCombat (1), EXPERIENCE_Combat (1))` | high | UNVERIFIED (7 on-foot lower-level kills already verified in `COMBAT_KILL_XP.md`) |
| 1c | `WillowPlayerController.ExpEarn`, `ExperienceResourcePool`, `GetExpPointsRequiredForLevel`, `GetMaxExpLevel`, `ExpLevelUp` | Delta over `NATIVE_MISSION_SCRIPT_BRIDGE.md` & `NATIVE_PROGRESSION.md` §3: `ExpEarn(int Exp, EExperienceSource Source, optional EExperienceType ExpType)` adds `Exp * type_scale * ExpAllPointsScale` clamped to `[0.0, cap]`; per-frame pool update runs `ApplyExpPointsToExpLevel(false)` (guards `WPC.PlayerClass != None`, `bSuppressCoopLevelUpDing` bit, snapshots `LastCurrentValue`/`LastMinValue`/`LastMaxValue` and clears `bCreatedAndNotModified` without writing `MaxValue`) calling script `ExpLevelUp` / `OnExpLevelChange` | high (pool and level loop), medium (two `WPC` guard fields fitted, `UNVERIFIED`) | UNVERIFIED |
| 2a | `SkillAttributeContextResolver.GetAttributeContext` | Native C++ override (NOT script-only; declares zero UnrealScript functions in `WillowGame.upk`): `None` returns `None`; non-`Controller` (or null `WorldInfo`) returns `Source` unchanged; `Controller` looks up `SkillEffectManager.GetActiveSkillForInstigator(Controller, AssociatedSkill)` (or `ByName` from `AssociatedSkillPathName.PathComponentNames[5]` when `AssociatedSkill == None`), matching `Skill.Definition.ObjectName` regardless of `SkillState` | high | UNVERIFIED |
| 2b | `WillowMindAttributeContextResolver.GetAttributeContext` | Native C++ virtual: `WillowMind` returns itself; ANY `Pawn` casts `Pawn.Controller` to `WillowMind` (differs from C++ oracle's `WillowAIPawn.MyWillowMind`); any other `Actor` recurses on `Actor.Owner`; else `None` | high | UNVERIFIED |
| 2c | `StatusEffectChanceModifierResolver.GetAttributeContext` | Native C++ virtual: `None` returns `None`; `WillowGame.StatusEffectsComponent` returns itself; else queries `IStatusEffectTarget` and calls `GetStatusEffectsComponent()`; else `None` | high | UNVERIFIED |
| 2d | `CurrentProficiencySkillAttributeContextResolver.GetAttributeContext` | Native C++ virtual: `None` returns `None`; non-`WillowPlayerController` (or null `WorldInfo` or `PlayerSkillTree`) returns `Source` unchanged; else scans `PlayerSkillTree.Skills` for first `SKILL_TYPE_Proficiency` (4) entry with grade > 0 and calls `SkillEffectManager.GetActiveSkillForInstigator` | high | UNVERIFIED |
| 2e | Scripted Maya resolvers (`Designer*`, `AIComponent*`) | Disassembled script bodies confirm `DesignerAttributeContextResolver` (`ByName`), `AIComponentAttributeContextResolver` (`IAIInterface.GetAIComponent`), completing all 12 Maya resolver classes | high (script) | UNVERIFIED |
| 3 | Maya evaluator gaps (`WeaponActionAvailable`, `HealthState`, `VehiclePassenger`, `PostureState`, `SkillExpression`) | Resolves every `NotRead` gap in `crates/ow-skills/src/action_skill.rs` and adds `PostureStateExpressionEvaluator` and `SkillExpressionEvaluator` (exact multi-flag OR, non-controller false, in-vehicle `WillowVehicle` driver vs `IsAttachedRiderSeat()` seat check, posture flags, and `ESS_Running`/`ESS_NotRunning` non-deactivated check) | high | UNVERIFIED |

## 2. Kill XP, party distribution, and level-up (delta over existing XP records)

**Reconciliation with existing records and code on `main`:** Kill XP and level-up are already partially documented and
implemented in [NATIVE_COMBAT_GROUNDWORK.md](NATIVE_COMBAT_GROUNDWORK.md) section 5,
[NATIVE_MISSION_SCRIPT_BRIDGE.md](NATIVE_MISSION_SCRIPT_BRIDGE.md) (`ExpEarn` and `ApplyExpPointsToExpLevel`),
[NATIVE_PROGRESSION.md](NATIVE_PROGRESSION.md) section 3, [COMBAT_KILL_XP.md](COMBAT_KILL_XP.md) (which already
live-matched 7 kills — 5 from L5b and 2 from L3 — for on-foot kills and lower-level differences `d = 1..4`),
`src/combat_xp.cpp`, `crates/ow-balance/src/xp.rs`, `crates/ow-balance/src/playthrough.rs`, and
`crates/ow-combat/src/xp.rs`.

This section records the **native deltas** that close the open items in those records (and unblock extending
`ow-balance` and `ow-combat` rather than rebuilding them):
1. exact vehicle adjustment (`WillowVehicle` unoccupied zero-return; killer-in-vehicle `VehicleVSCharacterExpModifier`)
   and exact `DamageTypeExpModifiers` matching (`DamageSource` `IsChildOf` + independent exact `TypeDefinition` match);
2. confirmation that `AwardCombatExperienceToParty` uses `IBalancedActor.GetExpLevel()` (agreeing with
   `NATIVE_COMBAT_GROUNDWORK.md` §5.2a and live-verified `COMBAT_KILL_XP.md:22`), and exact resolution of
   `WillowGlobals.PlayThroughBasedBalanceModifiers` (populated at `PlaythroughToBalance - 1`, plain `FloatProperty`
   multipliers, closing `crates/ow-balance/src/playthrough.rs`'s `NotRead` questions);
3. exact `ExpEarn(int Exp, EExperienceSource Source, optional EExperienceType ExpType)` reconciliation with
   `NATIVE_MISSION_SCRIPT_BRIDGE.md:346`, plus the `ApplyExpPointsToExpLevel` guards (`WPC.PlayerClass`,
   `WPC.bSuppressCoopLevelUpDing`), the pool snapshot tail (`LastCurrentValue` / `LastMinValue` / `LastMaxValue` and
   `bCreatedAndNotModified`, confirming `MaxValue` is **not** written there), and the full script `ExpLevelUp` /
   `OnExpLevelChange` chain (`SetSecondWindReason(2)`, `SetGameStage`, `OnLevelUp` / `OnLevelUpNaturally`).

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
     - Calls **`IBalancedActor.GetExpLevel()`** on both sides (`player_level = WPC.GetExpLevel()`,
       `enemy_level = KilledActor.GetExpLevel()`, agreeing with `NATIVE_COMBAT_GROUNDWORK.md` §5.2a and live-verified
       `COMBAT_KILL_XP.md:22`; distinct from `IBalancedActor.GetGameStage()`, though `OnExpLevelChange` syncs the
       player pawn's `GameStage` to `PRI.ExpLevel`), and computes `diff = abs(player_level - enemy_level)`.
     - If `diff > 0`: clamps `diff = min(diff, ExpScaleByLevelDifference.Length)` and indexes `i = diff - 1`:
       - When `player_level < enemy_level` (higher-level enemy):
         `share = ExpScaleByLevelDifference[i].HigherLevelEnemyExpScale * share`.
       - When `player_level > enemy_level` (lower-level enemy):
         `share = ExpScaleByLevelDifference[i].LowerLevelEnemyExpScale * share`.
     - If `diff == 0` or either side lacks `IBalancedActor`, `share` is unchanged.
   - **Playthrough and over-level combat XP multiplier (`BalanceModifierDefinition`; resolves
     `crates/ow-balance/src/playthrough.rs` open questions):**
     - **How `WillowGlobals.PlayThroughBasedBalanceModifiers` is populated and indexed:** when empty, the engine
       allocates 4 slots (`0..=3`) and stores each `BalanceModifierDefinition` at index
       **`PlaythroughToBalance - 1`** (1-based `PlaythroughToBalance`: Normal = `1` -> index `0`, TVHM = `2` -> index
       `1`, UVHM = `3` -> index `2`). Lookups then index `PlayThroughBasedBalanceModifiers[pt]` by 0-based playthrough
       index `pt` (default `0` when `WillowGameReplicationInfo` is absent). All multiplier fields below are plain
       `FloatProperty` scalars/arrays, **not** `AttributeInitializationData`.
     - Reads `player_level = WPC.PlayerReplicationInfo.ExpLevel` (`0` if `PlayerReplicationInfo` is not a
       `WillowPlayerReplicationInfo`) and 0-based `pt` from `WillowGameReplicationInfo`.
     - If `pt > 1` (Playthrough 3 / UVHM): fetches `PlayThroughBasedBalanceModifiers[pt]` and scans its
       `BalanceModifiers` array **backward from the last element to index 0** for the first entry with
       `MinEffectiveLevel <= player_level`, returning plain float `entry.XPGainedFromCombatMultiplier` (kind 1;
       `XPGainedFromQuestsMultiplier` for kind 2), or `1.0` if no entry or definition exists.
     - Else (`pt == 0` or `pt == 1`, Normal / TVHM): if `player_level >= 50` (constant base cap `50`), fetches
       `PlayThroughBasedBalanceModifiers[2]` (Playthrough 3 / `PlaythroughToBalance == 3`) and returns plain float
       `ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[pt]` (or `1.0` if missing); when `player_level < 50`,
       returns `1.0`.
   - **Integer truncation:** computes `awarded = (int)(playthrough_mult * share)` (truncating toward zero to a signed
     32-bit `int`; passed as an integer, never a float, matching `NATIVE_COMBAT_GROUNDWORK.md` §5.2).
   - **Award:** calls `WPC.ExpEarn(awarded, EES_XPCombat (1), EXPERIENCE_Combat (1))` (matching
     `NATIVE_COMBAT_GROUNDWORK.md:434` and `NATIVE_MISSION_SCRIPT_BRIDGE.md:346`).
   - **Telemetry:** if `KilledActor` implements `IBalancedActor`, records a Leviathan XP-source telemetry event
     (non-gameplay).

### 2.4 `WillowPlayerController.ExpEarn`, `GetExpPointsRequiredForLevel`, `GetMaxExpLevel`, and level-up

1. **`WillowPlayerController.ExpEarn(int Exp, EExperienceSource Source, optional EExperienceType ExpType)` (native;
   agrees with `NATIVE_MISSION_SCRIPT_BRIDGE.md:346`):**
   - Resolves `WPC.ExpPool` (`ResourcePoolReference`) and casts the resolved pool to `ExperienceResourcePool`. If
     missing, returns without action.
   - Inside the experience pool's grant routine (taking `Exp`, `Source`, and `ExpType`; omitted `ExpType` defaults to
     `EXPERIENCE_Generic (0)`, so mission turn-ins with `Source` 2 or 4 and omitted `ExpType` use `type_scale = 1.0`):
     - Selects `type_scale`: `ExpCombatPointsScale` when `ExpType == EXPERIENCE_Combat (1)`, `ExpMissionPointsScale`
       when `ExpType == EXPERIENCE_Mission (2)`, else `1.0` (`EXPERIENCE_Generic (0)` or other).
     - Computes `cap`: if the pool's `Owner` casts to `WillowPlayerController`, `cap =
       (float)WPC.GetExpPointsRequiredForLevel(WPC.GetMaxExpLevel())`; else `2147483647`.
     - Only when `CurrentValue < cap`:
       - Computes `new_val = (float)Exp * type_scale * ExpAllPointsScale + CurrentValue`.
       - Clamps `new_val` to `[0.0, cap]`.
       - If `new_val > CurrentValue`: records Leviathan XP telemetry with `(WPC, Source, (int)(new_val -
         CurrentValue))`, stores `CurrentValue = new_val`, and updates the pool's modified timestamp.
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
     `min(cap, (int)ExpPool.CurrentValue)` (`0` if `ExpPool` is unresolved).
5. **Level-up trigger (experience pool per-frame update and `ApplyExpPointsToExpLevel(bool bCheated)`):**
   - `ExperienceResourcePool` overrides the pool's per-frame update: it runs the base `ResourcePool` per-frame update
     and then immediately calls `ApplyExpPointsToExpLevel(false)`.
   - `ApplyExpPointsToExpLevel(bool bCheated)` (native, script-callable):
     - Requires `Definition != None`, `Owner` casts to `WillowPlayerController` (`WPC`), `WPC.PlayerReplicationInfo`
       casts to `WillowPlayerReplicationInfo` (`PRI`), and `WPC.PlayerClass != None` (declared `PlayerClassDefinition`
       property on `WillowPlayerController`; fitted, `UNVERIFIED`).
     - Initializes `did_level_up = false`.
     - If `(float)PRI.ExpPointsNextLevelAt <= CurrentValue`:
       - Loops while `(float)PRI.ExpPointsNextLevelAt <= CurrentValue`:
         - Breaks if `PRI.ExpPointsNextLevelAt < 1` or `PRI.ExpLevel >= WPC.GetMaxExpLevel()`.
         - Invokes script `WPC.ExpLevelUp(bCheated)`.
         - If `WPC.bSuppressCoopLevelUpDing` (declared `BoolProperty` on `WillowPlayerController`; fitted,
           `UNVERIFIED`) is clear, sets `did_level_up = true`.
       - After the loop, if `did_level_up`: increments `PRI.LevelUpCount += 1`, triggers the unread HUD/replication
         level-up notification helper, runs the pool snapshot tail below, and returns.
     - Otherwise clears `WPC.bSuppressCoopLevelUpDing = false` and runs the pool snapshot tail.
     - **Pool snapshot tail (does NOT write `MaxValue`):** if `ResourcePool.bCreatedAndNotModified` is true and
       `abs(CurrentValue - LastCurrentValue) > 0.0001` (compared in double precision), clears
       `bCreatedAndNotModified = false`; then unconditionally copies `LastCurrentValue = CurrentValue`,
       `LastMinValue = MinValue`, and `LastMaxValue = MaxValue`. (Implementers must **not** invent a fallback
       `MaxValue` formula or a synthetic `bSuppressLevelUpCount` property.)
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
resolvers are now read. Every native `AttributeContextResolver` subclass overrides context resolution directly in
native code; subclasses without a native override inherit the base fallback, which dispatches the UnrealScript
`GetAttributeContext(Attribute, Source)` event.

### 3.1 `WillowGame.SkillAttributeContextResolver` (native C++ override, NOT script-only)

**Evidence and correction:** In `WillowGame.upk`, `WillowGame.SkillAttributeContextResolver` declares zero UnrealScript
functions — only the two properties `AssociatedSkill` (`SkillDefinition`) and `AssociatedSkillPathName`
(`Core.Object.NameBasedObjectPath`, holding `PathComponentNames[6]` and `IsSubobjectMask`). In the executable, its
native class overrides context resolution directly with the C++ routine below (whereas script-only resolvers such as
`DesignerAttributeContextResolver` inherit the base fallback and define UnrealScript `GetAttributeContext`). This
corrects `NATIVE_ATTRIBUTES.md` section 5 and `NATIVE_RESOLVE_CONTEXT.md:145` (which labeled it script-only), aligns
with `NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md` section 2.2's `Skill.Refresh` shortcut, and resolves
`crates/ow-attr/src/context_resolvers/pending.rs:107`:

1. If `Source == None`: returns `None`.
2. Casts `Source` to `Engine.Controller` and fetches `WorldInfo`.
3. **Non-`Controller` passthrough:** if `Source` is NOT a `Controller` (e.g. a `Skill` object passed directly by
   `Skill.UpdateSkillEffectContexts`) or `WorldInfo == None`, returns **`Source` unchanged**.
4. Casts `WorldInfo.Game` to `WillowGameInfo` and calls `GetSkillManager()` (spawning the `SkillEffectManager` on
   authority if absent). If either is None, returns `None`.
5. Looks up the active skill for `Controller` on `SkillEffectManager`:
   - If `AssociatedSkill != None`: calls `SkillEffectManager.GetActiveSkillForInstigator(Controller, AssociatedSkill)`,
     which reads `AssociatedSkill.ObjectName` and delegates to `GetActiveSkillForInstigatorByName`.
   - Else (`AssociatedSkill == None`): reads the leaf `FName` from `AssociatedSkillPathName.PathComponentNames[5]` (the
     sixth name slot of `Core.Object.NameBasedObjectPath`) and calls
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

All five `SkillConstraints` evaluator classes and the unread Maya behavior evaluators implement native evaluation over
their own constraint fields. Every remaining `NotRead` gap in `crates/ow-skills/src/action_skill.rs` is now resolved:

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

1. **Kill XP and level-up (extend existing `crates/ow-balance/src/xp.rs`, `crates/ow-balance/src/playthrough.rs`,
   `crates/ow-combat/src/xp.rs`, and `crates/ow-world`, Off):**
   - Extend the existing `WillowExperiencePipeline` / `ow-balance` bindings with section 2's deltas (unoccupied
     `WillowVehicle` zero-return, `VehicleVSCharacterExpModifier`, independent `DamageSource` / `TypeDefinition`
     matches in `DamageTypeExpModifiers`, and `PlayThroughBasedBalanceModifiers` lookup at `PlaythroughToBalance - 1`
     when populated, refusing `NotRead` if unpopulated/unloaded for `pt >= 2` or `player_level >= 50`).
   - Bind `WillowPlayerController.ExpEarn(int Exp, EExperienceSource Source, optional EExperienceType ExpType)`
     (preserving `ExpType` defaulting to `EXPERIENCE_Generic (0)` for mission XP), `GetExpPointsRequiredForLevel`,
     `GetMaxExpLevel` (`50` without DLC cap expansions), `GetExpPoints`, and
     `ExperienceResourcePool.ApplyExpPointsToExpLevel` (checking declared `WPC.PlayerClass` and
     `WPC.bSuppressCoopLevelUpDing`, updating `LastCurrentValue`/`LastMinValue`/`LastMaxValue` +
     `bCreatedAndNotModified`, and never modifying `MaxValue` or inventing fields).
   - Under settled hub ruling `2026-12-04-26` (extending `2026-12-04-05`'s explicit headless Off presentation stand-in,
     section 7), Leviathan XP/points telemetry, HUD/LCD XP bar updates (`UpdateLcdExp`, `BroadcastLocalizedMessage`,
     `ClientOnExpLevelChange`), the post-`LevelUpCount` replication/HUD notification helper, and
     `SetNeedsUpdateOnlineGameSettings` may no-op and log as harness inputs when enabled, while keeping all XP math,
     truncation, pool values, skill points, `SetSecondWindReason(2)`, `SetGameStage`, and level-up behaviors strict.
   - **Synthetic tests:** (a) on-foot kill with `BaseEnemyExperienceFormula`, `ExpAwardWeights[0]`, and
     `ExpScaleByLevelDifference` higher/lower/equal level via `IBalancedActor.GetExpLevel()`; (b) unoccupied
     `WillowVehicle` returns `0.0` XP; (c) player in vehicle killing on-foot enemy applies
     `VehicleVSCharacterExpModifier`; (d) crit kill multiplies by `ExpScaleForCriticalHitKills`, and
     `DamageTypeExpModifiers` matches `DamageSource` (`IsChildOf`) and `TypeDefinition` (pointer equality)
     independently; (e) `AwardCombatExperienceToParty` truncates `(playthrough_mult * share)` toward zero to `i32`
     (passed as int to `ExpEarn(awarded, 1, 1)`), and `AwardCombatExperience` guards duplicate kills via
     `bAwardedExperienceForKill`; (f) `ExpEarn` clamps `CurrentValue` to `[0.0, cap]`, mission `ExpEarn(xp, 2)` with
     omitted `ExpType` scales by `1.0` (`EXPERIENCE_Generic`), and `ApplyExpPointsToExpLevel` loops multi-level jumps
     (updating `ExpLevel`, `GeneralSkillPoints`, `SetSecondWindReason(2)`, `ExpPointsNextLevelAt`, `LevelUpCount`,
     `LastCurrentValue`/`LastMinValue`/`LastMaxValue`, and `bCreatedAndNotModified` without touching `MaxValue`).
2. **Context resolvers (`crates/ow-attr/src/context_resolvers/`, Off):**
   - **`SkillAttributeContextResolver`** (replacing `crates/ow-attr/src/context_resolvers/pending.rs:107`'s `Skill`
     `NotRead` stub): implement section 3.1 (non-`Controller` passthrough; `Controller` lookup via `SkillEffectManager`
     by `AssociatedSkill` or `AssociatedSkillPathName.PathComponentNames[5]`, matching `ObjectName` regardless of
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

## 6. Live bl-sdk confirmation checks (not yet run; unverified deltas only)

Note: on-foot bullymong kill XP and lower-level differences (`d = 1..4`) are already confirmed across 7 live kills in
[COMBAT_KILL_XP.md](COMBAT_KILL_XP.md). The checks below target only the remaining unverified deltas:

1. **Kill XP deltas:** verify a crit kill (`ExpScaleForCriticalHitKills`), a higher-level enemy (`d > 0`
   `HigherLevelEnemyExpScale`), a vehicle kill vs on-foot (`VehicleVSCharacterExpModifier`), an unoccupied
   `WillowVehicle` kill (`0.0`), and a Playthrough 3 / level-50+ kill (`PlayThroughBasedBalanceModifiers` at
   `PlaythroughToBalance - 1`), plus a mission turn-in `ExpEarn(xp, Source, omitted)` confirming `ExpType = Generic`.
2. **Level-up loop:** award enough XP via `ExpEarn` to cross two levels in one call and confirm
   `ApplyExpPointsToExpLevel` increments `ExpLevel` twice, awards both levels' `GeneralSkillPoints`, increments
   `LevelUpCount` once (respecting `bSuppressCoopLevelUpDing`), snapshots `LastCurrentValue`/`LastMinValue`/
   `LastMaxValue` without changing `MaxValue`, and updates `ExpPointsNextLevelAt`.
3. **Context resolvers and `AssociatedSkillPathName`:** inspect `SkillAttributeContextResolver` on Maya's
   `WillowPlayerController` vs a `Skill` object, specifically confirming `AssociatedSkill == None` lookup via
   `AssociatedSkillPathName` (`NameBasedObjectPath.PathComponentNames[5]` vs whole-string `FName` or last segment after
   `.`/`:` with unquoting); also check `StatusEffectChanceModifierResolver` on a `WillowPawn` (`IStatusEffectTarget`).
4. **Evaluators:** evaluate `HealthStateExpressionEvaluator` with both `bHealthy` and `bInjured` true on an injured
   Maya, and `PostureStateExpressionEvaluator` while standing, crouched, injured, and sprinting.

## 7. Settled hub ruling and open items

1. **Hub ruling recorded (2026-12-04, `ParityMode::Off` only, `ParityMode::Reference` unchanged, UNVERIFIED in game):**
   approved extending `2026-12-04-05`'s explicit headless Off presentation stand-in to cover Leviathan telemetry
   (`RecordPointsEarnedEventForPlayer` and native XP events), HUD/LCD presentation hooks (`UpdateLcdExp`,
   `BroadcastLocalizedMessage`, `ClientOnExpLevelChange`), and `SetNeedsUpdateOnlineGameSettings` during XP award and
   level-up, while keeping XP arithmetic, truncation, `ExpPool.CurrentValue`, `ExpLevel`, `ExpPointsNextLevelAt`,
   `GeneralSkillPoints`, `SpecialistSkillPoints`, `SetSecondWindReason(2)`, `SetGameStage`, and
   `OnLevelUp`/`OnLevelUpNaturally` behaviors strict.
2. **Unread items left out of scope:** DLC level-cap expansion ownership predicate inside `GetMaxExpLevel` (base cap
   `50` suffices for the Phase 4 vertical slice) and `ExperienceResourcePool`'s HUD replication notification helper
   after `PRI.LevelUpCount += 1`.
