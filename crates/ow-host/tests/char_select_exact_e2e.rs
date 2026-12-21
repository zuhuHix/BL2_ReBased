//! Owner: lane CHARSELECT-EXACT-1 (`lane/charselect-exact-1-redux-and-load-character-swf`).
//! Synthetic unit/integration tests + real-install 3-PNG GPU proof for:
//! - Authentic `UI_CharacterSelectRedux.CharacterSelectRedux` SWF (`Glacial_P.upk`) + foreground 3D
//!   Vault Hunter (`PlayerStandIn_0` framed by `CharacterSelectCameraActor_0`) + `FadeToWhite`
//! - Authentic `UI_Lobby_LoadCharacter.LoadCharacter` SWF (`Startup.upk`) save list + `"Create New <Class>"`
//! - `--skip-intro` / `-nostartupmovies` / scripted / headless bypass
//! - Surgical tag-37 SWF string-alias patching bounds safety & worker cancel+join on `Drop`
//! - `--mod-dir` CLI flag discovery & base-install enforcement (`AGENTS.md` Rule 11)
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ow_host::char_select_movie::{
    CharacterSelectStage, CharacterSelectState,
    CharacterSelectUiState, CustomizationSlot, CustomizeMenuEntry, MAX_CHARACTER_NAME_CHARS,
    patch_swf_string_aliases, prepare_char_select_swf_bundle,
    prepare_char_select_swf_bundle_cancellable, prepare_standin_mesh_cancellable,
    should_run_char_select_stage,
};
use ow_host::executor::block_on;
use ow_host::load_character_movie::{
    LoadCharacterEntry, LoadCharacterMovieStage, LoadCharacterOutcome, LoadCharacterState,
    LoadCharacterStrings, discover_load_character_entries, prepare_load_character_swf_bundle,
    prepare_load_character_swf_bundle_cancellable,
};
use ow_host::pause_movie::VaultHunterClass;
use ow_save::model::{PlayerSaveGame, write_host_session_file};

fn request_test_gpu() -> Option<(wgpu::Instance, wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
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
    })?;
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("char_select_exact_e2e"),
        required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .ok()?;
    Some((instance, adapter, device, queue))
}

fn render_and_readback_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    target_tex: &wgpu::Texture,
    w: u32,
    h: u32,
    encoder: wgpu::CommandEncoder,
) -> Vec<u8> {
    let bytes_per_row = w * 4;
    let padded_bytes_per_row = bytes_per_row.div_ceil(256) * 256;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("char select proof readback"),
        size: u64::from(padded_bytes_per_row * h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = encoder;
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: target_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_bytes_per_row),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(std::iter::once(enc.finish()));
    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().unwrap().unwrap();
    let mapped = slice.get_mapped_range().expect("mapped readback");
    let mut out = vec![0u8; (bytes_per_row * h) as usize];
    for row in 0..h as usize {
        let src_off = row * padded_bytes_per_row as usize;
        let dst_off = row * bytes_per_row as usize;
        out[dst_off..dst_off + bytes_per_row as usize]
            .copy_from_slice(&mapped[src_off..src_off + bytes_per_row as usize]);
    }
    drop(mapped);
    readback.unmap();
    out
}

#[test]
fn char_select_redux_state_machine_e2e_choose_customize_name_cap_confirm_fade_to_white() {
    let mut st = CharacterSelectState::synthetic_default();
    assert_eq!(st.ui_state, CharacterSelectUiState::ChooseCharacter);
    assert_eq!(st.selected_class(), VaultHunterClass::Siren);

    // Move across character grid and pick Assassin, then back to Siren.
    assert!(st.move_grid(2));
    assert_eq!(st.selected_class(), VaultHunterClass::Assassin);
    assert!(st.select_class_index(1));
    assert_eq!(st.selected_class(), VaultHunterClass::Siren);

    // Accept enters CustomizeCharacter with Confirm focused by default (entry 3).
    assert!(st.accept());
    assert_eq!(st.ui_state, CharacterSelectUiState::CustomizeCharacter);
    assert_eq!(st.customize_focus, CustomizeMenuEntry::Confirm);

    // Navigate up to Name, edit past 15 chars -> clamped cleanly at 15.
    assert!(st.move_customize_focus(-1));
    assert_eq!(st.customize_focus, CustomizeMenuEntry::Name);
    st.set_player_name("VaultHunterLongNameExceeding15");
    assert_eq!(st.player_name.chars().count(), MAX_CHARACTER_NAME_CHARS);
    assert_eq!(st.player_name, "VaultHunterLong");
    assert!(!st.push_name_char('X'));
    assert!(st.backspace_name());
    assert!(st.push_name_char('7'));
    assert_eq!(st.player_name, "VaultHunterLon7");

    // Navigate up to Skin & Head, cycle both, and verify live indices.
    assert!(st.move_customize_focus(-1));
    assert_eq!(st.customize_focus, CustomizeMenuEntry::Skin);
    assert!(st.cycle_skin(1));
    assert_eq!(st.skin_index, 1);

    assert!(st.move_customize_focus(-1));
    assert_eq!(st.customize_focus, CustomizeMenuEntry::Head);
    assert!(st.accept(), "Enter on Head opens scrolling picker");
    assert_eq!(
        st.ui_state,
        CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Head)
    );
    assert!(st.cycle_head(2));
    assert!(st.accept(), "Enter commits head selection");
    assert_eq!(st.ui_state, CharacterSelectUiState::CustomizeCharacter);
    assert_eq!(st.head_index, 2);

    // Turntable rotation wraps cleanly and ignores non-finite values.
    st.rotate_turntable_deg(45.0);
    st.rotate_turntable_deg(f32::NAN);
    assert!((st.turntable_yaw_offset_deg - 45.0).abs() < 1e-4);

    // Focus Confirm (index 3) and confirm -> FadeToWhite ramps 0 -> 1 -> complete!
    st.customize_focus = CustomizeMenuEntry::Confirm;
    assert!(st.accept());
    assert_eq!(st.ui_state, CharacterSelectUiState::Confirmed);
    assert!(!st.is_complete());
    let _ = st.advance_fade_to_white(0.125);
    let _ = st.advance_fade_to_white(0.125);
    let mid = st.advance_fade_to_white(0.125);
    assert!(mid > 0.35 && mid < 0.65, "expected mid fade ~0.5, got {mid}");
    let mut end = 0.0;
    for _ in 0..4 {
        end = st.advance_fade_to_white(0.125);
    }
    assert_eq!(end, 1.0);
    assert!(st.is_complete());

    let sel = st.confirmed_selection().expect("confirmed");
    assert_eq!(sel.class, VaultHunterClass::Siren);
    assert_eq!(sel.head_index, 2);
    assert_eq!(sel.skin_index, 1);
    assert_eq!(sel.player_name, "VaultHunterLon7");
}

#[test]
fn load_character_stage_save_list_and_create_new_navigation_and_selection() {
    let dir = std::env::temp_dir().join(format!(
        "ow_charselect_e2e_saves_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let mut save1 = PlayerSaveGame::new(1);
    save1.character.character_class = "GD_Siren.Character.CharClass_Siren".to_string();
    save1.character.character_name = "SynthSirenA".to_string();
    save1.character.level = 19;
    save1.campaign.current_map = "Sanctuary_P".to_string();
    write_host_session_file(&dir.join("slot_1.owsv"), &save1).unwrap();

    let mut save2 = PlayerSaveGame::new(2);
    save2.character.character_class = "GD_Soldier.Character.CharClass_Soldier".to_string();
    save2.character.character_name = "SynthAxtonB".to_string();
    save2.character.level = 5;
    save2.campaign.current_map = "SouthernShelf_P".to_string();
    write_host_session_file(&dir.join("slot_2.owsv"), &save2).unwrap();

    let strings = LoadCharacterStrings::default();
    let entries = discover_load_character_entries(
        Some(&dir),
        Some(&dir),
        &[
            VaultHunterClass::Commando,
            VaultHunterClass::Siren,
            VaultHunterClass::Gunzerker,
            VaultHunterClass::Assassin,
        ],
        &strings,
    );
    assert_eq!(entries.len(), 6);

    let mut state = LoadCharacterState::new(entries, strings, 4);
    assert_eq!(state.selected_entry().unwrap().character_name, "SynthSirenA");
    assert_eq!(state.selected_entry().unwrap().level, 19);

    // Move down to Create New Siren (index 3) and select it.
    assert!(state.move_selection(3));
    assert!(state.selected_entry().unwrap().is_create_new());
    assert_eq!(state.selected_entry().unwrap().class, VaultHunterClass::Siren);

    let outcome = state.accept().expect("must emit Selected");
    match outcome {
        LoadCharacterOutcome::Selected(entry) => {
            assert!(entry.is_create_new());
            assert_eq!(entry.class, VaultHunterClass::Siren);
        }
        LoadCharacterOutcome::Cancelled => panic!("expected Selected"),
    }
    assert!(!state.is_active());

    // Verify Escape / cancel path cleanly returns Cancelled.
    let mut state2 = LoadCharacterState::new(
        vec![LoadCharacterEntry::create_new(
            VaultHunterClass::Assassin,
            &LoadCharacterStrings::default(),
        )],
        LoadCharacterStrings::default(),
        4,
    );
    assert!(matches!(state2.cancel(), LoadCharacterOutcome::Cancelled));
    assert!(!state2.is_active());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn skip_intro_scripted_and_headless_bypass_character_select_stage() {
    // Authentic interactive New Game on Glacial_P with intros enabled -> runs CharacterSelectStage!
    assert!(should_run_char_select_stage(true, false, false, false));

    // Any bypass flag (--skip-intro / -nostartupmovies, --play-script, headless, or non-New-Game)
    // MUST bypass cleanly so automated runs never stall.
    assert!(!should_run_char_select_stage(true, true, false, false));
    assert!(!should_run_char_select_stage(true, false, true, false));
    assert!(!should_run_char_select_stage(true, false, false, true));
    assert!(!should_run_char_select_stage(false, false, false, false));
}

#[test]
fn swf_alias_patching_bounds_and_cancellable_workers_stop_cleanly() {
    let mut aliases = BTreeMap::new();
    aliases.insert("GFx_Accept".to_string(), "[Enter]".to_string());

    // Bounds safety: empty, truncated, oversized tag length, non-FWS rejected cleanly.
    assert!(patch_swf_string_aliases(&[], &aliases).is_none());
    assert!(patch_swf_string_aliases(b"FWS\x08\x00\x00\x00\x00", &aliases).is_none());
    assert!(patch_swf_string_aliases(b"CWS\x08\x10\x00\x00\x00\x00\x00\x18\x01\x00\x00\x00\x00", &aliases).is_none());
    let mut bad_tag = vec![b'F', b'W', b'S', 8, 20, 0, 0, 0, 0x00, 0, 24, 1, 0];
    // Tag 37 declaring long length 999999 exceeding slice length.
    bad_tag.extend_from_slice(&((37u16 << 6) | 0x3F).to_le_bytes());
    bad_tag.extend_from_slice(&999_999u32.to_le_bytes());
    assert!(patch_swf_string_aliases(&bad_tag, &aliases).is_none());

    // Pre-cancelled workers abort immediately without touching disk or lingering.
    let cancel = Arc::new(AtomicBool::new(true));
    let tmp = std::env::temp_dir();
    assert!(prepare_char_select_swf_bundle_cancellable(&tmp, &cancel).is_err());
    assert!(prepare_load_character_swf_bundle_cancellable(&tmp, &cancel).is_err());
    assert!(
        prepare_standin_mesh_cancellable(&tmp, VaultHunterClass::Siren, None, None, &cancel)
            .is_err()
    );

    // Spawned worker thread observing cancel flag joins cleanly on teardown.
    let worker_cancel = Arc::new(AtomicBool::new(false));
    let observed = Arc::new(AtomicBool::new(false));
    let wc = Arc::clone(&worker_cancel);
    let obs = Arc::clone(&observed);
    let handle = std::thread::spawn(move || {
        while !wc.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = prepare_char_select_swf_bundle_cancellable(&tmp, &wc);
        obs.store(true, Ordering::Release);
    });
    worker_cancel.store(true, Ordering::Release);
    handle.join().expect("worker thread must join cleanly");
    assert!(observed.load(Ordering::Acquire));
}

#[test]
fn mod_dir_cli_flag_discovers_valid_mod_and_refuses_missing_base_install() {
    let bin = env!("CARGO_BIN_EXE_ow-host");
    let root = std::env::temp_dir().join(format!(
        "ow_charselect_moddir_cli_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);

    let fake_game = root.join("game");
    let cooked = fake_game.join("WillowGame").join("CookedPCConsole");
    fs::create_dir_all(&cooked).unwrap();
    for pkg in ["Core.upk", "Engine.upk", "WillowGame.upk"] {
        fs::write(cooked.join(pkg), b"stub").unwrap();
    }

    let mods_root = root.join("mods");
    let sample_mod = mods_root.join("sample_mod");
    fs::create_dir_all(&sample_mod).unwrap();
    fs::write(
        sample_mod.join("mod.json"),
        r#"{
            "schema_version": 1,
            "id": "synth.sample_mod",
            "name": "Synthetic Sample Mod",
            "version": "1.0.0",
            "load_order": 10
        }"#,
    )
    .unwrap();

    // 1. Valid base install + valid `--mod-dir` succeeds and logs discovered mod id.
    let ok_out = std::process::Command::new(bin)
        .arg("--game")
        .arg(&fake_game)
        .arg("--mod-dir")
        .arg(&mods_root)
        .output()
        .expect("run ow-host --game --mod-dir");
    assert!(
        ok_out.status.success(),
        "expected success, stderr: {}",
        String::from_utf8_lossy(&ok_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&ok_out.stdout);
    assert!(
        stdout.contains("synth.sample_mod"),
        "expected discovered mod id in stdout, got:\n{stdout}"
    );

    // 2. Missing base game install with `--mod-dir` MUST refuse cleanly (AGENTS.md Rule 11).
    let bad_out = std::process::Command::new(bin)
        .arg("--game")
        .arg(root.join("missing_game"))
        .arg("--mod-dir")
        .arg(&mods_root)
        .output()
        .expect("run ow-host missing game --mod-dir");
    assert!(!bad_out.status.success(), "missing base game must refuse");

    // 3. Invalid/missing `--mod-dir` folder refuses cleanly.
    let bad_mod = std::process::Command::new(bin)
        .arg("--game")
        .arg(&fake_game)
        .arg("--mod-dir")
        .arg(root.join("nonexistent_mods"))
        .output()
        .expect("run ow-host bad --mod-dir");
    assert!(!bad_mod.status.success(), "missing --mod-dir must refuse");

    let _ = fs::remove_dir_all(&root);
}

#[test]
#[ignore = "requires local BL2 install"]
fn char_select_exact_1_capture_three_real_install_proof_pngs() {
    use ow_assets::png;

    let root = std::env::var_os("OW_BL2_ROOT")
        .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
        });
    assert!(root.is_dir(), "BL2 install folder not found at {:?}", root);

    let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("local")
        .join("scratch")
        .join("char_select_exact_proof");
    fs::create_dir_all(&out_dir).expect("create local/scratch/char_select_exact_proof");

    let (instance, adapter, device, queue) =
        request_test_gpu().expect("GPU adapter required for proof capture");
    let errors = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));

    let (w, h) = (1280u32, 720u32);
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let target_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("char select exact proof target"),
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
    let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor::default());

    // --------------------------------------------------------------------------------------------
    // 1. & 2. Real `UI_CharacterSelectRedux.CharacterSelectRedux` SWF (`Glacial_P.upk`) + 3D Maya
    // --------------------------------------------------------------------------------------------
    let cs_bundle = prepare_char_select_swf_bundle(&root)
        .expect("prepare UI_CharacterSelectRedux.CharacterSelectRedux bundle");
    eprintln!(
        "[char_select_exact_proof] CharacterSelectRedux: {} classes, {} external images, {} fonts inlined",
        cs_bundle.characters.len(),
        cs_bundle.external_images_found,
        cs_bundle.fonts_inlined,
    );
    assert!(cs_bundle.characters.len() >= 4, "expected at least 4 base Vault Hunters");

    let mut cs_stage = CharacterSelectStage::from_bundle_with_wgpu(
        instance.clone(),
        adapter.clone(),
        &device,
        &queue,
        format,
        root.clone(),
        &cs_bundle,
        (w, h),
    )
    .expect("create CharacterSelectStage");

    // Synchronously load 3D Maya (`PlayerStandIn_0`) so the proof PNG is deterministic.
    cs_stage
        .load_current_standin_sync(&device, &queue)
        .expect("load 3D Maya stand-in mesh");
    assert!(cs_stage.has_uploaded_standin());

    // Advance timeline so fade-in and portraits settle completely.
    cs_stage.advance_timeline(1.0);

    // Capture PNG 1: `01_char_select_redux_choose.png` (`STATE_CHOOSE_CHARACTER`).
    let mut enc1 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    cs_stage
        .encode(&device, &queue, &mut enc1, &target_view, (w, h), Duration::from_millis(16))
        .expect("encode 01_char_select_redux_choose");
    let rgba1 = render_and_readback_rgba(&device, &queue, &target_tex, w, h, enc1);
    let p1 = out_dir.join("01_char_select_redux_choose.png");
    fs::write(&p1, png::encode(w, h, &rgba1).expect("encode 01")).expect("write 01_char_select_redux_choose.png");
    let non_black_1 = rgba1
        .chunks_exact(4)
        .filter(|px| px[0] > 18 || px[1] > 18 || px[2] > 18)
        .count();
    eprintln!(
        "[char_select_exact_proof] wrote {} ({non_black_1} non-black px)",
        p1.display()
    );
    assert!(non_black_1 > 50_000, "01_char_select_redux_choose must not be blank");

    // Transition to `STATE_CUSTOMIZE_CHARACTER` (Head / Skin / Name / Confirm).
    assert!(cs_stage.state_mut().enter_customize());
    cs_stage.sync_swf_from_state();
    cs_stage.advance_timeline(0.6);

    // Capture PNG 2: `02_char_select_redux_customize.png` (`STATE_CUSTOMIZE_CHARACTER`).
    let mut enc2 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    cs_stage
        .encode(&device, &queue, &mut enc2, &target_view, (w, h), Duration::from_millis(16))
        .expect("encode 02_char_select_redux_customize");
    let rgba2 = render_and_readback_rgba(&device, &queue, &target_tex, w, h, enc2);
    let p2 = out_dir.join("02_char_select_redux_customize.png");
    fs::write(&p2, png::encode(w, h, &rgba2).expect("encode 02"))
        .expect("write 02_char_select_redux_customize.png");
    let non_black_2 = rgba2
        .chunks_exact(4)
        .filter(|px| px[0] > 18 || px[1] > 18 || px[2] > 18)
        .count();
    eprintln!(
        "[char_select_exact_proof] wrote {} ({non_black_2} non-black px)",
        p2.display()
    );
    assert!(non_black_2 > 50_000, "02_char_select_redux_customize must not be blank");

    drop(cs_stage);

    // --------------------------------------------------------------------------------------------
    // 3. Real `UI_Lobby_LoadCharacter.LoadCharacter` SWF (`Startup.upk`)
    // --------------------------------------------------------------------------------------------
    let lc_bundle = prepare_load_character_swf_bundle(&root)
        .expect("prepare UI_Lobby_LoadCharacter.LoadCharacter bundle");
    eprintln!(
        "[char_select_exact_proof] LoadCharacter: {} classes, {} external images, {} fonts inlined",
        lc_bundle.available_classes.len(),
        lc_bundle.external_images_found,
        lc_bundle.fonts_inlined,
    );

    // Populate with synthetic saved characters + `"Create New <Class>"` entries so both the
    // character list and detail panel render cleanly without exposing any real player save data.
    let mut synth_save_1 = PlayerSaveGame::new(1);
    synth_save_1.character.character_class = "GD_Siren.Character.CharClass_Siren".to_string();
    synth_save_1.character.character_name = "Maya".to_string();
    synth_save_1.character.level = 16;
    synth_save_1.campaign.current_map = "Sanctuary_P".to_string();
    synth_save_1.world.play_time_seconds = 12_840.0;

    let mut synth_save_2 = PlayerSaveGame::new(2);
    synth_save_2.character.character_class = "GD_Soldier.Character.CharClass_Soldier".to_string();
    synth_save_2.character.character_name = "Axton".to_string();
    synth_save_2.character.level = 8;
    synth_save_2.campaign.current_map = "SouthernShelf_P".to_string();
    synth_save_2.world.play_time_seconds = 4_320.0;

    let mut entries = vec![
        LoadCharacterEntry::from_owsv(PathBuf::from("slot_1.owsv"), Some(1), synth_save_1, true),
        LoadCharacterEntry::from_owsv(PathBuf::from("slot_2.owsv"), Some(2), synth_save_2, false),
    ];
    for &cls in &lc_bundle.available_classes {
        entries.push(LoadCharacterEntry::create_new(cls, &lc_bundle.strings));
    }

    let mut lc_stage = LoadCharacterMovieStage::from_bundle_with_wgpu(
        instance,
        adapter,
        &device,
        &queue,
        format,
        &lc_bundle,
        entries,
        (w, h),
    )
    .expect("create LoadCharacterMovieStage");
    lc_stage.advance_timeline(0.6);
    eprintln!("[char_select_exact_proof] LoadCharacter metrics: {}", lc_stage.debug_metrics());

    let mut enc3 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    lc_stage
        .encode(
            &device,
            &mut enc3,
            &target_view,
            (w, h),
            Duration::from_millis(16),
            true,
        )
        .expect("encode 03_lobby_load_character");
    let rgba3 = render_and_readback_rgba(&device, &queue, &target_tex, w, h, enc3);
    let p3 = out_dir.join("03_lobby_load_character.png");
    fs::write(&p3, png::encode(w, h, &rgba3).expect("encode 03")).expect("write 03_lobby_load_character.png");
    let non_black_3 = rgba3
        .chunks_exact(4)
        .filter(|px| px[0] > 18 || px[1] > 18 || px[2] > 18)
        .count();
    eprintln!(
        "[char_select_exact_proof] wrote {} ({non_black_3} non-black px)",
        p3.display()
    );
    assert!(non_black_3 > 25_000, "03_lobby_load_character must not be blank");

    let captured = errors.lock().unwrap();
    assert!(
        captured.is_empty(),
        "expected 0 wgpu validation errors, got: {:?}",
        *captured
    );
}
