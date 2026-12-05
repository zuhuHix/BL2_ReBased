AI-assisted (Antigravity / Claude Opus 5.5).

# Decode export `ObjectFlags` and retire `Actor.GetBoundingCylinder` refusal T in `ParityMode::Off`

**Date:** 2026-12-05
**Lane:** `IMPL-GET-BOUNDING-CYLINDER-TEMPLATE` (`fix/rust-get-bounding-cylinder-template`)
**Depends on:** PR `#895` (`docs/native-get-bounding-cylinder-template`, decision `2026-12-05-22`, `docs/verification/NATIVE_IS_TEMPLATE_FLAGS.md`)
**Status:** Implemented (`ParityMode::Off` only; **UNVERIFIED in the running game**)

## Sensitive file notice (`AGENTS.md`)

This change modifies **`crates/ow-package/src/tables.rs`** (a sensitive file under `AGENTS.md`):

- **What changed:** `read_exports` replaces `r.skip(8)?` with `r.take(8)?` (identical 8-byte `require(8)` bounds check; zero loosened bounds checks) and decodes the 8 export flag bytes as a little-endian `u64` into `ObjectEntry.object_flags` (`0` for imports). Adds constants `RF_CLASS_DEFAULT_OBJECT` (`1 << 9`, `0x200`), `RF_ARCHETYPE_OBJECT` (`1 << 10`, `0x400`), `RF_TEMPLATE_MASK` (`0x600`), and bounds-checked helper `export_outer_template(exports, index)` (capped by `MAX_OUTER_DEPTH` with cycle and import-outer guards).
- **Why:** To carry serialized export template bits without lazy loading so `Actor.GetBoundingCylinder` (`Pawn` / `Actor` default paths) can decide template vs live for `Origin::Export` and `Origin::Resource` objects in `ParityMode::Off`, retiring refusal **T** (`Actor.GetBoundingCylinder: whether the actor is a template`) on placed actors and unblocking vertical-slice links 3 and 5 (`kill_enemy` -> `loot_drop_on_kill`).
- **Verified vs `UNVERIFIED`:**
  - Verified structurally: `cargo test --workspace`, `python tests/crate_edges_test.py`, and `tools/verify_packages.py --reader` pass with zero regressions and unchanged package counts/class bodies; analyst structural oracles in `NATIVE_IS_TEMPLATE_FLAGS.md` matched `Default__*` 3,339/3,339 across all 9 code packages (102,676 exports) and separated placed level actors from archetypes in Sanctuary/Glacial/SouthernShelf dynamic packages.
  - **`UNVERIFIED` in the running game:** the bit positions (`0x200` / `0x400`), export-to-object load transfer, and `Pawn.GetBoundingCylinder` live-vs-archetype branching remain `UNVERIFIED` until confirmed by the `bl-sdk` checklist in `NATIVE_IS_TEMPLATE_FLAGS.md` §6.

## Summary of runtime changes

1. **`crates/ow-package/src/tables.rs`:** decodes `ObjectEntry.object_flags: u64` as little-endian `u64` in `read_exports` (`0` for imports) and exposes `RF_CLASS_DEFAULT_OBJECT`, `RF_ARCHETYPE_OBJECT`, `RF_TEMPLATE_MASK`, and `export_outer_template`.
2. **`crates/ow-object/src/heap.rs`, `cdo.rs`, `decode.rs` & `crates/ow-defs/src/store.rs`:** records `object_flags: Option<u64>` and `package_outer_template: Option<bool>` on `Object` whenever an `Origin::Export` or `Origin::Resource` object is created from a package export table entry (`None` for imports, runtime objects, class defaults, and synthetic stand-ins without export flags). Recording `package_outer_template` ensures unloaded `Origin::Resource` outers (such as `TheWorld.PersistentLevel` on placed actors, or an unloaded intermediate subobject under an archetype) resolve their package outer chain without triggering any lazy load.
3. **`crates/ow-world/src/world/bounding_cylinder.rs`:** updates `template()` (`ParityMode::Off` only; read-only, load-free, write-free) to check `(flags & RF_TEMPLATE_MASK) != 0` on `Origin::Export` / `Origin::Resource` objects (and `package_outer_template` when `obj.outer` is `None`), keeping refusal **T** (`NotYet { NotRead }`) whenever flags or an unmaterialized package outer chain are unknown and no template ancestor wins first.
4. **`ParityMode::Reference`:** unchanged (`Actor.GetBoundingCylinder` remains unbound in Reference).

## Verification

- Synthetic unit tests in `crates/ow-package/src/tables.rs` and `crates/ow-world/src/world/bounding_cylinder_tests.rs` cover `ObjectFlags` LE `u64` round-trip, `export_outer_template` ancestor/import/cycle cases, direct CDO/archetype/placed exports, multi-hop unloaded outer chains, unknown-child-under-template-ancestor precedence, end-to-end `Pawn.GetBoundingCylinder` on placed vs archetype exports, and `ParityMode::Reference` invariance.
- **UNVERIFIED in the running game:** no live `bl-sdk` session was run.
