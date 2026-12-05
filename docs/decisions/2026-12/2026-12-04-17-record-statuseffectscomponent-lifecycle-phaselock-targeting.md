## 2026-12-04: Record StatusEffectsComponent lifecycle, Phaselock targeting gaps, and WillowAIComponent hold subclasses

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-STATUS-EFFECTS-APPLY-AND-PHASELOCK-GAPS` (docs only,
clean room). Record:
[NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md](../../verification/NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md).
Status: UNVERIFIED in the running game (static Ghidra and cooked-package analysis only).

## Context

Three native-analysis gaps remained open across status-effect combat, Phaselock targeting, and AI holds:

1. `NATIVE_DAMAGE_DEATH.md` section 8 summarized `StatusEffectsComponent.RollChanceForStatusEffect`,
   `ApplyStatusEffect`, and the 0.33 s DoT update only at outline level, leaving `UpdateRegionData`'s stacking/refresh
   rules, `OngoingEffects` accumulation, natural-expiration skill event 41, and `LastPrimaryStatusEffect` priority
   unspecified.
2. `NATIVE_PHASELOCK_TARGETING.md` (lines 64 and 114) left `Pawn.IsAliveAndWell` and the `ITargetable` queries called
   by `WillowAutoAimStrategy` unread.
3. `crates/ow-combat/src/holds.rs:472` refused subclasses of `WillowAIComponent` with `NotRead` because subclass
   overrides of `PhaseLockOnHold`, `HoldPhaseLock`, and `ReleasePhaseLock` had not been checked.

## Decision

Record the clean-room analysis and proposed `ParityMode::Off` implementer contracts in
[NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md](../../verification/NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md), with
`ParityMode::Reference` unchanged and no production code modified in this lane:

1. **`StatusEffectsComponent` lifecycle:** document `RollChanceForStatusEffect` gates/factors, native query helpers
   (`IsAffectedWithStatusEffectType`, `IsRegionAffectedWithStatusEffect`), script `ApplyStatusEffect` +
   `UpdateRegionData` (non-DoT no-refresh, DoT adjacent-region spillover, in-place higher-DPS replacement preserving
   `AccumulatedSpreadTime`, equal/lower-DPS `TotalElapsedTime`-only reset, skill events 36 and 40), and native
   `StatusEffectsComponent::Tick` (once-per-type `OngoingEffects.Duration`, 0.33 s / final partial DoT with
   `bCanApplyStatusEffects` guard, shield/health `OngoingEffects` accumulation, natural-expiration `OnStatusEffectEnd`,
   `OnDurationEnd`, `RemoveDenStat`, and skill event 41 passing `OwnerWPC` as both instigator and recipient, plus
   tail-entry `LastPrimaryStatusEffect` selection).
2. **Phaselock targeting unread items:** document the single shared `Pawn.IsAliveAndWell` body across `Pawn`,
   `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`, and `WillowAIPawn` (`!bDeleteMe`, `!bIsInjured`, `!bIsDead`) and
   all five `ITargetable` queries called by `WillowAutoAimStrategy` (including `WillowAIPawn`'s four overrides for
   hidden flag, cloak-style parent walk, `bOverrideAutoAimOrigin`, and `bOverrideAutoAimRange`, plus `WillowPawn`'s
   socket lookup with `Location + (0, 0, BaseEyeHeight)` fallback).
3. **`WillowAIComponent` subclass hold virtuals:** document the complete cooked-package subclass census
   (`WillowAIBlackboardComponent`, `WillowAIDenComponent`, and script-only `WillowAIEncounterComponent`) and confirm
   that zero subclasses override any hold virtual (`PhaseLockOnHold`, `HoldPhaseLock`, `ReleasePhaseLock`,
   `HeadLookOnHold`, `OnHold`, `Hold`, `Release`, or the five `AIComponent` typed queries), allowing Off in `holds.rs`
   to admit those three known subclasses while keeping unknown subclasses refused.

## Verification and open items

- **Verified:** nothing in the running game; every rule stays `UNVERIFIED` until confirmed via bl-sdk (section 7 of
  the verification note). On `WillowAIPawn`, the `bInjured` and auto-aim override fields sit past a `MapProperty` and
  are fitted by layout order (`UNVERIFIED` in game).
- **Hub rulings recorded (2026-12-04, `ParityMode::Off` only, `ParityMode::Reference` unchanged, UNVERIFIED in game):**
  1. **Approved (status-effect presentation stand-ins in Off):** extend `2026-12-04-05` and `2026-12-04-13` (PR #835,
     not yet on main; `NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md` for event-41 `None` instigator)'s explicit
     headless Off presentation stand-in (logged as harness input) to `GetEmitterForSocketRegion`,
     `StatusEffectReplicatedEmitter.UpdateEffect`, `UpdateBodyConsumptionPercent`, and `UpdateAudio` /
     `StartEffectSound` / `StopEffectSound` (while still clearing `bUpdateAudio = false`, and keeping
     `BehaviorBase.RunBehaviors`, non-empty `ActiveEmitters` teardown, and inter-actor spreading as typed `NotRead`).
  2. **Approved (headless `ITargetable` bounds in Off):** when `Mesh == None`, the Off headless harness may attach a
     logged synthetic stand-in mesh with `Mesh.Bounds` (note: making `Mesh` non-None, so set any `AutoAimRangeOverride`
     first) or, on `WillowAIPawn`, set `bOverrideAutoAimRange` / `AutoAimRangeOverride`, while keeping the unread
     static socket `FName` lookup refused (`NotRead`) whenever both `Mesh` and `BodyClass` are non-None.
- **No code changed**, so no runtime test or measured gate baseline moved.
- **Pre-review hygiene (#839):** rebased onto `origin/main` (`418bc9673`), stripped the exact byte-displacement string
  from the verification note and this decision, explicitly labeled fitted `WillowAIPawn` fields `UNVERIFIED`, and
  inlined both settled hub rulings into `NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md`.
