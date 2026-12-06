## 2026-12-05: Implement behavior run.rs, IInstanceData, anim events, and CanPlayBehaviorData PlayLocal in Off

AI-assisted (Antigravity / Gemini 4 Neon & Claude Opus 5.5). Lane IMPL-BEHAVIOR-RUN-AND-INSTANCEDATA, rebased onto
`origin/main` (`ef0b55b3e`). Clean room: implemented strictly from the clean-room
specification in PR #870 (`docs/verification/NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md`, decision
`2026-12-04-48`) and cooked package declarations (`Engine.upk`, `GearboxFramework.upk`, `WillowGame.upk`); this lane
did not open Ghidra, `local/analysis/`, or REA output. No real-game session was run. Every rule remains **UNVERIFIED**
in the running game. Off only; `ParityMode::Reference` is completely unchanged.

- **Why:** Five `NotYet::NotRead` stops in `crates/ow-behavior/src/kernel/run.rs` blocked behavior list execution,
  `Engine.IInstanceData` context/helper resolution, `GearboxAnimDefinition.OnStart`/`OnServerStart`, and
  `SpecialMoveComponent.CanPlayBehaviorData` `PlayLocal` evaluation in `ParityMode::Off`. PR #870 settled all five
  rules and recorded two corrections (`CanPlayBehaviorData` `PlayLocal` uses direct read-only
  `Controller.IsLocalPlayerController()` rather than script `IsLocalController()`, and `GearboxAnimDefinition`
  notifies `Actor.GeneratedEvents`).
- **What was decided (Off only; `ParityMode::Reference` unchanged; all UNVERIFIED in game):**
  1. **`Engine.BehaviorBase.RunBehaviors` (`NextExecutionDelayTime`):**
     - Removed both the preflight check requiring `NextExecutionDelayTime` on `BehaviorKernelInfo` and the post-dispatch
       refusal when `NextExecutionDelayTime != 0.0`.
     - Preserved the shared zero-initialized `BehaviorKernelInfo` (only `bIsInitialRunOfThisBehavior` set) passed across
       behaviors in the same list and discarded after the loop returns (no wait scheduled).
  2. **`Engine.IInstanceData` and `Engine.InstanceDataHelper`:**
     - Bound `Engine.InstanceDataHelper.GetFirstInstanceDataObject` (dropping the non-existent `GearboxFramework` alias),
       `Engine.InstanceDataHelper.GetAllInstanceDataObjects`, and `Engine.InstanceDataHelper.GetInstanceDataState`.
     - Resolved `IDT_Object`, `IDT_ActorComponent`, and `IDT_Actor` by name from the `Type` field's
       `EInstanceDataType` enum (never hardcoded byte constants); out-of-range bytes are treated as non-object entries.
     - On a non-None `InstancedDataContextName` / `DataName` where the target implements `Engine.IInstanceData`,
       preflighted target residency (`NotRead` if unloaded without loading), method signature, and `Vm::check_call`,
       invoked `GetInstanceData(DataName, out InstanceData)` via `Vm::call` (marking post-write failures
       `PARTIAL_WRITES`), and applied the three distinct extraction rules:
       - `StaticGetAllBehaviorContexts` / `StaticGetBehaviorContext`: only when `GetInstanceData` returns `true`, scans
         every entry in order and appends `Object` (`IDT_Object`/`IDT_Actor`) or `ComponentData.Component`
         (`IDT_ActorComponent`), including `None` references, returning `true` once any object-bearing entry is seen.
       - `GetFirstInstanceDataObject`: only when `GetInstanceData` returns `true` and the output is non-empty, inspects
         **index 0 only** and returns `Object` or `ComponentData.Component` (even if `None`, replacing `DefaultValue`),
         else `DefaultValue` (normalizing omitted optional `DefaultValue` to `Value::Object(None)`).
       - `GetAllInstanceDataObjects`: preflights `out InstanceDataObjects`, invokes `GetInstanceData` ignoring its bool
         return value, scans every entry, skips `None` references, appends non-None objects onto existing entries
         without clearing, and returns whether any non-None object was appended.
     - `GetInstanceDataState`: preflights `out InstanceData`, walks `InstanceDataState.Data` in index order, appends
       copies whose `Name` matches `DataName` (exact `NameId` match) without clearing, and returns whether at least one
       matched.
  3. **`BehaviorBase.StaticGetAllBehaviorContexts` append semantics:**
     - Retired the non-empty `Contexts` refusal; existing `Contexts` entries are preserved and newly resolved entries
       (including `None` from named `IInstanceData` object-bearing slots) are appended onto index 1.
  4. **`GearboxFramework.GearboxAnimDefinition.OnStart` / `OnServerStart`:**
     - Bound only under `GearboxFramework.GearboxAnimDefinition` (dropping the non-existent `Engine` aliases).
     - Write-free preflight checks receiver residency, scalar `BehaviorProviderDefinition`, kernel presence, live
       consumer process from `ConsumerHandle` (`Owner::Crate` refuses `NotPorted`; absent/None/invalid/unowned/released
       returns `Ok(Value::None)`), and the consumer actor's `Actor.GeneratedEvents` (base `Engine.SequenceEvent` and
       `GearboxFramework.SeqEvent_PopulatedActor` are no-ops; a `WillowGame.WillowSeqEvent_CustomEvent` whose
       `EventName` matches `OnStart` / `OnServerStart` refuses `NotYet::LayerAbsent` for Kismet sequence activation
       before mutating state; non-matching `EventName` is a no-op; any other unread `SequenceEvent` subclass refuses
       `NotYet::NotRead`).
     - Commit fires `OnStart` / `OnServerStart` (link id `-1`, no payload) on the definition's
       `BehaviorProviderDefinition` for that consumer only, marking post-write refusals `PARTIAL_WRITES`.
  5. **`SpecialMoveComponent.CanPlayBehaviorData` (`PlayLocal`):**
     - Replaced the non-pawn refusal and `IsLocalController` VM-call path with the direct read-only, load-free check:
       non-`Engine.Pawn` owners return `false`; `Pawn.Controller == None` or non-`Engine.PlayerController` (including
       AI controllers such as `WillowMind`) returns `false`; `PlayerController.Player` non-None and an
       `Engine.LocalPlayer` subclass returns `true`, else `false`.
     - Retained `pub const READ_ONLY_QUERIES` for downstream `ow-combat` tests while removing all `vm.call` use from
       `CanPlayBehaviorData`.
  6. **Skipped-decode, undefined-stub, and method-lookup hardening (Off only):**
     - Guarded semantic property reads (`BehaviorProviderDefinition`, `SMI`, `WorldInfo`, `Controller`, `Player`,
       `Actor.GeneratedEvents`, `WillowSeqEvent_CustomEvent.EventName`, `WorldInfo.NetMode`) with
       `DefStore::is_skipped_or_inherited` -> write-free typed `NotYet::NotRead`.
     - Strengthened `is_resident` and `is_a_path_checked` to refuse unloaded or undefined class stubs with typed
       `NotYet::NotRead` instead of silently returning `false`.
     - Used `Vm::find_loaded_method` fast path before `Vm::find_method` in `prepare` and `query_instance_data`, and
       tracked `counters(vm)` (including `vm.class_code_loads()`) across `implements_instance_data` +
       `query_instance_data` so any post-load failure carries `PARTIAL_WRITES`.
- **Files touched:**
  - `crates/ow-behavior/src/kernel/run.rs`
  - `crates/ow-behavior/src/kernel/run_tests.rs`
  - `docs/decisions/2026-12/2026-12-05-03-behavior-run-and-instancedata-off.md`
- **Tests (`crates/ow-behavior/src/kernel/run_tests.rs`):**
  - Updated and expanded synthetic tests covering `NextExecutionDelayTime` propagation/discard, `StaticGetAllBehaviorContexts`
    append semantics and out-param preflight, `EInstanceDataType` reordered-enum extraction across all three callers plus
    `GetInstanceDataState` exact `NameId` append, out-of-range enum byte handling, post-write `PARTIAL_WRITES` marking,
    load-free residency refusals on cold store objects, `CanPlayBehaviorData` `PlayLocal` across pawns/vehicles/non-pawns/
    AI controllers/player controllers/local players without calling `IsLocalController`, `GearboxAnimDefinition.OnStart` /
    `OnServerStart` single-provider firing and `Actor.GeneratedEvents` preflight (`LayerAbsent`, `NotRead`, no-ops,
    crate-owned `NotPorted`), and `ParityMode::Reference` invariance via `natives::Pack`.
- **Verified:** automated workspace build (0 warnings), `cargo test --workspace`, `tests/crate_edges_test.py`,
  `tools/decisions_index.py --check --baseline origin/main`, and `tools/leak_gate.py --range origin/main..HEAD` (CTest
  and `tools/verify_packages.py` not run for Rust-only `crates/ow-behavior/` change; visual N/A; `--slice-gate` not
  run).
- **Not verified:** every rule remains UNVERIFIED in the running game; Kismet `WillowSeqEvent_CustomEvent` activation
  remains `LayerAbsent`; unread `SequenceEvent` subclasses remain `NotRead`; live `--slice-gate` runs are handled
  separately.
- **Sensitive files:** none.
