    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};
    use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

    use super::*;

    /// Synthetic 1-frame SWF exposing `p1.ring` (`dangerous`, `health.bar`, `shield`, `npc`, `minibar`)
    /// and `p1.bossModule` (`bossName`, `bossLevel`, `bossBar`, `bossShield`) with zero game bytes
    /// (AGENTS.md rule 9; lane UI-PARITY-A, AI-assisted (Antigravity / Gemini 4 Neon)).
    fn build_enemy_boss_bars_mock_swf() -> Vec<u8> {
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
            fn set_i32_field(&mut self, path: &[&str], field: &str, value: i32) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(field);
                self.push_i32(value);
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

        // `p1.ring` hierarchy
        a.init_child_obj(&["p1"], "ring");
        a.attach_recorder(&["p1", "ring"], "gotoAndStop", "frame");
        a.init_child_obj(&["p1", "ring"], "dangerous");
        a.attach_recorder(&["p1", "ring", "dangerous"], "gotoAndStop", "frame");
        a.init_child_obj(&["p1", "ring", "dangerous"], "ename");
        a.set_i32_field(&["p1", "ring", "dangerous", "ename"], "textWidth", 120);
        a.init_child_obj(&["p1", "ring", "dangerous"], "elevel");
        a.init_child_obj(&["p1", "ring", "dangerous"], "TextBkgd");
        a.init_child_obj(&["p1", "ring"], "health");
        a.attach_recorder(&["p1", "ring", "health"], "gotoAndStop", "frame");
        a.init_child_obj(&["p1", "ring", "health"], "bar");
        a.attach_recorder(&["p1", "ring", "health", "bar"], "gotoAndStop", "frame");
        a.init_child_obj(&["p1", "ring"], "shield");
        a.attach_recorder(&["p1", "ring", "shield"], "gotoAndStop", "frame");
        a.init_child_obj(&["p1", "ring"], "npc");
        a.init_child_obj(&["p1", "ring"], "minibar");

        // `p1.bossModule` hierarchy
        a.init_child_obj(&["p1"], "bossModule");
        a.init_child_obj(&["p1", "bossModule"], "bossName");
        a.init_child_obj(&["p1", "bossModule"], "bossLevel");
        a.init_child_obj(&["p1", "bossModule"], "bossBar");
        a.attach_recorder(&["p1", "bossModule", "bossBar"], "gotoAndStop", "frame");
        a.init_child_obj(&["p1", "bossModule"], "bossShield");
        a.attach_recorder(&["p1", "bossModule", "bossShield"], "gotoAndStop", "frame");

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
        swf::write_swf(&header, &tags, &mut out).expect("enemy/boss bar mock SWF must serialize");
        out
    }

    #[test]
    fn enemy_bar_frame_direction_threat_tiers_and_snapshot_forwarding() {
        // Verified `bar_frame_down` direction in `HUD.swf`: frame 1 = 100% full, frame 100 = 0% empty.
        assert_eq!(enemy_bar_frame_down(1.0), 1);
        assert_eq!(enemy_bar_frame_down(0.5), 51);
        assert_eq!(enemy_bar_frame_down(0.001), 99);
        assert_eq!(enemy_bar_frame_down(0.0), 100);
        assert_eq!(enemy_bar_frame_down(-0.5), 100);
        assert_eq!(enemy_bar_frame_down(f32::NAN), 100);

        assert_eq!(EnemyBarHealthKind::Flesh.bar_frame_label(), "enemy");
        assert_eq!(EnemyBarHealthKind::Armor.bar_frame_label(), "armor");
        assert_eq!(EnemyBarHealthKind::Friendly.bar_frame_label(), "friendly");

        assert_eq!(EnemyBarThreatKind::from_level_delta(8, 8), EnemyBarThreatKind::Normal);
        assert_eq!(EnemyBarThreatKind::from_level_delta(10, 8), EnemyBarThreatKind::Normal);
        assert_eq!(EnemyBarThreatKind::from_level_delta(11, 8), EnemyBarThreatKind::Dangerous);
        assert_eq!(EnemyBarThreatKind::from_level_delta(12, 8), EnemyBarThreatKind::Dangerous);
        assert_eq!(EnemyBarThreatKind::from_level_delta(13, 8), EnemyBarThreatKind::Deadly);
        assert_eq!(EnemyBarThreatKind::Normal.text_color_hex(), "#DFFBFF");
        assert_eq!(EnemyBarThreatKind::Friendly.text_color_hex(), "#B4F7A6");

        let target = TargetEnemyHudState {
            display_name: "Synth Marauder".to_string(),
            level: 9,
            health_frac: 0.75,
            shield_frac: 0.4,
            has_shield: true,
            health_kind: EnemyBarHealthKind::Flesh,
            threat: EnemyBarThreatKind::Normal,
        };
        let boss = BossEnemyHudState {
            display_name: "Synth Warlord".to_string(),
            level: 12,
            health_frac: 0.6,
            shield_frac: 0.25,
            has_shield: true,
        };
        let hud_snap = HudSnapshot {
            target_enemy_hud: Some(target.clone()),
            boss_enemy_hud: Some(boss.clone()),
            ..HudSnapshot::default()
        };
        let play_state = Bl2HudState::from_play_snapshots(Some(&hud_snap), None);
        assert_eq!(play_state.target_enemy.as_ref(), Some(&target));
        assert_eq!(play_state.boss_enemy.as_ref(), Some(&boss));

        let snap_state = Bl2HudState::from_snapshots(Some(&hud_snap), None, WeaponFamily::Pistol);
        assert_eq!(snap_state.target_enemy.as_ref(), Some(&target));
        assert_eq!(snap_state.boss_enemy.as_ref(), Some(&boss));
    }

    #[test]
    fn native_ring_and_boss_module_driver_sync_show_hide_threats_fonts_and_diff_skip() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "SynthPkg.EnemyBossBars",
                build_enemy_boss_bars_mock_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        // 1. Boot with neither target nor boss: both `p1.ring` and `p1.bossModule` stay hidden.
        let mut st = Bl2HudState::default();
        assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.ring._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.frame").unwrap(),
            AsValue::String("none".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule._visible").unwrap(),
            AsValue::Bool(false)
        );

        // 2. Show shielded Flesh target enemy (Normal threat).
        st.target_enemy = Some(TargetEnemyHudState {
            display_name: "Synth <Raider>".to_string(),
            level: 8,
            health_frac: 0.75,
            shield_frac: 0.50,
            has_shield: true,
            health_kind: EnemyBarHealthKind::Flesh,
            threat: EnemyBarThreatKind::Normal,
        });
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.ring._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.frame").unwrap(),
            AsValue::String("full".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.health._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.npc._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.dangerous.frame").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.dangerous.ename.html").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.dangerous.ename.htmlText").unwrap(),
            AsValue::String(
                "<p align=\"left\"><font face=\"$WillowCompact\" size=\"18\" color=\"#DFFBFF\">Synth &lt;Raider&gt;</font></p>"
                    .to_string()
            )
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.dangerous.elevel.htmlText").unwrap(),
            AsValue::String(
                "<p align=\"right\"><font face=\"$WillowCompact\" size=\"22\" color=\"#DFFBFF\">08</font></p>"
                    .to_string()
            )
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.champion._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.dangerous.TextBkgd._width").unwrap(),
            AsValue::Number(197.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.health.frame").unwrap(),
            AsValue::Number(f64::from(enemy_bar_frame_down(0.75)))
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.health.bar.frame").unwrap(),
            AsValue::String("enemy".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.shield._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.shield.frame").unwrap(),
            AsValue::Number(f64::from(enemy_bar_frame_down(0.50)))
        );

        // Diff-skip: unchanged steady sync issues ZERO extra AVM1 calls.
        let calls_after_show = driver.avm_calls_total();
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_after_show);

        // 3. Switch to Deadly Armored unshielded enemy (skull + yellow armor bar + shield "none").
        st.target_enemy = Some(TargetEnemyHudState {
            display_name: "Synth Loader".to_string(),
            level: 15,
            health_frac: 0.40,
            shield_frac: 0.0,
            has_shield: false,
            health_kind: EnemyBarHealthKind::Armor,
            threat: EnemyBarThreatKind::Deadly,
        });
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.ring.dangerous.frame").unwrap(),
            AsValue::String("deadly".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.health.bar.frame").unwrap(),
            AsValue::String("armor".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.shield.frame").unwrap(),
            AsValue::String("none".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.shield._visible").unwrap(),
            AsValue::Bool(false)
        );

        // 4. Switch to Friendly target (green `#B4F7A6` text & `"friendly"` bar).
        st.target_enemy = Some(TargetEnemyHudState {
            display_name: "Synth Ally".to_string(),
            level: 8,
            health_frac: 1.0,
            shield_frac: 0.0,
            has_shield: false,
            health_kind: EnemyBarHealthKind::Friendly,
            threat: EnemyBarThreatKind::Friendly,
        });
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.ring.dangerous.frame").unwrap(),
            AsValue::String("friendly".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.health.bar.frame").unwrap(),
            AsValue::String("friendly".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.dangerous.ename.htmlText").unwrap(),
            AsValue::String(
                "<p align=\"left\"><font face=\"$WillowCompact\" size=\"18\" color=\"#B4F7A6\">Synth Ally</font></p>"
                    .to_string()
            )
        );

        // 5. Hide target enemy: `p1.ring` jumps to `"none"` and `_visible = false`.
        st.target_enemy = None;
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.ring.frame").unwrap(),
            AsValue::String("none".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring._visible").unwrap(),
            AsValue::Bool(false)
        );

        // 6. Boss bar (`p1.bossModule`): shielded -> deduplicates matching `p1.ring` -> unshielded -> hidden.
        st.target_enemy = Some(TargetEnemyHudState {
            display_name: "Synth Boss".to_string(),
            level: 10,
            health_frac: 0.80,
            shield_frac: 0.25,
            has_shield: true,
            health_kind: EnemyBarHealthKind::Flesh,
            threat: EnemyBarThreatKind::Normal,
        });
        st.boss_enemy = Some(BossEnemyHudState {
            display_name: "Synth Boss".to_string(),
            level: 10,
            health_frac: 0.80,
            shield_frac: 0.25,
            has_shield: true,
        });
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.ring._visible").unwrap(),
            AsValue::Bool(false),
            "p1.ring must stay hidden when the aimed enemy is already shown on p1.bossModule"
        );
        st.target_enemy = None;
        assert_eq!(
            player.get_variable(handle, "p1.bossModule._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule.bossName.htmlText").unwrap(),
            AsValue::String(
                "<p align=\"left\"><font face=\"$WillowCompact\" size=\"21\" color=\"#FFFFFF\">Synth Boss</font></p>"
                    .to_string()
            )
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule.bossLevel.htmlText").unwrap(),
            AsValue::String(
                "<p align=\"right\"><font face=\"$WillowCompact\" size=\"21\" color=\"#FFFFFF\">10</font></p>"
                    .to_string()
            )
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule.bossBar.frame").unwrap(),
            AsValue::Number(f64::from(enemy_bar_frame_down(0.80)))
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule.bossShield._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule.bossShield.frame").unwrap(),
            AsValue::Number(f64::from(enemy_bar_frame_down(0.25)))
        );

        st.boss_enemy.as_mut().unwrap().shield_frac = 0.0;
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.bossModule.bossShield._visible").unwrap(),
            AsValue::Bool(false)
        );

        st.boss_enemy = None;
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.bossModule._visible").unwrap(),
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
            label: Some("ui-parity-a enemy bar readback"),
            size: buf_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("ui-parity-a enemy bar copy"),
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

    fn count_diff_pixels(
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

    /// Real-SWF wgpu Ruffle verification for Lane UI-PARITY-A:
    /// Loads `local/ui/run/UI_HUD/HUD.swf` + font library, confirms `p1.ring` and `p1.bossModule`
    /// start hidden on boot, verifies live frame indices & crisp rendered pixels for both clips when
    /// active, and verifies pixels clear cleanly when hidden.
    #[test]
    #[ignore = "requires locally converted local/ui/run/UI_HUD/HUD.swf"]
    fn real_bl2_hud_swf_renders_p1_ring_and_boss_module_pixels_cleanly() {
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
                "skipping real_bl2_hud_swf_renders_p1_ring_and_boss_module_pixels_cleanly: missing {}",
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
            label: Some("ow-host ui-parity-a enemy bar wgpu test"),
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
            player.get_variable(handle, "p1.ring._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule._visible").unwrap(),
            AsValue::Bool(false)
        );

        let base_tex = player.render_to_texture(handle).unwrap();
        let base_rgba = readback_rgba(&device, &queue, &base_tex);

        // Activate both `p1.ring` (Deadly shielded enemy) and `p1.bossModule` (shielded boss).
        state.target_enemy = Some(TargetEnemyHudState {
            display_name: "SYNTH MARAUDER".to_string(),
            level: 14,
            health_frac: 0.65,
            shield_frac: 0.50,
            has_shield: true,
            health_kind: EnemyBarHealthKind::Flesh,
            threat: EnemyBarThreatKind::Deadly,
        });
        state.boss_enemy = Some(BossEnemyHudState {
            display_name: "SYNTH BOSS".to_string(),
            level: 12,
            health_frac: 0.75,
            shield_frac: 0.40,
            has_shield: true,
        });
        for _ in 0..4 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }

        assert_eq!(
            player.get_variable(handle, "p1.ring._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring._currentframe").unwrap(),
            AsValue::Number(12.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.health._currentframe").unwrap(),
            AsValue::Number(f64::from(enemy_bar_frame_down(0.65)))
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.health.bar._currentframe").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.shield._currentframe").unwrap(),
            AsValue::Number(f64::from(enemy_bar_frame_down(0.50)))
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.dangerous._currentframe").unwrap(),
            AsValue::Number(3.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule.bossBar._currentframe").unwrap(),
            AsValue::Number(f64::from(enemy_bar_frame_down(0.75)))
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule.bossShield._currentframe").unwrap(),
            AsValue::Number(f64::from(enemy_bar_frame_down(0.40)))
        );

        let shown_tex = player.render_to_texture(handle).unwrap();
        let shown_rgba = readback_rgba(&device, &queue, &shown_tex);
        // `p1.bossModule` sits at the top edge (`y ~ 0..140`); `p1.ring` sits above crosshair (`y ~ 150..320`).
        let boss_diff = count_diff_pixels(&base_rgba, &shown_rgba, w, 250, 0, 1030, 140);
        let ring_diff = count_diff_pixels(&base_rgba, &shown_rgba, w, 360, 150, 920, 320);
        println!(
            "UI-PARITY-A wgpu real HUD.swf: boss_diff={boss_diff} ring_diff={ring_diff}"
        );
        assert!(
            boss_diff > 500,
            "expected >500 crisp pixels for p1.bossModule, got {boss_diff}"
        );
        assert!(
            ring_diff > 500,
            "expected >500 crisp pixels for p1.ring, got {ring_diff}"
        );

        // Hide both bars and verify clean return to baseline.
        state.target_enemy = None;
        state.boss_enemy = None;
        for _ in 0..3 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }
        assert_eq!(
            player.get_variable(handle, "p1.ring._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule._visible").unwrap(),
            AsValue::Bool(false)
        );
        let hidden_tex = player.render_to_texture(handle).unwrap();
        let hidden_rgba = readback_rgba(&device, &queue, &hidden_tex);
        let residual_boss = count_diff_pixels(&base_rgba, &hidden_rgba, w, 250, 0, 1030, 140);
        let ring_cleared_diff = count_diff_pixels(&shown_rgba, &hidden_rgba, w, 360, 150, 920, 320);
        let residual_ring_upper = count_diff_pixels(&base_rgba, &hidden_rgba, w, 360, 150, 920, 250);
        // Step one more steady frame with both bars hidden: region must remain pixel-identical.
        driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        let steady_tex = player.render_to_texture(handle).unwrap();
        let steady_rgba = readback_rgba(&device, &queue, &steady_tex);
        let steady_ring_diff = count_diff_pixels(&hidden_rgba, &steady_rgba, w, 360, 150, 920, 250);
        println!(
            "UI-PARITY-A wgpu after hide: residual_boss={residual_boss} residual_ring_upper={residual_ring_upper} ring_cleared_diff={ring_cleared_diff} steady_ring_diff={steady_ring_diff}"
        );
        assert_eq!(residual_boss, 0, "expected 0 residual boss bar pixels after hide");
        assert_eq!(residual_ring_upper, 0, "expected 0 residual upper target bar pixels after hide");
        assert!(
            ring_cleared_diff > 500,
            "hiding p1.ring must clear >500 rendered bar pixels, got {ring_cleared_diff}"
        );
        assert_eq!(steady_ring_diff, 0, "expected 0 pixel drift once p1.ring is hidden");

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert!(
            errors.lock().unwrap().is_empty(),
            "unexpected wgpu errors: {:?}",
            errors.lock().unwrap()
        );
    }

    /// Builds a minimal synthetic 1-frame `p1` SWF with two turned child MovieClips (`p1.health` at
    /// `_yrotation = +25` and `p1.bullets` at `_yrotation = -25`) carrying real vector fills so
    /// `getBounds` is valid for testing [`Bl2HudDriver::apply_hud_3d_turn`] (AGENTS.md rule 9).
    fn build_turned_p1_clusters_swf() -> Vec<u8> {
        use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
        const OP_PUSH: u8 = 0x96;

        let push_str = |buf: &mut Vec<u8>, s: &str| {
            let mut p = Vec::with_capacity(s.len() + 2);
            p.push(0);
            p.extend_from_slice(s.as_bytes());
            p.push(0);
            buf.push(OP_PUSH);
            buf.extend_from_slice(&(p.len() as u16).to_le_bytes());
            buf.extend_from_slice(&p);
        };
        let push_i32 = |buf: &mut Vec<u8>, v: i32| {
            let mut p = [0u8; 5];
            p[0] = 7;
            p[1..5].copy_from_slice(&v.to_le_bytes());
            buf.push(OP_PUSH);
            buf.extend_from_slice(&5u16.to_le_bytes());
            buf.extend_from_slice(&p);
        };
        let set_prop = |buf: &mut Vec<u8>, path: &[&str], prop: &str, val: i32| {
            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in path {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, prop);
            push_i32(buf, val);
            buf.push(OP_SET_MEMBER);
        };
        let call_clip_method = |buf: &mut Vec<u8>, path: &[&str], method: &str, args: &[i32]| {
            // AVM1 CallMethod pops arguments in reverse order (first arg on top of stack).
            for &arg in args.iter().rev() {
                push_i32(buf, arg);
            }
            push_i32(buf, args.len() as i32);
            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in path {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, method);
            buf.push(OP_CALL_METHOD);
            buf.push(OP_POP);
        };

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
        set_prop(&mut a, &["p1"], "_x", 216);
        set_prop(&mut a, &["p1"], "_y", 30);

        for (depth, name, x, y, yrot) in [
            (1, "health", -120, 560, 25),
            (2, "bullets", 760, 560, -25),
        ] {
            push_i32(&mut a, depth);
            push_str(&mut a, name);
            push_i32(&mut a, 2);
            push_str(&mut a, "_root");
            a.push(OP_GET_VAR);
            push_str(&mut a, "p1");
            a.push(OP_GET_MEMBER);
            push_str(&mut a, "createEmptyMovieClip");
            a.push(OP_CALL_METHOD);
            a.push(OP_POP);

            // Draw a 200x40 filled rectangle so `getBounds` returns non-empty local bounds.
            call_clip_method(&mut a, &["p1", name], "beginFill", &[0x00FF_0000, 100]);
            call_clip_method(&mut a, &["p1", name], "moveTo", &[0, 0]);
            call_clip_method(&mut a, &["p1", name], "lineTo", &[200, 0]);
            call_clip_method(&mut a, &["p1", name], "lineTo", &[200, 40]);
            call_clip_method(&mut a, &["p1", name], "lineTo", &[0, 40]);
            call_clip_method(&mut a, &["p1", name], "endFill", &[]);

            set_prop(&mut a, &["p1", name], "_x", x);
            set_prop(&mut a, &["p1", name], "_y", y);
            set_prop(&mut a, &["p1", name], "_yrotation", yrot);
        }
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
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic turned-p1 SWF must serialize");
        out
    }

    #[test]
    fn apply_hud_3d_turn_gpu_warp_scales_p1_only_while_legacy_affine_turns_children() {
        let swf = build_turned_p1_clusters_swf();
        let expected_p1x = HUD_STAGE_CX + (216.0 - HUD_STAGE_CX) * HUD_3D_SCALE;
        let expected_p1y = HUD_STAGE_CY + (30.0 - HUD_STAGE_CY) * HUD_3D_SCALE;
        let expected_scale = 100.0 * HUD_3D_SCALE;

        let read_num = |player: &mut RuffleMoviePlayer, handle: MovieHandle, path: &str| -> f64 {
            match player.get_variable(handle, path).expect("read variable") {
                AsValue::Number(n) => n,
                other => panic!("expected Number at {path}, got {other:?}"),
            }
        };

        // 1. Default legacy affine mode (`gpu_hud_warp == false`) keeps existing child clip shrinking/shifting.
        let mut legacy_player = RuffleMoviePlayer::new_headless();
        let legacy_handle = legacy_player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", swf.clone()))
            .expect("load legacy synthetic HUD");
        let mut legacy_driver = Bl2HudDriver::new(legacy_handle);
        assert!(!legacy_driver.gpu_hud_warp(), "gpu_hud_warp must default to false");
        assert!(legacy_driver.try_boot(&mut legacy_player).expect("boot legacy"));
        let turned_legacy = legacy_driver
            .apply_hud_3d_turn(&mut legacy_player)
            .expect("legacy apply_hud_3d_turn");
        assert!(legacy_driver.is_3d_turn_applied());
        assert_eq!(turned_legacy, vec!["bullets".to_string(), "health".to_string()]);
        assert!((read_num(&mut legacy_player, legacy_handle, "p1._x") - expected_p1x).abs() < 0.25);
        assert!((read_num(&mut legacy_player, legacy_handle, "p1._y") - expected_p1y).abs() < 0.25);
        assert!((read_num(&mut legacy_player, legacy_handle, "p1._xscale") - expected_scale).abs() < 0.1);
        assert!((read_num(&mut legacy_player, legacy_handle, "p1._yscale") - expected_scale).abs() < 0.1);
        assert!(
            (read_num(&mut legacy_player, legacy_handle, "p1.health._xscale") - 100.0).abs() > 1.0,
            "legacy affine mode must shrink turned p1.health._xscale"
        );
        assert!(
            (read_num(&mut legacy_player, legacy_handle, "p1.bullets._xscale") - 100.0).abs() > 1.0,
            "legacy affine mode must shrink turned p1.bullets._xscale"
        );

        // 2. GPU warp mode (`set_gpu_hud_warp(true)`) scales ONLY `p1` by `HUD_3D_SCALE` about stage center
        //    and leaves individual turned child clips completely flat so `Hud3dWarp` does not double-transform.
        let mut gpu_player = RuffleMoviePlayer::new_headless();
        let gpu_handle = gpu_player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", swf))
            .expect("load gpu-warp synthetic HUD");
        let mut gpu_driver = Bl2HudDriver::new(gpu_handle);
        gpu_driver.set_gpu_hud_warp(true);
        assert!(gpu_driver.gpu_hud_warp());
        assert!(gpu_driver.try_boot(&mut gpu_player).expect("boot gpu-warp"));
        let turned_gpu = gpu_driver
            .apply_hud_3d_turn(&mut gpu_player)
            .expect("gpu-warp apply_hud_3d_turn");
        assert!(gpu_driver.is_3d_turn_applied());
        assert!(
            turned_gpu.is_empty(),
            "GPU warp mode must not affine-turn individual child clips, got {turned_gpu:?}"
        );
        assert!((read_num(&mut gpu_player, gpu_handle, "p1._x") - expected_p1x).abs() < 0.25);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1._y") - expected_p1y).abs() < 0.25);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1._xscale") - expected_scale).abs() < 0.1);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1._yscale") - expected_scale).abs() < 0.1);
        // Child clips remain at exact authored flat position & 100% scale.
        assert!((read_num(&mut gpu_player, gpu_handle, "p1.health._x") - (-120.0)).abs() < 0.1);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1.health._y") - 560.0).abs() < 0.1);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1.health._xscale") - 100.0).abs() < 0.1);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1.health._yscale") - 100.0).abs() < 0.1);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1.bullets._x") - 760.0).abs() < 0.1);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1.bullets._y") - 560.0).abs() < 0.1);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1.bullets._xscale") - 100.0).abs() < 0.1);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1.bullets._yscale") - 100.0).abs() < 0.1);
    }
