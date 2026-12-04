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
(`StatusEffectsComponent::Tick`), and Hub Ruling 1's explicit headless Off presentation stand-ins
(`GetEmitterForSocketRegion`, `StatusEffectReplicatedEmitter.UpdateEffect`, `UpdateBodyConsumptionPercent`,
`UpdateAudio`, `StartEffectSound`, `StopEffectSound`). Prior to this change, none of these nine native keys were bound
in `ow-combat`, and no native `Tick` helper existed.

## Decision

Add `crates/ow-combat/src/status_effects.rs` (with synthetic tests in `crates/ow-combat/src/status_effects_tests.rs`),
export `pub mod status_effects;` in `crates/ow-combat/src/lib.rs`, and wire `crate::status_effects::register(vm)?;`
into `crates/ow-combat/src/go_down.rs` (`ParityMode::Off` only, keep-existing `bind_fn` for native functions and
`Vm::override_script` fallback for the three cooked script presentation functions):

1. **`RollChanceForStatusEffect` (§2.1):**
   - Enforces all entry gates (`bEnabled`, `!bOwnerDied`, `bCanApplyStatusEffects`, non-None `StatusEffectDefinition`
     and `Owner`, and `OwnerTarget.CanReceiveStatusEffects()` — matching cooked `WillowGame.upk`'s 0-parameter
     declaration, or 1-parameter `(StatusEffectDefinition)` when declared with one — when `OwnerTarget` is set).
   - Evaluates the multiplicative chance formula (surface base chance with shield surface `3` override when
     `DamageSummary.DamageDealtToShields > 0.0` and `HitRegion.StatusEffectResistanceOverride` /
     `StatusEffectBaseChanceOverride` override, `TargetStatusEffectChanceModifier`, `DamageCauser`
     fire-interval/base/chance modifiers, friendly scale from a resident `GlobalsDefinition`, instigator global +
     per-element `Float` / `FloatAttribute` modifiers, caller `ChanceModifier`, scaled by `0.01` and clamped to
     `[0.0, 1.0]`). Refuses typed `NotRead` on unequal instigator/target `ExpLevel` (direction A vs B unsettled in
     `NATIVE_WEAPON_FIRING.md` §4.2) in preflight with zero VM calls and zero RNG draws.
   - Preflights `ApplyStatusEffect` lookup (`Vm::find_loaded_method`) and call-entry checks (`Vm::check_call`) before
     drawing `CrtStream::StatusEffect`, and dispatches `ApplyStatusEffect` with `bIsFromSpreading = false`.
2. **Query helpers (§2.2):**
   - `IsAffectedWithStatusEffectType(Type)` and `IsRegionAffectedWithStatusEffect(Region, StatusEffect, optional out
     AffectedIndex)` run strictly load-free/write-free scans over `ActiveStatusEffects`, leaving `AffectedIndex`
     unmodified on miss or `StatusEffect == None`, and dry-running `NativeCall::check_out` when supplied.
3. **`StatusEffectsComponent::Tick` helper (`tick_status_effects`, §2.4, §5.1, LOW-4 `672bce4`):**
   - Validates residency, `array_dim == 1`, exact declared kinds, finite floats, `OngoingEffects.len() >= 7`,
     `bCanSpread && SpreadTimeInterval > 0.0001` (`NotRead`), non-empty `ActiveEmitters` on expiring entries
     (`NotRead`), `OwnerTarget.ReactToPrimaryStatusEffect` (`NotRead` on unsupported target), `RemoveDenStat` /
     `NotifySkillEvent` call-entry checks, and `UpdateAudio` (both when `bUpdateAudio` is initially true and when an
     expiring entry will invoke `OnStatusEffectEnd`) before any write.
   - Commits in §2.4 order: once-per-type `OngoingEffects[type].Duration += DeltaTime`, `bStatusEffectsCleared =
     false`, per-entry clamped `step_dt`, 0.33 s / final partial DoT ticks saving/clearing/restoring
     `bCanApplyStatusEffects` and accumulating `DamageDealtToShields` / `FinalDamage` into `OngoingEffects[type]`,
     immediate return from `Tick` on owner death/None or `bStatusEffectsCleared` (skipping remaining entries, step 5
     `LastPrimaryStatusEffect`, and step 6 `UpdateAudio`), natural expiration (`OnStatusEffectEnd`, `OnDurationEnd`
     behaviors via `ow_behavior::kernel::run::run_behaviors_counted`, entry removal, last-of-type `RemoveDenStat` and
     `SkillEffectManager.NotifySkillEvent(41, OwnerWPC, OwnerWPC, None, None, StatusEffectDefinition)` with typed zero
     values for `DamageSource` / `Pipeline`), tail-entry `LastPrimaryStatusEffect` update, and `bUpdateAudio` dispatch.
   - Prefixes any post-write escaping `NotYet` with `PARTIAL_WRITES_PREFIX` via counted-writes tracking.
4. **Hub Ruling 1 explicit headless presentation stand-ins (§8.1, decision `2026-12-04-17`):**
   - Binds `UpdateBodyConsumptionPercent`, `StartEffectSound`, and `StopEffectSound` as natives, and binds
     `GetEmitterForSocketRegion`, `StatusEffectReplicatedEmitter.UpdateEffect`, and `UpdateAudio` via
     `Vm::override_script` when declared as script functions (their cooked `WillowGame.upk` form) or `bind_fn` when
     declared native, in `ParityMode::Off` only (`ParityMode::Reference` leaves all nine unbound/un-overridden).
   - Default off: each refuses with typed `NotPorted` and zero writes/loads/draws/names.
   - Explicit Off opt-in via `enable_headless_status_effect_presentation` (or `bleed_natives::enable_headless_presentation`):
     each validates typed arguments when present, logs its harness-input line, and `UpdateAudio` still clears
     `bUpdateAudio = false`.

## Verification

- **Automated tests (synthetic fixtures only; `UNVERIFIED` in the running game):**
  - `cargo build --workspace -j 8`: succeeded with 0 warnings.
  - `cargo test --workspace -j 8 --no-fail-fast`: 4,250 passed, 0 failed, 59 ignored (of which `ow-combat` unit tests:
    499 passed, 0 failed, 2 ignored, including 11 synthetic tests in `crates/ow-combat/src/status_effects_tests.rs`).
  - `python tests/crate_edges_test.py`: 19/19 OK.
  - `python tools/decisions_index.py --check --baseline origin/main`: OK.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: 0 errors, 0 warnings.
- **Visual validation:** not applicable (headless gameplay logic only).
- **Runtime / real-game validation:** not run; every rule remains `UNVERIFIED` in the running game pending the live
  bl-sdk checks in `NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md` §7.

## Open items

- Live bl-sdk verification of status-effect chance factors, 0.33 s DoT cadence, natural-expiration event 41 instigator
  identity, and `LastPrimaryStatusEffect` tail priority.
- Unequal-level `StatusEffectChanceScales` direction (A vs B unsettled in `NATIVE_WEAPON_FIRING.md` §4.2), inter-actor
  spreading (`bCanSpread` / `SpreadCap` / `SpreadRadius`), non-empty `ActiveEmitters` teardown, and `WillowAIPawn`
  den-stat removal remain refused as typed `NotRead`.
