## 2026-12-05: BehaviorKernel pass 2 condition hierarchy, per-instance objectives, Hub ruling R1 waypoints, and pawn providers in Off

AI-assisted (Antigravity / Gemini 4 Neon & Claude Opus 5.5). Lane IMPL-BEHAVIOR-PASS2-AND-PAWN-PROVIDERS, rebased onto
`origin/main` (`ef0b55b3e`). Clean room: implemented solely from the tracked
verification notes `docs/verification/NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md` (sections 2, 4, 5.1, 5.3,
and 6; PR #870, decision `2026-12-04-48`, including approved Hub ruling R1 extending `2026-12-04-05`),
`docs/verification/NATIVE_BEHAVIOR_KERNEL_PASS2.md`, and `docs/verification/NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md`,
plus cooked package class/struct declarations (`GearboxFramework.upk`, `WillowGame.upk`); this lane did not read
`Borderlands2.exe`, `local/analysis/`, Ghidra, or REA. No real-game session was run. **UNVERIFIED in the running
game.**

- **Problem:**
  1. `crates/ow-behavior/src/kernel/natives/pass2.rs` still refused base `BehaviorSequenceCustomEnableCondition`,
     `BehaviorSequenceEnableByMultipleConditions` (`EMCL_OR` / `EMCL_AND`), per-instance objectives
     (`LinkedObjective.bRememberItemsWithinObjective`), `bCreateWaypoint` hooks, `consumer.WorldInfo == None`, and
     re-entrant reads/updates while a consumer's provider is lent out / running.
  2. `crates/ow-behavior/src/kernel/natives/pawn_providers.rs` and `natives.rs` still refused
     `WillowAIPawn.InitializeBehaviorProviders`, duplicate provider registrations (`provider_twice`), and
     `ReplicatedBehaviorConsumerState.bNeedToApplyThisState` (`APPLY_REPLICATED`), and left
     `WillowAIPawn.InitializeBehaviorProviders` and `BehaviorKernel.ProcessReplicatedBehaviorConsumerState` unbound.
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged):**
  - **Pass 2 (`crates/ow-behavior/src/kernel/natives/pass2.rs`):**
    - Admitted the exhaustive 3-class `BehaviorSequenceCustomEnableCondition` hierarchy (`#870` §2.1–§2.3): base
      `GearboxFramework.BehaviorSequenceCustomEnableCondition` (links without altering sequence state or vetoing),
      `WillowGame.BehaviorSequenceEnableByMission`, and
      `GearboxFramework.BehaviorSequenceEnableByMultipleConditions` (`EMCL_OR` / `EMCL_AND` resolved by enum name;
      links all children before any child's `AfterLink`, `Evaluate` returns `false`, `BeforeEnable` vetoes on
      `EMCL_AND` if any linked child evaluates `false`, `BeforeDisable` vetoes on `EMCL_OR` if any linked child
      evaluates `true`, `AlreadyEnabled` is a no-op). Unrecognized subclasses remain typed `NotYet::NotRead`.
    - Implemented per-instance objectives (`LinkedObjective.bRememberItemsWithinObjective`, `#870` §2.4): load-free
      `WillowGame.IMissionObjective` detection (`WillowInteractiveObject` / `WillowUsableItem`), `GetObjectiveBit()`
      script dispatch (falling back to scalar `ObjectiveBit`), and read-only `MissionTracker.MissionList` bitmask
      lookup (`IsObjectiveBitSet`, returning `false` on `NotStarted` / `Failed` status and `LayerAbsent` if
      `MissionTracker` lacks `MissionList`). Non-`IMissionObjective` consumers are skipped in reaction and evaluate
      `false` in `MultipleConditions`.
    - Implemented `bCreateWaypoint` hooks (`#870` §2.5, approved Hub ruling R1 extending `2026-12-04-05`): clean no-op
      when `LinkedObjective == None` or on `NM_Client`; when `LinkedObjective != None` on non-client net modes,
      returns `NotYet::LayerAbsent` (`HUD waypoint components`) unless `enable_headless_waypoint_stand_in(vm)` is
      installed in `Off` (`Reference` rejects enabling it), in which case `BeforeEnable`, `BeforeDisable`, and
      `AlreadyEnabled` log harness presentation stand-in lines and never veto.
    - Resolved `consumer.WorldInfo == None` via `ow_world::actors::Actors::world_info()`, falling back to link-only
      (no tracker) when no `WorldInfo` exists (`#870` §2.6).
    - Kept `record_enabled` / `linked_states` reading directly from `ProviderBinding.seq_enabled` so re-entrant
      pass-2 / mission re-evaluation never fails when a provider is lent out (`#870` §2.6).
  - **Pawn providers & replicated state (`crates/ow-behavior/src/kernel/natives/pawn_providers.rs`,
    `crates/ow-behavior/src/kernel/natives.rs`):**
    - Bound `WillowGame.WillowAIPawn.InitializeBehaviorProviders` (sharing the `pawn_providers::native` thunk) and
      `GearboxFramework.BehaviorKernel.ProcessReplicatedBehaviorConsumerState` in `ParityMode::Off` only (`Reference`
      unchanged).
    - Implemented `WillowAIPawn.InitializeBehaviorProviders` (`#870` §4.1): `Role == ROLE_Authority && Controller ==
      None` zero-write no-op gate, `WillowPawn` registration part when `ConsumerHandle.PID == -1`, then unconditional
      `AIClass.BehaviorProviderDefinition` and `AIClass.AIDef.BehaviorProviderDefinition` registration (even when
      `PID != -1`).
    - Replaced `provider_twice` refusal with idempotent repeat registration in `provider_into` and
      `pawn_providers.rs` (`#870` §4.2): already-registered definitions consume one matching entry from
      `Process.deferred_registrations` if present, else succeed as a silent no-op.
    - Tracked per-sequence deterministic replication bit indices (`0..31` while deterministic, capped to `32` on
      `BeginNondeterministicProviderRegistration`, `#870` §4.3), process suspension (`bIsProcessSuspended`), shared
      `set_sequence_enabled_checked` (running `BeforeEnable` / `BeforeDisable` / `AlreadyEnabled` hooks, queuing
      re-entrant updates in `pending_seq_updates` drained on `lend` exit, and mirroring non-client
      `ReplicatedBehaviorConsumerState` snapshots), and `ProcessReplicatedBehaviorConsumerState` (both standalone and
      from step 3 of `WillowPawn.InitializeBehaviorProviders`, clearing `bNeedToApplyThisState` when applied).
    - Confirmed `DefaultHitRegion` list-membership and `ScrapedStances` `BehaviorProviderDefinition` notes from
      `#870` §4.4 (still `UNVERIFIED` in the running game) and enforced `array_dim == 1` across scalar property and
      struct-field readers.
    - Hardened `ParityMode::Off` property reads across `pass2.rs` (including `WorldInfo.NetMode` before
      `run::is_client` without modifying `run.rs`) and `pawn_providers.rs` with `DefStore::is_skipped_or_inherited`,
      refused undefined class stubs (`!layout.is_defined()`) instead of silently falling through `resident` /
      `is_named` / `resolve_world_info` / `plan` / `update_replicated_snapshot`, and added a `find_loaded_method` fast
      path in `eval_objective_bit` before falling back to `vm.find_method`.
- **Tests (synthetic fixtures):**
  - `crates/ow-behavior/src/kernel/natives/tests.rs`, `tests/pass2.rs`, and `tests/pawn_providers.rs` (200 total
    `ow-behavior` unit tests passing): base condition, `MultipleConditions` `EMCL_AND` / `EMCL_OR` / nested
    combinator, per-instance `bRememberItemsWithinObjective` with two `WillowInteractiveObject` consumers +
    non-`IMissionObjective` consumer + `Failed`/`NotStarted` mission statuses, `bCreateWaypoint` with stand-in off
    (`LayerAbsent`), stand-in on (`BeforeEnable`/`AlreadyEnabled`/`BeforeDisable` logs), `LinkedObjective == None`
    no-op, `WorldInfo == None` fallback, re-entrant running provider update, `WillowAIPawn` authority-no-controller
    gate and `BodyClass` -> `AIClass` -> `AIClass.AIDef` order + repeat registration + deferred consumption,
    `ProcessReplicatedBehaviorConsumerState` deterministic bits `0..31` vs post-`BeginNondeterministic` bit `32` +
    suspension + snapshot mirror + invalid/dead handle `true`, direct and archetype-inherited loader-skipped property
    write-free refusals (`bCreateWaypoint`, `WorldInfo.NetMode`, `BodyClass`), and `ParityMode::Reference` invariance.
- **Verified:** automated `cargo build --workspace`, `cargo test --workspace`, `python tests/crate_edges_test.py`,
  `python -I -S tools/leak_gate.py`, `git diff --check`, and `tools/decisions_index.py` (CTest and
  `tools/verify_packages.py` not run for Rust-only `crates/ow-behavior/` change; visual N/A; `--slice-gate` not run).
- **Not verified:** every rule remains UNVERIFIED in the running game; `crates/ow-behavior/src/kernel/run.rs` (`#870`
  section 3) is owned separately by PR #867 and untouched here.
- **Sensitive files:** none.
