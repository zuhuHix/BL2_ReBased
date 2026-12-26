//! Comprehensive Synthetic E2E Tests for Wave 9A #3 — First-Hour Enemy Combat Vocal Barks,
//! Hit-Stagger / Crit-Flinch Differentiation, Angular Melee Slot Separation, Marauder Cover-Reload
//! & Flanking Cadence, and Boss Choreography Polish (`Glacial_P`, `SouthernShelf_P`, `Ice_P`).
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! Uses exclusively invented synthetic geometry and actors (`AGENTS.md` Rule 9).
//! Zero Gearbox payloads, zero verbatim dialogue, zero config-path literals.
//! All host-runtime combat tunings verified here remain **UNVERIFIED** against running
//! `Borderlands2.exe` unless explicitly cited in the owning module.

use ow_core::num::{atan2_f64, sqrt_f64};
use ow_host::ai::{
    ArchetypeStaggerProfile, BOOM_CANNON_RECOIL_RECOVERY_SEC, BOOM_DISMOUNT_HEALTH_FRAC,
    BossTelegraphKind, CombatBarkCoordinator, EnemyBarkPriority, EnemyBarkVoiceProfile,
    EnemyCombatAction, EnemyCombatBarkKind, EnemyHitImpactKind, EnemyProjectileKind,
    FLYNT_FLAME_CLOAK_DURATION_SEC, FirstHourEnemySubtype, FlyntPhase,
    GLOBAL_COMBAT_BARK_COOLDOWN_SEC, MARAUDER_MAG_CAPACITY, MAX_PENDING_BARKS,
    PER_ENEMY_COMBAT_BARK_COOLDOWN_SEC, ScriptedEnemySpawn, WorldEncounterDirector,
    WorldEnemyKind, compute_melee_angular_slot, evaluate_stagger_trigger,
};
use ow_host::movement::Brush;
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::geom::V3;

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

fn open_arena_world() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush(
        [-25_000.0, -25_000.0, -200.0],
        [25_000.0, 25_000.0, 0.0],
        0,
    )])
}

fn dist_2d(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    sqrt_f64(dx * dx + dy * dy)
}

fn spawn_actor(
    dir: &mut WorldEncounterDirector,
    arena: Option<&CollisionWorld>,
    id: &str,
    level_name: &str,
    location: [f64; 3],
    archetype: WorldEnemyKind,
    display_name: &str,
    max_hp: f32,
    boss_id: Option<&str>,
) -> u64 {
    dir.spawn_scripted_enemy(
        ScriptedEnemySpawn {
            scripted_id: id.to_string(),
            level_name: level_name.to_string(),
            location,
            yaw_deg: 180.0,
            archetype,
            level: 4,
            max_hp_override: Some(max_hp),
            max_shield_override: Some(0.0),
            display_name_override: Some(display_name.to_string()),
            boss_id: boss_id.map(str::to_string),
            encounter_tag: Some("wave9_combat_juice".to_string()),
            blueprint: None,
        },
        arena,
    )
    .expect("spawn synthetic actor")
}

// ==================================================================================================
// 1. Throttled Combat Vocal Bark Intents: Squad Global & Per-Enemy Cooldowns, Voice Profiles, Dead Guard
// ==================================================================================================

#[test]
fn combat_barks_squad_throttling_per_enemy_cooldown_voice_profiles_and_zero_dead_barks() {
    let arena = open_arena_world();
    let mut dir = WorldEncounterDirector::new(Vec::new(), 901).with_enemy_level(4);

    // Spawn an 8-bandit squad (SouthernShelf_P) all inside aggro range simultaneously.
    let mut squad_ids = Vec::new();
    for i in 0..8usize {
        let (arch, name) = match i % 4 {
            0 => (WorldEnemyKind::PsychoMelee, "Bandit Psycho"),
            1 => (WorldEnemyKind::MarauderRanged, "Bandit Marauder"),
            2 => (WorldEnemyKind::MarauderRanged, "Bandit Bruiser"),
            _ => (WorldEnemyKind::PsychoMelee, "Bandit Midget"),
        };
        let id = spawn_actor(
            &mut dir,
            Some(&arena),
            &format!("squad_bandit_{i}"),
            "SouthernShelf_P",
            [620.0 + (i as f64) * 35.0, ((i as f64) - 3.5) * 90.0, 80.0],
            arch,
            name,
            300.0,
            None,
        );
        squad_ids.push(id);
    }

    let player_pos = [0.0, 0.0, 78.0];
    let rep0 = dir.step_with_collision(player_pos, 0.05, Some(&arena));
    let aggro_barks: Vec<_> = rep0
        .combat_barks
        .iter()
        .filter(|b| b.kind == EnemyCombatBarkKind::AggroSpotted)
        .collect();
    assert_eq!(
        aggro_barks.len(),
        1,
        "8-bandit squad spotting player at once must coordinate into 1 global-throttled AggroSpotted bark, got {}",
        aggro_barks.len()
    );
    let first_speaker = aggro_barks[0].speaker_id;
    assert!(
        dir.bark_coordinator().global_cooldown_remaining_sec()
            > GLOBAL_COMBAT_BARK_COOLDOWN_SEC * 0.90,
        "global squad bark cooldown must engage after AggroSpotted"
    );
    assert!(
        dir.bark_coordinator()
            .per_enemy_cooldown_remaining_sec(first_speaker)
            > PER_ENEMY_COMBAT_BARK_COOLDOWN_SEC * 0.90,
        "speaker per-enemy bark cooldown must engage after speaking"
    );

    // Immediately damaging another squad member while global cooldown is active is cleanly throttled.
    let second_speaker = squad_ids
        .iter()
        .copied()
        .find(|&id| id != first_speaker)
        .expect("second squad member");
    let _ = dir.apply_damage_with_impact(second_speaker, 40.0, None, EnemyHitImpactKind::BodyHit);
    assert!(
        dir.pending_combat_barks().is_empty(),
        "global cooldown must suppress overlapping TakingFire bark immediately after AggroSpotted"
    );

    // Advance past global cooldown (1.75 s) while first_speaker is still on per-enemy cooldown (4.25 s),
    // verifying live MeleeCharge callout emits naturally during Psycho rush!
    let mut saw_live_melee_charge_bark = false;
    for _ in 0..45 {
        let rep = dir.step_with_collision(player_pos, 0.05, Some(&arena));
        if rep
            .combat_barks
            .iter()
            .any(|b| b.kind == EnemyCombatBarkKind::MeleeCharge)
        {
            saw_live_melee_charge_bark = true;
        }
    }
    assert!(
        saw_live_melee_charge_bark,
        "rushing Psychos must naturally emit live MeleeCharge bark once global cooldown clears"
    );
    // Dedicated two-bandit gate test proving exact global vs per-enemy cooldown isolation.
    let mut gate_dir = WorldEncounterDirector::new(Vec::new(), 902).with_enemy_level(4);
    let b_a = spawn_actor(
        &mut gate_dir,
        Some(&arena),
        "gate_psycho_a",
        "SouthernShelf_P",
        [2_500.0, 0.0, 80.0],
        WorldEnemyKind::PsychoMelee,
        "Bandit Psycho",
        300.0,
        None,
    );
    let b_b = spawn_actor(
        &mut gate_dir,
        Some(&arena),
        "gate_marauder_b",
        "SouthernShelf_P",
        [2_500.0, 120.0, 80.0],
        WorldEnemyKind::MarauderRanged,
        "Bandit Marauder",
        300.0,
        None,
    );
    assert!(gate_dir.emit_combat_bark_for_enemy(b_a, EnemyCombatBarkKind::AggroSpotted));
    assert!(
        !gate_dir.emit_combat_bark_for_enemy(b_b, EnemyCombatBarkKind::AggroSpotted),
        "second enemy must be blocked by global cooldown on same frame"
    );
    let _ = gate_dir.drain_pending_combat_barks();

    // Advance 1.80 s (> global 1.65 s, < per-enemy 4.25 s): b_a is STILL blocked, b_b CAN speak!
    let _ = gate_dir.step_with_collision([0.0, 0.0, 78.0], 1.80, Some(&arena));
    assert!(
        !gate_dir.emit_combat_bark_for_enemy(b_a, EnemyCombatBarkKind::TakingFire),
        "first speaker must still be blocked by per-enemy cooldown after 1.80 s"
    );
    assert!(
        gate_dir.emit_combat_bark_for_enemy(b_b, EnemyCombatBarkKind::TakingFire),
        "second speaker must be allowed once global cooldown clears"
    );
    let b_b_ev = gate_dir.drain_pending_combat_barks();
    assert_eq!(b_b_ev.len(), 1);
    assert_eq!(b_b_ev[0].speaker_id, b_b);
    assert_eq!(b_b_ev[0].voice_profile, EnemyBarkVoiceProfile::BanditMarauder);
    assert_eq!(
        b_b_ev[0].voice_profile.cue_id(b_b_ev[0].kind),
        "bark.bandit_marauder.taking_fire"
    );

    // Advance another 3.0 s (total 4.80 s > 4.25 s): b_a can speak again!
    let _ = gate_dir.step_with_collision([0.0, 0.0, 78.0], 3.00, Some(&arena));
    assert!(
        gate_dir.emit_combat_bark_for_enemy(b_a, EnemyCombatBarkKind::MeleeCharge),
        "first speaker must be allowed once per-enemy cooldown clears"
    );
    let b_a_ev = gate_dir.drain_pending_combat_barks();
    assert_eq!(b_a_ev[0].voice_profile, EnemyBarkVoiceProfile::BanditPsycho);
    assert_eq!(
        b_a_ev[0].voice_profile.cue_id(b_a_ev[0].kind),
        "bark.bandit_psycho.melee_charge"
    );

    // Fatal hit emits exactly ONE DeathCry; dead enemies NEVER emit any further bark!
    let kill = gate_dir
        .apply_damage_with_impact(b_a, 5_000.0, None, EnemyHitImpactKind::CriticalHit)
        .expect("fatal hit on b_a");
    assert!(kill.killed);
    let death_barks = gate_dir.drain_pending_combat_barks();
    assert_eq!(death_barks.len(), 1);
    assert_eq!(death_barks[0].speaker_id, b_a);
    assert_eq!(death_barks[0].kind, EnemyCombatBarkKind::DeathCry);

    // Dead enemy must reject EVERY bark kind, damage, stagger, and subsequent ticks!
    for kind in [
        EnemyCombatBarkKind::AggroSpotted,
        EnemyCombatBarkKind::TakingFire,
        EnemyCombatBarkKind::Reloading,
        EnemyCombatBarkKind::ThrowingGrenade,
        EnemyCombatBarkKind::MeleeCharge,
        EnemyCombatBarkKind::BossPhaseShift,
        EnemyCombatBarkKind::DeathCry,
    ] {
        assert!(
            !gate_dir.emit_combat_bark_for_enemy(b_a, kind),
            "dead enemy must never emit {kind:?}"
        );
    }
    assert!(gate_dir.apply_damage(b_a, 100.0, None).is_none());
    for _ in 0..20 {
        let step_rep = gate_dir.step_with_collision([0.0, 0.0, 78.0], 0.25, Some(&arena));
        assert!(
            step_rep.combat_barks.iter().all(|b| b.speaker_id != b_a),
            "dead enemy must emit zero barks during subsequent director steps"
        );
    }

    // Verify distinct per-archetype voice profiles across Glacial_P, SouthernShelf_P, and Ice_P rosters.
    let mut voice_dir = WorldEncounterDirector::new(Vec::new(), 903).with_enemy_level(5);
    let voice_cases = [
        ("v_monglet", "Glacial_P", WorldEnemyKind::BullymongMonglet, "Bullymong Monglet", None, EnemyBarkVoiceProfile::BullymongMonglet),
        ("v_adult", "Glacial_P", WorldEnemyKind::BullymongAdult, "Bullymong", None, EnemyBarkVoiceProfile::BullymongAdult),
        ("v_kd", "Glacial_P", WorldEnemyKind::BossKnuckleDragger, "Knuckle Dragger", Some("knuckle_dragger"), EnemyBarkVoiceProfile::BossKnuckleDragger),
        ("v_psycho", "SouthernShelf_P", WorldEnemyKind::PsychoMelee, "Bandit Psycho", None, EnemyBarkVoiceProfile::BanditPsycho),
        ("v_marauder", "SouthernShelf_P", WorldEnemyKind::MarauderRanged, "Bandit Marauder", None, EnemyBarkVoiceProfile::BanditMarauder),
        ("v_bruiser", "SouthernShelf_P", WorldEnemyKind::MarauderRanged, "Bandit Bruiser", None, EnemyBarkVoiceProfile::BanditBruiser),
        ("v_midget", "SouthernShelf_P", WorldEnemyKind::PsychoMelee, "Bandit Midget", None, EnemyBarkVoiceProfile::BanditMidget),
        ("boom", "SouthernShelf_P", WorldEnemyKind::BossBoomBewm, "Boom", Some("boom_bewm"), EnemyBarkVoiceProfile::BossBoom),
        ("bewm", "SouthernShelf_P", WorldEnemyKind::BossBoomBewm, "Bewm", Some("boom_bewm"), EnemyBarkVoiceProfile::BossBewm),
        ("captain_flynt", "SouthernShelf_P", WorldEnemyKind::BossCaptainFlynt, "Captain Flynt", Some("captain_flynt"), EnemyBarkVoiceProfile::BossCaptainFlynt),
        ("poppoint_130_technical", "Ice_P", WorldEnemyKind::MarauderRanged, "Bandit Technical", None, EnemyBarkVoiceProfile::BanditTechnical),
        ("bad_maw", "Ice_P", WorldEnemyKind::MarauderRanged, "Bad Maw", Some("bad_maw"), EnemyBarkVoiceProfile::BossBadMaw),
    ];
    for (idx, (sid, lvl, arch, dn, bid, expected_voice)) in voice_cases.into_iter().enumerate() {
        let eid = spawn_actor(
            &mut voice_dir,
            Some(&arena),
            sid,
            lvl,
            [1_000.0 + (idx as f64) * 150.0, 0.0, 80.0],
            arch,
            dn,
            400.0,
            bid,
        );
        let e = voice_dir.enemy(eid).expect("enemy");
        assert_eq!(e.voice_profile(), expected_voice, "voice profile mismatch for {sid}");
        assert!(
            e.voice_profile().cue_id(EnemyCombatBarkKind::AggroSpotted).starts_with("bark."),
            "clean-room cue tag must start with bark."
        );
    }
}

// ==================================================================================================
// 2. Bounded Pending Bark Queue Cap (`MAX_PENDING_BARKS = 32`) & High-Priority Retention
// ==================================================================================================

#[test]
fn combat_barks_queue_enforces_max_pending_cap_and_preserves_boss_phase_priority() {
    let arena = open_arena_world();
    let mut dir = WorldEncounterDirector::new(Vec::new(), 904)
        .with_enemy_level(4)
        .with_bark_cooldowns(0.0, 0.0);

    // Spawn 40 grunts + 1 boss Knuckle Dragger.
    let mut grunt_ids = Vec::new();
    for i in 0..40usize {
        let id = spawn_actor(
            &mut dir,
            Some(&arena),
            &format!("cap_grunt_{i}"),
            "SouthernShelf_P",
            [2_000.0 + (i as f64) * 30.0, 0.0, 80.0],
            WorldEnemyKind::MarauderRanged,
            "Bandit Marauder",
            500.0,
            None,
        );
        grunt_ids.push(id);
    }
    let kd_id = spawn_actor(
        &mut dir,
        Some(&arena),
        "knuckle_dragger",
        "Glacial_P",
        [2_400.0, 300.0, 100.0],
        WorldEnemyKind::BossKnuckleDragger,
        "Knuckle Dragger",
        1_000.0,
        Some("knuckle_dragger"),
    );

    // Emit 40 Ambient `TakingFire` barks without draining -> queue MUST cap strictly at MAX_PENDING_BARKS (32).
    for &gid in &grunt_ids {
        let _ = dir.apply_damage_with_impact(gid, 45.0, None, EnemyHitImpactKind::BodyHit);
    }
    assert_eq!(
        dir.pending_combat_barks().len(),
        MAX_PENDING_BARKS,
        "pending bark queue must be strictly capped at MAX_PENDING_BARKS ({MAX_PENDING_BARKS})"
    );
    assert!(
        dir.pending_combat_barks()
            .iter()
            .all(|b| b.priority == EnemyBarkPriority::Ambient)
    );

    // Now trigger Knuckle Dragger `< 50%` HP enrage -> BossPhaseShift (`EnemyBarkPriority::Boss`) must
    // evict an Ambient bark rather than being dropped, keeping queue length strictly == MAX_PENDING_BARKS!
    let _ = dir.apply_damage_with_impact(kd_id, 550.0, None, EnemyHitImpactKind::BodyHit);
    assert_eq!(dir.pending_combat_barks().len(), MAX_PENDING_BARKS);
    assert!(
        dir.pending_combat_barks().iter().any(|b| {
            b.speaker_id == kd_id
                && b.kind == EnemyCombatBarkKind::BossPhaseShift
                && b.priority == EnemyBarkPriority::Boss
        }),
        "BossPhaseShift must preempt Ambient bark when queue is saturated at MAX_PENDING_BARKS"
    );

    let drained = dir.drain_pending_combat_barks();
    assert_eq!(drained.len(), MAX_PENDING_BARKS);
    assert!(dir.pending_combat_barks().is_empty());

    // Direct CombatBarkCoordinator burst test (100 rapid events): never exceeds MAX_PENDING_BARKS.
    let mut coord = CombatBarkCoordinator::new();
    assert!(coord.set_cooldowns(0.0, 0.0));
    let sample_enemy = dir.enemy(kd_id).expect("kd").clone();
    for _ in 0..100 {
        let _ = coord.try_emit(&sample_enemy, EnemyCombatBarkKind::TakingFire, false);
        assert!(coord.pending().len() <= MAX_PENDING_BARKS);
    }
    assert_eq!(coord.pending().len(), MAX_PENDING_BARKS);
}

// ==================================================================================================
// 3. Hit-Stagger / Crit-Flinch Differentiation, Windup Interrupt & Boss Stagger-Immunity (No Stunlock!)
// ==================================================================================================

#[test]
fn hit_stagger_crit_flinch_windup_interruption_and_boss_anti_stunlock() {
    let arena = open_arena_world();
    let player_pos = [0.0, 0.0, 78.0];

    // 3A. Bandit Psycho: charges through light body hits, staggers briefly on crits & shotguns, interrupting windup!
    let mut psycho_dir = WorldEncounterDirector::new(Vec::new(), 905).with_enemy_level(3);
    let p1 = spawn_actor(
        &mut psycho_dir,
        Some(&arena),
        "psycho_poise_1",
        "SouthernShelf_P",
        [120.0, 0.0, 80.0],
        WorldEnemyKind::PsychoMelee,
        "Bandit Psycho",
        200.0,
        None,
    );
    let p2 = spawn_actor(
        &mut psycho_dir,
        Some(&arena),
        "psycho_crit_2",
        "SouthernShelf_P",
        [500.0, 200.0, 80.0],
        WorldEnemyKind::PsychoMelee,
        "Bandit Psycho",
        200.0,
        None,
    );

    // Step until p1 opens MeleeWindup right next to the player.
    for _ in 0..25 {
        let _ = psycho_dir.step_with_collision(player_pos, 0.05, Some(&arena));
        if psycho_dir.enemy(p1).unwrap().is_winding_up_melee() {
            break;
        }
    }
    assert!(
        psycho_dir.enemy(p1).unwrap().is_winding_up_melee(),
        "Psycho must open telegraphed MeleeWindup in close quarters"
    );

    // Light body hit (18 dmg = 9% < 20% Psycho body poise): Psycho charges right through without staggering!
    let _ = psycho_dir.apply_damage_with_impact(p1, 18.0, None, EnemyHitImpactKind::BodyHit);
    assert!(
        !psycho_dir.enemy(p1).unwrap().is_staggered(),
        "Psycho must power through light body hit without staggering"
    );
    assert!(
        psycho_dir.enemy(p1).unwrap().is_winding_up_melee(),
        "light body hit must not cancel Psycho melee windup"
    );

    // Close-range shotgun blast (24 dmg = 12% >= 10% shotgun threshold): staggers Psycho & interrupts windup cleanly!
    let _ = psycho_dir.apply_damage_with_impact(p1, 24.0, None, EnemyHitImpactKind::ShotgunBlast);
    assert!(
        psycho_dir.enemy(p1).unwrap().is_staggered(),
        "ShotgunBlast must stagger charging Psycho"
    );
    assert!(
        !psycho_dir.enemy(p1).unwrap().is_winding_up_melee(),
        "stagger must cleanly interrupt active MeleeWindup"
    );
    let post_interrupt = psycho_dir.step_with_collision(player_pos, 0.35, Some(&arena));
    assert!(
        post_interrupt
            .melee_hits
            .iter()
            .all(|h| h.attacker_id != p1),
        "interrupted Psycho windup must deal zero melee damage during stagger"
    );

    // Light critical hit on p2 (8 dmg = 4%): immediately flinches Psycho!
    let _ = psycho_dir.apply_damage_with_impact(p2, 8.0, None, EnemyHitImpactKind::CriticalHit);
    assert!(
        psycho_dir.enemy(p2).unwrap().is_staggered(),
        "CriticalHit must immediately flinch Bandit Psycho"
    );

    // 3B. Bullymong Adult: shrugs off light body hits, recoils on face crits and cancels ThrowRock windup!
    let mut bm_dir = WorldEncounterDirector::new(Vec::new(), 906).with_enemy_level(3);
    let bm = spawn_actor(
        &mut bm_dir,
        Some(&arena),
        "bm_face_crit",
        "Glacial_P",
        [750.0, 0.0, 76.0],
        WorldEnemyKind::BullymongAdult,
        "Bullymong",
        300.0,
        None,
    );
    let mut entered_throw = false;
    for _ in 0..30 {
        let _ = bm_dir.step_with_collision(player_pos, 0.05, Some(&arena));
        if bm_dir.enemy(bm).unwrap().is_throwing_rock() {
            entered_throw = true;
            break;
        }
    }
    assert!(entered_throw, "Bullymong at 750 uu must enter ThrowRock windup");
    assert!(bm_dir.enemy(bm).unwrap().is_winding_up_attack());

    // Light body hit (25 dmg = 8.3% < 22% body threshold) does NOT interrupt rock throw.
    let _ = bm_dir.apply_damage_with_impact(bm, 25.0, None, EnemyHitImpactKind::BodyHit);
    assert!(!bm_dir.enemy(bm).unwrap().is_staggered());
    assert!(bm_dir.enemy(bm).unwrap().is_throwing_rock());

    // Face crit (30 dmg = 10% >= 8% Bullymong crit threshold) recoils Bullymong & cancels rock throw!
    let _ = bm_dir.apply_damage_with_impact(bm, 30.0, None, EnemyHitImpactKind::CriticalHit);
    assert!(
        bm_dir.enemy(bm).unwrap().is_staggered(),
        "Bullymong must recoil on face crit"
    );
    assert!(
        !bm_dir.enemy(bm).unwrap().is_throwing_rock(),
        "face crit recoil must cleanly interrupt unreleased ThrowRock"
    );
    for _ in 0..10 {
        let rep = bm_dir.step_with_collision(player_pos, 0.05, Some(&arena));
        assert!(
            rep.projectiles.is_empty(),
            "interrupted ThrowRock must emit zero boulder projectiles"
        );
    }

    // 3C. Boss Stagger-Cooldown Immunity (NO STUNLOCK on Knuckle Dragger, Captain Flynt, and Bad Maw!)
    let mut boss_dir = WorldEncounterDirector::new(Vec::new(), 907).with_enemy_level(5);
    let kd = spawn_actor(
        &mut boss_dir,
        Some(&arena),
        "knuckle_dragger",
        "Glacial_P",
        [760.0, 0.0, 100.0],
        WorldEnemyKind::BossKnuckleDragger,
        "Knuckle Dragger",
        2_000.0,
        Some("knuckle_dragger"),
    );
    let flynt = spawn_actor(
        &mut boss_dir,
        Some(&arena),
        "captain_flynt",
        "SouthernShelf_P",
        [950.0, 350.0, 88.0],
        WorldEnemyKind::BossCaptainFlynt,
        "Captain Flynt",
        2_400.0,
        Some("captain_flynt"),
    );
    let bad_maw = spawn_actor(
        &mut boss_dir,
        Some(&arena),
        "bad_maw",
        "Ice_P",
        [520.0, -320.0, 94.0],
        WorldEnemyKind::MarauderRanged,
        "Bad Maw",
        1_800.0,
        Some("bad_maw"),
    );

    // Verify Bad Maw classification + boss poise + boss immunity.
    let bm_inst = boss_dir.enemy(bad_maw).unwrap();
    assert_eq!(bm_inst.subtype, FirstHourEnemySubtype::BadMaw);
    assert!(bm_inst.is_boss);
    assert!(bm_inst.stagger_profile().immunity_cooldown_sec >= 5.0);

    // Step Knuckle Dragger into a live ThrowRock windup, then land a heavy face crit (300 dmg = 15% >= 14%
    // boss crit threshold) -> flinches once, cleanly cancels rock throw, AND locks stagger cooldown immunity!
    let mut kd_entered_throw = false;
    for _ in 0..30 {
        let _ = boss_dir.step_with_collision(player_pos, 0.05, Some(&arena));
        if boss_dir.enemy(kd).unwrap().is_throwing_rock() {
            kd_entered_throw = true;
            break;
        }
    }
    assert!(kd_entered_throw, "Knuckle Dragger at 760 uu must open ThrowRock windup");
    let _ = boss_dir.apply_damage_with_impact(kd, 300.0, None, EnemyHitImpactKind::CriticalHit);
    assert!(boss_dir.enemy(kd).unwrap().is_staggered());
    assert!(
        !boss_dir.enemy(kd).unwrap().is_throwing_rock(),
        "heavy face crit must cleanly cancel Knuckle Dragger's ThrowRock windup"
    );
    assert!(boss_dir.enemy(kd).unwrap().is_stagger_immune());
    assert!(boss_dir.enemy(kd).unwrap().stagger_immunity_sec >= 4.5);

    // Let the brief 0.55 s boss flinch expire (step 0.80 s), verifying zero canceled boulder spawns,
    // then spam 4 heavy crits + apply_stagger: Knuckle Dragger MUST resist stunlock while stagger_immunity_sec > 0!
    for _ in 0..8 {
        let rep = boss_dir.step_with_collision(player_pos, 0.10, Some(&arena));
        assert!(
            rep.projectiles
                .iter()
                .all(|p| !(p.attacker_id == kd && p.projectile_kind == EnemyProjectileKind::ThrownBoulder)),
            "interrupted Knuckle Dragger ThrowRock must not emit a boulder"
        );
    }
    assert!(!boss_dir.enemy(kd).unwrap().is_staggered());
    assert!(boss_dir.enemy(kd).unwrap().is_stagger_immune());
    for _ in 0..4 {
        let _ = boss_dir.apply_damage_with_impact(kd, 320.0, None, EnemyHitImpactKind::CriticalHit);
        assert!(
            !boss_dir.apply_stagger(kd, 1.0),
            "apply_stagger must be blocked during boss stagger immunity"
        );
        assert!(
            !boss_dir.enemy(kd).unwrap().is_staggered(),
            "Knuckle Dragger must NOT be stunlocked during stagger cooldown immunity"
        );
    }

    // Captain Flynt: Flame Cloak active -> 100% stagger-immune even before any prior stagger!
    assert!(boss_dir.activate_flynt_flame_cloak(flynt));
    assert!(boss_dir.enemy(flynt).unwrap().is_stagger_immune());
    let _ = boss_dir.apply_damage_with_impact(flynt, 600.0, None, EnemyHitImpactKind::CriticalHit);
    assert!(
        !boss_dir.enemy(flynt).unwrap().is_staggered(),
        "Captain Flynt must not be staggered out of FlameCloakActive"
    );
    assert!(!boss_dir.apply_stagger(flynt, 1.0));

    // Step until Flynt's Flame Cloak expires -> enters vulnerable window & can be briefly flinched once,
    // then locks 5.5 s stagger immunity (no stunlock!).
    for _ in 0..32 {
        let _ = boss_dir.step_with_collision(player_pos, 0.20, Some(&arena));
        if boss_dir.enemy(flynt).unwrap().is_flynt_vulnerable_window() {
            break;
        }
    }
    assert!(boss_dir.enemy(flynt).unwrap().is_flynt_vulnerable_window());
    let _ = boss_dir.apply_damage_with_impact(flynt, 460.0, None, EnemyHitImpactKind::CriticalHit);
    assert!(
        boss_dir.enemy(flynt).unwrap().is_staggered(),
        "heavy crit during Flynt vulnerable window should briefly flinch him"
    );
    assert!(boss_dir.enemy(flynt).unwrap().stagger_immunity_sec >= 5.0);

    // Step past brief flinch recovery (0.7 s): Flynt is still immune to a second stagger!
    for _ in 0..7 {
        let _ = boss_dir.step_with_collision(player_pos, 0.10, Some(&arena));
    }
    assert!(!boss_dir.enemy(flynt).unwrap().is_staggered());
    let _ = boss_dir.apply_damage_with_impact(flynt, 460.0, None, EnemyHitImpactKind::CriticalHit);
    assert!(
        !boss_dir.enemy(flynt).unwrap().is_staggered(),
        "Captain Flynt must resist stunlock during his 5.5 s stagger immunity window"
    );

    // Bad Maw `< 50%` HP enrage emits BossPhaseShift & shotgun pellets fire in 5-pellet spreads.
    let _ = boss_dir.drain_pending_combat_barks();
    let _ = boss_dir.apply_damage_with_impact(bad_maw, 1_000.0, None, EnemyHitImpactKind::BodyHit);
    assert!(boss_dir.enemy(bad_maw).unwrap().enraged);
    assert!(
        boss_dir
            .pending_combat_barks()
            .iter()
            .any(|b| b.speaker_id == bad_maw && b.kind == EnemyCombatBarkKind::BossPhaseShift),
        "Bad Maw < 50% enrage must emit BossPhaseShift bark"
    );
}

// ==================================================================================================
// 4. Angular Melee Slot Separation: 4 Psychos & 4 Bullymongs Approach from Spread Angles (No Stacking!)
// ==================================================================================================

#[test]
fn angular_melee_slot_separation_spreads_four_psychos_and_four_bullymongs_without_stacking() {
    // 4A. Direct math invariants on `compute_melee_angular_slot`.
    let player = [0.0, 0.0, 78.0];
    let centroid = [600.0, 0.0, 78.0];
    assert_eq!(
        compute_melee_angular_slot(player, centroid, 0, 1, 108.0),
        Some(player),
        "single rusher must run straight at player"
    );
    let mut ring_slots = Vec::new();
    for i in 0..4usize {
        let slot = compute_melee_angular_slot(player, centroid, i, 4, 108.0).expect("valid slot");
        let r = dist_2d(slot, player);
        assert!((r - 108.0).abs() < 1e-6);
        ring_slots.push(slot);
    }
    for i in 0..4usize {
        for j in (i + 1)..4usize {
            let d = dist_2d(ring_slots[i], ring_slots[j]);
            assert!(
                d > 70.0,
                "angular slots {i} and {j} must be well separated (got {d:?} uu)"
            );
        }
    }

    // 4B. 4 Psychos spawned on IDENTICAL [700, 0, 80] coordinates fan out cleanly into spread angles!
    let arena = open_arena_world();
    let mut psycho_dir = WorldEncounterDirector::new(Vec::new(), 908).with_enemy_level(3);
    let mut psycho_ids = Vec::new();
    for i in 0..4usize {
        let id = spawn_actor(
            &mut psycho_dir,
            Some(&arena),
            &format!("stack_psycho_{i}"),
            "SouthernShelf_P",
            [700.0, 0.0, 80.0],
            WorldEnemyKind::PsychoMelee,
            "Bandit Psycho",
            220.0,
            None,
        );
        psycho_ids.push(id);
    }
    for _ in 0..55 {
        let _ = psycho_dir.step_with_collision(player, 0.05, Some(&arena));
    }

    let mut psycho_angles = Vec::new();
    for i in 0..4usize {
        let li = psycho_dir.enemy(psycho_ids[i]).unwrap().location;
        assert!(li.iter().all(|c| c.is_finite()));
        let dist_p = dist_2d(li, player);
        assert!(
            dist_p < 260.0,
            "Psycho {i} must close into melee engagement around player (dist={dist_p:?})"
        );
        psycho_angles.push(atan2_f64(li[1] - player[1], li[0] - player[0]));
        for j in (i + 1)..4usize {
            let lj = psycho_dir.enemy(psycho_ids[j]).unwrap().location;
            let pair_d = dist_2d(li, lj);
            assert!(
                pair_d >= 65.0,
                "Psychos {i} & {j} must never stack at identical coords (dist={pair_d:?} uu)"
            );
        }
    }
    psycho_angles.sort_by(|a, b| a.total_cmp(b));
    let psycho_span = psycho_angles.last().unwrap() - psycho_angles.first().unwrap();
    assert!(
        psycho_span >= 1.0,
        "4 Psychos must fan across >= ~57 deg angular arc around player, got {psycho_span:?} rad"
    );

    // 4C. 4 Bullymongs (1 Adult + 3 Monglets) spawned on IDENTICAL [640, 0, 60] coords separate cleanly!
    let mut bm_dir = WorldEncounterDirector::new(Vec::new(), 909).with_enemy_level(3);
    let mut bm_ids = Vec::new();
    bm_ids.push(spawn_actor(
        &mut bm_dir,
        Some(&arena),
        "stack_bm_adult",
        "Glacial_P",
        [640.0, 0.0, 76.0],
        WorldEnemyKind::BullymongAdult,
        "Bullymong",
        300.0,
        None,
    ));
    for i in 0..3usize {
        bm_ids.push(spawn_actor(
            &mut bm_dir,
            Some(&arena),
            &format!("stack_bm_monglet_{i}"),
            "Glacial_P",
            [640.0, 0.0, 48.0],
            WorldEnemyKind::BullymongMonglet,
            "Bullymong Monglet",
            150.0,
            None,
        ));
    }
    for _ in 0..45 {
        let _ = bm_dir.step_with_collision(player, 0.05, Some(&arena));
    }
    for i in 0..4usize {
        let li = bm_dir.enemy(bm_ids[i]).unwrap().location;
        for j in (i + 1)..4usize {
            let lj = bm_dir.enemy(bm_ids[j]).unwrap().location;
            let pair_d = dist_2d(li, lj);
            assert!(
                pair_d >= 65.0,
                "Bullymong pack members {i} & {j} must not stack (dist={pair_d:?} uu)"
            );
        }
    }
}

// ==================================================================================================
// 5. Marauder Reload-in-Cover & Flank Cadence + Knuckle Dragger / Boom & Bewm / Flynt Boss Rhythm
// ==================================================================================================

#[test]
fn marauder_reload_in_cover_flank_cadence_and_first_hour_boss_rhythm() {
    let arena = open_arena_world();
    let player_pos = [0.0, 0.0, 78.0];

    // 5A. Marauder magazine depletion -> ReloadingInCover pause + Reloading bark + flank strafe switch!
    let mut m_dir = WorldEncounterDirector::new(Vec::new(), 910).with_enemy_level(4);
    let mid = spawn_actor(
        &mut m_dir,
        Some(&arena),
        "cadence_marauder",
        "SouthernShelf_P",
        [720.0, 0.0, 80.0],
        WorldEnemyKind::MarauderRanged,
        "Bandit Marauder",
        400.0,
        None,
    );
    assert_eq!(m_dir.enemy(mid).unwrap().mag_capacity, MARAUDER_MAG_CAPACITY);
    assert_eq!(
        m_dir.enemy(mid).unwrap().mag_rounds_remaining,
        MARAUDER_MAG_CAPACITY
    );

    let mut saw_reload_action = false;
    let mut saw_reload_bark = false;
    let mut saw_post_reload_refill = false;
    let mut shots_while_reloading = 0usize;

    for _ in 0..220 {
        let was_reloading = m_dir.enemy(mid).unwrap().is_reloading();
        let rep = m_dir.step_with_collision(player_pos, 0.05, Some(&arena));
        let cur = m_dir.enemy(mid).unwrap();
        if was_reloading && cur.is_reloading() {
            shots_while_reloading += rep.projectiles.iter().filter(|p| p.attacker_id == mid).count();
        }
        if matches!(cur.combat_action, EnemyCombatAction::ReloadingInCover { .. }) {
            saw_reload_action = true;
            assert!(cur.is_reloading());
            assert!(cur.is_crouched_in_cover());
        }
        if rep
            .combat_barks
            .iter()
            .any(|b| b.speaker_id == mid && b.kind == EnemyCombatBarkKind::Reloading)
        {
            saw_reload_bark = true;
        }
        if saw_reload_action && !cur.is_reloading() && cur.mag_rounds_remaining == MARAUDER_MAG_CAPACITY {
            saw_post_reload_refill = true;
            break;
        }
    }

    assert!(saw_reload_action, "Marauder must enter ReloadingInCover after emptying its magazine");
    assert_eq!(shots_while_reloading, 0, "Marauder must hold fire while reloading in cover");
    assert!(saw_reload_bark, "Marauder must emit Reloading vocal bark when ducking to reload");
    assert!(saw_post_reload_refill, "Marauder must refill full magazine after reload pause");
    assert!(
        m_dir.enemy(mid).unwrap().flank_switch_count >= 2,
        "Marauder must execute flanking strafe switches across bursts & cover reloads (got {})",
        m_dir.enemy(mid).unwrap().flank_switch_count
    );

    // 5B. Knuckle Dragger (Glacial_P) rock-throw telegraph -> enrage BossPhaseShift -> faster boulder cadence.
    let mut kd_dir = WorldEncounterDirector::new(Vec::new(), 911).with_enemy_level(3);
    let kd = spawn_actor(
        &mut kd_dir,
        Some(&arena),
        "knuckle_dragger",
        "Glacial_P",
        [820.0, 0.0, 100.0],
        WorldEnemyKind::BossKnuckleDragger,
        "Knuckle Dragger",
        1_200.0,
        Some("knuckle_dragger"),
    );
    let mut saw_kd_boulder_telegraph = false;
    let mut saw_kd_boulder_shot = false;
    for _ in 0..60 {
        let rep = kd_dir.step_with_collision(player_pos, 0.05, Some(&arena));
        if rep
            .boss_telegraphs
            .iter()
            .any(|t| t.attacker_id == kd && t.kind == BossTelegraphKind::BullymongBoulder)
        {
            saw_kd_boulder_telegraph = true;
        }
        if rep
            .projectiles
            .iter()
            .any(|p| p.attacker_id == kd && p.projectile_kind == EnemyProjectileKind::ThrownBoulder)
        {
            saw_kd_boulder_shot = true;
            break;
        }
    }
    assert!(saw_kd_boulder_telegraph, "Knuckle Dragger must telegraph boulder throw");
    assert!(saw_kd_boulder_shot, "Knuckle Dragger must release ballistic boulder");

    let _ = kd_dir.drain_pending_combat_barks();
    let _ = kd_dir.apply_damage(kd, 650.0, None);
    let kd_enraged = kd_dir.enemy(kd).unwrap();
    assert!(kd_enraged.enraged);
    assert!(
        kd_enraged.boulder_cooldown_sec <= 0.65,
        "enraged Knuckle Dragger should tighten boulder cooldown for immediate phase rhythm"
    );
    assert!(
        kd_dir
            .pending_combat_barks()
            .iter()
            .any(|b| b.speaker_id == kd && b.kind == EnemyCombatBarkKind::BossPhaseShift),
        "Knuckle Dragger enrage must emit BossPhaseShift bark"
    );

    // 5C. Boom & Bewm (SouthernShelf_P): Big Bertha cannon recoil beat, Bewm ThrowingGrenade bark & dismount shift!
    let mut bb_dir = WorldEncounterDirector::new(Vec::new(), 912).with_enemy_level(4);
    let boom = spawn_actor(
        &mut bb_dir,
        Some(&arena),
        "boom",
        "SouthernShelf_P",
        [940.0, 0.0, 88.0],
        WorldEnemyKind::BossBoomBewm,
        "Boom",
        1_000.0,
        Some("boom_bewm"),
    );
    let bewm = spawn_actor(
        &mut bb_dir,
        Some(&arena),
        "bewm",
        "SouthernShelf_P",
        [760.0, 220.0, 88.0],
        WorldEnemyKind::BossBoomBewm,
        "Bewm",
        700.0,
        Some("boom_bewm"),
    );

    let mut saw_boom_recoil = false;
    let mut saw_bewm_grenade_bark = false;
    for _ in 0..80 {
        let rep = bb_dir.step_with_collision(player_pos, 0.05, Some(&arena));
        if rep
            .combat_barks
            .iter()
            .any(|b| b.speaker_id == bewm && b.kind == EnemyCombatBarkKind::ThrowingGrenade)
        {
            saw_bewm_grenade_bark = true;
        }
        if rep
            .projectiles
            .iter()
            .any(|p| p.attacker_id == boom && p.projectile_kind == EnemyProjectileKind::BigBerthaCannonShell)
            && matches!(
                bb_dir.enemy(boom).unwrap().combat_action,
                EnemyCombatAction::MeleeRecovery { remaining_sec }
                    if (remaining_sec - BOOM_CANNON_RECOIL_RECOVERY_SEC).abs() < 0.05
            )
        {
            saw_boom_recoil = true;
        }
        if saw_boom_recoil && saw_bewm_grenade_bark {
            break;
        }
    }
    assert!(saw_boom_recoil, "Boom Big Bertha shot must enter crisp cannon recoil recovery beat");
    assert!(saw_bewm_grenade_bark, "Bewm grenade windup must emit ThrowingGrenade bark");

    let _ = bb_dir.drain_pending_combat_barks();
    let _ = bb_dir.apply_damage(boom, 1_000.0 * (1.0 - BOOM_DISMOUNT_HEALTH_FRAC) + 30.0, None);
    assert!(!bb_dir.enemy(boom).unwrap().is_boom_mounted());
    assert!(
        bb_dir
            .pending_combat_barks()
            .iter()
            .any(|b| b.speaker_id == boom && b.kind == EnemyCombatBarkKind::BossPhaseShift),
        "Boom dismount must emit BossPhaseShift bark"
    );

    // 5D. Captain Flynt (SouthernShelf_P): PerchJump -> FlameCloakActive -> FlameCloakCooldownVulnerable rhythm!
    let mut fl_dir = WorldEncounterDirector::new(Vec::new(), 913).with_enemy_level(5);
    let flynt = spawn_actor(
        &mut fl_dir,
        None,
        "captain_flynt",
        "SouthernShelf_P",
        [880.0, 0.0, 320.0],
        WorldEnemyKind::BossCaptainFlynt,
        "Captain Flynt",
        2_000.0,
        Some("captain_flynt"),
    );

    let mut phase_barks = 0usize;
    let mut saw_cloak_cooldown_telegraph = false;
    for _ in 0..10 {
        let rep = fl_dir.step_with_collision(player_pos, 0.10, None);
        phase_barks += rep
            .combat_barks
            .iter()
            .filter(|b| b.speaker_id == flynt && b.kind == EnemyCombatBarkKind::BossPhaseShift)
            .count();
        if fl_dir.enemy(flynt).unwrap().flynt_state.unwrap().has_jumped_from_perch {
            break;
        }
    }
    // Let Flynt finish landing, then trigger Flame Cloak at 80% HP.
    for _ in 0..30 {
        let rep = fl_dir.step_with_collision(player_pos, 0.10, None);
        phase_barks += rep
            .combat_barks
            .iter()
            .filter(|b| b.speaker_id == flynt && b.kind == EnemyCombatBarkKind::BossPhaseShift)
            .count();
        let f = fl_dir.enemy(flynt).unwrap();
        if !f.is_leaping() && !matches!(f.combat_action, EnemyCombatAction::MeleeRecovery { .. }) {
            break;
        }
    }
    let _ = fl_dir.apply_damage(flynt, 420.0, None);
    let mut elapsed = 0.0f32;
    while elapsed < FLYNT_FLAME_CLOAK_DURATION_SEC + 3.0 {
        let rep = fl_dir.step_with_collision(player_pos, 0.20, None);
        phase_barks += rep
            .combat_barks
            .iter()
            .filter(|b| b.speaker_id == flynt && b.kind == EnemyCombatBarkKind::BossPhaseShift)
            .count();
        if rep
            .boss_telegraphs
            .iter()
            .any(|t| t.attacker_id == flynt && t.kind == BossTelegraphKind::FlyntCloakCooldown)
        {
            saw_cloak_cooldown_telegraph = true;
            break;
        }
        elapsed += 0.20;
    }

    let f_state = fl_dir.enemy(flynt).unwrap().flynt_state.unwrap();
    assert_eq!(f_state.phase, FlyntPhase::FlameCloakCooldownVulnerable);
    assert!(
        f_state.phase_transition_count >= 3,
        "Flynt must record PerchJump + FlameCloakActive + FlameCloakCooldownVulnerable transitions (got {})",
        f_state.phase_transition_count
    );
    assert!(
        saw_cloak_cooldown_telegraph,
        "Flynt must emit readable FlyntCloakCooldown telegraph when vulnerable window opens"
    );
    assert!(
        phase_barks >= 3,
        "Flynt must emit BossPhaseShift barks across all 3 phase transitions (got {phase_barks})"
    );
}

// ==================================================================================================
// 6. NaN / Inf / Negative `dt` & Position Safety Guards
// ==================================================================================================

#[test]
fn nan_inf_and_negative_dt_position_and_param_safety_guards() {
    let arena = open_arena_world();
    let mut dir = WorldEncounterDirector::new(Vec::new(), 914).with_enemy_level(3);

    // Non-finite spawn coordinates, yaw, and HP override must sanitize cleanly.
    let bad_spawn_id = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "nan_sanitized_psycho".to_string(),
                level_name: "SouthernShelf_P".to_string(),
                location: [f64::NAN, f64::INFINITY, f64::NEG_INFINITY],
                yaw_deg: f32::NAN,
                archetype: WorldEnemyKind::PsychoMelee,
                level: 0,
                max_hp_override: Some(f32::NAN),
                max_shield_override: Some(f32::NEG_INFINITY),
                display_name_override: Some("Bandit Psycho".to_string()),
                boss_id: None,
                encounter_tag: None,
                blueprint: None,
            },
            Some(&arena),
        )
        .expect("sanitized spawn must succeed");
    let spawned = dir.enemy(bad_spawn_id).unwrap().clone();
    assert!(spawned.location.iter().all(|c| c.is_finite()));
    assert!(spawned.yaw_deg.is_finite());
    assert!(spawned.hp.is_finite() && spawned.hp > 0.0);
    assert!(spawned.max_hp.is_finite() && spawned.max_hp > 0.0);

    // Invalid bark cooldown updates must be rejected without mutating state.
    assert!(!dir.set_bark_cooldowns(f32::NAN, 1.0));
    assert!(!dir.set_bark_cooldowns(1.0, f32::INFINITY));
    assert!(!dir.set_bark_cooldowns(-0.5, 1.0));
    assert!(!dir.set_bark_cooldowns(1.0, -2.0));

    // Invalid damage, stagger, hit-flinch, cryo-slow, and leash overrides must fail cleanly.
    for bad_val in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -10.0] {
        assert!(
            dir.apply_damage_with_impact(bad_spawn_id, bad_val, None, EnemyHitImpactKind::CriticalHit)
                .is_none()
        );
        assert!(!dir.apply_stagger(bad_spawn_id, bad_val));
        assert!(!dir.apply_cryo_slow(bad_spawn_id, 0.5, bad_val));
    }
    assert!(!dir.trigger_hit_flinch(bad_spawn_id, [f64::NAN, 0.0], 200.0, f32::NAN));
    assert!(!dir.set_enemy_leash_range(bad_spawn_id, f64::NAN));
    assert!(!dir.set_enemy_leash_range(bad_spawn_id, -100.0));

    // Non-finite / negative / zero `dt` and non-finite player locations must never mutate state or panic!
    let before = dir.enemy(bad_spawn_id).unwrap().clone();
    let before_sim_t = dir.bark_coordinator().sim_time_sec();
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -0.25] {
        let rep = dir.step_with_collision([0.0, 0.0, 78.0], bad_dt, Some(&arena));
        assert!(rep.combat_barks.is_empty());
        assert!(rep.projectiles.is_empty());
        assert!(rep.melee_hits.is_empty());
    }
    for bad_player in [
        [f64::NAN, 0.0, 0.0],
        [0.0, f64::INFINITY, 0.0],
        [0.0, 0.0, f64::NEG_INFINITY],
    ] {
        let rep = dir.step_with_collision(bad_player, 0.05, Some(&arena));
        assert!(rep.combat_barks.is_empty());
    }
    assert_eq!(dir.enemy(bad_spawn_id).unwrap().location, before.location);
    assert_eq!(dir.enemy(bad_spawn_id).unwrap().hp, before.hp);
    assert_eq!(dir.bark_coordinator().sim_time_sec(), before_sim_t);

    // Pure helpers must return None cleanly on NaN/Inf/negative inputs.
    assert!(compute_melee_angular_slot([f64::NAN, 0.0, 0.0], [100.0, 0.0, 0.0], 0, 4, 100.0).is_none());
    assert!(compute_melee_angular_slot([0.0, 0.0, 0.0], [f64::INFINITY, 0.0, 0.0], 0, 4, 100.0).is_none());
    assert!(compute_melee_angular_slot([0.0, 0.0, 0.0], [100.0, 0.0, 0.0], 0, 4, -50.0).is_none());
    assert!(compute_melee_angular_slot([0.0, 0.0, 0.0], [100.0, 0.0, 0.0], 0, 0, 100.0).is_none());

    let dummy_profile = ArchetypeStaggerProfile {
        body_threshold_frac: 0.20,
        crit_threshold_frac: 0.05,
        heavy_impact_threshold_frac: 0.10,
        body_stagger_sec: 0.5,
        crit_flinch_sec: 0.5,
        immunity_cooldown_sec: 2.0,
        high_poise: false,
    };
    assert!(evaluate_stagger_trigger(dummy_profile, f32::NAN, 50.0, false, EnemyHitImpactKind::CriticalHit).is_none());
    assert!(evaluate_stagger_trigger(dummy_profile, 100.0, f32::INFINITY, false, EnemyHitImpactKind::CriticalHit).is_none());
    assert!(evaluate_stagger_trigger(dummy_profile, 100.0, -5.0, false, EnemyHitImpactKind::CriticalHit).is_none());
    assert!(evaluate_stagger_trigger(dummy_profile, 0.0, 10.0, false, EnemyHitImpactKind::CriticalHit).is_none());
}
