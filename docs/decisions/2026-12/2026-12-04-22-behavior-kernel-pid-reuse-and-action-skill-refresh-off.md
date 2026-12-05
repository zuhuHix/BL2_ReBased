## 2026-12-04: BehaviorKernel allocators / PID reuse and Skill.Refresh ActionSkillArchetype completion in Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-BEHAVIOR-KERNEL-PID-REUSE, branched from `origin/main`
(`8bda5b94`). Clean room: implemented solely from the tracked verification notes
`docs/verification/NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md` (section 4, PR #833),
`docs/verification/NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md` (section 4, PR #835),
`docs/verification/NATIVE_BEHAVIOR_PROVIDERS.md`, `docs/verification/NATIVE_ACTION_SKILL.md`, and
`docs/verification/NATIVE_SKILLS.md`; this lane did not read `Borderlands2.exe`, `local/analysis/`, Ghidra, or REA.
No real-game session was run. **UNVERIFIED in the running game.**

- **Problem:**
  1. `ow-behavior`'s `BehaviorKernel` previously marked unregistered consumer `PID`s as permanently `Owner::Released`
     without a `ProcessDeathList` drain, LIFO `free_pids` reuse across ticks, shared `Providers` `(ProviderDef,
     RefCount)` table / `ProvidersIndexFreeList`, `ObjectVariables` / `ObjectVariablesIndexFreeList`, debug
     `watched_pid`, or `ProviderRemovalList` tracking (open questions 1–3 of `NATIVE_BEHAVIOR_PROVIDERS.md`,
     decision `2026-11-16-50`).
  2. `WillowGame.Skill.Refresh` and `WillowGame.Skill.ForceRefresh` were unbound in `ow-skills`, leaving timed skill
     expiry, `bDoNotShiftPastCurrentTime`, and the `ActionSkillArchetype` completion handshake
     (`CachedActionSkill` / `OnActionSkillWantsToDeactivate` / `IsDeactivateBlocked`, plus the `#835` section 4.1
     correction that `CachedActionSkill == None` jumps past timer expiration instead of deactivating) unimplemented.
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged):**
  - **`BehaviorKernel` allocators & `PID` reuse (`crates/ow-behavior/src/kernel/natives.rs`,
    `crates/ow-behavior/src/kernel/natives/pass2.rs`, `crates/ow-behavior/src/kernel/natives/pawn_providers.rs`):**
    - Tracked `Processes` with an explicit `process_death_list` queue, high-water mark `next_pid`, and LIFO
      `free_pids` stack shared by `RegisterBehaviorConsumer` and `WillowPawn.InitializeBehaviorProviders`.
    - `ForceUnregisterBehaviorConsumer` preflights handle shape and by-reference out writability (`with_pid` +
      `check_out`) before mutating kernel state, queues the `PID` onto `process_death_list` (keeping
      `Owner::Released` until the next kernel tick so same-tick registrations do not reuse it), clears `watched_pid`
      if equal, drops pending `provider_removal_list` entries for the `PID`, stops threads by removing the process,
      deduplicates and decrements `Providers` refcounts (returning zero-refcount slots to `ProvidersIndexFreeList`),
      frees owned `ObjectVariables` slots into `ObjectVariablesIndexFreeList`, releases dynamic behaviors, prunes
      pass-2 condition links, and writes `-1` to the caller's handle.
    - Added `ow_behavior::kernel::natives::tick(vm, seconds)` executing the three kernel tick phases: (1) drain
      `ProviderRemovalList`, (2) drain `ProcessDeathList` head-to-tail onto LIFO `free_pids`, and (3) tick active
      threads on surviving live consumers (with panic-safe path-matched restore in `lend`).
    - Kept `BeginNondeterministicProviderRegistration` as a handle-checked no-op in `Off` (handle unchanged,
      records the per-process flag without affecting single-player execution).
  - **`Skill.Refresh` / `Skill.ForceRefresh` (`crates/ow-skills/src/action_skill/refresh.rs`,
    `crates/ow-skills/src/action_skill.rs`):**
    - Bound `WillowGame.Skill.Refresh` and `WillowGame.Skill.ForceRefresh` in `ow_skills::action_skill::Pack` under
      `ParityMode::Off` only (`Reference` stays unbound).
    - Write-free, load-free, dispatch-free preflight checks receiver residency and `WillowGame.Skill` class, scalar
      declarations and finite floats on `Skill`, early no-op return when `SkillState == Deactivated (0)` or
      `Definition == None`, resident `Definition` and `WorldInfo`, `Definition` scalar fields, `ActionSkillArchetype`
      resolution chain (`SkillInstigator -> WillowPlayerController.Pawn -> WillowPawn.MyActionSkill`), method
      presence for `OnActionSkillWantsToDeactivate` / `IsDeactivateBlocked`, and `Heap::check_write_in` dry-runs
      before mutating any state.
    - Commit evaluates `CalculateStateBasedOnConstraints(false)`, applies `bDoNotShiftPastCurrentTime`, checks timed
      expiry (`StartTime + max(Duration, 0) <= now`) — skipping timer expiry when `ActionSkillArchetype != None` and
      `CachedActionSkill` remains `None` (`#835` section 4.1 correction to `NATIVE_ACTION_SKILL.md` section 12a),
      otherwise running the `OnActionSkillWantsToDeactivate` (once) + `IsDeactivateBlocked` handshake — dispatches
      `Deactivate` / `Resume` / `Pause` on state change, and handles the context-refresh tail (clearing
      `bForceRefreshModifiersNextTick` and advancing `NextContextUpdateTime` when `SkillEffects` is empty, or
      refusing `NotYet { NotRead }` for non-empty `SkillEffects` since `AdjustModifiers` is not yet ported). Mid-commit
      `NotYet` after any `WriteMark` movement carries `after_partial_writes`.
- **Tests (synthetic fixtures):**
  - `crates/ow-behavior/src/kernel/natives/tests/allocators.rs` (9 tests): same-tick non-reuse, cross-tick reuse,
    multi-death LIFO drain (B then A), shared `Providers` refcount (`2 -> 1 -> 0 -> free list -> reuse`),
    `ObjectVariables` free list cleanup + `watched_pid` reset + `ProviderRemovalList` drop/drain,
    `BeginNondeterministicProviderRegistration` on registered / `-1` / unknown `PID`, malformed handle preflight,
    `tick` death drain + surviving thread tick, and `ParityMode::Reference` unchanged.
  - `crates/ow-skills/src/action_skill/refresh_tests.rs` (8 tests): timed expiry without `ActionSkillArchetype`
    (including negative `Duration` clamping), timed skip with `ActionSkillArchetype != None` and `MyActionSkill ==
    None`, `ActionSkillArchetype` `OnActionSkillWantsToDeactivate` once + `IsDeactivateBlocked` true/false handshake,
    `bDoNotShiftPastCurrentTime` start-time pull-back, `ActionSkillCallback` pool refill on activate and pool
    preservation on deactivate, constraint `Pause`/`Resume` + `ForceRefresh` context tail + non-empty `SkillEffects`
    refusal, early no-ops / preflight refusals / mid-commit `after_partial_writes`, and `ParityMode::Reference`
    unchanged.
- **Verified:** automated workspace build and tests, `tests/crate_edges_test.py`, `tools/leak_gate.py`, and
  `tools/decisions_index.py` (exact counts in the lane hand-back).
- **Not verified:** every rule remains UNVERIFIED in the running game; non-empty `SkillEffects` modifier refresh
  awaits `Skill.AddSkillEffect` / `Skill.AdjustModifiers`.
- **Sensitive files:** none.
- **Review r1 (#844, 2026-12-04):**
  - `ow-skills/src/action_skill/refresh.rs` & `refresh_tests.rs`: updated `Skill.Duration` reader to require
    `PropKind::FloatAttribute` (matching the real `FloatAttributeProperty` declaration) and updated the synthetic
    `WillowGame.Skill` fixture to declare `Duration` as `PropKind::FloatAttribute` (with base/stack companions) plus a
    negative plain-float rejection test.
  - `ow-world/src/world.rs`, `ow-behavior/src/kernel/natives.rs`, & `ow-combat/src/run.rs`: added Off-only
    `WorldTickHooks` (`add_tick_hook` / `run_tick_hooks`) invoked from `World::tick` and `ow-combat`'s `Run::tick`,
    and wired `ow_behavior::kernel::natives::Pack::register` to register `natives::tick` automatically so production
    world advancement drains `ProcessDeathList` / `ProviderRemovalList` and ticks delayed behavior threads.
  - `ow-behavior/src/kernel/natives.rs`: added an unwind-safe `Pass1Guard` keyed by monotonic `binding_id` so neither
    an error after self-unregister nor a panic during pass 1 double-releases a shared provider slot or leaks a
    placeholder; keyed `Providers` slot deduplication on `ProviderDef` `ObjRef` identity rather than stock path
    string; added sequence-owner cleanup notifications (`set_sequence_owner_cleanup`) and provider-specific
    `ObjectVariables` / `dynamic_behaviors` cleanup during both `ProviderRemovalList` drain and
    `ForceUnregisterBehaviorConsumer`; required `c.has(0)` in `RegisterBehaviorConsumer` and validated the canonical
    `BehaviorConsumerHandle` `StructId` + scalar `Int` `PID` (`array_dim == 1`) in `ForceUnregisterBehaviorConsumer`.
  - `ow-skills/src/action_skill/refresh.rs`: switched preflight to `&Vm` with load-free `Vm::find_loaded_method`
    lookup (storing resolved `FuncId`s in `Plan`), tightened `require_resident` to reject short-slot objects and failed
    loads with `NotRead`, and moved `ForceRefresh`'s `bForceRefreshModifiersNextTick = true` write ahead of constraint
    evaluation (`calculate_state`) so constraint callbacks see it and post-write refusals carry `after_partial_writes`.
  - `ow-skills/src/action_skill/refresh_tests.rs`: replaced mocked pool/augment checks with a real refresh-driven
    deactivation test over a heap `SkillCooldownPool` object and added synthetic tests for all review fixes.
- **Review r2 (#844, 2026-12-04):**
  - `ow-skills/src/action_skill/refresh.rs` & `refresh_tests.rs`: dropped cached `wants_fn` / `blocked_fn` from `Plan`
    (keeping preflight lookups as presence checks only) and re-resolved `OnActionSkillWantsToDeactivate` and
    `IsDeactivateBlocked` against the action skill's current class and state in `commit` via
    `find_loaded_method_or_not_read`, plus preflighted `Deactivate` / `Resume` / `Pause` class-code presence before
    any write; added synthetic test coverage for state changes during `OnActionSkillWantsToDeactivate` and unloaded
    transition methods.
  - `ow-behavior/src/kernel/natives.rs` & `tests/allocators.rs`: moved `c.set_out(0, invalid)?` before the
    sequence-owner cleanup callback loop in `force_unregister` and marked callback `NotYet` errors with
    `after_partial_writes()`, with a synthetic out-alias test proving the handle is already `-1` on callback failure.
