## 2026-12-04: AI holds, action-sequence lifecycle, and scripted movement in Off

AI-assisted (Antigravity / Gemini 4 Neon & Claude Opus 5.5). Lane IMPL-AI-HOLDS-AND-SCRIPTED-MOVEMENT, rebased onto
`origin/main` (`ef0b55b3e`). Clean room: implemented solely from `docs/verification/NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md`
(PR #857, decision `2026-12-04-35`, sections 1, 2, 5, and 6) and the already-tracked `docs/verification/NATIVE_AI_MOVEMENT.md`;
this lane did not read `Borderlands2.exe`, `local/analysis/`, Ghidra, or REA. No real-game session was run. **Every
rule is UNVERIFIED in the running game.** `ParityMode::Reference` is unchanged.

- **Problem:** In `crates/ow-ai/`, `ParityMode::Off` still carried `NotRead` stops for `WillowAIComponent.Hold` /
  `Release` / `OnHold`, `InitAI` / `InitSequence` per-AI cloning and action field initialization, `StopState`'s
  default-state transition and atomic clear, `AIComponent.Tick`'s on-hold `bFailed` flag, the periodic-update `locked`
  check, `ActionSequence.IsActionReadyToFinish` on `WillowActionSequencePawn` (and checking `StateFrame.Code` rather
  than latent pending), `AIComponent.ActivateEvent`, `WaitForPawnToTurn` with a live pawn, `WaitForPawnToStop`'s
  missing-pawn precondition, tree-action vs rule-engine state stepping (`ParentSequence` cleanup ending poll 1001),
  and `WillowMind`'s `IsInScriptedMovement` (`FollowActor`), `GetPopOpDen`, `IsTooFarFromHome`, `ShouldLookAtPlayer`,
  and `CheckForPerch`.
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged; file scope `crates/ow-ai/` only):**
  - **Shared load-free preflight helpers (`crates/ow-ai/src/awareness/preflight.rs`, wired in `awareness.rs`):**
    read-only `resident`, load-free `is_a`, `find_loaded_method_ro`, scalar `array_dim == 1` property/struct readers,
    finite-float checks, and `marks` / `map_partial_writes` for `"stopped after partial writes: "` on post-write
    `NotYet` errors.
  - **AI holds and action-sequence lifecycle (`crates/ow-ai/src/awareness/actions.rs`):**
    1. `WillowAIComponent.Hold` / `Release` / `OnHold`: strict preflight on `WillowAIComponent` receiver (`Holds`,
       `Owner`, `CurrentTarget`); `OnHold` delegates recursively up hard-attached parents (`Actor.bHardAttach` +
       `WillowAIPawn.GetParent` via `SpawnParent`, `BodyClass.bOnlyDisplayParentInfoWhileAttached` + `Base`, `Owner`,
       with `DrivenVehicle` left `NotRead` for unread live-driver virtuals and cycle bound 32) before falling back to
       `!Holds.is_empty()`; `Hold` / `Release` run `OnHold()` even when step 1 is a no-op and dispatch pure-script
       `WillowPawn.SetLookAtTarget` through the VM on the matching polarity (`None` on hold, `CurrentTarget` on release).
    2. `AIComponent` / `WillowAIComponent` / `WillowAIDenComponent` `InitAI` and `GearboxMind` / `WillowMind`
       `InitSequence` (both standalone `init_ai`/`init_sequence` + Off native bindings and `read_tree_of` in Off):
       `WillowAIComponent` gates on `AI`, `Owner`, `Owner.WorldInfo`, and `WorldInfo.Game` being `WillowGameInfo`
       (leaving `bInitialized` false and `AIDef` unset when missing), binds `MyBlackboard` and `MyWillowMind`, clones
       `AIDef` per-AI and copies `TargetingDef`, clones per-AI `NodeList[i].Action` in place, sets `bInitialized = true`,
       `AI`, `MyGearboxMind`/`MyGearboxPawn`, `MyWillowMind`/`MyWillowPawn` (using vehicle `Driver` when `Pawn` is a
       vehicle)/`WillowAI`, resets node tree indices, invokes `Init()`, and binds `WillowAIDenComponent` den groups
       against already-initialized `SharedThreatDens` entries.
    3. `AIComponent.Tick`, `StopState`, `StartState`, `Finish`, `locked`, `StartAtomic`/`StopAtomic`/`IsAtomic`, and
       `IsRunning`: on-hold tick calls `StopState(bFailed = true)`; `StartState` clears `bDoWorkFinished` and sets
       running state before `Start()`; `Finish` sets `bDoWorkFinished = true`; `StopState` clears running state before
       `Stop()`, and when `Owner` is live (`!bDeleteMe && !destroyed`), clears `bInAtomicSection` (if `bInitialized`)
       and invokes `GotoState('Auto', '', false, false)` through the VM state machine; periodic-update `locked` returns
       `bInitialized && bInAtomicSection`; `StartAtomic`/`StopAtomic`/`IsAtomic` no-op/return false when `!bInitialized`;
       `IsRunning` answers from `AI` and represented running state.
    4. `ActionSequence.IsActionReadyToFinish`: drops the `WillowActionSequencePawn` `NotRead` refusal across all 13
       native subclasses, checks `StateFrame.Code == None` (`ow_vm::states::has_state_code`) up `ParentSequence` with
       cycle bound 32, and refuses an uninitialized action with no state frame.
    5. `AIComponent.ActivateEvent`: preflights `AI`, `AIDef`, `CurrentState.Dummy`, `NodeList`, and every recipient's
       loaded `ActivateEvent` before delivery; delivers to `CurrentState.Action` first when set, then remaining per-AI
       `NodeList[i].Action` entries in index order; always returns `false`.
  - **Scripted movement, latent waits, and mind queries (`crates/ow-ai/src/awareness/movement.rs`):**
    1. `WaitForPawnToTurn`: computes `WillowPawn.GetAimDirection()` (plus `WillowPlayerPawn` `Controller.Rotation`
       override) from `AimOffset` (clamped `Aim.X`/`Aim.Y`, `YawRange`/`PitchRangeUp`/`PitchRangeDown`, non-arbitrary
       and arbitrary matrix composition, refusing `bArbitraryOrientation && bUseLikeHeadLookAt` with
       `NotYet { LayerAbsent }` naming skeletal mesh socket transforms) or `Actor.Rotation`, records `LastYawCheck`, and
       polls with `turn_wait_continues` and `FacingPolicy == FACE_NoChange`.
    2. `WaitForPawnToStop`: refuses `MyGearboxPawn == None` with `VmError::Script` (confirmed precondition) and checks
       finite `Velocity` and `Acceleration` vectors.
    3. Tree-action state step (`step_tree_action`) vs rule-engine step (`step_action`): `tick_brain` /
       `tick_brain_with_delta` in Off runs `Update()` then `step_tree_action` with raw `DeltaTime`, gated on
       `bInitialized && !bDoWorkFinished`, never notifying `ParentSequence`; `step_action` runs `ParentSequence`
       child-finished cleanup (`ChildSequence.ParentSequence = None`, `StopSequence()`, `parent.ChildSequence = None`,
       `AttachedRule.MyActionSequence = parent`, and `parent.EndLatentAction()` ending poll 1001 wait and zeroing
       `LatentFloat`; non-empty `FlagValuesToSetOnEnd` with `MyRuleEngine` stays `NotPorted`).
    4. `WillowMind.IsInScriptedMovement`: clears `FollowActor = None` only when it is a resident `Engine.Pawn` with
       `bDeleteMe || bIsDead` (never clears non-`Pawn` actors even with `bDeleteMe`).
    5. `WillowMind.GetPopOpDen` and `IsTooFarFromHome`: reads `GearboxGlobals.ThePopulationMaster.OpportunityList[index]
       .LoadedOpportunity` via `WorldQuery` and casts to `PopulationOpportunityDen`; `IsTooFarFromHome` tests strict 2D
       distance `> PatrolRadius`.
    6. `WillowMind.ShouldLookAtPlayer`: checks `MyWillowPawn`, `AIClass`, and world presence; evaluates/expires
       `LookAtPlayer` (`Object.Flag`); prunes `PawnsUsingMe` (clearing `MissionsAcceptedByPrimaryUser` and calling
       `OnNewPrimaryUser` when entries are removed with a live front user); falls back to `AIClass.bWatchPlayerWhenUsed`,
       `LastUsedTime > 0.0`, and `now - LastUsedTime < AIClass.WatchPlayerTime`.
    7. `WillowMind.CheckForPerch`: drops `bDeleteMe` slot perch, keeps live slot perch, refuses `!bFoundPerches` with
       `NotYet { LayerAbsent }` naming world actor spatial query before writes, filters `Den.Perches` by `User`,
       `PerchDef`, `bEnabled`, `!bDeleteMe`, `!IsOnCooldown`, `bCombatPerch`, `BodyTag` in `AnimMap`, `TargetVolumes`
       `Touching`, `CanUseExpression.Evaluate(mind)`, and combat `UseHeight`/`UseRadius`, then selects closest 2D or
       `CrtStream::AiDecision` random and writes slot + `User = MyWillowPawn`.
- **Tests (synthetic fixtures only):**
  - Updated existing `NotRead`-expecting tests in `crates/ow-ai/src/awareness/actions/tests.rs` and
    `crates/ow-ai/src/awareness/movement/tests.rs` (preserving `ParityMode::Reference` assertions) and added new
    synthetic unit tests covering every newly closed rule, `array_dim != 1`, finite-float checks, and `Reference`
    invariance (98 `ow-ai` lib tests passing).
- **Verified:** automated `cargo build --workspace -j 8` (0 warnings), `cargo test --workspace -j 8 --no-fail-fast`,
  `python tests/crate_edges_test.py`, `python -I -S tools/leak_gate.py --range origin/main..HEAD`, and
  `python tools/decisions_index.py --check --baseline origin/main` (CTest and `tools/verify_packages.py` not run for
  Rust-only `crates/ow-ai/` change; visual N/A; `--slice-gate` not run).
- **Pre-Sol alignment (`#857` @ `27ea222ab`):** eliminated 3 self-shadows in `actions::Pack::register` by binding
  `WILLOW_BASE_KIND[0..3]` in mutually exclusive `Off` vs `Reference` branches (verified `0 native_shadows()`), and
  narrowed residency checks strictly to dereferenced objects in `willow_ai_pawn_get_parent`, `willow_on_hold_eval`,
  `preflight_set_look_at_target`, `get_pop_op_den`, `n_in_scripted_movement`, and `n_look_at_player`.
- **Pre-Sol hardening (`ParityMode::Off` only; `ParityMode::Reference` unchanged):** merged `origin/main` cleanly for
  `DefStore::is_skipped_or_inherited`, wired `check_skipped_prop` and `!layout.is_defined()` guards into
  `preflight.rs` (`is_a`, `prop_decl`, `has_prop`, and all `read_*` helpers) and `movement.rs` (`flag`, `float`,
  `enum_name`), extended `preflight::marks` to track `Vm::class_code_loads()` for `after_partial_writes`, and added
  synthetic direct + archetype-inherited skip regression tests in `actions/tests.rs`.
- **Hydrogen r1 fixes (`ParityMode::Off` only; `ParityMode::Reference` unchanged):**
  1. Snapshotted `marks(vm)` before `sync_current_state_dummy` / `Stop()` / `bInAtomicSection` clear / `goto_state_auto`
     in `VmTree::stop` (and `VmTree::start`), preflighted `tdef.TargetingDef` in `preflight_aidef_for_init`, and wrapped
     the entire commit phase of `init_ai` in `map_partial_writes` so post-write `NotYet` refusals always carry
     `after_partial_writes`.
  2. Completed `init_ai` by populating `Brains::owners` / `in_flight` before `Init()`, registering `Brain` in the shared
     `Brains` service, and running the trailing forced periodic state update (`bForce = true`) when `component` belongs
     to a `Mind` with a `Pawn` and valid `Tree`; updated `build` / `read_tree_of` to adopt an already-initialized
     `AIComponent` (`bInitialized == true`) without double-cloning `AIDef` or double-calling `Action.Init()`.
  3. Added synthetic regression tests in `crates/ow-ai/src/awareness/actions/tests.rs` covering `StopState` post-write
     `after_partial_writes`, `init_ai` skipped `TargetingDef` preflight & post-write refusals, and `InitAI` forced state
     update + non-double-cloning / non-double-`Init()` `tick_brain` and adoption paths.
- **Runner R `JOB 183` L10 (`mission_accept` `use` step) fix (`crates/ow-mission/src/bridge.rs`, Off only; Reference
  unchanged):**
  - Load-free preflight in `AIComponent.ActivateEvent` exposed that `MissionScript::place_marcus` previously built
    Marcus's `WillowGame.WillowMind` via bare `new_object` (`instantiate_from_defaults`), leaving `mind.AIComponent`
    pointing to the unloaded class-default sub-object handle `WillowGame.Default__WillowMind.WillowAIComponent0`
    (the same port bug fixed for the bridge's player pawn in decisions `2026-11-26-16` and `2026-11-26-17`).
  - Generalized `player_pawn_with_components` to `actor_with_components` and used it for `place_marcus`'s
    `WillowGame.WillowMind` in `ParityMode::Off` (with entry write-counter tracking so any `NotYet` during mind
    instancing/attach carries the partial-writes prefix); `ParityMode::Reference` keeps bare `new_object` unchanged.
  - Added 3 synthetic regression tests in `crates/ow-mission/src/bridge/tests.rs` reproducing the exact `JOB 183`
    unloaded-handle refusal on bare `instantiate_from_defaults`, verifying `place_marcus` Off instancing + zero-load
    `ActivateEvent('Used')`, Reference invariance, and partial-writes prefixing on a plan refusal.
- **Not verified:** every rule and fitted field remains UNVERIFIED in the running game; `FollowPath` / `FinishPath`
  nav-mesh waits, `WillowPawn.GetParent` `DrivenVehicle` live-driver virtuals, `bArbitraryOrientation &&
  bUseLikeHeadLookAt` skeletal socket transforms, `!bFoundPerches` spatial actor query, and non-empty
  `FlagValuesToSetOnEnd` mutation through `MyRuleEngine` remain typed `NotYet` boundaries.
- **Sensitive files:** none.
