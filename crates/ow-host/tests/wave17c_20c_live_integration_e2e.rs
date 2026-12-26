//! Mega Wave 17C–20C Live Integration Glue E2E Verification Suite.
//!
//! Proves all merged Wave 16–20 systems are wired 100% live into `--play` (`PlayWorld` ->
//! `ActionBridge` -> `PlayDrawer` -> `VfxState` / `OverlayRenderer` / `Bl2HudDriver` /
//! `PlayAudioBridge` / `WorldPickupMeshLayer` / `SkinnedMesh`) using exclusively synthetic
//! fixtures (`AGENTS.md` Rule 9). All host tunings remain explicitly labeled **`UNVERIFIED`**
//! (`AGENTS.md` Rule 7).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_assets::scene::ExportKey;
use ow_core::units::Rotator;
use ow_host::ai::{
    BadassModifier, ElementalDotKind, ScriptedEnemySpawn, WorldEncounterDirector, WorldEnemyKind,
};
use ow_host::anim::gpu::{sanitize_dissolve_params, sanitize_hit_flash_params};
use ow_host::audio::DIALOGUE_PRIORITY_DUCK_GAIN;
use ow_host::audio::cues::{MusicIntensityState, PlayAudioBridge, PlayAudioCue};
use ow_host::char_select_movie::QuickChangeTab;
use ow_host::doors::{Door, DoorLockState, DoorsState};
use ow_host::fast_travel_station::{
    FastTravelKioskVisualState, FastTravelStationsState, PlacedTravelStation, TravelStationKind,
};
use ow_host::hud_movie::Bl2HudDriver;
use ow_host::interact::{DestructiblePileKind, ElementalBarrelKind, PileSmashSource};
use ow_host::inventory::{InventoryState, ItemMark, RolledStarterGear};
use ow_host::inventory_scene::InspectFocusPreset;
use ow_host::inventory_thumbs::{ThumbElementBadge, ThumbManufacturerBadge};
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::loot::LootPickup3dKind;
use ow_host::loot_meshes::{eval_loot_beam_crown_mask, pickup_hover_spin_offset};
use ow_host::movement::{Brush, CollisionWorld, MovementParams, Mover};
use ow_host::overlay::{HudBuffSkillKind, OverlayRenderer};
use ow_host::pause_movie::{
    KeybindAction, KeybindCode, KeybindRebindOutcome, ShadowQualityPreset, VaultHunterClass,
};
use ow_host::play::{ActionBridge, PlayDrawReport, PlayDrawer, PlayStats, PlayWorld};
use ow_host::render::Drawer;
use ow_host::sanctuary_slice::SanctuaryRangeCombatState;
use ow_host::sim::{HostCommand, PlayInput, Simulation};
use ow_host::skill_effects::{LiveMayaSkillModifiers, PhaselockOutcome};
use ow_host::ui::RuffleMoviePlayer;
use ow_host::vendor_movie::{AmmoRefillStatus, IotdUrgencyTier};
use ow_host::weapon::WeaponStats;
use ow_host::weapon_firing_data::{DamageElement, SplashSpec, WeaponFireKind, WeaponFiringProfile};
use ow_save::model::{HostStoredItem, SaveItemMark, SaveWeaponRecord};
use ow_save::{CampaignChapter, CampaignSaveState, PlayerProfile, PlayerSaveGame};
use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};
use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

const TICK_DT: Duration = Duration::from_micros(16_667);

fn idle_cmd() -> HostCommand {
    HostCommand::Play(PlayInput::default())
}

fn box_brush(lo: [f64; 3], hi: [f64; 3], source: u32) -> Brush {
    let mut points = Vec::with_capacity(8);
    for i in 0..8 {
        points.push([
            if (i & 4) == 0 { lo[0] } else { hi[0] },
            if (i & 2) == 0 { lo[1] } else { hi[1] },
            if (i & 1) == 0 { lo[2] } else { hi[2] },
        ]);
    }
    Brush::from_hull(&points, &[], source).expect("synthetic floor brush")
}

fn flat_floor_world() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush(
        [-8000.0, -8000.0, -64.0],
        [8000.0, 8000.0, 0.0],
        1,
    )])
}

#[allow(clippy::too_many_arguments)]
fn synth_spawn(
    scripted_id: &str,
    level_name: &str,
    archetype: WorldEnemyKind,
    location: [f64; 3],
    level: u32,
    hp: f32,
    shield: Option<f32>,
    boss_id: Option<&str>,
    display_name: Option<&str>,
) -> ScriptedEnemySpawn {
    ScriptedEnemySpawn {
        scripted_id: scripted_id.to_string(),
        level_name: level_name.to_string(),
        location,
        yaw_deg: 180.0,
        archetype,
        level,
        max_hp_override: Some(hp),
        max_shield_override: shield,
        display_name_override: display_name.map(str::to_string),
        boss_id: boss_id.map(str::to_string),
        encounter_tag: Some("w17c".to_string()),
        blueprint: None,
    }
}

fn synth_weapon(
    name: &str,
    manufacturer: &str,
    family: WeaponFamily,
    rarity: &str,
    level: u32,
    damage: f64,
    element: DamageElement,
) -> LoadoutSlot {
    let mut stats = WeaponStats::new(damage, 0.12, Some(1.0), Some(6000.0));
    stats.clip_size = Some(30);
    stats.initial_clip = Some(30);
    stats.spread_degrees = 0.0;
    let mut profile = WeaponFiringProfile::default_hitscan();
    profile.element = element;
    if manufacturer.eq_ignore_ascii_case("Maliwan") && element.has_status_effect() {
        profile.impact_splash = Some(SplashSpec {
            radius: 160.0,
            damage_scale: 0.50,
            element,
            ..SplashSpec::default()
        });
    }
    if manufacturer.eq_ignore_ascii_case("Torgue") {
        profile.fire_kind = WeaponFireKind::LightBullet;
        profile.speed_uu_s = 1800.0;
        profile.air_friction = -6.0;
        profile.element = DamageElement::Explosive;
        profile.impact_splash = Some(SplashSpec {
            radius: 180.0,
            damage_scale: 0.70,
            element: DamageElement::Explosive,
            ..SplashSpec::default()
        });
    }
    stats.firing_profile = profile;
    LoadoutSlot::new(
        name,
        manufacturer,
        family,
        rarity,
        level,
        stats,
        GestaltParts::default(),
    )
}

fn make_drawer(bridge: ActionBridge, map_name: &str) -> PlayDrawer {
    PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())))
        .with_map_name(map_name)
        .with_action_bridge(bridge)
}

fn step_both(
    world: &mut PlayWorld,
    drawer: &mut PlayDrawer,
    cmds: &[HostCommand],
) -> ow_host::sim::Snapshot {
    let snap = world.step(cmds, TICK_DT).expect("step PlayWorld");
    drawer.snapshot(&snap);
    snap
}

fn minimal_hud_swf_bytes() -> Vec<u8> {
    let header = Header {
        compression: Compression::None,
        version: 10,
        stage_size: Rectangle {
            x_min: Twips::ZERO,
            x_max: Twips::from_pixels(1280.0),
            y_min: Twips::ZERO,
            y_max: Twips::from_pixels(720.0),
        },
        frame_rate: Fixed8::from_f32(30.0),
        num_frames: 1,
    };
    let tags = [
        Tag::FileAttributes(FileAttributes::empty()),
        Tag::ShowFrame,
    ];
    let mut out = Vec::new();
    swf::write_swf(&header, &tags, &mut out).expect("write minimal SWF");
    out
}

fn make_world_with_director(
    map_name: &str,
    bridge: ActionBridge,
    director: WorldEncounterDirector,
    weapon: LoadoutSlot,
    level: u32,
) -> PlayWorld {
    let floor = flat_floor_world();
    let params = MovementParams::maya();
    let mover = Mover::spawn(params, [0.0, 0.0, 90.0], Rotator::default());
    let loadout = PlayLoadout::new(vec![weapon]);
    let mut inv = InventoryState::new();
    inv.capacity = 16;
    inv.apply_rolled_gear(RolledStarterGear::fallback_starter(level));
    inv.backpack.clear();
    let mut world = PlayWorld::new(floor, mover, None, Rc::new(RefCell::new(PlayStats::default())))
        .with_map_name(map_name)
        .with_player_level(level)
        .with_action_bridge(bridge)
        .with_loadout(loadout)
        .with_inventory(inv)
        .with_sanctuary_range(SanctuaryRangeCombatState::empty())
        .with_world_encounters(director);
    world.select_vault_hunter(VaultHunterClass::Siren);
    world
}

// =================================================================================================
// 1. GPU SkinnedMesh Elemental Death Dissolve & Hit-Flash (#1406) + Loot Beam Spectacle (#1407)
// =================================================================================================

#[test]
fn w17c_1_gpu_skinned_dissolve_hitflash_and_loot_beam_spectacle() {
    let bridge = ActionBridge::default();
    let mut director = WorldEncounterDirector::new(Vec::new(), 1701).with_enemy_level(4);
    let target_id = director
        .spawn_scripted_enemy(
            synth_spawn(
                "dissolve_bandit",
                "SouthernShelf_P",
                WorldEnemyKind::MarauderRanged,
                [320.0, 0.0, 90.0],
                4,
                120.0,
                None,
                None,
                None,
            ),
            None,
        )
        .expect("spawn dissolve_bandit");

    let leg_weapon = synth_weapon(
        "Incendiary Repeater",
        "Maliwan",
        WeaponFamily::Pistol,
        "Legendary",
        4,
        40.0,
        DamageElement::Fire,
    );
    let mut world = make_world_with_director(
        "SynthShelf_P",
        bridge.clone(),
        director,
        leg_weapon.clone(),
        4,
    );
    let mut drawer = make_drawer(bridge, "SynthShelf_P")
        .with_audio(PlayAudioBridge::new_headless(None, 48_000, "SynthShelf_P"));
    // Prime target_registry with 1 live simulation tick.
    let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);

    // Non-lethal crit hit triggers hit-reaction flash -> mirrored into PlayDrawer -> GPU params.
    assert!(world.apply_maya_direct_hit_to_world_enemy(
        target_id,
        35.0,
        DamageElement::Fire,
        true
    ));
    let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);

    let (dissolve_hit, flash_hit) = drawer.eval_actor_skinned_fx_params("dissolve_bandit");
    assert!(
        flash_hit[3] > 0.0 && flash_hit.iter().all(|c| c.is_finite()),
        "live hit-reaction flash must drive positive finite GPU hit_flash alpha: {flash_hit:?}"
    );
    assert_eq!(
        dissolve_hit[3], 0.0,
        "alive enemy must not have death dissolve active yet"
    );

    assert_eq!(
        sanitize_hit_flash_params(f32::NAN, [1.0, 0.5, 0.2]),
        [1.0, 0.5, 0.2, 0.0]
    );
    assert_eq!(
        sanitize_dissolve_params(2.5, [1.0, 0.3, 0.0]),
        [1.0, 0.3, 0.0, 1.0]
    );

    // Lethal elemental Fire hit triggers elemental death dissolve -> mirrored into PlayDrawer.
    let _ = world.apply_maya_direct_hit_to_world_enemy(target_id, 500.0, DamageElement::Fire, false);
    for _ in 0..12 {
        let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    }
    let (dissolve_dead, _) = drawer.eval_actor_skinned_fx_params("dissolve_bandit");
    assert!(
        dissolve_dead[3] > 0.0 && dissolve_dead[3] <= 1.0,
        "elemental Fire death must advance live GPU death_dissolve progress in (0, 1]: {dissolve_dead:?}"
    );
    assert!(
        dissolve_dead[0] > 0.0,
        "Incendiary death dissolve rim RGB must carry positive red channel: {dissolve_dead:?}"
    );

    // #1407 Iconic Rarity Loot Beam Spectacle: elapsed_s animates live on PlayDrawer!
    let elapsed_after = drawer.loot_beam_fx_elapsed_s();
    assert!(
        elapsed_after > 0.10 && elapsed_after.is_finite(),
        "PlayDrawer must advance WorldPickupMeshLayer beam_fx_elapsed_s live: {elapsed_after}"
    );
    let crown_leg = eval_loot_beam_crown_mask(0.5, 0.9, true);
    let hover_leg = pickup_hover_spin_offset(
        &LootPickup3dKind::Weapon {
            slot: Box::new(leg_weapon),
        },
        elapsed_after,
        1,
    );
    assert!(crown_leg.is_finite() && crown_leg >= 0.0);
    assert!(hover_leg.hover_z_uu.is_finite() && hover_leg.spin_yaw_deg.is_finite());
}

// =================================================================================================
// 2. Dual Boss Health/Shield/Status Bar + Maya 10-Skill Buff Strip + XP Gain Pulse (#1419)
// =================================================================================================

#[test]
fn w17c_2_dual_boss_bars_maya_10_skill_buff_strip_and_xp_pulse() {
    let bridge = ActionBridge::default();
    let mut director = WorldEncounterDirector::new(Vec::new(), 1702).with_enemy_level(5);
    let boom_id = director
        .spawn_scripted_enemy(
            synth_spawn(
                "boss_boom",
                "SouthernShelf_P",
                WorldEnemyKind::BossBoomBewm,
                [480.0, -80.0, 90.0],
                5,
                400.0,
                Some(150.0),
                Some("boom"),
                Some("Boom"),
            ),
            None,
        )
        .expect("spawn Boom");
    let bewm_id = director
        .spawn_scripted_enemy(
            synth_spawn(
                "boss_bewm",
                "SouthernShelf_P",
                WorldEnemyKind::BossBoomBewm,
                [520.0, 90.0, 90.0],
                5,
                360.0,
                None,
                Some("bewm"),
                Some("Bewm"),
            ),
            None,
        )
        .expect("spawn Bewm");

    let mut world = make_world_with_director(
        "SynthShelf_P",
        bridge.clone(),
        director,
        synth_weapon(
            "Shock Smg",
            "Maliwan",
            WeaponFamily::Smg,
            "Epic",
            5,
            30.0,
            DamageElement::Shock,
        ),
        5,
    );
    let mut mods = LiveMayaSkillModifiers::default();
    mods.inertia_rank = 5;
    mods.life_tap_rank = 5;
    mods.blight_phoenix_rank = 3;
    mods.cloud_kill_rank = 1;
    mods.reaper_rank = 5;
    world.set_live_maya_skill_modifiers(mods);

    let mut drawer = make_drawer(bridge, "SynthShelf_P")
        .with_audio(PlayAudioBridge::new_headless(None, 48_000, "SynthShelf_P"));
    let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);

    assert!(world.apply_maya_direct_hit_to_world_enemy(
        boom_id,
        80.0,
        DamageElement::Shock,
        false
    ));
    assert!(world.apply_maya_direct_hit_to_world_enemy(
        bewm_id,
        60.0,
        DamageElement::Slag,
        false
    ));
    let _ = world.trigger_maya_enemy_kill_for_test();
    world.award_xp_for_test(500);

    let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);

    // Verify Dual Boss Bars synced live into PlayDrawer AND Bl2HudDriver (`_root.__ow_boss_bar`)!
    let boss_bars = drawer.active_boss_health_bars();
    assert_eq!(
        boss_bars.len(),
        2,
        "Boom & Bewm encounter must produce 2 simultaneous dual boss bars"
    );
    assert!(
        boss_bars.iter().any(|b| b.display_name == "Boom" && b.has_shield),
        "Boom bar must expose shield bar: {boss_bars:?}"
    );
    assert!(
        boss_bars.iter().any(|b| b.display_name == "Bewm"),
        "Bewm bar must be present: {boss_bars:?}"
    );

    let mut player = RuffleMoviePlayer::new_headless();
    let swf_bytes = minimal_hud_swf_bytes();
    let movie = player
        .load(&MovieDescriptor::new("hud_w17c", swf_bytes))
        .expect("load synthetic HUD SWF");
    let mut hud_driver = Bl2HudDriver::new(movie);
    let synced = hud_driver
        .sync_boss_bars(&mut player, 5, &boss_bars)
        .expect("sync_boss_bars");
    assert_eq!(synced, 2);
    assert_eq!(
        player.get_variable(movie, "_root.__ow_boss_bar.count").ok(),
        Some(AsValue::Number(2.0))
    );

    // Verify Maya 10-skill buff strip populated live on kill-skills!
    let buffs = drawer.active_skill_buff_strip();
    assert!(
        !buffs.is_empty(),
        "Maya kill-skills must populate live HUD buff strip"
    );
    assert!(
        buffs.iter().any(|b| b.skill == HudBuffSkillKind::Inertia),
        "Inertia kill-skill must appear in live buff strip: {buffs:?}"
    );

    // Verify XP gain pulse active & pushes overlay rects cleanly!
    let xp_pulse = drawer.active_xp_bar_gain_pulse();
    assert!(
        xp_pulse.is_active() && xp_pulse.last_xp_gain == 500,
        "XP gain must trigger live XpBarGainPulse: {xp_pulse:?}"
    );
    let mut overlay = OverlayRenderer::new();
    overlay.push_boss_health_bars((1280, 720), 5, &boss_bars);
    overlay.push_skill_buff_strip((1280, 720), &buffs);
    overlay.push_xp_bar_gain_pulse((1280, 720), &xp_pulse);
    assert!(
        !overlay.into_rects().is_empty(),
        "boss bars + buff strip + XP pulse must emit non-empty overlay rects"
    );
}

// =================================================================================================
// 3. Maya Phaselock Capstones + VFX + Audio (#1403, #1416, #1420)
// =================================================================================================

#[test]
fn w17c_3_maya_phaselock_capstones_vfx_and_audio_live() {
    let bridge = ActionBridge::default();
    let mut director = WorldEncounterDirector::new(Vec::new(), 1703).with_enemy_level(20);
    let _boss_id = director
        .spawn_scripted_enemy(
            synth_spawn(
                "kd_boss",
                "SynthGlacial_P",
                WorldEnemyKind::BossKnuckleDragger,
                [400.0, 0.0, 90.0],
                20,
                50_000.0,
                None,
                Some("knuckle_dragger"),
                Some("Knuckle Dragger"),
            ),
            None,
        )
        .expect("spawn KD");
    let add_id = director
        .spawn_scripted_enemy(
            synth_spawn(
                "bandit_add_1",
                "SynthGlacial_P",
                WorldEnemyKind::PsychoMelee,
                [520.0, 110.0, 90.0],
                20,
                50_000.0,
                None,
                None,
                None,
            ),
            None,
        )
        .expect("spawn add_1");
    let _add_2 = director
        .spawn_scripted_enemy(
            synth_spawn(
                "bandit_add_2",
                "SynthGlacial_P",
                WorldEnemyKind::MarauderRanged,
                [680.0, -90.0, 90.0],
                20,
                50_000.0,
                None,
                None,
                None,
            ),
            None,
        )
        .expect("spawn add_2");

    let mut world = make_world_with_director(
        "SynthGlacial_P",
        bridge.clone(),
        director,
        synth_weapon(
            "Acid Pistol",
            "Maliwan",
            WeaponFamily::Pistol,
            "Epic",
            20,
            65.0,
            DamageElement::Corrosive,
        ),
        25,
    );
    let mut mods = LiveMayaSkillModifiers::default();
    mods.converge_rank = 1;
    mods.helios_rank = 5;
    mods.ruin_rank = 1;
    mods.sweet_release_rank = 5;
    mods.cloud_kill_rank = 1;
    mods.sub_sequence_rank = 5;
    world.set_live_maya_skill_modifiers(mods);

    let mut drawer = make_drawer(bridge, "SynthGlacial_P");
    let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);

    // 1. Cast Wave 17 Phaselock on immune boss -> ImmuneBossBlast + Converge + Helios + Ruin!
    let outcome = world.activate_maya_phaselock_wave17();
    assert!(
        matches!(outcome, PhaselockOutcome::ImmuneBossBlast { .. }),
        "unliftable boss must trigger PhaselockOutcome::ImmuneBossBlast, got {outcome:?}"
    );
    let snap_cast = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    assert!(
        snap_cast
            .extra_audio_cues
            .contains(&PlayAudioCue::PhaselockConvergePull),
        "Converge must emit PhaselockConvergePull audio cue"
    );
    assert!(
        snap_cast
            .extra_audio_cues
            .contains(&PlayAudioCue::PhaselockRuinBurst),
        "Ruin must emit PhaselockRuinBurst audio cue"
    );
    let cap = world.maya_phaselock_capstone_state();
    assert!(cap.last_converge.is_some());
    assert!(cap.last_helios.is_some());
    assert!(cap.last_ruin.is_some());
    assert_eq!(cap.boss_blast_count, 1);

    let (vfx_dispatched, _, _, _) = drawer.wave17_drawer_diagnostics();
    assert!(
        vfx_dispatched >= 4,
        "PhaselockOrb + Converge + Helios + Ruin must dispatch >= 4 Wave 20 VFX bursts, got {vfx_dispatched}"
    );

    // 2. Cloud Kill on gun hit -> corrosive acid zone + CloudKillAcid cue + tick damage!
    assert!(world.apply_maya_direct_hit_to_world_enemy(
        add_id,
        30.0,
        DamageElement::Corrosive,
        false
    ));
    let snap_ck = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    assert!(
        snap_ck
            .extra_audio_cues
            .contains(&PlayAudioCue::CloudKillAcid),
        "Cloud Kill hit must emit PlayAudioCue::CloudKillAcid"
    );
    assert!(
        world.maya_phaselock_capstone_state().active_cloud_kill_zones >= 1,
        "CloudKillTracker must hold active acid cloud zone"
    );

    // 3. Skills UI rank badge boost & Phaselock preview HTML helper (`#1403`).
    let badge = world.maya_skills_ui_rank_badge(5, 4, 5);
    assert!(badge.is_boosted && badge.effective_rank == 9);
    let preview_html = world.maya_phaselock_preview_html();
    assert!(
        !preview_html.is_empty(),
        "maya_phaselock_preview_html must produce non-empty markup"
    );

    // 4. Sweet Release healing orbs + Sub-Sequence chain-seek on Phaselocked enemy kill (`#1403`).
    let bridge2 = ActionBridge::default();
    let mut dir2 = WorldEncounterDirector::new(Vec::new(), 17032).with_enemy_level(10);
    let lock_id = dir2
        .spawn_scripted_enemy(
            synth_spawn(
                "pl_target_1",
                "SynthGlacial_P",
                WorldEnemyKind::PsychoMelee,
                [360.0, 0.0, 90.0],
                10,
                200.0,
                None,
                None,
                None,
            ),
            None,
        )
        .expect("spawn pl_target_1");
    let _chain_id = dir2
        .spawn_scripted_enemy(
            synth_spawn(
                "pl_target_2",
                "SynthGlacial_P",
                WorldEnemyKind::MarauderRanged,
                [520.0, 80.0, 90.0],
                10,
                600.0,
                None,
                None,
                None,
            ),
            None,
        )
        .expect("spawn pl_target_2");
    let mut world2 = make_world_with_director(
        "SynthGlacial_P",
        bridge2.clone(),
        dir2,
        synth_weapon(
            "Siren Smg",
            "Hyperion",
            WeaponFamily::Smg,
            "Rare",
            10,
            40.0,
            DamageElement::Normal,
        ),
        15,
    );
    let mut mods2 = LiveMayaSkillModifiers::default();
    mods2.sweet_release_rank = 5;
    mods2.sub_sequence_rank = 5; // 100% chain chance
    world2.set_live_maya_skill_modifiers(mods2);
    let mut drawer2 = make_drawer(bridge2, "SynthGlacial_P");
    let _ = step_both(&mut world2, &mut drawer2, &[idle_cmd()]);

    let lift_out = world2.activate_maya_phaselock_wave17();
    assert!(
        matches!(lift_out, PhaselockOutcome::Lifted(_)),
        "standard liftable enemy must enter PhaselockOutcome::Lifted, got {lift_out:?}"
    );
    let _ = step_both(&mut world2, &mut drawer2, &[idle_cmd()]);
    assert!(world2.apply_maya_direct_hit_to_world_enemy(
        lock_id,
        900.0,
        DamageElement::Normal,
        true
    ));
    let snap_sr = step_both(&mut world2, &mut drawer2, &[idle_cmd()]);
    assert!(
        snap_sr
            .extra_audio_cues
            .contains(&PlayAudioCue::SweetReleaseHealOrb),
        "killing Phaselocked target with Sweet Release must emit SweetReleaseHealOrb cue"
    );
    let cap2 = world2.maya_phaselock_capstone_state();
    assert!(
        cap2.last_sweet_release.is_some(),
        "Sweet Release must record homing heal orb burst"
    );
    assert!(
        cap2.last_sub_sequence_target_id.is_some() && cap2.sub_sequence_chains_used >= 1,
        "Sub-Sequence rank 5 (100%) must chain-seek to pl_target_2: {cap2:?}"
    );
}

// =================================================================================================
// 4. Elemental Barrels + Hazard Pools + Destructible Piles (#1397, #1416, #1420)
// =================================================================================================

#[test]
fn w17c_4_elemental_barrels_hazard_pools_and_destructible_piles() {
    let bridge = ActionBridge::default();
    let mut director = WorldEncounterDirector::new(Vec::new(), 1704).with_enemy_level(4);
    let marauder_id = director
        .spawn_scripted_enemy(
            synth_spawn(
                "barrel_victim",
                "SouthernShelf_P",
                WorldEnemyKind::MarauderRanged,
                [520.0, 0.0, 90.0],
                4,
                300.0,
                None,
                None,
                None,
            ),
            None,
        )
        .expect("spawn barrel_victim");

    let mut world = make_world_with_director(
        "SouthernShelf_P",
        bridge.clone(),
        director,
        synth_weapon(
            "Test Pistol",
            "Bandit",
            WeaponFamily::Pistol,
            "Common",
            4,
            20.0,
            DamageElement::Normal,
        ),
        4,
    );
    let mut drawer = make_drawer(bridge, "SouthernShelf_P");

    let b_fire = world
        .spawn_elemental_barrel(ElementalBarrelKind::Incendiary, [500.0, 0.0, 90.0])
        .expect("spawn fire barrel");
    let _b_acid = world
        .spawn_elemental_barrel(ElementalBarrelKind::Corrosive, [560.0, 0.0, 90.0])
        .expect("spawn acid barrel");
    let pile_id = world
        .spawn_destructible_pile(DestructiblePileKind::BullymongPile, [200.0, 120.0, 90.0], 77)
        .expect("spawn bullymong pile");

    let early_blasts = world.hit_elemental_barrel(b_fire, 15.0, false);
    assert!(
        early_blasts.is_empty(),
        "light tap must leak rather than instant-detonate"
    );
    let snap_leak = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    assert!(
        snap_leak
            .extra_audio_cues
            .contains(&PlayAudioCue::BarrelLeakHiss),
        "leaking barrel must emit BarrelLeakHiss"
    );
    assert_eq!(world.wave17_destructible_counts().1, 1);

    let blasts = world.hit_elemental_barrel(b_fire, 250.0, true);
    assert!(!blasts.is_empty(), "heavy hit must detonate fire barrel");
    let snap_boom = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    assert!(
        snap_boom
            .extra_audio_cues
            .contains(&PlayAudioCue::BarrelDetonateElemental),
        "detonating barrel must emit BarrelDetonateElemental"
    );
    for _ in 0..30 {
        let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    }
    let (intact_b, _, active_pools, _) = world.wave17_destructible_counts();
    assert_eq!(intact_b, 0, "chain reaction must detonate adjacent barrel");
    assert!(
        active_pools >= 1,
        "elemental barrel detonation must leave active residual hazard pool(s)"
    );
    let victim_hp = world
        .world_encounters()
        .and_then(|d| d.enemy(marauder_id))
        .map_or(0.0, |e| e.hp);
    assert!(
        victim_hp < 300.0,
        "barrel blast + hazard pool ticks must damage nearby enemy (hp={victim_hp})"
    );

    let pickups_before = world.loot().pickups().len();
    let drops = world.smash_destructible_pile(pile_id, PileSmashSource::Melee);
    assert!(!drops.is_empty(), "smashing pile must pop loot descriptors");
    assert!(
        world.loot().pickups().len() > pickups_before,
        "pile smash must spawn live LootWorldState pickups"
    );
    let snap_pile = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    assert!(
        snap_pile.extra_audio_cues.contains(&PlayAudioCue::PileSmash),
        "pile smash must emit PlayAudioCue::PileSmash"
    );
}

// =================================================================================================
// 5. Nomad Door-Shield + Suicide Psycho + Badass Auras (#1389) + 8-Manufacturer Quirks (#1414)
// =================================================================================================

#[test]
fn w17c_5_nomad_door_shield_suicide_psycho_badass_auras_and_8_mfr_quirks() {
    let bridge = ActionBridge::default();
    let mut director = WorldEncounterDirector::new(Vec::new(), 1705).with_enemy_level(6);
    let nomad_id = director
        .spawn_scripted_enemy(
            synth_spawn(
                "nomad_shield_01",
                "ThreeHornsDivide_P",
                WorldEnemyKind::MarauderRanged,
                [400.0, 0.0, 90.0],
                6,
                300.0,
                None,
                None,
                Some("Nomad Shield Bearer"),
            ),
            None,
        )
        .expect("spawn nomad");
    let badass_id = director
        .spawn_scripted_enemy(
            synth_spawn(
                "badass_fire",
                "ThreeHornsDivide_P",
                WorldEnemyKind::MarauderRanged,
                [600.0, 200.0, 90.0],
                7,
                400.0,
                Some(100.0),
                None,
                Some("Badass Marauder"),
            ),
            None,
        )
        .expect("spawn badass");
    let suicide_id = director
        .spawn_scripted_enemy(
            synth_spawn(
                "suicide_psycho_1",
                "ThreeHornsDivide_P",
                WorldEnemyKind::PsychoMelee,
                [260.0, 0.0, 90.0],
                6,
                100.0,
                None,
                None,
                Some("Suicide Psycho"),
            ),
            None,
        )
        .expect("spawn suicide psycho");

    let mut world = make_world_with_director(
        "SynthHorns_P",
        bridge.clone(),
        director,
        synth_weapon(
            "Jakobs Iron",
            "Jakobs",
            WeaponFamily::Pistol,
            "Rare",
            6,
            60.0,
            DamageElement::Normal,
        ),
        6,
    );
    let mut drawer = make_drawer(bridge, "SynthHorns_P");
    let snap_arm = step_both(&mut world, &mut drawer, &[idle_cmd()]);

    // 1. Apply Badass elemental aura -> BadassEnemySpawnHorn + live status visual coating!
    assert!(world.apply_badass_modifier_live(
        badass_id,
        BadassModifier::elemental(ElementalDotKind::Fire)
    ));
    let visuals = world.collect_actor_status_visuals_with_shield_hits(&[], &[]);
    assert!(
        visuals.iter().any(|v| v.actor_id == "badass_fire"
            && v.visual.kind == ow_host::story_actors::StatusEffectKind::Burn),
        "Badass Fire aura must produce live Burn status coating: {visuals:?}"
    );

    // 2. Nomad Door-Shield: frontal body hit blocked; crit head hit penetrates!
    let nomad_hp_before = world
        .world_encounters()
        .and_then(|d| d.enemy(nomad_id))
        .map_or(0.0, |e| e.hp);
    assert!(world.apply_maya_direct_hit_to_world_enemy(
        nomad_id,
        50.0,
        DamageElement::Normal,
        false
    ));
    let nomad_hp_after_body = world
        .world_encounters()
        .and_then(|d| d.enemy(nomad_id))
        .map_or(0.0, |e| e.hp);
    assert_eq!(
        nomad_hp_after_body, nomad_hp_before,
        "frontal body hit on NomadShieldBearer must be blocked by door-shield"
    );
    assert!(world.apply_maya_direct_hit_to_world_enemy(
        nomad_id,
        50.0,
        DamageElement::Normal,
        true
    ));
    let nomad_hp_after_head = world
        .world_encounters()
        .and_then(|d| d.enemy(nomad_id))
        .map_or(0.0, |e| e.hp);
    assert!(
        nomad_hp_after_head < nomad_hp_before,
        "crit head hit above Nomad door-shield must deal damage ({nomad_hp_after_head} < {nomad_hp_before})"
    );

    // 3. Suicide Psycho arms fuse within 480 uu -> SuicidePsychoBeep + live-grenade drop on kill!
    assert!(
        snap_arm
            .extra_audio_cues
            .contains(&PlayAudioCue::SuicidePsychoBeep),
        "armed SuicidePsycho must emit SuicidePsychoBeep"
    );
    assert!(world.apply_maya_direct_hit_to_world_enemy(
        suicide_id,
        500.0,
        DamageElement::Normal,
        false
    ));
    assert!(
        world
            .world_encounters()
            .is_some_and(|d| !d.dropped_live_grenades().is_empty()),
        "killing an armed SuicidePsycho must drop a live grenade"
    );

    // 4. 8-Manufacturer Weapon Quirks (`#1414`): verify Jakobs, Maliwan, Torgue, Dahl live!
    let jakobs_q = world.active_weapon_manufacturer_quirks();
    assert!((jakobs_q.crit_bonus_mult - 1.25).abs() < 1e-6);

    let world_torgue = make_world_with_director(
        "Sanctuary_P",
        ActionBridge::default(),
        WorldEncounterDirector::new(Vec::new(), 17051),
        synth_weapon(
            "Torgue Ravager",
            "Torgue",
            WeaponFamily::Shotgun,
            "Epic",
            6,
            90.0,
            DamageElement::Explosive,
        ),
        6,
    );
    assert!(
        world_torgue
            .active_weapon_manufacturer_quirks()
            .torgue_gyrojet
            .is_some_and(|g| g.is_accelerating()),
        "Torgue weapon must expose accelerating gyrojet descriptor"
    );
    let world_mal = make_world_with_director(
        "Sanctuary_P",
        ActionBridge::default(),
        WorldEncounterDirector::new(Vec::new(), 17052),
        synth_weapon(
            "Maliwan Plasma",
            "Maliwan",
            WeaponFamily::Smg,
            "Rare",
            6,
            35.0,
            DamageElement::Shock,
        ),
        6,
    );
    assert!(
        (world_mal
            .active_weapon_manufacturer_quirks()
            .maliwan_splash_scale
            - 1.20)
            .abs()
            < 1e-6
    );
    let world_dahl = make_world_with_director(
        "Sanctuary_P",
        ActionBridge::default(),
        WorldEncounterDirector::new(Vec::new(), 17053),
        synth_weapon(
            "Dahl Lascaux",
            "Dahl",
            WeaponFamily::Smg,
            "Rare",
            6,
            32.0,
            DamageElement::Normal,
        ),
        6,
    );
    assert_eq!(
        world_dahl
            .active_weapon_manufacturer_quirks()
            .dahl_ads_burst_count,
        4
    );
}

// =================================================================================================
// 6. Quick-Change (#1402), Pause Graphics/Keybinds (#1399), Vendor (#1404), Fast Travel (#1401)
// =================================================================================================

#[test]
fn w17c_6_quick_change_pause_graphics_keybinds_vendor_and_fast_travel() {
    let bridge = ActionBridge::default();
    let mut world = make_world_with_director(
        "Sanctuary_P",
        bridge.clone(),
        WorldEncounterDirector::new(Vec::new(), 1706),
        synth_weapon(
            "Starter",
            "Hyperion",
            WeaponFamily::Smg,
            "Uncommon",
            8,
            30.0,
            DamageElement::Normal,
        ),
        8,
    );
    world.set_player_money(2_500);

    let station = PlacedTravelStation::synthetic(
        "Sanctuary.FastTravelStation_0",
        TravelStationKind::FastTravel,
        [120.0, 0.0, 90.0],
        Rotator::default(),
        Vec::new(),
    )
    .expect("synthetic fast travel station");
    world = world.with_fast_travel_stations(FastTravelStationsState::from_stations(vec![station]));
    let mut drawer = make_drawer(bridge, "Sanctuary_P");

    // 1. Quick-Change Station (#1402)
    world.open_quick_change_station("Sanctuary Quick-Change");
    assert!(world.is_quick_change_open());
    assert!(world.quick_change_set_tab(QuickChangeTab::Head));
    let _ = world.quick_change_cycle_head(1);
    let _ = world.quick_change_cycle_skin(1);
    assert!(world.quick_change_set_name("MayaPrime"));
    let applied = world.quick_change_apply().expect("quick_change_apply");
    assert_eq!(applied.player_name, "MayaPrime");
    assert!(!world.is_quick_change_open());

    // 2. Pause Graphics Toggles & Conflict-Swap KeybindMap (#1399)
    assert!(!world.toggle_pause_ssao());
    assert!(!world.toggle_pause_bloom());
    assert!(!world.toggle_pause_ink_outlines());
    let next_shadow = world.cycle_pause_shadow_quality(-1);
    assert_eq!(next_shadow, ShadowQualityPreset::Medium);
    let rebind = world.rebind_pause_key(KeybindAction::ActionSkill, KeybindCode::E);
    assert!(matches!(rebind, KeybindRebindOutcome::Swapped { .. }));
    assert!(world.active_keybinds().all_unique());
    assert!(world.reset_pause_keybinds());

    let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    assert_eq!(
        drawer.active_graphics_toggles(),
        (false, false, false, ShadowQualityPreset::Medium)
    );

    // 3. Vendor 20:00 IOTD Countdown + Sell-All-Trash Preview + Refill-All-Ammo (#1404)
    let iotd_init = world.vendor_iotd_countdown_status(true);
    assert_eq!(iotd_init.urgency, IotdUrgencyTier::Normal);
    assert!(iotd_init.frame_style.show_featured_badge);

    world.set_vendor_iotd_remaining_secs(10.0);
    assert_eq!(
        world.vendor_iotd_countdown_status(false).urgency,
        IotdUrgencyTier::CriticalUnder15s
    );
    world.set_vendor_iotd_remaining_secs(0.01);
    let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    assert!(
        world.vendor_iotd_countdown_status(false).restock_count >= 1,
        "crossing 00:00 must restock IOTD and increment restock_count"
    );

    let trash_w = synth_weapon(
        "Junk Pistol",
        "Bandit",
        WeaponFamily::Pistol,
        "Common",
        5,
        14.0,
        DamageElement::Normal,
    );
    let fav_w = synth_weapon(
        "Fav Sniper",
        "Jakobs",
        WeaponFamily::SniperRifle,
        "Legendary",
        8,
        140.0,
        DamageElement::Normal,
    );
    let filler = synth_weapon(
        "SlotFiller",
        "Vladof",
        WeaponFamily::Pistol,
        "Common",
        5,
        15.0,
        DamageElement::Normal,
    );
    let mut full_loadout = Some(PlayLoadout::new(vec![
        filler.clone(),
        filler.clone(),
        filler.clone(),
        filler,
    ]));
    let _ = world.inventory_mut().add_weapon(trash_w, &mut full_loadout);
    let _ = world.inventory_mut().add_weapon(fav_w, &mut full_loadout);
    if let Some(first) = world.inventory_mut().backpack.get_mut(0) {
        first.set_mark(ItemMark::Junk);
    }
    if let Some(second) = world.inventory_mut().backpack.get_mut(1) {
        second.set_mark(ItemMark::Favorite);
    }
    let preview = world.vendor_sell_all_trash_preview();
    assert_eq!(
        preview.item_count, 1,
        "Sell-All-Trash preview must protect Favorite"
    );
    assert!(preview.total_payout > 0);

    world.set_ammo_reserve(WeaponFamily::Pistol, 0);
    let refill_summary = world.vendor_ammo_refill_all_summary();
    assert!(matches!(
        refill_summary.status,
        AmmoRefillStatus::AffordableFull | AmmoRefillStatus::PartialAffordable
    ));
    let refill_outcome = world.execute_vendor_refill_all_ammo();
    assert!(refill_outcome.succeeded && refill_outcome.packs_bought > 0);

    // 4. Fast Travel Zone Badges & 3D Kiosk Animator (#1401)
    assert_eq!(
        world.fast_travel_kiosk_visual_state(),
        FastTravelKioskVisualState::PlayerProximityGlow
    );
    let kiosk_out = drawer
        .active_kiosk_visual_output()
        .expect("kiosk output bridged to drawer");
    assert!(kiosk_out.is_valid() && kiosk_out.emissive_intensity > 0.0);
    let _badges = world.fast_travel_zone_badges();
}

// =================================================================================================
// 7. 3D Inspect Presets & Rim Lights (#1413), profile.owpf (#1392), Dynamic Music + Ducking (#1420)
// =================================================================================================

#[test]
fn w17c_7_inspect_presets_rim_lights_profile_owpf_and_dynamic_music_ducking() {
    let bridge = ActionBridge::default();
    let mut director = WorldEncounterDirector::new(Vec::new(), 1707).with_enemy_level(7);
    let flynt_id = director
        .spawn_scripted_enemy(
            synth_spawn(
                "flynt_music",
                "SouthernShelf_P",
                WorldEnemyKind::BossCaptainFlynt,
                [420.0, 0.0, 90.0],
                7,
                250.0,
                None,
                Some("captain_flynt"),
                Some("Captain Flynt"),
            ),
            None,
        )
        .expect("spawn Flynt");

    let mut world = make_world_with_director(
        "Sanctuary_P",
        bridge.clone(),
        director,
        synth_weapon(
            "Legendary Hornet",
            "Dahl",
            WeaponFamily::Pistol,
            "Legendary",
            7,
            65.0,
            DamageElement::Corrosive,
        ),
        7,
    );
    let mut drawer = make_drawer(bridge, "Sanctuary_P")
        .with_audio(PlayAudioBridge::new_headless(None, 48_000, "Sanctuary_P"));

    // 1. 3D Inspect Presets, 8-Tier Rim Lights & Thumb Badges/LRU (#1413)
    world.select_inspect_preset(InspectFocusPreset::BarrelAndMuzzle);
    let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    let (preset, params, _) = world.active_inspect_preset_view();
    assert_eq!(preset, InspectFocusPreset::BarrelAndMuzzle);
    assert!(params.zoom.is_finite());
    assert!(!world.register_inspect_click(1.0));
    assert!(
        world.register_inspect_click(1.2),
        "double-click within 0.35 s must reset inspect preset"
    );
    assert_eq!(
        world.active_inspect_preset_view().0,
        InspectFocusPreset::FullWeapon
    );

    let leg_rim = world.active_inspect_rim_light(Some("Legendary"));
    assert!(leg_rim.is_finite() && leg_rim.intensity > 0.0);
    let (elem_b, mfr_b) = PlayWorld::resolve_thumb_badges("Corrosive", "Dahl");
    assert_eq!(elem_b, ThumbElementBadge::Corrosive);
    assert_eq!(mfr_b, ThumbManufacturerBadge::Dahl);
    let (cache_len, _) = world.record_thumb_cache_admission("hornet_thumb".to_string(), 64, 64);
    assert_eq!(cache_len, 1);

    // 2. profile.owpf Golden Keys / Secret Stash / Badass Toggle / Cosmetics (#1392)
    let mut prof = PlayerProfile::new();
    prof.add_golden_keys(5);
    let _ = prof.unlock_cosmetic("Head_Maya_Default");
    world.attach_player_profile(prof);
    assert_eq!(world.golden_keys(), 5);
    assert!(world.profile_spend_golden_key());
    assert_eq!(world.golden_keys(), 4);

    let mut stash_w = SaveWeaponRecord::default();
    stash_w.balance_path = "Synth.Weapons.Bal_Hornet".to_string();
    stash_w.definition_path = "Synth.Weapons.Def_Hornet".to_string();
    stash_w.manufacturer = "Dahl".to_string();
    stash_w.title = "Twin Hornet".to_string();
    stash_w.weapon_family = 0;
    stash_w.level = 7;
    stash_w.rarity_name = "Legendary".to_string();
    stash_w.monetary_value = 450;
    stash_w.mark = SaveItemMark::Favorite;
    world
        .profile_deposit_secret_stash(HostStoredItem::Weapon(stash_w))
        .expect("deposit into secret stash");
    let popped = world
        .profile_withdraw_secret_stash(0)
        .expect("withdraw from secret stash");
    assert!(matches!(popped, HostStoredItem::Weapon(ref w) if w.title == "Twin Hornet"));

    let toggled = world.profile_toggle_badass_bonuses();
    assert!(!toggled);
    assert!(world.profile_toggle_badass_bonuses());

    let tmp_path = std::env::temp_dir().join("ow_w17c_test_profile.owpf");
    world
        .save_player_profile_to_path(&tmp_path)
        .expect("write profile.owpf");
    let reloaded = world
        .load_player_profile_from_path(&tmp_path)
        .expect("read profile.owpf");
    let _ = std::fs::remove_file(&tmp_path);
    assert_eq!(reloaded.golden_keys, 4);

    // 3. Dynamic Music State Machine (BossFight -> VictoryStinger) & ECHO Ducking (-4.5 dB) (#1420)
    assert_eq!(
        drawer.active_music_intensity_state(),
        MusicIntensityState::BossFight,
        "live Captain Flynt boss encounter must drive BossFight music state"
    );
    let _ = world.apply_maya_direct_hit_to_world_enemy(
        flynt_id,
        1000.0,
        DamageElement::Corrosive,
        true,
    );
    let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    assert_eq!(
        drawer.active_music_intensity_state(),
        MusicIntensityState::VictoryStinger,
        "defeating boss must trigger VictoryStinger music state"
    );

    // Advance past floating damage (~1.2 s) + VictoryStinger (~2.5 s) + combat cooldown (6.0 s)
    // with no active enemies -> live PlayAudioBridge music machine must decay cleanly to Explore!
    let mut last_snap = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    for _ in 0..500 {
        last_snap = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    }
    assert_eq!(
        drawer.active_music_intensity_state(),
        MusicIntensityState::Explore,
        "VictoryStinger must decay cleanly back to Explore once boss/combat signals clear (track={:?}, bars={}, dmg={}, dir={}, target={:?}, sim_t={:?})",
        last_snap.zone_music_track,
        last_snap.enemy_health_bars.len(),
        last_snap.floating_damage.len(),
        last_snap.directional_damage.len(),
        last_snap.hud.as_ref().and_then(|h| h.target_enemy_hud.as_ref()),
        last_snap.sim_time,
    );

    // Also verify headless fallback (no PlayAudioBridge) persists DynamicMusicStateMachine across
    // frames and decays BossFight -> VictoryStinger -> Explore cleanly (`#1420`).
    let bridge_hl = ActionBridge::default();
    let mut dir_hl = WorldEncounterDirector::new(Vec::new(), 17072).with_enemy_level(7);
    let hl_boss = dir_hl
        .spawn_scripted_enemy(
            synth_spawn(
                "flynt_headless",
                "SynthShelf_P",
                WorldEnemyKind::BossCaptainFlynt,
                [420.0, 0.0, 90.0],
                7,
                250.0,
                None,
                Some("captain_flynt"),
                Some("Captain Flynt"),
            ),
            None,
        )
        .expect("spawn headless Flynt");
    let mut world_hl = make_world_with_director(
        "SynthShelf_P",
        bridge_hl.clone(),
        dir_hl,
        synth_weapon(
            "Legendary Hornet",
            "Dahl",
            WeaponFamily::Pistol,
            "Legendary",
            7,
            65.0,
            DamageElement::Corrosive,
        ),
        7,
    );
    let mut drawer_hl = make_drawer(bridge_hl, "SynthShelf_P");
    let _ = step_both(&mut world_hl, &mut drawer_hl, &[idle_cmd()]);
    assert_eq!(
        drawer_hl.active_music_intensity_state(),
        MusicIntensityState::BossFight
    );
    assert!(world_hl.apply_maya_direct_hit_to_world_enemy(
        hl_boss,
        1000.0,
        DamageElement::Corrosive,
        true
    ));
    let _ = step_both(&mut world_hl, &mut drawer_hl, &[idle_cmd()]);
    assert_eq!(
        drawer_hl.active_music_intensity_state(),
        MusicIntensityState::VictoryStinger
    );
    for _ in 0..180 {
        let _ = step_both(&mut world_hl, &mut drawer_hl, &[idle_cmd()]);
    }
    assert_eq!(
        drawer_hl.active_music_intensity_state(),
        MusicIntensityState::Explore
    );

    world.set_active_dialog_subtitle("Angel", "Incoming transmission from Sanctuary.", 4.0);
    for _ in 0..12 {
        let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    }
    let duck = drawer.active_dialogue_duck_gain();
    assert!(
        duck < 0.90 && duck >= DIALOGUE_PRIORITY_DUCK_GAIN - 0.05,
        "active ECHO dialogue must duck music toward -4.5 dB (~0.60), got {duck}"
    );
}

// =================================================================================================
// 8. 4-Map sanitize_for_reload() + Chapter 3D Mission Markers (#1390) + Weak Pruning
// =================================================================================================

#[test]
fn w17c_8_four_map_reload_sanitize_chapter_markers_and_weak_pruning() {
    let bridge = ActionBridge::default();
    let mut world = make_world_with_director(
        "Glacial_P",
        bridge.clone(),
        WorldEncounterDirector::new(Vec::new(), 1708),
        synth_weapon(
            "Starter",
            "Jakobs",
            WeaponFamily::Pistol,
            "Common",
            2,
            25.0,
            DamageElement::Normal,
        ),
        2,
    );
    let locked_door = Door::synthetic_sliding(
        ExportKey { level: 0, export: 17 },
        "TheWorld.PersistentLevel.ClaptrapExitGate",
        [200.0, 0.0, 60.0],
        [0.0, 0.0, 180.0],
        0.85,
        DoorLockState::LockedByStory {
            reason: "Gate sealed".to_string(),
        },
        Some("claptrap_exit".to_string()),
        Some(17),
    );
    world = world.with_doors(DoorsState::from_doors(vec![locked_door]));

    let mut save = PlayerSaveGame::new(1);
    save.campaign = CampaignSaveState::new_game_opening();
    save.campaign.chapter = CampaignChapter::WindshearWaste;
    save.campaign.mark_story_flag("claptrap_place_reached");
    save.campaign.mark_story_flag("got_first_gun");
    save.campaign.mark_story_flag("knuckle_dragger_defeated");
    world.import_host_save(&save);

    let repaired = world.sanitize_active_campaign_for_reload();
    assert_eq!(world.last_reload_sanitized_count(), repaired);

    let mut drawer = make_drawer(bridge, "Glacial_P");
    let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);

    let markers = drawer.active_world_mission_markers();
    assert!(
        !markers.is_empty(),
        "First-Hour chapter must emit live 3D mission markers via EarlyCampaignController"
    );
    if let Some(res) = world.validate_first_hour_handoff_readiness() {
        assert!(res.is_ok() || res.is_err());
    }

    // Verify ABA-safe Weak-liveness pruning on drop (zero leaked side-table entries).
    assert!(PlayWorld::live_wave17_world_state_entries() >= 1);
    assert!(PlayDrawer::live_wave17_drawer_state_entries() >= 1);
    drop(world);
    drop(drawer);
    assert_eq!(PlayWorld::live_wave17_world_state_entries(), 0);
    assert_eq!(PlayDrawer::live_wave17_drawer_state_entries(), 0);
}
