//! Synthetic E2E Verification Suite for Wave 12 #1 — First-Hour Boss Set-Piece Parity:
//! 1. Bad Maw frontal riot-shield block/deflect (dot-product cone, ricochet event + throttled SFX,
//!    flank/rear bypass, splash/explosive bypass, Phaselock bypass, stagger bypass, non-BadMaw unaffected).
//! 2. Captain Flynt burning deck-grate floor hazard (`FlyntDeckBurstTelegraph` windup ->
//!    `FlyntFlameCloakEnraged` active burn -> `FlyntFlameCloakCooldown` cooldown -> windup;
//!    throttled Fire DoT inside bounds; 0 damage jumping above grates, outside bounds, or after death).
//! 3. NaN/Inf/negative-`dt` resilience for both mechanics.
//!
//! AI-assisted (Antigravity / Gemini Helium).
//! Uses exclusively invented synthetic geometry and actors (`AGENTS.md` Rule 9).
//! All host shield angles, hazard bounds, DPS, and tick intervals are **`UNVERIFIED`** stand-ins.

use ow_core::num::{cos_f64, sin_f64};
use ow_host::ai::{
    BAD_MAW_SHIELD_CONE_COS, BAD_MAW_SHIELD_RICOCHET_SFX,
    BAD_MAW_SHIELD_RICOCHET_SFX_COOLDOWN_SEC, EnemyHitImpactKind, FirstHourEnemySubtype,
    ScriptedEnemySpawn, WorldEncounterDirector, WorldEnemyKind, bad_maw_riot_shield_blocks_hit,
};
use ow_host::doors::DoorsState;
use ow_host::early_campaign::{
    BOSS_ID_BOOM_BEWM, BOSS_ID_CAPTAIN_FLYNT, BOSS_ID_SIR_HAMMERLOCK, BossSignaturePhase,
    EarlyCampaignController, MISSION_BEST_MINION_EVER, MISSION_CLEANING_UP_THE_BERG,
};
use ow_host::fast_travel_station::LevelTravelPortalSet;
use ow_save::CampaignSaveState;
use ow_save::campaign::{FLAG_BOOM_BEWM_DEFEATED, FLAG_LIARS_BERG_POWER_ON};

fn spawn_bad_maw(dir: &mut WorldEncounterDirector, location: [f64; 3], yaw_deg: f32) -> u64 {
    let id = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "bad_maw".to_string(),
                level_name: "Ice_P".to_string(),
                location,
                yaw_deg,
                archetype: WorldEnemyKind::MarauderRanged,
                level: 7,
                max_hp_override: Some(1_000.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Bad Maw".to_string()),
                boss_id: Some("bad_maw".to_string()),
                encounter_tag: Some("bloodshot_gate".to_string()),
                blueprint: None,
            },
            None,
        )
        .expect("spawn synthetic Bad Maw");
    let enemy = dir.enemy(id).expect("Bad Maw instance");
    assert_eq!(enemy.subtype, FirstHourEnemySubtype::BadMaw);
    assert!(enemy.is_boss);
    id
}

fn spawn_captain_flynt_controller() -> (EarlyCampaignController, DoorsState) {
    let origin = [0.0f32, 0.0, 0.0];
    let mut save = CampaignSaveState::default();
    save.start_mission(MISSION_CLEANING_UP_THE_BERG, false);
    save.complete_mission(MISSION_CLEANING_UP_THE_BERG);
    save.start_mission(MISSION_BEST_MINION_EVER, true);
    save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
    save.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);
    save.record_boss_intro_shown(BOSS_ID_SIR_HAMMERLOCK);
    save.record_boss_intro_shown(BOSS_ID_BOOM_BEWM);
    save.record_boss_defeated(BOSS_ID_BOOM_BEWM);
    save.record_boss_intro_shown(BOSS_ID_CAPTAIN_FLYNT);

    let mut doors = DoorsState::empty();
    let mut ch2 =
        EarlyCampaignController::for_map("SouthernShelf_P", origin, save, LevelTravelPortalSet::empty());
    let _ = ch2.step(0.05, origin, 0.0, &mut doors);
    (ch2, doors)
}

#[test]
fn bad_maw_blocks_frontal_non_splash_hits_and_throttles_ricochet_sfx() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 1201).with_enemy_level(7);
    let maw_id = spawn_bad_maw(&mut dir, [0.0, 0.0, 0.0], 0.0);

    // Straight-on shot from +X (dot = 1.0 >= cos(50 deg)).
    let frontal_origin = [400.0, 0.0, 40.0];
    let hp_before = dir.enemy(maw_id).expect("alive Bad Maw").hp;

    // Fire 3 rapid frontal shots without advancing time: all 3 blocked, 1 throttled SFX event emitted.
    for _ in 0..3 {
        let out = dir
            .apply_damage_from_origin(
                maw_id,
                120.0,
                None,
                EnemyHitImpactKind::BodyHit,
                frontal_origin,
                false,
            )
            .expect("blocked hit returns Some outcome");
        assert_eq!(out.total_damage, 0.0);
        assert_eq!(out.shield_damage, 0.0);
        assert_eq!(out.health_damage, 0.0);
        assert!(!out.killed);
    }

    let enemy = dir.enemy(maw_id).expect("Bad Maw after frontal hits");
    assert_eq!(enemy.hp, hp_before, "frontal non-splash shots must deal 0 HP damage");
    assert!(enemy.provoked, "shooting Bad Maw's shield must still provoke him");

    let blocks = dir.drain_pending_shield_blocks();
    assert_eq!(blocks.len(), 3, "each deflected hit emits a RiotShieldBlockEvent");
    assert_eq!(blocks[0].cue_tag, BAD_MAW_SHIELD_RICOCHET_SFX);
    assert!(blocks[0].facing_dot >= BAD_MAW_SHIELD_CONE_COS);
    assert!((blocks[0].blocked_raw_damage - 120.0).abs() < 1e-4);

    let sfx = dir.drain_pending_sfx_events();
    let ricochet_sfx_count = sfx
        .iter()
        .filter(|e| e.event_name == BAD_MAW_SHIELD_RICOCHET_SFX)
        .count();
    assert_eq!(
        ricochet_sfx_count, 1,
        "rapid frontal hits must throttle metallic ricochet SFX to avoid spam"
    );

    // Advance past ricochet SFX cooldown -> next blocked shot emits SFX again.
    let _ = dir.step([400.0, 0.0, 0.0], BAD_MAW_SHIELD_RICOCHET_SFX_COOLDOWN_SEC + 0.05);
    let _ = dir.apply_damage_from_origin(
        maw_id,
        80.0,
        None,
        EnemyHitImpactKind::BodyHit,
        frontal_origin,
        false,
    );
    let sfx_after_cd = dir.drain_pending_sfx_events();
    assert!(
        sfx_after_cd
            .iter()
            .any(|e| e.event_name == BAD_MAW_SHIELD_RICOCHET_SFX),
        "ricochet SFX must re-arm after cooldown"
    );

    // Edge of cone: 40 deg off front is blocked; 60 deg off front is a flank hit and bypasses shield.
    let angle_40_rad = 40.0_f64.to_radians();
    let origin_40 = [400.0 * cos_f64(angle_40_rad), 400.0 * sin_f64(angle_40_rad), 0.0];
    let blocked_40 = dir
        .apply_damage_from_origin(
            maw_id,
            50.0,
            None,
            EnemyHitImpactKind::BodyHit,
            origin_40,
            false,
        )
        .expect("40 deg shot outcome");
    assert_eq!(blocked_40.total_damage, 0.0, "40 deg hit stays inside ~50 deg shield cone");
}

#[test]
fn bad_maw_shield_bypassed_by_flank_rear_splash_phaselock_and_stagger() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 1202).with_enemy_level(7);
    let maw_id = spawn_bad_maw(&mut dir, [0.0, 0.0, 0.0], 0.0);

    // 1. Flank shot (90 deg, +Y) bypasses shield.
    let flank = dir
        .apply_damage_from_origin(
            maw_id,
            100.0,
            None,
            EnemyHitImpactKind::BodyHit,
            [0.0, 400.0, 0.0],
            false,
        )
        .expect("flank hit");
    assert_eq!(flank.health_damage, 100.0, "flanking hit must bypass Bad Maw shield");

    // 2. Rear shot (180 deg, -X) bypasses shield.
    let rear = dir
        .apply_damage_from_origin(
            maw_id,
            100.0,
            None,
            EnemyHitImpactKind::BodyHit,
            [-400.0, 0.0, 0.0],
            false,
        )
        .expect("rear hit");
    assert_eq!(rear.health_damage, 100.0, "rear hit must bypass Bad Maw shield");

    // 3. Frontal splash/explosive hit bypasses shield cleanly.
    let splash = dir
        .apply_damage_from_origin(
            maw_id,
            100.0,
            None,
            EnemyHitImpactKind::ExplosiveHeavy,
            [400.0, 0.0, 0.0],
            true,
        )
        .expect("splash hit");
    assert_eq!(
        splash.health_damage, 100.0,
        "splash/explosive damage must bypass Bad Maw shield even from the front"
    );

    // 4. Frontal hit while Phaselocked bypasses shield.
    assert!(dir.apply_phaselock(maw_id, 4.0, 120.0));
    let locked_hit = dir
        .apply_damage_from_origin(
            maw_id,
            100.0,
            None,
            EnemyHitImpactKind::BodyHit,
            [400.0, 0.0, 0.0],
            false,
        )
        .expect("phaselocked frontal hit");
    assert_eq!(
        locked_hit.health_damage, 100.0,
        "Phaselock must suspend Bad Maw's frontal riot shield"
    );
    let _ = dir.step([600.0, 0.0, 0.0], 4.5);
    assert!(!dir.is_phaselocked(maw_id));

    // 5. Frontal hit while staggered bypasses shield.
    assert!(dir.apply_stagger(maw_id, 1.5));
    let staggered_hit = dir
        .apply_damage_from_origin(
            maw_id,
            100.0,
            None,
            EnemyHitImpactKind::BodyHit,
            [400.0, 0.0, 0.0],
            false,
        )
        .expect("staggered frontal hit");
    assert_eq!(
        staggered_hit.health_damage, 100.0,
        "stagger window must open Bad Maw's frontal riot shield"
    );
    assert!(
        dir.drain_pending_shield_blocks().is_empty(),
        "none of the bypass hits should queue a shield-block event"
    );
}

#[test]
fn non_bad_maw_enemies_are_never_blocked_by_riot_shield_logic() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 1203).with_enemy_level(5);
    let psycho_id = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "regular_psycho".to_string(),
                level_name: "Ice_P".to_string(),
                location: [0.0, 0.0, 0.0],
                yaw_deg: 0.0,
                archetype: WorldEnemyKind::PsychoMelee,
                level: 5,
                max_hp_override: Some(250.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Bandit Psycho".to_string()),
                boss_id: None,
                encounter_tag: Some("test_squad".to_string()),
                blueprint: None,
            },
            None,
        )
        .expect("spawn regular psycho");

    let out = dir
        .apply_damage_from_origin(
            psycho_id,
            75.0,
            None,
            EnemyHitImpactKind::BodyHit,
            [300.0, 0.0, 0.0],
            false,
        )
        .expect("regular psycho hit");
    assert_eq!(out.health_damage, 75.0);
    assert!(dir.pending_shield_blocks().is_empty());
}

#[test]
fn flynt_deck_grate_hazard_lifecycle_bounds_jump_avoidance_and_boss_death() {
    let (mut ch2, mut doors) = spawn_captain_flynt_controller();
    let flynt_pos = ch2.actor_position("captain_flynt").expect("Flynt position");
    let mut hazard = ch2.new_flynt_deck_grate_hazard_state();

    // Before <60% HP threshold: skirmish phase -> inactive, 0 damage, VFX/audio off.
    let pre = ch2.evaluate_flynt_deck_grate_hazard(&mut hazard, flynt_pos, 0.5);
    assert!(!pre.is_telegraphing);
    assert!(!pre.is_burning);
    assert_eq!(pre.fire_damage_this_tick, 0.0);
    assert!(!pre.vfx_flame_active);
    assert!(!pre.audio_fire_loop_active);

    // Drop Flynt below 60% HP -> enters telegraph windup (`FlyntDeckBurstTelegraph`).
    for _ in 0..40 {
        let _ = ch2.apply_weapon_damage_to_actor("captain_flynt", flynt_pos, 100.0, 200.0, &mut doors);
        if ch2.boss_signature_phase("captain_flynt")
            == Some(BossSignaturePhase::FlyntDeckBurstTelegraph)
        {
            break;
        }
    }
    assert_eq!(
        ch2.boss_signature_phase("captain_flynt"),
        Some(BossSignaturePhase::FlyntDeckBurstTelegraph)
    );
    let windup = ch2.evaluate_flynt_deck_grate_hazard(&mut hazard, flynt_pos, 0.5);
    assert!(windup.is_telegraphing);
    assert!(!windup.is_burning);
    assert_eq!(windup.fire_damage_this_tick, 0.0, "windup must telegraph without damaging");
    assert!(!windup.vfx_flame_active);
    assert!(windup.audio_fire_loop_active, "windup cues audio warning loop");
    assert_eq!(windup.cue_tag, Some("flynt_deck_grate_telegraph"));

    // Advance past telegraph into active burning phase (`FlyntFlameCloakEnraged`).
    let safe_far = [flynt_pos[0] - 800.0, flynt_pos[1], flynt_pos[2]];
    for _ in 0..20 {
        let _ = ch2.step(0.1, safe_far, 0.0, &mut doors);
        if ch2.boss_signature_phase("captain_flynt")
            == Some(BossSignaturePhase::FlyntFlameCloakEnraged)
        {
            break;
        }
    }
    assert_eq!(
        ch2.boss_signature_phase("captain_flynt"),
        Some(BossSignaturePhase::FlyntFlameCloakEnraged)
    );

    // Grounded player inside grate bounds receives throttled Fire DoT tick after 0.50 s.
    let sub_tick = ch2.evaluate_flynt_deck_grate_hazard(&mut hazard, flynt_pos, 0.25);
    assert!(sub_tick.is_burning);
    assert!(sub_tick.player_in_grate_bounds);
    assert!(sub_tick.vfx_flame_active);
    assert!(sub_tick.audio_fire_loop_active);
    assert_eq!(sub_tick.fire_damage_this_tick, 0.0, "tick should be throttled until interval elapses");

    let fire_tick = ch2.evaluate_flynt_deck_grate_hazard(&mut hazard, flynt_pos, 0.25);
    assert!(fire_tick.is_burning);
    assert!(
        fire_tick.fire_damage_this_tick > 0.0,
        "grounded player inside burning grates must take Fire DoT tick"
    );
    assert_eq!(fire_tick.cue_tag, Some("flynt_deck_grate_burning"));
    assert_eq!(hazard.total_ticks_emitted, 1);

    // Jumping clear above grate floor band (`z + 100 uu`) deals 0 damage.
    let jumped_pos = [flynt_pos[0], flynt_pos[1], flynt_pos[2] + 100.0];
    let jump_eval = ch2.evaluate_flynt_deck_grate_hazard(&mut hazard, jumped_pos, 1.0);
    assert!(jump_eval.is_burning);
    assert!(!jump_eval.player_in_grate_bounds);
    assert_eq!(jump_eval.fire_damage_this_tick, 0.0, "jumping above deck grates must avoid Fire DoT");

    // Standing outside XY bounds deals 0 damage.
    let outside_eval = ch2.evaluate_flynt_deck_grate_hazard(&mut hazard, safe_far, 1.0);
    assert!(!outside_eval.player_in_grate_bounds);
    assert_eq!(outside_eval.fire_damage_this_tick, 0.0);

    // Advance past flame cloak into cooldown -> 0 damage, VFX/audio off.
    for _ in 0..60 {
        let _ = ch2.step(0.1, safe_far, 0.0, &mut doors);
        if ch2.boss_signature_phase("captain_flynt")
            == Some(BossSignaturePhase::FlyntFlameCloakCooldown)
        {
            break;
        }
    }
    assert_eq!(
        ch2.boss_signature_phase("captain_flynt"),
        Some(BossSignaturePhase::FlyntFlameCloakCooldown)
    );
    let cd_eval = ch2.evaluate_flynt_deck_grate_hazard(&mut hazard, flynt_pos, 1.0);
    assert!(!cd_eval.is_burning);
    assert!(!cd_eval.is_telegraphing);
    assert!(!cd_eval.vfx_flame_active);
    assert!(!cd_eval.audio_fire_loop_active);
    assert_eq!(cd_eval.fire_damage_this_tick, 0.0);
    assert_eq!(cd_eval.cue_tag, Some("flynt_deck_grate_cooldown"));

    // Defeat Captain Flynt -> hazard immediately shuts down with 0 damage.
    let _ = ch2.apply_weapon_damage_to_actor("captain_flynt", flynt_pos, 100.0, 50_000.0, &mut doors);
    let dead_eval = ch2.evaluate_flynt_deck_grate_hazard(&mut hazard, flynt_pos, 1.0);
    assert!(!dead_eval.is_telegraphing);
    assert!(!dead_eval.is_burning);
    assert!(!dead_eval.vfx_flame_active);
    assert!(!dead_eval.audio_fire_loop_active);
    assert_eq!(dead_eval.fire_damage_this_tick, 0.0);
}

#[test]
fn boss_shield_and_deck_grates_survive_nan_inf_and_negative_dt() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 1204).with_enemy_level(7);
    let maw_id = spawn_bad_maw(&mut dir, [0.0, 0.0, 0.0], 0.0);
    let enemy = dir.enemy(maw_id).expect("Bad Maw");

    // Non-finite origins and coinciding origins return None (never panic / never false-block).
    assert!(bad_maw_riot_shield_blocks_hit(enemy, [f64::NAN, 0.0, 0.0], false).is_none());
    assert!(bad_maw_riot_shield_blocks_hit(enemy, [f64::INFINITY, 0.0, 0.0], false).is_none());
    assert!(bad_maw_riot_shield_blocks_hit(enemy, [0.0, 0.0, 0.0], false).is_none());
    assert!(
        dir.apply_damage_from_origin(
            maw_id,
            f32::NAN,
            None,
            EnemyHitImpactKind::BodyHit,
            [400.0, 0.0, 0.0],
            false,
        )
        .is_none()
    );
    assert!(
        dir.apply_damage_from_origin(
            maw_id,
            -25.0,
            None,
            EnemyHitImpactKind::BodyHit,
            [400.0, 0.0, 0.0],
            false,
        )
        .is_none()
    );

    let (mut ch2, mut doors) = spawn_captain_flynt_controller();
    let flynt_pos = ch2.actor_position("captain_flynt").expect("Flynt position");
    for _ in 0..40 {
        let _ = ch2.apply_weapon_damage_to_actor("captain_flynt", flynt_pos, 100.0, 200.0, &mut doors);
        if ch2.boss_signature_phase("captain_flynt")
            == Some(BossSignaturePhase::FlyntDeckBurstTelegraph)
        {
            break;
        }
    }
    let safe_far = [flynt_pos[0] - 800.0, flynt_pos[1], flynt_pos[2]];
    for _ in 0..20 {
        let _ = ch2.step(0.1, safe_far, 0.0, &mut doors);
        if ch2.boss_signature_phase("captain_flynt")
            == Some(BossSignaturePhase::FlyntFlameCloakEnraged)
        {
            break;
        }
    }
    let mut hazard = ch2.new_flynt_deck_grate_hazard_state();

    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0] {
        let e = ch2.evaluate_flynt_deck_grate_hazard(&mut hazard, flynt_pos, bad_dt);
        assert_eq!(e.fire_damage_this_tick, 0.0, "bad dt {bad_dt} must deal 0 damage");
    }
    for bad_pos in [
        [f32::NAN, 0.0, 0.0],
        [flynt_pos[0], f32::INFINITY, flynt_pos[2]],
        [flynt_pos[0], flynt_pos[1], f32::NEG_INFINITY],
    ] {
        let e = ch2.evaluate_flynt_deck_grate_hazard(&mut hazard, bad_pos, 1.0);
        assert!(!e.player_in_grate_bounds);
        assert_eq!(e.fire_damage_this_tick, 0.0);
    }
}
