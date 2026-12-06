## 2026-12-05: Close all 10 remaining `NotRead` stops in `ow-attr` `effects.rs` and `add_native.rs` (`ParityMode::Off`)

AI-assisted (Antigravity).

### Context

`crates/ow-attr/src/effects.rs` (5 `NotRead` paths: test-double `TestSteps.value`, `ClipSize` notification test
reference, and unregistered value-resolver refusals in `add_modifier`, `apply_with`, and `remove_effects`) and
`crates/ow-attr/src/add_native.rs` (5 `NotRead` paths: A1/A0/A2 unloaded handle checks, A3 unregistered value
resolver check, and load-free storage-probe refusal via `eval::load_free_refusal`) carried the remaining `NotRead`
stops in attribute-effect application and `AttributeDefinitionBase.AddAttributeModifier`.

Clean-room specification `docs/verification/NATIVE_ATTR_EFFECTS_AND_ADD_NATIVE_GAPS.md` (decision `2026-12-05-95`)
exhaustively swept all 35 `AttributeValueResolver` classes across all three write virtuals (`AddAttributeModifier`,
`RemoveAttributeModifier`, `SetAttributeBaseValue`), disassembled `Engine.AttributeEffect.ApplyAttributeEffects` /
`RemoveAttributeEffects`, and confirmed zero lazy package loads in `AddAttributeModifier`.

### Decision

Close all 10/10 remaining `NotRead` paths across `crates/ow-attr/src/effects.rs` (5/5) and
`crates/ow-attr/src/add_native.rs` (5/5) under `ParityMode::Off` only (`ParityMode::Reference` unchanged, `0`
`native_shadows()`, `storage.rs` and `damage_type.rs` untouched):

1. **Exhaustive 35-class write table (`effects.rs` `check_write_resolver`, `ParityMode::Off`):**
   - Abstract base `Engine.AttributeValueResolver` and all **28** concrete read-only subclasses (16 registered + 12
     unregistered in `value_resolvers/mod.rs`) return `NotWritable` (`false`) for `Add`, `Remove`, and `SetBase`
     (with `check_modifier_chain` answering `Ok(())`).
   - Only the **6** concrete writable subclasses override any write virtual:
     - `Engine.ObjectPropertyAttributeValueResolver` and `GearboxFramework.NounAttributeValueResolver`: wired via
       registered `ValueResolver::storage` / `probe_storage`.
     - `WillowGame.AmmoResourceUpgradeAttributeValueResolver`: `Remove` is an exact permanent-upgrade no-op returning
       `RemoveModifierOutcome::PlainNoOp` (`true`); `Add` and `SetBase` refuse `NotPorted` until controller upgrade
       storage and `ResourcePool.CalculateBaseValues(true)` are wired.
     - `WillowGame.BadassAttributeValueResolver`: `Add` and `Remove` return `NotWritable` (`false`); `SetBase` refuses
       `NotPorted` until the player profile badass-reward rank setter is wired.
     - `WillowGame.CurrencyAttributeValueResolver`: `Remove` returns `NotWritable` (`false`); `Add` and `SetBase`
       refuse `NotPorted` until `WillowPlayerReplicationInfo` currency setters are wired (`ParityMode::Reference`
       keeps its existing `Currency::storage` refusal unchanged).
     - `WillowGame.ShopTimerRateValueResolver`: `SetBase` returns `false`; `Add` and `Remove` refuse `NotPorted` until
       `WillowGameInfo` `'ShopTimerRate'` modifier dispatch is wired.
   - Any non-cooked unregistered class refuses `NotYet { NotPorted }` for writes in `ParityMode::Off` (read-path
     `AttributeSystem::value_resolver` stays unchanged).
2. **Zero lazy loads and residency checks (`add_native.rs`, `eval.rs` `load_free_refusal`):**
   - Reclassify `add_native::unloaded` (A1/A0/A2 + modifier handle residency, checking `is_unloaded || is_failed ||
     short` slotless handles) and `eval::load_free_refusal` (AN5) from `NotYet { NotRead }` to `NotYet { NotPorted }`.
3. **Scalar (`array_dim == 1`), `PropKind`, undefined-stub, and skipped-decode preflight:**
   - Enforce scalar `array_dim == 1` + `PropKind::Array(Object)` on `ValueResolverChain` in both `add_native.rs` and
     `effects::value_chain`, refuse undefined `attr` class stubs and direct or inherited skipped `ValueResolverChain`
     properties (`DefStore::is_skipped_or_inherited`) write-free with `NotYet { NotRead }` in `ParityMode::Off`
     (`ParityMode::Reference` unchanged), and validate scalar `Type` / `Value` declarations on `Core.AttributeModifier`
     before `space.alloc` in `effects::new_modifier` so malformed classes fail write-free.
4. **Test updates (`effects.rs`, `noun_tests.rs`, `add_modifier_tests.rs`, `chain_load_tests.rs`, `link34_tests.rs`, `pools/tests.rs`):**
   - Switch `TestSteps.value` synthetic refusal to `NotPorted`, keep `ClipSize` notification dispatch tested cleanly
     without referencing `Notified::NotRead` (avoiding conflict with `storage.rs`), update `load_free` and A0–A3
     refusal tests (including `ow-world` `pools/tests.rs`) to `NotPorted`, and add exhaustive synthetic tests across
     all 35 classes, scalar/`PropKind` preflight, undefined class stubs, and direct/inherited skipped
     `ValueResolverChain` refusal.

### Verification Status

- **UNVERIFIED in the running game:** Every binary-derived rule above (the 35-class write-virtual table, `AmmoResourceUpgrade`
  permanent-upgrade `Remove` returning `true`, `Currency` / `Badass` / `ShopTimerRate` write masks, and zero lazy loads
  in `AddAttributeModifier`) comes from executable inspection in `NATIVE_ATTR_EFFECTS_AND_ADD_NATIVE_GAPS.md` and has
  not been confirmed in a live bl-sdk session.
- **Automated tests:** Synthetic unit tests in `ow-attr`, `ow-inventory`, and `ow-combat`, plus full workspace build,
  `cargo test --workspace`, `crate_edges_test.py`, `decisions_index.py`, and `leak_gate.py`.
