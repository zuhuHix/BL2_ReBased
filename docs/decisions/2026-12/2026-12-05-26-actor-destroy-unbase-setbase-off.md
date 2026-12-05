## 2026-12-05: Unbase destroyed actors and living attached children via SetBase in ParityMode::Off

AI-assisted (Antigravity). Lane `IMPL-ACTOR-DESTROY-UNBASE-SETBASE` (clean room: implemented solely from
`docs/verification/NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` §4.2 [landed on `main`, decision `2026-12-05-07`] and
`docs/verification/NATIVE_ACTOR_SETBASE.md` without reading the executable, `local/analysis/`, Ghidra, or REA output).
Status: **UNVERIFIED** in the running game (placeholder `NNN`; numbered by Hub before PR publish). `ParityMode::Reference`
is unchanged.

## Context

Link 14 (`bleed_out_respawn`) reached `crates/ow-world/src/actors.rs:1508` (`"unbasing a destroyed actor (SetBase)"`)
when destroying an actor with a non-`None` `Base`. `docs/verification/NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` §4.2
already settled the Off unbasing contract by delegating to the shared `Actor.SetBase(None)` preflight and commit helpers
in `crates/ow-world/src/world/set_base.rs`, gated by `set_base::READ_CLASSES`.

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
        returns `Ok(true)` early (after removing `actor` from `actors.destroying`) if `bDeleteMe` became `true`.
     2. Snapshots `actor`'s `Attached` list; for each non-`None` child in the snapshot that is resident (refusing with
        `NOT_LOADED` + `after_writes` if unloaded), not `bDeleteMe`, and still has `Base == Some(actor)`, runs
        `set_base::commit_unbase(vm, child)` (wrapped in `after_writes`).
     3. Empties `actor`'s `Attached` list (`Value::array(Vec::new())`).
   - `ParityMode::Reference` keeps the original `NotRead` refusals unchanged.

## Verification

- **Automated tests (synthetic fixtures only; `UNVERIFIED` in the running game):**
  - Added `destroy_unbases_actor_and_living_attached_children_in_off`,
    `destroy_unbase_refuses_non_read_classes_write_free_and_honors_early_delete_me`, and
    `destroy_unbase_keeps_reference_mode_unchanged` in `crates/ow-world/src/world/tests.rs`.
  - Workspace build, workspace tests, `crate_edges_test.py`, `leak_gate.py`, and `git diff --check` all run green.
- **Visual / runtime / real-game validation:** Not run here (Runner R runs the installed `--slice-gate` probe; every
  rule remains `UNVERIFIED` in the running game).
