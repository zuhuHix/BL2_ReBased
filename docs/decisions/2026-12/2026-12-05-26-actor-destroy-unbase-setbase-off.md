## 2026-12-05: Unbase destroyed actors and handle re-entrant Actor.Destroy in ParityMode::Off

AI-assisted (Antigravity). Lane `IMPL-ACTOR-DESTROY-UNBASE-SETBASE` (clean room: implemented solely from
`docs/verification/NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` §4.2 [landed on `main`, decision `2026-12-05-07`],
`docs/verification/NATIVE_ACTOR_DESTROY_REENTRANT.md` [PR `#903`, decision `2026-12-05-30`], and
`docs/verification/NATIVE_ACTOR_SETBASE.md` without reading the executable, `local/analysis/`, Ghidra, or REA output).
Merge dependency: depends on docs PR `#903` (`2026-12-05-30`) for `NATIVE_ACTOR_DESTROY_REENTRANT.md`.
Status: **UNVERIFIED** in the running game. `ParityMode::Reference` is unchanged.

## Context

Link 14 (`bleed_out_respawn`) reached `crates/ow-world/src/actors.rs:1508` (`"unbasing a destroyed actor (SetBase)"`)
when destroying an actor with a non-`None` `Base`, and then hit `crates/ow-world/src/actors.rs:1459` (`"Destroy of an
actor whose destroy routine is running"`) when `InteractionProxy.BaseChange()` saw `Base == None` during `SetBase(None)`
and invoked `Destroy()` re-entrantly. `NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` §4.2 and
`NATIVE_ACTOR_DESTROY_REENTRANT.md` settle both Off contracts with zero Hub rulings needed.

## Decision

1. **Shared unbase helpers (`crates/ow-world/src/world/set_base.rs`):**
   - Exposed `pub(crate) fn preflight_unbase(vm: &Vm, actor: ObjRef)` and `pub(crate) fn commit_unbase(vm: &mut Vm,
     actor: ObjRef)` as thin wrappers around `set_base::preflight` / `set_base::run` with `(None, None, NameId::NONE)`,
     reusing `READ_CLASSES`, residency checks, `Base`/`BaseSkelComponent`/`BaseBoneName` clearing, old-base `Attached`
     removal, `Detach(actor)` + live re-check + `BaseChange()` order with zero duplicated logic.
2. **Destroy preflight & commit (`crates/ow-world/src/actors.rs`, `ParityMode::Off` only):**
   - In `destroy_preflight`: when `Base` is non-`None`, delegates to `set_base::preflight_unbase(vm, actor)?`; for each
     living (`!is_destroyed`) child in `Attached` whose `Base == Some(actor)`, checks residency and delegates to
     `set_base::preflight_unbase(vm, child)?`. Receivers or living attached children outside `set_base::READ_CLASSES`
     (such as `Pawn`) or with unloaded receiver/base/child continue to refuse write-free with `set_base::NOT_RESOLVED`
     or `set_base::NOT_LOADED`.
   - In `destroy`: right after `Destroyed()` / `world_drop` and before `set_owner(None)`:
     1. Re-checks live `Base`; if non-`None`, runs `set_base::commit_unbase(vm, actor)` (wrapped in `after_writes`) and
        returns `Ok(true)` early (after popping one frame from `actors.destroying`) if `bDeleteMe` became `true`.
     2. Snapshots `actor`'s `Attached` list; for each non-`None` child in the snapshot that is resident (refusing with
        `NOT_LOADED` + `after_writes` if unloaded), not `bDeleteMe`, and still has `Base == Some(actor)`, runs
        `set_base::commit_unbase(vm, child)` (wrapped in `after_writes`).
     3. Empties `actor`'s `Attached` list (`Value::array(Vec::new())`) and returns `Ok(true)` early if `bDeleteMe`
        became `true`.
     4. Calls `set_owner(vm, actor, None)` and returns `Ok(true)` early if `bDeleteMe` became `true`.
   - **Re-entrant `Actor.Destroy` (`NATIVE_ACTOR_DESTROY_REENTRANT.md` §3, Off only):**
     - Removed the depth-1 `NotRead` refusal in `destroy_preflight` with no arbitrary host depth cap (bytecode re-entry
       is bounded cleanly by the VM's existing `Limits::max_call_depth` / `Vm::check_depth` returning `VmError::Script`),
       pushing one frame on entry and popping exactly one frame on exit (`pop_destroying_frame`) so nested frames never
       clobber outer frames.
     - Early exits on `bDeleteMe == true` (after receiver `Base` unbase, after emptying `Attached`, and after
       `SetOwner(None)`; intentionally not immediately after `Destroyed()` or `PostScriptDestroyed()`) skip repeated
       level-list removal, `heap.destroy`, `states::forget`, `SceneLayer::forget`, and `Timers::forget`.
   - `ParityMode::Reference` keeps both the original unbase `NotRead` refusals and the original depth-1 re-entrant
     `NotRead` refusal unchanged.

## Verification

- **Automated tests (synthetic fixtures only; `UNVERIFIED` in the running game):**
  - Added `destroy_unbases_actor_and_living_attached_children_in_off`,
    `destroy_unbase_refuses_non_read_classes_write_free_and_honors_early_delete_me`,
    `destroy_unbase_keeps_reference_mode_unchanged`,
    `reentrant_destroy_from_base_change_and_destroyed_and_depth_cap`, and
    `reentrant_destroy_keeps_reference_mode_unchanged` in `crates/ow-world/src/world/tests.rs`.
  - Workspace build, workspace tests, `crate_edges_test.py`, `leak_gate.py`, and `git diff --check` all run green.
- **Visual / runtime / real-game validation:** Not run here (Runner R runs the installed `--slice-gate` probe; every
  rule remains `UNVERIFIED` in the running game).
