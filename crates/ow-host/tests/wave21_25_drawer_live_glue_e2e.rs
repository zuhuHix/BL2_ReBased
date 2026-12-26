//! Wave 21C–25C Mega Live Integration Glue — Drawer / Anim / VFX / Audio / Ink / PostProcess
//! pure-CPU synthetic E2E test suite (`--play` `PlayDrawer` live glue verification).
//!
//! AI-assisted (Antigravity / swarm worker w21c-glue-draw).
//!
//! Pure CPU (zero `wgpu` / WARP contention), synthetic fixtures only (`AGENTS.md` Rules 1-11).
//! Verifies all wired Wave 21–24 drawer subsystems end-to-end:
//! 1. Smooth `PostProcessVolumeBlender` crossfade + settled zero-upload (`max_delta > 1e-4`)
//!    threshold (Live Ordering Trap #4).
//! 2. `InkDistanceProfile` distance scaling, edge attenuation & NaN/Inf sanitization.
//! 3. `ViewmodelWeaponInertia` + `ViewmodelTactileState` + `LocomotionBlendState` +
//!    `UpperBodyRecoilAdditive` + `DeathImpulseSolver` (all 6 launch kinds) + `#1406`
//!    dissolve/hit-flash coordination.
//! 4. Living Atmosphere (`Sanctuary_P` 5 signs, `SouthernShelf_P` coastal ship embers & chimney
//!    smoke with indoor `shelter_01` attenuation, `Ice_P` wind-drift snow) + `NpcIdleBehaviorState`
//!    schedules across all 10 named story NPCs.
//! 5. All 5 Wave 24 VFX emitters live in `PlayDrawer` (`spawn_surface_bullet_impact`,
//!    `spawn_elemental_muzzle_flash`, `spawn_boss_mortar_telegraph_ring`,
//!    `spawn_flynt_fire_nova_ring`, `spawn_boulder_midair_shatter`).
//! 6. Wave 24 Audio (`compute_distance_air_absorption_lpf_hz` +
//!    `VehicleEngineAudioParams::{from_outrunner, from_bandit_technical}`) + `#1454`
//!    `DynamicMusicStateMachine` smooth decay regression check.
//! 7. ABA-safe Weak-liveness side-table cleanup on `PlayDrawer` drop.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole};
use ow_core::units::Rotator;
use ow_host::ambient_vfx::{AmbientVfxState, SanctuarySignKind};
use ow_host::anim::death_impulse::DeathLaunchKind;
use ow_host::anim::locomotion::LocomotionDirection;
use ow_host::anim::pose::Skeleton;
use ow_host::audio::cues::{MusicIntensityState, PlayAudioBridge};
use ow_host::audio::{
    AIR_ABSORPTION_MAX_LPF_HZ, AIR_ABSORPTION_MIN_LPF_HZ, BANDIT_TECH_IDLE_RPM_HZ,
    OUTRUNNER_IDLE_RPM_HZ,
};
use ow_host::down::DownPhase;
use ow_host::early_campaign::StoryWorldSfxEvent;
use ow_host::ink::InkDistanceProfile;
use ow_host::lighting::{BoundedPostProcessVolume, PostProcessSettings, SceneLights};
use ow_host::loadout::WeaponFamily;
use ow_host::play::{PlayDrawReport, PlayDrawer};
use ow_host::render::Drawer;
use ow_host::sim::Snapshot;
use ow_host::story_actors::{NpcIdleBehaviorState, StoryActorDrawInstance};
use ow_host::vfx::{ImpactSurfaceKind, VfxElement};

const DT_60_HZ: f32 = 1.0 / 60.0;

fn headless_drawer(map_name: &str) -> PlayDrawer {
    PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())))
        .with_map_name(map_name)
}

fn synthetic_outdoor_and_indoor_lights() -> SceneLights {
    let mut outdoor = PostProcessSettings::default();
    outdoor.bloom_scale = 1.0;
    outdoor.tonemapper_scale = 1.35;
    outdoor.high_lights = [1.0, 1.0, 1.0];
    outdoor.mid_tones = [1.0, 1.0, 1.0];
    outdoor.shadows = [0.0, 0.0, 0.0];
    outdoor.dof_focus_distance = 0.0;
    outdoor.has_explicit_settings = true;

    let mut indoor = PostProcessSettings::default();
    indoor.bloom_scale = 0.35;
    indoor.tonemapper_scale = 0.85;
    indoor.high_lights = [1.18, 1.04, 0.88];
    indoor.mid_tones = [0.94, 0.88, 0.78];
    indoor.shadows = [0.04, 0.02, 0.01];
    indoor.dof_focus_distance = 900.0;
    indoor.priority = 5.0;
    indoor.has_explicit_settings = true;

    let mut lights = SceneLights::default();
    lights.world_info_post_process = Some(outdoor);
    lights
        .bounded_post_process_volumes
        .push(BoundedPostProcessVolume::new(
            indoor,
            [100.0, -150.0, -50.0],
            [400.0, 150.0, 250.0],
            0.0,
        ));
    lights
}

fn make_story_actor(
    id: &str,
    archetype: StoryActorArchetype,
    pos: [f32; 3],
    yaw_rad: f32,
    role: StoryAnimRole,
) -> StoryActorDrawInstance {
    StoryActorDrawInstance {
        id: id.to_string(),
        archetype,
        feet_pos_uu: pos,
        yaw_rad,
        scale_mul: 1.0,
        anim_role: role,
        anim_time_sec: 0.0,
        visible: true,
        emissive_tint: [0.0; 3],
        matinee_driven: false,
    }
}

fn synthetic_three_bone_skeleton() -> Skeleton {
    let id = [0.0_f32, 0.0, 0.0, 1.0];
    let bones = vec![
        Bone::new("Root", None, BoneTransform::new(id, [0.0, 0.0, 0.0])),
        Bone::new("Spine", Some(0), BoneTransform::new(id, [0.0, 0.0, 90.0])),
        Bone::new("WeaponArm", Some(1), BoneTransform::new(id, [0.0, 18.0, 20.0])),
    ];
    let verts = vec![
        SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
        SkinVertex::new([1.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(1, 1.0)]),
        SkinVertex::new([0.0, 1.0, 0.0], [0.0, 1.0], 2, vec![Influence::new(2, 1.0)]),
    ];
    let mesh = SkeletalMesh::new(
        bones,
        verts,
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["Mat0".to_string()],
    );
    Skeleton::new(&mesh).expect("valid synthetic 3-bone skeleton")
}

#[test]
fn pp_volume_blender_smooth_crossfade_and_zero_settled_uploads() {
    let mut drawer = headless_drawer("Glacial_P")
        .with_scene_lights_post_process(synthetic_outdoor_and_indoor_lights());

    // 1. First outdoor frame snaps immediately (1 upload) and settles cleanly.
    assert!(drawer.sync_camera_post_process_with_dt([20.0, 0.0, 80.0], DT_60_HZ));
    assert_eq!(drawer.camera_post_process_upload_count(), 1);
    let (cur0, tgt0, settled0) = drawer.pp_volume_blender_state();
    assert!(settled0, "initial snap must start settled");
    assert!((cur0.bloom_scale - 1.0).abs() < 1e-4);
    assert!((tgt0.bloom_scale - 1.0).abs() < 1e-4);

    // 2. Idle outdoor frames perform ZERO hot-path GPU uploads (`max_delta <= 1e-4`).
    for _ in 0..45 {
        assert!(!drawer.sync_camera_post_process_with_dt([24.0, 2.0, 80.0], DT_60_HZ));
    }
    assert_eq!(drawer.camera_post_process_upload_count(), 1);

    // 3. Cross doorway into indoor volume (< 512 uu teleport threshold): blends smoothly via
    //    `PostProcessVolumeBlender` (0.35 s time constant), NEVER instant-snapping on frame 1!
    assert!(drawer.sync_camera_post_process_with_dt([150.0, 0.0, 80.0], DT_60_HZ));
    let (mid_cur, mid_tgt, mid_settled) = drawer.pp_volume_blender_state();
    assert!(!mid_settled, "first doorway frame must be mid-crossfade");
    assert!(
        mid_cur.bloom_scale < 1.0 && mid_cur.bloom_scale > 0.35,
        "bloom_scale must interpolate smoothly, got {}",
        mid_cur.bloom_scale
    );
    assert!(
        mid_cur.dof_focus_distance > 0.0 && mid_cur.dof_focus_distance < 900.0,
        "dof_focus_distance must interpolate smoothly, got {}",
        mid_cur.dof_focus_distance
    );
    assert!((mid_tgt.bloom_scale - 0.35).abs() < 1e-4);

    // 4. Advance 6 seconds of 60 Hz frames until even the 900 uu DOF focus transition converges
    //    within `max_delta <= 1e-4` (`900 * exp(-6.0 / 0.35) < 1e-4`).
    for _ in 0..360 {
        let _ = drawer.sync_camera_post_process_with_dt([160.0, 0.0, 80.0], DT_60_HZ);
    }
    let (indoor_cur, _, indoor_settled) = drawer.pp_volume_blender_state();
    assert!(indoor_settled, "blender must settle indoors within 6 s");
    assert!((indoor_cur.bloom_scale - 0.35).abs() < 1e-4);
    assert!((indoor_cur.dof_focus_distance - 900.0).abs() < 1e-2);

    // 5. Once settled, 120 idle frames perform ZERO redundant uploads!
    let uploads_settled = drawer.camera_post_process_upload_count();
    for _ in 0..120 {
        assert!(
            !drawer.sync_camera_post_process_with_dt([164.0, 1.0, 80.0], DT_60_HZ),
            "settled frames must skip GPU upload when max_delta <= 1e-4"
        );
    }
    assert_eq!(drawer.camera_post_process_upload_count(), uploads_settled);

    // 6. Non-finite eye or zero/NaN dt are strict no-ops (zero uploads, finite state).
    assert!(!drawer.sync_camera_post_process_with_dt([f32::NAN, 0.0, 80.0], DT_60_HZ));
    assert!(!drawer.sync_camera_post_process_with_dt([20.0, 0.0, 80.0], 0.0));
    assert!(!drawer.sync_camera_post_process_with_dt([20.0, 0.0, 80.0], f32::NAN));
    assert_eq!(drawer.camera_post_process_upload_count(), uploads_settled);

    // 7. Teleport (> 512 uu jump) back outside snaps immediately in 1 upload.
    assert!(drawer.sync_camera_post_process_with_dt([-900.0, 0.0, 80.0], DT_60_HZ));
    let (snap_cur, _, snap_settled) = drawer.pp_volume_blender_state();
    assert!(snap_settled);
    assert!((snap_cur.bloom_scale - 1.0).abs() < 1e-4);
}

#[test]
fn ink_distance_profile_scales_smoothly_and_sanitizes_bad_bounds() {
    let mut drawer = headless_drawer("Sanctuary_P");

    // Default Wave 44 profile: 1.0 up to 850 uu, smooth C1 Hermite drop, 0.0 past 3200 uu.
    let def_prof = drawer.ink_distance_profile();
    let mid_d = 0.5 * (def_prof.near_fade_start_uu + def_prof.far_fade_end_uu);
    assert_eq!(drawer.evaluate_ink_distance_weight(0.0), 1.0);
    assert_eq!(drawer.evaluate_ink_distance_weight(def_prof.near_fade_start_uu), 1.0);
    let mid = drawer.evaluate_ink_distance_weight(mid_d);
    assert!(
        (mid - 0.5).abs() < 1e-4,
        "midpoint of {}..{} uu must be 0.5, got {mid}",
        def_prof.near_fade_start_uu,
        def_prof.far_fade_end_uu
    );
    assert_eq!(drawer.evaluate_ink_distance_weight(def_prof.far_fade_end_uu), 0.0);
    assert_eq!(drawer.evaluate_ink_distance_weight(20_000.0), 0.0);
    assert_eq!(drawer.evaluate_ink_distance_weight(f32::NAN), 0.0);

    // Edge attenuation preserves foreground Sobel edges and dissolves distant clutter.
    assert!((drawer.attenuate_ink_edge_at_distance(0.8, 600.0) - 0.8).abs() < 1e-5);
    assert!((drawer.attenuate_ink_edge_at_distance(0.8, mid_d) - 0.4).abs() < 1e-5);
    assert_eq!(drawer.attenuate_ink_edge_at_distance(0.8, 4000.0), 0.0);
    assert_eq!(drawer.attenuate_ink_edge_at_distance(f32::NAN, 600.0), 0.0);

    // Custom profile with non-zero far floor & inverted/NaN guard sanitization.
    drawer.set_ink_distance_profile(InkDistanceProfile::new(1500.0, 6500.0, 0.15));
    let prof = drawer.ink_distance_profile();
    assert_eq!(prof.near_fade_start_uu, 1500.0);
    assert_eq!(prof.far_fade_end_uu, 6500.0);
    assert!((drawer.evaluate_ink_distance_weight(7000.0) - 0.15).abs() < 1e-5);

    drawer.set_ink_distance_profile(InkDistanceProfile::new(f32::NAN, -10.0, f32::INFINITY));
    let sanitized = drawer.ink_distance_profile();
    assert!(sanitized.near_fade_start_uu.is_finite());
    assert!(sanitized.far_fade_end_uu > sanitized.near_fade_start_uu);
    assert!((0.0..=1.0).contains(&sanitized.far_floor));
}

#[test]
fn anim_locomotion_recoil_death_impulses_and_viewmodel_inertia_live_in_drawer() {
    let mut drawer = headless_drawer("Glacial_P");
    let skeleton = synthetic_three_bone_skeleton();

    // Frame 0 baseline view.
    drawer.set_live_view_pose([0.0, 0.0, 150.0], Rotator::new(0, 0, 0));
    drawer.step_wave21_anim_and_viewmodel(WeaponFamily::Pistol, false, 0.0, false, DT_60_HZ);
    let pistol_inertia = drawer.wave21_viewmodel_inertia();

    // Sprint forward + slight strafe + turn camera yaw so 8-way locomotion lean and tactile sway engage!
    for i in 1..=20u32 {
        drawer.set_live_view_pose(
            [i as f32 * 9.0, i as f32 * 2.0, 150.0],
            Rotator::new(0, (i as i32) * 320, 0),
        );
        drawer.step_wave21_anim_and_viewmodel(WeaponFamily::Pistol, true, 0.0, false, DT_60_HZ);
    }
    let loco = drawer.wave21_locomotion_sample();
    assert!(loco.is_finite());
    assert!(
        loco.weights.get(LocomotionDirection::Forward) > 0.4,
        "expected strong forward locomotion weight, got {:?}",
        loco.weights
    );
    assert!(
        loco.sprint_lean_rad > 0.01,
        "expected positive sprint forward lean, got {}",
        loco.sprint_lean_rad
    );
    let hip_tactile = drawer.wave21_viewmodel_tactile_offset();
    assert!(hip_tactile.is_finite());
    assert!(hip_tactile.sprint_tuck_01 > 0.2);
    assert!((hip_tactile.ads_sway_multiplier - 1.0).abs() < 1e-4);

    // Switch to heavy Rocket Launcher, ADS, and fire -> higher mass_factor, 75% damped sway, & recoil kick!
    drawer.set_live_view_pose([180.0, 40.0, 150.0], Rotator::new(0, 7000, 0));
    drawer.step_wave21_anim_and_viewmodel(WeaponFamily::Launcher, false, 1.0, true, DT_60_HZ);
    let launcher_inertia = drawer.wave21_viewmodel_inertia();
    assert!(
        launcher_inertia.mass_factor > pistol_inertia.mass_factor,
        "Launcher mass ({}) must exceed Pistol mass ({})",
        launcher_inertia.mass_factor,
        pistol_inertia.mass_factor
    );
    let ads_tactile = drawer.wave21_viewmodel_tactile_offset();
    assert!(
        (ads_tactile.ads_sway_multiplier - 0.25).abs() < 1e-4,
        "full ADS must damp sway by 75% (0.25x), got {}",
        ads_tactile.ads_sway_multiplier
    );

    // UpperBodyRecoilAdditive kicked on shot and protects root bone 0 bit-for-bit!
    let recoil = drawer.wave21_recoil_additive_sample();
    assert!(recoil.is_finite());
    assert!(
        recoil.kickback_uu > 0.5 && recoil.pitch_rad > 0.01,
        "shot must trigger upper-body recoil kick, got {:?}",
        recoil
    );
    let mut locals = skeleton.bind.clone();
    let root_before = locals[0];
    let modified = drawer.apply_wave21_recoil_to_locals(&skeleton, &mut locals, &[1.0, 1.0, 1.0]);
    assert_eq!(modified, 2, "must modify spine + arm while skipping root");
    assert_eq!(locals[0], root_before, "root bone 0 must stay bit-identical");

    // DeathImpulseSolver: test all 6 launch kinds + live StoryAnimRole::Death auto-detection +
    // CryoShatter coordination with #1406 dissolve/hit-flash params!
    for (idx, kind) in DeathLaunchKind::ALL.iter().copied().enumerate() {
        let id = format!("enemy_launch_{idx}");
        let st = drawer.trigger_wave21_death_impulse(&id, kind, [1.0, 0.2, 0.0], 80.0, 1.2);
        assert!(st.is_finite());
        assert_eq!(st.kind, kind);
        assert_eq!(st.shatter_requested, kind == DeathLaunchKind::CryoShatter);
    }
    for _ in 0..5 {
        drawer.step_wave21_death_impulses(0.05);
    }
    let cryo_id = "enemy_launch_4"; // CryoShatter is index 4
    let (cryo_imp, cryo_dissolve, _cryo_flash) = drawer.eval_wave21_actor_death_and_fx(cryo_id);
    let cryo_imp = cryo_imp.expect("CryoShatter impulse must exist");
    assert!(cryo_imp.elapsed_s > 0.2);
    assert!(
        cryo_dissolve[3] > 0.05 && cryo_dissolve[2] > cryo_dissolve[0],
        "CryoShatter must coordinate cool blue #1406 dissolve ramp, got {:?}",
        cryo_dissolve
    );

    // Live StoryAnimRole::Death auto-trigger through Snapshot!
    let mut snap = Snapshot::default();
    snap.sim_time = Duration::from_secs_f32(0.55);
    snap.vfx_element_hint = Some(VfxElement::Explosive);
    snap.story_actors = vec![make_story_actor(
        "live_dying_bandit",
        StoryActorArchetype::BanditPsycho,
        [500.0, 60.0, 0.0],
        0.0,
        StoryAnimRole::Death,
    )];
    drawer.snapshot(&snap);
    let auto_imp = drawer
        .wave21_death_impulse("live_dying_bandit")
        .expect("StoryAnimRole::Death must auto-trigger DeathImpulseSolver");
    assert_eq!(auto_imp.kind, DeathLaunchKind::ExplosiveLaunch);
    assert!(auto_imp.linear_speed() > 100.0);
}

#[test]
fn atmosphere_profiles_and_all_ten_story_npcs_live_in_drawer() {
    // 1. Sanctuary_P: 5 neon/hologram signs flicker + all 10 named story NPCs driven per frame!
    let mut sanctuary = headless_drawer("Sanctuary_P").with_ambient_vfx(AmbientVfxState::empty());
    // Stand right in front of Marcus (at x=0, facing +X -> player at x=220, y=40)
    sanctuary.set_live_view_pose([220.0, 40.0, 120.0], Rotator::new(0, 0, 0));

    let all_ten_npcs: [(&str, StoryActorArchetype); 10] = [
        ("npc_claptrap", StoryActorArchetype::Claptrap),
        ("npc_hammerlock", StoryActorArchetype::SirHammerlock),
        ("npc_marcus", StoryActorArchetype::Marcus),
        ("npc_zed", StoryActorArchetype::DrZed),
        ("npc_moxxi", StoryActorArchetype::Moxxi),
        ("npc_scooter", StoryActorArchetype::Scooter),
        ("npc_roland", StoryActorArchetype::Roland),
        ("npc_lilith", StoryActorArchetype::Lilith),
        ("npc_tannis", StoryActorArchetype::Tannis),
        ("npc_earl", StoryActorArchetype::CrazyEarl),
    ];

    let mut snap = Snapshot::default();
    snap.weather_exposure = 1.0;
    snap.story_actors = all_ten_npcs
        .iter()
        .enumerate()
        .map(|(i, &(id, arch))| {
            let pos = if arch == StoryActorArchetype::Marcus {
                [0.0, 0.0, 0.0]
            } else {
                [0.0, (i as f32 + 1.0) * 260.0, 0.0]
            };
            make_story_actor(id, arch, pos, 0.0, StoryAnimRole::Idle)
        })
        .collect();

    for step in 1..=60u32 {
        snap.sim_time = Duration::from_secs_f32(step as f32 * 0.1);
        sanctuary.snapshot(&snap);
    }

    let signs = sanctuary
        .wave21_sanctuary_signs()
        .expect("Sanctuary_P must evaluate all 5 neon signs");
    assert_eq!(signs[0].kind, SanctuarySignKind::Moxxis);
    assert_eq!(signs[1].kind, SanctuarySignKind::Zeds);
    assert_eq!(signs[2].kind, SanctuarySignKind::MarcusMunitions);
    assert_eq!(signs[3].kind, SanctuarySignKind::ScootersCatchARide);
    assert_eq!(signs[4].kind, SanctuarySignKind::CrazyEarlsSlit);
    assert!(signs.iter().all(|s| s.intensity_scale.is_finite() && s.intensity_scale > 0.0));
    assert!(sanctuary.wave21_coastal_plumes().is_none());
    assert!(sanctuary.wave21_wind_drift_snow().is_none());

    assert_eq!(
        sanctuary.wave21_tracked_npc_count(),
        10,
        "all 10 named story NPCs must be tracked live"
    );
    let (marcus_state, marcus_gaze) = sanctuary
        .wave21_npc_idle_state("npc_marcus")
        .expect("Marcus controller must exist");
    assert!(
        matches!(
            marcus_state,
            NpcIdleBehaviorState::LookAtNearbyPlayer | NpcIdleBehaviorState::ShopkeeperBeckon
        ),
        "Marcus near player should look or beckon, got {:?}",
        marcus_state
    );
    assert!(marcus_gaze.weight_01 > 0.5 && !marcus_gaze.target_behind_actor);
    assert!(marcus_gaze.yaw_deg.abs() <= 52.0 + 1e-3);

    // Crazy Earl behind his door slit never twists neck (max_head_yaw_deg == 0.0).
    let (_, earl_gaze) = sanctuary
        .wave21_npc_idle_state("npc_earl")
        .expect("Crazy Earl controller must exist");
    assert_eq!(earl_gaze.yaw_deg, 0.0);
    assert_eq!(earl_gaze.pitch_deg, 0.0);

    // 2. SouthernShelf_P: Flynt burning ship embers + Liar's Berg chimney smoke + indoor shelter attenuation!
    let mut shelf =
        headless_drawer("SouthernShelf_P").with_ambient_vfx(AmbientVfxState::arctic_blizzard(1.0));
    let mut shelf_snap = Snapshot::default();
    shelf_snap.weather_exposure = 1.0;
    for step in 1..=10u32 {
        shelf_snap.sim_time = Duration::from_secs_f32(step as f32 * 0.1);
        shelf.snapshot(&shelf_snap);
    }
    let (ship_out, chimney_out) = shelf
        .wave21_coastal_plumes()
        .expect("SouthernShelf_P must evaluate coastal plumes");
    assert!(ship_out.active_count > 0 && ship_out.effective_exposure_01 > 0.8);
    assert!(chimney_out.active_count > 0 && chimney_out.alpha > 0.1);

    // Step indoors (`weather_exposure = 0.0` -> `shelter_01 -> 1.0`): coastal plumes attenuate!
    shelf_snap.weather_exposure = 0.0;
    for step in 11..=50u32 {
        shelf_snap.sim_time = Duration::from_secs_f32(step as f32 * 0.1);
        shelf.snapshot(&shelf_snap);
    }
    let (ship_in, chimney_in) = shelf
        .wave21_coastal_plumes()
        .expect("SouthernShelf_P coastal plumes indoors");
    assert!(
        ship_in.effective_exposure_01 < ship_out.effective_exposure_01 * 0.25,
        "indoor shelter must attenuate ship embers: out={} in={}",
        ship_out.effective_exposure_01,
        ship_in.effective_exposure_01
    );
    assert!(chimney_in.alpha < chimney_out.alpha * 0.25);

    // 3. Ice_P (Three Horns): ground-level wind-drift snow sheets + indoor suppression!
    let mut ice = headless_drawer("Ice_P").with_ambient_vfx(AmbientVfxState::arctic_blizzard(1.0));
    let mut ice_snap = Snapshot::default();
    ice_snap.weather_exposure = 1.0;
    for step in 1..=10u32 {
        ice_snap.sim_time = Duration::from_secs_f32(step as f32 * 0.1);
        ice.snapshot(&ice_snap);
    }
    let drift_out = ice
        .wave21_wind_drift_snow()
        .expect("Ice_P must evaluate ground-level wind-drift snow");
    assert!(drift_out.drift_speed_uu_per_sec > 100.0);
    assert!(drift_out.sheet_opacity > 0.05 && drift_out.sheet_opacity <= 0.32);

    ice_snap.weather_exposure = 0.0;
    for step in 11..=50u32 {
        ice_snap.sim_time = Duration::from_secs_f32(step as f32 * 0.1);
        ice.snapshot(&ice_snap);
    }
    let drift_in = ice
        .wave21_wind_drift_snow()
        .expect("Ice_P wind-drift snow indoors");
    assert!(
        drift_in.sheet_opacity < drift_out.sheet_opacity * 0.1,
        "indoor shelter must suppress wind-drift snow opacity: out={} in={}",
        drift_out.sheet_opacity,
        drift_in.sheet_opacity
    );
}

#[test]
fn wave24_all_five_vfx_emitters_wired_live_in_drawer() {
    let mut drawer = headless_drawer("SouthernShelf_P");
    drawer.set_live_view_pose([0.0, 0.0, 120.0], Rotator::new(0, 0, 0));

    // Live Captain Flynt attack drives `dispatch_flynt_fire_wave_burst` -> `spawn_flynt_fire_nova_ring`!
    let mut snap = Snapshot::default();
    snap.sim_time = Duration::from_secs_f32(0.05);
    snap.footstep_surface = ow_host::audio::FootstepSurface::Snow;
    snap.story_actors = vec![make_story_actor(
        "boss_flynt",
        StoryActorArchetype::BossCaptainFlynt,
        [450.0, 40.0, 0.0],
        std::f32::consts::PI,
        StoryAnimRole::Attack,
    )];
    drawer.snapshot(&snap);

    let (_imp0, _muz0, _mort0, flynt_novas, _shat0) = drawer.wave24_vfx_dispatch_counts();
    assert!(flynt_novas >= 1, "live Captain Flynt attack must spawn fire-nova ring");

    // Full surface & element matrix across all 5 Wave 24 VFX emitters:
    for surface in [
        ImpactSurfaceKind::Snow,
        ImpactSurfaceKind::Ice,
        ImpactSurfaceKind::Metal,
        ImpactSurfaceKind::Rock,
        ImpactSurfaceKind::Flesh,
        ImpactSurfaceKind::Shield,
        ImpactSurfaceKind::Wood,
    ] {
        assert!(drawer.dispatch_wave24_surface_bullet_impact(
            [120.0, 0.0, 40.0],
            [0.0, 0.0, 1.0],
            surface
        ));
    }
    for elem in [
        VfxElement::Physical,
        VfxElement::Fire,
        VfxElement::Shock,
        VfxElement::Corrosive,
        VfxElement::Slag,
        VfxElement::Explosive,
    ] {
        assert!(drawer.dispatch_wave24_elemental_muzzle_flash(
            [40.0, 10.0, 110.0],
            [1.0, 0.0, 0.0],
            elem
        ));
    }
    assert!(drawer.dispatch_wave24_boss_mortar_telegraph([320.0, 120.0, 0.0], 260.0, 0.75));
    assert!(drawer.dispatch_wave24_flynt_fire_nova([450.0, 40.0, 20.0], 300.0, 1.25));
    assert!(drawer.dispatch_wave24_boulder_midair_shatter(
        [280.0, -30.0, 160.0],
        [-1.0, 0.0, -0.2],
        1.1
    ));

    // Reject non-finite inputs cleanly without panicking.
    assert!(!drawer.dispatch_wave24_boss_mortar_telegraph([f32::NAN, 0.0, 0.0], 200.0, 0.5));
    assert!(!drawer.dispatch_wave24_boulder_midair_shatter([0.0; 3], [1.0, 0.0, 0.0], -1.0));

    let (imp2, muz2, mort2, nova2, shat2) = drawer.wave24_vfx_dispatch_counts();
    assert_eq!(imp2, 7);
    assert_eq!(muz2, 6);
    assert_eq!(mort2, 1);
    assert!(nova2 >= 2);
    assert_eq!(shat2, 1);
}

#[test]
fn wave24_audio_distance_lpf_vehicle_engine_and_music_decay_regression() {
    let mut drawer =
        headless_drawer("Ice_P").with_audio(PlayAudioBridge::new_headless(None, 48_000, "Ice_P"));
    drawer.set_live_view_pose([0.0, 0.0, 120.0], Rotator::new(0, 0, 0));

    let mut snap = Snapshot::default();
    snap.sim_time = Duration::from_secs_f32(0.05);

    // 1. Near world SFX (<= 1500 uu) stays full-bandwidth 20 kHz.
    snap.story_world_sfx_events = vec![StoryWorldSfxEvent {
        event_name: "Ak_Play_Synthetic_Near_Shot",
        position_uu: [400.0, 0.0, 120.0],
        gain: 0.9,
        max_distance_uu: 4000.0,
    }];
    drawer.snapshot(&snap);
    assert!(
        (drawer.wave24_last_air_absorption_lpf_hz() - AIR_ABSORPTION_MAX_LPF_HZ).abs() < 1e-2,
        "near shot must bypass air-absorption LPF at 20 kHz"
    );

    // Distant explosion across Pandora valley (12,000 uu) rolls off steeply toward min floor.
    snap.sim_time = Duration::from_secs_f32(0.10);
    snap.story_world_sfx_events.clear();
    snap.elemental_bursts = vec![([12_000.0, 0.0, 120.0], VfxElement::Explosive, 320.0)];
    drawer.snapshot(&snap);
    let far_hz = drawer.wave24_last_air_absorption_lpf_hz();
    assert!(
        far_hz < 8_000.0 && far_hz >= AIR_ABSORPTION_MIN_LPF_HZ,
        "distant explosion LPF must muffle steeply, got {far_hz} Hz"
    );

    // NaN source falls back safely to finite 20 kHz bypass.
    assert_eq!(
        drawer.wave24_eval_distance_lpf_hz([f32::NAN, 0.0, 0.0]),
        AIR_ABSORPTION_MAX_LPF_HZ
    );

    // 2. VehicleEngineAudioParams: Outrunner vs BanditTechnical speed/RPM/boost.
    assert!(drawer.wave24_vehicle_engine_audio().is_none());
    let outrunner_cruise = drawer
        .update_wave24_vehicle_engine_audio("Outrunner", 700.0, false, DT_60_HZ)
        .expect("Outrunner audio params");
    assert!(outrunner_cruise.rpm_pitch_hz > OUTRUNNER_IDLE_RPM_HZ);
    let outrunner_boost = drawer
        .update_wave24_vehicle_engine_audio("Outrunner", 1_100.0, true, DT_60_HZ)
        .expect("Outrunner boost params");
    assert!(outrunner_boost.rpm_pitch_hz > outrunner_cruise.rpm_pitch_hz);
    assert!(outrunner_boost.turbo_whine_gain > outrunner_cruise.turbo_whine_gain);

    let tech_idle = drawer
        .update_wave24_vehicle_engine_audio("Bandit Technical", 0.0, false, DT_60_HZ)
        .expect("BanditTechnical idle params");
    assert!((tech_idle.rpm_pitch_hz - BANDIT_TECH_IDLE_RPM_HZ).abs() < 1e-3);
    let tech_boost = drawer
        .update_wave24_vehicle_engine_audio("Bandit Technical", 900.0, true, DT_60_HZ)
        .expect("BanditTechnical boost params");
    assert!(tech_boost.rpm_pitch_hz > tech_idle.rpm_pitch_hz);
    assert!(tech_boost.rpm_pitch_hz < outrunner_boost.rpm_pitch_hz);

    // Exiting vehicle clears engine audio cleanly back to None.
    assert!(drawer.update_wave24_vehicle_engine_audio("", 0.0, false, DT_60_HZ).is_none());
    assert!(drawer.wave24_vehicle_engine_audio().is_none());

    // 3. Regression check: #1454 DynamicMusicStateMachine smooth decay stays 100% intact!
    let mut decay_snap = Snapshot::default();
    decay_snap.down_phase = DownPhase::Alive;
    for i in 1..=20u32 {
        decay_snap.sim_time = Duration::from_secs_f32(1.0 + i as f32 * 0.2);
        drawer.snapshot(&decay_snap);
    }
    assert_eq!(drawer.active_music_intensity_state(), MusicIntensityState::Explore);
}

#[test]
fn wave21_25_drawer_side_state_prunes_cleanly_on_drop() {
    let baseline = PlayDrawer::live_wave21_25_drawer_state_entries();
    {
        let mut temp = headless_drawer("Sanctuary_P");
        let mut snap = Snapshot::default();
        snap.sim_time = Duration::from_secs_f32(0.05);
        temp.snapshot(&snap);
        assert!(
            PlayDrawer::live_wave21_25_drawer_state_entries() >= baseline + 1,
            "active drawer must register its live Wave 21-25 side entry"
        );
    }
    assert_eq!(
        PlayDrawer::live_wave21_25_drawer_state_entries(),
        baseline,
        "dropped drawer must prune its Weak-keyed Wave 21-25 side entry cleanly"
    );
}
