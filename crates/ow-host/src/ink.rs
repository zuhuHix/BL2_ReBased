//! Owner: lane VP3-BL2-NORMAL-INK. True Borderlands 2 screen-space Normal + Depth + Detail comic ink outline
//! pass and reusable WGSL helpers shared by [`crate::postprocess::PostProcessPass`] (HDR resolve) and standalone
//! ink pipelines.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-09-10-bl2-normal-depth-ink-and-viewmodel-specular.md`.
//!
//! **Status: UNVERIFIED (AGENTS.md rule 7).** Every view-space normal reconstruction formula, depth Laplacian
//! threshold, grazing-angle compensation curve, distance fade, and charcoal ink colour in this module is a
//! clean-room host approximation and has not been verified against the running game's post-process material.
//!
//! # Method
//! 1. **Sky bypass.** Pixels on the reverse-Z infinite sky/horizon (`d_c <= 1e-6`) return the scene colour
//!    unchanged with zero outline halos on sky, clouds, or distant mountains.
//! 2. **Best-neighbor planar view-space normal reconstruction.** Linear depth `z = near / d` and projection
//!    half-axes `(inv_fx, inv_fy)` recovered from the frame's `view_proj` reconstruct view-space positions. For each
//!    axis (`(-1,0)/(+1,0)` and `(0,-1)/(0,+1)`), the coplanar neighbor with the smaller 2nd-order depth error is
//!    selected (with 1st-order linear-depth fallback near sky boundaries), so reconstructed normals never bleed
//!    across silhouette discontinuities while resolving continuous 90-degree architectural corners cleanly.
//! 3. **Three combined edge detectors:**
//!    - **Silhouette depth edge:** reverse-Z depth Laplacian (`|(d_a + d_b) - 2 d_c| / d_c`, strictly zero on any flat
//!      plane in perspective projection) with grazing-angle compensation (`|n.z|`) on non-sky interiors to prevent
//!      road/floor moiré.
//!    - **Normal-angle crease edge:** `1.0 - dot(n_center, n_neighbor)` across the 4-neighborhood reconstructed
//!      normals, catching 90° architectural corners, pillar bevels, doorways, roofs, and crates with distance-adaptive
//!      stroke weight (crisp 1 px at mid-range, slightly bolder up close).
//!    - **Fine surface ink detail:** close-range HDR-clamped perceptual luminance Sobel (`sqrt(luma)`) with
//!      sky-neighbor clamping, smoothly suppressed past `~1800 uu` so near texture detail pops without distant noise.

use ow_core::num::{sqrt_f64, tan_f64};

use crate::camera::{FOV_DEG, NEAR};
use crate::frame::Mat4;

/// Bytes of the standalone GPU `InkParams` uniform buffer (8 scalars = 32 bytes, 16-byte aligned).
pub const INK_PARAMS_BYTES: u64 = 32;
/// Default overall comic ink outline strength applied over world geometry (`UNVERIFIED` host stylized post-process).
pub const DEFAULT_WORLD_INK_STRENGTH: f32 = 1.0;
/// Default weight multiplier for reconstructed view-space normal crease detection (`UNVERIFIED`).
pub const DEFAULT_NORMAL_INK_WEIGHT: f32 = 1.0;
/// Default weight multiplier for close-range perceptual luminance Sobel detail ink (`UNVERIFIED`).
pub const DEFAULT_DETAIL_INK_WEIGHT: f32 = 0.24;
/// Linear RGB warm-slate charcoal ink colour blended into outlined pixels (`UNVERIFIED`).
pub const INK_CHARCOAL_RGB: [f32; 3] = [0.025, 0.025, 0.032];

/// Reusable WGSL comic ink helper functions shared verbatim between standalone ink passes and
/// [`crate::postprocess::PostProcessPass`]'s unified HDR resolve shader.
///
/// Expects `scene_color: texture_2d<f32>` and `scene_depth: texture_depth_2d` in the enclosing WGSL module.
///
/// **Status: UNVERIFIED** clean-room host approximation.
pub const BL2_INK_HELPERS_WGSL: &str = r#"
fn ink_clamp_coord(c: vec2<i32>, max_c: vec2<i32>) -> vec2<i32> {
    return clamp(c, vec2<i32>(0, 0), max_c);
}

fn ink_load_depth(c: vec2<i32>, max_c: vec2<i32>) -> f32 {
    return textureLoad(scene_depth, ink_clamp_coord(c, max_c), 0);
}

fn ink_load_luma(c: vec2<i32>, max_c: vec2<i32>) -> f32 {
    let rgb = max(textureLoad(scene_color, ink_clamp_coord(c, max_c), 0).rgb, vec3<f32>(0.0));
    let lin = clamp(dot(rgb, vec3<f32>(0.299, 0.587, 0.114)), 0.0, 2.0);
    return sqrt(lin);
}

// Reconstructs a left-handed view-space position (x right, y up, z forward > 0) from integer pixel coord + reverse-Z depth.
fn ink_view_pos(
    c: vec2<i32>,
    d: f32,
    width: f32,
    height: f32,
    near_plane: f32,
    inv_fx: f32,
    inv_fy: f32,
) -> vec3<f32> {
    let z = near_plane / max(d, 1e-7);
    let inv_w = 1.0 / max(width, 1.0);
    let inv_h = 1.0 / max(height, 1.0);
    let ndc_x = (f32(c.x) + 0.5) * inv_w * 2.0 - 1.0;
    let ndc_y = 1.0 - (f32(c.y) + 0.5) * inv_h * 2.0;
    return vec3<f32>(ndc_x * inv_fx * z, ndc_y * inv_fy * z, z);
}

// Best-neighbor planar view-space normal reconstruction from pre-loaded reverse-Z depth stencil values:
// on any flat plane in perspective projection, reverse-Z depth `d = near / z` is strictly affine, so the
// 2nd difference `|(d_r - d_c) - (d_rr - d_r)|` vanishes on the coplanar side while spiking across both
// silhouette discontinuities AND continuous 90-degree corners (1st-order linear-depth fallback near sky
// boundaries; UNVERIFIED).
fn ink_reconstruct_normal_from_depths(
    c: vec2<i32>,
    d_c: f32,
    d_l: f32,
    d_r: f32,
    d_ll: f32,
    d_rr: f32,
    d_t: f32,
    d_b: f32,
    d_tt: f32,
    d_bb: f32,
    width: f32,
    height: f32,
    near_plane: f32,
    inv_fx: f32,
    inv_fy: f32,
) -> vec3<f32> {
    if (!(d_c > 1e-6)) {
        return vec3<f32>(0.0, 0.0, -1.0);
    }

    let p_c = ink_view_pos(c, d_c, width, height, near_plane, inv_fx, inv_fy);
    let z_c = p_c.z;

    let valid_l = d_l > 1e-6;
    let valid_r = d_r > 1e-6;
    var dx = vec3<f32>(1.0, 0.0, 0.0);
    var has_x = false;
    if (valid_l && valid_r) {
        var pick_r = false;
        if (d_ll > 1e-6 && d_rr > 1e-6) {
            let err_l = abs((d_c - d_l) - (d_l - d_ll));
            let err_r = abs((d_r - d_c) - (d_rr - d_r));
            pick_r = err_r < err_l;
        } else {
            let z_l = near_plane / d_l;
            let z_r = near_plane / d_r;
            pick_r = abs(z_r - z_c) < abs(z_c - z_l);
        }
        if (pick_r) {
            dx = ink_view_pos(c + vec2<i32>(1, 0), d_r, width, height, near_plane, inv_fx, inv_fy) - p_c;
        } else {
            dx = p_c - ink_view_pos(c + vec2<i32>(-1, 0), d_l, width, height, near_plane, inv_fx, inv_fy);
        }
        has_x = true;
    } else if (valid_r) {
        dx = ink_view_pos(c + vec2<i32>(1, 0), d_r, width, height, near_plane, inv_fx, inv_fy) - p_c;
        has_x = true;
    } else if (valid_l) {
        dx = p_c - ink_view_pos(c + vec2<i32>(-1, 0), d_l, width, height, near_plane, inv_fx, inv_fy);
        has_x = true;
    }

    let valid_t = d_t > 1e-6;
    let valid_b = d_b > 1e-6;
    var dy = vec3<f32>(0.0, -1.0, 0.0);
    var has_y = false;
    if (valid_t && valid_b) {
        var pick_b = false;
        if (d_tt > 1e-6 && d_bb > 1e-6) {
            let err_t = abs((d_c - d_t) - (d_t - d_tt));
            let err_b = abs((d_b - d_c) - (d_bb - d_b));
            pick_b = err_b < err_t;
        } else {
            let z_t = near_plane / d_t;
            let z_b = near_plane / d_b;
            pick_b = abs(z_b - z_c) < abs(z_c - z_t);
        }
        if (pick_b) {
            dy = ink_view_pos(c + vec2<i32>(0, 1), d_b, width, height, near_plane, inv_fx, inv_fy) - p_c;
        } else {
            dy = p_c - ink_view_pos(c + vec2<i32>(0, -1), d_t, width, height, near_plane, inv_fx, inv_fy);
        }
        has_y = true;
    } else if (valid_b) {
        dy = ink_view_pos(c + vec2<i32>(0, 1), d_b, width, height, near_plane, inv_fx, inv_fy) - p_c;
        has_y = true;
    } else if (valid_t) {
        dy = p_c - ink_view_pos(c + vec2<i32>(0, -1), d_t, width, height, near_plane, inv_fx, inv_fy);
        has_y = true;
    }

    if (!has_x || !has_y) {
        return vec3<f32>(0.0, 0.0, -1.0);
    }
    let raw_n = cross(dx, dy);
    let n_len = length(raw_n);
    if (n_len <= 1e-7) {
        return vec3<f32>(0.0, 0.0, -1.0);
    }
    return raw_n / n_len;
}

// Standalone single-pixel view-space normal reconstruction helper wrapping `ink_reconstruct_normal_from_depths`.
fn ink_reconstruct_normal(
    c: vec2<i32>,
    max_c: vec2<i32>,
    d_c: f32,
    width: f32,
    height: f32,
    near_plane: f32,
    inv_fx: f32,
    inv_fy: f32,
) -> vec3<f32> {
    if (!(d_c > 1e-6)) {
        return vec3<f32>(0.0, 0.0, -1.0);
    }
    let d_l = ink_load_depth(c + vec2<i32>(-1,  0), max_c);
    let d_r = ink_load_depth(c + vec2<i32>( 1,  0), max_c);
    let d_t = ink_load_depth(c + vec2<i32>( 0, -1), max_c);
    let d_b = ink_load_depth(c + vec2<i32>( 0,  1), max_c);
    var d_ll = 0.0;
    var d_rr = 0.0;
    if (d_l > 1e-6 && d_r > 1e-6) {
        d_ll = ink_load_depth(c + vec2<i32>(-2, 0), max_c);
        d_rr = ink_load_depth(c + vec2<i32>( 2, 0), max_c);
    }
    var d_tt = 0.0;
    var d_bb = 0.0;
    if (d_t > 1e-6 && d_b > 1e-6) {
        d_tt = ink_load_depth(c + vec2<i32>(0, -2), max_c);
        d_bb = ink_load_depth(c + vec2<i32>(0,  2), max_c);
    }
    return ink_reconstruct_normal_from_depths(
        c, d_c, d_l, d_r, d_ll, d_rr, d_t, d_b, d_tt, d_bb,
        width, height, near_plane, inv_fx, inv_fy,
    );
}

fn ink_normal_crease(n_c: vec3<f32>, n_nb: vec3<f32>, d_nb: f32) -> f32 {
    if (!(d_nb > 1e-6)) {
        return 0.0;
    }
    return max(1.0 - dot(n_c, n_nb), 0.0);
}

// Clean-room BL2 normal + reverse-Z depth Laplacian + close-range luminance Sobel comic ink pass (UNVERIFIED).
// Shares a single pre-loaded local depth stencil across the 3x3 Laplacian and all 5 normal reconstructions so
// overlapping coordinates ((0,0), (±1,0), (0,±1), (±2,0), (0,±2), (±1,±1)) are loaded at most once (max 24
// depth loads vs 48 previously, with identical mathematical normal reconstruction).
fn compute_bl2_ink_alpha(
    c: vec2<i32>,
    max_c: vec2<i32>,
    d_c: f32,
    width: f32,
    height: f32,
    near_plane: f32,
    strength: f32,
    inv_fx: f32,
    inv_fy: f32,
    normal_weight: f32,
    detail_weight: f32,
) -> f32 {
    if (!(d_c > 1e-6) || strength <= 1e-4) {
        return 0.0;
    }

    let z_c = min(near_plane / d_c, 12000.0);
    let depth_fade = 1.0 - smoothstep(2400.0, 5600.0, z_c);
    if (depth_fade <= 1e-4) {
        return 0.0;
    }

    // Shared 3x3 depth ring (8 loads, reused by Laplacian, center normal, and all 4 cardinal neighbor normals).
    let d_tl = ink_load_depth(c + vec2<i32>(-1, -1), max_c);
    let d_t  = ink_load_depth(c + vec2<i32>( 0, -1), max_c);
    let d_tr = ink_load_depth(c + vec2<i32>( 1, -1), max_c);
    let d_l  = ink_load_depth(c + vec2<i32>(-1,  0), max_c);
    let d_r  = ink_load_depth(c + vec2<i32>( 1,  0), max_c);
    let d_bl = ink_load_depth(c + vec2<i32>(-1,  1), max_c);
    let d_b  = ink_load_depth(c + vec2<i32>( 0,  1), max_c);
    let d_br = ink_load_depth(c + vec2<i32>( 1,  1), max_c);

    let valid_l = d_l > 1e-6;
    let valid_r = d_r > 1e-6;
    let valid_t = d_t > 1e-6;
    let valid_b = d_b > 1e-6;

    let normal_fade = 1.0 - smoothstep(1600.0, 3800.0, z_c);
    let normal_active = normal_fade > 1e-4 && normal_weight > 1e-4;

    // Shared 2nd-ring cardinal depths (up to 4 loads, reused by n_c and n_l / n_r / n_t / n_b).
    var d_ll = 0.0;
    if ((valid_l && valid_r) || (normal_active && valid_l)) {
        d_ll = ink_load_depth(c + vec2<i32>(-2, 0), max_c);
    }
    var d_rr = 0.0;
    if ((valid_l && valid_r) || (normal_active && valid_r)) {
        d_rr = ink_load_depth(c + vec2<i32>( 2, 0), max_c);
    }
    var d_tt = 0.0;
    if ((valid_t && valid_b) || (normal_active && valid_t)) {
        d_tt = ink_load_depth(c + vec2<i32>( 0, -2), max_c);
    }
    var d_bb = 0.0;
    if ((valid_t && valid_b) || (normal_active && valid_b)) {
        d_bb = ink_load_depth(c + vec2<i32>( 0,  2), max_c);
    }

    let n_c = ink_reconstruct_normal_from_depths(
        c, d_c, d_l, d_r, d_ll, d_rr, d_t, d_b, d_tt, d_bb,
        width, height, near_plane, inv_fx, inv_fy,
    );

    // Detector 1: Reverse-Z depth Laplacian silhouette edge with grazing-angle compensation.
    // Reverse-Z depth (near / z) is strictly affine on flat planes, so its 2nd derivative vanishes on flat roads/walls.
    let lap_h = abs((d_l + d_r) - 2.0 * d_c);
    let lap_v = abs((d_t + d_b) - 2.0 * d_c);
    let lap_d1 = abs((d_tl + d_br) - 2.0 * d_c);
    let lap_d2 = abs((d_tr + d_bl) - 2.0 * d_c);
    let norm_lap = max(max(lap_h, lap_v), 0.7 * max(lap_d1, lap_d2)) / d_c;
    let has_sky_nb = (!valid_l) || (!valid_r) || (!valid_t) || (!valid_b);
    let ndotv = abs(n_c.z);
    let grazing_scale = select(mix(0.45, 1.0, smoothstep(0.08, 0.40, ndotv)), 1.0, has_sky_nb);
    let depth_edge = smoothstep(0.065, 0.22, norm_lap * grazing_scale);
    let depth_contrib = depth_edge * depth_fade;
    let max_alpha = mix(0.72, 0.38, smoothstep(800.0, 3200.0, z_c));

    // Early out when the depth silhouette alone already saturates the final ink alpha.
    if (depth_contrib * strength >= max_alpha) {
        return max_alpha;
    }

    // Detector 2: 4-neighborhood reconstructed view-space normal crease edge (90 deg corners, bevels, doors, crates).
    // Reuses all already-loaded 3x3 + 2nd-ring depths and loads only the 3 unique outer taps per active cardinal.
    var normal_edge = 0.0;
    if (normal_active) {
        var nd_r = 0.0;
        if (valid_r) {
            var d_rrr = 0.0;
            if (d_rr > 1e-6) {
                d_rrr = ink_load_depth(c + vec2<i32>(3, 0), max_c);
            }
            var d_tr_t = 0.0;
            var d_br_b = 0.0;
            if (d_tr > 1e-6 && d_br > 1e-6) {
                d_tr_t = ink_load_depth(c + vec2<i32>(1, -2), max_c);
                d_br_b = ink_load_depth(c + vec2<i32>(1,  2), max_c);
            }
            let n_r = ink_reconstruct_normal_from_depths(
                c + vec2<i32>(1, 0), d_r, d_c, d_rr, d_l, d_rrr, d_tr, d_br, d_tr_t, d_br_b,
                width, height, near_plane, inv_fx, inv_fy,
            );
            nd_r = ink_normal_crease(n_c, n_r, d_r);
        }

        var nd_b = 0.0;
        if (valid_b) {
            var d_bl_l = 0.0;
            var d_br_r = 0.0;
            if (d_bl > 1e-6 && d_br > 1e-6) {
                d_bl_l = ink_load_depth(c + vec2<i32>(-2, 1), max_c);
                d_br_r = ink_load_depth(c + vec2<i32>( 2, 1), max_c);
            }
            var d_bbb = 0.0;
            if (d_bb > 1e-6) {
                d_bbb = ink_load_depth(c + vec2<i32>(0, 3), max_c);
            }
            let n_b = ink_reconstruct_normal_from_depths(
                c + vec2<i32>(0, 1), d_b, d_bl, d_br, d_bl_l, d_br_r, d_c, d_bb, d_t, d_bbb,
                width, height, near_plane, inv_fx, inv_fy,
            );
            nd_b = ink_normal_crease(n_c, n_b, d_b);
        }

        // Distance-adaptive line weight: razor-crisp 1px at mid-range via (+X/+Y) forward diffs,
        // reinforced to a subtle hand-inked comic stroke at close range via (-X/-Y) neighbors.
        let close_bold = 1.0 - smoothstep(350.0, 900.0, z_c);
        let bwd_scale = mix(0.24, 0.78, close_bold);
        let max_fwd = max(nd_r, nd_b);
        var max_bwd = 0.0;
        // Skip backward normal reconstruction when forward creases already saturate smoothstep(0.30, 0.64) (UNVERIFIED).
        if (max_fwd < 0.64 && 2.0 * bwd_scale > max_fwd) {
            var nd_l = 0.0;
            if (valid_l) {
                var d_lll = 0.0;
                if (d_ll > 1e-6) {
                    d_lll = ink_load_depth(c + vec2<i32>(-3, 0), max_c);
                }
                var d_tl_t = 0.0;
                var d_bl_b = 0.0;
                if (d_tl > 1e-6 && d_bl > 1e-6) {
                    d_tl_t = ink_load_depth(c + vec2<i32>(-1, -2), max_c);
                    d_bl_b = ink_load_depth(c + vec2<i32>(-1,  2), max_c);
                }
                let n_l = ink_reconstruct_normal_from_depths(
                    c + vec2<i32>(-1, 0), d_l, d_ll, d_c, d_lll, d_r, d_tl, d_bl, d_tl_t, d_bl_b,
                    width, height, near_plane, inv_fx, inv_fy,
                );
                nd_l = ink_normal_crease(n_c, n_l, d_l);
            }

            var nd_t = 0.0;
            if (valid_t) {
                var d_tl_l = 0.0;
                var d_tr_r = 0.0;
                if (d_tl > 1e-6 && d_tr > 1e-6) {
                    d_tl_l = ink_load_depth(c + vec2<i32>(-2, -1), max_c);
                    d_tr_r = ink_load_depth(c + vec2<i32>( 2, -1), max_c);
                }
                var d_ttt = 0.0;
                if (d_tt > 1e-6) {
                    d_ttt = ink_load_depth(c + vec2<i32>(0, -3), max_c);
                }
                let n_t = ink_reconstruct_normal_from_depths(
                    c + vec2<i32>(0, -1), d_t, d_tl, d_tr, d_tl_l, d_tr_r, d_tt, d_c, d_ttt, d_b,
                    width, height, near_plane, inv_fx, inv_fy,
                );
                nd_t = ink_normal_crease(n_c, n_t, d_t);
            }
            max_bwd = max(nd_l, nd_t) * bwd_scale;
        }
        let n_diff = max(max_fwd, max_bwd);
        // Tightened normal-discontinuity crease threshold suppresses shallow ice/snow facet wireframe lines
        // while keeping true architectural and character creases bold (UNVERIFIED).
        normal_edge = smoothstep(0.30, 0.64, n_diff) * normal_weight * normal_fade;
    }

    // Detector 3: Subtle close-range perceptual luminance Sobel (sky-guarded, zero scene_color reads
    // past ~1800 uu, when detail_weight <= 1e-4, or when depth/normal edges already dominate).
    let base_edge = max(depth_contrib, normal_edge);
    let detail_fade = 1.0 - smoothstep(650.0, 1800.0, z_c);
    var luma_edge = 0.0;
    let max_possible_detail = detail_weight * detail_fade;
    if (detail_fade > 1e-3 && detail_weight > 1e-4 && base_edge < max_possible_detail && base_edge * strength < max_alpha) {
        let all_valid_3x3 = (d_tl > 1e-6) && valid_t && (d_tr > 1e-6)
            && valid_l && valid_r
            && (d_bl > 1e-6) && valid_b && (d_br > 1e-6);
        var l_c = 0.0;
        if (!all_valid_3x3) {
            l_c = ink_load_luma(c, max_c);
        }
        var l_tl = l_c;
        if (d_tl > 1e-6) { l_tl = ink_load_luma(c + vec2<i32>(-1, -1), max_c); }
        var l_t = l_c;
        if (valid_t) { l_t = ink_load_luma(c + vec2<i32>( 0, -1), max_c); }
        var l_tr = l_c;
        if (d_tr > 1e-6) { l_tr = ink_load_luma(c + vec2<i32>( 1, -1), max_c); }
        var l_l = l_c;
        if (valid_l) { l_l = ink_load_luma(c + vec2<i32>(-1,  0), max_c); }
        var l_r = l_c;
        if (valid_r) { l_r = ink_load_luma(c + vec2<i32>( 1,  0), max_c); }
        var l_bl = l_c;
        if (d_bl > 1e-6) { l_bl = ink_load_luma(c + vec2<i32>(-1,  1), max_c); }
        var l_b = l_c;
        if (valid_b) { l_b = ink_load_luma(c + vec2<i32>( 0,  1), max_c); }
        var l_br = l_c;
        if (d_br > 1e-6) { l_br = ink_load_luma(c + vec2<i32>( 1,  1), max_c); }
        let gx = (l_tr + 2.0 * l_r + l_br) - (l_tl + 2.0 * l_l + l_bl);
        let gy = (l_bl + 2.0 * l_b + l_br) - (l_tl + 2.0 * l_t + l_tr);
        let grad = sqrt(gx * gx + gy * gy);
        // Raised low luminance-Sobel threshold avoids noisy speckling on powdery snow/ice textures (UNVERIFIED).
        luma_edge = smoothstep(0.38, 0.78, grad) * max_possible_detail;
    }

    let raw_ink = max(base_edge, luma_edge);
    return clamp(raw_ink * strength, 0.0, max_alpha);
}

fn apply_bl2_ink(rgb: vec3<f32>, ink_alpha: f32) -> vec3<f32> {
    if (ink_alpha <= 1e-4) {
        return rgb;
    }
    let ink_color = vec3<f32>(0.025, 0.025, 0.032);
    // Blend in perceptual (sqrt) space so charcoal ink keeps consistent graphic-novel weight across
    // bright sunlit walls, midtone steel, and shadowed streets alike (UNVERIFIED).
    let p_rgb = sqrt(max(rgb, vec3<f32>(0.0)));
    let p_ink = sqrt(ink_color);
    let blended = mix(p_rgb, p_ink, ink_alpha);
    return blended * blended;
}
"#;

const STANDALONE_BINDINGS_WGSL: &str = r#"
struct InkParams {
    width: u32,
    height: u32,
    near_plane: f32,
    strength: f32,
    inv_fx: f32,
    inv_fy: f32,
    normal_weight: f32,
    detail_weight: f32,
};

@group(0) @binding(0) var scene_color: texture_2d<f32>;
@group(0) @binding(1) var scene_depth: texture_depth_2d;
@group(0) @binding(2) var<uniform> ink: InkParams;

@vertex
fn vs_ink(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}
"#;

const STANDALONE_ENTRY_WGSL: &str = r#"
@fragment
fn fs_ink(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let max_c = vec2<i32>(max(i32(ink.width) - 1, 0), max(i32(ink.height) - 1, 0));
    let c = ink_clamp_coord(vec2<i32>(pos.xy), max_c);
    let center = textureLoad(scene_color, c, 0);
    let d_c = ink_load_depth(c, max_c);
    let ink_alpha = compute_bl2_ink_alpha(
        c,
        max_c,
        d_c,
        f32(ink.width),
        f32(ink.height),
        ink.near_plane,
        ink.strength,
        ink.inv_fx,
        ink.inv_fy,
        ink.normal_weight,
        ink.detail_weight,
    );
    return vec4<f32>(apply_bl2_ink(center.rgb, ink_alpha), center.a);
}
"#;

/// Composes the complete standalone WGSL shader module for [`create_ink_pipeline`] from [`BL2_INK_HELPERS_WGSL`].
pub fn bl2_ink_standalone_wgsl() -> String {
    format!("{STANDALONE_BINDINGS_WGSL}\n{BL2_INK_HELPERS_WGSL}\n{STANDALONE_ENTRY_WGSL}")
}

/// Uniform parameters for the screen-space Borderlands 2 normal + depth comic ink pass (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InkParams {
    pub width: u32,
    pub height: u32,
    pub near_plane: f32,
    pub strength: f32,
    /// Horizontal half-extent at unit view depth (`1 / P[0][0] = aspect * tan(vfov / 2)`).
    pub inv_fx: f32,
    /// Vertical half-extent at unit view depth (`1 / P[1][1] = tan(vfov / 2)`).
    pub inv_fy: f32,
    /// Weight multiplier for reconstructed view-space normal crease edges.
    pub normal_weight: f32,
    /// Weight multiplier for close-range perceptual luminance Sobel detail edges.
    pub detail_weight: f32,
}

impl InkParams {
    /// Builds [`InkParams`] using [`FOV_DEG`] and `width / height` aspect when no camera `view_proj` is supplied.
    pub fn with_default_fov(width: u32, height: u32, near_plane: f32, strength: f32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        let aspect = f64::from(w) / f64::from(h);
        let inv_fy = tan_f64(f64::from(FOV_DEG) * (std::f64::consts::PI / 360.0));
        let inv_fx = inv_fy * aspect;
        Self {
            width: w,
            height: h,
            near_plane,
            strength,
            inv_fx: inv_fx as f32,
            inv_fy: inv_fy as f32,
            normal_weight: DEFAULT_NORMAL_INK_WEIGHT,
            detail_weight: DEFAULT_DETAIL_INK_WEIGHT,
        }
        .sanitized()
    }

    /// Builds [`InkParams`] by recovering exact projection half-extents `(inv_fx, inv_fy)` and infinite reverse-Z
    /// near plane directly from `view_proj` (`P * V`), falling back to `fallback_near` and [`FOV_DEG`] when
    /// `view_proj` is degenerate or uses a finite far plane.
    pub fn from_view_proj(
        width: u32,
        height: u32,
        view_proj: &Mat4,
        fallback_near: f32,
        strength: f32,
    ) -> Self {
        let fallback = Self::with_default_fov(width, height, fallback_near, strength);
        let row_len = |r: usize| -> f64 {
            let x = f64::from(view_proj.cols[0][r]);
            let y = f64::from(view_proj.cols[1][r]);
            let z = f64::from(view_proj.cols[2][r]);
            sqrt_f64(x * x + y * y + z * z)
        };
        let fx = row_len(0);
        let fy = row_len(1);
        let (inv_fx, inv_fy) = if fx.is_finite() && fx > 1e-5 && fy.is_finite() && fy > 1e-5 {
            ((1.0 / fx) as f32, (1.0 / fy) as f32)
        } else {
            (fallback.inv_fx, fallback.inv_fy)
        };

        // For `perspective_reverse_z_infinite`, row 2 of `P * V` is `[0, 0, 0, near]`.
        let row2_len = row_len(2);
        let vp_near = view_proj.cols[3][2];
        let near_plane = if row2_len.is_finite()
            && row2_len <= 1e-5
            && vp_near.is_finite()
            && vp_near > 1e-4
        {
            vp_near
        } else {
            fallback_near
        };

        Self {
            width: fallback.width,
            height: fallback.height,
            near_plane,
            strength,
            inv_fx,
            inv_fy,
            normal_weight: DEFAULT_NORMAL_INK_WEIGHT,
            detail_weight: DEFAULT_DETAIL_INK_WEIGHT,
        }
        .sanitized()
    }

    /// Overrides the reconstructed normal-crease ink weight.
    pub fn with_normal_weight(mut self, normal_weight: f32) -> Self {
        self.normal_weight = normal_weight;
        self.sanitized()
    }

    /// Overrides the close-range perceptual luminance Sobel detail weight.
    pub fn with_detail_weight(mut self, detail_weight: f32) -> Self {
        self.detail_weight = detail_weight;
        self.sanitized()
    }

    /// Returns a copy with all fields clamped to safe, finite GPU uniform bounds.
    pub fn sanitized(self) -> Self {
        let width = self.width.max(1);
        let height = self.height.max(1);
        let aspect = (f64::from(width) / f64::from(height)) as f32;
        let near_plane = if self.near_plane.is_finite() && self.near_plane > 1e-4 {
            self.near_plane.min(10_000.0)
        } else {
            NEAR
        };
        let strength = if self.strength.is_finite() {
            self.strength.clamp(0.0, 2.0)
        } else {
            DEFAULT_WORLD_INK_STRENGTH
        };
        let inv_fy = if self.inv_fy.is_finite() && self.inv_fy > 1e-4 {
            self.inv_fy.clamp(0.05, 16.0)
        } else {
            0.700_207_5
        };
        let inv_fx = if self.inv_fx.is_finite() && self.inv_fx > 1e-4 {
            self.inv_fx.clamp(0.05, 32.0)
        } else {
            (inv_fy * aspect).clamp(0.05, 32.0)
        };
        let normal_weight = if self.normal_weight.is_finite() {
            self.normal_weight.clamp(0.0, 2.0)
        } else {
            DEFAULT_NORMAL_INK_WEIGHT
        };
        let detail_weight = if self.detail_weight.is_finite() {
            self.detail_weight.clamp(0.0, 2.0)
        } else {
            DEFAULT_DETAIL_INK_WEIGHT
        };
        Self {
            width,
            height,
            near_plane,
            strength,
            inv_fx,
            inv_fy,
            normal_weight,
            detail_weight,
        }
    }

    /// Packs [`InkParams`] into its 32-byte standalone WGSL uniform layout (`INK_PARAMS_BYTES`).
    pub fn to_bytes(self) -> [u8; INK_PARAMS_BYTES as usize] {
        let s = self.sanitized();
        let mut out = [0u8; INK_PARAMS_BYTES as usize];
        out[0..4].copy_from_slice(&s.width.to_le_bytes());
        out[4..8].copy_from_slice(&s.height.to_le_bytes());
        out[8..12].copy_from_slice(&s.near_plane.to_le_bytes());
        out[12..16].copy_from_slice(&s.strength.to_le_bytes());
        out[16..20].copy_from_slice(&s.inv_fx.to_le_bytes());
        out[20..24].copy_from_slice(&s.inv_fy.to_le_bytes());
        out[24..28].copy_from_slice(&s.normal_weight.to_le_bytes());
        out[28..32].copy_from_slice(&s.detail_weight.to_le_bytes());
        out
    }
}

/// Creates the bind group layout for the standalone ink pass (`scene_color`, `scene_depth`, `InkParams` uniform).
pub fn ink_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("comic ink"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    })
}

/// Creates the fullscreen render pipeline for [`bl2_ink_standalone_wgsl`] targeting `format`.
pub fn create_ink_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let wgsl = bl2_ink_standalone_wgsl();
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("comic ink shader"),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("comic ink"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("comic ink"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_ink"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_ink"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{perspective_reverse_z, perspective_reverse_z_infinite, view_matrix};
    use ow_core::units::Rotator;

    #[test]
    fn ink_params_recovers_exact_projection_extents_and_near_across_fovs() {
        for (fov_deg, w, h, near) in [
            (70.0f32, 1280u32, 720u32, 10.0f32),
            (58.7155, 1920, 1080, 10.0),
            (90.0, 800, 600, 2.5),
        ] {
            let aspect = w as f32 / h as f32;
            let proj = perspective_reverse_z_infinite(fov_deg, aspect, near).unwrap();
            let view = view_matrix([120.0, -340.0, 88.0], Rotator::new(2048, 12345, 0)).unwrap();
            let vp = proj.mul(&view);
            let params = InkParams::from_view_proj(w, h, &vp, 10.0, DEFAULT_WORLD_INK_STRENGTH);
            let expected_inv_fy = tan_f64(f64::from(fov_deg) * (std::f64::consts::PI / 360.0)) as f32;
            let expected_inv_fx = expected_inv_fy * aspect;
            assert_eq!(params.width, w);
            assert_eq!(params.height, h);
            assert!((params.near_plane - near).abs() < 1e-4, "near: {} vs {}", params.near_plane, near);
            assert!((params.inv_fx - expected_inv_fx).abs() < 1e-4, "inv_fx: {} vs {}", params.inv_fx, expected_inv_fx);
            assert!((params.inv_fy - expected_inv_fy).abs() < 1e-4, "inv_fy: {} vs {}", params.inv_fy, expected_inv_fy);
            assert_eq!(params.normal_weight, DEFAULT_NORMAL_INK_WEIGHT);
            assert_eq!(params.detail_weight, DEFAULT_DETAIL_INK_WEIGHT);
        }
    }

    #[test]
    fn ink_params_falls_back_cleanly_on_finite_or_degenerate_matrices() {
        // Finite reverse-Z has non-zero row2.xyz, so near_plane falls back cleanly to fallback_near.
        let finite_proj = perspective_reverse_z(70.0, 16.0 / 9.0, 12.0, 5000.0).unwrap();
        let view = view_matrix([0.0; 3], Rotator::default()).unwrap();
        let vp = finite_proj.mul(&view);
        let p = InkParams::from_view_proj(1280, 720, &vp, 12.0, 0.85);
        assert!((p.near_plane - 12.0).abs() < 1e-5);
        assert!((p.strength - 0.85).abs() < 1e-5);

        // Degenerate / NaN matrix + bad inputs sanitize to finite, non-zero values.
        let mut nan_vp = Mat4::IDENTITY;
        nan_vp.cols[0][0] = f32::NAN;
        let bad = InkParams::from_view_proj(0, 0, &nan_vp, -5.0, f32::NAN)
            .with_normal_weight(f32::INFINITY)
            .with_detail_weight(-2.0);
        assert_eq!(bad.width, 1);
        assert_eq!(bad.height, 1);
        assert_eq!(bad.near_plane, NEAR);
        assert_eq!(bad.strength, DEFAULT_WORLD_INK_STRENGTH);
        assert_eq!(bad.normal_weight, DEFAULT_NORMAL_INK_WEIGHT);
        assert_eq!(bad.detail_weight, 0.0);
        assert!(bad.inv_fx.is_finite() && bad.inv_fx > 0.0);
        assert!(bad.inv_fy.is_finite() && bad.inv_fy > 0.0);
    }

    #[test]
    fn ink_params_packs_exact_32_byte_little_endian_uniform_layout() {
        let p = InkParams {
            width: 1280,
            height: 720,
            near_plane: 10.0,
            strength: 0.9,
            inv_fx: 1.25,
            inv_fy: 0.70,
            normal_weight: 1.1,
            detail_weight: 0.35,
        };
        let bytes = p.to_bytes();
        assert_eq!(bytes.len(), INK_PARAMS_BYTES as usize);
        let u = |off: usize| u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
        let f = |off: usize| f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
        assert_eq!(u(0), 1280);
        assert_eq!(u(4), 720);
        assert!((f(8) - 10.0).abs() < 1e-6);
        assert!((f(12) - 0.9).abs() < 1e-6);
        assert!((f(16) - 1.25).abs() < 1e-6);
        assert!((f(20) - 0.70).abs() < 1e-6);
        assert!((f(24) - 1.1).abs() < 1e-6);
        assert!((f(28) - 0.35).abs() < 1e-6);
    }

    #[test]
    fn bl2_ink_wgsl_contains_all_three_detectors_and_sky_bypass() {
        let standalone = bl2_ink_standalone_wgsl();
        assert!(standalone.contains("fn vs_ink"));
        assert!(standalone.contains("fn fs_ink"));
        assert!(standalone.contains("fn ink_reconstruct_normal"));
        assert!(standalone.contains("fn ink_reconstruct_normal_from_depths"));
        assert!(standalone.contains("fn compute_bl2_ink_alpha"));
        assert!(standalone.contains("fn apply_bl2_ink"));
        assert!(standalone.contains("vec3<f32>(0.025, 0.025, 0.032)"));
    }

    #[test]
    fn bl2_ink_shared_stencil_eliminates_duplicate_depth_loads_and_guards_color_sobel() {
        let start = BL2_INK_HELPERS_WGSL
            .find("fn compute_bl2_ink_alpha(")
            .expect("compute_bl2_ink_alpha exists");
        let end = BL2_INK_HELPERS_WGSL
            .find("fn apply_bl2_ink(")
            .expect("apply_bl2_ink exists");
        let body = &BL2_INK_HELPERS_WGSL[start..end];

        // Must never call the redundant 8-tap `ink_reconstruct_normal(` inside `compute_bl2_ink_alpha`.
        assert!(
            !body.contains("ink_reconstruct_normal("),
            "compute_bl2_ink_alpha must use shared stencil ink_reconstruct_normal_from_depths"
        );
        // Every unique coordinate in the 5-normal + 3x3 stencil is loaded at most once:
        // 8 (3x3) + 4 (2nd-ring cardinals) + 12 (3 outer taps x 4 cardinal neighbors) = 24 max (down from 48).
        let depth_load_sites = body.matches("ink_load_depth(").count();
        assert_eq!(
            depth_load_sites, 24,
            "expected exactly 24 unique ink_load_depth sites in compute_bl2_ink_alpha, found {depth_load_sites}"
        );
        // Clean early-out and close-range color Sobel guard.
        assert!(body.contains("!(d_c > 1e-6) || strength <= 1e-4"));
        assert!(body.contains("detail_fade > 1e-3 && detail_weight > 1e-4"));
        // Must not use eager `select(..., ink_load_luma(...))` which always loads sky neighbors.
        assert!(!body.contains("select(l_c, ink_load_luma("));
    }

    #[test]
    #[ignore = "needs a GPU adapter or the software fallback"]
    fn standalone_ink_pipeline_compiles_with_zero_wgpu_validation_errors() {
        use crate::executor::block_on;

        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        })
        .expect("GPU or software adapter available");
        let (device, _queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .expect("device created");
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&errors);
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let layout = ink_bind_group_layout(&device);
        let _pipeline = create_ink_pipeline(&device, &layout, wgpu::TextureFormat::Rgba8UnormSrgb);
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }
}
