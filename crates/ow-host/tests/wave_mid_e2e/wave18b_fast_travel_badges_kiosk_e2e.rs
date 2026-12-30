//! Wave 18B #6 E2E tests: Fast Travel zone level/biome badges, mission priority counts
//! (`turnIn > new > inProgress`), `Glacial_P` wake-up hide guard preservation, and 3D kiosk
//! hologram ring spin & warp-charge pulse lifecycle.
//!
//! AI-assisted (Antigravity / Gemini Helium). Synthetic fixtures only (`AGENTS.md` rule 9).

use ow_core::units::Rotator;
use ow_host::fast_travel_movie::{
    FIRST_HOUR_ZONE_BADGE_SPECS, FastTravelLocationEntry, FastTravelMissionEntry,
    FastTravelMissionIcon, FastTravelPriorityBadge, FastTravelZoneBadge,
    build_vertical_slice_stations, fast_travel_zone_badge_for_key,
    fast_travel_zone_badge_for_location, fast_travel_zone_badge_for_region,
    group_first_hour_regions,
};
use ow_host::fast_travel_station::{
    FastTravelKioskAnimator, FastTravelKioskVisualOutput, FastTravelKioskVisualState,
    FastTravelStationsState, PlacedTravelStation, TravelStationKind,
};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn first_hour_zone_badges_and_formatting_match_spec() {
    assert_eq!(FIRST_HOUR_ZONE_BADGE_SPECS.len(), 4);

    let cases = [
        ("Glacial_P", "Windshear Waste", 1u8, 3u8, "Glacier"),
        ("SouthernShelf_P", "Southern Shelf", 3, 7, "Arctic Shelf"),
        ("Ice_P", "Three Horns - Divide", 7, 10, "Tundra"),
        ("Sanctuary_P", "Sanctuary", 8, 12, "Hub City"),
    ];

    for (stem, name, min_lv, max_lv, biome) in cases {
        let badge = fast_travel_zone_badge_for_key(stem, &[]);
        assert_eq!(badge.min_level, min_lv);
        assert_eq!(badge.max_level, max_lv);
        assert_eq!(badge.biome_tag, biome);
        assert_eq!(badge.priority(), FastTravelPriorityBadge::None);
        assert_eq!(badge.total_missions(), 0);

        let expected_range = format!("Lv {min_lv}-{max_lv}");
        assert_eq!(badge.level_range_label(), expected_range);
        let plain = badge.format_plain(name);
        assert!(plain.contains(name), "{plain}");
        assert!(plain.contains(&expected_range), "{plain}");
        assert!(plain.contains(biome), "{plain}");
    }
}

#[test]
fn mission_priority_ordering_prefers_turn_in_over_new_over_in_progress() {
    assert!(FastTravelPriorityBadge::TurnIn > FastTravelPriorityBadge::Available);
    assert!(FastTravelPriorityBadge::Available > FastTravelPriorityBadge::InProgress);
    assert!(FastTravelPriorityBadge::InProgress > FastTravelPriorityBadge::None);

    let none = fast_travel_zone_badge_for_key("Sanctuary_P", &[]);
    assert_eq!(none.priority(), FastTravelPriorityBadge::None);

    let in_progress = fast_travel_zone_badge_for_key(
        "Sanctuary_P",
        &[
            FastTravelMissionEntry {
                title: "Synth Objective A".to_string(),
                icon: FastTravelMissionIcon::InProgress,
            },
            FastTravelMissionEntry {
                title: "Synth Plot B".to_string(),
                icon: FastTravelMissionIcon::InProgressPlot,
            },
        ],
    );
    assert_eq!(in_progress.in_progress_count, 2);
    assert_eq!(in_progress.priority(), FastTravelPriorityBadge::InProgress);

    let available = fast_travel_zone_badge_for_key(
        "Sanctuary_P",
        &[
            FastTravelMissionEntry {
                title: "Synth In Progress".to_string(),
                icon: FastTravelMissionIcon::InProgress,
            },
            FastTravelMissionEntry {
                title: "Synth New Job".to_string(),
                icon: FastTravelMissionIcon::New,
            },
        ],
    );
    assert_eq!(available.new_mission_count, 1);
    assert_eq!(available.in_progress_count, 1);
    assert_eq!(available.priority(), FastTravelPriorityBadge::Available);

    let turn_in = fast_travel_zone_badge_for_key(
        "Sanctuary_P",
        &[
            FastTravelMissionEntry {
                title: "Synth New".to_string(),
                icon: FastTravelMissionIcon::New,
            },
            FastTravelMissionEntry {
                title: "Synth In Progress".to_string(),
                icon: FastTravelMissionIcon::InProgressPlot,
            },
            FastTravelMissionEntry {
                title: "Synth Ready".to_string(),
                icon: FastTravelMissionIcon::TurnIn,
            },
        ],
    );
    assert_eq!(turn_in.turn_in_count, 1);
    assert_eq!(turn_in.new_mission_count, 1);
    assert_eq!(turn_in.in_progress_count, 1);
    assert_eq!(turn_in.total_missions(), 3);
    assert_eq!(turn_in.priority(), FastTravelPriorityBadge::TurnIn);

    let html = turn_in.format_html("Sanctuary & <Hub>");
    assert!(html.contains("Sanctuary &amp; &lt;Hub&gt;"), "{html}");
    assert!(html.contains("Lv 8-12"), "{html}");
    assert!(html.contains("[Hub City]"), "{html}");
    assert!(html.contains("[TURN IN]"), "{html}");
}

#[test]
fn glacial_wakeup_hide_guard_and_region_grouping_are_preserved() {
    let mut stations = build_vertical_slice_stations("Glacial_P", &[], &[]);
    let regions = group_first_hour_regions(&stations);
    assert_eq!(regions.len(), 4);
    assert_eq!(regions[0].map_stem, "Glacial_P");
    assert!(!regions[0].discovered);
    assert!(regions[0].locked_hint.is_some());

    // Attach synthetic missions to Sanctuary and check region aggregation.
    stations[3].entry.missions.push(FastTravelMissionEntry {
        title: "Synth Report".to_string(),
        icon: FastTravelMissionIcon::TurnIn,
    });
    let sanct_badge = fast_travel_zone_badge_for_region(&regions[3], &stations);
    assert_eq!(sanct_badge.min_level, 8);
    assert_eq!(sanct_badge.max_level, 12);
    assert_eq!(sanct_badge.turn_in_count, 1);
    assert_eq!(sanct_badge.priority(), FastTravelPriorityBadge::TurnIn);

    // Location badge lookup resolves via outpost_name / id.
    let loc = FastTravelLocationEntry {
        id: "ThreeHornsDivide".to_string(),
        display_name: "Three Horns - Divide".to_string(),
        outpost_name: "Ice_P".to_string(),
        category: "Tundra".to_string(),
        is_current: false,
        is_waypoint: false,
        missions: vec![FastTravelMissionEntry {
            title: "Synth Side".to_string(),
            icon: FastTravelMissionIcon::New,
        }],
    };
    let loc_badge = fast_travel_zone_badge_for_location(&loc);
    assert_eq!(loc_badge.min_level, 7);
    assert_eq!(loc_badge.max_level, 10);
    assert_eq!(loc_badge.priority(), FastTravelPriorityBadge::Available);

    // Hidden station guard in FastTravelStationsState excludes hidden stations from markers.
    let hidden = PlacedTravelStation::synthetic(
        "TheWorld.PersistentLevel.FastTravelStation_2",
        TravelStationKind::FastTravel,
        [100.0, 200.0, 0.0],
        Rotator::default(),
        Vec::new(),
    )
    .expect("synthetic station");
    let state = FastTravelStationsState::from_stations(vec![hidden])
        .with_map_name("Glacial_P")
        .with_hidden_station("TheWorld.PersistentLevel.FastTravelStation_2");
    assert!(state.primary_fast_travel().is_none());
    assert!(state.hologram_markers(1.0).is_empty());
}

#[test]
fn kiosk_visual_lifecycle_nan_inf_zero_dt_safety_and_send_sync() {
    assert_send_sync::<FastTravelPriorityBadge>();
    assert_send_sync::<FastTravelZoneBadge>();
    assert_send_sync::<FastTravelKioskVisualState>();
    assert_send_sync::<FastTravelKioskVisualOutput>();
    assert_send_sync::<FastTravelKioskAnimator>();

    let idle = FastTravelKioskVisualState::Idle.sample(0.0);
    let prox = FastTravelKioskVisualState::PlayerProximityGlow.sample(0.0);
    let charge_mid = FastTravelKioskVisualState::WarpCharging { progress_01: 0.5 }.sample(0.0);
    let charge_full = FastTravelKioskVisualState::WarpCharging { progress_01: 1.0 }.sample(0.0);
    let flash = FastTravelKioskVisualState::WarpFlash.sample(0.0);

    for out in [idle, prox, charge_mid, charge_full, flash] {
        assert!(out.is_valid(), "invalid output: {out:?}");
    }

    assert!(prox.emissive_intensity > idle.emissive_intensity);
    assert!(charge_mid.emissive_intensity > prox.emissive_intensity);
    assert!(charge_full.emissive_intensity > charge_mid.emissive_intensity);
    assert!(flash.emissive_intensity > charge_full.emissive_intensity);

    assert!(prox.warp_beam_stretch > idle.warp_beam_stretch);
    assert!(charge_mid.warp_beam_stretch > prox.warp_beam_stretch);
    assert!(charge_full.warp_beam_stretch > charge_mid.warp_beam_stretch);
    assert!(flash.warp_beam_stretch > charge_full.warp_beam_stretch);

    // Non-finite time & progress inputs remain strictly valid.
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -5.0] {
        let out = FastTravelKioskVisualState::WarpCharging { progress_01: bad }.sample(bad);
        assert!(out.is_valid(), "non-finite sample leaked for {bad}: {out:?}");
    }

    // Animator ignores NaN/Inf/zero/negative dt and advances cleanly on positive dt.
    let mut anim = FastTravelKioskAnimator::new(FastTravelKioskVisualState::Idle);
    let start = anim.advance(0.0);
    assert!(start.is_valid());
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -0.5] {
        let out = anim.advance(bad_dt);
        assert_eq!(out.ring_rotation_rad, start.ring_rotation_rad);
        assert!(out.is_valid());
    }

    let moved = anim.advance(0.5);
    assert!(moved.is_valid());
    assert!(moved.ring_rotation_rad > start.ring_rotation_rad);

    anim.set_state(FastTravelKioskVisualState::PlayerProximityGlow);
    let p_out = anim.advance(0.25);
    assert!(p_out.is_valid());
    anim.set_state(FastTravelKioskVisualState::WarpCharging { progress_01: 0.8 });
    let c_out = anim.advance(0.25);
    assert!(c_out.is_valid());
    assert!(c_out.emissive_intensity > p_out.emissive_intensity);
    anim.set_state(FastTravelKioskVisualState::WarpFlash);
    let f_out = anim.advance(0.1);
    assert!(f_out.is_valid());
    assert!(f_out.emissive_intensity > c_out.emissive_intensity);
}
