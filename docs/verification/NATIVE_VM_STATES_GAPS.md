# Native rules closing all remaining `ow-vm::states` gaps (2026-12-05)

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-VM-STATES-GAPS`, decision `2026-12-05-56`).
Sources consulted in repository order: existing verification records
([NATIVE_ENGINE_CORE.md](NATIVE_ENGINE_CORE.md), [NATIVE_AUTO_STATE.md](NATIVE_AUTO_STATE.md), and
[NATIVE_AI_MOVEMENT.md](NATIVE_AI_MOVEMENT.md)), the nine installed cooked script packages via `ow-package`
(`--exports`, `--names`, `--payload`) and `tools/ghidra/class_layout.py`, and read-only local inspection of
`Borderlands2.exe` with the project's Ghidra tooling (`tools/ghidra/run.ps1 -ReadOnly`, under
`tools/ue_lock.ps1`). Raw outputs stay under ignored `local/analysis/`; this note is written in our own words
with no decompiler output, pseudocode, raw addresses, struct offsets, bit positions, or listing structure.

**Clean room.** This lane edits no runtime code. A fresh implementer codes the `ParityMode::Off` updates in
`crates/ow-vm/src/states.rs` (and its small interpreter seam in `crates/ow-vm/src/interp/eval.rs`) from this note
alone.

**Verification status.** No `bl-sdk` real-game session was run. **Every rule in this note is UNVERIFIED in the
running game** until confirmed by the live checks in Section 7.

**Why it matters.** On `origin/main` (`36afe7232`), `crates/ow-vm/src/states.rs` contains nine `NotRead` call
sites covering four remaining areas: the 22 unread probe names (`HitWall` through `All`), the remaining
`GotoState('Auto')` refusals (unreachable legacy branch, missing package export, unreadable class body,
`AUTO_TWO_IN_ONE_CLASS`, and `AUTO_FLAGS_DISAGREE`), non-authority actor state code (`Role` below
`ROLE_Authority`), and `PushState`, action-gate clear (`bInitialized`), or latent calls inside a `foreach` loop of
state code. This note settles all four areas, leaving **zero** `NotRead` stops in `crates/ow-vm/src/states.rs`.

## Summary

| Area in `crates/ow-vm/src/states.rs` | Rule settled here | Confidence | Status |
|---|---|---|---|
| Probe event table (ids `300` through `331`) | All 32 hardcoded probe names in `Borderlands2.exe` match the public UE3 table verbatim; `Enable` and `Disable` treat every id `300` through `331` uniformly as one mask position (`All` at `331` has no wildcard behavior) | high | UNVERIFIED |
| `GotoState('Auto')` resolution | Tests the class's own auto flag (value `2`) first (short-circuiting to no state without walking states); otherwise walks each class in field-list order (verified equal to descending export-index order on 36 of 36 cooked multi-state classes) and selects the first state with flag value `2`, or no state if none; unreadable class body is a decode error; synthetic class with no package export treats its own auto flag as clear and walks ancestors | high | UNVERIFIED |
| Non-authority actor state code (`Engine.Actor.ProcessState`) | When an actor's `Role` byte is strictly below `3` (`ROLE_Authority`) and the active state node lacks the simulated flag (value `4`), the step is a silent no-op skipping both the latent poll and state code; checked once at step entry | high | UNVERIFIED |
| `PushState`, `bInitialized` gate clear, or latent call inside `foreach` of state code | Both native engine iterators and `DynArrayIterator` execute the entire `foreach` loop synchronously inside one top-level `ProcessState` statement without checking latent actions, state changes, destruction, or gate flags mid-loop; at outermost `IteratorPop`, `ProcessState` patches `StateStack[orig_stack_len].code` to the post-loop statement if a push occurred, commits the post-loop position if unmoved, and then applies stop/restart checks | high | UNVERIFIED |

## 1. Complete 32-entry probe event table (`300` through `331`)

Hardcoded name registration in `Borderlands2.exe` defines all 32 engine probe events at consecutive name indices
`300` through `331` (matching the public UE3 table with zero substitutions or renamings; the next unrelated
hardcoded names begin at `398` `PoppedState` and `399` `PushedState`):

| Id | Probe name | Id | Probe name | Id | Probe name | Id | Probe name |
|---|---|---|---|---|---|---|---|
| `300` | `Destroyed` | `308` | `Bump` | `316` | `MayFall` | `324` | `BotDesireability` |
| `301` | `GainedChild` | `309` | `BeginState` | `317` | `Tick` | `325` | `NotifyBump` |
| `302` | `LostChild` | `310` | `EndState` | `318` | `SeePlayer` | `326` | `NotifyLanded` |
| `303` | `HitWall` | `311` | `BaseChange` | `319` | `EnemyNotVisible` | `327` | `NotifyHitWall` |
| `304` | `Falling` | `312` | `Attach` | `320` | `HearNoise` | `328` | `PreBeginPlay` |
| `305` | `Landed` | `313` | `Detach` | `321` | `UpdateEyeHeight` | `329` | `PostBeginPlay` |
| `306` | `Touch` | `314` | `EncroachingOn` | `322` | `SeeMonster` | `330` | `UnusedProbe` |
| `307` | `UnTouch` | `315` | `EncroachedBy` | `323` | `SpecialHandling` | `331` | `All` |

### Exact `Enable`, `Disable`, and probe-gating behavior

- **Uniform 32-position mask:** `Enable(ProbeFunc)` and `Disable(ProbeFunc)` accept any name whose hardcoded index
  is in `300` through `331` (case-insensitive) and toggle the single mask position `id` minus `300`.
- **No wildcard for `All` (`331`) or special case for `UnusedProbe` (`330`):** neither `Enable('All')` nor
  `Disable('All')` expands to all 32 positions. `Enable` sets only position `31` masked by whether the class chain
  or active state chain implements a function named `All`, and `Disable` clears only position `31`.
- **Implemented-probe masking:** `Enable` masks the requested position against the combined implemented-probe mask
  of the object's class chain and active state chain (matching `states.rs`'s existing `mask_for` over all 32
  probes); `Disable` unconditionally clears that position.
- **Non-probe names:** any name outside the 32 entries above logs `"Enable: '<name>' is not a probe function"` or
  `"Disable: '<name>' is not a probe function"` with no mask change, and `probe_enabled` returns true (always
  enabled) without writing.
- **No `NotRead`s remain:** removing `UNREAD_PROBES` and `unread_probe` retires all probe-related `NotRead` stops
  in `send_world_event`, `Enable`, `Disable`, and `probe_enabled`.

## 2. Total `GotoState('Auto')` resolution

In `Borderlands2.exe`, `Core.Object.GotoState`'s `Auto` target-resolution rule is completely total and contains no
oracle-disagreement or duplicate-auto-state refusal.

### Behavioral contract

- **Write-free preflight before frame creation:** `goto_state` continues to resolve `Auto` before `ensure_frame`
  touches the object, so any decode error fails write-free before a state frame is created or modified.
- **Class own auto flag checked first:** inspect the object's most-derived class.
  - If the class has a package export whose class body decodes cleanly and its own state flags contain the auto
    flag (value `2`), `Auto` immediately resolves to **no state** (`None`) without walking any child or inherited
    states (even if a synthetic class or ancestor also carries an auto state).
  - If the class has a package export whose class body fails to decode, fail with a **decode error**
    (`VmError::Decode`), matching how malformed `State` exports already report decode errors, rather than a
    `NotRead` refusal.
  - If the class has **no package export** (a synthetic runtime class defined without a UPK export), treat its own
    auto flag as clear and proceed to the inheritance-chain walk below.
- **Inheritance-chain walk in engine field-list order:** when the class's own auto flag is clear, walk each class
  in the inheritance chain from most-derived to root. Within each class that has a package export, visit that
  class's own declared `State` exports in engine field-list order and select the **first** `State` export whose
  state flags contain the auto flag (value `2`):
  - **Field-list order recovery:** in the executable, the walk starts at the class's `first_child` field link and
    advances through each field's `next_field` link, skipping non-state fields. Structural verification across all
    36 multi-state classes in `Engine.upk` and `WillowGame.upk` confirms zero walk errors and confirms that the
    `first_child` through `next_field` order visits every class's `State` exports in exact **descending
    export-index order** (36 of 36 classes, 0 differences), matching the descending-export convention `ow-object`
    already uses for properties and functions.
  - **Synthetic-fixture fallback:** when a class export carries a non-zero `first_child` link, walk `first_child`
    through `next_field` (with cycle and depth guards, handling `Function`'s hidden-local header prefix before its
    object header). When a synthetic fixture leaves `first_child` unset (`0`), order that class's declared `State`
    exports by descending export index. Both agree identically on all cooked packages and deterministically resolve
    synthetic classes that declare more than one auto state, retiring `AUTO_TWO_IN_ONE_CLASS`.
  - Any malformed `State` export body encountered before a match fails with a decode error (write-free).
- **Fallback when none found:** if the entire inheritance chain contains no state with the auto flag (value `2`),
  `Auto` resolves silently to **no state** (`None`). This retires `AUTO_FLAGS_DISAGREE` (superseding the optional
  census-oracle refusal proposed in [NATIVE_AUTO_STATE.md](NATIVE_AUTO_STATE.md) Section 5 item 2).
- **Retiring unreachable legacy code:** the unreachable non-`Off` fallback in `auto_state` (four dead `NotRead`
  sites) can be removed, since `ow_vm::states::goto_state` is bound only outside `ParityMode::Reference`.

## 3. Non-authority actor state code (`STATE_Simulated`, value `4`)

In `Engine.upk`, `Actor.ENetRole` defines five enumerators: `ROLE_None` (`0`), `ROLE_SimulatedProxy` (`1`),
`ROLE_AutonomousProxy` (`2`), `ROLE_Authority` (`3`), and `ROLE_MAX` (`4`).

Across all 166 cooked `State` exports in the nine script packages (`Core.upk`, `Engine.upk`, `GameFramework.upk`,
`GFxUI.upk`, `IpDrv.upk`, `OnlineSubsystemSteamworks.upk`, `AkAudio.upk`, `GearboxFramework.upk`, and
`WillowGame.upk`), state flags take only four values: `0` (129 states), `2` (auto only, 11 states), `4` (simulated
only, 25 states), and `6` (both auto and simulated, 1 state: `WillowWeapon.Inactive`).

### Behavioral contract for `Engine.Actor.ProcessState` authority gating

- **Applies only to objects declaring `Role`:** non-actor objects (such as `GearboxFramework.ActionSequence`,
  which extends `Core.Object` and declares no `Role` property) bypass this gate. If a class declares `Role` as
  anything other than a scalar byte, fail with a data error (write-free) rather than a `NotRead` refusal.
- **Exact entry gate (before latent polling and before any state code):** read the actor's scalar `Role` byte
  (unsigned) and inspect the active state node's decoded state flags (stored when the state is loaded; if no state
  node is active, the simulated flag is clear):
  - When `Role` is strictly below `3` (`ROLE_None`, `ROLE_SimulatedProxy`, or `ROLE_AutonomousProxy`) **and** the
    active state node does **not** have the simulated flag (value `4`) set: return immediately as a **silent
    no-op**, skipping both the pending latent-action poll and state-code execution, with zero heap writes and zero
    state-frame mutations.
  - When `Role` is `3` or above (`ROLE_Authority`) **or** the active state node has the simulated flag (value `4`)
    set: proceed normally to poll any pending latent action and execute state code.
- **Checked once at step entry:** in `Borderlands2.exe`, the `Role` and simulated-flag gate runs once at entry to
  `Engine.Actor.ProcessState`, not between mid-step state-change restarts. If a non-authority actor enters a step in a
  simulated state and transitions to a non-simulated state during that step, the current step finishes its restart
  loop and the gate skips execution starting on the next tick.
- **Actor destruction check:** `Engine.Actor.ProcessState` checks both `bDeleteMe` and object pending-kill/destroyed
  status at entry and after each statement.
- **Action-sequence gate observation:** `GearboxFramework.ActionSequence`'s `ProcessState` has no `Role` check; it
  gates on `bInitialized` being true and `bDoWorkFinished` being false at entry (before the latent poll) and before
  each statement. Implementers keeping `process_action_sequence` may check `bDoWorkFinished` when declared on the
  object's class (treating an undeclared `bDoWorkFinished` on minimal synthetic classes as false so existing toy
  fixtures continue to work).

## 4. `PushState`, action-gate clear, and latent calls inside `foreach` of state code

Inspection of `Engine.Actor.ProcessState`, `GearboxFramework.ActionSequence.ProcessState`, native engine iterators
(such as `Engine.Actor.AllActors`), and `DynArrayIterator` settles all three `foreach` `NotRead` stops in `yields()`.

### Why the loop never needs to "survive" across a yield

In `Borderlands2.exe`, `ProcessState` copies the object's live state frame into a local frame on the C++ call
stack before executing each top-level state-code statement, and runs each top-level statement against that local
copy. Both native engine iterators and `DynArrayIterator` execute the **entire `foreach` loop synchronously**
inside that single top-level statement call, advancing the local copy through every iteration until exhaustion or
an explicit `break` (`IteratorPop`). Neither iterator checks `LatentAction`, `StateNode`, `StateStack`,
`bDeleteMe`, or `bInitialized` / `bDoWorkFinished` between iterations.

Consequently, a `foreach` loop in state code **always finishes synchronously** before `ProcessState` inspects any
latent wait, state change, push-stack growth, destruction flag, or action gate. No iterator state is ever suspended
or restored across ticks or across `PushState` / `PopState`.

### Behavioral contract for `foreach` inside state code

**Tracking the top-level statement start:** whenever state-code execution starts a top-level statement (with no
active `foreach` iterators on the interpreter frame), record `orig_stack_len`, the object's current push-stack
length, on the active `Running` entry.

**While one or more `foreach` iterators are active (nested or single `foreach`):**
- **Do not yield mid-loop:** `yields` returns false (continue running) while any `foreach` iterator is active. All
  remaining statements and iterations of the loop body execute synchronously until the outermost `foreach` exits
  normally or via `break` (`IteratorPop`).
- **Live state visibility during remaining iterations:** any state change committed inside a loop iteration (for
  example by `GotoState`, `PushState`, or `PopState`) is immediately live on the object for subsequent calls in
  later iterations of the same loop; a later `Sleep` overwrites `LatentFloat` and `LatentAction`; a later
  `GotoState` or `PushState` clears `LatentAction`.
- **Preserve moved code position:** while inside a `foreach` loop, statement advancement (`at_statement`) must not
  overwrite the state frame's `code` position once the frame has been moved (by `GotoState`, `PushState`,
  `PopState`, or `GotoLabel`), nor overwrite it with mid-loop body positions once a transition has occurred.
- **Deferred `GotoLabel` inside `foreach`:** if `GotoLabel` executes while a `foreach` iterator is active, it
  resolves the label against the active state chain, sets the state frame's `code` position to the resolved target
  (or clears it and logs `"GotoLabel (<label>): Label not found"` when absent), marks the frame as moved, and does
  **not** jump the interpreter's local statement index out of the active iterator loop. The `foreach` completes
  normally (or via `break`), and the label jump takes effect at the outermost `IteratorPop` boundary below.

**When the outermost `foreach` exits (`IteratorPop` empties the iterator stack, next statement `after_pc`):**
- **Push-stack resume fixup:** if the object's current push-stack length is strictly greater than `orig_stack_len`
  (meaning at least one `PushState` ran during the `foreach` and remained on the stack), patch the saved resume
  position of the push-stack entry at index `orig_stack_len` to `(running_state, after_pc)` — the statement
  immediately after the `foreach` loop. Any deeper nested pushes above index `orig_stack_len` keep their own saved
  positions untouched. If a subsequent `GotoState` without `bKeepStack` emptied the stack (so stack length is at or
  below `orig_stack_len`), no stack entry is patched.
- **State-frame code commit:** if the state frame was **not** moved during the `foreach` (for example only `Sleep`,
  clearing `bInitialized`, actor destruction, or normal statements executed), commit the frame's `code` position to
  `(running_state, after_pc)`. If the frame **was** moved (by `GotoState`, `PushState`, `PopState`, or `GotoLabel`),
  leave the frame's moved target `code` position intact.
- **Step-ending and restart checks:** after committing the post-loop position and any push-stack patch, apply the
  standard top-level `yields` checks in precedence order:
  - Destroyed object (`destroyed` or `bDeleteMe`) or closed action gate (`bInitialized` clear or `bDoWorkFinished`
    set): end the step cleanly; if the action gate later re-opens, execution resumes cleanly at `after_pc` (or the
    moved target if a transition also occurred) with no dangling iterator.
  - Moved frame (`GotoState`, `PushState`, `PopState`, or `GotoLabel`): stop the current interpreter run so the
    outer `step` loop checks the per-step state-change restart bound (and checks whether a pending latent action
    was set during `BeginState` or `PushedState`, in which case the step stops rather than restarting) and
    continues at the new state or label.
  - Pending latent action (`Sleep` or another latent wait still pending): end the step cleanly; on a future tick
    after the latent poll clears it, state code resumes cleanly at `after_pc`.

**Partial-write note:** because all three `foreach` stops are settled without any `NotRead` refusal, no `NotRead`
ever follows partial loop writes. If an unrelated runtime error or another native's `NotYet` occurs mid-loop after
earlier iterations have mutated heap or frame state, that refusal carries `after_partial_writes` under the VM's
standard partial-write accounting.

## 5. Implementation notes for `crates/ow-vm`

- **Zero `NotRead` stops remain in `crates/ow-vm/src/states.rs`.** All nine `NotYet::not_read` sites on
  `origin/main` (`36afe7232`) are retired: probe lookup (`unread_probe`), the four legacy `auto_state` branches,
  the four `auto_state_off` refusals, `authority`, and the three `yields` `foreach` refusals.
- **Decoded state flags on `StateCode`:** store `flags` from `StateBody` in `StateCode` when `load_state` reads the
  state body, and define `STATE_SIMULATED` (value `4`) next to `STATE_AUTO` (value `2`).
- **Interpreter seam in `crates/ow-vm/src/interp/eval.rs`:** pass `iterators.is_empty()` to `states::at_statement`
  and `states::goto_label` (just as `eval.rs` already passes it to `states::yields`), and record `after_pc` when
  `IteratorPop` empties `iterators` so `states` can apply the `orig_stack_len` push-stack fixup and `after_pc`
  commit cleanly before `yields` runs.
- **`ParityMode::Reference` is unchanged:** under `Reference`, `natives_core.rs` keeps its C++ approximation,
  `process_state` remains a no-op, and `PushState`, `PopState`, and `Sleep` remain unbound.

## 6. Synthetic test plan (for the implementer lane)

All tests use invented packages, classes, states, and objects (`AGENTS.md` rule 9):

1. **All 32 probe events:**
   - `Enable`, `Disable`, `probe_enabled`, and `send_world_event` accept every one of the 22 newly settled probe
     names (including `Bump`, `HitWall`, `BaseChange`, `UnusedProbe`, and `All`) without returning `NotRead`.
   - `Disable('All')` does **not** disable `Tick` or `EndState`; `Enable('All')` does **not** re-enable `Tick` or
     `EndState` after they were disabled.
   - A non-probe name still logs the `"is not a probe function"` line and leaves the mask unchanged.
2. **Total `GotoState('Auto')`:**
   - Class with auto flag (value `2`) set resolves to no state even if a synthetic child or parent state also has
     flag `2` (no `AUTO_FLAGS_DISAGREE` refusal).
   - Class with auto flag clear and no auto state anywhere in its chain resolves silently to no state (no
     `AUTO_FLAGS_DISAGREE` refusal).
   - Class with auto flag clear declaring **two** auto states picks the first in `first_child` through `next_field`
     order (and in descending export-index order when `first_child` is `0`), with no `AUTO_TWO_IN_ONE_CLASS`
     refusal.
   - Synthetic runtime class with no package export resolves to an inherited auto state when an ancestor has one,
     or silently to no state when none does.
   - Class with a corrupt/unreadable class body returns `VmError::Decode` (not `NotRead`), write-free before
     creating a state frame.
3. **Non-authority actor state code (`STATE_Simulated`):**
   - Actor with `Role` of `0`, `1`, or `2` in a non-simulated state (flags `0` or `2`): `process_state` returns
     cleanly as a no-op, writes nothing, runs no code, and does **not** decrement a pending `Sleep`'s
     `LatentFloat`.
   - Actor with `Role` of `0`, `1`, or `2` in a simulated state (flags `4` or `6`): `process_state` polls pending
     `Sleep` and executes state code normally.
   - Actor with `Role` of `3` (`ROLE_Authority`) runs both simulated and non-simulated states as before.
   - Non-authority actor starting a step in a simulated state that calls `GotoState` into a non-simulated state
     finishes the current step's transition, then stops ticking state code on the next tick.
   - Malformed non-byte `Role` property returns a data error (not `NotRead`).
4. **`foreach` inside state code:**
   - **`Sleep` inside `foreach` (2-element array):** both loop iterations run synchronously in tick 1, the step ends
     with `Sleep` pending, and after the sleep completes execution resumes at the statement immediately after the
     `foreach` (never re-running the loop).
   - **`PushState` inside `foreach` (2-element array):** iteration 1 pushes state `P` (`PausedState` then
     `PushedState`), iteration 2 still executes synchronously (observing `GetStateName()` returning `'P'`), at loop
     exit the saved resume position for the pushed entry is patched to the statement after the `foreach`, `P`'s
     state code runs, and when `P` calls `PopState()` execution resumes cleanly at the statement immediately after
     the `foreach`.
   - **`PushState` followed by `GotoState` (without `bKeepStack`) inside the same `foreach`:** stack is cleared, no
     out-of-bounds patch occurs, and execution restarts cleanly in the `GotoState` target after the loop finishes.
   - **`bInitialized` cleared inside `foreach` of `process_action_sequence` (2-element array):** both iterations
     complete synchronously, the step ends cleanly at the statement after the `foreach`, and if `bInitialized` is
     later set true again execution resumes at the statement after the `foreach`.
   - **`GotoLabel` inside `foreach`:** both iterations complete synchronously, then execution jumps to the target
     label (same state or parent state) without leaking an iterator.
   - **`break` (`IteratorPop`) after `Sleep` or `PushState` inside `foreach`:** exits the loop immediately after
     the `break`, commits `after_pc` (and patches `StateStack[orig_stack_len].code` if pushed), and yields cleanly.
5. **`ParityMode::Reference`:** confirms existing Reference behavior is unchanged.

## 7. Live checks that would confirm these rules (`bl-sdk`, the RTSE way)

Every rule above is **UNVERIFIED** until confirmed in the running game:

- **Probes (ids `300` through `331`):** on a live actor in Sanctuary, call `Disable('Bump')`, `Enable('Bump')`,
  `Disable('All')`, and `Enable('All')` with script logging captured. Expect no `"is not a probe function"` log
  for any of the 32 names, and expect `Disable('All')` to leave `Tick` running.
- **`GotoState('Auto')`:** read `GetStateName()` right after load on `WorldInfo.Game` (`PendingMatch`), the local
  `WillowPlayerController` (`PlayerWaiting`), a held `WillowWeapon` (`Inactive`), a `WillowPickup` (`Pickup`), and
  a `WillowPlayerPawn` (`None`).
- **Non-authority simulated vs non-simulated state code:** on a client actor (or a scratch actor with `Role` set to
  `ROLE_SimulatedProxy`, value `1`), confirm state code and `Sleep` advance in a `simulated state` (for example a
  weapon state carrying flag `4`) and do not advance in a non-simulated state.
- **`foreach` with `Sleep` / `PushState`:** if a test state script with a 2-element `foreach` calling `Sleep` or
  `PushState` can be executed in the game, log each iteration and the post-loop statement to confirm both
  iterations complete before the sleep wait or pushed-state code runs, and that resumption lands on the post-loop
  statement.
