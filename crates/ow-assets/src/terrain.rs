//! Owner: lane V2-TERRAIN-RENDER (Track V: Sanctuary Visuals Polish). UE3 `Engine.Terrain` and
//! `Engine.TerrainComponent` decoding and indexed world-space mesh construction: port of
//! `tools/terrain_decode.py` and the mesh/layer assembly side of `tools/prepare_terrain.py`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-07-14-visual-terrain-decode-and-draw.md` (and prior cooked
//! `WeightedMaterials` record `docs/decisions/2026-09/2026-09-22-03-terrain-layer-weights-read-from-the-cooked-weightedmaterials.md`).
//!
//! **What is decoded.**
//! - `Engine.Terrain` tags (actor prefix 26, typed with [`TerrainArrayTyper`]): `NumPatchesX` /
//!   `NumPatchesY` (and optional corroboration with `NumVerticesX` / `NumVerticesY`),
//!   `WeightmapTesselationLevel`, `Location`, `Rotation`, `DrawScale`, `DrawScale3D`, `Layers`,
//!   and `TerrainComponents`.
//! - `Engine.Terrain` native tail: the `u16` height grid (`local Z = (sample - 32768) / 128`,
//!   row-major +X/+Y), the per-sample `InfoData` byte grid (bit 0 = visibility hole, bit 1 =
//!   flipped quad diagonal), optional per-layer `AlphaMaps`, and optional cooked
//!   `WeightedMaterials` + `WeightedTextureMaps` arrays.
//! - `Engine.TerrainComponent` tags (component prefix 8), bounds-tree prefix, native vertex array
//!   and index strip validation against the actor's height grid and `InfoData` flags, leaf
//!   coverage validation, and padded component bounds corroboration.
//! - `Engine.TerrainLayerSetup` and `Engine.TerrainMaterial` layer metadata (`MappingScale`,
//!   `MappingPanU`, `MappingPanV`, `MappingRotation`, axis-aligned `LocalToMapping`, and diffuse
//!   texture path discovery through `MaterialInterface` tags).
//! - World-space indexed [`TerrainMesh`] generation in UE3 uu (Z-up, X forward, Y right) with
//!   smooth finite-difference normals, base patch UVs, and up to four normalized layer weights per
//!   vertex.
//!
//! **Verification status:** every decoded visual rule (flag semantics beyond strip corroboration,
//! multi-layer blend normalization, UV mapping and pan/rotation formulas, slope/noise filters,
//! lightmaps, and culling) remains **UNVERIFIED** in the running game; this module ports the
//! package-corroborated Python tools with strict bounds and finite-float checks.

use std::fmt;

use ow_core::num::sqrt_f64;
use ow_core::units::Rotator;
use ow_core::{DetMap, DetSet};
use ow_package::package::{Package, PackageError};
use ow_package::props::{
    self, ArrayScope, ArrayTyper, ElementType, PropEntry, PropError, PropValue,
};
use ow_package::reader::{ReadError, Reader};

use crate::placement::{Affine, Placement, fits_f32, to_f32};
use crate::texture::{AssetError, class_name};

/// Maximum samples accepted for any height or weight grid (`tools/terrain_decode.py`).
pub const MAX_SAMPLES: usize = 4_000_000;
/// Placed-actor property stream prefix for `Engine.Terrain`.
pub const TERRAIN_PREFIX: usize = 26;
/// Component property stream prefix for `Engine.TerrainComponent`.
pub const COMPONENT_PREFIX: usize = 8;
/// Ordinary object property stream prefix for `TerrainLayerSetup`, `TerrainMaterial`, and materials.
pub const ORDINARY_PREFIX: usize = 4;
/// Maximum cooked `WeightedMaterials` entries accepted per terrain actor (`tools/terrain_decode.py`).
pub const MAX_WEIGHTED_MATERIALS: usize = 64;
/// Maximum blended diffuse layers bound per terrain mesh vertex.
pub const MAX_BLEND_LAYERS: usize = 4;
/// Serialized size of one component bounds-tree node (`tools/terrain_decode.py`).
const COMPONENT_NODE_BYTES: usize = 37;
/// Per-record opaque stride in the component tail (`tools/terrain_decode.py`).
const OPAQUE_RECORD_STRIDE: usize = 14;
/// Opaque header block before the component vertex array (`tools/terrain_decode.py`).
const OPAQUE_BLOCK_BYTES: usize = 72;
/// Height-grid zero point (`local Z = (sample - 32768) / 128`).
pub const HEIGHT_MIDPOINT: f64 = 32768.0;
/// Height-grid vertical divisor (`local Z = (sample - 32768) / 128`).
pub const HEIGHT_SCALE: f64 = 128.0;
/// `Engine.Terrain` CDO (`Default__Terrain`) default `DrawScale3D` in UE3 uu per patch.
///
/// Corroborated to `0.0` uu error against cooked `TerrainComponent` root bounds on all 6 terrains
/// in `Glacial_P` and all 15 terrains in `SouthernShelf_P` that omit `DrawScale3D` in their actor
/// tags; full runtime transform semantics remain UNVERIFIED in the running game.
pub const DEFAULT_DRAW_SCALE3D: [f32; 3] = [256.0, 256.0, 256.0];
/// Maximum tolerated discrepancy (uu) between computed padded section bounds and component root bounds.
pub const BOUNDS_TOLERANCE_UU: f64 = 0.02;
/// InfoData flag bit 0: cell omitted as a visibility hole (corroborated by native index strip; full semantics UNVERIFIED).
pub const INFO_FLAG_HOLE: u8 = 1;
/// InfoData flag bit 1: cell diagonal flipped (corroborated by native index strip; full semantics UNVERIFIED).
pub const INFO_FLAG_FLIP_DIAGONAL: u8 = 2;

/// Diffuse parameter names checked when resolving a `MaterialInterface`'s diffuse texture,
/// ordered by priority (matching `tools/prepare_level.py` and `ow-host`'s `draw.rs`).
const DIFFUSE_PARAM_NAMES: [(&str, i32); 11] = [
    ("p_diffuse", 100),
    ("diffuse", 100),
    ("diffuse_a", 90),
    ("diffuse_b", 90),
    ("diffuse_c", 90),
    ("p_dif", 90),
    ("dif", 90),
    ("ad_diff", 90),
    ("tex_diff", 90),
    ("diff_texture", 80),
    ("p_snowdiffuse", 50),
];

/// Zero-allocation [`ArrayTyper`] covering `tools/terrain-arrays.schema`, cooked `DecoLayers`
/// (`TerrainDecoLayer`, `TerrainDecoration`, `TerrainDecorationInstance`), `MeshComponentFactory`
/// materials, and material array properties needed to inspect layer diffuse textures.
#[derive(Debug, Clone, Copy, Default)]
pub struct TerrainArrayTyper;

impl ArrayTyper for TerrainArrayTyper {
    fn element(&self, scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        match property {
            "Layers" => Some(ElementType::Struct("TerrainLayer".to_string())),
            "DecoLayers" => Some(ElementType::Struct("TerrainDecoLayer".to_string())),
            "Decorations" => Some(ElementType::Struct("TerrainDecoration".to_string())),
            "Instances" if scope.owner == "TerrainDecoration" => {
                Some(ElementType::Struct("TerrainDecorationInstance".to_string()))
            }
            "TerrainComponents" => Some(ElementType::Object),
            "Materials"
                if scope.owner == "MeshComponentFactory"
                    || scope.owner == "StaticMeshComponentFactory" =>
            {
                Some(ElementType::Object)
            }
            "Materials" => Some(ElementType::Struct("TerrainFilteredMaterial".to_string())),
            "TextureParameterValues" => {
                Some(ElementType::Struct("TextureParameterValue".to_string()))
            }
            "Expressions" => Some(ElementType::Object),
            _ => None,
        }
    }
}

/// Typed errors returned when decoding terrain packages or constructing terrain meshes.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum TerrainError {
    Package(PackageError),
    Props(PropError),
    Read(ReadError),
    Asset(AssetError),
    WrongClass {
        expected: &'static str,
        found: String,
    },
    InvalidDimensions {
        patches_x: i32,
        patches_y: i32,
    },
    VertexCountMismatch {
        axis: &'static str,
        expected: i32,
        found: i32,
    },
    SampleBudgetExceeded {
        samples: usize,
        limit: usize,
    },
    TruncatedPayload {
        what: &'static str,
    },
    CountMismatch {
        what: &'static str,
        expected: usize,
        found: usize,
    },
    NonFiniteTransform,
    InvalidTessellation(i32),
    InvalidComponentNode {
        index: usize,
        reason: &'static str,
    },
    InvalidSection {
        x0: i32,
        y0: i32,
        sx: i32,
        sy: i32,
    },
    SectionOutOfBounds,
    UnsupportedRecordArray,
    SelfReferenceMismatch {
        expected: i32,
        found: i32,
    },
    VertexArrayHeaderMismatch,
    VertexHeightMismatch {
        vertex: usize,
    },
    UnsupportedIndexStrip,
    IndexOutOfRange {
        index: u16,
        vertex_count: usize,
    },
    StripTriangleSpan,
    HoleCellCovered {
        x: usize,
        y: usize,
    },
    CellTriangulationMismatch {
        x: usize,
        y: usize,
    },
    ExtraStripCells,
    LeafCoverageMismatch(&'static str),
    BoundsValidationFailed(&'static str),
    OverlappingComponents,
    IncompleteComponentTiling {
        covered: usize,
        expected: usize,
    },
    WeightmapVerificationFailed(&'static str),
    NonFiniteVertex,
    EmptyMesh,
}

impl fmt::Display for TerrainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TerrainError::Package(e) => write!(f, "{e}"),
            TerrainError::Props(e) => write!(f, "{e}"),
            TerrainError::Read(e) => write!(f, "{e}"),
            TerrainError::Asset(e) => write!(f, "{e}"),
            TerrainError::WrongClass { expected, found } => {
                write!(f, "expected {expected} export, found {found}")
            }
            TerrainError::InvalidDimensions {
                patches_x,
                patches_y,
            } => write!(
                f,
                "invalid terrain patch dimensions ({patches_x} x {patches_y})"
            ),
            TerrainError::VertexCountMismatch {
                axis,
                expected,
                found,
            } => write!(
                f,
                "terrain NumVertices{axis} ({found}) disagrees with NumPatches{axis} + 1 ({expected})"
            ),
            TerrainError::SampleBudgetExceeded { samples, limit } => {
                write!(f, "terrain sample count {samples} exceeds budget {limit}")
            }
            TerrainError::TruncatedPayload { what } => {
                write!(f, "truncated terrain payload while reading {what}")
            }
            TerrainError::CountMismatch {
                what,
                expected,
                found,
            } => write!(
                f,
                "terrain {what} count mismatch: expected {expected}, found {found}"
            ),
            TerrainError::NonFiniteTransform => {
                write!(f, "non-finite terrain actor transform")
            }
            TerrainError::InvalidTessellation(level) => {
                write!(f, "invalid weightmap tessellation level {level}")
            }
            TerrainError::InvalidComponentNode { index, reason } => {
                write!(f, "invalid terrain component node {index}: {reason}")
            }
            TerrainError::InvalidSection { x0, y0, sx, sy } => {
                write!(f, "invalid terrain component section ({x0}, {y0}, {sx}, {sy})")
            }
            TerrainError::SectionOutOfBounds => {
                write!(f, "terrain component section exceeds parent height grid")
            }
            TerrainError::UnsupportedRecordArray => {
                write!(f, "unsupported terrain component record array")
            }
            TerrainError::SelfReferenceMismatch { expected, found } => write!(
                f,
                "terrain component block self-reference mismatch: expected {expected}, found {found}"
            ),
            TerrainError::VertexArrayHeaderMismatch => {
                write!(f, "terrain component vertex array header does not match section grid")
            }
            TerrainError::VertexHeightMismatch { vertex } => {
                write!(f, "terrain component vertex {vertex} disagrees with terrain height grid")
            }
            TerrainError::UnsupportedIndexStrip => {
                write!(f, "unsupported or truncated terrain component index strip")
            }
            TerrainError::IndexOutOfRange {
                index,
                vertex_count,
            } => write!(
                f,
                "terrain component strip index {index} out of range (vertex count {vertex_count})"
            ),
            TerrainError::StripTriangleSpan => {
                write!(f, "terrain component strip triangle spans more than one cell")
            }
            TerrainError::HoleCellCovered { x, y } => {
                write!(f, "terrain strip covers hole cell ({x}, {y})")
            }
            TerrainError::CellTriangulationMismatch { x, y } => {
                write!(f, "terrain strip triangulation disagrees with InfoData at cell ({x}, {y})")
            }
            TerrainError::ExtraStripCells => {
                write!(f, "terrain strip covers cells outside component section")
            }
            TerrainError::LeafCoverageMismatch(reason) => {
                write!(f, "terrain leaf coverage mismatch: {reason}")
            }
            TerrainError::BoundsValidationFailed(reason) => {
                write!(f, "terrain component bounds validation failed: {reason}")
            }
            TerrainError::OverlappingComponents => {
                write!(f, "terrain components overlap on patch grid")
            }
            TerrainError::IncompleteComponentTiling { covered, expected } => write!(
                f,
                "terrain components cover {covered} cells, expected {expected}"
            ),
            TerrainError::WeightmapVerificationFailed(reason) => {
                write!(f, "terrain weightmap verification failed: {reason}")
            }
            TerrainError::NonFiniteVertex => {
                write!(f, "non-finite terrain vertex coordinate, normal, UV, or weight")
            }
            TerrainError::EmptyMesh => write!(f, "terrain mesh produced no visible triangles"),
        }
    }
}

impl std::error::Error for TerrainError {}

impl From<PackageError> for TerrainError {
    fn from(e: PackageError) -> Self {
        TerrainError::Package(e)
    }
}

impl From<PropError> for TerrainError {
    fn from(e: PropError) -> Self {
        TerrainError::Props(e)
    }
}

impl From<ReadError> for TerrainError {
    fn from(e: ReadError) -> Self {
        TerrainError::Read(e)
    }
}

impl From<AssetError> for TerrainError {
    fn from(e: AssetError) -> Self {
        TerrainError::Asset(e)
    }
}

/// Serialized actor transform of an `Engine.Terrain` export.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainActorTransform {
    pub location: [f32; 3],
    pub rotation: Rotator,
    pub draw_scale: f32,
    pub draw_scale3d: [f32; 3],
}

impl Default for TerrainActorTransform {
    fn default() -> Self {
        TerrainActorTransform {
            location: [0.0; 3],
            rotation: Rotator::default(),
            draw_scale: 1.0,
            draw_scale3d: DEFAULT_DRAW_SCALE3D,
        }
    }
}

impl TerrainActorTransform {
    /// Combined per-axis scale (`DrawScale3D * DrawScale`), checked finite.
    pub fn effective_scale(&self) -> Result<[f64; 3], TerrainError> {
        let s = [
            f64::from(self.draw_scale3d[0]) * f64::from(self.draw_scale),
            f64::from(self.draw_scale3d[1]) * f64::from(self.draw_scale),
            f64::from(self.draw_scale3d[2]) * f64::from(self.draw_scale),
        ];
        if s.iter().all(|&v| fits_f32(v)) {
            Ok(s)
        } else {
            Err(TerrainError::NonFiniteTransform)
        }
    }

    /// UE3 affine transform in double precision, validated finite.
    pub fn affine(&self) -> Result<Affine, TerrainError> {
        let placement = Placement::new(
            self.location,
            self.rotation,
            self.draw_scale,
            self.draw_scale3d,
        );
        placement.affine().ok_or(TerrainError::NonFiniteTransform)
    }
}

/// One layer entry from `Engine.Terrain`'s `Layers` tagged array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerrainLayerDecl {
    pub name: String,
    /// Package-relative reference to `Engine.TerrainLayerSetup` (0 if none).
    pub setup_ref: i32,
    /// Index into the optional `AlphaMaps` sequence (-1 if absent).
    pub alpha_map_index: i32,
    pub hidden: bool,
}

/// One serialized `TerrainDecorationInstance` tag entry inside `TerrainDecoration.Instances`, if present.
///
/// Property names match `Engine.upk` (`Terrain.TerrainDecorationInstance`); runtime placement rules
/// remain **UNVERIFIED** against the running game.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainDecorationInstanceDecl {
    /// Package-relative component reference (`Component`, 0 if none).
    pub component_ref: i32,
    /// Patch-space X coordinate (`X`).
    pub x: f32,
    /// Patch-space Y coordinate (`Y`).
    pub y: f32,
    /// Uniform scale multiplier (`Scale`, defaults to `1.0`).
    pub scale: f32,
    /// UE3 rotator yaw units (`Yaw`).
    pub yaw: i32,
}

/// One decoration mesh rule inside a cooked [`TerrainDecoLayer`]'s `Decorations` array.
///
/// Decoded strictly from named UE3 `Property` tags (`Engine.upk` `Terrain.TerrainDecoration` and
/// `StaticMeshComponentFactory.StaticMesh`); runtime clutter placement/filtering rules remain
/// **UNVERIFIED** against the running game.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainDecoration {
    /// Package-relative `Factory` object reference (e.g. `StaticMeshComponentFactory`, 0 if none).
    pub factory_ref: i32,
    /// Package-relative object path of `factory_ref`, if resolvable within the owning package.
    pub factory_path: Option<String>,
    /// Package-relative `StaticMesh` object reference (resolved from `Factory.StaticMesh` or a direct
    /// `StaticMesh` tag / `StaticMesh` factory reference; 0 if none).
    pub static_mesh_ref: i32,
    /// Resolved `StaticMesh` object path, if available.
    pub static_mesh_path: Option<String>,
    /// Minimum uniform scale (`MinScale`, UE3 default `1.0`, guaranteed finite and `> 0.0`).
    pub min_scale: f32,
    /// Maximum uniform scale (`MaxScale`, guaranteed finite and `>= min_scale`).
    pub max_scale: f32,
    /// Clutter spawn density per terrain patch (`Density`, UE3 default `0.01`, clamped `>= 0.0`).
    pub density: f32,
    /// Surface-normal alignment blend in `[0.0, 1.0]` (`SlopeRotationBlend`, UE3 default `0.0`).
    pub slope_rotation_blend: f32,
    /// Deterministic placement seed (`RandSeed`, UE3 default `0`).
    pub rand_seed: i32,
    /// Optional serialized `TerrainDecorationInstance` tags from `Instances`, if present.
    pub cooked_instances: Vec<TerrainDecorationInstanceDecl>,
}

/// One clutter decoration layer decoded from `Engine.Terrain`'s `DecoLayers` tagged array.
///
/// Decoded strictly from named UE3 `Property` tags (`Engine.upk` `Terrain.TerrainDecoLayer`);
/// runtime clutter density and rendering rules remain **UNVERIFIED** against the running game.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainDecoLayer {
    pub name: String,
    /// Index into [`DecodedTerrain::alpha_maps`] (`AlphaMapIndex`, `-1` if absent).
    pub alpha_map_index: i32,
    pub decorations: Vec<TerrainDecoration>,
}

/// One deterministically sampled terrain clutter mesh placement grounded on a [`DecodedTerrain`]
/// surface (**UNVERIFIED** clean-room host sampler approximation).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainDecoInstance {
    /// Index into [`DecodedTerrain::deco_layers`].
    pub deco_layer_index: usize,
    /// Index into [`TerrainDecoLayer::decorations`].
    pub decoration_index: usize,
    /// Package-relative `Factory` reference from the source [`TerrainDecoration`].
    pub factory_ref: i32,
    /// Package-relative `StaticMesh` reference from the source [`TerrainDecoration`].
    pub static_mesh_ref: i32,
    /// Resolved `StaticMesh` object path, if known.
    pub static_mesh_path: Option<String>,
    /// Grounded world-space position on the terrain surface in UE3 uu (Z-up, X forward, Y right).
    pub position: [f32; 3],
    /// Smooth unit terrain surface normal in UE3 world space at `position`.
    pub surface_normal: [f32; 3],
    /// Unit up-axis blended between world `+Z` and `surface_normal` by `slope_rotation_blend`.
    pub aligned_up: [f32; 3],
    /// Deterministic yaw rotation in radians in `[0, TAU)`.
    pub yaw_rad: f32,
    /// Deterministic uniform scale in `[min_scale, max_scale]`.
    pub scale: f32,
    /// Sampled `AlphaMap` weight in `(0.0, 1.0]` (`1.0` when no `AlphaMap` constrains the layer).
    pub alpha_weight: f32,
}

/// Optional per-layer byte arrays immediately after `InfoData` (`tools/terrain_decode.py` `decode_alpha_maps`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedAlphaMaps {
    pub maps: Vec<Vec<u8>>,
    pub weight_width: usize,
    pub weight_height: usize,
    /// Payload-relative byte offset immediately after the alpha maps.
    pub end_offset: usize,
}

/// One cooked entry in `WeightedMaterials`, paired with its `WeightedTextureMaps` reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeightedMaterialEntry {
    pub data: Vec<u8>,
    pub size_x: usize,
    pub size_y: usize,
    pub owner: i32,
    /// Package-relative reference to `Engine.TerrainMaterial`.
    pub terrain_material: i32,
    /// Package-relative export reference to `Engine.TerrainWeightMapTexture`.
    pub weightmap_texture: i32,
}

/// Cooked per-layer weight arrays and paired weightmap texture references
/// (`tools/terrain_decode.py` `decode_weighted_materials`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedWeightedMaterials {
    pub entries: Vec<WeightedMaterialEntry>,
    /// Payload-relative byte offset immediately after `WeightedTextureMaps`.
    pub end_offset: usize,
}

/// Decoded `Engine.Terrain` export: height grid, visibility/diagonal flags, transform, layers,
/// component list, and optional `AlphaMaps` / cooked `WeightedMaterials`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedTerrain {
    pub export_index: i32,
    pub path: String,
    pub patches_x: usize,
    pub patches_y: usize,
    /// Vertex grid width (`patches_x + 1`).
    pub width: usize,
    /// Vertex grid height (`patches_y + 1`).
    pub height: usize,
    pub weightmap_tessellation: usize,
    /// Weight grid width (`patches_x * weightmap_tessellation + 1`).
    pub weight_width: usize,
    /// Weight grid height (`patches_y * weightmap_tessellation + 1`).
    pub weight_height: usize,
    /// Row-major `width * height` u16 height samples (`local Z = (sample - 32768) / 128`).
    pub heights: Vec<u16>,
    /// Row-major `width * height` `InfoData` bytes (bit 0 = hole, bit 1 = flipped diagonal).
    pub info_data: Vec<u8>,
    pub transform: TerrainActorTransform,
    pub layers: Vec<TerrainLayerDecl>,
    /// Cooked `Engine.Terrain.DecoLayers` clutter rules (empty when absent from actor tags).
    pub deco_layers: Vec<TerrainDecoLayer>,
    /// Package-relative references to `Engine.TerrainComponent` exports.
    pub components: Vec<i32>,
    /// Cooked `Engine.Terrain` shadow-casting state (`bCastShadow && bCastDynamicShadow`,
    /// both defaulting to `true` when omitted per UE3's `PrimitiveComponent` CDO defaults).
    pub cast_dynamic_shadow: bool,
    pub alpha_maps: Option<DecodedAlphaMaps>,
    pub weighted_materials: Option<DecodedWeightedMaterials>,
    /// Payload-relative start of the remaining unparsed tail.
    pub opaque_tail_offset: usize,
    /// Remaining unparsed bytes in the export payload.
    pub opaque_tail_bytes: usize,
}

impl DecodedTerrain {
    /// Local Z in patch units for vertex `(x, y)` (`(sample - 32768) / 128`).
    pub fn local_z(&self, x: usize, y: usize) -> Option<f64> {
        let idx = y.checked_mul(self.width)?.checked_add(x)?;
        let sample = *self.heights.get(idx)?;
        Some((f64::from(sample) - HEIGHT_MIDPOINT) / HEIGHT_SCALE)
    }

    /// `InfoData` byte for cell/vertex `(x, y)`.
    pub fn info_at(&self, x: usize, y: usize) -> Option<u8> {
        let idx = y.checked_mul(self.width)?.checked_add(x)?;
        self.info_data.get(idx).copied()
    }

    /// Returns the cooked `DecoLayers` clutter descriptors decoded from actor property tags.
    pub fn deco_layers(&self) -> &[TerrainDecoLayer] {
        &self.deco_layers
    }

    /// Evaluates the exact terrain triangle surface height and smooth unit surface normal in UE3
    /// world space (uu) at fractional patch coordinates `(patch_x, patch_y)`.
    ///
    /// Returns `None` if `(patch_x, patch_y)` is non-finite, out of bounds, lies inside a visibility
    /// hole (`INFO_FLAG_HOLE`), or the terrain transform is non-finite.
    pub fn sample_surface_at_patch(&self, patch_x: f64, patch_y: f64) -> Option<([f32; 3], [f32; 3])> {
        let affine = self.transform.affine().ok()?;
        self.sample_surface_at_patch_with_affine(&affine, patch_x, patch_y)
    }

    fn sample_surface_at_patch_with_affine(
        &self,
        affine: &Affine,
        patch_x: f64,
        patch_y: f64,
    ) -> Option<([f32; 3], [f32; 3])> {
        if !patch_x.is_finite()
            || !patch_y.is_finite()
            || self.patches_x == 0
            || self.patches_y == 0
            || patch_x < 0.0
            || patch_y < 0.0
            || patch_x > self.patches_x as f64
            || patch_y > self.patches_y as f64
        {
            return None;
        }
        let cx = (patch_x.floor() as usize).min(self.patches_x - 1);
        let cy = (patch_y.floor() as usize).min(self.patches_y - 1);
        let flag = self.info_at(cx, cy)?;
        if flag & INFO_FLAG_HOLE != 0 {
            return None;
        }
        let fx = (patch_x - cx as f64).clamp(0.0, 1.0);
        let fy = (patch_y - cy as f64).clamp(0.0, 1.0);
        let h_a = self.local_z(cx, cy)?;
        let h_b = self.local_z(cx + 1, cy)?;
        let h_c = self.local_z(cx, cy + 1)?;
        let h_d = self.local_z(cx + 1, cy + 1)?;

        // Match `cell_triangles` exact diagonal split so clutter sits directly on the rendered mesh.
        let flipped = flag & INFO_FLAG_FLIP_DIAGONAL != 0;
        let local_z = if flipped {
            if fx + fy <= 1.0 {
                h_a + (h_b - h_a) * fx + (h_c - h_a) * fy
            } else {
                h_d + (h_c - h_d) * (1.0 - fx) + (h_b - h_d) * (1.0 - fy)
            }
        } else if fx <= fy {
            h_a + (h_c - h_a) * fy + (h_d - h_c) * fx
        } else {
            h_a + (h_b - h_a) * fx + (h_d - h_b) * fy
        };

        let wp = affine.point([patch_x, patch_y, local_z]);
        let pos = [to_f32(wp[0]), to_f32(wp[1]), to_f32(wp[2])];
        if !pos.iter().all(|v| v.is_finite()) {
            return None;
        }

        // Smooth bilinear blend of corner vertex world normals, normalized through `sqrt_f64`.
        let na = vertex_world_normal(self, affine, cx, cy);
        let nb = vertex_world_normal(self, affine, cx + 1, cy);
        let nc = vertex_world_normal(self, affine, cx, cy + 1);
        let nd = vertex_world_normal(self, affine, cx + 1, cy + 1);
        let w00 = (1.0 - fx) * (1.0 - fy);
        let w10 = fx * (1.0 - fy);
        let w01 = (1.0 - fx) * fy;
        let w11 = fx * fy;
        let nx = f64::from(na[0]) * w00
            + f64::from(nb[0]) * w10
            + f64::from(nc[0]) * w01
            + f64::from(nd[0]) * w11;
        let ny = f64::from(na[1]) * w00
            + f64::from(nb[1]) * w10
            + f64::from(nc[1]) * w01
            + f64::from(nd[1]) * w11;
        let nz = f64::from(na[2]) * w00
            + f64::from(nb[2]) * w10
            + f64::from(nc[2]) * w01
            + f64::from(nd[2]) * w11;
        let len = sqrt_f64(nx * nx + ny * ny + nz * nz);
        let normal = if len.is_finite() && len > 1e-12 {
            [to_f32(nx / len), to_f32(ny / len), to_f32(nz / len)]
        } else {
            [0.0, 0.0, 1.0]
        };
        if !normal.iter().all(|v| v.is_finite()) {
            return None;
        }
        Some((pos, normal))
    }

    /// Bilinearly samples `alpha_maps[alpha_map_index]` in `[0.0, 1.0]` at patch coordinates
    /// `(patch_x, patch_y)`.
    ///
    /// Returns `1.0` when `alpha_map_index < 0` or `self.alpha_maps` is absent (unmasked layer), and
    /// `0.0` when `self.alpha_maps` is present but `alpha_map_index` is out of range or coordinates
    /// are non-finite.
    pub fn sample_alpha_weight(&self, alpha_map_index: i32, patch_x: f64, patch_y: f64) -> f32 {
        if !patch_x.is_finite() || !patch_y.is_finite() {
            return 0.0;
        }
        if alpha_map_index < 0 {
            return 1.0;
        }
        let Some(ref alpha) = self.alpha_maps else {
            return 1.0;
        };
        let Ok(idx) = usize::try_from(alpha_map_index) else {
            return 0.0;
        };
        let Some(map) = alpha.maps.get(idx) else {
            return 0.0;
        };
        let ww = alpha.weight_width;
        let wh = alpha.weight_height;
        let Some(expected_len) = ww.checked_mul(wh) else {
            return 0.0;
        };
        if ww == 0 || wh == 0 || map.len() != expected_len {
            return 0.0;
        }
        let tess = self.weightmap_tessellation.max(1) as f64;
        let gx = (patch_x * tess).clamp(0.0, (ww - 1) as f64);
        let gy = (patch_y * tess).clamp(0.0, (wh - 1) as f64);
        let x0 = (gx.floor() as usize).min(ww - 1);
        let y0 = (gy.floor() as usize).min(wh - 1);
        let x1 = (x0 + 1).min(ww - 1);
        let y1 = (y0 + 1).min(wh - 1);
        let fx = gx - x0 as f64;
        let fy = gy - y0 as f64;
        let sample_at = |sx: usize, sy: usize| -> Option<f64> {
            let idx = sy.checked_mul(ww)?.checked_add(sx)?;
            map.get(idx).map(|&b| f64::from(b) / 255.0)
        };
        let (Some(s00), Some(s10), Some(s01), Some(s11)) = (
            sample_at(x0, y0),
            sample_at(x1, y0),
            sample_at(x0, y1),
            sample_at(x1, y1),
        ) else {
            return 0.0;
        };
        let val = ((1.0 - fy) * ((1.0 - fx) * s00 + fx * s10)
            + fy * ((1.0 - fx) * s01 + fx * s11))
            .clamp(0.0, 1.0);
        to_f32(val)
    }

    /// Deterministically samples grounded clutter instances across [`Self::deco_layers`] up to
    /// `max_instances`, evaluating exact terrain height, smooth surface normal, slope-aligned up axis,
    /// and `AlphaMap` weights when present (**UNVERIFIED** host clutter sampler).
    ///
    /// Never hardcodes map coordinates, strictly skips visibility holes (`INFO_FLAG_HOLE`), and uses
    /// a coprime patch-cell visitation stride so capped samples distribute evenly across the terrain.
    pub fn sample_deco_instances(&self, max_instances: usize) -> Vec<TerrainDecoInstance> {
        if max_instances == 0
            || self.deco_layers.is_empty()
            || self.patches_x == 0
            || self.patches_y == 0
        {
            return Vec::new();
        }
        let Ok(affine) = self.transform.affine() else {
            return Vec::new();
        };
        let Some(total_cells) = self.patches_x.checked_mul(self.patches_y) else {
            return Vec::new();
        };
        if total_cells == 0 {
            return Vec::new();
        }

        // Count active decorations so multiple deco layers share `max_instances` fairly.
        let mut active_decs = 0usize;
        for layer in &self.deco_layers {
            for dec in &layer.decorations {
                if !dec.cooked_instances.is_empty() || (dec.density.is_finite() && dec.density > 0.0)
                {
                    active_decs += 1;
                }
            }
        }
        if active_decs == 0 {
            return Vec::new();
        }

        let stride = coprime_stride(total_cells);
        let mut out = Vec::with_capacity(max_instances.min(256));
        let mut remaining_decs = active_decs;

        for (deco_layer_index, layer) in self.deco_layers.iter().enumerate() {
            for (decoration_index, dec) in layer.decorations.iter().enumerate() {
                if out.len() >= max_instances {
                    return out;
                }
                let is_active = !dec.cooked_instances.is_empty()
                    || (dec.density.is_finite() && dec.density > 0.0);
                if !is_active {
                    continue;
                }
                let remaining_total = max_instances.saturating_sub(out.len());
                let dec_budget = remaining_total.div_ceil(remaining_decs.max(1));
                remaining_decs = remaining_decs.saturating_sub(1);
                let dec_limit = out.len().saturating_add(dec_budget).min(max_instances);

                // 1. Prefer serialized `TerrainDecorationInstance` coordinates if cooked tags provided them.
                if !dec.cooked_instances.is_empty() {
                    for inst in &dec.cooked_instances {
                        if out.len() >= dec_limit {
                            break;
                        }
                        let px = f64::from(inst.x);
                        let py = f64::from(inst.y);
                        let alpha_weight = self.sample_alpha_weight(layer.alpha_map_index, px, py);
                        if alpha_weight <= 0.01 {
                            continue;
                        }
                        let Some((position, surface_normal)) =
                            self.sample_surface_at_patch_with_affine(&affine, px, py)
                        else {
                            continue;
                        };
                        let aligned_up =
                            blend_slope_up(surface_normal, dec.slope_rotation_blend);
                        let yaw_rad = to_f32(
                            (f64::from(inst.yaw).rem_euclid(65_536.0) / 65_536.0)
                                * std::f64::consts::TAU,
                        );
                        let scale = if inst.scale.is_finite() && inst.scale > 0.0 {
                            inst.scale
                        } else {
                            dec.min_scale
                        };
                        if !yaw_rad.is_finite()
                            || !scale.is_finite()
                            || !aligned_up.iter().all(|v| v.is_finite())
                        {
                            continue;
                        }
                        out.push(TerrainDecoInstance {
                            deco_layer_index,
                            decoration_index,
                            factory_ref: dec.factory_ref,
                            static_mesh_ref: dec.static_mesh_ref,
                            static_mesh_path: dec.static_mesh_path.clone(),
                            position,
                            surface_normal,
                            aligned_up,
                            yaw_rad,
                            scale,
                            alpha_weight,
                        });
                    }
                    continue;
                }

                // 2. Deterministic jittered grid placement across non-hole cells in coprime order.
                let base_seed = (dec.rand_seed as u32)
                    .wrapping_add((deco_layer_index as u32).wrapping_mul(0x9E37_79B9))
                    .wrapping_add((decoration_index as u32).wrapping_mul(0x85EB_CA6B))
                    .wrapping_add(0xD3C0_1A73);
                let density_clamped = f64::from(dec.density.clamp(0.0, 16.0));
                let scale_span = f64::from((dec.max_scale - dec.min_scale).max(0.0));

                for step_k in 0..total_cells {
                    if out.len() >= dec_limit {
                        break;
                    }
                    let cell_idx = (step_k.wrapping_mul(stride)) % total_cells;
                    let cx = cell_idx % self.patches_x;
                    let cy = cell_idx / self.patches_x;
                    if self.info_at(cx, cy).is_none_or(|f| f & INFO_FLAG_HOLE != 0) {
                        continue;
                    }
                    let center_weight = self.sample_alpha_weight(
                        layer.alpha_map_index,
                        cx as f64 + 0.5,
                        cy as f64 + 0.5,
                    );
                    if center_weight <= 0.01 {
                        continue;
                    }
                    let expected = density_clamped * f64::from(center_weight);
                    let whole = expected.floor() as usize;
                    let frac = expected - (whole as f64);
                    let prob = deco_hash_unit(base_seed, cell_idx as u32, 0);
                    let spawn_n = whole + usize::from(prob < frac);

                    for slot in 0..spawn_n {
                        if out.len() >= dec_limit {
                            break;
                        }
                        let salt_base = ((slot as u32).wrapping_add(1)).wrapping_mul(17);
                        let fx = 0.05 + 0.90 * deco_hash_unit(base_seed, cell_idx as u32, salt_base + 1);
                        let fy = 0.05 + 0.90 * deco_hash_unit(base_seed, cell_idx as u32, salt_base + 2);
                        let px = cx as f64 + fx;
                        let py = cy as f64 + fy;
                        let alpha_weight = self.sample_alpha_weight(layer.alpha_map_index, px, py);
                        if alpha_weight <= 0.01 {
                            continue;
                        }
                        let Some((position, surface_normal)) =
                            self.sample_surface_at_patch_with_affine(&affine, px, py)
                        else {
                            continue;
                        };
                        let aligned_up =
                            blend_slope_up(surface_normal, dec.slope_rotation_blend);
                        let yaw_rad = to_f32(
                            deco_hash_unit(base_seed, cell_idx as u32, salt_base + 3)
                                * std::f64::consts::TAU,
                        );
                        let scale = to_f32(
                            f64::from(dec.min_scale)
                                + scale_span
                                    * deco_hash_unit(base_seed, cell_idx as u32, salt_base + 4),
                        );
                        if !yaw_rad.is_finite()
                            || !scale.is_finite()
                            || scale <= 0.0
                            || !aligned_up.iter().all(|v| v.is_finite())
                        {
                            continue;
                        }
                        out.push(TerrainDecoInstance {
                            deco_layer_index,
                            decoration_index,
                            factory_ref: dec.factory_ref,
                            static_mesh_ref: dec.static_mesh_ref,
                            static_mesh_path: dec.static_mesh_path.clone(),
                            position,
                            surface_normal,
                            aligned_up,
                            yaw_rad,
                            scale,
                            alpha_weight,
                        });
                    }
                }
            }
        }

        out
    }
}

fn gcd_usize(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

/// Deterministic coprime visitation stride so capped terrain sampling distributes evenly across the
/// full patch grid instead of clumping along `y == 0`.
fn coprime_stride(n: usize) -> usize {
    if n <= 2 {
        return 1;
    }
    let mut s = ((n as f64) * 0.618_033_988_75).round() as usize;
    s = s.clamp(1, n - 1);
    while gcd_usize(s, n) != 1 {
        s = (s + 1) % n;
        if s == 0 {
            s = 1;
        }
    }
    s
}

/// Deterministic hash in `[0.0, 1.0)` for terrain clutter sampling.
fn deco_hash_unit(seed: u32, cell: u32, salt: u32) -> f64 {
    let mut x = seed
        .wrapping_add(cell.wrapping_mul(0x9E37_79B9))
        .wrapping_add(salt.wrapping_mul(0x7FEB_352D));
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    f64::from(x >> 8) * (1.0 / 16_777_216.0)
}

/// Blends world `+Z` toward `surface_normal` by `slope_rotation_blend` in `[0, 1]` and normalizes.
fn blend_slope_up(surface_normal: [f32; 3], slope_rotation_blend: f32) -> [f32; 3] {
    let blend = if slope_rotation_blend.is_finite() {
        f64::from(slope_rotation_blend.clamp(0.0, 1.0))
    } else {
        0.0
    };
    let bx = f64::from(surface_normal[0]) * blend;
    let by = f64::from(surface_normal[1]) * blend;
    let bz = (1.0 - blend) + f64::from(surface_normal[2]) * blend;
    let len = sqrt_f64(bx * bx + by * by + bz * bz);
    if len.is_finite() && len > 1e-12 {
        [to_f32(bx / len), to_f32(by / len), to_f32(bz / len)]
    } else {
        [0.0, 0.0, 1.0]
    }
}

/// One node of `Engine.TerrainComponent`'s serialized bounds tree.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ComponentNode {
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub leaf: bool,
    /// Child node indices (with `0xFFFF` for absent branches) when `!leaf`, or `[gx, gy, gsx, gsy]` when `leaf`.
    pub words: [u16; 4],
}

/// Decoded `Engine.TerrainComponent` properties and bounds tree.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedComponent {
    pub export_index: i32,
    pub path: String,
    pub section_base_x: usize,
    pub section_base_y: usize,
    pub section_size_x: usize,
    pub section_size_y: usize,
    pub nodes: Vec<ComponentNode>,
    /// Payload-relative offset immediately after the bounds tree.
    pub opaque_tail_offset: usize,
    pub opaque_tail_bytes: usize,
}

/// One visible quad cell of a terrain grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerrainCell {
    pub x: usize,
    pub y: usize,
    pub flipped_diagonal: bool,
}

/// Decoded and validated component strip geometry (`tools/terrain_decode.py` `decode_component_geometry`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedComponentGeometry {
    /// `[section_base_x, section_base_y, section_size_x, section_size_y]`.
    pub section: [usize; 4],
    pub cells: Vec<TerrainCell>,
    pub strip_indices: usize,
    pub opaque_tail_offset: usize,
    pub opaque_tail_bytes: usize,
}

/// UV scale, pan, and rotation (degrees) applied to base patch-coordinate UVs for one terrain layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainUvMapping {
    pub scale: [f32; 2],
    pub pan: [f32; 2],
    pub rotation_deg: f32,
}

impl Default for TerrainUvMapping {
    fn default() -> Self {
        TerrainUvMapping {
            scale: [1.0, 1.0],
            pan: [0.0, 0.0],
            rotation_deg: 0.0,
        }
    }
}

/// Decoded metadata for one `Engine.TerrainMaterial` inside a `TerrainLayerSetup`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainMaterialInfo {
    pub terrain_material_ref: i32,
    pub terrain_material_path: String,
    pub material_ref: i32,
    pub material_path: Option<String>,
    pub diffuse_texture_path: Option<String>,
    pub mapping_scale: Option<f32>,
    pub mapping_pan_u: f32,
    pub mapping_pan_v: f32,
    pub mapping_rotation: f32,
    /// Diagonal `[XPlane.X, YPlane.Y]` when `LocalToMapping` is a pure positive axis-aligned matrix.
    pub local_to_mapping: Option<[f32; 2]>,
}

impl TerrainMaterialInfo {
    /// Effective UV transform for host rendering (UNVERIFIED against the running game).
    /// Prefers a validated positive diagonal `LocalToMapping` (matching `prepare_terrain.py`),
    /// falling back to `1.0 / MappingScale` when `MappingScale > 0`, else `[1.0, 1.0]`.
    pub fn effective_uv_mapping(&self) -> TerrainUvMapping {
        let scale = if let Some([su, sv]) = self.local_to_mapping {
            [su, sv]
        } else if let Some(ms) = self.mapping_scale
            && ms.is_finite()
            && ms > 0.0
        {
            let inv = to_f32(1.0 / f64::from(ms));
            if inv.is_finite() && inv > 0.0 {
                [inv, inv]
            } else {
                [1.0, 1.0]
            }
        } else {
            [1.0, 1.0]
        };
        let pan = [
            if self.mapping_pan_u.is_finite() {
                self.mapping_pan_u
            } else {
                0.0
            },
            if self.mapping_pan_v.is_finite() {
                self.mapping_pan_v
            } else {
                0.0
            },
        ];
        let rotation_deg = if self.mapping_rotation.is_finite() {
            self.mapping_rotation
        } else {
            0.0
        };
        TerrainUvMapping {
            scale,
            pan,
            rotation_deg,
        }
    }
}

/// One terrain layer with its resolved `TerrainLayerSetup` and `TerrainMaterial` entries.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedTerrainLayer {
    pub layer_index: usize,
    pub name: String,
    pub alpha_map_index: i32,
    pub hidden: bool,
    pub setup_path: Option<String>,
    pub materials: Vec<TerrainMaterialInfo>,
}

/// Resolved layer descriptor carried on a [`TerrainMesh`] (at most [`MAX_BLEND_LAYERS`] active layers).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainLayerInfo {
    pub layer_index: usize,
    pub name: String,
    pub terrain_material_path: Option<String>,
    pub material_path: Option<String>,
    pub diffuse_texture_path: Option<String>,
    pub uv: TerrainUvMapping,
    pub weightmap_texture_ref: Option<i32>,
    pub weightmap_path: Option<String>,
}

impl TerrainLayerInfo {
    /// Constructs a layer descriptor with the given index, name, and UV mapping.
    pub fn new(layer_index: usize, name: impl Into<String>, uv: TerrainUvMapping) -> Self {
        TerrainLayerInfo {
            layer_index,
            name: name.into(),
            terrain_material_path: None,
            material_path: None,
            diffuse_texture_path: None,
            uv,
            weightmap_texture_ref: None,
            weightmap_path: None,
        }
    }
}

/// Which per-vertex weight source drove [`TerrainMesh`] generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeightSource {
    /// Cooked `WeightedMaterials` byte arrays from the terrain actor tail.
    WeightedMaterials,
    /// Per-layer `AlphaMaps` byte arrays from the terrain actor tail.
    AlphaMaps,
    /// Single-layer fallback (weight `[1, 0, 0, 0]`) when neither weight array is present.
    SingleLayerFallback,
}

/// One vertex of a world-space [`TerrainMesh`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainVertex {
    /// World-space position in UE3 uu (Z-up, X forward, Y right).
    pub position: [f32; 3],
    /// Smooth unit vertex normal in UE3 world space.
    pub normal: [f32; 3],
    /// Base patch-coordinate UV `[x, y]`.
    pub uv: [f32; 2],
    /// Up to four normalized layer blend weights summing to 1.0.
    pub layer_weights: [f32; 4],
    /// Indices into [`TerrainMesh::layers`] corresponding to `layer_weights`.
    pub layer_indices: [u32; 4],
}

/// Indexed world-space triangle mesh built from a decoded `Engine.Terrain`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainMesh {
    pub name: String,
    pub vertices: Vec<TerrainVertex>,
    pub indices: Vec<u32>,
    /// Active layers bound for this mesh (at most [`MAX_BLEND_LAYERS`]).
    pub layers: Vec<TerrainLayerInfo>,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub triangle_count: usize,
    pub skipped_hole_cells: usize,
    pub skipped_hole_triangles: usize,
    /// Layers omitted when the terrain had more than [`MAX_BLEND_LAYERS`] weighted layers.
    pub dropped_layers: usize,
    pub weight_source: WeightSource,
    /// Whether this terrain casts dynamic shadows (cooked `Engine.Terrain.bCastDynamicShadow`,
    /// defaulting to `true` when omitted).
    pub cast_dynamic_shadow: bool,
}

// ----------------------------------------------------------------------------------------- property helpers

fn find_prop<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    // Later tags of the same name replace earlier ones (matching `values()` in Python).
    entries
        .iter()
        .rev()
        .find(|e| e.name == name && e.index == 0)
        .map(|e| &e.value)
}

fn prop_int(entries: &[PropEntry], name: &str) -> Option<i32> {
    match find_prop(entries, name) {
        Some(PropValue::Int(v)) => Some(*v),
        _ => None,
    }
}

fn prop_float(entries: &[PropEntry], name: &str) -> Option<f32> {
    match find_prop(entries, name) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(*v),
        _ => None,
    }
}

fn prop_bool(entries: &[PropEntry], name: &str) -> Option<bool> {
    match find_prop(entries, name) {
        Some(PropValue::Bool(v)) => Some(*v),
        _ => None,
    }
}

fn prop_str_or_name(entries: &[PropEntry], name: &str) -> Option<String> {
    match find_prop(entries, name) {
        Some(PropValue::Str(s)) | Some(PropValue::Name(s)) => Some(s.clone()),
        _ => None,
    }
}

fn prop_object(entries: &[PropEntry], name: &str) -> Option<i32> {
    match find_prop(entries, name) {
        Some(PropValue::Object(r)) => Some(*r),
        _ => None,
    }
}

fn prop_vector(entries: &[PropEntry], name: &str, default: [f32; 3]) -> Result<[f32; 3], TerrainError> {
    let Some(value) = find_prop(entries, name) else {
        return Ok(default);
    };
    let PropValue::Struct { fields, .. } = value else {
        return Err(TerrainError::NonFiniteTransform);
    };
    let x = prop_float(fields, "X").unwrap_or(default[0]);
    let y = prop_float(fields, "Y").unwrap_or(default[1]);
    let z = prop_float(fields, "Z").unwrap_or(default[2]);
    if x.is_finite() && y.is_finite() && z.is_finite() {
        Ok([x, y, z])
    } else {
        Err(TerrainError::NonFiniteTransform)
    }
}

fn prop_rotator(entries: &[PropEntry], name: &str) -> Result<Rotator, TerrainError> {
    let Some(value) = find_prop(entries, name) else {
        return Ok(Rotator::default());
    };
    let PropValue::Struct { fields, .. } = value else {
        return Err(TerrainError::NonFiniteTransform);
    };
    let pitch = prop_int(fields, "Pitch").unwrap_or(0);
    let yaw = prop_int(fields, "Yaw").unwrap_or(0);
    let roll = prop_int(fields, "Roll").unwrap_or(0);
    Ok(Rotator::new(pitch, yaw, roll))
}

fn parse_actor_transform(entries: &[PropEntry]) -> Result<TerrainActorTransform, TerrainError> {
    let location = prop_vector(entries, "Location", [0.0; 3])?;
    let rotation = prop_rotator(entries, "Rotation")?;
    let draw_scale = match find_prop(entries, "DrawScale") {
        None => 1.0,
        Some(PropValue::Float(v)) if v.is_finite() => *v,
        _ => return Err(TerrainError::NonFiniteTransform),
    };
    let draw_scale3d = prop_vector(entries, "DrawScale3D", DEFAULT_DRAW_SCALE3D)?;
    let t = TerrainActorTransform {
        location,
        rotation,
        draw_scale,
        draw_scale3d,
    };
    let _ = t.affine()?;
    Ok(t)
}

fn parse_layers(entries: &[PropEntry]) -> Vec<TerrainLayerDecl> {
    let Some(PropValue::Array(items)) = find_prop(entries, "Layers") else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if let PropValue::Struct { fields, .. } = item {
            let name = prop_str_or_name(fields, "Name").unwrap_or_default();
            let setup_ref = prop_object(fields, "Setup").unwrap_or(0);
            let alpha_map_index = prop_int(fields, "AlphaMapIndex").unwrap_or(-1);
            let hidden = prop_bool(fields, "Hidden").unwrap_or(false);
            out.push(TerrainLayerDecl {
                name,
                setup_ref,
                alpha_map_index,
                hidden,
            });
        }
    }
    out
}

/// Resolves a `StaticMesh` reference from a `TerrainDecoration.Factory` object (typically a
/// `StaticMeshComponentFactory` export carrying a `StaticMesh` property tag at [`ORDINARY_PREFIX`],
/// or a direct `StaticMesh` object reference). Strictly property-tag-driven: zero invented offsets.
fn resolve_deco_factory_static_mesh(package: &Package, factory_ref: i32) -> i32 {
    if factory_ref > 0 {
        if class_name(package, factory_ref)
            .is_ok_and(|c| c.eq_ignore_ascii_case("StaticMesh"))
        {
            return factory_ref;
        }
        let tagged = props::read_tagged(package, factory_ref, ORDINARY_PREFIX, &TerrainArrayTyper)
            .or_else(|_| {
                props::read_tagged(package, factory_ref, COMPONENT_PREFIX, &TerrainArrayTyper)
            });
        if let Ok(tagged) = tagged
            && let Some(mesh_ref) = prop_object(&tagged.entries, "StaticMesh")
            && mesh_ref != 0
        {
            return mesh_ref;
        }
        0
    } else if factory_ref < 0 {
        if package
            .object(factory_ref)
            .is_ok_and(|o| o.class_name.eq_ignore_ascii_case("StaticMesh"))
        {
            factory_ref
        } else {
            0
        }
    } else {
        0
    }
}

/// Parses optional cooked `Engine.Terrain.DecoLayers` strictly from named UE3 `Property` tags
/// (`Engine.upk`: `TerrainDecoLayer`, `TerrainDecoration`, `TerrainDecorationInstance`, and
/// `StaticMeshComponentFactory.StaticMesh`). Missing or empty `DecoLayers` returns `Vec::new()`.
fn parse_deco_layers(package: &Package, entries: &[PropEntry]) -> Vec<TerrainDecoLayer> {
    let Some(PropValue::Array(items)) = find_prop(entries, "DecoLayers") else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let PropValue::Struct { fields, .. } = item else {
            continue;
        };
        let name = prop_str_or_name(fields, "Name").unwrap_or_default();
        let alpha_map_index = prop_int(fields, "AlphaMapIndex").unwrap_or(-1);
        let mut decorations = Vec::new();
        if let Some(PropValue::Array(dec_items)) = find_prop(fields, "Decorations") {
            decorations.reserve(dec_items.len());
            for dec_item in dec_items {
                let PropValue::Struct { fields: df, .. } = dec_item else {
                    continue;
                };
                let factory_ref = prop_object(df, "Factory").unwrap_or(0);
                let factory_path = (factory_ref != 0)
                    .then(|| package.path_of(factory_ref).ok())
                    .flatten();
                let direct_mesh = prop_object(df, "StaticMesh").filter(|&r| r != 0);
                let static_mesh_ref = direct_mesh
                    .unwrap_or_else(|| resolve_deco_factory_static_mesh(package, factory_ref));
                let static_mesh_path = (static_mesh_ref != 0)
                    .then(|| package.path_of(static_mesh_ref).ok())
                    .flatten();
                let raw_min = prop_float(df, "MinScale")
                    .filter(|&v| v.is_finite() && v > 0.0)
                    .unwrap_or(1.0);
                let raw_max = prop_float(df, "MaxScale")
                    .filter(|&v| v.is_finite() && v > 0.0)
                    .unwrap_or(raw_min);
                let min_scale = raw_min.min(raw_max);
                let max_scale = raw_min.max(raw_max);
                let density = prop_float(df, "Density")
                    .filter(|&v| v.is_finite() && v >= 0.0)
                    .unwrap_or(0.01);
                let slope_rotation_blend = prop_float(df, "SlopeRotationBlend")
                    .filter(|&v| v.is_finite())
                    .unwrap_or(0.0)
                    .clamp(0.0, 1.0);
                let rand_seed = prop_int(df, "RandSeed").unwrap_or(0);

                let mut cooked_instances = Vec::new();
                if let Some(PropValue::Array(inst_items)) = find_prop(df, "Instances") {
                    cooked_instances.reserve(inst_items.len());
                    for inst_item in inst_items {
                        let PropValue::Struct { fields: inf, .. } = inst_item else {
                            continue;
                        };
                        let Some(x) = prop_float(inf, "X") else {
                            continue;
                        };
                        let Some(y) = prop_float(inf, "Y") else {
                            continue;
                        };
                        let scale = prop_float(inf, "Scale")
                            .filter(|&v| v.is_finite() && v > 0.0)
                            .unwrap_or(1.0);
                        let yaw = prop_int(inf, "Yaw").unwrap_or(0);
                        let component_ref = prop_object(inf, "Component").unwrap_or(0);
                        cooked_instances.push(TerrainDecorationInstanceDecl {
                            component_ref,
                            x,
                            y,
                            scale,
                            yaw,
                        });
                    }
                }

                decorations.push(TerrainDecoration {
                    factory_ref,
                    factory_path,
                    static_mesh_ref,
                    static_mesh_path,
                    min_scale,
                    max_scale,
                    density,
                    slope_rotation_blend,
                    rand_seed,
                    cooked_instances,
                });
            }
        }
        out.push(TerrainDecoLayer {
            name,
            alpha_map_index,
            decorations,
        });
    }
    out
}

fn parse_components(entries: &[PropEntry]) -> Vec<i32> {
    let Some(PropValue::Array(items)) = find_prop(entries, "TerrainComponents") else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|v| match v {
            PropValue::Object(r) if *r != 0 => Some(*r),
            _ => None,
        })
        .collect()
}

fn parse_local_to_mapping(entries: &[PropEntry]) -> Option<[f32; 2]> {
    let PropValue::Struct { fields, .. } = find_prop(entries, "LocalToMapping")? else {
        return None;
    };
    let plane = |name: &str| -> Option<[f32; 4]> {
        let PropValue::Struct { fields: pf, .. } = find_prop(fields, name)? else {
            return None;
        };
        let x = prop_float(pf, "X").unwrap_or(0.0);
        let y = prop_float(pf, "Y").unwrap_or(0.0);
        let z = prop_float(pf, "Z").unwrap_or(0.0);
        let w = prop_float(pf, "W").unwrap_or(0.0);
        if x.is_finite() && y.is_finite() && z.is_finite() && w.is_finite() {
            Some([x, y, z, w])
        } else {
            None
        }
    };
    let xp = plane("XPlane")?;
    let yp = plane("YPlane")?;
    let zp = plane("ZPlane")?;
    let wp = plane("WPlane")?;
    let eps = 1e-9f32;
    let off_diag_ok = xp[1].abs() <= eps
        && xp[2].abs() <= eps
        && xp[3].abs() <= eps
        && yp[0].abs() <= eps
        && yp[2].abs() <= eps
        && yp[3].abs() <= eps
        && zp[0].abs() <= eps
        && zp[1].abs() <= eps
        && zp[3].abs() <= eps
        && wp[0].abs() <= eps
        && wp[1].abs() <= eps
        && wp[2].abs() <= eps
        && (wp[3] - 1.0).abs() <= eps;
    if off_diag_ok && xp[0] > 0.0 && yp[1] > 0.0 {
        Some([xp[0], yp[1]])
    } else {
        None
    }
}

fn read_u16_le(r: &mut Reader<'_>, what: &'static str) -> Result<u16, TerrainError> {
    let b = r
        .take(2)
        .map_err(|_| TerrainError::TruncatedPayload { what })?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

fn read_i16_le(r: &mut Reader<'_>, what: &'static str) -> Result<i16, TerrainError> {
    let b = r
        .take(2)
        .map_err(|_| TerrainError::TruncatedPayload { what })?;
    Ok(i16::from_le_bytes([b[0], b[1]]))
}

fn read_u32_le(r: &mut Reader<'_>, what: &'static str) -> Result<u32, TerrainError> {
    r.u32()
        .map_err(|_| TerrainError::TruncatedPayload { what })
}

fn read_i32_le(r: &mut Reader<'_>, what: &'static str) -> Result<i32, TerrainError> {
    r.i32()
        .map_err(|_| TerrainError::TruncatedPayload { what })
}

fn read_f32_le(r: &mut Reader<'_>, what: &'static str) -> Result<f32, TerrainError> {
    let bits = read_u32_le(r, what)?;
    Ok(f32::from_bits(bits))
}

fn export_payload<'a>(package: &'a Package, export_index: i32) -> Result<&'a [u8], TerrainError> {
    if export_index <= 0 {
        return Err(TerrainError::Props(PropError::NotPositiveExport));
    }
    let obj = package.object(export_index)?;
    let offset = usize::try_from(obj.offset)
        .map_err(|_| TerrainError::TruncatedPayload { what: "export offset" })?;
    let size = usize::try_from(obj.size)
        .map_err(|_| TerrainError::TruncatedPayload { what: "export size" })?;
    let end = offset
        .checked_add(size)
        .ok_or(TerrainError::TruncatedPayload { what: "export end" })?;
    package
        .data
        .get(offset..end)
        .ok_or(TerrainError::TruncatedPayload { what: "export payload" })
}

// ----------------------------------------------------------------------------------------- Engine.Terrain

/// Decodes an `Engine.Terrain` export from `package`: tagged properties from [`TERRAIN_PREFIX`],
/// heightmap (`Heights`), visibility/diagonal `InfoData`, optional `AlphaMaps`, and optional
/// cooked `WeightedMaterials` + `WeightedTextureMaps`.
pub fn decode_terrain(package: &Package, export_index: i32) -> Result<DecodedTerrain, TerrainError> {
    let cls = class_name(package, export_index)?;
    if cls != "Terrain" {
        return Err(TerrainError::WrongClass {
            expected: "Terrain",
            found: cls,
        });
    }
    let path = package.path_of(export_index)?;
    let payload = export_payload(package, export_index)?;
    let tagged = props::read_tagged(package, export_index, TERRAIN_PREFIX, &TerrainArrayTyper)?;
    let entries = &tagged.entries;

    let patches_x = match (prop_int(entries, "NumPatchesX"), prop_int(entries, "NumVerticesX")) {
        (Some(px), Some(vx)) => {
            if px <= 0 {
                return Err(TerrainError::InvalidDimensions {
                    patches_x: px,
                    patches_y: prop_int(entries, "NumPatchesY").unwrap_or(0),
                });
            }
            let expected_vx = px.checked_add(1).ok_or(TerrainError::InvalidDimensions {
                patches_x: px,
                patches_y: 0,
            })?;
            if vx != expected_vx {
                return Err(TerrainError::VertexCountMismatch {
                    axis: "X",
                    expected: expected_vx,
                    found: vx,
                });
            }
            px
        }
        (Some(px), None) => px,
        (None, Some(vx)) if vx >= 2 => vx - 1,
        _ => {
            return Err(TerrainError::InvalidDimensions {
                patches_x: prop_int(entries, "NumPatchesX").unwrap_or(0),
                patches_y: prop_int(entries, "NumPatchesY").unwrap_or(0),
            });
        }
    };
    let patches_y = match (prop_int(entries, "NumPatchesY"), prop_int(entries, "NumVerticesY")) {
        (Some(py), Some(vy)) => {
            if py <= 0 {
                return Err(TerrainError::InvalidDimensions {
                    patches_x,
                    patches_y: py,
                });
            }
            let expected_vy = py.checked_add(1).ok_or(TerrainError::InvalidDimensions {
                patches_x,
                patches_y: py,
            })?;
            if vy != expected_vy {
                return Err(TerrainError::VertexCountMismatch {
                    axis: "Y",
                    expected: expected_vy,
                    found: vy,
                });
            }
            py
        }
        (Some(py), None) => py,
        (None, Some(vy)) if vy >= 2 => vy - 1,
        _ => {
            return Err(TerrainError::InvalidDimensions {
                patches_x,
                patches_y: prop_int(entries, "NumPatchesY").unwrap_or(0),
            });
        }
    };
    if patches_x <= 0 || patches_y <= 0 {
        return Err(TerrainError::InvalidDimensions {
            patches_x,
            patches_y,
        });
    }
    let px_u = patches_x as usize;
    let py_u = patches_y as usize;
    let width = px_u.checked_add(1).ok_or(TerrainError::SampleBudgetExceeded {
        samples: usize::MAX,
        limit: MAX_SAMPLES,
    })?;
    let height = py_u.checked_add(1).ok_or(TerrainError::SampleBudgetExceeded {
        samples: usize::MAX,
        limit: MAX_SAMPLES,
    })?;
    let sample_count = width
        .checked_mul(height)
        .ok_or(TerrainError::SampleBudgetExceeded {
            samples: usize::MAX,
            limit: MAX_SAMPLES,
        })?;
    if sample_count > MAX_SAMPLES {
        return Err(TerrainError::SampleBudgetExceeded {
            samples: sample_count,
            limit: MAX_SAMPLES,
        });
    }

    let tess_i32 = prop_int(entries, "WeightmapTesselationLevel").unwrap_or(1);
    if tess_i32 <= 0 {
        return Err(TerrainError::InvalidTessellation(tess_i32));
    }
    let tess = tess_i32 as usize;
    let weight_width = px_u
        .checked_mul(tess)
        .and_then(|v| v.checked_add(1))
        .ok_or(TerrainError::SampleBudgetExceeded {
            samples: usize::MAX,
            limit: MAX_SAMPLES,
        })?;
    let weight_height = py_u
        .checked_mul(tess)
        .and_then(|v| v.checked_add(1))
        .ok_or(TerrainError::SampleBudgetExceeded {
            samples: usize::MAX,
            limit: MAX_SAMPLES,
        })?;
    let weight_count = weight_width
        .checked_mul(weight_height)
        .ok_or(TerrainError::SampleBudgetExceeded {
            samples: usize::MAX,
            limit: MAX_SAMPLES,
        })?;
    if weight_count > MAX_SAMPLES {
        return Err(TerrainError::SampleBudgetExceeded {
            samples: weight_count,
            limit: MAX_SAMPLES,
        });
    }

    let transform = parse_actor_transform(entries)?;
    let layers = parse_layers(entries);
    let deco_layers = parse_deco_layers(package, entries);
    let components = parse_components(entries);
    let cast_shadow = prop_bool(entries, "bCastShadow").unwrap_or(true);
    let cast_dynamic_shadow =
        cast_shadow && prop_bool(entries, "bCastDynamicShadow").unwrap_or(true);

    let native_start = tagged.end;
    let height_bytes = sample_count
        .checked_mul(2)
        .ok_or(TerrainError::TruncatedPayload { what: "heights" })?;
    let arrays_bytes = 8usize
        .checked_add(height_bytes)
        .and_then(|v| v.checked_add(sample_count))
        .ok_or(TerrainError::TruncatedPayload {
            what: "terrain arrays",
        })?;
    let arrays_end = native_start
        .checked_add(arrays_bytes)
        .ok_or(TerrainError::TruncatedPayload {
            what: "terrain arrays",
        })?;
    if arrays_end > payload.len() {
        return Err(TerrainError::TruncatedPayload {
            what: "heights and InfoData",
        });
    }

    let mut r = Reader::new(payload);
    r.set_pos(native_start);
    let heights_len = read_u32_le(&mut r, "Heights count")? as usize;
    if heights_len != sample_count {
        return Err(TerrainError::CountMismatch {
            what: "Heights",
            expected: sample_count,
            found: heights_len,
        });
    }
    let mut heights = Vec::new();
    heights
        .try_reserve_exact(sample_count)
        .map_err(|_| TerrainError::SampleBudgetExceeded {
            samples: sample_count,
            limit: MAX_SAMPLES,
        })?;
    for _ in 0..sample_count {
        heights.push(read_u16_le(&mut r, "Heights sample")?);
    }

    let flags_len = read_u32_le(&mut r, "InfoData count")? as usize;
    if flags_len != sample_count {
        return Err(TerrainError::CountMismatch {
            what: "InfoData",
            expected: sample_count,
            found: flags_len,
        });
    }
    let info_data = r
        .take(sample_count)
        .map_err(|_| TerrainError::TruncatedPayload { what: "InfoData" })?
        .to_vec();

    let max_alpha_count = layers
        .iter()
        .map(|l| l.alpha_map_index)
        .chain(deco_layers.iter().map(|d| d.alpha_map_index))
        .filter(|&idx| idx >= 0)
        .filter_map(|idx| usize::try_from(idx).ok()?.checked_add(1))
        .max()
        .unwrap_or(0);
    let alpha_maps = decode_alpha_maps_slice(
        payload,
        arrays_end,
        layers.len(),
        deco_layers.len(),
        max_alpha_count,
        weight_width,
        weight_height,
    );
    let wm_start = alpha_maps.as_ref().map_or(arrays_end, |a| a.end_offset);
    let weighted_materials =
        decode_weighted_materials_slice(payload, wm_start, export_index, weight_width, weight_height);

    let opaque_tail_offset = weighted_materials
        .as_ref()
        .map(|w| w.end_offset)
        .or_else(|| alpha_maps.as_ref().map(|a| a.end_offset))
        .unwrap_or(arrays_end);
    let opaque_tail_bytes = payload.len().saturating_sub(opaque_tail_offset);

    Ok(DecodedTerrain {
        export_index,
        path,
        patches_x: px_u,
        patches_y: py_u,
        width,
        height,
        weightmap_tessellation: tess,
        weight_width,
        weight_height,
        heights,
        info_data,
        transform,
        layers,
        deco_layers,
        components,
        cast_dynamic_shadow,
        alpha_maps,
        weighted_materials,
        opaque_tail_offset,
        opaque_tail_bytes,
    })
}

/// Optional per-layer byte arrays starting at `start` (`tools/terrain_decode.py` `decode_alpha_maps`).
///
/// When `deco_layer_count == 0`, requires `header_layers == layer_count` exactly (preserving existing
/// bounds checking). When cooked `DecoLayers` are present, also accepts the exact tag-derived count
/// `layer_count + deco_layer_count` or `max_alpha_count` (when `> 0`), validating every map's exact
/// `weight_width * weight_height` byte length.
fn decode_alpha_maps_slice(
    payload: &[u8],
    start: usize,
    layer_count: usize,
    deco_layer_count: usize,
    max_alpha_count: usize,
    weight_width: usize,
    weight_height: usize,
) -> Option<DecodedAlphaMaps> {
    let count = weight_width.checked_mul(weight_height)?;
    if start.checked_add(4)? > payload.len() {
        return None;
    }
    let mut r = Reader::new(payload);
    r.set_pos(start);
    let header_layers = r.u32().ok()? as usize;
    let count_ok = if deco_layer_count == 0 {
        header_layers == layer_count
    } else {
        let combined = layer_count.saturating_add(deco_layer_count);
        header_layers == layer_count
            || header_layers == combined
            || (max_alpha_count > 0 && header_layers == max_alpha_count)
    };
    if !count_ok {
        return None;
    }
    let remaining = payload.len().saturating_sub(r.pos());
    let per_map_bytes = count.checked_add(4)?;
    if header_layers > remaining / per_map_bytes {
        return None;
    }
    let mut maps = Vec::new();
    maps.try_reserve_exact(header_layers).ok()?;
    for _ in 0..header_layers {
        let len = r.u32().ok()? as usize;
        if len != count {
            return None;
        }
        let bytes = r.take(count).ok()?;
        maps.push(bytes.to_vec());
    }
    Some(DecodedAlphaMaps {
        maps,
        weight_width,
        weight_height,
        end_offset: r.pos(),
    })
}

/// Optional cooked `WeightedMaterials` + `WeightedTextureMaps` block
/// (`tools/terrain_decode.py` `decode_weighted_materials`).
fn decode_weighted_materials_slice(
    payload: &[u8],
    start: usize,
    owner_export: i32,
    weight_width: usize,
    weight_height: usize,
) -> Option<DecodedWeightedMaterials> {
    let count = weight_width.checked_mul(weight_height)?;
    let gw_i32 = i32::try_from(weight_width).ok()?;
    let gh_i32 = i32::try_from(weight_height).ok()?;
    if start.checked_add(4)? > payload.len() {
        return None;
    }
    let mut r = Reader::new(payload);
    r.set_pos(start);
    let entry_count = r.u32().ok()? as usize;
    if entry_count == 0 || entry_count > MAX_WEIGHTED_MATERIALS {
        return None;
    }
    let remaining = payload.len().saturating_sub(r.pos());
    let min_entry_bytes = count.checked_add(20)?;
    if entry_count > remaining / min_entry_bytes {
        return None;
    }
    let mut entries = Vec::new();
    entries.try_reserve_exact(entry_count).ok()?;
    for _ in 0..entry_count {
        let data_len = r.u32().ok()? as usize;
        if data_len != count {
            return None;
        }
        let data = r.take(count).ok()?.to_vec();
        let size_x = r.i32().ok()?;
        let size_y = r.i32().ok()?;
        let owner = r.i32().ok()?;
        let terrain_material = r.i32().ok()?;
        if size_x != gw_i32 || size_y != gh_i32 || owner != owner_export || terrain_material == 0 {
            return None;
        }
        entries.push(WeightedMaterialEntry {
            data,
            size_x: weight_width,
            size_y: weight_height,
            owner,
            terrain_material,
            weightmap_texture: 0,
        });
    }
    let tex_count = r.u32().ok()? as usize;
    if tex_count != entry_count {
        return None;
    }
    for entry in &mut entries {
        let tex_ref = r.i32().ok()?;
        if tex_ref <= 0 {
            return None;
        }
        entry.weightmap_texture = tex_ref;
    }
    Some(DecodedWeightedMaterials {
        entries,
        end_offset: r.pos(),
    })
}

/// Verifies byte-for-byte equality between a cooked [`WeightedMaterialEntry`] and the top-left
/// `size_x x size_y` crop of a decoded `PF_G8` `TerrainWeightMapTexture` (`prepare_terrain.py`
/// `package_weight_evidence`).
pub fn verify_weightmap_bytes(
    entry: &WeightedMaterialEntry,
    texture_width: usize,
    texture_height: usize,
    g8_pixels: &[u8],
) -> Result<(), TerrainError> {
    let expected_pixels = texture_width
        .checked_mul(texture_height)
        .ok_or(TerrainError::WeightmapVerificationFailed("texture dimensions overflow"))?;
    if g8_pixels.len() != expected_pixels {
        return Err(TerrainError::WeightmapVerificationFailed(
            "PF_G8 pixel buffer size mismatch",
        ));
    }
    let expected_entry = entry
        .size_x
        .checked_mul(entry.size_y)
        .ok_or(TerrainError::WeightmapVerificationFailed("weight dimensions overflow"))?;
    if entry.data.len() != expected_entry {
        return Err(TerrainError::WeightmapVerificationFailed(
            "weight entry buffer size mismatch",
        ));
    }
    if texture_width < entry.size_x || texture_height < entry.size_y {
        return Err(TerrainError::WeightmapVerificationFailed(
            "weight grid exceeds weightmap texture dimensions",
        ));
    }
    for y in 0..entry.size_y {
        let src_start = y
            .checked_mul(texture_width)
            .ok_or(TerrainError::WeightmapVerificationFailed("texture row overflow"))?;
        let src_end = src_start
            .checked_add(entry.size_x)
            .ok_or(TerrainError::WeightmapVerificationFailed("texture row overflow"))?;
        let dst_start = y
            .checked_mul(entry.size_x)
            .ok_or(TerrainError::WeightmapVerificationFailed("weight row overflow"))?;
        let dst_end = dst_start
            .checked_add(entry.size_x)
            .ok_or(TerrainError::WeightmapVerificationFailed("weight row overflow"))?;
        let src_row = g8_pixels
            .get(src_start..src_end)
            .ok_or(TerrainError::WeightmapVerificationFailed("texture row out of bounds"))?;
        let dst_row = entry
            .data
            .get(dst_start..dst_end)
            .ok_or(TerrainError::WeightmapVerificationFailed("weight row out of bounds"))?;
        if src_row != dst_row {
            return Err(TerrainError::WeightmapVerificationFailed(
                "cooked WeightedMaterials bytes differ from PF_G8 texture",
            ));
        }
    }
    Ok(())
}

// ----------------------------------------------------------------------------------------- Engine.TerrainComponent

/// Decodes an `Engine.TerrainComponent` export: section properties and bounds tree
/// (`tools/terrain_decode.py` `decode_component`).
pub fn decode_terrain_component(
    package: &Package,
    export_index: i32,
) -> Result<DecodedComponent, TerrainError> {
    let cls = class_name(package, export_index)?;
    if cls != "TerrainComponent" {
        return Err(TerrainError::WrongClass {
            expected: "TerrainComponent",
            found: cls,
        });
    }
    let path = package.path_of(export_index)?;
    let payload = export_payload(package, export_index)?;
    let tagged = props::read_tagged(package, export_index, COMPONENT_PREFIX, &TerrainArrayTyper)?;
    let entries = &tagged.entries;

    let x0 = prop_int(entries, "SectionBaseX").unwrap_or(0);
    let y0 = prop_int(entries, "SectionBaseY").unwrap_or(0);
    let sx = prop_int(entries, "SectionSizeX").unwrap_or(0);
    let sy = prop_int(entries, "SectionSizeY").unwrap_or(0);
    if x0 < 0 || y0 < 0 || sx <= 0 || sy <= 0 {
        return Err(TerrainError::InvalidSection { x0, y0, sx, sy });
    }

    let start = tagged.end;
    if payload.len().saturating_sub(start) < 4 {
        return Err(TerrainError::TruncatedPayload {
            what: "component node count",
        });
    }
    let mut r = Reader::new(payload);
    r.set_pos(start);
    let count = read_u32_le(&mut r, "component node count")? as usize;
    let remaining = payload.len().saturating_sub(r.pos());
    if count == 0 || count > MAX_SAMPLES || count > remaining / COMPONENT_NODE_BYTES {
        return Err(TerrainError::TruncatedPayload {
            what: "component bounds nodes",
        });
    }
    let mut nodes = Vec::new();
    nodes
        .try_reserve_exact(count)
        .map_err(|_| TerrainError::SampleBudgetExceeded {
            samples: count,
            limit: MAX_SAMPLES,
        })?;
    for i in 0..count {
        let min_x = read_f32_le(&mut r, "node bounds")?;
        let min_y = read_f32_le(&mut r, "node bounds")?;
        let min_z = read_f32_le(&mut r, "node bounds")?;
        let max_x = read_f32_le(&mut r, "node bounds")?;
        let max_y = read_f32_le(&mut r, "node bounds")?;
        let max_z = read_f32_le(&mut r, "node bounds")?;
        let bounds_min = [min_x, min_y, min_z];
        let bounds_max = [max_x, max_y, max_z];
        if !bounds_min.iter().chain(&bounds_max).all(|v| v.is_finite())
            || bounds_min[0] > bounds_max[0]
            || bounds_min[1] > bounds_max[1]
            || bounds_min[2] > bounds_max[2]
        {
            return Err(TerrainError::InvalidComponentNode {
                index: i,
                reason: "non-finite or inverted bounds",
            });
        }
        let valid = r
            .take(1)
            .map_err(|_| TerrainError::TruncatedPayload { what: "node valid" })?[0];
        let leaf_word = read_u32_le(&mut r, "node leaf flag")?;
        if valid != 1 || leaf_word > 1 {
            return Err(TerrainError::InvalidComponentNode {
                index: i,
                reason: "unsupported valid/leaf flags",
            });
        }
        let leaf = leaf_word == 1;
        let words = [
            read_u16_le(&mut r, "node words")?,
            read_u16_le(&mut r, "node words")?,
            read_u16_le(&mut r, "node words")?,
            read_u16_le(&mut r, "node words")?,
        ];
        if !leaf {
            if words.iter().all(|&w| w == u16::MAX)
                || words
                    .iter()
                    .any(|&w| w != u16::MAX && (usize::from(w) >= count || usize::from(w) <= i))
            {
                return Err(TerrainError::InvalidComponentNode {
                    index: i,
                    reason: "invalid branch child index",
                });
            }
        } else if words[2] == 0 || words[3] == 0 {
            return Err(TerrainError::InvalidComponentNode {
                index: i,
                reason: "zero leaf grid dimensions",
            });
        }
        nodes.push(ComponentNode {
            bounds_min,
            bounds_max,
            leaf,
            words,
        });
    }
    let opaque_tail_offset = r.pos();
    let opaque_tail_bytes = payload.len().saturating_sub(opaque_tail_offset);

    Ok(DecodedComponent {
        export_index,
        path,
        section_base_x: x0 as usize,
        section_base_y: y0 as usize,
        section_size_x: sx as usize,
        section_size_y: sy as usize,
        nodes,
        opaque_tail_offset,
        opaque_tail_bytes,
    })
}

/// Bounded walk to a component's native vertex array and index strip, validating every vertex
/// against `terrain.heights` and every triangle against `terrain.info_data`
/// (`tools/terrain_decode.py` `decode_component_geometry`).
pub fn decode_component_geometry(
    package: &Package,
    terrain: &DecodedTerrain,
    component: &DecodedComponent,
) -> Result<DecodedComponentGeometry, TerrainError> {
    let x0 = component.section_base_x;
    let y0 = component.section_base_y;
    let sx = component.section_size_x;
    let sy = component.section_size_y;
    if x0.checked_add(sx).is_none_or(|e| e >= terrain.width)
        || y0.checked_add(sy).is_none_or(|e| e >= terrain.height)
    {
        return Err(TerrainError::SectionOutOfBounds);
    }

    let payload = export_payload(package, component.export_index)?;
    let start = component.opaque_tail_offset;
    if start.checked_add(8).is_none_or(|e| e > payload.len()) {
        return Err(TerrainError::TruncatedPayload {
            what: "component record array header",
        });
    }
    let mut r = Reader::new(payload);
    r.set_pos(start);
    let rec_size = read_u32_le(&mut r, "component record size")?;
    let rec_count = read_u32_le(&mut r, "component record count")? as usize;
    if rec_size != 2 || rec_count > MAX_SAMPLES {
        return Err(TerrainError::UnsupportedRecordArray);
    }
    let rec_bytes = rec_count
        .checked_mul(2 + OPAQUE_RECORD_STRIDE)
        .ok_or(TerrainError::UnsupportedRecordArray)?;
    let vertex_start = start
        .checked_add(8)
        .and_then(|v| v.checked_add(rec_bytes))
        .and_then(|v| v.checked_add(OPAQUE_BLOCK_BYTES))
        .ok_or(TerrainError::TruncatedPayload {
            what: "component vertex array",
        })?;
    if vertex_start.checked_add(8).is_none_or(|e| e > payload.len()) {
        return Err(TerrainError::TruncatedPayload {
            what: "component vertex array header",
        });
    }

    r.set_pos(vertex_start - 8);
    let marker = read_u32_le(&mut r, "component block marker")?;
    let self_ref = read_i32_le(&mut r, "component block self-reference")?;
    if marker != 1 || self_ref != component.export_index {
        return Err(TerrainError::SelfReferenceMismatch {
            expected: component.export_index,
            found: self_ref,
        });
    }

    let lw = sx + 1;
    let lh = sy + 1;
    let vertex_count = lw.checked_mul(lh).ok_or(TerrainError::SectionOutOfBounds)?;
    let v_stride = read_u32_le(&mut r, "component vertex stride")?;
    let v_count = read_u32_le(&mut r, "component vertex count")? as usize;
    if v_stride != 8 || v_count != vertex_count {
        return Err(TerrainError::VertexArrayHeaderMismatch);
    }
    let vertex_bytes = vertex_count
        .checked_mul(8)
        .ok_or(TerrainError::TruncatedPayload {
            what: "component vertices",
        })?;
    if r.pos()
        .checked_add(vertex_bytes)
        .and_then(|v| v.checked_add(16))
        .is_none_or(|e| e > payload.len())
    {
        return Err(TerrainError::TruncatedPayload {
            what: "component vertex array",
        });
    }
    for i in 0..vertex_count {
        let xy = r
            .take(2)
            .map_err(|_| TerrainError::TruncatedPayload { what: "vertex xy" })?;
        let vx = usize::from(xy[0]);
        let vy = usize::from(xy[1]);
        let h = read_u16_le(&mut r, "vertex height")?;
        let _gx = read_i16_le(&mut r, "vertex gradient x")?;
        let _gy = read_i16_le(&mut r, "vertex gradient y")?;
        let expected_x = i % lw;
        let expected_y = i / lw;
        if vx != expected_x || vy != expected_y {
            return Err(TerrainError::VertexHeightMismatch { vertex: i });
        }
        let Some(&terrain_h) = terrain
            .heights
            .get((y0 + vy).saturating_mul(terrain.width) + (x0 + vx))
        else {
            return Err(TerrainError::VertexHeightMismatch { vertex: i });
        };
        if h != terrain_h {
            return Err(TerrainError::VertexHeightMismatch { vertex: i });
        }
    }

    // Two retained opaque words before the index strip header.
    let _w0 = read_u32_le(&mut r, "component retained word 0")?;
    let _w1 = read_u32_le(&mut r, "component retained word 1")?;
    let idx_size = read_u32_le(&mut r, "index strip element size")?;
    let strip_count = read_u32_le(&mut r, "index strip count")? as usize;
    let strip_bytes = strip_count
        .checked_mul(2)
        .ok_or(TerrainError::UnsupportedIndexStrip)?;
    if idx_size != 2
        || strip_count > MAX_SAMPLES
        || r.pos()
            .checked_add(strip_bytes)
            .is_none_or(|e| e > payload.len())
    {
        return Err(TerrainError::UnsupportedIndexStrip);
    }
    let mut indices = Vec::new();
    indices
        .try_reserve_exact(strip_count)
        .map_err(|_| TerrainError::SampleBudgetExceeded {
            samples: strip_count,
            limit: MAX_SAMPLES,
        })?;
    for _ in 0..strip_count {
        let idx = read_u16_le(&mut r, "strip index")?;
        if usize::from(idx) >= vertex_count {
            return Err(TerrainError::IndexOutOfRange {
                index: idx,
                vertex_count,
            });
        }
        indices.push(idx);
    }

    // Collect non-degenerate triangles per local cell.
    let mut cell_tris: DetMap<(usize, usize), Vec<[usize; 3]>> = DetMap::new();
    for i in 0..indices.len().saturating_sub(2) {
        let a = usize::from(indices[i]);
        let b = usize::from(indices[i + 1]);
        let c = usize::from(indices[i + 2]);
        if a == b || b == c || a == c {
            continue;
        }
        let tri = if i % 2 == 0 { [a, b, c] } else { [b, a, c] };
        let xs = [tri[0] % lw, tri[1] % lw, tri[2] % lw];
        let ys = [tri[0] / lw, tri[1] / lw, tri[2] / lw];
        let cx = xs[0].min(xs[1]).min(xs[2]);
        let cy = ys[0].min(ys[1]).min(ys[2]);
        let max_x = xs[0].max(xs[1]).max(xs[2]);
        let max_y = ys[0].max(ys[1]).max(ys[2]);
        if max_x - cx != 1 || max_y - cy != 1 {
            return Err(TerrainError::StripTriangleSpan);
        }
        let mut sorted = tri;
        sorted.sort_unstable();
        cell_tris.entry((cx, cy)).or_default().push(sorted);
    }

    let mut cells = Vec::new();
    for cy in 0..sy {
        for cx in 0..sx {
            let flag = terrain
                .info_at(x0 + cx, y0 + cy)
                .ok_or(TerrainError::SectionOutOfBounds)?;
            let tris = cell_tris.remove(&(cx, cy));
            if flag & INFO_FLAG_HOLE != 0 {
                if tris.is_some() {
                    return Err(TerrainError::HoleCellCovered {
                        x: x0 + cx,
                        y: y0 + cy,
                    });
                }
                continue;
            }
            let Some(tris) = tris else {
                return Err(TerrainError::CellTriangulationMismatch {
                    x: x0 + cx,
                    y: y0 + cy,
                });
            };
            let flipped = flag & INFO_FLAG_FLIP_DIAGONAL != 0;
            let a = cy * lw + cx;
            let (d0, d1) = if flipped {
                (a + 1, a + lw)
            } else {
                (a, a + lw + 1)
            };
            if tris.len() != 2
                || tris[0] == tris[1]
                || !tris.iter().all(|t| t.contains(&d0) && t.contains(&d1))
            {
                return Err(TerrainError::CellTriangulationMismatch {
                    x: x0 + cx,
                    y: y0 + cy,
                });
            }
            cells.push(TerrainCell {
                x: x0 + cx,
                y: y0 + cy,
                flipped_diagonal: flipped,
            });
        }
    }
    if !cell_tris.is_empty() {
        return Err(TerrainError::ExtraStripCells);
    }

    let opaque_tail_offset = r.pos();
    let opaque_tail_bytes = payload.len().saturating_sub(opaque_tail_offset);
    Ok(DecodedComponentGeometry {
        section: [x0, y0, sx, sy],
        cells,
        strip_indices: strip_count,
        opaque_tail_offset,
        opaque_tail_bytes,
    })
}

/// Verifies that every strip cell lies inside one leaf node and every leaf holds at least one
/// visible strip cell (`tools/terrain_decode.py` `validate_leaf_coverage`).
pub fn validate_leaf_coverage(
    component: &DecodedComponent,
    geometry: &DecodedComponentGeometry,
) -> Result<usize, TerrainError> {
    let [x0, y0, sx, sy] = geometry.section;
    let mut covered: DetMap<(usize, usize), usize> = DetMap::new();
    let mut leaf_count = 0usize;
    for (idx, node) in component.nodes.iter().enumerate() {
        if !node.leaf {
            continue;
        }
        leaf_count += 1;
        let gx = usize::from(node.words[0]);
        let gy = usize::from(node.words[1]);
        let gsx = usize::from(node.words[2]);
        let gsy = usize::from(node.words[3]);
        if gx.checked_add(gsx).is_none_or(|e| e > sx) || gy.checked_add(gsy).is_none_or(|e| e > sy)
        {
            return Err(TerrainError::LeafCoverageMismatch(
                "leaf exceeds component section",
            ));
        }
        for cy in gy..gy + gsy {
            for cx in gx..gx + gsx {
                if covered.insert((cx, cy), idx).is_some() {
                    return Err(TerrainError::LeafCoverageMismatch("overlapping leaves"));
                }
            }
        }
    }
    let mut used: DetSet<usize> = DetSet::new();
    for cell in &geometry.cells {
        let Some(lx) = cell.x.checked_sub(x0) else {
            return Err(TerrainError::LeafCoverageMismatch("cell outside section"));
        };
        let Some(ly) = cell.y.checked_sub(y0) else {
            return Err(TerrainError::LeafCoverageMismatch("cell outside section"));
        };
        let Some(&leaf_idx) = covered.get(&(lx, ly)) else {
            return Err(TerrainError::LeafCoverageMismatch(
                "strip cell outside every leaf",
            ));
        };
        used.insert(leaf_idx);
    }
    if used.len() != leaf_count {
        return Err(TerrainError::LeafCoverageMismatch("leaf without strip cells"));
    }
    Ok(used.len())
}

/// Corroborates the observed height/transform convention against `component.nodes[0]`'s padded
/// root bounds (`tools/terrain_decode.py` `validate_component_bounds`). Returns the maximum
/// per-axis discrepancy in uu when within [`BOUNDS_TOLERANCE_UU`].
pub fn validate_component_bounds(
    terrain: &DecodedTerrain,
    component: &DecodedComponent,
) -> Result<f64, TerrainError> {
    let x0 = component.section_base_x;
    let y0 = component.section_base_y;
    let sx = component.section_size_x;
    let sy = component.section_size_y;
    if x0.checked_add(sx).is_none_or(|e| e >= terrain.width)
        || y0.checked_add(sy).is_none_or(|e| e >= terrain.height)
    {
        return Err(TerrainError::SectionOutOfBounds);
    }
    let Some(root) = component.nodes.first() else {
        return Err(TerrainError::BoundsValidationFailed("component has no root node"));
    };
    let scale = terrain.transform.effective_scale()?;
    if terrain.transform.rotation.pitch != 0
        || terrain.transform.rotation.roll != 0
        || scale.iter().any(|&s| s <= 0.0)
    {
        return Err(TerrainError::BoundsValidationFailed(
            "uninspected bounds transform (non-zero pitch/roll or non-positive scale)",
        ));
    }
    let affine = terrain.transform.affine()?;
    let mut min_h = u16::MAX;
    let mut max_h = 0u16;
    for yy in y0..=y0 + sy {
        for xx in x0..=x0 + sx {
            let idx = yy
                .checked_mul(terrain.width)
                .and_then(|r| r.checked_add(xx))
                .ok_or(TerrainError::SectionOutOfBounds)?;
            let h = *terrain
                .heights
                .get(idx)
                .ok_or(TerrainError::SectionOutOfBounds)?;
            if h < min_h {
                min_h = h;
            }
            if h > max_h {
                max_h = h;
            }
        }
    }
    let pad = 1.0 / 64.0;
    let low = [
        x0 as f64 - pad,
        y0 as f64 - pad,
        (f64::from(min_h) - HEIGHT_MIDPOINT) / HEIGHT_SCALE - pad,
    ];
    let high = [
        (x0 + sx) as f64 + pad,
        (y0 + sy) as f64 + pad,
        (f64::from(max_h) - HEIGHT_MIDPOINT) / HEIGHT_SCALE + pad,
    ];
    let mut exp_min = [f64::INFINITY; 3];
    let mut exp_max = [f64::NEG_INFINITY; 3];
    for &xx in &[low[0], high[0]] {
        for &yy in &[low[1], high[1]] {
            for &zz in &[low[2], high[2]] {
                let p = affine.point([xx, yy, zz]);
                for k in 0..3 {
                    if p[k] < exp_min[k] {
                        exp_min[k] = p[k];
                    }
                    if p[k] > exp_max[k] {
                        exp_max[k] = p[k];
                    }
                }
            }
        }
    }
    let mut max_err = 0.0f64;
    for k in 0..3 {
        let e0 = (exp_min[k] - f64::from(root.bounds_min[k])).abs();
        let e1 = (exp_max[k] - f64::from(root.bounds_max[k])).abs();
        max_err = max_err.max(e0).max(e1);
    }
    if !max_err.is_finite() || max_err > BOUNDS_TOLERANCE_UU {
        return Err(TerrainError::BoundsValidationFailed(
            "height-grid bounds disagree with component root bounds",
        ));
    }
    Ok(max_err)
}

/// Validates that `geometries` tile `terrain`'s patch grid exactly once with no overlap
/// (`tools/prepare_terrain.py`).
pub fn validate_component_tiling(
    terrain: &DecodedTerrain,
    geometries: &[DecodedComponentGeometry],
) -> Result<(), TerrainError> {
    let mut tiled: DetSet<(usize, usize)> = DetSet::new();
    for geom in geometries {
        let [x0, y0, sx, sy] = geom.section;
        if x0.checked_add(sx).is_none_or(|e| e > terrain.patches_x)
            || y0.checked_add(sy).is_none_or(|e| e > terrain.patches_y)
        {
            return Err(TerrainError::SectionOutOfBounds);
        }
        for y in y0..y0 + sy {
            for x in x0..x0 + sx {
                if !tiled.insert((x, y)) {
                    return Err(TerrainError::OverlappingComponents);
                }
            }
        }
    }
    let expected = terrain
        .patches_x
        .checked_mul(terrain.patches_y)
        .ok_or(TerrainError::SectionOutOfBounds)?;
    if tiled.len() != expected {
        return Err(TerrainError::IncompleteComponentTiling {
            covered: tiled.len(),
            expected,
        });
    }
    Ok(())
}

// ----------------------------------------------------------------------------------------- layer & texture resolution

fn diffuse_priority(param_name: &str) -> Option<i32> {
    let lower = param_name.to_ascii_lowercase();
    DIFFUSE_PARAM_NAMES
        .iter()
        .find(|&&(name, _)| name == lower)
        .map(|&(_, prio)| prio)
}

fn is_stub_texture(path: &str) -> bool {
    path.to_ascii_lowercase().contains("common_textures.stub.")
}

fn ends_with_tex_suffix(path: &str, suffixes: &[&str]) -> bool {
    let lower = path.to_ascii_lowercase();
    let short = lower.rsplit('.').next().unwrap_or(&lower);
    let mut forms = vec![short];
    if let Some(at) = short.rfind('_') {
        let digits = &short[at + 1..];
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            forms.push(&short[..at]);
        }
    }
    forms
        .iter()
        .any(|form| suffixes.iter().any(|s| form.ends_with(s)))
}

fn is_cooked_diffuse_name(path: &str) -> bool {
    ends_with_tex_suffix(path, &["_dif", "_diff"])
}

fn is_cooked_auxiliary_name(path: &str) -> bool {
    ends_with_tex_suffix(
        path,
        &[
            "_n", "_nm", "_nrm", "_norm", "normal", "_gray", "_grey", "_hs", "_spec", "_spc",
            "_emis", "_emi", "_emissive", "_alpha", "_mask", "_comp", "_lm", "noise", "_cube",
            "_detail", "_rough", "_height", "_bump", "_opacity", "_illum", "_lightmap", "_ao",
        ],
    )
}

fn is_cooked_secondary_name(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    if lower.contains("common_textures.stub.") || lower.contains("fx_shared") {
        return true;
    }
    let short = lower.rsplit('.').next().unwrap_or(&lower);
    [
        "smoke", "panner", "detail", "mask", "noise", "macro", "overlay", "splatter", "decal",
        "grime", "dust", "cloud", "fog", "tiling_",
    ]
    .iter()
    .any(|tok| short.contains(tok))
}

fn is_texture2d_ref(pkg: &Package, tex_ref: i32) -> bool {
    if tex_ref > 0 {
        class_name(pkg, tex_ref)
            .is_ok_and(|c| c.eq_ignore_ascii_case("Texture2D"))
    } else if tex_ref < 0 {
        pkg.object(tex_ref)
            .is_ok_and(|o| o.class_name.eq_ignore_ascii_case("Texture2D"))
    } else {
        false
    }
}

/// Selects a deterministic primary diffuse `Texture2D` from a cooked base `Engine.Material`'s
/// untagged resource tail (`crate::scene::cooked_texture_references`; UNVERIFIED host approximation).
fn cooked_tail_diffuse(pkg: &Package, exp: i32, tail_offset: usize, mat_path: &str) -> Option<String> {
    if !class_name(pkg, exp).is_ok_and(|c| c.eq_ignore_ascii_case("Material")) {
        return None;
    }
    let payload = export_payload(pkg, exp).ok()?;
    let tail = payload.get(tail_offset..)?;
    let refs = crate::scene::cooked_texture_references(tail).ok()?;
    let mut textures: Vec<String> = Vec::new();
    for r in refs {
        if r == 0 || !is_texture2d_ref(pkg, r) {
            continue;
        }
        let Ok(path) = pkg.path_of(r) else {
            continue;
        };
        if !is_stub_texture(&path) && !textures.contains(&path) {
            textures.push(path);
        }
    }
    if textures.is_empty() {
        return None;
    }
    let difs: Vec<&str> = textures
        .iter()
        .map(String::as_str)
        .filter(|t| is_cooked_diffuse_name(t))
        .collect();
    let pool: Vec<&str> = if !difs.is_empty() {
        let non_sec: Vec<&str> = difs
            .iter()
            .copied()
            .filter(|t| !is_cooked_secondary_name(t))
            .collect();
        if non_sec.is_empty() { difs } else { non_sec }
    } else {
        let plain: Vec<&str> = textures
            .iter()
            .map(String::as_str)
            .filter(|t| !is_cooked_auxiliary_name(t) && !is_cooked_secondary_name(t))
            .collect();
        if plain.len() == 1 {
            return Some(plain[0].to_string());
        }
        return None;
    };
    if pool.len() == 1 {
        return Some(pool[0].to_string());
    }
    let mat_stem = mat_path
        .rsplit('.')
        .next()
        .unwrap_or(mat_path)
        .to_ascii_lowercase();
    let mat_stem = mat_stem
        .strip_prefix("mati_")
        .or_else(|| mat_stem.strip_prefix("mat_"))
        .unwrap_or(&mat_stem);
    if mat_stem.len() >= 3
        && let Some(&matched) = pool.iter().find(|t| {
            let s = t.rsplit('.').next().unwrap_or(t).to_ascii_lowercase();
            let s = s
                .strip_suffix("_diff")
                .or_else(|| s.strip_suffix("_dif"))
                .unwrap_or(&s);
            !s.is_empty() && (s == mat_stem || s.contains(mat_stem) || mat_stem.contains(s))
        })
    {
        return Some(matched.to_string());
    }
    pool.first().map(|&s| s.to_string())
}

/// Walks a `Material` or `MaterialInstanceConstant` export chain inside `package` (or via
/// `lookup_external` for cross-package imports) to find the best diffuse texture object path.
fn resolve_material_diffuse<'a, F>(
    package: &'a Package,
    mat_ref: i32,
    lookup_external: &mut F,
) -> Option<String>
where
    F: FnMut(&str) -> Option<(&'a Package, i32)>,
{
    let mut current: (&Package, i32) = if mat_ref > 0 {
        (package, mat_ref)
    } else if mat_ref < 0 {
        let path = package.path_of(mat_ref).ok()?;
        lookup_external(&path)?
    } else {
        return None;
    };

    let mut best: Option<(i32, bool, String)> = None; // (priority, not_stub, path)
    let mut visited: DetSet<String> = DetSet::new();

    for _depth in 0..32 {
        let (pkg, exp) = current;
        let path = pkg.path_of(exp).ok()?;
        if !visited.insert(path.clone()) {
            break;
        }
        let Ok(tagged) = props::read_tagged(pkg, exp, ORDINARY_PREFIX, &TerrainArrayTyper) else {
            break;
        };
        let entries = &tagged.entries;

        // 1. MaterialInstanceConstant::TextureParameterValues
        if let Some(PropValue::Array(params)) = find_prop(entries, "TextureParameterValues") {
            for item in params {
                let PropValue::Struct { fields, .. } = item else {
                    continue;
                };
                let Some(param_name) = prop_str_or_name(fields, "ParameterName") else {
                    continue;
                };
                let Some(prio) = diffuse_priority(&param_name) else {
                    continue;
                };
                let Some(tex_ref) = prop_object(fields, "ParameterValue") else {
                    continue;
                };
                if tex_ref == 0 {
                    continue;
                }
                if let Ok(tex_path) = pkg.path_of(tex_ref) {
                    let non_stub = !is_stub_texture(&tex_path);
                    let replace = match &best {
                        None => true,
                        Some((bp, bns, _)) => (non_stub, prio) > (*bns, *bp),
                    };
                    if replace {
                        best = Some((prio, non_stub, tex_path));
                    }
                }
            }
        }

        // 2. Base Material::Expressions -> TextureSample / TextureSampleParameter2D
        if let Some(PropValue::Array(exprs)) = find_prop(entries, "Expressions") {
            for expr_val in exprs {
                let PropValue::Object(expr_ref) = expr_val else {
                    continue;
                };
                if *expr_ref <= 0 {
                    continue;
                }
                let Ok(etagged) =
                    props::read_tagged(pkg, *expr_ref, ORDINARY_PREFIX, &TerrainArrayTyper)
                else {
                    continue;
                };
                let Some(tex_ref) = prop_object(&etagged.entries, "Texture") else {
                    continue;
                };
                if tex_ref == 0 {
                    continue;
                }
                let Ok(tex_path) = pkg.path_of(tex_ref) else {
                    continue;
                };
                let prio = if let Some(pname) = prop_str_or_name(&etagged.entries, "ParameterName")
                {
                    match diffuse_priority(&pname) {
                        Some(p) => p,
                        None => continue,
                    }
                } else if tex_path.to_ascii_lowercase().contains("_dif") {
                    40
                } else {
                    continue;
                };
                let non_stub = !is_stub_texture(&tex_path);
                let replace = match &best {
                    None => true,
                    Some((bp, bns, _)) => (non_stub, prio) > (*bns, *bp),
                };
                if replace {
                    best = Some((prio, non_stub, tex_path));
                }
            }
        }

        // 3. Cooked base Material untagged-tail texture references (when Expressions are stripped).
        if best.is_none()
            && let Some(cooked_path) = cooked_tail_diffuse(pkg, exp, tagged.end, &path)
        {
            best = Some((30, true, cooked_path));
        }

        if best
            .as_ref()
            .is_some_and(|&(prio, non_stub, _)| non_stub && prio >= 100)
        {
            break;
        }

        // Follow Parent on MaterialInstanceConstant if no diffuse found yet.
        let Some(parent_ref) = prop_object(entries, "Parent") else {
            break;
        };
        if parent_ref > 0 {
            current = (pkg, parent_ref);
        } else if parent_ref < 0 {
            let Ok(parent_path) = pkg.path_of(parent_ref) else {
                break;
            };
            match lookup_external(&parent_path) {
                Some(next) => current = next,
                None => break,
            }
        } else {
            break;
        }
    }

    best.map(|(_, _, path)| path)
}

/// Resolves each layer's `TerrainLayerSetup`, `TerrainMaterial` entries, UV mapping parameters,
/// and diffuse texture references within `package` alone. Cross-package imports retain their
/// object paths without failing.
pub fn resolve_terrain_layers(
    package: &Package,
    terrain: &DecodedTerrain,
) -> Result<Vec<ResolvedTerrainLayer>, TerrainError> {
    resolve_terrain_layers_with(package, terrain, |_| None)
}

/// Resolves each layer's `TerrainLayerSetup`, `TerrainMaterial` entries, UV mapping parameters,
/// and diffuse texture references, delegating cross-package imports (such as `Sanctuary_Land`
/// importing setups and `TerrainMaterial`s from `Sanctuary_P`) to `lookup_external`.
pub fn resolve_terrain_layers_with<'a, F>(
    package: &'a Package,
    terrain: &DecodedTerrain,
    mut lookup_external: F,
) -> Result<Vec<ResolvedTerrainLayer>, TerrainError>
where
    F: FnMut(&str) -> Option<(&'a Package, i32)>,
{
    let mut resolved = Vec::with_capacity(terrain.layers.len());
    for (layer_index, decl) in terrain.layers.iter().enumerate() {
        let setup_path = if decl.setup_ref != 0 {
            package.path_of(decl.setup_ref).ok()
        } else {
            None
        };
        let setup_target: Option<(&Package, i32)> = if decl.setup_ref > 0 {
            Some((package, decl.setup_ref))
        } else if let Some(ref sp) = setup_path {
            lookup_external(sp)
        } else {
            None
        };

        let mut materials = Vec::new();
        if let Some((setup_pkg, setup_exp)) = setup_target
            && let Ok(setup_tags) =
                props::read_tagged(setup_pkg, setup_exp, ORDINARY_PREFIX, &TerrainArrayTyper)
            && let Some(PropValue::Array(filtered_list)) =
                find_prop(&setup_tags.entries, "Materials")
        {
            for filtered in filtered_list {
                let PropValue::Struct { fields, .. } = filtered else {
                    continue;
                };
                let Some(tm_ref) = prop_object(fields, "Material") else {
                    continue;
                };
                if tm_ref == 0 {
                    continue;
                }
                let Ok(tm_path) = setup_pkg.path_of(tm_ref) else {
                    continue;
                };
                let tm_target = if tm_ref > 0 {
                    Some((setup_pkg, tm_ref))
                } else {
                    lookup_external(&tm_path)
                };
                let Some((tm_pkg, tm_exp)) = tm_target else {
                    materials.push(TerrainMaterialInfo {
                        terrain_material_ref: tm_ref,
                        terrain_material_path: tm_path,
                        material_ref: 0,
                        material_path: None,
                        diffuse_texture_path: None,
                        mapping_scale: None,
                        mapping_pan_u: 0.0,
                        mapping_pan_v: 0.0,
                        mapping_rotation: 0.0,
                        local_to_mapping: None,
                    });
                    continue;
                };
                let Ok(tm_tags) =
                    props::read_tagged(tm_pkg, tm_exp, ORDINARY_PREFIX, &TerrainArrayTyper)
                else {
                    continue;
                };
                let te = &tm_tags.entries;
                let mat_ref = prop_object(te, "Material").unwrap_or(0);
                let mat_path = if mat_ref != 0 {
                    tm_pkg.path_of(mat_ref).ok()
                } else {
                    None
                };
                let diffuse = if mat_ref != 0 {
                    resolve_material_diffuse(tm_pkg, mat_ref, &mut lookup_external)
                } else {
                    None
                };
                materials.push(TerrainMaterialInfo {
                    terrain_material_ref: tm_ref,
                    terrain_material_path: tm_path,
                    material_ref: mat_ref,
                    material_path: mat_path,
                    diffuse_texture_path: diffuse,
                    mapping_scale: prop_float(te, "MappingScale"),
                    mapping_pan_u: prop_float(te, "MappingPanU").unwrap_or(0.0),
                    mapping_pan_v: prop_float(te, "MappingPanV").unwrap_or(0.0),
                    mapping_rotation: prop_float(te, "MappingRotation").unwrap_or(0.0),
                    local_to_mapping: parse_local_to_mapping(te),
                });
            }
        }

        resolved.push(ResolvedTerrainLayer {
            layer_index,
            name: decl.name.clone(),
            alpha_map_index: decl.alpha_map_index,
            hidden: decl.hidden,
            setup_path,
            materials,
        });
    }
    Ok(resolved)
}

// ----------------------------------------------------------------------------------------- mesh construction

/// One candidate weight channel aligned to the terrain's `weight_width x weight_height` grid.
struct WeightChannel<'a> {
    info: TerrainLayerInfo,
    data: &'a [u8],
}

fn resolve_weight_channels<'a>(
    package: Option<&Package>,
    terrain: &'a DecodedTerrain,
    resolved_layers: &[ResolvedTerrainLayer],
) -> (WeightSource, Vec<WeightChannel<'a>>) {
    let Some(weight_len) = terrain.weight_width.checked_mul(terrain.weight_height) else {
        return (WeightSource::SingleLayerFallback, Vec::new());
    };

    // 1. Primary: cooked WeightedMaterials (corroborated on all 8 installed Sanctuary terrains).
    if let Some(ref weighted) = terrain.weighted_materials {
        let mut channels = Vec::new();
        for (slot, entry) in weighted.entries.iter().enumerate() {
            if entry.data.len() != weight_len {
                continue;
            }
            let tm_path = package.and_then(|p| p.path_of(entry.terrain_material).ok());
            let wm_path = package.and_then(|p| p.path_of(entry.weightmap_texture).ok());
            let matched = resolved_layers.iter().find_map(|layer| {
                layer
                    .materials
                    .iter()
                    .find(|m| {
                        m.terrain_material_ref == entry.terrain_material
                            || tm_path
                                .as_deref()
                                .is_some_and(|p| p == m.terrain_material_path)
                    })
                    .map(|m| (layer, m))
            });
            if let Some((layer, mat)) = matched {
                if layer.hidden {
                    continue;
                }
                channels.push(WeightChannel {
                    info: TerrainLayerInfo {
                        layer_index: layer.layer_index,
                        name: layer.name.clone(),
                        terrain_material_path: Some(mat.terrain_material_path.clone()),
                        material_path: mat.material_path.clone(),
                        diffuse_texture_path: mat.diffuse_texture_path.clone(),
                        uv: mat.effective_uv_mapping(),
                        weightmap_texture_ref: Some(entry.weightmap_texture),
                        weightmap_path: wm_path,
                    },
                    data: &entry.data,
                });
            } else {
                channels.push(WeightChannel {
                    info: TerrainLayerInfo {
                        layer_index: slot,
                        name: format!("WeightedMaterial_{slot}"),
                        terrain_material_path: tm_path,
                        material_path: None,
                        diffuse_texture_path: None,
                        uv: TerrainUvMapping::default(),
                        weightmap_texture_ref: Some(entry.weightmap_texture),
                        weightmap_path: wm_path,
                    },
                    data: &entry.data,
                });
            }
        }
        if !channels.is_empty() {
            return (WeightSource::WeightedMaterials, channels);
        }
    }

    // 2. Secondary: per-layer AlphaMaps.
    if let Some(ref alpha) = terrain.alpha_maps {
        let mut channels = Vec::new();
        for layer in resolved_layers {
            if layer.hidden {
                continue;
            }
            let Ok(idx) = usize::try_from(layer.alpha_map_index) else {
                continue;
            };
            let Some(data) = alpha.maps.get(idx) else {
                continue;
            };
            if data.len() != weight_len {
                continue;
            }
            let mat = layer.materials.first();
            channels.push(WeightChannel {
                info: TerrainLayerInfo {
                    layer_index: layer.layer_index,
                    name: layer.name.clone(),
                    terrain_material_path: mat.map(|m| m.terrain_material_path.clone()),
                    material_path: mat.and_then(|m| m.material_path.clone()),
                    diffuse_texture_path: mat.and_then(|m| m.diffuse_texture_path.clone()),
                    uv: mat.map_or_else(TerrainUvMapping::default, TerrainMaterialInfo::effective_uv_mapping),
                    weightmap_texture_ref: None,
                    weightmap_path: None,
                },
                data,
            });
        }
        if !channels.is_empty() {
            return (WeightSource::AlphaMaps, channels);
        }
    }

    // 3. Single-layer fallback.
    (WeightSource::SingleLayerFallback, Vec::new())
}

/// Computes the unit world-space normal at height-grid vertex `(x, y)` by transforming the central
/// finite-difference patch tangents through `affine` (handles rotation, non-uniform scale, and
/// mirroring).
fn vertex_world_normal(terrain: &DecodedTerrain, affine: &Affine, x: usize, y: usize) -> [f32; 3] {
    if terrain.width == 0 || terrain.height == 0 {
        return [0.0, 0.0, 1.0];
    }
    let xl = x.saturating_sub(1);
    let xr = x.saturating_add(1).min(terrain.width - 1);
    let yl = y.saturating_sub(1);
    let yr = y.saturating_add(1).min(terrain.height - 1);
    let dx_span = (xr - xl).max(1) as f64;
    let dy_span = (yr - yl).max(1) as f64;
    let height_at = |hx: usize, hy: usize| -> Option<f64> {
        let idx = hy.checked_mul(terrain.width)?.checked_add(hx)?;
        terrain.heights.get(idx).map(|&h| f64::from(h))
    };
    let (Some(h_xl), Some(h_xr), Some(h_yl), Some(h_yr)) = (
        height_at(xl, y),
        height_at(xr, y),
        height_at(x, yl),
        height_at(x, yr),
    ) else {
        return [0.0, 0.0, 1.0];
    };
    let dz_dx = (h_xr - h_xl) / (HEIGHT_SCALE * dx_span);
    let dz_dy = (h_yr - h_yl) / (HEIGHT_SCALE * dy_span);

    let tx = affine.direction([1.0, 0.0, dz_dx]);
    let ty = affine.direction([0.0, 1.0, dz_dy]);
    let mut n = [
        tx[1] * ty[2] - tx[2] * ty[1],
        tx[2] * ty[0] - tx[0] * ty[2],
        tx[0] * ty[1] - tx[1] * ty[0],
    ];
    if affine.mirrors() {
        n = [-n[0], -n[1], -n[2]];
    }
    let len = sqrt_f64(n[0] * n[0] + n[1] * n[1] + n[2] * n[2]);
    if len.is_finite() && len > 1e-12 {
        [to_f32(n[0] / len), to_f32(n[1] / len), to_f32(n[2] / len)]
    } else {
        [0.0, 0.0, 1.0]
    }
}

/// Two triangles per visible cell, wound CCW in NDC for `ow-host`'s `FRONT_FACE = FrontFace::Ccw`
/// (`tools/prepare_terrain.py` `cell_faces`: `((a, c, b), (b, c, d))` if flipped else `((a, c, d), (a, d, b))`).
fn cell_triangles(
    x: usize,
    y: usize,
    flipped: bool,
    lw: usize,
    x0: usize,
    y0: usize,
    mirrored: bool,
) -> [[u32; 3]; 2] {
    let a = ((y - y0) * lw + (x - x0)) as u32;
    let b = a + 1;
    let c = a + lw as u32;
    let d = c + 1;
    let tris = if flipped {
        [[a, c, b], [b, c, d]]
    } else {
        [[a, c, d], [a, d, b]]
    };
    if mirrored {
        [[tris[0][0], tris[0][2], tris[0][1]], [tris[1][0], tris[1][2], tris[1][1]]]
    } else {
        tris
    }
}

/// Builds an indexed world-space [`TerrainMesh`] for a rectangular section `[x0, y0, sx, sy]`
/// using the provided visible `cells` (or derived directly from `terrain.info_data` when `cells`
/// is `None`).
#[allow(clippy::too_many_arguments)]
fn build_section_mesh(
    package: Option<&Package>,
    terrain: &DecodedTerrain,
    resolved_layers: &[ResolvedTerrainLayer],
    section: [usize; 4],
    explicit_cells: Option<&[TerrainCell]>,
    name: String,
) -> Result<TerrainMesh, TerrainError> {
    let [x0, y0, sx, sy] = section;
    if sx == 0
        || sy == 0
        || x0.checked_add(sx).is_none_or(|e| e >= terrain.width)
        || y0.checked_add(sy).is_none_or(|e| e >= terrain.height)
    {
        return Err(TerrainError::SectionOutOfBounds);
    }
    let lw = sx + 1;
    let lh = sy + 1;
    let vertex_count = lw.checked_mul(lh).ok_or(TerrainError::SectionOutOfBounds)?;
    if vertex_count > MAX_SAMPLES || u32::try_from(vertex_count).is_err() {
        return Err(TerrainError::SampleBudgetExceeded {
            samples: vertex_count,
            limit: MAX_SAMPLES,
        });
    }

    let affine = terrain.transform.affine()?;
    let mirrored = affine.mirrors();
    let (weight_source, all_channels) = resolve_weight_channels(package, terrain, resolved_layers);

    // Select up to MAX_BLEND_LAYERS channels with highest total weight over this section.
    let mut selected_indices: Vec<usize> = (0..all_channels.len()).collect();
    let dropped_layers = all_channels.len().saturating_sub(MAX_BLEND_LAYERS);
    if all_channels.len() > MAX_BLEND_LAYERS {
        let tess = terrain.weightmap_tessellation;
        let mut totals: Vec<(usize, u64)> = (0..all_channels.len())
            .map(|ci| {
                let data = all_channels[ci].data;
                let mut sum = 0u64;
                for vy in y0..y0 + lh {
                    let wy = vy * tess;
                    for vx in x0..x0 + lw {
                        let wx = vx * tess;
                        if let Some(&w) = data.get(wy * terrain.weight_width + wx) {
                            sum += u64::from(w);
                        }
                    }
                }
                (ci, sum)
            })
            .collect();
        // Deterministic descending weight order, preserving original index on ties.
        totals.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        selected_indices = totals
            .into_iter()
            .take(MAX_BLEND_LAYERS)
            .map(|(ci, _)| ci)
            .collect();
        selected_indices.sort_unstable();
    }

    let mut layers: Vec<TerrainLayerInfo> = selected_indices
        .iter()
        .map(|&ci| all_channels[ci].info.clone())
        .collect();
    if layers.is_empty() {
        // Fallback layer descriptor from first visible layer with a material, if any.
        let fallback = resolved_layers
            .iter()
            .find(|l| !l.hidden && !l.materials.is_empty())
            .or_else(|| resolved_layers.iter().find(|l| !l.hidden))
            .or_else(|| resolved_layers.first());
        if let Some(l) = fallback {
            let mat = l.materials.first();
            layers.push(TerrainLayerInfo {
                layer_index: l.layer_index,
                name: l.name.clone(),
                terrain_material_path: mat.map(|m| m.terrain_material_path.clone()),
                material_path: mat.and_then(|m| m.material_path.clone()),
                diffuse_texture_path: mat.and_then(|m| m.diffuse_texture_path.clone()),
                uv: mat.map_or_else(TerrainUvMapping::default, TerrainMaterialInfo::effective_uv_mapping),
                weightmap_texture_ref: None,
                weightmap_path: None,
            });
        } else {
            layers.push(TerrainLayerInfo {
                layer_index: 0,
                name: "Default".to_string(),
                terrain_material_path: None,
                material_path: None,
                diffuse_texture_path: None,
                uv: TerrainUvMapping::default(),
                weightmap_texture_ref: None,
                weightmap_path: None,
            });
        }
    }

    let mut vertices = Vec::new();
    vertices
        .try_reserve_exact(vertex_count)
        .map_err(|_| TerrainError::SampleBudgetExceeded {
            samples: vertex_count,
            limit: MAX_SAMPLES,
        })?;
    let mut bounds_min = [f32::INFINITY; 3];
    let mut bounds_max = [f32::NEG_INFINITY; 3];
    let tess = terrain.weightmap_tessellation;

    for vy in y0..y0 + lh {
        let wy = vy
            .checked_mul(tess)
            .ok_or(TerrainError::SectionOutOfBounds)?;
        for vx in x0..x0 + lw {
            let wx = vx
                .checked_mul(tess)
                .ok_or(TerrainError::SectionOutOfBounds)?;
            let local_z = terrain
                .local_z(vx, vy)
                .ok_or(TerrainError::SectionOutOfBounds)?;
            let wp = affine.point([vx as f64, vy as f64, local_z]);
            let position = [to_f32(wp[0]), to_f32(wp[1]), to_f32(wp[2])];
            let normal = vertex_world_normal(terrain, &affine, vx, vy);
            let uv = [vx as f32, vy as f32];
            if !position.iter().all(|v| v.is_finite())
                || !normal.iter().all(|v| v.is_finite())
                || !uv.iter().all(|v| v.is_finite())
            {
                return Err(TerrainError::NonFiniteVertex);
            }

            let mut raw_weights = [0.0f64; MAX_BLEND_LAYERS];
            let mut layer_indices = [0u32; MAX_BLEND_LAYERS];
            if selected_indices.is_empty() {
                raw_weights[0] = 1.0;
            } else {
                for (slot, &ci) in selected_indices.iter().enumerate() {
                    layer_indices[slot] = slot as u32;
                    let w_idx = wy
                        .checked_mul(terrain.weight_width)
                        .and_then(|r| r.checked_add(wx));
                    let sample = w_idx
                        .and_then(|i| all_channels.get(ci)?.data.get(i))
                        .copied()
                        .unwrap_or(0);
                    raw_weights[slot] = f64::from(sample) / 255.0;
                }
            }
            let sum: f64 = raw_weights.iter().sum();
            let layer_weights = if sum > 1e-9 {
                [
                    to_f32(raw_weights[0] / sum),
                    to_f32(raw_weights[1] / sum),
                    to_f32(raw_weights[2] / sum),
                    to_f32(raw_weights[3] / sum),
                ]
            } else {
                [1.0, 0.0, 0.0, 0.0]
            };
            if !layer_weights.iter().all(|v| v.is_finite()) {
                return Err(TerrainError::NonFiniteVertex);
            }

            for k in 0..3 {
                if position[k] < bounds_min[k] {
                    bounds_min[k] = position[k];
                }
                if position[k] > bounds_max[k] {
                    bounds_max[k] = position[k];
                }
            }

            vertices.push(TerrainVertex {
                position,
                normal,
                uv,
                layer_weights,
                layer_indices,
            });
        }
    }

    let total_section_cells = sx.checked_mul(sy).ok_or(TerrainError::SectionOutOfBounds)?;
    let index_cap = total_section_cells
        .checked_mul(6)
        .ok_or(TerrainError::SectionOutOfBounds)?;
    let mut indices = Vec::new();
    indices
        .try_reserve_exact(index_cap)
        .map_err(|_| TerrainError::SampleBudgetExceeded {
            samples: index_cap,
            limit: MAX_SAMPLES,
        })?;
    let mut visible_cells = 0usize;

    if let Some(cells) = explicit_cells {
        for cell in cells {
            if cell.x < x0 || cell.x >= x0 + sx || cell.y < y0 || cell.y >= y0 + sy {
                return Err(TerrainError::SectionOutOfBounds);
            }
            for tri in cell_triangles(
                cell.x,
                cell.y,
                cell.flipped_diagonal,
                lw,
                x0,
                y0,
                mirrored,
            ) {
                indices.extend_from_slice(&tri);
            }
            visible_cells += 1;
        }
    } else {
        for cy in y0..y0 + sy {
            for cx in x0..x0 + sx {
                let flag = terrain
                    .info_at(cx, cy)
                    .ok_or(TerrainError::SectionOutOfBounds)?;
                if flag & INFO_FLAG_HOLE != 0 {
                    continue;
                }
                let flipped = flag & INFO_FLAG_FLIP_DIAGONAL != 0;
                for tri in cell_triangles(cx, cy, flipped, lw, x0, y0, mirrored) {
                    indices.extend_from_slice(&tri);
                }
                visible_cells += 1;
            }
        }
    }

    let skipped_hole_cells = total_section_cells.saturating_sub(visible_cells);
    let skipped_hole_triangles = skipped_hole_cells.saturating_mul(2);
    let triangle_count = indices.len() / 3;
    if triangle_count == 0 {
        return Err(TerrainError::EmptyMesh);
    }

    Ok(TerrainMesh {
        name,
        vertices,
        indices,
        layers,
        bounds_min,
        bounds_max,
        triangle_count,
        skipped_hole_cells,
        skipped_hole_triangles,
        dropped_layers,
        weight_source,
        cast_dynamic_shadow: terrain.cast_dynamic_shadow,
    })
}

/// Builds a single world-space [`TerrainMesh`] covering the entire `terrain` patch grid.
///
/// When `components` is `Some`, validates that the component geometries tile the terrain patch
/// grid once and emits only their validated cells; when `None`, emits cells directly from
/// `terrain.info_data` (respecting `INFO_FLAG_HOLE` and `INFO_FLAG_FLIP_DIAGONAL`).
pub fn build_terrain_mesh(
    package: Option<&Package>,
    terrain: &DecodedTerrain,
    resolved_layers: &[ResolvedTerrainLayer],
    components: Option<&[DecodedComponentGeometry]>,
) -> Result<TerrainMesh, TerrainError> {
    if let Some(geoms) = components {
        validate_component_tiling(terrain, geoms)?;
        let merged_cells: Vec<TerrainCell> = geoms
            .iter()
            .flat_map(|g| g.cells.iter().copied())
            .collect();
        build_section_mesh(
            package,
            terrain,
            resolved_layers,
            [0, 0, terrain.patches_x, terrain.patches_y],
            Some(&merged_cells),
            terrain.path.clone(),
        )
    } else {
        build_section_mesh(
            package,
            terrain,
            resolved_layers,
            [0, 0, terrain.patches_x, terrain.patches_y],
            None,
            terrain.path.clone(),
        )
    }
}

/// Builds a world-space [`TerrainMesh`] for one validated [`DecodedComponentGeometry`] section.
pub fn build_component_mesh(
    package: Option<&Package>,
    terrain: &DecodedTerrain,
    resolved_layers: &[ResolvedTerrainLayer],
    geometry: &DecodedComponentGeometry,
    name: String,
) -> Result<TerrainMesh, TerrainError> {
    build_section_mesh(
        package,
        terrain,
        resolved_layers,
        geometry.section,
        Some(&geometry.cells),
        name,
    )
}

/// Convenience entry point: decodes an `Engine.Terrain` export, resolves its layers within
/// `package`, validates its owned `TerrainComponents` when present in `package`, and builds its
/// world-space [`TerrainMesh`].
pub fn decode_terrain_mesh(package: &Package, export_index: i32) -> Result<TerrainMesh, TerrainError> {
    let terrain = decode_terrain(package, export_index)?;
    let layers = resolve_terrain_layers(package, &terrain)?;
    if !terrain.components.is_empty() {
        let mut geometries = Vec::new();
        geometries
            .try_reserve_exact(terrain.components.len())
            .map_err(|_| TerrainError::SampleBudgetExceeded {
                samples: terrain.components.len(),
                limit: MAX_SAMPLES,
            })?;
        for &comp_ref in &terrain.components {
            let comp = decode_terrain_component(package, comp_ref)?;
            let geom = decode_component_geometry(package, &terrain, &comp)?;
            validate_leaf_coverage(&comp, &geom)?;
            geometries.push(geom);
        }
        build_terrain_mesh(Some(package), &terrain, &layers, Some(&geometries))
    } else {
        build_terrain_mesh(Some(package), &terrain, &layers, None)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod deco_layer_tests {
    use super::*;
    use ow_package::testkit::PackageBuilder;

    fn vec3_bytes(v: [f32; 3]) -> Vec<u8> {
        v.iter().flat_map(|c| c.to_le_bytes()).collect()
    }

    #[test]
    fn decodes_cooked_deco_layers_factory_static_mesh_and_samples_grounded_clutter() {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let cls_terrain = b.add_import("Engine", "Class", 0, "Terrain");
        let cls_factory = b.add_import("Engine", "Class", 0, "StaticMeshComponentFactory");
        let cls_sm = b.add_import("Engine", "Class", 0, "StaticMesh");

        let sm_rock = b.add_export(cls_sm, "SM_SynthRock_01", vec![0u8; 4]);
        let sm_shrub = b.add_export(cls_sm, "SM_SynthShrub_01", vec![0u8; 4]);

        // Factory export carrying StaticMesh tag at ORDINARY_PREFIX (4 bytes, Engine.upk layout).
        let mut fac_payload = vec![0u8; ORDINARY_PREFIX];
        fac_payload.extend(b.object_tag("StaticMesh", sm_rock));
        fac_payload.extend(b.none());
        let fac_rock = b.add_export(cls_factory, "StaticMeshComponentFactory_0", fac_payload);

        // Decoration 0: references StaticMeshComponentFactory_0 (resolves SM_SynthRock_01 via tags).
        let mut dec0 = Vec::new();
        dec0.extend(b.object_tag("Factory", fac_rock));
        dec0.extend(b.float_tag("MinScale", 0.75));
        dec0.extend(b.float_tag("MaxScale", 1.65));
        dec0.extend(b.float_tag("Density", 2.0));
        dec0.extend(b.float_tag("SlopeRotationBlend", 0.85));
        dec0.extend(b.int_tag("RandSeed", 42));
        dec0.extend(b.none());

        // Decoration 1: references StaticMesh directly via Factory (also exercises inverted Min/Max clamp).
        let mut dec1 = Vec::new();
        dec1.extend(b.object_tag("Factory", sm_shrub));
        dec1.extend(b.float_tag("MinScale", 1.25));
        dec1.extend(b.float_tag("MaxScale", 0.60));
        dec1.extend(b.float_tag("Density", 1.5));
        dec1.extend(b.float_tag("SlopeRotationBlend", 0.15));
        dec1.extend(b.int_tag("RandSeed", 1337));
        dec1.extend(b.none());

        // DecoLayer 0 masked by AlphaMapIndex = 1; DecoLayer 1 unmasked (AlphaMapIndex = -1).
        let mut deco_layers_body = Vec::new();
        deco_layers_body.extend(b.str_tag("Name", "ArcticRocks"));
        deco_layers_body.extend(b.array_tag("Decorations", 1, &dec0));
        deco_layers_body.extend(b.int_tag("AlphaMapIndex", 1));
        deco_layers_body.extend(b.none());

        deco_layers_body.extend(b.str_tag("Name", "FrozenShrubs"));
        deco_layers_body.extend(b.array_tag("Decorations", 1, &dec1));
        deco_layers_body.extend(b.int_tag("AlphaMapIndex", -1));
        deco_layers_body.extend(b.none());

        // One base material layer (AlphaMapIndex = 0) so AlphaMaps carries 2 maps: [0]=base, [1]=deco mask.
        let mut layer_body = Vec::new();
        layer_body.extend(b.str_tag("Name", "BaseSnow"));
        layer_body.extend(b.int_tag("AlphaMapIndex", 0));
        layer_body.extend(b.bool_tag("Hidden", false));
        layer_body.extend(b.none());

        // 4x4 patches (5x5 vertices), linear slope along +X: local_z = x (dz/dx = 1).
        let px = 4usize;
        let py = 4usize;
        let w = px + 1;
        let h = py + 1;
        let mut heights = Vec::with_capacity(w * h);
        for _y in 0..h {
            for x in 0..w {
                heights.push((32768 + (x as u16) * 128) as u16);
            }
        }
        // Cell (0, 0) is a hole; cell (2, 1) has flipped diagonal.
        let mut info_data = vec![0u8; w * h];
        info_data[0] = INFO_FLAG_HOLE;
        info_data[1 * w + 2] = INFO_FLAG_FLIP_DIAGONAL;

        // AlphaMap 0 = uniform 255; AlphaMap 1 = 0 for x <= 1, 255 for x >= 2.
        let alpha_base = vec![255u8; w * h];
        let mut alpha_deco = vec![0u8; w * h];
        for y in 0..h {
            for x in 0..w {
                if x >= 2 {
                    alpha_deco[y * w + x] = 255;
                }
            }
        }

        let mut tp = vec![0u8; TERRAIN_PREFIX];
        tp.extend(b.int_tag("NumPatchesX", px as i32));
        tp.extend(b.int_tag("NumPatchesY", py as i32));
        tp.extend(b.struct_tag("Location", "Vector", &vec3_bytes([500.0, -250.0, 100.0])));
        tp.extend(b.float_tag("DrawScale", 1.0));
        tp.extend(b.struct_tag("DrawScale3D", "Vector", &vec3_bytes([200.0, 200.0, 100.0])));
        tp.extend(b.array_tag("Layers", 1, &layer_body));
        tp.extend(b.array_tag("DecoLayers", 2, &deco_layers_body));
        tp.extend(b.none());

        tp.extend((heights.len() as u32).to_le_bytes());
        for &hs in &heights {
            tp.extend(hs.to_le_bytes());
        }
        tp.extend((info_data.len() as u32).to_le_bytes());
        tp.extend_from_slice(&info_data);

        // AlphaMaps tail with 2 maps matching max_alpha_count = 2.
        tp.extend(2u32.to_le_bytes());
        tp.extend((alpha_base.len() as u32).to_le_bytes());
        tp.extend_from_slice(&alpha_base);
        tp.extend((alpha_deco.len() as u32).to_le_bytes());
        tp.extend_from_slice(&alpha_deco);

        let tref = b.add_export(cls_terrain, "Terrain_DecoSynth", tp);
        let pkg = Package::from_decoded(Default::default(), "SynthDeco".into(), b.build()).unwrap();

        let decoded = decode_terrain(&pkg, tref).unwrap();
        assert_eq!(decoded.deco_layers().len(), 2);
        assert_eq!(decoded.deco_layers, decoded.deco_layers());

        let dl0 = &decoded.deco_layers[0];
        assert_eq!(dl0.name, "ArcticRocks");
        assert_eq!(dl0.alpha_map_index, 1);
        assert_eq!(dl0.decorations.len(), 1);
        let d0 = &dl0.decorations[0];
        assert_eq!(d0.factory_ref, fac_rock);
        assert_eq!(d0.factory_path.as_deref(), Some("StaticMeshComponentFactory_0"));
        assert_eq!(d0.static_mesh_ref, sm_rock);
        assert_eq!(d0.static_mesh_path.as_deref(), Some("SM_SynthRock_01"));
        assert_eq!(d0.min_scale, 0.75);
        assert_eq!(d0.max_scale, 1.65);
        assert_eq!(d0.density, 2.0);
        assert!((d0.slope_rotation_blend - 0.85).abs() < 1e-6);
        assert_eq!(d0.rand_seed, 42);

        let dl1 = &decoded.deco_layers[1];
        assert_eq!(dl1.name, "FrozenShrubs");
        assert_eq!(dl1.alpha_map_index, -1);
        let d1 = &dl1.decorations[0];
        assert_eq!(d1.static_mesh_ref, sm_shrub);
        assert_eq!(d1.static_mesh_path.as_deref(), Some("SM_SynthShrub_01"));
        assert_eq!(d1.min_scale, 0.60);
        assert_eq!(d1.max_scale, 1.25);

        // Deterministic grounded clutter sampling within max_instances.
        let samples_a = decoded.sample_deco_instances(32);
        let samples_b = decoded.sample_deco_instances(32);
        assert_eq!(samples_a, samples_b);
        assert!(!samples_a.is_empty() && samples_a.len() <= 32);

        let mut layer0_n = 0usize;
        let mut layer1_n = 0usize;
        for inst in &samples_a {
            assert!(inst.position.iter().all(|v| v.is_finite()));
            assert!(inst.surface_normal.iter().all(|v| v.is_finite()));
            assert!(inst.aligned_up.iter().all(|v| v.is_finite()));
            assert!(inst.yaw_rad.is_finite() && inst.yaw_rad >= 0.0 && inst.yaw_rad < std::f32::consts::TAU);
            assert!(inst.alpha_weight > 0.0 && inst.alpha_weight <= 1.0);

            // World X = 500 + 200*px, World Y = -250 + 200*py, World Z = 100 + 100*px.
            let patch_x = (f64::from(inst.position[0]) - 500.0) / 200.0;
            let patch_y = (f64::from(inst.position[1]) + 250.0) / 200.0;
            assert!((0.0..=4.0).contains(&patch_x) && (0.0..=4.0).contains(&patch_y));
            // Must never land inside hole cell (0, 0).
            assert!(
                !(patch_x < 1.0 && patch_y < 1.0),
                "instance landed inside hole cell (0, 0): pos={:?}",
                inst.position
            );
            // Exact grounding to terrain height on linear slope Z = 100 + 100 * patch_x.
            let expected_z = 100.0 + 100.0 * patch_x;
            assert!(
                (f64::from(inst.position[2]) - expected_z).abs() < 1e-3,
                "instance Z {:?} disagrees with terrain height {expected_z:?}",
                inst.position[2]
            );
            // Unit-length surface_normal and aligned_up.
            let n_len = sqrt_f64(
                f64::from(inst.surface_normal[0]) * f64::from(inst.surface_normal[0])
                    + f64::from(inst.surface_normal[1]) * f64::from(inst.surface_normal[1])
                    + f64::from(inst.surface_normal[2]) * f64::from(inst.surface_normal[2]),
            );
            let up_len = sqrt_f64(
                f64::from(inst.aligned_up[0]) * f64::from(inst.aligned_up[0])
                    + f64::from(inst.aligned_up[1]) * f64::from(inst.aligned_up[1])
                    + f64::from(inst.aligned_up[2]) * f64::from(inst.aligned_up[2]),
            );
            assert!((n_len - 1.0).abs() < 1e-4 && (up_len - 1.0).abs() < 1e-4);

            if inst.deco_layer_index == 0 {
                layer0_n += 1;
                assert_eq!(inst.static_mesh_path.as_deref(), Some("SM_SynthRock_01"));
                assert!((0.75..=1.65).contains(&inst.scale));
                // AlphaMap 1 is 0 for x <= 1, so Layer 0 must never spawn on x < 1.0.
                assert!(
                    patch_x >= 1.0,
                    "AlphaMap 1 masked out x < 1.0, got patch_x={patch_x:?}"
                );
                // High SlopeRotationBlend (0.85) tilts aligned_up clearly toward -X normal.
                assert!(inst.aligned_up[0] < -0.30);
            } else {
                layer1_n += 1;
                assert_eq!(inst.static_mesh_path.as_deref(), Some("SM_SynthShrub_01"));
                assert!((0.60..=1.25).contains(&inst.scale));
                // Low SlopeRotationBlend (0.15) stays mostly vertical (+Z).
                assert!(inst.aligned_up[2] > 0.98);
            }
        }
        assert!(layer0_n > 0 && layer1_n > 0, "both deco layers must be represented");
    }

    #[test]
    fn missing_and_empty_deco_layers_decode_cleanly_without_error() {
        let build_plain = |include_empty_tag: bool| -> DecodedTerrain {
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let cls_terrain = b.add_import("Engine", "Class", 0, "Terrain");
            let mut tp = vec![0u8; TERRAIN_PREFIX];
            tp.extend(b.int_tag("NumPatchesX", 2));
            tp.extend(b.int_tag("NumPatchesY", 2));
            if include_empty_tag {
                tp.extend(b.array_tag("DecoLayers", 0, &[]));
            }
            tp.extend(b.none());
            tp.extend(9u32.to_le_bytes());
            for _ in 0..9 {
                tp.extend(32768u16.to_le_bytes());
            }
            tp.extend(9u32.to_le_bytes());
            tp.extend([0u8; 9]);
            let tref = b.add_export(cls_terrain, "Terrain_NoDeco", tp);
            let pkg =
                Package::from_decoded(Default::default(), "NoDecoPkg".into(), b.build()).unwrap();
            decode_terrain(&pkg, tref).unwrap()
        };

        let missing = build_plain(false);
        assert!(missing.deco_layers.is_empty());
        assert!(missing.deco_layers().is_empty());
        assert!(missing.sample_deco_instances(64).is_empty());

        let empty = build_plain(true);
        assert!(empty.deco_layers.is_empty());
        assert!(empty.sample_deco_instances(64).is_empty());
        assert!(empty.sample_deco_instances(0).is_empty());
    }

    #[test]
    fn deco_layers_cooked_instances_and_capped_coprime_distribution() {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let cls_terrain = b.add_import("Engine", "Class", 0, "Terrain");
        let cls_sm = b.add_import("Engine", "Class", 0, "StaticMesh");
        let sm_tuft = b.add_export(cls_sm, "SM_TundraGrass", vec![0u8; 4]);

        // Pre-baked TerrainDecorationInstance list: one valid at (2.5, 3.5), one inside hole (0.5, 0.5).
        let mut inst_body = Vec::new();
        inst_body.extend(b.float_tag("X", 2.5));
        inst_body.extend(b.float_tag("Y", 3.5));
        inst_body.extend(b.float_tag("Scale", 1.35));
        inst_body.extend(b.int_tag("Yaw", 16_384));
        inst_body.extend(b.none());

        inst_body.extend(b.float_tag("X", 0.5));
        inst_body.extend(b.float_tag("Y", 0.5));
        inst_body.extend(b.float_tag("Scale", 1.0));
        inst_body.extend(b.int_tag("Yaw", 0));
        inst_body.extend(b.none());

        let mut dec_baked = Vec::new();
        dec_baked.extend(b.object_tag("StaticMesh", sm_tuft));
        dec_baked.extend(b.float_tag("Density", 0.0));
        dec_baked.extend(b.array_tag("Instances", 2, &inst_body));
        dec_baked.extend(b.none());

        let mut dec_dense = Vec::new();
        dec_dense.extend(b.object_tag("StaticMesh", sm_tuft));
        dec_dense.extend(b.float_tag("MinScale", 0.8));
        dec_dense.extend(b.float_tag("MaxScale", 1.4));
        dec_dense.extend(b.float_tag("Density", 1.0));
        dec_dense.extend(b.int_tag("RandSeed", 7));
        dec_dense.extend(b.none());

        let mut deco_body = Vec::new();
        deco_body.extend(b.str_tag("Name", "BakedTufts"));
        deco_body.extend(b.array_tag("Decorations", 1, &dec_baked));
        deco_body.extend(b.int_tag("AlphaMapIndex", -1));
        deco_body.extend(b.none());

        deco_body.extend(b.str_tag("Name", "ScatteredTufts"));
        deco_body.extend(b.array_tag("Decorations", 1, &dec_dense));
        deco_body.extend(b.int_tag("AlphaMapIndex", -1));
        deco_body.extend(b.none());

        // 12x12 patch grid with cell (0, 0) marked as a hole.
        let px = 12usize;
        let py = 12usize;
        let w = px + 1;
        let h = py + 1;
        let heights = vec![32768u16; w * h];
        let mut info_data = vec![0u8; w * h];
        info_data[0] = INFO_FLAG_HOLE;

        let mut tp = vec![0u8; TERRAIN_PREFIX];
        tp.extend(b.int_tag("NumPatchesX", px as i32));
        tp.extend(b.int_tag("NumPatchesY", py as i32));
        tp.extend(b.struct_tag("DrawScale3D", "Vector", &vec3_bytes([100.0, 100.0, 100.0])));
        tp.extend(b.array_tag("DecoLayers", 2, &deco_body));
        tp.extend(b.none());
        tp.extend((heights.len() as u32).to_le_bytes());
        for &hs in &heights {
            tp.extend(hs.to_le_bytes());
        }
        tp.extend((info_data.len() as u32).to_le_bytes());
        tp.extend_from_slice(&info_data);

        let tref = b.add_export(cls_terrain, "Terrain_GridDeco", tp);
        let pkg = Package::from_decoded(Default::default(), "GridDeco".into(), b.build()).unwrap();
        let decoded = decode_terrain(&pkg, tref).unwrap();
        assert_eq!(decoded.deco_layers[0].decorations[0].cooked_instances.len(), 2);

        // Cap at 20 instances: layer 0 emits only the 1 non-hole baked instance; layer 1 fills up to 20
        // spread across both low and high Y rows (coprime stride avoids row-0 clumping).
        let sampled = decoded.sample_deco_instances(20);
        assert_eq!(sampled.len(), 20);
        let baked: Vec<&TerrainDecoInstance> = sampled
            .iter()
            .filter(|i| i.deco_layer_index == 0)
            .collect();
        assert_eq!(baked.len(), 1, "hole baked instance must be skipped");
        assert!((baked[0].position[0] - 250.0).abs() < 1e-4);
        assert!((baked[0].position[1] - 350.0).abs() < 1e-4);
        assert!((baked[0].scale - 1.35).abs() < 1e-5);
        assert!((baked[0].yaw_rad - std::f32::consts::FRAC_PI_2).abs() < 1e-4);

        let scattered: Vec<&TerrainDecoInstance> = sampled
            .iter()
            .filter(|i| i.deco_layer_index == 1)
            .collect();
        assert_eq!(scattered.len(), 19);
        let min_y = scattered
            .iter()
            .map(|i| i.position[1])
            .fold(f32::INFINITY, f32::min);
        let max_y = scattered
            .iter()
            .map(|i| i.position[1])
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            max_y - min_y > 600.0,
            "coprime sampling should span across the terrain instead of clumping at y=0: min_y={min_y:?} max_y={max_y:?}"
        );
    }
}
