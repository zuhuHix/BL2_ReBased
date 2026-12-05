## 2026-12-05: Clean-room analysis of remaining `nav_points` and `weapon_material` `NotRead` gaps

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-NAV-POINTS-AND-WEAPON-MATERIAL-GAPS`, branch
`docs/native-nav-points-and-weapon-material-gaps`); no runtime code is edited here, and a separate clean-room
implementer lane codes these contracts from
[NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md](../../verification/NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md) alone.
Every behavioral rule is **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Record clean-room native rules and port-boundary reclassifications closing all 15 remaining `NotRead` stops across
`crates/ow-world/src/world/nav_points.rs` (7 sites) and `crates/ow-inventory/src/equip/weapon_material.rs` (8 sites) on
`origin/main` (`36afe7232`):

1. **`WorldInfo.AllNavigationPoints(BaseClass, out N)` (`nav_points.rs:83`, `110`, `113`, `117`, `120`, `123`, `133`):**
   - **`NONE_BASE` (`83`):** `BaseClass == None` (or `Engine.NavigationPoint`) takes the native unfiltered fast path and
     yields every entry in `WorldInfo.NavigationPointList` in order.
   - **`DELETED` (`123`), `UNPLACED` (`120`), and `UNREACHED` (`133`):** the native iterator walks only
     `WorldInfo.NavigationPointList` -> `nextNavigationPoint` and never checks `Level.Actors`, `bDeleteMe`,
     `bPendingDelete`, or pending-kill (real levels such as `Sanctuary_Dynamic` legitimately place `NavigationPoint`
     subclasses like `WillowAIMoveNode` outside the saved chain per `NATIVE_MAP_LOAD.md` section 5.1). Remove those
     checks and walk only `NavigationPointList`.
   - **`LOOP` (`110`), dangling handle (`113`), and `NOT_A_POINT` (`117`):** `NavigationPointList` and
     `nextNavigationPoint` are statically typed as `NavigationPoint` (`Engine.upk`) and maintained as an acyclic list;
     cycles, dangling handles, and non-`NavigationPoint` entries violate that invariant and become `VmError::Script`
     (data error, write-free before yielding). An unloaded/short node in the list is guarded as **`NotPorted`**.
2. **`WillowWeapon.BuildWeaponMaterial(Weapon, Mesh, WeaponData)` (`weapon_material.rs:79`, `122`, `151`, `167`, `176`,
   `179`, `184`, `217`):**
   - **`NOT_LOADED` (`79`) and `class_not_ready` (`122`, `179`):** native `BuildWeaponMaterial` performs zero lazy
     package or class loads; reclassify residency and class/CDO readiness guards from `NotRead` to **`NotPorted`**.
   - **`NO_WEAPON` (`151`):** `BuildWeaponMaterial` maps only C++ `INVALID_OBJECT` (`-1`) to the transient package, not
     script `None` (`0`); `StaticAllocateObject` logs `"NotPackaged"` and returns null for null `Outer` on any
     non-`Package` class, so `BuildWeaponMaterial` returns `None` with zero writes and zero allocations.
   - **`MESH_MATERIAL` (`167`):** `FallbackMeshComp` is typed as `SkeletalMeshComponent` (`WillowGame.upk`), and all
     concrete `SkeletalMeshComponent` subclasses across all nine cooked packages share `SkeletalMeshComponent.GetMaterial(0)`
     (`Materials[0]`, else `SkeletalMesh.Materials[0]`, else `None`); implement slot-0 fallback cleanly.
   - **`NO_CLASS` (`176`):** `BuildWeaponMaterial` passes `MaterialClass` unchecked to `StaticConstructObject`, which
     immediately dereferences null; return `VmError::Script`.
   - **`outside_family` (`184`):** `WillowInventoryDefinition.MaterialClass` has `MetaClass = Engine.MaterialInstance`,
     whose entire nine-package subtree has 3 classes: abstract `Engine.MaterialInstance` (returns `None` via
     `StaticAllocateObject`'s `"Abstract"` guard in a game session), `Engine.MaterialInstanceConstant`, and
     `Engine.MaterialInstanceTimeVarying`. Reject non-`MaterialInstance` classes as `VmError::Script`, return `None` for
     abstract classes, and support `Constant`, `TimeVarying`, and hypothetical concrete base subclasses.
   - **`VECTOR_SETTER` (`217`):** every `WillowInventoryPartDefinition` subclass shares `ApplyMaterialParameters`, which
     only calls `SetVectorParameterValue` for each `MaterialVectorParameterValues` entry across the 9 non-name part
     slots. Implement full write-free preflight folding and commit of `VectorParameterValues` for both
     `MaterialInstanceConstant` and `MaterialInstanceTimeVarying` (with `StartTime = -1.0`, `bAutoActivate = true`,
     `CycleTime = 1.0`, zero `ExpressionGUID`, empty `ParameterValueCurve`, and `LinearColor` exact float compare), and
     no-op for base `MaterialInstance`.
3. **`ParityMode::Reference`:** both natives remain unbound under `Reference`. Zero `NotRead` stops remain in either
   file.

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python tools/decisions_index.py --check --baseline origin/main --at HEAD`,
  `python -I -S tools/leak_gate.py --range origin/main..HEAD`, `git diff --check`, LF/no-BOM HEAD blob verification,
  `NATIVE_INDEX.md` pipe-count verification, and clean-room prose hygiene checks.
- All behavioral rules remain **UNVERIFIED** in the running game until a live `bl-sdk` session confirms section 5 of
  `NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md`.
