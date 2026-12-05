## 2026-12-05: Implement Off Actor.Destroy engine notification and GearboxMind destroy tail

AI-assisted (Antigravity / Gemini 4 Neon). Lane `IMPL-ACTOR-DESTROY-ENGINE-NOTIFICATION` (clean room from
[NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md](../../verification/NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md) and
[2026-12-05-07-native-actor-destroy-engine-notification.md](2026-12-05-07-native-actor-destroy-engine-notification.md)).
Status: **UNVERIFIED** in the running game; `ParityMode::Reference` is unchanged.

## Context

Link 3 (`kill_enemy`) reached `WillowMind.Destroy()` and stopped at `NOTIFICATION_NOT_READ` in
`crates/ow-world/src/actors.rs`, with `LOOKUPS_NOT_READ` and `RULE_ENGINE_NOT_READ` immediately behind it.
`NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` (PR #880, decision `2026-12-05-07`, with Approved Hub Ruling R1)
recorded the full `PostScriptDestroyed` chain across `Actor`, `Controller`, `PlayerController`, `GearboxMind`,
`WillowMind`, `Pawn`, and all L3/L5 subclasses (`WillowWeapon`, `WillowInventory`, `WillowPickup`, `WillowProjectile`,
`WillowAIPawn`, `InteractionProxy`, `PawnInteractionProxy`, `ResourcePoolManager`).

## Decision

Update `crates/ow-world/src/actors.rs` (with unit tests in `crates/ow-world/src/actors/destroy_notification_tests.rs`
and updated controller-destroy tests in `crates/ow-world/src/world/tests.rs`) in `ParityMode::Off` only
(`ParityMode::Reference` remains completely unchanged):

1. **Uniform load-free, write-free engine notification (`AActor::PostScriptDestroyed`):** replace
   `NOTIFICATION_NOT_READ` with `plan_engine_notification` across all actors (generic actors, pawns, and controllers),
   inspecting `WorldQuery::globals` (`WillowGlobals` / `GearboxGlobals` / `GearboxEngineGlobals`) without loading:
   - Exact no-op when `WillowGlobals` is absent, or each nullable manager is `None`, empty, or interface-mismatched;
   - `TheEffectsCoordinator.Processes` and `TheGFxManager.MoviePools` (gated load-free on
     `GearboxFramework.IGFxActorMovie` via `CodeIndex::implements_resolved_chain` / `ClassTable::is_child_of`): under
     Approved Hub Ruling R1 (`2026-12-05-07` extending `2026-12-04-05`), opt-in `HeadlessDestroyPresentation`
     (`enable_headless_destroy_presentation`, Off-only) logs a harness input line at commit and skips those two pure
     visual/UI manager cleanups; when disabled, they refuse write-free before `bPendingDelete` with typed `NotPorted`
     (`EFFECTS_COORDINATOR_NOT_PORTED` / `GFX_MANAGER_NOT_PORTED`);
   - `ThePopulationMaster` (`OpportunityList` and, on `WillowPopulationMaster`, both `VehicleSpawnStationSlots`
     entries' `PooledVehicles`) and `TheTargetableList` (requiring BOTH `FullTargetableList` empty AND
     `TargetableAllegianceMap` zero/empty, gated load-free on `Engine.ITargetable`): always refuse write-free with
     typed `NotRead` (`POPULATION_MASTER_NOT_READ` / `TARGETABLE_LIST_NOT_READ`) when non-empty on matching actors,
     regardless of `HeadlessDestroyPresentation`.
   - **Post-`Destroyed()` live re-check:** `destroy_preflight` runs load-free and write-free before `bPendingDelete`
     (emitting zero R1 log lines), and `world_drop` re-checks the live state of all four `WillowGlobals` managers and
     `MyRuleEngine` right after `Destroyed()` returns (emitting R1 logs only at commit time, and marking any refusal
     triggered by a `Destroyed()` callback activating a manager or rule engine with `PARTIAL_WRITES`).
2. **`GearboxMind` destroy tail (`AGearboxMind::PostScriptDestroyed`):**
   - Remove `LOOKUPS_NOT_READ` unconditionally (the discarded `GetGearboxEngineGlobals()` / `TheAIFactory` lookup is an
     exact dead-code no-op);
   - Replace `RULE_ENGINE_NOT_READ` with `plan_rule_engine_teardown` and `world_drop` commit: when `MyRuleEngine ==
     None`, exact no-op; when `MyRuleEngine` is resident and idle (`RunningRules` has no non-None entries, and either
     `TheAIFactory == None` or both `CurRuleSet == None` and `RuleSetStack` is empty), empties `RunningRules` and
     `RuleSetStack` (if non-empty) and clears `MyRuleEngine = None`; otherwise refuses write-free before
     `bPendingDelete` with typed `NotRead` (`RULE_ENGINE_ACTIVE_NOT_READ`).
3. **L3/L5 actor coverage and `PlayerController` pre-notification clears:** `WillowWeapon`, `WillowInventory`,
   `WillowPickup`, `WillowProjectile`, `InteractionProxy`, `PawnInteractionProxy`, and `ResourcePoolManager` use the
   uniform `Actor` destroy path, `WillowAIPawn`/`WillowPawn` use `Pawn`'s, and `PlayerController` clears declared
   `CheatManager`, `PlayerInput`, and `NavigationHandle` fields to `None` before the controller unlink step.
4. **Strict preflight validation:** checks residency (`!is_unloaded`, `!is_failed`, full slot count), scalar
   `array_dim == 1` (and `array_dim == 2` struct elements for `VehicleSpawnStationSlots`), declared `PropKind`, and
   `Heap::check_write_in` dry-runs before writing `bPendingDelete`.

## Verification and open items

- **Verified in the running game:** nothing yet; every rule remains `UNVERIFIED` until confirmed via the bl-sdk checks
  in section 7 of `NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md`.
- **Automated tests (synthetic fixtures only):** 9 new tests in
  `crates/ow-world/src/actors/destroy_notification_tests.rs` plus updated controller-destroy tests in
  `crates/ow-world/src/world/tests.rs` (covering absent/None/empty globals across all L3/L5 actor classes, R1
  `TheEffectsCoordinator` and `TheGFxManager` opt-in/refusal, always-`NotRead` `ThePopulationMaster` including
  `VehicleSpawnStationSlots` and `TheTargetableList` including map-only `TargetableAllegianceMap` under both headless
  settings, post-`Destroyed()` callback live re-checks with `PARTIAL_WRITES` and commit-only R1 logging, all
  `MyRuleEngine` idle/active branches including all-`None` `RunningRules`, `PlayerController` clears, unloaded
  stand-ins, corrupt declarations, package-backed load-free interface checks with zero class-code loads, and
  `ParityMode::Reference` invariance).
- **Left out of scope:** non-empty `ThePopulationMaster` / `TheTargetableList` runtime cleanup, active `RuleEngine`
  rule stopping and `TheAIFactory` pool release, and wiring `HeadlessDestroyPresentation` from higher-level crates
  (not needed for current L3/L5 headless worlds where the four managers are absent/empty).
