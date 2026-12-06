## 2026-12-05: Native rules closing all 14 remaining NotRead stops in ow-vm interp/eval.rs

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-VM-INTERP-EVAL-GAPS`, branch
`docs/native-vm-interp-eval-gaps`); no runtime code is edited here, and a separate clean-room lane implements these
contracts from [NATIVE_VM_INTERP_EVAL_GAPS.md](../../verification/NATIVE_VM_INTERP_EVAL_GAPS.md). Every native rule is
**UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Record clean-room native rules and host-boundary classifications closing all **14** remaining runtime `NotRead` stops
in `crates/ow-vm/src/interp/eval.rs` (**0 `NotRead` remaining**):

1. **`GotoLabel` in a non-state function (`eval.rs:596`):**
   - The `GotoLabel` bytecode opcode evaluates the label expression, calls `Core.Object.GotoLabel(Label)` on the
     receiver (which acts exclusively on the receiver's `StateFrame`, returning false with no mutation when absent,
     updating the state cursor on match, or clearing it on miss), logs a diagnostic on miss, and leaves the calling
     function's code cursor untouched.
   - Off mode implements this directly (evaluate label, update `f.this`'s active state frame if present, advance the
     function to the next statement).
2. **`NEW_TEMPLATE_OTHER_CLASS` (`eval.rs:1274`):**
   - None of the `new` expression opcode, object construction, object allocation, or property initialization performs a
     runtime class check on the template in the shipping build. Property initialization copies the template's property
     buffer up to the template class's property size, resets transient properties from the new class's default object,
     and deep-copies constructed properties within the template's property size.
   - Off mode implements strict superclass templates directly (zero-initialized base, copy template-class and ancestor
     properties from the template, reset transient properties from the new class default object, set `ObjectArchetype`
     to the template) and refuses incompatible strict-subclass or unrelated-class templates with **`NotPorted`** (the
     shipping build has no guard and would overflow or corrupt native memory).
3. **`NEW_CONFIG` (`eval.rs:1306`):**
   - On `CLASS_PerObjectConfig` (bit 10) classes (when not loading from a package, not UCC, and not a CDO/archetype),
     object construction runs configuration loading (immediate no-op unless `CLASS_Config` bit 2 is set and at least
     one `CPF_Config` property exists) and localization loading (immediate no-op unless `CLASS_Localized` bit 5 is
     set).
   - Off mode treats bit 10 without active config/localization flags as a no-op and refuses active `.ini` / `.int`
     reads with **`NotPorted`** (external configuration/localization file layer absent).
4. **`NEW_COMPONENT_INSTANCING` (`eval.rs:1350`):**
   - Full component-template instancing, per-property-kind handlers (plain `ObjectProperty` is a no-op;
     `ComponentProperty`, `ArrayProperty`, and `StructProperty` all skip `CPF_Native` bit 12), and the subobject
     instancing lookup are read: external components not owned by the template's outer hierarchy are left untouched as
     shared references; `DistributionFloat` / `DistributionVector` subobjects are cleared to `None` in non-editor
     runtime; owned subobjects are instanced recursively with a per-`new` source-to-destination deduplication map and
     mapped `Outer`.
   - Off mode implements this pass (or stops with **`NotPorted`** for unported native component constructors, custom
     client/server load-eligibility overrides, or staged recursive allocation).
5. **Engine-native stand-in class boundaries (`eval.rs:133`, `894`, `1559`, `1587` — 4 sites):**
   - In the executable, every class object has a real superclass link at startup; stand-in classes exist only in the
     host when no overlay/native pack supplies the native hierarchy (decision `2026-11-15-08`). Reclassify from
     `NotRead` to **`NotPorted`**.
6. **Host residency / decode-failure boundaries in `eval_new` (`eval.rs:1200`, `1206`, `1268`, `1271`, `1296`, `1347` —
   6 sites):**
   - The `new` opcode, object construction, object allocation, and component-template instancing operate exclusively on
     resident objects and classes and never lazy-load packages or decode class bodies on demand. Reclassify all six
     sites from `NotRead` to **`NotPorted`**.

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python tools/decisions_index.py --check --baseline origin/main --at HEAD`,
  `python -I -S tools/leak_gate.py --range origin/main..HEAD`, and `git diff --check origin/main...HEAD`.
- All native rules remain **UNVERIFIED** until confirmed in the running game via `bl-sdk`.
