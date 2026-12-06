## 2026-12-05: Close all 13 remaining NotRead stops in ow-attr eval.rs (ParityMode::Off)

AI-assisted (Antigravity). Code implementation lane `IMPL-ATTR-EVAL-GAPS`, clean room from
`NATIVE_ATTR_EVAL_GAPS.md` (PR `#935`, decision `2026-12-05-63`) and `NATIVE_ATTRIBUTES.md`. No `local/analysis/`,
Ghidra databases, or disassembly output was read. No dependency, license, or bounds check was added or loosened.
**Every behavioral rule implemented here remains UNVERIFIED in the running game** until confirmed via `bl-sdk`.

### Decision

Close all 13 remaining behavioral/residency `NotRead` stops in `crates/ow-attr/src/eval.rs`, while guarding direct or
inherited skipped decode properties (`DefStore::is_skipped_or_inherited`) on `MultiContextResolver`, `Controller.Pawn`,
`Pawn.Weapon`, and `Pawn.OffHandWeapon` write-free with `NotYet { NotRead }` in `ParityMode::Off`, rejecting undefined
class stubs in multi-context class-chain walks as `NotPorted`, and preserving `ParityMode::Reference` invariance
(`load_entry` stays Off-only, `fold_chain` keeps the `DesignerAttributeDefinition` `BaseValue` stand-in under
`Reference`, `tracked` stays Off-only, and existing `Reference` evaluations are unchanged) and `0 native_shadows()`:

1. **`None` entries in `ValueResolverChain` on reads (4 sites retired: `preflight_read`, `preflight_read_resident`, `fold_chain`, `check_definition`):**
   - `fold_chain`, `preflight_read`, and `preflight_read_resident` skip `None` entries in `ValueResolverChain`
     without altering the running value (`0.0` for an empty or all-`None` chain).
   - `check_definition` skips `None` entries whenever `set` is `false` in both `preflight_set_base_value`
     (`checks == true`) and `walk_set_base_value` (`checks == false`), keeping preload and preflight visits in exact
     lockstep, while preserving the early `break` on `None` when `set` is `true` to match `effects.rs::set_base_in`.
2. **`Engine.AttributeDefinitionMultiContext` and `AttributeMultiContextResolver` (5 sites retired: `resolve_contexts`, `preflight_read`, `preflight_read_resident`, `value_context`, `check_definition`):**
   - `resolve_contexts` on `AttributeDefinitionMultiContext` validates scalar object property `MultiContextResolver`
     (`PropKind::Object`, `array_dim == 1`, else `BadData`); if absent, returns `[]` without running
     `ContextResolverChain`. If present, loads it via Off-only `load_entry`, classifies it via a complete class-chain
     walk (capped at 256 steps; non-`AttributeMultiContextResolver` reaching `Core.Object` is `BadData`; missing
     layout, incomplete chain short of `Core.Object`, or >256 steps is `NotPorted`), runs `resolve_context`, and
     dispatches:
     - base `Engine.AttributeMultiContextResolver` (or non-weapon subclass): returns `[]`;
     - `Engine.WeaponAttributeMultiContextResolver` (or subclass): classifies the intermediate context by complete
       class-chain walk (capped at 256 steps) without loading; for `Engine.Controller` checks residency without
       loading and reads base `Engine.Controller.Pawn` (not `MyWillowPawn`); for `Engine.Pawn` uses it directly; for
       other classes returns `[]` without checking residency; checks `pawn` residency without loading, reads scalar
       object `Pawn.Weapon`, and only when set appends `Weapon` and conditionally reads/appends `Pawn.OffHandWeapon`.
   - `resolve_contexts` runs inside `tracked` in `ParityMode::Off` so any `NotYet` after a committed load/write is
     prefixed via `after_partial_writes`.
   - `check_definition` supports `AttributeDefinitionMultiContext` when `set` is `true` (visiting/checking
     `MultiContextResolver`, skipping `ContextResolverChain` when absent, and walking `ValueResolverChain`), and
     rejects it with `BadData` when `set` is `false` (and `walk_set_base_value` returns early after visiting `attr`).
   - Single-value read APIs (`preflight_read`, `preflight_read_resident`, `value_context`, and `check_definition`
     with `set == false`) reject `AttributeDefinitionMultiContext` with `AttrError::BadData`.
3. **Residency / `load_free` / slotless stand-in reclassifications (4 sites reclassified `NotRead` -> `NotPorted`):**
   - `load_free_refusal`, `slotless_refusal` (with a store; `LayerAbsent("ow-defs")` unchanged without a store),
     `resident`, and `refuse_unloaded` (`PREFLIGHT_UNLOADED`) return `Missing::NotPorted` with zero loads and zero
     writes.

### Verification

- Synthetic tests only (`AGENTS.md` rule 9): added `crates/ow-attr/src/eval_gaps_tests.rs` and updated affected
  `NotRead` assertions in `ow-attr`, `ow-combat`, `ow-inventory`, and `ow-world` test suites.
- Verified with `cargo build --workspace -j 8` (0 warnings in touched crates), `cargo test --workspace -j 8
  --no-fail-fast`, `python tests/crate_edges_test.py`, `python tools/decisions_index.py --check --baseline
  origin/main`, `python -I -S tools/leak_gate.py --range origin/main..HEAD`, and `git diff --check
  origin/main...HEAD`.
- Visual validation: N/A (evaluator logic only). Real-game validation: not run (**UNVERIFIED**).
