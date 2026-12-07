## 2026-12-07: Textured normal-mapped GPU skinning and clean-room 3D VFX renderer (Track G2)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `G2-TEXTURED-SKINNED-GPU` (Track G Wave 1: Textured/Normal-Mapped GPU Skinning + First-Person VFX/Tracer/Phaselock Renderer, on `origin/main` `4c01ba16a85396e04ca17f6aea9d86b515357463`).

### Scope

Upgrades `crates/ow-host/src/anim/gpu.rs` (`SkinnedMesh`) to support per-section sRGB diffuse textures, linear tangent-space normal maps, sRGB emissive maps with soft roll-off, linear diffuse tinting, optional alpha clipping, shared first-person reverse-Z depth rendering, and world-space bone/socket attachment helpers (`bone_world_affine`, `socket_world_affine`) for Maya's first-person arms and held 3D Gestalt weapons. Adds a self-contained clean-room `wgpu 30.0.1` 3D VFX renderer (`crates/ow-host/src/vfx.rs`) for bullet tracers, muzzle flashes, impact sparks, and Maya's pulsing purple/magenta Phaselock orb + halo ring.

Owned files only:
- `crates/ow-host/src/anim/gpu.rs`
- `crates/ow-host/src/anim/gpu/tests.rs`
- `crates/ow-host/src/vfx.rs` (NEW)
- `crates/ow-host/src/vfx/tests.rs` (NEW)
- `crates/ow-host/src/lib.rs` (`+1` line: `pub mod vfx;` right after `pub mod terrain_draw;`)
- This decision file (`docs/decisions/2026-12/2026-12-07-NNN-play-textured-skinned-gpu-and-vfx.md`)

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `crates/ow-container/`, `crates/ow-package/`, `src/`, `ROADMAP.md`, or `.github/assets/BL2_ReEngine-logo-512.png`.

### What changed

- `crates/ow-host/src/anim/gpu.rs`:
  - Preserved 100% backwards compatibility for `SkinnedMesh::new`, `SkinnedMesh::skin`, `SkinnedMesh::draw`, `SkinnedMesh::set_color`, `SkinnedMesh::set_view`, `SkinnedMesh::draw_in`, `SkinnedMesh::read_back`, and `OUT_VERTEX_BYTES = 32` (static `vec2<f32>` UVs travel in vertex buffer slot 1 so the compute skinning output layout and `read_back` parity remain exact).
  - Added `SkinnedMaterialInput` (`diffuse`, `normal`, `emissive`, `diffuse_tint`, `emissive_color`, `color_fallback`, `alpha_clip`), `SkinnedMesh::new_with_color`, `SkinnedMesh::new_textured(device, queue, format, mesh, normals_opt, materials)`, and `SkinnedMesh::set_section_materials(device, queue, materials)`.
  - Upgraded the clean-room WGSL fragment shader to sample per-section diffuse/normal/emissive textures and screen-space derivatives in uniform control flow, apply guarded screen-space cotangent-frame normal perturbation (matching `crate::render`), apply hemisphere sky + sun directional lighting + exposure matching `crate::render::Lighting`, apply soft-compressed emissive glow (`raw / (1 + raw * 0.25)`), and support optional diffuse-alpha masking (`alpha_clip`). All shading rules remain **UNVERIFIED** in the running game.
  - Updated `SkinnedMesh::draw` to store its cleared reverse-Z `Depth32Float` depth buffer (`StoreOp::Store`), exposed `SkinnedMesh::depth_texture_view`, and added `SkinnedMesh::draw_into_depth` (`LoadOp::Load`, `StoreOp::Store`) so a held 3D weapon shares Maya's arms' cleared first-person depth buffer and occludes cleanly against her hands without clipping into world geometry (**UNVERIFIED** host choice).
  - Added `bone_world_affine(skeleton, pose, placement, bone_name)` and `socket_world_affine(skeleton, pose, placement, bone_name, relative)` with finite-float checks and exact-then-ASCII-case-insensitive bone lookup so Wave 2 (`G4`) can rigidly attach weapons to `R_Weapon_Bone` / `Weapon` and compute world-space `Muzzle` transforms (**UNVERIFIED**).
- `crates/ow-host/src/vfx.rs`:
  - Implemented deterministic `VfxState` (`step`, `spawn_muzzle_flash`, `spawn_tracer`, `spawn_tracer_default`, `spawn_impact`, `set_phaselock_orb(Option<PhaselockOrb>)`) with strict finite-float validation and bounded effect storage.
  - Implemented `build_vfx_vertices` (strictly capped at `MAX_VFX_QUADS = 1024`, prioritizing Phaselock orb/halo -> muzzle flashes -> bullet tracers -> impact sparks) and `VfxRenderer` (`new`, `update`, `draw`, `active_quad_count`) on `wgpu 30.0.1` using reverse-Z `Depth32Float` (`CompareFunction::Greater`, depth-write OFF, additive blending `SrcAlpha + One`) and clean-room procedural WGSL shapes (**UNVERIFIED** host visual approximations).
  - Safe zero-panic no-op on empty `VfxState`.
- `crates/ow-host/src/anim/gpu/tests.rs` and `crates/ow-host/src/vfx/tests.rs`:
  - Added CPU unit tests for `bone_world_affine`, `socket_world_affine`, `SkinnedMaterialInput` defaults/builders, deterministic VFX spawning/stepping/expiration, non-finite input rejection, empty-state handling, and `MAX_VFX_QUADS` cap + Phaselock priority.
  - Added `#[ignore]` offscreen `wgpu` GPU smoke tests verifying textured + normal-mapped + emissive + alpha-clipped multi-section `SkinnedMesh` rendering and `read_back` parity, shared first-person reverse-Z depth occlusion between two `SkinnedMesh`es (`draw` + `draw_into_depth`), and offscreen `VfxRenderer` rendering of tracers, muzzle flashes, impact sparks, purple/magenta Phaselock orb + halo, and reverse-Z depth occlusion with `0` `wgpu` validation errors.

### Verification and status

- Automated builds and tests (Windows `pc-hummer`, base `origin/main` `4c01ba16a85396e04ca17f6aea9d86b515357463`):
  - `$env:PATH = "$env:JAVA_HOME\bin;$env:PATH"; $env:CARGO_PROFILE_DEV_DEBUG = '0'; cargo build --workspace --locked -j 8`: exited 0 (`0` warnings).
  - `cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,452 passed / 0 failed / 66 ignored` across 48 test suites (`0` warnings).
  - `cargo test -p ow-host --locked -j 8 -- --ignored anim::gpu vfx::tests`: `7 passed / 0 failed` (`0` `wgpu` validation errors).
  - `python tests/crate_edges_test.py`: `20/20 OK`.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: verified after commit (`0 error(s), 0 warning(s)`).
  - `python tools/decisions_index.py --root . --check --baseline origin/main --at HEAD`: verified after commit (only literal `NNN` placeholder warning).
- Visual validation: synthetic offscreen 64x64 `wgpu` GPU smoke tests only; no installed-game window capture run on this lane (Runner R owns heavy installed runs).
- Runtime / real-game validation: not run (no real-game `bl-sdk` session granted). All host visual shading approximations (skeletal normal perturbation, emissive roll-off, diffuse-alpha clipping, first-person shared reverse-Z depth pass, bone/socket attachment composition, procedural tracer/muzzle/spark/Phaselock orb shapes, durations, colours, and additive blending) remain **UNVERIFIED** in the running game.

### Sensitive files touched

None (`THIRD_PARTY.md`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `LICENSE`, `crates/ow-container/`, `crates/ow-package/`, and `src/` were not modified).
