//! Wave 36 Live Combat Wiring E2E Tests (`play/combat.rs`):
//! - Live `#1501` `drain_live_combat_juice_frame()` routing inside `PlayWorld` encounter ticks:
//!   throttled Wwise `LiveCombatBarkDispatch` (aggro, hit, boss phase shift, death cry) with
//!   squad/per-enemy cooldowns, bounded audio bridge cap, and zero NaN positions.
//! - Live Bad Maw Gatekeeper Encounter (`spawn_bad_maw_gatekeeper_encounter_live` / `Ice_P`):
//!   Bad Maw + Merry Midgets + reinforcement wave, frontal riot-shield deflection with metallic
//!   ricochet spark VFX & clang audio (`LiveShieldBlockFeedback`, zero HP damage) vs explosive
//!   stagger-expose, Maya Phaselock stagger-expose, and flank kill.
//! - Live Archetype Stagger Windows (`apply_live_archetype_stagger` / `resolve_stagger_window` ->
//!   `trigger_hit_flinch` / `apply_stagger`) across Bullymong, Bandit Marauder, Bandit Psycho,
//!   Skag, Bandit Bruiser, Nomad Shield Bearer, and Bad Maw with poise & anti-stunlock immunity.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Pure-CPU tests (zero `wgpu::Instance`/`request_device`), invented synthetic fixtures only
//! (`AGENTS.md` Rule 9), zero Gearbox payloads. Host combat tunings remain **UNVERIFIED**.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_core::num::{atan2_f64, cos_f64, sin_f64};
use ow_core::units::Rotator;

use ow_host::ai::{
    BAD_MAW_SHIELD_CONE_COS, BAD_MAW_SHIELD_EXPOSE_WINDOW_SEC, BAD_MAW_SHIELD_RICOCHET_SFX,
    BOSS_BARK_MAX_DISTANCE_UU, EnemyBarkVoiceProfile, EnemyCombatBarkKind, EnemyHitImpactKind,
    FirstHourEnemySubtype, NOMAD_SHIELD_RICOCHET_SFX, ScriptedEnemySpawn, WorldEncounterDirector,
    WorldEnemyKind,
};
use ow_host::audio::cues::PlayAudioCue;
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::movement::Brush;
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::geom::V3;
use ow_host::movement::mover::{MovementParams, Mover};
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::sim::{HostCommand, PlayInput, Simulation};
use ow_host::vfx::VfxElement;
use ow_host::weapon::WeaponStats;
use ow_host::weapon_firing_data::{DamageElement, SplashSpec, WeaponFiringProfile};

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
    Brush::from_hull(&pts, &[], source).expect("valid synthetic floor brush")
}

fn flat_arena() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush(
        [-10_000.0, -10_000.0, -200.0],
        [10_000.0, 10_000.0, 0.0],
        0,
    )])
}

fn standing_mover(loc: [f64; 3]) -> Mover {
    Mover::spawn(MovementParams::maya(), loc, Rotator::new(0, 0, 0))
}

fn synth_rifle(level: u32, damage: f64) -> LoadoutSlot {
    let mut stats = WeaponStats::new(damage, 0.15, Some(1.0), Some(6000.0));
    stats.clip_size = Some(32);
    stats.initial_clip = Some(32);
    stats.spread_degrees = 0.0;
    let mut slot = LoadoutSlot::new(
        "SynthWave36Rifle",
        "Vladof",
        WeaponFamily::AssaultRifle,
        "Blue",
        level,
        stats,
        GestaltParts::default(),
    );
    slot.monetary_value = 120;
    slot
}

fn synth_explosive_splash_launcher(level: u32, damage: f64, radius: f64) -> LoadoutSlot {
    let mut stats = WeaponStats::new(damage, 0.15, Some(1.0), Some(6000.0));
    stats.clip_size = Some(12);
    stats.initial_clip = Some(12);
    stats.spread_degrees = 0.0;
    let mut profile = WeaponFiringProfile::default_hitscan();
    profile.element = DamageElement::Explosive;
    profile.impact_splash = Some(SplashSpec {
        radius,
        damage_scale: 1.0,
        full_damage: true,
        falloff: ow_combat::firing::Falloff::default(),
        momentum: 0.0,
        element: DamageElement::Explosive,
    });
    stats.firing_profile = profile;
    let mut slot = LoadoutSlot::new(
        "SynthWave36Splash",
        "Vladof",
        WeaponFamily::AssaultRifle,
        "Purple",
        level,
        stats,
        GestaltParts::default(),
    );
    slot.monetary_value = 250;
    slot
}

fn fire_input() -> HostCommand {
    let mut input = PlayInput::default();
    input.fire = true;
    HostCommand::Play(input)
}

fn idle_input() -> HostCommand {
    HostCommand::Play(PlayInput::default())
}

/// Positions the player at `angle_offset_deg` relative to `enemy_yaw_deg` at `dist_uu` and aims
/// directly at center torso (`enemy_loc[2]`). Uses `ow_core::num::{cos_f64, sin_f64, atan2_f64}`.
fn aim_player_at_enemy_relative(
    world: &mut PlayWorld,
    enemy_loc: [f64; 3],
    enemy_yaw_deg: f32,
    angle_offset_deg: f64,
    dist_uu: f64,
) -> [f64; 3] {
    let dir_rad = (f64::from(enemy_yaw_deg) + angle_offset_deg).to_radians();
    let px = enemy_loc[0] + dist_uu * cos_f64(dir_rad);
    let py = enemy_loc[1] + dist_uu * sin_f64(dir_rad);
    let pz = enemy_loc[2] + 82.0;
    let aim_rad = atan2_f64(enemy_loc[1] - py, enemy_loc[0] - px);
    let aim_yaw_ru = (aim_rad * 65536.0 / std::f64::consts::TAU).round() as i32;
    let m = world.mover_mut();
    m.location = [px, py, pz];
    m.velocity = [0.0, 0.0, 0.0];
    let eye = m.eye();
    let dz = enemy_loc[2] - eye[2];
    let aim_pitch_rad = atan2_f64(dz, dist_uu);
    let aim_pitch_ru = (aim_pitch_rad * 65536.0 / std::f64::consts::TAU).round() as i32;
    m.view = Rotator::new(aim_pitch_ru, aim_yaw_ru, 0);
    eye
}

fn spawn_custom_enemy(
    director: &mut WorldEncounterDirector,
    scripted_id: &str,
    archetype: WorldEnemyKind,
    display_name: &str,
    boss_id: Option<&str>,
    location: [f64; 3],
    max_hp: f32,
) -> u64 {
    director
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: scripted_id.to_string(),
                level_name: "Ice_P".to_string(),
                location,
                yaw_deg: 180.0,
                archetype,
                level: 10,
                max_hp_override: Some(max_hp),
                max_shield_override: Some(0.0),
                display_name_override: Some(display_name.to_string()),
                boss_id: boss_id.map(str::to_string),
                encounter_tag: Some("wave36_live_e2e".to_string()),
                blueprint: None,
            },
            None,
        )
        .expect("spawn synthetic world enemy")
}

fn make_world(director: WorldEncounterDirector, loadout: Option<PlayLoadout>) -> PlayWorld {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut world = PlayWorld::new(flat_arena(), standing_mover([0.0, 0.0, 82.0]), None, stats)
        .with_map_name("Ice_P")
        .with_player_level(10)
        .with_host_health(600.0, 600.0)
        .with_host_shield(250.0, 250.0, 2.0, 100.0)
        .with_world_encounters(director);
    if let Some(lo) = loadout {
        world = world.with_loadout(lo);
    }
    world
}

// ================================================================================================
// 1. Live Combat Barks: Aggro / Hit / Death Dispatch + Squad Cooldown Throttling & Zero Spam
// ================================================================================================

#[test]
fn wave36_live_combat_barks_aggro_hit_death_and_swarm_throttling() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 36001).with_enemy_level(10);
    let mut ids = Vec::new();
    for i in 0..16u32 {
        let id = spawn_custom_enemy(
            &mut dir,
            &format!("bandit_psycho_{i}"),
            WorldEnemyKind::PsychoMelee,
            "Bandit Psycho",
            None,
            [320.0 + (i as f64) * 35.0, ((i % 4) as f64 - 1.5) * 80.0, 0.0],
            120.0,
        );
        ids.push(id);
    }

    let mut world = make_world(dir, Some(PlayLoadout::new(vec![synth_rifle(10, 500.0)])));

    // Tick 1: 16 Psychos spot the player simultaneously; squad global cooldown MUST throttle
    // overlapping chatter so zero voice spam reaches the audio bridge.
    let snap1 = world.step(&[], FRAME_60).expect("aggro tick");
    let aggro_barks = world.drain_live_combat_barks();
    assert!(
        !aggro_barks.is_empty(),
        "expected at least one aggro/charge bark dispatched on squad acquisition"
    );
    assert!(
        aggro_barks.len() <= 4,
        "squad cooldown must prevent 16-enemy simultaneous bark spam; got {}",
        aggro_barks.len()
    );
    for b in &aggro_barks {
        assert!(
            b.event.position_uu.iter().all(|c| c.is_finite()),
            "bark position must be finite: {:?}",
            b.event.position_uu
        );
        assert_eq!(b.wwise.voice_bank_tag, "vo_bandit_psycho");
        assert_eq!(b.wwise.wwise_bus, "bus_vo_enemy_combat");
    }
    assert!(
        snap1
            .story_world_sfx_events
            .iter()
            .any(|ev| ev.event_name == "vo_bandit_psycho" && ev.position_uu.iter().all(|c| c.is_finite())),
        "expected routed spatial bark voice_bank_tag in Snapshot::story_world_sfx_events; got {:?}",
        snap1.story_world_sfx_events
    );

    let (dispatched, dropped_non_finite, _shield_blocks, dropped_cd, _dropped_cap, _evicted) =
        world.live_combat_juice_counts();
    assert!(dispatched >= 1);
    assert_eq!(dropped_non_finite, 0);
    assert!(
        dropped_cd >= 1,
        "expected squad cooldown throttling telemetry > 0 under 16-enemy swarm; got {dropped_cd}"
    );

    // Verify TakingFire + DeathCry bark routing on a clean 1-enemy engagement (zero eviction
    // from a 16-enemy Tactical MeleeCharge swarm).
    let mut dir2 = WorldEncounterDirector::new(Vec::new(), 36011)
        .with_enemy_level(10)
        .with_bark_cooldowns(0.0, 0.0);
    let target_id = spawn_custom_enemy(
        &mut dir2,
        "solo_marauder_barks",
        WorldEnemyKind::MarauderRanged,
        "Bandit Marauder",
        None,
        [450.0, 0.0, 0.0],
        300.0,
    );
    let mut solo_world = make_world(dir2, None);
    let _ = solo_world.step(&[idle_input()], FRAME_60).expect("solo warmup");
    let _ = solo_world.drain_live_combat_barks();
    {
        let d = solo_world.world_encounters_mut().expect("director");
        let out = d
            .apply_damage_from_origin(
                target_id,
                40.0,
                None,
                EnemyHitImpactKind::BodyHit,
                [0.0, 0.0, 82.0],
                false,
            )
            .expect("hit outcome");
        assert!(out.total_damage > 0.0);
    }
    solo_world.flush_live_combat_juice();
    let hit_barks = solo_world.drain_live_combat_barks();
    assert!(
        hit_barks
            .iter()
            .any(|b| b.event.speaker_id == target_id && b.event.kind == EnemyCombatBarkKind::TakingFire),
        "expected TakingFire bark routed via LiveCombatJuiceFrame; got {:?}",
        hit_barks
    );

    // Kill enemy -> DeathCry bark dispatches cleanly, and dead enemy NEVER barks again!
    {
        let d = solo_world.world_encounters_mut().expect("director");
        let out = d.apply_damage(target_id, 5_000.0, None).expect("fatal hit");
        assert!(out.killed);
    }
    solo_world.flush_live_combat_juice();
    let death_barks = solo_world.drain_live_combat_barks();
    assert!(
        death_barks
            .iter()
            .any(|b| b.event.speaker_id == target_id && b.event.kind == EnemyCombatBarkKind::DeathCry),
        "expected DeathCry bark on fatal frame; got {:?}",
        death_barks
    );

    // Attempt to emit another bark from the dead enemy -> must be rejected!
    let dead_emit = solo_world
        .world_encounters_mut()
        .expect("director")
        .emit_combat_bark_for_enemy(target_id, EnemyCombatBarkKind::AggroSpotted);
    assert!(!dead_emit, "dead enemy must never emit post-death barks");
}

// ================================================================================================
// 2. Live Bad Maw Gatekeeper Encounter (Ice_P): Frontal Shield Deflect vs Explosive / Phaselock / Flank
// ================================================================================================

#[test]
fn wave36_bad_maw_gatekeeper_live_shield_ricochet_explosive_phaselock_and_flank_kill() {
    let dir = WorldEncounterDirector::new(Vec::new(), 36002)
        .with_enemy_level(10)
        .with_bark_cooldowns(0.0, 0.0);
    let rifle = synth_rifle(10, 120.0);
    let splash = synth_explosive_splash_launcher(10, 260.0, 320.0);
    let mut world = make_world(dir, Some(PlayLoadout::new(vec![rifle, splash])));

    // Non-finite anchor guard returns empty safely.
    assert!(
        world
            .spawn_bad_maw_gatekeeper_encounter_live([f64::NAN, 0.0, 0.0], 10)
            .is_empty()
    );

    // Spawn live Ice_P Bad Maw Gatekeeper encounter (Bad Maw + 3 Merry Midgets) at Lv 16 so
    // Bad Maw comfortably survives both the explosive stagger-expose and Maya's Lv 10 Phaselock
    // BossInstantBlast before the flank enrage & kill sequence.
    let spawned = world.spawn_bad_maw_gatekeeper_encounter_live([0.0, 0.0, 0.0], 16);
    assert_eq!(spawned.len(), 4, "Bad Maw + 3 Merry Midgets must spawn in Wave 1");
    let bad_maw_id = spawned
        .iter()
        .copied()
        .find(|&id| {
            world
                .world_encounters()
                .and_then(|d| d.enemy(id))
                .is_some_and(|e| e.subtype == FirstHourEnemySubtype::BadMaw)
        })
        .expect("Bad Maw entity present");
    let midget_ids: Vec<u64> = spawned
        .iter()
        .copied()
        .filter(|&id| id != bad_maw_id)
        .collect();
    assert_eq!(midget_ids.len(), 3);

    // Warmup sync step.
    let _ = world.step(&[], FRAME_60).expect("warmup tick");
    let _ = world.drain_live_combat_barks();
    let _ = world.drain_live_shield_block_feedback();

    // (a) Frontal direct shot into Bad Maw's riot shield:
    //     - `check_bad_maw_riot_shield_deflect_live` returns Some(dot >= BAD_MAW_SHIELD_CONE_COS)
    //     - Zero HP damage
    //     - Metallic ricochet spark VFX + clang audio + LiveShieldBlockFeedback!
    let (bm_loc, bm_yaw, hp_start) = {
        let e = world
            .world_encounters()
            .and_then(|d| d.enemy(bad_maw_id))
            .expect("Bad Maw alive");
        (e.location, e.yaw_deg, e.hp)
    };
    let front_eye = aim_player_at_enemy_relative(&mut world, bm_loc, bm_yaw, 0.0, 320.0);
    let deflect_dot = world
        .check_bad_maw_riot_shield_deflect_live(bad_maw_id, front_eye, false)
        .expect("frontal shot must be inside Bad Maw riot shield cone");
    assert!(deflect_dot >= BAD_MAW_SHIELD_CONE_COS);
    // NaN shooter origin must return None cleanly.
    assert!(
        world
            .check_bad_maw_riot_shield_deflect_live(bad_maw_id, [f64::NAN, 0.0, 0.0], false)
            .is_none()
    );

    let front_snap = world.step(&[fire_input()], FRAME_60).expect("frontal fire tick");
    let hp_after_front = world
        .world_encounters()
        .and_then(|d| d.enemy(bad_maw_id))
        .expect("Bad Maw alive")
        .hp;
    assert_eq!(
        hp_after_front, hp_start,
        "frontal gunfire must deal ZERO HP damage to Bad Maw's riot shield"
    );
    assert!(
        front_snap
            .extra_audio_cues
            .contains(&PlayAudioCue::RiotShieldRicochet),
        "expected RiotShieldRicochet audio cue; got {:?}",
        front_snap.extra_audio_cues
    );
    assert!(
        front_snap
            .extra_audio_cues
            .contains(&PlayAudioCue::BulletImpactMetal),
        "expected BulletImpactMetal clang cue; got {:?}",
        front_snap.extra_audio_cues
    );
    assert!(
        front_snap
            .story_world_sfx_events
            .iter()
            .any(|ev| ev.event_name == BAD_MAW_SHIELD_RICOCHET_SFX),
        "expected BAD_MAW_SHIELD_RICOCHET_SFX world SFX event; got {:?}",
        front_snap.story_world_sfx_events
    );
    assert!(
        world.pending_wave13_vfx_counts().0 >= 1,
        "expected RiotShieldDeflect spark VFX queued"
    );
    let shield_feedback = world.drain_live_shield_block_feedback();
    assert!(
        shield_feedback.iter().any(|sb| {
            sb.event.entity_id == bad_maw_id
                && sb.is_boss_shield
                && sb.suggested_sfx_event == BAD_MAW_SHIELD_RICOCHET_SFX
        }),
        "expected drained LiveShieldBlockFeedback for Bad Maw; got {:?}",
        shield_feedback
    );

    // (b) Explosive splash hit from the front bypasses Bad Maw's shield, deals HP damage, and
    //     breaks/exposes his riot shield!
    let bm_max_hp = world
        .world_encounters()
        .and_then(|d| d.enemy(bad_maw_id))
        .expect("Bad Maw")
        .max_hp;
    let explosive_dmg = (bm_max_hp * 0.24).max(260.0);
    {
        let d = world.world_encounters_mut().expect("director");
        let out = d
            .apply_damage_from_origin(
                bad_maw_id,
                explosive_dmg,
                None,
                EnemyHitImpactKind::ExplosiveHeavy,
                front_eye,
                true,
            )
            .expect("explosive splash hit");
        assert!(out.total_damage > 0.0, "explosive splash must bypass Bad Maw shield");
    }
    let bm_after_exp = world
        .world_encounters()
        .and_then(|d| d.enemy(bad_maw_id))
        .expect("Bad Maw");
    assert!(
        bm_after_exp.is_shield_exposed(),
        "explosive splash must open Bad Maw's riot shield expose window"
    );
    assert!(
        world
            .check_bad_maw_riot_shield_deflect_live(bad_maw_id, front_eye, false)
            .is_none(),
        "exposed Bad Maw must not deflect frontal shots during expose window"
    );

    // Wait out expose window + stagger immunity so Bad Maw raises his shield again.
    let wait_steps = ((BAD_MAW_SHIELD_EXPOSE_WINDOW_SEC + 5.6) * 60.0) as usize;
    for _ in 0..wait_steps {
        let _ = world.step(&[idle_input()], FRAME_60).expect("recovery step");
    }
    assert!(
        !world
            .world_encounters()
            .and_then(|d| d.enemy(bad_maw_id))
            .expect("Bad Maw")
            .is_shield_exposed(),
        "Bad Maw shield should recover after expose window"
    );

    // (c) Clear escort Merry Midgets (triggering Wave 2 reinforcements!), then Maya Lv 10
    //     Phaselock on Bad Maw (boss): deals BossInstantBlast + staggers/exposes his riot shield!
    for &mid in &midget_ids {
        let _ = world
            .world_encounters_mut()
            .expect("director")
            .apply_damage(mid, 50_000.0, None);
    }
    // Step 0.60 s so Wave 2 reinforcement midgets spawn cleanly, then clear any escort midgets so
    // Phaselock unambiguously targets Bad Maw.
    for _ in 0..40 {
        let _ = world.step(&[idle_input()], FRAME_60).expect("wave2 spawn step");
    }
    let escort_ids: Vec<u64> = world
        .world_encounters()
        .expect("director")
        .enemies()
        .iter()
        .filter(|(id, e)| **id != bad_maw_id && e.is_alive())
        .map(|(id, _)| *id)
        .collect();
    assert!(
        !escort_ids.is_empty(),
        "killing Wave 1 Merry Midgets must spawn Wave 2 reinforcement midgets"
    );
    for eid in escort_ids {
        let _ = world
            .world_encounters_mut()
            .expect("director")
            .apply_damage(eid, 50_000.0, None);
    }
    let (bm_loc_pl, bm_yaw_pl) = {
        let e = world
            .world_encounters()
            .and_then(|d| d.enemy(bad_maw_id))
            .expect("Bad Maw");
        (e.location, e.yaw_deg)
    };
    let pl_eye = aim_player_at_enemy_relative(&mut world, bm_loc_pl, bm_yaw_pl, 0.0, 320.0);
    let _ = world.drain_live_combat_barks();
    let pl_outcome = world.activate_maya_phaselock_detailed();
    let bm_after_pl = world
        .world_encounters()
        .and_then(|d| d.enemy(bad_maw_id))
        .expect("Bad Maw");
    assert!(
        bm_after_pl.is_shield_exposed() || bm_after_pl.is_phaselocked(),
        "Maya Phaselock ({pl_outcome:?}) must stagger/expose or lift Bad Maw's riot shield"
    );
    assert!(
        world
            .check_bad_maw_riot_shield_deflect_live(bad_maw_id, pl_eye, false)
            .is_none(),
        "Phaselocked/exposed Bad Maw must not deflect frontal shots"
    );

    // (d) Flank shot behind Bad Maw (< 50% HP -> BossPhaseShift bark on bus_vo_boss, then flank kill!).
    let (bm_loc_flank, bm_yaw_flank, bm_hp_before_flank, bm_shield_before_flank) = {
        let e = world
            .world_encounters()
            .and_then(|d| d.enemy(bad_maw_id))
            .expect("Bad Maw");
        (e.location, e.yaw_deg, e.hp, e.shield)
    };
    let rear_eye = aim_player_at_enemy_relative(&mut world, bm_loc_flank, bm_yaw_flank, 180.0, 280.0);
    let push_below_half = (bm_shield_before_flank + bm_hp_before_flank * 0.60).max(100.0);
    {
        let d = world.world_encounters_mut().expect("director");
        let out = d
            .apply_damage_from_origin(
                bad_maw_id,
                push_below_half,
                None,
                EnemyHitImpactKind::BodyHit,
                rear_eye,
                false,
            )
            .expect("rear flank hit");
        assert!(out.health_damage > 0.0);
    }
    world.flush_live_combat_juice();
    let enrage_barks = world.drain_live_combat_barks();
    assert!(
        enrage_barks.iter().any(|b| {
            b.event.speaker_id == bad_maw_id
                && b.event.kind == EnemyCombatBarkKind::BossPhaseShift
                && b.event.voice_profile == EnemyBarkVoiceProfile::BossBadMaw
                && b.wwise.wwise_bus == "bus_vo_boss"
                && b.wwise.max_audible_distance_uu == BOSS_BARK_MAX_DISTANCE_UU
        }),
        "expected Bad Maw BossPhaseShift bark on bus_vo_boss; got {:?}",
        enrage_barks
    );

    // Finish Bad Maw from the flank -> killed + DeathCry bark!
    {
        let d = world.world_encounters_mut().expect("director");
        let out = d
            .apply_damage_from_origin(
                bad_maw_id,
                50_000.0,
                None,
                EnemyHitImpactKind::CriticalHit,
                rear_eye,
                false,
            )
            .expect("flank kill");
        assert!(out.killed, "flank crit must finish Bad Maw");
    }
    world.flush_live_combat_juice();
    let kill_barks = world.drain_live_combat_barks();
    assert!(
        kill_barks
            .iter()
            .any(|b| b.event.speaker_id == bad_maw_id && b.event.kind == EnemyCombatBarkKind::DeathCry),
        "expected Bad Maw DeathCry bark on kill; got {:?}",
        kill_barks
    );
}

// ================================================================================================
// 3. Live Archetype Stagger Windows: Bullymong, Bandit, Psycho, Skag, Bruiser, Nomad, Bad Maw
// ================================================================================================

#[test]
fn wave36_live_archetype_stagger_windows_and_anti_stunlock_immunity() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 36003).with_enemy_level(10);
    let bullymong_id = spawn_custom_enemy(
        &mut dir,
        "stagger_bullymong",
        WorldEnemyKind::BullymongAdult,
        "Bullymong Brute",
        None,
        [400.0, 0.0, 0.0],
        500.0,
    );
    let marauder_id = spawn_custom_enemy(
        &mut dir,
        "stagger_marauder",
        WorldEnemyKind::MarauderRanged,
        "Bandit Marauder",
        None,
        [400.0, 200.0, 0.0],
        500.0,
    );
    let psycho_id = spawn_custom_enemy(
        &mut dir,
        "stagger_psycho",
        WorldEnemyKind::PsychoMelee,
        "Bandit Psycho",
        None,
        [400.0, -200.0, 0.0],
        500.0,
    );
    let skag_id = spawn_custom_enemy(
        &mut dir,
        "stagger_skag",
        WorldEnemyKind::SkagPup,
        "Skag Pup",
        None,
        [600.0, 0.0, 0.0],
        500.0,
    );
    let bruiser_id = spawn_custom_enemy(
        &mut dir,
        "stagger_bruiser",
        WorldEnemyKind::MarauderRanged,
        "Bandit Bruiser",
        None,
        [600.0, 200.0, 0.0],
        500.0,
    );
    let nomad_id = spawn_custom_enemy(
        &mut dir,
        "stagger_nomad",
        WorldEnemyKind::MarauderRanged,
        "Nomad Shield Bearer",
        None,
        [600.0, -200.0, 0.0],
        500.0,
    );
    let bad_maw_id = spawn_custom_enemy(
        &mut dir,
        "stagger_bad_maw",
        WorldEnemyKind::MarauderRanged,
        "Bad Maw",
        Some("bad_maw"),
        [800.0, 0.0, 0.0],
        1_000.0,
    );

    let mut world = make_world(dir, None);
    let _ = world.step(&[], FRAME_60).expect("sync step");

    // Non-finite / negative stagger inputs are rejected cleanly.
    assert!(
        world
            .apply_live_archetype_stagger(psycho_id, f32::NAN, EnemyHitImpactKind::CriticalHit, None)
            .is_none()
    );
    assert!(
        world
            .apply_live_archetype_stagger(
                psycho_id,
                f32::INFINITY,
                EnemyHitImpactKind::ExplosiveHeavy,
                None
            )
            .is_none()
    );
    assert!(
        world
            .apply_live_archetype_stagger(psycho_id, -25.0, EnemyHitImpactKind::BodyHit, None)
            .is_none()
    );

    // Psycho powers through a light body hit (10% HP < 20% body threshold), but flinches on CriticalHit!
    assert!(
        world
            .apply_live_archetype_stagger(psycho_id, 50.0, EnemyHitImpactKind::BodyHit, None)
            .is_none(),
        "Psycho must power through light 10% body hit"
    );
    let psycho_stagger = world
        .apply_live_archetype_stagger(psycho_id, 30.0, EnemyHitImpactKind::CriticalHit, None)
        .expect("Psycho must stagger on CriticalHit");
    assert!(psycho_stagger >= 0.50);
    assert!(
        world
            .world_encounters()
            .and_then(|d| d.enemy(psycho_id))
            .expect("psycho")
            .is_staggered()
    );
    // Anti-stunlock immunity: immediate second hit MUST NOT re-stagger!
    assert!(
        world
            .apply_live_archetype_stagger(psycho_id, 300.0, EnemyHitImpactKind::ExplosiveHeavy, None)
            .is_none(),
        "stagger-immune Psycho must resist immediate re-stagger"
    );

    // High-poise Bruiser & Nomad Shield Bearer resist light 15% body hits, stagger on heavy ExplosiveHeavy!
    for (label, id) in [("Bruiser", bruiser_id), ("Nomad", nomad_id)] {
        assert!(
            world
                .apply_live_archetype_stagger(id, 75.0, EnemyHitImpactKind::BodyHit, None)
                .is_none(),
            "{label} must power through light 15% body hit"
        );
        let dur = world
            .apply_live_archetype_stagger(id, 200.0, EnemyHitImpactKind::ExplosiveHeavy, None)
            .unwrap_or_else(|| panic!("{label} must stagger on heavy ExplosiveHeavy hit"));
        assert!(dur >= 0.45);
        assert!(
            world
                .world_encounters()
                .and_then(|d| d.enemy(id))
                .expect("enemy")
                .is_staggered()
        );
    }
    // Staggering Nomad Shield Bearer also exposes his frontal shield!
    assert!(
        world
            .world_encounters()
            .and_then(|d| d.enemy(nomad_id))
            .expect("nomad")
            .is_shield_exposed(),
        "staggered Nomad Shield Bearer must expose frontal shield"
    );

    // Bullymong, Marauder, Skag, and Bad Maw all stagger cleanly on heavy/crit hits!
    for (label, id, dmg, impact) in [
        ("Bullymong", bullymong_id, 80.0, EnemyHitImpactKind::CriticalHit),
        ("Marauder", marauder_id, 80.0, EnemyHitImpactKind::CriticalHit),
        ("Skag", skag_id, 80.0, EnemyHitImpactKind::CriticalHit),
        ("Bad Maw", bad_maw_id, 360.0, EnemyHitImpactKind::ExplosiveHeavy),
    ] {
        let dur = world
            .apply_live_archetype_stagger(id, dmg, impact, None)
            .unwrap_or_else(|| panic!("{label} must stagger on {impact:?} ({dmg})"));
        assert!(dur >= 0.45);
        assert!(
            world
                .world_encounters()
                .and_then(|d| d.enemy(id))
                .expect("enemy")
                .is_staggered()
        );
    }
    assert!(
        world
            .world_encounters()
            .and_then(|d| d.enemy(bad_maw_id))
            .expect("bad maw")
            .is_shield_exposed(),
        "staggered Bad Maw must expose frontal riot shield"
    );
}

// ================================================================================================
// 4. Nomad Shield Bearer Out-of-Band LiveShieldBlockFeedback Routing (Spark VFX + Clang SFX)
// ================================================================================================

#[test]
fn wave36_nomad_shield_ricochet_routes_live_spark_vfx_and_sfx_via_juice_drain() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 36004).with_enemy_level(10);
    let nomad_id = spawn_custom_enemy(
        &mut dir,
        "nomad_ricochet_live",
        WorldEnemyKind::MarauderRanged,
        "Nomad Shield Bearer",
        None,
        [300.0, 0.0, 0.0],
        500.0,
    );
    let mut world = make_world(dir, None);
    let _ = world.step(&[], FRAME_60).expect("sync step");
    let _ = world.drain_live_shield_block_feedback();

    // Facing -X (yaw = 180 deg): player at [0, 0, 82] is directly in front of Nomad at [300, 0, 0].
    {
        let d = world.world_encounters_mut().expect("director");
        let out = d
            .apply_damage_from_origin(
                nomad_id,
                60.0,
                None,
                EnemyHitImpactKind::BodyHit,
                [0.0, 0.0, 82.0],
                false,
            )
            .expect("blocked hit");
        assert_eq!(out.total_damage, 0.0);
    }

    // Encounter tick drains `LiveCombatJuiceFrame` and routes Nomad shield feedback into VFX + audio!
    let snap = world.step(&[idle_input()], FRAME_60).expect("juice drain tick");
    assert!(
        snap.extra_audio_cues.contains(&PlayAudioCue::RiotShieldRicochet),
        "expected RiotShieldRicochet audio cue routed from LiveShieldBlockFeedback; got {:?}",
        snap.extra_audio_cues
    );
    assert!(
        snap.story_world_sfx_events
            .iter()
            .any(|ev| ev.event_name == NOMAD_SHIELD_RICOCHET_SFX),
        "expected NOMAD_SHIELD_RICOCHET_SFX routed from LiveShieldBlockFeedback; got {:?}",
        snap.story_world_sfx_events
    );
    assert!(
        world.pending_wave13_vfx_counts().0 >= 1,
        "expected RiotShieldDeflect spark VFX routed from LiveShieldBlockFeedback"
    );
    let blocks = world.drain_live_shield_block_feedback();
    assert_eq!(blocks.len(), 1);
    assert!(!blocks[0].is_boss_shield);
    assert_eq!(blocks[0].suggested_sfx_event, NOMAD_SHIELD_RICOCHET_SFX);
    assert_eq!(world.live_combat_dropped_shield_blocks(), 0);
    let _ = VfxElement::Explosive; // keep VfxElement import live if needed
}
