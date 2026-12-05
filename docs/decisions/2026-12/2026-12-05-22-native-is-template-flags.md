## 2026-12-05: Native rules for UObject::IsTemplate and export ObjectFlags

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-GET-BOUNDING-CYLINDER-TEMPLATE` (docs only, clean room,
unblocking vertical-slice links 3 and 5 refusal **T** in `crates/ow-world/src/world/bounding_cylinder.rs`).

## Context

`crates/ow-world/src/world/bounding_cylinder.rs` (`template()`) refuses any `Origin::Export` or `Origin::Resource`
actor (or actor with such an `Outer`) with refusal **T** (`Actor.GetBoundingCylinder: whether the actor is a template`)
because `crates/ow-package/src/tables.rs` currently skips the 8 `ObjectFlags` bytes in `read_exports`. During vertical
slice link 3 (`kill_enemy`), `Actor.GetBoundingCylinder` reached refusal **T** on an export-backed actor.

## Decision

Record the native `ObjectFlags` template bit positions, `UObject::IsTemplate` outer-chain rule, `ULinkerLoad::CreateExport`
flag preservation, and cooked-package structural oracles in
[NATIVE_IS_TEMPLATE_FLAGS.md](../../verification/NATIVE_IS_TEMPLATE_FLAGS.md) for a follow-up clean-room implementation
lane:

- **`RF_ClassDefaultObject`** is bit 9 (`1 << 9`, `0x200`) and **`RF_ArchetypeObject`** is bit 10 (`1 << 10`, `0x400`)
  of the 64-bit little-endian `ObjectFlags` word; `Pawn.GetBoundingCylinder` queries `UObject::IsTemplate` with their
  union (`0x600`).
- `UObject::IsTemplate(TemplateTypes)` holds if and only if either `TemplateTypes` has all 64 bits set, or at least one
  object in the receiver and its `Outer` ancestor chain (up to `None`) has a non-zero bitwise intersection between its
  64-bit `ObjectFlags` and `TemplateTypes`.
- `ULinkerLoad::CreateExport` preserves bits 9 and 10 directly from the export table's 8-byte little-endian
  `ObjectFlags` into the constructed object's in-memory `ObjectFlags`.
- In `ParityMode::Off`, `ow-package` decodes the 8 export flag bytes as `u64`, `ow-object` / `ow-store` records them on
  export/resource handles at creation, and `bounding_cylinder::template` evaluates `(flags & 0x600) != 0` along the
  `Outer` chain read-only (keeping refusal **T** only for export/resource handles whose `object_flags` were not
  recorded). `ParityMode::Reference` is unchanged.
- No Hub rulings are required.

## Verification status

- **UNVERIFIED in the running game:** all native rules come from read-only Ghidra analysis of `Borderlands2.exe` under
  `tools/ue_lock.ps1` plus structural oracles across all nine cooked code packages (102,676 exports; 3,339/3,339 exact
  bit-9 match with `Default__*`; 574/574 local archetype targets in `Engine.upk` and `WillowGame.upk` carrying bit 9 or
  10 on their `Outer` chain) and cooked map/dynamic packages (`Sanctuary_P.upk` 0/6,319 `PersistentLevel` exports with
  bit 9 or 10; `Sanctuary_Dynamic.upk` 19/19 `WillowAIPawn` archetypes with bit 10 set and 10/10 placed `WillowAIPawn`
  instances with both bits clear).
- Docs-only lane: no runtime code was edited and no Rust or C++ test suites were run; verified with
  `tools/leak_gate.py --range origin/main..HEAD` and `git diff --check origin/main..HEAD`.
