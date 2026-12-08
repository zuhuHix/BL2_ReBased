## 2026-12-08: Live GPU `Master_Gun` WGSL shader, per-vertex tangents, and comic cel ink outlines (P3-MASTER-GUN-SHADER-AND-INK)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `P3-MASTER-GUN-SHADER-AND-INK` (Track P Wave 1 on `origin/main`
`fbd6d43fa3e196c22b8504beb1ddd7555be469d0`, branch `feature/master-gun-shader-ink`).

### Scope

Upgrades Borderlands 2 skinned character/weapon shading and Sanctuary scene rendering in `ow-host` with live GPU
`Master_Gun` multi-region paint evaluation, per-vertex UV-derivative tangent bases for tangent-space normal mapping,
metallic/wear Blinn-Phong specular + stylized Fresnel rim lighting, skinned-mesh comic ink contours, and a
screen-space world comic cel ink outline pass — while keeping every existing public API in `material.rs`,
`anim/gpu.rs`, and `render.rs` 100% backward-compatible so `viewmodel.rs`, `play.rs`, and `slice_gate` compile
unchanged in Wave 1 (ready for Wave 2 `P4` wiring).

Strictly owned files touched:
- `crates/ow-host/src/material.rs`, `crates/ow-host/src/material/tests.rs`
- `crates/ow-host/src/anim/gpu.rs`, `crates/ow-host/src/anim/gpu/tests.rs`
- `crates/ow-host/src/render.rs`, `crates/ow-host/src/render/tests.rs`
- `docs/decisions/2026-12/2026-12-08-NNN-master-gun-shader-and-ink-outlines.md` (this record)

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`,
`crates/ow-package/`, `src/`, `crates/ow-assets/`, `crates/ow-host/src/viewmodel*`, or `crates/ow-host/src/play*`.

### What changed

1. **`Master_Gun` material parameter extraction (`crates/ow-host/src/material.rs`):**
   - Added `MasterGunGpuParams` (with `Default` and `sanitized()`) and `extract_master_gun_params`, reading both the
     compiled BL2 `Master_Gun` parameter names from our clean-room notes in `tools/weapon_paint_model.py` and
     `docs/TOOLING.md` (`p_DColor`, `p_AColorMidtone`/`Hilight`/`Shadow`, `p_BColor*`, `p_CColor*`,
     `p_HighlightsIntensity`, `p_ShadowsIntensity`, `p_PatternColor`, `p_PatternChannelScale`,
     `p_PatternScalePosition`, `p_ReplacePattern`, `p_ReflectColor`, `p_ReflectionChannelScale`,
     `p_ReflectColorScale`) and shorthand aliases (`p_MidtoneA/B/C`, `p_HilightA/B/C`, `p_ShadowA/B/C`,
     `p_PatternScale`/`p_PatternUV`, `p_Wear`, `p_SpecPower`/`p_SpecularPower`, optional safe emissive).
   - Extended `#[non_exhaustive] SkinnedMaterialResolved` with decoded `normal_texture: Option<TextureAsset>`
     (ensuring `p_Normal`, `Normal`, `NormalMap`, `Normal_Map`, `p_NormalMap`, `p_Nrm`, `p_DetailNormal` are extracted
     with stubs excluded), `masks_texture: Option<TextureAsset>` (`p_Masks`), `pattern_texture: Option<TextureAsset>`
     (`p_Pattern`, `p_Camo`), and `master_gun_params: Option<MasterGunGpuParams>`.

2. **Live GPU `Master_Gun` WGSL shader, tangents, normal maps, specular/rim, and skinned ink (`crates/ow-host/src/anim/gpu.rs`):**
   - Added `bind_tangents(mesh, normals) -> Vec<[f32; 4]>` computing smooth per-vertex UV-derivative tangent vectors
     and handedness (`w = +-1`), with a safe unit orthonormal fallback whenever UVs or normals are degenerate.
   - Expanded compute skinning (`cs_main`) and `OUT_VERTEX_BYTES` (`32 -> 48`) to skin position, normal, and tangent
     together in model space before placement, keeping `SkinnedMesh::read_back` exact to `GPU_TOLERANCE`.
   - Kept `SkinnedMaterialInput`'s 7 fields and `SkinnedMesh::{new, new_with_color, new_textured, set_section_materials,
     set_view}` signatures unchanged for Wave 1 compatibility, while adding `SkinnedMaterialSpec`, builder helpers
     (`into_spec`, `with_masks`, `with_pattern`, `with_master_gun`, `with_ink_strength`), `SkinnedMesh::new_with_specs`,
     and `SkinnedMesh::set_section_material_specs` with canonical 1x1 fallback textures (flat normal `[128,128,255,255]`,
     zero masks, identity pattern).
   - Added `camera_eye_from_view_proj` to recover the world-space eye position from `view_proj` inside `set_view`.
   - Upgraded the WGSL fragment shader to evaluate `Master_Gun` multi-region paint (`p_Masks` stacked light/zone map +
     zone A/B/C tones over `p_DColor` + `p_Diffuse` detail/AO + tiled `p_Pattern` + edge wear + `DIFFUSE_SCALE`) live
     per fragment, apply tangent-space normal mapping (reconstructed Z matching `render.rs`), Blinn-Phong metallic/wear
     specular, subtle Fresnel rim lighting, and a distance-faded view-angle grazing comic ink contour.

3. **World screen-space comic cel ink outline pass (`crates/ow-host/src/render.rs`):**
   - Added a cached offscreen colour + sampleable reverse-Z depth target pair and fullscreen triangle post-process pass
     (`INK_SHADER`) inside `SceneRenderer::encode_with` (enabled by default, toggled via
     `SceneRenderer::set_ink_outlines` / `ink_outlines()`), composited right after the scene/pawns/blended pass and
     before first-person viewmodels and Scaleform HUD.
   - Uses a scale-invariant 2nd-derivative Laplacian over reverse-Z depth (`near / z`, which is strictly linear across
     flat planes in screen space so floors/walls at grazing angles yield zero false ink while silhouettes and creases
     pop cleanly) plus subtle distance-faded perceptual luminance Sobel creases, strictly skipping sky pixels
     (`d <= 1e-6`) and blending dark charcoal ink (`~0.04` linear RGB, `alpha <= 0.65`).

### Verification and status

All shader, material-extraction, tangent, lighting, specular/wear, rim-light, and comic ink outline rules are
clean-room host visual approximations and remain **UNVERIFIED** in the running game (no `bl-sdk` real-game session was
run on this lane; `AGENTS.md` rule 7).

- **Automated builds & tests (Windows, Rust `1.96.0`, Temurin JDK 21, `--locked -j 8`):**
  - `cargo build --workspace --locked -j 8`: exited 0 (`0 warnings`).
  - `cargo build --release -p ow-host --locked -j 8`: exited 0 (`0 warnings`).
  - `cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,514 passed / 0 failed / 71 ignored` across 48 suites
    (including new unit tests `material::tests::extract_master_gun_params_reads_compiled_and_shorthand_names`,
    `anim::gpu::tests::bind_tangents_computes_uv_basis_and_handles_degenerate_uvs`, and
    `anim::gpu::tests::camera_eye_from_view_proj_recovers_arbitrary_cameras`).
  - `cargo test -p ow-host --locked -j 8 --lib -- --ignored --test-threads=1 anim::gpu render::tests`:
    `14 passed / 0 failed` (`0` `wgpu` validation errors; includes new GPU tests
    `anim::gpu::tests::master_gun_gpu_shader_renders_zones_pattern_normals_and_ink_cleanly` and
    `render::tests::comic_ink_outline_pass_outlines_geometry_without_sky_artifacts`).
  - `python tests/crate_edges_test.py`: verified post-edit.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD` and
    `python tools/decisions_index.py --root . --check --baseline origin/main --at HEAD`: verified post-commit.
- **Visual validation (installed Borderlands 2, release `ow-host.exe --map Sanctuary --play`, `1280x720`, NVIDIA Vulkan):**
  - Captured and visually inspected Sanctuary play screenshot (`31` frames presented, `0` skipped, median `16.511 ms`,
    `499` textures / `0` failed, `0` `wgpu` validation errors; temporary capture files removed after inspection).
  - Confirmed crisp charcoal comic ink linework on Sanctuary buildings, Scooter's sign, garage doors, girders, fences,
    and lamp posts; zero sky/horizon outline artifacts; zero false darkening on the asphalt road; sharp normal-mapped
    Siren arms and pistol without white blowout; and clean Scaleform HUD compositing above the outline pass.
- **Real-game parity:** not run (`UNVERIFIED` in the running game).

### Sensitive files touched

None (`Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `rust-toolchain.toml`,
`crates/ow-container/`, `crates/ow-package/`, and `src/` were not modified).
