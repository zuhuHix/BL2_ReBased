//! Owner: lane H8-MATERIALS (extended by V4-PBR-NORMALS-LIGHTS-FOG). The scene's light as its packages give it: the
//! dominant directional light (its actor's rotation, its component's colour and brightness), the sky light (upper and
//! lower colours and brightnesses), decoded point and spot lights (from `StaticLightCollectionActor` and standalone
//! placed light actors), optional `HeightFogComponent` parameters, and a census of the lightmap and shadow-map exports
//! the levels hold.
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
//! - height fog comes from `Engine.HeightFogComponent` under `TheWorld.PersistentLevel.` (prefix 8).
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

use ow_core::DetMap;
use ow_core::num::sqrt_f64;
use ow_core::units::Rotator;
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::ids::ObjRef;
use ow_object::prefix::PropertyPrefix;
use ow_object::value::Value;
use ow_package::PackageId;
use ow_package::package::Package;
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, NoArrayTypes, PropEntry, PropValue};

use crate::frame::{self, Vec3};
use crate::scene::{Scene, read, read_bool, read_float, read_rotator, struct_field};

/// The tag the directional light component's stream starts with (`prepare_level.py`).
pub const DIRECTIONAL_ANCHOR: &str = "LightmassSettings";
/// Maximum active dynamic point/spot lights uploaded to the GPU shader (matching `prepare_level.py`
/// `SANCTUARY_LIGHT_SELECTION.max_imported`; UNVERIFIED host performance cap).
pub const MAX_DYNAMIC_LIGHTS: usize = 128;
/// Spatial selection policy constants ported from `tools/prepare_level.py` `SANCTUARY_LIGHT_SELECTION`
/// (UNVERIFIED host performance cap).
pub const LIGHT_MIN_RADIUS: f32 = 128.0;
pub const LIGHT_MIN_BRIGHTNESS: f32 = 0.1;
pub const LIGHT_CELL_SIZE: f64 = 1500.0;
pub const LIGHT_MAX_PER_CELL: usize = 2;
/// Bytes per component in a `StaticLightCollectionActor` untagged tail (`FMatrix` = 16 `f32`s).
const LIGHT_COLLECTION_TAIL_ENTRY: usize = 64;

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
    /// Inner spot cone half-angle in degrees (`0.0..=outer_cone_deg`).
    pub inner_cone_deg: f32,
    /// Outer spot cone half-angle in degrees (`(0.0, 90.0)` for spot lights).
    pub outer_cone_deg: f32,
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
            inner_cone_deg: 0.0,
            outer_cone_deg: 0.0,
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
            inner_cone_deg,
            outer_cone_deg,
        }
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

    /// Selection priority score (`brightness * radius`, matching `prepare_level.py`).
    pub fn score(&self) -> f64 {
        f64::from(self.brightness) * f64::from(self.radius)
    }
}

/// Decoded `Engine.HeightFogComponent` parameters (UNVERIFIED host fog approximation).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct HeightFog {
    pub path: String,
    pub level: String,
    /// Linear RGB fog light colour.
    pub color: [f32; 3],
    pub brightness: f32,
    pub density: f32,
    pub start_distance: f32,
    pub extinction_distance: f32,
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
    let mut valid: Vec<DynamicLight> = lights.iter().filter(|l| l.is_valid()).cloned().collect();
    if valid.len() <= max_lights {
        valid.sort_by(|a, b| {
            b.score()
                .total_cmp(&a.score())
                .then_with(|| a.level.cmp(&b.level))
                .then_with(|| a.path.cmp(&b.path))
        });
        return valid;
    }

    // Apply Sanctuary spatial-cell quota + threshold cap when pool exceeds max_lights.
    let mut buckets: DetMap<(i64, i64, i64), Vec<DynamicLight>> = DetMap::new();
    for light in valid {
        if light.radius < LIGHT_MIN_RADIUS || light.brightness < LIGHT_MIN_BRIGHTNESS {
            continue;
        }
        let cell = (
            (f64::from(light.position[0]) / LIGHT_CELL_SIZE).floor() as i64,
            (f64::from(light.position[1]) / LIGHT_CELL_SIZE).floor() as i64,
            (f64::from(light.position[2]) / LIGHT_CELL_SIZE).floor() as i64,
        );
        buckets.entry(cell).or_default().push(light);
    }

    let mut winners: Vec<DynamicLight> = Vec::new();
    for (_, mut items) in buckets {
        items.sort_by(|a, b| {
            b.score()
                .total_cmp(&a.score())
                .then_with(|| a.level.cmp(&b.level))
                .then_with(|| a.path.cmp(&b.path))
        });
        winners.extend(items.into_iter().take(LIGHT_MAX_PER_CELL));
    }
    winners.sort_by(|a, b| {
        b.score()
            .total_cmp(&a.score())
            .then_with(|| a.level.cmp(&b.level))
            .then_with(|| a.path.cmp(&b.path))
    });
    winners.truncate(max_lights);
    winners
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

impl Sun {
    /// The unit direction toward the light: the actor's backward axis.
    pub fn toward(&self) -> Vec3 {
        frame::rotator_forward(self.rotation).map(|v| -v)
    }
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
    /// First enabled `Engine.HeightFogComponent` found in the scene's levels (UNVERIFIED host approximation).
    pub height_fog: Option<HeightFog>,
    pub lightmaps: LightmapCensus,
    /// What could not be read, one line each.
    pub errors: Vec<String>,
}

/// An `FColor` (bytes) as linear colour: each channel over 255 to the power 2.2.
pub fn linear_color(rgb: [u8; 3]) -> [f32; 3] {
    rgb.map(|c| ow_core::num::pow_f32(f32::from(c) / 255.0, 2.2))
}

impl SceneLights {
    /// Reads the lights of `scene`'s levels through `defs` and `space` (the store and space the scene was loaded
    /// with).
    pub fn read(defs: &mut DefStore, space: &mut ObjectSpace, scene: &Scene) -> SceneLights {
        let mut lights = SceneLights::default();
        for level in &scene.levels {
            let package = level.package;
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
                        if lights.sun.is_none() {
                            match read_sun(defs, space, package, index) {
                                Ok((rotation, color, brightness, tags_at, light_guid)) => {
                                    lights.sun = Some(Sun {
                                        path,
                                        level: level.name.clone(),
                                        rotation,
                                        color,
                                        brightness,
                                        tags_at,
                                        light_guid,
                                    });
                                }
                                Err(e) => lights.errors.push(format!("{}:{path}: {e}", level.name)),
                            }
                        }
                    }
                    "Engine.SkyLightComponent" if path.starts_with("TheWorld.PersistentLevel.") => {
                        lights.skies += 1;
                        if lights.sky.is_none() {
                            match read_sky(defs, space, package, index) {
                                Ok(sky) => {
                                    lights.sky = Some(SkyLight {
                                        path,
                                        level: level.name.clone(),
                                        ..sky
                                    })
                                }
                                Err(e) => lights.errors.push(format!("{}:{path}: {e}", level.name)),
                            }
                        }
                    }
                    "Engine.HeightFogComponent" if path.starts_with("TheWorld.PersistentLevel.") => {
                        if lights.height_fog.is_none() {
                            match read_height_fog(defs, space, package, index) {
                                Ok(Some(fog)) => {
                                    lights.height_fog = Some(HeightFog {
                                        path,
                                        level: level.name.clone(),
                                        ..fog
                                    });
                                }
                                Ok(None) => {}
                                Err(e) => lights.errors.push(format!("{}:{path}: {e}", level.name)),
                            }
                        }
                    }
                    "Engine.StaticLightCollectionActor"
                        if path.starts_with("TheWorld.PersistentLevel.") =>
                    {
                        match read_light_collection(defs, space, package, index, &level.name) {
                            Ok(found) => lights.dynamic_lights.extend(found),
                            Err(e) => lights.errors.push(format!("{}:{path}: {e}", level.name)),
                        }
                    }
                    "Engine.PointLightComponent" | "Engine.SpotLightComponent"
                        if path.starts_with("TheWorld.PersistentLevel.")
                            && outer_class != "Engine.StaticLightCollectionActor" =>
                    {
                        let kind = if class == "Engine.SpotLightComponent" {
                            DynamicLightKind::Spot
                        } else {
                            DynamicLightKind::Point
                        };
                        match read_standalone_light(
                            defs,
                            space,
                            package,
                            index,
                            outer,
                            kind,
                            &level.name,
                            &path,
                        ) {
                            Ok(Some(light)) => lights.dynamic_lights.push(light),
                            Ok(None) => {}
                            Err(e) => lights.errors.push(format!("{}:{path}: {e}", level.name)),
                        }
                    }
                    _ => {}
                }
            }
        }
        lights
    }
}

/// What [`read_sun`] reads: the actor's rotation, the linear colour, the brightness, where the tags start and the
/// `LightGuid`.
type SunRead = (Rotator, [f32; 3], f32, usize, Option<[i32; 4]>);

/// The directional light actor `index`'s rotation, and its component's linear colour, brightness and tag start.
fn read_sun(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    package: u32,
    index: i32,
) -> Result<SunRead, String> {
    let actor = defs
        .load_export(space, package, index, PropertyPrefix::PlacedActor)
        .map_err(|e| e.to_string())?;
    let rotation = read_rotator(space, actor, "Rotation")?;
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
    Ok((
        rotation,
        linear_color(color),
        brightness,
        tags_at,
        light_guid,
    ))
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

/// A sky light component's colours and brightnesses, through the store (path and level filled by the caller).
fn read_sky(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    package: u32,
    index: i32,
) -> Result<SkyLight, String> {
    let o = defs
        .load_export(space, package, index, PropertyPrefix::Component)
        .map_err(|e| e.to_string())?;
    let color = |name: &str| -> Result<[f32; 3], String> {
        let v = read(space, o, name)?.ok_or_else(|| format!("the class declares no {name}"))?;
        let byte = |c: &str| match struct_field(space, v, c) {
            Some(Value::Byte(b)) => Ok(*b),
            _ => Err(format!("{name}.{c} is not a byte")),
        };
        Ok(linear_color([byte("R")?, byte("G")?, byte("B")?]))
    };
    Ok(SkyLight {
        path: String::new(),
        level: String::new(),
        color: color("LightColor")?,
        brightness: read_float(space, o, "Brightness")?,
        lower_color: color("LowerColor")?,
        lower_brightness: read_float(space, o, "LowerBrightness")?,
    })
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

/// Reads an enabled `Engine.HeightFogComponent` (prefix 8); returns `Ok(None)` when disabled.
fn read_height_fog(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    package: PackageId,
    index: i32,
) -> Result<Option<HeightFog>, String> {
    let o = defs
        .load_export(space, package, index, PropertyPrefix::Component)
        .map_err(|e| e.to_string())?;
    if matches!(read_bool(space, o, "bEnabled"), Ok(false)) {
        return Ok(None);
    }
    let color = read_color_prop(space, o, "LightColor")?;
    let brightness = read_float(space, o, "LightBrightness").unwrap_or(1.0);
    let density = read_float(space, o, "Density")?;
    let start_distance = read_float(space, o, "StartDistance").unwrap_or(0.0);
    let extinction_distance = read_float(space, o, "ExtinctionDistance").unwrap_or(100_000.0);
    if !color.iter().all(|c| c.is_finite())
        || !brightness.is_finite()
        || !density.is_finite()
        || !start_distance.is_finite()
        || !extinction_distance.is_finite()
        || density <= 0.0
    {
        return Ok(None);
    }
    let start_distance = start_distance.max(0.0);
    Ok(Some(HeightFog {
        path: String::new(),
        level: String::new(),
        color,
        brightness: brightness.max(0.0),
        density,
        start_distance,
        extinction_distance: extinction_distance.max(start_distance),
    }))
}

/// Reads common fields of a loaded `PointLightComponent` or `SpotLightComponent` object, returning `Ok(None)` when
/// disabled or outside valid bounds.
#[allow(clippy::too_many_arguments)]
fn build_light_from_component(
    space: &ObjectSpace,
    comp: ObjRef,
    kind: DynamicLightKind,
    position: [f32; 3],
    forward: [f32; 3],
    level: &str,
    path: &str,
) -> Result<Option<DynamicLight>, String> {
    if matches!(read_bool(space, comp, "bEnabled"), Ok(false)) {
        return Ok(None);
    }
    let brightness = read_float(space, comp, "Brightness")?;
    let color = read_color_prop(space, comp, "LightColor")?;
    let radius = read_float(space, comp, "Radius")?;
    let (inner_cone_deg, outer_cone_deg, direction) = if kind == DynamicLightKind::Spot {
        let outer = read_float(space, comp, "OuterConeAngle")?;
        let inner = read_float(space, comp, "InnerConeAngle").unwrap_or(0.0);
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
        inner_cone_deg,
        outer_cone_deg,
    };
    if light.is_valid() {
        Ok(Some(light))
    } else {
        Ok(None)
    }
}

/// Reads every valid point and spot light component held by `StaticLightCollectionActor` export `index`.
fn read_light_collection(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    package: PackageId,
    index: i32,
    level: &str,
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
                    let b = &pkg.data[base + k * 4..base + k * 4 + 4];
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
            let kind = match comp_class.as_str() {
                "Engine.PointLightComponent" => DynamicLightKind::Point,
                "Engine.SpotLightComponent" => DynamicLightKind::Spot,
                _ => continue,
            };
            let comp_path = pkg.path_of(comp_ref).unwrap_or_default();
            components.push((comp_ref, kind, comp_path));
            component_matrices.push(matrices.get(slot).copied().flatten());
        }
        (components, component_matrices)
    };

    let mut out = Vec::with_capacity(refs.len());
    for ((comp_ref, kind, comp_path), tail_xf) in refs.into_iter().zip(tail_matrices) {
        let Ok(comp) = defs.load_export(space, package, comp_ref, PropertyPrefix::Component) else {
            continue;
        };
        let Some((position, forward)) = read_matrix_pos_forward(space, comp).or(tail_xf) else {
            continue;
        };
        if let Ok(Some(light)) =
            build_light_from_component(space, comp, kind, position, forward, level, &comp_path)
        {
            out.push(light);
        }
    }
    Ok(out)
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
    level: &str,
    path: &str,
) -> Result<Option<DynamicLight>, String> {
    let comp = defs
        .load_export(space, package, index, PropertyPrefix::Component)
        .map_err(|e| e.to_string())?;
    let transform = if outer > 0
        && let Ok(actor) = defs.load_export(space, package, outer, PropertyPrefix::PlacedActor)
        && let Ok(position) = read_vec3(space, actor, "Location")
    {
        let rot = read_rotator(space, actor, "Rotation").unwrap_or_default();
        Some((position, frame::rotator_forward(rot)))
    } else {
        read_matrix_pos_forward(space, comp)
    };
    let Some((position, forward)) = transform else {
        return Ok(None);
    };
    build_light_from_component(space, comp, kind, position, forward, level, path)
}

#[cfg(test)]
mod tests;
