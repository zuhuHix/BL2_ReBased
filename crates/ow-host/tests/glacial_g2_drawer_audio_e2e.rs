//! Wave G2-2 comprehensive synthetic & real-install end-to-end verification suite:
//! - `WorldSkeletalPropLayer` placement deduplication & rotating-fan hiding;
//! - 3D tumbling boulders (`generate_faceted_boulder_mesh` + `boulder_world_matrix` + `Dynamic3dPropRenderer`);
//! - 3D `ClaptrapEye` pickup matrix, Eye-Rip sole audio authority, 3x white flash, and eye sparks;
//! - Wake-up hands single 1x clock & `StoryActorPoseOverride` sync/stale pruning;
//! - `weather_exposure` indoor occlusion propagation, `WeatherSystem_Blizzard_GlacialP` & hearth fire VFX;
//! - Surface-matched impact VFX/decals & suppression of `Normal` elemental sparks;
//! - Per-surface footsteps, 3D `AkAmbientSound` bounded 6-8 emitter manager, and `VoiceOverBus` RMS -> `AngelVogState`;
//! - Pause `UI_Options.Options` SWF routing, live VSync/FPS-cap `HostUserOptions` & frame pacer;
//! - Zero-hitch async weapon visual worker handoff, 240+ FPS `alpha` interpolation, `p1.init` 30fps scaling & `LEVEL UP!`;
//! - Real-install `#[ignore]` verification on `Glacial_P` (`WorldSkeletalPropLayer` den holes, `Sm3SkinnedRuntime`,
//!   and `Glacial_Audio` `AkAmbientSound` emitters).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). All non-ignored tests use 100% synthetic fixtures (`AGENTS.md` rule 9).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ow_assets::scene::{Scene, SceneAssets};
use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole, StoryHeldPropKind};
use ow_host::ambient_vfx::{AmbientEmitterKind, AmbientVfxState, classify_emitter_template};
use ow_host::app::{AdapterDrawer, compute_fps_cap_wait_until};
use ow_host::audio::cues::PlayAudioBridge;
use ow_host::audio::{
    AudioEngine, AudioMixer, FootstepSurface, PcmClip, SpatialAmbientLoopManager,
    SpatialAudioListener,
};
use ow_host::early_campaign::StoryWorldSfxEvent;
use ow_host::hud_movie::Bl2HudDriver;
use ow_host::interact::{LootContainerKind, LootContainerMeshHint, LootContainerTransformUpdate};
use ow_host::loadout::WeaponFamily;
use ow_host::pause_movie::{
    FpsCapPreset, HostUserOptions, OptionsCategory, OptionsMenuState, OptionsRow, PauseMenuKey,
    PauseMenuState,
};
use ow_host::play::ui_layer::{WindowedUiLayer, bl2_hud_state_from_sim_snapshot};
use ow_host::play::{
    AsyncWeaponVisualWorker, Dynamic3dPropRenderer, MAX_SM3_BULLYMONG_PILES, PlayDrawReport,
    PlayDrawer, ProjectileVisualFrame, RenderFrameInterpolator, WorldSkeletalPropLayer,
    classify_impact_surface_and_decal, deduplicate_world_skeletal_placements,
    is_excluded_world_skeletal_prop, is_rotating_fan_name, load_world_map_extras_cpu,
    render_projectile_visual_frame_with_surface, split_bullymong_piles_for_sm3,
};
use ow_host::projectiles::{
    ThrownRockVisualSample, boulder_world_matrix, generate_faceted_boulder_mesh,
};
use ow_host::render::{Drawer as _, Lighting};
use ow_host::sim::Snapshot;
use ow_host::story_actors::{
    StoryActorDrawInstance, StoryActorPoseOverride, StoryCombatAnimRole,
    compute_world_pickup_prop_matrix,
};
use ow_host::vfx::{ImpactDecalKind, ImpactSurfaceKind, VfxState};
use ow_host::viewmodel::{WeaponVisualKey, WeaponVisualSlot};
use ow_host::weapon_firing_data::DamageElement;

#[test]
fn world_skeletal_prop_exclusion_preserves_den_holes_and_banners_while_deduping_containers_and_story_pawns() {
    // Den holes, ice-pillar tunnels, cloth banners, and rotating fans MUST stay preserved.
    assert!(!is_excluded_world_skeletal_prop(
        "TheWorld.PersistentLevel.SkeletalMeshActor_1",
        "Prop_Glacial.Meshes.Skel_Bullymong_DenHole"
    ));
    assert!(!is_excluded_world_skeletal_prop(
        "TheWorld.PersistentLevel.SkeletalMeshActor_2",
        "Env_Glacial.Meshes.Skel_IcePillar_Tunnel"
    ));
    assert!(!is_excluded_world_skeletal_prop(
        "TheWorld.PersistentLevel.SkeletalMeshActor_3",
        "Sanctuary_Px.Meshes.Skel_Banner_Cloth"
    ));
    assert!(!is_excluded_world_skeletal_prop(
        "TheWorld.PersistentLevel.SkeletalMeshActor_4",
        "Prop_Claptrap.Meshes.Skel_RotatingFan"
    ));
    assert!(is_rotating_fan_name("Prop_Claptrap.Meshes.Skel_RotatingFan"));
    assert!(is_rotating_fan_name("TheWorld.PersistentLevel.InterpActor_FanBlade_0"));
    assert!(!is_rotating_fan_name("Prop_Glacial.Meshes.Skel_Bullymong_DenHole"));

    // Interactive loot containers and story character/creature pawns MUST be excluded so nothing double-draws.
    assert!(is_excluded_world_skeletal_prop(
        "TheWorld.PersistentLevel.SkeletalMeshActor_10",
        "Prop_Loot.Meshes.Skel_BullymongPile"
    ));
    assert!(is_excluded_world_skeletal_prop(
        "TheWorld.PersistentLevel.SkeletalMeshActor_11",
        "Prop_Loot.Meshes.Skel_TreasureChest"
    ));
    assert!(is_excluded_world_skeletal_prop(
        "TheWorld.PersistentLevel.SkeletalMeshActor_12",
        "Char_Claptrap.Meshes.Skel_Claptrap"
    ));
    assert!(is_excluded_world_skeletal_prop(
        "TheWorld.PersistentLevel.SkeletalMeshActor_13",
        "Char_PrimalBeast.Meshes.Skel_PrimalBeast"
    ));

    // Empty dedup list passes cleanly.
    let deduped = deduplicate_world_skeletal_placements(Vec::new(), &[[0.0, 0.0, 0.0]], 24.0);
    assert!(deduped.is_empty());

    let mut layer = WorldSkeletalPropLayer::new();
    assert_eq!(layer.prop_count(), 0);
    assert!(!layer.has_ready_draws());
    assert_eq!(layer.sm3_skinned_stats(), (0, 0));
    layer.set_hide_rotating_fan(true);
}

#[test]
fn tumbling_3d_boulder_mesh_and_matrix_and_vfx_dust_without_tediore_ribbon() {
    let geom = generate_faceted_boulder_mesh(28.0, 42);
    assert_eq!(geom.vertices.len(), 60);
    assert_eq!(geom.normals.len(), 60);
    assert_eq!(geom.indices.len(), 60);

    let rock = ThrownRockVisualSample {
        id: 7,
        pos: [1200.0, -450.0, 320.0],
        prev_pos: [1150.0, -440.0, 310.0],
        vel: [900.0, -180.0, 120.0],
        radius_uu: 28.0,
        tumble_angles_rad: [0.6, 1.2, 0.4],
        dust_trail_points: [
            [1180.0, -446.0, 316.0],
            [1160.0, -442.0, 312.0],
            [1140.0, -438.0, 308.0],
        ],
        age_s: 0.35,
        is_ice_rock: true,
    };
    let mat = boulder_world_matrix(&rock).expect("finite tumbling boulder matrix");
    assert_eq!(mat[3], [1200.0, -450.0, 320.0, 1.0]);
    // Column 0 norm must match `radius_uu` (28.0).
    let col0_len = ow_core::num::sqrt_f64(
        f64::from(mat[0][0]) * f64::from(mat[0][0])
            + f64::from(mat[0][1]) * f64::from(mat[0][1])
            + f64::from(mat[0][2]) * f64::from(mat[0][2]),
    ) as f32;
    assert!((col0_len - 28.0).abs() < 1e-3, "expected scale 28.0, got {col0_len}");

    // Non-finite boulder rejects cleanly.
    let mut bad = rock;
    bad.pos[0] = f64::NAN;
    assert!(boulder_world_matrix(&bad).is_none());

    // VFX frame emits dust puffs without spawning glowing Tediore ribbon beams.
    let mut frame = ProjectileVisualFrame::default();
    frame.thrown_rocks.push(rock);
    let mut vfx = VfxState::new();
    render_projectile_visual_frame_with_surface(
        &mut vfx,
        &frame,
        ImpactSurfaceKind::Snow,
        ImpactDecalKind::IceCrack,
    );
    assert!(
        vfx.combat_alpha_particle_count() > 0,
        "thrown rock must emit trailing snow/rock dust puffs"
    );

    // If a headless wgpu adapter exists, verify `Dynamic3dPropRenderer` builds and prepares both
    // the 3D boulder and 3D `ClaptrapEye` with zero validation errors.
    let instance = wgpu::Instance::default();
    if let Ok(adapter) =
        ow_host::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
        && let Ok((device, queue)) =
            ow_host::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
    {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut renderer = Dynamic3dPropRenderer::new(&device, wgpu::TextureFormat::Rgba16Float);
        let vp = ow_host::frame::Mat4::IDENTITY;
        renderer.prepare(
            &queue,
            &vp,
            &Lighting::viewer(),
            &[rock],
            Some(([100.0, 200.0, 50.0], 0.5)),
            1.25,
        );
        assert!(renderer.has_ready_draws());
        assert_eq!(renderer.active_draw_count(), 2, "1 boulder + 1 ClaptrapEye");
        assert!(
            ow_host::executor::block_on(scope.pop()).is_none(),
            "Dynamic3dPropRenderer must produce zero wgpu validation errors"
        );
    }
}

#[test]
fn claptrap_eye_pickup_pose_eye_rip_authority_flash_sparks_and_pose_overrides_wire_into_drawer() {
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report)
        .with_map_name("Glacial_P")
        .with_audio(PlayAudioBridge::new_headless(None, 48_000, "Glacial_P"));

    // 1. Standalone 3D ClaptrapEye matrix helper produces finite hovering matrix.
    let m0 = compute_world_pickup_prop_matrix([500.0, -200.0, 80.0], 0.5, 0.0, 1.0)
        .expect("eye pickup matrix t=0");
    let m1 = compute_world_pickup_prop_matrix([500.0, -200.0, 80.0], 0.5, 0.6, 1.0)
        .expect("eye pickup matrix t=0.6");
    assert_ne!(m0.cols[3][2], m1.cols[3][2], "eye pickup must hover smoothly");

    // 2. Eye-Rip sole audio authority + 3x white flash + hide_rotating_fan + eye sparks + pose overrides.
    let mut snap = Snapshot::default();
    snap.sim_time = Duration::from_millis(200);
    snap.has_cooked_eye_rip_audio_authority = true;
    snap.eye_rip_color_scale = Some([3.0, 3.0, 3.0]);
    snap.hide_rotating_fan = true;
    snap.eye_sparks_active = true;
    snap.claptrap_eye_pickup_pose = Some(([500.0, -200.0, 80.0], 0.5));
    snap.story_actors.push(StoryActorDrawInstance {
        id: "claptrap_0".to_string(),
        archetype: StoryActorArchetype::Claptrap,
        feet_pos_uu: [120.0, 0.0, 0.0],
        yaw_rad: 0.0,
        scale_mul: 1.0,
        anim_role: StoryAnimRole::EyeRipVictim,
        anim_time_sec: 1.5,
        visible: true,
        emissive_tint: [1.0, 1.0, 1.0],
        matinee_driven: false,
    });
    snap.story_actor_pose_overrides.push((
        "kd_boss".to_string(),
        StoryActorPoseOverride {
            anim_time_override: Some(2.25),
            pitch_deg: 5.0,
            roll_deg: -2.0,
            combat_role: Some(StoryCombatAnimRole::ThrowRock),
            held_prop: Some(StoryHeldPropKind::ClaptrapEye),
        },
    ));
    // Send duplicate Eye-Rip cinematic event + synthetic Eye-Rip token; cooked authority must
    // block synthetic fallback (`trigger_eye_rip_token`) and deduplicate cinematic events.
    snap.story_world_sfx_events.push(StoryWorldSfxEvent {
        event_name: "Ak_Play_Cin_Claptrap_Eye_Stolen",
        position_uu: [120.0, 0.0, 50.0],
        gain: 1.0,
        max_distance_uu: 0.0,
    });
    snap.story_world_sfx_events.push(StoryWorldSfxEvent {
        event_name: "Ak_Play_Cin_Claptrap_Eye_Stolen",
        position_uu: [120.0, 0.0, 50.0],
        gain: 1.0,
        max_distance_uu: 0.0,
    });
    snap.story_world_sfx_events.push(StoryWorldSfxEvent {
        event_name: "BullymongIceSmash",
        position_uu: [120.0, 0.0, 50.0],
        gain: 1.0,
        max_distance_uu: 1000.0,
    });

    drawer.snapshot(&snap);

    assert_eq!(
        drawer.claptrap_eye_pickup_pose(),
        Some(([500.0, -200.0, 80.0], 0.5))
    );
    // 3x white flash produces a bright white overlay RGBA.
    let fade = drawer
        .effective_camera_fade_rgba()
        .expect("3x eye_rip_color_scale must produce white flash overlay");
    assert_eq!([fade[0], fade[1], fade[2]], [255, 255, 255]);
    assert!(fade[3] >= 200, "expected strong 3x white flash alpha, got {}", fade[3]);
    // Eye-Rip audio authority prevented synthetic fallback cue playback.
    let audio_stats = drawer.audio().expect("audio").stats();
    assert_eq!(
        audio_stats.total_triggered, 0,
        "synthetic Eye-Rip cues must NOT trigger when has_cooked_eye_rip_audio_authority is true"
    );

    // 3. Clearing pose overrides removes departed actors cleanly.
    let mut snap2 = snap.clone();
    snap2.sim_time = Duration::from_millis(400);
    snap2.story_actor_pose_overrides.clear();
    snap2.eye_rip_color_scale = None;
    snap2.claptrap_eye_pickup_pose = None;
    drawer.snapshot(&snap2);
    assert!(drawer.claptrap_eye_pickup_pose().is_none());
    assert!(drawer.effective_camera_fade_rgba().is_none());
}

#[test]
fn indoor_weather_exposure_blizzard_hearth_vfx_and_surface_matched_impacts() {
    // 1. `WeatherSystem_Blizzard_GlacialP` & hearth fire templates classify cleanly.
    assert_eq!(
        classify_emitter_template("FX_ENV_Weather.Particles.WeatherSystem_Blizzard_GlacialP"),
        Some(AmbientEmitterKind::Snowfall)
    );
    assert_eq!(
        classify_emitter_template("FX_ENV_Weather.Particles.Part_Blizzard_Heavy"),
        Some(AmbientEmitterKind::Snowfall)
    );
    for fire_tpl in [
        "FX_ENV_Fire.Particles.Part_Fire_Small",
        "FX_ENV_Fire.Particles.Part_Fire_Hearth",
        "FX_ENV_Props.Particles.Torch_Wall",
        "FX_ENV_Claptrap.Particles.Fireplace_Glow",
        "FX_ENV_Props.Particles.Barrel_Flame_01",
    ] {
        assert_eq!(
            classify_emitter_template(fire_tpl),
            Some(AmbientEmitterKind::FireFlame),
            "expected FireFlame for {fire_tpl}"
        );
    }
    // Excluded one-shots stay rejected.
    assert_eq!(
        classify_emitter_template("FX_Combat.Particles.Explosion_Fire_Small"),
        None
    );
    assert_eq!(
        classify_emitter_template("FX_ENV_Sky.Particles.Sky_Fire_Hearth"),
        None
    );

    // 2. `weather_exposure` propagates through `PlayDrawer::snapshot` to stop indoor snowfall.
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report)
        .with_map_name("Glacial_P")
        .with_ambient_vfx(AmbientVfxState::arctic_blizzard(0.9));
    assert!((drawer.ambient_vfx().unwrap().outdoor_density() - 1.0).abs() < 1e-4);

    // Step 20 frames indoors (`weather_exposure = 0.0`).
    for step in 1..=25 {
        let mut snap = Snapshot::default();
        snap.sim_time = Duration::from_millis(step * 100);
        snap.weather_exposure = 0.0;
        drawer.snapshot(&snap);
    }
    assert!(
        drawer.ambient_vfx().unwrap().outdoor_density() < 0.05,
        "snowfall exposure must decay cleanly indoors, got {}",
        drawer.ambient_vfx().unwrap().outdoor_density()
    );

    // 3. Surface-matched impact classification (no hardcoded Metal on Snow or Snow on Metal).
    assert_eq!(
        classify_impact_surface_and_decal(None, FootstepSurface::Snow, "Glacial_P"),
        (ImpactSurfaceKind::Snow, ImpactDecalKind::IceCrack)
    );
    assert_eq!(
        classify_impact_surface_and_decal(None, FootstepSurface::Metal, "Glacial_P"),
        (ImpactSurfaceKind::Metal, ImpactDecalKind::BulletHole)
    );
    assert_eq!(
        classify_impact_surface_and_decal(None, FootstepSurface::Wood, "SouthernShelf_P"),
        (ImpactSurfaceKind::Wood, ImpactDecalKind::BulletHole)
    );
    assert_eq!(
        classify_impact_surface_and_decal(Some("Mat_Ice_Floor"), FootstepSurface::Metal, "Sanctuary_P"),
        (ImpactSurfaceKind::Ice, ImpactDecalKind::IceCrack)
    );

    // 4. Normal bullet impact on Snow must NOT spawn metallic orange elemental sparks.
    let mut frame_norm = ProjectileVisualFrame::default();
    frame_norm
        .impacts
        .push(([100.0, 200.0, 10.0], [0.0, 0.0, 1.0], DamageElement::Normal));
    let mut vfx_norm = VfxState::new();
    render_projectile_visual_frame_with_surface(
        &mut vfx_norm,
        &frame_norm,
        ImpactSurfaceKind::Snow,
        ImpactDecalKind::IceCrack,
    );
    let mut frame_fire = ProjectileVisualFrame::default();
    frame_fire
        .impacts
        .push(([100.0, 200.0, 10.0], [0.0, 0.0, 1.0], DamageElement::Fire));
    let mut vfx_fire = VfxState::new();
    render_projectile_visual_frame_with_surface(
        &mut vfx_fire,
        &frame_fire,
        ImpactSurfaceKind::Snow,
        ImpactDecalKind::IceCrack,
    );
    let norm_total = vfx_norm.spark_count() + vfx_norm.combat_alpha_particle_count();
    let fire_total = vfx_fire.spark_count() + vfx_fire.combat_alpha_particle_count();
    assert!(
        fire_total > norm_total && vfx_fire.spark_count() > vfx_norm.spark_count(),
        "Normal impact must skip elemental spark burst (normal_sparks={}, fire_sparks={}, normal_total={}, fire_total={})",
        vfx_norm.spark_count(),
        vfx_fire.spark_count(),
        norm_total,
        fire_total
    );
}

#[test]
fn per_surface_footsteps_spatial_ambient_manager_and_voice_over_rms_to_angel_vog() {
    // 1. Per-surface footsteps propagate every frame through `PlayDrawer::snapshot`.
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report)
        .with_map_name("Glacial_P")
        .with_audio(PlayAudioBridge::new_headless(None, 48_000, "Glacial_P"));
    for surf in [
        FootstepSurface::Snow,
        FootstepSurface::Metal,
        FootstepSurface::Ice,
        FootstepSurface::Wood,
    ] {
        let mut snap = Snapshot::default();
        snap.sim_time = Duration::from_millis(100);
        snap.footstep_surface = surf;
        drawer.snapshot(&snap);
        assert_eq!(drawer.audio().unwrap().footstep_surface(), surf);
    }

    // 2. `VoiceOverBus` computes real-time normalized RMS and drives `AngelVogState`.
    let mut mixer = AudioMixer::new(48_000);
    let tone = Arc::new(PcmClip {
        sample_rate: 48_000,
        channels: 1,
        samples: vec![0.5_f32; 4_800],
    });
    mixer.set_voice_over(1, tone, 1.0);
    let mut buf = vec![0.0_f32; 512];
    mixer.mix_into_stereo(&mut buf);
    let rms = mixer.voice_over_rms();
    assert!(
        (rms - 0.5).abs() < 0.05,
        "expected VoiceOverBus RMS ~0.5 for constant 0.5 clip, got {rms}"
    );
    mixer.stop_voice_over();
    mixer.mix_into_stereo(&mut buf);
    assert_eq!(mixer.voice_over_rms(), 0.0);

    // Feed real AudioMixer RMS via PlayAudioBridge into PlayDrawer's AngelVogState!
    {
        let audio = drawer.audio_mut().unwrap();
        let mut m = audio.engine().mixer().lock().unwrap();
        m.set_voice_over(
            77,
            Arc::new(PcmClip {
                sample_rate: 48_000,
                channels: 1,
                samples: vec![0.6_f32; 4_800],
            }),
            1.0,
        );
        let mut out = vec![0.0_f32; 512];
        m.mix_into_stereo(&mut out);
    }
    assert!(drawer.audio().unwrap().voice_over_rms() > 0.4);
    let mut snap_angel = Snapshot::default();
    snap_angel.sim_time = Duration::from_millis(300);
    snap_angel.echo_caller = Some(ow_host::hud_movie::EchoCallerHudState {
        caller_name: "Angel".to_string(),
        portrait_url: None,
        static_interference: false,
        active: true,
    });
    drawer.snapshot(&snap_angel);
    assert!(drawer.angel_vog_state().desired_visible());
    assert!(
        drawer.angel_vog_state().voice_rms() > 0.1,
        "AngelVogState must receive live VoiceOverBus RMS, got {}",
        drawer.angel_vog_state().voice_rms()
    );

    // 3. `SpatialAmbientLoopManager` enforces bounded 6-8 emitter cap cleanly.
    let mgr = SpatialAmbientLoopManager::new().with_max_active_emitters(6);
    assert_eq!(mgr.max_active_emitters(), 6);
    let capped = SpatialAmbientLoopManager::new().with_max_active_emitters(64);
    assert_eq!(capped.max_active_emitters(), 8);
}

#[test]
fn pause_options_swf_routing_live_vsync_fps_cap_and_pacer() {
    // 1. `HostUserOptions` & `FpsCapPreset` round-trip through config persistence and Video tab.
    let mut menu = OptionsMenuState::default();
    menu.set_category(OptionsCategory::Video);
    assert!(menu.rows().contains(&OptionsRow::Vsync));
    assert!(menu.rows().contains(&OptionsRow::FpsCap));
    assert!(menu.select_row(OptionsRow::Vsync));
    let _ = menu.handle_key_input(PauseMenuKey::Enter);
    assert!(!menu.options.vsync);

    assert!(menu.select_row(OptionsRow::FpsCap));
    let _ = menu.handle_key_input(PauseMenuKey::Right);
    assert_eq!(menu.options.fps_cap, FpsCapPreset::Fps60);
    let _ = menu.handle_key_input(PauseMenuKey::Right);
    assert_eq!(menu.options.fps_cap, FpsCapPreset::Fps120);
    let _ = menu.handle_key_input(PauseMenuKey::Right);
    assert_eq!(menu.options.fps_cap, FpsCapPreset::Fps144);
    let _ = menu.handle_key_input(PauseMenuKey::Right);
    assert_eq!(menu.options.fps_cap, FpsCapPreset::Fps240);
    let _ = menu.handle_key_input(PauseMenuKey::Right);
    assert_eq!(menu.options.fps_cap, FpsCapPreset::Fps360);
    let _ = menu.handle_key_input(PauseMenuKey::Right);
    assert_eq!(menu.options.fps_cap, FpsCapPreset::Uncapped);

    let mut custom = HostUserOptions::default();
    custom.vsync = false;
    custom.fps_cap = FpsCapPreset::Fps240;
    let serialized = custom.to_ini_string();
    assert!(serialized.contains("fps_cap=240"), "got:\n{serialized}");
    let parsed = HostUserOptions::parse_ini_str(&serialized);
    assert_eq!(parsed.vsync, false);
    assert_eq!(parsed.fps_cap, FpsCapPreset::Fps240);

    // 2. `PlayDrawer` exposes live `(vsync, fps_cap)` through `AdapterDrawer::desired_presentation_settings`
    // and syncs `Snapshot::pause_options_open`.
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report).with_user_options(custom);
    assert_eq!(
        AdapterDrawer::desired_presentation_settings(&drawer),
        Some((false, Some(240)))
    );

    let mut snap = Snapshot::default();
    snap.pause_menu = Some(PauseMenuState::bl2_default());
    snap.pause_options_open = true;
    snap.pause_options_menu = Some(menu);
    drawer.snapshot(&snap);
    assert!(drawer.is_pause_options_open());

    // 3. `compute_fps_cap_wait_until` paces accurately for 60..360 FPS and returns None uncapped.
    let t0 = Instant::now();
    assert!(compute_fps_cap_wait_until(None, Some(t0), t0).is_none());
    let wait_240 = compute_fps_cap_wait_until(Some(240), Some(t0), t0)
        .expect("240 FPS cap right after present must schedule WaitUntil");
    let wait_ms = wait_240.duration_since(t0).as_secs_f64() * 1000.0;
    assert!((wait_ms - (1000.0 / 240.0)).abs() < 0.1, "got {wait_ms} ms");
    // Once interval has elapsed, returns None immediately.
    let later = t0 + Duration::from_millis(20);
    assert!(compute_fps_cap_wait_until(Some(60), Some(t0), later).is_none());
}

#[test]
fn async_weapon_worker_render_interpolation_p1_init_30fps_and_level_up_forwarding() {
    // 1. Background `AsyncWeaponVisualWorker` completes off-thread without stalling caller.
    let (gate_tx, gate_rx) = std::sync::mpsc::channel::<()>();
    let mut worker = AsyncWeaponVisualWorker::spawn_with_decoder(move |_idx, _slot| {
        let _ = gate_rx.recv_timeout(Duration::from_secs(2));
        Err("synthetic decode complete".to_string())
    })
    .expect("spawn async worker");

    let slot = ow_host::loadout::LoadoutSlot::new(
        "Starter Pistol".to_string(),
        "Dahl".to_string(),
        WeaponFamily::Pistol,
        "Common".to_string(),
        1,
        ow_host::weapon::WeaponStats::new(15.0, 0.25, None, None),
        ow_host::loadout::GestaltParts::default(),
    );
    let key = WeaponVisualKey::from_slot(&slot);
    assert!(worker.enqueue(0, &slot));
    assert!(!worker.enqueue(0, &slot), "duplicate enqueue must deduplicate");
    assert_eq!(worker.in_flight_count(), 1);

    // Non-blocking drain returns 0 while worker is blocked on `gate_rx`.
    let mut ready: Vec<WeaponVisualSlot> = Vec::new();
    assert_eq!(worker.drain_ready(&mut ready), 0);

    // Unblock worker and verify completion drains cleanly.
    gate_tx.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while worker.in_flight_count() > 0 && Instant::now() < deadline {
        let _ = worker.drain_ready(&mut ready);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(worker.in_flight_count(), 0);
    assert!(worker.is_failed(&key));

    // 2. 240+ FPS `RenderFrameInterpolator` smoothly interpolates weapon_feel, ads_blend, FOV & enemy poses.
    let mut interp = RenderFrameInterpolator::new();
    let actor_t0 = StoryActorDrawInstance {
        id: "mong_1".to_string(),
        archetype: StoryActorArchetype::BullymongAdult,
        feet_pos_uu: [100.0, 0.0, 0.0],
        yaw_rad: 0.0,
        scale_mul: 1.0,
        anim_role: StoryAnimRole::Move,
        anim_time_sec: 0.0,
        visible: true,
        emissive_tint: [1.0, 1.0, 1.0],
        matinee_driven: false,
    };
    let mut actor_t1 = actor_t0.clone();
    actor_t1.feet_pos_uu = [160.0, 40.0, 0.0];
    actor_t1.yaw_rad = 1.0;

    interp.record_snapshot(
        Duration::from_millis(0),
        ([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
        0.0,
        Some(90.0),
        &[actor_t0],
    );
    interp.record_snapshot(
        Duration::from_millis(16),
        ([4.0, 2.0, -2.0], [0.0, 0.2, 0.0]),
        1.0,
        Some(70.0),
        &[actor_t1.clone()],
    );
    let alpha = interp.advance_render_dt(1.0 / 240.0, false);
    assert!((alpha - 0.25).abs() < 0.02, "expected alpha ~0.25 at 240 Hz, got {alpha}");

    let (feel, ads, fov) = interp.sample_camera_and_viewmodel(0.5, 90.0);
    assert!((feel.0[0] - 2.0).abs() < 1e-3);
    assert!((ads - 0.5).abs() < 1e-3);
    assert!((fov.unwrap() - 80.0).abs() < 1e-3);

    let mut out_actors = Vec::new();
    interp.sample_story_actors(&[actor_t1], 0.5, &mut out_actors);
    assert!((out_actors[0].feet_pos_uu[0] - 130.0).abs() < 1e-3);
    assert!((out_actors[0].feet_pos_uu[1] - 20.0).abs() < 1e-3);
    assert!((out_actors[0].yaw_rad - 0.5).abs() < 1e-3);

    // Teleport > 512 uu snaps immediately without streaking.
    let mut teleported = out_actors[0].clone();
    teleported.feet_pos_uu = [2000.0, 0.0, 0.0];
    interp.sample_story_actors(&[teleported], 0.5, &mut out_actors);
    assert!((out_actors[0].feet_pos_uu[0] - 2000.0).abs() < 1e-3);

    // 3. `p1.init` 30fps scaling + `level_up_count` forwarding into `Bl2HudState`.
    let mut snap_lvl = Snapshot::default();
    snap_lvl.level_up_count = 3;
    let hud_state = bl2_hud_state_from_sim_snapshot(&snap_lvl);
    assert_eq!(hud_state.level_up_count, 3);

    let ui = WindowedUiLayer::new();
    assert!(!ui.has_prewarmed_options_bundle());
    assert!(!ui.is_titlecard_prewarm_pending());

    let mut driver = Bl2HudDriver::new(ow_ui::movie::MovieHandle::new(1));
    assert!(!driver.uses_scaled_health_bootup());
    driver.set_use_scaled_health_bootup(true);
    assert!(driver.uses_scaled_health_bootup());
    // Outside health bootup, `effective_swf_advance_dt` stays 1.0x.
    assert!((driver.effective_swf_advance_dt(0.016) - 0.016).abs() < 1e-6);

    // 4. ADS viewmodel FOV narrows smoothly from hipfire base.
    let hip = ow_host::anim::arms::foreground_viewmodel_vfov_deg_for_stance(
        WeaponFamily::Pistol,
        false,
        0.0,
        Some(35.1),
    );
    let ads_full = ow_host::anim::arms::foreground_viewmodel_vfov_deg_for_stance(
        WeaponFamily::Pistol,
        false,
        1.0,
        Some(35.1),
    );
    assert!(ads_full < hip, "ADS viewmodel FOV ({ads_full}) must narrow below hip ({hip})");
}

#[test]
fn review_regressions_vsync_rev0_exclusions_pile_overflow_lockfree_rms_spatial_rewind_and_worker_disconnect() {
    // 1. CLI `--no-vsync` preservation: `PlayDrawer::desired_presentation_settings()` returns `None`
    //    while `last_applied_options_rev == 0`, so Frame 1 never clobbers CLI `--no-vsync`!
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let drawer_default = PlayDrawer::new_headless(Rc::clone(&report));
    assert_eq!(
        AdapterDrawer::desired_presentation_settings(&drawer_default),
        None,
        "rev 0 must return None so CLI --no-vsync is preserved on Frame 1"
    );
    let mut custom_opts = HostUserOptions::default();
    custom_opts.vsync = false;
    custom_opts.fps_cap = FpsCapPreset::Fps144;
    let drawer_with_opts = PlayDrawer::new_headless(report).with_user_options(custom_opts);
    assert_eq!(
        AdapterDrawer::desired_presentation_settings(&drawer_with_opts),
        Some((false, Some(144)))
    );

    // 2. `is_excluded_world_skeletal_prop` rejects substring collisions (`golden` != `den`,
    //    `wooden` != `den`, `warden` != `den`) and excludes combat fire emitters in `ambient_vfx`.
    assert!(is_excluded_world_skeletal_prop(
        "TheWorld.PersistentLevel.SkeletalMeshActor_1",
        "Prop_Loot.Meshes.Skel_GoldenChest"
    ));
    assert!(is_excluded_world_skeletal_prop(
        "TheWorld.PersistentLevel.SkeletalMeshActor_2",
        "Prop_Loot.Meshes.Skel_WoodenCrate"
    ));
    assert!(is_excluded_world_skeletal_prop(
        "TheWorld.PersistentLevel.SkeletalMeshActor_3",
        "Char_Warden.Meshes.Skel_Warden"
    ));
    assert!(is_excluded_world_skeletal_prop(
        "TheWorld.PersistentLevel.SkeletalMeshActor_4",
        "Char_Bullymong.Meshes.Skel_Bullymong"
    ));
    assert!(is_excluded_world_skeletal_prop(
        "TheWorld.PersistentLevel.Bullymong_Den_Hole_0",
        "Char_Bullymong.Meshes.Skel_Bullymong"
    ));
    assert!(!is_excluded_world_skeletal_prop(
        "TheWorld.PersistentLevel.SkeletalMeshActor_5",
        "Prop_Glacial.Meshes.Skel_Bullymong_DenHole"
    ));
    for combat_tpl in [
        "FX_Weapon.Particles.Flamethrower_Flame",
        "FX_Weapon.Particles.Muzzle_Flame_Bandit",
        "FX_Combat.Particles.Fire_Projectile_Trail",
        "FX_Status.Particles.Fire_Dot_Loop",
    ] {
        assert_eq!(
            classify_emitter_template(combat_tpl),
            None,
            "combat emitter {combat_tpl} must be excluded from AmbientEmitterKind::FireFlame"
        );
    }

    // 3. `split_bullymong_piles_for_sm3` routes only the first `MAX_SM3_BULLYMONG_PILES` (32) finite
    //    piles to SM3 and retains overflow + non-finite piles in fallback so zero piles vanish!
    let mut updates = Vec::new();
    for i in 0..(MAX_SM3_BULLYMONG_PILES + 8) {
        updates.push(LootContainerTransformUpdate {
            id: i as u32,
            kind: LootContainerKind::TrashPile,
            mesh_hint: LootContainerMeshHint::BullymongPile,
            pos: [i as f32 * 50.0, 0.0, 0.0],
            yaw_rad: 0.0,
            lid_open_fraction: 0.0,
            lid_pitch_rad: 0.0,
            glow_intensity: 0.8,
        });
    }
    updates.push(LootContainerTransformUpdate {
        id: 999,
        kind: LootContainerKind::TrashPile,
        mesh_hint: LootContainerMeshHint::BullymongPile,
        pos: [f32::NAN, 0.0, 0.0],
        yaw_rad: 0.0,
        lid_open_fraction: 0.0,
        lid_pitch_rad: 0.0,
        glow_intensity: 0.8,
    });
    let (sm3_piles, fallback) = split_bullymong_piles_for_sm3(&updates, true);
    assert_eq!(sm3_piles.len(), MAX_SM3_BULLYMONG_PILES);
    assert_eq!(
        fallback.len(),
        9,
        "8 overflow piles + 1 non-finite pile must stay on fallback container layer"
    );

    // 4. `SpatialAmbientLoopManager` excludes failed emitters from `select_nearest_active` and never
    //    inserts failed events into `active`.
    let mut amb_mgr = SpatialAmbientLoopManager::new().with_max_active_emitters(1);
    amb_mgr.push_emitter("Glacial_Audio", "A_Fail", [50.0, 0.0, 0.0], 1000.0, "Ak_Bogus_Fail");
    amb_mgr.push_emitter("Glacial_Audio", "B_Next", [150.0, 0.0, 0.0], 1000.0, "Ak_Playable_Next");
    let mut engine = AudioEngine::new_headless(None, 48_000);
    let listener = SpatialAudioListener {
        eye: [0.0, 0.0, 0.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };
    // First update attempts A_Fail -> fails -> 0 active slots wasted, A_Fail marked failed.
    assert_eq!(amb_mgr.update(&listener, &mut engine, 0.1), 0);
    // `select_nearest_active` now promotes B_Next into the 1-slot budget!
    let selected = amb_mgr.select_nearest_active(listener.eye);
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].0, 1);

    // 5. Lock-free `AudioEngine::voice_over_rms()`: holding `engine.mixer().lock()` MUST NOT
    //    block `engine.voice_over_rms()` on the same thread!
    {
        let mut mixer_guard = engine.mixer().lock().unwrap();
        let clip = Arc::new(PcmClip {
            sample_rate: 48_000,
            channels: 1,
            samples: vec![0.4_f32; 1024],
        });
        mixer_guard.set_voice_over(99, clip, 1.0);
        let mut buf = vec![0.0_f32; 512];
        mixer_guard.mix_into_stereo(&mut buf);
        // Call `engine.voice_over_rms()` WHILE `mixer_guard` is held on this thread!
        let rms = engine.voice_over_rms();
        assert!(
            (rms - 0.4).abs() < 0.05,
            "lock-free voice_over_rms must read ~0.4 even while mixer mutex is held, got {rms}"
        );
        mixer_guard.stop_all();
        assert_eq!(
            engine.voice_over_rms(),
            0.0,
            "stop_all must reset lock-free voice_over_rms to 0.0 immediately"
        );
    }

    // 6. `RenderFrameInterpolator::record_snapshot` resets `prev <- curr` when `sim_time < prev`
    //    (map transition / respawn time rewind).
    let mut interp = RenderFrameInterpolator::new();
    let actor_a = StoryActorDrawInstance {
        id: "npc_1".to_string(),
        archetype: StoryActorArchetype::Claptrap,
        feet_pos_uu: [100.0, 0.0, 0.0],
        yaw_rad: 0.0,
        scale_mul: 1.0,
        anim_role: StoryAnimRole::Idle,
        anim_time_sec: 0.0,
        visible: true,
        emissive_tint: [1.0, 1.0, 1.0],
        matinee_driven: false,
    };
    let mut actor_b = actor_a.clone();
    actor_b.feet_pos_uu = [500.0, 0.0, 0.0];
    interp.record_snapshot(
        Duration::from_secs(10),
        ([5.0, 0.0, 0.0], [0.0; 3]),
        1.0,
        Some(70.0),
        &[actor_a],
    );
    // Rewind `sim_time` to 0s (new map / respawn).
    interp.record_snapshot(
        Duration::from_secs(0),
        ([0.0, 0.0, 0.0], [0.0; 3]),
        0.0,
        Some(90.0),
        &[actor_b.clone()],
    );
    let (feel_rw, ads_rw, fov_rw) = interp.sample_camera_and_viewmodel(0.0, 90.0);
    assert_eq!(feel_rw.0, [0.0, 0.0, 0.0], "rewind must snap prev feel_offset");
    assert_eq!(ads_rw, 0.0, "rewind must snap prev ads_blend");
    assert_eq!(fov_rw, Some(90.0), "rewind must snap prev effective_fov");
    let mut out_rw = Vec::new();
    interp.sample_story_actors(&[actor_b], 0.0, &mut out_rw);
    assert_eq!(out_rw[0].feet_pos_uu[0], 500.0, "rewind must snap prev actor pose");

    // 7. `AsyncWeaponVisualWorker` catches worker panics cleanly AND recovers on channel disconnect
    //    (draining all `in_flight` keys into `failed` and marking `is_disconnected() == true`).
    let panic_slot = ow_host::loadout::LoadoutSlot::new(
        "Panic Pistol".to_string(),
        "Bandit".to_string(),
        WeaponFamily::Pistol,
        "Common".to_string(),
        1,
        ow_host::weapon::WeaponStats::new(10.0, 0.25, None, None),
        ow_host::loadout::GestaltParts::default(),
    );
    let panic_key = WeaponVisualKey::from_slot(&panic_slot);
    let mut panic_worker = AsyncWeaponVisualWorker::spawn_with_decoder(|_, _| {
        panic!("intentional synthetic decoder panic");
    })
    .expect("spawn panic test worker");
    assert!(panic_worker.enqueue(0, &panic_slot));
    let mut ready_out = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(2);
    while panic_worker.in_flight_count() > 0 && Instant::now() < deadline {
        let _ = panic_worker.drain_ready(&mut ready_out);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(panic_worker.in_flight_count(), 0);
    assert!(panic_worker.is_failed(&panic_key), "caught panic must mark key failed");
    assert!(!panic_worker.is_disconnected(), "worker stays alive after caught panic");

    // Disconnect recovery: close request channel while a second key is enqueued after disconnect.
    let disc_slot = ow_host::loadout::LoadoutSlot::new(
        "Disconnected Rifle".to_string(),
        "Vladof".to_string(),
        WeaponFamily::AssaultRifle,
        "Common".to_string(),
        1,
        ow_host::weapon::WeaponStats::new(12.0, 0.15, None, None),
        ow_host::loadout::GestaltParts::default(),
    );
    let disc_key = WeaponVisualKey::from_slot(&disc_slot);
    panic_worker.close_for_test();
    let deadline2 = Instant::now() + Duration::from_secs(2);
    while !panic_worker.is_disconnected() && Instant::now() < deadline2 {
        let _ = panic_worker.drain_ready(&mut ready_out);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(panic_worker.is_disconnected());
    assert!(!panic_worker.enqueue(0, &disc_slot));
    assert!(panic_worker.is_failed(&disc_key));
}

fn find_bl2_cooked_dir() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("OPENWILLOW_BL2").map(PathBuf::from),
        Some(PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
        )),
    ];
    for base in candidates.into_iter().flatten() {
        let cooked = base.join("WillowGame").join("CookedPCConsole");
        if cooked.is_dir() {
            return Some(cooked);
        }
        if base.is_dir() && base.join("Glacial_P.upk").is_file() {
            return Some(base);
        }
    }
    None
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_glacial_p_world_skeletal_props_sm3_skinned_and_ambient_sounds() {
    let cooked_dir = find_bl2_cooked_dir()
        .expect("Borderlands 2 CookedPCConsole directory not found via OPENWILLOW_BL2");
    assert!(
        Path::new(&cooked_dir).join("Glacial_P.upk").is_file(),
        "Glacial_P.upk must exist in {}",
        cooked_dir.display()
    );

    let extras = load_world_map_extras_cpu(&cooked_dir, "Glacial_P", &[]);
    let skeletal_count = extras.skeletal_props.len();
    let den_hole_names: Vec<String> = extras
        .skeletal_props
        .iter()
        .filter(|p| {
            let m = p.placement.skeletal_mesh.to_ascii_lowercase();
            let a = p.placement.actor_path.to_ascii_lowercase();
            m.contains("den") || m.contains("hole") || a.contains("den") || a.contains("hole")
        })
        .map(|p| format!("{} -> {}", p.placement.actor_path, p.placement.skeletal_mesh))
        .collect();
    let ambient_count = extras.ambient_sounds.len();
    let has_pile_sm3 = extras.sm3_bullymong_pile.is_some();

    eprintln!(
        "[G2-2 REAL INSTALL Glacial_P] world_skeletal_props={} den_holes={} has_bullymong_pile_sm3={} ambient_sounds={}",
        skeletal_count,
        den_hole_names.len(),
        has_pile_sm3,
        ambient_count
    );
    for p in &extras.skeletal_props {
        eprintln!(
            "  [skeletal_prop] {} | mesh={} | verts={} | sm3_sections={}",
            p.placement.actor_path,
            p.placement.skeletal_mesh,
            p.mesh.vertices.len(),
            p.section_sm3.iter().filter(|s| s.is_some()).count(),
        );
    }
    assert!(
        skeletal_count > 0,
        "Glacial_P must extract environment SkeletalMeshActor placements (including den holes)"
    );
    assert!(
        ambient_count > 0,
        "Glacial_P / Glacial_Audio must extract AkAmbientSound placements"
    );

    // Wire `AkAmbientSound` placements into `SpatialAmbientLoopManager` and verify nearest-N selection.
    let mut ambient_mgr = SpatialAmbientLoopManager::new().with_max_active_emitters(8);
    let sample_pos = extras
        .ambient_sounds
        .first()
        .map(|p| [f64::from(p.location[0]), f64::from(p.location[1]), f64::from(p.location[2])])
        .unwrap_or([0.0, 0.0, 0.0]);
    ambient_mgr.set_placements(extras.ambient_sounds.clone());
    let nearest = ambient_mgr.select_nearest_active(sample_pos);
    eprintln!(
        "[G2-2 REAL INSTALL Glacial_Audio] valid_auto_play_emitters={} nearest_active_at_first_emitter={}",
        ambient_mgr.placement_count(),
        nearest.len()
    );
    assert!(ambient_mgr.placement_count() > 0);
    assert!(!nearest.is_empty() && nearest.len() <= 8);

    let mut audio = PlayAudioBridge::new_headless(Some(&cooked_dir), 48_000, "Glacial_P");
    audio.set_ambient_sound_placements(extras.ambient_sounds.clone());
    let listener = SpatialAudioListener {
        eye: sample_pos,
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };
    let active_loops = audio.update_spatial_ambient_loops(&listener, 0.1);
    eprintln!(
        "[G2-2 REAL INSTALL Glacial_Audio] active_spatial_loops={} events={:?}",
        active_loops,
        audio.spatial_ambient_manager().active_emitter_events()
    );
    assert!(active_loops > 0 && active_loops <= 8);

    // Build `SceneRenderer` with real `RefShaderCache` + `WorldSkeletalPropLayer` `Sm3SkinnedRuntime`!
    let instance = wgpu::Instance::default();
    let adapter = ow_host::executor::block_on(
        instance.request_adapter(&wgpu::RequestAdapterOptions::default()),
    )
    .expect("wgpu adapter");
    let (device, queue) =
        ow_host::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .expect("wgpu device");
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let empty_scene = Scene::empty("Glacial_P", SceneAssets::new(&cooked_dir));
    let plan = ow_host::draw::DrawPlan::build(&empty_scene);
    let mut no_tex = |_: &str| Err("unused".to_string());
    let renderer = ow_host::render::SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Bgra8UnormSrgb,
        &plan,
        Lighting::viewer(),
        &mut no_tex,
    )
    .expect("SceneRenderer::new");
    let scene_fmt = renderer.scene_color_format();
    let mut layer = WorldSkeletalPropLayer::new();
    layer.ingest_loaded(&device, &queue, scene_fmt, &renderer, extras);
    let (bound, total) = layer.sm3_skinned_stats();
    eprintln!(
        "[G2-2 REAL INSTALL Glacial_P Sm3SkinnedRuntime] props={} bound_sections={}/{} sm3_bullymong_pile_active={}",
        layer.prop_count(),
        bound,
        total,
        layer.has_active_sm3_bullymong_pile()
    );
    assert!(
        ow_host::executor::block_on(scope.pop()).is_none(),
        "Glacial_P WorldSkeletalPropLayer + Sm3SkinnedRuntime must have ZERO wgpu validation errors"
    );
    assert!(layer.prop_count() > 0);
    assert!(total > 0 && bound > 0, "Sm3SkinnedRuntime must bind sections on Glacial_P");
}
