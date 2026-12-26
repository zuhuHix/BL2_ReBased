//! Wave 42 (`w42-ow-assets-fuzz`): deterministic pure-CPU synthetic fuzz & edge-case tests for
//! `ow_assets::texture` and `ow_assets`'s `MaterialInstanceConstant` resolvers (`story_cast`,
//! `skeletal_lods`).
//!
//! Covers:
//! - Truncated, oversized, and adversarial-mutation DXT1 / DXT3 (unsupported) / DXT5 / BGRA8
//!   (`PF_A8R8G8B8`) / G8 payloads across direct decoders and full package readers (`read_texture`,
//!   `read_texture_for_gpu`, `read_lighting_texture`, `read_lighting_texture_for_gpu`, parallel
//!   batch decoders).
//! - Extreme width/height multiplication overflow traps, zero-dimension rejection, and bounded
//!   infallible `TextureAsset::blank_rgba` fallback.
//! - Corrupt `BULK_COMPRESSED` LZO payloads, malformed bulk flags, >64 mip counts, negative
//!   property sizes, and truncated property/mip streams.
//! - Cycle-safe `MaterialInstanceConstant.Parent` chain traversal (self-cycle, 2-cycle, 3-cycle,
//!   and chains deeper than `MAX_MATERIAL_PARENT_DEPTH`).
//! - Finite parameter sanitization (`NaN`, `+Inf`, `-Inf`, negative values) on
//!   `VectorParameterValues` (`LinearColor`) and `ScalarParameterValues`.
//!
//! Note: `crates/ow-assets/src/material.rs` does not exist in this repository; host-side material
//! expression graphs live in `crates/ow-host/src/material.rs` (outside this lane's owned files).
//!
//! 100% synthetic fixtures only (AGENTS.md rule 9; zero Gearbox payloads).
//! AI-assisted (Antigravity / swarm worker w42-ow-assets-fuzz).

use std::path::Path;

use ow_assets::skeletal_lods::{extract_skin_mati_from_package, parse_player_skin_paint_params};
use ow_assets::story_cast::{
    resolve_creature_material_colors_from_material, resolve_diffuse_texture_path_from_material,
    resolve_masks_texture_path_from_material, resolve_normal_texture_path_from_material,
};
use ow_assets::texture::{
    AssetError, BULK_COMPRESSED, BULK_STREAMED, BULK_UNUSED, CompressedFormat, GpuTexture,
    LIGHTMAP_TRAILER, PixelFormat, TEXTURE_TRAILER, TextureAsset, argb, bc1_has_alpha_below_255,
    bc3_has_alpha_below_255, decode_textures_for_gpu_parallel, decode_textures_parallel, dxt,
    grayscale, read_lighting_texture, read_lighting_texture_for_gpu, read_texture,
    read_texture_2d_flags, read_texture_cube_face_refs, read_texture_for_gpu,
};
use ow_package::package::Package;
use ow_package::props::{NoArrayTypes, PropEntry, PropValue};
use ow_package::testkit::{PackageBuilder, words};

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

    fn next_u32(&mut self) -> u32 {
        (self.next_u64() & 0xffff_ffff) as u32
    }
}

fn single_export_pkg(class: &str, payload: Vec<u8>) -> Package {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls = b.add_import("Core", "Class", 0, class);
    b.add_export(cls, "Wave42Probe", payload);
    Package::from_decoded(Default::default(), "wave42_probe".into(), b.build())
        .expect("synthetic package builds")
}

fn build_texture_pkg(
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
    if !cache_name.is_empty() {
        let cache = b.fname(cache_name, 0);
        payload.extend(b.tag("TextureFileCacheName", "NameProperty", &cache));
    }
    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    payload.extend(words(&[mips.len() as u32]));
    for &(bytes, flags, decoded_bytes, stored_bytes, offset, width, height) in mips {
        payload.extend(words(&[flags, decoded_bytes, stored_bytes, offset]));
        if flags & (BULK_STREAMED | BULK_UNUSED) == 0 {
            payload.extend_from_slice(bytes);
        }
        payload.extend(words(&[width, height]));
    }
    payload.extend(vec![0x42u8; trailer]);
    b.add_export(cls, "Wave42Tex", payload);
    Package::from_decoded(Default::default(), "wave42_tex".into(), b.build())
        .expect("synthetic texture package builds")
}

fn linear_color_bytes(r: f32, g: f32, b: f32, a: f32) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&r.to_le_bytes());
    out[4..8].copy_from_slice(&g.to_le_bytes());
    out[8..12].copy_from_slice(&b.to_le_bytes());
    out[12..16].copy_from_slice(&a.to_le_bytes());
    out
}

fn build_mic_payload(
    b: &mut PackageBuilder,
    parent: Option<i32>,
    vectors: &[(&str, [f32; 4])],
    scalars: &[(&str, f32)],
    textures: &[(&str, i32)],
) -> Vec<u8> {
    let mut payload = words(&[0]);
    if let Some(parent_ref) = parent {
        payload.extend(b.object_tag("Parent", parent_ref));
    }
    if !vectors.is_empty() {
        let mut arr = (vectors.len() as u32).to_le_bytes().to_vec();
        for &(name, rgba) in vectors {
            arr.extend(b.name_tag("ParameterName", name));
            let body = linear_color_bytes(rgba[0], rgba[1], rgba[2], rgba[3]);
            arr.extend(b.struct_tag("ParameterValue", "LinearColor", &body));
            arr.extend(b.none());
        }
        payload.extend(b.tag("VectorParameterValues", "ArrayProperty", &arr));
    }
    if !scalars.is_empty() {
        let mut arr = (scalars.len() as u32).to_le_bytes().to_vec();
        for &(name, val) in scalars {
            arr.extend(b.name_tag("ParameterName", name));
            arr.extend(b.float_tag("ParameterValue", val));
            arr.extend(b.none());
        }
        payload.extend(b.tag("ScalarParameterValues", "ArrayProperty", &arr));
    }
    if !textures.is_empty() {
        let mut arr = (textures.len() as u32).to_le_bytes().to_vec();
        for &(name, tex_ref) in textures {
            arr.extend(b.name_tag("ParameterName", name));
            arr.extend(b.object_tag("ParameterValue", tex_ref));
            arr.extend(b.none());
        }
        payload.extend(b.tag("TextureParameterValues", "ArrayProperty", &arr));
    }
    payload.extend(b.none());
    payload
}

#[test]
fn extreme_dimension_overflow_traps_and_zero_dims_reject_without_panic() {
    let traps: &[(u32, u32)] = &[
        (0, 0),
        (0, 1),
        (1, 0),
        (0, u32::MAX),
        (u32::MAX, 0),
        (16_385, 1),
        (1, 16_385),
        (16_384, 4_097),
        (4_097, 16_384),
        (16_384, 16_384),
        (65_535, 65_535),
        (65_536, 65_536),
        (0x4000_0001, 4),
        (4, 0x4000_0001),
        (u32::MAX, 1),
        (1, u32::MAX),
        (u32::MAX, 4),
        (u32::MAX, u32::MAX),
    ];

    for &(w, h) in traps {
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
            bc1_has_alpha_below_255(&[], w, h),
            Err(AssetError::TextureDimensions)
        );
        assert_eq!(
            bc3_has_alpha_below_255(&[], w, h),
            Err(AssetError::TextureDimensions)
        );
        assert_eq!(
            TextureAsset::from_rgba(w, h, Vec::new()),
            Err(AssetError::TextureDimensions)
        );

        let blank = TextureAsset::blank_rgba(w, h);
        assert_eq!(blank.mips.len(), 1);
        assert_eq!((blank.mips[0].width, blank.mips[0].height), (1, 1));
        assert_eq!(blank.mips[0].rgba, vec![0, 0, 0, 0]);

        let pkg = build_texture_pkg(
            "Texture2D",
            "PF_DXT1",
            "",
            &[(&[0u8; 8], 0, 8, 8, 0, w, h)],
            0,
        );
        let expected_err = if w == 0 || h == 0 {
            AssetError::MipDimensions
        } else {
            AssetError::TextureDimensions
        };
        assert_eq!(
            read_texture(&pkg, 1, 4, &NoArrayTypes, Path::new(".")),
            Err(expected_err.clone()),
            "read_texture trap {w}x{h}"
        );
        assert_eq!(
            read_texture_for_gpu(&pkg, 1, 4, &NoArrayTypes, Path::new(".")),
            Err(expected_err),
            "read_texture_for_gpu trap {w}x{h}"
        );
    }

    // Exact boundary maximums (64 Mi pixels) compute expected bytes cleanly without overflow.
    assert_eq!(
        CompressedFormat::Bc1.expected_bytes(16_384, 4_096),
        Ok(4_096 * 1_024 * 8)
    );
    assert_eq!(
        CompressedFormat::Bc3.expected_bytes(8_192, 8_192),
        Ok(2_048 * 2_048 * 16)
    );
}

#[test]
fn truncated_and_malformed_dxt_bgra8_g8_and_dxt3_payloads_never_panic() {
    let mut rng = XorShift64(0x4242_cafe_babe_d00d);

    // PF_DXT3 is unsupported by the UE3 BL2 importer and must return UnsupportedFormat cleanly.
    let dxt3_pkg = build_texture_pkg(
        "Texture2D",
        "PF_DXT3",
        "",
        &[(&[0u8; 16], 0, 16, 16, 0, 4, 4)],
        0,
    );
    assert_eq!(
        read_texture(&dxt3_pkg, 1, 4, &NoArrayTypes, Path::new(".")),
        Err(AssetError::UnsupportedFormat)
    );
    assert_eq!(
        read_texture_for_gpu(&dxt3_pkg, 1, 4, &NoArrayTypes, Path::new(".")),
        Err(AssetError::UnsupportedFormat)
    );

    // Deterministic fuzz across 300 random DXT1/DXT5/BGRA8/G8 payloads and non-power-of-two dims.
    for _ in 0..300 {
        let w = 1 + (rng.next_u32() % 19);
        let h = 1 + (rng.next_u32() % 19);
        let kind = rng.next_u32() % 4;
        let expected = match kind {
            0 => CompressedFormat::Bc1.expected_bytes(w, h).expect("valid bc1"),
            1 => CompressedFormat::Bc3.expected_bytes(w, h).expect("valid bc3"),
            2 => (w as usize) * (h as usize) * 4,
            _ => (w as usize) * (h as usize),
        };
        let mode = rng.next_u32() % 5;
        let len = match mode {
            0 => expected,
            1 => expected.saturating_sub(1),
            2 => expected + 1,
            3 => 0,
            _ => (rng.next_u64() as usize) % (expected + 16),
        };
        let mut buf = vec![0u8; len];
        for b in &mut buf {
            *b = rng.next_u8();
        }

        match kind {
            0 => {
                let res = dxt(&buf, w, h, false);
                if len == expected {
                    let rgba = res.expect("valid bc1");
                    assert_eq!(rgba.len(), (w as usize) * (h as usize) * 4);
                    let any_alpha = rgba.chunks_exact(4).any(|p| p[3] < 255);
                    assert_eq!(bc1_has_alpha_below_255(&buf, w, h), Ok(any_alpha));
                } else {
                    assert_eq!(res, Err(AssetError::DxtSize));
                    assert_eq!(bc1_has_alpha_below_255(&buf, w, h), Err(AssetError::DxtSize));
                }
            }
            1 => {
                let res = dxt(&buf, w, h, true);
                if len == expected {
                    let rgba = res.expect("valid bc3");
                    assert_eq!(rgba.len(), (w as usize) * (h as usize) * 4);
                    let any_alpha = rgba.chunks_exact(4).any(|p| p[3] < 255);
                    assert_eq!(bc3_has_alpha_below_255(&buf, w, h), Ok(any_alpha));
                } else {
                    assert_eq!(res, Err(AssetError::DxtSize));
                    assert_eq!(bc3_has_alpha_below_255(&buf, w, h), Err(AssetError::DxtSize));
                }
            }
            2 => {
                let res = argb(buf.clone(), w, h);
                if len == expected {
                    let rgba = res.expect("valid bgra8");
                    assert_eq!(rgba.len(), expected);
                    let from = TextureAsset::from_rgba(w, h, rgba).expect("from_rgba");
                    assert_eq!(from.format, PixelFormat::A8R8G8B8);
                } else {
                    assert_eq!(res, Err(AssetError::ArgbSize));
                    assert_eq!(TextureAsset::from_rgba(w, h, buf), Err(AssetError::ArgbSize));
                }
            }
            _ => {
                let res = grayscale(&buf, w, h);
                if len == expected {
                    let rgba = res.expect("valid g8");
                    assert_eq!(rgba.len(), (w as usize) * (h as usize) * 4);
                    assert!(rgba.chunks_exact(4).all(|p| p[3] == 255));
                } else {
                    assert_eq!(res, Err(AssetError::G8Size));
                }
            }
        }
    }
}

#[test]
fn fuzz_malformed_texture_packages_lzo_trailers_and_parallel_batches() {
    let mut rng = XorShift64(0xdead_beef_1234_5678);

    // Random corrupted payloads inside Texture2D / LightMapTexture2D / ShadowMapTexture2D / TextureCube.
    let classes = [
        "Texture2D",
        "TerrainWeightMapTexture",
        "LightMapTexture2D",
        "ShadowMapTexture2D",
        "TextureCube",
    ];
    for i in 0..160usize {
        let len = (rng.next_u64() as usize) % 256;
        let mut payload = vec![0u8; len];
        for b in &mut payload {
            *b = rng.next_u8();
        }
        let class = classes[i % classes.len()];
        let pkg = single_export_pkg(class, payload);
        let _ = read_texture(&pkg, 1, 4, &NoArrayTypes, Path::new("."));
        let _ = read_texture_for_gpu(&pkg, 1, 4, &NoArrayTypes, Path::new("."));
        let _ = read_lighting_texture(&pkg, 1, 4, &NoArrayTypes, Path::new("."));
        let _ = read_lighting_texture_for_gpu(&pkg, 1, 4, &NoArrayTypes, Path::new("."));
        let _ = read_texture_2d_flags(&pkg, 1, 4, &NoArrayTypes);
        let _ = read_texture_cube_face_refs(&pkg, 1, 4, &NoArrayTypes);
    }

    // Corrupt BULK_COMPRESSED payloads across 32 random LZO blobs must return Container error.
    for _ in 0..32 {
        let len = (rng.next_u64() as usize) % 96;
        let mut blob = vec![0u8; len];
        for b in &mut blob {
            *b = rng.next_u8();
        }
        let pkg = build_texture_pkg(
            "Texture2D",
            "PF_DXT1",
            "",
            &[(&blob, BULK_COMPRESSED, 8, blob.len() as u32, 0, 4, 4)],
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

    // Mixed valid + malformed parallel batch must preserve order and match serial results.
    let valid_bc1 = build_texture_pkg(
        "Texture2D",
        "PF_DXT1",
        "",
        &[(&[0x00, 0xf8, 0, 0, 0, 0, 0, 0], 0, 8, 8, 0, 4, 4)],
        0,
    );
    let valid_bgra = build_texture_pkg(
        "Texture2D",
        "PF_A8R8G8B8",
        "",
        &[(&[10, 20, 30, 255, 40, 50, 60, 128], 0, 8, 8, 0, 2, 1)],
        0,
    );
    let bad_lzo = build_texture_pkg(
        "Texture2D",
        "PF_DXT5",
        "",
        &[(&[0xde, 0xad, 0xbe, 0xef], BULK_COMPRESSED, 16, 4, 0, 4, 4)],
        0,
    );
    let bad_dims = build_texture_pkg(
        "Texture2D",
        "PF_G8",
        "",
        &[(&[1, 2, 3, 4], 0, 4, 4, 0, 16_385, 1)],
        0,
    );
    let all_unused = build_texture_pkg(
        "Texture2D",
        "PF_DXT1",
        "",
        &[(&[], BULK_UNUSED, 8, 0, 0, 4, 4)],
        0,
    );
    let pkgs = [valid_bc1, valid_bgra, bad_lzo, bad_dims, all_unused];
    let jobs: Vec<(&Package, i32)> = pkgs.iter().map(|p| (p, 1)).collect();

    let serial_cpu: Vec<_> = jobs
        .iter()
        .map(|&(p, e)| read_texture(p, e, 4, &NoArrayTypes, Path::new(".")))
        .collect();
    let parallel_cpu = decode_textures_parallel(&jobs, 4, &NoArrayTypes, Path::new("."));
    assert_eq!(parallel_cpu, serial_cpu);

    let serial_gpu: Vec<_> = jobs
        .iter()
        .map(|&(p, e)| read_texture_for_gpu(p, e, 4, &NoArrayTypes, Path::new(".")))
        .collect();
    let parallel_gpu = decode_textures_for_gpu_parallel(&jobs, 4, &NoArrayTypes, Path::new("."));
    assert_eq!(parallel_gpu, serial_gpu);
    assert!(matches!(parallel_gpu[0], Ok(GpuTexture::Compressed(_))));
    assert!(matches!(parallel_gpu[1], Ok(GpuTexture::Rgba(_))));

    // Lighting texture trailer validation on exact vs off-by-one trailer sizes.
    let lm_ok = build_texture_pkg(
        "LightMapTexture2D",
        "PF_G8",
        "",
        &[(&[1, 2, 3, 4], 0, 4, 4, 0, 2, 2)],
        LIGHTMAP_TRAILER,
    );
    let sm_bad = build_texture_pkg(
        "ShadowMapTexture2D",
        "PF_G8",
        "",
        &[(&[1, 2, 3, 4], 0, 4, 4, 0, 2, 2)],
        TEXTURE_TRAILER.saturating_sub(1),
    );
    assert!(read_lighting_texture(&lm_ok, 1, 4, &NoArrayTypes, Path::new(".")).is_ok());
    assert_eq!(
        read_lighting_texture(&sm_bad, 1, 4, &NoArrayTypes, Path::new(".")),
        Err(AssetError::LightingTrailer)
    );
}

#[test]
fn cyclic_and_overdeep_material_instance_parent_chains_terminate_safely() {
    // 1. Self-cycle: MatSelf.Parent -> MatSelf
    {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let mic_cls = b.add_import("Engine", "Class", 0, "MaterialInstanceConstant");
        let self_ref = b.next_export();
        let payload = build_mic_payload(&mut b, Some(self_ref), &[], &[], &[]);
        b.add_export(mic_cls, "MatSelfCycle", payload);
        let pkg = Package::from_decoded(Default::default(), "mic_self".into(), b.build())
            .expect("self-cycle pkg");

        assert_eq!(
            resolve_diffuse_texture_path_from_material(&[&pkg], "MatSelfCycle"),
            None
        );
        assert_eq!(
            resolve_normal_texture_path_from_material(&[&pkg], "MatSelfCycle"),
            None
        );
        assert_eq!(
            resolve_masks_texture_path_from_material(&[&pkg], "MatSelfCycle"),
            None
        );
        assert_eq!(
            resolve_creature_material_colors_from_material(&[&pkg], "MatSelfCycle"),
            None
        );
    }

    // 2. 2-node and 3-node cycles: MatA -> MatB -> MatC -> MatA
    {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let mic_cls = b.add_import("Engine", "Class", 0, "MaterialInstanceConstant");
        let ref_a = b.add_export(mic_cls, "MatCycleA", Vec::new());
        let ref_b = b.add_export(mic_cls, "MatCycleB", Vec::new());
        let ref_c = b.add_export(mic_cls, "MatCycleC", Vec::new());

        let pay_a = build_mic_payload(&mut b, Some(ref_b), &[], &[], &[]);
        let pay_b = build_mic_payload(&mut b, Some(ref_c), &[], &[], &[]);
        let pay_c = build_mic_payload(&mut b, Some(ref_a), &[], &[], &[]);
        b.set_payload(ref_a, pay_a);
        b.set_payload(ref_b, pay_b);
        b.set_payload(ref_c, pay_c);

        let pkg = Package::from_decoded(Default::default(), "mic_3cycle".into(), b.build())
            .expect("3-cycle pkg");
        for start in ["MatCycleA", "MatCycleB", "MatCycleC"] {
            assert_eq!(resolve_diffuse_texture_path_from_material(&[&pkg], start), None);
            assert_eq!(resolve_normal_texture_path_from_material(&[&pkg], start), None);
            assert_eq!(resolve_masks_texture_path_from_material(&[&pkg], start), None);
            assert_eq!(
                resolve_creature_material_colors_from_material(&[&pkg], start),
                None
            );
        }
    }

    // 3. Over-deep parent chain (40 hops > MAX_MATERIAL_PARENT_DEPTH) with a valid diffuse at root:
    // must terminate cleanly within the depth cap without stack overflow or infinite loop.
    {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let mic_cls = b.add_import("Engine", "Class", 0, "MaterialInstanceConstant");
        let tex_cls = b.add_import("Engine", "Class", 0, "Texture2D");
        let tex_ref = b.add_export(tex_cls, "Tex_Deep_Dif", words(&[0]));

        let mut prev_ref: Option<i32> = None;
        for depth in 0..40usize {
            let name = format!("MatChain_{depth}");
            let payload = if depth == 0 {
                build_mic_payload(&mut b, None, &[], &[], &[("p_Diffuse", tex_ref)])
            } else {
                build_mic_payload(&mut b, prev_ref, &[], &[], &[])
            };
            let cur_ref = b.add_export(mic_cls, &name, payload);
            prev_ref = Some(cur_ref);
        }
        let pkg = Package::from_decoded(Default::default(), "mic_deep".into(), b.build())
            .expect("deep chain pkg");

        // Shallow child within depth cap resolves the root diffuse texture.
        assert_eq!(
            resolve_diffuse_texture_path_from_material(&[&pkg], "MatChain_3").as_deref(),
            Some("Tex_Deep_Dif")
        );
        // Deep child beyond MAX_MATERIAL_PARENT_DEPTH stops cleanly and returns None.
        assert_eq!(
            resolve_diffuse_texture_path_from_material(&[&pkg], "MatChain_39"),
            None
        );
    }
}

#[test]
fn non_finite_material_vector_and_scalar_params_are_sanitized_cleanly() {
    // 1. Package-level non-finite floats (NaN / +Inf / -Inf) in MaterialInstanceConstant exports
    // are refused cleanly by the property walker (zero panics, zero NaN/Inf leakage), while
    // negative/extreme finite values are clamped safely by skin/creature extractors.
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let mic_cls = b.add_import("Engine", "Class", 0, "MaterialInstanceConstant");

    let pay_all_nonfinite = build_mic_payload(
        &mut b,
        None,
        &[
            ("p_ColorD", [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1.0]),
            ("p_AColorMidtone", [f32::NAN, 0.5, 0.5, 1.0]),
            ("p_BColorMidtone", [0.5, f32::INFINITY, 0.5, 1.0]),
            ("p_CColorMidtone", [0.5, 0.5, f32::NEG_INFINITY, 1.0]),
            ("p_EmissiveColor", [f32::NAN, f32::NAN, f32::NAN, 1.0]),
        ],
        &[
            ("p_HighlightsIntensity", f32::NAN),
            ("p_ShadowsIntensity", f32::INFINITY),
            ("p_EmissiveScale", f32::NEG_INFINITY),
        ],
        &[],
    );
    b.add_export(mic_cls, "MatAllNonFinite", pay_all_nonfinite);

    let pay_mixed_nonfinite = build_mic_payload(
        &mut b,
        None,
        &[
            ("p_AColorMidtone", [0.25, 0.5, 0.75, 1.0]),
            ("p_AColorHilight", [f32::NAN, 1.0, 1.0, 1.0]),
        ],
        &[("p_HighlightsIntensity", f32::INFINITY)],
        &[],
    );
    b.add_export(mic_cls, "MatMixedNonFinite", pay_mixed_nonfinite);

    let pay_finite_extreme = build_mic_payload(
        &mut b,
        None,
        &[
            ("p_AColorMidtone", [0.25, 0.5, 0.75, 1.0]),
            ("p_BColorMidtone", [-1.5, 0.4, 999.0, 1.0]),
            ("p_CColorMidtone", [0.1, -0.25, 0.9, 1.0]),
        ],
        &[
            ("p_HighlightsIntensity", -5.0),
            ("p_ShadowsIntensity", 9999.0),
        ],
        &[],
    );
    b.add_export(mic_cls, "Mati_Default_Body", pay_finite_extreme);

    let pkg = Package::from_decoded(Default::default(), "mic_nan_inf".into(), b.build())
        .expect("non-finite mic pkg");

    // Non-finite package payloads are rejected cleanly (never leak NaN/Inf or panic).
    assert_eq!(
        resolve_creature_material_colors_from_material(&[&pkg], "MatAllNonFinite"),
        None
    );
    assert_eq!(
        resolve_creature_material_colors_from_material(&[&pkg], "MatMixedNonFinite"),
        None
    );

    // Finite extreme/negative package payload extracts cleanly with finite clamped components.
    if let Some(colors) =
        resolve_creature_material_colors_from_material(&[&pkg], "Mati_Default_Body")
    {
        for rgb in [
            colors.d_color,
            colors.midtone_a,
            colors.hilight_a,
            colors.shadow_a,
            colors.midtone_b,
            colors.hilight_b,
            colors.shadow_b,
            colors.midtone_c,
            colors.hilight_c,
            colors.shadow_c,
        ] {
            assert!(rgb.iter().all(|c| c.is_finite()), "non-finite rgb: {rgb:?}");
        }
        if let Some(em) = colors.emissive_color {
            assert!(em.iter().all(|c| c.is_finite()), "non-finite emissive: {em:?}");
        }
        assert!(colors.highlights_intensity.is_finite());
        assert!(colors.shadows_intensity.is_finite());
        assert!(colors.emissive_scale.is_finite());
    }

    let skin = extract_skin_mati_from_package(&pkg, "body").expect("finite extreme skin extracts");
    let p = &skin.paint_params;
    for zone in [&p.zone_a, &p.zone_b, &p.zone_c] {
        for rgb in [zone.shadow, zone.midtone, zone.hilight] {
            assert!(
                rgb.iter().all(|c| c.is_finite() && *c >= 0.0),
                "invalid skin zone color: {rgb:?}"
            );
        }
    }
    assert!(p.shadows_intensity.is_finite() && p.shadows_intensity >= 0.0);
    assert!(p.highlights_intensity.is_finite() && p.highlights_intensity >= 0.0);

    // 2. Direct in-memory `parse_player_skin_paint_params` check with NaN / +Inf / -Inf values
    // bypassing the package reader: non-finite entries are dropped and defaults/clamps stay finite.
    let make_vec_item = |name: &str, r: f32, g: f32, b: f32| -> PropValue {
        PropValue::Struct {
            ty: "VectorParameterValue".into(),
            fields: vec![
                PropEntry::new("ParameterName", 0, PropValue::Name(name.into()), None),
                PropEntry::new(
                    "ParameterValue",
                    0,
                    PropValue::Struct {
                        ty: "LinearColor".into(),
                        fields: vec![
                            PropEntry::new("R", 0, PropValue::Float(r), None),
                            PropEntry::new("G", 0, PropValue::Float(g), None),
                            PropEntry::new("B", 0, PropValue::Float(b), None),
                            PropEntry::new("A", 0, PropValue::Float(1.0), None),
                        ],
                        start: 0,
                    },
                    None,
                ),
            ],
            start: 0,
        }
    };
    let make_scalar_item = |name: &str, val: f32| -> PropValue {
        PropValue::Struct {
            ty: "ScalarParameterValue".into(),
            fields: vec![
                PropEntry::new("ParameterName", 0, PropValue::Name(name.into()), None),
                PropEntry::new("ParameterValue", 0, PropValue::Float(val), None),
            ],
            start: 0,
        }
    };
    let in_mem_entries = vec![
        PropEntry::new(
            "VectorParameterValues",
            0,
            PropValue::Array(vec![
                make_vec_item("p_AColorMidtone", 0.25, 0.5, 0.75),
                make_vec_item("p_AColorHilight", f32::NAN, 1.0, 1.0),
                make_vec_item("p_AColorShadow", -2.0, f32::INFINITY, 0.1),
                make_vec_item("p_BColorMidtone", f32::NEG_INFINITY, 0.4, 0.8),
            ]),
            None,
        ),
        PropEntry::new(
            "ScalarParameterValues",
            0,
            PropValue::Array(vec![
                make_scalar_item("p_HighlightsIntensity", f32::NAN),
                make_scalar_item("p_ShadowsIntensity", f32::INFINITY),
            ]),
            None,
        ),
    ];
    let parsed = parse_player_skin_paint_params(&in_mem_entries)
        .expect("in-memory mixed skin params parse with finite fallback");
    for zone in [&parsed.zone_a, &parsed.zone_b, &parsed.zone_c] {
        for rgb in [zone.shadow, zone.midtone, zone.hilight] {
            assert!(
                rgb.iter().all(|c| c.is_finite() && *c >= 0.0),
                "in-memory non-finite skin color: {rgb:?}"
            );
        }
    }
    assert!(parsed.shadows_intensity.is_finite() && parsed.shadows_intensity >= 0.0);
    assert!(parsed.highlights_intensity.is_finite() && parsed.highlights_intensity >= 0.0);
    // NaN/Inf hilight & shadow on zone A fell back cleanly to finite midtone_a.
    assert_eq!(parsed.zone_a.hilight, parsed.zone_a.midtone);
    assert_eq!(parsed.zone_a.shadow, parsed.zone_a.midtone);

    // Randomized byte-mutation fuzzing of MaterialInstanceConstant payloads: zero panics.
    let mut rng = XorShift64(0xfeed_face_c0ff_ee42);
    for i in 0..80usize {
        let len = (rng.next_u64() as usize) % 192;
        let mut payload = vec![0u8; len];
        for b in &mut payload {
            *b = rng.next_u8();
        }
        let fuzz_pkg = single_export_pkg("MaterialInstanceConstant", payload);
        let _ = resolve_diffuse_texture_path_from_material(&[&fuzz_pkg], "Wave42Probe");
        let _ = resolve_creature_material_colors_from_material(&[&fuzz_pkg], "Wave42Probe");
        let _ = extract_skin_mati_from_package(&fuzz_pkg, &format!("probe_{i}"));
    }
}
