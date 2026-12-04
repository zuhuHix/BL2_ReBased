## 2026-12-04: Links 5, 13 and 14 past the spawn: death roll and PlayInjured

AI-assisted (Antigravity / Claude Opus 5.5 and Gemini 4 Neon). Lane IMPL-LINKS-5-13-14-TAIL, on
fix/rust-links-3-4-tail (#822 at cbadaac6, stacked on #815), so the gate can measure it. Clean room: implemented from
docs/verification/NATIVE_LINKS_5_13_14_TAIL.md (#821 as landed on main) sections 3, 4, 6, 7 and 8 alone; this lane did
not read the executable, `local/analysis/`, Ghidra or REA output. No session was run. Every rule is UNVERIFIED in the
running game. Off only; Reference unchanged. Section 5 (the `MountDeathNotify` order tripwire in
`crates/ow-combat/src/run.rs`) is lane D's and is not touched.

- **What was decided**, in `ow-combat` (`links5_13_14`) unless named:
  - **the death roll's two engine queries** (section 3), registered in the combat world (`ow-cli` `combat::world`,
    first-wins): `WorldController { index }` walks `WorldInfo.ControllerList` then `NextController` (an unloaded link
    `NotRead`, a loop `VmError::Script`); `ControllerPool { resource }` answers `Ok(None)` for anything outside
    `PlayerController` (class table only) or with no `ResourcePoolManager`, else checks `ResourcePools` (16 object
    slots, even when `PoolMaps` has no entry for that manager) and reads the read-only `pools::existing_pool` path
    (`ow-world` `pools.rs`: `existing_pool` made public, its body moved into `existing_pool_in`, which takes the map's
    slot for a caller holding only the object space; behaviour unchanged). `pools::controller_pool` is not used (it
    writes `ResourcePoolManager`). A manager with no valid pool and a driven `Vehicle`: `VEHICLE_POOL_LOOKUP`
    (`NotRead`), else `Ok(None)`. A found pool's `Definition` and that definition's `Resource` must be declared objects
    (checked; the identity stays the map's). Unloaded manager, slot pool or definition: `NotRead`. Data errors travel
    through the attribute system typed (`VmError::into_attr_typed`);
  - **`StatusEffectsComponent.ClearDenStats()`** (section 4): `ActiveStatusEffects` declared an array; empty nothing,
    else `NotRead` "ClearDenStats: the per-type clear";
  - **`AdjustDamage`'s instigator factors** (section 6; `damage.rs` stage 3, Off branch only): an unloaded instigator
    controller is `NotRead` before class dispatch; otherwise the three factors are read only from `DamageInstigatorWPC`,
    the instigator when its resident class is `WillowPlayerController` or below (by `by_path` and `is_child_of`, never a
    load); else 1, reading nothing. The three fields must be declared as `FloatAttribute` or `Float` on that controller,
    else `VmError::Script`; an unloaded victim `NotRead`. Reference keeps the old reads;
  - **`PlayInjured`** (section 7): the combat set-up resolves `WillowGame.WillowMind`'s chain's interface tables
    (`Vm::resolve_interface_tables`, logged as a harness input; a class not loaded is logged and resolves nothing);
    `GetBalancedActorTypeIdentifier()` (bound on `IBalancedActor`, `WillowPawn`, `WillowAIPawn` and `WillowPlayerPawn`,
    dispatched on the receiver's resident class) gives the name of `ObjectArchetype` on `WillowPlayerPawn`, the name of
    `BalanceDefinitionState.BalanceDefinition` (the struct's first field must be that object) on `WillowPawn` and
    `WillowAIPawn`, and `NotRead` outside `WillowPawn`; None for none; an unloaded definition or archetype `NotRead`;
    returned as the declared function's name or string. The engine's "<uninitialized>" text does not arise (every heap
    object is named);
  - **`WillowLeviathanService.RecordCharacterDownEventForPlayer`**: **hub ruling (2026-12-04): approved as an Off-only
    logged no-op stand-in.** Under the `DownTelemetryNoOp` setting (the slice gate's combat set-up turns it on, logged)
    each call logs one harness-input line and writes nothing; without it `NotRead`;
  - **`SkillEffectManager.NotifySkillEvent`** (section 8): `ActiveSkills` declared an array of objects, else
    `VmError::Script`; then `NotRead` "NotifySkillEvent: the skill handlers and the trailing bookkeeping", decided
    before the dirty-bit write (the trailing call is not read, so an empty list is not shown to be a no-op);
  - **`AttributeDefinitionBase.ResolveContext` in the combat world**: the shared wrapper
    (`ow_inventory::equip::natives::resolve_context_native`) bound keep-existing, with the prefix decided by #518's
    three counters: a `NotYet` loses the walk's prefix and gets it back once only when a counter moved since entry;
    kind and record kept. The pack-wiring audit's allowance (`ow-cli` `combat::shared_wrapper_shadow`) gains that key
    between `links5_13_14.rs` and the two packs that give it up in a world registering them too (only the pack-wiring
    test and the after-login census do).
- **Wiring:** `lib.rs` (the module), `go_down.rs` (one `register` call, the natives of sections 4, 7 and 8),
  `damage.rs` (stage 3's Off branch), `ow-world` `pools.rs` (`existing_pool` / `existing_pool_in`), `ow-cli`
  `combat.rs` (the queries, `ResolveContext`, and the shadow allowance), `pack_wiring_tests.rs`, and `slice_gate.rs`
  (the mind tables and the telemetry stand-in, next to the other harness inputs).
- **Tests** (`links5_13_14_tests.rs`, 14 tests on invented classes; the note's section 10): the controller walk (order,
  past the end, an empty list, an unloaded link with no load, a loop); the pool query (a mind skipped, no manager
  skipped, a pool counted with nothing written and `ResourcePoolManager` unchanged, a stale GUID, the vehicle refusal, a
  mistyped `ResourcePools` with and without a map entry, unloaded manager, slot pool, definition and controller); the
  installed handlers through the attribute world, first-wins, data errors back as `VmError::Script`; `ClearDenStats`;
  the factors (an AI at 10% reading nothing, a player's factors at 10% and 40%, the gun factor, an unloaded victim,
  unloaded player and AI controllers with the class-code load counter unchanged, a mistyped modifier); the identifier
  (both branches dispatched by class, None, unloaded definition and archetype, a class outside `WillowPawn`, mistyped
  and reordered declarations); `NotifySkillEvent` (the dirty bit unchanged, mistyped field and element kind); the
  counted prefix (no counter moved: no prefix, kind kept; after a write: once); the interface tables on an invented
  decoded package (cold `NotRead`, resolved at set-up, then answered with nothing loaded); the telemetry stand-in;
  Reference binds, installs and logs nothing.
- **Review of #824, r1 (Sol, xhigh):** six fixes on top of fcdebdb8:
  1. `AdjustDamage` (`damage.rs`): Off residency checks for pipeline, victim and instigator now run before `reset_summary`
     and before any health/controller reads; Off victim health is read load-free (`victim_health_off`) enforcing float
     declarations without coercing via `number`; Off controller classification uses the class table only (`by_path` /
     `is_child_of`), never `find_class`.
  2. `GetBalancedActorTypeIdentifier` (`WillowPlayerPawn`): validates `ObjectArchetype`'s declaration and prefers the
     heap's recorded spawn template (`heap.archetype`) over the copied property slot.
  3. `damage_instigator_wpc`: checks residency and class once; factor declarations are validated only by the branch
     (`gun_factor` vs `melee_factor`) that reads them.
  4. `gun_factor`, `melee_factor` and `scale_damage`: reject non-finite thresholds, multipliers, health values and
     multiplication overflow (`VmError::Script`).
  5. `controller_pool`: validates `PoolGUID` as a scalar plain byte (`PropKind::Byte`, `array_dim == 1`) before calling
     `existing_pool_in`, rejecting `ByteAttribute` and static byte arrays.
  6. `world_controller`: uses a `BTreeSet` (N7-compliant, avoiding `std::collections::HashSet`) for cycle detection with
     the 4,096 bound while keeping traversal order.
  Four new tests in `links5_13_14_tests.rs` cover cold `AdjustDamage` native calls, spawn-template `heap.archetype`,
  per-branch factor validation, non-finite/overflow rejection, `PoolGUID` malformed declarations and multi-node cycles.
- **Review r2 (#824, Sol high):** five fixes on top of 4fc773ac:
  1. `AdjustDamage` (`damage.rs`): `victim_health_off` now runs before `reset_summary` (passing `(health, max_health)`
     into `adjust_damage_stages`), so a resident victim with a cold health-pool manager or slot pool returns `NotRead`
     without erasing `DamageSummary`.
  2. `damage.rs`: stage 2 uses load-free `level_of_off` (class-table checks only, never `is_player_controller` /
     `find_class`), and stage 3 reuses the WPC resolved once in setup.
  3. `victim_health_off`: checks `r.index < POOL_SLOTS` before checking manager residency/declaration so an
     out-of-range `HealthPool` index with a cold manager falls back to `HealthVar`/`HealthMaxVar` (matching
     `pools::resolve`).
  4. Scalar health (`CurrentValue`, `MaxValue`, `HealthVar`, `HealthMaxVar`), stage-3 factor, and `ObjectArchetype`
     declarations require `array_dim == 1`.
  5. `world_controller`: separates the cycle error ("the controller list loops") from the traversal-limit error
     ("exceeds the traversal limit").
- **Measured:** see the GATES row of this lane.
- **Verified:** the tests on invented data. **Not verified:** everything in the running game.
- **Sensitive files:** none.
