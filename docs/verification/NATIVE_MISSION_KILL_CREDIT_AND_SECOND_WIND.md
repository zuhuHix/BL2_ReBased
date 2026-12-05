# Native mission kill-credit, `ow-mission` `NotRead` closures, and FFYL Second Wind exit (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon). Read from the installed `Borderlands2.exe` with Ghidra 12.1.4 (read-only
queries under `tools/ghidra/`, raw output kept under ignored `local/analysis/`) and from the cooked packages via
`research/script_disasm.py` and `tools/ghidra/class_layout.py`, written in our own words with no decompiler output,
pseudo-code, addresses, byte displacements, storage widths, or listing structure reproduced.

**Every rule in this document is `UNVERIFIED` in the running game** (no live `bl-sdk` session was run). Every field
identity that relies on a fit where `class_layout.py` stopped or lagged is explicitly labeled `UNVERIFIED` (fitted).

## 1. Summary and `crates/ow-mission` audit

This pass closes the remaining Phase 4 mission kill-credit, mission-tracker/reward `NotRead`, and Fight For Your Life
(FFYL) Second Wind exit native gaps for the Sanctuary and Maya vertical slice.

### 1.1 Newly read rules and closures

| Native / Routine | Area | Summary of rule (read from bytecode and native analysis) | Status | Confidence |
|---|---|---|---|---|
| `MissionTracker.NotifyPawnDied` (kill-stat multimap and `KillRestrictions`) | Mission kill-credit | Registers and unregisters non-`None` `StatId` objectives on active sets (including `MissionObjectiveSetBranchingDefinition` branch sets); filters by `DamageCauserType`, element `DamageType`, crit flags, `HitRegionName`, and `bMissionWeapon` via `MissionWeaponBalanceDefinition.MissionObjective`. | UNVERIFIED | high |
| `MissionTracker.CanStartMission` and `SetMissionStatus` (`Complete` + `bRepeatable`) | `ow-mission` `tracker.rs` | Allows starting a `Complete` mission when `bRepeatable` is true (with dependencies met and not blocked); transitioning a `Complete` repeatable mission to `Active` resets its active sets and progress before activation. | UNVERIFIED | high |
| `MissionTracker.SetActiveMission` (plot-critical kickoff overwrite) | `ow-mission` `tracker.rs` | When recording `PendingMissionKickoff`, a `bPlotCritical` mission unconditionally overwrites any existing pending kickoff record; a non-plot-critical mission only writes when the slot is empty. | UNVERIFIED | high |
| `MissionTracker.GetObjectivesProgress` (`bAllOrNothing` reset flag) | `ow-mission` `bridge.rs` | With the reset flag true, walks the mission's active objectives and zeroes the output slot for each `bAllOrNothing` objective where `IsMissionObjectiveComplete` is false. | UNVERIFIED | high |
| `MissionObjectiveDefinition.TranslateObjectiveCount` and `ShouldGrantAlternateReward` | `ow-mission` rewards | `TranslateObjectiveCount` returns the popcount of its integer argument when `bRememberItemsWithinObjective` is set, else the argument unchanged; `ShouldGrantAlternateReward` compares each final-set objective's progress against `TranslateObjectiveCount(ObjectiveCount)`. | UNVERIFIED | high |
| `MissionDefinition.GetCurrencyReward` / `GetOptionalCreditReward` / `GetItemRewardsForPlayer` | `ow-mission` rewards | Confirms optional-objective currency accumulation and first-match optional credit reward; identifies `GetItemRewardsForPlayer`'s third level-like value as the playthrough-adjusted max level cap (50 on playthroughs 0 and 1) and its post-generation call as `WillowLeviathanService` item-spawned telemetry (source 3). | UNVERIFIED | high |
| `Actor.SetCanTarget` | Second Wind exit | Shared across `Actor`, `Pawn`, `WillowPawn`, `WillowPlayerPawn`, and `WillowAIPawn`: writes `Actor.bCanTarget`, no other side effects. | UNVERIFIED | high |
| `WillowPawn.SetRevivePct` / `GetRevivePct` | Second Wind exit | Base `WillowPawn` returns 0.0 / no-op; `WillowPlayerPawn` reads and writes `WillowPlayerReplicationInfo.RevivePct` and triggers an authority revive-threshold dialog event on upward crossing; `WillowAIPawn` reads and writes its `RevivePct` field (fitted, `UNVERIFIED`). | UNVERIFIED | high (player), medium (AI fit) |
| `WillowPlayerController.NotifyInstinctSkillAction` | Kill-skill trigger on kill | On `ISA_KilledEnemy` (2), checks whether `PlayerSkillTree` has any Kill-type skill; refreshes `KillSkillTimeRemaining` from `KillSkillDurationsPerPlayers` scaled by `KillSkillDurationMultiplier` (fitted, `UNVERIFIED`), invokes script `UpdateKillSkills`, and marks `bNetDirty`. | UNVERIFIED | high (flow), medium (field fits) |
| `WillowPlayerStats.IncrementPlayerSecondWindStat` | Second Wind telemetry | Maps `WillowDmgSource_StatusEffect` element or the shared `DamageCauserType` classifier to a player stat name and calls `IncrementIntStat` (with signed-overflow clamp and challenge/achievement hooks). | UNVERIFIED | high |
| `WillowHUDGFxMovie.DisplaySecondWind` / `DisplayGenericRevive`, `WillowPawn.SetInstanceDataOwnerVisibility`, `WillowPlayerPawn.UpdateInjuredOverrideAnimNode` | Second Wind presentation | Pure Flash/GFx HUD, render-visibility, and animation-node hooks; no gameplay state writes. | UNVERIFIED | high |

### 1.2 Audit of remaining `NotRead` / `NotPorted` boundaries in `crates/ow-mission/src/`

Auditing every production `NotYet` site across `crates/ow-mission/src/` separates what this pass closes from
already-tracked out-of-scope boundaries:

- **Closed by this pass (ready for an implementer lane):**
  - `tracker.rs` (`CanStartMission` of a `Complete` mission with `bRepeatable`): section 2.4.1.
  - `tracker.rs` (plot-critical mission overwriting a pending kickoff record): section 2.4.2.
  - `bridge.rs` (`GetObjectivesProgress` with reset flag on an incomplete `bAllOrNothing` objective): section 2.4.3.
  - `bridge.rs` (`GetCurrencyReward` optional-objective accumulation rule confirmed; `GetOptionalCreditReward`
    first-match rule confirmed; `ShouldGrantAlternateReward` and `GetItemRewardsForPlayer` open items closed):
    section 2.5.
- **Unchanged non-mission-loop or data-decoding boundaries in `crates/ow-mission/src/`:**
  - `bridge.rs`: `MissionCreditRewardFormula` package attribute values (data decoding, not native code);
    `GetExperienceReward` optional-objective XP porting (`NotPorted`); `BehaviorBase.RunBehaviors` outside level-up
    (`NotPorted`); `GetBehaviorContext` with `InstancedDataContextName` (`NotPorted`); map-load actor bootstrap
    (`WorldInfo`, `GRI`, `MissionTracker`, local controller, `PRI`, possessed `Pawn`, director/waypoint actors);
    `set_player_health` (`NotPorted` C++ hand-built pool).
  - `mission_list.rs`: second list build, unloaded mission dependencies/chains/expansions, equal-key sort ties, and
    reorder-pass edge (`NotRead`s in list builder).
  - `balance_refresh.rs` and `side_missions.rs`: strict controller subclass overrides and negative playthrough index.
  - `interactive.rs`: golden-key count, non-pawn `IUsable` cost queries, missing `PRI` in `PayForUsedObject`, and
    `WillowInteractiveObject.IsComponentUsable`.
  - `vendors.rs`: `WillowVendingMachine.GenerateInventory`, player sell price, and shop reset countdown.
  - `slice.rs`: dummy provider re-entry/lost-lend guards, health pool creation, and direct-damage fallback vs stock
    `TakeDamage` chain.

---

## 2. Part 1: Mission kill-credit, `ow-mission` `NotRead` gaps, and rewards

### 2.1 End-to-end AI kill credit and Second Wind call order (from script and native analysis)

When Maya kills an AI enemy (`WillowAIPawn`) while standing or while in Fight For Your Life (`injured`), the death
chain runs in this order (extending [NATIVE_DAMAGE_DEATH.md](NATIVE_DAMAGE_DEATH.md) section 9 and
[NATIVE_COMBAT_GROUNDWORK.md](NATIVE_COMBAT_GROUNDWORK.md) section 4):

1. **`WillowPawn.HandleHealthDepleted`** calls native **`MissionTracker.NotifyPawnDied`** before engine death
   teardown, passing the dead pawn, instigating controller, damage source class, pipeline damage type definition,
   damage causer, `bWasLastDamageACriticalHit`, and hit info.
2. **`WillowAIPawn.Died`** checks whether `Killer` has a `Pawn` in an active duel or not, invokes
   **`KilledEnemy(Self)`**
   on the killer's `Pawn` (and on a minion's `PlayerMaster.Pawn` when `PlayerMaster` is in an eligible state, after
   `WillowAIDefinition.OnRevivedPlayerMaster`), dismounts, calls `DropCombatPerch`, removes injured den stats, cleans
   the spawn family, and chains to `WillowPawn.Died`.
3. **`WillowGameInfo.Killed`** (called from `Pawn.Died`) resolves the credited `WillowPlayerController` (direct
   `Killer`, or the killing `WillowAIPawn`'s `PlayerMaster`, or its `ThoughtlockMaster`), computes and awards combat
   XP via `WillowExperiencePipeline.CalculateExperiencePointsForKill` and `AwardCombatExperience` (or awards to all
   players with no single killer when `AIClass.bAwardKillsToAllPlayers` is set), triggers champion/minion dialog
   events, calls **`WillowPlayerController.NotifyInstinctSkillAction(ISA_KilledEnemy)`** (byte value 2), dispatches
   `SkillEffectManager.NotifySkillEvent` for both killer and killed roles using `IsEnemy` / `IsFriendly` / `IsNeutral`,
   and chains to `Engine.GameInfo.Killed`.
4. **Objective completion to reward payout:** whenever `MissionTracker.UpdateObjective` completes an objective set
   and advances the mission to `ReadyToTurnIn` or `Complete` via `SetMissionStatus`, local controllers receive script
   `WillowPlayerController.UpdateMissionStatus`. On transition from `ReadyToTurnIn` or `RequiredObjectivesComplete` to
   `Complete`, `UpdateMissionStatus` calls `MissionDefinition.ShouldGrantAlternateReward(ObjectivesProgress)` and
   `ServerGrantMissionRewards(Mission, bGrantAltReward)`, paying currency (`GetCurrencyReward`, plus
   `GetOptionalCreditReward` when the primary currency is not credits), then XP (`GetExperienceReward` into `ExpEarn`),
   then item rewards (`GetItemRewardsForPlayer` into `ClientSpawnMissionRewardUI`).

### 2.2 `MissionTracker` kill-stat multimap registration and `NotifyPawnDied`

Closes the open item in [NATIVE_COMBAT_GROUNDWORK.md](NATIVE_COMBAT_GROUNDWORK.md) section 4 ("how the stat-name to
objectives map is filled").

- **Data structure:** `MissionTracker` maintains a multimap keyed by `FName` (`MissionObjectiveDefinition.StatId`) to
  sets of `MissionObjectiveDefinition` pointers (duplicate `(StatId, Objective)` pairs are ignored on insert; remove
  deletes all matching `(StatId, Objective)` entries).
- **Registration helper (set activation):** given a `MissionObjectiveSetDefinition`, walks its `ObjectiveDefinitions`
  array in order and inserts `(Objective.StatId, Objective)` into the multimap whenever `StatId` is not `None`. If
  the set is a `MissionObjectiveSetBranchingDefinition`, it also walks its branch objectives array and registers each
  entry whose `StatId` is not `None`.
- **Unregistration helper (set deactivation):** mirrors registration symmetrically over `ObjectiveDefinitions` and
  (for `MissionObjectiveSetBranchingDefinition`) its branch objectives array, removing each `(StatId, Objective)`
  entry when `StatId` is not `None`.
- **Lifecycle hooks:**
  - Setting a mission's active primary objective set first unregisters the previous active primary set (if non-`None`),
    clears the active sub-objective set list, registers every sub-objective set of a collection set (up to 4 entries),
    and registers the new primary set.
  - Advancing a sub-objective set unregisters the old sub-set and registers its `NextSet`.
  - Transitioning a mission to `Complete` (4) or `Failed` (5) unregisters the active primary set.
  - Transitioning a `Complete` repeatable mission back to `Active` (1) clears the active primary set via the same
    helper (unregistering first) before activating `InitialObjectiveSet`.
- **Lookup inside `NotifyPawnDied`:** after `NotifyActorDied` and the dead pawn's own
  `MissionObjectiveToUpdateOnDeath` check (which pre-checks `CanUpdateObjective`), if the dead pawn has a `Controller`
  whose `CharacterClass` is a `WillowCharacterClassDefinition`, `NotifyPawnDied` queries the multimap for
  `CharacterClass.KilledStatID` (skipped if `None`), snapshots the matching objectives into a temporary list, and for
  each non-`None` objective checks `KillRestrictions` (if `bUseKillRestrictions` is set) and enqueues an objective
  update with bit 0. It then repeats the same lookup and enqueue pass for `Pawn.Allegiance.AllegianceKilledStat` when
  the pawn has an `Allegiance` with a non-`None` stat name. Unlike `MissionObjectiveToUpdateOnDeath`, the stat-keyed
  passes do not pre-check `CanUpdateObjective`; the queued update itself ignores non-updatable objectives.

### 2.3 Exact `KillRestrictions` filter: `DamageCauserType` and `bMissionWeapon`

Closes the remaining open items in [NATIVE_COMBAT_GROUNDWORK.md](NATIVE_COMBAT_GROUNDWORK.md) section 4.3.

When `MissionObjectiveDefinition.KillRestrictions.bUseKillRestrictions` is true, all five clauses must hold (any
failure rejects the kill immediately):

1. **`DamageCauserType` (`WillowPlayerStats.EDamageCauserType`, byte):** skipped if `DAMAGE_CAUSER_TYPE_Unknown` (0).
   Otherwise, the shared damage-causer classifier (also called by `IncrementPlayerSecondWindStat`, section 3.2.4)
   computes a byte from `(DamageTypeClass, DamageCauser)` and compares it for equality:
   - Unwrap the `DamageCauser` handle to an actor (resolving an actor reference or interface-to-actor getter).
   - If the actor is not a projectile and is a `WillowDamageArea` with a non-`None` `Owner`: if that owner is a
     projectile, replace the candidate actor with the owner; otherwise if the owner is a vehicle, record
     `DAMAGE_CAUSER_TYPE_VehicleWeapon` (9).
   - If the candidate actor is a **projectile** (virtual check) and has a non-`None` `Instigator`:
     - If the instigator is a vehicle: `DAMAGE_CAUSER_TYPE_VehicleWeapon` (9).
     - Else if the actor is a `WillowProjectile` with a non-`None` `Definition` (`ProjectileDefinition`), switch on
       `Definition.ProjectileType` (`EProjectileType`):
       - `PROJECTILE_TYPE_Unknown` (0): cast `GearLikenessActor` (or, if `None`, `Owner`) to `WillowWeapon` and map
         its `DefinitionData.WeaponTypeDefinition.WeaponType` (`EWeaponType`) via the weapon-type table below.
       - `PROJECTILE_TYPE_Frag_Grenade` (1): `DAMAGE_CAUSER_TYPE_Frag_Grenade` (6).
       - `PROJECTILE_TYPE_Protean_Grenade` (2): `DAMAGE_CAUSER_TYPE_Protean_Grenade` (7).
       - `PROJECTILE_TYPE_Rocket` (3): `DAMAGE_CAUSER_TYPE_Launcher` (12).
   - Else (not a projectile):
     - If the actor is a `WillowWeapon`:
       - If it is a `WillowVehicleWeapon`: `DAMAGE_CAUSER_TYPE_VehicleWeapon` (9).
       - Else if it is a `WillowTurretWeapon`: `DAMAGE_CAUSER_TYPE_Turret` (11).
       - Else: map its `DefinitionData.WeaponTypeDefinition.WeaponType` via the weapon-type table below.
     - Else if the actor is a vehicle: `DAMAGE_CAUSER_TYPE_Vehicle` (8).
   - **Overrides applied after the actor classification:**
     - If `DamageTypeClass` is `WillowDmgSource_Melee` (or any subclass): overrides the result to
       `DAMAGE_CAUSER_TYPE_Melee` (10).
     - If the candidate actor is a `WillowAIPawn` whose `PlayerMaster` is non-`None`: overrides the result to
       `DAMAGE_CAUSER_TYPE_Turret` (11) (minion kills count as turret/companion causer type).
   - **Weapon-type table (`WillowWeaponTypes.EWeaponType` to `EDamageCauserType`):**
     - `WT_Pistol` (0) maps to `DAMAGE_CAUSER_TYPE_Pistol` (1).
     - `WT_Shotgun` (1) maps to `DAMAGE_CAUSER_TYPE_Shotgun` (2).
     - `WT_SMG` (2) maps to `DAMAGE_CAUSER_TYPE_SMG` (5).
     - `WT_SniperRifle` (3) maps to `DAMAGE_CAUSER_TYPE_SniperRifle` (4).
     - `WT_AssaultRifle` (4) maps to `DAMAGE_CAUSER_TYPE_AssaultRifle` (3).
     - `WT_RocketLauncher` (5) maps to `DAMAGE_CAUSER_TYPE_Launcher` (12).
     - Any missing definition or other byte maps to `DAMAGE_CAUSER_TYPE_Unknown` (0).
     Notice that `WT_SMG` (2) and `WT_AssaultRifle` (4) swap numerical positions relative to `EDamageCauserType`
     (AssaultRifle is 3, SMG is 5).
2. **`DamageType` (`WillowDamageTypeDefinition.EDamageType`, byte):** skipped if 0. Otherwise casts the pipeline
   `DamageTypeDefinition` to `WillowDamageTypeDefinition` (treating `None` or non-matching class as byte 0) and
   requires its `DamageType` byte to match `KillRestrictions.DamageType`.
3. **Critical flags:** if `bCriticalHit` is set, requires `bKilledByCritical` true; if `bNotCriticalHit` is set,
   requires `bKilledByCritical` false.
4. **`HitRegionName` and `bNotHitRegion`:** skipped if `HitRegionName` is `None`. Otherwise queries the dead pawn's
   hit-region interface with `(InstigatedBy, HitInfo)`. When `bNotHitRegion` is false, requires a non-`None` region
   whose name equals `HitRegionName`. When `bNotHitRegion` is true, rejects if a non-`None` region is found with that
   name and accepts otherwise (including when no hit region is found).
5. **`bMissionWeapon`:** skipped if false. Otherwise resolves the weapon that caused the kill in three cases:
   - **Case A (`DamageCauser` is a `WillowWeapon`):** takes that weapon directly.
   - **Case B (`DamageCauser` is a `WillowProjectile`):** requires a non-`None` `Instigator` pawn; checks the pawn's
     primary equipped weapon (`Weapon`) and, if its firing-mode projectile definition does not match
     `WillowProjectile.Definition`, checks the pawn's off-hand equipped weapon (`OffHandWeapon` / secondary weapon
     slot, `UNVERIFIED` (fitted)) for a matching projectile definition.
   - **Case C (`DamageCauser` is a `BehaviorBase`):** requires the behavior's `Outer` to be a `FiringModeDefinition`
     and `InstigatedBy` to have a non-`None` `Pawn`; checks whether either the pawn's primary or secondary equipped
     `WillowWeapon` returns that exact `FiringModeDefinition` from its firing-mode getter. If so, returns true
     immediately (note: Case C returns true as soon as the firing mode matches an equipped weapon, without the balance
     check below; confirm in game).
   - **Balance-definition check (Cases A and B):** casts the resolved `WillowWeapon`'s balance definition to
     `MissionWeaponBalanceDefinition` and returns true if and only if its `MissionObjective` pointer equals the
     candidate `MissionObjectiveDefinition`.
   - **`MissionTracker.IsValidMissionWeapon(WeaponBalance)`** (separate native, already noted in
     [NATIVE_INVENTORY_EQUIP.md](NATIVE_INVENTORY_EQUIP.md)): simply tests whether `WeaponBalance` appears in
     `MissionTracker.ActiveMissionWeapons`.

### 2.4 `ow-mission` `NotRead` closures (`tracker.rs` and `bridge.rs`)

#### 2.4.1 `MissionTracker.CanStartMission(Mission)` and repeatable mission restart (`tracker.rs`)

- **`CanStartMission(Mission)`** returns true when `Mission` is non-`None` and all three hold:
  1. The mission's current status (treating no record as `NotStarted` 0) is **`NotStarted` (0)**, **`Failed` (5)**,
     or **`Complete` (4) with `Mission.bRepeatable` true**.
  2. `MissionDependenciesMet(Mission)` is true.
  3. `IsMissionBlocked(Mission)` is false.
  Otherwise it returns false.
- **`SetMissionStatus(Mission, Active)` on a `Complete` repeatable mission:** `SetMissionStatus` applies the same
  source-status gate: transitioning to `Active` (1) accepts `NotStarted` (0), `Failed` (5), or `Complete` (4) when
  `Mission.bRepeatable` is true (and also bypasses the "active set already assigned" early exit when `bRepeatable` is
  true). When transitioning from `Complete` with `bRepeatable` true, before writing status `Active`, it first clears
  the mission's active primary and sub-objective sets (unregistering any stat listeners) and clears its progress array
  and active-set pointer, then proceeds with the normal `Active` transition (allocating fresh zeroed progress, locking
  game stage, notifying controllers, starting timers/weapons, activating `InitialObjectiveSet`, calling
  `SetActiveMission`, and applying blockers).

#### 2.4.2 `MissionTracker.SetActiveMission` pending kickoff overwrite (`tracker.rs`)

When `SetActiveMission(Mission, bFromActivation, ActivatingPlayer)` is called on authority (`Role == ROLE_Authority`)
with a non-`None` `Mission` (and does not exit early on the non-plot-critical / non-activation player-level gate):

- It looks up the mission's tracker record. If the record exists, `bHeardKickoff` is false, and the mission's status
  is neither `NotStarted` (0) nor `Failed` (5):
  - If **`Mission.bPlotCritical` is true**, **or** `PendingMissionKickoff.Mission` is currently `None`: it writes
    `Mission`, `ActivatingPlayer`, and `bFromActivation` into `PendingMissionKickoff`'s `Mission`,
    `PlayerThatAcceptedMission`, and `bFromActivation` fields.
  - If `Mission.bPlotCritical` is false and `PendingMissionKickoff.Mission` is already non-`None`: it leaves
    `PendingMissionKickoff` unchanged.
- Thus a plot-critical mission **always overwrites** an existing pending kickoff record, whereas a side mission only
  fills an empty pending kickoff slot.

#### 2.4.3 `MissionTracker.GetObjectivesProgress` on `bAllOrNothing` (`bridge.rs`)

Resolves the open item in [NATIVE_SLICE_OFF_STOPS.md](NATIVE_SLICE_OFF_STOPS.md) ("a routine of the objective, read as
is not complete, not proven"):

- `GetObjectivesProgress(Mission, out ObjectivesProgress, bResetIncompleteAllOrNothingObjectives)`:
  1. Looks up `Mission`'s record. If missing, leaves `ObjectivesProgress` untouched and returns.
  2. Copies the record's `ObjectivesProgress` array into the out array. If the reset flag is false, returns.
  3. When the reset flag is true, collects the mission's current active objectives (via the same helper as
     `GetCurrentObjectives` with `bIncludeCompleted` false, walking the active primary set and active sub-sets).
  4. For each collected objective whose `bAllOrNothing` flag is set: calls **`IsMissionObjectiveComplete(Objective)`**.
     If it returns false, locates `Objective` in `Mission.ObjectiveDefs`; if found at a valid index within
     `ObjectivesProgress`, writes 0 to `ObjectivesProgress[index]`.

### 2.5 Mission reward closures (`ShouldGrantAlternateReward`, currency, and item rewards)

Resolves the open items in [NATIVE_MISSION_SCRIPT_BRIDGE.md](NATIVE_MISSION_SCRIPT_BRIDGE.md):

- **`MissionObjectiveDefinition.TranslateObjectiveCount(Count)`:** a virtual on `MissionObjectiveDefinition`. When
  `bRememberItemsWithinObjective` is true, returns the number of 1-bits (popcount) in the unsigned 32-bit value of
  `Count`; otherwise returns `Count` unchanged.
- **`MissionTracker.IsMissionObjectiveComplete(Objective)`:** returns false if `Objective` is `None`, its outer
  `MissionDefinition` has no tracker record, or the mission's status is `NotStarted` (0) or `Failed` (5). For statuses
  `Active` (1), `RequiredObjectivesComplete` (2), `ReadyToTurnIn` (3), or `Complete` (4), looks up `Objective`'s index
  in `Mission.ObjectiveDefs`; if valid and within the record's progress array, takes `progress = ObjectivesProgress[i]`
  (or `TranslateObjectiveCount(progress)` when `bRememberItemsWithinObjective` is set) and returns true iff that value
  equals `Objective.ObjectiveCount`.
- **`MissionDefinition.ShouldGrantAlternateReward(ObjectivesProgress)`:** if `InitialObjectiveSet` is `None`, returns
  `false` immediately; otherwise follows `InitialObjectiveSet` through `NextSet` links to the final set in the chain,
  then walks that final set's `ObjectiveDefinitions` in order. For each objective, looks up its index in
  `ObjectiveDefs`; if missing or past the end of `ObjectivesProgress`, returns false. Otherwise computes
  `required = Objective.TranslateObjectiveCount(Objective.ObjectiveCount)` (using the sign-extended byte
  `ObjectiveCount`) and returns true as soon as `ObjectivesProgress[index] < required`. If every objective in the final
  set meets or exceeds `required`, returns false. (Note: when `bRememberItemsWithinObjective` is false, `required` is
  simply `ObjectiveCount`; when `bRememberItemsWithinObjective` is true, passing `ObjectiveCount` into
  `TranslateObjectiveCount` computes popcount of `ObjectiveCount` rather than popcount of `ObjectivesProgress[index]`,
  a native quirk that should be confirmed against a real-game bitmask mission if ever encountered.)
- **`MissionDefinition.GetCurrencyReward(PC, bAlt)` and `GetOptionalCreditReward(PC)`:** confirms
  [NATIVE_MISSION_SCRIPT_BRIDGE.md](NATIVE_MISSION_SCRIPT_BRIDGE.md)'s read:
  - `GetCurrencyReward` evaluates the primary reward (`Reward` or `AlternativeReward`): for credits (type 0), evaluates
    `GlobalsDefinition.MissionCreditRewardFormula` times `CreditRewardMultiplier` and truncates to int; for other
    currencies, evaluates `OtherCurrencyReward` and truncates to int. If `ObjectiveDefs` is non-empty, requires the
    first local player controller to have a non-`None` `MissionTracker` (else returns 0 for the whole call), then adds
    every non-`None` optional (`bObjectiveIsOptional`), complete (`IsMissionObjectiveComplete`) objective whose
    `OptionalCurrencyRewardType` equals the primary reward's currency type, truncating each term before adding.
  - `GetOptionalCreditReward` requires the same first-local-player `MissionTracker` guard (else 0), walks
    `ObjectiveDefs` in order, and returns immediately with the truncated credit reward for the **first** non-`None`
    optional, complete objective whose `OptionalCurrencyRewardType` is credits (0), or 0 if none matches.
  - The package values of `MissionCreditRewardFormula`'s referenced attributes remain a package-data lookup, not an
    unread native rule.
- **`MissionDefinition.GetItemRewardsForPlayer(PC, out MissionReward)`:** closes the two open items in
  [NATIVE_MISSION_SCRIPT_BRIDGE.md](NATIVE_MISSION_SCRIPT_BRIDGE.md):
  1. **The third level-like value** passed to both `RewardItems` balance generation and `RewardItemPools` rolling is a
     max-game-stage cap helper: if there is no engine/world, no first local player controller, or that player's current
     playthrough index is not 2 (UVHM), it returns **50**. On playthrough index 2, if the first local player's
     `WillowPlayerController` is present, it queries `GetMaxExpLevel()` (50 plus active DLC level-cap upgrades, clamped
     to the configured min/max cap); if `GetMaxExpLevel()` equals the full base-plus-DLC cap, it adds the player's
     overpower level clamped to `[0, max_overpower]`. So for the Sanctuary slice (playthrough 0) this cap is always
     **50**.
  2. **The post-generation call** per rewarded item (after copying weapon or item definition data into the first two
     slots of `MissionReward` and recording the mission's balanced-actor identifier on the temporary actor) is
     `WillowLeviathanService` item-spawned telemetry (`RecordItemSpawnedEventForPlayer` with source byte 3 for mission
     reward), NOT gameplay ownership registration. It modifies no gameplay object state before the temporary item
     actor is destroyed.

---

## 3. Part 2: FFYL Second Wind, `Injured` state exit, and kill-skill trigger

### 3.1 Complete Second Wind script and native flow (Maya kill while in `injured`)

Disassembling `WillowAIPawn.Died`, `WillowPlayerPawn.injured.*`, `WillowPawn.injured.*`,
`WillowPawn.GoFromInjuredToHealthy`, `WillowPlayerPawn.ClearPlayerInjuredState`,
`WillowPlayerController.ClearInjuredState`, and `AttributeEffect.RemoveAttributeEffects` shows the complete end-to-end
exit sequence when Maya gets a kill in Fight For Your Life:

1. **Controller state invariant:** `WillowPlayerController` remains in **`PlayerWalking`** throughout Fight For Your
   Life and Second Wind (it does not enter a separate injured controller state; `UpdateInputContext()` switches input
   bindings based on the pawn's injured flags). Only the pawn (`WillowPlayerPawn`) enters state `'injured'` and leaves
   it via `GotoState('None')` during Second Wind.
2. **Kill frame (`WillowAIPawn.Died` into `WillowPlayerPawn.injured.KilledEnemy`):**
   - `WillowPlayerPawn.injured.KilledEnemy(aTargetPawn)` returns early if Maya has an active duel and
     `bCausePlayerDeath` is false; otherwise calls `WillowPawn.injured.KilledEnemy(aTargetPawn)`.
   - `WillowPawn.injured.KilledEnemy` returns early if `bCausePlayerDeath` is true. Otherwise, in order:
     a. Calls native **`SetSecondWindReason(1)`** (`ESecondWindReason.KilledEnemy`, read in
        [NATIVE_DOWN_TIMERS.md](NATIVE_DOWN_TIMERS.md)).
     b. Calls script `ClientOnRevived()`, which calls native **`WillowHUDGFxMovie.DisplaySecondWind()`** if the local
        HUD movie exists (and handles Buzzaxe action skill / previous weapon if holding a Buzzaxe).
     c. If `Reviver` is non-`None`, calls `ClientShowGenericRevive` on both player and reviver, which calls native
        **`WillowHUDGFxMovie.DisplayGenericRevive(...)`**.
     d. Runs `BehaviorBase.RunBehaviors(InjuredDef.KilledEnemyBehaviors, Self, Controller, aTargetPawn)`.
     e. Increments player Second Wind stats (`STAT_PLAYER_NUM_SECOND_WIND_FROM_KILLS`, plus champion and last-moment
        stats when applicable; `WillowPawn.HandleHealthDepleted` / kill stats path also calls native
        **`WillowPlayerStats.IncrementPlayerSecondWindStat`**).
     f. Hides `InjuredScreenFadePartSys` via `HideScreenParticle` and calls `ClientStartFade(0.0, 0.2)`.
3. **Recovery tick (`WillowPawn.injured.Tick` when `SecondWindReason != 0` and `!ShouldDelaySecondWind()`):**
   - Calls native `PassSecondWindReasonToLeviathan(WPC, SecondWindReason)` (telemetry,
     [NATIVE_DOWN_TIMERS.md](NATIVE_DOWN_TIMERS.md)).
   - Calls script **`GoFromInjuredToHealthy()`**:
     a. Restores `GroundSpeed` to class default; runs `GoToInjuredAndTargeted()` if `bTargetedBehaviorsRun` is false.
     b. Restores health if below `MaxHealth * InjuredDef.RejuvenatedHealthPctOfMax * RevivalHealthMultiplier` (or
        `MaxHealth * 0.25` fallback when controller/class/definition is missing), and restores shield via
        `ShieldArmor.SetCurrentValue` if valid and below `MaxValue * InjuredDef.RejuvenatedShieldPctOfMax`.
     c. Calls native **`Actor.SetCanTarget(true)`**.
     d. Calls script `SetInjuredState(0)` and `SetInjuredDeadState(0)`.
     e. Calls script **`WillowPlayerPawn.ClearPlayerInjuredState()`**:
        - On a local `WillowPlayerController`, calls script **`WillowPlayerController.ClearInjuredState(true)`**, which
          zeroes view roll via `SetRotation`, calls native `ClearPostProcessOverlayQueue(-1)` (read in
          [NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md](NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md)), calls native
          **`LocalPlayer.ClearPostProcessSettingsOverride()`**, hides the injured screen particle if present, and
          plays `InjuredDef.InjuredStopAkEvent` via native `PlayUIAkEvent`.
        - On authority, calls script `StatusEffectComp.SetEnabled(true)` (sets `bEnabled = true`).
     f. Calls **`GotoState('None')`**, which runs **`WillowPlayerPawn.injured.EndState`** and
        **`WillowPawn.injured.EndState`**:
        - `WillowPawn.injured.EndState`: clears `bIsInjured`, `bIsDead`, and `bIsInInjuredBonusTime`; calls native
          `ClearSecondWindReason()`; calls native **`SetRevivePct(-1.0)`**; calls native `SetDefaultStance()` (read in
          [NATIVE_MAYA9_AND_AFTER.md](NATIVE_MAYA9_AND_AFTER.md)); calls native `WPC.UpdateInputContext()` (read in
          [NATIVE_LOGIN_URL_CONFIG_INPUT.md](NATIVE_LOGIN_URL_CONFIG_INPUT.md)); if `InjuredDef.bForceCrouch`, calls
          script `ShouldCrouch(false)` (sets `bWantsToCrouch = false`); calls script `DestroyInjuredInteraction()`
          (destroys `InjuredInteractionProxy` if non-`None`); hides screen particle and calls `ClientStartFade`; if
          `SavedInjuredModifiers.Length > 0`, calls script **`AttributeEffect.RemoveAttributeEffects`** (which loops
          over `SavedInjuredModifiers`, calls native `AttributeDefinitionBase.RemoveAttributeModifier` on each
          non-`None`
          context, removing `HealthRegenerationDisabled` and any other injured modifiers, and empties the array); on
          non-client fires `SkillEffectManager.NotifySkillEvent(38, Controller, Controller)`.
        - `WillowPlayerPawn.injured.EndState`: terminates ragdoll if `bInjuredDeadHasRagdolled`, stops camera anim if
          `bInjuredIsCameraAnimPlaying`, calls script `EndInjuredCamera()` (`SetBehindView(false)` which calls native
          **`SetInstanceDataOwnerVisibility(false)`**, `SetCrosshairEnabled(true)`, and `UpdateInputContext()`), and
          zeroes `HitByVehicleTime`.
     g. Calls script `SetBaseEyeheight()` (restores `BaseEyeHeight` to class default when neither crouched nor
        injured).
   - After `GoFromInjuredToHealthy()` returns, `WillowPawn.injured.Tick` runs
     `BehaviorBase.RunBehaviors(InjuredDef.RecoveredBehaviors, Self, Controller)`, broadcasts `InjuredFeedbackMessage`
     if `PRI.InjuredRemainingPct` is still positive, fires `SkillEffectManager.NotifySkillEvent(30, Controller,
     Controller)` on non-client, and arms the 2-second damage floor via native **`EnableProtectionTimer()`** (read in
     [NATIVE_DOWN_TIMERS.md](NATIVE_DOWN_TIMERS.md)).

### 3.2 Newly read Second Wind and kill-tail natives

#### 3.2.1 `Actor.SetCanTarget(bool bCanTarget)`

- **Shared implementation:** one implementation shared by `Actor`, `Pawn`, `WillowPawn`, `WillowPlayerPawn`, and
  `WillowAIPawn`.
- **Does:** sets `Actor.bCanTarget` to the boolean argument. Touches no other field, sets no dirty flag, and makes no
  script or engine calls.

#### 3.2.2 `WillowPawn.SetRevivePct(float Pct)` and `GetRevivePct()`

Virtual pair on `WillowPawn`, overridden on `WillowPlayerPawn` and `WillowAIPawn`:

- **Base `WillowPawn`:** `GetRevivePct` returns `0.0`; `SetRevivePct` is a no-op.
- **`WillowPlayerPawn`:**
  - `GetRevivePct`: casts `PlayerReplicationInfo` to `WillowPlayerReplicationInfo`; returns its `RevivePct` float if
    valid, else `0.0`.
  - `SetRevivePct(Pct)`: casts `PlayerReplicationInfo` to `WillowPlayerReplicationInfo`; if `None`, does nothing.
    Otherwise, before writing `Pct` to `PRI.RevivePct`, checks the injured dialog-threshold helper: if a dialog event
    and threshold float are configured, the existing `PRI.RevivePct` is strictly less than the threshold, `Pct` is at
    or above the threshold, and this is authority with a valid dialog manager, it triggers that revive-progress dialog
    event with `(Reviver, Self)` (presentation/dialog only; never fires when `Pct` is `-1.0` on Second Wind exit or
    when `Pct` decreases). Then writes `Pct` to `PRI.RevivePct`.
- **`WillowAIPawn`:** `SetRevivePct(Pct)` writes `Pct` directly to `WillowAIPawn.RevivePct` (`UNVERIFIED` (fitted):
  `class_layout.py` did not resolve this field; matched by property type and the getter/setter pair); `GetRevivePct`
  returns that field.

#### 3.2.3 `WillowPlayerController.NotifyInstinctSkillAction(EInstinctSkillActions Action)`

Called by `WillowGameInfo.Killed` with `ISA_KilledEnemy` (2) whenever a player kills an enemy (including during a
Second Wind kill), driving Maya's Kill-skill activation (e.g. Wreck, Kinetic Reflection, Ward/Inertia, Sweet Release
allies, etc.):

- **Action filter:** only `ISA_KilledEnemy` (value 2) performs work; every other `EInstinctSkillActions` value returns
  immediately with no writes.
- **Reads:** `KillSkillTimeRemaining` (`UNVERIFIED` (fitted)), `DurationOfLastKillSkillActivation` (`UNVERIFIED`
  (fitted)), `KillSkillDurationMultiplier` (`UNVERIFIED` (fitted)), `PlayerSkillTree` (`UNVERIFIED` (fitted)),
  `WorldInfo.Game.EffectiveNumPlayers` (defaulting to `1` if `WorldInfo` or `WorldInfo.Game` is absent), and
  `GlobalsDefinition.KillSkillDurationsPerPlayers`.
- **Duration formula (when a Kill skill is present):** selects
  `GlobalsDefinition.KillSkillDurationsPerPlayers[EffectiveNumPlayers - 1]` (or `0.0` when `GlobalsDefinition` is
  absent or `EffectiveNumPlayers - 1` is outside the array) and multiplies it by `KillSkillDurationMultiplier`.
- **Observable cases when `Action` is `ISA_KilledEnemy` (2):**
  - **No Kill skill present:** when `PlayerSkillTree` is absent or its skill-type presence query reports no
    learned/active Kill-type skill (skill type 3), clears `KillSkillTimeRemaining` to `0.0`. If `KillSkillTimeRemaining`
    was strictly positive before this call, invokes script `WillowPlayerController.UpdateKillSkills(false)` (which
    deactivates every Kill-type skill and hides the kill-skill HUD display). Marks `Actor.bNetDirty` true.
  - **First activation (Kill skill present, not already running):** when at least one Kill-type skill is present and
    `KillSkillTimeRemaining` was zero or negative before this call, writes the computed duration to both
    `KillSkillTimeRemaining` and `DurationOfLastKillSkillActivation`, then invokes script
    `WillowPlayerController.UpdateKillSkills(true)` (which activates every learned Kill-type skill and returns whether
    any skill activated). If `UpdateKillSkills(true)` returns false, resets `KillSkillTimeRemaining` back to `0.0` and
    marks `Actor.bNetDirty` true before returning; otherwise marks `Actor.bNetDirty` true.
  - **Refresh (Kill skill present, already running):** when at least one Kill-type skill is present and
    `KillSkillTimeRemaining` was already strictly positive before this call, writes the computed duration to
    `KillSkillTimeRemaining` without overwriting `DurationOfLastKillSkillActivation` and without calling
    `UpdateKillSkills(true)` again, and marks `Actor.bNetDirty` true.

#### 3.2.4 `WillowPlayerStats.IncrementPlayerSecondWindStat(DamageTypeClass, DamageTypeDef, DamageCauser)`

- **Does:** selects a player/badass-rank Second Wind stat `FName` and calls `WillowPlayerStats.IncrementIntStat` with
  delta 1 (which clamps signed 32-bit overflow, increments the integer stat entry, and notifies challenge and
  achievement listeners):
  - If `DamageTypeClass` is `WillowDmgSource_StatusEffect`: casts `DamageTypeDef` to `WillowDamageTypeDefinition` and
    maps its `DamageType` byte (Incendiary 1, Shock 2, or Corrosive 4) to the elemental Second Wind stat name; other
    elements or missing definitions do nothing.
  - Otherwise: runs the shared `DamageCauserType` classifier (section 2.3) on `(DamageTypeClass, DamageCauser)`;
    maps values 1 through 7 and 12 through 16 to their per-weapon/grenade/launcher Second Wind stat names (values 0
    and 8 through 11 do nothing).
- **Gameplay impact:** player statistics, badass challenges, and achievements only; changes no health, shield, pawn
  state, or mission state.

#### 3.2.5 Presentation-only Second Wind natives

- **`WillowHUDGFxMovie.DisplaySecondWind()`:** invokes Flash timeline `p1.secondwind.gotoAndPlay`, writes the movie's
  Second Wind label string to `p1.secondwind.inner.text1.text` and `p1.secondwind.inner.text2.text`, and at most once
  per world timestamp calls script `PlayUISound('SecondWind')`. Changes no gameplay state.
- **`WillowHUDGFxMovie.DisplayGenericRevive(ReviveDef, OtherPRI, bIsOtherEventParticipant)`:** if `ReviveDef` is
  non-`None`, invokes `p1.dying1.gotoAndStop` and `p1.dying1.killRevive.gotoAndPlay`, formats the localized revive text
  with `OtherPRI.PlayerName` (choosing the primary or other-participant string on `ReviveDef`), and sets
  `p1.dying1.killRevive.inner.killReviveText.text` and `textAutoSize = "shrink"`. Changes no gameplay state.
- **`WillowPawn.SetInstanceDataOwnerVisibility(bool bVisible)`:** walks `InstanceDataState` entries; for each entry of
  component type 5 whose component is a `PrimitiveComponent` and does not have its owner-visibility ignore flag set,
  calls the component's `SetOwnerNoSee(!bVisible)` render virtual. Changes no gameplay state.
- **`WillowPlayerPawn.UpdateInjuredOverrideAnimNode()`:** if `Mesh` is non-`None`, queries the animation tree for
  nodes named `InjuredOverride` and switches their active child slot to entry 0 when `UseInjuredDefinitionOverride > 0`
  or entry 1 otherwise. Pure animation presentation; changes no gameplay state.
- **`LocalPlayer.ClearPostProcessSettingsOverride(optional float BlendOutTime)`:** native implementation was not
  resolved in this pass and stays typed `NotRead` whenever a `LocalPlayer` is present (Ruling 1, section 6); script
  calls it from `WillowPlayerController.ClearInjuredState` only when `Player` is a `LocalPlayer`.

---

## 4. Proposed `ParityMode::Off` contracts and synthetic test cases (`UNVERIFIED`)

In every proposed contract below, **`ParityMode::Reference` stays unchanged**, and every check that can refuse or
raise `VmError::Script` runs in a **write-free preflight** before any mutation is committed.

### 4.1 Gameplay-state natives (strict; no stand-ins)

1. **`MissionTracker.CanStartMission(Mission)` and repeatable `SetMissionStatus(..., Active)`:**
   - **Preflight:** tracker resident; `Mission` argument either `None` (returns `false`) or resident `MissionDefinition`
     declaring `bRepeatable` (bool), `Dependencies`, `ObjectiveDefs`, `InitialObjectiveSet`, else `VmError::Script`.
   - **Rule:** accept `Complete` (4) when `bRepeatable` is true in both `CanStartMission` and `SetMissionStatus(...,
     Active)`. On `SetMissionStatus(..., Active)` from `Complete` with `bRepeatable` true, dry-run clearing active sets
     and progress before committing the normal `Active` writes.
2. **`MissionTracker.SetActiveMission` pending kickoff overwrite:**
   - **Preflight:** tracker resident; `Mission` declaring `bPlotCritical` (bool), else `VmError::Script`.
   - **Rule:** apply the pending-kickoff rule **only after** all existing `SetActiveMission` guards from section 2.4.2
     and `origin/main` pass — authority (`Role == ROLE_Authority`), non-`None` `Mission`, the non-plot-critical /
     non-activation player-level early-exit gate, an existing tracker record for `Mission`, mission status neither
     `NotStarted` (0) nor `Failed` (5), and `bHeardKickoff` false. Only when all of those hold: write
     `PendingMissionKickoff` if `Mission.bPlotCritical` is true or `PendingMissionKickoff.Mission` is `None`, and leave
     it unchanged if `Mission.bPlotCritical` is false and a kickoff is already pending. If any guard fails (including a
     `bPlotCritical` mission with `bHeardKickoff` already true), leave `PendingMissionKickoff` untouched.
3. **`MissionTracker.GetObjectivesProgress` with reset flag:**
   - **Preflight:** tracker and `Mission` resident; `ObjectivesProgress` out-array writable via `check_out`; every
     active objective resident and declaring `bAllOrNothing`, `bRememberItemsWithinObjective`, and `ObjectiveCount`,
     else `VmError::Script` / `NotRead`.
   - **Rule:** evaluate `IsMissionObjectiveComplete` using `TranslateObjectiveCount` when
     `bRememberItemsWithinObjective` is true; zero each incomplete active `bAllOrNothing` objective's slot in the output
     array.
4. **`MissionObjectiveDefinition.TranslateObjectiveCount` and `ShouldGrantAlternateReward`:**
   - **Preflight:** receiver resident and `ObjectivesProgress` an array of ints, else `VmError::Script`. When
     `InitialObjectiveSet` is `None`, `ShouldGrantAlternateReward` returns `false` immediately **before** any `NextSet`
     chain validation; when `InitialObjectiveSet` is non-`None`, validate that the `InitialObjectiveSet` -> `NextSet`
     chain is resident and acyclic (refusing cyclic `NextSet` chains cleanly).
   - **Rule:** `TranslateObjectiveCount` returns popcount when `bRememberItemsWithinObjective` is true, else identity.
     `ShouldGrantAlternateReward` returns `false` immediately if `InitialObjectiveSet` is `None`; otherwise follows
     `NextSet` to the final set and returns true if any final-set objective's progress is strictly below
     `TranslateObjectiveCount(ObjectiveCount)` (returning false on missing `ObjectiveDefs` entry or index past array
     end).
5. **`MissionTracker.NotifyPawnDied` stat-keyed objectives and `KillRestrictions`:**
   - **Preflight:** dead pawn resident; if any matching objective has `bUseKillRestrictions` set, validate
     `KillRestrictions` struct fields before enqueueing.
   - **Rule:** maintain the `(StatId, Objective)` multimap across set activation/deactivation/completion; enqueue
     objectives matching `MissionObjectiveToUpdateOnDeath`, `CharacterClass.KilledStatID`, and
     `Allegiance.AllegianceKilledStat` after passing `KillRestrictions` (including `bMissionWeapon` Case C as read in
     section 2.3: when `DamageCauser` is a `BehaviorBase` whose `Outer` is a `FiringModeDefinition` and `InstigatedBy`
     has a non-`None` `Pawn`, match that exact `FiringModeDefinition` against the pawn's primary or secondary equipped
     `WillowWeapon` and return true immediately — `UNVERIFIED` in game).
6. **`Actor.SetCanTarget(bool)`:**
   - **Preflight:** receiver resident `Actor` declaring `bCanTarget` (bool); arg 0 bool; dry-run write via
     `Heap::check_write_in`, else `VmError::Script`.
   - **Commit:** write arg 0 to `bCanTarget`.
7. **`WillowPawn.SetRevivePct(float)` and `GetRevivePct()`:**
   - **Preflight:** receiver resident; arg 0 finite float (`SetRevivePct`); for `WillowPlayerPawn`, if `PRI` is a
     resident `WillowPlayerReplicationInfo`, declare `RevivePct` (float), dry-run write, and check whether an authority
     upward dialog-threshold crossing would trigger dialog (if so and headless presentation is disabled, refuse with
     typed `NotPorted` **before** writing `PRI.RevivePct`); for `WillowAIPawn`, declare `RevivePct` (float) and
     dry-run write.
   - **Commit:** base `WillowPawn` returns `0.0` / no-op; `WillowAIPawn` reads/writes `RevivePct`; `WillowPlayerPawn`
     reads/writes `PRI.RevivePct` (following Ruling 1 below on the authority upward dialog-threshold crossing branch).
8. **`WillowPlayerController.NotifyInstinctSkillAction(Action)`:**
   - **Preflight:** receiver resident `WillowPlayerController`; first argument a byte; declare `KillSkillTimeRemaining`,
     `DurationOfLastKillSkillActivation`, `KillSkillDurationMultiplier` (floats), `PlayerSkillTree` (object), and
     `bNetDirty` (bool), else `VmError::Script`. If `Action` is not `2` (`ISA_KilledEnemy`), return immediately with no
     writes.
   - **Commit:** evaluate `PlayerSkillTree`'s Kill-skill presence, update `KillSkillTimeRemaining` (and
     `DurationOfLastKillSkillActivation` on fresh activation), invoke script `UpdateKillSkills(true/false)` (rolling
     back `KillSkillTimeRemaining` to `0.0` if `UpdateKillSkills(true)` returns false), and set `bNetDirty` true.

### 4.2 Presentation and telemetry hooks (settled rulings 1 and 2, extending `2026-12-04-05`)

Approved 2026-12-04 (decision `2026-12-04-29`, section 6; `ParityMode::Off` only, `ParityMode::Reference` unchanged,
`UNVERIFIED` in game):

- **Ruling 1 — Headless presentation stand-ins (Off ONLY when explicit headless presentation setting is enabled; logged
  as a harness input; `Reference` unchanged; `UNVERIFIED`):**
  - `WillowHUDGFxMovie.DisplaySecondWind()` and `DisplayGenericRevive(...)`: preflight receiver/args; log and no-op
    when headless presentation is enabled (typed `NotPorted` when disabled).
  - `WillowPawn.SetInstanceDataOwnerVisibility(bool)`: preflight receiver and `InstanceDataState` array; if no
    `PrimitiveComponent` entries are present, clean no-op; if present, log and no-op when headless presentation is
    enabled (typed `NotPorted` when disabled).
  - `WillowPlayerPawn.UpdateInjuredOverrideAnimNode()`: preflight receiver and `Mesh`; if `Mesh` is `None`, clean
    no-op; if non-`None`, log and no-op when headless presentation is enabled (typed `NotPorted` when disabled).
  - `WillowPlayerPawn.SetRevivePct(float)` authority dialog-threshold branch: when no upward dialog-threshold crossing
    occurs (including `-1.0` on Second Wind exit or any downward/non-crossing update), commit `PRI.RevivePct` directly.
    When an upward threshold crossing would trigger dialog, check headless presentation **before** writing
    `PRI.RevivePct`: if headless presentation is disabled, refuse write-free with typed `NotPorted` so the previous
    `PRI.RevivePct` value survives unchanged; if headless presentation is enabled, log and skip the dialog call, then
    commit `PRI.RevivePct`.
  - `LocalPlayer.ClearPostProcessSettingsOverride`: when `LocalPlayer` is `None` (headless controller with no
    `LocalPlayer`), script never calls it; whenever a `LocalPlayer` is present, it stays typed `NotRead` with no
    stand-in (Ruling 1, section 6).
- **Ruling 2 — Headless telemetry / stats stand-ins (Off ONLY when explicit headless telemetry/presentation setting is
  enabled; logged as a harness input; `Reference` unchanged; `UNVERIFIED`):**
  - `WillowPlayerStats.IncrementPlayerSecondWindStat(...)`: preflight receiver and args; log the resolved stat
    category and no-op when headless telemetry stand-in is enabled (typed `NotPorted` when disabled).
  - `MissionDefinition.GetItemRewardsForPlayer` Leviathan `RecordItemSpawnedEventForPlayer` call (source 3): skip and
    log when headless telemetry stand-in is enabled while keeping the full item-generation and 2-slot copy logic
    strict.

### 4.3 Synthetic test cases (for an implementer lane)

1. **`CanStartMission` and repeatable restart:** `Complete` mission with `bRepeatable == false` returns `false` and
   `SetMissionStatus(Active)` is ignored; with `bRepeatable == true` (dependencies met, unblocked), `CanStartMission`
   returns `true` and `SetMissionStatus(Active)` clears old sets/progress and activates `InitialObjectiveSet`.
2. **`SetActiveMission` pending kickoff:** non-plot-critical mission (passing authority, record, status,
   `bHeardKickoff == false`, and early-exit guards) fills empty `PendingMissionKickoff` and does NOT overwrite an
   already pending kickoff; a `bPlotCritical` mission passing those guards DOES overwrite an already pending kickoff
   with its own mission, player, and `bFromActivation` flag; a `bPlotCritical` mission whose `bHeardKickoff` is already
   true (or failing the authority/record/status/early-exit guards) leaves the existing pending kickoff record intact.
3. **`GetObjectivesProgress` with `bAllOrNothing`:** incomplete active `bAllOrNothing` objective with progress 2 of 3
   reports `2` when flag is false and `0` when flag is true; complete `bAllOrNothing` objective (3 of 3) reports `3`
   with flag true; bitmask `bRememberItemsWithinObjective` objective with mask `0b101` (2 bits) and `ObjectiveCount` 2
   counts as complete.
4. **`ShouldGrantAlternateReward`:** final set with all objectives meeting or exceeding
   `TranslateObjectiveCount(ObjectiveCount)` returns `false`; any final-set objective strictly below
   `TranslateObjectiveCount(ObjectiveCount)` returns `true`; a bitmask (`bRememberItemsWithinObjective` true) objective
   with raw `ObjectiveCount = 5` (`0b101`, `TranslateObjectiveCount(5) = 2`) returns `false` when progress is `2`
   (below raw `5` but meeting popcount `2`) and returns `true` when progress is `1`; missing `InitialObjectiveSet`
   returns `false` before chain validation; out-of-range progress index returns `false`.
5. **`NotifyPawnDied` stat multimap and `KillRestrictions`:**
   - Activating a set with `StatId = 'STAT_TEST'` registers it; killing a pawn whose `CharacterClass.KilledStatID` or
     `Allegiance.AllegianceKilledStat` matches enqueues an update; advancing or completing the set unregisters it so
     later kills do not increment it.
   - `DamageCauserType` table verifies SMG (weapon type 2 maps to causer type 5), AssaultRifle (4 maps to 3), Melee
     override (10), minion with `PlayerMaster` override (11), and rocket projectile (12).
   - `bMissionWeapon` accepts a `WillowWeapon` whose `MissionWeaponBalanceDefinition.MissionObjective` matches the
     objective and rejects a non-matching weapon.
6. **`Actor.SetCanTarget`:** toggles `Actor.bCanTarget` true and false with zero other mutations; mistyped receiver
   fails write-free with `VmError::Script`.
7. **`SetRevivePct` / `GetRevivePct`:** base `WillowPawn` returns `0.0` / no-op; `WillowPlayerPawn` reads/writes
   `PRI.RevivePct` (`-1.0` on Second Wind exit never triggers the upward dialog threshold); on an authority upward
   dialog-threshold crossing with headless presentation disabled, `SetRevivePct` refuses write-free with typed
   `NotPorted` and the previous `PRI.RevivePct` value survives unchanged (while with headless presentation enabled it
   logs the dialog skip and commits the new `PRI.RevivePct`); `WillowAIPawn` reads/writes its own `RevivePct`.
8. **`NotifyInstinctSkillAction`:** action `!= 2` is a write-free no-op; action `2` with no Kill skills zeroes
   `KillSkillTimeRemaining` and calls `UpdateKillSkills(false)` only when previously positive; action `2` with a Kill
   skill computes `KillSkillDurationsPerPlayers[EffectiveNumPlayers - 1] * KillSkillDurationMultiplier`, activates via
   `UpdateKillSkills(true)` on transition from `<= 0.0`, rolls back to `0.0` if `UpdateKillSkills(true)` returns false,
   and sets `bNetDirty = true`.
9. **Presentation / telemetry stand-ins:** `DisplaySecondWind`, `DisplayGenericRevive`,
   `SetInstanceDataOwnerVisibility`, `UpdateInjuredOverrideAnimNode`, and `IncrementPlayerSecondWindStat` refuse with
   typed `NotPorted` when headless stand-in is off and log + no-op when enabled; `Reference` stays unchanged.

---

## 5. Live `bl-sdk` confirmation checks (not yet run)

No live game session was run. The following `bl-sdk` observations (the RTSE way,
[REALGAME_GROUND_TRUTH.md](REALGAME_GROUND_TRUTH.md)) would confirm every rule above:

1. **Repeatable mission restart and plot-critical kickoff:** check `CanStartMission` on a `Complete` repeatable
   mission vs a non-repeatable mission; activate a side mission then immediately activate a plot-critical mission
   before the kickoff tick and inspect `MissionTracker.PendingMissionKickoff`.
2. **`bAllOrNothing` progress reset:** partially increment an active `bAllOrNothing` objective, call
   `GetObjectivesProgress` with the reset flag false and true, and confirm the output slot returns the count then `0`.
3. **Kill-stat multimap and `KillRestrictions`:** activate a kill-restricted objective (element, crit, or mission
   weapon), kill one non-matching and one matching AI pawn, and confirm only the matching kill increments progress.
4. **Second Wind exit on Maya:** down Maya, kill one bullymong, and inspect before/after:
   - `WillowPlayerController` state stays `PlayerWalking` while `WillowPlayerPawn` exits state `'injured'` to `'None'`;
   - `Actor.bCanTarget` returns to `true`, `PRI.RevivePct` becomes `-1.0`, `SavedInjuredModifiers` empties (removing
     `HealthRegenerationDisabled`), `StatusEffectComp.bEnabled` returns to `true`, and `bIsProtectionTimerActive` arms
     for 2 s.
5. **Kill-skill activation on kill:** spend 1 point in a Maya Kill skill (e.g. Inertia or Kinetic Reflection), kill an
   enemy, and read `WillowPlayerController.KillSkillTimeRemaining` and `DurationOfLastKillSkillActivation` before and
   after the kill.

---

## 6. Open items and hub rulings

1. **`UNVERIFIED` in game:** every rule in this note awaits live `bl-sdk` confirmation (section 5).
2. **`UNVERIFIED` (fitted) field identities:** `WillowAIPawn.RevivePct` (section 3.2.2), `WillowPawn`'s off-hand
   weapon slot in `KillRestrictions.bMissionWeapon` Case B (section 2.3), and `WillowPlayerController`'s
   `KillSkillTimeRemaining`, `DurationOfLastKillSkillActivation`, `KillSkillDurationMultiplier`, and `PlayerSkillTree`
   (section 3.2.3).
3. **Not read in this pass:**
   - `MissionTracker.RunMissionCustomEvent` (`AMissionTracker` native implementation not resolved; stays `NotRead`
     until resolved).
   - `LocalPlayer.ClearPostProcessSettingsOverride` (`ULocalPlayer` virtual body not resolved; script only calls it
     when `Controller.Player` is a `LocalPlayer`).
   - `MissionCreditRewardFormula` package attribute default values (data decoding, not native code).
4. **Hub rulings (approved 2026-12-04, extending `2026-12-04-05`, Off only, logged as harness input, `Reference`
   unchanged, `UNVERIFIED`):**
   - **Ruling 1 (Second Wind presentation stand-ins):** approve explicit headless Off presentation stand-ins for
     `WillowHUDGFxMovie.DisplaySecondWind`, `WillowHUDGFxMovie.DisplayGenericRevive`,
     `WillowPawn.SetInstanceDataOwnerVisibility` (when `PrimitiveComponent` entries exist),
     `WillowPlayerPawn.UpdateInjuredOverrideAnimNode` (when `Mesh` is non-`None`), and the upward-crossing dialog
     trigger inside `WillowPlayerPawn.SetRevivePct` (committing `PRI.RevivePct` when headless presentation is enabled or
     no dialog crossing occurs, and refusing write-free with typed `NotPorted` before writing `PRI.RevivePct` on a
     dialog-triggering crossing when headless presentation is disabled); keep
     `LocalPlayer.ClearPostProcessSettingsOverride` as typed `NotRead` whenever a `LocalPlayer` is present.
   - **Ruling 2 (Second Wind & mission-reward telemetry stand-ins):** approve explicit headless Off telemetry
     stand-ins for `WillowPlayerStats.IncrementPlayerSecondWindStat` and the `WillowLeviathanService` item-spawned
     telemetry call inside `MissionDefinition.GetItemRewardsForPlayer`, keeping all gameplay-state natives strict.
