## 2026-12-31: Wave 7 — `Mat_VolumetricEnvironment` SM3 translucent blend parity and `"Diffuse and Specular"` Health Vial texture resolution

AI-assisted (Antigravity / Gemini 4 Neon).

## Context

Live GPU visual audits in Wave 6 and Wave 7A uncovered two distinct material-pipeline parity defects:

1. **`Glacial_P` `ref_03` Dropship glowing cream-white arch** (`crates/ow-host/src/material.rs`):
   - Exact ray-picking on `Glacial_P` `DrawPlan` at the `ref_03` camera pixel (`(525, 224)`) identified three
     overlapping `FX_Shared_Mesh.Meshes.Volumetric_Spotlight_Modulate_Smesh` cones behind the Dropship's
     thrusters using `Env_Hyperion.Materials.Mat_VolumetricEnvironment_Yellow_INST` (parent
     `FX_ENV_Lights.Materials.Mat_VolumetricEnvironment`, cooked `BLEND_Translucent`).
   - An older pre-SM3 heuristic in `material.rs` unconditionally overrode `info.blend = Blend::Additive` for
     `Mat_VolumetricEnvironment`. Once real compiled SM3 shaders were bound (`sm3_runtime.rs`), `Blend::Additive`
     ran the cooked `BLEND_Translucent` shader under `BlendFactor::One + BlendFactor::One` (ignoring `oC0.a`
     fade opacity), blowing out the overlapping cones to a solid flat cream-white `(216, 211, 212)` arch
     where real BL2 (`ref_03_final.png`) renders dark shadowed geometry.
2. **Dr. Zed's Meds Vendor `Health Now!` 3D thumbnail rendered solid untextured white** (`crates/ow-host/src/material.rs`):
   - Live inspection of `Startup.upk` `Prop_Pickups.Materials.Mati_HealthVial` (`Mat_HealthVial`) showed that
     its diffuse texture (`Prop_Pickups.Textures.HealthVial_Dif`) is bound under the UE3 parameter name
     `"Diffuse and Specular"` (diffuse RGB + specular mask in A).
   - `is_non_diffuse_parameter` rejected `"Diffuse and Specular"` because it contains the substring `"specular"`,
     leaving `resolve_skinned_material_meta`'s `diffuse` list empty in `Sanctuary_P` and causing
     `assemble_gear_visual_with_cache` to fall back to an untextured solid white material.

## Decision

1. **`volumetric_env_effective_blend` (`crates/ow-host/src/material.rs`):**
   - Preserve the material's cooked `Blend::Translucent` whenever a live SM3 shader GUID is present
     (`sm3_material_id.is_some() || sm3_base_material_id.is_some()`), so `render/renderer.rs`'s existing
     `TwaBatchAction::KeepSm3Only` path runs `Sm3PassKind::Translucent` with `ALPHA_BLENDING` honoring `oC0.a`.
   - Retain the `Blend::Additive` approximation only on the pre-SM3 fallback path when no SM3 GUID is attached.
2. **Combined `"Diffuse and Specular"` parameter support (`crates/ow-host/src/material.rs`):**
   - Update `is_non_diffuse_parameter` to accept combined diffuse+specular parameter names that explicitly
     contain `"diffuse"` / `"albedo"` (and no pure normal/bump/mask/emissive/lightmap/cubemap tags).
   - In `resolve_skinned_material_meta`, when `diffuse` is empty after `CHANNEL_NAMES` lookup, populate it
     deterministically from `named_textures` entries accepted by `diffuse_parameter_priority` (leaving
     `draw.rs` `CHANNEL_NAMES` untouched for `prepare_level.py` parity).

## Verification

- **Synthetic unit tests (`crates/ow-host/src/material.rs`):**
  - `material::tests::wave7_volumetric_env_preserves_translucent_blend_when_sm3_present`
  - `material::tests::wave7_diffuse_and_specular_parameter_resolves_as_diffuse_albedo`
- **Live GPU visual re-verification (`local/scratch/wave7_after/`):**
  - `01_glacial_ref03.png` (Dropship belly arch compared against `local/realgame/oracle_v3_passes/ref_03_final.png`)
  - `02_vendor_health_end.png` (Dr. Zed's Meds Vendor `Health Now!` 3D vial thumbnail with `HealthVial_Dif` red/steel texture)
- **UNVERIFIED:** Pre-SM3 fallback additive approximation for `Mat_VolumetricEnvironment` when no SM3 shader is present.
