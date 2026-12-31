use super::*;

/// Legacy chromaticity heuristic retained only for unit-test comparison; production BasePass
/// lighting uses exact `Sun::dominant_lightmap_tod()` (`D_tod` / `S_tod`).
#[cfg(test)]
pub(super) fn compute_daynight_lightmap_tint(sun_light: [f32; 3], sky_upper: [f32; 3]) -> ([f32; 3], f32) {
    let combined = [0, 1, 2].map(|k| {
        let s = if sun_light[k].is_finite() { sun_light[k].max(0.0) } else { 0.0 };
        let u = if sky_upper[k].is_finite() { sky_upper[k].max(0.0) } else { 0.0 };
        s + u
    });
    let peak = combined[0].max(combined[1]).max(combined[2]);
    if !peak.is_finite() || peak <= 1e-4 {
        return ([1.0, 1.0, 1.0], 0.0);
    }
    let chroma = combined.map(|c| (c / peak).clamp(0.0, 1.0));
    let cool_excess = (chroma[2] - chroma[0]).clamp(0.0, 1.0);
    // Preserve full dynamic range on the dominant channel while pulling neutral baked indirect
    // lightmaps toward the live twilight chromaticity, keeping R >= 0.38 and G >= 0.66 with
    // neutral energy_scale on blue so twilight sky shifts from purple-blue to crisp arctic
    // cerulean-cyan and shadowed indoor walls stay neutral slate-steel (UNVERIFIED).
    let energy_scale = 1.0 - 0.14 * cool_excess;
    let tint = [
        ((0.38 + 0.62 * chroma[0]) * energy_scale).clamp(0.38, 1.0),
        ((0.66 + 0.34 * chroma[1]) * energy_scale).clamp(0.66, 1.0),
        ((0.05 + 0.95 * chroma[2]) * energy_scale).clamp(0.05, 1.0),
    ];
    let sky_twilight = (cool_excess * 0.88).clamp(0.0, 1.0);
    (tint, sky_twilight)
}

/// Packs vertex buffer 2 (`VERTEX_LIGHT_BYTES = 16` per vertex: `[s0_bgra, s1_bgra, override_bgra, flags_and_shadow1d]`)
/// directly into `out` (whose length must equal `count * 16`).
/// `flags_and_shadow1d` packs bit 0 = `has_vcolor`, bit 1 = `has_shadow_1d`, bits 16..31 = 16-bit `ShadowMap1D`.
pub(super) fn pack_vertex_light_stream_with_shadow_into(
    samples: Option<&[[u8; 8]]>,
    override_colors: Option<&[[u8; 4]]>,
    shadow_1d: Option<&[f32]>,
    out: &mut [u8],
) {
    for (i, dst) in out.chunks_exact_mut(VERTEX_LIGHT_BYTES as usize).enumerate() {
        let s = samples.and_then(|arr| arr.get(i)).copied().unwrap_or([0u8; 8]);
        let (ov, mut word) = match override_colors.and_then(|arr| arr.get(i)) {
            Some(&bgra) => (bgra, 1u32),
            None => ([255u8, 255, 255, 255], 0u32),
        };
        if let Some(&vis_raw) = shadow_1d.and_then(|arr| arr.get(i)) {
            let vis = if vis_raw.is_finite() { vis_raw.clamp(0.0, 1.0) } else { 1.0 };
            let q16 = (vis * 65535.0).round() as u32;
            word |= 2u32 | (q16 << 16);
        }
        dst[0..8].copy_from_slice(&s);
        dst[8..12].copy_from_slice(&ov);
        dst[12..16].copy_from_slice(&word.to_le_bytes());
    }
}

/// Packs vertex buffer 2 (`VERTEX_LIGHT_BYTES = 16` per vertex: `[s0_bgra, s1_bgra, override_bgra, has_vcolor]`)
/// directly into `out` (whose length must equal `count * 16`).
#[cfg(test)]
pub(super) fn pack_vertex_light_stream_into(
    samples: Option<&[[u8; 8]]>,
    override_colors: Option<&[[u8; 4]]>,
    out: &mut [u8],
) {
    pack_vertex_light_stream_with_shadow_into(samples, override_colors, None, out);
}

/// Packs vertex buffer 2 (`VERTEX_LIGHT_BYTES = 16` per vertex: `[s0_bgra, s1_bgra, override_bgra, has_vcolor]`)
/// whenever a [`crate::draw::LightingSlot`] carries per-vertex `FLightMap1D` samples and/or per-instance
/// `OverrideVertexColors`. Returns `None` when neither stream is present or both are empty.
#[cfg(test)]
pub(super) fn pack_vertex_light_stream(
    samples: Option<&[[u8; 8]]>,
    override_colors: Option<&[[u8; 4]]>,
) -> Option<Vec<u8>> {
    let count = samples
        .map_or(0, |s| s.len())
        .max(override_colors.map_or(0, |c| c.len()));
    if count == 0 {
        return None;
    }
    let mut bytes = vec![0u8; count * (VERTEX_LIGHT_BYTES as usize)];
    pack_vertex_light_stream_into(samples, override_colors, &mut bytes);
    Some(bytes)
}

/// Packs one [`MeshData`]'s vertices directly into `out` (byte-identical to [`MeshData::vertex_bytes`]).
pub(super) fn pack_mesh_vertices_into(mesh: &MeshData, out: &mut [u8]) {
    let tangents = crate::draw::compute_mesh_vertex_tangents(&mesh.vertices, &mesh.indices);
    for ((v, t), dst) in mesh
        .vertices
        .iter()
        .zip(tangents.iter())
        .zip(out.chunks_exact_mut(VERTEX_BYTES))
    {
        dst[0..4].copy_from_slice(&v.position[0].to_le_bytes());
        dst[4..8].copy_from_slice(&v.position[1].to_le_bytes());
        dst[8..12].copy_from_slice(&v.position[2].to_le_bytes());
        dst[12..16].copy_from_slice(&v.normal[0].to_le_bytes());
        dst[16..20].copy_from_slice(&v.normal[1].to_le_bytes());
        dst[20..24].copy_from_slice(&v.normal[2].to_le_bytes());
        dst[24..28].copy_from_slice(&v.uv[0].to_le_bytes());
        dst[28..32].copy_from_slice(&v.uv[1].to_le_bytes());
        dst[32..36].copy_from_slice(&v.lightmap_uv[0].to_le_bytes());
        dst[36..40].copy_from_slice(&v.lightmap_uv[1].to_le_bytes());
        dst[40..44].copy_from_slice(&t[0].to_le_bytes());
        dst[44..48].copy_from_slice(&t[1].to_le_bytes());
        dst[48..52].copy_from_slice(&t[2].to_le_bytes());
        dst[52..56].copy_from_slice(&t[3].to_le_bytes());
    }
}

/// Packs one [`MeshData`]'s little-endian `u32` indices directly into `out` (byte-identical to
/// [`MeshData::index_bytes`]).
pub(super) fn pack_mesh_indices_into(mesh: &MeshData, out: &mut [u8]) {
    for (&idx, dst) in mesh.indices.iter().zip(out.chunks_exact_mut(4)) {
        dst.copy_from_slice(&idx.to_le_bytes());
    }
}

/// CPU mirror of the exact compiled D3D9 quadratic SkyLight hemisphere (`fs_main`):
/// `w_up = (0.5 * n.z + 0.5)^2`, `w_down = (0.5 - 0.5 * n.z)^2`.
#[cfg(test)]
pub(super) fn eval_quadratic_skylight(nz: f32, sky_upper: [f32; 3], sky_lower: [f32; 3]) -> [f32; 3] {
    let n_up = 0.5 * nz + 0.5;
    let n_down = 0.5 - 0.5 * nz;
    let w_up = n_up * n_up;
    let w_down = n_down * n_down;
    [
        w_up * sky_upper[0] + w_down * sky_lower[0],
        w_up * sky_upper[1] + w_down * sky_lower[1],
        w_up * sky_upper[2] + w_down * sky_lower[2],
    ]
}

/// CPU mirror of the exact compiled BL2 directional lightmap equation (`fs_main`):
/// `lm = (c0_lin + c1_lin * lightmap_tint) * saturate(n_tangent_z^2)`.
#[cfg(test)]
pub(super) fn eval_directional_lightmap(
    c0_lin: [f32; 3],
    c1_lin: [f32; 3],
    lightmap_tint: [f32; 3],
    n_tangent_z: f32,
) -> [f32; 3] {
    let w = (n_tangent_z * n_tangent_z).clamp(0.0, 1.0);
    [
        (c0_lin[0] + c1_lin[0] * lightmap_tint[0]) * w,
        (c0_lin[1] + c1_lin[1] * lightmap_tint[1]) * w,
        (c0_lin[2] + c1_lin[2] * lightmap_tint[2]) * w,
    ]
}

/// CPU mirror of the WGSL post-exposure twilight shaded-indoor slate-blue guard (`fs_main`) for
/// deterministic unit verification (**UNVERIFIED** host visual approximation).
#[cfg(test)]
pub(super) fn apply_twilight_shadow_slate_guard(
    indirect: [f32; 3],
    lightmap_tint: [f32; 3],
    exposure: f32,
) -> [f32; 3] {
    apply_twilight_shadow_slate_guard_with_occlusion(indirect, lightmap_tint, exposure, false)
}

#[cfg(test)]
pub(super) fn apply_twilight_shadow_slate_guard_with_occlusion(
    indirect: [f32; 3],
    lightmap_tint: [f32; 3],
    exposure: f32,
    sun_occluded: bool,
) -> [f32; 3] {
    apply_twilight_shadow_slate_guard_with_fog(indirect, lightmap_tint, exposure, sun_occluded, [0.0, 0.0, 0.0])
}

/// CPU mirror of the WGSL twilight/sunrise cyan-chromaticity slate guard (`fs_main`, **UNVERIFIED**).
#[cfg(test)]
pub(super) fn apply_twilight_shadow_slate_guard_with_fog(
    indirect: [f32; 3],
    lightmap_tint: [f32; 3],
    exposure: f32,
    sun_occluded: bool,
    map_fog_color: [f32; 3],
) -> [f32; 3] {
    let map_hdr_blue_fog = smoothstep_f32(0.60, 1.40, map_fog_color[2] - map_fog_color[0].max(map_fog_color[1]));
    let tint_cool = (lightmap_tint[2] - lightmap_tint[0]).clamp(0.0, 1.0);
    let cyan_baked_occ = sun_occluded && map_hdr_blue_fog > 0.05 && indirect[2] > indirect[0] * 2.0;
    if !(tint_cool > 0.05 || cyan_baked_occ) || indirect[2] <= indirect[0] {
        return indirect;
    }
    let exp_ind = [indirect[0] * exposure, indirect[1] * exposure, indirect[2] * exposure];
    let ind_peak = exp_ind[0].max(exp_ind[1]).max(exp_ind[2]);
    let shade_w = 1.0 - smoothstep_f32(0.10, 0.24, ind_peak);
    let base_excess = (exp_ind[2] - exp_ind[1]) / ind_peak.max(1e-4)
        - if sun_occluded { 0.08 } else { 0.38 };
    let indigo_excess = smoothstep_f32(0.10, 0.34, base_excess);
    let guard_w = shade_w.max(indigo_excess).clamp(0.0, 1.0);
    if guard_w <= 0.0 {
        return indirect;
    }
    let min_r = indirect[2] * if sun_occluded { 0.66 } else { 0.40 };
    let safe_r = indirect[0].max(min_r);
    let min_g = safe_r + if sun_occluded { 0.55 } else { 0.80 } * (indirect[2] - safe_r);
    let safe_g = indirect[1].max(min_g);
    [
        indirect[0] + (safe_r - indirect[0]) * guard_w,
        indirect[1] + (safe_g - indirect[1]) * guard_w,
        indirect[2],
    ]
}

/// CPU mirror of the WGSL bounded indirect sky-hemisphere fill floor for `sun_occluded`
/// tunnel/archway surfaces on HDR-blue height-fog maps (`fs_main`, **UNVERIFIED**).
#[cfg(test)]
pub(super) fn apply_sun_occluded_sky_fill_floor(
    indirect: [f32; 3],
    sky_hemi: [f32; 3],
    n_tangent_z: f32,
    sun_occluded: bool,
    map_fog_color: [f32; 3],
) -> [f32; 3] {
    let map_hdr_blue_fog = smoothstep_f32(0.60, 1.40, map_fog_color[2] - map_fog_color[0].max(map_fog_color[1]));
    if !sun_occluded || map_hdr_blue_fog <= 0.0 {
        return indirect;
    }
    let sky_hemi_luma = 0.299 * sky_hemi[0] + 0.587 * sky_hemi[1] + 0.114 * sky_hemi[2];
    let hemi_normal_mod = 0.55 + 0.45 * (n_tangent_z * n_tangent_z).clamp(0.0, 1.0);
    [0, 1, 2].map(|k| {
        let sky_neutral = sky_hemi[k] + (sky_hemi_luma - sky_hemi[k]) * 0.60;
        let fill_floor = (sky_neutral * 0.25).min(0.055) * hemi_normal_mod * map_hdr_blue_fog;
        indirect[k].max(fill_floor)
    })
}

/// CPU mirror of the WGSL near-range HDR-blue height-fog guard (`fs_main`), returning
/// `(fog_rgb, fog_factor, hdr_blue_fog, fog_guard)` (**UNVERIFIED** host guard).
#[cfg(test)]
pub(super) fn eval_near_hdr_blue_fog_guard(
    twilight: f32,
    fog_color: [f32; 3],
    raw_fog_factor: f32,
    _exposure: f32,
    is_sun_occluded: bool,
) -> ([f32; 3], f32, f32, f32) {
    let tw = twilight.clamp(0.0, 1.0);
    let hdr_blue_fog = smoothstep_f32(0.60, 1.40, fog_color[2] - fog_color[0].max(fog_color[1]));
    let fog_guard = tw.max(hdr_blue_fog);
    let near_weight = fog_guard * (1.0 - smoothstep_f32(0.04, 0.22, raw_fog_factor));
    let blue_excess = (fog_color[2] - fog_color[0].max(fog_color[1]) * 1.15 - 0.55).max(0.0);
    let near_fog_rgb = [
        fog_color[0] * 0.80,
        fog_color[1] * 0.80,
        (fog_color[2] - blue_excess) * 0.95,
    ];
    let fog_rgb = [0, 1, 2].map(|k| fog_color[k] + (near_fog_rgb[k] - fog_color[k]) * near_weight);
    let atten = if is_sun_occluded { 1.0 + (0.08 - 1.0) * near_weight } else { 1.0 };
    (fog_rgb, raw_fog_factor * atten, hdr_blue_fog, fog_guard)
}

/// CPU mirror of the WGSL `vs_main` gamma-2.2 decode for per-vertex `FLightMap1D` `FColor` samples
/// (`R, G, B` bytes in `0..=255`; **UNVERIFIED** host visual approximation).
#[cfg(test)]
pub(super) fn decode_flightmap1d_fcolor_linear(r: u8, g: u8, b: u8) -> [f32; 3] {
    [
        ow_core::num::pow_f32(f32::from(r) / 255.0, 2.2),
        ow_core::num::pow_f32(f32::from(g) / 255.0, 2.2),
        ow_core::num::pow_f32(f32::from(b) / 255.0, 2.2),
    ]
}

/// CPU mirror of the WGSL chroma-preserving diffuse highlight soft-shoulder (`fs_main`) for
/// deterministic unit verification (**UNVERIFIED** host visual approximation).
#[cfg(test)]
pub(super) fn eval_diffuse_highlight_shoulder(diffuse_lit: [f32; 3]) -> [f32; 3] {
    let diff_luma = linear_luma(diffuse_lit);
    if diff_luma > 0.36 {
        let excess = diff_luma - 0.36;
        let shoulder = 0.36 + excess / (1.0 + excess / 0.12);
        let scale = shoulder / diff_luma;
        [diffuse_lit[0] * scale, diffuse_lit[1] * scale, diffuse_lit[2] * scale]
    } else {
        diffuse_lit
    }
}

/// Hermite smoothstep in `0.0..=1.0`.
pub(super) fn smoothstep_f32(edge0: f32, edge1: f32, x: f32) -> f32 {
    if !x.is_finite() || edge1 <= edge0 {
        return 0.0;
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Normalizes a sky `Time_of_Day` value into the `[0.0, 1.0]` strip column coordinate (`t mod 256 / 256`).
pub(super) fn normalize_sky_time_column(time_of_day: f32) -> Option<f32> {
    if !time_of_day.is_finite() {
        return None;
    }
    let wrapped = time_of_day.rem_euclid(SKY_TIME_AXIS);
    let col = (wrapped / SKY_TIME_AXIS).clamp(0.0, 1.0);
    col.is_finite().then_some(col)
}

/// Pass-isolation debug mode for 1:1 comparison against `ORACLE-LIVE-3` captures
/// (`*_final.png`, `*_nooutline.png`, `*_nopost.png`, `*_nofog_nopost.png`,
/// `*_nodshadow_nofog_nopost.png`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DebugPassMode {
    /// Full pipeline: directional sun shadows, BasePass/DynamicLights, pre-fog `EdgeApply`,
    /// fullscreen `HeightFog`, translucency/sky, and `UberPostProcess` resolve.
    #[default]
    Final,
    /// Disables pre-fog `EdgeApply` comic ink outlines while preserving shadows, fog, and post-process.
    NoOutline,
    /// Disables `EdgeApply` and `UberPostProcess` (linear HDR passthrough) while preserving shadows and fog.
    NoPost,
    /// Disables `HeightFog`, `EdgeApply`, and `UberPostProcess` while preserving directional shadows.
    NoFogNoPost,
    /// Disables directional shadow maps, `HeightFog`, `EdgeApply`, and `UberPostProcess`.
    NoDShadowNoFogNoPost,
}

/// Physically-bounded Pandoran / Arctic-Glacial night-sky aurora borealis ribbon parameters
/// uploaded to the sky-dome shader (`Globals.aurora_primary` / `Globals.aurora_secondary` +
/// `Globals.celestial_a`; **UNVERIFIED** host sky-dome shader tuning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AuroraSkyParams {
    /// Primary linear RGB tint for lower-altitude aurora curtain glow (e.g. emerald-cyan
    /// `[0.18, 0.92, 0.72]`; **UNVERIFIED**).
    pub primary_rgb: [f32; 3],
    /// Secondary linear RGB tint for upper-altitude aurora curtain fade (e.g. violet-magenta
    /// `[0.46, 0.34, 0.96]`; **UNVERIFIED**).
    pub secondary_rgb: [f32; 3],
    /// Curtain drift & harmonic wave phase wrapped into `[0.0, 1.0)` (**UNVERIFIED**).
    pub ribbon_phase: f32,
    /// Aurora emission intensity clamped to `[0.0, 2.0]` (`<= 1e-5` early-skips aurora emission
    /// for bit-identical daytime output; **UNVERIFIED**).
    pub intensity: f32,
}

impl Default for AuroraSkyParams {
    fn default() -> Self {
        Self {
            primary_rgb: crate::daynight::AURORA_GLACIAL_PRIMARY_RGB,
            secondary_rgb: crate::daynight::AURORA_GLACIAL_SECONDARY_RGB,
            ribbon_phase: 0.0,
            intensity: 0.0,
        }
    }
}

impl AuroraSkyParams {
    /// Constructs sanitized [`AuroraSkyParams`] directly from a [`crate::daynight::CelestialSkyState`]
    /// sample (**UNVERIFIED** host sky-dome calibration).
    pub fn from_celestial_sky(sky: &crate::daynight::CelestialSkyState) -> Self {
        Self {
            primary_rgb: sky.aurora_primary_rgb,
            secondary_rgb: sky.aurora_secondary_rgb,
            ribbon_phase: sky.aurora_ribbon_phase,
            intensity: sky.aurora_intensity,
        }
        .sanitized()
    }

    /// Clamps non-finite (`NaN`/`±inf`) and negative values to `0.0`, clamps linear RGB tint
    /// channels to `[0.0, 2.0]`, wraps finite `ribbon_phase` into `[0.0, 1.0)`, and clamps
    /// `intensity` to `[0.0, 2.0]` (**UNVERIFIED**).
    pub fn sanitized(self) -> Self {
        let sanitize_rgb_ch = |v: f32| -> f32 {
            if v.is_finite() && v > 0.0 {
                v.clamp(0.0, 2.0)
            } else {
                0.0
            }
        };
        let ribbon_phase = if self.ribbon_phase.is_finite() {
            let wrapped = self.ribbon_phase.rem_euclid(1.0);
            if wrapped.is_finite() && (0.0..1.0).contains(&wrapped) {
                wrapped
            } else {
                0.0
            }
        } else {
            0.0
        };
        let intensity = if self.intensity.is_finite() && self.intensity > 0.0 {
            self.intensity.clamp(0.0, 2.0)
        } else {
            0.0
        };
        Self {
            primary_rgb: [
                sanitize_rgb_ch(self.primary_rgb[0]),
                sanitize_rgb_ch(self.primary_rgb[1]),
                sanitize_rgb_ch(self.primary_rgb[2]),
            ],
            secondary_rgb: [
                sanitize_rgb_ch(self.secondary_rgb[0]),
                sanitize_rgb_ch(self.secondary_rgb[1]),
                sanitize_rgb_ch(self.secondary_rgb[2]),
            ],
            ribbon_phase,
            intensity,
        }
    }
}

/// Packs a linear RGB aurora ribbon tint (`[0.0, 2.0]` per channel) into 30 bits (`10:10:10`)
/// plus bit 31 = `1u` ("explicit palette present") for `LightBuffer.count.yz` (**UNVERIFIED**).
pub(super) fn pack_aurora_rgb10(rgb: [f32; 3]) -> u32 {
    let ch = |v: f32| -> u32 {
        if v.is_finite() && v > 0.0 {
            ((v.clamp(0.0, 2.0) * (1023.0 / 2.0)).round() as u32).min(1023)
        } else {
            0
        }
    };
    0x8000_0000u32 | ch(rgb[0]) | (ch(rgb[1]) << 10) | (ch(rgb[2]) << 20)
}

/// Optional per-frame live visual tuning overrides for `--live-tune` and runtime diagnostics.
/// Every `None` field leaves the scene's cooked/computed lighting untouched (**UNVERIFIED**).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveRenderOverrides {
    pub sun_direction: Option<[f32; 3]>,
    pub sun_intensity_scale: Option<f32>,
    pub sun_color_rgb: Option<[f32; 3]>,
    pub shadow_strength: Option<f32>,
    pub shadow_bias: Option<f32>,
    pub fog_density_scale: Option<f32>,
    pub fog_color_rgb: Option<[f32; 3]>,
    pub sky_tint_rgb: Option<[f32; 3]>,
    pub aurora_intensity: Option<f32>,
    pub star_visibility: Option<f32>,
    pub cloud_brightness: Option<f32>,
}

/// Computes a texel-snapped orthographic directional shadow-map view-projection matrix (standard
/// `wgpu` NDC depth `[0, 1]` where `0` is closest to the sun and `1` is farthest) centered ahead of
/// the camera along `cam_forward` (**UNVERIFIED** host rendering math).
///
/// Returns `None` if `sun_toward` is non-finite, zero, or at/below the horizon (`z <= 0.02`).
pub(super) fn compute_directional_shadow_vp(
    sun_toward: [f32; 3],
    eye: [f32; 3],
    cam_forward: [f64; 3],
    shadow_dim: u32,
) -> Option<Mat4> {
    if !sun_toward.iter().all(|v| v.is_finite())
        || !eye.iter().all(|v| v.is_finite())
        || !cam_forward.iter().all(|v| v.is_finite())
        || shadow_dim == 0
    {
        return None;
    }
    let sx = f64::from(sun_toward[0]);
    let sy = f64::from(sun_toward[1]);
    let sz = f64::from(sun_toward[2]);
    let s_len_sq = sx * sx + sy * sy + sz * sz;
    if !s_len_sq.is_finite() || s_len_sq <= 1e-10 {
        return None;
    }
    let inv_s = 1.0 / sqrt_f64(s_len_sq);
    let sun_u = [sx * inv_s, sy * inv_s, sz * inv_s];
    if sun_u[2] <= 0.02 {
        return None;
    }
    // Light rays travel along `-sun_u` (into shadow map +Z).
    let fwd = [-sun_u[0], -sun_u[1], -sun_u[2]];
    let up_ref = if fwd[2].abs() < 0.99 {
        [0.0_f64, 0.0, 1.0]
    } else {
        [1.0_f64, 0.0, 0.0]
    };
    let cross = |a: [f64; 3], b: [f64; 3]| -> [f64; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let dot3 = |a: [f64; 3], b: [f64; 3]| -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] };
    let r_raw = cross(up_ref, fwd);
    let r_len = sqrt_f64(dot3(r_raw, r_raw));
    if !r_len.is_finite() || r_len <= 1e-10 {
        return None;
    }
    let right = [r_raw[0] / r_len, r_raw[1] / r_len, r_raw[2] / r_len];
    let up = cross(fwd, right);

    let fwd_off = f64::from(DIRECTIONAL_SHADOW_FORWARD_OFFSET_UU);
    let focus = [
        f64::from(eye[0]) + cam_forward[0] * fwd_off,
        f64::from(eye[1]) + cam_forward[1] * fwd_off,
        f64::from(eye[2]) + cam_forward[2] * fwd_off,
    ];
    let half_ext = f64::from(DIRECTIONAL_SHADOW_HALF_EXTENT_UU);
    let depth_half = f64::from(DIRECTIONAL_SHADOW_DEPTH_HALF_UU);
    let texel = (2.0 * half_ext) / f64::from(shadow_dim);

    let fx = (dot3(focus, right) / texel).floor() * texel;
    let fy = (dot3(focus, up) / texel).floor() * texel;
    let fz = dot3(focus, fwd);

    let inv_r = 1.0 / half_ext;
    let inv_2z = 1.0 / (2.0 * depth_half);
    let mat = Mat4 {
        cols: [
            [(right[0] * inv_r) as f32, (up[0] * inv_r) as f32, (fwd[0] * inv_2z) as f32, 0.0],
            [(right[1] * inv_r) as f32, (up[1] * inv_r) as f32, (fwd[1] * inv_2z) as f32, 0.0],
            [(right[2] * inv_r) as f32, (up[2] * inv_r) as f32, (fwd[2] * inv_2z) as f32, 0.0],
            [(-fx * inv_r) as f32, (-fy * inv_r) as f32, (-(fz - depth_half) * inv_2z) as f32, 1.0],
        ],
    };
    mat.is_finite().then_some(mat)
}

/// Inverts a column-major 4x4 matrix in `f64` via partial-pivoted Gauss-Jordan elimination.
/// Returns `None` if singular or non-finite.
pub(super) fn invert_mat4_f64(m: &Mat4) -> Option<Mat4> {
    if !m.is_finite() {
        return None;
    }
    // Build augmented [A | I] in row-major order (m.cols[col][row]).
    let mut aug = [[0.0_f64; 8]; 4];
    for r in 0..4 {
        for c in 0..4 {
            aug[r][c] = f64::from(m.cols[c][r]);
        }
        aug[r][4 + r] = 1.0;
    }
    for col in 0..4 {
        let mut pivot = col;
        let mut best = aug[col][col].abs();
        for r in (col + 1)..4 {
            let v = aug[r][col].abs();
            if v > best {
                best = v;
                pivot = r;
            }
        }
        if !best.is_finite() || best <= 1e-18 {
            return None;
        }
        if pivot != col {
            aug.swap(col, pivot);
        }
        let inv_diag = 1.0 / aug[col][col];
        for j in 0..8 {
            aug[col][j] *= inv_diag;
        }
        for r in 0..4 {
            if r == col {
                continue;
            }
            let f = aug[r][col];
            if f != 0.0 {
                for j in 0..8 {
                    aug[r][j] -= f * aug[col][j];
                }
            }
        }
    }
    let mut cols = [[0.0_f32; 4]; 4];
    for r in 0..4 {
        for c in 0..4 {
            let v = aug[r][4 + c] as f32;
            if !v.is_finite() {
                return None;
            }
            cols[c][r] = v;
        }
    }
    Some(Mat4 { cols })
}

thread_local! {
    /// Per-frame distance-fog dissolve parameters `[fog_start_uu, fog_density_per_uu, fog_max_opacity]`
    /// populated by [`height_fog_uniform_bytes`] and consumed by world [`edge_apply_uniform_bytes`]
    /// on the same frame so `EDGE_APPLY_SHADER` dissolves distant silhouettes smoothly into dense
    /// HeightFog without modifying `renderer.rs` call sites (**UNVERIFIED**).
    static PENDING_EDGE_FOG_DISSOLVE: std::cell::Cell<[f32; 3]> = const { std::cell::Cell::new([0.0, 0.0, 0.0]) };
}

/// Evaluates an effective horizontal distance-fog decay rate `(fog_start_uu, fog_density_per_uu, fog_max_opacity)`
/// for a single HeightFog layer at camera altitude `eye_z` (**UNVERIFIED**).
fn eval_edge_fog_layer(
    eye_z: f32,
    start: f32,
    end: f32,
    max_opacity: f32,
    density: f32,
    height: f32,
    height_falloff: f32,
    extinction_distance: f32,
    is_slab: bool,
    raw_ue3_units: bool,
) -> [f32; 3] {
    let max_op = if max_opacity.is_finite() { max_opacity.clamp(0.0, 1.0) } else { 0.0 };
    if max_op <= 1e-4 {
        return [0.0, 0.0, 0.0];
    }
    let start_uu = if start.is_finite() && start > 0.0 { start } else { 0.0 };
    let dens = if density.is_finite() && density > 0.0 { density } else { 0.0 };
    let k_eff = if is_slab {
        let mut k = if dens > 0.0 {
            -(ow_core::num::ln_f64(f64::from((1.0 - dens.min(0.999_999)).max(1e-6))) as f32)
        } else {
            0.0
        };
        if extinction_distance.is_finite() && extinction_distance > 1.0 && extinction_distance < 1.0e6 {
            k = k.max(3.0 / extinction_distance);
        }
        k
    } else if dens > 0.0 {
        let h = if height.is_finite() { height } else { 0.0 };
        let hf = if height_falloff.is_finite() && height_falloff > 0.0 { height_falloff } else { 0.0 };
        if raw_ue3_units {
            // Matches `eval_exp_fog_t` (`raw_ue3_units = true`) horizontal ray:
            // `exp2(-d_eff * d_cam * ln(2)) = exp(-d_eff * d_cam * ln(2)^2)`.
            let d0 = dens * 0.001;
            let hf_u = hf * 0.001;
            let d_cam = d0
                * (ow_core::num::pow_f64(2.0, f64::from(-(hf_u * (eye_z - h)).clamp(-20.0, 20.0)))
                    as f32);
            d_cam * 0.480_453_01
        } else {
            let d_cam = dens
                * (ow_core::num::exp_f64(f64::from(-(hf * (eye_z - h)).clamp(-20.0, 20.0))) as f32);
            d_cam
        }
    } else if end.is_finite() && end > start_uu + 1.0 {
        // Synthetic linear fog fallback: ~95% dissolved by `end`.
        3.0 / (end - start_uu)
    } else {
        0.0
    };
    if !k_eff.is_finite() || k_eff <= 1e-8 {
        return [0.0, 0.0, 0.0];
    }
    [start_uu, k_eff, max_op]
}

/// Computes the combined HeightFog ink-dissolve descriptor `[fog_start_uu, fog_density_per_uu, fog_max_opacity]`
/// for [`EDGE_APPLY_SHADER`] at camera altitude `eye_z` from `lighting.fog` (**UNVERIFIED**).
pub fn compute_edge_fog_dissolve(eye_z: f32, lighting: &Lighting) -> [f32; 3] {
    let fog = lighting.fog.sanitized();
    let eye_z_safe = if eye_z.is_finite() { eye_z } else { 0.0 };
    let raw_ue3 = fog.has_scene_fog;
    let (l1, sec_layer) = if fog.has_scene_fog {
        match fog.bl2_active_fog {
            Some(l1) => (
                eval_edge_fog_layer(
                    eye_z_safe,
                    l1.start,
                    l1.start + 25_000.0,
                    l1.max_opacity,
                    l1.density,
                    l1.height,
                    l1.height_falloff,
                    l1.extinction_distance,
                    l1.is_slab,
                    raw_ue3,
                ),
                fog.bl2_active_fog2,
            ),
            None => ([0.0, 0.0, 0.0], None),
        }
    } else {
        (
            eval_edge_fog_layer(
                eye_z_safe,
                fog.start,
                fog.end,
                fog.max_opacity,
                fog.density,
                fog.height,
                fog.height_falloff,
                fog.extinction_distance,
                fog.is_slab,
                raw_ue3,
            ),
            fog.secondary,
        )
    };
    let l2 = match sec_layer {
        Some(s) if s.max_opacity > 0.0 => eval_edge_fog_layer(
            eye_z_safe,
            s.start,
            s.start + 25_000.0,
            s.max_opacity,
            s.density,
            s.height,
            s.height_falloff,
            s.extinction_distance,
            s.is_slab,
            raw_ue3,
        ),
        _ => [0.0, 0.0, 0.0],
    };
    match (l1[1] > 1e-8 && l1[2] > 1e-4, l2[1] > 1e-8 && l2[2] > 1e-4) {
        (false, false) => [0.0, 0.0, 0.0],
        (true, false) => l1,
        (false, true) => l2,
        (true, true) => [
            l1[0].min(l2[0]),
            (l1[1] + l2[1]).min(1.0),
            (1.0 - (1.0 - l1[2]) * (1.0 - l2[2])).clamp(0.0, 1.0),
        ],
    }
}

/// Packs the 32-byte `EdgeApplyUniforms` uniform buffer with explicit HeightFog ink-dissolve
/// parameters `[fog_start_uu, fog_density_per_uu, fog_max_opacity]` and optional 4-tap cardinal
/// fast mode (`fast_4tap`; **UNVERIFIED**).
pub fn edge_apply_uniform_bytes_ex(
    width: u32,
    height: u32,
    near_plane: f32,
    is_foreground: bool,
    strength: f32,
    fog_dissolve: [f32; 3],
    fast_4tap: bool,
) -> [u8; EDGE_APPLY_UNIFORM_BYTES as usize] {
    let mut mode_bits = 0u32;
    if is_foreground {
        mode_bits |= 1u32;
    }
    if fast_4tap {
        mode_bits |= 2u32;
    }
    let fog_start = if !is_foreground && fog_dissolve[0].is_finite() && fog_dissolve[0] > 0.0 {
        fog_dissolve[0]
    } else {
        0.0
    };
    let fog_k = if !is_foreground && fog_dissolve[1].is_finite() && fog_dissolve[1] > 0.0 {
        fog_dissolve[1]
    } else {
        0.0
    };
    let fog_max = if !is_foreground && fog_dissolve[2].is_finite() {
        fog_dissolve[2].clamp(0.0, 1.0)
    } else {
        0.0
    };
    let floats: [f32; 8] = [
        width as f32,
        height as f32,
        if near_plane.is_finite() && near_plane > 0.0 { near_plane } else { crate::camera::NEAR },
        mode_bits as f32,
        if strength.is_finite() { strength.clamp(0.0, 1.0) } else { 0.0 },
        fog_start,
        fog_k,
        fog_max,
    ];
    let mut out = [0u8; EDGE_APPLY_UNIFORM_BYTES as usize];
    for (i, v) in floats.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

/// Packs the 32-byte `EdgeApplyUniforms` uniform buffer (`width, height, near_plane, mode`, `strength`
/// plus per-frame HeightFog dissolve parameters when `!is_foreground`).
pub(super) fn edge_apply_uniform_bytes(
    width: u32,
    height: u32,
    near_plane: f32,
    is_foreground: bool,
    strength: f32,
) -> [u8; EDGE_APPLY_UNIFORM_BYTES as usize] {
    let fog_dissolve = if is_foreground {
        [0.0, 0.0, 0.0]
    } else {
        PENDING_EDGE_FOG_DISSOLVE.with(|c| c.replace([0.0, 0.0, 0.0]))
    };
    edge_apply_uniform_bytes_ex(width, height, near_plane, is_foreground, strength, fog_dissolve, false)
}

/// Writes a column-major 4x4 matrix directly into a stack byte buffer at `*pos` (zero heap alloc).
#[inline]
fn write_mat4_bytes(m: &Mat4, out: &mut [u8], pos: &mut usize) {
    for col in &m.cols {
        for &v in col {
            out[*pos..*pos + 4].copy_from_slice(&v.to_le_bytes());
            *pos += 4;
        }
    }
}

/// Writes `vec4<f32>` rows directly into a stack byte buffer at `*pos` (zero heap alloc).
#[inline]
fn write_rows_bytes<const N: usize>(rows: &[[f32; 4]; N], out: &mut [u8], pos: &mut usize) {
    for row in rows {
        for &v in row {
            out[*pos..*pos + 4].copy_from_slice(&v.to_le_bytes());
            *pos += 4;
        }
    }
}

/// Exact bit-level equality for two [`Sm3FrameUniforms`] snapshots so steady-state frames can skip
/// redundant per-batch `Sm3RuntimeScene::update_uniforms` constant repacking with zero precision
/// drift (`UNVERIFIED` host hot-path optimization).
pub(super) fn sm3_frame_bits_eq(a: &Sm3FrameUniforms, b: &Sm3FrameUniforms) -> bool {
    let mat_eq = |x: &Mat4, y: &Mat4| -> bool {
        for c in 0..4 {
            for r in 0..4 {
                if x.cols[c][r].to_bits() != y.cols[c][r].to_bits() {
                    return false;
                }
            }
        }
        true
    };
    let vec3_eq = |x: [f32; 3], y: [f32; 3]| -> bool {
        x[0].to_bits() == y[0].to_bits()
            && x[1].to_bits() == y[1].to_bits()
            && x[2].to_bits() == y[2].to_bits()
    };
    let opt_f32_eq = |x: Option<f32>, y: Option<f32>| -> bool {
        match (x, y) {
            (Some(xv), Some(yv)) => xv.to_bits() == yv.to_bits(),
            (None, None) => true,
            _ => false,
        }
    };
    let opt_vec3_eq = |x: Option<[f32; 3]>, y: Option<[f32; 3]>| -> bool {
        match (x, y) {
            (Some(xv), Some(yv)) => vec3_eq(xv, yv),
            (None, None) => true,
            _ => false,
        }
    };
    a.viewport_size == b.viewport_size
        && a.near_plane.to_bits() == b.near_plane.to_bits()
        && a.exposure.to_bits() == b.exposure.to_bits()
        && a.time_sec.to_bits() == b.time_sec.to_bits()
        && a.receive_dynamic_shadows == b.receive_dynamic_shadows
        && vec3_eq(a.camera_pos, b.camera_pos)
        && vec3_eq(a.sun_dir, b.sun_dir)
        && vec3_eq(a.sun_color, b.sun_color)
        && vec3_eq(a.sky_upper, b.sky_upper)
        && vec3_eq(a.sky_lower, b.sky_lower)
        && vec3_eq(a.raw_sky_upper, b.raw_sky_upper)
        && vec3_eq(a.raw_sky_lower, b.raw_sky_lower)
        && vec3_eq(a.lightmap_tint, b.lightmap_tint)
        && vec3_eq(a.tod_specular_tint, b.tod_specular_tint)
        && vec3_eq(a.sdf_shadow_params, b.sdf_shadow_params)
        && vec3_eq(a.rim_color, b.rim_color)
        && opt_f32_eq(a.sky_time_of_day_override, b.sky_time_of_day_override)
        && opt_f32_eq(a.sky_brightness_override, b.sky_brightness_override)
        && opt_f32_eq(a.cloud_brightness_override, b.cloud_brightness_override)
        && opt_f32_eq(a.cloud_cap_opacity_override, b.cloud_cap_opacity_override)
        && opt_f32_eq(a.sun_spot_brightness_override, b.sun_spot_brightness_override)
        && opt_f32_eq(a.enable_aurora_override, b.enable_aurora_override)
        && opt_vec3_eq(
            a.sky_horizon_color_multiplier_override,
            b.sky_horizon_color_multiplier_override,
        )
        && mat_eq(&a.view_proj, &b.view_proj)
        && mat_eq(&a.inv_view_proj, &b.inv_view_proj)
}

/// Packs the 208-byte `HeightFogUniforms` uniform buffer for fullscreen Pass 4.
/// When `lighting.fog.has_scene_fog` is set, packs the exact BL2 cooked `bEnabled = true`
/// fog slabs (`bl2_active_fog`, `bl2_active_fog2`); otherwise packs synthetic `FogParams` fields.
#[allow(clippy::too_many_arguments)]
pub(super) fn height_fog_uniform_bytes(
    inv_view_proj: &Mat4,
    eye: [f32; 3],
    cam_fwd: [f32; 3],
    size: (u32, u32),
    near_plane: f32,
    lighting: &Lighting,
) -> [u8; HEIGHT_FOG_UNIFORM_BYTES as usize] {
    let fog = lighting.fog.sanitized();
    let eye = if eye.iter().all(|c| c.is_finite()) { eye } else { [0.0; 3] };
    // Apply automatic HeightFog ink dissolve for cooked BL2 scene fog maps (`has_scene_fog`),
    // preserving synthetic P0-D5 post-fog ink tests that use un-cooked `FogParams` (`UNVERIFIED`).
    let edge_fog = if fog.has_scene_fog {
        compute_edge_fog_dissolve(eye[2], lighting)
    } else {
        [0.0, 0.0, 0.0]
    };
    PENDING_EDGE_FOG_DISSOLVE.with(|c| c.set(edge_fog));
    let fwd = if cam_fwd.iter().all(|c| c.is_finite()) { cam_fwd } else { [1.0, 0.0, 0.0] };
    let raw_ue3_exp = if fog.has_scene_fog { 1.0_f32 } else { 0.0_f32 };
    let (p_col, p_start, p_end, p_max, p_dens, p_height, p_falloff, p_ext, p_slab, sec_layer) =
        if fog.has_scene_fog {
            match fog.bl2_active_fog {
                Some(l1) => (
                    l1.color,
                    l1.start,
                    l1.start + 25_000.0,
                    l1.max_opacity,
                    l1.density,
                    l1.height,
                    l1.height_falloff,
                    l1.extinction_distance,
                    l1.is_slab,
                    fog.bl2_active_fog2,
                ),
                None => ([0.0; 3], 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 100_000_000.0, false, None),
            }
        } else {
            (
                fog.color,
                fog.start,
                fog.end,
                fog.max_opacity,
                fog.density,
                fog.height,
                fog.height_falloff,
                fog.extinction_distance,
                fog.is_slab,
                fog.secondary,
            )
        };
    let (f2_active, f2_col_max, f2_params, f2_extra) = match sec_layer {
        Some(l2) if l2.max_opacity > 0.0 => (
            1.0_f32,
            [l2.color[0], l2.color[1], l2.color[2], l2.max_opacity],
            [l2.density, l2.height, l2.height_falloff, l2.extinction_distance],
            [l2.start, if l2.is_slab { 1.0 } else { 0.0 }, near_plane, raw_ue3_exp],
        ),
        _ => (0.0, [0.0; 4], [0.0; 4], [0.0, 0.0, near_plane, raw_ue3_exp]),
    };
    let mut out = [0u8; HEIGHT_FOG_UNIFORM_BYTES as usize];
    let mut pos = 0usize;
    write_mat4_bytes(inv_view_proj, &mut out, &mut pos);
    let rows: [[f32; 4]; 9] = [
        [eye[0], eye[1], eye[2], p_start],
        [fwd[0], fwd[1], fwd[2], p_end],
        [p_col[0], p_col[1], p_col[2], p_max],
        [p_dens, p_height, p_falloff, p_ext],
        [if p_slab { 1.0 } else { 0.0 }, size.0 as f32, size.1 as f32, f2_active],
        f2_col_max,
        f2_params,
        f2_extra,
        [lighting.sun_direction[0], lighting.sun_direction[1], lighting.sun_direction[2], 0.0],
    ];
    write_rows_bytes(&rows, &mut out, &mut pos);
    debug_assert_eq!(pos, HEIGHT_FOG_UNIFORM_BYTES as usize);
    out
}

/// Packs the 176-byte `LightAttenuationUniforms` buffer for the screen-space directional CSM
/// resolve pass (`LIGHT_ATTENUATION_SHADER`; **UNVERIFIED**).
pub(super) fn light_attenuation_uniform_bytes(
    inv_view_proj: &Mat4,
    shadow_view_proj: &Mat4,
    eye: [f32; 3],
    sun_dir: [f32; 3],
    size: (u32, u32),
    shadow_params: [f32; 4],
) -> [u8; LIGHT_ATTENUATION_UNIFORM_BYTES as usize] {
    let safe_mat = |m: &Mat4| {
        if m.cols.iter().flatten().all(|v| v.is_finite()) { *m } else { Mat4::IDENTITY }
    };
    let eye = if eye.iter().all(|c| c.is_finite()) { eye } else { [0.0; 3] };
    let sun = if sun_dir.iter().all(|c| c.is_finite()) { sun_dir } else { [0.0, 0.0, 1.0] };
    let sp = shadow_params.map(|v| if v.is_finite() { v } else { 0.0 });
    let mut out = [0u8; LIGHT_ATTENUATION_UNIFORM_BYTES as usize];
    let mut pos = 0usize;
    write_mat4_bytes(&safe_mat(inv_view_proj), &mut out, &mut pos);
    write_mat4_bytes(&safe_mat(shadow_view_proj), &mut out, &mut pos);
    let rows: [[f32; 4]; 3] = [
        [eye[0], eye[1], eye[2], size.0 as f32],
        [sun[0], sun[1], sun[2], size.1 as f32],
        sp,
    ];
    write_rows_bytes(&rows, &mut out, &mut pos);
    debug_assert_eq!(pos, LIGHT_ATTENUATION_UNIFORM_BYTES as usize);
    out
}

/// The per-frame uniforms for `view_proj`, `eye`, and `lighting` (including distance fog, optional rim colour,
/// optional dynamic sky `Time_of_Day` override, directional shadow parameters, and celestial sky inputs).
#[cfg(test)]
pub(super) fn globals_bytes(view_proj: &Mat4, eye: [f32; 3], lighting: &Lighting) -> Vec<u8> {
    globals_bytes_with_sky_time(view_proj, eye, lighting, lighting.sky_time_of_day())
}

/// Wrap period (seconds) for live world/sky shader animation time (`sky_time_sec` / SM3 `Time`).
///
/// `10_000.0 s` (~2.78 h) is an exact integer multiple of every `Mat_SkyTimeOfDay_Master` and
/// `Master_ArauraBorealis` scroll/wave period (`10 s`, `100 s`, `250 s`, `500 s`) while keeping
/// `f32` precision sub-millisecond (`<= 2^-10 s`) across multi-hour sessions (**UNVERIFIED**).
pub const WORLD_TIME_WRAP_SECS: f32 = 10_000.0;

/// Byte offset of `Globals.celestial_b` (`vec4<f32>`) inside [`GLOBALS_BYTES`].
pub(super) const GLOBALS_CELESTIAL_B_OFFSET: usize = 352;

/// Sanitizes an elapsed world animation clock in seconds into `[0.0, WORLD_TIME_WRAP_SECS)`:
/// non-finite (`NaN`, `±inf`) and non-positive (`<= 0.0`, including `-0.0`) values clamp cleanly
/// to `0.0`, and values `>= WORLD_TIME_WRAP_SECS` wrap via `f64` Euclidean remainder without
/// `f32` precision collapse.
pub fn sanitize_world_time_sec(secs: f32) -> f32 {
    if !secs.is_finite() || secs <= 0.0 {
        return 0.0;
    }
    if secs < WORLD_TIME_WRAP_SECS {
        return secs;
    }
    let wrapped = f64::from(secs).rem_euclid(f64::from(WORLD_TIME_WRAP_SECS)) as f32;
    if wrapped.is_finite() && wrapped > 0.0 && wrapped < WORLD_TIME_WRAP_SECS {
        wrapped
    } else {
        0.0
    }
}

#[cfg(test)]
pub(super) fn globals_bytes_with_sky_time(
    view_proj: &Mat4,
    eye: [f32; 3],
    lighting: &Lighting,
    sky_time_of_day: Option<f32>,
) -> Vec<u8> {
    let default_fwd = [1.0, 0.0, 0.0];
    globals_bytes_full(
        view_proj,
        eye,
        default_fwd,
        lighting,
        sky_time_of_day,
        &Mat4::IDENTITY,
        [0.0, DEFAULT_DIRECTIONAL_SHADOW_BIAS, 1.0 / (DIRECTIONAL_SHADOW_MAP_SIZE as f32), 0.0],
        None,
        false,
        true,
        false,
    )
    .to_vec()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn globals_bytes_full(
    view_proj: &Mat4,
    eye: [f32; 3],
    cam_fwd: [f32; 3],
    lighting: &Lighting,
    sky_time_of_day: Option<f32>,
    shadow_view_proj: &Mat4,
    shadow_params: [f32; 4],
    sky_tint_rgb: Option<[f32; 3]>,
    opaque_inline_fog: bool,
    blended_fog_enabled: bool,
    has_borealis_mesh: bool,
) -> [u8; GLOBALS_BYTES as usize] {
    PENDING_EDGE_FOG_DISSOLVE.with(|c| c.set([0.0, 0.0, 0.0]));
    let fog = lighting.fog.sanitized();
    let eye = if eye.iter().all(|c| c.is_finite()) { eye } else { [0.0; 3] };
    let fwd = if cam_fwd.iter().all(|c| c.is_finite()) { cam_fwd } else { [1.0, 0.0, 0.0] };
    let rim_row = match lighting.rim_color().and_then(sanitize_rim_color) {
        Some(c) => [c[0], c[1], c[2], DEFAULT_RIM_COLOR_BLEND],
        None => [0.0; 4],
    };
    let (sky_col, sky_override) = match sky_time_of_day.and_then(normalize_sky_time_column) {
        Some(col) => (col, 1.0),
        None => (0.0, 0.0),
    };
    let raw_ue3_exp = if fog.has_scene_fog { 1.0_f32 } else { 0.0_f32 };
    let (p_col, p_start, p_end, p_max, p_dens, p_height, p_falloff, p_ext, p_slab, sec_layer) =
        if fog.has_scene_fog {
            match fog.bl2_active_fog {
                Some(l1) => (
                    l1.color,
                    l1.start,
                    l1.start + 25_000.0,
                    l1.max_opacity,
                    l1.density,
                    l1.height,
                    l1.height_falloff,
                    l1.extinction_distance,
                    l1.is_slab,
                    fog.bl2_active_fog2,
                ),
                None => ([0.0; 3], 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 100_000_000.0, false, None),
            }
        } else {
            (
                fog.color,
                fog.start,
                fog.end,
                fog.max_opacity,
                fog.density,
                fog.height,
                fog.height_falloff,
                fog.extinction_distance,
                fog.is_slab,
                fog.secondary,
            )
        };
    let (fog2_color_max, fog2_params, fog2_extra) = match sec_layer {
        Some(l2) => (
            [l2.color[0], l2.color[1], l2.color[2], l2.max_opacity],
            [l2.start, l2.density, l2.height, l2.height_falloff],
            [
                if l2.is_slab { 1.0 } else { 0.0 },
                l2.extinction_distance,
                sky_col,
                sky_override,
            ],
        ),
        None => ([0.0; 4], [0.0; 4], [0.0, 0.0, sky_col, sky_override]),
    };
    let lightmap_tint_row = match fog.lightmap_tint {
        Some(t) if t.iter().all(|c| c.is_finite() && *c >= 0.0) => [
            t[0].clamp(0.0, 64.0),
            t[1].clamp(0.0, 64.0),
            t[2].clamp(0.0, 64.0),
            fog.sky_twilight_weight.clamp(0.0, 1.0),
        ],
        _ => [1.0, 1.0, 1.0, 0.0],
    };
    let s_tod = match fog.tod_specular_tint {
        Some(t) if t.iter().all(|c| c.is_finite() && *c >= 0.0) => [
            t[0].clamp(0.0, 64.0),
            t[1].clamp(0.0, 64.0),
            t[2].clamp(0.0, 64.0),
        ],
        _ => [lightmap_tint_row[0], lightmap_tint_row[1], lightmap_tint_row[2]],
    };
    let sdf = fog.sdf_shadow_params;
    let celestial_a = [
        fog.aurora_intensity.clamp(0.0, 2.0),
        fog.aurora_ribbon_phase.rem_euclid(1.0),
        fog.star_visibility.clamp(0.0, 2.0),
        fog.star_twinkle_phase.rem_euclid(1.0),
    ];
    let celestial_b = [
        fog.cloud_brightness.clamp(0.0, 4.0),
        fog.sunlit_horizon_glow.clamp(0.0, 2.0),
        sanitize_world_time_sec(fog.sky_time_sec),
        SKY_HORIZON_TRACK_COLOR_MULT,
    ];
    let sky_tint_row = match sky_tint_rgb.filter(|c| c.iter().all(|v| v.is_finite() && *v >= 0.0)) {
        Some(c) => [c[0].clamp(0.0, 4.0), c[1].clamp(0.0, 4.0), c[2].clamp(0.0, 4.0), 1.0],
        None => [1.0, 1.0, 1.0, 0.0],
    };
    let tod_spec_sdf = [s_tod[0], s_tod[1], s_tod[2], sdf[2].clamp(0.25, 16.0)];
    let sdf_sky_ctrl = [
        sdf[0],
        sdf[1].clamp(1.0, 100.0),
        if opaque_inline_fog { 1.0 } else { 0.0 },
        if blended_fog_enabled { 1.0 } else { 0.0 },
    ];
    let sky_mat_params = [
        fog.sky_brightness_override.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0),
        fog.sky_cloud_brightness_override.filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(-1.0),
        fog.sky_sun_spot_brightness_override
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(2.0),
        fog.sky_cloud_cap_opacity_override.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0),
    ];
    let cam_fwd_ctrl = [fwd[0], fwd[1], fwd[2], if has_borealis_mesh { 1.0 } else { 0.0 }];
    let (raw_u, raw_l) = fog.raw_sky.unwrap_or((lighting.sky_upper, lighting.sky_lower));
    let raw_sky_upper_row = [raw_u[0], raw_u[1], raw_u[2], raw_ue3_exp];
    let raw_sky_lower_row = [raw_l[0], raw_l[1], raw_l[2], 0.0];
    let mut out = [0u8; GLOBALS_BYTES as usize];
    let mut pos = 0usize;
    write_mat4_bytes(view_proj, &mut out, &mut pos);
    let rows: [[f32; 4]; 12] = [
        [lighting.sun_direction[0], lighting.sun_direction[1], lighting.sun_direction[2], p_start],
        [lighting.sun[0], lighting.sun[1], lighting.sun[2], p_end],
        [lighting.sky_upper[0], lighting.sky_upper[1], lighting.sky_upper[2], p_max],
        [lighting.sky_lower[0], lighting.sky_lower[1], lighting.sky_lower[2], p_height],
        [lighting.exposure, p_dens, p_falloff, fog.inscatter_strength],
        [eye[0], eye[1], eye[2], if p_slab { 1.0 } else { 0.0 }],
        [p_col[0], p_col[1], p_col[2], p_ext],
        rim_row,
        fog2_color_max,
        fog2_params,
        fog2_extra,
        lightmap_tint_row,
    ];
    write_rows_bytes(&rows, &mut out, &mut pos);
    write_mat4_bytes(shadow_view_proj, &mut out, &mut pos);
    let tail_rows: [[f32; 4]; 10] = [
        shadow_params,
        celestial_a,
        celestial_b,
        sky_tint_row,
        tod_spec_sdf,
        sdf_sky_ctrl,
        sky_mat_params,
        cam_fwd_ctrl,
        raw_sky_upper_row,
        raw_sky_lower_row,
    ];
    write_rows_bytes(&tail_rows, &mut out, &mut pos);
    debug_assert_eq!(pos, GLOBALS_BYTES as usize);
    out
}

/// Packs an ordered iterator of valid dynamic lights (up to `max_lights.min(MAX_DYNAMIC_LIGHTS)`)
/// directly into `out` (resized/cleared to `LIGHTS_BUFFER_BYTES`), returning the active light count packed.
/// Reuses `out`'s allocation so per-frame GPU light uploads allocate zero heap memory.
///
/// **Status: UNVERIFIED** clean-room host lighting layout.
pub(super) fn pack_dynamic_lights_ordered_into<'a>(
    lights: impl IntoIterator<Item = &'a DynamicLight>,
    max_lights: usize,
    out: &mut Vec<u8>,
) -> usize {
    let cap = max_lights.min(MAX_DYNAMIC_LIGHTS);
    let total_bytes = LIGHTS_BUFFER_BYTES as usize;
    if out.len() != total_bytes {
        out.resize(total_bytes, 0u8);
    } else {
        out.fill(0u8);
    }
    let mut active = 0usize;
    let mut offset = 16usize;
    for light in lights {
        if active >= cap {
            break;
        }
        if !light.is_valid() {
            continue;
        }
        let inv_radius = 1.0 / light.radius;
        let scaled_color = [
            light.color[0] * light.brightness,
            light.color[1] * light.brightness,
            light.color[2] * light.brightness,
        ];
        if !inv_radius.is_finite() || !scaled_color.iter().all(|c| c.is_finite()) {
            continue;
        }
        let (kind_f, dir, cos_outer, cos_inner) = if light.kind == DynamicLightKind::Spot {
            let len_sq = f64::from(light.direction[0]) * f64::from(light.direction[0])
                + f64::from(light.direction[1]) * f64::from(light.direction[1])
                + f64::from(light.direction[2]) * f64::from(light.direction[2]);
            if !len_sq.is_finite() || len_sq <= 1e-10 {
                continue;
            }
            let inv_len = 1.0 / sqrt_f64(len_sq);
            let unit_dir = [
                (f64::from(light.direction[0]) * inv_len) as f32,
                (f64::from(light.direction[1]) * inv_len) as f32,
                (f64::from(light.direction[2]) * inv_len) as f32,
            ];
            let outer_rad = f64::from(light.outer_cone_deg) * (std::f64::consts::PI / 180.0);
            let inner_rad = f64::from(light.inner_cone_deg) * (std::f64::consts::PI / 180.0);
            let c_outer = cos_f64(outer_rad) as f32;
            let c_inner = cos_f64(inner_rad) as f32;
            if !unit_dir.iter().all(|c| c.is_finite()) || !c_outer.is_finite() || !c_inner.is_finite() {
                continue;
            }
            (1.0f32, unit_dir, c_outer, c_inner)
        } else {
            (0.0f32, [0.0, 0.0, -1.0], -1.0, 1.0)
        };
        let falloff = light.sanitized_falloff_exponent();
        let static_baked_f = if light.is_static_baked { 1.0f32 } else { 0.0f32 };
        let floats: [f32; 16] = [
            light.position[0], light.position[1], light.position[2], inv_radius,
            scaled_color[0], scaled_color[1], scaled_color[2], kind_f,
            dir[0], dir[1], dir[2], cos_outer,
            cos_inner, falloff, static_baked_f, 0.0,
        ];
        for v in floats {
            out[offset..offset + 4].copy_from_slice(&v.to_le_bytes());
            offset += 4;
        }
        active += 1;
    }
    let count_u32 = u32::try_from(active).unwrap_or(0);
    out[0..4].copy_from_slice(&count_u32.to_le_bytes());
    active
}

/// Packs up to `max_lights.min(MAX_DYNAMIC_LIGHTS)` finite point/spot lights deterministically into
/// the GPU `LightBuffer` layout (`LIGHTS_BUFFER_BYTES` bytes). Returns `(buffer_bytes, active_count)`.
///
/// **Status: UNVERIFIED** clean-room host lighting layout.
pub fn pack_dynamic_lights_capped(lights: &[DynamicLight], max_lights: usize) -> (Vec<u8>, usize) {
    let cap = max_lights.min(MAX_DYNAMIC_LIGHTS);
    let selected = select_dynamic_lights(lights, cap);
    let mut out = vec![0u8; LIGHTS_BUFFER_BYTES as usize];
    let active = pack_dynamic_lights_ordered_into(&selected, cap, &mut out);
    (out, active)
}

/// Packs up to [`MAX_DYNAMIC_LIGHTS`] finite point/spot lights deterministically into the GPU `LightBuffer` layout
/// (`LIGHTS_BUFFER_BYTES` bytes). Returns `(buffer_bytes, active_count)`.
///
/// **Status: UNVERIFIED** clean-room host lighting layout.
pub fn pack_dynamic_lights(lights: &[DynamicLight]) -> (Vec<u8>, usize) {
    pack_dynamic_lights_capped(lights, MAX_DYNAMIC_LIGHTS)
}

/// The mips of `texture` the GPU can take as one chain: the first resident mip and each following one that halves
/// it (to at least 1), as long as the sizes fit `max_dimension`.
pub(super) fn mip_chain(texture: &TextureAsset, max_dimension: u32) -> Vec<usize> {
    let mut chain = Vec::new();
    let mut expect: Option<(u32, u32)> = None;
    for (i, mip) in texture.mips.iter().enumerate() {
        let size = (mip.width, mip.height);
        match expect {
            None if size.0 <= max_dimension && size.1 <= max_dimension => {}
            None => continue,
            Some(e) if e == size => {}
            Some(_) => break,
        }
        chain.push(i);
        if size == (1, 1) {
            break;
        }
        expect = Some(((size.0 / 2).max(1), (size.1 / 2).max(1)));
    }
    chain
}

/// The mips of a block-compressed texture the GPU can upload directly as BC1/BC3: starts at the first resident
/// mip that fits `max_dimension` and is 4x4 block-aligned (`width >= 4`, `height >= 4`, both multiples of 4),
/// and keeps every following mip that halves the previous dimensions (to at least 1) and matches the exact BC
/// block byte count. Returns empty when the largest fitting mip is not 4x4-aligned (falling back to RGBA8).
pub(super) fn bc_mip_chain(texture: &CompressedTextureAsset, max_dimension: u32) -> Vec<usize> {
    let mut chain = Vec::new();
    let mut expect: Option<(u32, u32)> = None;
    for (i, mip) in texture.mips.iter().enumerate() {
        let size = (mip.width, mip.height);
        match expect {
            None if size.0 <= max_dimension && size.1 <= max_dimension => {
                if size.0 < 4 || size.1 < 4 || size.0 % 4 != 0 || size.1 % 4 != 0 {
                    return Vec::new();
                }
            }
            None => continue,
            Some(e) if e == size => {}
            Some(_) => break,
        }
        if texture.format.expected_bytes(size.0, size.1) != Ok(mip.data.len()) {
            if chain.is_empty() {
                return Vec::new();
            }
            break;
        }
        chain.push(i);
        if size == (1, 1) {
            break;
        }
        expect = Some(((size.0 / 2).max(1), (size.1 / 2).max(1)));
    }
    chain
}

/// Where the renderer gets a decoded texture by object path.
pub type TextureSource = Box<dyn FnMut(&str) -> Result<TextureAsset, String>>;
/// Where the renderer gets a GPU-ready texture (native BC1/BC3 blocks or RGBA8) by object path.
pub type GpuTextureSource = Box<dyn FnMut(&str) -> Result<GpuTexture, String>>;

/// What the upload counted.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UploadStats {
    pub meshes: usize,
    pub vertex_bytes: u64,
    pub index_bytes: u64,
    pub instance_bytes: u64,
    /// Textures decoded and uploaded (a texture uploaded both as colour and as data counts twice).
    pub textures: usize,
    /// Candidate textures that did not decode, or had no mip the device takes (each skipped for the next).
    pub textures_failed: usize,
    pub texture_bytes: u64,
    /// Materials drawn with a later candidate because a better one failed.
    pub fallbacks: usize,
    /// Materials with candidates of which none decoded, drawn grey.
    pub grey_materials: usize,
    /// Material slots uploaded.
    pub slots: usize,
    /// Material slots with a decoded tangent-space normal map bound (lane V4).
    pub normal_maps: usize,
    /// Material slots with a decoded emissive texture bound (lane V4).
    pub emissive_maps: usize,
    /// Material slots with a decoded linear specular map bound (lane VP2).
    pub specular_maps: usize,
    /// Sky batches drawn with both their textures (the strip and the clouds); a sky batch missing one is drawn
    /// with grey in its place and not counted.
    pub sky_batches: usize,
    /// Translucent slots not drawn because their diffuse has no alpha below 255 (a DXT1 texture, say): the opacity
    /// comes from the stripped graph, and drawing the diffuse's alpha would draw the whole surface opaque.
    pub translucent_without_alpha: usize,
    /// Blended slots (translucent, additive, modulate) with diffuse candidates of which none decoded, not drawn:
    /// grey in their place would cover, veil or darken what is behind (they are in `grey_materials` too).
    pub blended_undecoded: usize,
    /// Section instances of the slots of `translucent_without_alpha` and `blended_undecoded`, not drawn.
    pub skipped_instances: usize,
    /// Lighting slots uploaded (lane H9), and those whose light map or shadow map textures did not all decode (their
    /// instances are drawn without the part that failed).
    pub lightings: usize,
    pub lighting_failed: usize,
    /// Bytes of per-vertex light map samples uploaded.
    pub vertex_light_bytes: u64,
}

/// Optional secondary height-fog layer parameters for UE3 multi-layer height fog (e.g. `Glacial_P`
/// Kismet-activated foreground mist + `Glacial_Light` far/high atmospheric haze; **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FogLayerParams {
    pub color: [f32; 3],
    pub start: f32,
    pub max_opacity: f32,
    pub height: f32,
    pub height_falloff: f32,
    pub density: f32,
    pub extinction_distance: f32,
    pub is_slab: bool,
}

impl FogLayerParams {
    pub fn sanitized(self) -> Self {
        let color = sanitize_rgb(self.color, [0.45, 0.58, 0.74]);
        let start = if self.start.is_finite() {
            self.start.max(0.0)
        } else {
            0.0
        };
        let max_opacity = if self.max_opacity.is_finite() {
            self.max_opacity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let height = if self.height.is_finite() {
            self.height
        } else {
            DEFAULT_FOG_HEIGHT
        };
        let height_falloff = if self.height_falloff.is_finite() {
            self.height_falloff.clamp(0.0, 0.05)
        } else {
            0.0
        };
        let density = if self.density.is_finite() {
            self.density.clamp(0.0, 0.05)
        } else {
            0.0
        };
        let extinction_distance = if self.extinction_distance.is_finite() {
            self.extinction_distance.max(start)
        } else {
            100_000.0_f32.max(start)
        };
        Self {
            color,
            start,
            max_opacity,
            height,
            height_falloff,
            density,
            extinction_distance,
            is_slab: self.is_slab,
        }
    }
}

/// Clean-room multi-layer UE3 Height Fog (`HeightFogComponent` uniform-below-ceiling slab +
/// `ExponentialHeightFogComponent` + legacy linear fog) parameters shared across static meshes, terrain,
/// BSP, and sky-dome horizon blending (**UNVERIFIED** host approximation).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FogParams {
    /// Linear RGB fog colour (sky horizon tint).
    pub color: [f32; 3],
    /// Distance in UE3 uu where fog begins (`StartDistance`).
    pub start: f32,
    /// Distance in UE3 uu where legacy linear fog (`density == 0.0`) reaches `max_opacity`.
    pub end: f32,
    /// Maximum fog blend factor in `0.0..=1.0` (`0.0` disables fog).
    pub max_opacity: f32,
    /// Reference fog plane height in world Z UE3 uu (`HeightFogComponent.Height` or Sanctuary horizon fallback).
    pub height: f32,
    /// Exponential vertical falloff rate in `1/uu` above `height`.
    pub height_falloff: f32,
    /// Fog density in `1/uu` (`> 0.0` selects UE3 height fog; `0.0` uses linear `start..end`).
    pub density: f32,
    /// Warm directional sun inscattering blend weight in `0.0..=1.0`.
    pub inscatter_strength: f32,
    /// `true` for classic UE3 `HeightFogComponent` uniform-below-ceiling slab evaluation with soft ~900 uu
    /// taper above `height`; `false` for `ExponentialHeightFogComponent`.
    pub is_slab: bool,
    /// Maximum world distance (uu) over which height fog integrates (`HeightFogComponent.ExtinctionDistance`).
    pub extinction_distance: f32,
    /// Optional secondary stacked height-fog layer (`None` on single-layer maps such as `Sanctuary_P`).
    pub secondary: Option<FogLayerParams>,
    /// Optional cooked `PostProcessSettings.RimShader_Color` carried alongside scene lighting
    /// (stored here for backwards-compatibility with existing `Lighting` struct literals; **UNVERIFIED**).
    pub(crate) rim_color: Option<[f32; 3]>,
    /// Optional dynamic Day/Night chromaticity tint applied to baked static-mesh lightmaps so static
    /// meshes (e.g. `Glacial_P` snow drifts) match dynamic terrain lighting under twilight Matinee
    /// lighting (`None` => `[1, 1, 1]` on static daytime maps like `Sanctuary_P`; **UNVERIFIED**).
    pub(crate) lightmap_tint: Option<[f32; 3]>,
    /// Optional twilight sky dome chromaticity harmonization weight in `0.0..=1.0` (`0.0` on static
    /// maps like `Sanctuary_P`; **UNVERIFIED**).
    pub(crate) sky_twilight_weight: f32,
    /// Optional dynamic sky `Time_of_Day` override (`0.0..SKY_TIME_AXIS`) driving the sky strip column
    /// (`material.sky.x` / `globals.fog2_extra.z`; `None` keeps the cooked sky scalar; **UNVERIFIED**).
    pub(crate) sky_time_of_day: Option<f32>,
    /// Procedural Glacial aurora borealis intensity (`0.0` disables; **UNVERIFIED**).
    pub(crate) aurora_intensity: f32,
    /// Procedural Glacial aurora borealis curtain phase in `[0.0, 1.0)` (**UNVERIFIED**).
    pub(crate) aurora_ribbon_phase: f32,
    /// Primary linear RGB tint for night-sky aurora borealis ribbons (**UNVERIFIED**).
    pub(crate) aurora_primary_rgb: [f32; 3],
    /// Secondary linear RGB tint for night-sky aurora borealis ribbons (**UNVERIFIED**).
    pub(crate) aurora_secondary_rgb: [f32; 3],
    /// Procedural upper-sky pinpoint starfield visibility (`0.0` disables; **UNVERIFIED**).
    pub(crate) star_visibility: f32,
    /// Procedural starfield twinkle phase in `[0.0, 1.0)` (**UNVERIFIED**).
    pub(crate) star_twinkle_phase: f32,
    /// Sunlit sky cloud brightness multiplier (`1.0` default; **UNVERIFIED**).
    pub(crate) cloud_brightness: f32,
    /// Daytime sunlit horizon/cloud scatter glow weight (`0.0` disables extra Mie glare; **UNVERIFIED**).
    pub(crate) sunlit_horizon_glow: f32,
    /// Exact BL2 dominant lightmap specular tint `S_tod` (`GBXDominantLightmapSpecularColor`).
    pub(crate) tod_specular_tint: Option<[f32; 3]>,
    /// Exact BL2 `ShadowMap2D` SDF decode parameters `(P_x, P_y, P_z)` from `LightmassSettings`.
    pub(crate) sdf_shadow_params: [f32; 3],
    /// Optional Matinee `Mat_SkyTimeOfDay_Master` `sky_brightness` override.
    pub(crate) sky_brightness_override: Option<f32>,
    /// Optional Matinee `Mat_SkyTimeOfDay_Master` `p_CouldBrightness` override.
    pub(crate) sky_cloud_brightness_override: Option<f32>,
    /// Optional Matinee `Mat_SkyTimeOfDay_Master` `Sun_spot_brightness` override (`None` keeps the
    /// cooked sky material instance scalar, e.g. `50.0` on `SouthernShelf_P`/`Sanctuary_P` or
    /// `62.5` on `Glacial_P`).
    pub(crate) sky_sun_spot_brightness_override: Option<f32>,
    /// Optional Matinee `Mat_SkyTimeOfDay_Master` `cloud_cap_opacity` override.
    pub(crate) sky_cloud_cap_opacity_override: Option<f32>,
    /// Optional Matinee `Master_ArauraBorealis` `p_EnableAurara` override.
    pub(crate) enable_aurora_override: Option<f32>,
    /// Optional Matinee `Horizion_track_color_multiplier` RGB override.
    pub(crate) sky_horizon_color_multiplier_override: Option<[f32; 3]>,
    /// Elapsed sky animation time in seconds (for `Mat_SkyTimeOfDay_Master` & `Master_ArauraBorealis`).
    pub(crate) sky_time_sec: f32,
    /// Exact BL2 active (`bEnabled = true`, `!kismet_activated`) primary & secondary height-fog slabs
    /// with raw cooked parameters (`basepass_fog_sky_spec.md` §4.1-4.2; zero density/start/color distortion).
    pub(crate) bl2_active_fog: Option<FogLayerParams>,
    pub(crate) bl2_active_fog2: Option<FogLayerParams>,
    /// `true` when constructed from a `SceneLights` that carried cooked fog components (so GPU shaders
    /// use `bl2_active_fog` / `bl2_active_fog2` strictly rather than legacy calibrated public fields).
    pub(crate) has_scene_fog: bool,
    /// Raw unboosted cooked `SkyLight` `(upper, lower)` for exact BL2 quadratic lightmapped BasePass
    /// (`basepass_fog_sky_spec.md` §1.4), while `Lighting.sky_upper/sky_lower` keep legacy GI fields.
    pub(crate) raw_sky: Option<([f32; 3], [f32; 3])>,
}

/// Evaluates exact BL2 classic `HeightFogComponent` transmittance `T` for one horizontal slab `[h_min, h_max]`:
/// - Sharp ceiling at `h_max` (zero taper above `h_max`)
/// - `ExtinctionDistance` forces `T = 0.0` (100% opaque fog) when `path >= extinction_distance`
/// - Otherwise `T = (1.0 - density)^path` (`basepass_fog_sky_spec.md` §4.1).
#[allow(clippy::too_many_arguments)]
pub(super) fn eval_classic_slab_transmittance_cpu(
    eye_z: f32,
    frag_z: f32,
    z_view: f32,
    h_min: f32,
    h_max: f32,
    start: f32,
    density: f32,
    extinction_distance: f32,
) -> f32 {
    if !eye_z.is_finite()
        || !frag_z.is_finite()
        || !z_view.is_finite()
        || z_view <= start
        || density <= 0.0
        || h_max <= h_min
    {
        return 1.0;
    }
    let dz = f64::from(frag_z) - f64::from(eye_z);
    let inv_dz = if dz.abs() < 0.001 { 1000.0 } else { 1.0 / dz };
    let t_min = ((f64::from(h_min) - f64::from(eye_z)) * inv_dz).clamp(0.0, 1.0);
    let t_max = ((f64::from(h_max) - f64::from(eye_z)) * inv_dz).clamp(0.0, 1.0);
    let path = (t_max - t_min).abs() * (f64::from(z_view) - f64::from(start)).max(0.0);
    if path <= 0.0 {
        return 1.0;
    }
    if extinction_distance.is_finite()
        && extinction_distance > 0.0
        && path >= f64::from(extinction_distance)
    {
        return 0.0;
    }
    let base = (1.0 - f64::from(density).min(0.999_999)).max(1e-6);
    let log_t = (path * ow_core::num::ln_f64(base)).max(-60.0);
    let t = ow_core::num::exp_f64(log_t);
    if t.is_finite() { (t as f32).clamp(0.0, 1.0) } else { 0.0 }
}

/// Evaluates one legacy height-fog layer's opacity factor `0..=max_opacity` on CPU (preserved for
/// backwards compatibility with [`FogParams::eval_height_fog_factor`]; exact BL2 rendering uses
/// [`FogParams::eval_height_fog_transmittance_and_inscatter`]).
#[allow(clippy::too_many_arguments)]
pub(super) fn eval_legacy_fog_layer_cpu(
    eye_z: f32,
    frag_z: f32,
    dist: f32,
    start: f32,
    end: f32,
    max_opacity: f32,
    height: f32,
    height_falloff: f32,
    density: f32,
    is_slab: bool,
    extinction_distance: f32,
) -> f32 {
    if !eye_z.is_finite() || !frag_z.is_finite() || !dist.is_finite() || dist <= 0.0 || max_opacity <= 0.0 {
        return 0.0;
    }
    if density <= 0.0 {
        if end <= start || dist <= start {
            return 0.0;
        }
        return (((dist - start) / (end - start)).clamp(0.0, 1.0) * max_opacity).clamp(0.0, max_opacity);
    }
    if dist <= start {
        return 0.0;
    }
    let d_eff = (dist.min(extinction_distance.max(start)) - start).max(0.0);
    if d_eff <= 0.0 {
        return 0.0;
    }
    if is_slab {
        let ceiling = f64::from(height);
        let z0 = f64::from(eye_z);
        let z1 = f64::from(frag_z);
        let dz = z1 - z0;
        let slab_frac = if z0 <= ceiling && z1 <= ceiling {
            1.0_f64
        } else if z0 > ceiling && z1 > ceiling {
            let above = (z0.min(z1) - ceiling).max(0.0);
            ow_core::num::exp_f64(-(above / 900.0).min(20.0))
        } else if dz.abs() < 1e-4 {
            if z0 <= ceiling { 1.0 } else { 0.0 }
        } else {
            let t_cross = ((ceiling - z0) / dz).clamp(0.0, 1.0);
            if z0 <= ceiling { t_cross } else { 1.0 - t_cross }
        };
        let optical = (f64::from(density) * f64::from(d_eff) * slab_frac).clamp(0.0, 40.0);
        let raw = (1.0 - ow_core::num::exp_f64(-optical)) as f32;
        return raw.clamp(0.0, max_opacity);
    }
    let hf = f64::from(height_falloff.max(0.0));
    let d_cam = f64::from(density) * ow_core::num::exp_f64(-(hf * (f64::from(eye_z) - f64::from(height))).clamp(-20.0, 20.0));
    let x = (hf * (f64::from(frag_z) - f64::from(eye_z))).clamp(-20.0, 20.0);
    let i_line = if x.abs() < 1e-4 { 1.0 } else { (1.0 - ow_core::num::exp_f64(-x)) / x };
    let optical = (d_cam * f64::from(d_eff) * i_line).clamp(0.0, 40.0);
    let raw = (1.0 - ow_core::num::exp_f64(-optical)) as f32;
    raw.clamp(0.0, max_opacity)
}

/// Evaluates one exact BL2 height-fog layer's transmittance `T` on CPU (`basepass_fog_sky_spec.md` §4.1-4.2).
#[allow(clippy::too_many_arguments)]
pub(super) fn eval_exact_fog_layer_t_cpu(
    eye_z: f32,
    frag_z: f32,
    dist: f32,
    start: f32,
    end: f32,
    max_opacity: f32,
    height: f32,
    height_falloff: f32,
    density: f32,
    is_slab: bool,
    extinction_distance: f32,
    raw_ue3_units: bool,
) -> f32 {
    if !eye_z.is_finite() || !frag_z.is_finite() || !dist.is_finite() || dist <= 0.0 || max_opacity <= 0.0 {
        return 1.0;
    }
    if density <= 0.0 {
        if end <= start || dist <= start {
            return 1.0;
        }
        let f = (((dist - start) / (end - start)).clamp(0.0, 1.0) * max_opacity).clamp(0.0, max_opacity);
        return (1.0 - f).clamp(0.0, 1.0);
    }
    if is_slab {
        return eval_classic_slab_transmittance_cpu(
            eye_z,
            frag_z,
            dist,
            -262_144.0,
            height,
            start,
            density,
            extinction_distance,
        );
    }
    if dist <= start {
        return 1.0;
    }
    if raw_ue3_units {
        let d0 = f64::from(density) * 0.001;
        let hf = f64::from(height_falloff.max(0.0)) * 0.001;
        let ln2 = std::f64::consts::LN_2;
        let d_cam = d0 * ow_core::num::exp_f64(-(hf * (f64::from(eye_z) - f64::from(height))).clamp(-20.0, 20.0) * ln2);
        let dz = f64::from(frag_z) - f64::from(eye_z);
        let vz_safe = if dz.abs() < 0.01 { 0.01 } else { dz };
        let x = (vz_safe * hf).clamp(-20.0, 20.0);
        let i_line = if x.abs() < 1e-4 {
            ln2
        } else {
            (1.0 - ow_core::num::exp_f64(-x * ln2)) / x
        };
        let tau = (f64::from(dist) - f64::from(start)).max(0.0) * d_cam * i_line;
        let t = ow_core::num::exp_f64(-tau.max(0.0).min(40.0) * ln2).clamp(0.0, 1.0);
        return (t.max(1.0 - f64::from(max_opacity.clamp(0.0, 1.0))) as f32).clamp(0.0, 1.0);
    }
    let hf = f64::from(height_falloff.max(0.0));
    let d_cam = f64::from(density) * ow_core::num::exp_f64(-(hf * (f64::from(eye_z) - f64::from(height))).clamp(-20.0, 20.0));
    let x = (hf * (f64::from(frag_z) - f64::from(eye_z))).clamp(-20.0, 20.0);
    let i_line = if x.abs() < 1e-4 { 1.0 } else { (1.0 - ow_core::num::exp_f64(-x)) / x };
    let tau = (f64::from(dist) - f64::from(start)).max(0.0) * d_cam * i_line;
    let t = ow_core::num::exp_f64(-tau.max(0.0).min(40.0)).clamp(0.0, 1.0);
    (t.max(1.0 - f64::from(max_opacity.clamp(0.0, 1.0))) as f32).clamp(0.0, 1.0)
}

/// Stack-only numeric parameters of one decoded `HeightFog` layer, allowing zero-allocation
/// per-frame Day/Night fog calibration in [`calibrate_height_fog_layer_values`].
#[derive(Debug, Clone, Copy)]
pub(super) struct HeightFogValues {
    pub(super) height: f32,
    pub(super) color: [f32; 3],
    pub(super) brightness: f32,
    pub(super) density: f32,
    pub(super) start_distance: f32,
    pub(super) extinction_distance: f32,
    pub(super) is_exponential: bool,
    pub(super) height_falloff: Option<f32>,
    pub(super) max_opacity: Option<f32>,
}

impl HeightFogValues {
    fn from_height_fog(hf: &crate::lighting::HeightFog) -> Self {
        Self {
            height: hf.height,
            color: hf.color,
            brightness: hf.brightness,
            density: hf.density,
            start_distance: hf.start_distance,
            extinction_distance: hf.extinction_distance,
            is_exponential: hf.is_exponential,
            height_falloff: hf.height_falloff,
            max_opacity: hf.max_opacity,
        }
    }

    fn with_daynight_sample(mut self, sample: &crate::daynight::DayNightSample) -> Self {
        if let Some(rgb) = sample.fog_color
            && rgb.iter().all(|c| c.is_finite())
        {
            self.color = [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)];
        }
        if let Some(d) = sample.fog_density.filter(|v| v.is_finite() && *v > 0.0) {
            self.density = d;
        }
        if let Some(b) = sample.fog_brightness.filter(|v| v.is_finite() && *v >= 0.0) {
            self.brightness = b;
        }
        if let Some(start) = sample.fog_start.filter(|v| v.is_finite() && *v >= 0.0) {
            self.start_distance = start;
            if self.extinction_distance.is_finite() {
                self.extinction_distance = self.extinction_distance.max(start);
            }
        }
        if let Some(h) = sample.fog_height.filter(|v| v.is_finite()) {
            self.height = h;
        }
        self
    }
}

/// Converts one decoded `HeightFog` (`HeightFogComponent` or `ExponentialHeightFogComponent`) into
/// exact raw BL2 [`FogLayerParams`] (`basepass_fog_sky_spec.md` §4.1-4.2; zero density/start/color distortion).
pub(super) fn exact_height_fog_layer_values(hf: HeightFogValues) -> FogLayerParams {
    let height = if hf.height.is_finite() {
        hf.height
    } else {
        DEFAULT_FOG_HEIGHT
    };
    let density = if hf.density.is_finite() && hf.density > 0.0 { hf.density } else { 0.0 };
    let brightness = if hf.brightness.is_finite() && hf.brightness >= 0.0 { hf.brightness } else { 1.0 };
    let color = [0, 1, 2].map(|k| {
        let c = if hf.color[k].is_finite() && hf.color[k] >= 0.0 { hf.color[k] } else { 0.0 };
        (c * brightness).clamp(0.0, 16.0)
    });
    let start = if hf.start_distance.is_finite() && hf.start_distance >= 0.0 { hf.start_distance } else { 0.0 };
    let extinction_distance = if hf.extinction_distance.is_finite() && hf.extinction_distance > 0.0 {
        hf.extinction_distance
    } else {
        100_000_000.0
    };

    if hf.is_exponential {
        let height_falloff = hf
            .height_falloff
            .filter(|f| f.is_finite() && *f >= 0.0)
            .unwrap_or(0.02);
        let max_opacity = hf
            .max_opacity
            .filter(|m| m.is_finite())
            .map(|m| m.clamp(0.0, 1.0))
            .unwrap_or(1.0);
        return FogLayerParams {
            color,
            start,
            max_opacity,
            height,
            height_falloff,
            density,
            extinction_distance: extinction_distance.max(start),
            is_slab: false,
        };
    }

    // Exact classic HeightFogComponent: no FogMaxOpacity cap (`1.0`), raw density, raw StartDistance,
    // exact sharp ceiling at `height`, exact `ExtinctionDistance` (`T = 0` when `path >= extinction`).
    FogLayerParams {
        color,
        start,
        max_opacity: 1.0,
        height,
        height_falloff: 0.0,
        density,
        extinction_distance,
        is_slab: true,
    }
}

/// Legacy calibrated [`FogLayerParams`] builder for backwards-compatible public [`FogParams`] fields
/// (exact BL2 GPU rendering uses [`exact_height_fog_layer_values`] via `bl2_active_fog`).
pub(super) fn calibrate_height_fog_layer_values(hf: HeightFogValues, is_secondary: bool) -> FogLayerParams {
    let height = if hf.height.is_finite() {
        hf.height
    } else {
        DEFAULT_FOG_HEIGHT
    };
    let raw_density = if hf.density.is_finite() && hf.density > 0.0 {
        hf.density
    } else {
        1e-6
    };
    let raw_scale = if hf.brightness.is_finite() {
        hf.brightness.clamp(0.30, 2.2)
    } else {
        1.0
    };
    let shoulder = (raw_scale - 1.0).max(0.0) * 0.38;
    let color_floor = if hf.is_exponential { 0.02 } else { 0.08 };
    let mut color = [0, 1, 2].map(|k| {
        let c = if hf.color[k].is_finite() && hf.color[k] >= 0.0 {
            hf.color[k].min(1e6)
        } else {
            0.5
        };
        let raw = c * raw_scale;
        let rolled = raw / (1.0 + shoulder * raw);
        if rolled.is_finite() {
            rolled.clamp(color_floor, 1.08)
        } else {
            1.08
        }
    });
    let extinction_distance = if hf.extinction_distance.is_finite() && hf.extinction_distance > 0.0 {
        hf.extinction_distance.clamp(500.0, 10_000_000.0)
    } else {
        100_000.0
    };

    if hf.is_exponential {
        let density = (raw_density * 0.015).clamp(1e-6, 4e-4);
        let start = if hf.start_distance.is_finite() {
            hf.start_distance.clamp(0.0, 12_000.0)
        } else {
            0.0
        };
        let height_falloff = hf
            .height_falloff
            .filter(|f| f.is_finite() && *f >= 0.0)
            .map(|f| (f * 0.001).clamp(0.0, 0.005))
            .unwrap_or(DEFAULT_FOG_HEIGHT_FALLOFF);
        let max_opacity = hf
            .max_opacity
            .filter(|m| m.is_finite())
            .map(|m| m.clamp(0.0, 0.92))
            .unwrap_or_else(|| (density * 2_500.0).clamp(0.35, 0.85));
        return FogLayerParams {
            color,
            start,
            max_opacity,
            height,
            height_falloff,
            density,
            extinction_distance: extinction_distance.max(start),
            is_slab: false,
        };
    }

    if raw_density >= 5.0e-5 {
        let start = if hf.start_distance.is_finite() {
            hf.start_distance.clamp(0.0, 12_000.0)
        } else {
            0.0
        };
        let density = (raw_density * 0.72).clamp(5.0e-5, 3.2e-4);
        let max_opacity =
            (0.68 + smoothstep_f32(5.0e-5, 3.0e-4, raw_density) * 0.18).clamp(0.68, 0.86);
        if color[2] > 0.70 && color[2] > color[0] * 1.8 {
            color = [
                (color[0] * 0.88 + 0.012).clamp(color_floor, 1.6),
                (color[1] * 0.96 + 0.012).clamp(color_floor, 1.6),
                (color[2] * 1.55 + 0.060).clamp(color_floor, 2.2),
            ];
        }
        return FogLayerParams {
            color,
            start,
            max_opacity,
            height,
            height_falloff: DEFAULT_FOG_HEIGHT_FALLOFF,
            density,
            extinction_distance: extinction_distance.max(start),
            is_slab: true,
        };
    }

    let density_t = smoothstep_f32(8.0e-6, 2.0e-5, raw_density);
    let bright_t = smoothstep_f32(0.8, 2.0, raw_scale);
    let dense_t = (density_t * (0.55 + 0.45 * bright_t)).clamp(0.0, 1.0);
    let bright_mist_t = bright_t * smoothstep_f32(3.5e-6, 1.2e-5, raw_density);

    let raw_start = if hf.start_distance.is_finite() {
        hf.start_distance.clamp(500.0, 12_000.0)
    } else {
        4_000.0
    };
    let start_scale = if is_secondary {
        1.0
    } else {
        1.0 - 0.70 * dense_t - 0.15 * bright_mist_t * (1.0 - dense_t)
    };
    let start = (raw_start * start_scale).clamp(500.0, 12_000.0);

    let density_boost = 1.0 + 6.25 * dense_t + 1.5 * bright_mist_t * (1.0 - dense_t);
    let density = (raw_density * density_boost).clamp(1e-6, 1e-3);

    let base_max_opacity = (raw_density * 80_000.0).clamp(0.35, 0.72);
    let max_opacity =
        (base_max_opacity + 0.14 * dense_t + 0.06 * bright_mist_t * (1.0 - dense_t))
            .clamp(0.35, 0.86);

    FogLayerParams {
        color,
        start,
        max_opacity,
        height,
        height_falloff: DEFAULT_FOG_HEIGHT_FALLOFF,
        density,
        extinction_distance: extinction_distance.max(start),
        is_slab: true,
    }
}

impl FogParams {
    /// Distance/height fog disabled (`max_opacity = 0.0`).
    pub fn disabled() -> Self {
        Self {
            color: [0.45, 0.58, 0.74],
            start: 4_000.0,
            end: 24_000.0,
            max_opacity: 0.0,
            height: DEFAULT_FOG_HEIGHT,
            height_falloff: DEFAULT_FOG_HEIGHT_FALLOFF,
            density: 0.0,
            inscatter_strength: 0.0,
            is_slab: false,
            extinction_distance: 100_000_000.0,
            secondary: None,
            rim_color: None,
            lightmap_tint: None,
            sky_twilight_weight: 0.0,
            sky_time_of_day: None,
            aurora_intensity: 0.0,
            aurora_ribbon_phase: 0.0,
            aurora_primary_rgb: crate::daynight::AURORA_GLACIAL_PRIMARY_RGB,
            aurora_secondary_rgb: crate::daynight::AURORA_GLACIAL_SECONDARY_RGB,
            star_visibility: 0.0,
            star_twinkle_phase: 0.0,
            cloud_brightness: 1.0,
            sunlit_horizon_glow: 0.0,
            tod_specular_tint: None,
            sdf_shadow_params: [-0.45, 10.0, 2.0],
            sky_brightness_override: None,
            sky_cloud_brightness_override: None,
            sky_sun_spot_brightness_override: None,
            sky_cloud_cap_opacity_override: None,
            enable_aurora_override: None,
            sky_horizon_color_multiplier_override: None,
            sky_time_sec: 0.0,
            bl2_active_fog: None,
            bl2_active_fog2: None,
            has_scene_fog: false,
            raw_sky: None,
        }
    }

    /// Clean-room linear distance fog from `start` to `end` uu (`density = 0.0`).
    pub fn linear(color: [f32; 3], start: f32, end: f32, max_opacity: f32) -> Self {
        Self {
            color,
            start,
            end,
            max_opacity,
            height: DEFAULT_FOG_HEIGHT,
            height_falloff: 0.0,
            density: 0.0,
            inscatter_strength: 0.0,
            is_slab: false,
            extinction_distance: 100_000_000.0,
            secondary: None,
            ..Self::disabled()
        }
    }

    /// Clean-room UE3 Exponential Height Fog with reference plane `height` (world Z uu), vertical falloff
    /// `height_falloff`, base `density`, and directional sun inscattering (`0..=1`; UNVERIFIED).
    #[allow(clippy::too_many_arguments)]
    pub fn height_fog(
        color: [f32; 3],
        start: f32,
        density: f32,
        height: f32,
        height_falloff: f32,
        max_opacity: f32,
        inscatter_strength: f32,
    ) -> Self {
        Self {
            color,
            start,
            end: start + 25_000.0,
            max_opacity,
            height,
            height_falloff,
            density,
            inscatter_strength,
            is_slab: false,
            extinction_distance: 100_000_000.0_f32.max(start),
            secondary: None,
            ..Self::disabled()
        }
    }

    /// Derives single- or dual-layer UE3 Height Fog (`HeightFogComponent` or `ExponentialHeightFogComponent`)
    /// from `lights` and `exposure` (**UNVERIFIED** clean-room host calibration).
    pub fn from_scene(lights: &SceneLights, exposure: f32) -> Self {
        Self::from_scene_with_daynight(lights, exposure, None, None)
    }

    /// Zero-allocation stack-only [`FogParams`] builder supporting an optional live [`crate::daynight::DayNightSample`]
    /// and pre-computed `(sky_upper_linear, sky_lower_linear)` for the fallback sky-tinted fog case.
    fn from_scene_with_daynight(
        lights: &SceneLights,
        exposure: f32,
        sample: Option<&crate::daynight::DayNightSample>,
        sampled_sky: Option<([f32; 3], [f32; 3])>,
    ) -> Self {
        let exp = if exposure.is_finite() && exposure > 0.0 {
            exposure
        } else {
            1.0
        };
        let (layer0, layer1): (Option<HeightFogValues>, Option<HeightFogValues>) =
            if !lights.height_fogs.is_empty() {
                let target_idx = sample.and_then(|_| crate::daynight::target_height_fog_index(&lights.height_fogs));
                let l0 = lights.height_fogs.first().map(|hf| {
                    let v = HeightFogValues::from_height_fog(hf);
                    match (sample, target_idx) {
                        (Some(s), Some(0)) => v.with_daynight_sample(s),
                        _ => v,
                    }
                });
                let l1 = lights.height_fogs.get(1).map(|hf| {
                    let v = HeightFogValues::from_height_fog(hf);
                    match (sample, target_idx) {
                        (Some(s), Some(1)) => v.with_daynight_sample(s),
                        _ => v,
                    }
                });
                (l0, l1)
            } else if let Some(hf) = lights.height_fog.as_ref() {
                let mut v = HeightFogValues::from_height_fog(hf);
                if let Some(s) = sample
                    && !hf.kismet_activated
                    && !hf.is_exponential
                {
                    v = v.with_daynight_sample(s);
                }
                (Some(v), None)
            } else {
                (None, None)
            };

        if let Some(primary_hf) = layer0 {
            let l1 = calibrate_height_fog_layer_values(primary_hf, false);
            let secondary = layer1.map(|hf2| calibrate_height_fog_layer_values(hf2, true));
            // Exact BL2 active height-fog layers (`bEnabled = true`, `!kismet_activated`),
            // sorted descending by Height for disjoint `[H_{i+1}, H_i]` slabs (`ORACLE-LIVE-3`).
            let active_fogs = lights.active_height_fogs();
            let active_target =
                sample.and_then(|_| crate::daynight::target_height_fog_index(&active_fogs));
            let bl2_active_fog = active_fogs.first().map(|hf| {
                let mut v = HeightFogValues::from_height_fog(hf);
                if let (Some(s), Some(0)) = (sample, active_target) {
                    v = v.with_daynight_sample(s);
                }
                exact_height_fog_layer_values(v)
            });
            let bl2_active_fog2 = active_fogs.get(1).map(|hf| {
                let mut v = HeightFogValues::from_height_fog(hf);
                if let (Some(s), Some(1)) = (sample, active_target) {
                    v = v.with_daynight_sample(s);
                }
                exact_height_fog_layer_values(v)
            });
            return Self {
                color: l1.color,
                start: l1.start,
                end: l1.start + 25_000.0,
                max_opacity: l1.max_opacity,
                height: l1.height,
                height_falloff: l1.height_falloff,
                density: l1.density,
                inscatter_strength: DEFAULT_FOG_INSCATTER_STRENGTH,
                is_slab: l1.is_slab,
                extinction_distance: l1.extinction_distance,
                secondary,
                bl2_active_fog,
                bl2_active_fog2,
                has_scene_fog: true,
                ..Self::disabled()
            };
        }
        let color = match sampled_sky {
            Some((raw_upper, raw_lower)) => {
                let raw = [0, 1, 2].map(|k| (raw_upper[k] * 0.65 + raw_lower[k] * 0.35) * exp);
                let peak = raw[0].max(raw[1]).max(raw[2]);
                if peak > 0.02 && raw.iter().all(|c| c.is_finite()) {
                    raw.map(|c| c.clamp(0.08, 0.82))
                } else {
                    [0.45, 0.58, 0.74]
                }
            }
            None => match &lights.sky {
                Some(sky) => {
                    let raw = [0, 1, 2].map(|k| {
                        (sky.color[k] * sky.brightness * 0.65
                            + sky.lower_color[k] * sky.lower_brightness * 0.35)
                            * exp
                    });
                    let peak = raw[0].max(raw[1]).max(raw[2]);
                    if peak > 0.02 && raw.iter().all(|c| c.is_finite()) {
                        raw.map(|c| c.clamp(0.08, 0.82))
                    } else {
                        [0.45, 0.58, 0.74]
                    }
                }
                None => [0.45, 0.58, 0.74],
            },
        };
        Self::height_fog(
            color,
            3_500.0,
            1.4e-5,
            3_200.0,
            DEFAULT_FOG_HEIGHT_FALLOFF,
            0.60,
            DEFAULT_FOG_INSCATTER_STRENGTH,
        )
    }

    /// Clamps and replaces any non-finite field so GPU uniform packing never emits NaN or invalid bounds.
    pub fn sanitized(self) -> Self {
        let color = sanitize_rgb(self.color, [0.45, 0.58, 0.74]);
        let start = if self.start.is_finite() {
            self.start.max(0.0)
        } else {
            0.0
        };
        let end = if self.end.is_finite() {
            self.end.max(start)
        } else {
            start
        };
        let max_opacity = if self.max_opacity.is_finite() {
            self.max_opacity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let height = if self.height.is_finite() {
            self.height
        } else {
            DEFAULT_FOG_HEIGHT
        };
        let height_falloff = if self.height_falloff.is_finite() {
            self.height_falloff.clamp(0.0, 100.0)
        } else {
            0.0
        };
        let density = if self.density.is_finite() {
            self.density.clamp(0.0, 10.0)
        } else {
            0.0
        };
        let inscatter_strength = if self.inscatter_strength.is_finite() {
            self.inscatter_strength.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let extinction_distance = if self.extinction_distance.is_finite() && self.extinction_distance > 0.0 {
            self.extinction_distance
        } else {
            100_000_000.0
        };
        let secondary = self.secondary.map(FogLayerParams::sanitized).filter(|l| l.max_opacity > 0.0);
        let rim_color = self.rim_color.and_then(sanitize_rim_color);
        let lightmap_tint = self.lightmap_tint.filter(|t| t.iter().all(|c| c.is_finite() && *c >= 0.0));
        let tod_specular_tint = self.tod_specular_tint.filter(|t| t.iter().all(|c| c.is_finite() && *c >= 0.0));
        let sdf_shadow_params = [
            if self.sdf_shadow_params[0].is_finite() { self.sdf_shadow_params[0] } else { -0.45 },
            if self.sdf_shadow_params[1].is_finite() && self.sdf_shadow_params[1] > 0.0 { self.sdf_shadow_params[1].clamp(1.0, 100.0) } else { 10.0 },
            if self.sdf_shadow_params[2].is_finite() && self.sdf_shadow_params[2] > 0.0 { self.sdf_shadow_params[2].clamp(0.25, 16.0) } else { 2.0 },
        ];
        let sky_twilight_weight = if self.sky_twilight_weight.is_finite() {
            self.sky_twilight_weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let sky_time_of_day = self.sky_time_of_day.filter(|t| t.is_finite());
        let aurora = AuroraSkyParams {
            primary_rgb: self.aurora_primary_rgb,
            secondary_rgb: self.aurora_secondary_rgb,
            ribbon_phase: self.aurora_ribbon_phase,
            intensity: self.aurora_intensity,
        }
        .sanitized();
        let aurora_intensity = aurora.intensity;
        let aurora_ribbon_phase = aurora.ribbon_phase;
        let aurora_primary_rgb = aurora.primary_rgb;
        let aurora_secondary_rgb = aurora.secondary_rgb;
        let star_visibility = if self.star_visibility.is_finite() { self.star_visibility.clamp(0.0, 2.0) } else { 0.0 };
        let star_twinkle_phase = if self.star_twinkle_phase.is_finite() { self.star_twinkle_phase.rem_euclid(1.0) } else { 0.0 };
        let cloud_brightness = if self.cloud_brightness.is_finite() && self.cloud_brightness > 0.0 { self.cloud_brightness.clamp(0.0, 4.0) } else { 1.0 };
        let sunlit_horizon_glow = if self.sunlit_horizon_glow.is_finite() { self.sunlit_horizon_glow.clamp(0.0, 2.0) } else { 0.0 };
        Self {
            color,
            start,
            end,
            max_opacity,
            height,
            height_falloff,
            density,
            inscatter_strength,
            is_slab: self.is_slab,
            extinction_distance,
            secondary,
            rim_color,
            lightmap_tint,
            sky_twilight_weight,
            sky_time_of_day,
            aurora_intensity,
            aurora_ribbon_phase,
            aurora_primary_rgb,
            aurora_secondary_rgb,
            star_visibility,
            star_twinkle_phase,
            cloud_brightness,
            sunlit_horizon_glow,
            tod_specular_tint,
            sdf_shadow_params,
            sky_brightness_override: self.sky_brightness_override.filter(|v| v.is_finite() && *v > 0.0),
            sky_cloud_brightness_override: self.sky_cloud_brightness_override.filter(|v| v.is_finite() && *v >= 0.0),
            sky_sun_spot_brightness_override: self.sky_sun_spot_brightness_override.filter(|v| v.is_finite() && *v > 0.0),
            sky_cloud_cap_opacity_override: self.sky_cloud_cap_opacity_override.filter(|v| v.is_finite() && *v > 0.0),
            enable_aurora_override: self.enable_aurora_override.filter(|v| v.is_finite() && *v >= 0.0),
            sky_horizon_color_multiplier_override: self
                .sky_horizon_color_multiplier_override
                .filter(|rgb| rgb.iter().all(|c| c.is_finite() && *c >= 0.0)),
            sky_time_sec: sanitize_world_time_sec(self.sky_time_sec),
            bl2_active_fog: self.bl2_active_fog.map(FogLayerParams::sanitized),
            bl2_active_fog2: self.bl2_active_fog2.map(FogLayerParams::sanitized),
            has_scene_fog: self.has_scene_fog,
            raw_sky: self.raw_sky.filter(|(u, l)| {
                u.iter().all(|c| c.is_finite() && *c >= 0.0) && l.iter().all(|c| c.is_finite() && *c >= 0.0)
            }),
        }
    }

    /// Evaluates exact BL2 `(transmittance, inscatter_rgb)` on CPU (mirroring `HEIGHT_FOG_SHADER`
    /// with `bEnabled` filtering, disjoint slabs `[H_{i+1}, H_i]`, sharp ceiling at `Height`,
    /// `ExtinctionDistance -> T = 0`, and `1 / ln(2)` classic inscattering; `basepass_fog_sky_spec.md` §4.1-4.2).
    pub fn eval_height_fog_transmittance_and_inscatter(
        &self,
        eye_z: f32,
        frag_z: f32,
        z_view: f32,
    ) -> (f32, [f32; 3]) {
        if !eye_z.is_finite() || !frag_z.is_finite() || !z_view.is_finite() || z_view <= 0.0 {
            return (1.0, [0.0; 3]);
        }
        let fog = self.sanitized();
        let raw_ue3_exp = fog.has_scene_fog;
        let (p_col, p_start, p_end, p_max, p_dens, p_height, p_falloff, p_ext, p_slab, sec_layer) =
            if fog.has_scene_fog {
                match fog.bl2_active_fog {
                    Some(l1) => (
                        l1.color,
                        l1.start,
                        l1.start + 25_000.0,
                        l1.max_opacity,
                        l1.density,
                        l1.height,
                        l1.height_falloff,
                        l1.extinction_distance,
                        l1.is_slab,
                        fog.bl2_active_fog2,
                    ),
                    None => return (1.0, [0.0; 3]),
                }
            } else {
                (
                    fog.color,
                    fog.start,
                    fog.end,
                    fog.max_opacity,
                    fog.density,
                    fog.height,
                    fog.height_falloff,
                    fog.extinction_distance,
                    fog.is_slab,
                    fog.secondary,
                )
            };
        let f2_active = sec_layer.is_some_and(|l2| l2.max_opacity > 0.0 && l2.density > 0.0);
        if p_max <= 0.0 && !f2_active {
            return (1.0, [0.0; 3]);
        }
        if p_dens <= 0.0 && !f2_active {
            let t = eval_exact_fog_layer_t_cpu(
                eye_z, frag_z, z_view, p_start, p_end, p_max, p_height,
                p_falloff, 0.0, false, p_ext, raw_ue3_exp,
            );
            let f = 1.0 - t;
            return (t, [p_col[0] * f, p_col[1] * f, p_col[2] * f]);
        }
        if let Some(l2) = sec_layer
            && f2_active
            && p_slab
            && l2.is_slab
        {
            let p_layer = FogLayerParams {
                color: p_col,
                start: p_start,
                max_opacity: p_max,
                height: p_height,
                height_falloff: p_falloff,
                density: p_dens,
                extinction_distance: p_ext,
                is_slab: true,
            };
            let (top, bot) = if l2.height > p_height { (l2, p_layer) } else { (p_layer, l2) };
            let t_top = eval_classic_slab_transmittance_cpu(
                eye_z, frag_z, z_view, bot.height, top.height, top.start, top.density, top.extinction_distance,
            );
            let t_bot = eval_classic_slab_transmittance_cpu(
                eye_z, frag_z, z_view, -262_144.0, bot.height, bot.start, bot.density, bot.extinction_distance,
            );
            let t_total = t_top * t_bot;
            let insc = if eye_z >= bot.height {
                [0, 1, 2].map(|k| {
                    HEIGHT_FOG_INV_LN2 * ((1.0 - t_top) * top.color[k] + t_top * (1.0 - t_bot) * bot.color[k])
                })
            } else {
                [0, 1, 2].map(|k| {
                    HEIGHT_FOG_INV_LN2 * ((1.0 - t_bot) * bot.color[k] + t_bot * (1.0 - t_top) * top.color[k])
                })
            };
            return (t_total, insc);
        }
        let t0 = eval_exact_fog_layer_t_cpu(
            eye_z, frag_z, z_view, p_start, p_end, p_max, p_height,
            p_falloff, p_dens, p_slab, p_ext, raw_ue3_exp,
        );
        let scale0 = if p_slab && p_dens > 0.0 { HEIGHT_FOG_INV_LN2 } else { 1.0 };
        let mut t_total = t0;
        let mut insc = [0, 1, 2].map(|k| scale0 * (1.0 - t0) * p_col[k]);
        if let Some(l2) = sec_layer
            && f2_active
        {
            let t1 = eval_exact_fog_layer_t_cpu(
                eye_z, frag_z, z_view, l2.start, l2.start + 25_000.0, l2.max_opacity, l2.height,
                l2.height_falloff, l2.density, l2.is_slab, l2.extinction_distance, raw_ue3_exp,
            );
            let scale1 = if l2.is_slab { HEIGHT_FOG_INV_LN2 } else { 1.0 };
            for k in 0..3 {
                insc[k] += t_total * scale1 * (1.0 - t1) * l2.color[k];
            }
            t_total *= t1;
        }
        (t_total, insc)
    }

    /// Legacy CPU mirror of single- or dual-layer height fog opacity factor `0..=max_opacity`
    /// (preserved for backwards-compatible tests; exact BL2 GPU rendering and exact CPU parity
    /// use [`Self::eval_height_fog_transmittance_and_inscatter`]).
    pub fn eval_height_fog_factor(&self, eye_z: f32, frag_z: f32, dist: f32) -> f32 {
        let fog = self.sanitized();
        let f1 = eval_legacy_fog_layer_cpu(
            eye_z, frag_z, dist, fog.start, fog.end, fog.max_opacity, fog.height,
            fog.height_falloff, fog.density, fog.is_slab, fog.extinction_distance,
        );
        match fog.secondary {
            Some(l2) if l2.max_opacity > 0.0 => {
                let f2 = eval_legacy_fog_layer_cpu(
                    eye_z, frag_z, dist, l2.start, l2.start + 25_000.0, l2.max_opacity,
                    l2.height, l2.height_falloff, l2.density, l2.is_slab, l2.extinction_distance,
                );
                let combined = 1.0 - (1.0 - f1) * (1.0 - f2);
                combined.clamp(0.0, fog.max_opacity.max(l2.max_opacity))
            }
            _ => f1,
        }
    }

    /// Clean-room CPU mirror of sky-dome horizon height-fog opacity `1.0 - T` along unit `ray_dir_z` (`-1..=1`).
    /// Uses exact BL2 ray-slab intersection over the virtual sky dome distance (zero `zenith_clear` hack!).
    pub fn eval_sky_horizon_fog_factor(&self, eye_z: f32, ray_dir_z: f32) -> f32 {
        if !eye_z.is_finite() || !ray_dir_z.is_finite() {
            return 0.0;
        }
        let fog = self.sanitized();
        let rz = ray_dir_z.clamp(-1.0, 1.0);
        let sky_dist = 100_000.0_f32;
        let sky_end_z = eye_z + rz * sky_dist;
        let (t, _) = fog.eval_height_fog_transmittance_and_inscatter(eye_z, sky_end_z, sky_dist);
        (1.0 - t).clamp(0.0, 1.0)
    }
}

impl Default for FogParams {
    fn default() -> Self {
        Self::disabled()
    }
}

/// The scene's light as the shader takes it.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lighting {
    /// The direction toward the sun (normalised in the shader).
    pub sun_direction: [f32; 3],
    /// Linear colour times brightness.
    pub sun: [f32; 3],
    /// The sky light's upper and lower hemispheres, linear colour times brightness.
    pub sky_upper: [f32; 3],
    pub sky_lower: [f32; 3],
    /// What the lit sum is multiplied by.
    pub exposure: f32,
    /// Shared linear distance fog (disabled by default in [`Lighting::viewer`]; UNVERIFIED).
    pub fog: FogParams,
}

impl Lighting {
    /// Stage 2's viewer constants: [`SUN_DIRECTION`], [`SUN`] and [`AMBIENT`] in both hemispheres, exposure 1,
    /// distance fog disabled.
    pub fn viewer() -> Lighting {
        Lighting {
            sun_direction: SUN_DIRECTION,
            sun: [SUN; 3],
            sky_upper: [AMBIENT; 3],
            sky_lower: [AMBIENT; 3],
            exposure: 1.0,
            fog: FogParams::disabled(),
        }
    }

    /// Returns a copy of this lighting preset with `fog` applied (preserving any existing `rim_color`
    /// and dynamic Day/Night `lightmap_tint` unless `fog` carries them).
    pub fn with_fog(mut self, mut fog: FogParams) -> Lighting {
        if fog.rim_color.is_none() {
            fog.rim_color = self.fog.rim_color;
        }
        if fog.lightmap_tint.is_none() {
            fog.lightmap_tint = self.fog.lightmap_tint;
            fog.sky_twilight_weight = self.fog.sky_twilight_weight;
        }
        if fog.tod_specular_tint.is_none() {
            fog.tod_specular_tint = self.fog.tod_specular_tint;
        }
        if fog.sdf_shadow_params == [-0.45, 10.0, 2.0] {
            fog.sdf_shadow_params = self.fog.sdf_shadow_params;
        }
        if fog.sky_brightness_override.is_none() {
            fog.sky_brightness_override = self.fog.sky_brightness_override;
        }
        if fog.sky_cloud_brightness_override.is_none() {
            fog.sky_cloud_brightness_override = self.fog.sky_cloud_brightness_override;
        }
        if fog.sky_sun_spot_brightness_override.is_none() {
            fog.sky_sun_spot_brightness_override = self.fog.sky_sun_spot_brightness_override;
        }
        if fog.sky_cloud_cap_opacity_override.is_none() {
            fog.sky_cloud_cap_opacity_override = self.fog.sky_cloud_cap_opacity_override;
        }
        if fog.enable_aurora_override.is_none() {
            fog.enable_aurora_override = self.fog.enable_aurora_override;
        }
        if fog.sky_horizon_color_multiplier_override.is_none() {
            fog.sky_horizon_color_multiplier_override =
                self.fog.sky_horizon_color_multiplier_override;
        }
        if fog.sky_time_sec == 0.0 {
            fog.sky_time_sec = self.fog.sky_time_sec;
        }
        if fog.raw_sky.is_none() {
            fog.raw_sky = self.fog.raw_sky;
        }
        if fog.sky_time_of_day.is_none() {
            fog.sky_time_of_day = self.fog.sky_time_of_day;
        }
        if fog.aurora_intensity == 0.0
            && fog.star_visibility == 0.0
            && fog.sunlit_horizon_glow == 0.0
            && (fog.cloud_brightness - 1.0).abs() < 1e-6
        {
            fog.aurora_intensity = self.fog.aurora_intensity;
            fog.aurora_ribbon_phase = self.fog.aurora_ribbon_phase;
            fog.aurora_primary_rgb = self.fog.aurora_primary_rgb;
            fog.aurora_secondary_rgb = self.fog.aurora_secondary_rgb;
            fog.star_visibility = self.fog.star_visibility;
            fog.star_twinkle_phase = self.fog.star_twinkle_phase;
            fog.cloud_brightness = self.fog.cloud_brightness;
            fog.sunlit_horizon_glow = self.fog.sunlit_horizon_glow;
        }
        self.fog = fog;
        self
    }

    /// Attaches [`crate::daynight::CelestialSkyState`] aurora, starfield, sunlit cloud brightness,
    /// and solar horizon glow parameters onto this [`Lighting`] preset (**UNVERIFIED**).
    pub fn with_celestial_sky(mut self, sky: &crate::daynight::CelestialSkyState) -> Lighting {
        let aurora = AuroraSkyParams::from_celestial_sky(sky);
        self.fog.aurora_intensity = aurora.intensity;
        self.fog.aurora_ribbon_phase = aurora.ribbon_phase;
        self.fog.aurora_primary_rgb = aurora.primary_rgb;
        self.fog.aurora_secondary_rgb = aurora.secondary_rgb;
        self.fog.star_visibility = if sky.star_visibility.is_finite() { sky.star_visibility.clamp(0.0, 2.0) } else { 0.0 };
        self.fog.star_twinkle_phase = if sky.star_twinkle_phase.is_finite() { sky.star_twinkle_phase.rem_euclid(1.0) } else { 0.0 };
        self.fog.cloud_brightness = if sky.cloud_brightness.is_finite() && sky.cloud_brightness > 0.0 { sky.cloud_brightness.clamp(0.0, 4.0) } else { 1.0 };
        self.fog.sunlit_horizon_glow = if sky.sunlit_horizon_glow.is_finite() { sky.sunlit_horizon_glow.clamp(0.0, 2.0) } else { 0.0 };
        self
    }

    /// Returns the optional dynamic sky `Time_of_Day` override carried by this lighting preset (**UNVERIFIED**).
    pub fn sky_time_of_day(&self) -> Option<f32> {
        self.fog.sky_time_of_day.filter(|t| t.is_finite())
    }

    /// Returns a copy of this lighting preset with an explicit sky `Time_of_Day` override
    /// driving the sky dome strip column (`material.sky.x` / `globals.fog2_extra.z`; **UNVERIFIED**).
    pub fn with_sky_time_of_day(mut self, time_of_day: Option<f32>) -> Lighting {
        self.fog.sky_time_of_day = time_of_day.filter(|t| t.is_finite());
        self
    }

    /// Returns the sanitized live world/sky animation time (seconds, defaulting to `0.0`).
    pub fn world_time_sec(&self) -> f32 {
        sanitize_world_time_sec(self.fog.sky_time_sec)
    }

    /// Returns a copy of this lighting preset with live world/sky animation time (`sky_time_sec`)
    /// sanitized into `[0.0, WORLD_TIME_WRAP_SECS)`.
    pub fn with_world_time_sec(mut self, secs: f32) -> Lighting {
        self.fog.sky_time_sec = sanitize_world_time_sec(secs);
        self
    }

    /// Returns the optional cooked `PostProcessSettings.RimShader_Color` linear RGB tint carried by
    /// this lighting preset (**UNVERIFIED**).
    pub fn rim_color(&self) -> Option<[f32; 3]> {
        self.fog.rim_color.and_then(sanitize_rim_color)
    }

    /// Returns a copy of this lighting preset with `rim_color` (`RimShader_Color`) applied (**UNVERIFIED**).
    pub fn with_rim_color(mut self, rim_color: Option<[f32; 3]>) -> Lighting {
        self.fog.rim_color = rim_color.and_then(sanitize_rim_color);
        self
    }

    /// Returns a copy of this lighting preset with cooked `LightmassSettings` SDF `ShadowMap2D`
    /// decode parameters (`SdfShadowParameters` from `lightmap.rs`) applied.
    pub fn with_sdf_shadow_params(mut self, sdf: crate::lightmap::SdfShadowParameters) -> Lighting {
        let [px, py, pz] = [sdf.p_x, sdf.p_y, sdf.shadow_exponent];
        if px.is_finite() && py.is_finite() && pz.is_finite() {
            self.fog.sdf_shadow_params = [px, py, pz];
        }
        self
    }

    /// Converts this lighting + fog preset into [`TerrainLightingUniform`] so terrain matches static meshes.
    pub fn to_terrain_uniform(&self) -> TerrainLightingUniform {
        let fog = self.fog.sanitized();
        TerrainLightingUniform::from_lighting(self)
            .with_fog_params(&fog)
            .with_rim_color(self.rim_color())
    }

    /// Converts this lighting + fog preset into [`BspLightingUniform`] so BSP matches static meshes.
    pub fn to_bsp_uniform(&self) -> BspLightingUniform {
        let fog = self.fog.sanitized();
        BspLightingUniform::from_scene_lighting(self, BspFogParams::from_fog_params(&fog))
            .with_rim_color(self.rim_color())
    }

    /// From the packages' lights: the sun's colour times brightness along its direction, the sky light's two
    /// hemispheres (augmented with a sun-proportional outdoor sky/ground GI bounce floor so unlightmapped movable
    /// `InterpActor`s, BSP walls, and terrain slopes stay legible in shadow rather than collapsing when
    /// `Sun.Brightness >> SkyLight.Brightness`, matching UE3's missing `DynamicLightEnvironmentComponent` /
    /// `IndirectLightingCache`; **UNVERIFIED**), and clean-room horizon distance fog. The exposure maps the brightest
    /// raw direct sum (`sun + raw_upper`) to 1 so baked lightmaps stay calibrated. [`Lighting::viewer`] when the
    /// scene has no directional light.
    pub fn from_scene(lights: &SceneLights) -> Lighting {
        let Some(sun) = &lights.sun else {
            return Lighting::viewer();
        };
        let scale = |c: [f32; 3], b: f32| c.map(|v| v * b);
        // Hemisphere diffuse irradiance calibration (`0.35x` on cooked `SkyLight`, `UNVERIFIED`
        // host calibration): prevents outdoor blue SkyLight from double-lifting shadowed snow/rock
        // troughs and dark wreckage (`ref_01` `ComShipRib`, `ref_02..04` shadow ratios) on top of
        // baked Lightmass indirect bounce while keeping sunlit snow & glacier cliffs bright.
        const RAW_SKYLIGHT_IRRADIANCE_SCALE: f32 = 0.35;
        let (raw_upper, raw_lower) = match &lights.sky {
            Some(s) => (
                scale(s.color, s.brightness * RAW_SKYLIGHT_IRRADIANCE_SCALE),
                scale(s.lower_color, s.lower_brightness * RAW_SKYLIGHT_IRRADIANCE_SCALE),
            ),
            None => ([0.0; 3], [0.0; 3]),
        };
        let sun_light = scale(sun.color, sun.brightness);
        let peak = (0..3)
            .map(|k| sun_light[k] + raw_upper[k])
            .fold(0.0f32, f32::max);
        let exposure = if peak > 0.0 && peak.is_finite() {
            1.0 / peak
        } else {
            1.0
        };
        let mut fog = FogParams::from_scene(lights, exposure);
        // Wire dominant lightmap D_tod and S_tod (`basepass_fog_sky_spec.md` §1.3) and SDF
        // ShadowMap2D parameters `(P_x, P_y, P_z)` (§1.5), plus raw cooked SkyLight (§1.4).
        // `daynight::compute_dominant_lightmap_tod` applies `B^2 / B_lm`; divide out the extra
        // `sun.brightness` factor when `sun.brightness > 1.0` so `D_tod` scales linearly
        // (`B / B_lm`), preventing 3x electric-cyan `DominantBouncemap` oversaturation on high-sun
        // maps like `Glacial_P` (`B = 3.0`) while staying exact at `B <= 1.0` (`UNVERIFIED` live).
        let (raw_d_tod, s_tod) = lights.dominant_lightmap_tod();
        let d_tod = normalize_dominant_lightmap_tod(raw_d_tod, sun.brightness);
        fog.lightmap_tint = Some(d_tod);
        fog.tod_specular_tint = Some(s_tod);
        fog.sdf_shadow_params = lights.sun_tod.sdf_shadow_params();
        fog.raw_sky = Some((raw_upper, raw_lower));
        if let Some(sm) = lights.sky_matinee {
            fog.sky_brightness_override = sm.sky_brightness;
            fog.sky_cloud_brightness_override = sm.cloud_brightness;
            fog.sky_cloud_cap_opacity_override = sm.cloud_cap_opacity;
            fog.sky_sun_spot_brightness_override = sm.sun_spot_brightness;
            if let Some(tod) = sm.sky_time_of_day {
                fog.sky_time_of_day = Some(tod);
            }
            if let Some(a) = sm.enable_aurora {
                fog.aurora_intensity = a.clamp(0.0, 2.0);
                fog.enable_aurora_override = Some(a.clamp(0.0, 2.0));
            }
        }
        // Note: `ext.moon_horizon_color_multiplier` belongs to the `Moon` Matinee group (values
        // `14.0` daytime / `71.3` sunset) and must NOT override `Mat_SkyTimeOfDay_Master`'s cooked
        // `Horizion_track_color_multiplier` (`0.201` in `Mati_Sky_Dynamic_INST`); leave
        // `sky_horizon_color_multiplier_override` unset so the sky dome keeps its cooked value.
        let (sky_upper, sky_lower) =
            calibrate_outdoor_gi_hemisphere(sun_light, raw_upper, raw_lower);
        let rim_color = lights
            .post_process
            .as_ref()
            .and_then(|pp| pp.rim_shader_color)
            .and_then(sanitize_rim_color);
        let mut out = Lighting {
            sun_direction: sun.toward(),
            sun: sun_light,
            sky_upper,
            sky_lower,
            exposure,
            fog,
        }
        .with_rim_color(rim_color);
        if let Some(celestial) = &lights.celestial_sky {
            out = out.with_celestial_sky(celestial);
            if let Some(a) = lights.sky_matinee.and_then(|sm| sm.enable_aurora) {
                out.fog.aurora_intensity = a.clamp(0.0, 2.0);
            }
        }
        out
    }

    /// Re-evaluates [`Lighting`] from `lights` with a live [`crate::daynight::DayNightSample`]
    /// applied on the stack (**zero heap allocations**), updating exact `D_tod`/`S_tod`,
    /// `SkyLight`, and `HeightFog` while preserving `rim_color` and Matinee sky overrides
    /// (**UNVERIFIED** live runtime progression).
    pub fn with_daynight_sample(
        &self,
        lights: &SceneLights,
        sample: &crate::daynight::DayNightSample,
    ) -> Lighting {
        let Some(sun) = &lights.sun else {
            return *self;
        };
        let finite_rgb = |opt: Option<[f32; 3]>, fallback: [f32; 3]| match opt {
            Some(rgb) if rgb.iter().all(|c| c.is_finite()) => {
                [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)]
            }
            _ => fallback,
        };
        let finite_nonneg = |opt: Option<f32>, fallback: f32| match opt {
            Some(v) if v.is_finite() && v >= 0.0 => v,
            _ => fallback,
        };
        let scale = |c: [f32; 3], b: f32| c.map(|v| v * b);

        let sun_color = finite_rgb(sample.sun_color, sun.color);
        let sun_brightness = finite_nonneg(sample.sun_brightness, sun.brightness);
        let sun_light = scale(sun_color, sun_brightness);

        const RAW_SKYLIGHT_IRRADIANCE_SCALE: f32 = 0.35;
        let (raw_upper, raw_lower, sampled_sky) = match &lights.sky {
            Some(s) => {
                let uc = finite_rgb(sample.sky_upper_color, s.color);
                let ub = finite_nonneg(sample.sky_upper_brightness, s.brightness);
                let lc = finite_rgb(sample.sky_lower_color, s.lower_color);
                let lb = finite_nonneg(sample.sky_lower_brightness, s.lower_brightness);
                let u = scale(uc, ub * RAW_SKYLIGHT_IRRADIANCE_SCALE);
                let l = scale(lc, lb * RAW_SKYLIGHT_IRRADIANCE_SCALE);
                (u, l, Some((u, l)))
            }
            None => ([0.0; 3], [0.0; 3], None),
        };

        let peak = (0..3)
            .map(|k| sun_light[k] + raw_upper[k])
            .fold(0.0f32, f32::max);
        let exposure = if peak > 0.0 && peak.is_finite() {
            1.0 / peak
        } else {
            1.0
        };
        let mut fog = FogParams::from_scene_with_daynight(lights, exposure, Some(sample), sampled_sky);
        let (raw_d_tod, s_tod) = lights.sun_tod.dominant_lightmap_tod(sun_brightness);
        let d_tod = normalize_dominant_lightmap_tod(raw_d_tod, sun_brightness);
        fog.lightmap_tint = Some(d_tod);
        fog.tod_specular_tint = Some(s_tod);
        fog.sdf_shadow_params = lights.sun_tod.sdf_shadow_params();
        fog.raw_sky = Some((raw_upper, raw_lower));
        fog.sky_brightness_override = self.fog.sky_brightness_override;
        fog.sky_cloud_brightness_override = self.fog.sky_cloud_brightness_override;
        fog.sky_sun_spot_brightness_override = self.fog.sky_sun_spot_brightness_override;
        fog.sky_cloud_cap_opacity_override = self.fog.sky_cloud_cap_opacity_override;
        fog.enable_aurora_override = self.fog.enable_aurora_override;
        fog.sky_horizon_color_multiplier_override = self.fog.sky_horizon_color_multiplier_override;
        fog.sky_time_sec = self.fog.sky_time_sec;
        fog.sky_time_of_day = self.fog.sky_time_of_day;
        let (sky_upper, sky_lower) =
            calibrate_outdoor_gi_hemisphere(sun_light, raw_upper, raw_lower);
        let rim_color = lights
            .post_process
            .as_ref()
            .and_then(|pp| pp.rim_shader_color)
            .and_then(sanitize_rim_color)
            .or_else(|| self.rim_color());
        let mut out = Lighting {
            sun_direction: sun.toward(),
            sun: sun_light,
            sky_upper,
            sky_lower,
            exposure,
            fog,
        }
        .with_rim_color(rim_color);
        if let Some(celestial) = &lights.celestial_sky {
            out = out.with_celestial_sky(celestial);
        } else {
            out.fog.aurora_intensity = self.fog.aurora_intensity;
            out.fog.aurora_ribbon_phase = self.fog.aurora_ribbon_phase;
            out.fog.aurora_primary_rgb = self.fog.aurora_primary_rgb;
            out.fog.aurora_secondary_rgb = self.fog.aurora_secondary_rgb;
            out.fog.star_visibility = self.fog.star_visibility;
            out.fog.star_twinkle_phase = self.fog.star_twinkle_phase;
            out.fog.cloud_brightness = self.fog.cloud_brightness;
            out.fog.sunlit_horizon_glow = self.fog.sunlit_horizon_glow;
        }
        out
    }
}

/// Linear Rec.601 luminance helper for sky/sun indirect hemisphere calibration.
pub(super) fn linear_luma(rgb: [f32; 3]) -> f32 {
    0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2]
}

/// Normalizes `rgb` to unit luminance with per-channel saturation guard (`[0.25, 2.2]`), or returns `fallback`.
pub(super) fn unit_luma_tint(rgb: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    if !rgb.iter().all(|c| c.is_finite() && *c >= 0.0) {
        return fallback;
    }
    let luma = linear_luma(rgb);
    if !luma.is_finite() || luma <= 1e-4 {
        return fallback;
    }
    let clamped = rgb.map(|c| (c / luma).clamp(0.25, 2.2));
    let clamped_luma = linear_luma(clamped);
    if clamped_luma.is_finite() && clamped_luma > 1e-4 {
        clamped.map(|c| c / clamped_luma)
    } else {
        fallback
    }
}

/// Sky/ground GI hemisphere lift for unlightmapped movers (`LightMode::None`; exact lightmapped
/// BasePass uses raw cooked `SkyLight` via `FogParams.raw_sky`).
pub(super) fn calibrate_outdoor_gi_hemisphere(
    sun: [f32; 3],
    raw_upper: [f32; 3],
    raw_lower: [f32; 3],
) -> ([f32; 3], [f32; 3]) {
    calibrate_outdoor_gi_hemisphere_with_fog(sun, raw_upper, raw_lower, None)
}

pub(super) fn calibrate_outdoor_gi_hemisphere_with_fog(
    sun: [f32; 3],
    raw_upper: [f32; 3],
    raw_lower: [f32; 3],
    fog_color: Option<[f32; 3]>,
) -> ([f32; 3], [f32; 3]) {
    if !sun.iter().all(|c| c.is_finite() && *c >= 0.0) {
        return (raw_upper, raw_lower);
    }
    let sun_luma = linear_luma(sun);
    if !sun_luma.is_finite() || sun_luma <= 1e-4 {
        return (raw_upper, raw_lower);
    }
    let sun_tint = unit_luma_tint(sun, [1.0, 1.0, 1.0]);

    let lower_is_cool = raw_lower.iter().all(|c| c.is_finite() && *c >= 0.0)
        && raw_lower[2] > raw_lower[0] * 1.15
        && raw_lower[2] > 1e-4;
    let fog_is_bright_cool = fog_color.is_some_and(|fc| {
        fc.iter().all(|c| c.is_finite() && *c >= 0.0)
            && fc[2] > 0.65
            && fc[2] > fc[0] * 1.20
    });
    let is_cool_snow_gi = lower_is_cool || fog_is_bright_cool;

    let raw_upper_luma = linear_luma(raw_upper).max(0.0);
    let min_upper_luma = sun_luma * MIN_SKY_UPPER_SUN_RATIO;
    let sky_upper = if raw_upper_luma < min_upper_luma {
        let sky_tint = unit_luma_tint(raw_upper, DEFAULT_SKY_GI_TINT);
        let bounce_tint = unit_luma_tint(
            [0, 1, 2].map(|k| 0.35 * sky_tint[k] + 0.65 * sun_tint[k]),
            DEFAULT_SKY_GI_TINT,
        );
        let deficit = min_upper_luma - raw_upper_luma;
        [0, 1, 2].map(|k| raw_upper[k] + bounce_tint[k] * deficit)
    } else {
        raw_upper
    };

    let raw_lower_luma = linear_luma(raw_lower).max(0.0);
    let min_lower_luma = sun_luma * MIN_SKY_LOWER_SUN_RATIO;
    let sky_lower = if raw_lower_luma < min_lower_luma {
        let bounce_tint = if is_cool_snow_gi {
            // Cool arctic snow ground bounce: derive chromaticity from the scene's own cool sky/fog
            // instead of warm desert brown DEFAULT_GROUND_GI_TINT (live Glacial_P parity; UNVERIFIED).
            let cool_ref = fog_color
                .filter(|fc| fc.iter().all(|c| c.is_finite() && *c >= 0.0) && linear_luma(*fc) > 1e-4)
                .map(|fc| unit_luma_tint(fc, COOL_SNOW_GROUND_GI_TINT))
                .unwrap_or_else(|| unit_luma_tint(raw_upper, COOL_SNOW_GROUND_GI_TINT));
            let ground_tint = unit_luma_tint(raw_lower, cool_ref);
            unit_luma_tint(
                [0, 1, 2].map(|k| 0.65 * ground_tint[k] + 0.35 * cool_ref[k]),
                COOL_SNOW_GROUND_GI_TINT,
            )
        } else {
            let ground_tint = unit_luma_tint(raw_lower, DEFAULT_GROUND_GI_TINT);
            unit_luma_tint(
                [0, 1, 2].map(|k| 0.60 * ground_tint[k] + 0.40 * sun_tint[k]),
                DEFAULT_GROUND_GI_TINT,
            )
        };
        let deficit = min_lower_luma - raw_lower_luma;
        [0, 1, 2].map(|k| raw_lower[k] + bounce_tint[k] * deficit)
    } else {
        raw_lower
    };

    (sky_upper, sky_lower)
}

/// How a batch is drawn, in frame order: the sky first, then opaque (depth pre-pass + `Equal` color
/// pass), then alpha-tested masked (`GreaterEqual` with depth writes), then the blended ones back to front.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Pass {
    Sky,
    Opaque,
    Masked,
    Translucent,
    Additive,
    Modulate,
}

impl Pass {
    pub(super) fn of(slot: Option<&MaterialSlot>) -> Pass {
        match slot {
            Some(s) if s.sky.is_some() => Pass::Sky,
            Some(s) => match s.blend {
                Blend::Masked => Pass::Masked,
                Blend::Translucent => Pass::Translucent,
                Blend::Additive => Pass::Additive,
                Blend::Modulate => Pass::Modulate,
                _ => Pass::Opaque,
            },
            None => Pass::Opaque,
        }
    }

    pub(super) fn blended(self) -> bool {
        matches!(self, Pass::Translucent | Pass::Additive | Pass::Modulate)
    }

    /// The shader's alpha mode: 0 opaque, 1 translucent (alpha kept), 2 additive, 3 modulate.
    fn alpha_mode(self) -> f32 {
        match self {
            Pass::Translucent => 1.0,
            Pass::Additive => 2.0,
            Pass::Modulate => 3.0,
            _ => 0.0,
        }
    }

    pub(super) fn to_sm3_pass(self) -> Sm3PassKind {
        match self {
            Pass::Sky => Sm3PassKind::Sky,
            Pass::Opaque => Sm3PassKind::Opaque,
            Pass::Masked => Sm3PassKind::Masked,
            Pass::Translucent => Sm3PassKind::Translucent,
            Pass::Additive => Sm3PassKind::Additive,
            Pass::Modulate => Sm3PassKind::Modulate,
        }
    }
}

/// Bytes of one material uniform: colour/tint, parameters, sky inputs, flags (incl. normal & rim strength),
/// emissive colour (+ has_specular_map), specular colour + power, world-up snow top-coating, and 10 extended
/// W8-4 master-material/decal `vec4<f32>` rows (17 x vec4 = 272 bytes, 16-byte aligned).
pub(super) const MATERIAL_BYTES: u64 = 272;

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ExtraTexAvailability {
    pub(super) has_mw_masks: bool,
    pub(super) has_rocks_snow: bool,
    pub(super) has_rocks_noise: bool,
    pub(super) has_igloo_snow: bool,
}

/// A slot's uniform (the shader's `Material`).
pub(super) fn material_bytes(
    slot: Option<&MaterialSlot>,
    pass: Pass,
    normal_strength: f32,
    emissive_color: [f32; 3],
    has_specular_map: bool,
) -> Vec<u8> {
    material_bytes_with_extras(
        slot,
        pass,
        normal_strength,
        emissive_color,
        has_specular_map,
        None,
        ExtraTexAvailability::default(),
    )
}

/// Whether `slot_path` identifies `Master_ArauraBorealis` / `Mat_Aurora` 3D sky aurora ribbons.
pub(super) fn is_borealis_aurora_slot(slot_path: &str) -> bool {
    let lower = slot_path.to_ascii_lowercase();
    lower.contains("arauraborealis") || lower.contains("auroraborealis") || lower.ends_with(".mat_aurora")
}

/// A slot's uniform (the shader's `Material`), optionally overriding the sky strip column `material.sky.x`
/// when `sky_time_of_day` is `Some(t)`. For `Pass::Sky`, `has_specular_map` carries `has_sky_masks`
/// (`Masks` / `Sky_Multi2` bound in `emissive_map`).
pub(super) fn material_bytes_with_sky_time_of_day(
    slot: Option<&MaterialSlot>,
    pass: Pass,
    normal_strength: f32,
    emissive_color: [f32; 3],
    has_specular_map: bool,
    sky_time_of_day: Option<f32>,
) -> Vec<u8> {
    material_bytes_with_extras(
        slot,
        pass,
        normal_strength,
        emissive_color,
        has_specular_map,
        sky_time_of_day,
        ExtraTexAvailability::default(),
    )
}

pub(super) fn material_bytes_with_extras(
    slot: Option<&MaterialSlot>,
    pass: Pass,
    normal_strength: f32,
    emissive_color: [f32; 3],
    has_specular_map: bool,
    sky_time_of_day: Option<f32>,
    extras_tex: ExtraTexAvailability,
) -> Vec<u8> {
    let mut v = [0f32; (MATERIAL_BYTES / 4) as usize];
    // Constant colour for untextured constant slots; otherwise diffuse_tint multiplier (avoiding double-tinting).
    let color = slot
        .and_then(|s| s.constant)
        .map(|c| sanitize_rgb(c, [1.0, 1.0, 1.0]))
        .unwrap_or_else(|| {
            slot.map(|s| sanitize_rgb(s.diffuse_tint, [1.0, 1.0, 1.0]))
                .unwrap_or([1.0, 1.0, 1.0])
        });
    v[..3].copy_from_slice(&color);
    v[3] = 1.0;
    let is_unlit = slot.is_some_and(|s| s.unlit || s.sky.is_some()) || pass == Pass::Sky;
    let allow_fog = slot.is_none_or(|s| !(s.specular_power.is_finite() && s.specular_power < 0.0));
    if let Some(s) = slot {
        v[4] = s.clip;
        v[5] = f32::from(u8::from(s.unlit || s.sky.is_some()));
        v[6] = f32::from(u8::from(s.blend == Blend::Masked));
        v[7] = pass.alpha_mode();
        if let Some(sky) = &s.sky {
            v[8] = sky_time_of_day
                .and_then(normalize_sky_time_column)
                .unwrap_or_else(|| sky.column());
            v[9] = sky.sky_brightness;
            v[10] = sky.cloud_brightness;
            v[11] = sky.effective_cloud_cap_opacity();
            v[12] = 1.0;
            v[13] = SKY_HORIZON_ROW;
        } else {
            if !allow_fog {
                // Non-sky materials never read `material.sky.w` for cloud opacity; pack `1.0` to bypass height fog (UNVERIFIED).
                v[11] = 1.0;
            }
            let (_, is_master_world_vcolor) =
                crate::material::unpack_specular_power_and_master_world(s.specular_power);
            let mut mat_flags = crate::material::material_shader_flags_for_slot(
                &s.path,
                s.blend,
                is_unlit,
                &s.diffuse,
                is_master_world_vcolor,
            );
            if is_borealis_aurora_slot(&s.path) {
                mat_flags |= MATERIAL_FLAG_BOREALIS_AURORA;
            }
            if s.blend == Blend::Masked && is_menumap_foliage_slot(&s.path) {
                mat_flags |= MATERIAL_FLAG_FOLIAGE_LUMA_MASK;
            }
            if let Some(extra) = s.extra.as_deref() {
                if let Some(decal) = extra.decal_spec {
                    mat_flags |= MATERIAL_FLAG_DECAL_SPEC;
                    // Clear legacy charcoal-alpha grafitto bit so exact BLEND_Modulate / BLEND_Translucent
                    // DecalMaterialSpec takes precedence cleanly.
                    mat_flags &= !16u32;
                    match decal.channel_mode {
                        crate::draw::DecalChannelMode::Rgb => {
                            v[28] = 0.0;
                        }
                        crate::draw::DecalChannelMode::BlueChannel => {
                            v[28] = 1.0;
                        }
                        crate::draw::DecalChannelMode::GreenChannelNeutralLerp { neutral_lerp } => {
                            v[28] = 2.0;
                            v[30] = neutral_lerp[0];
                            v[31] = neutral_lerp[1];
                            v[32] = neutral_lerp[2];
                        }
                        crate::draw::DecalChannelMode::RgbPlusBrightness { brightness } => {
                            v[28] = 3.0;
                            v[29] = if brightness.is_finite() { brightness } else { 0.2 };
                        }
                        crate::draw::DecalChannelMode::TranslucentRedAlpha {
                            diffuse_scale,
                            alpha_scale,
                        } => {
                            v[28] = 4.0;
                            v[29] = if alpha_scale.is_finite() { alpha_scale } else { 1.0 };
                            v[33] = diffuse_scale[0];
                            v[34] = diffuse_scale[1];
                            v[35] = diffuse_scale[2];
                        }
                        crate::draw::DecalChannelMode::TranslucentConstantRedAlpha {
                            constant_diffuse,
                            alpha_scale,
                        } => {
                            v[28] = 5.0;
                            v[29] = if alpha_scale.is_finite() { alpha_scale } else { 1.0 };
                            v[30] = constant_diffuse[0];
                            v[31] = constant_diffuse[1];
                            v[32] = constant_diffuse[2];
                        }
                    }
                } else if let Some(igloo) = &extra.master_igloo_walls {
                    mat_flags |= MATERIAL_FLAG_MASTER_IGLOO_WALLS;
                    v[28] = igloo.diffuse_uv_scale[0];
                    v[29] = igloo.diffuse_uv_scale[1];
                    v[30] = igloo.diffuse_multiplier;
                    v[31] = if extras_tex.has_igloo_snow { 1.0 } else { 0.0 };
                    v[32] = igloo.diffuse_color[0];
                    v[33] = igloo.diffuse_color[1];
                    v[34] = igloo.diffuse_color[2];
                    v[35] = if igloo.has_internal_glow { 1.0 } else { 0.0 };
                    v[36] = igloo.internal_glow_color[0];
                    v[37] = igloo.internal_glow_color[1];
                    v[38] = igloo.internal_glow_color[2];
                    v[39] = igloo.internal_glow_radius_scale;
                } else if let Some(rocks) = &extra.master_rocks {
                    mat_flags |= MATERIAL_FLAG_MASTER_ROCKS;
                    v[28] = rocks.snow_uv_scale * crate::material::MASTER_ROCKS_SNOW_UV_BASE_SCALE;
                    v[29] = rocks.snow_noise_uv_scale * crate::material::MASTER_ROCKS_NOISE_UV_BASE_SCALE;
                    v[30] = rocks.slope_exponent;
                    v[31] = rocks.slope_scale;
                    v[32] = rocks.snow_color[0];
                    v[33] = rocks.snow_color[1];
                    v[34] = rocks.snow_color[2];
                    v[35] = if rocks.enable_snow_on_top { 1.0 } else { 0.0 };
                    v[36] = rocks.snow_amount[0];
                    v[37] = rocks.snow_amount[1];
                    v[38] = rocks.snow_amount[2];
                    v[39] = if rocks.noise_channel.r {
                        0.0
                    } else if rocks.noise_channel.g {
                        1.0
                    } else if rocks.noise_channel.a {
                        3.0
                    } else {
                        2.0
                    };
                    v[40] = rocks.snow_noise_mod[0];
                    v[41] = rocks.snow_noise_mod[1];
                    v[42] = rocks.diff_uv_mod[0];
                    v[43] = rocks.diff_uv_mod[1];
                    v[44] = rocks.normal_uv_mod[0];
                    v[45] = rocks.normal_uv_mod[1];
                    v[46] = rocks.normal_mod[0];
                    v[47] = rocks.normal_mod[1];
                    v[48] = rocks.normal_mod[2];
                    v[49] = if extras_tex.has_rocks_snow { 1.0 } else { 0.0 };
                    v[50] = if extras_tex.has_rocks_noise { 1.0 } else { 0.0 };
                    v[51] = if rocks.enable_height_fade { 1.0 } else { 0.0 };
                    v[52] = rocks.fade_width;
                    v[53] = rocks.fade_height;
                } else if let Some(mw) = &extra.master_world_colorize {
                    mat_flags |= MATERIAL_FLAG_MASTER_WORLD_COLORIZE;
                    v[28] = mw.midtone_a[0];
                    v[29] = mw.midtone_a[1];
                    v[30] = mw.midtone_a[2];
                    v[31] = mw.highlights_intensity;
                    v[32] = mw.hilight_a[0];
                    v[33] = mw.hilight_a[1];
                    v[34] = mw.hilight_a[2];
                    v[35] = mw.shadows_intensity;
                    v[36] = mw.shadow_a[0];
                    v[37] = mw.shadow_a[1];
                    v[38] = mw.shadow_a[2];
                    v[39] = if extras_tex.has_mw_masks { 1.0 } else { 0.0 };
                    v[40] = mw.midtone_b[0];
                    v[41] = mw.midtone_b[1];
                    v[42] = mw.midtone_b[2];
                    v[44] = mw.hilight_b[0];
                    v[45] = mw.hilight_b[1];
                    v[46] = mw.hilight_b[2];
                    v[48] = mw.shadow_b[0];
                    v[49] = mw.shadow_b[1];
                    v[50] = mw.shadow_b[2];
                    v[52] = mw.midtone_c[0];
                    v[53] = mw.midtone_c[1];
                    v[54] = mw.midtone_c[2];
                    v[56] = mw.hilight_c[0];
                    v[57] = mw.hilight_c[1];
                    v[58] = mw.hilight_c[2];
                    v[60] = mw.shadow_c[0];
                    v[61] = mw.shadow_c[1];
                    v[62] = mw.shadow_c[2];
                }
            }
            v[13] = mat_flags as f32;
        }
        v[14] = if pass == Pass::Sky {
            if s.sky.is_some() && is_menumap_sky_slot(&s.path) {
                1.0
            } else {
                0.0
            }
        } else if !normal_strength.is_finite() {
            0.0
        } else {
            normal_strength.max(0.0)
        };
    }
    v[15] = if is_unlit { 0.0 } else { DEFAULT_RIM_STRENGTH };
    let emis = if pass == Pass::Sky {
        [0.0; 3]
    } else {
        sanitize_rgb(emissive_color, [0.0; 3])
    };
    v[16] = emis[0];
    v[17] = emis[1];
    v[18] = emis[2];
    v[19] = if pass != Pass::Sky && !is_unlit && has_specular_map { 1.0 } else { 0.0 };
    let spec_color = if is_unlit {
        [0.0; 3]
    } else {
        slot.map(|s| sanitize_rgb(s.specular_color, DEFAULT_DIELECTRIC_SPECULAR_COLOR))
            .unwrap_or(DEFAULT_DIELECTRIC_SPECULAR_COLOR)
    };
    let spec_power = slot
        .map(|s| crate::material::unpack_specular_power_and_master_world(s.specular_power).0)
        .unwrap_or(DEFAULT_SPECULAR_POWER);
    v[20] = spec_color[0];
    v[21] = spec_color[1];
    v[22] = spec_color[2];
    v[23] = if pass == Pass::Sky {
        if has_specular_map { 1.0 } else { 0.0 }
    } else {
        spec_power
    };
    let snow = if is_unlit {
        [0.0; 4]
    } else {
        slot.map(|s| {
            let rgb = sanitize_rgb([s.snow_overlay[0], s.snow_overlay[1], s.snow_overlay[2]], [0.0; 3]);
            let cov = if s.snow_overlay[3].is_finite() && s.snow_overlay[3] > 0.0 {
                s.snow_overlay[3].clamp(0.0, 2.0)
            } else {
                0.0
            };
            [rgb[0], rgb[1], rgb[2], cov]
        })
        .unwrap_or([0.0; 4])
    };
    v[24] = snow[0];
    v[25] = snow[1];
    v[26] = snow[2];
    v[27] = snow[3];
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

/// Computes an enclosing bounding sphere `(center, radius)` from a finite ordered AABB `(min, max)`.
/// Returns `None` if any coordinate is non-finite or unordered.
pub(crate) fn aabb_bounding_sphere(min: [f32; 3], max: [f32; 3]) -> Option<([f32; 3], f32)> {
    if !min.iter().all(|c| c.is_finite())
        || !max.iter().all(|c| c.is_finite())
        || min[0] > max[0]
        || min[1] > max[1]
        || min[2] > max[2]
    {
        return None;
    }
    let cx = 0.5 * (f64::from(min[0]) + f64::from(max[0]));
    let cy = 0.5 * (f64::from(min[1]) + f64::from(max[1]));
    let cz = 0.5 * (f64::from(min[2]) + f64::from(max[2]));
    let hx = 0.5 * (f64::from(max[0]) - f64::from(min[0]));
    let hy = 0.5 * (f64::from(max[1]) - f64::from(min[1]));
    let hz = 0.5 * (f64::from(max[2]) - f64::from(min[2]));
    let radius = sqrt_f64(hx * hx + hy * hy + hz * hz);
    let center = [cx as f32, cy as f32, cz as f32];
    let r = radius as f32;
    if center.iter().all(|c| c.is_finite()) && r.is_finite() && r >= 0.0 {
        Some((center, r))
    } else {
        None
    }
}

/// Returns `true` when a static bounding sphere `(center, radius)` is tiny and far enough from `eye`
/// to be skipped by conservative detail culling (**UNVERIFIED** host performance heuristic).
///
/// Conservatively returns `false` (keep visible) on non-finite inputs, zero/negative thresholds,
/// or whenever the sphere lies within `min_cull_dist_uu` of `eye`.
pub fn should_cull_tiny_detail_sphere(
    center: [f32; 3],
    radius: f32,
    eye: [f32; 3],
    min_cull_dist_uu: f32,
    tan_threshold: f32,
) -> bool {
    if !center.iter().all(|c| c.is_finite())
        || !eye.iter().all(|c| c.is_finite())
        || !radius.is_finite()
        || radius < 0.0
        || !min_cull_dist_uu.is_finite()
        || min_cull_dist_uu < 0.0
        || !tan_threshold.is_finite()
        || tan_threshold <= 0.0
    {
        return false;
    }
    let dx = f64::from(center[0]) - f64::from(eye[0]);
    let dy = f64::from(center[1]) - f64::from(eye[1]);
    let dz = f64::from(center[2]) - f64::from(eye[2]);
    let dist_sq = dx * dx + dy * dy + dz * dz;
    let r = f64::from(radius);
    let min_d = f64::from(min_cull_dist_uu) + r;
    let min_d_sq = min_d * min_d;
    let t = f64::from(tan_threshold);
    let t_sq = t * t;
    if !dist_sq.is_finite() || !min_d_sq.is_finite() || !t_sq.is_finite() {
        return false;
    }
    dist_sq > min_d_sq && (r * r) < dist_sq * t_sq
}

/// Six clip-space frustum planes extracted via the Gribb-Hartmann method for `wgpu` clip space
/// (`x in [-w, w]`, `y in [-w, w]`, `z in [0, w]`), supporting both reverse-Z infinite perspective
/// ([`crate::frame::perspective_reverse_z_infinite`]) and finite reverse-Z perspective
/// ([`crate::frame::perspective_reverse_z`]).
///
/// Each plane `(a, b, c, d)` defines the inside half-space `a * x + b * y + c * z + d >= 0`.
/// Any non-finite matrix or AABB/sphere coordinate disables culling conservatively (returns `true`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frustum {
    pub(super) planes: [[f64; 4]; 6],
    /// Precomputed `sqrt(a^2 + b^2 + c^2)` per plane (`0.0` for degenerate/zero-normal planes)
    /// so [`Frustum::intersects_sphere`] avoids per-sphere square roots.
    pub(super) plane_norms: [f64; 6],
    pub(super) valid: bool,
}

impl Frustum {
    /// Extracts the six clip-space frustum planes from a column-major `view_proj` matrix
    /// (`Mat4::cols[col][row]`).
    pub fn from_view_proj(view_proj: &Mat4) -> Frustum {
        if !view_proj.is_finite() {
            return Frustum {
                planes: [[0.0; 4]; 6],
                plane_norms: [0.0; 6],
                valid: false,
            };
        }
        let row = |r: usize| -> [f64; 4] {
            [
                f64::from(view_proj.cols[0][r]),
                f64::from(view_proj.cols[1][r]),
                f64::from(view_proj.cols[2][r]),
                f64::from(view_proj.cols[3][r]),
            ]
        };
        let r0 = row(0);
        let r1 = row(1);
        let r2 = row(2);
        let r3 = row(3);
        let add = |a: [f64; 4], b: [f64; 4]| [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]];
        let sub = |a: [f64; 4], b: [f64; 4]| [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]];
        // wgpu clip space: -w <= x <= w, -w <= y <= w, 0 <= z <= w (reverse-Z: near is z = w, far is z = 0).
        let planes = [
            add(r3, r0), // Left:   w + x >= 0
            sub(r3, r0), // Right:  w - x >= 0
            add(r3, r1), // Bottom: w + y >= 0
            sub(r3, r1), // Top:    w - y >= 0
            sub(r3, r2), // Near:   w - z >= 0 (reverse-Z near plane)
            r2,          // Far:    z >= 0 (no-op zero-normal plane for reverse-Z infinite)
        ];
        let valid = planes.iter().flatten().all(|v| v.is_finite());
        let mut plane_norms = [0.0; 6];
        if valid {
            for (dst, p) in plane_norms.iter_mut().zip(planes.iter()) {
                let norm_sq = p[0] * p[0] + p[1] * p[1] + p[2] * p[2];
                if norm_sq.is_finite() && norm_sq > 0.0 {
                    let norm = sqrt_f64(norm_sq);
                    if norm.is_finite() && norm > 0.0 {
                        *dst = norm;
                    }
                }
            }
        }
        Frustum {
            planes,
            plane_norms,
            valid,
        }
    }

    /// Returns the six clip-space frustum planes as `f32` `[a, b, c, d]` tuples
    /// (zeroed when this frustum is invalid).
    pub fn planes_f32(&self) -> [[f32; 4]; 6] {
        if !self.valid {
            return [[0.0; 4]; 6];
        }
        self.planes
            .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32, p[3] as f32])
    }

    /// Returns `true` if the world-space sphere `(center, radius)` may intersect this frustum
    /// (conservatively returns `true` when this frustum is invalid, any input is non-finite, or
    /// `radius < 0.0`). Returns `false` only when the sphere lies strictly outside at least one
    /// finite plane with a non-zero normal.
    pub fn intersects_sphere(&self, center: [f32; 3], radius: f32) -> bool {
        if !self.valid
            || !center.iter().all(|c| c.is_finite())
            || !radius.is_finite()
            || radius < 0.0
        {
            return true;
        }
        let cx = f64::from(center[0]);
        let cy = f64::from(center[1]);
        let cz = f64::from(center[2]);
        let r = f64::from(radius);
        for (p, &norm) in self.planes.iter().zip(self.plane_norms.iter()) {
            if norm <= 0.0 {
                continue;
            }
            let dist = p[0] * cx + p[1] * cy + p[2] * cz + p[3];
            if dist.is_finite() && dist < -r * norm {
                return false;
            }
        }
        true
    }

    /// Returns `true` if the world-space AABB `(min, max)` may intersect this frustum (or if any plane or
    /// AABB coordinate is non-finite / unordered, in which case culling is conservatively skipped).
    /// Returns `false` only when the AABB lies strictly outside at least one finite plane with non-zero normal.
    pub fn intersects_aabb(&self, min: [f32; 3], max: [f32; 3]) -> bool {
        if !self.valid
            || !min.iter().all(|c| c.is_finite())
            || !max.iter().all(|c| c.is_finite())
            || min[0] > max[0]
            || min[1] > max[1]
            || min[2] > max[2]
        {
            return true;
        }
        self.intersects_prevalidated_aabb(min, max)
    }

    /// Fast-path AABB frustum test for AABBs already validated finite and ordered (`min[k] <= max[k]`)
    /// at upload time (`UNVERIFIED` host hot-path optimization).
    #[inline]
    pub(super) fn intersects_prevalidated_aabb(&self, min: [f32; 3], max: [f32; 3]) -> bool {
        if !self.valid {
            return true;
        }
        let min = [f64::from(min[0]), f64::from(min[1]), f64::from(min[2])];
        let max = [f64::from(max[0]), f64::from(max[1]), f64::from(max[2])];
        for (p, &norm) in self.planes.iter().zip(self.plane_norms.iter()) {
            if norm <= 0.0 {
                continue;
            }
            let [a, b, c, d] = *p;
            // Positive vertex (p-vertex): maximizes a*x + b*y + c*z + d over the AABB.
            let px = if a >= 0.0 { max[0] } else { min[0] };
            let py = if b >= 0.0 { max[1] } else { min[1] };
            let pz = if c >= 0.0 { max[2] } else { min[2] };
            let dist = a * px + b * py + c * pz + d;
            if dist.is_finite() && dist < 0.0 {
                return false;
            }
        }
        true
    }
}

/// GPU render-pass state bind counts recorded during the most recent [`SceneRenderer::encode_with`] call.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StateBindStats {
    pub pipeline_binds: usize,
    pub material_binds: usize,
    pub lighting_binds: usize,
    pub vertex_light_binds: usize,
    pub mesh_binds: usize,
}

/// What a frame's render pass has bound so far: a draw sets only what differs.
#[derive(Default)]
pub(super) struct Bound {
    /// `(pass, two_sided, mirrored, is_opaque_basic)`
    pub(super) pipeline: Option<(Pass, bool, bool, bool)>,
    pub(super) sm3_pipeline: Option<usize>,
    pub(super) sm3_uniform_ptr: Option<usize>,
    pub(super) sm3_sampler_ptr: Option<usize>,
    pub(super) material: Option<Option<u32>>,
    pub(super) lighting: Option<Option<u32>>,
    pub(super) vertex_light: Option<Option<u32>>,
    pub(super) mesh: Option<u32>,
    pub(super) stats: StateBindStats,
}

/// Subdirectory under the cache root holding versioned pre-decoded GPU texture/lightmap packs.
pub const TEXTURE_CACHE_SUBDIR: &str = "tex_v1";

pub(super) const TEXTURE_CACHE_MAGIC: &[u8; 4] = b"OWTX";
pub(super) const TEXTURE_CACHE_VERSION: u32 = 1;
/// Hard safety cap on a persisted texture pack file (512 MiB; **UNVERIFIED** host cap).
pub(super) const MAX_TEXTURE_CACHE_FILE_BYTES: usize = 512 * 1024 * 1024;
pub(super) const MAX_TEXTURE_CACHE_MANIFEST: usize = 4096;
pub(super) const MAX_TEXTURE_CACHE_ENTRIES: usize = 16384;
pub(super) const MAX_TEXTURE_CACHE_MIPS: usize = 32;
/// Staging batch budget for batched `copy_buffer_to_texture` uploads (24 MiB; **UNVERIFIED** host tuning).
pub(super) const TEXTURE_STAGING_BATCH_BYTES: usize = 24 * 1024 * 1024;
/// Staging offset alignment for batched texture copies (512 B satisfies WebGPU/Vulkan/DX12/Metal block alignment).
pub(super) const STAGING_OFFSET_ALIGN: usize = 512;
/// Maximum arena chunk size for merged mesh vertex/index and per-vertex light buffers (64 MiB; **UNVERIFIED**).
pub(super) const MESH_ARENA_CHUNK_BYTES: u64 = 64 * 1024 * 1024;
/// Byte alignment between consecutive mesh/vertex-light slices inside an arena buffer (multiple of 4/16).
pub(super) const ARENA_SLICE_ALIGN: u64 = 16;
/// Bounded LRU capacity of the per-device shared shader/layout/pipeline cache (**UNVERIFIED** host tuning).
pub(super) const DEVICE_RESOURCE_CACHE_CAPACITY: usize = 2;
pub(super) const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
pub(super) const FNV1A_PRIME: u64 = 0x0100_0000_01b3;

pub(super) static TEX_CACHE_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
pub(super) static SHADER_MODULE_COMPILES: AtomicUsize = AtomicUsize::new(0);
pub(super) static RENDER_PIPELINE_COMPILES: AtomicUsize = AtomicUsize::new(0);

pub(super) fn fnv1a_64_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(FNV1A_PRIME);
    }
    hash
}

#[cfg(test)]
mod hotpath_tests {
    use super::*;
    use ow_core::units::Rotator;

    fn sample_sm3_frame() -> Sm3FrameUniforms {
        Sm3FrameUniforms {
            view_proj: Mat4::IDENTITY,
            inv_view_proj: Mat4::IDENTITY,
            viewport_size: [1280, 720],
            near_plane: crate::camera::NEAR,
            camera_pos: [100.0, -200.0, 300.0],
            sun_dir: [0.0, 0.0, 1.0],
            sun_color: [1.5, 1.4, 1.2],
            sky_upper: [0.2, 0.3, 0.5],
            sky_lower: [0.1, 0.1, 0.12],
            raw_sky_upper: [0.2, 0.3, 0.5],
            raw_sky_lower: [0.1, 0.1, 0.12],
            lightmap_tint: [1.0, 1.0, 1.0],
            tod_specular_tint: [1.0, 1.0, 1.0],
            sdf_shadow_params: [0.5, 8.0, 1.0],
            rim_color: [0.0, 0.0, 0.0],
            exposure: 1.0,
            time_sec: 12.5,
            receive_dynamic_shadows: true,
            sky_time_of_day_override: Some(64.0),
            sky_brightness_override: None,
            cloud_brightness_override: Some(1.2),
            cloud_cap_opacity_override: None,
            sun_spot_brightness_override: Some(2.0),
            enable_aurora_override: None,
            sky_horizon_color_multiplier_override: Some([1.0, 0.9, 0.8]),
        }
    }

    #[test]
    fn sm3_frame_bits_eq_detects_every_field_and_sign_bit_change() {
        let base = sample_sm3_frame();
        assert!(sm3_frame_bits_eq(&base, &base));

        let mut moved = base;
        moved.camera_pos[0] += 0.001;
        assert!(!sm3_frame_bits_eq(&base, &moved));

        let mut vp_changed = base;
        vp_changed.view_proj.cols[3][0] = 1.0;
        assert!(!sm3_frame_bits_eq(&base, &vp_changed));

        let mut shadow_toggled = base;
        shadow_toggled.receive_dynamic_shadows = false;
        assert!(!sm3_frame_bits_eq(&base, &shadow_toggled));

        let mut tod_changed = base;
        tod_changed.sky_time_of_day_override = Some(64.5);
        assert!(!sm3_frame_bits_eq(&base, &tod_changed));

        let mut horizon_changed = base;
        horizon_changed.sky_horizon_color_multiplier_override = None;
        assert!(!sm3_frame_bits_eq(&base, &horizon_changed));
    }

    #[test]
    fn frustum_prevalidated_aabb_matches_general_intersects_aabb() {
        let cam = FlyCamera::at([10.0, -20.0, 50.0], Rotator::new(-500, 4096, 0));
        let vp = cam.view_projection(1280, 720).unwrap();
        let frustum = Frustum::from_view_proj(&vp);

        let boxes = [
            ([100.0, 100.0, 0.0], [200.0, 200.0, 100.0]),
            ([-500.0, -500.0, -100.0], [-400.0, -400.0, 0.0]),
            ([0.0, 0.0, 0.0], [50.0, 50.0, 50.0]),
            ([2000.0, 2000.0, -50.0], [2200.0, 2200.0, 150.0]),
            ([-50.0, 5000.0, 0.0], [50.0, 5100.0, 100.0]),
        ];
        for (min, max) in boxes {
            assert_eq!(
                frustum.intersects_aabb(min, max),
                frustum.intersects_prevalidated_aabb(min, max),
                "mismatch for AABB ({min:?}, {max:?})"
            );
        }
    }

    #[test]
    fn stack_packed_frame_uniforms_have_exact_byte_sizes() {
        let lighting = Lighting::viewer();
        let g = globals_bytes_full(
            &Mat4::IDENTITY,
            [1.0, 2.0, 3.0],
            [1.0, 0.0, 0.0],
            &lighting,
            None,
            &Mat4::IDENTITY,
            [0.7, 0.002, 1.0 / 2048.0, 1.0],
            None,
            false,
            true,
            false,
        );
        assert_eq!(g.len(), GLOBALS_BYTES as usize);
        let hf = height_fog_uniform_bytes(
            &Mat4::IDENTITY,
            [1.0, 2.0, 3.0],
            [1.0, 0.0, 0.0],
            (1280, 720),
            crate::camera::NEAR,
            &lighting,
        );
        assert_eq!(hf.len(), HEIGHT_FOG_UNIFORM_BYTES as usize);
        let la = light_attenuation_uniform_bytes(
            &Mat4::IDENTITY,
            &Mat4::IDENTITY,
            [1.0, 2.0, 3.0],
            [0.0, 0.0, 1.0],
            (1280, 720),
            [0.7, 0.002, 1.0 / 2048.0, 1.0],
        );
        assert_eq!(la.len(), LIGHT_ATTENUATION_UNIFORM_BYTES as usize);
    }
}

