# Combat music threat model, kill bookkeeping, balance names, allegiance opinion, and `WillowAIPawn` `IPlayerMaster` (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `ANALYST-COMBAT-MUSIC-KILL-BOOKKEEPING-AND-OPINION` (decision `2026-12-05-04`), the analyst half of the clean room: **this lane edits zero production code; a fresh implementer codes from this note alone.** Raw analysis output stays under ignored `local/analysis/combat_tail/`. This note is written in our own words as behaviour only: no decompiler output, pseudo-code, addresses, offsets, storage widths, or listing structure appear here. Field and enum names come from the installed cooked packages (`WillowGame.upk`, `GearboxFramework.upk`, `Engine.upk`, `Core.upk`). **Every rule below is UNVERIFIED in the running game** until checked with the bl-sdk live-check plan in section 7.

## 0. Scope and summary of all 12 closed `NotYet::NotRead` sites

This note closes all 12 remaining unread native sites across four Phase 4 `crates/ow-combat` modules:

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
| 3 | `hit/opinion.rs:98` | `Value::Class(Some(_))` passed as `Other` | A `Class` object inherits `Object.QueryInterface`, does not implement `ITargetable`, and is not an instance of `PawnAllegiance`, so `B = None` and opinion is `OPINION_Neutral` (`IsFriendly` returns `false`). | No |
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

**Off implementer contract (`combat_music.rs:233`):** Replace `NotYet::not_read(PAWN_QUERY, RECORD)` for `!is_a(vm, actor, "Engine.Pawn")?` with a clean `GradePlan::Answer` returning `answer = false` and `base_error = false`.

### 2.2 `MATERIAL_SLOTS`: `WillowAIPawn.UpdatePlayThroughMaterial()`

After the four gates already documented in `NATIVE_COMBAT_MUSIC_AND_AFTER.md` section 4 (`Mesh != None`, `BalanceDefinitionState.BalanceDefinition` is an `AIPawnBalanceDefinition`, current playthrough index in `0 .. PlayThroughs.Length`, and `PlayThroughs[idx].MeshMaterial != None`), the native runs:

1. **Coordinator gate:** fetches `WillowGlobals.TheEffectsCoordinator`. If `WillowGlobals == None` or `TheEffectsCoordinator == None`, returns immediately with no writes.
2. **Material array densification:** calls an effects-coordinator helper on `Mesh`. Because `Mesh` is a `SkeletalMeshComponent` (a `MeshComponent`), the helper checks whether `Mesh.Materials.Length < Mesh.GetNumElements()`. If so, for each index `i` from `0` to `Mesh.GetNumElements() - 1`, it queries `Mesh.GetMaterial(i)` and, when non-`None`, calls `Mesh.SetMaterial(i, mat)`.
3. **Base-material range lookup (`WillowEffectCoordinator.GetBaseMaterials`):** queries `num_elements = Mesh.GetNumElements()`. Computes `start_index = Mesh.Materials.Length - num_elements` when `num_elements < Mesh.Materials.Length`, otherwise `start_index = 0`.
4. **Override loop:** for each `i` from `start_index` to `Mesh.Materials.Length - 1`, calls `Mesh.SetMaterial(i, PlayThroughs[idx].MeshMaterial)`. `MeshComponent.SetMaterial(i, mat)` extends `Mesh.Materials` if needed, writes `Mesh.Materials[i] = mat` when the entry differs, and queues a deferred render-state reattach when attached.

This routine reads no gameplay state beyond the balance playthrough entry and mutates only rendering material slots on `Mesh`.

**Approved Hub Ruling R1 (2026-12-05, decision `2026-12-05-04`, extending `2026-12-04-05`, Off only, `Reference` unchanged):** In headless Off (where skeletal-mesh material slots, `GetNumElements()`, and `WillowEffectCoordinator` material overlays are presentation-only), once `WillowAIPawn.UpdatePlayThroughMaterial` passes its existing validation gates (`Mesh != None`, `AIPawnBalanceDefinition`, valid `PlayThroughs[idx]`, `MeshMaterial != None`), it returns `Ok(())` after emitting one explicit diagnostic log line when headless stand-ins are enabled (`LayerAbsent` when stand-ins are disabled) instead of refusing with `MATERIAL_SLOTS`.

### 2.3 `MANAGER_CLASS`: `WillowGameInfo.GetCombatMusicManager()`

When `GlobalCombatMusicManager == None`, the native:
1. Lazily resolves the native class `WillowGame.CombatMusicManager` (always registered in the live executable).
2. Constructs a new `WillowGame.CombatMusicManager` instance with `Outer = this` (the `WillowGameInfo` actor) and stores it in `GlobalCombatMusicManager`.
3. Fetches `WillowGlobals.TheGlobalsDefinition`. When both the new manager and `TheGlobalsDefinition` are non-`None`, writes `TheGlobalsDefinition.CombatMusicProperties` into `CombatMusicManager.CombatMusicParams`.
4. Returns `GlobalCombatMusicManager`.

`MANAGER_CLASS` in `combat_music.rs:305` is therefore a host class-residency boundary rather than an unread native branch.

**Off implementer contract (`combat_music.rs:305`):** Ensure `WillowGame.CombatMusicManager` (and `WillowGame.CombatMusicParameters`) are preloaded in the combat world/harness class table (or lazily loaded from the package store before constructing) so `manager_plan` finds the defined class layout. Keep the load-free preflight invariants intact.

### 2.4 `DAMAGE_DEFAULT`: `CombatMusicManager.PlayerDamagedByEnemy` CDO lookup

When `DamageType != None`, the native calls `Class.GetDefaultObject(false)` on the `DamageType` class:
- If the class's default object is not yet cached, `GetDefaultObject` recursively ensures the superclass default object exists, constructs and caches the class default object from cooked defaults, and runs native class default initialization.
- The native casts the default object to `Engine.DamageType` and returns early (without adding threat) when `bCausedByWorld` is `true`.

`DAMAGE_DEFAULT` in `combat_music.rs:468` is therefore a host CDO-materialization boundary.

**Off implementer contract (`combat_music.rs:468`):** Materialize or read the `DamageType` class's default `bCausedByWorld` value (walking superclasses if not overridden on the subclass, after validating that `bCausedByWorld` is declared as a `Bool` on `Engine.DamageType`), returning `Ok(false)` when `true` and continuing to threat calculation when `false`.

### 2.5 `THREAT_MODEL`: Full `CombatMusicManager` threat model and state machine

#### 2.5.1 `PlayerDamagedByEnemy(Player, Enemy, Damage, DamageType)`

- Note: the `Damage` float parameter is **not** read by the native.
- Gates (in order):
  1. `CombatMusicParams == None` or `Enemy == None` -> return (no-op).
  2. `DamageType != None` and `DamageType`'s default object has `bCausedByWorld == true` -> return (no-op).
- Body:
  1. `threat = CalculateThreat(Player, Enemy, CombatMusicParams.EnemyDamagesPlayerWeight)`.
  2. `AddThreat(threat)`.
- **No audio, Wwise, Kismet, or `GameReplicationInfo` calls occur inside `PlayerDamagedByEnemy`.** All side effects are pure state writes on `CombatMusicManager`.

#### 2.5.2 `CalculateThreat(Player, Enemy, BaseWeight)`

1. **Population-cost scaling:** fetches `GearboxEngineGlobals.ThePopulationMaster`. If `ThePopulationMaster != None`:
   - `raw_scale = (float)ThePopulationMaster.MaxActorCost * 0.01`
   - `scale = clamp(raw_scale, 0.75, 1.0)`
   - `weight = BaseWeight / scale`
   - If `ThePopulationMaster == None`, `weight = BaseWeight` unchanged.
2. **Player `IBalancedActor` resolution:** if `Player != None`:
   - If `Player` is a `WillowPlayerPawn`, candidate is `Player`.
   - Otherwise calls `Player.GetAVehicle()` (`this` for `Engine.Vehicle` and subclasses, else `None`).
   - Queries `IBalancedActor` on the candidate via `QueryInterface(IBalancedActor)`.
3. **Enemy `IBalancedActor` resolution:** `Enemy` is a `WillowMind` (`Controller`):
   - Reads `pawn = Enemy.Pawn`. If `pawn != None`:
     - If `pawn` is a `WillowPawn`, candidate is `pawn`.
     - Otherwise if `pawn.GetAVehicle()` is non-`None`, casts `Vehicle.Driver` to `WillowPawn` as candidate.
     - Queries `IBalancedActor` on the candidate via `QueryInterface(IBalancedActor)`.
4. **Level-difference multiplier:** if both `IBalancedActor` interfaces are non-`None`:
   - `diff = EnemyBalanced.GetExpLevel() - PlayerBalanced.GetExpLevel()`
   - Multiplies `weight` by the matching `CombatMusicParams` field:
     - `diff >= 5`: `EnemyThreatMultiplierWhenLevelIsPlus5`
     - `diff == 4`: `EnemyThreatMultiplierWhenLevelIsPlus4`
     - `diff == 3`: `EnemyThreatMultiplierWhenLevelIsPlus3`
     - `diff == 2`: `EnemyThreatMultiplierWhenLevelIsPlus2`
     - `diff == 1`: `EnemyThreatMultiplierWhenLevelIsPlus1`
     - `diff == 0`: `1.0` (unchanged)
     - `diff == -1`: `EnemyThreatMultiplierWhenLevelIsMinus1`
     - `diff == -2`: `EnemyThreatMultiplierWhenLevelIsMinus2`
     - `diff == -3`: `EnemyThreatMultiplierWhenLevelIsMinus3`
     - `diff == -4`: `EnemyThreatMultiplierWhenLevelIsMinus4`
     - `diff <= -5`: `EnemyThreatMultiplierWhenLevelIsMinus5`
5. If either `IBalancedActor` is absent, returns `weight` (population-scaled, no level multiplier).

#### 2.5.3 `AddThreat(Delta)`

Let `now = WorldInfo.TimeSeconds` and `prev = CurrentThreatValue`:
1. If `prev == 0.0` and `Delta > 0.0`: sets `TimeOfNewCombatAction = now`.
2. Gate: if `(Delta < 0.0 || bCombatMusicManagerEnabled)` **and** `(now - LastTimeMusicTimedOut > MaxDurationOfThisMoratorium)` (strict inequality):
   - `next = min(prev + Delta, CombatMusicParams.HighestThreatAllowed)`.
   - If `TargetedPlayerStates.Length > 0`: `next = max(next, CombatMusicParams.RequiredThreatValueIfTargeted)`.
   - `CurrentThreatValue = next`.
3. Floor: if `CurrentThreatValue <= 0.0`: sets `CurrentThreatValue = 0.0` and `TimeOfNewCombatAction = 0.0`.
4. Surge accumulator: if `CurrentThreatValue > prev`: adds `(CurrentThreatValue - prev)` to `UpdateThreatDelta`.

#### 2.5.4 Sibling `CombatMusicManager` methods (read for completeness)

- **`PlayerTargetedByEnemy(Player, Enemy)`** and **`PlayerPetTargetedByEnemy(Pet, Player, Enemy)`:**
  - `PlayerPetTargetedByEnemy` requires `Player != None` and sets `bIsPlayerPet = (Pet != None)`.
  - Requires `CombatMusicParams != None`, `Enemy != None`, and `Enemy.AIComp != None`.
  - Calls `EnemyTargetChanged(Enemy, true)` first to clear any previous entry for `Enemy`.
  - Checks whether `Enemy.AIComp` is awake/active (its active-state query). If inactive, inserts `(Enemy, Player, InitialThreat = 0.0, StoppedTargetingPlayerTime = 0.0, bIsPlayerPet)` into `TargetedPlayerStates` (deduplicated by `Enemy` pointer).
  - If active, computes `InitialThreat = CalculateThreat(Player, Enemy, Enemy.MyAIClass.CombatMusicTargetingThreat)`, inserts `(Enemy, Player, InitialThreat, 0.0, bIsPlayerPet)` into `TargetedPlayerStates`, calls `AddThreat(InitialThreat)`, and if `Enemy.MyAIClass != None && Enemy.MyAIClass.SpecialCombatMusicState != None`, sets `bHaveAddedEnemyWithCustomCombatMusic = true`.
- **`EnemyTargetChanged(Enemy, bForceRemove)`:**
  - Requires `CombatMusicParams != None` and `Enemy != None`.
  - Walks `TargetedPlayerStates`, pruning any entry with `Enemy == None`.
  - On matching `entry.Enemy == Enemy`: clears `entry.Player = None` and sets `entry.StoppedTargetingPlayerTime = now`. If `bForceRemove` is true, OR `Enemy` is dead/destroyed, OR `Enemy.AIComp == None`, OR `Enemy.AIComp` is inactive: calls `AddThreat(-entry.InitialThreat)` and removes the entry from `TargetedPlayerStates`. Otherwise leaves the entry to expire after `EnemyNotTargetingPlayerTimeout` in `Update()`.
- **`PlayerShieldDown(Player)`:**
  - Requires `CombatMusicParams != None` and `now - LastTimeAddedShieldDownThreat >= CombatMusicParams.TimeBetweenShieldDownThreats`.
  - Sets `LastTimeAddedShieldDownThreat = now` and calls `AddThreat(CombatMusicParams.ThreatFromShieldDown)`.
- **`Update()`** (periodic tick at `CombatMusicManagerUpdateFrequency`):
  1. Requires `CombatMusicParams != None`.
  2. Walks `TargetedPlayerStates`:
     - Prunes entries with `Enemy == None`, `Enemy.AIComp == None`, or `Enemy.MyAIClass == None`.
     - If an entry had `InitialThreat == 0.0` and `Enemy.AIComp` is now active: if `entry.Player == None`, removes the entry; otherwise computes `InitialThreat = CalculateThreat(entry.Player, entry.Enemy, Enemy.MyAIClass.CombatMusicTargetingThreat)` and calls `AddThreat(InitialThreat)`.
     - If `entry.InitialThreat != 0.0` and (`Enemy.AIComp` became inactive OR `Enemy` is dead/destroyed), OR if `entry.Player == None` and `now - entry.StoppedTargetingPlayerTime >= CombatMusicParams.EnemyNotTargetingPlayerTimeout`: calls `AddThreat(-entry.InitialThreat)` and removes the entry.
  3. If `TargetedPlayerStates.Length == 0` and `!bInDebugMode`: zeroes `CurrentThreatValue = 0.0`.
  4. Surge refresh: if `CurrentThreatValue > 0.0` and `CombatMusicParams.ThreatSurgeThreshold > 0.0` and `UpdateThreatDelta >= CombatMusicParams.ThreatSurgeThreshold`: sets `TimeOfNewCombatAction = now`.
  5. State-change delay hold: if `bChangingState` and `now - TimeOfLastStateChange < CombatMusicParams.StateChangeDelay`: returns early (preserving `UpdateThreatDelta`).
  6. Max-duration timeout: if `CombatMusicManagerState != CMMS_Idle` (2) and `now - TimeCombatMusicStarted >= MaxDurationOfThisCombatMusic`: sets `CurrentThreatValue = 0.0`, invokes the stop transition (which moves to `CMMS_Idle` and replicates `MUSIC_PlayingAmbientMusic`), records `LastTimeMusicTimedOut = now`, draws `MaxDurationOfThisMoratorium` uniformly in `[MinTimeBeforeCombatMusicStartsAgain, MaxTimeBeforeCombatMusicStartsAgain]` via C-runtime `rand()`, clears `UpdateThreatDelta = 0.0`, and returns.
  7. Decay: `CurrentThreatValue = max(0.0, CurrentThreatValue - CombatMusicParams.CombatMusicManagerUpdateFrequency * CombatMusicParams.ThreatLevelSubtractedPerSecond)`.
  8. State machine (`ECombatMusicManagerState`: `CMMS_Playing = 0`, `CMMS_VolumeFading = 1`, `CMMS_Idle = 2`; each transition uses a two-phase `bChangingState` debounce where the first call sets `bChangingState = true` and `TimeOfLastStateChange = now`, and the second call after `StateChangeDelay` commits the new state):
     - From `CMMS_Playing` (0): if `CurrentThreatValue <= MediumThreatThreshholdValue`, enters `CMMS_VolumeFading` (`MUSIC_PlayingCombatMusicMid`); else if `CurrentThreatValue > NoThreatThressholdValue`, stays in `CMMS_Playing` (if `bHaveAddedEnemyWithCustomCombatMusic`, refreshes `MUSIC_PlayingCombatMusicFull` and clears the flag) and clears `bChangingState`; else transitions to `CMMS_Idle` (`MUSIC_PlayingAmbientMusic`).
     - From `CMMS_VolumeFading` (1): if `CurrentThreatValue >= FullThreatThreshholdValue`, returns to `CMMS_Playing` (`MUSIC_PlayingCombatMusicFull`); else if `CurrentThreatValue <= NoThreatThressholdValue`, transitions to `CMMS_Idle` (`MUSIC_PlayingAmbientMusic`).
     - From `CMMS_Idle` (2): if `CurrentThreatValue >= FullThreatThreshholdValue` and `now - TimeOfNewCombatAction <= CombatMusicParams.TimeAllowedToReachFullThreat`, transitions to `CMMS_Playing` (`MUSIC_PlayingCombatMusicFull`), records `TimeCombatMusicStarted = now`, draws `MaxDurationOfThisCombatMusic` uniformly in `[MinLongestTimeCombatMusicPlays, MaxLongestTimeCombatMusicPlays]`, and activates every `WillowSeqEvent_CombatMusicStarted` Kismet event in the current level sequence.
  9. Always clears `UpdateThreatDelta = 0.0` before returning (except on the early `StateChangeDelay` hold).
- **Music replication (`GameReplicationInfo.MusicInfo`, `MusicTrackDataStructures.MusicStateInfo`):**
  - Maps the requested `EMusicState` (`0 = MUSIC_PlayingAmbientMusic`, `1 = MUSIC_PlayingCustomAmbientMusic`, `2 = MUSIC_PlayingCombatMusicFull`, `3 = MUSIC_PlayingCombatMusicMid`, `4 = MUSIC_PlayingBossMusic`, `5 = MUSIC_PlayingCustomCombatMusic`):
    - If `bBossFightActive` is true, overrides state to `MUSIC_PlayingBossMusic` (4).
    - If state is `MUSIC_PlayingAmbientMusic` (0) and the active region/level specifies a custom ambient `AkState`, upgrades to `MUSIC_PlayingCustomAmbientMusic` (1) with `CustomAmbientMusicAkState`.
    - If state is `MUSIC_PlayingCombatMusicFull` (2) and any tracked enemy in `TargetedPlayerStates` has `Enemy.MyAIClass.SpecialCombatMusicState != None`, picks the highest `SpecialCombatMusicPriority` (breaking ties by higher `AkState` reference) and upgrades to `MUSIC_PlayingCustomCombatMusic` (5) with `CustomCombatMusicAkState`.
  - When `WorldInfo.GRI != None` and any of `MusicInfo.State`, `MusicInfo.CustomCombatMusicAkState`, or `MusicInfo.CustomAmbientMusicAkState` changed, writes all three fields on `WorldInfo.GRI.MusicInfo` and marks `GRI.bNetDirty = true`.

**Off implementer contract (`combat_music.rs:512`):** `PlayerDamagedByEnemy` can now run the real `CalculateThreat` + `AddThreat` rules directly in Off (updating `CurrentThreatValue`, `TimeOfNewCombatAction`, and `UpdateThreatDelta`, with zero audio/rendering dependency), retiring the `THREAT_MODEL` `NotRead` refusal. Keep `ThreatModelNoOp` only if tests/harnesses explicitly opt into it.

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

When `AIPawnBalanceDefinition.GetDisplayNameAtGrade` runs (ignoring `GradeIndex`):

1. **Fixup-table lookup (`BalanceModifierDefinition.GetNewAIPawnNamesForThisPlayThrough()`):**
   - Resolves the current world's local primary player (`LocalPlayer` index 0) and calls `WillowPlayerController.GetCurrentPlaythrough()`.
   - Only when that playthrough is `>= 2` (Playthrough 3 / UVHM or above), looks up `WillowGlobals.PlayThroughBasedBalanceModifiers` for playthrough index `2` (via `WillowGlobals.GetBalanceModifierForPlaythrough(2)`) and returns its `NewAIPawnNamesForThisPlayThrough` (`DownloadableFixupAIPawnNamesDefinition`, e.g., `GD_GladiolusEnemyNames.FixupEnemyNames` when the UVHM DLC package is resident; `None` otherwise).
   - When playthrough `< 2` or no playthrough-2 modifier or fixup definition exists, returns `None`.
2. **Cached name match on the balance definition:**
   - If the fixup definition is non-`None`:
     - If `this.HasLookedUpFixupIndex == 0`: computes `this.PathName()` (the full object path of the `AIPawnBalanceDefinition` instance), linearly scans `FixupDef.PlayThroughThree` (`Array<AIPawnPlaythroughThreeData>`) comparing `entry.AIPawnBalanceDefinitionFullObjectName` case-insensitively (`_wcsicmp`) against `this.PathName()`, stores the first matching index (or `-1` if no match) into `this.FixupAIPawnNameIndex`, and sets `this.HasLookedUpFixupIndex = 1`.
     - If `0 <= this.FixupAIPawnNameIndex < FixupDef.PlayThroughThree.Length` and `FixupDef.PlayThroughThree[FixupAIPawnNameIndex].DisplayName` is non-empty (`!= ""`): returns that `DisplayName` directly.
3. **Fallback:** if no fixup definition was found, no entry matched (`FixupAIPawnNameIndex < 0`), or the matched fixup `DisplayName` is empty, falls through to the existing `PlayThroughs[min(playthrough, PlayThroughs.Length - 1)].DisplayName` path (returning `""` when `PlayThroughs` is empty or the clamped index is `< 0`).

**Off implementer contract (`links34_tail.rs:176`):** Implement steps 1-3 above, updating `HasLookedUpFixupIndex` and `FixupAIPawnNameIndex` on the `AIPawnBalanceDefinition` when a fixup definition is active, and falling through to `PlayThroughs` when none is resident or no match exists. Validate declarations of `HasLookedUpFixupIndex` (byte), `FixupAIPawnNameIndex` (int), and `PlayThroughThree` (array of structs with `AIPawnBalanceDefinitionFullObjectName` and `DisplayName` strings) before writing.

### 3.3 `KILL_BOOKKEEPING`: `WillowPlayerController.NotifyKilledEnemy(EnemyName)`

`WillowPlayerController.NotifyKilledEnemy` executes three sequential stages:

#### Stage 1: Action-skill kill stat and `AUT_ActionSkillKill` achievements
1. Resolves `SkillManager = WorldInfo.Game.GetSkillManager()` (on `WillowGameInfo`; `None` if `WorldInfo == None` or `WorldInfo.Game` is not a `WillowGameInfo`) and `Globals = WillowGlobals.TheGlobalsDefinition`.
2. Gates on all five being non-`None`: `SkillManager`, `PlayerClass`, `PlayerStats`, `Globals`, and `PlayerSkillTree`.
3. Asks `ActionSkill = PlayerSkillTree.GetActionSkill()` and tests `SkillManager.IsSkillActive(this, ActionSkill)` (active when `SkillManager`'s active-skill list contains an entry whose skill definition equals `ActionSkill`, whose instigator equals `this`, and whose active state is non-zero).
4. Only when active:
   - Increments `PlayerStats` integer stat `STAT_PLAYER_KILLS_ACTION_SKILL` by `1`.
   - Reads the updated lifetime total `NewTotal = PlayerStats.GetIntStat(STAT_PLAYER_KILLS_ACTION_SKILL, false)`.
   - Reads `CharacterName = PlayerClass.CharacterNameId.CharacterName` (empty string if `PlayerClass.CharacterNameId == None`).
   - Calls `UnlockAchievementIfConditionsMet(AUT_ActionSkillKill, CharacterName, NewTotal, bCheckGreaterOrEqual = true, bRequireBothStringAndInt = true, bCheckLessOrEqual = false)`:
     - Scans `Globals.AchievementData` (`Array<AchievementUnlockData>`, each having `UnlockType`, `Achievement`, `StringData`, `IntData`).
     - Selects entries with `Achievement != 0`, `UnlockType == AUT_ActionSkillKill` (7), non-empty `StringData` matching `CharacterName` case-insensitively, AND `IntData >= 1` with `NewTotal >= IntData`.
     - For each matching entry, calls `this.ClientUnlockAchievement(entry.Achievement)`.

#### Stage 2: `RecentKillHistory` and `CurrKillingSpree`
1. Gates on `WorldInfo != None`, `Globals != None`, and `PlayerStats != None`. If any is `None`, returns immediately (skipping Stages 2 and 3).
2. Reads `BestSpree = PlayerStats.GetIntStat(STAT_PLAYER_KILLS_HIGHEST_SPREE, false)` and `Now = WorldInfo.TimeSeconds`.
3. Prepends a new `WillowPlayerController.SpeedKillData` element at index `0` of `RecentKillHistory`:
   - `VictimName = EnemyName`
   - `VictimKillTime = Now`
4. Caps `RecentKillHistory` at **25** entries: if `RecentKillHistory.Length > 25`, removes all elements from index `25` onward.
5. Updates `CurrKillingSpree`:
   - If the post-insert length before truncation was `1` (first recorded kill), **or** `Now - RecentKillHistory[1].VictimKillTime < Globals.MaxTimeBetweenSpreeKills`:
     - Increments `CurrKillingSpree = CurrKillingSpree + 1`.
     - If `CurrKillingSpree > BestSpree`: writes `PlayerStats.SetIntStat(STAT_PLAYER_KILLS_HIGHEST_SPREE, CurrKillingSpree, false)`.
   - Otherwise (`Length >= 2` and `Now - RecentKillHistory[1].VictimKillTime >= Globals.MaxTimeBetweenSpreeKills`):
     - Resets `CurrKillingSpree = 1` (does **not** write `STAT_PLAYER_KILLS_HIGHEST_SPREE`).

#### Stage 3: Timed multi-kill (`AUT_SpeedyKills`) achievement scan
Iterates every entry in `Globals.AchievementData` where `entry.UnlockType == AUT_SpeedyKills` (10):
1. Computes `Cutoff = Now - (float)entry.IntData`.
2. Finds the first `"-"` character in `entry.StringData`. If absent or at index `0`, skips the entry.
3. Splits around that `"-"`:
   - `RequiredCount = atoi(prefix)` (decimal integer parsed from characters before `"-"`).
   - `TargetName = suffix` (characters after `"-"`).
4. If `TargetName` matches `EnemyName` case-insensitively:
   - Counts entries in `RecentKillHistory` whose `VictimName` matches `EnemyName` case-insensitively **and** whose `VictimKillTime >= Cutoff`.
   - If `Count >= RequiredCount`: calls `this.ClientUnlockAchievement(entry.Achievement)`.

#### UnrealScript `WillowPlayerController.ClientUnlockAchievement(AchievementId)`
Disassembly of `WillowGame.WillowPlayerController.ClientUnlockAchievement` shows:
- Returns immediately on console split-screen secondary players, when `AchievementId <= 0` or `AchievementId >= 100`, when in state `PlayerLobby`, or when `OnlineSub == None` or `OnlineSub.PlayerInterface == None`.
- Otherwise calls `OnlineSub.PlayerInterface.UnlockAchievement(LocalPlayer.ControllerId, AchievementId)`.

**Approved Hub Ruling R2 (2026-12-05, decision `2026-12-05-04`, extending `2026-12-04-05`, Off only, `Reference` unchanged):** In headless Off (where no platform online/achievement subsystem is present), `ClientUnlockAchievement` either executes the cooked UnrealScript body (which naturally no-ops when `OnlineSub == None`) or acts as a logged headless presentation no-op when headless stand-ins are enabled (`LayerAbsent` when stand-ins are disabled; `ClientUnlockAchievement` produces no gameplay state change). Stages 1-3 (`RecentKillHistory`, `CurrKillingSpree`, `STAT_PLAYER_KILLS_ACTION_SKILL`, `STAT_PLAYER_KILLS_HIGHEST_SPREE`, and `AchievementData` matching) execute with full gameplay fidelity; if `PlayerStats` is a non-`None` `WillowBaseStats` whose native stat storage is not yet modeled in Off, keep an explicit `NotYet` at the `PlayerStats` storage read/write boundary rather than fabricating stat values.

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

`PawnAllegiance.GetObjectOpinion(Other)` (and `ConsidersObjectEnemy` / `ConsidersObjectFriendly` / `ConsidersObjectNeutral`) resolves the second allegiance `B` as follows:
1. Calls `Other.QueryInterface(Engine.ITargetable)`.
2. If that returns an `ITargetable` object, `B = targetable.GetAllegiance()`.
   - Note: because `ActorComponent.QueryInterface` forwards to `Owner` ([NATIVE_PAWN_AI_INTERFACE.md](NATIVE_PAWN_AI_INTERFACE.md) section 6), passing an `ActorComponent` (such as a `SkeletalMeshComponent`) whose `Owner` is a `Pawn`, `WillowInteractiveObject`, or `WillowProjectile` resolves through `Owner` to `Owner.Allegiance`. Passing a `Controller` does **not** forward `ITargetable` (`NATIVE_IS_FRIENDLY.md` section 4), so a `Controller` produces `B = None`.
3. Otherwise (no `ITargetable` interface), casts `Other` to `Engine.PawnAllegiance`: if `Other` is an instance of `PawnAllegiance`, `B = Other`; otherwise `B = None`.
4. Calls `this.GetOpinion(B)`:
   - When `B == None`, returns **`OPINION_Neutral` (1)**.
   - Otherwise applies the existing `SelfOpinion` / `MyOpinions` / `OtherOpinions` / `bForceAllOtherOpinions` / `DefaultOpinion` table (`NATIVE_IS_FRIENDLY.md` section 3).

### 4.3 Class objects (`Value::Class(Some(_))`) passed as `Other`

A `Core.Class` object inherits `Object.QueryInterface` without implementing `ITargetable`, and a `Class` object is not an instance of `Engine.PawnAllegiance` (even `class'WillowAllegiance_Player'` is a `Class`, not a `PawnAllegiance` instance). Therefore `GetObjectOpinion` resolves `B = None` and returns **`OPINION_Neutral` (1)**, so `IsFriendly` returns **`false`**.

**Off implementer contract (`hit/opinion.rs:98,141,153`):**
- `other_arg` (`opinion.rs:98`): `Value::Class(Some(_))` resolves to `B = None` -> `OPINION_Neutral` (`IsFriendly == false`) instead of `NotRead`.
- `other_allegiance` (`opinion.rs:141,153`):
  - For any `Engine.Pawn` subclass (whether `WillowPawn` or non-`WillowPawn` such as `WillowVehicle` / `WillowWeaponPawn`), read `Pawn.Allegiance`.
  - For `WillowGame.WillowInteractiveObject` and `WillowGame.WillowProjectile`, read their `Allegiance` field.
  - For `Engine.ActorComponent` (when `Owner` is set), delegate via `QueryInterface(ITargetable)` / `Owner`'s rule (matching `NATIVE_PAWN_AI_INTERFACE.md` section 6).
  - For `Engine.PawnAllegiance`, return `Some(other)`.
  - For any other object class (including `Engine.Controller`, plain `Actor`, `Object`, etc.), return `Ok(None)` (`B = None` -> `OPINION_Neutral`).

---

## 5. Group 4: `pawn_interface.rs` (`WillowAIPawn.QueryInterface(IPlayerMaster)`)

Extends [NATIVE_PAWN_AI_INTERFACE.md](NATIVE_PAWN_AI_INTERFACE.md) section 3.

### 5.1 Native rule

`WillowAIPawn.QueryInterface(InterfaceClass)` executes:
1. **Per-class reentrancy guard:** checks whether `this` is already present on `WillowAIPawn.QueryInterface`'s active recursion stack. If present, returns empty (`None`) immediately to break cycles.
2. **Push and delegate to `Pawn`:** pushes `this` onto the guard stack and calls `Super.QueryInterface(InterfaceClass)` (`Pawn`'s rule: own declared interfaces -> `Controller` (or `DrivenVehicle.Controller` only when `Controller == None`) -> `Mesh`).
3. **`IPlayerMaster` fallback:** only when `Super` returned empty **and** `WillowAIPawn.PlayerMaster != None` **and** `InterfaceClass` is **exact** `WillowGame.IPlayerMaster` (pointer equality with `IPlayerMaster`'s class, not a subclass or superclass):
   - Calls `PlayerMaster.QueryInterface(InterfaceClass)` and adopts its result.
   - Note: `WillowPlayerController` declares `IPlayerMaster` directly, so when `PlayerMaster` is a `WillowPlayerController`, `PlayerMaster.QueryInterface(IPlayerMaster)` returns `PlayerMaster`. Because it forwards through `QueryInterface` rather than returning `PlayerMaster` blindly, a non-`IPlayerMaster` object (or a cyclic reference back to an object already on the active query stack) cleanly returns `None`.
4. **Pop and return:** pops `this` from the guard stack and returns the result.

### 5.2 Field identification (`WillowAIPawn.PlayerMaster`)

`NATIVE_PAWN_AI_INTERFACE.md` section 3 previously identified the fallback field as `PlayerMaster` "by its meaning; the layout tool does not place this class's fields exactly". Cross-checking `WillowAIPawn`'s class constructor and four independent native property getters (`GetExpLevel`, `GetAwesomeLevel`, `GetNumLevelUps`, and `IsInjured`) against the script-declared field list from `WillowGame.upk` shows consistent layout fit across all five accessors, identifying the `WillowAIPawn.QueryInterface` field as **`WillowAIPawn.PlayerMaster`** (`ObjectProperty` of `WillowPlayerController`) rather than `MasteredDisplayName`, `PlayerMasterPRI`, or `ThoughtlockMaster` (identified by layout fit, UNVERIFIED (fitted) until checked in the running game).

**Off implementer contract (`pawn_interface.rs:263`):** In `willow_ai_pawn_answer`, after `pawn_answer(vm, pawn, iface)?` returns `Ok(None)`, when `is_interface(vm, iface, PLAYER_MASTER_INTERFACE)?` is true, read `WillowAIPawn.PlayerMaster` (`field(vm, pawn, "PlayerMaster")?`); if `Some(master)`, forward via `ask(vm, master, iface, "its PlayerMaster")?` (preserving the existing cycle guard); if `None`, return `Ok(None)`.

---

## 6. Approved Hub rulings and synthetic test plan for implementers

### 6.1 Approved Hub rulings (2026-12-05, decision `2026-12-05-04`, extending `2026-12-04-05`, Off only)

- **Approved R1 (`WillowAIPawn.UpdatePlayThroughMaterial`, `MATERIAL_SLOTS`):** In headless Off, once the existing validation gates pass (`Mesh != None`, `AIPawnBalanceDefinition`, valid `PlayThroughs[idx]`, `MeshMaterial != None`), `UpdatePlayThroughMaterial` may no-op with one explicit diagnostic log line instead of refusing with `MATERIAL_SLOTS`, because the native writes only rendering material slots via `WillowEffectCoordinator` + `MeshComponent.SetMaterial` with zero gameplay state effects.
- **Approved R2 (`WillowPlayerController.NotifyKilledEnemy`, `ClientUnlockAchievement`):** In headless Off, `ClientUnlockAchievement` (UnrealScript, which checks `OnlineSub != None && OnlineSub.PlayerInterface != None` and otherwise returns) may either run the cooked UnrealScript with `OnlineSub == None` (natural no-op) or act as a logged headless presentation no-op, while keeping `RecentKillHistory`, `CurrKillingSpree`, `STAT_PLAYER_KILLS_ACTION_SKILL`, `STAT_PLAYER_KILLS_HIGHEST_SPREE`, and `AchievementData` matching exact.

### 6.2 Synthetic unit tests (using invented fixtures only)

1. **`combat_music.rs`:**
   - `ApplyGradeCustomizations` on a non-`Pawn` `Actor` returns `false`, logs nothing, runs zero behaviors.
   - `UpdatePlayThroughMaterial` with `MeshMaterial != None` (under approved R1) logs once and returns `Ok(())`; with `MeshMaterial == None` remains silent no-op.
   - `GetCombatMusicManager` with resident `CombatMusicManager` class constructs once, attaches `CombatMusicProperties`, returns cached instance on second call.
   - `PlayerDamagedByEnemy`: `bCausedByWorld = true` (from uncached/lazy CDO) returns without threat write; `bCausedByWorld = false` computes `CalculateThreat` with `PopulationMaster.MaxActorCost` clamping (`< 75 -> 0.75`, `75..100 -> raw`, `> 100 -> 1.0`) and `EnemyExpLevel - PlayerExpLevel` multipliers across `<= -5`, `-4..-1`, `0`, `+1..+4`, `>= +5`, then runs `AddThreat` (first threat sets `TimeOfNewCombatAction`, moratorium blocks positive and negative deltas when `elapsed <= MaxDurationOfThisMoratorium`, `bCombatMusicManagerEnabled = false` blocks positive delta only, `HighestThreatAllowed` upper clamp, `RequiredThreatValueIfTargeted` lower clamp when `TargetedPlayerStates` non-empty, `<= 0` resets `TimeOfNewCombatAction`, positive net increase accumulates into `UpdateThreatDelta`).
2. **`links34_tail.rs`:**
   - `GetDisplayNameAtGrade`: `InteractiveObjectBalanceDefinition` returns grade display name when non-empty, falls back to `DefaultDisplayName` when empty or out of bounds; `VehicleBalanceDefinition` returns grade display name or `""`; `WeaponBalanceDefinition` / `ItemBalanceDefinition` / `ClassModBalanceDefinition` log pure-virtual line and return `""`.
   - `AIPawnBalanceDefinition.GetDisplayNameAtGrade` at playthrough `>= 2`: matches `PathName()` case-insensitively in `PlayThroughThree`, caches `FixupAIPawnNameIndex` / `HasLookedUpFixupIndex`, returns fixup `DisplayName` when non-empty, and falls back to `PlayThroughs[clamped].DisplayName` when no fixup def is present, no entry matches, or fixup `DisplayName` is empty.
   - `NotifyKilledEnemy`: action skill active increments `STAT_PLAYER_KILLS_ACTION_SKILL` and checks `AUT_ActionSkillKill` against `PlayerClass.CharacterNameId.CharacterName`; `RecentKillHistory` prepends at index 0 and caps at 25; `CurrKillingSpree` increments within `MaxTimeBetweenSpreeKills` and updates `STAT_PLAYER_KILLS_HIGHEST_SPREE` high-water mark, resets to 1 when elapsed `>= MaxTimeBetweenSpreeKills`; `AUT_SpeedyKills` parses `Count-EnemyName` and matches case-insensitively within `IntData` seconds.
3. **`hit/opinion.rs`:**
   - Non-`WillowPawn` `Pawn` (`WillowVehicle`, `WillowWeaponPawn`) uses `Pawn.Allegiance` with no charm layer.
   - `WillowInteractiveObject` and `WillowProjectile` return their `Allegiance` for `Other` and delegate `GetOpinion(Other)` to `Allegiance.GetObjectOpinion(Other)` (else `OPINION_Neutral`).
   - Non-targetable `Actor` / `Object` and `Value::Class(Some(_))` return `OPINION_Neutral` (`IsFriendly == false`).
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
