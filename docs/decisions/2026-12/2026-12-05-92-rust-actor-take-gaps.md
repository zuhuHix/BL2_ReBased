## 2026-12-05: Close all 6 remaining NotRead paths in ow-world actor_take

AI-assisted (Antigravity). Lane `IMPL-ACTOR-TAKE-GAPS` (branch `fix/rust-actor-take-gaps`, clean room: implemented
solely from `docs/verification/NATIVE_GESTALT_AND_ACTOR_TAKE_GAPS.md` section 3, decision `2026-12-05-89`, without
reading `local/analysis/`, Ghidra databases, or disassembly output). Every native rule below remains **UNVERIFIED**
in the running game (no live `bl-sdk` session was run).

### Decision

Close all **6 / 6** remaining `NotRead` paths (`AT1`–`AT6`) in `crates/ow-world/src/world/actor_take.rs` in
`ParityMode::Off` while leaving `ParityMode::Reference` unchanged, adding `0` `native_shadows()`, keeping
`crates/ow-inventory/src/gestalt.rs` untouched, and refusing skipped-decode properties (`DefStore::is_skipped_or_inherited`)
and undefined class stubs with typed `NotYet { NotRead }`:

1. **`Actor.ComponentList(BaseClass, out Component)` (`AT1`):**
   - Reclassified the iterator guard's `COMPONENTS_CHANGED` refusal from `NotRead` to `NotPorted` (host VM snapshot
     `IteratorResult` API limitation vs live index progression), preserving `after_partial_writes`, and added actor
     residency (`NotPorted`) and scalar `array_dim == 1` validation on `Components`.
2. **`Controller.IsUsingVehicle(bool bCheckDrivenVehicle)` (`AT2`, `AT3`, `AT4`):**
   - Replaced the 3-class `ON_FOOT` allowlist with the exhaustive 21-subclass `Engine.Vehicle` inheritance rule
     (all 10 `Engine.Vehicle` subclasses return `true`; all 11 non-`Vehicle` `Pawn` subclasses return `false`, and any
     script subclass inherits its ancestor's result).
   - When `Pawn` is already an `Engine.Vehicle`, returns `true` without reading `DrivenVehicle`.
   - When `bCheckDrivenVehicle` is true and `Pawn.DrivenVehicle` is non-`None`, returns `is_a(DrivenVehicle,
     Engine.Vehicle)` via the heap class chain without loading `DrivenVehicle`'s property slots.
   - Reclassified unloaded/failed/slotless `Pawn` (and `Controller`) residency from `NotRead` to `NotPorted`.
3. **`Actor.SetOwner(Actor NewOwner)` (`AT5`, `AT6`):**
   - Removed the `REFRESH_CHANGED` equality refusal after `LostChild`/`GainedChild`: runs `refresh_plan` live on the
     post-event `AllComponents` / visibility state and writes `bNeedsReattach = true` on every matching primitive
     component plus `bNetDirty = true` on the actor.
   - Replaced `component_setters::reattach_check` delegation with `Actor.SetOwner`'s inline `BeginDeferredReattach`
     preflight (never reading `comp.Scene`):
     - `comp.Owner == None` stops with `NotPorted` (`DEFERRED_REATTACH_QUEUE`, world deferred-reattach list not
       ported).
     - Unloaded/failed/slotless `comp.Owner` stops with `NotPorted` (`REATTACH_OWNER_NOT_LOADED`).
     - Non-default live `comp.Owner` with `(bStatic || bTickIsDisabled) && !bDeleteMe` stops with `NotPorted`
       (`REATTACH_OWNER`, immediate `UpdateComponentsInternal(false)` not ported).
4. **Pre-Sol hardening:**
   - Enforced `is_unloaded || is_failed || slotless/no-layout` residency checks (`NotPorted`), scalar `array_dim == 1`
     property checks on every accessed field, pre-write preflight before mutating `Owner`, and `after_counted_writes`
     wrapping on any error after committed writes.

### Verification

- **Automated tests (synthetic fixtures only):**
  - `cargo build --workspace -j 8`: pass (`0` warnings).
  - `cargo test --workspace -j 8 --no-fail-fast`: **4,331 passed, 0 failed, 59 ignored** (`10/10` in
    `world::actor_take::tests`, `867/0/7` in `ow-world`).
  - `python tests/crate_edges_test.py`: **19/19 OK**.
  - `python tools/decisions_index.py --check --baseline origin/main`: OK (`1 added, 0 edited`).
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: 0 errors (local worktree has no private names list).
  - `git diff --check`: clean; `CR = 0`, `BOM = False` across all touched files.
- **Visual / real-game validation:** none run (all rules remain **UNVERIFIED** in the running game).
