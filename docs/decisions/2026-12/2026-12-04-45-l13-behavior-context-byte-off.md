## 2026-12-04: Fix BehaviorBase.StaticGetAllBehaviorContexts parameter order in Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane G (warm fixer), branched from `origin/main` (`99cba9361`). Clean room:
diagnosed from `crates/ow-behavior/src/kernel/run.rs`, `docs/verification/NATIVE_BEHAVIOR_CONTEXT.md`, and the cooked
`Engine.upk` declarations and `BehaviorBase.ApplyBehavior` bytecode via `research/script_disasm.py`; this lane did not
open Ghidra, `local/analysis/`, or REA output. No real-game session was run. Every rule remains UNVERIFIED in the
running game. Off only; `ParityMode::Reference` is completely unchanged.

- **Context.** On slice link 13 (`go_down`), after clearing `D_Attributes.HealthResourcePool.HealthRegenerationDisabled`
  and `WillowLeviathanService.RecordCharacterDownEventForPlayer`, the run stopped with
  `stopped after partial writes: the context data has no BehaviorContext byte` in `crates/ow-behavior/src/kernel/run.rs`
  (`resolve`). Inspecting `Engine.upk` showed that `BehaviorBase.StaticGetAllBehaviorContexts` declares its `out
  array<Object> Contexts` parameter at index 1 (immediately after `DebugCaller`), and `BehaviorBase.ApplyBehavior` calls
  it as `(Self, AllContexts, Context, SelfObject, MyInstigatorObject, OtherEventParticipantObject, EventData)`.
  `NATIVE_BEHAVIOR_CONTEXT.md` had mis-listed `out array<Object> Contexts` last (index 6), so `static_all_contexts` in
  `run.rs` read `AllContexts` (an empty array) as `ContextData`, read `ContextData` as `SelfObject`, shifted `SelfObject`
  and `MyInstigatorObject` by one, ignored `OtherEventParticipantObject`, and tried to write `Contexts` at index 6
  (`EventData`).
- **What was decided:**
  - In `crates/ow-behavior/src/kernel/run.rs` (`static_all_contexts`):
    - Align argument indices to `Engine.upk`: `Contexts` (`out array<Object>`) at index 1, `ContextData` at index 2,
      `SelfObject` at index 3, `MyInstigatorObject` at index 4, `OtherEventParticipantObject` at index 5 (and optional
      `EventData` at index 6, unread by the resolver as before).
    - Strictly reject any non-array value in `Contexts` with `VmError::Script` (keeping the existing `NotYet { NotRead }`
      refusal for a non-empty `Contexts` array).
    - Preflight `Contexts` writability with `NativeCall::check_out` before `resolve` (which may query
      `Engine.IInstanceData`) and again with the resolved array before `NativeCall::set_out`.
  - In `crates/ow-behavior/src/kernel/run.rs` (`struct_field`): require `decl.array_dim == 1` so a fixed-size array
    field is never read as a scalar.
  - In `docs/verification/NATIVE_BEHAVIOR_CONTEXT.md`: correct the signature table entry and sibling note for
    `BehaviorBase.StaticGetAllBehaviorContexts` to match `Engine.upk`.
  - `ParityMode::Reference` remains untouched (`run::register` is Off-only; `reference_binds_nothing` verifies
    `STATIC_ALL_CONTEXTS` stays unbound in Reference).
- **Tests:**
  - `crates/ow-behavior/src/kernel/run_tests.rs`: updated the synthetic declaration of
    `Engine.BehaviorBase.StaticGetAllBehaviorContexts` and `the_static_context_resolvers_pick_by_selector` to `Engine.upk`'s
    parameter order (`outs[1]`), and added `static_all_contexts_matches_engine_parameter_order_and_preflights_out`
    covering omitted optional `EventData`, `OtherEventParticipantObject` at index 5, non-array `Contexts` rejection, and
    non-`out` `Contexts` preflight before `resolve`.
  - Existing `reference_binds_nothing` continues to assert `ParityMode::Reference` invariance.
- **Verified:** synthetic unit tests and workspace gates. **Not verified:** everything in the running game (and live
  L13 `--slice-gate` re-run is owned by Runner R).
- **Sensitive files:** none.
