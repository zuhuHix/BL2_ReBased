# Combat music threat model, kill bookkeeping, balance names, allegiance opinion, and `WillowAIPawn` `IPlayerMaster` (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `ANALYST-COMBAT-MUSIC-KILL-BOOKKEEPING-AND-OPINION` (decision `2026-12-05-04`), the analyst half of the clean room: **this lane edits zero production code; a fresh implementer codes from this note alone.** Raw analysis output stays under ignored `local/analysis/combat_tail/`. This note is written in our own words as behaviour only: no decompiler output, pseudo-code, addresses, offsets, storage widths, or listing structure appear here. Field and enum names come from the installed cooked packages (`WillowGame.upk`, `GearboxFramework.upk`, `Engine.upk`, `Core.upk`). **Every rule below is UNVERIFIED in the running game** until checked with the bl-sdk live-check plan in section 7.

## 0. Scope and summary of all 12 `NotRead` sites

This note supplies clean-room evidence and contracts for all 12 remaining unread native sites across four Phase 4
`crates/ow-combat` modules (runtime refusals remain on `main` until implemented):

| Group | Rust site | `NotYet` constant / boundary | Native behaviour summary (all UNVERIFIED in game) | Hub ruling needed? |
|---|---|---|---|---|
| 1 | `combat_music.rs:233` | `PAWN_QUERY` (`AIPawnBalanceDefinition.ApplyGradeCustomizations`) | Calls `Actor.GetAPawn()`: `Engine.Pawn` and all subclasses return self; non-`Pawn` actors return `None`, so `ApplyGradeCustomizations` returns `false` with no error log and no behaviors run. | No |
| 1 | `combat_music.rs:291` | `MATERIAL_SLOTS` (`WillowAIPawn.UpdatePlayThroughMaterial`) | Gates on `WillowGlobals.TheEffectsCoordinator != None`, prepares `Mesh.Materials` to `Mesh.GetNumElements()`, computes `StartIndex = max(0, Mesh.Materials.Length - Mesh.GetNumElements())`, and calls `Mesh.SetMaterial(i, MeshMaterial)` for `StartIndex .. Mesh.Materials.Length`. Pure rendering mutation. | **Approved R1** (headless presentation no-op + diagnostic log, extending `2026-12-04-05`) |
| 1 | `combat_music.rs:305` | `MANAGER_CLASS` (`WillowGameInfo.GetCombatMusicManager`) | Native lazily constructs `WillowGame.CombatMusicManager` (outer = the `WillowGameInfo`) and writes `GlobalsDefinition.CombatMusicProperties` into `CombatMusicParams`. Class residency boundary in the host, not an unknown rule. | No |
| 1 | `combat_music.rs:468` | `DAMAGE_DEFAULT` (`CombatMusicManager.PlayerDamagedByEnemy`) | Native calls `GetDefaultObject` on the `DamageType` class (lazily constructing and caching its class default object if not yet built), checks that it is an `Engine.DamageType`, and reads `bCausedByWorld`. CDO residency boundary in the host. | No |
| 1 | `combat_music.rs:512` | `THREAT_MODEL` (`CombatMusicManager` threat & state machine) | `PlayerDamagedByEnemy` computes `CalculateThreat(Player, Enemy, EnemyDamagesPlayerWeight)` (scaled by `PopulationMaster.MaxActorCost` and `EnemyExpLevel - PlayerExpLevel`) and calls `AddThreat(threat)` (clamped, moratorium-gated, updates `CurrentThreatValue`, `TimeOfNewCombatAction`, `UpdateThreatDelta`). Zero audio calls in `PlayerDamagedByEnemy` itself; `Update` drives `ECombatMusicManagerState`, `GameReplicationInfo.MusicInfo`, and `WillowSeqEvent_CombatMusicStarted`. | No for `PlayerDamagedByEnemy` (pure state math); existing `ThreatModelNoOp` harness setting remains optional |
| 2 | `links34_tail.rs:167` | `OTHER_BALANCE` (`BaseBalanceDefinition.GetDisplayNameAtGrade`) | Complete census of all 8 `BaseBalanceDefinition` subclasses: `InteractiveObjectBalanceDefinition` reads `Grades[GradeIndex].GradeModifiers.DisplayName` falling back to `DefaultDisplayName` when empty; `VehicleBalanceDefinition` reads `Grades[GradeIndex].GradeModifiers.DisplayName` (else `""`); all 5 inventory/item/weapon/class-mod balance subclasses inherit `BaseBalanceDefinition`'s pure-virtual log + `""`. | No |
| 2 | `links34_tail.rs:176` | `NAME_FIXUP` (`AIPawnBalanceDefinition.GetDisplayNameAtGrade`, PT >= 2) | Queries `BalanceModifierDefinition.GetNewAIPawnNamesForThisPlayThrough()` (returns playthrough-2 modifier's `NewAIPawnNamesForThisPlayThrough` when local player 0 playthrough >= 2), searches `PlayThroughThree` by case-insensitive `AIPawnBalanceDefinitionFullObjectName` match against `this.PathName()`, caches index in `FixupAIPawnNameIndex` / `HasLookedUpFixupIndex`, and returns `PlayThroughThree[idx].DisplayName` when non-empty; otherwise falls through to `PlayThroughs[clamped].DisplayName`. | No |
| 2 | `links34_tail.rs:232` | `KILL_BOOKKEEPING` (`WillowPlayerController.NotifyKilledEnemy`) | Three sequential stages: (1) if `SkillManager.IsSkillActive(this, PlayerSkillTree.GetActionSkill())`, increments `STAT_PLAYER_KILLS_ACTION_SKILL` on `PlayerStats` and runs `UnlockAchievementIfConditionsMet(AUT_ActionSkillKill, PlayerClass.CharacterNameId.CharacterName, total, true, true, false)`; (2) prepends `(EnemyName, WorldInfo.TimeSeconds)` to `RecentKillHistory` (capped at 25), updates `CurrKillingSpree` against `GlobalsDefinition.MaxTimeBetweenSpreeKills`, and updates `STAT_PLAYER_KILLS_HIGHEST_SPREE` high-water mark; (3) scans `GlobalsDefinition.AchievementData` for `AUT_SpeedyKills` entries (`Count-EnemyName` within `IntData` seconds) and invokes `ClientUnlockAchievement`. | **Approved R2** (headless Off platform achievement sink for `ClientUnlockAchievement`, extending `2026-12-04-05`) |
| 3 | `hit/opinion.rs:141` | Non-`WillowPawn` `Engine.Pawn` subclasses | Every non-`WillowPawn` `Engine.Pawn` subclass (`Vehicle`, `SVehicle`, `WillowVehicleBase`, `WillowVehicle`, `WillowWeaponPawn`, `GamePawn`, `GearboxPawn`, etc.) inherits `Pawn`'s `ITargetable.GetAllegiance()` (`Pawn.Allegiance`) and `Pawn.GetOpinion(Other)` (no charm layer). `DeployableTurretActor` extends `WillowAIPawn` and inherits `WillowPawn`'s rule. | No |
| 3 | `hit/opinion.rs:153` | Non-pawn / non-`PawnAllegiance` / non-`Controller` `Other` | Package census shows exactly three `ITargetable` actor hierarchies: `Engine.Pawn`, `WillowGame.WillowInteractiveObject`, and `WillowGame.WillowProjectile`. Both `WillowInteractiveObject` and `WillowProjectile` return their own `Allegiance` field from `ITargetable.GetAllegiance()` and delegate `GetOpinion(Other)` to `Allegiance.GetObjectOpinion(Other)` (else `OPINION_Neutral`). `PawnAllegiance.GetObjectOpinion(Other)` asks `Other.QueryInterface(ITargetable)` first, else casts `Other` to `PawnAllegiance`; any other class yields no allegiance (`B = None`) -> `OPINION_Neutral`. | No |
| 3 | `hit/opinion.rs:98` | Non-`None` class reference passed as `Other` | A `Class` object inherits `Object.QueryInterface`, does not implement `ITargetable`, and is not an instance of `PawnAllegiance`, so `B = None` and opinion is `OPINION_Neutral` (`IsFriendly` returns `false`). | No |
| 4 | `pawn_interface.rs:263` | `WillowAIPawn.QueryInterface(IPlayerMaster)` | Guarded against reentrancy on `this`; runs `Pawn`'s rule first; only if that yields `None` and the asked class is exact `WillowGame.IPlayerMaster` and `WillowAIPawn.PlayerMaster != None`, forwards `PlayerMaster.QueryInterface(IPlayerMaster)`. Field identified by layout fit across five `WillowAIPawn` native accessors, UNVERIFIED (fitted). | No |

## 1. Evidence and method

- **bl-sdk live reads:** none (no live session requested). Every rule is marked `UNVERIFIED` in game.
- **Cooked-package census (`WillowGame.upk`, `GearboxFramework.upk`, `Engine.upk`, `Core.upk`):**
  - Enumerated all 8 subclasses of `Engine.BaseBalanceDefinition`, all 21 subclasses of `Engine.Pawn`, and every class referencing `Engine.ITargetable`.
  - Decoded cooked enum values for `Engine.MusicTrackDataStructures.EMusicState`, `WillowGame.CombatMusicManager.ECombatMusicManagerState`, and `WillowGame.AchievementUtility.EAchievementUnlockType`.
  - Disassembled UnrealScript `WillowPlayerController.ClientUnlockAchievement` via `research/script_disasm.py`.
- **Native analysis:** Ghidra 12.1.4 headless and read-only (`tools/ghidra/run.ps1 -ReadOnly`) under `tools/ue_lock.ps1`, paired with property names from `tools/ghidra/class_layout.py` and read-only inspection of the installed binary for class dispatch targets. Raw outputs remain under ignored `local/analysis/combat_tail/`.

---

## 2. Group 1: `combat_music.rs` (`PAWN_QUERY`, `MATERIAL_SLOTS`, `MANAGER_CLASS`, `DAMAGE_DEFAULT`, `THREAT_MODEL`)

Extends [NATIVE_COMBAT_MUSIC_AND_AFTER.md](NATIVE_COMBAT_MUSIC_AND_AFTER.md) sections 3 through 6.

### 2.1 `PAWN_QUERY`: `AIPawnBalanceDefinition.ApplyGradeCustomizations(Pawn)`

When `AIPawnBalanceDefinition.ApplyGradeCustomizations` receives a non-`None` actor argument, the native asks the actor for its pawn pointer via `Actor.GetAPawn()`.
- `Engine.Actor`'s default implementation returns `None`.
- `Engine.Pawn` overrides `GetAPawn()` to return `this`, and every `Pawn` subclass (`WillowPawn`, `WillowAIPawn`, `WillowPlayerPawn`, `WillowVehicleBase`, `WillowVehicle`, `WillowWeaponPawn`, `DeployableTurretActor`, etc.) inherits that override.
- Non-`Pawn` actors (`Controller`, `WillowPlayerController`, `WillowInteractiveObject`, `WillowProjectile`, etc.) inherit `Actor`'s `None` return.
- When `GetAPawn()` returns `None`, `AIPawnBalanceDefinition.ApplyGradeCustomizations` returns `false` immediately without running `OnSpawnCustomizations` and without logging `BaseBalanceDefinition`'s pure-virtual error line.

**Off implementer contract (`combat_music.rs:233`):** Replace the `PAWN_QUERY` `NotRead` refusal for any actor that is not an `Engine.Pawn` subclass with a clean `GradePlan::Answer` returning `answer = false` and `base_error = false` (write-free).

### 2.2 `MATERIAL_SLOTS`: `WillowAIPawn.UpdatePlayThroughMaterial()`

After the four gates already documented in `NATIVE_COMBAT_MUSIC_AND_AFTER.md` section 4 (`Mesh` non-`None`, `BalanceDefinitionState.BalanceDefinition` is an `AIPawnBalanceDefinition`, current playthrough index in `0 .. PlayThroughs.Length`, and `PlayThroughs[idx].MeshMaterial` non-`None`), the native checks `WillowGlobals.TheEffectsCoordinator` (returning immediately with no writes if either `WillowGlobals` or `TheEffectsCoordinator` is `None`). When present, an effects-coordinator helper ensures `Mesh.Materials` is populated up to `Mesh.GetNumElements()` (querying `Mesh.GetMaterial(i)` and calling `Mesh.SetMaterial(i, mat)` for non-`None` entries whenever `Mesh.Materials.Length < Mesh.GetNumElements()`). `WillowEffectCoordinator.GetBaseMaterials` then computes `start_index = max(0, Mesh.Materials.Length - Mesh.GetNumElements())`, and the loop applies `Mesh.SetMaterial(i, PlayThroughs[idx].MeshMaterial)` for every index `i` from `start_index` to `Mesh.Materials.Length - 1` (extending `Mesh.Materials` if needed, writing the slot when it differs, and queuing a deferred render-state reattach when attached).

This routine reads no gameplay state beyond the balance playthrough entry and mutates only rendering material slots on `Mesh`.

**Approved Hub Ruling R1 (2026-12-05, decision `2026-12-05-04`, extending `2026-12-04-05`, Off only, `Reference` unchanged):** In headless Off (where skeletal-mesh material slots, `GetNumElements()`, and `WillowEffectCoordinator` material overlays are presentation-only), once `WillowAIPawn.UpdatePlayThroughMaterial` passes its existing validation gates (`Mesh != None`, `AIPawnBalanceDefinition`, valid `PlayThroughs[idx]`, `MeshMaterial != None`), it succeeds after emitting one explicit diagnostic log line when headless stand-ins are enabled (and returns `LayerAbsent` write-free when stand-ins are disabled) instead of refusing with `MATERIAL_SLOTS`.

### 2.3 `MANAGER_CLASS`: `WillowGameInfo.GetCombatMusicManager()`

When `GlobalCombatMusicManager` is `None`, the native resolves the native class `WillowGame.CombatMusicManager` (always registered in the live executable), constructs a new `WillowGame.CombatMusicManager` with `Outer = this` (the `WillowGameInfo` actor), stores it in `GlobalCombatMusicManager`, copies `WillowGlobals.TheGlobalsDefinition.CombatMusicProperties` into `CombatMusicManager.CombatMusicParams` whenever both the new manager and `TheGlobalsDefinition` are non-`None`, and returns `GlobalCombatMusicManager`.

`MANAGER_CLASS` in `combat_music.rs:305` is therefore a host class-residency boundary rather than an unread native branch.

**Off implementer contract (`combat_music.rs:305`):** Ensure `WillowGame.CombatMusicManager` (and `WillowGame.CombatMusicParameters`) are preloaded in the combat world/harness class table (or lazily loaded from the package store before constructing) so `manager_plan` finds the defined class layout. Keep the load-free preflight invariants intact (checking residency before constructing or writing `GlobalCombatMusicManager`).

### 2.4 `DAMAGE_DEFAULT`: `CombatMusicManager.PlayerDamagedByEnemy` CDO lookup

When `DamageType != None`, the native calls `Class.GetDefaultObject(false)` on the `DamageType` class:
- If the class's default object is not yet cached, `GetDefaultObject` recursively ensures the superclass default object exists, constructs and caches the class default object from cooked defaults, and runs native class default initialization.
- The native casts the default object to `Engine.DamageType` and returns early (without adding threat) when `bCausedByWorld` is `true`.

`DAMAGE_DEFAULT` in `combat_music.rs:468` is therefore a host CDO-materialization boundary.

**Off implementer contract (`combat_music.rs:468`):** Materialize or read the `DamageType` class's default `bCausedByWorld` value (walking superclasses if not overridden on the subclass, after validating that `bCausedByWorld` is declared as a `Bool` on `Engine.DamageType`), returning `false` (no threat applied) when `true` and continuing to threat calculation when `false`.

### 2.5 `THREAT_MODEL`: Full `CombatMusicManager` threat model and state machine

#### 2.5.1 `PlayerDamagedByEnemy(Player, Enemy, Damage, DamageType)`

The `Damage` float parameter is **not** read by the native. `PlayerDamagedByEnemy` first checks two early-return no-op gates in order: if `CombatMusicParams` is `None` or `Enemy` is `None`, it returns; if `DamageType` is non-`None` and its default object has `bCausedByWorld == true`, it returns. Otherwise it computes `threat = CalculateThreat(Player, Enemy, CombatMusicParams.EnemyDamagesPlayerWeight)` and calls `AddThreat(threat)`. **No audio, Wwise, Kismet, or `GameReplicationInfo` calls occur inside `PlayerDamagedByEnemy`.** All side effects are pure state writes on `CombatMusicManager`.

#### 2.5.2 `CalculateThreat(Player, Enemy, BaseWeight)`

`CalculateThreat` starts with `weight = BaseWeight` and applies two multipliers in sequence:

- **Population-cost scaling:** fetches `GearboxEngineGlobals.ThePopulationMaster`. When non-`None`, converts `ThePopulationMaster.MaxActorCost` to float, computes `scale = clamp(float(MaxActorCost) * 0.01, 0.75, 1.0)`, and sets `weight = BaseWeight / scale`. When `ThePopulationMaster` is `None`, `weight` stays `BaseWeight`.
- **Level-difference multiplier:** resolves `IBalancedActor` on both sides via `QueryInterface(IBalancedActor)`. For `Player` (when non-`None`), the candidate is `Player` itself if it is a `WillowPlayerPawn`, otherwise `Player.GetAVehicle()` (`this` for `Engine.Vehicle` subclasses, else `None`). For `Enemy` (`WillowMind` / `Controller`), reads `pawn = Enemy.Pawn` and, when non-`None`, uses `pawn` if it is a `WillowPawn`, or casts `Vehicle.Driver` to `WillowPawn` if `pawn.GetAVehicle()` is non-`None`. When both `IBalancedActor` interfaces resolve, computes `diff = EnemyBalanced.GetExpLevel() - PlayerBalanced.GetExpLevel()` and multiplies `weight` by the matching `CombatMusicParams` multiplier (`EnemyThreatMultiplierWhenLevelIsPlus5` for `diff >= 5`, `Plus4`..`Plus1` for `+4`..`+1`, `1.0` for `0`, `Minus1`..`Minus4` for `-1`..`-4`, and `EnemyThreatMultiplierWhenLevelIsMinus5` for `diff <= -5`). When either `IBalancedActor` is absent, returns the population-scaled `weight` with no level multiplier.

#### 2.5.3 `AddThreat(Delta)`

Let `now = WorldInfo.TimeSeconds` and `prev = CurrentThreatValue`. First, when `prev == 0.0` and `Delta > 0.0`, `AddThreat` records `TimeOfNewCombatAction = now`. Next, when (`Delta < 0.0` or `bCombatMusicManagerEnabled` is true) **and** `(now - LastTimeMusicTimedOut > MaxDurationOfThisMoratorium)` (strict inequality), it sets `CurrentThreatValue` to `min(prev + Delta, CombatMusicParams.HighestThreatAllowed)`, raising that value to at least `CombatMusicParams.RequiredThreatValueIfTargeted` whenever `TargetedPlayerStates.Length > 0`. Then, if `CurrentThreatValue <= 0.0`, it clamps `CurrentThreatValue = 0.0` and clears `TimeOfNewCombatAction = 0.0`. Finally, whenever `CurrentThreatValue > prev`, it adds `(CurrentThreatValue - prev)` to `UpdateThreatDelta`.

#### 2.5.4 Sibling `CombatMusicManager` methods (read for completeness)

- **`PlayerTargetedByEnemy(Player, Enemy)`** and **`PlayerPetTargetedByEnemy(Pet, Player, Enemy)`:**
  - `PlayerPetTargetedByEnemy` requires `Player != None` and sets `bIsPlayerPet = (Pet != None)`.
  - Requires `CombatMusicParams != None`, `Enemy != None`, and `Enemy.AIComp != None`.
  - Calls `EnemyTargetChanged(Enemy, true)` first to clear any previous entry for `Enemy`.
  - Checks whether `Enemy.AIComp` is awake/active (its active-state query). If inactive, inserts `(Enemy, Player, InitialThreat = 0.0, StoppedTargetingPlayerTime = 0.0, bIsPlayerPet)` into `TargetedPlayerStates` (deduplicated by `Enemy` pointer).
  - If active, computes `InitialThreat = CalculateThreat(Player, Enemy, Enemy.MyAIClass.CombatMusicTargetingThreat)`, inserts `(Enemy, Player, InitialThreat, 0.0, bIsPlayerPet)` into `TargetedPlayerStates`, calls `AddThreat(InitialThreat)`, and when `Enemy.MyAIClass` is non-`None` with a non-`None` `SpecialCombatMusicState`, sets `bHaveAddedEnemyWithCustomCombatMusic = true`.
- **`EnemyTargetChanged(Enemy, bForceRemove)`:**
  - Requires `CombatMusicParams != None` and `Enemy != None`.
  - Walks `TargetedPlayerStates`, pruning any entry with `Enemy == None`.
  - On matching `entry.Enemy == Enemy`: clears `entry.Player = None` and sets `entry.StoppedTargetingPlayerTime = now`. If `bForceRemove` is true, OR `Enemy` is dead/destroyed, OR `Enemy.AIComp == None`, OR `Enemy.AIComp` is inactive: calls `AddThreat(-entry.InitialThreat)` and removes the entry from `TargetedPlayerStates`. Otherwise leaves the entry to expire after `EnemyNotTargetingPlayerTimeout` in `Update()`.
- **`PlayerShieldDown(Player)`:**
  - Requires `CombatMusicParams != None` and `now - LastTimeAddedShieldDownThreat >= CombatMusicParams.TimeBetweenShieldDownThreats`.
  - Sets `LastTimeAddedShieldDownThreat = now` and calls `AddThreat(CombatMusicParams.ThreatFromShieldDown)`.
- **`Update()`** (periodic tick at `CombatMusicManagerUpdateFrequency`):
  - Returns immediately if `CombatMusicParams` is `None`. Otherwise sweeps `TargetedPlayerStates` to prune entries with `None` `Enemy`, `AIComp`, or `MyAIClass`, promote inactive entries whose `Enemy.AIComp` has awakened (removing them if `entry.Player` is `None`, else computing `InitialThreat = CalculateThreat(entry.Player, entry.Enemy, Enemy.MyAIClass.CombatMusicTargetingThreat)` and calling `AddThreat(InitialThreat)`), and expire active entries whose `Enemy.AIComp` became inactive, whose `Enemy` died/was destroyed, or whose `entry.Player` is `None` with `now - entry.StoppedTargetingPlayerTime >= CombatMusicParams.EnemyNotTargetingPlayerTimeout` (calling `AddThreat(-entry.InitialThreat)` and removing the entry).
  - When `TargetedPlayerStates.Length == 0` and `bInDebugMode` is false, zeroes `CurrentThreatValue = 0.0`. If `CurrentThreatValue > 0.0`, `CombatMusicParams.ThreatSurgeThreshold > 0.0`, and `UpdateThreatDelta >= CombatMusicParams.ThreatSurgeThreshold`, refreshes `TimeOfNewCombatAction = now`.
  - If `bChangingState` is true and `now - TimeOfLastStateChange < CombatMusicParams.StateChangeDelay`, returns early while preserving `UpdateThreatDelta`.
  - If `CombatMusicManagerState != CMMS_Idle` (2) and `now - TimeCombatMusicStarted >= MaxDurationOfThisCombatMusic`, zeroes `CurrentThreatValue`, runs the stop transition to `CMMS_Idle` (`MUSIC_PlayingAmbientMusic`), records `LastTimeMusicTimedOut = now`, draws `MaxDurationOfThisMoratorium` uniformly in `[MinTimeBeforeCombatMusicStartsAgain, MaxTimeBeforeCombatMusicStartsAgain]` via C-runtime `rand()`, clears `UpdateThreatDelta = 0.0`, and returns.
  - Otherwise applies decay (`CurrentThreatValue = max(0.0, CurrentThreatValue - CombatMusicManagerUpdateFrequency * ThreatLevelSubtractedPerSecond)`), advances the debounced `ECombatMusicManagerState` machine (`CMMS_Playing = 0`, `CMMS_VolumeFading = 1`, `CMMS_Idle = 2`; each transition sets `bChangingState = true` and `TimeOfLastStateChange = now` on the first pass and commits after `StateChangeDelay`: from `CMMS_Playing`, `<= MediumThreatThreshholdValue` enters `CMMS_VolumeFading` / `MUSIC_PlayingCombatMusicMid`, `> NoThreatThressholdValue` stays `CMMS_Playing` refreshing custom combat music if flagged and clearing `bChangingState`, else enters `CMMS_Idle` / `MUSIC_PlayingAmbientMusic`; from `CMMS_VolumeFading`, `>= FullThreatThreshholdValue` returns to `CMMS_Playing`, `<= NoThreatThressholdValue` enters `CMMS_Idle`; from `CMMS_Idle`, `>= FullThreatThreshholdValue` with `now - TimeOfNewCombatAction <= TimeAllowedToReachFullThreat` enters `CMMS_Playing`, sets `TimeCombatMusicStarted = now`, draws `MaxDurationOfThisCombatMusic` uniformly in `[MinLongestTimeCombatMusicPlays, MaxLongestTimeCombatMusicPlays]`, and activates every `WillowSeqEvent_CombatMusicStarted` Kismet event in the current level sequence), and clears `UpdateThreatDelta = 0.0`.
- **Music replication (`GameReplicationInfo.MusicInfo`, `MusicTrackDataStructures.MusicStateInfo`):**
  - Maps the requested `EMusicState` (`0 = MUSIC_PlayingAmbientMusic`, `1 = MUSIC_PlayingCustomAmbientMusic`, `2 = MUSIC_PlayingCombatMusicFull`, `3 = MUSIC_PlayingCombatMusicMid`, `4 = MUSIC_PlayingBossMusic`, `5 = MUSIC_PlayingCustomCombatMusic`):
    - If `bBossFightActive` is true, overrides state to `MUSIC_PlayingBossMusic` (4).
    - If state is `MUSIC_PlayingAmbientMusic` (0) and the active region/level specifies a custom ambient `AkState`, upgrades to `MUSIC_PlayingCustomAmbientMusic` (1) with `CustomAmbientMusicAkState`.
    - If state is `MUSIC_PlayingCombatMusicFull` (2) and any tracked enemy in `TargetedPlayerStates` has `Enemy.MyAIClass.SpecialCombatMusicState != None`, picks the highest `SpecialCombatMusicPriority` (breaking ties by higher `AkState` reference) and upgrades to `MUSIC_PlayingCustomCombatMusic` (5) with `CustomCombatMusicAkState`.
  - When `WorldInfo.GRI != None` and any of `MusicInfo.State`, `MusicInfo.CustomCombatMusicAkState`, or `MusicInfo.CustomAmbientMusicAkState` changed, writes all three fields on `WorldInfo.GRI.MusicInfo` and marks `GRI.bNetDirty = true`.

**Off implementer contract (`combat_music.rs:512`):** `PlayerDamagedByEnemy` can now run the real `CalculateThreat` + `AddThreat` rules directly in Off (updating `CurrentThreatValue`, `TimeOfNewCombatAction`, and `UpdateThreatDelta`, with zero audio/rendering dependency), retiring the `THREAT_MODEL` `NotRead` refusal. Preflight declared fields and residency of `CombatMusicParams`, `DamageType` CDO, `ThePopulationMaster`, and `IBalancedActor` candidates (checking residency only as each is dereferenced) before mutating `CombatMusicManager`. If future `Update()` ports encounter a refusal (such as Kismet `WillowSeqEvent_CombatMusicStarted` activation) after threat decay or state writes have already committed, surface that refusal with `after_partial_writes`. Keep `ThreatModelNoOp` only if tests/harnesses explicitly opt into it.

---

## 3. Group 2: `links34_tail.rs` (`OTHER_BALANCE`, `NAME_FIXUP`, `KILL_BOOKKEEPING`)

Extends [NATIVE_LINKS_3_4_TAIL.md](NATIVE_LINKS_3_4_TAIL.md) sections 5 and 6.

### 3.1 `OTHER_BALANCE`: `BaseBalanceDefinition.GetDisplayNameAtGrade(GradeIndex)` across all 8 subclasses

Package census across `Engine.upk` and `WillowGame.upk` finds exactly 8 concrete/abstract classes in the `Engine.BaseBalanceDefinition` hierarchy:

| Class | `GetDisplayNameAtGrade(GradeIndex)` behaviour (UNVERIFIED in game) |
|---|---|
| `Engine.BaseBalanceDefinition` | Logs the pure-virtual error line and returns `""`. |
| `WillowGame.InventoryBalanceDefinition` | Inherits `BaseBalanceDefinition` unchanged (pure-virtual log + `""`). |
| `WillowGame.WeaponBalanceDefinition` | Inherits `BaseBalanceDefinition` unchanged (pure-virtual log + `""`). |
| `WillowGame.MissionWeaponBalanceDefinition` | Inherits `BaseBalanceDefinition` unchanged (pure-virtual log + `""`). |
| `WillowGame.ItemBalanceDefinition` | Inherits `BaseBalanceDefinition` unchanged (pure-virtual log + `""`). |
| `WillowGame.ClassModBalanceDefinition` | Inherits `BaseBalanceDefinition` unchanged (pure-virtual log + `""`). |
| `WillowGame.InteractiveObjectBalanceDefinition` | If `0 <= GradeIndex < Grades.Length`, reads `Grades[GradeIndex].GradeModifiers.DisplayName`. If that string is non-empty, returns it; otherwise (out of range or empty grade display name) falls back to `DefaultDisplayName`. |
| `WillowGame.VehicleBalanceDefinition` | If `0 <= GradeIndex < Grades.Length`, returns `Grades[GradeIndex].GradeModifiers.DisplayName`; otherwise returns `""`. |
| `WillowGame.AIPawnBalanceDefinition` | Ignores `GradeIndex`; runs the playthrough + UVHM fixup path (section 3.2). |

**Off implementer contract (`links34_tail.rs:167`):** Dispatch on the exact subclass rules above (handling `InteractiveObjectBalanceDefinition`, `VehicleBalanceDefinition`, and letting the five inventory/weapon/item/class-mod balance subclasses share `BaseBalanceDefinition`'s pure-virtual log + `""`), retiring `OTHER_BALANCE`.

### 3.2 `NAME_FIXUP`: `AIPawnBalanceDefinition.GetDisplayNameAtGrade` for playthrough >= 2

`AIPawnBalanceDefinition.GetDisplayNameAtGrade` ignores `GradeIndex` and first queries `BalanceModifierDefinition.GetNewAIPawnNamesForThisPlayThrough()`. That helper reads local primary player 0's `WillowPlayerController.GetCurrentPlaythrough()` and, only when playthrough is `>= 2` (Playthrough 3 / UVHM or above), looks up `WillowGlobals.GetBalanceModifierForPlaythrough(2)` and returns its `NewAIPawnNamesForThisPlayThrough` (`DownloadableFixupAIPawnNamesDefinition`, such as `GD_GladiolusEnemyNames.FixupEnemyNames` when the UVHM DLC package is resident; `None` when playthrough `< 2` or no modifier/fixup definition exists).

When a non-`None` fixup definition is returned and `this.HasLookedUpFixupIndex == 0`, the balance definition computes `this.PathName()`, linearly scans `FixupDef.PlayThroughThree` (`Array<AIPawnPlaythroughThreeData>`) comparing `entry.AIPawnBalanceDefinitionFullObjectName` case-insensitively against `this.PathName()`, caches the first matching index (or `-1` if unmatched) in `this.FixupAIPawnNameIndex`, and sets `this.HasLookedUpFixupIndex = 1`. If `0 <= this.FixupAIPawnNameIndex < FixupDef.PlayThroughThree.Length` and that entry's `DisplayName` is non-empty, `GetDisplayNameAtGrade` returns it directly. Otherwise (no fixup definition, unmatched index `< 0`, or empty fixup `DisplayName`), it falls through to `PlayThroughs[min(playthrough, PlayThroughs.Length - 1)].DisplayName` (returning `""` when `PlayThroughs` is empty or the clamped index is `< 0`).

**Off implementer contract (`links34_tail.rs:176`):** Implement the lookup, caching, and `PlayThroughs` fallback above, validating residency of the playthrough-2 balance modifier and fixup definition (only when playthrough `>= 2`) and declared fields `HasLookedUpFixupIndex` (byte), `FixupAIPawnNameIndex` (int), and `PlayThroughThree` (array of structs with `AIPawnBalanceDefinitionFullObjectName` and `DisplayName` strings) write-free before updating `HasLookedUpFixupIndex` and `FixupAIPawnNameIndex`.

### 3.3 `KILL_BOOKKEEPING`: `WillowPlayerController.NotifyKilledEnemy(EnemyName)`

`WillowPlayerController.NotifyKilledEnemy` executes three sequential stages:

- **Stage 1 (Action-skill kill stat and `AUT_ActionSkillKill` achievements):** Resolves `SkillManager = WorldInfo.Game.GetSkillManager()` (`None` when `WorldInfo` is `None` or `WorldInfo.Game` is not a `WillowGameInfo`) and `Globals = WillowGlobals.TheGlobalsDefinition`. Only when all five of `SkillManager`, `PlayerClass`, `PlayerStats`, `Globals`, and `PlayerSkillTree` are non-`None` and `SkillManager.IsSkillActive(this, PlayerSkillTree.GetActionSkill())` is true (an entry in `SkillManager`'s active-skill list matches the skill definition, instigator `this`, and non-zero active state), Stage 1 increments `STAT_PLAYER_KILLS_ACTION_SKILL` on `PlayerStats` by `1`, reads the updated lifetime total `NewTotal = PlayerStats.GetIntStat(STAT_PLAYER_KILLS_ACTION_SKILL, false)`, reads `CharacterName = PlayerClass.CharacterNameId.CharacterName` (or `""` when `CharacterNameId` is `None`), and invokes `UnlockAchievementIfConditionsMet(AUT_ActionSkillKill, CharacterName, NewTotal, bCheckGreaterOrEqual = true, bRequireBothStringAndInt = true, bCheckLessOrEqual = false)`. That scans `Globals.AchievementData` (`Array<AchievementUnlockData>`) for entries with `Achievement != 0`, `UnlockType == AUT_ActionSkillKill` (7), non-empty `StringData` matching `CharacterName` case-insensitively, and `IntData >= 1` with `NewTotal >= IntData`, calling `this.ClientUnlockAchievement(entry.Achievement)` for each match.
- **Stage 2 (`RecentKillHistory` and `CurrKillingSpree`):** Returns immediately (skipping Stages 2 and 3) if `WorldInfo`, `Globals`, or `PlayerStats` is `None`. Otherwise reads `BestSpree = PlayerStats.GetIntStat(STAT_PLAYER_KILLS_HIGHEST_SPREE, false)` and `Now = WorldInfo.TimeSeconds`, prepends a `WillowPlayerController.SpeedKillData` entry (`VictimName = EnemyName`, `VictimKillTime = Now`) at index `0` of `RecentKillHistory`, and truncates `RecentKillHistory` to at most **25** entries. If the post-insert length before truncation was `1` (first recorded kill) or `Now - RecentKillHistory[1].VictimKillTime < Globals.MaxTimeBetweenSpreeKills`, it increments `CurrKillingSpree` by `1` and updates `STAT_PLAYER_KILLS_HIGHEST_SPREE` on `PlayerStats` whenever `CurrKillingSpree > BestSpree`; otherwise (`Length >= 2` and elapsed `>= Globals.MaxTimeBetweenSpreeKills`) it resets `CurrKillingSpree = 1` without writing `STAT_PLAYER_KILLS_HIGHEST_SPREE`.
- **Stage 3 (Timed multi-kill `AUT_SpeedyKills` scan):** Walks every entry in `Globals.AchievementData` with `UnlockType == AUT_SpeedyKills` (10), computes `Cutoff = Now - float(entry.IntData)`, and splits `entry.StringData` at the first `"-"` (skipping entries with no `"-"` or a leading `"-"`): the prefix parses as decimal integer `RequiredCount` and the suffix is `TargetName`. Whenever `TargetName` matches `EnemyName` case-insensitively, it counts `RecentKillHistory` entries whose `VictimName` matches `EnemyName` case-insensitively and whose `VictimKillTime >= Cutoff`, calling `this.ClientUnlockAchievement(entry.Achievement)` whenever `Count >= RequiredCount`.

#### UnrealScript `WillowPlayerController.ClientUnlockAchievement(AchievementId)`
Disassembly of `WillowGame.WillowPlayerController.ClientUnlockAchievement` shows:
- Returns immediately on console split-screen secondary players, when `AchievementId <= 0` or `AchievementId >= 100`, when in state `PlayerLobby`, or when `OnlineSub == None` or `OnlineSub.PlayerInterface == None`.
- Otherwise calls `OnlineSub.PlayerInterface.UnlockAchievement(LocalPlayer.ControllerId, AchievementId)`.

**Approved Hub Ruling R2 (2026-12-05, decision `2026-12-05-04`, extending `2026-12-04-05`, Off only, `Reference` unchanged):** In headless Off (where no platform online/achievement subsystem is present), `ClientUnlockAchievement` either executes the cooked UnrealScript body (which naturally no-ops when `OnlineSub == None`) or acts as a logged headless presentation no-op when headless stand-ins are enabled (returning `LayerAbsent` when stand-ins are disabled; `ClientUnlockAchievement` produces no gameplay state change). Stages 1-3 (`RecentKillHistory`, `CurrKillingSpree`, `STAT_PLAYER_KILLS_ACTION_SKILL`, `STAT_PLAYER_KILLS_HIGHEST_SPREE`, and `AchievementData` matching) execute with full gameplay fidelity. Preflight declared fields and residency of `WorldInfo`, `SkillManager`, `PlayerClass`, `PlayerStats`, `Globals`, and `PlayerSkillTree` (only dereferencing objects needed for active stages) before the first write so an unmodeled `PlayerStats` storage refusal before Stage 1 stays write-free; if a Stage 1 `ClientUnlockAchievement` refusal, a Stage 2 `PlayerStats` refusal, or a Stage 3 `ClientUnlockAchievement` refusal triggers *after* an earlier stage has already mutated `PlayerStats`, `RecentKillHistory`, or `CurrKillingSpree`, surface the refusal with `after_partial_writes`.

---

## 4. Group 3: `hit/opinion.rs` (non-`WillowPawn` pawns, other `ITargetable` classes, and class objects)

Extends [NATIVE_IS_FRIENDLY.md](NATIVE_IS_FRIENDLY.md) sections 3 and 4.

### 4.1 Complete census of `ITargetable` implementers

A full package census across `Core.upk`, `Engine.upk`, `GearboxFramework.upk`, and `WillowGame.upk` shows that `Engine.ITargetable` is implemented by **exactly three** actor hierarchies:

1. **`Engine.Pawn` (and all 20 subclasses):**
   - `ITargetable.GetAllegiance()` returns `Pawn.Allegiance` on `Engine.Pawn`, `GamePawn`, `GearboxPawn`, `Vehicle`, `SVehicle`, `WillowVehicleBase`, `WillowVehicle` (and all vehicle subclasses), `WillowWeaponPawn`, `WillowPawn`, `WillowAIPawn`, `WillowPlayerPawn`, and `DeployableTurretActor`. None of these subclasses overrides `GetAllegiance()`.
   - `ITargetable.GetOpinion(Other)`:
     - On `Engine.Pawn` and every non-`WillowPawn` subclass (`Vehicle`, `SVehicle`, `WillowVehicleBase`, `WillowVehicle`, `WillowWeaponPawn`, `GamePawn`, `GearboxPawn`, `Scout`, `WillowScout`, `MatineePawn`): if `Pawn.Allegiance != None`, calls `Pawn.Allegiance.GetObjectOpinion(Other)`; otherwise returns `OPINION_Neutral` (1). No charm layer applies.
     - On `WillowPawn` and all its subclasses (`WillowAIPawn`, `WillowPlayerPawn`, `DeployableTurretActor`, `WillowAICranePawn`): runs the charm layer (`CharmedChild` / `CharmedParent`, `NATIVE_IS_FRIENDLY.md` section 2), then delegates to `Pawn.GetOpinion(Other)`.
2. **`WillowGame.WillowInteractiveObject` (and subclasses):**
   - `ITargetable.GetAllegiance()` returns `WillowInteractiveObject.Allegiance`.
   - `ITargetable.GetOpinion(Other)`: calls `GetAllegiance()`; if non-`None`, delegates to `Allegiance.GetObjectOpinion(Other)`; otherwise returns `OPINION_Neutral` (1).
3. **`WillowGame.WillowProjectile` (and subclasses):**
   - `ITargetable.GetAllegiance()` returns `WillowProjectile.Allegiance`.
   - `ITargetable.GetOpinion(Other)`: if `WillowProjectile.Allegiance != None`, delegates to `Allegiance.GetObjectOpinion(Other)`; otherwise returns `OPINION_Neutral` (1).

### 4.2 How `PawnAllegiance.GetObjectOpinion(Other)` resolves `Other`

`PawnAllegiance.GetObjectOpinion(Other)` (and `ConsidersObjectEnemy` / `ConsidersObjectFriendly` / `ConsidersObjectNeutral`) first queries `Other.QueryInterface(Engine.ITargetable)` and, when an `ITargetable` object is returned, takes `B = targetable.GetAllegiance()`. Because `ActorComponent.QueryInterface` forwards to `Owner` ([NATIVE_PAWN_AI_INTERFACE.md](NATIVE_PAWN_AI_INTERFACE.md) section 6), passing an `ActorComponent` (such as a `SkeletalMeshComponent`) whose `Owner` is a `Pawn`, `WillowInteractiveObject`, or `WillowProjectile` resolves through `Owner` to `Owner.Allegiance`, whereas a `Controller` does **not** forward `ITargetable` (`NATIVE_IS_FRIENDLY.md` section 4) and yields `B = None`. When `QueryInterface(Engine.ITargetable)` returns empty, it checks whether `Other` is an instance of `Engine.PawnAllegiance` (taking `B = Other` if so, else `B = None`). Finally, it calls `this.GetOpinion(B)`, which returns **`OPINION_Neutral` (1)** when `B` is `None` and otherwise applies the `SelfOpinion` / `MyOpinions` / `OtherOpinions` / `bForceAllOtherOpinions` / `DefaultOpinion` table (`NATIVE_IS_FRIENDLY.md` section 3).

### 4.3 Class objects passed as `Other`

A `Core.Class` object inherits `Object.QueryInterface` without implementing `ITargetable`, and a `Class` object is not an instance of `Engine.PawnAllegiance` (even `class'WillowAllegiance_Player'` is a `Class`, not a `PawnAllegiance` instance). Therefore `GetObjectOpinion` resolves `B = None` and returns **`OPINION_Neutral` (1)**, so `IsFriendly` returns **`false`**.

**Off implementer contract (`hit/opinion.rs:98,141,153`):**
- `other_arg` (`opinion.rs:98`): a non-`None` class reference resolves to `B = None` -> `OPINION_Neutral` (`IsFriendly == false`) instead of `NotRead`.
- `other_allegiance` (`opinion.rs:141,153`, pure read with residency checked only on dereferenced objects):
  - For any `Engine.Pawn` subclass (whether `WillowPawn` or non-`WillowPawn` such as `WillowVehicle` / `WillowWeaponPawn`), read `Pawn.Allegiance`.
  - For `WillowGame.WillowInteractiveObject` and `WillowGame.WillowProjectile`, read their `Allegiance` field.
  - For `Engine.ActorComponent` (when `Owner` is set), delegate via `QueryInterface(ITargetable)` / `Owner`'s rule (matching `NATIVE_PAWN_AI_INTERFACE.md` section 6).
  - For `Engine.PawnAllegiance`, return `Other` as the allegiance.
  - For any other object class (including `Engine.Controller`, plain `Actor`, `Object`, etc.), return no allegiance (`B = None` -> `OPINION_Neutral`).

---

## 5. Group 4: `pawn_interface.rs` (`WillowAIPawn.QueryInterface(IPlayerMaster)`)

Extends [NATIVE_PAWN_AI_INTERFACE.md](NATIVE_PAWN_AI_INTERFACE.md) section 3.

### 5.1 Native rule

`WillowAIPawn.QueryInterface(InterfaceClass)` guards against reentrancy per class by returning empty (`None`) immediately if `this` is already on `WillowAIPawn.QueryInterface`'s active recursion stack. Otherwise it pushes `this` onto that guard stack, runs `Super.QueryInterface(InterfaceClass)` (`Pawn`'s rule: own declared interfaces, then `Controller` or `DrivenVehicle.Controller` when `Controller` is `None`, then `Mesh`), and — only when `Super` returned empty, `WillowAIPawn.PlayerMaster` is non-`None`, and `InterfaceClass` is **exact** `WillowGame.IPlayerMaster` (exact class match, not a subclass or superclass) — forwards `PlayerMaster.QueryInterface(InterfaceClass)` and adopts its result before popping `this` from the guard stack. Because `WillowPlayerController` declares `IPlayerMaster` directly, forwarding through `QueryInterface` returns `PlayerMaster` when it is a `WillowPlayerController` while cleanly returning `None` for any non-`IPlayerMaster` object or cyclic reference back onto the active query stack.

### 5.2 Field identification (`WillowAIPawn.PlayerMaster`)

`NATIVE_PAWN_AI_INTERFACE.md` section 3 previously identified the fallback field as `PlayerMaster` "by its meaning; the layout tool does not place this class's fields exactly". Cross-checking `WillowAIPawn`'s class constructor and four independent native property getters (`GetExpLevel`, `GetAwesomeLevel`, `GetNumLevelUps`, and `IsInjured`) against the script-declared field list from `WillowGame.upk` shows consistent layout fit across all five accessors, identifying the `WillowAIPawn.QueryInterface` field as **`WillowAIPawn.PlayerMaster`** (`ObjectProperty` of `WillowPlayerController`) rather than `MasteredDisplayName`, `PlayerMasterPRI`, or `ThoughtlockMaster` (identified by layout fit, UNVERIFIED (fitted) until checked in the running game).

**Off implementer contract (`pawn_interface.rs:263`):** In `willow_ai_pawn_answer` (pure read, checking residency of `PlayerMaster` only when reached), after `Pawn`'s answer returns empty and the requested interface is exact `WillowGame.IPlayerMaster`, read `WillowAIPawn.PlayerMaster`; when non-`None`, forward the interface query to `PlayerMaster` while preserving the existing cycle guard, and when `None`, return empty (`None`).

---

## 6. Approved Hub rulings and synthetic test plan for implementers

### 6.1 Approved Hub rulings (2026-12-05, decision `2026-12-05-04`, extending `2026-12-04-05`, Off only)

- **Approved R1 (`WillowAIPawn.UpdatePlayThroughMaterial`, `MATERIAL_SLOTS`):** In headless Off, once the existing validation gates pass (`Mesh != None`, `AIPawnBalanceDefinition`, valid `PlayThroughs[idx]`, `MeshMaterial != None`), `UpdatePlayThroughMaterial` may no-op with one explicit diagnostic log line instead of refusing with `MATERIAL_SLOTS`, because the native writes only rendering material slots via `WillowEffectCoordinator` + `MeshComponent.SetMaterial` with zero gameplay state effects.
- **Approved R2 (`WillowPlayerController.NotifyKilledEnemy`, `ClientUnlockAchievement`):** In headless Off, `ClientUnlockAchievement` (UnrealScript, which checks that `OnlineSub` and `OnlineSub.PlayerInterface` are both non-`None` and otherwise returns) may either run the cooked UnrealScript with `OnlineSub == None` (natural no-op) or act as a logged headless presentation no-op, while keeping `RecentKillHistory`, `CurrKillingSpree`, `STAT_PLAYER_KILLS_ACTION_SKILL`, `STAT_PLAYER_KILLS_HIGHEST_SPREE`, and `AchievementData` matching exact.

### 6.2 Synthetic unit tests (using invented fixtures only)

1. **`combat_music.rs`:**
   - `ApplyGradeCustomizations` on a non-`Pawn` `Actor` returns `false`, logs nothing, runs zero behaviors.
   - `UpdatePlayThroughMaterial` with `MeshMaterial != None` (under approved R1) logs once and succeeds (returning `LayerAbsent` write-free when stand-ins are disabled); with `MeshMaterial == None` remains silent no-op.
   - `GetCombatMusicManager` with resident `CombatMusicManager` class constructs once, attaches `CombatMusicProperties`, returns cached instance on second call.
   - `PlayerDamagedByEnemy`: `bCausedByWorld = true` (from uncached/lazy CDO) returns without threat write; `bCausedByWorld = false` computes `CalculateThreat` with `PopulationMaster.MaxActorCost` clamping (`< 75 -> 0.75`, `75..100 -> raw`, `> 100 -> 1.0`) and `EnemyExpLevel - PlayerExpLevel` multipliers across `<= -5`, `-4..-1`, `0`, `+1..+4`, `>= +5`, then runs `AddThreat` (first threat sets `TimeOfNewCombatAction`, moratorium blocks positive and negative deltas when `elapsed <= MaxDurationOfThisMoratorium`, `bCombatMusicManagerEnabled = false` blocks positive delta only, `HighestThreatAllowed` upper clamp, `RequiredThreatValueIfTargeted` lower clamp when `TargetedPlayerStates` non-empty, `<= 0` resets `TimeOfNewCombatAction`, positive net increase accumulates into `UpdateThreatDelta`).
2. **`links34_tail.rs`:**
   - `GetDisplayNameAtGrade`: `InteractiveObjectBalanceDefinition` returns grade display name when non-empty, falls back to `DefaultDisplayName` when empty or out of bounds; `VehicleBalanceDefinition` returns grade display name or `""`; `WeaponBalanceDefinition` / `ItemBalanceDefinition` / `ClassModBalanceDefinition` log pure-virtual line and return `""`.
   - `AIPawnBalanceDefinition.GetDisplayNameAtGrade` at playthrough `>= 2`: matches `PathName()` case-insensitively in `PlayThroughThree`, caches `FixupAIPawnNameIndex` / `HasLookedUpFixupIndex`, returns fixup `DisplayName` when non-empty, and falls back to `PlayThroughs[clamped].DisplayName` when no fixup def is present, no entry matches, or fixup `DisplayName` is empty.
   - `NotifyKilledEnemy`: action skill active increments `STAT_PLAYER_KILLS_ACTION_SKILL` and checks `AUT_ActionSkillKill` against `PlayerClass.CharacterNameId.CharacterName`; `RecentKillHistory` prepends at index 0 and caps at 25; `CurrKillingSpree` increments within `MaxTimeBetweenSpreeKills` and updates `STAT_PLAYER_KILLS_HIGHEST_SPREE` high-water mark, resets to 1 when elapsed `>= MaxTimeBetweenSpreeKills`; `AUT_SpeedyKills` parses `Count-EnemyName` and matches case-insensitively within `IntData` seconds; a Stage 3 `ClientUnlockAchievement` `LayerAbsent` refusal after Stage 2 already updated `RecentKillHistory`/`CurrKillingSpree` carries `after_partial_writes`.
3. **`hit/opinion.rs`:**
   - Non-`WillowPawn` `Pawn` (`WillowVehicle`, `WillowWeaponPawn`) uses `Pawn.Allegiance` with no charm layer.
   - `WillowInteractiveObject` and `WillowProjectile` return their `Allegiance` for `Other` and delegate `GetOpinion(Other)` to `Allegiance.GetObjectOpinion(Other)` (else `OPINION_Neutral`).
   - Non-targetable `Actor` / `Object` and non-`None` class references return `OPINION_Neutral` (`IsFriendly == false`).
   - `ActorComponent` with `Pawn` / `WillowInteractiveObject` `Owner` resolves through `Owner` when `QueryInterface(ITargetable)` runs.
4. **`pawn_interface.rs`:**
   - `WillowAIPawn.QueryInterface(IPlayerMaster)` with `PlayerMaster = WillowPlayerController` returns `PlayerMaster` after `Pawn`'s steps decline; with `PlayerMaster = None` returns `None`; with a cycle back to the same `WillowAIPawn` breaks cleanly and returns `None`; with any interface other than exact `IPlayerMaster` does not consult `PlayerMaster`.

---

## 7. bl-sdk live-check plan (to confirm in the running game)

All rules above remain `UNVERIFIED` until a dedicated real-game bl-sdk session (with saves backed up and restored byte-identical afterwards) observes:

1. **Combat music (`CombatMusicManager`):**
   - Record `CombatMusicParams`, `ThePopulationMaster.MaxActorCost`, `CurrentThreatValue`, `TimeOfNewCombatAction`, `UpdateThreatDelta`, and `CombatMusicManagerState` immediately before and after a bullymong melee hit on Maya (varying enemy level delta and testing a `bCausedByWorld = true` damage type such as fall/kill-volume damage).
   - Observe `WorldInfo.GRI.MusicInfo.State` transitioning `MUSIC_PlayingAmbientMusic -> MUSIC_PlayingCombatMusicFull -> MUSIC_PlayingCombatMusicMid -> MUSIC_PlayingAmbientMusic` and check `MaxDurationOfThisMoratorium` gating.
2. **Playthrough material & grade customizations:**
   - Call `AIPawnBalanceDefinition.ApplyGradeCustomizations` on a non-`Pawn` actor and confirm `false` return with no error log.
   - Observe `WillowAIPawn.Mesh.Materials` before and after `UpdatePlayThroughMaterial` on a playthrough with a non-`None` `MeshMaterial`.
3. **Balance display names & `NotifyKilledEnemy`:**
   - Query `GetDisplayNameAtGrade` on an `InteractiveObjectBalanceDefinition` (valid grade with name, empty grade falling back to `DefaultDisplayName`, out-of-range grade), a `VehicleBalanceDefinition`, and a `WeaponBalanceDefinition`.
   - In Playthrough 3 (UVHM), confirm `FixupAIPawnNameIndex` / `HasLookedUpFixupIndex` caching on an `AIPawnBalanceDefinition` listed in `GD_GladiolusEnemyNames.FixupEnemyNames`.
   - Kill two enemies within `MaxTimeBetweenSpreeKills` (and a third after `MaxTimeBetweenSpreeKills`), plus one kill during Phaselock, and read `RecentKillHistory` (length <= 25, newest at index 0), `CurrKillingSpree`, `STAT_PLAYER_KILLS_ACTION_SKILL`, and `STAT_PLAYER_KILLS_HIGHEST_SPREE`.
4. **Opinion & `WillowAIPawn.QueryInterface(IPlayerMaster)`:**
   - Query `GetOpinion` / `IsFriendly` from Maya's pawn against a `WillowVehicle`, a `WillowInteractiveObject` (e.g., elemental barrel), a `WillowProjectile`, an unrelated `Actor`, and a `Class` object (`class'WillowAllegiance_Player'`), confirming `OPINION_Neutral` for non-targetable objects and classes.
   - Spawn/inspect a player-mastered `WillowAIPawn` (e.g., Axton turret `DeployableTurretActor` or Thoughtlocked enemy with `PlayerMaster` set) and call `QueryInterface(class'IPlayerMaster')`, confirming it returns `PlayerMaster` while `QueryInterface(class'IAIInterface')` still resolves through `Pawn`'s rule.
