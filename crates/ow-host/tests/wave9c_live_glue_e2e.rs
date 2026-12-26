//! Wave 9C — End-to-End Integration & Headless GPU Verification for Live Wire-Up:
//! 1. Volumetric Sun Light Shafts (`#1338`): `SceneLights::light_shafts` forwarded into
//!    `PostProcessPass::set_light_shafts(...)` on attach & map transitions, plus live sun world
//!    direction pushed into `PostProcessPass::set_light_shaft_sun_direction(...)` every `draw_world`
//!    frame (and cleared cleanly at night / zero sun) with zero wgpu validation errors;
//! 2. Real-Time Directional Shadow Receiving on BSP (`#1334`): `BspRenderer` binds
//!    `SceneRenderer`'s directional sun shadow map on `PlayDrawer::attach` and syncs the live
//!    directional shadow matrix/params each frame in `draw_world` with zero wgpu validation errors;
//! 3. Claptrap Volumetric Eye Spotlight Cone (`#1340`): `draw_world` feeds
//!    `story_actors.active_eye_spotlight_cones()` into
//!    `vfx.update_with_ambient_actor_fx_and_cones(...)`, producing additive cone quads when
//!    unblinded and cleanly suppressing them to `0` when `claptrap_blinded == true`;
//! 4. Animated Elemental Screen-Edge FX & Maya Phaselock Edge Pulse (`#1336`): live player
//!    Fire/Shock/Corrosive/Slag afflictions + Maya Phaselock edge shimmer flow from `PlayWorld`
//!    -> `ActionBridge` -> `PlayDrawer::build_elemental_screen_fx_state` ->
//!    `OverlayRenderer::push_elemental_screen_fx(...)` with strict 55% center crosshair keepout
//!    and clean suppression in FFYL;
//! 5. Alternating L/R Snow Footprints + Shell Casings & Sustained-Burst Barrel Heat Smoke
//!    (`#1340`): live snow footsteps alternate `is_left` (`true -> false -> true`) and spawn snow
//!    footprint decals (0 on concrete), while weapon shots eject shell casings and sustained bursts
//!    emit barrel heat smoke wisps;
//! 6. Cooked `Ice_P` Catch-A-Ride Loader Hook + Enemy Combat Bark Forwarding + Dry-Fire Rising
//!    Edge Audio (`#1332`, `#1333`, `#1335`): `VehicleWorldManager::for_map_with_cooked_dir`
//!    graceful fallback in both builder orders, bounded spatialized `EnemyCombatBarkEvent` ->
//!    `StoryWorldSfxEvent` forwarding, and single rising-edge `PlayAudioCue::WeaponDryFire`
//!    without hold spam.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). All fixtures are 100% synthetic (`AGENTS.md` Rule 9).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ow_assets::bsp::{
    BspBatchOptions, BspSurfaceBatch, ModelPrefixPolicy, build_surface_batches, decode_model_native,
};
use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
use ow_assets::scene::{
    ActorPose, ComponentPose, ExportKey, HiddenFlags, MeshStatus, Placement as ScenePlacement,
    Pose as ScenePose, SceneMesh,
};
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
use ow_assets::story_cast::StoryActorArchetype;
use ow_core::DetMap;
use ow_core::units::Rotator;
use ow_host::ai::{
    EnemyBarkPriority, EnemyBarkVoiceProfile, EnemyCombatBarkEvent, EnemyCombatBarkKind,
    FirstHourEnemySubtype, ScriptedEnemySpawn, WorldEncounterDirector, WorldEnemyKind,
};
use ow_host::audio::FootstepSurface;
use ow_host::audio::cues::PlayAudioCue;
use ow_host::down::{DownPhase, ElementalScreenFxState, ScreenFeedbackElement};
use ow_host::draw::DrawPlan;
use ow_host::executor::block_on;
use ow_host::lighting::{LightShaftSettings, SceneLights};
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::movement::{Brush, CollisionWorld, MovementParams, Mover};
use ow_host::overlay::{OverlayRenderer, rect_overlaps_center_keepout};
use ow_host::play::{
    ActionBridge, PlayDrawReport, PlayDrawer, PlayStats, PlayWorld,
};
use ow_host::render::{Drawer, FogParams, Lighting};
use ow_host::scene::{Scene, SceneAssets};
use ow_host::sim::{HostCommand, PlayInput, Simulation};
use ow_host::story_actors::StoryActorDrawInstance;
use ow_host::vfx::PhaselockOrb;
use ow_host::weapon::WeaponStats;

const FRAME_60: Duration = Duration::from_micros(16_667);

fn box_brush(lo: [f64; 3], hi: [f64; 3], source: u32) -> Brush {
    let mut points = Vec::with_capacity(8);
    for i in 0..8 {
        points.push([
            if (i & 4) == 0 { lo[0] } else { hi[0] },
            if (i & 2) == 0 { lo[1] } else { hi[1] },
            if (i & 1) == 0 { lo[2] } else { hi[2] },
        ]);
    }
    Brush::from_hull(&points, &[], source).expect("synthetic floor box brush")
}

fn synth_collision_world() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush([-4000.0, -4000.0, -64.0], [4000.0, 4000.0, 0.0], 1)])
}

fn synth_play_world(map_name: &str) -> PlayWorld {
    let mover = Mover::spawn(
        MovementParams::maya(),
        [0.0, 0.0, 96.0],
        Rotator::new(0, 0, 0),
    );
    PlayWorld::new(
        synth_collision_world(),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name(map_name)
}

fn synth_weapon_slot(name: &str, family: WeaponFamily, clip_size: i32) -> LoadoutSlot {
    let mut stats = WeaponStats::new(35.0, 0.15, Some(1.0), Some(8000.0));
    stats.spread_degrees = 1.2;
    stats.clip_size = Some(clip_size);
    stats.shot_cost = 1;
    stats.reload_time = Some(1.4);
    LoadoutSlot::new(
        name,
        "SynthCorp",
        family,
        "Rare",
        8,
        stats,
        GestaltParts::default(),
    )
}

fn synthetic_claptrap_mesh_with_lens() -> SkeletalMesh {
    let bones = vec![
        Bone::new("Root", None, BoneTransform::IDENTITY),
        Bone::new(
            "Bone_Lens",
            Some(0),
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [20.0, 0.0, 62.0]),
        ),
    ];
    let inf = vec![Influence::new(0, 1.0)];
    let vertices = vec![
        SkinVertex::new([0.0, -24.0, 0.0], [0.0, 1.0], 0, inf.clone()),
        SkinVertex::new([0.0, 24.0, 0.0], [1.0, 1.0], 1, inf.clone()),
        SkinVertex::new([0.0, 24.0, 78.0], [1.0, 0.0], 2, inf.clone()),
        SkinVertex::new([0.0, -24.0, 78.0], [0.0, 0.0], 3, inf),
    ];
    SkeletalMesh::new(
        bones,
        vertices,
        vec![0, 1, 2, 0, 2, 3],
        vec![SkinSection::new(0, 0, 2)],
        vec!["Mat_Wave9C_Claptrap".into()],
    )
}

fn synthetic_bsp_batches() -> Vec<BspSurfaceBatch> {
    let f32s = |vals: &[f32]| -> Vec<u8> {
        vals.iter().flat_map(|v| v.to_le_bytes()).collect()
    };
    let i32s = |vals: &[i32]| -> Vec<u8> {
        vals.iter().flat_map(|v| v.to_le_bytes()).collect()
    };
    let u32s = |vals: &[u32]| -> Vec<u8> {
        vals.iter().flat_map(|v| v.to_le_bytes()).collect()
    };
    let bulk = |elem_size: i32, rows: &[Vec<u8>]| -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&elem_size.to_le_bytes());
        out.extend_from_slice(&(rows.len() as i32).to_le_bytes());
        for r in rows {
            out.extend_from_slice(r);
        }
        out
    };
    let points = [
        [240.0f32, -160.0, -160.0],
        [240.0, -160.0, 160.0],
        [240.0, 160.0, 160.0],
        [240.0, 160.0, -160.0],
    ];
    let plane = [-1.0f32, 0.0, 0.0, -240.0];
    let mut raw = vec![0u8; 28];
    raw.extend_from_slice(&bulk(
        12,
        &[
            f32s(&[-1.0, 0.0, 0.0]),
            f32s(&[0.0, 1.0, 0.0]),
            f32s(&[0.0, 0.0, -1.0]),
        ],
    ));
    let pt_rows: Vec<Vec<u8>> = points.iter().map(|p| f32s(p)).collect();
    raw.extend_from_slice(&bulk(12, &pt_rows));
    let mut node = f32s(&plane);
    node.extend_from_slice(&i32s(&[
        0,
        0,
        0,
        0,
        0,
        -1,
        -1,
        -1,
        -1,
        (4u32 << 16) as i32,
        -1,
        -1,
    ]));
    raw.extend_from_slice(&bulk(64, &[node]));
    raw.extend_from_slice(&i32s(&[2]));
    let mut surf = i32s(&[1, 0, 0, 0, 1, 2, 0, 0]);
    surf.extend_from_slice(&f32s(&plane));
    surf.extend_from_slice(&i32s(&[0, 0, 0]));
    raw.extend_from_slice(&u32s(&[1]));
    raw.extend_from_slice(&surf);
    let verts: Vec<Vec<u8>> = (0..4)
        .map(|i| {
            let mut v = i32s(&[i, -1]);
            v.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 0.0]));
            v
        })
        .collect();
    raw.extend_from_slice(&bulk(24, &verts));
    let model = decode_model_native(
        &raw,
        2,
        "Model_Wave9C_SynthWall".into(),
        ModelPrefixPolicy::RequireZero,
        &mut |_| Ok(Some("Mat.Wave9CWall".into())),
    )
    .expect("decode synthetic BSP model");
    build_surface_batches(&model, &BspBatchOptions::default()).expect("build BSP batches")
}

fn request_test_gpu() -> Option<(wgpu::Device, wgpu::Queue, Arc<Mutex<Vec<String>>>)> {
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
    let mut required_features = wgpu::Features::empty();
    if adapter
        .features()
        .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
    {
        required_features |= wgpu::Features::TEXTURE_COMPRESSION_BC;
    }
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("wave9c_live_glue_e2e"),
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

fn synthetic_shadow_caster_plan() -> DrawPlan {
    let mut scene = Scene::empty("SynthWave9C_P", SceneAssets::new(PathBuf::new()));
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
    mesh.path = "Meshes.Wave9CShadowCaster".into();
    mesh.lods.push(lod);

    scene.meshes.insert(
        "Meshes.Wave9CShadowCaster".into(),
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
            mesh: "Meshes.Wave9CShadowCaster".into(),
            pose: ScenePose::Attached {
                actor: ActorPose {
                    location: [180.0, 0.0, 80.0],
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

fn create_color_target(
    device: &wgpu::Device,
    size: (u32, u32),
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave9c color target"),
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

// =================================================================================================
// 1. Volumetric Sun Light Shafts (#1338) & 2. BSP Real-Time Directional Shadow Receiving (#1334)
// =================================================================================================

#[test]
fn light_shafts_and_bsp_directional_shadows_wire_live_through_play_drawer_zero_wgpu_errors() {
    let Some((device, queue, errors)) = request_test_gpu() else {
        eprintln!("skipping GPU test: no headless adapter available");
        return;
    };

    let size = (96u32, 96u32);
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let plan = synthetic_shadow_caster_plan();

    let mut lighting = Lighting::viewer();
    lighting.sun_direction = [0.6, 0.2, 0.77];
    lighting.sun = [1.2, 1.05, 0.92];
    lighting.fog = FogParams::disabled();

    let mut shafts = LightShaftSettings::default();
    shafts.source = "Synth_Light:LightShafts_0.LightShaftComponent_0".into();
    shafts.enabled = true;
    shafts.bloom_scale = 1.25;
    shafts.radial_blur_percent = 90.0;
    shafts.bloom_tint_rgb = [1.0, 0.82, 0.68];

    let mut scene_lights = SceneLights::default();
    scene_lights.light_shafts = Some(shafts.clone());

    let bsp_batches = synthetic_bsp_batches();
    assert!(!bsp_batches.is_empty());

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
    .with_map_name("Sanctuary_P")
    .with_scene_lights_post_process(scene_lights)
    .with_bsp(bsp_batches, DetMap::new());

    drawer
        .attach(&device, &queue, format)
        .expect("PlayDrawer attach with light shafts + BSP");

    // 1a. Verify light shafts forwarded into PostProcessPass on attach.
    let pp_shafts = drawer
        .renderer()
        .expect("renderer attached")
        .post_process()
        .light_shafts();
    assert!(pp_shafts.enabled, "light shafts must be enabled after attach");
    assert!((pp_shafts.bloom_scale - 1.25).abs() < 1e-4);
    assert!((pp_shafts.radial_blur_percent - 90.0).abs() < 1e-4);

    // 2a. Verify BSP directional shadow map bound on attach.
    assert!(
        drawer
            .bsp_renderer()
            .expect("bsp attached")
            .has_directional_shadow_map(),
        "BspRenderer must bind SceneRenderer's directional shadow map during PlayDrawer::attach"
    );

    let mut world = synth_play_world("Sanctuary_P");
    let snap = world.step(&[], FRAME_60).expect("world step");
    drawer.snapshot(&snap);

    let (_tex, target_view) = create_color_target(&device, size, format);
    let mut enc = device.create_command_encoder(&Default::default());
    drawer
        .encode(&device, &queue, &mut enc, &target_view, size, FRAME_60)
        .expect("PlayDrawer live encode");
    queue.submit([enc.finish()]);
    let _ = device.poll(wgpu::PollType::wait_indefinitely());

    // 1b. Verify draw_world pushed live normalized sun world direction into PostProcessPass.
    let pushed_dir = drawer
        .renderer()
        .expect("renderer")
        .post_process()
        .config()
        .light_shaft_sun_direction
        .expect("draw_world must push live sun direction into PostProcessPass");
    let len = ow_core::num::sqrt_f64(
        f64::from(pushed_dir[0]) * f64::from(pushed_dir[0])
            + f64::from(pushed_dir[1]) * f64::from(pushed_dir[1])
            + f64::from(pushed_dir[2]) * f64::from(pushed_dir[2]),
    );
    assert!((len - 1.0).abs() < 1e-3, "sun direction must be normalized, len={len}");
    assert!(pushed_dir[2] > 0.5);

    // 1c. Verify map-transition clearing via set_scene_light_shafts(None).
    drawer.set_scene_light_shafts(None);
    assert!(
        !drawer
            .renderer()
            .expect("renderer")
            .post_process()
            .light_shafts()
            .enabled,
        "clearing scene light shafts on map transition must disable PostProcessPass light shafts"
    );

    // 2b. Verify BSP received active directional shadow parameters during draw_world.
    let bsp_shadow = drawer
        .bsp_renderer()
        .expect("bsp")
        .directional_shadow_params();
    assert!(
        bsp_shadow[3] > 0.5 && bsp_shadow[0] > 0.0,
        "BspRenderer must receive active directional shadow params each frame, got {bsp_shadow:?}"
    );

    assert!(
        errors.lock().expect("err lock").is_empty(),
        "expected 0 wgpu validation errors, got: {:?}",
        errors.lock().expect("err lock")
    );
}

// =================================================================================================
// 3. Claptrap Volumetric Eye Spotlight Cone (#1340) — Live & Suppressed When Blinded
// =================================================================================================

#[test]
fn claptrap_volumetric_eye_cone_wires_to_vfx_and_suppresses_when_blinded() {
    let Some((device, queue, errors)) = request_test_gpu() else {
        eprintln!("skipping GPU test: no headless adapter available");
        return;
    };

    let size = (96u32, 96u32);
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let empty_scene = Scene::empty("SynthWave9C_EyeCone", SceneAssets::new(PathBuf::new()));
    let plan = DrawPlan::build(&empty_scene);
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
    .with_map_name("Glacial_P");

    assert!(drawer.story_actors_mut().register_mesh_template(
        StoryActorArchetype::Claptrap,
        synthetic_claptrap_mesh_with_lens(),
        DetMap::new(),
        DetMap::new(),
        0.0,
    ));
    drawer
        .attach(&device, &queue, format)
        .expect("PlayDrawer attach");

    let mut world = synth_play_world("Glacial_P");
    let mut snap = world.step(&[], FRAME_60).expect("world step");
    snap.story_actors = vec![StoryActorDrawInstance::new(
        "claptrap_cone",
        StoryActorArchetype::Claptrap,
        [200.0, 0.0, 0.0],
        0.0,
    )];
    snap.claptrap_blinded = false;
    drawer.snapshot(&snap);

    let (_tex, target_view) = create_color_target(&device, size, format);
    let mut enc = device.create_command_encoder(&Default::default());
    drawer
        .encode(&device, &queue, &mut enc, &target_view, size, FRAME_60)
        .expect("encode unblinded Claptrap");
    queue.submit([enc.finish()]);
    let _ = device.poll(wgpu::PollType::wait_indefinitely());

    assert!(
        !drawer.story_actors().active_eye_spotlight_cones().is_empty(),
        "unblinded Claptrap must emit an active eye spotlight cone"
    );
    assert!(
        drawer
            .vfx_renderer()
            .expect("vfx attached")
            .active_eye_cone_quad_count()
            > 0,
        "draw_world must forward active_eye_spotlight_cones into VfxRenderer"
    );

    // Blind Claptrap (Eye-Rip ToggleEyeOff) -> cone must disappear cleanly!
    snap.claptrap_blinded = true;
    drawer.snapshot(&snap);
    let mut enc2 = device.create_command_encoder(&Default::default());
    drawer
        .encode(&device, &queue, &mut enc2, &target_view, size, FRAME_60)
        .expect("encode blinded Claptrap");
    queue.submit([enc2.finish()]);
    let _ = device.poll(wgpu::PollType::wait_indefinitely());

    assert!(
        drawer.story_actors().active_eye_spotlight_cones().is_empty(),
        "blinded Claptrap must emit 0 eye spotlight cones"
    );
    assert_eq!(
        drawer
            .vfx_renderer()
            .expect("vfx attached")
            .active_eye_cone_quad_count(),
        0,
        "blinded Claptrap must clear VfxRenderer eye cone quads to 0"
    );
    assert!(
        errors.lock().expect("err lock").is_empty(),
        "expected 0 wgpu validation errors, got: {:?}",
        errors.lock().expect("err lock")
    );
}

// =================================================================================================
// 4. Animated Elemental Screen-Edge FX & Maya Phaselock Edge Pulse (#1336)
// =================================================================================================

#[test]
fn elemental_screen_fx_and_phaselock_pulse_bridge_to_overlay_with_center_keepout() {
    let bridge = ActionBridge::default();
    let mut world = synth_play_world("Glacial_P").with_action_bridge(bridge.clone());
    // Trigger Fire + Shock + Corrosive + Slag player afflictions on HostPlayDownRuntime.
    world
        .host_down_mut()
        .combat_feedback_mut()
        .notify_elemental_affliction(ScreenFeedbackElement::Fire, 0.9, Some(2.5));
    world
        .host_down_mut()
        .combat_feedback_mut()
        .notify_elemental_affliction(ScreenFeedbackElement::Shock, 0.7, Some(2.0));
    world
        .host_down_mut()
        .combat_feedback_mut()
        .notify_elemental_affliction(ScreenFeedbackElement::Corrosive, 0.6, Some(2.0));
    world
        .host_down_mut()
        .combat_feedback_mut()
        .notify_elemental_affliction(ScreenFeedbackElement::Slag, 0.8, Some(3.0));

    let mut snap = world.step(&[], FRAME_60).expect("world step");
    // Also attach an active Maya Phaselock orb on the snapshot to exercise live Siren edge shimmer.
    snap.phaselock_orb = PhaselockOrb::new([220.0, 0.0, 120.0], 3.5, 5.0);

    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report).with_action_bridge(bridge);
    drawer.snapshot(&snap);

    let fx: ElementalScreenFxState = drawer.build_elemental_screen_fx_state();
    assert!(fx.is_active(), "expected active ElementalScreenFxState");
    assert!(fx.channel(ScreenFeedbackElement::Fire).is_active());
    assert!(fx.channel(ScreenFeedbackElement::Shock).is_active());
    assert!(fx.channel(ScreenFeedbackElement::Corrosive).is_active());
    assert!(fx.channel(ScreenFeedbackElement::Slag).is_active());
    assert!(
        fx.phaselock.is_active(),
        "Maya Phaselock orb must activate Siren radial edge pulse"
    );

    let mut overlay = OverlayRenderer::new();
    let viewport = (1280u32, 720u32);
    assert!(drawer.push_live_elemental_screen_fx(&mut overlay, viewport));
    let rects = overlay.into_rects();
    assert!(!rects.is_empty(), "push_live_elemental_screen_fx must emit perimeter rects");
    for rect in &rects {
        assert!(
            !rect_overlaps_center_keepout(rect, viewport.0, viewport.1),
            "elemental screen-edge FX rect overlapped 55% center crosshair keepout: {rect:?}"
        );
    }

    // In FFYL (`DownPhase::Downed`), alive elemental edge FX must suppress cleanly.
    snap.down_phase = DownPhase::Downed;
    drawer.snapshot(&snap);
    assert!(
        !drawer.build_elemental_screen_fx_state().is_active(),
        "elemental screen-edge FX must stay inactive outside DownPhase::Alive"
    );
}

// =================================================================================================
// 5. Alternating L/R Snow Footprints + Shell Casings & Sustained-Burst Barrel Heat Smoke (#1340)
// =================================================================================================

#[test]
fn snow_footprints_alternate_left_right_and_shots_spawn_casings_and_burst_heat_smoke() {
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report).with_map_name("Glacial_P");
    let mut world = synth_play_world("Glacial_P");

    // 5a. Walk across Snow -> footprints spawn with alternating left/right foot polarity.
    let mut base_snap = world.step(&[], FRAME_60).expect("seed snap");
    base_snap.footstep_surface = FootstepSurface::Snow;
    if let Some(v) = base_snap.view.as_mut() {
        v.eye = [0.0, 0.0, 150.0];
        v.rotation = Rotator::new(0, 0, 0);
        v.fly = false;
    }
    drawer.snapshot(&base_snap);
    let decals_initial = drawer.vfx_state().impact_decal_count();
    assert_eq!(decals_initial, 0);

    let mut polarities = Vec::new();
    for step_idx in 1..=6 {
        let mut s = base_snap.clone();
        s.sim_time = Duration::from_millis(step_idx * 100);
        if let Some(v) = s.view.as_mut() {
            v.eye = [step_idx as f32 * 65.0, 0.0, 150.0];
            v.rotation = Rotator::new(0, 0, 0);
            v.fly = false;
        }
        if let Some(is_left) = drawer.step_live_player_snow_footprints(&s, 0.1) {
            polarities.push(is_left);
        }
    }
    assert!(
        polarities.len() >= 3,
        "expected >= 3 snow footprints across 390 uu walk, got {polarities:?}"
    );
    assert_eq!(
        &polarities[..3],
        &[true, false, true],
        "snow footprints must strictly alternate left/right (true, false, true)"
    );
    let decals_after_snow = drawer.vfx_state().impact_decal_count();
    assert!(decals_after_snow >= 3);

    // Walking on Concrete must spawn ZERO snow footprints.
    let mut concrete_snap = base_snap.clone();
    concrete_snap.footstep_surface = FootstepSurface::Concrete;
    for step_idx in 7..=10 {
        if let Some(v) = concrete_snap.view.as_mut() {
            v.eye = [step_idx as f32 * 65.0, 0.0, 150.0];
            v.rotation = Rotator::new(0, 0, 0);
            v.fly = false;
        }
        assert_eq!(
            drawer.step_live_player_snow_footprints(&concrete_snap, 0.1),
            None,
            "non-snow surface must never emit snow footprints"
        );
    }
    assert_eq!(drawer.vfx_state().impact_decal_count(), decals_after_snow);

    // 5b. Live PlayWorld weapon shots spawn shell casings immediately and barrel heat smoke on sustained bursts.
    let pistol_slot = synth_weapon_slot("Burst Repeater", WeaponFamily::Pistol, 16);
    let mut fire_world =
        synth_play_world("Sanctuary_P").with_loadout(PlayLoadout::new(vec![pistol_slot]));
    let mut fire_in = PlayInput::default();
    fire_in.fire = true;
    let mut shot_snap = fire_world
        .step(&[HostCommand::Play(fire_in)], FRAME_60)
        .expect("live shot step");
    assert!(
        shot_snap.shot.is_some_and(|s| s.this_frame) || !shot_snap.shot_vfx.is_empty(),
        "live PlayWorld fire step must produce a shot frame"
    );
    shot_snap.footstep_surface = FootstepSurface::Concrete;

    // Shot 1 via direct helper: ejects shell casing (`true`), not yet hot enough for sustained-burst smoke (`false`).
    let mut shot_drawer =
        PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())))
            .with_map_name("Sanctuary_P");
    shot_snap.sim_time = Duration::from_millis(900);
    let mut idle_snap = shot_snap.clone();
    idle_snap.shot = None;
    idle_snap.shot_vfx.clear();
    shot_drawer.snapshot(&idle_snap);
    assert_eq!(shot_drawer.vfx_state().casing_count(), 0);
    assert_eq!(shot_drawer.vfx_state().combat_alpha_particle_count(), 0);

    let (casing1, smoke1) = shot_drawer.step_live_weapon_casing_and_heat_vfx(&shot_snap, None, 0.016);
    assert!(casing1, "first shot must spawn a shell casing");
    assert!(
        !smoke1,
        "single cold shot should not trigger sustained-burst barrel heat smoke yet"
    );
    assert_eq!(shot_drawer.vfx_state().casing_count(), 1);
    assert_eq!(shot_drawer.vfx_state().combat_alpha_particle_count(), 0);

    // Sustained burst (shots 2..4 in rapid succession via live `snapshot`) heats barrel and spawns heat smoke wisps!
    let mut saw_burst_smoke = false;
    for burst in 1..=3 {
        let (c_ok, s_ok) = shot_drawer.step_live_weapon_casing_and_heat_vfx(&shot_snap, None, 0.05);
        assert!(c_ok, "burst shot {burst} must eject a shell casing");
        saw_burst_smoke |= s_ok;
    }
    assert!(saw_burst_smoke, "sustained burst must emit barrel heat smoke");
    assert!(
        shot_drawer.vfx_state().casing_count() >= 4,
        "sustained burst must eject multiple shell casings, got {}",
        shot_drawer.vfx_state().casing_count()
    );
    assert!(
        shot_drawer.vfx_state().combat_alpha_particle_count() > 0,
        "sustained burst must spawn barrel heat smoke alpha particles"
    );

    // Also verify full live `PlayDrawer::snapshot(&shot_snap)` path spawns casings + burst smoke end to end.
    for burst in 0..4u64 {
        shot_snap.sim_time = Duration::from_millis(1000 + burst * 80);
        drawer.snapshot(&shot_snap);
    }
    assert!(
        drawer.vfx_state().casing_count() >= 3,
        "live snapshot burst must eject shell casings, got {}",
        drawer.vfx_state().casing_count()
    );
    assert!(
        drawer.vfx_state().combat_alpha_particle_count() > 0,
        "live snapshot burst must emit alpha smoke particles"
    );
}

// =================================================================================================
// 6. Cooked Ice_P Catch-A-Ride Hook + Enemy Combat Barks + Dry-Fire Rising-Edge Audio
// =================================================================================================

#[test]
fn cooked_ice_p_catcharide_fallback_and_combat_barks_and_dry_fire_audio_work_live() {
    // 6a. Ice_P Catch-A-Ride loader hook works cleanly with None or missing cooked dir in BOTH orders,
    // while Sanctuary_P stays non-vehicle.
    let missing_dir = PathBuf::from("local/__nonexistent_wave9c_cooked_dir__");
    let world_ice_a = synth_play_world("Ice_P");
    assert!(
        !world_ice_a.vehicles().stations.is_empty(),
        "Ice_P must fall back cleanly to Catch-A-Ride station support when cooked_dir is None"
    );

    let world_ice_b = synth_play_world("Sanctuary_P")
        .with_installed_travel_destinations(Vec::new(), Some(missing_dir.clone()))
        .with_map_name("Ice_P");
    assert!(
        !world_ice_b.vehicles().stations.is_empty(),
        "with_installed_travel_destinations -> with_map_name('Ice_P') must keep Catch-A-Ride stations"
    );

    let world_ice_c = synth_play_world("Ice_P")
        .with_installed_travel_destinations(Vec::new(), Some(missing_dir));
    assert!(
        !world_ice_c.vehicles().stations.is_empty(),
        "with_map_name('Ice_P') -> with_installed_travel_destinations must keep Catch-A-Ride stations"
    );

    let world_sanc = synth_play_world("Sanctuary_P");
    assert!(
        world_sanc.vehicles().stations.is_empty(),
        "Sanctuary_P must not spawn Catch-A-Ride stations"
    );

    // 6b. EnemyCombatBarkEvent forwarding: bounded, priority-ordered, NaN-safe, wired live through step().
    let mut director = WorldEncounterDirector::new(Vec::new(), 0x9C01);
    let eid = director
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "wave9c_bullymong".into(),
                level_name: "Glacial_P".into(),
                location: [260.0, 0.0, 96.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BullymongAdult,
                level: 5,
                max_hp_override: Some(400.0),
                max_shield_override: Some(0.0),
                display_name_override: None,
                boss_id: None,
                encounter_tag: None,
                blueprint: None,
            },
            None,
        )
        .expect("spawn bullymong");
    assert!(director.emit_combat_bark_for_enemy(eid, EnemyCombatBarkKind::AggroSpotted));

    let mut bark_world = synth_play_world("Glacial_P").with_world_encounters(director);
    let snap_bark = bark_world.step(&[], FRAME_60).expect("step with combat bark");
    assert!(
        snap_bark
            .story_world_sfx_events
            .iter()
            .any(|ev| ev.event_name == ow_host::audio::cues::BULLYMONG_ROAR_SFX),
        "live PlayWorld::step must forward EnemyCombatBarkEvent into spatial StoryWorldSfxEvent, got {:?}",
        snap_bark.story_world_sfx_events
    );

    // Direct batch test: rejects non-finite positions and bounds per-tick bursts safely.
    let mut burst = Vec::new();
    burst.push(EnemyCombatBarkEvent {
        speaker_id: 1,
        archetype: WorldEnemyKind::BullymongAdult,
        subtype: FirstHourEnemySubtype::BullymongBrute,
        voice_profile: EnemyBarkVoiceProfile::BullymongAdult,
        kind: EnemyCombatBarkKind::TakingFire,
        priority: EnemyBarkPriority::Ambient,
        position_uu: [f32::NAN, 0.0, 0.0],
        max_audible_distance_uu: 2000.0,
        emitted_at_sim_sec: 1.0,
    });
    for i in 0..8u64 {
        burst.push(EnemyCombatBarkEvent {
            speaker_id: 10 + i,
            archetype: WorldEnemyKind::BossCaptainFlynt,
            subtype: FirstHourEnemySubtype::CaptainFlynt,
            voice_profile: EnemyBarkVoiceProfile::BossCaptainFlynt,
            kind: EnemyCombatBarkKind::BossPhaseShift,
            priority: EnemyBarkPriority::Boss,
            position_uu: [100.0 + i as f32 * 80.0, 0.0, 96.0],
            max_audible_distance_uu: 4000.0,
            emitted_at_sim_sec: 1.0,
        });
    }
    let forwarded = bark_world.forward_combat_bark_events(&burst);
    assert!(
        (1..=4).contains(&forwarded),
        "combat bark forwarding must reject NaN and cap per-tick bursts cleanly, got {forwarded}"
    );

    // 6c. Empty-magazine rising-edge dry-fire click -> single PlayAudioCue::WeaponDryFire (zero hold spam).
    let mut empty_slot = synth_weapon_slot("Empty Repeater", WeaponFamily::Pistol, 6);
    empty_slot.gun.sync_ammo(0, Some(0));
    let mut dry_world = synth_play_world("Sanctuary_P").with_loadout(PlayLoadout::new(vec![empty_slot]));
    dry_world.set_ammo_reserve(WeaponFamily::Pistol, 0);

    let mut press_fire = PlayInput::default();
    press_fire.fire = true;
    let s1 = dry_world
        .step(&[HostCommand::Play(press_fire)], FRAME_60)
        .expect("dry-fire press");
    assert_eq!(
        s1.extra_audio_cues
            .iter()
            .filter(|&&c| c == PlayAudioCue::WeaponDryFire)
            .count(),
        1,
        "rising-edge empty trigger pull must emit exactly 1 PlayAudioCue::WeaponDryFire, got {:?}",
        s1.extra_audio_cues
    );

    // Holding trigger across subsequent frames must NOT spam WeaponDryFire!
    for _ in 0..4 {
        let s_held = dry_world
            .step(&[HostCommand::Play(press_fire)], FRAME_60)
            .expect("dry-fire held");
        assert_eq!(
            s_held
                .extra_audio_cues
                .iter()
                .filter(|&&c| c == PlayAudioCue::WeaponDryFire)
                .count(),
            0,
            "holding empty trigger must not spam WeaponDryFire"
        );
    }

    // Releasing and pulling again emits exactly 1 fresh WeaponDryFire cue!
    let release = PlayInput::default();
    let _ = dry_world
        .step(&[HostCommand::Play(release)], FRAME_60)
        .expect("dry-fire release");
    let s_pull2 = dry_world
        .step(&[HostCommand::Play(press_fire)], FRAME_60)
        .expect("second dry-fire press");
    assert_eq!(
        s_pull2
            .extra_audio_cues
            .iter()
            .filter(|&&c| c == PlayAudioCue::WeaponDryFire)
            .count(),
        1,
        "fresh rising-edge trigger pull after release must emit exactly 1 WeaponDryFire"
    );
}
