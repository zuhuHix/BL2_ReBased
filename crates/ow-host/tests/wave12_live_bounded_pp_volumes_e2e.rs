//! Wave 12 #5 — End-to-End Verification for Live Per-Camera Bounded `PostProcessVolume` Blending
//! in `--play` (`crates/ow-host/src/play/drawer/{impl_drawer,draw_world,impl_play_drawer}.rs`):
//!
//! 1. Walking from outside into a bounded interior `PostProcessVolume` (matching Claptrap's Place /
//!    Liar's Berg / Sanctuary interior priority stacking) smoothly blends active
//!    `PostProcessSettings` (`mid_tones`, `bloom_scale`, `tonemapper_scale`, `rim_shader_color`)
//!    over `1 - exp(-dt / 0.25)` (**UNVERIFIED** host blend rate) instead of popping in 1 frame,
//!    and smoothly transitions back when walking outside;
//! 2. Idle frames once converged perform ZERO redundant uploads (`camera_post_process_upload_count`
//!    stays constant and `sync_camera_post_process_with_dt` returns `false`);
//! 3. Empty `bounded_post_process_volumes` is a fast no-op;
//! 4. Non-finite (`NaN` / `±Inf`) camera coordinates never panic and never corrupt active interior
//!    post-process; teleports (`> 512 uu`) snap cleanly in 1 frame; map reload/travel via
//!    `set_scene_lights_post_process` / `reset_camera_post_process_transition` resets transition
//!    state cleanly so old map volumes never bleed into the new map;
//! 5. Headless GPU `PlayDrawer::attach` + `Drawer::encode` E2E verification proves live
//!    `SceneRenderer::post_process().config().settings` transitions smoothly without stomping
//!    active `--live-tune` `PostProcessLiveOverrides` and with zero wgpu validation errors.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). All fixtures are 100% synthetic (`AGENTS.md` Rule 9).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
use ow_assets::scene::{
    ActorPose, ComponentPose, ExportKey, HiddenFlags, MeshStatus, Placement as ScenePlacement,
    Pose as ScenePose, SceneMesh,
};
use ow_core::units::Rotator;
use ow_host::draw::DrawPlan;
use ow_host::executor::block_on;
use ow_host::lighting::{BoundedPostProcessVolume, PostProcessSettings, SceneLights};
use ow_host::movement::{Brush, CollisionWorld, MovementParams, Mover};
use ow_host::play::{PlayDrawReport, PlayDrawer, PlayStats, PlayWorld};
use ow_host::postprocess::PostProcessLiveOverrides;
use ow_host::render::{Drawer, FogParams, Lighting};
use ow_host::scene::{Scene, SceneAssets};
use ow_host::sim::Simulation;

const DT_60_HZ: f32 = 1.0 / 60.0;

fn synthetic_outdoor_and_interior_lights() -> SceneLights {
    let mut outdoor = PostProcessSettings::default();
    outdoor.source = "SynthGlacial_P:TheWorld.PersistentLevel.WorldInfo_0".into();
    outdoor.bloom_scale = 1.0;
    outdoor.tonemapper_scale = 1.4;
    outdoor.mid_tones = [1.0, 1.0, 1.0];
    outdoor.rim_shader_color = None;
    outdoor.has_explicit_settings = true;

    let mut claptrap_place = PostProcessSettings::default();
    claptrap_place.source = "SynthGlacial_P:TheWorld.PersistentLevel.PostProcessVolume_0".into();
    claptrap_place.b_unbound = false;
    claptrap_place.priority = 1.0;
    claptrap_place.bloom_scale = 0.4;
    claptrap_place.tonemapper_scale = 0.8;
    claptrap_place.mid_tones = [1.0, 1.0, 0.8];
    claptrap_place.rim_shader_color = Some([0.85, 0.60, 0.35]);
    claptrap_place.has_explicit_settings = true;

    let mut sanctuary_inner = PostProcessSettings::default();
    sanctuary_inner.source = "SynthGlacial_P:TheWorld.PersistentLevel.PostProcessVolume_1".into();
    sanctuary_inner.b_unbound = false;
    sanctuary_inner.priority = 5.0;
    sanctuary_inner.bloom_scale = 0.25;
    sanctuary_inner.tonemapper_scale = 2.0;
    sanctuary_inner.mid_tones = [0.95, 0.90, 1.05];
    sanctuary_inner.has_explicit_settings = true;

    let mut lights = SceneLights::default();
    lights.world_info_post_process = Some(outdoor);
    // Outer interior room: x in [100, 400], y in [-150, 150], z in [0, 250].
    lights
        .bounded_post_process_volumes
        .push(BoundedPostProcessVolume::new(
            claptrap_place,
            [100.0, -150.0, 0.0],
            [400.0, 150.0, 250.0],
            0.0,
        ));
    // Higher-priority nested room: x in [250, 380], y in [-80, 80], z in [0, 220].
    lights
        .bounded_post_process_volumes
        .push(BoundedPostProcessVolume::new(
            sanctuary_inner,
            [250.0, -80.0, 0.0],
            [380.0, 80.0, 220.0],
            0.0,
        ));
    lights
}

fn synthetic_quad_plan() -> DrawPlan {
    let mut scene = Scene::empty("SynthWave12PP_P", SceneAssets::new(PathBuf::new()));
    let mut lod = MeshLod::default();
    for pos in [
        [0.0f32, -60.0, -60.0],
        [0.0, 60.0, -60.0],
        [0.0, 0.0, 80.0],
    ] {
        let mut v = MeshVertex::default();
        v.position = pos;
        v.normal = [-1.0, 0.0, 0.0];
        v.uvs = vec![[0.0, 0.0]];
        lod.vertices.push(v);
    }
    lod.indices = vec![0, 1, 2];
    let mut sec = MeshSection::default();
    sec.first_index = 0;
    sec.face_count = 1;
    sec.min_vertex = 0;
    sec.max_vertex = 2;
    lod.sections.push(sec);
    lod.index_width = 2;
    lod.uv_set_count = 1;

    let mut mesh = MeshAsset::default();
    mesh.path = "Meshes.Wave12PPQuad".into();
    mesh.lods.push(lod);

    scene.meshes.insert(
        "Meshes.Wave12PPQuad".into(),
        SceneMesh {
            holder: None,
            status: MeshStatus::Decoded(mesh),
            section_materials: vec![None],
        },
    );
    scene.placements.insert(
        ExportKey {
            level: 0,
            export: 1,
        },
        ScenePlacement {
            path: "TheWorld.PersistentLevel.StaticMeshActor_0.StaticMeshComponent_0".into(),
            owner_class: "Engine.StaticMeshActor".into(),
            mesh: "Meshes.Wave12PPQuad".into(),
            pose: ScenePose::Attached {
                actor: ActorPose {
                    location: [200.0, 0.0, 80.0],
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
            materials: Vec::new(),
        },
    );
    DrawPlan::build(&scene)
}

fn request_test_gpu() -> Option<(wgpu::Device, wgpu::Queue, Arc<Mutex<Vec<String>>>)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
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
    let mut required_features = wgpu::Features::empty();
    if adapter
        .features()
        .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
    {
        required_features |= wgpu::Features::TEXTURE_COMPRESSION_BC;
    }
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("wave12-ppvol-test-device"),
        required_features,
        required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .ok()?;
    let errors = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));
    Some((device, queue, errors))
}

fn create_color_target(
    device: &wgpu::Device,
    size: (u32, u32),
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave12-ppvol color target"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = tex.create_view(&Default::default());
    (tex, view)
}

#[test]
fn doorway_transition_blends_smoothly_converges_and_performs_zero_idle_uploads() {
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report)
        .with_map_name("Glacial_P")
        .with_scene_lights_post_process(synthetic_outdoor_and_interior_lights());

    // 1. First frame outside snaps immediately to outdoor WorldInfo settings.
    assert!(drawer.sync_camera_post_process_with_dt([50.0, 0.0, 80.0], DT_60_HZ));
    let first = drawer
        .active_camera_post_process()
        .expect("initial outdoor settings")
        .clone();
    assert!((first.bloom_scale - 1.0).abs() < 1e-5);
    assert!((first.tonemapper_scale - 1.4).abs() < 1e-5);
    assert!((first.mid_tones[2] - 1.0).abs() < 1e-5);
    assert_eq!(drawer.camera_post_process_upload_count(), 1);

    // 2. Idle frames outdoors perform ZERO redundant uploads.
    for _ in 0..30 {
        assert!(!drawer.sync_camera_post_process_with_dt([55.0, 0.0, 80.0], DT_60_HZ));
    }
    assert_eq!(drawer.camera_post_process_upload_count(), 1);

    // 3. Walk across doorway into Claptrap's Place (small step < 512 uu teleport guard):
    //    first indoor frame MUST blend smoothly (strictly between outdoor and indoor, no 1-frame pop!).
    assert!(drawer.sync_camera_post_process_with_dt([140.0, 0.0, 80.0], DT_60_HZ));
    let mid_frame = drawer
        .active_camera_post_process()
        .expect("blending indoor settings")
        .clone();
    assert!(
        mid_frame.bloom_scale < 1.0 && mid_frame.bloom_scale > 0.4,
        "expected smooth bloom blend between 1.0 and 0.4, got {}",
        mid_frame.bloom_scale
    );
    assert!(
        mid_frame.tonemapper_scale < 1.4 && mid_frame.tonemapper_scale > 0.8,
        "expected smooth tonemapper blend between 1.4 and 0.8, got {}",
        mid_frame.tonemapper_scale
    );
    assert!(
        mid_frame.mid_tones[2] < 1.0 && mid_frame.mid_tones[2] > 0.8,
        "expected smooth mid_tones.b blend between 1.0 and 0.8, got {}",
        mid_frame.mid_tones[2]
    );

    // 4. Advance ~3 seconds of 60 Hz frames until converged inside Claptrap's Place.
    for _ in 0..240 {
        let _ = drawer.sync_camera_post_process_with_dt([160.0, 0.0, 80.0], DT_60_HZ);
    }
    let indoor = drawer
        .active_camera_post_process()
        .expect("converged indoor settings")
        .clone();
    assert!((indoor.bloom_scale - 0.4).abs() < 1e-4, "{}", indoor.bloom_scale);
    assert!((indoor.tonemapper_scale - 0.8).abs() < 1e-4, "{}", indoor.tonemapper_scale);
    assert!((indoor.mid_tones[2] - 0.8).abs() < 1e-4, "{:?}", indoor.mid_tones);

    // 5. Once converged indoors, 120 idle frames perform ZERO redundant uploads!
    let uploads_after_converge = drawer.camera_post_process_upload_count();
    for _ in 0..120 {
        assert!(
            !drawer.sync_camera_post_process_with_dt([162.0, 2.0, 80.0], DT_60_HZ),
            "converged idle frame must not trigger redundant post-process upload"
        );
    }
    assert_eq!(drawer.camera_post_process_upload_count(), uploads_after_converge);

    // 6. Step into higher-priority nested interior (Priority 5, ToneScale = 2.0) and converge.
    assert!(drawer.sync_camera_post_process_with_dt([300.0, 0.0, 80.0], DT_60_HZ));
    let nested_mid = drawer
        .active_camera_post_process()
        .expect("nested blend")
        .clone();
    assert!(nested_mid.tonemapper_scale > 0.8 && nested_mid.tonemapper_scale < 2.0);
    for _ in 0..240 {
        let _ = drawer.sync_camera_post_process_with_dt([300.0, 0.0, 80.0], DT_60_HZ);
    }
    let nested_converged = drawer
        .active_camera_post_process()
        .expect("nested converged")
        .clone();
    assert!(
        (nested_converged.tonemapper_scale - 2.0).abs() < 1e-4,
        "{}",
        nested_converged.tonemapper_scale
    );

    // 7. Walk back outside smoothly (two short steps < 512 uu) and converge back to outdoor defaults.
    assert!(drawer.sync_camera_post_process_with_dt([50.0, 0.0, 80.0], DT_60_HZ));
    let exit_mid = drawer
        .active_camera_post_process()
        .expect("exit blend")
        .clone();
    assert!(exit_mid.tonemapper_scale < 2.0 && exit_mid.tonemapper_scale > 1.4);
    for _ in 0..240 {
        let _ = drawer.sync_camera_post_process_with_dt([50.0, 0.0, 80.0], DT_60_HZ);
    }
    let back_outside = drawer
        .active_camera_post_process()
        .expect("outdoor restored")
        .clone();
    assert!((back_outside.bloom_scale - 1.0).abs() < 1e-4);
    assert!((back_outside.tonemapper_scale - 1.4).abs() < 1e-4);
    assert!((back_outside.mid_tones[2] - 1.0).abs() < 1e-4);
}

#[test]
fn empty_bounded_volumes_is_fast_noop() {
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report)
        .with_map_name("Sanctuary_P")
        .with_scene_lights_post_process(SceneLights::default());

    for i in 0..20 {
        assert!(!drawer.sync_camera_post_process_with_dt([i as f32 * 50.0, 0.0, 80.0], DT_60_HZ));
    }
    assert_eq!(drawer.camera_post_process_upload_count(), 0);
    assert!(drawer.active_camera_post_process().is_none());
}

#[test]
fn nan_inf_eye_teleport_snap_and_map_transition_reset_are_safe() {
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report)
        .with_map_name("Glacial_P")
        .with_scene_lights_post_process(synthetic_outdoor_and_interior_lights());

    // Start inside Claptrap's Place (first frame snaps immediately).
    assert!(drawer.sync_camera_post_process_with_dt([150.0, 0.0, 80.0], DT_60_HZ));
    let indoor_bloom = drawer
        .active_camera_post_process()
        .expect("indoor snap")
        .bloom_scale;
    assert!((indoor_bloom - 0.4).abs() < 1e-5);
    let uploads_before_bad_eye = drawer.camera_post_process_upload_count();

    // NaN / +Inf / -Inf coordinates must be safe no-ops and preserve active indoor state.
    for bad_eye in [
        [f32::NAN, 0.0, 80.0],
        [0.0, f32::INFINITY, 80.0],
        [0.0, 0.0, f32::NEG_INFINITY],
    ] {
        assert!(!drawer.sync_camera_post_process_with_dt(bad_eye, DT_60_HZ));
    }
    assert_eq!(drawer.camera_post_process_upload_count(), uploads_before_bad_eye);
    assert!(
        (drawer
            .active_camera_post_process()
            .expect("preserved indoor")
            .bloom_scale
            - 0.4)
            .abs()
            < 1e-5
    );

    // Teleport > 512 uu to outdoors snaps immediately in a single frame.
    assert!(drawer.sync_camera_post_process_with_dt([-2000.0, 0.0, 80.0], DT_60_HZ));
    let snapped_out = drawer
        .active_camera_post_process()
        .expect("teleported outdoor snap")
        .clone();
    assert!(
        (snapped_out.bloom_scale - 1.0).abs() < 1e-5,
        "teleport > 512 uu must snap immediately to outdoor bloom_scale=1.0, got {}",
        snapped_out.bloom_scale
    );

    // Map reload / travel to a map with NO bounded volumes clears old volumes cleanly.
    drawer.set_scene_lights_post_process(None);
    assert!(drawer.active_camera_post_process().is_none());
    assert!(!drawer.sync_camera_post_process_with_dt([150.0, 0.0, 80.0], DT_60_HZ));
}

#[test]
fn live_gpu_encode_blends_bounded_pp_volumes_and_preserves_live_tune_overrides() {
    let Some((device, queue, errors)) = request_test_gpu() else {
        eprintln!("skipping GPU test: no headless adapter available");
        return;
    };

    let size = (96u32, 96u32);
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let plan = synthetic_quad_plan();
    let mut lighting = Lighting::viewer();
    lighting.fog = FogParams::disabled();

    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new(
        plan,
        lighting,
        Box::new(|_| Err("no tex".into())),
        Some(size),
        None,
        None,
        report,
    )
    .with_map_name("Glacial_P")
    .with_scene_lights_post_process(synthetic_outdoor_and_interior_lights());

    drawer
        .attach(&device, &queue, format)
        .expect("PlayDrawer attach");

    // Set an explicit --live-tune override on PostProcessPass and verify dynamic volume
    // blending NEVER stomps it.
    let live_ov = PostProcessLiveOverrides {
        exposure_scale: Some(1.35),
        ..Default::default()
    };
    drawer.set_post_process_live_overrides(live_ov);

    let mut floor_pts = Vec::with_capacity(8);
    for i in 0..8 {
        floor_pts.push([
            if (i & 4) == 0 { -4000.0 } else { 4000.0 },
            if (i & 2) == 0 { -4000.0 } else { 4000.0 },
            if (i & 1) == 0 { -64.0 } else { 0.0 },
        ]);
    }
    let collision = CollisionWorld::new(vec![
        Brush::from_hull(&floor_pts, &[], 1).expect("synthetic floor brush"),
    ]);
    let mover = Mover::spawn(
        MovementParams::maya(),
        [50.0, 0.0, 80.0],
        Rotator::default(),
    );
    let mut world = PlayWorld::new(
        collision,
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P");
    let base_snap = world
        .step(&[], Duration::from_micros(16_667))
        .expect("synthetic world step");

    let (_tex, target) = create_color_target(&device, size, format);
    let encode_at = |drawer: &mut PlayDrawer, eye: [f32; 3], dt: Duration| {
        let mut snap = base_snap.clone();
        snap.matinee_director_camera = None;
        snap.story_actors.clear();
        if let Some(v) = snap.view.as_mut() {
            v.eye = eye;
            v.rotation = Rotator::default();
        }
        drawer.snapshot(&snap);
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wave12-ppvol encode"),
        });
        drawer
            .encode(&device, &queue, &mut enc, &target, size, dt)
            .expect("PlayDrawer encode");
        queue.submit(Some(enc.finish()));
    };

    // Frame 1 outdoors: snaps cleanly to outdoor settings (bloom_scale = 1.0, mid_tones.b = 1.0).
    encode_at(&mut drawer, [50.0, 0.0, 80.0], Duration::from_micros(16_667));
    {
        let pp = drawer.renderer().expect("renderer").post_process();
        assert!((pp.config().settings.bloom_scale - 1.0).abs() < 1e-4);
        assert_eq!(pp.live_overrides().exposure_scale, Some(1.35));
    }
    let uploads_out = drawer.camera_post_process_upload_count();

    // Idle frame outdoors -> ZERO redundant uploads.
    encode_at(&mut drawer, [52.0, 0.0, 80.0], Duration::from_micros(16_667));
    assert_eq!(drawer.camera_post_process_upload_count(), uploads_out);

    // Step across doorway into Claptrap's Place -> smooth intermediate blend on SceneRenderer.
    encode_at(&mut drawer, [150.0, 0.0, 80.0], Duration::from_millis(50));
    {
        let pp = drawer.renderer().expect("renderer").post_process();
        let s = &pp.config().settings;
        assert!(
            s.bloom_scale < 1.0 && s.bloom_scale > 0.4,
            "SceneRenderer active bloom_scale should blend smoothly, got {}",
            s.bloom_scale
        );
        assert!(
            s.mid_tones[2] < 1.0 && s.mid_tones[2] > 0.8,
            "SceneRenderer active mid_tones.b should blend smoothly, got {}",
            s.mid_tones[2]
        );
        // --live-tune override must remain untouched!
        assert_eq!(pp.live_overrides().exposure_scale, Some(1.35));
    }

    // Converge indoors over several frames.
    for _ in 0..25 {
        encode_at(&mut drawer, [150.0, 0.0, 80.0], Duration::from_millis(120));
    }
    {
        let pp = drawer.renderer().expect("renderer").post_process();
        let s = &pp.config().settings;
        assert!((s.bloom_scale - 0.4).abs() < 1e-4, "{}", s.bloom_scale);
        assert!((s.tonemapper_scale - 0.8).abs() < 1e-4, "{}", s.tonemapper_scale);
        assert!((s.mid_tones[2] - 0.8).abs() < 1e-4, "{:?}", s.mid_tones);
        assert_eq!(pp.live_overrides().exposure_scale, Some(1.35));
    }

    // Map transition clears old bounded volumes and restores baseline cleanly.
    drawer.set_scene_lights_post_process(None);
    encode_at(&mut drawer, [150.0, 0.0, 80.0], Duration::from_micros(16_667));
    {
        let pp = drawer.renderer().expect("renderer").post_process();
        assert!((pp.config().settings.bloom_scale - 1.0).abs() < 1e-4);
        assert_eq!(pp.live_overrides().exposure_scale, Some(1.35));
    }

    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    let gpu_errors = errors.lock().expect("lock gpu errors");
    assert!(
        gpu_errors.is_empty(),
        "unexpected wgpu validation errors: {:?}",
        *gpu_errors
    );
}
