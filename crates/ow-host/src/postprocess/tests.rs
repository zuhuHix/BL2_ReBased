//! Owner: lane VP1. CPU unit tests and `#[ignore]` offscreen GPU tests for [`crate::postprocess`]:
//! `Rgba16Float` HDR target, multi-pass separable Gaussian bloom, reverse-Z SSAO, filmic tone mapping,
//! BL2 colour grading (procedural + 256x16 3D LUT), comic ink resolve, and dynamic viewport resize.

use super::*;
use crate::camera::FlyCamera;
use crate::draw::{
    Batch, BatchKey, DiffuseCandidate, DrawPlan, Instance, MaterialSlot, MeshData, SectionRange, Vertex,
    instances_world_bounds,
};
use crate::executor::block_on;
use crate::frame;
use crate::lighting::PostProcessSettings;
use crate::material::Blend;
use crate::render::{FogParams, Lighting, SceneRenderer};
use ow_assets::texture::TextureAsset;
use ow_core::DetMap;
use ow_core::units::Rotator;

/// Builds a synthetic `PF_A8R8G8B8` `TextureAsset` of dimensions `w x h` from RGBA bytes through
/// `ow_assets::texture::read_texture` (matching `AGENTS.md` rule 9).
fn synthetic_rgba_texture(w: u32, h: u32, rgba: &[u8]) -> TextureAsset {
    use ow_package::package::Package;
    use ow_package::props::NoArrayTypes;
    use ow_package::testkit::{PackageBuilder, words};

    assert_eq!(rgba.len(), (w * h * 4) as usize);
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let class = b.add_import("Core", "Class", 0, "Texture2D");
    let mut payload = words(&[0]);
    let detail = b.fname("EPixelFormat", 0);
    let value = b.fname("PF_A8R8G8B8", 0);
    payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    let byte_len = w * h * 4;
    payload.extend(words(&[1, 0, byte_len, byte_len, 0]));
    for px in rgba.chunks_exact(4) {
        // PF_A8R8G8B8 stores B, G, R, A.
        payload.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    payload.extend(words(&[w, h]));
    b.add_export(class, "Probe", payload);
    let pkg = Package::from_decoded(Default::default(), "probe".into(), b.build()).unwrap();
    ow_assets::texture::read_texture(&pkg, 1, 4, &NoArrayTypes, std::path::Path::new(".")).unwrap()
}

#[test]
fn identity_lut_256x16_maps_corners_and_midpoints_cleanly() {
    let rgba = identity_lut_256x16_rgba();
    assert_eq!(rgba.len(), (LUT_WIDTH * LUT_HEIGHT * 4) as usize);
    let sample = |r: u32, g: u32, b: u32| -> [u8; 4] {
        let x = b * 16 + r;
        let off = ((g * LUT_WIDTH + x) * 4) as usize;
        [rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]]
    };
    assert_eq!(sample(0, 0, 0), [0, 0, 0, 255]);
    assert_eq!(sample(15, 0, 0), [255, 0, 0, 255]);
    assert_eq!(sample(0, 15, 0), [0, 255, 0, 255]);
    assert_eq!(sample(0, 0, 15), [0, 0, 255, 255]);
    assert_eq!(sample(15, 15, 15), [255, 255, 255, 255]);
    assert_eq!(sample(8, 8, 8), [136, 136, 136, 255]);
}

#[test]
fn extract_lut_validates_exact_256x16_dimensions() {
    let good = synthetic_rgba_texture(LUT_WIDTH, LUT_HEIGHT, &identity_lut_256x16_rgba());
    assert!(extract_lut_256x16_rgba(&good).is_some());

    let wrong = synthetic_rgba_texture(64, 64, &vec![255u8; 64 * 64 * 4]);
    assert!(extract_lut_256x16_rgba(&wrong).is_none());
}

#[test]
fn post_process_config_clamps_and_packs_uniform_bytes() {
    let default_cfg = PostProcessConfig::default();
    assert!(!default_cfg.hdr_enabled);
    assert_eq!(default_cfg.effective_bloom_scale(), 0.0);

    let mut s = PostProcessSettings::default();
    s.bloom_scale = 0.5;
    s.bloom_threshold = 0.05; // clamped up to MIN_EFFECTIVE_BLOOM_THRESHOLD
    s.tonemapper_scale = 1.5;
    s.desaturation = 0.25;
    s.shadows = [0.025, 0.025, 0.025];
    s.mid_tones = [1.1, 1.0, 1.0];
    let hdr_cfg = PostProcessConfig::hdr(s);
    assert!(hdr_cfg.hdr_enabled);
    assert!((hdr_cfg.effective_bloom_scale() - 0.5).abs() < 1e-6);
    assert_eq!(hdr_cfg.effective_bloom_threshold(), MIN_EFFECTIVE_BLOOM_THRESHOLD);
    assert!((hdr_cfg.effective_hdr_exposure() - DEFAULT_HDR_EXPOSURE_GAIN).abs() < 1e-5);

    let bloom_bytes = pack_bloom_params((1280, 720), f32::NAN, -1.0, [0.0, 0.0], f32::INFINITY, 0.0);
    assert_eq!(bloom_bytes.len(), BLOOM_PARAMS_BYTES as usize);
    for chunk in bloom_bytes.chunks_exact(4) {
        let v = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        assert!(v.is_finite(), "packed bloom uniform must stay finite: {v}");
    }

    let resolve_bytes = pack_resolve_params((1280, 720), 10.0, &hdr_cfg, true);
    assert_eq!(resolve_bytes.len(), RESOLVE_PARAMS_BYTES as usize);
    let read_f = |idx: usize| {
        f32::from_le_bytes(resolve_bytes[idx * 4..idx * 4 + 4].try_into().unwrap())
    };
    assert_eq!(read_f(0), 1280.0);
    assert_eq!(read_f(1), 720.0);
    assert_eq!(read_f(4), 1.0); // hdr_enabled
    assert_eq!(read_f(5), 1.0); // use_lut
    assert!((read_f(13) - 0.25).abs() < 1e-6); // desaturation
    // Row 7: ink_proj_weights (inv_fx, inv_fy, normal_weight, detail_weight)
    assert!(read_f(28) > 0.0 && read_f(29) > 0.0, "default ink projection extents must be positive");
    assert_eq!(read_f(30), crate::ink::DEFAULT_NORMAL_INK_WEIGHT);
    assert_eq!(read_f(31), crate::ink::DEFAULT_DETAIL_INK_WEIGHT);

    let proj = frame::perspective_reverse_z_infinite(60.0, 16.0 / 9.0, 12.0).unwrap();
    let view = frame::view_matrix([10.0, -20.0, 30.0], Rotator::default()).unwrap();
    let vp = proj.mul(&view);
    let ink_p = InkParams::from_view_proj(1920, 1080, &vp, 10.0, 0.85);
    let with_ink_bytes = pack_resolve_params_with_ink(ink_p, &hdr_cfg, false);
    let read_i = |idx: usize| {
        f32::from_le_bytes(with_ink_bytes[idx * 4..idx * 4 + 4].try_into().unwrap())
    };
    assert!((read_i(2) - 12.0).abs() < 1e-4, "near_plane from view_proj");
    assert!((read_i(3) - 0.85).abs() < 1e-6, "ink_strength");
    assert!((read_i(28) - ink_p.inv_fx).abs() < 1e-6, "inv_fx");
    assert!((read_i(29) - ink_p.inv_fy).abs() < 1e-6, "inv_fy");
}

type Errors = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

fn headless() -> Option<(wgpu::Device, wgpu::Queue, Errors)> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .ok()
    .or_else(|| {
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            force_fallback_adapter: true,
            ..Default::default()
        }))
        .ok()
    })?;
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
    let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = std::sync::Arc::clone(&errors);
    device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));
    Some((device, queue, errors))
}

fn quad_mesh(x: f32, y0: f32, y1: f32, z0: f32, z1: f32) -> MeshData {
    let normal = [-1.0, 0.0, 0.0];
    let vertices = vec![
        Vertex { position: [x, y0, z0], normal, uv: [0.0, 0.0], lightmap_uv: [0.0, 0.0] },
        Vertex { position: [x, y1, z0], normal, uv: [1.0, 0.0], lightmap_uv: [1.0, 0.0] },
        Vertex { position: [x, y1, z1], normal, uv: [1.0, 1.0], lightmap_uv: [1.0, 1.0] },
        Vertex { position: [x, y0, z1], normal, uv: [0.0, 1.0], lightmap_uv: [0.0, 1.0] },
    ];
    MeshData {
        path: "Meshes.Quad".into(),
        vertices,
        indices: vec![0, 1, 2, 0, 2, 3],
        sections: vec![SectionRange {
            first_index: 0,
            index_count: 6,
        }],
        lightmap_uvs: true,
    }
}

fn solid_rgba_texture(rgba: [u8; 4]) -> TextureAsset {
    synthetic_rgba_texture(4, 4, &rgba.repeat(16))
}

fn make_plan_with_meshes(meshes: Vec<(MeshData, MaterialSlot)>) -> DrawPlan {
    let mut plan_meshes = Vec::new();
    let mut slots = Vec::new();
    let mut batches = Vec::new();
    let identity_affine = frame::Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0; 3])
        .affine()
        .unwrap();
    for (i, (mesh, slot)) in meshes.into_iter().enumerate() {
        let instances = vec![Instance::new(&identity_affine)];
        let bounds = instances_world_bounds(mesh.local_bounds(), &instances);
        batches.push(Batch {
            key: BatchKey {
                mesh: i as u32,
                section: 0,
                material: Some(i as u32),
                lighting: None,
                two_sided: true,
                mirrored: false,
            },
            instances,
            bounds,
        });
        plan_meshes.push(mesh);
        slots.push(slot);
    }
    DrawPlan {
        meshes: plan_meshes,
        slots,
        lightings: Vec::new(),
        batches,
        dynamic_placements: DetMap::new(),
        stats: Default::default(),
    }
}

fn slot_emissive(emissive: [f32; 3], diffuse_tex: &str) -> MaterialSlot {
    MaterialSlot {
        path: "Mats.Emissive".into(),
        diffuse: vec![DiffuseCandidate {
            path: diffuse_tex.into(),
            priority: 100,
            stub: false,
        }],
        constant: None,
        blend: Blend::Opaque,
        unlit: false,
        clip: crate::material::DEFAULT_CLIP,
        sky: None,
        normal_candidates: Vec::new(),
        emissive_candidates: Vec::new(),
        specular_candidates: Vec::new(),
        diffuse_tint: [1.0, 1.0, 1.0],
        emissive_color: emissive,
        specular_color: crate::material::DEFAULT_DIELECTRIC_SPECULAR_COLOR,
        specular_power: crate::material::DEFAULT_SPECULAR_POWER,
        snow_overlay: [0.0; 4],
        extra: None,
    }
}

fn swap_rb_lut_256x16_rgba() -> Vec<u8> {
    let mut out = vec![0u8; (LUT_WIDTH * LUT_HEIGHT * 4) as usize];
    for g in 0..16u32 {
        let gb = ((g * 255 + 7) / 15) as u8;
        for b in 0..16u32 {
            let bb = ((b * 255 + 7) / 15) as u8;
            for r in 0..16u32 {
                let rb = ((r * 255 + 7) / 15) as u8;
                let x = b * 16 + r;
                let off = ((g * LUT_WIDTH + x) * 4) as usize;
                // Swap R and B channels so red input becomes blue output.
                out[off] = bb;
                out[off + 1] = gb;
                out[off + 2] = rb;
                out[off + 3] = 255;
            }
        }
    }
    out
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn hdr_bloom_ssao_tonemap_lut_and_resize_render_with_zero_wgpu_errors() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let camera = FlyCamera::at([0.0; 3], Rotator::default());
    let dark = Lighting {
        sun_direction: [-1.0, 0.0, 0.0],
        sun: [0.0; 3],
        sky_upper: [0.0; 3],
        sky_lower: [0.0; 3],
        exposure: 1.0,
        fog: FogParams::disabled(),
    };

    // 1) HDR emissive bloom test: a small bright red emissive quad (emissive = [4.0, 0.0, 0.0]) in front
    //    of a large black backdrop quad. With bloom enabled, pixels outside the small quad glow warm red;
    //    with bloom disabled, they stay black!
    let plan = make_plan_with_meshes(vec![
        (quad_mesh(250.0, -300.0, 300.0, -300.0, 300.0), slot_emissive([0.0; 3], "Tex.Black")),
        (quad_mesh(200.0, -25.0, 25.0, -25.0, 25.0), slot_emissive([4.0, 0.0, 0.0], "Tex.Black")),
    ]);
    let mut src = |_: &str| Ok(solid_rgba_texture([0, 0, 0, 255]));
    let mut r = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan,
        dark,
        &mut src,
    )
    .unwrap();
    assert_eq!(r.scene_color_format(), SCENE_HDR_FORMAT);
    r.set_ink_outlines(false);

    let mut pp = PostProcessSettings::default();
    pp.enable_bloom = true;
    pp.bloom_scale = 1.0;
    pp.bloom_threshold = 1.0;
    r.set_post_process(&device, &queue, pp.clone(), None);
    let vp64 = camera.view_projection(64, 64).unwrap();
    let img_bloom = r.capture(&device, &queue, (64, 64), &vp64, [0.0; 3]).unwrap();

    pp.enable_bloom = false;
    r.set_post_process(&device, &queue, pp.clone(), None);
    let img_nobloom = r.capture(&device, &queue, (64, 64), &vp64, [0.0; 3]).unwrap();

    let px = |buf: &[u8], w: usize, x: usize, y: usize| -> [u8; 4] {
        let off = (y * w + x) * 4;
        [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]
    };
    // Center pixel is on the bright red emissive quad; pixel (18, 32) is on the black backdrop beside it.
    let center_bloom = px(&img_bloom, 64, 32, 32);
    assert!(center_bloom[0] > 200, "HDR emissive center must be bright red: {center_bloom:?}");
    let halo_with = px(&img_bloom, 64, 18, 32);
    let halo_without = px(&img_nobloom, 64, 18, 32);
    assert_eq!(halo_without[..3], [0, 0, 0], "backdrop without bloom must stay black: {halo_without:?}");
    assert!(
        halo_with[0] > 20 && halo_with[0] > halo_with[2],
        "HDR bloom must create a warm red halo around >1.0 emissive: {halo_with:?}"
    );

    // 2) Desaturation grading test: Scene_Desaturation = 1.0 neutralizes saturated red to grey.
    pp.desaturation = 1.0;
    r.set_post_process(&device, &queue, pp.clone(), None);
    let img_desat = r.capture(&device, &queue, (64, 64), &vp64, [0.0; 3]).unwrap();
    let center_desat = px(&img_desat, 64, 32, 32);
    assert!(
        center_desat[0].abs_diff(center_desat[1]) <= 3 && center_desat[1].abs_diff(center_desat[2]) <= 3,
        "full desaturation should produce neutral grey: {center_desat:?}"
    );

    // 3) 256x16 3D LUT test: channel-swapping LUT turns bright red quad into bright blue!
    pp.desaturation = 0.0;
    let lut_asset = synthetic_rgba_texture(LUT_WIDTH, LUT_HEIGHT, &swap_rb_lut_256x16_rgba());
    r.set_post_process(&device, &queue, pp.clone(), Some(&lut_asset));
    assert!(r.post_process_mut().has_lut());
    let img_lut = r.capture(&device, &queue, (64, 64), &vp64, [0.0; 3]).unwrap();
    let center_lut = px(&img_lut, 64, 32, 32);
    assert!(
        center_lut[2] > 180 && center_lut[0] < 35,
        "256x16 R<->B swap LUT should turn red quad blue: {center_lut:?}"
    );

    // 4) Dynamic viewport resize test across non-square & odd dimensions with full HDR + Bloom + SSAO + LUT + Ink.
    pp.enable_bloom = true;
    r.set_ink_outlines(true);
    r.set_post_process(&device, &queue, pp, Some(&lut_asset));
    for (w, h) in [(96u32, 48u32), (41, 79), (128, 72), (16, 16)] {
        let vp = camera.view_projection(w, h).unwrap();
        let bytes = r.capture(&device, &queue, (w, h), &vp, [0.0; 3]).unwrap();
        assert_eq!(bytes.len(), (w * h * 4) as usize);
    }

    // 5) Reverse-Z SSAO concave crevice darkening vs flat plane (zero sky artifacts):
    //    Back wall at x = 220 with two flanking side wings protruding forward at x = 185 (y < -4 and y > +4),
    //    forming a narrow concave slot at center (y in [-4, 4])!
    let crevice_plan = make_plan_with_meshes(vec![
        (quad_mesh(220.0, -140.0, 140.0, -140.0, 140.0), slot_emissive([0.6, 0.6, 0.6], "Tex.Black")),
        (quad_mesh(185.0, -140.0, -6.0, -140.0, 140.0), slot_emissive([0.6, 0.6, 0.6], "Tex.Black")),
        (quad_mesh(185.0, 6.0, 140.0, -140.0, 140.0), slot_emissive([0.6, 0.6, 0.6], "Tex.Black")),
    ]);
    let mut r_ao = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &crevice_plan,
        dark,
        &mut src,
    )
    .unwrap();
    r_ao.set_ink_outlines(false);
    let mut ao_pp = PostProcessSettings::default();
    ao_pp.enable_bloom = false;
    r_ao.set_post_process(&device, &queue, ao_pp, None);

    r_ao.post_process_mut().config_mut().ssao_strength = 0.0;
    let no_ao = r_ao.capture(&device, &queue, (64, 64), &vp64, [0.0; 3]).unwrap();

    r_ao.post_process_mut().config_mut().ssao_strength = 0.36;
    let with_ao = r_ao.capture(&device, &queue, (64, 64), &vp64, [0.0; 3]).unwrap();

    let crevice_no_ao = px(&no_ao, 64, 32, 32);
    let crevice_with_ao = px(&with_ao, 64, 32, 32);
    assert!(
        crevice_with_ao[0] + 5 < crevice_no_ao[0],
        "reverse-Z SSAO must darken concave crevice pixel: with_ao={crevice_with_ao:?}, no_ao={crevice_no_ao:?}"
    );
    // Flat protruding wing well away from the crevice should stay essentially unoccluded.
    let flat_no_ao = px(&no_ao, 64, 12, 32);
    let flat_with_ao = px(&with_ao, 64, 12, 32);
    assert!(
        flat_no_ao[0].abs_diff(flat_with_ao[0]) <= 2,
        "flat plane should stay free of SSAO self-occlusion: with_ao={flat_with_ao:?}, no_ao={flat_no_ao:?}"
    );

    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
fn sanctuary_dark_shadow_radiance_stays_visible_monotonic_and_hdr_rolls_off() {
    let mut s = PostProcessSettings::default();
    s.shadows = [0.025, 0.025, 0.025];
    s.mid_tones = [1.1, 1.0, 1.0];
    s.high_lights = [1.0, 1.0, 1.0];
    s.tonemapper_scale = 1.5;
    s.desaturation = 0.0;
    let cfg = PostProcessConfig::hdr(s);

    // Dark shadow linear radiances (including 0.005 and 0.015) must stay clearly visible (> 0.0)
    // instead of clipping to pure black under Sanctuary's Scene_Shadows = 0.025.
    let out_0005 = eval_tonemap_and_grade_rgb([0.0005; 3], &cfg);
    let out_005 = eval_tonemap_and_grade_rgb([0.005; 3], &cfg);
    let out_015 = eval_tonemap_and_grade_rgb([0.015; 3], &cfg);
    let out_150 = eval_tonemap_and_grade_rgb([1.5; 3], &cfg);
    let out_300 = eval_tonemap_and_grade_rgb([3.0; 3], &cfg);

    for c in 0..3 {
        assert!(
            out_0005[c] > 0.0001,
            "very dark shadow 0.0005 must remain > 0 on ch {c}: {out_0005:?}"
        );
        assert!(
            out_005[c] > 0.002,
            "dark shadow 0.005 must remain clearly visible on ch {c}: {out_005:?}"
        );
        assert!(
            out_015[c] > out_005[c] * 2.0,
            "shadow 0.015 must lift smoothly above 0.005 on ch {c}: {out_005:?} -> {out_015:?}"
        );
        assert!(
            out_150[c] > 0.70 && out_150[c] < 1.0,
            "sunlit HDR 1.5 must roll off smoothly below 1.0 on ch {c}: {out_150:?}"
        );
        assert!(
            out_300[c] > out_150[c] && out_300[c] < 1.0,
            "bright HDR 3.0 must stay strictly above 1.5 and below 1.0 on ch {c}: {out_300:?}"
        );
    }
    // UE3 Scene_MidTones is the direct gamma exponent (`pow(srgb, mid_tones)`): values > 1.0 deepen
    // that channel (Sanctuary `[1.1, 1.0, 1.0]` deepens red slightly vs G/B), while values < 1.0
    // lift that channel (e.g. Glacial_P `[1.0, 1.0, 0.8]` boosts arctic blue midtones).
    assert!(out_015[0] < out_015[1] && (out_015[1] - out_015[2]).abs() < 1e-6);

    // Strict monotonicity across 0.0..=4.0 linear radiance on every channel.
    let mut prev = eval_tonemap_and_grade_rgb([0.0; 3], &cfg);
    assert_eq!(prev, [0.0; 3]);
    for step in 1..=400 {
        let x = if step <= 100 {
            step as f32 * 0.0005 // dense sampling through the dark toe [0.0005..0.05]
        } else {
            0.05 + (step - 100) as f32 * (3.95 / 300.0)
        };
        let cur = eval_tonemap_and_grade_rgb([x; 3], &cfg);
        for c in 0..3 {
            assert!(
                cur[c] > prev[c],
                "curve must stay strictly monotonic at x={x} ch={c}: prev={} cur={}",
                prev[c],
                cur[c]
            );
        }
        prev = cur;
    }
}

#[test]
fn pack_ssao_params_and_resolve_shader_use_half_res_bilateral_ssao() {
    let bytes = pack_ssao_params((1920, 1080), (960, 540), 10.0, DEFAULT_SSAO_STRENGTH);
    assert_eq!(bytes.len(), SSAO_PARAMS_BYTES as usize);
    let read_f = |idx: usize| f32::from_le_bytes(bytes[idx * 4..idx * 4 + 4].try_into().unwrap());
    assert_eq!(read_f(0), 1920.0);
    assert_eq!(read_f(1), 1080.0);
    assert_eq!(read_f(2), 10.0);
    assert!((read_f(3) - DEFAULT_SSAO_STRENGTH).abs() < 1e-6);
    assert_eq!(read_f(4), 960.0);
    assert_eq!(read_f(5), 540.0);

    // Non-finite / zero inputs sanitize cleanly.
    let bad = pack_ssao_params((0, 0), (0, 0), f32::NAN, f32::INFINITY);
    for chunk in bad.chunks_exact(4) {
        let v = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        assert!(v.is_finite(), "packed ssao uniform must stay finite: {v}");
    }

    assert!(SSAO_SHADER.contains("fn fs_ssao_half"));
    let resolve = resolve_shader_wgsl();
    assert!(resolve.contains("fn sample_ssao_bilateral"));
    assert!(resolve.contains("var ssao_tex: texture_2d<f32>"));
    assert!(
        !resolve.contains("fn compute_reverse_z_ssao"),
        "full-res inline SSAO must stay out of fs_resolve"
    );
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn sanctuary_shadow_lift_and_half_res_ssao_render_cleanly_across_sizes() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let camera = FlyCamera::at([0.0; 3], Rotator::default());
    let dark = Lighting {
        sun_direction: [-1.0, 0.0, 0.0],
        sun: [0.0; 3],
        sky_upper: [0.0; 3],
        sky_lower: [0.0; 3],
        exposure: 1.0,
        fog: FogParams::disabled(),
    };
    let mut src = |_: &str| Ok(solid_rgba_texture([0, 0, 0, 255]));

    // Sanctuary's decoded PostProcessSettings (Scene_Shadows = 0.025, mid_tones = [1.1, 1.0, 1.0],
    // tonemapper_scale = 1.5, bloom disabled so radiance reads cleanly per quad).
    let mut pp = PostProcessSettings::default();
    pp.enable_bloom = false;
    pp.shadows = [0.025, 0.025, 0.025];
    pp.mid_tones = [1.1, 1.0, 1.0];
    pp.high_lights = [1.0, 1.0, 1.0];
    pp.tonemapper_scale = 1.5;
    pp.desaturation = 0.0;

    let (px_005, px_015, px_150, px_300) = {
        let mut capture_center = |radiance: f32| -> [u8; 4] {
            let plan = make_plan_with_meshes(vec![(
                quad_mesh(200.0, -200.0, 200.0, -200.0, 200.0),
                slot_emissive([radiance; 3], "Tex.Black"),
            )]);
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                dark,
                &mut src,
            )
            .unwrap();
            r.set_ink_outlines(false);
            r.set_post_process(&device, &queue, pp.clone(), None);
            let vp = camera.view_projection(32, 32).unwrap();
            let img = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();
            let off = (16 * 32 + 16) * 4;
            [img[off], img[off + 1], img[off + 2], img[off + 3]]
        };
        (
            capture_center(0.005),
            capture_center(0.015),
            capture_center(1.5),
            capture_center(3.0),
        )
    };

    let px_005 = px_005;
    let px_015 = px_015;
    let px_150 = px_150;
    let px_300 = px_300;
    eprintln!(
        "Sanctuary shadow-lift GPU readback (sRGB8): 0.005={px_005:?}, 0.015={px_015:?}, 1.5={px_150:?}, 3.0={px_300:?}"
    );

    // Hardware Rgba8UnormSrgb uses the exact piecewise sRGB transfer function; compare against the CPU mirror.
    let linear_to_srgb_u8 = |l: f32| -> u8 {
        let v = l.clamp(0.0, 1.0);
        let s = if v <= 0.0031308 {
            v * 12.92
        } else {
            1.055 * ow_core::num::pow_f32(v, 1.0 / 2.4) - 0.055
        };
        (s * 255.0 + 0.5) as u8
    };
    let cpu_cfg = PostProcessConfig::hdr(pp.clone());
    for (label, raw_emissive, gpu_px) in [
        ("0.005", 0.005f32, px_005),
        ("0.015", 0.015, px_015),
        ("1.5", 1.5, px_150),
        ("3.0", 3.0, px_300),
    ] {
        // Account for SceneRenderer's soft emissive rolloff `raw / (1 + 0.25 * raw)` before HDR resolve.
        let scene_lin = raw_emissive / (1.0 + raw_emissive * 0.25);
        let cpu_lin = eval_tonemap_and_grade_rgb([scene_lin; 3], &cpu_cfg);
        for ch in 0..3 {
            let expected = linear_to_srgb_u8(cpu_lin[ch]);
            assert!(
                gpu_px[ch].abs_diff(expected) <= 2,
                "GPU readback must match CPU shadow-lift mirror for {label} ch {ch}: gpu={} expected={expected}",
                gpu_px[ch]
            );
        }
    }

    // Dark shadow pixels must remain clearly visible (> 0) and strictly monotonic on GPU!
    for ch in 0..3 {
        assert!(
            px_005[ch] >= 10,
            "GPU dark shadow 0.005 must stay clearly visible on ch {ch}: {px_005:?}"
        );
        assert!(
            px_015[ch] > px_005[ch] + 8,
            "GPU shadow 0.015 must stay cleanly above 0.005 on ch {ch}: {px_005:?} -> {px_015:?}"
        );
        assert!(
            px_150[ch] > 220 && px_150[ch] < 255,
            "GPU sunlit HDR 1.5 must tone-map smoothly below 255 on ch {ch}: {px_150:?}"
        );
        assert!(
            px_300[ch] >= px_150[ch] && px_300[ch] <= 254,
            "GPU bright HDR 3.0 must roll off smoothly below 1.0 on ch {ch}: {px_150:?} -> {px_300:?}"
        );
    }

    // Exercise half-res SSAO + bilateral upsample + shared-stencil ink across extreme, odd, and HD sizes.
    let resize_plan = make_plan_with_meshes(vec![
        (quad_mesh(220.0, -140.0, 140.0, -140.0, 140.0), slot_emissive([0.005; 3], "Tex.Black")),
        (quad_mesh(185.0, -140.0, -6.0, -140.0, 140.0), slot_emissive([0.005; 3], "Tex.Black")),
        (quad_mesh(185.0, 6.0, 140.0, -140.0, 140.0), slot_emissive([0.005; 3], "Tex.Black")),
    ]);
    let mut r_sizes = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &resize_plan,
        dark,
        &mut src,
    )
    .unwrap();
    let mut full_pp = pp;
    full_pp.enable_bloom = true;
    r_sizes.set_ink_outlines(true);
    r_sizes.set_post_process(&device, &queue, full_pp, None);

    // Dark recessed crevice with full SSAO enabled (no ink) must NOT crush to black!
    let vp64 = camera.view_projection(64, 64).unwrap();
    r_sizes.set_ink_outlines(false);
    let dark_crevice = r_sizes.capture(&device, &queue, (64, 64), &vp64, [0.0; 3]).unwrap();
    let dc_off = (32 * 64 + 32) * 4;
    let dc_px = [
        dark_crevice[dc_off],
        dark_crevice[dc_off + 1],
        dark_crevice[dc_off + 2],
    ];
    eprintln!("Sanctuary dark recessed crevice (0.005 + SSAO, no ink) GPU readback: {dc_px:?}");
    assert!(
        dc_px[0] >= 12 && dc_px[1] >= 10 && dc_px[2] >= 10,
        "dark recessed crevice with SSAO must stay legible, never pure black: {dc_px:?}"
    );

    // Re-enable ink for odd / degenerate / HD targets with zero wgpu validation errors.
    r_sizes.set_ink_outlines(true);
    for (w, h) in [(1u32, 1u32), (63, 65), (1280, 720), (1920, 1080)] {
        let vp = camera.view_projection(w, h).unwrap();
        let bytes = r_sizes.capture(&device, &queue, (w, h), &vp, [0.0; 3]).unwrap();
        assert_eq!(bytes.len(), (w * h * 4) as usize);
    }

    // Also verify SSAO-skip path (`ssao_strength == 0.0` and `hdr_enabled == false`) has zero wgpu errors.
    r_sizes.post_process_mut().config_mut().ssao_strength = 0.0;
    let _ = r_sizes.capture(&device, &queue, (63, 65), &camera.view_projection(63, 65).unwrap(), [0.0; 3]).unwrap();
    r_sizes.set_hdr_post_process(false);
    let _ = r_sizes.capture(&device, &queue, (63, 65), &camera.view_projection(63, 65).unwrap(), [0.0; 3]).unwrap();

    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
fn scene_colorize_packs_clamps_and_multiplies_grade_with_unit_identity() {
    let read_word = |bytes: &[u8], idx: usize| -> f32 {
        f32::from_le_bytes(bytes[idx * 4..idx * 4 + 4].try_into().unwrap())
    };

    // Identity [1.0, 1.0, 1.0] packs into shadows.w (19), mid_tones.w (23), high_lights.w (27).
    let base_cfg = PostProcessConfig::hdr(PostProcessSettings::default());
    let base_bytes = pack_resolve_params((1280, 720), 10.0, &base_cfg, false);
    assert_eq!(read_word(&base_bytes, 19), 1.0);
    assert_eq!(read_word(&base_bytes, 23), 1.0);
    assert_eq!(read_word(&base_bytes, 27), 1.0);
    let base_rgb = eval_tonemap_and_grade_rgb([0.5, 0.5, 0.5], &base_cfg);

    // Cool glacial tint [0.85, 1.0, 1.15] multiplies graded output cleanly (R < G < B).
    let mut cool = PostProcessSettings::default();
    cool.colorize = [0.85, 1.0, 1.15];
    let cool_cfg = PostProcessConfig::hdr(cool);
    let cool_bytes = pack_resolve_params((1280, 720), 10.0, &cool_cfg, false);
    assert!((read_word(&cool_bytes, 19) - 0.85).abs() < 1e-6);
    assert!((read_word(&cool_bytes, 23) - 1.0).abs() < 1e-6);
    assert!((read_word(&cool_bytes, 27) - 1.15).abs() < 1e-6);
    let cool_rgb = eval_tonemap_and_grade_rgb([0.5, 0.5, 0.5], &cool_cfg);
    assert!((cool_rgb[1] - base_rgb[1]).abs() < 1e-6, "green=1.0 must stay identical");
    assert!(cool_rgb[0] < cool_rgb[1] && cool_rgb[2] > cool_rgb[1], "{cool_rgb:?}");

    // Out-of-range and NaN Scene_Colorize clamps strictly to [0.5..=1.5] (NaN -> 1.0).
    let mut bad = PostProcessSettings::default();
    bad.colorize = [0.05, f32::NAN, 4.0];
    let bad_cfg = PostProcessConfig::hdr(bad);
    let bad_bytes = pack_resolve_params((1280, 720), 10.0, &bad_cfg, false);
    assert_eq!(read_word(&bad_bytes, 19), 0.5);
    assert_eq!(read_word(&bad_bytes, 23), 1.0);
    assert_eq!(read_word(&bad_bytes, 27), 1.5);
}

#[test]
fn scene_mid_tones_follows_ue3_gamma_exponent_and_ink_fog_density_packs_cleanly() {
    let read_word = |bytes: &[u8], idx: usize| -> f32 {
        f32::from_le_bytes(bytes[idx * 4..idx * 4 + 4].try_into().unwrap())
    };

    // UE3 Scene_MidTones applies pow(srgb, mid_tones): values < 1.0 brighten that channel.
    let base_cfg = PostProcessConfig::hdr(PostProcessSettings::default());
    let base_rgb = eval_tonemap_and_grade_rgb([0.35, 0.35, 0.35], &base_cfg);

    let mut cool = PostProcessSettings::default();
    cool.mid_tones = [1.0, 1.0, 0.8];
    let mut cool_cfg = PostProcessConfig::hdr(cool);
    let cool_rgb = eval_tonemap_and_grade_rgb([0.35, 0.35, 0.35], &cool_cfg);
    assert!((cool_rgb[0] - base_rgb[0]).abs() < 1e-6);
    assert!((cool_rgb[1] - base_rgb[1]).abs() < 1e-6);
    assert!(
        cool_rgb[2] > base_rgb[2] + 0.02,
        "mid_tones.b < 1.0 must brighten blue midtones: base={base_rgb:?}, cool={cool_rgb:?}"
    );

    // ink_fog_density packs into grade_params.w (word 15) and sanitizes non-finite/negative to 0.
    cool_cfg.ink_fog_density = 0.00025;
    let bytes = pack_resolve_params((1280, 720), 10.0, &cool_cfg, false);
    assert!((read_word(&bytes, 15) - 0.00025).abs() < 1e-7);

    cool_cfg.ink_fog_density = f32::NAN;
    let bad_bytes = pack_resolve_params((1280, 720), 10.0, &cool_cfg, false);
    assert_eq!(read_word(&bad_bytes, 15), 0.0);

    cool_cfg.ink_fog_density = 0.5;
    let clamped_bytes = pack_resolve_params((1280, 720), 10.0, &cool_cfg, false);
    assert_eq!(read_word(&clamped_bytes, 15), 0.01);
}
