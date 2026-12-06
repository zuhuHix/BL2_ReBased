## 2026-12-05: Clean-room analysis of remaining `ow-attr` evaluator (`eval.rs`) `NotRead` gaps

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-ATTR-EVAL-GAPS`, branch
`docs/native-attr-eval-gaps`); no runtime code is edited here, and a separate clean-room implementer lane codes these
contracts from [NATIVE_ATTR_EVAL_GAPS.md](../../verification/NATIVE_ATTR_EVAL_GAPS.md) alone. Every behavioral rule is
**UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Record clean-room behavioral contracts analyzing all 13 listed `NotRead` stops in `crates/ow-attr/src/eval.rs` (docs-only; runtime refusals remain on `main` awaiting an implementer PR):

1. **`None` entries in `ValueResolverChain` on reads (`eval.rs:684`, `713`, `891`, `1350`):**
   - Every native read walk (`GetValue`, `GetBaseValue`, `GetValueFromContext`, `GetBaseValueFromContext`, `GetValues`,
     `GetBaseValues`) skips null entries in `ValueResolverChain`, leaving the running value unchanged and continuing to
     the next entry (a chain of only null entries returns `0.0`).
   - Skip `None` entries in `fold_chain`, `preflight_read`, `preflight_read_resident`, and `check_definition` when
     `set` is false (both preflight and `walk_set_base_value` preload walks so they remain in exact lockstep; keep the
     early break when `set` is true to match `effects.rs::set_base_in`).
2. **`Engine.AttributeDefinitionMultiContext` and `AttributeMultiContextResolver` (`eval.rs:652`, `673`, `701`, `778`,
   `1333`):**
   - Across all nine cooked script packages, `Engine.AttributeDefinitionMultiContext` extends
     `Engine.AttributeDefinitionBase` directly (not `Engine.AttributeDefinition`), has zero subclasses, and declares
     `MultiContextResolver`. `Engine.AttributeMultiContextResolver` has only two classes in the entire game: base
     `Engine.AttributeMultiContextResolver` (no-op, appends zero contexts) and
     `Engine.WeaponAttributeMultiContextResolver`.
   - `AttributeDefinitionMultiContext.ResolveContexts`: if `MultiContextResolver` is absent, returns an empty list
     without running `ContextResolverChain`; otherwise runs `ContextResolverChain` first and passes the result to
     `MultiContextResolver`. `WeaponAttributeMultiContextResolver` resolves a `Controller` via base `Controller.Pawn`
     (not `MyWillowPawn`) or uses a `Pawn` directly; if `Pawn.Weapon` is set, appends `Weapon` and then (only when
     `Weapon` is set) appends `Pawn.OffHandWeapon` if set; otherwise returns empty.
   - Support `AttributeDefinitionMultiContext` in `resolve_contexts` and `check_definition` when `set` is true
     (visiting and validating `MultiContextResolver`).
   - Passing an `AttributeDefinitionMultiContext` to single-value read entry points (`preflight_read`,
     `preflight_read_resident`, `value_context`, `check_definition` with `set` false) returns `AttrError::BadData`
     because `AttributeDefinitionMultiContext` does not inherit from `AttributeDefinition` and exposes multi-value
     `GetValues` / `GetBaseValues` instead.
3. **Residency, `load_free`, and slotless stand-in reclassifications (`eval.rs:211`, `280`, `739`, `1231`):**
   - Reclassify `load_free_refusal`, `slotless_refusal` (with a store), `resident`, and `refuse_unloaded`
     (`PREFLIGHT_UNLOADED`) from `NotRead` to `NotPorted`, because native attribute evaluation walks resident objects
     with zero lazy loads. Once implemented, zero `NotRead` stops remain in `eval.rs`; `ParityMode::Reference` remains
     unchanged.

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python tools/decisions_index.py --check --baseline origin/main --at HEAD`,
  `python -I -S tools/leak_gate.py --range origin/main..HEAD`, and `git diff --check origin/main...HEAD`.
- Every behavioral rule remains **UNVERIFIED** until confirmed in the running game via `bl-sdk`.
