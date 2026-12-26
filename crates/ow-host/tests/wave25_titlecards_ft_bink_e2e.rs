//! Wave 25 #2 E2E integration tests (synthetic-only, zero game assets):
//! - `titlecard_textures`: First-Hour boss & character descriptor lookup (10 key entries),
//!   finite-guarded aspect/crop layout bounds, deterministic fallback banner metadata, and
//!   zero-panic `DecodedRgbaTexture` bounds checks.
//! - `fast_travel_movie`: First-Hour station filtering/search, level-recommendation difficulty
//!   badges (`Trivial` / `Normal` / `Tough` / `Skull`) relative to Maya's level, and current-station
//!   self-travel guard with clean status tags.
//! - `bink_video`: corrupted/zero-dimension header rejection, frame pacing & A/V drift clamping
//!   (`[-0.25, +0.25] s`), NaN/Inf/zero-dt guards, and non-blocking fallback telemetry when
//!   `bink2_bridge` or `.bik` media is unavailable.
//! - Compile-time `Send + Sync` bounds across all new public types.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).

use std::ffi::OsStr;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use ow_host::bink_video::{
    Bink1Header, BinkFallbackReason, BinkFallbackTelemetry, BinkFramePacingSnapshot,
    BinkOpenError, MAX_AV_DRIFT_CLAMP_SEC, MAX_BINK_DIM, MAX_FRAME_PACE_DT_SEC,
    clamp_av_drift_sec, classify_open_error_telemetry, compute_frame_pacing, parse_bink1_header,
    parse_bink2_header, probe_bink_fallback_telemetry,
};
use ow_host::fast_travel_movie::{
    FastTravelDestinationStatus, FastTravelDifficultyTier, FastTravelGuardDecision,
    FastTravelLevelBadge, FastTravelLocationEntry, FastTravelStationMeta, FastTravelTravelRefusal,
    build_vertical_slice_stations, fast_travel_level_badge_for_location,
    filter_first_hour_stations, guard_station_travel, guard_station_travel_by_index,
    is_first_hour_station,
};
use ow_host::titlecard_textures::{
    DecodedRgbaTexture, FIRST_HOUR_BOSS_DESCRIPTORS, FIRST_HOUR_CHARACTER_DESCRIPTORS,
    TITLECARD_DEFAULT_ASPECT, TITLECARD_LEFT_COLUMN_MAX_X_NORM, TITLECARD_MAX_ASPECT,
    TITLECARD_MIN_ASPECT, TcTextOverlayParams, TitleCardFallbackBanner, TitleCardLayout,
    TitleCardQuadRect, compute_titlecard_layout, decode_tctext_pixel, lookup_boss_descriptor,
    lookup_character_descriptor, lookup_first_hour_titlecard_descriptor, normalize_boss_slug,
    resolve_titlecard_fallback_banner, sanitize_titlecard_aspect,
};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let id = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("ow_w25_cards_{prefix}_{pid}_{id}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn synthetic_bink_header(
    magic: [u8; 4],
    frames: u32,
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
    audio_tracks: u32,
) -> [u8; 44] {
    let mut buf = [0u8; 44];
    buf[0..4].copy_from_slice(&magic);
    buf[8..12].copy_from_slice(&frames.to_le_bytes());
    buf[20..24].copy_from_slice(&width.to_le_bytes());
    buf[24..28].copy_from_slice(&height.to_le_bytes());
    buf[28..32].copy_from_slice(&fps_num.to_le_bytes());
    buf[32..36].copy_from_slice(&fps_den.to_le_bytes());
    buf[40..44].copy_from_slice(&audio_tracks.to_le_bytes());
    buf
}

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn all_wave25_public_types_are_send_and_sync() {
    assert_send_sync::<TitleCardQuadRect>();
    assert_send_sync::<TitleCardLayout>();
    assert_send_sync::<TitleCardFallbackBanner>();
    assert_send_sync::<FastTravelDifficultyTier>();
    assert_send_sync::<FastTravelLevelBadge>();
    assert_send_sync::<FastTravelGuardDecision>();
    assert_send_sync::<BinkFramePacingSnapshot>();
    assert_send_sync::<BinkFallbackReason>();
    assert_send_sync::<BinkFallbackTelemetry>();
}

// ============================================================================
// 1. titlecard_textures
// ============================================================================

#[test]
fn first_hour_boss_and_character_titlecard_lookup_covers_all_ten_subjects() {
    // Preserve existing boss table contract while adding the six character descriptors.
    assert_eq!(FIRST_HOUR_BOSS_DESCRIPTORS.len(), 8);
    assert_eq!(FIRST_HOUR_CHARACTER_DESCRIPTORS.len(), 6);

    let required_bosses = [
        ("Knuckle Dragger", "knuckle_dragger"),
        ("Boom & Bewm", "boom_bewm"),
        ("Captain Flynt", "captain_flynt"),
        ("Bad Maw", "bad_maw"),
    ];
    for (query, expected_slug) in required_bosses {
        assert_eq!(normalize_boss_slug(query), expected_slug);
        let desc = lookup_boss_descriptor(query).expect("boss descriptor present");
        assert_eq!(desc.slug, expected_slug);
        assert_eq!(
            lookup_first_hour_titlecard_descriptor(query),
            Some(desc),
            "combined lookup must match boss {query}"
        );
        assert!(!desc.cooked_names_texture.is_empty());
        assert!(!desc.cooked_bg_texture.is_empty());
        assert!(!desc.neutral_subtitle.is_empty());
    }

    let required_characters = [
        ("Sir Hammerlock", "sir_hammerlock"),
        ("Hammerlockr", "sir_hammerlock"),
        ("Claptrap", "claptrap"),
        ("CL4P-TP", "claptrap"),
        ("Moxxi", "moxxi"),
        ("Mad Moxxi", "moxxi"),
        ("Marcus", "marcus"),
        ("MarcusKincaid", "marcus"),
        ("Dr. Zed", "zed"),
        ("DoctorZed", "zed"),
        ("Scooter", "scooter"),
    ];
    for (query, expected_slug) in required_characters {
        assert_eq!(normalize_boss_slug(query), expected_slug);
        let desc = lookup_character_descriptor(query).expect("character descriptor present");
        assert_eq!(desc.slug, expected_slug);
        assert_eq!(
            lookup_first_hour_titlecard_descriptor(query),
            Some(desc),
            "combined lookup must match character {query}"
        );
        assert!(!desc.cooked_names_texture.is_empty());
        assert!(!desc.cooked_bg_texture.is_empty());
        assert!(!desc.neutral_subtitle.is_empty());
    }

    assert!(lookup_first_hour_titlecard_descriptor("").is_none());
    assert!(lookup_first_hour_titlecard_descriptor("   ").is_none());
    assert!(lookup_first_hour_titlecard_descriptor("UnknownSynthNpc").is_none());
}

#[test]
fn titlecard_layout_aspect_crop_bounds_and_nan_safety() {
    // Zero-sized viewports fail closed cleanly.
    assert!(compute_titlecard_layout(0, 720, 0.5, 2.0, 2.0).is_none());
    assert!(compute_titlecard_layout(1280, 0, 0.5, 2.0, 2.0).is_none());

    // Aspect sanitizer rejects NaN/Inf/non-positive values and clamps extremes.
    assert_eq!(sanitize_titlecard_aspect(f32::NAN), TITLECARD_DEFAULT_ASPECT);
    assert_eq!(
        sanitize_titlecard_aspect(f32::INFINITY),
        TITLECARD_DEFAULT_ASPECT
    );
    assert_eq!(
        sanitize_titlecard_aspect(f32::NEG_INFINITY),
        TITLECARD_DEFAULT_ASPECT
    );
    assert_eq!(sanitize_titlecard_aspect(0.0), TITLECARD_DEFAULT_ASPECT);
    assert_eq!(sanitize_titlecard_aspect(-3.0), TITLECARD_DEFAULT_ASPECT);
    assert_eq!(sanitize_titlecard_aspect(0.01), TITLECARD_MIN_ASPECT);
    assert_eq!(sanitize_titlecard_aspect(99.0), TITLECARD_MAX_ASPECT);

    for progress in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 0.5, 1.0, 2.0] {
        for aspect in [f32::NAN, f32::INFINITY, -2.0, 0.0, 0.1, 1.0, 2.0, 50.0] {
            let layout = compute_titlecard_layout(1280, 720, progress, aspect, aspect)
                .expect("non-zero viewport layout");
            assert!(layout.bar_height_px.is_finite());
            assert!(layout.bar_height_px >= 0.0 && layout.bar_height_px <= 180.0);

            for q in [layout.backdrop, layout.title, layout.flavor] {
                assert!(q.center_x_px.is_finite());
                assert!(q.center_y_px.is_finite());
                assert!(q.half_w_px.is_finite() && q.half_w_px >= 1.0);
                assert!(q.half_h_px.is_finite() && q.half_h_px >= 1.0);
                assert!(q.alpha.is_finite() && (0.0..=1.0).contains(&q.alpha));
                assert!(q.uv_u0 >= 0.0 && q.uv_u1 <= 1.0 && q.uv_u0 < q.uv_u1);
                assert!(q.uv_v0 >= 0.0 && q.uv_v1 <= 1.0 && q.uv_v0 < q.uv_v1);
            }
            if (0.2..=0.9).contains(&progress) {
                let max_x_allowed = 1280.0 * TITLECARD_LEFT_COLUMN_MAX_X_NORM + 0.01;
                let (_, title_max_x) = layout.title.rotated_x_bounds();
                let (_, flavor_max_x) = layout.flavor.rotated_x_bounds();
                assert!(
                    title_max_x <= max_x_allowed,
                    "title quad leaked past left column: {title_max_x} > {max_x_allowed}"
                );
                assert!(
                    flavor_max_x <= max_x_allowed,
                    "flavor quad leaked past left column: {flavor_max_x} > {max_x_allowed}"
                );
            }
        }
    }
}

#[test]
fn titlecard_fallback_banner_and_unchecked_buffer_guards() {
    let boss_banner = resolve_titlecard_fallback_banner("CaptainFlint");
    assert!(boss_banner.is_boss);
    assert!(boss_banner.uses_fallback);
    assert_eq!(boss_banner.slug, "captain_flynt");
    assert_eq!(boss_banner.display_name, "Captain Flynt");
    assert_eq!(boss_banner.region_map, "SouthernShelf_P");

    let char_banner = resolve_titlecard_fallback_banner("Dr. Zed");
    assert!(!char_banner.is_boss);
    assert!(char_banner.uses_fallback);
    assert_eq!(char_banner.slug, "zed");
    assert_eq!(char_banner.display_name, "Dr. Zed");
    assert_eq!(char_banner.region_map, "Sanctuary_P");

    let empty_banner = resolve_titlecard_fallback_banner("   ");
    assert_eq!(empty_banner.slug, "unknown_encounter");
    assert_eq!(empty_banner.display_name, "Unknown Encounter");
    assert!(empty_banner.uses_fallback);

    let unicode_banner = resolve_titlecard_fallback_banner("  Synth_Boss_αβγ  ");
    assert!(unicode_banner.uses_fallback);
    assert!(unicode_banner.display_name.contains("αβγ"));

    // Manually constructed malformed DecodedRgbaTexture must never panic.
    let malformed = DecodedRgbaTexture {
        width: 8,
        height: 8,
        rgba: vec![0u8; 7],
    };
    let params = TcTextOverlayParams {
        color_a: [f32::NAN, f32::INFINITY, -2.0, 1.0],
        color_b: [f32::NEG_INFINITY, 0.5, f32::NAN, 1.0],
        color_c: [1.0, f32::NAN, 0.25, 1.0],
        patch_color: [f32::INFINITY, f32::NAN, 0.0, 1.0],
        ..TcTextOverlayParams::default()
    };
    assert_eq!(malformed.count_blue_mask_pixels(0, 8, 128), 0);
    assert_eq!(malformed.count_decoded_alpha_pixels(0, 8, &params, 0.1), 0);
    assert_eq!(malformed.count_decoded_alpha_pixels(0, 8, &params, f32::NAN), 0);

    let px = decode_tctext_pixel([255, 200, 255], &params);
    assert!(px.iter().all(|c| c.is_finite()));
    assert!((0.0..=1.0).contains(&px[3]));
}

// ============================================================================
// 2. fast_travel_movie
// ============================================================================

#[test]
fn fast_travel_first_hour_filter_and_search() {
    let mut stations = build_vertical_slice_stations(
        "Sanctuary_P",
        &["SouthernShelf_P", "Sanctuary_P"],
        &[],
    );
    // Add an extra non-First-Hour station to confirm exclusion.
    stations.push(
        FastTravelStationMeta::new(FastTravelLocationEntry {
            id: "SynthOutpost".to_string(),
            display_name: "Far Canyon Relay".to_string(),
            outpost_name: "FarCanyon_P".to_string(),
            category: "Canyon".to_string(),
            is_current: false,
            is_waypoint: false,
            missions: Vec::new(),
        })
        .with_discovered(true),
    );

    assert!(is_first_hour_station(&stations[0])); // Glacial_P
    assert!(is_first_hour_station(&stations[1])); // SouthernShelf_P
    assert!(is_first_hour_station(&stations[2])); // Ice_P
    assert!(is_first_hour_station(&stations[3])); // Sanctuary_P
    assert!(!is_first_hour_station(&stations[4])); // FarCanyon_P

    // All First-Hour stations including locked (excludes FarCanyon_P).
    let all_fh = filter_first_hour_stations(&stations, "", true);
    assert_eq!(all_fh.len(), 4);
    assert!(!all_fh.contains(&4));

    // Only unlocked First-Hour stations (SouthernShelf_P + Sanctuary_P).
    let unlocked_fh = filter_first_hour_stations(&stations, "", false);
    assert_eq!(unlocked_fh.len(), 2);
    assert!(unlocked_fh.iter().all(|&i| i == 1 || i == 3));

    // Search by biome tag, region name, and outpost stem (case-insensitive).
    let by_biome = filter_first_hour_stations(&stations, "hub city", false);
    assert_eq!(by_biome, vec![3]);

    let by_region = filter_first_hour_stations(&stations, "windshear", true);
    assert_eq!(by_region, vec![0]);

    let by_stem = filter_first_hour_stations(&stations, "southern", false);
    assert_eq!(by_stem, vec![1]);

    let by_tundra = filter_first_hour_stations(&stations, "tundra", true);
    assert_eq!(by_tundra, vec![2]);

    assert!(filter_first_hour_stations(&stations, "far canyon", true).is_empty());
}

#[test]
fn fast_travel_level_difficulty_badges_relative_to_maya() {
    // Glacial_P is Lv 1-3, SouthernShelf_P is Lv 3-7, Ice_P is Lv 7-10, Sanctuary_P is Lv 8-12.
    assert_eq!(
        FastTravelDifficultyTier::for_zone_key("Glacial_P", 2),
        FastTravelDifficultyTier::Normal
    );
    assert_eq!(
        FastTravelDifficultyTier::for_zone_key("Glacial_P", 6),
        FastTravelDifficultyTier::Trivial
    );
    assert_eq!(
        FastTravelDifficultyTier::for_zone_key("Ice_P", 5),
        FastTravelDifficultyTier::Tough
    );
    assert_eq!(
        FastTravelDifficultyTier::for_zone_key("Sanctuary_P", 3),
        FastTravelDifficultyTier::Skull
    );

    // Boundary safety: zero, reversed range, and u8::MAX never panic or overflow.
    assert_eq!(
        FastTravelDifficultyTier::from_level_range(0, 0, 0),
        FastTravelDifficultyTier::Normal
    );
    assert_eq!(
        FastTravelDifficultyTier::from_level_range(5, 12, 9),
        FastTravelDifficultyTier::Skull
    );
    assert_eq!(
        FastTravelDifficultyTier::from_level_range(u8::MAX, 1, 3),
        FastTravelDifficultyTier::Trivial
    );
    assert_eq!(
        FastTravelDifficultyTier::from_level_range(u8::MAX, u8::MAX, u8::MAX),
        FastTravelDifficultyTier::Normal
    );

    // Distinct badge colors across all four tiers.
    let hexes = [
        FastTravelDifficultyTier::Trivial.color_hex(),
        FastTravelDifficultyTier::Normal.color_hex(),
        FastTravelDifficultyTier::Tough.color_hex(),
        FastTravelDifficultyTier::Skull.color_hex(),
    ];
    for i in 0..hexes.len() {
        for j in (i + 1)..hexes.len() {
            assert_ne!(hexes[i], hexes[j]);
        }
    }

    let ice_entry = FastTravelLocationEntry {
        id: "ThreeHornsDivide".to_string(),
        display_name: "Three Horns - Divide".to_string(),
        outpost_name: "Ice_P".to_string(),
        category: "Tundra".to_string(),
        is_current: false,
        is_waypoint: false,
        missions: Vec::new(),
    };
    let badge = fast_travel_level_badge_for_location(&ice_entry, 5);
    assert_eq!(badge.tier, FastTravelDifficultyTier::Tough);
    assert_eq!(badge.min_level, 7);
    assert_eq!(badge.max_level, 10);
    assert_eq!(badge.player_level, 5);
    assert_eq!(badge.format_plain(), "Lv 7-10 [TOUGH]");
    let html = badge.format_html();
    assert!(html.contains("#FF9F1C"));
    assert!(html.contains("TOUGH"));
}

#[test]
fn fast_travel_current_station_guard_blocks_self_travel_and_locked() {
    let mut stations = build_vertical_slice_stations(
        "Sanctuary_P",
        &["SouthernShelf_P", "Sanctuary_P"],
        &[],
    );
    stations.push(
        FastTravelStationMeta::new(FastTravelLocationEntry {
            id: "OutboundHub".to_string(),
            display_name: "Outbound Terminal".to_string(),
            outpost_name: "Outbound_P".to_string(),
            category: "Glacier".to_string(),
            is_current: false,
            is_waypoint: false,
            missions: Vec::new(),
        })
        .with_discovered(true)
        .with_send_only(true),
    );

    // Current location (is_current == true).
    let cur = guard_station_travel(&stations[3], None);
    assert!(!cur.allowed);
    assert_eq!(cur.status, FastTravelDestinationStatus::CurrentLocation);
    assert_eq!(cur.refusal, Some(FastTravelTravelRefusal::CurrentLocation));
    assert_eq!(cur.status_tag, "CURRENT LOCATION");
    assert!(cur.status_message.contains("Sanctuary"));

    // Redundant self-travel caught via current_map_hint even when is_current is false.
    let hinted = guard_station_travel(&stations[1], Some("SouthernShelf_P"));
    assert!(!hinted.allowed);
    assert_eq!(hinted.status, FastTravelDestinationStatus::CurrentLocation);
    assert_eq!(hinted.refusal, Some(FastTravelTravelRefusal::CurrentLocation));
    assert_eq!(hinted.status_tag, "CURRENT LOCATION");

    // Valid discovered destination.
    let ok = guard_station_travel(&stations[1], Some("Sanctuary_P"));
    assert!(ok.allowed);
    assert_eq!(ok.status, FastTravelDestinationStatus::Discovered);
    assert_eq!(ok.refusal, None);
    assert_eq!(ok.status_tag, "READY TO TRAVEL");

    // Undiscovered / locked destination.
    let locked = guard_station_travel(&stations[2], Some("Sanctuary_P"));
    assert!(!locked.allowed);
    assert_eq!(locked.status, FastTravelDestinationStatus::Locked);
    assert_eq!(locked.refusal, Some(FastTravelTravelRefusal::Locked));
    assert_eq!(locked.status_tag, "LOCKED");

    // Send-only outbound destination.
    let send_only = guard_station_travel(&stations[4], Some("Sanctuary_P"));
    assert!(!send_only.allowed);
    assert_eq!(send_only.status, FastTravelDestinationStatus::Locked);
    assert_eq!(send_only.refusal, Some(FastTravelTravelRefusal::SendOnly));
    assert_eq!(send_only.status_tag, "ONE-WAY ONLY");

    // Out-of-bounds index fails closed without panicking.
    let oob = guard_station_travel_by_index(&stations, 999, Some("Sanctuary_P"));
    assert!(!oob.allowed);
    assert_eq!(oob.status, FastTravelDestinationStatus::Locked);
    assert_eq!(oob.refusal, Some(FastTravelTravelRefusal::Locked));
}

// ============================================================================
// 3. bink_video
// ============================================================================

#[test]
fn bink_header_rejects_zero_dims_overflow_and_corrupted_magic() {
    // Valid baseline BIK1 & KB2 headers parse cleanly.
    let valid_b1 = synthetic_bink_header(*b"BIKi", 120, 1280, 720, 30, 1, 1);
    assert!(parse_bink1_header(&valid_b1).is_ok());
    let valid_b2 = synthetic_bink_header(*b"KB2i", 120, 1280, 720, 30, 1, 1);
    assert!(parse_bink2_header(&valid_b2).is_ok());

    // Zero dimensions & oversized dimensions rejected for both BIK1 and KB2.
    let zero_w = synthetic_bink_header(*b"BIKi", 10, 0, 720, 30, 1, 0);
    let zero_h = synthetic_bink_header(*b"BIKi", 10, 1280, 0, 30, 1, 0);
    let over_dim = synthetic_bink_header(*b"BIKi", 10, MAX_BINK_DIM + 1, 720, 30, 1, 0);
    assert!(parse_bink1_header(&zero_w).is_err());
    assert!(parse_bink1_header(&zero_h).is_err());
    assert!(parse_bink1_header(&over_dim).is_err());

    let kb2_zero_w = synthetic_bink_header(*b"KB2i", 10, 0, 720, 30, 1, 0);
    let kb2_zero_frames = synthetic_bink_header(*b"KB2i", 0, 640, 360, 30, 1, 0);
    let kb2_zero_fps = synthetic_bink_header(*b"KB2i", 10, 640, 360, 0, 1, 0);
    assert!(parse_bink2_header(&kb2_zero_w).is_err());
    assert!(parse_bink2_header(&kb2_zero_frames).is_err());
    assert!(parse_bink2_header(&kb2_zero_fps).is_err());

    // Corrupted non-alphanumeric 4th magic byte rejected.
    let bad_b1_nul = synthetic_bink_header(*b"BIK\0", 10, 640, 360, 30, 1, 0);
    let bad_b1_ff = synthetic_bink_header(*b"BIK\xff", 10, 640, 360, 30, 1, 0);
    let bad_b2_nul = synthetic_bink_header(*b"KB2\0", 10, 640, 360, 30, 1, 0);
    let bad_b2_q = synthetic_bink_header(*b"KB2?", 10, 640, 360, 30, 1, 0);
    assert!(parse_bink1_header(&bad_b1_nul).is_err());
    assert!(parse_bink1_header(&bad_b1_ff).is_err());
    assert!(parse_bink2_header(&bad_b2_nul).is_err());
    assert!(parse_bink2_header(&bad_b2_q).is_err());

    // Manually corrupted Bink1Header::duration_sec() returns finite 0.0.
    for bad_fps in [0.0, -30.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let h = Bink1Header {
            fourcc: *b"BIKi",
            width: 640,
            height: 360,
            frame_count: 100,
            fps_num: 30,
            fps_den: 1,
            fps: bad_fps,
            audio_tracks: None,
        };
        assert_eq!(h.duration_sec(), 0.0);
    }
}

#[test]
fn bink_frame_pacing_and_av_drift_clamping() {
    assert_eq!(clamp_av_drift_sec(1.5), MAX_AV_DRIFT_CLAMP_SEC);
    assert_eq!(clamp_av_drift_sec(-2.0), -MAX_AV_DRIFT_CLAMP_SEC);
    assert_eq!(clamp_av_drift_sec(0.12), 0.12);
    assert_eq!(clamp_av_drift_sec(f64::NAN), 0.0);
    assert_eq!(clamp_av_drift_sec(f64::INFINITY), 0.0);
    assert_eq!(clamp_av_drift_sec(f64::NEG_INFINITY), 0.0);

    let header = Bink1Header {
        fourcc: *b"BIKi",
        width: 1280,
        height: 720,
        frame_count: 60,
        fps_num: 30,
        fps_den: 1,
        fps: 30.0,
        audio_tracks: Some(1),
    };

    // Large positive audio lead clamps drift to +0.25 s.
    let lead = compute_frame_pacing(1.0, 1.0 / 30.0, Some(3.0), &header, 30, false);
    assert_eq!(lead.clamped_drift_sec, MAX_AV_DRIFT_CLAMP_SEC);
    assert!(lead.media_elapsed_sec > 1.25);
    assert!(!lead.is_at_eof);

    // Large negative audio lag clamps drift to -0.25 s.
    let lag = compute_frame_pacing(1.0, 1.0 / 30.0, Some(0.0), &header, 30, false);
    assert_eq!(lag.clamped_drift_sec, -MAX_AV_DRIFT_CLAMP_SEC);
    assert!(lag.media_elapsed_sec < 0.85);

    // NaN/Inf/zero/negative inputs never produce NaN or panic.
    let nan_snap = compute_frame_pacing(
        f64::NAN,
        f32::NAN,
        Some(f64::INFINITY),
        &header,
        0,
        false,
    );
    assert!(nan_snap.media_elapsed_sec.is_finite());
    assert_eq!(nan_snap.clamped_drift_sec, 0.0);
    assert_eq!(nan_snap.target_frame_index, 1);

    // Hitch dt is clamped strictly to MAX_FRAME_PACE_DT_SEC.
    let hitch = compute_frame_pacing(0.0, 10.0, None, &header, 0, false);
    assert!((hitch.media_elapsed_sec - MAX_FRAME_PACE_DT_SEC).abs() < 1e-6);

    // EOF detection for non-looping vs looping.
    let eof = compute_frame_pacing(2.5, 0.05, None, &header, 60, false);
    assert!(eof.is_at_eof);
    assert_eq!(eof.target_frame_index, 60);
    let loop_snap = compute_frame_pacing(2.5, 0.05, None, &header, 60, true);
    assert!(!loop_snap.is_at_eof);
    assert!(loop_snap.target_frame_index > 60);
}

#[test]
fn bink_fallback_telemetry_covers_missing_media_and_unavailable_bridge() {
    let dir = TempDirGuard::new("telemetry");

    // 1. Missing file.
    let missing = dir.path().join("DoesNotExist.bik");
    let t_missing = probe_bink_fallback_telemetry(&missing, Some(true), None, Some(true))
        .expect("missing media telemetry");
    assert_eq!(t_missing.reason, BinkFallbackReason::MediaMissing);
    assert!(t_missing.skipped_cleanly);
    assert!(t_missing.to_string().contains("media_missing"));

    // 2. Corrupted Bink 1 header.
    let bad = dir.path().join("Corrupt.bik");
    fs::write(&bad, b"NOT_A_BINK_FILE_AT_ALL_0123456789ABCDEF").expect("write bad");
    let t_bad = probe_bink_fallback_telemetry(&bad, Some(true), None, Some(true))
        .expect("bad header telemetry");
    assert_eq!(t_bad.reason, BinkFallbackReason::InvalidHeader);

    // 3. Valid Bink 1 file with ffmpeg unavailable.
    let b1 = dir.path().join("ValidB1.bik");
    fs::write(&b1, synthetic_bink_header(*b"BIKi", 30, 320, 240, 30, 1, 0))
        .expect("write b1");
    let t_no_ff = probe_bink_fallback_telemetry(&b1, Some(false), None, Some(true))
        .expect("no ffmpeg telemetry");
    assert_eq!(t_no_ff.reason, BinkFallbackReason::FfmpegUnavailable);
    assert!(!t_no_ff.is_bink2);

    // Valid Bink 1 file with ffmpeg available reports playable (None).
    assert!(probe_bink_fallback_telemetry(&b1, Some(true), None, Some(true)).is_none());

    // 4. Valid Bink 2 file with bridge disabled cleanly.
    let b2 = dir.path().join("ValidB2.bik");
    fs::write(&b2, synthetic_bink_header(*b"KB2i", 30, 320, 240, 30, 1, 0))
        .expect("write b2");
    let t_no_bridge =
        probe_bink_fallback_telemetry(&b2, Some(true), Some(OsStr::new("none")), Some(true))
            .expect("no bridge telemetry");
    assert_eq!(t_no_bridge.reason, BinkFallbackReason::Bink2BridgeUnavailable);
    assert!(t_no_bridge.is_bink2);

    // 5. Valid Bink 2 file with fake bridge exe but missing installed bink2w32.dll.
    let fake_bridge = dir.path().join("fake-bridge.exe");
    fs::write(&fake_bridge, b"stub").expect("write fake bridge");
    let t_no_dll = probe_bink_fallback_telemetry(
        &b2,
        Some(true),
        Some(fake_bridge.as_os_str()),
        Some(true),
    )
    .expect("missing dll telemetry");
    assert_eq!(t_no_dll.reason, BinkFallbackReason::Bink2DllMissing);
    assert!(t_no_dll.is_bink2);

    // 6. Error classification helper.
    let classified = classify_open_error_telemetry(
        "Intro.bik",
        &BinkOpenError::UnsupportedBink2 {
            fourcc: *b"KB2i",
            path: b2,
        },
        3,
    );
    assert_eq!(classified.reason, BinkFallbackReason::Bink2BridgeUnavailable);
    assert_eq!(classified.fallback_count, 3);
    assert!(classified.is_bink2);
    assert!(classified.to_string().contains("count=3"));
}
