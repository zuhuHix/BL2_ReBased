## 2026-12-04: ResetAI per-entry resets, OnShieldDepleted stage 10, and ClearDenStats per-type clear, read as analyst

AI-assisted (Antigravity / Gemini 4 Neon). Lane ANALYST-RESET-AI-AND-SHIELD-DEPLETED, analyst only. Docs only: no code,
no dependency, and no bounds check changed.

- **Why:** (1) Hub ruling 2026-12-04-05 declined a slice no-op for `WillowGameInfo.ResetAI` over non-empty AI lists, so
  link 14 needs the real per-entry reset rules; (2) `WillowDamagePipeline.AdjustDamage` stage 10 still stops at
  `DEPLETED` (`NotRead`) whenever a hit takes a victim's shield to 0 (`#822`); (3)
  `StatusEffectsComponent.ClearDenStats` only had the empty-list rule read (NATIVE_LINKS_5_13_14_TAIL.md section 4) and
  stopped at `NotRead` on active status effects.
- **What:**
  - the new note `docs/verification/NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md`;
  - updated rows (`WillowDamagePipeline.AdjustDamage`, `StatusEffectsComponent.ClearDenStats`, `WillowGameInfo.ResetAI`)
    and new rows (`WillowPawn.OnShieldDepleted` / `WillowAIPawn.OnShieldDepleted`, `WillowPawn.FullyReplenishLife` /
    `FullyReplenishShields` / `RemoveAllStatusEffects`, `StatusEffectsComponent.RemoveDenStat` /
    `WillowAIPawn.RemoveDenStat` / `TranslateToDenStat`) in `docs/verification/NATIVE_INDEX.md`;
  - "read since" pointers in `NATIVE_DOWN_TIMERS.md`, `NATIVE_LINKS_5_13_14_TAIL.md` and `NATIVE_DAMAGE_DEATH.md`;
  - a docs-only `GATES.md` row.
- **Evidence:** local read-only Ghidra 12.1.4 readings under `tools/ue_lock.ps1` (`WillowGameInfo.ResetAI` and its
  `TargetableList`, `IHealable`, `IsBoss` and `AIDefinition.OnReset` callees; stage 10's `SetShieldStrength`,
  `ShieldResourcePool` value-change hook, `WillowShield` primed-state update, `WillowPawn.OnShieldDepleted`,
  `WillowAIPawn.OnShieldDepleted`, `WillowPawn.OnShieldFull`, `CanCloak`/`Uncloak`, `Skill.NotifySkillEvent` events 10
  and 31, and `CombatMusicManager`'s shield-down threat hook; `StatusEffectsComponent.ClearDenStats`/`RemoveDenStat`,
  `WillowAIPawn.TranslateToDenStat`/`RemoveDenStat`, `WillowMind.GetDen`, and `PopulationOpportunityDen.RemoveStat` /
  `AddStat`); `research/script_disasm.py`; and `tools/ghidra/class_layout.py`. Raw output stays under ignored
  `local/analysis/raisd/`.
- **Findings** (UNVERIFIED in game):
  - `WillowGameInfo.ResetAI` walks `GearboxEngineGlobals.GetTargetableList().FullTargetableList`; skips entries without
    `IHealable`, and skips bosses (`WillowAIPawn.IsBoss` via `WillowMind.AIClass.bBoss`, by fit) when
    `bBossesRegenHealthOnReset` is false; heals when `AIDef` is None or `AIDef.bHealOnReset` is true
    (`FullyReplenishLife` refills `HealthPool`, empties `MyHitRegionHelper.HitRegionDamageList`, recurses to
    `DrivenVehicle` and clears `bInjured` on `WillowAIPawn`; `FullyReplenishShields` refills `ShieldArmor` unless
    `BodyClass.bHideEmptyShieldBar` is set; `RemoveAllStatusEffects` calls
    `StatusEffectComp.ClearAllStatusEffects(false)` and recurses to `DrivenVehicle` on `WillowAIPawn`); and raises
    `AIDefinition.OnReset(ConsumerHandle)` whenever `AIDef` is non-None.
  - Stage 10 depletion runs `SetShieldStrength(S_after)` first (`ShieldResourcePool` updates `WillowShield.bPrimed` on
    `EquippedItems[0]` across the seven `EShieldPrimeMechanism` values and fires `ShieldPrimedStateChanged` on change),
    then `OnShieldDepleted(DamageInstigator, DamageType)`: notifies `SkillEffectManager` with event 10
    (`SEVT_ShieldDepletedAfterBeingFull`, when `bHasPoolBeenFullSinceLastBeingDepleted` is set) and event 31
    (`SEVT_ShieldDepleted`), calls `CombatMusicManager`'s shield-down threat hook for human-controlled pawns (gated by
    `TimeBetweenShieldDownThreats`), calls `Uncloak()` if `CanCloak()` is false (no-op when `bCloaked == 0` and, on AI,
    `!bVehicleBlockingActor`), and on `WillowAIPawn` plays `BodyClass.LostShieldAnim` (walking `AnimationParentBody`) if
    `DamageType` is in `LostShieldDamageTriggers`.
  - `StatusEffectsComponent.ClearDenStats` calls `RemoveDenStat(t)` once per unique `EStatusEffectType` in `0..=6`
    present in `ActiveStatusEffects`; `RemoveDenStat` ignores non-`WillowAIPawn` owners, maps types `1..=6` to
    `EDenStat` `2..=7` (`0` -> `0`, skipped), resolves `WillowMind.GetDen()` via `PopulationMaster` and
    `PopulationOpportunityIndex` (by fit), and on a resolved `PopulationOpportunityDen` propagates one hop across
    `SharedThreatDens`, decrements `StatValue` when `Stat == TrackedStat`, and calls
    `PopulationAspect.DenStatRemoved(Pawn)` on `Aspect` and `Aspects`.
- **Needs the hub:** (1) whether to extend `#801`'s Off-only `ThreatModelNoOp` logged harness setting
  (`crates/ow-combat/src/combat_music.rs`) to `CombatMusicManager`'s shield-down threat call inside
  `WillowPawn.OnShieldDepleted`; (2) whether a follow-up lane should populate `Engine.TargetableList` in `ow-combat` so
  link 14 runs `ResetAI` over the live adult bullymong instead of taking the empty-list path.
- **Hub rulings (2026-12-04):**
  - **Approved** (Off only, gated by the existing explicit `ThreatModelNoOp` setting, logged as a harness input,
    Reference unchanged, UNVERIFIED): extend `#801`'s `ThreatModelNoOp` stand-in to `CombatMusicManager`'s shield-down
    threat call inside `WillowPawn.OnShieldDepleted`.
  - **Approved** (Off only, logged as a harness input, Reference unchanged, UNVERIFIED): wire `Engine.TargetableList`
    registration into the `ow-combat` spawn harness so link 14 exercises `WillowGameInfo.ResetAI` over the live adult
    bullymong instead of taking an artificially empty list.
- **Review r1 (#829):** rebased onto current `origin/main` (`4995de804`) resolving `GATES.md` and `NATIVE_INDEX.md`
  with all rows preserved; synced both approved hub rulings into `NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md` as settled
  (not open); aligned stage 10's proposed commit order with the native sequence (`RecentDamage` / severity before
  `SetShieldStrength`, damage-summary tail after `OnShieldDepleted`); marked `NATIVE_DOWN_TIMERS.md`'s slice no-op
  guidance superseded (empty list only) and added a forward pointer from `NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md`;
  rewrote `ClearDenStats` as an own-words behavioral rule without loop-variable narration; and explicitly labeled the
  three fitted `GearboxMind`/`WillowMind` field identities `UNVERIFIED` with callee types noted as evidence for the
  fit.
