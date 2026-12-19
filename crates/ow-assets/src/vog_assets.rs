//! Owner: lane P5-01. Dynamic runtime extraction of Borderlands 2's Voice of God (VoG)
//! screen-space hologram overlay assets from installed cooked packages (`Startup.upk`,
//! `Glacial_Dynamic.upk`, and `WillowGame.upk`):
//! - `GD_Globals.Dialog.DialogGlobals` -> `Behavior_VoGScreenParticle_0` (`ScreenParticleInitParams`:
//!   `Template`, `TemplateScreenParticleMaterial`, `MatParamName`, `TextureMovieParamName`,
//!   `ContentDims`, `ParticleDepth`, `ScalingMode`, `EchoScreenParticleModifiers`)
//! - `FX_ENV_VOG.Particles.Part_VoG_Echo` (`ParticleModuleRequired`, `ParticleModuleSize`,
//!   `ParticleModuleLocation`, `ParticleModuleColor`, `ParticleModuleLifetime`,
//!   `ParticleModuleMaterialByParameter`)
//! - `FX_ENV_VOG.Materials.VOG_Echo_Master` & `FX_ENV_VOG.Materials.Angel_Echo_INST` (blend mode,
//!   lighting model, `Hue`, `EchoOpacity`, `p_fade`, `StaticAmount`, `ScanLinesAmount`, texture slots)
//! - `FX_ENV_VOG.Textures.Echo_Masks` & `FX_ENV_VOG.Textures.electric_light` (decoded RGBA8 from
//!   `Startup.upk` + `CharTextures.tfc`)
//! - `Prop_Electronics.Textures.Tex_StaticAngelMonitor` (real cooked photographic Angel fallback
//!   from `Glacial_Dynamic.upk` + `Textures.tfc` when live Bink 2 frames are unavailable)
//! - `GD_Dialog_NPC.Names.DialogName_Angel` & `GD_Dialog_NPC.Names.DialogName_Lilith`
//!   (`DefaultEchoPortrait` and `EmotePortraits` -> `TextureMovie.MovieName` `.bik` mappings)
//! - `WillowGame.Default__WillowPlayerController.EchoPSCFadeTime` (`0.5 s` fade duration)
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean-room & Verification Status (`AGENTS.md` rules 1, 4, 5, 7, 11):**
//! - Zero game files, pixels, or hardcoded export indices are embedded in this repository; every
//!   export is discovered dynamically by class and object path (ASCII case-insensitive for both
//!   Windows mixed-case and Aspyr Linux lowercase installs) from the player's own installation.
//! - Parameter names, default values, texture channel structures, `ESPSM_FitToVertical`,
//!   `EchoPSCFadeTime = 0.5 s`, and emote-to-`.bik` mappings were observed read-only from installed
//!   cooked packages (`Startup.upk`, `Glacial_Dynamic.upk`, `WillowGame.upk`); how the compiled
//!   D3D9 pixel shader combines every node in the running game remains **UNVERIFIED**.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use ow_core::install::{self, PathCaseError};
use ow_package::package::{Package, PackageError};
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, PropEntry, PropError, PropValue};

use crate::texture::{AssetError, read_texture};

/// Standard tagged-property byte offset on cooked UE3 exports (`4`-byte `NetIndex` header).
const COOKED_PROPERTY_OFFSET: usize = 4;

/// Maximum decoded RGBA8 byte size accepted for one VoG texture (`256 MiB`, matching
/// `crate::texture`).
const MAX_DECODED_TEXTURE_BYTES: usize = 256 * 1024 * 1024;

/// Default `WillowPlayerController.EchoPSCFadeTime` observed in cooked `WillowGame.upk` (`0.5 s`).
pub const DEFAULT_ECHO_PSC_FADE_TIME_SEC: f32 = 0.5;

/// Default `VOG_Echo_Master` / `Angel_Echo_INST` `Hue` linear HDR vector observed in `Startup.upk`.
pub const DEFAULT_VOG_HUE: [f32; 4] = [1.5, 1.8, 3.0, 1.0];

/// Default `VOG_Echo_Master` `EchoOpacity` scalar observed in `Startup.upk`.
pub const DEFAULT_VOG_ECHO_OPACITY: f32 = 1.0;

/// Default `VOG_Echo_Master` `p_fade` scalar observed in `Startup.upk`.
pub const DEFAULT_VOG_P_FADE: f32 = 1.0;

/// Default `VOG_Echo_Master` `StaticAmount` scalar observed in `Startup.upk`.
pub const DEFAULT_VOG_STATIC_AMOUNT: f32 = 0.3;

/// Default `VOG_Echo_Master` `ScanLinesAmount` scalar observed in `Startup.upk`.
pub const DEFAULT_VOG_SCAN_LINES_AMOUNT: f32 = 0.1;

/// Default `Behavior_VoGScreenParticle_0` `ContentDims` observed in `Startup.upk`.
pub const DEFAULT_VOG_CONTENT_DIMS: [f32; 2] = [16.0, 9.0];

/// Default `Behavior_VoGScreenParticle_0` `ParticleDepth` observed in `Startup.upk`.
pub const DEFAULT_VOG_PARTICLE_DEPTH: f32 = 20.0;

/// Default `Part_VoG_Echo.ParticleModuleSize_3.StartSize` observed in `Startup.upk`.
pub const DEFAULT_VOG_START_SIZE: [f32; 3] = [13.3333, 10.0, 0.0];

/// Default `Part_VoG_Echo.ParticleModuleLocation_1.StartLocation` observed in `Startup.upk`.
pub const DEFAULT_VOG_START_LOCATION: [f32; 3] = [0.01, 3.5, 0.0];

/// Default `Part_VoG_Echo.ParticleModuleColor_0.StartColor` observed in `Startup.upk`.
pub const DEFAULT_VOG_START_COLOR: [f32; 3] = [1.0, 1.0, 1.0];

/// Default `Part_VoG_Echo.ParticleModuleColor_0.StartAlpha` observed in `Startup.upk`.
pub const DEFAULT_VOG_START_ALPHA: f32 = 0.9;

/// Default `Part_VoG_Echo.ParticleModuleLifetime_0.Lifetime` observed in `Startup.upk`.
pub const DEFAULT_VOG_LIFETIME_SEC: f32 = 60.0;

const PATH_DIALOG_GLOBALS: &str = "GD_Globals.Dialog.DialogGlobals";
const PATH_BEHAVIOR_VOG_0: &str = "GD_Globals.Dialog.DialogGlobals.Behavior_VoGScreenParticle_0";
const PATH_PART_VOG_ECHO: &str = "FX_ENV_VOG.Particles.Part_VoG_Echo";
const PATH_ANGEL_ECHO_INST: &str = "FX_ENV_VOG.Materials.Angel_Echo_INST";
const PATH_VOG_ECHO_MASTER: &str = "FX_ENV_VOG.Materials.VOG_Echo_Master";
const PATH_ECHO_MASKS: &str = "FX_ENV_VOG.Textures.Echo_Masks";
const PATH_ELECTRIC_LIGHT: &str = "FX_ENV_VOG.Textures.electric_light";
const PATH_DIALOG_NAME_ANGEL: &str = "GD_Dialog_NPC.Names.DialogName_Angel";
const PATH_DIALOG_NAME_LILITH: &str = "GD_Dialog_NPC.Names.DialogName_Lilith";
const PATH_STATIC_ANGEL_MONITOR: &str = "Prop_Electronics.Textures.Tex_StaticAngelMonitor";

// ------------------------------------------------------------------------------------------------ Errors

/// Why extracting VoG screen-particle overlay assets failed.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VogAssetError {
    NotADirectory(PathBuf),
    MissingStartupPackage(PathBuf),
    Package(PackageError),
    Props(PropError),
    Asset(AssetError),
    PathCase(PathCaseError),
    MissingExport {
        package: String,
        object_path: String,
    },
    InvalidTextureDimensions {
        name: String,
        width: u32,
        height: u32,
    },
}

impl fmt::Display for VogAssetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VogAssetError::NotADirectory(path) => {
                write!(f, "{} is not a directory", path.display())
            }
            VogAssetError::MissingStartupPackage(path) => {
                write!(f, "missing required Startup.upk at {}", path.display())
            }
            VogAssetError::Package(err) => write!(f, "{err}"),
            VogAssetError::Props(err) => write!(f, "{err}"),
            VogAssetError::Asset(err) => write!(f, "{err}"),
            VogAssetError::PathCase(err) => write!(f, "{err}"),
            VogAssetError::MissingExport {
                package,
                object_path,
            } => write!(f, "{package}: missing required VoG export {object_path}"),
            VogAssetError::InvalidTextureDimensions {
                name,
                width,
                height,
            } => write!(f, "{name}: invalid decoded texture dimensions {width}x{height}"),
        }
    }
}

impl std::error::Error for VogAssetError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            VogAssetError::Package(err) => Some(err),
            VogAssetError::Props(err) => Some(err),
            VogAssetError::Asset(err) => Some(err),
            VogAssetError::PathCase(err) => Some(err),
            _ => None,
        }
    }
}

impl From<PackageError> for VogAssetError {
    fn from(err: PackageError) -> Self {
        VogAssetError::Package(err)
    }
}

impl From<PropError> for VogAssetError {
    fn from(err: PropError) -> Self {
        VogAssetError::Props(err)
    }
}

impl From<AssetError> for VogAssetError {
    fn from(err: AssetError) -> Self {
        VogAssetError::Asset(err)
    }
}

impl From<PathCaseError> for VogAssetError {
    fn from(err: PathCaseError) -> Self {
        VogAssetError::PathCase(err)
    }
}

// ------------------------------------------------------------------------------------------------ Public Types

/// Decoded RGBA8 pixel buffer for one VoG `Texture2D` export (`Echo_Masks`, `electric_light`, or
/// `Tex_StaticAngelMonitor`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedVogTexture {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes, RGBA8, top-to-bottom rows.
    pub rgba: Vec<u8>,
    pub source_path: String,
    pub format_name: String,
    pub mip_index: usize,
    pub streamed: bool,
}

impl DecodedVogTexture {
    /// Builds a validated RGBA8 texture buffer, refusing zero dimensions, integer overflow,
    /// mismatched byte counts, or payloads exceeding `256 MiB`.
    pub fn new(
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        source_path: impl Into<String>,
        format_name: impl Into<String>,
        mip_index: usize,
        streamed: bool,
    ) -> Result<Self, VogAssetError> {
        let source_path = source_path.into();
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4));
        let Some(expected_bytes) = expected else {
            return Err(VogAssetError::InvalidTextureDimensions {
                name: source_path,
                width,
                height,
            });
        };
        if width == 0
            || height == 0
            || expected_bytes > MAX_DECODED_TEXTURE_BYTES
            || rgba.len() != expected_bytes
        {
            return Err(VogAssetError::InvalidTextureDimensions {
                name: source_path,
                width,
                height,
            });
        }
        Ok(Self {
            width,
            height,
            rgba,
            source_path,
            format_name: format_name.into(),
            mip_index,
            streamed,
        })
    }
}

/// Cooked `IScreenParticle.ScreenParticleScalingMode` enum observed in `WillowGame.upk`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VogScalingMode {
    /// `0 = ESPSM_FitToHorizontal`
    FitToHorizontal,
    /// `1 = ESPSM_FitToVertical` (used by `Behavior_VoGScreenParticle_0`)
    FitToVertical,
    /// `2 = ESPSM_FitToExterior`
    FitToExterior,
    /// `3 = ESPSM_FitToInterior`
    FitToInterior,
    /// `4 = ESPSM_FitToViewport`
    FitToViewport,
}

impl VogScalingMode {
    /// Parses a cooked enum name or raw enum ordinal (`0..=4`).
    pub fn from_enum_name(name: &str) -> Option<Self> {
        let leaf = name.rsplit('.').next().unwrap_or(name);
        if leaf.eq_ignore_ascii_case("ESPSM_FitToHorizontal") {
            Some(Self::FitToHorizontal)
        } else if leaf.eq_ignore_ascii_case("ESPSM_FitToVertical") {
            Some(Self::FitToVertical)
        } else if leaf.eq_ignore_ascii_case("ESPSM_FitToExterior") {
            Some(Self::FitToExterior)
        } else if leaf.eq_ignore_ascii_case("ESPSM_FitToInterior") {
            Some(Self::FitToInterior)
        } else if leaf.eq_ignore_ascii_case("ESPSM_FitToViewport") {
            Some(Self::FitToViewport)
        } else {
            None
        }
    }

    pub fn from_byte(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::FitToHorizontal),
            1 => Some(Self::FitToVertical),
            2 => Some(Self::FitToExterior),
            3 => Some(Self::FitToInterior),
            4 => Some(Self::FitToViewport),
            _ => None,
        }
    }

    pub const fn as_ue_name(self) -> &'static str {
        match self {
            Self::FitToHorizontal => "ESPSM_FitToHorizontal",
            Self::FitToVertical => "ESPSM_FitToVertical",
            Self::FitToExterior => "ESPSM_FitToExterior",
            Self::FitToInterior => "ESPSM_FitToInterior",
            Self::FitToViewport => "ESPSM_FitToViewport",
        }
    }
}

/// Cooked `FX_ENV_VOG.Materials.Angel_Echo_INST` + `VOG_Echo_Master` material parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct VogMaterialParams {
    pub material_path: String,
    pub parent_path: Option<String>,
    pub blend_mode: String,
    pub lighting_model: String,
    pub disable_edge_detection: bool,
    pub used_with_particle_sprites: bool,
    /// Linear HDR tint vector (`Hue` in `Angel_Echo_INST` / `VOG_Echo_Master`, `[1.5, 1.8, 3.0, 1.0]`).
    pub hue: [f32; 4],
    /// Scalar parameter `EchoOpacity` (default `1.0`).
    pub echo_opacity: f32,
    /// Scalar parameter `p_fade` (default `1.0`).
    pub p_fade: f32,
    /// Scalar parameter `StaticAmount` (default `0.3`).
    pub static_amount: f32,
    /// Scalar parameter `ScanLinesAmount` (default `0.1`).
    pub scan_lines_amount: f32,
    /// All dynamically discovered scalar parameters (exact cooked parameter name -> value).
    pub scalars: BTreeMap<String, f32>,
    /// All dynamically discovered vector parameters (exact cooked parameter name -> linear RGBA).
    pub vectors: BTreeMap<String, [f32; 4]>,
    /// All dynamically discovered texture parameters (exact cooked parameter name -> object path).
    pub textures: BTreeMap<String, String>,
}

impl Default for VogMaterialParams {
    fn default() -> Self {
        Self {
            material_path: PATH_ANGEL_ECHO_INST.to_string(),
            parent_path: Some(PATH_VOG_ECHO_MASTER.to_string()),
            blend_mode: "BLEND_Translucent".to_string(),
            lighting_model: "MLM_Unlit".to_string(),
            disable_edge_detection: true,
            used_with_particle_sprites: true,
            hue: DEFAULT_VOG_HUE,
            echo_opacity: DEFAULT_VOG_ECHO_OPACITY,
            p_fade: DEFAULT_VOG_P_FADE,
            static_amount: DEFAULT_VOG_STATIC_AMOUNT,
            scan_lines_amount: DEFAULT_VOG_SCAN_LINES_AMOUNT,
            scalars: BTreeMap::new(),
            vectors: BTreeMap::new(),
            textures: BTreeMap::new(),
        }
    }
}

/// Cooked screen-particle placement, scaling, and fade specification from
/// `Behavior_VoGScreenParticle_0`, `Part_VoG_Echo`, `DialogGlobals`, and `WillowPlayerController`.
#[derive(Debug, Clone, PartialEq)]
pub struct VogScreenParticleSpec {
    pub template_path: String,
    pub material_param_name: String,
    pub texture_movie_param_name: String,
    pub particle_tag: String,
    pub content_dims: [f32; 2],
    pub particle_depth: f32,
    pub scaling_mode: VogScalingMode,
    pub screen_alignment: String,
    pub start_size: [f32; 3],
    pub start_location: [f32; 3],
    pub start_color: [f32; 3],
    pub start_alpha: f32,
    pub lifetime_sec: f32,
    /// `WillowPlayerController.EchoPSCFadeTime` (`0.5 s` in cooked `WillowGame.upk`).
    pub echo_psc_fade_time_sec: f32,
    /// Scalar parameter modulated by `DialogGlobals.EchoScreenParticleModifiers` (`EchoOpacity`).
    pub opacity_param_name: String,
    /// Attribute path driving `opacity_param_name` (`D_Attributes.VogEcho.VogEchoOpacity`).
    pub opacity_attribute_path: Option<String>,
}

impl Default for VogScreenParticleSpec {
    fn default() -> Self {
        Self {
            template_path: PATH_PART_VOG_ECHO.to_string(),
            material_param_name: "VoGMaterial".to_string(),
            texture_movie_param_name: "VOG_Movie".to_string(),
            particle_tag: "VogEchoParticle".to_string(),
            content_dims: DEFAULT_VOG_CONTENT_DIMS,
            particle_depth: DEFAULT_VOG_PARTICLE_DEPTH,
            scaling_mode: VogScalingMode::FitToVertical,
            screen_alignment: "PSA_Rectangle".to_string(),
            start_size: DEFAULT_VOG_START_SIZE,
            start_location: DEFAULT_VOG_START_LOCATION,
            start_color: DEFAULT_VOG_START_COLOR,
            start_alpha: DEFAULT_VOG_START_ALPHA,
            lifetime_sec: DEFAULT_VOG_LIFETIME_SEC,
            echo_psc_fade_time_sec: DEFAULT_ECHO_PSC_FADE_TIME_SEC,
            opacity_param_name: "EchoOpacity".to_string(),
            opacity_attribute_path: None,
        }
    }
}

/// Cooked `WillowDialogNameTag.EchoPortraitType` enum observed in `WillowGame.upk`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VogPortraitKind {
    /// `0 = ECHO_PORTRAIT_Scaleform`
    Scaleform,
    /// `1 = ECHO_PORTRAIT_Video`
    Video,
}

impl VogPortraitKind {
    fn from_prop(val: &PropValue) -> Option<Self> {
        match val {
            PropValue::Enum(s) => {
                let leaf = s.rsplit('.').next().unwrap_or(s);
                if leaf.eq_ignore_ascii_case("ECHO_PORTRAIT_Video") {
                    Some(Self::Video)
                } else if leaf.eq_ignore_ascii_case("ECHO_PORTRAIT_Scaleform") {
                    Some(Self::Scaleform)
                } else {
                    None
                }
            }
            PropValue::Byte(0) => Some(Self::Scaleform),
            PropValue::Byte(1) => Some(Self::Video),
            _ => None,
        }
    }
}

/// Cooked `Engine.TextureMovie` metadata referenced by a `WillowDialogNameTag` video portrait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VogVideoMovieRef {
    /// Object path inside `Startup.upk` (e.g. `GD_AngelBinks.Binks2.VO_Ep2_Pt1_01_echo_Angel`).
    pub object_path: String,
    /// Cooked `MovieName` filename under `WillowGame/Movies` (e.g. `VO_Ep2_Pt1_01_echo_Angel.bik`).
    pub movie_name: String,
    pub width: u32,
    pub height: u32,
    pub looping: bool,
}

/// One cooked `WillowDialogNameTag.EmotePortraits` entry (`EmotePortraitInfo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VogEmotePortraitEntry {
    pub emote_path: String,
    pub emote_leaf: String,
    pub portrait_kind: VogPortraitKind,
    pub video_movie: Option<VogVideoMovieRef>,
    pub scaleform_name: Option<String>,
    pub scaleform_movie_path: Option<String>,
}

/// Extracted `WillowDialogNameTag` portrait & emote-to-movie mapping (`DialogName_Angel`,
/// `DialogName_Lilith`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VogDialogPortraitTable {
    pub dialog_name_path: String,
    pub caller_name: String,
    pub name_tag: String,
    pub default_portrait_kind: VogPortraitKind,
    pub default_video_movie: Option<VogVideoMovieRef>,
    pub default_scaleform_name: Option<String>,
    pub default_scaleform_movie_path: Option<String>,
    pub emote_portraits: Vec<VogEmotePortraitEntry>,
}

impl VogDialogPortraitTable {
    /// Looks up a video movie reference for `emote` (matching full path, leaf name, or trailing
    /// suffix after `_Emote_` / `_`, ASCII case-insensitive). Does not fall back to
    /// `default_video_movie`.
    pub fn video_for_emote(&self, emote: &str) -> Option<&VogVideoMovieRef> {
        let needle = emote.trim();
        if needle.is_empty() {
            return None;
        }
        // Pass 1: exact path or leaf match.
        for entry in &self.emote_portraits {
            if entry.portrait_kind == VogPortraitKind::Video
                && let Some(video) = entry.video_movie.as_ref()
                && (entry.emote_path.eq_ignore_ascii_case(needle)
                    || entry.emote_leaf.eq_ignore_ascii_case(needle))
            {
                return Some(video);
            }
        }
        // Pass 2: short suffix match (e.g. "Happy" -> "Angel_Emote_Happy").
        let suffix_with_sep = format!("_{needle}");
        for entry in &self.emote_portraits {
            if entry.portrait_kind == VogPortraitKind::Video
                && let Some(video) = entry.video_movie.as_ref()
                && ends_with_ascii_ignore_case(&entry.emote_leaf, &suffix_with_sep)
            {
                return Some(video);
            }
        }
        None
    }

    /// Resolves the best video movie for an optional `emote`, falling back to
    /// `default_video_movie` (and then the first video emote if `default_video_movie` is absent).
    pub fn resolve_video_movie(&self, emote: Option<&str>) -> Option<&VogVideoMovieRef> {
        if let Some(em) = emote
            && let Some(video) = self.video_for_emote(em)
        {
            return Some(video);
        }
        if let Some(default_video) = self.default_video_movie.as_ref() {
            return Some(default_video);
        }
        self.emote_portraits
            .iter()
            .find_map(|e| {
                (e.portrait_kind == VogPortraitKind::Video)
                    .then_some(e.video_movie.as_ref())
                    .flatten()
            })
    }

    /// Deterministic `emote_leaf -> movie_name` map for all video emotes on this dialog name tag.
    pub fn emote_movie_map(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for entry in &self.emote_portraits {
            if entry.portrait_kind == VogPortraitKind::Video
                && let Some(video) = entry.video_movie.as_ref()
            {
                out.insert(entry.emote_leaf.clone(), video.movie_name.clone());
            }
        }
        out
    }
}

/// Complete dynamically extracted Voice of God (`Part_VoG_Echo`) hologram asset bundle.
#[derive(Debug, Clone, PartialEq)]
pub struct VogEchoAssets {
    /// Decoded `FX_ENV_VOG.Textures.Echo_Masks` (`R` = inner oval portrait mask, `G` = outer soft
    /// cyan halo/feather mask, `B` = unused).
    pub echo_masks: DecodedVogTexture,
    /// Decoded `FX_ENV_VOG.Textures.electric_light` (`VOG_static` / `Lilith_Ethereal` animated
    /// wave/plasma/scanline static texture).
    pub electric_light: DecodedVogTexture,
    /// Decoded `Prop_Electronics.Textures.Tex_StaticAngelMonitor` from `Glacial_Dynamic.upk` when
    /// available (real cooked photographic Angel portrait fallback when live Bink 2 frames are
    /// unavailable).
    pub static_angel_monitor: Option<DecodedVogTexture>,
    /// Extracted `Angel_Echo_INST` + `VOG_Echo_Master` parameters.
    pub material: VogMaterialParams,
    /// Extracted `Part_VoG_Echo` + `Behavior_VoGScreenParticle_0` + `EchoPSCFadeTime` config.
    pub particle: VogScreenParticleSpec,
    /// Extracted `GD_Dialog_NPC.Names.DialogName_Angel` emote-to-movie table.
    pub angel_portraits: VogDialogPortraitTable,
    /// Extracted `GD_Dialog_NPC.Names.DialogName_Lilith` emote-to-movie table when present.
    pub lilith_portraits: Option<VogDialogPortraitTable>,
}

// ------------------------------------------------------------------------------------------------ Array Typer & Helpers

/// Lightweight `ArrayTyper` covering `MaterialInstanceConstant`, `Material`, `ParticleSystem`,
/// `ParticleModule*`, `WillowDialogGlobalsDefinition`, and `WillowDialogNameTag` arrays.
struct VogArrayTyper;

impl ArrayTyper for VogArrayTyper {
    fn element(&self, scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        if property.eq_ignore_ascii_case("ScalarParameterValues") {
            Some(ElementType::Struct("ScalarParameterValue".into()))
        } else if property.eq_ignore_ascii_case("VectorParameterValues") {
            Some(ElementType::Struct("VectorParameterValue".into()))
        } else if property.eq_ignore_ascii_case("TextureParameterValues") {
            Some(ElementType::Struct("TextureParameterValue".into()))
        } else if property.eq_ignore_ascii_case("EmotePortraits") {
            Some(ElementType::Struct("EmotePortraitInfo".into()))
        } else if property.eq_ignore_ascii_case("EchoScreenParticleModifiers") {
            Some(ElementType::Struct("ScreenParticleModifier".into()))
        } else if property.eq_ignore_ascii_case("ScalarParams")
            && scope
                .path
                .iter()
                .any(|p| p.eq_ignore_ascii_case("EchoScreenParticleModifiers"))
        {
            Some(ElementType::Struct("ScreenParticleScalarParam".into()))
        } else if property.eq_ignore_ascii_case("LookupTable") {
            Some(ElementType::Float)
        } else if property.eq_ignore_ascii_case("MaterialParameters") {
            Some(ElementType::Name)
        } else if property.eq_ignore_ascii_case("Expressions")
            || property.eq_ignore_ascii_case("Emitters")
            || property.eq_ignore_ascii_case("LODLevels")
            || property.eq_ignore_ascii_case("Modules")
            || property.eq_ignore_ascii_case("OnStartEchoCallBehaviors")
            || property.eq_ignore_ascii_case("OnStopEchoCallBehaviors")
        {
            Some(ElementType::Object)
        } else {
            None
        }
    }
}

fn ends_with_ascii_ignore_case(haystack: &str, suffix: &str) -> bool {
    let hb = haystack.as_bytes();
    let sb = suffix.as_bytes();
    hb.len() >= sb.len() && hb[hb.len() - sb.len()..].eq_ignore_ascii_case(sb)
}

fn starts_with_ascii_ignore_case(haystack: &str, prefix: &str) -> bool {
    let hb = haystack.as_bytes();
    let pb = prefix.as_bytes();
    hb.len() >= pb.len() && hb[..pb.len()].eq_ignore_ascii_case(pb)
}

fn path_leaf(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

fn export_class_leaf(pkg: &Package, exp: i32) -> Option<String> {
    let obj = pkg.object(exp).ok()?;
    if obj.class == 0 {
        return None;
    }
    let cls = pkg.path_of(obj.class).ok()?;
    Some(path_leaf(&cls).to_string())
}

fn find_prop<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    entries
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
}

fn find_export(
    pkg: &Package,
    class_leaf: Option<&str>,
    exact_path: &str,
    leaf_fallback: Option<&str>,
) -> Option<i32> {
    let mut fallback: Option<i32> = None;
    for idx in 1..=pkg.exports.len() {
        let Ok(exp) = i32::try_from(idx) else {
            break;
        };
        if let Some(expected_cls) = class_leaf {
            let Some(actual_cls) = export_class_leaf(pkg, exp) else {
                continue;
            };
            if !actual_cls.eq_ignore_ascii_case(expected_cls) {
                continue;
            }
        }
        let Ok(path) = pkg.path_of(exp) else {
            continue;
        };
        if path.eq_ignore_ascii_case(exact_path) {
            return Some(exp);
        }
        if fallback.is_none()
            && let Some(leaf_wanted) = leaf_fallback
            && path_leaf(&path).eq_ignore_ascii_case(leaf_wanted)
        {
            fallback = Some(exp);
        }
    }
    fallback
}

fn parse_linear_color(val: &PropValue) -> Option<[f32; 4]> {
    let PropValue::Struct { fields, .. } = val else {
        return None;
    };
    let read_f = |k: &str| match find_prop(fields, k) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(*v),
        _ => None,
    };
    let r = read_f("R")?;
    let g = read_f("G")?;
    let b = read_f("B")?;
    let a = read_f("A").unwrap_or(1.0);
    Some([r, g, b, a])
}

fn parse_vector2d(val: &PropValue) -> Option<[f32; 2]> {
    let PropValue::Struct { fields, .. } = val else {
        return None;
    };
    let x = match find_prop(fields, "X") {
        Some(PropValue::Float(v)) if v.is_finite() => *v,
        _ => return None,
    };
    let y = match find_prop(fields, "Y") {
        Some(PropValue::Float(v)) if v.is_finite() => *v,
        _ => return None,
    };
    Some([x, y])
}

fn parse_raw_dist_float(val: &PropValue) -> Option<f32> {
    let PropValue::Struct { fields, .. } = val else {
        return None;
    };
    let Some(PropValue::Array(items)) = find_prop(fields, "LookupTable") else {
        return None;
    };
    let floats: Vec<f32> = items
        .iter()
        .filter_map(|it| match it {
            PropValue::Float(v) if v.is_finite() => Some(*v),
            _ => None,
        })
        .collect();
    if floats.len() >= 3 {
        Some(floats[2])
    } else {
        floats.first().copied()
    }
}

fn parse_raw_dist_vector(val: &PropValue) -> Option<[f32; 3]> {
    let PropValue::Struct { fields, .. } = val else {
        return None;
    };
    let Some(PropValue::Array(items)) = find_prop(fields, "LookupTable") else {
        return None;
    };
    let floats: Vec<f32> = items
        .iter()
        .filter_map(|it| match it {
            PropValue::Float(v) if v.is_finite() => Some(*v),
            _ => None,
        })
        .collect();
    // Standard UE3 `FRawDistributionVector` lookup table layout: `[min, max, x0, y0, z0, ...]`.
    if floats.len() >= 5 {
        Some([floats[2], floats[3], floats[4]])
    } else if floats.len() >= 3 {
        Some([floats[0], floats[1], floats[2]])
    } else {
        None
    }
}

fn decode_largest_mip(
    pkg: &Package,
    exp: i32,
    tfc_root: &Path,
) -> Result<DecodedVogTexture, VogAssetError> {
    let asset = read_texture(pkg, exp, COOKED_PROPERTY_OFFSET, &props::NoArrayTypes, tfc_root)?;
    let mip = asset
        .mips
        .into_iter()
        .max_by_key(|m| u64::from(m.width) * u64::from(m.height))
        .ok_or(AssetError::NoResidentMip)?;
    let streamed = mip.streamed();
    DecodedVogTexture::new(
        mip.width,
        mip.height,
        mip.rgba,
        asset.path,
        asset.format.name(),
        mip.index,
        streamed,
    )
}

fn read_texture_movie_ref(pkg: &Package, obj_ref: i32) -> Option<VogVideoMovieRef> {
    if obj_ref <= 0 {
        return None;
    }
    let object_path = pkg.path_of(obj_ref).ok()?;
    let walked = props::read_tagged(pkg, obj_ref, COOKED_PROPERTY_OFFSET, &VogArrayTyper).ok()?;
    let movie_name = match find_prop(&walked.entries, "MovieName") {
        Some(PropValue::Str(s)) if !s.trim().is_empty() => s.trim().to_string(),
        _ => format!("{}.bik", path_leaf(&object_path)),
    };
    let width = match find_prop(&walked.entries, "SizeX") {
        Some(PropValue::Int(v)) if *v > 0 => *v as u32,
        _ => 320,
    };
    let height = match find_prop(&walked.entries, "SizeY") {
        Some(PropValue::Int(v)) if *v > 0 => *v as u32,
        _ => 180,
    };
    let looping = match find_prop(&walked.entries, "Looping") {
        Some(PropValue::Bool(b)) => *b,
        _ => true,
    };
    Some(VogVideoMovieRef {
        object_path,
        movie_name,
        width,
        height,
        looping,
    })
}

fn parse_echo_portrait_info(
    pkg: &Package,
    val: &PropValue,
) -> (
    VogPortraitKind,
    Option<VogVideoMovieRef>,
    Option<String>,
    Option<String>,
) {
    let PropValue::Struct { fields, .. } = val else {
        return (VogPortraitKind::Scaleform, None, None, None);
    };
    let mut kind = find_prop(fields, "PortraitType")
        .and_then(VogPortraitKind::from_prop)
        .unwrap_or(VogPortraitKind::Scaleform);

    let video_movie = match find_prop(fields, "VideoPortrait") {
        Some(PropValue::Struct {
            fields: vp_fields, ..
        }) => match find_prop(vp_fields, "VideoMovie") {
            Some(PropValue::Object(obj_ref)) if *obj_ref != 0 => {
                if let Some(movie) = read_texture_movie_ref(pkg, *obj_ref) {
                    Some(movie)
                } else {
                    pkg.path_of(*obj_ref).ok().map(|p| VogVideoMovieRef {
                        movie_name: format!("{}.bik", path_leaf(&p)),
                        object_path: p,
                        width: 320,
                        height: 180,
                        looping: true,
                    })
                }
            }
            _ => None,
        },
        _ => None,
    };
    if video_movie.is_some() && find_prop(fields, "PortraitType").is_none() {
        kind = VogPortraitKind::Video;
    }

    let (scaleform_name, scaleform_movie_path) = match find_prop(fields, "ScaleformPortrait") {
        Some(PropValue::Struct {
            fields: sf_fields, ..
        }) => {
            let name = match find_prop(sf_fields, "ScaleformName") {
                Some(PropValue::Str(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
                _ => None,
            };
            let movie = match find_prop(sf_fields, "PortraitMovie") {
                Some(PropValue::Object(obj_ref)) if *obj_ref != 0 => pkg.path_of(*obj_ref).ok(),
                _ => None,
            };
            (name, movie)
        }
        _ => (None, None),
    };

    (kind, video_movie, scaleform_name, scaleform_movie_path)
}

fn extract_dialog_portrait_table(
    pkg: &Package,
    exp: i32,
) -> Result<VogDialogPortraitTable, VogAssetError> {
    let dialog_name_path = pkg.path_of(exp)?;
    let walked = props::read_tagged(pkg, exp, COOKED_PROPERTY_OFFSET, &VogArrayTyper)?;

    let caller_name = match find_prop(&walked.entries, "CallerName") {
        Some(PropValue::Str(s)) => s.trim().to_string(),
        _ => String::new(),
    };
    let name_tag = match find_prop(&walked.entries, "NameTag") {
        Some(PropValue::Name(s)) => s.clone(),
        _ => caller_name.clone(),
    };

    let (
        default_portrait_kind,
        default_video_movie,
        default_scaleform_name,
        default_scaleform_movie_path,
    ) = find_prop(&walked.entries, "DefaultEchoPortrait")
        .map(|v| parse_echo_portrait_info(pkg, v))
        .unwrap_or((VogPortraitKind::Scaleform, None, None, None));

    let mut emote_portraits = Vec::new();
    if let Some(PropValue::Array(items)) = find_prop(&walked.entries, "EmotePortraits") {
        for item in items {
            let PropValue::Struct { fields, .. } = item else {
                continue;
            };
            let emote_path = match find_prop(fields, "Emote") {
                Some(PropValue::Object(obj_ref)) if *obj_ref != 0 => {
                    pkg.path_of(*obj_ref).unwrap_or_default()
                }
                _ => continue,
            };
            if emote_path.is_empty() {
                continue;
            }
            let emote_leaf = path_leaf(&emote_path).to_string();
            let (portrait_kind, video_movie, scaleform_name, scaleform_movie_path) =
                find_prop(fields, "EmotePortrait")
                    .map(|v| parse_echo_portrait_info(pkg, v))
                    .unwrap_or((VogPortraitKind::Scaleform, None, None, None));
            emote_portraits.push(VogEmotePortraitEntry {
                emote_path,
                emote_leaf,
                portrait_kind,
                video_movie,
                scaleform_name,
                scaleform_movie_path,
            });
        }
    }

    Ok(VogDialogPortraitTable {
        dialog_name_path,
        caller_name,
        name_tag,
        default_portrait_kind,
        default_video_movie,
        default_scaleform_name,
        default_scaleform_movie_path,
        emote_portraits,
    })
}

fn insert_param_case_preserving<T>(map: &mut BTreeMap<String, T>, name: &str, value: T) {
    if let Some(existing_key) = map
        .keys()
        .find(|k| k.eq_ignore_ascii_case(name))
        .cloned()
    {
        map.insert(existing_key, value);
    } else {
        map.insert(name.to_string(), value);
    }
}

fn get_param_ignore_case<'a, T>(map: &'a BTreeMap<String, T>, name: &str) -> Option<&'a T> {
    map.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v)
}

fn read_master_material_defaults(
    pkg: &Package,
    master_exp: i32,
    params: &mut VogMaterialParams,
) {
    let Ok(walked) = props::read_tagged(pkg, master_exp, COOKED_PROPERTY_OFFSET, &VogArrayTyper)
    else {
        return;
    };
    if let Some(PropValue::Enum(bm)) = find_prop(&walked.entries, "BlendMode") {
        params.blend_mode = path_leaf(bm).to_string();
    }
    if let Some(PropValue::Enum(lm)) = find_prop(&walked.entries, "LightingModel") {
        params.lighting_model = path_leaf(lm).to_string();
    }
    if let Some(PropValue::Bool(b)) = find_prop(&walked.entries, "bDisableEdgeDetection") {
        params.disable_edge_detection = *b;
    }
    if let Some(PropValue::Bool(b)) = find_prop(&walked.entries, "bUsedWithParticleSprites") {
        params.used_with_particle_sprites = *b;
    }

    // Collect parameter expressions referenced by `Expressions` AND any direct child exports under
    // the master material path.
    let mut expr_exports: Vec<i32> = Vec::new();
    if let Some(PropValue::Array(items)) = find_prop(&walked.entries, "Expressions") {
        for item in items {
            if let PropValue::Object(r) = item
                && *r > 0
                && !expr_exports.contains(r)
            {
                expr_exports.push(*r);
            }
        }
    }
    if let Ok(master_path) = pkg.path_of(master_exp) {
        let prefix = format!("{master_path}.");
        for idx in 1..=pkg.exports.len() {
            let Ok(exp) = i32::try_from(idx) else {
                break;
            };
            if let Ok(path) = pkg.path_of(exp)
                && starts_with_ascii_ignore_case(&path, &prefix)
                && !expr_exports.contains(&exp)
            {
                expr_exports.push(exp);
            }
        }
    }

    for exp in expr_exports {
        let Some(cls) = export_class_leaf(pkg, exp) else {
            continue;
        };
        let Ok(expr_props) = props::read_tagged(pkg, exp, COOKED_PROPERTY_OFFSET, &VogArrayTyper)
        else {
            continue;
        };
        let Some(PropValue::Name(param_name)) = find_prop(&expr_props.entries, "ParameterName")
        else {
            continue;
        };
        if cls.eq_ignore_ascii_case("MaterialExpressionScalarParameter") {
            if let Some(PropValue::Float(v)) = find_prop(&expr_props.entries, "DefaultValue")
                && v.is_finite()
            {
                insert_param_case_preserving(&mut params.scalars, param_name, *v);
            }
        } else if cls.eq_ignore_ascii_case("MaterialExpressionVectorParameter") {
            if let Some(val) = find_prop(&expr_props.entries, "DefaultValue")
                && let Some(rgba) = parse_linear_color(val)
            {
                insert_param_case_preserving(&mut params.vectors, param_name, rgba);
            }
        } else if cls.eq_ignore_ascii_case("MaterialExpressionTextureSampleParameter2D")
            || cls.eq_ignore_ascii_case("MaterialExpressionTextureSampleParameterMovie")
        {
            if let Some(PropValue::Object(tex_ref)) = find_prop(&expr_props.entries, "Texture")
                && *tex_ref != 0
                && let Ok(tex_path) = pkg.path_of(*tex_ref)
            {
                insert_param_case_preserving(&mut params.textures, param_name, tex_path);
            }
        }
    }
}

fn extract_material_params(
    pkg: &Package,
    mic_exp: i32,
) -> Result<(VogMaterialParams, BTreeMap<String, i32>), VogAssetError> {
    let mut params = VogMaterialParams {
        material_path: pkg.path_of(mic_exp)?,
        ..VogMaterialParams::default()
    };
    let walked = props::read_tagged(pkg, mic_exp, COOKED_PROPERTY_OFFSET, &VogArrayTyper)?;

    // 1. Read master material defaults first so MIC overrides take precedence.
    let parent_exp = match find_prop(&walked.entries, "Parent") {
        Some(PropValue::Object(obj_ref)) if *obj_ref > 0 => Some(*obj_ref),
        _ => find_export(pkg, Some("Material"), PATH_VOG_ECHO_MASTER, Some("VOG_Echo_Master")),
    };
    if let Some(p_exp) = parent_exp {
        params.parent_path = pkg.path_of(p_exp).ok();
        read_master_material_defaults(pkg, p_exp, &mut params);
    }

    // 2. Apply `Angel_Echo_INST` overrides and record resolved texture export references.
    let mut texture_refs: BTreeMap<String, i32> = BTreeMap::new();
    for entry in &walked.entries {
        if entry.index != 0 {
            continue;
        }
        if entry.name.eq_ignore_ascii_case("ScalarParameterValues")
            && let PropValue::Array(items) = &entry.value
        {
            for item in items {
                if let PropValue::Struct { fields, .. } = item
                    && let Some(PropValue::Name(name)) = find_prop(fields, "ParameterName")
                    && let Some(PropValue::Float(v)) = find_prop(fields, "ParameterValue")
                    && v.is_finite()
                {
                    insert_param_case_preserving(&mut params.scalars, name, *v);
                }
            }
        } else if entry.name.eq_ignore_ascii_case("VectorParameterValues")
            && let PropValue::Array(items) = &entry.value
        {
            for item in items {
                if let PropValue::Struct { fields, .. } = item
                    && let Some(PropValue::Name(name)) = find_prop(fields, "ParameterName")
                    && let Some(val) = find_prop(fields, "ParameterValue")
                    && let Some(rgba) = parse_linear_color(val)
                {
                    insert_param_case_preserving(&mut params.vectors, name, rgba);
                }
            }
        } else if entry.name.eq_ignore_ascii_case("TextureParameterValues")
            && let PropValue::Array(items) = &entry.value
        {
            for item in items {
                if let PropValue::Struct { fields, .. } = item
                    && let Some(PropValue::Name(name)) = find_prop(fields, "ParameterName")
                    && let Some(PropValue::Object(obj_ref)) = find_prop(fields, "ParameterValue")
                    && *obj_ref != 0
                {
                    if let Ok(tex_path) = pkg.path_of(*obj_ref) {
                        insert_param_case_preserving(&mut params.textures, name, tex_path);
                    }
                    if *obj_ref > 0 {
                        texture_refs.insert(name.to_ascii_lowercase(), *obj_ref);
                    }
                }
            }
        }
    }

    if let Some(&v) = get_param_ignore_case(&params.vectors, "Hue") {
        params.hue = v;
    }
    if let Some(&s) = get_param_ignore_case(&params.scalars, "EchoOpacity") {
        params.echo_opacity = s.clamp(0.0, 1.0);
    }
    if let Some(&s) = get_param_ignore_case(&params.scalars, "p_fade") {
        params.p_fade = s.clamp(0.0, 1.0);
    }
    if let Some(&s) = get_param_ignore_case(&params.scalars, "StaticAmount") {
        params.static_amount = s.clamp(0.0, 4.0);
    }
    if let Some(&s) = get_param_ignore_case(&params.scalars, "ScanLinesAmount") {
        params.scan_lines_amount = s.clamp(0.0, 4.0);
    }

    Ok((params, texture_refs))
}

fn extract_screen_particle_spec(
    startup: &Package,
    willow_game: Option<&Package>,
) -> (VogScreenParticleSpec, Option<i32>) {
    let mut spec = VogScreenParticleSpec::default();
    let mut discovered_mic: Option<i32> = None;
    let mut discovered_template: Option<i32> = None;

    // 1. Inspect `DialogGlobals` for `EchoScreenParticleModifiers` & start behavior reference.
    let mut behavior_exp: Option<i32> = None;
    if let Some(dg_exp) = find_export(
        startup,
        Some("WillowDialogGlobalsDefinition"),
        PATH_DIALOG_GLOBALS,
        Some("DialogGlobals"),
    ) && let Ok(dg) = props::read_tagged(startup, dg_exp, COOKED_PROPERTY_OFFSET, &VogArrayTyper)
    {
        if let Some(PropValue::Array(behaviors)) = find_prop(&dg.entries, "OnStartEchoCallBehaviors")
        {
            for item in behaviors {
                if let PropValue::Object(obj_ref) = item
                    && *obj_ref > 0
                    && export_class_leaf(startup, *obj_ref)
                        .as_deref()
                        .is_some_and(|c| c.eq_ignore_ascii_case("Behavior_VoGScreenParticle"))
                {
                    behavior_exp = Some(*obj_ref);
                    break;
                }
            }
        }
        if let Some(PropValue::Array(mods)) = find_prop(&dg.entries, "EchoScreenParticleModifiers") {
            for m in mods {
                if let PropValue::Struct { fields, .. } = m
                    && let Some(PropValue::Array(sparams)) = find_prop(fields, "ScalarParams")
                {
                    for sp in sparams {
                        let PropValue::Struct {
                            fields: sp_fields, ..
                        } = sp
                        else {
                            continue;
                        };
                        if let Some(PropValue::Name(pname)) = find_prop(sp_fields, "ParamName") {
                            spec.opacity_param_name = pname.clone();
                        }
                        if let Some(PropValue::Struct {
                            fields: input_fields,
                            ..
                        }) = find_prop(sp_fields, "Input")
                            && let Some(PropValue::Object(attr_ref)) =
                                find_prop(input_fields, "Attribute")
                            && *attr_ref != 0
                            && let Ok(attr_path) = startup.path_of(*attr_ref)
                        {
                            spec.opacity_attribute_path = Some(attr_path);
                        }
                    }
                }
            }
        }
    }

    // 2. Inspect `Behavior_VoGScreenParticle_0` for `ScreenParticleInitParams`.
    let beh_exp = behavior_exp.or_else(|| {
        find_export(
            startup,
            Some("Behavior_VoGScreenParticle"),
            PATH_BEHAVIOR_VOG_0,
            Some("Behavior_VoGScreenParticle_0"),
        )
    });
    if let Some(b_exp) = beh_exp
        && let Ok(beh) = props::read_tagged(startup, b_exp, COOKED_PROPERTY_OFFSET, &VogArrayTyper)
    {
        if let Some(PropValue::Name(name)) = find_prop(&beh.entries, "TextureMovieParamName") {
            spec.texture_movie_param_name = name.clone();
        }
        if let Some(PropValue::Struct { fields, .. }) = find_prop(&beh.entries, "Parameters") {
            if let Some(PropValue::Object(tpl_ref)) = find_prop(fields, "Template")
                && *tpl_ref > 0
            {
                discovered_template = Some(*tpl_ref);
                if let Ok(p) = startup.path_of(*tpl_ref) {
                    spec.template_path = p;
                }
            }
            if let Some(PropValue::Object(mat_ref)) =
                find_prop(fields, "TemplateScreenParticleMaterial")
                && *mat_ref > 0
            {
                discovered_mic = Some(*mat_ref);
            }
            if let Some(PropValue::Name(name)) = find_prop(fields, "MatParamName") {
                spec.material_param_name = name.clone();
            }
            if let Some(PropValue::Name(name)) = find_prop(fields, "ParticleTag") {
                spec.particle_tag = name.clone();
            }
            if let Some(val) = find_prop(fields, "ContentDims")
                && let Some(dims) = parse_vector2d(val)
                && dims[0] > 0.0
                && dims[1] > 0.0
            {
                spec.content_dims = dims;
            }
            if let Some(PropValue::Float(depth)) = find_prop(fields, "ParticleDepth")
                && depth.is_finite()
                && *depth > 0.0
            {
                spec.particle_depth = *depth;
            }
            match find_prop(fields, "ScalingMode") {
                Some(PropValue::Enum(e)) => {
                    if let Some(m) = VogScalingMode::from_enum_name(e) {
                        spec.scaling_mode = m;
                    }
                }
                Some(PropValue::Byte(b)) => {
                    if let Some(m) = VogScalingMode::from_byte(*b) {
                        spec.scaling_mode = m;
                    }
                }
                _ => {}
            }
        }
    }

    // 3. Inspect `Part_VoG_Echo` child `ParticleModule*` exports for quad size, screen offset,
    // alignment, color, alpha, and lifetime.
    let part_exp = discovered_template.or_else(|| {
        find_export(
            startup,
            Some("ParticleSystem"),
            PATH_PART_VOG_ECHO,
            Some("Part_VoG_Echo"),
        )
    });
    if let Some(p_exp) = part_exp
        && let Ok(part_path) = startup.path_of(p_exp)
    {
        spec.template_path = part_path.clone();
        let child_prefix = format!("{part_path}.");
        for idx in 1..=startup.exports.len() {
            let Ok(exp) = i32::try_from(idx) else {
                break;
            };
            let Ok(path) = startup.path_of(exp) else {
                continue;
            };
            if !starts_with_ascii_ignore_case(&path, &child_prefix) {
                continue;
            }
            let Some(cls) = export_class_leaf(startup, exp) else {
                continue;
            };
            let Ok(mprops) =
                props::read_tagged(startup, exp, COOKED_PROPERTY_OFFSET, &VogArrayTyper)
            else {
                continue;
            };
            if cls.eq_ignore_ascii_case("ParticleModuleRequired") {
                if let Some(PropValue::Enum(align)) = find_prop(&mprops.entries, "ScreenAlignment") {
                    spec.screen_alignment = path_leaf(align).to_string();
                }
                if discovered_mic.is_none()
                    && let Some(PropValue::Object(mat_ref)) = find_prop(&mprops.entries, "Material")
                    && *mat_ref > 0
                {
                    discovered_mic = Some(*mat_ref);
                }
            } else if cls.eq_ignore_ascii_case("ParticleModuleSize") {
                if let Some(val) = find_prop(&mprops.entries, "StartSize")
                    && let Some(v) = parse_raw_dist_vector(val)
                    && v[0] > 0.0
                    && v[1] > 0.0
                {
                    spec.start_size = v;
                }
            } else if cls.eq_ignore_ascii_case("ParticleModuleLocation") {
                if let Some(val) = find_prop(&mprops.entries, "StartLocation")
                    && let Some(v) = parse_raw_dist_vector(val)
                {
                    spec.start_location = v;
                }
            } else if cls.eq_ignore_ascii_case("ParticleModuleColor") {
                if let Some(val) = find_prop(&mprops.entries, "StartColor")
                    && let Some(v) = parse_raw_dist_vector(val)
                {
                    spec.start_color = v;
                }
                if let Some(val) = find_prop(&mprops.entries, "StartAlpha")
                    && let Some(a) = parse_raw_dist_float(val)
                {
                    spec.start_alpha = a.clamp(0.0, 1.0);
                }
            } else if cls.eq_ignore_ascii_case("ParticleModuleLifetime") {
                if let Some(val) = find_prop(&mprops.entries, "Lifetime")
                    && let Some(lt) = parse_raw_dist_float(val)
                    && lt > 0.0
                {
                    spec.lifetime_sec = lt;
                }
            } else if cls.eq_ignore_ascii_case("ParticleModuleMaterialByParameter")
                && let Some(PropValue::Array(items)) =
                    find_prop(&mprops.entries, "MaterialParameters")
                && let Some(PropValue::Name(first)) = items.first()
            {
                spec.material_param_name = first.clone();
            }
        }
    }

    // 4. Inspect `WillowGame.upk` `Default__WillowPlayerController.EchoPSCFadeTime`.
    if let Some(wg) = willow_game
        && let Some(wpc_exp) = find_export(
            wg,
            None,
            "Default__WillowPlayerController",
            Some("Default__WillowPlayerController"),
        )
        && let Ok(walked) =
            props::read_tagged(wg, wpc_exp, COOKED_PROPERTY_OFFSET, &props::NoArrayTypes)
        && let Some(PropValue::Float(fade)) = find_prop(&walked.entries, "EchoPSCFadeTime")
        && fade.is_finite()
        && *fade > 0.0
    {
        spec.echo_psc_fade_time_sec = *fade;
    }

    (spec, discovered_mic)
}

/// Resolves either a `CookedPCConsole` folder directly or a Borderlands 2 install root to the
/// cooked package directory holding `Startup.upk`.
fn resolve_cooked_dir(cooked_or_root: &Path) -> Result<PathBuf, VogAssetError> {
    if !cooked_or_root.is_dir() {
        return Err(VogAssetError::NotADirectory(cooked_or_root.to_path_buf()));
    }
    if install::resolve_child(cooked_or_root, "Startup.upk")?.is_some() {
        return Ok(cooked_or_root.to_path_buf());
    }
    if let Some(cooked) = install::cooked_folder(cooked_or_root)?
        && install::resolve_child(&cooked, "Startup.upk")?.is_some()
    {
        return Ok(cooked);
    }
    Err(VogAssetError::MissingStartupPackage(
        cooked_or_root.join("Startup.upk"),
    ))
}

// ------------------------------------------------------------------------------------------------ Public Entry Points

/// Dynamically extracts BL2's real Voice of God (`Part_VoG_Echo`) screen-space hologram overlay
/// assets from `cooked` (accepting either `CookedPCConsole` directly or a Borderlands 2 install
/// root).
///
/// Reads:
/// - `Startup.upk` (required): `DialogGlobals`, `Behavior_VoGScreenParticle_0`, `Part_VoG_Echo`,
///   `VOG_Echo_Master`, `Angel_Echo_INST`, `Echo_Masks`, `electric_light`, `DialogName_Angel`,
///   and `DialogName_Lilith`.
/// - `Glacial_Dynamic.upk` (optional): `Prop_Electronics.Textures.Tex_StaticAngelMonitor` (real
///   cooked photographic Angel fallback when live Bink 2 frames are unavailable).
/// - `WillowGame.upk` (optional): `Default__WillowPlayerController.EchoPSCFadeTime` (`0.5 s`).
pub fn extract_vog_echo_assets(cooked: &Path) -> Result<VogEchoAssets, VogAssetError> {
    let cooked_dir = resolve_cooked_dir(cooked)?;
    let startup_path = install::resolve_child(&cooked_dir, "Startup.upk")?.ok_or_else(|| {
        VogAssetError::MissingStartupPackage(cooked_dir.join("Startup.upk"))
    })?;
    let startup_pkg = Package::load(&startup_path)?;

    let glacial_pkg = match install::resolve_child(&cooked_dir, "Glacial_Dynamic.upk")? {
        Some(path) => Some(Package::load(&path)?),
        None => None,
    };
    let willow_pkg = match install::resolve_child(&cooked_dir, "WillowGame.upk")? {
        Some(path) => Some(Package::load(&path)?),
        None => None,
    };

    extract_vog_echo_assets_from_packages(
        &startup_pkg,
        &cooked_dir,
        glacial_pkg.as_deref().map(|p| (p, cooked_dir.as_path())),
        willow_pkg.as_deref(),
    )
}

/// Pure in-memory package extraction entrypoint shared by [`extract_vog_echo_assets`] and
/// synthetic unit tests.
pub fn extract_vog_echo_assets_from_packages(
    startup: &Package,
    startup_tfc_root: &Path,
    glacial_dynamic: Option<(&Package, &Path)>,
    willow_game: Option<&Package>,
) -> Result<VogEchoAssets, VogAssetError> {
    let (particle, discovered_mic) = extract_screen_particle_spec(startup, willow_game);

    let mic_exp = discovered_mic
        .or_else(|| {
            find_export(
                startup,
                Some("MaterialInstanceConstant"),
                PATH_ANGEL_ECHO_INST,
                Some("Angel_Echo_INST"),
            )
        })
        .ok_or_else(|| VogAssetError::MissingExport {
            package: "Startup.upk".to_string(),
            object_path: PATH_ANGEL_ECHO_INST.to_string(),
        })?;
    let (material, mic_tex_refs) = extract_material_params(startup, mic_exp)?;

    let echo_masks_exp = mic_tex_refs
        .get("echo_masks")
        .copied()
        .or_else(|| {
            find_export(
                startup,
                Some("Texture2D"),
                PATH_ECHO_MASKS,
                Some("Echo_Masks"),
            )
        })
        .ok_or_else(|| VogAssetError::MissingExport {
            package: "Startup.upk".to_string(),
            object_path: PATH_ECHO_MASKS.to_string(),
        })?;
    let echo_masks = decode_largest_mip(startup, echo_masks_exp, startup_tfc_root)?;

    let electric_light_exp = mic_tex_refs
        .get("vog_static")
        .copied()
        .or_else(|| {
            find_export(
                startup,
                Some("Texture2D"),
                PATH_ELECTRIC_LIGHT,
                Some("electric_light"),
            )
        })
        .ok_or_else(|| VogAssetError::MissingExport {
            package: "Startup.upk".to_string(),
            object_path: PATH_ELECTRIC_LIGHT.to_string(),
        })?;
    let electric_light = decode_largest_mip(startup, electric_light_exp, startup_tfc_root)?;

    let angel_exp = find_export(
        startup,
        Some("WillowDialogNameTag"),
        PATH_DIALOG_NAME_ANGEL,
        Some("DialogName_Angel"),
    )
    .ok_or_else(|| VogAssetError::MissingExport {
        package: "Startup.upk".to_string(),
        object_path: PATH_DIALOG_NAME_ANGEL.to_string(),
    })?;
    let angel_portraits = extract_dialog_portrait_table(startup, angel_exp)?;

    let lilith_portraits = find_export(
        startup,
        Some("WillowDialogNameTag"),
        PATH_DIALOG_NAME_LILITH,
        Some("DialogName_Lilith"),
    )
    .map(|exp| extract_dialog_portrait_table(startup, exp))
    .transpose()?;

    let static_angel_monitor = match glacial_dynamic {
        Some((glacial_pkg, glacial_tfc_root)) => {
            match find_export(
                glacial_pkg,
                Some("Texture2D"),
                PATH_STATIC_ANGEL_MONITOR,
                Some("Tex_StaticAngelMonitor"),
            ) {
                Some(exp) => Some(decode_largest_mip(glacial_pkg, exp, glacial_tfc_root)?),
                None => None,
            }
        }
        None => None,
    };

    Ok(VogEchoAssets {
        echo_masks,
        electric_light,
        static_angel_monitor,
        material,
        particle,
        angel_portraits,
        lilith_portraits,
    })
}

// ------------------------------------------------------------------------------------------------ Tests

#[cfg(test)]
mod tests {
    use super::*;
    use ow_package::testkit::{Export, PackageBuilder};
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

    struct ScratchDir(PathBuf);

    impl ScratchDir {
        fn new(label: &str) -> Self {
            let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "ow-vog-assets-{}-{}-{}",
                std::process::id(),
                seq,
                label
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for ScratchDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Builds a valid inline `PF_A8R8G8B8` `Texture2D` export payload (`4`-byte `NetIndex` header,
    /// tagged `Format`/`SizeX`/`SizeY`, `16`-byte native prefix, and 1 inline mip in BGRA order
    /// as UE3 `PF_A8R8G8B8` stores it). Synthetic values only (`AGENTS.md` rule 9).
    fn build_synthetic_argb_texture_payload(
        b: &mut PackageBuilder,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Vec<u8> {
        assert_eq!(rgba.len(), (width * height * 4) as usize);
        let mut p = Vec::new();
        p.extend_from_slice(&0u32.to_le_bytes()); // NetIndex
        p.extend_from_slice(&b.int_tag("SizeX", width as i32));
        p.extend_from_slice(&b.int_tag("SizeY", height as i32));
        p.extend_from_slice(&b.enum_tag("Format", "EPixelFormat", "PF_A8R8G8B8"));
        p.extend_from_slice(&b.none());
        // 16-byte texture native prefix before mip count.
        p.extend_from_slice(&[0u8; 16]);
        // 1 mip record: flags=0 (inline uncompressed), decoded_bytes, stored_bytes, offset=0,
        // BGRA pixel bytes, width, height.
        p.extend_from_slice(&1i32.to_le_bytes());
        let byte_len = rgba.len() as u32;
        p.extend_from_slice(&0u32.to_le_bytes());
        p.extend_from_slice(&byte_len.to_le_bytes());
        p.extend_from_slice(&byte_len.to_le_bytes());
        p.extend_from_slice(&0u32.to_le_bytes());
        // `PF_A8R8G8B8` stores `[B, G, R, A]` on disk in little-endian UE3.
        for px in rgba.chunks_exact(4) {
            p.push(px[2]);
            p.push(px[1]);
            p.push(px[0]);
            p.push(px[3]);
        }
        p.extend_from_slice(&width.to_le_bytes());
        p.extend_from_slice(&height.to_le_bytes());
        p
    }

    fn linear_color_bytes(r: f32, g: f32, b: f32, a: f32) -> Vec<u8> {
        let mut out = Vec::with_capacity(16);
        for v in [r, g, b, a] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    fn vec2_bytes(x: f32, y: f32) -> Vec<u8> {
        let mut out = Vec::with_capacity(8);
        out.extend_from_slice(&x.to_le_bytes());
        out.extend_from_slice(&y.to_le_bytes());
        out
    }

    fn raw_dist_body(b: &mut PackageBuilder, table: &[f32]) -> Vec<u8> {
        let mut raw = Vec::with_capacity(table.len() * 4);
        for &v in table {
            raw.extend_from_slice(&v.to_le_bytes());
        }
        let mut body = b.array_tag("LookupTable", table.len() as i32, &raw);
        body.extend_from_slice(&b.none());
        body
    }

    fn build_synthetic_startup_bytes() -> Vec<u8> {
        let mut b = PackageBuilder::new_empty();
        let pkg_core = b.add_import("Core", "Package", 0, "Core");
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let pkg_willow = b.add_import("Core", "Package", 0, "WillowGame");

        let cls_pkg = b.add_import("Core", "Class", pkg_core, "Package");
        let cls_tex2d = b.add_import("Core", "Class", pkg_engine, "Texture2D");
        let cls_tex_movie = b.add_import("Core", "Class", pkg_engine, "TextureMovie");
        let cls_mat = b.add_import("Core", "Class", pkg_engine, "Material");
        let cls_mic = b.add_import("Core", "Class", pkg_engine, "MaterialInstanceConstant");
        let cls_expr_scalar =
            b.add_import("Core", "Class", pkg_engine, "MaterialExpressionScalarParameter");
        let cls_expr_vec =
            b.add_import("Core", "Class", pkg_engine, "MaterialExpressionVectorParameter");
        let cls_part_sys = b.add_import("Core", "Class", pkg_engine, "ParticleSystem");
        let cls_mod_req = b.add_import("Core", "Class", pkg_engine, "ParticleModuleRequired");
        let cls_mod_size = b.add_import("Core", "Class", pkg_engine, "ParticleModuleSize");
        let cls_mod_loc = b.add_import("Core", "Class", pkg_engine, "ParticleModuleLocation");
        let cls_mod_col = b.add_import("Core", "Class", pkg_engine, "ParticleModuleColor");
        let cls_mod_life = b.add_import("Core", "Class", pkg_engine, "ParticleModuleLifetime");
        let cls_dialog_globals =
            b.add_import("Core", "Class", pkg_willow, "WillowDialogGlobalsDefinition");
        let cls_beh_vog =
            b.add_import("Core", "Class", pkg_willow, "Behavior_VoGScreenParticle");
        let cls_dialog_name = b.add_import("Core", "Class", pkg_willow, "WillowDialogNameTag");
        let cls_emote =
            b.add_import("Core", "Class", pkg_willow, "WillowDialogEmoteDefinition");

        // Package hierarchy: FX_ENV_VOG.{Materials,Particles,Textures}
        let p_fx = b.add_export(cls_pkg, "FX_ENV_VOG", vec![0u8; 4]);
        let p_fx_mat = b.add_export_with(Export {
            outer: p_fx,
            ..Export::new(cls_pkg, "Materials", vec![0u8; 4])
        });
        let p_fx_part = b.add_export_with(Export {
            outer: p_fx,
            ..Export::new(cls_pkg, "Particles", vec![0u8; 4])
        });
        let p_fx_tex = b.add_export_with(Export {
            outer: p_fx,
            ..Export::new(cls_pkg, "Textures", vec![0u8; 4])
        });

        // Synthetic 4x4 Echo_Masks (bright center R/G, zero corners, zero B)
        let mut mask_rgba = vec![0u8; 4 * 4 * 4];
        for y in 0..4 {
            for x in 0..4 {
                let i = (y * 4 + x) * 4;
                let center = (x == 1 || x == 2) && (y == 1 || y == 2);
                mask_rgba[i] = if center { 240 } else { 0 };
                mask_rgba[i + 1] = if center { 255 } else { 40 };
                mask_rgba[i + 2] = 0;
                mask_rgba[i + 3] = 255;
            }
        }
        let mask_payload = build_synthetic_argb_texture_payload(&mut b, 4, 4, &mask_rgba);
        let exp_echo_masks = b.add_export_with(Export {
            outer: p_fx_tex,
            ..Export::new(cls_tex2d, "Echo_Masks", mask_payload)
        });

        // Synthetic 4x4 electric_light static noise
        let mut static_rgba = vec![0u8; 4 * 4 * 4];
        for y in 0..4 {
            for x in 0..4 {
                let i = (y * 4 + x) * 4;
                static_rgba[i] = (x * 60 + 20) as u8;
                static_rgba[i + 1] = (y * 50 + 30) as u8;
                static_rgba[i + 2] = if (x + y) % 2 == 0 { 200 } else { 80 };
                static_rgba[i + 3] = 255;
            }
        }
        let static_payload = build_synthetic_argb_texture_payload(&mut b, 4, 4, &static_rgba);
        let exp_electric = b.add_export_with(Export {
            outer: p_fx_tex,
            ..Export::new(cls_tex2d, "electric_light", static_payload)
        });

        // Synthetic VOG_Echo_Master + expressions
        let exp_master = b.add_export_with(Export {
            outer: p_fx_mat,
            ..Export::new(cls_mat, "VOG_Echo_Master", Vec::new())
        });
        let mut expr_static = 0u32.to_le_bytes().to_vec();
        expr_static.extend_from_slice(&b.name_tag("ParameterName", "StaticAmount"));
        expr_static.extend_from_slice(&b.float_tag("DefaultValue", 0.35));
        expr_static.extend_from_slice(&b.none());
        let exp_e1 = b.add_export_with(Export {
            outer: exp_master,
            ..Export::new(cls_expr_scalar, "Expr_Static", expr_static)
        });

        let mut expr_scan = 0u32.to_le_bytes().to_vec();
        expr_scan.extend_from_slice(&b.name_tag("ParameterName", "ScanLinesAmount"));
        expr_scan.extend_from_slice(&b.float_tag("DefaultValue", 0.15));
        expr_scan.extend_from_slice(&b.none());
        let exp_e2 = b.add_export_with(Export {
            outer: exp_master,
            ..Export::new(cls_expr_scalar, "Expr_Scan", expr_scan)
        });

        let mut expr_hue = 0u32.to_le_bytes().to_vec();
        expr_hue.extend_from_slice(&b.name_tag("ParameterName", "Hue"));
        expr_hue.extend_from_slice(&b.struct_tag(
            "DefaultValue",
            "LinearColor",
            &linear_color_bytes(1.0, 1.5, 2.5, 1.0),
        ));
        expr_hue.extend_from_slice(&b.none());
        let exp_e3 = b.add_export_with(Export {
            outer: exp_master,
            ..Export::new(cls_expr_vec, "Expr_Hue", expr_hue)
        });

        let mut master_payload = 0u32.to_le_bytes().to_vec();
        master_payload.extend_from_slice(&b.enum_tag("BlendMode", "EBlendMode", "BLEND_Translucent"));
        master_payload.extend_from_slice(&b.enum_tag(
            "LightingModel",
            "EMaterialLightingModel",
            "MLM_Unlit",
        ));
        master_payload.extend_from_slice(&b.bool_tag("bDisableEdgeDetection", true));
        master_payload.extend_from_slice(&b.bool_tag("bUsedWithParticleSprites", true));
        let mut expr_arr = Vec::new();
        for e in [exp_e1, exp_e2, exp_e3] {
            expr_arr.extend_from_slice(&e.to_le_bytes());
        }
        master_payload.extend_from_slice(&b.array_tag("Expressions", 3, &expr_arr));
        master_payload.extend_from_slice(&b.none());
        b.set_payload(exp_master, master_payload);

        // Synthetic Angel_Echo_INST overriding Hue & EchoOpacity and binding textures
        let mut sp_elem = b.name_tag("ParameterName", "EchoOpacity");
        sp_elem.extend_from_slice(&b.float_tag("ParameterValue", 0.85));
        sp_elem.extend_from_slice(&b.none());

        let mut vp_elem = b.name_tag("ParameterName", "Hue");
        vp_elem.extend_from_slice(&b.struct_tag(
            "ParameterValue",
            "LinearColor",
            &linear_color_bytes(1.2, 1.9, 3.1, 1.0),
        ));
        vp_elem.extend_from_slice(&b.none());

        let mut tp_elems = Vec::new();
        for (pname, pref) in [("Echo_Masks", exp_echo_masks), ("VOG_static", exp_electric)] {
            tp_elems.extend_from_slice(&b.name_tag("ParameterName", pname));
            tp_elems.extend_from_slice(&b.object_tag("ParameterValue", pref));
            tp_elems.extend_from_slice(&b.none());
        }

        let mut mic_payload = 0u32.to_le_bytes().to_vec();
        mic_payload.extend_from_slice(&b.object_tag("Parent", exp_master));
        mic_payload.extend_from_slice(&b.array_tag("ScalarParameterValues", 1, &sp_elem));
        mic_payload.extend_from_slice(&b.array_tag("VectorParameterValues", 1, &vp_elem));
        mic_payload.extend_from_slice(&b.array_tag("TextureParameterValues", 2, &tp_elems));
        mic_payload.extend_from_slice(&b.none());
        let exp_mic = b.add_export_with(Export {
            outer: p_fx_mat,
            ..Export::new(cls_mic, "Angel_Echo_INST", mic_payload)
        });

        // Synthetic Part_VoG_Echo + child modules
        let mut part_payload = 0u32.to_le_bytes().to_vec();
        part_payload.extend_from_slice(&b.none());
        let exp_part = b.add_export_with(Export {
            outer: p_fx_part,
            ..Export::new(cls_part_sys, "Part_VoG_Echo", part_payload)
        });

        let mut req_p = 0u32.to_le_bytes().to_vec();
        req_p.extend_from_slice(&b.object_tag("Material", exp_mic));
        req_p.extend_from_slice(&b.enum_tag(
            "ScreenAlignment",
            "EParticleScreenAlignment",
            "PSA_Rectangle",
        ));
        req_p.extend_from_slice(&b.none());
        b.add_export_with(Export {
            outer: exp_part,
            ..Export::new(cls_mod_req, "ParticleModuleRequired_0", req_p)
        });

        let size_dist = raw_dist_body(&mut b, &[0.0, 12.0, 12.0, 9.0, 0.0, 12.0, 9.0, 0.0]);
        let mut size_p = 0u32.to_le_bytes().to_vec();
        size_p.extend_from_slice(&b.struct_tag("StartSize", "RawDistributionVector", &size_dist));
        size_p.extend_from_slice(&b.none());
        b.add_export_with(Export {
            outer: exp_part,
            ..Export::new(cls_mod_size, "ParticleModuleSize_0", size_p)
        });

        let loc_dist = raw_dist_body(&mut b, &[0.0, 3.25, 0.0, 3.25, 0.0, 0.0, 3.25, 0.0]);
        let mut loc_p = 0u32.to_le_bytes().to_vec();
        loc_p.extend_from_slice(&b.struct_tag(
            "StartLocation",
            "RawDistributionVector",
            &loc_dist,
        ));
        loc_p.extend_from_slice(&b.none());
        b.add_export_with(Export {
            outer: exp_part,
            ..Export::new(cls_mod_loc, "ParticleModuleLocation_0", loc_p)
        });

        let col_dist = raw_dist_body(&mut b, &[1.0, 1.0, 1.0, 1.0, 1.0]);
        let alpha_dist = raw_dist_body(&mut b, &[0.88, 0.88, 0.88, 0.88]);
        let mut col_p = 0u32.to_le_bytes().to_vec();
        col_p.extend_from_slice(&b.struct_tag("StartColor", "RawDistributionVector", &col_dist));
        col_p.extend_from_slice(&b.struct_tag("StartAlpha", "RawDistributionFloat", &alpha_dist));
        col_p.extend_from_slice(&b.none());
        b.add_export_with(Export {
            outer: exp_part,
            ..Export::new(cls_mod_col, "ParticleModuleColor_0", col_p)
        });

        let life_dist = raw_dist_body(&mut b, &[45.0, 45.0, 45.0, 45.0]);
        let mut life_p = 0u32.to_le_bytes().to_vec();
        life_p.extend_from_slice(&b.struct_tag("Lifetime", "RawDistributionFloat", &life_dist));
        life_p.extend_from_slice(&b.none());
        b.add_export_with(Export {
            outer: exp_part,
            ..Export::new(cls_mod_life, "ParticleModuleLifetime_0", life_p)
        });

        // Synthetic DialogGlobals & Behavior_VoGScreenParticle_0
        let p_gd_globals = b.add_export(cls_pkg, "GD_Globals", vec![0u8; 4]);
        let p_dialog = b.add_export_with(Export {
            outer: p_gd_globals,
            ..Export::new(cls_pkg, "Dialog", vec![0u8; 4])
        });
        let exp_dg = b.add_export_with(Export {
            outer: p_dialog,
            ..Export::new(cls_dialog_globals, "DialogGlobals", Vec::new())
        });

        let mut params_body = b.object_tag("Template", exp_part);
        params_body.extend_from_slice(&b.object_tag("TemplateScreenParticleMaterial", exp_mic));
        params_body.extend_from_slice(&b.name_tag("MatParamName", "VoGMaterial"));
        params_body.extend_from_slice(&b.name_tag("ParticleTag", "VogEchoParticle"));
        params_body.extend_from_slice(&b.struct_tag(
            "ContentDims",
            "Vector2D",
            &vec2_bytes(16.0, 9.0),
        ));
        params_body.extend_from_slice(&b.float_tag("ParticleDepth", 20.0));
        params_body.extend_from_slice(&b.enum_tag(
            "ScalingMode",
            "ScreenParticleScalingMode",
            "ESPSM_FitToVertical",
        ));
        params_body.extend_from_slice(&b.none());

        let mut beh_p = 0u32.to_le_bytes().to_vec();
        beh_p.extend_from_slice(&b.name_tag("TextureMovieParamName", "VOG_Movie"));
        beh_p.extend_from_slice(&b.struct_tag(
            "Parameters",
            "ScreenParticleInitParams",
            &params_body,
        ));
        beh_p.extend_from_slice(&b.none());
        let exp_beh = b.add_export_with(Export {
            outer: exp_dg,
            ..Export::new(cls_beh_vog, "Behavior_VoGScreenParticle_0", beh_p)
        });

        let mut dg_p = 0u32.to_le_bytes().to_vec();
        dg_p.extend_from_slice(&b.array_tag(
            "OnStartEchoCallBehaviors",
            1,
            &exp_beh.to_le_bytes(),
        ));
        dg_p.extend_from_slice(&b.none());
        b.set_payload(exp_dg, dg_p);

        // Synthetic Emotes, TextureMovies, and DialogName_Angel
        let p_binks = b.add_export(cls_pkg, "SynthBinks", vec![0u8; 4]);
        let mut m1_p = 0u32.to_le_bytes().to_vec();
        m1_p.extend_from_slice(&b.int_tag("SizeX", 320));
        m1_p.extend_from_slice(&b.int_tag("SizeY", 180));
        m1_p.extend_from_slice(&b.str_tag("MovieName", "Synth_Normal_Angel.bik"));
        m1_p.extend_from_slice(&b.none());
        let exp_mov_normal = b.add_export_with(Export {
            outer: p_binks,
            ..Export::new(cls_tex_movie, "Synth_Normal", m1_p)
        });

        let mut m2_p = 0u32.to_le_bytes().to_vec();
        m2_p.extend_from_slice(&b.int_tag("SizeX", 320));
        m2_p.extend_from_slice(&b.int_tag("SizeY", 180));
        m2_p.extend_from_slice(&b.bool_tag("Looping", false));
        m2_p.extend_from_slice(&b.str_tag("MovieName", "Synth_Happy_Angel.bik"));
        m2_p.extend_from_slice(&b.none());
        let exp_mov_happy = b.add_export_with(Export {
            outer: p_binks,
            ..Export::new(cls_tex_movie, "Synth_Happy", m2_p)
        });

        let exp_em_norm = b.add_export_with(Export {
            outer: p_binks,
            ..Export::new(cls_emote, "Angel_Emote_Normal", vec![0u8; 4])
        });
        let exp_em_happy = b.add_export_with(Export {
            outer: p_binks,
            ..Export::new(cls_emote, "Angel_Emote_Happy", vec![0u8; 4])
        });

        let build_video_portrait_info = |b: &mut PackageBuilder, mov: i32| -> Vec<u8> {
            let mut vp = b.object_tag("VideoMovie", mov);
            vp.extend_from_slice(&b.none());
            let mut info = b.enum_tag("PortraitType", "EchoPortraitType", "ECHO_PORTRAIT_Video");
            info.extend_from_slice(&b.struct_tag("VideoPortrait", "VideoPortraitData", &vp));
            info.extend_from_slice(&b.none());
            info
        };

        let def_info = build_video_portrait_info(&mut b, exp_mov_normal);
        let mut ep_items = Vec::new();
        for (em, mov) in [(exp_em_norm, exp_mov_normal), (exp_em_happy, exp_mov_happy)] {
            let info = build_video_portrait_info(&mut b, mov);
            ep_items.extend_from_slice(&b.object_tag("Emote", em));
            ep_items.extend_from_slice(&b.struct_tag("EmotePortrait", "EchoPortraitInfo", &info));
            ep_items.extend_from_slice(&b.none());
        }

        let p_npc = b.add_export(cls_pkg, "GD_Dialog_NPC", vec![0u8; 4]);
        let p_names = b.add_export_with(Export {
            outer: p_npc,
            ..Export::new(cls_pkg, "Names", vec![0u8; 4])
        });
        let mut dn_p = 0u32.to_le_bytes().to_vec();
        dn_p.extend_from_slice(&b.str_tag("CallerName", "Angel"));
        dn_p.extend_from_slice(&b.name_tag("NameTag", "Angel"));
        dn_p.extend_from_slice(&b.struct_tag(
            "DefaultEchoPortrait",
            "EchoPortraitInfo",
            &def_info,
        ));
        dn_p.extend_from_slice(&b.array_tag("EmotePortraits", 2, &ep_items));
        dn_p.extend_from_slice(&b.none());
        b.add_export_with(Export {
            outer: p_names,
            ..Export::new(cls_dialog_name, "DialogName_Angel", dn_p)
        });

        b.build()
    }

    fn build_synthetic_glacial_bytes() -> Vec<u8> {
        let mut b = PackageBuilder::new_empty();
        let pkg_core = b.add_import("Core", "Package", 0, "Core");
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_pkg = b.add_import("Core", "Class", pkg_core, "Package");
        let cls_tex2d = b.add_import("Core", "Class", pkg_engine, "Texture2D");

        let p_prop = b.add_export(cls_pkg, "Prop_Electronics", vec![0u8; 4]);
        let p_tex = b.add_export_with(Export {
            outer: p_prop,
            ..Export::new(cls_pkg, "Textures", vec![0u8; 4])
        });
        let mut rgba = vec![0u8; 4 * 4 * 4];
        for px in rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&[190, 140, 110, 255]);
        }
        let payload = build_synthetic_argb_texture_payload(&mut b, 4, 4, &rgba);
        b.add_export_with(Export {
            outer: p_tex,
            ..Export::new(cls_tex2d, "Tex_StaticAngelMonitor", payload)
        });
        b.build()
    }

    fn build_synthetic_willow_bytes(fade_sec: f32) -> Vec<u8> {
        let mut b = PackageBuilder::new_empty();
        let pkg_willow = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_wpc = b.add_import("Core", "Class", pkg_willow, "WillowPlayerController");
        let mut p = 0u32.to_le_bytes().to_vec();
        p.extend_from_slice(&b.float_tag("EchoPSCFadeTime", fade_sec));
        p.extend_from_slice(&b.none());
        b.add_export(cls_wpc, "Default__WillowPlayerController", p);
        b.build()
    }

    #[test]
    fn extracts_complete_synthetic_vog_bundle_from_disk() {
        let dir = ScratchDir::new("complete");
        fs::write(dir.path().join("Startup.upk"), build_synthetic_startup_bytes()).unwrap();
        fs::write(
            dir.path().join("Glacial_Dynamic.upk"),
            build_synthetic_glacial_bytes(),
        )
        .unwrap();
        fs::write(
            dir.path().join("WillowGame.upk"),
            build_synthetic_willow_bytes(0.75),
        )
        .unwrap();

        let assets = extract_vog_echo_assets(dir.path()).expect("synthetic bundle must extract");
        assert_eq!((assets.echo_masks.width, assets.echo_masks.height), (4, 4));
        assert_eq!(assets.echo_masks.rgba[0], 0); // corner R = 0
        assert_eq!(assets.echo_masks.rgba[(1 * 4 + 1) * 4], 240); // center R = 240
        assert_eq!(
            (assets.electric_light.width, assets.electric_light.height),
            (4, 4)
        );
        let mon = assets
            .static_angel_monitor
            .as_ref()
            .expect("Tex_StaticAngelMonitor must decode");
        assert_eq!((mon.width, mon.height), (4, 4));
        assert_eq!(&mon.rgba[0..4], &[190, 140, 110, 255]);

        assert_eq!(assets.material.blend_mode, "BLEND_Translucent");
        assert_eq!(assets.material.lighting_model, "MLM_Unlit");
        assert!(assets.material.disable_edge_detection);
        assert!(assets.material.used_with_particle_sprites);
        assert_eq!(assets.material.hue, [1.2, 1.9, 3.1, 1.0]);
        assert!((assets.material.echo_opacity - 0.85).abs() < 1e-6);
        assert!((assets.material.static_amount - 0.35).abs() < 1e-6);
        assert!((assets.material.scan_lines_amount - 0.15).abs() < 1e-6);

        assert_eq!(assets.particle.scaling_mode, VogScalingMode::FitToVertical);
        assert_eq!(assets.particle.content_dims, [16.0, 9.0]);
        assert!((assets.particle.particle_depth - 20.0).abs() < 1e-6);
        assert_eq!(assets.particle.screen_alignment, "PSA_Rectangle");
        assert_eq!(assets.particle.start_size, [12.0, 9.0, 0.0]);
        assert_eq!(assets.particle.start_location, [0.0, 3.25, 0.0]);
        assert!((assets.particle.start_alpha - 0.88).abs() < 1e-6);
        assert!((assets.particle.lifetime_sec - 45.0).abs() < 1e-6);
        assert!((assets.particle.echo_psc_fade_time_sec - 0.75).abs() < 1e-6);

        assert_eq!(assets.angel_portraits.caller_name, "Angel");
        assert_eq!(
            assets
                .angel_portraits
                .default_video_movie
                .as_ref()
                .map(|m| m.movie_name.as_str()),
            Some("Synth_Normal_Angel.bik")
        );
        let happy = assets
            .angel_portraits
            .video_for_emote("happy")
            .expect("short emote suffix must match");
        assert_eq!(happy.movie_name, "Synth_Happy_Angel.bik");
        assert!(!happy.looping);
        assert_eq!(
            assets.angel_portraits.emote_movie_map().len(),
            2,
            "both synthetic video emotes must be mapped"
        );
    }

    #[test]
    fn extracts_when_optional_glacial_and_willow_packages_are_absent() {
        let dir = ScratchDir::new("startup-only");
        // Also verify install-root layout (`WillowGame/CookedPCConsole/Startup.upk`).
        let cooked = dir.path().join("WillowGame").join("CookedPCConsole");
        fs::create_dir_all(&cooked).unwrap();
        fs::write(cooked.join("Startup.upk"), build_synthetic_startup_bytes()).unwrap();

        let assets = extract_vog_echo_assets(dir.path()).expect("install root must resolve");
        assert!(assets.static_angel_monitor.is_none());
        assert!(
            (assets.particle.echo_psc_fade_time_sec - DEFAULT_ECHO_PSC_FADE_TIME_SEC).abs() < 1e-6
        );
    }

    #[test]
    fn rejects_missing_directory_missing_startup_and_corrupt_packages() {
        let dir = ScratchDir::new("errors");
        let missing = dir.path().join("does-not-exist");
        assert!(matches!(
            extract_vog_echo_assets(&missing),
            Err(VogAssetError::NotADirectory(_))
        ));

        assert!(matches!(
            extract_vog_echo_assets(dir.path()),
            Err(VogAssetError::MissingStartupPackage(_))
        ));

        // Corrupt Startup.upk bytes must fail cleanly without panicking.
        fs::write(dir.path().join("Startup.upk"), b"NOT_A_UPK_FILE").unwrap();
        assert!(matches!(
            extract_vog_echo_assets(dir.path()),
            Err(VogAssetError::Package(_))
        ));

        // Empty valid package missing Angel_Echo_INST must return MissingExport.
        let mut empty_pkg = PackageBuilder::new_empty();
        fs::write(dir.path().join("Startup.upk"), empty_pkg.build()).unwrap();
        assert!(matches!(
            extract_vog_echo_assets(dir.path()),
            Err(VogAssetError::MissingExport { .. })
        ));
    }

    #[test]
    fn decoded_vog_texture_enforces_strict_bounds() {
        assert!(matches!(
            DecodedVogTexture::new(0, 4, Vec::new(), "zero", "PF_A8R8G8B8", 0, false),
            Err(VogAssetError::InvalidTextureDimensions { .. })
        ));
        assert!(matches!(
            DecodedVogTexture::new(4, 4, vec![0u8; 12], "short", "PF_A8R8G8B8", 0, false),
            Err(VogAssetError::InvalidTextureDimensions { .. })
        ));
        assert!(matches!(
            DecodedVogTexture::new(u32::MAX, u32::MAX, Vec::new(), "overflow", "PF_A8R8G8B8", 0, false),
            Err(VogAssetError::InvalidTextureDimensions { .. })
        ));
        let ok = DecodedVogTexture::new(2, 2, vec![255u8; 16], "ok", "PF_A8R8G8B8", 0, false)
            .expect("valid 2x2 RGBA8 must succeed");
        assert_eq!((ok.width, ok.height), (2, 2));
    }

    #[test]
    fn emote_lookup_falls_back_cleanly_and_is_case_insensitive() {
        let table = VogDialogPortraitTable {
            dialog_name_path: "Synth.DialogName_Angel".to_string(),
            caller_name: "Angel".to_string(),
            name_tag: "Angel".to_string(),
            default_portrait_kind: VogPortraitKind::Video,
            default_video_movie: Some(VogVideoMovieRef {
                object_path: "Synth.DefaultMovie".to_string(),
                movie_name: "Default.bik".to_string(),
                width: 320,
                height: 180,
                looping: true,
            }),
            default_scaleform_name: None,
            default_scaleform_movie_path: None,
            emote_portraits: vec![VogEmotePortraitEntry {
                emote_path: "Synth.Emotes.Angel_Emote_Pain".to_string(),
                emote_leaf: "Angel_Emote_Pain".to_string(),
                portrait_kind: VogPortraitKind::Video,
                video_movie: Some(VogVideoMovieRef {
                    object_path: "Synth.PainMovie".to_string(),
                    movie_name: "Pain.bik".to_string(),
                    width: 320,
                    height: 180,
                    looping: true,
                }),
                scaleform_name: None,
                scaleform_movie_path: None,
            }],
        };

        assert_eq!(
            table
                .resolve_video_movie(Some("PAIN"))
                .map(|m| m.movie_name.as_str()),
            Some("Pain.bik")
        );
        assert_eq!(
            table
                .resolve_video_movie(Some("UnknownEmote"))
                .map(|m| m.movie_name.as_str()),
            Some("Default.bik")
        );
        assert_eq!(
            table
                .resolve_video_movie(None)
                .map(|m| m.movie_name.as_str()),
            Some("Default.bik")
        );
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation (Startup.upk, Glacial_Dynamic.upk, WillowGame.upk)"]
    fn real_install_extracts_vog_echo_assets_from_cooked_pc_console() {
        let root_or_cooked = std::env::var("OW_BL2_ROOT")
            .or_else(|_| std::env::var("BL2_INSTALL_ROOT"))
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                PathBuf::from(
                    r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
                )
            });

        let assets = extract_vog_echo_assets(&root_or_cooked)
            .expect("installed BL2 CookedPCConsole must extract VoG hologram assets");

        // 1. Cooked textures decoded dynamically from Startup.upk + Glacial_Dynamic.upk
        assert_eq!(
            (assets.echo_masks.width, assets.echo_masks.height),
            (64, 64),
            "Echo_Masks top resident mip (LODBias=2) must be 64x64"
        );
        assert_eq!(
            (assets.electric_light.width, assets.electric_light.height),
            (256, 256),
            "electric_light must decode at 256x256 from CharTextures.tfc"
        );
        let mon = assets
            .static_angel_monitor
            .as_ref()
            .expect("Tex_StaticAngelMonitor must decode from Glacial_Dynamic.upk");
        assert_eq!((mon.width, mon.height), (256, 256));

        // Verify Echo_Masks radial oval mask shape (center bright in R & G, corner black, B zero).
        let center_idx = (32 * 64 + 32) * 4;
        assert!(
            assets.echo_masks.rgba[center_idx] > 200
                && assets.echo_masks.rgba[center_idx + 1] > 200,
            "Echo_Masks center R/G must be bright: {:?}",
            &assets.echo_masks.rgba[center_idx..center_idx + 4]
        );
        assert_eq!(
            assets.echo_masks.rgba[0], 0,
            "Echo_Masks corner R must be 0"
        );
        assert_eq!(
            assets.echo_masks.rgba[center_idx + 2], 0,
            "Echo_Masks B channel is unused (0)"
        );

        // 2. Material parameters dynamically read from VOG_Echo_Master + Angel_Echo_INST
        assert_eq!(assets.material.blend_mode, "BLEND_Translucent");
        assert_eq!(assets.material.lighting_model, "MLM_Unlit");
        assert!(assets.material.disable_edge_detection);
        assert_eq!(assets.material.hue, [1.5, 1.8, 3.0, 1.0]);
        assert!((assets.material.echo_opacity - 1.0).abs() < 1e-6);
        assert!((assets.material.static_amount - 0.3).abs() < 1e-5);
        assert!((assets.material.scan_lines_amount - 0.1).abs() < 1e-5);

        // 3. Particle & screen-scaling parameters from Behavior_VoGScreenParticle_0 + Part_VoG_Echo + WillowGame.upk
        assert_eq!(assets.particle.scaling_mode, VogScalingMode::FitToVertical);
        assert_eq!(assets.particle.content_dims, [16.0, 9.0]);
        assert!((assets.particle.particle_depth - 20.0).abs() < 1e-5);
        assert_eq!(assets.particle.screen_alignment, "PSA_Rectangle");
        assert!((assets.particle.echo_psc_fade_time_sec - 0.5).abs() < 1e-6);
        assert!((assets.particle.start_alpha - 0.9).abs() < 1e-5);

        // 4. DialogName_Angel emote -> .bik movie table
        assert_eq!(assets.angel_portraits.caller_name, "Angel");
        let emote_map = assets.angel_portraits.emote_movie_map();
        assert!(
            emote_map
                .values()
                .any(|m| m.eq_ignore_ascii_case("VO_Ep2_Pt1_01_echo_Angel.bik")),
            "DialogName_Angel must resolve VO_Ep2_Pt1_01_echo_Angel.bik, got {:?}",
            emote_map
        );
        assert!(
            emote_map
                .values()
                .any(|m| m.eq_ignore_ascii_case("VO_Ep2_pt4_27_echo_Angel.bik")),
            "DialogName_Angel must resolve VO_Ep2_pt4_27_echo_Angel.bik, got {:?}",
            emote_map
        );
        assert!(
            emote_map
                .values()
                .any(|m| m.eq_ignore_ascii_case("VO_Ep12_Pt3_21_echo_Angel.bik")),
            "DialogName_Angel must resolve VO_Ep12_Pt3_21_echo_Angel.bik, got {:?}",
            emote_map
        );
        let lilith = assets
            .lilith_portraits
            .as_ref()
            .expect("DialogName_Lilith must also be extracted");
        assert!(
            lilith.emote_movie_map().len() >= 4,
            "DialogName_Lilith must have 4 video emotes, got {:?}",
            lilith.emote_movie_map()
        );

        println!(
            "Extracted VoG assets: Echo_Masks={}x{}, electric_light={}x{}, StaticAngelMonitor={}x{}, Hue={:?}, StaticAmount={:?}, ScanLinesAmount={:?}, EchoPSCFadeTime={:?}, AngelEmotes={:?}, LilithEmotes={:?}",
            assets.echo_masks.width,
            assets.echo_masks.height,
            assets.electric_light.width,
            assets.electric_light.height,
            mon.width,
            mon.height,
            assets.material.hue,
            assets.material.static_amount,
            assets.material.scan_lines_amount,
            assets.particle.echo_psc_fade_time_sec,
            emote_map,
            lilith.emote_movie_map(),
        );
    }
}
