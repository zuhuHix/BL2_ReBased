## 2026-12-07: Native SkeletalMesh LOD 0 conversion and 3D Gestalt weapon assembler (Track G1)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `G1-NATIVE-SKELMESH-GESTALT` (Track G Wave 1, on `origin/main` `4c01ba16a`).

### Scope

Bridges `crates/ow-assets/src/skeletal_lods.rs`'s existing native UE3 832/46 `Engine.SkeletalMesh` decoder into `ow_assets::skeletal::SkeletalMesh` + resolved material paths + `SkeletalMeshSocket` metadata, and adds `crates/ow-assets/src/gestalt_mesh.rs` to decode `GestaltSkeletalMeshDefinition` exports and assemble vertex-compacted, socket-mapped 3D Gestalt weapons directly from installed `.upk` packages with zero UModel `.psk`/`.gltf` files required.

Owned files only:
- `crates/ow-assets/src/skeletal_lods.rs`
- `crates/ow-assets/src/skeletal_lods_tests.rs`
- `crates/ow-assets/src/gestalt_mesh.rs`
- `crates/ow-assets/src/gestalt_mesh/tests.rs`
- `crates/ow-assets/src/lib.rs` (`+1` line: `pub mod gestalt_mesh;` after `pub mod bsp;`)
- This decision file (`docs/decisions/2026-12/2026-12-07-NNN-play-native-skelmesh-and-gestalt.md`)

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`, `crates/ow-package/`, `src/`, or `.github/assets/BL2_ReEngine-logo-512.png`.

### What changed

- `crates/ow-assets/src/skeletal_lods.rs`:
  - Preserved `read_lod_count`, `read_lod_models`, and all existing public types, structural oracles, and tests unchanged.
  - Added `SKELETAL_MESH_PROPERTY_OFFSET` (= `4`), `SkeletalSocket`, `Lod0Section`, `Lod0Chunk`, `Lod0Vertex`, `DecodedLod0`, `NativeSkeletalMesh`, `read_lod0`, `to_skeletal_mesh`, `lod0_to_skeletal_mesh`, `lod0_to_skeletal_mesh_with_offset`, and `LodCountError::Socket`.
  - Runs every full-export structural check of `read_lod_models` (all LODs, bone-name map, trailer, export boundary) while capturing LOD 0 sections, index buffer, skinning chunks (`bone_map`), per-vertex tangent-basis Z, 4-bone influences, positions, UV set 0 binary16 halves, native material references, and root tagged `Sockets` (`Engine.SkeletalMeshSocket` exports).
  - Converts reference-skeleton `RefBone`s 1:1 into `skeletal::Bone` with `ow_core::num::sqrt_f64` unit-normalized quaternions and no non-root conjugation (matching `skeletal::read_psk` across 106/106 census meshes / 1,398 bones, decision `2026-11-25-27`), remaps chunk-local vertex bone indices through each chunk's `bone_map` into skeleton bone indices, normalizes 4-bone weights (`u8 / total`), decodes UV set 0 binary16 halves without banned float calls (rule N3), resolves material paths via `package.path_of(mat_ref)` (`"None"` for null slots), unpacks tangent-basis Z normals with UE3 face-normal fallback (`-(e1 x e2)`) when zero, keeps native UE3 triangle winding order, and applies UE3 defaults (`location = [0; 3]`, `rotation = Rotator::default()`, `scale = [1; 3]`) for omitted `SkeletalMeshSocket` fields.
- `crates/ow-assets/src/gestalt_mesh.rs`:
  - Implemented `decode_gestalt_def`, `decode_gestalt_def_with_offset`, `filter_gestalt_mesh`, `assemble_gestalt_weapon`, `assemble_gestalt_weapon_with_offset`, and typed `GestaltMeshError` with strict checked arithmetic and bounds validation.
  - Decodes `GestaltSkeletalMesh`, `GestaltInfos[0].Parts` (`SkeletalMeshFragmentName`, `MaterialIndex`, `FirstIndex`, `NumPrimitives`, defaulting UE3-omitted zero int fields to `0` and rejecting negative values), `GestaltPartBounds`, and `GestaltSocketMappings` via a scoped `ArrayTyper` matching `tools/gestalt-arrays.schema`.
  - Filters LOD 0 triangles strictly to requested `fragment_names`, rejects empty fragment lists, all-missing fragment lists, out-of-range/overflowing index spans, out-of-range vertex indices, and out-of-range material indices; compacts referenced vertices and remaps indices cleanly (updating each vertex's `point` and `point_count` to compacted indices), preserves per-section `material_index` and `material_paths`, maps selected fragment sockets (`OriginalSocketName` -> resolved `SkeletalSocket` via `MangledSocketName`, first-seen wins, missing mangled sockets reported rather than guessed), unions `GestaltPartBounds` via `ow_core::num::sqrt_f64`, and reports `kept_fragments`, `missing_fragments`, `triangle_count`, and `vertex_count`.
  - Returns `GestaltMeshError::ExternalSkeletalMesh` when `GestaltSkeletalMesh` is an import (`< 0`), allowing cross-package callers to load the mesh package separately and pass both into `filter_gestalt_mesh`.
- Synthetic unit tests:
  - Added 5 synthetic unit tests in `crates/ow-assets/src/skeletal_lods_tests.rs` covering `lod0_to_skeletal_mesh` (multi-chunk `bone_map` remapping, 4-bone weight normalization, binary16 UV decoding, material paths, `Sockets` decoding with omitted-field defaults), zero-normal UE3 face-normal fallback, bone rotation agreement with `skeletal::read_psk`, binary16 edge/error cases, and bad socket refusals.
  - Added 8 synthetic unit tests in `crates/ow-assets/src/gestalt_mesh/tests.rs` covering `filter_gestalt_mesh` and `assemble_gestalt_weapon` end to end (fragment triangle filtering, vertex compaction & index remapping, multi-material fragments, `GestaltSocketMappings` remapping and precedence, missing fragment & missing socket reporting, `GestaltPartBounds` union, empty/all-missing refusal, out-of-range/overflowing span & negative-field rejection, external mesh import refusal, and UE3 omitted-zero struct fields).

### Verification and status

- Automated builds and tests (Windows `pc-hummer`, base `origin/main` `4c01ba16a85396e04ca17f7749a4383a7754bed9`):
  - `$env:PATH = "$env:JAVA_HOME\bin;$env:PATH"; $env:CARGO_PROFILE_DEV_DEBUG = '0'`
  - `cargo build --workspace --locked -j 8`: exited 0 (0 warnings).
  - `cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,459 passed / 0 failed / 63 ignored` across 48 test suites (0 warnings; +13 new unit tests over baseline `5,446`).
  - `python tests/crate_edges_test.py`: `20/20 OK`.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: checked after commit (`0 error(s), 0 warning(s)`).
  - `python tools/decisions_index.py --root . --check --baseline origin/main --at HEAD`: checked after commit (only literal `NNN` placeholder warning expected before hub numbering).
- Visual validation: not run (no installed-game window captures on this Wave 1 library lane; Runner R owns heavy captures).
- Runtime / real-game validation: not run (no real-game `bl-sdk` session granted). Every decoded/fitted `SkeletalMesh` LOD 0 conversion rule (tangent-basis Z unpacking, zero-normal fallback, native winding order, bone quaternion normalization, `SkeletalMeshSocket` default omission) and every Gestalt assembly rule (`GestaltInfos[0].Parts` slicing, vertex compaction, material section grouping, `GestaltSocketMappings` remapping/precedence, `GestaltPartBounds` union) remains **UNVERIFIED** in the running game.

### Sensitive files touched

None (`THIRD_PARTY.md`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`, `crates/ow-package/`, and `src/` were not modified).
