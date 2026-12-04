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

1. **Kill XP and level-up:** documents `WillowExperiencePipeline.CalculateExperiencePointsForKill` (base formula,
   unoccupied `WillowVehicle` zeroing, `VehicleVSCharacterExpModifier`, `ExpScaleForCriticalHitKills`, independent
   `DamageSource` and `TypeDefinition` matches in `DamageTypeExpModifiers`), `AwardCombatExperienceToParty`
   (`ExpAwardWeights`, `IBalancedActor` `ExpScaleByLevelDifference`, `BalanceModifierDefinition` combat multiplier,
   truncation toward zero to 32-bit signed `int`), `ExpEarn` / `ExperienceResourcePool`, `GetExpPointsRequiredForLevel`,
   `GetMaxExpLevel`, and the `ApplyExpPointsToExpLevel` / `ExpLevelUp` / `OnExpLevelChange` multi-level loop.
2. **Maya unread context resolvers:** documents the native C++ `ResolveContext` bodies of
   `SkillAttributeContextResolver` (native C++ virtual, not script-only: non-`Controller` passthrough, else
   `SkillEffectManager` lookup by `AssociatedSkill` or `AssociatedSkillPathName`), `WillowMindAttributeContextResolver`
   (`WillowMind`, else `Pawn.Controller` cast to `WillowMind`, else recurse on `Actor.Owner`),
   `StatusEffectChanceModifierResolver` (`StatusEffectsComponent`, else
   `IStatusEffectTarget.GetStatusEffectsComponent`), and `CurrentProficiencySkillAttributeContextResolver`, plus the
   scripted bodies of `DesignerAttributeContextResolver*` and `AIComponentAttributeContextResolver`.
3. **Evaluator gaps:** resolves all `NotRead` branches of `WeaponActionAvailableExpressionEvaluator` (`None`/non-`WPC`
   returns false), `HealthStateExpressionEvaluator` (short-circuiting OR across flags, zero flags returns false), and
   `VehiclePassengerExpressionEvaluator` (in-vehicle `WillowVehicle` driver vs `IsAttachedRiderSeat()` check), and
   documents `PostureStateExpressionEvaluator` and `SkillExpressionEvaluator`.

## Verification and open items

- **Verified:** nothing in the running game; every rule stays `UNVERIFIED` until confirmed via bl-sdk (section 6 of the
  verification note). Two `WillowPlayerController` guard fields in `ApplyExpPointsToExpLevel` (`PlayerClass` check and
  suppress-level-up-count flag bit) are fitted by layout order and stay `UNVERIFIED`.
- **Hub ruling recorded (2026-12-04, `ParityMode::Off` only, `ParityMode::Reference` unchanged, UNVERIFIED in game):**
  approved extending `2026-12-04-05`'s explicit headless Off presentation stand-in to cover Leviathan telemetry
  (`RecordPointsEarnedEventForPlayer` and native XP events), HUD/LCD XP updates (`UpdateLcdExp`,
  `BroadcastLocalizedMessage`, `ClientOnExpLevelChange`), and `SetNeedsUpdateOnlineGameSettings` during XP award and
  level-up while keeping all XP math, truncation, pool state, skill points, second-wind reason, game stage, and
  level-up behaviors strict.
- **No code changed**, so no runtime test or measured gate baseline moved.
