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

1. **Write-free, load-free preflight, staged `Refresh`, and post-removal evaluation:** every entry point validates
   receiver and referenced object residency without loading (`NotYet::not_read` on unloaded, failed, or short-slot
   stand-in handles), dispatches the exact state-aware `Vm::find_loaded_method` result directly without repeating
   lookup, enforces field-specific cooked `PropKind` shapes (`Duration`/`Range` as `FloatAttribute`, `Grade` as
   `IntAttribute`, `StartTime`/`ActivatedTime`/`NextContextUpdateTime`/definition floats/modifier `Value` as plain
   `Float`, `SkillClass` accepting `Value::Class` with load-free `WillowGame.Skill` ancestry validation, and
   `SkillEffects.Modifier` validating load-free `Core.AttributeModifier` ancestry and owning `Skill`), checks finite
   floats and `Heap::check_write_in` / `NativeCall::check_out` dry-runs before mutating, and wraps multi-write
   lifecycle entry points with `after_partial_writes` so any genuine post-write `NotYet` carries
   `PARTIAL_WRITES_PREFIX`. In `Skill.Refresh`, expiry (`StartTime` shift, `CachedActionSkill`,
   `bWantsToDeactivate`, `OnActionSkillWantsToDeactivate`/`IsDeactivateBlocked`), state transitions
   (`Pause`/`Resume`/`Deactivate`), and every Step 5 `SkillEffects` row are staged in preflight BEFORE the first heap
   write or dispatch; during Step 5 commit, active non-simple modifiers are removed (`AdjustModifiers` mode 2,
   notifications suppressed) BEFORE evaluating each row's `Contexts` and `CalculateModifierValue` initialization terms
   against the post-removal attribute state and committing each row's `Contexts` and `Modifier.Value` in order.
2. **One-row-at-a-time constraints and singly owned load-free `CompoundExpressionEvaluator`:**
   `CalculateStateBasedOnConstraints` returns `Active` on missing `Definition` or empty `SkillConstraints` BEFORE
   reading `SkillState` or `SkillInstigator`, checks phase flags per row before parsing row fields, handles missing
   `SkillInstigator` before dereferencing `EvaluatorDefinitions` entries, and short-circuits immediately on
   `Deactivated` without parsing later unreachable rows. `GearboxFramework.CompoundExpressionEvaluator.Evaluate` has
   ONE single registration owner (`ow-combat::death`, with no duplicate registration in `ow-skills` and no shadow
   exemption in `crates/ow-cli/src/cmd/combat.rs`); its Off implementation checks residency before any read and
   dispatches the exact state-aware `Vm::find_loaded_method` result without loading.
3. **Production VM script entry-point parity, reflected `DeferredSkillActivationList`, and headless Off presentation
   stand-ins:** UnrealScript `WillowGame.Skill.Activate` and `WillowGame.Skill.Deactivate` remain authoritative via
   `Vm::wrap_script` in Off (preserving `OnSkillStateChanged` delegate invocation and `BehaviorKernel` consumer
   registration/teardown), running write-free Off preflight for `HeadlessPresentation` (supporting cooked
   `array<SkillActionData>` `.ClientConsoleCommand` and `SkillVisionModeCoordinatedEffect`) and strict
   `BehaviorProviderDefinition` gating (`NotYet::layer_absent` when `BehaviorKernel` is absent) before any script
   mutation. `AddVisionModeForPawns`, `RemoveVisionModeFromPawns`, and `ClientConsoleCommand` log UNVERIFIED harness
   input lines when `HeadlessPresentation` is enabled in Off, refuse `NotYet::not_ported` when disabled, and refuse
   `enable_headless_presentation` in `Reference`. `SkillEffectManager.DeferActivateSkill` validates and writes all 5
   reflected fields (`SkillInstigator`, `Definition`, `AdditionalSkillTarget`, `SkillGrade`, `StateChangeDelegate`)
   directly to `SkillEffectManager.DeferredSkillActivationList` (`WillowGame.SkillEffectManager.DeferredSkillActivationData`)
   so `ow-combat::skill_event::notify_skill_event` observes queued deferrals immediately.

## Verification and open items

- **Verified in the running game:** nothing yet; every rule remains `UNVERIFIED` until confirmed via the bl-sdk checks
  in section 7 of `NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md`.
- **Automated tests (synthetic fixtures only):** 22 synthetic unit tests in
  `crates/ow-skills/src/action_skill/effects_lifecycle_tests.rs` covering every section 6 oracle, staged `Refresh`
  preflight before first write/dispatch, post-removal `Refresh` initialization evaluation, real synthetic UPK
  UnrealScript `Skill.Activate`/`Skill.Deactivate` entry-point parity via `Vm::wrap_script` (disabled-presentation
  refusal before mutation, `OnSkillStateChanged` delegate invocation, `BehaviorKernel` consumer registration/teardown,
  and strict `BehaviorProviderDefinition` refusal), reflected `DeferredSkillActivationList` write + `skill_event`
  integration, load-free state-aware singly owned `CompoundExpressionEvaluator`, one-row-at-a-time short-circuiting
  constraints, field-specific reflected shapes (`FloatAttribute` `Duration` vs plain `Float` `StartTime`, typed
  `Value::Class` `SkillClass` ancestry, foreign-owned modifier rejection), timed expiry and `ActionSkillArchetype`
  blocking, `SkillEffectManager` re-entry guards, post-write `PARTIAL_WRITES_PREFIX` propagation, and
  `ParityMode::Reference` invariance (`cargo test --workspace`: 4,261 passed, 0 failed, 59 ignored;
  `tests/crate_edges_test.py`: 19/19 OK).
- **Left out of scope (typed `NotRead`):** opinion-scanned targets (`TARGET_Allies`, `TARGET_Enemies`, `TARGET_All`),
  `TARGET_Pets`, `TargetCriteria != 0` ranked selection, `EffectSourceInstanceDataName` / `TargetInstanceDataName`
  instance-data resolution, and `BehaviorKernel` provider initialization when `BehaviorProviderDefinition != None`.
