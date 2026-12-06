# StatusEffectsComponent lifecycle, Phaselock targeting gaps, and WillowAIComponent hold subclasses (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon), analyst lane ANALYST-STATUS-EFFECTS-APPLY-AND-PHASELOCK-GAPS, decision
`docs/decisions/2026-12/2026-12-04-17-record-statuseffectscomponent-lifecycle-phaselock-targeting.md`. Read from the
game executable with Ghidra (`tools/ghidra/run.ps1 -ReadOnly` and local read-only scripts under the machine lock).
Field names, enum values, and class hierarchies come from the cooked packages (`tools/ghidra/class_layout.py` and
`research/script_disasm.py`). Written in our own words: no decompiler output, pseudo-code, addresses, offsets, or
listing structure is reproduced here, and raw output stays under ignored `local/analysis/`. **Every rule is UNVERIFIED
in the running game.** Section 7 gives the bl-sdk checks that would confirm them.

**Clean room.** The lane that wrote this note implements none of it. A fresh implementer codes the rules from this note
alone.

## 1. Scope and summary

This note closes three bounded gaps across status effects and Phaselock targeting / holds:

| Area | Question settled | Confidence | Status |
|---|---|---|---|
| `StatusEffectsComponent` chance and query helpers | `RollChanceForStatusEffect` gates, full factor set, and `ApplyStatusEffect` dispatch; `IsAffectedWithStatusEffectType` and `IsRegionAffectedWithStatusEffect` scans | high (gates, scans, dispatch), medium-high (chance factor order) | UNVERIFIED |
| `StatusEffectsComponent` apply and stacking | Script `ApplyStatusEffect` + `UpdateRegionData` rules: non-DoT no-refresh, DoT adjacent-region spillover, in-place higher-DPS replacement preserving `AccumulatedSpreadTime`, lower/equal-DPS `TotalElapsedTime` reset, `OngoingEffects` reset, skill events 36 and 40 | high (script bytecode) | UNVERIFIED |
| `StatusEffectsComponent` per-frame update | Native tick: once-per-type `OngoingEffects.Duration`, 0.33 s DoT cadence with `bCanApplyStatusEffects` re-entry guard, `OngoingEffects` shield/health accumulation, natural expiration (`OnStatusEffectEnd`, `OnDurationEnd`, `RemoveDenStat`, skill event 41 with owner as both instigator and recipient), `LastPrimaryStatusEffect` tail-entry selection, `bUpdateAudio` dispatch | high | UNVERIFIED |
| Phaselock targeting unread items | `Pawn.IsAliveAndWell` shared across all five pawn classes; `ITargetable` `IsAutoAimTarget`, `IsTargetable`, auto-aim center, auto-aim radius, and LOS aim point across `Pawn`, `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`, and `WillowAIPawn` | high (vtable dispatch and bodies); unread static socket `FName` on `WillowPawn` LOS aim point | UNVERIFIED |
| `WillowAIComponent` hold subclass virtuals | Complete subclass census (`WillowAIBlackboardComponent`, `WillowAIDenComponent`, script-only `WillowAIEncounterComponent`): zero subclasses override any hold virtual (`PhaseLockOnHold`, `HoldPhaseLock`, `ReleasePhaseLock`, `HeadLookOnHold`, `OnHold`, `Hold`, `Release`, or the five `AIComponent` typed queries) | high | UNVERIFIED |

## 2. `StatusEffectsComponent` lifecycle

`StatusEffectsComponent` has no subclasses in the cooked packages (`Core`, `Engine`, `GearboxFramework`, `WillowGame`,
`Startup`). `EStatusEffectType` defines seven active slots (`STATUS_EFFECT_Unknown` = 0, `Ignite` = 1, `Corrosive` = 2,
`Shock` = 3, `Amp` = 4, `Slow` = 5, `Healing` = 6; `STATUS_EFFECT_MAX` = 7), matching the seven-element `OngoingEffects`
array of `OngoingEffectInfo` (`TotalDamageDealtToHealth`, `TotalDamageDealtToShields`, `Duration`).

### 2.1 Combat callers and `RollChanceForStatusEffect` (native)

During direct combat hits, script `WillowPawn.TookDamageFromEnemy` calls `StatusEffectComp.RollChanceForStatusEffect`
only when all six guards hold: `GetHealth() > 0`, `bTakingRadiusDamage` is false, `DrivenVehicle` is None,
`StatusEffectComp` is non-None, `WillowDamageTypeDefinition(GetPipelineDamageType(Pipeline))` is non-None, and that
definition's `StatusEffect` is non-None. (`WillowPawn.TookDamageFromFriendly`, `WillowPawn.TakeRadiusDamage`,
`Behavior_AttemptStatusEffect.AttempEffect`, and `Behavior_AttachAOEStatusEffect.ApplyBehaviorToContext` are the other
script callers; `StatusEffectsComponent.RollChanceForStatusEffect` has no other native caller.)

`StatusEffectsComponent.RollChanceForStatusEffect` runs in this order:

1. **Entry gates:** returns without applying unless `bEnabled` is true, `bOwnerDied` is false,
   `bCanApplyStatusEffects` is true, `StatusEffectDefinition` is non-None, `Owner` is non-None, and (when `OwnerTarget`
   is non-None) `OwnerTarget.CanReceiveStatusEffects(StatusEffectDefinition)` returns true.
2. **Chance calculation:** multiplies the factors below, multiplies by `0.01`, and clamps the product to `[0.0, 1.0]`:
   - **Surface base chance:** matched from `StatusEffectDefinition.DamageSurfaceChanceModifiers` using the hit surface
     (or shield surface when shields absorbed damage), overridden by `HitRegion` when
     `HitRegion.StatusEffectResistanceOverride` equals `StatusEffectDefinition`.
   - **Target resistance modifier:** `StatusEffectDefinition.TargetStatusEffectChanceModifier`, evaluated with
     `OwnerTarget.GetAttributeContextSource()`.
   - **Causer fire-interval factor:** `DamageCauser.GetFireIntervalChanceModifier()`, or `1.0` when `DamageCauser` is
     None.
   - **Causer status-chance modifiers:** `DamageCauser.GetStatusEffectBaseChanceModifier()` and
     `DamageCauser.GetStatusEffectChanceModifier()`.
   - **Friendly/player-vs-player scale:** from `GlobalsDefinition` when the target is a pawn distinct from the
     instigator's pawn.
   - **Instigator controller modifiers:** `InstigatedStatusEffectChanceModifier` and the per-element chance modifier
     for `StatusEffectType` (`Ignite` = 1, `Corrosive` = 2, `Shock` = 3, `Amp` = 4).
   - **Level-difference scale:** from `GlobalsDefinition` / `BalanceModifierDefinition` when balanced actors exist.
   - **Caller modifier:** the optional `ChanceModifier` argument (default `1.0`).
3. **Roll and dispatch:** when `chance > 0.0001` (or the debug guaranteed-proc flag is set) and `FRand() <= chance`,
   invokes script `StatusEffectsComponent.ApplyStatusEffect` through `ProcessEvent` with `bIsFromSpreading = false`.

### 2.2 Query helpers (native)

- **`IsAffectedWithStatusEffectType(Type)`:** linearly scans `ActiveStatusEffects` and returns true as soon as an entry
  has a non-None `StatusEffectDefinition` whose `StatusEffectType` equals `Type`; otherwise returns false.
- **`IsRegionAffectedWithStatusEffect(Region, StatusEffect, out AffectedIndex)`:** returns false immediately when
  `StatusEffect` is None or `ActiveStatusEffects` is empty. Otherwise linearly scans `ActiveStatusEffects` for the
  first entry with a non-None `StatusEffectDefinition`, `entry.StatusEffectDefinition.StatusEffectType ==
  StatusEffect.StatusEffectType`, and `entry.HitRegion == Region`. When found, writes the zero-based index to
  `AffectedIndex` (if supplied) and returns true; otherwise returns false without modifying `AffectedIndex`.

### 2.3 Application and stacking (`ApplyStatusEffect` and `UpdateRegionData`, script)

`StatusEffectsComponent.ApplyStatusEffect` runs in this order:

1. **Enabled check:** returns immediately when `bEnabled` is false.
2. **First-time enemy skill event (36):** computes `was_affected_type = IsAffectedWithStatusEffectType(type)`. When
   `InstigatedBy` casts to `WillowPlayerController`, `was_affected_type` is false, `Owner` casts to `Pawn`, and
   `WPC.GetSkillManager()` is non-None, invokes `SkillEffectManager.NotifySkillEvent(36, WPC, Owner.Controller, None,
   None, StatusEffectDefinition)` (event 36 = `AppliedStatusEffectToEnemy`).
3. **Presence check:** computes `already_present`. When `StatusEffectDefinition.bIsRegionSpecific` is true, sets
   `already_present = IsRegionAffectedWithStatusEffect(HitRegion, StatusEffectDefinition)`; otherwise clears the local
   `HitRegion` to None and sets `already_present = was_affected_type`.
4. **Duration check:** evaluates `duration = BaseDuration * TargetStatusEffectDurationModifier`. If
   `duration <= 0.0001` and `StatusEffectDefinition.bIsInfiniteDuration` is false, returns immediately without mutating
   `ActiveStatusEffects`.
5. **Construct `ActiveStatusEffect` (`ASE`):** populates `Duration = duration`, `TotalElapsedTime = 0.0`,
   `AccumulatedTime = 0.0`, `EventInstigator = InstigatedBy`, `DamageCauser`, `DamageSource =
   WillowDmgSource_StatusEffect`, `StatusEffectDefinition`, `HitRegion`, `HitInfo = CreateTraceHitInfo(HitRegion)`,
   `OwnerComponent = Self`, `bIsInfiniteDuration`, `TravelledTargets` (adds `OwnerTarget` if absent), and spread fields
   (`SpreadTimeInterval`, `SpreadRadius = BoundingSphereRadius + BaseSpreadDistance`, `SpreadCap`). When
   `StatusEffectDefinition.bDoesDamageOverTime` is true, computes `DamagePerSecond` from
   `DamageCauser.GetStatusEffectBaseDamage(InstigatedBy)` multiplied by instigator global and per-element status damage
   modifiers, `TargetStatusEffectDamageModifier`, and any matching `HitRegion` resistance override.
6. **Stacking, spillover, or refresh (`UpdateRegionData(out ASE)`):**
   - **When `already_present` is false:** appends `ASE` to `ActiveStatusEffects` and records `HitRegion` in
     `TravelledRegions`.
   - **When `already_present` is true:** calls script `UpdateRegionData(ASE)`, which checks
     `ASE.StatusEffectDefinition.bDoesDamageOverTime` and `IsRegionAffectedWithStatusEffect(ASE.HitRegion,
     ASE.StatusEffectDefinition, out AffectedIndex)`:
     - **Non-DoT effects (for example Slag / `STATUS_EFFECT_Amp`):** when `bDoesDamageOverTime` is false,
       `UpdateRegionData` returns immediately without mutating `ActiveStatusEffects`. `ApplyStatusEffect` does not
       append a duplicate entry and leaves `already_present` true. Re-applying an active non-DoT effect neither stacks
       nor resets `TotalElapsedTime`.
     - **DoT adjacent-region spillover:** when `bDoesDamageOverTime` is true and `ASE.HitRegion` is non-None, iterates
       `ASE.HitRegion.AdjacentHitRegions`. On the first adjacent region not yet affected by that status effect type,
       retargets `ASE.HitRegion` to that adjacent region, updates `ASE.HitInfo` (when `bIsRegionSpecific`), appends
       `ASE` to `ActiveStatusEffects`, and returns. Back in `ApplyStatusEffect`, because `ASE.HitRegion` changed,
       updates the local `HitRegion` and clears `already_present = false` so the newly affected region runs step 7.
     - **DoT in-place upgrade or duration refresh:** when no open adjacent region exists (or `ASE.HitRegion` is None),
       compares `ASE.DamagePerSecond > ActiveStatusEffects[AffectedIndex].DamagePerSecond` (strictly greater):
       - **Strictly greater:** saves `ActiveStatusEffects[AffectedIndex].AccumulatedSpreadTime`, overwrites
         `ActiveStatusEffects[AffectedIndex] = ASE` **in place** (keeping its array index, adopting the new
         `DamagePerSecond`, `Duration`, `TotalElapsedTime = 0.0`, and `AccumulatedTime = 0.0`), and restores
         `AccumulatedSpreadTime`.
       - **Less than or equal:** leaves the entry in place and resets **only**
         `ActiveStatusEffects[AffectedIndex].TotalElapsedTime = 0.0` (preserving its `DamagePerSecond`,
         `AccumulatedTime`, and `AccumulatedSpreadTime`).
   *(This corrects `NATIVE_DAMAGE_DEATH.md` section 8.2's earlier shorthand that re-application always resets both
   elapsed and accumulated time.)*
7. **Emitters, behaviors, and instinct action:** walks `GetRegionSocketNames(HitRegion)` and updates each
   `StatusEffectReplicatedEmitter` via `UpdateEffect(type, true)`. When `already_present` is false, runs
   `BehaviorBase.RunBehaviors` on `OnDurationBegin` and `OnApplication` with `Owner`, and notifies a player instigator
   via `NotifyInstinctSkillAction(3)`.
8. **First-time type bookkeeping and skill event (40):** when `was_affected_type` is false:
   - calls `AddDenStat(type)`;
   - when `InstigatedBy` is a `WillowPlayerController` and `AppliedEffectStatId` is not `None`, calls
     `WPC.PlayerStats.IncrementIntStat(AppliedEffectStatId)`;
   - when `type < OngoingEffects.Length`, zeroes `OngoingEffects[type]` (`TotalDamageDealtToHealth = 0.0`,
     `TotalDamageDealtToShields = 0.0`, `Duration = 0.0`);
   - when `Owner` is a `Pawn` whose `Controller` is a `WillowPlayerController` with a non-None `GetSkillManager()`,
     invokes `SkillEffectManager.NotifySkillEvent(40, InstigatedBy, OwnerWPC, None, None, StatusEffectDefinition)`
     (event 40 = `StatusEffectTypeBegin`).
9. **Body consumption and audio flag:** calls `UpdateBodyConsumptionPercent()` and sets `bUpdateAudio = true`.

### 2.4 Per-frame update (`StatusEffectsComponent::Tick`, native)

1. **Entry gate:** returns immediately unless `bEnabled` is true and `bOwnerDied` is false.
2. **`OngoingEffects` duration accumulation:** for each distinct status-effect type (`0` through `6`), if at least one
   entry in `ActiveStatusEffects` has that `StatusEffectType`, adds `DeltaTime` **once** to
   `OngoingEffects[type].Duration` (multiple region entries of the same type do not multiply the duration increment).
3. **Clear re-entry sentinel:** sets `bStatusEffectsCleared = false`.
4. **Per-entry update loop** over `ActiveStatusEffects`:
   - **Time step and expiration flag:** if `bIsInfiniteDuration` is false and `TotalElapsedTime + DeltaTime >=
     Duration`, clamps `step_dt = Duration - TotalElapsedTime` and sets `expired = true`; otherwise `step_dt =
     DeltaTime` and `expired = false`. Increments both `TotalElapsedTime` and `AccumulatedTime` by `step_dt`.
   - **DoT tick (0.33 s cadence plus final partial tick):** when `StatusEffectDefinition` is non-None,
     `bDoesDamageOverTime` is true, `DamageTypeDefinition` is non-None, `bIsInfiniteDuration` is false, and either
     `expired` is true or `AccumulatedTime > 0.33`:
     - computes `dot_damage = AccumulatedTime * DamagePerSecond`;
     - when `dot_damage > 0.0`, saves `bCanApplyStatusEffects`, clears it to false (preventing DoT ticks from
       re-rolling status effects), allocates a `DamagePipeline` for `StatusEffectDefinition.DamageTypeDefinition`,
       invokes `Owner.TakeDamage(dot_damage, ...)` with `DamageSource = WillowDmgSource_StatusEffect`, restores
       `bCanApplyStatusEffects`, adds `DamageSummary.DamageDealtToShields` to
       `OngoingEffects[type].TotalDamageDealtToShields` and `DamageSummary.FinalDamage` to
       `OngoingEffects[type].TotalDamageDealtToHealth`, and releases the pipeline;
     - if `Owner` became None/died or `bStatusEffectsCleared` became true during `TakeDamage` (for example, lethal DoT
       triggering `ClearAllStatusEffects`), returns immediately from `StatusEffectsComponent::Tick` (skipping the rest
       of the loop, step 5 `LastPrimaryStatusEffect`, and step 6 `UpdateAudio`);
     - subtracts `0.33` from `AccumulatedTime`.
   - **Spreading:** when `bCanSpread` is true and `SpreadTimeInterval > 0.0001`, adds `DeltaTime` to
     `AccumulatedSpreadTime`. When it exceeds `SpreadTimeInterval`, subtracts `SpreadTimeInterval`, increments
     `SpreadAttempt`, attempts intra-pawn region spread and inter-actor spread within `SpreadRadius` up to `SpreadCap`
     (skipping `Owner` and players; the inter-actor spread helper checks `bEnabled`, not `bOwnerDied`, not infinite,
     evaluates spread chance, rolls `FRand()`, updates `TravelledTargets`, and invokes `ApplyStatusEffect` with
     `bIsFromSpreading = true`).
   - **Expiration (`expired == true`):**
     - invokes script `OnStatusEffectEnd(entry)` (turns off matching region `StatusEffectReplicatedEmitter` via
       `UpdateEffect(type, false)`, notifies a player instigator via `NotifyInstinctSkillAction(3)`, sets
       `bUpdateAudio = true`);
     - runs `BehaviorBase.RunBehaviors(StatusEffectDefinition.OnDurationEnd, Owner)`;
     - removes the entry from `ActiveStatusEffects`;
     - if no remaining entry in `ActiveStatusEffects` has the same `StatusEffectType`, calls `RemoveDenStat(type)` and,
       when `Owner` is a `Pawn` whose `Controller` is a `WillowPlayerController` with a non-None `GetSkillManager()`,
       invokes `SkillEffectManager.NotifySkillEvent(41, OwnerWPC, OwnerWPC, None, None, StatusEffectDefinition)`
       (event 41 = `StatusEffectTypeEnd`; **note:** natural expiration passes `OwnerWPC` as both `EventInstigator` and
       `EventRecipient`, whereas `ClearAllStatusEffects` passes `EventInstigator = None`, per
       `NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md`, decision `2026-12-04-13` (PR #835, not yet on main));
     - if no remaining entry targets that `HitRegion`, marks the region emitter for a `2.0 s` fadeout.
5. **`LastPrimaryStatusEffect` priority / selection:** after the loop, sets `new_primary = None` when
   `ActiveStatusEffects` is empty, else **`ActiveStatusEffects.Last().StatusEffectDefinition`** (the highest-index,
   most recently appended active entry). In-place `UpdateRegionData` refreshes or DPS upgrades keep the entry's index
   and therefore do not change primary priority; adjacent-region spillover appends to the tail and therefore becomes
   `new_primary`. When `new_primary != LastPrimaryStatusEffect`, stores `LastPrimaryStatusEffect = new_primary` and
   calls `OwnerTarget.ReactToPrimaryStatusEffect(new_primary)`.
6. **Audio update:** when `bUpdateAudio` is true, invokes script `UpdateAudio()` via `ProcessEvent` (which calls
   `FillEffectActivityLists`, `StartEffectSound`, `StopEffectSound`, and clears `bUpdateAudio = false`).

## 3. Phaselock targeting unread items (`NATIVE_PHASELOCK_TARGETING.md`)

This settles the two unread gaps in `NATIVE_PHASELOCK_TARGETING.md` (lines 64 and 114): `Pawn.IsAliveAndWell` and the
`ITargetable` queries called by `WillowAutoAimStrategy`'s candidate scorer.

### 3.1 `Pawn.IsAliveAndWell`

`APawn::execIsAliveAndWell` dispatches through one virtual slot on the primary pawn vtable. All five classes in the
combat pawn hierarchy (`Pawn`, `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`, and `WillowAIPawn`) point that virtual
slot to the **exact same native body**:

- Returns true when `bDeleteMe` (`Actor`), `bIsInjured` (`Pawn`), and `bIsDead` (`Pawn`) are all false; otherwise
  returns false.
- Reads only those three booleans. It does not read `HealthPool`, writes nothing, loads nothing, and draws nothing.

This confirms `NATIVE_PHASELOCK_TARGETING.md` section 4's inference ("alive and not injured") and settles that
`HealthStateExpressionEvaluator` (`bHealthy`) depends solely on `!bDeleteMe`, `!bIsInjured`, and `!bIsDead`.

### 3.2 `ITargetable` queries in `WillowAutoAimStrategy`

`WillowAutoAimStrategy`'s candidate scorer calls five `ITargetable` virtual methods on each candidate target, in this
order. `Pawn` itself defines the base `ITargetable` subobject (`GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`, and
`WillowAIPawn` implement it; `WillowAIPawn` overrides four of the five slots). Note that on `WillowAIPawn`, the
override flags and values (`bInjured`, `bOverrideAutoAimRange`, `bOverrideAutoAimOrigin`, `AutoAimRangeOverride`,
`AutoAimOriginOverride`) sit past a `MapProperty` in the class layout; those field identities are fitted by layout
order past `MapProperty` and remain `UNVERIFIED` in the running game.

| Order | `ITargetable` query | `GearboxPawn` / `WillowPawn` / `WillowPlayerPawn` | `WillowAIPawn` override |
|---|---|---|---|
| 1 | `IsAutoAimTarget()` | `bAutoAimTarget` is true, and when `DrivenVehicle` is non-None, the vehicle's virtual auto-aim check returns true (unread on `Vehicle`) | `!bHidden` and `bAutoAimTarget`, and when `DrivenVehicle` is non-None, the vehicle's virtual auto-aim check returns true (unread on `Vehicle`) |
| 2 | `IsTargetable(bIgnoreCloak)` | ignores `bIgnoreCloak`; returns true when `!bDeleteMe` and `!bIsDead`, else returns `bIsInjured` and (`InjuredDeadState == INJUREDDEAD_None` on `WillowPawn` / `WillowPlayerPawn`; unconditional on `GearboxPawn`) | when `!bIgnoreCloak`, `BodyClass` is non-None, and `bCloaked != 0`, walks `BodyClass` through `AnimationParentBody` while `bCloakUseParentData` is set and returns false if the effective `CloakStyle != CLOAKSTYLE_VisibleHUD`; otherwise returns `!bDeleteMe` and `!bIsDead` (no injured fallback) |
| 3 | Auto-aim center (world position projected to screen) | `Mesh.Bounds.Origin` when `Mesh` is non-None, else `Actor.Location` | when `bOverrideAutoAimOrigin` is true, rotates `AutoAimOriginOverride` by `Actor.Rotation` and adds `Actor.Location`; otherwise delegates to `GearboxPawn` (`Mesh.Bounds.Origin` when `Mesh` is non-None, else `Actor.Location`) |
| 4 | Auto-aim target radius (float) | `Mesh.Bounds.SphereRadius` when `Mesh` is non-None, else `0.0` | when `bOverrideAutoAimRange` is true, returns `AutoAimRangeOverride`; otherwise `Mesh.Bounds.SphereRadius` when `Mesh` is non-None, else `0.0` |
| 5 | LOS aim point (world position for visibility trace) | `Pawn` / `GearboxPawn`: `Actor.Location + (0, 0, BaseEyeHeight)`. `WillowPawn` / `WillowPlayerPawn`: when `Mesh` and `BodyClass` are both non-None, queries `Mesh.GetSocketWorldLocationAndRotation` for a static cached socket `FName` (unread global `FName`) and returns that socket's world position if found; otherwise falls back to `Actor.Location + (0, 0, BaseEyeHeight)` | inherits `WillowPawn`'s body unchanged (socket lookup when `Mesh` and `BodyClass` are both non-None; fallback `Actor.Location + (0, 0, BaseEyeHeight)`) |

**Angular-radius formula confirmation.** The candidate scorer compares screen-space offset `s` against the angular
target radius `rT = radius * RadiusMultiplier / (depth * tan(FOV/2))`, matching `NATIVE_PHASELOCK_TARGETING.md` section
3 step 3.

**`ITargetable.CanReceiveStatusEffects` (cross-check).** `GearboxPawn`, `WillowPawn`, and `WillowPlayerPawn` share one
body that forwards to a sibling `ITargetable` status-capability check; `WillowAIPawn` adds a guard that checks its
balance/definition flag before forwarding to the same sibling check.

## 4. `WillowAIComponent` / `PhaseLockHolds` subclass virtuals (`holds.rs:472`)

A full subclass census across all five cooked code packages (`Core.upk`, `Engine.upk`, `GearboxFramework.upk`,
`WillowGame.upk`, `Startup.upk`) shows that `WillowAIComponent` has **exactly three subclasses**:

- `WillowAIBlackboardComponent` (direct native subclass of `WillowAIComponent`);
- `WillowAIDenComponent` (direct native subclass of `WillowAIComponent`);
- `WillowAIEncounterComponent` (pure UnrealScript subclass of `WillowAIDenComponent`: zero declared functions in
  `WillowGame.upk`, absent from the executable's native registration tables and UTF-16 class names; inherits
  `WillowAIDenComponent`'s C++ vtable unchanged).

Scanning the read-only data segment of the executable for every vtable referencing `WillowAIComponent`'s
`PhaseLockOnHold`, `HoldPhaseLock`, or `ReleasePhaseLock` yields **exactly three vtables** (`WillowAIComponent`,
`WillowAIBlackboardComponent`, and `WillowAIDenComponent`). Comparing every hold-related virtual slot across
`AIComponent` and those three vtables gives:

| Virtual slot | `AIComponent` | `WillowAIComponent` | `WillowAIBlackboardComponent` | `WillowAIDenComponent` (and `WillowAIEncounterComponent`) |
|---|---|---|---|---|
| `PhaseLockOnHold` | not declared | `PhaseLockHolds.Length > 0` | identical to `WillowAIComponent` | identical to `WillowAIComponent` |
| `HoldPhaseLock` | not declared | deduped append to `PhaseLockHolds` (ignores `None` holder) | identical to `WillowAIComponent` | identical to `WillowAIComponent` |
| `ReleasePhaseLock` | not declared | remove matching entry from `PhaseLockHolds` (ignores `None` holder) | identical to `WillowAIComponent` | identical to `WillowAIComponent` |
| `HeadLookOnHold` | not declared | `HeadLookHolds.Length > 0` | identical to `WillowAIComponent` | identical to `WillowAIComponent` |
| `TargetOnHold`, `MovementOnHold`, `DemigodOnHold`, `GodOnHold`, `DialogOnHold` | five pure `.Length > 0` checks | all five inherited unchanged from `AIComponent` | identical to `AIComponent` | identical to `AIComponent` |
| `OnHold` | `Holds.Length > 0` | checks mounted vehicle/mount `AIComponent.OnHold()` first, else `AIComponent.OnHold()` | identical to `WillowAIComponent` | identical to `WillowAIComponent` |
| `Hold`, `Release` | deduped append / remove on `Holds` | calls `AIComponent` base, then notifies owner pawn on hold-state transition | identical to `WillowAIComponent` | identical to `WillowAIComponent` |

**Result for `crates/ow-combat/src/holds.rs:472`:** no subclass of `WillowAIComponent` overrides `PhaseLockOnHold`,
`HoldPhaseLock`, `ReleasePhaseLock`, `HeadLookOnHold`, `OnHold`, `Hold`, `Release`, or any of `AIComponent`'s five
typed hold-query virtuals. `holds.rs`'s `NotRead` guard for subclasses of `WillowAIComponent` can be lifted for
`WillowAIBlackboardComponent`, `WillowAIDenComponent`, and `WillowAIEncounterComponent` in `ParityMode::Off`, while
continuing to refuse any unknown future subclass.

## 5. Proposed Off contracts (for a separate implementer; UNVERIFIED)

**`ParityMode::Reference` is unchanged** for every item in this note.

### 5.1 `StatusEffectsComponent` lifecycle (Off only)

- **Query helpers (`IsAffectedWithStatusEffectType`, `IsRegionAffectedWithStatusEffect`):** pure reads over
  `ActiveStatusEffects`. Preflight validates that `ActiveStatusEffects` is an array of `ActiveStatusEffect` structs and
  that each non-None `StatusEffectDefinition` exposes `StatusEffectType` as a byte. Zero writes, loads, or draws.
- **Script `ApplyStatusEffect` and `UpdateRegionData`:** execute the shipped UnrealScript bytecode once the native
  helpers it calls are wired.
  - Under settled hub ruling `2026-12-04-17` (`ParityMode::Off` only, `ParityMode::Reference` unchanged, UNVERIFIED in
    game; extending `2026-12-04-05` and `2026-12-04-13` (PR #835, not yet on main)'s explicit headless Off presentation
    stand-in): `GetEmitterForSocketRegion`, `StatusEffectReplicatedEmitter.UpdateEffect`,
    `UpdateBodyConsumptionPercent`, and `UpdateAudio` / `StartEffectSound` / `StopEffectSound` may no-op and log as
    harness presentation stand-ins when enabled (still clearing `bUpdateAudio = false`), keeping typed
    `NotRead`/`NotPorted` when the headless presentation setting is off.
  - Keep `BehaviorBase.RunBehaviors` (`OnDurationBegin`, `OnApplication`, `OnDurationEnd`), non-empty `ActiveEmitters`
    actor teardown, and `AddDenStat` / `RemoveDenStat` on non-empty dens explicit or `NotRead` until ported.
- **Native `StatusEffectsComponent::Tick` (Off only):**
  - Preflight checks `bEnabled`, `bOwnerDied`, `ActiveStatusEffects` element schema, `OngoingEffects` length (>= 7),
    and `bCanSpread`: refuse `NotRead` when any active entry has `bCanSpread` true with `SpreadTimeInterval > 0.0001`
    until inter-actor spreading is ported, and refuse `NotRead` when `OwnerTarget.ReactToPrimaryStatusEffect` must fire
    on an unsupported target class.
  - Commit applies the exact section 2.4 order: once-per-type `OngoingEffects[type].Duration += DeltaTime`, clear
    `bStatusEffectsCleared = false`, per-entry clamped `step_dt`, 0.33 s / expiration DoT `TakeDamage` with
    `bCanApplyStatusEffects` saved/cleared/restored, `OngoingEffects[type]` shield and health accumulation, immediate
    return from `Tick` (skipping steps 5 and 6) on owner death or `bStatusEffectsCleared`, natural expiration
    (`OnStatusEffectEnd`, `OnDurationEnd`, removal, last-of-type `RemoveDenStat` and `NotifySkillEvent(41, OwnerWPC,
    OwnerWPC, ...)`), `LastPrimaryStatusEffect` tail update, and `bUpdateAudio` dispatch.

### 5.2 Phaselock targeting (`IsAliveAndWell` and `ITargetable`, Off only)

- **`Pawn.IsAliveAndWell`:** register in Off for `Pawn`, `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`, and
  `WillowAIPawn` (and script-only subclasses inheriting them). Preflight checks `bDeleteMe`, `bIsInjured`, and
  `bIsDead` declarations as bools; returns true only when all three are false (no writes, loads, or draws).
- **`ITargetable` auto-aim queries (Off only):**
  - `IsAutoAimTarget`: refuse `NotRead` when `DrivenVehicle` is non-None (vehicle virtual unread); otherwise check
    `bAutoAimTarget` (and `!bHidden` on `WillowAIPawn`).
  - `IsTargetable(bIgnoreCloak)`: on `WillowAIPawn`, implement the `bCloaked` + `AnimationParentBody` walk checking
    `CloakStyle != CLOAKSTYLE_VisibleHUD` (with cycle guard, refusing `NotRead` on a cycle or missing field), then
    `!bDeleteMe` and `!bIsDead`; on `GearboxPawn` / `WillowPawn` / `WillowPlayerPawn`, implement `!bDeleteMe` and
    `!bIsDead`, else `bIsInjured` and (on `WillowPawn` / `WillowPlayerPawn`) `InjuredDeadState == INJUREDDEAD_None`.
  - Auto-aim center and radius: implement `WillowAIPawn`'s `bOverrideAutoAimOrigin` / `AutoAimOriginOverride` (rotated
    by `Actor.Rotation` plus `Actor.Location`) and `bOverrideAutoAimRange` / `AutoAimRangeOverride` overrides first;
    otherwise read `Mesh.Bounds.Origin` / `Mesh.Bounds.SphereRadius` when `Mesh` is non-None, else `Actor.Location` /
    `0.0`. Under settled hub ruling `2026-12-04-17` (Off only, `Reference` unchanged, UNVERIFIED), when `Mesh == None`,
    the Off headless harness may attach a logged synthetic stand-in mesh with `Mesh.Bounds` (note: making `Mesh`
    non-None, so set any `AutoAimRangeOverride` first) or, on `WillowAIPawn`, set `bOverrideAutoAimRange` /
    `AutoAimRangeOverride`.
  - LOS aim point: on `Pawn` / `GearboxPawn`, return `Actor.Location + (0, 0, BaseEyeHeight)`. On `WillowPawn` /
    `WillowPlayerPawn` / `WillowAIPawn`, return `Actor.Location + (0, 0, BaseEyeHeight)` directly when either `Mesh` or
    `BodyClass` is None; refuse `NotRead` when both `Mesh` and `BodyClass` are non-None until the static cached socket
    `FName` global is read.

### 5.3 `WillowAIComponent` subclass holds (Off only)

- Extend `crates/ow-combat/src/holds.rs` exact-class admission for `PhaseLockOnHold`, `HoldPhaseLock`, and
  `ReleasePhaseLock` (and `HeadLookOnHold` / the five typed `AIComponent` queries) from `WillowAIComponent` alone to
  also admit `WillowAIBlackboardComponent`, `WillowAIDenComponent`, and `WillowAIEncounterComponent`.
- Keep unknown subclasses outside that set refused as `NotRead`. Keep `OnHold` / `Hold` / `Release` mount/pawn
  notification semantics separate (already distinct on `WillowAIComponent` vs `AIComponent`).

## 6. Synthetic test cases for a future implementer

1. **`UpdateRegionData` non-DoT no-refresh:** applying an already-active `bDoesDamageOverTime = false` effect (Slag
   shape) does not append a duplicate and does not reset `TotalElapsedTime`.
2. **`UpdateRegionData` DoT spillover, upgrade, and refresh:**
   - open adjacent region in `HitRegion.AdjacentHitRegions`: appends a second entry on the adjacent region and shifts
     `LastPrimaryStatusEffect` to the new tail;
   - no open adjacent region, strictly higher `DamagePerSecond`: replaces the entry in place, preserves
     `AccumulatedSpreadTime`, resets `TotalElapsedTime` and `AccumulatedTime`, keeps array order;
   - no open adjacent region, equal or lower `DamagePerSecond`: resets only `TotalElapsedTime = 0.0`, keeping existing
     `DamagePerSecond`, `AccumulatedTime`, and `AccumulatedSpreadTime`.
3. **`StatusEffectsComponent::Tick` DoT and expiration:**
   - two active entries of the same `StatusEffectType` increment `OngoingEffects[type].Duration` by `DeltaTime` once;
   - 0.33 s cadence fires `TakeDamage` with `bCanApplyStatusEffects` cleared during the call and restored afterwards,
     adds `DamageDealtToShields` and `FinalDamage` to `OngoingEffects[type]`, and subtracts `0.33` from
     `AccumulatedTime`;
   - final partial tick fires on expiration with clamped `step_dt`, removes the entry, and on last-of-type expiration
     fires `NotifySkillEvent(41, OwnerWPC, OwnerWPC, ...)` (verifying `EventInstigator == OwnerWPC`, distinct from
     `ClearAllStatusEffects`'s `None` in `NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md`);
   - lethal DoT calling `ClearAllStatusEffects` sets `bStatusEffectsCleared = true` and returns immediately from
     `StatusEffectsComponent::Tick` (skipping remaining entries, step 5 `LastPrimaryStatusEffect`, and step 6
     `UpdateAudio`);
   - `LastPrimaryStatusEffect` updates to the new tail (or `None` when empty) and calls `ReactToPrimaryStatusEffect`
     only on change.
4. **`Pawn.IsAliveAndWell`:** returns true iff `bDeleteMe`, `bIsInjured`, and `bIsDead` are all false across `Pawn`,
   `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`, and `WillowAIPawn`; ignores `HealthPool`.
5. **`ITargetable` Phaselock queries:**
   - `WillowAIPawn` hidden flag rejects `IsAutoAimTarget`, whereas `WillowPlayerPawn` hidden flag does not;
   - `WillowAIPawn` cloaked with `CloakStyle == CLOAKSTYLE_Hide` (and parent inheritance via `bCloakUseParentData`)
     returns false when `bIgnoreCloak = false` and true when `bIgnoreCloak = true` or `CLOAKSTYLE_VisibleHUD`;
   - `WillowAIPawn` `bOverrideAutoAimRange` / `bOverrideAutoAimOrigin` (rotated by `Actor.Rotation`) override
     `Mesh.Bounds`; `Mesh == None` without overrides yields center `Actor.Location`, radius `0.0`, and LOS aim point
     `Actor.Location + (0, 0, BaseEyeHeight)`;
   - `WillowPawn` with both `Mesh` and `BodyClass` non-None refuses `NotRead` on LOS aim point; non-None
     `DrivenVehicle` refuses `NotRead` on `IsAutoAimTarget`.
6. **`WillowAIComponent` subclass holds:** `HoldPhaseLock` / `PhaseLockOnHold` / `ReleasePhaseLock` succeed identically
   on `WillowAIComponent`, `WillowAIBlackboardComponent`, `WillowAIDenComponent`, and `WillowAIEncounterComponent`,
   ignoring `None` holders and deduplicating entries, while an unknown synthetic subclass still returns `NotRead`.

## 7. Live bl-sdk confirmation checks (not yet run)

1. **Status effect stacking and Slag no-refresh:** inflict Slag on a Bandit in game, wait 3 s, apply a second Slag hit,
   and inspect `StatusEffectComp.ActiveStatusEffects[0].TotalElapsedTime` via bl-sdk to confirm it does not reset;
   repeat with two Incendiary weapons (stronger then weaker, weaker then stronger) to confirm in-place replacement vs
   `TotalElapsedTime`-only reset and `LastPrimaryStatusEffect` ordering.
2. **DoT expiration skill event 41:** let an Incendiary DoT on Maya expire naturally while hooking
   `SkillEffectManager.NotifySkillEvent` to confirm event 41 fires with `EventInstigator == OwnerWPC`.
3. **Phaselock targeting and `IsAliveAndWell`:** toggle `bIsInjured` on a live pawn and call `IsAliveAndWell()`; probe
   a cloaked Stalker (`CLOAKSTYLE_Hide` vs `CLOAKSTYLE_VisibleHUD`) with `WillowAutoAimStrategy` to confirm cloak
   filtering and `AutoAimOriginOverride` / `AutoAimRangeOverride` readout.
4. **Subclass holds:** call `HoldPhaseLock` / `PhaseLockOnHold` / `ReleasePhaseLock` on a live
   `WillowAIDenComponent` / `WillowAIBlackboardComponent` instance and confirm `PhaseLockHolds` mutates identically.

## 8. Settled hub rulings and open items

1. **Settled hub ruling 1 (headless status-effect presentation stand-ins in Off, decision `2026-12-04-17`):** approved
   (`ParityMode::Off` only, `ParityMode::Reference` unchanged, UNVERIFIED in game) extending `2026-12-04-05` and
   `2026-12-04-13` (PR #835, not yet on main)'s explicit headless Off presentation stand-in (logged as harness input)
   to `GetEmitterForSocketRegion`, `StatusEffectReplicatedEmitter.UpdateEffect`, `UpdateBodyConsumptionPercent`, and
   `UpdateAudio` / `StartEffectSound` / `StopEffectSound` (while still clearing `bUpdateAudio = false`, and keeping
   `BehaviorBase.RunBehaviors`, non-empty `ActiveEmitters` teardown, and inter-actor spreading as typed `NotRead`).
2. **Settled hub ruling 2 (headless `ITargetable` bounds in Off, decision `2026-12-04-17`):** approved
   (`ParityMode::Off` only, `ParityMode::Reference` unchanged, UNVERIFIED in game): when `Mesh == None`, the Off
   headless harness may attach a logged synthetic stand-in mesh with `Mesh.Bounds` (note: making `Mesh` non-None, so
   set any `AutoAimRangeOverride` first) or, on `WillowAIPawn`, set `bOverrideAutoAimRange` / `AutoAimRangeOverride`,
   while keeping the unread static socket `FName` lookup refused (`NotRead`) whenever both `Mesh` and `BodyClass` are
   non-None.
3. **Unread items left intentionally out of scope:** the static cached socket `FName` global read by `WillowPawn`'s
   LOS aim point when `Mesh` and `BodyClass` are both non-None *(read since in
   [NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md](NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md) section 2.5,
   decision `2026-12-05-78`)*; `Vehicle` virtual auto-aim checks when `DrivenVehicle` is non-None *(read since in
   [NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md](NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md) section 2.3,
   decision `2026-12-05-78`)*; inter-actor status spreading (`SpreadCap` / `SpreadRadius` neighbor walk); and
   `OwnerTarget.ReactToPrimaryStatusEffect` receiver overrides.
