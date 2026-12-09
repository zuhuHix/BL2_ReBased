//! Owner: lane W2-ASSETS. Texture reads: the port of `assets::readTexture` and its pixel decoders (`src/assets.cpp`):
//! `Texture2D` and `TerrainWeightMapTexture` exports in PF_DXT1, PF_DXT5, PF_A8R8G8B8 or PF_G8, their serialized mip
//! records, inline or TFC-streamed bulk data, LZO-compressed bulk through `ow_container::decode_package`, and the
//! decode to RGBA8.
//!
//! This file also holds what `mesh.rs` shares with it: [`AssetError`] and the bounds-checked readers the C++ file
//! keeps in its anonymous namespace (`count`, `real`, `u16`, `bulkArraySkip`, `write`).
//!
//! The layout comes from the C++ reader, which recovered it from the packages and checked it with structural
//! oracles; nothing here is re-derived (AGENTS.md rule 4). Every C++ check is present, in the C++ order, with the
//! C++ message (the CLI prints `Display`), and none is loosened (rule 5). Which pixels the game's renderer shows for
//! these bytes is UNVERIFIED: the decoders reproduce the C++ importer, not the game.

use std::fmt;
use std::path::Path;

use ow_container::ContainerError;
use ow_package::package::{Package, PackageError};
use ow_package::props::{self, ArrayTyper, PropError};
use ow_package::reader::{ReadError, Reader};
use ow_package::tables::read_name;

use crate::png;
use crate::tfc::TfcStore;

/// Why an asset could not be read or written. `Display` gives the C++ exception text, which the CLI prints after
/// `ow-package: `. The wrapped reader, package, property and container errors print their own text and pass their
/// causes on through `source()`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetError {
    Read(ReadError),
    Package(PackageError),
    Props(PropError),
    /// A compressed bulk payload that does not decode. The C++ prints its container decoder's own message here; the
    /// Rust container's texts differ from those (they are W1-LZO's), so this line's stderr differs from the C++.
    Container(ContainerError),
    /// "zero asset array stride"
    ZeroStride,
    /// "negative asset array count"
    NegativeCount,
    /// "asset array exceeds payload"
    ArrayPastPayload,
    /// "invalid bulk array stride"
    BulkArrayStride,
    /// "non-finite asset coordinate"
    NonFiniteCoordinate,
    /// "non-finite half UV"
    NonFiniteHalf,
    /// "cannot open asset output"
    OpenOutput,
    /// "asset output write failed"
    WriteOutput,
    /// The `--all-mips` directory could not be created. The C++ prints the `std::filesystem_error` text of its
    /// runtime here, which this text does not reproduce (UNVERIFIED wording, no test asserts it).
    CreateMipDirectory,
    /// "invalid PNG dimensions"
    PngDimensions,
    /// "PNG pixel buffer size mismatch"
    PngBufferSize,
    /// "invalid texture dimensions or exceeds 256 MiB decoded limit"
    TextureDimensions,
    /// "A8R8G8B8 mip byte count mismatch"
    ArgbSize,
    /// "G8 mip byte count mismatch"
    G8Size,
    /// "DXT mip byte count mismatch"
    DxtSize,
    /// "negative texture property size"
    NegativePropertySize,
    /// "texture property exceeds its payload"
    PropertyPastPayload,
    /// "export is not Texture2D or TerrainWeightMapTexture"
    NotTexture,
    /// "texture importer supports PF_DXT1/PF_DXT5/PF_A8R8G8B8/PF_G8"
    UnsupportedFormat,
    /// "TerrainWeightMapTexture importer supports PF_G8 only"
    TerrainFormat,
    /// "invalid texture mip count"
    MipCount,
    /// "unsupported texture bulk codec/flags"
    BulkFlags,
    /// "invalid texture mip dimensions"
    MipDimensions,
    /// "inline texture mip exceeds export payload"
    InlineMipPastPayload,
    /// "texture bulk decoded size mismatch"
    DecodedSize,
    /// "texture mip compressed data exceeds importer limit"
    CompressedLimit,
    /// "texture mip decoded data exceeds importer limit"
    DecodedLimit,
    /// "no resident texture mip"
    NoResidentMip,
    /// "selected texture mip is unavailable"
    MipUnavailable,
    /// "invalid/missing TFC cache name"
    TfcName,
    /// "cannot open texture cache"
    TfcOpen,
    /// "TFC mip exceeds cache"
    TfcRange,
    /// "TFC mip too large"
    TfcTooLarge,
    /// "TFC read failed"
    TfcRead,
    /// "export is not StaticMesh"
    NotStaticMesh,
    /// "source mesh LOD data unsupported"
    SourceLod,
    /// "invalid mesh LOD count"
    LodCount,
    /// "PS3 mesh section unsupported"
    Ps3Section,
    /// "invalid position stream"
    PositionStream,
    /// "invalid position bulk stride"
    PositionBulkStride,
    /// "position count mismatch"
    PositionCount,
    /// "invalid UV stream"
    UvStream,
    /// "UV bulk stride mismatch"
    UvBulkStride,
    /// "UV bulk count mismatch"
    UvBulkCount,
    /// "invalid color stream"
    ColorStream,
    /// "color bulk stride mismatch"
    ColorBulkStride,
    /// "color bulk count mismatch"
    ColorBulkCount,
    /// "LOD vertex count mismatch"
    LodVertexCount,
    /// "unsupported mesh index width"
    IndexWidth,
    /// "non-triangle index count"
    NonTriangle,
    /// "mesh index out of range"
    IndexRange,
    /// "invalid mesh section range"
    SectionRange,
    /// "selected mesh LOD is unavailable"
    LodUnavailable,
    /// "mesh vertex has no UV set"
    NoUvSet,
    /// "export is not LightMapTexture2D or ShadowMapTexture2D" ([`read_lighting_texture`]; no C++ counterpart)
    NotLightingTexture,
    /// "lighting texture payload does not end where its class's trailer does" ([`read_lighting_texture`])
    LightingTrailer,
}

impl fmt::Display for AssetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use AssetError as E;
        let text = match self {
            E::Read(e) => return e.fmt(f),
            E::Package(e) => return e.fmt(f),
            E::Props(e) => return e.fmt(f),
            E::Container(e) => return e.fmt(f),
            E::ZeroStride => "zero asset array stride",
            E::NegativeCount => "negative asset array count",
            E::ArrayPastPayload => "asset array exceeds payload",
            E::BulkArrayStride => "invalid bulk array stride",
            E::NonFiniteCoordinate => "non-finite asset coordinate",
            E::NonFiniteHalf => "non-finite half UV",
            E::OpenOutput => "cannot open asset output",
            E::WriteOutput => "asset output write failed",
            E::CreateMipDirectory => "cannot create the all-mips directory",
            E::PngDimensions => "invalid PNG dimensions",
            E::PngBufferSize => "PNG pixel buffer size mismatch",
            E::TextureDimensions => "invalid texture dimensions or exceeds 256 MiB decoded limit",
            E::ArgbSize => "A8R8G8B8 mip byte count mismatch",
            E::G8Size => "G8 mip byte count mismatch",
            E::DxtSize => "DXT mip byte count mismatch",
            E::NegativePropertySize => "negative texture property size",
            E::PropertyPastPayload => "texture property exceeds its payload",
            E::NotTexture => "export is not Texture2D or TerrainWeightMapTexture",
            E::UnsupportedFormat => "texture importer supports PF_DXT1/PF_DXT5/PF_A8R8G8B8/PF_G8",
            E::TerrainFormat => "TerrainWeightMapTexture importer supports PF_G8 only",
            E::MipCount => "invalid texture mip count",
            E::BulkFlags => "unsupported texture bulk codec/flags",
            E::MipDimensions => "invalid texture mip dimensions",
            E::InlineMipPastPayload => "inline texture mip exceeds export payload",
            E::DecodedSize => "texture bulk decoded size mismatch",
            E::CompressedLimit => "texture mip compressed data exceeds importer limit",
            E::DecodedLimit => "texture mip decoded data exceeds importer limit",
            E::NoResidentMip => "no resident texture mip",
            E::MipUnavailable => "selected texture mip is unavailable",
            E::TfcName => "invalid/missing TFC cache name",
            E::TfcOpen => "cannot open texture cache",
            E::TfcRange => "TFC mip exceeds cache",
            E::TfcTooLarge => "TFC mip too large",
            E::TfcRead => "TFC read failed",
            E::NotStaticMesh => "export is not StaticMesh",
            E::SourceLod => "source mesh LOD data unsupported",
            E::LodCount => "invalid mesh LOD count",
            E::Ps3Section => "PS3 mesh section unsupported",
            E::PositionStream => "invalid position stream",
            E::PositionBulkStride => "invalid position bulk stride",
            E::PositionCount => "position count mismatch",
            E::UvStream => "invalid UV stream",
            E::UvBulkStride => "UV bulk stride mismatch",
            E::UvBulkCount => "UV bulk count mismatch",
            E::ColorStream => "invalid color stream",
            E::ColorBulkStride => "color bulk stride mismatch",
            E::ColorBulkCount => "color bulk count mismatch",
            E::LodVertexCount => "LOD vertex count mismatch",
            E::IndexWidth => "unsupported mesh index width",
            E::NonTriangle => "non-triangle index count",
            E::IndexRange => "mesh index out of range",
            E::SectionRange => "invalid mesh section range",
            E::LodUnavailable => "selected mesh LOD is unavailable",
            E::NoUvSet => "mesh vertex has no UV set",
            E::NotLightingTexture => "export is not LightMapTexture2D or ShadowMapTexture2D",
            E::LightingTrailer => {
                "lighting texture payload does not end where its class's trailer does"
            }
        };
        f.write_str(text)
    }
}

impl std::error::Error for AssetError {
    /// The wrapped error prints its own text as this error's text, so its cause (if any) is this error's cause.
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            AssetError::Package(e) => e.source(),
            AssetError::Props(e) => e.source(),
            AssetError::Container(e) => e.source(),
            _ => None,
        }
    }
}

impl From<ReadError> for AssetError {
    fn from(e: ReadError) -> Self {
        AssetError::Read(e)
    }
}

impl From<PackageError> for AssetError {
    fn from(e: PackageError) -> Self {
        AssetError::Package(e)
    }
}

impl From<PropError> for AssetError {
    fn from(e: PropError) -> Self {
        AssetError::Props(e)
    }
}

impl From<ContainerError> for AssetError {
    fn from(e: ContainerError) -> Self {
        AssetError::Container(e)
    }
}

/// Fails with `error` unless `condition` holds (the C++ `check`).
pub(crate) fn check(condition: bool, error: AssetError) -> Result<(), AssetError> {
    if condition { Ok(()) } else { Err(error) }
}

/// One byte at the cursor (C++ `takeByte`).
pub(crate) fn take_byte(r: &mut Reader<'_>) -> Result<u8, AssetError> {
    Ok(r.take(1)?[0])
}

/// A little-endian `u16` at the cursor (C++ `u16`).
pub(crate) fn read_u16(r: &mut Reader<'_>) -> Result<u16, AssetError> {
    let b = r.take(2)?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

/// A finite `f32` at the cursor (C++ `real`).
pub(crate) fn real(r: &mut Reader<'_>) -> Result<f32, AssetError> {
    let value = f32::from_bits(r.u32()?);
    check(value.is_finite(), AssetError::NonFiniteCoordinate)?;
    Ok(value)
}

/// An `i32` element count whose `stride`-byte elements fit between the cursor and the reader's end (C++ `count`).
pub(crate) fn count(r: &mut Reader<'_>, stride: usize) -> Result<usize, AssetError> {
    check(stride != 0, AssetError::ZeroStride)?;
    let number = r.i32()?;
    check(number >= 0, AssetError::NegativeCount)?;
    let number = number as usize;
    let end = r.bytes().len().min(r.limit());
    check(
        r.pos() <= end && number <= (end - r.pos()) / stride,
        AssetError::ArrayPastPayload,
    )?;
    Ok(number)
}

/// Skips a bulk array: an element size of 1 to 1024 bytes, then a [`count`] of elements (C++ `bulkArraySkip`).
pub(crate) fn bulk_array_skip(r: &mut Reader<'_>) -> Result<(), AssetError> {
    let stride = r.u32()? as usize;
    check(stride > 0 && stride <= 1024, AssetError::BulkArrayStride)?;
    let number = count(r, stride)?;
    r.skip(number * stride)?;
    Ok(())
}

/// Writes `bytes` to `path`, created or truncated (C++ `write`, a binary-mode `ofstream`).
pub(crate) fn write_output(path: &Path, bytes: &[u8]) -> Result<(), AssetError> {
    use std::io::Write as _;
    let mut file = std::fs::File::create(path).map_err(|_| AssetError::OpenOutput)?;
    file.write_all(bytes).map_err(|_| AssetError::WriteOutput)?;
    file.flush().map_err(|_| AssetError::WriteOutput)
}

/// The tag walk of `Package::properties` that the C++ readers run before the native data, for its checks and its
/// end: the range checks, the export's path, then the walk with `typer`. Returns the absolute position after the
/// `None` tag and the payload's end.
pub(crate) fn walk_properties(
    package: &Package,
    index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
) -> Result<(usize, usize), AssetError> {
    let (_, object_end) = props::property_range(package, index, property_offset)?;
    package.path_of(index)?;
    let walked = props::read_tagged(package, index, property_offset, typer)?;
    let base = package.object(index)?.offset as usize;
    Ok((base + walked.end, object_end))
}

/// The class name of export or import `index` (the class object's name; empty for a class itself), as the C++
/// readers compare it.
pub(crate) fn class_name(package: &Package, index: i32) -> Result<String, AssetError> {
    let object = package.object(index)?;
    if object.class == 0 {
        return Ok(String::new());
    }
    Ok(package.object(object.class)?.name.clone())
}

/// The pixel formats the importer decodes.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Dxt1,
    Dxt5,
    A8R8G8B8,
    G8,
}

impl PixelFormat {
    fn parse(name: &str) -> Option<PixelFormat> {
        Some(match name {
            "PF_DXT1" => PixelFormat::Dxt1,
            "PF_DXT5" => PixelFormat::Dxt5,
            "PF_A8R8G8B8" => PixelFormat::A8R8G8B8,
            "PF_G8" => PixelFormat::G8,
            _ => return None,
        })
    }

    /// The `EPixelFormat` name the package stores.
    pub fn name(self) -> &'static str {
        match self {
            PixelFormat::Dxt1 => "PF_DXT1",
            PixelFormat::Dxt5 => "PF_DXT5",
            PixelFormat::A8R8G8B8 => "PF_A8R8G8B8",
            PixelFormat::G8 => "PF_G8",
        }
    }
}

/// Bulk data flags of a mip record: streamed from a TFC file.
pub const BULK_STREAMED: u32 = 1;
/// Bulk data flag: LZO-compressed (decoded as a package container).
pub const BULK_COMPRESSED: u32 = 16;
/// Bulk data flag: no data stored (the mip is skipped).
pub const BULK_UNUSED: u32 = 32;
/// Every flag the importer accepts (8 is accepted and has no effect, as in the C++).
const BULK_KNOWN: u32 = 1 | 8 | 16 | 32;

/// One decoded mip. Not kept yet: the raw DXT block bytes (for a BC1/BC3 upload); fields may be added.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureMip {
    /// The mip's position among the serialized records.
    pub index: usize,
    pub flags: u32,
    pub decoded_bytes: u32,
    pub stored_bytes: u32,
    pub offset: u32,
    pub width: u32,
    pub height: u32,
    /// `width * height` pixels, 4 bytes each, R, G, B, A, rows top first.
    pub rgba: Vec<u8>,
}

impl TextureMip {
    /// Whether the mip's bytes came from a TFC file.
    pub fn streamed(&self) -> bool {
        self.flags & BULK_STREAMED != 0
    }
}

/// A texture export with its resident mips. Fields may be added (non-exhaustive) as the host needs them.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureAsset {
    pub path: String,
    pub format: PixelFormat,
    /// The `TextureFileCacheName` property (empty when absent).
    pub cache_name: String,
    pub serialized_mip_count: usize,
    /// The mips with data, in serialized order (records flagged unused or with no decoded bytes are left out).
    pub mips: Vec<TextureMip>,
}

/// Block-compressed pixel formats that the host can upload directly to a BCn-capable GPU
/// (`wgpu::Features::TEXTURE_COMPRESSION_BC`), skipping CPU decompression.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressedFormat {
    /// `PF_DXT1`: 8 bytes per 4x4 block (`Bc1RgbaUnorm` / `Bc1RgbaUnormSrgb`).
    Bc1,
    /// `PF_DXT5`: 16 bytes per 4x4 block (`Bc3RgbaUnorm` / `Bc3RgbaUnormSrgb`).
    Bc3,
}

impl CompressedFormat {
    /// Bytes per 4x4 block: 8 for BC1 (`PF_DXT1`), 16 for BC3 (`PF_DXT5`).
    pub fn block_bytes(self) -> usize {
        match self {
            CompressedFormat::Bc1 => 8,
            CompressedFormat::Bc3 => 16,
        }
    }

    /// Matching UE3 [`PixelFormat`].
    pub fn pixel_format(self) -> PixelFormat {
        match self {
            CompressedFormat::Bc1 => PixelFormat::Dxt1,
            CompressedFormat::Bc3 => PixelFormat::Dxt5,
        }
    }

    /// Validates `(width, height)` against the importer's dimension limits and returns the exact raw BC block byte
    /// count (`ceil(width / 4) * ceil(height / 4) * block_bytes`).
    pub fn expected_bytes(self, width: u32, height: u32) -> Result<usize, AssetError> {
        texture_dimensions(width, height)?;
        Ok(width.div_ceil(4) as usize * height.div_ceil(4) as usize * self.block_bytes())
    }

    /// Decodes raw BC1/BC3 blocks to RGBA8 on the CPU, matching [`dxt`].
    pub fn decode_rgba(
        self,
        data: &[u8],
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, AssetError> {
        dxt(data, width, height, matches!(self, CompressedFormat::Bc3))
    }

    /// Returns whether any visible pixel `(x < width && y < height)` in `data` decodes to an alpha below `255`,
    /// without allocating an RGBA8 buffer.
    pub fn has_alpha_below_255(
        self,
        data: &[u8],
        width: u32,
        height: u32,
    ) -> Result<bool, AssetError> {
        match self {
            CompressedFormat::Bc1 => bc1_has_alpha_below_255(data, width, height),
            CompressedFormat::Bc3 => bc3_has_alpha_below_255(data, width, height),
        }
    }
}

/// One resident mip holding raw block-compressed BC1 (`PF_DXT1`) or BC3 (`PF_DXT5`) blocks without CPU RGBA decode.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressedMip {
    /// The mip's position among the serialized records.
    pub index: usize,
    pub flags: u32,
    pub decoded_bytes: u32,
    pub stored_bytes: u32,
    pub offset: u32,
    pub width: u32,
    pub height: u32,
    /// Raw BC1 (8 bytes/block) or BC3 (16 bytes/block) blocks, row-major 4x4 blocks top first.
    pub data: Vec<u8>,
}

impl CompressedMip {
    /// Whether the mip's bytes came from a TFC file.
    pub fn streamed(&self) -> bool {
        self.flags & BULK_STREAMED != 0
    }
}

/// A `PF_DXT1` or `PF_DXT5` texture export with its resident mips kept in native BC1/BC3 block form.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressedTextureAsset {
    pub path: String,
    pub format: CompressedFormat,
    /// The `TextureFileCacheName` property (empty when absent).
    pub cache_name: String,
    pub serialized_mip_count: usize,
    /// The mips with data, in serialized order (records flagged unused or with no decoded bytes are left out).
    pub mips: Vec<CompressedMip>,
}

impl CompressedTextureAsset {
    /// Decodes every resident mip to RGBA8 on the CPU (matching [`read_texture`] byte-for-byte) for GPUs or
    /// non-block-aligned mip chains that cannot upload native BC1/BC3 directly.
    pub fn to_rgba(self) -> Result<TextureAsset, AssetError> {
        let mut mips = Vec::with_capacity(self.mips.len());
        let mut total_decoded = 0usize;
        for mip in self.mips {
            let rgba = self.format.decode_rgba(&mip.data, mip.width, mip.height)?;
            check(
                rgba.len() <= 512 * MIB && total_decoded <= 512 * MIB - rgba.len(),
                AssetError::DecodedLimit,
            )?;
            total_decoded += rgba.len();
            mips.push(TextureMip {
                index: mip.index,
                flags: mip.flags,
                decoded_bytes: mip.decoded_bytes,
                stored_bytes: mip.stored_bytes,
                offset: mip.offset,
                width: mip.width,
                height: mip.height,
                rgba,
            });
        }
        Ok(TextureAsset {
            path: self.path,
            format: self.format.pixel_format(),
            cache_name: self.cache_name,
            serialized_mip_count: self.serialized_mip_count,
            mips,
        })
    }
}

/// Texture payload returned by [`read_texture_for_gpu`] and [`read_lighting_texture_for_gpu`]:
/// native BC1/BC3 blocks for `PF_DXT1` / `PF_DXT5`, or decoded RGBA8 for `PF_A8R8G8B8` / `PF_G8`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuTexture {
    Rgba(TextureAsset),
    Compressed(CompressedTextureAsset),
}

impl GpuTexture {
    /// Converts this texture to CPU-decoded RGBA8 (a zero-cost move for [`GpuTexture::Rgba`]).
    pub fn to_rgba(self) -> Result<TextureAsset, AssetError> {
        match self {
            GpuTexture::Rgba(asset) => Ok(asset),
            GpuTexture::Compressed(asset) => asset.to_rgba(),
        }
    }
}

/// A serialized mip record before its data is read.
struct MipRecord {
    index: usize,
    flags: u32,
    decoded_bytes: u32,
    stored_bytes: u32,
    offset: u32,
    width: u32,
    height: u32,
    inline_at: usize,
}

const MIB: usize = 1024 * 1024;

/// Reads texture export `index`: its tags from `property_offset` (walked with `typer` first, as the C++ does), its
/// mip records, and the data of every resident mip, from the package or from the TFC files under `tfc_root`.
pub fn read_texture(
    package: &Package,
    index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
    tfc_root: &Path,
) -> Result<TextureAsset, AssetError> {
    let class = class_name(package, index)?;
    check(
        class == "Texture2D" || class == "TerrainWeightMapTexture",
        AssetError::NotTexture,
    )?;
    read_mips(
        package,
        index,
        property_offset,
        typer,
        tfc_root,
        &class,
        None,
    )
}

/// Bytes after the mip records of a `Texture2D` or `ShadowMapTexture2D` export (lane H9-LIGHTMAPS census of the
/// installed Sanctuary levels: all 945 `Texture2D` and 65 `ShadowMapTexture2D` exports whose records parsed). What
/// the bytes hold is not read.
pub const TEXTURE_TRAILER: usize = 36;
/// Bytes after the mip records of a `LightMapTexture2D` export: the `Texture2D` trailer and one more 32-bit word
/// (all 136 in the same census; UNVERIFIED as the word's meaning, which is not read).
pub const LIGHTMAP_TRAILER: usize = TEXTURE_TRAILER + 4;

/// Reads a `LightMapTexture2D` or `ShadowMapTexture2D` export (lane H9-LIGHTMAPS; the C++ reader has no
/// counterpart and [`read_texture`] still refuses them). The tags, mip records and mip data read as a `Texture2D`'s;
/// the payload must then end exactly [`LIGHTMAP_TRAILER`] or [`TEXTURE_TRAILER`] bytes after the records, the
/// structural oracle the layout was checked with.
pub fn read_lighting_texture(
    package: &Package,
    index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
    tfc_root: &Path,
) -> Result<TextureAsset, AssetError> {
    let class = class_name(package, index)?;
    let trailer = match class.as_str() {
        "LightMapTexture2D" => LIGHTMAP_TRAILER,
        "ShadowMapTexture2D" => TEXTURE_TRAILER,
        _ => return Err(AssetError::NotLightingTexture),
    };
    read_mips(
        package,
        index,
        property_offset,
        typer,
        tfc_root,
        &class,
        Some(trailer),
    )
}

/// Reads texture export `index` for direct GPU upload: preserves raw validated BC1/BC3 blocks for `PF_DXT1` and
/// `PF_DXT5` (skipping CPU RGBA decompression), and decodes `PF_A8R8G8B8` / `PF_G8` to RGBA8. Applies the exact
/// same bounds, format, bulk-flag, LZO, and size checks as [`read_texture`].
pub fn read_texture_for_gpu(
    package: &Package,
    index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
    tfc_root: &Path,
) -> Result<GpuTexture, AssetError> {
    let class = class_name(package, index)?;
    check(
        class == "Texture2D" || class == "TerrainWeightMapTexture",
        AssetError::NotTexture,
    )?;
    read_mips_for_gpu(
        package,
        index,
        property_offset,
        typer,
        tfc_root,
        &class,
        None,
    )
}

/// Reads a `LightMapTexture2D` or `ShadowMapTexture2D` export for direct GPU upload: preserves raw validated
/// BC1/BC3 blocks for `PF_DXT1` / `PF_DXT5` and decodes `PF_A8R8G8B8` / `PF_G8` to RGBA8, with the exact same
/// class and trailer checks as [`read_lighting_texture`].
pub fn read_lighting_texture_for_gpu(
    package: &Package,
    index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
    tfc_root: &Path,
) -> Result<GpuTexture, AssetError> {
    let class = class_name(package, index)?;
    let trailer = match class.as_str() {
        "LightMapTexture2D" => LIGHTMAP_TRAILER,
        "ShadowMapTexture2D" => TEXTURE_TRAILER,
        _ => return Err(AssetError::NotLightingTexture),
    };
    read_mips_for_gpu(
        package,
        index,
        property_offset,
        typer,
        tfc_root,
        &class,
        Some(trailer),
    )
}

/// Parsed texture export header and serialized mip records, shared between CPU-decoded and GPU-native readers.
struct ParsedTexture {
    path: String,
    format: PixelFormat,
    cache_name: String,
    serialized_mip_count: usize,
    records: Vec<MipRecord>,
    object_end: usize,
}

fn parse_texture_header(
    package: &Package,
    index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
    class: &str,
    trailer: Option<usize>,
) -> Result<ParsedTexture, AssetError> {
    let (native_at, object_end) = walk_properties(package, index, property_offset, typer)?;
    let mut r = package.reader();
    let (format, cache) = texture_properties(package, &mut r, index, property_offset, object_end)?;
    let format = PixelFormat::parse(&format).ok_or(AssetError::UnsupportedFormat)?;
    check(
        class != "TerrainWeightMapTexture" || format == PixelFormat::G8,
        AssetError::TerrainFormat,
    )?;

    r.set_pos(native_at);
    r.set_limit(object_end);
    r.skip(16)?;
    let serialized = count(&mut r, 24)?;
    check(serialized > 0 && serialized <= 64, AssetError::MipCount)?;
    let mut records = Vec::with_capacity(serialized);
    for i in 0..serialized {
        let flags = r.u32()?;
        let decoded_bytes = r.u32()?;
        let stored_bytes = r.u32()?;
        let offset = r.u32()?;
        let inline_at = r.pos();
        check(flags & !BULK_KNOWN == 0, AssetError::BulkFlags)?;
        if flags & BULK_STREAMED == 0 && flags & BULK_UNUSED == 0 {
            r.skip(stored_bytes as usize)?;
        }
        let width = r.u32()?;
        let height = r.u32()?;
        check(width != 0 && height != 0, AssetError::MipDimensions)?;
        records.push(MipRecord {
            index: i,
            flags,
            decoded_bytes,
            stored_bytes,
            offset,
            width,
            height,
            inline_at,
        });
    }
    if let Some(trailer) = trailer {
        check(
            object_end.checked_sub(r.pos()) == Some(trailer),
            AssetError::LightingTrailer,
        )?;
    }

    Ok(ParsedTexture {
        path: package.path_of(index)?,
        format,
        cache_name: cache,
        serialized_mip_count: serialized,
        records,
        object_end,
    })
}

fn read_mip_payload(
    package: &Package,
    tfc: &TfcStore,
    cache_name: &str,
    object_end: usize,
    record: &MipRecord,
) -> Result<Vec<u8>, AssetError> {
    let mut payload = if record.flags & BULK_STREAMED != 0 {
        tfc.read(cache_name, record.offset, record.stored_bytes)?
    } else {
        let stored = record.stored_bytes as usize;
        check(
            record.inline_at <= object_end && stored <= object_end - record.inline_at,
            AssetError::InlineMipPastPayload,
        )?;
        package.data[record.inline_at..record.inline_at + stored].to_vec()
    };
    if record.flags & BULK_COMPRESSED != 0 {
        payload = ow_container::decode_package(&payload)?;
    }
    check(
        payload.len() == record.decoded_bytes as usize,
        AssetError::DecodedSize,
    )?;
    check(payload.len() <= 256 * MIB, AssetError::CompressedLimit)?;
    Ok(payload)
}

/// The tags, mip records and resident mips of texture export `index` of class `class`; with `trailer`, the payload
/// must end that many bytes after the records.
fn read_mips(
    package: &Package,
    index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
    tfc_root: &Path,
    class: &str,
    trailer: Option<usize>,
) -> Result<TextureAsset, AssetError> {
    let parsed = parse_texture_header(package, index, property_offset, typer, class, trailer)?;
    let mut asset = TextureAsset {
        path: parsed.path,
        format: parsed.format,
        cache_name: parsed.cache_name,
        serialized_mip_count: parsed.serialized_mip_count,
        mips: Vec::new(),
    };
    let tfc = TfcStore::new(tfc_root);
    let mut total_decoded = 0usize;
    for record in &parsed.records {
        if record.flags & BULK_UNUSED != 0 || record.decoded_bytes == 0 {
            continue;
        }
        let payload = read_mip_payload(
            package,
            &tfc,
            &asset.cache_name,
            parsed.object_end,
            record,
        )?;
        let rgba = match parsed.format {
            PixelFormat::G8 => grayscale(&payload, record.width, record.height)?,
            PixelFormat::A8R8G8B8 => argb(payload, record.width, record.height)?,
            PixelFormat::Dxt1 => dxt(&payload, record.width, record.height, false)?,
            PixelFormat::Dxt5 => dxt(&payload, record.width, record.height, true)?,
        };
        check(
            rgba.len() <= 512 * MIB && total_decoded <= 512 * MIB - rgba.len(),
            AssetError::DecodedLimit,
        )?;
        total_decoded += rgba.len();
        asset.mips.push(TextureMip {
            index: record.index,
            flags: record.flags,
            decoded_bytes: record.decoded_bytes,
            stored_bytes: record.stored_bytes,
            offset: record.offset,
            width: record.width,
            height: record.height,
            rgba,
        });
    }
    check(!asset.mips.is_empty(), AssetError::NoResidentMip)?;
    Ok(asset)
}

/// GPU-native variant of [`read_mips`]: keeps `PF_DXT1` / `PF_DXT5` mips as validated raw BC1/BC3 blocks without
/// CPU decompression, while decoding `PF_G8` / `PF_A8R8G8B8` to RGBA8 as usual.
fn read_mips_for_gpu(
    package: &Package,
    index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
    tfc_root: &Path,
    class: &str,
    trailer: Option<usize>,
) -> Result<GpuTexture, AssetError> {
    let parsed = parse_texture_header(package, index, property_offset, typer, class, trailer)?;
    let compressed_format = match parsed.format {
        PixelFormat::Dxt1 => Some(CompressedFormat::Bc1),
        PixelFormat::Dxt5 => Some(CompressedFormat::Bc3),
        PixelFormat::A8R8G8B8 | PixelFormat::G8 => None,
    };
    let tfc = TfcStore::new(tfc_root);
    let mut total_decoded = 0usize;
    if let Some(format) = compressed_format {
        let mut mips = Vec::new();
        for record in &parsed.records {
            if record.flags & BULK_UNUSED != 0 || record.decoded_bytes == 0 {
                continue;
            }
            let payload = read_mip_payload(
                package,
                &tfc,
                &parsed.cache_name,
                parsed.object_end,
                record,
            )?;
            let expected = format.expected_bytes(record.width, record.height)?;
            check(payload.len() == expected, AssetError::DxtSize)?;
            let decoded_rgba_len = record.width as usize * record.height as usize * 4;
            check(
                decoded_rgba_len <= 512 * MIB && total_decoded <= 512 * MIB - decoded_rgba_len,
                AssetError::DecodedLimit,
            )?;
            total_decoded += decoded_rgba_len;
            mips.push(CompressedMip {
                index: record.index,
                flags: record.flags,
                decoded_bytes: record.decoded_bytes,
                stored_bytes: record.stored_bytes,
                offset: record.offset,
                width: record.width,
                height: record.height,
                data: payload,
            });
        }
        check(!mips.is_empty(), AssetError::NoResidentMip)?;
        Ok(GpuTexture::Compressed(CompressedTextureAsset {
            path: parsed.path,
            format,
            cache_name: parsed.cache_name,
            serialized_mip_count: parsed.serialized_mip_count,
            mips,
        }))
    } else {
        let mut mips = Vec::new();
        for record in &parsed.records {
            if record.flags & BULK_UNUSED != 0 || record.decoded_bytes == 0 {
                continue;
            }
            let payload = read_mip_payload(
                package,
                &tfc,
                &parsed.cache_name,
                parsed.object_end,
                record,
            )?;
            let rgba = match parsed.format {
                PixelFormat::G8 => grayscale(&payload, record.width, record.height)?,
                PixelFormat::A8R8G8B8 => argb(payload, record.width, record.height)?,
                PixelFormat::Dxt1 | PixelFormat::Dxt5 => unreachable!(),
            };
            check(
                rgba.len() <= 512 * MIB && total_decoded <= 512 * MIB - rgba.len(),
                AssetError::DecodedLimit,
            )?;
            total_decoded += rgba.len();
            mips.push(TextureMip {
                index: record.index,
                flags: record.flags,
                decoded_bytes: record.decoded_bytes,
                stored_bytes: record.stored_bytes,
                offset: record.offset,
                width: record.width,
                height: record.height,
                rgba,
            });
        }
        check(!mips.is_empty(), AssetError::NoResidentMip)?;
        Ok(GpuTexture::Rgba(TextureAsset {
            path: parsed.path,
            format: parsed.format,
            cache_name: parsed.cache_name,
            serialized_mip_count: parsed.serialized_mip_count,
            mips,
        }))
    }
}

/// Writes `mip` as an RGBA PNG (C++ `writeTexturePng`).
pub fn write_texture_png(mip: &TextureMip, output: &Path) -> Result<(), AssetError> {
    let bytes = png::encode(mip.width, mip.height, &mip.rgba)?;
    write_output(output, &bytes)
}

/// The `Format` (ByteProperty) and `TextureFileCacheName` (NameProperty) tags, read by the C++ importer's own
/// second walk of the tag stream (C++ `textureProperties`): each tag is skipped by its size, with the struct or enum
/// name and the bool byte read as the tag header holds them. A later tag of the same name replaces an earlier one.
fn texture_properties(
    package: &Package,
    r: &mut Reader<'_>,
    index: i32,
    property_offset: usize,
    object_end: usize,
) -> Result<(String, String), AssetError> {
    let object = package.object(index)?;
    r.set_pos(object.offset as usize + property_offset);
    r.set_limit(object_end);
    let mut format = String::new();
    let mut cache = String::new();
    loop {
        let property = read_name(r, &package.names)?;
        if property == "None" {
            break;
        }
        let ty = read_name(r, &package.names)?;
        let size = r.i32()?;
        check(size >= 0, AssetError::NegativePropertySize)?;
        r.i32()?;
        if ty == "StructProperty" || ty == "ByteProperty" {
            read_name(r, &package.names)?;
        }
        if ty == "BoolProperty" {
            r.skip(1)?;
        }
        let size = size as usize;
        r.require(size)?;
        let end = r.pos() + size;
        r.set_limit(end);
        if property == "Format" && ty == "ByteProperty" {
            format = read_name(r, &package.names)?;
        }
        if property == "TextureFileCacheName" && ty == "NameProperty" {
            cache = read_name(r, &package.names)?;
        }
        check(r.pos() <= end, AssetError::PropertyPastPayload)?;
        r.set_pos(end);
        r.set_limit(object_end);
    }
    Ok((format, cache))
}

/// The importer's size bound: 1 to 16384 pixels each way and at most 64 Mi pixels (C++ `textureDimensions`).
fn texture_dimensions(width: u32, height: u32) -> Result<(), AssetError> {
    check(
        width != 0
            && height != 0
            && width <= 16384
            && height <= 16384
            && u64::from(width) * u64::from(height) <= 64 * 1024 * 1024,
        AssetError::TextureDimensions,
    )
}

/// PF_A8R8G8B8: little-endian words store B, G, R, A; the PNG wants R, G, B, A (C++ `argb`).
pub fn argb(mut data: Vec<u8>, width: u32, height: u32) -> Result<Vec<u8>, AssetError> {
    texture_dimensions(width, height)?;
    check(
        data.len() == width as usize * height as usize * 4,
        AssetError::ArgbSize,
    )?;
    for pixel in data.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Ok(data)
}

/// PF_G8: each byte is R, G and B, alpha 255 (C++ `grayscale`).
pub fn grayscale(data: &[u8], width: u32, height: u32) -> Result<Vec<u8>, AssetError> {
    texture_dimensions(width, height)?;
    check(
        data.len() == width as usize * height as usize,
        AssetError::G8Size,
    )?;
    let mut pixels = Vec::with_capacity(data.len() * 4);
    for &value in data {
        pixels.extend_from_slice(&[value, value, value, 255]);
    }
    Ok(pixels)
}

/// PF_DXT1 and PF_DXT5 blocks to RGBA (C++ `dxt`): 4x4 blocks in rows, the partial blocks of an edge cut off. The
/// integer rounding of the colour expansion and the palette is the C++ importer's.
pub fn dxt(data: &[u8], width: u32, height: u32, dxt5: bool) -> Result<Vec<u8>, AssetError> {
    let block_bytes = if dxt5 { 16 } else { 8 };
    texture_dimensions(width, height)?;
    check(
        data.len() == width.div_ceil(4) as usize * height.div_ceil(4) as usize * block_bytes,
        AssetError::DxtSize,
    )?;
    let (w, h) = (width as usize, height as usize);
    let mut pixels = vec![0u8; w * h * 4];
    let mut r = Reader::new(data);
    for by in (0..h).step_by(4) {
        for bx in (0..w).step_by(4) {
            let mut alpha = [0u32; 8];
            let mut alpha_bits = 0u64;
            if dxt5 {
                alpha[0] = u32::from(take_byte(&mut r)?);
                alpha[1] = u32::from(take_byte(&mut r)?);
                for i in 0..6 {
                    alpha_bits |= u64::from(take_byte(&mut r)?) << (8 * i);
                }
                if alpha[0] > alpha[1] {
                    for i in 1..=6u32 {
                        alpha[i as usize + 1] = ((7 - i) * alpha[0] + i * alpha[1]) / 7;
                    }
                } else {
                    for i in 1..=4u32 {
                        alpha[i as usize + 1] = ((5 - i) * alpha[0] + i * alpha[1]) / 5;
                    }
                    alpha[6] = 0;
                    alpha[7] = 255;
                }
            }
            let color0 = read_u16(&mut r)?;
            let color1 = read_u16(&mut r)?;
            let mut colors = [[0u32; 4]; 4];
            for (i, color) in [color0, color1].into_iter().enumerate() {
                let c = u32::from(color);
                colors[i] = [
                    ((c >> 11) * 255 + 15) / 31,
                    (((c >> 5) & 63) * 255 + 31) / 63,
                    ((c & 31) * 255 + 15) / 31,
                    255,
                ];
            }
            let (c0, c1) = (colors[0], colors[1]);
            if color0 > color1 || dxt5 {
                colors[2] = std::array::from_fn(|k| (2 * c0[k] + c1[k]) / 3);
                colors[3] = std::array::from_fn(|k| (c0[k] + 2 * c1[k]) / 3);
            } else {
                colors[2] = std::array::from_fn(|k| (c0[k] + c1[k]) / 2);
                colors[3] = [0; 4];
            }
            let bits = r.u32()?;
            for i in 0..16usize {
                let mut color = colors[((bits >> (i * 2)) & 3) as usize];
                if dxt5 {
                    color[3] = alpha[((alpha_bits >> (i * 3)) & 7) as usize];
                }
                let (x, y) = (bx + i % 4, by + i / 4);
                if x < w && y < h {
                    let at = (y * w + x) * 4;
                    for k in 0..4 {
                        // Every palette entry is 0..=255 by construction.
                        pixels[at + k] = color[k] as u8;
                    }
                }
            }
        }
    }
    Ok(pixels)
}

/// Returns whether any visible pixel `(x < width && y < height)` in a raw BC1 (`PF_DXT1`) mip decodes to an alpha
/// below `255` (1-bit transparent black), matching [`dxt`] without allocating RGBA pixels.
pub fn bc1_has_alpha_below_255(
    data: &[u8],
    width: u32,
    height: u32,
) -> Result<bool, AssetError> {
    let expected = CompressedFormat::Bc1.expected_bytes(width, height)?;
    check(data.len() == expected, AssetError::DxtSize)?;
    let (w, h) = (width as usize, height as usize);
    let mut blocks = data.chunks_exact(8);
    for by in (0..h).step_by(4) {
        let full_y = by + 4 <= h;
        for bx in (0..w).step_by(4) {
            let Some(block) = blocks.next() else {
                return Err(AssetError::DxtSize);
            };
            let color0 = u16::from_le_bytes([block[0], block[1]]);
            let color1 = u16::from_le_bytes([block[2], block[3]]);
            // When color0 > color1, all four BC1 palette entries have alpha 255.
            if color0 > color1 {
                continue;
            }
            let bits = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
            if full_y && bx + 4 <= w {
                // Any 2-bit index equal to 0b11 maps to transparent black (alpha = 0).
                if ((bits & (bits >> 1)) & 0x5555_5555) != 0 {
                    return Ok(true);
                }
            } else {
                for i in 0..16usize {
                    if ((bits >> (i * 2)) & 3) == 3 {
                        let (x, y) = (bx + i % 4, by + i / 4);
                        if x < w && y < h {
                            return Ok(true);
                        }
                    }
                }
            }
        }
    }
    Ok(false)
}

/// Returns whether any visible pixel `(x < width && y < height)` in a raw BC3 (`PF_DXT5`) mip decodes to an alpha
/// below `255`, matching [`dxt`] without allocating RGBA pixels.
pub fn bc3_has_alpha_below_255(
    data: &[u8],
    width: u32,
    height: u32,
) -> Result<bool, AssetError> {
    let expected = CompressedFormat::Bc3.expected_bytes(width, height)?;
    check(data.len() == expected, AssetError::DxtSize)?;
    let (w, h) = (width as usize, height as usize);
    let mut blocks = data.chunks_exact(16);
    for by in (0..h).step_by(4) {
        let full_y = by + 4 <= h;
        for bx in (0..w).step_by(4) {
            let Some(block) = blocks.next() else {
                return Err(AssetError::DxtSize);
            };
            let a0 = u32::from(block[0]);
            let a1 = u32::from(block[1]);
            let mut alpha_bits = 0u64;
            for (i, &byte) in block[2..8].iter().enumerate() {
                alpha_bits |= u64::from(byte) << (8 * i);
            }
            if a0 > a1 {
                // All interpolated alphas (indices 1..=7) are strictly < a0 <= 255; only index 0 can be 255.
                if a0 < 255 {
                    return Ok(true);
                }
                if full_y && bx + 4 <= w {
                    if alpha_bits != 0 {
                        return Ok(true);
                    }
                } else {
                    for i in 0..16usize {
                        if ((alpha_bits >> (i * 3)) & 7) != 0 {
                            let (x, y) = (bx + i % 4, by + i / 4);
                            if x < w && y < h {
                                return Ok(true);
                            }
                        }
                    }
                }
            } else {
                if a0 == 255 && a1 == 255 && alpha_bits == 0 {
                    continue;
                }
                let mut alpha = [0u32; 8];
                alpha[0] = a0;
                alpha[1] = a1;
                for i in 1..=4u32 {
                    alpha[i as usize + 1] = ((5 - i) * a0 + i * a1) / 5;
                }
                alpha[6] = 0;
                alpha[7] = 255;
                let full = full_y && bx + 4 <= w;
                for i in 0..16usize {
                    if alpha[((alpha_bits >> (i * 3)) & 7) as usize] < 255 {
                        if full {
                            return Ok(true);
                        }
                        let (x, y) = (bx + i % 4, by + i / 4);
                        if x < w && y < h {
                            return Ok(true);
                        }
                    }
                }
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ow_package::schema::SchemaTyper;
    use ow_package::testkit::{PackageBuilder, words};

    /// A Texture2D-like export (invented values): a 4-byte prefix, a `Format` and a `TextureFileCacheName` tag,
    /// `None`, 16 bytes, then the mip records (`assets_test.py`'s `texture_mips`).
    fn texture_package(class: &str, format: &str, mips: &[(&[u8], u32, u32, u32)]) -> Package {
        texture_package_with(class, format, mips, 0)
    }

    /// [`texture_package`] with `trailer` invented bytes after the mip records.
    fn texture_package_with(
        class: &str,
        format: &str,
        mips: &[(&[u8], u32, u32, u32)],
        trailer: usize,
    ) -> Package {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let cls = b.add_import("Core", "Class", 0, class);
        let mut payload = words(&[0]);
        let detail = b.fname("EPixelFormat", 0);
        let value = b.fname(format, 0);
        payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
        let cache = b.fname("TestCache", 0);
        payload.extend(b.tag("TextureFileCacheName", "NameProperty", &cache));
        payload.extend(b.none());
        payload.extend(vec![0u8; 16]);
        payload.extend(words(&[mips.len() as u32]));
        for (block, flags, width, height) in mips {
            payload.extend(words(&[*flags, block.len() as u32, block.len() as u32, 0]));
            if flags & (BULK_STREAMED | BULK_UNUSED) == 0 {
                payload.extend_from_slice(block);
            }
            payload.extend(words(&[*width, *height]));
        }
        payload.extend(vec![0x5au8; trailer]);
        b.add_export(cls, "Probe", payload);
        Package::from_decoded(Default::default(), "probe".into(), b.build()).unwrap()
    }

    #[test]
    fn lighting_textures_read_as_textures_and_end_at_their_trailer() {
        let gray: &[u8] = &[7, 9, 11, 13];
        let lighting =
            |p: &Package| read_lighting_texture(p, 1, 4, &SchemaTyper::new_empty(), Path::new("."));
        let lm = texture_package_with(
            "LightMapTexture2D",
            "PF_G8",
            &[(gray, 0, 2, 2)],
            LIGHTMAP_TRAILER,
        );
        let asset = lighting(&lm).unwrap();
        assert_eq!((asset.mips.len(), asset.mips[0].width), (1, 2));
        // The C++-parity reader still refuses the class.
        assert_eq!(
            read(&lm).unwrap_err().to_string(),
            "export is not Texture2D or TerrainWeightMapTexture"
        );
        let sm = texture_package_with(
            "ShadowMapTexture2D",
            "PF_G8",
            &[(gray, 0, 2, 2)],
            TEXTURE_TRAILER,
        );
        assert!(lighting(&sm).is_ok());
        // A trailer of another size, or another class, is refused.
        for (class, trailer) in [
            ("LightMapTexture2D", TEXTURE_TRAILER),
            ("ShadowMapTexture2D", LIGHTMAP_TRAILER),
        ] {
            let p = texture_package_with(class, "PF_G8", &[(gray, 0, 2, 2)], trailer);
            assert_eq!(
                lighting(&p).unwrap_err().to_string(),
                "lighting texture payload does not end where its class's trailer does"
            );
        }
        let plain = texture_package_with("Texture2D", "PF_G8", &[(gray, 0, 2, 2)], TEXTURE_TRAILER);
        assert_eq!(
            lighting(&plain).unwrap_err().to_string(),
            "export is not LightMapTexture2D or ShadowMapTexture2D"
        );
    }

    fn read(package: &Package) -> Result<TextureAsset, AssetError> {
        read_texture(package, 1, 4, &SchemaTyper::new_empty(), Path::new("."))
    }

    #[test]
    fn dxt1_red_and_transparent_blocks() {
        let red = [0x00, 0xf8, 0, 0, 0, 0, 0, 0];
        assert_eq!(dxt(&red, 4, 4, false).unwrap(), [255, 0, 0, 255].repeat(16));
        // color0 <= color1 with index 3 everywhere: transparent black.
        let clear = [0, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff];
        assert_eq!(dxt(&clear, 4, 4, false).unwrap(), vec![0u8; 64]);
        // A 2x3 image cuts the block's edge off.
        assert_eq!(dxt(&red, 2, 3, false).unwrap(), [255, 0, 0, 255].repeat(6));
        assert_eq!(dxt(&red[..7], 4, 4, false), Err(AssetError::DxtSize));
    }

    #[test]
    fn dxt5_alpha_palette() {
        let mut block = vec![64, 0, 0, 0, 0, 0, 0, 0];
        block.extend_from_slice(&[0x00, 0xf8, 0, 0, 0, 0, 0, 0]);
        assert_eq!(dxt(&block, 4, 4, true).unwrap(), [255, 0, 0, 64].repeat(16));
        // Index 2 of an 8-entry ramp from 70 down to 0: (6*70 + 0) / 7 = 60.
        let mut ramp = vec![70, 0, 0b0000_0010, 0, 0, 0, 0, 0];
        ramp.extend_from_slice(&[0x00, 0xf8, 0, 0, 0, 0, 0, 0]);
        let pixels = dxt(&ramp, 4, 4, true).unwrap();
        assert_eq!(pixels[3], 60);
        assert_eq!(pixels[7], 70);
    }

    #[test]
    fn argb_and_g8_swizzle() {
        assert_eq!(argb(vec![3, 17, 241, 0], 1, 1).unwrap(), [241, 17, 3, 0]);
        assert_eq!(argb(vec![3, 17, 241], 1, 1), Err(AssetError::ArgbSize));
        assert_eq!(
            grayscale(&[0, 37], 2, 1).unwrap(),
            [0, 0, 0, 255, 37, 37, 37, 255]
        );
        assert_eq!(
            grayscale(&[0], 16385, 1),
            Err(AssetError::TextureDimensions)
        );
        assert_eq!(
            grayscale(&[0], 16384, 16384),
            Err(AssetError::TextureDimensions)
        );
    }

    #[test]
    fn textures_read_their_resident_mips() {
        let red: &[u8] = &[0x00, 0xf8, 0, 0, 0, 0, 0, 0];
        let green: &[u8] = &[0xe0, 0x07, 0, 0, 0, 0, 0, 0];
        let package = texture_package(
            "Texture2D",
            "PF_DXT1",
            &[(red, 0, 4, 4), (green, 0, 4, 4), (red, 32, 4, 4)],
        );
        let asset = read(&package).unwrap();
        assert_eq!(
            (asset.path.as_str(), asset.format, asset.cache_name.as_str()),
            ("Probe", PixelFormat::Dxt1, "TestCache")
        );
        assert_eq!((asset.serialized_mip_count, asset.mips.len()), (3, 2));
        assert_eq!(asset.mips[1].rgba, [0, 255, 0, 255].repeat(16));
        assert!(!asset.mips[0].streamed());
    }

    #[test]
    fn texture_refusals_carry_the_cxx_texts() {
        let gray: &[u8] = &[0, 37, 128, 255];
        let cases: Vec<(Package, AssetError)> = vec![
            (
                texture_package("TerrainWeightMapTexture", "PF_A8R8G8B8", &[(gray, 0, 1, 1)]),
                AssetError::TerrainFormat,
            ),
            (
                texture_package("Texture2D", "PF_Unknown", &[(gray, 0, 2, 2)]),
                AssetError::UnsupportedFormat,
            ),
            (
                texture_package("StaticMesh", "PF_G8", &[(gray, 0, 2, 2)]),
                AssetError::NotTexture,
            ),
            (
                texture_package("Texture2D", "PF_G8", &[(gray, 2, 2, 2)]),
                AssetError::BulkFlags,
            ),
            (
                texture_package("Texture2D", "PF_G8", &[(gray, 0, 0, 2)]),
                AssetError::MipDimensions,
            ),
            (
                texture_package("Texture2D", "PF_G8", &[(gray, 0, 3, 2)]),
                AssetError::G8Size,
            ),
            (
                texture_package("Texture2D", "PF_G8", &[]),
                AssetError::MipCount,
            ),
            (
                texture_package("Texture2D", "PF_G8", &[(gray, 32, 2, 2)]),
                AssetError::NoResidentMip,
            ),
        ];
        for (package, expected) in cases {
            assert_eq!(read(&package), Err(expected.clone()), "{expected}");
        }
        assert_eq!(
            AssetError::TerrainFormat.to_string(),
            "TerrainWeightMapTexture importer supports PF_G8 only"
        );
    }

    #[test]
    fn counts_stay_inside_the_reader() {
        let data = words(&[2, 0, 0]);
        assert_eq!(count(&mut Reader::new(&data), 4), Ok(2));
        assert_eq!(
            count(&mut Reader::new(&data), 5),
            Err(AssetError::ArrayPastPayload)
        );
        assert_eq!(
            count(&mut Reader::new(&data).with_limit(8), 4),
            Err(AssetError::ArrayPastPayload)
        );
        assert_eq!(
            count(&mut Reader::new(&words(&[u32::MAX])), 1),
            Err(AssetError::NegativeCount)
        );
        assert_eq!(
            count(&mut Reader::new(&data), 0),
            Err(AssetError::ZeroStride)
        );
    }

    fn read_for_gpu(package: &Package) -> Result<GpuTexture, AssetError> {
        read_texture_for_gpu(package, 1, 4, &SchemaTyper::new_empty(), Path::new("."))
    }

    #[test]
    fn read_texture_for_gpu_preserves_bc1_and_bc3_and_matches_cpu_decode() {
        let red_bc1: [u8; 8] = [0x00, 0xf8, 0, 0, 0, 0, 0, 0];
        let green_bc1: [u8; 8] = [0xe0, 0x07, 0, 0, 0, 0, 0, 0];
        let m8_bc1 = red_bc1.repeat(4);
        let bc1_pkg = texture_package(
            "Texture2D",
            "PF_DXT1",
            &[
                (&m8_bc1, 0, 8, 8),
                (&green_bc1, 0, 4, 4),
                (&red_bc1, 0, 2, 2),
                (&green_bc1, 0, 1, 1),
                (&red_bc1, BULK_UNUSED, 4, 4),
            ],
        );
        let gpu_bc1 = read_for_gpu(&bc1_pkg).unwrap();
        let cpu_bc1 = read(&bc1_pkg).unwrap();
        match &gpu_bc1 {
            GpuTexture::Compressed(c) => {
                assert_eq!(c.format, CompressedFormat::Bc1);
                assert_eq!(c.serialized_mip_count, 5);
                assert_eq!(c.mips.len(), 4);
                assert_eq!(
                    c.mips.iter().map(|m| (m.width, m.height, m.data.len())).collect::<Vec<_>>(),
                    vec![(8, 8, 32), (4, 4, 8), (2, 2, 8), (1, 1, 8)]
                );
                assert_eq!(c.mips[0].data, m8_bc1);
                assert_eq!(c.mips[1].data, green_bc1);
            }
            other => panic!("expected Compressed Bc1, got {other:?}"),
        }
        assert_eq!(gpu_bc1.to_rgba().unwrap(), cpu_bc1);

        let mut bc3_block = vec![200, 50, 0b010_000_00, 0, 0, 0, 0, 0];
        bc3_block.extend_from_slice(&red_bc1);
        let m8_bc3 = bc3_block.repeat(4);
        let bc3_pkg = texture_package(
            "Texture2D",
            "PF_DXT5",
            &[
                (&m8_bc3, 0, 8, 8),
                (&bc3_block, 0, 4, 4),
                (&bc3_block, 0, 2, 2),
                (&bc3_block, 0, 1, 1),
            ],
        );
        let gpu_bc3 = read_for_gpu(&bc3_pkg).unwrap();
        let cpu_bc3 = read(&bc3_pkg).unwrap();
        match &gpu_bc3 {
            GpuTexture::Compressed(c) => {
                assert_eq!(c.format, CompressedFormat::Bc3);
                assert_eq!(
                    c.mips.iter().map(|m| (m.width, m.height, m.data.len())).collect::<Vec<_>>(),
                    vec![(8, 8, 64), (4, 4, 16), (2, 2, 16), (1, 1, 16)]
                );
            }
            other => panic!("expected Compressed Bc3, got {other:?}"),
        }
        assert_eq!(gpu_bc3.to_rgba().unwrap(), cpu_bc3);

        // Uncompressed formats stay GpuTexture::Rgba and match read_texture.
        let argb_pkg = texture_package("Texture2D", "PF_A8R8G8B8", &[(&[1, 2, 3, 255], 0, 1, 1)]);
        assert_eq!(read_for_gpu(&argb_pkg).unwrap(), GpuTexture::Rgba(read(&argb_pkg).unwrap()));
        let g8_pkg = texture_package("Texture2D", "PF_G8", &[(&[7, 9, 11, 13], 0, 2, 2)]);
        assert_eq!(read_for_gpu(&g8_pkg).unwrap(), GpuTexture::Rgba(read(&g8_pkg).unwrap()));

        // Lighting textures preserve BC1/BC3 and still enforce class trailer checks.
        let lm_bc1 = texture_package_with(
            "LightMapTexture2D",
            "PF_DXT1",
            &[(&m8_bc1, 0, 8, 8), (&green_bc1, 0, 4, 4)],
            LIGHTMAP_TRAILER,
        );
        let gpu_lm = read_lighting_texture_for_gpu(
            &lm_bc1,
            1,
            4,
            &SchemaTyper::new_empty(),
            Path::new("."),
        )
        .unwrap();
        assert!(matches!(gpu_lm, GpuTexture::Compressed(_)));
        assert_eq!(
            gpu_lm.to_rgba().unwrap(),
            read_lighting_texture(&lm_bc1, 1, 4, &SchemaTyper::new_empty(), Path::new(".")).unwrap()
        );

        // Bad DXT byte size is still refused with AssetError::DxtSize.
        let bad_bc1 = texture_package("Texture2D", "PF_DXT1", &[(&red_bc1[..7], 0, 4, 4)]);
        assert_eq!(read_for_gpu(&bad_bc1), Err(AssetError::DxtSize));
    }

    #[test]
    fn bc1_alpha_check_matches_cpu_decode() {
        let cases: &[([u8; 8], u32, u32, bool)] = &[
            // color0 (0xf800) > color1 (0x0000): 4-colour opaque mode even with 0b11 everywhere.
            ([0x00, 0xf8, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff], 4, 4, false),
            // color0 <= color1 with only indices 0, 1, 2 (0b00, 0b01, 0b10 -> 0x99 = 10_01_10_01).
            ([0x00, 0x00, 0xff, 0xff, 0x99, 0x99, 0x99, 0x99], 4, 4, false),
            // color0 == color1 with a single 0b11 at pixel 15 (top two bits of byte 7).
            ([0x12, 0x34, 0x12, 0x34, 0x00, 0x00, 0x00, 0xc0], 4, 4, true),
            // color0 < color1 with 0b11 at pixel 0.
            ([0x00, 0x00, 0x01, 0x00, 0x03, 0x00, 0x00, 0x00], 4, 4, true),
            // Partial 2x3 block: pixel 3 = (x=3, y=0) is out of bounds -> opaque.
            ([0x00, 0x00, 0x01, 0x00, 0xc0, 0x00, 0x00, 0x00], 2, 3, false),
            // Partial 2x3 block: pixel 9 = (x=1, y=2) is in bounds -> transparent.
            ([0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x0c, 0x00], 2, 3, true),
        ];
        for &(block, w, h, expected) in cases {
            let cpu_has_alpha = dxt(&block, w, h, false)
                .unwrap()
                .chunks_exact(4)
                .any(|p| p[3] < 255);
            assert_eq!(cpu_has_alpha, expected, "CPU decode expectation for {block:?} {w}x{h}");
            assert_eq!(
                bc1_has_alpha_below_255(&block, w, h),
                Ok(expected),
                "bc1_has_alpha_below_255 for {block:?} {w}x{h}"
            );
        }
        assert_eq!(bc1_has_alpha_below_255(&[0u8; 7], 4, 4), Err(AssetError::DxtSize));
    }

    #[test]
    fn bc3_alpha_check_matches_cpu_decode() {
        let make = |a0: u8, a1: u8, alpha_bits: u64| -> [u8; 16] {
            let mut out = [0u8; 16];
            out[0] = a0;
            out[1] = a1;
            for i in 0..6 {
                out[2 + i] = ((alpha_bits >> (8 * i)) & 0xff) as u8;
            }
            out[8] = 0x00;
            out[9] = 0xf8;
            out
        };
        let all_index = |idx: u64| -> u64 {
            let mut bits = 0u64;
            for i in 0..16 {
                bits |= (idx & 7) << (i * 3);
            }
            bits
        };
        let cases: &[([u8; 16], u32, u32, bool)] = &[
            // a0 == 255, a1 == 255, all index 0 -> opaque.
            (make(255, 255, 0), 4, 4, false),
            // a0 == 255, a1 == 255, all index 7 -> opaque.
            (make(255, 255, all_index(7)), 4, 4, false),
            // a0 == 255, a1 == 255, pixel 15 uses index 6 (alpha = 0) -> transparent.
            (make(255, 255, 6u64 << (15 * 3)), 4, 4, true),
            // a0 == 255 > a1 == 200, all index 0 -> alpha 255 everywhere.
            (make(255, 200, 0), 4, 4, false),
            // a0 == 255 > a1 == 200, one pixel uses index 2 -> interpolated < 255.
            (make(255, 200, 2u64 << (5 * 3)), 4, 4, true),
            // a0 == 254 > a1 == 100 -> every alpha entry < 255.
            (make(254, 100, 0), 4, 4, true),
            // a0 == 0 <= a1 == 0, all index 7 -> alpha[7] = 255 everywhere!
            (make(0, 0, all_index(7)), 4, 4, false),
            // a0 == 0 <= a1 == 255, indices alternate 1 (255) and 7 (255) -> opaque.
            (make(0, 255, all_index(1)), 4, 4, false),
            // a0 == 0 <= a1 == 255, one pixel uses index 2 (51) -> transparent.
            (make(0, 255, (all_index(1) & !(7u64 << 9)) | (2u64 << 9)), 4, 4, true),
            // Partial 3x2 block: transparent pixel at index 3 = (x=3, y=0) out of bounds -> opaque.
            (make(255, 200, 1u64 << (3 * 3)), 3, 2, false),
            // Partial 3x2 block: transparent pixel at index 6 = (x=2, y=1) in bounds -> transparent.
            (make(255, 200, 1u64 << (6 * 3)), 3, 2, true),
        ];
        for &(block, w, h, expected) in cases {
            let cpu_has_alpha = dxt(&block, w, h, true)
                .unwrap()
                .chunks_exact(4)
                .any(|p| p[3] < 255);
            assert_eq!(cpu_has_alpha, expected, "CPU decode expectation for {w}x{h}");
            assert_eq!(
                bc3_has_alpha_below_255(&block, w, h),
                Ok(expected),
                "bc3_has_alpha_below_255 for {w}x{h}"
            );
        }
        assert_eq!(bc3_has_alpha_below_255(&[0u8; 15], 4, 4), Err(AssetError::DxtSize));
    }
}
