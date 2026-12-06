## 2026-12-05: Close all 8 remaining NotRead stops in weapon_material.rs in ParityMode::Off

AI-assisted (Antigravity). Clean-room implementation lane (`IMPL-WEAPON-MATERIAL-GAPS`, branch
`fix/rust-weapon-material-gaps`, implementing the `weapon_material.rs` half of
`docs/verification/NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md` from PR `#943` / decision `2026-12-05-70` without
reading `local/analysis/`, Ghidra, or disassembly output). Every behavioral rule implemented here remains
**UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Close all 8 remaining behavioral/residency `Missing::NotRead` stops in
`crates/ow-inventory/src/equip/weapon_material.rs` in `ParityMode::Off`, keeping **`ParityMode::Reference` unchanged**
and zero new native shadows, while guarding direct/inherited skipped decode properties
(`DefStore::is_skipped_or_inherited`) and undefined mesh-class stubs write-free with `NotYet { NotRead }`:

1. **Residency and class/CDO readiness guards (`NOT_LOADED`, `class_not_ready` x2):**
   - Reclassify `resident` (checking `is_unloaded || is_failed || short`) and `ready` (class layout, class code,
     `Engine.MaterialInstance` readiness, and CDO residency) from `NotRead` to `NotPorted`.
2. **`FallbackMeshComp` slot-0 material lookup (`MESH_MATERIAL`):**
   - When `MaterialPartDefinition.Material` is `None` and `Mesh` is present, validate `Mesh`'s class is defined and
     derives from `Engine.SkeletalMeshComponent` before checking residency (undefined stub -> `NotRead`, non-skeletal
     `Engine.MeshComponent` -> `NotPorted`, non-`MeshComponent` -> `VmError::Script`), then resolve `Materials[0]` else
     resident `SkeletalMesh.Materials[0]` else `None` (matching `SkeletalMeshComponent.GetMaterial(0)` without touching
     `SkeletalMesh` when `Materials[0]` is set).
3. **`MaterialClass` family, abstract classes, and `Weapon == None` (`NO_CLASS`, `outside_family`, `NO_WEAPON`):**
   - `MaterialClass == None` and classes not deriving from `Engine.MaterialInstance` return `VmError::Script`.
   - `Engine.MaterialInstance` itself or any class carrying `CLASS_Abstract` (bit 0 of `ClassBody.class_flags`; fitted,
     **UNVERIFIED**) returns `None` write-free (matching `StaticAllocateObject`'s `"Abstract"` null return).
   - `Weapon == None` returns `None` write-free (matching `StaticAllocateObject`'s `"NotPackaged"` null return).
   - Classify concrete `MaterialInstance` subclasses from their loaded super chain (`Constant` / `TimeVarying` / `Base`)
     without loading cold classes; skip redundant `Parent` writes on `Constant`/`TimeVarying` when CDO `Parent` already
     matches, and always write `Parent` on `Base`.
4. **Part `MaterialVectorParameterValues` (`VECTOR_SETTER`):**
   - Walk all 9 non-name part slots in `WEAPON_PART_FIELDS` order (ignoring `PrefixPartDefinition` and
     `TitlePartDefinition`), validating scalar `array_dim == 1` and `LinearColor { R, G, B, A }` fields.
   - Fold collected vector parameters write-free over the resident CDO's `VectorParameterValues` array:
     - `MaterialInstanceConstant`: update matching `ParameterName` RGBA via exact `f32` compare or append with zeroed
       `ExpressionGUID`.
     - `MaterialInstanceTimeVarying`: update matching `ParameterName` RGBA preserving existing timing fields, or append
       `VectorParameterValueOverTime` with `StartTime = -1.0`, `bAutoActivate = true`, `CycleTime = 1.0`, and zeroed
       remaining fields/curve.
     - Base `MaterialInstance`: exact no-op.
   - Dry-run `heap.check_value` in preflight and wrap any post-mutation commit error with
     `ow_world::pools::after_partial_writes`.

### Verification

- **Automated tests (synthetic fixtures):**
  - `cargo build --workspace -j 8`: exit `0`, 0 warnings.
  - `cargo test --workspace -j 8 --no-fail-fast`: `4,331 passed / 0 failed / 59 ignored` (`ow-inventory` 605/0/0,
    including 13 tests in `weapon_material_tests.rs` covering all closed stops).
  - `python tests/crate_edges_test.py`: 19/19 OK.
  - `python tools/decisions_index.py --check --baseline origin/main`: OK (1 added, 0 edited).
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: 0 errors (local run without private names list;
    desktop gate runs before PR publish).
  - `git diff --check`: clean; `CR=0, BOM=False` on all touched blobs.
- **Visual / runtime / real-game parity:** not run in this lane; every native rule remains **UNVERIFIED** in the
  running game until confirmed with `bl-sdk`.
