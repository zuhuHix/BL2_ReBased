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
| 1b | `WillowExperiencePipeline.AwardCombatExperienceToParty` | Delta over `NATIVE_COMBAT_GROUNDWORK.md` §5.2 & `COMBAT_KILL_XP.md`: indexes `ExpAwardWeights` by `EffectiveNumPlayers - 1`; scales by `ExpScaleByLevelDifference` via `IBalancedActor.GetExpLevel()` (static read, `UNVERIFIED` in game; agrees with Groundwork §5.2a, while `COMBAT_KILL_XP.md`'s 7 live kills verify only resulting XP for lower-level differences 1–4, not getter call identity); resolves `PlayThroughBasedBalanceModifiers` (populated at `PlaythroughToBalance - 1`, plain float multipliers for `pt > 1` or over-50 in PT0/PT1); truncates toward zero to an integer and calls `WPC.ExpEarn(awarded, EES_XPCombat (1), EXPERIENCE_Combat (1))` | high | UNVERIFIED (resulting XP for 7 on-foot lower-level kills `d = 1..4` confirmed in `COMBAT_KILL_XP.md`; getter identity and remaining deltas UNVERIFIED) |
| 1c | `WillowPlayerController.ExpEarn`, `ExperienceResourcePool`, `GetExpPointsRequiredForLevel`, `GetMaxExpLevel`, `GetExpPoints`, `ExpLevelUp` | Delta over `NATIVE_MISSION_SCRIPT_BRIDGE.md`, `NATIVE_PROGRESSION.md` §3, & `NATIVE_SAVE_LOAD.md`: `ExpEarn(int Exp, EExperienceSource Source, optional EExperienceType ExpType)` adds `Exp * type_scale * ExpAllPointsScale` clamped to `[0.0, cap]`; `GetExpPoints` compares `ExpPointsLoadedFromSavedGame` against `cap` before falling back to capped `ExpPool.CurrentValue` (correcting `NATIVE_SAVE_LOAD.md:325`); per-frame pool update runs `ApplyExpPointsToExpLevel(optional bool bCheated)` with `false` (guards `WPC.PlayerClass`, `bSuppressCoopLevelUpDing`, snapshots `LastCurrentValue`/`LastMinValue`/`LastMaxValue`, and clears `bCreatedAndNotModified` without writing `MaxValue`) calling script `ExpLevelUp` / `OnExpLevelChange` | high (pool and level loop), medium (two `WPC` guard fields fitted, `UNVERIFIED`) | UNVERIFIED |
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
1. exact vehicle adjustment (`WillowVehicle` unoccupied zero-return; killer-in-vehicle `VehicleVSCharacterExpModifier`),
   exact `DamageTypeExpModifiers` matching (`DamageSource` `IsChildOf` + independent exact `TypeDefinition` match), and
   reconciliation with `NATIVE_COMBAT_GROUNDWORK.md` §5.1 on the disabled minimum restriction (`COMBAT_KILL_XP.md:65`)
   and floating-point rounding boundaries;
2. static-read confirmation that `AwardCombatExperienceToParty` calls `IBalancedActor.GetExpLevel()` (`UNVERIFIED` in
   game; agrees with `NATIVE_COMBAT_GROUNDWORK.md` §5.2a, whereas `COMBAT_KILL_XP.md`'s 7 live kills verify only the
   resulting XP amounts for on-foot lower-level differences `d = 1..4`, not getter call identity), and exact resolution
   of `WillowGlobals.PlayThroughBasedBalanceModifiers` (populated at `PlaythroughToBalance - 1`, plain `FloatProperty`
   multipliers, closing `crates/ow-balance/src/playthrough.rs`'s `NotRead` questions);
3. exact `ExpEarn(int Exp, EExperienceSource Source, optional EExperienceType ExpType)` reconciliation with
   `NATIVE_MISSION_SCRIPT_BRIDGE.md:346`, `GetExpPoints` correction to `NATIVE_SAVE_LOAD.md:325`, plus the
   `ApplyExpPointsToExpLevel(optional bool bCheated)` guards (`WPC.PlayerClass`, `WPC.bSuppressCoopLevelUpDing`), the
   pool snapshot tail (`LastCurrentValue` / `LastMinValue` / `LastMaxValue` and `bCreatedAndNotModified`, confirming
   `MaxValue` is **not** written there), and the full script `ExpLevelUp` / `OnExpLevelChange` chain
   (`SetSecondWindReason(2)`, `SetGameStage`, `OnLevelUp` / `OnLevelUpNaturally`).

### 2.1 Script entry: `WillowGameInfo.Killed` and `AwardCombatExperience`

From `WillowGame.upk` bytecode:

1. `WillowGameInfo.Killed(Killer, KilledPlayer, KilledPawn, DamageType, Pipeline)` resolves the credited player
   controller (`KillerWPC`) and the award-to-all flag:
   - Casts `Killer` to `WillowPlayerController`.
   - If that cast fails and `Killer.Pawn` casts to `WillowAIPawn` (`KillerAI`), uses `KillerAI.PlayerMaster` when
     present, otherwise `KillerAI.ThoughtlockMaster`.
   - Independently computes the `bAwardKillsToAllPlayers` flag from the **killing** AI pawn's class (`KillerAI` present,
     `KillerAI.AIClass` present, and `KillerAI.AIClass.bAwardKillsToAllPlayers` true — refining
     `NATIVE_COMBAT_GROUNDWORK.md` §5, which loosely attributed the flag to the victim's class).
2. When either `KillerWPC` is present or `bAwardKillsToAllPlayers` is true, and `KilledPawn.IsHumanControlled()` is
   false:
   - Reads the critical-kill flag from `KilledPawn.bWasLastDamageACriticalHit` when `KilledPawn` casts to `WillowAIPawn`
     (otherwise false).
   - **When `KillerWPC` is present:** calls `WillowExperiencePipeline.CalculateExperiencePointsForKill` with **`KillerWPC`**
     as its controller argument (along with `KilledPawn`, the critical flag, `DamageType`, and
     `Actor.GetPipelineDamageType(Pipeline)`), then calls `AwardCombatExperience` with **`KillerWPC`**, `KilledPawn`,
     and the returned XP total (followed by the champion and skill-kill dialog and player-event hooks).
   - **When `KillerWPC` is absent (`None`) and `bAwardKillsToAllPlayers` is true** (reconciling with
     `NATIVE_COMBAT_GROUNDWORK.md` §5 and `COMBAT_KILL_XP.md:71`): calls
     `WillowExperiencePipeline.CalculateExperiencePointsForKill` with **`None`** as its controller argument (along with
     `KilledPawn`, the critical flag, `DamageType`, and `Actor.GetPipelineDamageType(Pipeline)`), then calls
     `AwardCombatExperience` with **`None`**, `KilledPawn`, and the returned XP total. Passing `None` leaves the vehicle
     and critical-hit multipliers at `1.0` in `CalculateExperiencePointsForKill` and causes
     `AwardCombatExperienceToParty` to award every player `party_share` with no killer bonus.
3. `WillowGameInfo.AwardCombatExperience(KillerWPC, KilledActor, TotalExpPoints)`:
   - If `KilledActor` casts to `WillowAIPawn`, checks `bAwardedExperienceForKill`; if already true, returns immediately
     (one-shot guard preventing duplicate XP from the same enemy). Otherwise sets `bAwardedExperienceForKill` to true.
   - Calls `WillowExperiencePipeline.AwardCombatExperienceToParty(TotalExpPoints, KillerWPC, KilledActor)`.

### 2.2 `WillowExperiencePipeline.CalculateExperiencePointsForKill`

Signature: `native static final function float CalculateExperiencePointsForKill(WillowPlayerController KillerWPC,
Pawn KilledPawn, bool bCriticalHit, class<DamageType> DamageSource, DamageTypeDefinition DamageTypeDef)`.

1. **Globals lookup:** fetches `GlobalsDefinition` from `WillowGlobals`.
2. **Base XP (`base_xp`):** starts at `0.0`. When `GlobalsDefinition` is present, evaluates
   `GlobalsDefinition.BaseEnemyExperienceFormula` (`AttributeInitializationData`) against context `KilledPawn` (with no
   override context) and rounds the result to single precision (`f32`).
   - **Reconciliation with `NATIVE_COMBAT_GROUNDWORK.md` §5.1 (minimum floor):** `NATIVE_COMBAT_GROUNDWORK.md` §5.1
     wrote `max(10, ...)` for `Init_BaseEnemyExperience`, but as [COMBAT_KILL_XP.md](COMBAT_KILL_XP.md) (line 65) records
     from the installed data, `bEnableMinValueRestriction` is false (the minimum value `10` is present in the asset but
     disabled). The evaluator honors that flag, so no `10`-XP floor is enforced (no real enemy class hits it anyway,
     since the smallest tier multiplier `0.5` yields at least `25` at level 1).
3. **Vehicle adjustment (`step_b_xp`):** starts from `base_xp` and leaves it unchanged whenever `KillerWPC`,
   `KilledPawn`, or `GlobalsDefinition` is absent. Otherwise:
   - Checks whether the killer is in a vehicle via `KillerWPC.IsInVehicle(bCheckBase = false)` (true when
     `KillerWPC.Pawn` is present and `KillerWPC.Pawn.GetVehicle()` is non-None).
   - Checks whether the victim is a vehicle via `KilledPawn.GetVehicle()` being non-None.
   - **Victim is a vehicle:** casts `KilledPawn` to `WillowVehicle`. If that cast succeeds and no seat in
     `WillowVehicle.Seats` holds a non-None seat pawn with a non-None `Controller` (an unoccupied vehicle), returns
     **`0.0` immediately** without applying step 4. Otherwise the vehicle multiplier stays `1.0`.
   - **Killer is in a vehicle and victim is not:** evaluates `GlobalsDefinition.VehicleVSCharacterExpModifier`
     (`AttributeInitializationData`) against context `KilledPawn`, rounds that multiplier to single precision (`f32`),
     and multiplies it by `base_xp` in single precision (`f32`) to produce `step_b_xp`.
   - **Neither is in a vehicle:** `step_b_xp` remains `base_xp`.
4. **Critical-hit and damage-type multipliers:** starts with `crit_mult`, `source_mult`, and `type_mult` each equal to
   `1.0`.
   - When `KillerWPC` is present and `bCriticalHit` is true, replaces `crit_mult` with
     `KillerWPC.ExpScaleForCriticalHitKills`.
   - When `GlobalsDefinition` is present:
     - If `DamageSource` is non-None, searches `GlobalsDefinition.DamageTypeExpModifiers` in list order for the first
       entry whose `DamageSource` is non-None and is an ancestor of (or identical to) the kill's `DamageSource`
       (`IsChildOf`, walking `SuperStruct`), taking that entry's `Multiplier` as `source_mult`.
     - Independently, if `DamageTypeDef` is non-None, searches `GlobalsDefinition.DamageTypeExpModifiers` in list order
       for the first entry whose `TypeDefinition` is the exact same object as `DamageTypeDef`, taking that entry's
       `Multiplier` as `type_mult`.
5. **Final product and rounding reconciliation with `NATIVE_COMBAT_GROUNDWORK.md` §5.1:** `base_xp` (step 2) and the
   vehicle-adjusted `step_b_xp` (step 3) are each rounded to single precision (`f32`) before step 4. In step 5, the four
   single-precision factors are multiplied left-to-right (`crit_mult * step_b_xp * source_mult * type_mult`) at wider
   floating-point precision with no intermediate single-precision rounding between the three multiplies (the exact
   floating-point rounding precision in the running game is `UNVERIFIED`), and rounded once to single precision (`f32`) when returned to
   UnrealScript. No integer rounding occurs in `CalculateExperiencePointsForKill` (agreeing with
   `NATIVE_COMBAT_GROUNDWORK.md` §5.1, which summarized the whole routine as single precision without separating the
   intermediate product).

### 2.3 `WillowExperiencePipeline.AwardCombatExperienceToParty`

Signature: `native static final function AwardCombatExperienceToParty(float TotalExpPoints,
WillowPlayerController KillerWPC, Actor KilledActor)`.

1. Fetches `WorldInfo.GRI` (`GameReplicationInfo`) and `GlobalsDefinition`. If either `WorldInfo` or `GRI` is absent,
   returns without action.
2. **Party split weights (`killer_share`, `party_share`):**
   - Reads `EffectiveNumPlayers` from `WorldInfo.Game` (defaulting to `1` if `WorldInfo.Game` is absent) and subtracts
     `1` for the zero-based table index.
   - Defaults `weight` to `1.0` and `killer_bonus` to `0.0`.
   - When `GlobalsDefinition` is present and the index is within `GlobalsDefinition.ExpAwardWeights`, reads `ExpWeight`
     and `KillerExpBonus` from that entry.
   - Computes `killer_share = (killer_bonus + weight) * TotalExpPoints` and `party_share = weight * TotalExpPoints`.
3. **Per-player distribution:** visits each entry of `GRI.PRIArray` in list order. For every non-None `PRI` whose
   `PRI.Owner` casts to `WillowPlayerController` (`WPC`):
   - Selects `killer_share` when `WPC` is `KillerWPC`, otherwise `party_share` (so when `KillerWPC` is `None`, every
     player receives `party_share`).
   - **Level-difference multiplier (`GlobalsDefinition.ExpScaleByLevelDifference`):** queries `IBalancedActor` on both
     `WPC` and `KilledActor`. When both implement `IBalancedActor` and `GlobalsDefinition` is present:
     - Invokes **`IBalancedActor.GetExpLevel()`** on both sides (**static read, `UNVERIFIED` in game**; agrees with
       `NATIVE_COMBAT_GROUNDWORK.md` §5.2a, while the 7 live kills in [COMBAT_KILL_XP.md](COMBAT_KILL_XP.md) verify
       only the resulting XP numbers for lower-level differences `d = 1..4`, not which `IBalancedActor` getter was
       invoked — distinct from `IBalancedActor.GetGameStage()`, though `OnExpLevelChange` syncs the player pawn's
       `GameStage` to `PRI.ExpLevel`), and takes `diff = abs(player_level - enemy_level)`.
     - When `diff` is greater than zero, clamps it to at most the length of `ExpScaleByLevelDifference` and reads the
       entry at `diff - 1`: multiplying `share` by `HigherLevelEnemyExpScale` when the enemy's level exceeds the
       player's, or by `LowerLevelEnemyExpScale` when the player's level exceeds the enemy's.
     - When levels are equal or either side lacks `IBalancedActor`, leaves `share` unchanged.
   - **Playthrough and over-level combat XP multiplier (`BalanceModifierDefinition`; resolves
     `crates/ow-balance/src/playthrough.rs` open questions):**
     - **How `WillowGlobals.PlayThroughBasedBalanceModifiers` is populated and indexed:** when empty, the engine
       allocates 4 slots (`0..=3`) and stores each `BalanceModifierDefinition` at index
       **`PlaythroughToBalance - 1`** (1-based `PlaythroughToBalance`: Normal = `1` -> index `0`, TVHM = `2` -> index
       `1`, UVHM = `3` -> index `2`). Lookups then index `PlayThroughBasedBalanceModifiers[pt]` by 0-based playthrough
       index `pt` (defaulting to `0` when `WillowGameReplicationInfo` is absent). All multiplier fields below are plain
       `FloatProperty` scalars or arrays, **not** `AttributeInitializationData`.
     - Reads the player's `ExpLevel` from `WPC.PlayerReplicationInfo` (`0` if `PlayerReplicationInfo` is not a
       `WillowPlayerReplicationInfo`) and the 0-based playthrough index `pt` from `WillowGameReplicationInfo`.
     - When `pt` is `2` or higher (Playthrough 3 / UVHM): fetches `PlayThroughBasedBalanceModifiers[pt]` and searches
       its `BalanceModifiers` array backward from the last entry down to the first for the first entry whose
       `MinEffectiveLevel` is at most the player's level, returning plain float `XPGainedFromCombatMultiplier` (kind 1;
       `XPGainedFromQuestsMultiplier` for kind 2), or `1.0` if no entry or definition exists.
     - Otherwise (`pt` is `0` or `1`, Normal / TVHM): when the player's level is at least `50` (constant base cap `50`),
       fetches `PlayThroughBasedBalanceModifiers[2]` (Playthrough 3 / `PlaythroughToBalance == 3`) and returns plain
       float `ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[pt]` (or `1.0` if missing); below level `50`,
       returns `1.0`.
   - **Integer truncation:** multiplies `share` by the playthrough multiplier and truncates toward zero to a signed
     integer (passed as an integer, never a float, matching `NATIVE_COMBAT_GROUNDWORK.md` §5.2).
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
4. **`WillowPlayerController.GetExpPoints()` (native; corrects `NATIVE_SAVE_LOAD.md:325-333`):**
   - Computes the current installation's maximum-level experience cap (`GetExpPointsRequiredForLevel(GetMaxExpLevel())`).
   - Reads the controller's `ExpPointsLoadedFromSavedGame` field (the same field returned by
     `GetExpPointsLoadedFromSavedGame`) and compares it directly against that cap:
     - **Over-cap saved XP bypass:** if `ExpPointsLoadedFromSavedGame` is strictly greater than the cap (for example, a
       higher-level save loaded on an installation without the corresponding level-cap DLC), returns
       `ExpPointsLoadedFromSavedGame` immediately without reading `ExpPool`.
     - **Normal capped pool read:** otherwise (`ExpPointsLoadedFromSavedGame` is at most the cap), reads
       `ExpPool.CurrentValue` (defaulting to `0.0` if `ExpPool` is unresolved), truncates toward zero to a signed
       integer, and returns the smaller of that integer and the cap.
   - **Reconciliation with `NATIVE_SAVE_LOAD.md:325-333`:** `NATIVE_SAVE_LOAD.md` described the first comparison as
     `loaded <= current` rather than `loaded <= cap`. Re-checking the native routine confirms it compares the saved XP
     field against the cap first, not against the live pool value: if `ExpPool` has not yet been restored (`0`) while
     `ExpPointsLoadedFromSavedGame` is positive and at or below the cap (for example `100 <= cap`), `GetExpPoints()`
     itself returns `0` (the truncated pool value). Protecting a below-cap loaded value against an incomplete load
     during save creation is handled separately by `AttemptPostSaveGameCreateFixup` (`NATIVE_SAVE_LOAD.md:313`),
     whereas `GetExpPoints()` preserves over-cap saved XP when the current cap is lower. (`UNVERIFIED` in game; live
     check in section 6.)
5. **Level-up trigger (experience pool per-frame update and `ApplyExpPointsToExpLevel(optional bool bCheated)`):**
   - `ExperienceResourcePool` overrides the pool's per-frame update: it runs the base `ResourcePool` per-frame update
     and then immediately calls `ApplyExpPointsToExpLevel(false)`.
   - `ApplyExpPointsToExpLevel(optional bool bCheated)` (native, script-callable; `optional` confirmed in
     `WillowGame.upk`, matching `NATIVE_MISSION_SCRIPT_BRIDGE.md`):
     - **Entry guards:** requires `Definition` to be present, `Owner` to cast to `WillowPlayerController` (`WPC`),
       `WPC.PlayerClass` to be present (declared `PlayerClassDefinition` property on `WillowPlayerController`; fitted,
       `UNVERIFIED`), and `WPC.PlayerReplicationInfo` to cast to `WillowPlayerReplicationInfo` (`PRI`). If any guard
       fails, returns immediately without leveling up, without changing `WPC.bSuppressCoopLevelUpDing`, and without
       running the pool snapshot tail.
     - **Level-up progression and suppression tracking:** tracks whether at least one unsuppressed level-up occurs
       during this call.
       - **Unmet threshold:** when `CurrentValue` is strictly less than `PRI.ExpPointsNextLevelAt` (as a single-precision
         float), skips `ExpLevelUp`, clears `WPC.bSuppressCoopLevelUpDing` to false (declared `BoolProperty` on
         `WillowPlayerController`; fitted, `UNVERIFIED`), and runs the pool snapshot tail.
       - **Threshold met (`CurrentValue` at least `PRI.ExpPointsNextLevelAt`):** repeatedly checks whether
         `PRI.ExpPointsNextLevelAt` is at least `1` and `PRI.ExpLevel` is strictly below `WPC.GetMaxExpLevel()`. As long
         as both hold and `CurrentValue` remains at least `PRI.ExpPointsNextLevelAt`, calls script
         `WPC.ExpLevelUp(bCheated)` and marks an unsuppressed level-up whenever `WPC.bSuppressCoopLevelUpDing` is false
         after that call; otherwise stops the loop immediately.
       - **Cap or non-positive threshold stop on entry (zero level-ups):** when the loop exits immediately because
         `PRI.ExpPointsNextLevelAt` is less than `1` or `PRI.ExpLevel` is already at or above `GetMaxExpLevel()`, no
         unsuppressed level-up is recorded; the routine skips `PRI.LevelUpCount` and the unread notification helper,
         clears `WPC.bSuppressCoopLevelUpDing` to false, and runs the pool snapshot tail.
       - **All-suppressed level-ups:** when one or more `ExpLevelUp` calls run but `WPC.bSuppressCoopLevelUpDing`
         remains true after every call, no unsuppressed level-up is recorded; the routine skips `PRI.LevelUpCount` and
         the unread notification helper, clears `WPC.bSuppressCoopLevelUpDing` to false, and runs the pool snapshot
         tail.
       - **At least one unsuppressed level-up:** when at least one `ExpLevelUp` call completes with
         `WPC.bSuppressCoopLevelUpDing` false (even if a subsequent iteration stops at the level cap, a non-positive
         threshold, or an unmet threshold), increments `PRI.LevelUpCount` by `1` (once for the entire call regardless of
         how many levels were gained), invokes the unread post-`LevelUpCount` HUD/replication notification helper, runs
         the pool snapshot tail, and returns without running the post-loop `WPC.bSuppressCoopLevelUpDing` clear.
     - **Pool snapshot tail (does NOT write `MaxValue`):** when `ResourcePool.bCreatedAndNotModified` is true and the
       absolute difference between `CurrentValue` and `LastCurrentValue` exceeds `0.0001` (evaluated in double
       precision), clears `bCreatedAndNotModified` to false; then unconditionally copies `CurrentValue`, `MinValue`, and
       `MaxValue` into `LastCurrentValue`, `LastMinValue`, and `LastMaxValue` respectively. (Implementers must **not**
       invent a fallback `MaxValue` formula or a synthetic `bSuppressLevelUpCount` property.)
6. **Level-up script (`WillowPlayerController.ExpLevelUp` and `OnExpLevelChange`, `WillowGame.upk`):**
   - `ExpLevelUp(bool bCheated)`: when `PRI.ExpLevel` is strictly below `GetMaxExpLevel()`:
     - Increments `PRI.ExpLevel` by `1`.
     - Evaluates `GlobalsDefinition.GeneralSkillPointsPerLevelUp` against `Self`, truncates to an integer, adds it to
       `PRI.GeneralSkillPoints`, and calls `WillowLeviathanService.RecordPointsEarnedEventForPlayer`.
     - Evaluates `GlobalsDefinition.SpecialistSkillPointsPerLevelUp` against `Self`, truncates to an integer, and adds
       it to `PRI.SpecialistSkillPoints`.
     - Calls `FireSkillPointsChangedDelegates(PRI.GeneralSkillPoints)`.
     - If `GeneralSkillPoints` crossed from `0` to positive, increments `PlayerClass.GotFirstSkillPointStatID` and
       `STAT_PLAYER_FIRST_SKILL_POINT`.
     - Calls `BroadcastLocalizedMessage(ExperienceFeedbackMessage, PRI.ExpLevel, PRI)`.
     - When `MyWillowPawn` is present, calls `MyWillowPawn.SetSecondWindReason(2)` (level-up Second Wind).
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

1. When `Source` is absent (`None`), returns `None`.
2. Casts `Source` to `Engine.Controller` and fetches `WorldInfo`.
3. **Non-`Controller` passthrough:** when `Source` is not a `Controller` (for example, a `Skill` object passed directly
   by `Skill.UpdateSkillEffectContexts`) or `WorldInfo` is absent, returns **`Source` unchanged**.
4. Casts `WorldInfo.Game` to `WillowGameInfo` and fetches its `SkillEffectManager` via `GetSkillManager()` (spawning
   the manager on authority if absent). If either is absent, returns `None`.
5. Queries `SkillEffectManager` for the controller's active skill:
   - When `AssociatedSkill` is set, calls `SkillEffectManager.GetActiveSkillForInstigator(Controller, AssociatedSkill)`,
     which reads `AssociatedSkill.ObjectName` and delegates to `GetActiveSkillForInstigatorByName`.
   - When `AssociatedSkill` is absent, reads the leaf `FName` from `AssociatedSkillPathName.PathComponentNames[5]` (the
     sixth name slot of `Core.Object.NameBasedObjectPath`) and calls
     `SkillEffectManager.GetActiveSkillForInstigatorByName(Controller, Name)`.
   - `GetActiveSkillForInstigatorByName` searches `SkillEffectManager.ActiveSkills` in list order and returns the
     **first** non-None `Skill` whose `Definition` is non-None, whose `SkillInstigator` matches `Controller`, and whose
     `Definition.ObjectName` matches the requested `FName` (without filtering by `SkillState`, so both Active and Paused
     skills match). If no entry matches, returns `None`.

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

1. When `Source` is absent (`None`), returns `None`.
2. Casts `Source` to `WillowPlayerController` (`WPC`) and fetches `WorldInfo`.
3. When `WPC`, `WorldInfo`, or `WPC.PlayerSkillTree` is absent, returns **`Source` unchanged**.
4. Casts `WorldInfo.Game` to `WillowGameInfo` and fetches `SkillEffectManager`. If either is absent, returns `None`.
5. Searches `WPC.PlayerSkillTree.Skills` in list order for the first entry whose `Definition.SkillType` is
   `SKILL_TYPE_Proficiency` (`4`) and whose current grade queried from `PlayerSkillTree` is strictly greater than `0`,
   and returns `SkillEffectManager.GetActiveSkillForInstigator(WPC, entry.Definition)`.
6. If no proficiency skill with grade greater than `0` exists, returns `None`.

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
3. Otherwise invokes script `WPC.CanPerformWeaponAction(0)` (passing `0`) and returns its boolean result.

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
   - Else when `WPC.Pawn.DrivenVehicle` is present (the base/vehicle reference checked when `bCheckBase` is true),
     checks whether `DrivenVehicle.GetVehicle()` is non-None and returns that vehicle.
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
   - OR (`bSprinting` and `pawn.bIsSprinting` is non-zero).
4. Returns `true` if any enabled branch holds, else `false` (all four flags false returns `false`).

### 4.5 `WillowGame.SkillExpressionEvaluator.Evaluate(Context)`

Fields: `Skill` (`SkillDefinition`), `SkillState` (`ESkillRunState`: `0 = ESS_Running`, `1 = ESS_NotRunning`).

1. Resolves the instigating `Engine.Controller` from `Context` by casting `Context` directly to `Engine.Controller`, or
   else casting `Context` to `Engine.Pawn` and taking `Pawn.Controller`.
2. Casts `WorldInfo.Game` to `WillowGameInfo`. When either the controller or `WillowGameInfo` is absent, returns
   `false`.
3. Fetches `SkillEffectManager` via `GetSkillManager()` and tests whether the target `Skill` is active for that
   controller via `SkillEffectManager.IsSkillActive`: searches `SkillEffectManager.ActiveSkills` in list order and
   considers the skill running if any non-None `Skill` entry has matching `Definition`, matching `SkillInstigator`, and
   a `SkillState` other than `SKILL_Deactivated` (so both `SKILL_Active` and `SKILL_Paused` count as running).
4. When the evaluator's `SkillState` is `ESS_Running` (`0`), returns true if the skill is running and false otherwise;
   for `ESS_NotRunning` (`1`, or any non-zero value), returns the logical negation.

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
     `GetMaxExpLevel` (`50` without DLC cap expansions), `GetExpPoints` (comparing `ExpPointsLoadedFromSavedGame`
     against `cap` first, then falling back to `min(trunc(ExpPool.CurrentValue), cap)`), and
     `ExperienceResourcePool.ApplyExpPointsToExpLevel(optional bool bCheated)` (checking declared `WPC.PlayerClass` and
     `WPC.bSuppressCoopLevelUpDing`, updating `LastCurrentValue`/`LastMinValue`/`LastMaxValue` +
     `bCreatedAndNotModified`, and never modifying `MaxValue` or inventing fields).
   - **Operative headless opt-in gate and `NotRead` boundary:** under settled hub ruling `2026-12-04-26` (extending
     `2026-12-04-05`'s explicit headless `ParityMode::Off` presentation stand-in, section 7), **only when the caller
     explicitly opts in** to the headless presentation stand-in may Leviathan XP/points telemetry
     (`RecordPointsEarnedEventForPlayer` and native XP events), HUD/LCD XP bar presentation hooks (`UpdateLcdExp`,
     `BroadcastLocalizedMessage`, `ClientOnExpLevelChange`), and `SetNeedsUpdateOnlineGameSettings` no-op and log as
     harness inputs; without that explicit headless opt-in, those calls must refuse rather than silently succeeding.
     The unread post-`LevelUpCount` notification helper inside `ApplyExpPointsToExpLevel` is **not** covered by hub
     ruling `2026-12-04-26` and **must stay a typed `NotRead` refusal** whenever an unsuppressed level-up reaches it.
     All XP math, truncation, pool values, skill points, `SetSecondWindReason(2)`, `SetGameStage`, and level-up
     behaviors stay strict.
   - **Synthetic tests:** (a) on-foot kill with `BaseEnemyExperienceFormula` (no disabled `10`-XP floor),
     `ExpAwardWeights[0]`, and `ExpScaleByLevelDifference` higher/lower/equal level via `IBalancedActor.GetExpLevel()`;
     (b) unoccupied `WillowVehicle` returns `0.0` XP; (c) player in vehicle killing on-foot enemy applies
     `VehicleVSCharacterExpModifier`; (d) crit kill multiplies by `ExpScaleForCriticalHitKills`,
     `DamageTypeExpModifiers` matches `DamageSource` (`IsChildOf`) and `TypeDefinition` (pointer equality)
     independently, and `bAwardKillsToAllPlayers` with `KillerWPC == None` passes `None` to both XP calls and awards
     every player `party_share`; (e) `AwardCombatExperienceToParty` truncates `(playthrough_mult * share)` toward zero
     to `i32` (passed as int to `ExpEarn(awarded, 1, 1)`), and `AwardCombatExperience` guards duplicate kills via
     `bAwardedExperienceForKill`; (f) `ExpEarn` clamps `CurrentValue` to `[0.0, cap]`, mission `ExpEarn(xp, 2)` with
     omitted `ExpType` scales by `1.0` (`EXPERIENCE_Generic`), `GetExpPoints` preserves over-cap
     `ExpPointsLoadedFromSavedGame` while clamping below-cap pools to `cap`, and `ApplyExpPointsToExpLevel` handles
     unmet threshold, immediate cap stop, and suppressed multi-level loops through `bSuppressCoopLevelUpDing` reset and
     the `Last*Value` / `bCreatedAndNotModified` snapshot tail (without touching `MaxValue`), while an unsuppressed
     level-up increments `LevelUpCount` once and refuses with typed `NotRead` at the unread post-`LevelUpCount` helper.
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

Note: resulting XP amounts for on-foot bullymong kills and lower-level differences (`d = 1..4`) are already confirmed
across 7 live kills in [COMBAT_KILL_XP.md](COMBAT_KILL_XP.md) (those rows verify resulting XP, not `GetExpLevel()`
getter call identity). The checks below target the remaining unverified deltas:

1. **Kill XP deltas:** verify a crit kill (`ExpScaleForCriticalHitKills`), a higher-level enemy (`d > 0`
   `HigherLevelEnemyExpScale`), `IBalancedActor.GetExpLevel()` vs `GetGameStage()` getter identity when they diverge, a
   vehicle kill vs on-foot (`VehicleVSCharacterExpModifier`), an unoccupied `WillowVehicle` kill (`0.0`), an allied AI
   `bAwardKillsToAllPlayers` kill with `KillerWPC == None`, and a Playthrough 3 / level-50+ kill
   (`PlayThroughBasedBalanceModifiers` at `PlaythroughToBalance - 1`), plus a mission turn-in
   `ExpEarn(xp, Source, omitted)` confirming `ExpType = Generic` and `GetExpPoints()` behavior for below-cap vs
   over-cap `ExpPointsLoadedFromSavedGame`.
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
2. **Unread items left out of scope (typed `NotRead`):** DLC level-cap expansion ownership predicate inside
   `GetMaxExpLevel` (base cap `50` suffices for the Phase 4 vertical slice) and `ExperienceResourcePool`'s
   post-`LevelUpCount` HUD/replication notification helper (explicitly **not** covered by hub ruling `2026-12-04-26`;
   must remain a typed `NotRead` refusal whenever an unsuppressed level-up reaches it).
