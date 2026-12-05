## 2026-12-05: Record WillowAIPawn.AddHitLocation and TakeDamage post-kill tail

AI-assisted (Antigravity). Lane `ANALYST-ADD-HIT-LOCATION`, analyst only. Docs only: no code, no dependency, and no
bounds check changed.

- **Why:** Exploratory runs for Link 3 (`kill_enemy`, `hit:0:9999::Bullet`) cleared `TryFullBodyGib` and hit
  `WillowGame.WillowAIPawn.AddHitLocation(vector)` near the end of `WillowAIPawn.TakeDamage`. Link 14
  (`bleed_out_respawn`, `bleed:50`) cleared re-entrant `Actor.Destroy` and hit
  `WillowGame.PlayerSkillTree.GetActionSkill()` on Maya's uninitialized `PlayerSkillTree` during respawn. Reading both
  and auditing their remaining script tails (`WillowAIPawn.PlayHardFlinch` and `AIComponent.ForceRemoveTarget`) gives
  follow-up implementation lanes clean-room specifications for Links 3, 5, and 14.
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
  - **`WillowAIPawn.AddHitLocation(vector HitLocation)`:** resolves the root `BodyClassDefinition` unconditionally
    along `AnimationParentBody` (without checking `bUseDamageLocationParent`, shared with `GetHitLocationBody`),
    requires a live `WorldInfo`, a non-`None` root `BodyClassDefinition`, and `bShowDamageLocations` true. When
    `WorldInfo.TimeSeconds - DamageLocationInfo.Time >= rootBody.DamageLocationTime`, it commits three mutations in
    order: `DamageLocationInfo.Location` set to `HitLocation - Actor.Location`, `Actor.bNetDirty` set to `true`, and
    `DamageLocationInfo.Time` set to `WorldInfo.TimeSeconds`; otherwise no-op.
  - **`WillowAIPawn.TakeDamage` post-kill tail audit:** after `AddHitLocation`, `GetHitRegionForTakenDamage` and
    `CheckInjured` are already bound in `ow-combat`, `MyWillowMind.NotifyAttackedBy` is skipped on a lethal kill because
    `MyWillowMind` is already destroyed, and the only other reachable unbound native (when a damage type enables
    `bCauseHardFlinch`) is `WillowAIPawn.PlayHardFlinch`, whose five early-exit gates (absent `BodyClass`, absent pawn
    `GearboxPawn.SMComponent`, absent `MyWillowMind`, absent `MyWillowMind.AIComponent`, or `bDeleteMe` / `bIsDead`)
    return immediately with zero writes on every lethal kill.
  - **`PlayerSkillTree.GetActionSkill()` on an uninitialized tree:** checks whether
    `FirstSkillTypeIndex[SKILL_TYPE_Action (1)]` is non-negative and strictly less than `Skills.Num()`, returning that
    entry's `SkillDefinition` when in bounds and a null `SkillDefinition` object reference (`Value::Object(None)`)
    otherwise — so on an uninitialized `PlayerSkillTree` (empty `Skills`), it returns a null `SkillDefinition` object
    reference write-free without requiring `ow_skills::tree::Trees` initialization (matching `AllSkillsOfType`,
    `AllSkills`, and `HasTrainedASkillOfType`).
  - **Remaining Link 14 respawn tail (`AIComponent.ForceRemoveTarget`):** `AIComponent.ForceRemoveTarget` is already
    partially bound on `origin/main` (`crates/ow-combat/src/l13_injured_tail.rs`, PR `#881`, decision `2026-12-05-08`).
    Natively it delegates to a parent AI component **before** searching locally (so the parent can have work even when
    the child has no local match); on a standalone component with no parent, it performs no writes when `Target` is
    `None` or absent from `Targets`, and on a match runs `OnTargetRemoved` (no-op for an unmounted `WillowPlayerPawn`),
    removes the entry from `Targets`, and returns it to `TheAIFactory` if present. The reconciled Off contract gives
    parent delegation's typed `NotRead` precedence over the local no-match path (even when the child has no local
    match), retains typed `NotRead` for active-target (`CurrentTarget`) teardown (including with no matching `Targets`
    entry), vehicle/minion threat transfer, and `TheAIFactory` pooling until reconciled, and allows `Targets`-only
    removal only for standalone unmounted-pawn entries when `CurrentTarget` does not match. Zero Hub rulings needed.
- **Verification:** docs only; `python tools/leak_gate.py --range origin/main..HEAD` and `git diff --check` pass cleanly
  (no code or tests changed). All rules stay **UNVERIFIED** in the running game until checked with `bl-sdk`.
