## 2026-12-04: Record combat music, kill bookkeeping, balance names, allegiance opinion, and `WillowAIPawn` `IPlayerMaster` analysis

AI-assisted (Antigravity / Gemini 4 Neon). Lane `ANALYST-COMBAT-MUSIC-KILL-BOOKKEEPING-AND-OPINION`, analyst only. Docs
only: no code, no dependency, and no bounds check changed. Placeholder decision number `NNN` (pending Hub numbering).

- **Why:** Four Phase 4 `crates/ow-combat` modules still contained 12 `NotYet::NotRead` sites blocking clean Off
  execution: `combat_music.rs` (`PAWN_QUERY`, `MATERIAL_SLOTS`, `MANAGER_CLASS`, `DAMAGE_DEFAULT`, `THREAT_MODEL`),
  `links34_tail.rs` (`OTHER_BALANCE`, `NAME_FIXUP`, `KILL_BOOKKEEPING`), `hit/opinion.rs` (non-`WillowPawn`
  `Engine.Pawn` subclasses, non-pawn / non-`PawnAllegiance` / non-`Controller` `Other`, and `Value::Class`), and
  `pawn_interface.rs` (`WillowAIPawn.QueryInterface(IPlayerMaster)`).
- **What:**
  - new clean-room behaviour note `docs/verification/NATIVE_COMBAT_MUSIC_KILL_BOOKKEEPING_AND_OPINION.md`;
  - "Read since (2026-12-04, UNVERIFIED in game)" cross-pointers in `docs/verification/NATIVE_COMBAT_MUSIC_AND_AFTER.md`,
    `docs/verification/NATIVE_LINKS_3_4_TAIL.md`, `docs/verification/NATIVE_IS_FRIENDLY.md`, and
    `docs/verification/NATIVE_PAWN_AI_INTERFACE.md`;
  - concise updates to `docs/verification/NATIVE_INDEX.md` and a docs-only row in `docs/verification/GATES.md`.
- **Evidence:** cooked-package census of `Core.upk`, `Engine.upk`, `GearboxFramework.upk`, and `WillowGame.upk` (all 8
  `BaseBalanceDefinition` subclasses, all 21 `Engine.Pawn` subclasses, all `ITargetable` implementers, and cooked enum
  values), `research/script_disasm.py` disassembly of `WillowPlayerController.ClientUnlockAchievement`,
  `tools/ghidra/class_layout.py`, and headless read-only Ghidra 12.1.4 readings under `tools/ue_lock.ps1`. Raw output
  stays under ignored `local/analysis/combat_tail/`.
- **Findings** (all UNVERIFIED in game):
  - **`combat_music.rs`:** `AIPawnBalanceDefinition.ApplyGradeCustomizations` queries `Actor.GetAPawn()` (`Pawn` and
    subclasses return self; non-`Pawn` actors return `None` -> `false` cleanly). `WillowAIPawn.UpdatePlayThroughMaterial`
    gates on `WillowGlobals.TheEffectsCoordinator`, densifies `Mesh.Materials` to `Mesh.GetNumElements()`, computes
    `StartIndex = max(0, Mesh.Materials.Length - Mesh.GetNumElements())`, and writes `MeshMaterial` via
    `Mesh.SetMaterial` (pure rendering mutation). `MANAGER_CLASS` and `DAMAGE_DEFAULT` are host residency/CDO
    materialization boundaries (`WillowGame.CombatMusicManager` is a native class; `GetDefaultObject(false)` lazily
    builds the `DamageType` CDO). `CombatMusicManager.PlayerDamagedByEnemy` computes `CalculateThreat` (dividing
    `EnemyDamagesPlayerWeight` by `clamp(PopulationMaster.MaxActorCost * 0.01, 0.75, 1.0)` and applying the
    `EnemyExpLevel - PlayerExpLevel` multiplier table via `IBalancedActor`) and calls `AddThreat` (pure state writes on
    `CurrentThreatValue`, `TimeOfNewCombatAction`, `UpdateThreatDelta`; zero audio calls). `Update()` drives
    `ECombatMusicManagerState`, `WorldInfo.GRI.MusicInfo` (`EMusicState` + custom `AkState`), and
    `WillowSeqEvent_CombatMusicStarted`.
  - **`links34_tail.rs`:** `BaseBalanceDefinition.GetDisplayNameAtGrade` is shared across `Base`, `Inventory`, `Weapon`,
    `MissionWeapon`, `Item`, and `ClassMod` balance classes (pure-virtual log + `""`);
    `InteractiveObjectBalanceDefinition` reads `Grades[GradeIndex].GradeModifiers.DisplayName` falling back to
    `DefaultDisplayName`; `VehicleBalanceDefinition` reads `Grades[GradeIndex].GradeModifiers.DisplayName` (else `""`).
    `AIPawnBalanceDefinition` at playthrough `>= 2` calls
    `BalanceModifierDefinition.GetNewAIPawnNamesForThisPlayThrough()`, matches `this.PathName()` case-insensitively
    against `PlayThroughThree[*].AIPawnBalanceDefinitionFullObjectName`, caches `FixupAIPawnNameIndex` /
    `HasLookedUpFixupIndex`, and returns non-empty `DisplayName` (else falls through to `PlayThroughs`).
    `WillowPlayerController.NotifyKilledEnemy` executes three stages: (1) active action-skill kill increments
    `STAT_PLAYER_KILLS_ACTION_SKILL` and checks `AUT_ActionSkillKill` against `PlayerClass.CharacterNameId.CharacterName`;
    (2) prepends `SpeedKillData` to `RecentKillHistory` (capped at 25), updates `CurrKillingSpree` against
    `GlobalsDefinition.MaxTimeBetweenSpreeKills`, and updates `STAT_PLAYER_KILLS_HIGHEST_SPREE`; (3) scans
    `GlobalsDefinition.AchievementData` for `AUT_SpeedyKills` (`Count-EnemyName` within `IntData` seconds) and invokes
    `ClientUnlockAchievement`.
  - **`hit/opinion.rs`:** `Engine.Pawn` (all subclasses), `WillowInteractiveObject`, and `WillowProjectile` are the sole
    three `ITargetable` actor hierarchies; non-`WillowPawn` pawns inherit `Pawn.Allegiance` / `Pawn.GetOpinion` with no
    charm layer; `WillowInteractiveObject` and `WillowProjectile` read their `Allegiance` field and delegate `GetOpinion`
    to `Allegiance.GetObjectOpinion`; `Class` objects and other non-targetable / non-`PawnAllegiance` objects resolve
    `B = None` -> `OPINION_Neutral`.
  - **`pawn_interface.rs`:** `WillowAIPawn.QueryInterface` is reentrancy-guarded on `this`, runs `Pawn`'s rule first,
    and for exact `WillowGame.IPlayerMaster` forwards `PlayerMaster.QueryInterface(IPlayerMaster)` on
    `WillowAIPawn.PlayerMaster` (identified by layout fit across five `WillowAIPawn` native accessors, UNVERIFIED
    (fitted)).
- **Proposed Hub rulings (pending Hub approval, extending `2026-12-04-05`, Off only, `Reference` unchanged, UNVERIFIED):**
  - **R1:** headless Off presentation no-op + diagnostic log line for `WillowAIPawn.UpdatePlayThroughMaterial` once its
    validation gates pass and `MeshMaterial != None`;
  - **R2:** headless Off platform achievement sink for `WillowPlayerController.ClientUnlockAchievement` (either run
    cooked UnrealScript with `OnlineSub == None` or emit a logged presentation no-op), while preserving full gameplay
    bookkeeping for `RecentKillHistory`, `CurrKillingSpree`, `STAT_PLAYER_KILLS_ACTION_SKILL`,
    `STAT_PLAYER_KILLS_HIGHEST_SPREE`, and `AchievementData`.
