## 2026-12-05: Close all 6 remaining NotRead stops in ow-inventory material_instances

AI-assisted (Antigravity). Lane `IMPL-MATERIAL-INSTANCES-GAPS` (branch `fix/rust-material-instances-gaps`,
clean room: implemented solely from `docs/verification/NATIVE_INVENTORY_GLOBALS_AND_MATERIAL_INSTANCES_GAPS.md`
section 3, decision `2026-12-05-83`, without reading `local/analysis/`, Ghidra databases, or disassembly output).
Every native rule below remains **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Close all **6 / 6** previously-tracked `NotRead` stops (`M1`–`M6`) in
`crates/ow-inventory/src/equip/material_instances.rs` in `ParityMode::Off` while adding
`DefStore::is_skipped_or_inherited` `NotRead` guards on every semantic property read and checking class-family dispatch
before receiver residency (`ParityMode::Reference` unchanged, `0` `native_shadows()`, and
`crates/ow-inventory/src/globals.rs` untouched):

1. **`MeshComponent.GetMaterial(int ElementIndex)` (`M2`, exhaustive 4-family dispatch across all 20 cooked classes):**
   - **`SkeletalMeshComponent` family (8 classes, inheriting `Engine.SkeletalMeshComponent`):** checks scalar
     `Materials` and `SkeletalMesh` declarations; returns `None` for negative indices, own `Materials[ElementIndex]`
     when non-`None`, else resident `SkeletalMesh.Materials[ElementIndex]` when non-`None`, else `None`.
   - **`StaticMeshComponent` family (7 classes, inheriting `Engine.StaticMeshComponent`):** checks scalar `Materials`
     and `StaticMesh` declarations; returns own `Materials[ElementIndex]` for non-negative indices when non-`None`;
     returns `None` when `StaticMesh` is `None`; otherwise requires resident `StaticMesh` and stops with `NotPorted`
     at the native LOD 0 `Elements` material table decoding boundary (`STATIC_MESH_LOD_MATERIALS`).
   - **`ApexComponentBase` family (4 classes, inheriting `Engine.ApexComponentBase`):** checks scalar `Materials` and
     `Asset` declarations; stops with `NotPorted` on negative indices (`NEGATIVE_INDEX_ASSERT`, native signed bounds
     assertion); returns own `Materials[ElementIndex]` when non-`None`; returns `None` when `Asset` is `None`;
     otherwise requires resident `Asset` and stops with `NotPorted` (`APEX_ASSET_MATERIALS`).
   - **Base `Engine.MeshComponent` (1 class):** checks scalar `Materials`; stops with `NotPorted` on negative indices
     (`NEGATIVE_INDEX_ASSERT`); returns `Materials[ElementIndex]` when in bounds and non-`None`, else `None`.
   - Any script subclass inherits its nearest native ancestor's family; any unlisted native class stops with
     `NotPorted` (`get_material_for`).
2. **`MaterialInstance.SetParent(MaterialInterface NewParent)` (`M3`, exhaustive 3-class dispatch):**
   - `Engine.MaterialInstance`: unconditionally writes `this.Parent = NewParent` (even when equal).
   - `Engine.MaterialInstanceConstant` and `Engine.MaterialInstanceTimeVarying`: writes `this.Parent = NewParent`
     only when it differs.
   - Binds `MaterialInstanceTimeVarying.SetParent(object)` (`MITV_SET_PARENT`) alongside `SET_PARENT` and
     `MIC_SET_PARENT` in `ParityMode::Off` (keep-existing); unlisted native classes stop with `NotPorted`
     (`set_parent_for`).
3. **`MaterialInstance.SetVectorParameterValue(name ParameterName, LinearColor Value)` (`M4`, exhaustive 3-class dispatch):**
   - `Engine.MaterialInstance`: exact no-op (zero property reads, zero writes).
   - `Engine.MaterialInstanceConstant`: existing `VectorParameterValues` linear scan/upsert by exact `ParameterName`
     and IEEE float inequality (`!=`), hardened to enforce scalar (`array_dim == 1`) property/struct-field checks.
   - `Engine.MaterialInstanceTimeVarying`: linear scan/upsert of `VectorParameterValues`
     (`VectorParameterValueOverTime` inheriting `ParameterValueOverTime`), initializing newly appended entries with
     zero `ExpressionGUID`, `StartTime = -1.0`, `ParameterName`, `bLoop = false`, `bAutoActivate = true`,
     `CycleTime = 1.0`, `bNormalizeTime = false`, `OffsetTime = 0.0`, `bOffsetFromEnd = false`, exact
     `ParameterValue`, and empty `ParameterValueCurve` (`Points = []`, `InterpMethod = 0`), and updating matching
     entries' `ParameterValue` only when any channel differs by IEEE `!=`.
   - Binds `MaterialInstanceTimeVarying.SetVectorParameterValue(name,linearcolor)` (`MITV_SET_VECTOR_PARAMETER_VALUE`)
     alongside `SET_VECTOR_PARAMETER_VALUE` and `MIC_SET_VECTOR_PARAMETER_VALUE` in `ParityMode::Off` (keep-existing);
     unlisted native classes stop with `NotPorted` (`set_vector_for`).
4. **Host boundary reclassifications (`M1`, `M5`, `M6`) and Pre-Sol hardening:**
   - Reclassified host residency (`resident`, now checking `is_unloaded || is_failed || slotless/no-layout`),
     unready `Engine.MaterialInstanceConstant` class/default (`M5`), and synthetic non-native
     `Engine.MaterialInstanceConstant` stand-in (`M6`) from `NotRead` to `NotPorted`.
   - Enforced `array_dim == 1` and scalar `PropKind` validation on every accessed class property and struct field,
     write-free preflight before any mutation, and `after_partial_writes` on `GetInstancedMaterialInstanceConstant`.

### Verification

- **Automated tests (synthetic fixtures only):**
  - `cargo build --workspace -j 8`: pass (`0` warnings in touched crates).
  - `cargo test --workspace -j 8 --no-fail-fast`: **4,334 passed, 0 failed, 59 ignored** (including `19/19` in
    `ow-inventory::equip::material_instances::tests`).
  - `python tests/crate_edges_test.py`: **19/19 OK**.
  - `python tools/decisions_index.py --check --baseline origin/main`: OK.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: 0 errors (local worktree has no private names list).
  - `git diff --check`: clean; `CR = 0`, `BOM = False` across all touched files.
- **Visual / real-game validation:** none run (all rules remain **UNVERIFIED** in the running game).
