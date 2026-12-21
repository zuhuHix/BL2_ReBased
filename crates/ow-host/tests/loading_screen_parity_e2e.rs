//! Owner: lane LOADING-EXACT-1 (`lane/loading-exact-1-authentic-bl2-loading-screens`).
//! Synthetic parity tests + real-install 5-PNG GPU proof for authentic Borderlands 2 loading
//! screens, 3D rotating weapon showcase, `[FullScreenMovie]` boot sequence, skip prompts, timed
//! movie subtitles, and real cooked `UI_Frontend_Legal.FrontEnd_Legal` SWF (`Menumap.upk`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ow_assets::localization::IntFile;
use ow_host::bink_video::{BinkSkipLocalizedText, TimedMovieSubtitles};
use ow_host::executor::block_on;
use ow_host::loading_screen::{
    LOADING_ART_ASPECT_16_9, LoadingFadeState, LoadingProgress, LoadingScreenRenderer,
    LoadingTipCarousel, MapLoadingCard, OVERLAY_CANVAS_H, OVERLAY_CANVAS_W, TIP_SAFE_BOX_720P,
    candidate_loading_backdrop_packages, compute_backdrop_uv_rect, discover_all_lt_packages,
    find_map_loading_txt, load_bl2_loading_metadata,
};
use ow_host::startup_intro::{
    BinkSkipPromptState, DiscoveredStartupMovies, FullScreenMovieConfig, IntroStage,
    SkipInputKind, SkipInputOutcome, StartupIntroConfig, StartupIntroState,
};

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
        label: Some("loading_screen_parity_e2e"),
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
        label: Some("loading parity readback"),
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
fn full_screen_movie_ini_parser_matches_bl2_boot_sequence_without_nvidia() {
    let synthetic_default_ini = r#"
[OtherSection]
+StartupMovies=IgnoredMovie

[FullScreenMovie]
+StartupMovies=2K_logo
+StartupMovies=Gearbox_logo
; last entry is looping loading movie
+StartupMovies=Loading

+SkippableMovies=2K_logo
+SkippableMovies=Gearbox_logo
+SkippableMovies=NVidia
+SkippableMovies=Attract
+SkippableMovies=MegaIntro

+ConfirmSkipMovies=MegaIntro

BinkSkipTimeout=5.0
BinkSkipDelay=0.5
BinkSkipTextX=0.6
BinkSkipTextY=0.8
"#;

    let cfg = FullScreenMovieConfig::parse_ini(synthetic_default_ini, None);
    assert_eq!(
        cfg.startup_movies,
        vec!["2K_logo", "Gearbox_logo", "Loading"]
    );
    assert!(
        !cfg.startup_movies
            .iter()
            .any(|s| s.eq_ignore_ascii_case("NVidia")),
        "default [FullScreenMovie] startup sequence must NOT include NVidia"
    );
    assert_eq!(cfg.startup_intro_stems(), &["2K_logo", "Gearbox_logo"]);
    assert_eq!(cfg.loading_movie_stem(), Some("Loading"));
    assert!(cfg.is_skippable("2K_logo"));
    assert!(cfg.is_skippable("Gearbox_logo"));
    assert!(cfg.is_skippable("MegaIntro"));
    assert!(!cfg.is_skippable("Loading"));
    assert!(cfg.requires_confirm_skip("MegaIntro"));
    assert!(!cfg.requires_confirm_skip("2K_logo"));
    assert!((cfg.bink_skip_delay - 0.5).abs() < 1e-5);
    assert!((cfg.bink_skip_timeout - 5.0).abs() < 1e-5);
    assert!((cfg.bink_skip_text_x - 0.6).abs() < 1e-5);
    assert!((cfg.bink_skip_text_y - 0.8).abs() < 1e-5);

    // User WillowEngine.ini override removes Gearbox_logo and adjusts BinkSkipDelay.
    let user_override = r#"
[FullScreenMovie]
-StartupMovies=Gearbox_logo
BinkSkipDelay=0.75
"#;
    let overridden = FullScreenMovieConfig::parse_ini(synthetic_default_ini, Some(user_override));
    assert_eq!(overridden.startup_movies, vec!["2K_logo", "Loading"]);
    assert_eq!(overridden.startup_intro_stems(), &["2K_logo"]);
    assert!((overridden.bink_skip_delay - 0.75).abs() < 1e-5);

    // State machine stage queue built from default config has exact order: 2K -> Gearbox -> Complete.
    let mut discovered = DiscoveredStartupMovies::default();
    discovered.full_screen_movie_config = cfg;
    let state = StartupIntroState::new(StartupIntroConfig::standard(), discovered.clone());
    assert_eq!(
        state.planned_stages(),
        &[IntroStage::PublisherLogo, IntroStage::DeveloperLogo]
    );

    // MegaIntro config queues ONLY MegaIntro.
    let mega = StartupIntroState::new(StartupIntroConfig::mega_intro(), discovered);
    assert_eq!(mega.planned_stages(), &[IntroStage::MegaIntro]);
}

#[test]
fn bink_skip_delay_timeout_confirm_and_timed_subtitles_behave_authentically() {
    let cfg = FullScreenMovieConfig::default();
    let loc = BinkSkipLocalizedText {
        skip_movie: "Press Escape to skip (synthetic)".to_string(),
        skip_disabled_loading: "Loading... (synthetic)".to_string(),
    };
    let mut prompt = BinkSkipPromptState::new();

    // 1. Input during first BinkSkipDelay (0.5 s) is ignored completely.
    prompt.tick(0.25);
    assert_eq!(
        prompt.on_input(SkipInputKind::Escape, "2K_logo", true, &cfg, &loc),
        SkipInputOutcome::IgnoredDelay
    );
    assert!(!prompt.is_prompt_visible());

    // 2. After BinkSkipDelay, unskippable movie ("Loading") shows SkipDisabledLoading and auto-hides after 5.0 s.
    prompt.tick(0.30);
    assert_eq!(
        prompt.on_input(SkipInputKind::Escape, "Loading", false, &cfg, &loc),
        SkipInputOutcome::ShowDisabledLoading(loc.skip_disabled_loading.clone())
    );
    assert_eq!(
        prompt.active_prompt(),
        Some(loc.skip_disabled_loading.as_str())
    );
    prompt.tick(4.9);
    assert!(prompt.is_prompt_visible());
    prompt.tick(0.2);
    assert!(!prompt.is_prompt_visible());

    // 3. ConfirmSkipMovies ("MegaIntro"): first Escape shows SkipMovie prompt, second Escape skips!
    prompt.reset_for_new_movie();
    prompt.tick(0.6);
    assert_eq!(
        prompt.on_input(SkipInputKind::Escape, "MegaIntro", true, &cfg, &loc),
        SkipInputOutcome::ShowPrompt(loc.skip_movie.clone())
    );
    assert_eq!(prompt.active_prompt(), Some(loc.skip_movie.as_str()));
    assert_eq!(
        prompt.on_input(SkipInputKind::Escape, "MegaIntro", true, &cfg, &loc),
        SkipInputOutcome::SkipMovie
    );
    assert!(!prompt.is_prompt_visible());

    // 4. Standard skippable movie ("2K_logo"): non-Escape key shows prompt, then timeout hides it;
    //    Escape skips immediately once past BinkSkipDelay.
    prompt.reset_for_new_movie();
    prompt.tick(0.6);
    assert_eq!(
        prompt.on_input(SkipInputKind::OtherKeyOrClick, "2K_logo", true, &cfg, &loc),
        SkipInputOutcome::ShowPrompt(loc.skip_movie.clone())
    );
    prompt.tick(5.1);
    assert!(!prompt.is_prompt_visible());
    assert_eq!(
        prompt.on_input(SkipInputKind::Escape, "2K_logo", true, &cfg, &loc),
        SkipInputOutcome::SkipMovie
    );

    // 4b. Empty localized skip_movie text must NEVER silently arm an invisible confirmation hold.
    let empty_loc = BinkSkipLocalizedText::default();
    prompt.reset_for_new_movie();
    prompt.tick(0.6);
    assert_eq!(
        prompt.on_input(SkipInputKind::OtherKeyOrClick, "MegaIntro", true, &cfg, &empty_loc),
        SkipInputOutcome::ShowPrompt(String::new())
    );
    assert!(!prompt.is_prompt_visible());
    assert_eq!(
        prompt.on_input(SkipInputKind::Escape, "MegaIntro", true, &cfg, &empty_loc),
        SkipInputOutcome::SkipMovie
    );
    prompt.reset_for_new_movie();
    prompt.tick(0.6);
    assert_eq!(
        prompt.on_input(SkipInputKind::OtherKeyOrClick, "2K_logo", true, &cfg, &empty_loc),
        SkipInputOutcome::SkipMovie
    );

    // 4c. Case-insensitive `.bik` stripping in IntroStage::from_movie_stem.
    assert_eq!(IntroStage::from_movie_stem("2K_logo.Bik"), Some(IntroStage::PublisherLogo));
    assert_eq!(IntroStage::from_movie_stem("MegaIntro.BIK"), Some(IntroStage::MegaIntro));
    assert_eq!(IntroStage::from_movie_stem("gearbox_logo.bik"), Some(IntroStage::DeveloperLogo));

    // 5. Timed .txt subtitle sync (`start_sec,end_sec,Key` -> `Subtitles.int`).
    let synthetic_txt = "1\n1,4,SYNTH_LINE_A\n6,10,SYNTH_LINE_B\n";
    let synthetic_int = IntFile::parse_str(
        "[Subtitles]\nSYNTH_LINE_A=\"Synthetic cue one.\"\nSYNTH_LINE_B=\"Synthetic cue two.\"\n",
    );
    let subs = TimedMovieSubtitles::parse(synthetic_txt, Some(&synthetic_int));
    assert_eq!(subs.cues().len(), 2);
    assert_eq!(subs.active_text(0.5), None);
    assert_eq!(subs.active_text(2.0), Some("Synthetic cue one."));
    assert_eq!(subs.active_text(5.0), None);
    assert_eq!(subs.active_text(8.5), Some("Synthetic cue two."));
    assert_eq!(subs.active_text(11.0), None);
}

#[test]
fn zero_hardcoded_tip_prose_and_dlc_lt_and_txt_discovery_works() {
    // No hardcoded fallback tip prose exists in Rust.
    assert!(LoadingTipCarousel::default().is_empty());
    assert_eq!(LoadingTipCarousel::default().tip_for_elapsed(0.0), "");
    for card in MapLoadingCard::all_vertical_slice_cards() {
        assert!(
            card.tips.is_empty(),
            "MapLoadingCard for {} must not embed hardcoded fallback tip prose",
            card.package_stem
        );
    }

    // Verify dynamic base + DLC discovery for LT_*_SF.upk and Movies/*.txt.
    let tmp = std::env::temp_dir().join(format!(
        "ow_loading_exact_dlc_disc_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    let cooked = tmp.join("WillowGame").join("CookedPCConsole");
    let dlc_content = tmp.join("DLC").join("Aster").join("Lic").join("Content");
    let dlc_movies = tmp.join("DLC").join("Aster").join("Lic").join("Movies");
    let base_movies = tmp.join("WillowGame").join("Movies");
    fs::create_dir_all(&cooked).unwrap();
    fs::create_dir_all(&dlc_content).unwrap();
    fs::create_dir_all(&dlc_movies).unwrap();
    fs::create_dir_all(&base_movies).unwrap();

    fs::write(cooked.join("LT_Generic_SF.upk"), b"stub").unwrap();
    fs::write(cooked.join("LT_Sanctuary_P_SF.upk"), b"stub").unwrap();
    fs::write(dlc_content.join("LT_CastleKeep_P_SF.upk"), b"stub").unwrap();
    fs::write(dlc_movies.join("CastleKeep_P.txt"), "1\n0,0,TIP_1\n").unwrap();
    fs::write(base_movies.join("Loading_Generic.txt"), "1\n0,0,TIP_2\n").unwrap();

    let all_lt = discover_all_lt_packages(&tmp);
    assert_eq!(all_lt.len(), 3);

    let dlc_candidates = candidate_loading_backdrop_packages(&tmp, "castlekeep_p");
    assert!(
        dlc_candidates
            .first()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("LT_CastleKeep_P_SF.upk")),
        "case-insensitive DLC LT_*_SF.upk discovery must find LT_CastleKeep_P_SF.upk first, got {:?}",
        dlc_candidates.first()
    );

    let dlc_txt = find_map_loading_txt(&tmp, "castlekeep_p").expect("DLC Movies txt must resolve");
    assert!(
        dlc_txt
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("CastleKeep_P.txt")),
        "expected CastleKeep_P.txt, got {:?}",
        dlc_txt
    );

    let meta = load_bl2_loading_metadata(&tmp, "UnknownMap_P");
    assert!(
        meta.tips.is_empty(),
        "without Subtitles.int or inline tips, metadata must stay empty instead of injecting hardcoded prose"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn zero_bottom_left_chrome_clean_loading_bik_and_pixel_locked_tip_across_aspect_ratios() {
    let Some((_inst, _adapter, device, queue)) = request_test_gpu() else {
        return;
    };
    let errors = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));

    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut renderer = LoadingScreenRenderer::new(&device, format);
    let progress = LoadingProgress::for_map("Sanctuary_P");
    progress.set_tips(vec![
        "Synthetic test tip validating bottom-right ink-splatter safe bounds and aspect-ratio UV lock."
            .to_string(),
    ]);
    progress.set_stage(0.65, "Loading...");

    // Build a 1280x720 synthetic backdrop that is SOLID GREEN outside TIP_SAFE_BOX_720P and
    // SOLID DARK NAVY strictly inside TIP_SAFE_BOX_720P, so we can prove pixel-locked alignment
    // across 1280x720, 2560x1080 (21:9), and 1024x768 (4:3)!
    let mut backdrop = vec![0u8; (OVERLAY_CANVAS_W * OVERLAY_CANVAS_H * 4) as usize];
    let [sx0, sy0, sx1, sy1] = TIP_SAFE_BOX_720P;
    for y in 0..OVERLAY_CANVAS_H {
        for x in 0..OVERLAY_CANVAS_W {
            let off = ((y * OVERLAY_CANVAS_W + x) * 4) as usize;
            let in_safe = (x as f32) >= sx0
                && (x as f32) <= sx1
                && (y as f32) >= sy0
                && (y as f32) <= sy1;
            if in_safe {
                backdrop[off..off + 4].copy_from_slice(&[8, 12, 20, 255]);
            } else {
                backdrop[off..off + 4].copy_from_slice(&[30, 140, 50, 255]);
            }
        }
    }
    assert!(renderer.set_backdrop_with_aspect(
        &device,
        &queue,
        OVERLAY_CANVAS_W,
        OVERLAY_CANVAS_H,
        LOADING_ART_ASPECT_16_9,
        &backdrop,
    ));

    // Render at 1280x720, 2560x1080 (21:9), and 1024x768 (4:3).
    for (w, h) in [(1280u32, 720u32), (2560u32, 1080u32), (1024u32, 768u32)] {
        let target_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("loading parity aspect target"),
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
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        renderer.encode_with_dt_sec(&queue, &mut encoder, &target_view, (w, h), 0.1, &progress);
        let pixels = render_and_readback_rgba(&device, &queue, &target_tex, w, h, encoder);

        // 1. Verify tip bounds are non-empty and strictly inside TIP_SAFE_BOX_720P.
        let bounds = renderer
            .last_tip_bounds_720p()
            .expect("tip bounds must be recorded on map loading card");
        assert!(
            bounds[0] >= sx0 - 0.5
                && bounds[1] >= sy0 - 0.5
                && bounds[2] <= sx1 + 0.5
                && bounds[3] <= sy1 + 0.5,
            "tip bounds {:?} overflowed TIP_SAFE_BOX_720P {:?}",
            bounds,
            TIP_SAFE_BOX_720P
        );

        // 2. Verify ZERO bottom-left progress bar / Vault ring / "LOADING..." chrome in overlay canvas!
        let ov = renderer.overlay_rgba();
        let mut bottom_left_alpha_px = 0usize;
        for y in 520..OVERLAY_CANVAS_H as usize {
            for x in 0..550usize {
                if ov[(y * OVERLAY_CANVAS_W as usize + x) * 4 + 3] > 0 {
                    bottom_left_alpha_px += 1;
                }
            }
        }
        assert_eq!(
            bottom_left_alpha_px, 0,
            "ZERO invented bottom-left loading chrome pixels allowed, found {bottom_left_alpha_px}"
        );

        // 3. Verify pixel-locked 16:9 cover UV alignment: every bright white tip pixel on screen
        //    must map directly back inside TIP_SAFE_BOX_720P in art UV space!
        let uv_rect = compute_backdrop_uv_rect((w, h), LOADING_ART_ASPECT_16_9);
        let mut tip_pixels_on_screen = 0usize;
        let mut misaligned_pixels = 0usize;
        for py in (h / 2) as usize..h as usize {
            let v_screen = (py as f32 + 0.5) / h as f32;
            let v_art = uv_rect[1] + (uv_rect[3] - uv_rect[1]) * v_screen;
            let art_y = v_art * OVERLAY_CANVAS_H as f32;
            for px in (w / 2) as usize..w as usize {
                let u_screen = (px as f32 + 0.5) / w as f32;
                let u_art = uv_rect[0] + (uv_rect[2] - uv_rect[0]) * u_screen;
                let art_x = u_art * OVERLAY_CANVAS_W as f32;
                let off = (py * w as usize + px) * 4;
                let r = pixels[off];
                let g = pixels[off + 1];
                let b = pixels[off + 2];
                // Bright near-white glyph pixel (distinct from both dark navy safe box & green bg).
                if r > 180 && g > 180 && b > 180 {
                    tip_pixels_on_screen += 1;
                    let inside_box = art_x >= sx0 - 4.0
                        && art_x <= sx1 + 4.0
                        && art_y >= sy0 - 4.0
                        && art_y <= sy1 + 4.0;
                    if !inside_box {
                        misaligned_pixels += 1;
                    }
                }
            }
        }
        assert!(
            tip_pixels_on_screen > 40,
            "expected visible crisp tip pixels at {w}x{h}, got {tip_pixels_on_screen}"
        );
        assert_eq!(
            misaligned_pixels, 0,
            "every rendered tip pixel at {w}x{h} must stay pixel-locked inside TIP_SAFE_BOX_720P"
        );
    }

    // 4. Clean `Loading.bik` mode BEFORE frame 0 arrives: must render PURE MATTE BLACK
    //    (NEVER flashing `LT_Generic_SF.upk` underneath, and ZERO tips/overlay!).
    let (w, h) = (320u32, 180u32);
    let target_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("loading bik clean target"),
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

    renderer.set_loading_movie_mode(true);
    let mut enc_wait = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    renderer.encode_with_dt_sec(&queue, &mut enc_wait, &target_view, (w, h), 0.1, &progress);
    let wait_px = render_and_readback_rgba(&device, &queue, &target_tex, w, h, enc_wait);
    assert!(
        wait_px.chunks_exact(4).all(|px| px[0] == 0 && px[1] == 0 && px[2] == 0),
        "Loading.bik waiting for frame 0 must render pure matte black (zero backdrop flash, zero tips)"
    );
    assert!(renderer.last_tip_bounds_720p().is_none());

    // 5. Clean `Loading.bik` mode WITH a solid blue video frame: zero tips or progress bar stamped over it!
    let mut blue_frame = vec![0u8; 32 * 18 * 4];
    for px in blue_frame.chunks_exact_mut(4) {
        px.copy_from_slice(&[20, 40, 210, 255]);
    }
    assert!(renderer.set_loading_video_frame(&device, &queue, 32, 18, &blue_frame));
    let mut enc_vid = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    renderer.encode_with_dt_sec(&queue, &mut enc_vid, &target_view, (w, h), 0.1, &progress);
    let vid_px = render_and_readback_rgba(&device, &queue, &target_tex, w, h, enc_vid);
    assert!(
        vid_px
            .chunks_exact(4)
            .all(|px| px[2] > 180 && px[0] < 45 && px[1] < 65),
        "Loading.bik video frame must have ZERO tips or overlay chrome stamped onto it"
    );

    // 6. Smooth fade-out state reaches 0.0 cleanly over 0.25 s.
    let mut fade = LoadingFadeState::standard();
    assert_eq!(fade.alpha(), 1.0);
    fade.begin();
    let mid = fade.advance(0.125);
    assert!(mid > 0.3 && mid < 0.7, "expected smooth mid-fade alpha, got {mid}");
    assert!(!fade.is_finished());
    let end = fade.advance(0.15);
    assert_eq!(end, 0.0);
    assert!(fade.is_finished());

    let captured = errors.lock().unwrap();
    assert!(
        captured.is_empty(),
        "expected 0 wgpu validation errors, got: {:?}",
        *captured
    );
}

#[test]
#[ignore = "requires local BL2 install"]
fn loading_exact_1_capture_five_real_install_proof_pngs() {
    use ow_assets::png;
    use ow_host::bink_video::{decode_bink1_single_frame, resolve_bink1_movie};
    use ow_host::loading_screen::{
        FrontendLegalStage, load_map_loading_backdrop, prepare_frontend_legal_swf_bundle,
    };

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
        .join("loading_exact_proof");
    fs::create_dir_all(&out_dir).expect("create local/scratch/loading_exact_proof dir");

    // Verify `[FullScreenMovie]` on the real installed DefaultEngine.ini!
    let fsm = FullScreenMovieConfig::load_from_install(&root);
    eprintln!("[loading_exact_proof] [FullScreenMovie] = {fsm:?}");
    assert_eq!(
        fsm.startup_movies,
        vec!["2K_logo", "Gearbox_logo", "Loading"]
    );
    assert!(fsm.requires_confirm_skip("MegaIntro"));

    // Verify base + DLC LT_*_SF.upk discovery count!
    let all_lt = discover_all_lt_packages(&root);
    eprintln!(
        "[loading_exact_proof] discovered {} total base+DLC LT_*_SF.upk packages",
        all_lt.len()
    );
    assert!(all_lt.len() >= 38, "expected at least 38 base LT_*_SF.upk packages");

    // Measure actual dark ink-splatter luminance on the 4 core vertical-slice LT cards!
    for map_name in ["Glacial_P", "Sanctuary_P", "SouthernShelf_P", "Ice_P"] {
        let tex = load_map_loading_backdrop(&root, map_name)
            .unwrap_or_else(|| panic!("LT backdrop missing for {map_name}"));
        let [sx0, sy0, sx1, sy1] = TIP_SAFE_BOX_720P;
        let mut dark_px = 0usize;
        let mut total_px = 0usize;
        let mut max_luma = 0u32;
        for y720 in (sy0 as u32)..=(sy1 as u32) {
            let ty = ((y720 as f32 / 720.0) * tex.height as f32).min((tex.height - 1) as f32) as u32;
            for x720 in (sx0 as u32)..=(sx1 as u32) {
                let tx = ((x720 as f32 / 1280.0) * tex.width as f32).min((tex.width - 1) as f32) as u32;
                let off = ((ty * tex.width + tx) * 4) as usize;
                let luma = (u32::from(tex.rgba[off]) * 299
                    + u32::from(tex.rgba[off + 1]) * 587
                    + u32::from(tex.rgba[off + 2]) * 114)
                    / 1000;
                total_px += 1;
                if luma < 45 {
                    dark_px += 1;
                }
                if luma > max_luma {
                    max_luma = luma;
                }
            }
        }
        let dark_tenths = (dark_px as u64 * 1000) / (total_px.max(1) as u64);
        eprintln!(
            "[loading_exact_proof] {map_name} TIP_SAFE_BOX_720P dark_pct={}.{}% max_luma={max_luma}",
            dark_tenths / 10,
            dark_tenths % 10
        );
    }

    let (instance, adapter, device, queue) =
        request_test_gpu().expect("GPU adapter required for loading_exact_1 proof capture");
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;

    let save_png = |tex: &wgpu::Texture, w: u32, h: u32, enc: wgpu::CommandEncoder, name: &str| {
        let pixels = render_and_readback_rgba(&device, &queue, tex, w, h, enc);
        let bytes = png::encode(w, h, &pixels).expect("encode PNG");
        let path = out_dir.join(name);
        fs::write(&path, bytes).expect("write PNG");
        eprintln!("[loading_exact_proof] wrote {}", path.display());
    };

    let make_target = |w: u32, h: u32| {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("loading_exact_proof target"),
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
        (tex, view)
    };

    let (tex_720, view_720) = make_target(1280, 720);

    // 1. `01_loading_bik_clean.png` (1280x720) — clean Loading.bik frame (ZERO tips, ZERO progress bar)
    let p_load = resolve_bink1_movie(&root, "Loading").expect("Loading.bik");
    let f_load = decode_bink1_single_frame(&p_load, 1.15).expect("decode Loading.bik");
    let mut bik_loader = LoadingScreenRenderer::new(&device, format);
    assert!(bik_loader.set_loading_video_frame(
        &device,
        &queue,
        f_load.width,
        f_load.height,
        &f_load.rgba,
    ));
    let menu_prog = LoadingProgress::for_map("Menumap");
    let _ = menu_prog.load_bl2_assets(&root, "Menumap");
    let mut enc1 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    bik_loader.encode_with_dt_sec(&queue, &mut enc1, &view_720, (1280, 720), 0.1, &menu_prog);
    assert!(bik_loader.last_tip_bounds_720p().is_none());
    save_png(&tex_720, 1280, 720, enc1, "01_loading_bik_clean.png");

    // 2. `02_frontend_legal_swf.png` (1280x720) — real cooked `UI_Frontend_Legal.FrontEnd_Legal` SWF
    let legal_bundle =
        prepare_frontend_legal_swf_bundle(&root).expect("extract UI_Frontend_Legal.FrontEnd_Legal");
    let import_urls = ow_assets::swf_movie::list_swf_import_urls(&legal_bundle.legal_swf).unwrap_or_default();
    eprintln!(
        "[loading_exact_proof] FrontEnd_Legal: {} bytes, {} external images, {} inlined fonts, imports={:?}",
        legal_bundle.legal_swf.len(),
        legal_bundle.external_images_found,
        legal_bundle.fonts_inlined,
        import_urls
    );
    let mut legal_stage = FrontendLegalStage::from_bundle_with_wgpu(
        instance,
        adapter,
        &device,
        &queue,
        format,
        &legal_bundle,
        (1280, 720),
    )
    .expect("mount FrontEnd_Legal in Ruffle");
    // Jump to `"press_start"` (`WillowGFxMoviePressStart` -> `GotoAndPlay("press_start")`) so the
    // authentic cooked orange ink-splatter "Press any key" / title artwork is captured cleanly!
    let (f0, total_f) = legal_stage.frame_progress();
    legal_stage.goto_press_start();
    let (f1, _) = legal_stage.frame_progress();
    eprintln!(
        "[loading_exact_proof] FrontEnd_Legal frame_progress: initial={f0}/{total_f}, after press_start={f1}/{total_f}"
    );
    let mut enc2 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    legal_stage
        .encode(&device, &queue, &mut enc2, &view_720, (1280, 720), Duration::from_millis(33))
        .expect("encode FrontEnd_Legal");
    save_png(&tex_720, 1280, 720, enc2, "02_frontend_legal_swf.png");

    // 3. `03_loading_glacial_3d_weapon.png` (1280x720) — LT_Glacial_P_SF + live 3D weapon + real tip
    let mut glacial_loader = LoadingScreenRenderer::new(&device, format);
    assert!(glacial_loader.load_backdrop_from_install(&device, &queue, &root, "Glacial_P"));
    assert!(glacial_loader.has_bl2_fonts());
    assert!(
        glacial_loader.load_showcase_weapon_from_install(&device, &queue, &root, "Glacial_P"),
        "Glacial_P 3D showcase weapon must load from Startup.upk"
    );
    let glacial_prog = LoadingProgress::for_map("Glacial_P");
    let _ = glacial_prog.load_bl2_assets(&root, "Glacial_P");
    let mut enc3 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    glacial_loader.encode_with_dt_sec(&queue, &mut enc3, &view_720, (1280, 720), 0.8, &glacial_prog);
    save_png(&tex_720, 1280, 720, enc3, "03_loading_glacial_3d_weapon.png");

    // 4. `04_loading_sanctuary_3d_weapon.png` (1280x720) — LT_Sanctuary_P_SF + live 3D weapon + real tip
    let mut sanc_loader = LoadingScreenRenderer::new(&device, format);
    assert!(sanc_loader.load_backdrop_from_install(&device, &queue, &root, "Sanctuary_P"));
    assert!(
        sanc_loader.load_showcase_weapon_from_install(&device, &queue, &root, "Sanctuary_P"),
        "Sanctuary_P 3D showcase weapon must load from Startup.upk"
    );
    let sanc_prog = LoadingProgress::for_map("Sanctuary_P");
    let _ = sanc_prog.load_bl2_assets(&root, "Sanctuary_P");
    let mut enc4 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    sanc_loader.encode_with_dt_sec(&queue, &mut enc4, &view_720, (1280, 720), 1.4, &sanc_prog);
    save_png(&tex_720, 1280, 720, enc4, "04_loading_sanctuary_3d_weapon.png");

    // 5. `05_loading_sanctuary_ultrawide.png` (2560x1080) — 21:9 ultrawide pixel-locked backdrop + 3D weapon + tip
    let (tex_uw, view_uw) = make_target(2560, 1080);
    let mut enc5 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    sanc_loader.encode_with_dt_sec(&queue, &mut enc5, &view_uw, (2560, 1080), 0.35, &sanc_prog);
    save_png(&tex_uw, 2560, 1080, enc5, "05_loading_sanctuary_ultrawide.png");
}
