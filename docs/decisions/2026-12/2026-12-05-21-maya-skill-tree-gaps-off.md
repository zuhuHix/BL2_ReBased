## 2026-12-05: Implement Maya skill-tree gaps (Clusters 1-4) in ParityMode::Off

AI-assisted (Antigravity / Gemini 4 Neon).

- **Date:** 2026-12-05
- **Lane:** `IMPL-MAYA-SKILL-TREE-GAPS`
- **Status:** Numbered (`2026-12-05-21`)
- **Merge dependency:** Depends on spec docs PR `#888` (`docs/verification/NATIVE_MAYA_SKILL_TREE_GAPS.md`, decision `2026-12-05-15`).
- **Verification status:** All implemented behaviors are **UNVERIFIED** in the running game; every rule is implemented strictly from `docs/verification/NATIVE_MAYA_SKILL_TREE_GAPS.md` and checked on synthetic fixtures only.

## Decision

Implement all four clusters of Maya skill-tree gaps in `ParityMode::Off` while leaving `ParityMode::Reference` unchanged:

1. **Cluster 1 (`crates/ow-skills/src/tree.rs`):**
   - `WillowGame.PlayerSkillTree.Initialize(SkillTreeDef)` in `Off` now accepts `None` (creating a proficiency-only tree), runs a load-free preflight across the tree definition, branches, layouts, tier skills, engine globals, `TheGlobalsDefinition`, and `GlobalsDefinition.WeaponProficiencySkills`, and loads non-`None` weapon proficiencies as tierless entries (`place = None`).
   - Duplicate `SkillDefinition` entries resolve to the last-inserted entry (`rposition`) while `SkillTree::skills()` preserves every entry in insertion order.
   - Tierless proficiencies are always unlocked in `UpgradeSkill`, `GetSkillState` (`ParentBranchDefinition = None`, `TierNumber = 0`, `bIsUnlocked = true`), and `HasTrainedASkillOfType`, skip branch unlock checks, and contribute `0` spent points.
   - `UpgradeSkill` grade `0 -> 1` on `Action` or `Kill` skills when `PlayerSkillTree`'s outer is a `WillowPlayerController` reads `PlayerStats` in preflight: proceeds cleanly when `None` and refuses write-free with `NotYet { NotRead }` when non-`None` (consistent with `2026-12-05-06` R2).
   - Uninitialized-tree guards in `with_tree` (`UpgradeSkill`, `SetSkillGrade`, `GetSkillPointsSpentInTree`, `GetActionSkill`, `HasTrainedASkillOfType`) are deliberately left untouched for overlap hygiene with Lane G (`fix/rust-l3-l5-tail-and-uninit-skill-tree`).

2. **Cluster 2 (`crates/ow-skills/src/tree/init.rs`, `crates/ow-skills/src/tree.rs`):**
   - Added `TreeListeners` VM service and `Off`-only bindings for `PlayerSkillTree.RegisterListener` and `PlayerSkillTree.UnRegisterListener` (deduplicated, registration-order preserving, `None`-safe, accepting `Interface` or `Object` arguments).
   - Unblocked `WillowPlayerController.InitPlayerSkillTree()` P2 (`PlayerSkillTree != None`): skips allocation and streaming requests and executes `reset_skill_tree(vm, controller, false, false)`.
   - Bound standalone `WillowGame.WillowPlayerController.ResetSkillTree(bool bIgnoreProficiencies, optional bool bIsCharacterLoad)` in `Off` with load-free preflight (`WillowPlayerController` listeners only; non-controller listeners refuse write-free with `NotRead`), `HandleSkillTreeReset` dispatch (`__OnSkillTreeReset__Delegate` when bound and target not pending kill, followed by `UpdateSkillsAfterTreeReset()`), live mid-reset re-check with `after_partial_writes`, and authority `ClientResetSkillTree(bIgnoreProficiencies)` dispatch when `Role == 3 && !bIsCharacterLoad`.
   - Added `deliver_pending_skill_tree_loads` helper to drain `PendingSkillTreeLoads` FIFO through `WillowPlayerController.RunStreamingDataEvent('SkillTreeDefinitionLoaded', ...)`.

3. **Cluster 3 (`crates/ow-skills/src/tree.rs`):**
   - Bound `PlayerSkillTree.GetSkillState`, `GetBranchState`, and `GetTierState` in `Off` with schema-validated `out` struct preflight (`SkillTreeSkillStateData`, `SkillTreeBranchStateData`, `SkillTreeTierStateData`), zero-then-populate write-back on hit, and untouched-on-miss semantics (including uninitialized trees and `None` / unknown / negative arguments).
   - Applied the shared per-tier layout cell cap (`max(1, occupied_cells)` on non-empty tiers, default `3` when `Layout` is absent or shorter than `TierNumber + 1`) to both `PointsSpentInTier`/`PointsSpentInBranch` and `MaxPointsForTier`/`MaxPointsForBranch`.

4. **Cluster 4 (`crates/ow-skills/src/action_skill.rs`, `crates/ow-behavior/src/kernel/natives.rs`):**
   - `GearboxPawn.GetSMComponent()` in `Off` now reads and returns `SMComponent` verbatim without rejecting foreign-outer components (`NotRead` on unloaded receiver, script error on missing/non-object property).
   - Added `ow_behavior::kernel::natives::fire_provider_event_for_definition` and updated `ActionSkill.OnActionSkillActivated` / `OnActionSkillDeactivated` in `Off` to read `self.BehaviorProviderDefinition` on the resident `ActionSkill` receiver and deliver events only to matching provider bindings in registration order (silent no-op on `None`/`Owner::Released`/`BehaviorProviderDefinition == None`/zero matching bindings; `Owner::Crate` retains typed `NotRead`).

5. **Pre-Sol skip-guard, `find_loaded_method`, and residency hardening (`ow-behavior`, `ow-skills`):**
   - Added `vm.class_code_loads()` to partial-write counter snapshots in `fire_provider_event_for_definition` (`ow-behavior/src/kernel/natives.rs`) and `reset_skill_tree` (`ow-skills/src/tree/init.rs`).
   - Added `find_loaded_method` fast paths before cold `find_method` across `handle_skill_tree_reset`, `reset_skill_tree`, and `deliver_pending_skill_tree_loads`.
   - Refused undefined class layouts (`!layout.is_defined()`) in `require_resident`, `require_resident_tree`, `resident`, and `is_unloaded_obj`, and enforced defined-class ancestry before residency in `resident_skill_tree`, `validate_reset_listener`, `preflight_reset`, `preflight_upgrade_player_stats`, and `Initialize`.
   - Added `resident(vm, controller, ...)` at entry of `init_player_skill_tree` and wired Off `DefStore::is_skipped_or_inherited` guards on every semantic property read across `action_skill.rs`, `tree.rs`, and `tree/init.rs` (`ParityMode::Reference` untouched; 0 `native_shadows()`).

## Scope & Parity

- `ParityMode::Reference` is unchanged across all four clusters.
- `crates/ow-cli/src/cmd/combat.rs` is untouched.
- `crates/ow-skills/src/action_skill.rs` `register_sm_component` / `Pack::register` are untouched for PR `#885` hygiene.
- All behaviors remain **UNVERIFIED** in the running game until confirmed via the `bl-sdk` live checks in `NATIVE_MAYA_SKILL_TREE_GAPS.md` §7.
