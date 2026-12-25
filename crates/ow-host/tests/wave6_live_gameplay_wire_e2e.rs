//! Wave 6 Live `PlayWorld` Gameplay Wiring E2E Verification Suite:
//! Proves all Wave 3/4/5 gameplay breakthroughs wired LIVE inside `PlayWorld`
//! (`Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P`) using 100% synthetic fixtures
//! (`AGENTS.md` rule 9; all unverified host tunings remain labeled `UNVERIFIED`):
//! 1. Live Maya Lv 5-10 Skill Tree Modifiers (`Ward`, `Accelerate`, `Mind's Eye`, `Sweet Release`,
//!    `Flicker`, `Foresight`) across spend, `MayaSkillTreeState` sync, respec, and OWSV save-load.
//! 2. Live explosion camera shake (`camera.add_explosion_shake`) across player grenades/rockets,
//!    Boom & Bewm cannonballs, Captain Flynt fire blasts, and Bandit Technical rocket volleys.
//! 3. Idempotent `spawn_first_hour_boss_loot` for Knuckle Dragger, Boom & Bewm, and Captain Flynt
//!    + Hammerlock's Liar's Berg starter shield gift (zero double-drops / double-gifts).
//! 4. Live FFYL Second Wind `1.5 s` invulnerability grace & floored 7% New-U cash fee.
//! 5. Live `FirstHourChallengeKind` progress tracking (kills, crits, elemental damage, loot opens,
//!    Second Winds, Three Horns vehicle roadkills) & `HudToastKind::BadassRank` rank-up toasts.
//! 6. Live `DirectionalDamageArcState` & `FloatingDamageNumberFeed` (`CRITICAL!`, elemental hues).
//! 7. Live pre-landing jump buffer (`PlayerMovementController`) & Outrunner `digistruct_progress` +
//!    4-wheel suspension stepping.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon High).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_core::num::{atan2_f64, sqrt_f64};
use ow_core::units::Rotator;
use ow_host::ai::{
    FirstHourEnemySubtype, ScriptedEnemySpawn, WorldEncounterDirector, WorldEnemyKind,
    WorldEnemySpawnPoint,
};
use ow_host::challenges_movie::FirstHourChallengeKind;
use ow_host::down::{
    DownPhase, HOST_PLAY_SECOND_WIND_INVULN_SEC, HostPlayDownConfig, HostPlayDownRuntime,
    RespawnSpeedMode,
};
use ow_host::early_campaign::{
    BOSS_ID_SIR_HAMMERLOCK, FLAG_LIARS_BERG_CLEARED, MISSION_CLEANING_UP_THE_BERG,
};
use ow_host::hud_movie::{DamageNumberElement, HudToastKind};
use ow_host::interact::{LootContainerKind, LootContainerPlacement, LootContainerRegistry};
use ow_host::inventory::{GearItem, GearSlotKind, GearStatRow};
use ow_host::inventory_movie::status_tabs::MayaSkillTreeState;
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::loot::{BossLootPoolKind, LootPickupKind};
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::geom::V3;
use ow_host::movement::{Brush, JUMP_BUFFER_WINDOW_SEC, MovementParams, Mover, Physics};
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::sanctuary_slice::{SanctuaryRangeCombatState, SanctuaryRangeCombatant};
use ow_host::sim::{HostCommand, MayaVfxEvent, PlayActions, PlayInput, Simulation as _};
use ow_host::skill_effects::MayaSkillId;
use ow_host::vehicles::{VehicleChassisKind, VehicleTurretKind};
use ow_host::weapon::WeaponStats;
use ow_host::weapon_firing_data::{DamageElement, StatusEffectSpec, WeaponFireKind};
use ow_save::{CampaignSaveState, MissionSaveStatus};

const FRAME_60: Duration = Duration::from_micros(16_667);

fn box_brush(lo: V3, hi: V3, source: u32) -> Brush {
    let pts: Vec<V3> = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]
        })
        .collect();
    Brush::from_hull(&pts, &[], source).expect("valid synthetic box brush")
}

fn flat_floor_world() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush(
        [-20_000.0, -20_000.0, -200.0],
        [20_000.0, 20_000.0, 0.0],
        0,
    )])
}

fn standing_mover(x: f64, y: f64) -> Mover {
    let params = MovementParams::maya();
    let z = params.shape.half_height() + 2.0;
    let mut mover = Mover::spawn(params, [x, y, z], Rotator::new(0, 0, 0));
    mover.velocity = [0.0; 3];
    mover
}

fn standing_mover_aimed_at(x: f64, y: f64, target: [f64; 3]) -> Mover {
    let params = MovementParams::maya();
    let z = params.shape.half_height() + 2.0;
    let eye = [x, y, z + params.base_eye_height];
    let dx = target[0] - eye[0];
    let dy = target[1] - eye[1];
    let dz = target[2] - eye[2];
    let horiz = sqrt_f64(dx * dx + dy * dy).max(1.0);
    let yaw_rad = atan2_f64(dy, dx);
    let pitch_rad = atan2_f64(dz, horiz);
    let ru_per_rad = 65536.0 / std::f64::consts::TAU;
    let mut mover = Mover::spawn(
        params,
        [x, y, z],
        Rotator::new(
            (pitch_rad * ru_per_rad).round() as i32,
            (yaw_rad * ru_per_rad).round() as i32,
            0,
        ),
    );
    mover.velocity = [0.0; 3];
    mover
}

fn synthetic_weapon_slot(
    title: &str,
    family: WeaponFamily,
    fire_kind: WeaponFireKind,
    element: DamageElement,
    damage: f64,
) -> LoadoutSlot {
    let mut stats = WeaponStats::new(damage, 0.14, Some(1.0), Some(6_000.0));
    stats.clip_size = Some(20);
    stats.initial_clip = Some(20);
    stats.reload_time = Some(1.6);
    stats.spread_degrees = 0.2;
    stats.firing_profile.fire_kind = fire_kind;
    stats.firing_profile.speed_uu_s = 10_000.0;
    stats.firing_profile.element = element;
    if element != DamageElement::Normal {
        stats.firing_profile.status = Some(StatusEffectSpec {
            element,
            base_chance: 0.25,
            dps: 18.0,
            duration_s: 4.0,
        });
    }
    LoadoutSlot::new(
        title,
        "Dahl",
        family,
        "Uncommon",
        8,
        stats,
        GestaltParts::default(),
    )
}

fn make_test_shield(id: u64, capacity: f32, delay: f32, rate: f32) -> GearItem {
    GearItem::new(
        id,
        GearSlotKind::Shield,
        "Synthetic Test Shield",
        "Pangolin",
        "Uncommon",
        8,
        120,
        vec![
            GearStatRow::new(
                "capacity",
                "Capacity",
                capacity,
                format!("{}", capacity as i32),
                0,
                Some(true),
            ),
            GearStatRow::new(
                "rechargedelay",
                "Recharge Delay",
                delay,
                "4.00".to_string(),
                2,
                Some(false),
            ),
            GearStatRow::new(
                "rechargerate",
                "Recharge Rate",
                rate,
                format!("{}", rate as i32),
                0,
                Some(true),
            ),
        ],
        None,
    )
}

fn spawn_point(id: &str, loc: [f64; 3], archetype: WorldEnemyKind, is_boss: bool) -> WorldEnemySpawnPoint {
    WorldEnemySpawnPoint {
        id: id.to_string(),
        level_name: "SouthernShelf_P".to_string(),
        location: loc,
        yaw_deg: 180.0,
        archetype,
        is_boss,
        den_radius_uu: 120.0,
        max_active: 1,
        respawn_delay_sec: 999.0,
        blueprint: None,
    }
}

fn scripted_spawn(
    id: &str,
    loc: [f64; 3],
    archetype: WorldEnemyKind,
    level: u32,
    hp: f32,
    boss_id: Option<&str>,
) -> ScriptedEnemySpawn {
    ScriptedEnemySpawn {
        scripted_id: id.to_string(),
        level_name: "SouthernShelf_P".to_string(),
        location: loc,
        yaw_deg: 180.0,
        archetype,
        level,
        max_hp_override: Some(hp),
        max_shield_override: Some(0.0),
        display_name_override: None,
        boss_id: boss_id.map(str::to_string),
        encounter_tag: None,
        blueprint: None,
    }
}

fn play_input_fire(fire: bool) -> PlayInput {
    let mut inp = PlayInput::default();
    inp.fire = fire;
    inp
}

fn play_input_jump(jump: bool) -> PlayInput {
    let mut inp = PlayInput::default();
    inp.jump = jump;
    inp
}

fn play_input_drive(forward: bool, fast: bool) -> PlayInput {
    let mut inp = PlayInput::default();
    inp.forward = forward;
    inp.fast = fast;
    inp
}

fn step_idle(sim: &mut PlayWorld, ticks: usize) {
    for _ in 0..ticks {
        let _ = sim.step(&[], FRAME_60).expect("step");
    }
}

// ================================================================================================
// TEST 1: Live Maya Lv 5-10 Skill Modifiers (Ward, Accelerate, Mind's Eye, Sweet Release,
//         Flicker, Foresight) across spend, tree sync, respec, and OWSV save-load
// ================================================================================================

#[test]
fn wave6_maya_lv5_10_skill_modifiers_live_spend_sweet_release_respec_and_save_load() {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let pistol = synthetic_weapon_slot(
        "Incendiary Repeater",
        WeaponFamily::Pistol,
        WeaponFireKind::LightBullet,
        DamageElement::Fire,
        40.0,
    );
    let mut director = WorldEncounterDirector::new(Vec::new(), 0x5111_0001);
    let _ = director.spawn_scripted_enemy(
        scripted_spawn("sr_bandit", [420.0, 0.0, 82.0], WorldEnemyKind::MarauderRanged, 1, 15.0, None),
        None,
    );

    let mut sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover_aimed_at(0.0, 0.0, [420.0, 0.0, 82.0]),
        None,
        stats,
    )
        .with_player_level(10)
        .with_host_health(60.0, 200.0)
        .with_host_shield(100.0, 100.0, 4.0, 25.0)
        .with_loadout(PlayLoadout::new(vec![pistol]))
        .with_world_encounters(director);

    let sh_id = sim.inventory_mut().alloc_id();
    sim.inventory_mut().equipped_gear[GearSlotKind::Shield.index()] =
        Some(make_test_shield(sh_id, 100.0, 4.0, 25.0));
    step_idle(&mut sim, 2);

    let base_max_shield = sim.host_max_shield();
    let base_delay = sim.host_shield_recharge_delay();
    let base_clip = sim.active_gun().ammo().expect("ammo").clip_size;
    let base_speed = sim.active_gun().effective_firing_profile().speed_uu_s;
    let base_wmods = sim.active_gun().skill_modifiers();
    assert!((base_max_shield - 100.0).abs() < 1.0);
    assert!((base_delay - 4.0).abs() < 0.05);
    assert!((base_wmods.gun_damage_mult - 1.0).abs() < 1e-4);
    assert!((base_wmods.crit_damage_mult - 1.0).abs() < 1e-4);
    assert!((base_wmods.elemental_chance_mult - 1.0).abs() < 1e-4);

    // Spend ranks via `MayaSkillTreeState` + `sync_skill_modifiers_from_tree` across Lv 5-10 skills:
    // Ward, Accelerate, Mind's Eye, Sweet Release, Flicker, Foresight.
    let mut tree = MayaSkillTreeState::with_points(20);
    let _ = tree.allocate_action_skill();
    for branch_idx in 0..3 {
        let node_count = tree.branches()[branch_idx].nodes.len();
        for node_idx in 0..node_count {
            let (tier, col, node_id, node_name) = {
                let n = &tree.branches()[branch_idx].nodes[node_idx];
                (n.tier, n.column, n.id.clone(), n.name.clone())
            };
            let resolved = MayaSkillId::from_node_id_or_name(&node_id, &node_name).or_else(|| {
                let br = match branch_idx {
                    0 => ow_host::skill_effects::MayaSkillBranch::Motion,
                    1 => ow_host::skill_effects::MayaSkillBranch::Harmony,
                    2 => ow_host::skill_effects::MayaSkillBranch::Cataclysm,
                    _ => return None,
                };
                MayaSkillId::from_branch_tier_col(br, tier as u8, col as u8)
            });
            let target_ranks = match resolved {
                Some(MayaSkillId::Ward) => 3,
                Some(MayaSkillId::Accelerate) => 3,
                Some(MayaSkillId::MindsEye) => 3,
                Some(MayaSkillId::SweetRelease) => 3,
                Some(MayaSkillId::Flicker) => 3,
                Some(MayaSkillId::Foresight) => 3,
                _ => 0,
            };
            for _ in 0..target_ranks {
                let _ = tree.allocate_node(branch_idx, node_idx);
            }
        }
    }
    let mods = sim.sync_skill_modifiers_from_tree(&tree);
    assert!(mods.shield_capacity_multiplier() > 1.10, "Ward must boost shield capacity");
    assert!(
        mods.shield_recharge_delay_multiplier() < 0.90,
        "Ward must reduce shield recharge delay"
    );
    assert!(
        sim.host_max_shield() > base_max_shield + 10.0,
        "Ward must raise live host_max_shield (was {base_max_shield}, now {})",
        sim.host_max_shield()
    );
    assert!(
        sim.host_shield_recharge_delay() < base_delay - 0.25,
        "Ward must shrink live host_shield_recharge_delay (was {base_delay}, now {})",
        sim.host_shield_recharge_delay()
    );

    let boosted_wmods = sim.active_gun().skill_modifiers();
    assert!(
        boosted_wmods.gun_damage_mult > 1.05,
        "Accelerate must raise live gun_damage_mult"
    );
    assert!(
        boosted_wmods.projectile_speed_mult > 1.10,
        "Accelerate must raise live projectile_speed_mult"
    );
    assert!(
        sim.active_gun().effective_firing_profile().speed_uu_s > base_speed * 1.10,
        "Accelerate must raise live firing profile bullet speed"
    );
    assert!(
        boosted_wmods.crit_damage_mult > 1.10,
        "Mind's Eye must raise live crit_damage_mult"
    );
    assert!(
        mods.melee_damage_multiplier() > 1.10,
        "Mind's Eye must raise live melee_damage_multiplier"
    );
    assert!(
        boosted_wmods.elemental_chance_mult > 1.10,
        "Flicker must raise live elemental_chance_mult"
    );
    assert!(
        boosted_wmods.mag_size_mult > 1.05
            && sim.active_gun().ammo().expect("ammo").clip_size > base_clip,
        "Foresight must raise live magazine size"
    );
    assert!(
        boosted_wmods.reload_speed_mult > 1.05,
        "Foresight must raise live reload_speed_mult"
    );

    // Sweet Release: Maya is wounded (`60 / 200` HP); Phaselock the Bandit ahead and kill it!
    let wounded_hp = sim.host_health();
    let mut act_pl = PlayActions::default();
    act_pl.phaselock = true;
    let _ = sim
        .step(&[HostCommand::PlayActions(act_pl)], FRAME_60)
        .expect("phaselock step");
    assert!(
        sim.phaselock_play().is_active(),
        "Phaselock must lock the Bandit ahead (enemies={:?}, eye={:?}, rot={:?}, unlocked={})",
        sim.world_encounters().map(|d| d.enemies().values().map(|e| (e.location, e.hp)).collect::<Vec<_>>()),
        sim.mover().eye(),
        sim.mover().view,
        sim.live_skill_modifiers().phaselock_unlocked
    );

    let mut saw_sweet_release_vfx = false;
    for _ in 0..25 {
        let snap = sim
            .step(&[HostCommand::Play(play_input_fire(true))], FRAME_60)
            .expect("fire step");
        if snap
            .maya_vfx_events
            .iter()
            .any(|ev| matches!(ev, MayaVfxEvent::SweetReleaseOrbs { .. }))
        {
            saw_sweet_release_vfx = true;
            break;
        }
    }
    assert!(
        saw_sweet_release_vfx,
        "Killing a Phaselocked enemy with Sweet Release ranks must emit MayaVfxEvent::SweetReleaseOrbs"
    );
    assert!(
        sim.host_health() > wounded_hp + 5.0,
        "Sweet Release must heal wounded Maya (wounded={wounded_hp}, after={})",
        sim.host_health()
    );

    // OWSV Save -> Load roundtrip must automatically re-apply live skill modifiers on step!
    let exported = sim.export_host_save(0, "SouthernShelf_P");
    let stats2 = Rc::new(RefCell::new(PlayStats::default()));
    let pistol2 = synthetic_weapon_slot(
        "Incendiary Repeater",
        WeaponFamily::Pistol,
        WeaponFireKind::LightBullet,
        DamageElement::Fire,
        40.0,
    );
    let mut loaded = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        stats2,
    )
    .with_map_name("SouthernShelf_P")
    .with_loadout(PlayLoadout::new(vec![pistol2]));
    loaded.import_host_save(&exported);
    step_idle(&mut loaded, 1);
    assert!(
        loaded.live_skill_modifiers().shield_capacity_multiplier() > 1.10,
        "OWSV save-load must restore live Ward modifier on PlayWorld"
    );
    assert!(
        loaded.active_gun().skill_modifiers().gun_damage_mult > 1.05,
        "OWSV save-load must restore live Accelerate modifier on active Gun"
    );

    // Respec must refund all skill points and restore all live modifiers cleanly to 1.0x!
    loaded.respec_maya_skills();
    assert!(
        (loaded.live_skill_modifiers().shield_capacity_multiplier() - 1.0).abs() < 1e-4,
        "Respec must reset Ward shield multiplier to 1.0x"
    );
    assert!(
        (loaded.active_gun().skill_modifiers().gun_damage_mult - 1.0).abs() < 1e-4,
        "Respec must reset Accelerate gun damage multiplier to 1.0x"
    );
    assert!(
        (loaded.active_gun().skill_modifiers().elemental_chance_mult - 1.0).abs() < 1e-4,
        "Respec must reset Flicker elemental chance multiplier to 1.0x"
    );
}

// ================================================================================================
// TEST 2: Live Explosion Camera Shake (`add_explosion_shake`) across player grenades/rockets,
//         Boom & Bewm cannonballs, Captain Flynt fire blasts, and Bandit Technical rockets
// ================================================================================================

#[test]
fn wave6_live_explosion_camera_shake_from_grenades_bosses_and_technicals() {
    // 2a. Player grenade detonation drives camera trauma > 0, then decays cleanly.
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover_aimed_at(0.0, 0.0, [240.0, 0.0, 0.0]),
        None,
        stats,
    );
    assert_eq!(sim.camera_trauma(), 0.0);

    let mut act_g = PlayActions::default();
    act_g.grenade_throw = true;
    let _ = sim
        .step(&[HostCommand::PlayActions(act_g)], FRAME_60)
        .expect("throw grenade");
    let mut peak_grenade_trauma = 0.0_f32;
    for _ in 0..240 {
        let _ = sim.step(&[], FRAME_60).expect("step grenade");
        peak_grenade_trauma = peak_grenade_trauma.max(sim.camera_trauma());
    }
    assert!(
        peak_grenade_trauma > 0.05,
        "Player grenade detonation must add explosion camera shake trauma (peak={peak_grenade_trauma}, gre_cnt={}, eye={:?})",
        sim.grenade_count(),
        sim.mover().eye()
    );
    step_idle(&mut sim, 180);
    assert!(
        sim.camera_trauma() < 0.01,
        "Camera trauma must decay smoothly after explosion (remaining={})",
        sim.camera_trauma()
    );

    // 2b. Boom & Bewm cannonball, Captain Flynt fire blast, and Bandit Technical rocket volley
    //     all trigger live explosion camera shake via `WorldEncounterDirector`.
    let cases = [
        (
            "Boom & Bewm cannon",
            spawn_point("synth.boom", [620.0, 0.0, 82.0], WorldEnemyKind::BossBoomBewm, true),
            FirstHourEnemySubtype::BoomTurret,
        ),
        (
            "Captain Flynt fire",
            spawn_point("synth.flynt", [240.0, 0.0, 82.0], WorldEnemyKind::BossCaptainFlynt, true),
            FirstHourEnemySubtype::CaptainFlynt,
        ),
        (
            "Bandit Technical rocket",
            spawn_point("poppoint_130_technical", [780.0, 0.0, 82.0], WorldEnemyKind::MarauderRanged, false),
            FirstHourEnemySubtype::BanditTechnical,
        ),
    ];
    for (label, sp, subtype) in cases {
        let stats_b = Rc::new(RefCell::new(PlayStats::default()));
        let director = WorldEncounterDirector::new(vec![sp], 0x54A4_0002);
        let mut world = PlayWorld::new(
            flat_floor_world(),
            standing_mover(0.0, 0.0),
            None,
            stats_b,
        )
        .with_host_health(5_000.0, 5_000.0)
        .with_world_encounters(director);
        // Seed initial spawn and assign explicit subtype so the boss/technical attack pattern runs.
        let _ = world.step(&[], FRAME_60).expect("seed");
        if let Some(dir) = world.world_encounters_mut() {
            let ids: Vec<u64> = dir.enemies().keys().copied().collect();
            for id in ids {
                let _ = dir.set_enemy_subtype(id, subtype);
            }
        }
        let mut peak_trauma = 0.0_f32;
        for _ in 0..420 {
            let _ = world.step(&[], FRAME_60).expect("step boss");
            peak_trauma = peak_trauma.max(world.camera_trauma());
            if peak_trauma > 0.05 {
                break;
            }
        }
        assert!(
            peak_trauma > 0.05,
            "{label} must trigger live explosion camera shake trauma (peak={peak_trauma})"
        );
    }
}

// ================================================================================================
// TEST 3: Idempotent `spawn_first_hour_boss_loot` (Knuckle Dragger / Boom & Bewm / Captain Flynt)
//         + Hammerlock Liar's Berg Starter Shield Gift
// ================================================================================================

#[test]
fn wave6_idempotent_first_hour_boss_loot_and_hammerlock_starter_shield() {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let pistol = synthetic_weapon_slot(
        "Boss Killer Pistol",
        WeaponFamily::Pistol,
        WeaponFireKind::InstantHit,
        DamageElement::Normal,
        5_000.0,
    );
    let mut director = WorldEncounterDirector::new(Vec::new(), 0xB055_0003);
    let _ = director.spawn_scripted_enemy(
        scripted_spawn(
            "kd_1",
            [400.0, 0.0, 82.0],
            WorldEnemyKind::BossKnuckleDragger,
            2,
            1.0,
            Some("knuckle_dragger"),
        ),
        None,
    );

    let mut sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover_aimed_at(0.0, 0.0, [400.0, 0.0, 82.0]),
        None,
        stats,
    )
        .with_loadout(PlayLoadout::new(vec![pistol]))
        .with_world_encounters(director);
    step_idle(&mut sim, 2);

    // 1. Kill Knuckle Dragger #1 -> drops dedicated first-hour loot fountain.
    for _ in 0..10 {
        let _ = sim
            .step(&[HostCommand::Play(play_input_fire(true))], FRAME_60)
            .expect("shoot kd1");
        if sim.has_dropped_first_hour_boss(BossLootPoolKind::KnuckleDragger) {
            break;
        }
    }
    assert!(
        sim.has_dropped_first_hour_boss(BossLootPoolKind::KnuckleDragger),
        "Knuckle Dragger kill must mark idempotent boss loot flag (enemies={:?}, eye={:?}, rot={:?}, unarmed={})",
        sim.world_encounters().map(|d| d.enemies().values().map(|e| (e.location, e.hp, e.boss_id.clone())).collect::<Vec<_>>()),
        sim.mover().eye(),
        sim.mover().view,
        sim.is_unarmed()
    );
    let pickups_after_kd1 = sim.loot().pickups().len();
    assert!(
        pickups_after_kd1 >= 3,
        "Knuckle Dragger first kill must spawn first-hour loot fountain (got {pickups_after_kd1})"
    );

    // Spawn & kill a second duplicate Knuckle Dragger -> MUST NOT double-drop!
    if let Some(d) = sim.world_encounters_mut() {
        let _ = d.spawn_scripted_enemy(
            scripted_spawn(
                "kd_2_dup",
                [400.0, 0.0, 82.0],
                WorldEnemyKind::BossKnuckleDragger,
                2,
                1.0,
                Some("knuckle_dragger"),
            ),
            None,
        );
    }
    step_idle(&mut sim, 2);
    for _ in 0..10 {
        let _ = sim
            .step(&[HostCommand::Play(play_input_fire(true))], FRAME_60)
            .expect("shoot kd2");
    }
    assert_eq!(
        sim.loot().pickups().len(),
        pickups_after_kd1,
        "Duplicate Knuckle Dragger kill must NOT double-drop boss loot"
    );

    // 2. Spawn & kill Boom & Bewm -> spawns dedicated BoomBewm loot (includes grenade drop).
    if let Some(d) = sim.world_encounters_mut() {
        let _ = d.spawn_scripted_enemy(
            scripted_spawn(
                "bb_1",
                [400.0, 0.0, 82.0],
                WorldEnemyKind::BossBoomBewm,
                4,
                1.0,
                Some("boom_bewm"),
            ),
            None,
        );
    }
    step_idle(&mut sim, 2);
    for _ in 0..10 {
        let _ = sim
            .step(&[HostCommand::Play(play_input_fire(true))], FRAME_60)
            .expect("shoot bb");
        if sim.has_dropped_first_hour_boss(BossLootPoolKind::BoomBewm) {
            break;
        }
    }
    assert!(sim.has_dropped_first_hour_boss(BossLootPoolKind::BoomBewm));
    let pickups_after_bb = sim.loot().pickups().len();
    assert!(
        pickups_after_bb > pickups_after_kd1,
        "Boom & Bewm kill must spawn dedicated BoomBewm boss loot"
    );
    let has_grenade_drop = sim.loot().pickups().iter().any(|p| {
        matches!(
            &p.kind,
            LootPickupKind::Gear { item } if item.slot == GearSlotKind::GrenadeMod
        ) || matches!(&p.kind, LootPickupKind::Grenade { .. })
    });
    assert!(
        has_grenade_drop,
        "Boom & Bewm first-hour loot must include a grenade mod / grenade drop"
    );

    // 3. Spawn & kill Captain Flynt -> spawns dedicated CaptainFlynt boss loot.
    if let Some(d) = sim.world_encounters_mut() {
        let _ = d.spawn_scripted_enemy(
            scripted_spawn(
                "flynt_1",
                [400.0, 0.0, 82.0],
                WorldEnemyKind::BossCaptainFlynt,
                5,
                1.0,
                Some("captain_flynt"),
            ),
            None,
        );
    }
    step_idle(&mut sim, 2);
    for _ in 0..10 {
        let _ = sim
            .step(&[HostCommand::Play(play_input_fire(true))], FRAME_60)
            .expect("shoot flynt");
        if sim.has_dropped_first_hour_boss(BossLootPoolKind::CaptainFlynt) {
            break;
        }
    }
    assert!(sim.has_dropped_first_hour_boss(BossLootPoolKind::CaptainFlynt));
    assert!(
        sim.loot().pickups().len() > pickups_after_bb,
        "Captain Flynt kill must spawn dedicated CaptainFlynt boss loot"
    );

    // 4. Hammerlock's Liar's Berg starter shield gift on SouthernShelf_P:
    //    Seed `FLAG_LIARS_BERG_CLEARED` + `MISSION_CLEANING_UP_THE_BERG = ReadyToTurnIn` (after
    //    clearing the Liar's Berg bandits) and press Interact `[E]` facing Sir Hammerlock!
    let mut hl_save = CampaignSaveState::default();
    hl_save.story_flags.push(FLAG_LIARS_BERG_CLEARED.to_string());
    let _ = hl_save.record_boss_intro_shown(BOSS_ID_SIR_HAMMERLOCK);
    hl_save
        .mission_progress
        .entry(MISSION_CLEANING_UP_THE_BERG.to_string())
        .or_default()
        .status = MissionSaveStatus::ReadyToTurnIn;
    let stats_hl = Rc::new(RefCell::new(PlayStats::default()));
    let mut hl_sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        stats_hl,
    )
    .with_map_name("SouthernShelf_P")
    .with_campaign_save(hl_save);
    assert!(!hl_sim.hammerlock_starter_shield_gifted());
    assert!(hl_sim.inventory().equipped_gear[GearSlotKind::Shield.index()].is_none());

    let hl_pos = hl_sim
        .early_campaign()
        .and_then(|ec| ec.actor_position("sir_hammerlock"))
        .expect("Sir Hammerlock anchor in SouthernShelf_P");
    hl_sim = hl_sim.with_camera_pose_deg([hl_pos[0] - 40.0, hl_pos[1], hl_pos[2] + 154.0, 0.0, 0.0, 0.0]);
    step_idle(&mut hl_sim, 2);
    let mut act_e = PlayActions::default();
    act_e.interact = true;
    let _ = hl_sim
        .step(&[HostCommand::PlayActions(act_e)], FRAME_60)
        .expect("hammerlock interact");
    assert!(
        hl_sim.hammerlock_starter_shield_gifted(),
        "Completing Hammerlock's Liar's Berg objective must grant the starter shield (hl_pos={hl_pos:?}, player={:?}, berg={:?})",
        hl_sim.mover().location,
        hl_sim.early_campaign().map(|ec| ec.save_state().mission_status(MISSION_CLEANING_UP_THE_BERG))
    );
    assert!(
        hl_sim.inventory().equipped_gear[GearSlotKind::Shield.index()].is_some(),
        "Hammerlock's Liar's Berg reward must equip a starter shield"
    );
    assert!(hl_sim.host_max_shield() > 0.0);
    // Second interact must NOT double-gift or drop duplicate shields.
    let pickups_after_first = hl_sim.loot().pickups().len();
    let _ = hl_sim
        .step(&[HostCommand::PlayActions(act_e)], FRAME_60)
        .expect("hammerlock second interact");
    assert_eq!(
        hl_sim.loot().pickups().len(),
        pickups_after_first,
        "Hammerlock must never double-gift starter shield"
    );
}

// ================================================================================================
// TEST 4: Live FFYL Second Wind 1.5s Invulnerability Grace & Floored 7% New-U Cash Fee
// ================================================================================================

#[test]
fn wave6_second_wind_invuln_grace_and_floored_7pct_new_u_fee() {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut fast_down = HostPlayDownRuntime::new(HostPlayDownConfig::default());
    fast_down.set_speed_mode(RespawnSpeedMode::FastWarp);

    let pistol = synthetic_weapon_slot(
        "FFYL Repeater",
        WeaponFamily::Pistol,
        WeaponFireKind::InstantHit,
        DamageElement::Normal,
        500.0,
    );
    // Fast-firing hostile skirmisher ahead: downs Maya, then Maya shoots it while downed for Second Wind!
    let mut skirm = SanctuaryRangeCombatant::new_hostile_skirmisher([240.0, 0.0, 82.0]);
    skirm.hp = 40.0;
    skirm.max_hp = 40.0;
    skirm.attack_interval_sec = 0.05;
    skirm.attack_cooldown_sec = 0.02;
    skirm.attack_damage = 500.0;
    let mut range = SanctuaryRangeCombatState::empty();
    range.spawn_combatant(skirm);

    // Adjacent melee Psycho ready to strike Maya immediately after Second Wind recovery.
    let mut director = WorldEncounterDirector::new(Vec::new(), 0xFF71_0004);
    let _ = director.spawn_scripted_enemy(
        scripted_spawn("sw_psycho", [110.0, 80.0, 82.0], WorldEnemyKind::PsychoMelee, 1, 500.0, None),
        None,
    );

    let mut sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover_aimed_at(0.0, 0.0, [240.0, 0.0, 82.0]),
        None,
        stats,
    )
        .with_host_health(40.0, 100.0)
        .with_host_shield(0.0, 60.0, 4.0, 20.0)
        .with_loadout(PlayLoadout::new(vec![pistol]))
        .with_host_down_runtime(fast_down)
        .with_sanctuary_range(range)
        .with_world_encounters(director);

    // Let the skirmisher down Maya into FFYL (`DownPhase::Downed`; starting at 40% HP bypasses
    // Health Gate so a single hit triggers FFYL immediately).
    for _ in 0..40 {
        let _ = sim.step(&[], FRAME_60).expect("wait down");
        if sim.host_down().phase() == DownPhase::Downed {
            break;
        }
    }
    assert_eq!(
        sim.host_down().phase(),
        DownPhase::Downed,
        "skirmisher must down Maya (hp={}, sh={}, phase={:?})",
        sim.host_health(),
        sim.host_shield(),
        sim.host_down().phase()
    );

    // Shoot the skirmisher while downed to trigger a genuine live Second Wind!
    for _ in 0..20 {
        let _ = sim
            .step(&[HostCommand::Play(play_input_fire(true))], FRAME_60)
            .expect("shoot for second wind");
        if sim.host_down().phase() == DownPhase::Alive {
            break;
        }
    }
    assert_eq!(sim.host_down().phase(), DownPhase::Alive);
    assert!(
        sim.is_second_wind_invulnerable(),
        "Second Wind must arm the 1.5 s invulnerability grace window"
    );
    assert!(
        sim.second_wind_invuln_remaining_sec() <= HOST_PLAY_SECOND_WIND_INVULN_SEC
            && sim.second_wind_invuln_remaining_sec() > 1.3,
        "Second Wind invuln remaining must start at ~1.5 s (got {})",
        sim.second_wind_invuln_remaining_sec()
    );

    // During the 1.5 s invulnerability grace window, melee hits from the adjacent Psycho deal 0 damage!
    let hp_after_sw = sim.host_health();
    let sh_after_sw = sim.host_shield();
    step_idle(&mut sim, 45); // 0.75 s (< 1.5 s)
    assert!(sim.is_second_wind_invulnerable());
    assert!(
        sim.host_health() >= hp_after_sw - 1e-3 && sim.host_shield() >= sh_after_sw - 1e-3,
        "Incoming damage during 1.5 s Second Wind invuln grace must be ignored"
    );

    // Advance past 1.5 s -> invulnerability expires cleanly.
    step_idle(&mut sim, 60); // +1.0 s (total 1.75 s > 1.5 s)
    assert!(
        !sim.is_second_wind_invulnerable(),
        "Second Wind invulnerability must expire after 1.5 s"
    );

    // Floored 7% New-U cash fee on death respawn:
    // Case A: $14 -> floor(14 * 7 / 100) = $0 (half-up would have charged $1!).
    // Case B: $1005 -> floor(1005 * 7 / 100) = $70 -> $935 remaining.
    for (start_cash, expected_fee, expected_rem) in [(14_u32, 0_u32, 14_u32), (1005_u32, 70_u32, 935_u32)] {
        let stats_fee = Rc::new(RefCell::new(PlayStats::default()));
        let mut down_cfg = HostPlayDownConfig::default();
        down_cfg.base_ffyl_duration_sec = 0.5;
        down_cfg.min_ffyl_duration_sec = 0.5;
        let mut down_rt = HostPlayDownRuntime::new(down_cfg);
        down_rt.set_speed_mode(RespawnSpeedMode::FastWarp);

        let mut killer = SanctuaryRangeCombatant::new_hostile_skirmisher([200.0, 0.0, 82.0]);
        killer.attack_interval_sec = 0.05;
        killer.attack_cooldown_sec = 0.02;
        killer.attack_damage = 500.0;
        let mut killer_range = SanctuaryRangeCombatState::empty();
        killer_range.spawn_combatant(killer);

        let mut sim_fee = PlayWorld::new(flat_floor_world(), standing_mover(0.0, 0.0), None, stats_fee)
            .with_host_health(40.0, 100.0)
            .with_host_shield(0.0, 0.0, 4.0, 10.0)
            .with_host_down_runtime(down_rt)
            .with_sanctuary_range(killer_range)
            .with_money(start_cash);
        for _ in 0..360 {
            let _ = sim_fee.step(&[], FRAME_60).expect("step death & respawn");
            if sim_fee.last_respawn_cost_notice().is_some() {
                break;
            }
        }
        let notice = sim_fee
            .last_respawn_cost_notice()
            .expect("respawn cost notice emitted");
        assert_eq!(
            notice.fee, expected_fee,
            "Floored 7% fee on ${start_cash} must be ${expected_fee}"
        );
        assert_eq!(sim_fee.player_money(), expected_rem);
    }
}

// ================================================================================================
// TEST 5: Live `FirstHourChallengeKind` Progress Tracking & `HudToastKind::BadassRank` Toasts
// ================================================================================================

#[test]
fn wave6_first_hour_badass_challenges_and_rank_up_toast_live() {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let containers = LootContainerRegistry::from_placements([LootContainerPlacement {
        object_path: "Test.AmmoCrate_0".to_string(),
        kind: LootContainerKind::AmmoCrate,
        pos: [2_120.0, 2_000.0, 140.0],
        yaw_rad: 0.0,
    }]);

    let mut director = WorldEncounterDirector::new(Vec::new(), 0xBA0A_0005);
    let _ = director.spawn_scripted_enemy(
        scripted_spawn(
            "roadkill_monglet",
            [650.0, 0.0, 82.0],
            WorldEnemyKind::BullymongMonglet,
            1,
            10.0,
            None,
        ),
        None,
    );

    let mut sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover(2_000.0, 2_000.0),
        None,
        stats,
    )
        .with_map_name("Ice_P")
        .with_loot_containers(containers)
        .with_world_encounters(director);

    // 1. Open loot container directly ahead via Interact `[E]` -> advances `LootContainersOpened`.
    let mut act_open = PlayActions::default();
    act_open.interact = true;
    let _ = sim
        .step(&[HostCommand::PlayActions(act_open)], FRAME_60)
        .expect("open container");
    let opened_count = sim
        .challenge_tracker()
        .challenges()
        .iter()
        .find(|c| c.id == FirstHourChallengeKind::LootContainersOpened.id())
        .map_or(0, |c| c.progress);
    assert!(
        opened_count >= 1,
        "Opening a loot container must advance LootContainersOpened challenge (got {opened_count}, containers={:?}, eye={:?})",
        sim.loot_containers().containers().iter().map(|c| (c.id, c.pos, c.is_closed())).collect::<Vec<_>>(),
        sim.mover().eye()
    );

    // 2. Three Horns (`Ice_P`) Outrunner vehicle roadkill -> advances `VehicleRoadkills` (tier 1 = 1!)
    //    AND awards Badass Rank + enqueues `HudToastKind::BadassRank` on `hud_toast_queue`!
    let _ = sim.vehicles_mut().socket_power_core();
    let v_idx = sim
        .vehicles_mut()
        .deploy_vehicle(
            0,
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            6,
        )
        .expect("deploy outrunner");
    if let Some(v) = sim.vehicles_mut().vehicles.get_mut(v_idx) {
        v.position = [100.0, 0.0, 12.0];
        v.yaw_rad = 0.0;
        v.velocity = [1_200.0, 0.0, 0.0];
        v.speed_uu = 1_200.0;
        let _ = v.enter_driver();
    }
    sim.vehicles_mut().active_vehicle_idx = Some(v_idx);
    let mut saw_bar_toast = false;
    for _ in 0..45 {
        let _ = sim
            .step(&[HostCommand::Play(play_input_drive(true, true))], FRAME_60)
            .expect("drive roadkill");
        if sim
            .hud_toast_queue()
            .active()
            .is_some_and(|t| t.kind == HudToastKind::BadassRank)
        {
            saw_bar_toast = true;
        }
    }
    let roadkills = sim
        .challenge_tracker()
        .challenges()
        .iter()
        .find(|c| c.id == FirstHourChallengeKind::VehicleRoadkills.id())
        .map_or(0, |c| c.progress);
    assert!(
        roadkills >= 1,
        "Three Horns Outrunner ram kill must advance VehicleRoadkills challenge (got {roadkills})"
    );
    assert!(
        sim.challenge_tracker().badass_rank() > 0,
        "Completing VehicleRoadkills Tier 1 must award Badass Rank"
    );
    assert!(
        saw_bar_toast,
        "Challenge tier completion must enqueue HudToastKind::BadassRank onto hud_toast_queue"
    );
}

// ================================================================================================
// TEST 6: Live `DirectionalDamageArcState` & `FloatingDamageNumberFeed` (`CRITICAL!`, elemental)
// ================================================================================================

#[test]
fn wave6_live_directional_damage_arc_and_floating_damage_number_feed() {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let incendiary_pistol = synthetic_weapon_slot(
        "Fire Crit Pistol",
        WeaponFamily::Pistol,
        WeaponFireKind::InstantHit,
        DamageElement::Fire,
        55.0,
    );
    let mut director = WorldEncounterDirector::new(Vec::new(), 0xD4A6_0006);
    let _ = director.spawn_scripted_enemy(
        scripted_spawn("arc_target", [180.0, 0.0, 82.0], WorldEnemyKind::MarauderRanged, 3, 800.0, None),
        None,
    );
    let _ = director.spawn_scripted_enemy(
        scripted_spawn("arc_flanker", [0.0, 120.0, 82.0], WorldEnemyKind::PsychoMelee, 3, 500.0, None),
        None,
    );

    let mut sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover_aimed_at(0.0, 0.0, [180.0, 0.0, 146.0]),
        None,
        stats,
    )
        .with_host_health(1_000.0, 1_000.0)
        .with_loadout(PlayLoadout::new(vec![incendiary_pistol]))
        .with_world_encounters(director);
    step_idle(&mut sim, 2);

    let mut saw_incendiary_feed = false;
    let mut saw_crit_label = false;
    let mut saw_arc = false;
    for tick in 0..180 {
        let snap = sim
            .step(&[HostCommand::Play(play_input_fire(tick < 20))], FRAME_60)
            .expect("combat step");
        for entry in sim.hud_damage_number_feed().active() {
            if entry.element == DamageNumberElement::Incendiary && entry.amount > 0 {
                saw_incendiary_feed = true;
            }
            if entry.critical && entry.label().contains("CRITICAL!") {
                saw_crit_label = true;
            }
        }
        if !sim.hud_damage_arcs().active().is_empty() && !snap.directional_damage.is_empty() {
            saw_arc = true;
        }
        if saw_incendiary_feed && saw_crit_label && saw_arc {
            break;
        }
    }
    assert!(
        saw_incendiary_feed,
        "Live elemental hits must populate hud_damage_number_feed with elemental hues"
    );
    assert!(
        saw_crit_label,
        "Live headshots must emit CRITICAL! label on hud_damage_number_feed"
    );
    assert!(
        saw_arc,
        "Live incoming enemy damage must populate hud_damage_arcs alongside Snapshot::directional_damage"
    );

    // Clear enemies and let both feeds decay cleanly over ~1.3 s.
    sim = sim.with_world_encounters(WorldEncounterDirector::new(Vec::new(), 1));
    step_idle(&mut sim, 80);
    assert!(
        sim.hud_damage_arcs().active().is_empty(),
        "Directional damage arcs must decay to empty after lifetime"
    );
    assert!(
        sim.hud_damage_number_feed().active().is_empty(),
        "Floating damage number feed must decay to empty after lifetime"
    );
}

// ================================================================================================
// TEST 7: Live Pre-Landing Jump Buffer (`PlayerMovementController`) & Outrunner
//         `digistruct_progress` + 4-Wheel Suspension Stepping
// ================================================================================================

#[test]
fn wave6_jump_buffer_and_outrunner_digistruct_and_suspension() {
    // 7a. Pre-landing jump buffer: start Maya slightly airborne falling toward floor z=0.
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let params = MovementParams::maya();
    let airborne_z = params.shape.half_height() + 22.0; // ~0.07 s to touchdown at vz=-320
    let mut mover = Mover::spawn(params, [0.0, 0.0, airborne_z], Rotator::new(0, 0, 0));
    mover.physics = Physics::Falling;
    mover.velocity = [0.0, 0.0, -320.0];

    let mut sim = PlayWorld::new(flat_floor_world(), mover, None, stats);
    // Tap Jump while STILL airborne (Falling), then release Jump before landing!
    let _ = sim
        .step(&[HostCommand::Play(play_input_jump(true))], FRAME_60)
        .expect("airborne jump tap");
    assert!(
        sim.jump_buffer_remaining_sec() > 0.0
            && sim.jump_buffer_remaining_sec() <= JUMP_BUFFER_WINDOW_SEC,
        "Airborne jump press must arm PlayerMovementController pre-landing jump buffer (got {})",
        sim.jump_buffer_remaining_sec()
    );

    // Release jump and step until Maya lands and immediately auto-jumps from the buffer!
    let mut launched_from_buffer = false;
    for _ in 0..20 {
        let _ = sim
            .step(&[HostCommand::Play(play_input_jump(false))], FRAME_60)
            .expect("land and bounce");
        if sim.movement_controller().mover.velocity[2] > 200.0 {
            launched_from_buffer = true;
            break;
        }
    }
    assert!(
        launched_from_buffer,
        "Buffered pre-landing jump must fire immediately upon touchdown without a second Space press"
    );

    // 7b. Outrunner Catch-A-Ride digistruct_progress (`0.0 -> 1.0`) & 4-wheel suspension stepping.
    let stats_v = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim_v = PlayWorld::new(flat_floor_world(), standing_mover(0.0, 0.0), None, stats_v)
        .with_map_name("Ice_P");
    let _ = sim_v.vehicles_mut().socket_power_core();
    let station_pos = sim_v.vehicles().stations[0].position;
    let _ = sim_v
        .vehicles_mut()
        .deploy_vehicle(
            0,
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            6,
        )
        .expect("deploy outrunner");
    let initial_prog = sim_v.vehicles().vehicles[0].digistruct_progress();
    assert!(
        initial_prog < 0.05 && sim_v.vehicles().vehicles[0].is_digistructing(),
        "Newly deployed Outrunner must start digistruct materialization at 0.0 (got {initial_prog})"
    );
    // Step 0.5 s -> partially materialized (`0.0 < prog < 1.0`).
    step_idle(&mut sim_v, 30);
    let mid_prog = sim_v.vehicles().vehicles[0].digistruct_progress();
    assert!(
        mid_prog > 0.20 && mid_prog < 0.95,
        "Outrunner digistruct_progress must advance smoothly during PlayWorld::step (got {mid_prog})"
    );
    // Step another 1.0 s -> fully materialized (`1.0`).
    step_idle(&mut sim_v, 60);
    let final_prog = sim_v.vehicles().vehicles[0].digistruct_progress();
    assert!(
        (final_prog - 1.0).abs() < 1e-4 && !sim_v.vehicles().vehicles[0].is_digistructing(),
        "Outrunner digistruct_progress must complete cleanly at 1.0 (got {final_prog})"
    );
    // Enter & drive over floor collision so 4-wheel spring-damper suspension updates cleanly.
    if let Some(v) = sim_v.vehicles_mut().vehicles.get_mut(0) {
        v.position = [station_pos[0], station_pos[1], 40.0];
        let _ = v.enter_driver();
    }
    sim_v.vehicles_mut().active_vehicle_idx = Some(0);
    for _ in 0..30 {
        let _ = sim_v
            .step(&[HostCommand::Play(play_input_drive(true, false))], FRAME_60)
            .expect("drive outrunner");
    }
    let comp = sim_v.vehicles().vehicles[0].wheel_compression_uu();
    assert!(
        comp.iter().all(|c| c.is_finite()),
        "Outrunner 4-wheel suspension compression must stay finite during live driving (got {comp:?})"
    );
}
