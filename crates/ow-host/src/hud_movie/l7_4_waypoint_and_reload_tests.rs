    use super::*;
    use ow_ui::movie::MovieDescriptor;
    use ruffle_core::swf::{
        self, Compression, EditText, ExportedAsset, FileAttributes, Fixed8, FrameLabel, Header,
        PlaceObject, PlaceObjectAction, Rectangle, Sprite, SwfStr, Tag, Twips,
    };

    fn place_named(id: u16, depth: u16, name: &'static str) -> Tag<'static> {
        Tag::PlaceObject(Box::new(PlaceObject {
            version: 2,
            action: PlaceObjectAction::Place(id),
            depth,
            matrix: None,
            color_transform: None,
            ratio: None,
            name: Some(SwfStr::from_utf8_str(name)),
            clip_depth: None,
            class_name: None,
            filters: None,
            background_color: None,
            blend_mode: None,
            clip_actions: None,
            has_image: false,
            is_bitmap_cached: None,
            is_visible: None,
            amf_data: None,
        }))
    }

    fn build_synthetic_waypoint_and_reload_swf() -> Vec<u8> {
        let leaf_sprite = Tag::DefineSprite(Sprite {
            id: 1,
            num_frames: 1,
            tags: vec![Tag::ShowFrame],
        });
        let objective_sprite = Tag::DefineSprite(Sprite {
            id: 2,
            num_frames: 1,
            tags: vec![place_named(1, 1, "optional"), Tag::ShowFrame],
        });
        let objective_clip_sprite = Tag::DefineSprite(Sprite {
            id: 3,
            num_frames: 1,
            tags: vec![
                place_named(2, 1, "objective"),
                place_named(1, 2, "above"),
                place_named(1, 3, "below"),
                place_named(1, 4, "edgeArrow"),
                Tag::ShowFrame,
            ],
        });
        let reload_desc_edit_text = Tag::DefineEditText(Box::new(
            EditText::new()
                .with_id(4)
                .with_bounds(Rectangle {
                    x_min: Twips::ZERO,
                    x_max: Twips::from_pixels(260.0),
                    y_min: Twips::ZERO,
                    y_max: Twips::from_pixels(28.0),
                })
                .with_initial_text(Some(SwfStr::from_utf8_str("$<StringAliasMap:SynthReload>")))
                .with_is_read_only(true)
                .with_is_selectable(false),
        ));
        let reload_sprite = Tag::DefineSprite(Sprite {
            id: 5,
            num_frames: 4,
            tags: vec![
                Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("none"),
                    is_anchor: false,
                }),
                Tag::ShowFrame,
                Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("reload"),
                    is_anchor: false,
                }),
                place_named(4, 1, "desc"),
                Tag::ShowFrame,
                Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("depleted"),
                    is_anchor: false,
                }),
                Tag::ShowFrame,
                Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("empty"),
                    is_anchor: false,
                }),
                Tag::ShowFrame,
            ],
        });
        let p1_sprite = Tag::DefineSprite(Sprite {
            id: 6,
            num_frames: 1,
            tags: vec![place_named(5, 1, "reload"), Tag::ShowFrame],
        });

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
            num_frames: 2,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            leaf_sprite,
            objective_sprite,
            objective_clip_sprite,
            Tag::ExportAssets(vec![ExportedAsset {
                id: 3,
                name: SwfStr::from_utf8_str(HUD_WORLD_WAYPOINT_SYMBOL),
            }]),
            reload_desc_edit_text,
            reload_sprite,
            p1_sprite,
            Tag::FrameLabel(FrameLabel {
                label: SwfStr::from_utf8_str("none"),
                is_anchor: false,
            }),
            Tag::ShowFrame,
            Tag::FrameLabel(FrameLabel {
                label: SwfStr::from_utf8_str("16_9"),
                is_anchor: false,
            }),
            place_named(6, 10, "p1"),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic waypoint/reload SWF");
        out
    }

    #[test]
    fn world_waypoint_objective_clip_attaches_drives_children_clamps_scale_and_hides_cleanly() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_synthetic_waypoint_and_reload_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(driver.is_booted());

        // Idle default (`world_waypoint: None`): repeat sync emits 0 AVM1 calls.
        let calls_idle = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_idle);

        // 1. On-screen optional objective above player with oversized scale (clamps to 0.70 -> 70%).
        state.world_waypoint = Some(WorldWaypointHudState {
            screen_x: 712.5,
            screen_y: 288.0,
            on_screen: true,
            edge_angle_deg: 0.0,
            elevation_sign: 1,
            is_optional: true,
            scale: 1.25,
        });
        driver.sync_state(&mut player, &state).unwrap();

        let obj = "WorldSpaceClip.SubPanel.ow_obj0";
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._name")).unwrap(),
            AsValue::String("ow_obj0".to_string())
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._visible")).unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._x")).unwrap(),
            AsValue::Number(712.5)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._y")).unwrap(),
            AsValue::Number(288.0)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._xscale")).unwrap(),
            AsValue::Number(70.0)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._yscale")).unwrap(),
            AsValue::Number(70.0)
        );
        assert_eq!(
            player
                .get_variable(handle, &format!("{obj}.objective.optional._visible"))
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}.above._visible")).unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}.below._visible")).unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}.edgeArrow._visible")).unwrap(),
            AsValue::Bool(false)
        );

        // Repeat identical waypoint emits 0 AVM1 calls.
        let calls_after_on = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_after_on);

        // 2. Off-screen primary objective below player with undersized scale (clamps to 0.35 -> 35%)
        //    and rotated edgeArrow.
        state.world_waypoint = Some(WorldWaypointHudState {
            screen_x: 1232.0,
            screen_y: 410.0,
            on_screen: false,
            edge_angle_deg: 45.0,
            elevation_sign: -1,
            is_optional: false,
            scale: 0.10,
        });
        driver.sync_state(&mut player, &state).unwrap();

        assert_eq!(
            player.get_variable(handle, &format!("{obj}._xscale")).unwrap(),
            AsValue::Number(35.0)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._yscale")).unwrap(),
            AsValue::Number(35.0)
        );
        assert_eq!(
            player
                .get_variable(handle, &format!("{obj}.objective.optional._visible"))
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}.above._visible")).unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}.below._visible")).unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}.edgeArrow._visible")).unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}.edgeArrow._rotation")).unwrap(),
            AsValue::Number(45.0)
        );

        // 3. Pre-ECHO (`hud_booted == false`) hides cleanly.
        state.hud_booted = false;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._visible")).unwrap(),
            AsValue::Bool(false)
        );

        // 4. Boss intro card hides cleanly even while booted with `world_waypoint = Some`.
        state.hud_booted = true;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._visible")).unwrap(),
            AsValue::Bool(true)
        );
        state.boss_intro_card = Some(BossIntroCardView {
            boss_id: "synth_boss".to_string(),
            title: "SYNTH BOSS".to_string(),
            tagline: String::new(),
            theme: BossIntroCardTheme::ArcticBeast,
            progress: 0.4,
            freeze_alpha: 1.0,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._visible")).unwrap(),
            AsValue::Bool(false)
        );

        // 5. Clearing boss intro + clearing waypoint keeps it hidden.
        state.boss_intro_card = None;
        state.world_waypoint = None;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._visible")).unwrap(),
            AsValue::Bool(false)
        );
    }

    #[test]
    fn reload_prompt_transitions_frames_overwrites_desc_and_parses_synthetic_int() {
        // Synthetic `.int` parsing & `<StringAliasMap:...>` expansion check.
        let int = IntFile::parse_str(
            "[ToolTips]\nToolTipsKB_Reload=\"$<StringAliasMap:Action.Reload> SYNTH RELOAD\"\nToolTipsKB_OutOfAmmo=\"SYNTH DEPLETED\"\n",
        );
        let parsed = HudReloadPromptStrings::from_int_file(&int);
        assert_eq!(parsed.reload, "[R] SYNTH RELOAD");
        assert_eq!(parsed.out_of_ammo, "SYNTH DEPLETED");

        let empty_int = IntFile::parse_str("[Other]\nKey=Value\n");
        let defaults = HudReloadPromptStrings::from_int_file(&empty_int);
        assert_eq!(defaults.reload, HUD_RELOAD_FALLBACK_TEXT);
        assert_eq!(defaults.out_of_ammo, HUD_OUT_OF_AMMO_FALLBACK_TEXT);

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_synthetic_waypoint_and_reload_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        state.weapon_out = true;
        state.ammo_clip_size = 12;
        state.ammo_in_clip = 12;
        state.ammo_reserve = Some(100);
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Full clip -> `"none"` (frame 1), hidden.
        assert_eq!(
            player.get_variable(handle, "p1.reload._currentframe").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.reload._visible").unwrap(),
            AsValue::Bool(false)
        );

        // Above 25% (`4 / 12 = 33.3%`) -> still `"none"`.
        state.ammo_in_clip = 4;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.reload._visible").unwrap(),
            AsValue::Bool(false)
        );

        // At 25% (`3 / 12`) with reserve > 0 -> `"reload"` (frame 2), overwrites unresolved alias!
        state.ammo_in_clip = 3;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.reload._currentframe").unwrap(),
            AsValue::Number(2.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.reload._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.reload.desc.text").unwrap(),
            AsValue::String(HUD_RELOAD_FALLBACK_TEXT.to_string())
        );

        // Steady-state diff-gate emits 0 extra AVM1 calls.
        let calls_steady = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_steady);

        // Actively reloading suppresses `p1.reload` back to `"none"`.
        state.reloading = true;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.reload._currentframe").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.reload._visible").unwrap(),
            AsValue::Bool(false)
        );

        // Empty clip + zero reserve -> `"empty"` (frame 4) + `"OUT OF AMMO"`.
        state.reloading = false;
        state.ammo_in_clip = 0;
        state.ammo_reserve = Some(0);
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.reload._currentframe").unwrap(),
            AsValue::Number(4.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.reload._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.reload.desc.text").unwrap(),
            AsValue::String(HUD_OUT_OF_AMMO_FALLBACK_TEXT.to_string())
        );

        // Custom localized strings apply cleanly.
        driver.set_reload_prompt_strings(parsed);
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.reload.desc.text").unwrap(),
            AsValue::String("SYNTH DEPLETED".to_string())
        );

        // Pre-ECHO (`!hud_booted`) and `!weapon_out` suppress `p1.reload` cleanly.
        state.hud_booted = false;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.reload._visible").unwrap(),
            AsValue::Bool(false)
        );

        state.hud_booted = true;
        state.weapon_out = false;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.reload._visible").unwrap(),
            AsValue::Bool(false)
        );
    }

    /// Minimal AVM1 bytecode helper emitting `stop()`, optional `desc = <alias_str>`, and optional
    /// `reload._visible = <vis>` for synthetic `p1.reload` queued-`DoAction` tests.
    fn build_synthetic_reload_frame_action(
        assign_desc: Option<&str>,
        reload_visible: Option<bool>,
    ) -> Vec<u8> {
        fn push_action_push(out: &mut Vec<u8>, payload: &[u8]) {
            out.push(0x96); // ActionPush
            let len = u16::try_from(payload.len()).expect("push payload fits u16");
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(payload);
        }
        let mut a = vec![0x07]; // ActionStop
        if let Some(val) = assign_desc {
            let mut p = Vec::new();
            p.push(0x00); // String
            p.extend_from_slice(b"desc\0");
            p.push(0x00); // String
            p.extend_from_slice(val.as_bytes());
            p.push(0x00);
            push_action_push(&mut a, &p);
            a.push(0x1d); // ActionSetVariable
        }
        if let Some(vis) = reload_visible {
            let mut p1 = Vec::new();
            p1.push(0x00);
            p1.extend_from_slice(b"reload\0");
            push_action_push(&mut a, &p1);
            a.push(0x1c); // ActionGetVariable
            let mut p2 = Vec::new();
            p2.push(0x00);
            p2.extend_from_slice(b"_visible\0");
            p2.push(0x05); // Boolean
            p2.push(u8::from(vis));
            push_action_push(&mut a, &p2);
            a.push(0x4f); // ActionSetMember
        }
        a.push(0x00); // End
        a
    }

    /// Synthetic SWF mirroring `p1.reload`'s variable-bound HTML `EditText` (`var_name = "desc"`)
    /// and queued `DoAction`s on Frames 2–4 that overwrite `desc` with `$<StringAliasMap:...>` on
    /// the next Ruffle `advance()` tick after `gotoAndStop(label)`.
    fn build_synthetic_reload_doaction_swf() -> Vec<u8> {
        use swf::{
            Compression, EditText, FileAttributes, Fixed8, FrameLabel, Header, PlaceObject,
            PlaceObjectAction, Rectangle, RemoveObject, Sprite, SwfStr, Tag, Twips,
        };
        let place_named = |id: u16, depth: u16, name: &'static str| -> Tag<'static> {
            Tag::PlaceObject(Box::new(PlaceObject {
                version: 2,
                action: PlaceObjectAction::Place(id),
                depth,
                matrix: None,
                color_transform: None,
                ratio: None,
                name: Some(SwfStr::from_utf8_str(name)),
                clip_depth: None,
                class_name: None,
                filters: None,
                background_color: None,
                blend_mode: None,
                clip_actions: None,
                has_image: false,
                is_bitmap_cached: None,
                is_visible: None,
                amf_data: None,
            }))
        };
        let place_unnamed = |id: u16, depth: u16| -> Tag<'static> {
            Tag::PlaceObject(Box::new(PlaceObject {
                version: 2,
                action: PlaceObjectAction::Place(id),
                depth,
                matrix: None,
                color_transform: None,
                ratio: None,
                name: None,
                clip_depth: None,
                class_name: None,
                filters: None,
                background_color: None,
                blend_mode: None,
                clip_actions: None,
                has_image: false,
                is_bitmap_cached: None,
                is_visible: None,
                amf_data: None,
            }))
        };

        let f1_act = build_synthetic_reload_frame_action(None, Some(false));
        let f2_act =
            build_synthetic_reload_frame_action(Some("$<StringAliasMap:synth_tip_reload>"), Some(true));
        let f3_act =
            build_synthetic_reload_frame_action(Some("$<StringAliasMap:synth_tip_depleted>"), None);
        let f4_act =
            build_synthetic_reload_frame_action(Some("$<StringAliasMap:synth_tip_empty>"), None);

        let keycap_sprite = Tag::DefineSprite(Sprite {
            id: 1,
            num_frames: 1,
            tags: vec![Tag::ShowFrame],
        });
        let var_bound_html_desc = Tag::DefineEditText(Box::new(
            EditText::new()
                .with_id(2)
                .with_bounds(Rectangle {
                    x_min: Twips::ZERO,
                    x_max: Twips::from_pixels(260.0),
                    y_min: Twips::ZERO,
                    y_max: Twips::from_pixels(28.0),
                })
                .with_variable_name(SwfStr::from_utf8_str("desc"))
                .with_initial_text(Some(SwfStr::from_utf8_str("<p align=\"left\"></p>")))
                .with_is_html(true)
                .with_is_read_only(true)
                .with_is_selectable(false),
        ));
        let reload_sprite = Tag::DefineSprite(Sprite {
            id: 3,
            num_frames: 4,
            tags: vec![
                Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("none"),
                    is_anchor: false,
                }),
                Tag::DoAction(&f1_act),
                place_named(1, 1, "reload"),
                Tag::ShowFrame,
                Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("reload"),
                    is_anchor: false,
                }),
                Tag::DoAction(&f2_act),
                place_unnamed(2, 3),
                Tag::ShowFrame,
                Tag::RemoveObject(RemoveObject {
                    depth: 1,
                    character_id: None,
                }),
                Tag::RemoveObject(RemoveObject {
                    depth: 3,
                    character_id: None,
                }),
                Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("depleted"),
                    is_anchor: false,
                }),
                Tag::DoAction(&f3_act),
                place_unnamed(2, 2),
                Tag::ShowFrame,
                Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("empty"),
                    is_anchor: false,
                }),
                Tag::DoAction(&f4_act),
                Tag::ShowFrame,
            ],
        });
        let p1_sprite = Tag::DefineSprite(Sprite {
            id: 4,
            num_frames: 1,
            tags: vec![place_named(3, 1, "reload"), Tag::ShowFrame],
        });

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
            num_frames: 2,
        };
        let root_stop: [u8; 2] = [0x07, 0x00]; // ActionStop + End
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            keycap_sprite,
            var_bound_html_desc,
            reload_sprite,
            p1_sprite,
            Tag::FrameLabel(FrameLabel {
                label: SwfStr::from_utf8_str("none"),
                is_anchor: false,
            }),
            Tag::DoAction(&root_stop),
            Tag::ShowFrame,
            Tag::FrameLabel(FrameLabel {
                label: SwfStr::from_utf8_str("16_9"),
                is_anchor: false,
            }),
            Tag::DoAction(&root_stop),
            place_named(4, 10, "p1"),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic reload DoAction SWF");
        out
    }

    #[test]
    fn reload_prompt_recovers_after_queued_doaction_overwrites_desc_on_next_tick() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_synthetic_reload_doaction_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        state.weapon_out = true;
        state.ammo_clip_size = 12;
        state.ammo_in_clip = 12;
        state.ammo_reserve = Some(192);
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Enter low-ammo (`1 / 192` -> `"reload"` Frame 2). On the transition tick AND across
        // subsequent `advance()` ticks where Frame 2's queued `DoAction` writes
        // `"$<StringAliasMap:synth_tip_reload>"`, `p1.reload.desc` must remain `"[R] RELOAD"`
        // (never `"$"` or `"$<..."`) and `p1.reload.reload._visible` must stay `true`.
        state.ammo_in_clip = 1;
        for step in 0..6 {
            assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
            assert_eq!(
                player.get_variable(handle, "p1.reload._currentframe").unwrap(),
                AsValue::Number(2.0),
                "step {step}: p1.reload must stay on frame 2"
            );
            assert_eq!(
                player.get_variable(handle, "p1.reload._visible").unwrap(),
                AsValue::Bool(true),
                "step {step}: p1.reload must stay visible"
            );
            assert_eq!(
                player
                    .get_variable(handle, "p1.reload.reload._visible")
                    .unwrap(),
                AsValue::Bool(true),
                "step {step}: p1.reload.reload keycap clip must stay visible"
            );
            let desc_val = player.get_variable(handle, "p1.reload.desc").unwrap();
            assert_eq!(
                desc_val,
                AsValue::String(HUD_RELOAD_FALLBACK_TEXT.to_string()),
                "step {step}: queued DoAction must not leave '$' or '$<...>' in p1.reload.desc"
            );
        }

        // Transition to `"empty"` (Frame 4) and advance multiple ticks: Frame 4's queued DoAction
        // must likewise never leave `$<StringAliasMap:...>` in `p1.reload.desc`.
        state.ammo_in_clip = 0;
        state.ammo_reserve = Some(0);
        for step in 0..6 {
            assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
            assert_eq!(
                player.get_variable(handle, "p1.reload._currentframe").unwrap(),
                AsValue::Number(4.0)
            );
            assert_eq!(
                player.get_variable(handle, "p1.reload.desc").unwrap(),
                AsValue::String(HUD_OUT_OF_AMMO_FALLBACK_TEXT.to_string()),
                "step {step}: empty prompt must keep clean OUT OF AMMO text"
            );
        }

        // Even after the initial reapply window elapses, a late overwrite back to `"$<...>"`
        // must be detected and repaired on the next tick.
        player
            .set_variable(
                handle,
                "p1.reload.desc",
                AsValue::String("$<StringAliasMap:synth_late>".to_string()),
            )
            .unwrap();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.reload.desc").unwrap(),
            AsValue::String(HUD_OUT_OF_AMMO_FALLBACK_TEXT.to_string())
        );

        // Returning to `"none"` hides `p1.reload`, clears `p1.reload.desc`, and emits 0 extra
        // AVM1 calls on subsequent idle ticks.
        state.reloading = true;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.reload._currentframe").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.reload._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.reload.desc").unwrap(),
            AsValue::String(String::new())
        );
        let calls_idle = driver.avm_calls_total();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(driver.avm_calls_total(), calls_idle);
    }

    /// Synthetic multi-frame `p1.init` SWF matching the 1-based `"weapon"` frame span
    /// (`F1: "none"`, `F370: "weapon"`, `F435..F448`: synthetic `flyInMarker` representing raw
    /// `DefineShape 892`, `F476`: end stop) plus `p1.bullets`.
    fn build_synthetic_p1_init_weapon_timeline_swf() -> Vec<u8> {
        use swf::{
            Compression, FileAttributes, Fixed8, FrameLabel, Header, PlaceObject,
            PlaceObjectAction, Rectangle, RemoveObject, Sprite, SwfStr, Tag, Twips,
        };
        let place_named = |id: u16, depth: u16, name: &'static str| -> Tag<'static> {
            Tag::PlaceObject(Box::new(PlaceObject {
                version: 2,
                action: PlaceObjectAction::Place(id),
                depth,
                matrix: None,
                color_transform: None,
                ratio: None,
                name: Some(SwfStr::from_utf8_str(name)),
                clip_depth: None,
                class_name: None,
                filters: None,
                background_color: None,
                blend_mode: None,
                clip_actions: None,
                has_image: false,
                is_bitmap_cached: None,
                is_visible: None,
                amf_data: None,
            }))
        };
        let stop_action: [u8; 2] = [0x07, 0x00]; // ActionStop + End

        let leaf_sprite = Tag::DefineSprite(Sprite {
            id: 1,
            num_frames: 1,
            tags: vec![Tag::ShowFrame],
        });
        let mut init_tags: Vec<Tag<'_>> = Vec::with_capacity(500);
        for frame in 1u32..=476 {
            if frame == 1 {
                init_tags.push(Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("none"),
                    is_anchor: false,
                }));
                init_tags.push(Tag::DoAction(&stop_action));
            } else if frame == 370 {
                init_tags.push(Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("weapon"),
                    is_anchor: false,
                }));
                init_tags.push(place_named(1, 3, "titleText"));
            } else if frame == 435 {
                init_tags.push(place_named(1, 1, "flyInMarker"));
            } else if frame == 449 {
                init_tags.push(Tag::RemoveObject(RemoveObject {
                    depth: 1,
                    character_id: None,
                }));
            } else if frame == 476 {
                init_tags.push(Tag::DoAction(&stop_action));
            }
            init_tags.push(Tag::ShowFrame);
        }
        let init_sprite = Tag::DefineSprite(Sprite {
            id: 2,
            num_frames: 476,
            tags: init_tags,
        });
        let p1_sprite = Tag::DefineSprite(Sprite {
            id: 3,
            num_frames: 1,
            tags: vec![
                place_named(1, 1, "bullets"),
                place_named(2, 2, "init"),
                Tag::ShowFrame,
            ],
        });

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
            num_frames: 2,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            leaf_sprite,
            init_sprite,
            p1_sprite,
            Tag::FrameLabel(FrameLabel {
                label: SwfStr::from_utf8_str("none"),
                is_anchor: false,
            }),
            Tag::DoAction(&stop_action),
            Tag::ShowFrame,
            Tag::FrameLabel(FrameLabel {
                label: SwfStr::from_utf8_str("16_9"),
                is_anchor: false,
            }),
            Tag::DoAction(&stop_action),
            place_named(3, 10, "p1"),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic p1.init weapon timeline SWF");
        out
    }

    #[test]
    fn hud_bootup_weapon_keeps_progress_bar_and_dismisses_before_shape892_fly_in() {
        // Pure frame-range invariants: Health keeps its multi-stage timeline (`None`), while all
        // five single-module bootups dismiss on entering their trailing raw white fly-in span.
        assert_eq!(HudBootupModule::Health.fly_in_dismiss_frame_range(), None);
        assert_eq!(HudBootupModule::Weapon.fly_in_dismiss_frame_range(), Some((435, 476)));
        assert_eq!(HudBootupModule::Grenade.fly_in_dismiss_frame_range(), Some((566, 596)));
        assert_eq!(HudBootupModule::Skills.fly_in_dismiss_frame_range(), Some((663, 700)));
        assert_eq!(HudBootupModule::Shield.fly_in_dismiss_frame_range(), Some((765, 802)));
        assert_eq!(HudBootupModule::Objective.fly_in_dismiss_frame_range(), Some((876, 918)));

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_synthetic_p1_init_weapon_timeline_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        state.weapon_out = true;
        state.ammo_clip_size = 7;
        state.ammo_in_clip = 7;
        state.ammo_reserve = Some(192);
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Trigger Weapon bootup (`"weapon"`, Frame 370) while `p1.bullets` is already visible.
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Weapon, 1));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.bullets._visible").unwrap(),
            AsValue::Bool(true)
        );

        // Advance ~0.9 s (27 frames at 30 fps, matching `03_cabinet` / `04_switch`): the clean
        // progress bar (`F370..F434`) must stay visible and intact with no fly-in marker present.
        for _ in 0..27 {
            assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        }
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(true),
            "p1.init weapon progress bar must remain visible around ~0.9 s"
        );
        let mid_frame = match player.get_variable(handle, "p1.init._currentframe").unwrap() {
            AsValue::Number(n) => n,
            other => panic!("expected number for p1.init._currentframe, got {other:?}"),
        };
        assert!(
            (370.0..435.0).contains(&mid_frame),
            "expected mid progress-bar frame in 370..435, got {mid_frame}"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.flyInMarker._name")
                .unwrap(),
            AsValue::Undefined
        );

        // Continue advancing past ~3.4 s (total >100 frames, covering `08_reload` at F435..F448):
        // on EVERY single tick, `p1.init` must never be visible on `F435..=F448` (`flyInMarker`
        // must never be drawn over active `p1.bullets`), and `p1.bullets` must stay visible.
        let mut saw_dismiss = false;
        for step in 0..80 {
            assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
            let vis = player.get_variable(handle, "p1.init._visible").unwrap();
            let frame = match player.get_variable(handle, "p1.init._currentframe").unwrap() {
                AsValue::Number(n) => n,
                other => panic!("expected number for p1.init._currentframe, got {other:?}"),
            };
            if vis == AsValue::Bool(false) {
                saw_dismiss = true;
                assert_eq!(frame, 1.0, "step {step}: dismissed p1.init must sit on frame 1 (none)");
            } else {
                assert!(
                    frame < 434.5,
                    "step {step}: p1.init must not stay visible into Shape 892 fly-in frame {frame}"
                );
                assert_eq!(
                    player
                        .get_variable(handle, "p1.init.flyInMarker._name")
                        .unwrap(),
                    AsValue::Undefined,
                    "step {step}: Shape 892 fly-in marker must never be visible over p1.bullets"
                );
            }
            assert_eq!(
                player.get_variable(handle, "p1.bullets._visible").unwrap(),
                AsValue::Bool(true),
                "step {step}: p1.bullets must stay visible"
            );
        }
        assert!(
            saw_dismiss,
            "p1.init weapon bootup must auto-dismiss cleanly upon reaching F435 fly-in window"
        );
    }
