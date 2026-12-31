    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};
    use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

    use super::*;

    /// Builds a minimal synthetic 1-frame SWF exposing `p1.outerequip`, `p1.outerequip.equipcard`
    /// (`bkgd`, `manufacturer.SetManufacturer`, `stat1..=stat7.SetTopStat` + `.arrow`), and `p1.tools`
    /// so ground-loot card show/hide/diff-skip/sanitization can be verified without game bytes (AGENTS.md rule 9).
    fn build_ground_loot_card_mock_swf() -> Vec<u8> {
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
            fn attach_recorder_n(&mut self, path: &[&str], method_name: &str, bindings: &[(&str, &str)]) {
                let mut body = MiniAsm::new();
                for &(param, field) in bindings {
                    body.push_str("this");
                    body.op(OP_GET_VAR);
                    body.push_str(field);
                    body.push_str(param);
                    body.op(OP_GET_VAR);
                    body.op(OP_SET_MEMBER);
                }
                body.op(OP_RETURN);

                let params: Vec<&str> = bindings.iter().map(|&(p, _)| p).collect();
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(method_name);
                self.define_fn(&params, &body.0);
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

        a.init_child_obj(&["p1"], "outerequip");
        a.attach_recorder_n(&["p1", "outerequip"], "gotoAndPlay", &[("f", "playFrame")]);
        a.attach_recorder_n(&["p1", "outerequip"], "gotoAndStop", &[("f", "stopFrame")]);
        a.init_child_obj(&["p1", "outerequip"], "equipcard");
        a.init_child_obj(&["p1", "outerequip", "equipcard"], "bkgd");
        a.init_child_obj(&["p1", "outerequip", "equipcard"], "manufacturer");
        a.attach_recorder_n(
            &["p1", "outerequip", "equipcard", "manufacturer"],
            "SetManufacturer",
            &[("m", "maker"), ("t", "tint")],
        );

        let stat_names = ["stat1", "stat2", "stat3", "stat4", "stat5", "stat6", "stat7"];
        for s in stat_names {
            a.init_child_obj(&["p1", "outerequip", "equipcard"], s);
            a.init_child_obj(&["p1", "outerequip", "equipcard", s], "arrow");
            a.attach_recorder_n(
                &["p1", "outerequip", "equipcard", s],
                "SetTopStat",
                &[
                    ("lbl", "recLabel"),
                    ("val", "recMain"),
                    ("arr", "recArrow"),
                    ("aux", "recAux"),
                    ("ico", "recIcon"),
                ],
            );
        }

        a.init_child_obj(&["p1"], "tools");
        a.init_child_obj(&["p1", "tools"], "use");
        a.attach_recorder_n(&["p1", "tools"], "gotoAndStop", &[("f", "frame")]);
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
        swf::write_swf(&header, &tags, &mut out).expect("ground-loot mock SWF must serialize");
        out
    }

    #[test]
    fn ground_loot_card_compare_arrows_manufacturer_and_sanitization() {
        assert_eq!(HudLootCompareArrow::Better.frame_label(), "up");
        assert_eq!(HudLootCompareArrow::Worse.frame_label(), "down");
        assert_eq!(HudLootCompareArrow::Equal.frame_label(), "same");
        assert_eq!(HudLootCompareArrow::None.frame_label(), "blank");
        assert_eq!(HudLootCompareArrow::Better.frame_index(), 1);
        assert_eq!(HudLootCompareArrow::Worse.frame_index(), 2);
        assert_eq!(HudLootCompareArrow::Equal.frame_index(), 3);
        assert_eq!(HudLootCompareArrow::None.frame_index(), 4);

        assert_eq!(canonical_manufacturer_label("Jakobs"), "jakobs");
        assert_eq!(canonical_manufacturer_label("S&S Munitions"), "s_and_s");
        assert_eq!(canonical_manufacturer_label("Eridian"), "eridan");
        assert_eq!(canonical_manufacturer_label("Bandit Made"), "bandit");
        assert_eq!(canonical_manufacturer_label("UnknownSynthCorp"), "none");

        let mut raw_rows = Vec::new();
        for i in 0..10 {
            raw_rows.push(HudGroundLootStatRow::new(
                format!("  Damage {i}  "),
                format!("  {i}0  "),
                HudLootCompareArrow::Better,
            ));
        }
        let raw = HudGroundLootCardView {
            title: "  Synth <Repeater> & Co  ".to_string(),
            rarity_name: "  Rare  ".to_string(),
            rarity_color_rgb: [f32::NAN, 1.5, -0.4],
            manufacturer: "  Maliwan  ".to_string(),
            item_kind_label: "  Pistol  ".to_string(),
            level_req: 999,
            value_credits: u32::MAX,
            stat_rows: raw_rows,
            element_label: Some("  Shock  ".to_string()),
            action_prompt: Some("  [E]   Pick   Up  ".to_string()),
        };
        let clean = raw.sanitized();
        assert_eq!(clean.title, "Synth <Repeater> & Co");
        assert_eq!(clean.rarity_name, "Rare");
        assert_eq!(clean.rarity_color_rgb, [0.0, 1.0, 0.0]);
        assert_eq!(clean.rarity_hex_u32(), 0x00FF00);
        assert_eq!(clean.manufacturer_frame_label(), "maliwan");
        assert_eq!(clean.level_req, 99);
        assert_eq!(clean.value_credits, MAX_DISPLAY_CREDITS as u32);
        assert_eq!(clean.stat_rows.len(), MAX_GROUND_LOOT_STAT_ROWS);
        assert_eq!(clean.stat_rows[0].label, "Damage 0");
        assert_eq!(clean.stat_rows[0].value, "00");
        assert_eq!(clean.stat_rows[0].resolved_icon_label(), "weaponDamage");
        assert_eq!(clean.element_icon_label(), Some("elementShock"));
        assert_eq!(clean.action_prompt.as_deref(), Some("[E] Pick Up"));
    }

    #[test]
    fn sync_ground_loot_card_drives_outerequip_stat_rows_arrows_and_hides_cleanly() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "SynthPkg.GroundLootCard",
                build_ground_loot_card_mock_swf(),
            ))
            .unwrap();
        let mut driver: Bl2HudMovieDriver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        let st = Bl2HudState::default();

        assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());
        assert_eq!(driver.active_ground_loot_card(), None);

        let card = HudGroundLootCardView {
            title: "Synth <Iron> Pistol".to_string(),
            rarity_name: "Rare".to_string(),
            rarity_color_rgb: [0.2, 0.5, 1.0],
            manufacturer: "Jakobs".to_string(),
            item_kind_label: "Pistol".to_string(),
            level_req: 8,
            value_credits: 420,
            stat_rows: vec![
                HudGroundLootStatRow::new("Damage", "42", HudLootCompareArrow::Better),
                HudGroundLootStatRow::new("Accuracy", "91.2", HudLootCompareArrow::Worse),
                HudGroundLootStatRow::new("Fire Rate", "4.8", HudLootCompareArrow::Equal),
                HudGroundLootStatRow::new("Reload Speed", "2.1", HudLootCompareArrow::None),
                HudGroundLootStatRow::new("Magazine Size", "6", HudLootCompareArrow::Better),
            ],
            element_label: Some("Fire".to_string()),
            action_prompt: Some("[E] Pick Up".to_string()),
        };

        driver.sync_ground_loot_card(Some(&card));
        assert!(driver.active_ground_loot_card().is_some());
        assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());

        assert_eq!(
            player.get_variable(handle, "p1.outerequip._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.outerequip.playFrame").unwrap(),
            AsValue::String("in".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.manufacturer.maker")
                .unwrap(),
            AsValue::String("jakobs".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.manufacturer.tint")
                .unwrap(),
            AsValue::Number(f64::from(card.rarity_hex_u32()))
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.stat1.recArrow")
                .unwrap(),
            AsValue::String("up".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.stat1.recIcon")
                .unwrap(),
            AsValue::String("weaponDamage".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.stat2.recArrow")
                .unwrap(),
            AsValue::String("down".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.stat3.recArrow")
                .unwrap(),
            AsValue::String("same".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.stat4.recArrow")
                .unwrap(),
            AsValue::String("blank".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.stat4.arrow._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.stat6._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.stat7._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.frame").unwrap(),
            AsValue::String("pickup".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc").unwrap(),
            AsValue::String("[E] PICK UP".to_string())
        );

        // Even when `state.use_prompt` carries a verbose pickup string with rarity/item name and
        // `| Hold [E] Equip`, the visible ground-loot card condenses `p1.tools.desc` to `[E] PICK UP`
        // so long item names never collide with the right-hand comparison card.
        let mut st_verbose = st.clone();
        st_verbose.set_interact_prompt_text(Some(
            "[E] Pick up [Legendary] Dahl Stopping Emperor | Hold [E] Equip",
        ));
        assert!(driver.tick(&mut player, &st_verbose, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc").unwrap(),
            AsValue::String("[E] PICK UP".to_string())
        );

        // Diff-skip: steady tick with unchanged card issues ZERO extra AVM1 calls.
        let calls_after_show = driver.avm_calls_total();
        assert!(driver.tick(&mut player, &st_verbose, 1.0 / 30.0).unwrap());
        assert_eq!(driver.avm_calls_total(), calls_after_show);

        // Hide clears `p1.outerequip` ("off" + _visible = false) and clears `p1.tools`.
        driver.sync_ground_loot_card(None);
        assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.outerequip.stopFrame").unwrap(),
            AsValue::String("off".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.outerequip._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.frame").unwrap(),
            AsValue::String("none".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools._visible").unwrap(),
            AsValue::Bool(false)
        );
    }

    fn readback_rgba(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) -> Vec<u8> {
        let width = texture.width();
        let height = texture.height();
        let unpadded_bpr = width * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bpr = unpadded_bpr.div_ceil(align) * align;
        let buf_size = u64::from(padded_bpr) * u64::from(height);
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wf5 hud loot card readback"),
            size: buf_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wf5 hud loot card copy"),
        });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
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
        queue.submit([encoder.finish()]);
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

    fn count_region_diff_pixels(
        a: &[u8],
        b: &[u8],
        width: u32,
        x0: u32,
        y0: u32,
        x1: u32,
        y1: u32,
    ) -> usize {
        let mut diff = 0usize;
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * width + x) * 4) as usize;
                if a[i..i + 4] != b[i..i + 4] {
                    diff += 1;
                }
            }
        }
        diff
    }

    /// Real-install wgpu verification for Lane WF5:
    /// Loads the real installed `UI_HUD.HUD` (`HUD.swf` + `SharedWillowComponents.swf` + font library),
    /// verifies that `sync_ground_loot_card(Some(&card))` drives `p1.outerequip` / `p1.outerequip.equipcard`
    /// and renders visible comparison-card pixels on `wgpu`, and that `sync_ground_loot_card(None)`
    /// clears every card pixel back to baseline cleanly with 0 wgpu errors.
    #[test]
    #[ignore = "requires installed Borderlands 2 packages (Startup.upk, WillowGame.upk)"]
    fn real_bl2_hud_ground_loot_card_wgpu_pixels_show_and_hide_cleanly() {
        use crate::executor::block_on;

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
            label: Some("ow-host wf5 ground loot card wgpu test"),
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
        player
            .register_virtual_assets(bundle.virtual_assets.clone())
            .expect("register_virtual_assets must succeed");
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", bundle.hud_swf.clone()))
            .expect("UI_HUD/HUD.swf must load");

        let mut driver: Bl2HudMovieDriver = Bl2HudDriver::new(handle);
        let state = Bl2HudState::default();
        for _ in 0..HUD_PREWARM_FRAMES {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }
        assert!(driver.is_booted(), "UI_HUD.HUD must boot");
        assert!(driver.is_3d_turn_applied(), "3D turn must apply after prewarm");

        // 1. Baseline frame with ground-loot card hidden.
        let base_tex = player.render_to_texture(handle).unwrap();
        let base_rgba = readback_rgba(&device, &queue, &base_tex);

        // 2. Show ground-loot comparison card on `p1.outerequip.equipcard`.
        let card = HudGroundLootCardView {
            title: "Synth Iron Revolver".to_string(),
            rarity_name: "Rare".to_string(),
            rarity_color_rgb: [0.22, 0.55, 1.0],
            manufacturer: "Jakobs".to_string(),
            item_kind_label: "Pistol".to_string(),
            level_req: 8,
            value_credits: 540,
            stat_rows: vec![
                HudGroundLootStatRow::new("Damage", "48", HudLootCompareArrow::Better),
                HudGroundLootStatRow::new("Accuracy", "91.4", HudLootCompareArrow::Worse),
                HudGroundLootStatRow::new("Fire Rate", "6.2", HudLootCompareArrow::Equal),
                HudGroundLootStatRow::new("Reload Speed", "1.9", HudLootCompareArrow::None),
                HudGroundLootStatRow::new("Magazine Size", "6", HudLootCompareArrow::Better),
            ],
            element_label: Some("Fire".to_string()),
            action_prompt: Some("[E] Pick Up".to_string()),
        };
        driver.sync_ground_loot_card(Some(&card));
        for _ in 0..10 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }

        let outer_frame = player
            .get_variable(handle, "p1.outerequip._currentframe")
            .unwrap();
        let outer_vis = player
            .get_variable(handle, "p1.outerequip._visible")
            .unwrap();
        let card_vis = player
            .get_variable(handle, "p1.outerequip.equipcard._visible")
            .unwrap();
        let stat1_arr = player
            .get_variable(handle, "p1.outerequip.equipcard.stat1.arrow._currentframe")
            .unwrap();
        let stat2_arr = player
            .get_variable(handle, "p1.outerequip.equipcard.stat2.arrow._currentframe")
            .unwrap();
        let stat3_arr = player
            .get_variable(handle, "p1.outerequip.equipcard.stat3.arrow._currentframe")
            .unwrap();
        let stat4_arr = player
            .get_variable(handle, "p1.outerequip.equipcard.stat4.arrow._currentframe")
            .unwrap();
        let shown_tex = player.render_to_texture(handle).unwrap();
        let shown_rgba = readback_rgba(&device, &queue, &shown_tex);
        // Right-side card area around `p1.outerequip` (`x ~ 760..1240, y ~ 260..660`).
        let shown_card_diff = count_region_diff_pixels(&base_rgba, &shown_rgba, w, 760, 260, 1240, 660);
        let shown_full_diff = count_region_diff_pixels(&base_rgba, &shown_rgba, w, 0, 0, w, h);

        // 3. Hide ground-loot comparison card and verify pixels clear cleanly back to baseline.
        driver.sync_ground_loot_card(None);
        for _ in 0..5 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }
        let hidden_vis = player
            .get_variable(handle, "p1.outerequip._visible")
            .unwrap();
        let hidden_frame = player
            .get_variable(handle, "p1.outerequip._currentframe")
            .unwrap();
        let hidden_tex = player.render_to_texture(handle).unwrap();
        let hidden_rgba = readback_rgba(&device, &queue, &hidden_tex);
        let hidden_card_residual = count_region_diff_pixels(&base_rgba, &hidden_rgba, w, 760, 260, 1240, 660);

        println!(
            "WF5 wgpu ground-loot card: outer_frame={outer_frame:?} outer_vis={outer_vis:?} card_vis={card_vis:?} arrows=({stat1_arr:?},{stat2_arr:?},{stat3_arr:?},{stat4_arr:?}) shown_card_diff={shown_card_diff} shown_full_diff={shown_full_diff} hidden_frame={hidden_frame:?} hidden_vis={hidden_vis:?} hidden_card_residual={hidden_card_residual}"
        );

        assert_eq!(outer_vis, AsValue::Bool(true));
        assert_eq!(card_vis, AsValue::Bool(true));
        assert_eq!(stat1_arr, AsValue::Number(1.0));
        assert_eq!(stat2_arr, AsValue::Number(2.0));
        assert_eq!(stat3_arr, AsValue::Number(3.0));
        assert_eq!(stat4_arr, AsValue::Number(4.0));
        assert!(
            shown_card_diff > 1500,
            "expected >1500 visible card pixels in right-side region, got {shown_card_diff}"
        );
        assert_eq!(hidden_vis, AsValue::Bool(false));
        assert_eq!(
            hidden_card_residual, 0,
            "expected 0 residual card pixels after hide, got {hidden_card_residual}"
        );

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert!(
            errors.lock().unwrap().is_empty(),
            "unexpected wgpu errors: {:?}",
            errors.lock().unwrap()
        );
    }
