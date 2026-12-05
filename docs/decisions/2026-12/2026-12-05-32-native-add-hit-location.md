## 2026-12-05: Record WillowAIPawn.AddHitLocation and TakeDamage post-kill tail

AI-assisted (Antigravity). Lane `ANALYST-ADD-HIT-LOCATION`, analyst only. Docs only: no code, no dependency, and no
bounds check changed.

- **Why:** Link 3 (`kill_enemy`, `hit:0:9999::Bullet`) cleared `TryFullBodyGib` cleanly and hit one remaining unbound
  native at the tail of `WillowAIPawn.TakeDamage`: `WillowGame.WillowAIPawn.AddHitLocation(vector)`. Link 14
  (`bleed_out_respawn`, `bleed:50`) cleared re-entrant `Actor.Destroy` cleanly and hit
  `WillowGame.PlayerSkillTree.GetActionSkill()` on Maya's uninitialized `PlayerSkillTree` during respawn. Reading both
  and auditing their remaining script tails (`WillowAIPawn.PlayHardFlinch` and `AIComponent.ForceRemoveTarget`)
  unblocks the final tails of links 3, 5, and 14 in one pass.
- **What:**
  - the new note `docs/verification/NATIVE_ADD_HIT_LOCATION.md`;
  - one updated row (`PlayerSkillTree.GetActionSkill`) and three new rows in `docs/verification/NATIVE_INDEX.md`;
  - a docs-only row in `docs/verification/GATES.md`.
- **Evidence:** local read-only headless Ghidra 12.1.4 readings of `AWillowAIPawn::execAddHitLocation`,
  `AWillowAIPawn::execGetHitLocationBody`, `AWillowAIPawn::execPlayHardFlinch`, `UPlayerSkillTree::execGetActionSkill`
  (`UPlayerSkillTree::GetActionSkill`), and `UAIComponent::execForceRemoveTarget` (`FindTargetInfo`,
  `GetParentComponent`, `AIComponent` / `WillowAIComponent` `OnTargetRemoved`) in `Borderlands2.exe` under
  `tools/ue_lock.ps1`, cooked class/struct layouts (`WillowGame.WillowAIPawn`,
  `WillowGame.WillowAIPawn.DamageLocationData`, `WillowGame.BodyClassDefinition`, `WillowGame.PlayerSkillTree`,
  `GearboxFramework.AIComponent`, `GearboxFramework.MindTargetInfo`) via `tools/ghidra/class_layout.py`, and read-only
  UnrealScript inspection of `WillowGame.upk` (`WillowAIPawn.TakeDamage`, `WillowAIPawn.DamageCanCauseHardFlinch`,
  `WillowAIPawn.ReplicatedEvent`, `WillowMind.PawnDied`, `WillowPlayerController.ResetActionSkill`,
  `SkillEffectManager.DeactivateSkill`, `WillowPlayerPawn.ResurrectAtLocation`, `WillowPawn.ClearEnemyTargetQueues`)
  via `research/script_disasm.py`. Raw output stays under ignored `local/analysis/add_hit_loc/`.
- **Findings** (all **UNVERIFIED** in the running game):
  - **`WillowAIPawn.AddHitLocation(vector HitLocation)`:** walks `BodyClass` along `AnimationParentBody` unconditionally
    to the root `BodyClassDefinition` (without checking `bUseDamageLocationParent`, shared with `GetHitLocationBody`);
    requires a live world (`WorldInfo`), non-`None` root `BodyClassDefinition`, and `rootBody.bShowDamageLocations ==
    true`. When `WorldInfo.TimeSeconds - DamageLocationInfo.Time >= rootBody.DamageLocationTime`, writes
    `DamageLocationInfo.Location = HitLocation - Actor.Location`, sets `bNetDirty = true`, and updates
    `DamageLocationInfo.Time = WorldInfo.TimeSeconds`; otherwise no-op.
  - **`WillowAIPawn.TakeDamage` post-kill tail audit:** after `AddHitLocation`, `GetHitRegionForTakenDamage` and
    `CheckInjured` are already bound in `ow-combat`, `MyWillowMind.NotifyAttackedBy` is skipped on a lethal kill because
    `MyWillowMind` is already destroyed, and the only other reachable unbound native (if a damage type sets
    `bCauseHardFlinch`) is `WillowAIPawn.PlayHardFlinch`, whose early-exit gates (`BodyClass == None`,
    `SMComponent == None` on `GearboxPawn`, `MyWillowMind == None`, `MyWillowMind.AIComponent == None`, or `IsDead()`)
    return immediately with zero writes on every lethal kill.
  - **`PlayerSkillTree.GetActionSkill()` on an uninitialized tree:** reads `FirstSkillTypeIndex[SKILL_TYPE_Action (1)]`
    and checks `0 <= idx && idx < Skills.Num()`, returning `Skills[idx].Definition` when in bounds and `None` otherwise
    — so on an uninitialized `PlayerSkillTree` (empty `Skills`), it returns `None` write-free without requiring
    `ow_skills::tree::Trees` initialization (matching `AllSkillsOfType`/`AllSkills`/`HasTrainedASkillOfType`).
  - **Remaining Link 14 respawn tail (`AIComponent.ForceRemoveTarget`):** after `ResetActionSkill()`,
    `SkillEffectManager.DeactivateSkill` is pure UnrealScript and the only remaining unbound native in
    `WillowPlayerPawn.ResurrectAtLocation` -> `WillowPawn.ClearEnemyTargetQueues` is `AIComponent.ForceRemoveTarget`:
    delegates to parent AI component if any, searches `Targets` for `MindTargetInfo.Target == Target` (exact no-op if
    `Target == None` or not found), and on a match runs `OnTargetRemoved` (no-op on unmounted `WillowPlayerPawn`),
    removes the entry from `Targets`, and returns it to `TheAIFactory` if present. Zero Hub rulings needed.
- **Verification:** docs only; `python tools/leak_gate.py --range origin/main..HEAD` and `git diff --check` pass cleanly
  (no code or tests changed). All rules stay **UNVERIFIED** in the running game until checked with `bl-sdk`.
