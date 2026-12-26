//! Wave 30 (`w30-aurora-sky`) synthetic unit, static WGSL safety audit, and headless-wgpu
//! offscreen `Rgba16Float` GPU readback E2E tests for night-sky aurora borealis ribbons:
//! 1. `AuroraSkyParams::default()`, `sanitized()`, and `from_celestial_sky()` reject NaN, ±Inf,
//!    and negative values while clamping `intensity` to `[0.0, 2.0]` and wrapping `ribbon_phase`
//!    into `[0.0, 1.0)`.
//! 2. `scene_wgsl_source()` compiles cleanly via wgpu/naga with zero validation errors and passes
//!    a static audit verifying zero unguarded `pow(`, zero bare `normalize(`, and zero eager
//!    `select(1.0 / ...)` / `select((1.0 - exp...) / x, ...)` division hazards.
//! 3. Offscreen `Rgba16Float` GPU render via `SceneRenderer::capture_hdr_rgba16f` proves:
//!    - (a) `intensity = 0.0` (and `<= 1e-5`) is 100% bit-identical to the default sky.
//!    - (b) `intensity = 0.85` produces finite, smooth, non-blown-out upper-hemisphere aurora
//!      luminance strictly above the horizon (`z > 0.08`) while leaving below-horizon sky
//!      (`z < 0.0`) 100% bit-identical to default.
//!    - (c) `ribbon_phase` drift and `ArcticGlacial` vs `PandoranHighlands` palettes visibly
//!      modulate the upper-hemisphere ribbons without touching below-horizon pixels.
//!
//! AI-assisted (Antigravity / swarm worker w30-aurora-sky). 100% synthetic fixtures
//! (`AGENTS.md` Rule 9). All host shader tunings remain `UNVERIFIED` against live
//! `Borderlands2.exe` (`AGENTS.md` Rule 7).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
use ow_assets::scene::{
    ActorPose, ComponentPose, ExportKey, HiddenFlags, MaterialStatus, MeshStatus, Placement, Pose,
    SceneMaterial, SceneMesh, SceneTexture,
};
use ow_assets::texture::TextureAsset;
use ow_core::units::Rotator;
use ow_host::camera::FlyCamera;
use ow_host::daynight::{
    AURORA_GLACIAL_PRIMARY_RGB, AURORA_GLACIAL_SECONDARY_RGB, AURORA_HIGHLANDS_PRIMARY_RGB,
    AURORA_HIGHLANDS_SECONDARY_RGB, CelestialSkyState, PandoraSkyPreset,
};
use ow_host::draw::DrawPlan;
use ow_host::executor::block_on;
use ow_host::material::{Blend, MaterialInfo, MaterialLibrary, SkyInputs};
use ow_host::render::{
    AuroraSkyParams, FogParams, Lighting, SceneRenderer, scene_wgsl_source,
};
use ow_host::scene::{Scene, SceneAssets};
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

/// Serializes EVERY headless `wgpu::Instance` / `request_device` test so Windows WARP never
/// crashes with `0xc0000005` under concurrent adapter creation.
static GPU_LOCK: Mutex<()> = Mutex::new(());

type ValidationErrors = Arc<Mutex<Vec<String>>>;

fn headless_gpu() -> Option<(wgpu::Device, wgpu::Queue, ValidationErrors)> {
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
    let (device, queue) =
        block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
    let errors = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));
    Some((device, queue, errors))
}

fn assert_no_gpu_errors(errors: &ValidationErrors) {
    let list = errors
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|e| e.into_inner().clone());
    assert!(
        list.is_empty(),
        "expected zero wgpu validation/uncaptured errors, got: {list:?}"
    );
}

fn solid_rgba_texture(name: &str, rgba: [u8; 4]) -> Result<TextureAsset, String> {
    let bgra = [rgba[2], rgba[1], rgba[0], rgba[3]];
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let class = b.add_import("Core", "Class", 0, "Texture2D");
    let mut payload = words(&[0]);
    let detail = b.fname("EPixelFormat", 0);
    let value = b.fname("PF_A8R8G8B8", 0);
    payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    payload.extend(words(&[2]));
    for size in [2u32, 1] {
        let bytes = size * size * 4;
        payload.extend(words(&[0, bytes, bytes, 0]));
        for _ in 0..(size * size) {
            payload.extend_from_slice(&bgra);
        }
        payload.extend(words(&[size, size]));
    }
    b.add_export(class, name, payload);
    let package = Package::from_decoded(Default::default(), "tex".into(), b.build())
        .map_err(|e| e.to_string())?;
    ow_assets::texture::read_texture(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
        .map_err(|e| e.to_string())
}

fn full_hemisphere_sky_mesh() -> MeshAsset {
    // Vertical backdrop placed at x = +500 spanning y in [-900, +900] and z in [-650, +750]
    // so a level camera at origin looking along +X sees both below-horizon (z < 0) and
    // upper-hemisphere (z > 0.08) sky directions cleanly in a single frame.
    let corners: [([f32; 3], [f32; 2]); 4] = [
        ([0.0, -900.0, -650.0], [0.0, 0.95]),
        ([0.0, 900.0, -650.0], [1.0, 0.95]),
        ([0.0, 900.0, 750.0], [1.0, 0.05]),
        ([0.0, -900.0, 750.0], [0.0, 0.05]),
    ];
    let mut lod = MeshLod::default();
    lod.uv_set_count = 1;
    lod.index_width = 4;
    lod.vertices = corners
        .into_iter()
        .map(|(position, uv)| {
            let mut v = MeshVertex::default();
            v.position = position;
            v.normal = [-1.0, 0.0, 0.0];
            v.uvs = vec![uv];
            v
        })
        .collect();
    lod.indices = vec![0, 1, 2, 0, 2, 3];
    let mut section = MeshSection::default();
    section.first_index = 0;
    section.face_count = 2;
    section.min_vertex = 0;
    section.max_vertex = 3;
    lod.sections = vec![section];

    let mut asset = MeshAsset::default();
    asset.lods.push(lod);
    asset
}

fn build_full_hemisphere_sky_plan() -> DrawPlan {
    let mut scene = Scene::empty("SynthWave30Sky_P", SceneAssets::new(PathBuf::new()));
    scene.meshes.insert(
        "Synth.Wave30SkyQuad".to_string(),
        SceneMesh {
            holder: None,
            status: MeshStatus::Decoded(full_hemisphere_sky_mesh()),
            section_materials: vec![None],
        },
    );
    for tp in ["Tex.SkyStrip", "Tex.Clouds"] {
        scene.textures.insert(
            tp.to_string(),
            SceneTexture {
                class: "Engine.Texture2D".to_string(),
                holder: None,
            },
        );
    }
    let mat_path = "Mats.SynthWave30AuroraSky";
    scene.materials.insert(
        mat_path.to_string(),
        SceneMaterial {
            class: "Engine.MaterialInstanceConstant".to_string(),
            parent: None,
            textures: Vec::new(),
            two_sided: Some(true),
            status: MaterialStatus::Read,
        },
    );
    let mut library = MaterialLibrary::default();
    let mut info = MaterialInfo::empty();
    info.blend = Blend::Opaque;
    info.lighting_model = Some("MLM_Unlit".to_string());
    library.materials.insert(mat_path.to_string(), info);

    scene.placements.insert(
        ExportKey {
            level: 0,
            export: 1,
        },
        Placement {
            path: "TheWorld.PersistentLevel.StaticMeshActor_0.StaticMeshComponent0".to_string(),
            owner_class: "Engine.StaticMeshActor".to_string(),
            mesh: "Synth.Wave30SkyQuad".to_string(),
            pose: Pose::Attached {
                actor: ActorPose {
                    location: [500.0, 0.0, 0.0],
                    rotation: Rotator::default(),
                    draw_scale: 1.0,
                    draw_scale3d: [1.0, 1.0, 1.0],
                },
                component: ComponentPose {
                    translation: [0.0, 0.0, 0.0],
                    rotation: Rotator::default(),
                    scale: 1.0,
                    scale3d: [1.0, 1.0, 1.0],
                },
            },
            hidden: HiddenFlags {
                hidden_game: false,
                owner_hidden: false,
            },
            materials: vec![Some(mat_path.to_string())],
        },
    );

    let mut plan = DrawPlan::build_with(&scene, Some(&library));
    let slot = plan
        .slots
        .iter_mut()
        .find(|s| s.path == mat_path)
        .expect("synthetic sky material slot must exist");
    slot.unlit = true;
    slot.constant = Some([1.0, 1.0, 1.0]);
    slot.sky = Some(SkyInputs::new(
        "Tex.SkyStrip".into(),
        "Tex.Clouds".into(),
        64.0,
        1.0,
        1.0,
        0.4,
    ));
    plan
}

fn pixel_bits_eq(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0].to_bits() == b[0].to_bits()
        && a[1].to_bits() == b[1].to_bits()
        && a[2].to_bits() == b[2].to_bits()
        && a[3].to_bits() == b[3].to_bits()
}

fn luma(px: [f32; 4]) -> f32 {
    0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2]
}

#[test]
fn aurora_sky_params_default_sanitized_and_daynight_integration() {
    // 1. Default has zero aurora intensity so daytime frames early-skip cleanly.
    let def = AuroraSkyParams::default();
    assert_eq!(def.intensity, 0.0);
    assert_eq!(def.ribbon_phase, 0.0);
    assert_eq!(def.primary_rgb, AURORA_GLACIAL_PRIMARY_RGB);
    assert_eq!(def.secondary_rgb, AURORA_GLACIAL_SECONDARY_RGB);

    // 2. Non-finite (NaN / ±Inf) and negative values sanitize cleanly to finite non-negative bounds.
    let bad = AuroraSkyParams {
        primary_rgb: [f32::NAN, -0.5, f32::INFINITY],
        secondary_rgb: [f32::NEG_INFINITY, 99.0, -10.0],
        ribbon_phase: f32::NAN,
        intensity: f32::INFINITY,
    }
    .sanitized();
    assert_eq!(bad.primary_rgb, [0.0, 0.0, 0.0]);
    assert_eq!(bad.secondary_rgb, [0.0, 2.0, 0.0]);
    assert_eq!(bad.ribbon_phase, 0.0);
    assert_eq!(bad.intensity, 0.0);

    // 3. Negative intensity clamps to 0.0; intensity > 2.0 clamps to 2.0; finite phase wraps to [0, 1).
    let neg_i = AuroraSkyParams {
        intensity: -0.75,
        ribbon_phase: -0.25,
        ..def
    }
    .sanitized();
    assert_eq!(neg_i.intensity, 0.0);
    assert!((neg_i.ribbon_phase - 0.75).abs() < 1e-6);

    let hi_i = AuroraSkyParams {
        intensity: 7.5,
        ribbon_phase: 2.35,
        ..def
    }
    .sanitized();
    assert_eq!(hi_i.intensity, 2.0);
    assert!((hi_i.ribbon_phase - 0.35).abs() < 1e-5);

    let tiny_neg_phase = AuroraSkyParams {
        ribbon_phase: -1e-30,
        ..def
    }
    .sanitized();
    assert!(
        (0.0..1.0).contains(&tiny_neg_phase.ribbon_phase),
        "wrapped phase must stay strictly in [0, 1), got {}",
        tiny_neg_phase.ribbon_phase
    );

    // 4. `from_celestial_sky` bridges `daynight::CelestialSkyState` for ArcticGlacial vs PandoranHighlands.
    let glacial_night = CelestialSkyState::evaluate(PandoraSkyPreset::ArcticGlacial, 23.0, 12.0);
    let glacial_params = AuroraSkyParams::from_celestial_sky(&glacial_night);
    assert_eq!(glacial_params.primary_rgb, AURORA_GLACIAL_PRIMARY_RGB);
    assert_eq!(glacial_params.secondary_rgb, AURORA_GLACIAL_SECONDARY_RGB);
    assert!(glacial_params.intensity > 0.0);

    let highlands_night =
        CelestialSkyState::evaluate(PandoraSkyPreset::PandoranHighlands, 23.0, 12.0);
    let highlands_params = AuroraSkyParams::from_celestial_sky(&highlands_night);
    assert_eq!(highlands_params.primary_rgb, AURORA_HIGHLANDS_PRIMARY_RGB);
    assert_eq!(highlands_params.secondary_rgb, AURORA_HIGHLANDS_SECONDARY_RGB);

    let glacial_noon = CelestialSkyState::evaluate(PandoraSkyPreset::ArcticGlacial, 12.0, 12.0);
    let noon_params = AuroraSkyParams::from_celestial_sky(&glacial_noon);
    assert_eq!(noon_params.intensity, 0.0, "midday aurora intensity must be 0.0");
}

#[test]
fn scene_wgsl_compiles_cleanly_and_has_zero_math_hazards() {
    let src = scene_wgsl_source();

    // 1. Static zero-unguarded-pow check across every `pow(` call in the scene WGSL source.
    for (idx, line) in src.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        let mut cursor = code;
        while let Some(pos) = cursor.find("pow(") {
            let after = &cursor[pos + 4..];
            let guarded = after.starts_with("max(") || after.starts_with("cos_safe");
            assert!(
                guarded,
                "unguarded pow() at scene shader line {}: {}",
                idx + 1,
                line.trim()
            );
            cursor = after;
        }
    }

    // 2. Static zero-bare-normalize check (every 3D normalize must go through `safe_normalize3`).
    for (idx, line) in src.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        let mut cursor = code;
        while let Some(pos) = cursor.find("normalize(") {
            let prev = if pos > 0 {
                code.as_bytes()[pos - 1]
            } else {
                b' '
            };
            let is_ident_part = prev.is_ascii_alphanumeric() || prev == b'_';
            assert!(
                is_ident_part,
                "bare normalize() hazard at scene shader line {}: {}",
                idx + 1,
                line.trim()
            );
            cursor = &cursor[pos + 10..];
        }
    }

    // 3. Static check against eager `select(1.0 / ...)` and `select((1.0 - exp...) / x, ...)` hazards.
    assert!(
        !src.contains("select(1.0 / dz,"),
        "found eager select(1.0 / dz, ...) div-by-zero hazard in scene shader"
    );
    assert!(
        !src.contains("select((1.0 - exp(-x)) / x,")
            && !src.contains("select((1.0 - exp2(-x)) / x,"),
        "found eager 0/0 select((1.0 - exp(-x)) / x, ...) hazard in scene shader"
    );
    assert!(src.contains("fn unpack_aurora_rgb10("));
    assert!(src.contains("dynamic_lights.count.y"));
    assert!(src.contains("dynamic_lights.count.z"));
    assert!(src.contains("fn eval_glacial_aurora("));

    // 4. Live wgpu / naga WGSL compilation check serialized under GPU_LOCK.
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, _queue, errors)) = headless_gpu() else {
        return;
    };
    let _module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wave30 scene shader validation"),
        source: wgpu::ShaderSource::Wgsl(src.into()),
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    assert_no_gpu_errors(&errors);
}

#[test]
fn offscreen_rgba16f_sky_daytime_bit_identical_and_night_aurora_bounds() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    let plan = build_full_hemisphere_sky_plan();
    let mut lighting = Lighting::viewer();
    lighting.sun_direction = [0.92, 0.0, 0.39];
    lighting.sun = [1.0, 0.98, 0.96];
    lighting.sky_upper = [0.08, 0.16, 0.36];
    lighting.sky_lower = [0.04, 0.06, 0.14];
    lighting.exposure = 1.0;
    lighting.fog = FogParams::disabled();

    let mut textures = |path: &str| {
        if path == "Tex.SkyStrip" {
            solid_rgba_texture("SynthSkyStrip", [16, 36, 82, 255]) // dark cobalt night-sky strip
        } else {
            solid_rgba_texture("SynthClouds", [0, 0, 0, 255]) // clear cloudless sky
        }
    };
    let mut renderer = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan,
        lighting,
        &mut textures,
    )
    .expect("create wave30 sky SceneRenderer");
    renderer.set_ink_outlines(false);
    renderer.set_hdr_post_process(false);

    // Default aurora_sky() has intensity == 0.0.
    assert_eq!(renderer.aurora_sky().intensity, 0.0);

    // Level camera looking along +X (pitch 0): rows y < H/2 look above horizon (z > 0),
    // rows y > H/2 look below horizon (z < 0).
    let (w, h) = (96u32, 96u32);
    let cam = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = cam.view_projection(w, h).expect("view_projection");

    // (a) Default render vs explicit intensity = 0.0 vs intensity = 1e-6 (<= 1e-5 early-skip).
    let hdr_default = renderer
        .capture_hdr_rgba16f(&device, &queue, (w, h), &vp, cam.position)
        .expect("capture default Rgba16Float");
    assert_eq!(hdr_default.len(), (w * h) as usize);

    renderer.set_aurora_sky(AuroraSkyParams::default());
    assert_eq!(renderer.aurora_sky().intensity, 0.0);
    let hdr_zero = renderer
        .capture_hdr_rgba16f(&device, &queue, (w, h), &vp, cam.position)
        .expect("capture intensity=0 Rgba16Float");
    for (idx, (&a, &b)) in hdr_zero.iter().zip(hdr_default.iter()).enumerate() {
        assert!(
            pixel_bits_eq(a, b),
            "intensity=0.0 must be bit-identical to default sky at pixel {idx}: got {a:?} vs {b:?}"
        );
    }

    renderer.set_aurora_sky(AuroraSkyParams {
        intensity: 1e-6,
        ribbon_phase: 0.37,
        ..Default::default()
    });
    let hdr_eps = renderer
        .capture_hdr_rgba16f(&device, &queue, (w, h), &vp, cam.position)
        .expect("capture intensity=1e-6 Rgba16Float");
    for (idx, (&a, &b)) in hdr_eps.iter().zip(hdr_default.iter()).enumerate() {
        assert!(
            pixel_bits_eq(a, b),
            "intensity<=1e-5 must early-skip bit-identically at pixel {idx}: got {a:?} vs {b:?}"
        );
    }

    // (b) Active ArcticGlacial aurora at intensity = 0.85.
    let glacial_params = AuroraSkyParams {
        primary_rgb: AURORA_GLACIAL_PRIMARY_RGB,
        secondary_rgb: AURORA_GLACIAL_SECONDARY_RGB,
        ribbon_phase: 0.15,
        intensity: 0.85,
    };
    renderer.set_aurora_sky(glacial_params);
    assert_eq!(renderer.aurora_sky(), glacial_params);

    let hdr_glacial = renderer
        .capture_hdr_rgba16f(&device, &queue, (w, h), &vp, cam.position)
        .expect("capture ArcticGlacial aurora Rgba16Float");

    let mut upper_lifted_pixels = 0usize;
    let mut upper_emerald_pixels = 0usize;
    let mut max_upper_lift = 0.0f32;
    let mut max_channel_val = 0.0f32;
    let mut max_neighbor_step = 0.0f32;

    // Horizon sits at y = h/2 = 48. With ~70 deg vertical FOV, z > 0.08 begins near y <= 41
    // and below-horizon (z < 0.0) is strictly y >= 50.
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) as usize;
            let px = hdr_glacial[idx];
            let base = hdr_default[idx];
            for ch in px {
                assert!(
                    ch.is_finite() && ch >= 0.0,
                    "aurora Rgba16Float pixel ({x},{y}) must be finite and non-negative, got {px:?}"
                );
                max_channel_val = max_channel_val.max(ch);
            }
            if y >= (h / 2) + 2 {
                // Strictly below horizon (ray_dir.z < 0.0): must be 100% bit-identical to default!
                assert!(
                    pixel_bits_eq(px, base),
                    "below-horizon pixel ({x},{y}) must be untouched by aurora: got {px:?} vs {base:?}"
                );
            } else if y < (h / 2) - 8 {
                let d_luma = luma(px) - luma(base);
                if d_luma > 0.015 {
                    upper_lifted_pixels += 1;
                }
                if px[1] - base[1] > 0.02 && px[1] > px[0] {
                    upper_emerald_pixels += 1;
                }
                max_upper_lift = max_upper_lift.max(d_luma);
                if x + 1 < w {
                    let right = hdr_glacial[(y * w + x + 1) as usize];
                    let step = (luma(px) - luma(right)).abs();
                    max_neighbor_step = max_neighbor_step.max(step);
                }
            }
        }
    }

    assert!(
        upper_lifted_pixels >= 120,
        "intensity=0.85 must illuminate a broad upper-hemisphere aurora ribbon, got {upper_lifted_pixels} pixels"
    );
    assert!(
        upper_emerald_pixels >= 80,
        "ArcticGlacial aurora must exhibit emerald-cyan upper-hemisphere lift, got {upper_emerald_pixels} pixels"
    );
    assert!(
        max_upper_lift > 0.04 && max_upper_lift < 1.25,
        "aurora upper-hemisphere luminance lift must be visible yet non-blown-out, got {max_upper_lift}"
    );
    assert!(
        max_channel_val < 2.0,
        "aurora HDR channels must stay physically bounded (< 2.0), got {max_channel_val}"
    );
    assert!(
        max_neighbor_step < 0.20,
        "aurora curtains must be smooth across adjacent pixels, max neighbor luma step = {max_neighbor_step}"
    );

    // (c) Phase modulation shifts the upper-hemisphere ribbons smoothly while keeping below-horizon untouched.
    renderer.set_aurora_sky(AuroraSkyParams {
        ribbon_phase: 0.55,
        ..glacial_params
    });
    let hdr_phase2 = renderer
        .capture_hdr_rgba16f(&device, &queue, (w, h), &vp, cam.position)
        .expect("capture phase-shifted aurora Rgba16Float");
    let mut phase_diff_sum = 0.0f64;
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) as usize;
            let px = hdr_phase2[idx];
            if y >= (h / 2) + 2 {
                assert!(pixel_bits_eq(px, hdr_default[idx]));
            } else if y < (h / 2) - 8 {
                phase_diff_sum += f64::from((luma(px) - luma(hdr_glacial[idx])).abs());
            }
        }
    }
    assert!(
        phase_diff_sum > 2.0,
        "advancing ribbon_phase must animate upper-hemisphere aurora curtains (sum diff = {phase_diff_sum})"
    );

    // (d) PandoranHighlands palette differs chromatically from ArcticGlacial while keeping below-horizon untouched.
    renderer.set_aurora_params(AuroraSkyParams {
        primary_rgb: AURORA_HIGHLANDS_PRIMARY_RGB,
        secondary_rgb: AURORA_HIGHLANDS_SECONDARY_RGB,
        ribbon_phase: 0.15,
        intensity: 0.85,
    });
    let hdr_highlands = renderer
        .capture_hdr_rgba16f(&device, &queue, (w, h), &vp, cam.position)
        .expect("capture PandoranHighlands aurora Rgba16Float");
    let mut palette_diff_sum = 0.0f64;
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) as usize;
            let px = hdr_highlands[idx];
            if y >= (h / 2) + 2 {
                assert!(pixel_bits_eq(px, hdr_default[idx]));
            } else if y < (h / 2) - 8 {
                palette_diff_sum += f64::from(
                    (px[0] - hdr_glacial[idx][0]).abs()
                        + (px[1] - hdr_glacial[idx][1]).abs()
                        + (px[2] - hdr_glacial[idx][2]).abs(),
                );
            }
        }
    }
    assert!(
        palette_diff_sum > 1.0,
        "switching ArcticGlacial -> PandoranHighlands palette must change upper-sky RGB (diff = {palette_diff_sum})"
    );

    // (e) Non-finite / negative params passed to `set_aurora_sky` sanitize to zero emission (bit-identical to default).
    renderer.set_aurora_sky(AuroraSkyParams {
        primary_rgb: [f32::NAN, -1.0, f32::INFINITY],
        secondary_rgb: [f32::NEG_INFINITY, 0.5, f32::NAN],
        ribbon_phase: f32::NAN,
        intensity: f32::INFINITY,
    });
    assert_eq!(renderer.aurora_sky().intensity, 0.0);
    let hdr_sanitized = renderer
        .capture_hdr_rgba16f(&device, &queue, (w, h), &vp, cam.position)
        .expect("capture sanitized aurora Rgba16Float");
    for (idx, (&a, &b)) in hdr_sanitized.iter().zip(hdr_default.iter()).enumerate() {
        assert!(
            pixel_bits_eq(a, b),
            "sanitized NaN/Inf aurora params must match default sky bit-identically at pixel {idx}"
        );
    }

    assert_no_gpu_errors(&errors);
}
