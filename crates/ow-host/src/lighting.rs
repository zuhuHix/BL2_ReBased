//! Owner: lane H8-MATERIALS (extended by V4-PBR-NORMALS-LIGHTS-FOG, WF4-SANCTUARY-LIGHTS). The scene's light as its
//! packages give it: the dominant directional light (its actor's rotation, its component's colour and brightness), the
//! sky light (upper and lower colours and brightnesses), decoded point and spot lights (from
//! `StaticLightCollectionActor` and standalone placed `PointLight*` / `SpotLight*` actors across persistent and
//! streaming sublevels), a bounded runtime transient combat light pool (muzzle flashes, elemental bursts, Phaselock
//! orb glow), optional `HeightFogComponent` parameters, and a census of the lightmap and shadow-map exports the levels
//! hold.
//!
//! AI-assisted (Claude Code; extended by Antigravity / Gemini 4 Neon). Decisions:
//! `docs/decisions/2026-11/2026-11-16-58-*`, `docs/decisions/2026-12/2026-12-07-16-visual-pbr-normals-lights-fog-wiring.md`.
//!
//! **Where the reads come from.** `tools/prepare_level.py` `Scene.lighting_manifest` and
//! `Scene.static_light_collection_records`:
//! - the directional light is the level's `Engine.DominantDirectionalLight` actor (read at the placed-actor prefix
//!   through the definition store) and its `DominantDirectionalLightComponent`, whose tags do not start at a
//!   component's 8 bytes: serialized light data comes first. The tool finds them with `anchored_properties`: every
//!   position of the `LightmassSettings` name in the export's bytes (`property_name_offsets`) is tried as a tag
//!   stream start, and exactly one must parse with `LightmassSettings` first, hold `Brightness` and `LightColor`, and
//!   end at the export's end. [`anchored_tags`] is that rule; no other offset is searched;
//! - the sky light is the `SkyLightComponent` of the level's sky light actor, read at 8 through the store, its class
//!   defaults applied (the tool notes `Brightness` is not serialized on Sanctuary's: the default applies here);
//! - dynamic point and spot lights come from `Engine.StaticLightCollectionActor` (`LightComponents` object array at
//!   prefix 4, each component loaded at prefix 8 through the store so CDO defaults apply, transform from
//!   `CachedParentToWorld` or the 64-byte collection tail matrix) and standalone `Engine.PointLightComponent` /
//!   `Engine.SpotLightComponent` actors under `TheWorld.PersistentLevel.`;
//! - height fog comes from `Engine.HeightFogComponent` or `Engine.ExponentialHeightFogComponent` under
//!   `TheWorld.PersistentLevel.` (prefix 8).
//!
//! A light's direction is its actor's forward axis ([`crate::frame::rotator_forward`]): UE3 lights shine along it, so
//! the direction toward the light is its negative. `FColor` bytes become linear colour as UE3's `FLinearColor` does it,
//! each byte over 255 to the power 2.2 (public UE3 behaviour, UNVERIFIED for BL2).
//!
//! **Lightmaps** are counted here ([`LightmapCensus`]); since lane H9 [`crate::lightmap`] reads them and
//! `ow_assets::texture::read_lighting_texture` decodes their textures ([`LightmapCensus::decodable`] says what it
//! answered for the first one).
//!
//! Status: UNVERIFIED as the game's lighting: the values are the packages', how BL2 combines them with its lightmaps,
//! attenuation curves, height fog, and post process is not read.

use ow_core::{DetMap, DetSet};
use ow_core::fmt::fmt_f;
use ow_core::num::sqrt_f64;
use ow_core::units::Rotator;
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::ObjRef;
use ow_object::prefix::PropertyPrefix;
use ow_object::value::Value;
use ow_package::PackageId;
use ow_package::package::Package;
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, NoArrayTypes, PropEntry, PropValue};

use crate::frame::{self, Vec3};
use crate::scene::{self, Scene, read, read_bool, read_float, read_rotator, struct_field};

/// The tag the directional light component's stream starts with (`prepare_level.py`).
pub const DIRECTIONAL_ANCHOR: &str = "LightmassSettings";
/// Maximum active dynamic point/spot lights uploaded to the GPU shader (matching `prepare_level.py`
/// `SANCTUARY_LIGHT_SELECTION.max_imported`; UNVERIFIED host performance cap).
pub const MAX_DYNAMIC_LIGHTS: usize = 128;
/// Default active dynamic light cap for integrated/software/virtual GPUs (**UNVERIFIED** host performance
/// budget; `<= MAX_DYNAMIC_LIGHTS`).
pub const INTEGRATED_GPU_MAX_DYNAMIC_LIGHTS: usize = 24;
/// Default active dynamic light cap for discrete GPUs (**UNVERIFIED** host performance budget;
/// `<= MAX_DYNAMIC_LIGHTS`).
pub const DISCRETE_GPU_MAX_DYNAMIC_LIGHTS: usize = 64;
/// Default maximum world distance (uu) from the camera eye to the nearest point of a dynamic light's
/// influence sphere before it is culled (**UNVERIFIED** host performance budget).
pub const DEFAULT_DYNAMIC_LIGHT_CULL_DISTANCE_UU: f32 = 4_500.0;
/// Spatial selection policy constants ported from `tools/prepare_level.py` `SANCTUARY_LIGHT_SELECTION`
/// (UNVERIFIED host performance cap).
pub const LIGHT_MIN_RADIUS: f32 = 128.0;
pub const LIGHT_MIN_BRIGHTNESS: f32 = 0.1;
pub const LIGHT_CELL_SIZE: f64 = 1500.0;
pub const LIGHT_MAX_PER_CELL: usize = 2;
/// Bytes per component in a `StaticLightCollectionActor` untagged tail (`FMatrix` = 16 `f32`s).
const LIGHT_COLLECTION_TAIL_ENTRY: usize = 64;
/// Default UE3 `PointLightComponent.FalloffExponent` (public UE3 default; **UNVERIFIED** for BL2).
pub const DEFAULT_FALLOFF_EXPONENT: f32 = 2.0;
/// Safe shader bounds for `FalloffExponent` (**UNVERIFIED** host shading clamp).
pub const MIN_FALLOFF_EXPONENT: f32 = 0.25;
pub const MAX_FALLOFF_EXPONENT: f32 = 16.0;
/// Default UE3 `PointLightComponent.Radius` fallback when undeclared on a component class (**UNVERIFIED**).
pub const DEFAULT_POINT_LIGHT_RADIUS: f32 = 1024.0;
/// Default UE3 `SpotLightComponent.OuterConeAngle` fallback when undeclared on a component class (**UNVERIFIED**).
pub const DEFAULT_SPOT_OUTER_CONE_DEG: f32 = 44.0;
/// Maximum simultaneous height-fog layers collected per scene (matching UE3's 4 height-fog layer cap;
/// **UNVERIFIED** for BL2 multi-layer compositing order).
pub const MAX_HEIGHT_FOG_LAYERS: usize = 4;
/// Maximum simultaneous transient combat lights tracked by [`TransientLightPool`] (**UNVERIFIED** host stand-in).
pub const MAX_TRANSIENT_LIGHTS: usize = 16;
/// Default muzzle flash peak intensity (**UNVERIFIED** host stand-in).
pub const DEFAULT_MUZZLE_FLASH_INTENSITY: f32 = 4.0;
/// Default muzzle flash distance falloff exponent (**UNVERIFIED** host stand-in).
pub const DEFAULT_MUZZLE_FLASH_FALLOFF: f32 = 1.8;
/// Vivid Siren magenta/cyan `PhaselockLight` parameters (radius `500.0`, brightness `4.0` from class default
/// `PhaselockLight` component in `docs/verification/NATIVE_PHASELOCK_PRESENTATION.md:154`; colour/falloff
/// and live brightness scaling remain **UNVERIFIED**).
pub const PHASELOCK_ORB_COLOR: [f32; 3] = [0.92, 0.28, 1.0];
pub const PHASELOCK_ORB_BRIGHTNESS: f32 = 4.0;
pub const PHASELOCK_ORB_RADIUS: f32 = 500.0;
pub const PHASELOCK_ORB_FALLOFF: f32 = 1.6;
/// `PhaselockLight` lift ramp-in duration (`LiftDuration = 0.7 s`, `docs/verification/NATIVE_PHASELOCK_PRESENTATION.md:65,155`).
pub const PHASELOCK_LIGHT_LIFT_DURATION_S: f32 = 0.7;
/// `PhaselockLight` outro fade-out duration (`LockFadeOutTime = 1.1 s`, `docs/verification/NATIVE_PHASELOCK_PRESENTATION.md:75-76,156`).
pub const PHASELOCK_LIGHT_OUTRO_DURATION_S: f32 = 1.1;
/// UE3 `Default__LightShaftComponent.OcclusionDepthRange` (uu; confirmed cooked `Engine.upk`).
pub const DEFAULT_LIGHT_SHAFT_OCCLUSION_DEPTH_RANGE: f32 = 20_000.0;
/// UE3 `Default__LightShaftComponent.BloomScale` (confirmed cooked `Engine.upk`).
pub const DEFAULT_LIGHT_SHAFT_BLOOM_SCALE: f32 = 2.0;
/// UE3 `Default__LightShaftComponent.RadialBlurPercent` (confirmed cooked `Engine.upk`).
pub const DEFAULT_LIGHT_SHAFT_RADIAL_BLUR_PERCENT: f32 = 100.0;
/// UE3 `Default__LightShaftComponent.OcclusionMaskDarkness` (confirmed cooked `Engine.upk`).
pub const DEFAULT_LIGHT_SHAFT_OCCLUSION_MASK_DARKNESS: f32 = 0.3;
/// Upper safety clamp for `LightShaftSettings::occlusion_depth_range` (uu; **UNVERIFIED** host clamp).
pub const MAX_LIGHT_SHAFT_OCCLUSION_DEPTH_RANGE: f32 = 1_000_000.0;
/// Upper safety clamp for `LightShaftSettings::bloom_scale` (`>= 5.0` so cooked
/// `SouthernShelf_Light.upk` `DominantDirectionalLightComponent_0.BloomScale = 5.0` is preserved
/// unclipped; **UNVERIFIED** host clamp).
pub const MAX_LIGHT_SHAFT_BLOOM_SCALE: f32 = 8.0;
/// Default `Bloom_ScreenBlendThreshold` multiplier (`10.0`, matching live `ORACLE-LIVE-3`
/// `Glacial_P` / `Sanctuary_P` recorded in `docs/verification/RENDERDOC_GLACIAL_GROUND_TRUTH.md`
/// §4.1; overridden per cooked `PostProcessVolume` when serialized).
pub const DEFAULT_BLOOM_SCREEN_BLEND_THRESHOLD: f32 = 10.0;

/// Lifecycle phase of Maya's `PhaselockLight` brightness ramp (`docs/verification/NATIVE_PHASELOCK_PRESENTATION.md:154-156`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhaselockLightPhase {
    /// Target rising during the `0.7 s` lift (`elapsed / 0.7`).
    Lift,
    /// Target held in Phaselock (`1.0`).
    Lock,
    /// Target fading out during the `1.1 s` outro (`1.0 - elapsed / 1.1`).
    Outro,
}

/// Computes `PhaselockLight`'s normalized brightness multiplier in `[0.0, 1.0]` for `(phase, elapsed)`
/// (`docs/verification/NATIVE_PHASELOCK_PRESENTATION.md:65,75-76,154-156`; script-read, **UNVERIFIED** live):
/// - `Lift`: `(elapsed / 0.7).clamp(0.0, 1.0)`
/// - `Lock`: `1.0`
/// - `Outro`: `(1.0 - elapsed / 1.1).clamp(0.0, 1.0)`
///
/// Non-finite `elapsed` safely returns `0.0`.
pub fn phaselock_light_intensity_factor(phase: PhaselockLightPhase, elapsed: f32) -> f32 {
    if !elapsed.is_finite() {
        return 0.0;
    }
    match phase {
        PhaselockLightPhase::Lift => (elapsed / PHASELOCK_LIGHT_LIFT_DURATION_S).clamp(0.0, 1.0),
        PhaselockLightPhase::Lock => 1.0,
        PhaselockLightPhase::Outro => (1.0 - elapsed / PHASELOCK_LIGHT_OUTRO_DURATION_S).clamp(0.0, 1.0),
    }
}

/// Zero-allocation `ArrayTyper` for `StaticLightCollectionActor.LightComponents`.
struct LightCollectionTyper;

impl ArrayTyper for LightCollectionTyper {
    fn element(&self, _scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        if property == "LightComponents" {
            Some(ElementType::Object)
        } else {
            None
        }
    }
}

/// Scoped `ArrayTyper` for `BrushComponent.BrushAggGeom` (`KAggregateGeom` convex/box hull bounds).
struct BrushBoundsArrayTyper;

impl ArrayTyper for BrushBoundsArrayTyper {
    fn element(&self, _scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        match property {
            "ConvexElems" => Some(ElementType::Struct("KConvexElem".to_string())),
            "BoxElems" => Some(ElementType::Struct("KBoxElem".to_string())),
            "VertexData" | "EdgeDirections" | "FaceNormalDirections" => {
                Some(ElementType::Struct("Vector".to_string()))
            }
            "FaceTriData" => Some(ElementType::Int),
            "FacePlaneData" => Some(ElementType::Struct("Plane".to_string())),
            _ => None,
        }
    }
}

/// Whether a decoded dynamic light is omnidirectional (`Point`) or directional-cone (`Spot`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DynamicLightKind {
    Point,
    Spot,
}

/// A decoded point or spot light from a scene's `StaticLightCollectionActor` or placed light actor
/// (UNVERIFIED host lighting approximation).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct DynamicLight {
    pub path: String,
    pub level: String,
    pub kind: DynamicLightKind,
    /// World position in UE3 uu.
    pub position: [f32; 3],
    /// Unit shine direction in world space (used for [`DynamicLightKind::Spot`]).
    pub direction: [f32; 3],
    /// Linear RGB colour.
    pub color: [f32; 3],
    pub brightness: f32,
    /// Attenuation radius in UE3 uu.
    pub radius: f32,
    /// Distance attenuation falloff exponent (`PointLightComponent.FalloffExponent`; **UNVERIFIED**).
    pub falloff_exponent: f32,
    /// Inner spot cone half-angle in degrees (`0.0..=outer_cone_deg`).
    pub inner_cone_deg: f32,
    /// Outer spot cone half-angle in degrees (`(0.0, 90.0)` for spot lights).
    pub outer_cone_deg: f32,
    /// Whether this light is a baked static light (`StaticLightCollectionActor` or static
    /// `PointLight`/`SpotLight` already baked into level lightmaps) rather than a true runtime
    /// movable, toggleable, or transient light (**UNVERIFIED**).
    pub is_static_baked: bool,
}

impl DynamicLight {
    /// Constructs a validated point light (useful in synthetic fixtures and tests).
    pub fn point(path: impl Into<String>, position: [f32; 3], color: [f32; 3], brightness: f32, radius: f32) -> Self {
        Self {
            path: path.into(),
            level: String::new(),
            kind: DynamicLightKind::Point,
            position,
            direction: [0.0, 0.0, -1.0],
            color,
            brightness,
            radius,
            falloff_exponent: DEFAULT_FALLOFF_EXPONENT,
            inner_cone_deg: 0.0,
            outer_cone_deg: 0.0,
            is_static_baked: false,
        }
    }

    /// Constructs a validated spot light (useful in synthetic fixtures and tests).
    #[allow(clippy::too_many_arguments)]
    pub fn spot(
        path: impl Into<String>,
        position: [f32; 3],
        direction: [f32; 3],
        color: [f32; 3],
        brightness: f32,
        radius: f32,
        inner_cone_deg: f32,
        outer_cone_deg: f32,
    ) -> Self {
        Self {
            path: path.into(),
            level: String::new(),
            kind: DynamicLightKind::Spot,
            position,
            direction,
            color,
            brightness,
            radius,
            falloff_exponent: DEFAULT_FALLOFF_EXPONENT,
            inner_cone_deg,
            outer_cone_deg,
            is_static_baked: false,
        }
    }

    /// Overrides the distance attenuation `falloff_exponent` on this light.
    pub fn with_falloff_exponent(mut self, falloff_exponent: f32) -> Self {
        self.falloff_exponent = falloff_exponent;
        self
    }

    /// Marks whether this light originates from a baked static light (`StaticLightCollectionActor`
    /// or static placed light actor) rather than a runtime movable/toggleable/transient light.
    pub fn with_static_baked(mut self, is_static_baked: bool) -> Self {
        self.is_static_baked = is_static_baked;
        self
    }

    /// Returns a finite, safely clamped falloff exponent for GPU shading (**UNVERIFIED** host clamp).
    pub fn sanitized_falloff_exponent(&self) -> f32 {
        sanitize_falloff_exponent(self.falloff_exponent)
    }

    /// Whether every numeric field is finite and within physically meaningful bounds.
    pub fn is_valid(&self) -> bool {
        if !self.position.iter().all(|v| v.is_finite())
            || !self.direction.iter().all(|v| v.is_finite())
            || !self.color.iter().all(|v| v.is_finite() && *v >= 0.0)
            || !self.brightness.is_finite()
            || self.brightness <= 0.0
            || !self.radius.is_finite()
            || self.radius <= 0.0
            || !self.falloff_exponent.is_finite()
            || self.falloff_exponent <= 0.0
        {
            return false;
        }
        if self.kind == DynamicLightKind::Spot {
            let len_sq = f64::from(self.direction[0]) * f64::from(self.direction[0])
                + f64::from(self.direction[1]) * f64::from(self.direction[1])
                + f64::from(self.direction[2]) * f64::from(self.direction[2]);
            if !len_sq.is_finite() || len_sq <= 1e-10 {
                return false;
            }
            if !self.outer_cone_deg.is_finite()
                || !self.inner_cone_deg.is_finite()
                || self.outer_cone_deg <= 0.0
                || self.outer_cone_deg >= 90.0
                || self.inner_cone_deg < 0.0
                || self.inner_cone_deg > self.outer_cone_deg
            {
                return false;
            }
        }
        true
    }

    /// Returns a sanitized copy with normalized spot direction and clamped falloff/cone bounds, or `None` if
    /// required spatial/radiance fields (`position`, `color`, `brightness`, `radius`, or spot `direction`/`outer`)
    /// are non-finite or non-positive.
    pub fn sanitized(&self) -> Option<Self> {
        if !self.position.iter().all(|v| v.is_finite())
            || !self.color.iter().all(|v| v.is_finite() && *v >= 0.0)
            || !self.brightness.is_finite()
            || self.brightness <= 0.0
            || !self.radius.is_finite()
            || self.radius <= 0.0
        {
            return None;
        }
        let falloff_exponent = sanitize_falloff_exponent(self.falloff_exponent);
        let (direction, inner_cone_deg, outer_cone_deg) = if self.kind == DynamicLightKind::Spot {
            let dir = normalize_vec3(self.direction)?;
            let (inner, outer) = sanitize_spot_cones(self.inner_cone_deg, self.outer_cone_deg)?;
            (dir, inner, outer)
        } else {
            ([0.0, 0.0, -1.0], 0.0, 0.0)
        };
        Some(Self {
            path: self.path.clone(),
            level: self.level.clone(),
            kind: self.kind,
            position: self.position,
            direction,
            color: self.color,
            brightness: self.brightness,
            radius: self.radius,
            falloff_exponent,
            inner_cone_deg,
            outer_cone_deg,
            is_static_baked: self.is_static_baked,
        })
    }

    /// Selection priority score (`brightness * radius`, matching `prepare_level.py`; `0.0` on
    /// non-finite or non-positive values).
    pub fn score(&self) -> f64 {
        let s = f64::from(self.brightness) * f64::from(self.radius);
        if s.is_finite() && s > 0.0 { s } else { 0.0 }
    }
}

/// Sanitizes a `FalloffExponent` value into `[MIN_FALLOFF_EXPONENT, MAX_FALLOFF_EXPONENT]`, falling back to
/// [`DEFAULT_FALLOFF_EXPONENT`] on NaN/Inf or non-positive inputs.
fn sanitize_falloff_exponent(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 {
        v.clamp(MIN_FALLOFF_EXPONENT, MAX_FALLOFF_EXPONENT)
    } else {
        DEFAULT_FALLOFF_EXPONENT
    }
}

/// Sanitizes spot cone half-angles in degrees: requires finite `outer > 0.0`, clamps `outer <= 89.5`,
/// and clamps `inner` to `[0.0, outer]` (treating non-finite/negative `inner` as `0.0`).
fn sanitize_spot_cones(inner: f32, outer: f32) -> Option<(f32, f32)> {
    if !outer.is_finite() || outer <= 0.0 {
        return None;
    }
    let clamped_outer = outer.min(89.5);
    let clamped_inner = if inner.is_finite() && inner > 0.0 {
        inner.min(clamped_outer)
    } else {
        0.0
    };
    Some((clamped_inner, clamped_outer))
}

/// Role tag for a short-lived combat light in [`TransientLightPool`] (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransientLightKind {
    MuzzleFlash,
    ElementalBurst,
    PhaselockOrb,
}

/// A short-lived runtime combat light (muzzle flash, elemental burst, or Phaselock orb) managed by
/// [`TransientLightPool`] (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct TransientLight {
    pub id: u64,
    pub kind: TransientLightKind,
    /// World position in UE3 uu.
    pub position: [f32; 3],
    /// Linear RGB colour (finite, non-negative).
    pub color: [f32; 3],
    /// Peak brightness at spawn (`> 0.0`).
    pub peak_intensity: f32,
    /// Attenuation radius in UE3 uu (`> 0.0`).
    pub radius: f32,
    /// Distance attenuation falloff exponent.
    pub falloff_exponent: f32,
    /// Total lifetime in seconds (`> 0.0`).
    pub duration_s: f32,
    /// Remaining lifetime in seconds (`0.0..=duration_s`).
    pub remaining_s: f32,
}

impl TransientLight {
    /// Current decayed intensity (`peak_intensity * (remaining / duration)^2`, smooth quadratic ease-out;
    /// returns `0.0` once expired or on non-finite fields; **UNVERIFIED** host stand-in).
    pub fn current_intensity(&self) -> f32 {
        if !self.peak_intensity.is_finite()
            || self.peak_intensity <= 0.0
            || !self.duration_s.is_finite()
            || self.duration_s <= 0.0
            || !self.remaining_s.is_finite()
            || self.remaining_s <= 0.0
        {
            return 0.0;
        }
        let frac = (self.remaining_s / self.duration_s).clamp(0.0, 1.0);
        self.peak_intensity * frac * frac
    }

    /// Converts this transient light into a validated [`DynamicLight`] for GPU upload, or `None` if expired.
    pub fn to_dynamic_light(&self) -> Option<DynamicLight> {
        let brightness = self.current_intensity();
        if !brightness.is_finite() || brightness <= 1e-4 {
            return None;
        }
        let prefix = match self.kind {
            TransientLightKind::MuzzleFlash => "Transient.MuzzleFlash",
            TransientLightKind::ElementalBurst => "Transient.ElementalBurst",
            TransientLightKind::PhaselockOrb => "Transient.PhaselockOrb",
        };
        let light = DynamicLight::point(
            format!("{prefix}_{}", self.id),
            self.position,
            self.color,
            brightness,
            self.radius,
        )
        .with_falloff_exponent(sanitize_falloff_exponent(self.falloff_exponent));
        light.is_valid().then_some(light)
    }
}

/// Bounded runtime pool of transient combat lights (muzzle flashes, elemental bursts, and Maya's active
/// Phaselock orb Siren glow; capped at [`MAX_TRANSIENT_LIGHTS`], **UNVERIFIED** host stand-in).
#[derive(Debug, Clone)]
pub struct TransientLightPool {
    lights: Vec<TransientLight>,
    phaselock_orb: Option<[f32; 3]>,
    phaselock_orb_intensity_scale: f32,
    next_id: u64,
}

impl Default for TransientLightPool {
    fn default() -> Self {
        Self {
            lights: Vec::new(),
            phaselock_orb: None,
            phaselock_orb_intensity_scale: 1.0,
            next_id: 0,
        }
    }
}

impl TransientLightPool {
    /// Creates an empty transient combat light pool.
    pub fn new() -> Self {
        Self::default()
    }

    /// Total number of currently active transient lights (including the Phaselock orb light if set).
    pub fn len(&self) -> usize {
        self.lights.len() + usize::from(self.phaselock_orb.is_some())
    }

    /// Whether no transient lights or Phaselock orb light are active.
    pub fn is_empty(&self) -> bool {
        self.lights.is_empty() && self.phaselock_orb.is_none()
    }

    /// Clears all transient lights and the Phaselock orb light.
    pub fn clear(&mut self) {
        self.lights.clear();
        self.phaselock_orb = None;
        self.phaselock_orb_intensity_scale = 1.0;
    }

    /// Current Phaselock orb world position, if active.
    pub fn phaselock_orb_position(&self) -> Option<[f32; 3]> {
        self.phaselock_orb
    }

    /// Spawns a decaying weapon muzzle flash light at `pos`. Returns `false` if any argument is non-finite
    /// or non-positive (`radius`, `duration_s`, or all-zero/negative `color_rgb`).
    pub fn spawn_muzzle_flash(
        &mut self,
        pos: [f32; 3],
        color_rgb: [f32; 3],
        radius: f32,
        duration_s: f32,
    ) -> bool {
        self.push_transient(
            TransientLightKind::MuzzleFlash,
            pos,
            color_rgb,
            DEFAULT_MUZZLE_FLASH_INTENSITY,
            radius,
            DEFAULT_MUZZLE_FLASH_FALLOFF,
            duration_s,
        )
    }

    /// Spawns a decaying elemental burst / explosion light at `pos` with explicit `intensity`.
    /// Returns `false` if any argument is non-finite or non-positive.
    pub fn spawn_elemental_burst(
        &mut self,
        pos: [f32; 3],
        color_rgb: [f32; 3],
        radius: f32,
        intensity: f32,
        duration_s: f32,
    ) -> bool {
        self.push_transient(
            TransientLightKind::ElementalBurst,
            pos,
            color_rgb,
            intensity,
            radius,
            DEFAULT_FALLOFF_EXPONENT,
            duration_s,
        )
    }

    /// Sets or clears Maya's active Phaselock orb dynamic Siren glow (`Some(pos)` enables/moves it at full
    /// `PHASELOCK_ORB_BRIGHTNESS`; `None` or any non-finite coordinate clears it).
    pub fn set_phaselock_orb_light(&mut self, pos: Option<[f32; 3]>) {
        self.phaselock_orb = pos.filter(|p| p.iter().all(|c| c.is_finite()));
        self.phaselock_orb_intensity_scale = 1.0;
        self.enforce_capacity();
    }

    /// Sets or clears Maya's active `PhaselockLight` scaled by [`phaselock_light_intensity_factor`] for
    /// `(phase, elapsed)` (`elapsed / 0.7` lift, `1.0` lock, `1.0 - elapsed / 1.1` outro).
    pub fn set_phaselock_orb_light_with_phase(
        &mut self,
        pos: Option<[f32; 3]>,
        phase: PhaselockLightPhase,
        elapsed: f32,
    ) {
        self.phaselock_orb = pos.filter(|p| p.iter().all(|c| c.is_finite()));
        self.phaselock_orb_intensity_scale = phaselock_light_intensity_factor(phase, elapsed);
        self.enforce_capacity();
    }

    /// Advances all timed transient lights by `dt_s` seconds and prunes expired lights.
    /// Non-finite or non-positive `dt_s` is ignored safely without corrupting state.
    pub fn step(&mut self, dt_s: f32) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        for light in &mut self.lights {
            light.remaining_s = (light.remaining_s - dt_s).max(0.0);
        }
        self.lights.retain(|l| {
            l.remaining_s.is_finite() && l.remaining_s > 0.0 && l.current_intensity() > 1e-4
        });
    }

    /// Collects all currently active transient combat lights (Phaselock orb first, then decaying muzzle
    /// flashes and elemental bursts ordered deterministically), bounded by [`MAX_TRANSIENT_LIGHTS`].
    pub fn active_lights(&self) -> Vec<DynamicLight> {
        let mut out = Vec::with_capacity(self.len().min(MAX_TRANSIENT_LIGHTS));
        if let Some(pos) = self.phaselock_orb {
            let brightness = PHASELOCK_ORB_BRIGHTNESS * self.phaselock_orb_intensity_scale;
            if brightness.is_finite() && brightness > 1e-4 {
                let orb = DynamicLight::point(
                    "Transient.PhaselockOrb",
                    pos,
                    PHASELOCK_ORB_COLOR,
                    brightness,
                    PHASELOCK_ORB_RADIUS,
                )
                .with_falloff_exponent(PHASELOCK_ORB_FALLOFF);
                if orb.is_valid() {
                    out.push(orb);
                }
            }
        }
        let mut timed: Vec<&TransientLight> = self.lights.iter().collect();
        timed.sort_by(|a, b| {
            let ea = f64::from(a.current_intensity()) * f64::from(a.radius);
            let eb = f64::from(b.current_intensity()) * f64::from(b.radius);
            eb.total_cmp(&ea).then_with(|| b.id.cmp(&a.id))
        });
        for item in timed {
            if out.len() >= MAX_TRANSIENT_LIGHTS {
                break;
            }
            if let Some(dl) = item.to_dynamic_light() {
                out.push(dl);
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn push_transient(
        &mut self,
        kind: TransientLightKind,
        pos: [f32; 3],
        color_rgb: [f32; 3],
        intensity: f32,
        radius: f32,
        falloff_exponent: f32,
        duration_s: f32,
    ) -> bool {
        if !pos.iter().all(|v| v.is_finite())
            || !color_rgb.iter().all(|c| c.is_finite() && *c >= 0.0)
            || !color_rgb.iter().any(|c| *c > 0.0)
            || !intensity.is_finite()
            || intensity <= 0.0
            || !radius.is_finite()
            || radius <= 0.0
            || !duration_s.is_finite()
            || duration_s <= 0.0
        {
            return false;
        }
        self.next_id = self.next_id.wrapping_add(1);
        let id = self.next_id;
        self.lights.push(TransientLight {
            id,
            kind,
            position: pos,
            color: color_rgb,
            peak_intensity: intensity,
            radius,
            falloff_exponent: sanitize_falloff_exponent(falloff_exponent),
            duration_s,
            remaining_s: duration_s,
        });
        self.enforce_capacity();
        true
    }

    /// Keeps `lights.len() + phaselock_slot <= MAX_TRANSIENT_LIGHTS`, evicting the weakest/oldest timed light.
    fn enforce_capacity(&mut self) {
        let cap = MAX_TRANSIENT_LIGHTS.saturating_sub(usize::from(self.phaselock_orb.is_some()));
        while self.lights.len() > cap {
            let weakest = self
                .lights
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    let ea = f64::from(a.current_intensity()) * f64::from(a.radius);
                    let eb = f64::from(b.current_intensity()) * f64::from(b.radius);
                    ea.total_cmp(&eb).then_with(|| a.id.cmp(&b.id))
                })
                .map(|(idx, _)| idx);
            if let Some(idx) = weakest {
                self.lights.remove(idx);
            } else {
                break;
            }
        }
    }
}

/// Camera-relative importance score for selecting which lights matter most around `camera_pos`:
/// combines brightness, radius, and inverse-squared normalized distance so nearest & brightest lights win
/// deterministically (falls back to static `score()` if `camera_pos` has any non-finite coordinate;
/// **UNVERIFIED** host selection policy).
pub(crate) fn camera_light_importance(light: &DynamicLight, camera_pos: [f32; 3]) -> f64 {
    let base = light.score();
    if !base.is_finite() || base <= 0.0 {
        return 0.0;
    }
    if !camera_pos.iter().all(|c| c.is_finite()) {
        return base;
    }
    if !light.position.iter().all(|c| c.is_finite()) {
        return 0.0;
    }
    let dx = f64::from(light.position[0]) - f64::from(camera_pos[0]);
    let dy = f64::from(light.position[1]) - f64::from(camera_pos[1]);
    let dz = f64::from(light.position[2]) - f64::from(camera_pos[2]);
    let dist_sq = dx * dx + dy * dy + dz * dz;
    if !dist_sq.is_finite() {
        return 0.0;
    }
    let reach = f64::from(light.radius).max(1.0);
    let norm_dist_sq = dist_sq / (reach * reach);
    base / (1.0 + norm_dist_sq)
}

/// Pre-normalizes up to 6 `[a, b, c, d]` frustum planes (`a*x + b*y + c*z + d >= 0` inside).
/// Planes with any non-finite component or zero normal become `None` (conservatively skipped).
fn normalize_frustum_planes(planes: &[[f32; 4]; 6]) -> [Option<[f64; 4]>; 6] {
    let mut out = [None; 6];
    for (dst, p) in out.iter_mut().zip(planes.iter()) {
        if !p.iter().all(|v| v.is_finite()) {
            continue;
        }
        let a = f64::from(p[0]);
        let b = f64::from(p[1]);
        let c = f64::from(p[2]);
        let d = f64::from(p[3]);
        let norm_sq = a * a + b * b + c * c;
        if !norm_sq.is_finite() || norm_sq <= 0.0 {
            continue;
        }
        let norm = sqrt_f64(norm_sq);
        if norm.is_finite() && norm > 0.0 {
            let inv = 1.0 / norm;
            let scaled = [a * inv, b * inv, c * inv, d * inv];
            if scaled.iter().all(|v| v.is_finite()) {
                *dst = Some(scaled);
            }
        }
    }
    out
}

/// Returns `true` when `light`'s influence sphere `(position, radius)` intersects all finite non-zero
/// `normalized_planes` and its nearest point to `camera_pos` is within `max_distance_uu`
/// (**UNVERIFIED** host performance culling policy; non-finite planes, positions, radii, or camera
/// coordinates are treated conservatively as visible).
fn light_visible_in_frustum(
    light: &DynamicLight,
    normalized_planes: &[Option<[f64; 4]>; 6],
    max_distance_uu: f64,
    use_distance_cull: bool,
    camera_pos: [f64; 3],
) -> bool {
    if !light.position.iter().all(|c| c.is_finite())
        || !light.radius.is_finite()
        || light.radius < 0.0
    {
        return true;
    }
    let lx = f64::from(light.position[0]);
    let ly = f64::from(light.position[1]);
    let lz = f64::from(light.position[2]);
    let r = f64::from(light.radius);

    if use_distance_cull {
        let dx = lx - camera_pos[0];
        let dy = ly - camera_pos[1];
        let dz = lz - camera_pos[2];
        let dist_sq = dx * dx + dy * dy + dz * dz;
        let limit = max_distance_uu + r;
        let limit_sq = limit * limit;
        if dist_sq.is_finite() && limit_sq.is_finite() && dist_sq > limit_sq {
            return false;
        }
    }

    for plane in normalized_planes.iter().flatten() {
        let signed = plane[0] * lx + plane[1] * ly + plane[2] * lz + plane[3];
        if signed.is_finite() && signed < -r {
            return false;
        }
    }
    true
}

/// Filters `lights` into `out` (reusing `out`'s capacity), keeping each light whose influence sphere
/// `(position, radius)` intersects all 6 frustum `planes` (`a*x + b*y + c*z + d >= 0` inside) AND
/// whose distance to `camera_pos` minus `radius` is `<= max_distance_uu`.
///
/// Non-finite planes, positions, radii, camera coordinates, or negative/non-finite `max_distance_uu`
/// are treated conservatively as visible.
///
/// **Status: UNVERIFIED** host performance culling helper.
pub fn filter_lights_in_frustum_planes_into(
    lights: &[DynamicLight],
    planes: &[[f32; 4]; 6],
    max_distance_uu: f32,
    camera_pos: [f32; 3],
    out: &mut Vec<DynamicLight>,
) {
    out.clear();
    let normalized = normalize_frustum_planes(planes);
    let cam_ok = camera_pos.iter().all(|c| c.is_finite());
    let use_distance_cull = cam_ok && max_distance_uu.is_finite() && max_distance_uu >= 0.0;
    let cam64 = if cam_ok {
        [
            f64::from(camera_pos[0]),
            f64::from(camera_pos[1]),
            f64::from(camera_pos[2]),
        ]
    } else {
        [0.0; 3]
    };
    let max_dist64 = f64::from(max_distance_uu);
    for light in lights {
        if light_visible_in_frustum(light, &normalized, max_dist64, use_distance_cull, cam64) {
            out.push(light.clone());
        }
    }
}

/// Returns the subset of `lights` whose influence sphere `(position, radius)` intersects all 6 frustum
/// `planes` (`a*x + b*y + c*z + d >= 0` inside) AND whose distance to `camera_pos` minus `radius` is
/// `<= max_distance_uu` (treating non-finite planes/positions conservatively as visible).
///
/// **Status: UNVERIFIED** host performance culling helper.
pub fn filter_lights_in_frustum_planes(
    lights: &[DynamicLight],
    planes: &[[f32; 4]; 6],
    max_distance_uu: f32,
    camera_pos: [f32; 3],
) -> Vec<DynamicLight> {
    let mut out = Vec::with_capacity(lights.len());
    filter_lights_in_frustum_planes_into(lights, planes, max_distance_uu, camera_pos, &mut out);
    out
}

/// Merges static map lights and transient combat lights into a single bounded frame list (`<= max_lights`).
///
/// Valid `transient_lights` (muzzle flashes, elemental bursts, active Phaselock orb) are **guaranteed priority
/// slots first** so combat lighting is never crowded out by dense level lighting; remaining slots up to
/// `max_lights` are filled with the highest-importance (nearest & brightest to `camera_pos`) valid static
/// map lights in deterministic order (**UNVERIFIED** host selection policy).
pub fn merge_frame_dynamic_lights(
    static_lights: &[DynamicLight],
    transient_lights: &[DynamicLight],
    camera_pos: [f32; 3],
    max_lights: usize,
) -> Vec<DynamicLight> {
    if max_lights == 0 {
        return Vec::new();
    }
    let mut out: Vec<DynamicLight> = Vec::with_capacity(max_lights.min(static_lights.len() + transient_lights.len()));

    let rank_cmp = |a: &(usize, &DynamicLight, f64), b: &(usize, &DynamicLight, f64)| {
        b.2.total_cmp(&a.2)
            .then_with(|| b.1.score().total_cmp(&a.1.score()))
            .then_with(|| a.1.level.cmp(&b.1.level))
            .then_with(|| a.1.path.cmp(&b.1.path))
            .then_with(|| a.0.cmp(&b.0))
    };

    // 1. Priority slots for valid transient combat lights (sort references first to avoid cloning dropped entries).
    let mut valid_transient: Vec<(usize, &DynamicLight, f64)> = transient_lights
        .iter()
        .enumerate()
        .filter(|(_, l)| l.is_valid())
        .map(|(i, l)| (i, l, camera_light_importance(l, camera_pos)))
        .collect();
    if valid_transient.len() > max_lights {
        valid_transient.select_nth_unstable_by(max_lights, rank_cmp);
        valid_transient.truncate(max_lights);
        valid_transient.sort_unstable_by(rank_cmp);
    }
    out.extend(valid_transient.into_iter().map(|(_, l, _)| l.clone()));

    // 2. Fill remaining slots with nearest & brightest static map lights without cloning dropped candidates.
    let remaining = max_lights.saturating_sub(out.len());
    if remaining > 0 {
        let mut valid_static: Vec<(usize, &DynamicLight, f64)> = static_lights
            .iter()
            .enumerate()
            .filter(|(_, l)| l.is_valid())
            .map(|(i, l)| (i, l, camera_light_importance(l, camera_pos)))
            .collect();
        if valid_static.len() > remaining {
            valid_static.select_nth_unstable_by(remaining, rank_cmp);
            valid_static.truncate(remaining);
        }
        valid_static.sort_unstable_by(rank_cmp);
        out.extend(valid_static.into_iter().map(|(_, l, _)| l.clone()));
    }
    out
}

/// Decoded `Engine.HeightFogComponent` or `Engine.ExponentialHeightFogComponent` parameters
/// (UNVERIFIED host fog approximation).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct HeightFog {
    pub path: String,
    pub level: String,
    /// World Z reference height in UE3 uu (`HeightFogComponent.Height` or `ExponentialHeightFogComponent.FogHeight`).
    pub height: f32,
    /// Linear RGB fog light colour (`LightColor`, or `LightInscatteringColor` / `OppositeLightColor`).
    pub color: [f32; 3],
    pub brightness: f32,
    pub density: f32,
    pub start_distance: f32,
    pub extinction_distance: f32,
    /// `false` for `Engine.HeightFogComponent`, `true` for `Engine.ExponentialHeightFogComponent`.
    pub is_exponential: bool,
    /// Optional vertical falloff (`ExponentialHeightFogComponent.FogHeightFalloff`).
    pub height_falloff: Option<f32>,
    /// Optional maximum opacity (`ExponentialHeightFogComponent.FogMaxOpacity`).
    pub max_opacity: Option<f32>,
    /// `true` when this persistent-level `HeightFogComponent` had `bEnabled = false` statically in `.upk`
    /// and was included via Kismet toggle detection (confirmed live in `Borderlands2.exe` on `Glacial_P`
    /// via 2026-12-15 bl-sdk session; **UNVERIFIED** heuristic for non-Glacial maps).
    pub kismet_activated: bool,
    /// Optional anti-sun horizon fog colour (`ExponentialHeightFogComponent.OppositeLightColor`),
    /// decoded as finite non-negative linear RGB when authored.
    pub opposite_color: Option<[f32; 3]>,
    /// Optional anti-sun horizon fog brightness (`ExponentialHeightFogComponent.OppositeLightBrightness`),
    /// finite non-negative when authored.
    pub opposite_brightness: Option<f32>,
    /// Optional sun-vs-opposite fog terminator angle in degrees (`ExponentialHeightFogComponent.LightTerminatorAngle`),
    /// clamped to `[0.0, 180.0]` when authored.
    pub light_terminator_angle: Option<f32>,
}

impl Default for HeightFog {
    fn default() -> Self {
        Self {
            path: String::new(),
            level: String::new(),
            height: 0.0,
            color: [0.5, 0.6, 0.75],
            brightness: 1.0,
            density: 0.0,
            start_distance: 0.0,
            extinction_distance: 100_000.0,
            is_exponential: false,
            height_falloff: None,
            max_opacity: None,
            kismet_activated: false,
            opposite_color: None,
            opposite_brightness: None,
            light_terminator_angle: None,
        }
    }
}

impl HeightFog {
    /// Default UE3 `ExponentialHeightFogComponent.LightTerminatorAngle` (degrees) used when
    /// `light_terminator_angle` is not authored (**UNVERIFIED** against running `Borderlands2.exe`).
    pub const DEFAULT_LIGHT_TERMINATOR_ANGLE_DEG: f32 = 45.0;

    /// Returns finite non-negative linear RGB for the anti-sun horizon fog colour, scaled into the
    /// same relative brightness space as `self.color` when `opposite_brightness` is authored.
    /// Falls back seamlessly to sanitized `self.color` when `opposite_color` is `None`
    /// (**UNVERIFIED** host brightness-ratio convention).
    pub fn resolved_opposite_fog_color(&self) -> [f32; 3] {
        let sunward = sanitize_fog_rgb(self.color);
        let Some(opp_raw) = self.opposite_color else {
            return sunward;
        };
        let opp = sanitize_fog_rgb(opp_raw);
        let scale = match self.opposite_brightness {
            Some(ob) if ob.is_finite() && ob >= 0.0 => {
                if self.brightness.is_finite() && self.brightness > 1.0e-6 {
                    ob / self.brightness
                } else {
                    ob
                }
            }
            _ => 1.0,
        };
        let safe_scale = if scale.is_finite() && scale >= 0.0 {
            scale
        } else {
            1.0
        };
        [
            opp[0] * safe_scale,
            opp[1] * safe_scale,
            opp[2] * safe_scale,
        ]
    }

    /// Blends sunward `self.color` (`cos_sun_angle = +1.0`) against anti-sun
    /// [`Self::resolved_opposite_fog_color`] (`cos_sun_angle = -1.0`) around
    /// `light_terminator_angle` (falling back seamlessly to sanitized `self.color` when
    /// `opposite_color` is `None`).
    ///
    /// Transition smoothness around the terminator (`±0.25` cosine half-band with cubic
    /// smoothstep) is **UNVERIFIED** host-interpolated approximation against `Borderlands2.exe`.
    pub fn sun_vs_opposite_blend(&self, cos_sun_angle: f32) -> [f32; 3] {
        let sunward = sanitize_fog_rgb(self.color);
        if self.opposite_color.is_none() {
            return sunward;
        }
        let anti_sun = self.resolved_opposite_fog_color();
        let cos_a = if cos_sun_angle.is_nan() {
            0.0
        } else {
            cos_sun_angle.clamp(-1.0, 1.0)
        };
        let angle_deg = self
            .light_terminator_angle
            .filter(|a| a.is_finite())
            .map(|a| a.clamp(0.0, 180.0))
            .unwrap_or(Self::DEFAULT_LIGHT_TERMINATOR_ANGLE_DEG);
        let angle_rad = f64::from(angle_deg) * (std::f64::consts::PI / 180.0);
        let cos_term = (ow_core::num::cos_f64(angle_rad) as f32).clamp(-1.0, 1.0);

        const HALF_BAND: f32 = 0.25;
        let edge0 = (cos_term - HALF_BAND).max(-1.0);
        let edge1 = (cos_term + HALF_BAND).min(1.0);
        let span = (edge1 - edge0).max(1.0e-5);
        let u = ((cos_a - edge0) / span).clamp(0.0, 1.0);
        let t = u * u * (3.0 - 2.0 * u);
        let inv = 1.0 - t;
        [
            anti_sun[0] * inv + sunward[0] * t,
            anti_sun[1] * inv + sunward[1] * t,
            anti_sun[2] * inv + sunward[2] * t,
        ]
    }
}

/// Scrubs non-finite or negative linear RGB channels to `0.0`.
fn sanitize_fog_rgb(rgb: [f32; 3]) -> [f32; 3] {
    [
        if rgb[0].is_finite() && rgb[0] >= 0.0 { rgb[0] } else { 0.0 },
        if rgb[1].is_finite() && rgb[1] >= 0.0 { rgb[1] } else { 0.0 },
        if rgb[2].is_finite() && rgb[2] >= 0.0 { rgb[2] } else { 0.0 },
    ]
}

/// Decoded `WorldInfo.DefaultPostProcessSettings` or `PostProcessVolume.Settings` parameters
/// (matching `tools/prepare_level.py`; **UNVERIFIED** as exact BL2 GPU post-process parity).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PostProcessSettings {
    /// Source level and actor path (e.g. `Sanctuary_P:TheWorld.PersistentLevel.WorldInfo_0`).
    pub source: String,
    /// Whether this entry applies unbound across the level (`PostProcessVolume.bUnbound` or `WorldInfo` default).
    pub b_unbound: bool,
    /// Volume priority (`PostProcessVolume.Priority`; `0.0` for `WorldInfo.DefaultPostProcessSettings`).
    pub priority: f32,
    /// Whether bloom is enabled (`bEnableBloom`, default `true`).
    pub enable_bloom: bool,
    /// Bloom intensity scale (`Bloom_Scale`, default `1.0`).
    pub bloom_scale: f32,
    /// Bright-pass luminance threshold (`Bloom_Threshold`, default `1.0`).
    pub bloom_threshold: f32,
    /// Linear RGB bloom tint (`Bloom_Tint`, default `[1.0, 1.0, 1.0]`).
    pub bloom_tint: [f32; 3],
    /// Luminance-attenuated bloom screen-blend threshold (`Bloom_ScreenBlendThreshold`, default `10.0`
    /// per `docs/verification/RENDERDOC_GLACIAL_GROUND_TRUTH.md` §4.1).
    pub bloom_screen_blend_threshold: f32,
    /// Whether world distance-based depth-of-field is enabled (`bEnableDOF`, default `false`).
    pub enable_dof: bool,
    /// World depth-of-field focus distance in UE3 uu (`DOF_FocusDistance`, default `0.0`).
    pub dof_focus_distance: f32,
    /// World depth-of-field sharp focus inner radius in UE3 uu (`DOF_FocusInnerRadius`, default `2000.0`).
    pub dof_focus_inner_radius: f32,
    /// World depth-of-field blur falloff exponent (`DOF_FalloffExponent`, default `4.0`).
    pub dof_falloff_exponent: f32,
    /// Maximum near-field depth-of-field blur amount in `[0.0, 1.0]` (`DOF_MaxNearBlurAmount`, default `0.0`).
    pub dof_max_near_blur_amount: f32,
    /// Maximum far-field depth-of-field blur amount in `[0.0, 1.0]` (`DOF_MaxFarBlurAmount`, default `0.0`).
    pub dof_max_far_blur_amount: f32,
    /// Depth-of-field blur kernel size (`DOF_BlurKernelSize` / `DOF_BlurBloomKernelSize`, default `16.0`).
    pub dof_blur_kernel_size: f32,
    /// UE3 tonemapper scale (`Scene_TonemapperScale`, default `1.0`).
    pub tonemapper_scale: f32,
    /// Scene desaturation in `[0.0, 1.0]` (`Scene_Desaturation`, default `0.0`).
    pub desaturation: f32,
    /// Shadow lift offset (`Scene_Shadows`, default `[0.0, 0.0, 0.0]`).
    pub shadows: [f32; 3],
    /// Midtone curve/gamma (`Scene_MidTones`, default `[1.0, 1.0, 1.0]`).
    pub mid_tones: [f32; 3],
    /// Highlight gain (`Scene_HighLights`, default `[1.0, 1.0, 1.0]`).
    pub high_lights: [f32; 3],
    /// Multiplicative colour-grade tint (`Scene_Colorize`, default `[1.0, 1.0, 1.0]`; **UNVERIFIED**).
    pub colorize: [f32; 3],
    /// Optional cooked world comic rim tint (`RimShader_Color`; **UNVERIFIED**).
    pub rim_shader_color: Option<[f32; 3]>,
    /// `true` when `DefaultPostProcessSettings` or `Settings` actually serialized at least one override/field.
    pub has_explicit_settings: bool,
    /// Optional 256x16 colour-grading lookup table texture path (`ColorGrading_LookupTable`).
    pub color_grading_lut: Option<String>,
    /// Optional resolved `(package, export)` holding the colour-grading `Texture2D` so it can be decoded
    /// even when no scene material references it.
    pub color_grading_lut_holder: Option<(PackageId, i32)>,
}

impl Default for PostProcessSettings {
    fn default() -> Self {
        Self {
            source: String::new(),
            b_unbound: true,
            priority: 0.0,
            enable_bloom: true,
            bloom_scale: 1.0,
            bloom_threshold: 1.0,
            bloom_tint: [1.0, 1.0, 1.0],
            bloom_screen_blend_threshold: DEFAULT_BLOOM_SCREEN_BLEND_THRESHOLD,
            enable_dof: false,
            dof_focus_distance: 0.0,
            dof_focus_inner_radius: 2000.0,
            dof_falloff_exponent: 4.0,
            dof_max_near_blur_amount: 0.0,
            dof_max_far_blur_amount: 0.0,
            dof_blur_kernel_size: 16.0,
            tonemapper_scale: 1.0,
            desaturation: 0.0,
            shadows: [0.0, 0.0, 0.0],
            mid_tones: [1.0, 1.0, 1.0],
            high_lights: [1.0, 1.0, 1.0],
            colorize: [1.0, 1.0, 1.0],
            rim_shader_color: None,
            has_explicit_settings: false,
            color_grading_lut: None,
            color_grading_lut_holder: None,
        }
    }
}

impl PostProcessSettings {
    /// Returns a finite, safely clamped copy suitable for GPU uniform upload (**UNVERIFIED** host clamps).
    pub fn sanitized(&self) -> Self {
        let finite_or = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        let clamp_rgb = |rgb: [f32; 3], lo: f32, hi: f32, fallback: [f32; 3]| {
            [
                finite_or(rgb[0], fallback[0]).clamp(lo, hi),
                finite_or(rgb[1], fallback[1]).clamp(lo, hi),
                finite_or(rgb[2], fallback[2]).clamp(lo, hi),
            ]
        };
        let rim_shader_color = self.rim_shader_color.and_then(|rgb| {
            if rgb.iter().all(|c| c.is_finite()) {
                let clamped = [
                    rgb[0].clamp(0.0, 4.0),
                    rgb[1].clamp(0.0, 4.0),
                    rgb[2].clamp(0.0, 4.0),
                ];
                (clamped[0].max(clamped[1]).max(clamped[2]) > 1e-4).then_some(clamped)
            } else {
                None
            }
        });
        Self {
            source: self.source.clone(),
            b_unbound: self.b_unbound,
            priority: finite_or(self.priority, 0.0),
            enable_bloom: self.enable_bloom,
            bloom_scale: finite_or(self.bloom_scale, 1.0).clamp(0.0, 4.0),
            bloom_threshold: finite_or(self.bloom_threshold, 1.0).clamp(0.1, 16.0),
            bloom_tint: clamp_rgb(self.bloom_tint, 0.0, 4.0, [1.0, 1.0, 1.0]),
            bloom_screen_blend_threshold: finite_or(
                self.bloom_screen_blend_threshold,
                DEFAULT_BLOOM_SCREEN_BLEND_THRESHOLD,
            )
            .clamp(0.05, 64.0),
            enable_dof: self.enable_dof,
            dof_focus_distance: finite_or(self.dof_focus_distance, 0.0).clamp(0.0, 1_000_000.0),
            dof_focus_inner_radius: finite_or(self.dof_focus_inner_radius, 2000.0)
                .clamp(0.0, 1_000_000.0),
            dof_falloff_exponent: if self.dof_falloff_exponent.is_finite()
                && self.dof_falloff_exponent > 0.0
            {
                self.dof_falloff_exponent.clamp(0.1, 16.0)
            } else {
                4.0
            },
            dof_max_near_blur_amount: finite_or(self.dof_max_near_blur_amount, 0.0).clamp(0.0, 1.0),
            dof_max_far_blur_amount: finite_or(self.dof_max_far_blur_amount, 0.0).clamp(0.0, 1.0),
            dof_blur_kernel_size: finite_or(self.dof_blur_kernel_size, 16.0).clamp(0.0, 512.0),
            tonemapper_scale: finite_or(self.tonemapper_scale, 1.0).clamp(0.0, 4.0),
            desaturation: finite_or(self.desaturation, 0.0).clamp(0.0, 1.0),
            shadows: clamp_rgb(self.shadows, -0.5, 0.5, [0.0, 0.0, 0.0]),
            mid_tones: clamp_rgb(self.mid_tones, 0.25, 4.0, [1.0, 1.0, 1.0]),
            high_lights: clamp_rgb(self.high_lights, 0.25, 4.0, [1.0, 1.0, 1.0]),
            colorize: clamp_rgb(self.colorize, 0.5, 1.5, [1.0, 1.0, 1.0]),
            rim_shader_color,
            has_explicit_settings: self.has_explicit_settings,
            color_grading_lut: self.color_grading_lut.clone(),
            color_grading_lut_holder: self.color_grading_lut_holder,
        }
    }

    /// One-line human-readable summary for startup logs.
    pub fn summary(&self) -> String {
        let src = if self.source.is_empty() {
            "default"
        } else {
            self.source.as_str()
        };
        let lut = self.color_grading_lut.as_deref().unwrap_or("none");
        format!(
            "post-process ({src}, unbound={}, priority={}): bloom={} (scale={}, threshold={}, screen_blend={}), \
             dof={} (focus={}, max_far={}), tonemap_scale={}, desat={}, lut={lut}",
            self.b_unbound,
            fmt_f(f64::from(self.priority), 1),
            self.enable_bloom,
            fmt_f(f64::from(self.bloom_scale), 3),
            fmt_f(f64::from(self.bloom_threshold), 3),
            fmt_f(f64::from(self.bloom_screen_blend_threshold), 3),
            self.enable_dof,
            fmt_f(f64::from(self.dof_focus_distance), 1),
            fmt_f(f64::from(self.dof_max_far_blur_amount), 3),
            fmt_f(f64::from(self.tonemapper_scale), 3),
            fmt_f(f64::from(self.desaturation), 3),
        )
    }
}

/// Per-field UE3 `FPostProcessSettings::bOverride_*` mask governing which properties of a
/// [`BoundedPostProcessVolume`] overwrite inherited lower-priority / `WorldInfo` settings during
/// spatial priority stacking.
///
/// UE3 `Default__PostProcessVolume.Settings` defaults (`Engine.upk`) enable bloom/scene grading
/// overrides while leaving `bOverride_Scene_Colorize`, `bOverride_Scene_TonemapperScale`, and
/// `bOverride_Scene_ColorGradingLUT` `false` unless explicitly enabled, so a higher-priority volume
/// with `bOverride_Scene_Colorize = false` (e.g. `Sanctuary_Light.PostProcessVolume_1`) or
/// `bOverride_Bloom_Tint = false` (e.g. `Glacial_P.PostProcessVolume_0`) preserves inherited values
/// instead of clobbering them with CDO defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PostProcessOverrideMask {
    pub enable_bloom: bool,
    pub bloom_scale: bool,
    pub bloom_threshold: bool,
    pub bloom_tint: bool,
    pub bloom_screen_blend_threshold: bool,
    pub enable_dof: bool,
    pub dof_focus_distance: bool,
    pub dof_focus_inner_radius: bool,
    pub dof_falloff_exponent: bool,
    pub dof_max_near_blur_amount: bool,
    pub dof_max_far_blur_amount: bool,
    pub dof_blur_kernel_size: bool,
    pub tonemapper_scale: bool,
    pub desaturation: bool,
    pub shadows: bool,
    pub mid_tones: bool,
    pub high_lights: bool,
    pub colorize: bool,
    pub rim_shader_color: bool,
    pub color_grading_lut: bool,
}

impl Default for PostProcessOverrideMask {
    fn default() -> Self {
        Self::all()
    }
}

impl PostProcessOverrideMask {
    /// All fields override (default for manually constructed [`BoundedPostProcessVolume::new`] so
    /// existing synthetic callers remain 100% backwards compatible).
    pub const fn all() -> Self {
        Self {
            enable_bloom: true,
            bloom_scale: true,
            bloom_threshold: true,
            bloom_tint: true,
            bloom_screen_blend_threshold: true,
            enable_dof: true,
            dof_focus_distance: true,
            dof_focus_inner_radius: true,
            dof_falloff_exponent: true,
            dof_max_near_blur_amount: true,
            dof_max_far_blur_amount: true,
            dof_blur_kernel_size: true,
            tonemapper_scale: true,
            desaturation: true,
            shadows: true,
            mid_tones: true,
            high_lights: true,
            colorize: true,
            rim_shader_color: true,
            color_grading_lut: true,
        }
    }

    /// UE3 `Engine.upk` `Default__PostProcessVolume.Settings` `bOverride_*` defaults:
    /// bloom/grading flags default to `true`, while `Scene_Colorize`, `Scene_TonemapperScale`,
    /// `Scene_ColorGradingLUT`, and `RimShader_Color` default to `false` unless explicitly enabled.
    pub const fn ue3_defaults() -> Self {
        Self {
            enable_bloom: true,
            bloom_scale: true,
            bloom_threshold: true,
            bloom_tint: true,
            bloom_screen_blend_threshold: false,
            enable_dof: false,
            dof_focus_distance: false,
            dof_focus_inner_radius: false,
            dof_falloff_exponent: false,
            dof_max_near_blur_amount: false,
            dof_max_far_blur_amount: false,
            dof_blur_kernel_size: false,
            tonemapper_scale: false,
            desaturation: true,
            shadows: true,
            mid_tones: true,
            high_lights: true,
            colorize: false,
            rim_shader_color: false,
            color_grading_lut: false,
        }
    }
}

/// Bounded spatial `PostProcessVolume` pairing [`PostProcessSettings`] with an axis-aligned world-space box
/// (`bounds_min_uu..=bounds_max_uu`), outer fade distance (`blend_radius_uu`), blend weight (`blend_weight`),
/// and UE3 `bOverride_*` stacking mask (`override_mask`)
/// (`docs/verification/SANCTUARY_SCENE_IMPORT_GAPS.md:45-46,129`; **UNVERIFIED** host approximation for UE3
/// brush bounds + `BlendRadius` / `BlendWeight`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct BoundedPostProcessVolume {
    pub settings: PostProcessSettings,
    pub bounds_min_uu: [f32; 3],
    pub bounds_max_uu: [f32; 3],
    pub blend_radius_uu: f32,
    pub blend_weight: f32,
    pub override_mask: PostProcessOverrideMask,
}

impl BoundedPostProcessVolume {
    /// Constructs a bounded volume with `blend_weight = 1.0`, `settings.b_unbound = false`, and
    /// `override_mask = PostProcessOverrideMask::all()`.
    pub fn new(
        mut settings: PostProcessSettings,
        bounds_min_uu: [f32; 3],
        bounds_max_uu: [f32; 3],
        blend_radius_uu: f32,
    ) -> Self {
        settings.b_unbound = false;
        Self {
            settings,
            bounds_min_uu,
            bounds_max_uu,
            blend_radius_uu,
            blend_weight: 1.0,
            override_mask: PostProcessOverrideMask::all(),
        }
    }

    /// Overrides the maximum blend weight in `[0.0, 1.0]`.
    pub fn with_blend_weight(mut self, blend_weight: f32) -> Self {
        self.blend_weight = blend_weight;
        self
    }

    /// Sets the UE3 `bOverride_*` mask applied when stacking this volume over lower-priority settings.
    pub fn with_override_mask(mut self, override_mask: PostProcessOverrideMask) -> Self {
        self.override_mask = override_mask;
        self
    }

    /// Evaluates the normalized spatial blend weight in `[0.0, 1.0]` at world position `pos_uu`:
    /// `blend_weight` inside the AABB, linear falloff `1.0 - dist / blend_radius_uu` across
    /// `0 < dist < blend_radius_uu`, and `0.0` outside or on non-finite inputs.
    pub fn weight_at(&self, pos_uu: [f32; 3]) -> f32 {
        if !pos_uu.iter().all(|c| c.is_finite())
            || !self.bounds_min_uu.iter().all(|c| c.is_finite())
            || !self.bounds_max_uu.iter().all(|c| c.is_finite())
            || !self.blend_weight.is_finite()
            || self.blend_weight <= 0.0
        {
            return 0.0;
        }
        let max_w = self.blend_weight.clamp(0.0, 1.0);
        let axis_dist = |p: f32, a: f32, b: f32| -> f64 {
            let lo = f64::from(a.min(b));
            let hi = f64::from(a.max(b));
            let pf = f64::from(p);
            if pf < lo {
                lo - pf
            } else if pf > hi {
                pf - hi
            } else {
                0.0
            }
        };
        let dx = axis_dist(pos_uu[0], self.bounds_min_uu[0], self.bounds_max_uu[0]);
        let dy = axis_dist(pos_uu[1], self.bounds_min_uu[1], self.bounds_max_uu[1]);
        let dz = axis_dist(pos_uu[2], self.bounds_min_uu[2], self.bounds_max_uu[2]);
        let dist_sq = dx * dx + dy * dy + dz * dz;
        if !dist_sq.is_finite() {
            return 0.0;
        }
        if dist_sq <= 0.0 {
            return max_w;
        }
        if !self.blend_radius_uu.is_finite() || self.blend_radius_uu <= 0.0 {
            return 0.0;
        }
        let dist = sqrt_f64(dist_sq) as f32;
        if !dist.is_finite() || dist >= self.blend_radius_uu {
            return 0.0;
        }
        let spatial = (1.0 - dist / self.blend_radius_uu).clamp(0.0, 1.0);
        (spatial * max_w).clamp(0.0, 1.0)
    }
}

fn lerp_f32(a: f32, b: f32, w: f32) -> f32 {
    if w <= 0.0 {
        a
    } else if w >= 1.0 {
        b
    } else {
        a + (b - a) * w
    }
}

fn lerp_rgb(a: [f32; 3], b: [f32; 3], w: f32) -> [f32; 3] {
    [
        lerp_f32(a[0], b[0], w),
        lerp_f32(a[1], b[1], w),
        lerp_f32(a[2], b[2], w),
    ]
}

fn blend_post_process_masked(
    base: &PostProcessSettings,
    over: &PostProcessSettings,
    mask: PostProcessOverrideMask,
    w: f32,
) -> PostProcessSettings {
    let w = if w.is_finite() { w.clamp(0.0, 1.0) } else { 0.0 };
    if w <= 0.0 {
        return base.clone();
    }
    let over_s = over.sanitized();
    let rim_shader_color = if mask.rim_shader_color {
        match (base.rim_shader_color, over_s.rim_shader_color) {
            (Some(a), Some(b)) => Some(lerp_rgb(a, b, w)),
            (None, Some(b)) => Some(lerp_rgb([0.0, 0.0, 0.0], b, w)),
            (Some(a), None) => {
                if w >= 1.0 {
                    None
                } else {
                    Some(lerp_rgb(a, [0.0, 0.0, 0.0], w))
                }
            }
            (None, None) => None,
        }
    } else {
        base.rim_shader_color
    };
    let take_discrete = w >= 0.5;
    let take_lut = mask.color_grading_lut && take_discrete && over_s.color_grading_lut.is_some();
    PostProcessSettings {
        source: if take_discrete && !over_s.source.is_empty() {
            over_s.source.clone()
        } else {
            base.source.clone()
        },
        b_unbound: if take_discrete { over_s.b_unbound } else { base.b_unbound },
        priority: if take_discrete { over_s.priority } else { base.priority },
        enable_bloom: if mask.enable_bloom && take_discrete {
            over_s.enable_bloom
        } else {
            base.enable_bloom
        },
        bloom_scale: if mask.bloom_scale {
            lerp_f32(base.bloom_scale, over_s.bloom_scale, w)
        } else {
            base.bloom_scale
        },
        bloom_threshold: if mask.bloom_threshold {
            lerp_f32(base.bloom_threshold, over_s.bloom_threshold, w)
        } else {
            base.bloom_threshold
        },
        bloom_tint: if mask.bloom_tint {
            lerp_rgb(base.bloom_tint, over_s.bloom_tint, w)
        } else {
            base.bloom_tint
        },
        bloom_screen_blend_threshold: if mask.bloom_screen_blend_threshold {
            lerp_f32(
                base.bloom_screen_blend_threshold,
                over_s.bloom_screen_blend_threshold,
                w,
            )
        } else {
            base.bloom_screen_blend_threshold
        },
        enable_dof: if mask.enable_dof && take_discrete {
            over_s.enable_dof
        } else {
            base.enable_dof
        },
        dof_focus_distance: if mask.dof_focus_distance {
            lerp_f32(base.dof_focus_distance, over_s.dof_focus_distance, w)
        } else {
            base.dof_focus_distance
        },
        dof_focus_inner_radius: if mask.dof_focus_inner_radius {
            lerp_f32(base.dof_focus_inner_radius, over_s.dof_focus_inner_radius, w)
        } else {
            base.dof_focus_inner_radius
        },
        dof_falloff_exponent: if mask.dof_falloff_exponent {
            lerp_f32(base.dof_falloff_exponent, over_s.dof_falloff_exponent, w)
        } else {
            base.dof_falloff_exponent
        },
        dof_max_near_blur_amount: if mask.dof_max_near_blur_amount {
            lerp_f32(
                base.dof_max_near_blur_amount,
                over_s.dof_max_near_blur_amount,
                w,
            )
        } else {
            base.dof_max_near_blur_amount
        },
        dof_max_far_blur_amount: if mask.dof_max_far_blur_amount {
            lerp_f32(
                base.dof_max_far_blur_amount,
                over_s.dof_max_far_blur_amount,
                w,
            )
        } else {
            base.dof_max_far_blur_amount
        },
        dof_blur_kernel_size: if mask.dof_blur_kernel_size {
            lerp_f32(base.dof_blur_kernel_size, over_s.dof_blur_kernel_size, w)
        } else {
            base.dof_blur_kernel_size
        },
        tonemapper_scale: if mask.tonemapper_scale {
            // Unset base (0.0) resolves via cooked `Startup.upk` `UberPostProcessEffect_0`
            // `TonemapperScale = 1.1` (`BL2_TONEMAPPER_DEFAULT_SCALE`) so partial volume blends
            // transition smoothly from 1.1 rather than dipping toward 0.0.
            let base_tm = if base.tonemapper_scale > 1e-4 {
                base.tonemapper_scale
            } else {
                crate::postprocess::BL2_TONEMAPPER_DEFAULT_SCALE
            };
            lerp_f32(base_tm, over_s.tonemapper_scale, w)
        } else {
            base.tonemapper_scale
        },
        desaturation: if mask.desaturation {
            lerp_f32(base.desaturation, over_s.desaturation, w)
        } else {
            base.desaturation
        },
        shadows: if mask.shadows {
            lerp_rgb(base.shadows, over_s.shadows, w)
        } else {
            base.shadows
        },
        mid_tones: if mask.mid_tones {
            lerp_rgb(base.mid_tones, over_s.mid_tones, w)
        } else {
            base.mid_tones
        },
        high_lights: if mask.high_lights {
            lerp_rgb(base.high_lights, over_s.high_lights, w)
        } else {
            base.high_lights
        },
        colorize: if mask.colorize {
            lerp_rgb(base.colorize, over_s.colorize, w)
        } else {
            base.colorize
        },
        rim_shader_color,
        has_explicit_settings: base.has_explicit_settings || over_s.has_explicit_settings,
        color_grading_lut: if take_lut {
            over_s.color_grading_lut.clone()
        } else {
            base.color_grading_lut.clone()
        },
        color_grading_lut_holder: if take_lut {
            over_s.color_grading_lut_holder
        } else {
            base.color_grading_lut_holder
        },
    }
}

/// Global unbound [`PostProcessSettings`] paired with zero or more bounded [`BoundedPostProcessVolume`]s
/// (`docs/verification/SANCTUARY_SCENE_IMPORT_GAPS.md:45-46,129`; **UNVERIFIED** host blending model).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PostProcessVolumeSet {
    pub global: PostProcessSettings,
    pub bounded: Vec<BoundedPostProcessVolume>,
}

impl PostProcessVolumeSet {
    pub fn new(global: PostProcessSettings, bounded: Vec<BoundedPostProcessVolume>) -> Self {
        Self { global, bounded }
    }

    /// Evaluates the effective [`PostProcessSettings`] at world position `pos_uu` by starting from
    /// `self.global` and blending every active bounded volume over it in ascending `priority` order
    /// (higher priority wins, respecting each volume's UE3 `bOverride_*` mask; distance falloff
    /// controlled by `blend_radius_uu` and `blend_weight`; non-finite `pos_uu` returns `self.global.sanitized()`).
    pub fn sample_post_process_at(&self, pos_uu: [f32; 3]) -> PostProcessSettings {
        let mut blended = self.global.sanitized();
        if !pos_uu.iter().all(|c| c.is_finite()) || self.bounded.is_empty() {
            return blended;
        }
        let mut active: Vec<(usize, f32, &BoundedPostProcessVolume)> = self
            .bounded
            .iter()
            .enumerate()
            .filter_map(|(idx, vol)| {
                let w = vol.weight_at(pos_uu);
                (w > 0.0).then_some((idx, w, vol))
            })
            .collect();
        active.sort_by(|a, b| {
            let pa = if a.2.settings.priority.is_finite() { a.2.settings.priority } else { 0.0 };
            let pb = if b.2.settings.priority.is_finite() { b.2.settings.priority } else { 0.0 };
            pa.total_cmp(&pb)
                .then_with(|| a.2.settings.source.cmp(&b.2.settings.source))
                .then_with(|| a.0.cmp(&b.0))
        });
        for (_, weight, vol) in active {
            blended = blend_post_process_masked(&blended, &vol.settings, vol.override_mask, weight);
        }
        blended.sanitized()
    }
}

/// Decodes the `ColorGrading_LookupTable` `Texture2D` referenced by `settings`, if any.
pub fn decode_color_grading_lut(
    defs: &DefStore,
    scene: &Scene,
    settings: &PostProcessSettings,
) -> Result<Option<ow_assets::texture::TextureAsset>, String> {
    if let Some((pkg_id, export)) = settings.color_grading_lut_holder {
        let tex = ow_assets::texture::read_texture(
            defs.packages().get(pkg_id),
            export,
            PropertyPrefix::Ordinary.bytes(),
            &NoArrayTypes,
            &scene.assets.tfc_root,
        )
        .map_err(|e| e.to_string())?;
        return Ok(Some(tex));
    }
    if let Some(path) = &settings.color_grading_lut
        && scene.textures.contains_key(path)
    {
        let tex = scene.decode_texture(defs, path).map_err(|e| e.to_string())?;
        return Ok(Some(tex));
    }
    Ok(None)
}

/// Deterministic bounded selection of active dynamic lights (matching `tools/prepare_level.py`
/// `select_sanctuary_light_components` when the candidate pool exceeds `max_lights`, and keeping every
/// valid finite light deterministically ordered when `<= max_lights`).
///
/// **Status: UNVERIFIED** host performance cap.
pub fn select_dynamic_lights(lights: &[DynamicLight], max_lights: usize) -> Vec<DynamicLight> {
    if max_lights == 0 {
        return Vec::new();
    }
    let score_cmp = |a: &(usize, &DynamicLight), b: &(usize, &DynamicLight)| {
        b.1.score()
            .total_cmp(&a.1.score())
            .then_with(|| a.1.level.cmp(&b.1.level))
            .then_with(|| a.1.path.cmp(&b.1.path))
            .then_with(|| a.0.cmp(&b.0))
    };
    let mut valid: Vec<(usize, &DynamicLight)> = lights
        .iter()
        .enumerate()
        .filter(|(_, l)| l.is_valid())
        .collect();
    if valid.len() <= max_lights {
        valid.sort_unstable_by(score_cmp);
        return valid.into_iter().map(|(_, l)| l.clone()).collect();
    }

    // Apply Sanctuary spatial-cell quota + threshold cap when pool exceeds max_lights.
    let mut buckets: DetMap<(i64, i64, i64), Vec<(usize, &DynamicLight)>> = DetMap::new();
    for (idx, light) in valid {
        if light.radius < LIGHT_MIN_RADIUS || light.brightness < LIGHT_MIN_BRIGHTNESS {
            continue;
        }
        let cell = (
            (f64::from(light.position[0]) / LIGHT_CELL_SIZE).floor() as i64,
            (f64::from(light.position[1]) / LIGHT_CELL_SIZE).floor() as i64,
            (f64::from(light.position[2]) / LIGHT_CELL_SIZE).floor() as i64,
        );
        buckets.entry(cell).or_default().push((idx, light));
    }

    let mut winners: Vec<(usize, &DynamicLight)> = Vec::new();
    for (_, mut items) in buckets {
        items.sort_unstable_by(score_cmp);
        winners.extend(items.into_iter().take(LIGHT_MAX_PER_CELL));
    }
    if winners.len() > max_lights {
        winners.select_nth_unstable_by(max_lights, score_cmp);
        winners.truncate(max_lights);
    }
    winners.sort_unstable_by(score_cmp);
    winners.into_iter().map(|(_, l)| l.clone()).collect()
}

/// Cooked volumetric sun light-shaft parameters extracted from `Engine.LightShafts` /
/// `Engine.LightShaftComponent` (or a directional light's `bRenderLightShafts` /
/// `bEnableLightShafts` properties).
///
/// **Verification status (AGENTS.md rule 7):**
/// - **VERIFIED (cooked `Engine.upk` `Default__LightShaftComponent`, `Glacial_Light.upk [125/126]`,
///   `SouthernShelf_Light.upk [101/102]`, `Menumap.upk [610/611]`, `Sanctuary_Light.upk [201/202]`):**
///   property names, `Engine.upk` CDO defaults (`OcclusionDepthRange = 20000`, `BloomScale = 2.0`,
///   `BloomTint = RGB(255, 255, 255)`, `RadialBlurPercent = 100`, `OcclusionMaskDarkness = 0.3`),
///   and per-map overrides (`OcclusionDepthRange = 10000`, `RadialBlurPercent = 90`,
///   `BloomScale = 1.0` / `1.2`, `BloomTint = RGB(255, 170, 155)` / `RGB(255, 143, 117)`).
/// - **UNVERIFIED:** exact BL2 GPU radial blur sample kernel weights, decay, and compositing gain
///   in the running game.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct LightShaftSettings {
    /// Source level and export path (e.g. `Sanctuary_Light:TheWorld.PersistentLevel.LightShafts_0.LightShaftComponent_0`).
    pub source: String,
    /// Whether volumetric light shafts are enabled (`bEnabled && bRenderLightShafts` on
    /// `LightShaftComponent`, or `bRenderLightShafts || bEnableLightShafts` on a directional light).
    pub enabled: bool,
    /// Depth range in UE3 uu beyond which geometry is treated as unoccluded sky for light-shaft
    /// occlusion (`OcclusionDepthRange`, UE3 CDO default `20_000.0`, cooked maps `10_000.0`).
    pub occlusion_depth_range: f32,
    /// Additive crepuscular bloom intensity multiplier (`BloomScale`, UE3 CDO default `2.0`,
    /// cooked Glacial/SouthernShelf/Menumap `1.0`, Sanctuary `1.2`).
    pub bloom_scale: f32,
    /// Linear RGB tint decoded from `BloomTint` (`FColor` -> [`linear_color`] or `FLinearColor`;
    /// UE3 CDO default `[1.0, 1.0, 1.0]`).
    pub bloom_tint_rgb: [f32; 3],
    /// Raw sRGB `[R, G, B]` bytes when `BloomTint` was decoded from an `FColor` (`None` if
    /// authored as `FLinearColor` or constructed without byte values).
    pub bloom_tint_srgb: Option<[u8; 3]>,
    /// Radial blur extent percentage in `[0.0, 100.0]` (`RadialBlurPercent`, UE3 CDO default
    /// `100.0`, cooked maps `90.0`).
    pub radial_blur_percent: f32,
    /// Darkening factor applied to occluded pixels in `[0.0, 1.0]` (`OcclusionMaskDarkness`,
    /// UE3 CDO default `0.3`).
    pub occlusion_mask_darkness: f32,
    /// Optional placed `Engine.LightShafts` / directional light actor `Rotation` (shines along
    /// [`frame::rotator_forward`], so [`Self::toward`] returns its negative).
    pub rotation: Option<Rotator>,
}

impl Default for LightShaftSettings {
    fn default() -> Self {
        Self {
            source: String::new(),
            enabled: false,
            occlusion_depth_range: DEFAULT_LIGHT_SHAFT_OCCLUSION_DEPTH_RANGE,
            bloom_scale: DEFAULT_LIGHT_SHAFT_BLOOM_SCALE,
            bloom_tint_rgb: [1.0, 1.0, 1.0],
            bloom_tint_srgb: None,
            radial_blur_percent: DEFAULT_LIGHT_SHAFT_RADIAL_BLUR_PERCENT,
            occlusion_mask_darkness: DEFAULT_LIGHT_SHAFT_OCCLUSION_MASK_DARKNESS,
            rotation: None,
        }
    }
}

impl LightShaftSettings {
    /// Returns a finite, safely clamped copy suitable for GPU uniform upload (**UNVERIFIED** host clamps).
    ///
    /// Non-finite numeric fields fall back to safe defaults (`bloom_scale` -> `0.0` so corrupt
    /// inputs never flash; `occlusion_depth_range` -> `20_000.0`; `radial_blur_percent` -> `100.0`;
    /// `occlusion_mask_darkness` -> `0.3`; non-finite tint channels -> `1.0`), and finite values
    /// are clamped to physically safe bounds.
    pub fn sanitized(&self) -> Self {
        let occlusion_depth_range = if self.occlusion_depth_range.is_finite() {
            self.occlusion_depth_range
                .clamp(0.0, MAX_LIGHT_SHAFT_OCCLUSION_DEPTH_RANGE)
        } else {
            DEFAULT_LIGHT_SHAFT_OCCLUSION_DEPTH_RANGE
        };
        let bloom_scale = if self.bloom_scale.is_finite() {
            self.bloom_scale.clamp(0.0, MAX_LIGHT_SHAFT_BLOOM_SCALE)
        } else {
            0.0
        };
        let bloom_tint_rgb = [
            if self.bloom_tint_rgb[0].is_finite() {
                self.bloom_tint_rgb[0].clamp(0.0, 4.0)
            } else {
                1.0
            },
            if self.bloom_tint_rgb[1].is_finite() {
                self.bloom_tint_rgb[1].clamp(0.0, 4.0)
            } else {
                1.0
            },
            if self.bloom_tint_rgb[2].is_finite() {
                self.bloom_tint_rgb[2].clamp(0.0, 4.0)
            } else {
                1.0
            },
        ];
        let radial_blur_percent = if self.radial_blur_percent.is_finite() {
            self.radial_blur_percent.clamp(0.0, 100.0)
        } else {
            DEFAULT_LIGHT_SHAFT_RADIAL_BLUR_PERCENT
        };
        let occlusion_mask_darkness = if self.occlusion_mask_darkness.is_finite() {
            self.occlusion_mask_darkness.clamp(0.0, 1.0)
        } else {
            DEFAULT_LIGHT_SHAFT_OCCLUSION_MASK_DARKNESS
        };
        Self {
            source: self.source.clone(),
            enabled: self.enabled,
            occlusion_depth_range,
            bloom_scale,
            bloom_tint_rgb,
            bloom_tint_srgb: self.bloom_tint_srgb,
            radial_blur_percent,
            occlusion_mask_darkness,
            rotation: self.rotation,
        }
    }

    /// Returns `true` when light shafts are enabled and carry positive finite bloom scale,
    /// radial blur extent, and non-black tint.
    pub fn is_active(&self) -> bool {
        let s = self.sanitized();
        let tint_peak = s.bloom_tint_rgb[0]
            .max(s.bloom_tint_rgb[1])
            .max(s.bloom_tint_rgb[2]);
        s.enabled && s.bloom_scale > 1e-4 && s.radial_blur_percent > 1e-4 && tint_peak > 1e-4
    }

    /// Unit world direction toward the light-shaft source (negative of [`frame::rotator_forward`]),
    /// when a placed actor rotation was decoded.
    pub fn toward(&self) -> Option<Vec3> {
        self.rotation
            .map(|r| frame::rotator_forward(r).map(|v| -v))
    }
}

/// The dominant directional light.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Sun {
    /// The actor's path in its level's file, and its level.
    pub path: String,
    pub level: String,
    pub rotation: Rotator,
    /// Linear colour.
    pub color: [f32; 3],
    pub brightness: f32,
    /// Where the component's tags start in its export.
    pub tags_at: usize,
    /// The component's `LightGuid` (A, B, C, D), which the shadow maps cast for this light carry (lane H9).
    pub light_guid: Option<[i32; 4]>,
}

impl Default for Sun {
    fn default() -> Self {
        Self {
            path: String::new(),
            level: String::new(),
            rotation: Rotator::default(),
            color: [1.0, 1.0, 1.0],
            brightness: 1.0,
            tags_at: 0,
            light_guid: None,
        }
    }
}

impl Sun {
    /// The unit direction toward the light: the actor's backward axis.
    pub fn toward(&self) -> Vec3 {
        frame::rotator_forward(self.rotation).map(|v| -v)
    }
}

/// Default UE3 `LightmassDirectionalLightSettings.LightSourceAngle` in degrees when omitted
/// (`basepass_fog_sky_spec.md` §1.5; **UNVERIFIED** fallback when omitted).
pub const DEFAULT_SDF_LIGHT_SOURCE_ANGLE: f32 = 1.0;

/// Default UE3 `LightmassSettings.ShadowExponent` (`P_z`, `basepass_fog_sky_spec.md` §1.5;
/// confirmed `2.0` on `Sanctuary_P` when omitted vs cooked `8.0` on `Menumap`, `Glacial_P`,
/// `SouthernShelf_P`, and `Ice_P`).
pub const DEFAULT_SDF_SHADOW_EXPONENT: f32 = 2.0;

/// Lower clamp on BL2's directional SDF shadow `PenumbraSize` (`basepass_fog_sky_spec.md` §1.5).
pub const MIN_SDF_PENUMBRA_SIZE: f32 = 0.001;

/// Upper clamp on BL2's directional SDF shadow `PenumbraSize` (`basepass_fog_sky_spec.md` §1.5).
pub const MAX_SDF_PENUMBRA_SIZE: f32 = 1.0;

/// Lower host safety clamp on SDF `DistanceFieldParameters.y` (`TransitionScale`; **UNVERIFIED**).
pub const MIN_SDF_TRANSITION_SCALE: f32 = 1.0;

/// Upper host safety clamp on SDF `DistanceFieldParameters.y` (`TransitionScale`; **UNVERIFIED**).
pub const MAX_SDF_TRANSITION_SCALE: f32 = 100.0;

/// Lower host safety clamp on SDF `DistanceFieldParameters.z` (`ShadowExponent`; **UNVERIFIED**).
pub const MIN_SDF_SHADOW_EXPONENT: f32 = 0.25;

/// Upper host safety clamp on SDF `DistanceFieldParameters.z` (`ShadowExponent`; **UNVERIFIED**).
pub const MAX_SDF_SHADOW_EXPONENT: f32 = 16.0;

/// Identity `DistanceFieldParameters` (`[0.0, 1.0, 1.0]`) for linear `bIsShadowFactorTexture = true`
/// `ShadowMap2D` textures where `pow(saturate((d + 0) * 1), 1) = saturate(d)` (**UNVERIFIED**).
pub const LINEAR_SHADOWMAP_SDF_PARAMS: [f32; 3] = [0.0, 1.0, 1.0];

/// Time-of-Day lightmap and Lightmass SDF shadow parameters decoded from
/// `DominantDirectionalLightComponent` (`basepass_fog_sky_spec.md` §1.3 & §1.5; stored on
/// [`SceneLights`] so [`Sun`] struct literals remain 100% backwards-compatible).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SunTodParams {
    /// `DominantDirectionalLightComponent.DominantLightmassBrightness` (BL2 default `1.0`).
    pub dominant_lightmass_brightness: f32,
    /// `DominantDirectionalLightComponent.TimeOfDayDiffuseColor` (linear RGB; BL2 default `[1, 1, 1]`).
    pub tod_diffuse_color: [f32; 3],
    /// `DominantDirectionalLightComponent.TimeOfDayDiffuseBrightness` (BL2 default `0.2`).
    pub tod_diffuse_brightness: f32,
    /// `DominantDirectionalLightComponent.TimeOfDaySpecularColor` (linear RGB; BL2 default `[1, 1, 1]`).
    pub tod_specular_color: [f32; 3],
    /// `DominantDirectionalLightComponent.TimeOfDaySpecularBrightness` (BL2 default `0.2`).
    pub tod_specular_brightness: f32,
    /// `LightmassSettings.LightSourceAngle` in degrees (default `1.0`).
    pub light_source_angle: f32,
    /// `LightmassSettings.ShadowExponent` (default `2.0`).
    pub shadow_exponent: f32,
}

impl Default for SunTodParams {
    fn default() -> Self {
        Self {
            dominant_lightmass_brightness: 1.0,
            tod_diffuse_color: [1.0, 1.0, 1.0],
            tod_diffuse_brightness: 0.2,
            tod_specular_color: [1.0, 1.0, 1.0],
            tod_specular_brightness: 0.2,
            light_source_angle: DEFAULT_SDF_LIGHT_SOURCE_ANGLE,
            shadow_exponent: DEFAULT_SDF_SHADOW_EXPONENT,
        }
    }
}

impl SunTodParams {
    /// Exact BL2 `(D_tod, S_tod)` dominant lightmap diffuse & specular tint vectors
    /// (`basepass_fog_sky_spec.md` §1.3; verified against compiled SM3 shaders, **UNVERIFIED** live).
    pub fn dominant_lightmap_tod(&self, sun_brightness: f32) -> ([f32; 3], [f32; 3]) {
        crate::daynight::compute_dominant_lightmap_tod(
            sun_brightness,
            self.dominant_lightmass_brightness,
            self.tod_diffuse_color,
            self.tod_diffuse_brightness,
            self.tod_specular_color,
            self.tod_specular_brightness,
        )
    }

    /// Finite, non-negative `LightmassSettings.LightSourceAngle` (degrees), falling back to
    /// [`DEFAULT_SDF_LIGHT_SOURCE_ANGLE`] (`1.0`; **UNVERIFIED** fallback) on negative or
    /// non-finite values. Zero (`0.0`) is preserved as a valid sharp directional sun angle
    /// (matching [`crate::lightmap::SdfShadowParameters::from_directional_light`]).
    pub fn sanitized_light_source_angle(&self) -> f32 {
        if self.light_source_angle.is_finite() && self.light_source_angle >= 0.0 {
            self.light_source_angle
        } else {
            DEFAULT_SDF_LIGHT_SOURCE_ANGLE
        }
    }

    /// Finite, safely clamped `LightmassSettings.ShadowExponent` (`P_z`) in
    /// `[MIN_SDF_SHADOW_EXPONENT, MAX_SDF_SHADOW_EXPONENT]` (`0.25..=16.0`; **UNVERIFIED** host
    /// clamp), falling back to [`DEFAULT_SDF_SHADOW_EXPONENT`] (`2.0`) when non-finite or `<= 0.0`.
    pub fn sanitized_shadow_exponent(&self) -> f32 {
        if self.shadow_exponent.is_finite() && self.shadow_exponent > 0.0 {
            self.shadow_exponent
                .clamp(MIN_SDF_SHADOW_EXPONENT, MAX_SDF_SHADOW_EXPONENT)
        } else {
            DEFAULT_SDF_SHADOW_EXPONENT
        }
    }

    /// Directional SDF shadow `PenumbraSize = clamp(LightSourceAngle / 3.0, 0.001, 1.0)`
    /// (`basepass_fog_sky_spec.md` §1.5; guaranteed strictly positive and finite).
    pub fn penumbra_size(&self) -> f32 {
        let angle = self.sanitized_light_source_angle();
        let scaled = angle / 3.0;
        if scaled.is_finite() {
            scaled.clamp(MIN_SDF_PENUMBRA_SIZE, MAX_SDF_PENUMBRA_SIZE)
        } else {
            MAX_SDF_PENUMBRA_SIZE
        }
    }

    /// Returns a finite, safely bounded copy of [`SunTodParams`] (scrubbing NaN/Inf/negatives
    /// across all Time-of-Day and Lightmass SDF fields; **UNVERIFIED** host safety clamps).
    pub fn sanitized(&self) -> Self {
        let sanitize_rgb = |rgb: [f32; 3]| -> [f32; 3] {
            if rgb.iter().all(|c| c.is_finite()) {
                [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)]
            } else {
                [1.0, 1.0, 1.0]
            }
        };
        let dominant_lightmass_brightness = if self.dominant_lightmass_brightness.is_finite()
            && self.dominant_lightmass_brightness.abs() > 1e-6
        {
            self.dominant_lightmass_brightness.abs()
        } else {
            1.0
        };
        let tod_diffuse_brightness =
            if self.tod_diffuse_brightness.is_finite() && self.tod_diffuse_brightness >= 0.0 {
                self.tod_diffuse_brightness
            } else {
                0.2
            };
        let tod_specular_brightness =
            if self.tod_specular_brightness.is_finite() && self.tod_specular_brightness >= 0.0 {
                self.tod_specular_brightness
            } else {
                0.2
            };
        Self {
            dominant_lightmass_brightness,
            tod_diffuse_color: sanitize_rgb(self.tod_diffuse_color),
            tod_diffuse_brightness,
            tod_specular_color: sanitize_rgb(self.tod_specular_color),
            tod_specular_brightness,
            light_source_angle: self.sanitized_light_source_angle(),
            shadow_exponent: self.sanitized_shadow_exponent(),
        }
    }

    /// Signed-distance-field `ShadowMap2D` parameters `(P_x, P_y, P_z)` derived from cooked
    /// `LightmassSettings.LightSourceAngle` and `ShadowExponent` (`basepass_fog_sky_spec.md` §1.5;
    /// per-mesh `TransitionScale` CPU mapping and `[1.0, 100.0]` / `[0.25, 16.0]` safety clamps
    /// remain **UNVERIFIED**).
    ///
    /// Strictly finite with zero-division guards: `P_x in [-0.5, 0.0]`, `P_y in [1.0, 100.0]`,
    /// `P_z in [0.25, 16.0]`.
    pub fn sdf_shadow_params(&self) -> [f32; 3] {
        let penumbra = self.penumbra_size();
        let raw_py = if penumbra.is_finite() && penumbra > 0.0 {
            1.0 / penumbra
        } else {
            3.0
        };
        let p_y = if raw_py.is_finite() {
            raw_py.clamp(MIN_SDF_TRANSITION_SCALE, MAX_SDF_TRANSITION_SCALE)
        } else {
            MAX_SDF_TRANSITION_SCALE
        };
        let raw_px = if p_y.is_finite() && p_y > 0.0 {
            -0.5 + 0.5 / p_y
        } else {
            -0.5
        };
        let p_x = if raw_px.is_finite() {
            raw_px.clamp(-0.5, 0.0)
        } else {
            -0.5
        };
        let p_z = self.sanitized_shadow_exponent();
        [p_x, p_y, p_z]
    }

    /// Returns [`LINEAR_SHADOWMAP_SDF_PARAMS`] (`[0.0, 1.0, 1.0]`) for linear
    /// `bIsShadowFactorTexture = true` shadow maps or [`Self::sdf_shadow_params`] for signed
    /// distance field shadow maps (**UNVERIFIED**).
    pub fn sdf_shadow_params_for_mode(&self, is_linear_shadow_factor: bool) -> [f32; 3] {
        if is_linear_shadow_factor {
            LINEAR_SHADOWMAP_SDF_PARAMS
        } else {
            self.sdf_shadow_params()
        }
    }

    /// Converts these cooked directional `LightmassSettings` fields into
    /// [`crate::lightmap::SdfShadowParameters`] using sanitized finite inputs.
    pub fn to_sdf_shadow_parameters(&self) -> crate::lightmap::SdfShadowParameters {
        crate::lightmap::SdfShadowParameters::from_directional_light(
            self.sanitized_light_source_angle(),
            self.sanitized_shadow_exponent(),
        )
    }

    /// Evaluates `pow(saturate((distance + P_x) * P_y), P_z)` for one SDF texel sample `distance`,
    /// returning `1.0` for non-finite inputs and clamping the output to `[0.0, 1.0]`.
    pub fn evaluate_sdf_shadow(&self, distance: f32) -> f32 {
        if !distance.is_finite() {
            return 1.0;
        }
        let [p_x, p_y, p_z] = self.sdf_shadow_params();
        let remapped = ((distance + p_x) * p_y).clamp(0.0, 1.0);
        let vis = ow_core::num::pow_f32(remapped, p_z);
        if vis.is_finite() {
            vis.clamp(0.0, 1.0)
        } else {
            1.0
        }
    }
}

/// Evaluated `Mat_SkyTimeOfDay_Master` & `Master_ArauraBorealis` Matinee parameters from
/// `DayNightExtendedCurves` (`basepass_fog_sky_spec.md` §5; **UNVERIFIED** live).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SkyMatineeParams {
    pub sky_brightness: Option<f32>,
    pub cloud_brightness: Option<f32>,
    pub cloud_cap_opacity: Option<f32>,
    pub sun_spot_brightness: Option<f32>,
    pub enable_aurora: Option<f32>,
    pub sky_time_of_day: Option<f32>,
}

/// The sky light.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SkyLight {
    pub path: String,
    pub level: String,
    /// Linear colours and brightnesses of the upper and lower hemispheres.
    pub color: [f32; 3],
    pub brightness: f32,
    pub lower_color: [f32; 3],
    pub lower_brightness: f32,
}

impl Default for SkyLight {
    fn default() -> Self {
        Self {
            path: String::new(),
            level: String::new(),
            color: [1.0, 1.0, 1.0],
            brightness: 1.0,
            lower_color: [0.2, 0.2, 0.2],
            lower_brightness: 0.2,
        }
    }
}

/// Lightmap and shadow-map exports, counted over the scene's levels.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LightmapCensus {
    pub light_map_textures: usize,
    pub shadow_maps_2d: usize,
    pub shadow_maps_1d: usize,
    /// What `ow_assets::texture::read_lighting_texture` answered for the first `LightMapTexture2D`: `Ok(())`
    /// decoded, else its error.
    pub decodable: Option<Result<(), String>>,
}

/// The scene's light (module documentation).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SceneLights {
    /// The first of each, in level then export order, and how many there are.
    pub sun: Option<Sun>,
    pub suns: usize,
    pub sky: Option<SkyLight>,
    pub skies: usize,
    /// Decoded dynamic point and spot lights across the scene's levels (UNVERIFIED host approximation).
    pub dynamic_lights: Vec<DynamicLight>,
    /// Primary enabled `Engine.HeightFogComponent` / `Engine.ExponentialHeightFogComponent` layer
    /// (`height_fogs.first().cloned()`, preserved for backwards compatibility; UNVERIFIED host approximation).
    pub height_fog: Option<HeightFog>,
    /// All active `Engine.HeightFogComponent` / `Engine.ExponentialHeightFogComponent` layers across
    /// persistent and streaming levels (including Kismet-activated persistent `HeightFogComponent`s),
    /// sorted deterministically and capped at [`MAX_HEIGHT_FOG_LAYERS`] (4, matching UE3).
    /// Dual-layer activation on `Glacial_P` (`Glacial_P.HeightFog_0` + `Glacial_Light.HeightFog_0`) was
    /// confirmed live in `Borderlands2.exe` (2026-12-15 bl-sdk session); compositing remains **UNVERIFIED**.
    pub height_fogs: Vec<HeightFog>,
    /// Selected global post-process settings from unbound `PostProcessVolume` (highest priority) or
    /// `WorldInfo.DefaultPostProcessSettings` (**UNVERIFIED** host approximation).
    pub post_process: Option<PostProcessSettings>,
    /// All decoded `PostProcessVolume` entries across the scene's levels (bounded and unbound).
    pub post_process_volumes: Vec<PostProcessSettings>,
    /// Decoded spatial bounded `PostProcessVolume` entries with world-space AABB bounds
    /// (from `BrushComponent.BrushAggGeom` / `Brush` `Model` bounds + actor transform) paired
    /// with `BlendRadius` and `BlendWeight` (**UNVERIFIED** host approximation).
    pub bounded_post_process_volumes: Vec<BoundedPostProcessVolume>,
    /// Decoded `WorldInfo.DefaultPostProcessSettings` fallback used by [`Self::post_process_for_camera`].
    pub world_info_post_process: Option<PostProcessSettings>,
    /// Decoded cooked UE3 Day/Night Matinee cycle (`InterpData` -> `InterpGroup` -> `InterpTrack*`),
    /// if present in the scene's lighting levels (live-confirmed on `Glacial_P`, 2026-12-15;
    /// progression rate and non-Glacial initial times remain **UNVERIFIED**).
    pub day_night: Option<crate::daynight::DayNightCycle>,
    /// Extended cooked Day/Night Matinee curves (`TimeOfDayDiffuseColor`, `SkyColor` sky/cloud/sun-spot,
    /// `Aurora`, `FogExponential`, `Moon`, and companion `BuildingLights` / `BuildingLights2`
    /// `InterpData`s; **UNVERIFIED** live).
    pub day_night_extended: Option<crate::daynight::DayNightExtendedCurves>,
    /// `true` once [`crate::daynight::apply_daynight_sample`] has applied dynamic Day/Night Matinee
    /// sun/sky colors onto this scene (used to tint baked static lightmaps coherently with the live
    /// dynamic skylight/sun chromaticity while leaving non-initial-apply static maps bit-identical;
    /// **UNVERIFIED**).
    pub day_night_applied: bool,
    /// Latest evaluated Pandoran celestial & sky-layer state (scrolling cloud parallax UVs, Helios
    /// H-station orbital pose & pulsing Hyperion eye beacon, Elpis moon orbit/phasing & night
    /// moonlight directional fill; Lane WC-8, **UNVERIFIED**).
    pub celestial_sky: Option<crate::daynight::CelestialSkyState>,
    /// Evaluated Matinee `Mat_SkyTimeOfDay_Master` & `Master_ArauraBorealis` parameters
    /// (`sky_brightness`, `p_CouldBrightness`, `cloud_cap_opacity`, `Sun_spot_brightness`,
    /// `p_EnableAurara`, `Time_of_Day`; **UNVERIFIED** live).
    pub sky_matinee: Option<SkyMatineeParams>,
    /// Time-of-Day lightmap and Lightmass SDF shadow parameters decoded from the dominant sun
    /// component (and updated by `DayNightExtendedCurves`; **UNVERIFIED** live).
    pub sun_tod: SunTodParams,
    /// Decoded volumetric sun light-shaft settings from `Engine.LightShafts` /
    /// `Engine.LightShaftComponent` (or directional light `bRenderLightShafts` /
    /// `bEnableLightShafts`; **UNVERIFIED** GPU kernel parity).
    pub light_shafts: Option<LightShaftSettings>,
    pub lightmaps: LightmapCensus,
    /// What could not be read, one line each.
    pub errors: Vec<String>,
}

/// An `FColor` (bytes) as linear colour: each channel over 255 to the power 2.2.
pub fn linear_color(rgb: [u8; 3]) -> [f32; 3] {
    rgb.map(|c| ow_core::num::pow_f32(f32::from(c) / 255.0, 2.2))
}

/// Whether an export path represents a placed level actor/component (persistent level or streaming sublevel,
/// excluding `Default__` CDO/archetype templates).
fn is_placed_level_path(path: &str) -> bool {
    path.starts_with("TheWorld.") && !path.contains("Default__")
}

/// Classifies a light component class path (persistent or subclassed) into `Point` or `Spot`.
fn component_light_kind(class: &str) -> Option<DynamicLightKind> {
    match class.rsplit('.').next()? {
        "PointLightComponent" | "DominantPointLightComponent" => Some(DynamicLightKind::Point),
        "SpotLightComponent" | "DominantSpotLightComponent" => Some(DynamicLightKind::Spot),
        _ => None,
    }
}

/// Classifies a placed light actor class path (`PointLight`, `PointLightMovable`, `PointLightToggleable`,
/// `SpotLight`, `SpotLightMovable`, `SpotLightToggleable`, and dominant variants) into `Point` or `Spot`.
fn actor_light_kind(class: &str) -> Option<DynamicLightKind> {
    match class.rsplit('.').next()? {
        "PointLight" | "PointLightMovable" | "PointLightToggleable" | "DominantPointLight" => {
            Some(DynamicLightKind::Point)
        }
        "SpotLight" | "SpotLightMovable" | "SpotLightToggleable" | "DominantSpotLight" => {
            Some(DynamicLightKind::Spot)
        }
        _ => None,
    }
}

/// Whether a placed light actor class represents a static or toggleable light baked into level
/// lightmaps (`PointLight`, `PointLightToggleable`, `DominantPointLight`, `SpotLight`,
/// `SpotLightToggleable`, `DominantSpotLight`) rather than a runtime movable light (`*Movable`;
/// **UNVERIFIED** in the running game — UE3 bakes toggleable lights into static lightmaps/shadowmaps
/// unless `bForceDynamicLight = true` or `bMovable = true`).
fn actor_light_is_static_baked(class: &str) -> bool {
    matches!(
        class.rsplit('.').next(),
        Some(
            "PointLight"
                | "PointLightToggleable"
                | "DominantPointLight"
                | "SpotLight"
                | "SpotLightToggleable"
                | "DominantSpotLight"
        )
    )
}

/// Whether `class` is a `StaticLightCollectionActor`.
fn is_static_light_collection_class(class: &str) -> bool {
    matches!(class.rsplit('.').next(), Some("StaticLightCollectionActor"))
}

impl SceneLights {
    /// Exact BL2 `(D_tod, S_tod)` dominant lightmap diffuse & specular tint vectors for this scene.
    pub fn dominant_lightmap_tod(&self) -> ([f32; 3], [f32; 3]) {
        let b = self.sun.as_ref().map_or(0.0, |s| s.brightness);
        self.sun_tod.dominant_lightmap_tod(b)
    }

    /// Unit world direction toward the volumetric sun light-shaft source (preferring the placed
    /// `Engine.LightShafts` actor's rotation when present, falling back to `self.sun.toward()`).
    pub fn light_shaft_toward(&self) -> Option<Vec3> {
        self.light_shafts
            .as_ref()
            .and_then(LightShaftSettings::toward)
            .or_else(|| self.sun.as_ref().map(Sun::toward))
    }

    /// Exact BL2 active height-fog layers (`bEnabled = true`, excluding statically disabled
    /// `kismet_activated` components that Kismet has not turned on at map load), sorted with
    /// classic `HeightFogComponent` slabs in descending `height` order (for disjoint
    /// `[H_{i+1}, H_i]` integration) followed by any enabled `ExponentialHeightFogComponent`
    /// (`basepass_fog_sky_spec.md` §3 & `ORACLE-LIVE-3`).
    pub fn active_height_fogs(&self) -> Vec<HeightFog> {
        let mut active: Vec<HeightFog> = if !self.height_fogs.is_empty() {
            self.height_fogs
                .iter()
                .filter(|hf| !hf.kismet_activated)
                .cloned()
                .collect()
        } else {
            self.height_fog
                .iter()
                .filter(|hf| !hf.kismet_activated)
                .cloned()
                .collect()
        };
        active.sort_by(|a, b| {
            a.is_exponential
                .cmp(&b.is_exponential)
                .then_with(|| b.height.total_cmp(&a.height))
                .then_with(|| a.start_distance.total_cmp(&b.start_distance))
                .then_with(|| a.level.cmp(&b.level))
                .then_with(|| a.path.cmp(&b.path))
        });
        active.truncate(MAX_HEIGHT_FOG_LAYERS);
        active
    }

    /// Reads the lights of `scene`'s levels through `defs` and `space` (the store and space the scene was loaded
    /// with).
    pub fn read(defs: &mut DefStore, space: &mut ObjectSpace, scene: &Scene) -> SceneLights {
        let mut lights = SceneLights::default();
        let mut best_sun_is_light_level: Option<bool> = None;
        let mut best_sky_rank: Option<(bool, bool)> = None;
        let mut best_light_shaft_rank: Option<(bool, bool, bool)> = None;
        let mut world_info_pp: Option<PostProcessSettings> = None;
        let mut seen_light_components: DetSet<(PackageId, i32)> = DetSet::new();
        let mut seen_light_shaft_components: DetSet<(PackageId, i32)> = DetSet::new();
        let mut collected_fogs: Vec<HeightFog> = Vec::new();
        let mut persistent_disabled_fogs: Vec<(PackageId, i32, i32, HeightFog)> = Vec::new();
        let mut persistent_has_kismet_toggle = false;
        let mut persistent_kismet_fog_targets: DetSet<(PackageId, i32)> = DetSet::new();
        for (level_idx, level) in scene.levels.iter().enumerate() {
            let package = level.package;
            let is_persistent_level =
                level_idx == 0 || level.name.eq_ignore_ascii_case(&scene.map);
            let count = defs.packages().get(package).exports.len();
            for index in 1..=i32::try_from(count).unwrap_or(i32::MAX) {
                let (class, path, outer, outer_class) = {
                    let pkg = defs.packages().get(package);
                    let Ok(entry) = pkg.object(index) else {
                        continue;
                    };
                    let class = if entry.class == 0 {
                        String::from("Class")
                    } else {
                        pkg.path_of(entry.class).unwrap_or_default()
                    };
                    let outer_class = if entry.outer > 0 {
                        pkg.object(entry.outer)
                            .ok()
                            .filter(|o| o.class != 0)
                            .and_then(|o| pkg.path_of(o.class).ok())
                            .unwrap_or_default()
                    } else {
                        String::new()
                    };
                    (
                        class,
                        pkg.path_of(index).unwrap_or_default(),
                        entry.outer,
                        outer_class,
                    )
                };
                match class.as_str() {
                    "Engine.LightMapTexture2D" => {
                        lights.lightmaps.light_map_textures += 1;
                        if lights.lightmaps.decodable.is_none() {
                            let pkg = defs.packages().get(package);
                            let tried = ow_assets::texture::read_lighting_texture(
                                pkg,
                                index,
                                PropertyPrefix::Ordinary.bytes(),
                                &NoArrayTypes,
                                &scene.assets.tfc_root,
                            );
                            lights.lightmaps.decodable =
                                Some(tried.map(|_| ()).map_err(|e| e.to_string()));
                        }
                    }
                    "Engine.ShadowMap2D" => lights.lightmaps.shadow_maps_2d += 1,
                    "Engine.ShadowMap1D" => lights.lightmaps.shadow_maps_1d += 1,
                    "Engine.DominantDirectionalLight" => {
                        lights.suns += 1;
                        let is_light_level =
                            level.name.to_ascii_lowercase().ends_with("_light");
                        if best_sun_is_light_level.is_none_or(|cur| is_light_level && !cur) {
                            match read_sun(defs, space, package, index) {
                                Ok(sun_read) => {
                                    best_sun_is_light_level = Some(is_light_level);
                                    if let Some(mut sun_shafts) = sun_read.light_shafts {
                                        sun_shafts.source = format!("{}:{path}", level.name);
                                        let rank = (sun_shafts.enabled, false, is_light_level);
                                        if best_light_shaft_rank.is_none_or(|cur| rank > cur) {
                                            best_light_shaft_rank = Some(rank);
                                            lights.light_shafts = Some(sun_shafts);
                                        }
                                    }
                                    lights.sun = Some(Sun {
                                        path,
                                        level: level.name.clone(),
                                        rotation: sun_read.rotation,
                                        color: sun_read.color,
                                        brightness: sun_read.brightness,
                                        tags_at: sun_read.tags_at,
                                        light_guid: sun_read.light_guid,
                                    });
                                    lights.sun_tod = SunTodParams {
                                        dominant_lightmass_brightness: sun_read
                                            .dominant_lightmass_brightness,
                                        tod_diffuse_color: sun_read.tod_diffuse_color,
                                        tod_diffuse_brightness: sun_read.tod_diffuse_brightness,
                                        tod_specular_color: sun_read.tod_specular_color,
                                        tod_specular_brightness: sun_read.tod_specular_brightness,
                                        light_source_angle: sun_read.light_source_angle,
                                        shadow_exponent: sun_read.shadow_exponent,
                                    };
                                }
                                Err(e) => lights.errors.push(format!("{}:{path}: {e}", level.name)),
                            }
                        }
                    }
                    "Engine.LightShaftComponent" if path.starts_with("TheWorld.PersistentLevel.") => {
                        if seen_light_shaft_components.insert((package, index)) {
                            let is_light_level =
                                level.name.to_ascii_lowercase().ends_with("_light");
                            match read_light_shaft_component(
                                defs,
                                space,
                                package,
                                index,
                                outer,
                                &level.name,
                                &path,
                            ) {
                                Ok(shafts) => {
                                    let rank = (shafts.enabled, true, is_light_level);
                                    if best_light_shaft_rank.is_none_or(|cur| rank > cur) {
                                        best_light_shaft_rank = Some(rank);
                                        lights.light_shafts = Some(shafts);
                                    }
                                }
                                Err(e) => lights.errors.push(format!("{}:{path}: {e}", level.name)),
                            }
                        }
                    }
                    "Engine.LightShafts" if path.starts_with("TheWorld.PersistentLevel.") => {
                        if let Some((comp_idx, comp_path)) =
                            find_light_shaft_actor_component(defs.packages().get(package), index)
                            && seen_light_shaft_components.insert((package, comp_idx))
                        {
                            let is_light_level =
                                level.name.to_ascii_lowercase().ends_with("_light");
                            match read_light_shaft_component(
                                defs,
                                space,
                                package,
                                comp_idx,
                                index,
                                &level.name,
                                &comp_path,
                            ) {
                                Ok(shafts) => {
                                    let rank = (shafts.enabled, true, is_light_level);
                                    if best_light_shaft_rank.is_none_or(|cur| rank > cur) {
                                        best_light_shaft_rank = Some(rank);
                                        lights.light_shafts = Some(shafts);
                                    }
                                }
                                Err(e) => {
                                    lights.errors.push(format!("{}:{comp_path}: {e}", level.name))
                                }
                            }
                        }
                    }
                    "Engine.SkyLightComponent" if path.starts_with("TheWorld.PersistentLevel.") => {
                        lights.skies += 1;
                        // Prefer live standalone/toggleable SkyLightComponents over baked
                        // StaticLightCollectionActor children (e.g. Ice_Px's baked SkyLight_0_LC
                        // must not shadow Ice_Light's SkyLightToggleable_0), and prefer *_Light
                        // lighting sublevels on ties.
                        let is_standalone = !is_static_light_collection_class(&outer_class);
                        let is_light_level = level.name.to_ascii_lowercase().ends_with("_light");
                        let rank = (is_standalone, is_light_level);
                        if best_sky_rank.is_none_or(|cur| rank > cur) {
                            match read_sky(defs, space, package, index) {
                                Ok(Some(sky)) => {
                                    best_sky_rank = Some(rank);
                                    lights.sky = Some(SkyLight {
                                        path,
                                        level: level.name.clone(),
                                        ..sky
                                    });
                                }
                                Ok(None) => {}
                                Err(e) => lights.errors.push(format!("{}:{path}: {e}", level.name)),
                            }
                        }
                    }
                    "Engine.HeightFogComponent" if path.starts_with("TheWorld.PersistentLevel.") => {
                        let actor_disabled =
                            fog_actor_is_explicitly_disabled(defs, space, package, outer);
                        match read_height_fog_raw(defs, space, package, index) {
                            Ok(Some((fog, comp_enabled))) => {
                                let enabled = comp_enabled && !actor_disabled;
                                let full_fog = HeightFog {
                                    path,
                                    level: level.name.clone(),
                                    ..fog
                                };
                                if enabled {
                                    collected_fogs.push(full_fog);
                                } else if is_persistent_level {
                                    persistent_disabled_fogs.push((package, index, outer, full_fog));
                                }
                            }
                            Ok(None) => {}
                            Err(e) => lights.errors.push(format!("{}:{path}: {e}", level.name)),
                        }
                    }
                    "Engine.SeqAct_Toggle" | "Engine.SeqAct_Interp"
                        if is_persistent_level && path.starts_with("TheWorld.PersistentLevel.") =>
                    {
                        persistent_has_kismet_toggle = true;
                        let pkg = defs.packages().get(package);
                        collect_kismet_height_fog_refs(
                            pkg,
                            package,
                            index,
                            &mut persistent_kismet_fog_targets,
                        );
                    }
                    "Engine.SeqVar_Object"
                        if is_persistent_level && path.starts_with("TheWorld.PersistentLevel.") =>
                    {
                        let pkg = defs.packages().get(package);
                        collect_kismet_height_fog_refs(
                            pkg,
                            package,
                            index,
                            &mut persistent_kismet_fog_targets,
                        );
                    }
                    "Engine.ExponentialHeightFogComponent" if path.starts_with("TheWorld.PersistentLevel.") => {
                        // Strictly honor bEnabled on both the owning ExponentialHeightFog actor
                        // and its ExponentialHeightFogComponent (bEnabled = False on all 3 maps
                        // in ORACLE-LIVE-3).
                        if fog_actor_is_explicitly_disabled(defs, space, package, outer) {
                            continue;
                        }
                        match read_exponential_height_fog(defs, space, package, index) {
                            Ok(Some(fog)) => {
                                collected_fogs.push(HeightFog {
                                    path,
                                    level: level.name.clone(),
                                    ..fog
                                });
                            }
                            Ok(None) => {}
                            Err(e) => lights.errors.push(format!("{}:{path}: {e}", level.name)),
                        }
                    }
                    _ if is_static_light_collection_class(&class) && is_placed_level_path(&path) => {
                        match read_light_collection(
                            defs,
                            space,
                            package,
                            index,
                            &level.name,
                            &mut seen_light_components,
                        ) {
                            Ok(found) => lights.dynamic_lights.extend(found),
                            Err(e) => lights.errors.push(format!("{}:{path}: {e}", level.name)),
                        }
                    }
                    _ if is_placed_level_path(&path) && actor_light_kind(&class).is_some() => {
                        if let Some(actor_kind) = actor_light_kind(&class) {
                            let static_baked = actor_light_is_static_baked(&class);
                            match read_placed_light_actor(
                                defs,
                                space,
                                package,
                                index,
                                actor_kind,
                                static_baked,
                                &level.name,
                                &mut seen_light_components,
                            ) {
                                Ok(Some(light)) => lights.dynamic_lights.push(light),
                                Ok(None) => {}
                                Err(e) => lights.errors.push(format!("{}:{path}: {e}", level.name)),
                            }
                        }
                    }
                    _ if is_placed_level_path(&path)
                        && !is_static_light_collection_class(&outer_class)
                        && component_light_kind(&class).is_some() =>
                    {
                        if let Some(kind) = component_light_kind(&class)
                            && seen_light_components.insert((package, index))
                        {
                            let static_baked = actor_light_is_static_baked(&outer_class);
                            match read_standalone_light(
                                defs,
                                space,
                                package,
                                index,
                                outer,
                                kind,
                                static_baked,
                                &level.name,
                                &path,
                            ) {
                                Ok(Some(light)) => lights.dynamic_lights.push(light),
                                Ok(None) => {}
                                Err(e) => lights.errors.push(format!("{}:{path}: {e}", level.name)),
                            }
                        }
                    }
                    "Engine.PostProcessVolume" if path.starts_with("TheWorld.PersistentLevel.") => {
                        match read_post_process_volume(defs, space, scene, package, index, &level.name, &path) {
                            Ok(Some((pp, bounded))) => {
                                lights.post_process_volumes.push(pp);
                                if let Some(bvol) = bounded {
                                    lights.bounded_post_process_volumes.push(bvol);
                                }
                            }
                            Ok(None) => {}
                            Err(e) => lights.errors.push(format!("{}:{path}: {e}", level.name)),
                        }
                    }
                    _ if path.starts_with("TheWorld.PersistentLevel.")
                        && matches!(
                            class.rsplit('.').next(),
                            Some("WorldInfo" | "WillowWorldInfo")
                        ) =>
                    {
                        if world_info_pp.as_ref().is_none_or(|cur| !cur.has_explicit_settings) {
                            match read_world_info_post_process(defs, space, scene, package, index, &level.name, &path) {
                                Ok(Some(pp)) => {
                                    if world_info_pp.is_none() || pp.has_explicit_settings {
                                        world_info_pp = Some(pp);
                                    }
                                }
                                Ok(None) => {}
                                Err(e) => lights.errors.push(format!("{}:{path}: {e}", level.name)),
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        // Keep persistent-level Kismet-referenced disabled HeightFogComponents tagged with
        // `kismet_activated = true` for backwards compatibility with legacy tests; exact BL2
        // rendering uses `SceneLights::active_height_fogs()` which strictly requires `bEnabled = true`
        // (`!kismet_activated`, matching ORACLE-LIVE-3 & RE-PIXEL-A where Glacial_P.HeightFog_0 is
        // statically disabled at map load).
        for (pkg, comp_idx, outer_idx, mut fog) in persistent_disabled_fogs {
            let referenced = persistent_kismet_fog_targets.contains(&(pkg, comp_idx))
                || (outer_idx > 0 && persistent_kismet_fog_targets.contains(&(pkg, outer_idx)));
            if referenced && persistent_has_kismet_toggle {
                fog.kismet_activated = true;
                collected_fogs.push(fog);
            }
        }
        collected_fogs.sort_by(|a, b| {
            a.start_distance
                .total_cmp(&b.start_distance)
                .then_with(|| b.density.total_cmp(&a.density))
                .then_with(|| a.level.cmp(&b.level))
                .then_with(|| a.path.cmp(&b.path))
        });
        collected_fogs.truncate(MAX_HEIGHT_FOG_LAYERS);
        lights.height_fog = collected_fogs.first().cloned();
        lights.height_fogs = collected_fogs;
        lights.world_info_post_process = world_info_pp.clone();
        lights.post_process = select_global_post_process(world_info_pp, &lights.post_process_volumes);
        if let Some((cycle, extended)) =
            crate::daynight::DayNightCycle::extract_with_extended(defs, space, scene)
        {
            lights.day_night = Some(cycle);
            lights.day_night_extended = Some(extended);
            lights.celestial_sky = lights.initial_celestial_sky_for_map(&scene.map);
        }
        let init_ext_sample = lights.day_night.as_ref().map(|c| {
            let init_t = c.initial_time_for_map(&scene.map);
            match lights.day_night_extended.as_ref() {
                Some(ext) => c.sample_extended_at(ext, init_t),
                None => c.sample_extended_at(&crate::daynight::DayNightExtendedCurves::default(), init_t),
            }
        });
        if let Some(ext_sample) = init_ext_sample {
            if crate::daynight::should_apply_initial_on_load(&scene.map) {
                crate::daynight::apply_daynight_extended_sample(&mut lights, &ext_sample);
            } else {
                // Maps not opted into initial Day/Night application keep their static sun/sky/fog
                // while still receiving Matinee TimeOfDay lightmap tint & Mat_SkyTimeOfDay_Master
                // parameters.
                if let Some(rgb) = ext_sample.sun_tod_diffuse_color.filter(|c| c.iter().all(|v| v.is_finite() && *v >= 0.0)) {
                    lights.sun_tod.tod_diffuse_color = rgb;
                }
                if let Some(b) = ext_sample.sun_tod_diffuse_brightness.filter(|v| v.is_finite() && *v >= 0.0) {
                    lights.sun_tod.tod_diffuse_brightness = b;
                }
                if let Some(rgb) = ext_sample.sun_tod_specular_color.filter(|c| c.iter().all(|v| v.is_finite() && *v >= 0.0)) {
                    lights.sun_tod.tod_specular_color = rgb;
                }
                if let Some(b) = ext_sample.sun_tod_specular_brightness.filter(|v| v.is_finite() && *v >= 0.0) {
                    lights.sun_tod.tod_specular_brightness = b;
                }
                lights.sky_matinee = Some(SkyMatineeParams {
                    sky_brightness: ext_sample.sky_brightness.filter(|v| v.is_finite() && *v >= 0.0),
                    cloud_brightness: ext_sample.cloud_brightness.filter(|v| v.is_finite() && *v >= 0.0),
                    cloud_cap_opacity: ext_sample.cloud_cap_opacity.filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0)),
                    sun_spot_brightness: ext_sample.sun_spot_brightness.filter(|v| v.is_finite() && *v >= 0.0),
                    enable_aurora: ext_sample.enable_aurora.filter(|v| v.is_finite() && *v >= 0.0),
                    sky_time_of_day: ext_sample.base.sky_time_of_day.filter(|v| v.is_finite()),
                });
            }
        }
        lights
    }

    /// Evaluates the effective [`PostProcessSettings`] for camera world position `eye` (uu) using
    /// UE3 `PostProcessVolume` priority stacking (**UNVERIFIED** host blending model):
    ///
    /// - Starts from `WorldInfo.DefaultPostProcessSettings` (falling back to `self.post_process`
    ///   when no explicit `WorldInfo` or active volume applies, or [`PostProcessSettings::default`]).
    /// - Stacks every enabled unbound volume (`b_unbound == true`, weight `1.0`) and every enabled
    ///   bounded volume containing `eye` or within its `blend_radius_uu` (`weight_at(eye) > 0.0`)
    ///   in ascending `Priority` order (higher priority overrides lower priority; equal priorities
    ///   break deterministically by source path then index).
    /// - Non-finite `eye` safely skips bounded containment and returns the global/unbound fallback.
    pub fn post_process_for_camera(&self, eye: [f32; 3]) -> PostProcessSettings {
        let eye_finite = eye.iter().all(|c| c.is_finite());

        // Collect all active enabled volumes: unbound (weight 1.0) + bounded with positive spatial weight.
        let mut active: Vec<(usize, f32, PostProcessOverrideMask, &PostProcessSettings)> = Vec::new();
        for (idx, vol) in self.post_process_volumes.iter().enumerate() {
            if vol.b_unbound {
                // Unbound PostProcessVolumes stored in `post_process_volumes` only override
                // `tonemapper_scale` / `colorize` / `rim_shader_color` when they carry non-default
                // authored values (mirroring `PostProcessOverrideMask::ue3_defaults()`), so an
                // unbound grading volume never clobbers explicit `WorldInfo` exposure or colorize
                // with neutral CDO defaults (**UNVERIFIED** host stacking guard).
                let mut mask = PostProcessOverrideMask::ue3_defaults();
                // Unset (`0.0`) or neutral CDO (`1.0`) unbound grading volumes must NOT clobber
                // inherited `WorldInfo` exposure (e.g. Sanctuary `1.5`).
                mask.tonemapper_scale =
                    vol.tonemapper_scale > 1e-4 && (vol.tonemapper_scale - 1.0).abs() > 1e-4;
                mask.colorize = vol.colorize.iter().any(|&c| (c - 1.0).abs() > 1e-4);
                mask.rim_shader_color = vol.rim_shader_color.is_some();
                mask.color_grading_lut = vol.color_grading_lut.is_some();
                mask.bloom_screen_blend_threshold =
                    (vol.bloom_screen_blend_threshold - DEFAULT_BLOOM_SCREEN_BLEND_THRESHOLD).abs()
                        > 1e-4;
                mask.enable_dof = vol.enable_dof;
                mask.dof_focus_distance = vol.dof_focus_distance > 0.0;
                mask.dof_focus_inner_radius = (vol.dof_focus_inner_radius - 2000.0).abs() > 1e-4;
                mask.dof_falloff_exponent = (vol.dof_falloff_exponent - 4.0).abs() > 1e-4;
                mask.dof_max_near_blur_amount = vol.dof_max_near_blur_amount > 0.0;
                mask.dof_max_far_blur_amount = vol.dof_max_far_blur_amount > 0.0;
                mask.dof_blur_kernel_size = (vol.dof_blur_kernel_size - 16.0).abs() > 1e-4;
                active.push((idx, 1.0, mask, vol));
            }
        }
        let unbound_offset = self.post_process_volumes.len();
        if eye_finite {
            for (idx, bvol) in self.bounded_post_process_volumes.iter().enumerate() {
                let w = bvol.weight_at(eye);
                if w > 0.0 {
                    active.push((unbound_offset + idx, w, bvol.override_mask, &bvol.settings));
                }
            }
        }

        let explicit_wi = self
            .world_info_post_process
            .as_ref()
            .filter(|wi| wi.has_explicit_settings);

        if active.is_empty() {
            return explicit_wi
                .or(self.post_process.as_ref())
                .or(self.world_info_post_process.as_ref())
                .map(PostProcessSettings::sanitized)
                .unwrap_or_default();
        }

        // Start from WorldInfo default (inheriting any WorldInfo LUT), or default when absent.
        let mut blended = self
            .world_info_post_process
            .as_ref()
            .or_else(|| {
                self.post_process
                    .as_ref()
                    .filter(|pp| pp.b_unbound && pp.has_explicit_settings)
            })
            .map(PostProcessSettings::sanitized)
            .unwrap_or_default();

        active.sort_by(|a, b| {
            let pa = if a.3.priority.is_finite() { a.3.priority } else { 0.0 };
            let pb = if b.3.priority.is_finite() { b.3.priority } else { 0.0 };
            pa.total_cmp(&pb)
                .then_with(|| a.3.source.cmp(&b.3.source))
                .then_with(|| a.0.cmp(&b.0))
        });

        for (_, weight, mask, settings) in active {
            blended = blend_post_process_masked(&blended, settings, mask, weight);
        }
        blended.sanitized()
    }

    /// Evaluates the initial [`crate::daynight::CelestialSkyState`] (aurora borealis intensity,
    /// twilight starfield visibility, sunlit cloud brightness, and solar horizon scatter glow) for
    /// `map_name` from the decoded cooked `day_night` + `day_night_extended` Matinee curves at
    /// `initial_time_for_map(map_name)` (**UNVERIFIED** host visual calibration).
    pub fn initial_celestial_sky_for_map(
        &self,
        map_name: &str,
    ) -> Option<crate::daynight::CelestialSkyState> {
        let cycle = self.day_night.as_ref()?;
        let init_t = cycle.initial_time_for_map(map_name);
        let preset = crate::daynight::PandoraSkyPreset::for_map(map_name);
        if let Some(ext) = self.day_night_extended.as_ref() {
            let (_, _, celestial) = cycle.sample_celestial_extended_at(ext, preset, init_t, 0.0);
            Some(celestial)
        } else {
            let empty = crate::daynight::DayNightExtendedCurves::default();
            let (_, _, celestial) =
                cycle.sample_celestial_extended_at(&empty, preset, init_t, 0.0);
            Some(celestial)
        }
    }

    /// Evaluates the full extended Day/Night Matinee snapshot (core 12 tracks + Sanctuary extended
    /// sky/cloud/aurora/moon/exponential-fog/building-lights tracks) at `time_sec`, if this scene
    /// decoded a [`crate::daynight::DayNightCycle`].
    pub fn sample_day_night_extended(
        &self,
        time_sec: f32,
    ) -> Option<crate::daynight::DayNightExtendedSample> {
        let cycle = self.day_night.as_ref()?;
        if let Some(ext) = self.day_night_extended.as_ref() {
            Some(cycle.sample_extended_at(ext, time_sec))
        } else {
            let empty = crate::daynight::DayNightExtendedCurves::default();
            Some(cycle.sample_extended_at(&empty, time_sec))
        }
    }

    /// Applies an evaluated Pandoran biome atmosphere ([`crate::daynight::PandoraLightingSample`])
    /// and celestial sky-layer state ([`crate::daynight::CelestialSkyState`]) onto this scene's
    /// directional sun (blending smoothly into Elpis night moonlight fill when the sun sets),
    /// hemisphere sky light (enforcing readable night ambient floors), and non-Kismet height fog
    /// (preserving fog safety invariants and leaving `dynamic_lights` and Kismet-activated fog
    /// strictly untouched; **UNVERIFIED**).
    pub fn apply_celestial_sky(
        &mut self,
        atmosphere: &crate::daynight::PandoraLightingSample,
        celestial: &crate::daynight::CelestialSkyState,
    ) {
        self.day_night_applied = true;
        self.celestial_sky = Some(*celestial);

        if let Some(sun) = self.sun.as_mut() {
            let (eff_dir, eff_color, eff_brightness) =
                celestial.effective_directional_light(atmosphere.sun_color, atmosphere.sun_brightness);
            sun.color = eff_color;
            sun.brightness = eff_brightness;
            sun.rotation = frame::direction_to_rotator([-eff_dir[0], -eff_dir[1], -eff_dir[2]]);
        }

        if let Some(sky) = self.sky.as_mut() {
            sky.color = atmosphere.sky_upper_color;
            sky.brightness = atmosphere.sky_upper_brightness;
            sky.lower_color = atmosphere.sky_lower_color;
            sky.lower_brightness = atmosphere.sky_lower_brightness;
            enforce_night_ambient_floor(sky, atmosphere);
        }

        apply_celestial_fog_modulation(self, atmosphere, false, false);
    }

    /// Modulates this scene in-place at Pandoran 24-hour clock `hour_0_to_24` and real-time clock
    /// `elapsed_sec` for biome `preset` (combining smooth C1 cooked [`crate::daynight::DayNightCycle`]
    /// tracks when present with Elpis moonlight directional fill, readable night ambient floors,
    /// scrolling cloud UVs, and Helios H-station orbital state; **UNVERIFIED**).
    ///
    /// Strictly preserves `self.dynamic_lights` (baked & runtime point/spot lights) and any
    /// `kismet_activated == true` persistent height fog layers.
    pub fn apply_daynight_celestial_at_hour(
        &mut self,
        preset: crate::daynight::PandoraSkyPreset,
        hour_0_to_24: f32,
        elapsed_sec: f64,
    ) -> crate::daynight::CelestialSkyState {
        let atmosphere = crate::daynight::evaluate_pandora_lighting(preset, hour_0_to_24);
        let celestial = crate::daynight::CelestialSkyState::from_atmosphere(&atmosphere, elapsed_sec);

        if let Some(cycle) = self.day_night.clone() {
            let frac = crate::daynight::hour_to_cycle_fraction(atmosphere.hour);
            let cycle_time = cycle.sanitized_duration() * frac;
            self.apply_cooked_cycle_with_celestial(&cycle, cycle_time, &atmosphere, &celestial);
        } else {
            self.apply_celestial_sky(&atmosphere, &celestial);
        }
        celestial
    }

    /// Modulates this scene in-place at cooked Matinee `time_sec` and real-time clock `elapsed_sec`
    /// for biome `preset` (**UNVERIFIED**).
    ///
    /// When `self.day_night` is `Some`, evaluates smooth C1 cooked tracks and maps `normalized_time`
    /// onto the 24-hour Pandoran clock (`0.0 -> 12.0h` midday, `0.36 -> 20.64h` twilight,
    /// `0.50 -> 0.0h` midnight); otherwise maps `time_sec` over
    /// [`crate::daynight::DEFAULT_PANDORA_DAY_REAL_SECONDS`]. Strictly preserves
    /// `self.dynamic_lights` and Kismet-activated persistent fog layers.
    pub fn apply_daynight_celestial_at_cycle_time(
        &mut self,
        preset: crate::daynight::PandoraSkyPreset,
        time_sec: f32,
        elapsed_sec: f64,
    ) -> crate::daynight::CelestialSkyState {
        if let Some(cycle) = self.day_night.clone() {
            let (sample, atmosphere, celestial) = if let Some(ext) = self.day_night_extended.as_ref()
                && ext.track_count() > 0
            {
                let (ext_sample, atmo, cel) =
                    cycle.sample_celestial_extended_at(ext, preset, time_sec, elapsed_sec);
                (ext_sample.base, atmo, cel)
            } else {
                cycle.sample_celestial_at(preset, time_sec, elapsed_sec)
            };
            self.apply_cooked_sample_with_celestial(&cycle, &sample, time_sec, &atmosphere, &celestial);
            celestial
        } else {
            let safe_t = if time_sec.is_finite() { time_sec } else { 0.0 };
            let frac = (f64::from(safe_t)
                / f64::from(crate::daynight::DEFAULT_PANDORA_DAY_REAL_SECONDS))
            .rem_euclid(1.0) as f32;
            let hour = crate::daynight::cycle_fraction_to_hour(frac);
            let atmosphere = crate::daynight::evaluate_pandora_lighting(preset, hour);
            let celestial =
                crate::daynight::CelestialSkyState::from_atmosphere(&atmosphere, elapsed_sec);
            self.apply_celestial_sky(&atmosphere, &celestial);
            celestial
        }
    }

    /// Non-mutating counterpart of [`Self::apply_daynight_celestial_at_hour`]: returns a modulated
    /// clone paired with the evaluated [`crate::daynight::CelestialSkyState`] without mutating `self`
    /// (`base_lights` remains immutable; **UNVERIFIED**).
    pub fn modulated_with_celestial_at_hour(
        &self,
        preset: crate::daynight::PandoraSkyPreset,
        hour_0_to_24: f32,
        elapsed_sec: f64,
    ) -> (SceneLights, crate::daynight::CelestialSkyState) {
        let mut out = self.clone();
        let celestial = out.apply_daynight_celestial_at_hour(preset, hour_0_to_24, elapsed_sec);
        (out, celestial)
    }

    /// Non-mutating counterpart of [`Self::apply_daynight_celestial_at_cycle_time`]: returns a
    /// modulated clone paired with the evaluated [`crate::daynight::CelestialSkyState`] without
    /// mutating `self` (`base_lights` remains immutable; **UNVERIFIED**).
    pub fn modulated_with_daynight_and_celestial(
        &self,
        preset: crate::daynight::PandoraSkyPreset,
        time_sec: f32,
        elapsed_sec: f64,
    ) -> (SceneLights, crate::daynight::CelestialSkyState) {
        let mut out = self.clone();
        let celestial =
            out.apply_daynight_celestial_at_cycle_time(preset, time_sec, elapsed_sec);
        (out, celestial)
    }

    fn apply_cooked_cycle_with_celestial(
        &mut self,
        cycle: &crate::daynight::DayNightCycle,
        cycle_time: f32,
        atmosphere: &crate::daynight::PandoraLightingSample,
        celestial: &crate::daynight::CelestialSkyState,
    ) {
        let sample = cycle.sample_smooth_at(cycle_time);
        self.apply_cooked_sample_with_celestial(cycle, &sample, cycle_time, atmosphere, celestial);
    }

    fn apply_cooked_sample_with_celestial(
        &mut self,
        cycle: &crate::daynight::DayNightCycle,
        sample: &crate::daynight::DayNightSample,
        cycle_time: f32,
        atmosphere: &crate::daynight::PandoraLightingSample,
        celestial: &crate::daynight::CelestialSkyState,
    ) {
        if let Some(ext) = self.day_night_extended.clone()
            && ext.track_count() > 0
        {
            let mut ext_sample = cycle.sample_extended_at(&ext, cycle_time);
            ext_sample.base = *sample;
            crate::daynight::apply_daynight_extended_sample(self, &ext_sample);
        } else {
            crate::daynight::apply_daynight_sample(self, sample);
        }

        self.day_night_applied = true;
        self.celestial_sky = Some(*celestial);

        if let Some(sun) = self.sun.as_mut() {
            let base_sun_color = if sample.sun_color.is_some() {
                sun.color
            } else {
                atmosphere.sun_color
            };
            let base_sun_brightness = if sample.sun_brightness.is_some() {
                sun.brightness
            } else {
                atmosphere.sun_brightness
            };
            let (eff_dir, eff_color, eff_brightness) =
                celestial.effective_directional_light(base_sun_color, base_sun_brightness);
            sun.color = eff_color;
            sun.brightness = eff_brightness;
            sun.rotation = frame::direction_to_rotator([-eff_dir[0], -eff_dir[1], -eff_dir[2]]);
        }

        if let Some(sky) = self.sky.as_mut() {
            if sample.sky_upper_color.is_none() {
                sky.color = atmosphere.sky_upper_color;
            }
            if sample.sky_upper_brightness.is_none() {
                sky.brightness = atmosphere.sky_upper_brightness;
            }
            if sample.sky_lower_color.is_none() {
                sky.lower_color = atmosphere.sky_lower_color;
            }
            if sample.sky_lower_brightness.is_none() {
                sky.lower_brightness = atmosphere.sky_lower_brightness;
            }
            enforce_night_ambient_floor(sky, atmosphere);
        }

        apply_celestial_fog_modulation(
            self,
            atmosphere,
            sample.fog_color.is_some(),
            sample.fog_density.is_some(),
        );
    }
}

/// Enforces a minimum readable night-time hemisphere ambient floor on `sky` so shadowed geometry
/// never collapses to pitch-black `[0.0, 0.0, 0.0]` (**UNVERIFIED** host readability safeguard).
fn enforce_night_ambient_floor(
    sky: &mut SkyLight,
    atmosphere: &crate::daynight::PandoraLightingSample,
) {
    if !sky.brightness.is_finite() || sky.brightness < crate::daynight::MIN_NIGHT_SKY_UPPER_BRIGHTNESS {
        sky.brightness = crate::daynight::MIN_NIGHT_SKY_UPPER_BRIGHTNESS;
    }
    if !sky.lower_brightness.is_finite()
        || sky.lower_brightness < crate::daynight::MIN_NIGHT_SKY_LOWER_BRIGHTNESS
    {
        sky.lower_brightness = crate::daynight::MIN_NIGHT_SKY_LOWER_BRIGHTNESS;
    }
    for c in 0..3 {
        let upper_floor = (atmosphere.sky_upper_color[c] * 0.35)
            .max(crate::daynight::MIN_NIGHT_AMBIENT_COLOR_FLOOR);
        if !sky.color[c].is_finite() || sky.color[c] < upper_floor {
            sky.color[c] = upper_floor;
        }
        let lower_floor = (atmosphere.sky_lower_color[c] * 0.35)
            .max(crate::daynight::MIN_NIGHT_AMBIENT_COLOR_FLOOR);
        if !sky.lower_color[c].is_finite() || sky.lower_color[c] < lower_floor {
            sky.lower_color[c] = lower_floor;
        }
    }
}

/// Modulates non-Kismet height fog from `atmosphere` and enforces fog safety invariants while
/// leaving any `kismet_activated == true` persistent fog layer strictly untouched (**UNVERIFIED**).
fn apply_celestial_fog_modulation(
    lights: &mut SceneLights,
    atmosphere: &crate::daynight::PandoraLightingSample,
    has_cooked_fog_color: bool,
    has_cooked_fog_density: bool,
) {
    let apply_one = |hf: &mut HeightFog| {
        if !has_cooked_fog_color
            && atmosphere.fog_color_tint.iter().all(|c| c.is_finite())
        {
            hf.color = [
                atmosphere.fog_color_tint[0].max(0.0),
                atmosphere.fog_color_tint[1].max(0.0),
                atmosphere.fog_color_tint[2].max(0.0),
            ];
        }
        if !has_cooked_fog_density
            && atmosphere.fog_density_scale.is_finite()
            && atmosphere.fog_density_scale > 0.0
            && hf.density.is_finite()
            && hf.density > 0.0
        {
            let scale = atmosphere.fog_density_scale.clamp(0.5, 2.0);
            hf.density = (hf.density * scale).clamp(1.0e-7, 0.25);
        }
        sanitize_height_fog_invariants(hf);
    };

    if !lights.height_fogs.is_empty() {
        let target_idx = crate::daynight::target_height_fog_index(&lights.height_fogs).or_else(|| {
            lights
                .height_fogs
                .iter()
                .position(|hf| !hf.kismet_activated)
        });
        if let Some(idx) = target_idx
            && let Some(hf) = lights.height_fogs.get_mut(idx)
        {
            apply_one(hf);
        }
        lights.height_fog = lights.height_fogs.first().cloned();
    } else if let Some(hf) = lights.height_fog.as_mut()
        && !hf.kismet_activated
    {
        apply_one(hf);
    }
}

/// Guarantees finite, physically safe height-fog fields on a non-Kismet layer (`density > 0`,
/// `start_distance >= 0`, `extinction_distance >= start_distance`, `max_opacity` in `[0.0, 1.0]`).
fn sanitize_height_fog_invariants(hf: &mut HeightFog) {
    for c in &mut hf.color {
        if !c.is_finite() || *c < 0.0 {
            *c = 0.0;
        }
    }
    if !hf.brightness.is_finite() || hf.brightness < 0.0 {
        hf.brightness = 0.0;
    }
    if !hf.density.is_finite() || hf.density <= 0.0 {
        hf.density = 1.0e-6;
    } else if hf.density > 0.25 {
        hf.density = 0.25;
    }
    if !hf.start_distance.is_finite() || hf.start_distance < 0.0 {
        hf.start_distance = 0.0;
    }
    if !hf.extinction_distance.is_finite() || hf.extinction_distance < hf.start_distance {
        hf.extinction_distance = 100_000.0_f32.max(hf.start_distance);
    }
    if let Some(op) = hf.max_opacity.as_mut() {
        *op = if op.is_finite() { op.clamp(0.0, 1.0) } else { 1.0 };
    }
    if let Some(falloff) = hf.height_falloff.as_mut()
        && (!falloff.is_finite() || *falloff < 0.0)
    {
        *falloff = 0.0;
    }
    if let Some(opp_color) = hf.opposite_color.as_mut() {
        *opp_color = sanitize_fog_rgb(*opp_color);
    }
    if let Some(opp_brightness) = hf.opposite_brightness.as_mut()
        && (!opp_brightness.is_finite() || *opp_brightness < 0.0)
    {
        *opp_brightness = 0.0;
    }
    if let Some(angle) = hf.light_terminator_angle.as_mut() {
        *angle = if angle.is_finite() {
            angle.clamp(0.0, 180.0)
        } else {
            HeightFog::DEFAULT_LIGHT_TERMINATOR_ANGLE_DEG
        };
    }
}

/// Decoded properties of a `DominantDirectionalLight` + `DominantDirectionalLightComponent`.
struct SunRead {
    rotation: Rotator,
    color: [f32; 3],
    brightness: f32,
    tags_at: usize,
    light_guid: Option<[i32; 4]>,
    dominant_lightmass_brightness: f32,
    tod_diffuse_color: [f32; 3],
    tod_diffuse_brightness: f32,
    tod_specular_color: [f32; 3],
    tod_specular_brightness: f32,
    light_source_angle: f32,
    shadow_exponent: f32,
    light_shafts: Option<LightShaftSettings>,
}

/// The directional light actor `index`'s rotation, and its component's linear colour, brightness,
/// Time-of-Day lightmap parameters, `LightmassSettings`, and tag start.
fn read_sun(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    package: u32,
    index: i32,
) -> Result<SunRead, String> {
    let rotation = if let Ok(actor) =
        defs.load_export(space, package, index, PropertyPrefix::PlacedActor)
    {
        read_rotator(space, actor, "Rotation")?
    } else {
        let pkg = defs.packages().get(package);
        let tagged =
            props::read_tagged(pkg, index, PropertyPrefix::PlacedActor.bytes(), &NoArrayTypes)
                .map_err(|e| e.to_string())?;
        tagged
            .entries
            .iter()
            .find_map(|e| match (e.name.as_str(), &e.value) {
                ("Rotation", PropValue::Struct { fields, .. }) => {
                    Some(tagged_rotator_fields(fields))
                }
                _ => None,
            })
            .unwrap_or_default()
    };
    let pkg = defs.packages().get(package);
    let component = (1..=i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX))
        .find(|&i| {
            pkg.object(i).is_ok_and(|e| e.outer == index)
                && pkg
                    .object(i)
                    .ok()
                    .and_then(|e| pkg.path_of(e.class).ok())
                    .as_deref()
                    == Some("Engine.DominantDirectionalLightComponent")
        })
        .ok_or("no DominantDirectionalLightComponent inside the actor")?;
    let (tags_at, entries) = anchored_tags(
        pkg,
        component,
        DIRECTIONAL_ANCHOR,
        &["Brightness", "LightColor"],
    )?;
    let brightness = entries
        .iter()
        .find_map(|e| match (e.name.as_str(), &e.value) {
            ("Brightness", PropValue::Float(f)) => Some(*f),
            _ => None,
        })
        .ok_or("Brightness is not a float")?;
    let color = entries
        .iter()
        .find_map(|e| match (e.name.as_str(), &e.value) {
            ("LightColor", PropValue::Struct { fields, .. }) => color_fields(fields),
            _ => None,
        })
        .ok_or("LightColor is not a colour")?;
    let light_guid = crate::lightmap::guid_of(&entries, "LightGuid");
    let dominant_lightmass_brightness = entries
        .iter()
        .find_map(|e| match (e.name.as_str(), &e.value) {
            ("DominantLightmassBrightness", PropValue::Float(f)) if f.is_finite() => Some(*f),
            _ => None,
        })
        .unwrap_or(1.0);
    let tod_diffuse_color = entries
        .iter()
        .find_map(|e| match (e.name.as_str(), &e.value) {
            ("TimeOfDayDiffuseColor", PropValue::Struct { fields, .. }) => {
                tagged_color_fields(fields)
            }
            _ => None,
        })
        .unwrap_or([1.0, 1.0, 1.0]);
    let tod_diffuse_brightness = entries
        .iter()
        .find_map(|e| match (e.name.as_str(), &e.value) {
            ("TimeOfDayDiffuseBrightness", PropValue::Float(f)) if f.is_finite() && *f >= 0.0 => {
                Some(*f)
            }
            _ => None,
        })
        .unwrap_or(0.2);
    let tod_specular_color = entries
        .iter()
        .find_map(|e| match (e.name.as_str(), &e.value) {
            ("TimeOfDaySpecularColor", PropValue::Struct { fields, .. }) => {
                tagged_color_fields(fields)
            }
            _ => None,
        })
        .unwrap_or([1.0, 1.0, 1.0]);
    let tod_specular_brightness = entries
        .iter()
        .find_map(|e| match (e.name.as_str(), &e.value) {
            ("TimeOfDaySpecularBrightness", PropValue::Float(f)) if f.is_finite() && *f >= 0.0 => {
                Some(*f)
            }
            _ => None,
        })
        .unwrap_or(0.2);
    let mut light_source_angle = DEFAULT_SDF_LIGHT_SOURCE_ANGLE;
    let mut shadow_exponent = DEFAULT_SDF_SHADOW_EXPONENT;
    let mut explicit_angle = false;
    let mut penumbra_fallback: Option<f32> = None;
    if let Some(lm_fields) = entries.iter().find_map(|e| match (e.name.as_str(), &e.value) {
        ("LightmassSettings", PropValue::Struct { fields, .. }) => Some(fields.as_slice()),
        _ => None,
    }) {
        for f in lm_fields {
            match (f.name.as_str(), &f.value) {
                ("LightSourceAngle", PropValue::Float(v)) if v.is_finite() && *v >= 0.0 => {
                    light_source_angle = *v;
                    explicit_angle = true;
                }
                ("ShadowExponent", PropValue::Float(v)) if v.is_finite() && *v > 0.0 => {
                    shadow_exponent = *v;
                }
                ("DistanceFieldPenumbraSize", PropValue::Float(v))
                    if v.is_finite() && *v > 0.0 =>
                {
                    // Optional fallback if a package serializes penumbra size directly without
                    // LightSourceAngle (**UNVERIFIED**).
                    penumbra_fallback = Some(*v);
                }
                _ => {}
            }
        }
    }
    if !explicit_angle
        && let Some(p) = penumbra_fallback
    {
        let derived_angle = p.clamp(MIN_SDF_PENUMBRA_SIZE, MAX_SDF_PENUMBRA_SIZE) * 3.0;
        if derived_angle.is_finite() && derived_angle >= 0.0 {
            light_source_angle = derived_angle;
        }
    }
    let light_shafts = read_directional_light_shafts(&entries, rotation);
    Ok(SunRead {
        rotation,
        color: linear_color(color),
        brightness,
        tags_at,
        light_guid,
        dominant_lightmass_brightness,
        tod_diffuse_color,
        tod_diffuse_brightness,
        tod_specular_color,
        tod_specular_brightness,
        light_source_angle,
        shadow_exponent,
        light_shafts,
    })
}

/// Extracts optional volumetric light-shaft settings from a directional light component's tagged
/// properties when `bEnableLightShafts` or `bRenderLightShafts` is enabled (`true`).
fn read_directional_light_shafts(
    entries: &[PropEntry],
    rotation: Rotator,
) -> Option<LightShaftSettings> {
    let mut b_enable: Option<bool> = None;
    let mut b_render: Option<bool> = None;
    let mut out = LightShaftSettings {
        enabled: false,
        rotation: Some(rotation),
        ..Default::default()
    };
    for e in entries {
        match (e.name.as_str(), &e.value) {
            ("bEnableLightShafts", PropValue::Bool(b)) => b_enable = Some(*b),
            ("bRenderLightShafts", PropValue::Bool(b)) => b_render = Some(*b),
            ("OcclusionDepthRange", PropValue::Float(f)) if f.is_finite() => {
                out.occlusion_depth_range = *f;
            }
            ("BloomScale", PropValue::Float(f)) if f.is_finite() => {
                out.bloom_scale = *f;
            }
            ("BloomTint", PropValue::Struct { fields, .. }) => {
                if let Some(rgb) = color_fields(fields) {
                    out.bloom_tint_rgb = linear_color(rgb);
                    out.bloom_tint_srgb = Some(rgb);
                } else if let Some(rgb) = tagged_color_or_vec3_fields(fields) {
                    out.bloom_tint_rgb = rgb;
                    out.bloom_tint_srgb = None;
                }
            }
            ("RadialBlurPercent", PropValue::Float(f)) if f.is_finite() => {
                out.radial_blur_percent = *f;
            }
            ("OcclusionMaskDarkness", PropValue::Float(f)) if f.is_finite() => {
                out.occlusion_mask_darkness = *f;
            }
            _ => {}
        }
    }
    let enabled = b_enable.unwrap_or(false) || b_render.unwrap_or(false);
    if !enabled {
        return None;
    }
    out.enabled = true;
    Some(out.sanitized())
}

/// Resolves the `Engine.LightShaftComponent` referenced by a placed `Engine.LightShafts` actor's
/// `LightComponent` property (for cases where the component export was not already visited via
/// its `outer`).
fn find_light_shaft_actor_component(pkg: &Package, actor_index: i32) -> Option<(i32, String)> {
    let tagged =
        props::read_tagged(pkg, actor_index, PropertyPrefix::PlacedActor.bytes(), &NoArrayTypes)
            .ok()?;
    let comp_idx = tagged.entries.iter().find_map(|e| match (e.name.as_str(), &e.value) {
        ("LightComponent", PropValue::Object(r)) if *r > 0 => Some(*r),
        _ => None,
    })?;
    let obj = pkg.object(comp_idx).ok()?;
    if obj.class == 0 {
        return None;
    }
    let cls = pkg.path_of(obj.class).ok()?;
    if cls.rsplit('.').next() != Some("LightShaftComponent") {
        return None;
    }
    let path = pkg.path_of(comp_idx).ok()?;
    Some((comp_idx, path))
}

/// Inspects an owning `Engine.LightShafts` actor (`outer`) for explicit `bEnabled = false` and
/// actor `Rotation`. Checks ONLY the actor's explicit tagged stream for `bEnabled` (never CDO
/// `Default__LightShafts.bEnabled`, which is `false` in `Engine.upk` until runtime initialization,
/// mirroring `fog_actor_is_explicitly_disabled`).
fn read_light_shaft_actor_metadata(
    pkg: &Package,
    outer: i32,
) -> (bool, Option<Rotator>) {
    if outer <= 0 {
        return (false, None);
    }
    let is_light_shafts_actor = pkg
        .object(outer)
        .ok()
        .filter(|o| o.class != 0)
        .and_then(|o| pkg.path_of(o.class).ok())
        .is_some_and(|cls| cls.rsplit('.').next() == Some("LightShafts"));
    if !is_light_shafts_actor {
        return (false, None);
    }
    let Ok(tagged) =
        props::read_tagged(pkg, outer, PropertyPrefix::PlacedActor.bytes(), &NoArrayTypes)
    else {
        return (false, None);
    };
    let mut explicitly_disabled = false;
    let mut rotation = None;
    for e in &tagged.entries {
        match (e.name.as_str(), &e.value) {
            ("bEnabled", PropValue::Bool(false)) => explicitly_disabled = true,
            ("Rotation", PropValue::Struct { fields, .. }) => {
                rotation = Some(tagged_rotator_fields(fields));
            }
            _ => {}
        }
    }
    (explicitly_disabled, rotation)
}

/// Reads an `Engine.LightShaftComponent` at `PropertyPrefix::Component` (8 bytes) through
/// `DefStore` (inheriting `Engine.upk` CDO defaults such as `OcclusionMaskDarkness = 0.3`,
/// `OcclusionDepthRange = 20000`, `BloomScale = 2.0`, `RadialBlurPercent = 100`) with a raw
/// tagged-property overlay/fallback so synthetic packages without `Engine.upk` schemas decode
/// cleanly and `BloomTint` `FColor` bytes are preserved verbatim.
fn read_light_shaft_component(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    package: PackageId,
    index: i32,
    outer: i32,
    level: &str,
    path: &str,
) -> Result<LightShaftSettings, String> {
    let (actor_disabled, actor_rotation) = {
        let pkg = defs.packages().get(package);
        read_light_shaft_actor_metadata(pkg, outer)
    };

    let mut out = LightShaftSettings {
        source: format!("{level}:{path}"),
        enabled: true,
        rotation: actor_rotation,
        ..Default::default()
    };
    let mut comp_enabled = true;
    let mut comp_render_shafts = true;
    let mut comp_enable_shafts = true;

    let loaded = defs.load_export(space, package, index, PropertyPrefix::Component);
    if let Ok(o) = loaded {
        if let Ok(b) = read_bool(space, o, "bEnabled") {
            comp_enabled = b;
        }
        if let Ok(b) = read_bool(space, o, "bRenderLightShafts") {
            comp_render_shafts = b;
        }
        if let Ok(b) = read_bool(space, o, "bEnableLightShafts") {
            comp_enable_shafts = b;
        }
        if let Ok(v) = read_float(space, o, "OcclusionDepthRange")
            && v.is_finite()
        {
            out.occlusion_depth_range = v;
        }
        if let Ok(v) = read_float(space, o, "BloomScale")
            && v.is_finite()
        {
            out.bloom_scale = v;
        }
        if let Ok(Some(v)) = read(space, o, "BloomTint") {
            let byte = |c: &str| match struct_field(space, v, c) {
                Some(Value::Byte(b)) => Some(*b),
                _ => None,
            };
            if let (Some(r), Some(g), Some(b)) = (byte("R"), byte("G"), byte("B")) {
                out.bloom_tint_rgb = linear_color([r, g, b]);
                out.bloom_tint_srgb = Some([r, g, b]);
            }
        }
        if let Ok(v) = read_float(space, o, "RadialBlurPercent")
            && v.is_finite()
        {
            out.radial_blur_percent = v;
        }
        if let Ok(v) = read_float(space, o, "OcclusionMaskDarkness")
            && v.is_finite()
        {
            out.occlusion_mask_darkness = v;
        }
    }

    let raw_tagged = {
        let pkg = defs.packages().get(package);
        props::read_tagged(pkg, index, PropertyPrefix::Component.bytes(), &NoArrayTypes)
    };
    match raw_tagged {
        Ok(tagged) => {
            for e in &tagged.entries {
                match (e.name.as_str(), &e.value) {
                    ("bEnabled", PropValue::Bool(b)) => comp_enabled = *b,
                    ("bRenderLightShafts", PropValue::Bool(b)) => comp_render_shafts = *b,
                    ("bEnableLightShafts", PropValue::Bool(b)) => comp_enable_shafts = *b,
                    ("OcclusionDepthRange", PropValue::Float(f)) => {
                        out.occlusion_depth_range = *f;
                    }
                    ("BloomScale", PropValue::Float(f)) => {
                        out.bloom_scale = *f;
                    }
                    ("BloomTint", PropValue::Struct { fields, .. }) => {
                        if let Some(rgb) = color_fields(fields) {
                            out.bloom_tint_rgb = linear_color(rgb);
                            out.bloom_tint_srgb = Some(rgb);
                        } else if let Some(rgb) = tagged_color_or_vec3_fields(fields) {
                            out.bloom_tint_rgb = rgb;
                            out.bloom_tint_srgb = None;
                        }
                    }
                    ("RadialBlurPercent", PropValue::Float(f)) => {
                        out.radial_blur_percent = *f;
                    }
                    ("OcclusionMaskDarkness", PropValue::Float(f)) => {
                        out.occlusion_mask_darkness = *f;
                    }
                    _ => {}
                }
            }
        }
        Err(e) if loaded.is_err() => return Err(e.to_string()),
        Err(_) => {}
    }

    out.enabled = !actor_disabled && comp_enabled && comp_render_shafts && comp_enable_shafts;
    Ok(out.sanitized())
}

/// The `R`, `G`, `B` bytes of a decoded `Color` struct's fields.
fn color_fields(fields: &[PropEntry]) -> Option<[u8; 3]> {
    let byte = |name: &str| {
        fields
            .iter()
            .find_map(|f| match (f.name.as_str(), &f.value) {
                (n, PropValue::Byte(b)) if n == name => Some(*b),
                _ => None,
            })
    };
    Some([byte("R")?, byte("G")?, byte("B")?])
}

/// `prepare_level.py` `anchored_properties`: the one start, among the positions of name `anchor` (number 0) in export
/// `index`'s bytes, from which the tag stream parses with `anchor` first, holds every name of `required`, and ends at
/// the export's end. `Err` unless exactly one start does.
pub fn anchored_tags(
    pkg: &Package,
    index: i32,
    anchor: &str,
    required: &[&str],
) -> Result<(usize, Vec<PropEntry>), String> {
    let object = pkg.object(index).map_err(|e| e.to_string())?;
    let offset = usize::try_from(object.offset).map_err(|_| "a negative export offset")?;
    let size = usize::try_from(object.size).map_err(|_| "a negative export size")?;
    let payload = pkg
        .data
        .get(offset..offset.checked_add(size).ok_or("export end overflows")?)
        .ok_or("the export's bytes are past the data")?;
    let mut candidates = Vec::new();
    for (name_index, name) in pkg.names.iter().enumerate() {
        if name != anchor {
            continue;
        }
        let mut marker = i32::try_from(name_index)
            .map_err(|_| "a name index past i32")?
            .to_le_bytes()
            .to_vec();
        marker.extend_from_slice(&0i32.to_le_bytes());
        for start in 0..payload.len().saturating_sub(marker.len() - 1) {
            if payload[start..].starts_with(&marker)
                && let Ok(tagged) = props::read_tagged(pkg, index, start, &NoArrayTypes)
                && tagged.end == size
                && tagged.entries.first().map(|e| e.name.as_str()) == Some(anchor)
                && required
                    .iter()
                    .all(|r| tagged.entries.iter().any(|e| e.name == *r))
            {
                candidates.push((start, tagged.entries));
            }
        }
    }
    match candidates.len() {
        1 => Ok(candidates.remove(0)),
        n => Err(format!("{n} complete {anchor} tag streams, not one")),
    }
}

/// An enabled sky light component's colours and brightnesses, through the store (with raw tagged
/// fallback for synthetic packages lacking full Engine CDO schemas; returns `Ok(None)` when
/// `bEnabled = false`; path and level filled by the caller).
fn read_sky(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    package: u32,
    index: i32,
) -> Result<Option<SkyLight>, String> {
    if let Ok(o) = defs.load_export(space, package, index, PropertyPrefix::Component) {
        if matches!(read_bool(space, o, "bEnabled"), Ok(false)) {
            return Ok(None);
        }
        let color = |name: &str| -> Result<[f32; 3], String> {
            let v = read(space, o, name)?.ok_or_else(|| format!("the class declares no {name}"))?;
            let byte = |c: &str| match struct_field(space, v, c) {
                Some(Value::Byte(b)) => Ok(*b),
                _ => Err(format!("{name}.{c} is not a byte")),
            };
            Ok(linear_color([byte("R")?, byte("G")?, byte("B")?]))
        };
        let brightness = read_float(space, o, "Brightness")?;
        let lower_brightness = read_float(space, o, "LowerBrightness")?;
        if !brightness.is_finite() || !lower_brightness.is_finite() {
            return Ok(None);
        }
        return Ok(Some(SkyLight {
            path: String::new(),
            level: String::new(),
            color: color("LightColor")?,
            brightness: brightness.max(0.0),
            lower_color: color("LowerColor")?,
            lower_brightness: lower_brightness.max(0.0),
        }));
    }

    let pkg = defs.packages().get(package);
    let tagged = props::read_tagged(pkg, index, PropertyPrefix::Component.bytes(), &NoArrayTypes)
        .map_err(|e| e.to_string())?;
    let mut enabled = true;
    let mut light_color = [1.0f32; 3];
    let mut brightness = 1.0f32;
    let mut lower_color = [0.0f32; 3];
    let mut lower_brightness = 0.0f32;
    for e in &tagged.entries {
        match (e.name.as_str(), &e.value) {
            ("bEnabled", PropValue::Bool(b)) => enabled = *b,
            ("LightColor", PropValue::Struct { fields, .. }) => {
                if let Some(c) = tagged_color_fields(fields) {
                    light_color = c;
                }
            }
            ("Brightness", PropValue::Float(f)) if f.is_finite() => brightness = *f,
            ("LowerColor", PropValue::Struct { fields, .. }) => {
                if let Some(c) = tagged_color_fields(fields) {
                    lower_color = c;
                }
            }
            ("LowerBrightness", PropValue::Float(f)) if f.is_finite() => lower_brightness = *f,
            _ => {}
        }
    }
    if !enabled {
        return Ok(None);
    }
    Ok(Some(SkyLight {
        path: String::new(),
        level: String::new(),
        color: light_color,
        brightness: brightness.max(0.0),
        lower_color,
        lower_brightness: lower_brightness.max(0.0),
    }))
}

/// Returns `true` when the owning `HeightFog` / `ExponentialHeightFog` actor (`outer`) explicitly
/// sets `bEnabled = false` in its placed-actor property stream (so disabled fog actors are
/// strictly filtered out even when their inner component inherits the CDO default `bEnabled = true`).
fn fog_actor_is_explicitly_disabled(
    defs: &mut DefStore,
    _space: &mut ObjectSpace,
    package: PackageId,
    outer: i32,
) -> bool {
    if outer <= 0 {
        return false;
    }
    let is_fog_actor = {
        let pkg = defs.packages().get(package);
        pkg.object(outer)
            .ok()
            .filter(|o| o.class != 0)
            .and_then(|o| pkg.path_of(o.class).ok())
            .is_some_and(|cls| {
                matches!(
                    cls.rsplit('.').next(),
                    Some("HeightFog" | "ExponentialHeightFog")
                )
            })
    };
    if !is_fog_actor {
        return false;
    }
    // Check ONLY the actor's explicit tagged property stream (never CDO defaults via `load_export`,
    // because `Default__HeightFog.bEnabled` is `false` in `Engine.upk` until `PostBeginPlay` copies
    // `Component.bEnabled = true`, which would otherwise filter out every enabled `*_Light.HeightFog_0`).
    let pkg = defs.packages().get(package);
    if let Ok(tagged) =
        props::read_tagged(pkg, outer, PropertyPrefix::PlacedActor.bytes(), &NoArrayTypes)
    {
        return tagged
            .entries
            .iter()
            .any(|e| e.name == "bEnabled" && matches!(e.value, PropValue::Bool(false)));
    }
    false
}

/// Inspects a persistent-level Kismet sequence object (`SeqVar_Object`, `SeqAct_Toggle`, or
/// `SeqAct_Interp`) for object references pointing to a local `HeightFog` actor or `HeightFogComponent`.
fn collect_kismet_height_fog_refs(
    pkg: &Package,
    package: PackageId,
    export_index: i32,
    out: &mut DetSet<(PackageId, i32)>,
) {
    let Ok(tagged) = props::read_tagged(pkg, export_index, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
    else {
        return;
    };
    let mut check_ref = |r: i32| {
        if r <= 0 {
            return;
        }
        let Ok(obj) = pkg.object(r) else {
            return;
        };
        if obj.class == 0 {
            return;
        }
        let Ok(cls) = pkg.path_of(obj.class) else {
            return;
        };
        let leaf = cls.rsplit('.').next().unwrap_or(cls.as_str());
        if matches!(leaf, "HeightFog" | "HeightFogComponent") {
            out.insert((package, r));
        }
    };
    for e in &tagged.entries {
        match (e.name.as_str(), &e.value) {
            ("ObjValue", PropValue::Object(r)) => check_ref(*r),
            ("Targets", PropValue::Array(items)) => {
                for item in items {
                    if let PropValue::Object(r) = item {
                        check_ref(*r);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Normalizes `v` in `f64`, returning `None` if zero or non-finite.
fn normalize_vec3(v: [f32; 3]) -> Option<[f32; 3]> {
    if !v.iter().all(|c| c.is_finite()) {
        return None;
    }
    let len_sq =
        f64::from(v[0]) * f64::from(v[0]) + f64::from(v[1]) * f64::from(v[1]) + f64::from(v[2]) * f64::from(v[2]);
    if !len_sq.is_finite() || len_sq <= 1e-10 {
        return None;
    }
    let inv = 1.0 / sqrt_f64(len_sq);
    let out = [
        (f64::from(v[0]) * inv) as f32,
        (f64::from(v[1]) * inv) as f32,
        (f64::from(v[2]) * inv) as f32,
    ];
    if out.iter().all(|c| c.is_finite()) {
        Some(out)
    } else {
        None
    }
}

/// Reads an `FColor` struct property `name` on `o` as linear RGB.
fn read_color_prop(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<[f32; 3], String> {
    let v = read(space, o, name)?.ok_or_else(|| format!("the class declares no {name}"))?;
    let byte = |c: &str| match struct_field(space, v, c) {
        Some(Value::Byte(b)) => Ok(*b),
        _ => Err(format!("{name}.{c} is not a byte")),
    };
    Ok(linear_color([byte("R")?, byte("G")?, byte("B")?]))
}

/// Reads a `Vector` struct property `name` on `o` as `[X, Y, Z]`.
fn read_vec3(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<[f32; 3], String> {
    let v = read(space, o, name)?.ok_or_else(|| format!("the class declares no {name}"))?;
    let comp = |c: &str| match struct_field(space, v, c) {
        Some(Value::Float(f)) if f.is_finite() => Ok(*f),
        _ => Err(format!("{name}.{c} is not a finite float")),
    };
    Ok([comp("X")?, comp("Y")?, comp("Z")?])
}

/// Reads `(position, forward)` from a component's `CachedParentToWorld` `Matrix` property, if present and finite.
fn read_matrix_pos_forward(space: &ObjectSpace, o: ObjRef) -> Option<([f32; 3], [f32; 3])> {
    let mat = read(space, o, "CachedParentToWorld").ok()??;
    let plane_xyz = |plane_name: &str| -> Option<[f32; 3]> {
        let p = struct_field(space, mat, plane_name)?;
        let f = |axis: &str| match struct_field(space, p, axis) {
            Some(Value::Float(v)) if v.is_finite() => Some(*v),
            _ => None,
        };
        Some([f("X")?, f("Y")?, f("Z")?])
    };
    let forward = plane_xyz("XPlane")?;
    let position = plane_xyz("WPlane")?;
    // Reject all-zero uninitialized matrices.
    let any_nonzero = position.iter().chain(&forward).any(|&v| v != 0.0);
    if any_nonzero {
        Some((position, forward))
    } else {
        None
    }
}

/// Reads an `Engine.HeightFogComponent` (prefix 8), returning `(fog, b_enabled)` for any component with
/// finite positive `Density > 0.0` so callers can detect Kismet-activated persistent layers cleanly.
fn read_height_fog_raw(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    package: PackageId,
    index: i32,
) -> Result<Option<(HeightFog, bool)>, String> {
    if let Ok(o) = defs.load_export(space, package, index, PropertyPrefix::Component) {
        let enabled = !matches!(read_bool(space, o, "bEnabled"), Ok(false));
        let height = read_float(space, o, "Height").unwrap_or(0.0);
        let color = read_color_prop(space, o, "LightColor")?;
        let brightness = read_float(space, o, "LightBrightness").unwrap_or(1.0);
        let density = read_float(space, o, "Density")?;
        let start_distance = read_float(space, o, "StartDistance").unwrap_or(0.0);
        // UE3 Default__HeightFogComponent.ExtinctionDistance = 100_000_000.0 (confirmed live in
        // Borderlands2.exe on Glacial_P.HeightFog_0 where ExtinctionDistance is omitted in the export).
        let extinction_distance = read_float(space, o, "ExtinctionDistance").unwrap_or(100_000_000.0);
        if !height.is_finite()
            || !color.iter().all(|c| c.is_finite())
            || !brightness.is_finite()
            || !density.is_finite()
            || !start_distance.is_finite()
            || !extinction_distance.is_finite()
            || density <= 0.0
        {
            return Ok(None);
        }
        let start_distance = start_distance.max(0.0);
        return Ok(Some((
            HeightFog {
                path: String::new(),
                level: String::new(),
                height,
                color,
                brightness: brightness.max(0.0),
                density,
                start_distance,
                extinction_distance: extinction_distance.max(start_distance),
                is_exponential: false,
                height_falloff: None,
                max_opacity: None,
                kismet_activated: false,
                opposite_color: None,
                opposite_brightness: None,
                light_terminator_angle: None,
            },
            enabled,
        )));
    }

    // Raw tagged fallback for minimal/synthetic packages without full Engine CDO schemas.
    let pkg = defs.packages().get(package);
    let tagged = match props::read_tagged(pkg, index, PropertyPrefix::Component.bytes(), &NoArrayTypes) {
        Ok(t) => t,
        Err(e) if is_non_finite_prop_error(&e) => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let mut enabled = true;
    let mut height = 0.0f32;
    let mut color: Option<[f32; 3]> = None;
    let mut brightness = 1.0f32;
    let mut density: Option<f32> = None;
    let mut start_distance = 0.0f32;
    let mut extinction_distance = 100_000_000.0f32;
    for e in &tagged.entries {
        match (e.name.as_str(), &e.value) {
            ("bEnabled", PropValue::Bool(b)) => enabled = *b,
            ("Height", PropValue::Float(f)) => height = *f,
            ("LightColor", PropValue::Struct { fields, .. }) => {
                color = tagged_color_fields(fields);
            }
            ("LightBrightness", PropValue::Float(f)) => brightness = *f,
            ("Density", PropValue::Float(f)) => density = Some(*f),
            ("StartDistance", PropValue::Float(f)) => start_distance = *f,
            ("ExtinctionDistance", PropValue::Float(f)) => extinction_distance = *f,
            _ => {}
        }
    }
    let (Some(color), Some(density)) = (color, density) else {
        return Ok(None);
    };
    if !height.is_finite()
        || !color.iter().all(|c| c.is_finite())
        || !brightness.is_finite()
        || !density.is_finite()
        || !start_distance.is_finite()
        || !extinction_distance.is_finite()
        || density <= 0.0
    {
        return Ok(None);
    }
    let start_distance = start_distance.max(0.0);
    Ok(Some((
        HeightFog {
            path: String::new(),
            level: String::new(),
            height,
            color,
            brightness: brightness.max(0.0),
            density,
            start_distance,
            extinction_distance: extinction_distance.max(start_distance),
            is_exponential: false,
            height_falloff: None,
            max_opacity: None,
            kismet_activated: false,
            opposite_color: None,
            opposite_brightness: None,
            light_terminator_angle: None,
        },
        enabled,
    )))
}

/// Reads an enabled `Engine.ExponentialHeightFogComponent` (prefix 8); returns `Ok(None)` when disabled.
/// Prefers `LightInscatteringColor` (falling back to `OppositeLightColor`) for primary `color` while
/// also preserving `OppositeLightColor`, `OppositeLightBrightness`, and `LightTerminatorAngle`
/// alongside `FogDensity`, `FogHeight`, `FogHeightFalloff`, `FogMaxOpacity`, and `StartDistance`
/// (**UNVERIFIED**).
fn read_exponential_height_fog(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    package: PackageId,
    index: i32,
) -> Result<Option<HeightFog>, String> {
    // Inspect explicit serialized color properties so an export setting OppositeLightColor isn't
    // shadowed by a CDO default LightInscatteringColor, and preserve OppositeLightColor /
    // OppositeLightBrightness / LightTerminatorAngle even when LightInscatteringColor is authored.
    let (raw_inscatter_color, raw_opposite_color, raw_entries) = {
        let pkg = defs.packages().get(package);
        match props::read_tagged(pkg, index, PropertyPrefix::Component.bytes(), &NoArrayTypes) {
            Ok(tagged) => {
                let mut insc = None;
                let mut opp = None;
                for e in &tagged.entries {
                    match (e.name.as_str(), &e.value) {
                        ("LightInscatteringColor", PropValue::Struct { fields, .. }) => {
                            insc = tagged_color_or_vec3_fields(fields);
                        }
                        ("OppositeLightColor", PropValue::Struct { fields, .. }) => {
                            opp = tagged_color_or_vec3_fields(fields);
                        }
                        _ => {}
                    }
                }
                (insc, opp, Some(tagged.entries))
            }
            Err(e) if is_non_finite_prop_error(&e) => return Ok(None),
            Err(_) => (None, None, None),
        }
    };

    if let Ok(o) = defs.load_export(space, package, index, PropertyPrefix::Component) {
        if matches!(read_bool(space, o, "bEnabled"), Ok(false)) {
            return Ok(None);
        }
        let density = read_float(space, o, "FogDensity").unwrap_or(0.02);
        let height = read_float(space, o, "FogHeight").unwrap_or(0.0);
        let height_falloff = read_float(space, o, "FogHeightFalloff")
            .ok()
            .filter(|f| f.is_finite() && *f >= 0.0);
        let max_opacity = read_float(space, o, "FogMaxOpacity")
            .ok()
            .filter(|f| f.is_finite())
            .map(|f| f.clamp(0.0, 1.0));
        let start_distance = read_float(space, o, "StartDistance").unwrap_or(0.0);
        let opposite_color = raw_opposite_color
            .filter(|c| c.iter().all(|v| v.is_finite() && *v >= 0.0))
            .or_else(|| read_color_prop_or_linear(space, o, "OppositeLightColor").ok().flatten());
        let opposite_brightness = read_float(space, o, "OppositeLightBrightness")
            .ok()
            .filter(|f| f.is_finite() && *f >= 0.0);
        let light_terminator_angle = read_float(space, o, "LightTerminatorAngle")
            .ok()
            .filter(|f| f.is_finite())
            .map(|f| f.clamp(0.0, 180.0));
        let (color, brightness) = if let Some(c) = raw_inscatter_color {
            let b = read_float(space, o, "LightInscatteringBrightness").unwrap_or(1.0);
            (c, b)
        } else if let Some(c) = raw_opposite_color {
            let b = read_float(space, o, "OppositeLightBrightness").unwrap_or(1.0);
            (c, b)
        } else if let Ok(Some(c)) = read_color_prop_or_linear(space, o, "LightInscatteringColor") {
            let b = read_float(space, o, "LightInscatteringBrightness").unwrap_or(1.0);
            (c, b)
        } else if let Some(c) = opposite_color {
            let b = read_float(space, o, "OppositeLightBrightness").unwrap_or(1.0);
            (c, b)
        } else {
            ([0.5, 0.6, 0.75], 1.0)
        };
        if !height.is_finite()
            || !color.iter().all(|c| c.is_finite() && *c >= 0.0)
            || !brightness.is_finite()
            || !density.is_finite()
            || !start_distance.is_finite()
            || density <= 0.0
        {
            return Ok(None);
        }
        let start_distance = start_distance.max(0.0);
        return Ok(Some(HeightFog {
            path: String::new(),
            level: String::new(),
            height,
            color,
            brightness: brightness.max(0.0),
            density,
            start_distance,
            extinction_distance: 100_000.0_f32.max(start_distance),
            is_exponential: true,
            height_falloff,
            max_opacity,
            kismet_activated: false,
            opposite_color,
            opposite_brightness,
            light_terminator_angle,
        }));
    }

    // Raw tagged fallback for minimal/synthetic packages without full Engine CDO schemas.
    let Some(entries) = raw_entries else {
        return Ok(None);
    };
    let mut enabled = true;
    let mut density = 0.02f32;
    let mut height = 0.0f32;
    let mut height_falloff: Option<f32> = None;
    let mut max_opacity: Option<f32> = None;
    let mut start_distance = 0.0f32;
    let mut inscatter_brightness: Option<f32> = None;
    let mut opposite_brightness_raw: Option<f32> = None;
    let mut light_terminator_angle: Option<f32> = None;
    for e in &entries {
        match (e.name.as_str(), &e.value) {
            ("bEnabled", PropValue::Bool(b)) => enabled = *b,
            ("FogDensity", PropValue::Float(f)) => density = *f,
            ("FogHeight", PropValue::Float(f)) => height = *f,
            ("FogHeightFalloff", PropValue::Float(f)) if f.is_finite() && *f >= 0.0 => {
                height_falloff = Some(*f);
            }
            ("FogMaxOpacity", PropValue::Float(f)) if f.is_finite() => {
                max_opacity = Some(f.clamp(0.0, 1.0));
            }
            ("StartDistance", PropValue::Float(f)) => start_distance = *f,
            ("LightInscatteringBrightness", PropValue::Float(f)) => inscatter_brightness = Some(*f),
            ("OppositeLightBrightness", PropValue::Float(f)) => opposite_brightness_raw = Some(*f),
            ("LightTerminatorAngle", PropValue::Float(f)) if f.is_finite() => {
                light_terminator_angle = Some(f.clamp(0.0, 180.0));
            }
            _ => {}
        }
    }
    let opposite_color = raw_opposite_color
        .filter(|c| c.iter().all(|v| v.is_finite() && *v >= 0.0));
    let opposite_brightness = opposite_brightness_raw.filter(|f| f.is_finite() && *f >= 0.0);
    let (color, brightness) = if let Some(c) = raw_inscatter_color {
        (c, inscatter_brightness.unwrap_or(1.0))
    } else if let Some(c) = opposite_color {
        (c, opposite_brightness_raw.unwrap_or(1.0))
    } else {
        ([0.5, 0.6, 0.75], 1.0)
    };
    if !enabled
        || !height.is_finite()
        || !color.iter().all(|c| c.is_finite() && *c >= 0.0)
        || !brightness.is_finite()
        || !density.is_finite()
        || !start_distance.is_finite()
        || density <= 0.0
    {
        return Ok(None);
    }
    let start_distance = start_distance.max(0.0);
    Ok(Some(HeightFog {
        path: String::new(),
        level: String::new(),
        height,
        color,
        brightness: brightness.max(0.0),
        density,
        start_distance,
        extinction_distance: 100_000.0_f32.max(start_distance),
        is_exponential: true,
        height_falloff,
        max_opacity,
        kismet_activated: false,
        opposite_color,
        opposite_brightness,
        light_terminator_angle,
    }))
}

/// Reads an `FColor` or `FLinearColor` property `name` on `o` as finite non-negative linear RGB.
fn read_color_prop_or_linear(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<Option<[f32; 3]>, String> {
    let Some(v) = read(space, o, name)? else {
        return Ok(None);
    };
    let Some(rgb) = read_struct_color_or_linear(space, v) else {
        return Err(format!("{name} is not a colour"));
    };
    if rgb.iter().all(|c| c.is_finite() && *c >= 0.0) {
        Ok(Some(rgb))
    } else {
        Ok(None)
    }
}

/// Reads a `Vector` struct from tagged `PropEntry` fields (`X`, `Y`, `Z` finite floats).
fn tagged_vec3_fields(fields: &[PropEntry]) -> Option<[f32; 3]> {
    let f = |axis: &str| {
        fields.iter().find_map(|e| match (e.name.as_str(), &e.value) {
            (n, PropValue::Float(v)) if n == axis && v.is_finite() => Some(*v),
            _ => None,
        })
    };
    Some([f("X")?, f("Y")?, f("Z")?])
}

/// Reads a `Rotator` struct from tagged `PropEntry` fields (`Pitch`, `Yaw`, `Roll` ints).
fn tagged_rotator_fields(fields: &[PropEntry]) -> Rotator {
    let i = |axis: &str| {
        fields
            .iter()
            .find_map(|e| match (e.name.as_str(), &e.value) {
                (n, PropValue::Int(v)) if n == axis => Some(*v),
                _ => None,
            })
            .unwrap_or(0)
    };
    Rotator::new(i("Pitch"), i("Yaw"), i("Roll"))
}

/// Reads an `FColor` (byte R/G/B) or `FLinearColor` (float R/G/B) from tagged `PropEntry` fields.
fn tagged_color_fields(fields: &[PropEntry]) -> Option<[f32; 3]> {
    if let Some(rgb) = color_fields(fields) {
        return Some(linear_color(rgb));
    }
    let flt = |axis: &str| {
        fields.iter().find_map(|e| match (e.name.as_str(), &e.value) {
            (n, PropValue::Float(v)) if n == axis && v.is_finite() && *v >= 0.0 => Some(*v),
            _ => None,
        })
    };
    Some([flt("R")?, flt("G")?, flt("B")?])
}

/// Reads an `FColor` (byte R/G/B -> linear RGB), `FLinearColor` (float R/G/B), or `Vector` (float X/Y/Z)
/// from tagged `PropEntry` fields, accepting only finite non-negative components.
fn tagged_color_or_vec3_fields(fields: &[PropEntry]) -> Option<[f32; 3]> {
    if let Some(rgb) = tagged_color_fields(fields) {
        return Some(rgb);
    }
    let v = tagged_vec3_fields(fields)?;
    if v.iter().all(|c| c.is_finite() && *c >= 0.0) {
        Some(v)
    } else {
        None
    }
}

/// Reads a `(X, Y, Z)` or `(R, G, B)` finite float triple from tagged `PropEntry` fields.
fn tagged_vec3_or_linear_fields(fields: &[PropEntry]) -> Option<[f32; 3]> {
    if let Some(v) = tagged_vec3_fields(fields) {
        return Some(v);
    }
    let flt = |axis: &str| {
        fields.iter().find_map(|e| match (e.name.as_str(), &e.value) {
            (n, PropValue::Float(v)) if n == axis && v.is_finite() => Some(*v),
            _ => None,
        })
    };
    Some([flt("R")?, flt("G")?, flt("B")?])
}

/// Reads `(position, forward)` from a tagged `CachedParentToWorld` matrix property, if present and finite.
fn tagged_matrix_pos_forward(entries: &[PropEntry]) -> Option<([f32; 3], [f32; 3])> {
    let mat_fields = entries.iter().find_map(|e| match (e.name.as_str(), &e.value) {
        ("CachedParentToWorld", PropValue::Struct { fields, .. }) => Some(fields.as_slice()),
        _ => None,
    })?;
    let plane_xyz = |plane: &str| -> Option<[f32; 3]> {
        let fields = mat_fields.iter().find_map(|e| match (e.name.as_str(), &e.value) {
            (n, PropValue::Struct { fields, .. }) if n == plane => Some(fields.as_slice()),
            _ => None,
        })?;
        tagged_vec3_fields(fields)
    };
    let forward = plane_xyz("XPlane")?;
    let position = plane_xyz("WPlane")?;
    let any_nonzero = position.iter().chain(&forward).any(|&v| v != 0.0);
    any_nonzero.then_some((position, forward))
}

/// Reads a placed actor's world `(position, forward_aim)` using `DefStore` with a raw tagged-property fallback.
fn read_actor_pos_forward(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    package: PackageId,
    actor_index: i32,
) -> Option<([f32; 3], [f32; 3])> {
    if actor_index <= 0 {
        return None;
    }
    if let Ok(actor) = defs.load_export(space, package, actor_index, PropertyPrefix::PlacedActor)
        && let Ok(position) = read_vec3(space, actor, "Location")
    {
        let rot = read_rotator(space, actor, "Rotation").unwrap_or_default();
        return Some((position, frame::rotator_forward(rot)));
    }
    let pkg = defs.packages().get(package);
    let tagged = props::read_tagged(pkg, actor_index, PropertyPrefix::PlacedActor.bytes(), &NoArrayTypes).ok()?;
    let mut loc: Option<[f32; 3]> = None;
    let mut rot = Rotator::default();
    let mut has_rot = false;
    for e in &tagged.entries {
        match (e.name.as_str(), &e.value) {
            ("Location", PropValue::Struct { fields, .. }) => {
                loc = tagged_vec3_fields(fields);
            }
            ("Rotation", PropValue::Struct { fields, .. }) => {
                rot = tagged_rotator_fields(fields);
                has_rot = true;
            }
            _ => {}
        }
    }
    let position = loc.or_else(|| has_rot.then_some([0.0, 0.0, 0.0]))?;
    Some((position, frame::rotator_forward(rot)))
}

/// Reads common fields of a loaded `PointLightComponent` or `SpotLightComponent` object, sanitizing
/// `FalloffExponent` and spot cones and returning `Ok(None)` when disabled or when required spatial/radiance
/// fields (`position`, `radius`, `brightness`, `color`, spot `direction`/`outer_cone`) are NaN/Inf or non-positive.
#[allow(clippy::too_many_arguments)]
fn build_light_from_component(
    space: &ObjectSpace,
    comp: ObjRef,
    kind: DynamicLightKind,
    static_baked: bool,
    position: [f32; 3],
    forward: [f32; 3],
    level: &str,
    path: &str,
) -> Result<Option<DynamicLight>, String> {
    if matches!(read_bool(space, comp, "bEnabled"), Ok(false)) {
        return Ok(None);
    }
    let force_dynamic = matches!(read_bool(space, comp, "bForceDynamicLight"), Ok(true));
    let is_static_baked = static_baked && !force_dynamic;
    if !position.iter().all(|v| v.is_finite()) {
        return Ok(None);
    }
    let brightness = match read(space, comp, "Brightness")? {
        Some(Value::Float(f)) => *f,
        None => 1.0,
        _ => return Ok(None),
    };
    let radius = match read(space, comp, "Radius")? {
        Some(Value::Float(f)) => *f,
        None => DEFAULT_POINT_LIGHT_RADIUS,
        _ => return Ok(None),
    };
    if !brightness.is_finite() || brightness <= 0.0 || !radius.is_finite() || radius <= 0.0 {
        return Ok(None);
    }
    let color = match read_color_prop_or_linear(space, comp, "LightColor") {
        Ok(Some(rgb)) => rgb,
        Ok(None) => {
            // If LightColor was explicitly declared with non-finite/negative values, reject; if undeclared, white.
            if read(space, comp, "LightColor")?.is_some() {
                return Ok(None);
            }
            [1.0, 1.0, 1.0]
        }
        Err(_) => return Ok(None),
    };
    let falloff_exponent = match read(space, comp, "FalloffExponent") {
        Ok(Some(Value::Float(f))) => sanitize_falloff_exponent(*f),
        _ => DEFAULT_FALLOFF_EXPONENT,
    };
    let (inner_cone_deg, outer_cone_deg, direction) = if kind == DynamicLightKind::Spot {
        let raw_outer = match read(space, comp, "OuterConeAngle")? {
            Some(Value::Float(f)) => *f,
            None => DEFAULT_SPOT_OUTER_CONE_DEG,
            _ => return Ok(None),
        };
        let raw_inner = match read(space, comp, "InnerConeAngle") {
            Ok(Some(Value::Float(f))) => *f,
            _ => 0.0,
        };
        let Some((inner, outer)) = sanitize_spot_cones(raw_inner, raw_outer) else {
            return Ok(None);
        };
        let Some(dir) = normalize_vec3(forward) else {
            return Ok(None);
        };
        (inner, outer, dir)
    } else {
        (0.0, 0.0, [0.0, 0.0, -1.0])
    };
    let light = DynamicLight {
        path: path.to_string(),
        level: level.to_string(),
        kind,
        position,
        direction,
        color,
        brightness,
        radius,
        falloff_exponent,
        inner_cone_deg,
        outer_cone_deg,
        is_static_baked,
    };
    if light.is_valid() {
        Ok(Some(light))
    } else {
        Ok(None)
    }
}

/// Extracts a sanitized [`DynamicLight`] directly from tagged component properties (`PropEntry` slice), used as
/// a fallback when a package lacks full Engine CDO schemas (e.g. minimal/synthetic sublevels).
#[allow(clippy::too_many_arguments)]
fn build_light_from_tagged_entries(
    entries: &[PropEntry],
    kind: DynamicLightKind,
    static_baked: bool,
    transform: Option<([f32; 3], [f32; 3])>,
    level: &str,
    path: &str,
) -> Option<DynamicLight> {
    let mut enabled = true;
    let mut force_dynamic = false;
    let mut brightness = 1.0f32;
    let mut radius = DEFAULT_POINT_LIGHT_RADIUS;
    let mut color = [1.0f32, 1.0, 1.0];
    let mut falloff_exponent = DEFAULT_FALLOFF_EXPONENT;
    let mut outer_cone = DEFAULT_SPOT_OUTER_CONE_DEG;
    let mut inner_cone = 0.0f32;

    for e in entries {
        match (e.name.as_str(), &e.value) {
            ("bEnabled", PropValue::Bool(b)) => enabled = *b,
            ("bForceDynamicLight", PropValue::Bool(b)) => force_dynamic = *b,
            ("Brightness", PropValue::Float(f)) => brightness = *f,
            ("Radius", PropValue::Float(f)) => radius = *f,
            ("LightColor", PropValue::Struct { fields, .. }) => {
                color = tagged_color_fields(fields)?;
            }
            ("FalloffExponent", PropValue::Float(f)) => {
                falloff_exponent = sanitize_falloff_exponent(*f);
            }
            ("OuterConeAngle", PropValue::Float(f)) => outer_cone = *f,
            ("InnerConeAngle", PropValue::Float(f)) => inner_cone = *f,
            _ => {}
        }
    }
    if !enabled
        || !brightness.is_finite()
        || brightness <= 0.0
        || !radius.is_finite()
        || radius <= 0.0
        || !color.iter().all(|c| c.is_finite() && *c >= 0.0)
    {
        return None;
    }
    let (position, forward) = transform.or_else(|| tagged_matrix_pos_forward(entries))?;
    if !position.iter().all(|v| v.is_finite()) {
        return None;
    }
    let (inner_cone_deg, outer_cone_deg, direction) = if kind == DynamicLightKind::Spot {
        let (inner, outer) = sanitize_spot_cones(inner_cone, outer_cone)?;
        let dir = normalize_vec3(forward)?;
        (inner, outer, dir)
    } else {
        (0.0, 0.0, [0.0, 0.0, -1.0])
    };
    let light = DynamicLight {
        path: path.to_string(),
        level: level.to_string(),
        kind,
        position,
        direction,
        color,
        brightness,
        radius,
        falloff_exponent,
        inner_cone_deg,
        outer_cone_deg,
        is_static_baked: static_baked && !force_dynamic,
    };
    light.is_valid().then_some(light)
}

/// Whether `err` (or a nested `InStruct` cause) represents a non-finite float tag rejected by `ow-package`.
fn is_non_finite_prop_error(err: &props::PropError) -> bool {
    match err {
        props::PropError::NonFiniteFloat | props::PropError::NonFiniteStructFloat => true,
        props::PropError::InStruct { error, .. } => is_non_finite_prop_error(error),
        _ => false,
    }
}

/// Reads a component export `comp_index` through `DefStore` (with raw tagged-property fallback) using an
/// optional outer-actor or collection-tail transform.
#[allow(clippy::too_many_arguments)]
fn read_component_light(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    package: PackageId,
    comp_index: i32,
    kind: DynamicLightKind,
    static_baked: bool,
    actor_or_tail_xf: Option<([f32; 3], [f32; 3])>,
    prefer_component_matrix: bool,
    level: &str,
    path: &str,
) -> Result<Option<DynamicLight>, String> {
    if let Ok(comp) = defs.load_export(space, package, comp_index, PropertyPrefix::Component) {
        let xf = if prefer_component_matrix {
            read_matrix_pos_forward(space, comp).or(actor_or_tail_xf)
        } else {
            actor_or_tail_xf.or_else(|| read_matrix_pos_forward(space, comp))
        };
        let Some((position, forward)) = xf else {
            return Ok(None);
        };
        return build_light_from_component(space, comp, kind, static_baked, position, forward, level, path);
    }
    let pkg = defs.packages().get(package);
    let tagged = match props::read_tagged(pkg, comp_index, PropertyPrefix::Component.bytes(), &NoArrayTypes) {
        Ok(t) => t,
        Err(e) if is_non_finite_prop_error(&e) => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let xf = if prefer_component_matrix {
        tagged_matrix_pos_forward(&tagged.entries).or(actor_or_tail_xf)
    } else {
        actor_or_tail_xf.or_else(|| tagged_matrix_pos_forward(&tagged.entries))
    };
    Ok(build_light_from_tagged_entries(
        &tagged.entries,
        kind,
        static_baked,
        xf,
        level,
        path,
    ))
}

/// Reads every valid point and spot light component held by `StaticLightCollectionActor` export `index`.
fn read_light_collection(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    package: PackageId,
    index: i32,
    level: &str,
    seen: &mut DetSet<(PackageId, i32)>,
) -> Result<Vec<DynamicLight>, String> {
    let (refs, tail_matrices): (Vec<(i32, DynamicLightKind, String)>, Vec<Option<([f32; 3], [f32; 3])>>) = {
        let pkg = defs.packages().get(package);
        let tagged = props::read_tagged(pkg, index, PropertyPrefix::Ordinary.bytes(), &LightCollectionTyper)
            .map_err(|e| e.to_string())?;
        let mut raw_refs: Vec<i32> = Vec::new();
        for entry in &tagged.entries {
            if entry.name == "LightComponents" {
                let PropValue::Array(items) = &entry.value else {
                    return Err("LightComponents is not an object array".into());
                };
                for item in items {
                    let PropValue::Object(r) = item else {
                        return Err("LightComponents contains a non-object".into());
                    };
                    raw_refs.push(*r);
                }
            }
        }
        let obj = pkg.object(index).map_err(|e| e.to_string())?;
        let offset = usize::try_from(obj.offset).map_err(|_| "negative export offset")?;
        let size = usize::try_from(obj.size).map_err(|_| "negative export size")?;
        let tail_start = offset.checked_add(tagged.end).ok_or("tail start overflows")?;
        let tail_end = offset.checked_add(size).ok_or("export end overflows")?;
        let tail_len = tail_end.saturating_sub(tail_start);
        let expected_tail = raw_refs
            .len()
            .checked_mul(LIGHT_COLLECTION_TAIL_ENTRY)
            .ok_or("light collection tail size overflows")?;
        let mut matrices = vec![None; raw_refs.len()];
        if tail_len == expected_tail && tail_end <= pkg.data.len() {
            for (slot, m) in matrices.iter_mut().enumerate() {
                let base = tail_start + slot * LIGHT_COLLECTION_TAIL_ENTRY;
                let mut f = [0f32; 16];
                for (k, val) in f.iter_mut().enumerate() {
                    let Some(b) = pkg.data.get(base + k * 4..base + k * 4 + 4) else {
                        f[0] = f32::NAN;
                        break;
                    };
                    *val = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                }
                if f.iter().all(|v| v.is_finite()) {
                    *m = Some(([f[12], f[13], f[14]], [f[0], f[1], f[2]]));
                }
            }
        }
        let mut components = Vec::new();
        let mut component_matrices = Vec::new();
        for (slot, comp_ref) in raw_refs.into_iter().enumerate() {
            if comp_ref <= 0 {
                continue;
            }
            let Ok(comp_obj) = pkg.object(comp_ref) else {
                continue;
            };
            if comp_obj.outer != index || comp_obj.class == 0 {
                continue;
            }
            let Ok(comp_class) = pkg.path_of(comp_obj.class) else {
                continue;
            };
            let Some(kind) = component_light_kind(&comp_class) else {
                continue;
            };
            let comp_path = pkg.path_of(comp_ref).unwrap_or_default();
            components.push((comp_ref, kind, comp_path));
            component_matrices.push(matrices.get(slot).copied().flatten());
        }
        (components, component_matrices)
    };

    let mut out = Vec::with_capacity(refs.len());
    for ((comp_ref, kind, comp_path), tail_xf) in refs.into_iter().zip(tail_matrices) {
        if !seen.insert((package, comp_ref)) {
            continue;
        }
        if let Ok(Some(light)) = read_component_light(
            defs,
            space,
            package,
            comp_ref,
            kind,
            true,
            tail_xf,
            true,
            level,
            &comp_path,
        ) {
            out.push(light);
        }
    }
    Ok(out)
}

/// Reads a placed light actor (`PointLight`, `PointLightMovable`, `PointLightToggleable`, `SpotLight`,
/// `SpotLightMovable`, `SpotLightToggleable`, or dominant variants) by resolving its `LightComponent` property
/// or owned light component export and pairing it with the actor's `Location` and `Rotation` aim vector.
#[allow(clippy::too_many_arguments)]
fn read_placed_light_actor(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    package: PackageId,
    actor_index: i32,
    actor_kind: DynamicLightKind,
    static_baked: bool,
    level: &str,
    seen: &mut DetSet<(PackageId, i32)>,
) -> Result<Option<DynamicLight>, String> {
    let (comp_info, actor_explicit_movable): (Option<(i32, DynamicLightKind, String)>, bool) = {
        let pkg = defs.packages().get(package);
        // 1. Explicit `LightComponent` object property and optional `bMovable` override on the actor.
        let tagged_actor =
            props::read_tagged(pkg, actor_index, PropertyPrefix::PlacedActor.bytes(), &NoArrayTypes)
                .ok();
        let explicit_movable = tagged_actor.as_ref().is_some_and(|t| {
            t.entries
                .iter()
                .any(|e| matches!((e.name.as_str(), &e.value), ("bMovable", PropValue::Bool(true))))
        });
        let prop_ref = tagged_actor.and_then(|t| {
            t.entries.into_iter().find_map(|e| match (e.name.as_str(), e.value) {
                ("LightComponent", PropValue::Object(r)) if r > 0 => Some(r),
                _ => None,
            })
        });
        let resolve = |comp_ref: i32| -> Option<(i32, DynamicLightKind, String)> {
            let obj = pkg.object(comp_ref).ok()?;
            let cls = if obj.class != 0 {
                pkg.path_of(obj.class).ok().unwrap_or_default()
            } else {
                String::new()
            };
            let kind = component_light_kind(&cls).unwrap_or(actor_kind);
            let comp_path = pkg.path_of(comp_ref).unwrap_or_default();
            Some((comp_ref, kind, comp_path))
        };
        let info = if let Some(r) = prop_ref.and_then(resolve) {
            Some(r)
        } else {
            // 2. Fallback: child export owned by this actor (`outer == actor_index`) with a light component class.
            let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
            (1..=count).find_map(|i| {
                let obj = pkg.object(i).ok()?;
                if obj.outer != actor_index || obj.class == 0 {
                    return None;
                }
                let cls = pkg.path_of(obj.class).ok()?;
                let kind = component_light_kind(&cls)?;
                let comp_path = pkg.path_of(i).unwrap_or_default();
                Some((i, kind, comp_path))
            })
        };
        (info, explicit_movable)
    };
    let Some((comp_index, kind, comp_path)) = comp_info else {
        return Ok(None);
    };
    if !seen.insert((package, comp_index)) {
        return Ok(None);
    }
    let actor_xf = read_actor_pos_forward(defs, space, package, actor_index);
    read_component_light(
        defs,
        space,
        package,
        comp_index,
        kind,
        static_baked && !actor_explicit_movable,
        actor_xf,
        false,
        level,
        &comp_path,
    )
}

/// Reads a standalone `PointLightComponent` or `SpotLightComponent` whose outer is a placed actor.
#[allow(clippy::too_many_arguments)]
fn read_standalone_light(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    package: PackageId,
    index: i32,
    outer: i32,
    kind: DynamicLightKind,
    static_baked: bool,
    level: &str,
    path: &str,
) -> Result<Option<DynamicLight>, String> {
    let actor_xf = read_actor_pos_forward(defs, space, package, outer);
    read_component_light(defs, space, package, index, kind, static_baked, actor_xf, false, level, path)
}

/// Whether a `PostProcessSettings::source` (`"<level>:<path>"`) belongs to a `*_Light` lighting sublevel.
fn is_light_level_source(source: &str) -> bool {
    let level = source.split(':').next().unwrap_or("");
    level.to_ascii_lowercase().ends_with("_light")
}

/// Selects the active global [`PostProcessSettings`]:
/// 1. Highest-priority `b_unbound == true` `PostProcessVolume` (inheriting `WorldInfo`'s LUT if absent).
/// 2. Otherwise, `WorldInfo.DefaultPostProcessSettings` when it carries explicit serialized settings
///    (`has_explicit_settings == true`, e.g. `Sanctuary_P:WorldInfo_2`).
/// 3. Otherwise (empty `WorldInfo`, as in `Glacial_P`, `SouthernShelf_P`, `Ice_P`), the enabled
///    `PostProcessVolume` preferring explicit settings, then **highest finite `priority`** (matching
///    UE3 `PostProcessVolume.Priority` semantics, confirmed live in `Borderlands2.exe` on `Glacial_P`
///    where `Glacial_P.PostProcessVolume_0` at `priority = 1.0` overrides `Glacial_Light.PostProcessVolume_0`
///    at `priority = 0.0`), with `is_light_level_source` as a tie-breaker on equal priority, inheriting
///    any `WorldInfo` LUT if present.
pub fn select_global_post_process(
    world_info: Option<PostProcessSettings>,
    volumes: &[PostProcessSettings],
) -> Option<PostProcessSettings> {
    let mut best_unbound: Option<&PostProcessSettings> = None;
    for vol in volumes {
        if !vol.b_unbound {
            continue;
        }
        let prio = if vol.priority.is_finite() {
            vol.priority
        } else {
            0.0
        };
        match best_unbound {
            None => best_unbound = Some(vol),
            Some(cur) => {
                let cur_prio = if cur.priority.is_finite() {
                    cur.priority
                } else {
                    0.0
                };
                if prio > cur_prio {
                    best_unbound = Some(vol);
                }
            }
        }
    }
    let inherit_lut = |vol: &PostProcessSettings, wi: Option<PostProcessSettings>| -> PostProcessSettings {
        let mut out = vol.clone();
        if out.color_grading_lut.is_none()
            && let Some(wi) = wi
            && wi.color_grading_lut.is_some()
        {
            out.color_grading_lut = wi.color_grading_lut;
            out.color_grading_lut_holder = wi.color_grading_lut_holder;
        }
        out
    };
    if let Some(vol) = best_unbound {
        return Some(inherit_lut(vol, world_info));
    }
    if let Some(wi) = &world_info
        && wi.has_explicit_settings
    {
        return world_info;
    }

    // Empty or absent WorldInfo: choose the enabled PostProcessVolume preferring explicit
    // settings, then highest finite priority (UE3 PostProcessVolume.Priority semantics),
    // breaking equal-priority ties in favor of `*_Light` lighting sublevels.
    let mut best_base: Option<&PostProcessSettings> = None;
    for vol in volumes {
        let better = match best_base {
            None => true,
            Some(cur) => {
                if vol.has_explicit_settings != cur.has_explicit_settings {
                    vol.has_explicit_settings && !cur.has_explicit_settings
                } else {
                    let vp = if vol.priority.is_finite() {
                        vol.priority + 0.0
                    } else {
                        f32::NEG_INFINITY
                    };
                    let cp = if cur.priority.is_finite() {
                        cur.priority + 0.0
                    } else {
                        f32::NEG_INFINITY
                    };
                    match vp.total_cmp(&cp) {
                        std::cmp::Ordering::Greater => true,
                        std::cmp::Ordering::Less => false,
                        std::cmp::Ordering::Equal => {
                            is_light_level_source(&vol.source) && !is_light_level_source(&cur.source)
                        }
                    }
                }
            }
        };
        if better {
            best_base = Some(vol);
        }
    }
    if let Some(vol) = best_base {
        return Some(inherit_lut(vol, world_info));
    }
    world_info
}

/// Summary of the raw serialized tag stream of a `PostProcessSettings` struct property on an export.
struct RawPostProcessTags {
    parsed_tags: bool,
    has_explicit_settings: bool,
    explicit_tonemapper_scale: Option<f32>,
    explicit_colorize: Option<[f32; 3]>,
    explicit_rim_shader_color: Option<[f32; 3]>,
    explicit_bloom_screen_blend_threshold: Option<f32>,
    explicit_enable_dof: Option<bool>,
    explicit_dof_focus_distance: Option<f32>,
    explicit_dof_focus_inner_radius: Option<f32>,
    explicit_dof_falloff_exponent: Option<f32>,
    explicit_dof_max_near_blur_amount: Option<f32>,
    explicit_dof_max_far_blur_amount: Option<f32>,
    explicit_dof_blur_kernel_size: Option<f32>,
    explicit_override_tonemapper: Option<bool>,
    explicit_override_colorize: Option<bool>,
    explicit_override_rim: Option<bool>,
    explicit_override_bloom_screen_blend: Option<bool>,
    explicit_override_enable_dof: Option<bool>,
    explicit_override_dof_focus_distance: Option<bool>,
    explicit_override_dof_focus_inner_radius: Option<bool>,
    explicit_override_dof_falloff_exponent: Option<bool>,
    explicit_override_dof_max_near_blur: Option<bool>,
    explicit_override_dof_max_far_blur: Option<bool>,
    explicit_override_dof_blur_kernel_size: Option<bool>,
    actor_entries: Option<Vec<PropEntry>>,
}

/// Inspects the raw serialized tag stream of placed actor `index` for `prop_name`
/// (`"DefaultPostProcessSettings"` or `"Settings"`).
fn inspect_serialized_pp_tags(pkg: &Package, index: i32, prop_name: &str) -> RawPostProcessTags {
    let Ok(tagged) = props::read_tagged(pkg, index, PropertyPrefix::PlacedActor.bytes(), &NoArrayTypes) else {
        return RawPostProcessTags {
            parsed_tags: false,
            has_explicit_settings: false,
            explicit_tonemapper_scale: None,
            explicit_colorize: None,
            explicit_rim_shader_color: None,
            explicit_bloom_screen_blend_threshold: None,
            explicit_enable_dof: None,
            explicit_dof_focus_distance: None,
            explicit_dof_focus_inner_radius: None,
            explicit_dof_falloff_exponent: None,
            explicit_dof_max_near_blur_amount: None,
            explicit_dof_max_far_blur_amount: None,
            explicit_dof_blur_kernel_size: None,
            explicit_override_tonemapper: None,
            explicit_override_colorize: None,
            explicit_override_rim: None,
            explicit_override_bloom_screen_blend: None,
            explicit_override_enable_dof: None,
            explicit_override_dof_focus_distance: None,
            explicit_override_dof_focus_inner_radius: None,
            explicit_override_dof_falloff_exponent: None,
            explicit_override_dof_max_near_blur: None,
            explicit_override_dof_max_far_blur: None,
            explicit_override_dof_blur_kernel_size: None,
            actor_entries: None,
        };
    };
    let mut has_explicit_settings = false;
    let mut explicit_tonemapper_scale = None;
    let mut explicit_colorize = None;
    let mut explicit_rim_shader_color = None;
    let mut explicit_bloom_screen_blend_threshold = None;
    let mut explicit_enable_dof = None;
    let mut explicit_dof_focus_distance = None;
    let mut explicit_dof_focus_inner_radius = None;
    let mut explicit_dof_falloff_exponent = None;
    let mut explicit_dof_max_near_blur_amount = None;
    let mut explicit_dof_max_far_blur_amount = None;
    let mut explicit_dof_blur_kernel_size = None;
    let mut explicit_override_tonemapper = None;
    let mut explicit_override_colorize = None;
    let mut explicit_override_rim = None;
    let mut explicit_override_bloom_screen_blend = None;
    let mut explicit_override_enable_dof = None;
    let mut explicit_override_dof_focus_distance = None;
    let mut explicit_override_dof_focus_inner_radius = None;
    let mut explicit_override_dof_falloff_exponent = None;
    let mut explicit_override_dof_max_near_blur = None;
    let mut explicit_override_dof_max_far_blur = None;
    let mut explicit_override_dof_blur_kernel_size = None;
    for e in &tagged.entries {
        if e.name == prop_name
            && let PropValue::Struct { fields, .. } = &e.value
        {
            has_explicit_settings = !fields.is_empty();
            for f in fields {
                match (f.name.as_str(), &f.value) {
                    ("bOverride_Scene_TonemapperScale", PropValue::Bool(b)) => {
                        explicit_override_tonemapper = Some(*b);
                    }
                    ("bOverride_Scene_Colorize", PropValue::Bool(b)) => {
                        explicit_override_colorize = Some(*b);
                    }
                    ("bOverride_OverrideRimShaderColor", PropValue::Bool(b)) => {
                        explicit_override_rim = Some(*b);
                    }
                    ("bOverride_Bloom_ScreenBlendThreshold", PropValue::Bool(b)) => {
                        explicit_override_bloom_screen_blend = Some(*b);
                    }
                    ("bOverride_EnableDOF", PropValue::Bool(b)) => {
                        explicit_override_enable_dof = Some(*b);
                    }
                    ("bOverride_DOF_FocusDistance", PropValue::Bool(b)) => {
                        explicit_override_dof_focus_distance = Some(*b);
                    }
                    ("bOverride_DOF_FocusInnerRadius", PropValue::Bool(b)) => {
                        explicit_override_dof_focus_inner_radius = Some(*b);
                    }
                    ("bOverride_DOF_FalloffExponent", PropValue::Bool(b)) => {
                        explicit_override_dof_falloff_exponent = Some(*b);
                    }
                    ("bOverride_DOF_MaxNearBlurAmount", PropValue::Bool(b)) => {
                        explicit_override_dof_max_near_blur = Some(*b);
                    }
                    ("bOverride_DOF_MaxFarBlurAmount", PropValue::Bool(b)) => {
                        explicit_override_dof_max_far_blur = Some(*b);
                    }
                    (
                        "bOverride_DOF_BlurKernelSize" | "bOverride_DOF_BlurBloomKernelSize",
                        PropValue::Bool(b),
                    ) => {
                        explicit_override_dof_blur_kernel_size = Some(*b);
                    }
                    ("Scene_TonemapperScale", PropValue::Float(v)) if v.is_finite() => {
                        explicit_tonemapper_scale = Some(*v);
                    }
                    ("Bloom_ScreenBlendThreshold", PropValue::Float(v)) if v.is_finite() => {
                        explicit_bloom_screen_blend_threshold = Some(*v);
                    }
                    ("bEnableDOF", PropValue::Bool(b)) => {
                        explicit_enable_dof = Some(*b);
                    }
                    ("DOF_FocusDistance", PropValue::Float(v)) if v.is_finite() => {
                        explicit_dof_focus_distance = Some(*v);
                    }
                    ("DOF_FocusInnerRadius", PropValue::Float(v)) if v.is_finite() => {
                        explicit_dof_focus_inner_radius = Some(*v);
                    }
                    ("DOF_FalloffExponent", PropValue::Float(v)) if v.is_finite() => {
                        explicit_dof_falloff_exponent = Some(*v);
                    }
                    ("DOF_MaxNearBlurAmount", PropValue::Float(v)) if v.is_finite() => {
                        explicit_dof_max_near_blur_amount = Some(*v);
                    }
                    ("DOF_MaxFarBlurAmount", PropValue::Float(v)) if v.is_finite() => {
                        explicit_dof_max_far_blur_amount = Some(*v);
                    }
                    ("DOF_BlurKernelSize" | "DOF_BlurBloomKernelSize", PropValue::Float(v))
                        if v.is_finite() =>
                    {
                        explicit_dof_blur_kernel_size = Some(*v);
                    }
                    ("Scene_Colorize", PropValue::Struct { fields: cf, .. }) => {
                        if let Some(rgb) = tagged_color_or_vec3_fields(cf)
                            && rgb[0].max(rgb[1]).max(rgb[2]) > 1e-4
                        {
                            explicit_colorize = Some(rgb);
                        }
                    }
                    ("RimShader_Color", PropValue::Struct { fields: rf, .. }) => {
                        if let Some(rgb) = tagged_color_or_vec3_fields(rf)
                            && rgb[0].max(rgb[1]).max(rgb[2]) > 1e-4
                        {
                            explicit_rim_shader_color = Some(rgb);
                        }
                    }
                    _ => {}
                }
            }
            break;
        }
    }
    RawPostProcessTags {
        parsed_tags: true,
        has_explicit_settings,
        explicit_tonemapper_scale,
        explicit_colorize,
        explicit_rim_shader_color,
        explicit_bloom_screen_blend_threshold,
        explicit_enable_dof,
        explicit_dof_focus_distance,
        explicit_dof_focus_inner_radius,
        explicit_dof_falloff_exponent,
        explicit_dof_max_near_blur_amount,
        explicit_dof_max_far_blur_amount,
        explicit_dof_blur_kernel_size,
        explicit_override_tonemapper,
        explicit_override_colorize,
        explicit_override_rim,
        explicit_override_bloom_screen_blend,
        explicit_override_enable_dof,
        explicit_override_dof_focus_distance,
        explicit_override_dof_focus_inner_radius,
        explicit_override_dof_falloff_exponent,
        explicit_override_dof_max_near_blur,
        explicit_override_dof_max_far_blur,
        explicit_override_dof_blur_kernel_size,
        actor_entries: Some(tagged.entries),
    }
}

/// Parses a `PostProcessSettings` struct and its UE3 `bOverride_*` mask directly from raw tagged
/// `PropEntry` fields (fallback for minimal/synthetic packages without full Engine CDO schemas).
///
/// Any explicitly serialized `bOverride_*` boolean is honored verbatim; in CDO-less synthetic
/// packages where a property tag (e.g. `Scene_TonemapperScale`, `Scene_Colorize`, `RimShader_Color`,
/// `ColorGrading_LookupTable`) is authored without a corresponding `bOverride_*` tag, that field's
/// override bit defaults to `true`.
fn parse_post_process_tagged_fields_with_mask(
    defs: &DefStore,
    scene: &Scene,
    package: PackageId,
    fields: &[PropEntry],
) -> (PostProcessSettings, PostProcessOverrideMask) {
    let mut out = PostProcessSettings::default();
    let mut mask = PostProcessOverrideMask::ue3_defaults();
    let mut explicit_override_tonemap = None;
    let mut explicit_override_colorize = None;
    let mut explicit_override_rim = None;
    let mut explicit_override_lut = None;
    let mut explicit_override_bloom_screen_blend = None;
    let mut explicit_override_enable_dof = None;
    let mut explicit_override_dof_focus_distance = None;
    let mut explicit_override_dof_focus_inner_radius = None;
    let mut explicit_override_dof_falloff_exponent = None;
    let mut explicit_override_dof_max_near_blur = None;
    let mut explicit_override_dof_max_far_blur = None;
    let mut explicit_override_dof_blur_kernel_size = None;
    out.has_explicit_settings = !fields.is_empty();
    for f in fields {
        match (f.name.as_str(), &f.value) {
            ("bOverride_EnableBloom", PropValue::Bool(b)) => mask.enable_bloom = *b,
            ("bOverride_Bloom_Scale", PropValue::Bool(b)) => mask.bloom_scale = *b,
            ("bOverride_Bloom_Threshold", PropValue::Bool(b)) => mask.bloom_threshold = *b,
            ("bOverride_Bloom_Tint", PropValue::Bool(b)) => mask.bloom_tint = *b,
            ("bOverride_Bloom_ScreenBlendThreshold", PropValue::Bool(b)) => {
                explicit_override_bloom_screen_blend = Some(*b);
                mask.bloom_screen_blend_threshold = *b;
            }
            ("bOverride_EnableDOF", PropValue::Bool(b)) => {
                explicit_override_enable_dof = Some(*b);
                mask.enable_dof = *b;
            }
            ("bOverride_DOF_FocusDistance", PropValue::Bool(b)) => {
                explicit_override_dof_focus_distance = Some(*b);
                mask.dof_focus_distance = *b;
            }
            ("bOverride_DOF_FocusInnerRadius", PropValue::Bool(b)) => {
                explicit_override_dof_focus_inner_radius = Some(*b);
                mask.dof_focus_inner_radius = *b;
            }
            ("bOverride_DOF_FalloffExponent", PropValue::Bool(b)) => {
                explicit_override_dof_falloff_exponent = Some(*b);
                mask.dof_falloff_exponent = *b;
            }
            ("bOverride_DOF_MaxNearBlurAmount", PropValue::Bool(b)) => {
                explicit_override_dof_max_near_blur = Some(*b);
                mask.dof_max_near_blur_amount = *b;
            }
            ("bOverride_DOF_MaxFarBlurAmount", PropValue::Bool(b)) => {
                explicit_override_dof_max_far_blur = Some(*b);
                mask.dof_max_far_blur_amount = *b;
            }
            (
                "bOverride_DOF_BlurKernelSize" | "bOverride_DOF_BlurBloomKernelSize",
                PropValue::Bool(b),
            ) => {
                explicit_override_dof_blur_kernel_size = Some(*b);
                mask.dof_blur_kernel_size = *b;
            }
            ("bOverride_Scene_TonemapperScale", PropValue::Bool(b)) => {
                explicit_override_tonemap = Some(*b);
                mask.tonemapper_scale = *b;
            }
            ("bOverride_Scene_Desaturation", PropValue::Bool(b)) => mask.desaturation = *b,
            ("bOverride_Scene_Shadows", PropValue::Bool(b)) => mask.shadows = *b,
            ("bOverride_Scene_MidTones", PropValue::Bool(b)) => mask.mid_tones = *b,
            ("bOverride_Scene_HighLights", PropValue::Bool(b)) => mask.high_lights = *b,
            ("bOverride_Scene_Colorize", PropValue::Bool(b)) => {
                explicit_override_colorize = Some(*b);
                mask.colorize = *b;
            }
            ("bOverride_OverrideRimShaderColor", PropValue::Bool(b)) => {
                explicit_override_rim = Some(*b);
                mask.rim_shader_color = *b;
            }
            ("bOverride_Scene_ColorGradingLUT", PropValue::Bool(b)) => {
                explicit_override_lut = Some(*b);
                mask.color_grading_lut = *b;
            }
            ("bEnableBloom", PropValue::Bool(b)) => out.enable_bloom = *b,
            ("Bloom_Scale", PropValue::Float(v)) if v.is_finite() => out.bloom_scale = *v,
            ("Bloom_Threshold", PropValue::Float(v)) if v.is_finite() => out.bloom_threshold = *v,
            ("Bloom_Tint", PropValue::Struct { fields: cf, .. }) => {
                if let Some(rgb) = tagged_color_or_vec3_fields(cf) {
                    out.bloom_tint = rgb;
                }
            }
            ("Bloom_ScreenBlendThreshold", PropValue::Float(v)) if v.is_finite() => {
                out.bloom_screen_blend_threshold = *v;
                if explicit_override_bloom_screen_blend.is_none() {
                    mask.bloom_screen_blend_threshold = true;
                }
            }
            ("bEnableDOF", PropValue::Bool(b)) => {
                out.enable_dof = *b;
                if explicit_override_enable_dof.is_none() {
                    mask.enable_dof = true;
                }
            }
            ("DOF_FocusDistance", PropValue::Float(v)) if v.is_finite() => {
                out.dof_focus_distance = *v;
                if explicit_override_dof_focus_distance.is_none() {
                    mask.dof_focus_distance = true;
                }
            }
            ("DOF_FocusInnerRadius", PropValue::Float(v)) if v.is_finite() => {
                out.dof_focus_inner_radius = *v;
                if explicit_override_dof_focus_inner_radius.is_none() {
                    mask.dof_focus_inner_radius = true;
                }
            }
            ("DOF_FalloffExponent", PropValue::Float(v)) if v.is_finite() => {
                out.dof_falloff_exponent = *v;
                if explicit_override_dof_falloff_exponent.is_none() {
                    mask.dof_falloff_exponent = true;
                }
            }
            ("DOF_MaxNearBlurAmount", PropValue::Float(v)) if v.is_finite() => {
                out.dof_max_near_blur_amount = *v;
                if explicit_override_dof_max_near_blur.is_none() {
                    mask.dof_max_near_blur_amount = true;
                }
            }
            ("DOF_MaxFarBlurAmount", PropValue::Float(v)) if v.is_finite() => {
                out.dof_max_far_blur_amount = *v;
                if explicit_override_dof_max_far_blur.is_none() {
                    mask.dof_max_far_blur_amount = true;
                }
            }
            ("DOF_BlurKernelSize" | "DOF_BlurBloomKernelSize", PropValue::Float(v))
                if v.is_finite() =>
            {
                out.dof_blur_kernel_size = *v;
                if explicit_override_dof_blur_kernel_size.is_none() {
                    mask.dof_blur_kernel_size = true;
                }
            }
            ("Scene_TonemapperScale", PropValue::Float(v)) if v.is_finite() => {
                out.tonemapper_scale = *v;
                if explicit_override_tonemap.is_none() {
                    mask.tonemapper_scale = true;
                }
            }
            ("Scene_Desaturation", PropValue::Float(v)) if v.is_finite() => out.desaturation = *v,
            ("Scene_Shadows", PropValue::Struct { fields: vf, .. }) => {
                if let Some(rgb) = tagged_vec3_or_linear_fields(vf) {
                    out.shadows = rgb;
                }
            }
            ("Scene_MidTones", PropValue::Struct { fields: vf, .. }) => {
                if let Some(rgb) = tagged_vec3_or_linear_fields(vf) {
                    out.mid_tones = rgb;
                }
            }
            ("Scene_HighLights", PropValue::Struct { fields: vf, .. }) => {
                if let Some(rgb) = tagged_vec3_or_linear_fields(vf) {
                    out.high_lights = rgb;
                }
            }
            ("Scene_Colorize", PropValue::Struct { fields: cf, .. }) => {
                if let Some(rgb) = tagged_color_or_vec3_fields(cf)
                    && rgb[0].max(rgb[1]).max(rgb[2]) > 1e-4
                {
                    out.colorize = rgb;
                    if explicit_override_colorize.is_none() {
                        mask.colorize = true;
                    }
                }
            }
            ("RimShader_Color", PropValue::Struct { fields: rf, .. }) => {
                if let Some(rgb) = tagged_color_or_vec3_fields(rf)
                    && rgb[0].max(rgb[1]).max(rgb[2]) > 1e-4
                {
                    out.rim_shader_color = Some(rgb);
                    if explicit_override_rim.is_none() {
                        mask.rim_shader_color = true;
                    }
                }
            }
            ("ColorGrading_LookupTable", PropValue::Object(obj_idx)) if *obj_idx != 0 => {
                let pkg = defs.packages().get(package);
                let path = if *obj_idx > 0 {
                    scene::full_path(pkg, *obj_idx).ok()
                } else {
                    pkg.path_of(*obj_idx).ok()
                };
                out.color_grading_lut = path;
                out.color_grading_lut_holder = if *obj_idx > 0 {
                    Some((package, *obj_idx))
                } else {
                    None
                };
                if explicit_override_lut.is_none() {
                    mask.color_grading_lut = true;
                }
                let _ = scene;
            }
            _ => {}
        }
    }
    if !mask.colorize {
        out.colorize = [1.0, 1.0, 1.0];
    }
    if !mask.tonemapper_scale {
        // Preserve unset (0.0) when `bOverride_Scene_TonemapperScale == false` so
        // `postprocess.rs::effective_tonemapper_scale()` uses cooked `Startup.upk`
        // `UberPostProcessEffect_0.TonemapperScale = 1.1`.
        out.tonemapper_scale = 0.0;
    }
    if !mask.rim_shader_color {
        out.rim_shader_color = None;
    }
    if !mask.bloom_screen_blend_threshold {
        out.bloom_screen_blend_threshold = DEFAULT_BLOOM_SCREEN_BLEND_THRESHOLD;
    }
    if !mask.enable_dof {
        out.enable_dof = false;
    }
    if !mask.dof_focus_distance {
        out.dof_focus_distance = 0.0;
    }
    if !mask.dof_focus_inner_radius {
        out.dof_focus_inner_radius = 2000.0;
    }
    if !mask.dof_falloff_exponent {
        out.dof_falloff_exponent = 4.0;
    }
    if !mask.dof_max_near_blur_amount {
        out.dof_max_near_blur_amount = 0.0;
    }
    if !mask.dof_max_far_blur_amount {
        out.dof_max_far_blur_amount = 0.0;
    }
    if !mask.dof_blur_kernel_size {
        out.dof_blur_kernel_size = 16.0;
    }
    (out, mask)
}

/// Parses UE3 `bOverride_*` booleans from a `DefStore`-decoded `PostProcessSettings` struct value.
fn parse_post_process_override_mask(
    space: &ObjectSpace,
    pp_val: &Value,
    raw: &RawPostProcessTags,
) -> PostProcessOverrideMask {
    let mut mask = PostProcessOverrideMask::ue3_defaults();
    let read_flag = |name: &str, default: bool| -> bool {
        match struct_field(space, pp_val, name) {
            Some(Value::Bool(b)) => *b,
            _ => default,
        }
    };
    mask.enable_bloom = read_flag("bOverride_EnableBloom", mask.enable_bloom);
    mask.bloom_scale = read_flag("bOverride_Bloom_Scale", mask.bloom_scale);
    mask.bloom_threshold = read_flag("bOverride_Bloom_Threshold", mask.bloom_threshold);
    mask.bloom_tint = read_flag("bOverride_Bloom_Tint", mask.bloom_tint);
    mask.bloom_screen_blend_threshold = read_flag(
        "bOverride_Bloom_ScreenBlendThreshold",
        mask.bloom_screen_blend_threshold,
    ) || (raw.explicit_bloom_screen_blend_threshold.is_some()
        && raw.explicit_override_bloom_screen_blend != Some(false));
    mask.enable_dof = read_flag("bOverride_EnableDOF", mask.enable_dof)
        || (raw.explicit_enable_dof.is_some() && raw.explicit_override_enable_dof != Some(false));
    mask.dof_focus_distance = read_flag("bOverride_DOF_FocusDistance", mask.dof_focus_distance)
        || (raw.explicit_dof_focus_distance.is_some()
            && raw.explicit_override_dof_focus_distance != Some(false));
    mask.dof_focus_inner_radius =
        read_flag("bOverride_DOF_FocusInnerRadius", mask.dof_focus_inner_radius)
            || (raw.explicit_dof_focus_inner_radius.is_some()
                && raw.explicit_override_dof_focus_inner_radius != Some(false));
    mask.dof_falloff_exponent = read_flag("bOverride_DOF_FalloffExponent", mask.dof_falloff_exponent)
        || (raw.explicit_dof_falloff_exponent.is_some()
            && raw.explicit_override_dof_falloff_exponent != Some(false));
    mask.dof_max_near_blur_amount =
        read_flag("bOverride_DOF_MaxNearBlurAmount", mask.dof_max_near_blur_amount)
            || (raw.explicit_dof_max_near_blur_amount.is_some()
                && raw.explicit_override_dof_max_near_blur != Some(false));
    mask.dof_max_far_blur_amount =
        read_flag("bOverride_DOF_MaxFarBlurAmount", mask.dof_max_far_blur_amount)
            || (raw.explicit_dof_max_far_blur_amount.is_some()
                && raw.explicit_override_dof_max_far_blur != Some(false));
    mask.dof_blur_kernel_size = read_flag("bOverride_DOF_BlurKernelSize", mask.dof_blur_kernel_size)
        || read_flag("bOverride_DOF_BlurBloomKernelSize", false)
        || (raw.explicit_dof_blur_kernel_size.is_some()
            && raw.explicit_override_dof_blur_kernel_size != Some(false));
    mask.tonemapper_scale = read_flag("bOverride_Scene_TonemapperScale", mask.tonemapper_scale);
    mask.desaturation = read_flag("bOverride_Scene_Desaturation", mask.desaturation);
    mask.shadows = read_flag("bOverride_Scene_Shadows", mask.shadows);
    mask.mid_tones = read_flag("bOverride_Scene_MidTones", mask.mid_tones);
    mask.high_lights = read_flag("bOverride_Scene_HighLights", mask.high_lights);
    mask.colorize = read_flag("bOverride_Scene_Colorize", mask.colorize);
    mask.color_grading_lut = read_flag("bOverride_Scene_ColorGradingLUT", mask.color_grading_lut);
    let override_rim_flag = read_flag("bOverride_OverrideRimShaderColor", false);
    let enable_rim_override = read_flag("bOverrideRimShaderColor", false);
    mask.rim_shader_color = override_rim_flag && (enable_rim_override || raw.explicit_rim_shader_color.is_some());
    mask
}

/// Applies explicit serialized tag metadata (`has_explicit_settings`, `Scene_Colorize`,
/// `RimShader_Color`, `Bloom_ScreenBlendThreshold`, and `DOF_*`) on top of a `DefStore`-decoded
/// `PostProcessSettings` so CDO defaults never impersonate authored overrides.
fn apply_raw_pp_metadata(settings: &mut PostProcessSettings, raw: &RawPostProcessTags) {
    if !raw.parsed_tags {
        settings.has_explicit_settings = true;
        if settings.colorize[0].max(settings.colorize[1]).max(settings.colorize[2]) <= 1e-4 {
            settings.colorize = [1.0, 1.0, 1.0];
        }
        return;
    }
    settings.has_explicit_settings = raw.has_explicit_settings;
    if let Some(c) = raw.explicit_colorize {
        settings.colorize = c;
    } else if settings.colorize[0].max(settings.colorize[1]).max(settings.colorize[2]) <= 1e-4 {
        settings.colorize = [1.0, 1.0, 1.0];
    }
    settings.rim_shader_color = raw.explicit_rim_shader_color;
    if let Some(v) = raw.explicit_bloom_screen_blend_threshold {
        settings.bloom_screen_blend_threshold = v;
    }
    if let Some(b) = raw.explicit_enable_dof {
        settings.enable_dof = b;
    }
    if let Some(v) = raw.explicit_dof_focus_distance {
        settings.dof_focus_distance = v;
    }
    if let Some(v) = raw.explicit_dof_focus_inner_radius {
        settings.dof_focus_inner_radius = v;
    }
    if let Some(v) = raw.explicit_dof_falloff_exponent {
        settings.dof_falloff_exponent = v;
    }
    // Never let UE3's Engine.upk CDO default `DOF_MaxNearBlurAmount = 1.0` leak onto volumes that
    // did not explicitly author near blur; honor explicit values only.
    if let Some(v) = raw.explicit_dof_max_near_blur_amount {
        settings.dof_max_near_blur_amount = v;
    } else if raw.explicit_override_dof_max_near_blur != Some(true) {
        settings.dof_max_near_blur_amount = 0.0;
    }
    if let Some(v) = raw.explicit_dof_max_far_blur_amount {
        settings.dof_max_far_blur_amount = v;
    } else if !settings.enable_dof && raw.explicit_override_dof_max_far_blur != Some(true) {
        settings.dof_max_far_blur_amount = 0.0;
    }
    if let Some(v) = raw.explicit_dof_blur_kernel_size {
        settings.dof_blur_kernel_size = v;
    }
}

/// Reads `WorldInfo.DefaultPostProcessSettings` from export `index` at `PropertyPrefix::PlacedActor`.
fn read_world_info_post_process(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    package: PackageId,
    index: i32,
    level: &str,
    path: &str,
) -> Result<Option<PostProcessSettings>, String> {
    let raw = inspect_serialized_pp_tags(defs.packages().get(package), index, "DefaultPostProcessSettings");
    if let Ok(actor) = defs.load_export(space, package, index, PropertyPrefix::PlacedActor) {
        let Some(pp_val) = read(space, actor, "DefaultPostProcessSettings")? else {
            return Ok(None);
        };
        let mut settings = parse_post_process_struct(defs, space, scene, pp_val);
        let mask = parse_post_process_override_mask(space, pp_val, &raw);
        apply_raw_pp_metadata(&mut settings, &raw);
        // `WorldInfo.DefaultPostProcessSettings` is the base level fallback rather than an overlay
        // `PostProcessVolume`: preserve explicitly serialized `Scene_TonemapperScale`, `Scene_Colorize`,
        // and `RimShader_Color` unless their corresponding `bOverride_*` tag was explicitly set to
        // `false` (matching the raw-tagged fallback; **UNVERIFIED**).
        let keep_colorize = mask.colorize
            || (raw.explicit_colorize.is_some() && raw.explicit_override_colorize != Some(false));
        let keep_tonemapper = mask.tonemapper_scale
            || (raw.explicit_tonemapper_scale.is_some()
                && raw.explicit_override_tonemapper != Some(false));
        let keep_rim = mask.rim_shader_color
            || (raw.explicit_rim_shader_color.is_some() && raw.explicit_override_rim != Some(false));
        if !keep_colorize {
            settings.colorize = [1.0, 1.0, 1.0];
        }
        if !keep_tonemapper {
            // Preserve unset (0.0) when `bOverride_Scene_TonemapperScale == false` so
            // `postprocess.rs::effective_tonemapper_scale()` uses cooked `Startup.upk`
            // `UberPostProcessEffect_0.TonemapperScale = 1.1`.
            settings.tonemapper_scale = 0.0;
        }
        if !keep_rim {
            settings.rim_shader_color = None;
        }
        settings.source = format!("{level}:{path}");
        settings.b_unbound = true;
        settings.priority = 0.0;
        return Ok(Some(settings));
    }

    // Raw tagged fallback for minimal/synthetic packages without Engine CDO schemas.
    let Some(entries) = raw.actor_entries.as_deref() else {
        return Ok(None);
    };
    let mut settings = entries
        .iter()
        .find_map(|e| match (e.name.as_str(), &e.value) {
            ("DefaultPostProcessSettings", PropValue::Struct { fields, .. }) => {
                Some(parse_post_process_tagged_fields_with_mask(defs, scene, package, fields).0)
            }
            _ => None,
        })
        .unwrap_or_default();
    settings.source = format!("{level}:{path}");
    settings.b_unbound = true;
    settings.priority = 0.0;
    Ok(Some(settings))
}

/// Reads an enabled `Engine.PostProcessVolume`'s `Settings`, `bUnbound`, `Priority`, and (when
/// bounded) its world-space AABB from `BrushComponent.BrushAggGeom` / `Brush` `Model` bounds
/// transformed by the actor's `Location` / `Rotation` / `DrawScale` / `DrawScale3D`.
fn read_post_process_volume(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    package: PackageId,
    index: i32,
    level: &str,
    path: &str,
) -> Result<Option<(PostProcessSettings, Option<BoundedPostProcessVolume>)>, String> {
    let raw = inspect_serialized_pp_tags(defs.packages().get(package), index, "Settings");
    let mut blend_radius = 0.0f32;
    let mut blend_weight = 1.0f32;
    let mut location = [0.0f32; 3];
    let mut rotation = Rotator::default();
    let mut draw_scale = 1.0f32;
    let mut draw_scale_3d = [1.0f32; 3];
    let mut brush_comp_ref: Option<i32> = None;
    let mut brush_model_ref: Option<i32> = None;

    if let Some(entries) = raw.actor_entries.as_deref() {
        for e in entries {
            match (e.name.as_str(), &e.value) {
                ("BlendRadius", PropValue::Float(f)) if f.is_finite() && *f >= 0.0 => {
                    blend_radius = *f;
                }
                ("BlendWeight", PropValue::Float(f)) if f.is_finite() => {
                    blend_weight = f.clamp(0.0, 1.0);
                }
                ("Location", PropValue::Struct { fields, .. }) => {
                    if let Some(v) = tagged_vec3_fields(fields) {
                        location = v;
                    }
                }
                ("Rotation", PropValue::Struct { fields, .. }) => {
                    rotation = tagged_rotator_fields(fields);
                }
                ("DrawScale", PropValue::Float(f)) if f.is_finite() && *f != 0.0 => {
                    draw_scale = *f;
                }
                ("DrawScale3D", PropValue::Struct { fields, .. }) => {
                    if let Some(v) = tagged_vec3_fields(fields) {
                        draw_scale_3d = v;
                    }
                }
                ("BrushComponent", PropValue::Object(r)) if *r > 0 => {
                    brush_comp_ref = Some(*r);
                }
                ("Brush", PropValue::Object(r)) if *r > 0 => {
                    brush_model_ref = Some(*r);
                }
                _ => {}
            }
        }
    }

    let (settings, override_mask) = if let Ok(actor) = defs.load_export(space, package, index, PropertyPrefix::PlacedActor) {
        if matches!(read_bool(space, actor, "bEnabled"), Ok(false)) {
            return Ok(None);
        }
        let b_unbound = read_bool(space, actor, "bUnbound").unwrap_or(false);
        let priority = read_float(space, actor, "Priority").unwrap_or(0.0);
        if let Ok(r) = read_float(space, actor, "BlendRadius")
            && r.is_finite()
            && r >= 0.0
        {
            blend_radius = r;
        }
        if let Ok(w) = read_float(space, actor, "BlendWeight")
            && w.is_finite()
        {
            blend_weight = w.clamp(0.0, 1.0);
        }
        if let Ok(loc) = read_vec3(space, actor, "Location") {
            location = loc;
        }
        if let Ok(rot) = read_rotator(space, actor, "Rotation") {
            rotation = rot;
        }
        if let Ok(ds) = read_float(space, actor, "DrawScale")
            && ds.is_finite()
            && ds != 0.0
        {
            draw_scale = ds;
        }
        if let Ok(ds3) = read_vec3(space, actor, "DrawScale3D") {
            draw_scale_3d = ds3;
        }
        let Some(pp_val) = read(space, actor, "Settings")? else {
            return Ok(None);
        };
        let mut settings = parse_post_process_struct(defs, space, scene, pp_val);
        let mask = parse_post_process_override_mask(space, pp_val, &raw);
        apply_raw_pp_metadata(&mut settings, &raw);
        // `WorldInfo.DefaultPostProcessSettings` is the base level fallback rather than an overlay
        // `PostProcessVolume`: preserve explicitly serialized `Scene_TonemapperScale`, `Scene_Colorize`,
        // and `RimShader_Color` unless their corresponding `bOverride_*` tag was explicitly set to
        // `false` (matching the raw-tagged fallback; **UNVERIFIED**).
        let keep_colorize = mask.colorize
            || (raw.explicit_colorize.is_some() && raw.explicit_override_colorize != Some(false));
        let keep_tonemapper = mask.tonemapper_scale
            || (raw.explicit_tonemapper_scale.is_some()
                && raw.explicit_override_tonemapper != Some(false));
        let keep_rim = mask.rim_shader_color
            || (raw.explicit_rim_shader_color.is_some() && raw.explicit_override_rim != Some(false));
        if !keep_colorize {
            settings.colorize = [1.0, 1.0, 1.0];
        }
        if !keep_tonemapper {
            // Preserve unset (0.0) when `bOverride_Scene_TonemapperScale == false` so
            // `postprocess.rs::effective_tonemapper_scale()` uses cooked `Startup.upk`
            // `UberPostProcessEffect_0.TonemapperScale = 1.1`.
            settings.tonemapper_scale = 0.0;
        }
        if !keep_rim {
            settings.rim_shader_color = None;
        }
        settings.source = format!("{level}:{path}");
        settings.b_unbound = b_unbound;
        settings.priority = if priority.is_finite() { priority } else { 0.0 };
        (settings, mask)
    } else {
        // Raw tagged fallback for minimal/synthetic packages without Engine CDO schemas.
        let Some(entries) = raw.actor_entries.as_deref() else {
            return Ok(None);
        };
        let mut enabled = true;
        let mut b_unbound = false;
        let mut priority = 0.0f32;
        let mut parsed: Option<(PostProcessSettings, PostProcessOverrideMask)> = None;
        for e in entries {
            match (e.name.as_str(), &e.value) {
                ("bEnabled", PropValue::Bool(b)) => enabled = *b,
                ("bUnbound", PropValue::Bool(b)) => b_unbound = *b,
                ("Priority", PropValue::Float(f)) if f.is_finite() => priority = *f,
                ("Settings", PropValue::Struct { fields, .. }) => {
                    parsed = Some(parse_post_process_tagged_fields_with_mask(
                        defs, scene, package, fields,
                    ));
                }
                _ => {}
            }
        }
        if !enabled {
            return Ok(None);
        }
        let Some((mut settings, mask)) = parsed else {
            return Ok(None);
        };
        settings.source = format!("{level}:{path}");
        settings.b_unbound = b_unbound;
        settings.priority = priority;
        (settings, mask)
    };

    let bounded = if !settings.b_unbound {
        let pkg = defs.packages().get(package);
        decode_post_process_volume_world_bounds(
            pkg,
            index,
            brush_comp_ref,
            brush_model_ref,
            location,
            rotation,
            draw_scale,
            draw_scale_3d,
        )
        .map(|(min_uu, max_uu)| {
            BoundedPostProcessVolume::new(settings.clone(), min_uu, max_uu, blend_radius)
                .with_blend_weight(blend_weight)
                .with_override_mask(override_mask)
        })
    } else {
        None
    };

    Ok(Some((settings, bounded)))
}

/// Decodes the world-space AABB `(min_uu, max_uu)` of a bounded `Engine.PostProcessVolume` from its
/// `BrushComponent` (`BrushAggGeom.ConvexElems` / `BoxElems`) or `Brush` `Engine.Model` native
/// `FBoxSphereBounds` / `Points`, transformed by the actor's `Location`, `Rotation`, `DrawScale`,
/// and `DrawScale3D` (**UNVERIFIED** host approximation).
#[allow(clippy::too_many_arguments)]
fn decode_post_process_volume_world_bounds(
    pkg: &Package,
    actor_index: i32,
    brush_comp_ref: Option<i32>,
    mut brush_model_ref: Option<i32>,
    location: [f32; 3],
    rotation: Rotator,
    draw_scale: f32,
    draw_scale_3d: [f32; 3],
) -> Option<([f32; 3], [f32; 3])> {
    // 1. Resolve BrushComponent export (explicit property or child export with outer == actor_index).
    let comp_idx = brush_comp_ref.or_else(|| find_child_export_of_class(pkg, actor_index, "BrushComponent"));

    let mut local_points: Vec<[f32; 3]> = Vec::new();
    if let Some(c_idx) = comp_idx {
        let comp_tagged = props::read_tagged(pkg, c_idx, PropertyPrefix::Component.bytes(), &BrushBoundsArrayTyper)
            .or_else(|_| props::read_tagged(pkg, c_idx, PropertyPrefix::Ordinary.bytes(), &BrushBoundsArrayTyper));
        if let Ok(tagged) = comp_tagged {
            for e in &tagged.entries {
                match (e.name.as_str(), &e.value) {
                    ("Brush", PropValue::Object(r)) if *r > 0 && brush_model_ref.is_none() => {
                        brush_model_ref = Some(*r);
                    }
                    ("BrushAggGeom", PropValue::Struct { fields, .. }) => {
                        collect_brush_agg_geom_points(fields, &mut local_points);
                    }
                    _ => {}
                }
            }
        }
    }

    // 2. Fallback: Engine.Model native FBoxSphereBounds (or Points bulk array) when BrushAggGeom is absent.
    if local_points.is_empty() {
        let model_idx = brush_model_ref.or_else(|| find_child_export_of_class(pkg, actor_index, "Model"));
        if let Some(m_idx) = model_idx {
            collect_model_bounds_points(pkg, m_idx, &mut local_points);
        }
    }

    if local_points.is_empty() {
        return None;
    }

    // 3. Transform every local vertex/corner through the UE3 actor affine transform into world space.
    let affine = frame::Placement::new(location, rotation, draw_scale, draw_scale_3d).affine()?;
    let mut min_w = [f64::INFINITY; 3];
    let mut max_w = [f64::NEG_INFINITY; 3];
    let mut count = 0usize;
    for p in local_points {
        if !p.iter().all(|c| c.is_finite()) {
            continue;
        }
        let w = affine.point([f64::from(p[0]), f64::from(p[1]), f64::from(p[2])]);
        if !w.iter().all(|c| c.is_finite()) {
            continue;
        }
        for axis in 0..3 {
            if w[axis] < min_w[axis] {
                min_w[axis] = w[axis];
            }
            if w[axis] > max_w[axis] {
                max_w[axis] = w[axis];
            }
        }
        count += 1;
    }
    if count == 0 {
        return None;
    }
    let min_f = [min_w[0] as f32, min_w[1] as f32, min_w[2] as f32];
    let max_f = [max_w[0] as f32, max_w[1] as f32, max_w[2] as f32];
    if !min_f.iter().chain(&max_f).all(|c| c.is_finite()) {
        return None;
    }
    // Reject completely collapsed zero-volume boxes.
    let extent_sum = (max_f[0] - min_f[0]).abs() + (max_f[1] - min_f[1]).abs() + (max_f[2] - min_f[2]).abs();
    if extent_sum <= 1e-4 {
        return None;
    }
    Some((min_f, max_f))
}

fn find_child_export_of_class(pkg: &Package, outer_index: i32, class_leaf: &str) -> Option<i32> {
    let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    (1..=count).find(|&i| {
        let Ok(obj) = pkg.object(i) else {
            return false;
        };
        if obj.outer != outer_index || obj.class == 0 {
            return false;
        }
        pkg.path_of(obj.class)
            .ok()
            .and_then(|c| c.rsplit('.').next().map(|leaf| leaf == class_leaf))
            .unwrap_or(false)
    })
}

fn push_aabb_corners(min: [f32; 3], max: [f32; 3], out: &mut Vec<[f32; 3]>) {
    let xs = [min[0].min(max[0]), min[0].max(max[0])];
    let ys = [min[1].min(max[1]), min[1].max(max[1])];
    let zs = [min[2].min(max[2]), min[2].max(max[2])];
    for &x in &xs {
        for &y in &ys {
            for &z in &zs {
                out.push([x, y, z]);
            }
        }
    }
}

/// Extracts local-space vertices or box corners from `KAggregateGeom` (`ConvexElems` / `BoxElems`).
fn collect_brush_agg_geom_points(agg_fields: &[PropEntry], out: &mut Vec<[f32; 3]>) {
    for entry in agg_fields {
        match (entry.name.as_str(), &entry.value) {
            ("ConvexElems", PropValue::Array(elems)) => {
                for elem in elems {
                    let PropValue::Struct { fields: efields, .. } = elem else {
                        continue;
                    };
                    // Prefer VertexData for exact rotated-hull AABB; fall back to ElemBox corners.
                    let before = out.len();
                    if let Some(PropValue::Array(verts)) = efields.iter().find_map(|f| {
                        (f.name == "VertexData").then_some(&f.value)
                    }) {
                        for v in verts {
                            if let PropValue::Struct { fields: vf, .. } = v
                                && let Some(pt) = tagged_vec3_fields(vf)
                            {
                                out.push(pt);
                            }
                        }
                    }
                    if out.len() == before
                        && let Some(PropValue::Struct { fields: bf, .. }) =
                            efields.iter().find_map(|f| (f.name == "ElemBox").then_some(&f.value))
                    {
                        let valid = bf
                            .iter()
                            .find_map(|f| match (f.name.as_str(), &f.value) {
                                ("IsValid", PropValue::Byte(v)) => Some(*v != 0),
                                _ => None,
                            })
                            .unwrap_or(true);
                        if valid {
                            let min_v = bf.iter().find_map(|f| match (f.name.as_str(), &f.value) {
                                ("Min", PropValue::Struct { fields, .. }) => tagged_vec3_fields(fields),
                                _ => None,
                            });
                            let max_v = bf.iter().find_map(|f| match (f.name.as_str(), &f.value) {
                                ("Max", PropValue::Struct { fields, .. }) => tagged_vec3_fields(fields),
                                _ => None,
                            });
                            if let (Some(lo), Some(hi)) = (min_v, max_v) {
                                push_aabb_corners(lo, hi, out);
                            }
                        }
                    }
                }
            }
            ("BoxElems", PropValue::Array(elems)) => {
                for elem in elems {
                    let PropValue::Struct { fields: bfields, .. } = elem else {
                        continue;
                    };
                    let mut center = [0.0f32; 3];
                    let mut half = [0.0f32; 3];
                    let mut got_dim = false;
                    for f in bfields {
                        match (f.name.as_str(), &f.value) {
                            ("Center", PropValue::Struct { fields, .. }) => {
                                if let Some(v) = tagged_vec3_fields(fields) {
                                    center = v;
                                }
                            }
                            ("X", PropValue::Float(v)) if v.is_finite() && *v > 0.0 => {
                                half[0] = *v * 0.5;
                                got_dim = true;
                            }
                            ("Y", PropValue::Float(v)) if v.is_finite() && *v > 0.0 => {
                                half[1] = *v * 0.5;
                                got_dim = true;
                            }
                            ("Z", PropValue::Float(v)) if v.is_finite() && *v > 0.0 => {
                                half[2] = *v * 0.5;
                                got_dim = true;
                            }
                            _ => {}
                        }
                    }
                    if got_dim {
                        let lo = [center[0] - half[0], center[1] - half[1], center[2] - half[2]];
                        let hi = [center[0] + half[0], center[1] + half[1], center[2] + half[2]];
                        push_aabb_corners(lo, hi, out);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Extracts local-space AABB corners from an `Engine.Model` export's native `FBoxSphereBounds`
/// header (28 bytes right after `None`: `Origin[3]`, `BoxExtent[3]`, `SphereRadius`), falling
/// back to its bulk `Points` array if `FBoxSphereBounds` is zero.
fn collect_model_bounds_points(pkg: &Package, model_index: i32, out: &mut Vec<[f32; 3]>) {
    let Ok(obj) = pkg.object(model_index) else {
        return;
    };
    let (Ok(offset), Ok(size)) = (usize::try_from(obj.offset), usize::try_from(obj.size)) else {
        return;
    };
    let Some(end) = offset.checked_add(size) else {
        return;
    };
    let Some(payload) = pkg.data.get(offset..end) else {
        return;
    };
    let Ok(tagged) = props::read_tagged(pkg, model_index, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes) else {
        return;
    };
    let Some(native) = payload.get(tagged.end..) else {
        return;
    };
    // Native UModel layout (matching ow_assets::bsp::decode_model_native):
    // 28 bytes FBoxSphereBounds = Origin(3 f32), BoxExtent(3 f32), SphereRadius(f32).
    if native.len() < 28 {
        return;
    }
    let read_f32 = |buf: &[u8], at: usize| -> f32 {
        f32::from_le_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]])
    };
    let origin = [read_f32(native, 0), read_f32(native, 4), read_f32(native, 8)];
    let extent = [read_f32(native, 12), read_f32(native, 16), read_f32(native, 20)];
    let radius = read_f32(native, 24);
    if origin.iter().chain(&extent).all(|v| v.is_finite())
        && radius.is_finite()
        && extent.iter().all(|v| *v >= 0.0)
        && (extent[0] > 0.0 || extent[1] > 0.0 || extent[2] > 0.0)
    {
        let lo = [origin[0] - extent[0], origin[1] - extent[1], origin[2] - extent[2]];
        let hi = [origin[0] + extent[0], origin[1] + extent[1], origin[2] + extent[2]];
        push_aabb_corners(lo, hi, out);
        return;
    }

    // Fallback when FBoxSphereBounds is zero: skip Vectors bulk array (stride 12), read Points bulk array (stride 12).
    let read_i32 = |buf: &[u8], at: usize| -> Option<i32> {
        let s = buf.get(at..at + 4)?;
        Some(i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    };
    let mut pos = 28usize;
    let Some(vec_stride) = read_i32(native, pos) else { return };
    let Some(vec_count) = read_i32(native, pos + 4) else { return };
    if vec_stride != 12 || vec_count < 0 || vec_count > 1_000_000 {
        return;
    }
    let Some(vec_bytes) = (vec_count as usize).checked_mul(12) else { return };
    let Some(after_vecs) = pos.checked_add(8).and_then(|p| p.checked_add(vec_bytes)) else { return };
    pos = after_vecs;
    let Some(pt_stride) = read_i32(native, pos) else { return };
    let Some(pt_count) = read_i32(native, pos + 4) else { return };
    if pt_stride != 12 || pt_count <= 0 || pt_count > 1_000_000 {
        return;
    }
    let Some(pt_bytes) = (pt_count as usize).checked_mul(12) else { return };
    let Some(pt_start) = pos.checked_add(8) else { return };
    let Some(pt_end) = pt_start.checked_add(pt_bytes) else { return };
    if pt_end > native.len() {
        return;
    }
    for i in 0..(pt_count as usize) {
        let at = pt_start + i * 12;
        let pt = [read_f32(native, at), read_f32(native, at + 4), read_f32(native, at + 8)];
        if pt.iter().all(|c| c.is_finite()) {
            out.push(pt);
        }
    }
}

/// Parses fields from a decoded UE3 `PostProcessSettings` struct value.
fn parse_post_process_struct(
    defs: &DefStore,
    space: &ObjectSpace,
    scene: &Scene,
    pp_val: &Value,
) -> PostProcessSettings {
    let mut out = PostProcessSettings::default();
    if let Some(Value::Bool(b)) = struct_field(space, pp_val, "bEnableBloom") {
        out.enable_bloom = *b;
    }
    if let Some(Value::Float(f)) = struct_field(space, pp_val, "Bloom_Scale")
        && f.is_finite()
    {
        out.bloom_scale = *f;
    }
    if let Some(Value::Float(f)) = struct_field(space, pp_val, "Bloom_Threshold")
        && f.is_finite()
    {
        out.bloom_threshold = *f;
    }
    if let Some(tint_val) = struct_field(space, pp_val, "Bloom_Tint")
        && let Some(rgb) = read_struct_color_or_linear(space, tint_val)
    {
        out.bloom_tint = rgb;
    }
    if let Some(Value::Float(f)) = struct_field(space, pp_val, "Bloom_ScreenBlendThreshold")
        && f.is_finite()
        && *f > 0.0
    {
        out.bloom_screen_blend_threshold = *f;
    }
    if let Some(Value::Bool(b)) = struct_field(space, pp_val, "bEnableDOF") {
        out.enable_dof = *b;
    }
    if let Some(Value::Float(f)) = struct_field(space, pp_val, "DOF_FocusDistance")
        && f.is_finite()
    {
        out.dof_focus_distance = *f;
    }
    if let Some(Value::Float(f)) = struct_field(space, pp_val, "DOF_FocusInnerRadius")
        && f.is_finite()
    {
        out.dof_focus_inner_radius = *f;
    }
    if let Some(Value::Float(f)) = struct_field(space, pp_val, "DOF_FalloffExponent")
        && f.is_finite()
        && *f > 0.0
    {
        out.dof_falloff_exponent = *f;
    }
    if let Some(Value::Float(f)) = struct_field(space, pp_val, "DOF_MaxNearBlurAmount")
        && f.is_finite()
    {
        out.dof_max_near_blur_amount = *f;
    }
    if let Some(Value::Float(f)) = struct_field(space, pp_val, "DOF_MaxFarBlurAmount")
        && f.is_finite()
    {
        out.dof_max_far_blur_amount = *f;
    }
    if let Some(Value::Float(f)) = struct_field(space, pp_val, "DOF_BlurKernelSize")
        && f.is_finite()
        && *f > 0.0
    {
        out.dof_blur_kernel_size = *f;
    }
    if let Some(Value::Float(f)) = struct_field(space, pp_val, "DOF_BlurBloomKernelSize")
        && f.is_finite()
        && *f > 0.0
    {
        out.dof_blur_kernel_size = *f;
    }
    if let Some(Value::Float(f)) = struct_field(space, pp_val, "Scene_TonemapperScale")
        && f.is_finite()
    {
        out.tonemapper_scale = *f;
    }
    if let Some(Value::Float(f)) = struct_field(space, pp_val, "Scene_Desaturation")
        && f.is_finite()
    {
        out.desaturation = *f;
    }
    if let Some(v) = struct_field(space, pp_val, "Scene_Shadows")
        && let Some(rgb) = read_struct_vec3(space, v)
    {
        out.shadows = rgb;
    }
    if let Some(v) = struct_field(space, pp_val, "Scene_MidTones")
        && let Some(rgb) = read_struct_vec3(space, v)
    {
        out.mid_tones = rgb;
    }
    if let Some(v) = struct_field(space, pp_val, "Scene_HighLights")
        && let Some(rgb) = read_struct_vec3(space, v)
    {
        out.high_lights = rgb;
    }
    if let Some(v) = struct_field(space, pp_val, "Scene_Colorize")
        && let Some(rgb) = read_struct_color_or_linear(space, v).or_else(|| read_struct_vec3(space, v))
        && rgb.iter().all(|c| c.is_finite() && *c >= 0.0)
        && rgb[0].max(rgb[1]).max(rgb[2]) > 1e-4
    {
        out.colorize = rgb;
    }
    if let Some(v) = struct_field(space, pp_val, "RimShader_Color")
        && let Some(rgb) = read_struct_color_or_linear(space, v).or_else(|| read_struct_vec3(space, v))
        && rgb.iter().all(|c| c.is_finite() && *c >= 0.0)
        && rgb[0].max(rgb[1]).max(rgb[2]) > 1e-4
    {
        out.rim_shader_color = Some(rgb);
    }
    if let Some(Value::Object(Some(lut_ref))) = struct_field(space, pp_val, "ColorGrading_LookupTable") {
        let (path, holder) = resolve_lut_object(defs, space, scene, *lut_ref);
        out.color_grading_lut = path;
        out.color_grading_lut_holder = holder;
    }
    out
}

/// Reads an `FColor` (byte R/G/B -> linear RGB) or `FLinearColor` (float R/G/B) struct value.
fn read_struct_color_or_linear(space: &ObjectSpace, v: &Value) -> Option<[f32; 3]> {
    let byte = |c: &str| match struct_field(space, v, c) {
        Some(Value::Byte(b)) => Some(*b),
        _ => None,
    };
    if let (Some(r), Some(g), Some(b)) = (byte("R"), byte("G"), byte("B")) {
        return Some(linear_color([r, g, b]));
    }
    let flt = |c: &str| match struct_field(space, v, c) {
        Some(Value::Float(f)) if f.is_finite() => Some(*f),
        _ => None,
    };
    Some([flt("R")?, flt("G")?, flt("B")?])
}

/// Reads a `Vector` (`X, Y, Z`) struct value as `[f32; 3]`.
fn read_struct_vec3(space: &ObjectSpace, v: &Value) -> Option<[f32; 3]> {
    let comp = |c: &str| match struct_field(space, v, c) {
        Some(Value::Float(f)) if f.is_finite() => Some(*f),
        _ => None,
    };
    if let (Some(x), Some(y), Some(z)) = (comp("X"), comp("Y"), comp("Z")) {
        return Some([x, y, z]);
    }
    Some([comp("R")?, comp("G")?, comp("B")?])
}

/// Resolves a `ColorGrading_LookupTable` object handle to its full texture path and optional `(PackageId, export)`.
fn resolve_lut_object(
    defs: &DefStore,
    space: &ObjectSpace,
    scene: &Scene,
    lut_ref: ObjRef,
) -> (Option<String>, Option<(PackageId, i32)>) {
    let Ok(obj) = space.heap.get(lut_ref) else {
        return (defs.handle_path(lut_ref), None);
    };
    let (package, index) = match obj.origin {
        Origin::Export { package, index } | Origin::Resource { package, index } => (package, index),
        _ => return (defs.handle_path(lut_ref), None),
    };
    let pkg = defs.packages().get(package);
    let path = if index > 0 {
        scene::full_path(pkg, index).ok().or_else(|| defs.handle_path(lut_ref))
    } else if index < 0 {
        pkg.path_of(index).ok().or_else(|| defs.handle_path(lut_ref))
    } else {
        defs.handle_path(lut_ref)
    };
    if index > 0 {
        return (path, Some((package, index)));
    }
    // Import reference: search loaded level packages for an export matching `path` (case-insensitive).
    if let Some(target) = &path {
        let target_lc = target.to_ascii_lowercase();
        for level in &scene.levels {
            let lpkg = defs.packages().get(level.package);
            let count = i32::try_from(lpkg.exports.len()).unwrap_or(i32::MAX);
            for exp in 1..=count {
                let matches_full = scene::full_path(lpkg, exp)
                    .ok()
                    .is_some_and(|p| p.to_ascii_lowercase() == target_lc);
                let matches_rel = lpkg
                    .path_of(exp)
                    .ok()
                    .is_some_and(|p| p.to_ascii_lowercase() == target_lc);
                if matches_full || matches_rel {
                    return (path, Some((level.package, exp)));
                }
            }
        }
    }
    (path, None)
}

/// Pure-CPU multi-map diagnostic summary of extracted [`SceneLights`] invariants
/// (**UNVERIFIED** host-side parity audit helper).
#[derive(Debug, Clone, PartialEq)]
pub struct LightingAuditSummary {
    pub has_sun: bool,
    pub sun_unit_dir_ok: bool,
    pub sun_finite_nonneg_ok: bool,
    pub has_sky: bool,
    pub sky_finite_nonneg_ok: bool,
    pub dynamic_light_count: usize,
    pub valid_dynamic_light_count: usize,
    pub invalid_dynamic_light_count: usize,
    pub point_light_count: usize,
    pub spot_light_count: usize,
    pub static_baked_count: usize,
    pub height_fog_count: usize,
    pub active_height_fog_count: usize,
    pub exponential_fog_count: usize,
    pub kismet_fog_count: usize,
    pub fogs_finite_and_bounded: bool,
    pub has_world_info_pp: bool,
    pub unbound_pp_count: usize,
    pub bounded_pp_count: usize,
    pub effective_tonemapper_scale: f32,
    pub effective_bloom_scale: f32,
    pub pp_finite_and_bounded: bool,
    pub has_light_shafts: bool,
    pub light_shafts_active: bool,
    pub error_count: usize,
    pub all_invariants_ok: bool,
}

impl SceneLights {
    /// Computes a compact pure-CPU invariant audit summary for `self` (**UNVERIFIED** host-side
    /// parity audit helper).
    pub fn audit_summary(&self) -> LightingAuditSummary {
        let (has_sun, sun_unit_dir_ok, sun_finite_nonneg_ok) = match self.sun.as_ref() {
            Some(sun) => {
                let d = sun.toward();
                let len_sq =
                    f64::from(d[0]) * f64::from(d[0]) + f64::from(d[1]) * f64::from(d[1]) + f64::from(d[2]) * f64::from(d[2]);
                let len = sqrt_f64(len_sq);
                let unit_ok = d.iter().all(|c| c.is_finite()) && len.is_finite() && (len - 1.0).abs() <= 1e-3;
                let vals_ok = sun.color.iter().all(|c| c.is_finite() && *c >= 0.0)
                    && sun.brightness.is_finite()
                    && sun.brightness >= 0.0;
                (true, unit_ok, vals_ok)
            }
            None => (false, true, true),
        };

        let (has_sky, sky_finite_nonneg_ok) = match self.sky.as_ref() {
            Some(sky) => {
                let ok = sky.color.iter().all(|c| c.is_finite() && *c >= 0.0)
                    && sky.lower_color.iter().all(|c| c.is_finite() && *c >= 0.0)
                    && sky.brightness.is_finite()
                    && sky.brightness >= 0.0
                    && sky.lower_brightness.is_finite()
                    && sky.lower_brightness >= 0.0;
                (true, ok)
            }
            None => (false, true),
        };

        let mut valid_dynamic_light_count = 0usize;
        let mut invalid_dynamic_light_count = 0usize;
        let mut point_light_count = 0usize;
        let mut spot_light_count = 0usize;
        let mut static_baked_count = 0usize;
        for l in &self.dynamic_lights {
            if l.is_valid() {
                valid_dynamic_light_count += 1;
            } else {
                invalid_dynamic_light_count += 1;
            }
            match l.kind {
                DynamicLightKind::Point => point_light_count += 1,
                DynamicLightKind::Spot => spot_light_count += 1,
            }
            if l.is_static_baked {
                static_baked_count += 1;
            }
        }

        let mut active_height_fog_count = 0usize;
        let mut exponential_fog_count = 0usize;
        let mut kismet_fog_count = 0usize;
        let mut fogs_finite_and_bounded = true;
        for hf in &self.height_fogs {
            if !hf.kismet_activated {
                active_height_fog_count += 1;
            } else {
                kismet_fog_count += 1;
            }
            if hf.is_exponential {
                exponential_fog_count += 1;
            }
            let ok = hf.height.is_finite()
                && hf.color.iter().all(|c| c.is_finite() && *c >= 0.0)
                && hf.brightness.is_finite()
                && hf.brightness >= 0.0
                && hf.density.is_finite()
                && hf.density > 0.0
                && hf.start_distance.is_finite()
                && hf.start_distance >= 0.0
                && hf.extinction_distance.is_finite()
                && hf.extinction_distance >= hf.start_distance
                && hf.height_falloff.is_none_or(|f| f.is_finite() && f >= 0.0)
                && hf.max_opacity.is_none_or(|o| o.is_finite() && (0.0..=1.0).contains(&o))
                && hf.opposite_color.is_none_or(|c| c.iter().all(|v| v.is_finite() && *v >= 0.0))
                && hf.opposite_brightness.is_none_or(|b| b.is_finite() && b >= 0.0)
                && hf.light_terminator_angle.is_none_or(|a| a.is_finite() && (0.0..=180.0).contains(&a));
            fogs_finite_and_bounded &= ok;
        }

        let pp = self.post_process_for_camera([0.0, 0.0, 0.0]);
        let effective_tonemapper_scale = if pp.tonemapper_scale > 1e-4 {
            pp.tonemapper_scale
        } else {
            crate::postprocess::BL2_TONEMAPPER_DEFAULT_SCALE
        };
        let effective_bloom_scale = pp.bloom_scale;
        let pp_finite_and_bounded = effective_tonemapper_scale.is_finite()
            && (0.0..=4.0).contains(&effective_tonemapper_scale)
            && effective_bloom_scale.is_finite()
            && (0.0..=4.0).contains(&effective_bloom_scale)
            && pp.shadows.iter().all(|c| c.is_finite())
            && pp.mid_tones.iter().all(|c| c.is_finite())
            && pp.high_lights.iter().all(|c| c.is_finite())
            && pp.colorize.iter().all(|c| c.is_finite());

        let has_light_shafts = self.light_shafts.is_some();
        let light_shafts_active = self
            .light_shafts
            .as_ref()
            .is_some_and(LightShaftSettings::is_active);
        let error_count = self.errors.len();
        let all_invariants_ok = sun_unit_dir_ok
            && sun_finite_nonneg_ok
            && sky_finite_nonneg_ok
            && fogs_finite_and_bounded
            && pp_finite_and_bounded;

        LightingAuditSummary {
            has_sun,
            sun_unit_dir_ok,
            sun_finite_nonneg_ok,
            has_sky,
            sky_finite_nonneg_ok,
            dynamic_light_count: self.dynamic_lights.len(),
            valid_dynamic_light_count,
            invalid_dynamic_light_count,
            point_light_count,
            spot_light_count,
            static_baked_count,
            height_fog_count: self.height_fogs.len(),
            active_height_fog_count,
            exponential_fog_count,
            kismet_fog_count,
            fogs_finite_and_bounded,
            has_world_info_pp: self.world_info_post_process.is_some(),
            unbound_pp_count: self.post_process_volumes.len(),
            bounded_pp_count: self.bounded_post_process_volumes.len(),
            effective_tonemapper_scale,
            effective_bloom_scale,
            pp_finite_and_bounded,
            has_light_shafts,
            light_shafts_active,
            error_count,
            all_invariants_ok,
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod wf4_tests {
    //! Lane WF4 synthetic unit tests (AI-assisted: Antigravity / Gemini 4 Neon).

    use super::*;
    use crate::scene::{Scene, SceneAssets, SceneLevel};
    use ow_core::{PackageName, ParityMode};
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::{PackageBuilder, container};

    fn vec3_bytes(v: [f32; 3]) -> [u8; 12] {
        let mut out = [0u8; 12];
        out[0..4].copy_from_slice(&v[0].to_le_bytes());
        out[4..8].copy_from_slice(&v[1].to_le_bytes());
        out[8..12].copy_from_slice(&v[2].to_le_bytes());
        out
    }

    fn rotator_bytes(pitch: i32, yaw: i32, roll: i32) -> [u8; 12] {
        let mut out = [0u8; 12];
        out[0..4].copy_from_slice(&pitch.to_le_bytes());
        out[4..8].copy_from_slice(&yaw.to_le_bytes());
        out[8..12].copy_from_slice(&roll.to_le_bytes());
        out
    }

    fn placed_actor_payload(
        b: &mut PackageBuilder,
        loc: [f32; 3],
        rot: (i32, i32, i32),
        light_comp_ref: Option<i32>,
    ) -> Vec<u8> {
        let mut payload = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        payload.extend(b.struct_tag("Location", "Vector", &vec3_bytes(loc)));
        payload.extend(b.struct_tag("Rotation", "Rotator", &rotator_bytes(rot.0, rot.1, rot.2)));
        if let Some(r) = light_comp_ref {
            payload.extend(b.object_tag("LightComponent", r));
        }
        payload.extend(b.none());
        payload
    }

    #[allow(clippy::too_many_arguments)]
    fn light_comp_payload(
        b: &mut PackageBuilder,
        radius: f32,
        brightness: f32,
        color_bgra: [u8; 4],
        falloff: Option<f32>,
        cones: Option<(f32, f32)>,
        enabled: Option<bool>,
    ) -> Vec<u8> {
        let mut payload = vec![0u8; PropertyPrefix::Component.bytes()];
        if let Some(en) = enabled {
            payload.extend(b.bool_tag("bEnabled", en));
        }
        payload.extend(b.float_tag("Radius", radius));
        payload.extend(b.float_tag("Brightness", brightness));
        payload.extend(b.struct_tag("LightColor", "Color", &color_bgra));
        if let Some(f) = falloff {
            payload.extend(b.float_tag("FalloffExponent", f));
        }
        if let Some((inner, outer)) = cones {
            payload.extend(b.float_tag("InnerConeAngle", inner));
            payload.extend(b.float_tag("OuterConeAngle", outer));
        }
        payload.extend(b.none());
        payload
    }

    fn build_level_with_lights(level_is_sublevel: bool) -> Vec<u8> {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_pt = b.add_import("Core", "Class", pkg_engine, "PointLight");
        let cls_pt_mov = b.add_import("Core", "Class", pkg_engine, "PointLightMovable");
        let cls_pt_tog = b.add_import("Core", "Class", pkg_engine, "PointLightToggleable");
        let cls_sp = b.add_import("Core", "Class", pkg_engine, "SpotLight");
        let cls_sp_mov = b.add_import("Core", "Class", pkg_engine, "SpotLightMovable");
        let cls_sp_tog = b.add_import("Core", "Class", pkg_engine, "SpotLightToggleable");
        let cls_pt_comp = b.add_import("Core", "Class", pkg_engine, "PointLightComponent");
        let cls_sp_comp = b.add_import("Core", "Class", pkg_engine, "SpotLightComponent");

        let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
        let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
        b.set_outer(pers, world);

        if !level_is_sublevel {
            // 1. PointLight + child PointLightComponent
            let a1 = b.add_export(cls_pt, "PointLight_0", vec![]);
            b.set_outer(a1, pers);
            let c1_pay = light_comp_payload(&mut b, 450.0, 2.5, [0, 128, 255, 255], Some(1.75), None, None);
            let c1 = b.add_export(cls_pt_comp, "PointLightComponent_0", c1_pay);
            b.set_outer(c1, a1);
            let a1_pay = placed_actor_payload(&mut b, [100.0, 200.0, 300.0], (0, 0, 0), Some(c1));
            b.set_payload(a1, a1_pay);

            // 2. PointLightMovable with negative FalloffExponent (sanitized to default 2.0)
            let a2 = b.add_export(cls_pt_mov, "PointLightMovable_0", vec![]);
            b.set_outer(a2, pers);
            let c2_pay = light_comp_payload(&mut b, 600.0, 1.5, [255, 255, 255, 255], Some(-3.0), None, None);
            let c2 = b.add_export(cls_pt_comp, "PointLightComponent_1", c2_pay);
            b.set_outer(c2, a2);
            let a2_pay = placed_actor_payload(&mut b, [400.0, -50.0, 80.0], (0, 0, 0), None);
            b.set_payload(a2, a2_pay);

            // 3. PointLightToggleable disabled (`bEnabled = false`) -> skipped
            let a3 = b.add_export(cls_pt_tog, "PointLightToggleable_Off", vec![]);
            b.set_outer(a3, pers);
            let c3_pay = light_comp_payload(&mut b, 500.0, 3.0, [255, 255, 255, 255], Some(2.0), None, Some(false));
            let c3 = b.add_export(cls_pt_comp, "PointLightComponent_Off", c3_pay);
            b.set_outer(c3, a3);
            let a3_pay = placed_actor_payload(&mut b, [0.0, 0.0, 0.0], (0, 0, 0), Some(c3));
            b.set_payload(a3, a3_pay);

            // 4. SpotLight with Yaw = +16384 (+90 deg -> forward = [0, 1, 0]) and explicit cones/falloff
            let a4 = b.add_export(cls_sp, "SpotLight_0", vec![]);
            b.set_outer(a4, pers);
            let c4_pay = light_comp_payload(&mut b, 800.0, 4.0, [255, 200, 100, 255], Some(3.5), Some((12.0, 38.0)), None);
            let c4 = b.add_export(cls_sp_comp, "SpotLightComponent_0", c4_pay);
            b.set_outer(c4, a4);
            let a4_pay = placed_actor_payload(&mut b, [10.0, 20.0, 30.0], (0, 16384, 0), Some(c4));
            b.set_payload(a4, a4_pay);

            // 5. Invalid NaN radius & negative brightness -> rejected cleanly without errors
            let a5 = b.add_export(cls_pt, "PointLight_BadNan", vec![]);
            b.set_outer(a5, pers);
            let c5_pay = light_comp_payload(&mut b, f32::NAN, 2.0, [255, 255, 255, 255], Some(2.0), None, None);
            let c5 = b.add_export(cls_pt_comp, "PointLightComponent_BadNan", c5_pay);
            b.set_outer(c5, a5);
            let a5_pay = placed_actor_payload(&mut b, [1.0, 2.0, 3.0], (0, 0, 0), Some(c5));
            b.set_payload(a5, a5_pay);

            let a6 = b.add_export(cls_sp_mov, "SpotLightMovable_NegBright", vec![]);
            b.set_outer(a6, pers);
            let c6_pay = light_comp_payload(&mut b, 500.0, -5.0, [255, 255, 255, 255], Some(2.0), Some((5.0, 25.0)), None);
            let c6 = b.add_export(cls_sp_comp, "SpotLightComponent_NegBright", c6_pay);
            b.set_outer(c6, a6);
            let a6_pay = placed_actor_payload(&mut b, [5.0, 6.0, 7.0], (0, 0, 0), Some(c6));
            b.set_payload(a6, a6_pay);
        } else {
            // Streaming sublevel: SpotLightMovable pitched straight down (-16384 -> forward = [0, 0, -1])
            // and SpotLightToggleable with inverted inner > outer cones (clamped cleanly).
            let s1 = b.add_export(cls_sp_mov, "SpotLightMovable_Sub", vec![]);
            b.set_outer(s1, pers);
            let sc1_pay = light_comp_payload(&mut b, 900.0, 3.2, [255, 0, 128, 255], Some(2.25), Some((10.0, 35.0)), None);
            let sc1 = b.add_export(cls_sp_comp, "SpotLightComponent_Sub", sc1_pay);
            b.set_outer(sc1, s1);
            let s1_pay = placed_actor_payload(&mut b, [-200.0, 350.0, 420.0], (-16384, 0, 0), Some(sc1));
            b.set_payload(s1, s1_pay);

            let s2 = b.add_export(cls_sp_tog, "SpotLightToggleable_Sub", vec![]);
            b.set_outer(s2, pers);
            let sc2_pay = light_comp_payload(&mut b, 700.0, 1.8, [128, 255, 64, 255], Some(0.0), Some((50.0, 40.0)), None);
            let sc2 = b.add_export(cls_sp_comp, "SpotLightComponent_Sub2", sc2_pay);
            b.set_outer(sc2, s2);
            let s2_pay = placed_actor_payload(&mut b, [999.0, 111.0, 222.0], (0, 0, 0), None);
            b.set_payload(s2, s2_pay);

            // Infinite radius -> rejected cleanly without errors
            let s3 = b.add_export(cls_pt_tog, "PointLightToggleable_Inf", vec![]);
            b.set_outer(s3, pers);
            let sc3_pay = light_comp_payload(&mut b, f32::INFINITY, 2.0, [255, 255, 255, 255], Some(2.0), None, None);
            let sc3 = b.add_export(cls_pt_comp, "PointLightComponent_Inf", sc3_pay);
            b.set_outer(sc3, s3);
            let s3_pay = placed_actor_payload(&mut b, [10.0, 10.0, 10.0], (0, 0, 0), Some(sc3));
            b.set_payload(s3, s3_pay);
        }

        container(&b.build(), 0x20000)
    }

    #[test]
    fn extracts_point_spot_actor_variants_sublevels_and_sanitizes_bad_fields() {
        let dir = std::env::temp_dir().join(format!(
            "ow_wf4_lights_test_{}",
            std::process::id()
        ));
        let main_bytes = build_level_with_lights(false);
        let sub_bytes = build_level_with_lights(true);
        let files: Vec<(&str, &[u8])> = vec![
            ("SynthMain_P.upk", &main_bytes),
            ("SynthSub_Light.upk", &sub_bytes),
        ];
        let mut defs = DefStore::from_synthetic(
            &dir,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let main_id = defs
            .code_mut()
            .1
            .load(&PackageName::parse("SynthMain_P").unwrap())
            .unwrap();
        let sub_id = defs
            .code_mut()
            .1
            .load(&PackageName::parse("SynthSub_Light").unwrap())
            .unwrap();
        let mut space = ObjectSpace::new();
        let mut scene = Scene::empty("SynthMain_P", SceneAssets::new(&dir));
        scene.levels.push(SceneLevel {
            name: "SynthMain_P".into(),
            package: main_id,
        });
        scene.levels.push(SceneLevel {
            name: "SynthSub_Light".into(),
            package: sub_id,
        });

        let extracted = SceneLights::read(&mut defs, &mut space, &scene);
        let _ = std::fs::remove_dir_all(&dir);

        assert!(
            extracted.errors.is_empty(),
            "unexpected extraction errors: {:?}",
            extracted.errors
        );
        // 3 valid lights in SynthMain_P + 2 valid lights in SynthSub_Light = 5 unique lights.
        assert_eq!(extracted.dynamic_lights.len(), 5, "{:?}", extracted.dynamic_lights);

        let pt0 = extracted
            .dynamic_lights
            .iter()
            .find(|l| l.path.contains("PointLight_0"))
            .expect("PointLight_0");
        assert_eq!(pt0.kind, DynamicLightKind::Point);
        assert_eq!(pt0.position, [100.0, 200.0, 300.0]);
        assert_eq!(pt0.radius, 450.0);
        assert_eq!(pt0.brightness, 2.5);
        assert_eq!(pt0.falloff_exponent, 1.75);
        assert!((pt0.color[0] - 1.0).abs() < 1e-4 && pt0.color[2] == 0.0);
        assert!(pt0.is_static_baked, "static PointLight must be tagged is_static_baked");

        let pt_mov = extracted
            .dynamic_lights
            .iter()
            .find(|l| l.path.contains("PointLightMovable_0"))
            .expect("PointLightMovable_0");
        assert_eq!(pt_mov.falloff_exponent, DEFAULT_FALLOFF_EXPONENT);
        assert!(!pt_mov.is_static_baked, "PointLightMovable must stay runtime dynamic");

        let sp0 = extracted
            .dynamic_lights
            .iter()
            .find(|l| l.path.contains("SpotLight_0"))
            .expect("SpotLight_0");
        assert_eq!(sp0.kind, DynamicLightKind::Spot);
        assert!(sp0.is_static_baked, "static SpotLight must be tagged is_static_baked");
        assert_eq!(sp0.falloff_exponent, 3.5);
        assert_eq!(sp0.inner_cone_deg, 12.0);
        assert_eq!(sp0.outer_cone_deg, 38.0);
        assert!(
            sp0.direction[1] > 0.999 && sp0.direction[0].abs() < 1e-5 && sp0.direction[2].abs() < 1e-5,
            "Yaw +90 deg should aim +Y: {:?}",
            sp0.direction
        );

        let sp_sub = extracted
            .dynamic_lights
            .iter()
            .find(|l| l.level == "SynthSub_Light" && l.path.contains("SpotLightMovable_Sub"))
            .expect("SpotLightMovable_Sub");
        assert!(
            sp_sub.direction[2] < -0.999 && sp_sub.direction[0].abs() < 1e-5,
            "Pitch -90 deg should aim -Z: {:?}",
            sp_sub.direction
        );
        assert_eq!(sp_sub.falloff_exponent, 2.25);
        assert!(!sp_sub.is_static_baked, "SpotLightMovable must stay runtime dynamic");

        let sp_tog = extracted
            .dynamic_lights
            .iter()
            .find(|l| l.level == "SynthSub_Light" && l.path.contains("SpotLightToggleable_Sub"))
            .expect("SpotLightToggleable_Sub");
        assert_eq!(sp_tog.falloff_exponent, DEFAULT_FALLOFF_EXPONENT);
        assert_eq!(sp_tog.inner_cone_deg, 40.0);
        assert_eq!(sp_tog.outer_cone_deg, 40.0);
        assert!(
            sp_tog.is_static_baked,
            "SpotLightToggleable without bForceDynamicLight must be tagged is_static_baked"
        );
    }

    #[test]
    fn dynamic_light_sanitized_rejects_bad_and_clamps_falloff_and_cones() {
        let mut l = DynamicLight::spot(
            "S.Clamp",
            [1.0, 2.0, 3.0],
            [0.0, 5.0, 0.0],
            [0.5, 0.5, 0.5],
            2.0,
            300.0,
            60.0,
            110.0,
        )
        .with_falloff_exponent(f32::NAN);
        assert!(!l.is_valid());
        let ok = l.sanitized().expect("sanitized spot");
        assert!(ok.is_valid());
        assert_eq!(ok.direction, [0.0, 1.0, 0.0]);
        assert_eq!(ok.falloff_exponent, DEFAULT_FALLOFF_EXPONENT);
        assert_eq!(ok.outer_cone_deg, 89.5);
        assert_eq!(ok.inner_cone_deg, 60.0);

        l.radius = -10.0;
        assert!(l.sanitized().is_none());
        l.radius = 300.0;
        l.brightness = f32::INFINITY;
        assert!(l.sanitized().is_none());
    }

    #[test]
    fn transient_light_pool_spawns_decays_prunes_caps_and_handles_phaselock() {
        let mut pool = TransientLightPool::new();
        assert!(pool.is_empty());

        // Reject invalid inputs cleanly.
        assert!(!pool.spawn_muzzle_flash([f32::NAN, 0.0, 0.0], [1.0, 0.8, 0.4], 250.0, 0.08));
        assert!(!pool.spawn_muzzle_flash([0.0; 3], [1.0, 0.8, 0.4], -10.0, 0.08));
        assert!(!pool.spawn_elemental_burst([0.0; 3], [0.2, 1.0, 0.1], 300.0, 0.0, 0.25));
        assert!(!pool.spawn_elemental_burst([0.0; 3], [0.0, 0.0, 0.0], 300.0, 3.0, 0.25));
        assert!(pool.is_empty());

        // Spawn muzzle flash + elemental burst.
        assert!(pool.spawn_muzzle_flash([10.0, 0.0, 0.0], [1.0, 0.75, 0.3], 220.0, 0.10));
        assert!(pool.spawn_elemental_burst([50.0, 0.0, 0.0], [0.1, 0.9, 1.0], 360.0, 5.0, 0.40));
        assert_eq!(pool.len(), 2);

        let initial = pool.active_lights();
        assert_eq!(initial.len(), 2);
        let burst_b0 = initial
            .iter()
            .find(|l| l.path.contains("ElementalBurst"))
            .unwrap()
            .brightness;
        assert!((burst_b0 - 5.0).abs() < 1e-4);

        // NaN / negative dt must not corrupt state.
        pool.step(f32::NAN);
        pool.step(f32::INFINITY);
        pool.step(-0.5);
        assert_eq!(pool.len(), 2);

        // Halfway through muzzle flash (0.05 s): muzzle decays smoothly to 25% intensity, burst still active.
        pool.step(0.05);
        let mid = pool.active_lights();
        assert_eq!(mid.len(), 2);
        let muzzle_mid = mid
            .iter()
            .find(|l| l.path.contains("MuzzleFlash"))
            .unwrap()
            .brightness;
        assert!(
            (muzzle_mid - DEFAULT_MUZZLE_FLASH_INTENSITY * 0.25).abs() < 1e-3,
            "expected smooth quadratic decay: {muzzle_mid}"
        );

        // Past muzzle duration (another 0.06 s -> 0.11 s total): muzzle pruned, burst remains.
        pool.step(0.06);
        assert_eq!(pool.len(), 1);
        assert!(pool.active_lights()[0].path.contains("ElementalBurst"));

        // Phaselock orb light gets vivid Siren glow and stays active across steps until cleared.
        pool.set_phaselock_orb_light(Some([120.0, 40.0, 90.0]));
        pool.step(1.0);
        let orb_only = pool.active_lights();
        assert_eq!(orb_only.len(), 1);
        assert_eq!(orb_only[0].path, "Transient.PhaselockOrb");
        assert_eq!(orb_only[0].position, [120.0, 40.0, 90.0]);
        assert_eq!(orb_only[0].color, PHASELOCK_ORB_COLOR);

        // Non-finite Phaselock position clears safely.
        pool.set_phaselock_orb_light(Some([f32::NAN, 0.0, 0.0]));
        assert!(pool.phaselock_orb_position().is_none());

        // Bounded capacity test: spawning 25 bursts + Phaselock orb stays capped at MAX_TRANSIENT_LIGHTS (16).
        pool.set_phaselock_orb_light(Some([0.0, 0.0, 100.0]));
        for i in 0..25 {
            assert!(pool.spawn_elemental_burst(
                [i as f32 * 10.0, 0.0, 0.0],
                [1.0, 0.3, 0.1],
                250.0,
                1.0 + i as f32 * 0.2,
                0.5,
            ));
        }
        assert_eq!(pool.len(), MAX_TRANSIENT_LIGHTS);
        let capped = pool.active_lights();
        assert_eq!(capped.len(), MAX_TRANSIENT_LIGHTS);
        assert_eq!(capped[0].path, "Transient.PhaselockOrb");
    }

    #[test]
    fn merge_frame_dynamic_lights_prioritizes_transient_and_ranks_static_by_camera_importance() {
        let mut static_lights = Vec::new();
        // Far bright light (distance 5000 uu) vs near moderate light (distance 50 uu) vs near bright light (distance 40 uu).
        static_lights.push(DynamicLight::point("Static.FarBright", [5000.0, 0.0, 0.0], [1.0; 3], 6.0, 500.0));
        static_lights.push(DynamicLight::point("Static.NearDim", [50.0, 0.0, 0.0], [1.0; 3], 1.5, 400.0));
        static_lights.push(DynamicLight::point("Static.NearBright", [40.0, 0.0, 0.0], [1.0; 3], 5.0, 400.0));
        static_lights.push(DynamicLight::point("Static.Invalid", [0.0; 3], [1.0; 3], f32::NAN, 400.0));

        let mut pool = TransientLightPool::new();
        pool.set_phaselock_orb_light(Some([200.0, 0.0, 50.0]));
        pool.spawn_muzzle_flash([10.0, 0.0, 0.0], [1.0, 0.8, 0.3], 180.0, 0.08);
        let transient = pool.active_lights();

        // Cap of 4: both transient lights MUST be first, followed by NearBright and NearDim (FarBright dropped).
        let merged = merge_frame_dynamic_lights(&static_lights, &transient, [0.0, 0.0, 0.0], 4);
        let names: Vec<&str> = merged.iter().map(|l| l.path.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "Transient.PhaselockOrb",
                "Transient.MuzzleFlash_1",
                "Static.NearBright",
                "Static.NearDim",
            ]
        );

        // Moving camera to X = 5000 promotes FarBright ahead of lights back at the origin.
        let merged_far = merge_frame_dynamic_lights(&static_lights, &transient, [5000.0, 0.0, 0.0], 3);
        assert_eq!(merged_far.len(), 3);
        assert_eq!(merged_far[0].path, "Transient.PhaselockOrb");
        assert_eq!(merged_far[1].path, "Transient.MuzzleFlash_1");
        assert_eq!(merged_far[2].path, "Static.FarBright");

        // NaN camera position degrades cleanly to static score without panicking.
        let merged_nan = merge_frame_dynamic_lights(&static_lights, &transient, [f32::NAN, 0.0, 0.0], 3);
        assert_eq!(merged_nan.len(), 3);
        assert_eq!(merged_nan[2].path, "Static.FarBright");

        assert!(merge_frame_dynamic_lights(&static_lights, &transient, [0.0; 3], 0).is_empty());
    }

    #[test]
    fn gpu_dynamic_light_budget_constants_are_ordered_and_bounded() {
        assert!(INTEGRATED_GPU_MAX_DYNAMIC_LIGHTS > 0);
        assert!(INTEGRATED_GPU_MAX_DYNAMIC_LIGHTS <= DISCRETE_GPU_MAX_DYNAMIC_LIGHTS);
        assert!(DISCRETE_GPU_MAX_DYNAMIC_LIGHTS <= MAX_DYNAMIC_LIGHTS);
        assert!(DEFAULT_DYNAMIC_LIGHT_CULL_DISTANCE_UU.is_finite());
        assert!(DEFAULT_DYNAMIC_LIGHT_CULL_DISTANCE_UU > 0.0);
    }

    #[test]
    fn filter_lights_in_frustum_planes_culls_behind_and_far_and_handles_non_finite() {
        // Synthetic camera at origin looking along +X with 90-deg half-angle pyramid and near = 10:
        //   Left:   x + y >= 0
        //   Right:  x - y >= 0
        //   Bottom: x + z >= 0
        //   Top:    x - z >= 0
        //   Near:   x - 10 >= 0
        //   Far:    [0, 0, 0, 0] (reverse-Z infinite far plane: no-op)
        let planes: [[f32; 4]; 6] = [
            [1.0, 1.0, 0.0, 0.0],
            [1.0, -1.0, 0.0, 0.0],
            [1.0, 0.0, 1.0, 0.0],
            [1.0, 0.0, -1.0, 0.0],
            [1.0, 0.0, 0.0, -10.0],
            [0.0, 0.0, 0.0, 0.0],
        ];
        let camera = [0.0, 0.0, 0.0];
        let max_dist = 4_500.0;

        let lights = vec![
            DynamicLight::point("InFront.Close", [300.0, 0.0, 0.0], [1.0; 3], 2.0, 200.0),
            DynamicLight::point("Behind.Culled", [-500.0, 0.0, 0.0], [1.0; 3], 2.0, 100.0),
            // Behind near plane by 60 uu, but radius 100 uu reaches into the frustum (+40 uu).
            DynamicLight::point("Behind.StraddlingNear", [-50.0, 0.0, 0.0], [1.0; 3], 2.0, 100.0),
            DynamicLight::point("Side.Outside", [200.0, 600.0, 0.0], [1.0; 3], 2.0, 50.0),
            // Outside right plane by (230 - 200)/sqrt(2) ~= 21.2 uu, radius 50 uu straddles inside.
            DynamicLight::point("Side.Straddling", [200.0, 230.0, 0.0], [1.0; 3], 2.0, 50.0),
            // 5000 - 400 = 4600 > 4500 -> distance-culled.
            DynamicLight::point("Far.Culled", [5_000.0, 0.0, 0.0], [1.0; 3], 2.0, 400.0),
            // 4800 - 400 = 4400 <= 4500 -> kept.
            DynamicLight::point("Far.EdgeKept", [4_800.0, 0.0, 0.0], [1.0; 3], 2.0, 400.0),
            // Non-finite position treated conservatively as visible.
            DynamicLight::point("NonFinite.Pos", [f32::NAN, 0.0, 0.0], [1.0; 3], 2.0, 200.0),
        ];

        let kept = filter_lights_in_frustum_planes(&lights, &planes, max_dist, camera);
        let names: Vec<&str> = kept.iter().map(|l| l.path.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "InFront.Close",
                "Behind.StraddlingNear",
                "Side.Straddling",
                "Far.EdgeKept",
                "NonFinite.Pos",
            ]
        );

        // Reusable output buffer matches the allocating helper and retains capacity.
        let mut scratch = Vec::with_capacity(16);
        let cap_before = scratch.capacity();
        filter_lights_in_frustum_planes_into(&lights, &planes, max_dist, camera, &mut scratch);
        let scratch_names: Vec<&str> = scratch.iter().map(|l| l.path.as_str()).collect();
        assert_eq!(scratch_names, names);
        assert_eq!(scratch[..4], kept[..4]);
        assert_eq!(scratch.capacity(), cap_before);

        // Non-finite planes are skipped conservatively (all lights pass plane checks when distance disabled).
        let bad_planes = [[f32::NAN; 4]; 6];
        let all_kept = filter_lights_in_frustum_planes(&lights, &bad_planes, f32::NAN, [f32::NAN; 3]);
        assert_eq!(all_kept.len(), lights.len());
    }

    #[test]
    fn phaselock_light_constants_and_lift_lock_outro_intensity_ramp() {
        assert_eq!(PHASELOCK_ORB_RADIUS, 500.0);
        assert_eq!(PHASELOCK_ORB_BRIGHTNESS, 4.0);

        // Lift: linear ramp elapsed / 0.7 clamped to [0, 1].
        assert_eq!(phaselock_light_intensity_factor(PhaselockLightPhase::Lift, 0.0), 0.0);
        assert!((phaselock_light_intensity_factor(PhaselockLightPhase::Lift, 0.35) - 0.5).abs() < 1e-5);
        assert!((phaselock_light_intensity_factor(PhaselockLightPhase::Lift, 0.7) - 1.0).abs() < 1e-5);
        assert_eq!(phaselock_light_intensity_factor(PhaselockLightPhase::Lift, 2.0), 1.0);
        assert_eq!(phaselock_light_intensity_factor(PhaselockLightPhase::Lift, -0.5), 0.0);
        assert_eq!(phaselock_light_intensity_factor(PhaselockLightPhase::Lift, f32::NAN), 0.0);

        // Lock: constant 1.0.
        assert_eq!(phaselock_light_intensity_factor(PhaselockLightPhase::Lock, 0.0), 1.0);
        assert_eq!(phaselock_light_intensity_factor(PhaselockLightPhase::Lock, 4.0), 1.0);

        // Outro: linear decay 1.0 - elapsed / 1.1 clamped to [0, 1].
        assert!((phaselock_light_intensity_factor(PhaselockLightPhase::Outro, 0.0) - 1.0).abs() < 1e-5);
        assert!((phaselock_light_intensity_factor(PhaselockLightPhase::Outro, 0.55) - 0.5).abs() < 1e-5);
        assert!(phaselock_light_intensity_factor(PhaselockLightPhase::Outro, 1.1).abs() < 1e-5);
        assert_eq!(phaselock_light_intensity_factor(PhaselockLightPhase::Outro, 5.0), 0.0);
        assert_eq!(phaselock_light_intensity_factor(PhaselockLightPhase::Outro, f32::INFINITY), 0.0);

        // TransientLightPool applies ramped brightness and radius 500.0.
        let mut pool = TransientLightPool::new();
        pool.set_phaselock_orb_light_with_phase(Some([10.0, 20.0, 30.0]), PhaselockLightPhase::Lift, 0.35);
        let lift_mid = pool.active_lights();
        assert_eq!(lift_mid.len(), 1);
        assert!((lift_mid[0].brightness - 2.0).abs() < 1e-4);
        assert_eq!(lift_mid[0].radius, 500.0);

        pool.set_phaselock_orb_light_with_phase(Some([10.0, 20.0, 30.0]), PhaselockLightPhase::Lock, 1.0);
        let lock_full = pool.active_lights();
        assert!((lock_full[0].brightness - 4.0).abs() < 1e-4);

        pool.set_phaselock_orb_light_with_phase(Some([10.0, 20.0, 30.0]), PhaselockLightPhase::Outro, 1.1);
        assert!(pool.active_lights().is_empty(), "zero-intensity outro light is omitted cleanly");
    }

    #[test]
    fn post_process_volume_set_blends_bounded_volumes_by_priority_and_blend_radius() {
        let global = PostProcessSettings {
            source: "Synth:WorldGlobal".into(),
            b_unbound: true,
            priority: 0.0,
            bloom_scale: 1.0,
            desaturation: 0.0,
            colorize: [1.0, 1.0, 1.0],
            has_explicit_settings: true,
            ..Default::default()
        };

        // Low-priority interior volume covering [0..200, 0..200, 0..200] with 100 uu blend radius.
        let low_vol = BoundedPostProcessVolume::new(
            PostProcessSettings {
                source: "Synth:HQInterior".into(),
                priority: 1.0,
                bloom_scale: 2.0,
                desaturation: 0.4,
                colorize: [0.8, 1.2, 1.2],
                has_explicit_settings: true,
                ..Default::default()
            },
            [0.0, 0.0, 0.0],
            [200.0, 200.0, 200.0],
            100.0,
        );

        // Higher-priority nested focal volume covering [80..120, 80..120, 0..200] with hard edge (blend_radius = 0).
        let high_vol = BoundedPostProcessVolume::new(
            PostProcessSettings {
                source: "Synth:MapTableFocus".into(),
                priority: 5.0,
                bloom_scale: 3.0,
                desaturation: 0.1,
                colorize: [0.6, 1.4, 1.4],
                has_explicit_settings: true,
                ..Default::default()
            },
            [80.0, 80.0, 0.0],
            [120.0, 120.0, 200.0],
            0.0,
        );

        // Pass volumes in reverse priority order to prove sorting by ascending priority is deterministic.
        let set = PostProcessVolumeSet::new(global.clone(), vec![high_vol, low_vol]);

        // 1. Far outside all bounded volumes -> exact global unbound settings.
        let outside = set.sample_post_process_at([1000.0, 1000.0, 50.0]);
        assert_eq!(outside.source, "Synth:WorldGlobal");
        assert!((outside.bloom_scale - 1.0).abs() < 1e-5);
        assert!((outside.desaturation - 0.0).abs() < 1e-5);

        // 2. Halfway across low_vol's 100 uu blend radius (x = 250 -> dist = 50 uu -> weight = 0.5).
        let half_blend = set.sample_post_process_at([250.0, 100.0, 100.0]);
        assert!((half_blend.bloom_scale - 1.5).abs() < 1e-5);
        assert!((half_blend.desaturation - 0.2).abs() < 1e-5);
        assert!((half_blend.colorize[0] - 0.9).abs() < 1e-5);
        assert!((half_blend.colorize[1] - 1.1).abs() < 1e-5);

        // 3. Inside low_vol only (x = 20, y = 20, z = 100) -> full low_vol override.
        let inside_low = set.sample_post_process_at([20.0, 20.0, 100.0]);
        assert_eq!(inside_low.source, "Synth:HQInterior");
        assert!((inside_low.bloom_scale - 2.0).abs() < 1e-5);
        assert!((inside_low.desaturation - 0.4).abs() < 1e-5);

        // 4. Inside overlap of low_vol (priority 1) and high_vol (priority 5) -> high_vol wins.
        let inside_high = set.sample_post_process_at([100.0, 100.0, 100.0]);
        assert_eq!(inside_high.source, "Synth:MapTableFocus");
        assert!((inside_high.bloom_scale - 3.0).abs() < 1e-5);
        assert!((inside_high.desaturation - 0.1).abs() < 1e-5);

        // 5. Non-finite position safely returns global unbound settings.
        let bad_pos = set.sample_post_process_at([f32::NAN, 100.0, 100.0]);
        assert_eq!(bad_pos.source, "Synth:WorldGlobal");
        assert!((bad_pos.bloom_scale - 1.0).abs() < 1e-5);
    }

    #[test]
    fn static_baked_light_tagging_separates_baked_collection_and_static_actors_from_runtime_lights() {
        // Placed static and toggleable actors are tagged baked; movable actors stay runtime dynamic.
        assert!(actor_light_is_static_baked("Engine.PointLight"));
        assert!(actor_light_is_static_baked("Engine.PointLightToggleable"));
        assert!(actor_light_is_static_baked("Engine.DominantPointLight"));
        assert!(actor_light_is_static_baked("Engine.SpotLight"));
        assert!(actor_light_is_static_baked("Engine.SpotLightToggleable"));
        assert!(actor_light_is_static_baked("Engine.DominantSpotLight"));
        assert!(!actor_light_is_static_baked("Engine.PointLightMovable"));
        assert!(!actor_light_is_static_baked("Engine.SpotLightMovable"));

        // Synthetic builders & transient lights default to runtime dynamic (is_static_baked == false),
        // while with_static_baked(true) is preserved cleanly through sanitized().
        let runtime_pt = DynamicLight::point("Synth.Movable", [10.0, 20.0, 30.0], [1.0, 0.7, 0.3], 4.0, 200.0);
        assert!(!runtime_pt.is_static_baked);
        assert!(!runtime_pt.sanitized().unwrap().is_static_baked);

        let baked_pt = runtime_pt.clone().with_static_baked(true);
        assert!(baked_pt.is_static_baked);
        assert!(baked_pt.sanitized().unwrap().is_static_baked);

        let mut pool = TransientLightPool::new();
        assert!(pool.spawn_muzzle_flash([0.0, 0.0, 50.0], [1.0, 0.8, 0.3], 180.0, 0.1));
        assert!(pool.active_lights().iter().all(|l| !l.is_static_baked));

        // End-to-end synthetic StaticLightCollectionActor extraction: components are tagged
        // is_static_baked = true unless bForceDynamicLight = true overrides them.
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_col = b.add_import("Core", "Class", pkg_engine, "StaticLightCollectionActor");
        let cls_pt_comp = b.add_import("Core", "Class", pkg_engine, "PointLightComponent");

        let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
        let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
        b.set_outer(pers, world);
        let col = b.add_export(cls_col, "StaticLightCollectionActor_0", vec![]);
        b.set_outer(col, pers);

        let baked_pay = light_comp_payload(&mut b, 240.0, 8.0, [74, 128, 255, 255], Some(2.0), None, None);
        let c_baked = b.add_export(cls_pt_comp, "PointLightComponent_Baked", baked_pay);
        b.set_outer(c_baked, col);

        let mut forced_pay = vec![0u8; PropertyPrefix::Component.bytes()];
        forced_pay.extend(b.bool_tag("bForceDynamicLight", true));
        forced_pay.extend(b.float_tag("Radius", 240.0));
        forced_pay.extend(b.float_tag("Brightness", 6.0));
        forced_pay.extend(b.struct_tag("LightColor", "Color", &[255, 255, 255, 255]));
        forced_pay.extend(b.none());
        let c_forced = b.add_export(cls_pt_comp, "PointLightComponent_ForcedDyn", forced_pay);
        b.set_outer(c_forced, col);

        let mut array_body = Vec::new();
        array_body.extend_from_slice(&2i32.to_le_bytes());
        array_body.extend_from_slice(&c_baked.to_le_bytes());
        array_body.extend_from_slice(&c_forced.to_le_bytes());
        let mut col_pay = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        col_pay.extend(b.tag("LightComponents", "ArrayProperty", &array_body));
        col_pay.extend(b.none());
        // Append two 64-byte identity-with-translation FMatrix tail entries.
        for pos in [[10.0f32, 20.0, 30.0], [40.0f32, 50.0, 60.0]] {
            let m: [f32; 16] = [
                1.0, 0.0, 0.0, 0.0,
                0.0, 1.0, 0.0, 0.0,
                0.0, 0.0, 1.0, 0.0,
                pos[0], pos[1], pos[2], 1.0,
            ];
            for f in m {
                col_pay.extend_from_slice(&f.to_le_bytes());
            }
        }
        b.set_payload(col, col_pay);

        let pkg_bytes = container(&b.build(), 0x20000);
        let dir = std::env::temp_dir().join(format!(
            "ow_l5g4_static_col_test_{}",
            std::process::id()
        ));
        let files: Vec<(&str, &[u8])> = vec![("SynthCol_P.upk", &pkg_bytes)];
        let mut defs = DefStore::from_synthetic(
            &dir,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let pkg_id = defs
            .code_mut()
            .1
            .load(&PackageName::parse("SynthCol_P").unwrap())
            .unwrap();
        let mut space = ObjectSpace::new();
        let mut scene = Scene::empty("SynthCol_P", SceneAssets::new(&dir));
        scene.levels.push(SceneLevel {
            name: "SynthCol_P".into(),
            package: pkg_id,
        });

        let extracted = SceneLights::read(&mut defs, &mut space, &scene);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(extracted.errors.is_empty(), "{:?}", extracted.errors);
        assert_eq!(extracted.dynamic_lights.len(), 2, "{:?}", extracted.dynamic_lights);

        let baked_comp = extracted
            .dynamic_lights
            .iter()
            .find(|l| l.path.contains("PointLightComponent_Baked"))
            .expect("PointLightComponent_Baked");
        assert!(baked_comp.is_static_baked, "StaticLightCollectionActor light must be tagged baked");
        assert_eq!(baked_comp.position, [10.0, 20.0, 30.0]);

        let forced_dyn = extracted
            .dynamic_lights
            .iter()
            .find(|l| l.path.contains("PointLightComponent_ForcedDyn"))
            .expect("PointLightComponent_ForcedDyn");
        assert!(
            !forced_dyn.is_static_baked,
            "bForceDynamicLight = true must clear is_static_baked"
        );
        assert_eq!(forced_dyn.position, [40.0, 50.0, 60.0]);
    }

    #[test]
    fn point_light_toggleable_baked_unless_force_dynamic_while_movable_stays_dynamic() {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_pt_tog = b.add_import("Core", "Class", pkg_engine, "PointLightToggleable");
        let cls_pt_mov = b.add_import("Core", "Class", pkg_engine, "PointLightMovable");
        let cls_pt_comp = b.add_import("Core", "Class", pkg_engine, "PointLightComponent");

        let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
        let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
        b.set_outer(pers, world);

        // 1. PointLightToggleable without bForceDynamicLight -> is_static_baked = true.
        let a_tog_baked = b.add_export(cls_pt_tog, "PointLightToggleable_Baked", vec![]);
        b.set_outer(a_tog_baked, pers);
        let c_tog_baked_pay =
            light_comp_payload(&mut b, 420.0, 3.0, [90, 150, 255, 255], Some(2.0), None, None);
        let c_tog_baked = b.add_export(cls_pt_comp, "PointLightComponent_TogBaked", c_tog_baked_pay);
        b.set_outer(c_tog_baked, a_tog_baked);
        let a_tog_baked_pay =
            placed_actor_payload(&mut b, [120.0, 240.0, 180.0], (0, 0, 0), Some(c_tog_baked));
        b.set_payload(a_tog_baked, a_tog_baked_pay);

        // 2. PointLightToggleable with bForceDynamicLight = true -> is_static_baked = false.
        let a_tog_dyn = b.add_export(cls_pt_tog, "PointLightToggleable_ForceDyn", vec![]);
        b.set_outer(a_tog_dyn, pers);
        let mut c_tog_dyn_pay = vec![0u8; PropertyPrefix::Component.bytes()];
        c_tog_dyn_pay.extend(b.bool_tag("bForceDynamicLight", true));
        c_tog_dyn_pay.extend(b.float_tag("Radius", 380.0));
        c_tog_dyn_pay.extend(b.float_tag("Brightness", 2.5));
        c_tog_dyn_pay.extend(b.struct_tag("LightColor", "Color", &[255, 180, 90, 255]));
        c_tog_dyn_pay.extend(b.none());
        let c_tog_dyn = b.add_export(cls_pt_comp, "PointLightComponent_TogForceDyn", c_tog_dyn_pay);
        b.set_outer(c_tog_dyn, a_tog_dyn);
        let a_tog_dyn_pay =
            placed_actor_payload(&mut b, [300.0, -80.0, 150.0], (0, 0, 0), Some(c_tog_dyn));
        b.set_payload(a_tog_dyn, a_tog_dyn_pay);

        // 3. PointLightMovable -> is_static_baked = false.
        let a_mov = b.add_export(cls_pt_mov, "PointLightMovable_Runtime", vec![]);
        b.set_outer(a_mov, pers);
        let c_mov_pay =
            light_comp_payload(&mut b, 350.0, 2.0, [255, 255, 255, 255], Some(2.0), None, None);
        let c_mov = b.add_export(cls_pt_comp, "PointLightComponent_MovRuntime", c_mov_pay);
        b.set_outer(c_mov, a_mov);
        let a_mov_pay = placed_actor_payload(&mut b, [-90.0, 60.0, 110.0], (0, 0, 0), Some(c_mov));
        b.set_payload(a_mov, a_mov_pay);

        let pkg_bytes = container(&b.build(), 0x20000);
        let dir = std::env::temp_dir().join(format!(
            "ow_l8_toggleable_baked_test_{}",
            std::process::id()
        ));
        let files: Vec<(&str, &[u8])> = vec![("SynthTog_P.upk", &pkg_bytes)];
        let mut defs = DefStore::from_synthetic(
            &dir,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let pkg_id = defs
            .code_mut()
            .1
            .load(&PackageName::parse("SynthTog_P").unwrap())
            .unwrap();
        let mut space = ObjectSpace::new();
        let mut scene = Scene::empty("SynthTog_P", SceneAssets::new(&dir));
        scene.levels.push(SceneLevel {
            name: "SynthTog_P".into(),
            package: pkg_id,
        });

        let extracted = SceneLights::read(&mut defs, &mut space, &scene);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(extracted.errors.is_empty(), "{:?}", extracted.errors);
        assert_eq!(extracted.dynamic_lights.len(), 3, "{:?}", extracted.dynamic_lights);

        let tog_baked = extracted
            .dynamic_lights
            .iter()
            .find(|l| l.path.contains("PointLightToggleable_Baked"))
            .expect("PointLightToggleable_Baked");
        assert!(
            tog_baked.is_static_baked,
            "PointLightToggleable without bForceDynamicLight must be tagged is_static_baked = true"
        );

        let tog_dyn = extracted
            .dynamic_lights
            .iter()
            .find(|l| l.path.contains("PointLightToggleable_ForceDyn"))
            .expect("PointLightToggleable_ForceDyn");
        assert!(
            !tog_dyn.is_static_baked,
            "PointLightToggleable with bForceDynamicLight = true must stay runtime dynamic"
        );

        let mov = extracted
            .dynamic_lights
            .iter()
            .find(|l| l.path.contains("PointLightMovable_Runtime"))
            .expect("PointLightMovable_Runtime");
        assert!(
            !mov.is_static_baked,
            "PointLightMovable must stay runtime dynamic"
        );
    }

    #[test]
    fn decodes_bounded_post_process_volumes_from_brush_and_model_and_blends_per_camera() {
        // Synthetic level with:
        // - WorldInfo default (bloom_scale=0.5, tonemapper_scale=1.5, LUT="Tex.WorldLut")
        // - Bounded PostProcessVolume_0 (priority 1.0, BlendRadius=50.0, BrushComponent BrushAggGeom
        //   ElemBox [-100,-50,0]..[100,50,100], Location=[500,0,0], DrawScale3D=[2,1,1] -> world
        //   X:[300..700], Y:[-50..50], Z:[0..100])
        // - Bounded PostProcessVolume_1 (priority 5.0, Brush -> Engine.Model FBoxSphereBounds
        //   Origin=[0,0,50] Extent=[50,25,50], Location=[500,0,0], Yaw=16384 (+90 deg) -> rotated
        //   world X:[475..525], Y:[-50..50], Z:[0..100], overlapping Volume_0's center!)
        // - Disabled PostProcessVolume_Off (bEnabled=false -> skipped completely)
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_wi = b.add_import("Core", "Class", pkg_engine, "WorldInfo");
        let cls_ppv = b.add_import("Core", "Class", pkg_engine, "PostProcessVolume");
        let cls_brush_comp = b.add_import("Core", "Class", pkg_engine, "BrushComponent");
        let cls_model = b.add_import("Core", "Class", pkg_engine, "Model");
        let cls_tex = b.add_import("Core", "Class", pkg_engine, "Texture2D");

        let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
        let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
        b.set_outer(pers, world);
        let lut_tex = b.add_export(cls_tex, "WorldLut", vec![0u8; 8]);

        // 1. WorldInfo with explicit settings + LUT.
        let mut wi_pp = Vec::new();
        wi_pp.extend(b.float_tag("Bloom_Scale", 0.5));
        wi_pp.extend(b.float_tag("Scene_TonemapperScale", 1.5));
        wi_pp.extend(b.float_tag("Scene_Desaturation", 0.0));
        wi_pp.extend(b.object_tag("ColorGrading_LookupTable", lut_tex));
        wi_pp.extend(b.none());
        let mut wi_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        wi_pay.extend(b.struct_tag("DefaultPostProcessSettings", "PostProcessSettings", &wi_pp));
        wi_pay.extend(b.none());
        let wi = b.add_export(cls_wi, "WorldInfo_0", wi_pay);
        b.set_outer(wi, pers);

        // 2. PostProcessVolume_0 using BrushComponent.BrushAggGeom.ConvexElems.ElemBox + DrawScale3D.
        let ppv0 = b.add_export(cls_ppv, "PostProcessVolume_0", vec![]);
        b.set_outer(ppv0, pers);

        let mut box_bytes = Vec::with_capacity(25);
        box_bytes.extend_from_slice(&vec3_bytes([-100.0, -50.0, 0.0]));
        box_bytes.extend_from_slice(&vec3_bytes([100.0, 50.0, 100.0]));
        box_bytes.push(1u8); // IsValid = 1
        let mut convex_elem = Vec::new();
        convex_elem.extend(b.struct_tag("ElemBox", "Box", &box_bytes));
        convex_elem.extend(b.none());
        let mut agg_body = Vec::new();
        agg_body.extend(b.array_tag("ConvexElems", 1, &convex_elem));
        agg_body.extend(b.none());
        let mut bc0_pay = vec![0u8; PropertyPrefix::Component.bytes()];
        bc0_pay.extend(b.struct_tag("BrushAggGeom", "KAggregateGeom", &agg_body));
        bc0_pay.extend(b.none());
        let bc0 = b.add_export(cls_brush_comp, "BrushComponent_0", bc0_pay);
        b.set_outer(bc0, ppv0);

        let mut pp0_inner = Vec::new();
        pp0_inner.extend(b.float_tag("Bloom_Scale", 1.5));
        pp0_inner.extend(b.float_tag("Scene_Desaturation", 0.4));
        pp0_inner.extend(b.float_tag("Scene_TonemapperScale", 1.2));
        pp0_inner.extend(b.none());
        let mut ppv0_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        ppv0_pay.extend(b.bool_tag("bEnabled", true));
        ppv0_pay.extend(b.float_tag("Priority", 1.0));
        ppv0_pay.extend(b.float_tag("BlendRadius", 50.0));
        ppv0_pay.extend(b.float_tag("BlendWeight", 1.0));
        ppv0_pay.extend(b.struct_tag("Settings", "PostProcessSettings", &pp0_inner));
        ppv0_pay.extend(b.object_tag("BrushComponent", bc0));
        ppv0_pay.extend(b.struct_tag("Location", "Vector", &vec3_bytes([500.0, 0.0, 0.0])));
        ppv0_pay.extend(b.struct_tag("DrawScale3D", "Vector", &vec3_bytes([2.0, 1.0, 1.0])));
        ppv0_pay.extend(b.none());
        b.set_payload(ppv0, ppv0_pay);

        // 3. PostProcessVolume_1 using Engine.Model FBoxSphereBounds + 90-degree Yaw rotation.
        let ppv1 = b.add_export(cls_ppv, "PostProcessVolume_1", vec![]);
        b.set_outer(ppv1, pers);

        let mut model1_pay = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        model1_pay.extend(b.none());
        // Native FBoxSphereBounds: Origin=(0,0,50), BoxExtent=(50,25,50), SphereRadius=75.
        for f in [0.0f32, 0.0, 50.0, 50.0, 25.0, 50.0, 75.0] {
            model1_pay.extend_from_slice(&f.to_le_bytes());
        }
        let model1 = b.add_export(cls_model, "Model_1", model1_pay);
        b.set_outer(model1, ppv1);

        let mut pp1_inner = Vec::new();
        pp1_inner.extend(b.float_tag("Bloom_Scale", 0.3));
        pp1_inner.extend(b.float_tag("Scene_Desaturation", 0.8));
        pp1_inner.extend(b.float_tag("Scene_TonemapperScale", 0.9));
        pp1_inner.extend(b.none());
        let mut ppv1_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        ppv1_pay.extend(b.bool_tag("bEnabled", true));
        ppv1_pay.extend(b.float_tag("Priority", 5.0));
        ppv1_pay.extend(b.struct_tag("Settings", "PostProcessSettings", &pp1_inner));
        ppv1_pay.extend(b.object_tag("Brush", model1));
        ppv1_pay.extend(b.struct_tag("Location", "Vector", &vec3_bytes([500.0, 0.0, 0.0])));
        ppv1_pay.extend(b.struct_tag("Rotation", "Rotator", &rotator_bytes(0, 16384, 0)));
        ppv1_pay.extend(b.none());
        b.set_payload(ppv1, ppv1_pay);

        // 4. Disabled PostProcessVolume_Off -> must not be decoded or affect camera blending.
        let mut pp_off_inner = Vec::new();
        pp_off_inner.extend(b.float_tag("Bloom_Scale", 4.0));
        pp_off_inner.extend(b.none());
        let mut ppv_off_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        ppv_off_pay.extend(b.bool_tag("bEnabled", false));
        ppv_off_pay.extend(b.float_tag("Priority", 99.0));
        ppv_off_pay.extend(b.struct_tag("Settings", "PostProcessSettings", &pp_off_inner));
        ppv_off_pay.extend(b.object_tag("BrushComponent", bc0));
        ppv_off_pay.extend(b.struct_tag("Location", "Vector", &vec3_bytes([500.0, 0.0, 0.0])));
        ppv_off_pay.extend(b.none());
        let ppv_off = b.add_export(cls_ppv, "PostProcessVolume_Off", ppv_off_pay);
        b.set_outer(ppv_off, pers);

        let pkg_bytes = container(&b.build(), 0x20000);
        let dir = std::env::temp_dir().join(format!("ow_s22_bounded_pp_{}", std::process::id()));
        let files: Vec<(&str, &[u8])> = vec![("SynthHub_P.upk", &pkg_bytes)];
        let mut defs = DefStore::from_synthetic(
            &dir,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let pkg_id = defs
            .code_mut()
            .1
            .load(&PackageName::parse("SynthHub_P").unwrap())
            .unwrap();
        let mut space = ObjectSpace::new();
        let mut scene = Scene::empty("SynthHub_P", SceneAssets::new(&dir));
        scene.levels.push(SceneLevel {
            name: "SynthHub_P".into(),
            package: pkg_id,
        });

        let lights = SceneLights::read(&mut defs, &mut space, &scene);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(lights.errors.is_empty(), "{:?}", lights.errors);

        // Backwards-compatible select_global_post_process still selects WorldInfo_0.
        assert_eq!(lights.post_process_volumes.len(), 2);
        assert_eq!(lights.bounded_post_process_volumes.len(), 2);
        assert!(
            lights
                .post_process
                .as_ref()
                .expect("global pp")
                .source
                .contains("WorldInfo_0")
        );

        // Verify decoded world AABBs (including DrawScale3D=[2,1,1] and Yaw=+90 deg rotation).
        let b0 = lights
            .bounded_post_process_volumes
            .iter()
            .find(|v| v.settings.source.contains("PostProcessVolume_0"))
            .expect("bounded PostProcessVolume_0");
        assert!((b0.bounds_min_uu[0] - 300.0).abs() < 1e-3 && (b0.bounds_max_uu[0] - 700.0).abs() < 1e-3);
        assert!((b0.bounds_min_uu[1] - -50.0).abs() < 1e-3 && (b0.bounds_max_uu[1] - 50.0).abs() < 1e-3);
        assert_eq!(b0.blend_radius_uu, 50.0);

        let b1 = lights
            .bounded_post_process_volumes
            .iter()
            .find(|v| v.settings.source.contains("PostProcessVolume_1"))
            .expect("bounded PostProcessVolume_1");
        assert!((b1.bounds_min_uu[0] - 475.0).abs() < 1e-3 && (b1.bounds_max_uu[0] - 525.0).abs() < 1e-3);
        assert!((b1.bounds_min_uu[1] - -50.0).abs() < 1e-3 && (b1.bounds_max_uu[1] - 50.0).abs() < 1e-3);

        // 1. Far outside all bounded volumes -> exact WorldInfo_0 default.
        let outside = lights.post_process_for_camera([0.0, 0.0, 50.0]);
        assert!(outside.source.contains("WorldInfo_0"), "{}", outside.source);
        assert!((outside.bloom_scale - 0.5).abs() < 1e-5);
        assert!((outside.tonemapper_scale - 1.5).abs() < 1e-5);
        assert!(outside.color_grading_lut.as_deref().is_some_and(|p| p.contains("WorldLut")));

        // 2. Halfway across PostProcessVolume_0's 50 uu BlendRadius (x = 725 -> dist = 25 -> weight = 0.5).
        let edge = lights.post_process_for_camera([725.0, 0.0, 50.0]);
        assert!((edge.bloom_scale - 1.0).abs() < 1e-4, "expected 0.5->1.5 midpoint 1.0, got {}", edge.bloom_scale);
        assert!((edge.desaturation - 0.2).abs() < 1e-4, "{}", edge.desaturation);

        // 3. Inside PostProcessVolume_0 only (x = 350) -> full Volume_0 + inherited WorldInfo LUT.
        let in0 = lights.post_process_for_camera([350.0, 0.0, 50.0]);
        assert!(in0.source.contains("PostProcessVolume_0"), "{}", in0.source);
        assert!((in0.bloom_scale - 1.5).abs() < 1e-5);
        assert!((in0.desaturation - 0.4).abs() < 1e-5);
        assert!(in0.color_grading_lut.as_deref().is_some_and(|p| p.contains("WorldLut")));

        // 4. Inside overlap of Volume_0 (prio 1.0) and Volume_1 (prio 5.0) at x = 500 -> Volume_1 wins.
        let in1 = lights.post_process_for_camera([500.0, 0.0, 50.0]);
        assert!(in1.source.contains("PostProcessVolume_1"), "{}", in1.source);
        assert!((in1.bloom_scale - 0.3).abs() < 1e-5);
        assert!((in1.desaturation - 0.8).abs() < 1e-5);
        assert!((in1.tonemapper_scale - 0.9).abs() < 1e-5);

        // 5. Non-finite camera position safely returns WorldInfo_0 fallback.
        let bad = lights.post_process_for_camera([f32::NAN, 0.0, 50.0]);
        assert!(bad.source.contains("WorldInfo_0"), "{}", bad.source);
    }

    #[test]
    #[ignore = "reads the installed game (OW_BL2_ROOT)"]
    fn installed_sanctuary_decodes_four_bounded_pp_volumes_and_blends_per_camera() {
        use std::path::PathBuf;

        let root = std::env::var_os("OW_BL2_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let install = crate::find_install(&root).expect("BL2 install");
        let mut defs = DefStore::open(
            install.cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore");
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(install.cooked.clone());
        let name = PackageName::parse("Sanctuary_P").unwrap();
        let scene = Scene::load(&mut defs, &mut space, &assets, &name).expect("Sanctuary_P scene");
        let lights = SceneLights::read(&mut defs, &mut space, &scene);

        assert_eq!(
            lights.bounded_post_process_volumes.len(),
            4,
            "Sanctuary_P + Sanctuary_Light must decode all 4 bounded PostProcessVolumes"
        );
        let global_wi = lights.post_process.as_ref().expect("WorldInfo_2");
        assert!(global_wi.source.contains("WorldInfo_2"), "{}", global_wi.source);

        // Far outside all 4 volumes -> WorldInfo_2 fallback.
        let far = lights.post_process_for_camera([-999_999.0, -999_999.0, -999_999.0]);
        assert_eq!(far.source, global_wi.source);
        assert!((far.tonemapper_scale - 1.5).abs() < 1e-4);

        // Each of the 4 bounded volumes activates cleanly when camera is at its midpoint.
        for bvol in &lights.bounded_post_process_volumes {
            let mid = [
                0.5 * (bvol.bounds_min_uu[0] + bvol.bounds_max_uu[0]),
                0.5 * (bvol.bounds_min_uu[1] + bvol.bounds_max_uu[1]),
                0.5 * (bvol.bounds_min_uu[2] + bvol.bounds_max_uu[2]),
            ];
            assert!(mid.iter().all(|c| c.is_finite()));
            let sampled = lights.post_process_for_camera(mid);
            assert!(
                sampled.source.contains("PostProcessVolume"),
                "midpoint of {} should activate a bounded PostProcessVolume, got {}",
                bvol.settings.source,
                sampled.source
            );
        }
    }

    #[test]
    fn p5_09_post_process_override_mask_preserves_unoverridden_fields_across_priority_stack() {
        // Synthetic UE3 bOverride_* stacking test (invented values only, AGENTS.md rule 9):
        // - WorldInfo default sets tonemapper_scale = 1.5, bloom_tint = [0.6, 0.9, 1.0].
        // - Priority 1 volume sets bOverride_Scene_Colorize = true ([0.92, 1.0, 1.08]),
        //   bOverride_Bloom_Tint = true ([0.5, 0.85, 0.95]), bOverride_Scene_TonemapperScale = false
        //   (so WorldInfo's 1.5 survives!).
        // - Priority 5 inner volume sets bOverride_Scene_Colorize = false, bOverride_Bloom_Tint = false,
        //   bOverride_Scene_TonemapperScale = true (0.85), bOverride_Scene_MidTones = true ([1.0, 1.0, 0.8])
        //   (so Priority 1's colorize & bloom_tint survive while tonemapper_scale & mid_tones update!).
        let wi = PostProcessSettings {
            source: "Synth:WorldInfo_0".into(),
            b_unbound: true,
            priority: 0.0,
            bloom_scale: 0.5,
            bloom_tint: [0.6, 0.9, 1.0],
            tonemapper_scale: 1.5,
            desaturation: 0.0,
            shadows: [0.025, 0.025, 0.025],
            mid_tones: [1.1, 1.0, 1.0],
            high_lights: [1.0, 1.0, 1.0],
            colorize: [1.0, 1.0, 1.0],
            rim_shader_color: Some([0.4, 0.6, 0.9]),
            has_explicit_settings: true,
            ..Default::default()
        };

        let mut p1_mask = PostProcessOverrideMask::ue3_defaults();
        p1_mask.colorize = true;
        p1_mask.tonemapper_scale = false;
        p1_mask.bloom_tint = true;
        p1_mask.rim_shader_color = false;
        let vol_p1 = BoundedPostProcessVolume::new(
            PostProcessSettings {
                source: "Synth:Vol_Prio1".into(),
                priority: 1.0,
                bloom_scale: 0.7,
                bloom_tint: [0.5, 0.85, 0.95],
                tonemapper_scale: 1.0, // NOT overridden -> must NOT clobber WorldInfo 1.5!
                desaturation: 0.2,
                colorize: [0.92, 1.0, 1.08],
                mid_tones: [1.0, 0.8, 0.6],
                high_lights: [1.05, 1.05, 1.0],
                shadows: [0.01, -0.02, 0.0],
                rim_shader_color: None, // NOT overridden -> must NOT wipe WorldInfo rim!
                has_explicit_settings: true,
                ..Default::default()
            },
            [0.0, 0.0, 0.0],
            [500.0, 500.0, 500.0],
            0.0,
        )
        .with_override_mask(p1_mask);

        let mut p5_mask = PostProcessOverrideMask::ue3_defaults();
        p5_mask.colorize = false;
        p5_mask.bloom_tint = false;
        p5_mask.tonemapper_scale = true;
        p5_mask.rim_shader_color = false;
        let vol_p5 = BoundedPostProcessVolume::new(
            PostProcessSettings {
                source: "Synth:Vol_Prio5".into(),
                priority: 5.0,
                bloom_scale: 0.35,
                bloom_tint: [1.0, 1.0, 1.0], // NOT overridden -> must NOT clobber Vol_Prio1 tint!
                tonemapper_scale: 0.85,      // overridden -> replaces 1.5!
                desaturation: 0.05,
                colorize: [1.0, 1.0, 1.0],   // NOT overridden -> must NOT clobber Vol_Prio1 colorize!
                mid_tones: [1.0, 1.0, 0.8],
                high_lights: [1.0, 1.0, 1.0],
                shadows: [0.0, 0.0, 0.0],
                rim_shader_color: None,
                has_explicit_settings: true,
                ..Default::default()
            },
            [200.0, 200.0, 0.0],
            [300.0, 300.0, 500.0],
            0.0,
        )
        .with_override_mask(p5_mask);

        let mut lights = SceneLights::default();
        lights.world_info_post_process = Some(wi);
        lights.bounded_post_process_volumes = vec![vol_p5, vol_p1];

        // Inside Priority 1 only: inherits tonemapper_scale = 1.5 and rim_shader_color from WorldInfo,
        // applies Vol_Prio1 colorize/bloom_tint/mid_tones/shadows (including negative green shadow!).
        let at_p1 = lights.post_process_for_camera([50.0, 50.0, 100.0]);
        assert_eq!(at_p1.source, "Synth:Vol_Prio1");
        assert!((at_p1.tonemapper_scale - 1.5).abs() < 1e-5, "{}", at_p1.tonemapper_scale);
        assert_eq!(at_p1.colorize, [0.92, 1.0, 1.08]);
        assert_eq!(at_p1.bloom_tint, [0.5, 0.85, 0.95]);
        assert_eq!(at_p1.shadows, [0.01, -0.02, 0.0]);
        assert_eq!(at_p1.rim_shader_color, Some([0.4, 0.6, 0.9]));

        // Inside overlap of Priority 1 + Priority 5: keeps Vol_Prio1 colorize & bloom_tint & WorldInfo rim,
        // while applying Vol_Prio5 tonemapper_scale = 0.85, bloom_scale = 0.35, mid_tones = [1, 1, 0.8]!
        let at_p5 = lights.post_process_for_camera([250.0, 250.0, 100.0]);
        assert_eq!(at_p5.source, "Synth:Vol_Prio5");
        assert!((at_p5.tonemapper_scale - 0.85).abs() < 1e-5, "{}", at_p5.tonemapper_scale);
        assert!((at_p5.bloom_scale - 0.35).abs() < 1e-5, "{}", at_p5.bloom_scale);
        assert_eq!(at_p5.mid_tones, [1.0, 1.0, 0.8]);
        assert_eq!(at_p5.colorize, [0.92, 1.0, 1.08]);
        assert_eq!(at_p5.bloom_tint, [0.5, 0.85, 0.95]);
        assert_eq!(at_p5.rim_shader_color, Some([0.4, 0.6, 0.9]));
    }

    #[test]
    fn p5_09_package_decode_honors_explicit_boverride_false_and_heightfog_default_extinction() {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_ppv = b.add_import("Core", "Class", pkg_engine, "PostProcessVolume");
        let cls_model = b.add_import("Core", "Class", pkg_engine, "Model");
        let cls_hf = b.add_import("Core", "Class", pkg_engine, "HeightFogComponent");

        let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
        let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
        b.set_outer(pers, world);

        // HeightFogComponent omitting ExtinctionDistance must default to UE3's 100_000_000.0.
        let mut hf_pay = vec![0u8; PropertyPrefix::Component.bytes()];
        hf_pay.extend(b.bool_tag("bEnabled", true));
        hf_pay.extend(b.float_tag("Height", 8_500.0));
        hf_pay.extend(b.float_tag("Density", 0.0003));
        hf_pay.extend(b.float_tag("LightBrightness", 1.0));
        hf_pay.extend(b.struct_tag("LightColor", "Color", &[251, 145, 85, 255]));
        hf_pay.extend(b.none());
        let hf = b.add_export(cls_hf, "HeightFogComponent_0", hf_pay);
        b.set_outer(hf, pers);

        // PostProcessVolume explicitly setting bOverride_Bloom_Tint=false & bOverride_Scene_Colorize=false.
        let ppv = b.add_export(cls_ppv, "PostProcessVolume_0", vec![]);
        b.set_outer(ppv, pers);
        let mut model_pay = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        model_pay.extend(b.none());
        for f in [0.0f32, 0.0, 0.0, 500.0, 500.0, 500.0, 900.0] {
            model_pay.extend_from_slice(&f.to_le_bytes());
        }
        let model = b.add_export(cls_model, "Model_0", model_pay);
        b.set_outer(model, ppv);

        let mut pp_inner = Vec::new();
        pp_inner.extend(b.bool_tag("bOverride_Bloom_Tint", false));
        pp_inner.extend(b.bool_tag("bOverride_Scene_Colorize", false));
        pp_inner.extend(b.bool_tag("bOverride_Scene_TonemapperScale", false));
        pp_inner.extend(b.float_tag("Bloom_Scale", 0.4));
        pp_inner.extend(b.float_tag("Scene_TonemapperScale", 2.0)); // gated OFF by bOverride=false!
        pp_inner.extend(b.struct_tag("Scene_Colorize", "Vector", &vec3_bytes([0.7, 0.8, 1.3]))); // gated OFF!
        pp_inner.extend(b.struct_tag("Scene_MidTones", "Vector", &vec3_bytes([1.0, 0.8, 0.6])));
        pp_inner.extend(b.none());

        let mut ppv_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        ppv_pay.extend(b.bool_tag("bEnabled", true));
        ppv_pay.extend(b.float_tag("Priority", 1.0));
        ppv_pay.extend(b.struct_tag("Settings", "PostProcessSettings", &pp_inner));
        ppv_pay.extend(b.object_tag("Brush", model));
        ppv_pay.extend(b.struct_tag("Location", "Vector", &vec3_bytes([0.0, 0.0, 0.0])));
        ppv_pay.extend(b.none());
        b.set_payload(ppv, ppv_pay);

        let pkg_bytes = container(&b.build(), 0x20000);
        let dir = std::env::temp_dir().join(format!("ow_p5_09_boverride_{}", std::process::id()));
        let files: Vec<(&str, &[u8])> = vec![("SynthOverride_P.upk", &pkg_bytes)];
        let mut defs = DefStore::from_synthetic(
            &dir,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let pkg_id = defs
            .code_mut()
            .1
            .load(&PackageName::parse("SynthOverride_P").unwrap())
            .unwrap();
        let mut space = ObjectSpace::new();
        let mut scene = Scene::empty("SynthOverride_P", SceneAssets::new(&dir));
        scene.levels.push(SceneLevel {
            name: "SynthOverride_P".into(),
            package: pkg_id,
        });

        let lights = SceneLights::read(&mut defs, &mut space, &scene);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(lights.errors.is_empty(), "{:?}", lights.errors);

        let decoded_hf = lights.height_fog.as_ref().expect("height fog");
        assert_eq!(decoded_hf.extinction_distance, 100_000_000.0);

        let bvol = lights
            .bounded_post_process_volumes
            .first()
            .expect("bounded volume");
        assert!(!bvol.override_mask.bloom_tint);
        assert!(!bvol.override_mask.colorize);
        assert!(!bvol.override_mask.tonemapper_scale);
        assert!(bvol.override_mask.bloom_scale);
        assert!(bvol.override_mask.mid_tones);
        // Unset (0.0) when `bOverride_Scene_TonemapperScale == false` so
        // `postprocess.rs::effective_tonemapper_scale()` falls back to cooked `Startup.upk`
        // `UberPostProcessEffect_0.TonemapperScale = 1.1`.
        assert_eq!(bvol.settings.tonemapper_scale, 0.0);
        assert_eq!(bvol.settings.colorize, [1.0, 1.0, 1.0]);
        assert_eq!(bvol.settings.mid_tones, [1.0, 0.8, 0.6]);
    }

    #[test]
    fn w6_7_unbound_volume_preserves_world_info_tonemapper_scale_and_colorize_when_unoverridden() {
        let wi = PostProcessSettings {
            source: "Synth:WorldInfo_0".into(),
            b_unbound: true,
            priority: 0.0,
            tonemapper_scale: 1.5,
            shadows: [0.025, 0.025, 0.025],
            mid_tones: [1.1, 1.0, 1.0],
            colorize: [1.04, 1.0, 0.96],
            has_explicit_settings: true,
            ..Default::default()
        };
        let unbound_overlay = PostProcessSettings {
            source: "Synth:UnboundGrade_0".into(),
            b_unbound: true,
            priority: 1.0,
            tonemapper_scale: 1.0, // default neutral -> must preserve WorldInfo 1.5
            colorize: [1.0, 1.0, 1.0], // default neutral -> must preserve WorldInfo colorize
            shadows: [0.01, -0.02, 0.0],
            mid_tones: [1.2, 1.0, 0.8],
            desaturation: 0.2,
            has_explicit_settings: true,
            ..Default::default()
        };

        let mut lights = SceneLights::default();
        lights.world_info_post_process = Some(wi);
        lights.post_process_volumes = vec![unbound_overlay];

        let sampled = lights.post_process_for_camera([100.0, 200.0, 300.0]);
        assert_eq!(sampled.source, "Synth:UnboundGrade_0");
        assert!(
            (sampled.tonemapper_scale - 1.5).abs() < 1e-5,
            "unbound volume with default tonemapper_scale=1.0 must inherit WorldInfo 1.5, got {:?}",
            sampled.tonemapper_scale
        );
        assert_eq!(sampled.colorize, [1.04, 1.0, 0.96]);
        assert_eq!(sampled.shadows, [0.01, -0.02, 0.0]);
        assert_eq!(sampled.mid_tones, [1.2, 1.0, 0.8]);
        assert!((sampled.desaturation - 0.2).abs() < 1e-6);

        // When the unbound volume explicitly authors a non-default tonemapper_scale (e.g. 0.85),
        // it overrides WorldInfo cleanly.
        lights.post_process_volumes[0].tonemapper_scale = 0.85;
        let overridden = lights.post_process_for_camera([100.0, 200.0, 300.0]);
        assert!((overridden.tonemapper_scale - 0.85).abs() < 1e-5);
    }

    #[test]
    fn w7_1_initial_celestial_sky_for_map_populates_glacial_aurora_and_southern_shelf_sun_glow() {
        use crate::daynight::{
            DayNightCycle, DayNightExtendedCurves, FloatCurve, FloatKeyframe,
        };
        let mut lights = SceneLights::default();
        lights.day_night = Some(DayNightCycle {
            duration: 200.0,
            sun_color: None,
            sun_brightness: None,
            sky_upper_color: None,
            sky_upper_brightness: None,
            sky_lower_color: None,
            sky_lower_brightness: None,
            fog_color: None,
            fog_density: None,
            fog_brightness: None,
            fog_start: None,
            fog_height: None,
            sky_time_of_day: Some(FloatCurve {
                points: vec![
                    FloatKeyframe { time: 0.0, value: 192.0 },
                    FloatKeyframe { time: 41.9, value: 64.0 },
                    FloatKeyframe { time: 200.0, value: 192.0 },
                ],
            }),
        });
        lights.day_night_extended = Some(DayNightExtendedCurves {
            enable_aurora: Some(FloatCurve {
                points: vec![
                    FloatKeyframe { time: 0.0, value: 0.0 },
                    FloatKeyframe { time: 41.9, value: 1.0 },
                    FloatKeyframe { time: 200.0, value: 0.0 },
                ],
            }),
            sun_spot_brightness: Some(FloatCurve {
                points: vec![
                    FloatKeyframe { time: 0.0, value: 40.0 },
                    FloatKeyframe { time: 41.9, value: 0.0 },
                ],
            }),
            ..Default::default()
        });

        let glacial = lights
            .initial_celestial_sky_for_map("Glacial_P")
            .expect("Glacial celestial sky");
        assert!(
            glacial.aurora_intensity > 0.70,
            "Glacial twilight must enable aurora: {:?}",
            glacial.aurora_intensity
        );
        assert!(
            glacial.star_visibility > 0.60,
            "Glacial twilight must enable pinpoint stars: {:?}",
            glacial.star_visibility
        );

        let shelf = lights
            .initial_celestial_sky_for_map("SouthernShelf_P")
            .expect("SouthernShelf celestial sky");
        assert_eq!(shelf.aurora_intensity, 0.0, "daytime SouthernShelf must suppress aurora");
        assert!(shelf.star_visibility < 0.05, "daytime SouthernShelf must suppress stars");
        assert!(
            shelf.cloud_brightness >= 1.35 && shelf.sunlit_horizon_glow >= 0.80,
            "daytime SouthernShelf must boost sunlit clouds & horizon glow: cb={} glow={}",
            shelf.cloud_brightness,
            shelf.sunlit_horizon_glow
        );
    }

    #[test]
    fn w8_3_active_height_fogs_filters_disabled_sorts_descending_and_reads_sun_tod() {
        use ow_core::{PackageName, ParityMode};
        use ow_defs::DefStore;
        use ow_defs::identity::IdentityPolicy;
        use ow_package::testkit::{PackageBuilder, container};

        // 1. active_height_fogs strictly excludes kismet_activated (bEnabled=false) persistent fogs
        //    and sorts active classic HeightFogComponents descending by Height before exponential fogs.
        let mut lights = SceneLights::default();
        lights.height_fogs = vec![
            HeightFog { path: "DisabledPers".into(), level: "Syn_P".into(), height: 1_500.0, density: 0.000_3, start_distance: 0.0, kismet_activated: true, ..Default::default() },
            HeightFog { path: "LowActive".into(), level: "Syn_Light".into(), height: 2_500.0, density: 4e-5, start_distance: 1_000.0, kismet_activated: false, ..Default::default() },
            HeightFog { path: "HighActive".into(), level: "Syn_Light".into(), height: 9_800.0, density: 2e-5, start_distance: 4_000.0, kismet_activated: false, ..Default::default() },
            HeightFog { path: "ExpActive".into(), level: "Syn_Light".into(), height: 12_000.0, density: 0.005, start_distance: 0.0, is_exponential: true, kismet_activated: false, ..Default::default() },
        ];
        let active = lights.active_height_fogs();
        assert_eq!(active.len(), 3);
        assert_eq!(active[0].path, "HighActive");
        assert_eq!(active[1].path, "LowActive");
        assert_eq!(active[2].path, "ExpActive");
        assert!(active.iter().all(|f| !f.kismet_activated));

        // 2. Synthetic package decode: actor bEnabled=false disables child HeightFogComponent and
        //    ExponentialHeightFogComponent, while DominantDirectionalLightComponent decodes ToD & Lightmass params.
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_hf_actor = b.add_import("Core", "Class", pkg_engine, "HeightFog");
        let cls_hf_comp = b.add_import("Core", "Class", pkg_engine, "HeightFogComponent");
        let cls_exp_actor = b.add_import("Core", "Class", pkg_engine, "ExponentialHeightFog");
        let cls_exp_comp = b.add_import("Core", "Class", pkg_engine, "ExponentialHeightFogComponent");

        let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
        let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
        b.set_outer(pers, world);

        let mut dis_actor_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        dis_actor_pay.extend(b.bool_tag("bEnabled", false));
        dis_actor_pay.extend(b.none());
        let dis_hf_actor = b.add_export(cls_hf_actor, "HeightFog_Disabled", dis_actor_pay.clone());
        b.set_outer(dis_hf_actor, pers);
        let mut hf_pay = vec![0u8; PropertyPrefix::Component.bytes()];
        hf_pay.extend(b.float_tag("Height", 5_000.0));
        hf_pay.extend(b.float_tag("Density", 0.000_3));
        hf_pay.extend(b.struct_tag("LightColor", "Color", &[255, 200, 150, 255]));
        hf_pay.extend(b.none());
        let dis_hf_comp = b.add_export(cls_hf_comp, "HeightFogComponent_0", hf_pay.clone());
        b.set_outer(dis_hf_comp, dis_hf_actor);

        let dis_exp_actor = b.add_export(cls_exp_actor, "ExpFog_Disabled", dis_actor_pay);
        b.set_outer(dis_exp_actor, pers);
        let mut exp_pay = vec![0u8; PropertyPrefix::Component.bytes()];
        exp_pay.extend(b.float_tag("FogDensity", 0.01));
        exp_pay.extend(b.none());
        let dis_exp_comp = b.add_export(cls_exp_comp, "ExponentialHeightFogComponent_0", exp_pay);
        b.set_outer(dis_exp_comp, dis_exp_actor);

        let mut en_actor_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        en_actor_pay.extend(b.bool_tag("bEnabled", true));
        en_actor_pay.extend(b.none());
        let en_hf_actor = b.add_export(cls_hf_actor, "HeightFog_Enabled", en_actor_pay);
        b.set_outer(en_hf_actor, pers);
        let en_hf_comp = b.add_export(cls_hf_comp, "HeightFogComponent_1", hf_pay);
        b.set_outer(en_hf_comp, en_hf_actor);

        let bytes = container(&b.build(), 0x20000);
        let dir = std::env::temp_dir().join(format!("ow_w8_3_fog_{}", std::process::id()));
        let files: Vec<(&str, &[u8])> = vec![("SynthW8Fog_P.upk", &bytes)];
        let mut defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let pkg_id = defs.code_mut().1.load(&PackageName::parse("SynthW8Fog_P").unwrap()).unwrap();
        let mut space = ObjectSpace::new();
        let mut scene = crate::scene::Scene::empty("SynthW8Fog_P", crate::scene::SceneAssets::new(&dir));
        scene.levels.push(crate::scene::SceneLevel { name: "SynthW8Fog_P".into(), package: pkg_id });
        let decoded = SceneLights::read(&mut defs, &mut space, &scene);
        let _ = std::fs::remove_dir_all(&dir);
        let decoded_active = decoded.active_height_fogs();
        assert_eq!(decoded_active.len(), 1, "only enabled HeightFog_Enabled must survive: {decoded_active:?}");
        assert!(decoded_active[0].path.contains("HeightFog_Enabled"));

        // 3. SunTodParams SDF shadow parameters & dominant_lightmap_tod defaults.
        let tod = SunTodParams { light_source_angle: 0.6, shadow_exponent: 2.5, ..Default::default() };
        let sdf = tod.sdf_shadow_params();
        assert!((sdf[1] - 5.0).abs() < 1e-4 && (sdf[0] - (-0.4)).abs() < 1e-4 && (sdf[2] - 2.5).abs() < 1e-5);
    }
}
