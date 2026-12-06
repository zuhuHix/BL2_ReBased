## 2026-12-05: Close all 8 remaining `NotRead` stops in `ow-inventory` `gestalt.rs` (`ParityMode::Off`)

AI-assisted (Antigravity).

### Context

`crates/ow-inventory/src/gestalt.rs` (with its data-layer helper `crates/ow-inventory/src/gestalt_data.rs`) implements
`WillowWeapon.BuildCompositeMesh` and `SkeletalMeshComponent.InitGestaltMeshDataFromOther` in `ParityMode::Off`.
Previously, 8 `NotRead` paths remained across unloaded handles, slotless stand-ins, and undecoded store slots (`GM1`–`GM8`).

Clean-room specification `docs/verification/NATIVE_GESTALT_AND_ACTOR_TAKE_GAPS.md` section 2 (decision `2026-12-05-89`)
confirmed from binary analysis that:
- `WillowWeapon.BuildCompositeMesh` performs zero lazy `LoadObject` calls and reads in-memory object pointers directly.
- `SkeletalMeshComponent.InitGestaltMeshDataFromOther` performs zero lazy loads or decodes, and self-copy
  (`this == ComponentToCopyFrom`) is an exact no-op (dynamic array copy helpers short-circuit on self-assignment; scalar
  fields and bounds overwrite themselves identically).

### Decision

Close all 8 remaining `NotRead` paths in `crates/ow-inventory/src/gestalt.rs` (and the delegated `held_whole` /
`arrays_decoded` checks in `crates/ow-inventory/src/gestalt_data.rs`) under `ParityMode::Off` only
(`ParityMode::Reference` unchanged, `0` `native_shadows()`):

1. **GM1–GM3, GM5–GM7 (`resident`):** Reclassify unloaded (and failed-to-load, via `vm.defs.is_failed`) handles for
   `WeaponTypeDefinition`, `GestaltMesh`, walked weapon parts, `BuildCompositeMesh`'s component, and
   `InitGestaltMeshDataFromOther`'s receiver and `ComponentToCopyFrom` argument from `NotYet { NotRead }` to
   `NotYet { NotPorted }` (host definition/component residency boundary).
2. **GM4 (`resident_definition`):** Reclassify slotless stand-in definitions (`STAND_IN`) from `NotRead` to
   `NotPorted` (host stand-in / missing-package boundary).
3. **GM8 (`gestalt_data::held_whole` and `arrays_decoded`):** Reclassify undecoded component/definition slots and
   slotless stand-ins (`NOT_DECODED`, `BUILD_NOT_DECODED`, `STAND_IN`, `INIT_STAND_IN`, `ARRAYS_NOT_DECODED`) from
   `NotRead` to `NotPorted` (host on-demand decode / stand-in boundary).
4. **Scalar and dimension hardening:** Enforce `array_dim == 1` and declared `PropKind` on scalar field reads in
   `gestalt.rs` (`scalar_of`, `object_field`, `bool_field`, `name_field`) and enforce `dim == 1` uniformly across
   structs, arrays, and primitives in `complete(...)`.
5. **Pre-Sol skip & class-stub guards:** Guard `gestalt.rs` (`scalar_of`, `names_field`) and `gestalt_data.rs`
   (`held_whole` `GestaltData`, `plan_fill` definition arrays after `arrays_decoded`) with
   `DefStore::is_skipped_or_inherited`, refusing direct, nested-struct, and inherited CDO/archetype skipped tags
   write-free with typed `NotYet { NotRead }` instead of silently reading default values; refuse unloaded/undefined
   class stubs in `is_component` with `NotYet { NotPorted }`.

### Verification Status

- **UNVERIFIED in the running game:** Every native behavior rule (zero lazy loads in `BuildCompositeMesh`, exact
  self-copy no-op in `InitGestaltMeshDataFromOther`) is from binary inspection recorded in
  `NATIVE_GESTALT_AND_ACTOR_TAKE_GAPS.md` section 2 and has not been confirmed in a live bl-sdk session.
- **Automated tests:** Synthetic unit tests in `crates/ow-inventory/src/gestalt_tests.rs` and
  `crates/ow-inventory/src/gestalt_data_tests.rs` verify all 8 reclassified `NotPorted` paths (write-free, load-free,
  draw-free), self-copy no-op, scalar/`array_dim == 1` script errors, direct and inherited skipped-decode `NotRead`
  guards, unloaded class-stub `NotPorted` refusal, and `ow-inventory`/`ow-cli` tests.
