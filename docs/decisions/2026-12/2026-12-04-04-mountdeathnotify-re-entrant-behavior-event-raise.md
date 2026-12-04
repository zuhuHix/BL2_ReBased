## 2026-12-04: MountDeathNotify re-entrant behavior event raise

AI-assisted (Antigravity / Claude Opus 5.5, Gemini 4 Neon). Lane IMPL-MOUNT-DEATH-NOTIFY-REENTRANT, branched from
`origin/main` (`3afdfe61`). Clean room: implemented from `docs/verification/NATIVE_LINKS_5_13_14_TAIL.md` section 5,
decision `2026-11-16-54`, and the C++ reference (`src/combat_run.cpp`) alone; this lane did not read the executable or
`local/analysis/`. No real-game session was run. **UNVERIFIED in the running game.**

- **Problem:** `BodyClassDeathDefinition.OnKilledBy` runs the dead pawn's death behavior provider, whose
  `Behavior_CustomEvent` broadcasts `MountDeathNotify` while the death provider is still running. Previously,
  `ow-combat`'s `run.rs` held the running `Provider` out of `Providers.held` behind `&mut Provider`, so any raise
  targeting it was deferred past the rest of the provider run and tripped `order_tripwire` (`NotYet { NotPorted }` in
  `Off`, `ORDER_NOTE` in `Reference`, decision `2026-11-16-54`).
- **What changed:**
  - **`Provider::vacant(definition)`** (`crates/ow-behavior/src/kernel.rs`): constructs an empty placeholder kernel
    (no sequences, nothing waiting, no handlers) so a caller can temporarily swap a running `Provider` out of its
    `&mut Provider` frame and restore it before the kernel resumes. `Provider::call` already supports nested entry
    (keeping the shared `CALL_BUDGET`, saving/restoring `RunInfo`, and draining only the work above each call's
    `base`).
  - **Lending a running provider during script behaviors** (`crates/ow-combat/src/run.rs`):
    - `Held.provider` is boxed (`Option<Box<Provider>>`) to keep unoptimized debug stack frames small, and
      `Held.reported` stays in the service entry (matching the C++ `reported_` map) so an inner re-entrant raise lists
      all lines up to its end and advances `reported` for enclosing frames.
    - `run_script_behavior` wraps script execution (used by `Behavior_CustomEvent`, `Behavior_CompareBool`, and
      `Behavior_Conditional`) in `lent(vm, pawn, which, p, ...)`, which swaps `p` back into `Providers.held` with
      `Provider::vacant` left in `*p` while the script runs, and always restores `*p` on both `Ok` and `Err`.
    - `REENTRY_LIMIT = 32` bounds nested lends across all providers (a runaway returns a typed error rather than
      overflowing the stack, even on a default unoptimized Windows debug test thread stack).
    - Because a lent provider is present in `Providers.held`, raises targeting it re-enter immediately at the raise in
      both `Off` and `Reference` (matching `src/combat_run.cpp`), with `ow_behavior::kernel::natives::collect` nesting
      output links per behavior.
    - Non-lending handlers and raises on unlent held providers keep the existing deferral path, `order_tripwire`,
      `ORDER_NOTE`, `set_sequence` deferral tripwire, and `DEFERRED_BUDGET` unchanged. In `with_provider`, `result?`
      propagates before scanning `deferred`, and an inner frame clears the `Mark::Held` of items it already tripped so
      enclosing `Reference` frames do not double-note them.
- **Tests (synthetic fixtures):**
  - `crates/ow-behavior/src/kernel/tests.rs`: `vacant_provider_has_no_sequences_and_keeps_definition`.
  - `crates/ow-combat/src/run/tests.rs`:
    - `a_lent_broadcast_in_the_middle_of_a_death_sequence_runs_reentrantly_in_cxx_order` (`B1, C, K, B2` in both `Off`
      and `Reference`, no `ORDER_NOTE`, `settled` including `lent == 0`);
    - `lent_nested_and_mutual_reentry_and_sequence_step_match_cxx_order` (`E1 -> E2 -> E3 -> E4`, mutual
      `Class -> Death -> Class` re-entry, and `set_sequence` running `Ping -> Q` before clearing `Main`'s enabled bit);
    - `a_runaway_reentry_stops_at_reentry_limit_and_leaves_providers_settled` (stops cleanly at `REENTRY_LIMIT`,
      provider restored and usable afterwards);
    - `a_not_yet_inside_a_reentrant_raise_unwinds_cleanly_without_running_later_behaviors` (inner `NotYet(NotRead)`
      propagates cleanly, stops outer `F2`, leaves provider settled);
    - `script_behavior_custom_event_reenters_running_provider_and_preserves_output_links` (end-to-end
      `run_script_behavior` + `lent` + `ActivateBehaviorOutputLink` nested `collect` frames in both modes);
    - all existing non-lending deferral and tripwire tests preserved unchanged.
- **Review r1 (#826, 2026-12-04):**
  - **Active-call tracking (`crates/ow-combat/src/run.rs`):** added `Held.active: u32` (tracked in `with_provider`
    independently of whether `provider` is lent back) and tagged `Providers.marks` entries with `active`, so
    `held_mark` checks `h.active > 0` and still marks a queued Class share behind a deferred Death share as
    `Mark::Held` when Class is lent. Added `a_lending_class_handler_entering_a_non_lending_death_handler_still_trips_order_tripwire`
    in both `Off` and `Reference`.
  - **Panic/unwind RAII guards (`crates/ow-combat/src/run.rs`, `crates/ow-behavior/src/kernel.rs`,
    `crates/ow-behavior/src/kernel/natives.rs`):** added RAII `Drop` guards for `lent`, `marked`, `with_provider`,
    `as_raise`, `Provider::call`, `Provider::drain`, and `ow_behavior::kernel::natives::collect`, so a caught panic
    during nested re-entry restores the real `Provider` (never dropping it or leaving the slot `None`) and unwinds all
    bookkeeping/kernel/collector frames cleanly. Added `a_caught_panic_during_nested_reentry_restores_provider_and_collector_frames`.
  - **`set_sequence` partial-write marking (`crates/ow-combat/src/run.rs`):** snapshots `WriteMark`, held sequence
    enabled bits, and hit events before `as_raise`, and in `Off` wraps any escaping `NotYet` with
    `after_partial_writes` when a sequence bit, heap/load/draw counter, or event write already committed (preserving
    committed state and original `Missing` kind so `Run::apply` latches its sticky stop). Added
    `set_sequence_marks_not_yet_after_committed_bit_or_callback_write_and_stops_run`.
  - **Collector test (`crates/ow-combat/src/run/tests.rs`):** outer `ApplyBehaviorToContext` selects link `0` before
    the nested `MountDeathNotify` raise (with decoy link `1`), inner selects distinct link `1` (with decoy link `0`),
    asserting exact execution order.
- **Review r2 (#826, 2026-12-04):**
  - **`set_sequence` provider-mutation tracking (`crates/ow-behavior/src/kernel.rs`, `crates/ow-combat/src/run.rs`):**
    added `Provider::state_mark() -> ProviderMark` tracking committed provider-side mutations (sequence bits, event
    trigger counts, Kismet bindings, parked threads, time, trace/errors/boundary counts) and replaced `sequence_bits`
    in `set_sequence` with `provider_marks` so a failed disable that consumed an event trigger count returns
    `after_partial_writes` and latches `Run::apply`'s sticky stop (preventing a retry from skipping a
    `MaxTriggerCount = 1` event). Updated `set_sequence_marks_not_yet_after_committed_bit_or_callback_write_and_stops_run`.
  - **Nested raise unwind cleanup (`crates/ow-combat/src/run.rs`):** `RaiseGuard` records `s.deferred.len()` on entry
    and truncates `s.deferred` back to `deferred_len` on unwind (`!disarmed`) or error at `depth > 1`, preserving
    outer deferred events while dropping events queued by an aborted nested raise. Added
    `a_caught_nested_panic_preserves_outer_deferred_events_and_drops_inner_ones`.
  - **VM call/frame unwind safety (`crates/ow-vm/src/api.rs`, `crates/ow-vm/src/interp/eval.rs`,
    `crates/ow-vm/src/interp/aggregate.rs`):** added RAII drop guards (`ActiveCallGuard`, `ScriptDepthGuard`,
    `FrameGuard`, `NestingGuard`) so a caught panic inside a VM call unwinds `active_calls`, `script_depth`,
    `code.frames`, `code.live_slots`, `code.stack`, and `code.nesting`, giving the next top-level call a fresh
    `steps = 0` budget. Added `a_caught_panic_unwinds_active_calls_depth_frames_and_resets_next_step_budget`.
  - **Behavior context-input unwind restoration (`crates/ow-behavior/src/kernel.rs`):** replaced manual `Err`-only
    restoration in `Provider::run_behavior` with `ContextInputGuard` so a panicking behavior handler restores saved
    `BehaviorContextData` inputs on unwind matching the typed-error path. Added
    `a_panicking_behavior_restores_its_context_inputs_on_unwind`.
- **Verified:** automated workspace build and tests, `tests/crate_edges_test.py`, `tools/leak_gate.py`, and
  `tools/decisions_index.py` (counts in the lane hand-back).
- **Not verified:** every rule remains UNVERIFIED in the running game; installed `--slice-gate` links 3 and 5 need
  #815 + #822 + Lane E's `NATIVE_LINKS_5_13_14_TAIL.md` bindings to reach `MountDeathNotify`.
- **Sensitive files:** none.
