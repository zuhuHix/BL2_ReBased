//! Wave 14C + 15C Mega Live Integration Glue E2E Verification Suite.
//!
//! Proves all Wave 14, 15 & 15B standalone systems are wired 100% live into `--play`
//! (`PlayWorld` -> `ActionBridge` -> `PlayDrawer` -> `VfxState` / `OverlayRenderer` /
//! `Bl2HudDriver` / `PlayAudioBridge` / `AmbientVfxState` / `DoorsState`) using exclusively
//! synthetic fixtures (`AGENTS.md` Rule 9). All host tunings remain explicitly labeled
//! **`UNVERIFIED`** (`AGENTS.md` Rule 7).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_assets::scene::ExportKey;
use ow_assets::sound_volumes::{
    MapSoundscapeExtraction, SoundVolumeOcclusion, WwiseSoundVolumeZone,
};
use ow_core::fmt::fmt_f;
use ow_core::units::Rotator;
use ow_host::ai::{ElementalDotKind, ScriptedEnemySpawn, WorldEncounterDirector, WorldEnemyKind};
use ow_host::ambient_vfx::AmbientVfxState;
use ow_host::audio::cues::{PlayAudioBridge, PlayAudioCue};
use ow_host::doors::{Door, DoorLockState, DoorsState};
use ow_host::frame::Mat4;
use ow_host::hud_movie::Bl2HudDriver;
use ow_host::inventory::{GearItem, GearSlotKind, GearStatRow, InventoryState, RolledStarterGear};
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::loot::{BossSpecialTrait, DedicatedRarityBadge, FirstHourBossId};
use ow_host::movement::{Brush, CollisionWorld, FootSide, MovementParams, Mover};
use ow_host::overlay::{OverlayRenderer, WorldMissionMarkerKind};
use ow_host::play::{ActionBridge, PlayDrawReport, PlayDrawer, PlayStats, PlayWorld};
use ow_host::render::Drawer;
use ow_host::sanctuary_slice::{
    GoldenChestPhase, MOXXI_BAD_TOUCH_ITEM_TAG, MOXXI_GOOD_TOUCH_ITEM_TAG, MoxxiTipAmount,
    SanctuaryFireMissionState,
};
use ow_host::sim::{HostCommand, PlayActions, PlayInput, Simulation};
use ow_host::titlecard_textures::BossTitleCardPhase;
use ow_host::ui::RuffleMoviePlayer;
use ow_host::weapon::WeaponStats;
use ow_host::weapon_firing_data::{DamageElement, WeaponFiringProfile};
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

fn ledge_floor_world() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush(
        [-2000.0, -2000.0, -64.0],
        [100.0, 2000.0, 0.0],
        1,
    )])
}

fn synth_weapon(
    name: &str,
    manufacturer: &str,
    family: WeaponFamily,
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
    stats.firing_profile = profile;
    LoadoutSlot::new(
        name,
        manufacturer,
        family,
        "Rare",
        level,
        stats,
        GestaltParts::default(),
    )
}

fn synth_shield(id: u64, title: &str, capacity: f32, extra_stats: Vec<GearStatRow>) -> GearItem {
    let mut rows = vec![
        GearStatRow::new(
            "capacity",
            "Capacity",
            capacity,
            fmt_f(f64::from(capacity), 0),
            0,
            Some(true),
        ),
        GearStatRow::new("rechargerate", "Recharge Rate", 40.0, "40", 0, Some(true)),
        GearStatRow::new("rechargedelay", "Recharge Delay", 3.5, "3.50", 2, Some(false)),
    ];
    rows.extend(extra_stats);
    GearItem::new(
        id,
        GearSlotKind::Shield,
        title,
        "Vladof",
        "Rare",
        8,
        150,
        rows,
        None,
    )
}

fn synth_inventory_with_shield(level: u32, shield: Option<GearItem>) -> InventoryState {
    let mut inv = InventoryState::new();
    inv.capacity = 16;
    inv.apply_rolled_gear(RolledStarterGear::fallback_starter(level));
    inv.backpack.clear();
    if let Some(sh) = shield {
        inv.equipped_gear[GearSlotKind::Shield.index()] = Some(sh);
    }
    inv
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

fn synthetic_vp() -> Mat4 {
    Mat4 {
        cols: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 1.0],
            [0.0, 0.0, 0.0, 0.0],
        ],
    }
}

fn build_minimal_swf() -> Vec<u8> {
    let header = Header {
        compression: Compression::None,
        version: 8,
        stage_size: Rectangle {
            x_min: Twips::from_pixels(0.0),
            x_max: Twips::from_pixels(1280.0),
            y_min: Twips::from_pixels(0.0),
            y_max: Twips::from_pixels(720.0),
        },
        frame_rate: Fixed8::from_f32(30.0),
        num_frames: 1,
    };
    let tags = [Tag::FileAttributes(FileAttributes::empty()), Tag::ShowFrame];
    let mut bytes = Vec::new();
    swf::write_swf(&header, &tags, &mut bytes).expect("synthetic SWF write");
    bytes
}

fn synth_soundscape() -> MapSoundscapeExtraction {
    let exterior = WwiseSoundVolumeZone {
        level: "SouthernShelf_Audio".into(),
        actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_Exterior".into(),
        name: "WwiseSoundVolume_Exterior".into(),
        location: [0.0, 0.0, 0.0],
        midpoint_uu: [0.0, 0.0, 0.0],
        radius_uu: 8_000.0,
        bounds_min: None,
        bounds_max: None,
        convex_hulls: Vec::new(),
        ambient_sound_event: Some("Ak_Play_Map_Southern_Shelf_Wind".into()),
        ambient_sound_event_path: None,
        reverb_effect: None,
        effect_sound_bank: None,
        auto_play: true,
        occluded_volumes: Vec::new(),
        suppressed_environments: Vec::new(),
    };
    let shack = WwiseSoundVolumeZone {
        level: "SouthernShelf_Audio".into(),
        actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_Shack".into(),
        name: "WwiseSoundVolume_Shack".into(),
        location: [0.0, 0.0, 90.0],
        midpoint_uu: [0.0, 0.0, 90.0],
        radius_uu: 300.0,
        bounds_min: None,
        bounds_max: None,
        convex_hulls: Vec::new(),
        ambient_sound_event: Some("Ak_Play_Interior_Shack".into()),
        ambient_sound_event_path: None,
        reverb_effect: Some("Reverb_Small_Room".into()),
        effect_sound_bank: None,
        auto_play: true,
        occluded_volumes: vec![SoundVolumeOcclusion {
            sound_volume_path: Some(exterior.actor_path.clone()),
            max_occlusion: 0.80,
            fade_distance: 120.0,
            fade_in: true,
            external_fade: false,
        }],
        suppressed_environments: Vec::new(),
    };
    MapSoundscapeExtraction {
        replicated_ambient_sounds: Vec::new(),
        sound_volumes: vec![exterior, shack],
    }
}

// ------------------------------------------------------------------------------------------------
// 1. Sanctuary Living World (#1379): Moxxi Tip Jar, Slot Machine, Golden Chest, Michael Mamaril,
//    and NPC Proximity Chatter live in `Sanctuary_P`
// ------------------------------------------------------------------------------------------------

#[test]
fn sanctuary_living_world_moxxi_slots_golden_chest_michael_and_chatter_live() {
    let bridge = ActionBridge::default();
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mover = Mover::spawn(MovementParams::maya(), [-620.0, 240.0, 90.0], Rotator::new(0, 0, 0));
    let mut world = PlayWorld::new(flat_floor_world(), mover, None, stats)
        .with_map_name("Sanctuary_P")
        .with_money(50_000)
        .with_action_bridge(bridge.clone());
    world.set_golden_keys(2);

    let mut drawer = make_drawer(bridge, "Sanctuary_P").with_audio(PlayAudioBridge::new_headless(
        None,
        48_000,
        "Sanctuary_P",
    ));

    // Step once near Marcus fallback anchor (-620, 240, 64) -> NPC chatter triggers proximity greeting!
    let snap0 = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    assert!(
        world.last_sanctuary_chatter_line().is_some(),
        "expected NPC proximity chatter greeting in Sanctuary_P"
    );
    assert!(snap0.dialog_subtitle.is_some(), "expected subtitle banner for proximity greeting");

    // 1a. Moxxi Tip Jar: tip $1000 x 10 -> Bad Touch Corrosive SMG + MoxxiTipChime + HUD toast!
    let mut bad_touch_awarded = false;
    for _ in 0..10 {
        let res = world.try_tip_moxxi_jar(MoxxiTipAmount::Large);
        assert!(res.accepted);
        if let Some(rw) = res.reward {
            assert_eq!(rw.item_tag, MOXXI_BAD_TOUCH_ITEM_TAG);
            assert!(rw.is_bad_touch);
            bad_touch_awarded = true;
        }
    }
    assert!(bad_touch_awarded, "expected Bad Touch SMG at $10,000 milestone");

    // Tip another $2,000 -> repeatable Good Touch Incendiary SMG!
    let _ = world.try_tip_moxxi_jar(MoxxiTipAmount::Large);
    let good_res = world.try_tip_moxxi_jar(MoxxiTipAmount::Large);
    let good_spec = good_res.reward.expect("expected Good Touch SMG");
    assert_eq!(good_spec.item_tag, MOXXI_GOOD_TOUCH_ITEM_TAG);
    assert!(!good_spec.is_bad_touch);

    let snap_tip = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    assert!(
        snap_tip.extra_audio_cues.contains(&PlayAudioCue::MoxxiTipChime),
        "expected PlayAudioCue::MoxxiTipChime"
    );

    // 1b. Slot Machine: pull -> locks -> emits SlotMachineSpin -> completes spin & payout!
    let pull = world.try_pull_slot_machine().expect("slot machine pull");
    assert!(pull.cost_paid > 0);
    assert!(world.sanctuary_slot_machine_status().1);
    let snap_spin = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    assert!(
        snap_spin.extra_audio_cues.contains(&PlayAudioCue::SlotMachineSpin),
        "expected PlayAudioCue::SlotMachineSpin"
    );

    // Advance past spin + payout + cooldown (~3.5s = 220 ticks) so machine completes & unlocks.
    for _ in 0..220 {
        let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    }
    assert!(!world.sanctuary_slot_machine_status().1);

    // 1c. Golden Chest: spend 1 key -> GoldenChestOpen -> lid opens -> guaranteed Purple/E-Tech pair!
    let pair = world.try_open_golden_chest().expect("golden chest open");
    assert_eq!(world.golden_keys(), 1);
    assert_eq!(pair.slot_a.level, pair.slot_b.level);
    let snap_chest = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    assert!(
        snap_chest.extra_audio_cues.contains(&PlayAudioCue::GoldenChestOpen),
        "expected PlayAudioCue::GoldenChestOpen"
    );

    // Step past GOLDEN_CHEST_OPENING_SEC (1.0 s) so lid opens and spawns both items.
    for _ in 0..70 {
        let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    }
    let (chest_opens, chest_phase) = world.sanctuary_golden_chest_status();
    assert_eq!(chest_opens, 1);
    assert!(matches!(
        chest_phase,
        GoldenChestPhase::Open { .. } | GoldenChestPhase::Closing { .. }
    ));

    // 1d. Michael Mamaril: force-spawn at spot 3 -> claim Blue+ weapon gift once!
    let spot = world
        .force_spawn_michael_mamaril_at_spot(3)
        .expect("spot 3 valid");
    assert_eq!(spot.spot_index, 3);
    let gift = world
        .try_claim_michael_mamaril_gift()
        .expect("first gift should succeed");
    assert!(gift.rarity_tier >= 3);
    assert!(
        world.try_claim_michael_mamaril_gift().is_none(),
        "second gift in same visit must be rejected"
    );

    let (_tipped, bad_awarded, good_count) = world.sanctuary_moxxi_status();
    assert!(bad_awarded);
    assert_eq!(good_count, 1);
    assert!(world.sanctuary_michael_mamaril_status().1);
    let status_line = world.sanctuary_hub_status_line();
    assert!(status_line.contains("Keys: 1"));
    assert!(status_line.contains("Good Touch"));
    assert!(status_line.contains("Michael: Gifted"));
}

// ------------------------------------------------------------------------------------------------
// 2. 3D World-Space Mission Markers (#1376): Live Extraction -> Bridge -> OverlayRenderer +
//    Bl2HudDriver::sync_world_mission_markers
// ------------------------------------------------------------------------------------------------

#[test]
fn world_space_3d_mission_markers_live_bridge_overlay_and_scaleform_sync() {
    let bridge = ActionBridge::default();
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 90.0], Rotator::new(0, 0, 0));
    let mut world = PlayWorld::new(flat_floor_world(), mover, None, stats)
        .with_map_name("Sanctuary_P")
        .with_sanctuary_mission(SanctuaryFireMissionState::new(
            None,
            [0.0, 0.0, 100.0],
            [500.0, 0.0, 100.0],
            250.0,
        ))
        .with_action_bridge(bridge.clone());
    let mut drawer = make_drawer(bridge, "Sanctuary_P");

    let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);

    let world_markers = world.last_world_mission_markers();
    let drawer_markers = drawer.active_world_mission_markers();
    assert!(!world_markers.is_empty(), "expected live world mission markers from PlayWorld");
    assert_eq!(world_markers.len(), drawer_markers.len());
    assert!(
        drawer_markers
            .iter()
            .any(|m| m.kind == WorldMissionMarkerKind::AvailableGiver),
        "expected yellow (!) AvailableGiver marker for Marcus"
    );

    // Verify OverlayRenderer renders bounded yellow `!` marker rects AND Scaleform bridge syncs.
    let vp = synthetic_vp();
    let in_front: Vec<_> = drawer_markers
        .iter()
        .cloned()
        .map(|mut m| {
            m.world_pos = [0.0, 0.0, 120.0];
            m
        })
        .collect();
    let mut overlay = OverlayRenderer::new();
    overlay.push_world_mission_markers((1280, 720), &vp, &in_front);
    assert!(!overlay.is_empty(), "expected non-empty mission marker rects");

    let swf = build_minimal_swf();
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new("ow_w14c_markers", swf))
        .expect("load minimal SWF");
    let mut hud_driver = Bl2HudDriver::new(handle);
    let synced = hud_driver
        .sync_world_mission_markers(&mut player, 1280, 720, &vp, &in_front)
        .expect("sync world mission markers");
    assert_eq!(synced.markers.len(), in_front.len());
    assert_eq!(
        player
            .get_variable(handle, "__ow_mission_markers.count")
            .expect("read marker count"),
        AsValue::Number(in_front.len() as f64)
    );
}

// ------------------------------------------------------------------------------------------------
// 3. Enemy Elemental Death FX (#1377) + Hit-Flinch & Agony Collapse (#1382) Live
// ------------------------------------------------------------------------------------------------

#[test]
fn enemy_elemental_death_fx_dissolve_hit_flinch_and_agony_collapse_live() {
    let bridge = ActionBridge::default();
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 90.0], Rotator::new(0, 0, 0));
    let mut director = WorldEncounterDirector::new(Vec::new(), 1403).with_enemy_level(4);
    let enemy_id = director
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "w14c_psycho_0".to_string(),
                level_name: "SouthernShelf_P".to_string(),
                location: [320.0, 0.0, 90.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::PsychoMelee,
                level: 4,
                max_hp_override: Some(100.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Synth Psycho".to_string()),
                boss_id: None,
                encounter_tag: Some("w14c_test".to_string()),
                blueprint: None,
            },
            None,
        )
        .expect("spawn psycho");

    let mut world = PlayWorld::new(flat_floor_world(), mover, None, stats)
        .with_map_name("SouthernShelf_P")
        .with_world_encounters(director)
        .with_action_bridge(bridge.clone());
    let mut drawer = make_drawer(bridge, "SouthernShelf_P");

    // Crit hit (non-lethal) triggers EnemyHitFlinchState (CritHeadSnap) + EnemyHitReactionFlash.
    let hit_out = world
        .damage_world_enemy_for_test(
            enemy_id,
            40.0,
            Some(ElementalDotKind::Shock),
            true,
            [320.0, 0.0, 120.0],
        )
        .expect("crit hit outcome");
    assert!(!hit_out.killed);
    let (flinches, _, _, _) = world.wave14_enemy_reaction_counts();
    assert!(flinches >= 1, "expected active EnemyHitFlinchState after live hit");

    let snap_hit = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    let enemy_inst = snap_hit
        .story_actors
        .iter()
        .find(|a| a.id == "w14c_psycho_0")
        .expect("projected enemy story actor");
    assert!(
        enemy_inst.emissive_tint.iter().any(|&v| v > 0.01),
        "expected non-zero hit-reaction emissive flash on projected enemy"
    );
    let (_, _, _, drawer_flinches, _) = drawer.wave14_drawer_diagnostics();
    assert!(drawer_flinches >= 1, "expected drawer hit-flinch mirror active");

    // Lethal Shock hit -> triggers ElementalDeathDissolveState + ElementalAgonyState +
    // VfxState::spawn_elemental_death_fx on PlayDrawer!
    let kill_out = world
        .damage_world_enemy_for_test(
            enemy_id,
            200.0,
            Some(ElementalDotKind::Shock),
            false,
            [320.0, 0.0, 90.0],
        )
        .expect("kill outcome");
    assert!(kill_out.killed);
    let (_, dissolves, agonies, pending_deaths) = world.wave14_enemy_reaction_counts();
    assert!(dissolves >= 1, "expected active ElementalDeathDissolveState");
    assert!(agonies >= 1, "expected active ElementalAgonyState");
    assert!(pending_deaths >= 1, "expected queued Wave14ElementalDeathEvent");

    let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);

    let (deaths_dispatched, _, drawer_dissolves, _, _) = drawer.wave14_drawer_diagnostics();
    assert!(deaths_dispatched >= 1, "expected spawn_elemental_death_fx dispatched on PlayDrawer");
    assert!(drawer_dissolves >= 1, "expected drawer dissolve state active");
    let vfx_snap = drawer.vfx_state().budget_snapshot();
    assert!(
        vfx_snap.burst_rings >= 1 && vfx_snap.tendrils >= 6,
        "expected ShockElectrocute death FX particles in PlayDrawer VfxState: {vfx_snap:?}"
    );
}

// ------------------------------------------------------------------------------------------------
// 4. 3D Occluded Audio & Wave 14 Cues (#1380): HitmarkerCrit/Shield/Blocked, RiotShieldRicochet,
//    LevelUpFanfare, and SoundVolumeManager 3D routing
// ------------------------------------------------------------------------------------------------

#[test]
fn spatial_3d_occluded_audio_and_wave14_cues_live_dispatch() {
    let bridge = ActionBridge::default();
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 90.0], Rotator::new(0, 0, 0));

    let mut director = WorldEncounterDirector::new(Vec::new(), 1404).with_enemy_level(6);
    let shielded_id = director
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "w14c_shielded".to_string(),
                level_name: "Ice_P".to_string(),
                location: [400.0, 0.0, 90.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::MarauderRanged,
                level: 6,
                max_hp_override: Some(100.0),
                max_shield_override: Some(120.0),
                display_name_override: Some("Shielded Bandit".to_string()),
                boss_id: None,
                encounter_tag: None,
                blueprint: None,
            },
            None,
        )
        .expect("spawn shielded");
    let bad_maw_id = director
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "bad_maw".to_string(),
                level_name: "Ice_P".to_string(),
                location: [500.0, 80.0, 90.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::MarauderRanged,
                level: 8,
                max_hp_override: Some(500.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Bad Maw".to_string()),
                boss_id: Some("bad_maw".to_string()),
                encounter_tag: None,
                blueprint: None,
            },
            None,
        )
        .expect("spawn bad maw");

    let booster_shield = synth_shield(
        9001,
        "Wave14 Booster Shield",
        200.0,
        vec![GearStatRow::new(
            "boosterchance",
            "Booster Chance",
            100.0,
            "100%",
            0,
            Some(true),
        )],
    );
    let loadout = PlayLoadout::new(vec![synth_weapon(
        "Test Pistol",
        "Dahl",
        WeaponFamily::Pistol,
        6,
        25.0,
        DamageElement::Normal,
    )]);
    let mut world = PlayWorld::new(flat_floor_world(), mover, None, stats)
        .with_map_name("Ice_P")
        .with_loadout(loadout)
        .with_inventory(synth_inventory_with_shield(6, Some(booster_shield)))
        .with_world_encounters(director)
        .with_action_bridge(bridge.clone());

    let mut audio = PlayAudioBridge::new_headless(None, 48_000, "Ice_P");
    audio.set_soundscape(synth_soundscape());
    let mut drawer = make_drawer(bridge, "Ice_P").with_audio(audio);

    // Prime target registry from world encounters.
    let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);

    // Hit shielded enemy -> HitmarkerShield cue.
    let _ = world.damage_world_enemy_for_test(shielded_id, 30.0, None, false, [400.0, 0.0, 90.0]);
    let snap_sh = step_both(&mut world, &mut drawer, &[idle_cmd()]);
    assert!(
        snap_sh.extra_audio_cues.contains(&PlayAudioCue::HitmarkerShield),
        "expected HitmarkerShield cue: {:?}",
        snap_sh.extra_audio_cues
    );

    // Fire a real shot straight into Bad Maw's frontal riot shield -> HitmarkerBlocked +
    // 3D occluded RiotShieldRicochet cue!
    let maw_pos = world
        .world_encounters()
        .and_then(|d| d.enemy(bad_maw_id))
        .expect("Bad Maw alive")
        .location;
    let eye = world.mover().eye();
    let dx = maw_pos[0] - eye[0];
    let dy = maw_pos[1] - eye[1];
    let dz = (maw_pos[2] + 45.0) - eye[2];
    let horiz = ow_core::num::sqrt_f64(dx * dx + dy * dy).max(1e-6);
    let yaw_ru = (ow_core::num::atan2_f64(dy, dx) * 65536.0 / std::f64::consts::TAU).round() as i32;
    let pitch_ru = (ow_core::num::atan2_f64(dz, horiz) * 65536.0 / std::f64::consts::TAU).round() as i32;
    world.mover_mut().view = Rotator::new(pitch_ru, yaw_ru, 0);
    // Award XP across level threshold -> LevelUpFanfare cue!
    world.award_xp_for_test(5_000);
    let mut fire_in = PlayInput::default();
    fire_in.fire = true;
    let snap = step_both(&mut world, &mut drawer, &[HostCommand::Play(fire_in)]);
    assert!(
        snap.extra_audio_cues.contains(&PlayAudioCue::HitmarkerBlocked),
        "expected HitmarkerBlocked cue: {:?}",
        snap.extra_audio_cues
    );
    assert!(
        snap.extra_audio_cues.contains(&PlayAudioCue::RiotShieldRicochet),
        "expected RiotShieldRicochet cue: {:?}",
        snap.extra_audio_cues
    );
    assert!(
        snap.extra_audio_cues.contains(&PlayAudioCue::LevelUpFanfare),
        "expected LevelUpFanfare cue: {:?}",
        snap.extra_audio_cues
    );

    let (_, spatial_dispatched, _, _, _) = drawer.wave14_drawer_diagnostics();
    assert!(
        spatial_dispatched >= 1,
        "expected 3D occluded RiotShieldRicochet dispatched via trigger_cue_3d_with_sound_volumes"
    );
    assert!(
        drawer
            .audio()
            .is_some_and(|a| a.engine().active_voice_count() >= 1),
        "expected active synth/Wwise voices in PlayAudioBridge"
    );
}

// ------------------------------------------------------------------------------------------------
// 5. Viewmodel Feel (#1378) + Camera Trauma / FOV Blend / Jump Assist / Footsteps (#1385) Live
// ------------------------------------------------------------------------------------------------

#[test]
fn viewmodel_draw_sprint_tilt_camera_trauma_fov_jump_assist_and_footsteps_live() {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 90.0], Rotator::new(0, 0, 0));
    let loadout = PlayLoadout::new(vec![
        synth_weapon("Slot1 Pistol", "Dahl", WeaponFamily::Pistol, 5, 20.0, DamageElement::Normal),
        synth_weapon("Slot2 Rifle", "Vladof", WeaponFamily::AssaultRifle, 5, 25.0, DamageElement::Normal),
    ]);
    let mut world = PlayWorld::new(flat_floor_world(), mover, None, stats)
        .with_map_name("SynthRange_P")
        .with_loadout(loadout);

    // 5a. Weapon slot switch triggers WeaponDrawState stow -> swap -> raise.
    let mut switch_act = PlayActions::default();
    switch_act.slot_select = Some(2);
    let switch_cmd = HostCommand::PlayActions(switch_act);
    let _ = world.step(&[switch_cmd], TICK_DT).expect("slot switch step");
    let (draw_blend_mid, _, _) = world.wave14_viewmodel_feel_state();
    assert!(draw_blend_mid < 1.0, "weapon switch must start stow/raise transition: {draw_blend_mid}");

    for _ in 0..90 {
        let _ = world.step(&[idle_cmd()], TICK_DT).expect("draw raise settle");
    }
    let (draw_blend_ready, _, _) = world.wave14_viewmodel_feel_state();
    assert!(
        (draw_blend_ready - 1.0).abs() < 0.02,
        "weapon draw must settle cleanly to 1.0: {draw_blend_ready}"
    );

    // 5b. Sprinting ramps SprintTiltController, FovBlendController, and FootstepCadenceTracker L/R!
    let mut saw_left = false;
    let mut saw_right = false;
    let mut sprint_in = PlayInput::default();
    sprint_in.forward = true;
    sprint_in.fast = true;
    for _ in 0..80 {
        let _ = world.step(&[HostCommand::Play(sprint_in)], TICK_DT).expect("sprint step");
        if let Some(step_imp) = world.last_wave14_footstep_impulse() {
            match step_imp.side {
                FootSide::Left => saw_left = true,
                FootSide::Right => saw_right = true,
            }
        }
    }
    let (_, sprint_tilt, _) = world.wave14_viewmodel_feel_state();
    assert!(
        sprint_tilt > 0.5,
        "expected SprintTiltController blend > 0.5 while sprinting, got {sprint_tilt}"
    );
    assert!(
        world.wave14_blended_fov_deg() > 90.5,
        "expected FovBlendController sprint kick > 90.5 deg, got {}",
        world.wave14_blended_fov_deg()
    );
    assert!(saw_left && saw_right, "expected alternating Left and Right footsteps");

    // 5c. Coyote-time jump assist: walk off a ledge and jump within 0.085 s!
    let ledge_stats = Rc::new(RefCell::new(PlayStats::default()));
    let ledge_mover = Mover::spawn(MovementParams::maya(), [95.0, 0.0, 90.0], Rotator::new(0, 0, 0));
    let mut ledge_world = PlayWorld::new(ledge_floor_world(), ledge_mover, None, ledge_stats)
        .with_map_name("SynthRange_P");
    let mut walk_off = PlayInput::default();
    walk_off.forward = true;
    for _ in 0..6 {
        let _ = ledge_world
            .step(&[HostCommand::Play(walk_off)], TICK_DT)
            .expect("walk off ledge");
    }
    let mut coyote_jump = PlayInput::default();
    coyote_jump.jump = true;
    let snap_coyote = ledge_world
        .step(&[HostCommand::Play(coyote_jump)], TICK_DT)
        .expect("coyote jump");
    let z_after_coyote = snap_coyote.view.expect("view").eye[2];
    let snap_next = ledge_world.step(&[idle_cmd()], TICK_DT).expect("post coyote");
    let z_next = snap_next.view.expect("view").eye[2];
    assert!(
        z_next > z_after_coyote - 1.0,
        "coyote jump should lift player instead of accelerating straight down: {z_after_coyote} -> {z_next}"
    );
}

// ------------------------------------------------------------------------------------------------
// 6. Locked Door Bounce (#1381), Indoor Blizzard Shelter (#1381), First-Hour Boss Drops (#1386),
//    Boss Titlecard Timeline (#1387) & ABA-Safe Weak Pruning
// ------------------------------------------------------------------------------------------------

#[test]
fn locked_door_bounce_indoor_blizzard_shelter_boss_drops_and_titlecard_live() {
    let bridge = ActionBridge::default();
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 90.0], Rotator::new(0, 0, 0));

    let locked_door = Door::synthetic_sliding(
        ExportKey { level: 0, export: 42 },
        "TheWorld.PersistentLevel.ClaptrapExitGate",
        [100.0, 0.0, 60.0],
        [0.0, 0.0, 180.0],
        0.85,
        DoorLockState::LockedByStory {
            reason: "Gate sealed".to_string(),
        },
        Some("claptrap_exit".to_string()),
        Some(42),
    );
    let mut director = WorldEncounterDirector::new(Vec::new(), 1406).with_enemy_level(6);
    let flynt_id = director
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "captain_flynt".to_string(),
                level_name: "SouthernShelf_P".to_string(),
                location: [600.0, 0.0, 90.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BossCaptainFlynt,
                level: 6,
                max_hp_override: Some(100.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Captain Flynt".to_string()),
                boss_id: Some("captain_flynt".to_string()),
                encounter_tag: None,
                blueprint: None,
            },
            None,
        )
        .expect("spawn flynt");

    {
        let mut world = PlayWorld::new(flat_floor_world(), mover, None, stats)
            .with_map_name("SynthShelf_P")
            .with_doors(DoorsState::from_doors(vec![locked_door]))
            .with_world_encounters(director)
            .with_action_bridge(bridge.clone());

        let mut audio = PlayAudioBridge::new_headless(None, 48_000, "SynthShelf_P");
        audio.set_soundscape(synth_soundscape());
        let mut drawer = make_drawer(bridge, "SynthShelf_P")
            .with_audio(audio)
            .with_ambient_vfx(AmbientVfxState::arctic_blizzard(0.95).with_indoor_motes(true));

        // 6a. Press [E] facing locked door -> triggers LockedBounce rattle & LockedRattle audio!
        let mut interact_act = PlayActions::default();
        interact_act.interact = true;
        let interact_cmd = HostCommand::PlayActions(interact_act);
        let snap_door = step_both(&mut world, &mut drawer, &[interact_cmd]);
        assert!(
            world.doors().has_active_locked_bounce(),
            "expected LockedBounce active on locked door after [E] press: prompt={:?}, aimed={:?}",
            snap_door.interact_prompt,
            world.doors().aimed_door().map(|d| &d.path),
        );
        assert!(
            snap_door.extra_audio_cues.contains(&PlayAudioCue::VendorDenied),
            "expected LockedRattle audio cue: {:?}",
            snap_door.extra_audio_cues
        );

        // 6b. Player stands inside `WwiseSoundVolume_Shack` at [0, 0, 90] -> AmbientVfxState
        //     `update_shelter` attenuates blizzard shelter_01 toward 1.0!
        for _ in 0..35 {
            let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);
        }
        let (_, _, _, _, synced_shelter) = drawer.wave14_drawer_diagnostics();
        assert!(
            synced_shelter > 0.5,
            "expected indoor WwiseSoundVolume to raise AmbientVfxState shelter_01 > 0.5, got {synced_shelter}"
        );

        // 6c. Kill Captain Flynt (first story kill) -> guaranteed Tinderbox dedicated drop!
        let kill = world
            .damage_world_enemy_for_test(
                flynt_id,
                500.0,
                Some(ElementalDotKind::Shock),
                false,
                [600.0, 0.0, 90.0],
            )
            .expect("flynt kill");
        assert!(kill.killed);
        let drop = world
            .last_first_hour_boss_dedicated_drop()
            .expect("expected First-Hour boss dedicated drop");
        assert_eq!(drop.boss, FirstHourBossId::CaptainFlynt);
        assert_eq!(drop.archetype_tag, "tinderbox");
        assert_eq!(drop.rarity, DedicatedRarityBadge::Unique);
        assert_eq!(drop.trait_flag, BossSpecialTrait::GuaranteedStoryFire);
        assert!(drop.guaranteed_first_kill);

        // 6d. Trigger BossTitleCardTimeline -> verify SlideIn -> Hold -> SlideOut -> Done live!
        world.trigger_boss_titlecard_for_test("CaptainFlynt");
        let mut saw_slide_in = false;
        let mut saw_hold = false;
        let mut saw_slide_out = false;
        let mut saw_done = false;
        for _ in 0..400 {
            let _ = step_both(&mut world, &mut drawer, &[idle_cmd()]);
            let snap_tc = drawer.active_boss_titlecard_snapshot();
            match snap_tc.phase {
                BossTitleCardPhase::SlideIn => saw_slide_in = true,
                BossTitleCardPhase::Hold => saw_hold = true,
                BossTitleCardPhase::SlideOut => saw_slide_out = true,
                BossTitleCardPhase::Done => {
                    saw_done = true;
                    break;
                }
                _ => {}
            }
        }
        assert!(
            saw_slide_in && saw_hold && saw_slide_out && saw_done,
            "expected BossTitleCardTimeline lifecycle SlideIn({saw_slide_in}) -> Hold({saw_hold}) -> SlideOut({saw_slide_out}) -> Done({saw_done})"
        );
    }

    // 6e. After dropping PlayWorld & PlayDrawer, ABA-safe Weak-liveness pruning frees side entries.
    assert_eq!(PlayWorld::live_wave14_world_state_entries(), 0);
    assert_eq!(PlayDrawer::live_wave14_drawer_state_entries(), 0);
}
