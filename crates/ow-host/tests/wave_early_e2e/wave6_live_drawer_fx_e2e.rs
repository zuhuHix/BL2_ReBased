//! Wave 6 Live `PlayDrawer` & `world_sync` FX / Terrain-Normal / Boss / HUD / Map-Transition E2E Suite:
//! 1. Live cooked terrain normal-map wiring (`PlayDrawer::resolve_terrain_layer_normal_path`,
//!    `PlayDrawer::upload_terrain_with_gpu_textures_and_normals`, `register_terrain_layer_normal` ->
//!    `TerrainRenderer::from_meshes_with_gpu_textures_and_normals`, and `PlayDrawer::with_terrain_normal_overrides`).
//! 2. Live boss SFX & VFX dispatch in `PlayDrawer` (`HAMMERLOCK_EYE_FIX_SFX`,
//!    `BOOM_BEWM_CANNON_FIRE_SFX`, `spawn_boom_bewm_cannonball_burst`, `spawn_flynt_fire_wave_burst`,
//!    both direct dispatch helpers and automatic `PlayDrawer::snapshot` triggers).
//! 3. Live HUD warning pulses (`low_health_warning_pulse`, `shield_depleted_warning_pulse`) &
//!    `HudViewportLayout` safety across 720p/1080p/1440p/4K/ultrawide/zero viewports and NaN/Inf inputs.
//! 4. Clean map-transition & front-end return resets (`PauseMovieState::reset_for_map_transition`,
//!    `FrontEndMenuState::reset_for_main_menu`, `CharacterSelectState::reset_for_new_game`,
//!    `PlayDrawer::reset_for_map_transition`, `PlayDrawer::reset_for_front_end_return`).
//! 5. `world_sync.rs` map-transition & worker panic/stop/shutdown cleanliness (`LevelCollisionProvider`
//!    + `WorldMissionBridge` + `GameplayStepCmd` + `GameplayWorldLink::shutdown` + panic-message
//!    preservation and zero stale combat/teleport/mission state across frames).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon High). 100% synthetic fixtures (`AGENTS.md` Rule 9).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use ow_assets::movement::level::LevelCollision;
use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole};
use ow_assets::terrain::{
    TERRAIN_PREFIX, TerrainLayerInfo, TerrainMesh, TerrainUvMapping, TerrainVertex,
    decode_terrain_mesh,
};
use ow_assets::texture::{GpuTexture, TextureAsset};
use ow_attr::AttributeSystem;
use ow_core::units::Rotator;
use ow_core::{DetMap, NotYet, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_host::audio::cues::{
    BOOM_BEWM_CANNON_FIRE_SFX, HAMMERLOCK_EYE_FIX_SFX, PlayAudioBridge,
};
use ow_host::char_select_movie::{CharacterSelectState, CharacterSelectUiState};
use ow_host::down::DownPhase;
use ow_host::early_campaign::StoryWorldSfxEvent;
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::{MovementParams, Mover};
use ow_host::nav::NavMap;
use ow_host::pause_movie::{
    FrontEndMenuState, FrontEndPage, PauseMoviePage, PauseMovieState, PauseSaveStatus,
    VaultHunterClass,
};
use ow_host::play::world_sync::{
    GameplayStep, GameplayStepCmd, GameplayStepRequest, GameplayWorld, GameplayWorldLink,
};
use ow_host::play::{
    PlayDrawReport, PlayDrawer, PlayStats, PlayWorld, ProjectileVisualFrame,
    render_projectile_visual_frame_with_surface,
};
use ow_host::projectiles::{BIG_BERTHA_BLAST_RADIUS_UU, ExplosionVfxEvent, ProjectileKind};
use ow_host::render::{Drawer as _, GpuTextureSource, SCENE_HDR_FORMAT, TextureSource};
use ow_host::sim::{HudSnapshot, Simulation as _, Snapshot};
use ow_host::story_actors::StoryActorDrawInstance;
use ow_host::terrain_draw::register_terrain_layer_normal;
use ow_host::vfx::{ImpactDecalKind, ImpactSurfaceKind, VfxElement, VfxState};
use ow_host::weapon::Gun;
use ow_host::weapon_firing_data::DamageElement;
use ow_host::world::{LoadSummary, play_balance};
use ow_object::heap::ObjectSpace;
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::store::PackageStore;
use ow_package::testkit::PackageBuilder;
use ow_package::testkit::reflect::toy_struct;
use ow_package::testkit::script::ScriptToy;
use ow_vm::api::Vm;
use ow_world::world::World;

fn words(ws: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(ws.len() * 4);
    for &w in ws {
        out.extend_from_slice(&w.to_le_bytes());
    }
    out
}

fn synthetic_terrain_mesh(name: &str, diffuse_path: &str) -> TerrainMesh {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls_terrain = b.add_import("Engine", "Class", 0, "Terrain");
    let tref = b.add_export(cls_terrain, name, Vec::new());
    let mut p = vec![0u8; TERRAIN_PREFIX];
    p.extend(b.int_tag("NumPatchesX", 1));
    p.extend(b.int_tag("NumPatchesY", 1));
    p.extend(b.none());
    p.extend(4u32.to_le_bytes());
    for _ in 0..4 {
        p.extend(32768u16.to_le_bytes());
    }
    p.extend(4u32.to_le_bytes());
    p.extend_from_slice(&[0u8; 4]);
    b.set_payload(tref, p);
    let pkg = Package::from_decoded(Default::default(), format!("{name}_pkg"), b.build())
        .expect("synthetic terrain package");
    let mut mesh = decode_terrain_mesh(&pkg, tref).expect("decode synthetic terrain");
    mesh.name = name.to_string();
    let positions = [
        [0.0, 0.0, 0.0],
        [256.0, 0.0, 0.0],
        [256.0, 256.0, 0.0],
        [0.0, 256.0, 0.0],
    ];
    let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    mesh.vertices = (0..4)
        .map(|i| TerrainVertex {
            position: positions[i],
            normal: [0.0, 0.0, 1.0],
            uv: uvs[i],
            layer_weights: [1.0, 0.0, 0.0, 0.0],
            layer_indices: [0, 0, 0, 0],
        })
        .collect();
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    let mut layer = TerrainLayerInfo::new(0, "SnowRockLayer", TerrainUvMapping::default());
    layer.diffuse_texture_path = Some(diffuse_path.to_string());
    mesh.layers = vec![layer];
    mesh
}

fn synthetic_rgba_texture(name: &str, rgba: [u8; 4]) -> TextureAsset {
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
    let clean_name = name.rsplit('.').next().unwrap_or("SynthTex");
    b.add_export(class, clean_name, payload);
    let package = Package::from_decoded(Default::default(), "tex".into(), b.build())
        .expect("synthetic texture package");
    ow_assets::texture::read_texture(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
        .expect("read synthetic texture")
}

fn base_snapshot(sim_time: Duration) -> Snapshot {
    let mut sim = PlayWorld::new(
        CollisionWorld::new(Vec::new()),
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 80.0], Rotator::new(0, 0, 0)),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    );
    let mut snap = sim
        .step(&[], Duration::from_micros(16_667))
        .expect("seed snapshot");
    snap.sim_time = sim_time;
    snap.hud_booted = true;
    if let Some(view) = snap.view.as_mut() {
        view.eye = [0.0, 0.0, 80.0];
        view.rotation = Rotator::new(0, 0, 0);
        view.fly = false;
    }
    snap
}

fn story_actor(
    id: &str,
    archetype: StoryActorArchetype,
    feet_pos_uu: [f32; 3],
    yaw_rad: f32,
    anim_role: StoryAnimRole,
) -> StoryActorDrawInstance {
    StoryActorDrawInstance {
        id: id.to_string(),
        archetype,
        feet_pos_uu,
        yaw_rad,
        scale_mul: 1.0,
        anim_role,
        anim_time_sec: 0.25,
        visible: true,
        matinee_driven: false,
        emissive_tint: [0.0; 3],
    }
}

fn make_step_req(step: u64, dt: f32) -> GameplayStepRequest {
    let mut req = GameplayStepRequest::default();
    req.step = step;
    req.dt = dt;
    req
}

fn build_minimal_engine_upk() -> Vec<u8> {
    let mut t = ScriptToy::new(&[
        "Int",
        "Float",
        "Bool",
        "Byte",
        "Object",
        "Array",
        "Struct",
        "ScriptStruct",
        "Enum",
    ]);
    t.p.names([
        "ScriptStruct",
        "Enum",
        "IntProperty",
        "FloatProperty",
        "BoolProperty",
        "ByteProperty",
        "ObjectProperty",
        "ArrayProperty",
        "StructProperty",
    ]);
    let object = t.class("Object", 0);
    let vec = toy_struct(&mut t, object, "Vector", None);
    for a in ["X", "Y", "Z"] {
        t.prop("Float", vec, a, 0, 0);
    }
    let rot = toy_struct(&mut t, object, "Rotator", None);
    for a in ["Pitch", "Yaw", "Roll"] {
        t.prop("Int", rot, a, 0, 0);
    }
    let actor = t.class("Actor", object);
    for b in ["bDeleteMe", "bStatic", "bMovable", "bTickIsDisabled"] {
        t.prop("Bool", actor, b, 0, 0);
    }
    for v in ["Location", "Velocity"] {
        t.prop("Struct", actor, v, 0, vec);
    }
    t.prop("Struct", actor, "Rotation", 0, rot);
    t.prop("Float", actor, "CustomTimeDilation", 0, 0);
    t.prop("Float", actor, "LifeSpan", 0, 0);
    let wi = t.class("WorldInfo", actor);
    t.prop("Float", wi, "TimeSeconds", 0, 0);
    t.prop("Float", wi, "RealTimeSeconds", 0, 0);
    t.prop("Float", wi, "DeltaSeconds", 0, 0);
    t.prop("Float", wi, "TimeDilation", 0, 0);
    let controller = t.class("Controller", actor);
    t.prop("Float", controller, "MoveTimer", 0, 0);
    let pawn = t.class("Pawn", actor);
    t.prop("Object", pawn, "Controller", 0, controller);
    t.p.build()
}

fn build_synthetic_gameplay_world() -> GameplayWorld {
    let dir = std::env::temp_dir().join(format!(
        "ow_w6_drw_sync_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let _ = std::fs::create_dir_all(&dir);
    std::fs::write(dir.join("Engine.upk"), build_minimal_engine_upk())
        .expect("write synthetic Engine.upk");
    let store = PackageStore::open(dir.clone()).expect("open synth store");
    let defs = DefStore::new(store, IdentityPolicy::FirstInScanOrder, ParityMode::Off);
    let attrs = Rc::new(AttributeSystem::standard().expect("AttributeSystem::standard"));
    let vm = Vm::new(ObjectSpace::new(), defs, attrs, ParityMode::Off);
    let world = World::new(vm, play_balance().expect("play_balance"), &[]).expect("World::new");
    let gun = Gun::new(Err(NotYet::not_read(
        "synthetic test gun",
        "wave6_live_drawer_fx_e2e",
    )));
    let gw = GameplayWorld::new(
        world,
        CollisionWorld::new(Vec::new()),
        NavMap::new(Vec::new()),
        gun,
        true,
    )
    .expect("GameplayWorld::new");
    let _ = std::fs::remove_dir_all(&dir);
    gw
}

// ------------------------------------------------------------------------------------------------
// 1. Live cooked terrain normal-map resolution & GPU upload wiring (`w5-visual-ink`)
// ------------------------------------------------------------------------------------------------

#[test]
fn terrain_normal_registry_and_overrides_wire_into_gpu_terrain_upload() {
    let glacial_mesh = synthetic_terrain_mesh(
        "W6_Glacial_Terrain_0",
        "Glacial_P.Textures.DirtySnow_Dif",
    );
    let shelf_mesh = synthetic_terrain_mesh(
        "W6_SouthernShelf_Terrain_0",
        "SouthernShelf_P.Textures.IceCliff_Dif",
    );
    register_terrain_layer_normal(
        &glacial_mesh.name,
        glacial_mesh.vertices.len(),
        0,
        "Glacial_P.Textures.WasteLandRock_Nrm".to_string(),
    );
    register_terrain_layer_normal(
        &shelf_mesh.name,
        shelf_mesh.vertices.len(),
        0,
        "SouthernShelf_P.Textures.IceCliff_Nrm".to_string(),
    );

    let meshes = vec![glacial_mesh, shelf_mesh];
    let mut overrides = DetMap::new();

    // Registry lookup resolves cooked companion normal paths populated by `prepare_terrain_textures`.
    assert_eq!(
        PlayDrawer::resolve_terrain_layer_normal_path(&meshes, &overrides, 0, 0).as_deref(),
        Some("Glacial_P.Textures.WasteLandRock_Nrm")
    );
    assert_eq!(
        PlayDrawer::resolve_terrain_layer_normal_path(&meshes, &overrides, 1, 0).as_deref(),
        Some("SouthernShelf_P.Textures.IceCliff_Nrm")
    );
    // Out-of-bounds mesh or unregistered slot returns None safely.
    assert_eq!(
        PlayDrawer::resolve_terrain_layer_normal_path(&meshes, &overrides, 99, 0),
        None
    );
    assert_eq!(
        PlayDrawer::resolve_terrain_layer_normal_path(&meshes, &overrides, 0, 3),
        None
    );

    // Whitespace-only override falls back to the cooked registry; non-empty override wins.
    overrides.insert((0, 0), "   ".to_string());
    assert_eq!(
        PlayDrawer::resolve_terrain_layer_normal_path(&meshes, &overrides, 0, 0).as_deref(),
        Some("Glacial_P.Textures.WasteLandRock_Nrm")
    );
    overrides.insert((0, 0), "Glacial_P.Textures.ExplicitSnow_Nrm".to_string());
    assert_eq!(
        PlayDrawer::resolve_terrain_layer_normal_path(&meshes, &overrides, 0, 0).as_deref(),
        Some("Glacial_P.Textures.ExplicitSnow_Nrm")
    );

    // Builder accepts overrides cleanly on PlayDrawer.
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let drawer = PlayDrawer::new_headless(report)
        .with_terrain(meshes.clone())
        .with_terrain_normal_overrides(overrides.clone());
    assert_eq!(drawer.uploaded_terrain_normal_maps(), 0);

    // When a headless wgpu adapter exists, prove `upload_terrain_with_gpu_textures_and_normals`
    // binds both GPU-native diffuse & cooked companion normal maps with zero validation errors.
    let instance = wgpu::Instance::default();
    if let Ok(adapter) =
        ow_host::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
        && let Ok((device, queue)) =
            ow_host::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
    {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut gpu_tex_src: GpuTextureSource = Box::new(|path: &str| {
            if path.ends_with("_Nrm") {
                Ok(GpuTexture::Rgba(synthetic_rgba_texture(
                    path,
                    [140, 128, 255, 255],
                )))
            } else if path.ends_with("_Dif") {
                Ok(GpuTexture::Rgba(synthetic_rgba_texture(
                    path,
                    [210, 220, 232, 255],
                )))
            } else {
                Err(format!("missing gpu tex {path}"))
            }
        });
        let mut rgba_tex_src: TextureSource = Box::new(|path: &str| {
            if path.ends_with("_Nrm") {
                Ok(synthetic_rgba_texture(path, [128, 140, 255, 255]))
            } else {
                Err(format!("missing rgba tex {path}"))
            }
        });
        let renderer = PlayDrawer::upload_terrain_with_gpu_textures_and_normals(
            &device,
            &queue,
            SCENE_HDR_FORMAT,
            &meshes,
            Some(&mut gpu_tex_src),
            &mut rgba_tex_src,
            &overrides,
        )
        .expect("upload_terrain_with_gpu_textures_and_normals");
        assert!(
            renderer.stats().normal_maps_uploaded >= 1,
            "expected cooked companion terrain normal maps uploaded, stats={:?}",
            renderer.stats()
        );
        assert!(
            ow_host::executor::block_on(scope.pop()).is_none(),
            "terrain normal-map GPU upload must produce zero wgpu validation errors"
        );
    }
}

// ------------------------------------------------------------------------------------------------
// 2. Live boss audio cues (`HAMMERLOCK_EYE_FIX_SFX`, `BOOM_BEWM_CANNON_FIRE_SFX`) & boss VFX
//    (`spawn_boom_bewm_cannonball_burst`, `spawn_flynt_fire_wave_burst`) in `PlayDrawer`
// ------------------------------------------------------------------------------------------------

#[test]
fn boss_sfx_and_vfx_dispatch_live_in_play_drawer() {
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report)
        .with_map_name("SouthernShelf_P")
        .with_audio(PlayAudioBridge::new_headless(None, 48_000, "SouthernShelf_P"));

    // Invalid / non-finite boss events must be rejected cleanly without panicking.
    assert!(!drawer.dispatch_hammerlock_eye_fix([f32::NAN, 0.0, 0.0]));
    assert!(!drawer.dispatch_boom_bewm_cannon_fire([f32::INFINITY, 0.0, 0.0]));
    assert!(!drawer.dispatch_boom_bewm_cannonball_burst(
        [100.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        -5.0,
    ));
    assert!(!drawer.dispatch_flynt_fire_wave_burst(
        [100.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        0.0,
    ));

    // Direct dispatch wires HAMMERLOCK_EYE_FIX_SFX, BOOM_BEWM_CANNON_FIRE_SFX,
    // spawn_boom_bewm_cannonball_burst, and spawn_flynt_fire_wave_burst cleanly.
    assert!(drawer.dispatch_hammerlock_eye_fix([250.0, -120.0, 90.0]));
    assert!(drawer.dispatch_boom_bewm_cannon_fire([900.0, 400.0, 220.0]));
    assert!(drawer.dispatch_boom_bewm_cannonball_burst(
        [320.0, 40.0, 16.0],
        [0.0, 0.0, 1.0],
        BIG_BERTHA_BLAST_RADIUS_UU as f32,
    ));
    assert!(drawer.dispatch_flynt_fire_wave_burst(
        [420.0, -180.0, 80.0],
        [1.0, 0.0, 0.0],
        260.0,
    ));
    assert!(
        drawer
            .last_dispatched_boss_sfx_events()
            .contains(&HAMMERLOCK_EYE_FIX_SFX)
    );
    assert!(
        drawer
            .last_dispatched_boss_sfx_events()
            .contains(&BOOM_BEWM_CANNON_FIRE_SFX)
    );

    // Automatic `PlayDrawer::snapshot` triggers:
    // (a) Eye sparks turning off while Sir Hammerlock is present fires HAMMERLOCK_EYE_FIX_SFX once.
    let mut snap1 = base_snapshot(Duration::from_millis(100));
    snap1.eye_sparks_active = true;
    snap1.story_actors.push(story_actor(
        "sir_hammerlock",
        StoryActorArchetype::SirHammerlock,
        [200.0, 0.0, 0.0],
        0.0,
        StoryAnimRole::Work,
    ));
    snap1.story_actors.push(story_actor(
        "claptrap",
        StoryActorArchetype::Claptrap,
        [260.0, 0.0, 0.0],
        3.14,
        StoryAnimRole::Idle,
    ));
    drawer.snapshot(&snap1);
    assert!(drawer.last_dispatched_boss_sfx_events().is_empty());

    let mut snap2 = base_snapshot(Duration::from_millis(200));
    snap2.eye_sparks_active = false;
    snap2.story_actors = snap1.story_actors.clone();
    drawer.snapshot(&snap2);
    assert!(
        drawer
            .last_dispatched_boss_sfx_events()
            .contains(&HAMMERLOCK_EYE_FIX_SFX),
        "eye-repair completion next to Sir Hammerlock must dispatch HAMMERLOCK_EYE_FIX_SFX"
    );

    // Repeating frame with sparks still off must NOT spam HAMMERLOCK_EYE_FIX_SFX a second time.
    let mut snap3 = base_snapshot(Duration::from_millis(300));
    snap3.eye_sparks_active = false;
    snap3.story_actors = snap1.story_actors.clone();
    drawer.snapshot(&snap3);
    assert!(
        !drawer
            .last_dispatched_boss_sfx_events()
            .contains(&HAMMERLOCK_EYE_FIX_SFX),
        "HAMMERLOCK_EYE_FIX_SFX must deduplicate across subsequent frames"
    );

    // (b) Explicit `StoryWorldSfxEvent` carrying BOOM_BEWM_CANNON_FIRE_SFX + Flynt Fire burst.
    let mut snap4 = base_snapshot(Duration::from_millis(400));
    snap4.story_world_sfx_events.push(StoryWorldSfxEvent {
        event_name: BOOM_BEWM_CANNON_FIRE_SFX,
        position_uu: [800.0, 200.0, 120.0],
        gain: 1.0,
        max_distance_uu: 5_000.0,
    });
    snap4.story_actors.push(story_actor(
        "captain_flynt",
        StoryActorArchetype::BossCaptainFlynt,
        [500.0, 0.0, 0.0],
        0.0,
        StoryAnimRole::Attack,
    ));
    snap4
        .elemental_bursts
        .push(([520.0, 0.0, 72.0], VfxElement::Fire, 260.0));
    drawer.snapshot(&snap4);
    assert!(
        drawer
            .last_dispatched_boss_sfx_events()
            .contains(&BOOM_BEWM_CANNON_FIRE_SFX)
    );

    // (c) `render_projectile_visual_frame_with_surface` routes Big Bertha (`360 uu`) explosive
    // detonations through `spawn_boom_bewm_cannonball_burst` (heavy smoke plumes + shockwave rings).
    let mut vfx = VfxState::new();
    let mut frame = ProjectileVisualFrame::default();
    frame.explosions.push(ExplosionVfxEvent {
        origin: [400.0, 150.0, 24.0],
        normal: [0.0, 0.0, 1.0],
        radius: BIG_BERTHA_BLAST_RADIUS_UU,
        element: DamageElement::Explosive,
        kind: ProjectileKind::CannonShell,
    });
    render_projectile_visual_frame_with_surface(
        &mut vfx,
        &frame,
        ImpactSurfaceKind::Snow,
        ImpactDecalKind::IceCrack,
    );
    assert!(
        vfx.combat_alpha_particle_count() >= 8,
        "Big Bertha cannonball detonation must emit heavy artillery smoke plumes"
    );
}

// ------------------------------------------------------------------------------------------------
// 3. Live HUD warning pulses & `HudViewportLayout` safety (`w5-hud-echo`)
// ------------------------------------------------------------------------------------------------

#[test]
fn hud_warning_pulses_and_viewport_layout_are_safe_across_resolutions_and_edge_inputs() {
    let viewports = [
        (1280, 720),
        (1920, 1080),
        (2560, 1440),
        (3840, 2160),
        (3440, 1440),
        (0, 0),
    ];

    // Healthy & shielded player emits zero pulses and zero overlay rects.
    let mut healthy_hud = HudSnapshot::default();
    healthy_hud.health = Some(90.0);
    healthy_hud.max_health = Some(100.0);
    healthy_hud.shield = Some(80.0);
    healthy_hud.max_shield = Some(100.0);
    for vp in viewports {
        let (hp_p, sh_p, layout) = PlayDrawer::compute_hud_warning_pulses_and_layout(
            Some(&healthy_hud),
            DownPhase::Alive,
            1.25,
            vp,
        );
        assert_eq!(hp_p, 0.0);
        assert_eq!(sh_p, 0.0);
        assert!(layout.scale.is_finite() && layout.scale > 0.0);
        let mut rects = Vec::new();
        PlayDrawer::append_hud_warning_pulse_overlay_rects(&mut rects, hp_p, sh_p, layout, false);
        assert!(
            rects.is_empty(),
            "healthy player must emit zero warning overlay rects"
        );
    }

    // Critical health (15/100) + depleted shield (0/100) produces finite bounded pulses & rects.
    let mut danger_hud = HudSnapshot::default();
    danger_hud.health = Some(15.0);
    danger_hud.max_health = Some(100.0);
    danger_hud.shield = Some(0.0);
    danger_hud.max_shield = Some(100.0);
    for vp in viewports {
        let (hp_p, sh_p, layout) = PlayDrawer::compute_hud_warning_pulses_and_layout(
            Some(&danger_hud),
            DownPhase::Alive,
            0.5,
            vp,
        );
        assert!(
            hp_p > 0.0 && hp_p <= 1.0,
            "critical HP pulse out of range: {hp_p}"
        );
        assert!(
            sh_p > 0.0 && sh_p <= 1.0,
            "depleted shield pulse out of range: {sh_p}"
        );
        let mut rects_fallback = Vec::new();
        PlayDrawer::append_hud_warning_pulse_overlay_rects(
            &mut rects_fallback,
            hp_p,
            sh_p,
            layout,
            false,
        );
        assert_eq!(
            rects_fallback.len(),
            5,
            "4 edge strips + 1 fallback shield bar accent"
        );
        for r in &rects_fallback {
            assert!(r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite());
            assert!(r.x1 >= r.x0 && r.y1 >= r.y0);
        }
        let mut rects_native = Vec::new();
        PlayDrawer::append_hud_warning_pulse_overlay_rects(
            &mut rects_native,
            hp_p,
            sh_p,
            layout,
            true,
        );
        assert_eq!(
            rects_native.len(),
            0,
            "native BL2 HUD suppresses both fallback shield bar and non-BL2 4-edge red strips (ref_angel_live.png)"
        );
    }

    // FFYL / Downed phase zeroes both pulses so FFYL post-process owns the screen cleanly.
    let (down_hp, down_sh, _) = PlayDrawer::compute_hud_warning_pulses_and_layout(
        Some(&danger_hud),
        DownPhase::Downed,
        0.5,
        (1920, 1080),
    );
    assert_eq!(down_hp, 0.0);
    assert_eq!(down_sh, 0.0);

    // NaN / Inf inputs never panic or propagate non-finite values.
    let mut bad_hud = HudSnapshot::default();
    bad_hud.health = Some(f32::NAN);
    bad_hud.max_health = Some(f32::INFINITY);
    bad_hud.shield = Some(f32::NEG_INFINITY);
    bad_hud.max_shield = Some(f32::NAN);
    let (bad_hp, bad_sh, _) = PlayDrawer::compute_hud_warning_pulses_and_layout(
        Some(&bad_hud),
        DownPhase::Alive,
        f32::NAN,
        (1280, 720),
    );
    assert_eq!(bad_hp, 0.0);
    assert_eq!(bad_sh, 0.0);

    // `PlayDrawer::snapshot` syncs `live_hud_warning_pulses()` & `live_hud_viewport_layout()` live.
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report).with_map_name("Glacial_P");
    let mut snap = base_snapshot(Duration::from_millis(500));
    snap.hud = Some(danger_hud);
    drawer.snapshot(&snap);
    let (live_hp, live_sh) = drawer.live_hud_warning_pulses();
    assert!(live_hp > 0.0);
    assert!(live_sh > 0.0);
    assert!(drawer.live_hud_viewport_layout().scale > 0.0);
}

// ------------------------------------------------------------------------------------------------
// 4. Clean map-transition & front-end menu resets (`w5-menus-gear-visuals`)
// ------------------------------------------------------------------------------------------------

#[test]
fn map_transition_and_front_end_return_reset_menus_and_drawer_cleanly() {
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report)
        .with_map_name("Glacial_P")
        .with_audio(PlayAudioBridge::new_headless(None, 48_000, "Glacial_P"));

    // Dirty PauseMovieState (open on QuitConfirm + custom user option) & CharacterSelectState.
    let mut pause_movie = PauseMovieState::bl2_default();
    pause_movie.pause.map_label = "Glacial_P".to_string();
    let mut custom_opts = *pause_movie.options();
    custom_opts.fov_deg = 100.0;
    pause_movie.set_options(custom_opts);
    pause_movie.open_options();
    pause_movie.open_quit_confirm(PauseSaveStatus::SavedAtCheckpoint);
    assert!(pause_movie.pause.open);
    assert_eq!(pause_movie.page, PauseMoviePage::QuitConfirm);

    let mut char_select = CharacterSelectState::synthetic_all_six();
    assert!(char_select.select_class(VaultHunterClass::Assassin));
    assert!(char_select.back());
    assert!(char_select.cancelled);

    // Dirty PlayDrawer with boss SFX/VFX & critical HUD state.
    assert!(drawer.dispatch_boom_bewm_cannon_fire([100.0, 200.0, 50.0]));
    assert!(!drawer.last_dispatched_boss_sfx_events().is_empty());

    // Transition to SouthernShelf_P: resets pause movie cleanly while preserving user FOV option.
    let _ = drawer.reset_for_map_transition("SouthernShelf_P", Some(&mut pause_movie), None, true);
    assert!(!pause_movie.pause.open);
    assert_eq!(pause_movie.page, PauseMoviePage::Root);
    assert_eq!(pause_movie.pause.map_label, "SouthernShelf_P");
    assert!((pause_movie.options().fov_deg - 100.0).abs() < 1e-4);
    assert!(drawer.last_dispatched_boss_sfx_events().is_empty());
    assert_eq!(drawer.live_hud_warning_pulses(), (0.0, 0.0));

    // Return to Menumap Front-End: resets PauseMovieState, FrontEndMenuState, and CharacterSelectState.
    pause_movie.open_options();
    drawer.reset_for_front_end_return(Some(&mut pause_movie), None, true);
    assert!(!pause_movie.pause.open);
    assert_eq!(pause_movie.page, PauseMoviePage::Root);

    let mut fe = FrontEndMenuState::new(false);
    fe.page = FrontEndPage::Options;
    fe.selected_class = VaultHunterClass::Assassin;
    fe.new_game_select = true;
    fe.reset_for_main_menu(true);
    assert!(fe.open);
    assert_eq!(fe.page, FrontEndPage::Main);
    assert!(fe.has_saved_session);
    assert_eq!(fe.selected_index, 0);
    assert_eq!(fe.selected_class, VaultHunterClass::Siren);
    assert!(!fe.new_game_select);

    char_select.reset_for_new_game();
    assert!(!char_select.cancelled);
    assert_eq!(char_select.ui_state, CharacterSelectUiState::ChooseCharacter);
    assert_eq!(char_select.selected_class(), VaultHunterClass::Siren);
    assert!(char_select.confirmed_selection().is_none());
}

// ------------------------------------------------------------------------------------------------
// 5. `world_sync.rs` map-transition cleanliness, `shutdown()`, and panic/stop state hygiene
// ------------------------------------------------------------------------------------------------

#[test]
fn world_sync_map_transition_reset_and_link_shutdown_and_panic_hygiene() {
    // (a) GameplayWorld preserves LevelCollisionProvider & WorldMissionBridge across transient reset
    //     while clearing stale queued commands cleanly.
    let level_col = LevelCollision::from_world(CollisionWorld::new(Vec::new()), DetMap::new());
    let mut gw = build_synthetic_gameplay_world()
        .with_level_collision(Arc::new(RwLock::new(level_col)))
        .expect("with_level_collision");
    assert!(gw.level_collision_provider().is_some());
    gw.queue_command(GameplayStepCmd::SetCollisionSourceEnabled {
        source: 7,
        enabled: false,
    });
    gw.queue_command(GameplayStepCmd::SetDynamicBlockingVolumeEnabled {
        actor_path: "Door_Gate_0".to_string(),
        enabled: false,
    });
    assert_eq!(gw.pending_command_count(), 2);
    gw.reset_transient_state_for_map_transition();
    assert_eq!(
        gw.pending_command_count(),
        0,
        "map transition reset must discard stale queued GameplayStepCmd entries"
    );
    assert!(
        gw.level_collision_provider().is_some(),
        "LevelCollisionProvider handle must remain intact"
    );
    assert!(
        gw.mission_bridge().try_borrow().is_ok(),
        "WorldMissionBridge must remain cleanly borrowable"
    );

    // (b) GameplayWorldLink::shutdown deterministically joins the worker thread and leaves zero
    //     stale frame state on subsequent steps.
    let (mut link, _summary) = GameplayWorldLink::spawn(Box::new(|| {
        Ok((build_synthetic_gameplay_world(), LoadSummary::default()))
    }))
    .expect("spawn GameplayWorldLink");
    assert!(link.is_alive());
    let rep1 = link.step_gameplay(&make_step_req(1, 1.0 / 60.0));
    assert!(rep1.world_frame.halted.is_none());
    link.shutdown();
    assert!(!link.is_alive());
    let rep_after_shutdown = link.step_gameplay(&make_step_req(2, 1.0 / 60.0));
    assert!(rep_after_shutdown.world_frame.halted.is_some());
    assert!(rep_after_shutdown.shot.is_none());
    assert_eq!(rep_after_shutdown.combat_hits, 0);
    assert_eq!(rep_after_shutdown.combat_kills, 0);
    assert!(rep_after_shutdown.authoritative_teleport.is_none());
    assert!(rep_after_shutdown.respawn_handoff.is_none());
    assert!(rep_after_shutdown.hud.world_halted.is_some());

    // (c) Worker panic on tick 2 clears ALL transient combat/teleport/mission fields AND preserves
    //     the original `"panicked"` halt reason on tick 3 (never overwritten with `"stopped"`).
    let (mut panic_link, _summary) = GameplayWorldLink::spawn(Box::new(|| {
        let mut gw = build_synthetic_gameplay_world();
        let ticks = std::cell::Cell::new(0u32);
        ow_world::world::add_tick_hook(
            &mut gw.world_mut().vm,
            "w6::panic_tick_2",
            Rc::new(move |_vm, _dt| {
                let n = ticks.get() + 1;
                ticks.set(n);
                if n >= 2 {
                    panic!("synthetic w6 worker panic");
                }
                Ok(())
            }),
        )
        .map_err(|e| e.to_string())?;
        Ok((gw, LoadSummary::default()))
    }))
    .expect("spawn panic GameplayWorldLink");

    let ok_rep = panic_link.step_gameplay(&make_step_req(1, 0.02));
    assert!(ok_rep.world_frame.halted.is_none());

    let panic_rep2 = panic_link.step_gameplay(&make_step_req(2, 0.02));
    assert!(!panic_link.is_alive());
    let halt2 = panic_rep2
        .world_frame
        .halted
        .as_ref()
        .expect("panic must halt world_frame");
    assert!(
        halt2.message.contains("panicked"),
        "expected panic halt reason, got: {}",
        halt2.message
    );
    assert!(panic_rep2.shot.is_none());
    assert!(panic_rep2.pellet_impacts.is_empty());
    assert_eq!(panic_rep2.combat_hits, 0);
    assert_eq!(panic_rep2.combat_kills, 0);
    assert!(!panic_rep2.interact_used);
    assert!(!panic_rep2.phaselock_cast);
    assert!(panic_rep2.arms_trigger.is_none());
    assert!(panic_rep2.authoritative_teleport.is_none());
    assert!(panic_rep2.respawn_handoff.is_none());
    assert!(panic_rep2.mission_events.is_empty());
    assert!(panic_rep2.behavior_effects.is_empty());
    assert!(panic_rep2.active_missions.is_empty());

    // Subsequent step on tick 3 must preserve the original `"panicked"` halt reason cleanly.
    let panic_rep3 = panic_link.step_gameplay(&make_step_req(3, 0.02));
    let halt3 = panic_rep3
        .world_frame
        .halted
        .as_ref()
        .expect("halt must remain set on tick 3");
    assert!(
        halt3.message.contains("panicked"),
        "tick 3 must preserve original panic reason instead of overwriting with stopped: {}",
        halt3.message
    );
}
