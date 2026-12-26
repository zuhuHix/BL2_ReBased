//! Wave 31 (`w31-ow-assets-tex`): synthetic verification for `ow_assets::texture` covering:
//! - Infallible bounded `TextureAsset::blank_rgba` and fallible `TextureAsset::from_rgba`
//! - Cooked UE3 `256x16` `ColorGrading_LookupTable` (`PF_A8R8G8B8`) strip extraction
//! - `read_texture_2d_flags` `SRGB` defaulting across `CompressionSettings`, `LODGroup`,
//!   `MipGenSettings`, qualified enum names, explicit overrides, and last-write-wins duplicates
//! - DXT/BC truncation, over-length buffers, dimension bounds, non-multiple-of-4 edge blocks,
//!   and CPU vs GPU-native decode parity
//! - Parallel decode batch ordering with mixed valid and invalid exports
//!
//! Note: `crates/ow-assets/src/material{,.rs}` does not exist in this repository; material
//! expression graph evaluation and its cycle/depth guards live in `crates/ow-host/src/material.rs`
//! (outside this lane's exclusive owned files).
//!
//! AI-assisted (Antigravity / swarm worker w31-ow-assets-tex).

use std::path::Path;

use ow_assets::texture::{
    AssetError, BULK_UNUSED, CompressedFormat, GpuTexture, PixelFormat, TextureAddressMode,
    TextureAsset, argb, bc1_has_alpha_below_255, bc3_has_alpha_below_255,
    decode_textures_for_gpu_parallel, decode_textures_parallel, dxt, grayscale, read_texture,
    read_texture_2d_flags, read_texture_for_gpu,
};
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

const LUT_WIDTH: u32 = 256;
const LUT_HEIGHT: u32 = 16;

fn build_pkg_with_tags(
    class: &str,
    format: &str,
    cache_name: Option<&str>,
    extra_enums: &[(&str, &str, &str)],
    srgb: Option<bool>,
    never_stream: Option<bool>,
    mips: &[(&[u8], u32, u32, u32, u32, u32)],
) -> Package {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls = b.add_import("Core", "Class", 0, class);
    let mut payload = words(&[0]);

    let fmt_enum = b.fname("EPixelFormat", 0);
    let fmt_val = b.fname(format, 0);
    payload.extend(b.tag_detail("Format", "ByteProperty", &fmt_enum, &fmt_val));

    if let Some(cache) = cache_name {
        let val = b.fname(cache, 0);
        payload.extend(b.tag("TextureFileCacheName", "NameProperty", &val));
    }
    if let Some(v) = srgb {
        payload.extend(b.bool_tag("SRGB", v));
    }
    if let Some(v) = never_stream {
        payload.extend(b.bool_tag("NeverStream", v));
    }
    for &(prop_name, enum_type, enum_val) in extra_enums {
        let detail = b.fname(enum_type, 0);
        let value = b.fname(enum_val, 0);
        payload.extend(b.tag_detail(prop_name, "ByteProperty", &detail, &value));
    }

    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    payload.extend(words(&[mips.len() as u32]));
    for &(bytes, flags, decoded_bytes, stored_bytes, width, height) in mips {
        payload.extend(words(&[flags, decoded_bytes, stored_bytes, 0]));
        if flags & BULK_UNUSED == 0 {
            payload.extend_from_slice(bytes);
        }
        payload.extend(words(&[width, height]));
    }
    b.add_export(cls, "Wave31Tex", payload);
    Package::from_decoded(Default::default(), "wave31_probe".into(), b.build())
        .expect("synthetic package builds")
}

fn identity_lut_bgra_256x16() -> Vec<u8> {
    let mut bgra = Vec::with_capacity((LUT_WIDTH * LUT_HEIGHT * 4) as usize);
    for g in 0..LUT_HEIGHT {
        let g8 = ((g * 255 + 7) / 15) as u8;
        for b in 0..16u32 {
            let b8 = ((b * 255 + 7) / 15) as u8;
            for r in 0..16u32 {
                let r8 = ((r * 255 + 7) / 15) as u8;
                bgra.extend_from_slice(&[b8, g8, r8, 255]);
            }
        }
    }
    bgra
}

#[test]
fn blank_rgba_is_infallible_and_bounded_with_1x1_fallback() {
    for &(w, h) in &[(1u32, 1u32), (4, 4), (LUT_WIDTH, LUT_HEIGHT), (64, 32)] {
        let tex = TextureAsset::blank_rgba(w, h);
        let expected_len = (w as usize) * (h as usize) * 4;
        assert_eq!(tex.format, PixelFormat::A8R8G8B8);
        assert_eq!(tex.path, "");
        assert_eq!(tex.cache_name, "");
        assert_eq!(tex.serialized_mip_count, 1);
        assert_eq!(tex.mips.len(), 1);
        let mip = &tex.mips[0];
        assert_eq!((mip.index, mip.flags, mip.offset), (0, 0, 0));
        assert!(!mip.streamed());
        assert_eq!((mip.width, mip.height), (w, h));
        assert_eq!(mip.decoded_bytes, expected_len as u32);
        assert_eq!(mip.stored_bytes, expected_len as u32);
        assert_eq!(mip.rgba.len(), expected_len);
        assert!(mip.rgba.iter().all(|&c| c == 0));
    }

    // Zero or oversized dimensions must fall back cleanly to 1x1 transparent black.
    let invalid_dims: &[(u32, u32)] = &[
        (0, 0),
        (0, 16),
        (16, 0),
        (16385, 1),
        (1, 16385),
        (16384, 16384),
        (u32::MAX, 1),
        (1, u32::MAX),
        (u32::MAX, u32::MAX),
    ];
    for &(w, h) in invalid_dims {
        let tex = TextureAsset::blank_rgba(w, h);
        assert_eq!(tex.format, PixelFormat::A8R8G8B8, "fallback format for {w}x{h}");
        assert_eq!(tex.serialized_mip_count, 1);
        assert_eq!(tex.mips.len(), 1);
        let mip = &tex.mips[0];
        assert_eq!((mip.width, mip.height), (1, 1), "fallback dims for {w}x{h}");
        assert_eq!((mip.decoded_bytes, mip.stored_bytes), (4, 4));
        assert_eq!(mip.rgba, vec![0, 0, 0, 0]);
    }
}

#[test]
fn from_rgba_validates_dimensions_and_byte_length() {
    let px = vec![10u8, 20, 30, 255, 200, 100, 50, 128];
    let tex = TextureAsset::from_rgba(2, 1, px.clone()).expect("valid 2x1 rgba");
    assert_eq!(tex.format, PixelFormat::A8R8G8B8);
    assert_eq!(tex.serialized_mip_count, 1);
    assert_eq!(tex.mips.len(), 1);
    assert_eq!((tex.mips[0].width, tex.mips[0].height), (2, 1));
    assert_eq!((tex.mips[0].decoded_bytes, tex.mips[0].stored_bytes), (8, 8));
    assert_eq!(tex.mips[0].rgba, px);

    let lut_rgba = vec![0x7fu8; (LUT_WIDTH * LUT_HEIGHT * 4) as usize];
    let lut = TextureAsset::from_rgba(LUT_WIDTH, LUT_HEIGHT, lut_rgba.clone())
        .expect("valid 256x16 rgba");
    assert_eq!(lut.mips[0].rgba, lut_rgba);

    // Mismatched byte length fails with ArgbSize.
    assert_eq!(
        TextureAsset::from_rgba(2, 2, vec![0u8; 15]),
        Err(AssetError::ArgbSize)
    );
    assert_eq!(
        TextureAsset::from_rgba(2, 2, vec![0u8; 17]),
        Err(AssetError::ArgbSize)
    );

    // Invalid dimensions fail with TextureDimensions.
    for &(w, h) in &[(0u32, 4u32), (4, 0), (16385, 1), (1, 16385), (16384, 16384)] {
        assert_eq!(
            TextureAsset::from_rgba(w, h, Vec::new()),
            Err(AssetError::TextureDimensions),
            "expected TextureDimensions for {w}x{h}"
        );
    }
}

#[test]
fn cooked_color_grading_lut_256x16_strip_and_flags_decode_cleanly() {
    let bgra = identity_lut_bgra_256x16();
    let expected_len = (LUT_WIDTH * LUT_HEIGHT * 4) as usize;
    assert_eq!(bgra.len(), expected_len);

    // Variant 1: explicit SRGB = false, Clamp/Clamp, TMGS_NoMipmaps, NeverStream = true, no TFC cache.
    let explicit_lut_pkg = build_pkg_with_tags(
        "Texture2D",
        "PF_A8R8G8B8",
        None,
        &[
            ("LODGroup", "TextureGroup", "TEXTUREGROUP_ColorLookupTable"),
            ("CompressionSettings", "TextureCompressionSettings", "TC_ColorLookupTable"),
            ("MipGenSettings", "TextureMipGenSettings", "TMGS_NoMipmaps"),
            ("AddressX", "TextureAddress", "TA_Clamp"),
            ("AddressY", "TextureAddress", "TA_Clamp"),
        ],
        Some(false),
        Some(true),
        &[(&bgra, 0, expected_len as u32, expected_len as u32, LUT_WIDTH, LUT_HEIGHT)],
    );

    let flags = read_texture_2d_flags(&explicit_lut_pkg, 1, 4, &NoArrayTypes)
        .expect("explicit LUT flags");
    assert!(!flags.srgb);
    assert_eq!(flags.address_x, TextureAddressMode::Clamp);
    assert_eq!(flags.address_y, TextureAddressMode::Clamp);

    let tex = read_texture(&explicit_lut_pkg, 1, 4, &NoArrayTypes, Path::new("."))
        .expect("read 256x16 LUT strip");
    assert_eq!(tex.format, PixelFormat::A8R8G8B8);
    assert_eq!(tex.cache_name, "");
    assert_eq!(tex.mips.len(), 1);
    assert_eq!((tex.mips[0].width, tex.mips[0].height), (LUT_WIDTH, LUT_HEIGHT));
    assert_eq!(tex.mips[0].rgba.len(), expected_len);

    // Verify BGRA -> RGBA swizzle across all 16x16x16 entries.
    for g in 0..LUT_HEIGHT {
        let g8 = ((g * 255 + 7) / 15) as u8;
        for b in 0..16u32 {
            let b8 = ((b * 255 + 7) / 15) as u8;
            for r in 0..16u32 {
                let r8 = ((r * 255 + 7) / 15) as u8;
                let off = (((g * LUT_WIDTH) + (b * 16 + r)) * 4) as usize;
                assert_eq!(
                    &tex.mips[0].rgba[off..off + 4],
                    &[r8, g8, b8, 255],
                    "LUT texel mismatch at (r={r}, g={g}, b={b})"
                );
            }
        }
    }

    // GPU-native reader preserves exact RGBA payload for PF_A8R8G8B8.
    let gpu = read_texture_for_gpu(&explicit_lut_pkg, 1, 4, &NoArrayTypes, Path::new("."))
        .expect("read_texture_for_gpu on LUT");
    assert_eq!(gpu, GpuTexture::Rgba(tex));

    // Variant 2: omitted SRGB with TC_ColorLookupTable still defaults to linear.
    let omitted_comp_pkg = build_pkg_with_tags(
        "Texture2D",
        "PF_A8R8G8B8",
        None,
        &[("CompressionSettings", "TextureCompressionSettings", "TC_ColorLookupTable")],
        None,
        None,
        &[(&bgra, 0, expected_len as u32, expected_len as u32, LUT_WIDTH, LUT_HEIGHT)],
    );
    assert!(
        !read_texture_2d_flags(&omitted_comp_pkg, 1, 4, &NoArrayTypes)
            .expect("TC_ColorLookupTable flags")
            .srgb
    );

    // Variant 3: omitted SRGB with only LODGroup = TEXTUREGROUP_ColorLookupTable (and default
    // compression) inherits UE3 UTexture CDO SRGB = true. Cooked Sky_TransitionBL2Default_Dif
    // uses this LODGroup solely to disable mip-streaming/blurring while omitting SRGB; post-process
    // LUTs upload linear via Rgba8Unorm in postprocess.rs (and TC_ColorLookupTable stays linear).
    let omitted_lod_pkg = build_pkg_with_tags(
        "Texture2D",
        "PF_A8R8G8B8",
        None,
        &[("LODGroup", "TextureGroup", "TEXTUREGROUP_ColorLookupTable")],
        None,
        None,
        &[(&bgra, 0, expected_len as u32, expected_len as u32, LUT_WIDTH, LUT_HEIGHT)],
    );
    assert!(
        read_texture_2d_flags(&omitted_lod_pkg, 1, 4, &NoArrayTypes)
            .expect("TEXTUREGROUP_ColorLookupTable flags")
            .srgb
    );

    // Truncated LUT strip fails with ArgbSize (not silent short read or panic).
    let truncated = &bgra[..expected_len - 1];
    let trunc_pkg = build_pkg_with_tags(
        "Texture2D",
        "PF_A8R8G8B8",
        None,
        &[],
        Some(false),
        None,
        &[(
            truncated,
            0,
            truncated.len() as u32,
            truncated.len() as u32,
            LUT_WIDTH,
            LUT_HEIGHT,
        )],
    );
    assert_eq!(
        read_texture(&trunc_pkg, 1, 4, &NoArrayTypes, Path::new(".")),
        Err(AssetError::ArgbSize)
    );
}

#[test]
fn srgb_defaults_cover_compression_lod_group_overrides_and_duplicates() {
    let px = [1u8, 2, 3, 255];

    // Default UE3 UTexture CDO: SRGB = true, Wrap/Wrap.
    let default_pkg = build_pkg_with_tags(
        "Texture2D",
        "PF_A8R8G8B8",
        None,
        &[
            ("CompressionSettings", "TextureCompressionSettings", "TC_Default"),
            ("LODGroup", "TextureGroup", "TEXTUREGROUP_World"),
            ("MipGenSettings", "TextureMipGenSettings", "TMGS_FromTextureGroup"),
        ],
        None,
        None,
        &[(&px, 0, 4, 4, 1, 1)],
    );
    let def = read_texture_2d_flags(&default_pkg, 1, 4, &NoArrayTypes).expect("default flags");
    assert!(def.srgb);
    assert_eq!(def.address_x, TextureAddressMode::Wrap);
    assert_eq!(def.address_y, TextureAddressMode::Wrap);

    // All linear CompressionSettings default SRGB = false (including qualified enum names).
    for comp in [
        "TC_Normalmap",
        "TC_NormalmapAlpha",
        "TC_NormalmapUncompressed",
        "TC_NormalmapBC5",
        "TC_Grayscale",
        "TC_Displacementmap",
        "TC_HighDynamicRange",
        "TC_VectorDisplacementmap",
        "TC_ColorLookupTable",
        "TC_Masks",
        "TextureCompressionSettings.TC_ColorLookupTable",
        "TextureCompressionSettings.TC_Masks",
    ] {
        let pkg = build_pkg_with_tags(
            "Texture2D",
            "PF_A8R8G8B8",
            None,
            &[("CompressionSettings", "TextureCompressionSettings", comp)],
            None,
            None,
            &[(&px, 0, 4, 4, 1, 1)],
        );
        let f = read_texture_2d_flags(&pkg, 1, 4, &NoArrayTypes).expect("comp flags");
        assert!(!f.srgb, "{comp} must default to linear");
    }

    // Linear LODGroups default SRGB = false even without CompressionSettings.
    for group in [
        "TEXTUREGROUP_WorldNormalMap",
        "TEXTUREGROUP_CharacterNormalMap",
        "TEXTUREGROUP_WeaponNormalMap",
        "TEXTUREGROUP_VehicleNormalMap",
        "TEXTUREGROUP_Terrain_Weightmap",
        "TEXTUREGROUP_Shadowmap",
        "TEXTUREGROUP_Lightmap",
    ] {
        let pkg = build_pkg_with_tags(
            "Texture2D",
            "PF_A8R8G8B8",
            None,
            &[("LODGroup", "TextureGroup", group)],
            None,
            None,
            &[(&px, 0, 4, 4, 1, 1)],
        );
        let f = read_texture_2d_flags(&pkg, 1, 4, &NoArrayTypes).expect("lod group flags");
        assert!(!f.srgb, "{group} must default to linear");
    }

    // Color LODGroups stay sRGB = true when SRGB is omitted. TEXTUREGROUP_ColorLookupTable is
    // included here because cooked Sky_TransitionBL2Default_Dif sets it to disable mip-streaming
    // while omitting SRGB (inheriting UTexture CDO SRGB = true).
    for group in [
        "TEXTUREGROUP_World",
        "TEXTUREGROUP_UI",
        "TEXTUREGROUP_Effects",
        "TEXTUREGROUP_ColorLookupTable",
        "TextureGroup.TEXTUREGROUP_ColorLookupTable",
    ] {
        let pkg = build_pkg_with_tags(
            "Texture2D",
            "PF_A8R8G8B8",
            None,
            &[("LODGroup", "TextureGroup", group)],
            None,
            None,
            &[(&px, 0, 4, 4, 1, 1)],
        );
        let f = read_texture_2d_flags(&pkg, 1, 4, &NoArrayTypes).expect("color lod group flags");
        assert!(f.srgb, "{group} must stay sRGB");
    }

    // Explicit SRGB = true overrides both linear CompressionSettings and linear LODGroup.
    let override_true = build_pkg_with_tags(
        "Texture2D",
        "PF_A8R8G8B8",
        None,
        &[
            ("CompressionSettings", "TextureCompressionSettings", "TC_ColorLookupTable"),
            ("LODGroup", "TextureGroup", "TEXTUREGROUP_ColorLookupTable"),
        ],
        Some(true),
        None,
        &[(&px, 0, 4, 4, 1, 1)],
    );
    assert!(
        read_texture_2d_flags(&override_true, 1, 4, &NoArrayTypes)
            .expect("explicit true override")
            .srgb
    );

    // Explicit SRGB = false overrides default TC_Default / TEXTUREGROUP_World.
    let override_false = build_pkg_with_tags(
        "Texture2D",
        "PF_A8R8G8B8",
        None,
        &[
            ("CompressionSettings", "TextureCompressionSettings", "TC_Default"),
            ("LODGroup", "TextureGroup", "TEXTUREGROUP_World"),
        ],
        Some(false),
        None,
        &[(&px, 0, 4, 4, 1, 1)],
    );
    assert!(
        !read_texture_2d_flags(&override_false, 1, 4, &NoArrayTypes)
            .expect("explicit false override")
            .srgb
    );

    // Duplicate tags use last-write-wins semantics.
    let dup_pkg = build_pkg_with_tags(
        "Texture2D",
        "PF_A8R8G8B8",
        None,
        &[
            ("CompressionSettings", "TextureCompressionSettings", "TC_Normalmap"),
            ("CompressionSettings", "TextureCompressionSettings", "TC_Default"),
            ("LODGroup", "TextureGroup", "TEXTUREGROUP_ColorLookupTable"),
            ("LODGroup", "TextureGroup", "TEXTUREGROUP_World"),
        ],
        None,
        None,
        &[(&px, 0, 4, 4, 1, 1)],
    );
    assert!(
        read_texture_2d_flags(&dup_pkg, 1, 4, &NoArrayTypes)
            .expect("duplicate tags")
            .srgb
    );
}

#[test]
fn dxt_and_bc_truncation_bounds_and_edge_dimensions() {
    // Valid dimension boundaries and expected BC block counts.
    assert_eq!(CompressedFormat::Bc1.expected_bytes(1, 1), Ok(8));
    assert_eq!(CompressedFormat::Bc3.expected_bytes(1, 1), Ok(16));
    assert_eq!(CompressedFormat::Bc1.expected_bytes(5, 5), Ok(32));
    assert_eq!(CompressedFormat::Bc3.expected_bytes(5, 5), Ok(64));
    assert_eq!(CompressedFormat::Bc1.expected_bytes(16384, 1), Ok(4096 * 8));
    assert_eq!(CompressedFormat::Bc3.expected_bytes(1, 16384), Ok(4096 * 16));
    assert_eq!(
        CompressedFormat::Bc1.expected_bytes(8192, 8192),
        Ok(2048 * 2048 * 8)
    );

    // Out-of-bounds dimensions rejected cleanly with zero arithmetic overflow.
    for &(w, h) in &[(0u32, 4u32), (4, 0), (16385, 1), (1, 16385), (16384, 16384), (u32::MAX, 1)] {
        assert_eq!(
            CompressedFormat::Bc1.expected_bytes(w, h),
            Err(AssetError::TextureDimensions)
        );
        assert_eq!(
            CompressedFormat::Bc3.expected_bytes(w, h),
            Err(AssetError::TextureDimensions)
        );
        assert_eq!(dxt(&[], w, h, false), Err(AssetError::TextureDimensions));
        assert_eq!(dxt(&[], w, h, true), Err(AssetError::TextureDimensions));
        assert_eq!(
            bc1_has_alpha_below_255(&[], w, h),
            Err(AssetError::TextureDimensions)
        );
        assert_eq!(
            bc3_has_alpha_below_255(&[], w, h),
            Err(AssetError::TextureDimensions)
        );
        assert_eq!(argb(Vec::new(), w, h), Err(AssetError::TextureDimensions));
        assert_eq!(grayscale(&[], w, h), Err(AssetError::TextureDimensions));
    }

    // Truncated and over-length buffers rejected with DxtSize.
    for len in [0usize, 1, 7, 9, 16] {
        let buf = vec![0u8; len];
        assert_eq!(dxt(&buf, 4, 4, false), Err(AssetError::DxtSize));
        assert_eq!(
            CompressedFormat::Bc1.decode_rgba(&buf, 4, 4),
            Err(AssetError::DxtSize)
        );
        assert_eq!(
            bc1_has_alpha_below_255(&buf, 4, 4),
            Err(AssetError::DxtSize)
        );
    }
    for len in [0usize, 1, 15, 17, 32] {
        let buf = vec![0u8; len];
        assert_eq!(dxt(&buf, 4, 4, true), Err(AssetError::DxtSize));
        assert_eq!(
            CompressedFormat::Bc3.decode_rgba(&buf, 4, 4),
            Err(AssetError::DxtSize)
        );
        assert_eq!(
            bc3_has_alpha_below_255(&buf, 4, 4),
            Err(AssetError::DxtSize)
        );
    }

    // Truncated 5x5 (requires 2x2 = 4 blocks: 32 bytes BC1 / 64 bytes BC3).
    assert_eq!(dxt(&vec![0u8; 31], 5, 5, false), Err(AssetError::DxtSize));
    assert_eq!(dxt(&vec![0u8; 63], 5, 5, true), Err(AssetError::DxtSize));

    // Non-multiple-of-4 valid edge blocks decode to exact w*h*4 bytes matching GPU round-trip.
    let bc1_edge = vec![0x00, 0xf8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00].repeat(4);
    let bc3_edge = vec![
        255u8, 255, 0, 0, 0, 0, 0, 0, 0x00, 0xf8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ]
    .repeat(4);
    let pkg_bc1 = build_pkg_with_tags(
        "Texture2D",
        "PF_DXT1",
        None,
        &[],
        Some(true),
        None,
        &[(&bc1_edge, 0, 32, 32, 5, 7)],
    );
    let pkg_bc3 = build_pkg_with_tags(
        "Texture2D",
        "PF_DXT5",
        None,
        &[],
        Some(true),
        None,
        &[(&bc3_edge, 0, 64, 64, 7, 5)],
    );
    assert_eq!(
        read_texture_for_gpu(&pkg_bc1, 1, 4, &NoArrayTypes, Path::new("."))
            .expect("gpu bc1")
            .to_rgba()
            .expect("bc1 to_rgba"),
        read_texture(&pkg_bc1, 1, 4, &NoArrayTypes, Path::new(".")).expect("cpu bc1")
    );
    assert_eq!(
        read_texture_for_gpu(&pkg_bc3, 1, 4, &NoArrayTypes, Path::new("."))
            .expect("gpu bc3")
            .to_rgba()
            .expect("bc3 to_rgba"),
        read_texture(&pkg_bc3, 1, 4, &NoArrayTypes, Path::new(".")).expect("cpu bc3")
    );
}

#[test]
fn malformed_mip_records_and_parallel_batch_errors_stay_bounded() {
    let lut_bgra = identity_lut_bgra_256x16();
    let pkg_lut = build_pkg_with_tags(
        "Texture2D",
        "PF_A8R8G8B8",
        None,
        &[("CompressionSettings", "TextureCompressionSettings", "TC_ColorLookupTable")],
        None,
        None,
        &[(
            &lut_bgra,
            0,
            lut_bgra.len() as u32,
            lut_bgra.len() as u32,
            LUT_WIDTH,
            LUT_HEIGHT,
        )],
    );

    // decoded_bytes mismatch against stored bytes.
    let pkg_bad_decoded = build_pkg_with_tags(
        "Texture2D",
        "PF_G8",
        None,
        &[],
        None,
        None,
        &[(&[1, 2, 3, 4], 0, 8, 4, 2, 2)],
    );
    assert_eq!(
        read_texture(&pkg_bad_decoded, 1, 4, &NoArrayTypes, Path::new(".")),
        Err(AssetError::DecodedSize)
    );

    // 65 mip records exceeds importer limit of 64.
    let mips_65: Vec<(&[u8], u32, u32, u32, u32, u32)> = (0..65)
        .map(|_| (&[0u8][..], BULK_UNUSED, 0, 0, 1, 1))
        .collect();
    let pkg_65 = build_pkg_with_tags("Texture2D", "PF_G8", None, &[], None, None, &mips_65);
    assert_eq!(
        read_texture(&pkg_65, 1, 4, &NoArrayTypes, Path::new(".")),
        Err(AssetError::MipCount)
    );

    // Mixed valid + invalid parallel decode preserves exact order and errors.
    let pkg_bad_flags = build_pkg_with_tags(
        "Texture2D",
        "PF_G8",
        None,
        &[],
        None,
        None,
        &[(&[1, 2, 3, 4], 2, 4, 4, 2, 2)],
    );
    let jobs: Vec<(&Package, i32)> = vec![
        (&pkg_lut, 1),
        (&pkg_bad_decoded, 1),
        (&pkg_65, 1),
        (&pkg_bad_flags, 1),
    ];
    let par_rgba = decode_textures_parallel(&jobs, 4, &NoArrayTypes, Path::new("."));
    assert_eq!(par_rgba.len(), 4);
    assert!(par_rgba[0].is_ok());
    assert_eq!(par_rgba[1], Err(AssetError::DecodedSize));
    assert_eq!(par_rgba[2], Err(AssetError::MipCount));
    assert_eq!(par_rgba[3], Err(AssetError::BulkFlags));

    let par_gpu = decode_textures_for_gpu_parallel(&jobs, 4, &NoArrayTypes, Path::new("."));
    assert_eq!(par_gpu.len(), 4);
    assert!(matches!(&par_gpu[0], Ok(GpuTexture::Rgba(t)) if t.mips[0].width == LUT_WIDTH));
    assert_eq!(par_gpu[1], Err(AssetError::DecodedSize));
    assert_eq!(par_gpu[2], Err(AssetError::MipCount));
    assert_eq!(par_gpu[3], Err(AssetError::BulkFlags));
}
