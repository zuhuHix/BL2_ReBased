    use super::campaign_npcs::campaign_map_matches;
use super::*;
    use ow_assets::mission_log::ExtractedObjectiveDef;

    fn synthetic_mission_def() -> ExtractedMissionDef {
        ExtractedMissionDef {
            id: "SynthGroup.M_RangeDrill".to_string(),
            name: "Synthetic Range Drill".to_string(),
            summary: "Verify target calibration at the courtyard range.".to_string(),
            description: "Speak with the range officer, enter the lane, and clear the dummy."
                .to_string(),
            turn_in_description: Some("Report back to the range officer for payout.".to_string()),
            teaser: Some("Range drill open.".to_string()),
            level: 8,
            xp: 395,
            credits: 120,
            objectives: vec![
                ExtractedObjectiveDef {
                    name: "ObjGoRange".to_string(),
                    progress_message: "Step into calibration lane".to_string(),
                    count: 1,
                    optional: false,
                },
                ExtractedObjectiveDef {
                    name: "ObjHitDummy".to_string(),
                    progress_message: "Destroy range dummy".to_string(),
                    count: 1,
                    optional: false,
                },
            ],
        }
    }

    #[test]
    fn full_mission_lifecycle_views_landmarks_prompts_and_rewards() {
        let giver = [1000.0, 2000.0, 100.0];
        let range = [1800.0, 2000.0, 100.0];
        let mut mission = SanctuaryFireMissionState::new(Some(synthetic_mission_def()), giver, range, 200.0);
        mission.set_player_progression(8, 45);
        let rev0 = mission.revision();

        // 1. NotStarted: hidden from active Mission Log & HUD tracker; Marcus shows eligible landmark.
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::NotStarted);
        let log0 = mission.to_mission_log_view();
        assert!(log0.tracked_missions.is_empty());
        assert_eq!(log0.player_level, 8);
        assert_eq!(log0.xp_percent, 45);
        assert!(mission.to_hud_tracker().is_none());
        let lm0 = mission.map_landmarks();
        assert_eq!(lm0.len(), 1);
        assert_eq!(lm0[0].kind, "eligible");
        assert_eq!(lm0[0].position, [1000.0, 2000.0, 100.0]);

        // Aim checks: out of range (> 350 uu) returns None.
        let far_eye = [600.0, 2000.0, 100.0]; // 400 uu away along -X
        assert_eq!(mission.aim_prompt(far_eye, Rotator::default()), None);
        assert_eq!(mission.try_interact(far_eye, Rotator::default()), None);

        // Aim checks: in range (200 uu away) but looking 180 deg away returns None.
        let near_eye = [800.0, 2000.0, 100.0]; // +X points directly at giver
        let away_rot = Rotator::new(0, 32768, 0);
        assert_eq!(mission.aim_prompt(near_eye, away_rot), None);
        assert_eq!(mission.try_interact(near_eye, away_rot), None);

        // Aim checks: in range and facing +X (toward giver) shows "Accept Mission".
        assert_eq!(
            mission.aim_prompt(near_eye, Rotator::default()).as_deref(),
            Some("Accept Mission")
        );

        // 2. Accept: NotStarted -> GoToRange.
        let accept = mission
            .try_interact(near_eye, Rotator::default())
            .expect("accept interaction must succeed");
        assert!(accept.accepted);
        assert!(!accept.completed);
        assert_eq!(accept.reward_xp, 0);
        assert_eq!(accept.reward_credits, 0);
        assert!(accept.reward_drop_pos.is_none());
        assert!(accept.status_toast.contains("Synthetic Range Drill"));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::GoToRange);
        assert!(mission.revision() > rev0);

        // Active prompt at Marcus during GoToRange is "Talk to Marcus".
        assert_eq!(
            mission.aim_prompt(near_eye, Rotator::default()).as_deref(),
            Some("Talk to Marcus")
        );
        let reminder = mission
            .try_interact(near_eye, Rotator::default())
            .expect("talking mid-mission returns reminder");
        assert!(!reminder.accepted && !reminder.completed);

        // HUD tracker & Map landmark during GoToRange.
        let hud1 = mission.to_hud_tracker().expect("HUD tracker active");
        assert_eq!(hud1.mission, "Synthetic Range Drill");
        assert!(!hud1.turn_in);
        assert_eq!(hud1.lines.len(), 1);
        assert_eq!(hud1.lines[0].text, "Step into calibration lane");
        assert!(!hud1.lines[0].complete);

        let lm1 = mission.map_landmarks();
        assert_eq!(lm1.len(), 1);
        assert_eq!(lm1[0].kind, "objective");
        assert_eq!(lm1[0].position, [1800.0, 2000.0, 100.0]);

        // 3. Enter range zone: outside does not advance; inside transitions GoToRange -> KillTargetWithFire.
        assert!(!mission.on_player_position([1500.0, 2000.0, 100.0]));
        assert!(!mission.on_player_position([f64::NAN, 2000.0, 100.0]));
        let rev1 = mission.revision();
        assert!(mission.on_player_position([1700.0, 2000.0, 100.0]));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(mission.revision() > rev1);

        let hud2 = mission.to_hud_tracker().expect("HUD tracker active");
        assert_eq!(hud2.lines.len(), 3); // GoToRange done + KillTarget + optional fire bonus hint
        assert!(hud2.lines[0].complete);
        assert!(!hud2.lines[1].complete);
        assert!(hud2.lines[2].optional);

        // 4. Kill target with fire: KillTargetWithFire -> ReadyToTurnIn.
        let rev2 = mission.revision();
        assert!(mission.on_range_target_killed(true));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
        assert!(mission.fire_bonus_achieved());
        assert!(mission.revision() > rev2);

        let hud3 = mission.to_hud_tracker().expect("HUD tracker turn-in");
        assert!(hud3.turn_in);
        assert!(hud3.lines.iter().all(|l| l.complete));

        let lm3 = mission.map_landmarks();
        assert_eq!(lm3.len(), 1);
        assert_eq!(lm3[0].kind, "turnin");
        assert_eq!(lm3[0].position, [1000.0, 2000.0, 100.0]);

        let log3 = mission.to_mission_log_view();
        assert_eq!(
            log3.active_mission_summary,
            "Report back to the range officer for payout."
        );
        assert_eq!(log3.tracked_missions.len(), 1);
        assert!(!log3.tracked_missions[0].completed);
        assert!(log3.tracked_missions[0].tracked);
        assert_eq!(log3.active_mission_reward_xp, 395);
        assert_eq!(log3.active_mission_reward_credits, 120);

        // 5. Turn in at Marcus: ReadyToTurnIn -> Complete with XP, credits, and reward drop pos.
        assert_eq!(
            mission.aim_prompt(near_eye, Rotator::default()).as_deref(),
            Some("Turn In Mission")
        );
        let rev3 = mission.revision();
        let turn_in = mission
            .try_interact(near_eye, Rotator::default())
            .expect("turn-in must succeed");
        assert!(!turn_in.accepted);
        assert!(turn_in.completed);
        assert_eq!(turn_in.reward_xp, 395);
        assert_eq!(turn_in.reward_credits, 120);
        let drop_pos = turn_in.reward_drop_pos.expect("reward drop pos must exist");
        assert!(all_finite_v3(drop_pos));
        assert!(drop_pos[0] < giver[0] && drop_pos[0] > near_eye[0]);
        assert!(turn_in.status_toast.contains("+395 XP"));
        assert!(turn_in.status_toast.contains("+$120"));
        assert!(turn_in.status_toast.contains("[Incendiary Bonus]"));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::Complete);
        assert!(mission.revision() > rev3);

        // 6. Complete: no prompt, no interact, no HUD tracker, no map landmarks, completed Mission Log entry.
        assert_eq!(mission.aim_prompt(near_eye, Rotator::default()), None);
        assert_eq!(mission.try_interact(near_eye, Rotator::default()), None);
        assert!(mission.to_hud_tracker().is_none());
        assert!(mission.map_landmarks().is_empty());
        let log4 = mission.to_mission_log_view();
        assert_eq!(log4.tracked_missions.len(), 1);
        assert!(log4.tracked_missions[0].completed);
        assert!(!log4.tracked_missions[0].tracked);
    }

    #[test]
    fn fallback_labels_and_require_fire_gating_and_force_stage() {
        let mut mission = SanctuaryFireMissionState::from_definition(None)
            .with_giver_location([100.0, 0.0, 0.0])
            .with_range_zone([400.0, 0.0, 0.0], 150.0);
        assert_eq!(mission.mission_title(), FALLBACK_MISSION_TITLE);
        assert_eq!(mission.mission_level(), 1);
        assert_eq!(mission.reward_xp(), 0);
        assert!(!mission.require_fire);

        // Default require_fire = false allows non-elemental kills so Maya cannot softlock.
        mission.force_stage(SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(mission.on_range_target_killed(false));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
        assert!(!mission.fire_bonus_achieved());

        // When require_fire = true, non-fire kills do not advance; fire kills do.
        mission.set_require_fire(true);
        mission.force_stage(SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(!mission.on_range_target_killed(false));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(mission.on_range_target_killed(true));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
        assert!(mission.fire_bonus_achieved());

        // Untracking hides the HUD tracker without losing stage.
        mission.set_tracked(false);
        assert!(mission.to_hud_tracker().is_none());
        mission.set_tracked(true);
        assert!(mission.to_hud_tracker().is_some());
    }

    #[test]
    fn range_combatants_damage_kill_loot_drop_and_pawn_snapshots() {
        let target_loc = [1850.0, 2050.0, 100.0];
        let mut combat = SanctuaryRangeCombatState::new(target_loc);
        assert_eq!(combat.combatants().len(), 1);
        assert_eq!(combat.combatants()[0].id, RANGE_TARGET_DUMMY_ID);
        assert_eq!(combat.combatants()[0].health_fraction(), 1.0);

        let snaps0 = combat.to_pawn_snapshots();
        assert_eq!(snaps0.len(), 1);
        assert_eq!(snaps0[0].actor.path, RANGE_TARGET_DUMMY_ID);
        assert_eq!(snaps0[0].role, PawnRole::Enemy);
        assert_eq!(snaps0[0].pose_state, PawnPoseState::Alive);
        assert_eq!(snaps0[0].visible, Some(true));

        // Partial damage lowers HP without killing.
        assert!(combat.apply_damage_by_path(RANGE_TARGET_DUMMY_ID, 50.0, false).is_none());
        assert!((combat.combatants()[0].hp - 70.0).abs() < 1.0e-6);
        assert!(combat.combatants()[0].alive);

        // Non-finite / non-positive damage ignored safely.
        assert!(combat.apply_damage_by_path(RANGE_TARGET_DUMMY_ID, f64::NAN, true).is_none());
        assert!(combat.apply_damage_by_path(RANGE_TARGET_DUMMY_ID, -25.0, true).is_none());
        assert!((combat.combatants()[0].hp - 70.0).abs() < 1.0e-6);

        // Lethal fire damage kills dummy and emits loot-drop event once.
        let kill = combat
            .apply_damage_by_path(RANGE_TARGET_DUMMY_ID, 90.0, true)
            .expect("lethal damage must emit RangeKillEvent");
        assert_eq!(kill.path, RANGE_TARGET_DUMMY_ID);
        assert_eq!(kill.name, RANGE_TARGET_DUMMY_NAME);
        assert_eq!(kill.location, target_loc);
        assert!(kill.was_fire);
        assert!(kill.spawn_loot_drop);
        assert!(!combat.combatants()[0].alive);
        assert_eq!(combat.combatants()[0].health_fraction(), 0.0);

        // Further damage on dead combatant produces no duplicate kill.
        assert!(combat.apply_damage_by_path(RANGE_TARGET_DUMMY_ID, 50.0, true).is_none());

        // Snapshot updates cleanly to Dead and hidden.
        let snaps1 = combat.to_pawn_snapshots();
        assert_eq!(snaps1[0].pose_state, PawnPoseState::Dead);
        assert_eq!(snaps1[0].visible, Some(false));
        let health_tbl = combat.pawn_health_table();
        assert_eq!(health_tbl[0].0, RANGE_TARGET_DUMMY_ID);
        assert_eq!(health_tbl[0].1, 0.0);
        assert_eq!(health_tbl[0].2, DEFAULT_RANGE_DUMMY_HP as f32);
    }

    #[test]
    fn hostile_skirmisher_cadence_facing_suppression_cap_and_nan_sanitization() {
        let mut combat = SanctuaryRangeCombatState::empty();
        // Inject dirty NaN/Inf combatant fields and verify sanitization.
        assert!(combat.spawn_combatant(SanctuaryRangeCombatant {
            id: RANGE_SKIRMISHER_ID.to_string(),
            name: RANGE_SKIRMISHER_NAME.to_string(),
            location: [f64::NAN, f64::INFINITY, 0.0],
            yaw_rad: f32::NAN,
            hp: f64::NAN,
            max_hp: -10.0,
            alive: true,
            hostile: true,
            attack_cooldown_sec: 0.4,
            attack_interval_sec: 0.5,
            attack_damage: 22.0,
            attack_range_uu: 500.0,
            loot_dropped: false,
            ai_behavior: EnemyAiBehavior::StationaryDummy,
            ..SanctuaryRangeCombatant::new_hostile_skirmisher(DEFAULT_RANGE_CENTER)
        }));
        let s = &combat.combatants()[0];
        assert_eq!(s.location, DEFAULT_RANGE_CENTER);
        assert_eq!(s.max_hp, DEFAULT_RANGE_SKIRMISHER_HP);
        assert_eq!(s.hp, DEFAULT_RANGE_SKIRMISHER_HP);
        assert!(s.yaw_rad.is_finite());

        // Out-of-range player suppresses attacks while still facing player.
        let far_player = [DEFAULT_RANGE_CENTER[0] + 1000.0, DEFAULT_RANGE_CENTER[1], 0.0];
        assert!(combat.step(0.25, far_player, true).is_empty());
        assert!(combat.step(0.25, far_player, true).is_empty());

        // Dead player suppresses attacks even in range.
        let near_player = [DEFAULT_RANGE_CENTER[0], DEFAULT_RANGE_CENTER[1] + 200.0, 0.0];
        assert!(combat.step(0.25, near_player, false).is_empty());
        assert!(combat.step(0.25, near_player, false).is_empty());

        // Non-finite dt / player_loc are ignored cleanly.
        assert!(combat.step(f32::NAN, near_player, true).is_empty());
        assert!(combat.step(-0.1, near_player, true).is_empty());
        assert!(combat.step(0.2, [f64::INFINITY, 0.0, 0.0], true).is_empty());

        // Alive player in range (+Y from skirmisher): faces +PI/2 and fires after cooldown expires.
        assert!(combat.step(0.2, near_player, true).is_empty());
        let expected_yaw = std::f32::consts::FRAC_PI_2;
        assert!((combat.combatants()[0].yaw_rad - expected_yaw).abs() < 1.0e-4);
        let hits = combat.step(0.25, near_player, true);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].source_id, RANGE_SKIRMISHER_ID);
        assert_eq!(hits[0].damage, 22.0);
        assert!(hits[0].damage.is_finite() && hits[0].damage > 0.0);

        // Enforce strict MAX_SANCTUARY_RANGE_COMBATANTS cap.
        for i in 1..MAX_SANCTUARY_RANGE_COMBATANTS {
            assert!(combat.spawn_combatant(SanctuaryRangeCombatant {
                id: format!("SanctuarySlice.Extra_{i}"),
                ..SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
            }));
        }
        assert_eq!(combat.combatants().len(), MAX_SANCTUARY_RANGE_COMBATANTS);
        assert!(!combat.spawn_combatant(SanctuaryRangeCombatant {
            id: "SanctuarySlice.Overflow".to_string(),
            ..SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
        }));
    }

    #[test]
    fn review_regressions_require_fire_force_stage_and_health_table_f32_clamping() {
        let mut mission = SanctuaryFireMissionState::from_definition(Some(synthetic_mission_def()));
        assert!(!mission.require_fire());
        let rev0 = mission.revision();
        mission.set_require_fire(true);
        assert!(mission.require_fire());
        assert!(mission.revision() > rev0);

        mission.force_stage(SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(mission.on_range_target_killed(true));
        assert!(mission.fire_bonus_achieved());
        mission.force_stage(SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(!mission.fire_bonus_achieved());

        let dead = SanctuaryRangeCombatant {
            alive: false,
            hp: 50.0,
            ..SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
        }
        .sanitized();
        assert!(!dead.alive);
        assert_eq!(dead.hp, 0.0);

        let mut extreme = SanctuaryRangeCombatState::empty();
        assert!(extreme.spawn_combatant(SanctuaryRangeCombatant {
            id: "SanctuarySlice.HugeHp".to_string(),
            max_hp: f64::MAX,
            hp: f64::MAX,
            ..SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
        }));
        assert!(extreme.spawn_combatant(SanctuaryRangeCombatant {
            id: "SanctuarySlice.TinyHp".to_string(),
            max_hp: 1.0e-300,
            hp: 1.0e-300,
            ..SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
        }));
        let tbl = extreme.pawn_health_table();
        assert_eq!(tbl.len(), 2);
        assert!(tbl[0].1.is_finite() && tbl[0].2.is_finite() && tbl[0].2 == 1.0);
        assert!(tbl[1].1.is_finite() && tbl[1].2.is_finite() && tbl[1].2 == 1.0);
    }

    #[test]
    fn shield_absorption_overflow_break_flag_and_recharge_delay_rate() {
        let mut combat = SanctuaryRangeCombatState::empty();
        let target = SanctuaryRangeCombatant::new_target_dummy([100.0, 0.0, 0.0])
            .with_shield(80.0)
            .with_shield_recharge(1.0, 40.0);
        assert!(combat.spawn_combatant(target));
        assert_eq!(combat.combatants()[0].shield_fraction(), 1.0);

        // Partial Kinetic hit (30 dmg): absorbed fully by shield, HP untouched, shield_broken = false.
        let ev1 = combat
            .apply_damage(RANGE_TARGET_DUMMY_ID, 30.0)
            .expect("kinetic hit must return CombatDamageEvent");
        assert_eq!(ev1.element, DamageElement::Kinetic);
        assert!(!ev1.shield_broken);
        assert!(!ev1.killed);
        assert!(!ev1.is_critical);
        assert!(!ev1.is_dot);
        assert!((ev1.amount - 30.0).abs() < 1.0e-4);
        assert!((combat.combatants()[0].shield - 50.0).abs() < 1.0e-6);
        assert!((combat.combatants()[0].hp - DEFAULT_RANGE_DUMMY_HP).abs() < 1.0e-6);

        // Wait 0.75 s (< 1.0 s delay): shield must NOT recharge yet.
        for _ in 0..3 {
            combat.step(0.25, [0.0, 0.0, 0.0], true);
        }
        assert!((combat.combatants()[0].shield - 50.0).abs() < 1.0e-6);

        // Wait 0.50 s more (0.25 s finishes delay, 0.25 s recharges at 40/s = +10 shield -> 60).
        combat.step(0.25, [0.0, 0.0, 0.0], true);
        combat.step(0.25, [0.0, 0.0, 0.0], true);
        assert!((combat.combatants()[0].shield - 60.0).abs() < 1.0e-4);

        // Overflow hit: 80 Kinetic breaks 60 shield and spills 20 into HP -> HP = 100, shield_broken = true.
        let ev2 = combat
            .apply_damage(RANGE_TARGET_DUMMY_ID, 80.0)
            .expect("overflow hit must succeed");
        assert!(ev2.shield_broken);
        assert!(!ev2.killed);
        assert!((ev2.amount - 80.0).abs() < 1.0e-4);
        assert_eq!(combat.combatants()[0].shield, 0.0);
        assert!((combat.combatants()[0].hp - (DEFAULT_RANGE_DUMMY_HP - 20.0)).abs() < 1.0e-6);

        // After delay expires again, shield recharges smoothly and clamps at max_shield (80).
        for _ in 0..16 {
            combat.step(0.25, [0.0, 0.0, 0.0], true);
        }
        assert!((combat.combatants()[0].shield - 80.0).abs() < 1.0e-4);
    }

    #[test]
    fn elemental_effectiveness_and_slag_amplification() {
        // Card element parser & color palette sanity.
        assert_eq!(DamageElement::from_card_element(None), DamageElement::Kinetic);
        assert_eq!(
            DamageElement::from_card_element(Some("Incendiary")),
            DamageElement::Fire
        );
        assert_eq!(
            DamageElement::from_card_element(Some("SHOCK")),
            DamageElement::Shock
        );
        assert_eq!(
            DamageElement::from_card_element(Some("Corrosive")),
            DamageElement::Corrosive
        );
        assert_eq!(
            DamageElement::from_card_element(Some("Explosive")),
            DamageElement::Explosive
        );
        assert_eq!(
            DamageElement::from_card_element(Some("Slag")),
            DamageElement::Slag
        );
        for elem in [
            DamageElement::Kinetic,
            DamageElement::Fire,
            DamageElement::Shock,
            DamageElement::Corrosive,
            DamageElement::Explosive,
            DamageElement::Slag,
        ] {
            let rgb = elem.color_rgb();
            assert!(rgb.iter().all(|c| c.is_finite() && (0.0..=1.0).contains(c)));
        }

        // 1. Fire vs Flesh = 1.5x (20 -> 30).
        let mut combat = SanctuaryRangeCombatState::empty();
        let mut flesh = SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
            .with_armor(EnemyArmorKind::Flesh);
        flesh.id = "Synth.Flesh".to_string();
        flesh.hp = 200.0;
        flesh.max_hp = 200.0;
        assert!(combat.spawn_combatant(flesh));

        let ev_fire_flesh = combat
            .apply_elemental_damage("Synth.Flesh", 20.0, DamageElement::Fire, false, 0.0, 0.0, None)
            .expect("fire vs flesh");
        assert!((ev_fire_flesh.amount - 30.0).abs() < 1.0e-4);
        assert!((combat.combatants()[0].hp - 170.0).abs() < 1.0e-6);

        // 2. Shock vs Shield = 2.0x; Fire vs Shield = 0.75x; Explosive vs Shield = 0.8x.
        let mut shielded = SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
            .with_shield(200.0)
            .with_armor(EnemyArmorKind::Shielded);
        shielded.id = "Synth.Shielded".to_string();
        shielded.hp = 200.0;
        shielded.max_hp = 200.0;
        assert!(combat.spawn_combatant(shielded));

        let ev_shock_shield = combat
            .apply_elemental_damage("Synth.Shielded", 25.0, DamageElement::Shock, false, 0.0, 0.0, None)
            .expect("shock vs shield");
        assert!((ev_shock_shield.amount - 50.0).abs() < 1.0e-4);
        let ev_fire_shield = combat
            .apply_elemental_damage("Synth.Shielded", 40.0, DamageElement::Fire, false, 0.0, 0.0, None)
            .expect("fire vs shield");
        assert!((ev_fire_shield.amount - 30.0).abs() < 1.0e-4);
        let ev_exp_shield = combat
            .apply_elemental_damage(
                "Synth.Shielded",
                25.0,
                DamageElement::Explosive,
                false,
                0.0,
                0.0,
                None,
            )
            .expect("explosive vs shield");
        assert!((ev_exp_shield.amount - 20.0).abs() < 1.0e-4);
        let shield_rem = combat
            .combatants()
            .iter()
            .find(|c| c.id == "Synth.Shielded")
            .unwrap()
            .shield;
        assert!((shield_rem - 100.0).abs() < 1.0e-5);

        // 3. Corrosive vs Armor = 1.5x; Fire vs Armor = 0.75x.
        let mut armored = SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
            .with_armor(EnemyArmorKind::Armored);
        armored.id = "Synth.Armored".to_string();
        armored.hp = 200.0;
        armored.max_hp = 200.0;
        assert!(combat.spawn_combatant(armored));

        let ev_corr_armor = combat
            .apply_elemental_damage(
                "Synth.Armored",
                20.0,
                DamageElement::Corrosive,
                false,
                0.0,
                0.0,
                None,
            )
            .expect("corrosive vs armor");
        assert!((ev_corr_armor.amount - 30.0).abs() < 1.0e-4);
        let ev_fire_armor = combat
            .apply_elemental_damage("Synth.Armored", 40.0, DamageElement::Fire, false, 0.0, 0.0, None)
            .expect("fire vs armor");
        assert!((ev_fire_armor.amount - 30.0).abs() < 1.0e-4);

        // 4. Slag applies debuff without self-amplifying, then amplifies subsequent Kinetic (2x)
        //    and Fire vs Flesh (2x * 1.5x = 3x).
        let ev_slag = combat
            .apply_elemental_damage("Synth.Flesh", 10.0, DamageElement::Slag, false, 0.0, 1.0, None)
            .expect("slag hit");
        assert!((ev_slag.amount - 10.0).abs() < 1.0e-4);
        assert!(combat.combatants()[0].is_slagged());

        let ev_slag_again = combat
            .apply_elemental_damage("Synth.Flesh", 10.0, DamageElement::Slag, false, 0.0, 1.0, None)
            .expect("second slag hit does not self-amp");
        assert!((ev_slag_again.amount - 10.0).abs() < 1.0e-4);

        let ev_kin_slagged = combat
            .apply_elemental_damage("Synth.Flesh", 15.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("slagged kinetic hit");
        assert!((ev_kin_slagged.amount - 30.0).abs() < 1.0e-4);

        let ev_fire_slagged = combat
            .apply_elemental_damage("Synth.Flesh", 10.0, DamageElement::Fire, false, 0.0, 0.0, None)
            .expect("slagged fire vs flesh");
        assert!((ev_fire_slagged.amount - 30.0).abs() < 1.0e-4);
    }

    #[test]
    fn elemental_dots_tick_periodically_kill_cleanly_and_clamp_non_finite_inputs() {
        let mut combat = SanctuaryRangeCombatState::empty();
        let mut target = SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
            .with_armor(EnemyArmorKind::Flesh);
        target.hp = 60.0;
        target.max_hp = 60.0;
        assert!(combat.spawn_combatant(target));

        // Non-finite / negative damage and non-finite DoT DPS must be ignored / clamped safely.
        assert!(
            combat
                .apply_elemental_damage(
                    RANGE_TARGET_DUMMY_ID,
                    f64::NAN,
                    DamageElement::Fire,
                    false,
                    30.0,
                    1.0,
                    None,
                )
                .is_none()
        );
        assert!(
            combat
                .apply_elemental_damage(
                    RANGE_TARGET_DUMMY_ID,
                    f64::INFINITY,
                    DamageElement::Fire,
                    false,
                    30.0,
                    1.0,
                    None,
                )
                .is_none()
        );
        // Valid direct hit with NaN status_dps must not poison burn_dot.
        let _ = combat
            .apply_elemental_damage(
                RANGE_TARGET_DUMMY_ID,
                10.0,
                DamageElement::Fire,
                false,
                f64::NAN,
                1.0,
                None,
            )
            .expect("direct hit succeeds even with NaN status_dps");
        assert!(!combat.combatants()[0].is_burning());
        // Fire vs Flesh: 10 * 1.5 = 15 -> 45 HP remaining.
        assert!((combat.combatants()[0].hp - 45.0).abs() < 1.0e-5);

        // Apply Burn DoT (30 DPS, 100% chance) with 10 raw direct Fire dmg (15 HP -> 30 HP left).
        let _ = combat
            .apply_elemental_damage(
                RANGE_TARGET_DUMMY_ID,
                10.0,
                DamageElement::Fire,
                false,
                30.0,
                1.0,
                None,
            )
            .expect("burn application");
        assert!(combat.combatants()[0].is_burning());
        assert!((combat.combatants()[0].hp - 30.0).abs() < 1.0e-5);

        // Step 0.20 s (< 0.333 s): no DoT tick yet.
        combat.step(0.20, [0.0, 0.0, 0.0], true);
        assert!((combat.combatants()[0].hp - 30.0).abs() < 1.0e-5);

        // Step 0.15 s (total 0.35 s >= 0.333 s): 1 Burn tick deals 30 * 0.333 * 1.5 = 14.985 dmg!
        combat.step(0.15, [0.0, 0.0, 0.0], true);
        let expected_tick = 30.0 * f64::from(DOT_TICK_INTERVAL_SEC) * 1.5;
        assert!((combat.combatants()[0].hp - (30.0 - expected_tick)).abs() < 1.0e-4);
        assert!(
            combat
                .recent_damage_events()
                .iter()
                .any(|e| e.is_dot && e.element == DamageElement::Fire && !e.killed)
        );

        // Step enough ticks for Burn DoT to finish the target off cleanly.
        for _ in 0..8 {
            combat.step(0.15, [0.0, 0.0, 0.0], true);
        }
        assert!(!combat.combatants()[0].alive);
        assert_eq!(combat.combatants()[0].hp, 0.0);
        assert!(!combat.combatants()[0].is_burning());
        assert!(
            combat
                .recent_damage_events()
                .iter()
                .any(|e| e.is_dot && e.killed && e.element == DamageElement::Fire)
        );
        let kills = combat.drain_kill_events();
        assert_eq!(kills.len(), 1);
        assert_eq!(kills[0].path, RANGE_TARGET_DUMMY_ID);
        assert!(kills[0].was_fire);
        assert!(kills[0].spawn_loot_drop);

        // Verify Electrocute and Corrode DoTs also tick periodically on alive targets.
        let mut multi = SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
            .with_armor(EnemyArmorKind::Armored);
        multi.id = "Synth.MultiDot".to_string();
        multi.hp = 500.0;
        multi.max_hp = 500.0;
        assert!(combat.spawn_combatant(multi));
        let _ = combat.apply_elemental_damage(
            "Synth.MultiDot",
            10.0,
            DamageElement::Shock,
            false,
            24.0,
            1.0,
            None,
        );
        let _ = combat.apply_elemental_damage(
            "Synth.MultiDot",
            10.0,
            DamageElement::Corrosive,
            false,
            24.0,
            1.0,
            None,
        );
        combat.step(0.20, [0.0, 0.0, 0.0], true);
        combat.step(0.20, [0.0, 0.0, 0.0], true);
        assert!(
            combat
                .recent_damage_events()
                .iter()
                .any(|e| e.target_id == "Synth.MultiDot" && e.is_dot && e.element == DamageElement::Shock)
        );
        assert!(
            combat
                .recent_damage_events()
                .iter()
                .any(|e| e.target_id == "Synth.MultiDot" && e.is_dot && e.element == DamageElement::Corrosive)
        );
    }

    #[test]
    fn headshot_detection_crit_multiplier_and_stagger_pauses_attack_cooldown() {
        let loc = [300.0, 0.0, 100.0];
        let mut skirm = SanctuaryRangeCombatant::new_hostile_skirmisher(loc)
            .with_ai_behavior(EnemyAiBehavior::StationaryDummy);
        skirm.attack_interval_sec = 0.40;
        skirm.attack_cooldown_sec = 0.10;
        skirm.attack_damage = 25.0;

        // Capsule centered at Z=100, half_height=82 -> top=182, head_min=141 (top 25%).
        let head_hit = [300.0, 0.0, 165.0];
        let torso_hit = [300.0, 0.0, 110.0];
        let far_hit = [450.0, 0.0, 165.0];
        let nan_hit = [f64::NAN, 0.0, 165.0];
        assert!(is_headshot_hit(&skirm, head_hit));
        assert!(!is_headshot_hit(&skirm, torso_hit));
        assert!(!is_headshot_hit(&skirm, far_hit));
        assert!(!is_headshot_hit(&skirm, nan_hit));

        let mut combat = SanctuaryRangeCombatState::empty();
        assert!(combat.spawn_combatant(skirm));

        // Torso hit (is_critical = false) deals 1x damage and does not stagger.
        let body_ev = combat
            .apply_elemental_damage(
                RANGE_SKIRMISHER_ID,
                20.0,
                DamageElement::Kinetic,
                false,
                0.0,
                0.0,
                Some(torso_hit),
            )
            .expect("body hit");
        assert!(!body_ev.is_critical);
        assert!((body_ev.amount - 20.0).abs() < 1.0e-4);
        assert!(!combat.combatants()[0].is_staggered());

        // Headshot auto-detected via hit_world_pos deals 2x damage (40) and triggers 0.22 s stagger!
        let head_ev = combat
            .apply_elemental_damage(
                RANGE_SKIRMISHER_ID,
                20.0,
                DamageElement::Kinetic,
                false,
                0.0,
                0.0,
                Some(head_hit),
            )
            .expect("headshot hit");
        assert!(head_ev.is_critical);
        assert!((head_ev.amount - 40.0).abs() < 1.0e-4);
        assert!(combat.combatants()[0].is_staggered());
        assert!((combat.combatants()[0].stagger_sec - DEFAULT_HEADSHOT_STAGGER_SEC).abs() < 1.0e-5);

        // Cooldown is 0.10 s, but enemy is staggered for 0.22 s: stepping 0.15 s must NOT fire!
        let player_loc = [0.0, 0.0, 100.0];
        let attacks_during_stagger = combat.step(0.15, player_loc, true);
        assert!(attacks_during_stagger.is_empty());
        assert!((combat.combatants()[0].attack_cooldown_sec - 0.10).abs() < 1.0e-5);

        // Step 0.10 s finishes the remaining 0.07 s stagger (still paused on the step stagger finishes).
        let attacks_end_stagger = combat.step(0.10, player_loc, true);
        assert!(attacks_end_stagger.is_empty());
        assert!(!combat.combatants()[0].is_staggered());

        // Next 0.15 s step: no longer staggered, cooldown (0.10 s) expires and enemy fires!
        let attacks_after = combat.step(0.15, player_loc, true);
        assert_eq!(attacks_after.len(), 1);
        assert_eq!(attacks_after[0].damage, 25.0);
    }

    #[test]
    fn bounded_locomotion_phaselock_pause_health_bars_and_event_decay_cap() {
        fn assert_send_clone_eq<T: Send + Clone + PartialEq>() {}
        assert_send_clone_eq::<CombatDamageEvent>();
        assert_send_clone_eq::<EnemyHealthBarSnapshot>();

        let mut combat = SanctuaryRangeCombatState::empty();

        // 1. Default dummy is StationaryDummy; default skirmisher is SkirmisherStrafe.
        let dummy = SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0]);
        assert_eq!(dummy.ai_behavior, EnemyAiBehavior::StationaryDummy);
        let skirm = SanctuaryRangeCombatant::new_hostile_skirmisher([400.0, 0.0, 100.0])
            .with_tether_radius(60.0)
            .with_move_speed(150.0)
            .with_shield(50.0)
            .with_level(11);
        assert_eq!(skirm.ai_behavior, EnemyAiBehavior::SkirmisherStrafe);

        let mut rusher = SanctuaryRangeCombatant::new_hostile_skirmisher([400.0, 200.0, 100.0])
            .with_ai_behavior(EnemyAiBehavior::RusherChase)
            .with_tether_radius(75.0)
            .with_move_speed(200.0);
        rusher.id = "SanctuarySlice.Rusher".to_string();
        rusher.name = "Range Rusher".to_string();

        assert!(combat.spawn_combatant(skirm));
        assert!(combat.spawn_combatant(rusher));

        let player_loc = [0.0, 0.0, 100.0];
        for _ in 0..20 {
            combat.step(0.10, player_loc, true);
            for c in combat.combatants() {
                let dx = c.location[0] - c.spawn_location[0];
                let dy = c.location[1] - c.spawn_location[1];
                let dist = sqrt_f64(dx * dx + dy * dy);
                assert!(
                    dist <= c.tether_radius_uu + 1.0e-6,
                    "{} escaped tether: dist={} > {}",
                    c.id,
                    dist,
                    c.tether_radius_uu
                );
            }
        }
        // Skirmisher strafed off spawn; Rusher closed toward player up to its tether cap.
        let skirm_after = &combat.combatants()[0];
        assert!((skirm_after.location[1] - skirm_after.spawn_location[1]).abs() > 1.0);
        let rusher_after = &combat.combatants()[1];
        assert!(rusher_after.location[0] < rusher_after.spawn_location[0] - 20.0);

        // 2. Phaselock pauses locomotion & hostile attacks completely.
        assert!(combat.set_phaselocked(RANGE_SKIRMISHER_ID, true));
        let locked_pos = combat.combatants()[0].location;
        let locked_cd = combat.combatants()[0].attack_cooldown_sec;
        for _ in 0..5 {
            let atks = combat.step(0.15, player_loc, true);
            assert!(atks.iter().all(|a| a.source_id != RANGE_SKIRMISHER_ID));
        }
        assert_eq!(combat.combatants()[0].location, locked_pos);
        assert_eq!(combat.combatants()[0].attack_cooldown_sec, locked_cd);

        // 3. Apply Burn + Slag to skirmisher and verify EnemyHealthBarSnapshot contents.
        let _ = combat.apply_elemental_damage(
            RANGE_SKIRMISHER_ID,
            10.0,
            DamageElement::Slag,
            false,
            0.0,
            1.0,
            None,
        );
        let _ = combat.apply_elemental_damage(
            RANGE_SKIRMISHER_ID,
            10.0,
            DamageElement::Fire,
            false,
            15.0,
            1.0,
            None,
        );
        let bars = combat.enemy_health_bars();
        assert_eq!(bars.len(), 2);
        let skirm_bar = bars
            .iter()
            .find(|b| b.actor_id == RANGE_SKIRMISHER_ID)
            .expect("skirmisher bar");
        assert_eq!(skirm_bar.display_name, RANGE_SKIRMISHER_NAME);
        assert_eq!(skirm_bar.level, 11);
        assert!(skirm_bar.has_shield);
        assert!(skirm_bar.shield_frac < 1.0);
        assert!(skirm_bar.slagged);
        assert!(skirm_bar.burning);
        assert!(!skirm_bar.electrocuted);
        assert!(!skirm_bar.corroding);
        assert!(skirm_bar.phaselocked);
        assert!(skirm_bar.world_head_pos[2] > locked_pos[2] as f32 + 80.0);

        // 4. Killing rusher removes it from enemy_health_bars() and stops its locomotion.
        let _ = combat.apply_damage("SanctuarySlice.Rusher", 10_000.0);
        let dead_pos = combat.combatants()[1].location;
        combat.step(0.20, player_loc, true);
        assert_eq!(combat.combatants()[1].location, dead_pos);
        assert_eq!(combat.enemy_health_bars().len(), 1);

        // 5. Event cap (64), rising Z drift, and 1.1 s lifetime decay.
        let mut cap_combat = SanctuaryRangeCombatState::empty();
        let mut sponge = SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0]);
        sponge.hp = 10_000.0;
        sponge.max_hp = 10_000.0;
        assert!(cap_combat.spawn_combatant(sponge));
        for _ in 0..80 {
            let _ = cap_combat.apply_damage(RANGE_TARGET_DUMMY_ID, 5.0);
        }
        assert_eq!(cap_combat.recent_damage_events().len(), MAX_RECENT_DAMAGE_EVENTS);
        let z0 = cap_combat.recent_damage_events()[0].world_pos[2];

        cap_combat.step(0.25, [0.0, 0.0, 0.0], true);
        let z1 = cap_combat.recent_damage_events()[0].world_pos[2];
        assert!(z1 > z0, "floating damage numbers must rise smoothly in Z");
        assert!((cap_combat.recent_damage_events()[0].age_sec - 0.25).abs() < 1.0e-5);

        // Step past 1.1 s lifetime -> all events expire cleanly.
        for _ in 0..4 {
            cap_combat.step(0.25, [0.0, 0.0, 0.0], true);
        }
        assert!(cap_combat.recent_damage_events().is_empty());
    }

    #[test]
    fn spawn_map_encounters_ice_glacial_southern_shelf_fallback_sanctuary_and_guards() {
        let mut range = SanctuaryRangeState::empty();

        // 1. Ice_P (Three Horns Divide): case-insensitive matching, mixed Bullymong + Bandit pack,
        //    650..1350 UU forward along player yaw, ground-relative Z, level scaling, Patrol AI.
        let player_pos = [1000.0_f32, -500.0_f32, 240.0_f32];
        let yaw = std::f32::consts::FRAC_PI_2; // facing +Y
        let ice_count = range.spawn_map_encounters("ice_p", player_pos, yaw, 8);
        assert_eq!(ice_count, 4);
        assert_eq!(range.combatants().len(), 4);

        let names: Vec<&str> = range.combatants().iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"Bullymong Slinger"));
        assert!(names.contains(&"Bullymong Brute"));
        assert!(names.contains(&"Bandit Marauder"));
        assert!(names.contains(&"Badass Marauder"));

        for c in range.combatants() {
            assert!(c.alive && c.hostile);
            assert!((c.location[2] - f64::from(player_pos[2])).abs() < 1.0e-5);
            // Forward projection along +Y must be within 650..=1350 UU.
            let fwd_proj = c.location[1] - f64::from(player_pos[1]);
            assert!(
                (650.0..=1350.0).contains(&fwd_proj),
                "{} forward projection {} out of 650..1350 UU",
                c.name,
                fwd_proj
            );
            let dist_xy = sqrt_f64(
                (c.location[0] - f64::from(player_pos[0]))
                    * (c.location[0] - f64::from(player_pos[0]))
                    + fwd_proj * fwd_proj,
            );
            assert!(
                (650.0..=1350.0).contains(&dist_xy),
                "{} horizontal distance {} out of 650..1350 UU",
                c.name,
                dist_xy
            );
        }

        let slinger = range
            .combatants()
            .iter()
            .find(|c| c.name == "Bullymong Slinger")
            .unwrap();
        let brute = range
            .combatants()
            .iter()
            .find(|c| c.name == "Bullymong Brute")
            .unwrap();
        let marauder = range
            .combatants()
            .iter()
            .find(|c| c.name == "Bandit Marauder")
            .unwrap();
        let badass = range
            .combatants()
            .iter()
            .find(|c| c.name == "Badass Marauder")
            .unwrap();
        assert_eq!(slinger.armor_kind, EnemyArmorKind::Flesh);
        assert_eq!(slinger.ai_behavior, EnemyAiBehavior::SkirmisherStrafe);
        assert_eq!(brute.armor_kind, EnemyArmorKind::Flesh);
        assert_eq!(brute.ai_behavior, EnemyAiBehavior::RusherChase);
        assert!(brute.max_hp > slinger.max_hp * 1.5);
        assert_eq!(marauder.armor_kind, EnemyArmorKind::Shielded);
        assert_eq!(marauder.ai_behavior, EnemyAiBehavior::Patrol);
        assert!(marauder.max_shield > 0.0);
        assert_eq!(badass.armor_kind, EnemyArmorKind::Armored);
        assert_eq!(badass.ai_behavior, EnemyAiBehavior::Patrol);
        assert!(badass.max_shield > 0.0);
        assert_eq!(badass.level, 9);

        // Verify Patrol AI moves smoothly within tether and health_bar_snapshots / floating_damage_events work.
        let badass_id = badass.id.clone();
        let badass_spawn = badass.spawn_location;
        for _ in 0..8 {
            range.step(
                0.15,
                [
                    f64::from(player_pos[0]),
                    f64::from(player_pos[1]),
                    f64::from(player_pos[2]),
                ],
                true,
            );
        }
        let badass_moved = range
            .combatants()
            .iter()
            .find(|c| c.id == badass_id)
            .unwrap();
        let moved_dist = sqrt_f64(
            (badass_moved.location[0] - badass_spawn[0])
                * (badass_moved.location[0] - badass_spawn[0])
                + (badass_moved.location[1] - badass_spawn[1])
                    * (badass_moved.location[1] - badass_spawn[1]),
        );
        assert!(moved_dist > 1.0 && moved_dist <= badass_moved.tether_radius_uu + 1.0e-5);
        assert_eq!(range.health_bar_snapshots().len(), 4);
        let shock_ev = range
            .apply_elemental_damage(&badass_id, 20.0, DamageElement::Shock, false, 0.0, 0.0, None)
            .expect("shock hit on badass shield");
        assert!((shock_ev.amount - 40.0).abs() < 1.0e-3);
        assert!(!range.floating_damage_events().is_empty());

        // Level scaling: Lv 12 Ice_P has strictly higher HP than Lv 1 Ice_P.
        let mut lv1_range = SanctuaryRangeState::empty();
        assert_eq!(lv1_range.spawn_map_encounters("ICE_P.upk", [0.0, 0.0, 0.0], 0.0, 1), 4);
        let mut lv12_range = SanctuaryRangeState::empty();
        assert_eq!(lv12_range.spawn_map_encounters("Ice_P", [0.0, 0.0, 0.0], 0.0, 12), 4);
        assert!(lv12_range.combatants()[0].max_hp > lv1_range.combatants()[0].max_hp * 3.0);

        // 2. Glacial_P (Windshear Waste): starter Bullymong Monglet / Adult Bullymong, Lv 1-2, Flesh.
        let glacial_count = range.spawn_map_encounters("Glacial_P", [0.0, 0.0, 50.0], 0.0, 10);
        assert_eq!(glacial_count, 3);
        assert!(range.combatants().iter().all(|c| {
            c.armor_kind == EnemyArmorKind::Flesh
                && (1..=2).contains(&c.level)
                && matches!(
                    c.ai_behavior,
                    EnemyAiBehavior::RusherChase | EnemyAiBehavior::SkirmisherStrafe
                )
        }));
        assert!(range.combatants().iter().any(|c| c.name == "Bullymong Monglet"));
        assert!(range.combatants().iter().any(|c| c.name == "Adult Bullymong"));

        // 3. SouthernShelf_P (Southern Shelf): Lv 3-5 Shielded Marauder + Rusher Psycho + Armored Bruiser.
        let shelf_count = range.spawn_map_encounters("southernshelf_p", [0.0, 0.0, 0.0], 0.0, 4);
        assert_eq!(shelf_count, 3);
        assert!(range.combatants().iter().all(|c| (3..=5).contains(&c.level)));
        let shelf_marauder = range
            .combatants()
            .iter()
            .find(|c| c.name == "Bandit Marauder")
            .expect("shielded marauder");
        assert!(shelf_marauder.max_shield > 0.0);
        let shelf_psycho = range
            .combatants()
            .iter()
            .find(|c| c.name == "Bandit Psycho")
            .expect("rusher psycho");
        assert_eq!(shelf_psycho.ai_behavior, EnemyAiBehavior::RusherChase);
        let shelf_bruiser = range
            .combatants()
            .iter()
            .find(|c| c.name == "Bandit Bruiser")
            .expect("armored bruiser");
        assert_eq!(shelf_bruiser.armor_kind, EnemyArmorKind::Armored);

        // 4. Unknown non-Sanctuary map fallback -> 3-enemy Pandora Skirmisher pack.
        let fallback_count = range.spawn_map_encounters("Frost_P", [10.0, 20.0, 30.0], 0.0, 6);
        assert_eq!(fallback_count, 3);
        let fb_names: Vec<&str> = range.combatants().iter().map(|c| c.name.as_str()).collect();
        assert_eq!(fb_names, vec!["Marauder", "Psycho", "Armored Nomad"]);
        assert!(range.combatants().iter().all(|c| c.level == 6));

        // 5. Sanctuary_P: delegates to target dummy when coming from outdoor map, then preserves intact.
        let sanc_spawn = range.spawn_map_encounters("Sanctuary_P", [100.0, 0.0, 0.0], 0.0, 8);
        assert_eq!(sanc_spawn, 1);
        assert_eq!(range.combatants().len(), 1);
        assert_eq!(range.combatants()[0].id, RANGE_TARGET_DUMMY_ID);
        let orig_dummy_loc = range.combatants()[0].location;
        assert!(range.spawn_hostile_skirmisher([500.0, 100.0, 0.0]));
        let sanc_preserved = range.spawn_map_encounters("SANCTUARY_P", [999.0, 999.0, 0.0], 1.0, 8);
        assert_eq!(sanc_preserved, 2);
        assert_eq!(range.combatants()[0].location, orig_dummy_loc);

        // 6. NaN / Inf position and yaw guards refuse spawn without corrupting existing combatants.
        let before = range.combatants().to_vec();
        assert_eq!(
            range.spawn_map_encounters("Ice_P", [f32::NAN, 0.0, 0.0], 0.0, 5),
            0
        );
        assert_eq!(
            range.spawn_map_encounters("Ice_P", [0.0, f32::INFINITY, 0.0], 0.0, 5),
            0
        );
        assert_eq!(
            range.spawn_map_encounters("Ice_P", [0.0, 0.0, f32::NEG_INFINITY], 0.0, 5),
            0
        );
        assert_eq!(
            range.spawn_map_encounters("Ice_P", [0.0, 0.0, 0.0], f32::NAN, 5),
            0
        );
        assert_eq!(
            range.spawn_map_encounters("Ice_P", [0.0, 0.0, 0.0], f32::INFINITY, 5),
            0
        );
        assert_eq!(range.combatants(), before.as_slice());
    }

    #[test]
    fn action_skill_sabre_turret_autonomous_firing_and_early_reclaim_refund() {
        let mut range = SanctuaryRangeState::empty();
        // Spawn one target inside 1600 UU range and one far outside range.
        let mut near = SanctuaryRangeCombatant::new_target_dummy([600.0, 0.0, 100.0]);
        near.id = "Synth.NearBandit".to_string();
        near.hp = 60.0;
        near.max_hp = 60.0;
        let mut far = SanctuaryRangeCombatant::new_target_dummy([3000.0, 0.0, 100.0]);
        far.id = "Synth.FarBandit".to_string();
        far.hp = 100.0;
        far.max_hp = 100.0;
        assert!(range.spawn_combatant(near));
        assert!(range.spawn_combatant(far));

        let mut rt = ActionSkillRuntime::new(ActiveActionSkillKind::SabreTurret);
        let player_pos = [100.0_f32, 0.0_f32, 100.0_f32];
        let ev = rt
            .activate(ActiveActionSkillKind::SabreTurret, player_pos, 0.0, 1.0, 0.0)
            .expect("activate Sabre Turret");
        assert_eq!(ev.duration_s, SABRE_TURRET_DURATION_SEC);
        assert_eq!(ev.cooldown_s, SABRE_TURRET_COOLDOWN_SEC);
        let turret_pos = ev.deployable_pos.expect("turret deployable_pos");
        assert!((turret_pos[0] - (player_pos[0] + SABRE_TURRET_DEPLOY_DISTANCE_UU)).abs() < 1.0e-3);
        assert!((turret_pos[1] - player_pos[1]).abs() < 1.0e-3);
        assert!((turret_pos[2] - player_pos[2]).abs() < 1.0e-3);

        // Cannot re-activate while already active.
        assert!(
            rt.activate(ActiveActionSkillKind::SabreTurret, player_pos, 0.0, 1.0, 0.0)
                .is_err()
        );

        // Step 0.35 s -> 1 burst (24 dmg) on near target + 1 tracer `[turret_pos, target_pos]`.
        let rep1 = rt.step(0.35, player_pos, &mut range);
        assert_eq!(rep1.shots_fired, 1);
        assert!((rep1.damage_dealt - 24.0).abs() < 1.0e-3);
        assert_eq!(rep1.kills, 0);
        assert_eq!(rep1.tracers.len(), 1);
        assert_eq!(rep1.tracers[0][0], turret_pos);
        assert_eq!(rep1.tracers[0][1], [600.0, 0.0, 100.0]);

        // Step 0.70 s -> 2 more bursts (48 dmg total) killing the 60 HP near target; far target untouched.
        let rep2 = rt.step(0.70, player_pos, &mut range);
        assert_eq!(rep2.shots_fired, 2);
        assert_eq!(rep2.kills, 1);
        assert_eq!(rt.shots_fired, 3);
        assert_eq!(rt.kills_during_skill, 1);
        assert!(!range.combatants()[0].alive);
        assert_eq!(range.combatants()[1].hp, 100.0);

        // Step to exactly 10.0 s remaining (halfway through 20.0 s duration), then reclaim early!
        let to_halfway = rt.active_remaining_s - 10.0;
        let _ = rt.step(to_halfway, player_pos, &mut range);
        assert!((rt.active_remaining_s - 10.0).abs() < 1.0e-4);

        let refunded = rt.reclaim_deployable().expect("reclaim must refund cooldown");
        // Expected refund: (10 / 20) * 0.70 * 42.0 = 14.7 s -> cooldown_remaining = 27.3 s.
        let expected_refund = 0.5 * SABRE_TURRET_RECLAIM_REFUND_MAX * SABRE_TURRET_COOLDOWN_SEC;
        assert!((refunded - expected_refund).abs() < 1.0e-3);
        assert!(!rt.is_active());
        assert!(rt.is_on_cooldown());
        assert!(rt.deployable_pos.is_none());
        assert!(
            (rt.cooldown_remaining_s - (SABRE_TURRET_COOLDOWN_SEC - expected_refund)).abs()
                < 1.0e-3
        );
        // Second reclaim while inactive returns None.
        assert!(rt.reclaim_deployable().is_none());
    }

    #[test]
    fn action_skill_gunzerking_deception_deathtrap_buzz_axe_and_phaselock() {
        let mut range = SanctuaryRangeState::empty();
        let player_pos = [0.0_f32, 0.0_f32, 100.0_f32];

        // 1. Gunzerking (Salvador): +50% instant heal, +45% fire rate, +25% gun damage, ammo/health regen.
        let mut salv = ActionSkillRuntime::new(ActiveActionSkillKind::Gunzerking);
        let gz_ev = salv
            .activate(ActiveActionSkillKind::Gunzerking, player_pos, 0.0, 1.0, 0.0)
            .expect("activate Gunzerking");
        assert_eq!(gz_ev.duration_s, 20.0);
        assert_eq!(gz_ev.cooldown_s, 42.0);
        assert!((gz_ev.instant_heal_fraction - 0.50).abs() < 1.0e-5);
        assert!(salv.is_dual_wielding());
        assert!((salv.fire_rate_multiplier() - 1.45).abs() < 1.0e-5);
        assert!((salv.gun_damage_multiplier() - 1.25).abs() < 1.0e-5);
        let gz_rep = salv.step(2.0, player_pos, &mut range);
        assert!((gz_rep.ammo_regen_delta - 3.0).abs() < 1.0e-4);
        assert!((gz_rep.health_regen_fraction - 0.07).abs() < 1.0e-4);
        // Expire remaining 18 s -> buffs return to 1.0 and cooldown starts.
        let _ = salv.step(10.0, player_pos, &mut range);
        let end_rep = salv.step(8.0, player_pos, &mut range);
        assert!(end_rep.skill_ended);
        assert!(!salv.is_dual_wielding());
        assert_eq!(salv.fire_rate_multiplier(), 1.0);
        assert_eq!(salv.gun_damage_multiplier(), 1.0);
        assert!((salv.cooldown_fraction() - 1.0).abs() < 1.0e-5);

        // 2. Decepti0n (Zer0): decoy at player_pos, stealth cloak, 1->3x gun / 1->6.5x melee ramp, break on attack.
        let mut zero = ActionSkillRuntime::new(ActiveActionSkillKind::Decepti0n);
        let z_ev = zero
            .activate(ActiveActionSkillKind::Decepti0n, [25.0, 50.0, 100.0], 0.5, 1.0, 0.0)
            .expect("activate Decepti0n");
        assert_eq!(z_ev.duration_s, 5.0);
        assert_eq!(z_ev.cooldown_s, 15.0);
        assert!(z_ev.stealth_entered);
        assert_eq!(z_ev.deployable_pos, Some([25.0, 50.0, 100.0]));
        assert!(zero.stealth_active());
        assert_eq!(zero.deception_damage_multipliers(), (1.0, 1.0));

        // Step 2.5 s (halfway): gun = 2.0x, melee = 3.75x.
        let _ = zero.step(2.5, [100.0, 50.0, 100.0], &mut range);
        let (gun_half, melee_half) = zero.deception_damage_multipliers();
        assert!((gun_half - 2.0).abs() < 1.0e-4);
        assert!((melee_half - 3.75).abs() < 1.0e-4);

        // Step 2.0 s more (90% elapsed): gun = 2.8x, melee = 5.95x; break stealth immediately on attack!
        let _ = zero.step(2.0, [150.0, 50.0, 100.0], &mut range);
        let (gun_brk, melee_brk) = zero.break_deception_on_attack();
        assert!((gun_brk - 2.8).abs() < 1.0e-3);
        assert!((melee_brk - 5.95).abs() < 1.0e-3);
        assert!(!zero.stealth_active());
        assert!(zero.deployable_pos.is_none());
        assert!(zero.is_on_cooldown());
        assert!((zero.cooldown_remaining_s - 15.0).abs() < 1.0e-4);
        // Breaking again while inactive returns neutral (1.0, 1.0).
        assert_eq!(zero.break_deception_on_attack(), (1.0, 1.0));

        // 3. Deathtrap (Gaige): deploys 180 UU ahead, chases/orbits target, strikes with Shock every 0.9 s.
        let mut dt_range = SanctuaryRangeState::empty();
        let mut shielded_foe = SanctuaryRangeCombatant::new_target_dummy([700.0, 0.0, 100.0])
            .with_shield(200.0)
            .with_armor(EnemyArmorKind::Shielded);
        shielded_foe.id = "Synth.ShieldedFoe".to_string();
        assert!(dt_range.spawn_combatant(shielded_foe));

        let mut gaige = ActionSkillRuntime::new(ActiveActionSkillKind::Deathtrap);
        let g_ev = gaige
            .activate(ActiveActionSkillKind::Deathtrap, player_pos, 0.0, 1.0, 0.0)
            .expect("activate Deathtrap");
        assert_eq!(g_ev.duration_s, 40.0);
        assert_eq!(g_ev.cooldown_s, 60.0);
        let start_dt_pos = g_ev.deployable_pos.expect("deathtrap pos");
        assert!((start_dt_pos[0] - 180.0).abs() < 1.0e-3);

        let g_rep = gaige.step(0.95, player_pos, &mut dt_range);
        assert_eq!(g_rep.shots_fired, 1);
        // Shock 2.0x vs Shield: 55 * 2.0 = 110 shield damage!
        assert!((g_rep.damage_dealt - 110.0).abs() < 1.0e-2);
        assert_eq!(g_rep.tracers.len(), 1);
        let moved_dt_pos = gaige.deployable_pos.expect("deathtrap still active");
        assert!(moved_dt_pos[0] > start_dt_pos[0] + 100.0);
        assert!(dt_range.combatants()[0].is_electrocuted());
        assert!(
            dt_range
                .floating_damage_events()
                .iter()
                .any(|e| e.element == DamageElement::Shock)
        );

        // 4. Buzz Axe Rampage (Krieg): +250% melee (3.5x), +33% move speed (1.33x), kill full-heal, damage cooldown reduction.
        let mut krieg = ActionSkillRuntime::new(ActiveActionSkillKind::BuzzAxeRampage);
        let k_ev = krieg
            .activate(ActiveActionSkillKind::BuzzAxeRampage, player_pos, 0.0, 1.0, 0.0)
            .expect("activate Buzz Axe Rampage");
        assert_eq!(k_ev.duration_s, 15.0);
        assert_eq!(k_ev.cooldown_s, 120.0);
        assert!((krieg.melee_damage_multiplier() - 3.5).abs() < 1.0e-5);
        assert!((krieg.move_speed_multiplier() - 1.33).abs() < 1.0e-5);
        assert!(krieg.on_kill_during_skill());
        assert_eq!(krieg.kills_during_skill, 1);

        // Expire 15 s active duration -> enters 120 s cooldown; kills no longer heal.
        let _ = krieg.step(10.0, player_pos, &mut range);
        let k_end = krieg.step(5.0, player_pos, &mut range);
        assert!(k_end.skill_ended);
        assert!(!krieg.on_kill_during_skill());
        assert_eq!(krieg.melee_damage_multiplier(), 1.0);
        assert_eq!(krieg.move_speed_multiplier(), 1.0);

        // Taking damage reduces cooldown; NaN / negative damage ignored.
        let cd_before = krieg.cooldown_remaining_s;
        assert_eq!(krieg.on_player_damaged(f32::NAN), 0.0);
        assert_eq!(krieg.on_player_damaged(-50.0), 0.0);
        let reduced = krieg.on_player_damaged(100.0);
        assert!((reduced - 15.0).abs() < 1.0e-4);
        assert!((krieg.cooldown_remaining_s - (cd_before - 15.0)).abs() < 1.0e-4);

        // 5. Phaselock (Maya): unified HUD active_fraction / cooldown_fraction reporting with bonuses.
        let mut maya = ActionSkillRuntime::new(ActiveActionSkillKind::Phaselock);
        assert!(maya.is_ready());
        assert_eq!(maya.active_fraction(), None);
        assert_eq!(maya.cooldown_fraction(), 0.0);

        let m_ev = maya
            .activate(ActiveActionSkillKind::Phaselock, player_pos, 0.0, 0.8, 1.0)
            .expect("activate Phaselock");
        assert!((m_ev.duration_s - 6.0).abs() < 1.0e-4);
        assert!((m_ev.cooldown_s - 10.4).abs() < 1.0e-4);
        assert_eq!(maya.active_fraction(), Some(1.0));
        assert_eq!(maya.cooldown_fraction(), 0.0);
        // Maya kill during skill increments kills_during_skill but does not trigger Krieg full-heal.
        assert!(!maya.on_kill_during_skill());
        assert_eq!(maya.kills_during_skill, 1);

        let _ = maya.step(3.0, player_pos, &mut range);
        assert!((maya.active_fraction().unwrap() - 0.5).abs() < 1.0e-4);

        let m_end = maya.step(3.0, player_pos, &mut range);
        assert!(m_end.skill_ended);
        assert_eq!(maya.active_fraction(), None);
        assert!((maya.cooldown_fraction() - 1.0).abs() < 1.0e-4);

        let _ = maya.step(5.2, player_pos, &mut range);
        assert!((maya.cooldown_fraction() - 0.5).abs() < 1.0e-4);

        let m_ready = maya.step(5.2, player_pos, &mut range);
        assert!(m_ready.cooldown_ready);
        assert!(maya.is_ready());
        assert_eq!(maya.cooldown_fraction(), 0.0);

        // 6. Non-finite guards on activate & step.
        assert!(
            maya.activate(
                ActiveActionSkillKind::Phaselock,
                [f32::NAN, 0.0, 0.0],
                0.0,
                1.0,
                0.0
            )
            .is_err()
        );
        assert!(
            maya.activate(
                ActiveActionSkillKind::Phaselock,
                player_pos,
                f32::INFINITY,
                1.0,
                0.0
            )
            .is_err()
        );
        let noop = maya.step(f32::NAN, player_pos, &mut range);
        assert_eq!(noop, ActionSkillStepReport::default());
    }

    #[test]
    fn dynamic_enemy_ai_aggro_chase_melee_windup_and_strike_window() {
        let mut combat = SanctuaryRangeCombatState::empty();
        // Spawn melee-only enemy at x = 600, aggro radius = 800, melee range = 300, speed = 400 uu/s.
        let enemy = SanctuaryRangeCombatant::new_bullymong_enemy(
            "Synth.MeleePsycho",
            "Melee Psycho",
            [600.0, 0.0, 0.0],
        )
        .with_bullymong_abilities(false, false)
        .with_aggro_radius(800.0)
        .with_melee_params(300.0, 0.40, 0.30);
        assert!(combat.spawn_combatant(enemy));
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Idle);

        // 1. Player outside aggro radius (dist = 1500 > 800) -> stays Idle with zero chase velocity.
        let far_player = [-900.0, 0.0, 0.0];
        assert!(combat.step(0.20, far_player, true).is_empty());
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Idle);
        assert_eq!(combat.combatants()[0].chase_velocity, [0.0; 3]);
        assert_eq!(
            enemy_anim_clip(combat.combatants()[0].behavior_phase),
            EnemyAnimClipKind::Idle
        );

        // 2. Player enters aggro radius at x = 0 (dist = 600 <= 800) -> Chasing toward player (-X).
        let player = [0.0, 0.0, 0.0];
        assert!(combat.step(0.20, player, true).is_empty());
        let c = &combat.combatants()[0];
        assert_eq!(c.behavior_phase, EnemyBehaviorPhase::Chasing);
        assert!(c.chase_velocity[0] < -300.0, "expected -X chase velocity, got {:?}", c.chase_velocity);
        assert!(c.location[0] < 600.0);
        assert_eq!(c.enemy_anim_clip(), EnemyAnimClipKind::Run);

        // 3. Continue chasing until inside melee_range_uu (300 uu) -> enters MeleeWindup.
        let mut saw_windup = false;
        let mut saw_strike = false;
        let mut melee_hits = Vec::new();
        for _ in 0..20 {
            let atks = combat.step(0.15, player, true);
            melee_hits.extend(atks);
            match combat.combatants()[0].behavior_phase {
                EnemyBehaviorPhase::MeleeWindup => {
                    saw_windup = true;
                    assert_eq!(
                        enemy_anim_clip(EnemyBehaviorPhase::MeleeWindup),
                        EnemyAnimClipKind::MeleeWindup
                    );
                }
                EnemyBehaviorPhase::MeleeStrike => {
                    saw_strike = true;
                    assert_eq!(
                        enemy_anim_clip(EnemyBehaviorPhase::MeleeStrike),
                        EnemyAnimClipKind::MeleeStrike
                    );
                }
                _ => {}
            }
            if !melee_hits.is_empty() {
                break;
            }
        }
        assert!(saw_windup, "enemy must pass through MeleeWindup before striking");
        assert!(saw_strike, "enemy must enter MeleeStrike window");
        assert_eq!(melee_hits.len(), 1, "strike window must deliver exactly one hit");
        assert_eq!(melee_hits[0].source_id, "Synth.MeleePsycho");
        assert!(melee_hits[0].damage > 0.0);
    }

    #[test]
    fn bullymong_leap_and_rock_throw_cooldown_timers() {
        // 1. Bullymong Leap at 1400 uu (inside 1024..=2048 leap band).
        let mut leap_combat = SanctuaryRangeCombatState::empty();
        let leaper = SanctuaryRangeCombatant::new_bullymong_enemy(
            "Synth.BullymongLeaper",
            "Adult Bullymong",
            [1400.0, 0.0, 0.0],
        )
        .with_bullymong_abilities(true, false)
        .with_aggro_radius(2500.0);
        assert!(leap_combat.spawn_combatant(leaper));

        let player = [0.0, 0.0, 0.0];
        let _ = leap_combat.step(0.10, player, true);
        assert_eq!(leap_combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Leaping);
        assert_eq!(leap_combat.combatants()[0].enemy_anim_clip(), EnemyAnimClipKind::Leap);

        // Step through leap duration (1.65 s) -> closes distance, completes leap, sets cooldown > 0.
        for _ in 0..10 {
            let _ = leap_combat.step(0.20, player, true);
            if leap_combat.combatants()[0].behavior_phase != EnemyBehaviorPhase::Leaping {
                break;
            }
        }
        let after_leap = &leap_combat.combatants()[0];
        assert!(after_leap.location[0] < 1000.0, "leaper must advance toward player");
        assert!(
            after_leap.leap_cooldown_sec > 4.0,
            "leap cooldown must be armed after landing, got {}",
            after_leap.leap_cooldown_sec
        );

        // 2. Bullymong Rock Throw at 1200 uu (leap disabled, throw enabled -> ThrowingRock + release hit + cooldown).
        let mut throw_combat = SanctuaryRangeCombatState::empty();
        let slinger = SanctuaryRangeCombatant::new_bullymong_enemy(
            "Synth.BullymongSlinger",
            "Bullymong Slinger",
            [1200.0, 0.0, 0.0],
        )
        .with_bullymong_abilities(false, true)
        .with_aggro_radius(2500.0);
        assert!(throw_combat.spawn_combatant(slinger));

        assert!(throw_combat.step(0.10, player, true).is_empty());
        assert_eq!(
            throw_combat.combatants()[0].behavior_phase,
            EnemyBehaviorPhase::ThrowingRock
        );
        assert_eq!(
            throw_combat.combatants()[0].enemy_anim_clip(),
            EnemyAnimClipKind::ThrowRock
        );

        let mut rock_hits = Vec::new();
        for _ in 0..12 {
            rock_hits.extend(throw_combat.step(0.20, player, true));
            if throw_combat.combatants()[0].behavior_phase != EnemyBehaviorPhase::ThrowingRock {
                break;
            }
        }
        assert_eq!(rock_hits.len(), 1, "rock throw must emit one hit at release time");
        assert!(
            throw_combat.combatants()[0].throw_rock_cooldown_sec > 3.0,
            "rock throw cooldown must be set after clip finishes, got {}",
            throw_combat.combatants()[0].throw_rock_cooldown_sec
        );
        // Stepping while on cooldown decays timer without immediately re-entering ThrowingRock.
        let cd_before = throw_combat.combatants()[0].throw_rock_cooldown_sec;
        let _ = throw_combat.step(0.25, player, true);
        assert!(throw_combat.combatants()[0].throw_rock_cooldown_sec < cd_before);
        assert_ne!(
            throw_combat.combatants()[0].behavior_phase,
            EnemyBehaviorPhase::ThrowingRock
        );
    }

    #[test]
    fn phaselock_and_hit_stagger_interrupt_active_attacks() {
        let mut combat = SanctuaryRangeCombatState::empty();
        let enemy = SanctuaryRangeCombatant::new_bullymong_enemy(
            "Synth.InterruptTarget",
            "Adult Bullymong",
            [200.0, 0.0, 0.0],
        )
        .with_bullymong_abilities(false, false)
        .with_melee_params(300.0, 0.45, 0.30);
        assert!(combat.spawn_combatant(enemy));

        let player = [0.0, 0.0, 0.0];
        // Enter MeleeWindup immediately (distance 200 <= 300).
        assert!(combat.step(0.10, player, true).is_empty());
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::MeleeWindup);

        // 1. Hit stagger interrupt cancels windup and suppresses attack delivery.
        assert!(combat.notify_enemy_hit_stagger("Synth.InterruptTarget", 0.35));
        assert!(!combat.notify_enemy_hit_stagger("Synth.InterruptTarget", f32::NAN));
        assert!(!combat.notify_enemy_hit_stagger("Synth.InterruptTarget", -1.0));
        assert!(!combat.notify_enemy_hit_stagger("Synth.Missing", 0.5));
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Staggered);
        assert_eq!(combat.combatants()[0].enemy_anim_clip(), EnemyAnimClipKind::HitStagger);

        assert!(combat.step(0.20, player, true).is_empty());
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Staggered);
        assert!(combat.step(0.20, player, true).is_empty());
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Idle);

        // Re-enter MeleeWindup, then suspend with Phaselock -> interrupts attack and holds PhaselockLifted.
        assert!(combat.step(0.10, player, true).is_empty());
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::MeleeWindup);

        assert!(combat.set_phaselocked("Synth.InterruptTarget", true));
        assert_eq!(
            combat.combatants()[0].behavior_phase,
            EnemyBehaviorPhase::PhaselockLifted
        );
        assert_eq!(
            combat.combatants()[0].enemy_anim_clip(),
            EnemyAnimClipKind::PhaselockLifted
        );
        // Hit stagger is ignored while suspended in Phaselock.
        assert!(!combat.notify_enemy_hit_stagger("Synth.InterruptTarget", 0.5));
        for _ in 0..5 {
            assert!(combat.step(0.20, player, true).is_empty());
            assert_eq!(
                combat.combatants()[0].behavior_phase,
                EnemyBehaviorPhase::PhaselockLifted
            );
        }
        // Releasing Phaselock returns enemy to Idle.
        assert!(combat.set_phaselocked("Synth.InterruptTarget", false));
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Idle);
    }

    #[test]
    fn crit_hit_position_helper_and_nan_guards() {
        let enemy_pos = [100.0_f32, 50.0, 0.0];
        let enemy_height = 160.0_f32;
        // Top 25% of 160 uu is [120.0 ..= 160.0], horizontal radius max(42, 48) = 48.
        assert!(is_crit_hit_position(enemy_pos, enemy_height, [100.0, 50.0, 145.0]));
        assert!(is_crit_hit_position(enemy_pos, enemy_height, [120.0, 60.0, 125.0]));
        // Torso / legs are not crits.
        assert!(!is_crit_hit_position(enemy_pos, enemy_height, [100.0, 50.0, 80.0]));
        assert!(!is_crit_hit_position(enemy_pos, enemy_height, [100.0, 50.0, 15.0]));
        // Above head or outside horizontal radius are not crits.
        assert!(!is_crit_hit_position(enemy_pos, enemy_height, [100.0, 50.0, 180.0]));
        assert!(!is_crit_hit_position(enemy_pos, enemy_height, [200.0, 50.0, 145.0]));
        // NaN / Inf / non-positive height guards.
        assert!(!is_crit_hit_position([f32::NAN, 0.0, 0.0], enemy_height, [0.0, 0.0, 140.0]));
        assert!(!is_crit_hit_position(enemy_pos, f32::NAN, [100.0, 50.0, 145.0]));
        assert!(!is_crit_hit_position(enemy_pos, 0.0, [100.0, 50.0, 0.0]));
        assert!(!is_crit_hit_position(enemy_pos, -100.0, [100.0, 50.0, 145.0]));
        assert!(!is_crit_hit_position(enemy_pos, enemy_height, [100.0, f32::INFINITY, 145.0]));
    }

    #[test]
    fn death_phase_transitions_and_animated_snapshots() {
        let mut combat = SanctuaryRangeCombatState::empty();
        let enemy = SanctuaryRangeCombatant::new_bullymong_enemy(
            "Synth.DyingFoe",
            "Bullymong",
            [400.0, 0.0, 0.0],
        )
        .with_death_duration(0.60);
        assert!(combat.spawn_combatant(enemy));

        // Kill enemy -> enters Dying with death_elapsed_s == 0.0 and Death clip.
        let kill = combat.apply_damage_by_path("Synth.DyingFoe", 10_000.0, false);
        assert!(kill.is_some());
        assert!(!combat.combatants()[0].alive);
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Dying);
        assert_eq!(combat.combatants()[0].death_elapsed_s, 0.0);
        assert_eq!(enemy_anim_clip(EnemyBehaviorPhase::Dying), EnemyAnimClipKind::Death);

        // Animated snapshot stays visible while Dying and carries Death clip + elapsed time.
        let dying_snaps = combat.to_animated_pawn_snapshots();
        assert_eq!(dying_snaps.len(), 1);
        assert_eq!(dying_snaps[0].enemy_clip(), Some(EnemyAnimClipKind::Death));
        assert_eq!(dying_snaps[0].visible, Some(true));

        // Legacy to_pawn_snapshots() preserves exact PawnPoseState::Dead backwards compatibility.
        let legacy_snaps = combat.to_pawn_snapshots();
        assert_eq!(legacy_snaps[0].pose_state, PawnPoseState::Dead);

        // Advance 0.25 s -> still Dying with death_elapsed_s == 0.25.
        assert!(combat.step(0.25, [0.0, 0.0, 0.0], true).is_empty());
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Dying);
        assert!((combat.combatants()[0].death_elapsed_s - 0.25).abs() < 1e-5);

        // Advance past 0.60 s -> settles into Dead and animated snapshot hides corpse.
        assert!(combat.step(0.25, [0.0, 0.0, 0.0], true).is_empty());
        assert!(combat.step(0.25, [0.0, 0.0, 0.0], true).is_empty());
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Dead);
        assert!(combat.combatants()[0].death_elapsed_s >= 0.60);
        let dead_snaps = combat.to_animated_pawn_snapshots();
        assert_eq!(dead_snaps[0].enemy_clip(), Some(EnemyAnimClipKind::Death));
        assert_eq!(dead_snaps[0].visible, Some(false));
    }

    #[test]
    fn play_slice_link_ordering_and_partial_failure_report() {
        assert_eq!(PlaySliceLink::ALL.len(), 14);
        assert_eq!(PlaySliceLink::ALL[0], PlaySliceLink::L1SpawnMaya);
        assert_eq!(PlaySliceLink::ALL[13], PlaySliceLink::L14SaveAndFastTravelReady);
        for (idx, &link) in PlaySliceLink::ALL.iter().enumerate() {
            assert_eq!(link.index(), idx);
            assert_eq!(link.number(), idx + 1);
            assert_eq!(link.code(), format!("L{}", idx + 1));
            assert!(!link.id().is_empty());
            assert!(!link.label().is_empty());
            assert!(link.to_string().contains(link.code()));
            assert!(link.to_string().contains(link.id()));
        }

        let mut obs = PlaySliceGateObserver::new();
        // Non-finite view and fly-camera views must never credit L1 or L2.
        let mut bad_snap = Snapshot::default();
        bad_snap.view = Some(crate::sim::ViewPose {
            eye: [f32::NAN, 0.0, 152.0],
            rotation: Rotator::default(),
            fly: false,
        });
        obs.observe_snapshot(&bad_snap);
        let mut fly_snap = Snapshot::default();
        fly_snap.view = Some(crate::sim::ViewPose {
            eye: [500.0, 0.0, 152.0],
            rotation: Rotator::default(),
            fly: true,
        });
        obs.observe_snapshot(&fly_snap);
        assert_eq!(obs.observed_steps(), 2);
        assert!(!obs.is_passed(PlaySliceLink::L1SpawnMaya));

        // Feed only L1 (spawn) and L3 (ADS) -> 2/14 partial failure report.
        let mut s1 = Snapshot::default();
        s1.view = Some(crate::sim::ViewPose {
            eye: [0.0, 0.0, 152.0],
            rotation: Rotator::default(),
            fly: false,
        });
        obs.observe_snapshot(&s1);

        let mut s2 = Snapshot::default();
        s2.view = s1.view;
        s2.effective_fov_deg = Some(50.0);
        obs.observe_snapshot(&s2);

        let report = obs.finish();
        assert_eq!(report.total_count(), 14);
        assert_eq!(report.passed_count(), 2);
        assert!(!report.all_passed());
        assert_eq!(report.failed_links().len(), 12);
        assert!(report.outcome(PlaySliceLink::L1SpawnMaya).unwrap().passed);
        assert!(report.outcome(PlaySliceLink::L3AimAndAds).unwrap().passed);
        assert!(!report.outcome(PlaySliceLink::L2WalkAndCollide).unwrap().passed);

        let summary = report.format_summary();
        assert!(summary.contains("2/14 FAIL"));
        assert!(summary.contains("UNVERIFIED"));
        assert!(summary.contains("[PASS]  L1 spawn_maya"));
        assert!(summary.contains("[FAIL]  L2 walk_and_collide"));
        assert!(summary.contains("[PASS]  L3 aim_and_ads"));
    }

    #[test]
    fn play_slice_gate_observer_tracks_all_14_synthetic_links_to_full_pass() {
        let mut obs = PlaySliceGateObserver::new();

        // L1: Spawn Maya at [0, 0, 152].
        let mut s1 = Snapshot::default();
        s1.view = Some(crate::sim::ViewPose {
            eye: [0.0, 0.0, 152.0],
            rotation: Rotator::default(),
            fly: false,
        });
        s1.active_weapon_slot = Some(0);
        s1.loadout_revision = 1;
        obs.observe_snapshot(&s1);

        // L2: Walk forward 120 uu + L3: ADS + L4: Fire weapon.
        let mut s2 = Snapshot::default();
        s2.view = Some(crate::sim::ViewPose {
            eye: [120.0, 0.0, 152.0],
            rotation: Rotator::default(),
            fly: false,
        });
        s2.effective_fov_deg = Some(48.0);
        s2.arms_action = Some(ArmsAction::Fire);
        obs.observe_snapshot(&s2);

        // L5: Phaselock + L4: Kill confirmation + L9: Mission Accept.
        let mut s3 = Snapshot::default();
        s3.arms_action = Some(ArmsAction::PhaselockCast);
        s3.extra_audio_cues.push(PlayAudioCue::EnemyDeath);
        s3.extra_audio_cues.push(PlayAudioCue::MissionAccept);
        obs.observe_snapshot(&s3);

        // L6: Open container + pickup + L7: Equip weapon + L8: Vendor + L10: Mission Complete.
        let mut s4 = Snapshot::default();
        s4.world_audio_cues.push(WorldAudioCue::ChestOpen);
        s4.world_audio_cues.push(WorldAudioCue::PickupWeapon);
        s4.world_audio_cues.push(WorldAudioCue::InventoryEquip);
        s4.world_audio_cues.push(WorldAudioCue::VendorOpen);
        s4.world_audio_cues.push(WorldAudioCue::VendorBuy);
        s4.loadout_revision = 2;
        s4.extra_audio_cues.push(PlayAudioCue::MissionComplete);
        obs.observe_snapshot(&s4);

        // L11: Enter FFYL.
        let mut s5 = Snapshot::default();
        s5.down_phase = DownPhase::Downed;
        s5.ffyl_remaining_ratio = Some(0.9);
        obs.observe_snapshot(&s5);

        // L12: Second Wind + later Bleed-Out.
        let mut s6 = Snapshot::default();
        s6.down_phase = DownPhase::Alive;
        s6.second_wind_active = true;
        obs.observe_snapshot(&s6);

        let mut s7 = Snapshot::default();
        s7.down_phase = DownPhase::BleedingOut;
        obs.observe_snapshot(&s7);

        // L13: New-U Respawning -> Alive.
        let mut s8 = Snapshot::default();
        s8.down_phase = DownPhase::Respawning;
        s8.down_post_process.new_u_tunnel_alpha = 0.8;
        obs.observe_snapshot(&s8);

        let mut s9 = Snapshot::default();
        s9.down_phase = DownPhase::Alive;
        obs.observe_snapshot(&s9);

        // L14: Synthetic OWSV v1 save round-trip + Fast Travel ready.
        let mut save = PlayerSaveGame::new(0);
        save.character.character_class = "Siren".to_string();
        save.character.character_name = "SynthMaya".to_string();
        save.world.last_map_name = "Sanctuary".to_string();
        obs.observe_save_and_fast_travel_ready(&save, true);

        let report = obs.finish();
        assert_eq!(report.total_count(), 14);
        assert_eq!(report.passed_count(), 14, "summary:\n{}", report.format_summary());
        assert!(report.all_passed());
        assert!(report.failed_links().is_empty());

        let summary = report.format_summary();
        assert!(summary.contains("14/14 PASS"));
        assert!(summary.contains("L14 save_and_fast_travel_ready"));
    }

    #[test]
    fn campaign_opening_chain_full_progression_markers_waypoints_rejection_and_payouts() {
        let mut runner = CampaignMissionRunner::new();

        // Initial campaign state: my_first_gun & rock_paper_genocide_fire Available; rest Locked.
        assert_eq!(
            runner.mission("my_first_gun").unwrap().status,
            CampaignMissionStatus::Available
        );
        assert_eq!(
            runner.mission("blindsided").unwrap().status,
            CampaignMissionStatus::Locked
        );
        assert_eq!(
            runner.mission("cleaning_up_the_berg").unwrap().status,
            CampaignMissionStatus::Locked
        );
        assert_eq!(
            runner.mission("best_minion_ever").unwrap().status,
            CampaignMissionStatus::Locked
        );
        assert_eq!(
            runner.mission("rock_paper_genocide_fire").unwrap().status,
            CampaignMissionStatus::Available
        );
        assert_eq!(runner.active_mission_id(), Some("my_first_gun"));

        // Locked / unaccepted missions reject accept, kills, and turn-ins.
        assert!(runner.accept_mission("blindsided").is_none());
        assert!(runner.accept_mission("unknown_mission").is_none());
        assert!(runner.turn_in_mission("my_first_gun").is_none());
        assert!(runner.record_kill("knuckle_dragger", "Glacial_P").is_empty());
        assert!(runner.record_kill("bandit", "SouthernShelf_P").is_empty());

        // Before accept: Claptrap has `!` on Glacial_P; no active objective waypoint diamond yet.
        let glacial_markers0 = runner.npc_markers_for_map("Glacial_P");
        assert_eq!(glacial_markers0.len(), 1);
        assert_eq!(glacial_markers0[0].mission_id, "my_first_gun");
        assert_eq!(glacial_markers0[0].npc_name, "Claptrap");
        assert_eq!(glacial_markers0[0].kind, NpcMarkerKind::AvailableExclamation);
        assert_eq!(glacial_markers0[0].kind.symbol(), "!");
        assert!(runner.active_waypoint_for_map("Glacial_P").is_none());

        // --- Mission 1: my_first_gun ---
        let accept1 = runner
            .accept_mission("my_first_gun")
            .expect("accept my_first_gun");
        assert!(accept1.contains("Mission Accepted:"));
        assert_eq!(
            runner.mission("my_first_gun").unwrap().status,
            CampaignMissionStatus::Active
        );
        // Accepting twice is rejected.
        assert!(runner.accept_mission("my_first_gun").is_none());
        // `!` disappears while Active, and waypoint diamond points to Obj 1 (cabinet).
        assert!(runner.npc_markers_for_map("Glacial_P").is_empty());
        let (wp1, lbl1) = runner
            .active_waypoint_for_map("Glacial_P")
            .expect("cabinet waypoint");
        assert_eq!(wp1, [360.0, 120.0, 120.0]);
        assert!(!lbl1.is_empty());
        assert!(runner.active_waypoint_for_map("SouthernShelf_P").is_none());

        // Out-of-order kill / collect and wrong-map interact must be rejected.
        assert!(runner.record_kill("knuckle_dragger", "Glacial_P").is_empty());
        assert!(runner.record_collect("starter_pistol", 1, "Glacial_P").is_empty());
        assert!(runner.record_interact("claptrap_cabinet", "Sanctuary_P").is_empty());
        assert_eq!(runner.mission("my_first_gun").unwrap().objectives[2].progress, 0);

        // Obj 1: Interact cabinet -> waypoint switches to Obj 2 (starter pistol).
        let t_cab = runner.record_interact("claptrap_cabinet", "Glacial_P");
        assert_eq!(t_cab.len(), 1);
        assert!(t_cab[0].contains("[1/1]"));
        assert!(runner.record_interact("claptrap_cabinet", "Glacial_P").is_empty());
        let (wp2, _) = runner
            .active_waypoint_for_map("Glacial_P")
            .expect("pistol waypoint");
        assert_eq!(wp2, [380.0, 120.0, 120.0]);

        // Obj 2: Collect starter pistol (zero count rejected; valid count advances to Obj 3).
        assert!(runner.record_collect("starter_pistol", 0, "Glacial_P").is_empty());
        let t_pistol = runner.record_collect("starter_pistol", 1, "Glacial_P");
        assert_eq!(t_pistol.len(), 1);
        let (wp3, _) = runner
            .active_waypoint_for_map("Glacial_P")
            .expect("boss waypoint");
        assert_eq!(wp3, [1450.0, -240.0, 140.0]);
        assert!(runner.turn_in_mission("my_first_gun").is_none());

        // Obj 3: Kill Knuckle Dragger -> ReadyToTurnIn, `?` appears on Claptrap, waypoint moves to turn-in.
        let t_boss = runner.record_kill("knuckle_dragger", "Glacial_P");
        assert_eq!(t_boss.len(), 2); // objective complete + ready to turn in dialog toast
        assert_eq!(
            runner.mission("my_first_gun").unwrap().status,
            CampaignMissionStatus::ReadyToTurnIn
        );
        // Duplicate kill after ReadyToTurnIn is rejected.
        assert!(runner.record_kill("knuckle_dragger", "Glacial_P").is_empty());
        let glacial_turnin = runner.npc_markers_for_map("Glacial_P");
        assert_eq!(glacial_turnin.len(), 1);
        assert_eq!(glacial_turnin[0].mission_id, "my_first_gun");
        assert_eq!(glacial_turnin[0].kind, NpcMarkerKind::TurnInQuestion);
        assert_eq!(glacial_turnin[0].kind.symbol(), "?");
        let (wp_turnin, turnin_lbl) = runner
            .active_waypoint_for_map("Glacial_P")
            .expect("turn-in waypoint");
        assert_eq!(wp_turnin, [420.0, 180.0, 120.0]);
        assert!(turnin_lbl.contains("Claptrap"));

        // Turn in Mission 1 -> payout + unlocks blindsided + auto-tracks blindsided + `?` -> `!`.
        let payout1 = runner
            .turn_in_mission("my_first_gun")
            .expect("turn in my_first_gun");
        assert_eq!(payout1.mission_id, "my_first_gun");
        assert_eq!(payout1.xp, 150);
        assert_eq!(payout1.money, 45);
        assert_eq!(payout1.eridium, 0);
        assert_eq!(payout1.reward_weapon_query.as_deref(), Some("Pistol"));
        assert_eq!(payout1.unlocked_missions, vec!["blindsided".to_string()]);
        assert_eq!(
            runner.mission("my_first_gun").unwrap().status,
            CampaignMissionStatus::Completed
        );
        assert_eq!(
            runner.mission("blindsided").unwrap().status,
            CampaignMissionStatus::Available
        );
        assert_eq!(runner.active_mission_id(), Some("blindsided"));
        // Duplicate turn-in rejected.
        assert!(runner.turn_in_mission("my_first_gun").is_none());
        let glacial_next = runner.npc_markers_for_map("Glacial_P");
        assert_eq!(glacial_next.len(), 1);
        assert_eq!(glacial_next[0].mission_id, "blindsided");
        assert_eq!(glacial_next[0].kind, NpcMarkerKind::AvailableExclamation);

        // --- Mission 2: blindsided ---
        assert!(runner.accept_mission("blindsided").is_some());
        assert_eq!(
            runner.active_waypoint_for_map("Glacial_P").unwrap().0,
            [2200.0, 0.0, 140.0]
        );
        assert!(runner.active_waypoint_for_map("SouthernShelf_P").is_none());
        // Out-of-order talk before map arrival rejected; wrong map arrival rejected.
        assert!(
            runner
                .record_talk_to_npc("Sir Hammerlock", "SouthernShelf_P")
                .is_empty()
        );
        assert!(runner.record_map_arrival("Sanctuary_P").is_empty());

        // Arrive at SouthernShelf_P -> waypoint switches across maps to Sir Hammerlock.
        let t_arr = runner.record_map_arrival("SouthernShelf_P");
        assert_eq!(t_arr.len(), 1);
        assert!(runner.active_waypoint_for_map("Glacial_P").is_none());
        assert_eq!(
            runner.active_waypoint_for_map("SouthernShelf_P").unwrap().0,
            [640.0, -320.0, 150.0]
        );

        // Speak with Sir Hammerlock via record_interact -> ReadyToTurnIn.
        let t_talk = runner.record_interact("Sir Hammerlock", "SouthernShelf_P");
        assert_eq!(t_talk.len(), 2);
        assert_eq!(
            runner.mission("blindsided").unwrap().status,
            CampaignMissionStatus::ReadyToTurnIn
        );
        let shelf_q = runner.npc_markers_for_map("SouthernShelf_P");
        assert_eq!(shelf_q.len(), 1);
        assert_eq!(shelf_q[0].npc_name, "Sir Hammerlock");
        assert_eq!(shelf_q[0].kind, NpcMarkerKind::TurnInQuestion);

        let payout2 = runner
            .turn_in_mission("blindsided")
            .expect("turn in blindsided");
        assert_eq!(payout2.xp, 220);
        assert_eq!(payout2.money, 65);
        assert_eq!(payout2.unlocked_missions, vec!["cleaning_up_the_berg".to_string()]);
        assert_eq!(runner.active_mission_id(), Some("cleaning_up_the_berg"));

        // --- Mission 3: cleaning_up_the_berg ---
        assert!(runner.accept_mission("cleaning_up_the_berg").is_some());
        // Out-of-order power switch before kills rejected.
        assert!(
            runner
                .record_interact("town_power_switch", "SouthernShelf_P")
                .is_empty()
        );
        // Wrong-tag and wrong-map kills rejected.
        assert!(runner.record_kill("bullymong", "SouthernShelf_P").is_empty());
        assert!(runner.record_kill("bandit", "Glacial_P").is_empty());

        assert_eq!(runner.record_kill("bandit", "SouthernShelf_P").len(), 1);
        assert_eq!(runner.record_kill("BANDIT", "SouthernShelf_P").len(), 1);
        let (hud_title, hud_lines) = runner.hud_tracker_lines();
        assert_eq!(hud_title, runner.mission("cleaning_up_the_berg").unwrap().title);
        assert!(hud_lines[0].contains("[2/4]"), "got lines: {:?}", hud_lines);
        assert!(hud_lines[1].contains("[0/1]"));

        assert_eq!(runner.record_kill("bandit", "SouthernShelf_P").len(), 1);
        assert_eq!(runner.record_kill("bandit", "SouthernShelf_P").len(), 1);
        // Duplicate/excess 5th bandit kill rejected without overflowing progress!
        assert!(runner.record_kill("bandit", "SouthernShelf_P").is_empty());
        assert_eq!(
            runner.mission("cleaning_up_the_berg").unwrap().objectives[0].progress,
            4
        );
        // Waypoint switches to power switch.
        assert_eq!(
            runner.active_waypoint_for_map("SouthernShelf_P").unwrap().0,
            [1920.0, 510.0, 180.0]
        );

        let t_pwr = runner.record_interact("town_power_switch", "SouthernShelf_P");
        assert_eq!(t_pwr.len(), 2);
        let payout3 = runner
            .turn_in_mission("cleaning_up_the_berg")
            .expect("turn in cleaning_up_the_berg");
        assert_eq!(payout3.xp, 360);
        assert_eq!(payout3.money, 110);
        assert_eq!(payout3.eridium, 1);
        assert_eq!(payout3.reward_weapon_query.as_deref(), Some("Shotgun"));
        assert_eq!(payout3.unlocked_missions, vec!["best_minion_ever".to_string()]);
        assert_eq!(runner.active_mission_id(), Some("best_minion_ever"));

        // --- Mission 4: best_minion_ever ---
        let shelf_m4 = runner.npc_markers_for_map("SouthernShelf_P");
        assert_eq!(shelf_m4.len(), 1);
        assert_eq!(shelf_m4[0].mission_id, "best_minion_ever");
        assert_eq!(shelf_m4[0].kind, NpcMarkerKind::AvailableExclamation);

        assert!(runner.accept_mission("best_minion_ever").is_some());
        // Out-of-order boss kill before cannon breach rejected!
        assert!(
            runner
                .record_kill("captain_flynt", "SouthernShelf_P")
                .is_empty()
        );
        assert_eq!(
            runner.active_waypoint_for_map("SouthernShelf_P").unwrap().0,
            [3100.0, 820.0, 220.0]
        );
        assert_eq!(
            runner
                .record_interact("shipyard_cannon", "SouthernShelf_P")
                .len(),
            1
        );
        assert_eq!(
            runner.active_waypoint_for_map("SouthernShelf_P").unwrap().0,
            [4450.0, 1140.0, 320.0]
        );
        assert_eq!(
            runner.record_kill("captain_flynt", "SouthernShelf_P").len(),
            2
        );
        assert_eq!(
            runner.active_waypoint_for_map("SouthernShelf_P").unwrap().0,
            [4800.0, 1200.0, 320.0]
        );

        let payout4 = runner
            .turn_in_mission("best_minion_ever")
            .expect("turn in best_minion_ever");
        assert_eq!(payout4.xp, 640);
        assert_eq!(payout4.money, 240);
        assert_eq!(payout4.eridium, 2);
        assert_eq!(payout4.reward_weapon_query.as_deref(), Some("SMG"));
        assert!(payout4.unlocked_missions.is_empty());

        assert_eq!(
            runner.export_completed_ids(),
            vec![
                "my_first_gun".to_string(),
                "blindsided".to_string(),
                "cleaning_up_the_berg".to_string(),
                "best_minion_ever".to_string(),
            ]
        );
        // Buffered dialog/subtitle toasts were emitted throughout the chain.
        assert!(!runner.drain_dialog_toasts().is_empty());
        assert!(runner.drain_dialog_toasts().is_empty());
    }

    #[test]
    fn campaign_runner_sanctuary_fire_mission_coexists_with_campaign_chain() {
        let mut runner = CampaignMissionRunner::new();

        // Marcus shows `!` in Sanctuary_P while Claptrap shows `!` in Glacial_P.
        let sanc_markers = runner.npc_markers_for_map("Sanctuary_P");
        assert_eq!(sanc_markers.len(), 1);
        assert_eq!(sanc_markers[0].mission_id, "rock_paper_genocide_fire");
        assert_eq!(sanc_markers[0].npc_name, "Marcus");
        assert_eq!(sanc_markers[0].kind, NpcMarkerKind::AvailableExclamation);

        assert!(runner.accept_mission("rock_paper_genocide_fire").is_some());
        assert_eq!(runner.active_mission_id(), Some("rock_paper_genocide_fire"));
        assert_eq!(
            runner.active_waypoint_for_map("Sanctuary_P").unwrap().0,
            DEFAULT_RANGE_CENTER
        );
        let hud = runner.to_hud_tracker().expect("active fire mission HUD");
        assert!(!hud.turn_in);
        assert_eq!(hud.lines.len(), 2);

        let landmarks = runner.map_landmarks_for_map("Sanctuary_P");
        assert_eq!(landmarks.len(), 1);
        assert_eq!(landmarks[0].kind, "objective");

        // Out-of-order range kill before entering range is rejected.
        assert!(runner.record_kill("range_target", "Sanctuary_P").is_empty());
        assert_eq!(
            runner
                .record_interact("sanctuary_firing_range", "Sanctuary_P")
                .len(),
            1
        );
        assert_eq!(
            runner.record_kill("range_target", "Sanctuary_P").len(),
            2
        );
        let hud_turnin = runner.to_hud_tracker().expect("turn-in HUD");
        assert!(hud_turnin.turn_in);

        let sanc_q = runner.npc_markers_for_map("Sanctuary_P");
        assert_eq!(sanc_q.len(), 1);
        assert_eq!(sanc_q[0].kind, NpcMarkerKind::TurnInQuestion);

        let payout = runner
            .turn_in_mission("rock_paper_genocide_fire")
            .expect("turn in fire mission");
        assert_eq!(payout.xp, 395);
        assert_eq!(payout.reward_weapon_query.as_deref(), Some("Fire Pistol"));
        // Opening campaign chain remains cleanly available and auto-tracked.
        assert_eq!(
            runner.mission("my_first_gun").unwrap().status,
            CampaignMissionStatus::Available
        );
        assert_eq!(runner.active_mission_id(), Some("my_first_gun"));
    }

    #[test]
    fn campaign_runner_save_restore_completed_ids_round_trip() {
        let mut runner = CampaignMissionRunner::new();

        // Complete my_first_gun + blindsided.
        assert!(runner.accept_mission("my_first_gun").is_some());
        assert!(!runner.record_interact("claptrap_cabinet", "Glacial_P").is_empty());
        assert!(!runner.record_collect("starter_pistol", 1, "Glacial_P").is_empty());
        assert!(!runner.record_kill("knuckle_dragger", "Glacial_P").is_empty());
        assert!(runner.turn_in_mission("my_first_gun").is_some());

        assert!(runner.accept_mission("blindsided").is_some());
        assert!(!runner.record_map_arrival("SouthernShelf_P").is_empty());
        assert!(!runner.record_talk_to_npc("Sir Hammerlock", "SouthernShelf_P").is_empty());
        assert!(runner.turn_in_mission("blindsided").is_some());

        let saved = runner.export_completed_ids();
        assert_eq!(saved, vec!["my_first_gun".to_string(), "blindsided".to_string()]);

        // Restore into a fresh runner (also including an unknown/stale ID that must be ignored).
        let mut restored = CampaignMissionRunner::new();
        let mut with_unknown = saved.clone();
        with_unknown.push("nonexistent_dlc_mission".to_string());
        restored.import_completed_ids(&with_unknown);

        assert_eq!(restored.export_completed_ids(), saved);
        assert_eq!(
            restored.mission("my_first_gun").unwrap().status,
            CampaignMissionStatus::Completed
        );
        assert!(restored.mission("my_first_gun").unwrap().all_objectives_complete());
        assert_eq!(
            restored.mission("blindsided").unwrap().status,
            CampaignMissionStatus::Completed
        );
        assert_eq!(
            restored.mission("cleaning_up_the_berg").unwrap().status,
            CampaignMissionStatus::Available
        );
        assert_eq!(
            restored.mission("cleaning_up_the_berg").unwrap().objectives[0].progress,
            0
        );
        assert_eq!(
            restored.mission("best_minion_ever").unwrap().status,
            CampaignMissionStatus::Locked
        );
        assert_eq!(
            restored.mission("rock_paper_genocide_fire").unwrap().status,
            CampaignMissionStatus::Available
        );
        assert_eq!(restored.active_mission_id(), Some("cleaning_up_the_berg"));

        let shelf_markers = restored.npc_markers_for_map("SouthernShelf_P");
        assert_eq!(shelf_markers.len(), 1);
        assert_eq!(shelf_markers[0].mission_id, "cleaning_up_the_berg");
        assert_eq!(shelf_markers[0].kind, NpcMarkerKind::AvailableExclamation);

        // Importing an empty list cleanly resets the chain back to initial unlock state.
        restored.import_completed_ids(&[]);
        assert!(restored.export_completed_ids().is_empty());
        assert_eq!(
            restored.mission("my_first_gun").unwrap().status,
            CampaignMissionStatus::Available
        );
        assert_eq!(
            restored.mission("blindsided").unwrap().status,
            CampaignMissionStatus::Locked
        );
        assert_eq!(restored.active_mission_id(), Some("my_first_gun"));
    }

    #[test]
    fn campaign_runner_hydrates_from_synthetic_cooked_package_and_gracefully_falls_back() {
        use ow_package::testkit::{Export, PackageBuilder};

        let mut b = PackageBuilder::new_empty();
        let pkg_core = b.add_import("Core", "Package", 0, "Core");
        let cls_pkg = b.add_import("Core", "Class", pkg_core, "Package");
        let pkg_game = b.add_import("Core", "Package", 0, "SyntheticGame");
        let cls_mission = b.add_import("Core", "Class", pkg_game, "MissionDefinition");
        let cls_obj = b.add_import("Core", "Class", pkg_game, "MissionObjectiveDefinition");

        let grp = b.add_export(cls_pkg, "GD_Episode01", Vec::new());

        let mut obj_payload = Vec::new();
        obj_payload.extend_from_slice(&0i32.to_le_bytes());
        obj_payload.extend_from_slice(&b.str_tag("ObjectiveName", "SynthOpenLocker"));
        obj_payload.extend_from_slice(&b.str_tag("ProgressMessage", "Unlock synthetic locker"));
        obj_payload.extend_from_slice(&b.int_tag("ObjectiveCount", 1));
        obj_payload.extend_from_slice(&b.none());
        let obj1 = b.add_export_with(Export {
            outer: grp,
            ..Export::new(cls_obj, "Obj_SynthOpenLocker", obj_payload)
        });

        let mut mission_payload = Vec::new();
        mission_payload.extend_from_slice(&0i32.to_le_bytes());
        mission_payload.extend_from_slice(&b.str_tag("MissionName", "Synthetic Opening Trial"));
        mission_payload.extend_from_slice(&b.str_tag("MissionSummary", "Synthetic glacier summary."));
        mission_payload.extend_from_slice(&b.str_tag("TurnInDescription", "Return to synthetic guide."));
        mission_payload.extend_from_slice(&b.int_tag("GameStage", 2));
        mission_payload.extend_from_slice(&b.int_tag("RewardExperience", 185));
        mission_payload.extend_from_slice(&b.int_tag("RewardCredits", 70));
        mission_payload.extend_from_slice(&b.array_tag("ObjectiveDefs", 1, &obj1.to_le_bytes()));
        mission_payload.extend_from_slice(&b.none());
        let _m = b.add_export_with(Export {
            outer: grp,
            ..Export::new(cls_mission, "M_Ep1_Champion", mission_payload)
        });

        let unique_dir = std::env::temp_dir().join(format!(
            "ow_campaign_hydrate_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&unique_dir);
        std::fs::create_dir_all(&unique_dir).expect("create temp cooked dir");
        std::fs::write(unique_dir.join("Startup.upk"), b.build()).expect("write synthetic Startup.upk");

        let mut runner = CampaignMissionRunner::new();
        let rev_before = runner.revision();
        let hydrated = runner.hydrate_from_cooked(&unique_dir);
        assert_eq!(hydrated, 1);
        assert!(runner.revision() > rev_before);

        let m1 = runner.mission("my_first_gun").unwrap();
        assert!(m1.hydrated_from_game_data);
        assert_eq!(m1.title, "Synthetic Opening Trial");
        assert_eq!(m1.summary, "Synthetic glacier summary.");
        assert_eq!(m1.turn_in_summary, "Return to synthetic guide.");
        assert_eq!(m1.level, 2);
        assert_eq!(m1.reward_xp, 185);
        assert_eq!(m1.reward_money, 70);
        assert_eq!(m1.objectives[0].label, "Unlock synthetic locker");
        // Waypoints and objective kinds stay intact after hydration.
        assert_eq!(m1.objectives[0].waypoint_uu, Some([360.0, 120.0, 120.0]));

        // Unmatched missions cleanly keep neutral fallbacks.
        let m2 = runner.mission("blindsided").unwrap();
        assert!(!m2.hydrated_from_game_data);
        assert_eq!(m2.title, "Glacier Passage");

        // Missing cooked folder gracefully returns 0 without panicking.
        let missing_dir = unique_dir.join("does_not_exist");
        let mut fallback_runner = CampaignMissionRunner::new();
        assert_eq!(fallback_runner.hydrate_from_cooked(&missing_dir), 0);
        assert!(!fallback_runner.mission("my_first_gun").unwrap().hydrated_from_game_data);

        let _ = std::fs::remove_dir_all(&unique_dir);
    }

    #[test]
    fn campaign_map_aliases_and_no_duplicate_turnin_objective_landmark() {
        let mut runner = CampaignMissionRunner::new();
        // Map aliases match canonical cooked names across Windows/Linux/host labels.
        assert!(!runner.npc_markers_for_map("GlacialIntro_P").is_empty());
        assert!(!runner.npc_markers_for_map("GlacialIntro.UPK").is_empty());
        assert!(!runner.npc_markers_for_map("Sanctuary").is_empty());
        assert!(campaign_map_matches("SouthernShelf_P", "SouthernShelf"));
        assert!(campaign_map_matches("Ice_P", "ThreeHornsDivide_P"));

        // Accepting and finishing `rock_paper_genocide_fire` while `active_mission_id`
        // points to an `Available` mission (`my_first_gun`) must NOT emit a duplicate
        // "objective" landmark alongside the "turnin" landmark.
        assert!(runner.accept_mission("rock_paper_genocide_fire").is_some());
        runner.record_interact("sanctuary_firing_range", "Sanctuary");
        runner.record_kill("range_target", "Sanctuary");
        assert_eq!(
            runner.mission("rock_paper_genocide_fire").unwrap().status,
            CampaignMissionStatus::ReadyToTurnIn
        );
        let _ = runner.set_active_mission("my_first_gun");
        let landmarks = runner.map_landmarks_for_map("Sanctuary");
        let turnins = landmarks.iter().filter(|l| l.kind == "turnin").count();
        let objectives = landmarks.iter().filter(|l| l.kind == "objective").count();
        assert_eq!(turnins, 1);
        assert_eq!(objectives, 0, "ReadyToTurnIn fallback must not emit duplicate objective landmark");
    }

    #[test]
    fn rock_paper_genocide_all_four_elemental_stages_dots_and_turn_in_idempotency() {
        let giver = [100.0, 200.0, 50.0];
        let range_center = [700.0, 200.0, 50.0];
        let eye_facing_marcus = [-50.0, 200.0, 50.0]; // +X faces Marcus at 150 uu
        let face_plus_x = Rotator::default();

        let mut rpg = RockPaperGenocideState::new(giver, range_center, 220.0);
        let mut range = SanctuaryRangeCombatState::empty();

        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Fire);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::NotStarted);
        assert_eq!(rpg.completed_trial_count(), 0);
        assert!(!rpg.all_trials_complete());
        assert_eq!(rpg.map_landmarks()[0].kind, "eligible");

        // --- Stage 1: Fire (Flesh dummy, 1.5x multiplier, Burn DoT) ---
        let acc1 = rpg
            .try_interact_marcus(eye_facing_marcus, face_plus_x)
            .expect("accept Fire trial");
        assert!(acc1.accepted && !acc1.completed);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::GoToRange);
        assert!(rpg.on_player_position(range_center));
        assert_eq!(
            rpg.active_stage(),
            SanctuaryFireMissionStage::KillTargetWithFire
        );
        assert!(rpg.spawn_active_dummy(&mut range, range_center, Some(DEFAULT_RANGE_DUMMY_RESPAWN_SEC)));

        // Wrong element (Corrosive vs Flesh) does not advance strict Fire trial.
        let wrong_fire = rpg
            .register_dummy_hit(&mut range, 20.0, DamageElement::Corrosive, false, 0.0, 0.0, None)
            .expect("wrong element hit still registers");
        assert!(!wrong_fire.is_effective_match);
        assert!(!wrong_fire.objective_completed);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::KillTargetWithFire);

        // Matching Fire hit with Burn DoT proc triggers 1.5x effectiveness and completes Fire stage.
        let good_fire = rpg
            .register_dummy_hit(&mut range, 20.0, DamageElement::Fire, false, 15.0, 1.0, None)
            .expect("Fire hit registers");
        assert!(good_fire.is_effective_match);
        assert!((good_fire.effectiveness_multiplier - 1.5).abs() < 1.0e-6);
        assert!((good_fire.damage_dealt - 30.0).abs() < 1.0e-3);
        assert!(good_fire.dot_or_slag_applied);
        assert!(good_fire.objective_completed);
        assert_eq!(rpg.dummy_state(), RangeDummyTrialState::ObjectiveComplete);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
        assert_eq!(rpg.map_landmarks()[0].kind, "turnin");
        assert!(rpg.to_hud_tracker().expect("turn-in tracker").turn_in);

        // Turn in Fire at Marcus -> awards Fire XP/cash and advances active_element to Shock.
        let pay_fire = rpg
            .try_turn_in(eye_facing_marcus, face_plus_x)
            .expect("Fire turn-in payout");
        assert_eq!(pay_fire.element, RockPaperGenocideElement::Fire);
        assert_eq!(pay_fire.reward_xp, RockPaperGenocideElement::Fire.default_reward_xp());
        assert_eq!(
            pay_fire.reward_credits,
            RockPaperGenocideElement::Fire.default_reward_credits()
        );
        assert_eq!(pay_fire.next_element, Some(RockPaperGenocideElement::Shock));
        assert!(!pay_fire.all_trials_complete);
        // Immediate duplicate try_turn_in must be rejected (idempotency: Shock is NotStarted).
        assert!(rpg.try_turn_in(eye_facing_marcus, face_plus_x).is_none());
        assert_eq!(rpg.total_xp_awarded(), pay_fire.reward_xp);
        assert_eq!(rpg.total_credits_awarded(), pay_fire.reward_credits);

        // --- Stage 2: Shock (Shielded dummy, 2.0x vs shield, Electrocute DoT) ---
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Shock);
        assert!(rpg.accept_active_trial());
        assert!(rpg.on_player_position(range_center));
        assert!(rpg.spawn_active_dummy(&mut range, range_center, Some(DEFAULT_RANGE_DUMMY_RESPAWN_SEC)));
        let shock_dummy = range
            .combatant_by_id(RANGE_DUMMY_SHOCK_ID)
            .expect("Shock dummy spawned");
        assert_eq!(shock_dummy.armor_kind, EnemyArmorKind::Shielded);
        assert_eq!(shock_dummy.max_shield, DEFAULT_SHOCK_DUMMY_SHIELD);

        // Fire vs Shield is 0.75x and does not complete Shock trial.
        let wrong_shock = rpg
            .register_dummy_hit(&mut range, 20.0, DamageElement::Fire, false, 0.0, 0.0, None)
            .expect("Fire vs shield registers");
        assert!(!wrong_shock.is_effective_match);
        assert!((wrong_shock.effectiveness_multiplier - 0.75).abs() < 1.0e-6);
        assert!(!wrong_shock.objective_completed);

        // Shock vs Shield is 2.0x and completes Shock trial with Electrocute DoT.
        let good_shock = rpg
            .register_dummy_hit(&mut range, 30.0, DamageElement::Shock, false, 18.0, 1.0, None)
            .expect("Shock hit registers");
        assert!(good_shock.is_effective_match);
        assert!((good_shock.effectiveness_multiplier - 2.0).abs() < 1.0e-6);
        assert!((good_shock.damage_dealt - 60.0).abs() < 1.0e-3);
        assert!(good_shock.dot_or_slag_applied);
        assert!(good_shock.objective_completed);
        let pay_shock = rpg
            .try_turn_in(eye_facing_marcus, face_plus_x)
            .expect("Shock turn-in");
        assert_eq!(pay_shock.element, RockPaperGenocideElement::Shock);
        assert_eq!(pay_shock.next_element, Some(RockPaperGenocideElement::Corrosive));

        // --- Stage 3: Corrosive (Armored dummy, 1.5x vs armor, Corrode DoT) ---
        assert!(rpg.accept_active_trial());
        assert!(rpg.on_player_position(range_center));
        assert!(rpg.spawn_active_dummy(&mut range, range_center, Some(DEFAULT_RANGE_DUMMY_RESPAWN_SEC)));
        let corr_dummy = range
            .combatant_by_id(RANGE_DUMMY_CORROSIVE_ID)
            .expect("Corrosive dummy spawned");
        assert_eq!(corr_dummy.armor_kind, EnemyArmorKind::Armored);

        let wrong_corr = rpg
            .register_dummy_hit(&mut range, 20.0, DamageElement::Fire, false, 0.0, 0.0, None)
            .expect("Fire vs armor registers");
        assert!(!wrong_corr.is_effective_match);
        assert!((wrong_corr.effectiveness_multiplier - 0.75).abs() < 1.0e-6);
        assert!(!wrong_corr.objective_completed);

        let good_corr = rpg
            .register_dummy_hit(&mut range, 20.0, DamageElement::Corrosive, false, 14.0, 1.0, None)
            .expect("Corrosive hit registers");
        assert!(good_corr.is_effective_match);
        assert!((good_corr.effectiveness_multiplier - 1.5).abs() < 1.0e-6);
        assert!((good_corr.damage_dealt - 30.0).abs() < 1.0e-3);
        assert!(good_corr.dot_or_slag_applied);
        assert!(good_corr.objective_completed);
        let pay_corr = rpg
            .try_turn_in(eye_facing_marcus, face_plus_x)
            .expect("Corrosive turn-in");
        assert_eq!(pay_corr.element, RockPaperGenocideElement::Corrosive);
        assert_eq!(pay_corr.next_element, Some(RockPaperGenocideElement::Slag));

        // --- Stage 4: Slag (Slag priming -> non-Slag 2.0x amplified follow-up) ---
        assert!(rpg.accept_active_trial());
        assert!(rpg.on_player_position(range_center));
        assert!(rpg.spawn_active_dummy(&mut range, range_center, Some(DEFAULT_RANGE_DUMMY_RESPAWN_SEC)));

        // Non-Slag before slagging does NOT complete Slag trial.
        let unslagged_hit = rpg
            .register_dummy_hit(&mut range, 15.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("unslagged kinetic hit");
        assert!(!unslagged_hit.slag_amp_triggered);
        assert!(!unslagged_hit.objective_completed);

        // Slag hit primes SlagPrimed without completing yet.
        let slag_prime = rpg
            .register_dummy_hit(&mut range, 10.0, DamageElement::Slag, false, 0.0, 1.0, None)
            .expect("Slag prime hit");
        assert!(slag_prime.is_effective_match);
        assert!(slag_prime.dot_or_slag_applied);
        assert!(!slag_prime.objective_completed);
        assert_eq!(slag_prime.dummy_state, RangeDummyTrialState::SlagPrimed);
        assert!(rpg.to_hud_tracker().unwrap().lines.iter().any(|l| l.optional));

        // Non-Slag follow-up hit gets 2.0x Slag amplification and completes Slag trial!
        let slag_followup = rpg
            .register_dummy_hit(&mut range, 25.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("Slag amplified follow-up");
        assert!(slag_followup.slag_amp_triggered);
        assert!((slag_followup.effectiveness_multiplier - SLAG_DAMAGE_MULTIPLIER).abs() < 1.0e-6);
        assert!((slag_followup.damage_dealt - 50.0).abs() < 1.0e-3);
        assert!(slag_followup.objective_completed);

        let pay_slag = rpg
            .try_turn_in(eye_facing_marcus, face_plus_x)
            .expect("Slag turn-in");
        assert_eq!(pay_slag.element, RockPaperGenocideElement::Slag);
        assert_eq!(pay_slag.next_element, None);
        assert!(pay_slag.all_trials_complete);
        assert_eq!(rpg.completed_trial_count(), 4);
        assert!(rpg.all_trials_complete());
        assert!(rpg.map_landmarks().is_empty());

        // Turn-in idempotency after all 4 stages complete: repeated interactions yield None and
        // never double-credit XP or cash.
        let xp_after = rpg.total_xp_awarded();
        let cash_after = rpg.total_credits_awarded();
        assert_eq!(xp_after, 225 + 250 + 275 + 300);
        assert_eq!(cash_after, 75 + 100 + 125 + 150);
        assert!(rpg.try_turn_in(eye_facing_marcus, face_plus_x).is_none());
        assert!(rpg.try_interact_marcus(eye_facing_marcus, face_plus_x).is_none());
        assert_eq!(rpg.total_xp_awarded(), xp_after);
        assert_eq!(rpg.total_credits_awarded(), cash_after);

        // Single-stage SanctuaryFireMissionState turn-in idempotency & elemental hit helper.
        let mut single = SanctuaryFireMissionState::new(Some(synthetic_mission_def()), giver, range_center, 220.0)
            .with_require_fire(true);
        assert!(single.try_interact(eye_facing_marcus, face_plus_x).unwrap().accepted);
        assert!(single.on_player_position(range_center));
        assert!(!single.on_elemental_range_hit(DamageElement::Kinetic, false, true));
        assert!(single.on_elemental_range_hit(DamageElement::Fire, true, false));
        let first_turnin = single.try_interact(eye_facing_marcus, face_plus_x).unwrap();
        assert!(first_turnin.completed);
        assert!(single.turn_in_claimed());
        assert_eq!(single.claimed_rewards(), (395, 120));
        assert!(single.try_interact(eye_facing_marcus, face_plus_x).is_none());
    }

    #[test]
    fn range_target_auto_respawn_invulnerable_mode_and_ray_hit_registration_with_nan_guards() {
        let dummy_loc = [500.0, 0.0, 100.0];
        let mut range = SanctuaryRangeCombatState::empty();
        assert!(range.spawn_elemental_trial_dummy(
            RockPaperGenocideElement::Shock,
            dummy_loc,
            Some(1.0),
        ));

        // 1. Ray hit registration: headshot band (top 25% of capsule [18..182], top is z=182 -> z=170 is headshot).
        let headshot = range
            .register_ray_hit(
                [0.0, 0.0, 170.0],
                [1.0, 0.0, 0.0],
                1000.0,
                40.0,
                DamageElement::Shock,
                20.0,
                1.0,
            )
            .expect("ray must hit Shock dummy head");
        assert_eq!(headshot.target_id, RANGE_DUMMY_SHOCK_ID);
        assert!(headshot.is_headshot);
        assert!(headshot.damage_event.is_critical);
        assert!(headshot.damage_event.shield_broken); // 40 * 2.0 crit * 2.0 shock vs 100 shield breaks shield!
        assert!(range.total_hits_registered() >= 1);

        // 2. Lethal body shot kills dummy; dead dummy refuses further hits and clears active DoTs.
        let kill_shot = range
            .register_ray_hit(
                [0.0, 0.0, 100.0],
                [1.0, 0.0, 0.0],
                1000.0,
                500.0,
                DamageElement::Fire,
                30.0,
                1.0,
            )
            .expect("lethal body ray hit");
        assert!(!kill_shot.is_headshot);
        assert!(kill_shot.damage_event.killed);
        assert!(kill_shot.kill_event.is_some());
        let dead_dummy = range.combatant_by_id(RANGE_DUMMY_SHOCK_ID).unwrap();
        assert!(!dead_dummy.can_take_hits());
        assert!(!dead_dummy.is_burning() && !dead_dummy.is_electrocuted());
        // Dead dummy takes no ray hits while waiting to respawn.
        assert!(
            range
                .register_ray_hit(
                    [0.0, 0.0, 100.0],
                    [1.0, 0.0, 0.0],
                    1000.0,
                    50.0,
                    DamageElement::Kinetic,
                    0.0,
                    0.0,
                )
                .is_none()
        );

        // 3. Stepping past respawn_delay_sec (1.0 s in 0.25 s steps) revives dummy with full HP/shield
        //    and zero residual DoTs.
        for _ in 0..4 {
            range.step(0.25, [0.0, 0.0, 100.0], true);
        }
        let revived = range.combatant_by_id(RANGE_DUMMY_SHOCK_ID).unwrap();
        assert!(revived.can_take_hits());
        assert_eq!(revived.hp, revived.max_hp);
        assert_eq!(revived.shield, revived.max_shield);
        assert_eq!(revived.respawn_count, 1);
        assert_eq!(range.total_respawns(), 1);
        assert!(!revived.is_burning() && !revived.is_electrocuted());

        // 4. Invulnerable range-test mode preserves HP/shield while still emitting damage events.
        let invuln_dummy = SanctuaryRangeCombatant::new_target_dummy([800.0, 0.0, 100.0])
            .with_shield(50.0)
            .with_invulnerable(true);
        assert!(range.spawn_combatant(invuln_dummy));
        let ev = range
            .apply_elemental_damage(
                RANGE_TARGET_DUMMY_ID,
                200.0,
                DamageElement::Fire,
                true,
                0.0,
                0.0,
                None,
            )
            .expect("invulnerable target still emits damage event");
        assert!(!ev.killed);
        assert!(ev.amount > 0.0);
        let after_invuln = range.combatant_by_id(RANGE_TARGET_DUMMY_ID).unwrap();
        assert!(after_invuln.alive);
        assert_eq!(after_invuln.hp, after_invuln.max_hp);
        assert_eq!(after_invuln.shield, after_invuln.max_shield);

        // 5. NaN / Inf / zero-dir / non-positive range guards.
        assert!(
            range
                .register_ray_hit([f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], 500.0, 10.0, DamageElement::Kinetic, 0.0, 0.0)
                .is_none()
        );
        assert!(
            range
                .register_ray_hit([0.0, 0.0, 100.0], [0.0, 0.0, 0.0], 500.0, 10.0, DamageElement::Kinetic, 0.0, 0.0)
                .is_none()
        );
        assert!(
            range
                .register_ray_hit([0.0, 0.0, 100.0], [1.0, 0.0, 0.0], f64::INFINITY, 10.0, DamageElement::Kinetic, 0.0, 0.0)
                .is_none()
        );
        assert!(
            range
                .register_ray_hit([0.0, 0.0, 100.0], [1.0, 0.0, 0.0], 500.0, -5.0, DamageElement::Kinetic, 0.0, 0.0)
                .is_none()
        );
        // Non-finite respawn delay is sanitized to None.
        let bad_respawn = SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
            .with_respawn_delay(f32::NAN)
            .sanitized();
        assert_eq!(bad_respawn.respawn_delay_sec, None);
    }

    #[test]
    fn play_slice_live_telemetry_milestones_elemental_trials_and_fall_revocation() {
        let mut obs = PlaySliceGateObserver::new();
        let t0 = obs.telemetry_snapshot();
        assert_eq!(t0.passed_count, 0);
        assert_eq!(t0.total_count, 14);
        assert_eq!(t0.next_pending_link, Some(PlaySliceLink::L1SpawnMaya));
        assert_eq!(t0.last_completed_link, None);
        assert!(t0.compact_hud_line().contains("SLICE 0/14"));

        // Step 1: spawn Maya (L1)
        let mut snap = Snapshot::default();
        snap.view = Some(crate::sim::ViewPose {
            eye: [0.0, 0.0, 100.0],
            rotation: Rotator::default(),
            fly: false,
        });
        obs.observe_snapshot(&snap);
        let ev1 = obs.drain_milestone_events();
        assert_eq!(ev1.len(), 1);
        assert_eq!(ev1[0].link, PlaySliceLink::L1SpawnMaya);
        assert_eq!(ev1[0].step, 1);

        // Step 2: walk 50 uu (L2)
        snap.view.as_mut().unwrap().eye = [50.0, 0.0, 100.0];
        obs.observe_snapshot(&snap);
        let ev2 = obs.drain_milestone_events();
        assert_eq!(ev2.len(), 1);
        assert_eq!(ev2[0].link, PlaySliceLink::L2WalkAndCollide);
        assert_eq!(ev2[0].step, 2);

        // Feed firing-range & elemental trial progress into live telemetry.
        let mut range = SanctuaryRangeCombatState::empty();
        range.spawn_elemental_trial_dummy(RockPaperGenocideElement::Fire, [300.0, 0.0, 100.0], Some(0.25));
        let mut rpg = RockPaperGenocideState::new([0.0, 0.0, 100.0], [300.0, 0.0, 100.0], 200.0);
        assert!(rpg.accept_active_trial());
        assert!(rpg.on_player_position([300.0, 0.0, 100.0]));
        assert!(rpg.register_dummy_hit(&mut range, 250.0, DamageElement::Fire, false, 20.0, 1.0, None).is_some());
        range.step(0.25, [0.0, 0.0, 100.0], true); // dummy respawns
        assert!(rpg.try_turn_in([-100.0, 0.0, 100.0], Rotator::default()).is_some());

        obs.observe_range_state(&range);
        obs.observe_elemental_trials(&rpg);
        let t_mid = obs.telemetry_snapshot();
        assert_eq!(t_mid.passed_count, 4); // L1, L2, L9, L10
        assert_eq!(t_mid.elemental_trials_completed, 1);
        assert_eq!(t_mid.range_hits_recorded, 1);
        assert_eq!(t_mid.range_respawns_recorded, 1);
        assert!(t_mid.compact_hud_line().contains("SLICE 4/14"));
        assert!(t_mid.compact_hud_line().contains("elem: 1/4"));
        assert!(t_mid.format_milestone_log().contains("L9 mission_accept"));

        // Fall-through must revoke L2 from live telemetry & completed order.
        snap.view.as_mut().unwrap().eye = [50.0, 0.0, (PLAY_SLICE_FALL_FLOOR_Z_UU - 10.0) as f32];
        obs.observe_snapshot(&snap);
        let t_fall = obs.telemetry_snapshot();
        assert!(t_fall.saw_fall_through);
        assert!(!obs.is_passed(PlaySliceLink::L2WalkAndCollide));
        assert!(!t_fall.completed_links_in_order.contains(&PlaySliceLink::L2WalkAndCollide));
        assert_eq!(t_fall.next_pending_link, Some(PlaySliceLink::L2WalkAndCollide));
    }

    #[test]
    fn wd8_chained_four_stage_full_playthrough_rewards_and_borrowed_weapon_cleanup() {
        // Synthetic discovered anchors (zero real Sanctuary coords; AGENTS.md rule 1).
        let marcus = [120.0, 40.0, 10.0];
        let range_booth = [520.0, 40.0, 10.0];
        let target_dummy = [920.0, 40.0, 10.0];
        let eye_facing_marcus = [-30.0, 40.0, 10.0]; // +X faces Marcus at 150 uu
        let face_plus_x = Rotator::default();

        let anchors =
            SanctuaryMissionAnchors::discovered(marcus, target_dummy, range_booth, 180.0)
                .expect("valid synthetic anchors");
        let mut rpg = RockPaperGenocideState::new_chained_four_stage(anchors);
        let mut range = SanctuaryRangeCombatState::empty();

        assert!(rpg.has_discovered_anchors());
        assert_eq!(rpg.progression_mode(), RockPaperGenocideProgressionMode::ChainedFourStage);
        assert!(rpg.require_kill());
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Fire);
        assert_eq!(rpg.stage_number(), 1);
        assert_eq!(rpg.total_stages(), 4);
        assert_eq!(rpg.stage_checklist_tag(), "1/4");
        assert!(rpg.active_borrowed_weapon().is_none());
        assert!(!rpg.completion_persisted());
        assert_eq!(
            rpg.aim_prompt(eye_facing_marcus, face_plus_x).as_deref(),
            Some("Accept Mission")
        );

        // 1. Accept at Marcus -> grants Stage 1 Fire pistol & spawns non-hostile Fire dummy.
        let accept = rpg
            .try_interact_marcus_with_range(eye_facing_marcus, face_plus_x, &mut range)
            .expect("accept at Marcus");
        assert!(accept.accepted && !accept.completed);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::GoToRange);
        let fire_spec = rpg
            .active_borrowed_weapon()
            .expect("Stage 1 borrowed Fire pistol active");
        assert_eq!(fire_spec.item_id, BORROWED_WEAPON_FIRE_ID);
        assert_eq!(fire_spec.element, DamageElement::Fire);
        assert_eq!(fire_spec.balance_path, Some(SANCTUARY_FIRE_MISSION_WEAPON_PATH));
        assert!(!fire_spec.requires_non_slag_swap);
        let fire_slot = fire_spec.to_loadout_slot(8);
        assert!(fire_slot.mission_weapon);
        assert_eq!(fire_slot.card_element.as_deref(), Some("fire"));
        assert_eq!(
            fire_slot.stats.firing_profile.element,
            FiringDamageElement::Fire
        );
        let actions_accept = rpg.drain_borrowed_weapon_actions();
        assert_eq!(actions_accept.len(), 1);
        assert!(matches!(
            actions_accept[0],
            BorrowedWeaponAction::Grant(ref s) if s.item_id == BORROWED_WEAPON_FIRE_ID
        ));

        // Enter firing range booth -> activates Stage 1 Fire (1/4).
        assert!(rpg.on_player_position_with_range(range_booth, &mut range));
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::KillTargetWithFire);
        let d_fire = range
            .combatant_by_id(RANGE_DUMMY_FIRE_ID)
            .expect("Fire dummy spawned at anchor");
        assert_eq!(d_fire.location, target_dummy);
        assert_eq!(d_fire.armor_kind, EnemyArmorKind::Flesh);
        assert!(!d_fire.hostile && !d_fire.can_attack);

        // Stage 1: Non-lethal Fire hit does NOT complete (require_kill == true); Fire kill advances to Shock (2/4).
        let fire_chip = rpg
            .register_dummy_hit(&mut range, 40.0, DamageElement::Fire, false, 18.0, 1.0, None)
            .expect("Fire chip hit");
        assert!(fire_chip.is_effective_match);
        assert!(!fire_chip.objective_completed);
        assert!(!fire_chip.dummy_killed);
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Fire);

        let fire_kill = rpg
            .register_dummy_hit(&mut range, 100.0, DamageElement::Fire, false, 18.0, 1.0, None)
            .expect("Fire kill hit");
        assert!(fire_kill.objective_completed);
        assert!(fire_kill.dummy_killed);
        assert_eq!(
            fire_kill.advanced_to_next_element,
            Some(RockPaperGenocideElement::Shock)
        );
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Shock);
        assert_eq!(rpg.stage_number(), 2);
        assert_eq!(rpg.stage_checklist_tag(), "2/4");
        assert_eq!(rpg.completed_stage_count(), 1);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::KillTargetWithFire);

        let swap_1_to_2 = rpg.drain_borrowed_weapon_actions();
        assert_eq!(swap_1_to_2.len(), 2);
        assert!(matches!(
            swap_1_to_2[0],
            BorrowedWeaponAction::Reclaim {
                item_id: BORROWED_WEAPON_FIRE_ID,
                trial: RockPaperGenocideElement::Fire
            }
        ));
        assert!(matches!(
            swap_1_to_2[1],
            BorrowedWeaponAction::Grant(ref s) if s.item_id == BORROWED_WEAPON_SHOCK_ID
        ));
        assert_eq!(range.combatants().len(), 1);
        let d_shock = range
            .combatant_by_id(RANGE_DUMMY_SHOCK_ID)
            .expect("Shock dummy spawned");
        assert_eq!(d_shock.armor_kind, EnemyArmorKind::Shielded);
        assert_eq!(d_shock.max_shield, DEFAULT_SHOCK_DUMMY_SHIELD);
        assert!(!d_shock.hostile && !d_shock.can_attack);

        // Stage 2: Shock strips shield first, then Shock kill advances to Corrosive (3/4).
        let shock_break = rpg
            .register_dummy_hit(&mut range, 60.0, DamageElement::Shock, false, 18.0, 1.0, None)
            .expect("Shock shield-break hit");
        assert!(shock_break.is_effective_match);
        assert!(shock_break.shield_broken);
        assert!(!shock_break.objective_completed);
        assert!(!shock_break.dummy_killed);
        assert_eq!(rpg.record(RockPaperGenocideElement::Shock).shield_breaks, 1);

        let shock_kill = rpg
            .register_dummy_hit(&mut range, 150.0, DamageElement::Shock, false, 18.0, 1.0, None)
            .expect("Shock kill hit");
        assert!(shock_kill.objective_completed);
        assert!(shock_kill.dummy_killed);
        assert_eq!(
            shock_kill.advanced_to_next_element,
            Some(RockPaperGenocideElement::Corrosive)
        );
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Corrosive);
        assert_eq!(rpg.stage_checklist_tag(), "3/4");
        assert_eq!(rpg.completed_stage_count(), 2);

        let swap_2_to_3 = rpg.drain_borrowed_weapon_actions();
        assert_eq!(swap_2_to_3.len(), 2);
        assert!(matches!(
            swap_2_to_3[0],
            BorrowedWeaponAction::Reclaim {
                item_id: BORROWED_WEAPON_SHOCK_ID,
                ..
            }
        ));
        assert!(matches!(
            swap_2_to_3[1],
            BorrowedWeaponAction::Grant(ref s) if s.item_id == BORROWED_WEAPON_CORROSIVE_ID
        ));
        let d_corr = range
            .combatant_by_id(RANGE_DUMMY_CORROSIVE_ID)
            .expect("Corrosive dummy spawned");
        assert_eq!(d_corr.armor_kind, EnemyArmorKind::Armored);
        assert!(!d_corr.hostile && !d_corr.can_attack);

        // Stage 3: Corrosive armor kill advances to Slag (4/4).
        let corr_chip = rpg
            .register_dummy_hit(&mut range, 40.0, DamageElement::Corrosive, false, 16.0, 1.0, None)
            .expect("Corrosive chip hit");
        assert!(corr_chip.is_effective_match);
        assert!((corr_chip.effectiveness_multiplier - 1.5).abs() < 1.0e-6);
        assert!(!corr_chip.objective_completed);

        let corr_kill = rpg
            .register_dummy_hit(&mut range, 100.0, DamageElement::Corrosive, false, 16.0, 1.0, None)
            .expect("Corrosive kill hit");
        assert!(corr_kill.objective_completed);
        assert!(corr_kill.dummy_killed);
        assert_eq!(
            corr_kill.advanced_to_next_element,
            Some(RockPaperGenocideElement::Slag)
        );
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Slag);
        assert_eq!(rpg.stage_checklist_tag(), "4/4");
        assert_eq!(rpg.completed_stage_count(), 3);

        let swap_3_to_4 = rpg.drain_borrowed_weapon_actions();
        assert_eq!(swap_3_to_4.len(), 2);
        assert!(matches!(
            swap_3_to_4[0],
            BorrowedWeaponAction::Reclaim {
                item_id: BORROWED_WEAPON_CORROSIVE_ID,
                ..
            }
        ));
        assert!(matches!(
            swap_3_to_4[1],
            BorrowedWeaponAction::Grant(ref s)
                if s.item_id == BORROWED_WEAPON_SLAG_ID && s.requires_non_slag_swap
        ));
        let slag_spec = rpg.active_borrowed_weapon().expect("Stage 4 Slag pistol");
        assert!(slag_spec.requires_non_slag_swap);
        assert!(slag_spec.usage_instruction.to_ascii_lowercase().contains("swap"));

        // Stage 4: Slag prime -> non-Slag amplified follow-up kill -> ReadyToTurnIn.
        let slag_prime = rpg
            .register_dummy_hit(&mut range, slag_spec.base_damage, DamageElement::Slag, false, 0.0, 1.0, None)
            .expect("Slag prime hit");
        assert!(slag_prime.is_effective_match);
        assert!(slag_prime.dot_or_slag_applied);
        assert!(!slag_prime.objective_completed);
        assert_eq!(slag_prime.dummy_state, RangeDummyTrialState::SlagPrimed);

        let slag_kill = rpg
            .register_dummy_hit(&mut range, 100.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("Slag amplified follow-up kill");
        assert!(slag_kill.slag_amp_triggered);
        assert!((slag_kill.effectiveness_multiplier - SLAG_DAMAGE_MULTIPLIER).abs() < 1.0e-6);
        assert!(slag_kill.dummy_killed);
        assert!(slag_kill.objective_completed);
        assert_eq!(slag_kill.advanced_to_next_element, None);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
        assert_eq!(rpg.completed_stage_count(), 4);
        assert!(!rpg.completion_persisted());

        let checklist = rpg.stage_checklist();
        assert_eq!(checklist.len(), 4);
        assert!(checklist.iter().all(|c| c.completed));
        let hud = rpg.to_hud_tracker().expect("turn-in HUD tracker");
        assert!(hud.turn_in);
        assert!(hud.mission.contains("4/4"));
        let log_view = rpg.to_mission_log_view();
        assert_eq!(log_view.objectives.len(), 5); // 4 stages + Turn In
        assert_eq!(log_view.active_mission_reward_xp, 225 + 250 + 275 + 300);
        assert_eq!(log_view.active_mission_reward_credits, 75 + 100 + 125 + 150);

        // Turn In at Marcus -> awards combined XP/cash, reclaims borrowed Slag pistol, persists completion.
        let payout = rpg
            .try_turn_in_with_range(eye_facing_marcus, face_plus_x, &mut range)
            .expect("final Marcus turn-in");
        assert_eq!(payout.reward_xp, 1050);
        assert_eq!(payout.reward_credits, 450);
        assert!(payout.all_trials_complete);
        assert_eq!(payout.reclaimed_weapon_id, Some(BORROWED_WEAPON_SLAG_ID));
        assert!(rpg.all_trials_complete());
        assert!(rpg.completion_persisted());
        assert!(rpg.turn_in_claimed());
        assert_eq!(rpg.claimed_rewards(), (1050, 450));
        assert!(rpg.active_borrowed_weapon().is_none());
        let reclaim_final = rpg.drain_borrowed_weapon_actions();
        assert_eq!(reclaim_final.len(), 1);
        assert!(matches!(
            reclaim_final[0],
            BorrowedWeaponAction::Reclaim {
                item_id: BORROWED_WEAPON_SLAG_ID,
                trial: RockPaperGenocideElement::Slag
            }
        ));
        assert!(range.combatants().is_empty());
        assert!(rpg.active_waypoint().is_none());
        assert!(rpg.to_hud_tracker().is_none());
        assert!(rpg.map_landmarks().is_empty());

        // Persistence round-trip preserves completion_persisted and prevents re-accept/double payout.
        let exported = rpg.export_save_records();
        assert_eq!(exported.len(), 4);
        let mut restored = RockPaperGenocideState::new_chained_four_stage(
            SanctuaryMissionAnchors::synthetic_fallback(),
        );
        assert!(restored.restore_from_save_records(&exported));
        assert!(restored.all_trials_complete());
        assert!(restored.completion_persisted());
        assert!(restored.active_borrowed_weapon().is_none());
        assert!(!restored.accept_active_trial());
        assert!(restored.try_interact_marcus(eye_facing_marcus, face_plus_x).is_none());
    }

    #[test]
    fn wd8_wrong_element_hits_and_kills_emit_hint_without_advancing_or_stalling() {
        let anchors = SanctuaryMissionAnchors::synthetic_fallback();
        let mut rpg = RockPaperGenocideState::new_chained_four_stage(anchors);
        let mut range = SanctuaryRangeCombatState::empty();

        assert!(rpg.accept_active_trial());
        assert!(rpg.on_player_position_with_range(anchors.range_zone_center, &mut range));
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Fire);

        // 1. Non-lethal wrong-element hit (Shock during Fire stage) emits hint and never advances.
        let bad_hit = rpg
            .register_dummy_hit(&mut range, 25.0, DamageElement::Shock, false, 15.0, 1.0, None)
            .expect("wrong-element chip hit");
        assert!(!bad_hit.is_effective_match);
        assert!(!bad_hit.objective_completed);
        assert!(bad_hit.wrong_element_hint.is_some());
        assert!(rpg.last_hint().is_some());
        assert_eq!(rpg.record(RockPaperGenocideElement::Fire).wrong_element_hits, 1);
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Fire);
        assert!(
            rpg.to_hud_tracker()
                .expect("HUD tracker shows corrective hint")
                .lines
                .iter()
                .any(|l| l.optional && l.text.contains("Wrong element"))
        );

        // 2. Lethal wrong-element kill (Kinetic 500 during Fire stage) must NOT advance AND must
        //    reset the Fire dummy cleanly so the range never stalls.
        let bad_kill = rpg
            .register_dummy_hit(&mut range, 500.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("wrong-element lethal hit");
        assert!(!bad_kill.is_effective_match);
        assert!(!bad_kill.objective_completed);
        assert!(bad_kill.dummy_killed);
        assert!(bad_kill.dummy_reset_for_retry);
        assert!(bad_kill.wrong_element_hint.is_some());
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Fire);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::KillTargetWithFire);
        let revived_fire = range
            .combatant_by_id(RANGE_DUMMY_FIRE_ID)
            .expect("Fire dummy reset immediately");
        assert!(revived_fire.alive && revived_fire.can_take_hits());
        assert_eq!(revived_fire.hp, revived_fire.max_hp);
        assert!(!revived_fire.is_electrocuted());
        assert!(
            range.drain_kill_events().is_empty(),
            "rejected wrong-element dummy kill must not leak a stale RangeKillEvent"
        );

        // 3. Burn DoT kill via `range.step` + `on_range_kill` cleanly advances Fire -> Shock!
        let _ = rpg.register_dummy_hit(&mut range, 75.0, DamageElement::Fire, false, 120.0, 1.0, None);
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Fire);
        let mut dot_kills = Vec::new();
        for _ in 0..8 {
            let attacks = range.step(0.25, [0.0, 0.0, 0.0], true);
            assert!(attacks.is_empty());
            dot_kills.extend(range.drain_kill_events());
            if !dot_kills.is_empty() {
                break;
            }
        }
        assert_eq!(dot_kills.len(), 1);
        assert_eq!(dot_kills[0].killing_element, DamageElement::Fire);
        let dot_fb = rpg
            .on_range_kill(&mut range, &dot_kills[0])
            .expect("Burn DoT kill completes Fire stage");
        assert!(dot_fb.objective_completed);
        assert_eq!(
            dot_fb.advanced_to_next_element,
            Some(RockPaperGenocideElement::Shock)
        );
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Shock);
        // Re-delivering the same kill event is strictly idempotent.
        assert!(rpg.on_range_kill(&mut range, &dot_kills[0]).is_none());

        // 4. Wrong-element lethal kill on Stage 2 (Fire vs Shielded Shock dummy) resets shield + HP.
        let bad_shock_kill = rpg
            .register_dummy_hit(&mut range, 600.0, DamageElement::Fire, false, 0.0, 0.0, None)
            .expect("wrong Fire kill on Shock dummy");
        assert!(!bad_shock_kill.objective_completed);
        assert!(bad_shock_kill.dummy_reset_for_retry);
        assert!(bad_shock_kill.wrong_element_hint.is_some());
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Shock);
        let revived_shock = range
            .combatant_by_id(RANGE_DUMMY_SHOCK_ID)
            .expect("Shock dummy reset");
        assert!(revived_shock.alive);
        assert_eq!(revived_shock.shield, DEFAULT_SHOCK_DUMMY_SHIELD);
        assert_eq!(revived_shock.hp, revived_shock.max_hp);
    }

    #[test]
    fn wd8_slag_stage_rejects_unslagged_and_pure_slag_kills_until_primed_followup() {
        let anchors = SanctuaryMissionAnchors::synthetic_fallback();
        let mut rpg = RockPaperGenocideState::new_chained_four_stage(anchors);
        let mut range = SanctuaryRangeCombatState::empty();
        rpg.force_stage(
            RockPaperGenocideElement::Slag,
            SanctuaryFireMissionStage::KillTargetWithFire,
        );
        assert!(rpg.spawn_active_dummy_at_anchor(&mut range, None));

        // 1. Single unslagged non-Slag shot does NOT complete Slag stage.
        let unslagged_chip = rpg
            .register_dummy_hit(&mut range, 30.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("unslagged chip");
        assert!(!unslagged_chip.slag_amp_triggered);
        assert!(!unslagged_chip.objective_completed);
        assert!(unslagged_chip.wrong_element_hint.is_some());
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::KillTargetWithFire);

        // 2. Massive unslagged one-shot kill does NOT complete Slag stage and resets dummy cleanly.
        let unslagged_kill = rpg
            .register_dummy_hit(&mut range, 1000.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("unslagged lethal shot");
        assert!(!unslagged_kill.slag_amp_triggered);
        assert!(!unslagged_kill.objective_completed);
        assert!(unslagged_kill.dummy_killed);
        assert!(unslagged_kill.dummy_reset_for_retry);
        assert!(unslagged_kill.wrong_element_hint.is_some());
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(range.combatant_by_id(RANGE_DUMMY_SLAG_ID).unwrap().alive);

        // 3. Killing the dummy with pure Slag (without swapping to non-Slag) does NOT complete.
        let pure_slag_kill = rpg
            .register_dummy_hit(&mut range, 1000.0, DamageElement::Slag, false, 0.0, 1.0, None)
            .expect("pure slag lethal shot");
        assert!(!pure_slag_kill.slag_amp_triggered);
        assert!(!pure_slag_kill.objective_completed);
        assert!(pure_slag_kill.dummy_reset_for_retry);
        assert!(pure_slag_kill.wrong_element_hint.is_some());
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::KillTargetWithFire);

        // 4. Slag prime -> expire Slag debuff -> `sync_with_range` clears `SlagPrimed` cleanly.
        let prime1 = rpg
            .register_dummy_hit(&mut range, 24.0, DamageElement::Slag, false, 0.0, 1.0, None)
            .expect("first slag prime");
        assert_eq!(prime1.dummy_state, RangeDummyTrialState::SlagPrimed);
        assert!(!prime1.objective_completed);
        for _ in 0..36 {
            let _ = range.step(0.25, [0.0, 0.0, 0.0], true);
        }
        rpg.sync_with_range(&mut range);
        assert_eq!(
            rpg.dummy_state(),
            RangeDummyTrialState::ElementalActive(RockPaperGenocideElement::Slag)
        );

        // 5. Re-prime with Slag -> non-Slag amplified non-lethal hit -> non-Slag amplified kill completes!
        let prime2 = rpg
            .register_dummy_hit(&mut range, 24.0, DamageElement::Slag, false, 0.0, 1.0, None)
            .expect("second slag prime");
        assert_eq!(prime2.dummy_state, RangeDummyTrialState::SlagPrimed);
        let amp_chip = rpg
            .register_dummy_hit(&mut range, 20.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("amplified non-lethal hit");
        assert!(amp_chip.slag_amp_triggered);
        assert!((amp_chip.damage_dealt - 40.0).abs() < 1.0e-3);
        assert!(!amp_chip.objective_completed);

        let amp_kill = rpg
            .register_dummy_hit(&mut range, 80.0, DamageElement::Fire, false, 0.0, 0.0, None)
            .expect("amplified follow-up kill");
        assert!(amp_kill.slag_amp_triggered);
        assert!((amp_kill.effectiveness_multiplier - 3.0).abs() < 1.0e-6); // 1.5 Fire vs Flesh * 2.0 Slag
        assert!(amp_kill.dummy_killed);
        assert!(amp_kill.objective_completed);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
    }

    #[test]
    fn wd8_target_dummy_strictly_non_hostile_across_all_four_stages_and_sanctuary_safe_hub() {
        let anchors = SanctuaryMissionAnchors::synthetic_fallback();
        let mut rpg = RockPaperGenocideState::new_chained_four_stage(anchors);
        let mut range = SanctuaryRangeCombatState::empty();

        // Seed a stray hostile skirmisher and verify Sanctuary safe-hub cleanup removes it.
        assert!(range.spawn_hostile_skirmisher([650.0, 0.0, 0.0]));
        assert!(range.has_hostile_combatants());
        assert!(rpg.accept_active_trial());
        assert!(rpg.on_player_position_with_range(anchors.range_zone_center, &mut range));
        assert!(!range.has_hostile_combatants());

        // Tampering with a non-hostile target dummy's attack fields is scrubbed by `sanitized()`.
        let mut tampered = SanctuaryRangeCombatant::new_elemental_trial_dummy(
            RockPaperGenocideElement::Fire,
            anchors.target_dummy,
        );
        tampered.can_attack = true;
        tampered.attack_damage = 99.0;
        tampered.melee_combat_ai = true;
        tampered.can_leap = true;
        tampered.can_throw_rock = true;
        let scrubbed = tampered.sanitized();
        assert!(!scrubbed.hostile);
        assert!(!scrubbed.can_attack);
        assert!(scrubbed.is_non_hostile_dummy());
        assert_eq!(scrubbed.attack_damage, 0.0);
        assert!(!scrubbed.melee_combat_ai && !scrubbed.can_leap && !scrubbed.can_throw_rock);

        // Verify strictly non-hostile (`can_attack == false`) and zero emitted attacks across all 4 stages.
        for expected_elem in RockPaperGenocideElement::ALL {
            assert_eq!(rpg.active_element(), expected_elem);
            let dummy = range
                .combatant_by_id(expected_elem.dummy_id())
                .expect("active stage dummy present");
            assert!(!dummy.hostile, "stage {:?} dummy must not be hostile", expected_elem);
            assert!(!dummy.can_attack, "stage {:?} dummy must have can_attack == false", expected_elem);
            assert!(dummy.is_non_hostile_dummy());
            assert_eq!(dummy.attack_damage, 0.0);
            assert_eq!(dummy.ai_behavior, EnemyAiBehavior::StationaryDummy);

            // Stand right beside the dummy for 5 full seconds: zero attacks ever emitted.
            let point_blank = [dummy.location[0] - 40.0, dummy.location[1], dummy.location[2]];
            for _ in 0..20 {
                let attacks = range.step(0.25, point_blank, true);
                assert!(
                    attacks.is_empty(),
                    "Sanctuary dummy {:?} must never attack player",
                    expected_elem
                );
            }

            // Advance cleanly to next stage.
            if expected_elem == RockPaperGenocideElement::Slag {
                let _ = rpg.register_dummy_hit(&mut range, 20.0, DamageElement::Slag, false, 0.0, 1.0, None);
                let _ = rpg.register_dummy_hit(&mut range, 250.0, DamageElement::Kinetic, false, 0.0, 0.0, None);
            } else {
                let elem = expected_elem.required_element();
                let _ = rpg.register_dummy_hit(&mut range, 400.0, elem, false, 0.0, 0.0, None);
            }
        }
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
        assert!(!range.has_hostile_combatants());
    }

    #[test]
    fn wd8_deterministic_anchor_wiring_nan_guards_and_waypoint_switching() {
        // Invalid anchor coordinates / non-positive radius are rejected cleanly.
        let origin = [0.0, 0.0, 0.0];
        let sample_dummy = [100.0, 0.0, 0.0];
        let sample_booth = [50.0, 0.0, 0.0];
        assert!(SanctuaryMissionAnchors::discovered([f64::NAN, 0.0, 0.0], sample_dummy, sample_booth, 200.0).is_none());
        assert!(SanctuaryMissionAnchors::discovered(origin, [f64::INFINITY, 0.0, 0.0], sample_booth, 200.0).is_none());
        assert!(SanctuaryMissionAnchors::discovered(origin, sample_dummy, sample_booth, 0.0).is_none());
        assert!(SanctuaryMissionAnchors::from_marcus_and_dummy(origin, sample_dummy, -10.0).is_none());

        let fallback = SanctuaryMissionAnchors::synthetic_fallback();
        assert!(!fallback.discovered);
        assert!(fallback.is_valid());

        // Distinct synthetic discovered anchors for Marcus counter, firing booth, and TargetDummy rail.
        let marcus_pos = [1000.0, -500.0, 200.0];
        let booth_pos = [1400.0, -500.0, 200.0];
        let dummy_pos = [1850.0, -500.0, 200.0];
        let eye_facing_marcus = [850.0, -500.0, 200.0];
        let face_plus_x = Rotator::default();

        let anchors = SanctuaryMissionAnchors::discovered(marcus_pos, dummy_pos, booth_pos, 150.0)
            .expect("discovered anchors");
        let mut rpg = RockPaperGenocideState::new_chained_four_stage(anchors);
        let mut range = SanctuaryRangeCombatState::empty();

        assert_eq!(rpg.giver_location(), marcus_pos);
        assert_eq!(rpg.range_center(), booth_pos);
        assert_eq!(rpg.target_dummy_location(), dummy_pos);
        assert_eq!(rpg.range_radius(), 150.0);

        // 1. Before accept: waypoint points to Marcus counter (`MarcusAccept`, "eligible").
        let wp_accept = rpg.active_waypoint().expect("accept waypoint");
        assert_eq!(wp_accept.target, RockPaperGenocideWaypointTarget::MarcusAccept);
        assert_eq!(wp_accept.world_pos, marcus_pos);
        assert_eq!(wp_accept.landmark_kind, "eligible");
        assert_eq!(
            rpg.active_waypoint_world_uu(),
            Some([1000.0_f32, -500.0, 200.0])
        );

        // 2. After accept (`GoToRange`): waypoint points to firing booth (`range_zone_center`).
        assert!(rpg.try_interact_marcus_with_range(eye_facing_marcus, face_plus_x, &mut range).is_some());
        let wp_booth = rpg.active_waypoint().expect("go-to-range waypoint");
        assert_eq!(
            wp_booth.target,
            RockPaperGenocideWaypointTarget::TargetDummy(RockPaperGenocideElement::Fire)
        );
        assert_eq!(wp_booth.world_pos, booth_pos);
        assert_eq!(wp_booth.landmark_kind, "objective");

        // 3. Inside range (`KillTargetWithFire`): waypoint pins directly onto TargetDummy across all 4 stages!
        assert!(rpg.on_player_position_with_range(booth_pos, &mut range));
        for elem in RockPaperGenocideElement::ALL {
            let wp_dummy = rpg.active_waypoint().expect("target dummy waypoint");
            assert_eq!(
                wp_dummy.target,
                RockPaperGenocideWaypointTarget::TargetDummy(elem)
            );
            assert_eq!(wp_dummy.world_pos, dummy_pos);
            assert_eq!(wp_dummy.landmark_kind, "objective");
            assert_eq!(
                range.combatant_by_id(elem.dummy_id()).unwrap().location,
                dummy_pos
            );
            if elem == RockPaperGenocideElement::Slag {
                let _ = rpg.register_dummy_hit(&mut range, 20.0, DamageElement::Slag, false, 0.0, 1.0, None);
                let _ = rpg.register_dummy_hit(&mut range, 250.0, DamageElement::Kinetic, false, 0.0, 0.0, None);
            } else {
                let _ = rpg.register_dummy_hit(&mut range, 400.0, elem.required_element(), false, 0.0, 0.0, None);
            }
        }

        // 4. ReadyToTurnIn: waypoint switches back to Marcus counter (`MarcusTurnIn`, "turnin").
        let wp_turnin = rpg.active_waypoint().expect("turn-in waypoint");
        assert_eq!(wp_turnin.target, RockPaperGenocideWaypointTarget::MarcusTurnIn);
        assert_eq!(wp_turnin.world_pos, marcus_pos);
        assert_eq!(wp_turnin.landmark_kind, "turnin");
        assert_eq!(rpg.map_landmarks()[0].kind, "turnin");

        // 5. Mid-save restore check using `SANCTUARY_SLAG_MISSION_AMP_ALIAS` (stock BL2 Amp path).
        let mut partial_save = rpg.export_save_records();
        partial_save[3].mission_path = SANCTUARY_SLAG_MISSION_AMP_ALIAS.to_string();
        let mut resumed = RockPaperGenocideState::new_chained_four_stage(anchors);
        assert!(resumed.restore_from_save_records(&partial_save));
        assert_eq!(resumed.active_element(), RockPaperGenocideElement::Slag);
        assert_eq!(resumed.active_stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
        assert!(!resumed.completion_persisted());
        assert_eq!(
            resumed.active_waypoint().unwrap().target,
            RockPaperGenocideWaypointTarget::MarcusTurnIn
        );

        // 6. After Turn In: waypoint clears (`None`).
        assert!(rpg.try_turn_in_with_range(eye_facing_marcus, face_plus_x, &mut range).is_some());
        assert!(rpg.active_waypoint().is_none());
        assert!(rpg.active_waypoint_world_uu().is_none());
    }

    // --------------------------------------------------------------------------------------------
    // Wave 5B (lane P5-18) Synthetic Unit Tests: Sanctuary Hub Director & RPG Ground-Truth Polish
    // --------------------------------------------------------------------------------------------

    #[test]
    fn p5_18_rpg_cooked_weapon_paths_dynamic_anchors_and_turn_in_gate() {
        // Every stage exposes its cooked Startup.upk MissionWeaponBalanceDefinition path and
        // Sanctuary_Dynamic.upk dummy archetype + damage type comparison path.
        assert_eq!(
            RockPaperGenocideElement::Fire.borrowed_weapon_spec().balance_path,
            Some(SANCTUARY_FIRE_MISSION_WEAPON_PATH)
        );
        assert_eq!(
            RockPaperGenocideElement::Shock.borrowed_weapon_spec().balance_path,
            Some(SANCTUARY_SHOCK_MISSION_WEAPON_PATH)
        );
        assert_eq!(
            RockPaperGenocideElement::Corrosive.borrowed_weapon_spec().balance_path,
            Some(SANCTUARY_CORROSIVE_MISSION_WEAPON_PATH)
        );
        assert_eq!(
            RockPaperGenocideElement::Slag.borrowed_weapon_spec().balance_path,
            Some(SANCTUARY_SLAG_MISSION_WEAPON_PATH)
        );
        assert_eq!(
            RockPaperGenocideElement::Shock.dummy_archetype_path(),
            "GD_TargetDummy_Shield.Character.Pawn_TargetDummy_Shield"
        );
        assert_eq!(
            RockPaperGenocideElement::Corrosive.dummy_archetype_path(),
            "GD_TargetDummyBot.Character.Pawn_TargetDummyBot"
        );
        assert_eq!(
            RockPaperGenocideElement::Slag.required_damage_type_path(),
            "GD_Amp.DamageType.DmgType_Amp_Impact"
        );

        // Dynamic anchor discovery from synthetic runtime actor candidates (zero hardcoded map coords).
        let synthetic_actors = vec![
            SanctuaryAnchorCandidate {
                object_or_archetype: "GD_Marcus.Character.Pawn_Marcus".to_string(),
                location_uu: [200.0, 100.0, 50.0],
                trigger_radius_uu: None,
            },
            SanctuaryAnchorCandidate {
                object_or_archetype: "GD_Z1_RockPaperGenocideData.IO_RockPaperGenocide_TargetHolder"
                    .to_string(),
                location_uu: [900.0, 100.0, 50.0],
                trigger_radius_uu: None,
            },
            SanctuaryAnchorCandidate {
                object_or_archetype: "WillowWaypoint_9.RockPaper_GoToRange".to_string(),
                location_uu: [560.0, 100.0, 50.0],
                trigger_radius_uu: None,
            },
        ];
        let resolved = SanctuaryMissionAnchors::resolve_from_world_actors(&synthetic_actors)
            .expect("dynamic anchors resolved");
        assert!(resolved.discovered);
        assert_eq!(resolved.marcus_counter, [200.0, 100.0, 50.0]);
        assert_eq!(resolved.target_dummy, [900.0, 100.0, 50.0]);
        assert_eq!(resolved.range_zone_center, [560.0, 100.0, 50.0]);
        assert!(
            (resolved.range_zone_radius - COOKED_RANGE_TRIGGER_RADIUS_UU).abs() < 1e-6,
            "default range radius should match cooked WillowWaypoint_9 cylinder"
        );

        // Explicit turn-in gate checks every precondition cleanly.
        let mut rpg = RockPaperGenocideState::from_anchors(resolved);
        let eye_near_facing = [50.0, 100.0, 50.0];
        let eye_far = [-500.0, 100.0, 50.0];
        let face_plus_x = Rotator::default();
        let face_minus_x = Rotator::new(0, 32768, 0);

        assert!(matches!(
            rpg.evaluate_turn_in_gate(eye_near_facing, face_plus_x),
            RockPaperGenocideTurnInGate::ObjectiveIncomplete {
                element: RockPaperGenocideElement::Fire,
                stage: SanctuaryFireMissionStage::NotStarted
            }
        ));
        rpg.force_stage(
            RockPaperGenocideElement::Fire,
            SanctuaryFireMissionStage::ReadyToTurnIn,
        );
        assert!(matches!(
            rpg.evaluate_turn_in_gate(eye_far, face_plus_x),
            RockPaperGenocideTurnInGate::NotInRange { .. }
        ));
        assert_eq!(
            rpg.evaluate_turn_in_gate(eye_near_facing, face_minus_x),
            RockPaperGenocideTurnInGate::NotAimingAtGiver
        );
        assert!(matches!(
            rpg.evaluate_turn_in_gate(eye_near_facing, face_plus_x),
            RockPaperGenocideTurnInGate::Ready {
                element: RockPaperGenocideElement::Fire,
                ..
            }
        ));
    }

    #[test]
    fn p5_18_rpg_elemental_immunity_and_automatic_marcus_ammo_refill() {
        let marcus = [100.0, 0.0, 0.0];
        let booth = [420.0, 0.0, 0.0];
        let dummy_pos = [760.0, 0.0, 0.0];
        let eye_facing_marcus = [-50.0, 0.0, 0.0];
        let face_plus_x = Rotator::default();

        let anchors =
            SanctuaryMissionAnchors::discovered(marcus, dummy_pos, booth, COOKED_RANGE_TRIGGER_RADIUS_UU)
                .expect("anchors");
        let mut rpg = RockPaperGenocideState::new_chained_four_stage(anchors)
            .with_elemental_immunity_mode(true);
        let mut range = SanctuaryRangeCombatState::empty();

        assert!(rpg.elemental_immunity_mode());
        assert!(rpg.try_interact_marcus_with_range(eye_facing_marcus, face_plus_x, &mut range).is_some());
        assert!(rpg.on_player_position_with_range(booth, &mut range));

        // 1. In immunity mode, massive wrong-element damage deals 0 damage and keeps Fire dummy intact.
        let initial_hp = range.combatant_by_id(RANGE_DUMMY_FIRE_ID).unwrap().hp;
        let immune_hit = rpg
            .register_dummy_hit(&mut range, 9999.0, DamageElement::Shock, true, 50.0, 1.0, None)
            .expect("immune feedback");
        assert!(!immune_hit.is_effective_match);
        assert_eq!(immune_hit.damage_dealt, 0.0);
        assert_eq!(immune_hit.effectiveness_multiplier, 0.0);
        assert!(!immune_hit.dummy_killed);
        assert!(immune_hit.feedback_toast.contains("IMMUNE"));
        assert_eq!(
            range.combatant_by_id(RANGE_DUMMY_FIRE_ID).unwrap().hp,
            initial_hp
        );
        assert_eq!(rpg.record(RockPaperGenocideElement::Fire).wrong_element_hits, 1);

        // 2. Low-ammo safeguard automatically queues Marcus ammo top-up during active stages.
        assert!(rpg.on_borrowed_weapon_ammo_state(4, 24).is_none());
        let auto_refill = rpg
            .on_borrowed_weapon_ammo_state(0, 0)
            .expect("low ammo triggers automatic refill");
        assert_eq!(auto_refill.item_id, BORROWED_WEAPON_FIRE_ID);
        assert_eq!(auto_refill.trial, RockPaperGenocideElement::Fire);
        assert_eq!(auto_refill.magazine_rounds, 12);
        assert_eq!(auto_refill.reserve_rounds, 120);
        assert_eq!(rpg.drain_ammo_refills().len(), 1);

        // Re-interacting with Marcus during an active range stage also queues a free ammo refill.
        let talk = rpg
            .try_interact_marcus(eye_facing_marcus, face_plus_x)
            .expect("in-progress Marcus interaction");
        assert!(talk.status_toast.contains("Ammo Refilled"));
        assert_eq!(rpg.drain_ammo_refills().len(), 1);

        // 3. Matching Fire kill advances to Shock; test Stage 4 Slag immunity + non-lethal priming.
        assert!(
            rpg.register_dummy_hit(&mut range, 400.0, DamageElement::Fire, false, 18.0, 1.0, None)
                .unwrap()
                .objective_completed
        );
        assert!(
            rpg.register_dummy_hit(&mut range, 600.0, DamageElement::Shock, false, 18.0, 1.0, None)
                .unwrap()
                .objective_completed
        );
        assert!(
            rpg.register_dummy_hit(&mut range, 600.0, DamageElement::Corrosive, false, 16.0, 1.0, None)
                .unwrap()
                .objective_completed
        );
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Slag);

        // Unslagged Kinetic shot is IMMUNE (0 dmg).
        let unslagged_immune = rpg
            .register_dummy_hit(&mut range, 9999.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("unslagged immune");
        assert_eq!(unslagged_immune.damage_dealt, 0.0);
        assert!(!unslagged_immune.dummy_killed);
        assert!(unslagged_immune.feedback_toast.contains("IMMUNE"));

        // Overpowered Slag shot coats the dummy (`SlagPrimed`) WITHOUT prematurely killing it!
        let slag_prime = rpg
            .register_dummy_hit(&mut range, 9999.0, DamageElement::Slag, false, 0.0, 1.0, None)
            .expect("slag coating");
        assert!(!slag_prime.dummy_killed);
        assert_eq!(slag_prime.dummy_state, RangeDummyTrialState::SlagPrimed);
        assert!(range.combatant_by_id(RANGE_DUMMY_SLAG_ID).unwrap().alive);

        // Non-Slag follow-up now kills and completes Stage 4 cleanly!
        let slag_finish = rpg
            .register_dummy_hit(&mut range, 200.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("amplified finish");
        assert!(slag_finish.slag_amp_triggered);
        assert!(slag_finish.dummy_killed);
        assert!(slag_finish.objective_completed);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
    }

    #[test]
    fn p5_18_sanctuary_hub_director_npcs_stations_power_core_golden_chest_moxxi_and_slots() {
        let mut hub = SanctuaryHubDirector::new().with_live_interact_distance();
        assert_eq!(hub.interact_distance_uu(), LIVE_PLAYER_INTERACT_DISTANCE_UU);

        // Dynamically bind synthetic Sanctuary hub actors (all 10 NPCs + core hub stations).
        let bindings = vec![
            SanctuaryHubActorBinding {
                actor_id: "WillowAIPawn_Roland".to_string(),
                definition_hint: "GD_RolandNPC.Character.Pawn_RolandNPC".to_string(),
                location_uu: [200.0, 0.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowAIPawn_Lilith".to_string(),
                definition_hint: "GD_LilithNPC.Character.Pawn_LilithNPC".to_string(),
                location_uu: [240.0, 80.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowAIPawn_Marcus".to_string(),
                definition_hint: "GD_Marcus.Character.Pawn_Marcus".to_string(),
                location_uu: [150.0, 400.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowInteractiveObject_Golden".to_string(),
                definition_hint:
                    "GD_Balance_Treasure.InteractiveObjects.InteractiveObj_TreasureChest_Golden"
                        .to_string(),
                location_uu: [500.0, 0.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowInteractiveObject_TipJar".to_string(),
                definition_hint: "GD_Episode05Data.BalanceDefs.MO_Ep5_MoxxiTipJar".to_string(),
                location_uu: [800.0, 0.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowInteractiveObject_Slot0".to_string(),
                definition_hint: "gd_slotmachine.SlotMachine".to_string(),
                location_uu: [850.0, 60.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowInteractiveObject_Slot1".to_string(),
                definition_hint: "gd_slotmachine.SlotMachine".to_string(),
                location_uu: [850.0, -60.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowInteractiveObject_Bank".to_string(),
                definition_hint: "GD_GameSystemMachines.InteractiveObjects.Bank".to_string(),
                location_uu: [1100.0, 0.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowInteractiveObject_Stash".to_string(),
                definition_hint:
                    "GD_GameSystemMachines.InteractiveObjects.ClaptrapsSecretStash".to_string(),
                location_uu: [1200.0, 0.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowInteractiveObject_Earl".to_string(),
                definition_hint:
                    "GD_Balance_Shopping.VendingMachines.InteractiveObj_CrazyEarl_BlackMarket"
                        .to_string(),
                location_uu: [1400.0, 0.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowInteractiveObject_Gate".to_string(),
                definition_hint: "GD_SanctuaryObjects.InteractiveObjects.SanctuaryGate".to_string(),
                location_uu: [1600.0, 0.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowInteractiveObject_PowerCore".to_string(),
                definition_hint: "GD_Episode03Data.InteractiveObjects.MO_Ep3_PowerSupply"
                    .to_string(),
                location_uu: [1700.0, 0.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "FastTravelStation_0".to_string(),
                definition_hint: "GD_GameSystemMachines.InteractiveObjects.FastTravelMachine"
                    .to_string(),
                location_uu: [1900.0, 0.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "QuickChange_0".to_string(),
                definition_hint:
                    "GD_GameSystemMachines.InteractiveObjects.CharacterCustomizationMachine"
                        .to_string(),
                location_uu: [2000.0, 0.0, 0.0],
            },
        ];
        let (npcs_bound, stations_bound) = hub.resolve_from_actors(&bindings);
        assert_eq!(npcs_bound, 4); // Roland, Lilith, Marcus, + CrazyEarl via Black Market
        assert_eq!(stations_bound, 11);
        assert!(hub.npc_anchor(SanctuaryHubNpcKind::CrazyEarl).is_some());

        // 1. Sanctuary Gate & Power-Core state machine governs Bank/Earl/Gate/PowerCore usability.
        hub.set_power_core_phase(SanctuaryPowerCorePhase::GateLocked);
        assert!(!hub.power_core_phase().gate_open());
        assert!(!hub.is_station_usable(SanctuaryHubStationKind::VaultBank));
        assert!(!hub.is_station_usable(SanctuaryHubStationKind::CrazyEarlBlackMarket));
        assert!(hub.is_station_usable(SanctuaryHubStationKind::SanctuaryGate));
        let mut cash = 20_000u32;
        let mut keys = 2u32;
        assert!(matches!(
            hub.interact_station(SanctuaryHubStationKind::VaultBank, false, &mut cash, &mut keys, 8),
            SanctuaryHubInteractionOutcome::StationLocked {
                station: SanctuaryHubStationKind::VaultBank,
                ..
            }
        ));
        assert!(matches!(
            hub.interact_station(SanctuaryHubStationKind::SanctuaryGate, false, &mut cash, &mut keys, 8),
            SanctuaryHubInteractionOutcome::PowerCoreUpdated {
                previous: SanctuaryPowerCorePhase::GateLocked,
                current: SanctuaryPowerCorePhase::PowerCoreNeeded,
                ..
            }
        ));
        assert!(hub.is_station_usable(SanctuaryHubStationKind::PowerCoreSlot));
        assert!(matches!(
            hub.interact_station(SanctuaryHubStationKind::PowerCoreSlot, false, &mut cash, &mut keys, 8),
            SanctuaryHubInteractionOutcome::PowerCoreUpdated {
                previous: SanctuaryPowerCorePhase::PowerCoreNeeded,
                current: SanctuaryPowerCorePhase::ShieldOnline,
                ..
            }
        ));
        assert!(hub.power_core_phase().shield_powered());
        assert!(hub.is_station_usable(SanctuaryHubStationKind::VaultBank));
        assert!(hub.is_station_usable(SanctuaryHubStationKind::CrazyEarlBlackMarket));

        // Claptrap's Secret Stash starts locked (`Closed`) and unlocks cleanly (`Unlocked`).
        assert!(!hub.is_station_usable(SanctuaryHubStationKind::ClaptrapsSecretStash));
        hub.set_secret_stash_unlocked(true);
        assert!(matches!(
            hub.interact_station(
                SanctuaryHubStationKind::ClaptrapsSecretStash,
                false,
                &mut cash,
                &mut keys,
                8
            ),
            SanctuaryHubInteractionOutcome::StationMenuRequested {
                station: SanctuaryHubStationKind::ClaptrapsSecretStash,
                ..
            }
        ));

        // 2. Golden Chest consumes exactly 1 Golden Key per open and denies at 0 keys.
        assert!(matches!(
            hub.interact_station(SanctuaryHubStationKind::GoldenChest, false, &mut cash, &mut keys, 8),
            SanctuaryHubInteractionOutcome::GoldenChestOpened { keys_spent: 1, .. }
        ));
        assert_eq!(keys, 1);
        assert!(matches!(
            hub.interact_station(SanctuaryHubStationKind::GoldenChest, false, &mut cash, &mut keys, 8),
            SanctuaryHubInteractionOutcome::GoldenChestOpened { keys_spent: 1, .. }
        ));
        assert_eq!(keys, 0);
        assert!(matches!(
            hub.interact_station(SanctuaryHubStationKind::GoldenChest, false, &mut cash, &mut keys, 8),
            SanctuaryHubInteractionOutcome::GoldenChestDenied { .. }
        ));
        assert_eq!(hub.golden_chest_opens(), 2);

        // 3. Moxxi Tip Jar uses cooked $100/$1000 costs and fires cooked $10,000/$12,000 milestones once.
        let t1 = hub.tip_moxxi(false, &mut cash);
        assert!(t1.accepted && t1.amount_paid == MOXXI_TIP_PRIMARY_AMOUNT);
        assert!(!t1.reached_primary_milestone);
        for _ in 0..9 {
            let t = hub.tip_moxxi(true, &mut cash);
            assert!(t.accepted && !t.reached_primary_milestone);
        }
        // Cumulative = 9100 -> next $1000 reaches 10100 (primary milestone!).
        let t_primary = hub.tip_moxxi(true, &mut cash);
        assert!(t_primary.reached_primary_milestone);
        assert!(!t_primary.reached_secondary_milestone);
        // Next $1000 -> 11100, then $1000 -> 12100 (secondary milestone!).
        assert!(!hub.tip_moxxi(true, &mut cash).reached_secondary_milestone);
        let t_secondary = hub.tip_moxxi(true, &mut cash);
        assert!(!t_secondary.reached_primary_milestone);
        assert!(t_secondary.reached_secondary_milestone);

        // 4. Slot Machine uses cooked $463 base cost at Sanctuary L8 and produces deterministic rolls.
        assert_eq!(
            SanctuaryHubDirector::slot_machine_cost_for_level(8),
            SLOT_MACHINE_BASE_COST
        );
        let spin = hub.spin_slot_machine(&mut cash, 8);
        assert!(spin.accepted && spin.cost_paid == SLOT_MACHINE_BASE_COST);
        assert_eq!(hub.slot_machine_spins(), 1);

        // 5. Ambient prompt & NPC mission-giver routing for Marcus vs Roland.
        let mut runner = CampaignMissionRunner::new();
        let prompt_marcus = hub
            .nearest_prompt([0.0, 400.0, 0.0], Rotator::default(), Some(&runner), None)
            .expect("Marcus prompt in range");
        assert_eq!(
            prompt_marcus.target,
            SanctuaryHubTarget::Npc(SanctuaryHubNpcKind::Marcus)
        );
        assert!(prompt_marcus.primary_prompt.contains("Accept Mission"));
        // Interacting with Marcus accepts `rock_paper_genocide_fire` via CampaignMissionRunner.
        assert!(matches!(
            hub.interact_npc(SanctuaryHubNpcKind::Marcus, Some(&mut runner), None),
            SanctuaryHubInteractionOutcome::NpcMissionAccepted {
                npc: SanctuaryHubNpcKind::Marcus,
                ..
            }
        ));
        // Interacting with Roland (no available Sanctuary mission in default runner) emits neutral greeting.
        assert!(matches!(
            hub.interact_npc(SanctuaryHubNpcKind::Roland, Some(&mut runner), None),
            SanctuaryHubInteractionOutcome::NpcGreeting {
                npc: SanctuaryHubNpcKind::Roland,
                ammo_refill: None,
                ..
            }
        ));
        // Landmarks emitted for usable hub stations.
        assert!(!hub.map_landmarks().is_empty());
    }
