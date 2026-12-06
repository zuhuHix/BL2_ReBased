## 2026-12-04: Implement StatusEffectsComponent lifecycle natives and Tick helper in ParityMode::Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane `IMPL-STATUS-EFFECTS-LIFECYCLE` (clean room: implemented solely from
tracked own-words verification notes without reading the executable, `local/analysis/`, Ghidra, or REA output).
Specification: `docs/verification/NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md` (§2, §5.1, §6, §8; PR #839 / decision
`2026-12-04-17`, including commit `672bce4` LOW-4 early-return clarification), `NATIVE_DAMAGE_DEATH.md` §8, and
`NATIVE_WEAPON_FIRING.md` §4.2.
Status: **UNVERIFIED** in the running game. `ParityMode::Reference` is unchanged.

## Context

`NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md` (§2 and §5.1) specifies the native lifecycle of
`StatusEffectsComponent` in `ParityMode::Off` — chance evaluation (`RollChanceForStatusEffect`), region/type query
helpers (`IsAffectedWithStatusEffectType`, `IsRegionAffectedWithStatusEffect`), per-frame update
(`StatusEffectsComponent.Tick`), and Hub Ruling 1's explicit headless Off presentation stand-ins
(`GetEmitterForSocketRegion`, `StatusEffectReplicatedEmitter.UpdateEffect`, `UpdateBodyConsumptionPercent`,
`UpdateAudio`, `StartEffectSound`, `StopEffectSound`). Prior to this change, none of these nine native keys were bound
in `ow-combat`, and no native `Tick` helper existed.

## Decision

Add `crates/ow-combat/src/status_effects.rs` (with synthetic tests in `crates/ow-combat/src/status_effects_tests.rs`),
export `pub mod status_effects;` in `crates/ow-combat/src/lib.rs`, and wire `crate::status_effects::register(vm)?;`
into `crates/ow-combat/src/go_down.rs` (`ParityMode::Off` only, keep-existing `bind_fn` for native functions and
`Vm::override_script` fallback for the three cooked script presentation functions). Also extract shared read-only
helpers in `crates/ow-combat/src/link34.rs` (`hit_region_from_hit`, `region_surface`) and
`crates/ow-combat/src/skill_event.rs` (`preflight_notify_skill_event`, `InstalledSkillEvent`).

1. **`RollChanceForStatusEffect` (§2.1):**
   - Enforces entry gates (`bEnabled`, `!bOwnerDied`, `bCanApplyStatusEffects`, non-None `StatusEffectDefinition` and
     `Owner`) ahead of unrelated reads, queries, or RNG draws.
   - Validates `ApplyStatusEffect` (`Vm::find_loaded_method`, `Vm::check_call`, and presentation-stand-in reachability
     when `ApplyStatusEffect` is a non-native script while headless presentation is disabled), strict cooked property
     declarations (`Engine.AttributeInitializationDefinition.AttributeInitializationData` on `BaseChance`,
     `TargetStatusEffectChanceModifier`, and `StatusEffectBaseChanceOverride`; `Object` on
     `StatusEffectResistanceOverride`; `Float` on `GlobalsDefinition.FriendlyStatusEffectChanceModifier`;
     `FloatAttribute` on `Controller.InstigatedStatusEffectStatusChanceModifier` and the four per-element modifiers;
     `StatusEffectType` in `0..7`), the full resident attribute graph (`preflight_init_resident`, write-free,
     load-free, and RNG-free), unequal-level `ExpLevel` refusal (`NotRead`), and query call-entry checks before
     dispatching any query (`CanReceiveStatusEffects`, `GetAttributeContextSource`, `DamageCauser` modifiers,
     `IsFriendly`) or drawing RNG.
   - Reuses `link34::hit_region_from_hit` and `link34::region_surface` for `HitInfo` / `BodyClass` / `PhysicalMaterial`
     / default-region surface selection (with `DamageSummary.DamageDealtToShields > 0.0` selecting shield surface `3`),
     evaluates stock `Engine.Pawn.IsFriendly` strictly read-only without lazy-loading `Allegiance` or class code, and
     evaluates `AttributeInitializationData` inside `ow_attr::eval::load_free` (ordering deterministic evaluations
     ahead of `RandomVariance`-enabled ones) before drawing `CrtStream::StatusEffect` and dispatching
     `ApplyStatusEffect` with `bIsFromSpreading = false`.
2. **Query helpers (§2.2):**
   - `IsAffectedWithStatusEffectType(Type)` and `IsRegionAffectedWithStatusEffect(Region, StatusEffect, optional out
     AffectedIndex)` run strictly load-free/write-free scans over `ActiveStatusEffects`, enforcing
     `ActiveStatusEffect.OwnerComponent == Some(comp)`.
   - `IsRegionAffectedWithStatusEffect` checks `StatusEffect == None` first and returns `false` immediately without
     inspecting `Region`, `out AffectedIndex`, or `ActiveStatusEffects`; when `StatusEffect` is present, it dry-runs
     `NativeCall::check_out` when supplied and leaves `AffectedIndex` unmodified on miss.
3. **`StatusEffectsComponent.Tick` helper (`tick_status_effects`, §2.4, §5.1, LOW-4 `672bce4`):**
   - **Callers:** `tick_status_effects` currently has only unit-test callers; no runtime host tick loop calls it yet.
   - Checks `ParityMode::Off`, finite non-negative `DeltaTime`, load-free `WillowGame.StatusEffectsComponent` ancestry
     before receiver residency, skipped-decode guards (`DefStore::is_skipped_or_inherited`) on every semantic property
     read across `status_effects`, `link34`, and `skill_event`, and the `!bEnabled || bOwnerDied` entry gate first —
     returning immediately before reading unrelated fields or arrays.
   - Preflights before any Tick write: `array_dim == 1`, exact cooked kinds, finite floats, non-negative clamped
     `step_dt`, `OngoingEffects.len() >= 7`, strict `0..7` `StatusEffectType` bounds (even when `OngoingEffects` has
     extra slots), `ActiveStatusEffect.OwnerComponent == Some(comp)`, `bCanSpread && SpreadTimeInterval > 0.0001`
     (`NotRead`), non-empty `ActiveEmitters` on expiring entries (`NotRead`), DoT `WillowDamagePipeline` loaded package
     defaults, all four pipeline initializer fields (`DamageTypeDef` including assignability, `ImpactDefinition`,
     `bCanHitFriendly`, `DirectHitObject`), `DamageSummary.{DamageDealtToShields, FinalDamage}`, `OnStatusEffectEnd`,
     write-free `OnDurationEnd` behavior-walk validation (including behavior `Kernel` presence/borrowability,
     `ApplyBehavior`, 5 params, kernel-info `bIsInitialRunOfThisBehavior` + `NextExecutionDelayTime`, `check_call`),
     last-of-type `RemoveDenStat` and write-free `skill_event::preflight_notify_skill_event` for event `41` when
     `SkillEffectManager.NotifySkillEvent` uses this crate's handler (or is absent),
     `OwnerTarget.ReactToPrimaryStatusEffect` (`NotRead` on unsupported target), and `UpdateAudio` (gating on headless
     presentation only when this module's stand-in was actually installed or `UpdateAudio` is absent, allowing
     pre-existing `UpdateAudio` bindings to run with headless presentation off).
   - Commits in §2.4 order: once-per-type `OngoingEffects[type].Duration += DeltaTime`, `bStatusEffectsCleared =
     false`, per-entry clamped `step_dt`, 0.33 s / final partial DoT ticks acquiring the pipeline before clearing
     `bCanApplyStatusEffects` and unconditionally restoring `bCanApplyStatusEffects` and releasing the pipeline on
     every exit (including `TakeDamage` errors and non-finite/malformed `DamageSummary`), accumulating
     `DamageDealtToShields` / `FinalDamage` into `OngoingEffects[type]`, immediate return from `Tick` on owner
     death/None or `bStatusEffectsCleared` (skipping remaining entries, step 5 `LastPrimaryStatusEffect`, and step 6
     `UpdateAudio`), natural expiration (`OnStatusEffectEnd`, `OnDurationEnd` via
     `ow_behavior::kernel::run::run_behaviors_counted`, entry removal, last-of-type `RemoveDenStat` and
     `SkillEffectManager.NotifySkillEvent(41, OwnerWPC, OwnerWPC, None, None, StatusEffectDefinition)` with typed zero
     values for `DamageSource` / `Pipeline`), tail-entry `LastPrimaryStatusEffect` update, and `bUpdateAudio` dispatch.
   - Prefixes any post-write escaping `NotYet` with `PARTIAL_WRITES_PREFIX` via counted-writes tracking.
4. **Hub Ruling 1 explicit headless presentation stand-ins (§8.1, decision `2026-12-04-17`):**
   - Binds `UpdateBodyConsumptionPercent`, `StartEffectSound`, and `StopEffectSound` as natives, and binds
     `GetEmitterForSocketRegion`, `StatusEffectReplicatedEmitter.UpdateEffect`, and `UpdateAudio` via
     `Vm::override_script` when declared as script functions (their cooked `WillowGame.upk` form) or `bind_fn` when
     declared native, in `ParityMode::Off` only (`ParityMode::Reference` leaves all nine unbound/un-overridden),
     tracking the exact `FuncId`s installed by this module so pre-existing bindings are never misclassified.
   - Default off: each refuses with typed `NotPorted` and zero writes/loads/draws/names.
   - Explicit Off opt-in via `enable_headless_status_effect_presentation` (or `bleed_natives::enable_headless_presentation`):
     each validates typed arguments when present, logs its harness-input line, and `UpdateAudio` still clears
     `bUpdateAudio = false`.

## Verification

- **Automated tests (synthetic fixtures only; `UNVERIFIED` in the running game):**
  - `cargo build --workspace -j 8`: succeeded with 0 warnings.
  - `cargo test --workspace -j 8 --no-fail-fast`: 4,257 passed, 0 failed, 59 ignored (of which `ow-combat` unit tests:
    506 passed, 0 failed, 2 ignored, including 18 synthetic tests in `crates/ow-combat/src/status_effects_tests.rs`).
  - `python tests/crate_edges_test.py`: 19/19 OK.
  - `python tools/decisions_index.py --check --baseline 5ecc6d8`: OK.
  - `python -I -S tools/leak_gate.py --range 5ecc6d8..HEAD`: 0 errors, 0 warnings.
  - `git diff --check 5ecc6d8..HEAD`: clean (0 CR bytes).
- **Visual validation:** not applicable (headless gameplay logic only).
- **Runtime / real-game validation:** not run; every rule remains `UNVERIFIED` in the running game pending the live
  bl-sdk checks in `NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md` §7.

## Open items

- Wire `tick_status_effects` into the runtime host tick loop once combat component ticking is connected (currently
  unit-test callers only).
- Live bl-sdk verification of status-effect chance factors, 0.33 s DoT cadence, natural-expiration event 41 instigator
  identity, and `LastPrimaryStatusEffect` tail priority.
- Unequal-level `StatusEffectChanceScales` direction (A vs B unsettled in `NATIVE_WEAPON_FIRING.md` §4.2), inter-actor
  spreading (`bCanSpread` / `SpreadCap` / `SpreadRadius`), non-empty `ActiveEmitters` teardown, `WillowAIPawn` den-stat
  removal, and matching-skill event-41 handlers remain refused as typed `NotRead`.
