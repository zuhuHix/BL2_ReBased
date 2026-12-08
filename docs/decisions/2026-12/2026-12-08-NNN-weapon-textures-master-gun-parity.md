## 2026-12-08: Fix Master_Gun weapon textures (UV1, static component masks, base defaults, multi-section skins, decals, and reflection) (W1-WEAPON-TEXTURES-FIX)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `W1-WEAPON-TEXTURES-FIX` (based on `origin/main` `fac145831`, branch `feature/weapon-textures-master-gun-fix`).

### Scope

Fixes five root causes behind washed-out, mismatched, or channel-bleeding weapon skins in `ow-host --play` by bringing the native skeletal LOD0 decoder, `MaterialLibrary` MIC/base reader, Gestalt weapon section resolver, and live GPU `Master_Gun` WGSL shader into alignment with the project's clean-room paint reading (`tools/weapon_paint_model.py`, `tools/prepare_weapon_paint.py`, and `tools/material_static_parameters.py`).

Strictly owned files touched:
- `crates/ow-assets/src/skeletal.rs`
- `crates/ow-assets/src/skeletal_lods.rs`, `crates/ow-assets/src/skeletal_lods_tests.rs`
- `crates/ow-host/src/material.rs`, `crates/ow-host/src/material/tests.rs`
- `crates/ow-host/src/anim/gpu.rs`, `crates/ow-host/src/anim/gpu/tests.rs`
- `crates/ow-host/src/viewmodel.rs`, `crates/ow-host/src/viewmodel/tests.rs`
- `docs/decisions/2026-12/2026-12-08-NNN-weapon-textures-master-gun-parity.md` (this record)

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `rust-toolchain.toml`, `src/`, `crates/ow-container/`, `crates/ow-package/`, `crates/ow-world/`, `crates/ow-assets/src/gestalt_mesh.rs`, or other `ow-host` modules (`vfx*`, `render*`, `hud_movie*`, `down*`).

### What changed

1. **Preserve and upload `UV1` for `p_Pattern` and `p_Decal` (`crates/ow-assets/src/skeletal.rs`, `crates/ow-assets/src/skeletal_lods.rs`, `crates/ow-host/src/anim/gpu.rs`):**
   - Added `pub uv1: [f32; 2]` to `SkinVertex` (`SkinVertex::new` initializes `uv1 = uv` for full backward compatibility; added `.with_uv1(uv1)` builder) and `pub uv1: [f32; 2]` to `Lod0Vertex`.
   - `decode_lod0_vertex` now decodes UV set 1 from IEEE-754 binary16 halves whenever `uv_sets >= 2` (all four starter Gestalt base meshes carry `2` or `4` UV sets), falling back to `uv0` when `uv_sets == 1`. `gestalt_mesh::filter_gestalt_mesh` clones `SkinVertex` directly and preserves `uv1` verbatim.
   - `SkinnedMesh` uploads `[uv0, uv1]` (`UV_VERTEX_BYTES = 16`, `@location(3)` and `@location(4)`) while keeping `OUT_VERTEX_BYTES = 48` and compute readback unchanged. The WGSL `Master_Gun` fragment shader now samples `p_Pattern` and `p_Decal` at `in.uv1`, never `in.uv`.

2. **Decode MIC static component masks, base `Material` child-export defaults, and texture address modes (`crates/ow-host/src/material.rs`):**
   - Ported the exact bounds-checked static parameter tail decoder from `tools/material_static_parameters.py` (`decode_mic_static_parameters`, refusing truncated/invalid/leftover bytes with zero panics) and walked `MaterialInstanceConstant` chains leaf-to-parent in `Reader::chain` so `p_WeapClassSelect`, `p_PatternChannel`, and `p_DecalChannel` resolve with inheritance.
   - Added `collect_base_child_defaults` / `read_base_child_parameter_defaults` (`tools/prepare_weapon_paint.py:base_defaults_from`) to read surviving `MaterialExpressionScalarParameter` and `MaterialExpressionVectorParameter` child exports of a base `Material` (applying UE3 class defaults when `DefaultValue` is omitted and dropping conflicting duplicate names) whenever `Expressions` is stripped or omits parameters.
   - Added `TexAddressMode` (`AddressX`/`AddressY` tags: `TA_Wrap`, `TA_Clamp`, `TA_Mirror`) for `p_Pattern` and `p_Decal` (so manufacturer logos such as `Logo_VladofColor` and `Logo_TedioreMine` clamp cleanly while tiling metal engravings such as `Pattern_JacobsCommonMetal` wrap).
   - Extended `MasterGunGpuParams` and `SkinnedMaterialResolved` to carry `p_PatternChannel` / `p_DecalChannel` static masks, `p_Decal` (`p_DecalColor`, `p_DecalChannel` vector weight, `p_DecalScalePosition`, `p_DecalRotate`, `p_UseFullColorDecal`, `p_ReplaceDecal`), `P_SimpleReflect`, `p_WeapClassSelect` `detail_channel`, and safe HDR clamp ranges (`0..=32` linear colours, `0..=16` highlight/shadow intensities so `p_ShadowsIntensity = 8.0` on Jakobs AR and HDR decal/zone colours are not clipped).

3. **Fix multi-section weapon skin override (`crates/ow-host/src/viewmodel.rs`):**
   - Added `should_apply_weapon_skin_to_section`: applies `slot.skin_material_path` to section 0, null/`"None"` slots, and any secondary section whose default mesh material is itself a `Master_Gun` body/part skin (fixing `GestaltDef_Pistol` section 1, whose 538 triangles previously remained on `Mati_DahlUncommon` instead of `Mati_VladofEpic`), while keeping non-`Master_Gun` glass/scope-lens/sight materials untouched.
   - Wired `p_Decal`, `P_SimpleReflect`, `pattern_address`, and `decal_address` into `SkinnedMaterialSpec`, honouring `p_WeapClassSelect` before falling back to `detail_channel_for_family`.

4. **Align WGSL `Master_Gun` shader with `tools/weapon_paint_model.py` (`crates/ow-host/src/anim/gpu.rs`):**
   - Added `select_channels` (single-channel broadcast `(c, c, c)` for `p_PatternChannel` / `p_DecalChannel`, eliminating multi-channel color bleed on packed pattern atlases such as `Pattern_Jakobs_CaseHardened` on the Tediore Octo).
   - Added `compute_decal_uv`, `layer_blend`, `squared_weight`, per-axis hardware address samplers (`pattern_sampler`, `decal_sampler`), exact `paint = paint * detail` multiplication (removing the `+ 0.25` washout lift and synthetic white wear hack), `P_SimpleReflect` tangent-space reflection sampling with `add_reflection` (`c + R + (R * c - R) * p_ReflectColorScale`), `p_NormalScopesEmissive` `0.8` Z scale + blue-channel emissive mask, and `diffuse_scale = 0.80` with a gentle hue-preserving highlight shoulder above `1.0` calibrated for `ow-host`'s linear Sanctuary lighting.

### Verification and status

All `Master_Gun` shading, static-mask, UV1, decal, reflection, normal-map, and exposure/shoulder rules remain **UNVERIFIED** in the running game (no real-game `bl-sdk` session was run on this lane; `AGENTS.md` rule 7).

- **Automated builds & tests (Windows, Temurin JDK 21, `$env:CARGO_PROFILE_DEV_DEBUG = '0'`, `--locked -j 8`):**
  - `cargo build --workspace --locked -j 8`: exited 0 (`0 warnings`).
  - `cargo build --release -p ow-host --locked -j 8`: exited 0 (`0 warnings`).
  - `cargo test --workspace --locked -j 8 --no-fail-fast -q`: `5,536 passed; 0 failed; 73 ignored` across `48` suites (including new synthetic unit tests in `skeletal_lods_tests.rs`, `material/tests.rs`, and `viewmodel/tests.rs`).
  - `cargo test -p ow-host --locked -j 8 --lib -- --ignored --test-threads=1 anim::gpu render::tests`: `15 passed; 0 failed` (`0` `wgpu` validation errors, including `master_gun_gpu_shader_samples_uv1_broadcasts_pattern_channel_and_applies_decal_and_reflection`).
  - `python tests/crate_edges_test.py`: `20/20 OK`.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD` and `python tools/decisions_index.py --root . --check --baseline origin/main --at HEAD`: verified after commit.
- **Installed-game visual inspection (release `ow-host.exe --map Sanctuary --play --no-world --no-ui --size 1280x720`, NVIDIA GeForce RTX 5070 Ti Vulkan, inspected via `read_file`; temporary scripts/PNGs removed before commit):**
  - Confirmed full-resolution TFC mips decode (`4096x4096` detail atlases, `2048x2048` masks/normals) and `p_NormalScopesEmissive` carries RG normal + sparse B emissive mask (`avg [128, 128, 1, 255]`).
  - **Slot 1 (`Vladof Resolute Dart`, Pistol):** uniform Epic blue-steel chrome finish across both sections (0 and 1), crisp red `Logo_VladofColor` decal (`TA_Clamp`) on receiver, zero mismatched section or pale plastic look.
  - **Slot 2 (`Dahl Smooth SMG`, SMG):** crisp high-res digital desert camo (`Pattern_DahlCommon` on `UV1`) across stock, receiver, and iron sights with dark gunmetal carry handle/rail.
  - **Slot 3 (`Jakobs Filled Scarab`, Assault Rifle):** weathered ornate metal engraving (`Pattern_JacobsCommonMetal` via `p_Decal` on `UV1`), warm wood-grain forend (`Pattern_JakobsCommon` via `p_Pattern` on `UV1`), and dark blued barrel shroud.
  - **Slot 4 (`Tediore Top-notch Octo`, Shotgun):** clean cobalt-blue body, warm burnished bronze top rail, purple detail accent, golden `Logo_TedioreMine` (`TA_Clamp` on `UV1`), and crisp single-channel blue `Pattern_Jakobs_CaseHardened` pattern with zero cyan/purple multi-channel bleed.
- **Real-game parity:** not run (`UNVERIFIED` in the running game).

### Sensitive files touched

None (`Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `rust-toolchain.toml`, `crates/ow-container/`, `crates/ow-package/`, and `src/` were untouched).
