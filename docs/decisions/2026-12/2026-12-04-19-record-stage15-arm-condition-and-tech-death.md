## 2026-12-04: Record stage 15 arming, tech-death status check, SetShadowCasting, and WillowAIPawn.SetDefaultStance

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-STAGE15-ARM-AND-TECH-DEATH` (docs only, clean room).
Record: [NATIVE_STAGE15_ARM_AND_TECH_DEATH.md](../../verification/NATIVE_STAGE15_ARM_AND_TECH_DEATH.md).
Status: UNVERIFIED in the running game (static Ghidra and cooked-package analysis only).

## Context

Four compact native-analysis items remained open, with item 1 blocking PR #837's Sol high finding:

1. `NATIVE_DAMAGE_DEATH.md` stage 15 and `NATIVE_DOWN_TIMERS.md:236` did not locate the exact arming call site inside
   `WillowDamagePipeline.AdjustDamage`, leaving open why a lethal hit after protection-timer expiry downs the player
   instead of re-arming the timer.
2. `NATIVE_GO_DOWN_PATH.md` section 3.4 left the status-effect test inside `WillowPawn.GetTechDeathIndexForDamageType`
   for `DamageType` values 1, 2, 4, and 7 unread (`go_down.rs:310`).
3. `NATIVE_GO_DOWN_PATH.md` section 4.4 left the two component flags written by `WillowPlayerPawn.SetShadowCasting`
   marked "by fit" (`go_down.rs:335`).
4. `NATIVE_MAYA9_AND_AFTER.md` section 3.1 left `WillowAIPawn.SetDefaultStance` unread (`go_down.rs:70`).

## Decision

Record the clean-room analysis and proposed `ParityMode::Off` implementer contracts in
[NATIVE_STAGE15_ARM_AND_TECH_DEATH.md](../../verification/NATIVE_STAGE15_ARM_AND_TECH_DEATH.md), with
`ParityMode::Reference` unchanged and no production code modified in this lane:

1. **Stage 15 protection timer:** requires victim `IProtectionTimer`, non-None `DamageInstigator`,
   `!DamageInstigator.bIsPlayer`, `!(DamageInstigator.Pawn is Engine.Vehicle)`, and non-None `DamagedWillowPawn`. When
   `!IsProtectionTimerActive()`, arms via `EnableProtectionTimer()` iff pre-rounding wide product `cutoff_wide > 1.0`,
   **pre-hit `health >= cutoff`** (`f32`, where `cutoff` is `cutoff_wide` narrowed to `f32`), and
   `(health - working) < cutoff` (`f32`), with `cutoff_wide = MaxHealth * ProtectionTimerThreshold`. Re-checks
   `IsProtectionTimerActive()` and clamps `new_working = max(0.0, min(working, health - floor))` in `f32` identically
   for newly armed, already active, and second-wind-armed timers; always writes `ProtectionTimerReduction = working -
   new_working` and `FinalDamage = new_working`.
2. **`WillowPawn.GetTechDeathIndexForDamageType`:** step 3 calls
   `StatusEffectComp.IsAffectedWithStatusEffectFromDamageType(DamageType)`, which maps `DamageType` 1 to
   `STATUS_EFFECT_Ignite` (1), 2 to `STATUS_EFFECT_Shock` (3), 4 to `STATUS_EFFECT_Corrosive` (2), 7 to
   `STATUS_EFFECT_Amp` (4), and returns false otherwise; `IsAffectedWithStatusEffectType` linearly scans
   `ActiveStatusEffects` for a non-None `StatusEffectDefinition` whose `StatusEffectType` equals the mapped byte.
3. **`WillowPlayerPawn.SetShadowCasting(bool)`:** iterates `InstanceDataState.Data`, casts each `BodyCompositionIndex
   != 0` entry's `ComponentData` to `Engine.PrimitiveComponent`, writes bits 20 and 22 of the shadow bool word (fitted
   by declaration order as `CastShadow` and `bCastDynamicShadow`, `UNVERIFIED`), and calls `BeginDeferredReattach`.
4. **`WillowAIPawn.SetDefaultStance()`:** overrides `WillowPawn`'s no-op; resolves `BodyClass` via `bUseParentStances`,
   picks `CrouchStance` (`bIsCrouched`), else `SprintStance` (`bIsCharging`), else `InjuredStance` (`bInjured != 0`),
   else `PatrolStance` (`bIsPatrolling`), else `RunStance`, and calls `WillowAIPawn`'s overridden `SetStance` (which
   exits immediately when `WillowPawn::SetStance` returns false, such as `Mesh == None`, and runs four unread post-base
   AI hooks on an actual transition).

## Verification and open items

- **Verified:** nothing in the running game; every rule stays `UNVERIFIED` until confirmed via bl-sdk (section 7 of the
  verification note). On `PrimitiveComponent`, the identities of `CastShadow` and `bCastDynamicShadow` (bits 20 and 22)
  are fitted by declaration order and stay `UNVERIFIED` (like `BulletListener` in `NATIVE_COMPONENT_SKIP_FLAG.md`). On
  `WillowAIPawn`, `bIsCharging`, `bInjured`, and `bIsPatrolling` sit past a `MapProperty` and are fitted by layout order
  (`UNVERIFIED` in game).
- **Hub ruling recorded (2026-12-04, `ParityMode::Off` only, `ParityMode::Reference` unchanged, UNVERIFIED in game):**
  approved Option A for `WillowPlayerPawn.SetShadowCasting(bool)`: write `CastShadow` and `bCastDynamicShadow` on
  matching `PrimitiveComponent` entries in `InstanceDataState.Data` and log `BeginDeferredReattach` as an explicit
  headless Off presentation stand-in under `2026-12-04-05`.
- **No code changed**, so no runtime test or measured gate baseline moved.
- **Review r1 (#841):** removed exact byte displacements from the verification note and this decision, kept fitted
  `PrimitiveComponent` and `WillowAIPawn` field identities explicitly `UNVERIFIED`, synced Option A as settled across
  `NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` and `NATIVE_GO_DOWN_PATH.md` (distinguishing approved Off contract from
  current `NotRead` code), unified stage 15 floating-point precision across summary and Off contract, made
  `IsAffectedWithStatusEffectType` self-contained without referencing an unmerged note, and pointed the live-capture
  reference to `NATIVE_DOWN_TIMERS.md` line 236.
