//! Owner: lane H9-LIGHTMAPS. The scene's baked lighting as its packages hold it: each placed static mesh
//! component's light map (a texture light map in an atlas, or one sample per vertex) and the dominant light's shadow
//! map, the lighting textures they name, and the light-map UV set of each mesh.
//!
//! AI-assisted (Claude Code). Decision: `docs/decisions/2026-11/2026-11-16-65-*`.
//!
//! **Where the layout comes from.** No record, tool or C++ reader in this repository decodes light maps, and no
//! listing was read: the layout below was fitted to the installed packages and checked with structural oracles
//! (AGENTS.md rule 4), on every `StaticMeshComponent` of Sanctuary's ten level files (4,890 of them).
//! A component's tags end with `None` (read at the component prefix); its untagged tail is, in this order:
//! - a count of LODs; for each LOD:
//!   - an array of shadow map references (`ShadowMap2D` exports): a count, then 32-bit references;
//!   - an array of shadow vertex buffer references (`ShadowMap1D` exports), the same way;
//!   - a light map type word: 0 none, 1 per-vertex, 2 texture;
//!   - for type 1 or 2: an array of light GUIDs (a count, then 16 bytes each);
//!   - for type 2: three coefficient slots, each a texture reference (a `LightMapTexture2D` export or 0) and a scale
//!     of three floats; then the atlas UV scale (two floats) and UV bias (two floats);
//!   - for type 1: a reference to the component itself, then a bulk array of samples (a flags word, a count, a byte
//!     size, the absolute file offset of the data, then the data: 8 bytes, two `FColor`s, per vertex), three scales
//!     of three floats, and a second bulk array (empty on Sanctuary);
//!   - a byte: 1 when per-vertex override colours follow (a stride word of 4, a count, a bulk element size of 4, the
//!     count again, then 4 bytes per vertex), else 0.
//!
//! The oracles: every one of the 4,890 tails is consumed exactly to its export's end; every bulk array's offset word
//! equals the data's own position in the file; every type-2 slot names a `LightMapTexture2D` (slots 0 and 1) or
//! nothing (slot 2); the light map counts match the census of decision 2026-11-16-58 (136 `LightMapTexture2D`
//! exports). [`parse_lods`] refuses anything else. What the fields mean beyond their shape is read from the data:
//! slot 0's textures are named `EnvironmentLightmap*` and carry scale (1, 1, 1), slot 1's `DominantBouncemap*` with a
//! per-component scale; every `ShadowMap2D` of Sanctuary carries the dominant directional light's `LightGuid`.
//! How the game combines them is **UNVERIFIED** (the renderer's decode is a labelled fit: `crate::render`).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use ow_core::{DetMap, DetSet, OrderedMap};
use ow_defs::DefStore;
use ow_object::prefix::PropertyPrefix;
use ow_package::PackageId;
use ow_package::package::Package;
use ow_package::props::{
    self, ArrayScope, ArrayTyper, ElementType, NoArrayTypes, PropEntry, PropValue,
};
use ow_package::store::PackageStore;

use crate::scene::{ExportKey, Holder, Scene};

/// Minimum unique work items before [`SceneLighting`] spawns scoped worker threads
/// (keeps small synthetic tests zero-overhead sequential; host heuristic, UNVERIFIED).
pub const PARALLEL_DECODE_THRESHOLD: usize = 4;

/// Maximum scoped worker threads spawned for parallel lightmap/shadowmap reads and texture decoding
/// (`min(work.len(), available_parallelism.min(MAX_DECODE_WORKERS))`; host heuristic, UNVERIFIED).
pub const MAX_DECODE_WORKERS: usize = 8;

/// Bounded worker count for `work_len` independent tasks: `1` below `threshold`, else
/// `min(work_len, available_parallelism.min(MAX_DECODE_WORKERS))`.
fn worker_count(work_len: usize, threshold: usize) -> usize {
    if work_len < threshold || work_len <= 1 {
        return 1;
    }
    let cpus = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(1);
    cpus.clamp(1, MAX_DECODE_WORKERS).min(work_len)
}

/// Maps `f` over `items` with per-worker state `S`, sequentially below `threshold` or across up to
/// [`MAX_DECODE_WORKERS`] `std::thread::scope` threads with dynamic work-stealing above it,
/// reassembling results in exact input index order.
fn parallel_map_with_state<T, S, R, Init, F>(
    items: &[T],
    threshold: usize,
    init_state: Init,
    f: F,
) -> Vec<R>
where
    T: Sync,
    R: Send,
    Init: Fn() -> S + Sync,
    F: Fn(&mut S, &T) -> R + Sync,
{
    let workers = worker_count(items.len(), threshold);
    if workers <= 1 {
        let mut state = init_state();
        return items.iter().map(|item| f(&mut state, item)).collect();
    }
    let next = AtomicUsize::new(0);
    let init_ref = &init_state;
    let f_ref = &f;
    let next_ref = &next;
    let per_worker: Vec<Vec<(usize, R)>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(move || {
                    let mut state = init_ref();
                    let mut local = Vec::new();
                    loop {
                        let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                        if idx >= items.len() {
                            break;
                        }
                        local.push((idx, f_ref(&mut state, &items[idx])));
                    }
                    local
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().ok())
            .collect()
    });
    let mut slots: Vec<Option<R>> = (0..items.len()).map(|_| None).collect();
    for batch in per_worker {
        for (idx, value) in batch {
            if let Some(slot) = slots.get_mut(idx) {
                *slot = Some(value);
            }
        }
    }
    let mut fallback_state = None;
    slots
        .into_iter()
        .enumerate()
        .map(|(idx, slot)| match slot {
            Some(value) => value,
            None => {
                let state = fallback_state.get_or_insert_with(&init_state);
                f(state, &items[idx])
            }
        })
        .collect()
}

/// Stateless variant of [`parallel_map_with_state`], returning results in exact input order.
fn parallel_map_with_threshold<T, R, F>(items: &[T], threshold: usize, f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> R + Sync,
{
    parallel_map_with_state(items, threshold, || (), |_, item| f(item))
}

/// Zero-allocation [`ArrayTyper`] that decodes top-level `StaticMeshComponent.IrrelevantLights` (`array<Guid>`).
struct IrrelevantLightsTyper;

impl ArrayTyper for IrrelevantLightsTyper {
    fn element(&self, scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        if scope.path.is_empty() && property == "IrrelevantLights" {
            Some(ElementType::Struct("Guid".to_string()))
        } else {
            None
        }
    }
}

/// The coefficient slots serialized in a texture light map (`0` = environment bounce, `1` = dominant directional
/// bounce; slot `2` is unused on `460/460` sampled BL2 `StaticMeshComponent`s).
pub const COEFFICIENTS: usize = 3;
/// Number of active BL2 directional lightmap texture channels (`LightMapTextures[0..2]`).
pub const ACTIVE_LIGHTMAP_CHANNELS: usize = 2;
/// Bytes of one per-vertex light map sample: two `FColor`s (B, G, R, A each).
pub const SAMPLE_BYTES: usize = 8;
/// The key prefix of a lighting texture in a renderer's texture source: `lightmap:<file>.<path>` (light map atlases
/// are top-level objects of each level file, so their bare paths repeat across levels).
pub const KEY_PREFIX: &str = "lightmap:";
/// Default UE3 `LightmassSettings.ShadowExponent` (`P_z`, `basepass_fog_sky_spec.md` §1.5).
pub const DEFAULT_SHADOW_EXPONENT: f32 = 2.0;
/// Default UE3 `LightmassDirectionalLightSettings.LightSourceAngle` in degrees (`UNVERIFIED` fallback when omitted).
pub const DEFAULT_LIGHT_SOURCE_ANGLE: f32 = 1.0;
/// Lower clamp on BL2's SDF shadow `PenumbraSize` (`basepass_fog_sky_spec.md` §1.5).
pub const MIN_PENUMBRA_SIZE: f32 = 0.001;
/// Upper clamp on BL2's SDF shadow `PenumbraSize` (`basepass_fog_sky_spec.md` §1.5).
pub const MAX_PENUMBRA_SIZE: f32 = 1.0;

/// Signed-Distance-Field `ShadowMap2D` decode parameters (`FSignedDistanceFieldShadowTexturePolicy`;
/// `basepass_fog_sky_spec.md` §1.5).
///
/// GPU decode: `vis = pow(saturate((d + p_x) * p_y), shadow_exponent)`.
/// `penumbra_size` (`clamp(LightSourceAngle / 3.0, 0.001, 1.0)` for directional lights,
/// `clamp(LightSourceRadius * 0.01, 0.001, 1.0)` for point lights) and `shadow_exponent` (`P_z`)
/// are proved against BL2's executable light builder; the per-mesh `TransitionScale` mapping into
/// `(p_x, p_y)` remains `UNVERIFIED`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SdfShadowParameters {
    /// `LightmassSettings.LightSourceAngle` in degrees (directional lights; `0.0` for point lights).
    pub light_source_angle: f32,
    /// `PenumbraSize` clamped to `[0.001, 1.0]`.
    pub penumbra_size: f32,
    /// `LightmassSettings.ShadowExponent` (`P_z`, default `2.0`).
    pub shadow_exponent: f32,
    /// Distance-field remap bias `P_x = -0.5 + 0.5 / p_y` (`UNVERIFIED` per-mesh `TransitionScale`).
    pub p_x: f32,
    /// Distance-field remap scale `P_y = 1.0 / penumbra_size` (`UNVERIFIED` per-mesh `TransitionScale`).
    pub p_y: f32,
}

impl SdfShadowParameters {
    /// Constructs directional-light SDF parameters from `LightmassSettings.LightSourceAngle` (degrees)
    /// and `LightmassSettings.ShadowExponent` (`basepass_fog_sky_spec.md` §1.5).
    pub fn from_directional_light(light_source_angle: f32, shadow_exponent: f32) -> Self {
        let angle = if light_source_angle.is_finite() && light_source_angle >= 0.0 {
            light_source_angle
        } else {
            DEFAULT_LIGHT_SOURCE_ANGLE
        };
        let exponent = if shadow_exponent.is_finite() && shadow_exponent > 0.0 {
            shadow_exponent
        } else {
            DEFAULT_SHADOW_EXPONENT
        };
        let penumbra_size = (angle / 3.0).clamp(MIN_PENUMBRA_SIZE, MAX_PENUMBRA_SIZE);
        let p_y = 1.0 / penumbra_size;
        let p_x = -0.5 + 0.5 / p_y;
        Self {
            light_source_angle: angle,
            penumbra_size,
            shadow_exponent: exponent,
            p_x,
            p_y,
        }
    }

    /// Constructs point-light SDF parameters from `LightmassSettings.LightSourceRadius`
    /// and `LightmassSettings.ShadowExponent` (`basepass_fog_sky_spec.md` §1.5).
    pub fn from_point_light(light_source_radius: f32, shadow_exponent: f32) -> Self {
        let radius = if light_source_radius.is_finite() && light_source_radius >= 0.0 {
            light_source_radius
        } else {
            0.0
        };
        let exponent = if shadow_exponent.is_finite() && shadow_exponent > 0.0 {
            shadow_exponent
        } else {
            DEFAULT_SHADOW_EXPONENT
        };
        let penumbra_size = (radius * 0.01).clamp(MIN_PENUMBRA_SIZE, MAX_PENUMBRA_SIZE);
        let p_y = 1.0 / penumbra_size;
        let p_x = -0.5 + 0.5 / p_y;
        Self {
            light_source_angle: 0.0,
            penumbra_size,
            shadow_exponent: exponent,
            p_x,
            p_y,
        }
    }

    /// Evaluates `pow(saturate((distance + p_x) * p_y), shadow_exponent)` for one SDF texel sample `d`.
    pub fn evaluate(&self, distance: f32) -> f32 {
        if !distance.is_finite() {
            return 1.0;
        }
        let remapped = ((distance + self.p_x) * self.p_y).clamp(0.0, 1.0);
        ow_core::num::pow_f32(remapped, self.shadow_exponent)
    }

    /// Returns `true` when every parameter is finite and within valid SDF domain bounds
    /// (`light_source_angle >= 0.0`, `penumbra_size` in `[MIN_PENUMBRA_SIZE, MAX_PENUMBRA_SIZE]`,
    /// `shadow_exponent > 0.0`, `p_y > 0.0`).
    pub fn is_finite(&self) -> bool {
        self.light_source_angle.is_finite()
            && self.light_source_angle >= 0.0
            && self.penumbra_size.is_finite()
            && (MIN_PENUMBRA_SIZE..=MAX_PENUMBRA_SIZE).contains(&self.penumbra_size)
            && self.shadow_exponent.is_finite()
            && self.shadow_exponent > 0.0
            && self.p_x.is_finite()
            && self.p_y.is_finite()
            && self.p_y > 0.0
    }

    /// Returns `*self` bit-identically when [`Self::is_finite`] is true; otherwise rebuilds a safe
    /// directional-light parameter set via [`Self::from_directional_light`] (`UNVERIFIED` host guard).
    pub fn sanitized(&self) -> Self {
        if self.is_finite() {
            *self
        } else {
            Self::from_directional_light(self.light_source_angle, self.shadow_exponent)
        }
    }

    /// Finite-guarded SDF visibility evaluation that sanitizes both `self` and `distance` and
    /// guarantees a finite result inside `[0.0, 1.0]` (`UNVERIFIED` host guard).
    pub fn evaluate_sanitized(&self, distance: f32) -> f32 {
        if !distance.is_finite() {
            return 1.0;
        }
        let safe = self.sanitized();
        let vis = safe.evaluate(distance);
        if vis.is_finite() {
            vis.clamp(0.0, 1.0)
        } else {
            1.0
        }
    }
}

impl Default for SdfShadowParameters {
    fn default() -> Self {
        Self::from_directional_light(DEFAULT_LIGHT_SOURCE_ANGLE, DEFAULT_SHADOW_EXPONENT)
    }
}

/// Decoded per-vertex `ShadowMap1D` shadow buffer (`FShadowVertexBufferPolicy`).
///
/// Binary layout recovered from installed BL2 level packages (`Sanctuary_P`, `SouthernShelf_P`, `Glacial_P`)
/// and verified with exact tail-consumption oracles: `i32` sample count, `count` `f32` per-vertex visibility
/// samples, and a trailing 16-byte `FGuid` (`LightGuid`). Live-frame visual parity remains `UNVERIFIED`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ShadowMap1D {
    /// Per-vertex shadow visibility samples (`0.0` occluded .. `1.0` lit).
    pub samples: Vec<f32>,
    /// The shadow-casting light's `LightGuid` (`[A, B, C, D]`).
    pub light_guid: [i32; 4],
}

/// Parses a `ShadowMap1D` export's untagged binary tail (`count: i32`, `samples: [f32; count]`,
/// `light_guid: [i32; 4]`). Refuses any non-finite float, negative/overflowing count, or unconsumed bytes.
pub fn parse_shadow_map_1d_tail(tail: &[u8]) -> Result<ShadowMap1D, String> {
    let mut c = Cursor { bytes: tail, at: 0 };
    let count = c.count(4)?;
    let mut samples = Vec::with_capacity(count);
    for _ in 0..count {
        samples.push(c.float()?);
    }
    let light_guid = [c.word()?, c.word()?, c.word()?, c.word()?];
    if c.at != tail.len() {
        return Err(format!(
            "{} bytes left after ShadowMap1D tail",
            tail.len() - c.at
        ));
    }
    Ok(ShadowMap1D {
        samples,
        light_guid,
    })
}

/// Reads and validates a `ShadowMap1D` export from `pkg`.
pub fn read_shadow_map_1d(pkg: &Package, export: i32) -> Result<ShadowMap1D, String> {
    let class = class_of(pkg, export)?;
    if class != "ShadowMap1D" {
        return Err(format!("a ShadowMap1D reference to a {class}"));
    }
    let object = pkg.object(export).map_err(|e| e.to_string())?;
    let offset = usize::try_from(object.offset).map_err(|_| "a negative export offset")?;
    let size = usize::try_from(object.size).map_err(|_| "a negative export size")?;
    let tagged = props::read_tagged(pkg, export, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
        .map_err(|e| e.to_string())?;
    let end = offset
        .checked_add(size)
        .ok_or("the ShadowMap1D export's end overflows")?;
    let tail_at = offset
        .checked_add(tagged.end)
        .ok_or("the ShadowMap1D tail's position overflows")?;
    let tail = pkg
        .data
        .get(tail_at..end)
        .ok_or("the ShadowMap1D tail is past the data")?;
    parse_shadow_map_1d_tail(tail)
}

/// A light map as a component's LOD serializes it (references unresolved).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum RawLightMap {
    None,
    /// Per vertex: two `FColor`s per vertex, and a scale per coefficient.
    Vertex {
        owner: i32,
        guids: usize,
        samples: Vec<[u8; SAMPLE_BYTES]>,
        scales: [[f32; 3]; COEFFICIENTS],
    },
    /// In atlas textures: a texture reference and a scale per coefficient, and where the component's rectangle is.
    Texture {
        guids: usize,
        textures: [i32; COEFFICIENTS],
        scales: [[f32; 3]; COEFFICIENTS],
        uv_scale: [f32; 2],
        uv_bias: [f32; 2],
    },
}

/// One LOD of a component's tail.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct RawLod {
    pub shadow_maps: Vec<i32>,
    pub shadow_vertex_buffers: Vec<i32>,
    pub light_map: RawLightMap,
    /// Per-vertex override colours (`[B, G, R, A]` per vertex), when the flag byte says they follow.
    pub override_colors: Option<Vec<[u8; 4]>>,
}

impl RawLod {
    /// Count of per-vertex override colours, when present.
    pub fn override_colors_count(&self) -> Option<u32> {
        self.override_colors
            .as_ref()
            .and_then(|c| u32::try_from(c.len()).ok())
    }
}

/// A bounds-checked little-endian cursor over a tail.
struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], String> {
        let end = self.at.checked_add(n).ok_or("a size overflows")?;
        let out = self.bytes.get(self.at..end).ok_or_else(|| {
            format!(
                "the tail ends before byte {end} (it has {})",
                self.bytes.len()
            )
        })?;
        self.at = end;
        Ok(out)
    }

    fn word(&mut self) -> Result<i32, String> {
        let b = self.take(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn float(&mut self) -> Result<f32, String> {
        let b = self.take(4)?;
        let f = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        if f.is_finite() {
            Ok(f)
        } else {
            Err(format!("a non-finite float before byte {}", self.at))
        }
    }

    fn vector(&mut self) -> Result<[f32; 3], String> {
        Ok([self.float()?, self.float()?, self.float()?])
    }

    /// A count of elements of `size` bytes each that must fit in what is left.
    fn count(&mut self, size: usize) -> Result<usize, String> {
        let n = self.word()?;
        let n = usize::try_from(n).map_err(|_| format!("a negative count {n}"))?;
        let left = self.bytes.len() - self.at;
        if n.checked_mul(size).is_none_or(|b| b > left) {
            return Err(format!(
                "a count of {n} elements of {size} bytes past the tail's {left} bytes"
            ));
        }
        Ok(n)
    }

    fn refs(&mut self) -> Result<Vec<i32>, String> {
        let n = self.count(4)?;
        (0..n).map(|_| self.word()).collect()
    }

    /// A bulk array: flags, count, byte size, offset, then the data. The flags must be 0 and the offset the data's
    /// own position in the file (`tail_at` is the tail's).
    fn bulk(&mut self, tail_at: usize, element: usize) -> Result<&[u8], String> {
        let flags = self.word()?;
        let count = self.word()?;
        let size = self.word()?;
        let offset = self.word()?;
        if flags != 0 {
            return Err(format!("a bulk array with flags {flags}"));
        }
        let (Ok(count), Ok(size)) = (usize::try_from(count), usize::try_from(size)) else {
            return Err("a negative bulk count or size".into());
        };
        if count.checked_mul(element) != Some(size) {
            return Err(format!(
                "a bulk array of {count} elements in {size} bytes, not {element} each"
            ));
        }
        let here = tail_at.checked_add(self.at).ok_or("a position overflows")?;
        if usize::try_from(offset).ok() != Some(here) {
            return Err(format!(
                "a bulk array's offset {offset} is not its position {here}"
            ));
        }
        self.take(size)
    }
}

/// Parses a component's untagged tail (module documentation), `tail_at` being its absolute position in the file.
/// `Err` unless the bytes are consumed exactly.
pub fn parse_lods(tail: &[u8], tail_at: usize) -> Result<Vec<RawLod>, String> {
    let mut c = Cursor { bytes: tail, at: 0 };
    // The smallest LOD is 13 bytes (two empty arrays, type 0, the flag byte).
    let lods = c.count(13)?;
    let mut out = Vec::with_capacity(lods);
    for _ in 0..lods {
        let shadow_maps = c.refs()?;
        let shadow_vertex_buffers = c.refs()?;
        let kind = c.word()?;
        let guids = match kind {
            1 | 2 => {
                let n = c.count(16)?;
                c.take(n * 16)?;
                n
            }
            _ => 0,
        };
        let light_map = match kind {
            0 => RawLightMap::None,
            1 => {
                let owner = c.word()?;
                let data = c.bulk(tail_at, SAMPLE_BYTES)?;
                let samples = data
                    .chunks_exact(SAMPLE_BYTES)
                    .map(|s| {
                        let mut a = [0u8; SAMPLE_BYTES];
                        a.copy_from_slice(s);
                        a
                    })
                    .collect();
                let scales = [c.vector()?, c.vector()?, c.vector()?];
                if !c.bulk(tail_at, SAMPLE_BYTES)?.is_empty() {
                    return Err("a second per-vertex sample array that is not empty".into());
                }
                RawLightMap::Vertex {
                    owner,
                    guids,
                    samples,
                    scales,
                }
            }
            2 => {
                let mut textures = [0i32; COEFFICIENTS];
                let mut scales = [[0f32; 3]; COEFFICIENTS];
                for (t, s) in textures.iter_mut().zip(scales.iter_mut()) {
                    *t = c.word()?;
                    *s = c.vector()?;
                }
                let uv_scale = [c.float()?, c.float()?];
                let uv_bias = [c.float()?, c.float()?];
                RawLightMap::Texture {
                    guids,
                    textures,
                    scales,
                    uv_scale,
                    uv_bias,
                }
            }
            k => return Err(format!("light map type {k}")),
        };
        let override_colors = match c.take(1)?[0] {
            0 => None,
            1 => {
                let stride = c.word()?;
                let n = c.word()?;
                let element = c.word()?;
                let count = c.count(4)?;
                if stride != 4 || element != 4 || usize::try_from(n).ok() != Some(count) {
                    return Err(format!(
                        "an override colour stream {stride} {n} {element} {count}"
                    ));
                }
                let _ = u32::try_from(count).map_err(|_| "a colour count past u32")?;
                let raw = c.take(count * 4)?;
                let colors = raw
                    .chunks_exact(4)
                    .map(|px| [px[0], px[1], px[2], px[3]])
                    .collect();
                Some(colors)
            }
            b => return Err(format!("an override colour flag {b}")),
        };
        out.push(RawLod {
            shadow_maps,
            shadow_vertex_buffers,
            light_map,
            override_colors,
        });
    }
    if c.at != tail.len() {
        return Err(format!("{} bytes left after the LODs", tail.len() - c.at));
    }
    Ok(out)
}

/// A component's light map, ready for the renderer.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum LightMap {
    /// Atlas textures by coefficient (keys of [`SceneLighting::textures`], `None` for an empty slot), their scales,
    /// and the component's rectangle in the atlas: `uv * uv_scale + uv_bias`.
    Texture {
        textures: [Option<String>; COEFFICIENTS],
        scales: [[f32; 3]; COEFFICIENTS],
        uv_scale: [f32; 2],
        uv_bias: [f32; 2],
    },
    /// One sample per LOD 0 vertex, and a scale per coefficient.
    Vertex {
        samples: Vec<[u8; SAMPLE_BYTES]>,
        scales: [[f32; 3]; COEFFICIENTS],
    },
}

/// Upper sanity ceiling for [`sanitize_lightmap_scale_clamped`] (`UNVERIFIED` host guard;
/// ordinary [`sanitize_lightmap_scale`] preserves every finite positive value bit-identically).
pub const MAX_LIGHTMAP_SCALE: f32 = 1024.0;

/// Sanitizes one directional lightmap RGB scale vector to finite non-negative floats (mapping NaN,
/// Inf, or negative values to `0.0`, preserving finite positive values bit-identically; `UNVERIFIED`
/// host guard).
pub fn sanitize_lightmap_scale(v: [f32; 3]) -> [f32; 3] {
    [
        if v[0].is_finite() && v[0] > 0.0 { v[0] } else { 0.0 },
        if v[1].is_finite() && v[1] > 0.0 { v[1] } else { 0.0 },
        if v[2].is_finite() && v[2] > 0.0 { v[2] } else { 0.0 },
    ]
}

/// Variant of [`sanitize_lightmap_scale`] that additionally caps finite positive channels at
/// [`MAX_LIGHTMAP_SCALE`] (`UNVERIFIED` host safety ceiling).
pub fn sanitize_lightmap_scale_clamped(v: [f32; 3]) -> [f32; 3] {
    let s = sanitize_lightmap_scale(v);
    [
        s[0].min(MAX_LIGHTMAP_SCALE),
        s[1].min(MAX_LIGHTMAP_SCALE),
        s[2].min(MAX_LIGHTMAP_SCALE),
    ]
}

/// Sanitizes a directional lightmap RGB bias vector by replacing non-finite components with `0.0`
/// while preserving all finite values bit-identically (`UNVERIFIED` host guard).
pub fn sanitize_lightmap_bias(v: [f32; 3]) -> [f32; 3] {
    [
        if v[0].is_finite() { v[0] } else { 0.0 },
        if v[1].is_finite() { v[1] } else { 0.0 },
        if v[2].is_finite() { v[2] } else { 0.0 },
    ]
}

/// Returns `true` when `(uv_scale, uv_bias)` are all finite and both scale components are non-zero.
pub fn is_valid_lightmap_uv_rect(uv_scale: [f32; 2], uv_bias: [f32; 2]) -> bool {
    uv_scale[0].is_finite()
        && uv_scale[1].is_finite()
        && uv_bias[0].is_finite()
        && uv_bias[1].is_finite()
        && uv_scale[0] != 0.0
        && uv_scale[1] != 0.0
}

/// Validates a lightmap/shadowmap atlas UV transform rectangle `(uv_scale, uv_bias)`, returning
/// `Some((uv_scale, uv_bias))` bit-identically when valid or `None` when any value is non-finite
/// or a scale axis is zero (`UNVERIFIED` host guard).
pub fn sanitize_lightmap_uv_rect(
    uv_scale: [f32; 2],
    uv_bias: [f32; 2],
) -> Option<([f32; 2], [f32; 2])> {
    is_valid_lightmap_uv_rect(uv_scale, uv_bias).then_some((uv_scale, uv_bias))
}

/// Clamps a lightmap/shadowmap UV coordinate into `[0.0, 1.0]^2`, replacing non-finite components
/// with `0.0` (`UNVERIFIED` host guard).
pub fn clamp_lightmap_uv(uv: [f32; 2]) -> [f32; 2] {
    let c = |x: f32| if x.is_finite() { x.clamp(0.0, 1.0) } else { 0.0 };
    [c(uv[0]), c(uv[1])]
}

/// Computes `uv * uv_scale + uv_bias` in `f64`, then clamps to `[0.0, 1.0]^2`; returns `[0.0, 0.0]`
/// when any input or intermediate value is non-finite (`UNVERIFIED` host guard).
pub fn transform_and_clamp_lightmap_uv(
    uv: [f32; 2],
    uv_scale: [f32; 2],
    uv_bias: [f32; 2],
) -> [f32; 2] {
    if !uv[0].is_finite()
        || !uv[1].is_finite()
        || !uv_scale[0].is_finite()
        || !uv_scale[1].is_finite()
        || !uv_bias[0].is_finite()
        || !uv_bias[1].is_finite()
    {
        return [0.0, 0.0];
    }
    let u = f64::from(uv[0]) * f64::from(uv_scale[0]) + f64::from(uv_bias[0]);
    let v = f64::from(uv[1]) * f64::from(uv_scale[1]) + f64::from(uv_bias[1]);
    if !u.is_finite() || !v.is_finite() {
        return [0.0, 0.0];
    }
    [
        (u.clamp(0.0, 1.0)) as f32,
        (v.clamp(0.0, 1.0)) as f32,
    ]
}

impl LightMap {
    /// Returns the two active BL2 directional lightmap per-component scale vectors (`LightMapScale[0..2]`:
    /// slot 0 environment bounce, slot 1 dominant directional bounce). BL2 has no `LightMapAdd` bias and
    /// `0/460` sampled SMCs use slot 2 (`basepass_fog_sky_spec.md` §1.1).
    pub fn active_scales(&self) -> [[f32; 3]; ACTIVE_LIGHTMAP_CHANNELS] {
        match self {
            Self::Texture { scales, .. } | Self::Vertex { scales, .. } => [scales[0], scales[1]],
        }
    }

    /// Returns [`Self::active_scales`] with every channel strictly sanitized to finite non-negative floats
    /// (mapping NaN, Inf, or negative values to `0.0`).
    pub fn sanitized_active_scales(&self) -> [[f32; 3]; ACTIVE_LIGHTMAP_CHANNELS] {
        let raw = self.active_scales();
        [sanitize_lightmap_scale(raw[0]), sanitize_lightmap_scale(raw[1])]
    }

    /// Returns `true` when both active BL2 lightmap scale vectors contain strictly finite values.
    pub fn has_finite_scales(&self) -> bool {
        self.active_scales()
            .iter()
            .flatten()
            .all(|v| v.is_finite())
    }

    /// Returns the validated `(uv_scale, uv_bias)` rectangle for a texture light map, or `None` for
    /// per-vertex light maps or invalid/non-finite rectangles (`UNVERIFIED` host guard).
    pub fn sanitized_uv_rect(&self) -> Option<([f32; 2], [f32; 2])> {
        match self {
            Self::Texture {
                uv_scale, uv_bias, ..
            } => sanitize_lightmap_uv_rect(*uv_scale, *uv_bias),
            Self::Vertex { .. } => None,
        }
    }

    /// Returns the two active BL2 directional lightmap texture keys (`LightMapTextures[0..2]`), or `None`
    /// for a per-vertex light map. Never reads empty slot 2.
    pub fn active_textures(&self) -> Option<[Option<&str>; ACTIVE_LIGHTMAP_CHANNELS]> {
        match self {
            Self::Texture { textures, .. } => Some([textures[0].as_deref(), textures[1].as_deref()]),
            Self::Vertex { .. } => None,
        }
    }
}

/// The dominant directional light's shadow map of a component.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ShadowMap {
    /// A key of [`SceneLighting::textures`] (a `ShadowMapTexture2D`).
    pub texture: String,
    /// The component's rectangle in the shadow atlas: `uv * uv_scale + uv_bias`.
    pub uv_scale: [f32; 2],
    pub uv_bias: [f32; 2],
    /// `bIsShadowFactorTexture` (class default true): false on SDF shadow maps (`FSignedDistanceFieldShadowTexturePolicy`),
    /// true on direct linear factor maps (`FShadowTexturePolicy`).
    pub shadow_factor: bool,
}

impl ShadowMap {
    /// Returns the validated `(uv_scale, uv_bias)` shadow atlas rectangle, or `None` if non-finite
    /// or degenerate (`UNVERIFIED` host guard).
    pub fn sanitized_uv_rect(&self) -> Option<([f32; 2], [f32; 2])> {
        sanitize_lightmap_uv_rect(self.uv_scale, self.uv_bias)
    }

    /// Transforms a mesh lightmap UV coordinate into clamped `[0.0, 1.0]^2` shadow-atlas UV space
    /// (`UNVERIFIED` host guard).
    pub fn sample_uv(&self, mesh_uv: [f32; 2]) -> [f32; 2] {
        transform_and_clamp_lightmap_uv(mesh_uv, self.uv_scale, self.uv_bias)
    }
}

/// What a placed component's LOD 0 holds.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ComponentLight {
    pub light_map: Option<LightMap>,
    pub shadow: Option<ShadowMap>,
    /// Per-vertex artist-painted override colours (`[B, G, R, A]` per LOD 0 vertex; UNVERIFIED rendering combine).
    pub override_colors: Option<Vec<[u8; 4]>>,
}

/// Separated direct-sun vs `SkyLight` occlusion flags for one placed `StaticMeshComponent`
/// (`UNVERIFIED` host-side sky-vs-sun separation).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ComponentOcclusion {
    /// Direct dominant directional sun/moon light is excluded (`IrrelevantLights` contains
    /// `DominantDirectionalLight.LightGuid` with no overriding sun shadow map or sun `ShadowMap1D`).
    pub sun_occluded: bool,
    /// Outdoor `SkyLight` is explicitly excluded (`IrrelevantLights` contains a scene
    /// `SkyLightComponent.LightGuid`). Defaults to `false` when `SkyLight` is not excluded.
    pub sky_occluded: bool,
}

impl ComponentOcclusion {
    /// Returns `true` when direct sun is occluded while outdoor `SkyLight` remains active
    /// (e.g. outdoor shaded urban plaza walls, storefront alcoves, and alleyways).
    pub const fn is_sun_only_occluded(self) -> bool {
        self.sun_occluded && !self.sky_occluded
    }
}

/// Classifies direct-sun and `SkyLight` occlusion from a component's `IrrelevantLights` list
/// and baked sun shadow presence (`UNVERIFIED` host-side sky-vs-sun separation).
///
/// - `sun_occluded`: `true` iff `sun_guid` is non-zero, present in `irrelevant_lights`, and the
///   component carries neither a sun `ShadowMap2D` nor a sun `ShadowMap1D`.
/// - `sky_occluded`: `true` iff any non-zero `SkyLightComponent` GUID in `sky_guids` is explicitly
///   listed in `irrelevant_lights` (defaults to `false` when `sky_guids` is empty or unlisted).
pub fn classify_sun_and_sky_occlusion(
    irrelevant_lights: &[[i32; 4]],
    sun_guid: Option<[i32; 4]>,
    sky_guids: &[[i32; 4]],
    has_sun_shadow_2d: bool,
    has_sun_shadow_1d: bool,
) -> ComponentOcclusion {
    let irrelevant_sun = sun_guid
        .filter(|g| *g != [0; 4])
        .is_some_and(|g| irrelevant_lights.contains(&g));
    let sun_occluded = irrelevant_sun && !has_sun_shadow_2d && !has_sun_shadow_1d;
    let sky_occluded = sky_guids
        .iter()
        .any(|g| *g != [0; 4] && irrelevant_lights.contains(g));
    ComponentOcclusion {
        sun_occluded,
        sky_occluded,
    }
}

/// What [`SceneLighting::read`] counted.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LightingCensus {
    pub placements: usize,
    /// Tails that parsed exactly.
    pub parsed: usize,
    /// Tails refused by [`parse_lods`] or whose references did not check (first reasons in `errors`).
    pub refused: usize,
    pub texture_light_maps: usize,
    pub vertex_light_maps: usize,
    pub no_light_map: usize,
    /// Components with a shadow map of the dominant light.
    pub shadowed: usize,
    /// Shadow map references whose `LightGuid` is not the dominant light's (not used).
    pub other_shadow_maps: usize,
    /// A component's second (or later) shadow map of the dominant light: not used, the first one is (none on
    /// Sanctuary; review r1 of PR #365).
    pub second_sun_shadow_maps: usize,
    /// Components whose LOD 0 carries per-vertex override colours.
    pub override_colors: usize,
    /// Decoded meshes whose tags did not read, or whose `LightMapCoordinateIndex` is negative: no light-map UV set
    /// is known for them, so their components' light maps are not applied (first reasons in `errors`).
    pub uv_set_unread: usize,
    /// Per-vertex shadow buffer references (`ShadowMap1D`) found on LOD 0 of placed components.
    pub shadow_vertex_buffers: usize,
    /// Total `ShadowMap1D` exports decoded cleanly across the scene's loaded levels.
    pub shadow_1d_decoded: usize,
    /// Placed components whose LOD 0 carries a decoded dominant-sun `ShadowMap1D`.
    pub shadow_1d_sun: usize,
    /// `ShadowMap1D` exports refused by strict tail validation.
    pub shadow_1d_refused: usize,
    /// Components whose `IrrelevantLights` lists the dominant directional light's `LightGuid` (and carry no
    /// overriding sun shadow map or sun `ShadowMap1D`), so direct dominant sun/moon light is occluded (`visible = 0.0`).
    pub sun_occluded: usize,
    /// Components whose `IrrelevantLights` explicitly lists a scene `SkyLightComponent`'s `LightGuid`
    /// (`UNVERIFIED` host-side sky-vs-sun separation).
    pub sky_occluded: usize,
    /// Components that are `sun_occluded && !sky_occluded` (direct sun excluded while outdoor `SkyLight`
    /// remains active; `UNVERIFIED` host-side sky-vs-sun separation).
    pub sun_only_occluded: usize,
}

/// The scene's baked lighting.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SceneLighting {
    /// By placement key (the component's export).
    pub components: OrderedMap<ExportKey, ComponentLight>,
    /// Placement keys whose `StaticMeshComponent.IrrelevantLights` lists the dominant directional light's
    /// `LightGuid` (with no overriding sun shadow map or sun `ShadowMap1D`), so direct dominant sun/moon light is occluded.
    pub sun_occluded: DetSet<ExportKey>,
    /// Placement keys whose `StaticMeshComponent.IrrelevantLights` explicitly lists a scene
    /// `SkyLightComponent`'s `LightGuid` (`UNVERIFIED` host-side sky-vs-sun separation).
    pub sky_occluded: DetSet<ExportKey>,
    /// Primary enabled `SkyLightComponent` `LightGuid` extracted from the scene's levels, if any.
    pub sky_light_guid: Option<[i32; 4]>,
    /// All distinct non-zero `LightGuid`s of enabled `SkyLightComponent`s across the scene's levels.
    pub sky_light_guids: Vec<[i32; 4]>,
    /// Lighting textures by key ([`KEY_PREFIX`]), with their class and holder.
    pub textures: OrderedMap<String, (String, Holder)>,
    /// Decoded per-vertex `ShadowMap1D` exports across all loaded scene levels, keyed by `(level, export)`.
    pub shadow_maps_1d: OrderedMap<ExportKey, ShadowMap1D>,
    /// Dominant-sun per-vertex `ShadowMap1D` buffers attached to placed components, keyed by placement [`ExportKey`].
    pub component_shadow_1d: OrderedMap<ExportKey, ShadowMap1D>,
    /// Non-dominant per-vertex `ShadowMap1D` buffers attached to placed components, keyed by placement [`ExportKey`].
    pub component_other_shadow_1ds: OrderedMap<ExportKey, Vec<ShadowMap1D>>,
    /// Dominant directional light's SDF `ShadowMap2D` parameters (`LightSourceAngle` -> `PenumbraSize`,
    /// `ShadowExponent`), extracted from `DominantDirectionalLightComponent.LightmassSettings`.
    pub sun_sdf_params: SdfShadowParameters,
    /// Each decoded mesh's `LightMapCoordinateIndex`; 0 where the mesh does not serialize it (UNVERIFIED default: on
    /// Sanctuary 377 meshes serialize 1, 2 serialize 2 and none serializes 0, which fits a property serialized only
    /// when it differs from a default of 0). A mesh whose tags did not read is absent ([`LightingCensus::uv_set_unread`]).
    pub uv_sets: OrderedMap<String, usize>,
    pub census: LightingCensus,
    /// The first refusal reasons.
    pub errors: Vec<String>,
}

/// How many refusal reasons [`SceneLighting::errors`] keeps.
const KEPT_ERRORS: usize = 20;

/// Per-worker cache for lighting texture export class & canonical key validation.
struct CachedTexMeta {
    class: Result<String, String>,
    key: Option<Result<String, String>>,
}

/// Pure read-only result of parsing one placed `StaticMeshComponent`'s lightmap and shadowmap data.
struct PlacementReadOutcome {
    shadow_vertex_buffers: usize,
    override_colors: usize,
    other_shadow_maps: usize,
    second_sun_shadow_maps: usize,
    /// Texture references discovered in exact visit order before completion or refusal:
    /// `(canonical_key, class_name, holder)`.
    discovered_textures: Vec<(String, String, Holder)>,
    result: Result<
        (
            ComponentLight,
            Option<ShadowMap1D>,
            Vec<ShadowMap1D>,
            ComponentOcclusion,
        ),
        String,
    >,
}

impl SceneLighting {
    /// Returns `true` when placement `key` lists the dominant directional light in `IrrelevantLights`
    /// (with no overriding sun shadow map or sun `ShadowMap1D`), so direct dominant sun/moon light is fully occluded.
    pub fn is_sun_occluded(&self, key: &ExportKey) -> bool {
        self.sun_occluded.contains(key)
    }

    /// Returns `true` when placement `key` explicitly lists a scene `SkyLightComponent` in
    /// `IrrelevantLights` (`false` by default when `SkyLight` is not excluded; `UNVERIFIED`
    /// host-side sky-vs-sun separation).
    pub fn is_sky_occluded(&self, key: &ExportKey) -> bool {
        self.sky_occluded.contains(key)
    }

    /// Returns `true` when placement `key` excludes direct sun (`is_sun_occluded`) while still
    /// receiving outdoor `SkyLight` (`!is_sky_occluded`).
    pub fn is_sun_only_occluded(&self, key: &ExportKey) -> bool {
        self.is_sun_occluded(key) && !self.is_sky_occluded(key)
    }

    /// Returns both separated direct-sun and `SkyLight` occlusion flags for placement `key`.
    pub fn occlusion_for(&self, key: &ExportKey) -> ComponentOcclusion {
        ComponentOcclusion {
            sun_occluded: self.is_sun_occluded(key),
            sky_occluded: self.is_sky_occluded(key),
        }
    }

    /// Returns the primary enabled `SkyLightComponent` `LightGuid` extracted from the scene, if any.
    pub fn sky_light_guid(&self) -> Option<[i32; 4]> {
        self.sky_light_guid
    }

    /// Returns all distinct non-zero `LightGuid`s of enabled `SkyLightComponent`s in the scene.
    pub fn sky_light_guids(&self) -> &[[i32; 4]] {
        &self.sky_light_guids
    }

    /// Returns the decoded dominant-sun per-vertex [`ShadowMap1D`] for placement `key`, if any.
    pub fn shadow_1d_for(&self, key: &ExportKey) -> Option<&ShadowMap1D> {
        self.component_shadow_1d.get(key)
    }

    /// Returns the dominant directional light's [`SdfShadowParameters`] (`LightSourceAngle` ->
    /// `PenumbraSize` and `ShadowExponent`) for decoding SDF `ShadowMap2D` textures.
    pub fn sun_sdf_params(&self) -> SdfShadowParameters {
        self.sun_sdf_params
    }

    /// Reads every placement's component of `scene` (loaded through `defs`); `sun_guid` is the dominant directional
    /// light's `LightGuid` ([`crate::lighting::Sun::light_guid`]), which picks the shadow map.
    pub fn read(defs: &DefStore, scene: &Scene, sun_guid: Option<[i32; 4]>) -> SceneLighting {
        Self::read_from_packages(defs.packages(), scene, sun_guid)
    }

    /// PackageStore-backed variant of [`SceneLighting::read`] for pipelines sharing already-open packages.
    ///
    /// Parses mesh `LightMapCoordinateIndex` tags and placement component lightmap/shadowmap tails concurrently
    /// across up to [`MAX_DECODE_WORKERS`] scoped threads when work reaches [`PARALLEL_DECODE_THRESHOLD`], then
    /// reassembles all maps, censuses, deduplicated texture entries, and refusal reasons in exact deterministic order.
    pub fn read_from_packages(
        packages: &PackageStore,
        scene: &Scene,
        sun_guid: Option<[i32; 4]>,
    ) -> SceneLighting {
        Self::read_with_threshold(packages, scene, sun_guid, PARALLEL_DECODE_THRESHOLD)
    }

    /// Internal [`SceneLighting::read`] implementation parameterized by parallel work-item threshold so tests can
    /// verify exact bit-identity between strictly sequential (`usize::MAX`) and parallel execution.
    pub(crate) fn read_with_threshold(
        packages: &PackageStore,
        scene: &Scene,
        sun_guid: Option<[i32; 4]>,
        threshold: usize,
    ) -> SceneLighting {
        let mut out = SceneLighting::default();
        out.sun_sdf_params = read_sun_sdf_params(packages, scene, sun_guid);
        let (primary_sky_guid, sky_light_guids) = extract_sky_light_guids(packages, scene);
        out.sky_light_guid = primary_sky_guid;
        out.sky_light_guids = sky_light_guids;

        // Decode all `ShadowMap1D` exports across loaded scene levels once (in deterministic order) so both
        // `SceneLighting::shadow_maps_1d` and per-component LOD 0 `shadow_vertex_buffers` share them cleanly.
        let mut sm1d_jobs: Vec<(ExportKey, &str, PackageId)> = Vec::new();
        for (lvl_idx, level) in scene.levels.iter().enumerate() {
            let Ok(lvl_u32) = u32::try_from(lvl_idx) else {
                continue;
            };
            let pkg = packages.get(level.package);
            let export_count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
            for exp in 1..=export_count {
                if class_of(pkg, exp).is_ok_and(|c| c == "ShadowMap1D") {
                    sm1d_jobs.push((
                        ExportKey {
                            level: lvl_u32,
                            export: exp,
                        },
                        level.name.as_str(),
                        level.package,
                    ));
                }
            }
        }
        let sm1d_results = parallel_map_with_threshold(&sm1d_jobs, threshold, |&(key, _, package)| {
            read_shadow_map_1d(packages.get(package), key.export)
        });
        for ((key, level_name, _), res) in sm1d_jobs.into_iter().zip(sm1d_results) {
            match res {
                Ok(sm1d) => {
                    out.census.shadow_1d_decoded += 1;
                    out.shadow_maps_1d.insert(key, sm1d);
                }
                Err(e) => {
                    out.census.shadow_1d_refused += 1;
                    if out.errors.len() < KEPT_ERRORS {
                        out.errors
                            .push(format!("{level_name}:{} (ShadowMap1D): {e}", key.export));
                    }
                }
            }
        }

        let mesh_jobs: Vec<(&str, &Holder)> = scene
            .meshes
            .iter()
            .filter_map(|(path, mesh)| mesh.holder.as_ref().map(|holder| (path.as_str(), holder)))
            .collect();
        let mesh_results = parallel_map_with_threshold(&mesh_jobs, threshold, |&(_, holder)| {
            let pkg = packages.get(holder.package);
            props::read_tagged(
                pkg,
                holder.export,
                PropertyPrefix::Ordinary.bytes(),
                &NoArrayTypes,
            )
            .map_err(|e| e.to_string())
            .and_then(|t| match int_of(&t.entries, "LightMapCoordinateIndex") {
                None => Ok(0),
                Some(i) => usize::try_from(i).map_err(|_| format!("LightMapCoordinateIndex {i}")),
            })
        });
        for ((path, _), index) in mesh_jobs.into_iter().zip(mesh_results) {
            match index {
                Ok(index) => {
                    out.uv_sets.insert(path.to_string(), index);
                }
                Err(e) => {
                    out.census.uv_set_unread += 1;
                    if out.errors.len() < KEPT_ERRORS {
                        out.errors
                            .push(format!("{path}: the light-map UV set: {e}"));
                    }
                }
            }
        }

        let mut placement_jobs: Vec<(ExportKey, &str, PackageId)> = Vec::new();
        for (key, _) in scene.placements.iter() {
            out.census.placements += 1;
            if key.export <= 0 {
                // Synthesized `InteractiveObjectDefinition` placement has no baked level lightmap.
                continue;
            }
            let Some(level) = usize::try_from(key.level)
                .ok()
                .and_then(|l| scene.levels.get(l))
            else {
                continue;
            };
            placement_jobs.push((*key, level.name.as_str(), level.package));
        }

        let sm1d_map = &out.shadow_maps_1d;
        let sky_guids = out.sky_light_guids.as_slice();
        let placement_outcomes = parallel_map_with_state(
            &placement_jobs,
            threshold,
            BTreeMap::<(PackageId, i32), CachedTexMeta>::new,
            |tex_cache, &(key, _level_name, package)| {
                read_component_readonly(
                    packages,
                    package,
                    key.level,
                    key.export,
                    sun_guid,
                    sky_guids,
                    sm1d_map,
                    tex_cache,
                )
            },
        );

        let mut seen_textures: DetSet<String> = DetSet::new();
        for ((key, level_name, _), outcome) in placement_jobs.into_iter().zip(placement_outcomes) {
            out.census.shadow_vertex_buffers += outcome.shadow_vertex_buffers;
            out.census.override_colors += outcome.override_colors;
            out.census.other_shadow_maps += outcome.other_shadow_maps;
            out.census.second_sun_shadow_maps += outcome.second_sun_shadow_maps;
            for (tex_key, found_class, holder) in outcome.discovered_textures {
                if seen_textures.insert(tex_key.clone()) {
                    out.textures.insert(tex_key, (found_class, holder));
                }
            }
            match outcome.result {
                Ok((light, shadow_1d, other_shadow_1ds, occlusion)) => {
                    out.census.parsed += 1;
                    match &light.light_map {
                        Some(LightMap::Texture { .. }) => out.census.texture_light_maps += 1,
                        Some(LightMap::Vertex { .. }) => out.census.vertex_light_maps += 1,
                        None => out.census.no_light_map += 1,
                    }
                    out.census.shadowed += usize::from(light.shadow.is_some());
                    if let Some(sm1d) = shadow_1d {
                        out.census.shadow_1d_sun += 1;
                        out.component_shadow_1d.insert(key, sm1d);
                    }
                    if !other_shadow_1ds.is_empty() {
                        out.component_other_shadow_1ds.insert(key, other_shadow_1ds);
                    }
                    if occlusion.sun_occluded {
                        out.census.sun_occluded += 1;
                        out.sun_occluded.insert(key);
                    }
                    if occlusion.sky_occluded {
                        out.census.sky_occluded += 1;
                        out.sky_occluded.insert(key);
                    }
                    if occlusion.is_sun_only_occluded() {
                        out.census.sun_only_occluded += 1;
                    }
                    out.components.insert(key, light);
                }
                Err(e) => {
                    out.census.refused += 1;
                    if out.errors.len() < KEPT_ERRORS {
                        out.errors
                            .push(format!("{level_name}:{}: {e}", key.export));
                    }
                }
            }
        }
        out
    }

    /// Collects all unique lighting texture decode work items deterministically in a [`BTreeMap`] keyed by
    /// canonical lighting texture key (`lightmap:<file>.<path>`).
    pub fn unique_texture_work(&self) -> BTreeMap<String, Holder> {
        let mut work = BTreeMap::new();
        for (key, (_, holder)) in self.textures.iter() {
            work.entry(key.clone()).or_insert_with(|| holder.clone());
        }
        work
    }

    /// Decodes lighting texture `key` through `ow_assets::texture::read_lighting_texture`.
    pub fn decode(
        &self,
        defs: &DefStore,
        scene: &Scene,
        key: &str,
    ) -> Result<ow_assets::texture::TextureAsset, String> {
        self.decode_from_packages(defs.packages(), &scene.assets.tfc_root, key)
    }

    /// PackageStore-backed variant of [`SceneLighting::decode`].
    pub fn decode_from_packages(
        &self,
        packages: &PackageStore,
        tfc_root: &Path,
        key: &str,
    ) -> Result<ow_assets::texture::TextureAsset, String> {
        let (_, holder) = self
            .textures
            .get(key)
            .ok_or_else(|| format!("{key} is not a lighting texture of the scene"))?;
        ow_assets::texture::read_lighting_texture(
            packages.get(holder.package),
            holder.export,
            PropertyPrefix::Ordinary.bytes(),
            &NoArrayTypes,
            tfc_root,
        )
        .map_err(|e| e.to_string())
    }

    /// Decodes lighting texture `key` for GPU upload through `ow_assets::texture::read_lighting_texture_for_gpu`
    /// (preserving raw validated BC1/BC3 blocks for `PF_DXT1` / `PF_DXT5`).
    pub fn decode_for_gpu(
        &self,
        defs: &DefStore,
        scene: &Scene,
        key: &str,
    ) -> Result<ow_assets::texture::GpuTexture, String> {
        self.decode_for_gpu_from_packages(defs.packages(), &scene.assets.tfc_root, key)
    }

    /// PackageStore-backed variant of [`SceneLighting::decode_for_gpu`].
    pub fn decode_for_gpu_from_packages(
        &self,
        packages: &PackageStore,
        tfc_root: &Path,
        key: &str,
    ) -> Result<ow_assets::texture::GpuTexture, String> {
        let (_, holder) = self
            .textures
            .get(key)
            .ok_or_else(|| format!("{key} is not a lighting texture of the scene"))?;
        ow_assets::texture::read_lighting_texture_for_gpu(
            packages.get(holder.package),
            holder.export,
            PropertyPrefix::Ordinary.bytes(),
            &NoArrayTypes,
            tfc_root,
        )
        .map_err(|e| e.to_string())
    }

    /// Decodes every unique lighting texture in [`SceneLighting::textures`] in parallel across up to
    /// [`MAX_DECODE_WORKERS`] scoped threads (gated by [`PARALLEL_DECODE_THRESHOLD`]), reassembling results in
    /// deterministic [`BTreeMap`] key order.
    pub fn decode_all(
        &self,
        defs: &DefStore,
        scene: &Scene,
    ) -> DetMap<String, Result<ow_assets::texture::TextureAsset, String>> {
        self.decode_all_from_packages(defs.packages(), &scene.assets.tfc_root)
    }

    /// PackageStore-backed variant of [`SceneLighting::decode_all`].
    pub fn decode_all_from_packages(
        &self,
        packages: &PackageStore,
        tfc_root: &Path,
    ) -> DetMap<String, Result<ow_assets::texture::TextureAsset, String>> {
        self.decode_keys(packages, tfc_root, self.textures.keys().map(String::as_str))
    }

    /// Decodes every unique lighting texture in [`SceneLighting::textures`] for GPU upload in parallel across up to
    /// [`MAX_DECODE_WORKERS`] scoped threads (gated by [`PARALLEL_DECODE_THRESHOLD`]), reassembling results in
    /// deterministic [`BTreeMap`] key order.
    pub fn decode_all_for_gpu(
        &self,
        defs: &DefStore,
        scene: &Scene,
    ) -> DetMap<String, Result<ow_assets::texture::GpuTexture, String>> {
        self.decode_all_for_gpu_from_packages(defs.packages(), &scene.assets.tfc_root)
    }

    /// PackageStore-backed variant of [`SceneLighting::decode_all_for_gpu`].
    pub fn decode_all_for_gpu_from_packages(
        &self,
        packages: &PackageStore,
        tfc_root: &Path,
    ) -> DetMap<String, Result<ow_assets::texture::GpuTexture, String>> {
        self.decode_keys_for_gpu(packages, tfc_root, self.textures.keys().map(String::as_str))
    }

    /// Deduplicates `keys` via a canonical [`BTreeMap`] so shared texture references are decoded once, decodes all
    /// unique lighting textures in parallel via `std::thread::scope` (gated by [`PARALLEL_DECODE_THRESHOLD`]), and
    /// reassembles results in exact deterministic [`BTreeMap`] order.
    pub fn decode_keys<'a, I>(
        &self,
        packages: &PackageStore,
        tfc_root: &Path,
        keys: I,
    ) -> DetMap<String, Result<ow_assets::texture::TextureAsset, String>>
    where
        I: IntoIterator<Item = &'a str>,
    {
        self.decode_keys_with(packages, keys, PARALLEL_DECODE_THRESHOLD, |_key, holder| {
            ow_assets::texture::read_lighting_texture(
                packages.get(holder.package),
                holder.export,
                PropertyPrefix::Ordinary.bytes(),
                &NoArrayTypes,
                tfc_root,
            )
            .map_err(|e| e.to_string())
        })
    }

    /// GPU-native variant of [`SceneLighting::decode_keys`] using `read_lighting_texture_for_gpu`.
    pub fn decode_keys_for_gpu<'a, I>(
        &self,
        packages: &PackageStore,
        tfc_root: &Path,
        keys: I,
    ) -> DetMap<String, Result<ow_assets::texture::GpuTexture, String>>
    where
        I: IntoIterator<Item = &'a str>,
    {
        self.decode_keys_with(packages, keys, PARALLEL_DECODE_THRESHOLD, |_key, holder| {
            ow_assets::texture::read_lighting_texture_for_gpu(
                packages.get(holder.package),
                holder.export,
                PropertyPrefix::Ordinary.bytes(),
                &NoArrayTypes,
                tfc_root,
            )
            .map_err(|e| e.to_string())
        })
    }

    /// Deduplicates requested texture keys in a [`BTreeMap`], executes `decode_one` once per unique known key
    /// (sequentially below `threshold`, or in parallel via `std::thread::scope` with LPT scheduling above it), and
    /// returns results in deterministic [`BTreeMap`] key order.
    pub(crate) fn decode_keys_with<'a, I, V, F>(
        &self,
        packages: &PackageStore,
        keys: I,
        threshold: usize,
        decode_one: F,
    ) -> DetMap<String, Result<V, String>>
    where
        I: IntoIterator<Item = &'a str>,
        V: Send,
        F: Fn(&str, &Holder) -> Result<V, String> + Sync,
    {
        let mut unique: BTreeMap<String, Option<Holder>> = BTreeMap::new();
        for key in keys {
            if unique.contains_key(key) {
                continue;
            }
            let holder = self.textures.get(key).map(|(_, h)| h.clone());
            unique.insert(key.to_string(), holder);
        }

        let mut out: DetMap<String, Result<V, String>> = DetMap::new();
        let mut work: Vec<(String, Holder)> = Vec::new();
        for (key, holder) in unique {
            match holder {
                Some(h) => work.push((key, h)),
                None => {
                    out.insert(
                        key.clone(),
                        Err(format!("{key} is not a lighting texture of the scene")),
                    );
                }
            }
        }

        if work.is_empty() {
            return out;
        }

        let mut order: Vec<usize> = (0..work.len()).collect();
        if worker_count(work.len(), threshold) > 1 {
            // Schedule largest texture exports first (LPT, tie-broken by canonical key order) to reduce tail latency
            // without changing deterministic output ordering.
            order.sort_by(|&a, &b| {
                let size_a = packages
                    .get(work[a].1.package)
                    .object(work[a].1.export)
                    .map_or(0, |e| e.size);
                let size_b = packages
                    .get(work[b].1.package)
                    .object(work[b].1.export)
                    .map_or(0, |e| e.size);
                size_b.cmp(&size_a).then_with(|| a.cmp(&b))
            });
        }

        let decoded = parallel_map_with_threshold(&order, threshold, |&orig_idx| {
            let (key, holder) = &work[orig_idx];
            (orig_idx, decode_one(key, holder))
        });

        let mut slots: Vec<Option<Result<V, String>>> = (0..work.len()).map(|_| None).collect();
        for (orig_idx, result) in decoded {
            if let Some(slot) = slots.get_mut(orig_idx) {
                *slot = Some(result);
            }
        }
        for ((key, _), result) in work.into_iter().zip(slots) {
            let value = result
                .unwrap_or_else(|| Err("internal error: missing decoded lighting texture".to_string()));
            out.insert(key, value);
        }
        out
    }
}

/// Validates lighting texture reference `index` of `pkg` against `expected_class`, caching `(package, index)`
/// lookups per worker and recording `(key, class, holder)` in visit order.
fn resolve_texture_ref(
    pkg: &Package,
    package: PackageId,
    index: i32,
    expected_class: &str,
    tex_cache: &mut BTreeMap<(PackageId, i32), CachedTexMeta>,
    discovered: &mut Vec<(String, String, Holder)>,
) -> Result<String, String> {
    let entry = tex_cache
        .entry((package, index))
        .or_insert_with(|| CachedTexMeta {
            class: class_of(pkg, index),
            key: None,
        });
    let found = entry.class.as_ref().map_err(Clone::clone)?.clone();
    if found != expected_class {
        return Err(format!("a {expected_class} reference to a {found}"));
    }
    let key = entry
        .key
        .get_or_insert_with(|| {
            pkg.path_of(index)
                .map(|path| format!("{KEY_PREFIX}{}.{path}", pkg.name))
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)?
        .clone();
    discovered.push((
        key.clone(),
        found,
        Holder {
            package,
            file: pkg.name.clone(),
            export: index,
        },
    ));
    Ok(key)
}

/// Extracts the dominant directional light's `LightmassSettings` (`LightSourceAngle` and `ShadowExponent`)
/// from the loaded scene's `DominantDirectionalLightComponent`, falling back to [`SdfShadowParameters::default`].
fn read_sun_sdf_params(
    packages: &PackageStore,
    scene: &Scene,
    sun_guid: Option<[i32; 4]>,
) -> SdfShadowParameters {
    let mut fallback: Option<SdfShadowParameters> = None;
    for level in &scene.levels {
        let pkg = packages.get(level.package);
        let export_count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
        for exp in 1..=export_count {
            if !class_of(pkg, exp).is_ok_and(|c| c == "DominantDirectionalLightComponent") {
                continue;
            }
            let Ok((_, entries)) = crate::lighting::anchored_tags(
                pkg,
                exp,
                crate::lighting::DIRECTIONAL_ANCHOR,
                &["Brightness", "LightColor"],
            ) else {
                continue;
            };
            let params = sdf_params_from_light_entries(&entries);
            if sun_guid.is_some() && guid_of(&entries, "LightGuid") == sun_guid {
                return params;
            }
            if fallback.is_none() {
                fallback = Some(params);
            }
        }
    }
    fallback.unwrap_or_default()
}

/// Extracts [`SdfShadowParameters`] from a directional light component's decoded properties
/// (`LightmassSettings.LightSourceAngle` and `LightmassSettings.ShadowExponent`).
pub fn sdf_params_from_light_entries(entries: &[PropEntry]) -> SdfShadowParameters {
    let lm = struct_fields(entries, "LightmassSettings");
    let angle = lm
        .and_then(|f| float_of(f, "LightSourceAngle"))
        .unwrap_or(DEFAULT_LIGHT_SOURCE_ANGLE);
    let exponent = lm
        .and_then(|f| float_of(f, "ShadowExponent"))
        .unwrap_or(DEFAULT_SHADOW_EXPONENT);
    SdfShadowParameters::from_directional_light(angle, exponent)
}

/// Extracts enabled `SkyLightComponent` `LightGuid`s across all loaded levels of `scene`.
///
/// Returns `(primary_guid, all_distinct_guids)`:
/// - `primary_guid` prefers standalone `SkyLightComponent`s over `StaticLightCollectionActor`
///   children and `*_Light` sublevels on ties (matching `crate::lighting::read_scene_lights`).
/// - `all_distinct_guids` collects every distinct non-zero `LightGuid` from enabled persistent-level
///   `SkyLightComponent` exports in deterministic level/export order so `StaticMeshComponent.IrrelevantLights`
///   can be checked against baked or toggleable `SkyLight` GUIDs separately from the dominant sun GUID.
pub fn extract_sky_light_guids(
    packages: &PackageStore,
    scene: &Scene,
) -> (Option<[i32; 4]>, Vec<[i32; 4]>) {
    let mut best_rank: Option<(bool, bool)> = None;
    let mut primary: Option<[i32; 4]> = None;
    let mut all_guids: Vec<[i32; 4]> = Vec::new();
    for level in &scene.levels {
        let pkg = packages.get(level.package);
        let is_light_level = level.name.to_ascii_lowercase().ends_with("_light");
        let export_count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
        for exp in 1..=export_count {
            if !class_of(pkg, exp).is_ok_and(|c| c == "SkyLightComponent") {
                continue;
            }
            if !pkg
                .path_of(exp)
                .is_ok_and(|p| p.starts_with("TheWorld.PersistentLevel."))
            {
                continue;
            }
            let Ok(tagged) = props::read_tagged(
                pkg,
                exp,
                PropertyPrefix::Component.bytes(),
                &NoArrayTypes,
            ) else {
                continue;
            };
            let enabled = !tagged
                .entries
                .iter()
                .any(|e| e.name == "bEnabled" && matches!(e.value, PropValue::Bool(false)));
            if !enabled {
                continue;
            }
            let Some(guid) = guid_of(&tagged.entries, "LightGuid").filter(|g| *g != [0; 4]) else {
                continue;
            };
            if !all_guids.contains(&guid) {
                all_guids.push(guid);
            }
            let is_standalone = pkg
                .object(exp)
                .ok()
                .and_then(|obj| (obj.outer > 0).then_some(obj.outer))
                .and_then(|outer| class_of(pkg, outer).ok())
                .is_none_or(|outer_cls| outer_cls != "StaticLightCollectionActor");
            let rank = (is_standalone, is_light_level);
            if best_rank.is_none_or(|cur| rank > cur) {
                best_rank = Some(rank);
                primary = Some(guid);
            }
        }
    }
    (primary, all_guids)
}

/// Pure read-only parse of LOD 0 of component `export` of `package`, plus separated direct-sun and
/// `SkyLight` occlusion flags from `IrrelevantLights`.
#[allow(clippy::too_many_arguments)]
fn read_component_readonly(
    packages: &PackageStore,
    package: PackageId,
    level: u32,
    export: i32,
    sun_guid: Option<[i32; 4]>,
    sky_guids: &[[i32; 4]],
    sm1d_map: &OrderedMap<ExportKey, ShadowMap1D>,
    tex_cache: &mut BTreeMap<(PackageId, i32), CachedTexMeta>,
) -> PlacementReadOutcome {
    let mut outcome = PlacementReadOutcome {
        shadow_vertex_buffers: 0,
        override_colors: 0,
        other_shadow_maps: 0,
        second_sun_shadow_maps: 0,
        discovered_textures: Vec::new(),
        result: Ok((
            ComponentLight::default(),
            None,
            Vec::new(),
            ComponentOcclusion::default(),
        )),
    };
    outcome.result = read_component_body(
        packages,
        package,
        level,
        export,
        sun_guid,
        sky_guids,
        sm1d_map,
        tex_cache,
        &mut outcome,
    );
    outcome
}

#[allow(clippy::too_many_arguments)]
fn read_component_body(
    packages: &PackageStore,
    package: PackageId,
    level: u32,
    export: i32,
    sun_guid: Option<[i32; 4]>,
    sky_guids: &[[i32; 4]],
    sm1d_map: &OrderedMap<ExportKey, ShadowMap1D>,
    tex_cache: &mut BTreeMap<(PackageId, i32), CachedTexMeta>,
    outcome: &mut PlacementReadOutcome,
) -> Result<
    (
        ComponentLight,
        Option<ShadowMap1D>,
        Vec<ShadowMap1D>,
        ComponentOcclusion,
    ),
    String,
> {
    let pkg = packages.get(package);
    let object = pkg.object(export).map_err(|e| e.to_string())?;
    let offset = usize::try_from(object.offset).map_err(|_| "a negative export offset")?;
    let size = usize::try_from(object.size).map_err(|_| "a negative export size")?;
    let tagged = props::read_tagged(
        pkg,
        export,
        PropertyPrefix::Component.bytes(),
        &IrrelevantLightsTyper,
    )
    .map_err(|e| e.to_string())?;
    let irrelevant_lights = irrelevant_lights_of(&tagged.entries);
    let end = offset
        .checked_add(size)
        .ok_or("the export's end overflows")?;
    let tail_at = offset
        .checked_add(tagged.end)
        .ok_or("the tail's position overflows")?;
    let tail = pkg
        .data
        .get(tail_at..end)
        .ok_or("the tail is past the data")?;
    let lods = parse_lods(tail, tail_at)?;
    let Some(lod) = lods.first() else {
        let occlusion =
            classify_sun_and_sky_occlusion(&irrelevant_lights, sun_guid, sky_guids, false, false);
        return Ok((ComponentLight::default(), None, Vec::new(), occlusion));
    };
    outcome.shadow_vertex_buffers += lod.shadow_vertex_buffers.len();
    outcome.override_colors += usize::from(lod.override_colors.is_some());
    let light_map = match &lod.light_map {
        RawLightMap::None => None,
        RawLightMap::Vertex {
            owner,
            samples,
            scales,
            ..
        } => {
            // In cooked UE3 packages (`SouthernShelf_P`, `Ice_Dynamic`), duplicated/sub-objected
            // `StaticMeshComponent`s may carry a valid per-vertex `FLightMap1D` whose `Owner`
            // points to a sibling `StaticMeshComponent` export in the same package rather than
            // `export` itself. Still strictly refuse non-export, out-of-range, or non-component
            // owners.
            if *owner != export {
                let valid_sibling = *owner > 0
                    && class_of(pkg, *owner)
                        .is_ok_and(|c| c.ends_with("StaticMeshComponent") || c.ends_with("MeshComponent"));
                if !valid_sibling {
                    return Err(format!(
                        "a per-vertex light map owned by {owner}, not by a valid component"
                    ));
                }
            }
            Some(LightMap::Vertex {
                samples: samples.clone(),
                scales: *scales,
            })
        }
        RawLightMap::Texture {
            textures,
            scales,
            uv_scale,
            uv_bias,
            ..
        } => {
            let mut keys: [Option<String>; COEFFICIENTS] = Default::default();
            // BL2 uses a 2-texture directional lightmap (`LightMapTextures[0..2]`; slot 2 is empty on
            // `460/460` sampled SMCs, `basepass_fog_sky_spec.md` §1.1); never resolve slot 2.
            for idx in 0..ACTIVE_LIGHTMAP_CHANNELS {
                let t = textures[idx];
                if t != 0 {
                    keys[idx] = Some(resolve_texture_ref(
                        pkg,
                        package,
                        t,
                        "LightMapTexture2D",
                        tex_cache,
                        &mut outcome.discovered_textures,
                    )?);
                }
            }
            let active_scales = [scales[0], scales[1], [0.0; 3]];
            Some(LightMap::Texture {
                textures: keys,
                scales: active_scales,
                uv_scale: *uv_scale,
                uv_bias: *uv_bias,
            })
        }
    };
    let mut shadow = None;
    for &r in &lod.shadow_maps {
        let class = class_of(pkg, r)?;
        if class != "ShadowMap2D" {
            return Err(format!("a shadow map reference to a {class}"));
        }
        let entries = props::read_tagged(pkg, r, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
            .map_err(|e| e.to_string())?
            .entries;
        if sun_guid.is_none() || guid_of(&entries, "LightGuid") != sun_guid {
            outcome.other_shadow_maps += 1;
            continue;
        }
        if shadow.is_some() {
            outcome.second_sun_shadow_maps += 1;
            continue;
        }
        let texture = match entries
            .iter()
            .find(|e| e.name == "Texture")
            .map(|e| &e.value)
        {
            Some(PropValue::Object(t)) if *t > 0 => resolve_texture_ref(
                pkg,
                package,
                *t,
                "ShadowMapTexture2D",
                tex_cache,
                &mut outcome.discovered_textures,
            )?,
            // Cooked `ShadowMap2D` exports with omitted or null (`0`) `Texture` occur in streaming
            // sublevels (e.g. `SouthernShelf_Px`); skip the empty shadow map without discarding
            // the component's valid baked lightmap.
            Some(PropValue::Object(0)) | None => continue,
            _ => return Err("a shadow map with an invalid texture reference".into()),
        };
        shadow = Some(ShadowMap {
            texture,
            uv_scale: vector2_of(&entries, "CoordinateScale").ok_or("no CoordinateScale")?,
            uv_bias: vector2_of(&entries, "CoordinateBias").ok_or("no CoordinateBias")?,
            shadow_factor: entries
                .iter()
                .find_map(|e| match (e.name.as_str(), &e.value) {
                    ("bIsShadowFactorTexture", PropValue::Bool(b)) => Some(*b),
                    _ => None,
                })
                .unwrap_or(true),
        });
    }
    let mut shadow_1d: Option<ShadowMap1D> = None;
    let mut other_shadow_1ds: Vec<ShadowMap1D> = Vec::new();
    for &r in &lod.shadow_vertex_buffers {
        let decoded = sm1d_map
            .get(&ExportKey { level, export: r })
            .cloned()
            .or_else(|| read_shadow_map_1d(pkg, r).ok());
        if let Some(sm1d) = decoded {
            if sun_guid.is_some_and(|g| sm1d.light_guid == g) && shadow_1d.is_none() {
                shadow_1d = Some(sm1d);
            } else {
                other_shadow_1ds.push(sm1d);
            }
        }
    }
    let occlusion = classify_sun_and_sky_occlusion(
        &irrelevant_lights,
        sun_guid,
        sky_guids,
        shadow.is_some(),
        shadow_1d.is_some(),
    );
    let override_colors = lod.override_colors.clone();
    Ok((
        ComponentLight {
            light_map,
            shadow,
            override_colors,
        },
        shadow_1d,
        other_shadow_1ds,
        occlusion,
    ))
}

/// The class name of export `index` (an export of a class the file imports or exports).
fn class_of(pkg: &Package, index: i32) -> Result<String, String> {
    if index <= 0 {
        return Err(format!("reference {index} is not an export"));
    }
    let object = pkg.object(index).map_err(|e| e.to_string())?;
    if object.class == 0 {
        return Ok("Class".into());
    }
    Ok(pkg
        .object(object.class)
        .map_err(|e| e.to_string())?
        .name
        .clone())
}

fn int_of(entries: &[PropEntry], name: &str) -> Option<i32> {
    entries
        .iter()
        .find_map(|e| match (e.name.as_str(), &e.value) {
            (n, PropValue::Int(i)) if n == name => Some(*i),
            _ => None,
        })
}

fn struct_fields<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a [PropEntry]> {
    entries
        .iter()
        .find_map(|e| match (e.name.as_str(), &e.value) {
            (n, PropValue::Struct { fields, .. }) if n == name => Some(fields.as_slice()),
            _ => None,
        })
}

fn float_of(entries: &[PropEntry], name: &str) -> Option<f32> {
    entries
        .iter()
        .find_map(|e| match (e.name.as_str(), &e.value) {
            (n, PropValue::Float(f)) if n == name => Some(*f),
            _ => None,
        })
}

/// A `Vector2D` struct property's (X, Y), rejecting non-finite floats.
fn vector2_of(entries: &[PropEntry], name: &str) -> Option<[f32; 2]> {
    let f = struct_fields(entries, name)?;
    let x = float_of(f, "X")?;
    let y = float_of(f, "Y")?;
    (x.is_finite() && y.is_finite()).then_some([x, y])
}

/// A `Guid` struct property's (A, B, C, D).
pub fn guid_of(entries: &[PropEntry], name: &str) -> Option<[i32; 4]> {
    let f = struct_fields(entries, name)?;
    Some([
        int_of(f, "A")?,
        int_of(f, "B")?,
        int_of(f, "C")?,
        int_of(f, "D")?,
    ])
}

/// Extracts all `(A, B, C, D)` `Guid` entries from a component's `IrrelevantLights` array property.
///
/// Accepts both typed `PropValue::Array` of `Guid` structs (decoded via [`IrrelevantLightsTyper`])
/// and undecoded 16-byte-aligned `PropValue::Raw` buffers (when read with [`NoArrayTypes`]).
pub fn irrelevant_lights_of(entries: &[PropEntry]) -> Vec<[i32; 4]> {
    let mut out = Vec::new();
    for entry in entries {
        if entry.name != "IrrelevantLights" {
            continue;
        }
        match &entry.value {
            PropValue::Array(items) => {
                for item in items {
                    if let PropValue::Struct { fields, .. } = item
                        && let (Some(a), Some(b), Some(c), Some(d)) = (
                            int_of(fields, "A"),
                            int_of(fields, "B"),
                            int_of(fields, "C"),
                            int_of(fields, "D"),
                        )
                    {
                        out.push([a, b, c, d]);
                    }
                }
            }
            PropValue::Raw(bytes) if bytes.len() % 16 == 0 => {
                for chunk in bytes.chunks_exact(16) {
                    let a = i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                    let b = i32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
                    let c = i32::from_le_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]);
                    let d = i32::from_le_bytes([chunk[12], chunk[13], chunk[14], chunk[15]]);
                    out.push([a, b, c, d]);
                }
            }
            _ => {}
        }
    }
    out
}

/// Returns `true` when `entries` carries an `IrrelevantLights` GUID matching `sun_guid`.
pub fn is_sun_irrelevant(entries: &[PropEntry], sun_guid: Option<[i32; 4]>) -> bool {
    sun_guid.is_some_and(|g| irrelevant_lights_of(entries).contains(&g))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod l6_7_tests {
    use super::*;

    fn build_tail_with_override_colors(colors: &[[u8; 4]], flag: u8, stride: i32, header_n: i32, element: i32) -> Vec<u8> {
        let mut bytes = Vec::new();
        // 1 LOD, 0 shadow_maps, 0 shadow_vertex_buffers, light_map type 0 (None)
        bytes.extend_from_slice(&1i32.to_le_bytes());
        bytes.extend_from_slice(&0i32.to_le_bytes());
        bytes.extend_from_slice(&0i32.to_le_bytes());
        bytes.extend_from_slice(&0i32.to_le_bytes());
        bytes.push(flag);
        if flag == 1 {
            bytes.extend_from_slice(&stride.to_le_bytes());
            bytes.extend_from_slice(&header_n.to_le_bytes());
            bytes.extend_from_slice(&element.to_le_bytes());
            bytes.extend_from_slice(&(colors.len() as i32).to_le_bytes());
            for c in colors {
                bytes.extend_from_slice(c);
            }
        }
        bytes
    }

    #[test]
    fn override_vertex_colors_round_trip_preserves_exact_bgra_bytes() {
        let want = vec![[10, 20, 30, 255], [40, 50, 60, 128], [70, 80, 90, 0]];
        let bytes = build_tail_with_override_colors(&want, 1, 4, 3, 4);
        let lods = parse_lods(&bytes, 0).unwrap();
        assert_eq!(lods.len(), 1);
        assert_eq!(lods[0].override_colors_count(), Some(3));
        assert_eq!(lods[0].override_colors, Some(want));

        let none_bytes = build_tail_with_override_colors(&[], 0, 4, 0, 4);
        let lods_none = parse_lods(&none_bytes, 0).unwrap();
        assert_eq!(lods_none[0].override_colors_count(), None);
        assert_eq!(lods_none[0].override_colors, None);
    }

    #[test]
    fn override_vertex_colors_rejects_truncated_and_malformed_streams() {
        let want = vec![[1, 2, 3, 4], [5, 6, 7, 8]];
        let mut truncated = build_tail_with_override_colors(&want, 1, 4, 2, 4);
        truncated.pop();
        assert!(parse_lods(&truncated, 0).is_err(), "truncated color array must be refused");

        let bad_stride = build_tail_with_override_colors(&want, 1, 8, 2, 4);
        assert!(parse_lods(&bad_stride, 0).is_err());

        let bad_element = build_tail_with_override_colors(&want, 1, 4, 2, 2);
        assert!(parse_lods(&bad_element, 0).is_err());

        let mismatched_count = build_tail_with_override_colors(&want, 1, 4, 3, 4);
        assert!(parse_lods(&mismatched_count, 0).is_err());

        let bad_flag = build_tail_with_override_colors(&[], 2, 4, 0, 4);
        assert!(parse_lods(&bad_flag, 0).is_err());

        let mut trailing = build_tail_with_override_colors(&want, 1, 4, 2, 4);
        trailing.push(0);
        assert!(parse_lods(&trailing, 0).is_err(), "unconsumed trailing byte must be refused");
    }

    #[test]
    fn irrelevant_lights_decodes_typed_and_raw_guids_and_matches_sun() {
        let sun = [0x11223344, 0x55667788, -0x12345678, 0x0badc0de];
        let other = [1, 2, 3, 4];
        let guid_struct = |g: [i32; 4]| PropValue::Struct {
            ty: "Guid".into(),
            fields: vec![
                PropEntry::new("A", 0, PropValue::Int(g[0]), None),
                PropEntry::new("B", 0, PropValue::Int(g[1]), None),
                PropEntry::new("C", 0, PropValue::Int(g[2]), None),
                PropEntry::new("D", 0, PropValue::Int(g[3]), None),
            ],
            start: 0,
        };
        let typed = vec![PropEntry::new(
            "IrrelevantLights",
            0,
            PropValue::Array(vec![guid_struct(other), guid_struct(sun)]),
            None,
        )];
        assert_eq!(irrelevant_lights_of(&typed), vec![other, sun]);
        assert!(is_sun_irrelevant(&typed, Some(sun)));
        assert!(!is_sun_irrelevant(&typed, Some([9, 9, 9, 9])));
        assert!(!is_sun_irrelevant(&typed, None));

        // Raw 16-byte little-endian GUID array fallback.
        let mut raw_bytes = Vec::new();
        for g in [other, sun] {
            for w in g {
                raw_bytes.extend_from_slice(&w.to_le_bytes());
            }
        }
        let raw = vec![PropEntry::new(
            "IrrelevantLights",
            0,
            PropValue::Raw(raw_bytes),
            None,
        )];
        assert_eq!(irrelevant_lights_of(&raw), vec![other, sun]);
        assert!(is_sun_irrelevant(&raw, Some(sun)));

        // Non-16-byte-aligned raw payload is ignored rather than guessed.
        let bad_raw = vec![PropEntry::new(
            "IrrelevantLights",
            0,
            PropValue::Raw(vec![0u8; 15]),
            None,
        )];
        assert!(irrelevant_lights_of(&bad_raw).is_empty());
        assert!(!is_sun_irrelevant(&bad_raw, Some(sun)));
    }

    #[test]
    fn irrelevant_lights_typer_scopes_to_top_level_property() {
        let root = props::StreamRoot::new("StaticMeshComponent", None);
        let top = ArrayScope::new("StaticMeshComponent", None, &[], &root);
        let nested_path = vec!["Outer".to_string()];
        let nested = ArrayScope::new("Outer", None, &nested_path, &root);

        assert_eq!(
            IrrelevantLightsTyper.element(&top, "IrrelevantLights"),
            Some(ElementType::Struct("Guid".into()))
        );
        assert_eq!(
            IrrelevantLightsTyper.element(&nested, "IrrelevantLights"),
            None
        );
        assert_eq!(IrrelevantLightsTyper.element(&top, "Materials"), None);
    }

    #[test]
    fn shadow_map_1d_tail_round_trips_and_rejects_malformed_bytes() {
        let samples = vec![0.0_f32, 0.25, 0.5, 1.0, 1.15];
        let guid: [i32; 4] = [-878806432, 1105740691, 1852789930, 1925150941];
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(samples.len() as i32).to_le_bytes());
        for &s in &samples {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        for &w in &guid {
            bytes.extend_from_slice(&w.to_le_bytes());
        }

        let decoded = parse_shadow_map_1d_tail(&bytes).expect("valid ShadowMap1D tail");
        assert_eq!(decoded.samples, samples);
        assert_eq!(decoded.light_guid, guid);

        // Truncated tail rejected.
        assert!(parse_shadow_map_1d_tail(&bytes[..bytes.len() - 1]).is_err());
        // Trailing byte rejected.
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(parse_shadow_map_1d_tail(&trailing).is_err());
        // Non-finite float rejected.
        let mut nan = bytes.clone();
        nan[4..8].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(parse_shadow_map_1d_tail(&nan).is_err());
        // Negative count rejected.
        let mut neg = bytes.clone();
        neg[0..4].copy_from_slice(&(-1i32).to_le_bytes());
        assert!(parse_shadow_map_1d_tail(&neg).is_err());
    }

    #[test]
    fn sdf_shadow_parameters_and_two_slot_lightmap_scales_match_bl2_spec() {
        // LightSourceAngle = 1.5 -> PenumbraSize = clamp(1.5 / 3.0, 0.001, 1.0) = 0.5, P_z = 8.0.
        let sdf = SdfShadowParameters::from_directional_light(1.5, 8.0);
        assert!((sdf.penumbra_size - 0.5).abs() < 1e-6);
        assert!((sdf.shadow_exponent - 8.0).abs() < 1e-6);
        assert!((sdf.p_y - 2.0).abs() < 1e-6);
        assert!((sdf.p_x - (-0.25)).abs() < 1e-6);
        // At d = 0.5, (d + P_x) * P_y = 0.5, vis = 0.5^8 = 1/256.
        assert!((sdf.evaluate(0.5) - (1.0 / 256.0)).abs() < 1e-6);
        assert_eq!(sdf.evaluate(0.0), 0.0);
        assert_eq!(sdf.evaluate(1.0), 1.0);

        // Clamping: angle = 0.0 -> min penumbra 0.001; angle = 10.0 -> max penumbra 1.0.
        assert_eq!(SdfShadowParameters::from_directional_light(0.0, 2.0).penumbra_size, MIN_PENUMBRA_SIZE);
        assert_eq!(SdfShadowParameters::from_directional_light(10.0, 2.0).penumbra_size, MAX_PENUMBRA_SIZE);

        // Extract from decoded LightmassSettings PropEntry struct.
        let entries = vec![PropEntry::new(
            "LightmassSettings",
            0,
            PropValue::Struct {
                ty: "LightmassDirectionalLightSettings".into(),
                fields: vec![
                    PropEntry::new("LightSourceAngle", 0, PropValue::Float(2.4), None),
                    PropEntry::new("ShadowExponent", 0, PropValue::Float(8.0), None),
                ],
                start: 0,
            },
            None,
        )];
        let parsed = sdf_params_from_light_entries(&entries);
        assert!((parsed.penumbra_size - 0.8).abs() < 1e-6);
        assert!((parsed.shadow_exponent - 8.0).abs() < 1e-6);

        // LightMap::active_scales & active_textures expose strictly slots 0..1 (no slot 2, no LightMapAdd).
        let lm = LightMap::Texture {
            textures: [Some("lm0".into()), Some("lm1".into()), None],
            scales: [[1.0; 3], [4.25; 3], [0.0; 3]],
            uv_scale: [0.5, 0.5],
            uv_bias: [0.0, 0.0],
        };
        assert_eq!(lm.active_scales(), [[1.0; 3], [4.25; 3]]);
        assert_eq!(lm.active_textures(), Some([Some("lm0"), Some("lm1")]));
    }

    #[test]
    #[ignore = "reads the installed game (OW_BL2_ROOT)"]
    fn w8_4_real_install_shadowmap1d_and_sdf_three_map_audit() {
        use crate::lighting::SceneLights;
        use crate::scene::SceneAssets;
        use ow_defs::identity::IdentityPolicy;
        use ow_object::heap::ObjectSpace;
        use std::path::PathBuf;

        let root = std::env::var_os("OW_BL2_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let install = crate::find_install(&root).expect("BL2 install");
        let mut total_sm1d = 0usize;
        let mut total_sun_sm1d = 0usize;
        for (map, expected_exp) in [
            ("Glacial_P", 8.0_f32),
            ("SouthernShelf_P", 8.0_f32),
            ("Sanctuary_P", 2.0_f32),
        ] {
            let mut defs = DefStore::open(
                install.cooked.clone(),
                IdentityPolicy::FirstInScanOrder,
                ow_core::ParityMode::Off,
            )
            .expect("DefStore");
            let mut space = ObjectSpace::new();
            let pkg = ow_core::PackageName::parse(map).unwrap();
            let scene = Scene::load(&mut defs, &mut space, &SceneAssets::new(install.cooked.clone()), &pkg)
                .expect("Scene::load");
            let lights = SceneLights::read(&mut defs, &mut space, &scene);
            let guid = lights.sun.as_ref().and_then(|s| s.light_guid);
            let baked = SceneLighting::read(&defs, &scene, guid);
            assert_eq!(
                baked.census.shadow_1d_refused, 0,
                "{map}: ShadowMap1D refusals: {:?}",
                baked.errors
            );
            assert!(
                (baked.sun_sdf_params.shadow_exponent - expected_exp).abs() < 1e-4,
                "{map}: expected ShadowExponent={expected_exp}, got {:?}",
                baked.sun_sdf_params
            );
            eprintln!(
                "W8-4 SHADOW AUDIT {map}: shadow_1d_decoded={} component_sun_sm1d={} shadow_vertex_buffers={} sdf={:?}",
                baked.census.shadow_1d_decoded,
                baked.census.shadow_1d_sun,
                baked.census.shadow_vertex_buffers,
                baked.sun_sdf_params
            );
            total_sm1d += baked.census.shadow_1d_decoded;
            total_sun_sm1d += baked.census.shadow_1d_sun;
        }
        eprintln!(
            "W8-4 SHADOW AUDIT TOTAL: total_sm1d={total_sm1d}, total_component_sun_sm1d={total_sun_sm1d}"
        );
        assert!(
            total_sm1d > 400,
            "expected > 400 ShadowMap1D instances decoded across Glacial_P/SouthernShelf_P/Sanctuary_P, got {total_sm1d}"
        );
    }
}
