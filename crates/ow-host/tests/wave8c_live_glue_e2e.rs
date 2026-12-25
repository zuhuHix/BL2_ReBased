//! Wave 8C — End-to-End Integration & Headless GPU Verification for Live Wire-Up:
//! 1. Real-time skinned directional sun shadow casting (Pass 0 `ScenePassHooks::shadow_casters`)
//!    and receiving (`StoryActorLayer::prepare_with_dt_ground_z_and_shadow` + `PlayDrawer` `draw_world`)
//!    with zero wgpu validation errors;
//! 2. Live enemy elemental status coatings (`Slag`, `Burn`, `Shock`, `Corrosive`) and cyan Fresnel
//!    shield-hit pulses flowing from `PlayWorld::step` -> `ActionBridge` -> `PlayDrawer` ->
//!    `StoryActorLayer::set_actor_status_visual` (plus clean decay and clear on death/despawn);
//! 3. Live `PlayWorld::step` Hold-`[E]` Direct-Equip (transferring `ItemMark::Favorite` onto the
//!    displaced backpack weapon!), quick-tap `[E]` stow with zero double-pickup, and clean reset
//!    on modal open / focus loss;
//! 4. Live door / elevator / locked-rattle `DoorEdgeAudioEvent` draining into `PlayAudioCue` with
//!    zero duplicate emission against legacy `DoorAudioCue` and zero mid-travel spam;
//! 5. Live per-actor floor/terrain surface classification (`PlayWorld::classify_surface_at` ->
//!    `PlayDrawer::sync_npc_footsteps_with_actor_surfaces`) routing Snow vs Metal spatialized
//!    NPC/enemy footsteps simultaneously.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). All fixtures are 100% synthetic (`AGENTS.md` Rule 9).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ow_assets::scene::ExportKey;
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole};
use ow_assets::texture::TextureAsset;
use ow_core::DetMap;
use ow_core::units::Rotator;
use ow_host::ai::{
    ActiveElementalDot, ElementalDotKind, ScriptedEnemySpawn, WorldEncounterDirector,
    WorldEnemyKind,
};
use ow_host::audio::FootstepSurface;
use ow_host::audio::cues::{PlayAudioBridge, PlayAudioCue};
use ow_host::camera::FlyCamera;
use ow_host::doors::{
    Door, DoorAudioCue, DoorLockState, DoorsState, FLYNT_ELEVATOR_DURATION_SEC,
    FLYNT_ELEVATOR_TRAVEL_UU,
};
use ow_host::draw::DrawPlan;
use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::inventory::{GearItem, GearSlotKind, GearStatRow, ItemMark};
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::loot::LootPickupKind;
use ow_host::movement::{Brush, CollisionWorld, MovementParams, Mover, Shape};
use ow_host::play::{
    ActionBridge, InputCollector, PlayDrawReport, PlayDrawer, PlayStats, PlayWorld,
};
use ow_host::postprocess::InventoryBackdropParams;
use ow_host::projectiles::TargetSurface;
use ow_host::render::{Drawer, FogParams, Lighting, ScenePassHooks, SceneRenderer};
use ow_host::scene::{Scene, SceneAssets};
use ow_host::sim::{HostCommand, PlayActions, Simulation};
use ow_host::story_actors::{
    StatusEffectKind, StoryActorDrawInstance, StoryActorLayer,
};
use ow_host::weapon::WeaponStats;
use ow_host::weapon_firing_data::{DamageElement, StatusEffectSpec};
use winit::keyboard::KeyCode;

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

fn synth_weapon_slot(name: &str, family: WeaponFamily, damage: f64) -> LoadoutSlot {
    let mut stats = WeaponStats::new(damage, 0.2, Some(1.0), Some(8000.0));
    stats.spread_degrees = 1.5;
    stats.clip_size = Some(12);
    stats.shot_cost = 1;
    stats.reload_time = Some(1.6);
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

fn synth_gear_item(id: u64, title: &str, slot: GearSlotKind, capacity: f32) -> GearItem {
    GearItem::new(
        id,
        slot,
        title,
        "SynthCorp",
        "Rare",
        8,
        240,
        vec![GearStatRow::new(
            "capacity",
            "Capacity",
            capacity,
            format!("{}", capacity.round() as i32),
            0,
            Some(true),
        )],
        None,
    )
}

fn synthetic_actor_panel_mesh(half_w: f32, z_lo: f32, z_hi: f32) -> SkeletalMesh {
    let bones = vec![Bone::new("Root", None, BoneTransform::IDENTITY)];
    let inf = vec![Influence::new(0, 1.0)];
    let vertices = vec![
        SkinVertex::new([0.0, -half_w, z_lo], [0.0, 1.0], 0, inf.clone()),
        SkinVertex::new([0.0, half_w, z_lo], [1.0, 1.0], 1, inf.clone()),
        SkinVertex::new([0.0, half_w, z_hi], [1.0, 0.0], 2, inf.clone()),
        SkinVertex::new([0.0, -half_w, z_hi], [0.0, 0.0], 3, inf),
    ];
    SkeletalMesh::new(
        bones,
        vertices,
        vec![0, 1, 2, 0, 2, 3],
        vec![SkinSection::new(0, 0, 2)],
        vec!["Mat_Wave8C_Actor".into()],
    )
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
        label: Some("wave8c_live_glue_e2e"),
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

// =================================================================================================
// 1. Real-Time Skinned Shadow Casting (Pass 0) & Receiving (prepare_with_dt_ground_z_and_shadow + draw_world)
// =================================================================================================

#[test]
fn skinned_actor_casts_in_pass0_and_receives_shadow_via_draw_world_zero_wgpu_errors() {
    let Some((device, queue, errors)) = request_test_gpu() else {
        eprintln!("skipping GPU test: no headless adapter available");
        return;
    };

    let size = (96u32, 96u32);
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let camera = FlyCamera::at([0.0, 0.0, 60.0], Rotator::default());
    let vp = camera.view_projection(size.0, size.1).expect("valid vp");
    let mut lighting = Lighting::viewer();
    lighting.sun_direction = [-0.6, 0.2, 0.78];
    lighting.sun = [1.1, 1.05, 0.98];
    lighting.fog = FogParams::disabled();

    let empty_scene = Scene::empty("SynthWave8C_P", SceneAssets::new(PathBuf::new()));
    let plan = DrawPlan::build(&empty_scene);
    let mut none_tex = |_: &str| -> Result<TextureAsset, String> { Err("no tex".into()) };

    // Part A: Direct `StoryActorLayer::prepare_with_dt_ground_z_and_shadow` + `ScenePassHooks::shadow_casters`
    // verifying Pass 0 receives a valid shadow_vp and invokes `draw_shadows` with 0 wgpu errors.
    let mut renderer =
        SceneRenderer::new(&device, &queue, format, &plan, lighting, &mut none_tex)
            .expect("SceneRenderer");
    let scene_fmt = renderer.scene_color_format();

    let mut layer = StoryActorLayer::new();
    assert!(layer.register_mesh_template(
        StoryActorArchetype::Claptrap,
        synthetic_actor_panel_mesh(34.0, 0.0, 90.0),
        DetMap::new(),
        DetMap::new(),
        0.0,
    ));
    let instances = [StoryActorDrawInstance::new(
        "claptrap_caster",
        StoryActorArchetype::Claptrap,
        [180.0, 0.0, 0.0],
        0.0,
    )];

    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave8c color target"),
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
    let target_view = target.create_view(&Default::default());

    let (shadow_vp, shadow_params) = renderer.frame_directional_shadow(&vp, [0.0, 0.0, 60.0], size);
    let prop_shadow = Some((
        renderer.directional_shadow_view(),
        renderer.directional_shadow_sampler(),
        shadow_vp,
        shadow_params,
    ));

    let mut enc = device.create_command_encoder(&Default::default());
    let prepared = layer.prepare_with_dt_ground_z_and_shadow(
        &device,
        &queue,
        &mut enc,
        scene_fmt,
        &vp,
        &lighting,
        prop_shadow,
        &instances,
        1.0 / 60.0,
        |inst, _| Some(inst.feet_pos_uu[2]),
    );
    assert_eq!(prepared, 1, "Claptrap skinned actor must prepare cleanly");
    assert!(layer.has_ready_draws());

    let mut pass0_calls = 0usize;
    let mut pass0_vp = Mat4::IDENTITY;
    let mut shadow_cb = |spass: &mut wgpu::RenderPass<'_>, light_vp: &Mat4| {
        pass0_calls += 1;
        pass0_vp = *light_vp;
        if light_vp.is_finite() {
            layer.set_shadow_caster_view_proj(&queue, light_vp);
        }
        layer.draw_shadows(spass);
    };
    let mut opaque_cb = |pass: &mut wgpu::RenderPass<'_>| {
        layer.draw(pass);
    };
    renderer.encode_with_hooks(
        &device,
        &queue,
        &mut enc,
        &target_view,
        size,
        &vp,
        [0.0, 0.0, 60.0],
        InventoryBackdropParams::disabled(),
        ScenePassHooks {
            shadow_casters: Some(&mut shadow_cb),
            world_opaque: Some(&mut opaque_cb),
            ..ScenePassHooks::default()
        },
    );
    queue.submit([enc.finish()]);
    let _ = device.poll(wgpu::PollType::wait_indefinitely());

    assert_eq!(pass0_calls, 1, "Pass 0 shadow_casters hook must run once");
    assert!(pass0_vp.is_finite() && pass0_vp.cols != Mat4::IDENTITY.cols);

    // Part B: Full `PlayDrawer::attach` -> `snapshot` -> `encode` (live `draw_world` path!)
    // with a synthetic `Claptrap` skinned actor registered on `PlayDrawer::story_actors_mut()`.
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new(
        plan,
        lighting,
        Box::new(|_| Err("no tex".into())),
        Some(size),
        None,
        None,
        report,
    );
    assert!(drawer.story_actors_mut().register_mesh_template(
        StoryActorArchetype::Claptrap,
        synthetic_actor_panel_mesh(34.0, 0.0, 90.0),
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
        "claptrap_live",
        StoryActorArchetype::Claptrap,
        [180.0, 0.0, 0.0],
        0.0,
    )];
    drawer.snapshot(&snap);

    let mut enc2 = device.create_command_encoder(&Default::default());
    drawer
        .encode(&device, &queue, &mut enc2, &target_view, size, FRAME_60)
        .expect("PlayDrawer live draw_world encode with skinned shadows");
    queue.submit([enc2.finish()]);
    let _ = device.poll(wgpu::PollType::wait_indefinitely());

    assert!(
        drawer.story_actors().has_ready_draws(),
        "live draw_world must prepare and draw the skinned Claptrap actor"
    );
    assert!(
        errors.lock().unwrap().is_empty(),
        "expected 0 wgpu validation errors, got: {:?}",
        errors.lock().unwrap()
    );
}

// =================================================================================================
// 2. Enemy Slag / Burn / Shock / Corrosive / Shield-Hit Status Flows PlayWorld -> PlayDrawer -> StoryActorLayer
// =================================================================================================

#[test]
fn enemy_elemental_status_and_shield_hit_flow_to_story_actor_layer_and_clear_on_death() {
    let bridge = ActionBridge::default();
    let mut director = WorldEncounterDirector::new(Vec::new(), 0x8C01);
    let spawn_enemy = |dir: &mut WorldEncounterDirector,
                       id: &str,
                       kind: WorldEnemyKind,
                       loc: [f64; 3],
                       shield: f32|
     -> u64 {
        dir.spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: id.into(),
                level_name: "Glacial_P".into(),
                location: loc,
                yaw_deg: 180.0,
                archetype: kind,
                level: 8,
                max_hp_override: Some(500.0),
                max_shield_override: Some(shield),
                display_name_override: None,
                boss_id: None,
                encounter_tag: None,
                blueprint: None,
            },
            None,
        )
        .expect("spawn scripted enemy")
    };

    let slag_id = spawn_enemy(&mut director, "enemy_slag", WorldEnemyKind::PsychoMelee, [220.0, -80.0, 96.0], 0.0);
    let burn_id = spawn_enemy(&mut director, "enemy_burn", WorldEnemyKind::PsychoMelee, [240.0, -20.0, 96.0], 0.0);
    let shock_id = spawn_enemy(&mut director, "enemy_shock", WorldEnemyKind::MarauderRanged, [240.0, 40.0, 96.0], 120.0);
    let corr_id = spawn_enemy(&mut director, "enemy_corr", WorldEnemyKind::BullymongAdult, [260.0, 100.0, 96.0], 0.0);

    // Apply Slag, Burn, Corrosive, and a shielded Shock hit to the enemies.
    assert!(director.apply_elemental_dot(
        slag_id,
        ActiveElementalDot {
            kind: ElementalDotKind::Slag,
            dps: 0.0,
            remaining_sec: 6.0,
        },
    ));
    assert!(director.apply_elemental_dot(
        burn_id,
        ActiveElementalDot {
            kind: ElementalDotKind::Fire,
            dps: 12.0,
            remaining_sec: 5.0,
        },
    ));
    let shock_out = director
        .apply_damage(shock_id, 25.0, Some(ElementalDotKind::Shock))
        .expect("shielded shock damage");
    assert!(shock_out.shield_damage > 0.0);
    assert!(director.apply_elemental_dot(
        shock_id,
        ActiveElementalDot {
            kind: ElementalDotKind::Shock,
            dps: 10.0,
            remaining_sec: 4.0,
        },
    ));
    assert!(director.apply_elemental_dot(
        corr_id,
        ActiveElementalDot {
            kind: ElementalDotKind::Corrosive,
            dps: 8.0,
            remaining_sec: 6.0,
        },
    ));

    let mut world = synth_play_world("Glacial_P")
        .with_action_bridge(bridge.clone())
        .with_world_encounters(director);

    // Also register a synthetic target directly in `target_registry` + `status_tracker` to prove
    // `status_tracker` drives status visuals independently of `WorldEncounterDirector`.
    let custom_obj = world.register_projectile_target(
        "synth_status_target",
        [300.0, 0.0, 96.0],
        Shape::Cylinder {
            radius: 36.0,
            half_height: 82.0,
        },
        300.0,
        TargetSurface::Flesh,
    );
    assert!(world.status_tracker_mut().apply(
        custom_obj,
        StatusEffectSpec {
            element: DamageElement::Slag,
            dps: 0.0,
            duration_s: 8.0,
            base_chance: 1.0,
        },
        None,
    ));

    let snap = world.step(&[], FRAME_60).expect("PlayWorld step");

    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report).with_action_bridge(bridge.clone());
    drawer.snapshot(&snap);
    let synced = drawer.sync_actor_status_visuals_from_bridge(1.0 / 60.0);
    assert!(synced >= 5, "expected at least 5 active status visuals synced, got {synced}");

    let v_slag = drawer.story_actors().actor_status_visual("enemy_slag");
    assert_eq!(v_slag.kind, StatusEffectKind::Slag);
    assert!(v_slag.coat_strength > 0.5);

    let v_burn = drawer.story_actors().actor_status_visual("enemy_burn");
    assert_eq!(v_burn.kind, StatusEffectKind::Burn);
    assert!(v_burn.coat_strength > 0.5);

    let v_shock = drawer.story_actors().actor_status_visual("enemy_shock");
    assert_eq!(v_shock.kind, StatusEffectKind::Shock);
    assert!(v_shock.coat_strength > 0.5);
    assert!(
        v_shock.shield_hit_pulse > 0.5,
        "shielded enemy hit must trigger cyan Fresnel shield_hit_pulse, got {v_shock:?}"
    );

    let v_corr = drawer.story_actors().actor_status_visual("enemy_corr");
    assert_eq!(v_corr.kind, StatusEffectKind::Corrosive);
    assert!(v_corr.coat_strength > 0.5);

    let v_custom = drawer
        .story_actors()
        .actor_status_visual("synth_status_target");
    assert_eq!(v_custom.kind, StatusEffectKind::Slag);

    // Kill `enemy_slag` and advance -> its status coating must clear cleanly to neutral!
    if let Some(dir) = world.world_encounters_mut() {
        let _ = dir.apply_damage(slag_id, 5_000.0, None);
    }
    let snap_after_kill = world.step(&[], FRAME_60).expect("step after kill");
    drawer.snapshot(&snap_after_kill);
    let _ = drawer.sync_actor_status_visuals_from_bridge(1.0 / 60.0);
    assert!(
        drawer
            .story_actors()
            .actor_status_visual("enemy_slag")
            .is_neutral(),
        "killed enemy must clear elemental status coating cleanly"
    );
}

// =================================================================================================
// 3. Live PlayWorld::step Hold-[E] Direct-Equip (Favorite Mark Transfer) & Tap-[E] (Zero Double-Pickup)
// =================================================================================================

#[test]
fn live_step_hold_e_direct_equip_preserves_favorite_mark_and_tap_has_zero_double_pickup() {
    let bridge = ActionBridge::default();
    let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());

    let mut world = synth_play_world("Sanctuary_P").with_action_bridge(bridge.clone());
    world.inventory_mut().set_slots_unlocked(2);

    let fav_pistol = synth_weapon_slot("Favorite Repeater", WeaponFamily::Pistol, 40.0);
    let backup_smg = synth_weapon_slot("Backup SMG", WeaponFamily::Smg, 24.0);
    let mut loadout = PlayLoadout::empty();
    loadout.slots.push(fav_pistol);
    loadout.slots.push(backup_smg);
    loadout.select_slot(0);
    world = world.with_loadout(loadout);
    world.inventory_mut().equipped_weapon_marks[0] = ItemMark::Favorite;

    // Spawn a ground shotgun in front of Maya's crosshair (eye at [0, 0, ~166]).
    let ground_sg = synth_weapon_slot("Direct-Equip Shotgun", WeaponFamily::Shotgun, 110.0);
    let sg_id = world.loot_mut().spawn_pickup(
        [120.0, 0.0, 150.0],
        LootPickupKind::Weapon {
            slot: Box::new(ground_sg),
        },
        None,
    );

    // Step 1 frame idle so aim updates and verify dynamic prompt preserves the item name
    // while advertising Hold [E] Equip.
    let s_aim = world.step(&[], FRAME_60).expect("aim step");
    let aim_prompt = s_aim.interact_prompt.as_deref().unwrap_or_default();
    assert!(
        aim_prompt.starts_with("[E] Pick up ")
            && aim_prompt.contains("Direct-Equip Shotgun")
            && aim_prompt.ends_with(" | Hold [E] Equip"),
        "expected item-named Hold [E] Equip prompt, got {aim_prompt:?}"
    );

    // Press and HOLD [E] via live InputCollector -> PlayWorld::step across >= 0.30 s (20 ticks @ 60 Hz).
    input.key(KeyCode::KeyE, true, false, false);
    for tick in 0..20 {
        let play_in = input.take_with_dt(FRAME_60);
        let _ = world
            .step(&[HostCommand::Play(play_in)], FRAME_60)
            .expect("hold step");
        if tick == 2 {
            // Early in hold (~50 ms): weapon MUST NOT have been picked up yet by press!
            assert!(
                world.loot().pickups().iter().any(|p| p.id == sg_id),
                "ground shotgun must not be stolen on initial press while holding [E] (progress={}, bp={}, active={:?}, bridge_held={})",
                world.interact_hold_progress(),
                world.inventory().backpack.len(),
                world.loadout().and_then(PlayLoadout::active_slot).map(LoadoutSlot::formatted_title),
                bridge.is_interact_held()
            );
            assert!(world.interact_hold_progress() > 0.0);
        }
    }

    // By 0.33 s, Hold-[E] Direct-Equip must have swapped Direct-Equip Shotgun into slot 0!
    assert!(
        !world.loot().pickups().iter().any(|p| p.id == sg_id),
        "Direct-Equip Shotgun must be removed from ground after >= 0.28s hold"
    );
    let active_title = world
        .loadout()
        .and_then(PlayLoadout::active_slot)
        .map(LoadoutSlot::formatted_title)
        .unwrap_or_default();
    assert!(
        active_title.contains("Direct-Equip Shotgun"),
        "slot 0 must now hold Direct-Equip Shotgun, got {active_title}"
    );
    assert_eq!(
        world.inventory().equipped_weapon_marks[0],
        ItemMark::None,
        "newly equipped weapon starts unmarked"
    );

    // Wave 8C polish (3a): displaced Favorite Repeater in backpack MUST preserve `ItemMark::Favorite`!
    let displaced = world
        .inventory()
        .backpack
        .iter()
        .find(|b| b.title().contains("Favorite Repeater"))
        .expect("displaced Favorite Repeater must be stowed in backpack");
    assert_eq!(
        displaced.mark(),
        ItemMark::Favorite,
        "Favorite mark MUST transfer onto displaced backpack weapon during direct-equip swap"
    );

    // Release [E] -> zero phantom double-pickup!
    let bp_len_before_release = world.inventory().backpack.len();
    input.key(KeyCode::KeyE, false, false, false);
    let rel_in = input.take_with_dt(FRAME_60);
    let _ = world
        .step(&[HostCommand::Play(rel_in)], FRAME_60)
        .expect("release step");
    assert_eq!(world.inventory().backpack.len(), bp_len_before_release);
    assert_eq!(world.interact_hold_progress(), 0.0);

    // Now test QUICK TAP [E] (< 0.25 s) on a ground shield via live `PlayWorld::step`:
    // stows ONCE in backpack without equipping or double-triggering!
    let starter_shield = synth_gear_item(501, "Equipped Shield", GearSlotKind::Shield, 150.0);
    world.inventory_mut().equipped_gear[GearSlotKind::Shield.index()] = Some(starter_shield);
    let ground_shield = synth_gear_item(502, "Tapped Shield", GearSlotKind::Shield, 320.0);
    let sh_id = world.loot_mut().spawn_pickup(
        [120.0, 0.0, 150.0],
        LootPickupKind::Gear {
            item: Box::new(ground_shield),
        },
        None,
    );
    let _ = world.step(&[], FRAME_60).expect("aim shield");

    input.key(KeyCode::KeyE, true, false, false);
    for _ in 0..4 {
        let p_in = input.take_with_dt(FRAME_60);
        let _ = world
            .step(&[HostCommand::Play(p_in)], FRAME_60)
            .expect("tap hold tick");
    }
    // Still on ground before release (< 0.25 s)!
    assert!(world.loot().pickups().iter().any(|p| p.id == sh_id));

    input.key(KeyCode::KeyE, false, false, false);
    let rel_in2 = input.take_with_dt(FRAME_60);
    let _ = world
        .step(&[HostCommand::Play(rel_in2)], FRAME_60)
        .expect("tap release");

    assert!(!world.loot().pickups().iter().any(|p| p.id == sh_id));
    assert_eq!(
        world.inventory().equipped_gear[GearSlotKind::Shield.index()]
            .as_ref()
            .map(|g| g.title.as_str()),
        Some("Equipped Shield"),
        "tap [E] must stow shield in backpack without replacing equipped shield"
    );
    assert_eq!(
        world
            .inventory()
            .backpack
            .iter()
            .filter(|b| b.title() == "Tapped Shield")
            .count(),
        1,
        "tap [E] must stow shield exactly once (zero double-pickup)"
    );

    // Focus loss cleanly resets mid-hold progress.
    let _extra_id = world.loot_mut().spawn_pickup(
        [120.0, 0.0, 150.0],
        LootPickupKind::Cash { amount: 25 },
        None,
    );
    let _ = world.step(&[], FRAME_60).expect("aim cash");
    input.key(KeyCode::KeyE, true, false, false);
    for _ in 0..5 {
        let p_in = input.take_with_dt(FRAME_60);
        let _ = world
            .step(&[HostCommand::Play(p_in)], FRAME_60)
            .expect("mid-hold cash");
    }
    assert!(world.interact_hold_progress() > 0.1);
    input.focus_lost();
    world.on_focus_lost();
    assert_eq!(world.interact_hold_progress(), 0.0);
}

// =================================================================================================
// 4. Door / Elevator / Locked-Rattle Edge Audio Drains into PlayAudioCue with Zero Spam
// =================================================================================================

#[test]
fn door_and_elevator_edge_audio_drains_into_play_audio_cues_without_duplicates_or_spam() {
    let locked_key = ExportKey { level: 0, export: 901 };
    let unlocked_key = ExportKey { level: 0, export: 902 };
    let lift_key = ExportKey { level: 0, export: 903 };

    let locked_door = Door::synthetic_sliding(
        locked_key,
        "SynGL.PersistentLevel.LockedGate_0",
        [140.0, 0.0, 140.0],
        [0.0, 0.0, 180.0],
        0.8,
        DoorLockState::LockedByStory {
            reason: "Power Required".to_string(),
        },
        Some("locked_gate".to_string()),
        None,
    );
    let unlocked_door = Door::synthetic_sliding(
        unlocked_key,
        "SynGL.PersistentLevel.UnlockedDoor_0",
        [140.0, 400.0, 140.0],
        [0.0, 0.0, 180.0],
        0.8,
        DoorLockState::Unlocked,
        Some("unlocked_door".to_string()),
        None,
    );
    let elevator = Door::synthetic_elevator(
        lift_key,
        "SynSS.PersistentLevel.WillowElevator_1",
        [1000.0, 0.0, 100.0],
        [140.0, 140.0],
        16.0,
        FLYNT_ELEVATOR_TRAVEL_UU,
        FLYNT_ELEVATOR_DURATION_SEC,
        Some("flynt_elevator".to_string()),
        None,
    );

    let mut world = synth_play_world("SynthDoorTest_P")
        .with_doors(DoorsState::from_doors(vec![locked_door, unlocked_door, elevator]));

    let interact_action = || {
        let mut a = PlayActions::default();
        a.interact = true;
        a
    };

    // 1. Pressing [E] on the aimed locked door emits exactly one VendorDenied (LockedRattle).
    let s_lock = world
        .step(&[HostCommand::PlayActions(interact_action())], FRAME_60)
        .expect("locked door press");
    assert_eq!(
        s_lock
            .extra_audio_cues
            .iter()
            .filter(|c| **c == PlayAudioCue::VendorDenied)
            .count(),
        1,
        "locked door attempt must emit exactly 1 VendorDenied rattle cue, got {:?}",
        s_lock.extra_audio_cues
    );
    // Subsequent idle tick emits zero door cues.
    let s_idle = world.step(&[], FRAME_60).expect("idle tick");
    assert!(s_idle.extra_audio_cues.is_empty());
    assert!(s_idle.door_audio_cues.is_empty());

    // 2. Aiming at unlocked door + [E] emits legacy DoorAudioCue::Open and ZERO duplicate DoorOpen
    //    in extra_audio_cues on the same tick!
    let mut world_unlocked = synth_play_world("Sanctuary_P").with_doors(DoorsState::from_doors(vec![
        Door::synthetic_sliding(
            unlocked_key,
            "SynSanc.PersistentLevel.UnlockedDoor_0",
            [140.0, 0.0, 140.0],
            [0.0, 0.0, 180.0],
            0.8,
            DoorLockState::Unlocked,
            Some("unlocked_door".to_string()),
            None,
        ),
    ]));
    let s_open = world_unlocked
        .step(&[HostCommand::PlayActions(interact_action())], FRAME_60)
        .expect("unlocked door open");
    assert_eq!(s_open.door_audio_cues, vec![DoorAudioCue::Open]);
    assert_eq!(
        s_open
            .extra_audio_cues
            .iter()
            .filter(|c| **c == PlayAudioCue::DoorOpen)
            .count(),
        0,
        "must not double-emit PlayAudioCue::DoorOpen when legacy DoorAudioCue::Open already fired"
    );

    // 3. Triggering Flynt elevator via tag emits ElevatorStart (DoorOpen) once, zero cues mid-ride,
    //    and ElevatorArrive (DoorClose) once upon arrival!
    let _ = world.doors_mut().set_open_by_tag("flynt_elevator", true);
    let s_start = world.step(&[], FRAME_60).expect("elevator start tick");
    assert_eq!(
        s_start
            .extra_audio_cues
            .iter()
            .filter(|c| **c == PlayAudioCue::DoorOpen)
            .count(),
        1,
        "ElevatorStart must emit exactly 1 DoorOpen cue, got {:?}",
        s_start.extra_audio_cues
    );

    let mut arrive_count = 0usize;
    let mut stray_open_count = 0usize;
    for _ in 0..140 {
        let s = world.step(&[], FRAME_60).expect("elevator ride tick");
        stray_open_count += s
            .extra_audio_cues
            .iter()
            .filter(|c| **c == PlayAudioCue::DoorOpen)
            .count();
        arrive_count += s
            .extra_audio_cues
            .iter()
            .filter(|c| **c == PlayAudioCue::DoorClose)
            .count();
    }
    assert_eq!(stray_open_count, 0, "mid-ride ticks must emit 0 start cues");
    assert_eq!(
        arrive_count, 1,
        "ElevatorArrive must emit exactly 1 DoorClose arrival cue across entire ride"
    );
}

// =================================================================================================
// 5. Per-Actor Floor/Terrain Surface Classification -> Spatialized NPC / Enemy Footsteps
// =================================================================================================

#[test]
fn moving_npc_and_enemy_surface_classification_routes_snow_and_metal_footsteps_simultaneously() {
    let bridge = ActionBridge::default();

    // Two distinct collision slabs in the same map:
    //   source 10 = Snow bank (`X in -500..400`)
    //   source 20 = Flynt metal ship deck (`X in 500..1500`)
    let snow_slab = box_brush([-500.0, -500.0, -64.0], [400.0, 500.0, 0.0], 10);
    let metal_slab = box_brush([500.0, -500.0, -64.0], [1500.0, 500.0, 0.0], 20);
    let mut labels = DetMap::new();
    labels.insert(10, "PM_Snow_Glacial_Bank".to_string());
    labels.insert(20, "SM_Flynt_Metal_Catwalk".to_string());

    let mover = Mover::spawn(
        MovementParams::maya(),
        [450.0, 0.0, 96.0],
        Rotator::new(0, 0, 0),
    );
    let mut world = PlayWorld::new(
        CollisionWorld::new(vec![snow_slab, metal_slab]),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("SouthernShelf_P")
    .with_collision_source_labels(labels)
    .with_action_bridge(bridge.clone());

    // Even on a sub-tick (`taken == 0`) frame on a snow map, `snap.footstep_surface` must NOT stay
    // stuck at `Concrete`!
    let sub_tick = world
        .step(&[], Duration::from_millis(1))
        .expect("sub-tick step");
    assert_eq!(
        sub_tick.footstep_surface,
        FootstepSurface::Snow,
        "sub-tick SouthernShelf_P snapshot must classify real Snow surface, never stale Concrete"
    );

    // Spawn a moving Bandit on the Metal ship deck (X = 650) and Claptrap moving on Snow (X = 200).
    let mut clap = StoryActorDrawInstance::new(
        "claptrap_snow",
        StoryActorArchetype::Claptrap,
        [200.0, 0.0, 0.0],
        0.0,
    );
    clap.anim_role = StoryAnimRole::Move;
    let mut bandit = StoryActorDrawInstance::new(
        "bandit_metal",
        StoryActorArchetype::BanditPsycho,
        [650.0, 0.0, 0.0],
        0.0,
    );
    bandit.anim_role = StoryAnimRole::Move;

    let surfaces = world.classify_story_actor_surfaces(&[clap.clone(), bandit.clone()]);
    assert_eq!(surfaces.get("claptrap_snow"), Some(&FootstepSurface::Snow));
    assert_eq!(surfaces.get("bandit_metal"), Some(&FootstepSurface::Metal));

    // Also prove `WorldEncounterDirector` enemy surfaces publish automatically through `ActionBridge`
    // into `PlayDrawer::sync_npc_footsteps_with_actor_surfaces`!
    let mut dir = WorldEncounterDirector::new(Vec::new(), 0x8C02);
    let _metal_enemy = dir.spawn_scripted_enemy(
        ScriptedEnemySpawn {
            scripted_id: "flynt_deck_marauder".into(),
            level_name: "SouthernShelf_P".into(),
            location: [680.0, 0.0, 96.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::MarauderRanged,
            level: 8,
            max_hp_override: None,
            max_shield_override: None,
            display_name_override: None,
            boss_id: None,
            encounter_tag: None,
            blueprint: None,
        },
        None,
    );
    let _snow_enemy = dir.spawn_scripted_enemy(
        ScriptedEnemySpawn {
            scripted_id: "snow_shore_psycho".into(),
            level_name: "SouthernShelf_P".into(),
            location: [200.0, 0.0, 96.0],
            yaw_deg: 0.0,
            archetype: WorldEnemyKind::PsychoMelee,
            level: 8,
            max_hp_override: None,
            max_shield_override: None,
            display_name_override: None,
            boss_id: None,
            encounter_tag: None,
            blueprint: None,
        },
        None,
    );
    world = world.with_world_encounters(dir);

    let snap = world.step(&[], FRAME_60).expect("step with encounters");

    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report)
        .with_action_bridge(bridge)
        .with_audio(PlayAudioBridge::new_headless(None, 48_000, "SouthernShelf_P"));
    drawer.snapshot(&snap);

    // Move BOTH actors (one on the Snow slab, one on the Metal deck) across multiple ticks and
    // verify `PlayDrawer::sync_npc_footsteps_with_actor_surfaces` emits BOTH `FootstepSnow` AND
    // `FootstepMetal` simultaneously!
    let mut moving = vec![
        {
            let mut a = StoryActorDrawInstance::new(
                "snow_shore_psycho",
                StoryActorArchetype::BanditPsycho,
                [200.0, 0.0, 0.0],
                0.0,
            );
            a.anim_role = StoryAnimRole::Move;
            a
        },
        {
            let mut a = StoryActorDrawInstance::new(
                "flynt_deck_marauder",
                StoryActorArchetype::BanditMarauder,
                [680.0, 0.0, 0.0],
                0.0,
            );
            a.anim_role = StoryAnimRole::Move;
            a
        },
    ];
    let _ = drawer.sync_npc_footsteps_with_actor_surfaces(&moving, 0.1);

    let mut saw_snow = false;
    let mut saw_metal = false;
    for _ in 0..10 {
        moving[0].feet_pos_uu[1] += 25.0;
        moving[1].feet_pos_uu[1] += 25.0;
        let _ = drawer.sync_npc_footsteps_with_actor_surfaces(&moving, 0.1);
        if let Some(audio) = drawer.audio() {
            for ev in audio.last_npc_footsteps() {
                if ev.actor_id == "snow_shore_psycho" && ev.cue == PlayAudioCue::FootstepSnow {
                    saw_snow = true;
                }
                if ev.actor_id == "flynt_deck_marauder" && ev.cue == PlayAudioCue::FootstepMetal {
                    saw_metal = true;
                }
            }
        }
    }
    assert!(
        saw_snow,
        "expected Snow enemy to emit FootstepSnow via per-actor surface classification"
    );
    assert!(
        saw_metal,
        "expected Metal-deck enemy to emit FootstepMetal via per-actor surface classification"
    );
}
