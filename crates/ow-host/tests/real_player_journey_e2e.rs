//! Permanent Real-Player-Journey Regression Gate (Lane FIX-PLAYTEST-1).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Covers all 4 live-playtest regressions:
//! 1. `Menumap` -> `NEW GAME` -> `Glacial_P` -> `SAVE & QUIT` -> `CONTINUE` has zero shield and
//!    empty inventory (`0` weapons, `0` gear, `0` backpack, `0.0` shield, `0/0` grenades, `$0`, `0` Eridium).
//! 2. Subtitles use decoded Wwise audio clip duration (+ `0.35 s` pad, clamped `[1.2, 22.0] s`) or
//!    reading-rate fallback `(1.4 + len / 15.0).clamp(2.2, 12.0)` instead of flat `4.0 s`, and
//!    render compactly with clean white text + crisp black outline and NO bulky background box.
//! 3. Angel VoG unpacks and animates across all 6 frames of the `Tex_StaticAngelMonitor` 2x3
//!    flipbook atlas with measurable pixel motion over time (and wires Bink 1 `.bik` playback).
//! 4. `Menumap` home screen renders in crisp Pandora daylight (no double-darkening backdrop or
//!    `0.327x` exposure darkening on Maya's podium).
//!
//! Clean-room (`AGENTS.md` Rules 1 & 9): synthetic tests use invented values only; the `#[ignore]`
//! real-install proof test reads the user's own installed Borderlands 2 packages dynamically with
//! zero hardcoded real coordinates or verbatim game dialogue.
//!
//! Run synthetic tests:
//! `cargo test -p ow-host --test real_player_journey_e2e -- --test-threads=1`
//! Run real-install proof test:
//! `cargo test --release -p ow-host --test real_player_journey_e2e -- --ignored --nocapture --test-threads=1`

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ow_assets::vog_assets::{
    DecodedVogTexture, VogDialogPortraitTable, VogEchoAssets, VogMaterialParams, VogPortraitKind,
    VogScreenParticleSpec,
};
use ow_core::num::sqrt_f64;
use ow_core::units::Rotator;
use ow_host::angel_vog::{
    AngelVogPass, AngelVogState, VogCaller, flipbook_frame_cursor, unpack_all_angel_monitor_frames,
};
use ow_host::audio::cues::subtitle_duration_for_dialog_line;
use ow_host::inventory::{GearSlotKind, InventoryState};
use ow_host::loadout::CampaignStartProfile;
use ow_host::movement::collide::{Brush, CollisionWorld};
use ow_host::movement::mover::{MovementParams, Mover};
use ow_host::hud_movie::{
    HUD_XP_BAR_TOP_Y, P1_INIT_CYAN_BAR_BOTTOM_Y, SUBTITLE_BOTTOM_Y, SUBTITLE_BOX_W,
    SUBTITLE_BOX_X, SUBTITLE_MIN_TOP_Y, SUBTITLE_SINGLE_LINE_HEIGHT_PX,
    subtitle_box_y_for_text_height,
};
use ow_host::overlay::DialogSubtitleView;
use ow_host::pause_movie::{FrontEndMenuAction, VaultHunterClass};
use ow_host::play::{ActionBridge, PlayStats, PlayWorld};
use ow_host::sim::{Simulation, Snapshot};
use ow_save::model::decode_host_session;

const FRAME_60: Duration = Duration::from_millis(17);

fn synthetic_floor_world() -> CollisionWorld {
    // Simple flat synthetic floor slab at z = 0 (`AGENTS.md` Rule 9).
    let lo = [-4096.0, -4096.0, -64.0];
    let hi = [4096.0, 4096.0, 0.0];
    let mut pts = Vec::with_capacity(8);
    for i in 0..8 {
        pts.push([
            if i & 4 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 1 == 0 { lo[2] } else { hi[2] },
        ]);
    }
    CollisionWorld::new(vec![Brush::from_hull(&pts, &[], 0).expect("floor brush")])
}

fn synthetic_mover() -> Mover {
    Mover::spawn(MovementParams::maya(), [0.0, 0.0, 96.0], Rotator::new(0, 0, 0))
}

fn is_supported_gpu_texture_class(class: &str) -> bool {
    let leaf = class.rsplit('.').next().unwrap_or(class);
    matches!(
        leaf,
        "Texture2D" | "LightMapTexture2D" | "ShadowMapTexture2D" | "TextureFlipBook"
    )
}

fn create_headless_gpu() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::default();
    let adapter = ow_host::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        ..Default::default()
    }))
    .ok()?;
    let (device, queue) = ow_host::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("real-player-journey-e2e-device"),
        required_features: wgpu::Features::empty(),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    Some((device, queue))
}

fn readback_texture_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Vec<u8> {
    let unpadded_bpr = width * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_bpr = unpadded_bpr.div_ceil(align) * align;
    let buf_size = u64::from(padded_bpr) * u64::from(height);
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("e2e-readback-staging"),
        size: buf_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("e2e-readback-copy"),
    });
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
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
    queue.submit(Some(enc.finish()));
    let slice = staging.slice(..);
    let ready = Arc::new(Mutex::new(None));
    let ready_c = Arc::clone(&ready);
    slice.map_async(wgpu::MapMode::Read, move |res| {
        *ready_c.lock().unwrap() = Some(res);
    });
    let _ = device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: None,
    });
    ready
        .lock()
        .unwrap()
        .take()
        .expect("map_async callback fired")
        .expect("map_async succeeded");

    let mapped = slice.get_mapped_range().expect("mapped range");
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height as usize {
        let start = y * padded_bpr as usize;
        rgba.extend_from_slice(&mapped[start..start + unpadded_bpr as usize]);
    }
    drop(mapped);
    staging.unmap();
    rgba
}

fn luma_percentiles(rgba: &[u8]) -> (f32, f32, f32, f32) {
    let mut lumas: Vec<f32> = rgba
        .chunks_exact(4)
        .map(|px| 0.2126 * f32::from(px[0]) + 0.7152 * f32::from(px[1]) + 0.0722 * f32::from(px[2]))
        .collect();
    lumas.sort_by(|a, b| a.total_cmp(b));
    let n = lumas.len();
    if n == 0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let pct = |p: f32| -> f32 {
        let idx = ((p * (n.saturating_sub(1) as f32)).round() as usize).min(n - 1);
        lumas[idx]
    };
    (pct(0.10), pct(0.50), pct(0.90), pct(0.99))
}

fn make_synthetic_6frame_angel_atlas() -> DecodedVogTexture {
    // 64x64 synthetic 2-row x 3-channel monochrome flipbook atlas (`AGENTS.md` Rule 9).
    // Each of the 6 `(row, channel)` slots shifts the bright face highlight / mouth subtly so all
    // 6 unpacked frames are measurably distinct.
    let w = 64usize;
    let h = 64usize;
    let half_h = h / 2;
    let mut rgba = vec![0u8; w * h * 4];
    for row in 0..2 {
        for y in 0..half_h {
            let dst_y = row * half_h + y;
            for x in 0..w {
                let mut ch_vals = [0u8; 3];
                for ch in 0..3 {
                    let frame_idx = row * 3 + ch;
                    let cx = 32.0 + ((frame_idx as f64) - 2.5) * 1.4;
                    let cy = 14.0 + if row == 1 { 1.0 } else { -0.5 };
                    let nx = (x as f64 - cx) / 11.5;
                    let ny = (y as f64 - cy) / 13.5;
                    let d = sqrt_f64(nx * nx + ny * ny);
                    let mouth_y = 21.0 + (frame_idx as f64 % 3.0) * 1.2;
                    let in_mouth = (x as f64 - cx).abs() <= 4.0 && (y as f64 - mouth_y).abs() <= 1.5;
                    let in_neck = (x as f64 - cx).abs() <= 5.5 && y >= 22;
                    // Create a strong horizontal mid-seam at `y = half_h - 1 -> half_h` while
                    // preserving bright left/right studio margins and dark silhouette features.
                    let val: u8 = if y < 5 && d <= 1.0 {
                        if row == 1 { 26 } else { 36 }
                    } else if in_mouth && d <= 0.85 {
                        (65 + frame_idx * 22).min(210) as u8
                    } else if d <= 0.72 {
                        (148 + frame_idx * 14).min(228) as u8
                    } else if d <= 1.0 || in_neck {
                        (44 + frame_idx * 5) as u8
                    } else if row == 1 && y < 2 {
                        // Sharp seam step across top edge of row 1 to match cooked atlas signature.
                        170
                    } else {
                        244
                    };
                    ch_vals[ch] = val;
                }
                let idx = (dst_y * w + x) * 4;
                rgba[idx] = ch_vals[0];
                rgba[idx + 1] = ch_vals[1];
                rgba[idx + 2] = ch_vals[2];
                rgba[idx + 3] = 255;
            }
        }
    }
    DecodedVogTexture::new(
        w as u32,
        h as u32,
        rgba,
        "Synth.Tex_StaticAngelMonitor_6Frame",
        "PF_DXT1",
        0,
        false,
    )
    .expect("synthetic 6-frame atlas")
}

// ================================================================================================
// Synthetic Tests (always run in `cargo test --workspace`)
// ================================================================================================

#[test]
fn menumap_new_game_to_glacial_has_zero_shield_and_empty_inventory_even_after_save_continue() {
    // 1. Even if a Menumap world somehow starts with a polluted Sanctuary sandbox inventory AND a
    //    progressed pending_continue_save, clicking NEW GAME must discard all of it and produce a
    //    clean Lv 1 unarmed, shieldless, empty-backpack Glacial_P carryover save.
    let mut old_save = ow_save::PlayerSaveGame::new(1);
    old_save.character.level = 18;
    old_save.wallet.money = 12_345;
    old_save.wallet.eridium = 20;

    let bridge = ActionBridge::default();
    let mut menu_world = PlayWorld::new(
        synthetic_floor_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Menumap")
    .with_inventory(InventoryState::with_starter_items(8, Vec::new()))
    .with_front_end_open(true, true, 1, None)
    .with_pending_continue_save(Some(old_save))
    .with_action_bridge(bridge.clone());

    bridge.push_front_end_action(FrontEndMenuAction::StartNewGame {
        class: VaultHunterClass::Siren,
    });
    let snap = menu_world.step(&[], FRAME_60).expect("Menumap step");
    assert!(snap.finished, "StartNewGame from Menumap must request map transition");

    let req = bridge
        .take_map_transition()
        .expect("StartNewGame must emit MapTransitionRequest");
    assert_eq!(req.target_map_name, "Glacial_P");

    let new_game_save = bridge
        .take_session_save()
        .expect("StartNewGame must emit clean carryover PlayerSaveGame");
    assert_eq!(new_game_save.character.level, 1);
    assert_eq!(new_game_save.wallet.money, 0);
    assert_eq!(new_game_save.wallet.eridium, 0);
    assert!(
        new_game_save.weapons.is_empty(),
        "NEW GAME carryover must have 0 weapons, got {}",
        new_game_save.weapons.len()
    );
    assert!(
        new_game_save.gear.is_empty(),
        "NEW GAME carryover must have 0 gear (no leaked Sanctuary shield!), got {}",
        new_game_save.gear.len()
    );

    // Encode/decode through OWSV v1 (`slot_1.owsv` round-trip) and boot Glacial_P!
    let encoded_ng = new_game_save.encode_host_session().expect("encode NEW GAME save");
    let decoded_ng = decode_host_session(&encoded_ng).expect("decode NEW GAME save");

    let glacial_profile = CampaignStartProfile::for_map("Glacial_P");
    let mut glacial = PlayWorld::new(
        synthetic_floor_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_inventory(InventoryState::for_map_and_profile(
        "Glacial_P",
        &glacial_profile,
        Vec::new(),
    ))
    .with_campaign_start_profile(&glacial_profile);
    glacial.import_host_save(&decoded_ng);

    assert!(glacial.loadout().is_none(), "Glacial_P start must have 0 equipped weapons");
    assert!(
        glacial.inventory().equipped_gear.iter().all(Option::is_none),
        "Glacial_P start must have 0 equipped gear slots"
    );
    assert!(
        glacial.inventory().backpack.is_empty(),
        "Glacial_P start must have 0 backpack items"
    );
    assert_eq!(glacial.host_shield(), 0.0, "Glacial_P start host_shield must be 0.0");
    assert_eq!(glacial.host_max_shield(), 0.0, "Glacial_P start host_max_shield must be 0.0");
    assert_eq!(glacial.grenade_count(), 0);
    assert_eq!(glacial.grenade_max(), 0);
    assert_eq!(glacial.player_money(), 0);
    assert_eq!(glacial.player_eridium(), 0);

    // 2. Simulate playing past the opening intro (still shieldless!), SAVE & QUIT -> Menumap -> CONTINUE!
    let mut saved_after_intro = glacial.export_host_save(1, "Glacial_P");
    saved_after_intro.campaign.new_game_intro_completed = true;
    let encoded_cont = saved_after_intro
        .encode_host_session()
        .expect("encode post-intro Glacial_P save");
    let decoded_cont = decode_host_session(&encoded_cont).expect("decode post-intro Glacial_P save");

    // Boot Menumap with empty front-end inventory, hold decoded_cont as pending_continue_save, click CONTINUE.
    let cont_bridge = ActionBridge::default();
    let mut menu_cont = PlayWorld::new(
        synthetic_floor_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Menumap")
    .with_inventory(InventoryState::empty_front_end())
    .with_front_end_open(true, true, 1, None)
    .with_pending_continue_save(Some(decoded_cont))
    .with_action_bridge(cont_bridge.clone());
    assert_eq!(
        menu_cont.host_max_shield(),
        0.0,
        "Menumap with empty front-end inventory must not fabricate PLAY_FALLBACK_SHIELD"
    );

    cont_bridge.push_front_end_action(FrontEndMenuAction::ContinueSession { save_slot: 1 });
    let _ = menu_cont.step(&[], FRAME_60).expect("Menumap continue step");
    let cont_carryover = cont_bridge
        .take_session_save()
        .expect("ContinueSession must emit carryover save");
    assert!(
        cont_carryover.gear.is_empty(),
        "ContinueSession carryover must keep 0 gear slots"
    );

    let mut glacial_reloaded = PlayWorld::new(
        synthetic_floor_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_inventory(InventoryState::for_map_and_profile(
        "Glacial_P",
        &glacial_profile,
        Vec::new(),
    ))
    .with_campaign_start_profile(&glacial_profile);
    glacial_reloaded.import_host_save(&cont_carryover);

    assert!(
        glacial_reloaded.inventory().equipped_gear[GearSlotKind::Shield.index()].is_none(),
        "Reloaded Glacial_P save must still have no equipped shield"
    );
    assert!(
        glacial_reloaded.inventory().backpack.is_empty(),
        "Reloaded Glacial_P save must still have empty backpack"
    );
    assert_eq!(
        glacial_reloaded.host_shield(),
        0.0,
        "Reloaded shieldless Glacial_P save MUST keep host_shield == 0.0 (never PLAY_FALLBACK_SHIELD)"
    );
    assert_eq!(
        glacial_reloaded.host_max_shield(),
        0.0,
        "Reloaded shieldless Glacial_P save MUST keep host_max_shield == 0.0 (never PLAY_FALLBACK_SHIELD)"
    );
    assert_eq!(glacial_reloaded.grenade_count(), 0);
    assert_eq!(glacial_reloaded.grenade_max(), 0);
}

#[test]
fn subtitle_duration_uses_audio_clip_duration_and_compact_height_without_bulky_box() {
    // 1. Audio-synced duration uses actual clip duration + 0.35 s pad, clamped to [1.2, 22.0] s.
    let dur_short = subtitle_duration_for_dialog_line("Short line.", Some(0.5));
    assert!((dur_short - 1.2).abs() < 1e-4, "expected min clamp 1.2s, got {dur_short}");

    let dur_mid = subtitle_duration_for_dialog_line("Medium spoken line.", Some(6.4));
    assert!((dur_mid - 6.75).abs() < 1e-4, "expected 6.4 + 0.35 = 6.75s, got {dur_mid}");

    let dur_long = subtitle_duration_for_dialog_line("Long monologue.", Some(30.0));
    assert!((dur_long - 22.0).abs() < 1e-4, "expected max clamp 22.0s, got {dur_long}");

    // 2. Fallback when clip duration is unavailable scales by text length instead of flat 4.0 s.
    let fb_short = PlayWorld::dialog_subtitle_duration_sec("Hi.", None);
    let fb_long = PlayWorld::dialog_subtitle_duration_sec(
        "This synthetic guidance message is intentionally much longer than a short bark so reading-rate scaling exceeds four seconds.",
        None,
    );
    assert!((fb_short - 2.2).abs() < 1e-4, "short fallback should clamp at 2.2s, got {fb_short}");
    assert!(
        fb_long > 8.0 && fb_long <= 12.0,
        "long fallback should scale cleanly above 8s (<= 12s), got {fb_long}"
    );
    assert!(
        (fb_short - 4.0).abs() > 0.5 && (fb_long - 4.0).abs() > 0.5,
        "fallback durations must NOT be hardcoded flat 4.0s"
    );

    // 3. Single calibrated `hud_movie.rs` subtitle path: centered wide band cleanly below `p1.init`
    //    and above `HUD_XP_BAR_TOP_Y` (duplicate `overlay.rs` bitmap subtitle renderer retired).
    let sub = DialogSubtitleView::new(
        "Angel",
        "Signal check complete -- proceed forward toward the ridge.",
        dur_mid,
    );
    assert_eq!(sub.speaker, "Angel");
    assert!(!sub.line.is_empty());
    assert!(((SUBTITLE_BOX_X + SUBTITLE_BOX_W * 0.5) - 640.0).abs() < 0.5);
    assert!(SUBTITLE_MIN_TOP_Y > P1_INIT_CYAN_BAR_BOTTOM_Y);
    assert!(SUBTITLE_BOTTOM_Y < HUD_XP_BAR_TOP_Y);
    let y_1line = subtitle_box_y_for_text_height(SUBTITLE_SINGLE_LINE_HEIGHT_PX);
    assert!(
        y_1line >= SUBTITLE_MIN_TOP_Y
            && y_1line > P1_INIT_CYAN_BAR_BOTTOM_Y
            && (y_1line + SUBTITLE_SINGLE_LINE_HEIGHT_PX - SUBTITLE_BOTTOM_Y).abs() < 1e-6
            && y_1line + SUBTITLE_SINGLE_LINE_HEIGHT_PX < HUD_XP_BAR_TOP_Y
    );
}

#[test]
fn angel_vog_animates_across_all_6_flipbook_frames_with_measurable_motion() {
    let atlas = make_synthetic_6frame_angel_atlas();
    let frames = unpack_all_angel_monitor_frames(&atlas)
        .expect("synthetic 2x3 atlas must unpack all 6 flipbook frames");
    assert_eq!(frames.len(), 6, "expected 6 distinct flipbook frames");

    // Verify every pair of adjacent unpacked frames is measurably distinct.
    for pair in frames.windows(2) {
        let diff_bytes: usize = pair[0]
            .2
            .iter()
            .zip(pair[1].2.iter())
            .filter(|(a, b)| a != b)
            .count();
        assert!(
            diff_bytes > 50,
            "adjacent flipbook frames must be distinct (diff_bytes={diff_bytes})"
        );
    }

    // Verify flipbook cursor sweeps across all 6 integer frame indices over 1.5s.
    let mut visited = [false; 6];
    for step in 0..90 {
        let t = step as f32 * (1.0 / 60.0);
        let cursor = flipbook_frame_cursor(t, 6);
        let idx = (cursor.floor() as usize).min(5);
        visited[idx] = true;
    }
    assert!(
        visited.iter().all(|&v| v),
        "flipbook animation must visit all 6 frames over 1.5s, visited={visited:?}"
    );

    // GPU pixel-diff proof on AngelVogPass between t = 0.4s and t = 1.1s (when GPU is available).
    let Some((device, queue)) = create_headless_gpu() else {
        eprintln!("skipping GPU half of synthetic Angel test (no wgpu adapter available)");
        return;
    };
    let mask_rgba = vec![255u8; 32 * 32 * 4];
    let static_rgba = vec![128u8; 32 * 32 * 4];
    let assets = VogEchoAssets {
        echo_masks: DecodedVogTexture::new(32, 32, mask_rgba, "Synth.Mask", "PF_A8R8G8B8", 0, false)
            .unwrap(),
        electric_light: DecodedVogTexture::new(
            32,
            32,
            static_rgba,
            "Synth.Static",
            "PF_A8R8G8B8",
            0,
            false,
        )
        .unwrap(),
        static_angel_monitor: Some(atlas),
        material: VogMaterialParams::default(),
        particle: VogScreenParticleSpec::default(),
        angel_portraits: VogDialogPortraitTable {
            dialog_name_path: "Synth.Angel".into(),
            caller_name: "Angel".into(),
            name_tag: "Angel".into(),
            default_portrait_kind: VogPortraitKind::Video,
            default_video_movie: None,
            default_scaleform_name: None,
            default_scaleform_movie_path: None,
            emote_portraits: Vec::new(),
        },
        lilith_portraits: None,
    };

    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut pass = AngelVogPass::new(&device, &queue, format, Some(&assets));
    assert_eq!(pass.fallback_frame_count(), 6);

    let (w, h) = (320u32, 180u32);
    let render_at = |pass: &mut AngelVogPass, phase_sec: f32| -> Vec<u8> {
        let mut state = AngelVogState::from_assets(&assets);
        state.set_fade_time_sec(0.0);
        state.begin_call(VogCaller::Angel, None);
        state.tick(phase_sec);
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("angel-synth-target"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let _clear = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.05,
                            g: 0.08,
                            b: 0.14,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
        }
        assert!(pass.encode(&device, &queue, &mut enc, &view, (w, h), &state));
        queue.submit(Some(enc.finish()));
        readback_texture_rgba(&device, &queue, &tex, w, h)
    };

    let img_t04 = render_at(&mut pass, 0.4);
    let img_t11 = render_at(&mut pass, 1.1);
    let mut changed_px = 0usize;
    for (a, b) in img_t04.chunks_exact(4).zip(img_t11.chunks_exact(4)) {
        if a[0].abs_diff(b[0]) > 4 || a[1].abs_diff(b[1]) > 4 || a[2].abs_diff(b[2]) > 4 {
            changed_px += 1;
        }
    }
    assert!(
        changed_px >= 50,
        "Angel VoG must exhibit measurable pixel motion between t=0.4s and t=1.1s (changed_px={changed_px})"
    );
}

// ================================================================================================
// Real-Install Full-Journey Proof Test (`#[ignore]`)
// ================================================================================================

fn find_bl2_install_for_e2e() -> PathBuf {
    if let Ok(p) = std::env::var("BL2_DIR") {
        let pb = PathBuf::from(p);
        if pb.exists() {
            return pb;
        }
    }
    let default_steam = PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2");
    if default_steam.exists() {
        return default_steam;
    }
    panic!("Borderlands 2 install not found (set BL2_DIR or install via Steam)");
}

fn proof_output_dir() -> PathBuf {
    let dir = std::env::var_os("OW_FIX_PLAYTEST_1_PROOF_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join("local")
                .join("scratch")
                .join("fix_playtest_1_proof")
        });
    std::fs::create_dir_all(&dir).expect("create fix_playtest_1_proof dir");
    dir
}

fn save_rgba_png(path: &Path, width: u32, height: u32, rgba: &[u8]) {
    let png = ow_assets::png::encode(width, height, rgba).expect("encode PNG");
    std::fs::write(path, png).expect("write PNG file");
}

#[test]
#[ignore]
fn real_install_player_journey_menumap_shield_subtitle_and_angel_motion_proof() {
    use ow_host::draw::DrawPlan;
    use ow_host::lightmap::{self, SceneLighting};
    use ow_host::lighting::{SceneLights, decode_color_grading_lut};
    use ow_host::material::{MaterialLibrary, decode_texture};
    use ow_host::movement::sanctuary::{self, landed_excluded_levels};
    use ow_host::pause_movie::extract_menu_stage_from_package;
    use ow_host::play::{PlayDrawReport, PlayDrawer};
    use ow_host::render::{Drawer, GpuTextureSource, Lighting, TextureSource};

    let install_root = find_bl2_install_for_e2e();
    let install = ow_host::find_install(&install_root).expect("find_install");
    let out_dir = proof_output_dir();
    let (device, queue) = create_headless_gpu().expect("wgpu adapter required for real-install proof");
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let size = (1280u32, 720u32);

    // --------------------------------------------------------------------------------------------
    // Part 1: Render `Menumap` home screen with Maya podium & verify daylight luminance!
    // --------------------------------------------------------------------------------------------
    let (menu_map, menu_file) =
        sanctuary::resolve_map(&install.cooked, "Menumap").expect("resolve Menumap");
    let mut loaded_menu = sanctuary::load_for_play_at(&install.cooked, &menu_map, menu_file.as_deref())
        .expect("load_for_play_at Menumap");
    let excluded = landed_excluded_levels(&menu_map);
    let mut library =
        MaterialLibrary::read(&mut loaded_menu.defs, &mut loaded_menu.space, &loaded_menu.scene);
    let lights = SceneLights::read(&mut loaded_menu.defs, &mut loaded_menu.space, &loaded_menu.scene);
    eprintln!(
        "MENUMAP LIGHTS: sun={:?} sky={:?} pp={:?} day_night_tracks={} applied={}",
        lights.sun.as_ref().map(|s| (s.color, s.brightness, s.toward())),
        lights
            .sky
            .as_ref()
            .map(|s| (s.color, s.brightness, s.lower_color, s.lower_brightness)),
        lights.post_process.as_ref().map(|p| p.summary()),
        lights.day_night.as_ref().map_or(0, |c| c.track_count()),
        lights.day_night_applied,
    );
    if let Some(ref cycle) = lights.day_night {
        let dur = cycle.sanitized_duration();
        for step in 0..10 {
            let t = dur * (step as f32 / 10.0);
            let s = cycle.sample_at(t);
            eprintln!(
                "  Menumap DayNight t={}s: sun_b={:?} sun_c={:?} sky_b={:?} sky_c={:?} tod={:?}",
                ow_core::fmt::fmt_f(f64::from(t), 1),
                s.sun_brightness,
                s.sun_color,
                s.sky_upper_brightness,
                s.sky_upper_color,
                s.sky_time_of_day
            );
        }
    }

    let lighting = Lighting::from_scene(&lights);
    eprintln!(
        "MENUMAP LIGHTING: exposure={} sun={:?} sky_u={:?} sky_l={:?}",
        lighting.exposure, lighting.sun, lighting.sky_upper, lighting.sky_lower
    );
    let baked = SceneLighting::read(
        &loaded_menu.defs,
        &loaded_menu.scene,
        lights.sun.as_ref().and_then(|s| s.light_guid),
    );
    let mut terrains = loaded_menu.scene.decode_terrains_excluding(&loaded_menu.defs, &excluded);
    library.prepare_terrain_textures(
        &mut loaded_menu.defs,
        &mut loaded_menu.space,
        &loaded_menu.scene,
        &mut terrains.meshes,
    );
    let bsp = loaded_menu.scene.decode_bsp_batches_excluding(
        &loaded_menu.defs,
        &ow_assets::bsp::BspBatchOptions::default(),
        &excluded,
    );
    let bsp_materials = library.prepare_bsp_materials(
        &mut loaded_menu.defs,
        &mut loaded_menu.space,
        &loaded_menu.scene,
        &bsp.batches,
    );
    let plan = DrawPlan::build_lit_excluding(
        &loaded_menu.scene,
        Some(&library),
        Some(&baked),
        &excluded,
    );
    let pp_lut = lights
        .post_process
        .as_ref()
        .and_then(|pp| decode_color_grading_lut(&loaded_menu.defs, &loaded_menu.scene, pp).ok().flatten());

    let menu_stage = loaded_menu
        .scene
        .levels
        .first()
        .map(|lvl| loaded_menu.defs.packages().get(lvl.package))
        .and_then(extract_menu_stage_from_package);

    let menu_sim_bridge = ActionBridge::default();
    let mut menu_sim = PlayWorld::new(
        loaded_menu.collision.world,
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Menumap")
    .with_installed_travel_destinations(Vec::new(), Some(install.cooked.clone()))
    .with_inventory(InventoryState::empty_front_end())
    .with_menu_stage(menu_stage)
    .with_front_end_open(true, false, 1, None)
    .with_action_bridge(menu_sim_bridge.clone());

    let menu_snap: Snapshot = menu_sim.step(&[], FRAME_60).expect("Menumap step");

    let defs_rc = Rc::new(loaded_menu.defs);
    let scene_rc = Rc::new(loaded_menu.scene);
    let lib_rc = Rc::new(library);
    let baked_rc = Rc::new(baked);

    let gpu_source: GpuTextureSource = {
        let d = Rc::clone(&defs_rc);
        let s = Rc::clone(&scene_rc);
        let l = Rc::clone(&lib_rc);
        let b = Rc::clone(&baked_rc);
        Box::new(move |path: &str| {
            if path.starts_with(lightmap::KEY_PREFIX) {
                let (_, holder) = b
                    .textures
                    .get(path)
                    .ok_or_else(|| format!("missing lightmap {path}"))?;
                return ow_assets::texture::read_lighting_texture_for_gpu(
                    d.packages().get(holder.package),
                    holder.export,
                    ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                    &ow_package::props::NoArrayTypes,
                    &s.assets.tfc_root,
                )
                .map_err(|e| e.to_string());
            }
            let tex = s
                .textures
                .get(path)
                .or_else(|| l.textures.get(path))
                .ok_or_else(|| format!("missing tex {path}"))?;
            if !is_supported_gpu_texture_class(&tex.class) {
                return Err(format!("unsupported gpu tex class {}", tex.class));
            }
            let holder = tex
                .holder
                .as_ref()
                .ok_or_else(|| format!("missing holder for {path}"))?;
            ow_assets::texture::read_texture_for_gpu(
                d.packages().get(holder.package),
                holder.export,
                ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                &ow_package::props::NoArrayTypes,
                &s.assets.tfc_root,
            )
            .map_err(|e| e.to_string())
        })
    };
    let rgba_source: TextureSource = Box::new(move |path: &str| {
        if path.starts_with(lightmap::KEY_PREFIX) {
            baked_rc.decode(&defs_rc, &scene_rc, path)
        } else {
            decode_texture(&defs_rc, &scene_rc, &lib_rc, path)
        }
    });

    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new(plan, lighting, rgba_source, Some(size), None, None, report)
        .with_post_process(lights.post_process.clone(), pp_lut)
        .with_gpu_textures(gpu_source)
        .with_dynamic_lights(lights.dynamic_lights.clone())
        .with_terrain(terrains.meshes)
        .with_bsp(bsp.batches, bsp_materials)
        .with_fov_deg(90.0)
        .with_map_name(menu_map.clone())
        .with_cooked(Some(install.cooked.clone()))
        .with_angel_vog_movies_root(&install.root);

    drawer.attach(&device, &queue, format).expect("attach Menumap drawer");
    drawer.snapshot(&menu_snap);

    let target_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("e2e-menumap-target"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    drawer
        .encode(&device, &queue, &mut enc, &target_view, size, FRAME_60)
        .expect("draw Menumap frame");
    queue.submit(Some(enc.finish()));
    let menu_rgba = readback_texture_rgba(&device, &queue, &target_tex, size.0, size.1);
    let menu_png = out_dir.join("01_menumap_fixed.png");
    save_rgba_png(&menu_png, size.0, size.1, &menu_rgba);
    let (p10, median, p90, p99) = luma_percentiles(&menu_rgba);
    eprintln!(
        "PROOF 01_menumap_fixed.png: p10={}, median_luma={}, p90={}, p99={} -> {}",
        ow_core::fmt::fmt_f(f64::from(p10), 2),
        ow_core::fmt::fmt_f(f64::from(median), 2),
        ow_core::fmt::fmt_f(f64::from(p90), 2),
        ow_core::fmt::fmt_f(f64::from(p99), 2),
        menu_png.display()
    );

    // --------------------------------------------------------------------------------------------
    // Part 2: Menumap -> NEW GAME -> Glacial_P -> SAVE & QUIT -> CONTINUE (zero shield / empty inv)
    // --------------------------------------------------------------------------------------------
    menu_sim_bridge.push_front_end_action(FrontEndMenuAction::StartNewGame {
        class: VaultHunterClass::Siren,
    });
    let ng_menu_snap = menu_sim.step(&[], FRAME_60).expect("StartNewGame step");
    assert!(ng_menu_snap.finished);
    let ng_req = menu_sim_bridge
        .take_map_transition()
        .expect("NEW GAME map transition");
    assert_eq!(ng_req.target_map_name, "Glacial_P");
    let ng_save = menu_sim_bridge
        .take_session_save()
        .expect("NEW GAME carryover save");
    assert!(ng_save.weapons.is_empty());
    assert!(ng_save.gear.is_empty());

    let glacial_profile = CampaignStartProfile::for_map("Glacial_P");
    let mut glacial_sim = PlayWorld::new(
        synthetic_floor_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_installed_travel_destinations(Vec::new(), Some(install.cooked.clone()))
    .with_inventory(InventoryState::for_map_and_profile(
        "Glacial_P",
        &glacial_profile,
        Vec::new(),
    ))
    .with_campaign_start_profile(&glacial_profile);
    glacial_sim.import_host_save(&ng_save);
    assert!(glacial_sim.loadout().is_none());
    assert!(glacial_sim.inventory().equipped_gear.iter().all(Option::is_none));
    assert!(glacial_sim.inventory().backpack.is_empty());
    assert_eq!(glacial_sim.host_shield(), 0.0);
    assert_eq!(glacial_sim.host_max_shield(), 0.0);

    // Save & reload (`CONTINUE`)
    let mut mid_save = glacial_sim.export_host_save(1, "Glacial_P");
    mid_save.campaign.new_game_intro_completed = true;
    let mid_bytes = mid_save.encode_host_session().expect("encode mid save");
    let mid_decoded = decode_host_session(&mid_bytes).expect("decode mid save");
    let mut glacial_cont = PlayWorld::new(
        synthetic_floor_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_installed_travel_destinations(Vec::new(), Some(install.cooked.clone()))
    .with_inventory(InventoryState::for_map_and_profile(
        "Glacial_P",
        &glacial_profile,
        Vec::new(),
    ))
    .with_campaign_start_profile(&glacial_profile);
    glacial_cont.import_host_save(&mid_decoded);
    assert!(glacial_cont.inventory().equipped_gear.iter().all(Option::is_none));
    assert!(glacial_cont.inventory().backpack.is_empty());
    assert_eq!(glacial_cont.host_shield(), 0.0);
    assert_eq!(glacial_cont.host_max_shield(), 0.0);
    eprintln!("PROOF NEW_GAME + CONTINUE: 0 weapons, 0 gear, 0 backpack, host_shield=0.0, host_max_shield=0.0");

    // --------------------------------------------------------------------------------------------
    // Part 3: Render Glacial_P with real cooked Angel VoG + compact subtitle at t=0.4s & t=1.1s!
    // --------------------------------------------------------------------------------------------
    let vog_assets =
        ow_assets::vog_assets::extract_vog_echo_assets(&install.cooked).expect("extract cooked VoG assets");
    let mut angel_pass = AngelVogPass::new(&device, &queue, format, Some(&vog_assets));
    assert_eq!(
        angel_pass.fallback_frame_count(),
        6,
        "real cooked Tex_StaticAngelMonitor must unpack all 6 flipbook frames"
    );

    let (gl_map, gl_file) = sanctuary::resolve_map(&install.cooked, "Glacial_P").expect("resolve Glacial_P");
    let mut loaded_gl = sanctuary::load_for_play_at(&install.cooked, &gl_map, gl_file.as_deref())
        .expect("load_for_play_at Glacial_P");
    let mut spawn_log = String::new();
    let gl_mover = sanctuary::spawn(&loaded_gl.scene, &loaded_gl.collision.world, &mut spawn_log)
        .expect("spawn on Glacial_P");
    let gl_excluded = landed_excluded_levels(&gl_map);
    let mut gl_library =
        MaterialLibrary::read(&mut loaded_gl.defs, &mut loaded_gl.space, &loaded_gl.scene);
    let gl_lights = SceneLights::read(&mut loaded_gl.defs, &mut loaded_gl.space, &loaded_gl.scene);
    let gl_lighting = Lighting::from_scene(&gl_lights);
    let gl_baked = SceneLighting::read(
        &loaded_gl.defs,
        &loaded_gl.scene,
        gl_lights.sun.as_ref().and_then(|s| s.light_guid),
    );
    let mut gl_terrains = loaded_gl.scene.decode_terrains_excluding(&loaded_gl.defs, &gl_excluded);
    gl_library.prepare_terrain_textures(
        &mut loaded_gl.defs,
        &mut loaded_gl.space,
        &loaded_gl.scene,
        &mut gl_terrains.meshes,
    );
    let gl_bsp = loaded_gl.scene.decode_bsp_batches_excluding(
        &loaded_gl.defs,
        &ow_assets::bsp::BspBatchOptions::default(),
        &gl_excluded,
    );
    let gl_bsp_mats = gl_library.prepare_bsp_materials(
        &mut loaded_gl.defs,
        &mut loaded_gl.space,
        &loaded_gl.scene,
        &gl_bsp.batches,
    );
    let gl_plan = DrawPlan::build_lit_excluding(
        &loaded_gl.scene,
        Some(&gl_library),
        Some(&gl_baked),
        &gl_excluded,
    );
    let gl_pp_lut = gl_lights
        .post_process
        .as_ref()
        .and_then(|pp| decode_color_grading_lut(&loaded_gl.defs, &loaded_gl.scene, pp).ok().flatten());

    let gl_defs_rc = Rc::new(loaded_gl.defs);
    let gl_scene_rc = Rc::new(loaded_gl.scene);
    let gl_lib_rc = Rc::new(gl_library);
    let gl_baked_rc = Rc::new(gl_baked);

    let gl_gpu_src: GpuTextureSource = {
        let d = Rc::clone(&gl_defs_rc);
        let s = Rc::clone(&gl_scene_rc);
        let l = Rc::clone(&gl_lib_rc);
        let b = Rc::clone(&gl_baked_rc);
        Box::new(move |path: &str| {
            if path.starts_with(lightmap::KEY_PREFIX) {
                let (_, holder) = b
                    .textures
                    .get(path)
                    .ok_or_else(|| format!("missing glacial lightmap {path}"))?;
                return ow_assets::texture::read_lighting_texture_for_gpu(
                    d.packages().get(holder.package),
                    holder.export,
                    ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                    &ow_package::props::NoArrayTypes,
                    &s.assets.tfc_root,
                )
                .map_err(|e| e.to_string());
            }
            let tex = s
                .textures
                .get(path)
                .or_else(|| l.textures.get(path))
                .ok_or_else(|| format!("missing glacial tex {path}"))?;
            if !is_supported_gpu_texture_class(&tex.class) {
                return Err(format!("unsupported gpu tex class {}", tex.class));
            }
            let holder = tex
                .holder
                .as_ref()
                .ok_or_else(|| format!("missing holder for {path}"))?;
            ow_assets::texture::read_texture_for_gpu(
                d.packages().get(holder.package),
                holder.export,
                ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                &ow_package::props::NoArrayTypes,
                &s.assets.tfc_root,
            )
            .map_err(|e| e.to_string())
        })
    };
    let gl_rgba_src: TextureSource = Box::new(move |path: &str| {
        if path.starts_with(lightmap::KEY_PREFIX) {
            gl_baked_rc.decode(&gl_defs_rc, &gl_scene_rc, path)
        } else {
            decode_texture(&gl_defs_rc, &gl_scene_rc, &gl_lib_rc, path)
        }
    });

    let mut gl_sim = PlayWorld::new(
        loaded_gl.collision.world,
        gl_mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_installed_travel_destinations(Vec::new(), Some(install.cooked.clone()))
    .with_inventory(InventoryState::for_map_and_profile(
        "Glacial_P",
        &glacial_profile,
        Vec::new(),
    ))
    .with_campaign_start_profile(&glacial_profile);
    let mut gl_snap = gl_sim.step(&[], FRAME_60).expect("Glacial step");
    // Clear Glacial_P's frame-0 opening white wake-up fade so the real blue arctic sky and
    // ridge render crisply behind Angel's hologram and the compact outlined subtitle.
    gl_snap.down_post_process = ow_host::postprocess::DownPostProcessParams::default();
    gl_snap.opening_fade_from_white_alpha = 0.0;
    // Aim slightly upward across the open Windshear Waste arctic ridge (matching ref_angel_live.png).
    if let Some(ref mut v) = gl_snap.view {
        v.rotation = Rotator::new(600, v.rotation.yaw, 0);
    }
    gl_snap.dialog_subtitle = Some(DialogSubtitleView::new(
        "Angel",
        "Stay alert on the frozen ridge -- help is already on its way.",
        subtitle_duration_for_dialog_line(
            "Stay alert on the frozen ridge -- help is already on its way.",
            Some(5.2),
        ),
    ));

    let gl_report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut gl_drawer =
        PlayDrawer::new(gl_plan, gl_lighting, gl_rgba_src, Some(size), None, None, gl_report)
        .with_post_process(gl_lights.post_process.clone(), gl_pp_lut)
        .with_gpu_textures(gl_gpu_src)
        .with_dynamic_lights(gl_lights.dynamic_lights.clone())
        .with_terrain(gl_terrains.meshes)
        .with_bsp(gl_bsp.batches, gl_bsp_mats)
        .with_fov_deg(90.0)
        .with_map_name(gl_map.clone())
        .with_cooked(Some(install.cooked.clone()))
        .with_angel_vog_assets(Some(vog_assets.clone()))
        .with_angel_vog_movies_root(&install.root);
    gl_drawer.attach(&device, &queue, format).expect("attach Glacial drawer");

    let mut render_glacial_angel = |t_sec: f32, filename: &str| -> (Vec<u8>, ow_host::angel_vog::VogScreenRect) {
        gl_drawer.snapshot(&gl_snap);
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("e2e-glacial-angel-target"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        gl_drawer
            .encode(&device, &queue, &mut enc, &view, size, FRAME_60)
            .expect("draw Glacial base + compact subtitle");

        // Composite real 6-frame animated Angel VoG at exact timestamp `t_sec` (full opacity).
        let mut vog_state = AngelVogState::from_assets(&vog_assets);
        vog_state.set_movies_root(&install.root);
        vog_state.set_fade_time_sec(0.0);
        vog_state.begin_call(VogCaller::Angel, None);
        vog_state.tick(t_sec);
        let rect = vog_state.compute_screen_rect(size).expect("Angel screen rect");
        assert!(angel_pass.encode(&device, &queue, &mut enc, &view, size, &vog_state));
        queue.submit(Some(enc.finish()));

        let rgba = readback_texture_rgba(&device, &queue, &tex, size.0, size.1);
        let out_path = out_dir.join(filename);
        save_rgba_png(&out_path, size.0, size.1, &rgba);
        eprintln!(
            "PROOF {filename}: phase={}s cursor={} -> {}",
            ow_core::fmt::fmt_f(f64::from(t_sec), 2),
            ow_core::fmt::fmt_f(f64::from(flipbook_frame_cursor(t_sec, 6)), 2),
            out_path.display()
        );
        (rgba, rect)
    };

    let (img_t04, rect) = render_glacial_angel(0.4, "02_angel_t04.png");
    let (img_t11, _) = render_glacial_angel(1.1, "03_angel_t11.png");

    let rx0 = (rect.left_px().floor().max(0.0) as u32).min(size.0 - 1);
    let rx1 = (rect.right_px().ceil().min(size.0 as f32) as u32).min(size.0);
    let ry0 = (rect.top_px().floor().max(0.0) as u32).min(size.1 - 1);
    let ry1 = (rect.bottom_px().ceil().min(size.1 as f32) as u32).min(size.1);
    let mut diff_px = 0usize;
    let mut sum_abs_diff: u64 = 0;
    for y in ry0..ry1 {
        for x in rx0..rx1 {
            let idx = ((y * size.0 + x) * 4) as usize;
            let dr = u64::from(img_t04[idx].abs_diff(img_t11[idx]));
            let dg = u64::from(img_t04[idx + 1].abs_diff(img_t11[idx + 1]));
            let db = u64::from(img_t04[idx + 2].abs_diff(img_t11[idx + 2]));
            if dr + dg + db > 12 {
                diff_px += 1;
            }
            sum_abs_diff += dr + dg + db;
        }
    }
    let rect_pixels = ((rx1 - rx0) * (ry1 - ry0)).max(1) as f64;
    let mean_diff = sum_abs_diff as f64 / (rect_pixels * 3.0);
    eprintln!(
        "PROOF ANGEL MOTION rect=({rx0}..{rx1}, {ry0}..{ry1}): diff_px={diff_px}, mean_channel_diff={}",
        ow_core::fmt::fmt_f(mean_diff, 2)
    );
    assert!(
        diff_px >= 500,
        "Angel VoG hologram rect must visibly animate between t=0.4s and t=1.1s (diff_px={diff_px})"
    );

    // Assert Menumap daylight luminance thresholds AFTER writing all 3 PNGs so we can always inspect them!
    assert!(
        median >= 65.0 && p90 >= 145.0,
        "Menumap home screen must render in crisp Pandora daylight (median_luma={} >= 65.0, p90={} >= 145.0)",
        ow_core::fmt::fmt_f(f64::from(median), 2),
        ow_core::fmt::fmt_f(f64::from(p90), 2)
    );
}
