## 2026-12-04: Implement Off Skill.Refresh context tail, constraint evaluation, and skill lifecycle

AI-assisted (Antigravity / Gemini 4 Neon). Implementer lane `IMPL-SKILL-EFFECTS-REFRESH-AND-CONSTRAINTS` (clean room
from [NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md](../../verification/NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md) and
[2026-12-04-24-record-skill-effects-and-constraints.md](2026-12-04-24-record-skill-effects-and-constraints.md)). Status:
**UNVERIFIED** in the running game; `ParityMode::Reference` is unchanged.

## Context

Phase 4 Maya skill-tree work (Motion, Harmony, Cataclysm) and `#844` needed `ParityMode::Off` implementations in
`crates/ow-skills/` for the rules recorded in `NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md` (PR #846, decision
`2026-12-04-24`):

1. `Skill.Refresh` / `Skill.ForceRefresh` non-empty `SkillEffects` context-refresh tail (`GetEffectInstigator`,
   `UpdateSkillEffectContexts`, `AddSkillEffect`, `AdjustModifiers` modes 0/1/2 with `bIsSimpleAttribute` gating,
   `SkillAttributeContextResolver` shortcut, and timed expiry including `ActionSkillArchetype` blocking).
2. `Skill.CalculateStateBasedOnConstraints(bool)` exact precedence (`Deactivated` short-circuits immediately; `Paused`
   continues so a later `Deactivated` overrides; `Definition == None` returns `Active`; `EvaluatorDefinitions` entries
   fail on missing `SkillInstigator`, missing `def.Evaluator`, or `Evaluate == false`) and
   `CompoundExpressionEvaluator.Evaluate` (`0 = Or`, `1 = And` short-circuiting with `None => true`).
3. `Skill` lifecycle (`Initialize`, `Activate`, `Deactivate`, `Pause`, `Resume`), `SkillEffectManager` lifecycle
   (`ActivateSkill` with kill-skill pre-refresh and no native stack cap, `DeactivateSkill` deactivating only the first
   matching non-Deactivated entry, `DeferActivateSkill`, `RefreshSkillsForInstigator`, and
   `RefreshSkillsAffectingInstigator` with per-manager re-entry guard).
4. Settled hub ruling `2026-12-04-24`: extending `2026-12-04-05`'s explicit opt-in `HeadlessPresentation` Off stand-in
   to `AddVisionModeForPawns` / `RemoveVisionModeFromPawns` (when `SkillVisionModeCoordinatedEffect != None`) and
   `ClientConsoleCommand` (when `SkillActivationActions` / `SkillDeactivationActions` are non-empty), while keeping
   `BehaviorKernel` provider registration and `SkillEffects` modifier application strict.

## Decision

Add `crates/ow-skills/src/action_skill/effects_lifecycle.rs` (with synthetic tests in
`crates/ow-skills/src/action_skill/effects_lifecycle_tests.rs`) and wire it into `action_skill::Pack` in
`ParityMode::Off` only (`ParityMode::Reference` binds nothing new and leaves `CalculateStateBasedOnConstraints`
unchanged):

1. **Write-free, load-free preflight and partial-write reporting:** every entry point validates receiver and referenced
   object residency without loading (`NotYet::not_read` on unloaded, failed, or short-slot stand-in handles), checks
   method code residency via `find_loaded_method` before invoking script/native helpers, checks scalar `array_dim == 1`
   and declared `PropKind`, finite floats, and `Heap::check_write_in` / `NativeCall::check_out` dry-runs before mutating
   heap state or attribute stacks, and wraps multi-write lifecycle entry points with `after_partial_writes` so any
   post-write `NotYet` carries `PARTIAL_WRITES_PREFIX`. In `Skill.Refresh`, a `NotRead` refusal on any later
   `SkillEffects` entry (`TARGET_Allies`/`Enemies`/`All`/`Pets`, `TargetCriteria != 0`,
   `TargetInstanceDataName != None`, or `EffectSourceInstanceDataName != None`) aborts before `AdjustModifiers` mode 2
   so earlier attached modifiers remain intact.
2. **Constraints and shared `CompoundExpressionEvaluator`:** implement section 3's exact precedence and section 3.1's
   short-circuiting `Or` / `And` (`None => true`) in Off. Because `ow_combat::death` already registers
   `GearboxFramework.CompoundExpressionEvaluator.Evaluate` ahead of `action_skill::Pack` in production worlds, the
   canonical `ParityMode::Off` implementation lives in `ow_combat::death::evaluate_compound_expression_off` (leaving
   `ParityMode::Reference` unchanged), `ow-skills` delegates to it, and `crates/ow-cli/src/cmd/combat.rs` records the
   shared key in `shared_wrapper_shadow`.
3. **Lifecycle and headless Off presentation stand-ins:** implement section 4's `Skill` and `SkillEffectManager`
   lifecycle rules and bind `AddVisionModeForPawns`, `RemoveVisionModeFromPawns`, and `ClientConsoleCommand` under
   `ow_combat::bleed_natives::HeadlessPresentation` (logging UNVERIFIED harness input lines when enabled in Off,
   refusing with `NotYet::not_ported` when disabled, and refusing `enable_headless_presentation` in `Reference`).
   `BehaviorProviderDefinition` registration remains strictly enforced (`NotYet::layer_absent` without `BehaviorKernel`).

## Verification and open items

- **Verified in the running game:** nothing yet; every rule remains `UNVERIFIED` until confirmed via the bl-sdk checks
  in section 7 of `NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md`.
- **Automated tests (synthetic fixtures only):** 15 synthetic unit tests in
  `crates/ow-skills/src/action_skill/effects_lifecycle_tests.rs` covering every section 6 oracle, timed expiry and
  `ActionSkillArchetype` blocking, headless Off presentation opt-in/refusal, strict `BehaviorProviderDefinition`,
  `SkillEffectManager` lifecycle and re-entry guards, strict preflight (`array_dim != 1`, non-finite floats, unloaded
  and short-slot stand-in handles), post-write `PARTIAL_WRITES_PREFIX` propagation, production pack-order wiring
  (`hit::Pack` before `action_skill::Pack`), and `ParityMode::Reference` invariance (`cargo test --workspace`: 4,254
  passed, 0 failed, 59 ignored; `tests/crate_edges_test.py`: 19/19 OK).
- **Left out of scope (typed `NotRead`):** opinion-scanned targets (`TARGET_Allies`, `TARGET_Enemies`, `TARGET_All`),
  `TARGET_Pets`, `TargetCriteria != 0` ranked selection, `EffectSourceInstanceDataName` / `TargetInstanceDataName`
  instance-data resolution, and `BehaviorKernel` provider initialization when `BehaviorProviderDefinition != None`.
