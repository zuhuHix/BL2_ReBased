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
- **Verified:** automated workspace build and tests, `tests/crate_edges_test.py`, `tools/leak_gate.py`, and
  `tools/decisions_index.py` (counts in the lane hand-back).
- **Not verified:** every rule remains UNVERIFIED in the running game; installed `--slice-gate` links 3 and 5 need
  #815 + #822 + Lane E's `NATIVE_LINKS_5_13_14_TAIL.md` bindings to reach `MountDeathNotify`.
- **Sensitive files:** none.
