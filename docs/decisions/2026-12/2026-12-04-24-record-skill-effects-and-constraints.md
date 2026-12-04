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
2. **Constraints and `CompoundExpressionEvaluator`:** `CalculateStateBasedOnConstraints` stops immediately on
   `SKILL_Deactivated` and continues past `SKILL_Paused` so a later `Deactivated` overrides `Paused`;
   `CompoundExpressionEvaluator` short-circuits `Or = 0` and `And = 1` (complementing `NATIVE_ATTRIBUTES.md` and
   `NATIVE_PHASELOCK_TARGETING.md` section 4 on `main`).
3. **`Skill` lifecycle and `SkillEffectManager`:** documents exact script/native ordering (no native stack limit in
   `ActivateSkill`; kill skills refresh instigator skills before `Activate`; `DeactivateSkill` deactivates only the
   first matching non-Deactivated skill; `Deactivate` nulls modifiers and clears `SkillEffects`).
4. **Maya tree census:** 31 tree skills (1 Action, 24 Passive, 4 Kill, 2 ActionAugment), 50 effect rows (31 `Self`, 18
   `None`, 1 `Allies`, 0 `Enemies`/`All`/`Pets`), 34 constraints (36 evaluator instances across 5 evaluator classes),
   12 resolver classes, and 51 distinct `BehaviorBase` subclasses prioritized by count.

## Verification and open items

- **Verified:** nothing in the running game; every rule stays `UNVERIFIED` until confirmed via bl-sdk (section 7 of the
  verification note).
- **Hub ruling recorded (2026-12-04, `ParityMode::Off` only, `ParityMode::Reference` unchanged, UNVERIFIED in game):**
  approved extending `2026-12-04-05`'s explicit headless Off presentation stand-in to `Skill.Activate` / `Deactivate`
  presentation hooks (`AddVisionModeForPawns` / `RemoveVisionModeFromPawns` when `SkillVisionModeCoordinatedEffect !=
  None` and `ClientConsoleCommand` when `SkillActivationActions` / `SkillDeactivationActions` are non-empty), while
  keeping `BehaviorKernel` provider registration and `SkillEffects` modifier application strict.
- **No code changed**, so no runtime test or measured gate baseline moved.
- **Review r1 (#846):** rebased onto current `origin/main` (`4995de804`); rewrote listing-style pseudocode in
  `NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md` as own-words behavioral prose and dropped the deferred queue entry's
  storage width; recorded the approved `2026-12-04-24` hub ruling as settled in sections 6 and 8; reconciled the timed
  action-skill expiry rule with `NATIVE_ACTION_SKILL.md` section 12a (preserving constraint-derived state on missing
  actor or blocked deactivation) and labeled fitted/layout-matched fields `UNVERIFIED`; removed the unmerged note
  dependency in section 3.1; reconciled `51` distinct `BehaviorBase` subclasses and `36` evaluator instances across
  `34` constraints while keeping section 5 strictly to class names and counts; moved `Skill.Refresh` preflight before
  removing active modifiers (with a refusal-preservation test); and replaced static "verified"/"confirmed" wording with
  "read from bytecode and native analysis".
