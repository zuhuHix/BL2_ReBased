    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};
    use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

    use super::*;

    /// Synthetic 1-frame `p1` SWF exposing `WorldDiscovery`, `minimapEcho.echo`,
    /// `MissionNotifications.Module1..6`, and `init` (or `bootup`) with AVM1 method recorders
    /// (AGENTS.md rule 9; zero game bytes; AI-assisted (Antigravity / Gemini 4 Neon)).
    fn build_story_hud_swf(use_bootup_alias: bool) -> Vec<u8> {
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
        // _root.createEmptyMovieClip("p1", 1)
        a.push_i32(1);
        a.push_str("p1");
        a.push_i32(2);
        a.push_str("_root");
        a.op(OP_GET_VAR);
        a.push_str("createEmptyMovieClip");
        a.op(OP_CALL_METHOD);
        a.op(OP_POP);

        // Unnamed `_root` sibling modeling `UI_HUD/HUD.swf` Sprite 935 placed at depth 664 on `16_9`.
        a.push_i32(664);
        a.push_str("instance2");
        a.push_i32(2);
        a.push_str("_root");
        a.op(OP_GET_VAR);
        a.push_str("createEmptyMovieClip");
        a.op(OP_CALL_METHOD);
        a.op(OP_POP);
        a.attach_recorder(&["instance2"], "gotoAndStop", "stopFrame");

        // 1. p1.WorldDiscovery + core HUD modules hidden by `p1.init` Frame 2
        for core_clip in [
            "health",
            "shield",
            "bullets",
            "xpbar",
            "levelClassMod",
            "triggeredSkills",
            "character",
            "grenades",
        ] {
            a.init_child_obj(&["p1"], core_clip);
        }
        a.init_child_obj(&["p1"], "WorldDiscovery");
        a.attach_recorder(&["p1", "WorldDiscovery"], "gotoAndPlay", "playFrame");
        a.attach_recorder(&["p1", "WorldDiscovery"], "gotoAndStop", "stopFrame");
        a.init_child_obj(&["p1", "WorldDiscovery"], "youHaveDiscovered");
        a.init_child_obj(&["p1", "WorldDiscovery", "youHaveDiscovered"], "discoveredText");
        a.init_child_obj(&["p1", "WorldDiscovery"], "LocationName");
        a.init_child_obj(&["p1", "WorldDiscovery", "LocationName"], "inner");
        a.init_child_obj(&["p1", "WorldDiscovery", "LocationName", "inner"], "DispText");
        a.set_num(
            &["p1", "WorldDiscovery", "LocationName", "inner", "DispText"],
            "_height",
            140,
        );
        a.set_num(
            &["p1", "WorldDiscovery", "LocationName", "inner", "DispText"],
            "textHeight",
            0,
        );

        // 2. p1.minimapEcho + echo + minimap
        a.init_child_obj(&["p1"], "minimapEcho");
        a.init_child_obj(&["p1", "minimapEcho"], "minimap");
        a.init_child_obj(&["p1", "minimapEcho"], "echo");
        a.attach_recorder(&["p1", "minimapEcho", "echo"], "gotoAndPlay", "playFrame");
        a.attach_recorder(&["p1", "minimapEcho", "echo"], "gotoAndStop", "stopFrame");
        a.init_child_obj(&["p1", "minimapEcho", "echo"], "name");
        a.init_child_obj(&["p1", "minimapEcho", "echo"], "avatar");
        a.init_child_obj(&["p1", "minimapEcho", "echo", "avatar"], "avatars");
        a.attach_recorder(
            &["p1", "minimapEcho", "echo", "avatar", "avatars"],
            "loadMovie",
            "loadedUrl",
        );
        a.init_child_obj(&["p1", "minimapEcho", "echo"], "background");
        a.attach_recorder(
            &["p1", "minimapEcho", "echo", "background"],
            "gotoAndStop",
            "stopFrame",
        );

        // 3. p1.MissionNotifications.Module1..6
        a.init_child_obj(&["p1"], "MissionNotifications");
        for m in ["Module1", "Module2", "Module3", "Module4", "Module5", "Module6"] {
            a.init_child_obj(&["p1", "MissionNotifications"], m);
            a.attach_recorder(&["p1", "MissionNotifications", m], "gotoAndPlay", "playFrame");
            a.attach_recorder(&["p1", "MissionNotifications", m], "gotoAndStop", "stopFrame");
            a.init_child_obj(&["p1", "MissionNotifications", m], "inner");
            a.attach_recorder(
                &["p1", "MissionNotifications", m, "inner"],
                "gotoAndStop",
                "stopFrame",
            );
            a.init_child_obj(&["p1", "MissionNotifications", m, "inner"], "text");
            a.set_num(
                &["p1", "MissionNotifications", m, "inner", "text"],
                "textWidth",
                120,
            );
            a.init_child_obj(&["p1", "MissionNotifications", m, "inner"], "textbkgd");
        }

        // 4. p1.init or p1.bootup
        let boot_clip = if use_bootup_alias { "bootup" } else { "init" };
        a.init_child_obj(&["p1"], boot_clip);
        a.attach_recorder(&["p1", boot_clip], "gotoAndPlay", "playFrame");
        a.attach_recorder(&["p1", boot_clip], "gotoAndStop", "stopFrame");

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
        swf::write_swf(&header, &tags, &mut out).expect("synthetic story HUD SWF must serialize");
        out
    }

    #[test]
    fn validate_echo_portrait_url_accepts_valid_virtual_paths_and_rejects_traversal_and_schemes() {
        assert_eq!(
            validate_echo_portrait_url("UI_HUD_EchoPortraits/Echo-Claptrap.swf").unwrap(),
            "../ui_hud_echoportraits/echo-claptrap.swf"
        );
        assert_eq!(
            validate_echo_portrait_url("../UI_HUD_EchoPortraits/Echo-Jack.swf").unwrap(),
            "../ui_hud_echoportraits/echo-jack.swf"
        );
        assert_eq!(
            validate_echo_portrait_url("/ package/UI_HUD_EchoPortraits/Echo-SirHammerlock").unwrap(),
            "../ui_hud_echoportraits/echo-sirhammerlock.swf"
        );
        assert_eq!(
            validate_echo_portrait_url("/UI_HUD_EchoPortraits/Echo-Markus.swf").unwrap(),
            "../ui_hud_echoportraits/echo-markus.swf"
        );

        for bad in [
            "",
            "   ",
            "../../escape.swf",
            "../ui_hud_echoportraits/../../escape.swf",
            "http://evil.invalid/echo.swf",
            "https://evil.invalid/echo.swf",
            "file:///C:/Windows/System32/echo.swf",
            "C:\\Echo-Jack.swf",
            "UI_HUD_EchoPortraits/Echo-Jack.swf?query=1",
            "UI_HUD_EchoPortraits/Echo-Jack.swf#frag",
            "UI_HUD_EchoPortraits/Echo\0Jack.swf",
            "UI_HUD_EchoPortraits/%2e%2e/escape.swf",
            "UI_HUD_EchoPortraits/Echo-Jack.png",
        ] {
            assert!(
                validate_echo_portrait_url(bad).is_err(),
                "expected invalid portrait URL to be rejected: {bad:?}"
            );
        }
    }

    #[test]
    fn world_discovery_driver_triggers_expands_height_diff_skips_escapes_html_and_hides() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_story_hud_swf(false),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Trigger first discovery with HTML-sensitive characters.
        state.world_discovery = Some(WorldDiscoveryHudState {
            area_name: "Windshear <Waste> & \"Ice\"".to_string(),
            discovered_label: Some("YOU <DISCOVERED>".to_string()),
            is_first_discovery: true,
            sequence_id: 1,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery.playFrame")
                .unwrap(),
            AsValue::String("go".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        let disp_html = match player
            .get_variable(
                handle,
                "p1.WorldDiscovery.LocationName.inner.DispText.htmlText",
            )
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected DispText.htmlText String, got {other:?}"),
        };
        assert!(disp_html.contains("Windshear &lt;Waste&gt; &amp; &quot;Ice&quot;"));
        assert!(!disp_html.contains("<Waste>"));
        let disc_html = match player
            .get_variable(
                handle,
                "p1.WorldDiscovery.youHaveDiscovered.discoveredText.htmlText",
            )
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected discoveredText.htmlText String, got {other:?}"),
        };
        assert!(disc_html.contains("YOU &lt;DISCOVERED&gt;"));
        assert_eq!(
            player
                .get_variable(
                    handle,
                    "p1.WorldDiscovery.LocationName.inner.DispText._height"
                )
                .unwrap(),
            AsValue::Number(170.0)
        );

        // Steady-state frame: 0 extra AVM1 calls.
        let calls_before = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_before);

        // Revisit with new sequence_id: plays `"revisit"`, height stays 170.0 (does not compound!).
        state.world_discovery = Some(WorldDiscoveryHudState {
            area_name: "Liar's Berg".to_string(),
            discovered_label: None,
            is_first_discovery: false,
            sequence_id: 2,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery.playFrame")
                .unwrap(),
            AsValue::String("revisit".to_string())
        );
        assert_eq!(
            player
                .get_variable(
                    handle,
                    "p1.WorldDiscovery.LocationName.inner.DispText._height"
                )
                .unwrap(),
            AsValue::Number(170.0)
        );

        // Hide cleanly -> `"stop"` + `_visible = false`, then diff-skip 0 extra calls.
        state.world_discovery = None;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery.stopFrame")
                .unwrap(),
            AsValue::String("stop".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        let calls_hidden = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_hidden);
    }

    #[test]
    fn mission_notifications_y_shifts_clear_of_echo_caller_and_restores_baseline() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_story_hud_swf(false),
            ))
            .unwrap();

        // Seed synthetic stage coordinates modeling `p1.MissionNotifications`, `p1.minimapEcho`,
        // and `p1.minimapEcho.echo` before `Bl2HudDriver` boots so baseline `_y` is captured.
        const BASE_MISSION_Y: f64 = 131.0;
        const MINIMAP_ECHO_Y: f64 = 74.0;
        const ECHO_LOCAL_Y: f64 = -29.0;
        const ECHO_HEIGHT: f64 = 140.0;
        player
            .set_variable(handle, "p1.MissionNotifications._y", AsValue::Number(BASE_MISSION_Y))
            .unwrap();
        player
            .set_variable(handle, "p1.minimapEcho._y", AsValue::Number(MINIMAP_ECHO_Y))
            .unwrap();
        player
            .set_variable(handle, "p1.minimapEcho._yscale", AsValue::Number(100.0))
            .unwrap();
        player
            .set_variable(handle, "p1.minimapEcho.echo._y", AsValue::Number(ECHO_LOCAL_Y))
            .unwrap();
        player
            .set_variable(handle, "p1.minimapEcho.echo._yscale", AsValue::Number(100.0))
            .unwrap();
        player
            .set_variable(handle, "p1.minimapEcho.echo._height", AsValue::Number(ECHO_HEIGHT))
            .unwrap();

        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let read_y = |p: &mut RuffleMoviePlayer| -> f64 {
            match p.get_variable(handle, "p1.MissionNotifications._y").unwrap() {
                AsValue::Number(n) => n,
                other => panic!("expected Number at p1.MissionNotifications._y, got {other:?}"),
            }
        };

        let mut state = Bl2HudState::default();
        state.mission_tracker = Some(MissionTrackerState::new(
            "SYNTHETIC SECTOR CLEAR",
            vec![MissionTrackerLine::new(
                "Clear synthetic targets in Sector 4 (0/3)",
                false,
                false,
            )],
        ));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(
            (read_y(&mut player) - BASE_MISSION_Y).abs() < 1e-6,
            "baseline MissionNotifications._y must stay unshifted when ECHO is idle"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.inner.text.multiline")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.inner.text.wordWrap")
                .unwrap(),
            AsValue::Bool(false)
        );

        // Activate ECHO caller: MissionNotifications must shift down by at least
        // `HUD_MISSION_TRACKER_ECHO_SHIFT_Y` and clear below `p1.minimapEcho.echo`'s bottom edge.
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Relay Operator".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        driver.sync_state(&mut player, &state).unwrap();
        let shifted_y = read_y(&mut player);
        let echo_bottom = MINIMAP_ECHO_Y + ECHO_LOCAL_Y + ECHO_HEIGHT;
        assert!(
            shifted_y >= BASE_MISSION_Y + HUD_MISSION_TRACKER_ECHO_SHIFT_Y - 1e-6,
            "expected shifted _y >= {}, got {shifted_y}",
            BASE_MISSION_Y + HUD_MISSION_TRACKER_ECHO_SHIFT_Y
        );
        assert!(
            shifted_y >= echo_bottom + HUD_MISSION_TRACKER_ECHO_CLEARANCE_PAD - 1e-6,
            "expected shifted _y ({shifted_y}) clear below echo bottom ({echo_bottom})"
        );

        // Steady-state frame while ECHO stays active emits 0 extra AVM1 calls and does not drift.
        let calls_active = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_active);
        assert!((read_y(&mut player) - shifted_y).abs() < 1e-6);

        // Switching to a second active ECHO caller keeps the shifted position without compounding.
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Signal Tech".to_string(),
            portrait_url: None,
            static_interference: true,
            active: true,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert!((read_y(&mut player) - shifted_y).abs() < 1e-6);

        // Hiding ECHO caller cleanly restores exact baseline `_y`.
        state.echo_caller = None;
        driver.sync_state(&mut player, &state).unwrap();
        assert!(
            (read_y(&mut player) - BASE_MISSION_Y).abs() < 1e-6,
            "hiding ECHO must restore exact baseline _y={BASE_MISSION_Y}, got {}",
            read_y(&mut player)
        );
        let calls_restored = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_restored);
    }

    #[test]
    fn world_discovery_driver_auto_expires_after_window_and_retriggers_on_new_sequence() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_story_hud_swf(false),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        state.world_discovery = Some(WorldDiscoveryHudState {
            area_name: "SYNTHETIC HUB".to_string(),
            discovered_label: None,
            is_first_discovery: true,
            sequence_id: 1,
        });
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery._visible")
                .unwrap(),
            AsValue::Bool(true)
        );

        // Still visible before `HUD_WORLD_DISCOVERY_AUTO_EXPIRE_SEC` (3.5 s).
        assert!(driver.tick(&mut player, &state, 2.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery._visible")
                .unwrap(),
            AsValue::Bool(true)
        );

        // Once total elapsed >= 3.5 s, auto-hides even if caller still supplies sequence_id=1.
        assert!(driver.tick(&mut player, &state, 1.6).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery.stopFrame")
                .unwrap(),
            AsValue::String("stop".to_string())
        );

        // Subsequent ticks with the same expired sequence_id emit 0 extra AVM1 calls.
        let calls_expired = driver.avm_calls_total();
        assert!(driver.tick(&mut player, &state, 0.5).unwrap());
        assert_eq!(driver.avm_calls_total(), calls_expired);

        // A new discovery sequence_id retriggers cleanly.
        state.world_discovery = Some(WorldDiscoveryHudState {
            area_name: "SYNTHETIC OUTPOST".to_string(),
            discovered_label: None,
            is_first_discovery: false,
            sequence_id: 2,
        });
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery.playFrame")
                .unwrap(),
            AsValue::String("revisit".to_string())
        );
    }

    #[test]
    fn echo_caller_driver_triggers_loads_portrait_toggles_static_rejects_bad_url_diff_skips_and_hides() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_story_hud_swf(false),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(!state.show_minimap);
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho._visible")
                .unwrap(),
            AsValue::Bool(false)
        );

        // Activate ECHO caller with HTML-sensitive name and auto portrait resolution (`Claptrap`).
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Claptrap <Unit> & \"Pal\"".to_string(),
            portrait_url: Some("UI_HUD_EchoPortraits/Echo-Claptrap.swf".to_string()),
            static_interference: false,
            active: true,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.playFrame")
                .unwrap(),
            AsValue::String("go".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.avatar.avatars.loadedUrl")
                .unwrap(),
            AsValue::String("../ui_hud_echoportraits/echo-claptrap.swf".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.background.stopFrame")
                .unwrap(),
            AsValue::Number(1.0)
        );
        let name_html = match player
            .get_variable(handle, "p1.minimapEcho.echo.name.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected echo.name.htmlText String, got {other:?}"),
        };
        assert!(name_html.contains("Claptrap &lt;Unit&gt; &amp; &quot;Pal&quot;"));
        assert!(!name_html.contains("<Unit>"));

        // Unchanged frame emits 0 extra AVM1 calls.
        let calls_after_open = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_after_open);

        // Update static interference + malicious traversal/scheme portrait URL -> falls back safely to Echo-Generic!
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Handsome Jack".to_string(),
            portrait_url: Some("file:///C:/Windows/../../evil.swf?x=1#y".to_string()),
            static_interference: true,
            active: true,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.avatar.avatars.loadedUrl")
                .unwrap(),
            AsValue::String("../ui_hud_echoportraits/echo-generic.swf".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.background.stopFrame")
                .unwrap(),
            AsValue::String("static".to_string())
        );

        // Hide (`active: false`): plays `"out"` while keeping `echo._visible = true` for the
        // 6-frame `"out"` close animation (`0.25 s` @ 24 fps), then hides `echo._visible = false`
        // and restores `minimapEcho._visible = false` once `"out"` finishes.
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Handsome Jack".to_string(),
            portrait_url: None,
            static_interference: false,
            active: false,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.playFrame")
                .unwrap(),
            AsValue::String("out".to_string())
        );
        assert!(driver.is_echo_closing());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo._visible")
                .unwrap(),
            AsValue::Bool(true),
            "p1.minimapEcho.echo must stay visible while its 6-frame 'out' animation plays"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho._visible")
                .unwrap(),
            AsValue::Bool(true),
            "p1.minimapEcho container must stay visible until 'out' completes"
        );
        // After 0.25 s (6 frames @ 24 fps), `"out"` completes and hides both echo and container.
        assert!(driver.sync_after_advance(&mut player, &state, 0.30).unwrap());
        assert!(!driver.is_echo_closing());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        let calls_hidden = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_hidden);
    }

    #[test]
    fn mission_fanfare_driver_covers_all_five_kinds_escapes_html_diff_skips_and_hides() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_story_hud_swf(false),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // 1. Accepted
        state.mission_fanfare = Some(MissionFanfareHudState {
            kind: MissionFanfareKind::Accepted,
            mission_title: "My <First> & \"Best\" Gun".to_string(),
            detail_text: Some("Follow <Claptrap>".to_string()),
            sequence_id: 1,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.playFrame")
                .unwrap(),
            AsValue::String("Reveal".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.inner.stopFrame")
                .unwrap(),
            AsValue::String("MissionName".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.playFrame")
                .unwrap(),
            AsValue::String("Reveal".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.inner.stopFrame")
                .unwrap(),
            AsValue::String("NotComplete".to_string())
        );
        let m1_html = match player
            .get_variable(handle, "p1.MissionNotifications.Module1.inner.text.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected Module1 htmlText String, got {other:?}"),
        };
        assert!(m1_html.contains("My &lt;First&gt; &amp; &quot;Best&quot; Gun"));
        assert_eq!(
            player
                .get_variable(
                    handle,
                    "p1.MissionNotifications.Module1.inner.textbkgd._width"
                )
                .unwrap(),
            AsValue::Number(195.0)
        );

        // Steady frame -> 0 extra AVM1 calls.
        let calls_before = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_before);

        // 2. ObjectiveComplete
        state.mission_fanfare = Some(MissionFanfareHudState {
            kind: MissionFanfareKind::ObjectiveComplete,
            mission_title: "My First Gun".to_string(),
            detail_text: Some("Open cabinet".to_string()),
            sequence_id: 2,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.stopFrame")
                .unwrap(),
            AsValue::String("NoMovement".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.playFrame")
                .unwrap(),
            AsValue::String("Complete".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.inner.stopFrame")
                .unwrap(),
            AsValue::String("Complete".to_string())
        );

        // 3. ReadyToTurnIn (uses default TURN IN! when detail_text is None)
        state.mission_fanfare = Some(MissionFanfareHudState {
            kind: MissionFanfareKind::ReadyToTurnIn,
            mission_title: "My First Gun".to_string(),
            detail_text: None,
            sequence_id: 3,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.playFrame")
                .unwrap(),
            AsValue::String("TurnIn".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.inner.stopFrame")
                .unwrap(),
            AsValue::String("TurnIn".to_string())
        );

        // 4. Completed
        state.mission_fanfare = Some(MissionFanfareHudState {
            kind: MissionFanfareKind::Completed,
            mission_title: "My First Gun".to_string(),
            detail_text: Some("Mission Complete".to_string()),
            sequence_id: 4,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.playFrame")
                .unwrap(),
            AsValue::String("Complete".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.playFrame")
                .unwrap(),
            AsValue::String("Complete".to_string())
        );

        // 5. Failed
        state.mission_fanfare = Some(MissionFanfareHudState {
            kind: MissionFanfareKind::Failed,
            mission_title: "Timed Mission".to_string(),
            detail_text: Some("Time expired".to_string()),
            sequence_id: 5,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.playFrame")
                .unwrap(),
            AsValue::String("Failure".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.inner.stopFrame")
                .unwrap(),
            AsValue::String("Failed".to_string())
        );

        // Clear when no mission tracker is active -> resets Module1..6 to `"Off"` and diff-skips.
        state.mission_fanfare = None;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.stopFrame")
                .unwrap(),
            AsValue::String("Off".to_string())
        );
        let calls_cleared = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_cleared);

        // With an active mission tracker, a 1-row fanfare clears Module2..6 cleanly and clearing
        // the fanfare restores the active mission tracker on Module1..6 (then diff-skips at 0 calls).
        state.mission_tracker = Some(MissionTrackerState::new(
            "Synth Tracker Mission",
            vec![MissionTrackerLine::new("Synth Objective", false, false)],
        ));
        driver.sync_state(&mut player, &state).unwrap();
        state.mission_fanfare = Some(MissionFanfareHudState {
            kind: MissionFanfareKind::Completed,
            mission_title: "Synth Fanfare".to_string(),
            detail_text: None,
            sequence_id: 99,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.stopFrame")
                .unwrap(),
            AsValue::String("Off".to_string()),
            "1-row fanfare must clear unused Module2 so stale tracker rows do not bleed through"
        );
        state.mission_fanfare = None;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.inner.stopFrame")
                .unwrap(),
            AsValue::String("MissionName".to_string()),
            "clearing expired fanfare must restore active mission_tracker on Module1"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.inner.stopFrame")
                .unwrap(),
            AsValue::String("NotComplete".to_string()),
            "clearing expired fanfare must restore active mission_tracker objective on Module2"
        );
        let calls_restored = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_restored);
    }

    #[test]
    fn hud_bootup_driver_stays_off_by_default_triggers_init_and_bootup_diff_skips_and_hides() {
        for (use_bootup_alias, clip_name, expected_play_label) in [
            (false, "init", "health"),
            (true, "bootup", "go"),
        ] {
            let mut player = RuffleMoviePlayer::new_headless();
            let handle = player
                .load(&MovieDescriptor::new(
                    "UI_HUD/HUD.swf",
                    build_story_hud_swf(use_bootup_alias),
                ))
                .unwrap();
            let mut driver = Bl2HudDriver::new(handle);
            driver.set_apply_3d_turn(false);

            let mut state = Bl2HudState::default();
            assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

            // Boot keeps clip hidden and stopped on `"none"`.
            assert_eq!(
                player
                    .get_variable(handle, &format!("p1.{clip_name}._visible"))
                    .unwrap(),
                AsValue::Bool(false)
            );
            assert_eq!(
                player
                    .get_variable(handle, &format!("p1.{clip_name}.stopFrame"))
                    .unwrap(),
                AsValue::String("none".to_string())
            );
            let calls_idle = driver.avm_calls_total();
            driver.sync_state(&mut player, &state).unwrap();
            assert_eq!(driver.avm_calls_total(), calls_idle);

            // Trigger Chapter 1 bootup sequence.
            state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
            driver.sync_state(&mut player, &state).unwrap();
            assert_eq!(
                player
                    .get_variable(handle, &format!("p1.{clip_name}._visible"))
                    .unwrap(),
                AsValue::Bool(true)
            );
            assert_eq!(
                player
                    .get_variable(handle, &format!("p1.{clip_name}.playFrame"))
                    .unwrap(),
                AsValue::String(expected_play_label.to_string())
            );

            // Steady frame while active -> 0 extra AVM1 calls.
            let calls_active = driver.avm_calls_total();
            driver.sync_state(&mut player, &state).unwrap();
            assert_eq!(driver.avm_calls_total(), calls_active);

            // Switching to Weapon module enforces the 0.2 s UpdateBootup cooldown (`NATIVE_HUD_BOOTUP.md`),
            // then plays `"weapon"` on real `p1.init` (or `"go"` on synthetic `p1.bootup`) once elapsed.
            if !use_bootup_alias {
                state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Weapon, 2));
                driver.sync_state(&mut player, &state).unwrap();
                assert_eq!(
                    player
                        .get_variable(handle, "p1.init.playFrame")
                        .unwrap(),
                    AsValue::String("health".to_string()),
                    "rapid trigger within 0.2 s cooldown must be deferred"
                );
                driver.tick(&mut player, &state, 0.25).unwrap();
                assert_eq!(
                    player
                        .get_variable(handle, "p1.init.playFrame")
                        .unwrap(),
                    AsValue::String("weapon".to_string())
                );
                for (seq, module) in [
                    (3u64, HudBootupModule::Shield),
                    (4, HudBootupModule::Grenade),
                    (5, HudBootupModule::Skills),
                    (6, HudBootupModule::Objective),
                ] {
                    state.hud_bootup = Some(HudBootupHudState::for_module(module, seq));
                    driver.tick(&mut player, &state, 0.25).unwrap();
                    assert_eq!(
                        player
                            .get_variable(handle, "p1.init.playFrame")
                            .unwrap(),
                        AsValue::String(module.frame_label().to_string())
                    );
                }
            }

            // Dropping `active: false` while `hud_booted == true` must NOT force-abort an
            // in-progress bootup animation; it finishes cleanly once its 24 fps ceiling elapses.
            state.hud_bootup = Some(HudBootupHudState {
                active: false,
                sequence_id: 1,
                module: HudBootupModule::Health,
            });
            driver.sync_state(&mut player, &state).unwrap();
            assert!(
                driver.is_hud_bootup_playing(),
                "inactive desired state while hud_booted==true must not abort in-progress bootup"
            );
            assert_eq!(
                player
                    .get_variable(handle, &format!("p1.{clip_name}._visible"))
                    .unwrap(),
                AsValue::Bool(true)
            );
            // Advance past the active module's 24 fps ceiling -> stops at `"none"` and hides.
            let finish_dt = if use_bootup_alias {
                HudBootupModule::Health.duration_sec() + 0.2
            } else {
                HudBootupModule::Objective.duration_sec() + 0.2
            };
            assert!(driver.tick(&mut player, &state, finish_dt).unwrap());
            assert!(!driver.is_hud_bootup_playing());
            assert_eq!(
                player
                    .get_variable(handle, &format!("p1.{clip_name}._visible"))
                    .unwrap(),
                AsValue::Bool(false)
            );
            assert_eq!(
                player
                    .get_variable(handle, &format!("p1.{clip_name}.stopFrame"))
                    .unwrap(),
                AsValue::String("none".to_string())
            );
            let calls_after_hide = driver.avm_calls_total();
            driver.sync_state(&mut player, &state).unwrap();
            assert_eq!(driver.avm_calls_total(), calls_after_hide);
        }
    }

    #[test]
    fn hud_bootup_end_restores_all_modules_hidden_by_p1_init_frame2() {
        // Synthetic SWF exposing `p1.init` and the HUD modules hidden by real `HUD.swf` `p1.init`
        // Frame 2 (`health`, `shield`, `bullets`, `xpbar`, `levelClassMod`, `triggeredSkills`,
        // `character`, `grenades`, `minimapEcho.minimap`).
        let swf = build_story_hud_swf(false);

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/HUD_init_restore.swf", swf))
            .unwrap();
        player.advance(handle, 1.0 / 30.0).unwrap();

        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        assert!(driver.try_boot(&mut player).unwrap());

        let mut state = Bl2HudState::default();
        state.weapon_out = false;
        state.shield = None;
        state.max_shield = None;
        state.grenades_max = 0;
        state.show_minimap = true;
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
        driver.sync_state(&mut player, &state).unwrap();

        // Simulate `p1.init` Frame 2 ActionScript hiding all 9 HUD modules.
        for path in [
            "p1.health._visible",
            "p1.shield._visible",
            "p1.bullets._visible",
            "p1.xpbar._visible",
            "p1.levelClassMod._visible",
            "p1.triggeredSkills._visible",
            "p1.character._visible",
            "p1.grenades._visible",
            "p1.minimapEcho.minimap._visible",
        ] {
            player.set_variable(handle, path, AsValue::Bool(false)).unwrap();
        }

        // Dropping `state.hud_bootup = None` early must NOT abort `Health`; advancing past its 24 fps
        // `16.0 s` ceiling completes bootup and restores every active HUD module cleanly while
        // unarmed/no-shield stay hidden.
        state.hud_bootup = None;
        driver.sync_state(&mut player, &state).unwrap();
        assert!(driver.is_health_bootup_playing());
        assert!(
            driver
                .sync_after_advance(&mut player, &state, HudBootupModule::Health.duration_sec() + 0.2)
                .unwrap()
        );
        assert!(!driver.is_hud_bootup_playing());

        assert_eq!(player.get_variable(handle, "p1.init._visible").unwrap(), AsValue::Bool(false));
        assert_eq!(player.get_variable(handle, "p1.health._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.xpbar._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.levelClassMod._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.triggeredSkills._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.character._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.minimapEcho._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.minimapEcho.minimap._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.shield._visible").unwrap(), AsValue::Bool(false));
        assert_eq!(player.get_variable(handle, "p1.bullets._visible").unwrap(), AsValue::Bool(false));
        assert_eq!(player.get_variable(handle, "p1.grenades._visible").unwrap(), AsValue::Bool(false));

        // Steady frame after restore stays zero-AVM-call diff-cached.
        let calls = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls);

        // Acquiring a weapon, shield, and grenades later in the session must restore `_visible`
        // cleanly on `p1.bullets`, `p1.shield`, and `p1.grenades` (with zero steady-state churn).
        state.weapon_out = true;
        state.shield = Some(60.0);
        state.max_shield = Some(60.0);
        state.grenades = 3;
        state.grenades_max = 3;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(player.get_variable(handle, "p1.bullets._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.shield._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.grenades._visible").unwrap(), AsValue::Bool(true));
        let calls_armed = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_armed);

        // Switching directly from an active `"health"` bootup (after resetting PlayedInitFrames for
        // a fresh session) to `"weapon"` after the 0.2 s cooldown without an intermediate `None`
        // must immediately restore core HUD modules before playing `"weapon"`.
        driver.reset_played_init_frames();
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 2));
        driver.tick(&mut player, &state, 0.25).unwrap();
        for clip in ["p1.health", "p1.xpbar", "p1.minimapEcho.minimap"] {
            player.set_variable(handle, &format!("{clip}._visible"), AsValue::Bool(false)).unwrap();
        }
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Weapon, 3));
        driver.tick(&mut player, &state, 0.25).unwrap();
        assert_eq!(player.get_variable(handle, "p1.init.playFrame").unwrap(), AsValue::String("weapon".into()));
        assert_eq!(player.get_variable(handle, "p1.health._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.xpbar._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.minimapEcho.minimap._visible").unwrap(), AsValue::Bool(true));

        // Canonicalization: inactive `Some(HudBootupHudState { active: false, module: Weapon, .. })`
        // followed by `None` must hit the diff-skip fast path with 0 extra AVM1 calls.
        state.hud_bootup = Some(HudBootupHudState {
            active: false,
            sequence_id: 3,
            module: HudBootupModule::Weapon,
        });
        driver.sync_state(&mut player, &state).unwrap();
        let calls_inactive = driver.avm_calls_total();
        state.hud_bootup = None;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_inactive);
    }

    #[test]
    fn try_boot_suppresses_unnamed_root_sibling_digistruct_particle_clip() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD_root_sibling.swf",
                build_story_hud_swf(false),
            ))
            .unwrap();
        player.advance(handle, 1.0 / 30.0).unwrap();

        // Before `try_boot`, the unnamed `_root` sibling (`instance2`, modeling Sprite 935 at depth 664) is visible.
        assert_eq!(
            player.get_variable(handle, "instance2._visible").unwrap(),
            AsValue::Bool(true)
        );

        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        assert!(driver.try_boot(&mut player).unwrap());

        assert_eq!(
            player.get_variable(handle, "instance2._visible").unwrap(),
            AsValue::Bool(false),
            "try_boot must hide unnamed _root sibling Sprite 935 so its 15 Shape 930 boxes cannot stall over center screen"
        );
        assert_eq!(
            player.get_variable(handle, "instance2.stopFrame").unwrap(),
            AsValue::Number(1.0),
            "try_boot must stop unnamed _root sibling on empty Frame 1"
        );
        assert_eq!(
            player.get_variable(handle, "p1._visible").unwrap(),
            AsValue::Bool(true),
            "p1 itself must remain visible"
        );
    }

    fn readback_rgba(device: &wgpu::Device, queue: &wgpu::Queue, tex: &wgpu::Texture) -> Vec<u8> {
        let width = tex.width();
        let height = tex.height();
        let unpadded_bpr = width * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bpr = unpadded_bpr.div_ceil(align) * align;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("story-a1-readback"),
            size: u64::from(padded_bpr) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("story-a1-readback-enc"),
        });
        encoder.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bpr),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(encoder.finish()));
        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let mut rgba = Vec::with_capacity((unpadded_bpr * height) as usize);
        for row in 0..height {
            let start = (row * padded_bpr) as usize;
            rgba.extend_from_slice(&data[start..start + unpadded_bpr as usize]);
        }
        drop(data);
        staging.unmap();
        rgba
    }

    fn count_diff_pixels(a: &[u8], b: &[u8]) -> usize {
        a.chunks_exact(4)
            .zip(b.chunks_exact(4))
            .filter(|(pa, pb)| pa != pb)
            .count()
    }

    /// Real-SWF wgpu Ruffle verification for Lane STORY-A1:
    /// Loads `local/ui/run/UI_HUD/HUD.swf` (+ staged ECHO portraits from BL2 if available),
    /// verifies `WorldDiscovery`, `minimapEcho.echo`, and `MissionNotifications`
    /// (`MissionFeedbackController`) each render non-zero pixels with `0` wgpu validation errors.
    #[test]
    #[ignore = "requires locally converted local/ui/run/UI_HUD/HUD.swf"]
    fn real_bl2_hud_swf_renders_world_discovery_echo_caller_and_mission_fanfare_pixels_cleanly() {
        use crate::executor::block_on;

        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let run_dir = manifest_dir
            .parent()
            .and_then(std::path::Path::parent)
            .unwrap()
            .join("local")
            .join("ui")
            .join("run");
        let hud_path = run_dir.join("UI_HUD").join("HUD.swf");
        if !hud_path.is_file() {
            eprintln!(
                "skipping real_bl2_hud_swf_renders_world_discovery_echo_caller_and_mission_fanfare_pixels_cleanly: missing {}",
                hud_path.display()
            );
            return;
        }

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
        let hud_bytes = std::fs::read(&hud_path).unwrap();

        // Opportunistically pull real ECHO portraits from installed BL2 if present.
        if let Some(root) = std::env::var_os("OW_BL2_ROOT")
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
            && let Ok(cooked) = ow_core::install::cooked_or_join(&root)
            && let Ok(bundle) = ow_assets::swf_movie::convert_hud_bundle(&cooked, None)
        {
            for (k, v) in bundle.virtual_assets {
                if k.to_ascii_lowercase().contains("ui_hud_echoportraits") {
                    virtual_assets.insert(k, v);
                }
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
        .expect("no GPU or fallback adapter available");
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ow-host story-a1 hud wgpu test"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("request_device must succeed");
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let (w, h) = (1280u32, 720u32);
        let mut player = RuffleMoviePlayer::new_wgpu(
            instance,
            adapter,
            device.clone(),
            queue.clone(),
            (w, h),
        )
        .expect("new_wgpu must succeed");
        player.register_virtual_assets(virtual_assets).unwrap();
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", hud_bytes))
            .unwrap();

        let mut driver = Bl2HudDriver::new(handle);
        let mut state = Bl2HudState::default();
        for _ in 0..HUD_PREWARM_FRAMES {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }
        assert!(driver.is_booted());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(false)
        );

        let base_tex = player.render_to_texture(handle).unwrap();
        let base_rgba = readback_rgba(&device, &queue, &base_tex);

        // 1. WorldDiscovery first discovery banner (`"go"`).
        state.world_discovery = Some(WorldDiscoveryHudState {
            area_name: "SYNTH WINDSHEAR WASTE".to_string(),
            discovered_label: Some("YOU HAVE DISCOVERED".to_string()),
            is_first_discovery: true,
            sequence_id: 1,
        });
        for _ in 0..12 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }
        let disc_tex = player.render_to_texture(handle).unwrap();
        let disc_rgba = readback_rgba(&device, &queue, &disc_tex);
        let disc_diff = count_diff_pixels(&base_rgba, &disc_rgba);
        state.world_discovery = None;
        for _ in 0..2 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }

        // 2. ECHO caller popup (`p1.minimapEcho.echo`, advances past f8 settle frame).
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "CLAPTRAP".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        for _ in 0..10 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }
        let echo_tex = player.render_to_texture(handle).unwrap();
        let echo_rgba = readback_rgba(&device, &queue, &echo_tex);
        let echo_diff = count_diff_pixels(&base_rgba, &echo_rgba);
        state.echo_caller = None;
        for _ in 0..2 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }

        // 3. MissionNotifications / MissionFeedbackController fanfare (`Accepted` `"Reveal"`).
        state.mission_fanfare = Some(MissionFanfareHudState {
            kind: MissionFanfareKind::Accepted,
            mission_title: "SYNTH MY FIRST GUN".to_string(),
            detail_text: Some("Follow Claptrap".to_string()),
            sequence_id: 1,
        });
        for _ in 0..16 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }
        let mission_tex = player.render_to_texture(handle).unwrap();
        let mission_rgba = readback_rgba(&device, &queue, &mission_tex);
        let mission_diff = count_diff_pixels(&base_rgba, &mission_rgba);

        println!(
            "STORY-A1 wgpu real HUD.swf: world_discovery_diff={disc_diff} echo_caller_diff={echo_diff} mission_fanfare_diff={mission_diff}"
        );
        assert!(
            disc_diff > 500,
            "expected >500 diff pixels for p1.WorldDiscovery, got {disc_diff}"
        );
        assert!(
            echo_diff > 500,
            "expected >500 diff pixels for p1.minimapEcho.echo, got {echo_diff}"
        );
        assert!(
            mission_diff > 500,
            "expected >500 diff pixels for p1.MissionNotifications fanfare, got {mission_diff}"
        );

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert!(
            errors.lock().unwrap().is_empty(),
            "unexpected wgpu errors: {:?}",
            errors.lock().unwrap()
        );
    }

    #[test]
    fn tools_use_prompt_configures_autosize_and_wordwrap_before_setting_desc() {
        // Synthetic 1-frame SWF where `p1.tools` is a real MovieClip with a real child TextField
        // `desc` (`createTextField`, authored with `wordWrap = true`, `autoSize = "none"`),
        // exercising the full `None -> Some -> Some -> None -> Some` lifecycle where `p1.tools.desc`
        // is shadowed by an own String property on every hide/prompt write (AGENTS.md rule 9;
        // lane PERF-4, AI-assisted (Antigravity / Gemini 4 Neon)).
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

        fn push_str(buf: &mut Vec<u8>, s: &str) {
            let mut p = Vec::with_capacity(s.len() + 2);
            p.push(0);
            p.extend_from_slice(s.as_bytes());
            p.push(0);
            buf.push(OP_PUSH);
            buf.extend_from_slice(&(p.len() as u16).to_le_bytes());
            buf.extend_from_slice(&p);
        }
        fn push_i32(buf: &mut Vec<u8>, v: i32) {
            let mut p = [0u8; 5];
            p[0] = 7;
            p[1..5].copy_from_slice(&v.to_le_bytes());
            buf.push(OP_PUSH);
            buf.extend_from_slice(&5u16.to_le_bytes());
            buf.extend_from_slice(&p);
        }
        fn push_bool(buf: &mut Vec<u8>, v: bool) {
            let p = [5u8, u8::from(v)];
            buf.push(OP_PUSH);
            buf.extend_from_slice(&2u16.to_le_bytes());
            buf.extend_from_slice(&p);
        }

        let mut a = Vec::new();
        // _root.createEmptyMovieClip("p1", 1)
        push_i32(&mut a, 1);
        push_str(&mut a, "p1");
        push_i32(&mut a, 2);
        push_str(&mut a, "_root");
        a.push(OP_GET_VAR);
        push_str(&mut a, "createEmptyMovieClip");
        a.push(OP_CALL_METHOD);
        a.push(OP_POP);

        // _root.p1.createEmptyMovieClip("tools", 1)
        push_i32(&mut a, 1);
        push_str(&mut a, "tools");
        push_i32(&mut a, 2);
        push_str(&mut a, "_root");
        a.push(OP_GET_VAR);
        push_str(&mut a, "p1");
        a.push(OP_GET_MEMBER);
        push_str(&mut a, "createEmptyMovieClip");
        a.push(OP_CALL_METHOD);
        a.push(OP_POP);

        // _root.p1.tools.use = {}
        push_str(&mut a, "_root");
        a.push(OP_GET_VAR);
        push_str(&mut a, "p1");
        a.push(OP_GET_MEMBER);
        push_str(&mut a, "tools");
        a.push(OP_GET_MEMBER);
        push_str(&mut a, "use");
        push_i32(&mut a, 0);
        a.push(OP_INIT_OBJECT);
        a.push(OP_SET_MEMBER);

        // Helper macro-like bytecode: inside `gotoAndStop(f)`, record `this.frame = f` and
        // recreate a fresh child TextField `desc` with authored `wordWrap = true`, `autoSize = "none"`
        // (matching `UI_HUD.HUD` removing `EditText 572` on frame 1 `"none"` and instantiating a
        // fresh TextField on frames 2..=59).
        let mut body = Vec::new();
        push_str(&mut body, "this");
        body.push(OP_GET_VAR);
        push_str(&mut body, "frame");
        push_str(&mut body, "f");
        body.push(OP_GET_VAR);
        body.push(OP_SET_MEMBER);
        // this.createTextField("desc", 1, 0, 0, 120, 24)
        push_i32(&mut body, 24);
        push_i32(&mut body, 120);
        push_i32(&mut body, 0);
        push_i32(&mut body, 0);
        push_i32(&mut body, 1);
        push_str(&mut body, "desc");
        push_i32(&mut body, 6);
        push_str(&mut body, "this");
        body.push(OP_GET_VAR);
        push_str(&mut body, "createTextField");
        body.push(OP_CALL_METHOD);
        // Store the freshly created TextField DisplayObject in `this.desc_tf` so the test can
        // inspect its real `wordWrap` and `autoSize` properties even after `this["desc"] = text`
        // shadows the DisplayObject name!
        push_str(&mut body, "this");
        body.push(OP_GET_VAR);
        push_str(&mut body, "desc_tf");
        // Stack has [tf, this, "desc_tf"] -> reorder cleanly by reading `this.createTextField` return via local var.
        // Simpler: drop return, recreate via `tf = this.createTextField(...)` by assigning `this.desc_tf = this.createTextField(...)` directly!
        body.clear();
        push_str(&mut body, "this");
        body.push(OP_GET_VAR);
        push_str(&mut body, "frame");
        push_str(&mut body, "f");
        body.push(OP_GET_VAR);
        body.push(OP_SET_MEMBER);

        push_str(&mut body, "this");
        body.push(OP_GET_VAR);
        push_str(&mut body, "desc_tf");
        push_i32(&mut body, 24);
        push_i32(&mut body, 120);
        push_i32(&mut body, 0);
        push_i32(&mut body, 0);
        push_i32(&mut body, 1);
        push_str(&mut body, "desc");
        push_i32(&mut body, 6);
        push_str(&mut body, "this");
        body.push(OP_GET_VAR);
        push_str(&mut body, "createTextField");
        body.push(OP_CALL_METHOD);
        body.push(OP_SET_MEMBER);

        // this.desc_tf.wordWrap = true; this.desc_tf.autoSize = "none";
        push_str(&mut body, "this");
        body.push(OP_GET_VAR);
        push_str(&mut body, "desc_tf");
        body.push(OP_GET_MEMBER);
        push_str(&mut body, "wordWrap");
        push_bool(&mut body, true);
        body.push(OP_SET_MEMBER);

        push_str(&mut body, "this");
        body.push(OP_GET_VAR);
        push_str(&mut body, "desc_tf");
        body.push(OP_GET_MEMBER);
        push_str(&mut body, "autoSize");
        push_str(&mut body, "none");
        body.push(OP_SET_MEMBER);
        body.push(OP_RETURN);

        push_str(&mut a, "_root");
        a.push(OP_GET_VAR);
        push_str(&mut a, "p1");
        a.push(OP_GET_MEMBER);
        push_str(&mut a, "tools");
        a.push(OP_GET_MEMBER);
        push_str(&mut a, "gotoAndStop");
        let mut fn_hdr = Vec::new();
        fn_hdr.push(0);
        fn_hdr.extend_from_slice(&1u16.to_le_bytes());
        fn_hdr.extend_from_slice(b"f\0");
        fn_hdr.extend_from_slice(&(body.len() as u16).to_le_bytes());
        a.push(OP_DEFINE_FUNCTION);
        a.extend_from_slice(&(fn_hdr.len() as u16).to_le_bytes());
        a.extend_from_slice(&fn_hdr);
        a.extend_from_slice(&body);
        a.push(OP_SET_MEMBER);
        a.push(OP_END);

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
            Tag::DoAction(&a),
            Tag::ShowFrame,
        ];
        let mut swf_bytes = Vec::new();
        swf::write_swf(&header, &tags, &mut swf_bytes).expect("synthetic tools SWF");

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", swf_bytes))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        // Step 1: Initial boot tick with `use_prompt: None` writes own property `p1.tools["desc"] = ""`
        // (shadowing the DisplayObject child `desc` in Ruffle AVM1).
        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.tools.frame").unwrap(),
            AsValue::String("none".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc").unwrap(),
            AsValue::String(String::new())
        );

        // Step 2: Transition `None -> Some("[E] Talk to Claptrap")` must delete the shadowing own
        // String property first so `wordWrap = false` and `autoSize = "left"` mutate the real
        // child TextField (`desc_tf`), then write the bound prompt text.
        state.set_interact_prompt_text(Some("[E] Talk to Claptrap"));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.tools.frame").unwrap(),
            AsValue::String("talk".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc_tf.wordWrap").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc_tf.autoSize").unwrap(),
            AsValue::String("left".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc").unwrap(),
            AsValue::String("[E] TALK".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools._visible").unwrap(),
            AsValue::Bool(true)
        );

        // Step 3: Transition `Some -> Some` (re-shadowed by the previous prompt string!) must
        // delete the own String property again and configure the freshly instantiated TextField.
        state.set_interact_prompt_text(Some("[E] Catch-A-Ride: Deploy Outrunner"));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc_tf.wordWrap").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc_tf.autoSize").unwrap(),
            AsValue::String("left".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc").unwrap(),
            AsValue::String("[E] CATCH-A-RIDE: DEPLOY OUTRUNNER".to_string())
        );

        // Step 4: Transition `Some -> None` hides `p1.tools` and clears `desc`, and a subsequent
        // `None -> Some` re-configures `wordWrap = false` and `autoSize = "left"` on the fresh TextField.
        state.set_interact_prompt_text(None);
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.tools.frame").unwrap(),
            AsValue::String("none".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools._visible").unwrap(),
            AsValue::Bool(false)
        );

        state.set_interact_prompt_text(Some("[E] Open Claptrap's Locker"));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc_tf.wordWrap").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc_tf.autoSize").unwrap(),
            AsValue::String("left".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc").unwrap(),
            AsValue::String("[E] OPEN CLAPTRAP'S LOCKER".to_string())
        );
    }

    #[test]
    fn use_prompt_inference_matches_bl2_icons_and_uppercase_style() {
        // Doors and switches use the pointing-hand `"use"` icon (NOT loot-chest `"open"`) and crisp ALL CAPS.
        let open_door = UsePromptState::infer_from_prompt("[E] Open Door");
        assert_eq!(open_door.frame, "use");
        assert_eq!(open_door.text, "[E] OPEN");

        let close_door = UsePromptState::infer_from_prompt("[E] Close Door");
        assert_eq!(close_door.frame, "use");
        assert_eq!(close_door.text, "[E] CLOSE");

        let breaker = UsePromptState::infer_from_prompt("[E] Flip Breaker");
        assert_eq!(breaker.frame, "use");
        assert_eq!(breaker.text, "[E] FLIP BREAKER");

        // Loot containers keep the chest `"open"` icon with ALL CAPS display text.
        let chest = UsePromptState::infer_from_prompt("[E] Open Gun Cabinet");
        assert_eq!(chest.frame, "open");
        assert_eq!(chest.text, "[E] OPEN GUN CABINET");

        // Locked doors use `"cannotUse"` (frame 14).
        let locked = UsePromptState::infer_from_prompt("[LOCKED] Power Required");
        assert_eq!(locked.frame, "cannotUse");
        assert_eq!(locked.text, "[LOCKED] POWER REQUIRED");

        // NPC talk and Fast Travel match BL2's concise `[E] TALK` and `[E] TRAVEL`.
        let talk = UsePromptState::infer_from_prompt("[E] Talk to Claptrap");
        assert_eq!(talk.frame, "talk");
        assert_eq!(talk.text, "[E] TALK");

        let travel = UsePromptState::infer_from_prompt("[E] Fast Travel");
        assert_eq!(travel.frame, "computer");
        assert_eq!(travel.text, "[E] TRAVEL");
    }

    #[test]
    fn hud_minimap_layout_matches_live_verified_minimap_js_rules() {
        let state = HudMinimapState {
            player_x: 1250.0,
            player_y: 2500.0,
            yaw_deg: 0.0,
            icons: vec![HudMinimapIcon {
                kind: HudMinimapIconKind::Objective,
                x: 1250.0 + 12_000.0,
                y: 2500.0,
            }],
        };
        let static_icons = vec![HudMinimapIcon {
            kind: HudMinimapIconKind::Shop,
            x: 1250.0,
            y: 2500.0 + 1250.0,
        }];
        let layout = compute_hud_minimap_layout(&state, [0.0, 0.0], &static_icons);
        // Scale is 102.4%, yaw 0 -> rotation 0, north sits at top edge (0, -48) + NORTH_OFFSET (-16, -18.8).
        assert!((layout.map_scale - 102.4).abs() < 1e-6);
        assert_eq!(layout.map_rotation, 0.0);
        assert!((layout.north_x - (-16.0)).abs() < 0.06);
        assert!((layout.north_y - (-66.8)).abs() < 0.06);
        // Shop at +1250 uu along +Y -> +10 minimap units on X, visible inside panel.
        assert_eq!(layout.icons.len(), 2);
        let shop = &layout.icons[0];
        assert_eq!(shop.0, "shop0");
        assert_eq!(shop.1, "icon_shop");
        assert!(shop.5, "in-range shop must be visible");
        assert!((shop.3 - 10.0).abs() < 0.06);
        assert!((shop.4 - 0.0).abs() < 0.06);
        // Objective 12,000 uu ahead (+X) clamps to top edge (-48) and scales down:
        // 140 * (1 - (12000 - 6000) / 18000) = 93.33%.
        let obj = &layout.icons[1];
        assert_eq!(obj.0, "objective0");
        assert_eq!(obj.1, "objective clip");
        assert!(obj.5, "objective must stay visible clamped to edge");
        assert!((obj.4 - (-48.0)).abs() < 0.06);
        assert!((obj.6 - 93.33).abs() < 0.02);
    }

    #[test]
    fn native_dialog_subtitle_creates_updates_diff_skips_and_hides() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_story_hud_swf(false),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Setting a subtitle lazily creates both shadow and foreground TextFields with `$WillowBody`.
        state.dialog_subtitle = Some(("Speaker".to_string(), "Synthetic line one.".to_string()));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "__ow_sub_fg._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "__ow_sub_shadow._visible").unwrap(),
            AsValue::Bool(true)
        );
        // Bottom-aligned wide white unbolded `$WillowBody` subtitles with crisp `#000000`
        // outline, NO bold `<b>` wrapping, and NO yellow `#FFE88A` speaker prefix.
        let fg_html = match player.get_variable(handle, "__ow_sub_fg.htmlText").unwrap() {
            AsValue::String(s) => s,
            other => panic!("expected String for __ow_sub_fg.htmlText, got {other:?}"),
        };
        let shadow_html = match player.get_variable(handle, "__ow_sub_shadow.htmlText").unwrap() {
            AsValue::String(s) => s,
            other => panic!("expected String for __ow_sub_shadow.htmlText, got {other:?}"),
        };
        let fg_lower = fg_html.to_ascii_lowercase();
        let sh_lower = shadow_html.to_ascii_lowercase();
        let expected_size = format!("size=\"{SUBTITLE_FONT_SIZE_PX}\"");
        assert!(
            fg_lower.contains("$willowbody")
                && fg_lower.contains(&expected_size)
                && fg_lower.contains("#ffffff")
                && fg_lower.contains(">synthetic line one.<")
                && !fg_lower.contains("<b>"),
            "foreground subtitle HTML must be unbolded white $WillowBody without speaker prefix, got {fg_html:?}"
        );
        assert!(
            sh_lower.contains("$willowbody")
                && sh_lower.contains(&expected_size)
                && sh_lower.contains("#000000")
                && sh_lower.contains(">synthetic line one.<")
                && !sh_lower.contains("<b>"),
            "shadow subtitle HTML must be unbolded black $WillowBody without speaker prefix, got {shadow_html:?}"
        );
        assert!(
            !fg_lower.contains("#ffe88a") && !fg_lower.contains("speaker:") && !sh_lower.contains("speaker:"),
            "subtitle HTML must not render yellow speaker prefix, got fg={fg_html:?}, shadow={shadow_html:?}"
        );
        let plain_text = match player.get_variable(handle, "__ow_sub_fg.text").unwrap() {
            AsValue::String(s) => s,
            other => panic!("expected String for __ow_sub_fg.text, got {other:?}"),
        };
        assert_eq!(
            plain_text.trim_end_matches('\r'),
            "Synthetic line one.",
            "parsed subtitle TextField plain text must contain only the spoken line"
        );
        let fg_x = match player.get_variable(handle, "__ow_sub_fg._x").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_fg._x, got {other:?}"),
        };
        let sh_x = match player.get_variable(handle, "__ow_sub_shadow._x").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_shadow._x, got {other:?}"),
        };
        let fg_w = match player.get_variable(handle, "__ow_sub_fg._width").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_fg._width, got {other:?}"),
        };
        let fg_h = match player.get_variable(handle, "__ow_sub_fg._height").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_fg._height, got {other:?}"),
        };
        let fg_y = match player.get_variable(handle, "__ow_sub_fg._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_fg._y, got {other:?}"),
        };
        let sh_y = match player.get_variable(handle, "__ow_sub_shadow._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_shadow._y, got {other:?}"),
        };
        assert!((fg_x - SUBTITLE_BOX_X).abs() < 0.5, "SUB_X must be {SUBTITLE_BOX_X}, got {fg_x}");
        assert!(
            (sh_x - (SUBTITLE_BOX_X + SUBTITLE_STROKE_OFFSET_PX)).abs() < 0.5,
            "shadow X offset must be +{SUBTITLE_STROKE_OFFSET_PX}, got {sh_x}"
        );
        assert!((fg_w - SUBTITLE_BOX_W).abs() < 0.5, "SUB_W must be {SUBTITLE_BOX_W}, got {fg_w}");
        assert!((fg_h - SUBTITLE_BOX_H).abs() < 0.5, "SUB_H must be {SUBTITLE_BOX_H}, got {fg_h}");
        assert_eq!(
            player.get_variable(handle, "__ow_sub_fg.autoSize").unwrap(),
            AsValue::String("none".to_string()),
            "__ow_sub_fg.autoSize must be locked to \"none\""
        );
        assert_eq!(
            player.get_variable(handle, "__ow_sub_shadow.autoSize").unwrap(),
            AsValue::String("none".to_string()),
            "__ow_sub_shadow.autoSize must be locked to \"none\""
        );
        assert!((fg_y - SUBTITLE_BOX_TOP_Y).abs() < 0.5, "SUB_TOP_Y must be {SUBTITLE_BOX_TOP_Y}, got {fg_y}");
        assert!(
            (sh_y - (SUBTITLE_BOX_TOP_Y + SUBTITLE_STROKE_OFFSET_PX)).abs() < 0.5,
            "shadow Y offset must be +{SUBTITLE_STROKE_OFFSET_PX}, got {sh_y} vs {fg_y}"
        );
        let calls_after_first = driver.avm_calls_total();

        // Identical subtitle on next tick diff-skips with 0 extra AVM1 calls.
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(driver.avm_calls_total(), calls_after_first);

        // Clearing subtitle hides both fields cleanly.
        state.dialog_subtitle = None;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "__ow_sub_fg._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "__ow_sub_shadow._visible").unwrap(),
            AsValue::Bool(false)
        );
    }

    #[test]
    fn native_dialog_subtitle_creates_8_direction_opaque_outline_without_cardinal_gaps() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_story_hud_swf(false),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        state.dialog_subtitle = Some(("Speaker".to_string(), "H I T E O S".to_string()));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        let expected_fields: [(&str, f64, f64); 8] = [
            ("__ow_sub_outline_n", 0.0, -SUBTITLE_STROKE_CARDINAL_OFFSET_PX),
            ("__ow_sub_outline_s", 0.0, SUBTITLE_STROKE_CARDINAL_OFFSET_PX),
            ("__ow_sub_outline_w", -SUBTITLE_STROKE_CARDINAL_OFFSET_PX, 0.0),
            ("__ow_sub_outline_e", SUBTITLE_STROKE_CARDINAL_OFFSET_PX, 0.0),
            ("__ow_sub_outline_ul", -SUBTITLE_STROKE_OFFSET_PX, -SUBTITLE_STROKE_OFFSET_PX),
            ("__ow_sub_outline_ur", SUBTITLE_STROKE_OFFSET_PX, -SUBTITLE_STROKE_OFFSET_PX),
            ("__ow_sub_outline_dl", -SUBTITLE_STROKE_OFFSET_PX, SUBTITLE_STROKE_OFFSET_PX),
            ("__ow_sub_shadow", SUBTITLE_STROKE_OFFSET_PX, SUBTITLE_STROKE_OFFSET_PX),
        ];

        for (name, dx, dy) in expected_fields {
            assert_eq!(
                player.get_variable(handle, &format!("{name}._visible")).unwrap(),
                AsValue::Bool(true),
                "{name} must be visible when subtitle is active"
            );
            let alpha = match player.get_variable(handle, &format!("{name}._alpha")).unwrap() {
                AsValue::Number(v) => v,
                other => panic!("expected Number for {name}._alpha, got {other:?}"),
            };
            assert!(
                (alpha - 100.0).abs() < 0.01,
                "{name}._alpha must be 100.0 opaque jet-black (not 94.0), got {alpha}"
            );
            let x = match player.get_variable(handle, &format!("{name}._x")).unwrap() {
                AsValue::Number(v) => v,
                other => panic!("expected Number for {name}._x, got {other:?}"),
            };
            let y = match player.get_variable(handle, &format!("{name}._y")).unwrap() {
                AsValue::Number(v) => v,
                other => panic!("expected Number for {name}._y, got {other:?}"),
            };
            assert!(
                (x - (SUBTITLE_BOX_X + dx)).abs() < 0.25,
                "{name}._x must equal {} ({dx:+}), got {x}",
                SUBTITLE_BOX_X + dx
            );
            assert!(
                (y - (SUBTITLE_BOX_TOP_Y + dy)).abs() < 0.25,
                "{name}._y must equal {} ({dy:+}), got {y}",
                SUBTITLE_BOX_TOP_Y + dy
            );
            let html = match player.get_variable(handle, &format!("{name}.htmlText")).unwrap() {
                AsValue::String(s) => s,
                other => panic!("expected String for {name}.htmlText, got {other:?}"),
            };
            assert!(
                html.to_ascii_lowercase().contains("#000000"),
                "{name} must render pure #000000 stroke HTML, got {html:?}"
            );
        }

        // Clearing subtitle hides all 8 outline fields and foreground cleanly.
        state.dialog_subtitle = None;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        for (name, _, _) in expected_fields {
            assert_eq!(
                player.get_variable(handle, &format!("{name}._visible")).unwrap(),
                AsValue::Bool(false),
                "{name} must hide when subtitle clears"
            );
        }
        assert_eq!(
            player.get_variable(handle, "__ow_sub_fg._visible").unwrap(),
            AsValue::Bool(false)
        );
    }

    /// Synthetic 1-frame AVM1 SWF for Lane P3-HUD testing: real `_root` + `p1` MovieClips,
    /// pre-ECHO chrome clips (`health`, `shield`, `xpbar`, `levelClassMod`, `character` with
    /// `cooldown.icon.placeholderTexture.loadMovie`, `bullets`, `grenades`, `minimapEcho`,
    /// `MissionNotifications`, `crosshairs`, `tools`), `p1.init`, `p1.ring`, and minimap
    /// `attachMovie` / `toggleFogOfWarBlob` recorders (AGENTS.md rule 9; synthetic fixtures only).
    pub(super) fn build_p3_hud_swf() -> Vec<u8> {
        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_ADD2: u8 = 0x47;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_RETURN: u8 = 0x3E;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
        const OP_PUSH: u8 = 0x96;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;

        struct Asm(Vec<u8>);
        impl Asm {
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
            fn push_bool(&mut self, v: bool) {
                let p = [5u8, u8::from(v)];
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&2u16.to_le_bytes());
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
            fn push_path(&mut self, path: &[&str]) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
            }
            fn init_obj(&mut self, parent: &[&str], name: &str) {
                self.push_path(parent);
                self.push_str(name);
                self.push_i32(0);
                self.op(OP_INIT_OBJECT);
                self.op(OP_SET_MEMBER);
            }
            fn set_num(&mut self, path: &[&str], prop: &str, val: i32) {
                self.push_path(path);
                self.push_str(prop);
                self.push_i32(val);
                self.op(OP_SET_MEMBER);
            }
            fn set_bool(&mut self, path: &[&str], prop: &str, val: bool) {
                self.push_path(path);
                self.push_str(prop);
                self.push_bool(val);
                self.op(OP_SET_MEMBER);
            }
            fn attach_recorder(&mut self, path: &[&str], method: &str, field: &str) {
                let mut body = Asm::new();
                body.push_str("this");
                body.op(OP_GET_VAR);
                body.push_str(field);
                body.push_str("arg");
                body.op(OP_GET_VAR);
                body.op(OP_SET_MEMBER);
                body.op(OP_RETURN);

                self.push_path(path);
                self.push_str(method);
                self.define_fn(&["arg"], &body.0);
                self.op(OP_SET_MEMBER);
            }
        }

        let mut a = Asm::new();
        // _root.createEmptyMovieClip("p1", 1)
        a.push_i32(1);
        a.push_str("p1");
        a.push_i32(2);
        a.push_str("_root");
        a.op(OP_GET_VAR);
        a.push_str("createEmptyMovieClip");
        a.op(OP_CALL_METHOD);
        a.op(OP_POP);

        // Core HUD chrome clips (start `_visible = true`)
        for clip in [
            "health",
            "shield",
            "xpbar",
            "levelClassMod",
            "character",
            "bullets",
            "grenades",
            "minimapEcho",
            "MissionNotifications",
            "crosshairs",
            "tools",
            "triggeredSkills",
            "radial",
            "init",
            "ring",
        ] {
            a.init_obj(&["p1"], clip);
            a.set_bool(&["p1", clip], "_visible", true);
        }
        a.init_obj(&["p1", "crosshairs"], "outer");
        a.set_bool(&["p1", "crosshairs", "outer"], "_visible", true);
        for m in ["Module1", "Module2", "Module3", "Module4", "Module5", "Module6"] {
            a.init_obj(&["p1", "MissionNotifications"], m);
            a.attach_recorder(&["p1", "MissionNotifications", m], "gotoAndPlay", "playFrame");
            a.attach_recorder(&["p1", "MissionNotifications", m], "gotoAndStop", "stopFrame");
            a.init_obj(&["p1", "MissionNotifications", m], "inner");
            a.attach_recorder(
                &["p1", "MissionNotifications", m, "inner"],
                "gotoAndStop",
                "stopFrame",
            );
            a.init_obj(&["p1", "MissionNotifications", m, "inner"], "text");
            a.init_obj(&["p1", "MissionNotifications", m, "inner"], "textbkgd");
        }

        // p1.character recorders
        a.attach_recorder(&["p1", "character"], "gotoAndStop", "stopFrame");
        a.init_obj(&["p1", "character"], "cooldown");
        a.attach_recorder(&["p1", "character", "cooldown"], "gotoAndStop", "stopFrame");
        a.init_obj(&["p1", "character", "cooldown"], "icon");
        a.init_obj(&["p1", "character", "cooldown", "icon"], "placeholderTexture");
        a.attach_recorder(
            &["p1", "character", "cooldown", "icon", "placeholderTexture"],
            "loadMovie",
            "loadedUrl",
        );

        // p1.tools
        a.attach_recorder(&["p1", "tools"], "gotoAndStop", "stopFrame");
        a.init_obj(&["p1", "tools"], "use");

        // p1.init (named banner clips + useful unnamed banner wipe + stray `[ ]` bracket & box clips)
        a.attach_recorder(&["p1", "init"], "gotoAndPlay", "playFrame");
        a.attach_recorder(&["p1", "init"], "gotoAndStop", "stopFrame");
        a.init_obj(&["p1", "init"], "titleText");
        a.set_bool(&["p1", "init", "titleText"], "_visible", true);
        a.init_obj(&["p1", "init"], "textbkgd");
        a.set_bool(&["p1", "init", "textbkgd"], "_visible", true);
        // Useful unnamed header wipe animation (x=22, y=-123, w=500, h=51, tf=19): MUST stay visible.
        a.init_obj(&["p1", "init"], "instance10");
        a.set_bool(&["p1", "init", "instance10"], "_visible", true);
        a.set_num(&["p1", "init", "instance10"], "_x", 22);
        a.set_num(&["p1", "init", "instance10"], "_y", -123);
        a.set_num(&["p1", "init", "instance10"], "_width", 500);
        a.set_num(&["p1", "init", "instance10"], "_height", 51);
        a.set_num(&["p1", "init", "instance10"], "_totalframes", 19);
        a.attach_recorder(&["p1", "init", "instance10"], "gotoAndStop", "stopFrame");
        // Stray `[ ]` corner bracket (x=530, y=-22, w=5, h=5, tf=48): MUST be suppressed.
        a.init_obj(&["p1", "init"], "instance42");
        a.set_bool(&["p1", "init", "instance42"], "_visible", true);
        a.set_num(&["p1", "init", "instance42"], "_x", 530);
        a.set_num(&["p1", "init", "instance42"], "_y", -22);
        a.set_num(&["p1", "init", "instance42"], "_width", 5);
        a.set_num(&["p1", "init", "instance42"], "_height", 5);
        a.set_num(&["p1", "init", "instance42"], "_totalframes", 48);
        a.attach_recorder(&["p1", "init", "instance42"], "gotoAndStop", "stopFrame");
        // Stray lower `[ ]` module icon box (x=429, y=-49, w=207, h=49, nested instance44): MUST be suppressed.
        a.init_obj(&["p1", "init"], "instance43");
        a.set_bool(&["p1", "init", "instance43"], "_visible", true);
        a.set_num(&["p1", "init", "instance43"], "_x", 429);
        a.set_num(&["p1", "init", "instance43"], "_y", -49);
        a.set_num(&["p1", "init", "instance43"], "_width", 207);
        a.set_num(&["p1", "init", "instance43"], "_height", 49);
        a.set_num(&["p1", "init", "instance43"], "_totalframes", 49);
        a.init_obj(&["p1", "init", "instance43"], "instance44");
        a.attach_recorder(&["p1", "init", "instance43"], "gotoAndStop", "stopFrame");

        // p1.ring
        a.attach_recorder(&["p1", "ring"], "gotoAndPlay", "playFrame");
        a.attach_recorder(&["p1", "ring"], "gotoAndStop", "stopFrame");
        for sub in ["health", "shield", "dangerous", "npc", "minibar", "champion"] {
            a.init_obj(&["p1", "ring"], sub);
        }
        a.attach_recorder(&["p1", "ring", "health"], "gotoAndStop", "stopFrame");
        a.init_obj(&["p1", "ring", "health"], "bar");
        a.attach_recorder(&["p1", "ring", "health", "bar"], "gotoAndStop", "stopFrame");
        a.init_obj(&["p1", "ring", "health"], "enemyheal");
        a.attach_recorder(&["p1", "ring", "health", "enemyheal"], "gotoAndStop", "stopFrame");
        a.attach_recorder(&["p1", "ring", "shield"], "gotoAndStop", "stopFrame");
        a.attach_recorder(&["p1", "ring", "dangerous"], "gotoAndStop", "stopFrame");
        a.init_obj(&["p1", "ring", "dangerous"], "ename");
        a.set_num(&["p1", "ring", "dangerous", "ename"], "textWidth", 100);
        a.init_obj(&["p1", "ring", "dangerous"], "elevel");
        a.init_obj(&["p1", "ring", "dangerous"], "TextBkgd");

        // p1.minimapEcho.minimap with `setMapMovie`, `toggleFogOfWarBlob(blob, uncovered)`,
        // `attachMovie(symbol, name, depth)`, `mapPlaceholder._width = 512`, `DirArrow`, `north`, `flash`.
        a.init_obj(&["p1", "minimapEcho"], "minimap");
        a.init_obj(&["p1", "minimapEcho", "minimap"], "mapPlaceholder");
        a.set_num(&["p1", "minimapEcho", "minimap", "mapPlaceholder"], "_width", 512);
        a.init_obj(&["p1", "minimapEcho", "minimap"], "DirArrow");
        a.init_obj(&["p1", "minimapEcho", "minimap"], "north");
        a.init_obj(&["p1", "minimapEcho", "minimap"], "flash");
        a.init_obj(&["p1", "minimapEcho", "minimap"], "fogState");
        a.set_num(&["p1", "minimapEcho", "minimap"], "fogCalls", 0);
        a.init_obj(&["p1", "minimapEcho", "minimap"], "attachedSymbols");
        a.attach_recorder(&["p1", "minimapEcho", "minimap"], "setMapMovie", "mapUrl");

        // toggleFogOfWarBlob(blob, state): this.fogState[blob] = state; this.fogCalls = this.fogCalls + 1;
        {
            let mut body = Asm::new();
            body.push_str("this");
            body.op(OP_GET_VAR);
            body.push_str("fogState");
            body.op(OP_GET_MEMBER);
            body.push_str("blob");
            body.op(OP_GET_VAR);
            body.push_str("st");
            body.op(OP_GET_VAR);
            body.op(OP_SET_MEMBER);

            body.push_str("this");
            body.op(OP_GET_VAR);
            body.push_str("fogCalls");
            body.push_str("this");
            body.op(OP_GET_VAR);
            body.push_str("fogCalls");
            body.op(OP_GET_MEMBER);
            body.push_i32(1);
            body.op(OP_ADD2);
            body.op(OP_SET_MEMBER);
            body.op(OP_RETURN);

            a.push_path(&["p1", "minimapEcho", "minimap"]);
            a.push_str("toggleFogOfWarBlob");
            a.define_fn(&["blob", "st"], &body.0);
            a.op(OP_SET_MEMBER);
        }

        // attachMovie(symbol, name, depth): this.attachedSymbols[name] = symbol; this[name] = {};
        {
            let mut body = Asm::new();
            body.push_str("this");
            body.op(OP_GET_VAR);
            body.push_str("attachedSymbols");
            body.op(OP_GET_MEMBER);
            body.push_str("name");
            body.op(OP_GET_VAR);
            body.push_str("sym");
            body.op(OP_GET_VAR);
            body.op(OP_SET_MEMBER);

            body.push_str("this");
            body.op(OP_GET_VAR);
            body.push_str("name");
            body.op(OP_GET_VAR);
            body.push_i32(0);
            body.op(OP_INIT_OBJECT);
            body.op(OP_SET_MEMBER);
            body.op(OP_RETURN);

            a.push_path(&["p1", "minimapEcho", "minimap"]);
            a.push_str("attachMovie");
            a.define_fn(&["sym", "name", "depth"], &body.0);
            a.op(OP_SET_MEMBER);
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
        let mut swf_bytes = Vec::new();
        swf::write_swf(&header, &tags, &mut swf_bytes).expect("synthetic P3 HUD SWF");
        swf_bytes
    }

    #[test]
    fn native_boss_intro_card_lifecycle_hides_p1_staggers_flavor_and_restores() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        state.dialog_subtitle = Some(("Guide".to_string(), "Synthetic warning.".to_string()));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(!driver.is_boss_intro_active());
        assert_eq!(player.get_variable(handle, "p1._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(
            player.get_variable(handle, "__ow_sub_fg._visible").unwrap(),
            AsValue::Bool(true)
        );

        // 1. progress = 0.06 (< 0.301): title visible (`$WillowCompact`), flavor hidden, p1 & subtitles hidden.
        state.boss_intro_card = Some(BossIntroCardView {
            boss_id: "synth_boss".to_string(),
            title: "SYNTH BEHEMOTH".to_string(),
            tagline: "HEAVY ARTILLERY TEST UNIT".to_string(),
            theme: BossIntroCardTheme::ArcticBeast,
            progress: 0.06,
            freeze_alpha: 0.5,
        });
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(driver.is_boss_intro_active());
        assert_eq!(
            player.get_variable(handle, "p1._visible").unwrap(),
            AsValue::Bool(false),
            "p1 must be hidden while boss intro title card is active"
        );
        assert_eq!(
            player.get_variable(handle, "__ow_sub_fg._visible").unwrap(),
            AsValue::Bool(false),
            "subtitles must be hidden while boss intro title card is active"
        );
        assert_eq!(
            player.get_variable(handle, "__ow_boss_card._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "__ow_boss_card.flavor_group._visible")
                .unwrap(),
            AsValue::Bool(false),
            "flavor tagline must stay hidden before progress >= 0.301"
        );
        let title_html = match player
            .get_variable(handle, "__ow_boss_card.title_group.title_fg.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected String for title_fg.htmlText, got {other:?}"),
        };
        assert!(
            title_html.contains("$WillowCompact") && title_html.contains("SYNTH BEHEMOTH"),
            "title_fg must render in $WillowCompact, got {title_html:?}"
        );

        // 2. progress = 0.50 (>= 0.301): BOTH title and staggered flavor (`$WillowBody`) visible, p1 still hidden.
        state.boss_intro_card.as_mut().unwrap().progress = 0.50;
        state.boss_intro_card.as_mut().unwrap().freeze_alpha = 1.0;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(driver.is_boss_intro_active());
        assert_eq!(
            player.get_variable(handle, "p1._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "__ow_boss_card.flavor_group._visible")
                .unwrap(),
            AsValue::Bool(true),
            "flavor tagline must appear once progress >= 0.301"
        );
        let flavor_html = match player
            .get_variable(handle, "__ow_boss_card.flavor_group.flavor_fg.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected String for flavor_fg.htmlText, got {other:?}"),
        };
        assert!(
            flavor_html.contains("$WillowBody") && flavor_html.contains("HEAVY ARTILLERY TEST UNIT"),
            "flavor_fg must render in $WillowBody, got {flavor_html:?}"
        );

        // 2b. Empty/whitespace tagline keeps `flavor_group._visible = false` even at `progress = 0.50`,
        //     so ONLY the bold `$WillowCompact` boss title banner renders when no verified tagline is set.
        state.boss_intro_card = Some(BossIntroCardView {
            boss_id: "synth_boss_no_tag".to_string(),
            title: "SYNTH WARDEN".to_string(),
            tagline: String::new(),
            theme: BossIntroCardTheme::ArcticBeast,
            progress: 0.50,
            freeze_alpha: 1.0,
        });
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "__ow_boss_card._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "__ow_boss_card.flavor_group._visible")
                .unwrap(),
            AsValue::Bool(false),
            "empty boss tagline must keep flavor_group hidden even at progress >= 0.301"
        );

        // 3. Clearing `boss_intro_card` to `None` hides `__ow_boss_card` and restores `p1._visible = true` + subtitles.
        state.boss_intro_card = None;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(!driver.is_boss_intro_active());
        assert_eq!(
            player.get_variable(handle, "__ow_boss_card._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "__ow_sub_fg._visible").unwrap(),
            AsValue::Bool(true)
        );
    }

    #[test]
    fn action_skill_icon_is_gated_until_level_5() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        // Level 1: `p1.character` hidden and parked on frame 1 (`"none"`), icon NOT loaded.
        let mut state = Bl2HudState::default();
        state.level = 1;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.character._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.character.stopFrame").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player
                .get_variable(
                    handle,
                    "p1.character.cooldown.icon.placeholderTexture.loadedUrl"
                )
                .unwrap(),
            AsValue::Undefined
        );

        // Level 4: still gated.
        state.level = 4;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.character._visible").unwrap(),
            AsValue::Bool(false)
        );

        // Level 5: unlocked! `p1.character` visible on Maya frame 6 with `AA-Siren.swf` loaded.
        state.level = 5;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.character._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.character.stopFrame").unwrap(),
            AsValue::Number(f64::from(MAYA_CHARACTER_FRAME))
        );
        assert_eq!(
            player
                .get_variable(
                    handle,
                    "p1.character.cooldown.icon.placeholderTexture.loadedUrl"
                )
                .unwrap(),
            AsValue::String(MAYA_SKILL_ICON_PATH.to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.character.cooldown.stopFrame")
                .unwrap(),
            AsValue::Number(100.0)
        );
    }

    #[test]
    fn pre_echo_hud_booted_false_hides_chrome_and_keeps_subtitles_and_interact_prompt() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default().with_hud_booted(false);
        state.show_minimap = true;
        state.dialog_subtitle = Some(("Guide".to_string(), "Synthetic pre-ECHO line.".to_string()));
        state.set_interact_prompt_text(Some("[E] Talk to Guide"));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        for clip in [
            "health",
            "shield",
            "xpbar",
            "levelClassMod",
            "character",
            "bullets",
            "grenades",
            "minimapEcho",
            "MissionNotifications",
            "crosshairs",
        ] {
            assert_eq!(
                player
                    .get_variable(handle, &format!("p1.{clip}._visible"))
                    .unwrap(),
                AsValue::Bool(false),
                "pre-ECHO !hud_booted must hide p1.{clip}"
            );
        }
        assert_eq!(
            player.get_variable(handle, "__ow_sub_fg._visible").unwrap(),
            AsValue::Bool(true),
            "world subtitles must stay visible pre-ECHO"
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools._visible").unwrap(),
            AsValue::Bool(true),
            "[E] interact prompt must stay visible pre-ECHO"
        );

        // Boot ECHO HUD -> all active gameplay chrome restores cleanly.
        state.hud_booted = true;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        for clip in [
            "health",
            "shield",
            "xpbar",
            "levelClassMod",
            "character",
            "bullets",
            "grenades",
            "minimapEcho",
            "MissionNotifications",
            "crosshairs",
        ] {
            assert_eq!(
                player
                    .get_variable(handle, &format!("p1.{clip}._visible"))
                    .unwrap(),
                AsValue::Bool(true),
                "hud_booted = true must restore p1.{clip}"
            );
        }
    }

    #[test]
    fn minimap_attaches_enemy_ally_turnin_newmission_icons_and_drives_progressive_fog() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        driver.set_minimap_metadata(HudMinimapMetadata {
            movie_url: "../UI_TacticalMap_Synth/Synth_P.swf".to_string(),
            centre_xy: [0.0, 0.0],
            fog_blobs: vec!["SYNTH_PWDA_0".to_string(), "SYNTH_PWDA_1".to_string()],
            static_icons: Vec::new(),
        });

        let mut state = Bl2HudState::default();
        state.show_minimap = true;
        state.uncovered_fog_blobs = Some(BTreeSet::new());
        state.minimap = Some(HudMinimapState {
            player_x: 0.0,
            player_y: 0.0,
            yaw_deg: 0.0,
            icons: vec![
                HudMinimapIcon {
                    kind: HudMinimapIconKind::Enemy,
                    x: 500.0,
                    y: 250.0,
                },
                HudMinimapIcon {
                    kind: HudMinimapIconKind::Ally,
                    x: -250.0,
                    y: 500.0,
                },
                HudMinimapIcon {
                    kind: HudMinimapIconKind::TurnIn,
                    x: 15_000.0,
                    y: 0.0,
                },
                HudMinimapIcon {
                    kind: HudMinimapIconKind::NewMission,
                    x: 0.0,
                    y: 15_000.0,
                },
            ],
        });
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Verified `UI_HUD/HUD.swf` ExportAsset linkages attached under expected prefixes.
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.attachedSymbols.enemy0")
                .unwrap(),
            AsValue::String("enemy dot".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.attachedSymbols.ally0")
                .unwrap(),
            AsValue::String("coop1".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.attachedSymbols.turnin0")
                .unwrap(),
            AsValue::String("icon_mission turnin".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.attachedSymbols.newmission0")
                .unwrap(),
            AsValue::String("icon_new mission".to_string())
        );
        // Distant TurnIn and NewMission clamp to panel edge and remain visible.
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.turnin0._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.newmission0._visible")
                .unwrap(),
            AsValue::Bool(true)
        );

        // Initial progressive fog attach initializes BOTH blobs to `false` (2 calls).
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.fogState.SYNTH_PWDA_0")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.fogState.SYNTH_PWDA_1")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.fogCalls")
                .unwrap(),
            AsValue::Number(2.0)
        );

        // Steady frame with unchanged fog set issues 0 extra `toggleFogOfWarBlob` calls.
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.fogCalls")
                .unwrap(),
            AsValue::Number(2.0)
        );

        // Discovering `SYNTH_PWDA_0` diff-calls ONLY that one blob (`fogCalls` 2 -> 3).
        state
            .uncovered_fog_blobs
            .as_mut()
            .unwrap()
            .insert("SYNTH_PWDA_0".to_string());
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.fogState.SYNTH_PWDA_0")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.fogState.SYNTH_PWDA_1")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.fogCalls")
                .unwrap(),
            AsValue::Number(3.0)
        );
    }

    #[test]
    fn hud_bootup_enforces_played_init_frames_dedup_and_auto_dismisses_on_timer() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Trigger Weapon bootup (24 fps ceiling 4.8 s).
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Weapon, 1));
        assert!(driver.tick(&mut player, &state, 0.1).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.init.playFrame").unwrap(),
            AsValue::String("weapon".to_string())
        );

        // At 4.0 s (< 4.8 s 24 fps ceiling), Weapon bootup must STILL be playing (not aborted early).
        assert!(driver.tick(&mut player, &state, 4.0).unwrap());
        assert!(driver.is_hud_bootup_playing());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(true)
        );

        // Advance past `Weapon.duration_sec()` (4.8 s) even while caller leaves `hud_bootup` active:
        // `p1.init` must auto-dismiss (`stopFrame == "none"`, `_visible == false`).
        assert!(driver.tick(&mut player, &state, 1.0).unwrap());
        assert!(!driver.is_hud_bootup_playing());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.init.stopFrame").unwrap(),
            AsValue::String("none".to_string())
        );

        // Re-triggering the already-played `"weapon"` label (even with a new sequence_id) must be
        // deduplicated by `PlayedInitFrames` (`NATIVE_HUD_BOOTUP.md:29-30`).
        state.hud_bootup = None;
        assert!(driver.tick(&mut player, &state, 0.3).unwrap());
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Weapon, 2));
        assert!(driver.tick(&mut player, &state, 0.3).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(false),
            "PlayedInitFrames must deduplicate repeated Weapon bootup on same HUD instance"
        );
    }

    #[test]
    fn target_ring_supports_badass_champion_icon_and_smooth_go_fade_transitions() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        driver.set_ring_transitions(true);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Aim at a Badass target -> plays `"go"` and shows `p1.ring.champion._visible = true`.
        state.target_enemy_is_badass = true;
        state.target_enemy = Some(TargetEnemyHudState {
            display_name: "Synth Bruiser".to_string(),
            level: 9,
            health_frac: 0.9,
            shield_frac: 0.0,
            has_shield: false,
            health_kind: EnemyBarHealthKind::Flesh,
            threat: EnemyBarThreatKind::Dangerous,
        });
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.ring.playFrame").unwrap(),
            AsValue::String("go".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.champion._visible").unwrap(),
            AsValue::Bool(true)
        );

        // Clear target -> plays `"fade"` while keeping `_visible = true`, then hides cleanly after fade duration.
        state.target_enemy = None;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.ring.playFrame").unwrap(),
            AsValue::String("fade".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring._visible").unwrap(),
            AsValue::Bool(true)
        );

        // After fade duration elapses, `p1.ring` settles on `"none"` and `_visible = false`.
        assert!(driver.tick(&mut player, &state, 0.5).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.ring.stopFrame").unwrap(),
            AsValue::String("none".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring._visible").unwrap(),
            AsValue::Bool(false)
        );
    }

    #[test]
    fn boot_hides_radial_wheel_and_p1_init_suppresses_unnamed_bracket_subclips() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // `p1.radial` (weapon-switch D-pad wheel) must be hidden on boot when not opened.
        assert_eq!(
            player.get_variable(handle, "p1.radial._visible").unwrap(),
            AsValue::Bool(false),
            "p1.radial weapon-switch wheel must stay hidden on boot"
        );

        // Trigger Weapon bootup (`p1.init` `"weapon"`): stray `[ ]` corner brackets (`instance42`)
        // and lower `[ ]` icon box (`instance43`) must be stopped and hidden, while unnamed header
        // wipe animation (`instance10`) and named `titleText`/`textbkgd` remain visible.
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Weapon, 1));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.instance42._visible")
                .unwrap(),
            AsValue::Bool(false),
            "stray p1.init corner bracket clip must be suppressed"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.instance42.stopFrame")
                .unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.instance43._visible")
                .unwrap(),
            AsValue::Bool(false),
            "stray p1.init lower icon box clip must be suppressed"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.instance43.stopFrame")
                .unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.instance10._visible")
                .unwrap(),
            AsValue::Bool(true),
            "useful unnamed p1.init header wipe clip must remain visible"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.instance10.stopFrame")
                .unwrap(),
            AsValue::Undefined,
            "useful unnamed p1.init header wipe clip must not be stopped"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.titleText._visible")
                .unwrap(),
            AsValue::Bool(true),
            "named p1.init.titleText must remain visible"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.textbkgd._visible")
                .unwrap(),
            AsValue::Bool(true),
            "named p1.init.textbkgd must remain visible"
        );

        // Verify pure geometry classifier across all clip archetypes.
        assert!(is_p1_init_stray_bracket_clip(529.55, -21.9, 4.45, 4.45, Some(48.0), false));
        assert!(is_p1_init_stray_bracket_clip(429.05, -48.85, 206.85, 49.1, Some(49.0), true));
        assert!(!is_p1_init_stray_bracket_clip(21.95, -152.6, 50.0, 51.45, Some(19.0), false));
        assert!(!is_p1_init_stray_bracket_clip(21.95, -122.6, 1089.9, 51.45, Some(19.0), false));
        assert!(!is_p1_init_stray_bracket_clip(655.4, -37.1, 400.95, 21.0, Some(48.0), false));
        assert!(!is_p1_init_stray_bracket_clip(f64::NAN, -22.0, 4.45, 4.45, Some(48.0), false));
    }

    #[test]
    fn subtitle_single_line_65_char_fits_center_band_and_clears_p1_init_warp_and_xp() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        // (a) Synthetic 65-char sentence fits on 1 single page/line centered inside x 270..1010, y 530..570.
        let line_65 = "This synthetic opening caption checks sixty five full characters!";
        assert_eq!(line_65.chars().count(), 65);

        let mut state = Bl2HudState::default();
        state.dialog_subtitle = Some(("SynthGuide".to_string(), line_65.to_string()));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        assert_eq!(driver.active_subtitle_page_count(), 1);
        assert_eq!(driver.active_subtitle_page_index(), Some(0));
        assert!(!driver.has_active_subtitle_pagination());

        let fg_x = match player.get_variable(handle, "__ow_sub_fg._x").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_fg._x, got {other:?}"),
        };
        let fg_w = match player.get_variable(handle, "__ow_sub_fg._width").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_fg._width, got {other:?}"),
        };
        let fg_y = match player.get_variable(handle, "__ow_sub_fg._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_fg._y, got {other:?}"),
        };
        let fg_h = match player.get_variable(handle, "__ow_sub_fg._height").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_fg._height, got {other:?}"),
        };
        assert!((fg_x - SUBTITLE_BOX_X).abs() < 0.5);
        assert!((fg_w - SUBTITLE_BOX_W).abs() < 0.5);
        assert!(((fg_x + fg_w * 0.5) - 640.0).abs() < 0.5, "subtitle box must be centered at x=640");
        assert!((fg_y - SUBTITLE_BOX_TOP_Y).abs() < 0.5, "SUB_TOP_Y must be {SUBTITLE_BOX_TOP_Y}, got {fg_y}");
        assert!((fg_h - SUBTITLE_BOX_H).abs() < 0.5, "SUB_H must be {SUBTITLE_BOX_H}, got {fg_h}");

        // Bottom-aligned anchor keeps 1-line subtitles 28 px below `p1.init` (`546.0`) and clamps
        // multi-line captions cleanly below `p1.init` (`SUBTITLE_MIN_TOP_Y = 526.0 > 518.0`) and
        // above the XP bar.
        let y_1line = subtitle_box_y_for_text_height(SUBTITLE_SINGLE_LINE_HEIGHT_PX);
        let y_2line = subtitle_box_y_for_text_height(SUBTITLE_MAX_TEXT_HEIGHT_PX);
        let y_3line = subtitle_box_y_for_text_height(87.0);
        assert!(
            (y_1line - 546.0).abs() < 1e-6,
            "1-line band must be 546.0, got {y_1line}"
        );
        assert!(y_2line >= SUBTITLE_MIN_TOP_Y && y_2line > P1_INIT_CYAN_BAR_BOTTOM_Y);
        assert!(y_3line >= SUBTITLE_MIN_TOP_Y && y_3line + 87.0 < 618.0);

        // Extreme / non-finite heights must NEVER breach `SUBTITLE_MIN_TOP_Y` or turn negative.
        for extreme in [
            0.0,
            -1.0,
            SUBTITLE_SINGLE_LINE_HEIGHT_PX,
            150.0,
            700.0,
            f64::MAX,
            f64::NAN,
            f64::INFINITY,
        ] {
            let y = subtitle_box_y_for_text_height(extreme);
            assert!(
                y.is_finite() && y >= SUBTITLE_MIN_TOP_Y && y <= SUBTITLE_BOTTOM_Y,
                "subtitle_box_y_for_text_height({extreme}) must stay finite in [{SUBTITLE_MIN_TOP_Y}, {SUBTITLE_BOTTOM_Y}], got {y}"
            );
        }
        assert_eq!(subtitle_box_y_for_text_height(0.0), SUBTITLE_BOX_TOP_Y);
        assert_eq!(subtitle_box_y_for_text_height(-1.0), SUBTITLE_BOX_TOP_Y);
        assert_eq!(subtitle_box_y_for_text_height(f64::NAN), SUBTITLE_BOX_TOP_Y);
        assert_eq!(subtitle_box_y_for_text_height(f64::INFINITY), SUBTITLE_BOX_TOP_Y);
        assert_eq!(subtitle_box_y_for_text_height(150.0), SUBTITLE_MIN_TOP_Y);
        assert_eq!(subtitle_box_y_for_text_height(700.0), SUBTITLE_MIN_TOP_Y);
        assert_eq!(subtitle_box_y_for_text_height(f64::MAX), SUBTITLE_MIN_TOP_Y);

        // Using `$WillowBody` measured metrics, centered at x = 640: horizontal glyph span fits
        // inside 270..1010 and vertical 1-line span sits inside y = 540..576 (28 px below p1.init).
        let center_x = fg_x + fg_w * 0.5;
        let measured_65ch_w = 662.0_f64;
        let measured_1line_h = SUBTITLE_SINGLE_LINE_HEIGHT_PX;
        let glyph_x0 = center_x - measured_65ch_w * 0.5;
        let glyph_x1 = center_x + measured_65ch_w * 0.5;
        let glyph_y0 = fg_y;
        let glyph_y1 = fg_y + measured_1line_h;
        assert!(
            glyph_x0 >= 270.0 && glyph_x1 <= 1010.0,
            "65-char centered line ({glyph_x0}..{glyph_x1}) must sit inside x 270..1010"
        );
        assert!(
            glyph_y0 >= 540.0 && glyph_y1 <= 576.0,
            "1-line subtitle ({glyph_y0}..{glyph_y1}) must sit inside y 540..576"
        );

        // (c) Minimum top Y clears p1.init's cyan progress strip (<= 518.0), subtitle box clears
        // all 5 Hud3dWarp regions (including Region 4 x1 = 180.0), and stays strictly above the XP bar.
        assert!((SUBTITLE_BOX_X - 190.0).abs() < 1e-6);
        assert!((SUBTITLE_BOX_W - 900.0).abs() < 1e-6);
        assert!((SUBTITLE_BOX_H - 68.0).abs() < 1e-6);
        assert_eq!(SUBTITLE_FONT_SIZE_PX, 20);
        assert_eq!(SUBTITLE_MAX_VISIBLE_LINES, 2);
        assert!((SUBTITLE_MAX_TEXT_HEIGHT_PX - 58.0).abs() < 1e-6);
        assert!((P1_INIT_CYAN_BAR_BOTTOM_Y - 518.0).abs() < 1e-6);
        assert!((SUBTITLE_MIN_TOP_Y - 526.0).abs() < 1e-6);
        assert_eq!(SUBTITLE_MAX_PAGE_CHARS, 104);
        assert!(
            SUBTITLE_MIN_TOP_Y > P1_INIT_CYAN_BAR_BOTTOM_Y,
            "subtitle ceiling ({SUBTITLE_MIN_TOP_Y}) must clear p1.init cyan strip (<= {P1_INIT_CYAN_BAR_BOTTOM_Y})"
        );
        let warp = crate::ui::Hud3dWarp::default_bl2_gameplay();
        let warp_bottom_y0 = f64::from(warp.regions()[0].region.stage_rect[1]);
        assert!((warp_bottom_y0 - 618.0).abs() < 0.5);
        assert!(
            warp.clears_stage_rect([
                SUBTITLE_BOX_X,
                SUBTITLE_MIN_TOP_Y,
                SUBTITLE_BOX_X + SUBTITLE_BOX_W,
                SUBTITLE_MIN_TOP_Y + SUBTITLE_BOX_H,
            ]),
            "subtitle box must have zero overlap with every Hud3dWarp region"
        );
        let two_line_ink_bottom_y = subtitle_box_y_for_text_height(SUBTITLE_MAX_TEXT_HEIGHT_PX)
            + SUBTITLE_MAX_TEXT_HEIGHT_PX;
        assert!(
            two_line_ink_bottom_y < warp_bottom_y0,
            "2-line subtitle ink bottom ({two_line_ink_bottom_y}) must stay above Hud3dWarp y0 ({warp_bottom_y0})"
        );
        assert!(
            SUBTITLE_MIN_TOP_Y + SUBTITLE_BOX_H < HUD_XP_BAR_TOP_Y,
            "full subtitle box bottom ({}) must stay above XP bar ({HUD_XP_BAR_TOP_Y})",
            SUBTITLE_MIN_TOP_Y + SUBTITLE_BOX_H
        );
    }

    #[test]
    fn subtitle_long_260_char_caption_paginates_with_zero_dropped_words_and_advances_over_time() {
        let caption = "Synthetic scout log alpha reports calm winds across the northern glacier shelf today. \
            Relay tower two has restored short-range telemetry along the frozen ridge line for travelers. \
            Proceed carefully past the supply locker before daylight fades over the valley.";
        let normalized = normalize_subtitle_whitespace(caption);
        assert!(
            normalized.chars().count() >= 255 && normalized.chars().count() <= 270,
            "synthetic test caption should be ~260 chars, got {}",
            normalized.chars().count()
        );

        // Pure pagination invariants: clean sentence split, bounded page length, zero dropped words.
        let pages = paginate_subtitle_text(&normalized, SUBTITLE_MAX_PAGE_CHARS);
        assert!(pages.len() >= 2, "260-char caption must split into >= 2 pages, got {pages:?}");
        for page in &pages {
            assert!(
                page.chars().count() <= SUBTITLE_MAX_PAGE_CHARS,
                "page exceeded budget ({} > {SUBTITLE_MAX_PAGE_CHARS}): {page:?}",
                page.chars().count()
            );
        }
        assert_eq!(
            pages.join(" "),
            normalized,
            "pagination must preserve 100% of words in exact order with zero drops"
        );
        assert!(
            pages[0].ends_with('.'),
            "multi-sentence caption should prefer clean sentence boundary, got {:?}",
            pages[0]
        );

        // Clause-boundary, word-boundary, and single-long-token edge cases preserve every word.
        let clause_line = "Synthetic clause alpha stretches past one hundred characters with steady pacing, \
            while synthetic clause beta continues through the icy ridge corridor without a period anywhere inside the full message text";
        let clause_pages = paginate_subtitle_text(clause_line, 120);
        assert!(clause_pages.len() >= 2);
        assert_eq!(clause_pages.join(" "), normalize_subtitle_whitespace(clause_line));
        assert!(clause_pages[0].ends_with(','), "should break at comma clause boundary, got {:?}", clause_pages[0]);

        let unpunctuated = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega";
        let word_pages = paginate_subtitle_text(unpunctuated, 60);
        assert!(word_pages.len() >= 2);
        assert_eq!(word_pages.join(" "), normalize_subtitle_whitespace(unpunctuated));

        let unbreakable = "X".repeat(250);
        assert_eq!(paginate_subtitle_text(&unbreakable, 195), vec![unbreakable]);

        // Proportional timing check.
        let total_dur = 6.0_f32;
        let ends = compute_subtitle_page_end_secs(&pages, total_dur);
        assert_eq!(ends.len(), pages.len());
        assert!((ends[ends.len() - 1] - total_dur).abs() < 1e-4);
        let expected_first_end = total_dur
            * (pages[0].chars().count() as f32
                / pages.iter().map(|p| p.chars().count()).sum::<usize>() as f32);
        assert!(
            (ends[0] - expected_first_end).abs() < 1e-3,
            "first page duration must be proportional to char count: got {}, expected {expected_first_end}",
            ends[0]
        );

        // End-to-end Ruffle driver test: advances across pages over time and displays 100% of words.
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        state.dialog_subtitle = Some(("SynthScout".to_string(), normalized.clone()));
        state.dialog_subtitle_duration_sec = Some(total_dur);

        assert!(driver.tick(&mut player, &state, 0.0).unwrap());
        assert_eq!(driver.active_subtitle_page_count(), pages.len());
        assert_eq!(driver.active_subtitle_page_index(), Some(0));
        assert!(driver.has_active_subtitle_pagination());

        let mut seen_pages = Vec::new();
        let read_sub = |p: &mut RuffleMoviePlayer| -> String {
            match p.get_variable(handle, "__ow_sub_fg.text").unwrap() {
                AsValue::String(s) => s.trim_end_matches('\r').to_string(),
                other => panic!("expected String for __ow_sub_fg.text, got {other:?}"),
            }
        };
        seen_pages.push(read_sub(&mut player));
        assert_eq!(seen_pages[0], pages[0]);

        // Step in 0.25 s increments through the full 6.0 s caption duration.
        for _ in 0..24 {
            assert!(driver.tick(&mut player, &state, 0.25).unwrap());
            let cur = read_sub(&mut player);
            if seen_pages.last().map(String::as_str) != Some(cur.as_str()) {
                seen_pages.push(cur);
            }
        }

        assert_eq!(
            seen_pages, pages,
            "driver must display every paginated segment in order across caption duration"
        );
        assert_eq!(seen_pages.join(" "), normalized);
        assert_eq!(driver.active_subtitle_page_index(), Some(pages.len() - 1));
        assert!(
            !driver.has_active_subtitle_pagination(),
            "final page must clear active pagination flag so HUD returns to idle cadence"
        );

        // Once settled on final page, identical ticks diff-skip with 0 extra AVM1 calls.
        let calls_settled = driver.avm_calls_total();
        assert!(driver.tick(&mut player, &state, 0.25).unwrap());
        assert_eq!(driver.avm_calls_total(), calls_settled);
    }

    #[test]
    fn l6_4_mission_tracker_disables_wordwrap_widens_field_and_preserves_right_anchor() {
        // Synthetic 1-frame SWF with an embedded synthetic `DefineFont3` (`SynthMono`, 100% invented
        // fixed-advance ASCII glyph metrics) and real `createTextField` children inside
        // `p1.MissionNotifications.Module1..6.inner` authored with narrow fixed width
        // (`_x = 180, _width = 108`, right edge `288`), `wordWrap = true`, `multiline = true`,
        // `autoSize = "none"` — verifying that `apply_mission_tracker` disables wrapping,
        // keeps 30-char and 36-char synthetic objectives on one single line without mid-word split,
        // preserves the right edge anchor, and widens `textbkgd._width` (AGENTS.md rule 9;
        // lane L6-4, AI-assisted (Antigravity / Gemini 4 Neon)).
        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_RETURN: u8 = 0x3E;
        const OP_NEW_OBJECT: u8 = 0x40;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
        const OP_PUSH: u8 = 0x96;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;

        fn push_str(out: &mut Vec<u8>, s: &str) {
            out.push(OP_PUSH);
            let len = (1 + s.len() + 1) as u16;
            out.extend_from_slice(&len.to_le_bytes());
            out.push(0);
            out.extend_from_slice(s.as_bytes());
            out.push(0);
        }
        fn push_i32(out: &mut Vec<u8>, n: i32) {
            out.push(OP_PUSH);
            out.extend_from_slice(&5u16.to_le_bytes());
            out.push(7);
            out.extend_from_slice(&n.to_le_bytes());
        }
        fn push_bool(out: &mut Vec<u8>, b: bool) {
            out.push(OP_PUSH);
            out.extend_from_slice(&2u16.to_le_bytes());
            out.push(5);
            out.push(u8::from(b));
        }
        fn emit_path_get(out: &mut Vec<u8>, path: &[&str]) {
            push_str(out, path[0]);
            out.push(OP_GET_VAR);
            for seg in &path[1..] {
                push_str(out, seg);
                out.push(OP_GET_MEMBER);
            }
        }
        fn emit_create_clip(out: &mut Vec<u8>, parent: &[&str], name: &str, depth: i32) {
            push_i32(out, depth);
            push_str(out, name);
            push_i32(out, 2);
            emit_path_get(out, parent);
            push_str(out, "createEmptyMovieClip");
            out.push(OP_CALL_METHOD);
            out.push(OP_POP);
        }
        fn emit_attach_frame_recorder(out: &mut Vec<u8>, target: &[&str]) {
            let mut body = Vec::new();
            push_str(&mut body, "this");
            body.push(OP_GET_VAR);
            push_str(&mut body, "frame");
            push_str(&mut body, "f");
            body.push(OP_GET_VAR);
            body.push(OP_SET_MEMBER);
            body.push(OP_RETURN);

            emit_path_get(out, target);
            push_str(out, "gotoAndStop");
            let mut hdr = Vec::new();
            hdr.push(0);
            hdr.extend_from_slice(&1u16.to_le_bytes());
            hdr.extend_from_slice(b"f\0");
            hdr.extend_from_slice(&(body.len() as u16).to_le_bytes());
            out.push(OP_DEFINE_FUNCTION);
            out.extend_from_slice(&(hdr.len() as u16).to_le_bytes());
            out.extend_from_slice(&hdr);
            out.extend_from_slice(&body);
            out.push(OP_SET_MEMBER);
        }

        let mut a = Vec::new();
        // _root.synthFmt = new TextFormat("$WillowBody", 16)
        emit_path_get(&mut a, &["_root"]);
        push_str(&mut a, "synthFmt");
        push_i32(&mut a, 16);
        push_str(&mut a, "$WillowBody");
        push_i32(&mut a, 2);
        push_str(&mut a, "TextFormat");
        a.push(OP_NEW_OBJECT);
        a.push(OP_SET_MEMBER);

        emit_create_clip(&mut a, &["_root"], "p1", 1);
        emit_create_clip(&mut a, &["_root", "p1"], "MissionNotifications", 1);

        for k in 1..=TRACKER_MODULE_COUNT {
            let m = format!("Module{k}");
            emit_create_clip(&mut a, &["_root", "p1", "MissionNotifications"], &m, k as i32);
            emit_attach_frame_recorder(&mut a, &["_root", "p1", "MissionNotifications", &m]);
            emit_create_clip(&mut a, &["_root", "p1", "MissionNotifications", &m], "inner", 1);
            emit_attach_frame_recorder(
                &mut a,
                &["_root", "p1", "MissionNotifications", &m, "inner"],
            );

            // Create a real narrow TextField `text` at x=180, w=108 (right edge=288) with
            // `embedFonts = true`, `wordWrap = true`, `multiline = true`, `autoSize = "none"`.
            push_i32(&mut a, 26);
            push_i32(&mut a, 108);
            push_i32(&mut a, 2);
            push_i32(&mut a, 180);
            push_i32(&mut a, 4);
            push_str(&mut a, "text");
            push_i32(&mut a, 6);
            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner"]);
            push_str(&mut a, "createTextField");
            a.push(OP_CALL_METHOD);
            a.push(OP_POP);

            for (prop, val_bool) in [("embedFonts", true), ("wordWrap", true), ("multiline", true)] {
                emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner", "text"]);
                push_str(&mut a, prop);
                push_bool(&mut a, val_bool);
                a.push(OP_SET_MEMBER);
            }
            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner", "text"]);
            push_str(&mut a, "autoSize");
            push_str(&mut a, "none");
            a.push(OP_SET_MEMBER);

            // text.setNewTextFormat(_root.synthFmt)
            emit_path_get(&mut a, &["_root", "synthFmt"]);
            push_i32(&mut a, 1);
            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner", "text"]);
            push_str(&mut a, "setNewTextFormat");
            a.push(OP_CALL_METHOD);
            a.push(OP_POP);

            // Create `textbkgd` mock object with initial `_width = 120`.
            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner"]);
            push_str(&mut a, "textbkgd");
            push_i32(&mut a, 0);
            a.push(OP_INIT_OBJECT);
            a.push(OP_SET_MEMBER);
            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner", "textbkgd"]);
            push_str(&mut a, "_width");
            push_i32(&mut a, 120);
            a.push(OP_SET_MEMBER);
        }
        a.push(OP_END);

        let synth_glyphs: Vec<swf::Glyph> = (32u16..=126)
            .map(|code| swf::Glyph {
                shape_records: Vec::new(),
                code,
                advance: 12_000,
                bounds: Some(Rectangle {
                    x_min: Twips::ZERO,
                    x_max: Twips::new(10_000),
                    y_min: Twips::new(-14_000),
                    y_max: Twips::new(2_000),
                }),
            })
            .collect();
        let synth_font = swf::Font {
            version: 3,
            id: 1,
            name: swf::SwfStr::from_utf8_str("$WillowBody"),
            language: swf::Language::Latin,
            layout: Some(swf::FontLayout {
                ascent: 16_384,
                descent: 4_096,
                leading: 2_048,
                kerning: Vec::new(),
            }),
            glyphs: synth_glyphs,
            flags: swf::FontFlag::HAS_LAYOUT | swf::FontFlag::HAS_WIDE_CODES,
        };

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
            Tag::DefineFont2(Box::new(synth_font)),
            Tag::ExportAssets(vec![swf::ExportedAsset {
                id: 1,
                name: swf::SwfStr::from_utf8_str("$WillowBody"),
            }]),
            Tag::DoAction(&a),
            Tag::ShowFrame,
        ];
        let mut swf_bytes = Vec::new();
        swf::write_swf(&header, &tags, &mut swf_bytes).expect("synthetic mission tracker SWF");

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", swf_bytes))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let read_num = |p: &mut RuffleMoviePlayer, path: &str| -> f64 {
            match p.get_variable(handle, path).unwrap() {
                AsValue::Number(n) => n,
                other => panic!("expected Number at {path}, got {other:?}"),
            }
        };

        // Sanity-check that the narrow 108px `wordWrap=true` TextField ACTUALLY wraps our 30-char
        // synthetic objective onto multiple lines before `apply_mission_tracker` runs.
        let obj_30 = "Activate relay breaker panel 7";
        assert_eq!(obj_30.chars().count(), 30);
        player
            .set_variable(
                handle,
                "p1.MissionNotifications.Module2.inner.text.text",
                AsValue::String(obj_30.to_string()),
            )
            .unwrap();
        let wrapped_scroll = read_num(&mut player, "p1.MissionNotifications.Module2.inner.text.maxscroll");
        assert!(
            wrapped_scroll > 1.0,
            "narrow 108px wordWrap=true field must wrap 30-char string before fix (maxscroll={wrapped_scroll})"
        );

        // Measure single-line height with a short synthetic baseline first.
        let mut state = Bl2HudState::default();
        state.mission_tracker = Some(MissionTrackerState::new(
            "Relay Calibration",
            vec![MissionTrackerLine::new("Ping", false, false)],
        ));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        let short_line_h = read_num(&mut player, "p1.MissionNotifications.Module2.inner.text.textHeight");
        assert!(short_line_h > 8.0, "embedded SynthMono font must report non-zero line height, got {short_line_h}");

        // Now apply a 30-char synthetic objective string and a 36-char synthetic objective string.
        let obj_36 = "Calibrate northern relay beacon core";
        assert_eq!(obj_36.chars().count(), 36);
        state.mission_tracker = Some(MissionTrackerState::new(
            "Synthetic Relay Mission",
            vec![
                MissionTrackerLine::new(obj_30, false, false),
                MissionTrackerLine::new(obj_36, false, true),
            ],
        ));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        for (module, expected_text) in [("Module2", obj_30), ("Module3", obj_36)] {
            let text_base = format!("p1.MissionNotifications.{module}.inner.text");
            let bkgd_w = format!("p1.MissionNotifications.{module}.inner.textbkgd._width");

            assert_eq!(
                player.get_variable(handle, &format!("{text_base}.wordWrap")).unwrap(),
                AsValue::Bool(false),
                "{module} must disable wordWrap"
            );
            assert_eq!(
                player.get_variable(handle, &format!("{text_base}.autoSize")).unwrap(),
                AsValue::String("right".to_string()),
                "{module} must anchor autoSize to right"
            );
            assert_eq!(
                player.get_variable(handle, &format!("{text_base}.text")).unwrap(),
                AsValue::String(expected_text.to_string())
            );
            let maxscroll = read_num(&mut player, &format!("{text_base}.maxscroll"));
            assert_eq!(
                maxscroll, 1.0,
                "{module} ({expected_text:?}) must stay single-line (maxscroll=1, got {maxscroll})"
            );
            let th = read_num(&mut player, &format!("{text_base}.textHeight"));
            assert!(
                (th - short_line_h).abs() <= 2.0,
                "{module} ({expected_text:?}) wrapped onto extra lines: textHeight={th} vs 1-line={short_line_h}"
            );
            let tw = read_num(&mut player, &format!("{text_base}.textWidth"));
            let w = read_num(&mut player, &format!("{text_base}._width"));
            let x = read_num(&mut player, &format!("{text_base}._x"));
            assert!(
                tw > 108.0 && w >= tw,
                "{module} must widen beyond narrow 108px box to hold full textWidth={tw}, got _width={w}"
            );
            assert!(
                ((x + w) - 288.0).abs() <= 1.5,
                "{module} must preserve right anchor x+w=288.0 (got x={x}, w={w}, right={})",
                x + w
            );
            let bg = read_num(&mut player, &bkgd_w);
            assert!(
                (bg - (tw + 75.0)).abs() <= 1.0,
                "{module} textbkgd._width must widen to textWidth + 75 (got {bg}, expected {})",
                tw + 75.0
            );
        }
    }

    #[test]
    fn w5_3_sync_state_preserves_active_mission_fanfare_across_tracker_updates_and_restores_on_clear() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_story_hud_swf(false),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Frame 1: Start an `Accepted` mission fanfare alongside an initial mission tracker.
        state.mission_tracker = Some(MissionTrackerState::new(
            "SYNTHETIC OP ONE",
            vec![MissionTrackerLine::new("Reach waypoint Alpha", false, false)],
        ));
        state.mission_fanfare = Some(MissionFanfareHudState {
            kind: MissionFanfareKind::Accepted,
            mission_title: "SYNTHETIC OP ONE".to_string(),
            detail_text: Some("Reach waypoint Alpha".to_string()),
            sequence_id: 10,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.playFrame")
                .unwrap(),
            AsValue::String("Reveal".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.playFrame")
                .unwrap(),
            AsValue::String("Reveal".to_string())
        );
        // Clear `stopFrame` sentinel on Module1/Module2 so any accidental `apply_mission_tracker`
        // `"NoMovement"` clobber is immediately detected.
        player
            .set_variable(
                handle,
                "p1.MissionNotifications.Module1.stopFrame",
                AsValue::String("UNTOUCHED".to_string()),
            )
            .unwrap();
        player
            .set_variable(
                handle,
                "p1.MissionNotifications.Module2.stopFrame",
                AsValue::String("UNTOUCHED".to_string()),
            )
            .unwrap();

        // Frame 2: Update `mission_tracker` WHILE `mission_fanfare` is still active.
        // Step 10 must NOT clobber `Module1..6` back to `"NoMovement"`.
        state.mission_tracker = Some(MissionTrackerState::new(
            "SYNTHETIC OP ONE",
            vec![
                MissionTrackerLine::new("Reach waypoint Alpha", true, false),
                MissionTrackerLine::new("Flip relay <B> & inspect", false, false),
            ],
        ));
        let calls_before_update = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            driver.avm_calls_total(),
            calls_before_update,
            "tracker update while fanfare is active must emit 0 AVM1 writes to MissionNotifications"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.playFrame")
                .unwrap(),
            AsValue::String("Reveal".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.stopFrame")
                .unwrap(),
            AsValue::String("UNTOUCHED".to_string()),
            "active fanfare Module1 must not be snapped to NoMovement"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.stopFrame")
                .unwrap(),
            AsValue::String("UNTOUCHED".to_string()),
            "active fanfare Module2 must not be snapped to NoMovement"
        );

        // Frame 3: Fanfare ends (`None`) -> immediately restores the LATEST updated tracker cleanly.
        state.mission_fanfare = None;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.stopFrame")
                .unwrap(),
            AsValue::String("NoMovement".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.inner._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.inner.stopFrame")
                .unwrap(),
            AsValue::String("Complete".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module3.inner.stopFrame")
                .unwrap(),
            AsValue::String("NotComplete".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module3.inner.text.htmlText")
                .unwrap(),
            AsValue::String(
                "<p align=\"right\"><font face=\"$WillowBody\" size=\"16\" color=\"#DFFBFF\">Flip relay &lt;B&gt; &amp; inspect</font></p>"
                    .to_string()
            )
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module4.stopFrame")
                .unwrap(),
            AsValue::String("Off".to_string())
        );

        // Steady frame -> 0 extra AVM1 calls.
        let calls_restored = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_restored);
    }

    #[test]
    fn w5_3_apply_mission_module_text_styles_all_labels_escapes_html_sets_visible_and_handles_scaled_turnin() {
        // Synthetic SWF with invented fixed-advance `$WillowBody` and `$WillowCompact` fonts,
        // real `createTextField` fields on `Module1..6.inner` (with `Module2` scaled to `140%`
        // `_xscale` to mirror `TurnIn` `EditText 148`), plus `inner._visible` initially `false`.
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

        fn push_str(out: &mut Vec<u8>, s: &str) {
            out.push(OP_PUSH);
            let len = (1 + s.len() + 1) as u16;
            out.extend_from_slice(&len.to_le_bytes());
            out.push(0);
            out.extend_from_slice(s.as_bytes());
            out.push(0);
        }
        fn push_i32(out: &mut Vec<u8>, n: i32) {
            out.push(OP_PUSH);
            out.extend_from_slice(&5u16.to_le_bytes());
            out.push(7);
            out.extend_from_slice(&n.to_le_bytes());
        }
        fn push_bool(out: &mut Vec<u8>, b: bool) {
            out.push(OP_PUSH);
            out.extend_from_slice(&2u16.to_le_bytes());
            out.push(5);
            out.push(u8::from(b));
        }
        fn emit_path_get(out: &mut Vec<u8>, path: &[&str]) {
            push_str(out, path[0]);
            out.push(OP_GET_VAR);
            for seg in &path[1..] {
                push_str(out, seg);
                out.push(OP_GET_MEMBER);
            }
        }
        fn emit_create_clip(out: &mut Vec<u8>, parent: &[&str], name: &str, depth: i32) {
            push_i32(out, depth);
            push_str(out, name);
            push_i32(out, 2);
            emit_path_get(out, parent);
            push_str(out, "createEmptyMovieClip");
            out.push(OP_CALL_METHOD);
            out.push(OP_POP);
        }
        fn emit_attach_frame_recorder(out: &mut Vec<u8>, target: &[&str]) {
            let mut body = Vec::new();
            push_str(&mut body, "this");
            body.push(OP_GET_VAR);
            push_str(&mut body, "stopFrame");
            push_str(&mut body, "f");
            body.push(OP_GET_VAR);
            body.push(OP_SET_MEMBER);
            body.push(OP_RETURN);

            emit_path_get(out, target);
            push_str(out, "gotoAndStop");
            let mut hdr = Vec::new();
            hdr.push(0);
            hdr.extend_from_slice(&1u16.to_le_bytes());
            hdr.extend_from_slice(b"f\0");
            hdr.extend_from_slice(&(body.len() as u16).to_le_bytes());
            out.push(OP_DEFINE_FUNCTION);
            out.extend_from_slice(&(hdr.len() as u16).to_le_bytes());
            out.extend_from_slice(&hdr);
            out.extend_from_slice(&body);
            out.push(OP_SET_MEMBER);
        }

        let mut a = Vec::new();
        emit_create_clip(&mut a, &["_root"], "p1", 1);
        emit_create_clip(&mut a, &["_root", "p1"], "MissionNotifications", 1);

        for k in 1..=TRACKER_MODULE_COUNT {
            let m = format!("Module{k}");
            emit_create_clip(&mut a, &["_root", "p1", "MissionNotifications"], &m, k as i32);
            emit_attach_frame_recorder(&mut a, &["_root", "p1", "MissionNotifications", &m]);
            emit_create_clip(&mut a, &["_root", "p1", "MissionNotifications", &m], "inner", 1);
            emit_attach_frame_recorder(
                &mut a,
                &["_root", "p1", "MissionNotifications", &m, "inner"],
            );

            // Start with `inner._visible = false` (matching Sprite 159 Frame 1 `"Off"`).
            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner"]);
            push_str(&mut a, "_visible");
            push_bool(&mut a, false);
            a.push(OP_SET_MEMBER);

            // Create real embedded TextField `text` at x=80, w=208 (right edge=288).
            push_i32(&mut a, 32);
            push_i32(&mut a, 208);
            push_i32(&mut a, 2);
            push_i32(&mut a, 80);
            push_i32(&mut a, 4);
            push_str(&mut a, "text");
            push_i32(&mut a, 6);
            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner"]);
            push_str(&mut a, "createTextField");
            a.push(OP_CALL_METHOD);
            a.push(OP_POP);

            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner", "text"]);
            push_str(&mut a, "embedFonts");
            push_bool(&mut a, true);
            a.push(OP_SET_MEMBER);

            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner"]);
            push_str(&mut a, "textbkgd");
            push_i32(&mut a, 0);
            a.push(OP_INIT_OBJECT);
            a.push(OP_SET_MEMBER);
            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner", "textbkgd"]);
            push_str(&mut a, "_width");
            push_i32(&mut a, 100);
            a.push(OP_SET_MEMBER);
        }
        a.push(OP_END);

        let make_synth_font = |id: u16, name: &'static str| -> swf::Font<'static> {
            let glyphs: Vec<swf::Glyph> = (32u16..=126)
                .map(|code| swf::Glyph {
                    shape_records: Vec::new(),
                    code,
                    advance: 11_000,
                    bounds: Some(Rectangle {
                        x_min: Twips::ZERO,
                        x_max: Twips::new(9_500),
                        y_min: Twips::new(-14_000),
                        y_max: Twips::new(2_000),
                    }),
                })
                .collect();
            swf::Font {
                version: 3,
                id,
                name: swf::SwfStr::from_utf8_str(name),
                language: swf::Language::Latin,
                layout: Some(swf::FontLayout {
                    ascent: 16_384,
                    descent: 4_096,
                    leading: 2_048,
                    kerning: Vec::new(),
                }),
                glyphs,
                flags: swf::FontFlag::HAS_LAYOUT | swf::FontFlag::HAS_WIDE_CODES,
            }
        };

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
            Tag::DefineFont2(Box::new(make_synth_font(1, "$WillowBody"))),
            Tag::DefineFont2(Box::new(make_synth_font(2, "$WillowCompact"))),
            Tag::ExportAssets(vec![
                swf::ExportedAsset {
                    id: 1,
                    name: swf::SwfStr::from_utf8_str("$WillowBody"),
                },
                swf::ExportedAsset {
                    id: 2,
                    name: swf::SwfStr::from_utf8_str("$WillowCompact"),
                },
            ]),
            Tag::DoAction(&a),
            Tag::ShowFrame,
        ];
        let mut swf_bytes = Vec::new();
        swf::write_swf(&header, &tags, &mut swf_bytes).expect("synthetic mission style SWF");

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", swf_bytes))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let read_num = |p: &mut RuffleMoviePlayer, path: &str| -> f64 {
            match p.get_variable(handle, path).unwrap() {
                AsValue::Number(n) => n,
                other => panic!("expected Number at {path}, got {other:?}"),
            }
        };

        // 1. Check `MissionName`, `NotComplete`, `Complete`, and `Optional` labels with HTML
        //    escaping, synchronous `inner._visible = true`, and exact Sprite 158 styling.
        let mut state = Bl2HudState::default();
        state.mission_tracker = Some(MissionTrackerState::new(
            "OP <ALPHA> & \"ZERO\"",
            vec![
                MissionTrackerLine::new("Open <hatch> & secure", false, false),
                MissionTrackerLine::new("Locate beacon <1>", true, false),
                MissionTrackerLine::new("Scan optional node & log", false, true),
            ],
        ));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        let expected_rows = [
            (
                "Module1",
                "MissionName",
                "$WillowBody",
                "16",
                "#8BE3F0",
                "OP &lt;ALPHA&gt; &amp; &quot;ZERO&quot;",
            ),
            (
                "Module2",
                "NotComplete",
                "$WillowBody",
                "16",
                "#DFFBFF",
                "Open &lt;hatch&gt; &amp; secure",
            ),
            (
                "Module3",
                "Complete",
                "$WillowBody",
                "16",
                "#DFFBFF",
                "Locate beacon &lt;1&gt;",
            ),
            (
                "Module4",
                "Optional",
                "$WillowBody",
                "16",
                "#B0F5FF",
                "Scan optional node &amp; log",
            ),
        ];
        for (module, expected_frame, font, size, color, escaped_body) in expected_rows {
            let inner = format!("p1.MissionNotifications.{module}.inner");
            assert_eq!(
                player.get_variable(handle, &format!("{inner}._visible")).unwrap(),
                AsValue::Bool(true),
                "{module}.inner._visible must be set synchronously to true"
            );
            assert_eq!(
                player.get_variable(handle, &format!("{inner}.stopFrame")).unwrap(),
                AsValue::String(expected_frame.to_string())
            );
            assert_eq!(
                player.get_variable(handle, &format!("{inner}.text.html")).unwrap(),
                AsValue::Bool(true)
            );
            assert_eq!(
                player.get_variable(handle, &format!("{inner}.text.autoSize")).unwrap(),
                AsValue::String("right".to_string())
            );
            let html = match player
                .get_variable(handle, &format!("{inner}.text.htmlText"))
                .unwrap()
            {
                AsValue::String(s) => s,
                other => panic!("expected htmlText String at {inner}, got {other:?}"),
            };
            let expected_font_upper = font.to_ascii_uppercase();
            assert!(
                html.to_ascii_uppercase().contains(&format!("FACE=\"{expected_font_upper}\""))
                    && html.contains(&format!("SIZE=\"{size}\""))
                    && html.to_ascii_uppercase().contains(&format!("COLOR=\"{color}\""))
                    && html.to_ascii_uppercase().contains("ALIGN=\"RIGHT\"")
                    && html.contains(escaped_body),
                "{module} ({expected_frame}) htmlText mismatch: {html:?}"
            );
        }

        // 2. Check `TurnIn` at `_xscale = 140%` (mirroring `EditText 148` in `Sprite 158`):
        //    right edge must stay anchored, `_width` must hold `(textWidth + 4) * 1.4` without
        //    clipping, `$WillowCompact` 21 px `#00FF00` must be applied, and a simulated
        //    `Sprite 158` `DoAction` collapse of `textbkgd._width` must be restored on next tick.
        player
            .set_variable(
                handle,
                "p1.MissionNotifications.Module2.inner.text._xscale",
                AsValue::Number(140.0),
            )
            .unwrap();
        let right_before = read_num(&mut player, "p1.MissionNotifications.Module2.inner.text._x")
            + read_num(
                &mut player,
                "p1.MissionNotifications.Module2.inner.text._width",
            );

        let mut turn_in_tracker = MissionTrackerState::new("OP <ALPHA> & \"ZERO\"", Vec::new());
        turn_in_tracker.turn_in = true;
        turn_in_tracker.turn_in_label = Some("TURN IN & COLLECT!".to_string());
        state.mission_tracker = Some(turn_in_tracker);
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.inner._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.inner.stopFrame")
                .unwrap(),
            AsValue::String("TurnIn".to_string())
        );
        let turn_in_html = match player
            .get_variable(handle, "p1.MissionNotifications.Module2.inner.text.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected TurnIn htmlText String, got {other:?}"),
        };
        assert!(
            turn_in_html
                .to_ascii_uppercase()
                .contains("FACE=\"$WILLOWCOMPACT\"")
                && turn_in_html.contains("SIZE=\"21\"")
                && turn_in_html.to_ascii_uppercase().contains("COLOR=\"#00FF00\"")
                && turn_in_html.to_ascii_uppercase().contains("ALIGN=\"RIGHT\"")
                && turn_in_html.contains("TURN IN &amp; COLLECT!"),
            "TurnIn htmlText mismatch: {turn_in_html:?}"
        );
        let turn_tw = read_num(
            &mut player,
            "p1.MissionNotifications.Module2.inner.text.textWidth",
        );
        let turn_w = read_num(
            &mut player,
            "p1.MissionNotifications.Module2.inner.text._width",
        );
        let turn_x = read_num(
            &mut player,
            "p1.MissionNotifications.Module2.inner.text._x",
        );
        let turn_bg = read_num(
            &mut player,
            "p1.MissionNotifications.Module2.inner.textbkgd._width",
        );
        assert!(
            turn_tw > 50.0 && turn_w >= (turn_tw + 2.0) * 1.4,
            "scaled 140% TurnIn _width={turn_w} must hold (textWidth={turn_tw} + 2) * 1.4"
        );
        assert!(
            ((turn_x + turn_w) - right_before).abs() <= 1.5,
            "scaled 140% TurnIn must preserve right anchor {right_before} (got x={turn_x}, w={turn_w}, right={})",
            turn_x + turn_w
        );
        assert!(
            (turn_bg - (turn_tw * 1.4 + 75.0)).abs() <= 1.0,
            "scaled 140% TurnIn textbkgd._width must cover textWidth * 1.4 + 75 (got {turn_bg}, expected {})",
            turn_tw * 1.4 + 75.0
        );

        // Simulate `Sprite 158`'s queued `DoAction` (`textbkgd._width = text.textWidth + 75`)
        // collapsing the background behind the 140%-scaled `TurnIn` text before the next tick.
        player
            .set_variable(
                handle,
                "p1.MissionNotifications.Module2.inner.textbkgd._width",
                AsValue::Number(turn_tw + 75.0),
            )
            .unwrap();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        let restored_bg = read_num(
            &mut player,
            "p1.MissionNotifications.Module2.inner.textbkgd._width",
        );
        assert!(
            (restored_bg - (turn_tw * 1.4 + 75.0)).abs() <= 1.0,
            "post-advance reconcile must restore collapsed TurnIn textbkgd._width (got {restored_bg}, expected {})",
            turn_tw * 1.4 + 75.0
        );
    }

    #[test]
    #[ignore = "requires installed Borderlands 2 packages (Startup.upk, WillowGame.upk)"]
    fn real_bl2_hud_willowbody_size22_65_char_sentence_fits_single_line_and_clears_p1_init() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let cooked = ow_core::install::cooked_or_join(&root)
            .expect("Borderlands 2 CookedPCConsole must exist");
        let bundle = ow_assets::swf_movie::convert_hud_bundle(&cooked, None)
            .expect("convert_hud_bundle must succeed on local BL2 install");
        let mut player = RuffleMoviePlayer::new_headless();
        player.register_virtual_assets(bundle.virtual_assets).unwrap();
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", bundle.hud_swf))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        let mut state = Bl2HudState::default();
        for _ in 0..HUD_PREWARM_FRAMES {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }
        assert!(driver.is_booted());

        let line_65 = "This synthetic opening caption checks sixty five full characters!";
        state.dialog_subtitle = Some(("SynthGuide".to_string(), line_65.to_string()));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        let tw = match player.get_variable(handle, "__ow_sub_fg.textWidth").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number textWidth, got {other:?}"),
        };
        let th = match player.get_variable(handle, "__ow_sub_fg.textHeight").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number textHeight, got {other:?}"),
        };
        let x0 = 640.0 - tw * 0.5;
        let x1 = 640.0 + tw * 0.5;
        let y0 = match player.get_variable(handle, "__ow_sub_fg._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number _y, got {other:?}"),
        };
        let y1 = y0 + th;
        assert!(
            x0 >= 270.0 && x1 <= 1010.0,
            "real $WillowBody 65-char line ({x0}..{x1}, tw={tw}) must fit inside x 270..1010"
        );
        assert!(
            th <= 32.0 && y0 >= 530.0 && y1 <= 570.0,
            "real $WillowBody 65-char line must render on 1 single line inside y 530..570 (th={th}, y={y0}..{y1})"
        );
    }

    /// Real-install 1280x720 GPU proof for Phase 1A calibrated unbolded `$WillowBody` subtitles.
    ///
    /// Renders a 92-character synthetic subtitle over a Glacial-blue sky backdrop via real
    /// `UI_HUD/HUD.swf` + `UiCompositor`, saves `local/scratch/phase1a_subtitle_proof.png`, and
    /// verifies 1-line fit (`textHeight <= 32 px`), white glyph height (`~20..=25 px`), crisp
    /// jet-black outline, and zero horizontal/vertical clipping against `ref_angel_live.png`.
    ///
    /// Run with:
    /// `cargo test -p ow-host --release --lib hud_movie::tests::phase1a_real_bl2_hud_92_char_subtitle_gpu_proof -- --ignored --nocapture --test-threads=1`
    #[test]
    #[ignore = "requires installed Borderlands 2 packages (Startup.upk) + wgpu adapter"]
    fn phase1a_real_bl2_hud_92_char_subtitle_gpu_proof() {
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
        let cooked = ow_core::install::cooked_or_join(&root).expect("BL2 CookedPCConsole");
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
            label: Some("phase1a subtitle proof"),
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

        let (lifted_hud_swf, _) = crate::ui::lift_swf_small_dark_glow_filters(
            &bundle.hud_swf,
            crate::ui::HUD_RUFFLE_DARK_GLOW_LIFT_BLUR_PX,
        )
        .expect("lift_swf_small_dark_glow_filters");
        let desc = MovieDescriptor::new("UI_HUD/HUD.swf", lifted_hud_swf);
        let handle = player
            .load_with_virtual_assets(&desc, bundle.virtual_assets)
            .expect("load real HUD.swf");
        let _ = player.set_scale_mode(handle, UiScaleMode::ExactFit);

        let mut driver = Bl2HudDriver::new(handle);
        driver.set_gpu_hud_warp(true);
        driver.set_use_screen_space_vog_overlay(true);

        // Synthetic 92-character caption (`AGENTS.md` Rule 9: zero verbatim game dialogue).
        let line_92 = "Signal relay calibrated cleanly -- stay along the frozen ridge path and I will guide you now";
        assert_eq!(line_92.chars().count(), 92, "synthetic test caption must be exactly 92 chars");

        let mut state = Bl2HudState::default();
        state.health = 10.0;
        state.max_health = 80.0;
        state.shield = None;
        state.max_shield = None;
        state.level = 1;
        state.xp_fraction = 0.0;
        state.weapon_out = false;
        state.dialog_subtitle = Some(("Guide".to_string(), line_92.to_string()));

        for _ in 0..HUD_PREWARM_FRAMES {
            driver.tick(&mut player, &state, 1.0 / 30.0).expect("HUD tick");
        }

        let tw = match player.get_variable(handle, "__ow_sub_fg.textWidth").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number textWidth, got {other:?}"),
        };
        let th = match player.get_variable(handle, "__ow_sub_fg.textHeight").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number textHeight, got {other:?}"),
        };
        let fg_x = match player.get_variable(handle, "__ow_sub_fg._x").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number _x, got {other:?}"),
        };
        let fg_y = match player.get_variable(handle, "__ow_sub_fg._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number _y, got {other:?}"),
        };
        let max_scroll = match player.get_variable(handle, "__ow_sub_fg.maxscroll").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number maxscroll, got {other:?}"),
        };
        let fg_html = match player.get_variable(handle, "__ow_sub_fg.htmlText").unwrap() {
            AsValue::String(s) => s,
            other => panic!("expected String htmlText, got {other:?}"),
        };
        assert!(!fg_html.to_ascii_lowercase().contains("<b>"), "subtitle must be unbolded: {fg_html:?}");

        let hud_view = player
            .render_to_texture_view(handle)
            .expect("render HUD.swf to texture");

        // Composite onto Glacial-blue sky backdrop matching `ref_angel_live.png` brightness.
        let fmt = wgpu::TextureFormat::Rgba8UnormSrgb;
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("phase1a subtitle proof target"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[wgpu::TextureFormat::Rgba8Unorm],
        });
        let view = tex.create_view(&Default::default());
        let mut comp = UiCompositor::new(&device, fmt);
        let warp = Hud3dWarp::default_bl2_gameplay();
        let _ = comp.update_hud_warp_uniform(&queue, &warp);
        let warp_bg = comp.create_hud_warp_bind_group(&device, &hud_view);

        let mut enc = device.create_command_encoder(&Default::default());
        drop(enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear glacial sky bg"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.14, g: 0.30, b: 0.62, a: 1.0 }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        }));
        comp.encode_hud_warp_bind_group(&mut enc, &view, &warp_bg);

        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = (w * 4).div_ceil(align) * align;
        let rb = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("phase1a subtitle readback"),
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
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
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
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            let src_off = (y * padded) as usize;
            let dst_off = (y * w * 4) as usize;
            rgba[dst_off..dst_off + (w * 4) as usize]
                .copy_from_slice(&mapped[src_off..src_off + (w * 4) as usize]);
        }
        drop(mapped);
        rb.unmap();

        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let out_path = repo_root.join("local").join("scratch").join("phase1a_subtitle_proof.png");
        let _ = std::fs::create_dir_all(out_path.parent().unwrap());
        let png = ow_assets::png::encode(w, h, &rgba).expect("encode proof PNG");
        std::fs::write(&out_path, png).expect("write phase1a_subtitle_proof.png");

        // Measure exact rendered white glyph & jet-black outline bounds inside the subtitle band.
        let mut white_x0 = w;
        let mut white_x1 = 0u32;
        let mut white_y0 = h;
        let mut white_y1 = 0u32;
        let mut black_x0 = w;
        let mut black_x1 = 0u32;
        let mut black_y0 = h;
        let mut black_y1 = 0u32;
        let mut min_outline_luma = 255u8;
        for y in 500..615 {
            for x in 40..1240 {
                let idx = ((y * w + x) * 4) as usize;
                let (r, g, b) = (rgba[idx], rgba[idx + 1], rgba[idx + 2]);
                if r > 220 && g > 220 && b > 220 {
                    white_x0 = white_x0.min(x);
                    white_x1 = white_x1.max(x);
                    white_y0 = white_y0.min(y);
                    white_y1 = white_y1.max(y);
                }
                if r < 25 && g < 25 && b < 25 {
                    black_x0 = black_x0.min(x);
                    black_x1 = black_x1.max(x);
                    black_y0 = black_y0.min(y);
                    black_y1 = black_y1.max(y);
                    min_outline_luma = min_outline_luma.min(r.max(g).max(b));
                }
            }
        }
        let white_w = white_x1.saturating_sub(white_x0) + 1;
        let white_h = white_y1.saturating_sub(white_y0) + 1;
        let black_w = black_x1.saturating_sub(black_x0) + 1;
        let black_h = black_y1.saturating_sub(black_y0) + 1;
        eprintln!(
            "PHASE1A SUBTITLE GPU PROOF: saved={} | font_size={} | _x={} _y={} textWidth={} textHeight={} maxscroll={}",
            out_path.display(),
            SUBTITLE_FONT_SIZE_PX,
            fg_x,
            fg_y,
            tw,
            th,
            max_scroll,
        );
        eprintln!(
            "  WHITE glyphs: x={}..{} (w={} px), y={}..{} (h={} px)",
            white_x0, white_x1, white_w, white_y0, white_y1, white_h
        );
        eprintln!(
            "  BLACK outline: x={}..{} (w={} px), y={}..{} (h={} px), min_luma={}",
            black_x0, black_x1, black_w, black_y0, black_y1, black_h, min_outline_luma
        );

        assert!(th > 0.0 && th <= 32.0, "92-char subtitle must fit on 1 single line (textHeight={th} > 32)");
        assert_eq!(max_scroll, 1.0, "subtitle must not scroll/clip (maxscroll={max_scroll})");
        assert!(
            (18..=27).contains(&white_h),
            "white glyph pixel height must match ref_angel_live.png (~20..25 px), got {white_h} px (y={white_y0}..{white_y1})"
        );
        assert!(
            white_x0 >= 80 && white_x1 <= 1200 && white_w >= 700,
            "92-char subtitle must sit cleanly centered without horizontal clipping (x={white_x0}..{white_x1}, w={white_w})"
        );
        assert!(
            min_outline_luma <= 8 && black_y0 < white_y0 && black_y1 > white_y1,
            "crisp jet-black outline must wrap top and bottom of white glyphs (black y={black_y0}..{black_y1}, white y={white_y0}..{white_y1}, min_luma={min_outline_luma})"
        );
    }

    #[test]
    fn ffyl_shifts_dialog_subtitle_above_skull_bar_clear_of_hud_warp_and_restores_on_revive() {
        let normal_y = subtitle_box_y_for_text_height_ffyl(26.0, false);
        let ffyl_y = subtitle_box_y_for_text_height_ffyl(26.0, true);
        assert_eq!(normal_y, subtitle_box_y_for_text_height(26.0));
        assert!(
            ffyl_y >= SUBTITLE_FFYL_MIN_TOP_Y && ffyl_y + 26.0 <= SUBTITLE_FFYL_BOTTOM_Y && ffyl_y + 60.0 < normal_y,
            "FFYL subtitle must sit cleanly above p1.ffyl and clear of Hud3dWarp corners (normal={normal_y}, ffyl={ffyl_y})"
        );

        let swf = build_story_hud_swf(false);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/FfylSubtitleShift.swf", swf))
            .expect("load synthetic HUD");
        let mut driver = Bl2HudDriver::new(handle);
        driver.try_boot(&mut player).expect("boot");

        let mut state = Bl2HudState::default();
        state.hud_booted = true;
        state.down_phase = DownPhase::Alive;
        state.dialog_subtitle = Some(("Guide".to_string(), "Synthetic line.".to_string()));
        driver.sync_state(&mut player, &state).expect("alive sync");
        let alive_y = match player.get_variable(handle, "__ow_sub_fg._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected alive subtitle _y Number, got {other:?}"),
        };

        state.down_phase = DownPhase::Downed;
        driver.sync_state(&mut player, &state).expect("ffyl sync");
        let downed_y = match player.get_variable(handle, "__ow_sub_fg._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected downed subtitle _y Number, got {other:?}"),
        };
        assert!(
            downed_y + 60.0 < alive_y && downed_y >= SUBTITLE_FFYL_MIN_TOP_Y,
            "entering FFYL must shift subtitle above skull/bar clear of bottom HUD warp (alive={alive_y}, downed={downed_y})"
        );

        state.down_phase = DownPhase::Alive;
        driver.sync_state(&mut player, &state).expect("revive sync");
        let revived_y = match player.get_variable(handle, "__ow_sub_fg._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected revived subtitle _y Number, got {other:?}"),
        };
        assert_eq!(revived_y, alive_y, "reviving must restore normal subtitle Y");
    }
