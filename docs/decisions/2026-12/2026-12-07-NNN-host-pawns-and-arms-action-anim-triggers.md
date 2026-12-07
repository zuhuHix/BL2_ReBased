## 2026-12-07: Host pawns dynamic sync and first-person arms action anim triggers (H-PAWNS-FX)

AI-assisted (Antigravity / Gemini 4 Neon).

### Context

`crates/ow-host/src/anim/arms.rs` previously drove Maya's first-person hands AnimTree only along the default idle path, with no public trigger API for combat actions (`Fire`, `Reload`, `PhaselockCast`) or automatic return to idle on clip completion. `crates/ow-host/src/anim/pawns.rs` previously updated only pre-loaded world pawns via `PawnLayer::place_world`, leaving dynamically spawned or removed world actors (enemies, downed pawns, loot-drop/pickup markers), dead/downed pose and visibility states, and deterministic ordering unhandled.

No real-game bl-sdk session was run for this lane, and no binary analysis was performed. Every game rule and host stand-in below remains **UNVERIFIED** in the running game; clip names and special-move rules come only from existing repository records (`docs/decisions/2026-11/2026-11-16-56-*`, `docs/decisions/2026-11/2026-11-16-77-*`, and `docs/verification/NATIVE_PHASELOCK_PRESENTATION.md` section 2.3 and section 3).

### Decision

Extend `crates/ow-host/src/anim/` while keeping every existing public signature backwards-compatible so `play.rs`, `main.rs`, and all other host modules compile unchanged:

1. **AnimTree slot lookup and inspection (`crates/ow-host/src/anim/tree/data.rs`, `crates/ow-host/src/anim/tree/eval.rs`):**
   - Add `TreeDef::find_slot_node` and `TreeDef::first_slot_node` to resolve `Kind::Slot` and `Kind::SpecialMove` nodes in deterministic export-index order.
   - Add `Driver::slot_clip`, `Driver::slot_progress`, and `Driver::active_shot_count` to inspect active one-shot playback without mutating driver state.

2. **First-person arms action triggers (`crates/ow-host/src/anim/arms.rs`):**
   - Add `ArmsAction` (`Idle`, `Fire`, `Reload`, `PhaselockCast`), `SlotTarget` (`Named`, `FirstSlot`, `FirstSpecialMove`), `ActionBinding`, `ArmsActionMap`, `ActiveArmsAction`, and `ArmsActionError`.
   - Add `Arms::from_parts`, `Arms::action`, `Arms::active_action`, `Arms::action_map`, `Arms::set_action_map`, and `Arms::trigger_action`, plus matching pass-through helpers on `ArmsLayer`.
   - Default `ArmsActionMap` bindings (all labelled host stand-ins, **UNVERIFIED** in game):
     - `Fire`: `SlotTarget::FirstSlot`, candidate clips `["Fire", "Fire_Pistol", "Fire_Jakobs"]`, blend 0.02 / 0.08 s, `Ending::OnBlendOut`. Because `WillowAnimNode_WeaponRecoil` is `Kind::NotYet` and additive `ADD_Fire_Recoil` clips are not played on a non-additive replacement slot, triggering `Fire` when no full-pose fire clip is present refuses with `ArmsActionError::MissingClip`.
     - `Reload`: `SlotTarget::FirstSlot`, candidate clips `["Reload", "Reload_Jakobs"]`, blend 0.2 / 0.2 s, `Ending::OnBlendOut` (matching `anim::tree::report`).
     - `PhaselockCast`: `SlotTarget::Named("WeaponAction")`, candidate clip `["Phase_Lock_Lift"]`, blend 0.1 / 0.1 s, `Ending::OnAnimEnd` (clip name from `NATIVE_PHASELOCK_PRESENTATION.md` section 3; node choice **UNVERIFIED**).
   - Write-free preflight: `Arms::trigger_action` validates binding finiteness/positivity, target slot existence, candidate clip existence, and `rate * rate_scale` before mutating driver or action state. Absent slots or clips return `ArmsActionError::MissingSlot` / `ArmsActionError::MissingClip` carrying a typed `NotYet::not_read` (never silently fabricating missing clips) and leave any active action untouched.
   - Switching to a different slot stops the previous action's slot shot cleanly. `Arms::advance_steps` validates finite non-negative `step`, ticks deterministically, and automatically resets `active_action` to `ArmsAction::Idle` when the active slot finishes.

3. **Dynamic world pawn sync, roles, and dead/downed state (`crates/ow-host/src/anim/pawns.rs`, `crates/ow-host/src/anim/mod.rs`):**
   - Add `PawnRole` (`Pawn`, `Enemy`, `Downed`, `LootMarker`, with case-insensitive heuristic `PawnRole::classify`, **UNVERIFIED**), `PawnPoseState` (`Alive`, `Downed`, `Dead`, **UNVERIFIED**), `DeadVisibility` (`Hide`, `KeepFrozen`, **UNVERIFIED**), `WorldPawnSnapshot`, `SyncReport`, flat-colour kinds (`ENEMY_KIND`, `DOWNED_KIND`, `LOOT_MARKER_KIND`), and synthetic single-bone `loot_marker_pawn` (**UNVERIFIED** host stand-in).
   - Add `Pawn::from_parts`, `Pawn::effective_inputs` (sets `physics = 1`, `injured = 1` when `Downed` for `WillowAnimNodeBlendInjured`, `0` otherwise), `Pawn::set_pose_state`, and `Pawn::last_pose`. When `PawnPoseState::Dead`, `Pawn::advance_steps` freezes on `last_pose` (or bind pose) without ticking the AnimTree.
   - Add `PawnLayer::sync_world` and `PawnLayer::sync_snapshots` to handle dynamic per-frame spawning, updating, despawning, non-finite placement handling, first-wins deduplication, and deterministic ordering (static `--pawn` entries first in insertion order, followed by world-tracked pawns sorted by `world_path` ascending).
   - Add `PawnLayer::attach_pending`, `PawnLayer::prepare_with_device`, `PawnLayer::advance_all`, `PawnLayer::dead_visibility`, `PawnLayer::set_dead_visibility`, `PawnLayer::visible_count`, `PawnLayer::pawns`, `PawnLayer::pawn`, `PawnLayer::pawn_mut`, `PawnLayer::world_paths`, `PawnLayer::push`, `PawnLayer::remove_world`, and `PawnLayer::set_pose_state`. Hidden pawns (`!visible`) are skipped in `prepare`, `advance_all`, and `draw`.

4. **Synthetic unit tests (`crates/ow-host/src/anim/arms/tests.rs`, `pawns/tests.rs`, `tree/tests.rs`):**
   - Add 7 synthetic unit tests covering `Fire`/`Reload`/`PhaselockCast` playback and auto-return to idle, interruption and explicit `Idle` cancel, missing-clip and missing-slot `NotYet` refusal with write-free preflight, bad binding and step refusal, bit-for-bit playback determinism, dynamic spawn/update/despawn/dedup/invalid-location sync and permutation-invariant ordering, downed `injured` blend and dead `Hide` vs `KeepFrozen` behavior, `loot_marker_pawn`, and `TreeDef`/`Driver` slot inspection.

### Verification Status

- **UNVERIFIED in the running game:** All arms slot/clip/blend mappings, `PawnRole::classify`, `PawnPoseState` to `injured` mapping, `DeadVisibility` policies, and synthetic `loot_marker_pawn` geometry are host stand-ins unconfirmed in a live bl-sdk session.
- **Automated tests:** Synthetic unit tests in `ow-host` (`anim::arms::tests`, `anim::pawns::tests`, `anim::tree::tests`), full workspace build and `cargo test --workspace`, `tests/crate_edges_test.py`, `tools/decisions_index.py`, and `tools/leak_gate.py`. No heavy installed runs (`--slice-gate`, `--walk`, `--play`) were run by this feature lane.
