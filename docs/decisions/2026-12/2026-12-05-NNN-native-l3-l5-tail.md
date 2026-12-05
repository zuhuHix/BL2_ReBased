## 2026-12-05: Record Link 3/5 tail natives and uninitialized PlayerSkillTree iterators

AI-assisted (Antigravity / Gemini 4 Neon). Lane ANALYST-L3-L5-TAIL-NATIVES, analyst only. Docs only: no code, no
dependency, and no bounds check changed.

- **Why:**
  1. After `Actor.Destroy` cleared on L3 (`kill_enemy`), `WillowMind.PawnDied` stopped on the unbound native
     `CombatMusicManager.EnemyTargetChanged(object,bool)`.
  2. On L13 (`go_down`), after `SpecialMoveComponent.Play` cleared, execution reached a single remaining `NotRead`:
     `PlayerSkillTree.AllSkillsOfType(byte,object)` on a freshly allocated, uninitialized `PlayerSkillTree` before async
     `SkillTreeDefinitionLoaded` delivery.
  3. Auditing the entire remaining L3 (`kill_enemy`) and L5 (`loot_drop_on_kill`) UnrealScript tail surfaced 15
     additional unread natives across death, ragdoll, and controller teardown.
- **What:**
  - new clean-room behavior note `docs/verification/NATIVE_L3_L5_TAIL.md`;
  - cross-note in `docs/verification/NATIVE_SKILLS.md` section 3 for the uninitialized-tree rule;
  - concise entries in `docs/verification/NATIVE_INDEX.md` and a docs-only row in `docs/verification/GATES.md`.
- **Evidence:** local `research/script_disasm.py` traces of `Engine.upk`, `GearboxFramework.upk`, and `WillowGame.upk`,
  `tools/ghidra/class_layout.py` reflected property layouts, and read-only Ghidra 12.1.4 readings under
  `tools/ue_lock.ps1`. Raw output stays under ignored `local/analysis/l3_l5_tail/`.
- **Findings (all UNVERIFIED in the running game):**
  - **`CombatMusicManager.EnemyTargetChanged(WillowMind Enemy, optional bool bForceRemove)`:** pure reflected
    threat-tracker bookkeeping with zero audio or Wwise calls. Returns immediately when `CombatMusicParams` or `Enemy`
    is `None`; prunes `None`-`Enemy` entries from `TargetedPlayerStates`; on a matching `Enemy` clears `Player` and
    writes `StoppedTargetingPlayerTime = WorldInfo.TimeSeconds`; retains the entry only when `!bForceRemove`,
    `!Enemy.IsInState('Dead')`, and either `Enemy.AIComponent == None` or `Enemy.AIComponent.CurrentTarget != None`;
    otherwise adjusts `CurrentThreatValue` by `-InitialThreat` via `ModifyThreat` (checking `LastTimeMusicTimedOut` /
    `MaxDurationOfThisMoratorium`, clamping against `HighestThreatAllowed` and `RequiredThreatValueIfTargeted`, zeroing
    `TimeOfNewCombatAction` when threat `<= 0.0`) and removes the entry from `TargetedPlayerStates`. When
    `TargetedPlayerStates` is empty, returns cleanly with zero writes.
  - **`PlayerSkillTree.AllSkillsOfType`, `AllSkills`, `HasTrainedASkillOfType` (uninitialized tree):** none check
    `bInitialized` or assert; they index `FirstSkillTypeIndex[SkillType]` against `Skills.Num()`. On a freshly
    allocated, uninitialized `PlayerSkillTree` (`Skills` empty), every `ESkillType` (including `Proficiency`) fails the
    bounds check immediately, so `AllSkillsOfType` and `AllSkills` execute zero iterations and write `None` to the
    output variable, and `HasTrainedASkillOfType` returns `false`.
  - **Remaining L3/L5 tail natives:** documented `WillowRadarManager.RemoveDynamicIcon` (18-slot `ServerDynamicIcons` /
    `RemoteDynamicIcons` clear + `bNetDirty` on `ROLE_Authority`), `HitRegionHelper.GetHitRegionFromBoneName`
    (`RegionBoneNames` scan, fallback to `DefaultRegion`), `WillowObstacleUtility.UnRegisterObstacle` (reverse-order
    `Obstacles` removal for `IDynamicObstacle`), `WillowDamageTypeDefinition` momentum getters (`bApplyUpwardMomentum`,
    `UpwardMomentumScale`, `RigidBodyMomentumScale`), `WillowAIPawn.SetVehicleRBActorEnabled` (exact no-op on `false`
    when `PhysicsVehicleCollisionBody == None`, `UNVERIFIED (fitted)`), `PrimitiveComponent`/`SkeletalMeshComponent`
    `AddImpulse` (exact native no-op when no live PhysX body/cloth exists), `WillowPawn.Uncharm` (exact no-op when
    `CharmedParent == None`, `UNVERIFIED (fitted)`), `WillowAIDefinition.OnRevivedPlayerMaster` and
    `AIDefinition.OnKilledPawn` (`BehaviorKernel` event dispatches), `GearboxEngineGlobals` / `WillowGlobals`
    `NotifyActorDied` (`ThePopulationMaster` notification + `TheTargetableList` unregister for `ITargetable`),
    `SeqAct_Latent.AbortFor`, `Actor.SetNetUpdateTime`, and `WillowPlayerController.GetWillowPlayerPawn`.
  - **L5 (`loot_drop_on_kill`) audit:** confirmed zero additional unread natives remain on the L5 `DropLootOnDeath` ->
    `DropFrom` -> `CreatePickup` -> `WillowPickup` chain beyond what is already bound on `origin/main` (`ef0b55b3e`) or
    documented in existing records.
- **Hub rulings:** none required; all L3 and L13 unblockers here are pure reflected-state rules or exact native no-ops.
