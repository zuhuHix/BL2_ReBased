    use super::*;

    #[test]
    fn maya_kill_skills_order_deterministically_dedup_clamp_and_cap_at_five() {
        let raw = vec![
            MayaKillSkillBuff::new(MayaKillSkillKind::BlightPhoenix, 4.0, 7.0),
            MayaKillSkillBuff::new(MayaKillSkillKind::Wreck, 6.0, 6.0),
            MayaKillSkillBuff::new(MayaKillSkillKind::Accelerate, 2.5, 5.0),
            MayaKillSkillBuff::new(MayaKillSkillKind::Inertia, f32::NAN, 7.0),
            MayaKillSkillBuff::new(MayaKillSkillKind::Inertia, 3.5, 7.0).with_stacks(2),
            MayaKillSkillBuff::new(MayaKillSkillKind::Fleet, 99.0, 5.0),
            MayaKillSkillBuff::new(MayaKillSkillKind::Elated, 0.0, 5.0), // expired
            MayaKillSkillBuff::new(MayaKillSkillKind::LifeTap, 5.0, 7.0),
            MayaKillSkillBuff::new(MayaKillSkillKind::KineticReflection, 3.0, 7.0),
        ];

        let slots = format_maya_buff_slots(&raw);
        assert_eq!(slots.len(), MAX_HUD_SKILL_BUFF_SLOTS);
        let labels: Vec<&str> = slots.iter().map(|s| s.label.as_str()).collect();
        // Motion -> Harmony deterministic order, capped to first 5 active entries.
        assert_eq!(
            labels,
            vec!["Accelerate", "Fleet", "Inertia", "Kinetic Reflection", "Wreck"]
        );
        assert!((slots[0].clamped_remaining_frac() - 0.5).abs() < 1e-5);
        assert!((slots[1].clamped_remaining_frac() - 1.0).abs() < 1e-5);
        assert_eq!(slots[2].stacks, 2);
        assert!((slots[2].clamped_remaining_frac() - 0.5).abs() < 1e-5);
        assert!(!slots[0].is_debuff);
    }

    #[test]
    fn maya_kill_skill_tracker_ticks_and_evicts_expired_buffs() {
        let mut tracker = MayaKillSkillTracker::new();
        tracker.activate(MayaKillSkillKind::LifeTap, 2.0, 0);
        tracker.activate(MayaKillSkillKind::Wreck, 5.0, 1);
        tracker.activate(MayaKillSkillKind::Fleet, f32::NAN, 0); // ignored cleanly

        assert_eq!(tracker.active_entries().len(), 2);
        tracker.tick(f32::NAN); // ignored cleanly
        tracker.tick(-1.0); // ignored cleanly
        tracker.tick(2.5);

        let slots = tracker.to_hud_buff_slots();
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].label, "Wreck");
        assert!((slots[0].clamped_remaining_frac() - 0.5).abs() < 1e-5);
    }

    #[test]
    fn enemy_elemental_badges_respect_priority_and_sanitize_nan() {
        let badges = vec![
            EnemyElementalStatusBadge::new(EnemyElementalStatusKind::Burning, 0.8),
            EnemyElementalStatusBadge::new(EnemyElementalStatusKind::Electrocuted, 0.5),
            EnemyElementalStatusBadge::new(EnemyElementalStatusKind::Corroding, 0.6),
            EnemyElementalStatusBadge::new(EnemyElementalStatusKind::Slagged, 0.9),
            EnemyElementalStatusBadge::new(EnemyElementalStatusKind::Burning, f32::NAN),
        ];

        let ordered = ordered_enemy_elemental_badges(&badges);
        let kinds: Vec<EnemyElementalStatusKind> = ordered.iter().map(|b| b.kind).collect();
        assert_eq!(
            kinds,
            vec![
                EnemyElementalStatusKind::Slagged,
                EnemyElementalStatusKind::Corroding,
                EnemyElementalStatusKind::Electrocuted,
                EnemyElementalStatusKind::Burning,
            ]
        );
        assert_eq!(
            primary_enemy_elemental_badge(&badges).map(|b| b.kind),
            Some(EnemyElementalStatusKind::Slagged)
        );
        let html = format_enemy_elemental_badge_html(&badges).expect("non-empty html");
        assert!(html.contains("SLAGGED"));
        assert!(html.contains("CORRODING"));
        assert!(html.contains("ELECTROCUTED"));
        assert!(html.contains("BURNING"));
        assert!(html.find("SLAGGED").unwrap() < html.find("BURNING").unwrap());
    }

    #[test]
    fn toast_queue_bounds_capacity_prioritizes_level_up_and_fades_out_cleanly() {
        let mut queue = HudToastQueue::with_capacity(3);
        let id1 = queue.push_eridium(4).expect("first toast active");
        let _id2 = queue.push_eridium(2).expect("second toast queued");
        let _id3 = queue.push_challenge_completed("Synthetic Shot", Some("Rank 1")).expect("third queued");
        assert_eq!(queue.total_len(), 3);

        // Capacity is full (active + 2 queued): Level-Up evicts lowest-priority queued Eridium toast.
        let id_lvl = queue.push_level_up(9).expect("level-up accepted");
        assert_eq!(queue.total_len(), 3);
        assert_eq!(queue.active().unwrap().id, id1);

        // Verify fade-out alpha curve on active Eridium toast (2.2s duration, 0.35s fade).
        queue.tick(1.0);
        assert!((queue.active().unwrap().alpha() - 1.0).abs() < 1e-5);
        queue.tick(1.025); // remaining = 0.175s = half of 0.35s fade
        let mid_alpha = queue.active().unwrap().alpha();
        assert!((mid_alpha - 0.5).abs() < 0.02, "expected ~0.5 fade alpha, got {mid_alpha}");

        // Expire first toast -> Level-Up promotes ahead of Challenge Completed.
        queue.tick(0.5);
        let active = queue.active().expect("level-up promoted");
        assert_eq!(active.id, id_lvl);
        assert_eq!(active.kind, HudToastKind::LevelUp);
        assert_eq!(active.format_plain_text(), "LEVEL UP! - LEVEL 9");

        // Push Area Discovery and check HTML escaping + NaN tick safety.
        queue.push_area_discovery("Synthetic <Outpost>");
        queue.tick(f32::NAN);
        queue.tick(4.1);
        let disc = queue.active().expect("area discovery promoted ahead of challenge");
        assert_eq!(disc.kind, HudToastKind::AreaDiscovery);
        assert!(disc.format_html().contains("Synthetic &lt;Outpost&gt;"));
    }

    #[test]
    fn health_bootup_24fps_survives_early_inactive_no_frame0_flash_and_resets_on_unboot() {
        assert_eq!(HudBootupModule::Health.duration_sec(), 15.35);
        assert_eq!(HudBootupModule::Health.scaled_duration_sec(), 12.39);
        assert_eq!(HudBootupModule::Weapon.duration_sec(), 4.8);
        assert_eq!(HudBootupModule::Grenade.duration_sec(), 5.3);
        assert_eq!(HudBootupModule::Skills.duration_sec(), 4.7);
        assert_eq!(HudBootupModule::Shield.duration_sec(), 4.6);
        assert_eq!(HudBootupModule::Objective.duration_sec(), 5.1);

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        // Start pre-ECHO (`hud_booted == false`).
        let mut state = Bl2HudState::default().with_hud_booted(false);
        state.show_minimap = true;
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        assert!(!driver.is_hud_bootup_playing());
        assert!(!driver.is_health_bootup_playing());

        // Handover tick: `hud_booted` flips `false -> true` simultaneously with `HudBootupModule::Health`.
        // Frame 0 MUST NOT flash `health`, `xpbar`, `levelClassMod`, `crosshairs`, or `minimapEcho.minimap`!
        state.hud_booted = true;
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert!(driver.is_hud_bootup_playing());
        assert!(driver.is_health_bootup_playing());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(true)
        );
        for clip in [
            "p1.health._visible",
            "p1.xpbar._visible",
            "p1.levelClassMod._visible",
            "p1.crosshairs._visible",
            "p1.minimapEcho.minimap._visible",
        ] {
            assert_eq!(
                player.get_variable(handle, clip).unwrap(),
                AsValue::Bool(false),
                "{clip} must stay hidden on Frame 0 of Health bootup (no 1-frame chrome pop)"
            );
        }

        // Mid-bootup: caller drops `hud_bootup` early (sim/UI timer drift) AND toggles `show_minimap`
        // while `hud_booted` stays `true`. `p1.init` MUST stay playing and MUST NOT force minimap visible!
        state.hud_bootup = None;
        state.show_minimap = false;
        assert!(driver.sync_after_advance(&mut player, &state, 12.5).unwrap());
        state.show_minimap = true;
        assert!(driver.sync_after_advance(&mut player, &state, 2.0).unwrap());
        assert!(
            driver.is_health_bootup_playing(),
            "unscaled 24 fps Health bootup must survive past 14.5 s toward 15.35 s ceiling"
        );
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap._visible")
                .unwrap(),
            AsValue::Bool(false),
            "sync_state must not force minimap._visible = true while Health bootup is playing"
        );

        // Crossing 15.35 s (+1.2 s -> 15.7 s): `p1.init` completes and restores all HUD modules cleanly.
        assert!(driver.sync_after_advance(&mut player, &state, 1.2).unwrap());
        assert!(!driver.is_hud_bootup_playing());
        assert!(!driver.is_health_bootup_playing());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(false)
        );
        for clip in [
            "p1.health._visible",
            "p1.xpbar._visible",
            "p1.levelClassMod._visible",
            "p1.crosshairs._visible",
            "p1.minimapEcho.minimap._visible",
        ] {
            assert_eq!(
                player.get_variable(handle, clip).unwrap(),
                AsValue::Bool(true),
                "{clip} must restore cleanly once Health bootup finishes"
            );
        }

        // Lifecycle hygiene: `hud_booted` turning `true -> false` resets `played_init_frames`
        // so a reused driver on New Game can replay `HudBootupModule::Health` cleanly!
        state.hud_booted = false;
        assert!(driver.sync_after_advance(&mut player, &state, 0.1).unwrap());
        state.hud_booted = true;
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 2));
        assert!(driver.sync_after_advance(&mut player, &state, 0.3).unwrap());
        assert!(
            driver.is_health_bootup_playing(),
            "reset_played_init_frames on hud_booted true->false must allow Health bootup replay"
        );
    }

    /// Builds a minimal synthetic SWF with real `MovieClip`s for `p1.minimapEcho.echo`, `p1.xpbar`,
    /// `p1.xpbar.flash`, and `p1.init` (including `titleText.text`, `instance42` corner bracket,
    /// `instance43` lower module icon box, and writable `_currentframe` mock) to test W7-2 fixes.
    fn build_w7_2_synthetic_hud_swf() -> Vec<u8> {
        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_RETURN: u8 = 0x3E;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
        const OP_PUSH: u8 = 0x96;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;

        struct MiniAsm(Vec<u8>);
        impl MiniAsm {
            fn new() -> Self {
                Self(Vec::new())
            }
            fn op(&mut self, c: u8) {
                self.0.push(c);
            }
            fn push_str(&mut self, s: &str) {
                let mut p = Vec::with_capacity(s.len() + 2);
                p.push(0);
                p.extend_from_slice(s.as_bytes());
                p.push(0);
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn push_i32(&mut self, v: i32) {
                let mut p = [0u8; 5];
                p[0] = 7;
                p[1..5].copy_from_slice(&v.to_le_bytes());
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&5u16.to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn push_bool(&mut self, b: bool) {
                let p = [5u8, u8::from(b)];
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&2u16.to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn create_mc(&mut self, parent: &[&str], name: &str, depth: i32) {
                self.push_i32(depth);
                self.push_str(name);
                self.push_i32(2);
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in parent {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str("createEmptyMovieClip");
                self.op(OP_CALL_METHOD);
                self.op(OP_POP);
            }
            fn init_obj(&mut self, parent: &[&str], name: &str) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in parent {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(name);
                self.push_i32(0);
                self.op(OP_INIT_OBJECT);
                self.op(OP_SET_MEMBER);
            }
            fn set_num(&mut self, path: &[&str], prop: &str, val: i32) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(prop);
                self.push_i32(val);
                self.op(OP_SET_MEMBER);
            }
            fn set_bool(&mut self, path: &[&str], prop: &str, val: bool) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(prop);
                self.push_bool(val);
                self.op(OP_SET_MEMBER);
            }
            fn define_fn(&mut self, params: &[&str], body: &[u8]) {
                let mut p = Vec::new();
                p.push(0);
                p.extend_from_slice(&(params.len() as u16).to_le_bytes());
                for name in params {
                    p.extend_from_slice(name.as_bytes());
                    p.push(0);
                }
                p.extend_from_slice(&(body.len() as u16).to_le_bytes());
                self.0.push(OP_DEFINE_FUNCTION);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
                self.0.extend_from_slice(body);
            }
            fn attach_recorder(&mut self, path: &[&str], method_name: &str, field_name: &str) {
                let mut body = MiniAsm::new();
                body.push_str("this");
                body.op(OP_GET_VAR);
                body.push_str(field_name);
                body.push_str("arg");
                body.op(OP_GET_VAR);
                body.op(OP_SET_MEMBER);
                body.op(OP_RETURN);

                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(method_name);
                self.define_fn(&["arg"], &body.0);
                self.op(OP_SET_MEMBER);
            }
        }

        let mut a = MiniAsm::new();
        a.create_mc(&[], "p1", 1);
        for clip in ["health", "shield", "bullets", "levelClassMod", "triggeredSkills", "character", "grenades", "crosshairs"] {
            a.init_obj(&["p1"], clip);
        }

        // `p1.xpbar` + `p1.xpbar.flash` with `gotoAndPlay` recorder.
        a.init_obj(&["p1"], "xpbar");
        a.attach_recorder(&["p1", "xpbar"], "gotoAndStop", "stopFrame");
        a.init_obj(&["p1", "xpbar"], "flash");
        a.attach_recorder(&["p1", "xpbar", "flash"], "gotoAndPlay", "playFrame");

        // `p1.minimapEcho` + real `MovieClip` `echo` so `echo.createEmptyMovieClip("__ow_angel_holo", ...)` works.
        a.create_mc(&["p1"], "minimapEcho", 10);
        a.init_obj(&["p1", "minimapEcho"], "minimap");
        a.create_mc(&["p1", "minimapEcho"], "echo", 20);
        a.attach_recorder(&["p1", "minimapEcho", "echo"], "gotoAndPlay", "playFrame");
        a.attach_recorder(&["p1", "minimapEcho", "echo"], "gotoAndStop", "stopFrame");
        a.init_obj(&["p1", "minimapEcho", "echo"], "name");
        a.set_num(&["p1", "minimapEcho", "echo", "name"], "_y", 112);
        a.set_num(&["p1", "minimapEcho", "echo", "name"], "_height", 24);
        a.init_obj(&["p1", "minimapEcho", "echo"], "avatar");
        a.set_bool(&["p1", "minimapEcho", "echo", "avatar"], "_visible", true);
        a.init_obj(&["p1", "minimapEcho", "echo", "avatar"], "avatars");
        a.attach_recorder(
            &["p1", "minimapEcho", "echo", "avatar", "avatars"],
            "loadMovie",
            "loadedUrl",
        );
        a.init_obj(&["p1", "minimapEcho", "echo"], "background");
        a.attach_recorder(
            &["p1", "minimapEcho", "echo", "background"],
            "gotoAndStop",
            "stopFrame",
        );

        // `p1.init` mock object with `titleText.text`, corner bracket `instance42`, and F78/F172-style
        // lower module box `instance43` (nested `instance99`), plus writable `_currentframe`.
        a.init_obj(&["p1"], "init");
        a.attach_recorder(&["p1", "init"], "gotoAndPlay", "playFrame");
        a.attach_recorder(&["p1", "init"], "gotoAndStop", "stopFrame");
        a.set_num(&["p1", "init"], "_currentframe", 1);
        a.init_obj(&["p1", "init"], "titleText");
        a.init_obj(&["p1", "init", "titleText"], "text");

        a.init_obj(&["p1", "init"], "instance42");
        a.set_num(&["p1", "init", "instance42"], "_x", 530);
        a.set_num(&["p1", "init", "instance42"], "_y", -22);
        a.set_num(&["p1", "init", "instance42"], "_width", 6);
        a.set_num(&["p1", "init", "instance42"], "_height", 6);
        a.set_num(&["p1", "init", "instance42"], "_totalframes", 48);
        a.set_bool(&["p1", "init", "instance42"], "_visible", true);
        a.attach_recorder(&["p1", "init", "instance42"], "gotoAndStop", "stopFrame");

        a.init_obj(&["p1", "init"], "instance43");
        a.set_num(&["p1", "init", "instance43"], "_x", 430);
        a.set_num(&["p1", "init", "instance43"], "_y", -48);
        a.set_num(&["p1", "init", "instance43"], "_width", 206);
        a.set_num(&["p1", "init", "instance43"], "_height", 49);
        a.set_num(&["p1", "init", "instance43"], "_totalframes", 49);
        a.set_bool(&["p1", "init", "instance43"], "_visible", true);
        a.init_obj(&["p1", "init", "instance43"], "instance99");
        a.attach_recorder(&["p1", "init", "instance43"], "gotoAndStop", "stopFrame");

        a.op(OP_END);

        let mut tags = Vec::new();
        // SetBackgroundColor (tag 9)
        tags.extend_from_slice(&((9u16 << 6) | 3).to_le_bytes());
        tags.extend_from_slice(&[0u8, 0, 0]);
        // DoAction (tag 12)
        tags.extend_from_slice(&((12u16 << 6) | 0x3F).to_le_bytes());
        tags.extend_from_slice(&(a.0.len() as u32).to_le_bytes());
        tags.extend_from_slice(&a.0);
        // ShowFrame (tag 1) + End (tag 0)
        tags.extend_from_slice(&(1u16 << 6).to_le_bytes());
        tags.extend_from_slice(&0u16.to_le_bytes());

        let mut body = Vec::new();
        body.push(0x00); // minimal 0-bit RECT
        body.extend_from_slice(&((24u16) << 8).to_le_bytes()); // 24 fps
        body.extend_from_slice(&1u16.to_le_bytes()); // 1 frame
        body.extend_from_slice(&tags);

        let total_len = (8 + body.len()) as u32;
        let mut swf = Vec::with_capacity(total_len as usize);
        swf.extend_from_slice(b"FWS");
        swf.push(8);
        swf.extend_from_slice(&total_len.to_le_bytes());
        swf.extend_from_slice(&body);
        swf
    }

    #[test]
    fn w7_2_p1_init_health_bootup_preserves_module_graphics_guards_frame1_handles_f368_and_seeds_title() {
        // Root Cause A pure classifier: Health preserves lower module icon boxes (Sprite 890/895)
        // while still suppressing tiny square corner brackets (Sprite 891); single-module bootups
        // suppress both.
        assert!(is_p1_init_stray_bracket_clip_for_module(
            HudBootupModule::Health,
            529.55,
            -21.9,
            4.45,
            4.45,
            Some(48.0),
            false,
        ));
        assert!(!is_p1_init_stray_bracket_clip_for_module(
            HudBootupModule::Health,
            429.05,
            -48.85,
            206.85,
            49.1,
            Some(49.0),
            true,
        ));
        assert!(is_p1_init_stray_bracket_clip_for_module(
            HudBootupModule::Weapon,
            429.05,
            -48.85,
            206.85,
            49.1,
            Some(49.0),
            true,
        ));

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD_w7_2_bootup.swf",
                build_w7_2_synthetic_hud_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default().with_hud_booted(false);
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());

        // Start Health bootup:
        // - Root Cause C: Frame 0 immediately seeds `p1.init.titleText.text.text = "BOOT SEQUENCE INITIATED"`.
        // - Root Cause A: `instance42` (corner bracket) is hidden, `instance43` (F78/F172 box) stays visible!
        state.hud_booted = true;
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.init.titleText.text.text")
                .unwrap(),
            AsValue::String("BOOT SEQUENCE INITIATED".to_string()),
            "Root Cause C: Frame 0 must immediately show BOOT SEQUENCE INITIATED"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.instance42._visible")
                .unwrap(),
            AsValue::Bool(false),
            "Root Cause A: corner brackets must still be suppressed during Health bootup"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.instance43._visible")
                .unwrap(),
            AsValue::Bool(true),
            "Root Cause A: Health/XP module graphics (Sprite 890/895) must remain visible during Health bootup"
        );

        // Root Cause B (low-FPS frame-1 guard): `_currentframe` stays at 1.0 past 0.5 s -> MUST NOT abort!
        assert!(driver.sync_after_advance(&mut player, &state, 0.8).unwrap());
        assert!(
            driver.is_health_bootup_playing(),
            "Root Cause B: must not abort Health bootup when _currentframe has not stepped past 1 yet"
        );
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(true)
        );

        // Step past frame 1 (`_currentframe = 78`), latching `bootup_saw_frame_gt_1`, then hit F368 `"none "`:
        player
            .set_variable(handle, "p1.init._currentframe", AsValue::Number(78.0))
            .unwrap();
        assert!(driver.sync_after_advance(&mut player, &state, 0.1).unwrap());
        assert!(driver.is_health_bootup_playing());

        player
            .set_variable(handle, "p1.init._currentframe", AsValue::Number(368.0))
            .unwrap();
        assert!(driver.sync_after_advance(&mut player, &state, 0.1).unwrap());
        assert!(
            !driver.is_health_bootup_playing(),
            "Root Cause B: Health bootup must auto-dismiss cleanly at trailing F368"
        );
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.init.stopFrame").unwrap(),
            AsValue::String("none".to_string())
        );

        // Also verify latched `returned_to_none` on a fresh bootup (after reset): once frame >= 2
        // is seen and then returns to 1.0, `p1.init` dismisses cleanly.
        driver.reset_played_init_frames();
        player
            .set_variable(handle, "p1.init._currentframe", AsValue::Number(1.0))
            .unwrap();
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 2));
        assert!(driver.sync_after_advance(&mut player, &state, 0.3).unwrap());
        assert!(driver.is_health_bootup_playing());
        player
            .set_variable(handle, "p1.init._currentframe", AsValue::Number(12.0))
            .unwrap();
        assert!(driver.sync_after_advance(&mut player, &state, 0.1).unwrap());
        assert!(driver.is_health_bootup_playing());
        player
            .set_variable(handle, "p1.init._currentframe", AsValue::Number(1.0))
            .unwrap();
        assert!(driver.sync_after_advance(&mut player, &state, 0.1).unwrap());
        assert!(
            !driver.is_health_bootup_playing(),
            "latched returned_to_none must dismiss once frame >= 2 was seen and returns to 1"
        );
    }

    #[test]
    fn w7_2_angel_echo_hologram_draws_clear_of_nameplate_pulses_static_and_hides_immediately() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD_w7_2_angel.swf",
                build_w7_2_synthetic_hud_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        // Explicitly opt into legacy procedural stand-in mode to verify backwards compatibility.
        driver.set_use_screen_space_vog_overlay(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());

        // Enter Angel ECHO call with `static_interference: false`:
        // - `__ow_angel_holo` is created and visible inside the portrait window, clear of `echo.name` (`_y = 112`).
        // - `avatar` is hidden so the blank generic green waveform does not bleed behind Angel.
        // - Brief static interference pulses on entry (`"static"`), then clears back to frame `1`.
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Angel".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.__ow_angel_holo._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.avatar._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.background.stopFrame")
                .unwrap(),
            AsValue::String("static".to_string()),
            "Angel entry must briefly trigger ECHO static interference"
        );
        assert!(driver.is_angel_entry_static_active());
        assert!(driver.has_active_transient_animation());

        let holo_bounds = player
            .get_bounds(handle, "p1.minimapEcho.echo.__ow_angel_holo")
            .unwrap()
            .expect("Angel hologram clip must have drawn vector bounds");
        assert!(
            holo_bounds.x_max > holo_bounds.x_min + 20.0
                && holo_bounds.y_max > holo_bounds.y_min + 20.0,
            "Angel hologram must draw visible geometry, got {holo_bounds:?}"
        );
        assert!(
            holo_bounds.y_max <= 112.0,
            "Angel hologram bottom ({:?}) must stay clear above echo.name (_y = 112.0)",
            holo_bounds.y_max
        );

        // After brief entry static window elapses, background settles cleanly back to frame 1.
        assert!(driver.sync_after_advance(&mut player, &state, 0.40).unwrap());
        assert!(!driver.is_angel_entry_static_active());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.background.stopFrame")
                .unwrap(),
            AsValue::Number(1.0)
        );

        // Switching to another caller immediately hides `__ow_angel_holo` and restores `avatar`.
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Claptrap".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.__ow_angel_holo._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.avatar._visible")
                .unwrap(),
            AsValue::Bool(true)
        );

        // Re-enter Angel (case-insensitive) and close ECHO -> `__ow_angel_holo` hides immediately!
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "ANGEL".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.__ow_angel_holo._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "ANGEL".to_string(),
            portrait_url: None,
            static_interference: false,
            active: false,
        });
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.__ow_angel_holo._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
    }

    #[test]
    fn w7_2_native_xp_popups_render_willow_compact_above_xpbar_and_xp_gain_flashes_xpbar() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD_w7_2_xp.swf",
                build_w7_2_synthetic_hud_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        state.xp_fraction = 0.25;
        assert!(state.xp_popups.is_empty());
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "__ow_xp_popups._visible").unwrap(),
            AsValue::Undefined,
            "idle HUD with no XP popups must not allocate __ow_xp_popups"
        );
        assert_eq!(
            player.get_variable(handle, "p1.xpbar.flash.playFrame").unwrap(),
            AsValue::Undefined,
            "initial XP baseline must not flash p1.xpbar.flash"
        );

        // Increase XP and push popups (including invalid + >4 entries to test cap & sanitization).
        state.xp_fraction = 0.42;
        state.xp_popups = vec![
            (0, 0.1),          // invalid amount
            (150, 0.0),        // slot 0: newest, y = 636, alpha = 100
            (80, 0.5),         // slot 1: older, stacked cleanly above
            (40, f32::NAN),    // invalid age
            (25, 0.85),        // slot 2: fading
            (15, 0.90),        // slot 3: 4th valid slot
            (999, 0.2),        // capped out beyond HUD_MAX_XP_POPUPS (4)
        ];
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());

        // XP increase triggered `p1.xpbar.flash.gotoAndPlay("go")` + transient animation guard.
        assert_eq!(
            player.get_variable(handle, "p1.xpbar.flash.playFrame").unwrap(),
            AsValue::String("go".to_string())
        );
        assert!(driver.has_active_transient_animation());

        // Verify `_root.__ow_xp_popups` fallback (synthetic SWF without native `p1.xp`) renders
        // live-matched `$WillowBody` `"<N>xp"` (white + crisp black shadow, zero `+`, zero space,
        // zero background box) following the live `p1.xp` downward-drop trajectory (`y = 384 -> 618`).
        assert_eq!(
            player.get_variable(handle, "__ow_xp_popups._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "__ow_xp_popups.slot0.fg.background")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "__ow_xp_popups.slot0.fg.border")
                .unwrap(),
            AsValue::Bool(false)
        );
        let fg_html = match player
            .get_variable(handle, "__ow_xp_popups.slot0.fg.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected fg.htmlText String, got {other:?}"),
        };
        assert!(fg_html.contains("$WillowBody"), "got {fg_html}");
        assert!(fg_html.contains("#FFFFFF"), "got {fg_html}");
        assert!(fg_html.contains("150xp"), "got {fg_html}");
        assert!(!fg_html.contains("+150"), "live BL2 XP omits '+' prefix, got {fg_html}");
        let shadow_html = match player
            .get_variable(handle, "__ow_xp_popups.slot0.shadow.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected shadow.htmlText String, got {other:?}"),
        };
        assert!(shadow_html.contains("#000000"), "got {shadow_html}");
        assert!(shadow_html.contains("150xp"), "got {shadow_html}");

        // Live `p1.xp` hold & downward-drop positions (`y = 384` during `t <= 0.50`, drops to
        // `y = 618` across `0.50..=0.86`, fades smoothly across `0.86..=1.0`).
        let y0 = match player.get_variable(handle, "__ow_xp_popups.slot0._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for slot0._y, got {other:?}"),
        };
        assert!((y0 - 384.0).abs() < 0.2, "age=0 must hold at y=384, got {y0:?}");
        let a3 = match player.get_variable(handle, "__ow_xp_popups.slot3._alpha").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for slot3._alpha, got {other:?}"),
        };
        assert!(a3 > 0.0 && a3 < 85.0, "age=0.90 must fade smoothly, got {a3:?}");

        // Unchanged popup frame diff-skips (0 extra AVM1 calls).
        let calls_before = driver.avm_calls_total();
        assert!(driver.sync_after_advance(&mut player, &state, 0.0).unwrap());
        assert_eq!(driver.avm_calls_total(), calls_before);

        // Single popup aging to 0.75 drops mid-way toward XP bar (`y > 460`), and at 0.95 lands
        // near `y = 618` with low alpha.
        state.xp_popups = vec![(150, 0.75)];
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        let y_mid = match player.get_variable(handle, "__ow_xp_popups.slot0._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for slot0._y, got {other:?}"),
        };
        assert!(
            y_mid > 450.0 && y_mid < 600.0,
            "age=0.75 must swoop downward toward XP bar, got {y_mid:?}"
        );
        state.xp_popups = vec![(150, 0.95)];
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        let y_end = match player.get_variable(handle, "__ow_xp_popups.slot0._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for slot0._y, got {other:?}"),
        };
        assert!(
            (y_end - 618.0).abs() < 0.5,
            "age=0.95 must arrive at XP bar y=618, got {y_end:?}"
        );
        assert_eq!(
            player.get_variable(handle, "__ow_xp_popups.slot1._visible").unwrap(),
            AsValue::Bool(false)
        );

        // Clearing popups hides `_root.__ow_xp_popups` cleanly.
        state.xp_popups.clear();
        assert!(driver.sync_after_advance(&mut player, &state, 1.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "__ow_xp_popups._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert!(!driver.has_active_transient_animation());
    }

    #[test]
    fn p5_11_native_p1_xp_callout_formats_lowercase_xp_and_triggers_zero_churn() {
        assert_eq!(format_xp_gain_text(250), "250xp");
        assert_eq!(format_xp_gain_text(1), "1xp");

        // Build synthetic SWF with native `p1.xp.xp.xp` + `p1.xpbar.flash` + `p1.crosshairs.outer`.
        let mut swf_base = build_w7_2_synthetic_hud_swf();
        // Inject `p1.xp` + `p1.crosshairs.outer` cleanly via a dedicated synthetic SWF.
        let _ = &mut swf_base;
        let swf = {
            const OP_END: u8 = 0x00;
            const OP_GET_VAR: u8 = 0x1C;
            const OP_RETURN: u8 = 0x3E;
            const OP_INIT_OBJECT: u8 = 0x43;
            const OP_GET_MEMBER: u8 = 0x4E;
            const OP_SET_MEMBER: u8 = 0x4F;
            const OP_CALL_METHOD: u8 = 0x52;
            const OP_PUSH: u8 = 0x96;
            const OP_DEFINE_FUNCTION: u8 = 0x9B;

            struct A(Vec<u8>);
            impl A {
                fn op(&mut self, c: u8) {
                    self.0.push(c);
                }
                fn push_str(&mut self, s: &str) {
                    let mut p = Vec::with_capacity(s.len() + 2);
                    p.push(0);
                    p.extend_from_slice(s.as_bytes());
                    p.push(0);
                    self.0.push(OP_PUSH);
                    self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                    self.0.extend_from_slice(&p);
                }
                fn push_i32(&mut self, v: i32) {
                    let mut p = [0u8; 5];
                    p[0] = 7;
                    p[1..5].copy_from_slice(&v.to_le_bytes());
                    self.0.push(OP_PUSH);
                    self.0.extend_from_slice(&5u16.to_le_bytes());
                    self.0.extend_from_slice(&p);
                }
                fn create_mc(&mut self, parent: &[&str], name: &str, depth: i32) {
                    self.push_i32(depth);
                    self.push_str(name);
                    self.push_i32(2);
                    self.push_str("_root");
                    self.op(OP_GET_VAR);
                    for seg in parent {
                        self.push_str(seg);
                        self.op(OP_GET_MEMBER);
                    }
                    self.push_str("createEmptyMovieClip");
                    self.op(OP_CALL_METHOD);
                    self.op(0x17);
                }
                fn init_obj(&mut self, parent: &[&str], name: &str) {
                    self.push_str("_root");
                    self.op(OP_GET_VAR);
                    for seg in parent {
                        self.push_str(seg);
                        self.op(OP_GET_MEMBER);
                    }
                    self.push_str(name);
                    self.push_i32(0);
                    self.op(OP_INIT_OBJECT);
                    self.op(OP_SET_MEMBER);
                }
                fn attach_recorder(&mut self, path: &[&str], method: &str, field: &str) {
                    let mut b = A(Vec::new());
                    b.push_str("this");
                    b.op(OP_GET_VAR);
                    b.push_str(field);
                    b.push_str("arg");
                    b.op(OP_GET_VAR);
                    b.op(OP_SET_MEMBER);
                    b.op(OP_RETURN);

                    self.push_str("_root");
                    self.op(OP_GET_VAR);
                    for seg in path {
                        self.push_str(seg);
                        self.op(OP_GET_MEMBER);
                    }
                    self.push_str(method);
                    let mut p = Vec::new();
                    p.push(0);
                    p.extend_from_slice(&1u16.to_le_bytes());
                    p.extend_from_slice(b"arg\0");
                    p.extend_from_slice(&(b.0.len() as u16).to_le_bytes());
                    self.0.push(OP_DEFINE_FUNCTION);
                    self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                    self.0.extend_from_slice(&p);
                    self.0.extend_from_slice(&b.0);
                    self.op(OP_SET_MEMBER);
                }
            }

            let mut a = A(Vec::new());
            a.create_mc(&[], "p1", 1);
            for clip in [
                "health",
                "shield",
                "bullets",
                "levelClassMod",
                "triggeredSkills",
                "character",
                "grenades",
                "MissionNotifications",
            ] {
                a.init_obj(&["p1"], clip);
            }
            a.init_obj(&["p1"], "crosshairs");
            a.init_obj(&["p1", "crosshairs"], "outer");
            a.init_obj(&["p1", "crosshairs", "outer"], "weapon");
            a.attach_recorder(&["p1", "crosshairs", "outer"], "gotoAndStop", "stopFrame");
            a.attach_recorder(&["p1", "crosshairs", "outer", "weapon"], "gotoAndStop", "stopFrame");

            a.init_obj(&["p1"], "xp");
            a.attach_recorder(&["p1", "xp"], "gotoAndPlay", "playFrame");
            a.attach_recorder(&["p1", "xp"], "gotoAndStop", "stopFrame");
            a.init_obj(&["p1", "xp"], "xp");
            a.init_obj(&["p1", "xp", "xp"], "xp");

            a.init_obj(&["p1"], "xpbar");
            a.attach_recorder(&["p1", "xpbar"], "gotoAndStop", "stopFrame");
            a.init_obj(&["p1", "xpbar"], "flash");
            a.attach_recorder(&["p1", "xpbar", "flash"], "gotoAndPlay", "playFrame");

            a.op(OP_END);

            let mut tags = Vec::new();
            tags.extend_from_slice(&((9u16 << 6) | 3).to_le_bytes());
            tags.extend_from_slice(&[0u8, 0, 0]);
            tags.extend_from_slice(&((12u16 << 6) | 0x3F).to_le_bytes());
            tags.extend_from_slice(&(a.0.len() as u32).to_le_bytes());
            tags.extend_from_slice(&a.0);
            tags.extend_from_slice(&(1u16 << 6).to_le_bytes());
            tags.extend_from_slice(&0u16.to_le_bytes());

            let mut body = Vec::new();
            body.push(0x00);
            body.extend_from_slice(&(24u16 << 8).to_le_bytes());
            body.extend_from_slice(&1u16.to_le_bytes());
            body.extend_from_slice(&tags);

            let total_len = (8 + body.len()) as u32;
            let mut out = Vec::with_capacity(total_len as usize);
            out.extend_from_slice(b"FWS");
            out.push(8);
            out.extend_from_slice(&total_len.to_le_bytes());
            out.extend_from_slice(&body);
            out
        };

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD_p5_11_xp_crosshair.swf",
                swf,
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        state.xp_fraction = 0.20;
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.xp.stopFrame").unwrap(),
            AsValue::String("stop".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.xp.xp._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(true)
        );

        // 1. Trigger a 250 XP gain: native `p1.xp` plays `"go"` with live-matched `"250xp"`
        //    in `$WillowBody` size 21 `#FFFFFF`, and NEVER allocates `_root.__ow_xp_popups`.
        state.xp_fraction = 0.35;
        state.xp_popups = vec![(250, 0.0)];
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "__ow_xp_popups._visible").unwrap(),
            AsValue::Undefined,
            "native p1.xp must be used instead of allocating _root.__ow_xp_popups"
        );
        assert_eq!(
            player.get_variable(handle, "p1.xp.playFrame").unwrap(),
            AsValue::String("go".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.xp.xp._visible").unwrap(),
            AsValue::Bool(true)
        );
        let html = match player
            .get_variable(handle, "p1.xp.xp.xp.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected String for p1.xp.xp.xp.htmlText, got {other:?}"),
        };
        assert!(
            html.contains("$WillowBody")
                && html.contains("size=\"21\"")
                && html.contains("#FFFFFF")
                && html.contains("250xp")
                && !html.contains("+250"),
            "native p1.xp htmlText must match live BL2 '250xp', got {html:?}"
        );
        assert!(driver.has_active_transient_animation());

        // Aging the same popup emits ZERO extra AVM1 calls while `p1.xp` animates natively!
        let calls_after_trigger = driver.avm_calls_total();
        state.xp_popups = vec![(250, 0.45)];
        assert!(driver.sync_after_advance(&mut player, &state, 0.5).unwrap());
        assert_eq!(
            driver.avm_calls_total(),
            calls_after_trigger,
            "aging active native p1.xp popup must emit 0 AVM1 calls"
        );

        // 2. Crosshair ADS & sprint visibility (`ORACLE-LIVE-1` `weapon_ads_rig.json`):
        //    `p1.crosshairs._visible` stays `true`, `p1.crosshairs.outer._visible` toggles false at
        //    ADS (`ads_blend >= 0.85`), scoped ADS, or sprint, and restores cleanly on hipfire!
        driver.set_ads_crosshair_state(0.50, false, false);
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(true),
            "partial ADS (< 0.85) keeps outer crosshair visible"
        );

        driver.set_ads_crosshair_state(0.85, false, false);
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs._visible").unwrap(),
            AsValue::Bool(true),
            "live BL2 keeps p1.crosshairs._visible == true during ADS"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(false),
            "full ADS (>= 0.85) must hide p1.crosshairs.outer._visible"
        );

        let calls_ads_idle = driver.avm_calls_total();
        assert!(driver.sync_after_advance(&mut player, &state, 0.0).unwrap());
        assert_eq!(driver.avm_calls_total(), calls_ads_idle);

        // Scoped ADS & sprint both hide `outer`, hipfire restores it cleanly.
        driver.set_ads_crosshair_state(0.0, true, false);
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        driver.set_ads_crosshair_state(0.0, false, true);
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        driver.set_ads_crosshair_state(0.0, false, false);
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
    }

    #[test]
    fn p5_11_vog_callers_keep_minimap_echo_idle_by_default_and_preserve_non_vog_portraits() {
        assert!(is_vog_echo_caller("Angel"));
        assert!(is_vog_echo_caller("  ANGEL "));
        assert!(is_vog_echo_caller("Lilith"));
        assert!(!is_vog_echo_caller("Claptrap"));
        assert!(!is_vog_echo_caller("Sir Hammerlock"));
        assert!(!is_vog_echo_caller("Handsome Jack"));
        assert!(!is_vog_echo_caller("Marcus"));
        assert!(!is_vog_echo_caller("Roland"));

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD_p5_11_vog.swf",
                build_w7_2_synthetic_hud_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        assert!(
            driver.use_screen_space_vog_overlay(),
            "screen-space Part_VoG_Echo suppression must default to true"
        );

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        let calls_idle = driver.avm_calls_total();

        // 1. Angel or Lilith speaking under default `use_screen_space_vog_overlay == true`:
        //    - `p1.minimapEcho.echo` stays completely idle (never plays `"go"`, empty name).
        //    - `__ow_angel_holo` is NEVER allocated or drawn.
        //    - 0 AVM1 calls emitted!
        for vog_name in ["Angel", "ANGEL", "Lilith"] {
            state.echo_caller = Some(EchoCallerHudState {
                caller_name: vog_name.to_string(),
                portrait_url: None,
                static_interference: false,
                active: true,
            });
            assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
            assert_eq!(
                player
                    .get_variable(handle, "p1.minimapEcho.echo.__ow_angel_holo._visible")
                    .unwrap(),
                AsValue::Undefined,
                "{vog_name}: procedural __ow_angel_holo must never be created under VoG overlay"
            );
            assert_eq!(
                player
                    .get_variable(handle, "p1.minimapEcho.echo.playFrame")
                    .unwrap(),
                AsValue::Undefined,
                "{vog_name}: p1.minimapEcho.echo must remain idle on Frame 1"
            );
            assert_eq!(
                driver.avm_calls_total(),
                calls_idle,
                "{vog_name}: VoG suppression must emit 0 AVM1 churn"
            );
        }

        // 2. Non-VoG caller (`Claptrap`) opens `p1.minimapEcho.echo` with authentic Scaleform portrait.
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Claptrap".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.playFrame")
                .unwrap(),
            AsValue::String("go".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.__ow_angel_holo._visible")
                .unwrap(),
            AsValue::Undefined
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.avatar._visible")
                .unwrap(),
            AsValue::Bool(true)
        );

        // 3. Switching from Claptrap directly to Angel cleanly closes `p1.minimapEcho.echo` (`"out"`).
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Angel".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.playFrame")
                .unwrap(),
            AsValue::String("out".to_string())
        );
        assert!(driver.is_echo_closing());
        assert!(driver.sync_after_advance(&mut player, &state, 0.30).unwrap());
        assert!(!driver.is_echo_closing());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
    }

    #[test]
    fn p5_11_health_bootup_completion_tick_restores_crosshair_and_mission_without_stall() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD_p5_11_bootup_complete.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default().with_hud_booted(false);
        state.weapon_out = true;
        state.show_minimap = true;
        state.mission_tracker = Some(MissionTrackerState::new(
            "Synth Mission",
            vec![MissionTrackerLine::new("Reach checkpoint", false, false)],
        ));
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());

        // Start Health bootup on ECHO handover: all HUD bars, mission tracker, and crosshair hidden.
        state.hud_booted = true;
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert!(driver.is_health_bootup_playing());
        for clip in [
            "p1.health._visible",
            "p1.shield._visible",
            "p1.bullets._visible",
            "p1.grenades._visible",
            "p1.xpbar._visible",
            "p1.crosshairs._visible",
            "p1.crosshairs.outer._visible",
            "p1.MissionNotifications._visible",
        ] {
            assert_eq!(
                player.get_variable(handle, clip).unwrap(),
                AsValue::Bool(false),
                "{clip} must stay hidden while Health bootup starts"
            );
        }

        // Complete Health bootup on a single completion tick (`>= 16.0 s`): on THAT VERY SAME TICK,
        // `p1.init` dismisses and `crosshairs`, `crosshairs.outer`, `MissionNotifications` (with
        // populated `Module1`), and every equipped bar restore with zero hidden crosshair!
        assert!(driver.sync_after_advance(&mut player, &state, 16.2).unwrap());
        assert!(!driver.is_health_bootup_playing());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(false)
        );
        for clip in [
            "p1.health._visible",
            "p1.shield._visible",
            "p1.bullets._visible",
            "p1.grenades._visible",
            "p1.xpbar._visible",
            "p1.crosshairs._visible",
            "p1.crosshairs.outer._visible",
            "p1.MissionNotifications._visible",
        ] {
            assert_eq!(
                player.get_variable(handle, clip).unwrap(),
                AsValue::Bool(true),
                "{clip} must be visible immediately on the Health bootup completion tick"
            );
        }
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.stopFrame")
                .unwrap(),
            AsValue::String("NoMovement".to_string()),
            "MissionNotifications Module1 must populate on the exact bootup completion tick"
        );

        // Crosshair ADS / sprint parity (`ORACLE-LIVE-1` `weapon_ads_rig.json`):
        // `p1.crosshairs._visible` stays `true` while `p1.crosshairs.outer._visible` hides cleanly
        // on full ADS (`>= 0.85`), scoped zoom, or sprint, and restores cleanly on hipfire.
        driver.set_ads_crosshair_state(0.95, false, false);
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(false)
        );

        driver.set_ads_crosshair_state(0.0, false, true);
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(false)
        );

        driver.set_ads_crosshair_state(0.0, false, false);
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(true)
        );

        let idle_calls = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            driver.avm_calls_total(),
            idle_calls,
            "idle tick after bootup + hipfire restore must emit zero AVM calls"
        );
    }

    #[test]
    #[ignore = "requires locally converted local/ui/run/UI_HUD/HUD.swf"]
    fn p5_11_real_bl2_hud_xp_bootup_vog_and_crosshair_in_ruffle() {
        let run_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .map(|r| r.join("local").join("ui").join("run"))
            .expect("workspace root");
        let swf_path = run_dir.join("UI_HUD").join("HUD.swf");
        let swf = std::fs::read(&swf_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", swf_path.display()));

        let mut player = RuffleMoviePlayer::new_headless();
        let mut virtual_assets = std::collections::BTreeMap::new();
        for rel in [
            "SharedWillowComponents/SharedWillowComponents.swf",
            "SharedComponents/ConsoleComponents.swf",
            "gfxfontlib.swf",
            "UI_HUD/gfxfontlib.swf",
            "UI_HUD_AAIcons/AA-Siren.swf",
        ] {
            let full = run_dir.join(rel);
            if full.is_file() {
                virtual_assets.insert(rel.to_string(), std::fs::read(&full).unwrap());
            }
        }
        player.register_virtual_assets(virtual_assets).unwrap();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new("UI_HUD/HUD.swf", swf))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default().with_hud_booted(false);
        state.weapon_out = true;
        state.show_minimap = true;
        state.mission_tracker = Some(MissionTrackerState::new(
            "Synth Mission",
            vec![MissionTrackerLine::new("Reach checkpoint", false, false)],
        ));

        // Boot real HUD SWF (`HUD_PREWARM_FRAMES` ticks so `16_9` places `p1`).
        for _ in 0..HUD_PREWARM_FRAMES {
            if driver.tick(&mut player, &state, 1.0 / 24.0).unwrap() {
                break;
            }
        }
        assert!(driver.is_booted(), "real UI_HUD/HUD.swf must boot cleanly");
        assert_eq!(
            player.get_variable(handle, "p1.xp.xp._visible").unwrap(),
            AsValue::Bool(false),
            "p1.xp.xp must start hidden at boot"
        );

        // 1. Real `p1.init` `"health"` bootup on ECHO handover: plays smoothly across frames and
        //    restores crosshair + mission tracker cleanly upon reaching F368 `"none"`.
        state.hud_booted = true;
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        assert!(driver.is_health_bootup_playing());
        let mut max_init_frame = 0.0_f64;
        for _ in 0..420 {
            let _ = driver.tick(&mut player, &state, 1.0 / 24.0).unwrap();
            if let Ok(AsValue::Number(f)) = player.get_variable(handle, "p1.init._currentframe") {
                if f > max_init_frame {
                    max_init_frame = f;
                }
            }
            if !driver.is_health_bootup_playing() {
                break;
            }
        }
        assert!(
            max_init_frame >= 100.0,
            "p1.init health bootup must advance through real subclips (max frame={max_init_frame:?})"
        );
        assert!(
            !driver.is_health_bootup_playing(),
            "p1.init health bootup must complete cleanly"
        );
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications._visible")
                .unwrap(),
            AsValue::Bool(true)
        );

        // 2. Native `p1.xp` trigger: `"250xp"` text, visible mid-flight, downward drop (`_y` grows),
        //    and returns cleanly to idle `"stop"` after F38.
        state.hud_bootup = None;
        state.xp_popups = vec![(250, 0.0)];
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        let mut saw_xp_visible = false;
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        let mut saw_xp_text = String::new();
        for step in 1..=50 {
            if step == 38 {
                state.xp_popups.clear();
            }
            let _ = driver.tick(&mut player, &state, 1.0 / 24.0).unwrap();
            if let Ok(AsValue::Bool(true)) = player.get_variable(handle, "p1.xp.xp._visible") {
                saw_xp_visible = true;
                if let Ok(AsValue::Number(y)) = player.get_variable(handle, "p1.xp.xp._y") {
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
                if saw_xp_text.is_empty()
                    && let Ok(AsValue::String(t)) = player.get_variable(handle, "p1.xp.xp.xp.text")
                {
                    saw_xp_text = t;
                }
            }
        }
        assert!(saw_xp_visible, "real p1.xp.xp must become visible during playback");
        assert_eq!(
            saw_xp_text.trim(),
            "250xp",
            "real p1.xp.xp.xp.text must match live lowercase '250xp'"
        );
        assert!(
            max_y > min_y + 100.0,
            "real p1.xp.xp._y must drop downward toward XP bar (min_y={min_y:?}, max_y={max_y:?})"
        );

        // 3. Angel VoG suppression: default keeps `p1.minimapEcho.echo` idle on frame 1 with zero
        //    `__ow_angel_holo`; non-VoG caller opens `p1.minimapEcho.echo` normally.
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Angel".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo._currentframe")
                .unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "__ow_angel_holo._visible").unwrap(),
            AsValue::Undefined
        );

        // 4. Crosshair ADS hide + hipfire restore on real SWF.
        state.echo_caller = None;
        driver.set_ads_crosshair_state(0.95, false, false);
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        driver.set_ads_crosshair_state(0.0, false, false);
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
    }

    #[test]
    fn w6_10_native_xp_popup_explicitly_hides_and_rewinds_on_expiry() {
        let xp_swf = {
            const OP_END: u8 = 0x00;
            const OP_POP: u8 = 0x17;
            const OP_GET_VAR: u8 = 0x1C;
            const OP_RETURN: u8 = 0x3E;
            const OP_INIT_OBJECT: u8 = 0x43;
            const OP_GET_MEMBER: u8 = 0x4E;
            const OP_SET_MEMBER: u8 = 0x4F;
            const OP_CALL_METHOD: u8 = 0x52;
            const OP_PUSH: u8 = 0x96;
            const OP_DEFINE_FUNCTION: u8 = 0x9B;

            struct A(Vec<u8>);
            impl A {
                fn op(&mut self, c: u8) {
                    self.0.push(c);
                }
                fn push_str(&mut self, s: &str) {
                    let mut p = Vec::with_capacity(s.len() + 2);
                    p.push(0);
                    p.extend_from_slice(s.as_bytes());
                    p.push(0);
                    self.0.push(OP_PUSH);
                    self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                    self.0.extend_from_slice(&p);
                }
                fn push_i32(&mut self, v: i32) {
                    let mut p = [0u8; 5];
                    p[0] = 7;
                    p[1..5].copy_from_slice(&v.to_le_bytes());
                    self.0.push(OP_PUSH);
                    self.0.extend_from_slice(&5u16.to_le_bytes());
                    self.0.extend_from_slice(&p);
                }
                fn init_obj(&mut self, parent: &[&str], name: &str) {
                    self.push_str("_root");
                    self.op(OP_GET_VAR);
                    for seg in parent {
                        self.push_str(seg);
                        self.op(OP_GET_MEMBER);
                    }
                    self.push_str(name);
                    self.push_i32(0);
                    self.op(OP_INIT_OBJECT);
                    self.op(OP_SET_MEMBER);
                }
                fn attach_recorder(&mut self, path: &[&str], method: &str, field: &str) {
                    let mut b = A(Vec::new());
                    b.push_str("this");
                    b.op(OP_GET_VAR);
                    b.push_str(field);
                    b.push_str("arg");
                    b.op(OP_GET_VAR);
                    b.op(OP_SET_MEMBER);
                    b.op(OP_RETURN);

                    self.push_str("_root");
                    self.op(OP_GET_VAR);
                    for seg in path {
                        self.push_str(seg);
                        self.op(OP_GET_MEMBER);
                    }
                    self.push_str(method);
                    let mut p = Vec::new();
                    p.push(0);
                    p.extend_from_slice(&1u16.to_le_bytes());
                    p.extend_from_slice(b"arg\0");
                    p.extend_from_slice(&(b.0.len() as u16).to_le_bytes());
                    self.0.push(OP_DEFINE_FUNCTION);
                    self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                    self.0.extend_from_slice(&p);
                    self.0.extend_from_slice(&b.0);
                    self.op(OP_SET_MEMBER);
                }
            }

            let mut a = A(Vec::new());
            a.push_i32(1);
            a.push_str("p1");
            a.push_i32(2);
            a.push_str("_root");
            a.op(OP_GET_VAR);
            a.push_str("createEmptyMovieClip");
            a.op(OP_CALL_METHOD);
            a.op(OP_POP);

            a.init_obj(&["p1"], "xp");
            a.attach_recorder(&["p1", "xp"], "gotoAndPlay", "playFrame");
            a.attach_recorder(&["p1", "xp"], "gotoAndStop", "stopFrame");
            a.init_obj(&["p1", "xp"], "xp");
            a.init_obj(&["p1", "xp", "xp"], "xp");
            a.op(OP_END);

            let mut tags = Vec::new();
            tags.extend_from_slice(&((9u16 << 6) | 3).to_le_bytes());
            tags.extend_from_slice(&[0u8, 0, 0]);
            tags.extend_from_slice(&((12u16 << 6) | 0x3F).to_le_bytes());
            tags.extend_from_slice(&(a.0.len() as u32).to_le_bytes());
            tags.extend_from_slice(&a.0);
            tags.extend_from_slice(&(1u16 << 6).to_le_bytes());
            tags.extend_from_slice(&0u16.to_le_bytes());

            let mut body = Vec::new();
            body.push(0x00);
            body.extend_from_slice(&(24u16 << 8).to_le_bytes());
            body.extend_from_slice(&1u16.to_le_bytes());
            body.extend_from_slice(&tags);

            let total_len = (8 + body.len()) as u32;
            let mut out = Vec::with_capacity(total_len as usize);
            out.extend_from_slice(b"FWS");
            out.push(8);
            out.extend_from_slice(&total_len.to_le_bytes());
            out.extend_from_slice(&body);
            out
        };

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD_w6_10_xp.swf",
                xp_swf,
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        assert!(
            driver.p1_keys.contains("xp"),
            "synthetic HUD SWF provides mock p1.xp clip"
        );

        // Trigger a 200 XP gain: must show `p1.xp` + `p1.xp.xp` without queuing F1 `"stop"` first.
        state.xp_popups = vec![(200, 0.0)];
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.xp._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.xp.xp._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert!(driver.has_active_transient_animation());

        // Clear popup and step past the animation ceiling (`HUD_NATIVE_XP_POPUP_DURATION_SEC = 2.35 s`):
        // both `p1.xp` and `p1.xp.xp` MUST hide and rewind cleanly to `"stop"` so XP popups can
        // never stick permanently on screen!
        state.xp_popups.clear();
        assert!(driver.sync_after_advance(&mut player, &state, 1.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.xp._visible").unwrap(),
            AsValue::Bool(true),
            "p1.xp stays visible mid-flight while dropping"
        );
        assert!(
            driver
                .sync_after_advance(&mut player, &state, HUD_NATIVE_XP_POPUP_DURATION_SEC)
                .unwrap()
        );
        assert_eq!(
            player.get_variable(handle, "p1.xp._visible").unwrap(),
            AsValue::Bool(false),
            "p1.xp must explicitly hide after expiry so XP popups never stick on screen"
        );
        assert_eq!(
            player.get_variable(handle, "p1.xp.xp._visible").unwrap(),
            AsValue::Bool(false),
            "p1.xp.xp must explicitly hide after expiry"
        );
        assert_eq!(
            player.get_variable(handle, "p1.xp.stopFrame").unwrap(),
            AsValue::String("stop".to_string()),
            "p1.xp must explicitly rewind to 'stop' after expiry"
        );
    }

    #[test]
    #[ignore = "requires local BL2 UI_HUD/HUD.swf + wgpu adapter; verifies real visible p1.init HUD bootup pixels and pure-white dropping + auto-hiding p1.xp pixels"]
    fn w6_10_real_bl2_hud_bootup_and_xp_popup_wgpu_pixels() {
        use crate::executor::block_on;

        let run_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .map(|r| r.join("local").join("ui").join("run"))
            .expect("workspace root");
        let swf_path = run_dir.join("UI_HUD").join("HUD.swf");
        let swf = std::fs::read(&swf_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", swf_path.display()));
        let mut virtual_assets = std::collections::BTreeMap::new();
        for rel in [
            "SharedWillowComponents/SharedWillowComponents.swf",
            "SharedComponents/ConsoleComponents.swf",
            "gfxfontlib.swf",
            "UI_HUD/gfxfontlib.swf",
            "UI_HUD_AAIcons/AA-Siren.swf",
        ] {
            let full = run_dir.join(rel);
            if full.is_file() {
                virtual_assets.insert(rel.to_string(), std::fs::read(&full).unwrap());
            }
        }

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
        })
        .expect("GPU or fallback adapter required");
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ow-host w6-10 hud bootup & xp pixel test"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("request_device must succeed");

        let (w, h) = (1280u32, 720u32);
        let readback = |tex: &wgpu::Texture| -> Vec<u8> {
            let unpadded = w * 4;
            let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let padded = unpadded.div_ceil(align) * align;
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("w6-10 readback"),
                size: u64::from(padded) * u64::from(h),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("w6-10 copy"),
            });
            enc.copy_texture_to_buffer(
                tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit([enc.finish()]);
            let slice = buf.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv().unwrap().unwrap();
            let mapped = slice.get_mapped_range().unwrap();
            let mut rgba = Vec::with_capacity((unpadded * h) as usize);
            for row in 0..h {
                let start = (row * padded) as usize;
                rgba.extend_from_slice(&mapped[start..start + unpadded as usize]);
            }
            drop(mapped);
            buf.unmap();
            rgba
        };
        let region_diff = |a: &[u8], b: &[u8], x0: u32, y0: u32, x1: u32, y1: u32| -> usize {
            let mut n = 0usize;
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = ((y * w + x) * 4) as usize;
                    if a[i..i + 4] != b[i..i + 4] {
                        n += 1;
                    }
                }
            }
            n
        };

        let mut player = RuffleMoviePlayer::new_wgpu(
            instance,
            adapter,
            device.clone(),
            queue.clone(),
            (w, h),
        )
        .expect("new_wgpu");
        player.register_virtual_assets(virtual_assets).unwrap();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new("UI_HUD/HUD.swf", swf))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(true);
        driver.set_gpu_hud_warp(true);

        // 1. Prewarm matching live `WindowedUiLayer` (`Bl2HudState::from_play_snapshots(None, None)`
        //    with `hud_booted = true`), then enter fresh Glacial pre-ECHO (`hud_booted = false`) so
        //    we verify the exact live `true -> false -> true + Health` transition!
        let prewarm_state = Bl2HudState::from_play_snapshots(None, None);
        for _ in 0..HUD_PREWARM_FRAMES {
            driver.tick(&mut player, &prewarm_state, 1.0 / 30.0).unwrap();
        }
        assert!(driver.is_booted(), "real HUD.swf must boot");
        assert!(driver.is_3d_turn_applied(), "3D turn must settle pre-ECHO");

        let mut state = Bl2HudState::default().with_hud_booted(false);
        state.weapon_out = true;
        state.show_minimap = true;
        state.mission_tracker = Some(MissionTrackerState::new(
            "Synth Mission",
            vec![MissionTrackerLine::new("Reach checkpoint", false, false)],
        ));
        for _ in 0..10 {
            let _ = player.advance(handle, 1.0 / 30.0).unwrap();
            let _ = driver
                .sync_after_advance(&mut player, &state, 1.0 / 30.0)
                .unwrap();
        }
        let pre_echo_rgba = readback(&player.render_to_texture(handle).unwrap());
        let pre_echo_nonzero = pre_echo_rgba.chunks_exact(4).filter(|p| p[3] > 8).count();
        eprintln!("[W6-10 WGPU] pre_echo_nonzero_px={pre_echo_nonzero}");

        // 2. ECHO handover: flip `hud_booted = true` + `hud_bootup = Some(Health)` matching live
        //    `WindowedUiLayer` (first frame `advance_dt = 0.25 s` after idle cache, then 30 Hz!).
        state.hud_booted = true;
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
        let dump_dir = std::env::var_os("OW_DUMP_W6_10_PNG_DIR").map(std::path::PathBuf::from);
        let save_png = |name: &str, rgba: &[u8]| {
            if let Some(ref dir) = dump_dir {
                let _ = std::fs::create_dir_all(dir);
                if let Ok(png) = ow_assets::png::encode(w, h, rgba) {
                    let _ = std::fs::write(dir.join(name), png);
                }
            }
        };
        let mut boot_snapshots: Vec<(usize, f64, Vec<u8>)> = Vec::new();
        for step in 0..560usize {
            let dt = if step == 0 { 0.25 } else { 1.0 / 30.0 };
            let _ = player.advance(handle, dt).unwrap();
            let _ = driver.sync_after_advance(&mut player, &state, dt).unwrap();
            if matches!(step, 1 | 25 | 90 | 190 | 310 | 420) {
                let f = match player.get_variable(handle, "p1.init._currentframe").unwrap() {
                    AsValue::Number(v) => v,
                    _ => 0.0,
                };
                let title = player.get_variable(handle, "p1.init.titleText.text.text").ok();
                let rgba = readback(&player.render_to_texture(handle).unwrap());
                let diff_vs_pre = region_diff(&pre_echo_rgba, &rgba, 0, 0, w, h);
                let init_band_diff = region_diff(&pre_echo_rgba, &rgba, 120, 340, 1160, 560);
                eprintln!(
                    "[W6-10 WGPU] boot step={step} p1.init.f={f:?} title={title:?} total_diff={diff_vs_pre} init_band_diff={init_band_diff}"
                );
                if step == 90 {
                    save_png("w6_10_boot_health.png", &rgba);
                } else if step == 310 {
                    save_png("w6_10_boot_xp.png", &rgba);
                }
                boot_snapshots.push((step, f, rgba));
            }
            if step > 5 && !driver.is_health_bootup_playing() {
                eprintln!("[W6-10 WGPU] p1.init completed cleanly at step={step}");
                break;
            }
        }
        assert!(
            !driver.is_health_bootup_playing(),
            "p1.init health bootup must finish cleanly"
        );
        // Verify animated visible pixel changes in the `p1.init` bootup band across frames!
        assert!(boot_snapshots.len() >= 4, "must capture >= 4 bootup snapshots");
        let band_diffs_vs_pre: Vec<usize> = boot_snapshots
            .iter()
            .map(|(_, _, img)| region_diff(&pre_echo_rgba, img, 120, 340, 1160, 560))
            .collect();
        let max_band_px = band_diffs_vs_pre.iter().copied().max().unwrap_or(0);
        assert!(
            max_band_px >= 500,
            "p1.init must visibly render >= 500 animated pixels in center bootup band, got {band_diffs_vs_pre:?}"
        );
        let inter_frame_diff = region_diff(
            &boot_snapshots[0].2,
            &boot_snapshots[2].2,
            120,
            340,
            1160,
            560,
        );
        assert!(
            inter_frame_diff >= 200,
            "p1.init must visibly animate across frames (step {} vs step {} diff={inter_frame_diff})",
            boot_snapshots[0].0,
            boot_snapshots[2].0
        );

        // Settle 2 ticks post-bootup and capture steady active HUD baseline.
        state.hud_bootup = None;
        for _ in 0..3 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            let _ = driver
                .sync_after_advance(&mut player, &state, 1.0 / 24.0)
                .unwrap();
        }
        let steady_rgba = readback(&player.render_to_texture(handle).unwrap());
        let steady_diff_vs_pre = region_diff(&pre_echo_rgba, &steady_rgba, 0, 0, w, h);
        eprintln!("[W6-10 WGPU] post_boot_active_hud_diff_vs_pre={steady_diff_vs_pre}");
        assert!(
            steady_diff_vs_pre >= 2_000,
            "completed bootup must reveal active HUD chrome, got {steady_diff_vs_pre}"
        );

        // 3. Trigger `"200xp"` popup and verify:
        //    (a) pure crisp WHITE pixels (R>=220, G>=220, B>=220) with ZERO bright yellow pixels!
        //    (b) downward drop motion toward `p1.xpbar` (`max_y > start_y + 80 px`)!
        //    (c) clean auto-hide to 0 diff pixels in the XP popup band after completion!
        state.xp_popups = vec![(200, 0.0)];
        let mut start_cy: Option<f64> = None;
        let mut max_cy = 0.0_f64;
        let mut total_white_px = 0usize;
        let mut total_yellow_px = 0usize;
        for step in 0..48usize {
            if step == 10 {
                state.xp_popups.clear();
            }
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            let _ = driver
                .sync_after_advance(&mut player, &state, 1.0 / 24.0)
                .unwrap();
            if matches!(step, 0 | 2 | 6 | 14 | 18 | 21 | 44) {
                let rgba = readback(&player.render_to_texture(handle).unwrap());
                let mut white_px = 0usize;
                let mut yellow_px = 0usize;
                let mut sum_y = 0.0_f64;
                let mut sum_n = 0usize;
                for y in 300..650u32 {
                    for x in 360..920u32 {
                        let i = ((y * w + x) * 4) as usize;
                        if rgba[i..i + 4] != steady_rgba[i..i + 4] && rgba[i + 3] > 32 {
                            let (r, g, b) = (rgba[i], rgba[i + 1], rgba[i + 2]);
                            if r >= 220 && g >= 220 && b >= 220 {
                                white_px += 1;
                                sum_y += f64::from(y);
                                sum_n += 1;
                            } else if r > 200 && g > 170 && b < 90 {
                                yellow_px += 1;
                            }
                        }
                    }
                }
                let cy = if sum_n > 0 { sum_y / sum_n as f64 } else { 0.0 };
                let xp_f = player.get_variable(handle, "p1.xp._currentframe").ok();
                let xp_vis = player.get_variable(handle, "p1.xp._visible").ok();
                eprintln!(
                    "[W6-10 WGPU] xp step={step} f={xp_f:?} vis={xp_vis:?} white_px={white_px} yellow_px={yellow_px} centroid_y={cy:?}"
                );
                if step == 2 {
                    save_png("w6_10_xp_white.png", &rgba);
                } else if step == 18 {
                    save_png("w6_10_xp_drop.png", &rgba);
                }
                if step < 30 {
                    total_white_px += white_px;
                    total_yellow_px += yellow_px;
                    if sum_n >= 10 {
                        if start_cy.is_none() {
                            start_cy = Some(cy);
                        }
                        if cy > max_cy {
                            max_cy = cy;
                        }
                    }
                } else if step == 44 {
                    let residual = region_diff(&steady_rgba, &rgba, 360, 300, 920, 620);
                    eprintln!("[W6-10 WGPU] xp post-completion residual_px={residual}");
                    assert_eq!(
                        residual, 0,
                        "XP popup must cleanly disappear after completion (residual={residual})"
                    );
                }
            }
        }
        assert!(
            total_white_px >= 40,
            "200xp popup must render crisp pure-white pixels, got {total_white_px}"
        );
        assert_eq!(
            total_yellow_px, 0,
            "200xp popup must NEVER render bright yellow pixels, got {total_yellow_px}"
        );
        let scy = start_cy.expect("must detect white 200xp glyph centroid");
        assert!(
            max_cy > scy + 80.0,
            "200xp popup must drop smoothly downward toward p1.xpbar (start_y={scy:?}, max_y={max_cy:?})"
        );
    }

    #[test]
    fn w7_4_critical_health_warning_and_pre_boot_mission_tracker_suppression() {
        // 1. Critical health predicate boundary checks (`<= 25%` HP while alive).
        assert!(is_critical_health(10.0, 80.0));
        assert!(is_critical_health(25.0, 100.0));
        assert!(is_critical_health(0.1, 100.0));
        assert!(!is_critical_health(25.1, 100.0));
        assert!(!is_critical_health(0.0, 100.0));
        assert!(!is_critical_health(-5.0, 100.0));
        assert!(!is_critical_health(10.0, 0.0));
        assert!(!is_critical_health(f32::NAN, 100.0));

        // 2. Synthetic SWF with `p1.health`, `p1.MissionNotifications.Module1..6`, and `p1.init`.
        let swf = super::build_synthetic_hud_swf_for_bootup_test();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD_w7_4_crit_tracker.swf",
                swf,
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        // Pre-ECHO (`hud_booted == false`): mission tracker MUST NOT populate Module1..6 or show,
        // and critical-health warning stays inactive while HUD is unbooted.
        let mut state = Bl2HudState::default().with_hud_booted(false);
        state.health = 10.0;
        state.max_health = 80.0;
        state.mission_tracker = Some(MissionTrackerState::new(
            "Synth Opening Quest",
            vec![MissionTrackerLine::new("Follow guide", false, false)],
        ));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(!driver.is_critical_health_warning_active());
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications._visible")
                .unwrap(),
            AsValue::Bool(false),
            "pre-ECHO opening must keep MissionNotifications hidden"
        );
        assert_ne!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.stopFrame")
                .unwrap(),
            AsValue::String("NoMovement".to_string()),
            "pre-ECHO opening must not populate MissionNotifications Module1"
        );

        // Boot HUD with mission tracker still locked (`set_mission_tracker_unlocked(false)`):
        // health bar lands on critical frame 75..=99 (`10/80 -> 88`) and activates warning animation,
        // while MissionNotifications stays cleanly suppressed beneath the minimap!
        driver.set_mission_tracker_unlocked(false);
        assert!(!driver.is_mission_tracker_unlocked());
        state.hud_booted = true;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(
            driver.is_critical_health_warning_active(),
            "10/80 HP on booted HUD must activate critical-health warning indicator"
        );
        assert!(
            driver.has_active_transient_animation(),
            "critical-health warning must keep Ruffle advancing the pulsing red triangle sprite"
        );
        assert_eq!(
            driver.last.health_frame,
            Some(bar_frame_down(10.0 / 80.0)),
            "10/80 HP must land inside Sprite 629 red-triangle frame band (67..=99)"
        );
        assert!(
            driver.last.health_frame.is_some_and(|f| (67..=99).contains(&f)),
            "10/80 HP frame must stay in Sprite 629 critical band (67..=99)"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications._visible")
                .unwrap(),
            AsValue::Bool(false),
            "locked mission tracker must keep MissionNotifications hidden after health boot"
        );

        // Barely-alive health (`0.1 / 100.0`) clamps to frame 99 (never 100 which removes Sprite 629).
        state.health = 0.1;
        state.max_health = 100.0;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            driver.last.health_frame,
            Some(99),
            "barely-alive health must stay on frame 99 so red warning triangle stays mounted"
        );
        assert!(driver.is_critical_health_warning_active());

        // Unlocking mission tracker reveals & populates `p1.MissionNotifications.Module1`, and
        // recovering above 25% HP deactivates the critical-health warning cleanly.
        driver.set_mission_tracker_unlocked(true);
        state.health = 65.0;
        state.max_health = 100.0;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(!driver.is_critical_health_warning_active());
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.stopFrame")
                .unwrap(),
            AsValue::String("NoMovement".to_string())
        );

        // Objective module bootup (`HudBootupModule::Objective`) suppresses MissionNotifications
        // while playing and restores cleanly on completion.
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Objective, 2));
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert!(driver.is_objective_bootup_playing());
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications._visible")
                .unwrap(),
            AsValue::Bool(false),
            "Objective bootup in flight must hide MissionNotifications until ready"
        );
        assert!(driver.sync_after_advance(&mut player, &state, 5.5).unwrap());
        assert!(!driver.is_objective_bootup_playing());
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
    }

    /// Real-install WGPU HUD pixel proof comparing direct non-sRGB sRGB-space Scaleform HUD
    /// compositing (`ORACLE-LIVE-3` `bEnableGammaCorrection = False`) vs legacy linear-space
    /// blending over bright snow `(128, 128, 128)` and `hud_over_bright.png` sky `(58, 98, 160)`,
    /// plus verifying the 8-direction opaque `0/255` subtitle outline has zero cardinal stem gaps.
    ///
    /// Run with:
    /// `cargo test -p ow-host --lib hud_movie::tests::real_bl2_hud_srgb_compositing_and_subtitle_outline_pixel_proof -- --ignored --nocapture --test-threads=1`
    #[test]
    #[ignore = "requires installed Borderlands 2 packages (Startup.upk)"]
    fn real_bl2_hud_srgb_compositing_and_subtitle_outline_pixel_proof() {
        use crate::executor::block_on;
        use crate::ui::{Hud3dWarp, UiCompositor, UiScaleMode};
        use ow_ui::movie::MovieDescriptor;
        use std::path::PathBuf;

        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
                    PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
            .expect("Borderlands 2 install not found (set OW_BL2_ROOT or OPENWILLOW_BL2)");
        let cooked = root.join("WillowGame").join("CookedPCConsole");
        let bundle = ow_assets::swf_movie::convert_hud_bundle(&cooked, None)
            .expect("convert_hud_bundle must succeed on local BL2 install");

        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .expect("GPU adapter required");
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("real bl2 hud srgb pixel proof"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("wgpu device required");

        let (w, h) = (1280u32, 720u32);
        let (rw, rh) = (w * 2, h * 2);
        let mut player = RuffleMoviePlayer::new_wgpu(
            instance,
            adapter,
            device.clone(),
            queue.clone(),
            (rw, rh),
        )
        .expect("new_wgpu");

        let (lifted_hud_swf, lifted_glow_count) = crate::ui::lift_swf_small_dark_glow_filters(
            &bundle.hud_swf,
            crate::ui::HUD_RUFFLE_DARK_GLOW_LIFT_BLUR_PX,
        )
        .expect("lift_swf_small_dark_glow_filters must succeed on real HUD.swf");
        println!(
            "Lifted {lifted_glow_count} small dark outer GlowFilter tags in HUD.swf to blur={} px (UNVERIFIED Ruffle calibration)",
            crate::ui::HUD_RUFFLE_DARK_GLOW_LIFT_BLUR_PX
        );
        assert!(
            lifted_glow_count > 0,
            "expected at least one dark outer blur=2 GlowFilter tag in real HUD.swf"
        );
        let desc = MovieDescriptor::new("UI_HUD/HUD.swf", lifted_hud_swf);
        let handle = player
            .load_with_virtual_assets(&desc, bundle.virtual_assets)
            .expect("load real HUD.swf");
        let _ = player.set_scale_mode(handle, UiScaleMode::ExactFit);

        let mut driver = Bl2HudDriver::new(handle);
        driver.set_gpu_hud_warp(true);
        driver.set_use_screen_space_vog_overlay(true);

        let mut state = Bl2HudState::default();
        state.health = 163_264.0;
        state.max_health = 163_264.0;
        state.shield = Some(49_372.0);
        state.max_shield = Some(49_372.0);
        state.weapon_out = true;
        state.level = 55;
        state.xp_fraction = 0.08;
        state.ammo_in_clip = 54;
        state.ammo_clip_size = 64;
        state.ammo_reserve = Some(914);
        state.grenades = 7;
        state.grenades_max = 9;
        state.class_mod_text = "Legendary Siren".to_string();
        state.dialog_subtitle = Some((
            "Angel".to_string(),
            "H I T E O S - Keep moving forward, Vault Hunter!".to_string(),
        ));

        // Pre-warm past `HUD.swf`'s `"INITIALIZING..."` + boot-in white flare (`45` frames,
        // matching `HUD_PREWARM_FRAMES` in `play/ui_layer.rs`).
        for _ in 0..45 {
            driver
                .tick(&mut player, &state, 1.0 / 30.0)
                .expect("HUD tick");
        }
        let hud_view = player
            .render_to_texture_view(handle)
            .expect("render HUD.swf to texture");

        let srgb_to_lin = |c: u8| -> f64 {
            let s = f64::from(c) / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ow_core::num::pow_f64((s + 0.055) / 1.055, 2.4)
            }
        };

        let render_and_read = |bg_srgb: [u8; 3], bg_alpha: f64, use_direct_srgb: bool| -> Vec<u8> {
            let (fmt, view_fmts): (wgpu::TextureFormat, &[wgpu::TextureFormat]) = if use_direct_srgb
            {
                (
                    wgpu::TextureFormat::Rgba8UnormSrgb,
                    &[wgpu::TextureFormat::Rgba8Unorm],
                )
            } else {
                (wgpu::TextureFormat::Rgba8Unorm, &[])
            };
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("hud proof target"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: fmt,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: view_fmts,
            });
            let view = tex.create_view(&Default::default());
            let mut comp = UiCompositor::new(&device, fmt);
            let warp = Hud3dWarp::default_bl2_gameplay();
            let _ = comp.update_hud_warp_uniform(&queue, &warp);
            let warp_bg = comp.create_hud_warp_bind_group(&device, &hud_view);

            let clear = if fmt.is_srgb() {
                wgpu::Color {
                    r: srgb_to_lin(bg_srgb[0]),
                    g: srgb_to_lin(bg_srgb[1]),
                    b: srgb_to_lin(bg_srgb[2]),
                    a: bg_alpha,
                }
            } else {
                wgpu::Color {
                    r: f64::from(bg_srgb[0]) / 255.0,
                    g: f64::from(bg_srgb[1]) / 255.0,
                    b: f64::from(bg_srgb[2]) / 255.0,
                    a: bg_alpha,
                }
            };
            let mut enc = device.create_command_encoder(&Default::default());
            drop(enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear hud proof bg"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            }));
            comp.encode_hud_warp_bind_group(&mut enc, &view, &warp_bg);

            let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let padded = (w * 4).div_ceil(align) * align;
            let rb = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("hud proof readback"),
                size: u64::from(padded) * u64::from(h),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            enc.copy_texture_to_buffer(
                tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &rb,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit([enc.finish()]);
            let slice = rb.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv().unwrap().unwrap();
            let mapped = slice.get_mapped_range().unwrap();
            let mut out = vec![0u8; (w * h * 4) as usize];
            for y in 0..h {
                let src_off = (y * padded) as usize;
                let dst_off = (y * w * 4) as usize;
                out[dst_off..dst_off + (w * 4) as usize]
                    .copy_from_slice(&mapped[src_off..src_off + (w * 4) as usize]);
            }
            drop(mapped);
            rb.unmap();
            out
        };

        let lin_to_srgb_u8 = |lin: f64| -> u8 {
            let c = lin.clamp(0.0, 1.0);
            let s = if c <= 0.003_130_8 {
                c * 12.92
            } else {
                1.055 * ow_core::num::pow_f64(c, 1.0 / 2.4) - 0.055
            };
            (s * 255.0).round().clamp(0.0, 255.0) as u8
        };

        // Render raw premultiplied warped HUD over transparent black to compute the exact
        // legacy linear-space BEFORE reference on the identical rendered frame.
        let raw_hud_rgba = render_and_read([0, 0, 0], 0.0, false);
        let simulate_legacy_linear = |bg_srgb: [u8; 3]| -> Vec<u8> {
            let bg_lin = [
                srgb_to_lin(bg_srgb[0]),
                srgb_to_lin(bg_srgb[1]),
                srgb_to_lin(bg_srgb[2]),
            ];
            let mut out = vec![0u8; raw_hud_rgba.len()];
            for (src, dst) in raw_hud_rgba
                .chunks_exact(4)
                .zip(out.chunks_exact_mut(4))
            {
                let a = f64::from(src[3]) / 255.0;
                for c in 0..3 {
                    let src_lin = if a > 1.0e-5 {
                        let unpremul = (f64::from(src[c]) / 255.0 / a).clamp(0.0, 1.0);
                        let lin = if unpremul <= 0.04045 {
                            unpremul / 12.92
                        } else {
                            ow_core::num::pow_f64((unpremul + 0.055) / 1.055, 2.4)
                        };
                        lin * a
                    } else {
                        0.0
                    };
                    dst[c] = lin_to_srgb_u8(src_lin + bg_lin[c] * (1.0 - a));
                }
                dst[3] = 255;
            }
            out
        };

        let measure = |label: &str, rgba: &[u8]| {
            println!("=== {label} ===");
            for (rname, y0, y1, x0, x1) in [
                ("xpbar_full (625..695, 430..850)", 625u32, 695u32, 430u32, 850u32),
                ("lv_digits  (640..695, 440..660)", 640, 695, 440, 660),
                ("health_bar (600..695, 60..280)", 600, 695, 60, 280),
                ("ammo_bar   (600..695, 1000..1240)", 600, 695, 1000, 1240),
                ("subtitle   (530..610, 200..1080)", 530, 610, 200, 1080),
            ] {
                let mut lumas = Vec::new();
                for y in y0..y1 {
                    for x in x0..x1 {
                        let i = ((y * w + x) * 4) as usize;
                        let l = 0.299 * f32::from(rgba[i])
                            + 0.587 * f32::from(rgba[i + 1])
                            + 0.114 * f32::from(rgba[i + 2]);
                        lumas.push(l);
                    }
                }
                lumas.sort_by(|a, b| a.total_cmp(b));
                let n = lumas.len();
                let p1 = lumas[n / 100];
                let p5 = lumas[(n * 5) / 100];
                let p10 = lumas[(n * 10) / 100];
                let lt10_bp = (lumas.iter().filter(|&&v| v < 10.0).count() * 10_000) / n;
                let lt25_bp = (lumas.iter().filter(|&&v| v < 25.0).count() * 10_000) / n;
                let p1_t = (p1 * 10.0).round() as i32;
                let p5_t = (p5 * 10.0).round() as i32;
                let p10_t = (p10 * 10.0).round() as i32;
                println!(
                    "  {rname:32}: p1={}.{} p5={}.{} p10={}.{} <10={}.{:02}% <25={}.{:02}%",
                    p1_t / 10,
                    p1_t % 10,
                    p5_t / 10,
                    p5_t % 10,
                    p10_t / 10,
                    p10_t % 10,
                    lt10_bp / 100,
                    lt10_bp % 100,
                    lt25_bp / 100,
                    lt25_bp % 100,
                );
            }
        };

        let snow_before = simulate_legacy_linear([128, 128, 128]);
        let sky_before = simulate_legacy_linear([58, 98, 160]);
        let snow_rgba = render_and_read([128, 128, 128], 1.0, true);
        let sky_rgba = render_and_read([58, 98, 160], 1.0, true);
        measure("BEFORE legacy linear blend over bright snow (128,128,128)", &snow_before);
        measure("AFTER  direct sRGB   blend over bright snow (128,128,128)", &snow_rgba);
        measure("BEFORE legacy linear blend over oracle sky  (58,98,160)", &sky_before);
        measure("AFTER  direct sRGB   blend over oracle sky  (58,98,160)", &sky_rgba);

        // Save PNGs under repo-root ignored `local/scratch/w8_2_hud_pixel_proof/` for visual inspection.
        let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("local")
            .join("scratch")
            .join("w8_2_hud_pixel_proof");
        if std::fs::create_dir_all(&out_dir).is_ok() {
            if let Ok(png) = ow_assets::png::encode(w, h, &sky_rgba) {
                let _ = std::fs::write(out_dir.join("ow_hud_over_sky_srgb.png"), png);
            }
            if let Ok(png) = ow_assets::png::encode(w, h, &sky_before) {
                let _ = std::fs::write(out_dir.join("ow_hud_over_sky_before_linear.png"), png);
            }
            if let Ok(png) = ow_assets::png::encode(w, h, &snow_rgba) {
                let _ = std::fs::write(out_dir.join("ow_hud_over_snow_srgb.png"), png);
            }
        }

        // Verify XP bar border `p5` hits jet-black (`<= 20.0`, vs `56.0` before in linear space)
        // over bright snow `(128,128,128)` AND over oracle sky `(58,98,160)`.
        let xp_p5 = |rgba: &[u8]| -> f32 {
            let mut lumas = Vec::new();
            for y in 625u32..695 {
                for x in 430u32..850 {
                    let i = ((y * w + x) * 4) as usize;
                    lumas.push(
                        0.299 * f32::from(rgba[i])
                            + 0.587 * f32::from(rgba[i + 1])
                            + 0.114 * f32::from(rgba[i + 2]),
                    );
                }
            }
            lumas.sort_by(|a, b| a.total_cmp(b));
            lumas[(lumas.len() * 5) / 100]
        };
        let snow_xp_p5 = xp_p5(&snow_rgba);
        let sky_xp_p5 = xp_p5(&sky_rgba);
        assert!(
            snow_xp_p5 <= 20.0,
            "p1.xpbar p5 over bright snow (128,128,128) must be <= 20.0 (matching BL2 13.8), got {snow_xp_p5}"
        );
        assert!(
            sky_xp_p5 <= 16.0,
            "p1.xpbar p5 over oracle sky (58,98,160) must be <= 16.0 (matching hud_over_bright 10.9), got {sky_xp_p5}"
        );

        // Verify subtitle 8-direction opaque outline produces solid 0/255 jet-black halo around
        // white glyph pixels in ALL 4 cardinal directions (zero stem gaps): check against
        // `sky_rgba` (where sky background is saturated blue `(58, 98, 160)`, `B - R = +102`,
        // cleanly distinguishable from neutral white-to-black AA pixels where `|B - R| <= 12`).
        let mut white_glyph_pixels = 0usize;
        let mut cardinal_sky_gaps = 0usize;
        let mut sub_jet_black_pixels = 0usize;
        for y in 532u32..600 {
            for x in 200u32..1080 {
                let i = ((y * w + x) * 4) as usize;
                let l = 0.299 * f32::from(sky_rgba[i])
                    + 0.587 * f32::from(sky_rgba[i + 1])
                    + 0.114 * f32::from(sky_rgba[i + 2]);
                if l < 2.0 {
                    sub_jet_black_pixels += 1;
                }
                if l > 235.0 {
                    white_glyph_pixels += 1;
                    // No blue sky pixel (`B - R >= 35`) may touch any white glyph pixel cardinally!
                    for (dx, dy) in [(-1i32, 0), (1, 0), (0, -1), (0, 1)] {
                        let nx = (x as i32 + dx) as u32;
                        let ny = (y as i32 + dy) as u32;
                        let ni = ((ny * w + nx) * 4) as usize;
                        let b_minus_r = i32::from(sky_rgba[ni + 2]) - i32::from(sky_rgba[ni]);
                        if b_minus_r >= 35 {
                            cardinal_sky_gaps += 1;
                        }
                    }
                }
            }
        }
        println!(
            "Subtitle outline check over oracle sky: white_px={white_glyph_pixels}, jet_black_0_px={sub_jet_black_pixels}, cardinal_sky_gaps={cardinal_sky_gaps}"
        );
        assert!(
            white_glyph_pixels > 200,
            "expected rendered subtitle white glyph pixels, got {white_glyph_pixels}"
        );
        assert!(
            sub_jet_black_pixels > 500,
            "expected solid 0/255 jet-black subtitle outline pixels, got {sub_jet_black_pixels}"
        );
        assert_eq!(
            cardinal_sky_gaps, 0,
            "expected 0 cardinal stem gaps touching blue sky"
        );
    }

    #[test]
    fn xp_popup_elastic_frame6_start_stall_kick_f38_recovery_and_bootup_frame2_unstuck() {
        // Synthetic SWF with 38-frame `p1.xp` + 918-frame `p1.init` verifying:
        // 1. Native 38-frame `p1.xp` starts at Frame 6 (elastic 140% pure-white pop-in, zero yellow),
        //    writes ORACLE-LIVE-1 `TEXTFORMAT ... LEADING="6"` `$WillowBody` size 21 `#FFFFFF`,
        //    kicks to Frame 7 if stalled, re-triggers on back-to-back identical kills, and hides cleanly.
        // 2. `p1.init` `"health"` recovers cleanly if stalled on Frame 2 (start frame) without
        //    prematurely revealing core HUD chrome when `hud_booted` flips `false -> true`.
        let swf = {
            const OP_END: u8 = 0x00;
            const OP_POP: u8 = 0x17;
            const OP_GET_VAR: u8 = 0x1C;
            const OP_INIT_OBJECT: u8 = 0x43;
            const OP_GET_MEMBER: u8 = 0x4E;
            const OP_SET_MEMBER: u8 = 0x4F;
            const OP_CALL_METHOD: u8 = 0x52;
            const OP_PUSH: u8 = 0x96;
            const OP_DEFINE_FUNCTION: u8 = 0x9B;

            struct A(Vec<u8>);
            impl A {
                fn op(&mut self, b: u8) { self.0.push(b); }
                fn push_str(&mut self, s: &str) {
                    let mut p = Vec::with_capacity(s.len() + 2);
                    p.push(0); p.extend_from_slice(s.as_bytes()); p.push(0);
                    self.op(OP_PUSH);
                    self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                    self.0.extend_from_slice(&p);
                }
                fn push_i32(&mut self, v: i32) {
                    let mut p = [0u8; 5]; p[0] = 7; p[1..5].copy_from_slice(&v.to_le_bytes());
                    self.op(OP_PUSH); self.0.extend_from_slice(&5u16.to_le_bytes()); self.0.extend_from_slice(&p);
                }
                fn init_obj(&mut self, parent: &[&str], name: &str) {
                    self.push_str("_root"); self.op(OP_GET_VAR);
                    for seg in parent { self.push_str(seg); self.op(OP_GET_MEMBER); }
                    self.push_str(name); self.push_i32(0); self.op(OP_INIT_OBJECT); self.op(OP_SET_MEMBER);
                }
                fn set_i32(&mut self, parent: &[&str], field: &str, v: i32) {
                    self.push_str("_root"); self.op(OP_GET_VAR);
                    for seg in parent { self.push_str(seg); self.op(OP_GET_MEMBER); }
                    self.push_str(field); self.push_i32(v); self.op(OP_SET_MEMBER);
                }
                fn set_str(&mut self, parent: &[&str], field: &str, v: &str) {
                    self.push_str("_root"); self.op(OP_GET_VAR);
                    for seg in parent { self.push_str(seg); self.op(OP_GET_MEMBER); }
                    self.push_str(field); self.push_str(v); self.op(OP_SET_MEMBER);
                }
                fn attach_recorder(&mut self, parent: &[&str], method: &str, store: &str) {
                    let mut b = A(Vec::new());
                    b.push_str("_root"); b.op(OP_GET_VAR);
                    for seg in parent { b.push_str(seg); b.op(OP_GET_MEMBER); }
                    b.push_str(store); b.push_str("arg"); b.op(OP_GET_VAR); b.op(OP_SET_MEMBER);
                    b.op(OP_END);
                    self.push_str("_root"); self.op(OP_GET_VAR);
                    for seg in parent { self.push_str(seg); self.op(OP_GET_MEMBER); }
                    self.push_str(method);
                    let mut p = Vec::new();
                    p.push(0); p.extend_from_slice(&1u16.to_le_bytes()); p.extend_from_slice(b"arg\0");
                    p.extend_from_slice(&(b.0.len() as u16).to_le_bytes());
                    self.0.push(OP_DEFINE_FUNCTION);
                    self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                    self.0.extend_from_slice(&p); self.0.extend_from_slice(&b.0); self.op(OP_SET_MEMBER);
                }
            }

            let mut a = A(Vec::new());
            a.push_i32(1); a.push_str("p1"); a.push_i32(2);
            a.push_str("_root"); a.op(OP_GET_VAR); a.push_str("createEmptyMovieClip"); a.op(OP_CALL_METHOD); a.op(OP_POP);

            for clip in ["health", "health_icon", "xpbar", "levelClassMod", "crosshairs", "MissionNotifications"] {
                a.init_obj(&["p1"], clip);
            }
            a.init_obj(&["p1", "crosshairs"], "outer");
            a.init_obj(&["p1"], "xp");
            a.set_i32(&["p1", "xp"], "_totalframes", 38);
            a.set_i32(&["p1", "xp"], "_currentframe", 6);
            a.attach_recorder(&["p1", "xp"], "gotoAndPlay", "playFrame");
            a.attach_recorder(&["p1", "xp"], "gotoAndStop", "stopFrame");
            a.init_obj(&["p1", "xp"], "xp");
            a.set_str(&["p1", "xp", "xp"], "_name", "xp");
            a.init_obj(&["p1", "xp", "xp"], "xp");

            a.init_obj(&["p1"], "init");
            a.set_i32(&["p1", "init"], "_totalframes", 918);
            a.set_i32(&["p1", "init"], "_currentframe", 2);
            a.attach_recorder(&["p1", "init"], "gotoAndPlay", "playFrame");
            a.attach_recorder(&["p1", "init"], "gotoAndStop", "stopFrame");
            a.init_obj(&["p1", "init"], "titleText");
            a.init_obj(&["p1", "init", "titleText"], "text");
            a.op(OP_END);

            let mut tags = Vec::new();
            tags.extend_from_slice(&((9u16 << 6) | 3).to_le_bytes());
            tags.extend_from_slice(&[0u8, 0, 0]);
            tags.extend_from_slice(&((12u16 << 6) | 0x3F).to_le_bytes());
            tags.extend_from_slice(&(a.0.len() as u32).to_le_bytes());
            tags.extend_from_slice(&a.0);
            tags.extend_from_slice(&(1u16 << 6).to_le_bytes());
            tags.extend_from_slice(&0u16.to_le_bytes());

            let mut body = Vec::new();
            body.push(0x00);
            body.extend_from_slice(&(24u16 << 8).to_le_bytes());
            body.extend_from_slice(&1u16.to_le_bytes());
            body.extend_from_slice(&tags);

            let total_len = (8 + body.len()) as u32;
            let mut out = Vec::with_capacity(total_len as usize);
            out.extend_from_slice(b"FWS"); out.push(8);
            out.extend_from_slice(&total_len.to_le_bytes()); out.extend_from_slice(&body);
            out
        };

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new("UI_HUD/HUD_xp_bootup_fix.swf", swf))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        // 1. Pre-ECHO hidden -> start `Health` bootup while `hud_booted` flips `true`.
        let mut state = Bl2HudState::default().with_hud_booted(false);
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        state.hud_booted = true;
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.init.playFrame").unwrap(),
            AsValue::String("health".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.health._visible").unwrap(),
            AsValue::Bool(false),
            "p1.health must stay hidden while p1.init health bootup is in flight"
        );

        // Simulate `p1.init` stuck on Frame 2 (start_frame) for 0.30 s -> anti-stall kicks to Frame 3!
        assert!(driver.sync_after_advance(&mut player, &state, 0.30).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.init.playFrame").unwrap(),
            AsValue::Number(3.0),
            "p1.init stalled on Frame 2 must kick forward to Frame 3"
        );

        // Advance past F368 -> clean completion restores all HUD chrome including health_icon.
        player.set_variable(handle, "p1.init._currentframe", AsValue::Number(368.0)).unwrap();
        assert!(driver.sync_after_advance(&mut player, &state, 0.10).unwrap());
        assert!(!driver.is_health_bootup_playing());
        assert_eq!(player.get_variable(handle, "p1.health._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.health_icon._visible").unwrap(), AsValue::Bool(true));

        // 2. Native 38-frame `p1.xp` trigger: starts at Frame 6 (elastic 140% pure-white pop-in).
        state.hud_bootup = None;
        state.xp_popups = vec![(250, 0.0)];
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.xp.playFrame").unwrap(),
            AsValue::Number(6.0),
            "38-frame native p1.xp must launch at Frame 6 for pure-white elastic pop-in"
        );
        let html = match player.get_variable(handle, "p1.xp.xp.xp.htmlText").unwrap() {
            AsValue::String(s) => s,
            other => panic!("expected htmlText String, got {other:?}"),
        };
        assert!(html.contains("leading=\"6\"") && html.contains("size=\"21\"") && html.contains("250xp"), "got {html}");

        // Stalled on Frame 6 after 0.15 s -> kicks once to Frame 7 so it never freezes.
        assert!(driver.sync_after_advance(&mut player, &state, 0.15).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.xp.playFrame").unwrap(),
            AsValue::Number(7.0),
            "stalled p1.xp on Frame 6 must kick once to Frame 7"
        );

        // Back-to-back identical 250xp kill (queue count rises from 1 -> 2 at age 0.0) re-triggers cleanly.
        player.set_variable(handle, "p1.xp.playFrame", AsValue::Undefined).unwrap();
        state.xp_popups = vec![(250, 0.0), (250, 0.02)];
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.xp.playFrame").unwrap(),
            AsValue::Number(6.0),
            "back-to-back identical-XP kill must retrigger p1.xp cleanly"
        );

        // Once p1.xp advances to Frame 15 and then wraps past F38 back to Frame 1, it hides immediately.
        player.set_variable(handle, "p1.xp._currentframe", AsValue::Number(15.0)).unwrap();
        assert!(driver.sync_after_advance(&mut player, &state, 0.20).unwrap());
        assert_eq!(player.get_variable(handle, "p1.xp._visible").unwrap(), AsValue::Bool(true));
        player.set_variable(handle, "p1.xp._currentframe", AsValue::Number(1.0)).unwrap();
        state.xp_popups.clear();
        assert!(driver.sync_after_advance(&mut player, &state, 0.10).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.xp._visible").unwrap(),
            AsValue::Bool(false),
            "p1.xp must hide immediately upon wrapping back to Frame 1"
        );
    }

    #[test]
    fn p1_init_unlocks_mission_tracker_at_f368_and_level_up_triggers_native_swf_banner() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        driver.set_mission_tracker_unlocked(false);

        let mut state = Bl2HudState::default();
        state.hud_booted = false;
        state.level = 1;
        state.level_up_count = 0;
        state.mission_tracker = Some(MissionTrackerState::new(
            "Synth Mission",
            vec![MissionTrackerLine::new("Follow Claptrap", false, false)],
        ));
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());

        // Opt into 30 fps rate-scaled Health bootup: effective SWF rate scales by 1.25x (30/24 fps)
        // and finishes at 12.39 s aligned with Act 2 end (27.19 s).
        driver.set_use_scaled_health_bootup(true);
        state.hud_booted = true;
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert!(driver.is_health_bootup_playing());
        assert!(!driver.is_mission_tracker_unlocked());
        assert!((driver.effective_swf_advance_dt(1.0) - HUD_BOOTUP_HEALTH_SWF_RATE_SCALE).abs() < 1e-5);

        // A real level-up occurring during Health bootup must be DEFERRED (not swallowed!) and
        // fire cleanly on the exact completion tick.
        state.record_level_up(2);
        assert!(driver.sync_after_advance(&mut player, &state, 0.5).unwrap());
        assert_eq!(driver.level_up_triggers_fired(), 0);

        // Complete at +12.0 s (>= 12.39 s): mission_tracker_unlocked flips AND deferred LEVEL UP! fires!
        assert!(driver.sync_after_advance(&mut player, &state, 12.0).unwrap());
        assert!(!driver.is_health_bootup_playing());
        assert!(
            driver.is_mission_tracker_unlocked(),
            "mission_tracker_unlocked must flip immediately when p1.init completes"
        );
        assert_eq!(
            player.get_variable(handle, "p1.MissionNotifications._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            driver.level_up_triggers_fired(),
            1,
            "level-up recorded during Health bootup must fire on bootup completion instead of being swallowed"
        );
        assert!(driver.has_active_transient_animation());

        // Authentic XP wrap-around single-level advance (2 -> 3 with xp_fraction dropping 0.9 -> 0.1)
        // triggers LEVEL UP!, whereas a save-load level jump (3 -> 25) does NOT fire a spurious banner!
        state.xp_fraction = 0.9;
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        state.level = 3;
        state.xp_fraction = 0.1;
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(driver.level_up_triggers_fired(), 2);

        state.level = 25;
        state.xp_fraction = 0.0;
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            driver.level_up_triggers_fired(),
            2,
            "save-load level jump (3 -> 25) must NOT trigger spurious LEVEL UP!"
        );

        // Attaching a fresh Bl2HudDriver with an already non-zero level_up_count captures baseline
        // on Frame 0 and NEVER fires a spurious LEVEL UP!.
        let mut fresh_driver = Bl2HudDriver::new(handle);
        fresh_driver.set_apply_3d_turn(false);
        assert!(fresh_driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(fresh_driver.level_up_triggers_fired(), 0);
    }
