## 2026-12-05: Implement uninitialized `PlayerSkillTree` queries and L3/L5 tail natives in Off

AI-assisted (Antigravity / Claude Opus 5.5). Lane `IMPL-L3-L5-TAIL-AND-UNINIT-SKILL-TREE`, clean-room implementation
from `docs/verification/NATIVE_L3_L5_TAIL.md` (PR `#886`, decision `2026-12-05-13`),
`docs/verification/NATIVE_ADD_HIT_LOCATION.md` §3.1 (PR `#905`, decision `2026-12-05-32`), and
`docs/verification/NATIVE_SKILLS.md` section 3 alone. No executable, `local/analysis/`, Ghidra, or REA output was read.
No new dependency and no loosened bounds check. **Merge dependencies:** docs PR `#886` (`2026-12-05-13`) and docs PR
`#905` (`2026-12-05-32`).

- **Why:** Unblock link 13 (`go_down`, hitting `PlayerSkillTree.AllSkillsOfType` on a freshly allocated uninitialized
  `PlayerSkillTree`) and close the remaining link 3 (`kill_enemy`) and link 5 (`loot_drop_on_kill`) death/ragdoll tail
  natives (`CombatMusicManager.EnemyTargetChanged` and the 15 §4 bookkeeping natives) in `ParityMode::Off` with zero
  new Hub rulings required.
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged; every rule UNVERIFIED in the running game):**
  - **Part A (`crates/ow-skills/src/tree.rs`, `crates/ow-skills/src/tree/init.rs`, `crates/ow-skills/src/tree/tests.rs`):**
    - Added `register_query_natives` (idempotent via marker service `TreeQueryNativesBound`, called from both
      `ow_skills::tree::Pack` and `ow_skills::tree::init::Pack` so `combat-run` binds them with zero edits to
      `crates/ow-cli/src/cmd/combat.rs`, zero duplicate iterators, and zero native shadows).
    - Bound `WillowGame.PlayerSkillTree.AllSkillsOfType`, `WillowGame.PlayerSkillTree.AllSkills`,
      `WillowGame.PlayerSkillTree.HasTrainedASkillOfType`, and `WillowGame.PlayerSkillTree.GetActionSkill`: on a
      freshly allocated, uninitialized `PlayerSkillTree` (absent from `Trees` with empty/undeclared reflected
      `Skills`), `AllSkillsOfType` and `AllSkills` yield 0 iterations (writing `None` to `OutSkill`),
      `HasTrainedASkillOfType` returns `false` across all five `ESkillType` values including `Proficiency`, and
      `GetActionSkill` validates reflected `Skills`/`FirstSkillTypeIndex` and returns `Skills[FirstSkillTypeIndex[1]].Definition`
      when in bounds or `None` when empty/out of bounds (zero writes, zero loads). Unloaded receivers refuse with
      `NotRead`; out-of-bounds `SkillType` refuses with `VmError::Script`; `UpgradeSkill`, `SetSkillGrade`, and
      `GetSkillPointsSpentInTree` keep their existing uninitialized `NotRead` refusals. `ParityMode::Reference` keeps
      its legacy `GetActionSkill` binding unchanged.
  - **Part B (`crates/ow-combat/src/l3_l5_tail.rs`, `crates/ow-combat/src/l3_l5_tail_tests.rs`, `crates/ow-combat/src/lib.rs`,
    `crates/ow-combat/src/death.rs`, `crates/ow-combat/src/go_down.rs`):**
    - Bound `WillowGame.CombatMusicManager.EnemyTargetChanged` (§2): pure reflected `TargetedPlayerStates` pruning,
      retention (`!bForceRemove`, not in `'Dead'`, `AIComponent == None || CurrentTarget != None`), and `ModifyThreat`
      (`HighestThreatAllowed`, `RequiredThreatValueIfTargeted`, moratorium gate, `<= 0.0` clamp clearing
      `TimeOfNewCombatAction`, and `UpdateThreatDelta`); zero audio/Wwise calls; empty `TargetedPlayerStates` is an
      exact zero-write no-op.
    - Bound all §4 L3/L5 tail natives in `ParityMode::Off`:
      - `WillowGame.WillowRadarManager.RemoveDynamicIcon` (`ROLE_Authority` check, fixed-array `ServerDynamicIcons`
        `SourceObject` + `RemoteDynamicIcons` `bActive` clear + `bNetDirty = true`);
      - `WillowGame.HitRegionHelper.GetHitRegionFromBoneName` (case-insensitive `RegionBoneNames` scan -> first match
        or `DefaultRegion`);
      - `WillowGame.WillowObstacleUtility.UnRegisterObstacle` (load-free `WillowGame.IDynamicObstacle` check +
        `Obstacles` filtering by `IDO` / `Actor`);
      - `WillowGame.WillowDamageTypeDefinition.{ApplyUpwardMomentum, GetUpwardMomentumScale,
        GetRigidBodyMomentumScale}` (scalar getters);
      - `WillowGame.WillowAIPawn.SetVehicleRBActorEnabled` (skipped from `death::PRESENTATION_NO_OPS` in Off only so
        Reference keeps its existing no-op and zero shadows occur: `false + None` and `true + Some` are exact native
        no-ops; active PhysX vehicle-body creation/teardown refuses with typed `LayerAbsent`);
      - `Engine.PrimitiveComponent.AddImpulse` and `Engine.SkeletalMeshComponent.AddImpulse` (finite `Vector` /
        optional argument validation + exact native no-op without a live PhysX actor/cloth);
      - `WillowGame.WillowPawn.Uncharm` (`CharmedParent == None` -> no-op; non-`None` -> typed `NotRead`);
      - `WillowGame.WillowAIDefinition.OnRevivedPlayerMaster` and `GearboxFramework.AIDefinition.OnKilledPawn`
        (`BehaviorKernel` / combat `BehaviorEvent` dispatch with preflight `check_payload` and `#518` counter-guarded
        `after_partial_writes`);
      - `Engine.GearboxEngineGlobals.NotifyActorDied`, `GearboxFramework.GearboxGlobals.NotifyActorDied`, and
        `WillowGame.WillowGlobals.NotifyActorDied` (`ThePopulationMaster != None` -> `NotRead`; non-empty
        `TargetableAllegianceMap` -> `NotRead`; load-free `Engine.ITargetable` unregistration from
        `FullTargetableList`);
      - `Engine.SeqAct_Latent.AbortFor` (`bAborted = true` when `latentActor` is in `LatentActors`) and
        `Engine.Actor.SetNetUpdateTime` (finite `NetUpdateTime` write);
      - `WillowGame.WillowPlayerController.GetWillowPlayerPawn` (`None` or resident `WillowPlayerPawn`, else `NotRead`
        for vehicle/proxy unwrapping).
- **Cooked UPK export verification:** verified every class, struct, property, enum, and function path against installed
  `Core.upk`, `Engine.upk`, `GearboxFramework.upk`, and `WillowGame.upk` via `ow-package --exports` (including
  `WillowRadarManager.ServerDynamicRadarIconData.SourceObject`, `RemoteDynamicRadarIconData.bActive`,
  `IDynamicObstacle.ObstacleData.{IDO, Actor}`, `GearboxGlobals.NotifyActorDied`, `PrimitiveComponent.AddImpulse`, and
  `PlayerSkillTree.AllSkillsOfType(byte,object)` / `AllSkills(object)`).
- **Verification status:** every rule and fitted field (`WillowAIPawn.PhysicsVehicleCollisionBody`,
  `WillowPawn.CharmedParent`) remains **UNVERIFIED** in the running game; verified by synthetic unit tests, full
  workspace build/test suite, `tests/crate_edges_test.py`, `tools/decisions_index.py`, and `tools/leak_gate.py`.
