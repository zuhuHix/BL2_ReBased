## 2026-12-09: True BL2 normal+depth comic ink outlines and viewmodel specular, rim light, and ink contour polish (VP3)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `VP3` (`lane/vp3-bl2-normal-ink-and-viewmodel-polish` rebased on `origin/main` `6c5697ca8` / VP1 `#1050`).

### Scope

Upgrades `ow-host`'s world comic ink post-process into a standalone, reusable normal+depth+detail module (`crates/ow-host/src/ink.rs`), wires it directly into VP1's unified HDR resolve pass (`crates/ow-host/src/postprocess.rs`), and polishes first-person weapon/arms and world NPC skinned shading (`crates/ow-host/src/anim/gpu.rs`, `crates/ow-host/src/viewmodel.rs`) toward Borderlands 2's graphic-novel look.

Files touched:
- `crates/ow-host/src/ink.rs` (new)
- `crates/ow-host/src/lib.rs`
- `crates/ow-host/src/postprocess.rs`, `crates/ow-host/src/postprocess/tests.rs`
- `crates/ow-host/src/render.rs`, `crates/ow-host/src/render/tests.rs`
- `crates/ow-host/src/anim/gpu.rs`, `crates/ow-host/src/anim/gpu/tests.rs`
- `crates/ow-host/src/viewmodel.rs`, `crates/ow-host/src/viewmodel/tests.rs`
- `docs/decisions/2026-12/2026-12-09-10-bl2-normal-depth-ink-and-viewmodel-specular.md` (this record)

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `rust-toolchain.toml`, `crates/ow-container/`, `crates/ow-package/`, `src/`, `lighting.rs`, `material.rs`, `terrain_draw.rs`, `bsp_draw.rs`, or `render.rs`'s `SHADER` / `MaterialSlot` / `FogParams` / `SCENE_HDR_FORMAT` setup (the sole `render.rs` edit forwards `view_proj` into `PostProcessPass::encode_resolve`).

### What changed

1. **Modular BL2 Normal + Depth + Detail Comic Ink (`crates/ow-host/src/ink.rs`), integrated into VP1's Unified HDR Resolve (`crates/ow-host/src/postprocess.rs`, `crates/ow-host/src/render.rs`):**
   - Added `BL2_INK_HELPERS_WGSL`, `bl2_ink_standalone_wgsl()`, `InkParams` (`INK_PARAMS_BYTES = 32`), `ink_bind_group_layout`, `create_ink_pipeline`, `DEFAULT_WORLD_INK_STRENGTH`, `DEFAULT_NORMAL_INK_WEIGHT`, `DEFAULT_DETAIL_INK_WEIGHT`, and `INK_CHARCOAL_RGB` (`[0.025, 0.025, 0.032]`).
   - `InkParams::from_view_proj` recovers exact projection half-extents `(inv_fx, inv_fy)` and the infinite reverse-Z near plane directly from `view_proj`, so view-space reconstruction stays accurate across any FOV or aspect ratio.
   - `ink_reconstruct_normal` reconstructs view-space normals directly from reverse-Z `scene_depth` using 2nd-order planar best-neighbor selection (`|(d_r - d_c) - (d_rr - d_r)|` vs `|(d_c - d_l) - (d_l - d_ll)|`, with 1st-order linear-depth fallback near sky boundaries), preventing silhouette normal bleed while resolving continuous 90-degree architectural corners cleanly.
   - Combines three edge detectors with strict sky bypass (`d_c <= 1e-6`):
     1. **Silhouette depth edge:** reverse-Z depth Laplacian with grazing-angle compensation (`|n_c.z|`) on non-sky interiors to prevent flat road/floor moiré.
     2. **Normal-angle crease edge:** `1.0 - dot(n_c, n_nb)` across 4-neighborhood reconstructed normals with distance-adaptive stroke weight (1 px crisp at mid-range, slightly bolder up close).
     3. **Fine surface ink detail:** sky-guarded, HDR-clamped perceptual luminance Sobel suppressed smoothly past `~1800 uu`.
   - Blends warm charcoal (`vec3<f32>(0.025, 0.025, 0.032)`) in perceptual (`sqrt`) space so comic ink keeps consistent graphic-novel weight across sunlit walls and shadowed streets.
   - Wired `BL2_INK_HELPERS_WGSL` and `pack_resolve_params_with_ink` (Row 7 `ink_proj_weights: vec4<f32>`) directly into `postprocess.rs`'s `fs_resolve` pass, uniting **HDR + Bloom + Reverse-Z SSAO + ACES/BL2 Colour Grading/LUT + VP3 90-degree Normal+Depth Comic Ink** in one resolve pass.

2. **First-Person Weapon/Arms & NPC Skinned Specular, Rim Light & Ink Contour Polish (`crates/ow-host/src/anim/gpu.rs`, `crates/ow-host/src/viewmodel.rs`):**
   - Extended `SkinnedMaterialSpec` (backward-compatible; `SkinnedMaterialInput` unchanged) with validated `specular_intensity`, `specular_power`, `metallic`, and `rim_strength` packed into the 4 existing unused padding slots of `SkinMaterial` (`MATERIAL_BYTES` remains 400 bytes), preserving `SCENE_HDR_FORMAT` (`Rgba16Float`) compatibility for world pawns rendered inside the scene pass.
   - Review r1 fix: `SkinnedMaterialSpec::with_specular_power` and `compose_skinned_material_spec_full` also update `MasterGunGpuParams::spec_power` whenever `master_gun` is `Some`, ensuring `p_SpecPower` scalar overrides flow directly into `material.mg_sh_c.w` in the GPU shader.
   - Upgraded `anim/gpu.rs`'s fragment shader:
     - **Blinn-Phong specular + metallic Fresnel** driven by perturbed normal, view direction, sun light, overhead sky-hemisphere sheen, and `Master_Gun` `p_SpecPower` / `p_Masks` highlight & crevice channels (or soft satin dielectric defaults for Maya's arms/gloves & NPCs, and steel defaults for non-`Master_Gun` weapon optics).
     - **Borderlands 2 comic rim lighting:** upward- and sun-biased sky-tinted Fresnel silhouette rim (`rim_strength`), attenuated by `p_Masks` crevices on weapons.
     - **Hue-preserving HDR-ready emissive boost:** lifts glowing gun cores, E-Tech elements, and weapon optics slightly above `1.0` linear (ready for HDR bloom while preserving colour saturation in SDR).
     - **Refined viewmodel/NPC comic ink contours:** pairs tight grazing-angle silhouette ink with screen-space normal-derivative mechanical bevel ink (`dpdx`/`dpdy` in uniform control flow), tinted to matching warm charcoal `vec3<f32>(0.025, 0.025, 0.032)`.
   - Updated `viewmodel.rs::compose_skinned_material_spec_full` to forward optional `MIC` specular scalar overrides (`p_SpecularIntensity` / `p_SpecScale`, `p_SpecPower` / `p_Gloss`), metallic Fresnel, BL2 rim strength, and `DEFAULT_WEAPON_INK_STRENGTH` across all 6 weapon families while keeping Maya's arms softly satin (`metallic = 0.0`, `DEFAULT_SKINNED_INK_STRENGTH`).

### Verification and status

All ink reconstruction, edge thresholds, grazing compensation, charcoal blending, Blinn-Phong specular, metallic Fresnel, comic rim lighting, emissive boost, and viewmodel material calibration rules remain **UNVERIFIED** in the running game (no real-game `bl-sdk` session was run on this lane; `AGENTS.md` rule 7).

- **Automated tests (Windows, Temurin JDK 21, `--locked -j 8`, rebased on `origin/main` `6c5697ca8`):**
  - `python tests/crate_edges_test.py`: `21/21 OK`.
  - `cargo test -p ow-host --locked -j 8`: `448 passed; 0 failed; 53 ignored` (`0 warnings`; includes synthetic unit tests in `ink::tests`, `postprocess::tests`, `anim::gpu::tests`, and `viewmodel::tests`).
  - Under `tools/ue_lock.ps1`, `cargo test -p ow-host --locked -j 8 --lib -- --ignored --test-threads=1 anim::gpu::tests postprocess::tests render::tests --skip sanctuary_spawn_frustum_culling_and_state_dedup_report`: `22 passed; 0 failed` (`0` `wgpu` validation errors; includes `postprocess::tests::hdr_bloom_ssao_tonemap_lut_and_resize_render_with_zero_wgpu_errors`, `render::tests::bl2_normal_depth_ink_outlines_90_deg_corner_without_floor_banding_or_sky_halos`, and `anim::gpu::tests::upgraded_skinned_shader_renders_blinn_phong_specular_rim_and_validates_inputs`).
  - `python tools/decisions_index.py --check --baseline origin/main --at HEAD` and `python tools/leak_gate.py --strict --range origin/main..HEAD`: verified clean on the committed branch.
- **Installed-game GPU runtime & visual validation (pre-rebase release build under `tools/ue_lock.ps1`, NVIDIA GeForce RTX 5070 Ti Vulkan, `0` `wgpu` validation errors):**
  - `ow-host --slice-gate --windowed --game "C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"`: exited 0, `links ok 14/14 (notyet 0, error 0)`, `step share X = 14.000/14 = 100.0%`, `1302 frames presented (0 skipped)`, `1880 draw calls`, `ui_wgpu=true`, `653` Ruffle compositor frames.
  - `ow-host --map Sanctuary --play --size 1280x720 --screenshot local/vp3_sanctuary_ink_gun.png`: exited 0 (`63 frames presented, 0 skipped`, median `16.484 ms`, `495 textures, 0 failed`, `12 pawns`, `stops 0`). Visual inspection via `read_file` confirmed crisp charcoal ink on 90-degree architectural corners (Scooter's pillars, towers, roof eaves, pipes, sidewalks), zero flat-floor banding/moiré across the foreground plaza, zero sky halos, gleaming metallic + rim-lit `Vladof Resolute Dart` pistol with vibrant glowing orange sights, and softly satin Maya Siren arms/gloves.
- **Real-game parity:** not run (`UNVERIFIED` in the running game).

### Sensitive files touched

None (`Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `rust-toolchain.toml`, `crates/ow-container/`, `crates/ow-package/`, and `src/` were untouched).
