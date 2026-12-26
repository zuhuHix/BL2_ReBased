//! Wave 40 pure-CPU synthetic CI tests and real-install audit for Angel VoG cooked asset binding
//! priority, procedural fallback diagnostics, multi-map continuity (`Glacial_P`, `SouthernShelf_P`,
//! `Ice_P`, `Sanctuary_P`), cross-speaker isolation, UTF-8 stem safety, and NaN/Inf resilience.
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Rules: zero `wgpu` usage in CI tests, zero raw trig outside `ow_core::num`, zero N6 float
//! formatters, zero forbidden literals, synthetic invented values only in CI tests.

use std::path::{Path, PathBuf};

use ow_assets::vog_assets::{
    DecodedVogTexture, VogDialogPortraitTable, VogEchoAssets, VogEmotePortraitEntry,
    VogMaterialParams, VogPortraitKind, VogScreenParticleSpec, VogVideoMovieRef,
};
use ow_host::angel_vog::{
    AngelPacingConfig, AngelTransmissionPacingGuard, AngelVogState, FIRST_HOUR_VOG_MAPS,
    TransmissionTriggerResult, VogAssetBindingDiagnostics, VogAssetBindingTracker, VogCaller,
    VogMaskBindingMode, derive_vog_movie_stem, is_valid_decoded_vog_texture,
    select_live_vog_movie_stem, unpack_all_angel_monitor_frames,
};
use ow_host::bink_video::{is_bink1_file, is_bink2_file, resolve_bink_movie};

fn make_synth_tex(w: u32, h: u32, rgba_fill: [u8; 4], path: &str) -> DecodedVogTexture {
    let pixel_count = (w as usize).saturating_mul(h as usize);
    let mut rgba = Vec::with_capacity(pixel_count.saturating_mul(4));
    for _ in 0..pixel_count {
        rgba.extend_from_slice(&rgba_fill);
    }
    match DecodedVogTexture::new(w, h, rgba, path, "PF_A8R8G8B8", 0, false) {
        Ok(tex) => tex,
        Err(err) => panic!("synthetic texture construction failed: {err}"),
    }
}

fn make_synth_assets(with_monitor: bool) -> VogEchoAssets {
    let static_angel_monitor = if with_monitor {
        Some(make_synth_tex(
            16,
            16,
            [180, 180, 180, 255],
            "Synth.Tex_StaticAngelMonitor",
        ))
    } else {
        None
    };

    let angel_portraits = VogDialogPortraitTable {
        dialog_name_path: "Synth.DialogName_Angel".to_string(),
        caller_name: "Angel".to_string(),
        name_tag: "Angel".to_string(),
        default_portrait_kind: VogPortraitKind::Video,
        default_video_movie: Some(VogVideoMovieRef {
            object_path: "Synth.AngelDefault".to_string(),
            movie_name: "VO_Synth_Default_echo_Angel.bik".to_string(),
            width: 320,
            height: 180,
            looping: true,
        }),
        default_scaleform_name: Some("vog".to_string()),
        default_scaleform_movie_path: None,
        emote_portraits: vec![VogEmotePortraitEntry {
            emote_path: "Synth.Emotes.Angel_Normal".to_string(),
            emote_leaf: "Angel_Normal".to_string(),
            portrait_kind: VogPortraitKind::Video,
            video_movie: Some(VogVideoMovieRef {
                object_path: "Synth.AngelNormal".to_string(),
                movie_name: "VO_Synth_Normal_echo_Angel.bik".to_string(),
                width: 320,
                height: 180,
                looping: true,
            }),
            scaleform_name: None,
            scaleform_movie_path: None,
        }],
    };

    VogEchoAssets {
        echo_masks: make_synth_tex(8, 8, [220, 160, 0, 255], "Synth.Echo_Masks"),
        electric_light: make_synth_tex(8, 8, [120, 140, 200, 255], "Synth.electric_light"),
        static_angel_monitor,
        material: VogMaterialParams::default(),
        particle: VogScreenParticleSpec::default(),
        angel_portraits,
        lilith_portraits: None,
    }
}

#[test]
fn cooked_assets_strictly_override_procedural_fallback_across_first_hour_maps() {
    let mut tracker = VogAssetBindingTracker::new(false);

    // 1. Initial missing-asset state on Glacial_P reports procedural fallback and warns once.
    let w1 = tracker.record_assets_for_map(Some("Glacial_P"), None, false, None);
    assert!(w1.is_some(), "first fallback transition must emit a warning");
    let warning_text = w1.unwrap_or("");
    assert!(warning_text.contains("Glacial_P"));
    assert!(warning_text.contains("UNVERIFIED"));
    assert!(warning_text.contains("echo_masks"));
    assert!(warning_text.contains("electric_light"));

    let d0 = tracker.diagnostics();
    assert_eq!(d0.echo_masks, VogMaskBindingMode::ProceduralFallback);
    assert_eq!(d0.electric_light, VogMaskBindingMode::ProceduralFallback);
    assert_eq!(d0.portrait_fallback, VogMaskBindingMode::ProceduralFallback);
    assert_eq!(d0.video_source, VogMaskBindingMode::ProceduralFallback);
    assert!(d0.has_any_procedural_fallback());
    assert!(!d0.all_cooked_masks_bound());
    assert_eq!(d0.fallback_warning_count, 1);

    // 2. Repeated steady-state ticks/syncs with identical missing assets emit zero spam warnings.
    for _ in 0..25 {
        assert!(tracker.record_assets_for_map(Some("Glacial_P"), None, false, None).is_none());
        assert!(tracker.update_video_source(false, None).is_none());
    }
    assert_eq!(tracker.diagnostics().fallback_warning_count, 1);

    // 3. Binding real cooked assets strictly overrides procedural fallbacks on all 4 First-Hour maps.
    let full_assets = make_synth_assets(true);
    let masks_only_assets = make_synth_assets(false);
    for (idx, map_name) in FIRST_HOUR_VOG_MAPS.iter().enumerate() {
        let src = if idx == 1 {
            // SouthernShelf_P omits static_angel_monitor; previously bound cooked monitor must persist.
            &masks_only_assets
        } else {
            &full_assets
        };
        let stem = Some("Ak_Play_VO_Synth_Line_echo_Angel.bik");
        let w = tracker.record_assets_for_map(Some(map_name), Some(src), false, stem);
        assert!(
            w.is_none(),
            "cooked assets on {map_name} must suppress procedural fallback warning"
        );
        let d = tracker.diagnostics();
        assert_eq!(d.map_name.as_deref(), Some(*map_name));
        assert_eq!(d.echo_masks, VogMaskBindingMode::CookedAsset);
        assert_eq!(d.electric_light, VogMaskBindingMode::CookedAsset);
        assert_eq!(d.portrait_fallback, VogMaskBindingMode::CookedAsset);
        assert_eq!(d.video_source, VogMaskBindingMode::CookedAsset);
        assert_eq!(d.bink_movie_stem.as_deref(), Some("VO_Synth_Line_echo_Angel"));
        assert!(!d.has_any_procedural_fallback());
        assert!(d.is_fully_cooked_or_live());
        assert!(d.all_cooked_masks_bound());
        assert_eq!(d.echo_masks_object_path.as_deref(), Some("Synth.Echo_Masks"));
        assert_eq!(
            d.electric_light_object_path.as_deref(),
            Some("Synth.electric_light")
        );
        assert_eq!(
            d.portrait_object_path.as_deref(),
            Some("Synth.Tex_StaticAngelMonitor")
        );
        assert_eq!(d.cooked_override_count, 3);
        assert_eq!(d.fallback_warning_count, 1);
        assert!(tracker.last_fallback_warning().is_none());
    }

    // 4. Live video promotion and revert stay strictly non-procedural.
    assert!(
        tracker
            .update_video_source(true, Some("VO_Synth_Live_echo_Angel"))
            .is_none()
    );
    assert_eq!(tracker.diagnostics().video_source, VogMaskBindingMode::LiveVideo);
    assert!(tracker.diagnostics().is_fully_cooked_or_live());
    assert!(
        tracker
            .update_video_source(false, Some("VO_Synth_Live_echo_Angel"))
            .is_none()
    );
    assert_eq!(
        tracker.diagnostics().video_source,
        VogMaskBindingMode::CookedAsset
    );
}

#[test]
fn partial_cooked_assets_emit_once_per_transition_and_clear_on_upgrade() {
    let mut tracker = VogAssetBindingTracker::new(false);
    let partial = make_synth_assets(false);

    let first_warn = tracker.record_assets_for_map(Some("Sanctuary_P"), Some(&partial), false, None);
    assert!(first_warn.is_some());
    assert_eq!(tracker.diagnostics().fallback_warning_count, 1);
    assert_eq!(
        tracker.diagnostics().procedural_fallback_slots(),
        vec!["portrait_fallback", "video_source"]
    );
    assert_eq!(tracker.diagnostics().cooked_override_count, 2);

    // Identical partial state repeated across 30 frames emits zero duplicate warnings.
    for _ in 0..30 {
        assert!(
            tracker
                .record_assets_for_map(Some("Sanctuary_P"), Some(&partial), false, None)
                .is_none()
        );
    }
    assert_eq!(tracker.diagnostics().fallback_warning_count, 1);

    // Map change tag with fallback still active creates a distinct transition warning once.
    let ice_warn = tracker.set_map_name(Some("Ice_P"));
    assert!(ice_warn.is_some());
    assert_eq!(tracker.diagnostics().fallback_warning_count, 2);
    assert!(tracker.set_map_name(Some("Ice_P")).is_none());
    assert_eq!(tracker.diagnostics().fallback_warning_count, 2);

    // Live video eliminates video_source fallback (new transition signature warns once for portrait).
    let live_warn = tracker.update_video_source(true, Some("VO_Synth_Echo_Angel"));
    assert!(live_warn.is_some());
    assert_eq!(
        tracker.diagnostics().procedural_fallback_slots(),
        vec!["portrait_fallback"]
    );
    assert_eq!(tracker.diagnostics().fallback_warning_count, 3);
    assert!(
        tracker
            .update_video_source(true, Some("VO_Synth_Echo_Angel"))
            .is_none()
    );

    // Uploading full cooked assets upgrades portrait_fallback and clears the warning latch.
    let full = make_synth_assets(true);
    assert!(
        tracker
            .record_assets_for_map(Some("Ice_P"), Some(&full), true, Some("VO_Synth_Echo_Angel"))
            .is_none()
    );
    assert_eq!(tracker.diagnostics().cooked_override_count, 3);
    assert!(tracker.diagnostics().is_fully_cooked_or_live());
    assert!(tracker.last_fallback_warning().is_none());
    let summary = tracker.diagnostics().format_summary();
    assert!(summary.contains("map=Ice_P"));
    assert!(summary.contains("echo_masks=cooked_asset"));
    assert!(summary.contains("portrait=cooked_asset"));
    assert!(summary.contains("video=live_video"));

    // A fresh snapshot with invalid texture dimensions cannot report CookedAsset.
    let bad_diag = VogAssetBindingDiagnostics::from_optional_assets(
        Some("Glacial_P"),
        None,
        false,
        Some("../traversal.bik"),
        None,
    );
    assert_eq!(bad_diag.bink_movie_stem, None);
    assert!(bad_diag.has_any_procedural_fallback());
}

#[test]
fn cross_speaker_isolation_utf8_stem_safety_and_dedup_guard() {
    // Cross-speaker isolation: unrelated NPCs and Lilith never hijack Angel's movie stem.
    for other_speaker in ["Claptrap", "Hammerlock", "Marcus", "Lilith", "Echo-Lilith", ""] {
        assert_eq!(
            select_live_vog_movie_stem(
                VogCaller::Angel,
                Some(other_speaker),
                Some("Ak_Play_VO_Other_Speaker_Line"),
                Some("VO_Synth_Angel_Snapshot"),
            ),
            Some("VO_Synth_Angel_Snapshot".to_string()),
            "speaker {other_speaker:?} must not hijack Angel"
        );
    }

    // Conversely Angel never hijacks Lilith.
    assert_eq!(
        select_live_vog_movie_stem(
            VogCaller::Lilith,
            Some("Angel"),
            Some("Ak_Play_VO_Angel_Line"),
            Some("VO_Synth_Lilith_Snapshot"),
        ),
        Some("VO_Synth_Lilith_Snapshot".to_string())
    );

    // Matching speaker supplies live event stem.
    assert_eq!(
        select_live_vog_movie_stem(
            VogCaller::Angel,
            Some("Echo-Angel"),
            Some("Ak_Play_VO_Synth_Live_echo_Angel.bik"),
            Some("VO_Synth_Fallback"),
        ),
        Some("VO_Synth_Live_echo_Angel".to_string())
    );

    // Multi-byte UTF-8 boundary cases never panic.
    let utf8_valid = [
        ("éééééééé", "éééééééé"),
        ("Ak_Play_é.bik", "é"),
        ("VO_日本語_echo_Angel.bik", "VO_日本語_echo_Angel"),
        ("aéb.bik", "aéb"),
        ("Ak_Play_αβγδεζηθ.BIK", "αβγδεζηθ"),
    ];
    for (input, expected) in utf8_valid {
        assert_eq!(
            derive_vog_movie_stem(Some(input)),
            Some(expected.to_string()),
            "UTF-8 stem {input:?}"
        );
    }

    let invalid = [
        "",
        "   ",
        ".",
        "..",
        ".bik",
        "Ak_Play_.bik",
        "Ak_Play_..",
        "../secret.bik",
        "dir\\..\\secret.bik",
        "/abs/path.bik",
        "\\abs\\path.bik",
        "C:\\Movies\\x.bik",
        "bad\0stem",
        "bad\nstem",
    ];
    for input in invalid {
        assert_eq!(
            derive_vog_movie_stem(Some(input)),
            None,
            "invalid stem {input:?} must be rejected"
        );
    }

    // Pacing guard deduplicates case-insensitively and handles audio-only fallback safely.
    let cfg = AngelPacingConfig {
        history_cap: 4,
        dedup_cooldown_sec: 3.0,
        fade_in_sec: 0.25,
        hold_sec: 1.0,
        fade_out_sec: 0.25,
    };
    let mut guard = AngelTransmissionPacingGuard::new(cfg);
    assert_eq!(
        guard.trigger("Ak_Play_VO_Synth_Line.bik", false),
        TransmissionTriggerResult::Accepted {
            media_mode: ow_host::angel_vog::AngelMediaMode::AudioOnlyFallback
        }
    );
    assert!(guard.is_audio_only_fallback());
    assert!(guard.should_play_audio());
    assert!(!guard.should_render_portrait());
    assert_eq!(
        guard.trigger("vo_synth_line", true),
        TransmissionTriggerResult::Deduplicated {
            stem: "vo_synth_line".to_string()
        }
    );
    assert_eq!(guard.dedup_suppressed_count(), 1);
    assert_eq!(
        guard.trigger("../bad.bik", true),
        TransmissionTriggerResult::RejectedInvalidStem
    );
}

#[test]
fn nan_inf_dt_alpha_and_rect_resilience() {
    let mut assets = make_synth_assets(true);
    assets.material.echo_opacity = f32::NAN;
    assets.material.p_fade = f32::INFINITY;
    assets.material.hue = [f32::NAN, f32::INFINITY, -5.0, f32::NEG_INFINITY];
    assets.material.static_amount = f32::NAN;
    assets.material.scan_lines_amount = f32::INFINITY;
    assets.particle.start_alpha = f32::NAN;
    assets.particle.start_size = [f32::NAN, f32::INFINITY, 0.0];
    assets.particle.start_location = [f32::INFINITY, f32::NAN, 0.0];
    assets.particle.content_dims = [0.0, f32::NAN];
    assets.particle.echo_psc_fade_time_sec = f32::NAN;

    let mut state = AngelVogState::from_assets(&assets);
    state.begin_call(VogCaller::Angel, Some("Normal"));
    assert!(state.fade_time_sec().is_finite() && state.fade_time_sec() > 0.0);

    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0] {
        state.tick(bad_dt);
        state.advance_with_voice_rms(bad_dt, f32::NAN);
        assert!(state.opacity().is_finite());
        assert!(state.phase_sec().is_finite());
        assert!(state.voice_rms().is_finite());
        assert!(state.flipbook_frame_pos(6).is_finite());
    }

    // Valid dt with poisoned voice RMS stays bounded and finite.
    for bad_rms in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -2.0, 99.0] {
        state.advance_with_voice_rms(0.1, bad_rms);
        assert!(state.voice_rms().is_finite() && (0.0..=1.0).contains(&state.voice_rms()));
        assert!(state.effective_opacity().is_finite() && (0.0..=1.0).contains(&state.effective_opacity()));
        assert!(state.flicker_factor().is_finite() && (0.82..=1.05).contains(&state.flicker_factor()));
        assert!(state.flipbook_frame_pos(6).is_finite());
    }

    for c in state.caller_hue() {
        assert!(c.is_finite() && c >= 0.0);
    }

    let rect = state.compute_screen_rect((1280, 720));
    assert!(rect.is_some());
    if let Some(r) = rect {
        assert!(r.center_px[0].is_finite() && r.center_px[1].is_finite());
        assert!(r.half_size_px[0].is_finite() && r.half_size_px[1].is_finite());
        assert!(r.width_px() > 0.0 && r.height_px() > 0.0);
    }
    assert!(state.compute_screen_rect((0, 720)).is_none());
    assert!(state.compute_screen_rect((1280, 0)).is_none());

    // Valid texture predicate rejects invalid/zero buffers cleanly.
    let valid_tex = make_synth_tex(4, 4, [1, 2, 3, 255], "Synth.Valid");
    assert!(is_valid_decoded_vog_texture(&valid_tex));
    let mut corrupted = valid_tex.clone();
    corrupted.rgba.pop();
    assert!(!is_valid_decoded_vog_texture(&corrupted));
    let mut zero_dim = valid_tex;
    zero_dim.width = 0;
    assert!(!is_valid_decoded_vog_texture(&zero_dim));
}

fn find_local_bl2_root() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("OPENWILLOW_BL2") {
        let p = PathBuf::from(v);
        if p.is_dir() {
            return Some(p);
        }
    }
    let steam_default =
        PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2");
    if steam_default.is_dir() {
        return Some(steam_default);
    }
    None
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_audit_angel_vog_textures_and_bink_movies() {
    let Some(root) = find_local_bl2_root() else {
        println!("[w40-vog-audit] skipped: local BL2 install root not found");
        return;
    };
    let cooked = match ow_core::install::cooked_folder(&root) {
        Ok(Some(dir)) => dir,
        Ok(None) => panic!("cooked folder not found under {}", root.display()),
        Err(err) => panic!("cooked folder resolution failed: {err}"),
    };

    let assets = match ow_assets::vog_assets::extract_vog_echo_assets(&cooked) {
        Ok(a) => a,
        Err(err) => panic!("extract_vog_echo_assets failed: {err}"),
    };
    assert!(is_valid_decoded_vog_texture(&assets.echo_masks));
    assert!(is_valid_decoded_vog_texture(&assets.electric_light));

    let unpacked_frames = assets
        .static_angel_monitor
        .as_ref()
        .and_then(unpack_all_angel_monitor_frames)
        .map(|v| v.len())
        .unwrap_or(0);

    let mut tracker = VogAssetBindingTracker::new(false);
    let mut map_pkgs_present = 0usize;
    for map_name in FIRST_HOUR_VOG_MAPS {
        let upk_name = format!("{map_name}.upk");
        let present = ow_core::install::resolve_child(&cooked, &upk_name)
            .ok()
            .flatten()
            .is_some();
        if present {
            map_pkgs_present += 1;
        }
        let _ = tracker.record_assets_for_map(Some(map_name), Some(&assets), false, None);
    }

    let mut candidate_stems: Vec<String> = Vec::new();
    if let Some(m) = assets.angel_portraits.default_video_movie.as_ref() {
        candidate_stems.push(m.movie_name.clone());
    }
    for e in &assets.angel_portraits.emote_portraits {
        if let Some(m) = e.video_movie.as_ref() {
            candidate_stems.push(m.movie_name.clone());
        }
    }
    if let Some(lilith) = assets.lilith_portraits.as_ref() {
        if let Some(m) = lilith.default_video_movie.as_ref() {
            candidate_stems.push(m.movie_name.clone());
        }
        for e in &lilith.emote_portraits {
            if let Some(m) = e.video_movie.as_ref() {
                candidate_stems.push(m.movie_name.clone());
            }
        }
    }
    candidate_stems.sort();
    candidate_stems.dedup();

    let mut bink1_count = 0usize;
    let mut bink2_count = 0usize;
    let mut missing_bink_count = 0usize;
    let movies_root = Path::new(&root);
    for stem in &candidate_stems {
        match resolve_bink_movie(movies_root, stem) {
            Some(p) if is_bink1_file(&p) => bink1_count += 1,
            Some(p) if is_bink2_file(&p) => bink2_count += 1,
            Some(_) => {}
            None => missing_bink_count += 1,
        }
    }

    let d = tracker.diagnostics();
    println!(
        "[w40-vog-audit] echo_masks={}x{} electric_light={}x{} has_monitor={} monitor_frames={} first_hour_maps={}/{} candidate_binks={} bink1={} bink2={} missing={} summary=\"{}\"",
        assets.echo_masks.width,
        assets.echo_masks.height,
        assets.electric_light.width,
        assets.electric_light.height,
        assets.static_angel_monitor.is_some(),
        unpacked_frames,
        map_pkgs_present,
        FIRST_HOUR_VOG_MAPS.len(),
        candidate_stems.len(),
        bink1_count,
        bink2_count,
        missing_bink_count,
        d.format_summary(),
    );

    assert!(d.all_cooked_masks_bound());
    assert_eq!(map_pkgs_present, FIRST_HOUR_VOG_MAPS.len());
}
