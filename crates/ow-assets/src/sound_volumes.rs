//! Clean-room extractor for cooked `WillowGame.WillowReplicatedAmbientSound` placements and
//! `AkAudio.WwiseSoundVolume` zones across persistent and streamed `*_Audio` level packages.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Lane `A1-2` (`lane/a1-2-cooked-blizzard-soundscape-and-cascade-subuv`).
//!
//! Reads actor tags with `PropertyPrefix::PlacedActor` (26 bytes, fallback `PropertyPrefix::Ordinary` 4 bytes),
//! decodes `WwiseSoundVolume` array properties (`EnvironmentalEffects`, `SuppressedEnvironments`,
//! `OccludedVolumes`) via [`SchemaTyper`], and decodes child `BrushComponent.BrushAggGeom` convex hulls
//! via [`crate::collision::decode_aggregate_all_shapes`] + [`crate::collision::transform_brush`] so
//! interior/exterior point containment uses exact brush geometry when present and falls back cleanly to
//! `(midpoint_uu, radius_uu)` sphere bounds.
//!
//! ## Verification status
//! - Export classes (`WillowGame.WillowReplicatedAmbientSound`, `AkAudio.WwiseSoundVolume`), property names
//!   (`AkEvent`, `StopAkEvent`, `bEnabled`, `akPlayEvent`, `bAutoPlay`, `Midpoint`, `FarthestVertexDistance`,
//!   `EnvironmentalEffects`, `SuppressedEnvironments`, `OccludedVolumes`, `EffectSoundBank`, `BrushComponent`),
//!   and `BrushAggGeom` local-to-world transform agreement (`Location + local_hull_center == Midpoint`) were
//!   observed directly in `Glacial_Audio.upk`, `Glacial_P.upk`, `AkAudio.upk`, and `WillowGame.upk`.
//! - Host-side interior/exterior classification heuristics and extraction bounds (`MAX_SOUND_VOLUMES = 256`,
//!   `MAX_REPLICATED_AMBIENT_SOUNDS = 256`) remain **UNVERIFIED** against running `Borderlands2.exe`.

use std::sync::OnceLock;

use ow_core::num::sqrt_f64;
use ow_core::units::Rotator;
use ow_core::DetMap;
use ow_defs::DefStore;
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropEntry, PropValue};
use ow_package::schema::SchemaTyper;

use crate::collision::{COLLISION_ARRAYS, decode_aggregate_all_shapes, transform_brush};
use crate::movement::collide::Brush;
use crate::placement::Placement;
use crate::scene::Scene;

const LEVEL_PREFIX: &str = "TheWorld.PersistentLevel.";

/// Hard upper bound on extracted `AkAudio.WwiseSoundVolume` zones per map (**UNVERIFIED** host bound).
pub const MAX_SOUND_VOLUMES: usize = 256;

/// Hard upper bound on extracted `WillowGame.WillowReplicatedAmbientSound` actors per map (**UNVERIFIED** host bound).
pub const MAX_REPLICATED_AMBIENT_SOUNDS: usize = 256;

/// Maximum number of half-space planes accepted on a single decoded `WwiseSoundVolume` convex hull
/// (**UNVERIFIED** host bound).
pub const MAX_HULL_PLANES: usize = 512;

/// Maximum number of convex hulls retained per `WwiseSoundVolume` (**UNVERIFIED** host bound).
pub const MAX_VOLUME_HULLS: usize = 64;

/// Maximum finite coordinate magnitude accepted on extracted actor/volume positions (uu).
const MAX_COORD_UU: f32 = 1_048_576.0;

/// Maximum finite attenuation or bounding radius accepted on extracted sound actors/volumes (uu).
const MAX_RADIUS_UU: f32 = 1_048_576.0;

/// Default occlusion factor (`0.0..=1.0`) when one endpoint (listener or emitter) is inside a
/// `WwiseSoundVolume` interior zone and the other is outdoors (**UNVERIFIED** host tuning).
pub const DEFAULT_INDOOR_OUTDOOR_OCCLUSION: f32 = 0.72;

/// Default occlusion factor (`0.0..=1.0`) when listener and emitter occupy two distinct,
/// non-overlapping interior `WwiseSoundVolume` zones (**UNVERIFIED** host tuning).
pub const DEFAULT_DIFFERENT_ROOM_OCCLUSION: f32 = 0.65;

/// Array schema for `AkAudio.WwiseSoundVolume` properties observed in `AkAudio.upk`.
const WWISE_SOUND_VOLUME_ARRAYS: &str = "\
EnvironmentalEffects=StructProperty:EnvironmentalEffectSetting\n\
SuppressedEnvironments=ObjectProperty\n\
OccludedVolumes=StructProperty:OccludedVolume\n";

fn sound_volume_typer() -> Option<&'static SchemaTyper> {
    static TYPER: OnceLock<Option<SchemaTyper>> = OnceLock::new();
    TYPER
        .get_or_init(|| {
            let mut typer = SchemaTyper::new_empty();
            typer.add_text(WWISE_SOUND_VOLUME_ARRAYS).ok()?;
            Some(typer)
        })
        .as_ref()
}

fn collision_typer() -> Option<&'static SchemaTyper> {
    static TYPER: OnceLock<Option<SchemaTyper>> = OnceLock::new();
    TYPER
        .get_or_init(|| {
            let mut typer = SchemaTyper::new_empty();
            typer.add_text(COLLISION_ARRAYS).ok()?;
            Some(typer)
        })
        .as_ref()
}

/// One extracted `WillowGame.WillowReplicatedAmbientSound` actor placement.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplicatedAmbientSoundPlacement {
    pub level: String,
    pub actor_path: String,
    pub name: String,
    pub location: [f32; 3],
    /// Leaf Wwise event name (e.g. `"Ak_Play_Map_Glacial_Wind_Blizzard_Start"`).
    pub play_event: Option<String>,
    /// Full package path of the referenced Play `AkEvent`.
    pub play_event_path: Option<String>,
    /// Leaf Wwise stop event name (`StopAkEvent` / `StopEvent`), if present.
    pub stop_event: Option<String>,
    /// `bEnabled` actor flag (defaults to `true` when omitted).
    pub enabled: bool,
    /// `MaxAttenuationRadius` (uu) from the actor or its referenced `AkEvent`, if finite and positive.
    pub max_attenuation_radius: Option<f32>,
    /// Optional `MinDuration` (seconds) from the referenced `AkEvent`.
    pub min_duration_sec: Option<f32>,
    /// Optional `MaxDuration` (seconds) from the referenced `AkEvent`.
    pub max_duration_sec: Option<f32>,
}

/// One `WwiseSoundVolume.OccludedVolume` entry decoded from `OccludedVolumes`.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundVolumeOcclusion {
    /// Target `WwiseSoundVolume` actor path when set (`SoundVolume` property), if non-null.
    pub sound_volume_path: Option<String>,
    pub max_occlusion: f32,
    pub fade_distance: f32,
    pub fade_in: bool,
    pub external_fade: bool,
}

/// One extracted `AkAudio.WwiseSoundVolume` acoustic zone.
#[derive(Debug, Clone, PartialEq)]
pub struct WwiseSoundVolumeZone {
    pub level: String,
    pub actor_path: String,
    pub name: String,
    /// Actor `Location` in world space (uu).
    pub location: [f32; 3],
    /// Volume centroid (`Midpoint`, falling back to brush AABB center or actor `Location`) in world space (uu).
    pub midpoint_uu: [f32; 3],
    /// Volume bounding radius (`FarthestVertexDistance`, falling back to brush half-diagonal) in uu.
    pub radius_uu: f32,
    /// World-space AABB minimum derived from `BrushComponent.BrushAggGeom`, when present (`f64` uu).
    pub bounds_min: Option<[f64; 3]>,
    /// World-space AABB maximum derived from `BrushComponent.BrushAggGeom`, when present (`f64` uu).
    pub bounds_max: Option<[f64; 3]>,
    /// Transformed world-space convex brush hulls from `BrushComponent.BrushAggGeom`, when present.
    pub convex_hulls: Vec<Brush>,
    /// Leaf Wwise ambient event name (`akPlayEvent` / `AmbientSoundEvent` / `PlayEvent`).
    pub ambient_sound_event: Option<String>,
    /// Full package path of the volume's ambient `AkEvent`.
    pub ambient_sound_event_path: Option<String>,
    /// Leaf reverb/environmental effect name (`EnvironmentalEffects[0].Effect` or `EffectSoundBank`).
    pub reverb_effect: Option<String>,
    /// Leaf `EffectSoundBank` name when present.
    pub effect_sound_bank: Option<String>,
    /// `bAutoPlay` property (defaults to `true` when omitted on cooked `WwiseSoundVolume` exports).
    pub auto_play: bool,
    /// Decoded `OccludedVolumes` entries.
    pub occluded_volumes: Vec<SoundVolumeOcclusion>,
    /// Resolved actor paths listed in `SuppressedEnvironments` (e.g. interior igloo suppressing exterior wind).
    pub suppressed_environments: Vec<String>,
}

impl WwiseSoundVolumeZone {
    /// Returns `true` if world-space point `pos` (uu) lies inside this `WwiseSoundVolumeZone`.
    ///
    /// Uses exact transformed convex brush half-space tests when `BrushComponent.BrushAggGeom` hulls
    /// were extracted, falling back to world AABB bounds or the `(midpoint_uu, radius_uu)` sphere.
    pub fn contains_point(&self, pos: [f64; 3]) -> bool {
        if !pos.iter().all(|c| c.is_finite()) {
            return false;
        }
        if let (Some(lo), Some(hi)) = (self.bounds_min, self.bounds_max) {
            if !lo.iter().all(|v| v.is_finite())
                || !hi.iter().all(|v| v.is_finite())
                || lo[0] > hi[0]
                || lo[1] > hi[1]
                || lo[2] > hi[2]
            {
                return false;
            }
            let pad = if self.convex_hulls.is_empty() { 1e-2 } else { 1.0 };
            if pos[0] < lo[0] - pad
                || pos[0] > hi[0] + pad
                || pos[1] < lo[1] - pad
                || pos[1] > hi[1] + pad
                || pos[2] < lo[2] - pad
                || pos[2] > hi[2] + pad
            {
                return false;
            }
            if self.convex_hulls.is_empty() {
                return true;
            }
        }
        if !self.convex_hulls.is_empty() {
            for brush in &self.convex_hulls {
                if brush.planes.is_empty()
                    || brush.planes.len() > MAX_HULL_PLANES
                    || !brush.lo.iter().all(|v| v.is_finite())
                    || !brush.hi.iter().all(|v| v.is_finite())
                    || brush.lo[0] > brush.hi[0]
                    || brush.lo[1] > brush.hi[1]
                    || brush.lo[2] > brush.hi[2]
                {
                    continue;
                }
                if pos[0] < brush.lo[0] - 1.0
                    || pos[0] > brush.hi[0] + 1.0
                    || pos[1] < brush.lo[1] - 1.0
                    || pos[1] > brush.hi[1] + 1.0
                    || pos[2] < brush.lo[2] - 1.0
                    || pos[2] > brush.hi[2] + 1.0
                {
                    continue;
                }
                let inside = brush.planes.iter().all(|plane| {
                    let norm_sq = plane.n[0] * plane.n[0]
                        + plane.n[1] * plane.n[1]
                        + plane.n[2] * plane.n[2];
                    if !norm_sq.is_finite() || norm_sq <= 1e-12 || !plane.d.is_finite() {
                        return false;
                    }
                    let dot = plane.n[0] * pos[0] + plane.n[1] * pos[1] + plane.n[2] * pos[2];
                    dot.is_finite() && dot <= plane.d + 1e-2
                });
                if inside {
                    return true;
                }
            }
            return false;
        }
        if !self.radius_uu.is_finite()
            || self.radius_uu <= 0.0
            || !self.midpoint_uu.iter().all(|c| c.is_finite())
        {
            return false;
        }
        let dx = pos[0] - f64::from(self.midpoint_uu[0]);
        let dy = pos[1] - f64::from(self.midpoint_uu[1]);
        let dz = pos[2] - f64::from(self.midpoint_uu[2]);
        let dist_sq = dx * dx + dy * dy + dz * dz;
        let r = f64::from(self.radius_uu);
        dist_sq.is_finite() && dist_sq <= r * r
    }

    /// Returns `true` when this sound volume represents a sheltered/interior zone that suppresses or
    /// occludes exterior ambience (such as `Glacial_Audio.upk`'s `WwiseSoundVolume_1`
    /// `Ak_Play_Map_Glacial_Interior_Igloo`; **UNVERIFIED** host classification heuristic).
    pub fn is_interior_zone(&self) -> bool {
        if !self.suppressed_environments.is_empty() || !self.occluded_volumes.is_empty() {
            return true;
        }
        for label in [
            self.ambient_sound_event.as_deref(),
            self.reverb_effect.as_deref(),
            self.effect_sound_bank.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            let lower = label.to_ascii_lowercase();
            if lower.contains("interior")
                || lower.contains("internal")
                || lower.contains("igloo")
                || lower.contains("indoor")
                || lower.contains("cave")
                || lower.contains("room")
                || lower.contains("garage")
                || lower.contains("office")
                || lower.contains("bath")
                || lower.contains("shack")
                || lower.contains("building")
                || lower.contains("bunker")
                || lower.contains("basement")
                || lower.contains("hall")
            {
                return true;
            }
        }
        false
    }

    /// Returns `true` if `self` explicitly suppresses `other_actor_path` via `SuppressedEnvironments`
    /// or `OccludedVolumes`.
    pub fn suppresses_volume(&self, other_actor_path: &str) -> bool {
        self.occlusion_for_volume(other_actor_path).is_some()
    }

    /// Returns the maximum occlusion factor (`0.0..=1.0`) this zone applies to `other_actor_path`
    /// via `SuppressedEnvironments` (`1.0`) or `OccludedVolumes` (`max_occlusion`), or `None` if
    /// `other_actor_path` is not suppressed or occluded by this zone.
    pub fn occlusion_for_volume(&self, other_actor_path: &str) -> Option<f32> {
        if other_actor_path.is_empty() {
            return None;
        }
        if self
            .suppressed_environments
            .iter()
            .any(|p| !p.is_empty() && p.eq_ignore_ascii_case(other_actor_path))
        {
            return Some(1.0);
        }
        let mut best: Option<f32> = None;
        for occ in &self.occluded_volumes {
            if occ
                .sound_volume_path
                .as_deref()
                .is_some_and(|p| !p.is_empty() && p.eq_ignore_ascii_case(other_actor_path))
            {
                let v = if occ.max_occlusion.is_finite() {
                    occ.max_occlusion.clamp(0.0, 1.0)
                } else {
                    0.5
                };
                best = Some(best.map_or(v, |prev| prev.max(v)));
            }
        }
        best
    }
}

/// Combined soundscape extraction result from one package or full [`Scene`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MapSoundscapeExtraction {
    pub replicated_ambient_sounds: Vec<ReplicatedAmbientSoundPlacement>,
    pub sound_volumes: Vec<WwiseSoundVolumeZone>,
}

impl MapSoundscapeExtraction {
    /// Computes wall/doorway occlusion in `0.0..=1.0` between `listener_pos` and `emitter_pos`
    /// using this map's extracted `WwiseSoundVolume` zones (**UNVERIFIED** host heuristic).
    pub fn compute_occlusion(&self, listener_pos: [f64; 3], emitter_pos: [f64; 3]) -> f32 {
        compute_sound_volume_occlusion(&self.sound_volumes, listener_pos, emitter_pos)
    }
}

fn innermost_interior_zone<'a>(
    volumes: &'a [WwiseSoundVolumeZone],
    indices: &[usize],
) -> Option<&'a WwiseSoundVolumeZone> {
    indices
        .iter()
        .filter_map(|&idx| volumes.get(idx))
        .filter(|z| z.is_interior_zone())
        .min_by(|a, b| {
            let ra = if a.radius_uu.is_finite() && a.radius_uu > 0.0 {
                a.radius_uu
            } else {
                f32::MAX
            };
            let rb = if b.radius_uu.is_finite() && b.radius_uu > 0.0 {
                b.radius_uu
            } else {
                f32::MAX
            };
            ra.total_cmp(&rb).then_with(|| a.actor_path.cmp(&b.actor_path))
        })
}

/// Computes wall/doorway occlusion in `0.0..=1.0` between `listener_pos` and `emitter_pos` (world-space
/// Unreal Units) from cooked `WwiseSoundVolume` zones (**UNVERIFIED** host acoustic heuristic):
///
/// - Returns `0.0` when `volumes` is empty or any coordinate is non-finite (`NaN`/`Inf`).
/// - Evaluates explicit `SuppressedEnvironments` (`1.0`) and `OccludedVolumes` (`max_occlusion`)
///   between zones containing only one endpoint and zones containing the other.
/// - Applies [`DEFAULT_INDOOR_OUTDOOR_OCCLUSION`] (`0.72`) when one endpoint is inside an interior
///   `WwiseSoundVolume` and the other is outdoors, and [`DEFAULT_DIFFERENT_ROOM_OCCLUSION`] (`0.65`)
///   when they occupy different non-overlapping interior rooms.
/// - Returns `0.0` when both endpoints are outdoors or share the same interior zone (with no
///   explicit cross-volume occlusion).
pub fn compute_sound_volume_occlusion(
    volumes: &[WwiseSoundVolumeZone],
    listener_pos: [f64; 3],
    emitter_pos: [f64; 3],
) -> f32 {
    if volumes.is_empty()
        || !listener_pos.iter().all(|c| c.is_finite())
        || !emitter_pos.iter().all(|c| c.is_finite())
    {
        return 0.0;
    }

    let mut listener_zones: Vec<usize> = Vec::new();
    let mut emitter_zones: Vec<usize> = Vec::new();
    for (idx, zone) in volumes.iter().enumerate() {
        if zone.contains_point(listener_pos) {
            listener_zones.push(idx);
        }
        if zone.contains_point(emitter_pos) {
            emitter_zones.push(idx);
        }
    }

    let mut max_occ: f32 = 0.0;

    // 1. Explicit WwiseSoundVolume SuppressedEnvironments / OccludedVolumes between non-shared zones.
    for &li in &listener_zones {
        if emitter_zones.contains(&li) {
            continue;
        }
        let Some(lz) = volumes.get(li) else {
            continue;
        };
        for &ei in &emitter_zones {
            let Some(ez) = volumes.get(ei) else {
                continue;
            };
            if let Some(occ) = lz.occlusion_for_volume(&ez.actor_path) {
                max_occ = max_occ.max(occ);
            }
        }
    }
    for &ei in &emitter_zones {
        if listener_zones.contains(&ei) {
            continue;
        }
        let Some(ez) = volumes.get(ei) else {
            continue;
        };
        for &li in &listener_zones {
            let Some(lz) = volumes.get(li) else {
                continue;
            };
            if let Some(occ) = ez.occlusion_for_volume(&lz.actor_path) {
                max_occ = max_occ.max(occ);
            }
        }
    }

    // 2. Indoor/outdoor or different-room mismatch heuristic.
    let listener_interior = innermost_interior_zone(volumes, &listener_zones);
    let emitter_interior = innermost_interior_zone(volumes, &emitter_zones);
    match (listener_interior, emitter_interior) {
        (Some(lz), None) => {
            if !lz.contains_point(emitter_pos) {
                max_occ = max_occ.max(DEFAULT_INDOOR_OUTDOOR_OCCLUSION);
            }
        }
        (None, Some(ez)) => {
            if !ez.contains_point(listener_pos) {
                max_occ = max_occ.max(DEFAULT_INDOOR_OUTDOOR_OCCLUSION);
            }
        }
        (Some(lz), Some(ez)) => {
            if !lz.actor_path.eq_ignore_ascii_case(&ez.actor_path)
                && !lz.contains_point(emitter_pos)
                && !ez.contains_point(listener_pos)
            {
                max_occ = max_occ.max(DEFAULT_DIFFERENT_ROOM_OCCLUSION);
            }
        }
        (None, None) => {}
    }

    if max_occ.is_finite() {
        max_occ.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Extracts `WillowReplicatedAmbientSound` placements and `WwiseSoundVolume` zones from a single loaded
/// [`Package`] (for example `Glacial_Audio.upk` or a persistent `*_P.upk`) in deterministic export order,
/// strictly bounded by [`MAX_REPLICATED_AMBIENT_SOUNDS`] and [`MAX_SOUND_VOLUMES`].
pub fn extract_soundscape_from_package(pkg: &Package, level_name: &str) -> MapSoundscapeExtraction {
    let mut out = MapSoundscapeExtraction::default();
    let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);

    let mut child_brushes: DetMap<i32, i32> = DetMap::new();
    let mut replicated_candidates: Vec<i32> = Vec::new();
    let mut volume_candidates: Vec<i32> = Vec::new();

    for export in 1..=count {
        let Ok(entry) = pkg.object(export) else {
            continue;
        };
        if entry.class == 0 {
            continue;
        }
        let Ok(cls) = pkg.path_of(entry.class) else {
            continue;
        };
        let short = cls.rsplit('.').next().unwrap_or(cls.as_str());
        if entry.outer > 0 && short.eq_ignore_ascii_case("BrushComponent") {
            child_brushes.entry(entry.outer).or_insert(export);
        }
        if short.eq_ignore_ascii_case("WillowReplicatedAmbientSound") {
            replicated_candidates.push(export);
        } else if short.eq_ignore_ascii_case("WwiseSoundVolume") {
            volume_candidates.push(export);
        }
    }

    for export in replicated_candidates {
        if out.replicated_ambient_sounds.len() >= MAX_REPLICATED_AMBIENT_SOUNDS {
            break;
        }
        if let Some(item) = extract_replicated_ambient_export(pkg, level_name, export) {
            out.replicated_ambient_sounds.push(item);
        }
    }

    for export in volume_candidates {
        if out.sound_volumes.len() >= MAX_SOUND_VOLUMES {
            break;
        }
        let child_brush = child_brushes.get(&export).copied();
        if let Some(zone) = extract_sound_volume_export(pkg, level_name, export, child_brush) {
            out.sound_volumes.push(zone);
        }
    }

    out.replicated_ambient_sounds
        .sort_by(|a, b| a.level.cmp(&b.level).then_with(|| a.actor_path.cmp(&b.actor_path)));
    out.sound_volumes
        .sort_by(|a, b| a.level.cmp(&b.level).then_with(|| a.actor_path.cmp(&b.actor_path)));
    out
}

/// Extracts all `WillowReplicatedAmbientSound` placements and `WwiseSoundVolume` zones across every
/// loaded level in `scene` (including `*_Audio` streaming sublevels).
pub fn extract_soundscape_from_scene(defs: &DefStore, scene: &Scene) -> MapSoundscapeExtraction {
    extract_soundscape_from_scene_excluding(defs, scene, &[])
}

/// Like [`extract_soundscape_from_scene`], skipping any level whose name appears in `excluded_levels`
/// (matched ASCII case-insensitively).
pub fn extract_soundscape_from_scene_excluding(
    defs: &DefStore,
    scene: &Scene,
    excluded_levels: &[String],
) -> MapSoundscapeExtraction {
    let mut combined = MapSoundscapeExtraction::default();
    let packages = defs.packages();
    for level in &scene.levels {
        if excluded_levels
            .iter()
            .any(|ex| ex.eq_ignore_ascii_case(&level.name))
        {
            continue;
        }
        let pkg = packages.get(level.package);
        let local = extract_soundscape_from_package(pkg, &level.name);
        for item in local.replicated_ambient_sounds {
            if combined.replicated_ambient_sounds.len() >= MAX_REPLICATED_AMBIENT_SOUNDS {
                break;
            }
            combined.replicated_ambient_sounds.push(item);
        }
        for zone in local.sound_volumes {
            if combined.sound_volumes.len() >= MAX_SOUND_VOLUMES {
                break;
            }
            combined.sound_volumes.push(zone);
        }
    }
    combined
        .replicated_ambient_sounds
        .sort_by(|a, b| a.level.cmp(&b.level).then_with(|| a.actor_path.cmp(&b.actor_path)));
    combined
        .sound_volumes
        .sort_by(|a, b| a.level.cmp(&b.level).then_with(|| a.actor_path.cmp(&b.actor_path)));
    combined
}

/// Convenience wrapper returning only `WillowReplicatedAmbientSound` placements from `scene`.
pub fn extract_replicated_ambient_sounds(
    defs: &DefStore,
    scene: &Scene,
) -> Vec<ReplicatedAmbientSoundPlacement> {
    extract_soundscape_from_scene(defs, scene).replicated_ambient_sounds
}

/// Convenience wrapper returning only `WwiseSoundVolume` zones from `scene`.
pub fn extract_wwise_sound_volumes(defs: &DefStore, scene: &Scene) -> Vec<WwiseSoundVolumeZone> {
    extract_soundscape_from_scene(defs, scene).sound_volumes
}

struct ResolvedAkEventMeta {
    leaf: String,
    full_path: String,
    max_attenuation_radius: Option<f32>,
    min_duration_sec: Option<f32>,
    max_duration_sec: Option<f32>,
}

fn resolve_ak_event_meta(pkg: &Package, obj_ref: i32) -> Option<ResolvedAkEventMeta> {
    if obj_ref == 0 {
        return None;
    }
    let full_path = pkg.path_of(obj_ref).ok()?;
    let leaf = full_path.rsplit('.').next().unwrap_or(&full_path).to_string();
    if leaf.is_empty() || leaf.eq_ignore_ascii_case("None") {
        return None;
    }
    let mut max_attenuation_radius = None;
    let mut min_duration_sec = None;
    let mut max_duration_sec = None;
    if obj_ref > 0
        && let Ok(tagged) = props::read_tagged(
            pkg,
            obj_ref,
            PropertyPrefix::Ordinary.bytes(),
            &NoArrayTypes,
        )
    {
        max_attenuation_radius = ["MaxAttenuationRadius", "AttenuationRadius", "Radius"]
            .into_iter()
            .find_map(|p| prop_float(&tagged.entries, p))
            .filter(|&v| v.is_finite() && v > 0.0 && v <= MAX_RADIUS_UU);
        min_duration_sec = prop_float(&tagged.entries, "MinDuration")
            .filter(|&v| v.is_finite() && v > 0.0 && v <= 3_600.0);
        max_duration_sec = prop_float(&tagged.entries, "MaxDuration")
            .filter(|&v| v.is_finite() && v > 0.0 && v <= 3_600.0);
    }
    Some(ResolvedAkEventMeta {
        leaf,
        full_path,
        max_attenuation_radius,
        min_duration_sec,
        max_duration_sec,
    })
}

fn extract_replicated_ambient_export(
    pkg: &Package,
    level_name: &str,
    export: i32,
) -> Option<ReplicatedAmbientSoundPlacement> {
    let actor_path = pkg.path_of(export).ok()?;
    if !actor_path.starts_with(LEVEL_PREFIX) || is_default_object_path(&actor_path) {
        return None;
    }
    let entries = read_actor_tags(pkg, export, &NoArrayTypes)?;
    let location = prop_vec3(&entries, "Location").unwrap_or([0.0; 3]);
    if !valid_coords(location) {
        return None;
    }
    let play_ref = ["AkEvent", "PlayEvent", "AmbientEvent", "SoundEvent"]
        .into_iter()
        .find_map(|p| prop_object(&entries, p));
    let play_meta = play_ref.and_then(|r| resolve_ak_event_meta(pkg, r));
    let stop_event = ["StopAkEvent", "StopEvent"]
        .into_iter()
        .find_map(|p| prop_object(&entries, p))
        .and_then(|r| resolve_ak_event_meta(pkg, r))
        .map(|m| m.leaf);

    let actor_radius = ["MaxAttenuationRadius", "AttenuationRadius", "Radius"]
        .into_iter()
        .find_map(|p| prop_float(&entries, p))
        .filter(|&v| v.is_finite() && v > 0.0 && v <= MAX_RADIUS_UU);

    let enabled = prop_bool(&entries, "bEnabled").unwrap_or(true);
    let name = actor_path
        .rsplit('.')
        .next()
        .unwrap_or(&actor_path)
        .to_string();

    Some(ReplicatedAmbientSoundPlacement {
        level: level_name.to_string(),
        actor_path,
        name,
        location,
        play_event: play_meta.as_ref().map(|m| m.leaf.clone()),
        play_event_path: play_meta.as_ref().map(|m| m.full_path.clone()),
        stop_event,
        enabled,
        max_attenuation_radius: actor_radius.or_else(|| play_meta.as_ref().and_then(|m| m.max_attenuation_radius)),
        min_duration_sec: play_meta.as_ref().and_then(|m| m.min_duration_sec),
        max_duration_sec: play_meta.as_ref().and_then(|m| m.max_duration_sec),
    })
}

fn extract_sound_volume_export(
    pkg: &Package,
    level_name: &str,
    export: i32,
    child_brush_export: Option<i32>,
) -> Option<WwiseSoundVolumeZone> {
    let actor_path = pkg.path_of(export).ok()?;
    if !actor_path.starts_with(LEVEL_PREFIX) || is_default_object_path(&actor_path) {
        return None;
    }
    let typer: &dyn props::ArrayTyper = match sound_volume_typer() {
        Some(t) => t,
        None => &NoArrayTypes,
    };
    let entries = read_actor_tags(pkg, export, typer)?;
    let location = prop_vec3(&entries, "Location").unwrap_or([0.0; 3]);
    if !valid_coords(location) {
        return None;
    }
    let rotation = prop_rotator(&entries, "Rotation").unwrap_or_default();
    let draw_scale = prop_float(&entries, "DrawScale")
        .filter(|&v| v.is_finite() && v != 0.0)
        .unwrap_or(1.0);
    let draw_scale_3d = prop_vec3(&entries, "DrawScale3D")
        .filter(|s| s.iter().all(|&v| v.is_finite() && v != 0.0))
        .unwrap_or([1.0; 3]);
    let placement = Placement::new(location, rotation, draw_scale, draw_scale_3d);

    let play_ref = ["akPlayEvent", "AmbientSoundEvent", "PlayEvent", "AkEvent"]
        .into_iter()
        .find_map(|p| prop_object(&entries, p));
    let play_meta = play_ref.and_then(|r| resolve_ak_event_meta(pkg, r));

    let effect_sound_bank = prop_object(&entries, "EffectSoundBank")
        .and_then(|r| pkg.path_of(r).ok())
        .map(|p| p.rsplit('.').next().unwrap_or(&p).to_string())
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"));

    let mut reverb_effect = extract_first_environmental_effect(pkg, &entries);
    if reverb_effect.is_none() {
        reverb_effect = effect_sound_bank.clone();
    }

    let suppressed_environments = extract_suppressed_environments(pkg, &entries);
    let occluded_volumes = extract_occluded_volumes(pkg, &entries);
    let auto_play = prop_bool(&entries, "bAutoPlay").unwrap_or(true);

    let brush_comp_exp = prop_object(&entries, "BrushComponent")
        .filter(|&r| r > 0)
        .or(child_brush_export);
    let (convex_hulls, bounds_min, bounds_max) = brush_comp_exp
        .map(|comp| extract_volume_brush_hulls(pkg, comp, &placement, u32::try_from(export).unwrap_or(0)))
        .unwrap_or_else(|| (Vec::new(), None, None));

    let midpoint_uu = prop_vec3(&entries, "Midpoint")
        .filter(|&p| valid_coords(p))
        .or_else(|| {
            match (bounds_min, bounds_max) {
                (Some(lo), Some(hi)) => {
                    let m = [
                        (0.5 * (lo[0] + hi[0])) as f32,
                        (0.5 * (lo[1] + hi[1])) as f32,
                        (0.5 * (lo[2] + hi[2])) as f32,
                    ];
                    m.iter().all(|c| c.is_finite()).then_some(m)
                }
                _ => None,
            }
        })
        .unwrap_or(location);

    let brush_half_diag = match (bounds_min, bounds_max) {
        (Some(lo), Some(hi)) => {
            let dx = hi[0] - lo[0];
            let dy = hi[1] - lo[1];
            let dz = hi[2] - lo[2];
            let d = 0.5 * sqrt_f64(dx * dx + dy * dy + dz * dz);
            (d.is_finite() && d > 0.0 && d <= f64::from(MAX_RADIUS_UU)).then_some(d as f32)
        }
        _ => None,
    };

    let radius_uu = prop_float(&entries, "FarthestVertexDistance")
        .filter(|&v| v.is_finite() && v > 0.0 && v <= MAX_RADIUS_UU)
        .or(brush_half_diag)
        .or_else(|| play_meta.as_ref().and_then(|m| m.max_attenuation_radius))?;

    let name = actor_path
        .rsplit('.')
        .next()
        .unwrap_or(&actor_path)
        .to_string();

    Some(WwiseSoundVolumeZone {
        level: level_name.to_string(),
        actor_path,
        name,
        location,
        midpoint_uu,
        radius_uu,
        bounds_min,
        bounds_max,
        convex_hulls,
        ambient_sound_event: play_meta.as_ref().map(|m| m.leaf.clone()),
        ambient_sound_event_path: play_meta.as_ref().map(|m| m.full_path.clone()),
        reverb_effect,
        effect_sound_bank,
        auto_play,
        occluded_volumes,
        suppressed_environments,
    })
}

fn extract_volume_brush_hulls(
    pkg: &Package,
    brush_comp_export: i32,
    placement: &Placement,
    source_tag: u32,
) -> (Vec<Brush>, Option<[f64; 3]>, Option<[f64; 3]>) {
    let Some(affine) = placement.affine() else {
        return (Vec::new(), None, None);
    };
    let Some(typer) = collision_typer() else {
        return (Vec::new(), None, None);
    };
    let Ok(tagged) = props::read_tagged(
        pkg,
        brush_comp_export,
        PropertyPrefix::Component.bytes(),
        typer,
    ) else {
        return (Vec::new(), None, None);
    };
    let Some(agg_entry) = tagged
        .entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("BrushAggGeom") || e.name.eq_ignore_ascii_case("AggGeom"))
    else {
        return (Vec::new(), None, None);
    };
    let Ok((hulls, _, _)) = decode_aggregate_all_shapes(&agg_entry.value) else {
        return (Vec::new(), None, None);
    };
    let mut world_brushes = Vec::new();
    if world_brushes.try_reserve_exact(hulls.len().min(MAX_VOLUME_HULLS)).is_err() {
        return (Vec::new(), None, None);
    }
    let mut min_pt = [f64::INFINITY; 3];
    let mut max_pt = [f64::NEG_INFINITY; 3];
    for hull in hulls.into_iter().take(MAX_VOLUME_HULLS) {
        let Ok(local_brush) = Brush::from_hull(&hull.vertices, &hull.triangles, source_tag) else {
            continue;
        };
        let Some(world_brush) = transform_brush(&local_brush, &affine) else {
            continue;
        };
        if world_brush.planes.len() > MAX_HULL_PLANES {
            continue;
        }
        for axis in 0..3 {
            min_pt[axis] = min_pt[axis].min(world_brush.lo[axis]);
            max_pt[axis] = max_pt[axis].max(world_brush.hi[axis]);
        }
        world_brushes.push(world_brush);
    }
    if world_brushes.is_empty()
        || !min_pt.iter().all(|v| v.is_finite())
        || !max_pt.iter().all(|v| v.is_finite())
    {
        return (Vec::new(), None, None);
    }
    (world_brushes, Some(min_pt), Some(max_pt))
}

fn extract_first_environmental_effect(pkg: &Package, entries: &[PropEntry]) -> Option<String> {
    let entry = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("EnvironmentalEffects"))?;
    let PropValue::Array(items) = &entry.value else {
        return None;
    };
    for item in items {
        let PropValue::Struct { fields, .. } = item else {
            continue;
        };
        if let Some(effect_ref) = prop_object(fields, "Effect")
            && let Ok(path) = pkg.path_of(effect_ref)
        {
            let leaf = path.rsplit('.').next().unwrap_or(&path);
            if !leaf.is_empty() && !leaf.eq_ignore_ascii_case("None") {
                return Some(leaf.to_string());
            }
        }
    }
    None
}

fn extract_suppressed_environments(pkg: &Package, entries: &[PropEntry]) -> Vec<String> {
    let Some(entry) = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("SuppressedEnvironments"))
    else {
        return Vec::new();
    };
    let PropValue::Array(items) = &entry.value else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        if let PropValue::Object(r) = item
            && *r != 0
            && let Ok(path) = pkg.path_of(*r)
            && !path.is_empty()
            && !path.eq_ignore_ascii_case("None")
        {
            out.push(path);
        }
    }
    out
}

fn extract_occluded_volumes(pkg: &Package, entries: &[PropEntry]) -> Vec<SoundVolumeOcclusion> {
    let Some(entry) = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("OccludedVolumes"))
    else {
        return Vec::new();
    };
    let PropValue::Array(items) = &entry.value else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let PropValue::Struct { fields, .. } = item else {
            continue;
        };
        let sound_volume_path = prop_object(fields, "SoundVolume")
            .and_then(|r| pkg.path_of(r).ok())
            .filter(|p| !p.is_empty() && !p.eq_ignore_ascii_case("None"));
        let max_occlusion = prop_float(fields, "MaxOcclusion")
            .filter(|v| v.is_finite())
            .unwrap_or(0.5)
            .clamp(0.0, 1.0);
        let fade_distance = prop_float(fields, "FadeDistance")
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0);
        let fade_in = prop_bool(fields, "bFadeIn").unwrap_or(false);
        let external_fade = prop_bool(fields, "bExternalFade").unwrap_or(false);
        out.push(SoundVolumeOcclusion {
            sound_volume_path,
            max_occlusion,
            fade_distance,
            fade_in,
            external_fade,
        });
    }
    out
}

fn read_actor_tags(
    pkg: &Package,
    export: i32,
    typer: &dyn props::ArrayTyper,
) -> Option<Vec<PropEntry>> {
    for prefix in [PropertyPrefix::PlacedActor, PropertyPrefix::Ordinary] {
        if let Ok(stream) = props::read_tagged(pkg, export, prefix.bytes(), typer) {
            return Some(stream.entries);
        }
    }
    None
}

fn is_default_object_path(path: &str) -> bool {
    path.rsplit('.')
        .next()
        .is_some_and(|leaf| leaf.starts_with("Default__"))
}

fn valid_coords(v: [f32; 3]) -> bool {
    v.iter().all(|c| c.is_finite() && c.abs() <= MAX_COORD_UU)
}

fn prop_float(entries: &[PropEntry], name: &str) -> Option<f32> {
    match entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
    {
        Some(PropValue::Float(v)) if v.is_finite() => Some(*v),
        _ => None,
    }
}

fn prop_bool(entries: &[PropEntry], name: &str) -> Option<bool> {
    match entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
    {
        Some(PropValue::Bool(v)) => Some(*v),
        _ => None,
    }
}

fn prop_object(entries: &[PropEntry], name: &str) -> Option<i32> {
    match entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
    {
        Some(PropValue::Object(r)) if *r != 0 => Some(*r),
        _ => None,
    }
}

fn prop_vec3(entries: &[PropEntry], name: &str) -> Option<[f32; 3]> {
    let PropValue::Struct { fields, .. } = &entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(name))?
        .value
    else {
        return None;
    };
    let axis = |k: &str| prop_float(fields, k);
    Some([axis("X")?, axis("Y")?, axis("Z")?])
}

fn prop_rotator(entries: &[PropEntry], name: &str) -> Option<Rotator> {
    let PropValue::Struct { fields, .. } = &entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(name))?
        .value
    else {
        return None;
    };
    let axis = |k: &str| match fields
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(k))
        .map(|e| &e.value)
    {
        Some(PropValue::Int(v)) => Some(*v),
        _ => None,
    };
    Some(Rotator::new(axis("Pitch")?, axis("Yaw")?, axis("Roll")?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ow_package::testkit::{Export, PackageBuilder};

    fn vector_bytes(b: &mut PackageBuilder, x: f32, y: f32, z: f32) -> Vec<u8> {
        let mut out = Vec::with_capacity(12);
        out.extend_from_slice(&x.to_le_bytes());
        out.extend_from_slice(&y.to_le_bytes());
        out.extend_from_slice(&z.to_le_bytes());
        let _ = b;
        out
    }

    #[test]
    fn extracts_synthetic_replicated_ambient_and_sound_volumes() {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let pkg_ak = b.add_import("Core", "Package", 0, "AkAudio");
        let pkg_willow = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_ak_event = b.add_import("Core", "Class", pkg_engine, "AkEvent");
        let cls_rep = b.add_import("Core", "Class", pkg_willow, "WillowReplicatedAmbientSound");
        let cls_vol = b.add_import("Core", "Class", pkg_ak, "WwiseSoundVolume");
        let cls_bank = b.add_import("Core", "Class", pkg_engine, "AkBank");

        let world_exp = b.add_export(cls_world, "TheWorld", vec![0u8; 4]);
        let mut level_e = Export::new(cls_level, "PersistentLevel", vec![0u8; 4]);
        level_e.outer = world_exp;
        let level_exp = b.add_export_with(level_e);

        // AkEvent with MaxAttenuationRadius = 125_000
        let mut ev_body = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        ev_body.extend(b.float_tag("MaxAttenuationRadius", 125_000.0));
        ev_body.extend(b.float_tag("MinDuration", 1.25));
        ev_body.extend(b.float_tag("MaxDuration", 8.5));
        ev_body.extend(b.none());
        let ev_blizz = b.add_export(cls_ak_event, "Ak_Play_Synth_Blizzard_Start", ev_body);

        let mut ev_vol_ext_body = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        ev_vol_ext_body.extend(b.float_tag("MaxAttenuationRadius", 250.0));
        ev_vol_ext_body.extend(b.none());
        let ev_vol_ext = b.add_export(cls_ak_event, "Ak_Play_Synth_Wind_Loop", ev_vol_ext_body);

        let mut ev_vol_int_body = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        ev_vol_int_body.extend(b.float_tag("MaxAttenuationRadius", 250.0));
        ev_vol_int_body.extend(b.none());
        let ev_vol_int = b.add_export(cls_ak_event, "Ak_Play_Synth_Interior_Igloo", ev_vol_int_body);

        let bank_int = b.add_export(cls_bank, "AkBank_Interior_Cave", vec![0u8; 4]);

        // WillowReplicatedAmbientSound
        let mut rep_body = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        rep_body.extend(b.object_tag("AkEvent", ev_blizz));
        rep_body.extend(b.bool_tag("bEnabled", true));
        let loc_v = vector_bytes(&mut b, 1000.0, 2000.0, 300.0);
        rep_body.extend(b.struct_tag("Location", "Vector", &loc_v));
        rep_body.extend(b.none());
        let mut rep_e = Export::new(cls_rep, "WillowReplicatedAmbientSound_0", rep_body);
        rep_e.outer = level_exp;
        b.add_export_with(rep_e);

        // Exterior WwiseSoundVolume
        let mut v0_body = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        v0_body.extend(b.object_tag("akPlayEvent", ev_vol_ext));
        let v0_mid = vector_bytes(&mut b, 0.0, 0.0, 0.0);
        v0_body.extend(b.struct_tag("Midpoint", "Vector", &v0_mid));
        v0_body.extend(b.float_tag("FarthestVertexDistance", 10_000.0));
        let v0_loc = vector_bytes(&mut b, 0.0, 0.0, 0.0);
        v0_body.extend(b.struct_tag("Location", "Vector", &v0_loc));
        v0_body.extend(b.none());
        let mut v0_e = Export::new(cls_vol, "WwiseSoundVolume_0", v0_body);
        v0_e.outer = level_exp;
        let v0_exp = b.add_export_with(v0_e);

        // Interior WwiseSoundVolume suppressing v0
        let mut v1_body = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        v1_body.extend(b.object_tag("akPlayEvent", ev_vol_int));
        v1_body.extend(b.bool_tag("bAutoPlay", false));
        let v1_mid = vector_bytes(&mut b, 500.0, 500.0, 100.0);
        v1_body.extend(b.struct_tag("Midpoint", "Vector", &v1_mid));
        v1_body.extend(b.float_tag("FarthestVertexDistance", 400.0));
        v1_body.extend(b.array_tag("SuppressedEnvironments", 1, &v0_exp.to_le_bytes()));
        v1_body.extend(b.object_tag("EffectSoundBank", bank_int));
        let v1_loc = vector_bytes(&mut b, 500.0, 500.0, 100.0);
        v1_body.extend(b.struct_tag("Location", "Vector", &v1_loc));
        v1_body.extend(b.none());
        let mut v1_e = Export::new(cls_vol, "WwiseSoundVolume_1", v1_body);
        v1_e.outer = level_exp;
        b.add_export_with(v1_e);

        let raw = b.build();
        let pkg = Package::from_bytes(
            std::path::PathBuf::from("Synth_Audio.upk"),
            "Synth_Audio".into(),
            &raw,
        )
        .expect("parse synthetic package");
        let extracted = extract_soundscape_from_package(&pkg, "Synth_Audio");

        assert_eq!(extracted.replicated_ambient_sounds.len(), 1);
        let rep = &extracted.replicated_ambient_sounds[0];
        assert_eq!(rep.play_event.as_deref(), Some("Ak_Play_Synth_Blizzard_Start"));
        assert!(rep.enabled);
        assert_eq!(rep.max_attenuation_radius, Some(125_000.0));
        assert_eq!(rep.location, [1000.0, 2000.0, 300.0]);

        assert_eq!(extracted.sound_volumes.len(), 2);
        let ext = &extracted.sound_volumes[0];
        let interior = &extracted.sound_volumes[1];
        assert_eq!(ext.ambient_sound_event.as_deref(), Some("Ak_Play_Synth_Wind_Loop"));
        assert!(ext.auto_play);
        assert!(!ext.is_interior_zone());
        assert!(ext.contains_point([100.0, 0.0, 0.0]));

        assert_eq!(interior.ambient_sound_event.as_deref(), Some("Ak_Play_Synth_Interior_Igloo"));
        assert!(!interior.auto_play);
        assert!(interior.is_interior_zone());
        assert_eq!(interior.reverb_effect.as_deref(), Some("AkBank_Interior_Cave"));
        assert!(interior.suppresses_volume(&ext.actor_path));
        assert!(interior.contains_point([550.0, 500.0, 100.0]));
        assert!(!interior.contains_point([2000.0, 500.0, 100.0]));
    }

    #[test]
    fn contains_point_handles_large_f64_aabb_and_enforces_max_hull_planes() {
        use crate::movement::collide::Plane;

        // Near MAX_COORD_UU, f64 AABB preserves exact bounds without f32 ULP rounding rejection.
        let large_zone = WwiseSoundVolumeZone {
            level: "Synth_Audio".into(),
            actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_Large".into(),
            name: "WwiseSoundVolume_Large".into(),
            location: [1_000_000.0, 0.0, 0.0],
            midpoint_uu: [1_000_000.0, 0.0, 0.0],
            radius_uu: 50.0,
            bounds_min: Some([1_000_000.01, -10.0, -10.0]),
            bounds_max: Some([1_000_000.99, 10.0, 10.0]),
            convex_hulls: Vec::new(),
            ambient_sound_event: None,
            ambient_sound_event_path: None,
            reverb_effect: None,
            effect_sound_bank: None,
            auto_play: true,
            occluded_volumes: Vec::new(),
            suppressed_environments: Vec::new(),
        };
        assert!(large_zone.contains_point([1_000_000.015, 0.0, 0.0]));
        assert!(!large_zone.contains_point([999_999.0, 0.0, 0.0]));

        // Oversized hull exceeding MAX_HULL_PLANES is safely ignored.
        let oversized_planes = vec![
            Plane { n: [1.0, 0.0, 0.0], d: 100.0 };
            MAX_HULL_PLANES + 1
        ];
        let capped_zone = WwiseSoundVolumeZone {
            bounds_min: Some([-100.0, -100.0, -100.0]),
            bounds_max: Some([100.0, 100.0, 100.0]),
            convex_hulls: vec![Brush {
                planes: oversized_planes,
                lo: [-100.0, -100.0, -100.0],
                hi: [100.0, 100.0, 100.0],
                source: 1,
            }],
            ..large_zone
        };
        assert!(!capped_zone.contains_point([0.0, 0.0, 0.0]));
    }

    #[test]
    fn compute_sound_volume_occlusion_handles_indoor_outdoor_rooms_and_explicit_occlusion() {
        let exterior = WwiseSoundVolumeZone {
            level: "Synth_Audio".into(),
            actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_Exterior".into(),
            name: "WwiseSoundVolume_Exterior".into(),
            location: [0.0, 0.0, 0.0],
            midpoint_uu: [0.0, 0.0, 0.0],
            radius_uu: 5_000.0,
            bounds_min: None,
            bounds_max: None,
            convex_hulls: Vec::new(),
            ambient_sound_event: Some("Ak_Play_Synth_Wind_Loop".into()),
            ambient_sound_event_path: None,
            reverb_effect: None,
            effect_sound_bank: None,
            auto_play: true,
            occluded_volumes: Vec::new(),
            suppressed_environments: Vec::new(),
        };
        let room_a = WwiseSoundVolumeZone {
            level: "Synth_Audio".into(),
            actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_RoomA".into(),
            name: "WwiseSoundVolume_RoomA".into(),
            location: [500.0, 0.0, 0.0],
            midpoint_uu: [500.0, 0.0, 0.0],
            radius_uu: 200.0,
            bounds_min: None,
            bounds_max: None,
            convex_hulls: Vec::new(),
            ambient_sound_event: Some("Ak_Play_Synth_Interior_RoomA".into()),
            ambient_sound_event_path: None,
            reverb_effect: Some("Reverb_Small_Room".into()),
            effect_sound_bank: None,
            auto_play: true,
            occluded_volumes: vec![SoundVolumeOcclusion {
                sound_volume_path: Some(exterior.actor_path.clone()),
                max_occlusion: 0.85,
                fade_distance: 100.0,
                fade_in: true,
                external_fade: false,
            }],
            suppressed_environments: Vec::new(),
        };
        let room_b = WwiseSoundVolumeZone {
            level: "Synth_Audio".into(),
            actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_RoomB".into(),
            name: "WwiseSoundVolume_RoomB".into(),
            location: [-500.0, 0.0, 0.0],
            midpoint_uu: [-500.0, 0.0, 0.0],
            radius_uu: 200.0,
            bounds_min: None,
            bounds_max: None,
            convex_hulls: Vec::new(),
            ambient_sound_event: Some("Ak_Play_Synth_Interior_RoomB".into()),
            ambient_sound_event_path: None,
            reverb_effect: Some("Reverb_Small_Room".into()),
            effect_sound_bank: None,
            auto_play: true,
            occluded_volumes: Vec::new(),
            suppressed_environments: Vec::new(),
        };
        let zones = vec![exterior, room_a, room_b];

        // Both outdoors -> 0.0
        assert_eq!(compute_sound_volume_occlusion(&zones, [0.0, 1000.0, 0.0], [100.0, 1200.0, 0.0]), 0.0);
        // Both inside Room A -> 0.0
        assert_eq!(compute_sound_volume_occlusion(&zones, [500.0, 0.0, 0.0], [550.0, 20.0, 0.0]), 0.0);
        // Listener in Room A, emitter outdoors (in exterior volume) -> explicit 0.85 wins over 0.72
        assert!((compute_sound_volume_occlusion(&zones, [500.0, 0.0, 0.0], [0.0, 1000.0, 0.0]) - 0.85).abs() < 1e-6);
        // Listener outdoors, emitter in Room B (no explicit occlusion) -> default indoor/outdoor 0.72
        assert!(
            (compute_sound_volume_occlusion(&zones, [0.0, 1000.0, 0.0], [-500.0, 0.0, 0.0])
                - DEFAULT_INDOOR_OUTDOOR_OCCLUSION)
                .abs()
                < 1e-6
        );
        // Listener in Room A, emitter in Room B -> different room 0.65 (plus Room A explicitly occludes exterior containing Room B -> 0.85)
        assert!(compute_sound_volume_occlusion(&zones, [500.0, 0.0, 0.0], [-500.0, 0.0, 0.0]) >= DEFAULT_DIFFERENT_ROOM_OCCLUSION);
        // Non-finite coords -> 0.0
        assert_eq!(compute_sound_volume_occlusion(&zones, [f64::NAN, 0.0, 0.0], [0.0, 0.0, 0.0]), 0.0);
        assert_eq!(compute_sound_volume_occlusion(&zones, [0.0, 0.0, 0.0], [f64::INFINITY, 0.0, 0.0]), 0.0);
    }
}
