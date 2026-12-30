//! Wave 8B #2 E2E tests: cooked World Depth-of-Field (`bEnableDOF` / `DOF_*`), cooked
//! `Common_Textures.Gray.Vignette_Gray` decode & upload, and `Bloom_ScreenBlendThreshold`
//! extraction/wiring.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ow_core::{PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::prefix::PropertyPrefix;
use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::lighting::{
    BoundedPostProcessVolume, PostProcessOverrideMask, PostProcessSettings, PostProcessVolumeSet,
    SceneLights,
};
use ow_host::postprocess::{
    BL2_BLOOM_SCREEN_BLEND_THRESHOLD, InventoryBackdropParams, MIN_BLOOM_SCREEN_BLEND_THRESHOLD,
    PostProcessConfig, PostProcessPass, SCENE_HDR_FORMAT, VIGNETTE_HEIGHT, VIGNETTE_WIDTH,
    decode_cooked_vignette_gray_from_dir, decode_cooked_vignette_gray_from_package,
    eval_world_dof_coc, pack_resolve_params,
};
use ow_host::render::DEPTH_FORMAT;
use ow_host::scene::{Scene, SceneAssets, SceneLevel};
use ow_package::package::Package;
use ow_package::testkit::{PackageBuilder, container};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new(label: &str) -> Self {
        let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ow-wave8b-dof-vignette-{}-{}-{}",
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

fn vec3_bytes(v: [f32; 3]) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[0..4].copy_from_slice(&v[0].to_le_bytes());
    out[4..8].copy_from_slice(&v[1].to_le_bytes());
    out[8..12].copy_from_slice(&v[2].to_le_bytes());
    out
}

fn model_bounds_payload(b: &mut PackageBuilder, origin: [f32; 3], extent: [f32; 3]) -> Vec<u8> {
    let mut p = vec![0u8; PropertyPrefix::Ordinary.bytes()];
    p.extend(b.none());
    for v in origin {
        p.extend_from_slice(&v.to_le_bytes());
    }
    for v in extent {
        p.extend_from_slice(&v.to_le_bytes());
    }
    let radius = ow_core::num::sqrt_f64(
        f64::from(extent[0]) * f64::from(extent[0])
            + f64::from(extent[1]) * f64::from(extent[1])
            + f64::from(extent[2]) * f64::from(extent[2]),
    ) as f32;
    p.extend_from_slice(&radius.to_le_bytes());
    p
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
        label: Some("wave8b readback"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave8b readback enc"),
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
        if cooked.join("Startup.upk").is_file() && cooked.join("Glacial_P.upk").is_file() {
            return Some(cooked);
        }
    }
    None
}

// =================================================================================================
// 1. Synthetic PostProcessVolume Decode & Spatial Blend Tests
// =================================================================================================

#[test]
fn synthetic_post_process_volume_decodes_dof_and_bloom_screen_blend_threshold() {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
    let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
    let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
    let cls_wi = b.add_import("Core", "Class", pkg_engine, "WorldInfo");
    let cls_ppv = b.add_import("Core", "Class", pkg_engine, "PostProcessVolume");
    let cls_model = b.add_import("Core", "Class", pkg_engine, "Model");

    let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
    let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
    b.set_outer(pers, world);

    // Empty WorldInfo_0
    let mut wi_inner = Vec::new();
    wi_inner.extend(b.none());
    let mut wi_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    wi_pay.extend(b.struct_tag(
        "DefaultPostProcessSettings",
        "PostProcessSettings",
        &wi_inner,
    ));
    wi_pay.extend(b.none());
    let wi = b.add_export(cls_wi, "WorldInfo_0", wi_pay);
    b.set_outer(wi, pers);

    // Unbound PostProcessVolume_0 (priority 0.0): Glacial-like DOF + Bloom_ScreenBlendThreshold=10.0
    let mut pp0_inner = Vec::new();
    pp0_inner.extend(b.bool_tag("bEnableDOF", true));
    pp0_inner.extend(b.float_tag("DOF_FocusDistance", 20_000.0));
    pp0_inner.extend(b.float_tag("DOF_FocusInnerRadius", 1_500.0));
    pp0_inner.extend(b.float_tag("DOF_FalloffExponent", 1.0));
    pp0_inner.extend(b.float_tag("DOF_MaxNearBlurAmount", 0.15));
    pp0_inner.extend(b.float_tag("DOF_MaxFarBlurAmount", 0.8));
    pp0_inner.extend(b.float_tag("DOF_BlurBloomKernelSize", 200.0));
    pp0_inner.extend(b.float_tag("Bloom_Scale", 0.4));
    pp0_inner.extend(b.float_tag("Bloom_ScreenBlendThreshold", 10.0));
    pp0_inner.extend(b.none());
    let mut pp0_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    pp0_pay.extend(b.bool_tag("bEnabled", true));
    pp0_pay.extend(b.bool_tag("bUnbound", true));
    pp0_pay.extend(b.float_tag("Priority", 0.0));
    pp0_pay.extend(b.struct_tag("Settings", "PostProcessSettings", &pp0_inner));
    pp0_pay.extend(b.none());
    let ppv0 = b.add_export(cls_ppv, "PostProcessVolume_0", pp0_pay);
    b.set_outer(ppv0, pers);

    // Bounded PostProcessVolume_1 (priority 2.0, AABB [0..100]^3, BlendRadius=100):
    // Overrides focus distance, max far blur, kernel size, and screen blend threshold while
    // explicitly leaving `bOverride_DOF_FalloffExponent = false` so it preserves 1.0 from Volume 0.
    let ppv1_model_pay = model_bounds_payload(&mut b, [50.0, 50.0, 50.0], [50.0, 50.0, 50.0]);
    let ppv1_model = b.add_export(cls_model, "Model_PPV1", ppv1_model_pay);
    let mut pp1_inner = Vec::new();
    pp1_inner.extend(b.bool_tag("bEnableDOF", true));
    pp1_inner.extend(b.float_tag("DOF_FocusDistance", 40_000.0));
    pp1_inner.extend(b.float_tag("DOF_MaxFarBlurAmount", 0.4));
    pp1_inner.extend(b.float_tag("DOF_BlurKernelSize", 64.0));
    pp1_inner.extend(b.bool_tag("bOverride_DOF_FalloffExponent", false));
    pp1_inner.extend(b.float_tag("DOF_FalloffExponent", 9.0));
    pp1_inner.extend(b.float_tag("Bloom_ScreenBlendThreshold", 6.0));
    pp1_inner.extend(b.none());
    let mut pp1_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    pp1_pay.extend(b.bool_tag("bEnabled", true));
    pp1_pay.extend(b.bool_tag("bUnbound", false));
    pp1_pay.extend(b.float_tag("Priority", 2.0));
    pp1_pay.extend(b.float_tag("BlendRadius", 100.0));
    pp1_pay.extend(b.float_tag("BlendWeight", 1.0));
    pp1_pay.extend(b.struct_tag("Location", "Vector", &vec3_bytes([0.0, 0.0, 0.0])));
    pp1_pay.extend(b.object_tag("Brush", ppv1_model));
    pp1_pay.extend(b.struct_tag("Settings", "PostProcessSettings", &pp1_inner));
    pp1_pay.extend(b.none());
    let ppv1 = b.add_export(cls_ppv, "PostProcessVolume_1", pp1_pay);
    b.set_outer(ppv1, pers);
    b.set_outer(ppv1_model, ppv1);

    let dir = ScratchDir::new("synth-ppv");
    let upk_path = dir.path().join("SynthDof_P.upk");
    fs::write(&upk_path, container(&b.build(), 0x20000)).expect("write synthetic upk");

    let mut defs = DefStore::open(
        dir.path().to_path_buf(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("open DefStore");
    let pkg_name = PackageName::parse("SynthDof_P").expect("parse pkg name");
    let pkg_id = defs.code_mut().1.load(&pkg_name).expect("load synthetic pkg");
    let mut scene = Scene::empty("SynthDof_P", SceneAssets::new(dir.path()));
    scene.levels.push(SceneLevel {
        name: "SynthDof_P".into(),
        package: pkg_id,
    });
    let mut space = ObjectSpace::new();
    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    assert!(
        lights.errors.is_empty(),
        "unexpected SceneLights errors: {:?}",
        lights.errors
    );
    assert_eq!(lights.bounded_post_process_volumes.len(), 1);

    let global = lights
        .post_process
        .as_ref()
        .expect("global post_process decoded");
    assert!(global.enable_dof);
    assert!((global.dof_focus_distance - 20_000.0).abs() < 1e-3);
    assert!((global.dof_focus_inner_radius - 1_500.0).abs() < 1e-3);
    assert!((global.dof_falloff_exponent - 1.0).abs() < 1e-4);
    assert!((global.dof_max_near_blur_amount - 0.15).abs() < 1e-4);
    assert!((global.dof_max_far_blur_amount - 0.8).abs() < 1e-4);
    assert!((global.dof_blur_kernel_size - 200.0).abs() < 1e-3);
    assert!((global.bloom_screen_blend_threshold - 10.0).abs() < 1e-4);

    // Outside bounded volume -> unbound Volume 0 verbatim.
    let outside = lights.post_process_for_camera([500.0, 500.0, 50.0]);
    assert!(outside.enable_dof);
    assert!((outside.dof_focus_distance - 20_000.0).abs() < 1e-3);
    assert!((outside.dof_max_far_blur_amount - 0.8).abs() < 1e-4);
    assert!((outside.dof_blur_kernel_size - 200.0).abs() < 1e-3);
    assert!((outside.dof_falloff_exponent - 1.0).abs() < 1e-4);
    assert!((outside.bloom_screen_blend_threshold - 10.0).abs() < 1e-4);

    // Blend radius midpoint (x = 150 -> distance 50 out of BlendRadius 100 -> weight 0.5).
    let mid = lights.post_process_for_camera([150.0, 50.0, 50.0]);
    assert!(mid.enable_dof);
    assert!((mid.dof_focus_distance - 30_000.0).abs() < 1.0);
    assert!((mid.dof_max_far_blur_amount - 0.6).abs() < 1e-3);
    assert!((mid.dof_blur_kernel_size - 132.0).abs() < 1e-2);
    assert!((mid.bloom_screen_blend_threshold - 8.0).abs() < 1e-3);
    // Unoverridden falloff exponent stays 1.0 from Volume 0.
    assert!((mid.dof_falloff_exponent - 1.0).abs() < 1e-4);

    // Inside bounded Volume 1 -> weight 1.0.
    let inside = lights.post_process_for_camera([50.0, 50.0, 50.0]);
    assert!(inside.enable_dof);
    assert!((inside.dof_focus_distance - 40_000.0).abs() < 1e-3);
    assert!((inside.dof_max_far_blur_amount - 0.4).abs() < 1e-4);
    assert!((inside.dof_blur_kernel_size - 64.0).abs() < 1e-3);
    assert!((inside.bloom_screen_blend_threshold - 6.0).abs() < 1e-4);
    assert!((inside.dof_falloff_exponent - 1.0).abs() < 1e-4);
}

#[test]
fn dof_and_bloom_screen_blend_sanitization_clamps_nan_negative_and_huge_values() {
    let mut bad = PostProcessSettings::default();
    bad.enable_dof = true;
    bad.bloom_screen_blend_threshold = -10.0;
    bad.dof_focus_distance = f32::NAN;
    bad.dof_focus_inner_radius = -500.0;
    bad.dof_falloff_exponent = 0.01;
    bad.dof_max_near_blur_amount = f32::INFINITY;
    bad.dof_max_far_blur_amount = 99.0;
    bad.dof_blur_kernel_size = 1.0e9;

    let s = bad.sanitized();
    assert!(s.bloom_screen_blend_threshold.is_finite());
    assert!(s.bloom_screen_blend_threshold >= MIN_BLOOM_SCREEN_BLEND_THRESHOLD);
    assert!(s.bloom_screen_blend_threshold > 0.0);
    assert_eq!(s.dof_focus_distance, 0.0);
    assert_eq!(s.dof_focus_inner_radius, 0.0);
    assert_eq!(s.dof_falloff_exponent, 0.1);
    assert_eq!(s.dof_max_near_blur_amount, 0.0);
    assert_eq!(s.dof_max_far_blur_amount, 1.0);
    assert_eq!(s.dof_blur_kernel_size, 512.0);

    let mut nan_blend = PostProcessSettings::default();
    nan_blend.bloom_screen_blend_threshold = f32::NAN;
    nan_blend.dof_focus_distance = 1.0e12;
    nan_blend.dof_falloff_exponent = 100.0;
    nan_blend.dof_max_far_blur_amount = -2.0;
    let s2 = nan_blend.sanitized();
    assert_eq!(s2.bloom_screen_blend_threshold, BL2_BLOOM_SCREEN_BLEND_THRESHOLD);
    assert_eq!(s2.dof_focus_distance, 1_000_000.0);
    assert_eq!(s2.dof_falloff_exponent, 16.0);
    assert_eq!(s2.dof_max_far_blur_amount, 0.0);

    // Packing ResolveParams must produce strictly finite words and propagate Bloom_ScreenBlendThreshold.
    let mut hdr_settings = PostProcessSettings::default();
    hdr_settings.bloom_screen_blend_threshold = 10.0;
    hdr_settings.enable_dof = true;
    hdr_settings.dof_focus_distance = 20_000.0;
    hdr_settings.dof_focus_inner_radius = 2_000.0;
    hdr_settings.dof_falloff_exponent = 1.0;
    hdr_settings.dof_max_far_blur_amount = 0.8;
    hdr_settings.dof_blur_kernel_size = 200.0;
    let mut hdr_cfg = PostProcessConfig::hdr(hdr_settings);
    let bytes = pack_resolve_params((1280, 720), 10.0, &hdr_cfg, false);
    for idx in 0..(bytes.len() / 4) {
        assert!(
            read_word(&bytes, idx).is_finite(),
            "ResolveParams word {idx} must be finite"
        );
    }
    // Row 16 w (word 67) = bloom_screen_blend_threshold
    assert!((read_word(&bytes, 67) - 10.0).abs() < 1e-4);
    // Row 20 (words 80..83) = world_dof_params_0
    assert_eq!(read_word(&bytes, 80), 1.0);
    assert!((read_word(&bytes, 81) - 20_000.0).abs() < 1e-3);
    assert!((read_word(&bytes, 82) - 2_000.0).abs() < 1e-3);
    assert!((read_word(&bytes, 83) - 1.0).abs() < 1e-4);
    // Row 21 (words 84..87) = world_dof_params_1
    assert!((read_word(&bytes, 84) - 0.8).abs() < 1e-4);
    assert_eq!(read_word(&bytes, 85), 0.0);
    assert!((read_word(&bytes, 86) - 200.0).abs() < 1e-3);
    assert!(read_word(&bytes, 87) >= 500.0);

    // Zero/negative Bloom_ScreenBlendThreshold clamps strictly > 0.0 in uniform packing.
    hdr_cfg.settings.bloom_screen_blend_threshold = 0.0;
    hdr_cfg.bloom_screen_blend_threshold = -4.0;
    let clamped_bytes = pack_resolve_params((1280, 720), 10.0, &hdr_cfg, false);
    assert!(read_word(&clamped_bytes, 67) >= MIN_BLOOM_SCREEN_BLEND_THRESHOLD);
    assert!(read_word(&clamped_bytes, 67) > 0.0);

    // Spatial PostProcessVolumeSet blending with non-finite camera position returns sanitized global.
    let mut global = PostProcessSettings::default();
    global.enable_dof = true;
    global.dof_focus_distance = 20_000.0;
    global.dof_max_far_blur_amount = 0.8;
    global.bloom_screen_blend_threshold = 10.0;
    let mut vol_settings = PostProcessSettings::default();
    vol_settings.enable_dof = true;
    vol_settings.dof_focus_distance = 40_000.0;
    vol_settings.dof_max_far_blur_amount = 0.2;
    vol_settings.bloom_screen_blend_threshold = 4.0;
    let vol = BoundedPostProcessVolume::new(
        vol_settings,
        [0.0, 0.0, 0.0],
        [100.0, 100.0, 100.0],
        100.0,
    )
    .with_override_mask(PostProcessOverrideMask::all());
    let set = PostProcessVolumeSet::new(global.clone(), vec![vol]);
    let nan_sample = set.sample_post_process_at([f32::NAN, 50.0, 50.0]);
    assert!((nan_sample.dof_focus_distance - 20_000.0).abs() < 1e-3);
    assert!((nan_sample.bloom_screen_blend_threshold - 10.0).abs() < 1e-4);

    // CPU CoC mirror sanity: in-focus == 0, far monotonically increases to max_far.
    assert_eq!(eval_world_dof_coc(500.0, &global), 0.0);
    assert_eq!(eval_world_dof_coc(22_000.0, &global), 0.0);
    let coc_mid = eval_world_dof_coc(27_000.0, &global);
    let coc_far = eval_world_dof_coc(50_000.0, &global);
    assert!(coc_mid > 0.0 && coc_mid < coc_far);
    assert!((coc_far - 0.8).abs() < 1e-4);
}

// =================================================================================================
// 2. Headless GPU World DOF Test (Far blur vs In-focus vs is_vm vs Sky vs Disabled vs iGPU)
// =================================================================================================

#[test]
fn headless_gpu_world_dof_blurs_far_preserves_in_focus_and_vm_and_disabled_is_bit_identical() {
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

    // Seed shader: draws crisp 2-pixel alternating vertical HDR stripes across all 4 quadrants
    // while writing distinct reverse-Z depths:
    //   x in   0..32: in-focus world (z = 500 uu  -> d = 10 / 500   = 0.02)
    //   x in  32..64: far world      (z = 10000uu -> d = 10 / 10000 = 0.001)
    //   x in  64..96: far world + vm (z = 10000uu -> d = 0.001; vm_depth = 0.5)
    //   x in  96..128: sky           (d = 0.0)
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
    let stripe = ((px / 2u) & 1u) == 0u;
    let luma = select(1.2, 0.05, stripe);
    var d = 0.0;
    if (px < 32u) {
        d = 0.02;
    } else if (px < 96u) {
        d = 0.001;
    } else {
        d = 0.0;
    }
    var out: FsOut;
    out.color = vec4<f32>(luma, luma, luma, 1.0);
    out.depth = d;
    return out;
}
@fragment
fn fs_vm_depth(in: VsOut) -> @builtin(frag_depth) f32 {
    let px = u32(in.pos.x);
    return select(0.0, 0.5, px >= 64u && px < 96u);
}
"#;
    let seed_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wave8b dof seed"),
        source: wgpu::ShaderSource::Wgsl(seed_wgsl.into()),
    });
    let empty_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("wave8b empty layout"),
        bind_group_layouts: &[],
        immediate_size: 0,
    });
    let seed_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("wave8b seed scene"),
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
    let vm_depth_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("wave8b seed vm depth"),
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
            entry_point: Some("fs_vm_depth"),
            compilation_options: Default::default(),
            targets: &[],
        }),
        multiview_mask: None,
        cache: None,
    });

    let vm_depth_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave8b vm depth"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let vm_depth_view = vm_depth_tex.create_view(&Default::default());

    let out_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave8b out"),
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

    let render_case = |pass: &mut PostProcessPass,
                       settings: PostProcessSettings,
                       integrated_gpu: bool,
                       backdrop: InventoryBackdropParams|
     -> (Vec<u8>, u32) {
        let mut cfg = PostProcessConfig::hdr(settings);
        cfg.ink_strength = 0.0;
        cfg.ssao_strength = 0.0;
        cfg.ssao_enabled = false;
        cfg.bloom_enabled = false;
        cfg.vignette_enabled = false;
        *pass.config_mut() = cfg;
        pass.set_integrated_gpu_profile(integrated_gpu);
        // Keep 1.0x render scale so we can compare exact pixel-for-pixel sharpness across cases.
        pass.set_render_scale(1.0);
        pass.set_ssao_enabled(false);
        pass.set_bloom_enabled(false);

        let (hdr_color, hdr_depth) = pass.begin_scene(&device, w, h);
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wave8b dof test enc"),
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
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("seed vm depth"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &vm_depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            rp.set_pipeline(&vm_depth_pipeline);
            rp.draw(0..3, 0..1);
        }
        pass.encode_resolve_with_backdrop_and_vm_depth(
            &device,
            &queue,
            &mut enc,
            &out_view,
            (w, h),
            &Mat4::IDENTITY,
            near_plane,
            backdrop,
            Some(&vm_depth_view),
        );
        let dof_passes = pass.last_dof_pass_count();
        queue.submit([enc.finish()]);
        let pixels = readback_rgba8(&device, &queue, &out_tex, w, h);
        (pixels, dof_passes)
    };

    let region_slice = |pixels: &[u8], x0: u32, x1: u32| -> Vec<u8> {
        let mut out = Vec::new();
        for y in 16..48u32 {
            for x in x0..x1 {
                let off = ((y * w + x) * 4) as usize;
                out.extend_from_slice(&pixels[off..off + 4]);
            }
        }
        out
    };
    let region_contrast = |pixels: &[u8], x0: u32, x1: u32| -> u8 {
        let mut lo = 255u8;
        let mut hi = 0u8;
        for y in 16..48u32 {
            for x in x0..x1 {
                let off = ((y * w + x) * 4) as usize;
                let r = pixels[off];
                lo = lo.min(r);
                hi = hi.max(r);
            }
        }
        hi.saturating_sub(lo)
    };

    // Case 1: Baseline no-DOF (`bEnableDOF = false`, `max_far = 0.0`).
    let (base_px, base_passes) = render_case(
        &mut pass,
        PostProcessSettings::default(),
        false,
        InventoryBackdropParams::disabled(),
    );
    assert_eq!(base_passes, 0);

    // Case 2: `bEnableDOF = false` with non-zero DOF params -> MUST be bit-identical to Case 1.
    let mut disabled_dof = PostProcessSettings::default();
    disabled_dof.enable_dof = false;
    disabled_dof.dof_focus_distance = 2_000.0;
    disabled_dof.dof_focus_inner_radius = 0.0;
    disabled_dof.dof_falloff_exponent = 1.0;
    disabled_dof.dof_max_far_blur_amount = 0.85;
    disabled_dof.dof_blur_kernel_size = 200.0;
    let (disabled_px, disabled_passes) = render_case(
        &mut pass,
        disabled_dof,
        false,
        InventoryBackdropParams::disabled(),
    );
    assert_eq!(disabled_passes, 0);
    assert_eq!(
        disabled_px, base_px,
        "bEnableDOF=false must be bit-identical to no-DOF"
    );

    // Case 3: `bEnableDOF = true` -> far region blurs strongly; in-focus, is_vm, & sky stay exact!
    // Use a positive `dof_focus_inner_radius` because BL2 treats `0.0` as disabled (e.g. `Glacial_P`
    // / `SouthernShelf_P` stock cooked `PostProcessVolume`s set `FocusInnerRadius = 0`).
    let mut dof_settings = PostProcessSettings::default();
    dof_settings.enable_dof = true;
    dof_settings.dof_focus_distance = 2_000.0;
    dof_settings.dof_focus_inner_radius = 100.0;
    dof_settings.dof_falloff_exponent = 1.0;
    dof_settings.dof_max_far_blur_amount = 0.85;
    dof_settings.dof_blur_kernel_size = 200.0;
    let (dof_px, dof_passes) = render_case(
        &mut pass,
        dof_settings.clone(),
        false,
        InventoryBackdropParams::disabled(),
    );
    assert_eq!(dof_passes, 3, "active World DOF must run 3-pass dof_tex pyramid");

    let base_far_contrast = region_contrast(&base_px, 40, 56);
    let dof_far_contrast = region_contrast(&dof_px, 40, 56);
    assert!(
        base_far_contrast >= 80,
        "expected sharp baseline stripe contrast >= 80, got {base_far_contrast}"
    );
    assert!(
        dof_far_contrast * 2 < base_far_contrast,
        "far region (z=10000 > focus=2000) must blend dof_tex smoothly (base={base_far_contrast}, dof={dof_far_contrast})"
    );
    assert_eq!(
        region_slice(&dof_px, 8, 24),
        region_slice(&base_px, 8, 24),
        "in-focus world pixels (z=500 < focus=2000) must remain 100% sharp"
    );
    assert_eq!(
        region_slice(&dof_px, 72, 88),
        region_slice(&base_px, 72, 88),
        "is_vm foreground viewmodel pixels must remain 100% sharp even over far background"
    );
    assert_eq!(
        region_slice(&dof_px, 104, 120),
        region_slice(&base_px, 104, 120),
        "sky pixels (d=0) must remain 100% artifact-free"
    );

    // Case 4: Integrated GPU perf profile gates World DOF off (0 passes, bit-identical to no-DOF)...
    let (igpu_px, igpu_passes) = render_case(
        &mut pass,
        dof_settings.clone(),
        true,
        InventoryBackdropParams::disabled(),
    );
    assert_eq!(igpu_passes, 0, "iGPU profile must gate World DOF off");
    assert_eq!(
        igpu_px, base_px,
        "iGPU gated World DOF must match no-DOF bit-identically"
    );

    // ...while existing uniform inventory blur remains 100% preserved even on iGPU!
    let (_inv_px, inv_passes) = render_case(
        &mut pass,
        dof_settings,
        true,
        InventoryBackdropParams::inventory(),
    );
    assert_eq!(
        inv_passes, 3,
        "Inventory uniform blur must remain preserved on iGPU profile"
    );

    // Case 5: `bEnableDOF = true` with `DOF_MaxFarBlurAmount = 0.0` -> gated off cleanly (0 passes).
    let mut zero_far_settings = PostProcessSettings::default();
    zero_far_settings.enable_dof = true;
    zero_far_settings.dof_focus_distance = 2_000.0;
    zero_far_settings.dof_max_far_blur_amount = 0.0;
    let (zero_far_px, zero_far_passes) = render_case(
        &mut pass,
        zero_far_settings,
        false,
        InventoryBackdropParams::disabled(),
    );
    assert_eq!(zero_far_passes, 0);
    assert_eq!(zero_far_px, base_px);

    let errs = errors.lock().expect("lock error sink");
    assert!(errs.is_empty(), "unexpected wgpu errors: {errs:?}");
}

// =================================================================================================
// 3. Synthetic Vignette Fallback & Decode/Upload Lifecycle Test
// =================================================================================================

#[test]
fn synthetic_vignette_fallback_and_upload_state_transitions() {
    let missing = ScratchDir::new("missing-vignette");
    assert!(
        decode_cooked_vignette_gray_from_dir(&missing.path().join("does_not_exist")).is_none(),
        "missing dir must fall back cleanly to None"
    );
    assert!(
        decode_cooked_vignette_gray_from_dir(missing.path()).is_none(),
        "empty dir without Startup.upk must fall back cleanly to None"
    );

    // Build a synthetic package containing inline PF_G8 `Common_Textures.Gray.Vignette_Gray` (8x4).
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
    let cls_pkg = b.add_import("Core", "Class", pkg_engine, "Package");
    let cls_tex2d = b.add_import("Core", "Class", pkg_engine, "Texture2D");

    let common_tex = b.add_export(cls_pkg, "Common_Textures", vec![0u8; 8]);
    let gray_grp = b.add_export(cls_pkg, "Gray", vec![0u8; 8]);
    b.set_outer(gray_grp, common_tex);

    let (tw, th) = (8u32, 4u32);
    let mut g8_pixels = Vec::with_capacity((tw * th) as usize);
    for y in 0..th {
        for x in 0..tw {
            g8_pixels.push(((x * 24 + y * 20).min(255)) as u8);
        }
    }
    let mut tex_pay = vec![0u8; PropertyPrefix::Ordinary.bytes()];
    tex_pay.extend(b.int_tag("SizeX", tw as i32));
    tex_pay.extend(b.int_tag("SizeY", th as i32));
    tex_pay.extend(b.enum_tag("Format", "EPixelFormat", "PF_G8"));
    tex_pay.extend(b.none());
    tex_pay.extend_from_slice(&[0u8; 16]); // UE3 Texture2D native prefix
    tex_pay.extend_from_slice(&1i32.to_le_bytes()); // 1 mip
    let byte_len = g8_pixels.len() as u32;
    tex_pay.extend_from_slice(&0u32.to_le_bytes()); // inline uncompressed flags
    tex_pay.extend_from_slice(&byte_len.to_le_bytes());
    tex_pay.extend_from_slice(&byte_len.to_le_bytes());
    tex_pay.extend_from_slice(&0u32.to_le_bytes());
    tex_pay.extend_from_slice(&g8_pixels);
    tex_pay.extend_from_slice(&tw.to_le_bytes());
    tex_pay.extend_from_slice(&th.to_le_bytes());

    let vig_exp = b.add_export(cls_tex2d, "Vignette_Gray", tex_pay);
    b.set_outer(vig_exp, gray_grp);

    let pkg_bytes = container(&b.build(), 0x20000);
    let pkg = Package::from_bytes(
        PathBuf::from("SyntheticStartup.upk"),
        "SyntheticStartup".to_string(),
        &pkg_bytes,
    )
    .expect("parse synthetic pkg");
    let decoded = decode_cooked_vignette_gray_from_package(&pkg, missing.path())
        .expect("decode synthetic Vignette_Gray");
    assert_eq!(decoded.mips.len(), 1);
    assert_eq!((decoded.mips[0].width, decoded.mips[0].height), (tw, th));

    if let Some((device, queue)) = request_headless_device() {
        let mut pass =
            PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb)
                .expect("pass");
        assert!(
            !pass.has_cooked_vignette(),
            "fresh PostProcessPass starts on analytic vignette fallback"
        );
        assert!(pass.set_vignette_texture(&device, &queue, Some(&decoded)));
        assert!(pass.has_cooked_vignette());
        assert!(!pass.set_vignette_texture(&device, &queue, None));
        assert!(!pass.has_cooked_vignette());
    }
}

// =================================================================================================
// 4. Real-Install Test (#[ignore]): Cooked Startup.upk Vignette_Gray + Glacial_P DOF Extraction
// =================================================================================================

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_vignette_gray_upload_and_glacial_p_dof_extraction() {
    let cooked = find_bl2_cooked_dir().expect(
        "BL2 CookedPCConsole not found via OW_BL2_ROOT/BL2_GAME_DIR/OW_GAME_DIR or Steam defaults",
    );

    // 1. Decode `Common_Textures.Gray.Vignette_Gray` from installed `Startup.upk` and upload.
    let vig_tex = decode_cooked_vignette_gray_from_dir(&cooked)
        .expect("Startup.upk must decode Common_Textures.Gray.Vignette_Gray");
    let top_mip = vig_tex
        .mips
        .iter()
        .find(|m| m.width > 0 && m.height > 0 && m.rgba.len() == (m.width * m.height * 4) as usize)
        .expect("Vignette_Gray must have at least one valid RGBA8 mip");
    assert_eq!(
        (top_mip.width, top_mip.height),
        (VIGNETTE_WIDTH, VIGNETTE_HEIGHT),
        "cooked Vignette_Gray top mip must be 256x128"
    );

    let (device, queue) =
        request_headless_device().expect("headless wgpu device required for vignette upload");
    let mut pass =
        PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb).expect("pass");
    assert!(!pass.has_cooked_vignette());
    assert!(
        pass.set_vignette_texture(&device, &queue, Some(&vig_tex)),
        "set_vignette_texture must succeed for real cooked Vignette_Gray"
    );
    assert!(
        pass.has_cooked_vignette(),
        "has_cooked_vignette() must be true after cooked Vignette_Gray upload"
    );

    // 2. Load `Glacial_P` from local install and verify cooked `bEnableDOF` & `DOF_FocusDistance`.
    let mut defs = DefStore::open(
        cooked.clone(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("DefStore::open");
    let mut space = ObjectSpace::new();
    let glacial_pkg = PackageName::parse("Glacial_P").expect("parse Glacial_P");
    let scene = Scene::load(
        &mut defs,
        &mut space,
        &SceneAssets::new(cooked.clone()),
        &glacial_pkg,
    )
    .expect("Scene::load Glacial_P");
    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    assert!(
        lights.errors.is_empty(),
        "Glacial_P SceneLights::read errors: {:?}",
        lights.errors
    );
    let pp = lights
        .post_process
        .as_ref()
        .expect("Glacial_P must decode global PostProcessSettings");
    eprintln!(
        "[wave8b real-install] Glacial_P post_process: enable_dof={}, focus={}, inner={}, falloff={}, max_far={}, kernel={}, screen_blend={}",
        pp.enable_dof,
        pp.dof_focus_distance,
        pp.dof_focus_inner_radius,
        pp.dof_falloff_exponent,
        pp.dof_max_far_blur_amount,
        pp.dof_blur_kernel_size,
        pp.bloom_screen_blend_threshold
    );
    assert!(pp.enable_dof, "Glacial_P must extract bEnableDOF == true");
    assert!(
        (pp.dof_focus_distance - 20_000.0).abs() < 1e-2,
        "Glacial_P must extract DOF_FocusDistance == 20000.0, got {}",
        pp.dof_focus_distance
    );
    assert!(
        (pp.dof_max_far_blur_amount - 0.8).abs() < 1e-3,
        "Glacial_P must extract DOF_MaxFarBlurAmount == 0.8, got {}",
        pp.dof_max_far_blur_amount
    );
    assert!(
        (pp.bloom_screen_blend_threshold - 10.0).abs() < 1e-3,
        "Glacial_P must extract Bloom_ScreenBlendThreshold == 10.0, got {}",
        pp.bloom_screen_blend_threshold
    );
    let sanitized_pp = pp.sanitized();
    assert!(
        sanitized_pp.dof_falloff_exponent.is_finite() && sanitized_pp.dof_falloff_exponent >= 1.0,
        "sanitized Glacial_P DOF_FalloffExponent must not collapse to 0.0/0.1, got {}",
        sanitized_pp.dof_falloff_exponent
    );

    // Push extracted settings into PostProcessPass and verify world DOF activates cleanly.
    pass.config_mut().hdr_enabled = true;
    pass.set_world_dof_and_bloom_from_settings(pp);
    assert!(pass.config().effective_world_dof_active());
}
