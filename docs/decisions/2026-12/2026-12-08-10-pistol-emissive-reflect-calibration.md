## 2026-12-08: Calibrate Master_Gun elemental emissive overrides, view-space reflection, diffuse scale, and weapon ink contours (W2-PISTOL-EMISSIVE-REFLECT-FIX)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `W2-PISTOL-EMISSIVE-REFLECT-FIX` (based on `origin/main` `6d7f48e9a`, branch `lane/w2-pistol-emissive-reflect-fix`).

### Scope

Fixes three remaining visual defects on E-Tech and metallic `Master_Gun` weapons (such as the rolled Fire E-Tech Vladof pistol) in `ow-host`: missing per-part `MaterialVectorParameterValues` (`p_EmissiveColor`), tangent-space `P_SimpleReflect` wash-out on camera-facing flat metal faces, and over-bright HDR chrome (`diffuse_scale = 0.80`) paired with overly dark grazing ink contours on thin curved alien parts.

Owned files changed:
- `crates/ow-host/src/loadout.rs`, `crates/ow-host/src/loadout/tests.rs`
- `crates/ow-host/src/viewmodel.rs`, `crates/ow-host/src/viewmodel/tests.rs`
- `crates/ow-host/src/material.rs`, `crates/ow-host/src/material/tests.rs`
- `crates/ow-host/src/anim/gpu.rs`, `crates/ow-host/src/anim/gpu/tests.rs`
- `docs/decisions/2026-12/2026-12-08-10-pistol-emissive-reflect-calibration.md` (this record)

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `rust-toolchain.toml`, `src/`, `crates/ow-container/`, or `crates/ow-package/`.

### What changed

1. **Per-part `MaterialVectorParameterValues` extraction and propagation (`crates/ow-host/src/loadout.rs`, `crates/ow-host/src/viewmodel.rs`, `crates/ow-host/src/anim/gpu.rs`):**
   - Added `pub part_vector_overrides: Vec<(String, [f32; 4])>` to `GestaltParts` and `LoadoutSlot` (default empty; `LoadoutSlot::new` stays backward-compatible).
   - Extended `extract_gestalt_parts_from_package` with `MaterialVectorParameterValues=StructProperty:VectorParameterValue` in its `SchemaTyper` so each weapon part is walked in `WEAPON_ALL_PARTS` slot order (`Body`, `Grip`, `Barrel`, `Sight`, `Stock`, `Elemental`, `Accessory1`, `Accessory2`, `Material`), keeping finite linear RGBA vectors with later slots overwriting earlier entries case-insensitively (`docs/verification/NATIVE_WEAPON_VISUALS.md` section 1; `tools/prepare_weapon_paint.py:part_vector_overrides`).
   - Retained the scanned `Arc<Package>` map inside `roll_starter_loadout_with_report` (via `build_fast_weapon_census_with_packages`) and populated `part_vector_overrides` for both rolled slots and override slots (`build_override_slot`), so elemental parts such as `GD_Weap_Pistol.elemental.Pistol_Elemental_Fire` populate `p_EmissiveColor`.
   - Added `apply_part_vector_overrides` in `crates/ow-host/src/viewmodel.rs` and wired `slot.part_vector_overrides` into weapon material resolution so overrides merge case-insensitively onto `SkinnedMaterialResolved.vectors` and refresh `master_gun_params` via `extract_master_gun_params_with_masks`.
   - Guarded the `Master_Gun` emissive branch in `crates/ow-host/src/anim/gpu.rs` so `p_NormalScopesEmissive.b * emissive_and_clip.rgb` (clamped to `0.0..4.0` per `docs/verification/WEAPON_VISUALS.md` section 3) only emits when a normal map is bound, preventing unmasked solid emissive flooding if a normal texture is absent.

2. **View-space `P_SimpleReflect` lookup (`crates/ow-host/src/anim/gpu.rs`):**
   - Replaced tangent-space reflection UVs (`dot(r_world, T)`, `dot(r_world, B)`) with view-space reflection UVs derived from normalized rows 0 (`cam_right`) and 1 (`cam_up`) of `globals.view_proj`: `r_vx = dot(r_world, cam_right)`, `r_vy = -dot(r_world, cam_up)`, `refl_uv = vec2(r_vx, r_vy) * 0.5 + vec2(0.5, 0.5)`, falling back to world `r_world.xy` if `view_proj` rows are degenerate (`docs/verification/WEAPON_VISUALS.md` section 5).
   - This prevents flat metallic weapon faces from sampling the bright center of `Common_GunMaterials.Env.GlossyC` regardless of orientation.

3. **Calibrated `Master_Gun` `diffuse_scale` and lighter weapon comic ink contours (`crates/ow-host/src/material.rs`, `crates/ow-host/src/anim/gpu.rs`, `crates/ow-host/src/viewmodel.rs`):**
   - Lowered `MasterGunGpuParams` default, `sanitized` fallback, and `extract_master_gun_params_with_masks` `diffuse_scale` from `0.80` to `0.50`, matching the calibrated `D = 0.5` factor in `docs/verification/WEAPON_VISUALS.md` section 8 (near BL2's compiled `DIFFUSE_SCALE = 0.40` in `tools/weapon_paint_model.py`) so HDR linear metallic paints do not blow out.
   - Kept `DEFAULT_SKINNED_INK_STRENGTH = 0.55` and the `0.06..0.26` grazing band for characters and arms, and introduced `DEFAULT_WEAPON_INK_STRENGTH = 0.35` with a tighter `0.03..0.19` grazing band for `Master_Gun` materials so thin curved alien barrel fins keep crisp outlines without turning solid black.

### Verification and status

Every visual, shading, reflection, diffuse-scale, emissive, and ink-contour rule in this change remains **UNVERIFIED** in the running game (no live `bl-sdk` session was run on this lane; `AGENTS.md` rule 7).

- **Automated unit tests (`cargo test -p ow-host --locked -j 8`, Windows, `$env:CARGO_PROFILE_DEV_DEBUG = '0'`):**
  - `371 passed; 0 failed; 36 ignored` (including new synthetic tests for `MaterialVectorParameterValues` slot-order extraction and rollout, `apply_part_vector_overrides` and `DEFAULT_WEAPON_INK_STRENGTH`, and `diffuse_scale = 0.50` HDR extraction).
- **Automated GPU tests (`anim::gpu` ignored suite, single-threaded, `cargo test -p ow-host --locked -j 8 --lib`):**
  - `9 passed; 0 failed` (`0` `wgpu` validation errors, including `master_gun_gpu_emissive_mask_view_space_reflect_and_hdr_chrome_calibration` verifying `p_NormalScopesEmissive.b` fire glow masking, missing-normal guard, view-space `P_SimpleReflect` center vs border lookup, and `diffuse_scale = 0.50` on HDR chrome).
- **Leak and decision checks:**
  - `python tools/leak_gate.py` and `python tools/decisions_index.py --root . --check --baseline origin/main`: clean.
- **Visual and real-game parity:** deferred to Runner R visual proof and unverified in the running game.

### Sensitive files touched

None.
