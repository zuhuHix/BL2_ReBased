//! Owner: lane VP5 (Ambient Sanctuary Particles).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-09-13-ambient-sanctuary-particles.md`.
//!
//! Clean-room discovery of placed `Engine.Emitter` actors from loaded `.upk` level packages plus deterministic
//! ambient atmospheric particles (steam vents, chimney smoke, electrical sparks, hologram projector wisps, and
//! sunlit Pandora dust motes) rendered inside `ow-host`'s HDR `Rgba16Float` VFX pass.
//!
//! **Status: UNVERIFIED.** Emitter placements and template names are read directly from the installed game's
//! cooked packages (`TheWorld.PersistentLevel.Emitter_*` actors and their `ParticleSystemComponent.Template`
//! references), while emitter-to-kind classification, spawn cadence, trajectories, colours, sizes, and procedural
//! quad visuals are clean-room host approximations; Borderlands 2's Cascade particle modules and shaders are not
//! read here (AGENTS.md rules 4 & 7).

use ow_assets::scene::Scene;
use ow_core::num::{cos_f64, pow_f64, sin_f64, sqrt_f64};
use ow_core::units::Rotator;
use ow_defs::DefStore;
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropEntry, PropValue};

const LEVEL_PREFIX: &str = "TheWorld.PersistentLevel.";

/// Hard cap on simultaneously tracked world emitters so CPU particle evaluation stays strictly bounded (< 0.1 ms).
pub const MAX_AMBIENT_EMITTERS: usize = 64;
/// Hard cap on simultaneously rendered ambient particle quads across alpha-blended and additive pipelines.
pub const MAX_AMBIENT_QUADS: usize = 512;
/// Bounded count of camera-local sunlit Pandora dust motes floating in `[150..900]` uu around the player eye.
pub const AMBIENT_DUST_MOTE_COUNT: usize = 48;

/// Inner radius (uu) inside which camera-local dust motes are completely faded out so they never obstruct vision.
pub const DUST_MOTE_MIN_DIST: f32 = 150.0;
/// Distance (uu) where camera-local dust motes reach full soft opacity.
pub const DUST_MOTE_FADE_IN_DIST: f32 = 260.0;
/// Distance (uu) where camera-local dust motes begin fading out toward the outer shell.
pub const DUST_MOTE_FADE_OUT_DIST: f32 = 720.0;
/// Outer radius (uu) beyond which camera-local dust motes fade completely to zero.
pub const DUST_MOTE_MAX_DIST: f32 = 900.0;

/// Toroidal world-space wrap box spans (uu) for parallax-accurate camera-local dust motes
/// (`>= 2.0 * DUST_MOTE_MAX_DIST` on every axis so wrapping always occurs where `far_fade == 0.0`).
const DUST_BOX_XY: f64 = 1800.0;
const DUST_BOX_Z: f64 = 1800.0;

/// Maximum camera distance (uu) at which short-range emitters (steam, sparks, local dust) emit quads.
const LOCAL_EMITTER_MAX_DIST: f64 = 3200.0;
/// Maximum camera distance (uu) at which tall skyline emitters (chimney smoke, dome/hologram beams) emit quads.
const SKYLINE_EMITTER_MAX_DIST: f64 = 6500.0;

/// Clean-room ambient classification for placed `Engine.Emitter` actors (**UNVERIFIED** host approximation).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AmbientEmitterKind {
    SteamVent,
    ChimneySmoke,
    ElectricSpark,
    HologramBeam,
    AmbientDust,
}

/// Blend mode for an emitted ambient atmospheric quad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmbientBlend {
    /// Alpha-blended soft volumetric steam/smoke wisp.
    Alpha,
    /// HDR additive glowing spark, dust mote, or hologram projector wisp.
    Additive,
}

/// Procedural quad shape selector shared with `crate::vfx` (**UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmbientQuadShape {
    /// Soft volumetric radial cloud/billow wisp (alpha-blended).
    SmokeWisp,
    /// Crisp glowing electrical spark (additive).
    Spark,
    /// Soft warm-gold sunlit dust mote (additive).
    DustMote,
    /// Soft holographic projector shimmer wisp (additive).
    HoloWisp,
}

/// One ready-to-upload ambient particle quad in world space (uu).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AmbientQuad {
    pub position: [f32; 3],
    pub half_size: f32,
    pub roll_rad: f32,
    /// Linear HDR RGB + opacity alpha in `[0, 1]`.
    pub color: [f32; 4],
    pub shape: AmbientQuadShape,
    pub blend: AmbientBlend,
    /// Animation phase / shader scroll parameter.
    pub phase: f32,
    /// Squared world-space distance to camera (used for deterministic back-to-front sorting of alpha wisps).
    pub dist_sq: f64,
}

/// One discovered and classified `Engine.Emitter` placement from a loaded `.upk` level package.
#[derive(Debug, Clone, PartialEq)]
pub struct AmbientEmitter {
    pub level: String,
    pub path: String,
    pub template: String,
    pub kind: AmbientEmitterKind,
    pub location: [f32; 3],
    pub rotation: Rotator,
    /// Clamped visual scale multiplier derived from `DrawScale` / `DrawScale3D` / component `Scale`.
    pub scale: f32,
    /// Deterministic seed hashed from `(level, path, template)`.
    pub seed: u32,
}

/// Per-kind emitter counts tracked by [`AmbientVfxState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AmbientEmitterCounts {
    pub total_discovered: usize,
    pub inactive_skipped: usize,
    pub hidden_skipped: usize,
    pub unclassified_skipped: usize,
    pub steam: usize,
    pub smoke: usize,
    pub spark: usize,
    pub holo: usize,
    pub dust: usize,
}

impl AmbientEmitterCounts {
    pub fn active_emitters(&self) -> usize {
        self.steam + self.smoke + self.spark + self.holo + self.dust
    }
}

/// Deterministic CPU simulation state for ambient Sanctuary emitters + camera-local sunlit Pandora dust motes.
///
/// Stepped strictly outside `PlayWorld` simulation ticks so `--walk` and `--slice-gate` stay bit-identical.
#[derive(Debug, Clone)]
pub struct AmbientVfxState {
    emitters: Vec<AmbientEmitter>,
    counts: AmbientEmitterCounts,
    elapsed: f32,
    dust_motes_enabled: bool,
}

impl Default for AmbientVfxState {
    fn default() -> Self {
        Self::empty()
    }
}

impl AmbientVfxState {
    /// Empty ambient state with no world emitters and sunlit dust motes enabled.
    pub fn empty() -> Self {
        Self {
            emitters: Vec::new(),
            counts: AmbientEmitterCounts::default(),
            elapsed: 0.0,
            dust_motes_enabled: true,
        }
    }

    /// Builds an ambient VFX state from explicit synthetic emitters (for deterministic unit/GPU tests).
    pub fn from_emitters(emitters: Vec<AmbientEmitter>, dust_motes_enabled: bool) -> Self {
        let mut counts = AmbientEmitterCounts {
            total_discovered: emitters.len(),
            ..AmbientEmitterCounts::default()
        };
        let mut bounded: Vec<AmbientEmitter> = emitters
            .into_iter()
            .filter(|e| e.location.iter().all(|v| v.is_finite()) && e.scale.is_finite() && e.scale > 0.0)
            .collect();
        bounded.sort_by(|a, b| a.level.cmp(&b.level).then_with(|| a.path.cmp(&b.path)));
        bounded.truncate(MAX_AMBIENT_EMITTERS);
        for em in &bounded {
            match em.kind {
                AmbientEmitterKind::SteamVent => counts.steam += 1,
                AmbientEmitterKind::ChimneySmoke => counts.smoke += 1,
                AmbientEmitterKind::ElectricSpark => counts.spark += 1,
                AmbientEmitterKind::HologramBeam => counts.holo += 1,
                AmbientEmitterKind::AmbientDust => counts.dust += 1,
            }
        }
        Self {
            emitters: bounded,
            counts,
            elapsed: 0.0,
            dust_motes_enabled,
        }
    }

    /// Discovers placed `Engine.Emitter` actors across all levels in `scene` using read-only package access
    /// (same read-only path as `lighting.rs`; leaves `ow_assets::scene` untouched).
    pub fn from_scene(defs: &DefStore, scene: &Scene) -> Self {
        Self::from_scene_excluding(defs, scene, &[])
    }

    /// Like [`Self::from_scene`], skipping any streamed sublevel listed in `excluded_levels`
    /// (e.g. `Sanctuary_Outer` when Sanctuary is in its landed state).
    pub fn from_scene_excluding(defs: &DefStore, scene: &Scene, excluded_levels: &[String]) -> Self {
        let mut counts = AmbientEmitterCounts::default();
        let mut emitters = Vec::new();

        for level in &scene.levels {
            if excluded_levels
                .iter()
                .any(|ex| ex.eq_ignore_ascii_case(&level.name))
            {
                continue;
            }
            let pkg = defs.packages().get(level.package);
            let export_count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
            for index in 1..=export_count {
                let Ok(entry) = pkg.object(index) else {
                    continue;
                };
                if entry.class == 0 {
                    continue;
                }
                let Ok(class) = pkg.path_of(entry.class) else {
                    continue;
                };
                if class != "Engine.Emitter" {
                    continue;
                }
                let Ok(path) = pkg.path_of(index) else {
                    continue;
                };
                if !path.starts_with(LEVEL_PREFIX) {
                    continue;
                }
                counts.total_discovered += 1;
                match read_emitter_export(pkg, &level.name, index, &path) {
                    EmitterRead::Active(em) => emitters.push(em),
                    EmitterRead::Hidden => counts.hidden_skipped += 1,
                    EmitterRead::Inactive => counts.inactive_skipped += 1,
                    EmitterRead::Unclassified => counts.unclassified_skipped += 1,
                    EmitterRead::Invalid => {}
                }
            }
        }

        emitters.sort_by(|a, b| a.level.cmp(&b.level).then_with(|| a.path.cmp(&b.path)));
        emitters.truncate(MAX_AMBIENT_EMITTERS);

        for em in &emitters {
            match em.kind {
                AmbientEmitterKind::SteamVent => counts.steam += 1,
                AmbientEmitterKind::ChimneySmoke => counts.smoke += 1,
                AmbientEmitterKind::ElectricSpark => counts.spark += 1,
                AmbientEmitterKind::HologramBeam => counts.holo += 1,
                AmbientEmitterKind::AmbientDust => counts.dust += 1,
            }
        }

        Self {
            emitters,
            counts,
            elapsed: 0.0,
            dust_motes_enabled: true,
        }
    }

    /// Enables or disables the camera-local sunlit Pandora dust mote field.
    pub fn with_dust_motes(mut self, enabled: bool) -> Self {
        self.dust_motes_enabled = enabled;
        self
    }

    pub fn emitters(&self) -> &[AmbientEmitter] {
        &self.emitters
    }

    pub fn counts(&self) -> AmbientEmitterCounts {
        self.counts
    }

    pub fn elapsed(&self) -> f32 {
        self.elapsed
    }

    pub fn dust_motes_enabled(&self) -> bool {
        self.dust_motes_enabled
    }

    pub fn is_empty(&self) -> bool {
        self.emitters.is_empty() && !self.dust_motes_enabled
    }

    /// Concise one-line startup log summary for `--play`.
    pub fn summary(&self) -> String {
        let c = self.counts;
        let active = c.active_emitters();
        if c.dust > 0 {
            format!(
                "ambient vfx: {active} emitters ({} steam, {} smoke, {} sparks, {} holo, {} dust) + {} dust motes",
                c.steam,
                c.smoke,
                c.spark,
                c.holo,
                c.dust,
                if self.dust_motes_enabled { AMBIENT_DUST_MOTE_COUNT } else { 0 },
            )
        } else {
            format!(
                "ambient vfx: {active} emitters ({} steam, {} smoke, {} sparks, {} holo) + {} dust motes",
                c.steam,
                c.smoke,
                c.spark,
                c.holo,
                if self.dust_motes_enabled { AMBIENT_DUST_MOTE_COUNT } else { 0 },
            )
        }
    }

    /// Deterministically advances ambient animation time by `dt` seconds (clamped and finite-guarded).
    pub fn step(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let clamped_dt = dt.min(0.25);
        let next = self.elapsed + clamped_dt;
        self.elapsed = if next.is_finite() {
            next.rem_euclid(1_000_000.0)
        } else {
            0.0
        };
    }

    /// Evaluates active ambient particles around `camera_pos` (uu) into strictly bounded
    /// `(alpha_quads, additive_quads)` lists with `alpha_quads.len() + additive_quads.len() <= MAX_AMBIENT_QUADS`.
    ///
    /// Alpha-blended smoke/steam quads are sorted deterministically back-to-front by distance from `camera_pos`.
    pub fn collect_quads(&self, camera_pos: [f32; 3]) -> (Vec<AmbientQuad>, Vec<AmbientQuad>) {
        if !camera_pos.iter().all(|v| v.is_finite()) || self.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let cam = [
            f64::from(camera_pos[0]),
            f64::from(camera_pos[1]),
            f64::from(camera_pos[2]),
        ];

        // Reserve space for camera-local sunlit dust motes first so Pandora air always feels alive,
        // and split remaining budget cleanly across nearest active world emitters.
        let mut alpha_quads: Vec<AmbientQuad> = Vec::with_capacity(256);
        let mut additive_quads: Vec<AmbientQuad> = Vec::with_capacity(192);

        if self.dust_motes_enabled {
            emit_sunlit_dust_motes(cam, self.elapsed, &mut additive_quads);
        }

        // Order emitters by camera distance (deterministic tie-break on index) so nearby vents/sparks
        // always take priority under the strict MAX_AMBIENT_QUADS budget.
        let mut near_emitters: Vec<(f64, usize)> = self
            .emitters
            .iter()
            .enumerate()
            .filter_map(|(idx, em)| {
                let dx = f64::from(em.location[0]) - cam[0];
                let dy = f64::from(em.location[1]) - cam[1];
                let dz = f64::from(em.location[2]) - cam[2];
                let d2 = dx * dx + dy * dy + dz * dz;
                if !d2.is_finite() {
                    return None;
                }
                let max_d = match em.kind {
                    AmbientEmitterKind::ChimneySmoke | AmbientEmitterKind::HologramBeam => {
                        SKYLINE_EMITTER_MAX_DIST
                    }
                    AmbientEmitterKind::SteamVent
                    | AmbientEmitterKind::ElectricSpark
                    | AmbientEmitterKind::AmbientDust => LOCAL_EMITTER_MAX_DIST,
                };
                (d2 <= max_d * max_d).then_some((d2, idx))
            })
            .collect();

        near_emitters.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

        for &(_, idx) in &near_emitters {
            let total_now = alpha_quads.len() + additive_quads.len();
            if total_now >= MAX_AMBIENT_QUADS {
                break;
            }
            let remaining = MAX_AMBIENT_QUADS - total_now;
            let em = &self.emitters[idx];
            match em.kind {
                AmbientEmitterKind::SteamVent => {
                    emit_steam_vent(em, cam, self.elapsed, remaining, &mut alpha_quads);
                }
                AmbientEmitterKind::ChimneySmoke => {
                    emit_chimney_smoke(em, cam, self.elapsed, remaining, &mut alpha_quads);
                }
                AmbientEmitterKind::ElectricSpark => {
                    emit_electric_sparks(em, cam, self.elapsed, remaining, &mut additive_quads);
                }
                AmbientEmitterKind::HologramBeam => {
                    emit_hologram_beam(em, cam, self.elapsed, remaining, &mut additive_quads);
                }
                AmbientEmitterKind::AmbientDust => {
                    emit_ambient_dust_emitter(em, cam, self.elapsed, remaining, &mut additive_quads);
                }
            }
        }

        // Back-to-front deterministic sort for alpha-blended steam/smoke wisps.
        alpha_quads.sort_by(|a, b| {
            b.dist_sq
                .total_cmp(&a.dist_sq)
                .then_with(|| a.phase.total_cmp(&b.phase))
        });

        (alpha_quads, additive_quads)
    }
}

/// Deterministically classifies a `ParticleSystemComponent.Template` path into a clean-room ambient emitter kind.
///
/// Rejects one-shot combat/story/gore/explosion/liftoff templates cleanly (`None`).
///
/// **Status: UNVERIFIED** clean-room host classification (matched against real `Sanctuary_P` template paths).
pub fn classify_emitter_template(template: &str) -> Option<AmbientEmitterKind> {
    let lower = template.to_ascii_lowercase();

    // Explicitly exclude one-shot explosions, gore, combat impacts, and scripted Sanctuary liftoff/skybox fire.
    const EXCLUDED_TOKENS: [&str; 17] = [
        "explosion",
        "blood",
        "gib",
        "impact",
        "muzzleflash",
        "liftoff",
        "moonshot",
        "phasewalk",
        "phase_blast",
        "phaseoutter",
        "shockwave",
        "fallingrocks",
        "falling_chunks",
        "sky_fire",
        "skybox_fire",
        "shield_hit",
        "dirtkickup",
    ];
    if EXCLUDED_TOKENS.iter().any(|tok| lower.contains(tok)) {
        return None;
    }

    if lower.contains("steam") {
        return Some(AmbientEmitterKind::SteamVent);
    }
    if lower.contains("smokestack")
        || lower.contains("crater_smoke")
        || lower.contains("exhaust_smoke")
        || lower.contains("chimney")
        || (lower.contains("smoke") && !lower.contains("dust"))
    {
        return Some(AmbientEmitterKind::ChimneySmoke);
    }
    if lower.contains("spark")
        || lower.contains("electricfence")
        || lower.contains("claptrapshort")
    {
        return Some(AmbientEmitterKind::ElectricSpark);
    }
    if lower.contains("hologram")
        || lower.contains("projector")
        || lower.contains("dometop")
        || lower.contains("pylonbeam")
        || lower.contains("shield_generator")
        || lower.contains("holo")
    {
        return Some(AmbientEmitterKind::HologramBeam);
    }
    if lower.contains("ambientdust")
        || lower.contains("dustfalling")
        || lower.contains("crusherdust")
        || lower.contains("dust_linger")
        || lower.contains("snow")
        || lower.contains("ash")
    {
        return Some(AmbientEmitterKind::AmbientDust);
    }

    None
}

enum EmitterRead {
    Active(AmbientEmitter),
    Hidden,
    Inactive,
    Unclassified,
    Invalid,
}

fn prop_vec3(entries: &[PropEntry], name: &str) -> Option<[f32; 3]> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name == name)?.value else {
        return None;
    };
    let f = |axis: &str| match fields.iter().find(|e| e.name == axis).map(|e| &e.value) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(*v),
        _ => None,
    };
    Some([f("X")?, f("Y")?, f("Z")?])
}

fn prop_rotator(entries: &[PropEntry], name: &str) -> Option<Rotator> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name == name)?.value else {
        return None;
    };
    let i = |axis: &str| match fields.iter().find(|e| e.name == axis).map(|e| &e.value) {
        Some(PropValue::Int(v)) => Some(*v),
        _ => None,
    };
    Some(Rotator::new(i("Pitch")?, i("Yaw")?, i("Roll")?))
}

fn prop_float(entries: &[PropEntry], name: &str) -> Option<f32> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(*v),
        _ => None,
    }
}

fn prop_bool(entries: &[PropEntry], name: &str) -> Option<bool> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Bool(v)) => Some(*v),
        _ => None,
    }
}

fn prop_object(entries: &[PropEntry], name: &str) -> Option<i32> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Object(r)) if *r != 0 => Some(*r),
        _ => None,
    }
}

fn read_emitter_export(pkg: &Package, level_name: &str, index: i32, path: &str) -> EmitterRead {
    let Ok(actor_tagged) =
        props::read_tagged(pkg, index, PropertyPrefix::PlacedActor.bytes(), &NoArrayTypes)
    else {
        return EmitterRead::Invalid;
    };

    let mut location = prop_vec3(&actor_tagged.entries, "Location").unwrap_or([0.0; 3]);
    let rotation = prop_rotator(&actor_tagged.entries, "Rotation").unwrap_or_default();
    let mut scale = prop_float(&actor_tagged.entries, "DrawScale")
        .filter(|&v| v > 0.0)
        .unwrap_or(1.0);
    if let Some(s3) = prop_vec3(&actor_tagged.entries, "DrawScale3D") {
        let avg = (s3[0].abs() + s3[1].abs() + s3[2].abs()) / 3.0;
        if avg.is_finite() && avg > 0.0 {
            scale *= avg;
        }
    }
    let mut hidden = prop_bool(&actor_tagged.entries, "bHidden").unwrap_or(false);

    let Some(comp_ref) = prop_object(&actor_tagged.entries, "ParticleSystemComponent")
        .filter(|&r| r > 0)
        .or_else(|| {
            let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
            (1..=count).find(|&i| {
                pkg.object(i).is_ok_and(|e| {
                    e.outer == index
                        && e.class != 0
                        && pkg
                            .path_of(e.class)
                            .ok()
                            .is_some_and(|c| c.ends_with("ParticleSystemComponent"))
                })
            })
        })
    else {
        return EmitterRead::Invalid;
    };

    let Ok(comp_tagged) =
        props::read_tagged(pkg, comp_ref, PropertyPrefix::Component.bytes(), &NoArrayTypes)
    else {
        return EmitterRead::Invalid;
    };

    if prop_bool(&comp_tagged.entries, "HiddenGame").unwrap_or(false) {
        hidden = true;
    }
    if hidden {
        return EmitterRead::Hidden;
    }

    let auto_activate = prop_bool(&comp_tagged.entries, "bAutoActivate").unwrap_or(true);
    if !auto_activate {
        return EmitterRead::Inactive;
    }

    if let Some(tr) = prop_vec3(&comp_tagged.entries, "Translation") {
        location[0] += tr[0];
        location[1] += tr[1];
        location[2] += tr[2];
    }
    if let Some(sc) = prop_float(&comp_tagged.entries, "Scale")
        && sc > 0.0
    {
        scale *= sc;
    }
    if let Some(s3) = prop_vec3(&comp_tagged.entries, "Scale3D") {
        let avg = (s3[0].abs() + s3[1].abs() + s3[2].abs()) / 3.0;
        if avg.is_finite() && avg > 0.0 {
            scale *= avg;
        }
    }
    if !location.iter().all(|v| v.is_finite()) || !scale.is_finite() || scale <= 0.0 {
        return EmitterRead::Invalid;
    }
    let clamped_scale = scale.clamp(0.45, 2.5);

    let Some(template_ref) = prop_object(&comp_tagged.entries, "Template") else {
        return EmitterRead::Unclassified;
    };
    let Ok(template) = pkg.path_of(template_ref) else {
        return EmitterRead::Invalid;
    };
    let Some(kind) = classify_emitter_template(&template) else {
        return EmitterRead::Unclassified;
    };

    let seed = fnv1a_32(&[level_name.as_bytes(), path.as_bytes(), template.as_bytes()]);
    EmitterRead::Active(AmbientEmitter {
        level: level_name.to_string(),
        path: path.to_string(),
        template,
        kind,
        location,
        rotation,
        scale: clamped_scale,
        seed,
    })
}

fn fnv1a_32(parts: &[&[u8]]) -> u32 {
    let mut h: u32 = 0x811C_9DC5;
    for part in parts {
        for &b in *part {
            h ^= u32::from(b);
            h = h.wrapping_mul(0x0100_0193);
        }
        h ^= 0xFF;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

/// Deterministic unit hash in `[0.0, 1.0)` from `(seed, salt)`.
fn hash_unit(seed: u32, salt: u32) -> f64 {
    let mut x = seed.wrapping_add(salt.wrapping_mul(0x9E37_79B9));
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    f64::from(x >> 8) * (1.0 / 16_777_216.0)
}

fn smoothstep_f64(edge0: f64, edge1: f64, x: f64) -> f64 {
    if edge1 <= edge0 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn dist_sq_3(pos: [f32; 3], cam: [f64; 3]) -> f64 {
    let dx = f64::from(pos[0]) - cam[0];
    let dy = f64::from(pos[1]) - cam[1];
    let dz = f64::from(pos[2]) - cam[2];
    dx * dx + dy * dy + dz * dz
}

fn push_ambient_quad(
    out: &mut Vec<AmbientQuad>,
    pos: [f32; 3],
    half_size: f32,
    roll_rad: f32,
    color: [f32; 4],
    shape: AmbientQuadShape,
    blend: AmbientBlend,
    phase: f32,
    cam: [f64; 3],
) {
    if !pos.iter().all(|v| v.is_finite())
        || !half_size.is_finite()
        || half_size <= 0.0
        || !roll_rad.is_finite()
        || !phase.is_finite()
        || !color.iter().all(|v| v.is_finite())
        || color[3] <= 0.002
    {
        return;
    }
    let dist_sq = dist_sq_3(pos, cam);
    if !dist_sq.is_finite() {
        return;
    }
    out.push(AmbientQuad {
        position: pos,
        half_size,
        roll_rad,
        color,
        shape,
        blend,
        phase,
        dist_sq,
    });
}

/// Emits soft rising volumetric steam wisps for a `SteamVent` emitter (**UNVERIFIED** host approximation).
fn emit_steam_vent(
    em: &AmbientEmitter,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    out: &mut Vec<AmbientQuad>,
) {
    const PUFFS: usize = 6;
    let count = PUFFS.min(max_quads);
    let scale = f64::from(em.scale);
    let period = 3.6 + hash_unit(em.seed, 1) * 1.1;
    let t_base = f64::from(elapsed) / period;

    for i in 0..count {
        let salt = (i as u32).wrapping_mul(17);
        let phase_off = (i as f64 / PUFFS as f64) + hash_unit(em.seed, salt + 2) * 0.14;
        let cycle = t_base + phase_off;
        let u = cycle.rem_euclid(1.0);
        let epoch = cycle.floor() as i64 as u32;
        let p_seed = em.seed.wrapping_add(epoch.wrapping_mul(0x45D9_F3B)).wrapping_add(salt);

        let angle = hash_unit(p_seed, 3) * std::f64::consts::TAU;
        let spread = (6.0 + hash_unit(p_seed, 4) * 18.0) * scale;
        let curl = sin_f64(u * 4.5 + hash_unit(p_seed, 5) * std::f64::consts::TAU) * 10.0 * scale;
        let rise = u * (115.0 + hash_unit(p_seed, 6) * 55.0) * scale;

        let pos = [
            (f64::from(em.location[0]) + cos_f64(angle) * spread * u + curl) as f32,
            (f64::from(em.location[1]) + sin_f64(angle) * spread * u - curl * 0.65) as f32,
            (f64::from(em.location[2]) + rise) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(70.0, 210.0, dist);
        let far_fade = 1.0 - smoothstep_f64(2100.0, LOCAL_EMITTER_MAX_DIST, dist);
        let life_fade = smoothstep_f64(0.0, 0.20, u) * (1.0 - smoothstep_f64(0.62, 1.0, u));
        let alpha = (0.20 * life_fade * near_fade * far_fade) as f32;
        if alpha <= 0.004 {
            continue;
        }
        let half_size = ((22.0 + 36.0 * u) * pow_f64(scale, 0.65)) as f32;
        let roll = ((hash_unit(p_seed, 7) - 0.5) * std::f64::consts::TAU
            + u * (hash_unit(p_seed, 8) - 0.5) * 1.4) as f32;
        // Cool warm-tinted pale steam (sub-1.0 linear so it never triggers HDR bloom).
        let shade = (0.56 + 0.08 * (1.0 - u)) as f32;
        let color = [shade * 1.02, shade * 1.01, shade * 0.96, alpha];
        let shader_phase = (hash_unit(p_seed, 9) * 10.0 + u * 2.5) as f32;
        push_ambient_quad(
            out,
            pos,
            half_size,
            roll,
            color,
            AmbientQuadShape::SmokeWisp,
            AmbientBlend::Alpha,
            shader_phase,
            cam,
        );
    }
}

/// Emits tall dark-warm billowing smoke puffs for a `ChimneySmoke` stack (**UNVERIFIED** host approximation).
fn emit_chimney_smoke(
    em: &AmbientEmitter,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    out: &mut Vec<AmbientQuad>,
) {
    const PUFFS: usize = 7;
    let count = PUFFS.min(max_quads);
    let scale = f64::from(em.scale);
    let period = 6.2 + hash_unit(em.seed, 11) * 1.8;
    let t_base = f64::from(elapsed) / period;

    for i in 0..count {
        let salt = (i as u32).wrapping_mul(23);
        let phase_off = (i as f64 / PUFFS as f64) + hash_unit(em.seed, salt + 12) * 0.12;
        let cycle = t_base + phase_off;
        let u = cycle.rem_euclid(1.0);
        let epoch = cycle.floor() as i64 as u32;
        let p_seed = em.seed.wrapping_add(epoch.wrapping_mul(0x27D4_EB2D)).wrapping_add(salt);

        // Gentle prevailing Sanctuary crosswind drift (+X/+Y) as smoke rises.
        let wind_x = (95.0 + hash_unit(p_seed, 13) * 45.0) * u * u;
        let wind_y = (42.0 + (hash_unit(p_seed, 14) - 0.5) * 40.0) * u * u;
        let rise = (290.0 + hash_unit(p_seed, 15) * 90.0) * u * sqrt_f64(scale);

        let pos = [
            (f64::from(em.location[0]) + wind_x) as f32,
            (f64::from(em.location[1]) + wind_y) as f32,
            (f64::from(em.location[2]) + rise) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(100.0, 260.0, dist);
        let far_fade = 1.0 - smoothstep_f64(4800.0, SKYLINE_EMITTER_MAX_DIST, dist);
        let life_fade = smoothstep_f64(0.0, 0.16, u) * (1.0 - smoothstep_f64(0.58, 1.0, u));
        let alpha = (0.26 * life_fade * near_fade * far_fade) as f32;
        if alpha <= 0.004 {
            continue;
        }
        let half_size = ((42.0 + 92.0 * u) * pow_f64(scale, 0.55)) as f32;
        let roll = ((hash_unit(p_seed, 16) - 0.5) * std::f64::consts::TAU
            + u * (hash_unit(p_seed, 17) - 0.5) * 1.1) as f32;
        // Dusty industrial charcoal smoke warming slightly as it thins into sky light.
        let base = (0.18 + 0.12 * u) as f32;
        let color = [base * 1.05, base * 0.98, base * 0.90, alpha];
        let shader_phase = (hash_unit(p_seed, 18) * 12.0 + u * 2.0) as f32;
        push_ambient_quad(
            out,
            pos,
            half_size,
            roll,
            color,
            AmbientQuadShape::SmokeWisp,
            AmbientBlend::Alpha,
            shader_phase,
            cam,
        );
    }
}

/// Emits intermittent HDR electrical spark showers for an `ElectricSpark` emitter (**UNVERIFIED** host approximation).
fn emit_electric_sparks(
    em: &AmbientEmitter,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    out: &mut Vec<AmbientQuad>,
) {
    // Periodic burst window (active ~0.55 s out of every ~2.4 s) so wires crackle authentically instead of spraying nonstop.
    let burst_period = 2.1 + hash_unit(em.seed, 21) * 1.1;
    let burst_cycle = f64::from(elapsed) / burst_period + hash_unit(em.seed, 22);
    let burst_u = burst_cycle.rem_euclid(1.0);
    if burst_u > 0.34 {
        return;
    }
    let burst_t = burst_u * burst_period;
    let burst_gen = burst_cycle.floor() as i64 as u32;
    let is_electric_cyan = em.template.to_ascii_lowercase().contains("electricfence")
        || em.template.to_ascii_lowercase().contains("beacon");

    const SPARKS: usize = 5;
    let count = SPARKS.min(max_quads);
    let gravity = 380.0_f64;

    for i in 0..count {
        let p_seed = em
            .seed
            .wrapping_add(burst_gen.wrapping_mul(0x9E37_79B9))
            .wrapping_add((i as u32).wrapping_mul(31));
        let delay = hash_unit(p_seed, 23) * 0.12;
        let life = 0.24 + hash_unit(p_seed, 24) * 0.28;
        let age = burst_t - delay;
        if age <= 0.0 || age >= life {
            continue;
        }
        let u = age / life;
        let az = hash_unit(p_seed, 25) * std::f64::consts::TAU;
        let horiz = 35.0 + hash_unit(p_seed, 26) * 85.0;
        let vz0 = 20.0 + hash_unit(p_seed, 27) * 95.0;

        let pos = [
            (f64::from(em.location[0]) + cos_f64(az) * horiz * age) as f32,
            (f64::from(em.location[1]) + sin_f64(az) * horiz * age) as f32,
            (f64::from(em.location[2]) + vz0 * age - 0.5 * gravity * age * age) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let far_fade = 1.0 - smoothstep_f64(1800.0, LOCAL_EMITTER_MAX_DIST, dist);
        let alpha = ((1.0 - u) * (1.0 - u * 0.35) * far_fade) as f32;
        if alpha <= 0.01 {
            continue;
        }
        let half_size = ((2.2 + hash_unit(p_seed, 28) * 1.8) * (1.0 - 0.45 * u)) as f32;
        // HDR intensity (> 1.0) so bright electrical sparks naturally catch HDR bloom.
        let color = if is_electric_cyan {
            [0.85, 2.25, 3.40, alpha]
        } else {
            [3.20, 1.95, 0.65, alpha]
        };
        push_ambient_quad(
            out,
            pos,
            half_size,
            0.0,
            color,
            AmbientQuadShape::Spark,
            AmbientBlend::Additive,
            u as f32,
            cam,
        );
    }
}

/// Emits soft rising HDR cyan-blue projector/shield wisps for a `HologramBeam` emitter (**UNVERIFIED** host approximation).
fn emit_hologram_beam(
    em: &AmbientEmitter,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    out: &mut Vec<AmbientQuad>,
) {
    const WISPS: usize = 6;
    let count = WISPS.min(max_quads);
    let scale = f64::from(em.scale);
    let period = 3.2;
    let t_base = f64::from(elapsed) / period;

    for i in 0..count {
        let salt = (i as u32).wrapping_mul(37);
        let phase_off = i as f64 / WISPS as f64;
        let cycle = t_base + phase_off;
        let u = cycle.rem_euclid(1.0);
        let p_seed = em.seed.wrapping_add(salt);

        let orbit_ang = u * std::f64::consts::TAU * 0.75 + hash_unit(p_seed, 31) * std::f64::consts::TAU;
        let radius = (10.0 + 26.0 * (1.0 - u * 0.4)) * scale;
        let rise = (u - 0.15) * 160.0 * scale;

        let pos = [
            (f64::from(em.location[0]) + cos_f64(orbit_ang) * radius) as f32,
            (f64::from(em.location[1]) + sin_f64(orbit_ang) * radius) as f32,
            (f64::from(em.location[2]) + rise) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(60.0, 180.0, dist);
        let far_fade = 1.0 - smoothstep_f64(4800.0, SKYLINE_EMITTER_MAX_DIST, dist);
        let life_fade = smoothstep_f64(0.0, 0.22, u) * (1.0 - smoothstep_f64(0.70, 1.0, u));
        let alpha = (0.42 * life_fade * near_fade * far_fade) as f32;
        if alpha <= 0.005 {
            continue;
        }
        let half_size = ((18.0 + 14.0 * u) * pow_f64(scale, 0.6)) as f32;
        // Soft HDR cyan-teal projector glow that gently catches bloom.
        let color = [0.45, 1.55, 2.35, alpha];
        push_ambient_quad(
            out,
            pos,
            half_size,
            0.0,
            color,
            AmbientQuadShape::HoloWisp,
            AmbientBlend::Additive,
            (f64::from(elapsed) * 1.4 + phase_off * 6.0) as f32,
            cam,
        );
    }
}

/// Emits gentle sunlit dust trickles/drifts for a placed `AmbientDust` emitter (**UNVERIFIED** host approximation).
fn emit_ambient_dust_emitter(
    em: &AmbientEmitter,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    out: &mut Vec<AmbientQuad>,
) {
    const MOTES: usize = 4;
    let count = MOTES.min(max_quads);
    let scale = f64::from(em.scale);
    let falling = em.template.to_ascii_lowercase().contains("falling");
    let period = 4.8 + hash_unit(em.seed, 41) * 1.4;
    let t_base = f64::from(elapsed) / period;

    for i in 0..count {
        let salt = (i as u32).wrapping_mul(43);
        let phase_off = (i as f64 / MOTES as f64) + hash_unit(em.seed, salt + 42) * 0.15;
        let cycle = t_base + phase_off;
        let u = cycle.rem_euclid(1.0);
        let epoch = cycle.floor() as i64 as u32;
        let p_seed = em.seed.wrapping_add(epoch.wrapping_mul(0x1656_67B1)).wrapping_add(salt);

        let ang = hash_unit(p_seed, 43) * std::f64::consts::TAU;
        let rad = (12.0 + hash_unit(p_seed, 44) * 55.0) * scale;
        let sway = sin_f64(u * 5.0 + hash_unit(p_seed, 45) * std::f64::consts::TAU) * 14.0;
        let dz = if falling {
            -u * 135.0 * scale
        } else {
            (u - 0.5) * 70.0 * scale
        };

        let pos = [
            (f64::from(em.location[0]) + cos_f64(ang) * rad + sway) as f32,
            (f64::from(em.location[1]) + sin_f64(ang) * rad - sway * 0.5) as f32,
            (f64::from(em.location[2]) + dz) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(90.0, 220.0, dist);
        let far_fade = 1.0 - smoothstep_f64(1900.0, LOCAL_EMITTER_MAX_DIST, dist);
        let life_fade = smoothstep_f64(0.0, 0.22, u) * (1.0 - smoothstep_f64(0.72, 1.0, u));
        let alpha = (0.34 * life_fade * near_fade * far_fade) as f32;
        if alpha <= 0.005 {
            continue;
        }
        let half_size = ((2.4 + hash_unit(p_seed, 46) * 2.2) * pow_f64(scale, 0.4)) as f32;
        let color = [1.30, 1.02, 0.64, alpha];
        push_ambient_quad(
            out,
            pos,
            half_size,
            0.0,
            color,
            AmbientQuadShape::DustMote,
            AmbientBlend::Additive,
            (hash_unit(p_seed, 47) * 6.28 + f64::from(elapsed) * 1.2) as f32,
            cam,
        );
    }
}

/// Emits a strictly bounded camera-local field of [`AMBIENT_DUST_MOTE_COUNT`] warm sunlit Pandora dust motes
/// wrapped toroidally in world space so moving through Sanctuary exhibits natural 3D parallax while fading
/// smoothly inside `150..260 uu` and beyond `720..900 uu` (**UNVERIFIED** host approximation).
fn emit_sunlit_dust_motes(cam: [f64; 3], elapsed: f32, out: &mut Vec<AmbientQuad>) {
    let t = f64::from(elapsed);
    let wrap_around = |coord: f64, center: f64, span: f64| -> f64 {
        let half = span * 0.5;
        let rel = (coord - center + half).rem_euclid(span) - half;
        center + rel
    };

    for i in 0..AMBIENT_DUST_MOTE_COUNT {
        let seed = 0x5A4C_7001_u32.wrapping_add((i as u32).wrapping_mul(0x9E37_79B9));
        let base_x = hash_unit(seed, 1) * DUST_BOX_XY;
        let base_y = hash_unit(seed, 2) * DUST_BOX_XY;
        let base_z = hash_unit(seed, 3) * DUST_BOX_Z;

        // Gentle sunlit thermal drift in world space.
        let drift_x = t * (8.0 + hash_unit(seed, 4) * 10.0)
            + sin_f64(t * (0.45 + hash_unit(seed, 5) * 0.35) + hash_unit(seed, 6) * 6.28) * 18.0;
        let drift_y = t * (3.5 + (hash_unit(seed, 7) - 0.5) * 9.0)
            + cos_f64(t * (0.40 + hash_unit(seed, 8) * 0.35) + hash_unit(seed, 9) * 6.28) * 16.0;
        let drift_z = t * (4.0 + hash_unit(seed, 10) * 6.0)
            + sin_f64(t * 0.55 + hash_unit(seed, 11) * 6.28) * 12.0;

        let wx = wrap_around(base_x + drift_x, cam[0], DUST_BOX_XY);
        let wy = wrap_around(base_y + drift_y, cam[1], DUST_BOX_XY);
        let wz = wrap_around(base_z + drift_z, cam[2], DUST_BOX_Z);

        let pos = [wx as f32, wy as f32, wz as f32];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        if dist <= f64::from(DUST_MOTE_MIN_DIST) || dist >= f64::from(DUST_MOTE_MAX_DIST) {
            continue;
        }
        let near_fade = smoothstep_f64(
            f64::from(DUST_MOTE_MIN_DIST),
            f64::from(DUST_MOTE_FADE_IN_DIST),
            dist,
        );
        let far_fade = 1.0
            - smoothstep_f64(
                f64::from(DUST_MOTE_FADE_OUT_DIST),
                f64::from(DUST_MOTE_MAX_DIST),
                dist,
            );
        let twinkle = 0.62 + 0.38 * sin_f64(t * (1.2 + hash_unit(seed, 12) * 1.6) + hash_unit(seed, 13) * 6.28);
        let alpha = (0.32 * near_fade * far_fade * twinkle) as f32;
        if alpha <= 0.005 {
            continue;
        }
        let half_size = (1.35 + hash_unit(seed, 14) * 1.45) as f32;
        // Warm Pandora sunlight gold; slightly > 1.0 so sparkling motes catch soft HDR bloom.
        let warmth = hash_unit(seed, 15) as f32;
        let color = [
            1.38 + 0.25 * warmth,
            1.06 + 0.16 * warmth,
            0.62 + 0.14 * (1.0 - warmth),
            alpha,
        ];
        push_ambient_quad(
            out,
            pos,
            half_size,
            0.0,
            color,
            AmbientQuadShape::DustMote,
            AmbientBlend::Additive,
            (t * 0.9 + hash_unit(seed, 16) * 6.28) as f32,
            cam,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use ow_assets::scene::{Scene, SceneAssets};
    use ow_core::{DetMap, PackageName, ParityMode};
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;

    fn synthetic_emitter(name: &str, template: &str, loc: [f32; 3], kind: AmbientEmitterKind) -> AmbientEmitter {
        AmbientEmitter {
            level: "TestLevel".into(),
            path: format!("TheWorld.PersistentLevel.{name}"),
            template: template.into(),
            kind,
            location: loc,
            rotation: Rotator::default(),
            scale: 1.0,
            seed: fnv1a_32(&[b"TestLevel", name.as_bytes(), template.as_bytes()]),
        }
    }

    #[test]
    fn classifies_real_sanctuary_emitter_templates_and_rejects_explosions_and_gore() {
        assert_eq!(
            classify_emitter_template("FX_ENV_Smoke.Particles.Sanctuary.Part_SewerSteam"),
            Some(AmbientEmitterKind::SteamVent)
        );
        assert_eq!(
            classify_emitter_template("FX_MysteryMeat.Particles.Props.Part_HeaterSteam"),
            Some(AmbientEmitterKind::SteamVent)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Smoke.Particles.Part_VentSteam_Large"),
            Some(AmbientEmitterKind::SteamVent)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Smoke.Particles.Part_SmokeStack"),
            Some(AmbientEmitterKind::ChimneySmoke)
        );
        assert_eq!(
            classify_emitter_template("fx_env_sparks.Particles.Part_SparkShowerGenericLoop"),
            Some(AmbientEmitterKind::ElectricSpark)
        );
        assert_eq!(
            classify_emitter_template("fx_env_sparks.Particles.Part_ElectricFence_Fizzle"),
            Some(AmbientEmitterKind::ElectricSpark)
        );
        assert_eq!(
            classify_emitter_template("fx_io_transmitterbeacon.Particles.Part_BeaconSparks"),
            Some(AmbientEmitterKind::ElectricSpark)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Sanctuary.Particles.Part_DomeTop"),
            Some(AmbientEmitterKind::HologramBeam)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Sanctuary.Particles.Part_Sanctuary_PylonBeams"),
            Some(AmbientEmitterKind::HologramBeam)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Dust.Particles.Part_AmbientDust"),
            Some(AmbientEmitterKind::AmbientDust)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Dust.Materials.Part_DustFallingTrickle"),
            Some(AmbientEmitterKind::AmbientDust)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_InteractiveObjects.Particles.Part_CarCrusherDust"),
            Some(AmbientEmitterKind::AmbientDust)
        );

        // One-shot explosions, gore, impacts, and liftoff templates must NOT be classified as ambient.
        assert_eq!(
            classify_emitter_template("FX_ENV_InteractiveObjects.Particles.Explosions.Props.Explosion_StraightUp_Part"),
            None
        );
        assert_eq!(
            classify_emitter_template("FX_GOR_Particles.Particles.Blood.Part_Gib_Explosion"),
            None
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Dust.Particles.Dynamic.Part_Impact_Large"),
            None
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Sanctuary.Particles.Part_Sanctuary_Liftoff_Debris"),
            None
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Water.Particles.Part_WaterDripFlow"),
            None
        );
    }

    #[test]
    fn ambient_state_steps_deterministically_enforces_bounds_and_rejects_non_finite() {
        let emitters = vec![
            synthetic_emitter("Emitter_Steam", "Part_SewerSteam", [300.0, 0.0, 0.0], AmbientEmitterKind::SteamVent),
            synthetic_emitter("Emitter_Smoke", "Part_SmokeStack", [450.0, 80.0, 20.0], AmbientEmitterKind::ChimneySmoke),
            synthetic_emitter("Emitter_Spark", "Part_SparkShowerGenericLoop", [240.0, -40.0, 20.0], AmbientEmitterKind::ElectricSpark),
            synthetic_emitter("Emitter_Holo", "Part_DomeTop", [320.0, 40.0, 50.0], AmbientEmitterKind::HologramBeam),
            synthetic_emitter("Emitter_Dust", "Part_AmbientDust", [260.0, 10.0, 15.0], AmbientEmitterKind::AmbientDust),
        ];

        let mut a = AmbientVfxState::from_emitters(emitters.clone(), true);
        let mut b = AmbientVfxState::from_emitters(emitters, true);

        assert_eq!(a.counts().active_emitters(), 5);
        assert_eq!(
            a.summary(),
            "ambient vfx: 5 emitters (1 steam, 1 smoke, 1 sparks, 1 holo, 1 dust) + 48 dust motes"
        );

        // Non-finite or non-positive dt is ignored cleanly.
        a.step(f32::NAN);
        a.step(f32::INFINITY);
        a.step(-0.5);
        a.step(0.0);
        assert_eq!(a.elapsed(), 0.0);

        a.step(0.20);
        b.step(0.20);
        let (alpha_a, add_a) = a.collect_quads([0.0, 0.0, 60.0]);
        let (alpha_b, add_b) = b.collect_quads([0.0, 0.0, 60.0]);
        assert_eq!(alpha_a, alpha_b);
        assert_eq!(add_a, add_b);
        assert!(!alpha_a.is_empty(), "steam + smoke must emit alpha wisps");
        assert!(!add_a.is_empty(), "holo + dust motes must emit additive quads");
        assert!(alpha_a.len() + add_a.len() <= MAX_AMBIENT_QUADS);

        // Alpha quads must be sorted back-to-front by dist_sq.
        for pair in alpha_a.windows(2) {
            assert!(pair[0].dist_sq >= pair[1].dist_sq);
        }

        // Camera-local dust motes respect the 150..900 uu non-obstruction shell, and toroidal wrap spans
        // stay >= 2 * DUST_MOTE_MAX_DIST on every axis so wraps occur strictly where far_fade == 0.
        assert!(DUST_BOX_XY >= 2.0 * f64::from(DUST_MOTE_MAX_DIST));
        assert!(DUST_BOX_Z >= 2.0 * f64::from(DUST_MOTE_MAX_DIST));
        let dust_only = AmbientVfxState::empty();
        let (d_alpha, d_add) = dust_only.collect_quads([100.0, -50.0, 70.0]);
        assert!(d_alpha.is_empty());
        assert!(!d_add.is_empty() && d_add.len() <= AMBIENT_DUST_MOTE_COUNT);
        for q in &d_add {
            let d = sqrt_f64(q.dist_sq);
            assert!(
                d > f64::from(DUST_MOTE_MIN_DIST) && d < f64::from(DUST_MOTE_MAX_DIST),
                "dust mote at distance {d} escaped 150..900 uu shell"
            );
        }

        // Non-finite camera returns empty without panic.
        let (nf_alpha, nf_add) = a.collect_quads([f32::NAN, 0.0, 0.0]);
        assert!(nf_alpha.is_empty() && nf_add.is_empty());
    }

    #[test]
    fn enforces_max_emitters_and_max_ambient_quads_cap() {
        let mut many = Vec::new();
        for i in 0..150 {
            many.push(synthetic_emitter(
                &format!("Emitter_{i:03}"),
                "Part_SewerSteam",
                [250.0 + (i as f32) * 4.0, 0.0, 0.0],
                AmbientEmitterKind::SteamVent,
            ));
        }
        let mut state = AmbientVfxState::from_emitters(many, true);
        assert_eq!(state.emitters().len(), MAX_AMBIENT_EMITTERS);
        state.step(0.15);
        let (alpha, add) = state.collect_quads([0.0, 0.0, 60.0]);
        assert!(
            alpha.len() + add.len() <= MAX_AMBIENT_QUADS,
            "total ambient quads {} exceeded cap {}",
            alpha.len() + add.len(),
            MAX_AMBIENT_QUADS
        );
    }

    #[test]
    #[ignore = "reads the installed Borderlands 2 Sanctuary_P packages"]
    fn sanctuary_discovers_real_ambient_emitters_and_produces_bounded_quads() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let install = crate::find_install(Path::new(&root)).expect("BL2 install");
        let mut defs = DefStore::open(
            install.cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore");
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(install.cooked.clone());
        let map = PackageName::parse("Sanctuary_P").unwrap();
        let scene = Scene::load(&mut defs, &mut space, &assets, &map).expect("Sanctuary_P");

        let excluded = crate::movement::sanctuary::landed_excluded_levels("Sanctuary_P");
        let mut state = AmbientVfxState::from_scene_excluding(&defs, &scene, &excluded);
        let counts = state.counts();
        println!("{}", state.summary());
        println!(
            "discovered={} (excluded_levels={excluded:?}), inactive_skipped={}, hidden_skipped={}, unclassified_skipped={}",
            counts.total_discovered,
            counts.inactive_skipped,
            counts.hidden_skipped,
            counts.unclassified_skipped
        );

        let mut by_tpl: DetMap<(AmbientEmitterKind, String), usize> = DetMap::new();
        for em in state.emitters() {
            *by_tpl.entry((em.kind, em.template.clone())).or_insert(0) += 1;
        }
        for ((kind, tpl), n) in &by_tpl {
            println!("  [{kind:?}] {:2}x {tpl}", n);
        }

        // Verify real Sanctuary landed emitter counts discovered from the installed packages.
        assert!(counts.active_emitters() >= 30, "expected >= 30 active Sanctuary ambient emitters, got {}", counts.active_emitters());
        assert!(counts.steam >= 10, "expected >= 10 steam emitters in Sanctuary, got {}", counts.steam);
        assert!(counts.smoke >= 8, "expected >= 8 smoke stack emitters in Sanctuary, got {}", counts.smoke);
        assert!(counts.spark >= 8, "expected >= 8 spark emitters in Sanctuary, got {}", counts.spark);
        assert!(counts.holo >= 1, "expected >= 1 dome/hologram emitter in Sanctuary, got {}", counts.holo);
        assert!(counts.dust >= 6, "expected >= 6 dust emitters in Sanctuary, got {}", counts.dust);
        assert!(state.emitters().len() <= MAX_AMBIENT_EMITTERS);

        // Step and collect around Sanctuary's plaza player start.
        let plaza_eye = [8424.0, 632.0, 3850.0];
        state.step(0.25);
        let (alpha, add) = state.collect_quads(plaza_eye);
        println!(
            "plaza sample: {} alpha wisps, {} additive quads (total {} / {})",
            alpha.len(),
            add.len(),
            alpha.len() + add.len(),
            MAX_AMBIENT_QUADS
        );
        assert!(!alpha.is_empty(), "expected visible steam/smoke wisps near Sanctuary plaza");
        assert!(!add.is_empty(), "expected visible dust motes / sparks near Sanctuary plaza");
        assert!(alpha.len() + add.len() <= MAX_AMBIENT_QUADS);
    }
}
