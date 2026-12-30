//! Wave 39 E2E tests: Live `PlayWorld` integration of PR #1521 Southern Shelf optional
//! sidequests (`fur_sample_*` interactables, Hammerlock/Claptrap accept & turn-in rewards),
//! Sanctuary 6-NPC Hub Tour `[E]` prompts & completion rewards, map isolation / travel reset /
//! ABA-safe `Weak` pruning, and live target/boss elemental proc bitmask reflection.
//!
//! Pure-CPU synthetic CI tests (zero `wgpu`, zero raw `.sin()`/`.cos()`/`.sqrt()`, zero real-game
//! files, zero N6 float formatters). Synthetic fixtures only (`AGENTS.md` Rule 9). Host tunings
//! remain `UNVERIFIED` against `Borderlands2.exe` (`AGENTS.md` Rule 7).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_core::num::{cos_f64, sin_f64};
use ow_core::units::Rotator;
use ow_host::ai::{WorldEncounterDirector, WorldEnemyKind, WorldEnemySpawnPoint};
use ow_host::audio::cues::PlayAudioCue;
use ow_host::early_campaign::{
    CookedAnchorPose, CookedSanctuaryAnchors, FLAG_HAMMERLOCK_MET, MISSION_BEST_MINION_EVER,
    MISSION_CLEANING_UP_THE_BERG,
};
use ow_host::movement::{Brush, CollisionWorld, MovementParams, Mover};
use ow_host::pause_movie::VaultHunterClass;
use ow_host::play::{ActionBridge, PlayStats, PlayWorld};
use ow_host::sim::{HostCommand, PlayActions, PlayInput, Simulation, Snapshot};
use ow_host::weapon_firing_data::{DamageElement, StatusEffectSpec};
use ow_save::{CampaignSaveState, MissionSaveStatus};

const TICK_DT: Duration = Duration::from_micros(16_667);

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
        [-12_000.0, -12_000.0, -64.0],
        [12_000.0, 12_000.0, 0.0],
        1,
    )])
}

fn idle_cmd() -> HostCommand {
    HostCommand::Play(PlayInput::default())
}

fn interact_cmds() -> [HostCommand; 2] {
    [
        idle_cmd(),
        HostCommand::PlayActions(PlayActions::new(true, false, false)),
    ]
}

fn step_n(world: &mut PlayWorld, cmds: &[HostCommand], ticks: usize) -> Snapshot {
    let mut last = world.step(cmds, TICK_DT).expect("step");
    for _ in 1..ticks {
        last = world.step(&[idle_cmd()], TICK_DT).expect("step");
    }
    last
}

fn make_map_world(
    map_name: &str,
    level: u32,
    money: u32,
) -> (PlayWorld, ActionBridge, Rc<RefCell<PlayStats>>) {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let params = MovementParams::maya();
    let mover = Mover::spawn(
        params,
        [0.0, 0.0, params.shape.half_height() + 2.0],
        Rotator::default(),
    );
    let bridge = ActionBridge::default();
    let mut world = PlayWorld::new(flat_floor_world(), mover, None, stats.clone())
        .with_action_bridge(bridge.clone())
        .with_map_name(map_name)
        .with_player_level(level);
    world.select_vault_hunter(VaultHunterClass::Siren);
    world.set_player_money(money);
    (world, bridge, stats)
}

fn current_xp(world: &PlayWorld, map_name: &str) -> i64 {
    world.export_host_save(0, map_name).character.experience
}

fn teleport_facing_target(world: &mut PlayWorld, target_feet: [f32; 3], dist_uu: f64, yaw_rad: f64) {
    let half_h = MovementParams::maya().shape.half_height();
    let dx = cos_f64(yaw_rad) * dist_uu;
    let dy = sin_f64(yaw_rad) * dist_uu;
    let loc = [
        f64::from(target_feet[0]) - dx,
        f64::from(target_feet[1]) - dy,
        f64::from(target_feet[2]) + half_h + 2.0,
    ];
    let yaw_rot = ((yaw_rad * (65536.0 / std::f64::consts::TAU)).round() as i32) & 0xFFFF;
    let mover = world.mover_mut();
    mover.location = loc;
    mover.velocity = [0.0, 0.0, 0.0];
    mover.view = Rotator {
        pitch: 0,
        yaw: yaw_rot,
        roll: 0,
    };
}

fn make_southern_shelf_post_intro_world(
    level: u32,
    money: u32,
) -> (PlayWorld, ActionBridge, Rc<RefCell<PlayStats>>) {
    let mut save = CampaignSaveState::default();
    save.mark_story_flag(FLAG_HAMMERLOCK_MET);
    save.complete_mission(MISSION_CLEANING_UP_THE_BERG);
    save.start_mission(MISSION_BEST_MINION_EVER, true);
    let (base, bridge, stats) = make_map_world("SouthernShelf_P", level, money);
    let mut world = base.with_campaign_save(save);
    let _ = step_n(&mut world, &[idle_cmd()], 2);
    (world, bridge, stats)
}

#[test]
fn wave39_southern_shelf_live_fur_samples_hammerlock_accept_turnin_and_priority() {
    let (mut world, _bridge, stats) = make_southern_shelf_post_intro_world(5, 100);

    assert_eq!(
        world.southern_shelf_optional_quest_live_snapshot(),
        Some((false, 0, 4, None, false))
    );
    assert_eq!(world.sanctuary_hub_tour_live_snapshot(), None);
    assert_eq!(world.southern_shelf_fur_reward_item(), None);

    // 1. Approach Sir Hammerlock: optional quest prompt appears after main-story unlock.
    let hl_pos = world
        .early_campaign()
        .and_then(|ec| ec.actor_position("sir_hammerlock"))
        .expect("sir_hammerlock on SouthernShelf_P");
    teleport_facing_target(&mut world, hl_pos, 55.0, 0.0);
    let snap_hl_prompt = step_n(&mut world, &[idle_cmd()], 2);
    assert_eq!(
        snap_hl_prompt.interact_prompt.as_deref(),
        Some("[E] Accept: Fur Collection")
    );

    // Live [E] at Hammerlock accepts Fur Collection & emits feedback toast + MissionAccept cue.
    let snap_accept = step_n(&mut world, &interact_cmds(), 1);
    assert_eq!(
        world.southern_shelf_optional_quest_live_snapshot(),
        Some((true, 0, 4, None, false))
    );
    assert!(
        snap_accept
            .extra_audio_cues
            .contains(&PlayAudioCue::MissionAccept)
            || world
                .drain_pending_audio_cues()
                .contains(&PlayAudioCue::MissionAccept),
        "accepting Fur Collection must emit MissionAccept cue"
    );
    assert!(
        world
            .sidequest_last_feedback()
            .as_deref()
            .is_some_and(|s| s.contains("FUR COLLECTION"))
    );

    // 2. Register 4 world-space Bullymong fur samples (`fur_sample_1..4`) cleanly spaced away from NPCs.
    let sample_locs: [[f64; 3]; 4] = [
        [-1_200.0, 0.0, 72.0],
        [-1_600.0, 0.0, 72.0],
        [-2_000.0, 0.0, 72.0],
        [-2_400.0, 0.0, 72.0],
    ];
    for (idx, loc) in sample_locs.iter().enumerate() {
        let id = format!("fur_sample_{}", idx + 1);
        assert!(world.register_fur_sample_interactable(id, *loc, 180.0));
    }
    assert_eq!(world.fur_sample_interactables().len(), 4);

    // Priority check: Quick-Change station at same spot takes priority over fur_sample_1!
    assert!(world.register_quick_change_station(
        "Liar's Berg Quick-Change",
        sample_locs[0],
        220.0,
    ));
    teleport_facing_target(
        &mut world,
        [sample_locs[0][0] as f32, sample_locs[0][1] as f32, 0.0],
        40.0,
        0.0,
    );
    let snap_qc_priority = step_n(&mut world, &[idle_cmd()], 1);
    assert_eq!(
        snap_qc_priority.interact_prompt.as_deref(),
        Some("[E] QUICK-CHANGE: LIAR'S BERG QUICK-CHANGE"),
        "Quick-Change station must retain higher [E] prompt priority than fur_sample_*"
    );
    world.clear_quick_change_stations();

    // 3. Collect all 4 fur samples via live [E] presses in PlayWorld::step.
    for (idx, loc) in sample_locs.iter().enumerate() {
        let expected = (idx + 1) as u8;
        teleport_facing_target(
            &mut world,
            [loc[0] as f32, loc[1] as f32, 0.0],
            35.0,
            0.0,
        );
        let prompt_snap = step_n(&mut world, &[idle_cmd()], 1);
        let expected_prompt = format!("[E] Collect Bullymong Fur ({expected}/4)");
        assert_eq!(
            prompt_snap.interact_prompt.as_deref(),
            Some(expected_prompt.as_str())
        );

        let uses_before = stats.borrow().interact_uses;
        let pick_snap = step_n(&mut world, &interact_cmds(), 1);
        assert!(stats.borrow().interact_uses > uses_before);
        assert!(
            pick_snap
                .extra_audio_cues
                .contains(&PlayAudioCue::MissionObjective)
                || world
                    .drain_pending_audio_cues()
                    .contains(&PlayAudioCue::MissionObjective)
        );
        assert_eq!(
            world.southern_shelf_optional_quest_live_snapshot(),
            Some((true, expected, 4, None, false))
        );

        // Prompt clears immediately after collecting this sample.
        let post_snap = step_n(&mut world, &[idle_cmd()], 1);
        assert!(post_snap.interact_prompt.is_none());
    }

    // 4. Turn in to Sir Hammerlock via live [E] -> XP (+150), cash (+60), reward item feedback.
    let xp_before = current_xp(&world, "SouthernShelf_P");
    let money_before = world.player_money();
    teleport_facing_target(&mut world, hl_pos, 55.0, 0.0);
    let snap_turnin_prompt = step_n(&mut world, &[idle_cmd()], 2);
    assert_eq!(
        snap_turnin_prompt.interact_prompt.as_deref(),
        Some("[E] Turn In: Fur Collection (Sir Hammerlock)")
    );

    let snap_turnin = step_n(&mut world, &interact_cmds(), 1);
    assert_eq!(current_xp(&world, "SouthernShelf_P"), xp_before + 150);
    assert_eq!(world.player_money(), money_before + 60);
    assert_eq!(
        world.southern_shelf_optional_quest_live_snapshot(),
        Some((true, 4, 4, Some("hammerlock"), false))
    );
    assert_eq!(
        world.southern_shelf_fur_reward_item(),
        Some("hammerlock_precision_reward")
    );
    assert!(
        snap_turnin
            .extra_audio_cues
            .contains(&PlayAudioCue::MissionComplete)
            || world
                .drain_pending_audio_cues()
                .contains(&PlayAudioCue::MissionComplete)
    );
    assert!(
        world
            .sidequest_last_feedback()
            .as_deref()
            .is_some_and(|s| s.contains("hammerlock_precision_reward"))
    );

    // Repeat [E] at Hammerlock is strictly idempotent (zero duplicate XP/cash).
    let _ = step_n(&mut world, &interact_cmds(), 1);
    assert_eq!(current_xp(&world, "SouthernShelf_P"), xp_before + 150);
    assert_eq!(world.player_money(), money_before + 60);
}

#[test]
fn wave39_southern_shelf_live_fur_turnin_claptrap_branch() {
    let (mut world, _bridge, _stats) = make_southern_shelf_post_intro_world(5, 200);

    for idx in 0..4usize {
        let loc = [-1_000.0 - (idx as f64) * 350.0, 400.0, 72.0];
        assert!(world.register_fur_sample_interactable(
            format!("fur_sample_{}", idx + 1),
            loc,
            180.0,
        ));
        teleport_facing_target(&mut world, [loc[0] as f32, loc[1] as f32, 0.0], 30.0, 0.0);
        let _ = step_n(&mut world, &interact_cmds(), 1);
    }
    assert_eq!(
        world.southern_shelf_optional_quest_live_snapshot(),
        Some((true, 4, 4, None, false))
    );

    let ct_pos = world
        .early_campaign()
        .and_then(|ec| ec.actor_position("claptrap"))
        .expect("claptrap on SouthernShelf_P");
    teleport_facing_target(&mut world, ct_pos, 55.0, 0.0);
    let prompt_snap = step_n(&mut world, &[idle_cmd()], 2);
    assert_eq!(
        prompt_snap.interact_prompt.as_deref(),
        Some("[E] Turn In: Fur Collection (Claptrap)")
    );

    let xp_before = current_xp(&world, "SouthernShelf_P");
    let money_before = world.player_money();
    let _ = step_n(&mut world, &interact_cmds(), 1);
    assert_eq!(current_xp(&world, "SouthernShelf_P"), xp_before + 150);
    assert_eq!(world.player_money(), money_before + 60);
    assert_eq!(
        world.southern_shelf_optional_quest_live_snapshot(),
        Some((true, 4, 4, Some("claptrap"), false))
    );
    assert_eq!(
        world.southern_shelf_fur_reward_item(),
        Some("claptrap_novelty_reward")
    );

    // Main-story mission remains active and untouched.
    let main_status = world
        .early_campaign()
        .map(|ec| ec.save_state().mission_status(MISSION_BEST_MINION_EVER));
    assert_eq!(main_status, Some(MissionSaveStatus::Active));
}

#[test]
fn wave39_sanctuary_6_npc_hub_tour_live_prompts_rewards_and_idempotency() {
    let anchors = CookedSanctuaryAnchors {
        zed: Some(CookedAnchorPose::new([600.0, 0.0, 0.0], 0.0)),
        marcus: Some(CookedAnchorPose::new([1_200.0, 0.0, 0.0], 0.0)),
        moxxi: Some(CookedAnchorPose::new([1_800.0, 0.0, 0.0], 0.0)),
        scooter: Some(CookedAnchorPose::new([2_400.0, 0.0, 0.0], 0.0)),
        crazy_earl: Some(CookedAnchorPose::new([3_000.0, 0.0, 0.0], 0.0)),
        roland: Some(CookedAnchorPose::new([3_600.0, 0.0, 0.0], 0.0)),
        ..CookedSanctuaryAnchors::default()
    };
    let (base_world, _bridge, _stats) = make_map_world("Sanctuary_P", 8, 500);
    let mut world = base_world.with_cooked_sanctuary_anchors(anchors);
    let _ = step_n(&mut world, &[idle_cmd()], 2);

    assert_eq!(world.southern_shelf_optional_quest_live_snapshot(), None);
    assert_eq!(
        world.sanctuary_hub_tour_live_snapshot(),
        Some((
            0,
            6,
            false,
            Some("crimson_hq_briefing"),
            "Meet the command team inside headquarters",
        ))
    );

    let visits = [
        ("dr_zed", "Clinic Introduction"),
        ("marcus", "Firing Range Check-In"),
        ("moxxi", "Lounge Visit"),
        ("scooter", "Garage Visit"),
        ("crazy_earl", "Black Market Door"),
        ("roland", "Headquarters Briefing"),
    ];

    let start_xp = current_xp(&world, "Sanctuary_P");
    let start_money = world.player_money();

    for (idx, (npc_id, expected_label)) in visits.iter().enumerate() {
        let pos = world
            .early_campaign()
            .and_then(|ec| ec.actor_position(npc_id))
            .unwrap_or_else(|| panic!("expected Sanctuary hub NPC '{npc_id}'"));
        teleport_facing_target(&mut world, pos, 55.0, 0.0);
        let prompt_snap = step_n(&mut world, &[idle_cmd()], 2);
        let prompt = prompt_snap
            .interact_prompt
            .as_deref()
            .unwrap_or_else(|| panic!("expected [E] prompt near '{npc_id}'"));
        assert!(
            prompt.contains(expected_label),
            "expected prompt for '{npc_id}' to contain '{expected_label}', got '{prompt}'"
        );

        let xp_before = current_xp(&world, "Sanctuary_P");
        let money_before = world.player_money();
        let snap_done = step_n(&mut world, &interact_cmds(), 1);
        let completed = idx + 1;
        let expected_xp_gain = if completed == 6 { 50 + 250 } else { 50 };
        let expected_money_gain = if completed == 6 { 25 + 125 } else { 25 };
        assert_eq!(
            current_xp(&world, "Sanctuary_P"),
            xp_before + expected_xp_gain,
            "beat {completed} ({npc_id}) XP gain"
        );
        assert_eq!(
            world.player_money(),
            money_before + expected_money_gain,
            "beat {completed} ({npc_id}) cash gain"
        );
        if completed == 6 {
            assert!(
                snap_done
                    .extra_audio_cues
                    .contains(&PlayAudioCue::MissionComplete)
                    || world
                        .drain_pending_audio_cues()
                        .contains(&PlayAudioCue::MissionComplete)
            );
        }
    }

    assert_eq!(current_xp(&world, "Sanctuary_P"), start_xp + 550);
    assert_eq!(world.player_money(), start_money + 275);
    assert_eq!(
        world.sanctuary_hub_tour_live_snapshot(),
        Some((6, 6, true, None, "Sanctuary hub onboarding complete"))
    );
    assert!(
        world
            .sidequest_last_feedback()
            .as_deref()
            .is_some_and(|s| s.contains("SANCTUARY HUB TOUR COMPLETE (6/6)"))
    );

    // Repeat [E] on all 6 NPCs is strictly idempotent: zero extra XP/cash and beat suffix cleared.
    for (npc_id, cleared_label) in visits {
        let pos = world
            .early_campaign()
            .and_then(|ec| ec.actor_position(npc_id))
            .expect("npc");
        teleport_facing_target(&mut world, pos, 55.0, 0.0);
        let prompt_snap = step_n(&mut world, &[idle_cmd()], 2);
        let prompt = prompt_snap.interact_prompt.as_deref().expect("repeat prompt");
        assert!(
            !prompt.contains(cleared_label),
            "completed beat label '{cleared_label}' must clear from repeat prompt: '{prompt}'"
        );
        let _ = step_n(&mut world, &interact_cmds(), 1);
    }
    assert_eq!(current_xp(&world, "Sanctuary_P"), start_xp + 550);
    assert_eq!(world.player_money(), start_money + 275);
}

#[test]
fn wave39_map_isolation_invalid_inputs_and_weak_pruning() {
    // 1. Strict map isolation: non-SouthernShelf maps reject fur samples and return None snapshots.
    for map in ["Glacial_P", "Ice_P", "Sanctuary_P"] {
        let (mut w, _, _) = make_map_world(map, 4, 100);
        let _ = step_n(&mut w, &[idle_cmd()], 1);
        assert!(
            !w.register_fur_sample_interactable("fur_sample_1", [50.0, 0.0, 72.0], 180.0),
            "{map} must reject fur_sample_* registration"
        );
        assert!(w.fur_sample_interact_prompt().is_none(), "{map}");
        assert!(w.southern_shelf_optional_quest_live_snapshot().is_none(), "{map}");
    }

    // 2. Non-Sanctuary maps return None for Sanctuary Hub Tour live snapshot.
    for map in ["Glacial_P", "SouthernShelf_P", "Ice_P"] {
        let (mut w, _, _) = make_map_world(map, 4, 100);
        let _ = step_n(&mut w, &[idle_cmd()], 1);
        assert!(w.sanctuary_hub_tour_live_snapshot().is_none(), "{map}");
    }

    // 3. Invalid IDs and NaN/Inf coordinates are cleanly rejected on SouthernShelf_P.
    let (mut ss, _, _) = make_map_world("SouthernShelf_P", 4, 100);
    assert!(!ss.register_fur_sample_interactable("not_a_fur_prop", [50.0, 0.0, 72.0], 180.0));
    assert!(!ss.register_fur_sample_interactable("fur_sample_nan", [f64::NAN, 0.0, 72.0], 180.0));
    assert!(!ss.register_fur_sample_interactable("fur_sample_inf", [0.0, f64::INFINITY, 72.0], 180.0));
    assert!(ss.fur_sample_interactables().is_empty());

    // 4. ABA-safe Weak pruning: dropping a PlayWorld with registered Wave 39 state prunes it cleanly.
    let baseline_entries = PlayWorld::live_sidequest_world_state_entries();
    {
        let (mut temp, _, _) = make_map_world("SouthernShelf_P", 4, 100);
        assert!(temp.register_fur_sample_interactable("fur_sample_1", [60.0, 0.0, 72.0], 180.0));
        assert!(PlayWorld::live_sidequest_world_state_entries() >= baseline_entries + 1);
    }
    assert_eq!(PlayWorld::live_sidequest_world_state_entries(), baseline_entries);
}

#[test]
fn wave39_live_target_and_boss_elemental_proc_bitmask_reflection() {
    let spawns = vec![
        WorldEnemySpawnPoint {
            id: "target_marauder".to_string(),
            level_name: "TestArena_P".to_string(),
            location: [420.0, 0.0, 72.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::MarauderRanged,
            is_boss: false,
            den_radius_uu: 900.0,
            max_active: 1,
            respawn_delay_sec: 999.0,
            blueprint: None,
        },
        WorldEnemySpawnPoint {
            id: "boss_flynt".to_string(),
            level_name: "TestArena_P".to_string(),
            location: [620.0, 180.0, 72.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::BossCaptainFlynt,
            is_boss: true,
            den_radius_uu: 1_500.0,
            max_active: 1,
            respawn_delay_sec: 999.0,
            blueprint: None,
        },
    ];
    let mut director = WorldEncounterDirector::new(spawns, 42);
    let _ = director.force_activate_encounter("target_marauder", None);
    let _ = director.force_activate_encounter("boss_flynt", None);
    let (base_world, _, _) = make_map_world("TestArena_P", 8, 500);
    let mut world = base_world.with_world_encounters(director);

    // Step once to spawn both enemies; player at origin facing +X aims directly at target_marauder.
    let _ = step_n(&mut world, &[idle_cmd()], 2);

    let (target_id, boss_id) = {
        let dir = world.world_encounters_mut().expect("world_encounters");
        let mut t_id = None;
        let mut b_id = None;
        for (&eid, enemy) in dir.enemies() {
            if enemy.is_boss {
                b_id = Some(eid);
            } else {
                t_id = Some(eid);
            }
        }
        (t_id.expect("regular enemy spawned"), b_id.expect("boss spawned"))
    };

    // Initially zero active procs on both targeted enemy and active boss.
    assert_eq!(world.active_target_elemental_proc_bitmask(), 0);
    assert_eq!(world.active_boss_elemental_proc_bitmask(), 0);
    assert!(!world.active_target_elemental_proc_flags().any());
    assert!(!world.active_boss_elemental_proc_flags().any());

    // Apply Fire + Shock + Corrosive + Slag DoTs via live TargetStatusTracker, plus Explosive proc timer.
    for elem in [
        DamageElement::Fire,
        DamageElement::Shock,
        DamageElement::Corrosive,
        DamageElement::Slag,
    ] {
        assert!(world.apply_status_effect_to_world_enemy(
            target_id,
            StatusEffectSpec {
                element: elem,
                dps: if elem == DamageElement::Slag { 0.0 } else { 1.0 },
                duration_s: 5.0,
                base_chance: 1.0,
            },
            None,
        ));
    }
    assert!(world.record_enemy_explosive_proc(target_id, 0.20));

    let t_flags = world.active_target_elemental_proc_flags();
    assert!(t_flags.fire);
    assert!(t_flags.shock);
    assert!(t_flags.corrosive);
    assert!(t_flags.slag);
    assert!(t_flags.explosive);
    assert_eq!(t_flags.count(), 5);
    assert_eq!(
        t_flags.bitmask(),
        PlayWorld::ELEMENTAL_PROC_BIT_FIRE
            | PlayWorld::ELEMENTAL_PROC_BIT_SHOCK
            | PlayWorld::ELEMENTAL_PROC_BIT_CORROSIVE
            | PlayWorld::ELEMENTAL_PROC_BIT_SLAG
            | PlayWorld::ELEMENTAL_PROC_BIT_EXPLOSIVE
    );
    assert_eq!(world.active_target_elemental_proc_bitmask(), 0b1_1111);

    // Apply Slag + Fire via TargetStatusTracker + Explosive proc timer on boss.
    assert!(world.apply_status_effect_to_world_enemy(
        boss_id,
        StatusEffectSpec {
            element: DamageElement::Slag,
            dps: 0.0,
            duration_s: 6.0,
            base_chance: 1.0,
        },
        None,
    ));
    assert!(world.apply_status_effect_to_world_enemy(
        boss_id,
        StatusEffectSpec {
            element: DamageElement::Fire,
            dps: 1.0,
            duration_s: 6.0,
            base_chance: 1.0,
        },
        None,
    ));
    assert!(world.record_enemy_explosive_proc(boss_id, 1.0));

    let b_flags = world.active_boss_elemental_proc_flags();
    assert!(b_flags.fire);
    assert!(!b_flags.shock);
    assert!(!b_flags.corrosive);
    assert!(b_flags.slag);
    assert!(b_flags.explosive);
    assert_eq!(b_flags.count(), 3);
    assert_eq!(
        world.active_boss_elemental_proc_bitmask(),
        PlayWorld::ELEMENTAL_PROC_BIT_FIRE
            | PlayWorld::ELEMENTAL_PROC_BIT_SLAG
            | PlayWorld::ELEMENTAL_PROC_BIT_EXPLOSIVE
    );

    // Advance 0.30 s (~18 ticks): target's 0.20 s explosive proc timer expires cleanly while DoTs stay active.
    let _ = step_n(&mut world, &[idle_cmd()], 18);
    let t_after = world.active_target_elemental_proc_flags();
    assert!(!t_after.explosive, "expired explosive proc bit must clear cleanly");
    assert!(t_after.fire && t_after.shock && t_after.corrosive && t_after.slag);
    assert_eq!(t_after.count(), 4);
}
