//! Wave 9B #2 E2E tests: cooked volumetric sun light shafts (`Engine.LightShafts` /
//! `Engine.LightShaftComponent` / directional light `bEnableLightShafts` / `bRenderLightShafts`)
//! extraction, sanitization, screen-space projection, and headless GPU crepuscular god-ray pass.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ow_core::units::Rotator;
use ow_core::{PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_host::executor::block_on;
use ow_host::frame::{Mat4, perspective_reverse_z_infinite, view_matrix};
use ow_host::lighting::{
    DEFAULT_LIGHT_SHAFT_OCCLUSION_DEPTH_RANGE, DEFAULT_LIGHT_SHAFT_OCCLUSION_MASK_DARKNESS,
    DEFAULT_LIGHT_SHAFT_RADIAL_BLUR_PERCENT, LightShaftSettings, MAX_LIGHT_SHAFT_BLOOM_SCALE,
    MAX_LIGHT_SHAFT_OCCLUSION_DEPTH_RANGE, PostProcessSettings, SceneLights, linear_color,
};
use ow_host::postprocess::{
    LightShaftParams, PostProcessConfig, PostProcessPass, ResolveParams, SCENE_HDR_FORMAT,
    pack_light_shaft_params, pack_resolve_params, project_sun_direction_to_screen,
};
use ow_host::render::DEPTH_FORMAT;
use ow_host::scene::{Scene, SceneAssets, SceneLevel};
use ow_object::heap::ObjectSpace;
use ow_object::prefix::PropertyPrefix;
use ow_package::testkit::{PackageBuilder, container};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new(label: &str) -> Self {
        let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ow-wave9-light-shafts-{}-{}-{}",
            std::process::id(),
            seq,
            label
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");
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

fn read_word(bytes: &[u8], idx: usize) -> f32 {
    f32::from_le_bytes(
        bytes[idx * 4..idx * 4 + 4]
            .try_into()
            .expect("4-byte float word"),
    )
}

fn color_bytes(r: u8, g: u8, b: u8, a: u8) -> [u8; 4] {
    // UE3 FColor memory layout: B, G, R, A.
    [b, g, r, a]
}

fn rotator_bytes(pitch: i32, yaw: i32, roll: i32) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[0..4].copy_from_slice(&pitch.to_le_bytes());
    out[4..8].copy_from_slice(&yaw.to_le_bytes());
    out[8..12].copy_from_slice(&roll.to_le_bytes());
    out
}

fn load_synthetic_scene_lights(dir: &Path, pkg_stem: &str, bytes: &[u8]) -> SceneLights {
    let upk_path = dir.join(format!("{pkg_stem}.upk"));
    fs::write(&upk_path, bytes).expect("write synthetic upk");
    let mut defs = DefStore::open(
        dir.to_path_buf(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("open DefStore");
    let pkg_name = PackageName::parse(pkg_stem).expect("parse pkg name");
    let pkg_id = defs.code_mut().1.load(&pkg_name).expect("load synthetic pkg");
    let mut scene = Scene::empty(pkg_stem, SceneAssets::new(dir));
    scene.levels.push(SceneLevel {
        name: pkg_stem.into(),
        package: pkg_id,
    });
    let mut space = ObjectSpace::new();
    SceneLights::read(&mut defs, &mut space, &scene)
}

fn request_headless_device() -> Option<(wgpu::Device, wgpu::Queue)> {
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
    block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
}

fn readback_rgba8(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    w: u32,
    h: u32,
) -> Vec<u8> {
    let unpadded = w * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded = unpadded.div_ceil(align) * align;
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wave9 light shafts readback"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave9 light shafts readback enc"),
    });
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([enc.finish()]);
    let slice = buf.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().expect("map recv").expect("map ok");
    let mapped = slice.get_mapped_range().expect("mapped range");
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for row in 0..h as usize {
        let start = row * padded as usize;
        out.extend_from_slice(&mapped[start..start + unpadded as usize]);
    }
    drop(mapped);
    buf.unmap();
    out
}

fn find_bl2_cooked_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for env_key in [
        "OW_COOKED_DIR",
        "BL2_COOKED",
        "OW_BL2_ROOT",
        "BL2_GAME_DIR",
        "OW_GAME_DIR",
        "OPENWILLOW_BL2",
        "BL2_ROOT",
    ] {
        if let Some(v) = std::env::var_os(env_key) {
            candidates.push(PathBuf::from(v));
        }
    }
    candidates.extend([
        PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
        PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
        PathBuf::from(r"E:\SteamLibrary\steamapps\common\Borderlands 2"),
        PathBuf::from(r"G:\SteamLibrary\steamapps\common\Borderlands 2"),
    ]);
    for root in candidates {
        let cooked = if root
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("CookedPCConsole"))
        {
            root
        } else {
            root.join("WillowGame").join("CookedPCConsole")
        };
        if cooked.join("Startup.upk").is_file() && cooked.join("Glacial_Light.upk").is_file() {
            return Some(cooked);
        }
    }
    None
}

// =================================================================================================
// 1. Synthetic LightShaftComponent & Directional Light Decode + Sanitization Tests
// =================================================================================================

#[test]
fn synthetic_light_shaft_component_and_directional_fallback_decode() {
    // 1a. Synthetic Engine.LightShafts + Engine.LightShaftComponent decode.
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
    let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
    let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
    let cls_shafts = b.add_import("Core", "Class", pkg_engine, "LightShafts");
    let cls_shaft_comp = b.add_import("Core", "Class", pkg_engine, "LightShaftComponent");

    let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
    let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
    b.set_outer(pers, world);

    let mut comp_pay = vec![0u8; PropertyPrefix::Component.bytes()];
    comp_pay.extend(b.float_tag("OcclusionDepthRange", 10_000.0));
    comp_pay.extend(b.float_tag("BloomScale", 1.2));
    comp_pay.extend(b.struct_tag("BloomTint", "Color", &color_bytes(255, 143, 117, 255)));
    comp_pay.extend(b.float_tag("RadialBlurPercent", 90.0));
    comp_pay.extend(b.float_tag("OcclusionMaskDarkness", 0.35));
    comp_pay.extend(b.none());
    let comp = b.add_export(cls_shaft_comp, "LightShaftComponent_0", comp_pay);

    let mut actor_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    actor_pay.extend(b.object_tag("LightComponent", comp));
    actor_pay.extend(b.struct_tag(
        "Rotation",
        "Rotator",
        &rotator_bytes(-6474, 24809, 21295),
    ));
    actor_pay.extend(b.none());
    let actor = b.add_export(cls_shafts, "LightShafts_0", actor_pay);
    b.set_outer(actor, pers);
    b.set_outer(comp, actor);

    let dir = ScratchDir::new("synth-shaft-comp");
    let lights = load_synthetic_scene_lights(
        dir.path(),
        "SynthShaft_Light",
        &container(&b.build(), 0x20000),
    );
    assert!(
        lights.errors.is_empty(),
        "unexpected SceneLights errors: {:?}",
        lights.errors
    );
    let ls = lights
        .light_shafts
        .as_ref()
        .expect("LightShaftComponent must decode");
    assert!(ls.enabled);
    assert!(ls.is_active());
    assert!((ls.occlusion_depth_range - 10_000.0).abs() < 1e-3);
    assert!((ls.bloom_scale - 1.2).abs() < 1e-4);
    assert_eq!(ls.bloom_tint_srgb, Some([255, 143, 117]));
    let expected_lin = linear_color([255, 143, 117]);
    for c in 0..3 {
        assert!((ls.bloom_tint_rgb[c] - expected_lin[c]).abs() < 1e-4);
    }
    assert!((ls.radial_blur_percent - 90.0).abs() < 1e-4);
    assert!((ls.occlusion_mask_darkness - 0.35).abs() < 1e-4);
    assert_eq!(ls.rotation, Some(Rotator::new(-6474, 24809, 21295)));
    assert!(lights.light_shaft_toward().is_some());

    // 1b. Explicitly disabled LightShafts actor (`bEnabled = false`) decodes with `enabled == false`.
    let mut b_dis = PackageBuilder::new_empty();
    b_dis.names(["None"]);
    let pe = b_dis.add_import("Core", "Package", 0, "Engine");
    let cw = b_dis.add_import("Core", "Class", pe, "World");
    let cl = b_dis.add_import("Core", "Class", pe, "Level");
    let cs = b_dis.add_import("Core", "Class", pe, "LightShafts");
    let csc = b_dis.add_import("Core", "Class", pe, "LightShaftComponent");
    let w_dis = b_dis.add_export(cw, "TheWorld", vec![0u8; 8]);
    let p_dis = b_dis.add_export(cl, "PersistentLevel", vec![0u8; 8]);
    b_dis.set_outer(p_dis, w_dis);
    let mut c_pay = vec![0u8; PropertyPrefix::Component.bytes()];
    c_pay.extend(b_dis.float_tag("BloomScale", 1.0));
    c_pay.extend(b_dis.none());
    let c_dis = b_dis.add_export(csc, "LightShaftComponent_0", c_pay);
    let mut a_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    a_pay.extend(b_dis.bool_tag("bEnabled", false));
    a_pay.extend(b_dis.object_tag("LightComponent", c_dis));
    a_pay.extend(b_dis.none());
    let a_dis = b_dis.add_export(cs, "LightShafts_0", a_pay);
    b_dis.set_outer(a_dis, p_dis);
    b_dis.set_outer(c_dis, a_dis);

    let dir_dis = ScratchDir::new("synth-shaft-disabled");
    let lights_dis = load_synthetic_scene_lights(
        dir_dis.path(),
        "SynthShaftDis_Light",
        &container(&b_dis.build(), 0x20000),
    );
    assert!(
        lights_dis.light_shafts.as_ref().is_none_or(|s| !s.enabled),
        "explicitly disabled LightShafts actor must not enable shafts"
    );

    // 1c. Directional light `bEnableLightShafts = true` fallback when no LightShaftComponent exists.
    let mut b_dir = PackageBuilder::new_empty();
    b_dir.names(["None"]);
    let pe = b_dir.add_import("Core", "Package", 0, "Engine");
    let cw = b_dir.add_import("Core", "Class", pe, "World");
    let cl = b_dir.add_import("Core", "Class", pe, "Level");
    let cdl = b_dir.add_import("Core", "Class", pe, "DominantDirectionalLight");
    let cdlc = b_dir.add_import("Core", "Class", pe, "DominantDirectionalLightComponent");
    let w_dir = b_dir.add_export(cw, "TheWorld", vec![0u8; 8]);
    let p_dir = b_dir.add_export(cl, "PersistentLevel", vec![0u8; 8]);
    b_dir.set_outer(p_dir, w_dir);

    let mut dl_actor_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    dl_actor_pay.extend(b_dir.struct_tag(
        "Rotation",
        "Rotator",
        &rotator_bytes(-4000, 8000, 0),
    ));
    dl_actor_pay.extend(b_dir.none());
    let dl_actor = b_dir.add_export(cdl, "DominantDirectionalLight_0", dl_actor_pay);
    b_dir.set_outer(dl_actor, p_dir);

    // Anchored component tags starting with `LightmassSettings` after arbitrary 16-byte prefix.
    let mut lm_inner = Vec::new();
    lm_inner.extend(b_dir.float_tag("LightSourceAngle", 1.5));
    lm_inner.extend(b_dir.none());
    let mut dlc_pay = vec![0u8; 16];
    dlc_pay.extend(b_dir.struct_tag(
        "LightmassSettings",
        "LightmassDirectionalLightSettings",
        &lm_inner,
    ));
    dlc_pay.extend(b_dir.float_tag("Brightness", 2.0));
    dlc_pay.extend(b_dir.struct_tag(
        "LightColor",
        "Color",
        &color_bytes(255, 240, 220, 255),
    ));
    dlc_pay.extend(b_dir.bool_tag("bEnableLightShafts", true));
    dlc_pay.extend(b_dir.float_tag("OcclusionDepthRange", 12_000.0));
    dlc_pay.extend(b_dir.float_tag("BloomScale", 0.85));
    dlc_pay.extend(b_dir.struct_tag(
        "BloomTint",
        "Color",
        &color_bytes(255, 190, 140, 255),
    ));
    dlc_pay.extend(b_dir.float_tag("RadialBlurPercent", 75.0));
    dlc_pay.extend(b_dir.float_tag("OcclusionMaskDarkness", 0.25));
    dlc_pay.extend(b_dir.none());
    let dlc = b_dir.add_export(cdlc, "DominantDirectionalLightComponent_0", dlc_pay);
    b_dir.set_outer(dlc, dl_actor);

    let dir_dl = ScratchDir::new("synth-dir-shaft");
    let lights_dl = load_synthetic_scene_lights(
        dir_dl.path(),
        "SynthDirShaft_Light",
        &container(&b_dir.build(), 0x20000),
    );
    let dls = lights_dl
        .light_shafts
        .as_ref()
        .expect("DominantDirectionalLightComponent bEnableLightShafts=true must decode");
    assert!(dls.enabled);
    assert!((dls.occlusion_depth_range - 12_000.0).abs() < 1e-3);
    assert!((dls.bloom_scale - 0.85).abs() < 1e-4);
    assert_eq!(dls.bloom_tint_srgb, Some([255, 190, 140]));
    assert!((dls.radial_blur_percent - 75.0).abs() < 1e-4);
    assert!((dls.occlusion_mask_darkness - 0.25).abs() < 1e-4);
}

#[test]
fn light_shaft_sanitization_uniform_packing_and_sun_projection() {
    // 1. ResolveParams MUST remain strictly 352 bytes; LightShaftParams is 48 bytes.
    assert_eq!(std::mem::size_of::<ResolveParams>(), 352);
    assert_eq!(std::mem::size_of::<LightShaftParams>(), 48);
    let resolve_bytes = pack_resolve_params((1280, 720), 10.0, &PostProcessConfig::default(), false);
    assert_eq!(resolve_bytes.len(), 352);

    // 2. NaN / Inf / negative / huge sanitization on LightShaftSettings.
    let mut bad = LightShaftSettings::default();
    bad.enabled = true;
    bad.occlusion_depth_range = f32::NAN;
    bad.bloom_scale = f32::INFINITY;
    bad.bloom_tint_rgb = [f32::NAN, -2.5, 99.0];
    bad.radial_blur_percent = f32::NEG_INFINITY;
    bad.occlusion_mask_darkness = f32::NAN;
    let s = bad.sanitized();
    assert_eq!(s.occlusion_depth_range, DEFAULT_LIGHT_SHAFT_OCCLUSION_DEPTH_RANGE);
    assert_eq!(s.bloom_scale, 0.0, "non-finite bloom_scale must fail closed to 0.0");
    assert_eq!(s.bloom_tint_rgb, [1.0, 0.0, 4.0]);
    assert_eq!(s.radial_blur_percent, DEFAULT_LIGHT_SHAFT_RADIAL_BLUR_PERCENT);
    assert_eq!(s.occlusion_mask_darkness, DEFAULT_LIGHT_SHAFT_OCCLUSION_MASK_DARKNESS);
    assert!(!s.is_active(), "bloom_scale == 0.0 must be inactive");

    let mut neg_huge = LightShaftSettings::default();
    neg_huge.enabled = true;
    neg_huge.occlusion_depth_range = -500.0;
    neg_huge.bloom_scale = -3.0;
    neg_huge.radial_blur_percent = -40.0;
    neg_huge.occlusion_mask_darkness = -0.5;
    let s_neg = neg_huge.sanitized();
    assert_eq!(s_neg.occlusion_depth_range, 0.0);
    assert_eq!(s_neg.bloom_scale, 0.0);
    assert_eq!(s_neg.radial_blur_percent, 0.0);
    assert_eq!(s_neg.occlusion_mask_darkness, 0.0);

    let mut huge = LightShaftSettings::default();
    huge.enabled = true;
    huge.occlusion_depth_range = 1.0e12;
    huge.bloom_scale = 500.0;
    huge.radial_blur_percent = 999.0;
    huge.occlusion_mask_darkness = 10.0;
    let s_huge = huge.sanitized();
    assert_eq!(s_huge.occlusion_depth_range, MAX_LIGHT_SHAFT_OCCLUSION_DEPTH_RANGE);
    assert_eq!(s_huge.bloom_scale, MAX_LIGHT_SHAFT_BLOOM_SCALE);
    assert_eq!(s_huge.radial_blur_percent, 100.0);
    assert_eq!(s_huge.occlusion_mask_darkness, 1.0);

    // 3. Screen-space sun projection using real UE3 view + reverse-Z perspective matrices.
    let view = view_matrix([0.0, 0.0, 100.0], Rotator::new(0, 0, 0)).expect("view");
    let proj = perspective_reverse_z_infinite(90.0, 16.0 / 9.0, 10.0).expect("proj");
    let vp = proj.mul(&view);

    // Sun directly along +X (camera forward) projects to exact screen center [0.5, 0.5], dot = 1.0.
    let (uv_fwd, dot_fwd) =
        project_sun_direction_to_screen([1.0, 0.0, 0.0], &vp).expect("sun ahead");
    assert!((uv_fwd[0] - 0.5).abs() < 1e-4, "center u={}", uv_fwd[0]);
    assert!((uv_fwd[1] - 0.5).abs() < 1e-4, "center v={}", uv_fwd[1]);
    assert!((dot_fwd - 1.0).abs() < 1e-4, "forward dot={dot_fwd}");

    // Sun up-right (+X, +Y, +Z) projects to u > 0.5 and v < 0.5 (top-right in top-left UV).
    let (uv_ur, dot_ur) =
        project_sun_direction_to_screen([1.0, 0.4, 0.4], &vp).expect("sun up-right");
    assert!(uv_ur[0] > 0.5 && uv_ur[0] < 1.0, "up-right u={}", uv_ur[0]);
    assert!(uv_ur[1] > 0.0 && uv_ur[1] < 0.5, "up-right v={}", uv_ur[1]);
    assert!(dot_ur > 0.7 && dot_ur < 1.0, "up-right dot={dot_ur}");

    // Sun behind camera (-X) or non-finite returns None (exact 0.0 delta).
    assert!(project_sun_direction_to_screen([-1.0, 0.0, 0.0], &vp).is_none());
    assert!(project_sun_direction_to_screen([0.0, 0.0, 0.0], &vp).is_none());
    assert!(project_sun_direction_to_screen([f32::NAN, 0.0, 0.0], &vp).is_none());

    // 4. Packing LightShaftParams gates cleanly on HDR, iGPU, enabled, bloom_scale, and facing.
    let mut cfg = PostProcessConfig::hdr(PostProcessSettings::default());
    let mut ls_cfg = LightShaftSettings::default();
    ls_cfg.enabled = true;
    ls_cfg.occlusion_depth_range = 10_000.0;
    ls_cfg.bloom_scale = 1.2;
    ls_cfg.bloom_tint_rgb = linear_color([255, 143, 117]);
    ls_cfg.bloom_tint_srgb = Some([255, 143, 117]);
    ls_cfg.radial_blur_percent = 90.0;
    ls_cfg.occlusion_mask_darkness = 0.3;
    cfg.light_shafts = ls_cfg;
    cfg.light_shaft_sun_direction = Some([1.0, 0.2, 0.2]);
    let active_bytes = pack_light_shaft_params(&cfg, &vp);
    assert_eq!(active_bytes.len(), 48);
    for w in 0..12 {
        assert!(read_word(&active_bytes, w).is_finite());
    }
    assert_eq!(read_word(&active_bytes, 3), 1.0, "active enabled flag must be 1.0");
    assert!((read_word(&active_bytes, 7) - 1.2).abs() < 1e-4);
    assert!((read_word(&active_bytes, 8) - 10_000.0).abs() < 1e-2);
    assert!((read_word(&active_bytes, 9) - 0.9).abs() < 1e-4);

    // Facing away from sun -> disabled (enabled_flag == 0.0).
    cfg.light_shaft_sun_direction = Some([-1.0, 0.0, 0.0]);
    let away_bytes = pack_light_shaft_params(&cfg, &vp);
    assert_eq!(read_word(&away_bytes, 3), 0.0);

    // iGPU disabled (`light_shafts_enabled == false`) -> disabled.
    cfg.light_shaft_sun_direction = Some([1.0, 0.0, 0.0]);
    cfg.light_shafts_enabled = false;
    let igpu_bytes = pack_light_shaft_params(&cfg, &vp);
    assert_eq!(read_word(&igpu_bytes, 3), 0.0);
}

// =================================================================================================
// 2. Headless GPU Test: Occluded Silhouette Warm Radial Scatter vs Exact 0.0 Delta Baselines
// =================================================================================================

#[test]
fn headless_gpu_light_shafts_warm_occluded_scatter_and_zero_delta_when_disabled_or_facing_away() {
    let Some((device, queue)) = request_headless_device() else {
        return;
    };
    let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = std::sync::Arc::clone(&errors);
    device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));

    let (w, h) = (128u32, 64u32);
    let near_plane = 10.0f32;
    let mut pass =
        PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb).expect("pass");

    // Seed scene:
    // - Cool sky everywhere (`d = 0.0`, linear HDR `[0.10, 0.14, 0.22]`)
    // - Dark vertical occluder silhouette pillar at `x in 42..56, y in 8..60` (`d = 0.01` ->
    //   `z = 1000 uu << OcclusionDepthRange = 10000 uu`, linear HDR `[0.04, 0.04, 0.04]`).
    // With the sun at `sun_uv = [0.5, 0.35]` (`x = 64, y = 22`):
    // - Pixels to the RIGHT of the sun (`x in 82..94, y in 18..30`, same distance ~24 px from sun)
    //   have a 100% unoccluded sky ray to the sun -> bright warm radial crepuscular scatter!
    // - Pixels to the LEFT of the pillar (`x in 30..42, y in 18..30`, symmetric distance ~24 px
    //   from sun) march straight THROUGH the occluder pillar -> measurably shadowed crepuscular
    //   wake compared to the unoccluded right side!
    let seed_wgsl = r#"
struct VsOut {
    @builtin(position) pos: vec4<f32>,
};
struct FsOut {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};
@vertex
fn vs_full(@builtin(vertex_index) idx: u32) -> VsOut {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    var out: VsOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    return out;
}
@fragment
fn fs_seed(in: VsOut) -> FsOut {
    let px = u32(in.pos.x);
    let py = u32(in.pos.y);
    let in_pillar = px >= 42u && px < 56u && py >= 8u && py < 60u;
    var out: FsOut;
    if (in_pillar) {
        out.color = vec4<f32>(0.04, 0.04, 0.04, 1.0);
        out.depth = 0.01;
    } else {
        out.color = vec4<f32>(0.10, 0.14, 0.22, 1.0);
        out.depth = 0.0;
    }
    return out;
}
"#;
    let seed_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wave9 light shafts seed"),
        source: wgpu::ShaderSource::Wgsl(seed_wgsl.into()),
    });
    let empty_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("wave9 empty layout"),
        bind_group_layouts: &[],
        immediate_size: 0,
    });
    let seed_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("wave9 seed scene"),
        layout: Some(&empty_layout),
        vertex: wgpu::VertexState {
            module: &seed_module,
            entry_point: Some("vs_full"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &seed_module,
            entry_point: Some("fs_seed"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: SCENE_HDR_FORMAT,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    let out_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave9 light shafts out"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let out_view = out_tex.create_view(&Default::default());

    let mut sanctuary_shafts = LightShaftSettings::default();
    sanctuary_shafts.enabled = true;
    sanctuary_shafts.occlusion_depth_range = 10_000.0;
    sanctuary_shafts.bloom_scale = 1.2;
    sanctuary_shafts.bloom_tint_rgb = linear_color([255, 143, 117]);
    sanctuary_shafts.bloom_tint_srgb = Some([255, 143, 117]);
    sanctuary_shafts.radial_blur_percent = 90.0;
    sanctuary_shafts.occlusion_mask_darkness = 0.3;

    let render_case = |pass: &mut PostProcessPass,
                       shafts: LightShaftSettings,
                       sun_uv: [f32; 2],
                       view_dot_sun: f32,
                       sun_dir: Option<[f32; 3]>,
                       vp: &Mat4,
                       integrated_gpu: bool|
     -> Vec<u8> {
        let mut cfg = PostProcessConfig::hdr(PostProcessSettings::default());
        cfg.ink_strength = 0.0;
        cfg.ssao_strength = 0.0;
        cfg.ssao_enabled = false;
        cfg.bloom_enabled = false;
        cfg.vignette_enabled = false;
        *pass.config_mut() = cfg;
        pass.set_integrated_gpu_profile(integrated_gpu);
        pass.set_render_scale(1.0);
        pass.set_ssao_enabled(false);
        pass.set_bloom_enabled(false);
        pass.set_light_shafts(shafts);
        if let Some(dir) = sun_dir {
            pass.set_light_shaft_sun_direction(Some(dir));
        } else {
            pass.set_light_shaft_screen_sun(sun_uv, view_dot_sun);
        }

        let (hdr_color, hdr_depth) = pass.begin_scene(&device, w, h);
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wave9 light shafts enc"),
        });
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("seed scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &hdr_color,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &hdr_depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            rp.set_pipeline(&seed_pipeline);
            rp.draw(0..3, 0..1);
        }
        pass.encode_resolve(&device, &queue, &mut enc, &out_view, (w, h), vp, near_plane);
        queue.submit([enc.finish()]);
        readback_rgba8(&device, &queue, &out_tex, w, h)
    };

    let region_mean_rgb = |pixels: &[u8], x0: u32, x1: u32, y0: u32, y1: u32| -> [f64; 3] {
        let mut sum = [0.0f64; 3];
        let mut n = 0.0f64;
        for y in y0..y1 {
            for x in x0..x1 {
                let off = ((y * w + x) * 4) as usize;
                sum[0] += f64::from(pixels[off]);
                sum[1] += f64::from(pixels[off + 1]);
                sum[2] += f64::from(pixels[off + 2]);
                n += 1.0;
            }
        }
        [sum[0] / n, sum[1] / n, sum[2] / n]
    };

    // Case 1: Baseline disabled (`enabled = false`).
    let base_px = render_case(
        &mut pass,
        LightShaftSettings::default(),
        [0.5, 0.35],
        0.95,
        None,
        &Mat4::IDENTITY,
        false,
    );

    // Case 2: Active sun-facing shafts -> warm radial scatter + depth-occluded silhouette shadow!
    let active_px = render_case(
        &mut pass,
        sanctuary_shafts.clone(),
        [0.5, 0.35],
        0.95,
        None,
        &Mat4::IDENTITY,
        false,
    );

    let base_unocc = region_mean_rgb(&base_px, 82, 94, 18, 30);
    let act_unocc = region_mean_rgb(&active_px, 82, 94, 18, 30);
    let base_shadow = region_mean_rgb(&base_px, 30, 42, 18, 30);
    let act_shadow = region_mean_rgb(&active_px, 30, 42, 18, 30);

    let unocc_delta = [
        act_unocc[0] - base_unocc[0],
        act_unocc[1] - base_unocc[1],
        act_unocc[2] - base_unocc[2],
    ];
    let shadow_delta = [
        act_shadow[0] - base_shadow[0],
        act_shadow[1] - base_shadow[1],
        act_shadow[2] - base_shadow[2],
    ];
    assert!(
        unocc_delta[0] > 15.0,
        "unoccluded sun-facing sky must receive strong warm scatter: delta={unocc_delta:?}"
    );
    assert!(
        unocc_delta[0] > unocc_delta[1] && unocc_delta[1] > unocc_delta[2] && unocc_delta[2] > 0.0,
        "Sanctuary warm BloomTint (255,143,117) must lift R > G > B > 0: delta={unocc_delta:?}"
    );
    assert!(
        shadow_delta[0] < unocc_delta[0] * 0.75,
        "occluder pillar must attenuate crepuscular rays on its shadow side (unocc={unocc_delta:?}, shadow={shadow_delta:?})"
    );

    // Case 3: Opposite-facing sun (`view_dot_sun = 0.0` and world-space direction behind camera)
    // MUST output exact 0.0 delta (bit-identical to baseline)!
    let away_screen_px = render_case(
        &mut pass,
        sanctuary_shafts.clone(),
        [0.5, 0.35],
        0.0,
        None,
        &Mat4::IDENTITY,
        false,
    );
    assert_eq!(
        away_screen_px, base_px,
        "view_dot_sun <= 0.0 must output exact 0.0 delta"
    );

    let view = view_matrix([0.0, 0.0, 100.0], Rotator::new(0, 0, 0)).expect("view");
    let proj = perspective_reverse_z_infinite(90.0, 2.0, near_plane).expect("proj");
    let vp = proj.mul(&view);
    let away_world_px = render_case(
        &mut pass,
        sanctuary_shafts.clone(),
        [0.5, 0.35],
        1.0,
        Some([-1.0, 0.0, 0.0]),
        &vp,
        false,
    );
    assert_eq!(
        away_world_px, base_px,
        "world-space sun behind camera must output exact 0.0 delta"
    );

    // World-space sun ahead of camera (+X, slightly up) visibly lifts sky radiance.
    let ahead_world_px = render_case(
        &mut pass,
        sanctuary_shafts.clone(),
        [0.5, 0.5],
        0.0,
        Some([1.0, 0.0, 0.25]),
        &vp,
        false,
    );
    let ahead_unocc = region_mean_rgb(&ahead_world_px, 82, 94, 18, 30);
    assert!(
        ahead_unocc[0] - base_unocc[0] > 15.0,
        "projected world-space sun ahead of camera must produce warm scatter"
    );

    // Case 4: `bloom_scale = 0.0` -> exact 0.0 delta.
    let mut zero_bloom = sanctuary_shafts.clone();
    zero_bloom.bloom_scale = 0.0;
    let zero_bloom_px = render_case(
        &mut pass,
        zero_bloom,
        [0.5, 0.35],
        0.95,
        None,
        &Mat4::IDENTITY,
        false,
    );
    assert_eq!(
        zero_bloom_px, base_px,
        "bloom_scale <= 0.0 must output exact 0.0 delta"
    );

    // Case 5: Integrated GPU profile -> exact 0.0 delta.
    let igpu_px = render_case(
        &mut pass,
        sanctuary_shafts,
        [0.5, 0.35],
        0.95,
        None,
        &Mat4::IDENTITY,
        true,
    );
    assert_eq!(
        igpu_px, base_px,
        "iGPU profile must gate light shafts off with exact 0.0 delta"
    );
    assert!(!pass.light_shafts_enabled());

    let errs = errors.lock().expect("lock error sink");
    assert!(errs.is_empty(), "unexpected wgpu errors: {errs:?}");
}

// =================================================================================================
// 3. Real-Install Test (#[ignore]): Cooked LightShafts Across All 4 Maps
// =================================================================================================

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_extracts_cooked_light_shafts_across_all_four_maps() {
    let cooked = find_bl2_cooked_dir().expect(
        "BL2 CookedPCConsole not found via OW_COOKED_DIR/OW_BL2_ROOT/BL2_GAME_DIR or Steam defaults",
    );

    let cases: &[(&str, f32, f32, [u8; 3], f32)] = &[
        ("Menumap", 10_000.0, 1.0, [255, 170, 155], 90.0),
        ("Glacial_Light", 10_000.0, 1.0, [255, 170, 155], 90.0),
        ("SouthernShelf_Light", 10_000.0, 1.0, [255, 170, 155], 90.0),
        ("Sanctuary_Light", 10_000.0, 1.2, [255, 143, 117], 90.0),
    ];

    let mut defs = DefStore::open(
        cooked.clone(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("DefStore::open");
    let mut space = ObjectSpace::new();

    let mut last_sanctuary_shafts: Option<LightShaftSettings> = None;
    for &(pkg_stem, exp_depth, exp_bloom, exp_rgb, exp_blur) in cases {
        let pkg_name = PackageName::parse(pkg_stem).expect("parse map package name");
        let pkg_id = defs.code_mut().1.load(&pkg_name).expect("load map package");
        let mut scene = Scene::empty(pkg_stem, SceneAssets::new(cooked.clone()));
        scene.levels.push(SceneLevel {
            name: pkg_stem.into(),
            package: pkg_id,
        });
        let lights = SceneLights::read(&mut defs, &mut space, &scene);
        assert!(
            lights.errors.is_empty(),
            "{pkg_stem} SceneLights::read errors: {:?}",
            lights.errors
        );
        let ls = lights
            .light_shafts
            .as_ref()
            .unwrap_or_else(|| panic!("{pkg_stem} must decode cooked LightShaftSettings"));
        eprintln!(
            "[wave9 real-install] {pkg_stem}: enabled={}, depth={}, bloom_scale={}, tint_srgb={:?}, tint_lin={:?}, radial_blur={}, occ_dark={}, rot={:?}",
            ls.enabled,
            ls.occlusion_depth_range,
            ls.bloom_scale,
            ls.bloom_tint_srgb,
            ls.bloom_tint_rgb,
            ls.radial_blur_percent,
            ls.occlusion_mask_darkness,
            ls.rotation
        );
        assert!(ls.enabled, "{pkg_stem} light shafts must be enabled");
        assert!(ls.is_active(), "{pkg_stem} light shafts must be active");
        assert!(
            (ls.occlusion_depth_range - exp_depth).abs() < 1e-2,
            "{pkg_stem} OcclusionDepthRange: expected {exp_depth}, got {}",
            ls.occlusion_depth_range
        );
        assert!(
            (ls.bloom_scale - exp_bloom).abs() < 1e-3,
            "{pkg_stem} BloomScale: expected {exp_bloom}, got {}",
            ls.bloom_scale
        );
        assert_eq!(
            ls.bloom_tint_srgb,
            Some(exp_rgb),
            "{pkg_stem} BloomTint sRGB bytes mismatch"
        );
        let exp_lin = linear_color(exp_rgb);
        for c in 0..3 {
            assert!(
                (ls.bloom_tint_rgb[c] - exp_lin[c]).abs() < 1e-4,
                "{pkg_stem} BloomTint linear[{c}] mismatch"
            );
        }
        assert!(
            (ls.radial_blur_percent - exp_blur).abs() < 1e-2,
            "{pkg_stem} RadialBlurPercent: expected {exp_blur}, got {}",
            ls.radial_blur_percent
        );
        assert!(
            (ls.occlusion_mask_darkness - DEFAULT_LIGHT_SHAFT_OCCLUSION_MASK_DARKNESS).abs() < 1e-4,
            "{pkg_stem} OcclusionMaskDarkness CDO default expected 0.3, got {}",
            ls.occlusion_mask_darkness
        );
        assert!(
            ls.rotation.is_some() && lights.light_shaft_toward().is_some(),
            "{pkg_stem} LightShafts actor rotation must decode"
        );
        if pkg_stem == "Sanctuary_Light" {
            last_sanctuary_shafts = Some(ls.clone());
        }
    }

    // Wire Sanctuary_Light's decoded shafts into PostProcessPass and verify active uniform pack.
    if let (Some(sanctuary_ls), Some((device, queue))) =
        (last_sanctuary_shafts, request_headless_device())
    {
        let mut pass =
            PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb)
                .expect("PostProcessPass::new");
        pass.config_mut().hdr_enabled = true;
        pass.set_light_shafts(sanctuary_ls);
        pass.set_light_shaft_screen_sun([0.55, 0.30], 0.90);
        assert!(pass.config().effective_light_shafts_enabled());
        let packed = pack_light_shaft_params(pass.config(), &Mat4::IDENTITY);
        assert_eq!(read_word(&packed, 3), 1.0);
        assert!((read_word(&packed, 7) - 1.2).abs() < 1e-3);
        assert!((read_word(&packed, 8) - 10_000.0).abs() < 1e-2);
        assert!((read_word(&packed, 9) - 0.9).abs() < 1e-3);
    }
}
