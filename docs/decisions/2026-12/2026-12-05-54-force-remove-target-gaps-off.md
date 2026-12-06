## 2026-12-05: Reconcile `AIComponent.ForceRemoveTarget` Off contract with parent-delegation precedence and unmounted player removal

AI-assisted (Antigravity). Lane `IMPL-FORCE-REMOVE-TARGET-GAPS` (clean room: implemented solely from tracked own-words
verification notes `docs/verification/NATIVE_ADD_HIT_LOCATION.md` §3.2, `docs/verification/NATIVE_AI_MELEE.md`, and
`docs/verification/NATIVE_AI_AWARENESS.md` plus cooked UPK property inspection via `tools/ghidra/class_layout.py`,
without reading `local/analysis/`, Ghidra, or disassembly output). Status: **UNVERIFIED** in the running game.
`ParityMode::Reference` is unchanged (binds nothing).

## Context

`GearboxFramework.AIComponent.ForceRemoveTarget(Actor Target)` was partially bound on `origin/main` in
`crates/ow-combat/src/l13_injured_tail.rs` (PR `#881`, decision `2026-12-05-08`), returning a no-op when `Target` was
absent or unmatched locally and returning `NotRead` on any local match. Landed PR `#905`
(`docs/verification/NATIVE_ADD_HIT_LOCATION.md` §3.2, decision `2026-12-05-32`) documented the reconciled native
contract:

1. `GetParentComponent()` recursion runs **before** the local `Targets` search, so a receiver with a parent AI
   component must refuse with typed `NotRead` and zero writes even when the child has no local match (or `Target` is
   `None`).
2. On a standalone AI component (no parent):
   - active `CurrentTarget` teardown (`CurrentTarget == Target`, including when `Targets` has no matching entry),
     vehicle/occupant/minion threat transfer in `WillowAIComponent.OnTargetRemoved`, and `GearboxGlobals.TheAIFactory`
     pooling remain typed `NotRead` with zero writes;
   - when `CurrentTarget != Target`, `TheAIFactory` is absent, and the first matching `MindTargetInfo` entry in
     `Targets` refers to a resident, unmounted `WillowPlayerPawn` with no vehicle/occupant/`Targetable` replacement
     transfer, that matching entry may be removed cleanly from `Targets`.

## Decision

Updated `ai_force_remove_target` in `crates/ow-combat/src/l13_injured_tail.rs` (`ParityMode::Off` only;
`ParityMode::Reference` unchanged; zero `native_shadows()`):

1. **Parent delegation precedence (`ai_parent_component`):** checks cooked parent-linkage properties strictly load-free
   before evaluating any local no-op:
   - `WillowAIDenComponent.ParentDenAI` (refusing self-cycles as `VmError::Script`);
   - `WillowAIComponent.MyDen` -> `PopulationOpportunityDen.AIComponent` (when distinct from `self`);
   - `AIComponent.AI` / `WillowAIComponent.MyWillowMind` / `ActorComponent.Owner` -> `PopulationOpportunityIndex` via
     reflected `GearboxGlobals.ThePopulationMaster.OpportunityList` (and Rust `PopulationMaster` service) ->
     `PopulationOpportunityDen.AIComponent`, non-den ancestor `AIComponent`s distinct from `self`, and
     `PopulationOpportunityDen.ParentEncounter` -> `AIComponent` (refusing cyclic `Owner` chains and skipped decoded
     properties write-free with typed `NotRead`).
   Whenever a parent AI component is present, refuses write-free with typed `NotRead`.
2. **Standalone local guards & residency-only-on-dereference:**
   - Validates `CurrentTarget` and `Targets` declarations; returns `Ok(None)` with zero writes when `Target` is `None`.
   - When `CurrentTarget == Some(Target)`, refuses write-free with typed `NotRead` (active-target teardown) even when
     `Targets` is empty or has no matching entry.
   - Scans `Targets` in ascending index order for the first non-`None` `MindTargetInfo` whose `Target` matches
     (`FindTargetInfo` without parent recursion), stopping at the first match so trailing entries are not eagerly
     dereferenced; returns `Ok(None)` with zero writes when no entry matches.
3. **Matched-entry transfer, pooling, and removal gates:**
   - Refuses write-free with typed `NotRead` for non-`WillowPlayerPawn` targets, unloaded matching `WillowPlayerPawn`
     targets, mounted `WillowPlayerPawn`s (`DrivenVehicle != None` or `Base` is an `Engine.Vehicle` /
     `WillowGame.WillowVehicleBase`), any non-`None` `WillowMindTargetInfo.Targetable` replacement interface (since
     `ITargetable`'s replacement-actor virtual is unread in `NATIVE_AI_AWARENESS.md`), or present/unloaded/skipped
     `GearboxGlobals.TheAIFactory` (checked via `WorldQuery`).
   - Otherwise dry-runs (`Heap::check_write_in`) and commits removal of the first matching `MindTargetInfo` from
     `Targets`, preserving neighbor order and leaving `CurrentTarget` untouched.
4. **Runtime CDO/archetype skipped-taint preservation (`DefStore::inherit_skipped_taints`,
   `inherit_skipped_taints_from_template`, `record_export_decode_taints`, and whole-property write clearing):** in
   `ParityMode::Off` only (`ParityMode::Reference` and `DefStore::is_skipped` unchanged), runtime slot-copying
   constructors (`ow_vm::interp::instantiate_from_defaults`, `ow_vm::census::instantiate_named`, `ow_combat::hit::copy_of`,
   `ow_combat::combat_music::combat_music_manager`, `ow_inventory::attach_mesh::pickup_particles`,
   `ow_world::actors` spawn/component instancing, `ow_world::world::body_composition`, and
   `ow_world::world::anim_tree_copy`) propagate `DefStore`'s active skipped-decode slot taints without mutating
   `Object::archetype`. Script `New` with a template (`ow_vm::interp::eval::copy_template`) tracks per-slot taint from
   whichever source supplied each slot (template for non-transient properties, CDO for transient properties, clean for
   overwritten `ObjectArchetype`), and `ow_combat::hit::instantiate_copy` publishes combined CDO + export decode taints
   in stream order onto the copied export. `Heap` records committed whole-property write watermarks (`Heap::write` and
   empty-path `Heap::write_in` on single-slot declarations with `array_dim <= 1`) so any subsequent successful
   whole-property write clears inherited taint on that property while failed writes, sub-field writes, single-element
   static-array writes (including static arrays of dynamic arrays), and `anim_tree_copy` / `anim_node_init` partial
   field fix-up writes retain it (**UNVERIFIED**).
5. **Synthetic tests (`AGENTS.md` rule 9):** added `force_remove_target_reconciled_off_contract_and_parent_precedence`,
   `force_remove_target_sol_r2_skipped_archetype_padded_tracker_blackboard_and_none`,
   `force_remove_target_preserves_skipped_cdo_taint_through_instantiate_from_defaults`,
   `script_new_with_template_tracks_per_slot_taint_from_template_vs_cdo`,
   `force_remove_target_whole_write_clears_inherited_taint_while_partial_or_failed_keeps_it`,
   `hit_instantiate_copy_preserves_cdo_and_export_decode_taints`, and
   `combat_music_manager_resident_cdo_propagates_skipped_taint` in `crates/ow-combat/src/l13_injured_tail_tests.rs`, plus
   `sol_r5_anim_tree_copy_preserves_inherited_taint_across_partial_fixups` in
   `crates/ow-world/src/world/anim_tree_copy_tests.rs`, covering every §3.2 and §4 item 4 branch plus `0 native_shadows()`.

## Verification

- **Automated tests (synthetic fixtures only; `UNVERIFIED` in game):**
  - `cargo build --workspace -j 8`: 0 warnings.
  - `cargo test --workspace -j 8 --no-fail-fast`: 0 failures across all crates and doc-tests.
  - `python tests/crate_edges_test.py`: 19/19 OK.
  - `python tools/decisions_index.py --check --baseline origin/main`: OK.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: 0 errors, 0 warnings.
  - `git diff --check origin/main...HEAD` and LF/CR check: clean, 0 CR bytes.
- **Visual validation:** not applicable (headless AI component logic).
- **Runtime / real-game validation:** not run; every rule remains `UNVERIFIED` in the running game pending the live
  bl-sdk check in `docs/verification/NATIVE_ADD_HIT_LOCATION.md` §5 item 3.

## Open items

- Live bl-sdk verification of `ClearEnemyTargetQueues` -> `ForceRemoveTarget(Maya)` during Maya's FFYL respawn.
- Parent AI component delegation, active `CurrentTarget` teardown (`TargetRemoved` / `Target_Lost`), vehicle/minion
  threat transfer, and `GearboxGlobals.TheAIFactory` pooling remain typed `NotRead` in `ParityMode::Off`.
