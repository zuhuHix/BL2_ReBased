## 2026-12-04: Controller list join and Off harness joins

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-CONTROLLER-LIST-JOIN, branched from `origin/main` (`665e14e5`).
Clean room: implemented from `docs/verification/NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md` (#823 as landed, sections 2,
3, and 4 only; section 5 `NotifySkillEvent` is owned by Lane E and untouched here) and hub ruling 2026-12-04
(`decision 2026-12-04-01`). This lane did not read the executable or `local/analysis/`. No real-game session was run.
**Every rule here is UNVERIFIED in the running game.** Off only; `ParityMode::Reference` unchanged.

- **Problem:** Previously, controllers joined `WorldInfo.ControllerList` only in `ow_world::actors::spawn` right after
  `PreBeginPlay` (guarded on `bPendingDelete`, before `PostBeginPlay`, `SetInitialState`, and the base search), and the
  combat world's harness-made controllers (`MissionScript::new`, `hit::spawn_player`, `hit::adopt`) never joined at all,
  leaving `WorldInfo.ControllerList` empty on the combat world.
- **What changed:**
  - **Shared write-free, load-free preflighted join helper (`crates/ow-world/src/actors.rs`):**
    - Added `join_controller`, `harness_join_controller`, `harness_join_line`, and `RECORD_CONTROLLER_JOIN`.
    - `plan_controller_join` checks in order without loading or mutating anything:
      1. no `Actors` service or no placed `WorldInfo` -> permitted no-op (`Ok(None)`);
      2. placed `WorldInfo` residency checked first (unloaded stand-in, failed load, or short-slot object -> typed
         `NotRead`, never treated as a missing-`ControllerList` no-op);
      3. resident `WorldInfo` class without `ControllerList` -> permitted no-op (`Ok(None)`);
      4. controller `c` resident (`NotRead`), `holder.ControllerList` and `c.NextController` declared as scalar objects
         and `c.bDeleteMe` as a scalar bool (`VmError::Script`);
      5. existing `ControllerList` chain walked through `NextController`: each entry resident (`NotRead`) with scalar
         object `NextController` (`VmError::Script`), loops / length > heap / `c` already in list (`VmError::Script`);
      6. `c.bDeleteMe` set -> not linked (`Ok(None)`);
      7. both exact writes (`c.NextController := old_head`, `holder.ControllerList := Some(c)`) dry-run via
         `Heap::check_write_in` (`VmError::Script` before either field mutates).
    - `harness_join_controller` runs only in `ParityMode::Off` (no-op in `Reference`) and logs
      `harness input: <path> joins WorldInfo.ControllerList at its harness spawn, as the game's controller post-begin-play
      step does (UNVERIFIED)` when linked.
  - **Off spawn join place and guard (`crates/ow-world/src/actors.rs`):**
    - Moved controller join in `after_insertion` from before `PostBeginPlay` to **after** `PostBeginPlay`,
      `SetInitialState`, and the base-search check, guarding on `bDeleteMe` instead of `bPendingDelete`.
    - Keeps the pre-allocation preflight in `spawn_from` (`plan_controller_join`), and re-runs `join_controller`
      against the live `ControllerList` head right before writing after `SetInitialState` and the base search (inheriting
      `after_insertion`'s partial-writes prefix on any `NotYet`). Pawns stay unchanged.
  - **Approved Off-only harness joins (hub ruling 2026-12-04, decision 2026-12-04-01):**
    - `crates/ow-mission/src/bridge.rs` (`MissionScript::new`): calls `harness_join_controller(vm, controller)?` right
      after setting `controller.WorldInfo` (covering `MissionBridge::new`, `cmd/mission.rs`, and
      `FireMissionSlice::new`). `MissionScript::adopt` does **not** re-join the map-spawned controller.
    - `crates/ow-combat/src/hit.rs`: calls `harness_join_controller(vm, controller)?` in `spawn_player` and
      `harness_join_controller(vm, mind)?` in `adopt`, right after setting `WorldInfo` and before Possess-like writes.
    - `crates/ow-combat/src/run.rs`: wraps `"spawn"` and `"player"` in `Run::step` with `WriteMark::now(&self.world.vm)`
      in `Off` so any `NotYet` escaping after writes (such as an unloaded link in `ControllerList`) carries the
      partial-writes prefix (preserving `Missing` kind and record) and latches `Run`'s sticky stop.
- **Prerequisite note:** PR #824's Off `WorldController` and `ControllerPool` handlers on `WorldQuery` landed on
  `origin/main` in #822 (`ow_combat::links5_13_14::install_queries`, wired in `cmd/combat.rs`); synthetic tests
  below exercise those production queries directly over `WorldInfo.ControllerList`.
- **Review r1 (#830, 2026-12-04):**
  - Rebased cleanly onto `origin/main` (`8bda5b94f`), preserving both regression suites in
    `crates/ow-combat/src/run/tests.rs`.
  - **Off `Spawn` `WorldInfo` residency (`crates/ow-world/src/actors.rs`):** checked `resident_for_join(vm,
    world_info)` in `Off` before allocating class defaults or reading `WorldInfo.NetMode` / `TimeSeconds`, so a
    short-slot or unloaded `WorldInfo` holder surfaces typed `NotRead` (`RECORD_CONTROLLER_JOIN`, unmarked, zero
    writes) rather than `VmError::Heap`. Added `off_spawn_with_short_slot_world_info_returns_not_read_before_reading_fields`.
  - **Off `Spawn` controller template preflight (`crates/ow-world/src/actors.rs`):** split `plan_controller_join`
    into `plan_controller_join_inner(vm, c, check_duplicate)` so pre-allocation template preflight keeps residency,
    declaration, cycle, and write-compatibility checks without rejecting a template `source` already in
    `ControllerList`, leaving duplicate checking to `join_controller(vm, actor)` on the freshly allocated `ObjRef`.
    Added `off_spawn_from_harness_controller_template_already_in_controller_list_succeeds`.
  - **`hit::spawn_player` ordering (`crates/ow-combat/src/hit.rs`):** writes `controller.Role` and
    `controller.WorldInfo`, immediately calls `harness_join_controller(vm, controller)`, and only then writes
    `pawn.Role` and `pawn.WorldInfo`, matching `NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md` section 4.2. Added
    `spawn_player_joins_controller_before_writing_pawn_role_and_world_info`.
  - **Production query assertions (`crates/ow-combat/src/run/tests.rs`, `crates/ow-cli/src/cmd/combat/tests.rs`):**
    asserted `EngineQuery::WorldController` at indices `0..=3` (`[extra_player, mind, map_player, None]`) and
    `EngineQuery::ControllerPool` skipping the AI `mind` (`Ok(None)`) via `links5_13_14::install_queries` and
    `cmd/combat.rs`'s `world(...)`.
  - **CLI mission regression & literal log checks (`crates/ow-cli/src/cmd/mission.rs`,
    `crates/ow-world/src/world/tests.rs`, `crates/ow-combat/src/run/tests.rs`,
    `crates/ow-mission/src/bridge/adopt_tests.rs`):** added `mission_run_script_mode_joins_controller_in_off_and_logs_unverified`
    and switched all harness-join log assertions to literal expected strings containing `(UNVERIFIED)`.
- **Tests (synthetic fixtures, section 7 "The join" items 1–8):**
  - `crates/ow-world/src/world/tests.rs` (`controller_list_join_tests`): newest-first harness joins + log line,
    Reference no-op, missing `ControllerList` / missing `WorldInfo` no-ops vs unloaded `WorldInfo` holder `NotRead`,
    missing `NextController`, mistyped `ControllerList`, incompatible `ControllerList` class via `Heap::check_write_in`
    with zero writes, loop, duplicate, unloaded chain link `NotRead`, `bDeleteMe` skip, and Off spawn place
    (`PostBeginPlay` & `SetInitialState` see controller absent, nested `PostBeginPlay` spawn links `[outer, inner]`,
    `bPendingDelete`-only linked, `bDeleteMe`/destroy not linked, base-search refusal stays out of list).
  - `crates/ow-combat/src/run/tests.rs` (`controller_list_joins_across_combat_steps_and_marks_unloaded_link_sticky`):
    map-route pre-existing head preserved newest-first across `spawn:` and `player:` (`[extra_player, mind, map_player]`),
    Reference untouched, and `player:` / `spawn:` unloaded-link `NotRead` with partial-writes prefix latching
    `Run::sticky_stop`.
  - `crates/ow-mission/src/bridge/adopt_tests.rs` (`mission_script_new_joins_in_off_only_and_adopt_does_not_rejoin`) and
    `crates/ow-mission/src/slice/tests.rs` (`fire_mission_slice_stays_green_with_joined_controller_in_off`):
    `MissionScript::new` and `FireMissionSlice::new` join in `Off` only, and `MissionScript::adopt` does not re-join.
- **Verified:** automated workspace build and tests, `tests/crate_edges_test.py`, `tools/leak_gate.py`, and
  `tools/decisions_index.py` (counts in the lane hand-back).
- **Not verified:** everything in the running game.
- **Sensitive files:** none.
- **Review r2 (#830, 2026-12-04):**
  - `crates/ow-combat/src/run/tests.rs` & `crates/ow-cli/src/cmd/combat/tests.rs`: updated both `ControllerPool`
    assertions to query the AI mind's actual mapped health resource (`ResourcePoolManager` -> `Definition.Resource`),
    asserting `ow_world::pools::existing_pool` finds the pool first and then asserting
    `EngineQuery::ControllerPool` skips the AI mind (`Ok(None)`).
  - `crates/ow-combat/src/run/tests.rs`, `crates/ow-cli/src/cmd/mission.rs`, &
    `crates/ow-mission/src/bridge/adopt_tests.rs`: compared the full exact expected harness-join log line (including
    each joined controller's `object_path`) rather than prefix/suffix checks.
