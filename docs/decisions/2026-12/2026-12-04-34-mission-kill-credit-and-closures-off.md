## 2026-12-04: Implement mission kill-credit, `ow-mission` `NotRead` closures, and reward telemetry stand-in in Off

AI-assisted (Antigravity / Gemini 4 Neon). Clean-room implementation (`IMPL-MISSION-KILL-CREDIT-AND-CLOSURES`)
strictly inside `crates/ow-mission/` from `docs/verification/NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md` (PR #851,
decision `2026-12-04-29`, sections 2 and 4) alone; no decompiler or raw analysis files were read. `ParityMode::Reference`
is unchanged. **Every implemented rule remains `UNVERIFIED` in the running game.**

### Context

The Phase 4 Sanctuary and Maya vertical slice had five remaining `ow-mission` `NotRead` / kill-credit gaps recorded in
`NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md`:

1. `MissionTracker` kill-stat multimap `(StatId, Objective)` lifecycle and `MissionTracker.NotifyPawnDied` with full
   `KillRestrictions` (`DamageCauserType`, `DamageType`, critical flags, `HitRegionName`, `bMissionWeapon`).
2. `MissionTracker.CanStartMission` and `SetMissionStatus(..., Active)` accepting `Complete` repeatable missions.
3. `MissionTracker.SetActiveMission` letting `bPlotCritical` missions unconditionally overwrite
   `PendingMissionKickoff`.
4. `MissionTracker.GetObjectivesProgress` with the reset flag true calling `IsMissionObjectiveComplete` (with
   `TranslateObjectiveCount`) and zeroing incomplete active `bAllOrNothing` slots.
5. `MissionDefinition.ShouldGrantAlternateReward` using `TranslateObjectiveCount(ObjectiveCount)`, plus
   `MissionDefinition.GetItemRewardsForPlayer` playthrough max-level cap (50 on playthroughs 0/1) and explicit opt-in
   headless Off telemetry stand-in for `WillowLeviathanService` item-spawned telemetry (Hub ruling 2 in `2026-12-04-29`).

### Decision

Implement all five items in `ParityMode::Off` only, keeping `ParityMode::Reference` unchanged and every preflight
strictly read-only and load-free (`array_dim == 1` scalar checks, residency checks without lazy loads, finite float
checks):

- **`crates/ow-mission/src/tracker/kill_credit.rs`:** adds `KillStatMultimap` and `SetStatLifecycle` (primary,
  collection sub-sets capped at 4 with `advance_sub_set`, and `MissionObjectiveSetBranchingDefinition`
  `BranchedObjectiveDefinitions` symmetric register/unregister), `classify_damage_causer` (including swapped
  `WT_SMG` -> 5 and `WT_AssaultRifle` -> 3, `WillowDamageArea` owner promotion, projectile types, vehicle/turret
  weapons, `WillowDmgSource_Melee` override 10, and minion `PlayerMaster` override 11), `passes_kill_restrictions`
  (all five clauses including `bMissionWeapon` Cases A, B with fitted `OffHandWeapon`, and C), and read-only
  `plan_pawn_died` (leaving non-empty `DefendMissions` as `NotYet { NotPorted }`).
- **`crates/ow-mission/src/tracker.rs`:** wires the kill-stat multimap into set activation/completion/repeatable
  reset/restore; adds `translate_objective_count`; closes the `bRepeatable` `Complete` `NotRead` in `can_start` and
  `set_status` (clearing active sets, stat listeners, progress, completed objectives, and completed sets before
  reactivating); closes the `bPlotCritical` pending-kickoff `NotRead` in `set_status` and adds `set_active_mission`
  and `notify_pawn_died`.
- **`crates/ow-mission/src/bridge.rs`:** closes `GetObjectivesProgress`'s `bAllOrNothing` reset-flag `NotRead` with
  load-free active-objective preflight and `check_out`; updates `ShouldGrantAlternateReward` in Off to walk `NextSet`
  load-free (refusing cycles cleanly) and compare against `TranslateObjectiveCount(ObjectiveCount)`; adds
  `item_reward_max_level_cap_for` / `MissionScript::item_reward_max_level_cap` (50 on playthroughs 0 and 1, UVHM DLC +
  OP cap on playthrough 2) and the explicit opt-in Off-only `ItemSpawnedTelemetryNoOp` /
  `enable_item_spawned_telemetry_no_op` / `record_item_spawned_telemetry` stand-in (Hub ruling 2, refused in
  `Reference`, logged when enabled); exposes explicit Off-only strict binders `MissionScript::bind_notify_pawn_died`
  and `MissionScript::bind_record_item_spawned_telemetry` (skipping only confirmed absence and refusing duplicate
  registrations without `is_bound_unaudited` set-up bypasses, so `ow-combat` worlds keep single ownership with zero
  shadows until the follow-up integration lane transfers ownership); adds finite float checks in Off
  `GetCurrencyReward`.
- **`crates/ow-mission/src/tracker/kill_credit_tests.rs`, `tracker/tests.rs`, `bridge/tests.rs`:** updates the three
  closed `NotRead` tests and adds synthetic unit tests covering section 4 test oracles 1–5, preflight/residency/scalar
  `array_dim == 1`/finite checks, playthrough cap, Hub ruling 2 telemetry stand-in, and `Reference` invariance.

### Verification

- Automated synthetic checks only (no live `bl-sdk` session run; every rule remains `UNVERIFIED` in game):
  - `cargo build --workspace -j 8` (0 warnings)
  - `cargo test --workspace -j 8 --no-fail-fast`
  - `python tests/crate_edges_test.py`
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`
  - Zero CR bytes verified across all touched files.

### Open items

- Every rule awaits live `bl-sdk` confirmation against the running game (`NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md`
  section 5), especially `OffHandWeapon` in Case B, Case C's immediate return without a balance check, and bitmask
  `ShouldGrantAlternateReward`.
- Removing `ow-combat/src/death.rs`'s placeholder `MissionTracker.NotifyPawnDied` binding (or wiring `ow-mission`'s
  binding ahead of `ow-combat`) and reconciling `WillowLeviathanService.RecordItemSpawnedEventForPlayer` ownership with
  `ow-combat/src/l5_pickup_spawn.rs` are deferred to a follow-up integration lane outside this `ow-mission`-only scope.
- `DefendMissions` handling in `NotifyPawnDied` and item-reward balance generation / pool rolls (`LOOT_LAYER`) remain
  typed `NotYet`.

### Pre-review 6-point self-audit (2026-12-04 / 2026-12-05)

Rebased onto `origin/main` (`ef0b55b3e`) and audited against landed PR #851
(`NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md`) and installed cooked UPK schemas (`WillowGame.upk`,
`GearboxFramework.upk`, `Engine.upk`):

- Fixed two cooked `WillowGame.upk` field-name mismatches in `crates/ow-mission/src/tracker/kill_credit.rs` (and
  updated synthetic fixtures in `kill_credit_tests.rs`):
  - `MissionObjectiveSetCollectionDefinition` declares `ObjectiveSetDefinitions` (not `SubObjectiveSets`);
  - `BodyHitRegionDefinition` declares `HitRegionName` (not `RegionName`).
- Aligned `MissionScript::n_record_item_spawned_telemetry` (`crates/ow-mission/src/bridge.rs`) and its synthetic
  declaration in `kill_credit_tests.rs` to `WillowGame.upk`'s actual 5-parameter signature
  `RecordItemSpawnedEventForPlayer(ForPlayer, Location, Inv, optional SourceResponsible, optional SourceDefinition)`
  (`Location` at index 1 instead of index 2), strictly validating `ForPlayer`/`Inv` residency, `Location` byte range,
  and optional `SourceResponsible`/`SourceDefinition` `Name` kinds.
- Hardened `SetStatLifecycle::set_primary_set` (`ObjectiveSetDefinitions`), `lookup_hit_region_name` (`HitRegionList`
  and `RegionBoneNames`), `n_item_rewards` (Off-mode `WillowPC` residency, strict scalar `Bool` `bGrantAltReward` on
  `MissionReward`, and `RewardItems` / `RewardItemPools` `PropKind::Array` checks), `n_alternate` /
  `n_objectives_progress` (`ObjectiveDefs` element kind checks and non-empty path guard), and `n_notify_pawn_died`
  (up-front tracker residency and `HitInfo` kind check) to reject malformed elements/kinds with `VmError::Script`.
- Ordered `ShouldGrantAlternateReward` to check `final_objective_set_readonly` before reading `ObjectiveDefs` so a
  missing `InitialObjectiveSet` returns `false` immediately, and confirmed `bMissionWeapon` Case C matches section 2.3.
- Allowed omitted optional `arg(2)` in `GetObjectivesProgress` while still strictly requiring `Value::Bool` when
  supplied. `ParityMode::Reference` remains unchanged; all rules remain `UNVERIFIED` in game.
- Narrowed residency checks strictly to dereferenced objects (checking `class_is` before `resident` in
  `classify_damage_causer`, `passes_kill_restrictions`, `check_mission_weapon`, and `plan_pawn_died`, and avoiding
  premature residency checks on un-dereferenced `WillowPC` / `ForPlayer` / `Inv` arguments), updated
  `MissionSystem::notify_pawn_died` to wrap `BehaviorError::Vm` with `after_partial_writes` after tracker or VM
  mutations (`count > 0 || before.moved(vm)`), and rejected non-`Object` `Mission` arguments in Off `CanStartMission`.
- Hardened Off property reads against skipped decode tags (`DefStore::is_skipped_or_inherited` in
  `kill_credit::scalar_prop`, `tracker::read_set` `StatId`, `bridge::item_reward_max_level_cap` `CurrentPlaythrough`,
  and `bridge::n_currency` `Reward` / `AlternativeReward` with post-`evaluate` `after_counted_writes`), refused
  unloaded/undefined class stubs in `class_id_is` / `classify_damage_causer` with `NotRead`, included
  `vm.class_code_loads()` in `notify_pawn_died` partial-write tracking, scrubbed remaining C++ name-type comments to
  `Name`, and added synthetic tests for direct, nested-struct, and inherited skipped tags plus unloaded
  `DamageTypeClass` stubs.
