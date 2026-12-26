//! Wave 24 clean-room surface-typed bullet impacts, per-element muzzle flashes, and first-hour
//! boss telegraph / counterplay VFX spawners on [`VfxState`].
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! **Status: UNVERIFIED.** All particle counts, HDR linear RGB palettes, cone spreads, gravity
//! accelerations, ring radii, and lifetimes in this module are clean-room host visual approximations;
//! Borderlands 2's Cascade particle systems and shaders are not read here (AGENTS.md rule 7).

use ow_core::num::{cos_f64, sin_f64};

use super::{
    AlphaConeSpec, ImpactDecalKind, ImpactSurfaceKind, MAX_MUZZLE_FLASHES, MuzzleFlashEffect,
    SHAPE_BEACON_FLARE, SHAPE_BLOOD_SPLATTER, SHAPE_DRIP, SHAPE_FLAME_WISP, SHAPE_NOVA_RING,
    SHAPE_SHIELD_RING, SHAPE_SHOCK_ARC, SHAPE_SLAG_CRYSTAL, SHAPE_SMOKE_WISP, SHAPE_SNOWFLAKE,
    SHAPE_SPARK, SNOW_FOOTPRINT_COLOR_RGB, SparkConeSpec, SparkEffect, TendrilArcEffect,
    VfxElement, VfxState, blend_rgb, is_finite_3, is_non_negative_3, normalize_or_default,
    orthonormal_basis,
};

/// Returns the unlit base linear RGB albedo for a persistent surface decal kind before
/// sun/sky hemisphere lighting and atmospheric HeightFog modulation (**UNVERIFIED** host tuning).
pub const fn surface_decal_base_rgb(kind: ImpactDecalKind) -> [f32; 3] {
    match kind {
        ImpactDecalKind::BulletHole => [0.38, 0.34, 0.28],
        ImpactDecalKind::ScorchRing => [0.85, 0.36, 0.10],
        ImpactDecalKind::BloodSplat => [0.56, 0.028, 0.025],
        ImpactDecalKind::IceCrack => [0.58, 0.88, 0.98],
        ImpactDecalKind::SnowFootprint => SNOW_FOOTPRINT_COLOR_RGB,
    }
}

impl VfxState {
    fn push_muzzle_flash_bounded(&mut self, flash: MuzzleFlashEffect) {
        if !is_finite_3(flash.position)
            || !is_non_negative_3(flash.color)
            || !flash.half_size.is_finite()
            || flash.half_size <= 0.0
            || !flash.roll_rad.is_finite()
            || !flash.duration.is_finite()
            || flash.duration <= 0.0
        {
            return;
        }
        if self.muzzle_flashes.len() >= MAX_MUZZLE_FLASHES {
            self.muzzle_flashes.remove(0);
        }
        self.muzzle_flashes.push(flash);
    }

    /// Spawns a bounded, surface-typed bullet impact burst at `pos` oriented around `normal`
    /// (**UNVERIFIED** clean-room host particle counts, palettes, velocities, and lifetimes):
    /// - [`ImpactSurfaceKind::Snow`] / [`ImpactSurfaceKind::Ice`]: cool white-cyan snow plumes and
    ///   crystalline spray (zero yellow metallic sparks);
    /// - [`ImpactSurfaceKind::Metal`]: bright orange-amber high-velocity spark spray + steel wisps;
    /// - [`ImpactSurfaceKind::Rock`] / [`ImpactSurfaceKind::Stone`]: earthy granite debris puffs,
    ///   tumbling stone chips, and muted flint grit;
    /// - [`ImpactSurfaceKind::Flesh`]: directional crimson blood droplets, mist, and short flash;
    /// - [`ImpactSurfaceKind::Shield`]: electric cyan hexagonal ripple ring + crackling arc + sparks;
    /// - [`ImpactSurfaceKind::Wood`]: warm ochre sawdust puffs + tumbling timber splinters;
    /// - [`ImpactSurfaceKind::Armor`]: white-orange ricochet sparks + dark scorch smoke.
    ///
    /// Rejects non-finite `pos` or `normal` (`false`); a zero-length `normal` falls back cleanly to
    /// `+Z`. Strictly obeys all global VFX pool caps.
    pub fn spawn_surface_bullet_impact(
        &mut self,
        pos: [f32; 3],
        normal: [f32; 3],
        surface: ImpactSurfaceKind,
    ) -> bool {
        if !is_finite_3(pos) || !is_finite_3(normal) {
            return false;
        }
        let n = normalize_or_default(normal, [0.0, 0.0, 1.0]);
        let (t1, t2) = orthonormal_basis(n);
        let n_f32 = [n[0] as f32, n[1] as f32, n[2] as f32];

        match surface {
            ImpactSurfaceKind::Snow => {
                self.emit_alpha_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 5,
                        shape: SHAPE_SMOKE_WISP,
                        colors: [[0.76, 0.90, 0.98], [0.86, 0.95, 1.00]],
                        elev_range: (0.38, 0.92),
                        speed_range: (48.0, 120.0),
                        gravity_z: -115.0,
                        drag: 2.6,
                        start_sz_range: (4.8, 7.2),
                        end_sz_range: (15.0, 23.0),
                        base_alpha: 0.72,
                        spin_range: 2.4,
                        dur_range: (0.36, 0.58),
                    },
                );
                self.emit_alpha_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 6,
                        shape: SHAPE_SNOWFLAKE,
                        colors: [[0.72, 0.94, 1.04], [0.84, 0.97, 1.06]],
                        elev_range: (0.28, 0.88),
                        speed_range: (90.0, 195.0),
                        gravity_z: -360.0,
                        drag: 0.85,
                        start_sz_range: (2.2, 3.8),
                        end_sz_range: (1.6, 2.8),
                        base_alpha: 0.90,
                        spin_range: 10.5,
                        dur_range: (0.28, 0.46),
                    },
                );
                self.emit_spark_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 3,
                        colors: [[0.72, 0.96, 1.15], [0.88, 0.98, 1.20]],
                        elev_range: (0.30, 0.88),
                        speed_range: (80.0, 155.0),
                        half_size_range: (1.4, 2.2),
                        dur_range: (0.12, 0.20),
                    },
                );
            }
            ImpactSurfaceKind::Ice => {
                self.emit_alpha_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 7,
                        shape: SHAPE_SNOWFLAKE,
                        colors: [[0.45, 0.92, 1.08], [0.78, 0.96, 1.10]],
                        elev_range: (0.22, 0.85),
                        speed_range: (120.0, 255.0),
                        gravity_z: -480.0,
                        drag: 0.45,
                        start_sz_range: (2.4, 4.0),
                        end_sz_range: (1.8, 3.2),
                        base_alpha: 0.94,
                        spin_range: 14.0,
                        dur_range: (0.28, 0.46),
                    },
                );
                self.emit_alpha_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 3,
                        shape: SHAPE_SMOKE_WISP,
                        colors: [[0.58, 0.86, 1.00], [0.70, 0.92, 1.02]],
                        elev_range: (0.35, 0.88),
                        speed_range: (38.0, 90.0),
                        gravity_z: -80.0,
                        drag: 2.5,
                        start_sz_range: (4.2, 6.2),
                        end_sz_range: (13.5, 18.0),
                        base_alpha: 0.58,
                        spin_range: 2.2,
                        dur_range: (0.32, 0.50),
                    },
                );
                self.emit_spark_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 4,
                        colors: [[0.42, 1.75, 2.85], [0.78, 2.15, 3.25]],
                        elev_range: (0.28, 0.86),
                        speed_range: (105.0, 210.0),
                        half_size_range: (1.6, 2.6),
                        dur_range: (0.14, 0.24),
                    },
                );
            }
            ImpactSurfaceKind::Metal => {
                self.emit_spark_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 10,
                        colors: [[3.85, 1.95, 0.35], [3.95, 2.75, 0.95]],
                        elev_range: (0.16, 0.78),
                        speed_range: (135.0, 290.0),
                        half_size_range: (1.8, 3.2),
                        dur_range: (0.15, 0.28),
                    },
                );
                self.emit_alpha_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 2,
                        shape: SHAPE_SMOKE_WISP,
                        colors: [[0.30, 0.32, 0.36], [0.24, 0.26, 0.30]],
                        elev_range: (0.36, 0.86),
                        speed_range: (30.0, 72.0),
                        gravity_z: -65.0,
                        drag: 2.8,
                        start_sz_range: (3.2, 4.4),
                        end_sz_range: (10.0, 12.8),
                        base_alpha: 0.40,
                        spin_range: 2.6,
                        dur_range: (0.24, 0.38),
                    },
                );
            }
            ImpactSurfaceKind::Rock | ImpactSurfaceKind::Stone => {
                self.emit_alpha_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 6,
                        shape: SHAPE_SMOKE_WISP,
                        colors: [[0.52, 0.49, 0.45], [0.38, 0.36, 0.33]],
                        elev_range: (0.30, 0.88),
                        speed_range: (36.0, 98.0),
                        gravity_z: -130.0,
                        drag: 2.6,
                        start_sz_range: (4.4, 6.8),
                        end_sz_range: (14.5, 20.5),
                        base_alpha: 0.66,
                        spin_range: 2.4,
                        dur_range: (0.36, 0.56),
                    },
                );
                self.emit_alpha_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 4,
                        shape: SHAPE_SLAG_CRYSTAL,
                        colors: [[0.60, 0.56, 0.50], [0.40, 0.37, 0.33]],
                        elev_range: (0.22, 0.84),
                        speed_range: (95.0, 215.0),
                        gravity_z: -520.0,
                        drag: 0.48,
                        start_sz_range: (2.2, 3.8),
                        end_sz_range: (1.8, 3.0),
                        base_alpha: 0.90,
                        spin_range: 12.5,
                        dur_range: (0.28, 0.46),
                    },
                );
                self.emit_spark_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 3,
                        colors: [[1.45, 1.32, 1.12], [1.10, 1.00, 0.86]],
                        elev_range: (0.25, 0.80),
                        speed_range: (75.0, 165.0),
                        half_size_range: (1.3, 2.2),
                        dur_range: (0.12, 0.20),
                    },
                );
            }
            ImpactSurfaceKind::Flesh => {
                self.emit_alpha_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 7,
                        shape: SHAPE_BLOOD_SPLATTER,
                        colors: [[0.82, 0.042, 0.032], [0.46, 0.020, 0.018]],
                        elev_range: (0.24, 0.86),
                        speed_range: (98.0, 240.0),
                        gravity_z: -580.0,
                        drag: 0.55,
                        start_sz_range: (2.6, 4.9),
                        end_sz_range: (4.4, 7.0),
                        base_alpha: 0.94,
                        spin_range: 9.0,
                        dur_range: (0.28, 0.46),
                    },
                );
                self.emit_alpha_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 3,
                        shape: SHAPE_BLOOD_SPLATTER,
                        colors: [[0.56, 0.025, 0.022], [0.44, 0.018, 0.018]],
                        elev_range: (0.35, 0.88),
                        speed_range: (32.0, 82.0),
                        gravity_z: -95.0,
                        drag: 3.1,
                        start_sz_range: (5.0, 7.0),
                        end_sz_range: (13.5, 18.0),
                        base_alpha: 0.58,
                        spin_range: 2.8,
                        dur_range: (0.30, 0.48),
                    },
                );
                self.emit_spark_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 3,
                        colors: [[2.15, 0.14, 0.10], [1.45, 0.08, 0.06]],
                        elev_range: (0.30, 0.86),
                        speed_range: (55.0, 125.0),
                        half_size_range: (1.8, 3.0),
                        dur_range: (0.10, 0.16),
                    },
                );
            }
            ImpactSurfaceKind::Shield => {
                let shield_cyan = [0.28, 2.45, 3.85];
                let shield_hot = [0.65, 2.95, 4.00];
                self.push_burst_ring_shaped(
                    pos,
                    30.0,
                    shield_cyan,
                    0.28,
                    false,
                    SHAPE_SHIELD_RING,
                    Some(n_f32),
                );
                self.emit_spark_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 8,
                        colors: [shield_cyan, shield_hot],
                        elev_range: (0.16, 0.78),
                        speed_range: (110.0, 250.0),
                        half_size_range: (1.8, 3.2),
                        dur_range: (0.16, 0.28),
                    },
                );
                for i in 0..2usize {
                    let az = (i as f64) * std::f64::consts::PI
                        + f64::from(self.next_unit()) * 0.85;
                    let (sa, ca) = (sin_f64(az), cos_f64(az));
                    let reach = 18.0 + f64::from(self.next_unit()) * 14.0;
                    let end = [
                        (f64::from(pos[0]) + (t1[0] * ca + t2[0] * sa) * reach + n[0] * 6.0) as f32,
                        (f64::from(pos[1]) + (t1[1] * ca + t2[1] * sa) * reach + n[1] * 6.0) as f32,
                        (f64::from(pos[2]) + (t1[2] * ca + t2[2] * sa) * reach + n[2] * 6.0) as f32,
                    ];
                    let phase_seed = self.next_unit() * std::f32::consts::TAU;
                    self.push_tendril(TendrilArcEffect {
                        mode: super::TendrilMode::StaticArc,
                        start: pos,
                        end,
                        orbit_radius: 0.0,
                        orbit_angle: 0.0,
                        orbit_speed: 0.0,
                        orbit_tilt: 0.0,
                        half_width: 1.6,
                        color: shield_hot,
                        shape: SHAPE_SHOCK_ARC,
                        phase_seed,
                        age: 0.0,
                        duration: 0.20,
                    });
                }
            }
            ImpactSurfaceKind::Wood => {
                self.emit_alpha_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 4,
                        shape: SHAPE_SMOKE_WISP,
                        colors: [[0.58, 0.39, 0.20], [0.40, 0.25, 0.12]],
                        elev_range: (0.28, 0.86),
                        speed_range: (36.0, 96.0),
                        gravity_z: -145.0,
                        drag: 2.6,
                        start_sz_range: (3.8, 5.8),
                        end_sz_range: (12.5, 17.5),
                        base_alpha: 0.62,
                        spin_range: 3.0,
                        dur_range: (0.34, 0.50),
                    },
                );
                self.emit_alpha_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 4,
                        shape: SHAPE_SLAG_CRYSTAL,
                        colors: [[0.76, 0.49, 0.22], [0.48, 0.29, 0.12]],
                        elev_range: (0.20, 0.84),
                        speed_range: (98.0, 215.0),
                        gravity_z: -510.0,
                        drag: 0.48,
                        start_sz_range: (2.2, 3.8),
                        end_sz_range: (1.8, 3.0),
                        base_alpha: 0.92,
                        spin_range: 12.5,
                        dur_range: (0.28, 0.46),
                    },
                );
                self.emit_spark_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 3,
                        colors: [[1.95, 1.18, 0.42], [1.45, 0.86, 0.28]],
                        elev_range: (0.25, 0.82),
                        speed_range: (70.0, 148.0),
                        half_size_range: (1.3, 2.2),
                        dur_range: (0.13, 0.22),
                    },
                );
            }
            ImpactSurfaceKind::Armor => {
                self.emit_spark_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 10,
                        colors: [[3.85, 2.95, 1.65], [3.65, 1.65, 0.32]],
                        elev_range: (0.12, 0.72),
                        speed_range: (140.0, 295.0),
                        half_size_range: (1.9, 3.4),
                        dur_range: (0.16, 0.27),
                    },
                );
                self.emit_alpha_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 2,
                        shape: SHAPE_SMOKE_WISP,
                        colors: [[0.24, 0.22, 0.20], [0.28, 0.25, 0.22]],
                        elev_range: (0.40, 0.85),
                        speed_range: (28.0, 66.0),
                        gravity_z: -60.0,
                        drag: 2.8,
                        start_sz_range: (3.2, 4.0),
                        end_sz_range: (9.5, 11.5),
                        base_alpha: 0.42,
                        spin_range: 3.0,
                        dur_range: (0.24, 0.36),
                    },
                );
            }
        }
        true
    }

    /// Spawns a surface-typed bullet impact burst at `pos` oriented around `normal`, and—when the
    /// surface supports a persistent decal (`surface.default_decal_kind()` is `Some`, i.e. all
    /// solid surfaces except [`ImpactSurfaceKind::Shield`])—also places the matching persistent
    /// surface decal (`BulletHole`, `BloodSplat`, or `IceCrack`) with `decal_radius_uu` so it
    /// receives sun/sky hemisphere lighting and HeightFog attenuation in `QUAD_SHADER`
    /// (**UNVERIFIED** clean-room host polish).
    pub fn spawn_surface_bullet_impact_with_decal(
        &mut self,
        pos: [f32; 3],
        normal: [f32; 3],
        surface: ImpactSurfaceKind,
        decal_radius_uu: f32,
    ) -> bool {
        if !self.spawn_surface_bullet_impact(pos, normal, surface) {
            return false;
        }
        if let Some(kind) = surface.default_decal_kind() {
            let radius = if decal_radius_uu.is_finite() && decal_radius_uu > 0.0 {
                decal_radius_uu
            } else {
                10.0
            };
            let _ = self.spawn_impact_decal(pos, normal, radius, kind);
        }
        true
    }

    /// Spawns a vivid per-element muzzle flash starburst, short forward tracer jet, and elemental
    /// discharge cone along normalized `dir` covering `Physical` (`Kinetic`), `Fire`, `Shock`,
    /// `Corrosive`, `Slag`, and `Explosive` (**UNVERIFIED** clean-room BL2 palette approximation).
    ///
    /// Rejects non-finite `pos` or `dir` (`false`); a zero-length `dir` safely falls back to `+X`.
    pub fn spawn_elemental_muzzle_flash(
        &mut self,
        pos: [f32; 3],
        dir: [f32; 3],
        element: VfxElement,
    ) -> bool {
        if !is_finite_3(pos) || !is_finite_3(dir) {
            return false;
        }
        let d = normalize_or_default(dir, [1.0, 0.0, 0.0]);
        let (t1, t2) = orthonormal_basis(d);
        let muzzle_rgb = element.muzzle_color_rgb();
        let elem_rgb = element.element_color_rgb();
        let is_explosive = element == VfxElement::Explosive;
        let flash_size = if is_explosive { 16.5 } else { 11.5 };
        let flash_dur = if is_explosive { 0.082 } else { 0.068 };
        let roll_rad = self.next_unit() * std::f32::consts::TAU;

        self.push_muzzle_flash_bounded(MuzzleFlashEffect {
            position: pos,
            half_size: flash_size,
            color: muzzle_rgb,
            roll_rad,
            age: 0.0,
            duration: flash_dur,
        });

        let jet_len = if is_explosive { 62.0 } else { 46.0 };
        let jet_end = [
            (f64::from(pos[0]) + d[0] * jet_len) as f32,
            (f64::from(pos[1]) + d[1] * jet_len) as f32,
            (f64::from(pos[2]) + d[2] * jet_len) as f32,
        ];
        let tracer_width = if is_explosive { 3.6 } else { 2.4 };
        self.push_tracer_with_width(pos, jet_end, elem_rgb, tracer_width, 0.11);

        match element {
            VfxElement::Kinetic => {
                self.emit_spark_cone_spec(
                    pos,
                    d,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 5,
                        colors: [muzzle_rgb, elem_rgb],
                        elev_range: (0.62, 0.98),
                        speed_range: (120.0, 240.0),
                        half_size_range: (1.5, 2.5),
                        dur_range: (0.09, 0.15),
                    },
                );
                self.emit_alpha_cone_spec(
                    pos,
                    d,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 2,
                        shape: SHAPE_SMOKE_WISP,
                        colors: [[0.56, 0.54, 0.50], [0.44, 0.42, 0.40]],
                        elev_range: (0.72, 0.98),
                        speed_range: (35.0, 80.0),
                        gravity_z: 22.0,
                        drag: 3.0,
                        start_sz_range: (3.6, 5.0),
                        end_sz_range: (11.0, 15.0),
                        base_alpha: 0.36,
                        spin_range: 2.2,
                        dur_range: (0.20, 0.32),
                    },
                );
            }
            VfxElement::Fire => {
                for i in 0..4usize {
                    let spread = (i as f64 / 3.0 - 0.5) * 0.55;
                    let (sa, ca) = (sin_f64(spread), cos_f64(spread));
                    let spd = 125.0 + f64::from(self.next_unit()) * 110.0;
                    let vel = [
                        ((d[0] * ca + t1[0] * sa) * spd) as f32,
                        ((d[1] * ca + t1[1] * sa) * spd) as f32,
                        ((d[2] * ca + t1[2] * sa) * spd) as f32,
                    ];
                    let half_size = 4.6 + self.next_unit() * 2.8;
                    let dur = 0.16 + self.next_unit() * 0.10;
                    self.push_spark(SparkEffect {
                        position: pos,
                        velocity: vel,
                        half_size,
                        color: if i % 2 == 0 { muzzle_rgb } else { elem_rgb },
                        shape: SHAPE_FLAME_WISP,
                        age: 0.0,
                        duration: dur,
                    });
                }
                self.emit_spark_cone_spec(
                    pos,
                    d,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 4,
                        colors: [[3.90, 1.10, 0.18], elem_rgb],
                        elev_range: (0.55, 0.96),
                        speed_range: (130.0, 260.0),
                        half_size_range: (1.6, 2.8),
                        dur_range: (0.12, 0.22),
                    },
                );
            }
            VfxElement::Shock => {
                for i in 0..3usize {
                    let az = (i as f64 / 3.0) * std::f64::consts::TAU
                        + f64::from(self.next_unit()) * 0.6;
                    let (sa, ca) = (sin_f64(az), cos_f64(az));
                    let reach = 26.0 + f64::from(self.next_unit()) * 18.0;
                    let end = [
                        (f64::from(pos[0]) + d[0] * reach + (t1[0] * ca + t2[0] * sa) * 10.0)
                            as f32,
                        (f64::from(pos[1]) + d[1] * reach + (t1[1] * ca + t2[1] * sa) * 10.0)
                            as f32,
                        (f64::from(pos[2]) + d[2] * reach + (t1[2] * ca + t2[2] * sa) * 10.0)
                            as f32,
                    ];
                    let phase_seed = self.next_unit() * std::f32::consts::TAU;
                    self.push_tendril(TendrilArcEffect {
                        mode: super::TendrilMode::StaticArc,
                        start: pos,
                        end,
                        orbit_radius: 0.0,
                        orbit_angle: 0.0,
                        orbit_speed: 0.0,
                        orbit_tilt: 0.0,
                        half_width: 1.5,
                        color: muzzle_rgb,
                        shape: SHAPE_SHOCK_ARC,
                        phase_seed,
                        age: 0.0,
                        duration: 0.14,
                    });
                }
                self.emit_spark_cone_spec(
                    pos,
                    d,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 6,
                        colors: [muzzle_rgb, [0.45, 2.40, 3.85]],
                        elev_range: (0.58, 0.96),
                        speed_range: (145.0, 275.0),
                        half_size_range: (1.5, 2.6),
                        dur_range: (0.10, 0.18),
                    },
                );
            }
            VfxElement::Corrosive => {
                self.emit_alpha_cone_spec(
                    pos,
                    d,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 4,
                        shape: SHAPE_DRIP,
                        colors: [[0.85, 2.45, 0.24], [0.58, 1.85, 0.16]],
                        elev_range: (0.60, 0.96),
                        speed_range: (110.0, 225.0),
                        gravity_z: -240.0,
                        drag: 1.2,
                        start_sz_range: (2.4, 3.8),
                        end_sz_range: (3.2, 5.2),
                        base_alpha: 0.86,
                        spin_range: 4.5,
                        dur_range: (0.18, 0.30),
                    },
                );
                self.emit_spark_cone_spec(
                    pos,
                    d,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 5,
                        colors: [muzzle_rgb, elem_rgb],
                        elev_range: (0.58, 0.96),
                        speed_range: (115.0, 230.0),
                        half_size_range: (1.6, 2.8),
                        dur_range: (0.12, 0.20),
                    },
                );
            }
            VfxElement::Slag => {
                for i in 0..4usize {
                    let spread = (i as f64 / 3.0 - 0.5) * 0.60;
                    let (sa, ca) = (sin_f64(spread), cos_f64(spread));
                    let spd = 115.0 + f64::from(self.next_unit()) * 115.0;
                    let vel = [
                        ((d[0] * ca + t1[0] * sa) * spd) as f32,
                        ((d[1] * ca + t1[1] * sa) * spd) as f32,
                        ((d[2] * ca + t1[2] * sa) * spd) as f32,
                    ];
                    let half_size = 3.2 + self.next_unit() * 2.0;
                    let dur = 0.16 + self.next_unit() * 0.10;
                    self.push_spark(SparkEffect {
                        position: pos,
                        velocity: vel,
                        half_size,
                        color: if i % 2 == 0 { muzzle_rgb } else { elem_rgb },
                        shape: SHAPE_SLAG_CRYSTAL,
                        age: 0.0,
                        duration: dur,
                    });
                }
                self.emit_spark_cone_spec(
                    pos,
                    d,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 4,
                        colors: [muzzle_rgb, elem_rgb],
                        elev_range: (0.58, 0.96),
                        speed_range: (125.0, 235.0),
                        half_size_range: (1.5, 2.6),
                        dur_range: (0.11, 0.19),
                    },
                );
            }
            VfxElement::Explosive => {
                self.emit_spark_cone_spec(
                    pos,
                    d,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 8,
                        colors: [muzzle_rgb, elem_rgb],
                        elev_range: (0.48, 0.95),
                        speed_range: (145.0, 295.0),
                        half_size_range: (2.0, 3.4),
                        dur_range: (0.13, 0.24),
                    },
                );
                self.emit_alpha_cone_spec(
                    pos,
                    d,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 4,
                        shape: SHAPE_SMOKE_WISP,
                        colors: [[0.42, 0.34, 0.24], [0.28, 0.24, 0.20]],
                        elev_range: (0.58, 0.96),
                        speed_range: (48.0, 115.0),
                        gravity_z: 30.0,
                        drag: 2.6,
                        start_sz_range: (4.8, 7.2),
                        end_sz_range: (16.0, 24.0),
                        base_alpha: 0.56,
                        spin_range: 2.8,
                        dur_range: (0.28, 0.46),
                    },
                );
            }
        }
        true
    }

    /// Spawns Boom & Bewm's incoming mortar landing telegraph ring on the ground plane (`+Z` up):
    /// an outer warning halo blending from amber (`urgency_01 = 0.0`) to urgent crimson
    /// (`urgency_01 = 1.0`), an inward-converging reticle ring whose duration tightens with urgency,
    /// a vertical target flare, and subtle perimeter sparks (**UNVERIFIED** clean-room host VFX).
    ///
    /// Rejects non-finite `center`/`urgency_01` or non-positive/non-finite `radius_uu` (`false`).
    pub fn spawn_boss_mortar_telegraph_ring(
        &mut self,
        center: [f32; 3],
        radius_uu: f32,
        urgency_01: f32,
    ) -> bool {
        if !is_finite_3(center)
            || !radius_uu.is_finite()
            || radius_uu <= 0.0
            || !urgency_01.is_finite()
        {
            return false;
        }
        let r = radius_uu.clamp(24.0, 1200.0);
        let u = urgency_01.clamp(0.0, 1.0);
        let color = blend_rgb([3.40, 1.65, 0.25], [4.00, 0.42, 0.12], u);
        let inner_color = blend_rgb([3.80, 2.35, 0.45], [4.00, 0.78, 0.22], u);
        let dur = 0.90 - 0.55 * u;
        let up_n = Some([0.0, 0.0, 1.0]);

        self.push_burst_ring_shaped(center, r, color, dur, false, SHAPE_NOVA_RING, up_n);
        self.push_burst_ring_shaped(
            center,
            (r * 0.92).max(20.0),
            inner_color,
            dur,
            true,
            SHAPE_NOVA_RING,
            up_n,
        );
        self.push_spark(SparkEffect {
            position: center,
            velocity: [0.0, 0.0, 28.0 + 36.0 * u],
            half_size: (r * 0.08).clamp(8.0, 26.0),
            color: inner_color,
            shape: SHAPE_BEACON_FLARE,
            age: 0.0,
            duration: dur * 0.75,
        });
        let sparks = if u >= 0.6 { 8usize } else { 4usize };
        for i in 0..sparks {
            let az = (i as f64 / sparks as f64) * std::f64::consts::TAU
                + f64::from(self.next_unit()) * 0.25;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let rim_pos = [
                (f64::from(center[0]) + ca * f64::from(r)) as f32,
                (f64::from(center[1]) + sa * f64::from(r)) as f32,
                center[2] + 4.0,
            ];
            let spd = 45.0 + f64::from(self.next_unit()) * 65.0;
            let half_size = 2.6 + self.next_unit() * 1.8;
            self.push_spark(SparkEffect {
                position: rim_pos,
                velocity: [(-ca * spd * 0.35) as f32, (-sa * spd * 0.35) as f32, 65.0 + 55.0 * u],
                half_size,
                color,
                shape: SHAPE_SPARK,
                age: 0.0,
                duration: (dur * 0.65).clamp(0.18, 0.55),
            });
        }
        true
    }

    /// Spawns Captain Flynt's 360-degree sweeping fire-nova ring wave: hot core flare, double
    /// staggered ground-aligned incendiary nova rings, radial outward flame wisps, ember sparks,
    /// and dark charred smoke plumes (**UNVERIFIED** clean-room host VFX).
    ///
    /// Rejects non-finite `center` or non-positive/non-finite `radius_uu`/`intensity` (`false`).
    pub fn spawn_flynt_fire_nova_ring(
        &mut self,
        center: [f32; 3],
        radius_uu: f32,
        intensity: f32,
    ) -> bool {
        if !is_finite_3(center)
            || !radius_uu.is_finite()
            || radius_uu <= 0.0
            || !intensity.is_finite()
            || intensity <= 0.0
        {
            return false;
        }
        let r = radius_uu.clamp(36.0, 1200.0);
        let s = intensity.clamp(0.25, 3.0);
        let fire_rgb = VfxElement::Fire.element_color_rgb();
        let fire_hot = [4.00, 2.15, 0.38];
        let up = [0.0, 0.0, 1.0];
        let (t1, t2) = orthonormal_basis(up);
        let up_n = Some([0.0, 0.0, 1.0]);

        let flash_roll = self.next_unit() * std::f32::consts::TAU;
        self.push_muzzle_flash_bounded(MuzzleFlashEffect {
            position: center,
            half_size: (r * 0.24 * s).clamp(18.0, 92.0),
            color: VfxElement::Fire.muzzle_color_rgb(),
            roll_rad: flash_roll,
            age: 0.0,
            duration: 0.14,
        });
        self.push_burst_ring_shaped(
            center,
            r,
            [3.80, 1.25, 0.18],
            0.42,
            false,
            SHAPE_NOVA_RING,
            up_n,
        );
        self.push_burst_ring_shaped(
            center,
            (r * 0.78).max(28.0),
            fire_hot,
            0.30,
            false,
            SHAPE_NOVA_RING,
            up_n,
        );
        let plumes = 12usize;
        for i in 0..plumes {
            let az = (i as f64 / plumes as f64) * std::f64::consts::TAU
                + f64::from(self.next_unit()) * 0.2;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let spd = (140.0 + f64::from(self.next_unit()) * 135.0) * f64::from(s.min(2.0));
            let half_size = (6.5 + self.next_unit() * 4.0) * s.clamp(0.7, 1.8);
            let vz = 42.0 + self.next_unit() * 58.0;
            let duration = 0.34 + self.next_unit() * 0.20;
            self.push_spark(SparkEffect {
                position: center,
                velocity: [(ca * spd) as f32, (sa * spd) as f32, vz],
                half_size,
                color: if i % 2 == 0 { fire_rgb } else { fire_hot },
                shape: SHAPE_FLAME_WISP,
                age: 0.0,
                duration,
            });
        }
        self.emit_spark_cone_spec(
            center,
            up,
            t1,
            t2,
            SparkConeSpec {
                count: 10,
                colors: [fire_rgb, fire_hot],
                elev_range: (0.14, 0.72),
                speed_range: (110.0, 260.0),
                half_size_range: (2.2, 3.8),
                dur_range: (0.24, 0.44),
            },
        );
        self.emit_alpha_cone_spec(
            center,
            up,
            t1,
            t2,
            AlphaConeSpec {
                count: 6,
                shape: SHAPE_SMOKE_WISP,
                colors: [[0.22, 0.14, 0.10], [0.32, 0.20, 0.13]],
                elev_range: (0.22, 0.88),
                speed_range: (45.0, 115.0),
                gravity_z: 48.0,
                drag: 2.2,
                start_sz_range: (9.0, 15.0),
                end_sz_range: (30.0, 48.0),
                base_alpha: 0.62,
                spin_range: 2.6,
                dur_range: (0.48, 0.84),
            },
        );
        true
    }

    /// Spawns the Bullymong hurled-boulder midair shatter counterplay burst: crisp pale-gold
    /// intercept flash, compact granite shock ring, radial rock chunks biased along `incoming_dir`
    /// momentum, billowing stone dust clouds, and grit sparks (**UNVERIFIED** clean-room host VFX).
    ///
    /// Rejects non-finite `center`/`incoming_dir` or non-positive/non-finite `scale` (`false`). A
    /// zero-length `incoming_dir` safely falls back to `+X`.
    pub fn spawn_boulder_midair_shatter(
        &mut self,
        center: [f32; 3],
        incoming_dir: [f32; 3],
        scale: f32,
    ) -> bool {
        if !is_finite_3(center) || !is_finite_3(incoming_dir) || !scale.is_finite() || scale <= 0.0 {
            return false;
        }
        let s = scale.clamp(0.25, 4.0);
        let dir = normalize_or_default(incoming_dir, [1.0, 0.0, 0.0]);
        let (t1, t2) = orthonormal_basis(dir);
        let up = [0.0, 0.0, 1.0];
        let (ut1, ut2) = orthonormal_basis(up);

        let flash_roll = self.next_unit() * std::f32::consts::TAU;
        self.push_muzzle_flash_bounded(MuzzleFlashEffect {
            position: center,
            half_size: 20.0 * s,
            color: [3.20, 2.85, 2.15],
            roll_rad: flash_roll,
            age: 0.0,
            duration: 0.11,
        });
        self.push_burst_ring(center, 72.0 * s, [1.85, 1.78, 1.68], 0.28, false);

        let chunks = 10usize;
        for i in 0..chunks {
            let az = (i as f64 / chunks as f64) * std::f64::consts::TAU
                + f64::from(self.next_unit()) * 0.45;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let radial_spd = (95.0 + f64::from(self.next_unit()) * 145.0) * f64::from(s.min(2.0));
            let fwd_bias = (55.0 + f64::from(self.next_unit()) * 75.0) * f64::from(s.min(2.0));
            let vel = [
                ((t1[0] * ca + t2[0] * sa) * radial_spd + dir[0] * fwd_bias) as f32,
                ((t1[1] * ca + t2[1] * sa) * radial_spd + dir[1] * fwd_bias) as f32,
                ((t1[2] * ca + t2[2] * sa) * radial_spd + dir[2] * fwd_bias + 45.0) as f32,
            ];
            let chunk_color = if i % 2 == 0 { [0.68, 0.62, 0.56] } else { [0.46, 0.42, 0.38] };
            let sz_clamp = s.clamp(0.6, 1.8);
            let start_half_size = (4.6 + self.next_unit() * 3.4) * sz_clamp;
            let end_half_size = (3.8 + self.next_unit() * 2.6) * sz_clamp;
            let roll_rad = self.next_unit() * std::f32::consts::TAU;
            let angular_vel = (self.next_unit() - 0.5) * 14.0;
            let phase_seed = self.next_unit() * std::f32::consts::TAU;
            let duration = 0.42 + self.next_unit() * 0.28;
            self.push_combat_alpha_particle(super::CombatAlphaParticle {
                position: center,
                velocity: vel,
                gravity_z: -560.0,
                drag: 0.40,
                start_half_size,
                end_half_size,
                color: chunk_color,
                base_alpha: 0.96,
                roll_rad,
                angular_vel,
                shape: SHAPE_SLAG_CRYSTAL,
                phase_seed,
                age: 0.0,
                duration,
            });
        }
        self.emit_alpha_cone_spec(
            center,
            up,
            ut1,
            ut2,
            AlphaConeSpec {
                count: 7,
                shape: SHAPE_SMOKE_WISP,
                colors: [[0.58, 0.54, 0.48], [0.42, 0.39, 0.35]],
                elev_range: (-0.35, 0.90),
                speed_range: (38.0, 115.0),
                gravity_z: -60.0,
                drag: 2.3,
                start_sz_range: (8.0 * s.min(1.8), 13.0 * s.min(1.8)),
                end_sz_range: (26.0 * s.min(1.8), 42.0 * s.min(1.8)),
                base_alpha: 0.68,
                spin_range: 2.4,
                dur_range: (0.42, 0.72),
            },
        );
        self.emit_spark_cone_spec(
            center,
            dir,
            t1,
            t2,
            SparkConeSpec {
                count: 8,
                colors: [[2.45, 2.15, 1.55], [1.45, 1.32, 1.12]],
                elev_range: (-0.65, 0.85),
                speed_range: (90.0, 220.0),
                half_size_range: (1.8, 3.2),
                dur_range: (0.16, 0.30),
            },
        );
        true
    }
}
