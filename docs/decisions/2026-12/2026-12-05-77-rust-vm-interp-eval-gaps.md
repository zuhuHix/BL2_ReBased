## 2026-12-05: Close all 14 remaining runtime NotRead stops in ow-vm interp/eval.rs in ParityMode::Off

AI-assisted (Antigravity). Clean-room implementation lane (`IMPL-VM-INTERP-EVAL-GAPS`, branch
`fix/rust-vm-interp-eval-gaps`, implementing `docs/verification/NATIVE_VM_INTERP_EVAL_GAPS.md` from PR `#948` /
decision `2026-12-05-76` without reading `local/analysis/`, Ghidra, or disassembly output). Every behavioral rule
implemented here remains **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Close all 14 prior runtime `Missing::NotRead` stops in `crates/ow-vm/src/interp/eval.rs` in `ParityMode::Off`,
leaving **`ParityMode::Reference` unchanged** and zero new native shadows (while adding a typed `NotRead`
decode-skip guard via `DefStore::is_skipped_or_inherited` when a template or CDO property was skipped on decode):

1. **`GotoLabel` outside state code (`eval.rs:596`, §2):**
   - Evaluate the label argument expression, delegate receiver `StateFrame` updates to
     `ow_vm::states::goto_label_in_function` (no-op + diagnostic log when no active `StateFrame`; clears pending
     latent action and repositions cursor on match or clears cursor on miss), and advance the calling function to
     `pc + 1`. `ParityMode::Reference` retains its step-over unchanged.
2. **`new` with a template of another class (`eval.rs:1274`, `NEW_TEMPLATE_OTHER_CLASS`, §3):**
   - Implement strict-superclass templates (`new_class` derives from `template_class`): start from `new_class`'s zero
     slots, copy all slots declared on `template_class` (and its superclasses) from the template, reset all transient
     (`PropertyDecl::TRANSIENT`) and duplicate-transient (`CPF_DuplicateTransient`, bit 37) properties of `new_class`
     from `new_class`'s CDO, leave derived non-transient fields zeroed, and set scalar `ObjectArchetype` to the
     template.
   - Strict-subclass and unrelated templates refuse with `NotPorted`.
3. **`new` on `CLASS_PerObjectConfig` (`eval.rs:1306`, `NEW_CONFIG`, §4):**
   - Treat `CLASS_PerObjectConfig` (bit 10) as a pure no-op unless either (`CLASS_Config` bit 2 is set AND the class
     declares at least one `CPF_Config` property) or `CLASS_Localized` (bit 5) is set; refuse those external
     configuration/localization store paths with `NotPorted`.
4. **`new` component instancing (`eval.rs:1350`, `NEW_COMPONENT_INSTANCING`, §5):**
   - Implement the component instancing graph pass over `CLASS_HasComponents` (bit 23) with write-free preflight and
     partial-write-marked commit: skip `CPF_Native` (bit 12) properties and plain non-component `ObjectProperty`
     fields, preserve external non-owned component references unchanged, strip owned `DistributionFloat` /
     `DistributionVector` components to `None` (refusing undefined class stubs with `NotPorted`), and recursively
     instance owned subobjects with per-`new` deduplication and `Outer` / `ObjectArchetype` mapping (bounded by depth
     guard -> `NotPorted`). Refuse write-free with typed `NotRead` via `DefStore::is_skipped_or_inherited` when any
     copied template or CDO property was skipped during package decode.
5. **Stand-in classes (4 sites, §6) and residency / decode-failure boundaries (6 sites, §7):**
   - Reclassify `check_alias_write`, `store_property`, `is_child`, and `is_a_named` (`through_native` stand-in class
     boundaries) and all 6 `eval_new` residency / decode-failure guards (`NEW_INSTANCING`, `NEW_DEFAULT_NOT_BUILT` x2,
     `NEW_TEMPLATE_NOT_LOADED`, `NEW_CLASSIFY_NOT_LOADED` x2) from `NotRead` to `NotPorted`.

### Verification

- **Automated tests (synthetic fixtures):**
  - `cargo build --workspace -j 8`: exit `0`, 0 warnings.
  - `cargo test --workspace -j 8 --no-fail-fast`: `4,333 passed / 0 failed / 59 ignored` (`ow-vm` 247/0/1, including
    new tests for strict superclass templates, component instancing graph owned instancing/dedup/distribution-stripping/
    `CPF_Native`/external preservation, `CLASS_PerObjectConfig` no-op vs `NotPorted`, `goto_label_in_function`, and
    direct/inherited decode-skip and undefined-subobject-class write-free refusals;
    updated stand-in `NotPorted` assertions in `ow-vm`, `ow-world`, and `ow-combat`).
  - `python tests/crate_edges_test.py`: 19/19 OK.
  - `python tools/decisions_index.py --check --baseline origin/main`: OK (1 added, 0 edited).
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: 0 errors (local run without private names list;
    desktop gate runs before PR publish).
  - `git diff --check`: clean; `CR=0, BOM=False` on all touched blobs.
- **Visual / runtime / real-game parity:** not run in this lane; every native rule remains **UNVERIFIED** in the
  running game until confirmed with `bl-sdk`.
