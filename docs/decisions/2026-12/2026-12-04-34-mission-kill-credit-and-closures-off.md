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
  `Reference`, logged when enabled); wires `MissionTracker.NotifyPawnDied` during normal `MissionScript::bind_natives`
  in `ParityMode::Off` via `ow_combat::death::route_notify_pawn_died` (single shared binding owner across `ow-combat`
  and `ow-mission`, zero shadows in either registration order, `Reference` kept on the combat placeholder); exposes
  explicit Off-only strict binder `MissionScript::bind_record_item_spawned_telemetry`; adds finite and `i32`-range
  checks plus `class_code_loads()` partial-write tracking in Off `GetCurrencyReward`.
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
- Reconciling `WillowLeviathanService.RecordItemSpawnedEventForPlayer` ownership with `ow-combat/src/l5_pickup_spawn.rs`
  is deferred to a follow-up integration lane. (`MissionTracker.NotifyPawnDied` now uses a single shared route in
  `ow-combat/src/death.rs` so `MissionScript::bind_natives` wires Off kill credit onto the normal death path while
  `Reference` and combat-only runs keep the placeholder.)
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

### Review r1 hardening (2026-12-06)

- **Collection & branching objective sets in `MissionSystem` (Off only; `Reference` unchanged):** `MissionSystem::new`,
  `read_set`, `activate_set`, `advance_sub_set`, `apply_update`, `evaluate_set`, `can_update_objective_object`,
  `objective_state`, and `tracker_lines` now handle `MissionObjectiveSetCollectionDefinition` (up to 4 sub-sets via
  `ObjectiveSetDefinitions`) and `MissionObjectiveSetBranchingDefinition` (`BranchedObjectiveDefinitions`) end-to-end
  through `MissionSystem` kill credit. Unknown objective-set subclasses remain refused in Off mode.
- **Kickoff guards & accepting-player propagation (`SetActiveMission` / `ActivateMission`):** `set_active_mission`
  enforces authority (`Role == ROLE_Authority`), non-plot-critical / non-activation player-level early-exit gate when a
  tracked mission already exists, mission-record existence (`mission == self.definition()` and `has_record()`), status
  neither `NotStarted` nor `Failed`, and `bHeardKickoff == false`; `set_status` and `MissionScript::n_activate`
  propagate `ActivatingPlayer` and authority through `set_active_mission`.
- **Staged `NotifyPawnDied` pass snapshots:** `MissionSystem::notify_pawn_died` runs Pass 1 (direct
  `MissionObjectiveToUpdateOnDeath`), then takes a live multimap snapshot when Pass 2 (`KilledStatID`) is reached, then
  takes a live multimap snapshot when Pass 3 (`AllegianceKilledStat`) is reached, re-validating `KillRestrictions`
  after intervening callback mutations and reporting `after_partial_writes` accurately.
- **Decode-skipped objective/set validation:** `read_set` and `validate_sets_for_activation` validate consumed
  mission/set/objective properties via `DefStore::is_skipped_or_inherited` (allowing clean instance overrides) before
  constructing, accepting, or restarting in Off mode.
- **Normal death path wiring (`ow-combat` + `ow-mission`):** `ow_combat::death::route_notify_pawn_died` provides single
  shared ownership of `WillowGame.MissionTracker.NotifyPawnDied`, called automatically by `MissionScript::bind_natives`
  in `ParityMode::Off` (zero shadows in either registration order; `Reference` unchanged).
- **Off availability (`CanStartMission`):** supports `Failed` missions (`Status::Failed`), enforces `!IsMissionBlocked`
  (both tracker state and `MissionTracker.{GlobalBlockerMission, BlockedMissions}`), requires `bRepeatable`,
  `Dependencies`, `ObjectiveDefs`, and `InitialObjectiveSet`, and evaluates live validated dependencies.
- **Classifier, name safety, alternate reward, progress, currency, and `Reference` restore:** `class_id_is` checks
  `!layout.is_defined()` before path equality; `classify_damage_causer` refuses non-`Engine.Actor` `DamageCauser`
  implementers cleanly (`NotPorted` for the interface-to-actor getter); checked name lookups (`names.get`) replace
  panicking `.text(...)` in `kill_credit.rs`; `ShouldGrantAlternateReward` checks `ObjectiveDefs` membership and
  `ObjectivesProgress` bounds and short-circuits `true` before dereferencing later members; `GetObjectivesProgress`
  leaves the out array untouched when no mission record exists and skips completed objectives (`bIncludeCompleted =
  false`) in the reset pass; `GetCurrencyReward` tracks `vm.class_code_loads()` for partial-write marking and
  bounds-checks Off rewards against `i32::MIN..=i32::MAX` without wrap; `Reference` skips `StatId` reads and never
  populates Off kill listeners during `load_state`.

### Review r2 hardening (2026-12-06)

- **Branching & collection completion (`NATIVE_MISSION_DISPATCH.md` B2/B3):** branching sets complete when all primary
  `ObjectiveDefinitions` are complete OR when every `BranchedObjectiveDefinitions` entry is complete; collection sets
  require every active sub-set complete with `bCanCompleteMission == true`, restart evaluation when an auto-advanced
  sub-set's `NextSet` has `bCanCompleteMission`, activate sub-sets with id 4 only when count `<= 4`, and fire the
  collection event with link id 6 (`link::COLLECTION_COMPLETED`).
- **`ObjectiveDefs` membership (`NATIVE_MISSION_DISPATCH.md` B1):** `CanStartMission` validates `ObjectiveDefs` element
  kinds, and direct `NotifyPawnDied` / queued `UpdateObjective` paths require membership in live `ObjectiveDefs` in Off.
- **Bridge activation guards & rollback:** `MissionScript::n_activate` strictly requires `MissionTracker.Role` (no
  authority fallback) and reads live `MissionTracker.ActiveMission` / tracker state into `has_tracked_mission`;
  `ow_combat::death::route_notify_pawn_died` installs `mission_handler` only after `register_native_for` succeeds.
- **Listener revalidation, live activation data, reentrant progress, and `Reference` restore:** `NotifyPawnDied`
  retains all listeners in snapshot order across callbacks (re-evaluating initially failing listeners when their turn
  arrives); `new` and `validate_sets_for_activation` check `is_skipped_or_inherited` on `MissionDialogGroup` and
  `MissionWeapon.MissionObjective` and activate live `InitialObjectiveSet`; `active_incomplete_objective_refs` treats
  objectives whose progress already meets `ObjectiveCount` as complete for reentrant `GetObjectivesProgress`;
  `Reference` `load_state` rejects Off-only `status=4` and `subset=` lines.
