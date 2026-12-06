## 2026-12-05: Implement Maya action-skill tail gaps (FlagExpressionEvaluator and SpecialMoveComponent) in Off

AI-assisted (Antigravity). Lane `IMPL-MAYA-ACTION-SKILL-TAIL`, clean-room implementer from published spec PR `#890` (`docs/verification/NATIVE_MAYA_ACTION_SKILL_TAIL.md`, decision `2026-12-05-17`; merge dependency: docs PR `#890` lands first).

- **Why:** Close the remaining unread `NotYet { NotRead }` stops in `crates/ow-skills/src/action_skill/flag_expression.rs` and `crates/ow-skills/src/action_skill/special_move.rs` for Maya's Phaselock and skill trees in `ParityMode::Off`, while keeping `ParityMode::Reference` unchanged.
- **What:**
  - **Part 1 (`crates/ow-skills/src/action_skill/flag_expression.rs`, `flag_expression_tests.rs`):**
    - Implemented timed flag tests `FLAG_HasBeenTrueForXSeconds` (`2`) and `FLAG_HasBeenFalseForXSeconds` (`3`) evaluating `FlagEvalConditional.TimeSeconds` (`AttributeInitializationData` via `ow-attr`, or scalar float in minimal synthetic fixtures) with `ContextSource`, and fixed opposite-timestamp zeroing (`LoweredTime = 0.0` on raise, `RaisedTime = 0.0` on lower/expiry).
    - Extended flag-store lookup to all three cooked `IFlagProvider` implementers (`GearboxMind` and `WillowPlayerController` auto-creating on miss and refreshing `EvaluationExpression` with `store`; `RuleEngine` and `GearboxRuleEngine` returning `None` -> `false` with zero writes on miss and refreshing existing computed entries once per `TimeSeconds` using `None` or `MyGearboxMind`). Kept the defensive `NotRead` guard on out-of-step `DynamicFlagDefinitions` / `DynamicFlags` arrays and synthetic non-`GearboxMind` `IRuleEngineOwner` classes.
    - Implemented all six concrete `FlagValueResolver` subclasses: `RuleEngineFlagValueResolver`, `ObjectFunctionFlagValueResolver` (non-throwing missing-function `0.0` fallback, zero-filled args, `Float`/`Int`/`Bool`-only return conversion, round-to-nearest-even `f32::round_ties_even()`), `ObjectPropertyFlagValueResolver` (copy-on-read `Core.Object.Flag` lookup so expiry does not write back; in-place `SetValue`), `MultipleFlagValueResolver` (`false` when context does not implement `IFlagProviderGroup`; typed `NotRead` on unread group iterator), `FromContextFlagValueResolver` (`MyFlagDef` delegation with cycle guard), and `TransformedFlagValueResolver` (`WillowAIPawn.TransformType == Transform`, timed tests ignoring duration).
    - Implemented computed-flag + `ValueResolver` hand-off (`FlagDefinition.SetValue` re-running `ContextResolverChain` from the resolved context), reclassified `IsFalse` with neither `EvaluationExpression` nor `ValueResolver` and missing/invalid `EvaluationExpression.Evaluate` to `VmError::Script`.
  - **Part 2 (`crates/ow-skills/src/action_skill/special_move.rs`, `special_move_tests.rs`):**
    - `SpecialMoveDefinition.IsLocalAuthority(None)` now returns `false` write-free.
    - Extended `SetReplicatedSMData` across all four cooked `SpecialMoveInterface` roots (`GearboxPawn` / subclasses, `WillowInteractiveObject`, and `WillowVehicle` writing `ReplicatedSMData` + wrapping `DirtyCounter` + `bNetDirty = true`; `WillowPopulationPoint` as an exact no-op).
    - Implemented `NextSpecialMove` load-free acyclic preflight (cyclic chain -> `VmError::Script` write-free), reverse-order prepend at index `0` of `SMDQueue` inside `Start` (carrying parent `Data`, `PlayRateScale = 1.0`, `Duration = 0.0`, no callback), zero-duration wipe via `Stop(bClearQueue = true)`, and single-entry `SMDQueue[0]` drain at the end of `Stop(bClearQueue = false)`.
    - Updated completion callbacks to treat missing `CallbackName` as a silent no-op and zero-fill arbitrary parameter frames while writing `bInterrupted` into every non-return `Bool` `bInterrupted` parameter; reclassified missing definition script events on loaded classes to `VmError::Script`; added `ClientStarted` `out SMData` write-back into `CurrentSMData` before checking `duration <= 0.0`.
    - Separated `Owner` (`Role` checks and server-forward guards) from `SMI` (`GetSMDToPlay`, `IsLocalAuthority`, `AuthorityCanPlay`, `SetReplicatedSMData`, events, default callback) across `Play` and `Queue`; `Play` with `Owner == None` empties `SMDQueue` after gates pass and returns `0.0` without mutating `CurrentSMData`; `Queue` with `Owner == None` refuses write-free with `VmError::Script`, and `Queue` with `Owner.Role < ROLE_Authority` refuses with `NotYet { NotPorted }`.
    - Kept `special_move::register` untouched so concurrent `SpecialMoveBound` work (`#885`) merges cleanly.
  - **Pre-Sol hardening (`ParityMode::Off` only; `ParityMode::Reference` unchanged):**
    - Merged `origin/main` cleanly to bring in `DefStore::is_skipped_or_inherited`, and wired it to write-free
      `NotYet { NotRead }` across Off semantic property reads in `flag_expression.rs` (`field`, `may_need_store`,
      `resolve_flag_property`) and `special_move.rs` (`need`, `get`, `loaded_field`, `record_preflight`,
      `write_record`), plus undefined class-stub guards (`!layout.is_defined()`).
    - Extended `flag_expression::register`'s `after_partial_writes` check and `special_move::loaded_method`'s
      load-free guard to include `Vm::class_code_loads()`.
    - Added synthetic direct + inherited skipped-property regression tests in `flag_expression_tests.rs` and
      `special_move_tests.rs`.
- **Verification & status:**
  - Every rule above is **UNVERIFIED in the running game** until confirmed by the `bl-sdk` plan in `NATIVE_MAYA_ACTION_SKILL_TAIL.md` §5.
  - Verified with synthetic unit tests (`AGENTS.md` rule 9), `cargo build --workspace`, `cargo test --workspace`, `python tests/crate_edges_test.py`, cooked UPK symbol cross-check (`Core.upk`, `Engine.upk`, `GearboxFramework.upk`, `WillowGame.upk` via `ow-package --exports`), and `tools/leak_gate.py`.
- **Mode split:** `ParityMode::Reference` is completely unchanged (both modules remain unbound under Reference).
- **Hub rulings:** Zero new Hub rulings required (per `2026-12-05-17`).
