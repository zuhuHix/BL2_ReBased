## 2026-12-04: Record kill XP, level-up trigger, Maya unread context resolvers, and evaluator gaps

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-KILL-XP-AND-MAYA-RESOLVERS` (docs only, clean room).
Record: [NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md](../../verification/NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md).
Status: UNVERIFIED in the running game (static Ghidra and cooked-package analysis only).

## Context

Three Phase 4 analysis areas remained open:

1. `NATIVE_DAMAGE_DEATH.md` left the kill XP formula, level-difference scaling, damage-type and crit multipliers,
   party distribution truncation, and level-up trigger open.
2. Several context resolvers used by Maya's skills or left unread in `crates/ow-attr/src/context_resolvers/`
   (`SkillAttributeContextResolver`, `WillowMindAttributeContextResolver`, `StatusEffectChanceModifierResolver`,
   `CurrentProficiencySkillAttributeContextResolver`) lacked native readings, while `DesignerAttributeContextResolver*`
   and `AIComponentAttributeContextResolver` needed their script bodies recorded together.
3. Three Maya constraint evaluators in `crates/ow-skills/src/action_skill.rs` (`WeaponActionAvailable`, `HealthState`,
   `VehiclePassenger`) retained explicit `NotRead` edge branches, and two Maya behavior evaluators
   (`PostureStateExpressionEvaluator`, `SkillExpressionEvaluator`) were unread.

## Decision

Record the clean-room analysis and proposed `ParityMode::Off` implementer contracts in
[NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md](../../verification/NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md), with
`ParityMode::Reference` unchanged and no production code modified in this lane:

1. **Kill XP and level-up (delta over `NATIVE_COMBAT_GROUNDWORK.md` §5, `NATIVE_MISSION_SCRIPT_BRIDGE.md`,
   `NATIVE_PROGRESSION.md` §3, `NATIVE_SAVE_LOAD.md`, and `COMBAT_KILL_XP.md`):** documents `WillowGameInfo.Killed`
   (including `bAwardKillsToAllPlayers` on `KillerAI.AIClass` passing `None` as the controller argument to both XP calls
   when `KillerWPC` is absent), `WillowExperiencePipeline.CalculateExperiencePointsForKill` (disabled minimum
   restriction per `COMBAT_KILL_XP.md:65`, unoccupied `WillowVehicle` zeroing, `VehicleVSCharacterExpModifier`,
   `ExpScaleForCriticalHitKills`, independent `DamageSource` and `TypeDefinition` matches in `DamageTypeExpModifiers`,
   and single-precision vs final wider-precision rounding boundaries), `AwardCombatExperienceToParty`
   (`ExpAwardWeights`, `IBalancedActor.GetExpLevel()` `ExpScaleByLevelDifference` from static read, `UNVERIFIED` in
   game — agreeing with Groundwork §5.2a while `COMBAT_KILL_XP.md`'s 7 live kills verify only resulting XP for
   lower-level differences 1–4, not getter call identity — `PlayThroughBasedBalanceModifiers` populated at
   `PlaythroughToBalance - 1` with plain float multipliers, truncation toward zero to a signed integer passed to
   `ExpEarn(awarded, EES_XPCombat (1), EXPERIENCE_Combat (1))`),
   `ExpEarn(int Exp, EExperienceSource Source, optional EExperienceType ExpType)` / `ExperienceResourcePool`,
   `GetExpPointsRequiredForLevel`, `GetMaxExpLevel`, `GetExpPoints` (comparing `ExpPointsLoadedFromSavedGame` against
   `cap` first, correcting `NATIVE_SAVE_LOAD.md:325`), and `ApplyExpPointsToExpLevel(optional bool bCheated)`
   (`WPC.PlayerClass`, `WPC.bSuppressCoopLevelUpDing`, suppression reset and snapshot behavior across all exit paths,
   pool snapshot of `LastCurrentValue`/`LastMinValue`/`LastMaxValue` and `bCreatedAndNotModified` without modifying
   `MaxValue`) / `ExpLevelUp` / `OnExpLevelChange`.
2. **Maya unread context resolvers:** documents the native C++ context-resolution bodies of
   `SkillAttributeContextResolver` (native C++ override, not script-only — declares zero UnrealScript functions in
   `WillowGame.upk`: non-`Controller` passthrough, else `SkillEffectManager` lookup by `AssociatedSkill` or
   `AssociatedSkillPathName.PathComponentNames[5]`), `WillowMindAttributeContextResolver` (`WillowMind`, else
   `Pawn.Controller` cast to `WillowMind`, else recurse on `Actor.Owner`), `StatusEffectChanceModifierResolver`
   (`StatusEffectsComponent`, else `IStatusEffectTarget.GetStatusEffectsComponent`), and
   `CurrentProficiencySkillAttributeContextResolver`, plus the scripted bodies of `DesignerAttributeContextResolver*`
   and `AIComponentAttributeContextResolver`.
3. **Evaluator gaps:** resolves all `NotRead` branches of `WeaponActionAvailableExpressionEvaluator` (`None`/non-`WPC`
   returns false), `HealthStateExpressionEvaluator` (short-circuiting OR across flags, zero flags returns false), and
   `VehiclePassengerExpressionEvaluator` (in-vehicle `WillowVehicle` driver vs `IsAttachedRiderSeat()` check), and
   documents `PostureStateExpressionEvaluator` and `SkillExpressionEvaluator`.

## Verification and open items

- **Verified:** nothing new in the running game (resulting XP for 7 on-foot lower-level kills `d = 1..4` was already
  live-verified in `COMBAT_KILL_XP.md`, not `GetExpLevel()` getter call identity or the remaining deltas); every new
  delta stays `UNVERIFIED` until confirmed via bl-sdk (section 6 of the verification note). Two `WillowPlayerController`
  guard fields in `ApplyExpPointsToExpLevel` (`PlayerClass` and `bSuppressCoopLevelUpDing`) are fitted, `UNVERIFIED`.
- **Hub ruling recorded (2026-12-04, `ParityMode::Off` only, `ParityMode::Reference` unchanged, UNVERIFIED in game):**
  approved extending `2026-12-04-05`'s explicit headless Off presentation stand-in (gated behind explicit headless
  opt-in) to cover Leviathan telemetry (`RecordPointsEarnedEventForPlayer` and native XP events), HUD/LCD XP updates
  (`UpdateLcdExp`, `BroadcastLocalizedMessage`, `ClientOnExpLevelChange`), and `SetNeedsUpdateOnlineGameSettings`
  during XP award and level-up while keeping all XP math, truncation, pool state, skill points, second-wind reason,
  game stage, and level-up behaviors strict. The unread post-`LevelUpCount` notification helper inside
  `ApplyExpPointsToExpLevel` is **not** covered by this ruling and remains a typed `NotRead` refusal.
- **No code changed**, so no runtime test or measured gate baseline moved.
- **Review r1 (#848):** Rebased onto `origin/main` (`75ea2cdda`, resolving `GATES.md` and
  `NATIVE_PHASELOCK_TARGETING.md` cleanly); reframed section 2 as a delta over `NATIVE_COMBAT_GROUNDWORK.md`,
  `NATIVE_MISSION_SCRIPT_BRIDGE.md`, `NATIVE_PROGRESSION.md`, `COMBAT_KILL_XP.md`, and existing Rust/C++ XP code
  (`HIGH-1`); reconciled `ExpEarn` to `(int Exp, EExperienceSource Source, optional EExperienceType ExpType)`
  (`HIGH-2`) and level-difference lookup to `IBalancedActor.GetExpLevel()` (`HIGH-3`); documented
  `PlayThroughBasedBalanceModifiers` population (`PlaythroughToBalance - 1`, plain float multipliers), declared
  `WPC.bSuppressCoopLevelUpDing`, pool snapshot tail (no `MaxValue` write), and
  `AssociatedSkillPathName.PathComponentNames[5]` + live check for `#852`; folded duplicate `NATIVE_INDEX.md` XP row
  into existing rows (`MED-5`); added `SkillAttributeContextResolver` own-words evidence and cross-doc updates
  (`MED-6`); fixed int-not-float `ExpEarn` argument (`MED-7`); fixed `NATIVE_PHASELOCK_TARGETING.md` paragraph
  placement (`LOW-8`) and wording/heading polish (`LOW-9`, `LOW-10`).
- **Review r2 (#848):** Re-verified `GetExpPoints` and `GetExpPointsLoadedFromSavedGame` directly from the executable
  (confirming `GetExpPoints` compares `ExpPointsLoadedFromSavedGame` against `cap` first and correcting
  `NATIVE_SAVE_LOAD.md:325-333` and `NATIVE_INDEX.md:405`, while noting `AttemptPostSaveGameCreateFixup` protects
  below-cap partial loads); reconciled `WillowGameInfo.Killed`'s `bAwardKillsToAllPlayers` no-killer branch (passing
  `None` to both XP calls and noting the flag is read from `KillerAI.AIClass`); resolved `NATIVE_COMBAT_GROUNDWORK.md`
  §5.1 discrepancies (`COMBAT_KILL_XP.md:65` disabled minimum floor and exact single-precision vs final wider-precision
  rounding boundaries); tightened `IBalancedActor.GetExpLevel()` attribution to static read (`UNVERIFIED` in game)
  across note, summary, decision, `NATIVE_INDEX.md`, and `GATES.md`; rewrote `ApplyExpPointsToExpLevel` and §§3.1, 3.4,
  4.5 scans as behavioral prose clarifying suppression reset and snapshot effects across all exit paths; restored
  typed `NotRead` for the unread post-`LevelUpCount` helper and explicit headless opt-in gate in §5.1; restored
  `optional` in `ApplyExpPointsToExpLevel(optional bool bCheated)`.
