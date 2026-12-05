## 2026-12-04: Record mission kill-credit, `ow-mission` `NotRead` closures, and Second Wind exit natives

AI-assisted (Antigravity / Gemini 4 Neon). Docs-only clean-room analysis
(`ANALYST-MISSION-KILL-CREDIT-AND-SECOND-WIND`); no production code changed and `ParityMode::Reference` is unchanged.

### Context

To complete the Phase 4 vertical slice (spawn, fight, loot, equip, Phaselock, complete a mission, enter Fight For Your
Life, recover via Second Wind, or die and respawn), two clusters of native rules still had open items or `NotRead`
stops:

1. **Mission kill-credit, `ow-mission` `NotRead` gaps, and mission rewards:** `MissionTracker.NotifyPawnDied`'s
   kill-stat multimap population and `KillRestrictions` (`DamageCauserType` and `bMissionWeapon`),
   `MissionTracker.CanStartMission` / `SetMissionStatus` on `Complete` missions with `bRepeatable`,
   `MissionTracker.SetActiveMission` plot-critical pending-kickoff overwrites, `MissionTracker.GetObjectivesProgress`
   resetting incomplete `bAllOrNothing` objectives, and reward open items (`TranslateObjectiveCount`,
   `ShouldGrantAlternateReward`, `GetCurrencyReward` / `GetOptionalCreditReward`, and `GetItemRewardsForPlayer`).
2. **FFYL Second Wind exit and kill-skill trigger:** the end-to-end exit chain out of `WillowPlayerPawn`'s `'injured'`
   state (`GoFromInjuredToHealthy`, `ClearPlayerInjuredState`, `injured.EndState`,
   `AttributeEffect.RemoveAttributeEffects`) plus the unread natives `Actor.SetCanTarget`, `WillowPawn.SetRevivePct` /
   `GetRevivePct`, `WillowPlayerController.NotifyInstinctSkillAction`,
   `WillowPlayerStats.IncrementPlayerSecondWindStat`, and the Second Wind presentation hooks (`DisplaySecondWind`,
   `DisplayGenericRevive`, `SetInstanceDataOwnerVisibility`, `UpdateInjuredOverrideAnimNode`).

### What was read (clean room, `UNVERIFIED` in game)

Recorded in
[NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md](../../verification/NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md):

- **Mission kill-credit and `ow-mission` closures:**
  - `MissionTracker` populates and removes `(StatId, Objective)` multimap entries symmetrically as primary, sub, and
    branching objective sets activate, advance, complete, or reset; `NotifyPawnDied` queries
    `CharacterClass.KilledStatID` and `Allegiance.AllegianceKilledStat` and applies all five `KillRestrictions` clauses
    (`DamageCauserType` with swapped SMG/AssaultRifle mapping and Melee/minion overrides, `DamageType`, crit flags,
    `HitRegionName`, and `bMissionWeapon`).
  - `CanStartMission` and `SetMissionStatus(..., Active)` accept `Complete` missions when `bRepeatable` is true,
    resetting old active sets and progress before reactivating.
  - `SetActiveMission` lets a `bPlotCritical` mission unconditionally overwrite `PendingMissionKickoff`, whereas a
    non-plot-critical mission writes only when the slot is empty.
  - `GetObjectivesProgress` with the reset flag true calls `IsMissionObjectiveComplete` (which uses
    `TranslateObjectiveCount` popcount when `bRememberItemsWithinObjective` is set) and zeroes incomplete active
    `bAllOrNothing` objective slots.
  - `ShouldGrantAlternateReward` walks `NextSet` to the final set and compares progress against
    `TranslateObjectiveCount(ObjectiveCount)`. `GetItemRewardsForPlayer`'s third level-like value is the
    playthrough-adjusted max level cap (50 on playthroughs 0 and 1), and its post-generation call is
    `WillowLeviathanService` item-spawned telemetry (source 3), not ownership registration.
- **FFYL Second Wind exit and kill-skill trigger:**
  - `WillowPlayerController` stays in `PlayerWalking` during Fight For Your Life and Second Wind; only
    `WillowPlayerPawn` exits state `'injured'` via `GotoState('None')` inside `GoFromInjuredToHealthy`, while
    `injured.EndState` removes `SavedInjuredModifiers` (including `HealthRegenerationDisabled`) via script
    `AttributeEffect.RemoveAttributeEffects` calling `AttributeDefinitionBase.RemoveAttributeModifier`.
  - `Actor.SetCanTarget` writes `Actor.bCanTarget` across `Actor`, `Pawn`, `WillowPawn`, `WillowPlayerPawn`, and
    `WillowAIPawn`.
  - `WillowPlayerPawn.SetRevivePct` / `GetRevivePct` read and write `WillowPlayerReplicationInfo.RevivePct` (with an
    authority upward-threshold dialog hook); `WillowAIPawn` uses its own `RevivePct` field (`UNVERIFIED` (fitted));
    base `WillowPawn` returns `0.0` / no-op.
  - `WillowPlayerController.NotifyInstinctSkillAction(ISA_KilledEnemy)` activates and refreshes Kill skills from
    `GlobalsDefinition.KillSkillDurationsPerPlayers` scaled by `KillSkillDurationMultiplier` (`UNVERIFIED` (fitted))
    and calls script `UpdateKillSkills(true/false)`.
  - `WillowPlayerStats.IncrementPlayerSecondWindStat` increments badass-rank / player Second Wind stats;
    `DisplaySecondWind`, `DisplayGenericRevive`, `SetInstanceDataOwnerVisibility`, and `UpdateInjuredOverrideAnimNode`
    are pure HUD/render/animation presentation hooks.

### Hub rulings (approved 2026-12-04)

1. **Ruling 1 (Second Wind presentation stand-ins under `2026-12-04-05`):** approve explicit headless Off presentation
   stand-ins (logged as harness inputs, `Reference` unchanged, `UNVERIFIED`) for `WillowHUDGFxMovie.DisplaySecondWind`,
   `WillowHUDGFxMovie.DisplayGenericRevive`, `WillowPawn.SetInstanceDataOwnerVisibility`,
   `WillowPlayerPawn.UpdateInjuredOverrideAnimNode`, and the authority revive-threshold dialog trigger inside
   `WillowPlayerPawn.SetRevivePct` (committing `PRI.RevivePct` when headless presentation is enabled or no dialog
   crossing occurs, and refusing write-free with typed `NotPorted` before writing `PRI.RevivePct` on a dialog-triggering
   crossing when headless presentation is disabled); keep `LocalPlayer.ClearPostProcessSettingsOverride` as typed
   `NotRead` when a `LocalPlayer` is present.
2. **Ruling 2 (Second Wind and mission-reward telemetry stand-ins under `2026-12-04-05`):** approve explicit headless
   Off telemetry stand-ins (logged as harness inputs, `Reference` unchanged, `UNVERIFIED`) for
   `WillowPlayerStats.IncrementPlayerSecondWindStat` and the `WillowLeviathanService` item-spawned telemetry call in
   `MissionDefinition.GetItemRewardsForPlayer`, keeping all gameplay-state natives strict.

### Verification

- Docs-only change; no production code touched. Every rule stays `UNVERIFIED` in the running game until checked with
  `bl-sdk`.
- Checked with `git diff --check origin/main..HEAD`, `python -I -S tools/leak_gate.py --range origin/main..HEAD`,
  `python tools/decisions_index.py --check --baseline origin/main` (passing under final decision number `-29`), and
  zero-CR / clean-room / line-length checks.
- **Review r1 (#851):** Rebased onto `origin/main` (`75ea2cdda`, refreshing `GATES.md`, `LOW-5`); settled Rulings 1 and
  2 directly in `NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md` §4.2 and stated outright that
  `LocalPlayer.ClearPostProcessSettingsOverride` stays typed `NotRead` whenever a `LocalPlayer` is present (`HIGH-1`,
  `MED-2`); updated Verification above for final `-29` (`MED-3`); polished clean-room phrasing (`LOW-4`); stated
  explicitly in §2.5 that `ShouldGrantAlternateReward` returns `false` when `InitialObjectiveSet` is `None` (`LOW-6`);
  and picked one clear `UNVERIFIED` Off rule for `bMissionWeapon` Case C matching §2.3 (`LOW-7`).
- **Review r2 (#851):** Fixed `WillowPlayerPawn.SetRevivePct` in §4.1/§4.2/§4.3 to refuse write-free with typed
  `NotPorted` before writing `PRI.RevivePct` on an authority dialog-triggering crossing with headless presentation
  disabled, plus a test asserting the previous value survives; restored all existing `SetActiveMission` guards
  (authority, record, status, `bHeardKickoff`, early-exit gate) in §4.1 item 2 before the `bPlotCritical` overwrite
  rule, plus an already-heard plot-mission test; fixed `ShouldGrantAlternateReward` in §4.1/§4.3 to return `false` for
  missing `InitialObjectiveSet` before chain validation, compare against `TranslateObjectiveCount(ObjectiveCount)`, and
  added a bitmask test distinguishing raw count from popcount; rewrote `NotifyInstinctSkillAction` (§3.2.3) as
  behavioral prose organized by observable cases (no Kill skill, first activation, refresh) without assignment pseudocode;
  and updated `NATIVE_COMBAT_GROUNDWORK.md` §4.3 and its open-items line to cross-link §2.3 and call out Case C's direct
  firing-mode match.
