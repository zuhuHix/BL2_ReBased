//! Wave 20B #1: zero-panic defensive hardening tests for `ow_assets::{texture, tfc}`
//! plus a 5-map real-install texture streaming & decode integrity audit (`Menumap`,
//! `Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`).
//!
//! AI-assisted (Antigravity / Gemini Helium).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ow_assets::tfc::{TfcStore, clear_tfc_cache};
use ow_assets::texture::{
    AssetError, BULK_COMPRESSED, BULK_STREAMED, BULK_UNUSED, CompressedFormat, GpuTexture,
    LIGHTMAP_TRAILER, PixelFormat, TEXTURE_TRAILER, argb, bc1_has_alpha_below_255,
    bc3_has_alpha_below_255, decode_textures_for_gpu_parallel, decode_textures_parallel, dxt,
    grayscale, read_lighting_texture, read_lighting_texture_for_gpu, read_texture,
    read_texture_2d_flags, read_texture_cube_face_refs, read_texture_for_gpu,
};
use ow_core::install;
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

const AUDIT_MAPS: [&str; 5] = [
    "Menumap",
    "Glacial_P",
    "SouthernShelf_P",
    "Ice_P",
    "Sanctuary_P",
];

struct XorShift64(u64);

impl XorShift64 {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn next_u8(&mut self) -> u8 {
        (self.next_u64() & 0xff) as u8
    }
}

fn single_export_pkg(class: &str, payload: Vec<u8>) -> Package {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls = b.add_import("Core", "Class", 0, class);
    b.add_export(cls, "ProbeTex", payload);
    Package::from_decoded(Default::default(), "probe_tex".into(), b.build())
        .expect("synthetic package builds")
}

fn build_texture_payload(
    format: &str,
    cache_name: &str,
    mips: &[(&[u8], u32, u32, u32, u32, u32)],
    trailer: usize,
) -> Vec<u8> {
    // mip tuple: (inline_bytes, flags, decoded_bytes, stored_bytes, width, height)
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let _cls = b.add_import("Core", "Class", 0, "Texture2D");
    let mut payload = words(&[0]);
    let detail = b.fname("EPixelFormat", 0);
    let value = b.fname(format, 0);
    payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
    let cache = b.fname(cache_name, 0);
    payload.extend(b.tag("TextureFileCacheName", "NameProperty", &cache));
    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    payload.extend(words(&[mips.len() as u32]));
    for (bytes, flags, decoded_bytes, stored_bytes, width, height) in mips {
        payload.extend(words(&[*flags, *decoded_bytes, *stored_bytes, 0]));
        if flags & (BULK_STREAMED | BULK_UNUSED) == 0 {
            payload.extend_from_slice(bytes);
        }
        payload.extend(words(&[*width, *height]));
    }
    payload.extend(vec![0x3cu8; trailer]);
    payload
}

fn texture_pkg_custom(
    class: &str,
    format: &str,
    cache_name: &str,
    mips: &[(&[u8], u32, u32, u32, u32, u32, u32)],
    trailer: usize,
) -> Package {
    // mip tuple: (inline_bytes, flags, decoded_bytes, stored_bytes, offset, width, height)
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls = b.add_import("Core", "Class", 0, class);
    let mut payload = words(&[0]);
    let detail = b.fname("EPixelFormat", 0);
    let value = b.fname(format, 0);
    payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
    let cache = b.fname(cache_name, 0);
    payload.extend(b.tag("TextureFileCacheName", "NameProperty", &cache));
    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    payload.extend(words(&[mips.len() as u32]));
    for (bytes, flags, decoded_bytes, stored_bytes, offset, width, height) in mips {
        payload.extend(words(&[*flags, *decoded_bytes, *stored_bytes, *offset]));
        if flags & (BULK_STREAMED | BULK_UNUSED) == 0 {
            payload.extend_from_slice(bytes);
        }
        payload.extend(words(&[*width, *height]));
    }
    payload.extend(vec![0x5au8; trailer]);
    b.add_export(cls, "ProbeTex", payload);
    Package::from_decoded(Default::default(), "probe_tex".into(), b.build())
        .expect("synthetic texture package builds")
}

fn resolve_bl2_cooked_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    for var in ["OPENWILLOW_BL2", "OW_BL2_ROOT"] {
        if let Some(val) = std::env::var_os(var) {
            candidates.push(PathBuf::from(val));
        }
    }
    candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
    ));
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        candidates.push(home.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        candidates.push(home.join(".steam/steam/steamapps/common/Borderlands 2"));
    }

    for root in candidates {
        if let Ok(Some(wg)) = install::resolve_child(&root, "WillowGame")
            && let Ok(Some(cooked)) = install::resolve_child(&wg, "CookedPCConsole")
            && cooked.is_dir()
        {
            return Some(cooked);
        }
        let direct_win = root.join("WillowGame").join("CookedPCConsole");
        if direct_win.is_dir() {
            return Some(direct_win);
        }
        let direct_linux = root.join("willowgame").join("cookedpcconsole");
        if direct_linux.is_dir() {
            return Some(direct_linux);
        }
        if root.is_dir()
            && root
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("CookedPCConsole"))
        {
            return Some(root);
        }
    }
    None
}

fn find_map_file(cooked: &Path, map_name: &str) -> Option<PathBuf> {
    let filename = format!("{map_name}.upk");
    if let Ok(Some(path)) = install::resolve_child(cooked, &filename)
        && path.is_file()
    {
        return Some(path);
    }
    None
}

fn temp_test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ow-assets-w20b-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

#[test]
fn texture_rejects_every_truncated_header_and_payload_prefix() {
    let bc1_block: [u8; 8] = [0x00, 0xf8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    let full_payload = build_texture_payload(
        "PF_DXT1",
        "TestCache",
        &[(&bc1_block, 0, 8, 8, 4, 4)],
        0,
    );

    // Every strict prefix truncation must return Err without panicking.
    for cut in 0..full_payload.len() {
        let pkg = single_export_pkg("Texture2D", full_payload[..cut].to_vec());
        assert!(
            read_texture(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).is_err(),
            "expected Err for Texture2D prefix len {cut}/{}",
            full_payload.len()
        );
        assert!(
            read_texture_for_gpu(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).is_err(),
            "expected Err for Texture2D GPU prefix len {cut}/{}",
            full_payload.len()
        );
    }

    // Same for lighting textures (LightMapTexture2D / ShadowMapTexture2D).
    let lm_payload = build_texture_payload(
        "PF_DXT1",
        "TestCache",
        &[(&bc1_block, 0, 8, 8, 4, 4)],
        LIGHTMAP_TRAILER,
    );
    for cut in [0, 4, 16, lm_payload.len() - LIGHTMAP_TRAILER, lm_payload.len() - 1] {
        let pkg = single_export_pkg("LightMapTexture2D", lm_payload[..cut].to_vec());
        assert!(
            read_lighting_texture(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).is_err(),
            "expected Err for LightMapTexture2D len {cut}"
        );
        assert!(
            read_lighting_texture_for_gpu(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).is_err(),
            "expected Err for LightMapTexture2D GPU len {cut}"
        );
    }

    // Out-of-bounds export index and property_offset past payload.
    let valid_pkg = single_export_pkg("Texture2D", full_payload);
    assert!(read_texture(&valid_pkg, 0, 4, &NoArrayTypes, Path::new(".")).is_err());
    assert!(read_texture(&valid_pkg, 99, 4, &NoArrayTypes, Path::new(".")).is_err());
    assert!(read_texture(&valid_pkg, -1, 4, &NoArrayTypes, Path::new(".")).is_err());
    assert!(read_texture(&valid_pkg, 1, usize::MAX, &NoArrayTypes, Path::new(".")).is_err());
    assert!(read_texture(&valid_pkg, 1, 10_000, &NoArrayTypes, Path::new(".")).is_err());

    // Wrong trailer length for ShadowMapTexture2D.
    let bad_sm = texture_pkg_custom(
        "ShadowMapTexture2D",
        "PF_G8",
        "TestCache",
        &[(&[1, 2, 3, 4], 0, 4, 4, 0, 2, 2)],
        TEXTURE_TRAILER + 1,
    );
    assert_eq!(
        read_lighting_texture(&bad_sm, 1, 4, &NoArrayTypes, Path::new(".")),
        Err(AssetError::LightingTrailer)
    );
}

#[test]
fn texture_rejects_bogus_mip_counts_flags_dimensions_and_lzo_payloads() {
    let valid_g8: &[u8] = &[10, 20, 30, 40];

    // Bogus serialized mip counts (0, 65, negative, huge).
    for bad_count in [0u32, 65, 1000, i32::MAX as u32, u32::MAX] {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let cls = b.add_import("Core", "Class", 0, "Texture2D");
        let mut payload = words(&[0]);
        let detail = b.fname("EPixelFormat", 0);
        let value = b.fname("PF_G8", 0);
        payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
        let cache = b.fname("TestCache", 0);
        payload.extend(b.tag("TextureFileCacheName", "NameProperty", &cache));
        payload.extend(b.none());
        payload.extend(vec![0u8; 16]);
        payload.extend(words(&[bad_count]));
        payload.extend(vec![0u8; 64]);
        b.add_export(cls, "BadCount", payload);
        let pkg = Package::from_decoded(Default::default(), "bad_count".into(), b.build())
            .expect("synthetic package builds");
        assert!(
            read_texture(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).is_err(),
            "expected Err for mip count {bad_count}"
        );
    }

    // Bogus bulk flags.
    for bad_flag in [2u32, 4, 64, 0x8000_0000, u32::MAX] {
        let pkg = texture_pkg_custom(
            "Texture2D",
            "PF_G8",
            "TestCache",
            &[(valid_g8, bad_flag, 4, 4, 0, 2, 2)],
            0,
        );
        assert_eq!(
            read_texture(&pkg, 1, 4, &NoArrayTypes, Path::new(".")),
            Err(AssetError::BulkFlags)
        );
    }

    // Bogus mip dimensions through both header parse and direct pixel decoders.
    for (w, h) in [
        (0u32, 0u32),
        (0, 4),
        (4, 0),
        (16_385, 1),
        (1, 16_385),
        (16_384, 16_384),
        (65_536, 65_536),
        (u32::MAX, 1),
        (u32::MAX, u32::MAX),
    ] {
        assert_eq!(dxt(&[], w, h, false), Err(AssetError::TextureDimensions));
        assert_eq!(dxt(&[], w, h, true), Err(AssetError::TextureDimensions));
        assert_eq!(argb(Vec::new(), w, h), Err(AssetError::TextureDimensions));
        assert_eq!(grayscale(&[], w, h), Err(AssetError::TextureDimensions));
        assert_eq!(
            CompressedFormat::Bc1.expected_bytes(w, h),
            Err(AssetError::TextureDimensions)
        );
        assert_eq!(
            CompressedFormat::Bc3.expected_bytes(w, h),
            Err(AssetError::TextureDimensions)
        );
        assert_eq!(
            CompressedFormat::Bc1.decode_rgba(&[], w, h),
            Err(AssetError::TextureDimensions)
        );
        assert_eq!(
            CompressedFormat::Bc3.decode_rgba(&[], w, h),
            Err(AssetError::TextureDimensions)
        );
        assert_eq!(
            CompressedFormat::Bc1.has_alpha_below_255(&[], w, h),
            Err(AssetError::TextureDimensions)
        );
        assert_eq!(
            CompressedFormat::Bc3.has_alpha_below_255(&[], w, h),
            Err(AssetError::TextureDimensions)
        );
        assert_eq!(
            bc1_has_alpha_below_255(&[], w, h),
            Err(AssetError::TextureDimensions)
        );
        assert_eq!(
            bc3_has_alpha_below_255(&[], w, h),
            Err(AssetError::TextureDimensions)
        );

        let pkg = texture_pkg_custom(
            "Texture2D",
            "PF_DXT1",
            "TestCache",
            &[(&[0u8; 8], 0, 8, 8, 0, w, h)],
            0,
        );
        let res = read_texture(&pkg, 1, 4, &NoArrayTypes, Path::new("."));
        if w == 0 || h == 0 {
            assert_eq!(res, Err(AssetError::MipDimensions), "dim {w}x{h}");
        } else {
            assert_eq!(res, Err(AssetError::TextureDimensions), "dim {w}x{h}");
        }
        assert!(read_texture_for_gpu(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).is_err());
    }

    // Stored inline bytes claim more than payload holds (no panic / no overflow).
    let oversized_inline = texture_pkg_custom(
        "Texture2D",
        "PF_G8",
        "TestCache",
        &[(&[], 0, 4, u32::MAX, 0, 2, 2)],
        0,
    );
    assert!(read_texture(&oversized_inline, 1, 4, &NoArrayTypes, Path::new(".")).is_err());

    // decoded_bytes mismatch against actual uncompressed inline bytes.
    let mismatch_decoded = texture_pkg_custom(
        "Texture2D",
        "PF_G8",
        "TestCache",
        &[(valid_g8, 0, 8, 4, 0, 2, 2)],
        0,
    );
    assert_eq!(
        read_texture(&mismatch_decoded, 1, 4, &NoArrayTypes, Path::new(".")),
        Err(AssetError::DecodedSize)
    );

    // Corrupt / truncated LZO container flagged BULK_COMPRESSED returns Container error.
    for bad_lzo in [&[][..], &[0xde, 0xad, 0xbe, 0xef][..], &[0xff; 32][..]] {
        let pkg = texture_pkg_custom(
            "Texture2D",
            "PF_DXT1",
            "TestCache",
            &[(bad_lzo, BULK_COMPRESSED, 8, bad_lzo.len() as u32, 0, 4, 4)],
            0,
        );
        assert!(matches!(
            read_texture(&pkg, 1, 4, &NoArrayTypes, Path::new(".")),
            Err(AssetError::Container(_))
        ));
        assert!(matches!(
            read_texture_for_gpu(&pkg, 1, 4, &NoArrayTypes, Path::new(".")),
            Err(AssetError::Container(_))
        ));
    }

    // Negative tag size in texture properties fails cleanly.
    let mut b = PackageBuilder::new_empty();
    b.names(["None", "Format", "ByteProperty"]);
    let cls = b.add_import("Core", "Class", 0, "Texture2D");
    let mut payload = words(&[0]);
    payload.extend(b.fname("Format", 0));
    payload.extend(b.fname("ByteProperty", 0));
    payload.extend((-4i32).to_le_bytes());
    payload.extend(0i32.to_le_bytes());
    payload.extend(b.fname("EPixelFormat", 0));
    payload.extend(b.none());
    b.add_export(cls, "NegProp", payload);
    let neg_pkg = Package::from_decoded(Default::default(), "neg_prop".into(), b.build())
        .expect("synthetic package builds");
    assert!(read_texture(&neg_pkg, 1, 4, &NoArrayTypes, Path::new(".")).is_err());

    // All mips marked unused or decoded_bytes == 0 -> NoResidentMip.
    let all_unused = texture_pkg_custom(
        "Texture2D",
        "PF_G8",
        "TestCache",
        &[(&[], BULK_UNUSED, 4, 0, 0, 2, 2), (&[], 0, 0, 0, 0, 1, 1)],
        0,
    );
    assert_eq!(
        read_texture(&all_unused, 1, 4, &NoArrayTypes, Path::new(".")),
        Err(AssetError::NoResidentMip)
    );
    assert_eq!(
        read_texture_for_gpu(&all_unused, 1, 4, &NoArrayTypes, Path::new(".")),
        Err(AssetError::NoResidentMip)
    );
}

#[test]
fn dxt_decoders_handle_truncated_and_adversarial_blocks_without_panicking() {
    let mut rng = XorShift64(0x5eed_c0de_f00d_cafe);

    // Every truncated length below expected must return DxtSize.
    for &(w, h) in &[(1u32, 1u32), (2, 3), (3, 2), (4, 4), (5, 5), (7, 9), (8, 8)] {
        let exp1 = CompressedFormat::Bc1.expected_bytes(w, h).expect("valid bc1 dims");
        let exp3 = CompressedFormat::Bc3.expected_bytes(w, h).expect("valid bc3 dims");
        let mut buf1 = vec![0u8; exp1 + 1];
        let mut buf3 = vec![0u8; exp3 + 1];
        for b in &mut buf1 {
            *b = rng.next_u8();
        }
        for b in &mut buf3 {
            *b = rng.next_u8();
        }

        // Exact length succeeds and alpha probe agrees with full RGBA decode.
        let rgba1 = dxt(&buf1[..exp1], w, h, false).expect("valid bc1 decode");
        assert_eq!(rgba1.len(), (w * h * 4) as usize);
        assert_eq!(
            bc1_has_alpha_below_255(&buf1[..exp1], w, h),
            Ok(rgba1.chunks_exact(4).any(|p| p[3] < 255))
        );

        let rgba3 = dxt(&buf3[..exp3], w, h, true).expect("valid bc3 decode");
        assert_eq!(rgba3.len(), (w * h * 4) as usize);
        assert_eq!(
            bc3_has_alpha_below_255(&buf3[..exp3], w, h),
            Ok(rgba3.chunks_exact(4).any(|p| p[3] < 255))
        );

        // Truncated by 1..=exp and oversized by 1 must return DxtSize.
        for bad_len in [0usize, exp1.saturating_sub(1), exp1 + 1] {
            if bad_len == exp1 {
                continue;
            }
            assert_eq!(dxt(&buf1[..bad_len], w, h, false), Err(AssetError::DxtSize));
            assert_eq!(
                bc1_has_alpha_below_255(&buf1[..bad_len], w, h),
                Err(AssetError::DxtSize)
            );
        }
        for bad_len in [0usize, exp3.saturating_sub(1), exp3 + 1] {
            if bad_len == exp3 {
                continue;
            }
            assert_eq!(dxt(&buf3[..bad_len], w, h, true), Err(AssetError::DxtSize));
            assert_eq!(
                bc3_has_alpha_below_255(&buf3[..bad_len], w, h),
                Err(AssetError::DxtSize)
            );
        }
    }

    // Randomized adversarial mutation fuzzing across 200 random BC1/BC3 payloads.
    for _ in 0..200 {
        let w = 1 + (rng.next_u64() % 13) as u32;
        let h = 1 + (rng.next_u64() % 13) as u32;
        let is_dxt5 = (rng.next_u64() & 1) != 0;
        let fmt = if is_dxt5 {
            CompressedFormat::Bc3
        } else {
            CompressedFormat::Bc1
        };
        let exp = fmt.expected_bytes(w, h).expect("valid dims");
        let len = (rng.next_u64() as usize) % (exp + 8);
        let mut data = vec![0u8; len];
        for b in &mut data {
            *b = rng.next_u8();
        }
        let res = dxt(&data, w, h, is_dxt5);
        if len == exp {
            let rgba = res.expect("exact-size decode succeeds");
            assert_eq!(rgba.len(), (w * h * 4) as usize);
            let alpha_any = rgba.chunks_exact(4).any(|p| p[3] < 255);
            assert_eq!(fmt.has_alpha_below_255(&data, w, h), Ok(alpha_any));
        } else {
            assert_eq!(res, Err(AssetError::DxtSize));
            assert_eq!(fmt.has_alpha_below_255(&data, w, h), Err(AssetError::DxtSize));
        }
    }
}

#[test]
fn tfc_store_rejects_bad_names_oob_offsets_and_streamed_mip_errors() {
    let dir = temp_test_dir("tfc-oob");
    clear_tfc_cache();
    let tfc_bytes: Vec<u8> = (0..64u8).map(|i| i.wrapping_mul(3).wrapping_add(1)).collect();
    std::fs::write(dir.join("StreamCache.tfc"), &tfc_bytes).expect("write synthetic tfc");
    let store = TfcStore::new(&dir);

    // Invalid names including embedded NUL.
    for bad in ["", "None", "a/b", "a\\b", "C:stream", "bad\0name"] {
        assert_eq!(store.read(bad, 0, 0), Err(AssetError::TfcName), "{bad:?}");
    }

    // Missing cache.
    assert_eq!(store.read("NoSuchCache", 0, 1), Err(AssetError::TfcOpen));

    // Zero-length read at EOF succeeds; every OOB offset/length returns TfcRange.
    assert_eq!(store.read("StreamCache", 64, 0), Ok(Vec::new()));
    assert_eq!(store.read("StreamCache", 0, 64), Ok(tfc_bytes.clone()));
    for (off, len) in [
        (64u32, 1u32),
        (65, 0),
        (32, 33),
        (u32::MAX, 0),
        (u32::MAX, 1),
        (u32::MAX, u32::MAX),
        (1, u32::MAX),
    ] {
        assert_eq!(
            store.read("StreamCache", off, len),
            Err(AssetError::TfcRange),
            "expected TfcRange for ({off}, {len})"
        );
    }

    // Streamed mip with OOB offset through read_texture / read_texture_for_gpu.
    let oob_streamed = texture_pkg_custom(
        "Texture2D",
        "PF_DXT1",
        "StreamCache",
        &[(&[], BULK_STREAMED, 8, 8, 60, 4, 4)],
        0,
    );
    assert_eq!(
        read_texture(&oob_streamed, 1, 4, &NoArrayTypes, &dir),
        Err(AssetError::TfcRange)
    );
    assert_eq!(
        read_texture_for_gpu(&oob_streamed, 1, 4, &NoArrayTypes, &dir),
        Err(AssetError::TfcRange)
    );

    // Streamed mip with u32::MAX offset wraps safely to TfcRange.
    let wrap_streamed = texture_pkg_custom(
        "Texture2D",
        "PF_DXT1",
        "StreamCache",
        &[(&[], BULK_STREAMED, 8, 8, u32::MAX, 4, 4)],
        0,
    );
    assert_eq!(
        read_texture(&wrap_streamed, 1, 4, &NoArrayTypes, &dir),
        Err(AssetError::TfcRange)
    );

    // Valid streamed BC1 + inline non-block-aligned mips match between serial, GPU, and parallel paths.
    let streamed_ok = texture_pkg_custom(
        "Texture2D",
        "PF_DXT1",
        "StreamCache",
        &[
            (&[], BULK_STREAMED, 32, 32, 0, 8, 8),
            (&tfc_bytes[32..40], 0, 8, 8, 0, 2, 3),
        ],
        0,
    );
    let serial_ok = read_texture(&streamed_ok, 1, 4, &NoArrayTypes, &dir).expect("serial streamed");
    let gpu_ok =
        read_texture_for_gpu(&streamed_ok, 1, 4, &NoArrayTypes, &dir).expect("gpu streamed");
    assert!(matches!(gpu_ok, GpuTexture::Compressed(_)));
    assert_eq!(gpu_ok.to_rgba().expect("to_rgba"), serial_ok);

    let bad_missing_cache = texture_pkg_custom(
        "Texture2D",
        "PF_DXT1",
        "MissingCache",
        &[(&[], BULK_STREAMED, 8, 8, 0, 4, 4)],
        0,
    );
    let bad_dxt_len = texture_pkg_custom(
        "Texture2D",
        "PF_DXT5",
        "StreamCache",
        &[(&[0u8; 15], 0, 15, 15, 0, 4, 4)],
        0,
    );
    let pkgs = [streamed_ok, oob_streamed, bad_missing_cache, bad_dxt_len];
    let jobs: Vec<(&Package, i32)> = pkgs.iter().map(|p| (p, 1)).collect();
    let par_cpu = decode_textures_parallel(&jobs, 4, &NoArrayTypes, &dir);
    let par_gpu = decode_textures_for_gpu_parallel(&jobs, 4, &NoArrayTypes, &dir);
    assert_eq!(par_cpu.len(), jobs.len());
    assert_eq!(par_gpu.len(), jobs.len());
    assert_eq!(par_cpu[0].as_ref().expect("job 0 ok"), &serial_ok);
    assert_eq!(par_cpu[1], Err(AssetError::TfcRange));
    assert_eq!(par_cpu[2], Err(AssetError::TfcOpen));
    assert_eq!(par_cpu[3], Err(AssetError::DxtSize));
    assert_eq!(par_gpu[1], Err(AssetError::TfcRange));
    assert_eq!(par_gpu[2], Err(AssetError::TfcOpen));
    assert_eq!(par_gpu[3], Err(AssetError::DxtSize));

    clear_tfc_cache();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn texture_flags_and_cube_refs_reject_malformed_exports() {
    let wrong_cls = single_export_pkg("StaticMesh", words(&[0]));
    assert_eq!(
        read_texture_2d_flags(&wrong_cls, 1, 4, &NoArrayTypes),
        Err(AssetError::NotTexture)
    );
    assert_eq!(
        read_texture_cube_face_refs(&wrong_cls, 1, 4, &NoArrayTypes),
        Err(AssetError::NotTexture)
    );

    // TextureCube missing faces returns NoResidentMip rather than panicking.
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls = b.add_import("Core", "Class", 0, "TextureCube");
    let mut payload = words(&[0]);
    payload.extend(b.none());
    b.add_export(cls, "EmptyCube", payload);
    let cube_pkg = Package::from_decoded(Default::default(), "cube".into(), b.build())
        .expect("synthetic cube builds");
    assert_eq!(
        read_texture_cube_face_refs(&cube_pkg, 1, 4, &NoArrayTypes),
        Err(AssetError::NoResidentMip)
    );

    // Truncated Texture2D flags payload returns Err cleanly.
    let trunc = single_export_pkg("Texture2D", vec![0u8; 2]);
    assert!(read_texture_2d_flags(&trunc, 1, 4, &NoArrayTypes).is_err());
}

#[test]
#[ignore = "requires local BL2 install"]
fn five_map_real_install_texture_streaming_audit() {
    let cooked = resolve_bl2_cooked_dir()
        .expect("BL2 CookedPCConsole required (set OPENWILLOW_BL2 or OW_BL2_ROOT)");
    println!("BL2 CookedPCConsole: {}", cooked.display());

    let mut total_tex_ok = 0usize;
    let mut total_tex_err = 0usize;
    let mut total_lighting_ok = 0usize;
    let mut total_lighting_err = 0usize;
    let mut total_cube_ok = 0usize;
    let mut total_cube_err = 0usize;
    let mut total_flags_ok = 0usize;
    let mut total_flags_err = 0usize;
    let mut total_streamed_mips = 0usize;
    let mut total_inline_mips = 0usize;
    let mut total_bc1 = 0usize;
    let mut total_bc3 = 0usize;
    let mut total_argb = 0usize;
    let mut total_g8 = 0usize;
    let mut total_size_mismatch = 0usize;
    let mut total_dim_violation = 0usize;
    let mut err_counts: BTreeMap<String, usize> = BTreeMap::new();

    for map_name in AUDIT_MAPS {
        let map_path = find_map_file(&cooked, map_name)
            .unwrap_or_else(|| panic!("map {map_name}.upk not found under {}", cooked.display()));
        let pkg = Package::load(&map_path)
            .unwrap_or_else(|e| panic!("failed to load {map_name}.upk: {e}"));

        let mut map_tex_ok = 0usize;
        let mut map_tex_err = 0usize;
        let mut map_light_ok = 0usize;
        let mut map_light_err = 0usize;
        let mut map_streamed = 0usize;
        let mut map_inline = 0usize;

        for idx in 1..=pkg.exports.len() {
            let export_ref = idx as i32;
            let Ok(obj) = pkg.object(export_ref) else {
                continue;
            };
            if obj.class == 0 {
                continue;
            }
            let Ok(cls) = pkg.object(obj.class) else {
                continue;
            };

            match cls.name.as_str() {
                "Texture2D" | "TerrainWeightMapTexture" => {
                    match read_texture_2d_flags(&pkg, export_ref, 4, &NoArrayTypes) {
                        Ok(_) => total_flags_ok += 1,
                        Err(_) => total_flags_err += 1,
                    }
                    match read_texture_for_gpu(&pkg, export_ref, 4, &NoArrayTypes, &cooked) {
                        Ok(gpu) => {
                            map_tex_ok += 1;
                            match &gpu {
                                GpuTexture::Compressed(c) => {
                                    match c.format {
                                        CompressedFormat::Bc1 => total_bc1 += 1,
                                        CompressedFormat::Bc3 => total_bc3 += 1,
                                        _ => {}
                                    }
                                    for mip in &c.mips {
                                        if mip.streamed() {
                                            map_streamed += 1;
                                        } else {
                                            map_inline += 1;
                                        }
                                        if mip.width == 0
                                            || mip.height == 0
                                            || mip.width > 16_384
                                            || mip.height > 16_384
                                        {
                                            total_dim_violation += 1;
                                        }
                                        if c.format.expected_bytes(mip.width, mip.height).ok()
                                            != Some(mip.data.len())
                                        {
                                            total_size_mismatch += 1;
                                        }
                                    }
                                }
                                GpuTexture::Rgba(rgba) => {
                                    match rgba.format {
                                        PixelFormat::A8R8G8B8 => total_argb += 1,
                                        PixelFormat::G8 => total_g8 += 1,
                                        PixelFormat::Dxt1 => total_bc1 += 1,
                                        PixelFormat::Dxt5 => total_bc3 += 1,
                                        _ => {}
                                    }
                                    for mip in &rgba.mips {
                                        if mip.streamed() {
                                            map_streamed += 1;
                                        } else {
                                            map_inline += 1;
                                        }
                                        if mip.width == 0
                                            || mip.height == 0
                                            || mip.width > 16_384
                                            || mip.height > 16_384
                                        {
                                            total_dim_violation += 1;
                                        }
                                        let want = (mip.width as usize) * (mip.height as usize) * 4;
                                        if mip.rgba.len() != want {
                                            total_size_mismatch += 1;
                                        }
                                    }
                                }
                                _ => {}
                            }
                            // Verify to_rgba() succeeds on the smallest resident mip format path.
                            if let GpuTexture::Compressed(c) = gpu {
                                if let Some(smallest) = c.mips.last() {
                                    match c.format.decode_rgba(
                                        &smallest.data,
                                        smallest.width,
                                        smallest.height,
                                    ) {
                                        Ok(px) => {
                                            let want = (smallest.width as usize)
                                                * (smallest.height as usize)
                                                * 4;
                                            if px.len() != want {
                                                total_size_mismatch += 1;
                                            }
                                            let alpha_any =
                                                px.chunks_exact(4).any(|p| p[3] < 255);
                                            if c.format.has_alpha_below_255(
                                                &smallest.data,
                                                smallest.width,
                                                smallest.height,
                                            ) != Ok(alpha_any)
                                            {
                                                total_size_mismatch += 1;
                                            }
                                        }
                                        Err(_) => total_size_mismatch += 1,
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            map_tex_err += 1;
                            *err_counts.entry(e.to_string()).or_insert(0) += 1;
                        }
                    }
                }
                "LightMapTexture2D" | "ShadowMapTexture2D" => {
                    match read_texture_2d_flags(&pkg, export_ref, 4, &NoArrayTypes) {
                        Ok(_) => total_flags_ok += 1,
                        Err(_) => total_flags_err += 1,
                    }
                    match read_lighting_texture_for_gpu(&pkg, export_ref, 4, &NoArrayTypes, &cooked)
                    {
                        Ok(gpu) => {
                            map_light_ok += 1;
                            match gpu {
                                GpuTexture::Compressed(c) => {
                                    for mip in &c.mips {
                                        if mip.streamed() {
                                            map_streamed += 1;
                                        } else {
                                            map_inline += 1;
                                        }
                                        if c.format.expected_bytes(mip.width, mip.height).ok()
                                            != Some(mip.data.len())
                                        {
                                            total_size_mismatch += 1;
                                        }
                                    }
                                }
                                GpuTexture::Rgba(rgba) => {
                                    for mip in &rgba.mips {
                                        if mip.streamed() {
                                            map_streamed += 1;
                                        } else {
                                            map_inline += 1;
                                        }
                                        let want = (mip.width as usize) * (mip.height as usize) * 4;
                                        if mip.rgba.len() != want {
                                            total_size_mismatch += 1;
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        Err(e) => {
                            map_light_err += 1;
                            *err_counts.entry(format!("lighting:{e}")).or_insert(0) += 1;
                        }
                    }
                }
                "TextureCube" => {
                    match read_texture_cube_face_refs(&pkg, export_ref, 4, &NoArrayTypes) {
                        Ok(_) => total_cube_ok += 1,
                        Err(_) => total_cube_err += 1,
                    }
                }
                _ => {}
            }
        }

        println!(
            "[5-map tex audit] {map_name}: Texture2D ok={map_tex_ok} err={map_tex_err} | \
             Lighting ok={map_light_ok} err={map_light_err} | \
             mips streamed={map_streamed} inline={map_inline}"
        );
        total_tex_ok += map_tex_ok;
        total_tex_err += map_tex_err;
        total_lighting_ok += map_light_ok;
        total_lighting_err += map_light_err;
        total_streamed_mips += map_streamed;
        total_inline_mips += map_inline;
    }

    println!(
        "[5-map tex audit TOTAL] Texture2D ok={total_tex_ok} err={total_tex_err} \
         (BC1={total_bc1} BC3={total_bc3} ARGB={total_argb} G8={total_g8}) | \
         Lighting ok={total_lighting_ok} err={total_lighting_err} | \
         TextureCube ok={total_cube_ok} err={total_cube_err} | \
         Flags ok={total_flags_ok} err={total_flags_err} | \
         mips streamed={total_streamed_mips} inline={total_inline_mips} | \
         size_mismatch={total_size_mismatch} dim_violation={total_dim_violation}"
    );
    for (msg, count) in &err_counts {
        println!("[5-map tex audit ERR] {count}x {msg}");
    }

    assert_eq!(total_size_mismatch, 0, "texture mip buffer size or alpha probe mismatch");
    assert_eq!(total_dim_violation, 0, "texture mip dimension limit violation");
    assert!(total_tex_ok > 0, "expected decoded Texture2D exports across 5 maps");
}
