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
3. `Skill` lifecycle (`Initialize`, `Activate`, `Deactivate`, `Pause`, `Resume`), `SkillEffectManager` native
   entry points (`DeferActivateSkill`, `RefreshSkillsForInstigator`, and `RefreshSkillsAffectingInstigator` with
   per-manager re-entry guard), and direct Rust helpers for synthetic callers (`manager_activate_skill` with
   kill-skill pre-refresh and no native stack cap, and `manager_deactivate_skill` deactivating only the first
   matching non-Deactivated entry; installed `SkillEffectManager.ActivateSkill` / `DeactivateSkill` entry points
   remain UnrealScript).
4. Settled hub ruling `2026-12-04-24`: extending `2026-12-04-05`'s explicit opt-in `HeadlessPresentation` Off stand-in
   to `AddVisionModeForPawns` / `RemoveVisionModeFromPawns` (when `SkillVisionModeCoordinatedEffect != None`) and
   `ClientConsoleCommand` (when `SkillActivationActions` / `SkillDeactivationActions` are non-empty), while keeping
   `BehaviorKernel` provider registration and `SkillEffects` modifier application strict.

## Decision

Add `crates/ow-skills/src/action_skill/effects_lifecycle.rs` (with synthetic tests in
`crates/ow-skills/src/action_skill/effects_lifecycle_tests.rs`) and wire it into `action_skill::Pack` in
`ParityMode::Off` only (`ParityMode::Reference` binds nothing new and leaves `CalculateStateBasedOnConstraints`
unchanged):

1. **Write-free, load-free, RNG-free preflight, branch-selective `Refresh`, and single post-removal evaluation:**
   every entry point validates receiver and referenced object residency without loading (`NotYet::not_read` on unloaded,
   failed, or short-slot stand-in handles), dispatches the exact state-aware `Vm::find_loaded_method` result directly
   without repeating lookup, enforces field-specific cooked `PropKind` shapes (`Duration`/`Range` as `FloatAttribute`,
   `Grade` as `IntAttribute`, `StartTime`/`ActivatedTime`/`NextContextUpdateTime`/definition floats/modifier `Value` as
   plain `Float`, `SkillClass` strictly requiring `PropKind::Class` and `Value::Class` with load-free `WillowGame.Skill`
   ancestry validation, and `SkillEffects.Modifier` validating load-free `Core.AttributeModifier` ancestry and owning
   `Skill`), checks finite floats and `Heap::check_write_in` / `NativeCall::check_out` dry-runs before mutating, and
   wraps multi-write lifecycle entry points with `after_partial_writes` so any genuine post-write `NotYet` carries
   `PARTIAL_WRITES_PREFIX`. In `Skill.Refresh`, Step 5 preflight uses a structural, load-free, zero-RNG-draw probe
   (`AttributeSystem::preflight_init_resident`) instead of evaluating initialization terms with old modifiers attached;
   expiry staging only preflights the selected branch (so a blocked `ActionSkill` expiry never rejects on `Deactivate`
   teardown); transition preflight (`Pause`, `Resume`, `Deactivate`, `Activate`) runs
   `ow_combat::skill_event::preflight_notify_skill_event` only when `Skill.NotifySkillEvent` resolves to the production
   `ow-combat` binding (`is_production_notify_skill_event`), before any state or modifier write (refusing a non-empty
   `DeferredSkillActivationList` or matched skill handler write-free); and during Step 5 commit, active non-simple
   modifiers are removed (`AdjustModifiers` mode 2, notifications suppressed) before evaluating each row's `Contexts`
   and `CalculateModifierValue` initialization terms **once** against the post-removal attribute state (single RNG draw
   per variance term) and committing `SkillEffects` and `Modifier.Value` writes only after every row validates.
   Before detaching old modifiers, `Refresh` preflight also validates target property presence and readability on
   resolved contexts (e.g. `ObjectPropertyAttributeValueResolver`) under `load_free`, without loading cold interface
   packages (`IBalancedActor` / `IInventory` checks stay read-only). During re-entrant modifier notifications in
   `AdjustModifiers`, live `SkillState` and `SkillEffects` row ownership are rechecked per iteration so a deactivated
   skill never receives remaining modifiers. `Skill.ForceRefresh` sets the reflected `bForceRefreshModifiersNextTick`
   flag before constraint, expiry, or transition callbacks and retains it on early exit or expiry.
2. **One-row-at-a-time constraints, single-loop `EvaluatorDefinitions`, and load-free child evaluators:**
   `CalculateStateBasedOnConstraints` returns `Active` on missing `Definition` or empty `SkillConstraints` BEFORE
   reading `SkillState` or `SkillInstigator`, checks phase flags per row before parsing row fields, decodes and
   evaluates `EvaluatorDefinitions` elements in one short-circuiting loop (checking `SkillInstigator` before
   dereferencing each non-None definition so a malformed later element cannot mask an earlier failure), and
   short-circuits immediately on `Deactivated` without parsing later unreachable rows.
   `GearboxFramework.CompoundExpressionEvaluator.Evaluate` has ONE single registration owner (`ow-combat::death`, with
   no duplicate registration in `ow-skills` and no shadow exemption in `crates/ow-cli/src/cmd/combat.rs`); its Off
   implementation and the reachable Off child evaluators in `crates/ow-skills/src/action_skill.rs`
   (`AttributeExpressionEvaluator`, `VehiclePassengerExpressionEvaluator`, `HealthStateExpressionEvaluator`,
   `WeaponActionAvailableExpressionEvaluator`) check residency without loading and dispatch methods load-free via
   `Vm::find_loaded_method`.
3. **Production VM script entry-point parity, real `BehaviorKernel` provider preflight, reflected
   `DeferredSkillActivationList`, and headless Off presentation stand-ins:** UnrealScript `WillowGame.Skill.Activate`,
   `Deactivate`, `Pause`, and `Resume` remain authoritative via `Vm::wrap_script` in Off (preserving
   `OnSkillStateChanged` delegate invocation and `BehaviorKernel` consumer registration/teardown), while
   `SkillEffectManager.ActivateSkill` and `DeactivateSkill` remain UnrealScript in cooked packages (the Rust
   `manager_activate_skill` / `manager_deactivate_skill` helpers are exercised by synthetic callers, and
   `DeferActivateSkill`, `RefreshSkillsForInstigator`, and `RefreshSkillsAffectingInstigator` are bound as Off natives).
   `Skill.Activate` wraps preflight and the UnrealScript body in one `with_partial_writes` scope, evaluates
   `CalculateStateBasedOnConstraints(true)` once (caching the result for the wrapped body's `CalculateStateBasedOnConstraints`
   call so stateful evaluators never run twice), validates `BehaviorProviderDefinition` ancestry and defined layout
   before residency, validates non-None `BehaviorProviderDefinition` support via
   `ow_behavior::kernel::natives::preflight_register_and_init_provider`, and preflights `SkillEffectDefinitions` BEFORE
   `RegisterBehaviorConsumer` can run (so an unsupported provider, absent `BehaviorKernel`, or unsupported effect
   definition refuses without leaking a registered consumer handle and retries succeed without duplicate registration,
   while supported resident providers initialize and tear down cleanly through the real `ow-behavior` kernel pack and
   reflected `BehaviorConsumerHandle`).
   `AddVisionModeForPawns`, `RemoveVisionModeFromPawns`, and `ClientConsoleCommand` log UNVERIFIED harness input lines
   when `HeadlessPresentation` is enabled in Off, refuse `NotYet::not_ported` when disabled, and refuse
   `enable_headless_presentation` in `Reference`. `SkillEffectManager.DeferActivateSkill` validates and writes all 5
   reflected fields (`SkillInstigator`, `Definition`, `AdditionalSkillTarget`, `SkillGrade`, `StateChangeDelegate`)
   directly to `SkillEffectManager.DeferredSkillActivationList` (`WillowGame.SkillEffectManager.DeferredSkillActivationData`)
   so `ow-combat::skill_event::notify_skill_event` observes queued deferrals immediately.

## Verification and open items

- **Verified in the running game:** nothing yet; every rule remains `UNVERIFIED` until confirmed via the bl-sdk checks
  in section 7 of `NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md`.
- **Automated tests (synthetic fixtures only):** 43 synthetic unit tests in
  `crates/ow-skills/src/action_skill/effects_lifecycle_tests.rs` (plus compound short-circuit tests in
  `crates/ow-combat/src/death/tests.rs`) covering every section 6 oracle, structural
  zero-RNG-draw `Refresh` preflight (including `ObjectPropertyAttributeValueResolver` target-property validation before
  detaching old modifiers, load-free interface context checks, and load-free/script-free `NotPorted` refusal on
  scripted context resolvers including `Designer`, `Inventory`, and `SCRIPTED`) + single RNG draw on commit against
  post-removal attribute state, branch-selective
  expiry staging (blocked `ActionSkill` expiry never rejecting on `Deactivate` teardown) and write-free
  production-only `NotifySkillEvent` deferred-queue preflight on `Pause`/`Resume`/`Refresh`, real synthetic multi-UPK
  UnrealScript `Skill.Activate`/`Skill.Deactivate` entry-point parity via `Vm::wrap_script` with the real `ow-behavior`
  kernel pack and reflected `BehaviorConsumerHandle` (single constraint evaluation with `PARTIAL_WRITES_PREFIX` across
  preflight+body, provider ancestry-before-residency and preflight refusal without handle leak, `SkillEffectDefinitions`
  preflight before `RegisterBehaviorConsumer` + `BuildSkillEffects`, retry and non-None provider initialization success,
  `OnSkillStateChanged` delegate, `Deactivate` teardown resetting `PID = -1`, and strict `LayerAbsent` when
  `BehaviorKernel` is absent), reflected `bForceRefreshModifiersNextTick` ordering in `ForceRefresh`, re-entrant
  notification deactivation safety in `AdjustModifiers`, reflected
  `DeferredSkillActivationList` write + `skill_event` integration, load-free state-aware singly owned
  `CompoundExpressionEvaluator` (with lazy `Expression2` reads after short-circuit) and load-free Off child evaluators
  (`HealthStateExpressionEvaluator` with cold controller, cold pawn, and cold class code), one-row-at-a-time and
  one-element-at-a-time short-circuiting
  constraints, field-specific reflected shapes (`FloatAttribute` `Duration` vs plain `Float` `StartTime`, strict
  `PropKind::Class` + `Value::Class` `SkillClass` rejecting object-shaped declarations/values, foreign-owned modifier
  rejection), timed expiry and `ActionSkillArchetype` blocking, `SkillEffectManager` re-entry guards and synthetic
  manager activation/deactivation helpers, post-write `PARTIAL_WRITES_PREFIX` propagation, and `ParityMode::Reference`
  invariance (`cargo test -p ow-attr -p ow-vm -p ow-combat -p ow-skills -p ow-cli`: 1,751 passed, 0 failed, 16 ignored;
  `tests/crate_edges_test.py`: 19/19 OK).
- **Left out of scope (typed `NotRead` / `LayerAbsent`):** opinion-scanned targets (`TARGET_Allies`, `TARGET_Enemies`,
  `TARGET_All`), `TARGET_Pets`, `TargetCriteria != 0` ranked selection, `EffectSourceInstanceDataName` /
  `TargetInstanceDataName` instance-data resolution, and unsupported `BehaviorProviderDefinition` branches (absent
  `BehaviorKernel`, unloaded/non-definition providers, and pass-2 `CustomEnableCondition` refusals).
- **Pre-Sol hardening (2026-12-06, after merging `68c4f01`):**
  - Added `DefStore::is_skipped_or_inherited` guards to every Off property reader in `effects_lifecycle.rs`
    (`prop_scalar`, `opt_prop_scalar`), `action_skill.rs` (`resident_prop_off`), `death.rs` (`compound_scalar_decl`),
    `ow-attr/src/eval.rs` (`preflight_init_resident_in`), and `ow-behavior/src/kernel/natives.rs`
    (`preflight_register_and_init_provider` `BehaviorSequences`) so direct, inherited, and nested skipped decode tags
    refuse with `NotYet { NotRead }` instead of reading default values (`ParityMode::Reference` untouched).
  - Ordered class-ancestry checks before residency checks in `WeaponActionAvailableExpressionEvaluator`,
    `preflight_register_and_init_provider`, `validate_modifier_object`, and `SkillAttributeContextResolver` shortcut
    dispatch.
  - Wrapped `evaluate_compound_expression_off`, `calculate_state_based_on_constraints`, and `add_skill_effect` with
    `after_partial_writes`, and re-checked live `SkillState` per entry in `manager_refresh_affecting_instigator`.
- **Sol high r1 fixes (2026-12-06):**
  - Guarded `ow_combat::skill_event::preflight_notify_skill_event` behind `is_production_notify_skill_event`.
  - Eliminated double constraint evaluation in `wrap_skill_activate` and wrapped preflight + script body in one
    `with_partial_writes`; preflighted `SkillEffectDefinitions` before `RegisterBehaviorConsumer`; validated
    `BehaviorProviderDefinition` ancestry and defined layout before `ensure_resident` on both script and direct
    `Activate` paths.
  - Added `ValueResolver::preflight_read_on` / `AttributeSystem::preflight_init_resident_on` so `Refresh` validates
    `ObjectPropertyAttributeValueResolver` target properties on resolved contexts before detaching old modifiers; kept
    `BalancedActor` / `Inventory` interface lookups read-only under `load_free` and avoided spurious
    `PARTIAL_WRITES_PREFIX` on write-free context preflight refusals.
  - Rechecked live `SkillState` and `SkillEffects` row ownership across re-entrant notifications in `AdjustModifiers`,
    set reflected `bForceRefreshModifiersNextTick` before callbacks in `ForceRefresh` (retaining it on early
    exit/expiry), and deferred reading `Expression2` in `CompoundExpressionEvaluator.Evaluate` until after
    short-circuiting.
- **Sol medium r2 fixes (2026-12-06):**
  - Added `ow_attr::eval::read_only_load_free` / `no_script_unit` and guarded `Designer`, `Inventory` (Off), `Script`,
    and `Vm::script_context` so ALL scripted context resolvers refuse write-free, load-free, and script-free with
    `NotYet::not_ported` across `preflight_init_resident_on` and both chain walks in `gather_and_resolve_contexts`
    (removing the `SCRIPTED` bypass in `preflight_read_resident_on` so `Refresh` never detaches modifiers before an
    unreadable scripted target).
  - Shared the full `AddSkillEffect` layout and `SkillEffectUpdateIterval` / `WorldInfo.TimeSeconds` /
    `NextContextUpdateTime` / `SkillEffects` dry-run checks with `preflight_skill_effect_definitions` so activation
    refuses write-free before `RegisterBehaviorConsumer` can strand a behavior consumer.
  - Deferred reading `bForceRefreshModifiersNextTick` in plain `Skill.Refresh` (`set_force_flag == false`) until after
    Step 1's `Definition == None` and `SkillState == Deactivated` early exits while keeping `ForceRefresh` enforcing
    and writing `bForceRefreshModifiersNextTick = true` on early return.
