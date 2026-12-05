## 2026-12-05: Native rules closing all remaining `ow-vm::states` gaps

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-VM-STATES-GAPS`, branch
`docs/native-vm-states-gaps`); no runtime code is edited here, and a fresh clean-room lane implements these rules
from [NATIVE_VM_STATES_GAPS.md](../../verification/NATIVE_VM_STATES_GAPS.md) alone. Every rule is **UNVERIFIED**
in the running game (no live `bl-sdk` session was run).

### Decision

Record clean-room native rules retiring all nine remaining `NotRead` call sites in `crates/ow-vm/src/states.rs`
(`origin/main` `36afe7232`), leaving zero `NotRead` stops in that module:

1. **Complete 32-entry probe table (`300` through `331`):**
   - Hardcoded name initialization in `Borderlands2.exe` confirms all 32 probe names at indices `300` through `331`
     match the public UE3 table verbatim (`Destroyed` through `UnusedProbe` and `All`).
   - `Enable` and `Disable` treat every id `300` through `331` uniformly as a single mask position (`id` minus
     `300`), masking `Enable` against implemented class and active-state probe functions. `All` (`331`) has no
     wildcard behavior. Retires `UNREAD_PROBES` and `unread_probe`.
2. **Total `GotoState('Auto')` resolution:**
   - Retires the dead unreachable legacy `auto_state` branch and all four remaining refusals in `auto_state_off`
     (`no package export`, unreadable class state flags, `AUTO_TWO_IN_ONE_CLASS`, and `AUTO_FLAGS_DISAGREE`).
   - Tests the class's own auto flag (value `2`) first (immediately resolving to no state without walking states
     when set); otherwise walks the class chain from most-derived to root in engine field-list order
     (`first_child` through `next_field`, verified identical to descending export-index order across 36 of 36
     multi-state classes in `Engine.upk` and `WillowGame.upk`, with descending export-index fallback for synthetic
     fixtures leaving `first_child` unset) and selects the first state with flag value `2`, or no state if none is
     found.
   - An unreadable class export body fails with `VmError::Decode` (write-free before frame creation); a synthetic
     class with no package export treats its own auto flag as clear and walks its ancestors.
3. **Non-authority actor state code (`STATE_Simulated`, value `4`):**
   - Retires the `authority()` `NotRead` refusal. Across all 166 cooked `State` exports in the nine script
     packages, only flags `0` (129), `2` (11), `4` (25), and `6` (1) occur; `Actor.ENetRole` in `Engine.upk` puts
     `ROLE_Authority` at byte `3`.
   - At entry to `Engine.Actor.ProcessState` (before polling latent actions and before running state code), if an
     actor's `Role` byte is strictly below `3` and the active state node lacks the simulated flag (value `4`),
     the step returns immediately as a silent no-op (zero writes). Otherwise execution proceeds normally; the gate
     runs once at step entry rather than between mid-step restarts.
4. **`PushState`, action-gate clear (`bInitialized`), and latent calls inside `foreach` of state code:**
   - Retires all three `foreach` `NotRead` refusals in `yields()`.
   - In `Borderlands2.exe`, both native engine iterators and `DynArrayIterator` execute the entire `foreach` loop
     synchronously inside one top-level `ProcessState` statement on a local frame copy without checking latent
     actions, state changes, destruction, or action gates (`bInitialized` / `bDoWorkFinished`) mid-loop.
   - While any `foreach` iterator is active, `yields` does not stop mid-loop, statement advancement does not
     overwrite a moved frame position, and `GotoLabel` records the moved target without jumping out of the loop
     mid-iteration. At the outermost `IteratorPop` boundary (`after_pc`), if `StateStack` grew past the
     statement-entry length `orig_stack_len`, `StateStack[orig_stack_len].code` is patched to
     `(running_state, after_pc)`; if the frame was not moved, `fr.code` commits to `(running_state, after_pc)`;
     and standard destroyed/gate/moved/latent stop checks then run once cleanly.

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python tools/decisions_index.py --check --baseline origin/main --at HEAD`,
  `python -I -S tools/leak_gate.py --range origin/main..HEAD`, and `git diff --check origin/main...HEAD`.
- All native rules remain **UNVERIFIED** until confirmed in the running game via `bl-sdk`.
