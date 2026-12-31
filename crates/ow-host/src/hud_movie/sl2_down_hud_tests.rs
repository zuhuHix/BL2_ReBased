    use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};
    use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

    use super::*;

    /// Builds a minimal synthetic 1-frame SWF with `p1` present and optional `dying1` / `secondwind`
    /// children, so missing-clip safety and FFYL / Second Wind syncing can be verified without game bytes.
    fn build_minimal_p1_swf(include_down_clips: bool) -> Vec<u8> {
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
            fn init_child_obj(&mut self, parent_path: &[&str], name: &str) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in parent_path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(name);
                self.push_i32(0);
                self.op(OP_INIT_OBJECT);
                self.op(OP_SET_MEMBER);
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
        a.push_i32(1);
        a.push_str("p1");
        a.push_i32(2);
        a.push_str("_root");
        a.op(OP_GET_VAR);
        a.push_str("createEmptyMovieClip");
        a.op(OP_CALL_METHOD);
        a.op(OP_POP);

        if include_down_clips {
            for clip in ["health", "shield", "character", "dying1", "secondwind"] {
                a.init_child_obj(&["p1"], clip);
                a.attach_recorder(&["p1", clip], "gotoAndStop", "frame");
                a.attach_recorder(&["p1", clip], "gotoAndPlay", "playFrame");
            }
            a.init_child_obj(&["p1", "dying1"], "bleedout");
            a.attach_recorder(&["p1", "dying1", "bleedout"], "gotoAndStop", "frame");
            a.init_child_obj(&["p1", "secondwind"], "inner");
            a.init_child_obj(&["p1", "secondwind", "inner"], "text1");
            a.init_child_obj(&["p1", "secondwind", "inner"], "text2");
        }
        a.op(OP_END);

        let header = Header {
            compression: Compression::None,
            version: 9,
            stage_size: Rectangle {
                x_min: Twips::ZERO,
                x_max: Twips::from_pixels(1280.0),
                y_min: Twips::ZERO,
                y_max: Twips::from_pixels(720.0),
            },
            frame_rate: Fixed8::from_f32(30.0),
            num_frames: 1,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&a.0),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("minimal synthetic SWF must serialize");
        out
    }

    #[test]
    fn bl2_hud_state_defaults_and_ffyl_second_wind_sync_handle_present_and_missing_clips() {
        let def = Bl2HudState::default();
        assert_eq!(def.down_phase, DownPhase::Alive);
        assert_eq!(def.ffyl_remaining_ratio, None);
        assert!(!def.second_wind_active);
        assert_eq!(def.status_toast, None);

        // 1. Movie with `dying1` and `secondwind`: `ffyl_remaining_ratio` overrides `bleedout_remaining`,
        //    and `second_wind_active` rising edge triggers `"go"` once then diff-skips.
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "SynthPkg.DownClipsPresent",
                build_minimal_p1_swf(true),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut st = Bl2HudState::default();
        st.level = 8;
        st.shield = Some(100.0);
        st.max_shield = Some(100.0);
        assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.health._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.shield._visible").unwrap(),
            AsValue::Bool(true)
        );

        st.down_phase = DownPhase::Downed;
        st.bleedout_remaining = 1.0;
        st.ffyl_remaining_ratio = Some(0.5);
        st.status_toast = Some("SYNTH MISSION ACCEPTED".to_string());
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.dying1.frame").unwrap(),
            AsValue::String("fight".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.dying1.bleedout.frame").unwrap(),
            AsValue::Number(f64::from(bar_frame_down(0.5)))
        );
        assert_eq!(
            player.get_variable(handle, "p1.dying1.suicide.text").unwrap(),
            AsValue::String("GET A KILL TO REVIVE".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.health._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.shield._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.character._visible").unwrap(),
            AsValue::Bool(false)
        );

        // NaN ffyl_remaining_ratio clamps cleanly without panicking.
        st.ffyl_remaining_ratio = Some(f32::NAN);
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.dying1.bleedout.frame").unwrap(),
            AsValue::Number(100.0)
        );

        // Second Wind rising edge fires once and diff-skips when held true.
        st.down_phase = DownPhase::Alive;
        st.ffyl_remaining_ratio = None;
        st.second_wind_active = true;
        st.second_wind_text = Some("SECOND WIND!".to_string());
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.dying1.frame").unwrap(),
            AsValue::String("off".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.secondwind.playFrame").unwrap(),
            AsValue::String("go".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.health._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.shield._visible").unwrap(),
            AsValue::Bool(true)
        );
        let calls_after_sw = driver.avm_calls_total();
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_after_sw);

        // 2. Movie missing `dying1` and `secondwind` syncs cleanly without error or crash.
        let missing_handle = player
            .load(&MovieDescriptor::new(
                "SynthPkg.DownClipsMissing",
                build_minimal_p1_swf(false),
            ))
            .unwrap();
        let mut missing_driver = Bl2HudDriver::new(missing_handle);
        missing_driver.set_apply_3d_turn(false);
        let mut s2 = Bl2HudState::default();
        s2.down_phase = DownPhase::Downed;
        s2.ffyl_remaining_ratio = Some(0.4);
        s2.second_wind_active = true;
        s2.status_toast = Some("MISSION COMPLETE".to_string());
        assert!(missing_driver.tick(&mut player, &s2, 1.0 / 30.0).unwrap());
    }

    /// Builds a minimal synthetic 1-frame SWF with `p1.training`, `p1.slotmachine.credits`, and
    /// `p1.moneyRemoval.inner.moneyText` for deterministic training-text and cash-delta unit tests
    /// (AGENTS.md rule 9; zero game bytes; AI-assisted (Antigravity / Gemini 4 Neon)).
    fn build_respawn_notice_hud_swf() -> Vec<u8> {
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
            fn init_child_obj(&mut self, parent_path: &[&str], name: &str) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in parent_path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(name);
                self.push_i32(0);
                self.op(OP_INIT_OBJECT);
                self.op(OP_SET_MEMBER);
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
        a.push_i32(1);
        a.push_str("p1");
        a.push_i32(2);
        a.push_str("_root");
        a.op(OP_GET_VAR);
        a.push_str("createEmptyMovieClip");
        a.op(OP_CALL_METHOD);
        a.op(OP_POP);

        for clip in ["training", "slotmachine", "moneyRemoval"] {
            a.init_child_obj(&["p1"], clip);
            a.attach_recorder(&["p1", clip], "gotoAndPlay", "playFrame");
            a.attach_recorder(&["p1", clip], "gotoAndStop", "frame");
        }
        a.init_child_obj(&["p1", "training"], "title");
        a.init_child_obj(&["p1", "training"], "message");
        a.init_child_obj(&["p1", "training"], "TrainingBkgd");
        a.init_child_obj(&["p1", "training", "TrainingBkgd"], "inner");

        a.init_child_obj(&["p1", "slotmachine"], "credits");
        a.attach_recorder(&["p1", "slotmachine", "credits"], "SetLanguageExt", "lang");
        a.attach_recorder(&["p1", "slotmachine", "credits"], "SetValue", "val");

        a.init_child_obj(&["p1", "moneyRemoval"], "inner");
        a.init_child_obj(&["p1", "moneyRemoval", "inner"], "moneyText");
        a.op(OP_END);

        let header = Header {
            compression: Compression::None,
            version: 9,
            stage_size: Rectangle {
                x_min: Twips::ZERO,
                x_max: Twips::from_pixels(1280.0),
                y_min: Twips::ZERO,
                y_max: Twips::from_pixels(720.0),
            },
            frame_rate: Fixed8::from_f32(30.0),
            num_frames: 1,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&a.0),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("respawn notice mock SWF must serialize");
        out
    }

    #[test]
    fn show_training_text_and_cash_delta_drive_native_clips_and_expire_cleanly() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "SynthPkg.RespawnHudClips",
                build_respawn_notice_hud_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        let st = Bl2HudState::default();
        assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());

        // Trigger native Reconstruction training text box (7.0 s) and -$70 cash debit ($1000 -> $930).
        driver.show_training_text("Reconstruction", "Synth station fee $70 charged.", 7.0);
        driver.show_cash_delta(930, -70);
        assert!(driver.active_training_text().is_some());
        assert!(driver.active_cash_delta().is_some());

        assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.training.playFrame").unwrap(),
            AsValue::String("in".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.training.title.text").unwrap(),
            AsValue::String("Reconstruction".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.training.message.text").unwrap(),
            AsValue::String("Synth station fee $70 charged.".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.slotmachine._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.slotmachine.playFrame").unwrap(),
            AsValue::String("on".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.slotmachine.credits.lang").unwrap(),
            AsValue::String("INT".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.slotmachine.credits.val").unwrap(),
            AsValue::Number(930.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.moneyRemoval.playFrame").unwrap(),
            AsValue::String("ganked".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.moneyRemoval.inner.moneyText.text").unwrap(),
            AsValue::String("-$70".to_string())
        );

        // Steady ticks while active issue ZERO extra AVM1 bridge calls!
        let calls_after_push = driver.avm_calls_total();
        assert!(driver.tick(&mut player, &st, 1.0).unwrap());
        assert_eq!(driver.avm_calls_total(), calls_after_push);

        // Advance past cash counter timeout (3.5 s total): slotmachine plays "out", moneyRemoval hides, training still active.
        assert!(driver.tick(&mut player, &st, 3.0).unwrap());
        assert_eq!(driver.active_cash_delta(), None);
        assert_eq!(
            player.get_variable(handle, "p1.slotmachine.playFrame").unwrap(),
            AsValue::String("out".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.moneyRemoval._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert!(driver.active_training_text().is_some());

        // Advance past remaining training duration (7.0 s total): training plays "out" and clears.
        assert!(driver.tick(&mut player, &st, 3.5).unwrap());
        assert_eq!(driver.active_training_text(), None);
        assert_eq!(
            player.get_variable(handle, "p1.training.playFrame").unwrap(),
            AsValue::String("out".to_string())
        );

        // Positive cash delta updates rolling counter without re-triggering red moneyRemoval.
        player
            .set_variable(handle, "p1.moneyRemoval.playFrame", AsValue::String("cleared".to_string()))
            .unwrap();
        driver.show_cash_delta(1200, 270);
        assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.slotmachine.credits.val").unwrap(),
            AsValue::Number(1200.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.moneyRemoval.playFrame").unwrap(),
            AsValue::String("cleared".to_string())
        );

        // Invalid / zero duration clears cleanly and missing clips stay crash-free.
        driver.show_training_text("Reconstruction", "Short", 0.0);
        assert_eq!(driver.active_training_text(), None);

        let bare_handle = player
            .load(&MovieDescriptor::new("SynthPkg.BareP1", build_minimal_p1_swf(false)))
            .unwrap();
        let mut bare_driver = Bl2HudDriver::new(bare_handle);
        bare_driver.set_apply_3d_turn(false);
        bare_driver.show_training_text("Reconstruction", "Synth body", 5.0);
        bare_driver.show_cash_delta(500, -35);
        assert!(bare_driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());
        assert!(bare_driver.tick(&mut player, &st, 6.0).unwrap());
        assert_eq!(bare_driver.active_training_text(), None);
        assert_eq!(bare_driver.active_cash_delta(), None);
    }

    #[test]
    #[ignore = "requires locally converted local/ui/run/UI_HUD/HUD.swf"]
    fn real_bl2_hud_swf_drives_training_text_and_respawn_cash_delta_without_errors() {
        let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let run_dir = manifest_dir
            .parent()
            .and_then(std::path::Path::parent)
            .unwrap()
            .join("local")
            .join("ui")
            .join("run");
        let hud_path = run_dir.join("UI_HUD").join("HUD.swf");
        assert!(hud_path.is_file(), "expected local HUD.swf at {}", hud_path.display());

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
        let bytes = std::fs::read(&hud_path).unwrap();
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", bytes))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        let st = Bl2HudState::default();

        for _ in 0..10 {
            if driver.tick(&mut player, &st, 1.0 / 30.0).unwrap() {
                break;
            }
        }
        assert!(driver.is_booted(), "real HUD.swf must boot cleanly");

        driver.show_training_text("Reconstruction", "Synthetic verification body ($70).", 7.0);
        driver.show_cash_delta(930, -70);
        for _ in 0..15 {
            assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());
        }
        assert_eq!(
            player.get_variable(handle, "p1.training.title.text").unwrap(),
            AsValue::String("Reconstruction".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.training.message.text").unwrap(),
            AsValue::String("Synthetic verification body ($70).".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.moneyRemoval.inner.moneyText.text").unwrap(),
            AsValue::String("-$70".to_string())
        );

        // Expire both timers cleanly.
        assert!(driver.tick(&mut player, &st, 8.0).unwrap());
        assert_eq!(driver.active_training_text(), None);
        assert_eq!(driver.active_cash_delta(), None);
    }
