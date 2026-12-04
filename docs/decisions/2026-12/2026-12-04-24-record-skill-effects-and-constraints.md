## 2026-12-04: Record Skill.Refresh context tail, constraint evaluation, lifecycle order, and Maya skill-tree census

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-SKILL-EFFECTS-AND-CONSTRAINTS` (docs only, clean room).
Record: [NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md](../../verification/NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md). Status:
UNVERIFIED in the running game (static Ghidra and cooked-package analysis only).

## Context

Phase 4 work on Maya's Motion, Harmony, and Cataclysm skill trees (`ow-skills` and `#844`) had four open gaps:

1. `#844`'s `Skill.Refresh` refused non-empty `SkillEffects` as `NotRead` because the exact context-gathering and
   in-place modifier-refresh loop was not specified at implementer detail.
2. `Skill.CalculateStateBasedOnConstraints(bool)` and `CompoundExpressionEvaluator.Evaluate` needed exact precedence
   and short-circuit rules.
3. `Skill.Initialize` / `Activate` / `Deactivate` / `Pause` / `Resume` and `SkillEffectManager.ActivateSkill` /
   `DeactivateSkill` / `RefreshSkills*` needed exact script + native ordering (instance cap, kill-skill pre-refresh,
   `SkillEffects` teardown, re-entry guards).
4. Implementers needed a clean-room class-name and count census of Maya's three skill trees
   (`GD_Siren_Streaming_SF.upk`) to prioritize only the evaluator, resolver, and behavior classes Maya's skills
   actually use.

## Decision

Record the clean-room analysis, Maya class census (class names and counts only, no game-derived payloads), and proposed
`ParityMode::Off` implementer contracts in
[NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md](../../verification/NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md), with
`ParityMode::Reference` unchanged and no production code modified in this lane:

1. **`Skill.Refresh` non-empty `SkillEffects` tail:** when `SkillState != SKILL_Deactivated` and either
   `bForceRefreshModifiersNextTick` or (`bAutoUpdateContexts` and `NextContextUpdateTime <= now`), removes active
   non-simple modifiers (`AdjustModifiers(2, true)`), resolves `effect_instigator`, re-gathers `Contexts` per entry
   (shortcutting `SkillAttributeContextResolver` to `[this Skill]`, otherwise gathering `TARGET_Self` /
   `bIncludeSelfAsTarget` / `AdditionalSkillTarget` / opinion scans and calling `AttributeToModify.ResolveContext`),
   recomputes `Modifier.Value` in place via `CalculateModifierValue`, re-adds active non-simple modifiers
   (`AdjustModifiers(1, false)`), clears the force flag, and advances `NextContextUpdateTime`.
2. **Constraints and `CompoundExpressionEvaluator`:** `CalculateStateBasedOnConstraints` breaks immediately on
   `SKILL_Deactivated` and continues past `SKILL_Paused` so a later `Deactivated` overrides `Paused`;
   `CompoundExpressionEvaluator` short-circuits `Or = 0` and `And = 1` (completing all 5 Maya constraint evaluators).
3. **`Skill` lifecycle and `SkillEffectManager`:** documents exact script/native ordering (no native stack limit in
   `ActivateSkill`; kill skills refresh instigator skills before `Activate`; `DeactivateSkill` deactivates only the
   first matching non-Deactivated skill; `Deactivate` nulls modifiers and clears `SkillEffects`).
4. **Maya tree census:** 31 tree skills (1 Action, 24 Passive, 4 Kill, 2 ActionAugment), 50 effect rows (31 `Self`, 18
   `None`, 1 `Allies`, 0 `Enemies`/`All`/`Pets`), 34 constraints across 5 evaluator classes, 12 resolver classes, and
   48 `BehaviorBase` subclasses prioritized by count.

## Verification and open items

- **Verified:** nothing in the running game; every rule stays `UNVERIFIED` until confirmed via bl-sdk (section 7 of the
  verification note).
- **Hub ruling recorded (2026-12-04, `ParityMode::Off` only, `ParityMode::Reference` unchanged, UNVERIFIED in game):**
  approved extending `2026-12-04-05`'s explicit headless Off presentation stand-in to `Skill.Activate` / `Deactivate`
  presentation hooks (`AddVisionModeForPawns` / `RemoveVisionModeFromPawns` when `SkillVisionModeCoordinatedEffect !=
  None` and `ClientConsoleCommand` when `SkillActivationActions` / `SkillDeactivationActions` are non-empty), while
  keeping `BehaviorKernel` provider registration and `SkillEffects` modifier application strict.
- **No code changed**, so no runtime test or measured gate baseline moved.
