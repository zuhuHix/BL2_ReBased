## 2026-12-05: Record Maya skill-tree gaps (proficiencies, InitPlayerSkillTree P2 reset & delivery, state out-structs, GetSMComponent, and ActionSkill multi-provider dispatch)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `ANALYST-MAYA-SKILL-TREE-GAPS`, analyst only. Docs only:
no code, no dependency, and no bounds check changed.

- **Why:** With all 14 vertical-slice links analyzed, four clusters of `NotRead` stops remained in
  `crates/ow-skills/` (`tree.rs:23, 492, 518, 582, 826, 852`, `tree/init.rs:17`, and
  `action_skill.rs:809, 872`), blocking Maya's Motion, Harmony, and Cataclysm skill trees
  (`ServerUpgradeSkill`, proficiencies, `Initialize(None)`, existing-tree reset, pending skill-tree
  load delivery, un-instanced `SMComponent`, and multi-provider `ActionSkill` event dispatch).
- **What:**
  - the new note `docs/verification/NATIVE_MAYA_SKILL_TREE_GAPS.md`;
  - four new rows in `docs/verification/NATIVE_INDEX.md`;
  - a docs-only row in `docs/verification/GATES.md`.
- **Evidence:** local read-only headless Ghidra 12.1.4 readings under `tools/ue_lock.ps1` against
  `Borderlands2.exe` (`PlayerSkillTree::Initialize`, `Reset`, `UpgradeSkill`, `SetSkillGrade`,
  `GetSkillState`, `GetBranchState`, `GetTierState`, `RegisterListener`, `UnRegisterListener`,
  `HasTrainedASkillOfType`, per-tier spent/max point helpers, branch-unlock update,
  `WillowPlayerController::InitPlayerSkillTree`, `ResetSkillTree`, `HandleSkillTreeReset`,
  `WillowPlayerPawnDataManager::LoadSkillTreeDefinitionAsync`, `GearboxPawn::GetSMComponent` via
  `ISpecialMoveInterface`, and `ActionSkill::OnActionSkillActivated` / `OnActionSkillDeactivated`
  through the `BehaviorKernel` provider-scoped event dispatcher), `research/script_disasm.py`
  (`WillowPlayerController.RunStreamingDataEvent`, `ServerUpgradeSkill`, `ClientResetSkillTree`,
  `UpdateSkillsAfterTreeReset`), and `tools/ghidra/class_layout.py` against installed
  `WillowGame.upk` and `GearboxFramework.upk`. Raw output stays under ignored
  `local/analysis/maya_skills/`.
- **Findings** (all **UNVERIFIED** in the running game):
  - **Cluster 1 (`PlayerSkillTree.Initialize` & proficiencies):** `Initialize` reads
    `GlobalsDefinition.WeaponProficiencySkills` via `WillowGlobals.GetGlobalsDefinition()` and
    appends each non-`None` skill with no parent tier; `Initialize(None)` skips branch/tier
    construction but still loads proficiencies, rebuilds per-type chains, runs the initial reset
    with notifications suppressed, and marks the tree initialized. Proficiencies (tierless skills)
    are always treated as unlocked in `UpgradeSkill`, `GetSkillState`, and `HasTrainedASkillOfType`,
    skip branch-unlock recomputation in `UpgradeSkill` and `SetSkillGrade`, are included in
    `AllSkills` / `AllSkillsOfType`, and contribute `0` to `GetSkillPointsSpentInTree`.
    `UpgradeSkill` reaching grade `1` on `Action` (`1`) or `Kill` (`3`) skills increments
    `STAT_PLAYER_UNLOCKED_ACTION_SKILL` or `STAT_PLAYER_UNLOCKED_ADRENALINE_SKILL` on the outer
    `WillowPlayerController.PlayerStats` (never for `Proficiency`); in `Off`, consistent with
    Approved Hub Ruling R2 (`2026-12-05-06`), `PlayerStats == None` proceeds cleanly while
    non-`None` `PlayerStats` refuses write-free with typed `NotRead`.
  - **Cluster 2 (`InitPlayerSkillTree` P2, listeners, and delivery):** When `PlayerSkillTree` is
    already non-`None`, `InitPlayerSkillTree` skips allocation and `LoadSkillTreeDefinitionAsync`
    and runs `WillowPlayerController.ResetSkillTree(false, false)` (discarding the refund).
    `ResetSkillTree` resets grades (preserving `Proficiency` grades only when `bIgnoreProficiencies`
    is `true`), clears tier unlock flags, unlocks root tier `0` if present, notifies registered
    listeners via `HandleSkillTreeReset(refund)` (`WillowPlayerController`'s implementation fires
    `OnSkillTreeReset` if bound and not pending kill, then calls script
    `UpdateSkillsAfterTreeReset()`), and on `Role == ROLE_Authority` with `bIsCharacterLoad == false`
    dispatches `ClientResetSkillTree(bIgnoreProficiencies)` (which is a no-op on authority).
    `RegisterListener` deduplicates in registration order and `UnRegisterListener` removes all
    matches preserving order. `LoadSkillTreeDefinitionAsync` delivers
    `RunStreamingDataEvent('SkillTreeDefinitionLoaded', Payload, LoadedDef, IntParam, FloatParam)`
    to `PlayerContext`, whose cooked script calls `PlayerSkillTree.Initialize(Def)`,
    `RegisterListener(ISkillTreeListener(Self))`, and `SetTimer(0.0001, false,
    'NotifyReadyToLoadPendingSavegame')`.
  - **Cluster 3 (`GetSkillState` / `GetBranchState` / `GetTierState` & layout cap):** Exact
    out-struct fields for `SkillTreeSkillStateData`, `SkillTreeBranchStateData`, and
    `SkillTreeTierStateData` are recorded; all three return `false` without modifying the caller's
    `out` struct on miss (including on an uninitialized tree). Both `PointsSpentInTier` and
    `MaxPointsForBranch` apply the same per-tier layout cell cap from
    `SkillTreeBranchLayoutDefinition.Tiers[TierNumber].bCellIsOccupied` (default `3`, minimum `1`
    skill counted on a non-empty tier), correcting a discrepancy in `crates/ow-skills/src/tree.rs:550`
    where `branch_state` currently sums `MaxGrade` across all skills in the branch.
  - **Cluster 4 (`GearboxPawn.GetSMComponent` & `ActionSkill` events):** `GearboxPawn.GetSMComponent`
    (inherited without override by `WillowPawn` and `WillowPlayerPawn`) is an unconditional field
    read of `SMComponent` with no outer/instancing check; component instancing belongs to actor
    spawning (`ow_world::actors::instance_components`). `ActionSkill.OnActionSkillActivated` and
    `OnActionSkillDeactivated` read `ActionSkill.BehaviorProviderDefinition`, snapshot all enabled
    behavior-sequence instances on the consumer whose provider definition matches by object
    identity, and fire the event in registration order with no outgoing-link filter (`-1`) and
    positional object payload; zero matching providers (or `BehaviorProviderDefinition == None`,
    or an inactive/invalid consumer handle) is a silent no-op, and sequences from other providers
    on the same consumer are skipped.
- **Hub rulings:** Zero new Hub rulings are needed (Cluster 1 reuses Approved Hub Ruling R2 from
  `2026-12-05-06`; Clusters 2–4 need no stand-in).
- **Mode split:** `ParityMode::Reference` remains unchanged; all follow-up changes are scoped to
  `ParityMode::Off` with load-free, write-free preflight and synthetic-only tests (`AGENTS.md`
  rule 9).
