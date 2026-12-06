## 2026-12-05: Close all remaining `ow-vm::states` `NotRead` gaps in `ParityMode::Off`

AI-assisted (Antigravity). Clean-room implementation lane (`IMPL-VM-STATES-GAPS`, branch
`fix/rust-vm-states-gaps`) implementing the `ParityMode::Off` state-machine rules recorded in
`docs/verification/NATIVE_VM_STATES_GAPS.md` (decision `2026-12-05-56`). Every rule implemented here remains
**UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Retire all nine remaining rule-gap `NotYet::not_read` stops in `crates/ow-vm/src/states.rs` (with a small interpreter
seam in `crates/ow-vm/src/interp/eval.rs`), keeping only write-free `NotYet { NotRead }` guards via
`DefStore::is_skipped_or_inherited` when a decoded/inherited `Role`, `bDeleteMe`, `bInitialized`, or `bDoWorkFinished`
tag was skipped on decode, while keeping `ParityMode::Reference` and native bindings (`0 native_shadows()`) unchanged:

1. **Complete 32-entry probe event table (`300..=331`):**
   - Expand `PROBES` to all 32 hardcoded engine probe names (`Destroyed` at `300` through `All` at `331`) and retire
     `UNREAD_PROBES` / `unread_probe`.
   - Map every probe uniformly to bit `1 << (id - 300)` (case-insensitive) in `Enable`, `Disable`, `probe_enabled`,
     `send_world_event`, and `mask_for`; `All` (`331`) toggles only bit `31` with no wildcard expansion. Non-probe
     names keep the existing warning log and return `true` from `probe_enabled`.
2. **Total `GotoState('Auto')` resolution:**
   - Remove the unreachable legacy non-`Off` branch and retire `AUTO_TWO_IN_ONE_CLASS`, `AUTO_FLAGS_DISAGREE`, and
     the missing-export / unreadable-class-body `NotRead` stops.
   - Keep `goto_state` preflight write-free before `ensure_frame`: check the most-derived class's own state flags
     first (short-circuiting to `None` when `STATE_AUTO` is set, returning `VmError::Decode` when a package-backed
     class body fails to decode, or treating synthetic runtime classes with no package export as having their own
     auto flag clear).
   - Walk the inheritance chain most-derived first, ordering each class's declared `State` exports by
     `first_child` through `next_field` (handling `Function`'s hidden-local header prefix and guarding cycles/bounds)
     when `first_child != 0`, or descending export-index order when `first_child == 0`; select the first state with
     `STATE_AUTO` (`2`), or resolve silently to `None` if none exists.
3. **Non-authority actor state code (`STATE_SIMULATED`, value `4`):**
   - Store decoded `flags` on `StateCode` and define `STATE_SIMULATED = 4`.
   - Gate `process_state` once at entry (before `latent::poll` and state code): classes without `Role` bypass the
     gate; non-scalar-byte `Role` returns a write-free data error (`VmError::Script`); actors with `Role < 3` and
     no `STATE_SIMULATED` bit on the active state node return silently as a no-op with zero writes.
   - Check `bDeleteMe` alongside `destroyed` at step entry and statement boundaries, gate `process_action_sequence` on
     `bInitialized` true and optional `bDoWorkFinished` false, and guard `Role`, `bDeleteMe`, `bInitialized`, and
     `bDoWorkFinished` with `DefStore::is_skipped_or_inherited` (write-free `NotYet { NotRead }`).
4. **Synchronous `foreach` inside state code:**
   - Pass `iterators.is_empty()` into `states::at_statement` and `states::goto_label`, record `orig_stack_len` at
     top-level statement entry, defer mid-loop `GotoLabel` and `yields` until the outermost `IteratorPop`, and invoke
     `states::end_foreach` at outermost `IteratorPop` to patch `stack[orig_stack_len].code` (when pushed) and commit
     `after_pc` (when unmoved) before standard stop/restart checks (including stopping on pending latent actions).

### Verification

- Automated Rust workspace build (`cargo build --workspace -j 8`), full workspace test suite
  (`cargo test --workspace -j 8 --no-fail-fast`), crate-edge test (`python tests/crate_edges_test.py`), decision
  index check (`python tools/decisions_index.py --check --baseline origin/main`), leak gate
  (`python -I -S tools/leak_gate.py --range origin/main..HEAD`), `git diff --check origin/main...HEAD`, and 0 CR
  byte verification run on `fix/rust-vm-states-gaps`.
- Synthetic unit tests in `crates/ow-vm/src/states.rs` cover all 32 probes (including `All` non-wildcard), total
  `GotoState('Auto')` (class auto flag short-circuit, no-auto silent `None`, `first_child -> next_field` with
  `Function` hidden-local skip, descending export-index fallback, synthetic runtime class without export, corrupt
  class body decode error write-free), non-authority `Role` `0/1/2/3` across state flags `0/2/4/6` plus transition
  from simulated to non-simulated and non-byte `Role` error, `bDeleteMe` / `bDoWorkFinished`, and `foreach` with
  `Sleep`, `PushState`, `PushState` + `GotoState`, `bInitialized` clear, same/parent `GotoLabel`, `break`, plus
  `ParityMode::Reference` invariance.
- Visual validation: N/A (VM state-machine change).
- Real-game validation: none run (`UNVERIFIED` in the running game).
