## 2026-12-05: Close 13 gameplay, balance, skills, and VM NotRead stops in ParityMode::Off

AI-assisted (Antigravity). Lane `IMPL-GAMEPLAY-BALANCE-SKILLS-AND-VM-GAPS`, clean-room implementation from analyst
spec `docs/verification/NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md` (PR `#991`, landed on `main` at `6b49451f6`). No
executable or raw Ghidra output was read. No dependency and no bounds check changed. **`ParityMode::Reference` is
unchanged** (except reclassifying the Reference UCRT hex-float refusal from `NotRead` to `NotPorted` per `#991` §6.1).
All 13 rules remain **UNVERIFIED** in the running game until confirmed via `bl-sdk`.

- **Why:** Across six runtime crates (`ow-attr`, `ow-balance`, `ow-combat`, `ow-mission`, `ow-skills`, `ow-vm`), 13
  remaining `NotYet { Missing::NotRead }` boundaries had been documented by PR `#991`. Closing them in
  `ParityMode::Off` removes unread native stops across attribute value resolvers, balance caps/curves/DLC region tables,
  pawn default physics / collision copying / starting-value categories, mission subclass queries, skill deactivation,
  and VM string-to-float casts and local delegate calls.
- **What (all `ParityMode::Off` only; `ParityMode::Reference` unchanged; `0 native_shadows()`):**
  1. **`ow-attr` (`crates/ow-attr/src/value_resolvers/manufacturer.rs`, `weapon_type.rs`, `player_skill.rs`):**
     - `ManufacturerAttributeValueResolver` and `WeaponTypeAttributeValueResolver`: in `ParityMode::Off`, evaluate
       `ValueIfNotMatched` once unconditionally before checking the context class or matching entries (so randomized
       fallback data preserves RNG draw order on hits and misses), type-check the context against the expected base
       classes (`WillowInventory`/`WillowWeapon`/`WillowItem` for manufacturer, `WillowWeapon` for weapon type), and
       return the pre-evaluated `ValueIfNotMatched` when the context does not match or lacks `DefinitionData`
       (`ParityMode::Reference` keeps `NotRead` and lazy fallback evaluation).
     - `PlayerSkillAttributeValueResolver`: in `ParityMode::Off`, `AssociatedSkill == None` returns `Ok(0.0)` without
       querying `EngineQuery::PlayerSkill` (`ParityMode::Reference` keeps `NotRead`).
  2. **`ow-balance` (`crates/ow-balance/src/cap.rs`, `curve.rs`, `stage.rs`):**
     - `item_stage_cap`: removes the partial-upgrade `NotRead`; computes `cap = max_exp_level(upgrades).get()` and adds
       `min(op, 10)` only when `cap == 80`, otherwise returns `GameStage(cap)` with zero OP bonus.
     - `ExpPointsRequiredForLevel` (`curve.rs`, wired into `ow-mission` `bridge.rs::required` /
       `WillowPlayerController.GetExpPointsRequiredForLevel`): in `ParityMode::Off`, replaces the narrow shape gate with
       full `AttributeInitializationData` evaluation via `AttributeSystem::evaluate_init(..., world_info, None, cx)`,
       adds a warm `ExpCurveBaseCache` keyed by `(globals_definition, world_info, init_data)` so warm calls reuse the
       level-1 baseline without extra RNG draws, and subtracts/clamps at `0` only when the level-1 baseline evaluates
       above `0` (cold `level == 1` reuse, `level <= 0` handling, and cache-dirty triggers remain open / `UNVERIFIED`
       per `#991` §2.2); `ParityMode::Reference` keeps the original unconditional `checked_sub.max(0)` in
       `experience_required` unchanged.
     - `region_game_stage` (`stage.rs`): in `ParityMode::Off`, clamps the playthrough index against
       `GlobalsDefinition.RegionBalanceData.len() - 1`, reads `DownloadableExpansionDefinition.RegionBalanceData` when
       `DlcExpansion` is set, bounds-checks `idx < dlc_rows.len()` (else `RegionStage::DEFAULT`), and runs the shared
       region scan (`ParityMode::Reference` keeps `NotRead`).
  3. **`ow-combat` (`crates/ow-combat/src/default_physics.rs`, `starting_values.rs`):**
     - `default_physics::resident`: reclassifies the confirmed load-free residency guard from `Missing::NotRead` to
       `Missing::LayerAbsent("ow-defs")`.
     - `default_physics::default_physics`: non-`WillowAIPawn` pawns (`WillowPawn`, `WillowPlayerPawn`) use
       `archetype.Physics` when `!= PHYS_None`, else `PHYS_Falling`.
     - `default_physics::plan`: missing or non-`Engine.Pawn` `ObjectArchetype` returns an exact no-op (`Ok(None)`).
     - `default_physics::plan_set_collision` / `commit_set_collision` (shared by both `SetDefaultPhysics` and the bound
       `Engine.Actor.SetCollision` native in `bleed_natives.rs`): implements `Actor.SetCollision` for flag-only updates
       (`bBlockActors`, `bIgnoreEncroachers`) and `bCollideActors` `true -> false` when no attached components
       (`CollisionComponent`, `Components`, `AllComponents`) require component collision-state teardown / live
       attached-component refresh (refusing write-free with `Missing::NotPorted` when attached components are present,
       otherwise draining `Touching` reciprocally + `UnTouch` with a typed `TOUCH_DRAIN_LIMIT` refusal if contacts
       remain after 1,024 iterations, re-checking live flags and attached components across `SetPhysics`/`UnTouch`
       callbacks including initially-matching flags, writing flags, resolving `CollisionChanged()` live via
       resident-only `find_loaded_event` with zero post-write class-code loads, and setting `bNetDirty = true` if
       declared), while `bCollideActors` `false -> true` refuses write-free as `Missing::LayerAbsent("spatial
       collision")`. Post-write/code-load errors carry `after_partial_writes`.
     - `starting_values`: validates and walks `WillowCharacterClassDefinition.AttributeStartingValuesNew`
       (`array<AttributeCategory { Category: string, Attributes: array<AttributeBaseValueData> }>`) right after
       `AttributeStartingValues` per class in parent-first order.
  4. **`ow-mission` (`crates/ow-mission/src/side_missions.rs`):**
     - Removes the `if class != base` `NotRead` guard while keeping `is_child_of(class, base)` so
       `WillowPlayerController` and `WillowPendingLevelPlayerController` share the playthrough query.
  5. **`ow-skills` (`crates/ow-skills/src/action_skill/manager.rs`):**
     - Replaces the `NotRead` stop in `SkillEffectManager.DeactivateAllSkillsForInstigator(Controller)` with a live-index
       loop (`i = 0; i < ActiveSkills.len(); i += 1`) checking residency, matching `skill.SkillInstigator == controller`
       (including `None == None`), and invoking `Skill.Deactivate()` with zero arguments, marking post-write/code-load
       refusals with `after_partial_writes`.
  6. **`ow-vm` (`crates/ow-vm/src/interp/convert.rs`, `delegate.rs`):**
     - `CST_StringToFloat` (`convert.rs`): in `ParityMode::Off`, `c_strtod_for` matches `MSVCR100.DLL::_wtof` (hex-float
       prefixes, `inf`/`infinity`, and `nan` parse to `0.0`); `ParityMode::Reference` keeps `c_strtod` behavior with the
       UCRT hex-float refusal reclassified from `NotRead` to `NotPorted` per `#991` §6.1.
     - `DelegateFunction` opcode 42 (`delegate.rs`): in `ParityMode::Off`, removes the `NotRead` guard on bound local
       delegates so local and instance delegates share one unified dispatch path (live bound objects dispatch on the
       bound object; `Object == None` with non-empty `FunctionName` dispatches on `ctx`), uses resident-only receiver
       reads (`LayerAbsent("ow-defs")` with zero loads on unloaded receivers), treats `Heap::destroy` (`entry.destroyed`)
       as pending-kill alongside `bPendingDelete`/`bDeleteMe`, and refuses unbound (`FunctionName == ""`) or
       pending-kill/destroyed calls write-free, load-free, and before evaluating arguments with `NotYet::not_ported`
       until `ow-object`/`ow-vm` carry `DelegateProperty` source-delegate linkage metadata; `ParityMode::Reference` is
       unchanged.
  7. **Pre-Sol hardening (`ParityMode::Off` only; `ParityMode::Reference` unchanged):**
     - Wired `DefStore::is_skipped_or_inherited` -> write-free `NotYet { NotRead }` across Off semantic property reads
       in `manufacturer.rs`, `weapon_type.rs`, `player_skill.rs`, `curve.rs`, `stage.rs`, `default_physics.rs`,
       `starting_values.rs`, `side_missions.rs`, `manager.rs`, and `delegate.rs` (plus undefined class-stub guards
       `!layout.is_defined()` in `default_physics.rs`, `side_missions.rs`, `manager.rs`, and `delegate.rs`).
     - Fixed `delegate.rs` `mark_partial` in `ParityMode::Off` to track `vm.class_code_loads()` alongside slot clearing
       so a `NotYet` after cold class-code loading carries `after_partial_writes`.
- **Verification:**
  - Automated unit and synthetic-package tests across `ow-attr`, `ow-balance`, `ow-combat`, `ow-mission`, `ow-skills`,
    `ow-vm`, and the full workspace (`cargo test --workspace --no-fail-fast`, `cargo build --workspace`,
    `python tests/crate_edges_test.py`, `python tools/decisions_index.py --check --baseline origin/main`,
    `python tools/leak_gate.py --range origin/main..HEAD`, `git diff --check`).
  - Visual validation: none (logic/runtime changes only).
  - Real-game validation: none run; all 13 rules stay **UNVERIFIED** in the running game.
